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

use super::{Face, HEIGHT, Look, State};
use raster::Raster;
use svg::{Canvas, Pose};

const FIRST_ID: u32 = 0x52_4200;
const LAST_ID: u32 = 0xFF_FFFF;
const SCALE: u16 = 2;
const MAX_COLUMNS: u16 = 64;

#[derive(PartialEq, Eq, Hash)]
struct Key {
    style: &'static str,
    rgb: (u8, u8, u8),
    icon: char,
    key: String,
    label: String,
    icons: bool,
    pose: Pose,
    cols: u16,
    rows: u16,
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

    pub fn draw(
        &mut self,
        buf: &mut Buffer,
        area: Rect,
        face: &Face<'_>,
        look: Look,
        state: State,
    ) {
        let rows = if area.height < HEIGHT { 1 } else { HEIGHT };
        let rect = Rect::new(area.x, area.y, area.width, rows);
        let id = (!area.is_empty() && area.width <= MAX_COLUMNS)
            .then(|| self.get_id(face, look, get_pose(state), (rect.width, rows)))
            .flatten();
        match id {
            Some(id) => {
                Clear.render(rect, buf);
                kitty::draw(buf, rect, id);
            }
            None => super::draw(buf, area, face, look, state),
        }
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

    fn get_id(
        &mut self,
        face: &Face<'_>,
        look: Look,
        pose: Pose,
        (cols, rows): (u16, u16),
    ) -> Option<u32> {
        let key = Key {
            style: look.style.name(),
            rgb: face.kind.rgb,
            icon: face.kind.icon,
            key: face.key.to_owned(),
            label: face.label.to_owned(),
            icons: look.icons,
            pose,
            cols,
            rows,
        };
        match self.ids.get(&key) {
            Some(id) => Some(*id),
            None => {
                let id = self.next;
                let canvas = Canvas {
                    cell: self.cell,
                    scale: SCALE,
                    cols,
                    rows,
                };
                let png = (id <= LAST_ID)
                    .then(|| {
                        self.raster
                            .render(&svg::draw(
                                look.style,
                                face,
                                look,
                                pose,
                                &canvas,
                                &self.raster.family,
                            ))
                            .ok()
                    })
                    .flatten()?;
                self.escapes
                    .push_str(&kitty::get_transmission(id, &png, cols, rows));
                self.next = id + 1;
                self.ids.insert(key, id);
                Some(id)
            }
        }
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
