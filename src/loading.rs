use crate::screensaver::holiday::{self, Holiday};
use crate::screensaver::sprite::{self, Pose, Rows};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Paragraph;
use std::time::{SystemTime, UNIX_EPOCH};

const TEXT: &str = "Loading…";
const WIDTH: u16 = 11;
const HEIGHT: u16 = 6;

pub fn draw_dream(frame: &mut Frame, area: Rect) {
    match center(area, 15, HEIGHT + 1) {
        Some(block) => {
            stamp(
                frame,
                Rect::new(block.x + 4, block.y + 1, WIDTH, HEIGHT),
                &sprite::MINI_SLEEP,
            );
            let dots = ".".repeat(count_cycle(400, 4));
            let buffer = frame.buffer_mut();
            buffer.set_string(
                block.x,
                block.y,
                format!("( Loading{dots:<3} )"),
                Color::DarkGray,
            );
            buffer.set_string(block.x + 11, block.y + 2, "O", Color::DarkGray);
            buffer.set_string(block.x + 12, block.y + 3, "o", Color::DarkGray);
        }
        None => write_fallback(frame, area),
    }
}

pub fn draw_wake_and_chomp(frame: &mut Frame, area: Rect) {
    let length = TEXT.chars().count();
    match center(area, WIDTH + to_u16(length), HEIGHT) {
        Some(block) => {
            let step = count_cycle(100, 25 + 2 * length + 2);
            let sprite_area = Rect::new(block.x, block.y, WIDTH, HEIGHT);
            let (rows, eaten): (Rows, usize) = match step {
                0..20 => (&sprite::MINI_SLEEP, 0),
                20..25 => (&sprite::MINI_STAND, 0),
                _ => (pick_jaw(step - 25), ((step - 25) / 2 + 1).min(length)),
            };
            stamp(frame, sprite_area, rows);
            if step < 20 {
                write_snores(frame, block.x, block.y);
            }
            let rest: String = TEXT.chars().skip(eaten).collect();
            frame.render_widget(
                Paragraph::new(rest).style(Color::DarkGray),
                Rect::new(block.x + WIDTH - 1, block.y + 2, to_u16(length), 1),
            );
        }
        None => write_fallback(frame, area),
    }
}

fn count_cycle(millis: u128, period: usize) -> usize {
    let ticks = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() / millis);
    usize::try_from(ticks % u128::try_from(period.max(1)).unwrap_or(1)).unwrap_or(0)
}

fn to_u16(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

fn center(area: Rect, width: u16, height: u16) -> Option<Rect> {
    (area.width >= width && area.height >= height).then(|| {
        Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        )
    })
}

fn stamp(frame: &mut Frame, target: Rect, rows: Rows) {
    let canvas_area = Rect::new(0, 0, target.width, target.height);
    let mut canvas = Buffer::empty(canvas_area);
    Pose {
        rows,
        flip: false,
        x: 1,
        y: 2,
        hat: holiday::get_today().map_or(&[], Holiday::to_mini_hat),
        ground: &[],
        body: Color::Rgb(255, 246, 220),
    }
    .draw(&mut canvas);
    canvas_area.positions().for_each(|position| {
        frame.buffer_mut()[(target.x + position.x, target.y + position.y)] =
            canvas[position].clone();
    });
}

fn pick_jaw(bite: usize) -> Rows {
    if bite.is_multiple_of(2) {
        &sprite::MINI_CHOMP
    } else {
        &sprite::MINI_STAND
    }
}

fn write_snores(frame: &mut Frame, x: u16, y: u16) {
    let rise = count_cycle(400, 3);
    let buffer = frame.buffer_mut();
    buffer.set_string(x + 7, y + 2 - to_u16(rise), "z", Color::Gray);
    buffer.set_string(x + 9, y + 2 - to_u16((rise + 1) % 3), "Z", Color::White);
}

fn write_fallback(frame: &mut Frame, area: Rect) {
    frame.render_widget(
        Paragraph::new(TEXT).centered().style(Color::DarkGray),
        Rect::new(
            area.x,
            area.y + area.height / 2,
            area.width,
            area.height.min(1),
        ),
    );
}
