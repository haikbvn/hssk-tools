use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use zeroize::{Zeroize, Zeroizing};

use hssk_core::auth::{
    AuthClient, Credentials, OtpCode, ProfileOutcome, TokenStore, clear_profile, mask,
};
use hssk_core::config::Settings;
use hssk_core::errors::AuthError;
use hssk_core::events::render_en;
use hssk_core::excel::{coerce, reader, template};
use hssk_core::logging::init_logging;
use hssk_core::mapping::{MappingConfig, filter_for_delete, load_mapping};
use hssk_core::payload::builder;
use hssk_core::ui_settings::UiSettings;

#[derive(Parser)]
#[command(
    name = "hssk",
    version = hssk_core::crate_version(),
    about = "HSSK Portal CLI — sign in, generate Excel templates, and validate workbooks"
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
