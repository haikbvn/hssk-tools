use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use zeroize::{Zeroize, Zeroizing};

use hssk_core::CancellationToken;
use hssk_core::auth::{
    AuthClient, Credentials, OtpCode, ProfileOutcome, TokenStore, clear_profile, mask,
};
use hssk_core::config::Settings;
use hssk_core::errors::AuthError;
use hssk_core::events::{LogEvent, render_en, render_log_en};
use hssk_core::excel::{coerce, reader, template};
use hssk_core::logging::init_logging;
use hssk_core::mapping::{MappingConfig, filter_for_delete, load_mapping};
use hssk_core::payload::builder;
use hssk_core::pipeline::ledger::Ledger;
use hssk_core::pipeline::results::{RowOutcome, status_token};
use hssk_core::pipeline::runner::{self, Callbacks, RunOptions};
use hssk_core::ui_settings::UiSettings;

#[derive(Parser)]
#[command(
    name = "hssk",
    version = hssk_core::crate_version(),
    about = "HSSK Portal CLI — sign in, generate Excel templates, validate, and push batches"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Sign in with HSSK username, password, and SMS/OTP code (interactive only)
    Login {
        /// Account username (skips the username prompt; password & OTP remain interactive)
        #[arg(long)]
        username: Option<String>,
    },
    /// Clear saved authentication token and cached facility profile
    Logout,
    /// Generate a blank Excel template matching the mapping
    Template {
        /// Output .xlsx path
        #[arg(short = 'o', long = "output", default_value = "hssk_template.xlsx")]
        output: PathBuf,
        /// Mapping YAML path (defaults to user config)
        #[arg(short = 'm', long = "mapping")]
        mapping: Option<PathBuf>,
        /// Omit the example rows
        #[arg(long = "no-examples")]
        no_examples: bool,
        /// Skip header row protection
        #[arg(long = "no-protect")]
        no_protect: bool,
        /// Template for `hssk update` (adds the medicalRecordId / 'Mã hồ sơ' column)
        #[arg(long, conflicts_with = "delete")]
        update: bool,
        /// Template for `hssk delete` (2 columns: 'Mã định danh' + 'Mã hồ sơ')
        #[arg(long, conflicts_with = "update")]
        delete: bool,
    },
    /// Offline mapping/data validation (no network)
    Validate {
        /// Excel file path
        #[arg(short = 'i', long = "input")]
        input: PathBuf,
        /// Mapping YAML path (defaults to user config)
        #[arg(short = 'm', long = "mapping")]
        mapping: Option<PathBuf>,
        /// Validate a `hssk delete` file (2-column identifier + medicalRecordId mapping)
        #[arg(long)]
        delete: bool,
    },
    /// Run the create push (dry-run by default)
    Run {
        /// Excel file path
        #[arg(short = 'i', long = "input")]
        input: PathBuf,
        /// Mapping YAML path (defaults to user config)
        #[arg(short = 'm', long = "mapping")]
        mapping: Option<PathBuf>,
        /// Actually send (default is dry-run)
        #[arg(long)]
        commit: bool,
        /// Process at most N rows
        #[arg(long)]
        limit: Option<usize>,
        /// Min seconds between requests
        #[arg(long)]
        delay: Option<f64>,
        /// Clear the processed-rows ledger before running
        #[arg(long = "reset-ledger")]
        reset_ledger: bool,
        /// Re-send rows a previous interrupted run left in 'pending' state
        /// (only after verifying on the website that they were NOT created)
        #[arg(long = "retry-pending")]
        retry_pending: bool,
        /// Skip the production confirmation prompt
        #[arg(long)]
        yes: bool,
    },
    /// Update existing records (dry-run by default); uses mapping.update.yaml
    Update {
        /// Excel file path
        #[arg(short = 'i', long = "input")]
        input: PathBuf,
        /// Mapping YAML path (defaults to user config)
        #[arg(short = 'm', long = "mapping")]
        mapping: Option<PathBuf>,
        /// Actually send (default is dry-run)
        #[arg(long)]
        commit: bool,
        /// Process at most N rows
        #[arg(long)]
        limit: Option<usize>,
        /// Min seconds between requests
        #[arg(long)]
        delay: Option<f64>,
        /// Skip the production confirmation prompt
        #[arg(long)]
        yes: bool,
    },
    /// Delete existing records by 'Mã hồ sơ' (dry-run by default); uses mapping.update.yaml
    Delete {
        /// Excel file path
        #[arg(short = 'i', long = "input")]
        input: PathBuf,
        /// Mapping YAML path (defaults to user config)
        #[arg(short = 'm', long = "mapping")]
        mapping: Option<PathBuf>,
        /// Actually send (default is dry-run)
        #[arg(long)]
        commit: bool,
        /// Process at most N rows
        #[arg(long)]
        limit: Option<usize>,
        /// Min seconds between requests
        #[arg(long)]
        delay: Option<f64>,
        /// Skip the production confirmation prompt
        #[arg(long)]
        yes: bool,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let settings = Settings::from_env();
    if let Err(err) = init_logging(&settings) {
        eprintln!("Warning: could not initialize log file: {err}");
    }

    let result = match cli.command {
        Commands::Login { username } => cmd_login(&settings, username).await,
        Commands::Logout => cmd_logout(&settings),
        Commands::Template {
            output,
            mapping,
            no_examples,
            no_protect,
            update,
            delete,
        } => cmd_template(
            &settings,
            output,
            mapping,
            no_examples,
            no_protect,
            update,
            delete,
        ),
        Commands::Validate {
            input,
            mapping,
            delete,
        } => cmd_validate(&settings, input, mapping, delete),
        Commands::Run {
            input,
            mapping,
            commit,
            limit,
            delay,
            reset_ledger,
            retry_pending,
            yes,
        } => {
            cmd_run(
                &settings,
                BatchArgs {
                    input,
                    mapping,
                    commit,
                    limit,
                    delay,
                    yes,
                },
                reset_ledger,
                retry_pending,
            )
            .await
        }
        Commands::Update {
            input,
            mapping,
            commit,
            limit,
            delay,
            yes,
        } => {
            cmd_update(
                &settings,
                BatchArgs {
                    input,
                    mapping,
                    commit,
                    limit,
                    delay,
                    yes,
                },
            )
            .await
        }
        Commands::Delete {
            input,
            mapping,
            commit,
            limit,
            delay,
            yes,
        } => {
            cmd_delete(
                &settings,
                BatchArgs {
                    input,
                    mapping,
                    commit,
                    limit,
                    delay,
                    yes,
                },
            )
            .await
        }
    };

    match result {
        Ok(code) => code,
        Err(err) => {
            tracing::error!(error = %err, "CLI command failed");
            eprintln!("Error: {err}");
            ExitCode::from(1)
        }
    }
}

async fn cmd_login(settings: &Settings, username_arg: Option<String>) -> Result<ExitCode> {
    let mut ui_settings = UiSettings::load(settings).unwrap_or_default();

    let username = match username_arg
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(u) => u,
        None => match prompt_username(ui_settings.last_username.as_deref())? {
            Some(u) => u,
            None => {
                eprintln!("Cancelled.");
                return Ok(ExitCode::from(130));
            }
        },
    };

    let password = match prompt_secret("Password: ")? {
        Some(p) if !p.is_empty() => p,
        Some(_) => {
            eprintln!("Error: password must not be empty.");
            return Ok(ExitCode::from(1));
        }
        None => {
            eprintln!("Cancelled.");
            return Ok(ExitCode::from(130));
        }
    };

    let mut creds = Credentials::new(username.clone(), password.as_str().to_string());
    let client = AuthClient::new(settings.clone())?;

    println!("  Signing in...");
    let challenge = match client.initiate_signin(&creds).await {
        Ok(ch) => ch,
        Err(err) => {
            creds.password.zeroize();
            return Err(anyhow::anyhow!(format_auth_err(&err)));
        }
    };

    println!("  OTP sent to {}.", challenge.masked_phone);
    const MAX_OTP_ATTEMPTS: usize = 3;
    let mut attempt = 1;
    let token_data = loop {
        let mut otp_raw = match prompt_otp("OTP code: ")? {
            Some(code) => code,
            None => {
                creds.password.zeroize();
                eprintln!("Cancelled.");
                return Ok(ExitCode::from(130));
            }
        };
        let mut otp = OtpCode::new(otp_raw.as_str());
        otp_raw.zeroize();

        println!("  Verifying OTP...");
        let token_res = client.verify_otp(&creds, &otp).await;
        otp.zeroize();
        match token_res {
            Ok(token_data) => break token_data,
            Err(AuthError::OtpRejected { .. }) if attempt < MAX_OTP_ATTEMPTS => {
                attempt += 1;
                eprintln!(
                    "  OTP incorrect — check SMS (keep leading zeros). Attempt {attempt}/{MAX_OTP_ATTEMPTS}"
                );
            }
            Err(err) => {
                creds.password.zeroize();
                return Err(anyhow::anyhow!(format_auth_err(&err)));
            }
        }
    };
    creds.password.zeroize();

    let store = TokenStore::os_default(settings);
    let session = client
        .commit_authenticated_session(&store, token_data)
        .await
        .map_err(|err| anyhow::anyhow!(format_auth_err(&err)))?;

    ui_settings.last_username = Some(username);
    if let Err(err) = ui_settings.save(settings) {
        tracing::warn!(error = %err, "failed to save last_username to ui-settings.json");
    }

    println!("✓ Token saved ({}).", mask(&session.token.token));
    if let Some(rem) = session.token.seconds_remaining() {
        let mins = (rem / 60).max(0);
        let secs = (rem % 60).max(0);
        println!("  Valid for ~{mins} min {secs}s.");
    }
    match session.profile {
        ProfileOutcome::Loaded(profile) => {
            let label = profile.identity_label();
            if !label.is_empty() {
                println!("  Logged in as: {label}");
            }
        }
        ProfileOutcome::Unavailable { .. } => {
            println!("  Note: signed in, but facility profile could not be loaded right now.");
        }
    }

    Ok(ExitCode::SUCCESS)
}

fn cmd_logout(settings: &Settings) -> Result<ExitCode> {
    let store = TokenStore::os_default(settings);
    store
        .clear_token()
        .map_err(|err| anyhow::anyhow!(format_auth_err(&err)))?;
    clear_profile(settings).context("clear profile.json")?;
    println!("✓ Signed out and local credentials cleared.");
    Ok(ExitCode::SUCCESS)
}

fn resolve_mapping(
    settings: &Settings,
    path: Option<&Path>,
    update: bool,
    delete: bool,
) -> Result<MappingConfig> {
    let mapping_path = match path {
        Some(p) => p.to_path_buf(),
        None => settings.ensure_mapping_file()?,
    };
    let overlay_path = if update || delete {
        Some(settings.ensure_update_overlay_file()?)
    } else {
        None
    };
    let mapping = load_mapping(&mapping_path, overlay_path.as_deref())?;
    if delete {
        Ok(filter_for_delete(&mapping)?)
    } else {
        Ok(mapping)
    }
}

fn cmd_template(
    settings: &Settings,
    output: PathBuf,
    mapping_path: Option<PathBuf>,
    no_examples: bool,
    no_protect: bool,
    update: bool,
    delete: bool,
) -> Result<ExitCode> {
    let mapping = resolve_mapping(settings, mapping_path.as_deref(), update, delete)?;
    let out = template::make_template(&mapping, &output, !no_examples, !no_protect)?;
    println!("✓ Template written to {}", out.display());
    Ok(ExitCode::SUCCESS)
}

fn cmd_validate(
    settings: &Settings,
    input: PathBuf,
    mapping_path: Option<PathBuf>,
    delete: bool,
) -> Result<ExitCode> {
    let mapping = resolve_mapping(settings, mapping_path.as_deref(), false, delete)?;
    let bad = builder::validate_targets(&mapping);
    if !bad.is_empty() {
        println!("✗ Mapping uses unknown API field target(s): {bad:?}");
        return Ok(ExitCode::from(1));
    }
    let rows = reader::read_rows(
        &input,
        &mapping,
        Some(|m: hssk_core::events::Msg| println!("  ⚠ {}", render_en(&m))),
    )?;

    let mut valid = 0usize;
    let mut invalid = 0usize;
    for row in &rows {
        let r = coerce::coerce_row(&row.raw, &mapping, row.row_index);
        if r.ok() {
            valid += 1;
        } else {
            invalid += 1;
            let errs: Vec<String> = r.errors.iter().map(render_en).collect();
            println!("  row {}: ERROR  {}", row.row_index, errs.join("; "));
        }
        for w in &r.warnings {
            println!("  row {}: warn   {}", row.row_index, render_en(w));
        }
    }
    println!("\n{valid} valid, {invalid} invalid, {} total.", rows.len());
    Ok(if invalid == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

struct BatchArgs {
    input: PathBuf,
    mapping: Option<PathBuf>,
    commit: bool,
    limit: Option<usize>,
    delay: Option<f64>,
    yes: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchKind {
    Create,
    Update,
    Delete,
}

fn load_valid_token(settings: &Settings) -> Result<Zeroizing<String>> {
    let store = TokenStore::os_default(settings);
    let Some(token_data) = store.load_token() else {
        anyhow::bail!("No saved authentication token found. Please run `hssk login` first.");
    };
    if !token_data.is_valid(settings.token_exp_skew) {
        anyhow::bail!(
            "Saved authentication token is expired or expiring soon. Please run `hssk login` first."
        );
    }
    Ok(Zeroizing::new(token_data.token))
}

fn parse_confirm_answer(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn confirm_production_with_reader(
    action: &str,
    is_tty: bool,
    reader: &mut dyn BufRead,
) -> Result<bool> {
    println!("⚠️  PRODUCTION — this will {action} LIVE medical records.");
    if !is_tty {
        println!("Aborted (no interactive input).");
        return Ok(false);
    }
    print!("   Proceed? [y/N]: ");
    io::stdout().flush()?;

    let mut line = String::new();
    let bytes = reader.read_line(&mut line)?;
    if bytes == 0 {
        println!("Aborted (no interactive input).");
        return Ok(false);
    }
    if !parse_confirm_answer(&line) {
        println!("Aborted.");
        return Ok(false);
    }
    Ok(true)
}

fn confirm_production(action: &str) -> Result<bool> {
    let stdin = io::stdin();
    let is_tty = stdin.is_terminal();
    let mut lock = stdin.lock();
    confirm_production_with_reader(action, is_tty, &mut lock)
}

async fn cmd_batch(
    settings: &Settings,
    args: BatchArgs,
    kind: BatchKind,
    reset_ledger: bool,
    retry_pending: bool,
) -> Result<ExitCode> {
    let (confirm_action, update_flag, delete_flag) = match kind {
        BatchKind::Create => ("create", false, false),
        BatchKind::Update => ("update", true, false),
        BatchKind::Delete => ("PERMANENTLY DELETE", false, true),
    };

    let token = load_valid_token(settings)?;
    let mapping = resolve_mapping(settings, args.mapping.as_deref(), update_flag, delete_flag)?;
    let dry_run = !args.commit;

    let mut run_settings = settings.clone();
    if let Some(delay) = args.delay {
        if !delay.is_finite() || delay < 0.0 {
            anyhow::bail!("--delay must be a non-negative finite number");
        }
        run_settings.request_delay = delay;
    }

    if !dry_run && !args.yes && !confirm_production(confirm_action)? {
        return Ok(ExitCode::from(1));
    }

    let ledger_override = if reset_ledger && kind == BatchKind::Create {
        let mut led = Ledger::load(&run_settings.ledger_file()?)?;
        led.reset()?;
        Some(led)
    } else {
        None
    };

    let cancel = CancellationToken::new();
    let cancel_sig = cancel.clone();
    let sig_task = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            eprintln!("\nCancelling batch cleanly...");
            cancel_sig.cancel();
        }
    });

    let callbacks = Callbacks {
        on_progress: Arc::new(|_, _| {}),
        on_row: Arc::new(|o: RowOutcome| {
            println!(
                "  row {:<4} {:<16} {:<14} {}",
                o.row_index,
                status_token(o.status),
                o.identifier.as_deref().unwrap_or(""),
                o.message()
            );
        }),
        on_log: Arc::new(|e: LogEvent| {
            println!("  · {}", render_log_en(&e));
        }),
    };

    let opts = RunOptions {
        input_path: args.input,
        mapping,
        token,
        dry_run,
        limit: args.limit,
        settings: run_settings,
        ledger_override,
        retry_pending,
        cancel,
    };

    let summary_res = match kind {
        BatchKind::Create => runner::run(opts, callbacks).await,
        BatchKind::Update => runner::run_update(opts, callbacks).await,
        BatchKind::Delete => runner::run_delete(opts, callbacks).await,
    };
    sig_task.abort();
    let summary = summary_res?;

    println!(
        "\n{}done — {} rows",
        if dry_run { "DRY-RUN " } else { "" },
        summary.total
    );
    let mut pairs: Vec<(&str, usize)> = summary
        .counts
        .iter()
        .map(|(status, count)| (status_token(*status), *count))
        .collect();
    pairs.sort_by_key(|(name, _)| *name);
    for (name, count) in pairs {
        println!("  {name:<16} {count}");
    }
    if summary.aborted {
        println!("⚠️  Aborted: {}", summary.abort_reason);
    }
    println!("Report: {}", summary.run_dir.display());
    Ok(if summary.aborted {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    })
}

async fn cmd_run(
    settings: &Settings,
    args: BatchArgs,
    reset_ledger: bool,
    retry_pending: bool,
) -> Result<ExitCode> {
    cmd_batch(
        settings,
        args,
        BatchKind::Create,
        reset_ledger,
        retry_pending,
    )
    .await
}

async fn cmd_update(settings: &Settings, args: BatchArgs) -> Result<ExitCode> {
    cmd_batch(settings, args, BatchKind::Update, false, false).await
}

async fn cmd_delete(settings: &Settings, args: BatchArgs) -> Result<ExitCode> {
    cmd_batch(settings, args, BatchKind::Delete, false, false).await
}

fn prompt_username(default_user: Option<&str>) -> Result<Option<String>> {
    loop {
        match default_user {
            Some(def) if !def.trim().is_empty() => print!("Username [{def}]: "),
            _ => print!("Username: "),
        }
        io::stdout().flush()?;

        let mut line = String::new();
        let bytes = io::stdin().lock().read_line(&mut line)?;
        if bytes == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
        if let Some(def) = default_user
            && !def.trim().is_empty()
        {
            return Ok(Some(def.trim().to_string()));
        }
    }
}

fn prompt_secret(label: &str) -> Result<Option<Zeroizing<String>>> {
    match rpassword::prompt_password(label) {
        Ok(pw) => Ok(Some(Zeroizing::new(pw))),
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(err) if err.kind() == io::ErrorKind::Interrupted => Ok(None),
        Err(err) => Err(err.into()),
    }
}

fn prompt_otp(label: &str) -> Result<Option<Zeroizing<String>>> {
    print!("{label}");
    io::stdout().flush()?;
    let mut line = Zeroizing::new(String::new());
    let bytes = io::stdin().lock().read_line(&mut line)?;
    if bytes == 0 {
        return Ok(None);
    }
    // Preserve leading zeros; only trim whitespace/newlines.
    let trimmed = line.trim().to_string();
    Ok(Some(Zeroizing::new(trimmed)))
}

fn format_auth_err(err: &AuthError) -> String {
    match err {
        AuthError::RateLimited {
            retry_after_secs: Some(secs),
            message,
        } => format!("{message} (retry after {secs}s)"),
        AuthError::Timeout => {
            "Request timed out; sign-in outcome is unknown. Check your SMS or try again."
                .to_string()
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_production_with_reader_handles_tty_and_non_tty() {
        use std::io::Cursor;

        // Non-interactive stdin aborts even if input buffer would contain "y\n"
        let mut piped = Cursor::new(b"y\n".to_vec());
        assert!(!confirm_production_with_reader("create", false, &mut piped).unwrap());

        // Interactive EOF aborts safely
        let mut eof = Cursor::new(Vec::<u8>::new());
        assert!(!confirm_production_with_reader("create", true, &mut eof).unwrap());

        // Interactive "yes" proceeds
        let mut yes = Cursor::new(b"YES\n".to_vec());
        assert!(confirm_production_with_reader("PERMANENTLY DELETE", true, &mut yes).unwrap());

        // Interactive "no" aborts
        let mut no = Cursor::new(b"n\n".to_vec());
        assert!(!confirm_production_with_reader("update", true, &mut no).unwrap());
    }

    #[test]
    fn confirm_answer_matches_python_parity() {
        for yes in ["y", "yes", "Y", "YES", "  y  "] {
            assert!(parse_confirm_answer(yes), "expected true for {yes:?}");
        }
        for no in ["n", "no", "", "sure", "YESS"] {
            assert!(!parse_confirm_answer(no), "expected false for {no:?}");
        }
    }

    #[test]
    fn cli_parses_run_update_delete_flags() {
        let run = Cli::try_parse_from([
            "hssk",
            "run",
            "-i",
            "data.xlsx",
            "-m",
            "map.yaml",
            "--commit",
            "--limit",
            "5",
            "--delay",
            "1.5",
            "--reset-ledger",
            "--retry-pending",
            "--yes",
        ])
        .unwrap();
        match run.command {
            Commands::Run {
                input,
                mapping,
                commit,
                limit,
                delay,
                reset_ledger,
                retry_pending,
                yes,
            } => {
                assert_eq!(input, PathBuf::from("data.xlsx"));
                assert_eq!(mapping, Some(PathBuf::from("map.yaml")));
                assert!(commit);
                assert_eq!(limit, Some(5));
                assert_eq!(delay, Some(1.5));
                assert!(reset_ledger);
                assert!(retry_pending);
                assert!(yes);
            }
            _ => panic!("expected Run"),
        }

        let upd = Cli::try_parse_from(["hssk", "update", "-i", "upd.xlsx"]).unwrap();
        assert!(matches!(
            upd.command,
            Commands::Update {
                commit: false,
                yes: false,
                ..
            }
        ));

        let del =
            Cli::try_parse_from(["hssk", "delete", "-i", "del.xlsx", "--commit", "--yes"]).unwrap();
        assert!(matches!(
            del.command,
            Commands::Delete {
                commit: true,
                yes: true,
                ..
            }
        ));
    }
}
