mod badge;
mod button;
mod command;
mod diff;
mod highlight;
mod input;
mod load;
mod mode;
mod panel;
mod review;
mod rows;
mod scrollbar;
mod sidebar;
mod submit;
mod theme;
mod trace;
mod tree;

use std::env;
use std::process::ExitCode;

use gpui::{
    App, AppContext, Application, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions,
    actions, point, px, size,
};

use crate::input::bind_input_keys;
use crate::load::{Loaded, load_review};
use crate::review::{Commands, ReviewView};

actions!(dinoculus, [Quit]);

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let Some(commands) = parse_commands(&arguments) else {
        eprintln!("usage: dinoculus --load '<shell command>' --submit '<shell command>'");
        return ExitCode::from(2);
    };
    match load_review(&commands.load) {
        Ok(loaded) => {
            Application::new().run(move |cx| open_review_window(commands, loaded, cx));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("dinoculus: {error}");
            ExitCode::FAILURE
        }
    }
}

fn parse_commands(arguments: &[String]) -> Option<Commands> {
    let value_of = |flag: &str| {
        arguments
            .as_chunks::<2>()
            .0
            .iter()
            .find(|[name, _]| name == flag)
            .map(|[_, value]| value.clone())
    };
    (arguments.len() == 4).then_some(())?;
    Some(Commands {
        load: value_of("--load")?,
        submit: value_of("--submit")?,
    })
}

fn open_review_window(commands: Commands, loaded: Loaded, cx: &mut App) {
    bind_input_keys(cx);
    cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_window_closed(|cx| cx.quit()).detach();
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(format!("dinoculus — {}", loaded.review.title).into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(12.))),
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1440.), px(920.)),
            cx,
        ))),
        ..WindowOptions::default()
    };
    match cx.open_window(options, |window, cx| {
        theme::apply_appearance(window.appearance(), cx);
        cx.new(|cx| ReviewView::new(commands, loaded, window, cx))
    }) {
        Ok(_) => cx.activate(true),
        Err(error) => {
            eprintln!("dinoculus: cannot open window: {error}");
            cx.quit();
        }
    }
}
