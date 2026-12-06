mod tools;

use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

use nexa_app::{AppRuntime, RunHistoryEntry, ToolRegistry};
use nexa_platform::config::AppSettings;
use nexa_platform::events::Language;
use nexa_platform::logging::init_logging;
use nexa_platform::storage::RunFilter;
use nexa_sdk::{AuthRequirement, ToolCategory};

use crate::tools::hssk::HsskCommand;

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
    /// List registered Nexa tools and their capabilities
    Tools,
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
        Commands::Tools => cmd_tools(),
        Commands::History {
            tool,
            workflow,
            limit,
        } => cmd_history(&settings, tool, workflow, limit),
        Commands::Hssk { command } => tools::hssk::dispatch(&settings, command).await,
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

fn format_category(category: ToolCategory) -> &'static str {
    match category {
        ToolCategory::PortalIntegrations => "portal",
        ToolCategory::LocalUtilities => "local",
        ToolCategory::DataAndReports => "data",
    }
}

fn format_auth_requirement(auth: AuthRequirement) -> &'static str {
    match auth {
        AuthRequirement::None => "none",
        AuthRequirement::Provider {
            supports_offline_work: true,
            ..
        } => "provider (offline ok)",
        AuthRequirement::Provider {
            supports_offline_work: false,
            ..
        } => "provider",
    }
}

fn format_tools_list(registry: &ToolRegistry) -> String {
    let tools = registry.list();
    if tools.is_empty() {
        return "No tools registered.".to_string();
    }

    let mut lines = vec![format!(
        "{:<14} {:<12} {:<10} {:<22} {}",
        "ID", "CLI", "CATEGORY", "AUTH", "DISPLAY NAME"
    )];
    for tool in tools {
        let d = tool.descriptor();
        lines.push(format!(
            "{:<14} {:<12} {:<10} {:<22} {}",
            d.id,
            d.cli_command,
            format_category(d.category),
            format_auth_requirement(d.auth),
            tool.display_name(Language::En)
        ));
        let desc = tool.description(Language::En);
        if !desc.trim().is_empty() {
            lines.push(format!("  {desc}"));
        }
    }
    lines.join("\n")
}

fn cmd_tools() -> Result<ExitCode> {
    let registry = ToolRegistry::with_builtin_tools();
    println!("{}", format_tools_list(&registry));
    Ok(ExitCode::SUCCESS)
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

    use clap::CommandFactory;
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
        let tools = Cli::try_parse_from(["nexa", "tools"]).unwrap();
        assert!(matches!(tools.command, Commands::Tools));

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
    fn format_tools_list_includes_builtin_hssk_and_handles_empty() {
        let empty = ToolRegistry::new();
        assert_eq!(format_tools_list(&empty), "No tools registered.");

        let registry = ToolRegistry::with_builtin_tools();
        let output = format_tools_list(&registry);
        assert!(output.contains("ID"));
        assert!(output.contains("hssk"));
        assert!(output.contains("portal"));
        assert!(output.contains("provider (offline ok)"));
        assert!(output.contains("Health Records (HSSK)"));
        assert!(output.contains("hososuckhoe.com.vn"));
    }

    #[test]
    fn format_history_table_handles_empty_and_populated_runs() {
        assert_eq!(format_history_table(&[]), "No runs recorded.");

        let dir = TempDir::new().unwrap();
        let run_dir = dir.path().join("run_1");
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::write(run_dir.join("results.xlsx"), b"xlsx").unwrap();

        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let runtime = AppRuntime::open(&settings).unwrap();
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

        let hist_code = cmd_history(
            &settings,
            Some("hssk".to_string()),
            Some("health-checkup".to_string()),
            Some(5),
        )
        .unwrap();
        assert_eq!(hist_code, ExitCode::SUCCESS);
    }
}
