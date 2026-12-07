use gpui_kit::{Menu, MenuItem};
use nexa_platform::events::Language;

use crate::i18n::{TextKey, tr};
use crate::shared::actions::{
    CheckForUpdates, ExportSupportBundle, NavigateBack, NavigateForward, OpenAbout, OpenFile,
    OpenPreferences, OpenPrivacy, OpenReportsRoot, OpenSecurity, OpenSponsor, OpenTerms,
    OpenToolManager, OpenUserGuide, PurgeOldReports, QuitApp, ToggleSidebar, ZoomIn, ZoomOut,
    ZoomReset,
};

/// Build localized native application menus for the active [`Language`].
pub fn build_app_menus(lang: Language) -> Vec<Menu> {
    build_app_menus_for_platform(lang, cfg!(target_os = "macos"))
}

fn build_app_menus_for_platform(lang: Language, is_macos: bool) -> Vec<Menu> {
    let mut help_items = vec![
        MenuItem::action(tr(lang, TextKey::MenuUserGuide), OpenUserGuide),
        MenuItem::action(tr(lang, TextKey::MenuSupportBundle), ExportSupportBundle),
        MenuItem::separator(),
        MenuItem::action(tr(lang, TextKey::MenuTerms), OpenTerms),
        MenuItem::action(tr(lang, TextKey::MenuPrivacy), OpenPrivacy),
        MenuItem::action(tr(lang, TextKey::MenuSecurity), OpenSecurity),
        MenuItem::separator(),
        MenuItem::action(tr(lang, TextKey::MenuSponsor), OpenSponsor),
    ];
    if !is_macos {
        help_items.push(MenuItem::separator());
        help_items.push(MenuItem::action(tr(lang, TextKey::MenuAbout), OpenAbout));
    }

    let mut menus = vec![
        Menu {
            name: "Nexa".into(),
            disabled: false,
            items: vec![
                MenuItem::action(tr(lang, TextKey::MenuAbout), OpenAbout),
                MenuItem::action(tr(lang, TextKey::MenuCheckForUpdates), CheckForUpdates),
                MenuItem::separator(),
                MenuItem::action(tr(lang, TextKey::MenuPreferences), OpenPreferences),
                MenuItem::separator(),
                MenuItem::action(tr(lang, TextKey::MenuQuit), QuitApp),
            ],
        },
        Menu {
            name: tr(lang, TextKey::MenuFile).into(),
            disabled: false,
            items: vec![
                MenuItem::action(tr(lang, TextKey::MenuOpenFile), OpenFile),
                MenuItem::separator(),
                MenuItem::action(tr(lang, TextKey::MenuOpenReportsRoot), OpenReportsRoot),
                MenuItem::action(tr(lang, TextKey::MenuPurgeReports), PurgeOldReports),
            ],
        },
        Menu {
            name: tr(lang, TextKey::MenuView).into(),
            disabled: false,
            items: vec![
                MenuItem::action(tr(lang, TextKey::MenuZoomIn), ZoomIn),
                MenuItem::action(tr(lang, TextKey::MenuZoomOut), ZoomOut),
                MenuItem::action(tr(lang, TextKey::MenuZoomReset), ZoomReset),
                MenuItem::separator(),
                MenuItem::action(tr(lang, TextKey::MenuToggleSidebar), ToggleSidebar),
                MenuItem::action(tr(lang, TextKey::NavToolManager), OpenToolManager),
                MenuItem::separator(),
                MenuItem::action(tr(lang, TextKey::TooltipBack), NavigateBack),
                MenuItem::action(tr(lang, TextKey::TooltipForward), NavigateForward),
            ],
        },
    ];

    if !is_macos {
        menus.push(Menu {
            name: tr(lang, TextKey::MenuSettings).into(),
            disabled: false,
            items: vec![MenuItem::action(
                tr(lang, TextKey::MenuPreferences),
                OpenPreferences,
            )],
        });
    }

    menus.push(Menu {
        name: tr(lang, TextKey::MenuHelp).into(),
        disabled: false,
        items: help_items,
    });

    menus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_and_non_macos_menus_use_nexa_brand_and_platform_layout() {
        let mac_menus = build_app_menus_for_platform(Language::En, true);
        assert_eq!(mac_menus.len(), 4);
        assert_eq!(mac_menus[0].name.as_ref(), "Nexa");
        // About, Check for Updates, separator, Preferences, separator, Quit.
        assert_eq!(mac_menus[0].items.len(), 6);
        assert!(mac_menus[0].items.iter().any(|item| matches!(
            item,
            MenuItem::Action { name, .. } if name.as_ref() == tr(Language::En, TextKey::MenuCheckForUpdates)
        )));
        assert_eq!(
            mac_menus[1].name.as_ref(),
            tr(Language::En, TextKey::MenuFile)
        );
        assert_eq!(mac_menus[1].items.len(), 4);
        assert_eq!(
            mac_menus[2].name.as_ref(),
            tr(Language::En, TextKey::MenuView)
        );
        assert_eq!(mac_menus[2].items.len(), 9);
        assert_eq!(
            mac_menus[3].name.as_ref(),
            tr(Language::En, TextKey::MenuHelp)
        );
        // Help menu on macOS ends with Sponsor (no trailing separator or duplicate About).
        assert_eq!(mac_menus[3].items.len(), 8);

        let non_mac_menus = build_app_menus_for_platform(Language::En, false);
        assert_eq!(non_mac_menus.len(), 5);
        assert_eq!(non_mac_menus[0].name.as_ref(), "Nexa");
        assert_eq!(non_mac_menus[0].items.len(), 6);
        assert!(non_mac_menus[0].items.iter().any(|item| matches!(
            item,
            MenuItem::Action { name, .. } if name.as_ref() == tr(Language::En, TextKey::MenuCheckForUpdates)
        )));
        assert_eq!(
            non_mac_menus[2].name.as_ref(),
            tr(Language::En, TextKey::MenuView)
        );
        assert_eq!(
            non_mac_menus[3].name.as_ref(),
            tr(Language::En, TextKey::MenuSettings)
        );
        assert_eq!(
            non_mac_menus[4].name.as_ref(),
            tr(Language::En, TextKey::MenuHelp)
        );
        assert_eq!(non_mac_menus[4].items.len(), 10);
    }
}
