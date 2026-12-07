mod tools;

use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

use nexa_app::{AppRuntime, RunHistoryEntry};
use nexa_platform::config::AppSettings;
use nexa_platform::logging::init_logging;
use nexa_platform::storage::RunFilter;

use crate::tools::hssk::HsskCommand;
use crate::tools::manager::{ToolsAction, ensure_tool_enabled};

#[derive(Parser)]
#[command(
    name = "nexa",
    version = nexa_platform::crate_version(),
    about = "Nexa CLI — modular multi-tool desktop & batch toolkit"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Manage registered Nexa tools (list, inspect, enable/disable, pin, reset)
    Tools {
        #[command(subcommand)]
        action: Option<ToolsAction>,
    },
    /// Query cross-tool batch run history stored in local SQLite (nexa.db)
    History {
        /// Filter by tool identifier (e.g. hssk)
        #[arg(long, value_name = "ID")]
        tool: Option<String>,
        /// Filter by workflow identifier (e.g. health-checkup)
        #[arg(long, value_name = "ID")]
        workflow: Option<String>,
        /// Maximum number of runs to display
        #[arg(long)]
        limit: Option<usize>,
    },
    /// HSSK (hososuckhoe.com.vn) health checkup portal workflows
    Hssk {
        #[command(subcommand)]
        command: HsskCommand,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let settings = AppSettings::from_env();
    if let Err(err) = init_logging(&settings) {
        eprintln!("Warning: could not initialize log file: {err}");
    }

    let result = match cli.command {
        Commands::Tools { action } => tools::manager::dispatch(&settings, action),
        Commands::History {
            tool,
            workflow,
            limit,
        } => cmd_history(&settings, tool, workflow, limit),
        Commands::Hssk { command } => {
            match ensure_tool_enabled(&settings, nexa_tool_hssk::HSSK_TOOL_ID) {
                Ok(Some(code)) => Ok(code),
                Ok(None) => tools::hssk::dispatch(&settings, command).await,
                Err(err) => Err(err),
            }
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

fn format_history_table(entries: &[RunHistoryEntry]) -> String {
    if entries.is_empty() {
        return "No runs recorded.".to_string();
    }

    let mut lines = vec![format!(
        "{:<22} {:<10} {:<16} {:<18} {:<19} {:>5} {:>5} {:>5} {:>5}  {}",
        "RUN ID", "TOOL", "WORKFLOW", "MODE", "STARTED", "TOTAL", "OK", "FAIL", "SKIP", "STATUS"
    )];
    for entry in entries {
        let r = &entry.record;
        let workflow = if r.workflow_id.is_empty() {
            "-"
        } else {
            r.workflow_id.as_str()
        };
        let mode_label = format!(
            "{} ({})",
            r.kind,
            if r.dry_run { "dry-run" } else { "LIVE" }
        );
        let status = if r.aborted {
            "ABORTED"
        } else if r.failed_count > 0 {
            "HAS ERRORS"
        } else {
            "OK"
        };
        lines.push(format!(
            "{:<22} {:<10} {:<16} {:<18} {:<19} {:>5} {:>5} {:>5} {:>5}  {}",
            r.id,
            r.tool_id,
            workflow,
            mode_label,
            r.started_at,
            r.total_rows,
            r.ok_count,
            r.failed_count,
            r.skipped_count,
            status
        ));

        let mut artifacts = Vec::new();
        if entry.artifacts.results_xlsx.is_some() {
            artifacts.push("results.xlsx");
        }
        if entry.artifacts.failed_rows_xlsx.is_some() {
            artifacts.push("failed_rows.xlsx");
        }
        if artifacts.is_empty() {
            lines.push(format!("  dir: {}", entry.artifacts.run_dir.display()));
        } else {
            lines.push(format!(
                "  dir: {} [{}]",
                entry.artifacts.run_dir.display(),
                artifacts.join(", ")
            ));
        }
    }
    lines.join("\n")
}

fn cmd_history(
    settings: &AppSettings,
    tool: Option<String>,
    workflow: Option<String>,
    limit: Option<usize>,
) -> Result<ExitCode> {
    let runtime = AppRuntime::open(settings)?;
    cmd_history_with_runtime(&runtime, tool, workflow, limit)
}

fn cmd_history_with_runtime(
    runtime: &AppRuntime,
    tool: Option<String>,
    workflow: Option<String>,
    limit: Option<usize>,
) -> Result<ExitCode> {
    let filter = RunFilter {
        tool_id: tool,
        workflow_id: workflow,
        limit,
        ..Default::default()
    };
    let entries = runtime.history().list_runs_with_artifacts(&filter)?;
    println!("{}", format_history_table(&entries));
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Arc;

    use clap::CommandFactory;
    use nexa_platform::errors::NexaError;
    use nexa_platform::secrets::InMemorySecretStore;
    use nexa_platform::storage::RunRecord;
    use nexa_tool_hssk::DEFAULT_MODULE_ID;
    use tempfile::TempDir;

    #[test]
    fn cli_help_renders_top_level_and_hssk_subcommands() {
        let mut cmd = Cli::command();
        let help = cmd.render_help().to_string();
        for sub in ["tools", "history", "hssk"] {
            assert!(
                help.contains(sub),
                "expected subcommand {sub:?} in --help output:\n{help}"
            );
        }

        let tools_sub = cmd
            .find_subcommand_mut("tools")
            .expect("tools subcommand should exist");
        let tools_help = tools_sub.render_help().to_string();
        for sub in ["list", "info", "enable", "disable", "pin", "reset"] {
            assert!(
                tools_help.contains(sub),
                "expected tools subcommand {sub:?} in `nexa tools --help`:\n{tools_help}"
            );
        }

        let hssk_sub = cmd
            .find_subcommand_mut("hssk")
            .expect("hssk subcommand should exist");
        let hssk_help = hssk_sub.render_help().to_string();
        for sub in [
            "login", "logout", "modules", "template", "validate", "autofill", "run", "update",
            "delete",
        ] {
            assert!(
                hssk_help.contains(sub),
                "expected hssk subcommand {sub:?} in `nexa hssk --help`:\n{hssk_help}"
            );
        }
    }

    #[test]
    fn cli_parses_namespaced_nexa_commands_and_rejects_flat_legacy_commands() {
        let tools_bare = Cli::try_parse_from(["nexa", "tools"]).unwrap();
        assert!(matches!(
            tools_bare.command,
            Commands::Tools { action: None }
        ));

        let tools_list_disabled =
            Cli::try_parse_from(["nexa", "tools", "list", "--disabled"]).unwrap();
        assert!(matches!(
            tools_list_disabled.command,
            Commands::Tools {
                action: Some(ToolsAction::List {
                    enabled: false,
                    disabled: true,
                })
            }
        ));

        assert!(Cli::try_parse_from(["nexa", "tools", "list", "--enabled", "--disabled"]).is_err());

        let tools_info = Cli::try_parse_from(["nexa", "tools", "info", "hssk"]).unwrap();
        assert!(matches!(
            tools_info.command,
            Commands::Tools {
                action: Some(ToolsAction::Info { ref id })
            } if id == "hssk"
        ));

        let tools_enable = Cli::try_parse_from(["nexa", "tools", "enable", "hssk"]).unwrap();
        assert!(matches!(
            tools_enable.command,
            Commands::Tools {
                action: Some(ToolsAction::Enable { ref id })
            } if id == "hssk"
        ));

        let tools_disable = Cli::try_parse_from(["nexa", "tools", "disable", "hssk"]).unwrap();
        assert!(matches!(
            tools_disable.command,
            Commands::Tools {
                action: Some(ToolsAction::Disable { ref id })
            } if id == "hssk"
        ));

        let tools_unpin = Cli::try_parse_from(["nexa", "tools", "pin", "hssk", "--unpin"]).unwrap();
        assert!(matches!(
            tools_unpin.command,
            Commands::Tools {
                action: Some(ToolsAction::Pin { ref id, unpin: true })
            } if id == "hssk"
        ));

        let tools_reset = Cli::try_parse_from([
            "nexa",
            "tools",
            "reset",
            "hssk",
            "--cache",
            "--session",
            "--yes",
        ])
        .unwrap();
        assert!(matches!(
            tools_reset.command,
            Commands::Tools {
                action: Some(ToolsAction::Reset {
                    ref id,
                    cache: true,
                    preferences: false,
                    session: true,
                    all: false,
                    yes: true,
                })
            } if id == "hssk"
        ));

        let hist_def = Cli::try_parse_from(["nexa", "history"]).unwrap();
        assert!(matches!(
            hist_def.command,
            Commands::History {
                tool: None,
                workflow: None,
                limit: None,
            }
        ));

        let hist_filt = Cli::try_parse_from([
            "nexa",
            "history",
            "--tool",
            "hssk",
            "--workflow",
            "health-checkup",
            "--limit",
            "10",
        ])
        .unwrap();
        match hist_filt.command {
            Commands::History {
                tool,
                workflow,
                limit,
            } => {
                assert_eq!(tool.as_deref(), Some("hssk"));
                assert_eq!(workflow.as_deref(), Some("health-checkup"));
                assert_eq!(limit, Some(10));
            }
            _ => panic!("expected History"),
        }

        let mods = Cli::try_parse_from(["nexa", "hssk", "modules"]).unwrap();
        assert!(matches!(
            mods.command,
            Commands::Hssk {
                command: HsskCommand::Modules
            }
        ));

        let run = Cli::try_parse_from(["nexa", "hssk", "run", "-i", "f.xlsx"]).unwrap();
        assert!(matches!(
            run.command,
            Commands::Hssk {
                command: HsskCommand::Run {
                    ref input,
                    ref module,
                    commit: false,
                    yes: false,
                    ..
                }
            } if input == &PathBuf::from("f.xlsx") && module == DEFAULT_MODULE_ID
        ));

        let tpl = Cli::try_parse_from([
            "nexa",
            "hssk",
            "template",
            "--refresh-catalogs",
            "--offline",
        ])
        .unwrap();
        assert!(matches!(
            tpl.command,
            Commands::Hssk {
                command: HsskCommand::Template {
                    refresh_catalogs: true,
                    offline: true,
                    ref module,
                    ..
                }
            } if module == DEFAULT_MODULE_ID
        ));

        let af = Cli::try_parse_from([
            "nexa",
            "hssk",
            "autofill",
            "-i",
            "upd.xlsx",
            "-o",
            "out.xlsx",
            "-m",
            "custom.yaml",
            "--online",
            "--delay",
            "1.5",
            "--module",
            "custom-module",
        ])
        .unwrap();
        assert!(matches!(
            af.command,
            Commands::Hssk {
                command: HsskCommand::Autofill {
                    ref input,
                    ref output,
                    ref mapping,
                    online: true,
                    delay: Some(d),
                    ref module,
                }
            } if input == &PathBuf::from("upd.xlsx")
                && output.as_deref() == Some(std::path::Path::new("out.xlsx"))
                && mapping.as_deref() == Some(std::path::Path::new("custom.yaml"))
                && (d - 1.5).abs() < f64::EPSILON
                && module == "custom-module"
        ));

        let del = Cli::try_parse_from([
            "nexa", "hssk", "delete", "-i", "del.xlsx", "--commit", "--yes",
        ])
        .unwrap();
        assert!(matches!(
            del.command,
            Commands::Hssk {
                command: HsskCommand::Delete {
                    commit: true,
                    yes: true,
                    ref module,
                    ..
                }
            } if module == DEFAULT_MODULE_ID
        ));

        // Legacy flat top-level commands must be rejected.
        assert!(Cli::try_parse_from(["nexa", "run", "-i", "f.xlsx"]).is_err());
        assert!(Cli::try_parse_from(["nexa", "login"]).is_err());
        assert!(Cli::try_parse_from(["nexa", "logout"]).is_err());
        assert!(Cli::try_parse_from(["nexa", "modules"]).is_err());
        assert!(Cli::try_parse_from(["nexa", "template"]).is_err());
        assert!(Cli::try_parse_from(["nexa", "validate", "-i", "f.xlsx"]).is_err());
        assert!(Cli::try_parse_from(["nexa", "autofill", "-i", "f.xlsx"]).is_err());
        assert!(Cli::try_parse_from(["nexa", "update", "-i", "f.xlsx"]).is_err());
        assert!(Cli::try_parse_from(["nexa", "delete", "-i", "f.xlsx"]).is_err());
        assert!(Cli::try_parse_from(["nexa", "hssk", "login", "--sso"]).is_err());
    }

    #[test]
    fn tools_dispatch_and_ensure_enabled_guard_roundtrip() {
        let dir = TempDir::new().unwrap();
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let runtime =
            AppRuntime::open_with_secrets(&settings, Arc::new(InMemorySecretStore::new())).unwrap();

        let list_code = tools::manager::dispatch_with_runtime(&runtime, None).unwrap();
        assert_eq!(list_code, ExitCode::SUCCESS);

        assert!(runtime.tool_manager().ensure_enabled("hssk").is_ok());
        assert_eq!(ensure_tool_enabled(&settings, "hssk").unwrap(), None);

        runtime.tool_manager().set_enabled("hssk", false).unwrap();
        let disabled_err = runtime.tool_manager().ensure_enabled("hssk").unwrap_err();
        assert!(matches!(
            disabled_err,
            NexaError::ToolDisabled { ref tool_id } if tool_id == "hssk"
        ));
        assert_eq!(
            ensure_tool_enabled(&settings, "hssk").unwrap(),
            Some(ExitCode::FAILURE)
        );

        runtime.tool_manager().set_enabled("hssk", true).unwrap();
        assert!(runtime.tool_manager().ensure_enabled("hssk").is_ok());
        assert_eq!(ensure_tool_enabled(&settings, "hssk").unwrap(), None);
    }

    #[test]
    fn format_history_table_handles_empty_and_populated_runs() {
        assert_eq!(format_history_table(&[]), "No runs recorded.");

        let dir = TempDir::new().unwrap();
        let run_dir = dir.path().join("run_1");
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::write(run_dir.join("results.xlsx"), b"xlsx").unwrap();

        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let runtime =
            AppRuntime::open_with_secrets(&settings, Arc::new(InMemorySecretStore::new())).unwrap();
        runtime
            .store()
            .record_run(&RunRecord {
                id: "20261206_140000_dry".to_string(),
                tool_id: "hssk".to_string(),
                workflow_id: "health-checkup".to_string(),
                kind: "create".to_string(),
                dry_run: true,
                started_at: "2026-12-06T14:00:00".to_string(),
                finished_at: Some("2026-12-06T14:00:05".to_string()),
                duration_ms: 5000,
                total_rows: 10,
                ok_count: 10,
                failed_count: 0,
                skipped_count: 0,
                aborted: false,
                abort_reason: String::new(),
                run_dir: run_dir.display().to_string(),
                has_results_xlsx: true,
                has_failed_rows_xlsx: false,
            })
            .unwrap();

        let entries = runtime
            .history()
            .list_runs_with_artifacts(&RunFilter::default())
            .unwrap();
        let table = format_history_table(&entries);
        assert!(table.contains("20261206_140000_dry"));
        assert!(table.contains("hssk"));
        assert!(table.contains("health-checkup"));
        assert!(table.contains("create (dry-run)"));
        assert!(table.contains("results.xlsx"));
        assert!(table.contains("OK"));

        let hist_code = cmd_history_with_runtime(
            &runtime,
            Some("hssk".to_string()),
            Some("health-checkup".to_string()),
            Some(5),
        )
        .unwrap();
        assert_eq!(hist_code, ExitCode::SUCCESS);
    }
}
