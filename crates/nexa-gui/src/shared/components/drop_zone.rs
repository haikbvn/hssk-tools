use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, ThemeStyled as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, ExternalPaths, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, rems,
};

type DropZoneClickHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;
type DropZoneDropHandler = Rc<dyn Fn(&ExternalPaths, &mut Window, &mut App) + 'static>;

/// Compact Linear-style inline drag-and-drop file target supporting click-to-browse
/// and external file drops.
#[derive(IntoElement)]
pub struct DropZone {
    id: ElementId,
    active_file: Option<SharedString>,
    secondary_text: Option<SharedString>,
    placeholder: SharedString,
    tooltip: Option<SharedString>,
    disabled: bool,
    on_click: Option<DropZoneClickHandler>,
    on_drop: Option<DropZoneDropHandler>,
}

impl DropZone {
    pub fn new(id: impl Into<ElementId>, placeholder: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            active_file: None,
            secondary_text: None,
            placeholder: placeholder.into(),
            tooltip: None,
            disabled: false,
            on_click: None,
            on_drop: None,
        }
    }

    pub fn active_file(mut self, file: Option<SharedString>) -> Self {
        self.active_file = file;
        self
    }

    /// Optional muted trailing context (e.g. parent directory path).
    #[allow(dead_code)]
    pub fn secondary_text(mut self, text: Option<SharedString>) -> Self {
        self.secondary_text = text;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    pub fn on_drop(
        mut self,
        handler: impl Fn(&ExternalPaths, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_drop = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for DropZone {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let has_file = self.active_file.is_some();
        let primary = theme.primary;
        let border = if has_file { theme.input } else { theme.border };
        let drag_bg = theme.drop_target;
        let drag_border = theme.drag_border;
        let hover_bg = theme.secondary_hover;
        let popover_bg = theme.popover;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let radius_md = theme.radius_tokens().md;
        let disabled = self.disabled;

        let text = self.active_file.unwrap_or(self.placeholder);
        let aria_label = text.clone();
        let focus_handle = window
            .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| {
                cx.focus_handle().tab_stop(!disabled)
            })
            .read(cx)
            .clone()
            .tab_stop(!disabled);
        let is_focused = focus_handle.is_focused(window) && window.is_window_active();

        h_flex()
            .id(self.id)
            .track_focus(&focus_handle)
            .role(Role::Button)
            .aria_label(aria_label)
            .flex_1()
            .min_w(rems(9.0))
            .h_7()
            .items_center()
            .gap_2()
            .px_2p5()
            .rounded(radius_md)
            .border_1()
            .when(!has_file, |this| this.border_dashed())
            .border_color(border)
            .bg(popover_bg)
            .when(is_focused, |this| this.focus_ring_style(window, cx))
            .when(!disabled, |this| {
                this.hover(move |s| s.bg(hover_bg))
                    .drag_over::<ExternalPaths>(move |style, _paths, _window, _cx| {
                        style.border_color(drag_border).bg(drag_bg)
                    })
            })
            .when_some(self.on_click.filter(|_| !disabled), |this, cb| {
                let cb_key = cb.clone();
                this.on_click(move |_, window, cx| cb(window, cx))
                    .on_key_down(move |event, window, cx| {
                        if !event.keystroke.modifiers.modified()
                            && matches!(event.keystroke.key.as_str(), "enter" | "space")
                        {
                            cx.stop_propagation();
                            cb_key(window, cx);
                        }
                    })
            })
            .when_some(self.on_drop.filter(|_| !disabled), |this, cb| {
                this.on_drop::<ExternalPaths>(move |paths, window, cx| cb(paths, window, cx))
            })
            .when_some(self.tooltip, |this, tip| {
                this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .child(
                Icon::new(if has_file {
                    IconName::FileSpreadsheet
                } else {
                    IconName::FolderOpen
                })
                .with_size(Size::XSmall)
                .text_color(if has_file { primary } else { muted_fg }),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_weight(if has_file {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if has_file { fg } else { muted_fg })
                    .child(text),
            )
            .when_some(self.secondary_text.filter(|_| has_file), |this, sub| {
                this.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(sub),
                )
            })
    }
}
