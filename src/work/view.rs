use super::summary::Summary;
use super::{App, Row};
use crate::button::{self, Button, Kind};
use crate::git::Change;
use crate::zed::Task;
use crate::{config, ui};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, List, ListItem};
use std::iter;

const TASK: char = '\u{f0a38}';
const PROGRESS: char = '\u{f0756}';
const DONE: char = '\u{f0718}';
const CHANGES: char = '\u{f0cb6}';
const TASKS: char = '\u{f040d}';
const SCREENSHOTS: char = '\u{f0eb9}';

fn heading(title: String, icon: char, icons: bool) -> Row {
    let title = if icons {
        format!("{icon} {title}")
    } else {
        title
    };
    Row::Text(Line::from(title).bold().light_magenta())
}

fn text(line: Line<'static>) -> Row {
    Row::Text(line)
}

fn changes(title: &str, changes: &[Change], color: Color) -> Vec<Row> {
    if changes.is_empty() {
        return Vec::new();
    }
    iter::once(text(Line::from(format!(" {title}")).bold()))
        .chain(changes.iter().map(|change| {
            Row::File(
                Line::from(format!("   {} {}", change.code, change.path)).fg(color),
                change.path.clone(),
            )
        }))
        .collect()
}

fn summary_sections(summary: &Summary, icons: bool) -> Vec<Vec<Row>> {
    let task = iter::once(heading("Task".to_owned(), TASK, icons))
        .chain(iter::once(text(summary.task.as_ref().map_or_else(
            || Line::from(" No task recorded").dark_gray(),
            |task| Line::from(format!(" {task}")),
        ))))
        .chain(
            summary
                .ticket
                .iter()
                .map(|ticket| text(Line::from(format!(" {ticket}")).dark_gray())),
        );
    let progress_title = summary.usage.as_ref().map_or_else(
        || "Progress".to_owned(),
        |usage| format!("Progress · {usage}"),
    );
    let progress = iter::once(heading(progress_title, PROGRESS, icons)).chain(
        summary.todo.as_ref().map_or_else(
            || vec![text(Line::from(" No todo list yet").dark_gray())],
            |items| {
                items
                    .iter()
                    .map(|item| {
                        text(match item.status.as_str() {
                            "completed" => Line::from(format!(" ✔ {}", item.content)).green(),
                            "in_progress" => {
                                Line::from(format!(" ▶ {}", item.content)).yellow().bold()
                            }
                            "abandoned" => Line::from(format!(" ✗ {}", item.content)).dark_gray(),
                            _ => Line::from(format!(" ○ {}", item.content)),
                        })
                    })
                    .collect()
            },
        ),
    );
    let done = summary.commits.as_ref().map_or_else(
        |error| {
            vec![
                heading("Done".to_owned(), DONE, icons),
                text(Line::from(format!(" {error}")).red()),
            ]
        },
        |commits| {
            let title = if summary.stat.is_empty() {
                format!("Done · {} commits", commits.len())
            } else {
                format!("Done · {} commits · {}", commits.len(), summary.stat)
            };
            let shown = match config::tuning().work.max_commits {
                0 => commits.len(),
                max => max,
            };
            iter::once(heading(title, DONE, icons))
                .chain(
                    commits
                        .iter()
                        .take(shown)
                        .map(|commit| text(Line::from(format!(" {commit}")).dark_gray())),
                )
                .chain((commits.len() > shown).then(|| {
                    text(Line::from(format!(" … {} more", commits.len() - shown)).dark_gray())
                }))
                .collect()
        },
    );
    let status = &summary.status;
    let clean =
        status.staged.is_empty() && status.unstaged.is_empty() && status.untracked.is_empty();
    let untracked: Vec<Change> = status
        .untracked
        .iter()
        .map(|path| Change {
            code: '?',
            path: path.clone(),
        })
        .collect();
    let progress_rows = iter::once(heading("In progress".to_owned(), CHANGES, icons))
        .chain(clean.then(|| text(Line::from(" Working tree clean").dark_gray())))
        .chain(changes("Staged", &status.staged, Color::Green))
        .chain(changes("Not staged", &status.unstaged, Color::Yellow))
        .chain(changes("Untracked", &untracked, Color::DarkGray));
    let screenshots = summary
        .screenshots
        .first()
        .map(|_| heading("Screenshots".to_owned(), SCREENSHOTS, icons))
        .into_iter()
        .chain(summary.screenshots.iter().map(|path| {
            Row::Screenshot(
                Line::from(format!(
                    " ▸ {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )),
                path.clone(),
            )
        }));
    [
        task.collect(),
        progress.collect(),
        screenshots.collect(),
        done,
        progress_rows.collect(),
    ]
    .into_iter()
    .filter(|section: &Vec<Row>| !section.is_empty())
    .collect()
}

fn task_rows(tasks: &[Task], filter: &str, icons: bool) -> Vec<Row> {
    let matching: Vec<Row> = tasks
        .iter()
        .enumerate()
        .filter(|(_, task)| task.name().contains(filter))
        .map(|(index, task)| Row::Task(Line::from(format!(" ▸ {}", task.name())), index))
        .collect();
    let title = if filter.is_empty() {
        "Tasks".to_owned()
    } else {
        format!("Tasks · /{filter}")
    };
    let empty = if tasks.is_empty() {
        " No tasks: add [worktree.tasks] to the Rexomp config"
    } else {
        " No task matches"
    };
    iter::once(heading(title, TASKS, icons))
        .chain(
            matching
                .is_empty()
                .then(|| text(Line::from(empty).dark_gray())),
        )
        .chain(matching)
        .collect()
}

pub fn rows(
    summary: &Result<Summary, String>,
    tasks: &[Task],
    filter: &str,
    icons: bool,
) -> Vec<Row> {
    summary
        .as_ref()
        .map_or_else(
            |error| vec![vec![text(Line::from(error.clone()).red())]],
            |summary| summary_sections(summary, icons),
        )
        .into_iter()
        .chain(iter::once(task_rows(tasks, filter, icons)))
        .enumerate()
        .flat_map(|(index, section)| {
            (index > 0)
                .then(|| text(Line::default()))
                .into_iter()
                .chain(section)
        })
        .collect()
}

fn branch_line(app: &App) -> Line<'static> {
    let Ok(summary) = &app.summary else {
        return Line::from("");
    };
    let status = &summary.status;
    let upstream = status.upstream.as_ref().map_or_else(
        || " · no upstream".to_owned(),
        |upstream| format!(" → {upstream} ↑{} ↓{}", status.ahead, status.behind),
    );
    let pr = app
        .pr
        .as_ref()
        .map(|pr| format!(" · {}", pr.summary()))
        .unwrap_or_default();
    let behind = if summary.behind > 0 {
        format!(" · ↓{}", summary.behind)
    } else {
        String::new()
    };
    let prepared = if summary.prepared {
        " · Prepared — not committed"
    } else {
        ""
    };
    Line::from(vec![
        status.branch.clone().light_green().bold(),
        upstream.into(),
        behind.yellow().bold(),
        prepared.yellow().bold(),
        pr.cyan(),
    ])
}

pub fn buttons(app: &App) -> Vec<Button> {
    let (ticket, behind) = app.summary.as_ref().map_or((false, false), |summary| {
        (summary.ticket.is_some(), summary.behind > 0)
    });
    [
        Some(ui::editor_button(&app.editor)),
        ticket.then(|| Button::new(KeyCode::Char('t'), "Open ticket", Kind::Ticket)),
        app.pr.as_ref().map_or_else(
            || {
                app.pr_known
                    .then(|| Button::new(KeyCode::Char('p'), "Create PR", Kind::Pr))
            },
            |_| Some(Button::new(KeyCode::Char('p'), "Open PR", Kind::Pr)),
        ),
        behind.then(|| Button::new(KeyCode::Char('b'), "Rebase", Kind::Rebase)),
        Some(Button::new(KeyCode::Char('f'), "Finish", Kind::Finish)),
        Some(Button::new(KeyCode::Char('d'), "Delete", Kind::Remove)),
    ]
    .into_iter()
    .flatten()
    .chain(
        app.pinned
            .iter()
            .take(9)
            .zip('1'..='9')
            .filter(|(name, _)| app.tasks.iter().any(|task| task.name() == name.as_str()))
            .map(|(name, digit)| Button::new(KeyCode::Char(digit), name, Kind::Task)),
    )
    .collect()
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let row = buttons(app);
    let [branch, buttons_area, list, status, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(button::height(frame.area().width, &row)),
        Constraint::Fill(1),
        Constraint::Length(2),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    frame.render_widget(branch_line(app), branch);
    let selected = app.focus.button(0, row.len());
    app.buttons = button::row(frame, buttons_area, &row, app.theme, app.hover, selected);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Color::Cyan)
        .title(Line::from(" Work ").bold().light_magenta());
    app.list = block.inner(list);
    let width = usize::from(app.list.width);
    let items: Vec<ListItem> = app
        .rows
        .iter()
        .map(|row| {
            ListItem::new(match row {
                Row::File(line, path) => ui::clip_path(line, path, width),
                Row::Text(line) | Row::Task(line, _) | Row::Screenshot(line, _) => {
                    ui::clip_end(line, width)
                }
            })
        })
        .collect();
    frame.render_stateful_widget(
        List::new(items)
            .block(block)
            .highlight_style(Style::new().reversed()),
        list,
        &mut app.state,
    );
    match &app.busy {
        Some(label) => frame.render_widget(
            Line::from(format!("{} {label}…", ui::spinner())).cyan(),
            status,
        ),
        None => ui::status(frame, status, app.status.as_ref()),
    }
    let keys = if app.typing {
        "type to filter tasks · ⏎ keep · Esc clear".to_owned()
    } else {
        format!("{} · / filter tasks · q quit", ui::zone_keys(app.zone()))
    };
    frame.render_widget(Line::from(keys).dark_gray(), footer);
    if let Some(question) = &app.confirm {
        (app.yes, app.no) = ui::confirm(frame, question, app.hover);
    }
}
