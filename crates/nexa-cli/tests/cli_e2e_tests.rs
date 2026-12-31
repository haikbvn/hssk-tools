use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use nexa_platform::storage::{
    LedgerState, PENDING_ERR_UNCERTAIN_5XX, RunRecord, SqliteStore, StateStore, ledger_namespace,
};
use nexa_tool_hssk::{
    ClinicalModule, DEFAULT_MODULE_ID, HSSK_TOOL_ID, HealthCheckupModule, coerce_row,
    parse_mapping_for_schema, read_rows,
};
use tempfile::TempDir;

struct CliTestEnv {
    _root: TempDir,
    data_dir: PathBuf,
    config_dir: PathBuf,
    secrets_dir: PathBuf,
}

impl CliTestEnv {
    fn new() -> Self {
        let root = TempDir::new().expect("tempdir");
        let data_dir = root.path().join("data");
        let config_dir = root.path().join("config");
        let secrets_dir = root.path().join("secrets");
        fs::create_dir_all(&data_dir).expect("create data_dir");
        fs::create_dir_all(&config_dir).expect("create config_dir");
        fs::create_dir_all(&secrets_dir).expect("create secrets_dir");
        Self {
            _root: root,
            data_dir,
            config_dir,
            secrets_dir,
        }
    }

    fn db_path(&self) -> PathBuf {
        self.data_dir.join("nexa.db")
    }

    fn open_store(&self) -> SqliteStore {
        SqliteStore::open(&self.db_path()).expect("open isolated nexa.db")
    }

    fn work_path(&self, name: &str) -> PathBuf {
        self._root.path().join(name)
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nexa"));
        command
            .env("NEXA_DATA_DIR", &self.data_dir)
            .env("NEXA_CONFIG_DIR", &self.config_dir)
            .env("NEXA_SECRETS_DIR", &self.secrets_dir)
            .env("NEXA_DISABLE_OS_KEYRING", "1")
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("NEXA_HSSK_BASE_URL", "http://127.0.0.1:1")
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command()
            .args(args)
            .output()
            .expect("spawn nexa binary")
    }
}

fn stdout_str(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr_str(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn combined_output(out: &Output) -> String {
    format!("{}\n{}", stdout_str(out), stderr_str(out))
}

#[test]
fn local_commands_do_not_start_a_tokio_worker_pool() {
    let env = CliTestEnv::new();
    // Tokio rejects a pool with zero workers. Set this only on the child so
    // constructing the runtime on a synchronous route would fail the test.
    for args in [
        &["--version"][..],
        &["history"],
        &["tools", "list"],
        &["hssk", "modules"],
    ] {
        let output = env
            .command()
            .args(args)
            .env("TOKIO_WORKER_THREADS", "0")
            .output()
            .expect("spawn nexa binary");
        assert!(
            output.status.success(),
            "{args:?}: {}",
            combined_output(&output)
        );
    }
}

#[test]
fn cli_help_flag_conflicts_and_legacy_flat_commands_rejected() {
    let env = CliTestEnv::new();

    let help = env.run(&["--help"]);
    assert!(
        help.status.success(),
        "nexa --help failed: {}",
        combined_output(&help)
    );
    let help_out = stdout_str(&help);
    for expected in ["tools", "history", "hssk"] {
        assert!(
            help_out.contains(expected),
            "expected {expected:?} in `nexa --help` stdout:\n{help_out}"
        );
    }

    // Legacy flat top-level commands must be rejected with non-zero exit.
    for legacy in [&["run"][..], &["login"][..], &["template"][..]] {
        let out = env.run(legacy);
        assert!(
            !out.status.success(),
            "legacy command `nexa {}` unexpectedly succeeded",
            legacy.join(" ")
        );
    }

    // Conflicting flags must fail with non-zero exit.
    let tools_conflict = env.run(&["tools", "list", "--enabled", "--disabled"]);
    assert!(
        !tools_conflict.status.success(),
        "expected conflict error for `nexa tools list --enabled --disabled`"
    );

    let tpl_conflict = env.run(&["hssk", "template", "--update", "--delete"]);
    assert!(
        !tpl_conflict.status.success(),
        "expected conflict error for `nexa hssk template --update --delete`"
    );
}

#[test]
fn cli_tool_management_and_disabled_tool_execution_guard_persist_across_processes() {
    let env = CliTestEnv::new();

    let list = env.run(&["tools", "list"]);
    assert!(
        list.status.success(),
        "nexa tools list failed: {}",
        combined_output(&list)
    );
    assert!(
        stdout_str(&list).contains(HSSK_TOOL_ID),
        "expected hssk in `nexa tools list`:\n{}",
        stdout_str(&list)
    );

    let info = env.run(&["tools", "info", HSSK_TOOL_ID]);
    assert!(
        info.status.success(),
        "nexa tools info hssk failed: {}",
        combined_output(&info)
    );
    assert!(
        stdout_str(&info).contains(DEFAULT_MODULE_ID),
        "expected health-checkup in `nexa tools info hssk`:\n{}",
        stdout_str(&info)
    );

    let disable = env.run(&["tools", "disable", HSSK_TOOL_ID]);
    assert!(
        disable.status.success(),
        "nexa tools disable hssk failed: {}",
        combined_output(&disable)
    );

    let blocked = env.run(&["hssk", "modules"]);
    assert!(
        !blocked.status.success(),
        "expected disabled hssk tool to fail execution"
    );
    let blocked_out = combined_output(&blocked);
    assert!(
        blocked_out.contains("nexa tools enable hssk"),
        "expected actionable enable hint in output:\n{blocked_out}"
    );

    let enable = env.run(&["tools", "enable", HSSK_TOOL_ID]);
    assert!(
        enable.status.success(),
        "nexa tools enable hssk failed: {}",
        combined_output(&enable)
    );

    let modules = env.run(&["hssk", "modules"]);
    assert!(
        modules.status.success(),
        "nexa hssk modules failed after re-enable: {}",
        combined_output(&modules)
    );
    assert!(
        stdout_str(&modules).contains(DEFAULT_MODULE_ID),
        "expected health-checkup in `nexa hssk modules`:\n{}",
        stdout_str(&modules)
    );
}

#[test]
fn cli_offline_template_validate_and_autofill_round_trip_with_sqlite() {
    let env = CliTestEnv::new();
    let tpl_path = env.work_path("create_template.xlsx");
    let del_path = env.work_path("delete_template.xlsx");
    let del_out_path = env.work_path("delete_autofilled.xlsx");
    let matched_out_path = env.work_path("create_autofilled.xlsx");
    let autofill_map_path = env.work_path("autofill_mapping.yaml");

    // 1. Offline Create template + validate
    let tpl = env.run(&[
        "hssk",
        "template",
        "--offline",
        "-o",
        tpl_path.to_str().unwrap(),
    ]);
    assert!(
        tpl.status.success(),
        "nexa hssk template --offline failed: {}",
        combined_output(&tpl)
    );
    assert!(
        tpl_path.is_file(),
        "expected template at {}",
        tpl_path.display()
    );

    let val = env.run(&["hssk", "validate", "-i", tpl_path.to_str().unwrap()]);
    assert!(
        val.status.success(),
        "nexa hssk validate failed: {}",
        combined_output(&val)
    );

    // 2. Offline Delete template + validate --delete
    let del_tpl = env.run(&[
        "hssk",
        "template",
        "--delete",
        "--offline",
        "-o",
        del_path.to_str().unwrap(),
    ]);
    assert!(
        del_tpl.status.success(),
        "nexa hssk template --delete --offline failed: {}",
        combined_output(&del_tpl)
    );
    assert!(
        del_path.is_file(),
        "expected delete template at {}",
        del_path.display()
    );

    let del_val = env.run(&[
        "hssk",
        "validate",
        "--delete",
        "-i",
        del_path.to_str().unwrap(),
    ]);
    assert!(
        del_val.status.success(),
        "nexa hssk validate --delete failed: {}",
        combined_output(&del_val)
    );

    // 3a. Autofill against generated delete template (example rows already have Mã hồ sơ filled)
    let del_af = env.run(&[
        "hssk",
        "autofill",
        "-i",
        del_path.to_str().unwrap(),
        "-o",
        del_out_path.to_str().unwrap(),
    ]);
    assert!(
        del_af.status.success(),
        "nexa hssk autofill on delete template failed: {}",
        combined_output(&del_af)
    );
    assert!(
        del_out_path.is_file(),
        "expected autofilled delete workbook at {}",
        del_out_path.display()
    );
    let del_af_out = stdout_str(&del_af);
    assert!(
        del_af_out.contains(
            "total: 2, matched: 0 (offline: 0, online: 0), already filled: 2, unmatched: 0"
        ),
        "unexpected autofill summary for delete template:\n{del_af_out}"
    );

    // 3b. Seed a matching `done` ledger entry with `record_id` in isolated nexa.db and verify
    //     `nexa hssk autofill` reads SQLite across processes and populates a blank target column.
    let module = HealthCheckupModule;
    let base_mapping = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        None,
        module.schema(),
        "default",
    )
    .expect("base map");
    let raw_rows = read_rows::<fn(nexa_platform::events::Msg)>(&tpl_path, &base_mapping, None)
        .expect("read generated create template");
    assert_eq!(raw_rows.len(), 2, "expected 2 example rows in template");
    let first_coerced = coerce_row(&raw_rows[0], &base_mapping, module.schema());
    let seeded_dedup_key = first_coerced.dedup_key();
    assert!(
        !seeded_dedup_key.is_empty(),
        "expected non-empty dedup key for first example row"
    );

    let ns = ledger_namespace(HSSK_TOOL_ID, DEFAULT_MODULE_ID);
    {
        let store = env.open_store();
        store
            .mark_done(
                &ns,
                &seeded_dedup_key,
                Some("patient-1001"),
                Some("99123456"),
                1_700_000_100.0,
            )
            .expect("seed done ledger entry");
    }

    // Map the blank "HBsAg" column in the generated create template to `medicalRecordId` so
    // `nexa hssk autofill` exercises real offline SQLite lookup & workbook writing without
    // requiring extra test-only Excel writer crates in nexa-cli.
    let autofill_yaml = r#"sheet: null
header_row: 1
identifier:
  column: "Số CCCD/Mã định danh công dân*"
columns:
  "Số CCCD/Mã định danh công dân*": { target: citizenIdentification, type: str, required: true }
  "Ngày khám*": { target: examinationDate, type: datetime, out_format: "%d/%m/%Y", required: true }
  "HBsAg": { target: medicalRecordId, type: int, required: true }
"#;
    fs::write(&autofill_map_path, autofill_yaml).expect("write autofill mapping");

    let af = env.run(&[
        "hssk",
        "autofill",
        "-i",
        tpl_path.to_str().unwrap(),
        "-m",
        autofill_map_path.to_str().unwrap(),
        "-o",
        matched_out_path.to_str().unwrap(),
    ]);
    assert!(
        af.status.success(),
        "nexa hssk autofill (SQLite match) failed: {}",
        combined_output(&af)
    );
    assert!(
        matched_out_path.is_file(),
        "expected autofilled workbook at {}",
        matched_out_path.display()
    );
    let af_out = stdout_str(&af);
    assert!(
        af_out.contains(
            "total: 2, matched: 1 (offline: 1, online: 0), already filled: 0, unmatched: 1"
        ),
        "expected 1 offline match from nexa.db:\n{af_out}"
    );

    let autofill_map = parse_mapping_for_schema(
        autofill_yaml,
        None,
        module.schema(),
        "autofill_mapping.yaml",
    )
    .expect("parse autofill mapping");
    let enriched_rows =
        read_rows::<fn(nexa_platform::events::Msg)>(&matched_out_path, &autofill_map, None)
            .expect("read autofilled workbook");
    assert_eq!(enriched_rows.len(), 2);
    assert_eq!(enriched_rows[0].cell_str("HBsAg"), Some("99123456"));
    assert_eq!(enriched_rows[1].cell_str("HBsAg"), None);
}

#[test]
fn cli_non_tty_refuses_commit_reset_ledger_and_pending_resolve_without_yes() {
    let env = CliTestEnv::new();
    let tpl_path = env.work_path("non_tty_tpl.xlsx");
    let ns = ledger_namespace(HSSK_TOOL_ID, DEFAULT_MODULE_ID);
    let seeded_key = "001090012345|15/05/2026";

    {
        let store = env.open_store();
        store
            .mark_pending_with_meta(
                &ns,
                seeded_key,
                Some("20261207_100000_live"),
                Some(PENDING_ERR_UNCERTAIN_5XX),
                1_700_000_200.0,
            )
            .expect("seed pending entry");
    }

    let tpl = env.run(&[
        "hssk",
        "template",
        "--offline",
        "-o",
        tpl_path.to_str().unwrap(),
    ]);
    assert!(
        tpl.status.success(),
        "nexa hssk template --offline failed: {}",
        combined_output(&tpl)
    );

    // 1. `nexa hssk run --commit` without `--yes` and with null stdin must exit non-zero
    //    and leave the seeded pending entry untouched.
    let run_commit = env.run(&["hssk", "run", "-i", tpl_path.to_str().unwrap(), "--commit"]);
    assert!(
        !run_commit.status.success(),
        "expected non-TTY `nexa hssk run --commit` without --yes to fail"
    );
    assert_eq!(
        env.open_store()
            .get_state(&ns, seeded_key)
            .expect("query state after run --commit"),
        Some(LedgerState::Pending)
    );

    // 2. `nexa hssk run --reset-ledger` without `--yes` and with null stdin must exit non-zero
    //    and must NOT wipe the seeded pending entry.
    let run_reset = env.run(&[
        "hssk",
        "run",
        "-i",
        tpl_path.to_str().unwrap(),
        "--reset-ledger",
    ]);
    assert!(
        !run_reset.status.success(),
        "expected non-TTY `nexa hssk run --reset-ledger` without --yes to fail"
    );
    assert_eq!(
        env.open_store()
            .get_state(&ns, seeded_key)
            .expect("query state after run --reset-ledger"),
        Some(LedgerState::Pending)
    );

    // 3. `nexa hssk pending resolve --allow-retry` without `--yes` and with null stdin must refuse.
    let resolve_no_yes = env.run(&[
        "hssk",
        "pending",
        "resolve",
        "--key",
        seeded_key,
        "--allow-retry",
    ]);
    assert!(
        !resolve_no_yes.status.success(),
        "expected non-TTY pending resolve without --yes to fail"
    );
    let no_yes_stdout = stdout_str(&resolve_no_yes);
    assert!(
        no_yes_stdout.contains("Aborted (no interactive input; pass --yes to confirm)."),
        "expected non-TTY abort message on stdout:\n{no_yes_stdout}"
    );
    assert_eq!(
        env.open_store()
            .get_state(&ns, seeded_key)
            .expect("query state after refused pending resolve"),
        Some(LedgerState::Pending)
    );

    // 4. Adding `--yes` succeeds and clears the pending entry from nexa.db.
    let resolve_yes = env.run(&[
        "hssk",
        "pending",
        "resolve",
        "--key",
        seeded_key,
        "--allow-retry",
        "--yes",
    ]);
    assert!(
        resolve_yes.status.success(),
        "expected pending resolve --yes to succeed: {}",
        combined_output(&resolve_yes)
    );
    let yes_stdout = stdout_str(&resolve_yes);
    assert!(
        yes_stdout.contains("Ledger entry updated."),
        "expected confirmation on stdout:\n{yes_stdout}"
    );
    assert_eq!(
        env.open_store()
            .get_state(&ns, seeded_key)
            .expect("query state after confirmed pending resolve"),
        None
    );
}

#[test]
fn cli_pending_list_and_history_query_sqlite_across_processes() {
    let env = CliTestEnv::new();
    let ns = ledger_namespace(HSSK_TOOL_ID, DEFAULT_MODULE_ID);

    // Empty state on fresh NEXA_DATA_DIR
    let empty_pending = env.run(&["hssk", "pending", "list"]);
    assert!(
        empty_pending.status.success(),
        "nexa hssk pending list (empty) failed: {}",
        combined_output(&empty_pending)
    );
    assert!(
        stdout_str(&empty_pending).contains("No pending ledger entries"),
        "unexpected empty pending list output:\n{}",
        stdout_str(&empty_pending)
    );

    let empty_history = env.run(&["history"]);
    assert!(
        empty_history.status.success(),
        "nexa history (empty) failed: {}",
        combined_output(&empty_history)
    );
    assert!(
        stdout_str(&empty_history).contains("No runs recorded."),
        "unexpected empty history output:\n{}",
        stdout_str(&empty_history)
    );

    // Seed a pending entry (with diagnostic + run id) and a RunRecord
    let pending_key = "001188054321|20/05/2026";
    let run_id = "20261207_150000_live";
    let run_dir = env.work_path("runs").join(run_id);
    fs::create_dir_all(&run_dir).expect("create run dir");
    fs::write(run_dir.join("results.xlsx"), b"xlsx").expect("write dummy results.xlsx");

    {
        let store = env.open_store();
        store
            .mark_pending_with_meta(
                &ns,
                pending_key,
                Some(run_id),
                Some(PENDING_ERR_UNCERTAIN_5XX),
                1_700_000_500.0,
            )
            .expect("seed pending entry");

        store
            .record_run(&RunRecord {
                id: run_id.to_string(),
                tool_id: HSSK_TOOL_ID.to_string(),
                workflow_id: DEFAULT_MODULE_ID.to_string(),
                kind: "create".to_string(),
                dry_run: false,
                started_at: "2026-12-07T15:00:00".to_string(),
                finished_at: Some("2026-12-07T15:00:12".to_string()),
                duration_ms: 12_000,
                total_rows: 14,
                ok_count: 11,
                failed_count: 2,
                skipped_count: 1,
                aborted: false,
                abort_reason: String::new(),
                run_dir: Path::new(&run_dir).display().to_string(),
                has_results_xlsx: true,
                has_failed_rows_xlsx: false,
            })
            .expect("seed run record");
    }

    let pending_list = env.run(&["hssk", "pending", "list"]);
    assert!(
        pending_list.status.success(),
        "nexa hssk pending list failed: {}",
        combined_output(&pending_list)
    );
    let pending_out = stdout_str(&pending_list);
    assert!(
        pending_out.contains(pending_key),
        "expected pending key in stdout:\n{pending_out}"
    );
    assert!(
        pending_out.contains(PENDING_ERR_UNCERTAIN_5XX),
        "expected diagnostic token in stdout:\n{pending_out}"
    );
    assert!(
        pending_out.contains(run_id),
        "expected run id in pending list stdout:\n{pending_out}"
    );

    let history = env.run(&[
        "history",
        "--tool",
        HSSK_TOOL_ID,
        "--workflow",
        DEFAULT_MODULE_ID,
        "--limit",
        "5",
    ]);
    assert!(
        history.status.success(),
        "nexa history failed: {}",
        combined_output(&history)
    );
    let history_out = stdout_str(&history);
    assert!(
        history_out.contains(run_id),
        "expected seeded run_id in `nexa history`:\n{history_out}"
    );
    assert!(
        history_out.contains("create (LIVE)"),
        "expected LIVE mode in `nexa history`:\n{history_out}"
    );
    assert!(
        history_out.contains("14")
            && history_out.contains("11")
            && history_out.contains("HAS ERRORS"),
        "expected row counts and status in `nexa history`:\n{history_out}"
    );
    assert!(
        history_out.contains("results.xlsx"),
        "expected results.xlsx artifact in `nexa history`:\n{history_out}"
    );
}
