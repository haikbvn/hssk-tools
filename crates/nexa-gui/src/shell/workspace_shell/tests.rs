use nexa_platform::ui_settings::ThemePreference;

use crate::shared::components::nav_target_element_id;
use crate::tools::NavTarget;

use super::navigation::should_activate_after_tab_close;
use super::status_bar::next_theme;

#[test]
fn nav_target_element_ids_cover_tool_manager_and_tool_targets() {
    assert_eq!(
        nav_target_element_id(&NavTarget::tool("hssk", Some("health-checkup".into()))).as_ref(),
        "ws-tab-tool-hssk-health-checkup"
    );
    assert_eq!(
        nav_target_element_id(&NavTarget::tool("pdf-merge", None)).as_ref(),
        "ws-tab-tool-pdf-merge"
    );
    assert_eq!(
        nav_target_element_id(&NavTarget::ToolManager).as_ref(),
        "ws-tab-tool-manager"
    );
    assert_eq!(
        nav_target_element_id(&NavTarget::History).as_ref(),
        "ws-tab-history"
    );
    assert_eq!(
        nav_target_element_id(&NavTarget::Settings).as_ref(),
        "ws-tab-settings"
    );
    assert_eq!(
        nav_target_element_id(&NavTarget::Guide).as_ref(),
        "ws-tab-guide"
    );
}

#[test]
fn next_theme_cycles_system_light_dark() {
    assert_eq!(next_theme(ThemePreference::System), ThemePreference::Light);
    assert_eq!(next_theme(ThemePreference::Light), ThemePreference::Dark);
    assert_eq!(next_theme(ThemePreference::Dark), ThemePreference::System);
}

#[test]
fn should_activate_after_tab_close_skips_redundant_reactivation_for_background_tab() {
    let active = NavTarget::tool("hssk", Some("health-checkup".into()));
    let other = NavTarget::History;

    assert!(!should_activate_after_tab_close(false, &active, &active));
    assert!(should_activate_after_tab_close(true, &active, &other));
    assert!(should_activate_after_tab_close(true, &active, &active));
    assert!(should_activate_after_tab_close(false, &active, &other));
}
