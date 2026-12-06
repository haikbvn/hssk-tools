use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
use gpui_kit::{App, Hsla, Pixels, Window, px, rgb};
use nexa_platform::events::RowStatus;
use nexa_platform::ui_settings::{ThemePreference, ui_zoom_font_sizes};

/// Scale a 16px-baseline pixel value proportionally to a `rem_size`.
pub fn scale_px_for_rem(base_px: f32, rem_size: Pixels) -> Pixels {
    let scale = f32::from(rem_size) / 16.0;
    px((base_px * scale).round())
}

/// Scale a 16px-baseline pixel value proportionally to `window.rem_size()`.
pub fn scaled_px(base_px: f32, window: &Window) -> Pixels {
    scale_px_for_rem(base_px, window.rem_size())
}

/// Compute a zoom-scaled dialog width clamped against a viewport width.
pub fn clamp_dialog_width_for_viewport(
    base_px: f32,
    rem_size: Pixels,
    viewport_width: Pixels,
) -> Pixels {
    let scaled = f32::from(scale_px_for_rem(base_px, rem_size));
    let max_w = (f32::from(viewport_width) - 48.0).max(320.0);
    px(scaled.min(max_w))
}

/// Compute a zoom-scaled dialog width clamped against the current window viewport.
pub fn dialog_width(base_px: f32, window: &Window) -> Pixels {
    clamp_dialog_width_for_viewport(base_px, window.rem_size(), window.viewport_size().width)
}

fn apply_zoom_to_theme(theme: &mut Theme, ui_zoom: f32) {
    let (base_px, mono_px) = ui_zoom_font_sizes(ui_zoom);
    theme.font_size = px(base_px);
    theme.mono_font_size = px(mono_px);
}

/// Apply Nexa's Linear-for-macOS Clinical Precision palette and zoom scale for the requested preference.
pub fn apply_nexa_theme(
    pref: ThemePreference,
    ui_zoom: f32,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    match pref {
        ThemePreference::System => Theme::sync_system_appearance(window, cx),
        ThemePreference::Light => Theme::change(ThemeMode::Light, window, cx),
        ThemePreference::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }
    let is_dark = cx.theme().is_dark();

    Theme::update(cx, |theme| {
        theme.radius = px(6.0);
        theme.radius_lg = px(8.0);
        apply_zoom_to_theme(theme, ui_zoom);

        if is_dark {
            apply_dark_palette(theme);
        } else {
            apply_light_palette(theme);
        }
    });
}

/// Scale typography (`font_size` and `mono_font_size`) without reloading palette colors.
pub fn apply_ui_zoom(ui_zoom: f32, cx: &mut App) {
    Theme::update(cx, |theme| {
        apply_zoom_to_theme(theme, ui_zoom);
    });
}

fn apply_light_palette(theme: &mut Theme) {
    let teal = Hsla::from(rgb(0x0F766E));
    let teal_hover = Hsla::from(rgb(0x0D645E));
    let teal_active = Hsla::from(rgb(0x0B524D));
    let white = Hsla::from(rgb(0xFFFFFF));
    let chrome = Hsla::from(rgb(0xF4F4F5));
    let fg = Hsla::from(rgb(0x17171A));
    let muted_fg = Hsla::from(rgb(0x6B707A));
    let border = Hsla::from(rgb(0xE5E5E8));

    theme.colors.background = chrome;
    theme.colors.sidebar = chrome;
    theme.colors.title_bar = chrome;
    theme.colors.title_bar_border = border;
    theme.colors.status_bar = chrome;
    theme.colors.status_bar_border = border;

    theme.colors.popover = white;
    theme.colors.table = white;
    theme.colors.foreground = fg;
    theme.colors.popover_foreground = fg;
    theme.colors.secondary_foreground = fg;

    theme.colors.secondary = Hsla::from(rgb(0xF8F9FA));
    theme.colors.tab_bar = Hsla::from(rgb(0xF8F9FA));
    theme.colors.tab_bar_segmented = Hsla::from(rgb(0xEBEBED));
    theme.colors.secondary_hover = Hsla::from(rgb(0xECECEE));
    theme.colors.table_hover = Hsla::from(rgb(0xECECEE));
    theme.colors.secondary_active = Hsla::from(rgb(0xE6E6E9));

    theme.colors.sidebar_accent = Hsla::from(rgb(0xE6E6E9));
    theme.colors.sidebar_accent_foreground = fg;
    theme.colors.sidebar_foreground = muted_fg;
    theme.colors.sidebar_border = border;

    theme.colors.tab = Hsla::from(rgb(0xEBEBED));
    theme.colors.tab_active = white;
    theme.colors.tab_foreground = muted_fg;
    theme.colors.tab_active_foreground = fg;

    theme.colors.muted = Hsla::from(rgb(0xECECEE));
    theme.colors.muted_foreground = muted_fg;

    theme.colors.border = border;
    theme.colors.table_row_border = border;
    theme.colors.input = Hsla::from(rgb(0xD1D5DB));

    theme.colors.group_box = white;
    theme.colors.group_box_foreground = fg;
    theme.colors.button = white;
    theme.colors.button_hover = Hsla::from(rgb(0xF4F4F5));
    theme.colors.button_active = Hsla::from(rgb(0xE6E6E9));
    theme.colors.button_foreground = fg;
    theme.colors.button_secondary = Hsla::from(rgb(0xF1F2F4));
    theme.colors.button_secondary_hover = Hsla::from(rgb(0xE6E7EA));
    theme.colors.button_secondary_active = Hsla::from(rgb(0xDCDDE2));
    theme.colors.button_secondary_foreground = fg;
    theme.colors.drop_target = teal.alpha(0.12);
    theme.colors.drag_border = teal;
    theme.colors.selection = teal.alpha(0.22);

    theme.colors.table_head = Hsla::from(rgb(0xF8F9FA));
    theme.colors.table_head_foreground = muted_fg;
    theme.colors.table_even = Hsla::from(rgb(0xFAFAFB));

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
    theme.colors.progress_bar = teal;

    theme.colors.accent = Hsla::from(rgb(0xE6F4F3));
    theme.colors.accent_foreground = teal;

    theme.colors.success = Hsla::from(rgb(0x15803D));
    theme.colors.success_hover = Hsla::from(rgb(0x166534));
    theme.colors.success_active = Hsla::from(rgb(0x14532D));
    theme.colors.success_foreground = white;

    theme.colors.warning = Hsla::from(rgb(0xB45309));
    theme.colors.warning_hover = Hsla::from(rgb(0x92400E));
    theme.colors.warning_active = Hsla::from(rgb(0x78350F));
    theme.colors.warning_foreground = white;

    theme.colors.danger = Hsla::from(rgb(0xDC2626));
    theme.colors.danger_hover = Hsla::from(rgb(0xB91C1C));
    theme.colors.danger_active = Hsla::from(rgb(0x991B1B));
    theme.colors.danger_foreground = white;
    theme.colors.button_danger = theme.colors.danger;
    theme.colors.button_danger_hover = theme.colors.danger_hover;
    theme.colors.button_danger_active = theme.colors.danger_active;
    theme.colors.button_danger_foreground = white;

    theme.colors.info = Hsla::from(rgb(0x0369A1));
    theme.colors.info_hover = Hsla::from(rgb(0x075985));
    theme.colors.info_active = Hsla::from(rgb(0x0C4A6E));
    theme.colors.info_foreground = white;
}

fn apply_dark_palette(theme: &mut Theme) {
    let teal = Hsla::from(rgb(0x2DD4BF));
    let teal_hover = Hsla::from(rgb(0x5EEAD4));
    let teal_active = Hsla::from(rgb(0x14B8A6));
    let dark_fg = Hsla::from(rgb(0x042F2E));
    let chrome = Hsla::from(rgb(0x09090A));
    let panel = Hsla::from(rgb(0x121213));
    let fg = Hsla::from(rgb(0xEDEDEF));
    let muted_fg = Hsla::from(rgb(0x8A8F98));
    let border = Hsla::from(rgb(0x202024));

    theme.colors.background = chrome;
    theme.colors.sidebar = chrome;
    theme.colors.title_bar = chrome;
    theme.colors.title_bar_border = border;
    theme.colors.status_bar = chrome;
    theme.colors.status_bar_border = border;

    theme.colors.popover = panel;
    theme.colors.table = panel;
    theme.colors.foreground = fg;
    theme.colors.popover_foreground = fg;
    theme.colors.secondary_foreground = fg;

    theme.colors.secondary = Hsla::from(rgb(0x16171A));
    theme.colors.tab_bar = Hsla::from(rgb(0x16171A));
    theme.colors.tab_bar_segmented = Hsla::from(rgb(0x16171A));
    theme.colors.secondary_hover = Hsla::from(rgb(0x18191B));
    theme.colors.table_hover = Hsla::from(rgb(0x18191B));
    theme.colors.secondary_active = Hsla::from(rgb(0x232325));

    theme.colors.sidebar_accent = Hsla::from(rgb(0x232325));
    theme.colors.sidebar_accent_foreground = fg;
    theme.colors.sidebar_foreground = muted_fg;
    theme.colors.sidebar_border = border;

    theme.colors.tab = Hsla::from(rgb(0x151618));
    theme.colors.tab_active = Hsla::from(rgb(0x1E1F21));
    theme.colors.tab_foreground = muted_fg;
    theme.colors.tab_active_foreground = fg;

    theme.colors.muted = Hsla::from(rgb(0x1C1D21));
    theme.colors.muted_foreground = muted_fg;

    theme.colors.border = border;
    theme.colors.table_row_border = border;
    theme.colors.input = Hsla::from(rgb(0x2E2F36));

    theme.colors.group_box = panel;
    theme.colors.group_box_foreground = fg;
    theme.colors.button = Hsla::from(rgb(0x1E1F24));
    theme.colors.button_hover = Hsla::from(rgb(0x27282E));
    theme.colors.button_active = Hsla::from(rgb(0x303138));
    theme.colors.button_foreground = fg;
    theme.colors.button_secondary = Hsla::from(rgb(0x1E1F24));
    theme.colors.button_secondary_hover = Hsla::from(rgb(0x27282E));
    theme.colors.button_secondary_active = Hsla::from(rgb(0x303138));
    theme.colors.button_secondary_foreground = fg;
    theme.colors.drop_target = teal.alpha(0.18);
    theme.colors.drag_border = teal;
    theme.colors.selection = teal.alpha(0.28);

    theme.colors.table_head = Hsla::from(rgb(0x16171A));
    theme.colors.table_head_foreground = muted_fg;
    theme.colors.table_even = Hsla::from(rgb(0x141517));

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
    theme.colors.link = teal_hover;
    theme.colors.link_hover = Hsla::from(rgb(0x99F6E4));
    theme.colors.link_active = teal;
    theme.colors.progress_bar = teal;

    theme.colors.accent = Hsla::from(rgb(0x102A28));
    theme.colors.accent_foreground = teal_hover;

    theme.colors.success = Hsla::from(rgb(0x4ADE80));
    theme.colors.success_hover = Hsla::from(rgb(0x86EFAC));
    theme.colors.success_active = Hsla::from(rgb(0x22C55E));
    theme.colors.success_foreground = Hsla::from(rgb(0x052E16));

    theme.colors.warning = Hsla::from(rgb(0xFBBF24));
    theme.colors.warning_hover = Hsla::from(rgb(0xFCD34D));
    theme.colors.warning_active = Hsla::from(rgb(0xF59E0B));
    theme.colors.warning_foreground = Hsla::from(rgb(0x1E1300));

    theme.colors.danger = Hsla::from(rgb(0xF87171));
    theme.colors.danger_hover = Hsla::from(rgb(0xFCA5A5));
    theme.colors.danger_active = Hsla::from(rgb(0xB62324));
    theme.colors.danger_foreground = Hsla::from(rgb(0xFFFFFF));
    theme.colors.button_danger = Hsla::from(rgb(0xB91C1C));
    theme.colors.button_danger_hover = Hsla::from(rgb(0xDC2626));
    theme.colors.button_danger_active = Hsla::from(rgb(0x991B1B));
    theme.colors.button_danger_foreground = Hsla::from(rgb(0xFFFFFF));

    theme.colors.info = Hsla::from(rgb(0x38BDF8));
    theme.colors.info_hover = Hsla::from(rgb(0x7DD3FC));
    theme.colors.info_active = Hsla::from(rgb(0x0EA5E9));
    theme.colors.info_foreground = Hsla::from(rgb(0x082F49));
}

/// Recessed surface background for inset containers, toolbars, and nested cards.
#[allow(dead_code)]
pub fn recessed_bg(theme: &Theme) -> Hsla {
    theme.colors.secondary
}

/// Higher-contrast hairline border for emphasized controls and input outlines.
#[allow(dead_code)]
pub fn strong_border(theme: &Theme) -> Hsla {
    theme.colors.input
}

/// Audited raster-data exception for MoMo QR quiet-zone scannability.
#[allow(dead_code)]
pub fn qr_quiet_zone_bg() -> Hsla {
    Hsla::from(rgb(0xFFFFFF))
}

/// Subtle translucent surface tint derived from a semantic accent color.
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

/// Map a pipeline [`RowStatus`] to its clinical semantic tone.
///
/// `PendingVerify` uses `Warning` (amber), never muted grey.
pub fn status_tone(status: RowStatus) -> SemanticTone {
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

/// Resolve background tint for a rounded status pill in Light and Dark mode.
pub fn pill_bg(theme: &Theme, tone: SemanticTone) -> Hsla {
    let is_dark = theme.is_dark();
    match tone {
        SemanticTone::Muted => theme.colors.muted,
        other => tone_color(theme, other).alpha(if is_dark { 0.22 } else { 0.13 }),
    }
}

/// High-contrast red PRODUCTION banner styling (bg, fg, border).
pub fn production_banner_colors(theme: &Theme) -> (Hsla, Hsla, Hsla) {
    if theme.is_dark() {
        (
            theme.colors.danger_active,
            theme.colors.danger_foreground,
            theme.colors.danger,
        )
    } else {
        (
            theme.colors.danger,
            theme.colors.danger_foreground,
            theme.colors.danger_active,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn linear_palettes_and_helpers_match_design_tokens() {
        let mut dark = Theme::default();
        dark.mode = ThemeMode::Dark;
        apply_dark_palette(&mut dark);
        assert_eq!(dark.colors.background, Hsla::from(rgb(0x09090A)));
        assert_eq!(dark.colors.popover, Hsla::from(rgb(0x121213)));
        assert_eq!(dark.colors.primary, Hsla::from(rgb(0x2DD4BF)));
        assert_eq!(recessed_bg(&dark), Hsla::from(rgb(0x16171A)));
        assert_eq!(strong_border(&dark), dark.colors.input);
        assert_eq!(strong_border(&dark), Hsla::from(rgb(0x2E2F36)));
        assert_eq!(dark.colors.group_box, dark.colors.popover);
        assert_eq!(dark.colors.group_box_foreground, dark.colors.foreground);
        assert_eq!(dark.colors.button, Hsla::from(rgb(0x1E1F24)));
        assert_eq!(dark.colors.button_hover, Hsla::from(rgb(0x27282E)));
        assert_eq!(dark.colors.button_active, Hsla::from(rgb(0x303138)));
        assert_eq!(dark.colors.button_foreground, dark.colors.foreground);
        assert_eq!(dark.colors.button_secondary, Hsla::from(rgb(0x1E1F24)));
        assert_eq!(
            dark.colors.button_secondary_hover,
            Hsla::from(rgb(0x27282E))
        );
        assert_eq!(
            dark.colors.button_secondary_active,
            Hsla::from(rgb(0x303138))
        );
        assert_eq!(
            dark.colors.button_secondary_foreground,
            dark.colors.foreground
        );
        assert_eq!(dark.colors.button_danger, Hsla::from(rgb(0xB91C1C)));
        assert_eq!(dark.colors.button_danger_hover, Hsla::from(rgb(0xDC2626)));
        assert_eq!(dark.colors.button_danger_active, Hsla::from(rgb(0x991B1B)));
        assert_eq!(
            dark.colors.button_danger_foreground,
            Hsla::from(rgb(0xFFFFFF))
        );
        assert_eq!(dark.colors.drop_target, dark.colors.primary.alpha(0.18));
        assert_eq!(dark.colors.drag_border, dark.colors.primary);
        assert_eq!(dark.colors.selection, dark.colors.primary.alpha(0.28));
        assert_eq!(
            production_banner_colors(&dark),
            (
                dark.colors.danger_active,
                dark.colors.danger_foreground,
                dark.colors.danger
            )
        );

        let mut light = Theme::default();
        light.mode = ThemeMode::Light;
        apply_light_palette(&mut light);
        assert_eq!(light.colors.background, Hsla::from(rgb(0xF4F4F5)));
        assert_eq!(light.colors.popover, Hsla::from(rgb(0xFFFFFF)));
        assert_eq!(light.colors.primary, Hsla::from(rgb(0x0F766E)));
        assert_eq!(recessed_bg(&light), Hsla::from(rgb(0xF8F9FA)));
        assert_eq!(strong_border(&light), light.colors.input);
        assert_eq!(strong_border(&light), Hsla::from(rgb(0xD1D5DB)));
        assert_eq!(light.colors.group_box, light.colors.popover);
        assert_eq!(light.colors.group_box_foreground, light.colors.foreground);
        assert_eq!(light.colors.button, Hsla::from(rgb(0xFFFFFF)));
        assert_eq!(light.colors.button_hover, Hsla::from(rgb(0xF4F4F5)));
        assert_eq!(light.colors.button_active, Hsla::from(rgb(0xE6E6E9)));
        assert_eq!(light.colors.button_foreground, light.colors.foreground);
        assert_eq!(light.colors.button_secondary, Hsla::from(rgb(0xF1F2F4)));
        assert_eq!(
            light.colors.button_secondary_hover,
            Hsla::from(rgb(0xE6E7EA))
        );
        assert_eq!(
            light.colors.button_secondary_active,
            Hsla::from(rgb(0xDCDDE2))
        );
        assert_eq!(
            light.colors.button_secondary_foreground,
            light.colors.foreground
        );
        assert_eq!(light.colors.button_danger, light.colors.danger);
        assert_eq!(light.colors.button_danger_hover, light.colors.danger_hover);
        assert_eq!(
            light.colors.button_danger_active,
            light.colors.danger_active
        );
        assert_eq!(
            light.colors.button_danger_foreground,
            light.colors.danger_foreground
        );
        assert_eq!(light.colors.drop_target, light.colors.primary.alpha(0.12));
        assert_eq!(light.colors.drag_border, light.colors.primary);
        assert_eq!(light.colors.selection, light.colors.primary.alpha(0.22));
        assert_eq!(
            production_banner_colors(&light),
            (
                light.colors.danger,
                light.colors.danger_foreground,
                light.colors.danger_active
            )
        );

        assert_eq!(qr_quiet_zone_bg(), Hsla::from(rgb(0xFFFFFF)));
    }

    #[test]
    fn apply_zoom_to_theme_scales_base_and_mono_font_sizes() {
        let mut theme = Theme::default();
        apply_zoom_to_theme(&mut theme, 1.25);
        assert_eq!(theme.font_size, px(20.0));
        assert_eq!(theme.mono_font_size, px(16.0));

        apply_zoom_to_theme(&mut theme, 0.85);
        assert_eq!(theme.font_size, px(14.0));
        assert_eq!(theme.mono_font_size, px(11.0));

        apply_zoom_to_theme(&mut theme, f32::NAN);
        assert_eq!(theme.font_size, px(16.0));
        assert_eq!(theme.mono_font_size, px(13.0));
    }

    #[test]
    fn scale_px_and_dialog_width_scale_with_rem_and_clamp_to_viewport() {
        assert_eq!(scale_px_for_rem(400.0, px(14.0)), px(350.0));
        assert_eq!(scale_px_for_rem(400.0, px(16.0)), px(400.0));
        assert_eq!(scale_px_for_rem(400.0, px(22.0)), px(550.0));

        // 680px base at 135% zoom (22px rem) = 935px, clamped to 960 - 48 = 912px.
        assert_eq!(
            clamp_dialog_width_for_viewport(680.0, px(22.0), px(960.0)),
            px(912.0)
        );
        // 420px base at 100% zoom fits comfortably inside 960px.
        assert_eq!(
            clamp_dialog_width_for_viewport(420.0, px(16.0), px(960.0)),
            px(420.0)
        );
        // Narrow viewports preserve at least 320px floor.
        assert_eq!(
            clamp_dialog_width_for_viewport(420.0, px(16.0), px(340.0)),
            px(320.0)
        );
    }
}
