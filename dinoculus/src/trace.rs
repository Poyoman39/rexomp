use std::cell::Cell;
use std::env;
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, Global, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Styled, Window, canvas,
};

#[derive(Clone, Copy)]
pub enum Section {
    Strip,
    Tree,
    Diff,
    Panel,
}

const SECTION_NAMES: [&str; 4] = ["strip", "tree", "diff", "panel"];

#[derive(Clone, Copy)]
enum Phase {
    Layout,
    Prepaint,
    Paint,
}

#[derive(Clone, Copy, Default)]
struct ProcessSample {
    main_cpu: Duration,
    major_faults: i64,
    minor_faults: i64,
    preempted: i64,
}

pub struct FrameTrace {
    started: Cell<Instant>,
    rows: Cell<usize>,
    prepainted: Cell<Duration>,
    key: Cell<Option<Instant>>,
    keys: Cell<usize>,
    key_to_input: Cell<Option<Duration>>,
    key_to_render: Cell<Option<Duration>>,
    input_shape: Cell<Duration>,
    input_paint: Cell<Duration>,
    file: Option<File>,
    sections: [[Cell<Duration>; 3]; 4],
    row_mark: Cell<Option<(Instant, &'static str)>>,
    slowest_row: Cell<Option<(Duration, &'static str)>>,
    frame_start_sample: Cell<ProcessSample>,
}

struct ActiveTrace(Rc<FrameTrace>);

impl Global for ActiveTrace {}

impl FrameTrace {
    pub fn from_env() -> Option<Rc<Self>> {
        let value = env::var_os("DINOCULUS_TRACE").filter(|value| !value.is_empty())?;
        Some(Rc::new(Self {
            started: Cell::new(Instant::now()),
            rows: Cell::new(0),
            prepainted: Cell::new(Duration::ZERO),
            key: Cell::new(None),
            keys: Cell::new(0),
            key_to_input: Cell::new(None),
            key_to_render: Cell::new(None),
            input_shape: Cell::new(Duration::ZERO),
            input_paint: Cell::new(Duration::ZERO),
            file: (value != "1").then(|| open_trace_file(&value)).flatten(),
            sections: Default::default(),
            row_mark: Cell::new(None),
            slowest_row: Cell::new(None),
            frame_start_sample: Cell::new(ProcessSample::default()),
        }))
    }

    pub fn start_frame(&self) {
        self.started.set(Instant::now());
        self.frame_start_sample.set(sample_process());
        self.rows.set(0);
        self.input_shape.set(Duration::ZERO);
        self.input_paint.set(Duration::ZERO);
        self.sections
            .iter()
            .flatten()
            .for_each(|spent| spent.set(Duration::ZERO));
        self.row_mark.set(None);
        self.slowest_row.set(None);
        if self.key_to_render.get().is_none() {
            self.key_to_render
                .set(self.key.get().map(|key| key.elapsed()));
        }
    }

    pub fn count_row(&self, kind: &'static str) {
        self.rows.set(self.rows.get() + 1);
        self.close_row();
        self.row_mark.set(Some((Instant::now(), kind)));
    }

    fn close_row(&self) {
        if let Some((marked, kind)) = self.row_mark.take() {
            let spent = marked.elapsed();
            if self
                .slowest_row
                .get()
                .is_none_or(|(slowest, _)| spent > slowest)
            {
                self.slowest_row.set(Some((spent, kind)));
            }
        }
    }

    fn add_section(&self, section: Section, phase: Phase, spent: Duration) {
        let cell = &self.sections[section as usize][phase as usize];
        cell.set(cell.get() + spent);
    }

    fn mark_key(&self) {
        if self.key.get().is_none() {
            self.key.set(Some(Instant::now()));
        }
        self.keys.set(self.keys.get() + 1);
    }

    pub fn mark_input(&self) {
        if self.key_to_input.get().is_none() {
            self.key_to_input
                .set(self.key.get().map(|key| key.elapsed()));
        }
    }

    pub fn add_input_shape(&self, spent: Duration) {
        self.input_shape.set(self.input_shape.get() + spent);
    }

    pub fn add_input_paint(&self, spent: Duration) {
        self.input_paint.set(self.input_paint.get() + spent);
    }

    fn report(&self, built: Duration) {
        let total = self.started.get().elapsed();
        let prepainted = self.prepainted.get();
        let key = self.key.take().map(|key| {
            format!(
                ", keys {}, key to input {}, key to render {}, key to paint {:.2} ms, input shape {:.2} ms, input paint {:.2} ms",
                self.keys.replace(0),
                format_optional_ms(self.key_to_input.take()),
                format_optional_ms(self.key_to_render.take()),
                to_ms(key.elapsed()),
                to_ms(self.input_shape.get()),
                to_ms(self.input_paint.get()),
            )
        });
        let sections = SECTION_NAMES
            .iter()
            .zip(&self.sections)
            .map(|(name, [layout, prepaint, paint])| {
                format!(
                    "{name} {:.2}/{:.2}/{:.2}",
                    to_ms(layout.get()),
                    to_ms(prepaint.get()),
                    to_ms(paint.get()),
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let attributed: Duration = self
            .sections
            .iter()
            .flat_map(|[layout, prepaint, _]| [layout.get(), prepaint.get()])
            .sum();
        let slowest_row = self.slowest_row.get().map_or_else(
            || "-".to_string(),
            |(spent, kind)| format!("{kind} {:.2} ms", to_ms(spent)),
        );
        let start = self.frame_start_sample.get();
        let end = sample_process();
        let line = format!(
            "dinoculus trace: build {:.2} ms, layout+prepaint {:.2} ms, paint {:.2} ms, rows {}, render to paint {:.2} ms, main thread cpu {:.2} ms, major faults {}, minor faults {}, preempted {}, sections layout/prepaint/paint ms: {sections}, root layout {:.2} ms, slowest row {slowest_row}{}\n",
            to_ms(built),
            to_ms(prepainted.saturating_sub(built)),
            to_ms(total.saturating_sub(prepainted)),
            self.rows.get(),
            to_ms(total),
            to_ms(end.main_cpu.saturating_sub(start.main_cpu)),
            end.major_faults - start.major_faults,
            end.minor_faults - start.minor_faults,
            end.preempted - start.preempted,
            to_ms(prepainted.saturating_sub(built).saturating_sub(attributed)),
            key.unwrap_or_default(),
        );
        match self.file.as_ref() {
            Some(mut file) => drop(file.write_all(line.as_bytes())),
            None => eprint!("{line}"),
        }
    }
}

fn sample_process() -> ProcessSample {
    let mut cpu = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut usage = unsafe { std::mem::zeroed::<libc::rusage>() };
    unsafe {
        libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut cpu);
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
    }
    ProcessSample {
        main_cpu: Duration::new(
            cpu.tv_sec.unsigned_abs(),
            u32::try_from(cpu.tv_nsec).unwrap_or_default(),
        ),
        major_faults: usage.ru_majflt,
        minor_faults: usage.ru_minflt,
        preempted: usage.ru_nivcsw,
    }
}

fn open_trace_file(path: &OsStr) -> Option<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .inspect_err(|error| eprintln!("dinoculus trace: cannot open {path:?}: {error}"))
        .ok()
}

struct TimedSection {
    trace: Rc<FrameTrace>,
    section: Section,
    child: AnyElement,
}

impl IntoElement for TimedSection {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TimedSection {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let started = Instant::now();
        let layout_id = self.child.request_layout(window, cx);
        self.trace
            .add_section(self.section, Phase::Layout, started.elapsed());
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let started = Instant::now();
        self.child.prepaint(window, cx);
        self.trace.close_row();
        self.trace
            .add_section(self.section, Phase::Prepaint, started.elapsed());
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let started = Instant::now();
        self.child.paint(window, cx);
        self.trace
            .add_section(self.section, Phase::Paint, started.elapsed());
    }
}

pub fn time_section(
    trace: Option<&Rc<FrameTrace>>,
    section: Section,
    element: impl IntoElement,
) -> AnyElement {
    match trace {
        Some(trace) => TimedSection {
            trace: trace.clone(),
            section,
            child: element.into_any_element(),
        }
        .into_any_element(),
        None => element.into_any_element(),
    }
}

pub fn install_trace(trace: Rc<FrameTrace>, cx: &mut App) {
    let keys = trace.clone();
    cx.intercept_keystrokes(move |_, _, _| keys.mark_key())
        .detach();
    cx.set_global(ActiveTrace(trace));
}

pub fn find_trace(cx: &App) -> Option<Rc<FrameTrace>> {
    cx.try_global::<ActiveTrace>()
        .map(|active| active.0.clone())
}

pub fn time_phase<T>(
    trace: Option<&FrameTrace>,
    record: fn(&FrameTrace, Duration),
    work: impl FnOnce() -> T,
) -> T {
    match trace {
        Some(trace) => {
            let started = Instant::now();
            let result = work();
            record(trace, started.elapsed());
            result
        }
        None => work(),
    }
}

fn to_ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}

fn format_optional_ms(duration: Option<Duration>) -> String {
    duration.map_or_else(
        || "-".to_string(),
        |duration| format!("{:.2} ms", to_ms(duration)),
    )
}

pub fn render_trace_probe(trace: Rc<FrameTrace>) -> impl IntoElement {
    let built = trace.started.get().elapsed();
    canvas(
        {
            let trace = trace.clone();
            move |_, _, _| trace.prepainted.set(trace.started.get().elapsed())
        },
        move |_, (), _, _| trace.report(built),
    )
    .absolute()
}
