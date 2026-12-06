use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, ExternalPaths,
    FocusHandle, Focusable, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ObjectFit, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, Window, div, img, relative, rems,
};
use nexa_app::{ManagedToolSnapshot, ToolResetScope};
use nexa_platform::events::Language;
use nexa_platform::maintenance::{find_old_runs, purge_runs};
use nexa_platform::ui_settings::{ThemePreference, UiSettings};
use nexa_platform::updater::RELEASES_PAGE_URL;
use serde_json::{Map, Value, json};

use crate::i18n::{TextKey, tr};
use crate::shared::actions::{
    CloseTab, CopySelection, ExportSupportBundle, NavigateBack, NavigateForward, NextTab,
    OpenAbout, OpenFile, OpenPreferences, OpenPrivacy, OpenReportsRoot, OpenSecurity, OpenSponsor,
    OpenTerms, OpenToolManager, OpenUserGuide, PrevTab, PurgeOldReports, QuitApp, StartAction,
    StopAction, ToggleSidebar, ValidateAction, WORKSPACE_KEY_CONTEXT,
};
use crate::shared::assets::ASSET_APP_ICON;
use crate::shared::components::{
    BannerAction, ErrorBanner, ErrorBannerKind, NAV_RAIL_WIDTH_REMS, NavHelpAction, NavRail,
    TitlebarTabStrip, WorkspaceTabItem, WorkspaceTabState, build_help_nav_section,
    build_workspace_nav_sections, nav_target_element_id, tool_icon_to_icon_name,
};
use crate::shared::dialogs::{
    about::open_about_dialog, legal::open_legal_dialog, sponsor::open_sponsor_dialog,
    support::open_support_dialog,
};
use crate::shared::theme::{dialog_width, surface_tint};
use crate::shell::controllers::{
    HistoryController, UpdateBannerState, UpdaterController, UpdaterEvent,
};
use crate::shell::guide_view::{GuideEvent, GuideTab, GuideView};
use crate::shell::history_view::{HistoryView, HistoryViewEvent};
use crate::shell::root::{AppServices, QuitGuardWorkspace};
use crate::shell::settings_view::{SettingsEvent, SettingsView};
use crate::shell::tool_manager_view::{ToolManagerEvent, ToolManagerView};
use crate::tools::{
    GuiToolInstance, HistoryArtifactRequest, NavTarget, ShellEventSink, ToolCommand, ToolNavEntry,
    ToolShellEvent, ToolStatusSlot,
};

#[derive(Debug, Clone)]
pub enum WorkspaceEvent {
    LanguageChanged(Language),
    ThemeChanged(ThemePreference),
}

#[derive(Clone)]
enum ShellNoticeAction {
    OpenUrl(String),
    EnableToolAndLoadHistory(HistoryArtifactRequest),
}

fn next_theme(pref: ThemePreference) -> ThemePreference {
    match pref {
        ThemePreference::System => ThemePreference::Light,
        ThemePreference::Light => ThemePreference::Dark,
        ThemePreference::Dark => ThemePreference::System,
    }
}

fn theme_icon(pref: ThemePreference) -> IconName {
    match pref {
        ThemePreference::System => IconName::Monitor,
        ThemePreference::Light => IconName::Sun,
        ThemePreference::Dark => IconName::Moon,
    }
}

fn theme_label(lang: Language, pref: ThemePreference) -> &'static str {
    match pref {
        ThemePreference::System => tr(lang, TextKey::ThemeSystem),
        ThemePreference::Light => tr(lang, TextKey::ThemeLight),
        ThemePreference::Dark => tr(lang, TextKey::ThemeDark),
    }
}

/// Tool-agnostic main workspace shell hosting lazy-mounted [`GuiToolInstance`]s alongside
/// cross-tool History, Settings, Guide, and Tool Manager views.
pub struct WorkspaceShellView {
    lang: Language,
    services: AppServices,
    focus_handle: FocusHandle,
    nav_target: NavTarget,
    tab_state: WorkspaceTabState<NavTarget>,
    sidebar_collapsed: bool,

    mounted_tools: BTreeMap<&'static str, Box<dyn GuiToolInstance>>,
    tool_snapshots: Vec<ManagedToolSnapshot>,
    snapshot_gen: u64,
    purge_in_flight: bool,
    updater: Entity<UpdaterController>,
    history_ctrl: Entity<HistoryController>,
    tool_manager_view: Entity<ToolManagerView>,
    history_view: Entity<HistoryView>,
    settings_view: Entity<SettingsView>,
    guide_view: Entity<GuideView>,

    shell_notice: Option<(ErrorBannerKind, String, Option<ShellNoticeAction>)>,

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
        let settings_view = cx.new(|cx| SettingsView::new(services.clone(), window, cx));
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
            |this, _, ev: &UpdaterEvent, window, cx| {
                if let UpdaterEvent::DownloadCompleted(path) = ev {
                    this.handle_downloaded_update(path.clone(), window, cx);
                }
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
                u.check_for_updates(nexa_platform::crate_version(), cx);
            });
        }
        view
    }

    fn resolve_initial_target(
        services: &AppServices,
        enabled_ids: &[&str],
        last_tool_id: Option<&str>,
        last_workflow_id: Option<&str>,
        lang: Language,
    ) -> NavTarget {
        let entries = services.gui_tools.nav_entries_for_tools(enabled_ids, lang);
        if let Some(tid) = last_tool_id {
            if let Some(wid) = last_workflow_id
                && let Some(exact) = entries.iter().find(|entry| {
                    matches!(
                        &entry.target,
                        NavTarget::Tool {
                            tool_id: t,
                            workflow_id: Some(w),
                        } if t == tid && w == wid
                    )
                })
            {
                return exact.target.clone();
            }
            if let Some(by_tool) = entries
                .iter()
                .find(|entry| entry.target.tool_id() == Some(tid))
            {
                return by_tool.target.clone();
            }
        }
        entries
            .into_iter()
            .next()
            .map(|entry| entry.target)
            .unwrap_or(NavTarget::ToolManager)
    }

    fn enabled_nav_entries(&self) -> Vec<ToolNavEntry> {
        let enabled_ids: Vec<&str> = self
            .tool_snapshots
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.id())
            .collect();
        self.services
            .gui_tools
            .nav_entries_for_tools(&enabled_ids, self.lang)
    }

    fn refresh_tool_snapshots_async(&mut self, cx: &mut Context<Self>) {
        self.sync_busy_tools(cx);
        self.snapshot_gen = self.snapshot_gen.wrapping_add(1);
        let req_gen = self.snapshot_gen;
        let tool_manager = self.services.tool_manager().clone();
        let lang = self.lang;

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { tool_manager.list_snapshots(lang) })
                .await;
            match result {
                Ok(snaps) => {
                    let _ = this.update(cx, |view, cx| {
                        if view.snapshot_gen != req_gen {
                            return;
                        }
                        view.tool_snapshots = snaps.clone();
                        view.tool_manager_view
                            .update(cx, |v, cx| v.apply_snapshots(snaps, cx));
                        cx.notify();
                    });
                }
                Err(err) => {
                    tracing::warn!(error = %err, "failed to refresh tool snapshots in background");
                }
            }
        })
        .detach();
    }

    fn is_tool_busy(&self, tool_id: &str, cx: &App) -> bool {
        self.mounted_tools
            .get(tool_id)
            .is_some_and(|inst| inst.is_busy(cx))
    }

    fn sync_busy_tools(&self, cx: &mut Context<Self>) {
        let busy: HashSet<String> = self
            .mounted_tools
            .iter()
            .filter(|(_, inst)| inst.is_busy(cx))
            .map(|(id, _)| (*id).to_string())
            .collect();
        self.tool_manager_view
            .update(cx, |v, cx| v.set_busy_tools(busy, cx));
    }

    fn apply_tool_reset(
        &mut self,
        tool_id: &str,
        clear_session: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_tool_busy(tool_id, cx) {
            self.sync_busy_tools(cx);
            return;
        }
        let scope = ToolResetScope {
            cache: true,
            preferences: true,
            session: clear_session,
        };
        if let Err(err) = self.services.tool_manager().reset_tool(tool_id, scope) {
            self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
            cx.notify();
            return;
        }
        let updated_ui = if let Ok(mut u) = self.services.ui_settings.lock() {
            u.tool_settings.remove(tool_id);
            u.clone()
        } else {
            UiSettings::default()
        };
        if let Some(inst) = self.mounted_tools.get_mut(tool_id) {
            if clear_session {
                inst.on_session_cleared(window, cx);
            }
            inst.on_tool_reset(&updated_ui, window, cx);
        }
        self.refresh_tool_snapshots_async(cx);
        cx.notify();
    }

    fn handle_tool_manager_event(
        &mut self,
        ev: ToolManagerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            ToolManagerEvent::OpenTool {
                tool_id,
                workflow_id,
            } => {
                if !matches!(self.services.tool_manager().is_enabled(&tool_id), Ok(true)) {
                    return;
                }
                let target = self.services.gui_tools.resolve_target(
                    Some(&tool_id),
                    workflow_id.as_deref(),
                    self.lang,
                );
                self.select_nav_target(target, window, cx);
            }
            ToolManagerEvent::ToggleEnabled { tool_id, enabled } => {
                if !enabled && self.is_tool_busy(&tool_id, cx) {
                    self.sync_busy_tools(cx);
                    return;
                }
                if let Err(err) = self.services.tool_manager().set_enabled(&tool_id, enabled) {
                    self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
                    self.refresh_tool_snapshots_async(cx);
                    cx.notify();
                    return;
                }
                if !enabled {
                    if let Some(mut inst) = self.mounted_tools.remove(tool_id.as_str()) {
                        inst.persist_state(cx);
                        inst.stop_all(cx);
                    }
                    self.tab_state.evict_matching(
                        |t| matches!(t, NavTarget::Tool { tool_id: tid, .. } if tid == &tool_id),
                        NavTarget::ToolManager,
                    );
                    let next = self.tab_state.active().clone();
                    if self.nav_target != next {
                        self.activate_target(next, window, cx);
                    }
                }
                self.refresh_tool_snapshots_async(cx);
                cx.notify();
            }
            ToolManagerEvent::TogglePinned { tool_id, pinned } => {
                if let Err(err) = self.services.tool_manager().set_pinned(&tool_id, pinned) {
                    self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
                }
                self.refresh_tool_snapshots_async(cx);
                cx.notify();
            }
            ToolManagerEvent::MoveInSidebar { tool_id, dir } => {
                if let Err(err) = self.services.tool_manager().move_in_sidebar(&tool_id, dir) {
                    self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
                }
                self.refresh_tool_snapshots_async(cx);
                cx.notify();
            }
            ToolManagerEvent::OpenAuthDialog(tool_id) => {
                if self.is_tool_busy(&tool_id, cx) {
                    self.sync_busy_tools(cx);
                    return;
                }
                if matches!(self.services.tool_manager().is_enabled(&tool_id), Ok(false))
                    && let Err(err) = self.services.tool_manager().set_enabled(&tool_id, true)
                {
                    self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
                    cx.notify();
                    return;
                }
                if let Some(key) = self.ensure_tool_mounted(&tool_id, window, cx)
                    && let Some(inst) = self.mounted_tools.get_mut(key)
                    && inst.supports_auth_dialog()
                {
                    let _ = inst.open_auth_dialog(window, cx);
                }
                self.refresh_tool_snapshots_async(cx);
                cx.notify();
            }
            ToolManagerEvent::SignOutTool(tool_id) => {
                if self.is_tool_busy(&tool_id, cx) {
                    self.sync_busy_tools(cx);
                    return;
                }
                let scope = ToolResetScope {
                    cache: false,
                    preferences: false,
                    session: true,
                };
                if let Err(err) = self.services.tool_manager().reset_tool(&tool_id, scope) {
                    self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
                    cx.notify();
                    return;
                }
                if let Some(inst) = self.mounted_tools.get_mut(tool_id.as_str()) {
                    inst.on_session_cleared(window, cx);
                }
                self.refresh_tool_snapshots_async(cx);
                cx.notify();
            }
            ToolManagerEvent::ClearCache(tool_id) => {
                if self.is_tool_busy(&tool_id, cx) {
                    self.sync_busy_tools(cx);
                    return;
                }
                let scope = ToolResetScope {
                    cache: true,
                    preferences: false,
                    session: false,
                };
                if let Err(err) = self.services.tool_manager().reset_tool(&tool_id, scope) {
                    self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
                }
                self.refresh_tool_snapshots_async(cx);
                cx.notify();
            }
            ToolManagerEvent::ResetPreferences {
                tool_id,
                clear_session,
            } => {
                self.apply_tool_reset(&tool_id, clear_session, window, cx);
            }
            ToolManagerEvent::OpenGuide(tool_id) => {
                self.open_guide_tab(
                    GuideTab::Tool {
                        tool_id,
                        workflow_id: None,
                    },
                    window,
                    cx,
                );
            }
            ToolManagerEvent::OpenFolder(path) => {
                let _ = std::fs::create_dir_all(&path);
                if let Err(err) = open::that_detached(&path) {
                    self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
                    cx.notify();
                }
            }
        }
    }

    fn enable_tool_and_load_history(
        &mut self,
        req: HistoryArtifactRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shell_notice = None;
        if let Err(err) = self.services.tool_manager().set_enabled(&req.tool_id, true) {
            self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
            cx.notify();
            return;
        }
        self.refresh_tool_snapshots_async(cx);
        self.handle_history_artifact_request(req, window, cx);
    }

    /// Lazily mount a registered enabled tool if it is not already mounted.
    fn ensure_tool_mounted(
        &mut self,
        tool_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        let plugin = self.services.gui_tools.get(tool_id)?;
        let canonical_id = plugin.tool_id();
        if self.mounted_tools.contains_key(canonical_id) {
            return Some(canonical_id);
        }

        // Respect SQLite tool enablement state before mounting.
        if let Ok(false) = self.services.tool_manager().is_enabled(canonical_id) {
            return None;
        }

        let ws_weak = cx.entity().downgrade();
        let emit: ShellEventSink = Rc::new(move |event, window, cx| {
            let _ = ws_weak.update(cx, |view, cx| {
                view.handle_tool_event(event, window, cx);
            });
        });

        let mut instance = plugin.mount(&self.services, emit, window, cx);
        instance.set_language(self.lang, window, cx);
        self.mounted_tools.insert(canonical_id, instance);
        Some(canonical_id)
    }

    fn handle_tool_event(
        &mut self,
        ev: ToolShellEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            ToolShellEvent::RunCompleted => {
                self.history_ctrl.update(cx, |h, cx| h.refresh(cx));
                self.refresh_tool_snapshots_async(cx);
            }
            ToolShellEvent::OpenGuide {
                tool_id,
                workflow_id,
            } => {
                self.open_guide_tab(
                    GuideTab::Tool {
                        tool_id,
                        workflow_id,
                    },
                    window,
                    cx,
                );
            }
            ToolShellEvent::DiscardAndNavigate(target) => {
                self.force_navigate(target, window, cx);
            }
            ToolShellEvent::ShellNotice { kind, message } => {
                self.shell_notice = Some((kind, message, None));
                cx.notify();
            }
            ToolShellEvent::ChromeChanged => {
                self.sync_busy_tools(cx);
                cx.notify();
            }
            ToolShellEvent::MetadataChanged => {
                self.refresh_tool_snapshots_async(cx);
                cx.notify();
            }
        }
    }

    fn handle_history_artifact_request(
        &mut self,
        req: HistoryArtifactRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            self.services.tool_manager().is_enabled(&req.tool_id),
            Ok(false)
        ) {
            self.shell_notice = Some((
                ErrorBannerKind::Info,
                tr(self.lang, TextKey::HistNoticeToolDisabled).to_string(),
                Some(ShellNoticeAction::EnableToolAndLoadHistory(req)),
            ));
            cx.notify();
            return;
        }

        if let Some(inst) = self.mounted_tools.get(req.tool_id.as_str())
            && inst.is_busy(cx)
        {
            return;
        }

        let Some(canonical_id) = self.ensure_tool_mounted(&req.tool_id, window, cx) else {
            return;
        };

        let can_open = self
            .mounted_tools
            .get(canonical_id)
            .is_some_and(|inst| inst.can_open_history_artifact(&req));
        if !can_open {
            return;
        }

        let workflow_opt = (!req.workflow_id.trim().is_empty()).then(|| req.workflow_id.clone());
        let target = self.services.gui_tools.resolve_target(
            Some(canonical_id),
            workflow_opt.as_deref(),
            self.lang,
        );

        self.select_nav_target(target.clone(), window, cx);
        if self.nav_target == target
            && let Some(inst) = self.mounted_tools.get_mut(canonical_id)
        {
            let _ = inst.open_history_artifact(&req, window, cx);
            cx.notify();
        }
    }

    /// Returns `true` if ANY mounted [`GuiToolInstance`] or [`UpdaterController`] is currently busy.
    pub fn is_busy(&self, cx: &App) -> bool {
        let dl_active = matches!(
            self.updater.read(cx).state(),
            UpdateBannerState::Downloading { .. }
        );
        dl_active || self.mounted_tools.values().any(|inst| inst.is_busy(cx))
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

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.sidebar_collapsed = self.sidebar_collapsed;
        }
        self.services.save_ui_settings();
        cx.notify();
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

    fn set_language_live(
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

    fn toggle_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.lang.toggled();
        self.set_language_live(next, window, cx);
    }

    fn cycle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn handle_downloaded_update(
        &mut self,
        path: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.updater.update(cx, |u, cx| u.dismiss(cx));

        if cfg!(target_os = "windows") {
            let lang = self.lang;
            let shell = cx.entity().downgrade();
            let cancel_focus = cx.focus_handle().tab_stop(true);
            let initial_focus = std::rc::Rc::new(std::cell::Cell::new(true));
            window.open_dialog(cx, move |dialog, window, cx| {
                if initial_focus.replace(false) {
                    cancel_focus.focus(window, cx);
                }
                let path_launch = path.clone();
                let focus_no = cancel_focus.clone();
                let shell = shell.clone();
                dialog
                    .title(tr(lang, TextKey::UpdateInstallWinTitle))
                    .width(dialog_width(440.0, window))
                    .centered()
                    .close_button(false)
                    .overlay_closable(false)
                    .child(
                        div()
                            .text_sm()
                            .line_height(relative(1.45))
                            .child(tr(lang, TextKey::UpdateInstallWinConfirm)),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(
                                Button::new("win-upd-no")
                                    .secondary()
                                    .track_focus(&focus_no)
                                    .label(tr(lang, TextKey::BtnLater))
                                    .on_click(|_, window, cx| {
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("win-upd-yes")
                                    .primary()
                                    .label(tr(lang, TextKey::BtnInstallAndRestart))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let Some(shell) = shell.upgrade() else {
                                            return;
                                        };
                                        if shell.read(cx).is_busy(cx) {
                                            let msg = match lang {
                                                Language::Vi => {
                                                    "Không thể cài đặt và khởi động lại khi đang có tác vụ chạy. Hãy dừng tác vụ trước."
                                                }
                                                Language::En => {
                                                    "Cannot install and restart while a job is running. Stop the active job first."
                                                }
                                            }
                                            .to_string();
                                            shell.update(cx, |view, cx| {
                                                view.shell_notice = Some((
                                                    ErrorBannerKind::Warning,
                                                    msg.clone(),
                                                    None,
                                                ));
                                                cx.notify();
                                            });
                                            window.push_notification(Notification::warning(msg), cx);
                                            return;
                                        }
                                        shell.read(cx).persist_state(cx);
                                        match open::that_detached(&path_launch) {
                                            Ok(()) => {
                                                cx.quit();
                                            }
                                            Err(err) => {
                                                let msg = match lang {
                                                    Language::Vi => {
                                                        format!(
                                                            "Không thể mở trình cài đặt bản cập nhật: {err}"
                                                        )
                                                    }
                                                    Language::En => {
                                                        format!(
                                                            "Could not launch the update installer: {err}"
                                                        )
                                                    }
                                                };
                                                shell.update(cx, |view, cx| {
                                                    view.shell_notice = Some((
                                                        ErrorBannerKind::Error,
                                                        msg,
                                                        None,
                                                    ));
                                                    cx.notify();
                                                });
                                            }
                                        }
                                    }),
                            ),
                    )
            });
        } else if cfg!(target_os = "macos") {
            let _ = open::that_detached(&path);
            window.push_notification(
                Notification::success(tr(self.lang, TextKey::UpdateInstallMacHint)),
                cx,
            );
        } else {
            let _ = (window, path);
            self.shell_notice = Some((
                ErrorBannerKind::Info,
                tr(self.lang, TextKey::UpdateDownloaded).to_string(),
                Some(ShellNoticeAction::OpenUrl(RELEASES_PAGE_URL.to_string())),
            ));
        }

        cx.notify();
    }

    fn open_reports_root(&mut self, cx: &mut Context<Self>) {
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

    fn purge_old_reports_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn open_support_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn can_switch_to(&self, target: &NavTarget, cx: &App) -> bool {
        self.mounted_tools
            .values()
            .all(|inst| inst.can_switch_away(target, cx))
    }

    fn open_guide_tab(&mut self, tab: GuideTab, window: &mut Window, cx: &mut Context<Self>) {
        self.guide_view.update(cx, |g, cx| g.select_tab(tab, cx));
        self.select_nav_target(NavTarget::Guide, window, cx);
    }

    fn guard_unsaved_leave(
        &mut self,
        next_target: &NavTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if *next_target == self.nav_target {
            return false;
        }
        if self.nav_target == NavTarget::Settings && self.settings_view.read(cx).is_dirty(cx) {
            self.settings_view
                .update(cx, |s, cx| s.prompt_discard_for(next_target.clone(), cx));
            return true;
        }
        if let Some(tid) = self.nav_target.tool_id()
            && let Some(inst) = self.mounted_tools.get_mut(tid)
        {
            return inst.guard_unsaved_leave(next_target, window, cx);
        }
        false
    }

    fn select_nav_target(
        &mut self,
        target: NavTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_switch_to(&target, cx) {
            return;
        }
        if self.guard_unsaved_leave(&target, window, cx) {
            return;
        }
        self.force_navigate(target, window, cx);
    }

    fn force_navigate(&mut self, target: NavTarget, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_switch_to(&target, cx) {
            return;
        }
        self.tab_state.open_or_activate(target.clone());
        self.activate_target(target, window, cx);
    }

    fn activate_target(&mut self, target: NavTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.nav_target = target.clone();
        match target {
            NavTarget::Tool {
                ref tool_id,
                ref workflow_id,
            } => {
                if let Some(canonical_id) = self.ensure_tool_mounted(tool_id, window, cx)
                    && let Some(inst) = self.mounted_tools.get_mut(canonical_id)
                {
                    inst.activate_target(&target, window, cx);
                }
                if let Ok(mut ui) = self.services.ui_settings.lock() {
                    ui.last_tool_id = Some(tool_id.clone());
                    ui.last_workflow_id = workflow_id.clone();
                }
                self.services.save_ui_settings();
            }
            NavTarget::ToolManager => {
                self.refresh_tool_snapshots_async(cx);
            }
            NavTarget::History => {
                self.history_view.update(cx, |h, cx| h.refresh(cx));
            }
            NavTarget::Settings => {
                self.settings_view
                    .update(cx, |s, cx| s.sync_from_settings(window, cx));
            }
            NavTarget::Guide => {}
        }
        cx.notify();
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tab_state.can_go_back() {
            return;
        }
        let peek = self.tab_state.history[self.tab_state.cursor - 1].clone();
        if !self.can_switch_to(&peek, cx) {
            return;
        }
        if self.guard_unsaved_leave(&peek, window, cx) {
            return;
        }
        if let Some(target) = self.tab_state.go_back() {
            self.activate_target(target, window, cx);
        }
    }

    fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tab_state.can_go_forward() {
            return;
        }
        let peek = self.tab_state.history[self.tab_state.cursor + 1].clone();
        if !self.can_switch_to(&peek, cx) {
            return;
        }
        if self.guard_unsaved_leave(&peek, window, cx) {
            return;
        }
        if let Some(target) = self.tab_state.go_forward() {
            self.activate_target(target, window, cx);
        }
    }

    fn close_tab(&mut self, target: NavTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_state.open_tabs().len() <= 1 {
            return;
        }
        if target == self.nav_target {
            let tabs = self.tab_state.open_tabs();
            if let Some(idx) = tabs.iter().position(|t| t == &target) {
                let fallback_idx = if idx > 0 { idx - 1 } else { 1 };
                if let Some(neighbor) = tabs.get(fallback_idx).cloned()
                    && self.guard_unsaved_leave(&neighbor, window, cx)
                {
                    return;
                }
            }
        }
        if self.tab_state.close(&target) {
            let next = self.tab_state.active().clone();
            self.activate_target(next, window, cx);
        }
    }

    fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.tab_state.active().clone();
        self.close_tab(active, window, cx);
    }

    fn select_next_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.tab_state.open_tabs();
        if tabs.len() <= 1 {
            return;
        }
        let cur_ix = tabs.iter().position(|t| t == &self.nav_target).unwrap_or(0);
        let next = tabs[(cur_ix + 1) % tabs.len()].clone();
        self.select_nav_target(next, window, cx);
    }

    fn select_prev_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.tab_state.open_tabs();
        if tabs.len() <= 1 {
            return;
        }
        let cur_ix = tabs.iter().position(|t| t == &self.nav_target).unwrap_or(0);
        let prev = tabs[(cur_ix + tabs.len() - 1) % tabs.len()].clone();
        self.select_nav_target(prev, window, cx);
    }

    fn route_tool_command(
        &mut self,
        cmd: ToolCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tid) = self.nav_target.tool_id()
            && let Some(inst) = self.mounted_tools.get_mut(tid)
        {
            let _ = inst.handle_command(cmd, window, cx);
            return;
        }
        // Allow StopAction to stop any running background tool even when viewing another tab.
        if cmd == ToolCommand::StopAction {
            for inst in self.mounted_tools.values_mut() {
                if inst.is_busy(cx) && inst.handle_command(cmd, window, cx) {
                    break;
                }
            }
        }
    }

    fn route_dropped_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tid) = self.nav_target.tool_id()
            && let Some(inst) = self.mounted_tools.get_mut(tid)
        {
            let _ = inst.handle_dropped_paths(paths, window, cx);
        }
    }

    fn tab_meta(&self, target: &NavTarget) -> (String, IconName) {
        let lang = self.lang;
        match target {
            NavTarget::Tool { tool_id, .. } => {
                if let Some(entry) = self.services.gui_tools.find_nav_entry(target, lang) {
                    (entry.label, tool_icon_to_icon_name(entry.icon))
                } else {
                    let fallback_label = self
                        .services
                        .registry()
                        .get(tool_id)
                        .map(|t| t.display_name(lang).to_string())
                        .unwrap_or_else(|| tool_id.clone());
                    (fallback_label, IconName::Blocks)
                }
            }
            NavTarget::ToolManager => (
                tr(lang, TextKey::NavToolManager).to_string(),
                IconName::SlidersHorizontal,
            ),
            NavTarget::History => (tr(lang, TextKey::NavHistory).to_string(), IconName::Clock),
            NavTarget::Settings => (
                tr(lang, TextKey::NavSettings).to_string(),
                IconName::Settings,
            ),
            NavTarget::Guide => (
                tr(lang, TextKey::MenuUserGuide).to_string(),
                IconName::BookOpen,
            ),
        }
    }

    fn render_titlebar(
        &self,
        nav_entries: &[ToolNavEntry],
        cx: &mut Context<Self>,
    ) -> TitlebarTabStrip {
        let lang = self.lang;
        let collapsed = self.sidebar_collapsed;
        let can_back = self.tab_state.can_go_back();
        let can_fwd = self.tab_state.can_go_forward();
        let open_tabs = self.tab_state.open_tabs();
        let closable = open_tabs.len() > 1;

        let ws_toggle = cx.entity().downgrade();
        let ws_back = cx.entity().downgrade();
        let ws_fwd = cx.entity().downgrade();

        let tabs: Vec<WorkspaceTabItem> = open_tabs
            .iter()
            .map(|target| {
                let (label, icon) = self.tab_meta(target);
                let active = *target == self.nav_target;
                let ws_select = cx.entity().downgrade();
                let ws_close = cx.entity().downgrade();
                let target_select = target.clone();
                let target_close = target.clone();

                let item = WorkspaceTabItem::new(
                    ElementId::Name(nav_target_element_id(target)),
                    label,
                    icon,
                    active,
                    move |window, cx| {
                        let _ = ws_select.update(cx, |v, cx| {
                            v.select_nav_target(target_select.clone(), window, cx);
                        });
                    },
                )
                .closable(closable);

                if closable {
                    item.on_close(move |window, cx| {
                        let _ = ws_close.update(cx, |v, cx| {
                            v.close_tab(target_close.clone(), window, cx);
                        });
                    })
                } else {
                    item
                }
            })
            .collect();

        let tools_for_plus: Vec<(NavTarget, String, IconName, bool)> = nav_entries
            .iter()
            .map(|entry| {
                let disabled = entry.disabled || !self.can_switch_to(&entry.target, cx);
                (
                    entry.target.clone(),
                    entry.label.clone(),
                    tool_icon_to_icon_name(entry.icon),
                    disabled,
                )
            })
            .collect();
        let ws_plus = cx.entity().downgrade();

        let plus_btn = div()
            .id("titlebar-new-tab-wrap")
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                Button::new("titlebar-new-tab")
                    .ghost()
                    .compact()
                    .xsmall()
                    .icon(IconName::Plus)
                    .tooltip(tr(lang, TextKey::TooltipNewTab))
                    .accessibility_label(tr(lang, TextKey::TooltipNewTab))
                    .dropdown_menu(move |mut menu, _, _| {
                        for (target, label, icon, disabled) in &tools_for_plus {
                            let ws_m = ws_plus.clone();
                            let nav_target = target.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label.clone())
                                    .icon(Icon::new(*icon))
                                    .disabled(*disabled)
                                    .on_click(move |_, window, cx| {
                                        let _ = ws_m.update(cx, |v, cx| {
                                            v.select_nav_target(nav_target.clone(), window, cx);
                                        });
                                    }),
                            );
                        }
                        if !tools_for_plus.is_empty() {
                            menu = menu.separator();
                        }
                        let ws_m = ws_plus.clone();
                        let ws_h = ws_plus.clone();
                        let ws_s = ws_plus.clone();
                        let ws_g = ws_plus.clone();
                        menu.item(
                            PopupMenuItem::new(tr(lang, TextKey::NavToolManager))
                                .icon(Icon::new(IconName::SlidersHorizontal))
                                .on_click(move |_, window, cx| {
                                    let _ = ws_m.update(cx, |v, cx| {
                                        v.select_nav_target(NavTarget::ToolManager, window, cx);
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(tr(lang, TextKey::NavHistory))
                                .icon(Icon::new(IconName::Clock))
                                .on_click(move |_, window, cx| {
                                    let _ = ws_h.update(cx, |v, cx| {
                                        v.select_nav_target(NavTarget::History, window, cx);
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(tr(lang, TextKey::NavSettings))
                                .icon(Icon::new(IconName::Settings))
                                .on_click(move |_, window, cx| {
                                    let _ = ws_s.update(cx, |v, cx| {
                                        v.select_nav_target(NavTarget::Settings, window, cx);
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(tr(lang, TextKey::MenuUserGuide))
                                .icon(Icon::new(IconName::BookOpen))
                                .on_click(move |_, window, cx| {
                                    let _ = ws_g.update(cx, |v, cx| {
                                        v.open_guide_tab(GuideTab::Core, window, cx);
                                    });
                                }),
                        )
                    }),
            );

        TitlebarTabStrip::new()
            .when(!collapsed, |strip| {
                strip.leading_zone_width(rems(NAV_RAIL_WIDTH_REMS))
            })
            .sidebar_toggle(
                collapsed,
                tr(
                    lang,
                    if collapsed {
                        TextKey::TooltipExpandSidebar
                    } else {
                        TextKey::TooltipCollapseSidebar
                    },
                ),
                move |_, cx| {
                    let _ = ws_toggle.update(cx, |v, cx| v.toggle_sidebar(cx));
                },
            )
            .nav_history(
                can_back,
                can_fwd,
                tr(lang, TextKey::TooltipBack),
                tr(lang, TextKey::TooltipForward),
                move |window, cx| {
                    let _ = ws_back.update(cx, |v, cx| v.go_back(window, cx));
                },
                move |window, cx| {
                    let _ = ws_fwd.update(cx, |v, cx| v.go_forward(window, cx));
                },
            )
            .tabs(tabs)
            .plus_slot(plus_btn)
    }

    fn render_default_sidebar_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let collapsed = self.sidebar_collapsed;

        let badge = h_flex()
            .id("sidebar-nexa-badge")
            .h_7()
            .items_center()
            .when(collapsed, |el| el.justify_center().px_0())
            .when(!collapsed, |el| el.gap_2().px_2())
            .when(collapsed, |el| {
                el.tooltip(|window, cx| Tooltip::new("Nexa").build(window, cx))
            })
            .child(
                img(ASSET_APP_ICON)
                    .size(rems(1.125))
                    .object_fit(ObjectFit::Contain)
                    .flex_shrink_0(),
            )
            .when(!collapsed, |row| {
                row.child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .truncate()
                        .child("Nexa"),
                )
            });

        h_flex()
            .w_full()
            .items_center()
            .when(collapsed, |el| el.justify_center())
            .when(!collapsed, |el| el.justify_between())
            .child(badge)
            .into_any_element()
    }

    fn render_status_bar(
        &self,
        tool_slot: ToolStatusSlot,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let lang = self.lang;
        let current_theme = self.services.current_theme();

        let mut bar = StatusBar::new().h_7().flex_shrink_0().px_3();

        let has_left_tool_items = !tool_slot.left_items.is_empty();
        for (idx, item) in tool_slot.left_items.into_iter().enumerate() {
            if idx > 0 {
                bar = bar.left(Separator::vertical().h_3p5().w_px());
            }
            bar = bar.left(item);
        }
        if has_left_tool_items {
            bar = bar.left(Separator::vertical().h_3p5().w_px());
        }
        bar = bar.left(
            Button::new("ws-status-sponsor")
                .ghost()
                .compact()
                .xsmall()
                .icon(IconName::Heart)
                .label(tr(lang, TextKey::FooterSponsor))
                .on_click(cx.listener(|this, _, window, cx| {
                    open_sponsor_dialog(this.lang, window, cx);
                })),
        );

        bar = bar
            .right(
                Button::new("ws-status-theme")
                    .ghost()
                    .compact()
                    .xsmall()
                    .icon(theme_icon(current_theme))
                    .label(theme_label(lang, current_theme))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.cycle_theme(window, cx);
                    })),
            )
            .right(
                Button::new("ws-status-lang")
                    .ghost()
                    .compact()
                    .xsmall()
                    .label(tr(lang, TextKey::LangSwitchLabel))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_language(window, cx);
                    })),
            );

        for item in tool_slot.right_items {
            bar = bar.right(Separator::vertical().h_3p5().w_px()).right(item);
        }

        bar
    }

    fn render_update_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;
        let state = self.updater.read(cx).state().clone();

        match state {
            UpdateBannerState::Hidden => None,
            UpdateBannerState::AvailableLink { version, html_url } => {
                let text = match lang {
                    Language::Vi => format!("Đã có phiên bản mới: {version}"),
                    Language::En => format!("A new version is available: {version}"),
                };
                let url = html_url.clone();
                let updater = self.updater.downgrade();
                Some(
                    ErrorBanner::new(ErrorBannerKind::Info, text)
                        .action(BannerAction {
                            id: ElementId::Name("upd-open-link".into()),
                            label: tr(lang, TextKey::UpdateLink).into(),
                            icon: Some(IconName::ExternalLink),
                            on_click: Rc::new(move |_, _| {
                                let _ = open::that_detached(&url);
                            }),
                        })
                        .on_dismiss("upd-dismiss-link", move |_, cx| {
                            let _ = updater.update(cx, |u, cx| u.dismiss(cx));
                        })
                        .into_any_element(),
                )
            }
            UpdateBannerState::AvailableDownload {
                version,
                asset,
                html_url,
            } => {
                let text = match lang {
                    Language::Vi => format!("Đã có phiên bản mới: {version}"),
                    Language::En => format!("A new version is available: {version}"),
                };
                let ver_clone = version.clone();
                let asset_clone = asset.clone();
                let url_clone = html_url.clone();
                let updater_dl = self.updater.downgrade();
                let updater_dismiss = self.updater.downgrade();
                Some(
                    ErrorBanner::new(ErrorBannerKind::Info, text)
                        .action(BannerAction {
                            id: ElementId::Name("upd-download-install".into()),
                            label: tr(lang, TextKey::UpdateDownloadInstall).into(),
                            icon: Some(IconName::Download),
                            on_click: Rc::new(move |_, cx| {
                                let _ = updater_dl.update(cx, |u, cx| {
                                    u.start_download(
                                        ver_clone.clone(),
                                        asset_clone.clone(),
                                        url_clone.clone(),
                                        cx,
                                    );
                                });
                            }),
                        })
                        .on_dismiss("upd-dismiss-dl", move |_, cx| {
                            let _ = updater_dismiss.update(cx, |u, cx| u.dismiss(cx));
                        })
                        .into_any_element(),
                )
            }
            UpdateBannerState::Downloading { version, pct } => {
                let text = match lang {
                    Language::Vi => format!("Đang tải bản cập nhật {version}… {pct}%"),
                    Language::En => format!("Downloading update {version}… {pct}%"),
                };
                let pct_f = pct as f32;
                let updater = self.updater.downgrade();
                Some(
                    h_flex()
                        .items_center()
                        .gap_2p5()
                        .px_3()
                        .py_2()
                        .rounded(theme.radius_tokens().lg)
                        .border_1()
                        .border_color(theme.info.alpha(0.4))
                        .bg(surface_tint(theme.info, is_dark))
                        .child(div().text_xs().text_color(theme.foreground).child(text))
                        .child(
                            div().flex_1().child(
                                Progress::new("upd-download-progress")
                                    .with_size(Size::Small)
                                    .value(pct_f)
                                    .color(theme.info),
                            ),
                        )
                        .child(
                            Button::new("upd-cancel-dl")
                                .secondary()
                                .compact()
                                .small()
                                .label(tr(lang, TextKey::UpdateCancel))
                                .on_click(move |_, _, cx| {
                                    let _ = updater.update(cx, |u, cx| u.cancel_download(cx));
                                }),
                        )
                        .into_any_element(),
                )
            }
            UpdateBannerState::Downloaded { .. } => None,
            UpdateBannerState::Failed {
                verify_error,
                html_url,
            } => {
                let text = tr(
                    lang,
                    if verify_error {
                        TextKey::UpdateVerifyFailed
                    } else {
                        TextKey::UpdateDownloadFailed
                    },
                )
                .to_string();
                let url = if html_url.is_empty() {
                    RELEASES_PAGE_URL.to_string()
                } else {
                    html_url
                };
                let updater = self.updater.downgrade();
                Some(
                    ErrorBanner::new(ErrorBannerKind::Warning, text)
                        .action(BannerAction {
                            id: ElementId::Name("upd-open-browser".into()),
                            label: tr(lang, TextKey::UpdateOpenInBrowser).into(),
                            icon: Some(IconName::ExternalLink),
                            on_click: Rc::new(move |_, _| {
                                let _ = open::that_detached(&url);
                            }),
                        })
                        .on_dismiss("upd-dismiss-failed", move |_, cx| {
                            let _ = updater.update(cx, |u, cx| u.dismiss(cx));
                        })
                        .into_any_element(),
                )
            }
        }
    }
}

impl Render for WorkspaceShellView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Render active mounted tool chrome & content before immutable shell helpers.
        let (tool_banners, tool_status_slot, tool_content) = if let Some(tid) =
            self.nav_target.tool_id()
            && let Some(inst) = self.mounted_tools.get_mut(tid)
        {
            (
                inst.render_banners(window, cx),
                inst.render_status_bar_items(window, cx),
                Some(inst.render_content(window, cx)),
            )
        } else {
            (Vec::new(), ToolStatusSlot::default(), None)
        };

        let mut nav_entries = self.enabled_nav_entries();
        for entry in &mut nav_entries {
            if !self.can_switch_to(&entry.target, cx) {
                entry.disabled = true;
            }
        }

        let titlebar = self.render_titlebar(&nav_entries, cx);
        let sidebar_header = self.render_default_sidebar_header(cx);
        let update_banner = self.render_update_banner(cx);
        let status_bar = self.render_status_bar(tool_status_slot, cx);

        let theme = cx.theme();
        let lang = self.lang;
        let drop_target_bg = theme.drop_target;

        let notice_el = self.shell_notice.clone().map(|(kind, text, action)| {
            let ws = cx.entity().downgrade();
            let mut banner =
                ErrorBanner::new(kind, text).on_dismiss("ws-notice-dismiss", move |_, cx| {
                    let _ = ws.update(cx, |v, cx| {
                        v.shell_notice = None;
                        cx.notify();
                    });
                });
            if let Some(act) = action {
                match act {
                    ShellNoticeAction::OpenUrl(url) => {
                        banner = banner.action(BannerAction {
                            id: ElementId::Name("ws-notice-open-link".into()),
                            label: tr(lang, TextKey::UpdateOpenInBrowser).into(),
                            icon: Some(IconName::ExternalLink),
                            on_click: Rc::new(move |_, _| {
                                let _ = open::that_detached(&url);
                            }),
                        });
                    }
                    ShellNoticeAction::EnableToolAndLoadHistory(req) => {
                        let ws_enable = cx.entity().downgrade();
                        banner = banner.primary_action(BannerAction {
                            id: ElementId::Name("ws-notice-enable-tool-history".into()),
                            label: tr(lang, TextKey::HistBtnEnableAndLoad).into(),
                            icon: Some(IconName::RotateCcw),
                            on_click: Rc::new(move |window, cx| {
                                let req = req.clone();
                                let _ = ws_enable.update(cx, |v, cx| {
                                    v.enable_tool_and_load_history(req, window, cx);
                                });
                            }),
                        });
                    }
                }
            }
            banner.into_any_element()
        });

        let has_banners =
            notice_el.is_some() || update_banner.is_some() || !tool_banners.is_empty();

        let ws_nav = cx.entity().downgrade();
        let mut nav_sections = build_workspace_nav_sections(
            &self.tool_snapshots,
            &nav_entries,
            lang,
            &self.nav_target,
            false,
            Rc::new(move |target, window, cx| {
                let _ = ws_nav.update(cx, |v, cx| {
                    v.select_nav_target(target, window, cx);
                });
            }),
        );
        let ws_help = cx.entity().downgrade();
        nav_sections.push(build_help_nav_section(
            lang,
            &self.nav_target,
            Rc::new(move |action, window, cx| {
                let _ = ws_help.update(cx, |v, cx| match action {
                    NavHelpAction::UserGuide => v.open_guide_tab(GuideTab::Core, window, cx),
                    NavHelpAction::SupportBundle => v.open_support_bundle(window, cx),
                    NavHelpAction::Legal => open_legal_dialog(v.lang, 0, window, cx),
                    NavHelpAction::About => open_about_dialog(v.lang, window, cx),
                });
            }),
        ));

        let nav_rail = NavRail::new(nav_sections)
            .collapsed(self.sidebar_collapsed)
            .header(sidebar_header);

        let active_content = match &self.nav_target {
            NavTarget::Tool { .. } => {
                tool_content.unwrap_or_else(|| self.tool_manager_view.clone().into_any_element())
            }
            NavTarget::ToolManager => self.tool_manager_view.clone().into_any_element(),
            NavTarget::History => self.history_view.clone().into_any_element(),
            NavTarget::Settings => self.settings_view.clone().into_any_element(),
            NavTarget::Guide => self.guide_view.clone().into_any_element(),
        };

        v_flex()
            .id("nexa-workspace-root")
            .key_context(WORKSPACE_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(|this, _: &QuitApp, window, cx| {
                if this.is_busy(cx) {
                    this.cancel_all_for_close(window, cx);
                    cx.stop_propagation();
                } else {
                    this.persist_state(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _window, cx| {
                this.toggle_sidebar(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenToolManager, window, cx| {
                this.select_nav_target(NavTarget::ToolManager, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                this.close_active_tab(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NavigateBack, window, cx| {
                this.go_back(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NavigateForward, window, cx| {
                this.go_forward(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                this.select_next_tab(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| {
                this.select_prev_tab(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenFile, window, cx| {
                this.route_tool_command(ToolCommand::OpenFile, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                this.select_nav_target(NavTarget::Settings, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ValidateAction, window, cx| {
                this.route_tool_command(ToolCommand::Validate, window, cx);
            }))
            .on_action(cx.listener(|this, _: &StartAction, window, cx| {
                this.route_tool_command(ToolCommand::StartAction, window, cx);
            }))
            .on_action(cx.listener(|this, _: &StopAction, window, cx| {
                this.route_tool_command(ToolCommand::StopAction, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopySelection, window, cx| {
                this.route_tool_command(ToolCommand::CopySelection, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenReportsRoot, _window, cx| {
                this.open_reports_root(cx);
            }))
            .on_action(cx.listener(|this, _: &PurgeOldReports, window, cx| {
                this.purge_old_reports_prompt(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenUserGuide, window, cx| {
                this.open_guide_tab(GuideTab::Core, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportSupportBundle, window, cx| {
                this.open_support_bundle(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenTerms, window, cx| {
                open_legal_dialog(this.lang, 0, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenPrivacy, window, cx| {
                open_legal_dialog(this.lang, 1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSecurity, window, cx| {
                open_legal_dialog(this.lang, 2, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSponsor, window, cx| {
                open_sponsor_dialog(this.lang, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenAbout, window, cx| {
                open_about_dialog(this.lang, window, cx);
            }))
            .drag_over::<ExternalPaths>(move |style, _paths, _window, _cx| style.bg(drop_target_bg))
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.route_dropped_paths(paths, window, cx);
            }))
            // Zone 1: 38px Linear Titlebar Tab Strip
            .child(titlebar)
            // Zone 2 + Zone 3: Sidebar + Inset Rounded Main Sheet
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .items_stretch()
                    .child(nav_rail)
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .mr_2()
                            .mb_0p5()
                            .rounded(theme.radius_tokens().lg)
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.popover)
                            .overflow_hidden()
                            .when(has_banners, |sheet| {
                                sheet.child(
                                    v_flex()
                                        .px_3p5()
                                        .pt_2p5()
                                        .pb_2()
                                        .gap_1p5()
                                        .border_b_1()
                                        .border_color(theme.border)
                                        .when_some(notice_el, |this, el| this.child(el))
                                        .when_some(update_banner, |this, el| this.child(el))
                                        .children(tool_banners),
                                )
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .h_full()
                                    .min_w_0()
                                    .min_h_0()
                                    .child(active_content),
                            ),
                    ),
            )
            // Zone 4: 28px Bottom Status Bar
            .child(status_bar)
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
