use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, FontWeight, HighlightStyle, ImgResourceLoader, IntoElement,
    ObjectFit, ParentElement, Resource, Stateful, Styled, StyledImage, StyledText, Window, div,
    img, prelude::*, px, rgb, rgba,
};

use crate::badge::{BADGE_TEXT, DECORATIONS, LABELS, Tag, render_comment_body};
use crate::button::{ButtonSize, render_button, render_small_button};
use crate::diff::LineKind;
use crate::highlight::Token;
use crate::panel::PanelItem;
use crate::review::{LineRef, ReviewView, Row};
use crate::scrollbar::SCROLLBAR_GUTTER;
use crate::theme::{self, Palette};

const MARKER_WIDTH: f32 = 20.;
const NUMBER_WIDTH: f32 = 52.;
const SIGN_WIDTH: f32 = 20.;
const GUTTER_WIDTH: f32 = MARKER_WIDTH + 2. * NUMBER_WIDTH + SIGN_WIDTH;
const LINE_HEIGHT: f32 = 20.;
const NOTE_WIDTH: f32 = 720.;
const PREVIEW_HEIGHT: f32 = 360.;
pub const VIEWED_OPACITY: f32 = 0.5;

impl ReviewView {
    pub fn render_row(
        &self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(trace) = &self.trace {
            trace.count_row(describe_row(self.rows.get(row).copied()));
        }
        let palette = theme::active(cx);
        match self.rows.get(row).copied() {
            Some(Row::File(file)) => self.render_file_header(file, palette, cx),
            Some(Row::Preview(file)) => self.render_preview(file, palette, window, cx),
            Some(Row::Hunk(file, hunk)) => self.render_hunk_header(file, hunk, palette),
            Some(Row::Line(anchor)) => self.render_line(row, anchor, palette, cx),
            Some(Row::Thread(thread)) => self.render_inline_thread(row, thread, palette, cx),
            Some(Row::Comment(anchor)) => self.render_inline_comment(row, anchor, palette, cx),
            Some(Row::Editor) => self.render_editor(palette, cx),
            None => div().into_any_element(),
        }
    }

    fn render_file_header(
        &self,
        file: usize,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let diff = &self.review.files[file];
        let collapsed = self.collapsed_files.contains(&diff.path);
        let viewed = self.viewed_files.contains(&diff.path);
        let hover = palette.hover;
        div()
            .px(px(SCROLLBAR_GUTTER))
            .pt(px(if file == 0 { 8. } else { 16. }))
            .pb_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_1p5()
                    .pr_1()
                    .py_1()
                    .rounded_lg()
                    .bg(rgb(palette.surface))
                    .border_1()
                    .border_color(rgb(palette.border_muted))
                    .text_size(px(12.))
                    .child(
                        div()
                            .id(("collapse-file", file))
                            .flex_none()
                            .w(px(20.))
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(rgb(palette.text_faint))
                            .hover(move |style| style.bg(rgb(hover)))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.toggle_file_collapsed(file, cx)
                            }))
                            .child(if collapsed { "▸" } else { "▾" }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .when(viewed, |title| title.opacity(VIEWED_OPACITY))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(diff.path.clone()),
                            )
                            .when(!diff.binary, |title| {
                                title
                                    .child(
                                        div()
                                            .text_color(rgb(palette.added_text))
                                            .child(format!("+{}", diff.added)),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(palette.removed_text))
                                            .child(format!("−{}", diff.removed)),
                                    )
                            })
                            .when(diff.hunks.is_empty(), |title| {
                                title.child(
                                    div()
                                        .text_color(rgb(palette.text_muted))
                                        .child("no text changes"),
                                )
                            }),
                    )
                    .child(render_viewed_toggle(file, viewed, palette, cx)),
            )
            .into_any_element()
    }

    fn render_preview(
        &self,
        file: usize,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(preview) = self.review.previews.get(file).and_then(Option::as_ref) else {
            return div().into_any_element();
        };
        let panes: Vec<(&'static str, &Arc<Path>)> = match (&preview.old, &preview.new) {
            (Some(old), Some(new)) => vec![("Before", old), ("After", new)],
            (None, Some(new)) => vec![("Added", new)],
            (Some(old), None) => vec![("Deleted", old)],
            (None, None) => Vec::new(),
        };
        div()
            .px(px(SCROLLBAR_GUTTER))
            .pb_2()
            .flex()
            .justify_center()
            .gap_2()
            .children(
                panes
                    .into_iter()
                    .map(|(label, path)| render_image_pane(label, path, palette, window, cx)),
            )
            .into_any_element()
    }

    fn render_hunk_header(&self, file: usize, hunk: usize, palette: &Palette) -> AnyElement {
        div()
            .flex()
            .w_full()
            .bg(rgba(palette.hunk_line))
            .text_color(rgb(palette.text_faint))
            .font_family(theme::MONO_FONT)
            .text_size(px(11.))
            .line_height(px(LINE_HEIGHT))
            .mt_1()
            .py_0p5()
            .child(div().flex_none().w(px(GUTTER_WIDTH)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.review.files[file].hunks[hunk].header.clone()),
            )
            .into_any_element()
    }

    fn render_line(
        &self,
        row: usize,
        anchor: LineRef,
        palette: &'static Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let line = self.diff_line(anchor);
        let (line_background, gutter_background, sign) = match line.kind {
            LineKind::Added => (palette.added_line, palette.added_gutter, "+"),
            LineKind::Removed => (palette.removed_line, palette.removed_gutter, "-"),
            LineKind::Context => (palette.transparent, palette.transparent, " "),
        };
        let background = if self.flash == Some(anchor) {
            palette.flash_line
        } else {
            line_background
        };
        let spans = self.line_spans(anchor).iter().map(|(range, token)| {
            (
                range.clone(),
                HighlightStyle {
                    color: Some(rgb(palette.color_of(*token)).into()),
                    ..HighlightStyle::default()
                },
            )
        });
        div()
            .id(("line", row))
            .group("line")
            .flex()
            .w_full()
            .bg(rgba(background))
            .when(line.kind == LineKind::Context, |row| {
                row.hover(|style| style.bg(rgba(palette.line_hover)))
            })
            .font_family(theme::MONO_FONT)
            .text_size(px(12.))
            .line_height(px(LINE_HEIGHT))
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, window, cx| view.open_editor(anchor, window, cx)))
            .child(self.render_markers(anchor, palette, cx))
            .child(render_number(line.old, gutter_background, palette))
            .child(render_number(line.new, gutter_background, palette))
            .child(
                div()
                    .flex_none()
                    .w(px(SIGN_WIDTH))
                    .text_center()
                    .text_color(rgb(palette.text_faint))
                    .child(sign),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pr_4()
                    .child(StyledText::new(line.text.clone()).with_highlights(spans)),
            )
            .into_any_element()
    }

    fn line_spans(&self, anchor: LineRef) -> &[(Range<usize>, Token)] {
        self.highlights
            .get(anchor.file)
            .and_then(Option::as_ref)
            .and_then(|file| file.get(anchor.hunk))
            .and_then(|hunk| hunk.get(anchor.line))
            .map_or(&[], Vec::as_slice)
    }

    fn render_markers(
        &self,
        anchor: LineRef,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let has_comment = self.comments.contains_key(&anchor);
        let thread = self
            .threads
            .iter()
            .position(|placed| placed.anchor == Some(anchor));
        let accent = self.review.mode.colors(palette).accent;
        div()
            .flex_none()
            .w(px(MARKER_WIDTH))
            .flex()
            .items_center()
            .justify_center()
            .gap_0p5()
            .when(has_comment, |markers| {
                markers.child(
                    render_marker("comment-marker", PanelItem::Comment(anchor), cx)
                        .size(px(8.))
                        .bg(rgb(accent)),
                )
            })
            .when_some(thread, |markers, thread| {
                markers.child(
                    render_marker("thread-marker", PanelItem::Thread(thread), cx)
                        .size(px(8.))
                        .border_1()
                        .border_color(rgb(palette.github_mark)),
                )
            })
            .when(!has_comment && thread.is_none(), |markers| {
                markers.child(
                    div()
                        .size(px(14.))
                        .rounded(px(3.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(palette.button))
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .text_color(rgb(palette.text_muted))
                        .invisible()
                        .group_hover("line", |style| style.visible())
                        .child("+"),
                )
            })
    }

    fn render_inline_comment(
        &self,
        row: usize,
        anchor: LineRef,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = self
            .comments
            .get(&anchor)
            .map(String::as_str)
            .unwrap_or_default();
        let accent = self.review.mode.colors(palette).accent;
        let hover = palette.hover;
        render_note_row()
            .child(
                div()
                    .id(("inline-comment", row))
                    .group("inline-comment")
                    .max_w(px(NOTE_WIDTH))
                    .flex()
                    .items_start()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .bg(rgb(palette.surface))
                    .border_l_2()
                    .border_color(rgb(accent))
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgb(hover)))
                    .on_click(
                        cx.listener(move |view, _, window, cx| {
                            view.open_editor(anchor, window, cx)
                        }),
                    )
                    .child(render_comment_body(
                        body,
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .text_color(rgb(palette.text)),
                    ))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .gap_1()
                            .invisible()
                            .group_hover("inline-comment", |style| style.visible())
                            .child(render_small_button(
                                "edit",
                                "Edit",
                                palette,
                                cx.listener(move |view, _, window, cx| {
                                    cx.stop_propagation();
                                    view.open_editor(anchor, window, cx);
                                }),
                            ))
                            .child(render_small_button(
                                "delete",
                                "Delete",
                                palette,
                                cx.listener(move |view, _, _, cx| {
                                    cx.stop_propagation();
                                    view.delete_comment(anchor, cx);
                                }),
                            )),
                    ),
            )
            .into_any_element()
    }

    fn render_inline_thread(
        &self,
        row: usize,
        thread: usize,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(placed) = self.threads.get(thread) else {
            return div().into_any_element();
        };
        let hover = palette.hover;
        render_note_row()
            .child(
                div()
                    .id(("inline-thread", row))
                    .max_w(px(NOTE_WIDTH))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .bg(rgb(palette.surface))
                    .border_l_2()
                    .border_color(rgb(palette.github_mark))
                    .when(placed.thread.resolved, |block| block.opacity(0.55))
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgb(hover)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.reveal_card(PanelItem::Thread(thread), cx)
                    }))
                    .children(placed.thread.comments.iter().map(|comment| {
                        div()
                            .flex()
                            .gap_2()
                            .text_size(px(12.))
                            .child(
                                div()
                                    .flex_none()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(comment.author.clone()),
                            )
                            .child(render_comment_body(
                                &comment.body,
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(palette.text_muted))
                                    .line_clamp(2),
                            ))
                    })),
            )
            .into_any_element()
    }

    fn render_editor(&self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = self.editor.as_ref() else {
            return div().into_any_element();
        };
        let badge = editor.badge;
        let selected_label = badge.map(|badge| badge.label.name);
        let selected_decoration = badge
            .and_then(|badge| badge.decoration)
            .map(|decoration| decoration.name);
        render_note_row()
            .child(
                div()
                    .max_w(px(NOTE_WIDTH))
                    .p_2()
                    .rounded_lg()
                    .bg(rgb(palette.surface))
                    .border_1()
                    .border_color(rgb(palette.border_muted))
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .children(LABELS.iter().map(|&label| {
                                render_badge_chip(
                                    label,
                                    selected_label == Some(label.name),
                                    true,
                                    palette,
                                )
                                .on_click(cx.listener(
                                    move |view, _, _, cx| view.toggle_badge_label(label, cx),
                                ))
                            }))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(1.))
                                    .h(px(14.))
                                    .mx_1()
                                    .bg(rgb(palette.button_divider)),
                            )
                            .children(DECORATIONS.iter().map(|&decoration| {
                                render_badge_chip(
                                    decoration,
                                    selected_decoration == Some(decoration.name),
                                    badge.is_some(),
                                    palette,
                                )
                                .when(badge.is_some(), |chip| {
                                    chip.on_click(cx.listener(move |view, _, _, cx| {
                                        view.toggle_badge_decoration(decoration, cx)
                                    }))
                                })
                            })),
                    )
                    .child(editor.input.clone())
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(palette.text_faint))
                            .child("Enter to save · Esc to cancel"),
                    ),
            )
            .into_any_element()
    }
}

fn render_note_row() -> gpui::Div {
    div().pl(px(GUTTER_WIDTH)).pr_4().py_1()
}

fn render_badge_chip(tag: Tag, selected: bool, enabled: bool, palette: &Palette) -> Stateful<Div> {
    render_button(tag.name, ButtonSize::Small, enabled, palette)
        .child(tag.name)
        .when(selected, |chip| {
            chip.bg(rgb(tag.color))
                .text_color(rgb(BADGE_TEXT))
                .hover(move |style| style.bg(rgb(tag.color)))
        })
}

fn render_viewed_toggle(
    file: usize,
    viewed: bool,
    palette: &Palette,
    cx: &mut Context<ReviewView>,
) -> impl IntoElement {
    let box_color = if viewed {
        palette.accent
    } else {
        palette.text_faint
    };
    render_button(("viewed-file", file), ButtonSize::Small, true, palette)
        .on_click(cx.listener(move |view, _, _, cx| view.toggle_file_viewed(file, cx)))
        .child(
            div()
                .size(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .border_1()
                .border_color(rgb(box_color))
                .when(viewed, |check| {
                    check
                        .bg(rgb(palette.accent))
                        .text_color(rgb(palette.card))
                        .text_size(px(9.))
                        .child("✓")
                }),
        )
        .child("Viewed")
}

fn render_image_pane(
    label: &'static str,
    path: &Arc<Path>,
    palette: &Palette,
    window: &mut Window,
    cx: &mut Context<ReviewView>,
) -> AnyElement {
    let dimensions = (path.extension().is_none_or(|extension| extension != "svg"))
        .then(|| window.get_asset::<ImgResourceLoader>(&Resource::Path(path.clone()), cx))
        .flatten()
        .and_then(Result::ok)
        .map(|image| {
            let size = image.size(0);
            format!("{}×{}", size.width.0, size.height.0)
        });
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.text_muted))
                .child(label),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .p_2()
                .rounded_md()
                .bg(rgb(palette.inset))
                .border_1()
                .border_color(rgb(palette.border_muted))
                .child(
                    img(path.clone())
                        .max_w_full()
                        .max_h(px(PREVIEW_HEIGHT))
                        .object_fit(ObjectFit::Contain),
                ),
        )
        .children(dimensions.map(|dimensions| {
            div()
                .text_size(px(11.))
                .text_color(rgb(palette.text_faint))
                .child(dimensions)
        }))
        .into_any_element()
}

fn render_number(number: Option<u32>, background: u32, palette: &Palette) -> impl IntoElement {
    div()
        .flex_none()
        .w(px(NUMBER_WIDTH))
        .pr_2()
        .text_right()
        .when(number.is_some(), |cell| cell.bg(rgba(background)))
        .text_color(rgb(palette.text_faint))
        .child(number.map(|number| number.to_string()).unwrap_or_default())
}

fn render_marker(
    id: &'static str,
    target: PanelItem,
    cx: &mut Context<ReviewView>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .rounded_full()
        .cursor_pointer()
        .on_click(cx.listener(move |view, _, _, cx| {
            cx.stop_propagation();
            view.reveal_card(target, cx);
        }))
}

fn describe_row(row: Option<Row>) -> &'static str {
    match row {
        Some(Row::File(_)) => "file",
        Some(Row::Preview(_)) => "preview",
        Some(Row::Hunk(..)) => "hunk",
        Some(Row::Line(_)) => "line",
        Some(Row::Thread(_)) => "thread",
        Some(Row::Comment(_)) => "comment",
        Some(Row::Editor) => "editor",
        None => "none",
    }
}
