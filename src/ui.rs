use crate::Result;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use ratatui::widgets::{ListState, Paragraph, Wrap};
use std::iter;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn clip_end(line: &Line<'static>, width: usize) -> Line<'static> {
    if line.width() <= width {
        return line.clone();
    }
    let room = width.saturating_sub(1);
    let spans: Vec<Span<'static>> = line
        .spans
        .iter()
        .scan(0, |used: &mut usize, span| {
            let kept: String = span.content.chars().take(room - *used).collect();
            *used += kept.chars().count();
            Some(Span::styled(kept, span.style))
        })
        .filter(|span| !span.content.is_empty())
        .chain(iter::once(Span::raw("…")))
        .collect();
    Line::from(spans).style(line.style)
}

pub fn clip_path(line: &Line<'static>, path: &str, width: usize) -> Line<'static> {
    let text = line.to_string();
    let Some(prefix) = text.strip_suffix(path).filter(|_| line.width() > width) else {
        return clip_end(line, width);
    };
    let room = width.saturating_sub(prefix.chars().count() + 1);
    let tail: String = path
        .chars()
        .skip(path.chars().count().saturating_sub(room))
        .collect();
    let tail = tail.find('/').map_or(tail.as_str(), |slash| &tail[slash..]);
    Line::from(format!("{prefix}…{tail}")).style(line.style)
}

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
