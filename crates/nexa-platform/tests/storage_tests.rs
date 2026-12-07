use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use rusqlite::Connection;
use tempfile::tempdir;

use nexa_platform::config::AppSettings;
use nexa_platform::errors::StorageError;
use nexa_platform::storage::{
    CachedCatalog, ExportPreset, LedgerState, PENDING_ERR_IN_FLIGHT,
    PENDING_ERR_UNCERTAIN_TRANSPORT, PendingMutationOutcome, RunFilter, RunRecord, SqliteStore,
    StateStore, ToolKvEntry, ToolPreference, ledger_namespace,
};

#[test]
fn sqlite_wal_pragmas_and_durability_across_reopen() {
    let dir = tempdir().unwrap();
    let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let db_path = settings.db_file().unwrap();
    assert_eq!(db_path, dir.path().join("data/nexa.db"));

    let ns = ledger_namespace("hssk", "health-checkup");
    assert_eq!(ns, "hssk:health-checkup");
    assert_eq!(ledger_namespace("offline-clean", ""), "offline-clean");

    {
        let store = SqliteStore::open(&db_path).unwrap();
        assert_eq!(store.schema_version().unwrap(), 2);
        assert_eq!(store.journal_mode().unwrap(), "wal");
        assert_eq!(store.busy_timeout_ms().unwrap(), 5000);

        store.mark_pending(&ns, "ID1|2026", 100.0).unwrap();
        assert_eq!(
            store.get_state(&ns, "ID1|2026").unwrap(),
            Some(LedgerState::Pending)
        );
        assert!(store.has_pending(&ns).unwrap());
        // Pending rows must NOT expose a confirmed record_id
        assert_eq!(store.lookup_record_id(&ns, "ID1|2026").unwrap(), None);

        store
            .mark_done(&ns, "ID1|2026", Some("P-42"), Some("REC-9001"), 105.0)
            .unwrap();
        assert!(!store.has_pending(&ns).unwrap());
        assert_eq!(
            store.get_state(&ns, "ID1|2026").unwrap(),
            Some(LedgerState::Done)
        );
        assert_eq!(
            store.lookup_record_id(&ns, "ID1|2026").unwrap().as_deref(),
            Some("REC-9001")
        );
    }

    // Reopen fresh handle and verify WAL state persisted cleanly
    let reopened = SqliteStore::open(&db_path).unwrap();
    assert_eq!(reopened.schema_version().unwrap(), 2);
    assert_eq!(
        reopened.get_state(&ns, "ID1|2026").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        reopened
            .lookup_record_id(&ns, "ID1|2026")
            .unwrap()
            .as_deref(),
        Some("REC-9001")
    );
}

#[test]
fn sqlite_namespace_isolation_and_reset_scope() {
    let store = SqliteStore::open_in_memory().unwrap();
    assert_eq!(store.schema_version().unwrap(), 2);
    assert_eq!(store.busy_timeout_ms().unwrap(), 5000);

    let ns_hssk = ledger_namespace("hssk", "health-checkup");
    let ns_other = ledger_namespace("other", "op");

    // Same dedup_key in two different namespaces must be completely isolated
    store.mark_pending(&ns_other, "KEY1", 10.0).unwrap();
    store
        .mark_done(&ns_other, "KEY1", Some("P1"), Some("R1"), 11.0)
        .unwrap();

    assert_eq!(store.get_state(&ns_hssk, "KEY1").unwrap(), None);
    assert_eq!(store.lookup_record_id(&ns_hssk, "KEY1").unwrap(), None);

    store.mark_pending(&ns_hssk, "KEY1", 12.0).unwrap();
    assert!(store.has_pending(&ns_hssk).unwrap());
    assert!(!store.has_pending(&ns_other).unwrap());
    assert_eq!(
        store.get_state(&ns_other, "KEY1").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store.get_state(&ns_hssk, "KEY1").unwrap(),
        Some(LedgerState::Pending)
    );

    // Resetting one namespace leaves the other untouched
    store.reset_namespace(&ns_hssk).unwrap();
    assert_eq!(store.get_state(&ns_hssk, "KEY1").unwrap(), None);
    assert!(!store.has_pending(&ns_hssk).unwrap());
    assert_eq!(
        store.get_state(&ns_other, "KEY1").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store
            .lookup_record_id(&ns_other, "KEY1")
            .unwrap()
            .as_deref(),
        Some("R1")
    );
}

#[test]
fn sqlite_v1_ledger_migrates_once_and_preserves_rows_on_concurrent_open() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("nexa.db");
    let original = Connection::open(&path).unwrap();
    original
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE ledger_entries (
                 namespace TEXT NOT NULL, dedup_key TEXT NOT NULL, state TEXT NOT NULL,
                 entity_id TEXT, record_id TEXT, updated_at REAL NOT NULL,
                 PRIMARY KEY (namespace, dedup_key)
             ) WITHOUT ROWID;
             INSERT INTO ledger_entries VALUES ('test', 'pending-key', 'pending', NULL, NULL, 5);
             INSERT INTO ledger_entries VALUES ('test', 'done-key', 'done', 'patient', 'record', 7);
             PRAGMA user_version = 1;",
        )
        .unwrap();

    let start = Barrier::new(2);
    thread::scope(|scope| {
        let readers = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    let store = SqliteStore::open(&path).unwrap();
                    assert_eq!(store.schema_version().unwrap(), 2);
                    let pending = store.list_pending("test").unwrap();
                    assert_eq!(pending.len(), 1);
                    assert_eq!(pending[0].dedup_key, "pending-key");
                    assert_eq!(pending[0].updated_at, 5.0);
                    assert_eq!(pending[0].last_run_id, None);
                    assert_eq!(pending[0].last_error_code, None);
                    assert_eq!(
                        store
                            .lookup_record_id("test", "done-key")
                            .unwrap()
                            .as_deref(),
                        Some("record")
                    );
                })
            })
            .collect::<Vec<_>>();
        for reader in readers {
            reader.join().unwrap();
        }
    });
}

#[test]
fn sqlite_pending_resolution_is_selective_and_diagnostics_are_bounded() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("nexa.db");
    let store = SqliteStore::open(&path).unwrap();
    store.mark_pending("other", "alpha", 1.0).unwrap();
    store.mark_pending("test", "beta", 1.0).unwrap();
    store
        .mark_pending_with_meta(
            "test",
            "alpha",
            Some("run-a"),
            Some(PENDING_ERR_IN_FLIGHT),
            1.0,
        )
        .unwrap();
    assert_eq!(store.count_pending("test").unwrap(), 2);
    assert_eq!(store.count_pending("other").unwrap(), 1);
    assert_eq!(store.list_pending("test").unwrap()[0].dedup_key, "alpha");

    let invalid = "synthetic diagnostic contents";
    assert!(
        store
            .mark_pending_with_meta("test", "invalid", None, Some(invalid), 2.0)
            .is_err()
    );
    assert!(
        store
            .record_pending_outcome("test", "alpha", None, invalid, 2.0)
            .is_err()
    );
    store
        .record_pending_outcome(
            "test",
            "alpha",
            Some("run-a"),
            PENDING_ERR_UNCERTAIN_TRANSPORT,
            3.0,
        )
        .unwrap();
    let pending = store.list_pending("test").unwrap();
    assert_eq!(pending[0].dedup_key, "beta");
    assert_eq!(pending[1].last_run_id.as_deref(), Some("run-a"));
    assert_eq!(
        pending[1].last_error_code.as_deref(),
        Some(PENDING_ERR_UNCERTAIN_TRANSPORT)
    );

    assert_eq!(
        store
            .resolve_pending_done("test", "alpha", Some("entity"), Some("record"), 4.0)
            .unwrap(),
        PendingMutationOutcome::Applied
    );
    store
        .record_pending_outcome("test", "alpha", None, PENDING_ERR_IN_FLIGHT, 5.0)
        .unwrap();
    assert_eq!(
        store
            .resolve_pending_done("test", "alpha", None, None, 5.0)
            .unwrap(),
        PendingMutationOutcome::NotPending
    );
    assert_eq!(
        store.clear_pending_entry("test", "alpha").unwrap(),
        PendingMutationOutcome::NotPending
    );
    assert_eq!(
        store.clear_pending_entry("test", "beta").unwrap(),
        PendingMutationOutcome::Applied
    );
    assert_eq!(
        store.clear_pending_entry("test", "beta").unwrap(),
        PendingMutationOutcome::NotPending
    );
    assert_eq!(store.get_state("test", "beta").unwrap(), None);
    assert_eq!(store.count_pending("test").unwrap(), 0);
    assert_eq!(store.count_pending("other").unwrap(), 1);

    store
        .mark_pending_with_meta(
            "test",
            "sent",
            Some("run-b"),
            Some(PENDING_ERR_IN_FLIGHT),
            2.0,
        )
        .unwrap();
    store.mark_done("test", "sent", None, None, 4.0).unwrap();
    let reader = Connection::open(path).unwrap();
    let diagnostics = |key: &str| -> (Option<String>, Option<String>, Option<String>) {
        reader.query_row(
            "SELECT last_run_id, last_error_code, record_id FROM ledger_entries WHERE namespace = 'test' AND dedup_key = ?1",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap()
    };
    assert_eq!(
        diagnostics("alpha"),
        (Some("run-a".into()), None, Some("record".into()))
    );
    assert_eq!(diagnostics("sent"), (Some("run-b".into()), None, None));
}

#[test]
fn sqlite_runs_insert_and_multi_filter_queries() {
    let store = SqliteStore::open_in_memory().unwrap();

    let runs = [
        RunRecord {
            id: "r1".into(),
            tool_id: "hssk".into(),
            workflow_id: "health-checkup".into(),
            kind: "create".into(),
            dry_run: true,
            started_at: "2026-11-28T10:00:00Z".into(),
            finished_at: Some("2026-11-28T10:00:05Z".into()),
            duration_ms: 5000,
            total_rows: 10,
            ok_count: 10,
            failed_count: 0,
            skipped_count: 0,
            aborted: false,
            abort_reason: String::new(),
            run_dir: "/tmp/r1".into(),
            has_results_xlsx: true,
            has_failed_rows_xlsx: false,
        },
        RunRecord {
            id: "r2".into(),
            tool_id: "hssk".into(),
            workflow_id: "health-checkup".into(),
            kind: "create".into(),
            dry_run: false,
            started_at: "2026-11-28T11:00:00Z".into(),
            finished_at: Some("2026-11-28T11:01:00Z".into()),
            duration_ms: 60000,
            total_rows: 10,
            ok_count: 8,
            failed_count: 2,
            skipped_count: 0,
            aborted: false,
            abort_reason: String::new(),
            run_dir: "/tmp/r2".into(),
            has_results_xlsx: true,
            has_failed_rows_xlsx: true,
        },
        RunRecord {
            id: "r3".into(),
            tool_id: "hssk".into(),
            workflow_id: "other-workflow".into(),
            kind: "delete".into(),
            dry_run: false,
            started_at: "2026-11-28T12:00:00Z".into(),
            finished_at: None,
            duration_ms: 1200,
            total_rows: 3,
            ok_count: 1,
            failed_count: 1,
            skipped_count: 1,
            aborted: true,
            abort_reason: "cancelled".into(),
            run_dir: "/tmp/r3".into(),
            has_results_xlsx: true,
            has_failed_rows_xlsx: true,
        },
        RunRecord {
            id: "r4".into(),
            tool_id: "mock-portal".into(),
            workflow_id: "export".into(),
            kind: "export".into(),
            dry_run: false,
            started_at: "2026-11-28T13:00:00Z".into(),
            finished_at: Some("2026-11-28T13:00:30Z".into()),
            duration_ms: 30000,
            total_rows: 50,
            ok_count: 50,
            failed_count: 0,
            skipped_count: 0,
            aborted: false,
            abort_reason: String::new(),
            run_dir: "/tmp/r4".into(),
            has_results_xlsx: true,
            has_failed_rows_xlsx: false,
        },
    ];

    for r in &runs {
        store.record_run(r).unwrap();
    }

    // Default ordering: newest started_at first
    let all = store.list_runs(&RunFilter::default()).unwrap();
    let ids: Vec<&str> = all.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, vec!["r4", "r3", "r2", "r1"]);

    // Filter by tool_id + dry_run
    let live_hssk = store
        .list_runs(&RunFilter {
            tool_id: Some("hssk".into()),
            dry_run: Some(false),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(
        live_hssk.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec!["r3", "r2"]
    );

    // Filter by tool_id + workflow_id + kind + dry_run
    let live_create = store
        .list_runs(&RunFilter {
            tool_id: Some("hssk".into()),
            workflow_id: Some("health-checkup".into()),
            kind: Some("create".into()),
            dry_run: Some(false),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(live_create.len(), 1);
    assert_eq!(live_create[0].id, "r2");
    assert_eq!(live_create[0].ok_count, 8);
    assert_eq!(live_create[0].failed_count, 2);
    assert!(live_create[0].has_failed_rows_xlsx);

    // Limit + offset pagination
    let page = store
        .list_runs(&RunFilter {
            limit: Some(2),
            offset: Some(1),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(
        page.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec!["r3", "r2"]
    );

    // Upsert existing run id updates fields in place
    let mut updated_r3 = runs[2].clone();
    updated_r3.aborted = false;
    updated_r3.abort_reason.clear();
    updated_r3.ok_count = 3;
    store.record_run(&updated_r3).unwrap();
    let fetched = store
        .list_runs(&RunFilter {
            kind: Some("delete".into()),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(fetched.len(), 1);
    assert!(!fetched[0].aborted);
    assert_eq!(fetched[0].ok_count, 3);
}

#[test]
fn sqlite_export_presets_crud_and_uniqueness() {
    let store = SqliteStore::open_in_memory().unwrap();

    let p1 = ExportPreset {
        id: "preset-1".into(),
        namespace: "hssk:record-export".into(),
        name: "Default Columns".into(),
        fields_json: r#"["medicalIdentifierCode","pulse"]"#.into(),
        updated_at: "2026-11-28T10:00:00Z".into(),
    };
    let p2 = ExportPreset {
        id: "preset-2".into(),
        namespace: "hssk:record-export".into(),
        name: "Full Vitals".into(),
        fields_json: r#"["medicalIdentifierCode","pulse","temperature"]"#.into(),
        updated_at: "2026-11-28T11:00:00Z".into(),
    };
    let p_other = ExportPreset {
        id: "preset-3".into(),
        namespace: "other-tool:export".into(),
        name: "Default Columns".into(),
        fields_json: r#"["id"]"#.into(),
        updated_at: "2026-11-28T12:00:00Z".into(),
    };

    store.save_preset(&p1).unwrap();
    store.save_preset(&p2).unwrap();
    store.save_preset(&p_other).unwrap();

    let listed = store.list_presets("hssk:record-export").unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, "preset-2");
    assert_eq!(listed[1].id, "preset-1");

    // Update existing preset by id
    let mut p1_updated = p1.clone();
    p1_updated.fields_json = r#"["medicalIdentifierCode","bmi"]"#.into();
    p1_updated.updated_at = "2026-11-28T13:00:00Z".into();
    store.save_preset(&p1_updated).unwrap();

    let listed_after_update = store.list_presets("hssk:record-export").unwrap();
    assert_eq!(listed_after_update[0].id, "preset-1");
    assert_eq!(
        listed_after_update[0].fields_json,
        r#"["medicalIdentifierCode","bmi"]"#
    );

    // Duplicate (namespace, name) under a different id fails cleanly
    let dup_name = ExportPreset {
        id: "preset-dup".into(),
        namespace: "hssk:record-export".into(),
        name: "Full Vitals".into(),
        fields_json: "[]".into(),
        updated_at: "2026-11-28T14:00:00Z".into(),
    };
    assert!(matches!(
        store.save_preset(&dup_name),
        Err(StorageError::Sqlite(_))
    ));

    // Delete preset
    store.delete_preset("preset-1").unwrap();
    let after_del = store.list_presets("hssk:record-export").unwrap();
    assert_eq!(after_del.len(), 1);
    assert_eq!(after_del[0].id, "preset-2");
    assert_eq!(store.list_presets("other-tool:export").unwrap().len(), 1);
}

#[test]
fn sqlite_busy_timeout_waits_for_brief_concurrent_write_lock() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("busy.db");
    let store = Arc::new(SqliteStore::open(&db_path).unwrap());

    // Hold a brief EXCLUSIVE transaction on a second SQLite connection
    let external_conn = Connection::open(&db_path).unwrap();
    external_conn.execute_batch("BEGIN IMMEDIATE;").unwrap();

    let writer = Arc::clone(&store);
    let handle = thread::spawn(move || writer.mark_pending("hssk:health-checkup", "CONC|1", 42.0));

    // Release external write lock after 120ms — well under the 5000ms busy_timeout
    thread::sleep(Duration::from_millis(120));
    external_conn.execute_batch("COMMIT;").unwrap();

    handle.join().unwrap().unwrap();
    assert_eq!(
        store.get_state("hssk:health-checkup", "CONC|1").unwrap(),
        Some(LedgerState::Pending)
    );
}

#[test]
fn sqlite_catalog_cache_namespace_isolation_and_tool_delete() {
    let store = SqliteStore::open_in_memory().unwrap();

    assert_eq!(store.get_catalog("hssk", "exam_objects").unwrap(), None);
    assert!(store.list_catalogs("hssk").unwrap().is_empty());

    store
        .upsert_catalog(
            "hssk",
            "provinces_new",
            r#"[{"code":"01","name":"Hà Nội"}]"#,
            "2026-12-01T10:00:00Z",
        )
        .unwrap();
    store
        .upsert_catalog(
            "hssk",
            "exam_objects",
            r#"[{"code":"58","description":"KSK: Định kỳ"}]"#,
            "2026-12-01T10:01:00Z",
        )
        .unwrap();
    store
        .upsert_catalog(
            "hssk:health-checkup",
            "jobs",
            r#"[{"code":"00","name":"00 - Khác"}]"#,
            "2026-12-01T10:02:00Z",
        )
        .unwrap();
    // Prefix trap: `hssk_extra` must NOT match `hssk` or `hssk:%`
    store
        .upsert_catalog(
            "hssk_extra",
            "jobs",
            r#"[{"code":"99","name":"Extra"}]"#,
            "2026-12-01T10:03:00Z",
        )
        .unwrap();
    store
        .upsert_catalog(
            "hssk_extra:sub",
            "other",
            r#"[{"code":"88","name":"Extra Sub"}]"#,
            "2026-12-01T10:04:00Z",
        )
        .unwrap();

    // list_catalogs returns entries for the requested namespace ordered by catalog_key ASC
    let listed = store.list_catalogs("hssk").unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|c| c.catalog_key.as_str())
            .collect::<Vec<_>>(),
        vec!["exam_objects", "provinces_new"]
    );
    assert_eq!(
        store.get_catalog("hssk:health-checkup", "jobs").unwrap(),
        Some(CachedCatalog {
            namespace: "hssk:health-checkup".into(),
            catalog_key: "jobs".into(),
            items_json: r#"[{"code":"00","name":"00 - Khác"}]"#.into(),
            fetched_at: "2026-12-01T10:02:00Z".into(),
        })
    );

    // Overwrite existing (namespace, catalog_key) updates in place
    store
        .upsert_catalog(
            "hssk:health-checkup",
            "jobs",
            r#"[{"code":"04","name":"04 - Công nhân"}]"#,
            "2026-12-03T12:00:00Z",
        )
        .unwrap();
    let updated = store
        .get_catalog("hssk:health-checkup", "jobs")
        .unwrap()
        .unwrap();
    assert_eq!(
        updated.items_json,
        r#"[{"code":"04","name":"04 - Công nhân"}]"#
    );
    assert_eq!(updated.fetched_at, "2026-12-03T12:00:00Z");

    // count_catalogs_for_tool / delete_catalogs_for_tool match `hssk` and `hssk:%` only
    assert_eq!(store.count_catalogs_for_tool("hssk").unwrap(), 3);
    assert_eq!(store.count_catalogs_for_tool("hssk_extra").unwrap(), 2);

    let deleted = store.delete_catalogs_for_tool("hssk").unwrap();
    assert_eq!(deleted, 3);
    assert_eq!(store.count_catalogs_for_tool("hssk").unwrap(), 0);
    assert!(store.list_catalogs("hssk").unwrap().is_empty());
    assert!(
        store
            .list_catalogs("hssk:health-checkup")
            .unwrap()
            .is_empty()
    );

    // `hssk_extra` and `hssk_extra:sub` remain completely untouched
    assert_eq!(store.count_catalogs_for_tool("hssk_extra").unwrap(), 2);
    assert!(store.get_catalog("hssk_extra", "jobs").unwrap().is_some());
    assert!(
        store
            .get_catalog("hssk_extra:sub", "other")
            .unwrap()
            .is_some()
    );
}

#[test]
fn sqlite_lookup_unique_record_id_by_prefix_handles_uniqueness_escapes_and_isolation() {
    let store = SqliteStore::open_in_memory().unwrap();
    let ns_main = "hssk:health-checkup";
    let ns_other = "other:op";

    store
        .mark_done(
            ns_main,
            "079090001234|17/06/2026",
            Some("P1"),
            Some("REC-UNIQUE"),
            100.0,
        )
        .unwrap();
    store
        .mark_pending(ns_main, "079090001234|18/06/2026", 101.0)
        .unwrap();
    store
        .mark_done(
            ns_main,
            "079090001234|19/06/2026",
            Some("P1"),
            Some(""),
            102.0,
        )
        .unwrap();
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_main, "079090001234|")
            .unwrap()
            .as_deref(),
        Some("REC-UNIQUE")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_main, "079090009999|")
            .unwrap(),
        None
    );

    // Ambiguous multi-visit entity (>= 2 done rows with non-empty record_id) -> None
    store
        .mark_done(
            ns_main,
            "079090005678|17/06/2026",
            Some("P2"),
            Some("REC-V1"),
            110.0,
        )
        .unwrap();
    store
        .mark_done(
            ns_main,
            "079090005678|20/06/2026",
            Some("P2"),
            Some("REC-V2"),
            111.0,
        )
        .unwrap();
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_main, "079090005678|")
            .unwrap(),
        None
    );

    // Prefix special characters (%, _, \) must be escaped literally and not act as LIKE wildcards
    store
        .mark_done(
            ns_main,
            "ID%1|17/06/2026",
            Some("P3"),
            Some("REC-PCT"),
            120.0,
        )
        .unwrap();
    store
        .mark_done(
            ns_main,
            "ID991|17/06/2026",
            Some("P4"),
            Some("REC-991"),
            121.0,
        )
        .unwrap();
    store
        .mark_done(
            ns_main,
            "ID_1|17/06/2026",
            Some("P5"),
            Some("REC-UND"),
            122.0,
        )
        .unwrap();
    store
        .mark_done(
            ns_main,
            "IDx1|17/06/2026",
            Some("P6"),
            Some("REC-X1"),
            123.0,
        )
        .unwrap();
    store
        .mark_done(
            ns_main,
            "ID\\1|17/06/2026",
            Some("P7"),
            Some("REC-BS"),
            124.0,
        )
        .unwrap();

    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_main, "ID%1|")
            .unwrap()
            .as_deref(),
        Some("REC-PCT")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_main, "ID_1|")
            .unwrap()
            .as_deref(),
        Some("REC-UND")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_main, "ID\\1|")
            .unwrap()
            .as_deref(),
        Some("REC-BS")
    );

    // Namespace isolation
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_other, "079090001234|")
            .unwrap(),
        None
    );
    store
        .mark_done(
            ns_other,
            "079090001234|17/06/2026",
            Some("P1"),
            Some("REC-OTHER"),
            130.0,
        )
        .unwrap();
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_other, "079090001234|")
            .unwrap()
            .as_deref(),
        Some("REC-OTHER")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_main, "079090001234|")
            .unwrap()
            .as_deref(),
        Some("REC-UNIQUE")
    );
}

#[test]
fn sqlite_prefix_lookup_uses_primary_key_index_range_seek() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("prefix_seek.db");
    let store = SqliteStore::open(&db_path).unwrap();
    let ns = "hssk:health-checkup";

    // Seed rows so the planner has realistic table state
    for i in 0..50 {
        store
            .mark_done(
                ns,
                &format!("079090{i:06}|17/06/2026"),
                Some(&format!("P-{i}")),
                Some(&format!("REC-{i}")),
                100.0 + i as f64,
            )
            .unwrap();
    }

    // Verify EXPLAIN QUERY PLAN uses PRIMARY KEY index range seek (not SCAN)
    let conn = Connection::open(&db_path).unwrap();
    let explain = |sql: &str, params: &[&dyn rusqlite::ToSql]| -> Vec<String> {
        let mut stmt = conn.prepare(sql).unwrap();
        let rows = stmt
            .query_map(params, |row| row.get::<_, String>(3))
            .unwrap();
        rows.map(|r| r.unwrap()).collect()
    };

    let bounded_plan = explain(
        "EXPLAIN QUERY PLAN
         SELECT record_id FROM ledger_entries
         WHERE namespace = ?1
           AND dedup_key >= ?2
           AND dedup_key < ?3
           AND state = 'done'
           AND record_id IS NOT NULL AND record_id != ''
         LIMIT 2",
        &[&ns, &"079090000010|", &"079090000010}"],
    );
    let bounded_joined = bounded_plan.join(" | ");
    assert!(
        bounded_joined.contains("SEARCH ledger_entries USING PRIMARY KEY"),
        "expected PRIMARY KEY index seek in bounded plan, got: {bounded_joined}"
    );
    assert!(
        bounded_joined.contains("dedup_key>?") && bounded_joined.contains("dedup_key<?"),
        "expected bounded dedup_key range predicates in PRIMARY KEY seek, got: {bounded_joined}"
    );
    assert!(
        !bounded_joined.contains("SCAN"),
        "bounded prefix lookup must not perform table SCAN, got: {bounded_joined}"
    );

    let unbounded_plan = explain(
        "EXPLAIN QUERY PLAN
         SELECT record_id FROM ledger_entries
         WHERE namespace = ?1
           AND dedup_key >= ?2
           AND state = 'done'
           AND record_id IS NOT NULL AND record_id != ''
         LIMIT 2",
        &[&ns, &"\u{10FFFF}"],
    );
    let unbounded_joined = unbounded_plan.join(" | ");
    assert!(
        unbounded_joined.contains("SEARCH ledger_entries USING PRIMARY KEY"),
        "expected PRIMARY KEY index seek in unbounded plan, got: {unbounded_joined}"
    );
    assert!(
        unbounded_joined.contains("dedup_key>?"),
        "expected lower-bound dedup_key range predicate in PRIMARY KEY seek, got: {unbounded_joined}"
    );
    assert!(
        !unbounded_joined.contains("SCAN"),
        "unbounded prefix lookup must not perform table SCAN, got: {unbounded_joined}"
    );

    // Multibyte Vietnamese UTF-8 prefixes (including adjacent Unicode scalar values Ệ U+1EC6 / ệ U+1EC7)
    let ns_utf8 = "utf8:test";
    store
        .mark_done(
            ns_utf8,
            "Nguyễn Văn Á|17/06/2026",
            Some("PV1"),
            Some("REC-VN-1"),
            200.0,
        )
        .unwrap();
    store
        .mark_done(
            ns_utf8,
            "Nguyễn Văn À|17/06/2026",
            Some("PV2"),
            Some("REC-VN-2"),
            201.0,
        )
        .unwrap();
    store
        .mark_done(
            ns_utf8,
            "Phạm Thị Ệ|17/06/2026",
            Some("PV3"),
            Some("REC-VN-UPPER-E"),
            202.0,
        )
        .unwrap();
    store
        .mark_done(
            ns_utf8,
            "Phạm Thị ệ|17/06/2026",
            Some("PV4"),
            Some("REC-VN-LOWER-E"),
            203.0,
        )
        .unwrap();

    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_utf8, "Nguyễn Văn Á|")
            .unwrap()
            .as_deref(),
        Some("REC-VN-1")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_utf8, "Nguyễn Văn ")
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_utf8, "Phạm Thị Ệ")
            .unwrap()
            .as_deref(),
        Some("REC-VN-UPPER-E")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_utf8, "Phạm Thị ệ")
            .unwrap()
            .as_deref(),
        Some("REC-VN-LOWER-E")
    );

    // Surrogate boundary (U+D7FF -> U+E000), UTF-8 width transitions, and high codepoints
    let ns_bound = "boundary:test";
    for (key, rec) in [
        ("k\u{007F}|1", "REC-1B"),
        ("k\u{0080}|1", "REC-2B"),
        ("k\u{07FF}|1", "REC-2B-MAX"),
        ("k\u{0800}|1", "REC-3B-MIN"),
        ("k\u{FFFF}|1", "REC-3B-MAX"),
        ("k\u{10000}|1", "REC-4B-MIN"),
        ("s\u{D7FF}|1", "REC-SUR-LO"),
        ("s\u{E000}|1", "REC-SUR-HI"),
        ("h\u{10FFFE}|1", "REC-HI-PENULT"),
        ("h\u{10FFFF}|1", "REC-HI-MAX"),
        ("i|1", "REC-NEXT-CHAR"),
    ] {
        store
            .mark_done(ns_bound, key, None, Some(rec), 300.0)
            .unwrap();
    }

    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_bound, "k\u{007F}")
            .unwrap()
            .as_deref(),
        Some("REC-1B")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_bound, "k\u{07FF}")
            .unwrap()
            .as_deref(),
        Some("REC-2B-MAX")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_bound, "k\u{FFFF}")
            .unwrap()
            .as_deref(),
        Some("REC-3B-MAX")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_bound, "s\u{D7FF}")
            .unwrap()
            .as_deref(),
        Some("REC-SUR-LO")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_bound, "s\u{E000}")
            .unwrap()
            .as_deref(),
        Some("REC-SUR-HI")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_bound, "h\u{10FFFE}")
            .unwrap()
            .as_deref(),
        Some("REC-HI-PENULT")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_bound, "h\u{10FFFF}")
            .unwrap()
            .as_deref(),
        Some("REC-HI-MAX")
    );

    // All-char::MAX (\u{10FFFF}) prefix (unbounded upper = None)
    let ns_max = "charmax:test";
    store
        .mark_done(ns_max, "\u{10FFFE}|1", None, Some("REC-BELOW-MAX"), 400.0)
        .unwrap();
    store
        .mark_done(ns_max, "\u{10FFFF}|1", None, Some("REC-MAX-1"), 401.0)
        .unwrap();
    store
        .mark_done(
            ns_max,
            "\u{10FFFF}\u{10FFFF}|1",
            None,
            Some("REC-MAX-2"),
            402.0,
        )
        .unwrap();

    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_max, "\u{10FFFF}\u{10FFFF}")
            .unwrap()
            .as_deref(),
        Some("REC-MAX-2")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_max, "\u{10FFFF}|")
            .unwrap()
            .as_deref(),
        Some("REC-MAX-1")
    );
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_max, "\u{10FFFF}")
            .unwrap(),
        None
    );

    // Empty prefix matches existing LIKE '%' semantics (unique done row -> Some, 0 or >=2 -> None)
    let ns_empty = "empty-prefix:test";
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_empty, "")
            .unwrap(),
        None
    );
    store.mark_pending(ns_empty, "A|1", 500.0).unwrap();
    store
        .mark_done(ns_empty, "B|1", None, Some("REC-ONLY"), 501.0)
        .unwrap();
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_empty, "")
            .unwrap()
            .as_deref(),
        Some("REC-ONLY")
    );
    store
        .mark_done(ns_empty, "C|1", None, Some("REC-SECOND"), 502.0)
        .unwrap();
    assert_eq!(
        store
            .lookup_unique_record_id_by_prefix(ns_empty, "")
            .unwrap(),
        None
    );
}

#[test]
fn sqlite_tool_kv_crud_count_and_clear() {
    let store = SqliteStore::open_in_memory().unwrap();

    assert_eq!(store.get_kv("excel-clean", "last_sheet").unwrap(), None);
    assert_eq!(store.count_tool_kv("excel-clean").unwrap(), 0);
    assert!(store.list_kv("excel-clean").unwrap().is_empty());

    store
        .set_kv("excel-clean", "z_key", r#"123"#, "2026-12-05T01:00:00Z")
        .unwrap();
    store
        .set_kv(
            "excel-clean",
            "a_key",
            r#"{"trim":true}"#,
            "2026-12-05T01:01:00Z",
        )
        .unwrap();
    store
        .set_kv("hssk", "a_key", r#"{"other":1}"#, "2026-12-05T01:02:00Z")
        .unwrap();

    assert_eq!(store.count_tool_kv("excel-clean").unwrap(), 2);
    assert_eq!(store.count_tool_kv("hssk").unwrap(), 1);

    let listed = store.list_kv("excel-clean").unwrap();
    assert_eq!(
        listed.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
        vec!["a_key", "z_key"]
    );
    assert_eq!(
        store.get_kv("excel-clean", "a_key").unwrap(),
        Some(ToolKvEntry {
            tool_id: "excel-clean".into(),
            key: "a_key".into(),
            value_json: r#"{"trim":true}"#.into(),
            updated_at: "2026-12-05T01:01:00Z".into(),
        })
    );

    // Upsert updates existing key in place
    store
        .set_kv(
            "excel-clean",
            "a_key",
            r#"{"trim":false}"#,
            "2026-12-05T01:05:00Z",
        )
        .unwrap();
    assert_eq!(
        store
            .get_kv("excel-clean", "a_key")
            .unwrap()
            .unwrap()
            .value_json,
        r#"{"trim":false}"#
    );

    // Delete single key
    store.delete_kv("excel-clean", "z_key").unwrap();
    assert_eq!(store.count_tool_kv("excel-clean").unwrap(), 1);

    // Clear tool removes all keys for that tool only
    let cleared = store.clear_tool_kv("excel-clean").unwrap();
    assert_eq!(cleared, 1);
    assert_eq!(store.count_tool_kv("excel-clean").unwrap(), 0);
    assert_eq!(store.count_tool_kv("hssk").unwrap(), 1);
}

#[test]
fn sqlite_tool_preferences_crud_and_atomic_batch() {
    let store = SqliteStore::open_in_memory().unwrap();

    assert_eq!(store.get_tool_preference("hssk").unwrap(), None);
    assert!(store.list_tool_preferences().unwrap().is_empty());

    let p_hssk = ToolPreference {
        tool_id: "hssk".into(),
        enabled: true,
        pinned: true,
        sort_order: Some(1),
        updated_at: "2026-12-05T01:00:00Z".into(),
    };
    let p_clean = ToolPreference {
        tool_id: "excel-clean".into(),
        enabled: true,
        pinned: false,
        sort_order: None,
        updated_at: "2026-12-05T01:00:00Z".into(),
    };
    store.upsert_tool_preference(&p_clean).unwrap();
    store.upsert_tool_preference(&p_hssk).unwrap();

    assert_eq!(store.get_tool_preference("hssk").unwrap(), Some(p_hssk));
    // Ordered by sort_order ASC (NULLS last) then tool_id ASC
    let listed = store.list_tool_preferences().unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|p| p.tool_id.as_str())
            .collect::<Vec<_>>(),
        vec!["hssk", "excel-clean"]
    );

    // Atomic batch reorder across 3 tools
    let batch = vec![
        ToolPreference {
            tool_id: "excel-clean".into(),
            enabled: true,
            pinned: true,
            sort_order: Some(0),
            updated_at: "2026-12-05T02:00:00Z".into(),
        },
        ToolPreference {
            tool_id: "mock-portal".into(),
            enabled: false,
            pinned: false,
            sort_order: Some(1),
            updated_at: "2026-12-05T02:00:00Z".into(),
        },
        ToolPreference {
            tool_id: "hssk".into(),
            enabled: true,
            pinned: true,
            sort_order: Some(2),
            updated_at: "2026-12-05T02:00:00Z".into(),
        },
    ];
    store.upsert_tool_preferences_batch(&batch).unwrap();

    let after_batch = store.list_tool_preferences().unwrap();
    assert_eq!(
        after_batch
            .iter()
            .map(|p| (p.tool_id.as_str(), p.enabled, p.pinned, p.sort_order))
            .collect::<Vec<_>>(),
        vec![
            ("excel-clean", true, true, Some(0)),
            ("mock-portal", false, false, Some(1)),
            ("hssk", true, true, Some(2)),
        ]
    );

    store.delete_tool_preference("mock-portal").unwrap();
    assert_eq!(store.get_tool_preference("mock-portal").unwrap(), None);
    assert_eq!(store.list_tool_preferences().unwrap().len(), 2);
}
