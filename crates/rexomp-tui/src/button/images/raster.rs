use std::io;
use std::process::Command;
use std::sync::Arc;

use resvg::tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
use resvg::usvg::fontdb::{Database, Family, Query};
use resvg::usvg::{FontdbResolver, Options, Resolvers, Tree};

const NERD_FONT: &str = "/Applications/Rex.app/Contents/Resources/swift-ghostty_GhosttyRender.bundle/Contents/Resources/SymbolsNerdFont-Regular.ttf";
const SYSTEM_MONOSPACE: &str = ".SF NS Mono";
const MONOSPACE: &str = "Menlo";

pub(crate) struct Raster {
    resolver: FontdbResolver,
    options: Options,
    pub family: String,
}

impl Raster {
    pub(crate) fn new() -> Raster {
        let mut db = Database::new();
        db.load_system_fonts();
        let _ = db.load_font_file(NERD_FONT);
        db.set_monospace_family(MONOSPACE);
        let configured = read_rex_font();
        let families: Vec<Family<'_>> = configured
            .iter()
            .map(|name| Family::Name(name))
            .chain([Family::Name(SYSTEM_MONOSPACE), Family::Monospace])
            .collect();
        let family = db
            .query(&Query {
                families: &families,
                ..Query::default()
            })
            .and_then(|id| db.face(id))
            .and_then(|face| face.families.first())
            .map_or_else(|| MONOSPACE.to_owned(), |(name, _)| name.clone());
        let shared = Arc::new(db);
        Raster {
            resolver: FontdbResolver::new(move || shared),
            options: Options::default(),
            family,
        }
    }

    #[cfg(test)]
    pub(crate) fn without_fonts() -> Raster {
        let shared = Arc::new(Database::new());
        Raster {
            resolver: FontdbResolver::new(move || shared),
            options: Options::default(),
            family: MONOSPACE.to_owned(),
        }
    }

    pub(crate) fn render(&self, svg: &str) -> io::Result<Vec<u8>> {
        let resolvers = Resolvers {
            font: &self.resolver,
            ..Resolvers::default()
        };
        let tree = Tree::from_str(svg, &self.options, &resolvers).map_err(io::Error::other)?;
        let size = tree.size().to_int_size();
        let mut pixmap = Pixmap::new(size.width(), size.height())
            .ok_or_else(|| io::Error::other("empty button image"))?;
        resvg::render(&tree, Transform::default(), &mut pixmap.as_mut());
        pixmap.encode_png().map_err(io::Error::other)
    }
}

/// The part of its place an image takes, so that it never touches the edges.
const FILL: f32 = 0.92;

/// `png` centered in `width` by `height` pixels with its proportions, the rest transparent.
pub(crate) fn center(png: &[u8], (width, height): (u32, u32)) -> io::Result<Vec<u8>> {
    let image = Pixmap::decode_png(png).map_err(io::Error::other)?;
    let mut canvas =
        Pixmap::new(width, height).ok_or_else(|| io::Error::other("empty tile image"))?;
    let (image_w, image_h) = (image.width() as f32, image.height() as f32);
    let scale = (width as f32 / image_w).min(height as f32 / image_h) * FILL;
    let start = |room: u32, side: f32| (room as f32 - side * scale) / 2.0;
    let (x, y) = (start(width, image_w), start(height, image_h));
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    let place = Transform::from_row(scale, 0.0, 0.0, scale, x, y);
    canvas.draw_pixmap(0, 0, image.as_ref(), &paint, place, None);
    canvas.encode_png().map_err(io::Error::other)
}

fn read_rex_font() -> Option<String> {
    Command::new("defaults")
        .args(["read", "com.superlogical.rex", "Workspace.terminalFontName"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use resvg::tiny_skia::{Color, Pixmap};

    use super::center;

    #[test]
    fn a_tile_keeps_its_proportions_in_any_cells_and_leaves_the_rest_transparent() {
        let mut tile = Pixmap::new(10, 10).unwrap();
        tile.fill(Color::WHITE);
        let png = tile.encode_png().unwrap();
        for size in [(64, 68), (72, 64), (80, 40), (40, 100), (60, 60)] {
            let image = Pixmap::decode_png(&center(&png, size).unwrap()).unwrap();
            assert_eq!((image.width(), image.height()), size);
            let is_inked = |x: u32, y: u32| image.pixel(x, y).unwrap().alpha() > 127;
            let columns: Vec<u32> = (0..size.0).filter(|&x| is_inked(x, size.1 / 2)).collect();
            let rows: Vec<u32> = (0..size.1).filter(|&y| is_inked(size.0 / 2, y)).collect();
            assert!(columns.len().abs_diff(rows.len()) <= 1, "{size:?}");
            for (inked, side) in [(columns, size.0), (rows, size.1)] {
                let (before, after) = (inked[0], side - 1 - inked[inked.len() - 1]);
                assert!(before > 0 && before.abs_diff(after) <= 1, "{size:?}");
            }
        }
    }
}
