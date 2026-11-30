use crate::{Result, git, notion};
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Paragraph, Wrap};
use std::fmt::Display;
use std::iter;
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(5);

fn error(error: impl Display) -> Line<'static> {
    Line::from(error.to_string()).red()
}

fn notion_lines(notion: &Result<notion::Notion>) -> Vec<Line<'static>> {
    notion.as_ref().map_or_else(
        |failure| vec![error(failure)],
        |notion| {
            notion
                .tickets()
                .into_iter()
                .flat_map(|(title, tickets)| {
                    iter::once(Line::from(title.to_owned()).bold().light_yellow()).chain(
                        tickets.map_or_else(
                            |failure| vec![error(failure)],
                            |tickets| tickets.into_iter().map(Line::from).collect(),
                        ),
                    )
                })
                .collect()
        },
    )
}

fn worktree_lines() -> Vec<Line<'static>> {
    git::worktrees().map_or_else(
        |failure| vec![error(failure)],
        |worktrees| {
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
        },
    )
}

fn section<'a>(title: &'a str, lines: &[Line<'a>]) -> Paragraph<'a> {
    Paragraph::new(lines.to_vec())
        .wrap(Wrap { trim: true })
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Color::Cyan)
                .title(Line::from(format!(" {title} ")).bold().light_magenta()),
        )
}

fn draw(frame: &mut Frame, [notion, worktrees]: &[Vec<Line<'static>>; 2]) {
    let [top, bottom] = Layout::vertical([Constraint::Fill(1); 2]).areas(frame.area());
    frame.render_widget(section("Notion", notion), top);
    frame.render_widget(section("Worktrees", worktrees), bottom);
}

pub fn run() -> Result<()> {
    let notion = notion::load();
    ratatui::run(|terminal| {
        loop {
            let lines = [notion_lines(&notion), worktree_lines()];
            let deadline = Instant::now() + REFRESH;
            while let Some(timeout) = deadline.checked_duration_since(Instant::now()) {
                terminal.draw(|frame| draw(frame, &lines))?;
                if event::poll(timeout)?
                    && let Event::Key(key) = event::read()?
                    && key.is_press()
                    && key.code == KeyCode::Char('q')
                {
                    return Ok(());
                }
            }
        }
    })
}
