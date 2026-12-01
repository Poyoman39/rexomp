use crate::Result;
use crate::screensaver::Idle;
use ratatui::crossterm::event::{
    self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture, Event,
    KeyCode, KeyEvent,
};
use ratatui::crossterm::execute;
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Paragraph};
use std::io;
use std::time::Duration;

pub fn run() -> Result<()> {
    ratatui::run(|terminal| {
        execute!(io::stdout(), EnableMouseCapture, EnableFocusChange)?;
        let result = run_screensaver(terminal);
        execute!(io::stdout(), DisableMouseCapture, DisableFocusChange)?;
        result
    })
}

fn run_screensaver(terminal: &mut ratatui::DefaultTerminal) -> Result<()> {
    let mut idle = Idle::new(0);
    let mut quit = false;
    let mut initial_draw = true;

    while !quit {
        if initial_draw {
            terminal.draw(|frame| {
                let block = Block::bordered()
                    .border_type(BorderType::Rounded)
                    .border_style(Color::Cyan)
                    .title(Line::from(" Eclips Demo ").bold().light_magenta());
                let inner = block.inner(frame.area());
                frame.render_widget(block, frame.area());
                let text = "Watch for Eclips, the moon cat walking across the screensaver.\n\nPress q or Ctrl-C to quit.";
                frame.render_widget(Paragraph::new(text).style(Color::Gray), inner);
            })?;
            initial_draw = false;

            let buffer = terminal
                .draw(|frame| {
                    let block = Block::bordered()
                        .border_type(BorderType::Rounded)
                        .border_style(Color::Cyan)
                        .title(Line::from(" Eclips Demo ").bold().light_magenta());
                    let inner = block.inner(frame.area());
                    frame.render_widget(block, frame.area());
                    let text = "Watch for Eclips, the moon cat walking across the screensaver.\n\nPress q or Ctrl-C to quit.";
                    frame.render_widget(Paragraph::new(text).style(Color::Gray), inner);
                })?
                .buffer
                .clone();
            idle.start_with_forced_eclips(buffer);
        }

        if idle.running() && idle.frame_due() {
            terminal.draw(|frame| idle.animate(frame.buffer_mut()))?;
        }

        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(KeyEvent {
                    code: KeyCode::Char('q') | KeyCode::Esc,
                    ..
                }) => quit = true,
                Event::Key(KeyEvent {
                    code: KeyCode::Char('c'),
                    modifiers,
                    ..
                }) if modifiers.contains(ratatui::crossterm::event::KeyModifiers::CONTROL) => {
                    quit = true
                }
                _ => {}
            }
        }
    }

    Ok(())
}
