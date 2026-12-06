use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, ThemeStyled as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Render,
    Role, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, rems,
};
use nexa_app::{RunHistoryEntry, ToolRegistry};
use nexa_platform::events::Language;

use crate::i18n::{TextKey, tr};
use crate::shared::components::{EmptyState, ErrorBanner, ErrorBannerKind, StatusBadge};
use crate::shared::theme::{SemanticTone, recessed_bg};
use crate::shell::controllers::{HistoryController, HistoryEvent};
use crate::tools::HistoryArtifactRequest;

/// Extract the final directory name from a run directory path (handling both `/` and `\` separators).
fn run_dir_basename(run_dir: &str) -> &str {
    let trimmed = run_dir.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return "";
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .or_else(|| Path::new(trimmed).file_name().and_then(|s| s.to_str()))
        .unwrap_or(trimmed)
}

/// Filter [`RunHistoryEntry`] items case-insensitively against `started_at`, `tool_id`,
/// `workflow_id`, `kind`, and the `run_dir` basename.
pub fn filter_history_entries<'a>(
    entries: &'a [RunHistoryEntry],
    query: &str,
) -> Vec<&'a RunHistoryEntry> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return entries.iter().collect();
    }
    entries
        .iter()
        .filter(|entry| {
            let rec = &entry.record;
            let folder_name = run_dir_basename(&rec.run_dir);
            rec.started_at.to_lowercase().contains(&needle)
                || rec.tool_id.to_lowercase().contains(&needle)
                || rec.workflow_id.to_lowercase().contains(&needle)
                || rec.kind.to_lowercase().contains(&needle)
                || folder_name.to_lowercase().contains(&needle)
        })
        .collect()
}

/// Events emitted by [`HistoryView`] to the enclosing workspace shell.
#[derive(Debug, Clone)]
pub enum HistoryViewEvent {
    LoadFailedRows(HistoryArtifactRequest),
}

/// Cross-tool filterable SQLite Run History browser backed by [`HistoryController`].
pub struct HistoryView {
    lang: Language,
    registry: ToolRegistry,
    controller: Entity<HistoryController>,
    search_input: Entity<InputState>,
    search_query: String,
    selected_run_id: Option<String>,
    list_focus_handle: FocusHandle,
    open_error: Option<String>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<HistoryViewEvent> for HistoryView {}

impl HistoryView {
    pub fn new(
        lang: Language,
        registry: ToolRegistry,
        controller: Entity<HistoryController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let obs = cx.observe(&controller, |_, _, cx| cx.notify());
        let sub = cx.subscribe(&controller, |this, _, ev: &HistoryEvent, cx| match ev {
            HistoryEvent::Refreshed => {
                this.open_error = None;
                cx.notify();
            }
            HistoryEvent::Failed(msg) => {
                this.open_error = Some(msg.clone());
                cx.notify();
            }
        });

        let placeholder = tr(lang, TextKey::HistorySearchPlaceholder);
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

        controller.update(cx, |ctrl, cx| ctrl.refresh(cx));

        Self {
            lang,
            registry,
            controller,
            search_input,
            search_query: String::new(),
            selected_run_id: None,
            list_focus_handle: cx.focus_handle().tab_stop(true),
            open_error: None,
            _subs: vec![obs, sub, sub_search],
        }
    }

    pub fn set_language(&mut self, lang: Language, window: &mut Window, cx: &mut Context<Self>) {
        if self.lang != lang {
            self.lang = lang;
            let placeholder = tr(lang, TextKey::HistorySearchPlaceholder);
            self.search_input.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
            });
            cx.notify();
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.open_error = None;
        self.controller.update(cx, |ctrl, cx| ctrl.refresh(cx));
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
        let entries = self.controller.read(cx).entries().to_vec();
        let visible = filter_history_entries(&entries, &self.search_query);
        if visible.is_empty() {
            return;
        }

        let current_ix = self
            .selected_run_id
            .as_deref()
            .and_then(|id| visible.iter().position(|e| e.record.id == id));

        match event.keystroke.key.as_str() {
            "up" => {
                let next_ix = match current_ix {
                    Some(ix) => ix.saturating_sub(1),
                    None => visible.len().saturating_sub(1),
                };
                self.selected_run_id = Some(visible[next_ix].record.id.clone());
                cx.stop_propagation();
                cx.notify();
            }
            "down" => {
                let next_ix = match current_ix {
                    Some(ix) => (ix + 1).min(visible.len().saturating_sub(1)),
                    None => 0,
                };
                self.selected_run_id = Some(visible[next_ix].record.id.clone());
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                self.selected_run_id = Some(visible[0].record.id.clone());
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                self.selected_run_id = Some(visible[visible.len() - 1].record.id.clone());
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                if let Some(ix) = current_ix {
                    let entry = visible[ix];
                    cx.stop_propagation();
                    if entry.record.failed_count > 0
                        && let Some(path) = entry.artifacts.failed_rows_xlsx.clone()
                    {
                        cx.emit(HistoryViewEvent::LoadFailedRows(HistoryArtifactRequest {
                            tool_id: entry.record.tool_id.clone(),
                            workflow_id: entry.record.workflow_id.clone(),
                            kind: entry.record.kind.clone(),
                            path,
                        }));
                    } else if let Some(path) = entry.artifacts.results_xlsx.as_ref() {
                        if let Err(err) = HistoryController::open_artifact(path) {
                            self.open_error = Some(err);
                            cx.notify();
                        }
                    } else if let Err(err) =
                        HistoryController::open_artifact(&entry.artifacts.run_dir)
                    {
                        self.open_error = Some(err);
                        cx.notify();
                    }
                }
            }
            _ => {}
        }
    }

    fn tool_display(&self, tool_id: &str) -> String {
        self.registry
            .get(tool_id)
            .map(|t| t.display_name(self.lang).to_string())
            .unwrap_or_else(|| tool_id.to_string())
    }

    fn workflow_display(&self, tool_id: &str, workflow_id: &str) -> Option<String> {
        if workflow_id.trim().is_empty() {
            return None;
        }
        let resolved = self.registry.get(tool_id).and_then(|tool| {
            tool.workflows(self.lang)
                .into_iter()
                .find(|w| w.id == workflow_id)
                .map(|w| w.display_name)
        });
        Some(resolved.unwrap_or_else(|| workflow_id.to_string()))
    }

    fn mode_label(&self, kind: &str) -> &'static str {
        match kind.to_ascii_lowercase().as_str() {
            "create" => tr(self.lang, TextKey::HistoryFilterCreate),
            "update" => tr(self.lang, TextKey::HistoryFilterUpdate),
            "delete" => tr(self.lang, TextKey::HistoryFilterDelete),
            _ => tr(self.lang, TextKey::HistoryFilterAll),
        }
    }

    fn count_summary(&self, count: usize) -> String {
        match self.lang {
            Language::Vi => format!("· {count} lượt ghi nhận"),
            Language::En => {
                if count == 1 {
                    "· 1 run".to_string()
                } else {
                    format!("· {count} runs")
                }
            }
        }
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;

        let ctrl = self.controller.read(cx);
        let filter = ctrl.filter().clone();
        let entries = ctrl.entries().to_vec();
        let loading = ctrl.is_loading();
        let banner_error = self
            .open_error
            .clone()
            .or_else(|| ctrl.last_error().map(ToOwned::to_owned));

        let visible_entries: Vec<RunHistoryEntry> =
            filter_history_entries(&entries, &self.search_query)
                .into_iter()
                .cloned()
                .collect();
        let visible_count = visible_entries.len();

        let tools = self.registry.list();

        // Scope tabs (All | Live | Dry-run)
        let selected_scope_ix = match filter.dry_run {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        let ctrl_scope = self.controller.clone();
        let scope_tabs = TabBar::new("hist-scope-tabs")
            .segmented()
            .with_size(Size::Small)
            .selected_index(selected_scope_ix)
            .child(Tab::new().label(tr(lang, TextKey::HistoryFilterAll)))
            .child(Tab::new().label(tr(lang, TextKey::HistoryFilterLive)))
            .child(Tab::new().label(tr(lang, TextKey::HistoryFilterDryRun)))
            .on_click(move |ix, _, cx| {
                let dry_opt = match *ix {
                    1 => Some(false),
                    2 => Some(true),
                    _ => None,
                };
                ctrl_scope.update(cx, |c, cx| c.set_dry_run_filter(dry_opt, cx));
            });

        // Mode dropdown (All / Create / Update / Delete)
        let kind_dropdown_label = match filter.kind.as_deref() {
            None => tr(lang, TextKey::HistoryFilterModeAll),
            Some(k) => self.mode_label(k),
        };
        let active_kind = filter.kind.clone();
        let ctrl_for_kind = self.controller.clone();
        let kind_dropdown = Button::new("hist-kind-dropdown")
            .secondary()
            .compact()
            .small()
            .dropdown_caret(true)
            .label(kind_dropdown_label)
            .dropdown_menu(move |mut menu, _, _| {
                for (kind_opt, key) in [
                    (None, TextKey::HistoryFilterAll),
                    (Some("create"), TextKey::HistoryFilterCreate),
                    (Some("update"), TextKey::HistoryFilterUpdate),
                    (Some("delete"), TextKey::HistoryFilterDelete),
                ] {
                    let is_selected = active_kind.as_deref() == kind_opt;
                    let kind_owned = kind_opt.map(ToOwned::to_owned);
                    let ctrl = ctrl_for_kind.clone();
                    menu = menu.item(
                        PopupMenuItem::new(tr(lang, key))
                            .checked(is_selected)
                            .on_click(move |_, _, cx| {
                                ctrl.update(cx, |c, cx| c.set_kind_filter(kind_owned.clone(), cx));
                            }),
                    );
                }
                menu
            });

        // Cross-tool filter dropdown
        let active_tool = filter.tool_id.clone();
        let tool_label = match active_tool.as_deref() {
            None => tr(lang, TextKey::HistoryFilterToolAll).to_string(),
            Some(id) => self.tool_display(id),
        };
        let tool_choices: Vec<(String, String)> = tools
            .iter()
            .map(|t| {
                (
                    t.descriptor().id.to_string(),
                    t.display_name(lang).to_string(),
                )
            })
            .collect();
        let ctrl_for_tool = self.controller.clone();
        let tool_dropdown = Button::new("hist-tool-dropdown")
            .secondary()
            .compact()
            .small()
            .dropdown_caret(true)
            .label(tool_label)
            .dropdown_menu(move |mut menu, _, _| {
                let ctrl_all = ctrl_for_tool.clone();
                menu = menu.item(
                    PopupMenuItem::new(tr(lang, TextKey::HistoryFilterAll))
                        .checked(active_tool.is_none())
                        .on_click(move |_, _, cx| {
                            ctrl_all.update(cx, |c, cx| c.set_tool_filter(None, cx));
                        }),
                );
                for (tid, label) in &tool_choices {
                    let is_selected = active_tool.as_deref() == Some(tid.as_str());
                    let target = tid.clone();
                    let ctrl = ctrl_for_tool.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(is_selected)
                            .on_click(move |_, _, cx| {
                                ctrl.update(cx, |c, cx| {
                                    c.set_tool_filter(Some(target.clone()), cx)
                                });
                            }),
                    );
                }
                menu
            });

        let hover_bg = theme.secondary_hover;
        let selected_bg = theme.sidebar_accent;
        let row_border = theme.border;
        let mono_font = theme.mono_font_family.clone();
        let recessed = recessed_bg(theme);
        let is_list_focused = self.list_focus_handle.is_focused(window)
            && window.is_window_active()
            && !visible_entries.is_empty();

        let body = if visible_entries.is_empty() {
            let has_search = !self.search_query.trim().is_empty();
            let (empty_title, empty_desc) = if has_search && !entries.is_empty() {
                (
                    tr(lang, TextKey::HistoryNoMatchTitle),
                    tr(lang, TextKey::HistoryNoMatchDesc),
                )
            } else {
                (
                    tr(lang, TextKey::HistoryEmptyTitle),
                    tr(lang, TextKey::HistoryEmptyDesc),
                )
            };

            let empty_action = if has_search && !entries.is_empty() {
                Button::new("hist-empty-clear-search")
                    .secondary()
                    .compact()
                    .small()
                    .label(tr(lang, TextKey::HistoryBtnClearSearch))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.search_query.clear();
                        this.search_input
                            .update(cx, |st, cx| st.set_value("", window, cx));
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                Button::new("hist-empty-refresh")
                    .secondary()
                    .compact()
                    .small()
                    .icon(IconName::RefreshCw)
                    .label(tr(lang, TextKey::HistoryRefresh))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh(cx);
                    }))
                    .into_any_element()
            };

            div()
                .flex_1()
                .min_h_0()
                .p_6()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    EmptyState::new(IconName::Clock, empty_title)
                        .description(empty_desc)
                        .action(empty_action),
                )
                .into_any_element()
        } else {
            let fail_suffix = tr(lang, TextKey::HistorySuffixFailed);
            let skip_suffix = tr(lang, TextKey::HistorySuffixSkipped);
            let selected_id = self.selected_run_id.as_deref();

            let column_header = h_flex()
                .w_full()
                .h_7()
                .flex_shrink_0()
                .px_4()
                .gap_3()
                .items_center()
                .border_b_1()
                .border_color(row_border)
                .bg(recessed)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child(
                    div()
                        .w(rems(11.0))
                        .flex_shrink_0()
                        .child(tr(lang, TextKey::HistoryColTime)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(rems(12.0))
                        .child(tr(lang, TextKey::HistoryColTool)),
                )
                .child(
                    h_flex()
                        .w(rems(11.5))
                        .flex_shrink_0()
                        .justify_end()
                        .child(tr(lang, TextKey::HistoryColCounts)),
                )
                .child(
                    h_flex()
                        .w(rems(11.5))
                        .flex_shrink_0()
                        .justify_end()
                        .child(tr(lang, TextKey::HistoryColActions)),
                );

            v_flex()
                .flex_1()
                .min_h_0()
                .child(column_header)
                .child(
                    div()
                        .id("history-rows-scroll")
                        .track_focus(&self.list_focus_handle)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .on_key_down(cx.listener(Self::handle_list_key_down))
                        .child(v_flex().children(visible_entries.into_iter().map(|entry| {
                            let rec = entry.record;
                            let art = entry.artifacts;
                            let row_id = rec.id.clone();
                            let row_id_select = row_id.clone();
                            let is_selected = selected_id == Some(row_id.as_str());
                            let tool_id = rec.tool_id.clone();
                            let workflow_id = rec.workflow_id.clone();
                            let kind = rec.kind.clone();
                            let tool_label = self.tool_display(&tool_id);
                            let workflow_label = self.workflow_display(&tool_id, &workflow_id);
                            let title_label = match workflow_label {
                                Some(wf) => format!("{tool_label} · {wf}"),
                                None => tool_label,
                            };
                            let mode_label = self.mode_label(&kind);
                            let folder_name = run_dir_basename(&rec.run_dir).to_string();

                            let dry_badge = if rec.dry_run {
                                StatusBadge::new(
                                    tr(lang, TextKey::HistoryFilterDryRun),
                                    SemanticTone::Info,
                                )
                                .dot()
                            } else {
                                StatusBadge::new(
                                    tr(lang, TextKey::HistoryFilterLive),
                                    SemanticTone::Danger,
                                )
                                .dot()
                            };

                            let results_path = art.results_xlsx;
                            let failed_path = if rec.failed_count > 0 {
                                art.failed_rows_xlsx
                            } else {
                                None
                            };
                            let folder_path = art.run_dir;

                            let primary_btn = if let Some(ref fpath) = failed_path {
                                let req = HistoryArtifactRequest {
                                    tool_id: tool_id.clone(),
                                    workflow_id: workflow_id.clone(),
                                    kind: kind.clone(),
                                    path: fpath.clone(),
                                };
                                Button::new(ElementId::Name(
                                    format!("hist-load-fail-{row_id}").into(),
                                ))
                                .secondary()
                                .compact()
                                .small()
                                .icon(IconName::RotateCcw)
                                .label(tr(lang, TextKey::HistoryLoadFailedRows))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(HistoryViewEvent::LoadFailedRows(req.clone()));
                                }))
                                .into_any_element()
                            } else if let Some(ref rpath) = results_path {
                                let path_open = rpath.clone();
                                Button::new(ElementId::Name(
                                    format!("hist-open-res-{row_id}").into(),
                                ))
                                .secondary()
                                .compact()
                                .small()
                                .icon(IconName::FileSpreadsheet)
                                .label(tr(lang, TextKey::HistoryOpenResults))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(err) = HistoryController::open_artifact(&path_open) {
                                        this.open_error = Some(err);
                                        cx.notify();
                                    }
                                }))
                                .into_any_element()
                            } else {
                                let path_open = folder_path.clone();
                                Button::new(ElementId::Name(
                                    format!("hist-open-dir-{row_id}").into(),
                                ))
                                .ghost()
                                .compact()
                                .small()
                                .icon(IconName::FolderOpen)
                                .label(tr(lang, TextKey::HistoryOpenFolder))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(err) = HistoryController::open_artifact(&path_open) {
                                        this.open_error = Some(err);
                                        cx.notify();
                                    }
                                }))
                                .into_any_element()
                            };

                            let has_overflow = failed_path.is_some() || results_path.is_some();
                            let overflow_btn =
                                has_overflow.then(|| {
                                    let view_weak = cx.entity().downgrade();
                                    let failed_opt = failed_path.clone();
                                    let results_opt =
                                        results_path.clone().filter(|_| failed_path.is_some());
                                    let folder_opt = folder_path.clone();
                                    let more_tip = tr(lang, TextKey::HistoryMoreActionsTip);
                                    div()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_mouse_up(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .child(
                                            Button::new(ElementId::Name(
                                                format!("hist-more-{row_id}").into(),
                                            ))
                                            .ghost()
                                            .compact()
                                            .small()
                                            .icon(IconName::Ellipsis)
                                            .tooltip(more_tip)
                                            .accessibility_label(more_tip)
                                            .dropdown_menu(move |mut menu, _, _| {
                                                if let Some(ref fpath) = failed_opt {
                                                    let vw = view_weak.clone();
                                                    let p = fpath.clone();
                                                    menu = menu.item(
                                                        PopupMenuItem::new(tr(
                                                            lang,
                                                            TextKey::HistoryOpenFailedRows,
                                                        ))
                                                        .icon(Icon::new(IconName::TriangleAlert))
                                                        .on_click(move |_, _, cx| {
                                                            if let Err(err) =
                                                                HistoryController::open_artifact(&p)
                                                            {
                                                                let _ = vw.update(cx, |v, cx| {
                                                                    v.open_error = Some(err);
                                                                    cx.notify();
                                                                });
                                                            }
                                                        }),
                                                    );
                                                }
                                                if let Some(ref rpath) = results_opt {
                                                    let vw = view_weak.clone();
                                                    let p = rpath.clone();
                                                    menu = menu.item(
                                                        PopupMenuItem::new(tr(
                                                            lang,
                                                            TextKey::HistoryOpenResults,
                                                        ))
                                                        .icon(Icon::new(IconName::FileSpreadsheet))
                                                        .on_click(move |_, _, cx| {
                                                            if let Err(err) =
                                                                HistoryController::open_artifact(&p)
                                                            {
                                                                let _ = vw.update(cx, |v, cx| {
                                                                    v.open_error = Some(err);
                                                                    cx.notify();
                                                                });
                                                            }
                                                        }),
                                                    );
                                                }
                                                let vw = view_weak.clone();
                                                let p = folder_opt.clone();
                                                menu.item(
                                                    PopupMenuItem::new(tr(
                                                        lang,
                                                        TextKey::HistoryOpenFolder,
                                                    ))
                                                    .icon(Icon::new(IconName::FolderOpen))
                                                    .on_click(move |_, _, cx| {
                                                        if let Err(err) =
                                                            HistoryController::open_artifact(&p)
                                                        {
                                                            let _ = vw.update(cx, |v, cx| {
                                                                v.open_error = Some(err);
                                                                cx.notify();
                                                            });
                                                        }
                                                    }),
                                                )
                                            }),
                                        )
                                });

                            h_flex()
                                .id(ElementId::Name(format!("hist-row-{row_id}").into()))
                                .role(Role::ListItem)
                                .aria_label(title_label.clone())
                                .aria_selected(is_selected)
                                .w_full()
                                .items_center()
                                .gap_3()
                                .px_4()
                                .py_2p5()
                                .border_b_1()
                                .border_color(row_border)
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
                                    this.selected_run_id = Some(row_id_select.clone());
                                    this.list_focus_handle.focus(window, cx);
                                    cx.notify();
                                }))
                                // Lane 1: fixed timestamp + run folder lane
                                .child(
                                    v_flex()
                                        .w(rems(11.0))
                                        .flex_shrink_0()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .font_family(mono_font.clone())
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.foreground)
                                                .truncate()
                                                .child(rec.started_at),
                                        )
                                        .child(
                                            div()
                                                .font_family(mono_font.clone())
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .truncate()
                                                .child(folder_name),
                                        ),
                                )
                                // Lane 2: flexible tool + workflow + mode + Live/Dry-run badge
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w(rems(12.0))
                                        .flex_wrap()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.foreground)
                                                .child(title_label),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(format!("· {mode_label}")),
                                        )
                                        .child(dry_badge)
                                        .when(rec.aborted, |this| {
                                            this.child(
                                                StatusBadge::new(
                                                    tr(lang, TextKey::HistoryBadgeAborted),
                                                    SemanticTone::Warning,
                                                )
                                                .icon(IconName::TriangleAlert),
                                            )
                                        }),
                                )
                                // Lane 3: right-aligned tabular mono summary
                                .child(
                                    h_flex()
                                        .w(rems(11.5))
                                        .items_center()
                                        .justify_end()
                                        .gap_2()
                                        .flex_shrink_0()
                                        .font_family(mono_font.clone())
                                        .text_xs()
                                        .child(
                                            div()
                                                .text_color(theme.foreground)
                                                .font_weight(FontWeight::MEDIUM)
                                                .whitespace_nowrap()
                                                .child(format!("{} OK", rec.ok_count)),
                                        )
                                        .when(rec.skipped_count > 0, |this| {
                                            this.child(
                                                div()
                                                    .text_color(theme.muted_foreground)
                                                    .whitespace_nowrap()
                                                    .child(format!(
                                                        "{} {skip_suffix}",
                                                        rec.skipped_count
                                                    )),
                                            )
                                        })
                                        .when(rec.failed_count > 0, |this| {
                                            this.child(StatusBadge::new(
                                                format!("{} {fail_suffix}", rec.failed_count),
                                                SemanticTone::Danger,
                                            ))
                                        }),
                                )
                                // Lane 4: crisp trailing actions lane (primary + overflow)
                                .child(
                                    h_flex()
                                        .w(rems(11.5))
                                        .items_center()
                                        .justify_end()
                                        .gap_1p5()
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_mouse_up(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .child(primary_btn),
                                        )
                                        .when_some(overflow_btn, |row, btn| row.child(btn)),
                                )
                        }))),
                )
                .into_any_element()
        };

        v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            // Header Row 1 (40px)
            .child(
                h_flex()
                    .h_10()
                    .flex_shrink_0()
                    .px_4()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::HistoryTitle)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(self.count_summary(visible_count)),
                            ),
                    )
                    .child(
                        Button::new("hist-refresh")
                            .secondary()
                            .compact()
                            .small()
                            .loading(loading)
                            .icon(IconName::RefreshCw)
                            .label(tr(lang, TextKey::HistoryRefresh))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh(cx);
                            })),
                    ),
            )
            // Header Row 2 (min 40px): Segmented TabBar scope tabs + live search + Tool/Mode dropdowns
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
                    .border_color(theme.border)
                    .child(scope_tabs)
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div().w_48().child(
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
                            .child(tool_dropdown)
                            .child(kind_dropdown),
                    ),
            )
            // Inline error banner (if any)
            .when_some(banner_error, |this, err| {
                this.child(div().px_4().pt_2().child(
                    ErrorBanner::new(ErrorBannerKind::Error, err).on_dismiss("hist-err-dismiss", {
                        let view = cx.entity().downgrade();
                        move |_, cx| {
                            let _ = view.update(cx, |v, cx| {
                                v.open_error = None;
                                cx.notify();
                            });
                        }
                    }),
                ))
            })
            // Body (edge-to-edge list or empty state)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use nexa_app::RunArtifacts;
    use nexa_platform::storage::RunRecord;

    use super::*;

    fn sample_entry(
        id: &str,
        started_at: &str,
        tool_id: &str,
        workflow_id: &str,
        kind: &str,
        run_dir: &str,
    ) -> RunHistoryEntry {
        RunHistoryEntry {
            record: RunRecord {
                id: id.to_string(),
                tool_id: tool_id.to_string(),
                workflow_id: workflow_id.to_string(),
                kind: kind.to_string(),
                dry_run: false,
                started_at: started_at.to_string(),
                finished_at: None,
                duration_ms: 1200,
                total_rows: 10,
                ok_count: 8,
                failed_count: 1,
                skipped_count: 1,
                aborted: false,
                abort_reason: String::new(),
                run_dir: run_dir.to_string(),
                has_results_xlsx: true,
                has_failed_rows_xlsx: true,
            },
            artifacts: RunArtifacts {
                run_dir: PathBuf::from(run_dir),
                results_xlsx: None,
                failed_rows_xlsx: None,
                results_csv: None,
                events_jsonl: None,
                run_meta_json: None,
            },
        }
    }

    #[test]
    fn filter_history_entries_matches_across_multiple_tool_ids_and_fields() {
        let entries = vec![
            sample_entry(
                "r1",
                "2026-11-28 21:14:02",
                "hssk",
                "health-checkup",
                "create",
                "/Users/clinic/reports/hssk/run-20261128-211402",
            ),
            sample_entry(
                "r2",
                "2026-11-27 10:12:09",
                "excel-clean",
                "dedupe",
                "transform",
                r"C:\clinic\output\excel-clean\run-20261127-101209",
            ),
            sample_entry(
                "r3",
                "2026-11-25 09:22:11",
                "bhxh",
                "insurance-sync",
                "delete",
                "/tmp/secret-parent/bhxh/run-20261125-092211/",
            ),
        ];

        // Blank / whitespace query returns all
        assert_eq!(filter_history_entries(&entries, "").len(), 3);
        assert_eq!(filter_history_entries(&entries, "   ").len(), 3);

        // Matches tool_id case-insensitively
        let by_tool = filter_history_entries(&entries, "EXCEL-CLEAN");
        assert_eq!(by_tool.len(), 1);
        assert_eq!(by_tool[0].record.id, "r2");

        let by_bhxh = filter_history_entries(&entries, "bhxh");
        assert_eq!(by_bhxh.len(), 1);
        assert_eq!(by_bhxh[0].record.id, "r3");

        // Matches workflow_id case-insensitively
        let by_workflow = filter_history_entries(&entries, "HEALTH-CHECKUP");
        assert_eq!(by_workflow.len(), 1);
        assert_eq!(by_workflow[0].record.id, "r1");

        // Matches started_at
        let by_date = filter_history_entries(&entries, "2026-11-27");
        assert_eq!(by_date.len(), 1);
        assert_eq!(by_date[0].record.id, "r2");

        // Matches kind case-insensitively
        let by_kind = filter_history_entries(&entries, "DELETE");
        assert_eq!(by_kind.len(), 1);
        assert_eq!(by_kind[0].record.id, "r3");

        // Matches run_dir basename (both POSIX and Windows paths, trailing slash stripped)
        let by_folder = filter_history_entries(&entries, "RUN-20261128-211402");
        assert_eq!(by_folder.len(), 1);
        assert_eq!(by_folder[0].record.id, "r1");

        let by_win_folder = filter_history_entries(&entries, "run-20261127");
        assert_eq!(by_win_folder.len(), 1);
        assert_eq!(by_win_folder[0].record.id, "r2");

        let by_trailing_slash = filter_history_entries(&entries, "run-20261125-092211");
        assert_eq!(by_trailing_slash.len(), 1);
        assert_eq!(by_trailing_slash[0].record.id, "r3");

        // Does NOT match parent directory segments outside basename
        assert!(filter_history_entries(&entries, "secret-parent").is_empty());
        assert!(filter_history_entries(&entries, "Users").is_empty());
    }
}
