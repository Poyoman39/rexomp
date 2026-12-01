use crate::Result;
use crate::loading;
use crate::ui::{self, Screen};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType};
use std::time::Duration;

type Variant = (&'static str, fn(&mut Frame, Rect));

struct Demo {
    quit: bool,
}

impl Screen for Demo {
    fn is_quit(&self) -> bool {
        self.quit
    }

    fn start_refresh(&mut self) {}

    fn get_refresh_interval(&self) -> Duration {
        Duration::from_secs(3600)
    }

    fn receive_messages(&mut self) {}

    fn draw_frame(&mut self, frame: &mut Frame) {
        let variants: [Variant; 2] = [
            ("I Dream bubble", loading::draw_dream),
            ("J Wake and chomp", loading::draw_wake_and_chomp),
        ];
        Layout::horizontal([Constraint::Fill(1); 2])
            .split(frame.area())
            .iter()
            .zip(variants)
            .for_each(|(area, (title, draw))| {
                let block = Block::bordered()
                    .border_type(BorderType::Rounded)
                    .border_style(Color::Cyan)
                    .title(Line::from(format!(" {title} ")).bold().light_magenta());
                let inner = block.inner(*area);
                frame.render_widget(block, *area);
                draw(frame, inner);
            });
    }

    fn update_pointer(&mut self) {}

    fn is_pending(&self) -> bool {
        true
    }

    fn handle_key(&mut self, key: KeyEvent) {
        self.quit = matches!(key.code, KeyCode::Char('q') | KeyCode::Esc);
    }

    fn handle_mouse(&mut self, _mouse: MouseEvent) {}

    fn set_focused(&mut self, _focused: bool) {}
}

pub fn run() -> Result<()> {
    ui::run_screen(&mut Demo { quit: false }, 0)
}
