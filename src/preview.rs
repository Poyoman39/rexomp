use crate::{Result, git, notion};
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Paragraph, Wrap};
use std::time::Duration;

const REFRESH: Duration = Duration::from_secs(5);

fn section<'a>(title: &'a str, lines: Result<Vec<Line<'a>>>) -> Paragraph<'a> {
    Paragraph::new(lines.unwrap_or_else(|error| vec![Line::from(error.to_string()).red()]))
        .wrap(Wrap { trim: true })
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Color::Cyan)
                .title(Line::from(format!(" {title} ")).bold().light_magenta()),
        )
}

fn draw(frame: &mut Frame) {
    let [top, bottom] = Layout::vertical([Constraint::Fill(1); 2]).areas(frame.area());
    frame.render_widget(
        section(
            "Notion",
            notion::tickets().map(|tickets| tickets.into_iter().map(Line::from).collect()),
        ),
        top,
    );
    frame.render_widget(
        section(
            "Worktrees",
            git::worktrees().map(|worktrees| {
                worktrees
                    .into_iter()
                    .map(|worktree| {
                        Line::from(vec![
                            worktree
                                .branch
                                .unwrap_or_else(|| "(detached)".to_owned())
                                .light_green()
                                .bold(),
                            "  ".into(),
                            worktree.path.dark_gray(),
                        ])
                    })
                    .collect()
            }),
        ),
        bottom,
    );
}

pub fn run() -> Result<()> {
    ratatui::run(|terminal| {
        loop {
            terminal.draw(draw)?;
            if event::poll(REFRESH)?
                && let Event::Key(key) = event::read()?
                && key.is_press()
                && key.code == KeyCode::Char('q')
            {
                return Ok(());
            }
        }
    })
}
