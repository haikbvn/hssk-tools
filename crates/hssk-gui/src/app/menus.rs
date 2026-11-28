use gpui_kit::{Menu, MenuItem};
use hssk_platform::events::Language;

use crate::app::actions::{
    ChooseExcel, ExportSupportBundle, OpenAbout, OpenPreferences, OpenPrivacy, OpenReportsRoot,
    OpenSecurity, OpenSponsor, OpenTerms, OpenUserGuide, PurgeOldReports, QuitApp,
};
use crate::i18n::{TextKey, tr};

/// Build localized native application menus for the active [`Language`].
pub fn build_app_menus(lang: Language) -> Vec<Menu> {
    vec![
        Menu {
            name: "HSSK Tools".into(),
            disabled: false,
            items: vec![
                MenuItem::action(tr(lang, TextKey::MenuAbout), OpenAbout),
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
                MenuItem::action(tr(lang, TextKey::MenuOpenExcel), ChooseExcel),
                MenuItem::separator(),
                MenuItem::action(tr(lang, TextKey::MenuOpenReportsRoot), OpenReportsRoot),
                MenuItem::action(tr(lang, TextKey::MenuPurgeReports), PurgeOldReports),
            ],
        },
        Menu {
            name: tr(lang, TextKey::MenuSettings).into(),
            disabled: false,
            items: vec![MenuItem::action(
                tr(lang, TextKey::MenuPreferences),
                OpenPreferences,
            )],
        },
        Menu {
            name: tr(lang, TextKey::MenuHelp).into(),
            disabled: false,
            items: vec![
                MenuItem::action(tr(lang, TextKey::MenuUserGuide), OpenUserGuide),
                MenuItem::action(tr(lang, TextKey::MenuSupportBundle), ExportSupportBundle),
                MenuItem::separator(),
                MenuItem::action(tr(lang, TextKey::MenuTerms), OpenTerms),
                MenuItem::action(tr(lang, TextKey::MenuPrivacy), OpenPrivacy),
                MenuItem::action(tr(lang, TextKey::MenuSecurity), OpenSecurity),
                MenuItem::separator(),
                MenuItem::action(tr(lang, TextKey::MenuSponsor), OpenSponsor),
                MenuItem::separator(),
                MenuItem::action(tr(lang, TextKey::MenuAbout), OpenAbout),
            ],
        },
    ]
}
