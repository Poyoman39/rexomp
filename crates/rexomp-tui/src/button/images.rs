mod kitty;
mod query;
mod raster;
mod svg;

use std::collections::HashMap;
use std::env;
use std::io::{self, Write};

use ratatui::buffer::Buffer;
use ratatui::crossterm::terminal::window_size;
use ratatui::layout::Rect;
use ratatui::widgets::{Clear, Widget};

use super::{Face, Look, Size, State};
use raster::Raster;
use svg::{Canvas, Pose};

const FIRST_ID: u32 = 0x52_4200;
const LAST_ID: u32 = 0xFF_FFFF;
const SCALE: u16 = 2;

#[derive(PartialEq, Eq, Hash)]
enum Key {
    Button(ButtonKey),
    Tile { name: String, cols: u16, rows: u16 },
}

#[derive(PartialEq, Eq, Hash)]
struct ButtonKey {
    style: &'static str,
    rgb: (u8, u8, u8),
    icon: char,
    key: String,
    label: String,
    icons: bool,
    pose: Pose,
    cols: u16,
    size: Size,
}

pub struct Images {
    raster: Raster,
    cell: (u16, u16),
    ratio: Option<(f32, f32)>,
    ids: HashMap<Key, u32>,
    next: u32,
    escapes: String,
}

impl Images {
    pub fn detect() -> Option<Images> {
        let cell = env::var_os("TMUX")
            .is_none()
            .then(query::get_cell)
            .flatten()?;
        Some(Images {
            raster: Raster::new(),
            cell,
            ratio: get_pixel_cell().map(|(width, height)| {
                (
                    f32::from(cell.0) / f32::from(width),
                    f32::from(cell.1) / f32::from(height),
                )
            }),
            ids: HashMap::new(),
            next: FIRST_ID,
            escapes: String::new(),
        })
    }

    /// A terminal with cells of this size, without fonts.
    #[cfg(test)]
    pub fn with_cell(cell: (u16, u16)) -> Images {
        Images {
            raster: Raster::without_fonts(),
            cell,
            ratio: None,
            ids: HashMap::new(),
            next: FIRST_ID,
            escapes: String::new(),
        }
    }

    pub fn draw(
        &mut self,
        buf: &mut Buffer,
        area: Rect,
        face: &Face<'_>,
        look: Look,
        size: Size,
        state: State,
    ) {
        let rect = Rect::new(area.x, area.y, area.width, size.rows());
        let id = (!area.is_empty() && usize::from(area.width) <= kitty::DIACRITICS.len())
            .then(|| self.get_button_id(face, look, get_pose(state), rect.width, size))
            .flatten();
        match id {
            Some(id) => {
                Clear.render(rect, buf);
                kitty::draw(buf, rect, id);
            }
            None => super::draw(buf, area, face, look, size, state),
        }
    }

    /// Draws the image `png`, known as `name`, whole and centered in `area`; `false` when it
    /// cannot.
    pub fn draw_tile(&mut self, buf: &mut Buffer, area: Rect, name: &str, png: &[u8]) -> bool {
        let key = Key::Tile {
            name: name.to_owned(),
            cols: area.width,
            rows: area.height,
        };
        let pixels = |cells: u16, side: u16| u32::from(cells) * u32::from(side) * u32::from(SCALE);
        let size = (
            pixels(area.width, self.cell.0),
            pixels(area.height, self.cell.1),
        );
        let id = self.get_id(key, area.width, area.height, |_| {
            raster::center(png, size).ok()
        });
        if let Some(id) = id {
            kitty::draw(buf, area, id);
        }
        id.is_some()
    }

    pub fn resize(&mut self) {
        let cell = self
            .ratio
            .zip(get_pixel_cell())
            .map(|((ratio_w, ratio_h), (width, height))| {
                (
                    (f32::from(width) * ratio_w).round() as u16,
                    (f32::from(height) * ratio_h).round() as u16,
                )
            })
            .filter(|(width, height)| *width > 0 && *height > 0)
            .unwrap_or(self.cell);
        if cell != self.cell {
            self.clear();
            self.cell = cell;
        }
    }

    pub fn clear(&mut self) {
        let deletions: String = self
            .ids
            .values()
            .map(|id| kitty::get_deletion(*id))
            .collect();
        self.escapes.push_str(&deletions);
        self.ids.clear();
    }

    pub fn flush(&mut self) -> io::Result<()> {
        let mut stdout = io::stdout();
        stdout.write_all(std::mem::take(&mut self.escapes).as_bytes())?;
        stdout.flush()
    }

    fn get_button_id(
        &mut self,
        face: &Face<'_>,
        look: Look,
        pose: Pose,
        cols: u16,
        size: Size,
    ) -> Option<u32> {
        let key = Key::Button(ButtonKey {
            style: look.style.name(),
            rgb: face.kind.rgb,
            icon: face.kind.icon,
            key: face.key.to_owned(),
            label: face.label.to_owned(),
            icons: look.icons,
            pose,
            cols,
            size,
        });
        let canvas = Canvas {
            cell: self.cell,
            scale: SCALE,
            cols,
            size,
        };
        self.get_id(key, cols, size.rows(), |raster| {
            let svg = svg::draw(look.style, face, look, pose, &canvas, &raster.family);
            raster.render(&svg).ok()
        })
    }

    /// The id of `key`'s image, rendered and sent the first time.
    fn get_id(
        &mut self,
        key: Key,
        cols: u16,
        rows: u16,
        render: impl FnOnce(&Raster) -> Option<Vec<u8>>,
    ) -> Option<u32> {
        if let Some(id) = self.ids.get(&key) {
            return Some(*id);
        }
        let id = self.next;
        let png = (id <= LAST_ID).then(|| render(&self.raster)).flatten()?;
        self.escapes
            .push_str(&kitty::get_transmission(id, &png, cols, rows));
        self.next = id + 1;
        self.ids.insert(key, id);
        Some(id)
    }
}

fn get_pose(state: State) -> Pose {
    if state.disabled {
        Pose::Disabled
    } else if state.pressed {
        Pose::Pressed
    } else if state.selected {
        Pose::Selected
    } else if state.hover {
        Pose::Hover
    } else {
        Pose::Rest
    }
}

fn get_pixel_cell() -> Option<(u16, u16)> {
    window_size()
        .ok()
        .filter(|size| size.width > 0 && size.height > 0 && size.columns > 0 && size.rows > 0)
        .map(|size| (size.width / size.columns, size.height / size.rows))
        .filter(|(width, height)| *width > 0 && *height > 0)
}
