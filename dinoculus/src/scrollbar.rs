use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, IntoElement, ListState, MouseButton, Pixels, RenderOnce,
    ScrollHandle, Styled, Task, Window, div, point, prelude::*, px, rgba,
};

const INSET: f32 = 4.;
const SCROLLBAR_GAP: f32 = 3.;
const WIDTH: f32 = 6.;
const MIN_THUMB: f32 = 24.;
const FADE_DELAY: Duration = Duration::from_millis(1000);
pub const SCROLLBAR_GUTTER: f32 = SCROLLBAR_GAP + WIDTH + SCROLLBAR_GAP;

#[derive(Clone)]
pub enum ScrollSource {
    List(ListState),
    Element(ScrollHandle),
}

pub struct ScrollDrag {
    source: ScrollSource,
    dragging: Rc<Cell<bool>>,
    grab_y: Pixels,
    grab_offset: Pixels,
    max: Pixels,
    content_per_thumb: f32,
}

struct ScrollMetrics {
    offset: Pixels,
    max: Pixels,
    viewport: Pixels,
}

struct Thumb {
    top: Pixels,
    height: Pixels,
    travel: Pixels,
}

struct ScrollFade {
    offset: Pixels,
    shown_at: Option<Instant>,
    dragging: Rc<Cell<bool>>,
    was_dragging: bool,
    hide_task: Option<Task<()>>,
}

#[derive(IntoElement)]
struct ScrollThumb<F: Fn(ScrollDrag, &mut Window, &mut App) + 'static> {
    source: ScrollSource,
    id: &'static str,
    thumb_color: u32,
    metrics: ScrollMetrics,
    thumb: Thumb,
    on_grab: F,
}

impl ScrollSource {
    fn measure(&self) -> ScrollMetrics {
        match self {
            Self::List(state) => ScrollMetrics {
                offset: -state.scroll_px_offset_for_scrollbar().y,
                max: state.max_offset_for_scrollbar().height,
                viewport: state.viewport_bounds().size.height,
            },
            Self::Element(handle) => ScrollMetrics {
                offset: -handle.offset().y,
                max: handle.max_offset().height,
                viewport: handle.bounds().size.height,
            },
        }
    }

    fn set_offset(&self, offset: Pixels) {
        match self {
            Self::List(state) => state.set_offset_from_scrollbar(point(px(0.), offset)),
            Self::Element(handle) => handle.set_offset(point(px(0.), -offset)),
        }
    }
}

impl ScrollDrag {
    pub fn drag_to(&self, mouse_y: Pixels) {
        let offset = self.grab_offset + (mouse_y - self.grab_y) * self.content_per_thumb;
        self.source.set_offset(offset.clamp(px(0.), self.max));
    }

    pub fn release(self) {
        self.dragging.set(false);
        if let ScrollSource::List(state) = self.source {
            state.scrollbar_drag_ended();
        }
    }
}

impl ScrollFade {
    fn new(offset: Pixels) -> Self {
        Self {
            offset,
            shown_at: None,
            dragging: Rc::default(),
            was_dragging: false,
            hide_task: None,
        }
    }

    fn track_offset(&mut self, offset: Pixels, cx: &mut Context<Self>) -> bool {
        let dragging = self.dragging.get();
        if offset != self.offset || dragging || self.was_dragging {
            self.shown_at = Some(Instant::now());
            if self.hide_task.is_none() {
                self.schedule_hide(FADE_DELAY, cx);
            }
        }
        self.offset = offset;
        self.was_dragging = dragging;
        self.shown_at.is_some()
    }

    fn schedule_hide(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.hide_task = Some(cx.spawn(async move |fade, cx| {
            cx.background_executor().timer(delay).await;
            fade.update(cx, |fade, cx| fade.settle(cx)).ok();
        }));
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        let wait = if self.dragging.get() {
            FADE_DELAY
        } else {
            self.shown_at
                .map_or(Duration::ZERO, |at| FADE_DELAY.saturating_sub(at.elapsed()))
        };
        if wait.is_zero() {
            self.shown_at = None;
            self.hide_task = None;
            cx.notify();
        } else {
            self.schedule_hide(wait, cx);
        }
    }
}

impl<F: Fn(ScrollDrag, &mut Window, &mut App) + 'static> RenderOnce for ScrollThumb<F> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            source,
            id,
            thumb_color,
            metrics,
            thumb,
            on_grab,
        } = self;
        let offset = metrics.offset;
        let fade = window.use_keyed_state(id, cx, |_, _| ScrollFade::new(offset));
        let visible = fade.update(cx, |fade, cx| fade.track_offset(offset, cx));
        let dragging = fade.read(cx).dragging.clone();
        let content_per_thumb = metrics.max / thumb.travel.max(px(1.));
        div()
            .id(id)
            .absolute()
            .top(px(INSET) + thumb.top)
            .right(px(SCROLLBAR_GAP))
            .w(px(WIDTH))
            .h(thumb.height)
            .rounded_full()
            .when(visible, |bar| {
                bar.bg(rgba(thumb_color)).occlude().on_mouse_down(
                    MouseButton::Left,
                    move |event, window, cx| {
                        cx.stop_propagation();
                        dragging.set(true);
                        if let ScrollSource::List(state) = &source {
                            state.scrollbar_drag_started();
                        }
                        on_grab(
                            ScrollDrag {
                                source: source.clone(),
                                dragging: dragging.clone(),
                                grab_y: event.position.y,
                                grab_offset: metrics.offset,
                                max: metrics.max,
                                content_per_thumb,
                            },
                            window,
                            cx,
                        );
                    },
                )
            })
    }
}

pub fn render_scrollbar(
    source: &ScrollSource,
    id: &'static str,
    thumb_color: u32,
    on_grab: impl Fn(ScrollDrag, &mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    let metrics = source.measure();
    let thumb = measure_thumb(&metrics)?;
    Some(
        ScrollThumb {
            source: source.clone(),
            id,
            thumb_color,
            metrics,
            thumb,
            on_grab,
        }
        .into_any_element(),
    )
}

fn measure_thumb(metrics: &ScrollMetrics) -> Option<Thumb> {
    let track = metrics.viewport - px(2. * INSET);
    (metrics.max > px(0.) && track > px(MIN_THUMB)).then(|| {
        let height = (track * (metrics.viewport / (metrics.viewport + metrics.max)))
            .max(px(MIN_THUMB))
            .min(track);
        let travel = track - height;
        Thumb {
            top: travel * (metrics.offset / metrics.max).clamp(0., 1.),
            height,
            travel,
        }
    })
}
