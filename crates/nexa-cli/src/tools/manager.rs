use std::io::{self, BufRead, IsTerminal, Write};
use std::process::ExitCode;

use anyhow::Result;
use clap::Subcommand;

use nexa_app::{AppRuntime, ManagedToolSnapshot, ToolResetScope, ToolResetSummary};
use nexa_platform::config::AppSettings;
use nexa_platform::errors::NexaError;
use nexa_platform::events::Language;
use nexa_sdk::{AuthRequirement, ToolAuthStatus, ToolCategory};

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum ToolsAction {
    /// List registered Nexa tools and their curation status
    List {
        /// Show only enabled tools
        #[arg(long, conflicts_with = "disabled")]
        enabled: bool,
        /// Show only disabled tools
        #[arg(long, conflicts_with = "enabled")]
        disabled: bool,
    },
    /// Show detailed metadata, capabilities, auth status, and storage counts for a tool
    Info {
        /// Tool identifier (e.g. hssk)
        id: String,
    },
    /// Enable a tool in CLI and GUI
    Enable {
        /// Tool identifier (e.g. hssk)
        id: String,
    },
    /// Disable a tool in CLI and GUI
    Disable {
        /// Tool identifier (e.g. hssk)
        id: String,
    },
    /// Pin (or unpin) a tool in the GUI sidebar
    Pin {
        /// Tool identifier (e.g. hssk)
        id: String,
        /// Unpin the tool instead of pinning it
        #[arg(long)]
        unpin: bool,
    },
    /// Clear cached catalogs, preferences, or saved session for a tool (preserves ledger & run history)
    Reset {
        /// Tool identifier (e.g. hssk)
        id: String,
        /// Clear cached reference catalogs
        #[arg(long)]
        cache: bool,
        /// Reset tool preferences, key-value state, and UI settings
        #[arg(long)]
        preferences: bool,
        /// Clear saved provider session/credentials
        #[arg(long)]
        session: bool,
        /// Clear cache, preferences, and saved session (equivalent to --cache --preferences --session)
        #[arg(long)]
        all: bool,
        /// Skip interactive confirmation prompt when clearing saved session
        #[arg(long)]
        yes: bool,
    },
}

pub fn dispatch(settings: &AppSettings, action: Option<ToolsAction>) -> Result<ExitCode> {
    let runtime = AppRuntime::open(settings)?;
    dispatch_with_runtime(&runtime, action)
}

pub(crate) fn dispatch_with_runtime(
    runtime: &AppRuntime,
    action: Option<ToolsAction>,
) -> Result<ExitCode> {
    let action = action.unwrap_or(ToolsAction::List {
        enabled: false,
        disabled: false,
    });

    match action {
        ToolsAction::List { enabled, disabled } => cmd_list(runtime, enabled, disabled),
        ToolsAction::Info { id } => cmd_info(runtime, &id),
        ToolsAction::Enable { id } => cmd_set_enabled(runtime, &id, true),
        ToolsAction::Disable { id } => cmd_set_enabled(runtime, &id, false),
        ToolsAction::Pin { id, unpin } => cmd_set_pinned(runtime, &id, !unpin),
        ToolsAction::Reset {
            id,
            cache,
            preferences,
            session,
            all,
            yes,
        } => {
            let scope = resolve_reset_scope(cache, preferences, session, all);
            let stdin = io::stdin();
            let is_tty = stdin.is_terminal();
            let mut lock = stdin.lock();
            cmd_reset_with_reader(runtime, &id, scope, yes, is_tty, &mut lock)
        }
    }
}

/// Guard CLI subcommands for a specific tool: exits with [`ExitCode::FAILURE`] and an actionable
/// `nexa tools enable <id>` hint when the tool is disabled.
pub fn ensure_tool_enabled(settings: &AppSettings, tool_id: &str) -> Result<Option<ExitCode>> {
    let runtime = AppRuntime::open(settings)?;
    check_tool_enabled(&runtime, tool_id)
}

pub(crate) fn check_tool_enabled(runtime: &AppRuntime, tool_id: &str) -> Result<Option<ExitCode>> {
    match runtime.tool_manager().ensure_enabled(tool_id) {
        Ok(()) => Ok(None),
        Err(NexaError::ToolDisabled { tool_id }) => {
            eprintln!(
                "Error: tool '{tool_id}' is disabled; run 'nexa tools enable {tool_id}' to enable it"
            );
            Ok(Some(ExitCode::FAILURE))
        }
        Err(err) => Err(err.into()),
    }
}

pub fn resolve_reset_scope(
    cache: bool,
    preferences: bool,
    session: bool,
    all: bool,
) -> ToolResetScope {
    if all {
        ToolResetScope::all()
    } else if !cache && !preferences && !session {
        ToolResetScope::default_safe()
    } else {
        ToolResetScope {
            cache,
            preferences,
            session,
        }
    }
}

fn format_category(category: ToolCategory) -> &'static str {
    match category {
        ToolCategory::PortalIntegrations => "portal",
        ToolCategory::LocalUtilities => "local",
        ToolCategory::DataAndReports => "data",
    }
}

fn format_category_full(category: ToolCategory) -> &'static str {
    match category {
        ToolCategory::PortalIntegrations => "PortalIntegrations (portal)",
        ToolCategory::LocalUtilities => "LocalUtilities (local)",
        ToolCategory::DataAndReports => "DataAndReports (data)",
    }
}

fn format_auth_status_short(status: &ToolAuthStatus) -> &'static str {
    match status {
        ToolAuthStatus::NotRequired => "none",
        ToolAuthStatus::SignedOut => "signed out",
        ToolAuthStatus::Authenticated { .. } => "authenticated",
        ToolAuthStatus::Expired { .. } => "expired",
    }
}

fn format_auth_requirement(auth: AuthRequirement) -> String {
    match auth {
        AuthRequirement::None => "none".to_string(),
        AuthRequirement::Provider {
            provider_id,
            provider_name,
            supports_offline_work,
        } => format!(
            "provider ({provider_name} [{provider_id}], offline_work={supports_offline_work})"
        ),
    }
}

fn format_auth_status_detail(status: &ToolAuthStatus) -> String {
    match status {
        ToolAuthStatus::NotRequired => "not required".to_string(),
        ToolAuthStatus::SignedOut => "signed out".to_string(),
        ToolAuthStatus::Authenticated {
            identity,
            organization,
            expires_in_secs,
        } => {
            let mut parts = Vec::new();
            if let Some(id) = identity {
                parts.push(format!("identity={id}"));
            }
            if let Some(org) = organization {
                parts.push(format!("organization={org}"));
            }
            if let Some(ttl) = expires_in_secs {
                parts.push(format!("expires_in_secs={ttl}"));
            }
            if parts.is_empty() {
                "authenticated".to_string()
            } else {
                format!("authenticated ({})", parts.join(", "))
            }
        }
        ToolAuthStatus::Expired { identity } => match identity {
            Some(id) => format!("expired (identity={id})"),
            None => "expired".to_string(),
        },
    }
}

pub fn format_tools_table(
    snapshots: &[ManagedToolSnapshot],
    only_enabled: bool,
    only_disabled: bool,
) -> String {
    if snapshots.is_empty() {
        return "No tools registered.".to_string();
    }

    let filtered: Vec<&ManagedToolSnapshot> = snapshots
        .iter()
        .filter(|snap| {
            if only_enabled {
                snap.enabled
            } else if only_disabled {
                !snap.enabled
            } else {
                true
            }
        })
        .collect();

    if filtered.is_empty() {
        return if only_enabled {
            "No enabled tools.".to_string()
        } else if only_disabled {
            "No disabled tools.".to_string()
        } else {
            "No matching tools.".to_string()
        };
    }

    let mut lines = vec![format!(
        "{:<14} {:<10} {:<8} {:<10} {:<15} {:<14} {}",
        "ID", "STATUS", "PINNED", "CATEGORY", "AUTH", "CLI", "NAME"
    )];
    for snap in filtered {
        let status = if snap.enabled { "enabled" } else { "disabled" };
        let pinned = if snap.pinned { "yes" } else { "no" };
        let cli = format!("nexa {}", snap.cli_command());
        lines.push(format!(
            "{:<14} {:<10} {:<8} {:<10} {:<15} {:<14} {}",
            snap.id(),
            status,
            pinned,
            format_category(snap.category()),
            format_auth_status_short(&snap.auth_status),
            cli,
            snap.display_name
        ));
        if !snap.description.trim().is_empty() {
            lines.push(format!("  {}", snap.description));
        }
    }
    lines.join("\n")
}

pub fn format_tool_info(snap: &ManagedToolSnapshot) -> String {
    let d = &snap.descriptor;
    let caps = d.capabilities;
    let status = if snap.enabled { "enabled" } else { "disabled" };
    let pinned = if snap.pinned { "yes" } else { "no" };
    let sort_order = snap
        .sort_order
        .map_or_else(|| "default".to_string(), |n| n.to_string());

    let mut lines = vec![
        format!("ID:                {}", d.id),
        format!("Name:              {}", snap.display_name),
        format!("Description:       {}", snap.description),
        format!("Status:            {status}"),
        format!("Pinned:            {pinned}"),
        format!("Sidebar order:     {sort_order}"),
        format!("Category:          {}", format_category_full(d.category)),
        format!("Icon:              {:?}", d.icon),
        format!("CLI command:       nexa {}", d.cli_command),
        format!(
            "Capabilities:      runs_offline={}, uses_network={}, supports_batch_jobs={}, records_run_history={}, has_cli={}, has_gui={}",
            caps.runs_offline,
            caps.uses_network,
            caps.supports_batch_jobs,
            caps.records_run_history,
            caps.has_cli,
            caps.has_gui
        ),
        format!("Auth requirement:  {}", format_auth_requirement(d.auth)),
        format!(
            "Auth status:       {}",
            format_auth_status_detail(&snap.auth_status)
        ),
        format!("Cached catalogs:   {}", snap.cached_catalog_count),
        format!("KV entries:        {}", snap.kv_entry_count),
        format!("Config dir:        {}", snap.config_dir.display()),
        format!("Output dir:        {}", snap.output_dir.display()),
    ];

    if snap.workflows.is_empty() {
        lines.push("Workflows:         none".to_string());
    } else {
        lines.push(format!("Workflows ({}):", snap.workflows.len()));
        for wf in &snap.workflows {
            lines.push(format!(
                "  - {}: {} — {}",
                wf.id, wf.display_name, wf.description
            ));
        }
    }

    lines.join("\n")
}

pub fn format_reset_summary(summary: &ToolResetSummary) -> String {
    [
        format!("Reset complete for tool '{}':", summary.tool_id),
        format!("  cleared catalogs:    {}", summary.cleared_catalogs),
        format!("  cleared kv entries:  {}", summary.cleared_kv_entries),
        format!(
            "  preferences_reset:   {} (cleared_ui_settings={})",
            summary.preferences_reset, summary.cleared_ui_settings
        ),
        format!("  session_cleared:     {}", summary.session_cleared),
        "Note: ledger_entries and runs history were preserved.".to_string(),
    ]
    .join("\n")
}

fn cmd_list(runtime: &AppRuntime, enabled: bool, disabled: bool) -> Result<ExitCode> {
    let snapshots = runtime.tool_manager().list_snapshots(Language::En)?;
    println!("{}", format_tools_table(&snapshots, enabled, disabled));
    Ok(ExitCode::SUCCESS)
}

fn cmd_info(runtime: &AppRuntime, id: &str) -> Result<ExitCode> {
    match runtime.tool_manager().get_snapshot(id, Language::En) {
        Ok(snap) => {
            println!("{}", format_tool_info(&snap));
            Ok(ExitCode::SUCCESS)
        }
        Err(err) => handle_tool_mutation_err("inspect", id, err),
    }
}

fn cmd_set_enabled(runtime: &AppRuntime, id: &str, enabled: bool) -> Result<ExitCode> {
    let action = if enabled { "enable" } else { "disable" };
    match runtime.tool_manager().set_enabled(id, enabled) {
        Ok(()) => {
            println!(
                "{} tool '{id}'.",
                if enabled { "Enabled" } else { "Disabled" }
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(err) => handle_tool_mutation_err(action, id, err),
    }
}

fn cmd_set_pinned(runtime: &AppRuntime, id: &str, pinned: bool) -> Result<ExitCode> {
    let action = if pinned { "pin" } else { "unpin" };
    match runtime.tool_manager().set_pinned(id, pinned) {
        Ok(()) => {
            println!(
                "{} tool '{id}'.",
                if pinned { "Pinned" } else { "Unpinned" }
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(err) => handle_tool_mutation_err(action, id, err),
    }
}

pub(crate) fn cmd_reset_with_reader(
    runtime: &AppRuntime,
    id: &str,
    scope: ToolResetScope,
    yes: bool,
    is_tty: bool,
    reader: &mut dyn BufRead,
) -> Result<ExitCode> {
    if let Err(err) = runtime.tool_manager().get_snapshot(id, Language::En) {
        return handle_tool_mutation_err("reset", id, err);
    }

    if scope.session && !yes && !confirm_session_reset_with_reader(id, is_tty, reader)? {
        return Ok(ExitCode::FAILURE);
    }

    match runtime.tool_manager().reset_tool(id, scope) {
        Ok(summary) => {
            println!("{}", format_reset_summary(&summary));
            Ok(ExitCode::SUCCESS)
        }
        Err(err) => handle_tool_mutation_err("reset", id, err),
    }
}

fn confirm_session_reset_with_reader(
    tool_id: &str,
    is_tty: bool,
    reader: &mut dyn BufRead,
) -> Result<bool> {
    if !is_tty {
        eprintln!(
            "Error: clearing saved session for '{tool_id}' requires interactive confirmation or --yes."
        );
        return Ok(false);
    }

    print!(
        "Clear saved session/credentials for '{tool_id}'? (ledger_entries and runs history will be preserved) [y/N]: "
    );
    io::stdout().flush()?;

    let mut line = String::new();
    let bytes = reader.read_line(&mut line)?;
    if bytes == 0 {
        println!("Aborted.");
        return Ok(false);
    }
    let answer = line.trim();
    if answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes") {
        Ok(true)
    } else {
        println!("Aborted.");
        Ok(false)
    }
}

fn handle_tool_mutation_err(action: &str, id: &str, err: NexaError) -> Result<ExitCode> {
    match err {
        NexaError::AlreadyRunning => {
            eprintln!(
                "Error: cannot {action} tool '{id}' while another operation is running: {err}"
            );
            Ok(ExitCode::FAILURE)
        }
        NexaError::UnknownTool { .. } => {
            eprintln!("Error: {err}");
            Ok(ExitCode::FAILURE)
        }
        other => Err(other.into()),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;

    use nexa_platform::secrets::{InMemorySecretStore, SecretStore};
    use nexa_platform::storage::{SqliteStore, StateStore};
    use nexa_tool_hssk::HsskConfig;
    use tempfile::TempDir;

    use super::*;

    fn test_runtime(dir: &TempDir) -> AppRuntime {
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let db_path = settings.db_file().unwrap();
        let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open(&db_path).unwrap());
        let secrets: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
        let hssk_config = HsskConfig::from_env(&settings);
        AppRuntime::with_backends(settings, store, secrets, hssk_config)
    }

    #[test]
    fn resolve_reset_scope_handles_default_all_and_explicit_flags() {
        assert_eq!(
            resolve_reset_scope(false, false, false, false),
            ToolResetScope::default_safe()
        );
        assert_eq!(
            resolve_reset_scope(false, false, false, true),
            ToolResetScope::all()
        );
        assert_eq!(
            resolve_reset_scope(true, false, false, false),
            ToolResetScope {
                cache: true,
                preferences: false,
                session: false,
            }
        );
        assert_eq!(
            resolve_reset_scope(true, false, true, false),
            ToolResetScope {
                cache: true,
                preferences: false,
                session: true,
            }
        );
        assert_eq!(
            resolve_reset_scope(false, true, false, true),
            ToolResetScope::all()
        );
    }

    #[test]
    fn reset_refuses_non_tty_when_session_lacks_yes_and_allows_with_yes() {
        let dir = TempDir::new().unwrap();
        let runtime = test_runtime(&dir);
        runtime
            .store()
            .set_kv(
                "hssk",
                "sample_key",
                "\"sample_val\"",
                "2026-12-06T00:00:00Z",
            )
            .unwrap();

        let scope = ToolResetScope {
            cache: true,
            preferences: false,
            session: true,
        };
        let mut empty_stdin = Cursor::new(b"" as &[u8]);
        let refused =
            cmd_reset_with_reader(&runtime, "hssk", scope, false, false, &mut empty_stdin).unwrap();
        assert_eq!(refused, ExitCode::FAILURE);
        // KV was NOT touched because preferences=false and reset was refused.
        assert_eq!(
            runtime
                .store()
                .get_kv("hssk", "sample_key")
                .unwrap()
                .map(|entry| entry.value_json)
                .as_deref(),
            Some("\"sample_val\"")
        );

        let mut empty_stdin = Cursor::new(b"" as &[u8]);
        let allowed =
            cmd_reset_with_reader(&runtime, "hssk", scope, true, false, &mut empty_stdin).unwrap();
        assert_eq!(allowed, ExitCode::SUCCESS);
    }

    #[test]
    fn reset_tty_prompt_respects_yes_and_no_answers() {
        let dir = TempDir::new().unwrap();
        let runtime = test_runtime(&dir);
        let scope = ToolResetScope {
            cache: false,
            preferences: false,
            session: true,
        };

        let mut no_input = Cursor::new(b"n\n" as &[u8]);
        let declined =
            cmd_reset_with_reader(&runtime, "hssk", scope, false, true, &mut no_input).unwrap();
        assert_eq!(declined, ExitCode::FAILURE);

        let mut yes_input = Cursor::new(b"y\n" as &[u8]);
        let accepted =
            cmd_reset_with_reader(&runtime, "hssk", scope, false, true, &mut yes_input).unwrap();
        assert_eq!(accepted, ExitCode::SUCCESS);
    }

    #[test]
    fn format_tools_table_renders_headers_and_filters_enabled_disabled() {
        assert_eq!(
            format_tools_table(&[], false, false),
            "No tools registered."
        );

        let dir = TempDir::new().unwrap();
        let runtime = test_runtime(&dir);
        let snapshots = runtime.tool_manager().list_snapshots(Language::En).unwrap();

        let all = format_tools_table(&snapshots, false, false);
        for col in ["ID", "STATUS", "PINNED", "CATEGORY", "AUTH", "CLI", "NAME"] {
            assert!(all.contains(col), "missing header {col} in:\n{all}");
        }
        assert!(all.contains("hssk"));
        assert!(all.contains("enabled"));
        assert!(all.contains("nexa hssk"));
        assert!(all.contains("Health Records (HSSK)"));

        let disabled_empty = format_tools_table(&snapshots, false, true);
        assert_eq!(disabled_empty, "No disabled tools.");
    }

    #[test]
    fn format_tool_info_and_reset_summary_include_required_details() {
        let dir = TempDir::new().unwrap();
        let runtime = test_runtime(&dir);
        let snap = runtime
            .tool_manager()
            .get_snapshot("hssk", Language::En)
            .unwrap();
        let info = format_tool_info(&snap);
        assert!(info.contains("ID:                hssk"));
        assert!(info.contains("CLI command:       nexa hssk"));
        assert!(info.contains("Auth requirement:"));
        assert!(info.contains("Auth status:"));
        assert!(info.contains("Workflows"));
        assert!(info.contains("Cached catalogs:"));
        assert!(info.contains("KV entries:"));
        assert!(info.contains("Config dir:"));
        assert!(info.contains("Output dir:"));

        let summary = ToolResetSummary {
            tool_id: "hssk".to_string(),
            cleared_catalogs: 2,
            cleared_kv_entries: 3,
            cleared_ui_settings: true,
            preferences_reset: true,
            session_cleared: false,
        };
        let rendered = format_reset_summary(&summary);
        assert!(rendered.contains("cleared catalogs:    2"));
        assert!(rendered.contains("cleared kv entries:  3"));
        assert!(rendered.contains("preferences_reset:   true"));
        assert!(rendered.contains("session_cleared:     false"));
        assert!(rendered.contains("ledger_entries"));
        assert!(rendered.contains("runs"));
    }

    #[test]
    fn enable_disable_pin_and_ensure_enabled_roundtrip() {
        let dir = TempDir::new().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let runtime =
            AppRuntime::open_with_secrets(&settings, Arc::new(InMemorySecretStore::new())).unwrap();

        assert!(runtime.tool_manager().ensure_enabled("hssk").is_ok());
        assert_eq!(check_tool_enabled(&runtime, "hssk").unwrap(), None);

        assert_eq!(
            cmd_set_enabled(&runtime, "hssk", false).unwrap(),
            ExitCode::SUCCESS
        );
        assert!(matches!(
            runtime.tool_manager().ensure_enabled("hssk"),
            Err(NexaError::ToolDisabled { ref tool_id }) if tool_id == "hssk"
        ));
        assert_eq!(
            check_tool_enabled(&runtime, "hssk").unwrap(),
            Some(ExitCode::FAILURE)
        );

        assert_eq!(
            cmd_set_enabled(&runtime, "hssk", true).unwrap(),
            ExitCode::SUCCESS
        );
        assert!(runtime.tool_manager().ensure_enabled("hssk").is_ok());
        assert_eq!(check_tool_enabled(&runtime, "hssk").unwrap(), None);

        assert_eq!(
            cmd_set_pinned(&runtime, "hssk", true).unwrap(),
            ExitCode::SUCCESS
        );
        assert!(
            runtime
                .tool_manager()
                .get_snapshot("hssk", Language::En)
                .unwrap()
                .pinned
        );

        assert_eq!(
            cmd_set_pinned(&runtime, "hssk", false).unwrap(),
            ExitCode::SUCCESS
        );
        assert!(
            !runtime
                .tool_manager()
                .get_snapshot("hssk", Language::En)
                .unwrap()
                .pinned
        );
    }
}
