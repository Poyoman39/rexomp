use crate::Result;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::{ListState, Paragraph, Wrap};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

pub fn spinner() -> char {
    let tenths = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() / 100);
    FRAMES[usize::try_from(tenths % 10).unwrap_or(0)]
}

pub fn status(frame: &mut Frame, area: Rect, status: Option<&(String, bool)>) {
    if let Some((message, error)) = status {
        frame.render_widget(
            Paragraph::new(message.clone())
                .wrap(Wrap { trim: true })
                .style(if *error { Color::Red } else { Color::Green }),
            area,
        );
    }
}

pub fn step(state: &mut ListState, items: &[usize], delta: isize) {
    let current = state
        .selected()
        .and_then(|selected| items.iter().position(|&item| item == selected))
        .unwrap_or(0);
    let next = current
        .saturating_add_signed(delta)
        .min(items.len().saturating_sub(1));
    state.select(items.get(next).copied());
}

pub fn nearest(items: &[usize], previous: Option<usize>) -> Option<usize> {
    items
        .iter()
        .rev()
        .find(|&&item| previous.is_some_and(|previous| item <= previous))
        .or(items.first())
        .copied()
}

pub fn clicked_row(state: &ListState, area: Rect, y: u16) -> Option<usize> {
    (y >= area.y && y < area.bottom()).then(|| state.offset() + usize::from(y - area.y))
}

fn detach(command: &mut Command) -> Result<()> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    thread::spawn(move || child.wait());
    Ok(())
}

pub fn editor_label(editor: &str) -> &'static str {
    if editor == "zed" || editor.starts_with("zed ") {
        "Open in Zed"
    } else {
        "Open in editor"
    }
}

pub fn open(target: &str) -> Result<()> {
    detach(Command::new("open").arg(target))
}

pub fn edit(editor: &str, path: &str) -> Result<()> {
    detach(
        Command::new("sh")
            .arg("-c")
            .arg(format!("{editor} \"$1\""))
            .arg("sh")
            .arg(path),
    )
}
