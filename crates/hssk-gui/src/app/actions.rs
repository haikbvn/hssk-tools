use gpui_kit::{App, KeyBinding};

gpui_kit::actions!(
    hssk,
    [
        ChooseExcel,
        OpenPreferences,
        ValidateFile,
        StartRun,
        StopRun,
        CopySelection,
        ToggleSidebar,
        CloseTab,
        OpenReportsRoot,
        PurgeOldReports,
        OpenUserGuide,
        ExportSupportBundle,
        OpenTerms,
        OpenPrivacy,
        OpenSecurity,
        OpenSponsor,
        OpenAbout,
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
    let (zoom_eq, zoom_plus, zoom_minus, zoom_zero) = if is_mac {
        ("cmd-=", "cmd-+", "cmd--", "cmd-0")
    } else {
        ("ctrl-=", "ctrl-+", "ctrl--", "ctrl-0")
    };
    vec![
        KeyBinding::new(open, ChooseExcel, Some("HsskWorkspace")),
        KeyBinding::new(prefs, OpenPreferences, Some("HsskWorkspace")),
        KeyBinding::new(validate, ValidateFile, Some("HsskWorkspace")),
        KeyBinding::new(start, StartRun, Some("HsskWorkspace")),
        KeyBinding::new(stop, StopRun, Some("HsskWorkspace")),
        KeyBinding::new(copy, CopySelection, Some("HsskWorkspace")),
        KeyBinding::new(toggle_sidebar, ToggleSidebar, Some("HsskWorkspace")),
        KeyBinding::new(close_tab, CloseTab, Some("HsskWorkspace")),
        KeyBinding::new(quit, QuitApp, None),
        KeyBinding::new(zoom_eq, ZoomIn, None),
        KeyBinding::new(zoom_plus, ZoomIn, None),
        KeyBinding::new(zoom_minus, ZoomOut, None),
        KeyBinding::new(zoom_zero, ZoomReset, None),
    ]
}

/// Register HSSK workspace and global keybindings on `cx`.
pub fn bind_app_keys(cx: &mut App) {
    cx.bind_keys(app_key_bindings(cfg!(target_os = "macos")));
}

#[cfg(test)]
mod tests {
    use super::app_key_bindings;

    #[test]
    fn app_key_bindings_parse_for_mac_and_non_mac() {
        assert_eq!(app_key_bindings(true).len(), 13);
        assert_eq!(app_key_bindings(false).len(), 13);
    }
}
