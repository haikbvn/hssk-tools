use gpui_kit::{App, KeyBinding};

/// Keybinding context attached to the main Nexa workspace shell.
pub const WORKSPACE_KEY_CONTEXT: &str = "NexaWorkspace";

gpui_kit::actions!(
    nexa,
    [
        OpenFile,
        OpenPreferences,
        ValidateAction,
        StartAction,
        StopAction,
        CopySelection,
        ToggleSidebar,
        OpenToolManager,
        CloseTab,
        NavigateBack,
        NavigateForward,
        NextTab,
        PrevTab,
        OpenReportsRoot,
        PurgeOldReports,
        OpenUserGuide,
        ExportSupportBundle,
        OpenTerms,
        OpenPrivacy,
        OpenSecurity,
        OpenSponsor,
        OpenAbout,
        CheckForUpdates,
        QuitApp,
        ZoomIn,
        ZoomOut,
        ZoomReset,
    ]
);

/// Build platform-specific keybindings without using `secondary-*` (prevents macOS launch panic).
pub fn app_key_bindings(is_mac: bool) -> Vec<KeyBinding> {
    let (open, prefs, validate, start, stop, copy, toggle_sidebar, close_tab, quit) = if is_mac {
        (
            "cmd-o", "cmd-,", "cmd-l", "cmd-r", "cmd-.", "cmd-c", "cmd-b", "cmd-w", "cmd-q",
        )
    } else {
        (
            "ctrl-o", "ctrl-,", "ctrl-l", "ctrl-r", "ctrl-.", "ctrl-c", "ctrl-b", "ctrl-w",
            "ctrl-q",
        )
    };
    let (zoom_eq, zoom_plus, zoom_minus, zoom_zero, tool_mgr) = if is_mac {
        ("cmd-=", "cmd-+", "cmd--", "cmd-0", "cmd-shift-x")
    } else {
        ("ctrl-=", "ctrl-+", "ctrl--", "ctrl-0", "ctrl-shift-x")
    };
    let (nav_back, nav_fwd, next_tab, prev_tab) = if is_mac {
        ("cmd-[", "cmd-]", "cmd-shift-]", "cmd-shift-[")
    } else {
        ("alt-left", "alt-right", "ctrl-tab", "ctrl-shift-tab")
    };
    vec![
        KeyBinding::new(open, OpenFile, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(prefs, OpenPreferences, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(validate, ValidateAction, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(start, StartAction, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(stop, StopAction, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(copy, CopySelection, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(toggle_sidebar, ToggleSidebar, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(tool_mgr, OpenToolManager, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(close_tab, CloseTab, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(nav_back, NavigateBack, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(nav_fwd, NavigateForward, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(next_tab, NextTab, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(prev_tab, PrevTab, Some(WORKSPACE_KEY_CONTEXT)),
        KeyBinding::new(quit, QuitApp, None),
        KeyBinding::new(zoom_eq, ZoomIn, None),
        KeyBinding::new(zoom_plus, ZoomIn, None),
        KeyBinding::new(zoom_minus, ZoomOut, None),
        KeyBinding::new(zoom_zero, ZoomReset, None),
    ]
}

/// Register Nexa workspace and global keybindings on `cx`.
pub fn bind_app_keys(cx: &mut App) {
    cx.bind_keys(app_key_bindings(cfg!(target_os = "macos")));
}

#[cfg(test)]
mod tests {
    use super::app_key_bindings;

    #[test]
    fn app_key_bindings_parse_for_mac_and_non_mac() {
        assert_eq!(app_key_bindings(true).len(), 18);
        assert_eq!(app_key_bindings(false).len(), 18);
    }
}
