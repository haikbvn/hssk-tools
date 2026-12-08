use gpui_kit::component::table::ColumnSort;
use nexa_platform::events::{Language, MessageCode, Msg, RowStatus};
use nexa_tool_hssk::RowOutcome;
use serde_json::json;
use tempfile::tempdir;

use super::*;
use crate::shared::theme::SemanticTone;

fn make_outcome(row: usize, id: &str, status: RowStatus, detail: &str) -> RowOutcome {
    let mut o = RowOutcome::new(row, Some(id.to_string()), status);
    o.patient_id = Some(json!(1000 + row));
    o.record_id = Some(json!(2000 + row));
    o.msgs = vec![Msg::new(MessageCode::Passthrough).with_detail(detail)];
    o
}

#[test]
fn batch_flush_buffers_until_flushed_and_sorts_rows_numerically() {
    let mut model = ResultTableModel::new(Language::Vi);
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        10,
        "ID-10",
        RowStatus::Created,
        "ok 10",
    )));
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        2,
        "ID-2",
        RowStatus::PendingVerify,
        "pending 2",
    )));
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        100,
        "ID-100",
        RowStatus::Failed,
        "err 100",
    )));

    assert_eq!(model.pending_count(), 3);
    assert_eq!(model.total_rows(), 0);
    assert_eq!(model.visible_count(), 0);

    let flushed = model.flush_pending();
    assert_eq!(flushed, 3);
    assert_eq!(model.pending_count(), 0);
    assert_eq!(model.visible_count(), 3);

    model.set_sort(0, ColumnSort::Ascending);
    let asc: Vec<usize> = (0..3)
        .map(|i| model.visible_row(i).unwrap().row_index)
        .collect();
    assert_eq!(asc, vec![2, 10, 100]);

    model.set_sort(0, ColumnSort::Descending);
    let desc: Vec<usize> = (0..3)
        .map(|i| model.visible_row(i).unwrap().row_index)
        .collect();
    assert_eq!(desc, vec![100, 10, 2]);
}

#[test]
fn filters_problems_only_status_dropdown_and_text_search() {
    let mut model = ResultTableModel::new(Language::En);
    for outcome in [
        make_outcome(1, "027001", RowStatus::Created, "all good"),
        make_outcome(2, "027002", RowStatus::SkippedAlready, "already done"),
        make_outcome(3, "027003", RowStatus::PendingVerify, "interrupted send"),
        make_outcome(4, "027004", RowStatus::NoPatient, "missing patient"),
        make_outcome(5, "027005", RowStatus::Failed, "server rejected"),
    ] {
        model.enqueue(ResultRow::from_outcome(&outcome));
    }
    model.flush_pending();
    assert_eq!(model.visible_count(), 5);

    model.set_problems_only(true);
    let prob_rows: Vec<usize> = (0..model.visible_count())
        .map(|i| model.visible_row(i).unwrap().row_index)
        .collect();
    assert_eq!(prob_rows, vec![3, 4, 5]);

    model.set_status_filter(StatusFilterKey::Run(RowStatus::PendingVerify));
    assert_eq!(model.visible_count(), 1);
    assert_eq!(model.visible_row(0).unwrap().row_index, 3);
    assert_eq!(model.visible_row(0).unwrap().tone, SemanticTone::Warning);

    model.set_status_filter(StatusFilterKey::All);
    model.set_filter_text("REJECTED");
    assert_eq!(model.visible_count(), 1);
    assert_eq!(model.visible_row(0).unwrap().row_index, 5);
}

#[test]
fn validation_mode_hides_patient_and_record_columns_and_exports_utf8_bom_csv() {
    let mut model = ResultTableModel::new(Language::Vi);
    model.reset(true);
    assert_eq!(model.visible_column_ids(), &[0, 1, 2, 5]);

    model.enqueue(ResultRow::from_validation(&ValidationProblem {
        row_index: 4,
        identifier: "027148003240".to_string(),
        errors: vec![Msg::new(MessageCode::CoerceMissingRequired).with("col", "'Ngày khám'")],
        warnings: vec![],
    }));
    model.enqueue(ResultRow::from_validation(&ValidationProblem {
        row_index: 5,
        identifier: "027148003241".to_string(),
        errors: vec![],
        warnings: vec![
            Msg::new(MessageCode::CoerceRange)
                .with("target", "pulse")
                .with("value", 250)
                .with("lo", 30)
                .with("hi", 220),
        ],
    }));
    model.flush_pending();
    assert_eq!(model.visible_count(), 2);

    model.set_status_filter(StatusFilterKey::ValWarning);
    assert_eq!(model.visible_count(), 1);
    assert_eq!(model.visible_row(0).unwrap().row_index, 5);

    let dir = tempdir().unwrap();
    let csv_path = dir.path().join("val.csv");
    model.write_visible_csv(&csv_path).unwrap();
    let bytes = std::fs::read(&csv_path).unwrap();
    assert!(
        bytes.starts_with(b"\xEF\xBB\xBF"),
        "CSV must start with UTF-8 BOM"
    );
    let text = std::str::from_utf8(&bytes[3..]).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], "Hàng,Mã định danh,Trạng thái,Ghi chú");
    assert!(lines[1].contains("027148003241"));
    assert!(lines[1].contains("Cảnh báo"));
}

#[test]
fn log_buffer_enforces_5000_line_cap_and_reports_line_count() {
    let mut buf = LogBuffer::default();
    assert_eq!(buf.line_count(), 0);
    buf.push("first\nsecond");
    assert_eq!(buf.line_count(), 2);
    buf.clear();
    assert_eq!(buf.line_count(), 0);

    for i in 0..5050 {
        buf.push(&format!("line-{i}"));
    }
    assert_eq!(buf.len(), LOG_MAX_LINES);
    assert_eq!(buf.line_count(), LOG_MAX_LINES);
    let text = buf.joined();
    assert!(!text.contains("line-0\n"));
    assert!(text.contains("line-50\n"));
    assert!(text.ends_with("line-5049"));
}

#[test]
fn log_buffer_joined_shared_caches_and_invalidates() {
    let mut buf = LogBuffer::default();
    assert_eq!(buf.joined_shared().as_ref(), "");
    buf.push("alpha");
    assert_eq!(buf.joined_shared().as_ref(), "alpha");
    assert_eq!(buf.joined_shared().as_ref(), "alpha");
    buf.push("beta");
    assert_eq!(buf.joined_shared().as_ref(), "alpha\nbeta");
    buf.clear();
    assert_eq!(buf.joined_shared().as_ref(), "");
}

#[test]
fn selected_row_detail_returns_full_fields_and_respects_bounds() {
    let mut model = ResultTableModel::new(Language::Vi);
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        4,
        "027085001927",
        RowStatus::Failed,
        "Chi tiết lỗi dài đầy đủ không bị cắt ngắn",
    )));
    model.flush_pending();

    assert_eq!(model.selected_row_detail(None), None);
    assert_eq!(model.selected_row_detail(Some(9)), None);

    let detail = model.selected_row_detail(Some(0)).expect("row 0 detail");
    assert_eq!(detail.row_index, 4);
    assert_eq!(detail.identifier, "027085001927");
    assert_eq!(detail.status_key, StatusFilterKey::Run(RowStatus::Failed));
    assert_eq!(detail.patient_id, "1004");
    assert_eq!(detail.record_id, "2004");
    assert_eq!(detail.tone, SemanticTone::Danger);
    assert!(detail.message.contains("Chi tiết lỗi dài đầy đủ"));
    assert!(detail.row_tsv.contains("027085001927"));

    let mut val_model = ResultTableModel::new(Language::En);
    val_model.reset(true);
    val_model.enqueue(ResultRow::from_validation(&ValidationProblem {
        row_index: 7,
        identifier: "027085001928".to_string(),
        errors: vec![Msg::new(MessageCode::CoerceMissingRequired).with("col", "DOB")],
        warnings: vec![],
    }));
    val_model.flush_pending();
    let val_detail = val_model.selected_row_detail(Some(0)).expect("val detail");
    assert_eq!(val_detail.status_key, StatusFilterKey::ValInvalid);
}

#[test]
fn status_guidance_hint_covers_problem_statuses_and_omits_successes() {
    for lang in [Language::Vi, Language::En] {
        for key in [
            StatusFilterKey::ValInvalid,
            StatusFilterKey::Run(RowStatus::Invalid),
            StatusFilterKey::ValWarning,
            StatusFilterKey::Run(RowStatus::NoPatient),
            StatusFilterKey::Run(RowStatus::MultiMatch),
            StatusFilterKey::Run(RowStatus::PendingVerify),
            StatusFilterKey::Run(RowStatus::AuthExpired),
            StatusFilterKey::Run(RowStatus::RateLimited),
            StatusFilterKey::Run(RowStatus::Failed),
        ] {
            let hint = status_guidance_hint(key, lang);
            assert!(
                hint.is_some_and(|s| !s.trim().is_empty()),
                "expected non-empty hint for {key:?} ({lang:?})"
            );
        }

        for ok_key in [
            StatusFilterKey::All,
            StatusFilterKey::Run(RowStatus::Created),
            StatusFilterKey::Run(RowStatus::Updated),
            StatusFilterKey::Run(RowStatus::Deleted),
            StatusFilterKey::Run(RowStatus::DryRunOk),
            StatusFilterKey::Run(RowStatus::SkippedAlready),
        ] {
            assert_eq!(
                status_guidance_hint(ok_key, lang),
                None,
                "expected no hint for {ok_key:?} ({lang:?})"
            );
        }
    }
}

#[test]
fn results_tab_split_view_and_inspector_chrome_transitions() {
    assert_eq!(ResultsTab::default(), ResultsTab::Table);

    let mut st = ResultsChromeState::new(false);
    assert_eq!(st.results_tab, ResultsTab::Table);
    assert!(!st.split_view);
    assert!(st.inspector_open);
    assert_eq!(st.selected_row_id, None);
    assert!(!st.unread_log_warning);
    assert!(!st.is_inspector_visible(false, false));
    assert!(!st.can_toggle_inspector(0, false));
    assert!(!st.is_split_view_active(false));

    st.on_log_warning();
    assert!(st.unread_log_warning);

    st.select_tab(ResultsTab::Logs);
    assert_eq!(st.results_tab, ResultsTab::Logs);
    assert!(!st.unread_log_warning);
    assert!(!st.can_toggle_inspector(3, false));

    st.toggle_split_view();
    assert!(st.split_view);
    assert_eq!(st.results_tab, ResultsTab::Table);
    assert!(st.is_split_view_active(false));
    assert!(!st.is_split_view_active(true));
    assert!(!st.can_toggle_inspector(3, true));
    st.on_log_warning();
    assert!(!st.unread_log_warning);

    st.on_select_row(12);
    assert_eq!(st.selected_row_id, Some(12));
    assert!(st.inspector_open);
    assert!(st.is_inspector_visible(true, false));
    assert!(!st.is_inspector_visible(true, true));

    st.close_inspector();
    assert!(!st.inspector_open);
    assert!(st.inspector_user_hidden);
    assert!(!st.is_inspector_visible(true, false));

    st.on_select_row(15);
    assert_eq!(st.selected_row_id, Some(15));
    assert!(!st.inspector_open);

    st.on_double_click_row(7);
    assert_eq!(st.selected_row_id, Some(7));
    assert!(st.inspector_open);
    assert!(!st.inspector_user_hidden);
    assert!(st.is_inspector_visible(true, false));

    st.on_clear_selection();
    assert_eq!(st.selected_row_id, None);
    assert!(!st.is_inspector_visible(false, false));
    assert!(st.can_toggle_inspector(3, false));

    // With rows visible and no selection, one click selects row 4 and shows inspector.
    st.toggle_inspector(false, Some(4));
    assert!(st.inspector_open);
    assert!(!st.inspector_user_hidden);
    assert_eq!(st.selected_row_id, Some(4));
    assert!(st.is_inspector_visible(true, false));

    // Clicking again while visible hides the inspector.
    st.toggle_inspector(true, Some(4));
    assert!(!st.inspector_open);
    assert!(st.inspector_user_hidden);
    assert!(!st.is_inspector_visible(true, false));
}

#[test]
fn selection_persists_by_row_index_across_sort_and_filter_and_clears_when_hidden() {
    let mut model = ResultTableModel::new(Language::En);
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        10,
        "BN-10",
        RowStatus::Created,
        "ok 10",
    )));
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        2,
        "BN-2",
        RowStatus::Failed,
        "error 2",
    )));
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        30,
        "BN-30",
        RowStatus::Failed,
        "error 30",
    )));
    model.flush_pending();

    let mut chrome = ResultsChromeState::new(false);
    let row_id = model.row_index_at_visible(1).unwrap();
    assert_eq!(row_id, 2);
    chrome.on_select_row(row_id);

    model.set_sort(0, ColumnSort::Descending);
    assert_eq!(model.visible_index_for_row(2), Some(2));
    assert_eq!(chrome.reconcile_selection(&model), Some(2));
    assert_eq!(chrome.selected_row_id, Some(2));

    model.set_problems_only(true);
    assert_eq!(model.visible_index_for_row(2), Some(1));
    assert_eq!(chrome.reconcile_selection(&model), Some(1));
    assert_eq!(chrome.selected_row_id, Some(2));

    model.set_filter_text("BN-30");
    assert_eq!(model.visible_index_for_row(2), None);
    assert_eq!(chrome.reconcile_selection(&model), None);
    assert_eq!(chrome.selected_row_id, None);
}

fn make_validation_problem(
    row: usize,
    id: &str,
    is_error: bool,
    detail: &str,
) -> ValidationProblem {
    let msg = Msg::new(MessageCode::Passthrough).with_detail(detail);
    ValidationProblem {
        row_index: row,
        identifier: id.to_string(),
        errors: if is_error { vec![msg.clone()] } else { vec![] },
        warnings: if is_error { vec![] } else { vec![msg] },
    }
}

#[test]
fn replace_validation_rows_preserves_view_state_and_reconciles_selection() {
    let mut model = ResultTableModel::new(Language::En);
    assert!(model.replace_validation_rows(
        vec![
            ResultRow::from_validation(&make_validation_problem(2, "BN-02", false, "warn 2")),
            ResultRow::from_validation(&make_validation_problem(5, "BN-05", true, "err 5")),
            ResultRow::from_validation(&make_validation_problem(10, "BN-10", false, "warn 10")),
        ],
        false,
    ));
    assert!(model.for_validation());

    model.set_filter_text("BN-");
    model.set_status_filter(StatusFilterKey::ValWarning);
    model.set_problems_only(true);
    model.set_sort(1, ColumnSort::Descending);
    assert_eq!(model.visible_count(), 2);
    assert_eq!(model.row_index_at_visible(0), Some(10));
    assert_eq!(model.row_index_at_visible(1), Some(2));

    let mut chrome = ResultsChromeState::new(false);
    chrome.on_select_row(2);

    let columns_changed = model.replace_validation_rows(
        vec![
            ResultRow::from_validation(&make_validation_problem(
                2,
                "BN-02",
                false,
                "warn 2 fixed?",
            )),
            ResultRow::from_validation(&make_validation_problem(10, "BN-10", false, "warn 10")),
            ResultRow::from_validation(&make_validation_problem(20, "BN-20", false, "warn 20")),
            ResultRow::from_validation(&make_validation_problem(
                25,
                "OTHER",
                false,
                "filtered out",
            )),
            ResultRow::from_validation(&make_validation_problem(30, "BN-30", true, "err 30")),
        ],
        true,
    );
    assert!(!columns_changed);
    assert_eq!(model.filter_text(), "BN-");
    assert_eq!(model.status_filter(), StatusFilterKey::ValWarning);
    assert!(model.problems_only());
    assert_eq!(model.sort_logical_col, 1);
    assert_eq!(model.sort_order, ColumnSort::Descending);
    let visible_rows: Vec<usize> = (0..model.visible_count())
        .filter_map(|ix| model.row_index_at_visible(ix))
        .collect();
    assert_eq!(visible_rows, vec![20, 10, 2]);
    assert_eq!(chrome.reconcile_selection(&model), Some(2));
    assert_eq!(chrome.selected_row_id, Some(2));

    let columns_changed = model.replace_validation_rows(
        vec![
            ResultRow::from_validation(&make_validation_problem(10, "BN-10", false, "warn 10")),
            ResultRow::from_validation(&make_validation_problem(20, "BN-20", false, "warn 20")),
        ],
        true,
    );
    assert!(!columns_changed);
    assert_eq!(model.filter_text(), "BN-");
    assert_eq!(model.status_filter(), StatusFilterKey::ValWarning);
    assert!(model.problems_only());
    assert_eq!(chrome.reconcile_selection(&model), None);
    assert_eq!(chrome.selected_row_id, None);
}

#[test]
fn replace_validation_rows_clamps_invalid_filter_and_hidden_sort_when_preserving() {
    let mut model = ResultTableModel::new(Language::Vi);
    model.for_validation = true;
    model.filter_text = "BN".to_string();
    model.status_filter = StatusFilterKey::Run(RowStatus::Failed);
    model.problems_only = true;
    model.sort_logical_col = 3;
    model.sort_order = ColumnSort::Descending;

    let columns_changed = model.replace_validation_rows(
        vec![
            ResultRow::from_validation(&make_validation_problem(8, "BN-08", true, "err 8")),
            ResultRow::from_validation(&make_validation_problem(3, "BN-03", false, "warn 3")),
        ],
        true,
    );
    assert!(!columns_changed);
    assert_eq!(model.filter_text(), "BN");
    assert!(model.problems_only());
    assert_eq!(model.status_filter(), StatusFilterKey::All);
    assert_eq!(model.sort_logical_col, 0);
    assert_eq!(model.sort_order, ColumnSort::Ascending);
    assert_eq!(model.row_index_at_visible(0), Some(3));
    assert_eq!(model.row_index_at_visible(1), Some(8));
}

#[test]
fn replace_validation_rows_resets_view_state_on_false_or_run_to_validation_transition() {
    let mut model = ResultTableModel::new(Language::En);
    assert!(model.replace_validation_rows(
        vec![
            ResultRow::from_validation(&make_validation_problem(4, "BN-04", true, "err 4")),
            ResultRow::from_validation(&make_validation_problem(2, "BN-02", false, "warn 2")),
        ],
        false,
    ));
    model.set_filter_text("BN-04");
    model.set_status_filter(StatusFilterKey::ValInvalid);
    model.set_problems_only(true);
    model.set_sort(1, ColumnSort::Descending);

    let columns_changed = model.replace_validation_rows(
        vec![
            ResultRow::from_validation(&make_validation_problem(4, "BN-04", true, "err 4")),
            ResultRow::from_validation(&make_validation_problem(2, "BN-02", false, "warn 2")),
        ],
        false,
    );
    assert!(!columns_changed);
    assert_eq!(model.filter_text(), "");
    assert_eq!(model.status_filter(), StatusFilterKey::All);
    assert!(!model.problems_only());
    assert!(model.is_default_sort());
    assert_eq!(model.row_index_at_visible(0), Some(2));
    assert_eq!(model.row_index_at_visible(1), Some(4));

    model.reset(false);
    assert!(!model.for_validation());
    assert_eq!(model.visible_column_ids(), &[0, 1, 2, 3, 4, 5]);
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        9,
        "BN-09",
        RowStatus::Failed,
        "failed 9",
    )));
    model.flush_pending();
    model.set_filter_text("BN-09");
    model.set_status_filter(StatusFilterKey::Run(RowStatus::Failed));
    model.set_problems_only(true);
    model.set_sort(3, ColumnSort::Descending);

    let columns_changed = model.replace_validation_rows(
        vec![
            ResultRow::from_validation(&make_validation_problem(5, "BN-05", true, "err 5")),
            ResultRow::from_validation(&make_validation_problem(1, "BN-01", false, "warn 1")),
        ],
        true,
    );
    assert!(columns_changed);
    assert!(model.for_validation());
    assert_eq!(model.visible_column_ids(), &[0, 1, 2, 5]);
    assert_eq!(model.filter_text(), "");
    assert_eq!(model.status_filter(), StatusFilterKey::All);
    assert!(!model.problems_only());
    assert!(model.is_default_sort());
    assert_eq!(model.row_index_at_visible(0), Some(1));
    assert_eq!(model.row_index_at_visible(1), Some(5));
}

fn reference_visible_row_indices(
    rows: &[ResultRow],
    visible_cols: &[usize],
    lang: Language,
    filter: (&str, StatusFilterKey, bool),
    sort: (usize, ColumnSort),
) -> Vec<usize> {
    let (filter_text, status_filter, problems_only) = filter;
    let (sort_logical_col, sort_order) = sort;
    let needle = filter_text.trim().to_lowercase();
    let mut indices: Vec<usize> = (0..rows.len())
        .filter(|&i| {
            let row = &rows[i];
            if problems_only && !row.is_problem {
                return false;
            }
            if status_filter != StatusFilterKey::All && row.status_key != status_filter {
                return false;
            }
            if needle.is_empty() {
                return true;
            }
            visible_cols.iter().any(|&logical| {
                row.logical_cell(logical, lang)
                    .to_lowercase()
                    .contains(&needle)
            })
        })
        .collect();

    let desc = sort_order == ColumnSort::Descending;
    indices.sort_by(|&a, &b| {
        let ra = &rows[a];
        let rb = &rows[b];
        let ord = if sort_logical_col == 0 {
            ra.row_index.cmp(&rb.row_index)
        } else {
            let ca = ra.logical_cell(sort_logical_col, lang).to_lowercase();
            let cb = rb.logical_cell(sort_logical_col, lang).to_lowercase();
            ca.cmp(&cb).then_with(|| ra.row_index.cmp(&rb.row_index))
        };
        if desc { ord.reverse() } else { ord }
    });

    indices.into_iter().map(|i| rows[i].row_index).collect()
}

#[test]
fn sort_visible_and_rebuild_visible_match_reference_across_vi_and_en() {
    let sample_rows = || -> Vec<ResultRow> {
        let mut o1 = make_outcome(12, "Alpha", RowStatus::Failed, "Lỗi Đỗ Văn A");
        o1.patient_id = Some(json!("PT-200"));
        o1.record_id = Some(json!("REC-10"));

        let mut o2 = make_outcome(3, "alpha", RowStatus::Failed, "lỗi đỗ văn a");
        o2.patient_id = Some(json!("pt-200"));
        o2.record_id = Some(json!("REC-02"));

        let mut o3 = make_outcome(25, "Bình", RowStatus::Created, "Hoàn thành");
        o3.patient_id = Some(json!("PT-050"));
        o3.record_id = Some(json!("REC-02"));

        let mut o4 = make_outcome(7, "bình", RowStatus::PendingVerify, "Chờ xác minh");
        o4.patient_id = Some(json!("PT-300"));
        o4.record_id = None;

        let mut o5 = make_outcome(19, "Đỗ-01", RowStatus::NoPatient, "Missing Patient");
        o5.patient_id = None;
        o5.record_id = None;

        let mut o6 = make_outcome(1, "Zebra", RowStatus::SkippedAlready, "duplicate");
        o6.patient_id = Some(json!("PT-100"));
        o6.record_id = Some(json!("REC-99"));

        [o1, o2, o3, o4, o5, o6]
            .iter()
            .map(ResultRow::from_outcome)
            .collect()
    };

    for lang in [Language::Vi, Language::En] {
        let rows = sample_rows();
        let mut model = ResultTableModel::new(lang);
        for row in rows.clone() {
            model.enqueue(row);
        }
        model.flush_pending();

        // Multi-column sort across every visible column in Ascending, Descending, and Default.
        let col_ids = model.visible_column_ids();
        for (visible_col_ix, &logical_col) in col_ids.iter().enumerate() {
            for order in [
                ColumnSort::Ascending,
                ColumnSort::Descending,
                ColumnSort::Default,
            ] {
                model.set_sort(visible_col_ix, order);
                let (expected_logical, expected_order) = if order == ColumnSort::Default {
                    (0, ColumnSort::Ascending)
                } else {
                    (logical_col, order)
                };
                let actual: Vec<usize> = (0..model.visible_count())
                    .filter_map(|i| model.row_index_at_visible(i))
                    .collect();
                let expected = reference_visible_row_indices(
                    &rows,
                    col_ids,
                    lang,
                    ("", StatusFilterKey::All, false),
                    (expected_logical, expected_order),
                );
                assert_eq!(
                    actual, expected,
                    "sort mismatch for lang={lang:?} col={logical_col} order={order:?}"
                );
            }
        }

        // Explicit tie-breaking checks on identifier column (col 1):
        // "alpha" (row 3) and "Alpha" (row 12) tie on lowercase key;
        // "bình" (row 7) and "Bình" (row 25) tie on lowercase key.
        model.set_sort(1, ColumnSort::Ascending);
        let asc_rows: Vec<usize> = (0..model.visible_count())
            .filter_map(|i| model.row_index_at_visible(i))
            .collect();
        assert_eq!(asc_rows, vec![3, 12, 7, 25, 1, 19]);

        model.set_sort(1, ColumnSort::Descending);
        let desc_rows: Vec<usize> = (0..model.visible_count())
            .filter_map(|i| model.row_index_at_visible(i))
            .collect();
        assert_eq!(desc_rows, vec![19, 1, 25, 7, 12, 3]);

        // Case-insensitive + whitespace-trimmed filtering across both languages,
        // combined with problems_only, status_filter, and non-default sorting.
        let localized_failed = rows[0].status_label(lang).to_uppercase();
        let filter_cases = [
            "",
            "   ",
            "  ALPHA ",
            "  đỗ văn a  ",
            "pt-200",
            localized_failed.as_str(),
        ];
        for problems_only in [false, true] {
            for status_filter in [
                StatusFilterKey::All,
                StatusFilterKey::Run(RowStatus::Failed),
                StatusFilterKey::Run(RowStatus::PendingVerify),
            ] {
                model.set_problems_only(problems_only);
                model.set_status_filter(status_filter);
                for query in filter_cases {
                    model.set_filter_text(query);
                    for order in [ColumnSort::Ascending, ColumnSort::Descending] {
                        model.set_sort(2, order);
                        let actual: Vec<usize> = (0..model.visible_count())
                            .filter_map(|i| model.row_index_at_visible(i))
                            .collect();
                        let expected = reference_visible_row_indices(
                            &rows,
                            col_ids,
                            lang,
                            (query, status_filter, problems_only),
                            (2, order),
                        );
                        assert_eq!(
                            actual, expected,
                            "filter/sort mismatch for lang={lang:?} problems_only={problems_only} status={status_filter:?} query={query:?} order={order:?}"
                        );
                    }
                }
            }
        }
    }

    // Switching language triggers rebuild_visible + re-sort on localized status labels.
    let mut model = ResultTableModel::new(Language::Vi);
    for row in sample_rows() {
        model.enqueue(row);
    }
    model.flush_pending();
    let en_failed_label = model.visible_row(0).unwrap().status_label(Language::En);
    model.set_filter_text(format!("  {}  ", en_failed_label.to_uppercase()));
    assert_eq!(model.visible_count(), 0);
    model.set_language(Language::En);
    let en_rows: Vec<usize> = (0..model.visible_count())
        .filter_map(|i| model.row_index_at_visible(i))
        .collect();
    assert_eq!(en_rows, vec![3, 12]);

    // Incremental flush_pending on default sort honors active case-insensitive filter_text.
    let mut stream = ResultTableModel::new(Language::Vi);
    stream.set_filter_text("  ĐỖ-01  ");
    for row in sample_rows() {
        stream.enqueue(row);
    }
    assert_eq!(stream.flush_pending(), 6);
    assert_eq!(stream.visible_count(), 1);
    assert_eq!(stream.row_index_at_visible(0), Some(19));
}

#[test]
fn reset_clears_filter_text_and_problems_only_for_subsequent_rows() {
    let mut model = ResultTableModel::new(Language::Vi);
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        1,
        "Alpha",
        RowStatus::Created,
        "OK",
    )));
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        2,
        "Beta",
        RowStatus::Failed,
        "Err",
    )));
    model.flush_pending();
    model.set_filter_text("NONEXISTENT_QUERY");
    model.set_problems_only(true);
    assert_eq!(model.visible_count(), 0);

    model.reset(false);
    assert!(model.filter_text().is_empty());
    assert!(!model.problems_only());

    model.enqueue(ResultRow::from_outcome(&make_outcome(
        1,
        "Alpha",
        RowStatus::Created,
        "OK",
    )));
    model.enqueue(ResultRow::from_outcome(&make_outcome(
        2,
        "Beta",
        RowStatus::Failed,
        "Err",
    )));
    model.flush_pending();
    assert_eq!(model.visible_count(), 2);
}
