use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{ResizableState, h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, ThemeStyled as _, WindowExt as _,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Render,
    Role, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, relative, rems,
};
use nexa_app::{ManagedToolSnapshot, MoveDirection};
use nexa_platform::events::Language;
use nexa_sdk::{AuthRequirement, ToolAuthStatus, ToolCategory};

use crate::i18n::{TextKey, format_ttl, tr};
use crate::shared::components::{
    EmptyState, PageHeader, StatusBadge, tool_category_title_key, tool_icon_to_icon_name,
};
use crate::shared::theme::{SemanticTone, dialog_width, recessed_bg, scaled_px};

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

fn resolve_list_key_next_id(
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

struct ResetConfirmState {
    lang: Language,
    body: String,
    preserved_note: String,
    has_provider_auth: bool,
    clear_session: bool,
}

impl Render for ResetConfirmState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .line_height(relative(1.45))
                    .text_color(theme.foreground)
                    .child(self.body.clone()),
            )
            .child(
                div()
                    .p_2p5()
                    .rounded(theme.radius_tokens().md)
                    .border_1()
                    .border_color(theme.border)
                    .bg(recessed_bg(theme))
                    .text_xs()
                    .line_height(relative(1.45))
                    .text_color(theme.muted_foreground)
                    .child(self.preserved_note.clone()),
            )
            .when(self.has_provider_auth, |col| {
                col.child(
                    Checkbox::new("tool-mgr-reset-session")
                        .label(tr(lang, TextKey::ToolMgrResetChkSession))
                        .checked(self.clear_session)
                        .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                            this.clear_session = *checked;
                            cx.notify();
                        })),
                )
            })
    }
}

/// Master–detail tool curation, capability inspection, auth overview, and safe maintenance view.
pub struct ToolManagerView {
    lang: Language,
    snapshots: Vec<ManagedToolSnapshot>,
    move_caps: HashMap<String, (bool, bool)>,
    busy_tools: HashSet<String>,
    selected_tool_id: Option<String>,
    filter_tab: ToolFilterTab,
    category_filter: Option<ToolCategory>,
    search_input: Entity<InputState>,
    split_state: Entity<ResizableState>,
    search_query: String,
    list_focus_handle: FocusHandle,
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

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_tab = ToolFilterTab::All;
        self.category_filter = None;
        self.search_query.clear();
        self.search_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    fn summary_text(&self) -> String {
        let enabled = self.snapshots.iter().filter(|s| s.enabled).count();
        let total = self.snapshots.len();
        match self.lang {
            Language::Vi => format!("· Đang bật {enabled}/{total} công cụ"),
            Language::En => format!("· {enabled} enabled of {total}"),
        }
    }

    fn handle_list_key_down(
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

    fn open_reset_confirmation(
        &mut self,
        snap: &ManagedToolSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let lang = self.lang;
        let tool_id = snap.id().to_string();
        let tool_name = snap.display_name.clone();
        let has_provider_auth = matches!(snap.auth(), AuthRequirement::Provider { .. });
        let title = match lang {
            Language::Vi => format!("Đặt lại tuỳ chọn {tool_name}?"),
            Language::En => format!("Reset {tool_name} preferences?"),
        };

        let dlg_state = cx.new(|_| ResetConfirmState {
            lang,
            body: tr(lang, TextKey::ToolMgrResetDlgBody).to_string(),
            preserved_note: tr(lang, TextKey::ToolMgrResetDlgPreservedNote).to_string(),
            has_provider_auth,
            clear_session: false,
        });

        let view_weak = cx.entity().downgrade();
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let initial_focus = std::rc::Rc::new(std::cell::Cell::new(true));

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                cancel_focus.focus(window, cx);
            }
            let focus_no = cancel_focus.clone();
            let dlg_for_reset = dlg_state.clone();
            let view_for_reset = view_weak.clone();
            let tid_for_reset = tool_id.clone();

            dialog
                .title(title.clone())
                // Documented API exception: Dialog::width requires Pixels.
                .width(dialog_width(460.0, window))
                .centered()
                .overlay_closable(false)
                .close_button(false)
                .keyboard(true)
                .on_ok(move |_, _, _| false)
                .child(dlg_state.clone())
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("tool-mgr-reset-cancel")
                                .secondary()
                                .track_focus(&focus_no)
                                .label(tr(lang, TextKey::BtnCancel))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("tool-mgr-reset-confirm")
                                .danger()
                                .icon(IconName::RotateCcw)
                                .label(tr(lang, TextKey::ToolMgrResetBtnConfirm))
                                .on_click(move |_, window, cx| {
                                    let clear_session = dlg_for_reset.read(cx).clear_session;
                                    window.close_dialog(cx);
                                    let _ = view_for_reset.update(cx, |_, cx| {
                                        cx.emit(ToolManagerEvent::ResetPreferences {
                                            tool_id: tid_for_reset.clone(),
                                            clear_session,
                                        });
                                    });
                                }),
                        ),
                )
        });
    }

    fn render_master_list(
        &self,
        filtered: &[&ManagedToolSnapshot],
        selected_id: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let border = theme.border;
        let hover_bg = theme.secondary_hover;
        let selected_bg = theme.sidebar_accent;
        let is_list_focused = self.list_focus_handle.is_focused(window)
            && window.is_window_active()
            && !filtered.is_empty();
        let has_filters = self.filter_tab != ToolFilterTab::All
            || self.category_filter.is_some()
            || !self.search_query.trim().is_empty();

        let list_body = if filtered.is_empty() {
            let mut empty = EmptyState::new(
                IconName::SlidersHorizontal,
                tr(lang, TextKey::ToolMgrEmptyListTitle),
            )
            .description(tr(lang, TextKey::ToolMgrEmptyListDesc));
            if has_filters {
                empty = empty.action(
                    Button::new("tool-mgr-clear-filters")
                        .secondary()
                        .compact()
                        .small()
                        .label(tr(lang, TextKey::ToolMgrClearFilters))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.clear_filters(window, cx);
                        })),
                );
            }
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(empty)
                .into_any_element()
        } else {
            v_flex()
                .p_2()
                .gap_1()
                .children(filtered.iter().map(|snap| {
                    let tid = snap.id().to_string();
                    let tid_select = tid.clone();
                    let tid_toggle = tid.clone();
                    let is_selected = selected_id == Some(snap.id());
                    let is_busy = self.busy_tools.contains(snap.id());
                    let enabled = snap.enabled;
                    let pinned = snap.pinned;
                    let icon_name = tool_icon_to_icon_name(snap.icon());
                    let busy_tip = tr(lang, TextKey::ToolMgrTipBusyToggle);

                    h_flex()
                        .id(ElementId::Name(format!("tool-row-{tid}").into()))
                        .role(Role::ListItem)
                        .aria_label(snap.display_name.clone())
                        .aria_selected(is_selected)
                        .w_full()
                        .items_center()
                        .gap_2p5()
                        .px_2p5()
                        .py_2()
                        .rounded(theme.radius_tokens().md)
                        .bg(if is_selected {
                            selected_bg
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .when(is_selected && is_list_focused, |el| {
                            el.focus_ring_style(window, cx)
                        })
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_bg)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.selected_tool_id = Some(tid_select.clone());
                            this.list_focus_handle.focus(window, cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .size_7()
                                .flex_shrink_0()
                                .rounded(theme.radius_tokens().sm)
                                .border_1()
                                .border_color(border)
                                .bg(recessed_bg(theme))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(icon_name).with_size(Size::Small).text_color(
                                    if enabled {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground.alpha(0.55)
                                    },
                                )),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(if is_selected {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if enabled {
                                                    theme.foreground
                                                } else {
                                                    theme.muted_foreground
                                                })
                                                .child(snap.display_name.clone()),
                                        )
                                        .when(pinned, |row| {
                                            row.child(
                                                div()
                                                    .px_1p5()
                                                    .py(rems(0.0625))
                                                    .rounded(theme.radius_full())
                                                    .bg(theme.muted)
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .whitespace_nowrap()
                                                    .child(tr(lang, TextKey::ToolMgrBadgePinned)),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(snap.description.clone()),
                                ),
                        )
                        .child(
                            div()
                                .id(ElementId::Name(format!("tool-switch-wrap-{tid}").into()))
                                .flex_shrink_0()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(|_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .when(is_busy, |el| {
                                    el.tooltip(move |window, cx| {
                                        Tooltip::new(busy_tip).build(window, cx)
                                    })
                                })
                                .child(
                                    Switch::new(ElementId::Name(
                                        format!("tool-switch-{tid}").into(),
                                    ))
                                    .checked(enabled)
                                    .disabled(is_busy)
                                    .accessibility_label(snap.display_name.clone())
                                    .on_change(cx.listener(move |_this, next: &bool, _, cx| {
                                        cx.emit(ToolManagerEvent::ToggleEnabled {
                                            tool_id: tid_toggle.clone(),
                                            enabled: *next,
                                        });
                                    })),
                                ),
                        )
                }))
                .into_any_element()
        };

        v_flex().size_full().min_h_0().child(
            div()
                .id("tool-mgr-list-scroll")
                .track_focus(&self.list_focus_handle)
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .on_key_down(cx.listener(Self::handle_list_key_down))
                .child(list_body),
        )
    }

    fn render_inspector(
        &self,
        snap: Option<&ManagedToolSnapshot>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;

        let Some(snap) = snap else {
            return div()
                .flex_1()
                .h_full()
                .min_w_0()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    EmptyState::new(
                        IconName::SlidersHorizontal,
                        tr(lang, TextKey::ToolMgrEmptyInspectorTitle),
                    )
                    .description(tr(lang, TextKey::ToolMgrEmptyInspectorDesc)),
                )
                .into_any_element();
        };

        let tool_id = snap.id().to_string();
        let enabled = snap.enabled;
        let pinned = snap.pinned;
        let is_busy = self.busy_tools.contains(snap.id());
        let (can_up, can_down) = self
            .move_caps
            .get(snap.id())
            .copied()
            .unwrap_or((false, false));

        let border = theme.border;
        let recessed = recessed_bg(theme);
        let radius_lg = theme.radius_tokens().lg;
        let mono_font = theme.mono_font_family.clone();

        let status_badge = if enabled {
            StatusBadge::new(
                tr(lang, TextKey::ToolMgrBadgeEnabled),
                SemanticTone::Success,
            )
            .dot()
        } else {
            StatusBadge::new(tr(lang, TextKey::ToolMgrBadgeDisabled), SemanticTone::Muted).dot()
        };

        // Identity + Action Row
        let tid_open = tool_id.clone();
        let tid_pin = tool_id.clone();
        let tid_up = tool_id.clone();
        let tid_down = tool_id.clone();
        let tid_guide = tool_id.clone();
        let view_menu = cx.entity().downgrade();

        let identity_header = h_flex()
            .w_full()
            .flex_wrap()
            .items_start()
            .justify_between()
            .gap_3()
            .child(
                h_flex()
                    .flex_1()
                    .min_w(rems(14.0))
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .size_10()
                            .flex_shrink_0()
                            .rounded(radius_lg)
                            .border_1()
                            .border_color(border)
                            .bg(recessed)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(tool_icon_to_icon_name(snap.icon()))
                                    .with_size(Size::Medium)
                                    .text_color(if enabled {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child(snap.display_name.clone()),
                                    )
                                    .child(status_badge)
                                    .when(pinned, |row| {
                                        row.child(
                                            div()
                                                .px_2()
                                                .py(rems(0.125))
                                                .rounded(theme.radius_full())
                                                .bg(theme.muted)
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(tr(lang, TextKey::ToolMgrBadgePinned)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .line_height(relative(1.45))
                                    .text_color(theme.muted_foreground)
                                    .child(snap.description.clone()),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .child(
                        Button::new("tool-mgr-open")
                            .compact()
                            .small()
                            .icon(IconName::ArrowRight)
                            .label(tr(lang, TextKey::ToolMgrBtnOpen))
                            .disabled(!enabled)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ToolManagerEvent::OpenTool {
                                    tool_id: tid_open.clone(),
                                    workflow_id: None,
                                });
                            })),
                    )
                    .child(
                        Button::new("tool-mgr-pin")
                            .secondary()
                            .compact()
                            .small()
                            .icon(if pinned {
                                IconName::PinOff
                            } else {
                                IconName::Pin
                            })
                            .label(tr(
                                lang,
                                if pinned {
                                    TextKey::ToolMgrBtnUnpin
                                } else {
                                    TextKey::ToolMgrBtnPin
                                },
                            ))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ToolManagerEvent::TogglePinned {
                                    tool_id: tid_pin.clone(),
                                    pinned: !pinned,
                                });
                            })),
                    )
                    .child(
                        Button::new("tool-mgr-more")
                            .ghost()
                            .compact()
                            .small()
                            .icon(IconName::Ellipsis)
                            .tooltip(tr(lang, TextKey::ToolMgrOverflowTip))
                            .accessibility_label(tr(lang, TextKey::ToolMgrOverflowTip))
                            .dropdown_menu(move |menu, _, _| {
                                let v_up = view_menu.clone();
                                let v_down = view_menu.clone();
                                let v_guide = view_menu.clone();
                                let id_up = tid_up.clone();
                                let id_down = tid_down.clone();
                                let id_guide = tid_guide.clone();
                                menu.item(
                                    PopupMenuItem::new(tr(lang, TextKey::ToolMgrBtnMoveUp))
                                        .disabled(!can_up)
                                        .on_click(move |_, _, cx| {
                                            let _ = v_up.update(cx, |_, cx| {
                                                cx.emit(ToolManagerEvent::MoveInSidebar {
                                                    tool_id: id_up.clone(),
                                                    dir: MoveDirection::Up,
                                                });
                                            });
                                        }),
                                )
                                .item(
                                    PopupMenuItem::new(tr(lang, TextKey::ToolMgrBtnMoveDown))
                                        .disabled(!can_down)
                                        .on_click(move |_, _, cx| {
                                            let _ = v_down.update(cx, |_, cx| {
                                                cx.emit(ToolManagerEvent::MoveInSidebar {
                                                    tool_id: id_down.clone(),
                                                    dir: MoveDirection::Down,
                                                });
                                            });
                                        }),
                                )
                                .separator()
                                .item(
                                    PopupMenuItem::new(tr(lang, TextKey::ToolMgrBtnOpenGuide))
                                        .icon(Icon::new(IconName::BookOpen))
                                        .on_click(move |_, _, cx| {
                                            let _ = v_guide.update(cx, |_, cx| {
                                                cx.emit(ToolManagerEvent::OpenGuide(
                                                    id_guide.clone(),
                                                ));
                                            });
                                        }),
                                )
                            }),
                    ),
            );

        // Capabilities & Workflows section
        let caps = snap.capabilities();
        let connectivity = match (caps.runs_offline, caps.uses_network) {
            (true, true) => tr(lang, TextKey::ToolMgrValOfflineAndNetwork),
            (true, false) => tr(lang, TextKey::ToolMgrValOffline),
            (false, true) => tr(lang, TextKey::ToolMgrValNetwork),
            (false, false) => tr(lang, TextKey::ToolMgrValOffline),
        };
        let cli_text = format!("nexa {}", snap.cli_command());
        let cli_copy = cli_text.clone();

        let capabilities_section = v_flex()
            .gap_2()
            .child(section_heading(
                tr(lang, TextKey::ToolMgrSecCapabilities),
                theme.muted_foreground,
            ))
            .child(
                v_flex()
                    .rounded(radius_lg)
                    .border_1()
                    .border_color(border)
                    .bg(recessed)
                    .child(inspector_row(
                        tr(lang, TextKey::ToolMgrLblCategory),
                        true,
                        theme.muted_foreground,
                        border,
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(tr(lang, tool_category_title_key(snap.category()))),
                    ))
                    .child(inspector_row(
                        tr(lang, TextKey::ToolMgrLblConnectivity),
                        true,
                        theme.muted_foreground,
                        border,
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(connectivity),
                    ))
                    .child(inspector_row(
                        tr(lang, TextKey::ToolMgrLblCli),
                        !snap.workflows.is_empty(),
                        theme.muted_foreground,
                        border,
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(cli_text),
                            )
                            .child(
                                Clipboard::new("tool-mgr-copy-cli")
                                    .xsmall()
                                    .tooltip(tr(lang, TextKey::ToolMgrTipCopyCli))
                                    .accessibility_label(tr(lang, TextKey::ToolMgrTipCopyCli))
                                    .value(cli_copy),
                            ),
                    ))
                    .when(!snap.workflows.is_empty(), |card| {
                        let wf_len = snap.workflows.len();
                        card.children(snap.workflows.iter().enumerate().map(|(ix, wf)| {
                            let is_last = ix + 1 == wf_len;
                            let tid_wf = tool_id.clone();
                            let wid = wf.id.clone();
                            h_flex()
                                .id(ElementId::Name(
                                    format!("tool-mgr-wf-{tool_id}-{}", wf.id).into(),
                                ))
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_3p5()
                                .py_2p5()
                                .when(!is_last, |el| el.border_b_1().border_color(border))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Icon::new(tool_icon_to_icon_name(wf.icon))
                                                .with_size(Size::XSmall)
                                                .text_color(theme.muted_foreground),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme.foreground)
                                                        .truncate()
                                                        .child(wf.display_name.clone()),
                                                )
                                                .when(!wf.description.is_empty(), |col| {
                                                    col.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .truncate()
                                                            .child(wf.description.clone()),
                                                    )
                                                }),
                                        ),
                                )
                                .child(
                                    Button::new(ElementId::Name(
                                        format!("tool-mgr-wf-open-{tool_id}-{}", wf.id).into(),
                                    ))
                                    .secondary()
                                    .compact()
                                    .xsmall()
                                    .label(tr(lang, TextKey::ToolMgrBtnOpen))
                                    .disabled(!enabled)
                                    .on_click(cx.listener(
                                        move |_, _, _, cx| {
                                            cx.emit(ToolManagerEvent::OpenTool {
                                                tool_id: tid_wf.clone(),
                                                workflow_id: Some(wid.clone()),
                                            });
                                        },
                                    )),
                                )
                        }))
                    })
                    .when(snap.workflows.is_empty(), |card| {
                        card.child(
                            div()
                                .px_3p5()
                                .py_2p5()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(tr(lang, TextKey::ToolMgrNoWorkflows)),
                        )
                    }),
            );

        // Conditional Authentication section (AuthRequirement::Provider only)
        let auth_section = match snap.auth() {
            AuthRequirement::None => None,
            AuthRequirement::Provider { provider_name, .. } => {
                let (tone, status_label, account_summary, has_session) = match &snap.auth_status {
                    ToolAuthStatus::Authenticated {
                        identity,
                        organization,
                        expires_in_secs,
                    } => {
                        let tone = match expires_in_secs {
                            Some(s) if *s <= 0 => SemanticTone::Danger,
                            Some(s) if *s <= 300 => SemanticTone::Warning,
                            _ => SemanticTone::Success,
                        };
                        let label = match expires_in_secs {
                            Some(s) if *s <= 0 => tr(lang, TextKey::SessionExpired),
                            Some(s) if *s <= 300 => tr(lang, TextKey::SessionExpiring),
                            _ => tr(lang, TextKey::SessionOnline),
                        };
                        let mut parts = Vec::new();
                        if let Some(org) = organization.as_deref().filter(|s| !s.is_empty()) {
                            parts.push(org.to_string());
                        }
                        if let Some(id) = identity.as_deref().filter(|s| !s.is_empty()) {
                            parts.push(id.to_string());
                        }
                        if expires_in_secs.is_some() {
                            parts.push(format_ttl(lang, *expires_in_secs));
                        }
                        let summary = if parts.is_empty() {
                            "—".to_string()
                        } else {
                            parts.join(" · ")
                        };
                        (tone, label, summary, true)
                    }
                    ToolAuthStatus::Expired { identity } => {
                        let summary = identity.clone().unwrap_or_else(|| "—".to_string());
                        (
                            SemanticTone::Danger,
                            tr(lang, TextKey::SessionExpired),
                            summary,
                            true,
                        )
                    }
                    ToolAuthStatus::SignedOut => (
                        SemanticTone::Muted,
                        tr(lang, TextKey::SessionOffline),
                        tr(lang, TextKey::PhNotLoggedIn).to_string(),
                        false,
                    ),
                    ToolAuthStatus::NotRequired => {
                        (SemanticTone::Muted, "—", "—".to_string(), false)
                    }
                };

                let tid_auth = tool_id.clone();
                let tid_signout = tool_id.clone();

                Some(
                    v_flex()
                        .gap_2()
                        .child(section_heading(
                            tr(lang, TextKey::ToolMgrSecAuth),
                            theme.muted_foreground,
                        ))
                        .child(
                            v_flex()
                                .rounded(radius_lg)
                                .border_1()
                                .border_color(border)
                                .bg(recessed)
                                .child(inspector_row(
                                    tr(lang, TextKey::ToolMgrLblProvider),
                                    true,
                                    theme.muted_foreground,
                                    border,
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.foreground)
                                        .child(provider_name),
                                ))
                                .child(inspector_row(
                                    tr(lang, TextKey::ToolMgrLblAuthStatus),
                                    true,
                                    theme.muted_foreground,
                                    border,
                                    StatusBadge::new(status_label, tone).dot(),
                                ))
                                .child(inspector_row(
                                    tr(lang, TextKey::ToolMgrLblAccount),
                                    true,
                                    theme.muted_foreground,
                                    border,
                                    div()
                                        .text_xs()
                                        .text_color(theme.foreground)
                                        .truncate()
                                        .child(account_summary),
                                ))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_end()
                                        .gap_2()
                                        .px_3p5()
                                        .py_2p5()
                                        .when(has_session, |row| {
                                            row.child(
                                                Button::new("tool-mgr-sign-out")
                                                    .secondary()
                                                    .compact()
                                                    .small()
                                                    .label(tr(lang, TextKey::ToolMgrBtnSignOut))
                                                    .disabled(is_busy)
                                                    .on_click(cx.listener(move |_, _, _, cx| {
                                                        cx.emit(ToolManagerEvent::SignOutTool(
                                                            tid_signout.clone(),
                                                        ));
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new("tool-mgr-auth-dialog")
                                                .secondary()
                                                .compact()
                                                .small()
                                                .icon(IconName::KeyRound)
                                                .label(tr(
                                                    lang,
                                                    if has_session {
                                                        TextKey::ToolMgrBtnSwitchAccount
                                                    } else {
                                                        TextKey::ToolMgrBtnSignIn
                                                    },
                                                ))
                                                .disabled(is_busy)
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.emit(ToolManagerEvent::OpenAuthDialog(
                                                        tid_auth.clone(),
                                                    ));
                                                })),
                                        ),
                                ),
                        ),
                )
            }
        };

        // Maintenance & Reset section
        let tid_cache = tool_id.clone();
        let snap_for_reset = snap.clone();
        let maintenance_section = v_flex()
            .gap_2()
            .child(section_heading(
                tr(lang, TextKey::ToolMgrSecMaintenance),
                theme.muted_foreground,
            ))
            .child(
                v_flex()
                    .rounded(radius_lg)
                    .border_1()
                    .border_color(border)
                    .bg(recessed)
                    .child(inspector_row(
                        tr(lang, TextKey::ToolMgrLblCachedCatalogs),
                        true,
                        theme.muted_foreground,
                        border,
                        div()
                            .font_family(mono_font.clone())
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(snap.cached_catalog_count.to_string()),
                    ))
                    .child(inspector_row(
                        tr(lang, TextKey::ToolMgrLblKvEntries),
                        true,
                        theme.muted_foreground,
                        border,
                        div()
                            .font_family(mono_font)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(snap.kv_entry_count.to_string()),
                    ))
                    .child(self.directory_row(
                        &tool_id,
                        "config-dir",
                        tr(lang, TextKey::ToolMgrLblConfigDir),
                        &snap.config_dir,
                        true,
                        cx,
                    ))
                    .child(self.directory_row(
                        &tool_id,
                        "output-dir",
                        tr(lang, TextKey::ToolMgrLblOutputDir),
                        &snap.output_dir,
                        true,
                        cx,
                    ))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .px_3p5()
                            .py_2p5()
                            .child(
                                Button::new("tool-mgr-clear-cache")
                                    .secondary()
                                    .compact()
                                    .small()
                                    .icon(IconName::Trash)
                                    .label(tr(lang, TextKey::ToolMgrBtnClearCache))
                                    .disabled(is_busy || snap.cached_catalog_count == 0)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(ToolManagerEvent::ClearCache(tid_cache.clone()));
                                    })),
                            )
                            .child(
                                Button::new("tool-mgr-reset-prefs")
                                    .danger()
                                    .outline()
                                    .compact()
                                    .small()
                                    .icon(IconName::RotateCcw)
                                    .label(tr(lang, TextKey::ToolMgrBtnResetPrefs))
                                    .disabled(is_busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_reset_confirmation(&snap_for_reset, window, cx);
                                    })),
                            ),
                    ),
            );

        div()
            .id("tool-mgr-inspector-scroll")
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(46.0))
                    .p_5()
                    .gap_5()
                    .child(identity_header)
                    .child(capabilities_section)
                    .when_some(auth_section, |col, sec| col.child(sec))
                    .child(maintenance_section),
            )
            .into_any_element()
    }

    fn directory_row(
        &self,
        tool_id: &str,
        row_key: &'static str,
        label: &'static str,
        path: &Path,
        border_bottom: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.lang;
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let border = theme.border;
        let mono_font = theme.mono_font_family.clone();

        let full_path = path.display().to_string();
        let display_path = elide_path_middle(&full_path, 44);
        let tip_path = full_path.clone();
        let copy_tip = tr(lang, TextKey::ToolMgrTipCopyPath);
        let open_tip = tr(lang, TextKey::ToolMgrTipOpenFolder);
        let open_path = path.to_path_buf();

        inspector_row(
            label,
            border_bottom,
            muted_fg,
            border,
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_end()
                .gap_1p5()
                .child(
                    div()
                        .id(ElementId::Name(
                            format!("tool-mgr-{tool_id}-{row_key}-path").into(),
                        ))
                        .min_w_0()
                        .truncate()
                        .font_family(mono_font)
                        .text_xs()
                        .text_color(muted_fg)
                        .tooltip(move |window, cx| Tooltip::new(tip_path.clone()).build(window, cx))
                        .child(display_path),
                )
                .child(
                    Clipboard::new(ElementId::Name(
                        format!("tool-mgr-{tool_id}-{row_key}-copy").into(),
                    ))
                    .xsmall()
                    .tooltip(copy_tip)
                    .accessibility_label(copy_tip)
                    .value(full_path),
                )
                .child(
                    Button::new(ElementId::Name(
                        format!("tool-mgr-{tool_id}-{row_key}-open").into(),
                    ))
                    .ghost()
                    .compact()
                    .xsmall()
                    .flex_shrink_0()
                    .icon(IconName::FolderOpen)
                    .tooltip(open_tip)
                    .accessibility_label(open_tip)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ToolManagerEvent::OpenFolder(open_path.clone()));
                    })),
                ),
        )
    }
}

impl Render for ToolManagerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let border = theme.border;
        let recessed = recessed_bg(theme);

        let filtered = filter_managed_tools(
            &self.snapshots,
            self.filter_tab,
            self.category_filter,
            &self.search_query,
        );
        let selected_snap = self
            .selected_tool_id
            .as_deref()
            .and_then(|id| filtered.iter().copied().find(|s| s.id() == id))
            .or_else(|| filtered.first().copied());
        let selected_id = selected_snap.map(|s| s.id());

        let selected_tab_ix = match self.filter_tab {
            ToolFilterTab::All => 0,
            ToolFilterTab::Enabled => 1,
            ToolFilterTab::Disabled => 2,
            ToolFilterTab::Pinned => 3,
        };
        let filter_tabs = TabBar::new("tool-mgr-filter-tabs")
            .segmented()
            .with_size(Size::Small)
            .selected_index(selected_tab_ix)
            .child(Tab::new().label(tr(lang, TextKey::ToolMgrTabAll)))
            .child(Tab::new().label(tr(lang, TextKey::ToolMgrTabEnabled)))
            .child(Tab::new().label(tr(lang, TextKey::ToolMgrTabDisabled)))
            .child(Tab::new().label(tr(lang, TextKey::ToolMgrTabPinned)))
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.filter_tab = match *ix {
                    1 => ToolFilterTab::Enabled,
                    2 => ToolFilterTab::Disabled,
                    3 => ToolFilterTab::Pinned,
                    _ => ToolFilterTab::All,
                };
                cx.notify();
            }));

        let active_category = self.category_filter;
        let cat_label = match active_category {
            None => tr(lang, TextKey::ToolMgrCatAll),
            Some(cat) => tr(lang, tool_category_title_key(cat)),
        };
        let view_cat = cx.entity().downgrade();
        let category_dropdown = Button::new("tool-mgr-category-dropdown")
            .secondary()
            .compact()
            .small()
            .dropdown_caret(true)
            .label(cat_label)
            .dropdown_menu(move |mut menu, _, _| {
                for (cat_opt, key) in [
                    (None, TextKey::ToolMgrCatAll),
                    (
                        Some(ToolCategory::PortalIntegrations),
                        TextKey::NavCategoryPortalIntegrations,
                    ),
                    (
                        Some(ToolCategory::LocalUtilities),
                        TextKey::NavCategoryLocalUtilities,
                    ),
                    (
                        Some(ToolCategory::DataAndReports),
                        TextKey::NavCategoryDataAndReports,
                    ),
                ] {
                    let is_selected = active_category == cat_opt;
                    let vw = view_cat.clone();
                    menu = menu.item(
                        PopupMenuItem::new(tr(lang, key))
                            .checked(is_selected)
                            .on_click(move |_, _, cx| {
                                let _ = vw.update(cx, |this, cx| {
                                    this.category_filter = cat_opt;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });

        v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            // Header Row 1: Title + summary
            .child(
                PageHeader::new(
                    IconName::SlidersHorizontal,
                    tr(lang, TextKey::NavToolManager),
                )
                .meta(self.summary_text()),
            )
            // Header Row 2: Segmented filter tabs + search + category dropdown
            .child(
                h_flex()
                    .min_h_10()
                    .flex_shrink_0()
                    .px_4()
                    .py_1p5()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_b_1()
                    .border_color(border)
                    .child(filter_tabs)
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div().w_56().child(
                                    Input::new(&self.search_input)
                                        .with_size(Size::Small)
                                        .cleanable(true)
                                        .bg(recessed)
                                        .prefix(
                                            Icon::new(IconName::Search)
                                                .with_size(Size::XSmall)
                                                .text_color(theme.muted_foreground),
                                        ),
                                ),
                            )
                            .child(category_dropdown),
                    ),
            )
            // Resizable Master-Detail Split Body
            .child(
                div().flex_1().w_full().min_h_0().overflow_hidden().child(
                    h_resizable("tool-mgr-split")
                        .with_state(&self.split_state)
                        .child(
                            resizable_panel()
                                .size(scaled_px(300.0, window))
                                .size_range(scaled_px(240.0, window)..scaled_px(440.0, window))
                                .child(self.render_master_list(&filtered, selected_id, window, cx)),
                        )
                        .child(
                            resizable_panel()
                                .size_range(scaled_px(360.0, window)..scaled_px(2400.0, window))
                                .child(self.render_inspector(selected_snap, cx)),
                        ),
                ),
            )
    }
}

fn section_heading(title: &'static str, color: gpui_kit::Hsla) -> impl IntoElement {
    div()
        .px_1()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(title)
}

fn inspector_row(
    label: &'static str,
    border_bottom: bool,
    muted_fg: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    right: impl IntoElement,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3p5()
        .py_2p5()
        .when(border_bottom, |el| el.border_b_1().border_color(border))
        .child(
            div()
                .text_xs()
                .text_color(muted_fg)
                .flex_shrink_0()
                .child(label),
        )
        .child(div().flex_1().min_w_0().flex().justify_end().child(right))
}

#[cfg(test)]
mod tests {
    use nexa_sdk::{ToolCapabilities, ToolDescriptor, ToolIcon, WorkflowDescriptor};

    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn mock_snapshot(
        id: &'static str,
        cli_command: &'static str,
        display_name: &str,
        description: &str,
        category: ToolCategory,
        enabled: bool,
        pinned: bool,
        workflows: Vec<(&str, &str)>,
    ) -> ManagedToolSnapshot {
        ManagedToolSnapshot {
            descriptor: ToolDescriptor {
                id,
                cli_command,
                category,
                icon: ToolIcon::FileText,
                auth: AuthRequirement::None,
                capabilities: ToolCapabilities {
                    runs_offline: true,
                    uses_network: false,
                    supports_batch_jobs: false,
                    records_run_history: false,
                    has_cli: true,
                    has_gui: true,
                },
            },
            display_name: display_name.to_string(),
            description: description.to_string(),
            enabled,
            pinned,
            sort_order: None,
            registration_index: 0,
            auth_status: ToolAuthStatus::NotRequired,
            workflows: workflows
                .into_iter()
                .map(|(wid, wname)| WorkflowDescriptor {
                    id: wid.to_string(),
                    display_name: wname.to_string(),
                    description: String::new(),
                    icon: ToolIcon::FileText,
                })
                .collect(),
            cached_catalog_count: 0,
            kv_entry_count: 0,
            config_dir: PathBuf::new(),
            output_dir: PathBuf::new(),
        }
    }

    #[test]
    fn filter_managed_tools_filters_by_tab_category_and_query() {
        let snaps = vec![
            mock_snapshot(
                "portal-alpha",
                "alpha",
                "Portal Alpha Sync",
                "Batch portal upload tool",
                ToolCategory::PortalIntegrations,
                true,
                true,
                vec![("intake-wf", "Intake Workflow")],
            ),
            mock_snapshot(
                "pdf-merge",
                "pdf",
                "PDF Merger",
                "Combine local PDF files offline",
                ToolCategory::LocalUtilities,
                true,
                false,
                vec![("combine", "Combine Documents")],
            ),
            mock_snapshot(
                "csv-audit",
                "audit",
                "CSV Auditor",
                "Validate spreadsheet exports",
                ToolCategory::DataAndReports,
                false,
                true,
                vec![],
            ),
        ];

        assert_eq!(
            filter_managed_tools(&snaps, ToolFilterTab::All, None, "").len(),
            3
        );

        let enabled: Vec<&str> = filter_managed_tools(&snaps, ToolFilterTab::Enabled, None, "")
            .into_iter()
            .map(ManagedToolSnapshot::id)
            .collect();
        assert_eq!(enabled, vec!["portal-alpha", "pdf-merge"]);

        let disabled: Vec<&str> = filter_managed_tools(&snaps, ToolFilterTab::Disabled, None, "")
            .into_iter()
            .map(ManagedToolSnapshot::id)
            .collect();
        assert_eq!(disabled, vec!["csv-audit"]);

        let pinned: Vec<&str> = filter_managed_tools(&snaps, ToolFilterTab::Pinned, None, "")
            .into_iter()
            .map(ManagedToolSnapshot::id)
            .collect();
        assert_eq!(pinned, vec!["portal-alpha", "csv-audit"]);

        // Category filter
        let local: Vec<&str> = filter_managed_tools(
            &snaps,
            ToolFilterTab::All,
            Some(ToolCategory::LocalUtilities),
            "",
        )
        .into_iter()
        .map(ManagedToolSnapshot::id)
        .collect();
        assert_eq!(local, vec!["pdf-merge"]);

        // Search by ID, CLI command, display name, description, workflow ID, workflow name
        assert_eq!(
            filter_managed_tools(&snaps, ToolFilterTab::All, None, "PORTAL-ALPHA")
                .into_iter()
                .map(ManagedToolSnapshot::id)
                .collect::<Vec<_>>(),
            vec!["portal-alpha"]
        );
        assert_eq!(
            filter_managed_tools(&snaps, ToolFilterTab::All, None, "audit")
                .into_iter()
                .map(ManagedToolSnapshot::id)
                .collect::<Vec<_>>(),
            vec!["csv-audit"]
        );
        assert_eq!(
            filter_managed_tools(&snaps, ToolFilterTab::All, None, "combine documents")
                .into_iter()
                .map(ManagedToolSnapshot::id)
                .collect::<Vec<_>>(),
            vec!["pdf-merge"]
        );
        assert_eq!(
            filter_managed_tools(&snaps, ToolFilterTab::All, None, "intake-wf")
                .into_iter()
                .map(ManagedToolSnapshot::id)
                .collect::<Vec<_>>(),
            vec!["portal-alpha"]
        );
        assert_eq!(
            filter_managed_tools(&snaps, ToolFilterTab::All, None, "offline")
                .into_iter()
                .map(ManagedToolSnapshot::id)
                .collect::<Vec<_>>(),
            vec!["pdf-merge"]
        );
    }

    #[test]
    fn elide_path_middle_preserves_short_paths_and_trailing_segment() {
        assert_eq!(elide_path_middle("/tmp/hssk", 44), "/tmp/hssk");
        assert_eq!(elide_path_middle("/tmp/hssk", 4), "/tmp/hssk");

        let posix = "/Users/example/Library/Application Support/com.haikbvn.nexa/output/hssk";
        let posix_elided = elide_path_middle(posix, 44);
        assert!(posix_elided.chars().count() <= 44);
        assert!(posix_elided.contains('…'));
        assert!(posix_elided.starts_with("/Users/example/"));
        assert!(posix_elided.ends_with("/output/hssk"));

        let windows = r"C:\Users\Administrator\AppData\Roaming\com.haikbvn.nexa\data\output\hssk";
        let windows_elided = elide_path_middle(windows, 44);
        assert!(windows_elided.chars().count() <= 44);
        assert!(windows_elided.contains('…'));
        assert!(windows_elided.starts_with(r"C:\Users\"));
        assert!(windows_elided.ends_with(r"\output\hssk"));

        let vietnamese =
            "/Users/hải-nguyễn/Library/Application Support/com.haikbvn.nexa/thư-mục-xuất/hssk";
        let vi_elided = elide_path_middle(vietnamese, 44);
        assert!(vi_elided.chars().count() <= 44);
        assert!(vi_elided.contains('…'));
        assert!(vi_elided.starts_with("/Users/hải-nguyễn/"));
        assert!(vi_elided.ends_with("/thư-mục-xuất/hssk"));
    }

    #[test]
    fn compute_move_caps_matches_sidebar_grouping_and_disabled_rules() {
        let mut pin_portal = mock_snapshot(
            "pin-portal",
            "pin-portal",
            "Pinned Portal",
            "",
            ToolCategory::PortalIntegrations,
            true,
            true,
            vec![],
        );
        pin_portal.sort_order = Some(1);
        pin_portal.registration_index = 0;

        let mut pin_local = mock_snapshot(
            "pin-local",
            "pin-local",
            "Pinned Local",
            "",
            ToolCategory::LocalUtilities,
            true,
            true,
            vec![],
        );
        pin_local.sort_order = Some(0);
        pin_local.registration_index = 1;

        let mut pin_disabled = mock_snapshot(
            "pin-disabled",
            "pin-disabled",
            "Pinned Disabled",
            "",
            ToolCategory::DataAndReports,
            false,
            true,
            vec![],
        );
        pin_disabled.sort_order = Some(2);
        pin_disabled.registration_index = 2;

        let mut portal_a = mock_snapshot(
            "portal-a",
            "portal-a",
            "Portal A",
            "",
            ToolCategory::PortalIntegrations,
            true,
            false,
            vec![],
        );
        portal_a.registration_index = 3;

        let mut portal_disabled = mock_snapshot(
            "portal-disabled",
            "portal-disabled",
            "Portal Disabled",
            "",
            ToolCategory::PortalIntegrations,
            false,
            false,
            vec![],
        );
        portal_disabled.registration_index = 4;

        let mut portal_b = mock_snapshot(
            "portal-b",
            "portal-b",
            "Portal B",
            "",
            ToolCategory::PortalIntegrations,
            true,
            false,
            vec![],
        );
        portal_b.registration_index = 5;

        let mut portal_c = mock_snapshot(
            "portal-c",
            "portal-c",
            "Portal C",
            "",
            ToolCategory::PortalIntegrations,
            true,
            false,
            vec![],
        );
        portal_c.sort_order = Some(0);
        portal_c.registration_index = 6;

        let mut solo_local = mock_snapshot(
            "solo-local",
            "solo-local",
            "Solo Local",
            "",
            ToolCategory::LocalUtilities,
            true,
            false,
            vec![],
        );
        solo_local.registration_index = 7;

        let caps = compute_move_caps(&[
            pin_portal,
            pin_local,
            pin_disabled,
            portal_a,
            portal_disabled,
            portal_b,
            portal_c,
            solo_local,
        ]);

        // Pinned group ignores category and orders by (sort_order, reg_idx): pin-local (0), pin-portal (1).
        assert_eq!(caps.get("pin-local"), Some(&(false, true)));
        assert_eq!(caps.get("pin-portal"), Some(&(true, false)));
        assert_eq!(caps.get("pin-disabled"), Some(&(false, false)));

        // Unpinned PortalIntegrations enabled peers: portal-c (Some(0)), portal-a (None, 3), portal-b (None, 5).
        assert_eq!(caps.get("portal-c"), Some(&(false, true)));
        assert_eq!(caps.get("portal-a"), Some(&(true, true)));
        assert_eq!(caps.get("portal-b"), Some(&(true, false)));
        assert_eq!(caps.get("portal-disabled"), Some(&(false, false)));

        // Solo enabled tool in LocalUtilities cannot move either way.
        assert_eq!(caps.get("solo-local"), Some(&(false, false)));
    }

    #[test]
    fn resolve_list_key_next_id_falls_back_to_first_visible_when_selection_missing() {
        let ids = ["alpha", "beta", "gamma"];

        // Missing or filtered-out selection treats index 0 as visually selected.
        for missing in [None, Some("filtered-out")] {
            assert_eq!(
                resolve_list_key_next_id(&ids, missing, "down").as_deref(),
                Some("beta")
            );
            assert_eq!(
                resolve_list_key_next_id(&ids, missing, "up").as_deref(),
                Some("alpha")
            );
            assert_eq!(
                resolve_list_key_next_id(&ids, missing, "home").as_deref(),
                Some("alpha")
            );
            assert_eq!(
                resolve_list_key_next_id(&ids, missing, "end").as_deref(),
                Some("gamma")
            );
            assert_eq!(
                resolve_list_key_next_id(&ids, missing, "enter").as_deref(),
                Some("alpha")
            );
        }

        // Known selection moves relative to its index and clamps at ends.
        assert_eq!(
            resolve_list_key_next_id(&ids, Some("beta"), "up").as_deref(),
            Some("alpha")
        );
        assert_eq!(
            resolve_list_key_next_id(&ids, Some("beta"), "down").as_deref(),
            Some("gamma")
        );
        assert_eq!(
            resolve_list_key_next_id(&ids, Some("gamma"), "down").as_deref(),
            Some("gamma")
        );
        assert_eq!(
            resolve_list_key_next_id(&ids, Some("beta"), "enter").as_deref(),
            Some("beta")
        );

        // Unknown key and empty list return None.
        assert_eq!(resolve_list_key_next_id(&ids, Some("beta"), "space"), None);
        assert_eq!(resolve_list_key_next_id(&[], None, "down"), None);
    }
}
