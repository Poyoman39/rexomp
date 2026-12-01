use super::actions;
use super::{App, Modal, Panel};
use crate::ui;
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;
use std::time::{Duration, Instant};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);

impl App {
    pub fn key(&mut self, key: KeyEvent) {
        if !key.is_press() {
            return;
        }
        match self.modal.take() {
            Some(modal) => self.modal_key(modal, key.code),
            None => self.navigate(key.code),
        }
    }

    fn modal_key(&mut self, modal: Modal, code: KeyCode) {
        match modal {
            Modal::Notice { text, scroll } => match code {
                KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q') => self.dismiss_notice(),
                KeyCode::Up | KeyCode::Char('k') => {
                    self.modal = Some(Modal::Notice {
                        text,
                        scroll: scroll.saturating_sub(1),
                    })
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.modal = Some(Modal::Notice {
                        text,
                        scroll: scroll.saturating_add(1),
                    })
                }
                _ => self.modal = Some(Modal::Notice { text, scroll }),
            },
            Modal::Confirm { question, action } => match code {
                KeyCode::Char('y' | 'Y') => self.confirmed(action),
                KeyCode::Char('n' | 'N') | KeyCode::Esc | KeyCode::Enter => {}
                _ => self.modal = Some(Modal::Confirm { question, action }),
            },
            Modal::Input {
                title,
                mut text,
                ticket,
            } => match code {
                KeyCode::Enter => self.create(&text, ticket),
                KeyCode::Esc => {}
                _ => {
                    match code {
                        KeyCode::Backspace => {
                            text.pop();
                        }
                        KeyCode::Char(character) => text.push(character),
                        _ => {}
                    }
                    self.modal = Some(Modal::Input {
                        title,
                        text,
                        ticket,
                    });
                }
            },
        }
    }

    pub(super) fn panel_key(&mut self, code: KeyCode) {
        match (code, self.panel) {
            (KeyCode::Char('q'), _) => self.quit = true,
            (KeyCode::Up | KeyCode::Char('k'), _) => self.step(-1),
            (KeyCode::Down | KeyCode::Char('j'), _) => self.step(1),
            (KeyCode::Enter, _) => self.activate(),
            (KeyCode::Char('n'), Panel::Worktrees) => {
                self.modal = Some(Modal::Input {
                    title: "New worktree branch".to_owned(),
                    text: String::new(),
                    ticket: None,
                })
            }
            (KeyCode::Char('d'), Panel::Worktrees) => self.ask_remove(),
            (KeyCode::Char('c'), Panel::Worktrees) => self.close_tab(),
            (KeyCode::Char('e' | 't' | 'p'), Panel::Worktrees) => self.open_extra(code),
            (KeyCode::Char(digit @ '1'..='9'), Panel::Worktrees) => self.start_template(digit),
            (KeyCode::Char('r'), Panel::Worktrees) => self.address_review(),
            (KeyCode::Char('b'), Panel::Worktrees) => self.rebase(),
            (KeyCode::Char('w'), Panel::Issues) => {
                if let Some(request) = self.get_review_request().cloned() {
                    self.start_review(request);
                } else {
                    self.modal = self.ticket().cloned().map(|ticket| Modal::Input {
                        title: "Branch for this ticket".to_owned(),
                        text: actions::slug(&ticket.title),
                        ticket: Some(ticket),
                    });
                }
            }
            _ => {}
        }
    }

    pub fn pointer(&mut self) {
        let over = self.hover.is_some_and(|at| match self.modal {
            None => self.areas.buttons.iter().any(|(area, _)| area.contains(at)),
            Some(Modal::Confirm { .. }) => {
                self.areas.yes.contains(at) || self.areas.no.contains(at)
            }
            Some(_) => false,
        });
        if over != self.pointer {
            self.pointer = over;
            crate::button::pointer(over);
        }
    }

    pub fn mouse(&mut self, mouse: MouseEvent) {
        if mouse.kind == MouseEventKind::Moved {
            self.hover = self.focused.then(|| Position::new(mouse.column, mouse.row));
            return;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.click(Position::new(mouse.column, mouse.row))
            }
            MouseEventKind::ScrollUp if self.modal.is_none() => self.step(-1),
            MouseEventKind::ScrollDown if self.modal.is_none() => self.step(1),
            _ => {}
        }
    }

    fn click(&mut self, at: Position) {
        if let Some(modal) = self.modal.take() {
            match modal {
                Modal::Confirm { action, .. } if self.areas.yes.contains(at) => {
                    self.confirmed(action)
                }
                Modal::Confirm { .. } if self.areas.no.contains(at) => {}
                Modal::Notice { .. } => self.dismiss_notice(),
                modal => self.modal = Some(modal),
            }
            return;
        }
        if let Some(code) = self
            .areas
            .buttons
            .iter()
            .find(|(area, _)| area.contains(at))
            .map(|(_, code)| *code)
        {
            return self.panel_key(code);
        }
        let Some(panel) = [Panel::Issues, Panel::Worktrees]
            .into_iter()
            .find(|panel| self.areas.panels[panel.index()].contains(at))
        else {
            return;
        };
        self.panel = panel;
        self.focus.set(panel.index() * 2);
        let Some(row) = ui::clicked_row(
            &self.states[panel.index()],
            self.areas.lists[panel.index()],
            at.y,
        ) else {
            return;
        };
        if !self.selectable(panel).contains(&row) {
            return;
        }
        self.states[panel.index()].select(Some(row));
        let now = Instant::now();
        let double = self.last_click.is_some_and(|(time, clicked, index)| {
            clicked == panel && index == row && now.duration_since(time) < DOUBLE_CLICK
        });
        self.last_click = Some((now, panel, row));
        if double {
            self.activate();
        }
    }
}
