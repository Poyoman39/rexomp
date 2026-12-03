use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::*, px, rgb, rgba,
};

use crate::diff::FileStatus;
use crate::review::ReviewView;
use crate::rows::VIEWED_OPACITY;
use crate::scrollbar::{SCROLLBAR_GUTTER, ScrollSource};
use crate::theme::Palette;
use crate::tree::{TreeEntry, TreeRow, flatten_tree};

const TREE_WIDTH: f32 = 252.;
const FOLDER_ROW_HEIGHT: f32 = 24.;
const FILE_ROW_HEIGHT: f32 = 28.;
const INDENT: f32 = 14.;

impl ReviewView {
    pub fn render_tree(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = flatten_tree(&self.tree, &self.collapsed_folders);
        let current = self.top_file();
        div()
            .relative()
            .flex_none()
            .w(px(TREE_WIDTH))
            .h_full()
            .child(
                div()
                    .id("tree")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.tree_scroll)
                    .pt_1()
                    .pr(px(SCROLLBAR_GUTTER))
                    .pb_2()
                    .children(rows.iter().enumerate().map(|(index, row)| {
                        self.render_tree_row(index, row, current, palette, cx)
                    })),
            )
            .children(self.render_scrollbar_for(
                ScrollSource::Element(self.tree_scroll.clone()),
                "tree-card",
                palette,
                cx,
            ))
    }

    fn render_tree_row(
        &self,
        index: usize,
        row: &TreeRow,
        current: Option<usize>,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let base = div()
            .id(("tree-row", index))
            .flex()
            .items_center()
            .px_1p5()
            .rounded_lg()
            .border_1()
            .border_color(rgba(palette.transparent))
            .cursor_pointer()
            .children((0..row.depth).map(|_| render_indent_guide(palette)));
        let text = palette.text;
        match row.entry {
            TreeEntry::Folder {
                name,
                path,
                collapsed,
            } => {
                let folder_path = path.to_string();
                base.h(px(FOLDER_ROW_HEIGHT))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_muted))
                    .hover(move |style| style.text_color(rgb(text)))
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.toggle_folder(&folder_path, cx)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(INDENT))
                            .text_color(rgb(palette.text_faint))
                            .child(if collapsed { "▸" } else { "▾" }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(name.to_string())),
                    )
                    .into_any_element()
            }
            TreeEntry::File { name, file } => {
                let diff = &self.review.files[file];
                let pill_hover = palette.pill_hover;
                let viewed = self.viewed_files.contains(&diff.path);
                base.h(px(FILE_ROW_HEIGHT))
                    .text_size(px(13.))
                    .text_color(rgb(palette.text))
                    .map(|row| {
                        if current == Some(file) {
                            row.bg(rgb(palette.pill_selected))
                                .border_color(rgb(palette.pill_border))
                        } else {
                            row.hover(move |style| style.bg(rgb(pill_hover)))
                        }
                    })
                    .on_click(cx.listener(move |view, _, _, cx| view.reveal_file(file, cx)))
                    .when(viewed, |row| row.opacity(VIEWED_OPACITY))
                    .child(render_status_mark(diff.status, palette))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl_1p5()
                            .truncate()
                            .child(SharedString::from(name.to_string())),
                    )
                    .when(viewed, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .pl_2()
                                .text_size(px(11.))
                                .text_color(rgb(palette.text_muted))
                                .child("✓"),
                        )
                    })
                    .when(!diff.binary, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .flex()
                                .gap_1()
                                .pl_2()
                                .text_size(px(11.))
                                .child(
                                    div()
                                        .text_color(rgb(palette.added_text))
                                        .child(format!("+{}", diff.added)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(palette.removed_text))
                                        .child(format!("−{}", diff.removed)),
                                ),
                        )
                    })
                    .into_any_element()
            }
        }
    }
}

pub fn render_sidebar_toggle(
    visible: bool,
    palette: &Palette,
    cx: &mut Context<ReviewView>,
) -> impl IntoElement {
    let color = if visible {
        palette.text_muted
    } else {
        palette.text_faint
    };
    let hover = palette.hover;
    div()
        .id("sidebar-toggle")
        .flex_none()
        .p_1()
        .mr_1()
        .rounded_md()
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(hover)))
        .on_click(cx.listener(|view, _, _, cx| {
            cx.stop_propagation();
            view.toggle_tree(cx);
        }))
        .child(
            div()
                .w(px(16.))
                .h(px(12.))
                .flex()
                .rounded(px(3.))
                .border_1()
                .border_color(rgb(color))
                .child(
                    div()
                        .w(px(5.))
                        .h_full()
                        .border_r_1()
                        .border_color(rgb(color))
                        .when(visible, |bar| bar.bg(rgba(palette.scroll_thumb))),
                ),
        )
}

fn render_indent_guide(palette: &Palette) -> impl IntoElement {
    div()
        .flex_none()
        .w(px(INDENT))
        .h_full()
        .flex()
        .justify_center()
        .child(div().w(px(1.)).h_full().bg(rgb(palette.guide)))
}

fn render_status_mark(status: FileStatus, palette: &Palette) -> impl IntoElement {
    let mark = div()
        .flex_none()
        .size(px(12.))
        .flex()
        .items_center()
        .justify_center();
    match status {
        FileStatus::Modified => {
            mark.child(div().size(px(6.)).rounded_full().bg(rgb(palette.accent)))
        }
        FileStatus::Added => render_boxed_mark(mark, "+", palette.added_text),
        FileStatus::Deleted => render_boxed_mark(mark, "−", palette.removed_text),
    }
}

fn render_boxed_mark(mark: gpui::Div, sign: &'static str, color: u32) -> gpui::Div {
    mark.rounded(px(3.))
        .border_1()
        .border_color(rgb(color))
        .text_color(rgb(color))
        .text_size(px(10.))
        .line_height(px(10.))
        .child(sign)
}
