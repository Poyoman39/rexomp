use super::app::{App, Entry, Modal, Panel, Row};
use crate::session::State;
use crate::{button, loading, ui};
use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, List, ListItem, Paragraph, Wrap};
use std::iter;

fn to_state_span(entry: &Entry) -> Option<Span<'static>> {
    match (&entry.worktree, &entry.tab, entry.state) {
        (None, _, _) => Some("worktree removed".dark_gray()),
        (Some(_), None, _) => Some("no tab".dark_gray()),
        (Some(_), Some(_), Some(State::Working)) => Some("working".light_yellow()),
        (Some(_), Some(_), Some(State::Waiting)) => Some("waiting".light_cyan()),
        (Some(_), Some(_), Some(State::Finished)) => Some("finished".light_green()),
        (Some(_), Some(_), None) => None,
    }
}

fn build_entry_item(entry: &Entry, width: usize) -> ListItem<'static> {
    let branch = if entry.worktree.is_some() {
        entry.branch.clone().light_green().bold()
    } else {
        entry.branch.clone().dark_gray()
    };
    let head: Vec<Span<'static>> = iter::once(branch)
        .chain(
            to_state_span(entry)
                .into_iter()
                .flat_map(|state| [Span::from("  "), state]),
        )
        .collect();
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
        head.into_iter().chain(task).chain(tail).collect::<Vec<_>>(),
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

fn build_row_item(title: &str, suffix: Option<Span<'static>>, width: usize) -> ListItem<'static> {
    let room = width.saturating_sub(2 + suffix.as_ref().map_or(0, Span::width));
    ListItem::new(Line::from(
        [Span::raw("  "), Span::raw(to_fitted(title, room))]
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
                Style::new().reversed()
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

fn centered(area: Rect, height: u16) -> Rect {
    let [row] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(area);
    let [column] = Layout::horizontal([Constraint::Percentage(80)])
        .flex(Flex::Center)
        .areas(row);
    column
}

fn modal(frame: &mut Frame, app: &mut App) {
    let Some(modal) = &app.modal else {
        return;
    };
    let height = match modal {
        Modal::Notice { .. } => frame.area().height.saturating_sub(4),
        _ => 6,
    };
    let area = centered(frame.area(), height);
    frame.render_widget(Clear, area);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Color::Yellow);
    let inner = block.inner(area);
    match modal {
        Modal::Confirm { question, .. } => {
            frame.render_widget(
                Paragraph::new(format!("{question} [y/N]"))
                    .wrap(Wrap { trim: true })
                    .block(block.title(" Confirm ")),
                area,
            );
            let y = inner.bottom().saturating_sub(1);
            app.areas.yes = Rect::new(inner.x, y, 7, 1);
            app.areas.no = Rect::new(inner.x + 10, y, 6, 1);
            let hovered = |area: Rect| app.hover.is_some_and(|at| area.contains(at));
            let yes = Line::from("[ Yes ]").green();
            let no = Line::from("[ No ]").red().bold();
            let yes = if hovered(app.areas.yes) {
                yes.reversed().bold()
            } else {
                yes
            };
            let no = if hovered(app.areas.no) {
                no.reversed()
            } else {
                no
            };
            frame.render_widget(yes, app.areas.yes);
            frame.render_widget(no, app.areas.no);
        }
        Modal::Input { title, text, .. } => frame.render_widget(
            Paragraph::new(vec![
                Line::from(format!("{text}█")),
                Line::from("Enter to create, Esc to cancel").dark_gray(),
            ])
            .block(block.title(format!(" {title} "))),
            area,
        ),
        Modal::Notice { text, scroll } => {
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
            Row::Heading(title) => {
                ListItem::new(Line::from(to_fitted(title, width)).bold().light_yellow())
            }
            Row::Error(error) => ListItem::new(Line::from(to_fitted(error, width)).red()),
            Row::Empty(text) => ListItem::new(Line::from(format!("  {text}")).dark_gray()),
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
    let worktree_items = app.entries.as_ref().map_or_else(
        |error| vec![ListItem::new(Line::from(error.clone()).red())],
        |entries| {
            entries
                .iter()
                .map(|entry| {
                    build_entry_item(entry, usize::from(worktrees.width.saturating_sub(2)))
                })
                .collect()
        },
    );
    panel(frame, app, Panel::Issues, issues, issue_items);
    panel(frame, app, Panel::Worktrees, worktrees, worktree_items);
    match &app.busy {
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
