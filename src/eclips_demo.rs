use crate::Result;
use crate::screensaver::Idle;
use ratatui::crossterm::event::{
    self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture, Event,
    KeyCode, KeyEvent, KeyModifiers,
};
use ratatui::crossterm::execute;
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Paragraph};
use std::io;
use std::time::Duration;

enum State {
    ShowIntro,
    RunSaver,
}

pub fn run() -> Result<()> {
    ratatui::run(|terminal| {
        execute!(io::stdout(), EnableMouseCapture, EnableFocusChange)?;
        let result = run_screensaver(terminal);
        execute!(io::stdout(), DisableMouseCapture, DisableFocusChange)?;
        result
    })
}

fn draw_intro(frame: &mut ratatui::Frame) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Color::Cyan)
        .title(Line::from(" Eclips Demo ").bold().light_magenta());
    let inner = block.inner(frame.area());
    frame.render_widget(block, frame.area());
    let text = "Watch for Eclips, the moon cat walking across the screensaver.\n\nPress q or Ctrl-C to quit.";
    frame.render_widget(Paragraph::new(text).style(Color::Gray), inner);
}

fn is_quit_event(event: Event) -> bool {
    matches!(event, Event::Key(key) if matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
        || matches!(key.code, KeyCode::Char('c')) && key.modifiers.contains(KeyModifiers::CONTROL))
}

fn run_screensaver(terminal: &mut ratatui::DefaultTerminal) -> Result<()> {
    let initial_buffer = terminal.draw(draw_intro)?.buffer.clone();
    let idle = Idle::new(0);

    std::iter::repeat(())
        .try_fold(
            (State::ShowIntro, idle),
            |(state, mut idle), _| match state {
                State::ShowIntro => {
                    idle.start_with_forced_eclips(initial_buffer.clone());
                    Ok((State::RunSaver, idle))
                }
                State::RunSaver => {
                    if idle.running() && idle.frame_due() {
                        terminal.draw(|frame| idle.animate(frame.buffer_mut()))?;
                    }

                    let should_quit =
                        event::poll(Duration::from_millis(100))? && is_quit_event(event::read()?);

                    if should_quit {
                        Err(Box::<dyn std::error::Error>::from("quit"))
                    } else {
                        Ok((State::RunSaver, idle))
                    }
                }
            },
        )
        .ok();

    Ok(())
}
