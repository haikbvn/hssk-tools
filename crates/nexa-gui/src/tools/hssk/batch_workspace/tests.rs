use super::*;
use nexa_tool_hssk::ProfileData;

#[test]
fn elide_middle_preserves_short_strings_and_truncates_long_paths() {
    assert_eq!(elide_middle("short.xlsx", 20), "short.xlsx");
    let long = "/Users/clinic/Documents/2026/Q4/kham_suc_khoe_dinh_ky_benh_nhan.xlsx";
    let elided = elide_middle(long, 30);
    assert!(elided.chars().count() <= 30);
    assert!(elided.contains('…'));
    assert!(elided.ends_with(".xlsx"));
}

#[test]
fn first_excel_path_accepts_xlsx_xlsm_and_rejects_others() {
    let non_excel = vec![
        PathBuf::from("/tmp/report.pdf"),
        PathBuf::from("/tmp/a.csv"),
    ];
    assert_eq!(first_excel_path(&non_excel), None);

    let mixed = vec![
        PathBuf::from("/tmp/notes.txt"),
        PathBuf::from("/tmp/patients.XLSM"),
    ];
    assert_eq!(
        first_excel_path(&mixed),
        Some(PathBuf::from("/tmp/patients.XLSM"))
    );
}

#[test]
fn start_readiness_enforces_create_mode_facility_guard() {
    assert_eq!(
        evaluate_start_readiness(false, true, true, BatchMode::Create, false, true),
        StartBlockReason::NeedFacility
    );
    assert_eq!(
        evaluate_start_readiness(false, true, true, BatchMode::Update, false, true),
        StartBlockReason::Ready
    );
    assert_eq!(
        evaluate_start_readiness(false, true, true, BatchMode::Delete, false, true),
        StartBlockReason::Ready
    );
    assert_eq!(
        evaluate_start_readiness(true, true, true, BatchMode::Create, true, true),
        StartBlockReason::Busy
    );
    assert_eq!(
        evaluate_start_readiness(false, false, false, BatchMode::Create, true, true),
        StartBlockReason::NeedBoth
    );
    assert_eq!(
        evaluate_start_readiness(false, false, true, BatchMode::Create, true, true),
        StartBlockReason::NeedLogin
    );
    assert_eq!(
        evaluate_start_readiness(false, true, false, BatchMode::Create, true, true),
        StartBlockReason::NeedFile
    );
    assert_eq!(
        evaluate_start_readiness(false, true, true, BatchMode::Create, true, false),
        StartBlockReason::InvalidLimit
    );
    assert_eq!(
        evaluate_start_readiness(false, true, true, BatchMode::Create, false, false),
        StartBlockReason::NeedFacility
    );
    assert_eq!(
        evaluate_start_readiness(false, true, true, BatchMode::Create, true, true),
        StartBlockReason::Ready
    );
}

#[test]
fn parse_limit_input_rejects_malformed_and_overflow() {
    assert_eq!(parse_limit_input(""), Ok(0));
    assert_eq!(parse_limit_input("   "), Ok(0));
    assert_eq!(parse_limit_input("0"), Ok(0));
    assert_eq!(parse_limit_input("25"), Ok(25));
    assert_eq!(parse_limit_input(" 25 "), Ok(25));
    assert_eq!(parse_limit_input("1000000"), Ok(1_000_000));

    assert_eq!(parse_limit_input("10a"), Err(()));
    assert_eq!(parse_limit_input("1,000"), Err(()));
    assert_eq!(parse_limit_input("-1"), Err(()));
    assert_eq!(parse_limit_input("+5"), Err(()));
    assert_eq!(parse_limit_input("1000001"), Err(()));
    assert_eq!(parse_limit_input("99999999999999"), Err(()));
}

#[test]
fn persist_run_controls_never_mutates_global_batch_defaults() {
    let mut ui = UiSettings::default();
    ui.batch_defaults.delay = 2.5;
    ui.batch_defaults.limit = 17;
    ui.batch_defaults.dry_run = true;

    apply_hssk_run_controls(&mut ui, RunMode::Delete, "custom-module", 0.42, false);

    assert_eq!(ui.batch_defaults.delay, 2.5);
    assert_eq!(ui.batch_defaults.limit, 17);
    assert!(ui.batch_defaults.dry_run);

    let hssk_ui: HsskUiSettings = ui.get_tool_settings(HSSK_TOOL_ID);
    assert_eq!(hssk_ui.mode, RunMode::Delete);
    assert_eq!(hssk_ui.last_module_id, "custom-module");
    assert!((hssk_ui.splitter_ratio - 0.42).abs() < f32::EPSILON);
    assert!(!hssk_ui.results_split_view);
}

#[test]
fn facility_readiness_requires_account_profile_for_live_mode_even_with_mapping_default() {
    let profile_with_id = ProfileData {
        username: "yt_27084_u".into(),
        healthfacilities_id: Some("27084".into()),
        ..Default::default()
    };
    let profile_blank_id = ProfileData {
        username: "yt_u".into(),
        healthfacilities_id: Some("  ".into()),
        ..Default::default()
    };

    // Dry-run allows mapping_default fallback when account profile is missing/blank.
    assert!(has_facility_id_for_run(true, None, Some("27084")));
    assert!(has_facility_id_for_run(
        true,
        Some(&profile_blank_id),
        Some("27084")
    ));
    assert!(!has_facility_id_for_run(true, None, None));

    // Live mode MUST require account profile facility ID so Column DC guard cannot be bypassed.
    assert!(!has_facility_id_for_run(false, None, Some("27084")));
    assert!(!has_facility_id_for_run(
        false,
        Some(&profile_blank_id),
        Some("27084")
    ));
    assert_eq!(
        evaluate_start_readiness(
            false,
            true,
            true,
            BatchMode::Create,
            has_facility_id_for_run(false, None, Some("27084")),
            true,
        ),
        StartBlockReason::NeedFacility
    );

    assert!(has_facility_id_for_run(
        false,
        Some(&profile_with_id),
        Some("27084")
    ));
    assert!(has_facility_id_for_run(false, Some(&profile_with_id), None));
}

#[test]
fn format_advanced_options_label_summarizes_active_overrides() {
    assert_eq!(
        format_advanced_options_label(Language::Vi, 0, 1.0),
        tr(Language::Vi, TextKey::BtnAdvancedOptions)
    );
    assert_eq!(
        format_advanced_options_label(Language::En, 0, 1.0),
        tr(Language::En, TextKey::BtnAdvancedOptions)
    );
    assert_eq!(
        format_advanced_options_label(Language::Vi, 5, 1.0),
        "Tuỳ chọn nâng cao · Giới hạn 5"
    );
    assert_eq!(
        format_advanced_options_label(Language::En, 5, 2.5),
        "Advanced options · Limit 5 · 2.5s"
    );
    assert_eq!(
        format_advanced_options_label(Language::Vi, 0, 2.0),
        "Tuỳ chọn nâng cao · 2.0s"
    );
}

#[test]
fn format_start_cta_label_appends_effective_row_count_when_validated() {
    assert_eq!(
        format_start_cta_label(Language::Vi, true, BatchMode::Create, None, 0),
        tr(Language::Vi, TextKey::BtnStartDryRun)
    );
    let summary = ValidationSummary {
        total_rows: 120,
        valid_rows: 120,
        invalid_rows: 0,
        warning_count: 0,
        rows_with_warnings: 0,
        blank_record_id_rows: 0,
    };
    assert_eq!(
        format_start_cta_label(Language::Vi, true, BatchMode::Create, Some(summary), 0),
        "Bắt đầu chạy thử (120 dòng)"
    );
    assert_eq!(
        format_start_cta_label(Language::En, true, BatchMode::Create, Some(summary), 1),
        "Start dry-run (1 row)"
    );
    assert_eq!(
        format_start_cta_label(Language::En, false, BatchMode::Update, Some(summary), 5),
        "Update live records (5 rows)"
    );
}

#[test]
fn confirm_message_with_validation_ran_surfaces_invalid_row_warning() {
    let with_errors = ValidationSummary {
        total_rows: 10,
        valid_rows: 7,
        invalid_rows: 3,
        warning_count: 0,
        rows_with_warnings: 0,
        blank_record_id_rows: 0,
    };
    let validation_ran = Some(with_errors).is_some();
    let msg = crate::tools::hssk::confirm_production::build_confirm_message(
        Language::En,
        BatchMode::Create,
        validation_ran,
        with_errors.invalid_rows,
    );
    assert!(msg.contains("3 invalid row(s)"));
    assert!(!msg.contains("not been validated"));
}

#[test]
fn format_autofill_matched_value_shows_breakdown_only_when_online_matched() {
    let offline_only = AutofillSummary {
        total_rows: 10,
        matched: 6,
        matched_offline: 6,
        matched_online: 0,
        already_filled: 2,
        unmatched: 2,
        output_path: PathBuf::from("/tmp/out_autofilled.xlsx"),
    };
    assert_eq!(
        format_autofill_matched_value(Language::Vi, &offline_only),
        "6"
    );
    assert_eq!(
        format_autofill_matched_value(Language::En, &offline_only),
        "6"
    );

    let mixed = AutofillSummary {
        total_rows: 10,
        matched: 8,
        matched_offline: 6,
        matched_online: 2,
        already_filled: 1,
        unmatched: 1,
        output_path: PathBuf::from("/tmp/out_autofilled.xlsx"),
    };
    assert_eq!(
        format_autofill_matched_value(Language::Vi, &mixed),
        "8 (6 ngoại tuyến · 2 trực tuyến)"
    );
    assert_eq!(
        format_autofill_matched_value(Language::En, &mixed),
        "8 (6 offline · 2 online)"
    );
}

#[test]
fn format_validation_status_formats_clean_and_issues_with_timestamp() {
    assert_eq!(
        format_validation_status(Language::Vi, 42, true, "10:15:30"),
        "Không có lỗi · 10:15:30"
    );
    assert_eq!(
        format_validation_status(Language::En, 42, true, "10:15:30"),
        "No issues found · 10:15:30"
    );
    assert_eq!(
        format_validation_status(Language::Vi, 42, false, "10:15:30"),
        "Kiểm tra xong (42 hàng) · 10:15:30"
    );
    assert_eq!(
        format_validation_status(Language::En, 42, false, "10:15:30"),
        "Validation finished (42 rows) · 10:15:30"
    );
}

#[test]
fn format_template_saved_notice_includes_localized_catalog_status() {
    let base = |catalog_status| TemplateGenerationResult {
        path: PathBuf::from("/tmp/tpl.xlsx"),
        catalog_status,
    };
    assert_eq!(
        format_template_saved_notice(Language::Vi, &base(CatalogSyncStatus::NotApplicable)),
        "Đã tạo mẫu Excel: /tmp/tpl.xlsx"
    );
    assert_eq!(
        format_template_saved_notice(
            Language::En,
            &base(CatalogSyncStatus::SyncedLive {
                fetched_at: "2026-12-03T06:00:00Z".into()
            })
        ),
        "Template saved to: /tmp/tpl.xlsx · Catalogs synced live from HSSK"
    );
    assert_eq!(
        format_template_saved_notice(
            Language::Vi,
            &base(CatalogSyncStatus::CachedFresh {
                fetched_at: "2026-12-03T06:00:00Z".into()
            })
        ),
        "Đã tạo mẫu Excel: /tmp/tpl.xlsx · Dùng danh mục đệm (< 24h)"
    );
    assert_eq!(
        format_template_saved_notice(
            Language::En,
            &base(CatalogSyncStatus::OfflineSeedFallback { reason: None })
        ),
        "Template saved to: /tmp/tpl.xlsx · Using built-in 2025 seed catalogs"
    );
}

#[test]
fn visible_workspace_tabs_hides_unsupported_modes_and_appends_config_guide() {
    let caps_no_update = ModuleCapabilities {
        supports_create: true,
        supports_update: false,
        supports_delete: true,
        supports_export: false,
        supports_autofill: true,
    };
    assert_eq!(
        visible_workspace_tabs(&caps_no_update),
        vec![
            WorkspaceTab::Mode(BatchMode::Create),
            WorkspaceTab::Mode(BatchMode::Delete),
            WorkspaceTab::Config,
            WorkspaceTab::Guide,
        ]
    );

    let caps_all_modes = ModuleCapabilities {
        supports_create: true,
        supports_update: true,
        supports_delete: true,
        supports_export: true,
        supports_autofill: true,
    };
    assert_eq!(
        visible_workspace_tabs(&caps_all_modes),
        vec![
            WorkspaceTab::Mode(BatchMode::Create),
            WorkspaceTab::Mode(BatchMode::Update),
            WorkspaceTab::Mode(BatchMode::Delete),
            WorkspaceTab::Config,
            WorkspaceTab::Guide,
        ]
    );
}

#[test]
fn hssk_inline_guide_combines_tool_and_module_sections() {
    use nexa_tool_hssk::HealthCheckupModule;

    let tool = HsskTool::new();
    let module = HealthCheckupModule;
    for lang in [Language::Vi, Language::En] {
        let tool_sections = tool.user_guide(lang);
        let module_sections = module.user_guide(lang);
        let combined = hssk_inline_guide_sections(&module, lang);
        assert!(!tool_sections.is_empty());
        assert!(!module_sections.is_empty());
        assert_eq!(combined.len(), tool_sections.len() + module_sections.len());
        assert_eq!(combined[0], tool_sections[0]);
        assert_eq!(combined[tool_sections.len()], module_sections[0]);
    }
}

#[test]
fn facility_banner_actions_offers_config_only_in_dry_run_and_signin_in_live() {
    let dry_actions = facility_banner_actions(true);
    assert!(dry_actions.contains(&FacilityBannerActionKind::RetryProfile));
    assert!(dry_actions.contains(&FacilityBannerActionKind::OpenConfig));
    assert!(!dry_actions.contains(&FacilityBannerActionKind::SignIn));

    let live_actions = facility_banner_actions(false);
    assert!(live_actions.contains(&FacilityBannerActionKind::RetryProfile));
    assert!(live_actions.contains(&FacilityBannerActionKind::SignIn));
    assert!(!live_actions.contains(&FacilityBannerActionKind::OpenConfig));
}

#[test]
fn resolve_mode_switch_transition_uses_clamped_actual_mode() {
    // Unsupported Update clamped back to Create: active tab stays Create and no mode change.
    assert_eq!(
        resolve_mode_switch_transition(BatchMode::Create, BatchMode::Create, false, false),
        (WorkspaceTab::Mode(BatchMode::Create), false, false)
    );
    assert_eq!(
        resolve_mode_switch_transition(BatchMode::Create, BatchMode::Create, true, false),
        (WorkspaceTab::Mode(BatchMode::Create), false, true)
    );
    assert_eq!(
        resolve_mode_switch_transition(BatchMode::Create, BatchMode::Create, false, true),
        (WorkspaceTab::Mode(BatchMode::Create), false, true)
    );

    // Supported Create -> Delete transition updates tab, marks mode_changed, and validates.
    assert_eq!(
        resolve_mode_switch_transition(BatchMode::Create, BatchMode::Delete, false, false),
        (WorkspaceTab::Mode(BatchMode::Delete), true, true)
    );
}
