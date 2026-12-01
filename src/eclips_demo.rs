use crate::Result;
use crate::screensaver::{Idle, Scene};
use crate::ui::{self, Screen};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use ratatui::layout::Rect;
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Paragraph};
use std::time::Duration;

const SCENES: [(char, &str, Scene); 4] = [
    ('1', "Chase", Scene::Chase),
    ('2', "Duel", Scene::Duel),
    ('3', "Nap", Scene::Nap),
    ('4', "Moon", Scene::Moon),
];

struct Demo {
    quit: bool,
    scene: usize,
    area: Rect,
    idle: Idle,
}

fn is_quit(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
        || key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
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
        let (digit, name, scene) = SCENES[self.scene];
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Color::Cyan)
            .title(
                Line::from(format!(" Eclips demo · {digit} {name} "))
                    .bold()
                    .light_magenta(),
            );
        let inner = block.inner(frame.area());
        frame.render_widget(block, frame.area());
        let text = "Eclips, the moon cat, meets Pistache.\n\n1 Chase · 2 Duel · 3 Nap · 4 Moon\n\nPress q, Esc or Ctrl-C to quit.";
        frame.render_widget(Paragraph::new(text).style(Color::Gray), inner);
        if !self.idle.running() || self.area != frame.area() {
            self.area = frame.area();
            self.idle.start_scene(frame.buffer_mut().clone(), scene);
        }
        self.idle.animate(frame.buffer_mut());
    }

    fn update_pointer(&mut self) {}

    fn is_pending(&self) -> bool {
        true
    }

    fn handle_key(&mut self, key: KeyEvent) {
        self.quit = is_quit(key);
        if let Some(index) = SCENES
            .iter()
            .position(|(digit, _, _)| key.code == KeyCode::Char(*digit))
        {
            self.scene = index;
            self.idle.stop();
        }
    }

    fn handle_mouse(&mut self, _mouse: MouseEvent) {}

    fn set_focused(&mut self, _focused: bool) {}
}

pub fn run() -> Result<()> {
    ui::run_screen(
        &mut Demo {
            quit: false,
            scene: 0,
            area: Rect::default(),
            idle: Idle::new(0),
        },
        0,
    )
}
