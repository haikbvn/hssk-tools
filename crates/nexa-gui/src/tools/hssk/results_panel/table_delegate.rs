use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClipboardItem, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, Window, div, px,
};
use nexa_platform::events::Language;

use crate::i18n::{TextKey, tr};
use crate::shared::components::{EmptyState, StatusBadge};
use crate::shared::theme::SemanticTone;

use super::model::ResultTableModel;

/// Counter pill item displayed inline in the results sub-bar.
#[derive(Debug, Clone)]
pub struct CounterBadge {
    pub label_key: TextKey,
    pub count: usize,
    pub tone: SemanticTone,
}

/// Delegate bridging [`ResultTableModel`] into `gpui-kit`'s virtualized [`DataTable`](gpui_kit::component::table::DataTable).
pub struct ResultsTableDelegate {
    pub model: ResultTableModel,
    last_clicked_col: usize,
}

impl ResultsTableDelegate {
    pub fn new(lang: Language) -> Self {
        Self {
            model: ResultTableModel::new(lang),
            last_clicked_col: 0,
        }
    }

    fn column_width(logical_col: usize, cx: &App) -> f32 {
        let base = match logical_col {
            0 => 62.0,
            1 => 140.0,
            2 => 165.0,
            3 => 100.0,
            4 => 108.0,
            _ => 380.0,
        };
        let scale = f32::from(cx.theme().font_size) / 16.0;
        (base * scale).round()
    }
}

impl TableDelegate for ResultsTableDelegate {
    fn columns_count(&self, _cx: &App) -> usize {
        self.model.visible_column_ids().len()
    }

    fn rows_count(&self, _cx: &App) -> usize {
        self.model.visible_count()
    }

    fn column(&self, col_ix: usize, cx: &App) -> Column {
        let logical = self
            .model
            .visible_column_ids()
            .get(col_ix)
            .copied()
            .unwrap_or(5);
        let key = match logical {
            0 => "row",
            1 => "identifier",
            2 => "status",
            3 => "patient_id",
            4 => "record_id",
            _ => "message",
        };
        let sort = if self.model.sort_logical_col == logical {
            self.model.sort_order
        } else {
            ColumnSort::Default
        };
        let mut col = Column::new(key, self.model.column_header(logical))
            .width(px(Self::column_width(logical, cx)))
            .min_width(px(52.0))
            .movable(false)
            .sort(sort);
        if logical == 0 {
            col = col.text_right();
        }
        col
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _window: &mut Window,
        _cx: &mut Context<TableState<Self>>,
    ) {
        self.model.set_sort(col_ix, sort);
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.model.lang();
        let logical = self
            .model
            .visible_column_ids()
            .get(col_ix)
            .copied()
            .unwrap_or(5);
        let Some(row) = self.model.visible_row(row_ix) else {
            return div().into_any_element();
        };

        if logical == 2 {
            let label = row.status_label(lang);
            let tone = row.tone;
            return h_flex()
                .id(("cell", row_ix.saturating_mul(16).saturating_add(logical)))
                .size_full()
                .items_center()
                .on_mouse_down(
                    gpui_kit::MouseButton::Right,
                    cx.listener(move |table, _, _, _| {
                        table.delegate_mut().last_clicked_col = col_ix;
                    }),
                )
                .on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(move |table, _, _, _| {
                        table.delegate_mut().last_clicked_col = col_ix;
                    }),
                )
                .child(StatusBadge::new(label, tone).dot())
                .into_any_element();
        }

        let raw_text = row.logical_cell(logical, lang);
        let is_mono = matches!(logical, 0 | 1 | 3 | 4);
        let is_muted = matches!(logical, 0 | 3 | 4);
        let display_text = if matches!(logical, 3 | 4) && raw_text.is_empty() {
            "—".to_string()
        } else {
            raw_text
        };

        div()
            .id(("cell", row_ix.saturating_mul(16).saturating_add(logical)))
            .size_full()
            .flex()
            .items_center()
            .when(logical == 0, |this| this.justify_end())
            .when(is_mono, |this| {
                this.font_family(theme.mono_font_family.clone())
            })
            .text_xs()
            .text_color(if is_muted {
                theme.muted_foreground
            } else {
                theme.foreground
            })
            .truncate()
            .on_mouse_down(
                gpui_kit::MouseButton::Right,
                cx.listener(move |table, _, _, _| {
                    table.delegate_mut().last_clicked_col = col_ix;
                }),
            )
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(move |table, _, _, _| {
                    table.delegate_mut().last_clicked_col = col_ix;
                }),
            )
            .child(display_text)
            .into_any_element()
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _cx: &App) -> String {
        self.model.cell_text_visible(row_ix, col_ix)
    }

    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let lang = self.model.lang();
        let col_ix = self.last_clicked_col;
        let cell_val = self.model.cell_text_visible(row_ix, col_ix);
        let row_val = self.model.row_tsv(row_ix);
        let weak_table = cx.entity().downgrade();

        menu.item(
            PopupMenuItem::new(tr(lang, TextKey::CtxCopyCell))
                .icon(Icon::new(IconName::Copy))
                .disabled(cell_val.is_empty())
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(cell_val.clone()));
                }),
        )
        .item(
            PopupMenuItem::new(tr(lang, TextKey::CtxCopyRow))
                .icon(Icon::new(IconName::Copy))
                .disabled(row_val.is_empty())
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(row_val.clone()));
                }),
        )
        .separator()
        .item(
            PopupMenuItem::new(tr(lang, TextKey::CtxCopyAll))
                .icon(Icon::new(IconName::Copy))
                .on_click(move |_, _, cx| {
                    if let Some(table) = weak_table.upgrade() {
                        let all_val = table.read(cx).delegate().model.all_visible_tsv();
                        cx.write_to_clipboard(ClipboardItem::new_string(all_val));
                    }
                }),
        )
    }

    fn render_empty(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let lang = self.model.lang();
        if self.model.total_rows() > 0 {
            EmptyState::new(
                IconName::Search,
                tr(lang, TextKey::ResultsEmptyFilteredTitle),
            )
            .description(tr(lang, TextKey::ResultsEmptyFilteredDesc))
            .into_any_element()
        } else {
            EmptyState::new(IconName::FileSpreadsheet, tr(lang, TextKey::EmptyResults))
                .into_any_element()
        }
    }
}
