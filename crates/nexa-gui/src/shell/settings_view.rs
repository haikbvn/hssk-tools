#![allow(dead_code)]

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window, div, relative,
    rems,
};
use nexa_platform::events::Language;
use nexa_platform::ui_settings::{
    DEFAULT_UI_ZOOM, MAX_UI_ZOOM, MIN_UI_ZOOM, ThemePreference, UiSettings, clamp_ui_zoom,
    step_ui_zoom_in, step_ui_zoom_out,
};

use crate::i18n::{TextKey, tr};
use crate::shared::components::PageHeader;
use crate::shared::theme::{recessed_bg, surface_tint};
use crate::shell::controllers::updater::{UpdateState, UpdaterController};
use crate::shell::root::AppServices;
use crate::shell::update_widget::format_version_tag;
use crate::tools::NavTarget;

/// Active sub-tab inside the inline [`SettingsView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    BatchDefaults,
    LegalSupport,
}

/// Events emitted by [`SettingsView`] to the enclosing workspace shell.
#[derive(Debug, Clone)]
pub enum SettingsEvent {
    Applied {
        lang_changed: bool,
        theme_changed: bool,
        zoom_changed: bool,
    },
    TabChanged(SettingsTab),
    OpenReportsRoot,
    PurgeOldReports,
    ExportSupportBundle,
    OpenUserGuide,
    OpenLegal(usize),
    OpenSponsor,
    OpenAbout,
    CheckForUpdates,
    OpenUpdateDetails,
    DiscardAndNavigate(NavTarget),
}

/// Snapshot of Batch Defaults values for pure dirty tracking.
/// General preferences apply immediately on interaction.
#[derive(Debug, Clone, PartialEq)]
pub struct RunPrefsSnapshot {
    pub delay: f64,
    pub limit: u32,
    pub dry_run: bool,
}

impl From<&UiSettings> for RunPrefsSnapshot {
    fn from(ui: &UiSettings) -> Self {
        Self {
            delay: ui.batch_defaults.delay,
            limit: ui.batch_defaults.limit,
            dry_run: ui.batch_defaults.dry_run,
        }
    }
}

/// Pure dirty-state coordinator for Batch Defaults edits (unit-tested independently).
#[derive(Debug, Clone)]
pub struct PreferencesDirtyTracker {
    pub run_snapshot: RunPrefsSnapshot,
}

impl PreferencesDirtyTracker {
    pub fn is_dirty(&self, cur: &RunPrefsSnapshot) -> bool {
        (cur.delay - self.run_snapshot.delay).abs() > 1e-6
            || cur.limit != self.run_snapshot.limit
            || cur.dry_run != self.run_snapshot.dry_run
    }

    pub fn mark_clean(&mut self, cur: RunPrefsSnapshot) {
        self.run_snapshot = cur;
    }
}

/// Pure decision helper for guarding navigation away from Settings when unsaved edits exist.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct DiscardNavigationGuard {
    pending_target: Option<NavTarget>,
}

impl DiscardNavigationGuard {
    /// Request navigation to `target`. Returns `Some(target)` if navigation can proceed
    /// immediately (form is clean), or `None` if the discard prompt must be shown first.
    fn request_navigation(&mut self, target: NavTarget, is_dirty: bool) -> Option<NavTarget> {
        if !is_dirty {
            self.pending_target = None;
            Some(target)
        } else {
            self.pending_target = Some(target);
            None
        }
    }

    fn cancel(&mut self) {
        self.pending_target = None;
    }

    fn take_pending(&mut self) -> Option<NavTarget> {
        self.pending_target.take()
    }

    fn has_pending(&self) -> bool {
        self.pending_target.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingPrompt {
    None,
    ConfirmEnableAutoPurge,
    ConfirmDiscardChanges,
}

/// Linear-for-macOS inline Settings view for Nexa (`General`, `Batch Defaults`, `Legal & Support`).
pub struct SettingsView {
    services: AppServices,
    updater: Entity<UpdaterController>,
    lang: Language,
    active_tab: SettingsTab,

    // General & Batch Defaults state
    delay_input: Entity<InputState>,
    limit_input: Entity<InputState>,
    dry_run: bool,
    check_updates: bool,
    auto_purge: bool,
    selected_language: Language,
    selected_theme: ThemePreference,
    selected_ui_zoom: f32,

    // Dirty tracking & discard guard (Batch Defaults)
    tracker: PreferencesDirtyTracker,
    discard_guard: DiscardNavigationGuard,
    pending_prompt: PendingPrompt,
    _subs: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl SettingsView {
    pub fn new(
        services: AppServices,
        updater: Entity<UpdaterController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_ui = services
            .ui_settings
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();
        let lang = initial_ui.language;

        let delay_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("1.0");
            st.set_value(
                format!("{:.1}", initial_ui.batch_defaults.delay),
                window,
                cx,
            );
            st
        });
        let limit_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("0");
            st.set_value(initial_ui.batch_defaults.limit.to_string(), window, cx);
            st
        });

        let sub_delay = cx.subscribe_in(&delay_input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let sub_limit = cx.subscribe_in(&limit_input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let obs_updater = cx.observe(&updater, |_, _, cx| cx.notify());

        let run_snapshot = RunPrefsSnapshot::from(&initial_ui);

        Self {
            services,
            updater,
            lang,
            active_tab: SettingsTab::General,
            delay_input,
            limit_input,
            dry_run: initial_ui.batch_defaults.dry_run,
            check_updates: initial_ui.check_updates,
            auto_purge: initial_ui.auto_purge,
            selected_language: initial_ui.language,
            selected_theme: initial_ui.theme,
            selected_ui_zoom: clamp_ui_zoom(initial_ui.ui_zoom),
            tracker: PreferencesDirtyTracker { run_snapshot },
            discard_guard: DiscardNavigationGuard::default(),
            pending_prompt: PendingPrompt::None,
            _subs: vec![sub_delay, sub_limit, obs_updater],
        }
    }

    pub fn set_language(&mut self, lang: Language, cx: &mut Context<Self>) {
        if self.lang != lang {
            self.lang = lang;
        }
        self.selected_language = lang;
        cx.notify();
    }

    /// Keep Settings UI zoom synchronized with external shortcuts/menu changes.
    pub fn sync_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        self.selected_ui_zoom = clamp_ui_zoom(zoom);
        cx.notify();
    }

    /// Re-read `ui_settings` so external theme/language toggles stay in sync.
    /// Pending Batch Defaults edits are preserved while dirty.
    pub fn sync_from_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let latest = self
            .services
            .ui_settings
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();
        self.check_updates = latest.check_updates;
        self.auto_purge = latest.auto_purge;
        self.selected_language = latest.language;
        self.selected_theme = latest.theme;
        self.selected_ui_zoom = clamp_ui_zoom(latest.ui_zoom);
        self.lang = latest.language;

        if !self.is_dirty(cx) {
            let snap = RunPrefsSnapshot::from(&latest);
            self.apply_run_snapshot_to_widgets(&snap, window, cx);
            self.tracker.run_snapshot = snap;
        }
        cx.notify();
    }

    pub fn active_tab(&self) -> SettingsTab {
        self.active_tab
    }

    pub fn active_tab_label(&self) -> &'static str {
        tab_label(self.lang, self.active_tab)
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        let cur_run = self.current_run_snapshot(cx);
        self.tracker.is_dirty(&cur_run)
    }

    pub fn prompt_discard_for(&mut self, target: NavTarget, cx: &mut Context<Self>) {
        let dirty = self.is_dirty(cx);
        if let Some(immediate) = self.discard_guard.request_navigation(target, dirty) {
            self.pending_prompt = PendingPrompt::None;
            cx.emit(SettingsEvent::DiscardAndNavigate(immediate));
        } else {
            self.pending_prompt = PendingPrompt::ConfirmDiscardChanges;
            cx.notify();
        }
    }

    fn apply_run_snapshot_to_widgets(
        &mut self,
        snap: &RunPrefsSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delay_input.update(cx, |st, cx| {
            st.set_value(format!("{:.1}", snap.delay), window, cx);
        });
        self.limit_input.update(cx, |st, cx| {
            st.set_value(snap.limit.to_string(), window, cx);
        });
        self.dry_run = snap.dry_run;
    }

    fn current_run_snapshot(&self, cx: &App) -> RunPrefsSnapshot {
        let delay = self
            .delay_input
            .read(cx)
            .value()
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.2, 10.0))
            .unwrap_or(self.tracker.run_snapshot.delay);
        let limit = self
            .limit_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok()
            .map(|v| v.min(1_000_000))
            .unwrap_or(self.tracker.run_snapshot.limit);

        RunPrefsSnapshot {
            delay,
            limit,
            dry_run: self.dry_run,
        }
    }

    fn apply_general_change(
        &mut self,
        lang_changed: bool,
        theme_changed: bool,
        zoom_changed: bool,
        cx: &mut Context<Self>,
    ) {
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.check_updates = self.check_updates;
            ui.auto_purge = self.auto_purge;
            ui.language = self.selected_language;
            ui.theme = self.selected_theme;
            ui.ui_zoom = clamp_ui_zoom(self.selected_ui_zoom);
            if let Err(err) = ui.save(&self.services.settings) {
                tracing::warn!(error = %err, "failed to save ui-settings.json from Settings");
            }
        }
        if lang_changed {
            self.lang = self.selected_language;
        }
        cx.emit(SettingsEvent::Applied {
            lang_changed,
            theme_changed,
            zoom_changed,
        });
        cx.notify();
    }

    fn apply_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let cur_run = self.current_run_snapshot(cx);
        if !self.tracker.is_dirty(&cur_run) {
            return true;
        }

        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.batch_defaults.delay = cur_run.delay;
            ui.batch_defaults.limit = cur_run.limit;
            ui.batch_defaults.dry_run = cur_run.dry_run;
            if let Err(err) = ui.save(&self.services.settings) {
                tracing::warn!(error = %err, "failed to save ui-settings.json from Settings");
            }
        }

        self.tracker.mark_clean(cur_run);
        self.pending_prompt = PendingPrompt::None;
        window.push_notification(
            Notification::success(tr(self.lang, TextKey::MsgPrefsApplied)),
            cx,
        );
        cx.emit(SettingsEvent::Applied {
            lang_changed: false,
            theme_changed: false,
            zoom_changed: false,
        });
        cx.notify();
        true
    }

    fn discard_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let run_snap = self.tracker.run_snapshot.clone();
        self.apply_run_snapshot_to_widgets(&run_snap, window, cx);
        self.pending_prompt = PendingPrompt::None;
        cx.notify();
    }

    fn restore_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_prompt = PendingPrompt::None;
        match self.active_tab {
            SettingsTab::General => {
                let defaults = UiSettings::default();
                let theme_changed = self.selected_theme != defaults.theme;
                let zoom_changed = (self.selected_ui_zoom - DEFAULT_UI_ZOOM).abs() > 1e-4;
                self.check_updates = defaults.check_updates;
                self.auto_purge = defaults.auto_purge;
                self.selected_theme = defaults.theme;
                self.selected_ui_zoom = DEFAULT_UI_ZOOM;
                // Language is intentionally preserved on Restore defaults.
                self.apply_general_change(false, theme_changed, zoom_changed, cx);
                window.push_notification(
                    Notification::info(tr(self.lang, TextKey::MsgPrefsApplied)),
                    cx,
                );
            }
            SettingsTab::BatchDefaults => {
                let defaults = UiSettings::default();
                self.delay_input.update(cx, |st, cx| {
                    st.set_value(format!("{:.1}", defaults.batch_defaults.delay), window, cx);
                });
                self.limit_input.update(cx, |st, cx| {
                    st.set_value(defaults.batch_defaults.limit.to_string(), window, cx);
                });
                self.dry_run = defaults.batch_defaults.dry_run;
                cx.notify();
            }
            SettingsTab::LegalSupport => {}
        }
    }

    fn render_general_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let update_status_row = self.render_update_status_row(cx);
        let theme = cx.theme();
        let lang = self.lang;
        let days = self.services.settings.output_retention_days;
        let recessed = recessed_bg(theme);
        let border = theme.border;

        let theme_desc = tr(lang, TextKey::SettingsThemeDesc);
        let reports_title = tr(lang, TextKey::SettingsReportsTitle);
        let reports_desc = tr(lang, TextKey::SettingsReportsDesc);

        let theme_control = {
            let selected_theme_ix = match self.selected_theme {
                ThemePreference::System => 0,
                ThemePreference::Light => 1,
                ThemePreference::Dark => 2,
            };
            TabBar::new("settings-theme-tabs")
                .segmented()
                .with_size(Size::Small)
                .selected_index(selected_theme_ix)
                .on_click(cx.listener(|this, idx: &usize, _window, cx| {
                    let next = match *idx {
                        0 => ThemePreference::System,
                        1 => ThemePreference::Light,
                        _ => ThemePreference::Dark,
                    };
                    if this.selected_theme != next {
                        this.selected_theme = next;
                        this.apply_general_change(false, true, false, cx);
                    }
                }))
                .child(Tab::new().label(tr(lang, TextKey::ThemeSystem)))
                .child(Tab::new().label(tr(lang, TextKey::ThemeLight)))
                .child(Tab::new().label(tr(lang, TextKey::ThemeDark)))
        };

        let lang_control = {
            let selected_lang_ix = match self.selected_language {
                Language::Vi => 0,
                Language::En => 1,
            };
            TabBar::new("settings-lang-tabs")
                .segmented()
                .with_size(Size::Small)
                .selected_index(selected_lang_ix)
                .on_click(cx.listener(|this, idx: &usize, _window, cx| {
                    let next = match *idx {
                        0 => Language::Vi,
                        _ => Language::En,
                    };
                    if this.selected_language != next {
                        this.selected_language = next;
                        this.apply_general_change(true, false, false, cx);
                    }
                }))
                .child(Tab::new().label("Tiếng Việt"))
                .child(Tab::new().label("English"))
        };

        let zoom_control = {
            let zoom_pct = (self.selected_ui_zoom * 100.0).round() as i32;
            let at_min = self.selected_ui_zoom <= MIN_UI_ZOOM + 1e-4;
            let at_max = self.selected_ui_zoom >= MAX_UI_ZOOM - 1e-4;
            let at_default = (self.selected_ui_zoom - DEFAULT_UI_ZOOM).abs() <= 1e-4;

            h_flex()
                .items_center()
                .gap_1()
                .child(
                    Button::new("settings-zoom-out")
                        .secondary()
                        .compact()
                        .small()
                        .icon(IconName::Minus)
                        .accessibility_label(tr(lang, TextKey::MenuZoomOut))
                        .tooltip(tr(lang, TextKey::MenuZoomOut))
                        .disabled(at_min)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = step_ui_zoom_out(this.selected_ui_zoom);
                            if (next - this.selected_ui_zoom).abs() > 1e-4 {
                                this.selected_ui_zoom = next;
                                this.apply_general_change(false, false, true, cx);
                            }
                        })),
                )
                .child(
                    Button::new("settings-zoom-reset")
                        .secondary()
                        .compact()
                        .small()
                        .label(format!("{zoom_pct}%"))
                        .tooltip(tr(lang, TextKey::BtnZoomReset))
                        .disabled(at_default)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if (DEFAULT_UI_ZOOM - this.selected_ui_zoom).abs() > 1e-4 {
                                this.selected_ui_zoom = DEFAULT_UI_ZOOM;
                                this.apply_general_change(false, false, true, cx);
                            }
                        })),
                )
                .child(
                    Button::new("settings-zoom-in")
                        .secondary()
                        .compact()
                        .small()
                        .icon(IconName::Plus)
                        .accessibility_label(tr(lang, TextKey::MenuZoomIn))
                        .tooltip(tr(lang, TextKey::MenuZoomIn))
                        .disabled(at_max)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = step_ui_zoom_in(this.selected_ui_zoom);
                            if (next - this.selected_ui_zoom).abs() > 1e-4 {
                                this.selected_ui_zoom = next;
                                this.apply_general_change(false, false, true, cx);
                            }
                        })),
                )
        };

        let radius_lg = theme.radius_tokens().lg;
        let radius_md = theme.radius_tokens().md;

        v_flex()
            .gap_5()
            // Group 1: Appearance & Language
            .child(
                v_flex()
                    .gap_2()
                    .child(section_heading(
                        tr(lang, TextKey::GrpAppearance),
                        theme.muted_foreground,
                    ))
                    .child(
                        v_flex()
                            .rounded(radius_lg)
                            .border_1()
                            .border_color(border)
                            .bg(recessed)
                            .child(setting_row(
                                tr(lang, TextKey::LblTheme),
                                theme_desc,
                                true,
                                theme.foreground,
                                theme.muted_foreground,
                                border,
                                theme_control,
                            ))
                            .child(setting_row(
                                tr(lang, TextKey::LblLanguage).trim_end_matches(':'),
                                tr(lang, TextKey::TipLanguage),
                                true,
                                theme.foreground,
                                theme.muted_foreground,
                                border,
                                lang_control,
                            ))
                            .child(setting_row(
                                tr(lang, TextKey::LblUiZoom),
                                tr(lang, TextKey::TipUiZoom),
                                false,
                                theme.foreground,
                                theme.muted_foreground,
                                border,
                                zoom_control,
                            )),
                    ),
            )
            // Group 2: Application & Maintenance
            .child(
                v_flex()
                    .gap_2()
                    .child(section_heading(
                        tr(lang, TextKey::GrpMaintenance),
                        theme.muted_foreground,
                    ))
                    .child(
                        v_flex()
                            .rounded(radius_lg)
                            .border_1()
                            .border_color(border)
                            .bg(recessed)
                            .child(setting_row(
                                tr(lang, TextKey::ChkCheckUpdates),
                                tr(lang, TextKey::TipCheckUpdates),
                                true,
                                theme.foreground,
                                theme.muted_foreground,
                                border,
                                Switch::new("settings-check-updates")
                                    .checked(self.check_updates)
                                    .accessibility_label(tr(lang, TextKey::ChkCheckUpdates))
                                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                        if this.check_updates != *checked {
                                            this.check_updates = *checked;
                                            this.apply_general_change(false, false, false, cx);
                                        }
                                    })),
                            ))
                            .child(update_status_row)
                            .child(setting_row(
                                tr(lang, TextKey::ChkAutoPurge),
                                tr(lang, TextKey::TipAutoPurge),
                                true,
                                theme.foreground,
                                theme.muted_foreground,
                                border,
                                Switch::new("settings-auto-purge")
                                    .checked(self.auto_purge)
                                    .accessibility_label(tr(lang, TextKey::ChkAutoPurge))
                                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                        if *checked && !this.auto_purge {
                                            // Require explicit confirmation defaulting to No.
                                            this.pending_prompt =
                                                PendingPrompt::ConfirmEnableAutoPurge;
                                            cx.notify();
                                        } else {
                                            let changed = this.auto_purge;
                                            this.auto_purge = false;
                                            if this.pending_prompt
                                                == PendingPrompt::ConfirmEnableAutoPurge
                                            {
                                                this.pending_prompt = PendingPrompt::None;
                                            }
                                            if changed {
                                                this.apply_general_change(false, false, false, cx);
                                            } else {
                                                cx.notify();
                                            }
                                        }
                                    })),
                            ))
                            .when(
                                self.pending_prompt == PendingPrompt::ConfirmEnableAutoPurge,
                                |this| {
                                    let confirm_msg = match lang {
                                        Language::Vi => format!(
                                            "Khi bật, mỗi lần khởi động sẽ xoá vĩnh viễn các thư mục báo cáo cũ hơn {days} ngày và không thể khôi phục. Bật?"
                                        ),
                                        Language::En => format!(
                                            "When enabled, each launch permanently deletes report folders older than {days} days and cannot be undone. Enable?"
                                        ),
                                    };
                                    this.child(
                                        v_flex()
                                            .mx_3p5()
                                            .my_2p5()
                                            .p_3()
                                            .gap_2()
                                            .rounded(radius_md)
                                            .border_1()
                                            .border_color(theme.warning.alpha(0.45))
                                            .bg(theme.popover)
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        Icon::new(IconName::TriangleAlert)
                                                            .with_size(Size::XSmall)
                                                            .text_color(theme.warning),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(theme.warning)
                                                            .child(tr(
                                                                lang,
                                                                TextKey::DlgAutoPurgeEnableTitle,
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .line_height(relative(1.5))
                                                    .text_color(theme.foreground)
                                                    .child(confirm_msg),
                                            )
                                            .child(
                                                h_flex()
                                                    .justify_end()
                                                    .gap_2()
                                                    .child(
                                                        Button::new("settings-autopurge-no")
                                                            .secondary()
                                                            .compact()
                                                            .small()
                                                            .label(tr(lang, TextKey::BtnCancel))
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.auto_purge = false;
                                                                    this.pending_prompt =
                                                                        PendingPrompt::None;
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("settings-autopurge-yes")
                                                            .danger()
                                                            .compact()
                                                            .small()
                                                            .label(tr(
                                                                lang,
                                                                TextKey::BtnEnableAutoPurge,
                                                            ))
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    let changed = !this.auto_purge;
                                                                    this.auto_purge = true;
                                                                    this.pending_prompt =
                                                                        PendingPrompt::None;
                                                                    if changed {
                                                                        this.apply_general_change(
                                                                            false, false, false,
                                                                            cx,
                                                                        );
                                                                    } else {
                                                                        cx.notify();
                                                                    }
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    )
                                },
                            )
                            .child(setting_row(
                                reports_title,
                                reports_desc,
                                false,
                                theme.foreground,
                                theme.muted_foreground,
                                border,
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("settings-open-reports")
                                            .secondary()
                                            .compact()
                                            .small()
                                            .icon(IconName::FolderOpen)
                                            .label(tr(lang, TextKey::BtnOpenReportsFolder))
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.emit(SettingsEvent::OpenReportsRoot);
                                            })),
                                    )
                                    .child(
                                        Button::new("settings-purge-reports")
                                            .secondary()
                                            .compact()
                                            .small()
                                            .icon(IconName::Trash)
                                            .label(tr(lang, TextKey::BtnPurgeOldReports))
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.emit(SettingsEvent::PurgeOldReports);
                                            })),
                                    ),
                            )),
                    ),
            )
    }

    fn render_update_status_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let current_version = nexa_platform::crate_version();
        let title = format!("Nexa v{current_version}");
        let state = self.updater.read(cx).state().clone();
        let can_retry = self.updater.read(cx).can_retry_download();

        let status_desc = match &state {
            UpdateState::Idle => match lang {
                Language::Vi => "Kiểm tra bản phát hành mới trên GitHub.".to_string(),
                Language::En => "Check GitHub Releases for a newer version.".to_string(),
            },
            UpdateState::Checking { .. } => tr(lang, TextKey::UpdateChecking).to_string(),
            UpdateState::UpToDate { .. } => tr(lang, TextKey::UpdateUpToDate).to_string(),
            UpdateState::CheckFailed => tr(lang, TextKey::UpdateCheckFailed).to_string(),
            UpdateState::AvailableLink { version, .. }
            | UpdateState::AvailableDownload { version, .. } => format!(
                "{} · {}",
                tr(lang, TextKey::UpdateAvailableShort),
                format_version_tag(version)
            ),
            UpdateState::Downloading { version, pct, .. } => format!(
                "{} {} ({pct}%)",
                tr(lang, TextKey::UpdateDownloadingShort),
                format_version_tag(version)
            ),
            UpdateState::ReadyToInstall { version, .. } => format!(
                "{} · {}",
                tr(lang, TextKey::UpdateReadyShort),
                format_version_tag(version)
            ),
            UpdateState::DownloadFailed { verify_error, .. } => tr(
                lang,
                if *verify_error {
                    TextKey::UpdateVerifyFailed
                } else {
                    TextKey::UpdateDownloadFailed
                },
            )
            .to_string(),
        };

        let action_btn = match state {
            UpdateState::Idle | UpdateState::UpToDate { .. } => {
                Button::new("settings-check-updates-now")
                    .secondary()
                    .compact()
                    .small()
                    .icon(IconName::RefreshCw)
                    .label(tr(lang, TextKey::UpdateCheckNow))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(SettingsEvent::CheckForUpdates);
                    }))
            }
            UpdateState::Checking { .. } => Button::new("settings-check-updates-now")
                .secondary()
                .compact()
                .small()
                .icon(IconName::RefreshCw)
                .label(tr(lang, TextKey::UpdateChecking))
                .disabled(true),
            UpdateState::CheckFailed => Button::new("settings-check-updates-retry")
                .secondary()
                .compact()
                .small()
                .icon(IconName::RefreshCw)
                .label(tr(lang, TextKey::UpdateRetry))
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.emit(SettingsEvent::CheckForUpdates);
                })),
            UpdateState::AvailableDownload {
                version,
                asset,
                html_url,
                notes,
            } => Button::new("settings-update-download")
                .primary()
                .compact()
                .small()
                .icon(IconName::Download)
                .label(tr(lang, TextKey::UpdateLink))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.updater.update(cx, |u, cx| {
                        u.start_download(
                            version.clone(),
                            asset.clone(),
                            html_url.clone(),
                            notes.clone(),
                            cx,
                        );
                    });
                })),
            UpdateState::AvailableLink { .. } => Button::new("settings-update-details")
                .primary()
                .compact()
                .small()
                .icon(IconName::Info)
                .label(tr(lang, TextKey::UpdateDetailsBtn))
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.emit(SettingsEvent::OpenUpdateDetails);
                })),
            UpdateState::Downloading { .. } => Button::new("settings-update-cancel")
                .secondary()
                .compact()
                .small()
                .icon(IconName::X)
                .label(tr(lang, TextKey::UpdateCancel))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.updater.update(cx, |u, cx| u.cancel_download(cx));
                })),
            UpdateState::ReadyToInstall { .. } => {
                let label = if cfg!(target_os = "windows") {
                    tr(lang, TextKey::UpdateRestartToUpdate)
                } else {
                    tr(lang, TextKey::UpdateInstallMacAction)
                };
                Button::new("settings-update-install")
                    .primary()
                    .compact()
                    .small()
                    .icon(IconName::RefreshCw)
                    .label(label)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(SettingsEvent::OpenUpdateDetails);
                    }))
            }
            UpdateState::DownloadFailed { .. } => Button::new("settings-update-retry")
                .secondary()
                .compact()
                .small()
                .icon(IconName::RefreshCw)
                .label(tr(lang, TextKey::UpdateRetry))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if can_retry {
                        this.updater.update(cx, |u, cx| {
                            if !u.retry_download(cx) {
                                u.check_for_updates(nexa_platform::crate_version(), true, cx);
                            }
                        });
                    } else {
                        cx.emit(SettingsEvent::CheckForUpdates);
                    }
                })),
        };

        setting_row(
            title,
            status_desc,
            true,
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            action_btn,
        )
    }

    fn render_batch_defaults_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let recessed = recessed_bg(theme);
        let border = theme.border;

        v_flex()
            .gap_2()
            .child(section_heading(
                tr(lang, TextKey::GrpRunDefaults),
                theme.muted_foreground,
            ))
            .child(
                v_flex()
                    .rounded(theme.radius_tokens().lg)
                    .border_1()
                    .border_color(border)
                    .bg(recessed)
                    .child(setting_row(
                        tr(lang, TextKey::LblDelayRows).trim_end_matches(':'),
                        tr(lang, TextKey::TipDelay),
                        true,
                        theme.foreground,
                        theme.muted_foreground,
                        border,
                        div()
                            .w(rems(7.0))
                            .child(Input::new(&self.delay_input).with_size(Size::Small)),
                    ))
                    .child(setting_row(
                        tr(lang, TextKey::LblRowLimit).trim_end_matches(':'),
                        tr(lang, TextKey::TipLimit),
                        true,
                        theme.foreground,
                        theme.muted_foreground,
                        border,
                        div()
                            .w(rems(7.0))
                            .child(Input::new(&self.limit_input).with_size(Size::Small)),
                    ))
                    .child(setting_row(
                        tr(lang, TextKey::ChkDryRunDefault),
                        tr(lang, TextKey::TipDryRun),
                        false,
                        theme.foreground,
                        theme.muted_foreground,
                        border,
                        Switch::new("settings-dry-run")
                            .checked(self.dry_run)
                            .accessibility_label(tr(lang, TextKey::ChkDryRunDefault))
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                this.dry_run = *checked;
                                cx.notify();
                            })),
                    )),
            )
    }

    fn render_legal_support_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let recessed = recessed_bg(theme);
        let border = theme.border;
        let primary = theme.primary;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let version = nexa_platform::crate_version();

        let guide_desc = tr(lang, TextKey::SettingsGuideDesc);
        let guide_btn = tr(lang, TextKey::SettingsBtnOpenGuide);
        let support_desc = tr(lang, TextKey::SettingsSupportDesc);
        let support_btn = tr(lang, TextKey::MenuSupportBundle);
        let legal_desc = tr(lang, TextKey::SettingsLegalDesc);
        let legal_btn = tr(lang, TextKey::SettingsBtnViewDocuments);
        let sponsor_desc = tr(lang, TextKey::SponsorIntro);
        let sponsor_btn = tr(lang, TextKey::MenuSponsor);
        let about_title = format!("{} v{version}", tr(lang, TextKey::AboutTitle));
        let about_btn = tr(lang, TextKey::SettingsBtnVersionInfo);

        let radius_lg = theme.radius_tokens().lg;
        let card = |id: &'static str,
                    icon: IconName,
                    title: String,
                    desc: &'static str,
                    btn_label: &'static str,
                    event: SettingsEvent,
                    cx: &mut Context<Self>| {
            v_flex()
                .flex_1()
                .min_w_64()
                .p_3p5()
                .gap_3()
                .justify_between()
                .rounded(radius_lg)
                .border_1()
                .border_color(border)
                .bg(recessed)
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(Icon::new(icon).with_size(Size::Small).text_color(primary))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child(title),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .line_height(relative(1.5))
                                .text_color(muted_fg)
                                .child(desc),
                        ),
                )
                .child(
                    h_flex().child(
                        Button::new(id)
                            .secondary()
                            .compact()
                            .small()
                            .label(btn_label)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(event.clone());
                            })),
                    ),
                )
        };

        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_stretch()
                    .gap_3()
                    .child(card(
                        "settings-card-guide",
                        IconName::BookOpen,
                        tr(lang, TextKey::MenuUserGuide).to_string(),
                        guide_desc,
                        guide_btn,
                        SettingsEvent::OpenUserGuide,
                        cx,
                    ))
                    .child(card(
                        "settings-card-support",
                        IconName::Download,
                        tr(lang, TextKey::DlgSupportTitle).to_string(),
                        support_desc,
                        support_btn,
                        SettingsEvent::ExportSupportBundle,
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_stretch()
                    .gap_3()
                    .child(card(
                        "settings-card-legal",
                        IconName::ShieldCheck,
                        tr(lang, TextKey::TabLegalSupport).to_string(),
                        legal_desc,
                        legal_btn,
                        SettingsEvent::OpenLegal(0),
                        cx,
                    ))
                    .child(card(
                        "settings-card-sponsor",
                        IconName::Heart,
                        tr(lang, TextKey::SponsorTitle).to_string(),
                        sponsor_desc,
                        sponsor_btn,
                        SettingsEvent::OpenSponsor,
                        cx,
                    )),
            )
            .child(h_flex().items_stretch().child(card(
                "settings-card-about",
                IconName::Info,
                about_title,
                tr(lang, TextKey::AboutDescription),
                about_btn,
                SettingsEvent::OpenAbout,
                cx,
            )))
    }
}

fn tab_label(lang: Language, tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::General => tr(lang, TextKey::TabGeneral),
        SettingsTab::BatchDefaults => tr(lang, TextKey::TabBatchDefaults),
        SettingsTab::LegalSupport => tr(lang, TextKey::TabLegalSupport),
    }
}

fn section_heading(title: &'static str, color: gpui_kit::Hsla) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(title)
}

fn setting_row(
    title: impl Into<String>,
    description: impl Into<String>,
    with_bottom_border: bool,
    fg: gpui_kit::Hsla,
    muted_fg: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    control: impl IntoElement,
) -> impl IntoElement {
    h_flex()
        .items_center()
        .justify_between()
        .gap_4()
        .px_3p5()
        .py_3()
        .when(with_bottom_border, |el| {
            el.border_b_1().border_color(border)
        })
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .line_height(relative(1.45))
                        .text_color(muted_fg)
                        .child(description.into()),
                ),
        )
        .child(div().flex_shrink_0().child(control))
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let dirty = self.is_dirty(cx);
        let has_discard_nav = self.discard_guard.has_pending()
            && self.pending_prompt == PendingPrompt::ConfirmDiscardChanges;

        let active_tab_ix = match self.active_tab {
            SettingsTab::General => 0,
            SettingsTab::BatchDefaults => 1,
            SettingsTab::LegalSupport => 2,
        };
        let tabs = TabBar::new("settings-tabs")
            .underline()
            .with_size(Size::Small)
            .w_full()
            .px_4()
            .selected_index(active_tab_ix)
            .on_click(cx.listener(|this, idx: &usize, _window, cx| {
                let next = match *idx {
                    0 => SettingsTab::General,
                    1 => SettingsTab::BatchDefaults,
                    _ => SettingsTab::LegalSupport,
                };
                if this.active_tab != next {
                    this.active_tab = next;
                    cx.emit(SettingsEvent::TabChanged(next));
                    cx.notify();
                }
            }))
            .child(Tab::new().label(tab_label(lang, SettingsTab::General)))
            .child(Tab::new().label(tab_label(lang, SettingsTab::BatchDefaults)))
            .child(Tab::new().label(tab_label(lang, SettingsTab::LegalSupport)));

        let body_content = match self.active_tab {
            SettingsTab::General => self.render_general_tab(cx).into_any_element(),
            SettingsTab::BatchDefaults => self.render_batch_defaults_tab(cx).into_any_element(),
            SettingsTab::LegalSupport => self.render_legal_support_tab(cx).into_any_element(),
        };

        let show_restore = self.active_tab != SettingsTab::LegalSupport;
        let restore_btn = Button::new("settings-restore-defaults")
            .ghost()
            .compact()
            .small()
            .icon(IconName::RotateCcw)
            .label(tr(lang, TextKey::BtnRestoreDefaults))
            .on_click(cx.listener(|this, _, window, cx| {
                this.restore_active_tab(window, cx);
            }));

        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let radius_full = theme.radius_full();

        v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            // Header Row 1
            .child(
                PageHeader::new(IconName::Settings, tr(lang, TextKey::SettingsTitle))
                    .when(show_restore, |h| h.trailing(restore_btn)),
            )
            // Header Row 2: Underline TabBar (owns its bottom hairline)
            .child(tabs)
            // Scrollable single-column Linear body (centered max-w 42.5rem)
            .child(
                div()
                    .id("settings-body-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(rems(42.5))
                            .mx_auto()
                            .px_6()
                            .py_5()
                            .gap_4()
                            .child(body_content),
                    ),
            )
            // Sticky Bottom Action Bar: Discard-navigation confirmation OR Unsaved-changes bar
            .when(has_discard_nav, |this| {
                let discard_text = tr(lang, TextKey::MsgDiscardChanges).replace('\n', " ");
                this.child(
                    h_flex()
                        .min_h_11()
                        .flex_shrink_0()
                        .px_4()
                        .py_2()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2p5()
                        .border_t_1()
                        .border_color(theme.warning.alpha(0.45))
                        .bg(surface_tint(theme.warning, is_dark))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .with_size(Size::XSmall)
                                        .text_color(theme.warning),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.foreground)
                                        .child(discard_text),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("settings-nav-keep-editing")
                                        .secondary()
                                        .compact()
                                        .small()
                                        .label(tr(lang, TextKey::BtnKeepEditing))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.discard_guard.cancel();
                                            this.pending_prompt = PendingPrompt::None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("settings-nav-discard")
                                        .danger()
                                        .compact()
                                        .small()
                                        .label(tr(lang, TextKey::BtnDiscard))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.discard_edits(window, cx);
                                            if let Some(target) = this.discard_guard.take_pending()
                                            {
                                                cx.emit(SettingsEvent::DiscardAndNavigate(target));
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("settings-nav-save-continue")
                                        .primary()
                                        .compact()
                                        .small()
                                        .label(tr(lang, TextKey::BtnSaveChanges))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if this.apply_changes(window, cx)
                                                && let Some(target) =
                                                    this.discard_guard.take_pending()
                                            {
                                                cx.emit(SettingsEvent::DiscardAndNavigate(target));
                                            }
                                        })),
                                ),
                        ),
                )
            })
            .when(!has_discard_nav && dirty, |this| {
                this.child(
                    h_flex()
                        .min_h_11()
                        .flex_shrink_0()
                        .px_4()
                        .py_2()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .border_t_1()
                        .border_color(theme.border)
                        .bg(recessed_bg(theme))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(div().size_1p5().rounded(radius_full).bg(theme.warning))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.warning)
                                        .child(tr(lang, TextKey::UnsavedChangesBanner)),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("settings-discard-changes")
                                        .secondary()
                                        .compact()
                                        .small()
                                        .label(tr(lang, TextKey::BtnDiscardChanges))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.discard_edits(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("settings-save-changes")
                                        .primary()
                                        .compact()
                                        .small()
                                        .label(tr(lang, TextKey::BtnSaveChanges))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let _ = this.apply_changes(window, cx);
                                        })),
                                ),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_tracker_tracks_batch_default_changes() {
        let base_run = RunPrefsSnapshot::from(&UiSettings::default());
        let mut tracker = PreferencesDirtyTracker {
            run_snapshot: base_run.clone(),
        };

        assert!(!tracker.is_dirty(&base_run));

        // Delay within epsilon stays clean; real delay change marks dirty
        let mut delay_modified = base_run.clone();
        delay_modified.delay = base_run.delay + 1e-7;
        assert!(!tracker.is_dirty(&delay_modified));
        delay_modified.delay = 2.5;
        assert!(tracker.is_dirty(&delay_modified));
        delay_modified.delay = base_run.delay;
        assert!(!tracker.is_dirty(&delay_modified));

        // Limit & dry_run changes mark dirty
        let mut modified_run = base_run.clone();
        modified_run.delay = 2.5;
        modified_run.limit = 50;
        modified_run.dry_run = !base_run.dry_run;
        assert!(tracker.is_dirty(&modified_run));

        // Apply marks clean
        tracker.mark_clean(modified_run.clone());
        assert!(!tracker.is_dirty(&modified_run));
    }

    #[test]
    fn discard_navigation_guard_blocks_only_when_dirty() {
        let mut guard = DiscardNavigationGuard::default();
        assert!(!guard.has_pending());

        // Clean state allows immediate navigation
        let immediate = guard.request_navigation(NavTarget::History, false);
        assert_eq!(immediate, Some(NavTarget::History));
        assert!(!guard.has_pending());

        // Dirty state holds target until confirmed or cancelled
        let blocked = guard.request_navigation(
            NavTarget::Tool {
                tool_id: "hssk".to_string(),
                workflow_id: Some("health-checkup".to_string()),
            },
            true,
        );
        assert_eq!(blocked, None);
        assert!(guard.has_pending());

        // Keep editing cancels pending target
        guard.cancel();
        assert!(!guard.has_pending());
        assert_eq!(guard.take_pending(), None);

        // Confirm discard releases stored target once
        assert_eq!(guard.request_navigation(NavTarget::History, true), None);
        assert_eq!(guard.take_pending(), Some(NavTarget::History));
        assert!(!guard.has_pending());
    }
}
