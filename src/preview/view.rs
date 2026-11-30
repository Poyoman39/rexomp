use super::app::{App, Modal, Panel, Row};
use crate::{button, ui};
use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Clear, List, ListItem, Paragraph, Wrap};

fn panel(frame: &mut Frame, app: &mut App, panel: Panel, area: Rect, items: Vec<ListItem>) {
    let active = app.panel == panel;
    let title = match panel {
        Panel::Notion => " Notion ",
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
        Constraint::Length(if buttons.is_empty() {
            0
        } else {
            button::HEIGHT
        }),
    ])
    .areas(inner);
    app.areas.lists[panel.index()] = list;
    frame.render_stateful_widget(
        List::new(items).highlight_style(if active {
            Style::new().reversed()
        } else {
            Style::new().bold()
        }),
        list,
        &mut app.states[panel.index()],
    );
    if active {
        let selected = app.focus.button(App::bar_zone(panel), buttons.len());
        app.areas.buttons = button::row(frame, bar, &buttons, app.theme, app.hover, selected);
        if app.extras_loading() {
            let x = app
                .areas
                .buttons
                .iter()
                .map(|(area, _)| area.right() + 1)
                .max()
                .unwrap_or(bar.x);
            let spot = Rect::new(x, bar.y + 1, 1, 1).intersection(bar);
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
            frame.render_widget(Line::from("[ Yes ]").green(), app.areas.yes);
            frame.render_widget(Line::from("[ No ]").red().bold(), app.areas.no);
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
    let [notion, assistant, worktrees, status, keys] = Layout::vertical([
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
    app.areas.panels = [notion, worktrees];
    let notion_items = app
        .rows
        .iter()
        .map(|row| match row {
            Row::Heading(title) => ListItem::new(Line::from(title.clone()).bold().light_yellow()),
            Row::Error(error) => ListItem::new(Line::from(error.clone()).red()),
            Row::Empty => ListItem::new(Line::from("  No open tickets").dark_gray()),
            Row::Ticket(ticket) => ListItem::new(format!("  {}", ticket.title)),
        })
        .collect();
    let worktree_items = app.worktrees.as_ref().map_or_else(
        |error| vec![ListItem::new(Line::from(error.clone()).red())],
        |worktrees| {
            worktrees
                .iter()
                .map(|worktree| {
                    ListItem::new(Line::from(vec![
                        worktree
                            .branch
                            .clone()
                            .unwrap_or_else(|| "(detached)".to_owned())
                            .light_green()
                            .bold(),
                        "  ".into(),
                        worktree.path.clone().dark_gray(),
                    ]))
                })
                .collect()
        },
    );
    panel(frame, app, Panel::Notion, notion, notion_items);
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
