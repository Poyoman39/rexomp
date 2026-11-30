use super::app::{App, Modal, Panel, Row};
use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Clear, List, ListItem, Paragraph, Wrap};

fn panel<'a>(title: &'a str, items: Vec<ListItem<'a>>, active: bool) -> List<'a> {
    List::new(items)
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(if active {
                    Color::LightMagenta
                } else {
                    Color::Cyan
                })
                .title(Line::from(format!(" {title} ")).bold().light_magenta()),
        )
        .highlight_style(if active {
            Style::new().reversed()
        } else {
            Style::new().bold()
        })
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
    let area = centered(frame.area(), 6);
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
    }
}

fn footer(app: &App) -> String {
    match app.panel {
        Panel::Notion => {
            "Tab panel · ↑↓ move · Enter open in browser · w start work · q quit".to_owned()
        }
        Panel::Worktrees if app.main_selected() => {
            "Tab panel · ↑↓ move · Enter open · n new · main worktree can't be removed · q quit"
                .to_owned()
        }
        Panel::Worktrees => {
            "Tab panel · ↑↓ move · Enter open · n new · d remove · q quit".to_owned()
        }
    }
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let [notion, worktrees, status, keys] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Fill(1),
        Constraint::Length(2),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    app.areas.panels = [notion, worktrees];
    let notion_items = app
        .rows
        .iter()
        .map(|row| match row {
            Row::Heading(title) => ListItem::new(Line::from(title.clone()).bold().light_yellow()),
            Row::Error(error) => ListItem::new(Line::from(error.clone()).red()),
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
    let active = app.panel;
    frame.render_stateful_widget(
        panel("Notion", notion_items, active == Panel::Notion),
        notion,
        &mut app.states[0],
    );
    frame.render_stateful_widget(
        panel("Worktrees", worktree_items, active == Panel::Worktrees),
        worktrees,
        &mut app.states[1],
    );
    if let Some((message, error)) = &app.status {
        frame.render_widget(
            Paragraph::new(message.clone())
                .wrap(Wrap { trim: true })
                .style(if *error { Color::Red } else { Color::Green }),
            status,
        );
    }
    frame.render_widget(Line::from(footer(app)).dark_gray(), keys);
    modal(frame, app);
}
