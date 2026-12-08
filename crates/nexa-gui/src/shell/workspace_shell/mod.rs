use std::collections::BTreeMap;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::notification::Notification;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    ParentElement as _, Styled as _, Subscription, Window, div, relative,
};
use nexa_app::ManagedToolSnapshot;
use nexa_platform::events::Language;
use nexa_platform::maintenance::{find_old_runs, purge_runs};
use nexa_platform::ui_settings::ThemePreference;
use serde_json::{Map, Value, json};

use crate::i18n::{TextKey, tr};
use crate::shared::components::{ErrorBannerKind, WorkspaceTabState};
use crate::shared::dialogs::{
    about::open_about_dialog, legal::open_legal_dialog, sponsor::open_sponsor_dialog,
    support::open_support_dialog,
};
use crate::shared::theme::dialog_width;
use crate::shell::controllers::{HistoryController, UpdaterController, UpdaterEvent};
use crate::shell::guide_view::{GuideEvent, GuideTab, GuideView};
use crate::shell::history_view::{HistoryView, HistoryViewEvent};
use crate::shell::root::{AppServices, QuitGuardWorkspace};
use crate::shell::settings_view::{SettingsEvent, SettingsView};
use crate::shell::tool_manager_view::{ToolManagerEvent, ToolManagerView};
use crate::shell::update_widget::open_update_details_dialog;
use crate::tools::{GuiToolInstance, HistoryArtifactRequest, NavTarget};

mod navigation;
mod render;
mod status_bar;
#[cfg(test)]
mod tests;

use status_bar::next_theme;

#[derive(Debug, Clone)]
pub enum WorkspaceEvent {
    LanguageChanged(Language),
    ThemeChanged(ThemePreference),
}

#[derive(Clone)]
pub(super) enum ShellNoticeAction {
    EnableToolAndLoadHistory(HistoryArtifactRequest),
}

/// Tool-agnostic main workspace shell hosting lazy-mounted [`GuiToolInstance`]s alongside
/// cross-tool History, Settings, Guide, and Tool Manager views.
pub struct WorkspaceShellView {
    pub(super) lang: Language,
    pub(super) services: AppServices,
    pub(super) focus_handle: FocusHandle,
    pub(super) nav_target: NavTarget,
    pub(super) tab_state: WorkspaceTabState<NavTarget>,
    pub(super) sidebar_collapsed: bool,

    pub(super) mounted_tools: BTreeMap<&'static str, Box<dyn GuiToolInstance>>,
    pub(super) tool_snapshots: Vec<ManagedToolSnapshot>,
    pub(super) snapshot_gen: u64,
    pub(super) purge_in_flight: bool,
    pub(super) updater: Entity<UpdaterController>,
    pub(super) history_ctrl: Entity<HistoryController>,
    pub(super) tool_manager_view: Entity<ToolManagerView>,
    pub(super) history_view: Entity<HistoryView>,
    pub(super) settings_view: Entity<SettingsView>,
    pub(super) guide_view: Entity<GuideView>,

    pub(super) shell_notice: Option<(ErrorBannerKind, String, Option<ShellNoticeAction>)>,

    _subs: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for WorkspaceShellView {}

impl Drop for WorkspaceShellView {
    fn drop(&mut self) {
        // Controllers cancel their own background tasks on drop.
    }
}

impl Focusable for WorkspaceShellView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WorkspaceShellView {
    pub fn new(
        lang: Language,
        services: AppServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_ui = services
            .ui_settings
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();

        let (tool_snapshots, enabled_ids) = match services.tool_manager().list_snapshots(lang) {
            Ok(snaps) => {
                let enabled = snaps.iter().filter(|s| s.enabled).map(|s| s.id()).collect();
                (snaps, enabled)
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "failed to load tool preferences; falling back to all GUI tools"
                );
                (Vec::new(), services.gui_tools.tool_ids())
            }
        };

        let updater = cx
            .new(|_| UpdaterController::new(services.settings.clone(), services.tokio_rt.clone()));
        let history_ctrl = cx.new(|_| {
            HistoryController::new(
                services.history_service().clone(),
                services.tokio_rt.clone(),
            )
        });
        let tool_manager_view =
            cx.new(|cx| ToolManagerView::new(lang, tool_snapshots.clone(), window, cx));
        let history_view = cx.new(|cx| {
            HistoryView::new(
                lang,
                services.registry().clone(),
                history_ctrl.clone(),
                window,
                cx,
            )
        });
        let settings_view =
            cx.new(|cx| SettingsView::new(services.clone(), updater.clone(), window, cx));
        let guide_view = cx.new(|cx| GuideView::new(lang, services.registry().clone(), cx));

        let initial_target = Self::resolve_initial_target(
            &services,
            &enabled_ids,
            initial_ui.last_tool_id.as_deref(),
            initial_ui.last_workflow_id.as_deref(),
            lang,
        );

        let tab_state =
            WorkspaceTabState::new(vec![initial_target.clone()], initial_target.clone());

        let obs_updater = cx.observe(&updater, |_, _, cx| cx.notify());
        let obs_tool_manager = cx.observe(&tool_manager_view, |_, _, cx| cx.notify());
        let obs_settings = cx.observe(&settings_view, |_, _, cx| cx.notify());
        let obs_guide = cx.observe(&guide_view, |_, _, cx| cx.notify());
        let obs_theme = cx.observe_global::<gpui_kit::component::Theme>(|this, cx| {
            let zoom = this.services.current_ui_zoom();
            this.settings_view.update(cx, |s, cx| s.sync_zoom(zoom, cx));
        });

        let sub_tool_manager = cx.subscribe_in(
            &tool_manager_view,
            window,
            |this, _, ev: &ToolManagerEvent, window, cx| {
                this.handle_tool_manager_event(ev.clone(), window, cx);
            },
        );

        let sub_history = cx.subscribe_in(
            &history_view,
            window,
            |this, _, ev: &HistoryViewEvent, window, cx| match ev {
                HistoryViewEvent::LoadFailedRows(req) => {
                    this.handle_history_artifact_request(req.clone(), window, cx);
                }
            },
        );

        let sub_guide = cx.subscribe(&guide_view, |_, _, ev: &GuideEvent, cx| match ev {
            GuideEvent::TabChanged => cx.notify(),
        });

        let sub_updater = cx.subscribe_in(
            &updater,
            window,
            |this, _, ev: &UpdaterEvent, window, cx| match ev {
                UpdaterEvent::DownloadCompleted(path) => {
                    this.handle_downloaded_update(path.clone(), window, cx);
                }
                UpdaterEvent::CheckCompleted { manual: true } => {
                    this.handle_manual_update_check_completed(window, cx);
                }
                UpdaterEvent::CheckCompleted { manual: false } | UpdaterEvent::StateChanged => {}
            },
        );

        let sub_settings = cx.subscribe_in(
            &settings_view,
            window,
            |this, _, ev: &SettingsEvent, window, cx| match ev {
                SettingsEvent::Applied {
                    lang_changed,
                    theme_changed,
                    zoom_changed,
                } => {
                    let ui_snapshot = this.services.ui_settings.lock().ok().map(|ui| ui.clone());
                    if let Some(ui) = ui_snapshot {
                        for inst in this.mounted_tools.values_mut() {
                            inst.apply_preferences_snapshot(&ui, window, cx);
                        }
                        if *lang_changed {
                            this.set_language_live(ui.language, window, cx);
                        }
                        if *theme_changed {
                            cx.emit(WorkspaceEvent::ThemeChanged(ui.theme));
                        }
                        if *zoom_changed {
                            this.services.set_ui_zoom(ui.ui_zoom, cx);
                        }
                    }
                    cx.notify();
                }
                SettingsEvent::TabChanged(_) => {
                    cx.notify();
                }
                SettingsEvent::OpenReportsRoot => {
                    this.open_reports_root(cx);
                }
                SettingsEvent::PurgeOldReports => {
                    this.purge_old_reports_prompt(window, cx);
                }
                SettingsEvent::ExportSupportBundle => {
                    this.open_support_bundle(window, cx);
                }
                SettingsEvent::OpenUserGuide => {
                    this.open_guide_tab(GuideTab::Core, window, cx);
                }
                SettingsEvent::OpenLegal(tab) => {
                    open_legal_dialog(this.lang, *tab, window, cx);
                }
                SettingsEvent::OpenSponsor => {
                    open_sponsor_dialog(this.lang, window, cx);
                }
                SettingsEvent::OpenAbout => {
                    open_about_dialog(this.lang, window, cx);
                }
                SettingsEvent::CheckForUpdates => {
                    this.trigger_manual_update_check(window, cx);
                }
                SettingsEvent::OpenUpdateDetails => {
                    open_update_details_dialog(
                        this.lang,
                        this.updater.clone(),
                        cx.entity().downgrade(),
                        window,
                        cx,
                    );
                }
                SettingsEvent::DiscardAndNavigate(target) => {
                    this.force_navigate(target.clone(), window, cx);
                }
            },
        );

        let mut view = Self {
            lang,
            services,
            focus_handle: cx.focus_handle(),
            nav_target: initial_target.clone(),
            tab_state,
            sidebar_collapsed: initial_ui.sidebar_collapsed,
            mounted_tools: BTreeMap::new(),
            tool_snapshots,
            snapshot_gen: 0,
            purge_in_flight: false,
            updater,
            history_ctrl,
            tool_manager_view,
            history_view,
            settings_view,
            guide_view,
            shell_notice: None,
            _subs: vec![
                obs_updater,
                obs_tool_manager,
                obs_settings,
                obs_guide,
                obs_theme,
                sub_tool_manager,
                sub_history,
                sub_updater,
                sub_settings,
                sub_guide,
            ],
        };

        // Lazily mount only the initial active tool (if any).
        if let NavTarget::Tool { ref tool_id, .. } = initial_target {
            let tid = tool_id.clone();
            if let Some(key) = view.ensure_tool_mounted(&tid, window, cx)
                && let Some(inst) = view.mounted_tools.get_mut(key)
            {
                inst.activate_target(&initial_target, window, cx);
            }
        }

        view.focus_handle.focus(window, cx);
        if initial_ui.auto_purge {
            view.run_auto_purge_on_launch(window, cx);
        }
        if initial_ui.check_updates {
            view.updater.update(cx, |u, cx| {
                u.check_for_updates(nexa_platform::crate_version(), false, cx);
            });
        }
        view
    }

    /// Returns `true` if ANY mounted [`GuiToolInstance`] or [`UpdaterController`] is currently busy.
    pub fn is_busy(&self, cx: &App) -> bool {
        let dl_active = self.updater.read(cx).is_downloading();
        dl_active || self.mounted_tools.values().any(|inst| inst.is_busy(cx))
    }

    pub(crate) fn show_shell_warning(&mut self, msg: String, cx: &mut Context<Self>) {
        self.shell_notice = Some((ErrorBannerKind::Warning, msg, None));
        cx.notify();
    }

    pub(crate) fn show_shell_error(&mut self, msg: String, cx: &mut Context<Self>) {
        self.shell_notice = Some((ErrorBannerKind::Error, msg, None));
        cx.notify();
    }

    /// Persist shell layout + active target + all mounted tool state before exiting.
    pub fn persist_state(&self, cx: &App) {
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.sidebar_collapsed = self.sidebar_collapsed;
            if let NavTarget::Tool {
                ref tool_id,
                ref workflow_id,
            } = self.nav_target
            {
                ui.last_tool_id = Some(tool_id.clone());
                ui.last_workflow_id = workflow_id.clone();
            }
        }
        self.services.save_ui_settings();
        for inst in self.mounted_tools.values() {
            inst.persist_state(cx);
        }
    }

    /// Cancel all active tool jobs and updater tasks when the user tries to close mid-run.
    pub fn cancel_all_for_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for inst in self.mounted_tools.values_mut() {
            inst.stop_all(cx);
        }
        self.updater.update(cx, |u, _| u.cancel_all());
        let lang = self.lang;
        let msg = tr(lang, TextKey::MsgStillStopping).to_string();
        self.shell_notice = Some((ErrorBannerKind::Warning, msg.clone(), None));
        if !window.has_active_dialog(cx) {
            window.open_dialog(cx, move |dialog, window, _cx| {
                dialog
                    .title(tr(lang, TextKey::DlgStillStopping))
                    .width(dialog_width(420.0, window))
                    .centered()
                    .child(
                        div()
                            .text_sm()
                            .line_height(relative(1.45))
                            .child(msg.clone()),
                    )
                    .footer(
                        DialogFooter::new().child(
                            Button::new("close-guard-ok")
                                .primary()
                                .label(tr(lang, TextKey::BtnOk))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        ),
                    )
            });
        }
        cx.notify();
    }

    pub(super) fn set_language_live(
        &mut self,
        new_lang: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.lang != new_lang {
            self.lang = new_lang;
            for inst in self.mounted_tools.values_mut() {
                inst.set_language(new_lang, window, cx);
            }
            self.tool_manager_view
                .update(cx, |v, cx| v.set_language(new_lang, window, cx));
            self.history_view
                .update(cx, |h, cx| h.set_language(new_lang, window, cx));
            self.settings_view
                .update(cx, |s, cx| s.set_language(new_lang, cx));
            self.guide_view
                .update(cx, |g, cx| g.set_language(new_lang, cx));
            self.refresh_tool_snapshots_async(cx);
            cx.emit(WorkspaceEvent::LanguageChanged(new_lang));
            cx.notify();
        }
    }

    pub(super) fn toggle_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.lang.toggled();
        self.set_language_live(next, window, cx);
    }

    pub(super) fn cycle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = next_theme(self.services.current_theme());
        cx.emit(WorkspaceEvent::ThemeChanged(next));
        self.settings_view
            .update(cx, |s, cx| s.sync_from_settings(window, cx));
        cx.notify();
    }

    fn run_auto_purge_on_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(base) = self.services.settings.output_dir() else {
            return;
        };
        let days = self.services.settings.output_retention_days;
        cx.spawn_in(window, async move |this, cx| {
            let removed = cx
                .background_executor()
                .spawn(async move {
                    let old = find_old_runs(&base, days, None);
                    if old.is_empty() { 0 } else { purge_runs(&old) }
                })
                .await;
            if removed > 0 {
                let _ = this.update_in(cx, |view, window, cx| {
                    view.history_ctrl.update(cx, |h, cx| h.refresh(cx));
                    let msg = match view.lang {
                        Language::Vi => {
                            format!("Đã xoá {removed} thư mục báo cáo cũ khi khởi động.")
                        }
                        Language::En => {
                            format!("Removed {removed} old report folder(s) on launch.")
                        }
                    };
                    window.push_notification(Notification::info(msg), cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn open_reports_root(&mut self, cx: &mut Context<Self>) {
        match self.services.settings.output_dir() {
            Ok(dir) => {
                let _ = std::fs::create_dir_all(&dir);
                let _ = open::that_detached(&dir);
            }
            Err(err) => {
                self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
                cx.notify();
            }
        }
    }

    pub(super) fn purge_old_reports_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || self.purge_in_flight {
            return;
        }
        let Ok(base) = self.services.settings.output_dir() else {
            return;
        };
        let days = self.services.settings.output_retention_days;
        self.purge_in_flight = true;

        cx.spawn_in(window, async move |this, cx| {
            let old = cx
                .background_executor()
                .spawn(async move { find_old_runs(&base, days, None) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.purge_in_flight = false;
                if old.is_empty() {
                    let msg = match view.lang {
                        Language::Vi => {
                            format!("Không có thư mục báo cáo nào cũ hơn {days} ngày.")
                        }
                        Language::En => format!("No report folders are older than {days} days."),
                    };
                    window.push_notification(Notification::info(msg), cx);
                    return;
                }
                if window.has_active_dialog(cx) {
                    return;
                }
                view.open_purge_confirm_dialog(old, days, window, cx);
            });
        })
        .detach();
    }

    fn open_purge_confirm_dialog(
        &mut self,
        old: Vec<std::path::PathBuf>,
        days: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = old.len();
        let lang = self.lang;
        let prompt = match lang {
            Language::Vi => format!(
                "Xoá {count} thư mục báo cáo cũ hơn {days} ngày?\nThao tác này không thể hoàn tác."
            ),
            Language::En => format!(
                "Delete {count} report folder(s) older than {days} days?\nThis cannot be undone."
            ),
        };
        let shell = cx.entity().downgrade();
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let initial_focus = std::rc::Rc::new(std::cell::Cell::new(true));

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                cancel_focus.focus(window, cx);
            }
            let old_paths = old.clone();
            let no_focus = cancel_focus.clone();
            let shell = shell.clone();

            dialog
                .title(tr(lang, TextKey::DlgPurgeTitle))
                .width(dialog_width(440.0, window))
                .centered()
                .close_button(false)
                .overlay_closable(false)
                .child(
                    div()
                        .text_sm()
                        .line_height(relative(1.45))
                        .child(prompt.clone()),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("purge-no")
                                .secondary()
                                .track_focus(&no_focus)
                                .label(tr(lang, TextKey::BtnCancel))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("purge-yes")
                                .danger()
                                .label(tr(lang, TextKey::BtnPurgeConfirm))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let Some(shell) = shell.upgrade() else {
                                        return;
                                    };
                                    let paths = old_paths.clone();
                                    shell.update(cx, |view, cx| {
                                        if view.purge_in_flight {
                                            return;
                                        }
                                        view.purge_in_flight = true;
                                        cx.spawn_in(window, async move |this, cx| {
                                            let removed = cx
                                                .background_executor()
                                                .spawn(async move { purge_runs(&paths) })
                                                .await;
                                            let _ = this.update_in(cx, |view, window, cx| {
                                                view.purge_in_flight = false;
                                                if removed > 0 {
                                                    view.history_ctrl
                                                        .update(cx, |h, cx| h.refresh(cx));
                                                }
                                                let msg = match view.lang {
                                                    Language::Vi => {
                                                        format!(
                                                            "Đã xoá {removed} thư mục báo cáo cũ."
                                                        )
                                                    }
                                                    Language::En => {
                                                        format!(
                                                            "Deleted {removed} old report folder(s)."
                                                        )
                                                    }
                                                };
                                                window.push_notification(
                                                    Notification::info(msg),
                                                    cx,
                                                );
                                            });
                                        })
                                        .detach();
                                    });
                                }),
                        ),
                )
        });
    }

    fn ui_snapshot_json(&self, cx: &App) -> Value {
        let ui = self
            .services
            .ui_settings
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();

        let mut tool_snapshots = Map::new();
        for (tool_id, inst) in &self.mounted_tools {
            tool_snapshots.insert((*tool_id).to_string(), inst.snapshot_json(cx));
        }

        json!({
            "language": ui.language,
            "theme": ui.theme,
            "ui_zoom": ui.ui_zoom,
            "check_updates": ui.check_updates,
            "auto_purge": ui.auto_purge,
            "batch_defaults": ui.batch_defaults,
            "sidebar_collapsed": self.sidebar_collapsed,
            "active_tool_id": self.nav_target.tool_id(),
            "active_workflow_id": self.nav_target.workflow_id(),
            "mounted_tools": Value::Object(tool_snapshots),
        })
    }

    pub(super) fn open_support_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self.ui_snapshot_json(cx);
        open_support_dialog(
            self.lang,
            self.services.settings.clone(),
            snapshot,
            move |msg, window, cx| {
                window.push_notification(Notification::success(msg), cx);
            },
            window,
            cx,
        );
    }
}

impl QuitGuardWorkspace for WorkspaceShellView {
    fn is_busy(&self, cx: &App) -> bool {
        Self::is_busy(self, cx)
    }

    fn cancel_all_for_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Self::cancel_all_for_close(self, window, cx);
    }

    fn persist_state(&self, cx: &App) {
        Self::persist_state(self, cx);
    }
}
