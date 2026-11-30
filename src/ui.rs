use crate::Result;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Stylize};
use ratatui::text::Span;
use ratatui::widgets::{ListState, Paragraph, Wrap};
use std::process::{Command, Stdio};
use std::thread;

pub struct Button {
    pub key: KeyCode,
    pub label: String,
    pub danger: bool,
}

impl Button {
    pub fn new(key: KeyCode, label: &str) -> Button {
        Button {
            key,
            label: label.to_owned(),
            danger: false,
        }
    }

    pub fn danger(self) -> Button {
        Button {
            danger: true,
            ..self
        }
    }

    fn text(&self) -> String {
        let key = match self.key {
            KeyCode::Enter => "⏎".to_owned(),
            KeyCode::Char(character) => character.to_string(),
            _ => String::new(),
        };
        format!("[{key} {}]", self.label)
    }
}

pub fn buttons(frame: &mut Frame, area: Rect, buttons: &[Button]) -> Vec<(Rect, KeyCode)> {
    buttons
        .iter()
        .scan(area.x, |x, button| {
            let text = button.text();
            let width = u16::try_from(text.chars().count()).unwrap_or(u16::MAX);
            let rect = Rect::new(*x, area.y, width, 1).intersection(area);
            *x = x.saturating_add(width + 1);
            Some((rect, text, button))
        })
        .filter(|(rect, _, _)| !rect.is_empty())
        .map(|(rect, text, button)| {
            let span = Span::from(text).bold();
            frame.render_widget(
                if button.danger {
                    span.red()
                } else {
                    span.cyan()
                },
                rect,
            );
            (rect, button.key)
        })
        .collect()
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
