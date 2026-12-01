use super::app::{App, Entry, Modal, Panel, Row, WorktreeRow};
use crate::{button, loading, ui};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, List, ListItem, Paragraph, Wrap};
use std::collections::HashSet;
use std::iter;

const INDENT: &str = "  ";

fn build_entry_item(entry: &Entry, width: usize, removing: &HashSet<String>) -> ListItem<'static> {
    let is_removing = removing.contains(&entry.branch);
    let branch = if is_removing {
        entry.branch.clone().dark_gray()
    } else if entry.worktree.is_some() {
        entry.branch.clone().light_green().bold()
    } else {
        entry.branch.clone().dark_gray()
    };
    let removing_tag = is_removing
        .then(|| Span::raw(format!("  {} removing…", ui::spinner())).dim())
        .into_iter();
    let head = [Span::raw(INDENT), branch];
    let tail: Vec<Span<'static>> = entry
        .diffstat
        .iter()
        .flat_map(|diffstat| {
            iter::once(Span::from("  "))
                .chain(diffstat.split_inclusive(' ').map(|part| {
                    let text = part.to_owned();
                    if part.starts_with('+') {
                        text.green().dim()
                    } else if part.starts_with('-') {
                        text.red().dim()
                    } else {
                        text.dark_gray()
                    }
                }))
                .collect::<Vec<_>>()
        })
        .chain(
            entry
                .usage
                .clone()
                .into_iter()
                .flat_map(|usage| [Span::from("  "), usage.dark_gray()]),
        )
        .chain(
            (entry.behind > 0)
                .then(|| [Span::from("  "), format!("↓{}", entry.behind).yellow()])
                .into_iter()
                .flatten(),
        )
        .collect();
    let separator = " · ";
    let room = width.saturating_sub(
        head.iter().chain(&tail).map(Span::width).sum::<usize>() + Span::raw(separator).width(),
    );
    let task = entry
        .task
        .as_ref()
        .into_iter()
        .flat_map(|task| [separator.dark_gray(), to_fitted(task, room).light_yellow()]);
    ListItem::new(Line::from(
        head.into_iter()
            .chain(removing_tag)
            .chain(task)
            .chain(tail)
            .collect::<Vec<_>>(),
    ))
}

fn get_char_width(character: char) -> usize {
    Span::raw(&*character.encode_utf8(&mut [0; 4])).width()
}

fn to_fitted(text: &str, room: usize) -> String {
    if Span::raw(text).width() <= room {
        return text.to_owned();
    }
    text.chars()
        .scan(0, |used, character| {
            *used += get_char_width(character);
            Some((*used, character))
        })
        .take_while(|(used, _)| *used < room)
        .map(|(_, character)| character)
        .chain(iter::once('…'))
        .collect()
}

fn build_heading_item(title: &str, width: usize) -> ListItem<'static> {
    ListItem::new(Line::from(to_fitted(title, width)).bold().light_yellow())
}

fn build_row_item(title: &str, suffix: Option<Span<'static>>, width: usize) -> ListItem<'static> {
    let room =
        width.saturating_sub(Span::raw(INDENT).width() + suffix.as_ref().map_or(0, Span::width));
    ListItem::new(Line::from(
        [Span::raw(INDENT), Span::raw(to_fitted(title, room))]
            .into_iter()
            .chain(suffix)
            .collect::<Vec<_>>(),
    ))
}

fn panel(frame: &mut Frame, app: &mut App, panel: Panel, area: Rect, items: Vec<ListItem>) {
    let active = app.panel == panel;
    let title = match panel {
        Panel::Issues => " Issues ",
        Panel::Worktrees => " Worktrees ",
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(if active {
            Color::LightMagenta
        } else {
            Color::Cyan
        })
        .title(Line::from(title).bold().light_magenta());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let buttons = if active { app.buttons() } else { Vec::new() };
    let [list, bar] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(button::height(inner.width, &buttons)),
    ])
    .areas(inner);
    app.areas.lists[panel.index()] = list;
    if app.loaded {
        frame.render_stateful_widget(
            List::new(items).highlight_style(if active {
                Style::new().bg(Color::Rgb(40, 44, 56)).bold()
            } else {
                Style::new().bold()
            }),
            list,
            &mut app.states[panel.index()],
        );
    } else {
        loading::draw_dream(frame, list);
    }
    if active {
        let selected = app.focus.button(App::bar_zone(panel), buttons.len());
        app.areas.buttons = button::row(frame, bar, &buttons, app.theme, app.hover, selected);
        if app.extras_loading() {
            let (x, y) = app
                .areas
                .buttons
                .last()
                .map_or((bar.x, bar.y + 1), |(area, _)| {
                    (area.right() + 1, area.y + 1)
                });
            let spot = Rect::new(x, y, 1, 1).intersection(bar);
            frame.render_widget(Line::from(ui::spinner().to_string()).cyan(), spot);
        }
    }
}

fn modal(frame: &mut Frame, app: &mut App) {
    let Some(modal) = &app.modal else {
        return;
    };
    match modal {
        Modal::Confirm { question, .. } => {
            (app.areas.yes, app.areas.no) = ui::confirm(frame, question, app.hover);
        }
        Modal::Input { title, text, .. } => {
            let (area, block) = ui::modal(frame, ui::MODAL_HEIGHT);
            frame.render_widget(
                Paragraph::new(vec![
                    Line::from(format!("{text}█")),
                    Line::from("Enter to create, Esc to cancel").dark_gray(),
                ])
                .block(block.title(format!(" {title} "))),
                area,
            )
        }
        Modal::Notice { text, scroll } => {
            let (area, block) = ui::modal(frame, frame.area().height.saturating_sub(4));
            frame.render_widget(
                Paragraph::new(text.clone())
                    .wrap(Wrap { trim: false })
                    .scroll((*scroll, 0))
                    .block(block.title(" What's new ").title_bottom(
                        Line::from(" ↑↓ scroll · Enter or Esc to close ").dark_gray(),
                    )),
                area,
            )
        }
    }
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let assistant_height = app.assistant.as_ref().map_or(0, |events| {
        u16::try_from(events.len().max(1)).unwrap_or(5) + 2
    });
    let [issues, assistant, worktrees, status, keys] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(assistant_height),
        Constraint::Fill(1),
        Constraint::Length(2),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    if let Some(events) = &app.assistant {
        let lines: Vec<Line> = if events.is_empty() {
            vec![Line::from("Watching for new work…").dark_gray()]
        } else {
            events
                .iter()
                .map(|event| Line::from(event.trim_start_matches("[assistant] ").to_owned()))
                .collect()
        };
        frame.render_widget(
            Paragraph::new(lines).block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .border_style(Color::Cyan)
                    .title(Line::from(" Assistant ").bold().light_magenta()),
            ),
            assistant,
        );
    }
    app.areas.panels = [issues, worktrees];
    let width = usize::from(issues.width.saturating_sub(2));
    let issue_items = app
        .rows
        .iter()
        .map(|row| match row {
            Row::Heading(title) => build_heading_item(title, width),
            Row::Error(error) => ListItem::new(Line::from(to_fitted(error, width)).red()),
            Row::Empty(text) => ListItem::new(Line::from(format!("{INDENT}{text}")).dark_gray()),
            Row::Issue(issue, linked) => build_row_item(
                &issue.title,
                linked
                    .as_ref()
                    .map(|pr| format!("  {}", pr.to_compact()).dark_gray()),
                width,
            ),
            Row::Review(request) => build_row_item(
                &format!("#{} {}", request.number, request.title),
                Some(format!(" · @{}", request.author.login).dark_gray()),
                width,
            ),
        })
        .collect();
    let worktree_width = usize::from(worktrees.width.saturating_sub(2));
    let worktree_items = app.worktree_rows.as_ref().map_or_else(
        |error| vec![ListItem::new(Line::from(error.clone()).red())],
        |rows| {
            rows.iter()
                .map(|row| match row {
                    WorktreeRow::Heading(title) => build_heading_item(title, worktree_width),
                    WorktreeRow::Entry(entry) => {
                        build_entry_item(entry, worktree_width, &app.removing)
                    }
                })
                .collect()
        },
    );
    panel(frame, app, Panel::Issues, issues, issue_items);
    panel(frame, app, Panel::Worktrees, worktrees, worktree_items);
    match app.get_busy_label() {
        Some(label) => frame.render_widget(
            Line::from(format!("{} {label}…", ui::spinner())).cyan(),
            status,
        ),
        None => ui::status(frame, status, app.status.as_ref()),
    }
    frame.render_widget(
        Line::from(format!("{} · q quit", ui::zone_keys(app.zone()))).dark_gray(),
        keys,
    );
    modal(frame, app);
}
