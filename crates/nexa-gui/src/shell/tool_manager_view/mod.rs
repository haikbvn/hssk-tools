use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::resizable::ResizableState;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Subscription, Window,
};
use nexa_app::{ManagedToolSnapshot, MoveDirection};
use nexa_platform::events::Language;
use nexa_sdk::ToolCategory;

use crate::i18n::{TextKey, tr};

mod detail_pane;
mod render;
mod reset_dialog;
#[cfg(test)]
mod tests;

/// Filter tab inside [`ToolManagerView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolFilterTab {
    #[default]
    All,
    Enabled,
    Disabled,
    Pinned,
}

/// Elide the middle of a filesystem path to at most `max_chars` characters while keeping the
/// root prefix and trailing folder name intact.
pub fn elide_path_middle(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 5 {
        return text.to_string();
    }
    let keep = max_chars - 1;
    let head = keep / 2;
    let tail = keep - head;
    let prefix: String = chars[..head].iter().collect();
    let suffix: String = chars[chars.len() - tail..].iter().collect();
    format!("{prefix}…{suffix}")
}

/// Compute `(can_move_up, can_move_down)` for every tool snapshot in memory, matching
/// `ToolManagementService::can_move_in_sidebar` semantics without querying SQLite:
/// disabled tools return `(false, false)`, pinned enabled tools share a single `Pinned` group,
/// and unpinned enabled tools are grouped by `ToolCategory`, each ordered by
/// `(sort_order.unwrap_or(i64::MAX), registration_index)`.
pub(crate) fn compute_move_caps(snaps: &[ManagedToolSnapshot]) -> HashMap<String, (bool, bool)> {
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum SidebarGroup {
        Pinned,
        Category(ToolCategory),
    }

    let mut caps = HashMap::with_capacity(snaps.len());
    let mut groups: HashMap<SidebarGroup, Vec<(&str, i64, usize)>> = HashMap::new();

    for snap in snaps {
        if !snap.enabled {
            caps.insert(snap.id().to_string(), (false, false));
            continue;
        }
        let key = if snap.pinned {
            SidebarGroup::Pinned
        } else {
            SidebarGroup::Category(snap.category())
        };
        groups.entry(key).or_default().push((
            snap.id(),
            snap.sort_order.unwrap_or(i64::MAX),
            snap.registration_index,
        ));
    }

    for mut peers in groups.into_values() {
        peers.sort_by_key(|&(_, sort_order, reg_idx)| (sort_order, reg_idx));
        let len = peers.len();
        for (pos, (id, _, _)) in peers.into_iter().enumerate() {
            caps.insert(id.to_string(), (pos > 0, pos + 1 < len));
        }
    }

    caps
}

/// Filter [`ManagedToolSnapshot`]s by active [`ToolFilterTab`], optional [`ToolCategory`], and
/// case-insensitive search query matching `id`, `cli_command`, `display_name`, `description`, and
/// workflow IDs/names.
pub fn filter_managed_tools<'a>(
    snapshots: &'a [ManagedToolSnapshot],
    tab: ToolFilterTab,
    category_filter: Option<ToolCategory>,
    query: &str,
) -> Vec<&'a ManagedToolSnapshot> {
    let needle = query.trim().to_lowercase();
    snapshots
        .iter()
        .filter(|snap| match tab {
            ToolFilterTab::All => true,
            ToolFilterTab::Enabled => snap.enabled,
            ToolFilterTab::Disabled => !snap.enabled,
            ToolFilterTab::Pinned => snap.pinned,
        })
        .filter(|snap| category_filter.is_none_or(|cat| snap.category() == cat))
        .filter(|snap| {
            if needle.is_empty() {
                return true;
            }
            snap.id().to_lowercase().contains(&needle)
                || snap.cli_command().to_lowercase().contains(&needle)
                || snap.display_name.to_lowercase().contains(&needle)
                || snap.description.to_lowercase().contains(&needle)
                || snap.workflows.iter().any(|wf| {
                    wf.id.to_lowercase().contains(&needle)
                        || wf.display_name.to_lowercase().contains(&needle)
                })
        })
        .collect()
}

pub(super) fn resolve_list_key_next_id(
    filtered_ids: &[&str],
    current_id: Option<&str>,
    key: &str,
) -> Option<String> {
    if filtered_ids.is_empty() {
        return None;
    }
    let effective_ix = current_id
        .and_then(|id| filtered_ids.iter().position(|fid| *fid == id))
        .unwrap_or(0);
    match key {
        "up" => Some(filtered_ids[effective_ix.saturating_sub(1)].to_string()),
        "down" => Some(filtered_ids[(effective_ix + 1).min(filtered_ids.len() - 1)].to_string()),
        "home" => Some(filtered_ids[0].to_string()),
        "end" => Some(filtered_ids[filtered_ids.len() - 1].to_string()),
        "enter" => Some(filtered_ids[effective_ix].to_string()),
        _ => None,
    }
}

/// Semantic events emitted by [`ToolManagerView`] to `WorkspaceShellView`.
#[derive(Debug, Clone)]
pub enum ToolManagerEvent {
    OpenTool {
        tool_id: String,
        workflow_id: Option<String>,
    },
    ToggleEnabled {
        tool_id: String,
        enabled: bool,
    },
    TogglePinned {
        tool_id: String,
        pinned: bool,
    },
    MoveInSidebar {
        tool_id: String,
        dir: MoveDirection,
    },
    OpenAuthDialog(String),
    SignOutTool(String),
    ClearCache(String),
    ResetPreferences {
        tool_id: String,
        clear_session: bool,
    },
    OpenGuide(String),
    OpenFolder(PathBuf),
}

/// Master–detail tool curation, capability inspection, auth overview, and safe maintenance view.
pub struct ToolManagerView {
    pub(super) lang: Language,
    pub(super) snapshots: Vec<ManagedToolSnapshot>,
    pub(super) move_caps: HashMap<String, (bool, bool)>,
    pub(super) busy_tools: HashSet<String>,
    pub(super) selected_tool_id: Option<String>,
    pub(super) filter_tab: ToolFilterTab,
    pub(super) category_filter: Option<ToolCategory>,
    pub(super) search_input: Entity<InputState>,
    pub(super) split_state: Entity<ResizableState>,
    pub(super) search_query: String,
    pub(super) list_focus_handle: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ToolManagerEvent> for ToolManagerView {}

impl ToolManagerView {
    pub fn new(
        lang: Language,
        initial_snapshots: Vec<ManagedToolSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = tr(lang, TextKey::ToolMgrSearchPlaceholder);
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .clean_on_escape()
        });
        let sub_search = cx.subscribe_in(
            &search_input,
            window,
            |this, entity, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.search_query = entity.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let split_state = cx.new(|_| ResizableState::default());

        let mut view = Self {
            lang,
            snapshots: Vec::new(),
            move_caps: HashMap::new(),
            busy_tools: HashSet::new(),
            selected_tool_id: None,
            filter_tab: ToolFilterTab::All,
            category_filter: None,
            search_input,
            split_state,
            search_query: String::new(),
            list_focus_handle: cx.focus_handle().tab_stop(true),
            _subs: vec![sub_search],
        };
        view.apply_snapshots_inner(initial_snapshots);
        view
    }

    pub fn set_language(&mut self, lang: Language, window: &mut Window, cx: &mut Context<Self>) {
        if self.lang != lang {
            self.lang = lang;
            let placeholder = tr(lang, TextKey::ToolMgrSearchPlaceholder);
            self.search_input.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
            });
            cx.notify();
        }
    }

    pub fn set_busy_tools(&mut self, busy_tools: HashSet<String>, cx: &mut Context<Self>) {
        if self.busy_tools != busy_tools {
            self.busy_tools = busy_tools;
            cx.notify();
        }
    }

    /// Apply preloaded snapshots pushed from `WorkspaceShellView`, computing sidebar move
    /// capabilities in memory with zero SQLite queries.
    pub fn apply_snapshots(&mut self, snaps: Vec<ManagedToolSnapshot>, cx: &mut Context<Self>) {
        self.apply_snapshots_inner(snaps);
        cx.notify();
    }

    fn apply_snapshots_inner(&mut self, snaps: Vec<ManagedToolSnapshot>) {
        self.move_caps = compute_move_caps(&snaps);
        self.snapshots = snaps;

        let selection_valid = self
            .selected_tool_id
            .as_deref()
            .is_some_and(|id| self.snapshots.iter().any(|s| s.id() == id));
        if !selection_valid {
            self.selected_tool_id = self.snapshots.first().map(|s| s.id().to_string());
        }
    }

    pub(super) fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_tab = ToolFilterTab::All;
        self.category_filter = None;
        self.search_query.clear();
        self.search_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    pub(super) fn summary_text(&self) -> String {
        let enabled = self.snapshots.iter().filter(|s| s.enabled).count();
        let total = self.snapshots.len();
        match self.lang {
            Language::Vi => format!("· Đang bật {enabled}/{total} công cụ"),
            Language::En => format!("· {enabled} enabled of {total}"),
        }
    }

    pub(super) fn handle_list_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let filtered: Vec<(String, bool)> = filter_managed_tools(
            &self.snapshots,
            self.filter_tab,
            self.category_filter,
            &self.search_query,
        )
        .into_iter()
        .map(|s| (s.id().to_string(), s.enabled))
        .collect();
        if filtered.is_empty() {
            return;
        }

        let filtered_ids: Vec<&str> = filtered.iter().map(|(id, _)| id.as_str()).collect();
        let key = event.keystroke.key.as_str();
        let Some(target_id) =
            resolve_list_key_next_id(&filtered_ids, self.selected_tool_id.as_deref(), key)
        else {
            return;
        };

        match key {
            "up" | "down" | "home" | "end" => {
                self.selected_tool_id = Some(target_id);
                cx.stop_propagation();
                cx.notify();
            }
            "enter"
                if filtered
                    .iter()
                    .any(|(id, enabled)| id == &target_id && *enabled) =>
            {
                cx.stop_propagation();
                cx.emit(ToolManagerEvent::OpenTool {
                    tool_id: target_id,
                    workflow_id: None,
                });
            }
            _ => {}
        }
    }
}
