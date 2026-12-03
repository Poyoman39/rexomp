use gpui::{
    App, ClickEvent, Div, ElementId, FontWeight, IntoElement, ParentElement, SharedString,
    Stateful, Styled, Window, div, prelude::*, px, rgb,
};

use crate::theme::Palette;

#[derive(Clone, Copy)]
pub enum ButtonSize {
    Regular,
    Small,
}

pub fn render_button(
    id: impl Into<ElementId>,
    size: ButtonSize,
    enabled: bool,
    palette: &Palette,
) -> Stateful<Div> {
    let (height, padding, text_size) = match size {
        ButtonSize::Regular => (28., 14., 12.5),
        ButtonSize::Small => (24., 10., 11.),
    };
    let hover = palette.button_hover;
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap_1p5()
        .h(px(height))
        .px(px(padding))
        .rounded_full()
        .bg(rgb(palette.button))
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(text_size))
        .map(|button| {
            if enabled {
                button
                    .text_color(rgb(palette.button_text))
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgb(hover)))
            } else {
                button.text_color(rgb(palette.text_faint))
            }
        })
}

pub fn render_small_button(
    id: impl Into<ElementId>,
    label: &'static str,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    render_button(id, ButtonSize::Small, true, palette)
        .on_click(on_click)
        .child(label)
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub struct Segment {
    pub label: SharedString,
    pub selected: bool,
    pub on_click: ClickHandler,
}

pub fn render_segmented(
    id: &'static str,
    segments: Vec<Segment>,
    palette: &Palette,
) -> impl IntoElement {
    let divider = palette.button_divider;
    let count = segments.len();
    let hover = palette.button_hover;
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(28.))
        .p(px(2.))
        .rounded_full()
        .bg(rgb(palette.button))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .children(
            segments
                .into_iter()
                .enumerate()
                .flat_map(move |(index, segment)| {
                    let button = div()
                        .id((id, index))
                        .h_full()
                        .flex()
                        .items_center()
                        .px(px(12.))
                        .rounded_full()
                        .cursor_pointer()
                        .map(|button| {
                            if segment.selected {
                                button
                                    .bg(rgb(hover))
                                    .text_color(rgb(palette.button_text))
                            } else {
                                button
                                    .text_color(rgb(palette.text_muted))
                                    .hover(|style| style.text_color(rgb(palette.button_text)))
                            }
                        })
                        .on_click(segment.on_click)
                        .child(segment.label)
                        .into_any_element();
                    let separator = (index + 1 < count).then(|| {
                        div()
                            .flex_none()
                            .w(px(1.))
                            .h(px(14.))
                            .mx(px(2.))
                            .bg(rgb(divider))
                            .into_any_element()
                    });
                    std::iter::once(button).chain(separator)
                }),
        )
}
