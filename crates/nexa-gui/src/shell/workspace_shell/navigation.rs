use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::{App, Context, ExternalPaths, Window};
use nexa_app::ToolResetScope;
use nexa_platform::events::Language;
use nexa_platform::ui_settings::UiSettings;

use crate::i18n::{TextKey, tr};
use crate::shared::components::ErrorBannerKind;
use crate::shell::guide_view::GuideTab;
use crate::shell::root::AppServices;
use crate::shell::tool_manager_view::ToolManagerEvent;
use crate::tools::{
    HistoryArtifactRequest, NavTarget, ShellEventSink, ToolCommand, ToolNavEntry, ToolShellEvent,
};

use super::{ShellNoticeAction, WorkspaceShellView};

pub(super) fn should_activate_after_tab_close(
    was_active: bool,
    current_nav_target: &NavTarget,
    next_active: &NavTarget,
) -> bool {
    was_active || next_active != current_nav_target
}

impl WorkspaceShellView {
    pub(super) fn resolve_initial_target(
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

    pub(super) fn enabled_nav_entries(&self) -> Vec<ToolNavEntry> {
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

    pub(super) fn refresh_tool_snapshots_async(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn handle_tool_manager_event(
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

    pub(super) fn enable_tool_and_load_history(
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
    pub(super) fn ensure_tool_mounted(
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

    pub(super) fn handle_history_artifact_request(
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

    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.sidebar_collapsed = self.sidebar_collapsed;
        }
        self.services.save_ui_settings();
        cx.notify();
    }

    pub(super) fn can_switch_to(&self, target: &NavTarget, cx: &App) -> bool {
        self.mounted_tools
            .values()
            .all(|inst| inst.can_switch_away(target, cx))
    }

    pub(super) fn open_guide_tab(
        &mut self,
        tab: GuideTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn select_nav_target(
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

    pub(super) fn force_navigate(
        &mut self,
        target: NavTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn close_tab(
        &mut self,
        target: NavTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab_state.open_tabs().len() <= 1 {
            return;
        }
        let was_active = target == self.nav_target;
        if was_active {
            let tabs = self.tab_state.open_tabs();
            if let Some(idx) = tabs.iter().position(|t| t == &target) {
                let fallback_idx = if idx > 0 { idx - 1 } else { 1 };
                if let Some(neighbor) = tabs.get(fallback_idx).cloned()
                    && (!self.can_switch_to(&neighbor, cx)
                        || self.guard_unsaved_leave(&neighbor, window, cx))
                {
                    return;
                }
            }
        }
        if self.tab_state.close(&target) {
            let next = self.tab_state.active().clone();
            if should_activate_after_tab_close(was_active, &self.nav_target, &next) {
                self.activate_target(next, window, cx);
            } else {
                cx.notify();
            }
        }
    }

    pub(super) fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.tab_state.active().clone();
        self.close_tab(active, window, cx);
    }

    pub(super) fn select_next_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.tab_state.open_tabs();
        if tabs.len() <= 1 {
            return;
        }
        let cur_ix = tabs.iter().position(|t| t == &self.nav_target).unwrap_or(0);
        let next = tabs[(cur_ix + 1) % tabs.len()].clone();
        self.select_nav_target(next, window, cx);
    }

    pub(super) fn select_prev_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.tab_state.open_tabs();
        if tabs.len() <= 1 {
            return;
        }
        let cur_ix = tabs.iter().position(|t| t == &self.nav_target).unwrap_or(0);
        let prev = tabs[(cur_ix + tabs.len() - 1) % tabs.len()].clone();
        self.select_nav_target(prev, window, cx);
    }

    pub(super) fn route_tool_command(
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

    pub(super) fn route_dropped_paths(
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

    pub(super) fn tab_meta(&self, target: &NavTarget) -> (String, IconName) {
        let lang = self.lang;
        match target {
            NavTarget::Tool { tool_id, .. } => {
                if let Some(entry) = self.services.gui_tools.find_nav_entry(target, lang) {
                    (
                        entry.label,
                        crate::shared::components::tool_icon_to_icon_name(entry.icon),
                    )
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
}
