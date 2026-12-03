use std::collections::{BTreeMap, HashMap, HashSet};
use std::iter::once;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, IntoElement, ListAlignment, ListOffset,
    ListState, MouseButton, MouseMoveEvent, ParentElement, Render, ScrollHandle, SharedString,
    Styled, Subscription, Task, Window, div, list, prelude::*, px, rgb, rgba,
};

use crate::badge::{Badge, Tag, build_badge_markdown, parse_badge};
use crate::command::{first_line, run_shell};
use crate::diff::{DiffLine, FileDiff, LineKind};
use crate::highlight::{FileSpans, Highlighter};
use crate::input::{InputEvent, TextInput};
use crate::load::{Loaded, Review, Side, Thread, load_review};
use crate::scrollbar::{ScrollDrag, ScrollSource, render_scrollbar};
use crate::sidebar::render_sidebar_toggle;
use crate::submit::{DraftComment, DraftReply, build_submission};
use crate::theme::{self, Palette};
use crate::trace::{FrameTrace, Section, install_trace, render_trace_probe, time_section};
use crate::tree::{TreeNode, build_tree};

pub struct Commands {
    pub load: String,
    pub submit: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LineRef {
    pub file: usize,
    pub hunk: usize,
    pub line: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Row {
    File(usize),
    Preview(usize),
    Hunk(usize, usize),
    Line(LineRef),
    Thread(usize),
    Comment(LineRef),
    Editor,
}

pub struct Editor {
    pub anchor: LineRef,
    pub input: Entity<TextInput>,
    pub badge: Option<Badge>,
    _subscription: Subscription,
}

pub enum Status {
    Sent(SharedString),
    Failed(SharedString),
}

pub struct PlacedThread {
    pub thread: Thread,
    pub file: Option<usize>,
    pub anchor: Option<LineRef>,
    pub reply: Entity<TextInput>,
}

pub struct ReviewView {
    commands: Commands,
    pub review: Review,
    window_title: String,
    pub rows: Vec<Row>,
    pub list_state: ListState,
    pub comments: BTreeMap<LineRef, String>,
    pub editor: Option<Editor>,
    pub flash: Option<LineRef>,
    flash_task: Option<Task<()>>,
    pub panel_scroll: ScrollHandle,
    pub sending: bool,
    pub loading: bool,
    pub selected_event: usize,
    pub status: Option<Status>,
    pub threads: Vec<PlacedThread>,
    pub replies: BTreeMap<String, String>,
    pub tree: Vec<TreeNode>,
    pub collapsed_folders: HashSet<String>,
    pub collapsed_files: HashSet<SharedString>,
    pub viewed_files: HashSet<SharedString>,
    pub tree_visible: bool,
    pub tree_scroll: ScrollHandle,
    scroll_drag: Option<ScrollDrag>,
    pub trace: Option<Rc<FrameTrace>>,
    pub highlights: Vec<Option<FileSpans>>,
    _highlighting: Task<()>,
    _appearance: Subscription,
}

impl ReviewView {
    pub fn new(
        commands: Commands,
        loaded: Loaded,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Loaded { review, threads } = loaded;
        let threads = place_threads(&review.files, threads, HashMap::new(), cx);
        let comments = BTreeMap::new();
        let rows = build_rows(&review, &threads, &comments, &HashSet::new(), None);
        let list_state = ListState::new(rows.len(), ListAlignment::Top, px(600.));
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            theme::apply_appearance(window.appearance(), cx);
            cx.notify();
        });
        let trace = FrameTrace::from_env();
        if let Some(trace) = &trace {
            install_trace(trace.clone(), cx);
        }
        Self {
            commands,
            window_title: format_window_title(&review.title),
            tree: build_file_tree(&review.files),
            highlights: review.files.iter().map(|_| None).collect(),
            _highlighting: spawn_highlighting(review.files.clone(), cx),
            review,
            rows,
            list_state,
            comments,
            editor: None,
            flash: None,
            flash_task: None,
            panel_scroll: ScrollHandle::new(),
            sending: false,
            loading: false,
            selected_event: 0,
            status: None,
            threads,
            replies: BTreeMap::new(),
            collapsed_folders: HashSet::new(),
            collapsed_files: HashSet::new(),
            viewed_files: HashSet::new(),
            tree_visible: true,
            tree_scroll: ScrollHandle::new(),
            scroll_drag: None,
            trace,
            _appearance: appearance,
        }
    }

    fn snap_diff_scroll(&self, scale_factor: f32) {
        let top = self.list_state.logical_scroll_top();
        let scrolled = -self.list_state.scroll_px_offset_for_scrollbar().y;
        let shift = (scrolled * scale_factor).round() / scale_factor - scrolled;
        if shift != px(0.) {
            let offset = top.offset_in_item + shift;
            self.list_state.scroll_to(ListOffset {
                item_ix: top.item_ix,
                offset_in_item: if offset < px(0.) {
                    offset + px(1. / scale_factor)
                } else {
                    offset
                },
            });
        }
    }

    pub fn diff_line(&self, anchor: LineRef) -> &DiffLine {
        &self.review.files[anchor.file].hunks[anchor.hunk].lines[anchor.line]
    }

    pub fn pending_count(&self) -> usize {
        self.comments.len() + self.replies.len()
    }

    pub fn reveal_file(&mut self, file: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.iter().position(|row| *row == Row::File(file)) {
            self.list_state.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
            cx.notify();
        }
    }

    pub fn toggle_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.collapsed_folders.remove(path) {
            self.collapsed_folders.insert(path.to_string());
        }
        cx.notify();
    }

    pub fn toggle_tree(&mut self, cx: &mut Context<Self>) {
        self.tree_visible = !self.tree_visible;
        cx.notify();
    }

    pub fn toggle_file_collapsed(&mut self, file: usize, cx: &mut Context<Self>) {
        let collapsed = !self.collapsed_files.contains(&self.review.files[file].path);
        self.set_file_collapsed(file, collapsed, cx);
        cx.notify();
    }

    pub fn toggle_file_viewed(&mut self, file: usize, cx: &mut Context<Self>) {
        let path = self.review.files[file].path.clone();
        let viewed = !self.viewed_files.remove(&path);
        if viewed {
            self.viewed_files.insert(path);
        }
        self.set_file_collapsed(file, viewed, cx);
        cx.notify();
    }

    fn set_file_collapsed(&mut self, file: usize, collapsed: bool, cx: &mut Context<Self>) {
        let path = self.review.files[file].path.clone();
        let changed = if collapsed {
            self.collapsed_files.insert(path)
        } else {
            self.collapsed_files.remove(&path)
        };
        if !changed {
            return;
        }
        if collapsed
            && self
                .editor
                .as_ref()
                .is_some_and(|editor| editor.anchor.file == file)
        {
            self.save_editor(cx);
        }
        let Some(header) = self.rows.iter().position(|row| *row == Row::File(file)) else {
            return;
        };
        let body_end = self.rows[header + 1..]
            .iter()
            .position(|row| matches!(row, Row::File(_)))
            .map_or(self.rows.len(), |end| header + 1 + end);
        let top = self.list_state.logical_scroll_top().item_ix;
        self.sync_rows();
        if (header + 1..body_end).contains(&top) {
            self.list_state.scroll_to(ListOffset {
                item_ix: header,
                offset_in_item: px(0.),
            });
        }
    }

    pub fn top_file(&self) -> Option<usize> {
        let top = self.list_state.logical_scroll_top().item_ix;
        self.rows
            .get(..=top)?
            .iter()
            .rev()
            .find_map(|row| match row {
                Row::File(file) | Row::Preview(file) | Row::Hunk(file, _) => Some(*file),
                Row::Line(anchor) | Row::Comment(anchor) => Some(anchor.file),
                Row::Thread(thread) => self.threads.get(*thread).and_then(|placed| placed.file),
                Row::Editor => None,
            })
    }

    pub fn render_scrollbar_for(
        &self,
        source: ScrollSource,
        group: &'static str,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        render_scrollbar(
            &source,
            group,
            palette.scroll_thumb,
            cx.processor(|view, drag: ScrollDrag, _, cx| {
                view.scroll_drag = Some(drag);
                cx.notify();
            }),
        )
    }

    fn drag_scrollbar(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button == Some(MouseButton::Left) {
            if let Some(drag) = self.scroll_drag.as_ref() {
                drag.drag_to(event.position.y);
                cx.notify();
            }
        } else {
            self.release_scrollbar(cx);
        }
    }

    fn release_scrollbar(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.scroll_drag.take() {
            drag.release();
            cx.notify();
        }
    }

    pub fn open_editor(&mut self, anchor: LineRef, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.anchor == anchor)
        {
            return;
        }
        let existing = self.comments.get(&anchor).map(String::as_str).unwrap_or("");
        let (badge, text) =
            parse_badge(existing).map_or((None, existing), |(badge, rest)| (Some(badge), rest));
        let input = cx.new(|cx| TextInput::new("Leave a comment", text, cx));
        let subscription = cx.subscribe(&input, |view: &mut Self, _, event, cx| match event {
            InputEvent::Submit => view.save_editor(cx),
            InputEvent::Cancel => view.close_editor(cx),
        });
        window.focus(&input.read(cx).focus_handle(cx));
        self.editor = Some(Editor {
            anchor,
            input,
            badge,
            _subscription: subscription,
        });
        self.sync_rows();
        if let Some(row) = self.rows.iter().position(|row| *row == Row::Editor) {
            self.list_state.scroll_to_reveal_item(row);
        }
        cx.notify();
    }

    pub fn delete_comment(&mut self, anchor: LineRef, cx: &mut Context<Self>) {
        self.comments.remove(&anchor);
        self.sync_rows();
        cx.notify();
    }

    pub fn toggle_badge_label(&mut self, label: Tag, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.as_mut() {
            editor.badge = match editor.badge {
                Some(badge) if badge.label.name == label.name => None,
                badge => Some(Badge {
                    label,
                    decoration: badge.and_then(|badge| badge.decoration),
                }),
            };
            cx.notify();
        }
    }

    pub fn toggle_badge_decoration(&mut self, decoration: Tag, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.as_mut() {
            editor.badge = editor.badge.map(|badge| Badge {
                decoration: (badge.decoration.map(|tag| tag.name) != Some(decoration.name))
                    .then_some(decoration),
                ..badge
            });
            cx.notify();
        }
    }

    pub fn reveal_line(&mut self, anchor: LineRef, cx: &mut Context<Self>) {
        self.set_file_collapsed(anchor.file, false, cx);
        let Some(row) = self.rows.iter().position(|row| *row == Row::Line(anchor)) else {
            return;
        };
        self.list_state.scroll_to_reveal_item(row);
        self.flash = Some(anchor);
        self.flash_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1200))
                .await;
            view.update(cx, |view, cx| {
                view.flash = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn choose_event(&mut self, event: usize, cx: &mut Context<Self>) {
        self.selected_event = event;
        cx.notify();
    }

    pub fn submit(&mut self, cx: &mut Context<Self>) {
        if self.sending || self.pending_count() == 0 {
            return;
        }
        let comments = self.comments.iter().map(|(anchor, body)| DraftComment {
            path: &self.review.files[anchor.file].path,
            line: self.diff_line(*anchor),
            body,
        });
        let replies = self
            .replies
            .iter()
            .map(|(thread, body)| DraftReply { thread, body });
        let event = self
            .review
            .mode
            .events
            .get(self.selected_event)
            .map(String::as_str);
        let payload = build_submission(event, comments, replies).to_string();
        let command = self.commands.submit.clone();
        let sent = (self.comments.clone(), self.replies.clone());
        self.sending = true;
        self.status = None;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { run_shell(&command, Some(&payload)) })
                .await;
            view.update(cx, |view, cx| view.finish_submit(result, sent, cx))
                .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        let command = self.commands.load.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load_review(&command) })
                .await;
            view.update(cx, |view, cx| view.apply_load(result, cx)).ok();
        })
        .detach();
        cx.notify();
    }

    pub fn edit_reply(&mut self, thread: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self
            .threads
            .get(thread)
            .map(|placed| placed.thread.id.clone())
        else {
            return;
        };
        let body = self.replies.remove(&id).unwrap_or_default();
        let input = create_reply_input(id, &body, cx);
        window.focus(&input.read(cx).focus_handle(cx));
        if let Some(placed) = self.threads.get_mut(thread) {
            placed.reply = input;
        }
        cx.notify();
    }

    pub fn delete_reply(&mut self, thread_id: &str, cx: &mut Context<Self>) {
        self.replies.remove(thread_id);
        cx.notify();
    }

    fn save_reply(&mut self, thread_id: String, input: Entity<TextInput>, cx: &mut Context<Self>) {
        let body = input.read(cx).text().trim().to_string();
        if body.is_empty() {
            return;
        }
        self.replies.insert(thread_id, body);
        input.update(cx, |input, cx| input.clear(cx));
        cx.notify();
    }

    fn close_editor(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        self.sync_rows();
        cx.notify();
    }

    fn save_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.as_ref() {
            let text = editor.input.read(cx).text().trim();
            if text.is_empty() {
                self.comments.remove(&editor.anchor);
            } else {
                let badge = editor.badge.map(build_badge_markdown).unwrap_or_default();
                self.comments
                    .insert(editor.anchor, format!("{badge}{text}"));
            }
        }
        self.close_editor(cx);
    }

    fn sync_rows(&mut self) {
        let rows = build_rows(
            &self.review,
            &self.threads,
            &self.comments,
            &self.collapsed_files,
            self.editor.as_ref().map(|editor| editor.anchor),
        );
        let prefix = self
            .rows
            .iter()
            .zip(&rows)
            .take_while(|(old, new)| old == new)
            .count();
        let suffix = self.rows[prefix..]
            .iter()
            .rev()
            .zip(rows[prefix..].iter().rev())
            .take_while(|(old, new)| old == new)
            .count();
        self.list_state.splice(
            prefix..self.rows.len() - suffix,
            rows.len() - prefix - suffix,
        );
        self.rows = rows;
    }

    fn finish_submit(
        &mut self,
        result: Result<String, String>,
        (sent_comments, sent_replies): (BTreeMap<LineRef, String>, BTreeMap<String, String>),
        cx: &mut Context<Self>,
    ) {
        self.sending = false;
        match result {
            Ok(output) => {
                self.comments
                    .retain(|anchor, body| sent_comments.get(anchor) != Some(body));
                self.replies
                    .retain(|thread, body| sent_replies.get(thread) != Some(body));
                self.status = Some(Status::Sent(
                    first_line(&output).unwrap_or("Sent").to_string().into(),
                ));
                self.sync_rows();
                self.reload(cx);
            }
            Err(error) => self.status = Some(Status::Failed(error.into())),
        }
        cx.notify();
    }

    fn apply_load(&mut self, result: Result<Loaded, String>, cx: &mut Context<Self>) {
        self.loading = false;
        match result {
            Ok(Loaded { review, threads }) => self.apply_review(review, threads, cx),
            Err(error) => self.status = Some(Status::Failed(error.into())),
        }
        cx.notify();
    }

    fn apply_review(&mut self, review: Review, threads: Vec<Thread>, cx: &mut Context<Self>) {
        self.save_editor(cx);
        let previous_replies: HashMap<String, Entity<TextInput>> = self
            .threads
            .drain(..)
            .map(|placed| (placed.thread.id, placed.reply))
            .collect();
        let same_diff =
            self.review.files == review.files && self.review.previews == review.previews;
        if !same_diff {
            let drafts = self.comments.len();
            self.comments = remap_comments(
                &self.review.files,
                &review.files,
                std::mem::take(&mut self.comments),
            );
            let dropped = drafts - self.comments.len();
            if dropped > 0 {
                self.status = Some(Status::Failed(
                    format!("{dropped} draft comment(s) dropped: their lines left the diff").into(),
                ));
            }
            self.flash = None;
            drop_changed_viewed(
                &mut self.viewed_files,
                &mut self.collapsed_files,
                &self.review.files,
                &review.files,
            );
            self.tree = build_file_tree(&review.files);
            self.highlights = review.files.iter().map(|_| None).collect();
            self._highlighting = spawn_highlighting(review.files.clone(), cx);
        }
        self.threads = place_threads(&review.files, threads, previous_replies, cx);
        self.replies
            .retain(|id, _| self.threads.iter().any(|placed| placed.thread.id == *id));
        if self.selected_event >= review.mode.events.len() {
            self.selected_event = 0;
        }
        self.review = review;
        if same_diff {
            self.sync_rows();
        } else {
            let top = self.list_state.logical_scroll_top();
            self.rows = build_rows(
                &self.review,
                &self.threads,
                &self.comments,
                &self.collapsed_files,
                None,
            );
            self.list_state.reset(self.rows.len());
            self.list_state.scroll_to(top);
        }
    }
}

fn format_window_title(title: &str) -> String {
    format!("dinoculus — {title}")
}

fn build_file_tree(files: &[FileDiff]) -> Vec<TreeNode> {
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_ref()).collect();
    build_tree(&paths)
}

fn create_reply_input(
    thread_id: String,
    content: &str,
    cx: &mut Context<ReviewView>,
) -> Entity<TextInput> {
    let input = cx.new(|cx| TextInput::new("Reply", content, cx));
    cx.subscribe(
        &input,
        move |view: &mut ReviewView, input, event, cx| match event {
            InputEvent::Submit => view.save_reply(thread_id.clone(), input, cx),
            InputEvent::Cancel => input.update(cx, |input, cx| input.clear(cx)),
        },
    )
    .detach();
    input
}

fn place_threads(
    files: &[FileDiff],
    threads: Vec<Thread>,
    mut previous_replies: HashMap<String, Entity<TextInput>>,
    cx: &mut Context<ReviewView>,
) -> Vec<PlacedThread> {
    let mut placed: Vec<PlacedThread> = threads
        .into_iter()
        .map(|thread| {
            let file = files
                .iter()
                .position(|file| file.path.as_ref() == thread.path);
            let anchor = file
                .zip(thread.line)
                .and_then(|(file, line)| find_line(files, file, thread.side, line));
            let reply = previous_replies
                .remove(&thread.id)
                .unwrap_or_else(|| create_reply_input(thread.id.clone(), "", cx));
            PlacedThread {
                thread,
                file,
                anchor,
                reply,
            }
        })
        .collect();
    placed.sort_by(|a, b| thread_order(a).cmp(&thread_order(b)));
    placed
}

fn spawn_highlighting(files: Arc<[FileDiff]>, cx: &mut Context<ReviewView>) -> Task<()> {
    cx.spawn(async move |view, cx| {
        let background = cx.background_executor().clone();
        let highlighter = Arc::new(background.spawn(async { Highlighter::load() }).await);
        for file in 0..files.len() {
            let highlighter = highlighter.clone();
            let source = files.clone();
            let spans = background
                .spawn(async move { highlighter.highlight_file(&source[file]) })
                .await;
            let stored = view.update(cx, |view, cx| {
                if spans.is_some() {
                    view.highlights[file] = spans;
                    cx.notify();
                }
            });
            if stored.is_err() {
                return;
            }
        }
    })
}

fn thread_order(placed: &PlacedThread) -> (usize, &str, Option<LineRef>) {
    (
        placed.file.unwrap_or(usize::MAX),
        &placed.thread.path,
        placed.anchor,
    )
}

fn build_rows(
    review: &Review,
    threads: &[PlacedThread],
    comments: &BTreeMap<LineRef, String>,
    collapsed: &HashSet<SharedString>,
    editing: Option<LineRef>,
) -> Vec<Row> {
    let thread_rows: BTreeMap<LineRef, Vec<usize>> = threads
        .iter()
        .enumerate()
        .filter_map(|(index, placed)| placed.anchor.map(|anchor| (anchor, index)))
        .fold(BTreeMap::new(), |mut rows, (anchor, index)| {
            rows.entry(anchor).or_insert_with(Vec::new).push(index);
            rows
        });
    let thread_rows = &thread_rows;
    review
        .files
        .iter()
        .enumerate()
        .flat_map(|(file, diff)| {
            let body = (!collapsed.contains(&diff.path)).then(move || {
                review
                    .previews
                    .get(file)
                    .is_some_and(Option::is_some)
                    .then_some(Row::Preview(file))
                    .into_iter()
                    .chain(
                        diff.hunks
                            .iter()
                            .enumerate()
                            .flat_map(move |(hunk, lines)| {
                                once(Row::Hunk(file, hunk)).chain((0..lines.lines.len()).flat_map(
                                    move |line| {
                                        let anchor = LineRef { file, hunk, line };
                                        let note = if editing == Some(anchor) {
                                            Some(Row::Editor)
                                        } else {
                                            comments
                                                .contains_key(&anchor)
                                                .then_some(Row::Comment(anchor))
                                        };
                                        once(Row::Line(anchor))
                                            .chain(
                                                thread_rows
                                                    .get(&anchor)
                                                    .into_iter()
                                                    .flatten()
                                                    .copied()
                                                    .map(Row::Thread),
                                            )
                                            .chain(note)
                                    },
                                ))
                            }),
                    )
            });
            once(Row::File(file)).chain(body.into_iter().flatten())
        })
        .collect()
}

fn drop_changed_viewed(
    viewed: &mut HashSet<SharedString>,
    collapsed: &mut HashSet<SharedString>,
    old_files: &[FileDiff],
    new_files: &[FileDiff],
) {
    viewed.retain(|path| {
        let unchanged = find_file(old_files, path)
            .zip(find_file(new_files, path))
            .is_some_and(|(old, new)| old == new);
        if !unchanged {
            collapsed.remove(path);
        }
        unchanged
    });
}

fn find_file<'a>(files: &'a [FileDiff], path: &SharedString) -> Option<&'a FileDiff> {
    files.iter().find(|file| file.path == *path)
}

fn find_line(files: &[FileDiff], file: usize, side: Side, target: u32) -> Option<LineRef> {
    files[file]
        .hunks
        .iter()
        .enumerate()
        .find_map(|(hunk, diff)| {
            diff.lines
                .iter()
                .position(|line| match side {
                    Side::Right => line.kind != LineKind::Removed && line.new == Some(target),
                    Side::Left => line.kind != LineKind::Added && line.old == Some(target),
                })
                .map(|line| LineRef { file, hunk, line })
        })
}

fn remap_comments(
    old_files: &[FileDiff],
    new_files: &[FileDiff],
    comments: BTreeMap<LineRef, String>,
) -> BTreeMap<LineRef, String> {
    comments
        .into_iter()
        .filter_map(|(anchor, body)| {
            let old_file = &old_files[anchor.file];
            let line = &old_file.hunks[anchor.hunk].lines[anchor.line];
            let (side, number) = match line.kind {
                LineKind::Removed => (Side::Left, line.old?),
                LineKind::Added | LineKind::Context => (Side::Right, line.new?),
            };
            let file = new_files
                .iter()
                .position(|file| file.path == old_file.path)?;
            find_line(new_files, file, side, number).map(|anchor| (anchor, body))
        })
        .collect()
}

impl Render for ReviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(trace) = &self.trace {
            trace.start_frame();
        }
        self.snap_diff_scroll(window.scale_factor());
        let title = format_window_title(&self.review.title);
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        let palette = theme::active(cx);
        let diff = if self.rows.is_empty() {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(palette.text_muted))
                .child(format!("No changes against {}", self.review.refs.base))
                .into_any_element()
        } else {
            list(
                self.list_state.clone(),
                cx.processor(|view, row: usize, window, cx| view.render_row(row, window, cx)),
            )
            .size_full()
            .into_any_element()
        };
        let diff_scrollbar = self.render_scrollbar_for(
            ScrollSource::List(self.list_state.clone()),
            "diff-card",
            palette,
            cx,
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(palette.window))
            .text_color(rgb(palette.text))
            .text_size(px(13.))
            .on_mouse_move(cx.listener(|view, event, _, cx| view.drag_scrollbar(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| view.release_scrollbar(cx)),
            )
            .child(time_section(
                self.trace.as_ref(),
                Section::Strip,
                self.render_title_strip(palette, cx),
            ))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(theme::GAP))
                    .px(px(theme::GAP))
                    .pb(px(theme::GAP))
                    .when(self.tree_visible, |cards| {
                        cards.child(time_section(
                            self.trace.as_ref(),
                            Section::Tree,
                            self.render_tree(palette, cx),
                        ))
                    })
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .rounded(px(theme::CARD_RADIUS))
                            .border_1()
                            .border_color(rgb(palette.border))
                            .bg(rgb(palette.card))
                            .overflow_hidden()
                            .child(time_section(self.trace.as_ref(), Section::Diff, diff))
                            .children(diff_scrollbar),
                    )
                    .child(time_section(
                        self.trace.as_ref(),
                        Section::Panel,
                        self.render_panel(palette, cx),
                    )),
            )
            .children(self.trace.clone().map(render_trace_probe))
    }
}

impl ReviewView {
    fn render_title_strip(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let added: usize = self.review.files.iter().map(|file| file.added).sum();
        let removed: usize = self.review.files.iter().map(|file| file.removed).sum();
        let file_count = self.review.files.len();
        let files_label = if file_count == 1 { "file" } else { "files" };
        let colors = self.review.mode.colors(palette);
        div()
            .id("title-strip")
            .flex_none()
            .h(px(theme::TITLEBAR_HEIGHT))
            .flex()
            .items_center()
            .gap_2()
            .pl(px(theme::TRAFFIC_LIGHTS_WIDTH))
            .pr(px(theme::GAP + 6.))
            .text_size(px(12.))
            .text_color(rgb(palette.text_muted))
            .on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
            .child(render_sidebar_toggle(self.tree_visible, palette, cx))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text))
                    .child("dinoculus"),
            )
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .bg(rgba(colors.tint))
                    .text_color(rgb(colors.accent))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(11.))
                    .child(self.review.mode.label.clone()),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_shrink()
                    .truncate()
                    .text_color(rgb(palette.text))
                    .child(self.review.title.clone()),
            )
            .when_some(self.review.link.as_ref(), |strip, link| {
                let url = link.url.clone();
                strip.child(
                    render_pill(palette)
                        .id("link")
                        .text_color(rgb(palette.accent))
                        .cursor_pointer()
                        .hover(|style| style.underline())
                        .on_click(move |_, _, cx| cx.open_url(&url))
                        .child(link.label.clone()),
                )
            })
            .child(
                render_pill(palette)
                    .font_family(theme::MONO_FONT)
                    .child(self.review.refs.head.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(palette.text_faint))
                    .child("vs"),
            )
            .child(
                render_pill(palette)
                    .font_family(theme::MONO_FONT)
                    .child(self.review.refs.base.clone()),
            )
            .child(div().flex_1())
            .child(format!("{file_count} {files_label} changed"))
            .child(
                div()
                    .text_color(rgb(palette.text_faint))
                    .child(format!("{} / {file_count} viewed", self.viewed_files.len())),
            )
            .child(
                div()
                    .text_color(rgb(palette.added_text))
                    .child(format!("+{added}")),
            )
            .child(
                div()
                    .text_color(rgb(palette.removed_text))
                    .child(format!("−{removed}")),
            )
    }
}

fn render_pill(palette: &Palette) -> gpui::Div {
    div()
        .flex_none()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(rgb(palette.surface))
        .border_1()
        .border_color(rgb(palette.border))
        .text_color(rgb(palette.text))
        .text_size(px(11.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::parse_diff;

    fn format_file_diff(path: &str, added: &str) -> String {
        format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+{added}\n"
        )
    }

    #[test]
    fn drops_viewed_marks_of_changed_files_only() {
        let old_files = parse_diff(
            &[
                format_file_diff("a.rs", "new"),
                format_file_diff("b.rs", "new"),
            ]
            .concat(),
        );
        let new_files = parse_diff(
            &[
                format_file_diff("0.rs", "new"),
                format_file_diff("a.rs", "new"),
                format_file_diff("b.rs", "newer"),
            ]
            .concat(),
        );
        let mut viewed = HashSet::from([SharedString::from("a.rs"), SharedString::from("b.rs")]);
        let mut collapsed = HashSet::from([
            SharedString::from("0.rs"),
            SharedString::from("a.rs"),
            SharedString::from("b.rs"),
        ]);
        drop_changed_viewed(&mut viewed, &mut collapsed, &old_files, &new_files);
        assert_eq!(viewed, HashSet::from([SharedString::from("a.rs")]));
        assert_eq!(
            collapsed,
            HashSet::from([SharedString::from("0.rs"), SharedString::from("a.rs")])
        );
    }
}
