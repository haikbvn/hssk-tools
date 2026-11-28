use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rusqlite::Connection;
use tempfile::tempdir;

use hssk_platform::config::Settings;
use hssk_platform::errors::StorageError;
use hssk_platform::storage::{
    ExportPreset, LedgerState, RunFilter, RunRecord, SqliteStore, StateStore,
};

#[test]
fn sqlite_wal_pragmas_and_durability_across_reopen() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let db_path = settings.db_file().unwrap();
    assert_eq!(db_path, dir.path().join("data/hssk.db"));

    {
        let store = SqliteStore::open(&db_path).unwrap();
        assert_eq!(store.schema_version().unwrap(), 1);
        assert_eq!(store.journal_mode().unwrap(), "wal");
        assert_eq!(store.busy_timeout_ms().unwrap(), 5000);

        store
            .mark_pending("medical-history", "ID1|2026", 100.0)
            .unwrap();
        assert_eq!(
            store.get_state("medical-history", "ID1|2026").unwrap(),
            Some(LedgerState::Pending)
        );
        assert!(store.has_pending("medical-history").unwrap());
        // Pending rows must NOT expose a confirmed record_id
        assert_eq!(
            store
                .lookup_record_id("medical-history", "ID1|2026")
                .unwrap(),
            None
        );

        store
            .mark_done(
                "medical-history",
                "ID1|2026",
                Some("P-42"),
                Some("REC-9001"),
                105.0,
            )
            .unwrap();
        assert!(!store.has_pending("medical-history").unwrap());
        assert_eq!(
            store.get_state("medical-history", "ID1|2026").unwrap(),
            Some(LedgerState::Done)
        );
        assert_eq!(
            store
                .lookup_record_id("medical-history", "ID1|2026")
                .unwrap()
                .as_deref(),
            Some("REC-9001")
        );
    }

    // Reopen fresh handle and verify WAL state persisted cleanly
    let reopened = SqliteStore::open(&db_path).unwrap();
    assert_eq!(reopened.schema_version().unwrap(), 1);
    assert_eq!(
        reopened.get_state("medical-history", "ID1|2026").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        reopened
            .lookup_record_id("medical-history", "ID1|2026")
            .unwrap()
            .as_deref(),
        Some("REC-9001")
    );
}

#[test]
fn sqlite_module_isolation_and_reset_scope() {
    let store = SqliteStore::open_in_memory().unwrap();
    assert_eq!(store.schema_version().unwrap(), 1);
    assert_eq!(store.busy_timeout_ms().unwrap(), 5000);

    // Same dedup_key in two different modules must be completely isolated
    store.mark_pending("medical-history", "KEY1", 10.0).unwrap();
    store
        .mark_done("medical-history", "KEY1", Some("P1"), Some("R1"), 11.0)
        .unwrap();

    assert_eq!(store.get_state("health-checkup", "KEY1").unwrap(), None);
    assert_eq!(
        store.lookup_record_id("health-checkup", "KEY1").unwrap(),
        None
    );

    store.mark_pending("health-checkup", "KEY1", 12.0).unwrap();
    assert!(store.has_pending("health-checkup").unwrap());
    assert!(!store.has_pending("medical-history").unwrap());
    assert_eq!(
        store.get_state("medical-history", "KEY1").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store.get_state("health-checkup", "KEY1").unwrap(),
        Some(LedgerState::Pending)
    );

    // Resetting one module leaves the other untouched
    store.reset_module("health-checkup").unwrap();
    assert_eq!(store.get_state("health-checkup", "KEY1").unwrap(), None);
    assert!(!store.has_pending("health-checkup").unwrap());
    assert_eq!(
        store.get_state("medical-history", "KEY1").unwrap(),
        Some(LedgerState::Done)
    );
    assert_eq!(
        store
            .lookup_record_id("medical-history", "KEY1")
            .unwrap()
            .as_deref(),
        Some("R1")
    );
}

#[test]
fn sqlite_runs_insert_and_multi_filter_queries() {
    let store = SqliteStore::open_in_memory().unwrap();

    let runs = [
        RunRecord {
            id: "r1".into(),
            module_id: "medical-history".into(),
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
            module_id: "medical-history".into(),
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
            module_id: "medical-history".into(),
            kind: "update".into(),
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
            module_id: "record-export".into(),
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

    // Filter by module_id + dry_run
    let live_mh = store
        .list_runs(&RunFilter {
            module_id: Some("medical-history".into()),
            dry_run: Some(false),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(
        live_mh.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec!["r3", "r2"]
    );

    // Filter by module_id + kind + dry_run
    let live_create = store
        .list_runs(&RunFilter {
            module_id: Some("medical-history".into()),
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
            kind: Some("update".into()),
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
        module_id: "record-export".into(),
        name: "Default Columns".into(),
        fields_json: r#"["medicalIdentifierCode","pulse"]"#.into(),
        updated_at: "2026-11-28T10:00:00Z".into(),
    };
    let p2 = ExportPreset {
        id: "preset-2".into(),
        module_id: "record-export".into(),
        name: "Full Vitals".into(),
        fields_json: r#"["medicalIdentifierCode","pulse","temperature"]"#.into(),
        updated_at: "2026-11-28T11:00:00Z".into(),
    };
    let p_other = ExportPreset {
        id: "preset-3".into(),
        module_id: "other-module".into(),
        name: "Default Columns".into(),
        fields_json: r#"["id"]"#.into(),
        updated_at: "2026-11-28T12:00:00Z".into(),
    };

    store.save_preset(&p1).unwrap();
    store.save_preset(&p2).unwrap();
    store.save_preset(&p_other).unwrap();

    let listed = store.list_presets("record-export").unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, "preset-2");
    assert_eq!(listed[1].id, "preset-1");

    // Update existing preset by id
    let mut p1_updated = p1.clone();
    p1_updated.fields_json = r#"["medicalIdentifierCode","bmi"]"#.into();
    p1_updated.updated_at = "2026-11-28T13:00:00Z".into();
    store.save_preset(&p1_updated).unwrap();

    let listed_after_update = store.list_presets("record-export").unwrap();
    assert_eq!(listed_after_update[0].id, "preset-1");
    assert_eq!(
        listed_after_update[0].fields_json,
        r#"["medicalIdentifierCode","bmi"]"#
    );

    // Duplicate (module_id, name) under a different id fails cleanly
    let dup_name = ExportPreset {
        id: "preset-dup".into(),
        module_id: "record-export".into(),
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
    let after_del = store.list_presets("record-export").unwrap();
    assert_eq!(after_del.len(), 1);
    assert_eq!(after_del[0].id, "preset-2");
    assert_eq!(store.list_presets("other-module").unwrap().len(), 1);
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
    let handle = thread::spawn(move || writer.mark_pending("medical-history", "CONC|1", 42.0));

    // Release external write lock after 120ms — well under the 5000ms busy_timeout
    thread::sleep(Duration::from_millis(120));
    external_conn.execute_batch("COMMIT;").unwrap();

    handle.join().unwrap().unwrap();
    assert_eq!(
        store.get_state("medical-history", "CONC|1").unwrap(),
        Some(LedgerState::Pending)
    );
}
