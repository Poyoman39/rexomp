use std::io;
use std::process::Command;
use std::sync::Arc;

use resvg::tiny_skia::{Pixmap, Transform};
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

fn read_rex_font() -> Option<String> {
    Command::new("defaults")
        .args(["read", "com.superlogical.rex", "Workspace.terminalFontName"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|name| !name.is_empty())
}
