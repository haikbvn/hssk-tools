use std::collections::HashMap;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Result;
use clap::{ArgGroup, Args, Subcommand};
use zeroize::{Zeroize, Zeroizing};

use nexa_app::AppRuntime;
use nexa_platform::CancellationToken;
use nexa_platform::config::AppSettings;
use nexa_platform::errors::AuthError;
use nexa_platform::events::{Language, LogEvent, Msg, render_en, render_log_en};
use nexa_platform::secrets::{Credentials, OtpCode, mask};
use nexa_platform::ui_settings::UiSettings;
use nexa_tool_hssk::{
    AutofillSummary, BatchMode, BatchRunRequest, Callbacks, CatalogSyncStatus, ClinicalModule,
    DEFAULT_MODULE_ID, ExecutionMode, FAILED_ROWS_FILENAME, HSSK_TOOL_ID, HsskUiSettings,
    HsskValidationService, LiveConfirmation, ModuleCapabilities, ModuleRegistry, PendingResolution,
    PendingReviewItem, PortalCheckStatus, ProfileOutcome, RowOutcome, SigninOutcome,
    TemplateCatalogOptions, TemplateMode, TemplateOptions, read_rows, status_token,
};

#[derive(Subcommand)]
pub enum HsskCommand {
    /// Sign in with HSSK username, password, and SMS/OTP code (interactive only)
    Login {
        /// Account username (skips the username prompt; password & OTP remain interactive)
        #[arg(long)]
        username: Option<String>,
    },
    /// Clear saved authentication token and cached facility profile
    Logout,
    /// List registered clinical modules and their capabilities
    Modules,
    /// Generate a blank Excel template matching the mapping
    Template {
        /// Output .xlsx path
        #[arg(short = 'o', long = "output", default_value = "hssk_template.xlsx")]
        output: PathBuf,
        /// Mapping YAML path (defaults to per-module user config)
        #[arg(short = 'm', long = "mapping")]
        mapping: Option<PathBuf>,
        /// Omit the example rows
        #[arg(long = "no-examples")]
        no_examples: bool,
        /// Skip header row protection
        #[arg(long = "no-protect")]
        no_protect: bool,
        /// Template for `nexa hssk update` (adds the medicalRecordId / 'Mã hồ sơ' column)
        #[arg(long, conflicts_with = "delete")]
        update: bool,
        /// Template for `nexa hssk delete` (2 columns: 'Mã định danh' + 'Mã hồ sơ')
        #[arg(long, conflicts_with = "update")]
        delete: bool,
        /// Force-refresh live reference catalogs from HSSK API before generating template
        #[arg(long = "refresh-catalogs")]
        refresh_catalogs: bool,
        /// Skip live catalog sync and use local cache / built-in 2025 seed catalogs only
        #[arg(long)]
        offline: bool,
        /// Clinical module identifier
        #[arg(long, value_name = "ID", default_value = DEFAULT_MODULE_ID)]
        module: String,
    },
    /// Offline mapping/data validation (no network)
    Validate {
        /// Excel file path
        #[arg(short = 'i', long = "input")]
        input: PathBuf,
        /// Mapping YAML path (defaults to per-module user config)
        #[arg(short = 'm', long = "mapping")]
        mapping: Option<PathBuf>,
        /// Validate a `nexa hssk delete` file (2-column identifier + medicalRecordId mapping)
        #[arg(long)]
        delete: bool,
        /// Clinical module identifier
        #[arg(long, value_name = "ID", default_value = DEFAULT_MODULE_ID)]
        module: String,
    },
    /// Fill blank 'Mã hồ sơ' cells from local nexa.db (or HSSK API with --online) into a new workbook
    Autofill {
        /// Input Excel file path
        #[arg(short = 'i', long = "input")]
        input: PathBuf,
        /// Output .xlsx path (defaults to <stem>_autofilled.xlsx next to input)
        #[arg(short = 'o', long = "output")]
        output: Option<PathBuf>,
        /// Mapping YAML path (defaults to per-module user config)
        #[arg(short = 'm', long = "mapping")]
        mapping: Option<PathBuf>,
        /// Fall back to throttled HSSK API lookup for rows not found in local nexa.db
        #[arg(long)]
        online: bool,
        /// Min seconds between requests for online lookup
        #[arg(long)]
        delay: Option<f64>,
        /// Clinical module identifier
        #[arg(long, value_name = "ID", default_value = DEFAULT_MODULE_ID)]
        module: String,
    },
    /// Review unconfirmed creates before allowing a retry
    Pending {
        #[command(subcommand)]
        action: PendingCommand,
    },
    /// Run the create push (dry-run by default)
    Run {
        /// Excel file path
        #[arg(short = 'i', long = "input")]
        input: PathBuf,
        /// Mapping YAML path (defaults to per-module user config)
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
        /// Clear the processed-rows ledger for this module before running
        #[arg(long = "reset-ledger")]
        reset_ledger: bool,
        /// Re-send rows a previous interrupted run left in 'pending' state
        /// (only after verifying on the website that they were NOT created)
        #[arg(long = "retry-pending")]
        retry_pending: bool,
        /// Skip the production confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Clinical module identifier
        #[arg(long, value_name = "ID", default_value = DEFAULT_MODULE_ID)]
        module: String,
    },
    /// Update existing records (dry-run by default); uses mapping.update.yaml
    Update {
        /// Excel file path
        #[arg(short = 'i', long = "input")]
        input: PathBuf,
        /// Mapping YAML path (defaults to per-module user config)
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
        /// Clinical module identifier
        #[arg(long, value_name = "ID", default_value = DEFAULT_MODULE_ID)]
        module: String,
    },
    /// Delete existing records by 'Mã hồ sơ' (dry-run by default); uses mapping.update.yaml
    Delete {
        /// Excel file path
        #[arg(short = 'i', long = "input")]
        input: PathBuf,
        /// Mapping YAML path (defaults to per-module user config)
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
        /// Clinical module identifier
        #[arg(long, value_name = "ID", default_value = DEFAULT_MODULE_ID)]
        module: String,
    },
}

#[derive(Subcommand)]
pub enum PendingCommand {
    /// List pending entries, with an optional read-only portal check
    List(PendingListArgs),
    /// Resolve one pending entry in the local ledger
    Resolve(PendingResolveArgs),
}

#[derive(Args)]
pub struct PendingListArgs {
    /// Check the portal for matching health-checkup records (read-only)
    #[arg(long)]
    verify_online: bool,
    /// Optional workbook to match ledger entries to row numbers
    #[arg(short, long, value_name = "XLSX")]
    input: Option<PathBuf>,
    /// Mapping for the optional workbook (defaults to the module mapping)
    #[arg(short, long, value_name = "PATH", requires = "input")]
    mapping: Option<PathBuf>,
    /// Minimum seconds between portal requests
    #[arg(long, value_name = "SECS")]
    delay: Option<f64>,
    #[arg(long, value_name = "ID", default_value = DEFAULT_MODULE_ID)]
    module: String,
}

#[derive(Args)]
#[command(group(ArgGroup::new("resolution").required(true).args(["mark_done", "allow_retry"])))]
pub struct PendingResolveArgs {
    /// Exact pending ledger key
    #[arg(long, value_name = "KEY", allow_hyphen_values = true)]
    key: String,
    /// Treat the create as confirmed and skip it on subsequent runs
    #[arg(long)]
    mark_done: bool,
    /// Portal record ID for offline autofill (optional)
    #[arg(long, value_name = "ID", requires = "mark_done", conflicts_with = "allow_retry", value_parser = non_blank_portal_id)]
    record_id: Option<String>,
    /// Portal patient ID (optional)
    #[arg(long, value_name = "ID", requires = "mark_done", conflicts_with = "allow_retry", value_parser = non_blank_portal_id)]
    entity_id: Option<String>,
    /// Clear the pending marker so a later normal run can attempt the create
    #[arg(long)]
    allow_retry: bool,
    /// Confirm the local ledger change without an interactive prompt
    #[arg(long)]
    yes: bool,
    #[arg(long, value_name = "ID", default_value = DEFAULT_MODULE_ID)]
    module: String,
}

fn non_blank_portal_id(value: &str) -> Result<String, &'static str> {
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        Err("ID must contain a value without control characters")
    } else {
        Ok(value.to_owned())
    }
}

pub async fn dispatch(settings: &AppSettings, command: HsskCommand) -> Result<ExitCode> {
    match command {
        HsskCommand::Login { username } => cmd_login(settings, username).await,
        HsskCommand::Logout => cmd_logout(settings),
        HsskCommand::Modules => cmd_modules(),
        HsskCommand::Template {
            output,
            mapping,
            no_examples,
            no_protect,
            update,
            delete,
            refresh_catalogs,
            offline,
            module,
        } => {
            cmd_template(
                settings,
                &module,
                output,
                mapping,
                no_examples,
                no_protect,
                update,
                delete,
                refresh_catalogs,
                offline,
            )
            .await
        }
        HsskCommand::Validate {
            input,
            mapping,
            delete,
            module,
        } => cmd_validate(settings, &module, input, mapping, delete),
        HsskCommand::Autofill {
            input,
            output,
            mapping,
            online,
            delay,
            module,
        } => {
            cmd_autofill(
                settings,
                AutofillArgs {
                    module,
                    input,
                    output,
                    mapping,
                    online,
                    delay,
                },
            )
            .await
        }
        HsskCommand::Pending { action } => match action {
            PendingCommand::List(args) => cmd_pending_list(settings, args).await,
            PendingCommand::Resolve(args) => {
                let stdin = io::stdin();
                cmd_pending_resolve(settings, args, stdin.is_terminal(), &mut stdin.lock())
            }
        },
        HsskCommand::Run {
            input,
            mapping,
            commit,
            limit,
            delay,
            reset_ledger,
            retry_pending,
            yes,
            module,
        } => {
            cmd_batch(
                settings,
                BatchArgs {
                    module,
                    input,
                    mapping,
                    commit,
                    limit,
                    delay,
                    yes,
                },
                BatchMode::Create,
                reset_ledger,
                retry_pending,
            )
            .await
        }
        HsskCommand::Update {
            input,
            mapping,
            commit,
            limit,
            delay,
            yes,
            module,
        } => {
            cmd_batch(
                settings,
                BatchArgs {
                    module,
                    input,
                    mapping,
                    commit,
                    limit,
                    delay,
                    yes,
                },
                BatchMode::Update,
                false,
                false,
            )
            .await
        }
        HsskCommand::Delete {
            input,
            mapping,
            commit,
            limit,
            delay,
            yes,
            module,
        } => {
            cmd_batch(
                settings,
                BatchArgs {
                    module,
                    input,
                    mapping,
                    commit,
                    limit,
                    delay,
                    yes,
                },
                BatchMode::Delete,
                false,
                false,
            )
            .await
        }
    }
}

async fn cmd_login(settings: &AppSettings, username_arg: Option<String>) -> Result<ExitCode> {
    let runtime = AppRuntime::open(settings)?;
    let session_service = runtime.hssk().session_service();
    let mut ui_settings = UiSettings::load(settings).unwrap_or_default();
    let mut hssk_ui: HsskUiSettings = ui_settings.get_tool_settings(HSSK_TOOL_ID);

    let username = match username_arg
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(u) => u,
        None => match prompt_username(hssk_ui.last_username.as_deref())? {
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

    println!("  Signing in...");
    let outcome = match session_service.initiate_signin_outcome(&creds).await {
        Ok(outcome) => outcome,
        Err(err) => {
            creds.zeroize();
            return Err(anyhow::anyhow!(format_auth_err(&err)));
        }
    };

    let session = match outcome {
        SigninOutcome::Authenticated(token_data) => {
            creds.zeroize();
            session_service
                .commit_authenticated_session(token_data)
                .await
                .map_err(|err| anyhow::anyhow!(format_auth_err(&err)))?
        }
        SigninOutcome::OtpRequired(challenge) => {
            println!("  OTP sent to {}.", challenge.masked_phone);
            const MAX_OTP_ATTEMPTS: usize = 3;
            let mut attempt = 1;
            let session = loop {
                let mut otp_raw = match prompt_otp("OTP code: ")? {
                    Some(code) => code,
                    None => {
                        creds.zeroize();
                        eprintln!("Cancelled.");
                        return Ok(ExitCode::from(130));
                    }
                };
                let mut otp = OtpCode::new(otp_raw.as_str());
                otp_raw.zeroize();

                println!("  Verifying OTP...");
                let session_res = session_service.verify_otp_and_commit(&creds, &otp).await;
                otp.zeroize();
                match session_res {
                    Ok(session) => break session,
                    Err(AuthError::OtpRejected { .. }) if attempt < MAX_OTP_ATTEMPTS => {
                        attempt += 1;
                        eprintln!(
                            "  OTP incorrect — check SMS (keep leading zeros). Attempt {attempt}/{MAX_OTP_ATTEMPTS}"
                        );
                    }
                    Err(err) => {
                        creds.zeroize();
                        return Err(anyhow::anyhow!(format_auth_err(&err)));
                    }
                }
            };
            creds.zeroize();
            session
        }
    };

    hssk_ui.last_username = Some(username);
    if let Err(err) = ui_settings
        .set_tool_settings(HSSK_TOOL_ID, &hssk_ui)
        .and_then(|()| ui_settings.save(settings))
    {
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

fn cmd_logout(settings: &AppSettings) -> Result<ExitCode> {
    let runtime = AppRuntime::open(settings)?;
    runtime
        .hssk()
        .session_service()
        .logout()
        .map_err(|err| anyhow::anyhow!(format_auth_err(&err)))?;
    println!("✓ Signed out and local credentials cleared.");
    Ok(ExitCode::SUCCESS)
}

fn format_capabilities(caps: ModuleCapabilities) -> String {
    let mut labels = Vec::new();
    if caps.supports_create {
        labels.push("create");
    }
    if caps.supports_update {
        labels.push("update");
    }
    if caps.supports_delete {
        labels.push("delete");
    }
    if caps.supports_export {
        labels.push("export");
    }
    if caps.supports_autofill {
        labels.push("autofill");
    }
    if labels.is_empty() {
        "none".to_string()
    } else {
        labels.join(", ")
    }
}

pub fn format_modules_list(registry: &ModuleRegistry) -> String {
    let modules = registry.list();
    if modules.is_empty() {
        return "No modules registered.".to_string();
    }

    let mut lines = vec![format!(
        "{:<18} {:<24} {}",
        "ID", "DISPLAY NAME", "CAPABILITIES"
    )];
    for module in modules {
        let caps = format_capabilities(module.capabilities());
        lines.push(format!(
            "{:<18} {:<24} {}",
            module.id(),
            module.display_name(Language::En),
            caps
        ));
        let desc = module.description(Language::En);
        if !desc.trim().is_empty() {
            lines.push(format!("  {desc}"));
        }
    }
    lines.join("\n")
}

fn cmd_modules() -> Result<ExitCode> {
    let registry = ModuleRegistry::with_builtin_modules();
    println!("{}", format_modules_list(&registry));
    Ok(ExitCode::SUCCESS)
}

fn ensure_mode_supported(module: &dyn ClinicalModule, mode: BatchMode) -> Result<()> {
    let caps = module.capabilities();
    let supported = match mode {
        BatchMode::Create => caps.supports_create,
        BatchMode::Update => caps.supports_update,
        BatchMode::Delete => caps.supports_delete,
    };
    if !supported {
        anyhow::bail!(
            "Module '{}' does not support {} operations.",
            module.id(),
            mode.as_kind_str()
        );
    }
    Ok(())
}

fn ensure_autofill_supported(module: &dyn ClinicalModule) -> Result<()> {
    if !module.capabilities().supports_autofill {
        anyhow::bail!(
            "Module '{}' does not support record-ID autofill.",
            module.id()
        );
    }
    Ok(())
}

fn validate_delay(delay: Option<f64>) -> Result<()> {
    if let Some(delay) = delay
        && (!delay.is_finite() || delay < 0.0)
    {
        anyhow::bail!("--delay must be a non-negative finite number");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn cmd_template(
    settings: &AppSettings,
    module_id: &str,
    output: PathBuf,
    mapping_path: Option<PathBuf>,
    no_examples: bool,
    no_protect: bool,
    update: bool,
    delete: bool,
    refresh_catalogs: bool,
    offline: bool,
) -> Result<ExitCode> {
    let (template_mode, batch_mode) = if delete {
        (TemplateMode::Delete, BatchMode::Delete)
    } else if update {
        (TemplateMode::Update, BatchMode::Update)
    } else {
        (TemplateMode::Create, BatchMode::Create)
    };

    let runtime = AppRuntime::open(settings)?;
    let hssk = runtime.hssk();
    let module = hssk.registry().resolve(module_id)?;
    ensure_mode_supported(&*module, batch_mode)?;

    let batch_service = hssk.batch_service();
    let mapping = batch_service.mapping_service().load_for_template_mode(
        &*module,
        template_mode,
        mapping_path.as_deref(),
    )?;

    let token = if offline {
        None
    } else {
        hssk.session_service().load_valid_token().ok()
    };

    let result = batch_service
        .generate_template_async(
            module.id(),
            &output,
            &mapping,
            TemplateOptions {
                mode: template_mode,
                examples: !no_examples,
                protect: !no_protect,
                brand_label: Some("HSSK"),
            },
            TemplateCatalogOptions {
                refresh_catalogs,
                offline,
            },
            token.as_deref().map(|z| z.as_str()),
        )
        .await?;

    println!("✓ Template written to {}", result.path.display());
    match result.catalog_status {
        CatalogSyncStatus::NotApplicable => {}
        CatalogSyncStatus::SyncedLive { fetched_at } => {
            println!("  Catalogs: synced live from HSSK API ({fetched_at}).");
        }
        CatalogSyncStatus::CachedFresh { fetched_at } => {
            println!("  Catalogs: using fresh local cache ({fetched_at}).");
        }
        CatalogSyncStatus::OfflineSeedFallback {
            reason: Some(reason),
        } => {
            println!("  Catalogs: offline/built-in 2025 seed ({reason}).");
        }
        CatalogSyncStatus::OfflineSeedFallback { reason: None } => {
            println!("  Catalogs: offline/built-in 2025 seed.");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_validate(
    settings: &AppSettings,
    module_id: &str,
    input: PathBuf,
    mapping_path: Option<PathBuf>,
    delete: bool,
) -> Result<ExitCode> {
    let mode = if delete {
        BatchMode::Delete
    } else {
        BatchMode::Create
    };
    let runtime = AppRuntime::open(settings)?;
    let hssk = runtime.hssk();
    let module = hssk.registry().resolve(module_id)?;
    ensure_mode_supported(&*module, mode)?;

    let cached_profile = hssk.session_service().load_cached_profile();
    let expected_facility_id = cached_profile
        .as_ref()
        .and_then(|p| p.healthfacilities_id.as_deref());
    let report = HsskValidationService::validate_with_profile_for_facility(
        hssk.mapping_service(),
        &*module,
        mode,
        &input,
        mapping_path.as_deref(),
        expected_facility_id,
    )?;

    for msg in &report.header_warnings {
        println!("  ⚠ {}", render_en(msg));
    }

    for row in &report.rows {
        if !row.ok() {
            let errs: Vec<String> = row.errors.iter().map(render_en).collect();
            println!("  row {}: ERROR  {}", row.row_index, errs.join("; "));
        }
        for w in &row.warnings {
            println!("  row {}: warn   {}", row.row_index, render_en(w));
        }
    }

    println!(
        "\n{} valid, {} invalid, {} total.",
        report.valid_rows, report.invalid_rows, report.total_rows
    );
    Ok(if report.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

struct AutofillArgs {
    module: String,
    input: PathBuf,
    output: Option<PathBuf>,
    mapping: Option<PathBuf>,
    online: bool,
    delay: Option<f64>,
}

fn format_autofill_summary(summary: &AutofillSummary) -> String {
    format!(
        "✓ Autofilled workbook written to {}\n  total: {}, matched: {} (offline: {}, online: {}), already filled: {}, unmatched: {}",
        summary.output_path.display(),
        summary.total_rows,
        summary.matched,
        summary.matched_offline,
        summary.matched_online,
        summary.already_filled,
        summary.unmatched
    )
}

async fn cmd_autofill(settings: &AppSettings, args: AutofillArgs) -> Result<ExitCode> {
    let runtime = AppRuntime::open(settings)?;
    let hssk = runtime.hssk();
    let module = hssk.registry().resolve(&args.module)?;
    ensure_autofill_supported(&*module)?;

    if args.online {
        validate_delay(args.delay)?;
    }

    let service = hssk.autofill_service();

    let summary = if args.online {
        let cancel = CancellationToken::new();
        let cancel_sig = cancel.clone();
        let sig_task = tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                eprintln!("\nCancelling autofill cleanly...");
                cancel_sig.cancel();
            }
        });

        let summary_res = service
            .autofill_workbook_online(
                &*module,
                &args.input,
                args.output.as_deref(),
                args.mapping.as_deref(),
                None,
                None,
                args.delay,
                cancel,
            )
            .await;
        sig_task.abort();
        summary_res?
    } else {
        service.autofill_workbook(
            &*module,
            &args.input,
            args.output.as_deref(),
            args.mapping.as_deref(),
        )?
    };

    println!("{}", format_autofill_summary(&summary));
    Ok(ExitCode::SUCCESS)
}

fn terminal_value(value: &str) -> String {
    let mut display = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_control() {
            display.extend(ch.escape_debug());
        } else {
            display.push(ch);
        }
    }
    display
}

/// Quote one shell argument using the platform's interactive shell syntax.
fn pending_shell_arg(value: &str) -> Option<String> {
    if value.chars().any(char::is_control) {
        return None;
    }
    let apostrophe = if cfg!(windows) { "''" } else { "'\"'\"'" };
    Some(format!("'{}'", value.replace('\'', apostrophe)))
}

fn pending_resolve_hint(module: &str, item: &PendingReviewItem) -> Option<String> {
    let key = pending_shell_arg(&item.entry.dedup_key)?;
    let module = pending_shell_arg(module)?;
    let command = format!("nexa hssk pending resolve --module={module} --key={key}");
    match &item.portal_status {
        PortalCheckStatus::FoundUnique {
            patient_id,
            record_id,
            ..
        } => {
            let entity = pending_shell_arg(patient_id)?;
            let record = match record_id {
                Some(id) => format!(" --record-id={}", pending_shell_arg(id)?),
                None => String::new(),
            };
            Some(format!(
                "{command} --mark-done --entity-id={entity}{record}"
            ))
        }
        PortalCheckStatus::NotFoundOnDate { .. } => Some(format!("{command} --allow-retry")),
        _ => None,
    }
}

fn pending_portal_verdict(status: &PortalCheckStatus) -> String {
    match status {
        PortalCheckStatus::Unchecked => "Unchecked".into(),
        PortalCheckStatus::FoundUnique {
            record_id,
            exam_date_ymd,
            ..
        } => {
            let record = record_id
                .as_deref()
                .map(terminal_value)
                .unwrap_or_else(|| "unavailable".into());
            format!("Found one checkup on {exam_date_ymd} (record ID {record}).")
        }
        PortalCheckStatus::NotFoundOnDate {
            patient_id: None, ..
        } => "No matching patient found. Portal records may take time to appear.".into(),
        PortalCheckStatus::NotFoundOnDate {
            exam_date_ymd,
            total_records_checked,
            ..
        } => match exam_date_ymd {
            Some(date) => {
                format!("No checkup found on {date} (checked {total_records_checked} records).")
            }
            None => "The portal returned no records for this patient.".into(),
        },
        PortalCheckStatus::AmbiguousOrIncomplete { reason } => {
            format!("Manual check needed. {reason}")
        }
        PortalCheckStatus::Error { message } => (*message).into(),
    }
}

async fn cmd_pending_list(settings: &AppSettings, args: PendingListArgs) -> Result<ExitCode> {
    let runtime = AppRuntime::open(settings)?;
    let hssk = runtime.hssk();
    let module = hssk.registry().resolve(&args.module)?;
    ensure_mode_supported(&*module, BatchMode::Create)?;
    let review = hssk.pending_review_service();
    if args.verify_online {
        validate_delay(args.delay)?;
    }
    let mut worksheet_rows: HashMap<_, Vec<_>> = HashMap::new();
    if let Some(input) = args.input {
        let mapping = hssk.mapping_service().load_for_mode(
            &*module,
            BatchMode::Create,
            args.mapping.as_deref(),
        )?;
        let rows = read_rows::<fn(Msg)>(&input, &mapping, None)?;
        let operation = module.make_batch_op(BatchMode::Create, mapping)?;
        for row in rows {
            worksheet_rows
                .entry(operation.dedup_key(&row))
                .or_default()
                .push(row.row_index);
        }
    }
    let (items, aborted) = if args.verify_online {
        let cancel = CancellationToken::new();
        let signal_cancel = cancel.clone();
        let signal = tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                signal_cancel.cancel();
            }
        });
        let result = review
            .verify_pending_online(module.id(), args.delay, cancel)
            .await;
        signal.abort();
        let report = result?;
        (report.items, report.aborted_reason)
    } else {
        (review.list_pending(module.id())?, None)
    };

    if items.is_empty() {
        println!("No pending ledger entries for module '{}'.", module.id());
        return Ok(ExitCode::SUCCESS);
    }
    if args.verify_online {
        println!(
            "Portal results are advisory. Check portal visibility and the facility before allowing a retry."
        );
    }
    for item in items {
        let entry = &item.entry;
        println!(
            "{}  updated_at={:.3}  diagnostic={}  run={}",
            terminal_value(&entry.dedup_key),
            entry.updated_at,
            terminal_value(entry.last_error_code.as_deref().unwrap_or("–")),
            terminal_value(entry.last_run_id.as_deref().unwrap_or("–")),
        );
        if let Some(rows) = worksheet_rows.get(&entry.dedup_key) {
            println!("  Workbook rows: {rows:?}");
        }
        if args.verify_online {
            println!("  {}", pending_portal_verdict(&item.portal_status));
            if let Some(hint) = pending_resolve_hint(module.id(), &item) {
                if cfg!(windows) {
                    println!("  PowerShell: {hint}");
                } else {
                    println!("  {hint}");
                }
            }
        }
    }
    if let Some(reason) = aborted {
        eprintln!("{reason}");
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

fn confirm_pending_resolution(yes: bool, is_tty: bool, reader: &mut dyn BufRead) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    if !is_tty {
        println!("Aborted (no interactive input; pass --yes to confirm).");
        return Ok(false);
    }
    print!("Apply this ledger change? [y/N]: ");
    io::stdout().flush()?;
    let mut answer = String::new();
    let confirmed = reader.read_line(&mut answer)? != 0 && parse_confirm_answer(&answer);
    if !confirmed {
        println!("Aborted.");
    }
    Ok(confirmed)
}

fn cmd_pending_resolve(
    settings: &AppSettings,
    args: PendingResolveArgs,
    is_tty: bool,
    reader: &mut dyn BufRead,
) -> Result<ExitCode> {
    let runtime = AppRuntime::open(settings)?;
    cmd_pending_resolve_with_runtime(&runtime, args, is_tty, reader)
}

fn cmd_pending_resolve_with_runtime(
    runtime: &AppRuntime,
    args: PendingResolveArgs,
    is_tty: bool,
    reader: &mut dyn BufRead,
) -> Result<ExitCode> {
    let hssk = runtime.hssk();
    let module = hssk.registry().resolve(&args.module)?;
    ensure_mode_supported(&*module, BatchMode::Create)?;
    let batch = hssk.batch_service();
    let Some(entry) = batch
        .list_pending_ledger(module.id())?
        .into_iter()
        .find(|entry| entry.dedup_key == args.key)
    else {
        anyhow::bail!("The selected key is not pending. Run `nexa hssk pending list` to refresh.");
    };
    let action = if args.mark_done {
        "Mark done and skip in future runs"
    } else {
        "Clear the pending entry to allow a future retry"
    };
    println!(
        "{action}\n  {}  {}  updated_at={:.3}",
        entry.namespace,
        terminal_value(&entry.dedup_key),
        entry.updated_at
    );
    if !confirm_pending_resolution(args.yes, is_tty, reader)? {
        return Ok(ExitCode::FAILURE);
    }
    let missing_record_id = args.mark_done && args.record_id.is_none();
    let resolution = if args.mark_done {
        PendingResolution::MarkDone {
            entity_id: args.entity_id,
            record_id: args.record_id,
        }
    } else {
        PendingResolution::AllowRetry
    };
    let report = batch.apply_pending_resolutions(module.id(), &[(entry, resolution)])?;
    if let Some(error) = report.failure {
        return Err(error.into());
    }
    if report.applied != 1 {
        anyhow::bail!("The pending attempt changed. Run `nexa hssk pending list` to refresh.");
    }
    println!("Ledger entry updated.");
    if missing_record_id {
        println!("No record ID was saved. Use `nexa hssk autofill --online` to look it up.");
    }
    Ok(ExitCode::SUCCESS)
}

struct BatchArgs {
    module: String,
    input: PathBuf,
    mapping: Option<PathBuf>,
    commit: bool,
    limit: Option<usize>,
    delay: Option<f64>,
    yes: bool,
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

/// Gate live execution behind `--commit` AND explicit confirmation (`--yes` or interactive `y`).
fn resolve_execution_mode_with_reader(
    commit: bool,
    yes: bool,
    action: &str,
    is_tty: bool,
    reader: &mut dyn BufRead,
) -> Result<Option<ExecutionMode>> {
    if !commit {
        return Ok(Some(ExecutionMode::DryRun));
    }
    if yes {
        return Ok(Some(ExecutionMode::Live(
            LiveConfirmation::from_cli_commit_confirmed(),
        )));
    }
    if confirm_production_with_reader(action, is_tty, reader)? {
        Ok(Some(ExecutionMode::Live(
            LiveConfirmation::from_cli_commit_confirmed(),
        )))
    } else {
        Ok(None)
    }
}

fn confirm_reset_ledger_with_reader(is_tty: bool, reader: &mut dyn BufRead) -> Result<bool> {
    println!(
        "⚠️  --reset-ledger will clear the deduplication ledger for this module before running."
    );
    if !is_tty {
        println!("Aborted (no interactive input; pass --yes to confirm --reset-ledger).");
        return Ok(false);
    }
    print!("   Reset deduplication ledger and continue? [y/N]: ");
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

fn resolve_reset_ledger_confirmation_with_reader(
    reset_ledger: bool,
    yes: bool,
    is_tty: bool,
    reader: &mut dyn BufRead,
) -> Result<bool> {
    if !reset_ledger || yes {
        return Ok(true);
    }
    confirm_reset_ledger_with_reader(is_tty, reader)
}

fn resolve_reset_ledger_confirmation(reset_ledger: bool, yes: bool) -> Result<bool> {
    if !reset_ledger || yes {
        return Ok(true);
    }
    let stdin = io::stdin();
    let is_tty = stdin.is_terminal();
    let mut lock = stdin.lock();
    resolve_reset_ledger_confirmation_with_reader(reset_ledger, yes, is_tty, &mut lock)
}

fn resolve_execution_mode(commit: bool, yes: bool, action: &str) -> Result<Option<ExecutionMode>> {
    let stdin = io::stdin();
    let is_tty = stdin.is_terminal();
    let mut lock = stdin.lock();
    resolve_execution_mode_with_reader(commit, yes, action, is_tty, &mut lock)
}

async fn cmd_batch(
    settings: &AppSettings,
    args: BatchArgs,
    batch_mode: BatchMode,
    reset_ledger: bool,
    retry_pending: bool,
) -> Result<ExitCode> {
    let confirm_action = match batch_mode {
        BatchMode::Create => "create",
        BatchMode::Update => "update",
        BatchMode::Delete => "PERMANENTLY DELETE",
    };

    validate_delay(args.delay)?;

    let runtime = AppRuntime::open(settings)?;
    let hssk = runtime.hssk();
    let module = hssk.registry().resolve(&args.module)?;
    ensure_mode_supported(&*module, batch_mode)?;

    let token_data = hssk.session_service().load_valid_token_data()?;

    // Pre-validate mapping resolution before asking for live confirmation.
    let _ = hssk
        .mapping_service()
        .load_for_mode(&*module, batch_mode, args.mapping.as_deref())?;

    let reset_ledger = reset_ledger && batch_mode == BatchMode::Create;
    if batch_mode == BatchMode::Create && retry_pending {
        let pending = hssk.batch_service().pending_ledger_count(&args.module)?;
        println!(
            "Module has {pending} pending ledger entries. Use `nexa hssk pending list` to review before retrying."
        );
    }
    let Some(execution_mode) = resolve_execution_mode(args.commit, args.yes, confirm_action)?
    else {
        return Ok(ExitCode::from(1));
    };
    if !resolve_reset_ledger_confirmation(reset_ledger, args.yes)? {
        return Ok(ExitCode::from(1));
    }
    let dry_run = execution_mode.is_dry_run();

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

    let req = BatchRunRequest {
        module_id: module.id().to_string(),
        batch_mode,
        input_path: args.input,
        explicit_mapping: args.mapping,
        execution_mode,
        limit: args.limit,
        delay_override: args.delay,
        retry_pending,
        reset_ledger,
        token: Some(Zeroizing::new(token_data.token)),
        token_exp_unix: token_data.exp,
        profile: None,
        cancel,
    };

    let outcome_res = hssk.batch_service().run_batch(req, callbacks).await;
    sig_task.abort();
    let outcome = outcome_res?;
    let summary = &outcome.summary;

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
    println!("Report: {}", outcome.run_dir.display());
    if outcome.has_failed_rows_xlsx {
        println!(
            "Failed rows workbook: {}",
            outcome.run_dir.join(FAILED_ROWS_FILENAME).display()
        );
    }

    Ok(if summary.aborted {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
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

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use nexa_platform::secrets::InMemorySecretStore;
    use std::io::Cursor;
    use tempfile::TempDir;

    #[test]
    fn pending_cli_requires_one_resolution_and_limits_record_options_to_mark_done() {
        let parse = |args: &[&str]| {
            crate::Cli::try_parse_from(
                ["nexa", "hssk", "pending"]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
        };
        assert!(parse(&["list"]).is_ok());
        assert!(parse(&["list", "--input", "file.xlsx", "--mapping", "mapping.yaml"]).is_ok());
        assert!(parse(&["resolve", "--key", "id|", "--mark-done"]).is_ok());
        assert!(
            parse(&[
                "resolve",
                "--key",
                "id|",
                "--mark-done",
                "--record-id",
                "007"
            ])
            .is_ok()
        );
        assert!(parse(&["resolve", "--key", "id|", "--allow-retry"]).is_ok());
        for args in [
            vec!["resolve", "--key", "id|"],
            vec!["resolve", "--key", "id|", "--mark-done", "--allow-retry"],
            vec![
                "resolve",
                "--key",
                "id|",
                "--allow-retry",
                "--record-id",
                "42",
            ],
            vec![
                "resolve",
                "--key",
                "id|",
                "--allow-retry",
                "--entity-id",
                "42",
            ],
            vec!["resolve", "--key", "id|", "--mark-done", "--record-id", " "],
        ] {
            assert!(parse(&args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn pending_resolution_checks_interactive_confirmation_and_fails_on_non_pending_key() {
        let dir = TempDir::new().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let runtime =
            AppRuntime::open_with_secrets(&settings, Arc::new(InMemorySecretStore::new())).unwrap();
        let ns = "hssk:health-checkup";
        runtime.store().mark_pending(ns, "test|", 1.0).unwrap();
        let args = |yes| PendingResolveArgs {
            key: "test|".into(),
            mark_done: true,
            record_id: None,
            entity_id: None,
            allow_retry: false,
            yes,
            module: DEFAULT_MODULE_ID.into(),
        };
        for (tty, answer) in [(false, "yes\n"), (true, ""), (true, "n\n")] {
            assert_eq!(
                cmd_pending_resolve_with_runtime(
                    &runtime,
                    args(false),
                    tty,
                    &mut Cursor::new(answer)
                )
                .unwrap(),
                ExitCode::FAILURE
            );
        }
        assert_eq!(runtime.store().count_pending(ns).unwrap(), 1);
        assert_eq!(
            cmd_pending_resolve_with_runtime(&runtime, args(false), true, &mut Cursor::new("y\n"))
                .unwrap(),
            ExitCode::SUCCESS
        );
        let err =
            cmd_pending_resolve_with_runtime(&runtime, args(true), false, &mut Cursor::new(""))
                .unwrap_err();
        assert!(err.to_string().contains("is not pending"));
        assert_eq!(runtime.store().count_pending(ns).unwrap(), 0);
        assert_eq!(runtime.store().lookup_record_id(ns, "test|").unwrap(), None);
        assert!(confirm_pending_resolution(true, false, &mut Cursor::new("")).unwrap());
    }

    #[test]
    fn pending_hint_quotes_shell_values_and_never_emits_control_characters() {
        assert_eq!(pending_shell_arg("key|date").as_deref(), Some("'key|date'"));
        let quoted = pending_shell_arg("o'ha|date").unwrap();
        if cfg!(windows) {
            assert_eq!(quoted, "'o''ha|date'");
        } else {
            assert_eq!(quoted, "'o'\"'\"'ha|date'");
        }
        assert_eq!(pending_shell_arg("key\x1b|"), None);
        assert_eq!(terminal_value("a\x1b\n"), r"a\u{1b}\n");
        assert_eq!(
            terminal_value(r"key\|with'apostrophe|"),
            r"key\|with'apostrophe|"
        );
    }

    #[test]
    fn confirm_production_with_reader_handles_tty_and_non_tty() {
        let mut piped = Cursor::new(b"y\n".to_vec());
        assert!(!confirm_production_with_reader("create", false, &mut piped).unwrap());

        let mut eof = Cursor::new(Vec::<u8>::new());
        assert!(!confirm_production_with_reader("create", true, &mut eof).unwrap());

        let mut yes = Cursor::new(b"YES\n".to_vec());
        assert!(confirm_production_with_reader("PERMANENTLY DELETE", true, &mut yes).unwrap());

        let mut no = Cursor::new(b"n\n".to_vec());
        assert!(!confirm_production_with_reader("update", true, &mut no).unwrap());
    }

    #[test]
    fn confirm_answer_matches_parity() {
        for yes in ["y", "yes", "Y", "YES", "  y  "] {
            assert!(parse_confirm_answer(yes), "expected true for {yes:?}");
        }
        for no in ["n", "no", "", "sure", "YESS"] {
            assert!(!parse_confirm_answer(no), "expected false for {no:?}");
        }
    }

    #[test]
    fn execution_mode_gating_enforces_commit_and_confirmation() {
        let mut r = Cursor::new(b"y\n".to_vec());
        let dry = resolve_execution_mode_with_reader(false, true, "create", true, &mut r)
            .unwrap()
            .unwrap();
        assert!(dry.is_dry_run());

        let mut r = Cursor::new(Vec::<u8>::new());
        let live_yes = resolve_execution_mode_with_reader(true, true, "create", false, &mut r)
            .unwrap()
            .unwrap();
        assert!(live_yes.is_live());

        let mut r = Cursor::new(b"y\n".to_vec());
        assert!(
            resolve_execution_mode_with_reader(true, false, "create", false, &mut r)
                .unwrap()
                .is_none()
        );

        let mut r = Cursor::new(b"y\n".to_vec());
        let live_prompt = resolve_execution_mode_with_reader(true, false, "update", true, &mut r)
            .unwrap()
            .unwrap();
        assert!(live_prompt.is_live());

        let mut r = Cursor::new(b"n\n".to_vec());
        assert!(
            resolve_execution_mode_with_reader(true, false, "delete", true, &mut r)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn reset_ledger_confirmation_gating_works_even_on_dry_run() {
        let mut r = Cursor::new(b"y\n".to_vec());
        assert!(
            resolve_reset_ledger_confirmation_with_reader(false, false, false, &mut r).unwrap()
        );

        let mut r = Cursor::new(Vec::<u8>::new());
        assert!(resolve_reset_ledger_confirmation_with_reader(true, true, false, &mut r).unwrap());

        let mut r = Cursor::new(b"y\n".to_vec());
        assert!(
            !resolve_reset_ledger_confirmation_with_reader(true, false, false, &mut r).unwrap()
        );

        let mut r = Cursor::new(Vec::<u8>::new());
        assert!(!resolve_reset_ledger_confirmation_with_reader(true, false, true, &mut r).unwrap());

        let mut r = Cursor::new(b"n\n".to_vec());
        assert!(!resolve_reset_ledger_confirmation_with_reader(true, false, true, &mut r).unwrap());

        let mut r = Cursor::new(b"yes\n".to_vec());
        assert!(resolve_reset_ledger_confirmation_with_reader(true, false, true, &mut r).unwrap());
    }

    #[test]
    fn format_modules_list_includes_health_checkup_and_capabilities() {
        assert_eq!(DEFAULT_MODULE_ID, "health-checkup");
        let registry = ModuleRegistry::with_builtin_modules();
        assert_eq!(registry.len(), 1);
        let output = format_modules_list(&registry);
        assert!(output.contains("health-checkup"));
        assert!(output.contains("Health Checkup Results"));
        assert!(output.contains("create, delete, autofill"));
    }

    #[test]
    fn validate_delay_and_format_autofill_summary_work() {
        assert!(validate_delay(None).is_ok());
        assert!(validate_delay(Some(0.0)).is_ok());
        assert!(validate_delay(Some(2.5)).is_ok());
        assert!(validate_delay(Some(-0.1)).is_err());
        assert!(validate_delay(Some(f64::NAN)).is_err());
        assert!(validate_delay(Some(f64::INFINITY)).is_err());
        assert!(validate_delay(Some(f64::NEG_INFINITY)).is_err());

        let summary = AutofillSummary {
            total_rows: 10,
            matched: 7,
            matched_offline: 4,
            matched_online: 3,
            already_filled: 2,
            unmatched: 1,
            output_path: PathBuf::from("out_autofilled.xlsx"),
        };
        let rendered = format_autofill_summary(&summary);
        assert!(rendered.contains("out_autofilled.xlsx"));
        assert!(rendered.contains("total: 10"));
        assert!(rendered.contains("matched: 7 (offline: 4, online: 3)"));
        assert!(rendered.contains("already filled: 2"));
        assert!(rendered.contains("unmatched: 1"));
    }

    #[tokio::test]
    async fn template_validate_and_autofill_work_end_to_end_offline() {
        let dir = TempDir::new().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));

        let tpl_path = dir.path().join("tpl.xlsx");
        let code = cmd_template(
            &settings,
            DEFAULT_MODULE_ID,
            tpl_path.clone(),
            None,
            false,
            false,
            false,
            false,
            false,
            true,
        )
        .await
        .unwrap();
        assert_eq!(code, ExitCode::SUCCESS);
        assert!(tpl_path.is_file());

        let val_code =
            cmd_validate(&settings, DEFAULT_MODULE_ID, tpl_path.clone(), None, false).unwrap();
        assert_eq!(val_code, ExitCode::SUCCESS);

        let del_tpl_path = dir.path().join("del_tpl.xlsx");
        let del_code = cmd_template(
            &settings,
            DEFAULT_MODULE_ID,
            del_tpl_path.clone(),
            None,
            false,
            false,
            false,
            true,
            false,
            true,
        )
        .await
        .unwrap();
        assert_eq!(del_code, ExitCode::SUCCESS);
        assert!(del_tpl_path.is_file());

        let af_out = dir.path().join("tpl_out.xlsx");
        let af_code = cmd_autofill(
            &settings,
            AutofillArgs {
                module: DEFAULT_MODULE_ID.to_string(),
                input: del_tpl_path,
                output: Some(af_out.clone()),
                mapping: None,
                online: false,
                delay: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(af_code, ExitCode::SUCCESS);
        assert!(af_out.is_file());
    }

    #[tokio::test]
    async fn cmd_autofill_online_rejects_invalid_delay() {
        let dir = TempDir::new().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let err = cmd_autofill(
            &settings,
            AutofillArgs {
                module: DEFAULT_MODULE_ID.to_string(),
                input: dir.path().join("missing.xlsx"),
                output: None,
                mapping: None,
                online: true,
                delay: Some(-1.0),
            },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("--delay"));
    }
}
