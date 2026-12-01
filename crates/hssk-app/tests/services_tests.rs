use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use calamine::{Data, Reader, open_workbook_auto};
use serde_json::{Map, json};
use tempfile::tempdir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use hssk_app::{
    AutofillService, BatchMode, BatchOperation, BatchRunRequest, BatchService, Callbacks,
    ClinicalModule, DEFAULT_MODULE_ID, ExecutionMode, ExportPresetService, FacilityReadiness,
    FacilitySource, HistoryService, MappingConfig, MappingProfileService, MappingSource,
    MedicalHistoryModule, ModuleCapabilities, ModuleRegistry, NavGroup, RecordSchema,
    SessionService, TemplateMode, ValidationService, default_autofilled_output_path, make_template,
    read_rows,
};
use hssk_platform::api::client::ApiClient;
use hssk_platform::auth::{Credentials, InMemorySecretStore, OtpCode, ProfileOutcome};
use hssk_platform::config::Settings;
use hssk_platform::errors::{HsskError, MappingResolveError, StorageError};
use hssk_platform::events::{Language, MessageCode, Msg};
use hssk_platform::storage::{RunFilter, RunRecord, SqliteStore, StateStore};
use tokio_util::sync::CancellationToken;

fn write_autofill_xlsx(path: &Path, rows: &[(&str, &str, Option<i64>, Option<&str>)]) {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu").unwrap();
    ws.write_string(0, 0, "Mã định danh").unwrap();
    ws.write_string(0, 1, "Ngày khám").unwrap();
    ws.write_string(0, 2, "Mạch").unwrap();
    ws.write_string(0, 3, "Mã hồ sơ").unwrap();

    for (idx, (id, date, pulse, rid)) in rows.iter().enumerate() {
        let r = (idx + 1) as u32;
        ws.write_string(r, 0, *id).unwrap();
        ws.write_string(r, 1, *date).unwrap();
        if let Some(p) = pulse {
            ws.write_number(r, 2, *p as f64).unwrap();
        }
        if let Some(existing_rid) = rid {
            if let Ok(n) = existing_rid.parse::<i64>() {
                ws.write_number(r, 3, n as f64).unwrap();
            } else {
                ws.write_string(r, 3, *existing_rid).unwrap();
            }
        }
    }

    let guide = wb.add_worksheet();
    guide.set_name("Hướng dẫn").unwrap();
    guide.write_string(0, 0, "Keep me").unwrap();

    wb.save(path).unwrap();
}

fn write_validation_xlsx(path: &Path) {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    let headers = [
        "Mã định danh",
        "Ngày khám",
        "Giờ kết thúc",
        "Mã hình thức khám",
        "Mã đối tượng khám",
        "Lý do khám",
        "Bệnh sử",
        "Da niêm mạc",
        "Toàn thân khác",
        "Tim mạch",
        "Hô hấp",
        "Tiêu hoá",
        "Thận, tiết niệu",
        "Tâm thần - Thần kinh",
        "Cơ xương khớp",
        "Nội tiết",
        "Bệnh máu",
        "Ngoại khoa",
        "Sản phụ khoa",
        "Tai mũi họng",
        "Răng hàm mặt",
        "Mắt",
        "Da liễu",
        "Dinh dưỡng",
        "Vận động",
        "Đánh giá phát triển thể chất",
        "Cơ quan khác",
        "Chẩn đoán",
        "Bệnh kèm theo",
        "Bệnh theo dõi",
        "Tư vấn điều trị",
        "Mã kết quả khám",
        "Mã tình trạng ra viện",
        "Bác sĩ",
        "Mạch",
        "Nhiệt độ",
        "HA tối đa",
        "HA tối thiểu",
        "Nhịp thở",
        "Cân nặng",
        "Chiều cao",
        "BMI",
        "Vòng bụng",
        "Vòng ngực",
        "Mắt trái (kính)",
        "Mắt trái (không kính)",
        "Mắt phải (kính)",
        "Mắt phải (không kính)",
        "ExtraIgnoredColumn",
    ];
    for (c, h) in headers.iter().enumerate() {
        ws.write_string(0, c as u16, *h).unwrap();
    }

    // Row 2: valid, pulse=250 (triggers range warning)
    ws.write_string(1, 0, "2700020596A").unwrap();
    ws.write_string(1, 1, "17/06/2026").unwrap();
    ws.write_string(1, 2, "17/06/2026").unwrap();
    ws.write_number(1, 3, 100.0).unwrap();
    ws.write_number(1, 4, 93.0).unwrap();
    ws.write_string(1, 27, "0000 - Bình thường").unwrap();
    ws.write_number(1, 31, 3.0).unwrap();
    ws.write_number(1, 32, 1.0).unwrap();
    ws.write_string(1, 33, "Nguyễn Thị Hoa").unwrap();
    ws.write_number(1, 34, 250.0).unwrap();
    ws.write_number(1, 39, 55.0).unwrap();
    ws.write_number(1, 40, 165.0).unwrap();
    ws.write_string(1, 48, "ignored").unwrap();

    // Row 3: invalid (missing required Mã định danh)
    ws.write_string(2, 1, "18/06/2026").unwrap();
    ws.write_string(2, 2, "18/06/2026").unwrap();
    ws.write_number(2, 3, 100.0).unwrap();
    ws.write_number(2, 4, 93.0).unwrap();
    ws.write_string(2, 27, "0000 - Bình thường").unwrap();
    ws.write_number(2, 31, 3.0).unwrap();
    ws.write_number(2, 32, 1.0).unwrap();
    ws.write_string(2, 33, "Nguyễn Thị Hoa").unwrap();

    wb.save(path).unwrap();
}

#[test]
fn module_registry_lookup_and_builtin_medical_history() {
    let reg = ModuleRegistry::with_builtin_modules();
    assert!(!reg.is_empty());
    assert_eq!(reg.len(), 2);

    let default = reg.default_module();
    assert_eq!(default.id(), DEFAULT_MODULE_ID);
    assert_eq!(default.id(), "medical-history");
    assert_eq!(default.display_name(Language::Vi), "Lịch sử khám bệnh");
    assert_eq!(default.display_name(Language::En), "Medical History");

    let caps = default.capabilities();
    assert!(caps.supports_create);
    assert!(caps.supports_update);
    assert!(caps.supports_delete);
    assert!(caps.supports_autofill);
    assert!(!caps.supports_export);

    let by_get = reg.get("medical-history").expect("builtin module");
    assert_eq!(by_get.id(), "medical-history");

    let list = reg.list();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].id(), "medical-history");
    assert_eq!(list[1].id(), "health-checkup");

    let err = reg.resolve("unknown-mod").err().unwrap();
    assert_eq!(
        err,
        MappingResolveError::UnknownModule {
            module_id: "unknown-mod".to_string()
        }
    );
}

#[test]
fn mapping_profile_service_fallback_order_errors_and_defaults() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let ws_cfg = dir.path().join("workspace_config");
    fs::create_dir_all(&ws_cfg).unwrap();

    let reg = ModuleRegistry::with_builtin_modules();
    let module = reg.default_module();

    // 1. Neither module_config_dir nor workspace config has files -> ModuleDefault
    let svc_no_ws = MappingProfileService::new(settings.clone()).with_workspace_config_dir(None);
    let resolved_default = svc_no_ws
        .resolve_base_mapping(&*module, None)
        .expect("module default");
    assert_eq!(resolved_default.source, MappingSource::ModuleDefault);

    // 2. Workspace config/ fallback wins over ModuleDefault
    let svc = MappingProfileService::new(settings.clone())
        .with_workspace_config_dir(Some(ws_cfg.clone()));
    let mut ws_yaml = module.default_mapping_yaml().to_string();
    ws_yaml = ws_yaml.replace(
        "normal_desc_value: \"Bình thường\"",
        "normal_desc_value: \"WS_NORM\"",
    );
    let ws_mapping_path = ws_cfg.join("mapping.yaml");
    fs::write(&ws_mapping_path, &ws_yaml).unwrap();

    let resolved_ws = svc.resolve_base_mapping(&*module, None).unwrap();
    assert_eq!(
        resolved_ws.source,
        MappingSource::WorkspaceConfig(ws_mapping_path.clone())
    );
    assert_eq!(resolved_ws.config.defaults.normal_desc_value, "WS_NORM");

    // 3. Per-module module_config_dir(id) wins over workspace config/
    let mod_mapping_path = svc.active_mapping_path(module.id()).unwrap();
    fs::create_dir_all(mod_mapping_path.parent().unwrap()).unwrap();
    let mod_yaml = module.default_mapping_yaml().replace(
        "normal_desc_value: \"Bình thường\"",
        "normal_desc_value: \"MOD_NORM\"",
    );
    fs::write(&mod_mapping_path, &mod_yaml).unwrap();

    let resolved_mod = svc.resolve_base_mapping(&*module, None).unwrap();
    assert_eq!(
        resolved_mod.source,
        MappingSource::ModuleConfig(mod_mapping_path.clone())
    );
    assert_eq!(resolved_mod.config.defaults.normal_desc_value, "MOD_NORM");

    // 4. Explicit override path: missing -> MappingResolveError::NotFound
    let missing_path = dir.path().join("does_not_exist.yaml");
    let not_found_err = svc
        .resolve_base_mapping(&*module, Some(&missing_path))
        .unwrap_err();
    assert!(matches!(
        not_found_err,
        MappingResolveError::NotFound { .. }
    ));

    // 5. Broken module YAML returns MappingResolveError::Invalid (does NOT silently fall back)
    fs::write(
        &mod_mapping_path,
        "identifier:\n  column: MissingCol\ncolumns: {}\n",
    )
    .unwrap();
    let invalid_err = svc.resolve_base_mapping(&*module, None).unwrap_err();
    assert!(matches!(invalid_err, MappingResolveError::Invalid { .. }));

    // 6. Save & read record defaults in module_config_dir
    fs::remove_file(&mod_mapping_path).unwrap();
    let mut rec_info = Map::new();
    rec_info.insert("healthfacilitiesId".to_string(), json!("27084"));
    let saved_path = svc
        .save_record_defaults(&*module, &rec_info, "Bình thường")
        .unwrap();
    assert_eq!(saved_path, mod_mapping_path);
    assert_eq!(
        svc.extract_default_facility(&*module, None).as_deref(),
        Some("27084")
    );

    // 7. Update & Delete overlay resolution
    let upd_cfg = svc
        .load_for_mode(&*module, BatchMode::Update, None)
        .unwrap();
    assert!(
        upd_cfg
            .columns
            .values()
            .any(|c| c.target == "medicalRecordId")
    );
    let del_cfg = svc
        .load_for_mode(&*module, BatchMode::Delete, None)
        .unwrap();
    assert_eq!(del_cfg.columns.len(), 2);
}

#[test]
fn autofill_service_matches_sqlite_preserves_existing_and_never_mutates_input() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mapping_svc = MappingProfileService::new(settings).with_workspace_config_dir(None);
    let reg = ModuleRegistry::with_builtin_modules();
    let module = reg.default_module();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    // Row 2 key: 2700020596A|17/06/2026 -> 9001
    store
        .mark_done(
            "medical-history",
            "2700020596A|17/06/2026",
            Some("101"),
            Some("9001"),
            100.0,
        )
        .unwrap();
    // Row 3 key: 2700020597B|17/06/2026 -> 9002 (but row 3 already has 77777 in Excel -> must NOT overwrite)
    store
        .mark_done(
            "medical-history",
            "2700020597B|17/06/2026",
            Some("102"),
            Some("9002"),
            101.0,
        )
        .unwrap();
    // Different module same key must stay isolated
    store
        .mark_done(
            "other-module",
            "2700020598C|18/06/2026",
            Some("103"),
            Some("9999"),
            102.0,
        )
        .unwrap();
    // Pending entry must NOT match
    store
        .mark_pending("medical-history", "2700020599D|19/06/2026", 103.0)
        .unwrap();

    let input_path = dir.path().join("patients_update.xlsx");
    write_autofill_xlsx(
        &input_path,
        &[
            ("2700020596A", "17/06/2026", Some(78), None), // blank -> matched 9001
            ("2700020597B", "17/06/2026", Some(82), Some("77777")), // already filled -> preserved
            ("2700020598C", "18/06/2026", Some(70), None), // wrong module -> unmatched
            ("2700020599D", "19/06/2026", Some(72), None), // pending only -> unmatched
        ],
    );
    let original_bytes = fs::read(&input_path).unwrap();

    let autofill = AutofillService::new(store, mapping_svc);
    let summary = autofill
        .autofill_workbook(&*module, &input_path, None, None)
        .unwrap();

    let expected_out = default_autofilled_output_path(&input_path);
    assert_eq!(summary.total_rows, 4);
    assert_eq!(summary.matched, 1);
    assert_eq!(summary.already_filled, 1);
    assert_eq!(summary.unmatched, 2);
    assert_eq!(summary.output_path, expected_out);
    assert_eq!(
        expected_out.file_name().unwrap().to_str().unwrap(),
        "patients_update_autofilled.xlsx"
    );

    // Input workbook must be byte-for-byte untouched
    assert_eq!(fs::read(&input_path).unwrap(), original_bytes);

    // Verify enriched output workbook contents and preserved extra sheet
    let mut wb = open_workbook_auto(&summary.output_path).unwrap();
    assert_eq!(
        wb.sheet_names(),
        &["Dữ liệu".to_string(), "Hướng dẫn".to_string()]
    );
    let range = wb.worksheet_range("Dữ liệu").unwrap();
    let rows: Vec<Vec<Data>> = range.rows().map(|r| r.to_vec()).collect();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0][3], Data::String("Mã hồ sơ".into()));
    assert_eq!(rows[1][3], Data::Float(9001.0)); // filled!
    assert_eq!(rows[2][3], Data::Float(77777.0)); // preserved!
    assert_eq!(rows[3][3], Data::Empty); // unmatched
    assert_eq!(rows[4][3], Data::Empty); // pending not filled

    // Input overwrite guard
    let err = autofill
        .autofill_workbook(&*module, &input_path, Some(&input_path), None)
        .unwrap_err();
    assert!(matches!(err, HsskError::Config(_)));
}

#[test]
fn autofill_service_handles_three_row_update_template_and_round_trips_via_read_rows() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mapping_svc = MappingProfileService::new(settings).with_workspace_config_dir(None);
    let reg = ModuleRegistry::with_builtin_modules();
    let module = reg.default_module();
    let upd_mapping = mapping_svc
        .load_for_mode(&*module, BatchMode::Update, None)
        .unwrap();

    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    store
        .mark_done(
            "medical-history",
            "2700020596A|17/06/2026",
            Some("101"),
            Some("9001"),
            100.0,
        )
        .unwrap();
    store
        .mark_done(
            "medical-history",
            "2700020597B|17/06/2026",
            Some("102"),
            Some("9002"),
            101.0,
        )
        .unwrap();

    // Generate a real 3-row Update template via `make_template`
    let tpl_path = dir.path().join("update_tpl_blank.xlsx");
    make_template(
        module.schema(),
        &upd_mapping,
        TemplateMode::Update,
        &tpl_path,
        false,
        false,
    )
    .unwrap();

    // Copy Rows 1-3 (banners, headers, hints) + "Hướng dẫn" sheet and populate data on Rows 4-6
    let mut tpl_wb = open_workbook_auto(&tpl_path).unwrap();
    let tpl_range = tpl_wb.worksheet_range("Dữ liệu").unwrap();
    let tpl_rows: Vec<Vec<Data>> = tpl_range.rows().take(3).map(|r| r.to_vec()).collect();
    assert_eq!(tpl_rows.len(), 3);
    let headers: Vec<String> = tpl_rows[1].iter().map(|c| c.to_string()).collect();
    let id_col = headers.iter().position(|h| h == "Mã định danh").unwrap() as u16;
    let rid_col = headers.iter().position(|h| h == "Mã hồ sơ").unwrap() as u16;
    let date_col = headers.iter().position(|h| h == "Ngày khám").unwrap() as u16;
    let name_col = headers.iter().position(|h| h == "Họ và tên").unwrap() as u16;

    let input_path = dir.path().join("update_three_row_input.xlsx");
    let mut in_wb = rust_xlsxwriter::Workbook::new();
    let ws = in_wb.add_worksheet();
    ws.set_name("Dữ liệu").unwrap();
    for (r, row_cells) in tpl_rows.iter().enumerate() {
        for (c, cell) in row_cells.iter().enumerate() {
            let s = cell.to_string();
            if !s.is_empty() {
                ws.write_string(r as u32, c as u16, &s).unwrap();
            }
        }
    }
    // Row 4 (0-based 3): blank Mã hồ sơ -> matches DB "9001"
    ws.write_string(3, name_col, "Nguyễn Văn An").unwrap();
    ws.write_string(3, id_col, "2700020596A").unwrap();
    ws.write_string(3, date_col, "17/06/2026").unwrap();

    // Row 5 (0-based 4): already filled -> preserved "77777"
    ws.write_string(4, name_col, "Trần Thị Bình").unwrap();
    ws.write_string(4, id_col, "2700020597B").unwrap();
    ws.write_string(4, date_col, "17/06/2026").unwrap();
    ws.write_number(4, rid_col, 77777.0).unwrap();

    // Row 6 (0-based 5): blank Mã hồ sơ -> unmatched
    ws.write_string(5, name_col, "Lê Văn Cường").unwrap();
    ws.write_string(5, id_col, "2700020598C").unwrap();
    ws.write_string(5, date_col, "18/06/2026").unwrap();

    let guide_range = tpl_wb.worksheet_range("Hướng dẫn").unwrap();
    let guide_ws = in_wb.add_worksheet();
    guide_ws.set_name("Hướng dẫn").unwrap();
    for (r, row_cells) in guide_range.rows().enumerate() {
        for (c, cell) in row_cells.iter().enumerate() {
            let s = cell.to_string();
            if !s.is_empty() {
                guide_ws.write_string(r as u32, c as u16, &s).unwrap();
            }
        }
    }
    in_wb.save(&input_path).unwrap();

    let autofill = AutofillService::new(store, mapping_svc);
    let summary = autofill
        .autofill_workbook(&*module, &input_path, None, None)
        .unwrap();

    // Row 3 hint row must NOT be counted or overwritten as a patient row
    assert_eq!(summary.total_rows, 3);
    assert_eq!(summary.matched, 1);
    assert_eq!(summary.already_filled, 1);
    assert_eq!(summary.unmatched, 1);

    // Inspect raw cells of the autofilled workbook
    let mut out_wb = open_workbook_auto(&summary.output_path).unwrap();
    assert_eq!(
        out_wb.sheet_names(),
        &["Dữ liệu".to_string(), "Hướng dẫn".to_string()]
    );
    let out_range = out_wb.worksheet_range("Dữ liệu").unwrap();
    let out_rows: Vec<Vec<Data>> = out_range.rows().map(|r| r.to_vec()).collect();
    assert_eq!(out_rows.len(), 6);
    // Row 1 banners preserved
    let out_banners: Vec<String> = out_rows[0]
        .iter()
        .map(|c| c.to_string())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        out_banners,
        vec![
            "THÔNG TIN HÀNH CHÍNH",
            "KHÁM THỂ LỰC",
            "KHÁM LÂM SÀNG",
            "KẾT LUẬN"
        ]
    );
    // Row 2 headers preserved
    assert_eq!(
        out_rows[1][rid_col as usize],
        Data::String("Mã hồ sơ".into())
    );
    // Row 3 hints intact and NOT overwritten
    assert_eq!(out_rows[2][rid_col as usize], tpl_rows[2][rid_col as usize]);
    assert_eq!(out_rows[2][id_col as usize], tpl_rows[2][id_col as usize]);
    // Data rows
    assert_eq!(out_rows[3][rid_col as usize], Data::Float(9001.0));
    assert_eq!(out_rows[4][rid_col as usize], Data::Float(77777.0));
    assert_eq!(out_rows[5][rid_col as usize], Data::Empty);

    // Round-trip back through `reader::read_rows`
    let mut warnings = Vec::new();
    let read_back = read_rows(
        &summary.output_path,
        &upd_mapping,
        Some(|m: Msg| warnings.push(m)),
    )
    .unwrap();
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    assert_eq!(read_back.len(), 3);
    assert_eq!(read_back[0].row_index, 4);
    assert_eq!(read_back[0].cell_str("Mã định danh"), Some("2700020596A"));
    assert_eq!(read_back[0].cell_str("Mã hồ sơ"), Some("9001"));
    assert_eq!(read_back[1].row_index, 5);
    assert_eq!(read_back[1].cell_str("Mã hồ sơ"), Some("77777"));
    assert_eq!(read_back[2].row_index, 6);
    assert_eq!(read_back[2].cell_str("Mã hồ sơ"), None);
}

#[test]
fn history_service_and_export_preset_service_crud() {
    let dir = tempdir().unwrap();
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    let run1_dir = dir.path().join("run-1");
    let run2_dir = dir.path().join("run-2");
    fs::create_dir_all(&run1_dir).unwrap();
    fs::create_dir_all(&run2_dir).unwrap();
    fs::write(run1_dir.join("results.xlsx"), b"xlsx1").unwrap();
    fs::write(run2_dir.join("results.xlsx"), b"xlsx2").unwrap();
    fs::write(run2_dir.join("failed_rows.xlsx"), b"failed2").unwrap();

    store
        .record_run(&RunRecord {
            id: "run-1".into(),
            module_id: "medical-history".into(),
            kind: "create".into(),
            dry_run: true,
            started_at: "2026-11-28T09:00:00".into(),
            finished_at: Some("2026-11-28T09:00:05".into()),
            duration_ms: 5000,
            total_rows: 2,
            ok_count: 2,
            failed_count: 0,
            skipped_count: 0,
            aborted: false,
            abort_reason: String::new(),
            run_dir: run1_dir.display().to_string(),
            has_results_xlsx: true,
            has_failed_rows_xlsx: false,
        })
        .unwrap();
    store
        .record_run(&RunRecord {
            id: "run-2".into(),
            module_id: "medical-history".into(),
            kind: "update".into(),
            dry_run: false,
            started_at: "2026-11-28T10:00:00".into(),
            finished_at: Some("2026-11-28T10:00:10".into()),
            duration_ms: 10000,
            total_rows: 3,
            ok_count: 2,
            failed_count: 1,
            skipped_count: 0,
            aborted: false,
            abort_reason: String::new(),
            run_dir: run2_dir.display().to_string(),
            has_results_xlsx: true,
            has_failed_rows_xlsx: true,
        })
        .unwrap();

    let history = HistoryService::new(store.clone());
    let live_entries = history
        .list_runs_with_artifacts(&RunFilter {
            module_id: Some("medical-history".into()),
            dry_run: Some(false),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(live_entries.len(), 1);
    assert_eq!(live_entries[0].record.id, "run-2");
    assert_eq!(
        live_entries[0].artifacts.results_xlsx,
        Some(run2_dir.join("results.xlsx"))
    );
    assert_eq!(
        live_entries[0].artifacts.failed_rows_xlsx,
        Some(run2_dir.join("failed_rows.xlsx"))
    );
    assert_eq!(live_entries[0].artifacts.run_dir, PathBuf::from(&run2_dir));

    let dry_entries = history
        .list_runs_with_artifacts(&RunFilter {
            dry_run: Some(true),
            ..RunFilter::default()
        })
        .unwrap();
    assert_eq!(dry_entries.len(), 1);
    assert_eq!(dry_entries[0].artifacts.failed_rows_xlsx, None);

    // ExportPresetService CRUD
    let presets = ExportPresetService::new(store);
    let created = presets
        .save_fields(
            "p-1",
            "record-export",
            "Vitals Only",
            &["medicalIdentifierCode".into(), "pulse".into()],
        )
        .unwrap();
    assert_eq!(
        ExportPresetService::parse_fields(&created).unwrap(),
        vec!["medicalIdentifierCode", "pulse"]
    );
    assert_eq!(presets.list("record-export").unwrap().len(), 1);
    assert!(presets.get("record-export", "p-1").unwrap().is_some());

    // Invalid JSON rejected
    let mut bad = created.clone();
    bad.fields_json = "{not-an-array}".to_string();
    assert!(matches!(presets.save(&bad), Err(StorageError::Json(_))));

    presets.delete("p-1").unwrap();
    assert!(presets.list("record-export").unwrap().is_empty());
}

#[test]
fn validation_service_reports_counts_errors_and_warnings() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let mapping_svc = MappingProfileService::new(settings).with_workspace_config_dir(None);
    let reg = ModuleRegistry::with_builtin_modules();
    let module = reg.default_module();

    let xlsx = dir.path().join("validate.xlsx");
    write_validation_xlsx(&xlsx);

    let report = ValidationService::validate_with_profile(
        &mapping_svc,
        &*module,
        BatchMode::Create,
        &xlsx,
        None,
    )
    .unwrap();

    assert_eq!(report.module_id, "medical-history");
    assert_eq!(report.total_rows, 2);
    assert_eq!(report.valid_rows, 1);
    assert_eq!(report.invalid_rows, 1);
    assert!(!report.is_ok());
    assert_eq!(report.error_count, 1);
    assert_eq!(report.warning_count, 1);
    assert_eq!(report.rows_with_warnings, 1);
    assert_eq!(report.header_warnings.len(), 1);
    assert_eq!(
        report.header_warnings[0].code,
        MessageCode::LogUnmappedColumns
    );
}

#[tokio::test]
async fn session_service_two_step_login_restore_facility_check_and_logout() {
    let server = MockServer::start().await;
    let dir = tempdir().unwrap();
    let mut settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    settings.base_url = server.uri();

    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/signin_v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": "0976xxx456",
            "message": "OTP sent"
        })))
        .mount(&server)
        .await;

    let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1IiwiZXhwIjo0MTAyNDQ0ODAwfQ.sig123";
    Mock::given(method("POST"))
        .and(path("/api/v1/resource/authentication/check-otp"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "code": 200,
            "data": {
                "access_token": jwt,
                "token_type": "Bearer",
                "expires_in": 3600
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/resource/sys-users/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": {
                "fullname": "Trạm Y tế Test",
                "username": "yt_27084_admin"
            }
        })))
        .mount(&server)
        .await;

    let secret_store = Arc::new(InMemorySecretStore::new());
    let session_svc = SessionService::with_secret_store(settings.clone(), secret_store);

    // Initially empty & not facility-ready for Create
    assert!(!session_svc.restore_session().has_valid_token(60));
    assert_eq!(
        session_svc.check_live_facility_readiness(BatchMode::Create, None),
        FacilityReadiness::Missing
    );
    assert_eq!(
        session_svc.check_live_facility_readiness(BatchMode::Update, None),
        FacilityReadiness::NotRequired
    );

    let creds = Credentials::new("yt_27084_admin", "pass123");
    let challenge = session_svc.initiate_signin(&creds).await.unwrap();
    assert_eq!(challenge.masked_phone, "0976xxx456");

    let otp = OtpCode::new("012345");
    let auth_session = session_svc
        .verify_otp_and_commit(&creds, &otp)
        .await
        .unwrap();
    assert_eq!(auth_session.token.token, jwt);
    match auth_session.profile {
        ProfileOutcome::Loaded(p) => {
            assert_eq!(p.healthfacilities_id.as_deref(), Some("27084"));
        }
        other => panic!("expected loaded profile, got {other:?}"),
    }

    let restored = session_svc.restore_session();
    assert!(restored.has_valid_token(60));
    assert_eq!(
        session_svc.check_live_facility_readiness(BatchMode::Create, None),
        FacilityReadiness::Ready {
            facility_id: "27084".to_string(),
            source: FacilitySource::Profile,
        }
    );

    session_svc.logout().unwrap();
    let after_logout = session_svc.restore_session();
    assert!(!after_logout.has_valid_token(60));
    assert!(after_logout.profile.is_none());
}

struct CreateOnlyStubModule;

impl ClinicalModule for CreateOnlyStubModule {
    fn id(&self) -> &'static str {
        "create-only-stub"
    }

    fn nav_group(&self) -> NavGroup {
        NavGroup::ClinicalWorkflow
    }

    fn display_name(&self, _lang: Language) -> &'static str {
        "Create Only Stub"
    }

    fn description(&self, _lang: Language) -> &'static str {
        "Create-only test stub"
    }

    fn capabilities(&self) -> ModuleCapabilities {
        ModuleCapabilities {
            supports_create: true,
            supports_update: false,
            supports_delete: false,
            supports_export: false,
            supports_autofill: false,
        }
    }

    fn schema(&self) -> &dyn RecordSchema {
        MedicalHistoryModule.schema()
    }

    fn default_mapping_yaml(&self) -> &'static str {
        MedicalHistoryModule.default_mapping_yaml()
    }

    fn default_update_overlay_yaml(&self) -> &'static str {
        MedicalHistoryModule.default_update_overlay_yaml()
    }

    fn make_batch_op(
        &self,
        mode: BatchMode,
        mapping: MappingConfig,
    ) -> Result<Box<dyn BatchOperation>, HsskError> {
        MedicalHistoryModule.make_batch_op(mode, mapping)
    }
}

#[tokio::test]
async fn batch_service_rejects_unsupported_update_and_delete_for_create_only_module() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());

    let mut registry = ModuleRegistry::new();
    registry.register(Arc::new(CreateOnlyStubModule));

    let service = BatchService::with_store(settings.clone(), registry, store).with_mapping_service(
        MappingProfileService::new(settings.clone()).with_workspace_config_dir(None),
    );

    // Create template succeeds
    let create_tpl = dir.path().join("create_stub.xlsx");
    service
        .generate_template(
            "create-only-stub",
            TemplateMode::Create,
            &create_tpl,
            None,
            false,
            false,
        )
        .unwrap();
    assert!(create_tpl.is_file());

    // Update & Delete templates fail with HsskError::Config
    for mode in [TemplateMode::Update, TemplateMode::Delete] {
        let out = dir.path().join(format!("unsupported_{mode:?}.xlsx"));
        let err = service
            .generate_template("create-only-stub", mode, &out, None, false, false)
            .unwrap_err();
        assert!(
            matches!(err, HsskError::Config(ref msg) if msg.contains("create-only-stub")),
            "expected HsskError::Config for {mode:?}, got {err:?}"
        );
    }

    // Update & Delete batch runs fail with HsskError::Config
    let mut client =
        ApiClient::new("test-token", settings, CancellationToken::new(), None).unwrap();
    for batch_mode in [BatchMode::Update, BatchMode::Delete] {
        let req = BatchRunRequest {
            module_id: "create-only-stub".to_string(),
            batch_mode,
            input_path: create_tpl.clone(),
            explicit_mapping: None,
            execution_mode: ExecutionMode::DryRun,
            limit: None,
            delay_override: None,
            retry_pending: false,
            reset_ledger: false,
            token: None,
            token_exp_unix: None,
            profile: None,
            cancel: CancellationToken::new(),
        };
        let err = service
            .run_batch_with_transport(req, &mut client, Callbacks::default())
            .await
            .unwrap_err();
        assert!(
            matches!(err, HsskError::Config(ref msg) if msg.contains("create-only-stub")),
            "expected HsskError::Config for {batch_mode:?}, got {err:?}"
        );
    }
}

#[tokio::test]
async fn builtin_health_checkup_module_is_registered_create_only_and_rejects_update_delete() {
    let dir = tempdir().unwrap();
    let settings = Settings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
    let store = Arc::new(SqliteStore::open_in_memory().unwrap());
    let reg = ModuleRegistry::with_builtin_modules();

    let hc = reg
        .get("health-checkup")
        .expect("health-checkup registered in builtin modules");
    assert_eq!(hc.id(), "health-checkup");
    assert_eq!(hc.nav_group(), NavGroup::ClinicalWorkflow);
    assert_eq!(hc.display_name(Language::Vi), "Kết quả khám sức khỏe");
    assert_eq!(hc.display_name(Language::En), "Health Checkup Results");

    let caps = hc.capabilities();
    assert!(caps.supports_create);
    assert!(!caps.supports_update);
    assert!(!caps.supports_delete);
    assert!(!caps.supports_export);
    assert!(!caps.supports_autofill);

    let service = BatchService::with_store(settings.clone(), reg, store).with_mapping_service(
        MappingProfileService::new(settings.clone()).with_workspace_config_dir(None),
    );

    let create_tpl = dir.path().join("health_checkup_create.xlsx");
    service
        .generate_template(
            "health-checkup",
            TemplateMode::Create,
            &create_tpl,
            None,
            true,
            false,
        )
        .unwrap();
    assert!(create_tpl.is_file());

    let report = ValidationService::validate_with_profile(
        service.mapping_service(),
        &*hc,
        BatchMode::Create,
        &create_tpl,
        None,
    )
    .unwrap();
    assert!(
        report.is_ok(),
        "expected example template to validate cleanly: {:?}",
        report.error_rows().collect::<Vec<_>>()
    );
    assert_eq!(report.total_rows, 2);
    assert_eq!(report.warning_count, 0);

    for mode in [TemplateMode::Update, TemplateMode::Delete] {
        let out = dir.path().join(format!("hc_unsupported_{mode:?}.xlsx"));
        let err = service
            .generate_template("health-checkup", mode, &out, None, false, false)
            .unwrap_err();
        assert!(
            matches!(err, HsskError::Config(ref msg) if msg.contains("health-checkup")),
            "expected HsskError::Config for {mode:?}, got {err:?}"
        );
    }

    let mut client =
        ApiClient::new("test-token", settings, CancellationToken::new(), None).unwrap();
    for batch_mode in [BatchMode::Update, BatchMode::Delete] {
        let req = BatchRunRequest {
            module_id: "health-checkup".to_string(),
            batch_mode,
            input_path: create_tpl.clone(),
            explicit_mapping: None,
            execution_mode: ExecutionMode::DryRun,
            limit: None,
            delay_override: None,
            retry_pending: false,
            reset_ledger: false,
            token: None,
            token_exp_unix: None,
            profile: None,
            cancel: CancellationToken::new(),
        };
        let err = service
            .run_batch_with_transport(req, &mut client, Callbacks::default())
            .await
            .unwrap_err();
        assert!(
            matches!(err, HsskError::Config(ref msg) if msg.contains("health-checkup")),
            "expected HsskError::Config for {batch_mode:?}, got {err:?}"
        );
    }
}
