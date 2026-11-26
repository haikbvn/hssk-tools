use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{App, Hsla, Window, px, rgb};

/// Apply HSSK's clinical teal palette and GitHub Primer semantic tokens on top of the OS theme.
pub fn sync_and_apply_hssk_theme(window: Option<&mut Window>, cx: &mut App) {
    Theme::sync_system_appearance(window, cx);
    let is_dark = cx.theme().is_dark();

    Theme::update(cx, |theme| {
        theme.radius = px(8.0);
        theme.radius_lg = px(12.0);

        if is_dark {
            apply_dark_palette(theme);
        } else {
            apply_light_palette(theme);
        }
    });
}

fn apply_light_palette(theme: &mut Theme) {
    let teal = Hsla::from(rgb(0x1F8A86));
    let teal_hover = Hsla::from(rgb(0x18726E));
    let teal_active = Hsla::from(rgb(0x135D5A));
    let white = Hsla::from(rgb(0xFFFFFF));

    theme.colors.background = Hsla::from(rgb(0xF6F8FA));
    theme.colors.foreground = Hsla::from(rgb(0x1F2328));
    theme.colors.popover = white;
    theme.colors.popover_foreground = Hsla::from(rgb(0x1F2328));
    theme.colors.secondary = white;
    theme.colors.secondary_hover = Hsla::from(rgb(0xF0F4F8));
    theme.colors.secondary_active = Hsla::from(rgb(0xE6ECF2));
    theme.colors.secondary_foreground = Hsla::from(rgb(0x1F2328));
    theme.colors.muted = Hsla::from(rgb(0xEAEEF2));
    theme.colors.muted_foreground = Hsla::from(rgb(0x59636E));
    theme.colors.accent = Hsla::from(rgb(0xE7F5F4));
    theme.colors.accent_foreground = Hsla::from(rgb(0x135D5A));
    theme.colors.border = Hsla::from(rgb(0xD8DEE4));
    theme.colors.input = Hsla::from(rgb(0xD0D7DE));
    theme.colors.tab_bar = Hsla::from(rgb(0xEAEEF2));
    theme.colors.tab_bar_segmented = Hsla::from(rgb(0xEAEEF2));
    theme.colors.tab = Hsla::from(rgb(0xEAEEF2));
    theme.colors.tab_active = white;
    theme.colors.tab_foreground = Hsla::from(rgb(0x59636E));
    theme.colors.tab_active_foreground = Hsla::from(rgb(0x1F2328));

    theme.colors.primary = teal;
    theme.colors.primary_hover = teal_hover;
    theme.colors.primary_active = teal_active;
    theme.colors.primary_foreground = white;
    theme.colors.button_primary = teal;
    theme.colors.button_primary_hover = teal_hover;
    theme.colors.button_primary_active = teal_active;
    theme.colors.button_primary_foreground = white;
    theme.colors.ring = teal;
    theme.colors.caret = teal;
    theme.colors.link = teal;
    theme.colors.link_hover = teal_hover;
    theme.colors.link_active = teal_active;

    theme.colors.success = Hsla::from(rgb(0x1A7F37));
    theme.colors.success_hover = Hsla::from(rgb(0x15692D));
    theme.colors.success_active = Hsla::from(rgb(0x115624));
    theme.colors.success_foreground = white;

    theme.colors.warning = Hsla::from(rgb(0x9A6700));
    theme.colors.warning_hover = Hsla::from(rgb(0x825700));
    theme.colors.warning_active = Hsla::from(rgb(0x6C4800));
    theme.colors.warning_foreground = white;

    theme.colors.danger = Hsla::from(rgb(0xCF222E));
    theme.colors.danger_hover = Hsla::from(rgb(0xB61C27));
    theme.colors.danger_active = Hsla::from(rgb(0x9A1620));
    theme.colors.danger_foreground = white;

    theme.colors.info = Hsla::from(rgb(0x0969DA));
    theme.colors.info_hover = Hsla::from(rgb(0x0757B8));
    theme.colors.info_active = Hsla::from(rgb(0x054899));
    theme.colors.info_foreground = white;
}

fn apply_dark_palette(theme: &mut Theme) {
    let teal = Hsla::from(rgb(0x2FB8B2));
    let teal_hover = Hsla::from(rgb(0x3EC9C3));
    let teal_active = Hsla::from(rgb(0x239D98));
    let dark_fg = Hsla::from(rgb(0x072322));

    theme.colors.background = Hsla::from(rgb(0x0E1117));
    theme.colors.foreground = Hsla::from(rgb(0xE6EDF3));
    theme.colors.popover = Hsla::from(rgb(0x161B22));
    theme.colors.popover_foreground = Hsla::from(rgb(0xE6EDF3));
    theme.colors.secondary = Hsla::from(rgb(0x1C2129));
    theme.colors.secondary_hover = Hsla::from(rgb(0x242B35));
    theme.colors.secondary_active = Hsla::from(rgb(0x2C3440));
    theme.colors.secondary_foreground = Hsla::from(rgb(0xE6EDF3));
    theme.colors.muted = Hsla::from(rgb(0x21262D));
    theme.colors.muted_foreground = Hsla::from(rgb(0x8B949E));
    theme.colors.accent = Hsla::from(rgb(0x133332));
    theme.colors.accent_foreground = Hsla::from(rgb(0x7EE3DE));
    theme.colors.border = Hsla::from(rgb(0x30363D));
    theme.colors.input = Hsla::from(rgb(0x30363D));
    theme.colors.tab_bar = Hsla::from(rgb(0x161B22));
    theme.colors.tab_bar_segmented = Hsla::from(rgb(0x21262D));
    theme.colors.tab = Hsla::from(rgb(0x161B22));
    theme.colors.tab_active = Hsla::from(rgb(0x1C2129));
    theme.colors.tab_foreground = Hsla::from(rgb(0x8B949E));
    theme.colors.tab_active_foreground = Hsla::from(rgb(0xE6EDF3));

    theme.colors.primary = teal;
    theme.colors.primary_hover = teal_hover;
    theme.colors.primary_active = teal_active;
    theme.colors.primary_foreground = dark_fg;
    theme.colors.button_primary = teal;
    theme.colors.button_primary_hover = teal_hover;
    theme.colors.button_primary_active = teal_active;
    theme.colors.button_primary_foreground = dark_fg;
    theme.colors.ring = teal;
    theme.colors.caret = teal;
    theme.colors.link = Hsla::from(rgb(0x56D4CE));
    theme.colors.link_hover = Hsla::from(rgb(0x7EE3DE));
    theme.colors.link_active = teal;

    theme.colors.success = Hsla::from(rgb(0x3FB950));
    theme.colors.success_hover = Hsla::from(rgb(0x56C765));
    theme.colors.success_active = Hsla::from(rgb(0x2EA043));
    theme.colors.success_foreground = Hsla::from(rgb(0x061B0A));

    theme.colors.warning = Hsla::from(rgb(0xD29922));
    theme.colors.warning_hover = Hsla::from(rgb(0xE0AB3B));
    theme.colors.warning_active = Hsla::from(rgb(0xBB8009));
    theme.colors.warning_foreground = Hsla::from(rgb(0x1E1300));

    theme.colors.danger = Hsla::from(rgb(0xF85149));
    theme.colors.danger_hover = Hsla::from(rgb(0xFF6B64));
    theme.colors.danger_active = Hsla::from(rgb(0xDA3633));
    theme.colors.danger_foreground = Hsla::from(rgb(0xFFFFFF));

    theme.colors.info = Hsla::from(rgb(0x58A6FF));
    theme.colors.info_hover = Hsla::from(rgb(0x79BAFF));
    theme.colors.info_active = Hsla::from(rgb(0x388BFD));
    theme.colors.info_foreground = Hsla::from(rgb(0x061932));
}

pub fn surface_tint(color: Hsla, is_dark: bool) -> Hsla {
    color.alpha(if is_dark { 0.16 } else { 0.10 })
}

/// Semantic visual tone for status pills, counters, and inline notices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticTone {
    Success,
    Info,
    Warning,
    Danger,
    Muted,
}

/// Map a pipeline [`hssk_core::events::RowStatus`] to its clinical semantic tone.
///
/// Matches Plan 011 / 015d: `PendingVerify` uses `Warning` (amber), never muted grey.
pub fn status_tone(status: hssk_core::events::RowStatus) -> SemanticTone {
    use hssk_core::events::RowStatus;
    match status {
        RowStatus::Created | RowStatus::Updated | RowStatus::Deleted => SemanticTone::Success,
        RowStatus::DryRunOk => SemanticTone::Info,
        RowStatus::SkippedAlready => SemanticTone::Muted,
        RowStatus::Invalid
        | RowStatus::NoPatient
        | RowStatus::MultiMatch
        | RowStatus::PendingVerify => SemanticTone::Warning,
        RowStatus::Failed | RowStatus::AuthExpired | RowStatus::RateLimited => SemanticTone::Danger,
    }
}

/// Resolve foreground accent color for a semantic tone from the active GPUI theme.
pub fn tone_color(theme: &Theme, tone: SemanticTone) -> Hsla {
    match tone {
        SemanticTone::Success => theme.colors.success,
        SemanticTone::Info => theme.colors.info,
        SemanticTone::Warning => theme.colors.warning,
        SemanticTone::Danger => theme.colors.danger,
        SemanticTone::Muted => theme.colors.muted_foreground,
    }
}

/// Resolve background tint for a GitHub-style rounded status pill in Light and Dark mode.
pub fn pill_bg(theme: &Theme, tone: SemanticTone) -> Hsla {
    let is_dark = theme.is_dark();
    match tone {
        SemanticTone::Muted => {
            if is_dark {
                theme.colors.muted
            } else {
                Hsla::from(rgb(0xEAEEF2))
            }
        }
        other => tone_color(theme, other).alpha(if is_dark { 0.22 } else { 0.13 }),
    }
}

/// High-contrast red PRODUCTION banner styling (bg, fg, border).
pub fn production_banner_colors(theme: &Theme) -> (Hsla, Hsla, Hsla) {
    if theme.is_dark() {
        (
            Hsla::from(rgb(0xB62324)),
            Hsla::from(rgb(0xFFFFFF)),
            Hsla::from(rgb(0xF85149)),
        )
    } else {
        (
            Hsla::from(rgb(0xCF222E)),
            Hsla::from(rgb(0xFFFFFF)),
            Hsla::from(rgb(0xA40E26)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hssk_core::events::RowStatus;

    #[test]
    fn status_tone_mapping_matches_clinical_spec() {
        assert_eq!(status_tone(RowStatus::Created), SemanticTone::Success);
        assert_eq!(status_tone(RowStatus::Updated), SemanticTone::Success);
        assert_eq!(status_tone(RowStatus::Deleted), SemanticTone::Success);
        assert_eq!(status_tone(RowStatus::DryRunOk), SemanticTone::Info);
        assert_eq!(status_tone(RowStatus::SkippedAlready), SemanticTone::Muted);
        assert_eq!(status_tone(RowStatus::Invalid), SemanticTone::Warning);
        assert_eq!(status_tone(RowStatus::NoPatient), SemanticTone::Warning);
        assert_eq!(status_tone(RowStatus::MultiMatch), SemanticTone::Warning);
        assert_eq!(status_tone(RowStatus::PendingVerify), SemanticTone::Warning);
        assert_eq!(status_tone(RowStatus::Failed), SemanticTone::Danger);
        assert_eq!(status_tone(RowStatus::AuthExpired), SemanticTone::Danger);
        assert_eq!(status_tone(RowStatus::RateLimited), SemanticTone::Danger);
    }
}
