use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, ExternalPaths, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};

use crate::app::theme::surface_tint;

type DropZoneClickHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;
type DropZoneDropHandler = Rc<dyn Fn(&ExternalPaths, &mut Window, &mut App) + 'static>;

/// Drag-and-drop Excel workbook target supporting click-to-browse and external path drops.
#[derive(IntoElement)]
pub struct DropZone {
    id: ElementId,
    active_file: Option<SharedString>,
    placeholder: SharedString,
    disabled: bool,
    on_click: Option<DropZoneClickHandler>,
    on_drop: Option<DropZoneDropHandler>,
}

impl DropZone {
    pub fn new(id: impl Into<ElementId>, placeholder: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            active_file: None,
            placeholder: placeholder.into(),
            disabled: false,
            on_click: None,
            on_drop: None,
        }
    }

    pub fn active_file(mut self, file: Option<SharedString>) -> Self {
        self.active_file = file;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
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
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let has_file = self.active_file.is_some();
        let primary = theme.primary;
        let border = if has_file {
            primary.alpha(0.45)
        } else {
            theme.border
        };
        let drag_bg = surface_tint(primary, is_dark);

        let text = self.active_file.unwrap_or(self.placeholder);

        h_flex()
            .id(self.id)
            .flex_1()
            .min_w(px(140.0))
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(7.0))
            .rounded(px(8.0))
            .border_1()
            .when(!has_file, |this| this.border_dashed())
            .border_color(border)
            .bg(theme.background)
            .when(!self.disabled, |this| {
                this.cursor_pointer().drag_over::<ExternalPaths>(
                    move |style, _paths, _window, _cx| style.border_color(primary).bg(drag_bg),
                )
            })
            .when_some(self.on_click.filter(|_| !self.disabled), |this, cb| {
                this.on_click(move |_, window, cx| cb(window, cx))
            })
            .when_some(self.on_drop.filter(|_| !self.disabled), |this, cb| {
                this.on_drop::<ExternalPaths>(move |paths, window, cx| cb(paths, window, cx))
            })
            .child(
                Icon::new(if has_file {
                    IconName::FileSpreadsheet
                } else {
                    IconName::FolderOpen
                })
                .with_size(Size::Small)
                .text_color(if has_file {
                    primary
                } else {
                    theme.muted_foreground
                }),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_xs()
                    .font_weight(if has_file {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if has_file {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .child(text),
            )
    }
}
