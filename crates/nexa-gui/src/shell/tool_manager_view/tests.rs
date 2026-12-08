use std::path::PathBuf;

use nexa_app::ManagedToolSnapshot;
use nexa_sdk::{
    AuthRequirement, ToolAuthStatus, ToolCapabilities, ToolCategory, ToolDescriptor, ToolIcon,
    WorkflowDescriptor,
};

use super::*;

#[allow(clippy::too_many_arguments)]
fn mock_snapshot(
    id: &'static str,
    cli_command: &'static str,
    display_name: &str,
    description: &str,
    category: ToolCategory,
    enabled: bool,
    pinned: bool,
    workflows: Vec<(&str, &str)>,
) -> ManagedToolSnapshot {
    ManagedToolSnapshot {
        descriptor: ToolDescriptor {
            id,
            cli_command,
            category,
            icon: ToolIcon::FileText,
            auth: AuthRequirement::None,
            capabilities: ToolCapabilities {
                runs_offline: true,
                uses_network: false,
                supports_batch_jobs: false,
                records_run_history: false,
                has_cli: true,
                has_gui: true,
            },
        },
        display_name: display_name.to_string(),
        description: description.to_string(),
        enabled,
        pinned,
        sort_order: None,
        registration_index: 0,
        auth_status: ToolAuthStatus::NotRequired,
        workflows: workflows
            .into_iter()
            .map(|(wid, wname)| WorkflowDescriptor {
                id: wid.to_string(),
                display_name: wname.to_string(),
                description: String::new(),
                icon: ToolIcon::FileText,
            })
            .collect(),
        cached_catalog_count: 0,
        kv_entry_count: 0,
        config_dir: PathBuf::new(),
        output_dir: PathBuf::new(),
    }
}

#[test]
fn filter_managed_tools_filters_by_tab_category_and_query() {
    let snaps = vec![
        mock_snapshot(
            "portal-alpha",
            "alpha",
            "Portal Alpha Sync",
            "Batch portal upload tool",
            ToolCategory::PortalIntegrations,
            true,
            true,
            vec![("intake-wf", "Intake Workflow")],
        ),
        mock_snapshot(
            "pdf-merge",
            "pdf",
            "PDF Merger",
            "Combine local PDF files offline",
            ToolCategory::LocalUtilities,
            true,
            false,
            vec![("combine", "Combine Documents")],
        ),
        mock_snapshot(
            "csv-audit",
            "audit",
            "CSV Auditor",
            "Validate spreadsheet exports",
            ToolCategory::DataAndReports,
            false,
            true,
            vec![],
        ),
    ];

    assert_eq!(
        filter_managed_tools(&snaps, ToolFilterTab::All, None, "").len(),
        3
    );

    let enabled: Vec<&str> = filter_managed_tools(&snaps, ToolFilterTab::Enabled, None, "")
        .into_iter()
        .map(ManagedToolSnapshot::id)
        .collect();
    assert_eq!(enabled, vec!["portal-alpha", "pdf-merge"]);

    let disabled: Vec<&str> = filter_managed_tools(&snaps, ToolFilterTab::Disabled, None, "")
        .into_iter()
        .map(ManagedToolSnapshot::id)
        .collect();
    assert_eq!(disabled, vec!["csv-audit"]);

    let pinned: Vec<&str> = filter_managed_tools(&snaps, ToolFilterTab::Pinned, None, "")
        .into_iter()
        .map(ManagedToolSnapshot::id)
        .collect();
    assert_eq!(pinned, vec!["portal-alpha", "csv-audit"]);

    // Category filter
    let local: Vec<&str> = filter_managed_tools(
        &snaps,
        ToolFilterTab::All,
        Some(ToolCategory::LocalUtilities),
        "",
    )
    .into_iter()
    .map(ManagedToolSnapshot::id)
    .collect();
    assert_eq!(local, vec!["pdf-merge"]);

    // Search by ID, CLI command, display name, description, workflow ID, workflow name
    assert_eq!(
        filter_managed_tools(&snaps, ToolFilterTab::All, None, "PORTAL-ALPHA")
            .into_iter()
            .map(ManagedToolSnapshot::id)
            .collect::<Vec<_>>(),
        vec!["portal-alpha"]
    );
    assert_eq!(
        filter_managed_tools(&snaps, ToolFilterTab::All, None, "audit")
            .into_iter()
            .map(ManagedToolSnapshot::id)
            .collect::<Vec<_>>(),
        vec!["csv-audit"]
    );
    assert_eq!(
        filter_managed_tools(&snaps, ToolFilterTab::All, None, "combine documents")
            .into_iter()
            .map(ManagedToolSnapshot::id)
            .collect::<Vec<_>>(),
        vec!["pdf-merge"]
    );
    assert_eq!(
        filter_managed_tools(&snaps, ToolFilterTab::All, None, "intake-wf")
            .into_iter()
            .map(ManagedToolSnapshot::id)
            .collect::<Vec<_>>(),
        vec!["portal-alpha"]
    );
    assert_eq!(
        filter_managed_tools(&snaps, ToolFilterTab::All, None, "offline")
            .into_iter()
            .map(ManagedToolSnapshot::id)
            .collect::<Vec<_>>(),
        vec!["pdf-merge"]
    );
}

#[test]
fn elide_path_middle_preserves_short_paths_and_trailing_segment() {
    assert_eq!(elide_path_middle("/tmp/hssk", 44), "/tmp/hssk");
    assert_eq!(elide_path_middle("/tmp/hssk", 4), "/tmp/hssk");

    let posix = "/Users/example/Library/Application Support/com.haikbvn.nexa/output/hssk";
    let posix_elided = elide_path_middle(posix, 44);
    assert!(posix_elided.chars().count() <= 44);
    assert!(posix_elided.contains('…'));
    assert!(posix_elided.starts_with("/Users/example/"));
    assert!(posix_elided.ends_with("/output/hssk"));

    let windows = r"C:\Users\Administrator\AppData\Roaming\com.haikbvn.nexa\data\output\hssk";
    let windows_elided = elide_path_middle(windows, 44);
    assert!(windows_elided.chars().count() <= 44);
    assert!(windows_elided.contains('…'));
    assert!(windows_elided.starts_with(r"C:\Users\"));
    assert!(windows_elided.ends_with(r"\output\hssk"));

    let vietnamese =
        "/Users/hải-nguyễn/Library/Application Support/com.haikbvn.nexa/thư-mục-xuất/hssk";
    let vi_elided = elide_path_middle(vietnamese, 44);
    assert!(vi_elided.chars().count() <= 44);
    assert!(vi_elided.contains('…'));
    assert!(vi_elided.starts_with("/Users/hải-nguyễn/"));
    assert!(vi_elided.ends_with("/thư-mục-xuất/hssk"));
}

#[test]
fn compute_move_caps_matches_sidebar_grouping_and_disabled_rules() {
    let mut pin_portal = mock_snapshot(
        "pin-portal",
        "pin-portal",
        "Pinned Portal",
        "",
        ToolCategory::PortalIntegrations,
        true,
        true,
        vec![],
    );
    pin_portal.sort_order = Some(1);
    pin_portal.registration_index = 0;

    let mut pin_local = mock_snapshot(
        "pin-local",
        "pin-local",
        "Pinned Local",
        "",
        ToolCategory::LocalUtilities,
        true,
        true,
        vec![],
    );
    pin_local.sort_order = Some(0);
    pin_local.registration_index = 1;

    let mut pin_disabled = mock_snapshot(
        "pin-disabled",
        "pin-disabled",
        "Pinned Disabled",
        "",
        ToolCategory::DataAndReports,
        false,
        true,
        vec![],
    );
    pin_disabled.sort_order = Some(2);
    pin_disabled.registration_index = 2;

    let mut portal_a = mock_snapshot(
        "portal-a",
        "portal-a",
        "Portal A",
        "",
        ToolCategory::PortalIntegrations,
        true,
        false,
        vec![],
    );
    portal_a.registration_index = 3;

    let mut portal_disabled = mock_snapshot(
        "portal-disabled",
        "portal-disabled",
        "Portal Disabled",
        "",
        ToolCategory::PortalIntegrations,
        false,
        false,
        vec![],
    );
    portal_disabled.registration_index = 4;

    let mut portal_b = mock_snapshot(
        "portal-b",
        "portal-b",
        "Portal B",
        "",
        ToolCategory::PortalIntegrations,
        true,
        false,
        vec![],
    );
    portal_b.registration_index = 5;

    let mut portal_c = mock_snapshot(
        "portal-c",
        "portal-c",
        "Portal C",
        "",
        ToolCategory::PortalIntegrations,
        true,
        false,
        vec![],
    );
    portal_c.sort_order = Some(0);
    portal_c.registration_index = 6;

    let mut solo_local = mock_snapshot(
        "solo-local",
        "solo-local",
        "Solo Local",
        "",
        ToolCategory::LocalUtilities,
        true,
        false,
        vec![],
    );
    solo_local.registration_index = 7;

    let caps = compute_move_caps(&[
        pin_portal,
        pin_local,
        pin_disabled,
        portal_a,
        portal_disabled,
        portal_b,
        portal_c,
        solo_local,
    ]);

    // Pinned group ignores category and orders by (sort_order, reg_idx): pin-local (0), pin-portal (1).
    assert_eq!(caps.get("pin-local"), Some(&(false, true)));
    assert_eq!(caps.get("pin-portal"), Some(&(true, false)));
    assert_eq!(caps.get("pin-disabled"), Some(&(false, false)));

    // Unpinned PortalIntegrations enabled peers: portal-c (Some(0)), portal-a (None, 3), portal-b (None, 5).
    assert_eq!(caps.get("portal-c"), Some(&(false, true)));
    assert_eq!(caps.get("portal-a"), Some(&(true, true)));
    assert_eq!(caps.get("portal-b"), Some(&(true, false)));
    assert_eq!(caps.get("portal-disabled"), Some(&(false, false)));

    // Solo enabled tool in LocalUtilities cannot move either way.
    assert_eq!(caps.get("solo-local"), Some(&(false, false)));
}

#[test]
fn resolve_list_key_next_id_falls_back_to_first_visible_when_selection_missing() {
    let ids = ["alpha", "beta", "gamma"];

    // Missing or filtered-out selection treats index 0 as visually selected.
    for missing in [None, Some("filtered-out")] {
        assert_eq!(
            resolve_list_key_next_id(&ids, missing, "down").as_deref(),
            Some("beta")
        );
        assert_eq!(
            resolve_list_key_next_id(&ids, missing, "up").as_deref(),
            Some("alpha")
        );
        assert_eq!(
            resolve_list_key_next_id(&ids, missing, "home").as_deref(),
            Some("alpha")
        );
        assert_eq!(
            resolve_list_key_next_id(&ids, missing, "end").as_deref(),
            Some("gamma")
        );
        assert_eq!(
            resolve_list_key_next_id(&ids, missing, "enter").as_deref(),
            Some("alpha")
        );
    }

    // Known selection moves relative to its index and clamps at ends.
    assert_eq!(
        resolve_list_key_next_id(&ids, Some("beta"), "up").as_deref(),
        Some("alpha")
    );
    assert_eq!(
        resolve_list_key_next_id(&ids, Some("beta"), "down").as_deref(),
        Some("gamma")
    );
    assert_eq!(
        resolve_list_key_next_id(&ids, Some("gamma"), "down").as_deref(),
        Some("gamma")
    );
    assert_eq!(
        resolve_list_key_next_id(&ids, Some("beta"), "enter").as_deref(),
        Some("beta")
    );

    // Unknown key and empty list return None.
    assert_eq!(resolve_list_key_next_id(&ids, Some("beta"), "space"), None);
    assert_eq!(resolve_list_key_next_id(&[], None, "down"), None);
}
