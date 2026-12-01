//! Built-in `personas` (R-X2): poirot and pistache, plus the user's own
//! `$XDG_CONFIG_HOME/rexomp/personas/*.md`. A persona changes the tone of chat replies only.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::api::{Persona, Plugin, PluginError, method};
use crate::manifest::Manifest;

pub const MANIFEST: &str = r#"
name = "personas"
version = "1"
api = 1
description = "Personas: poirot, pistache and ~/.config/rexomp/personas/*.md"
contributes = ["persona"]
"#;

/// Prepended to any persona: tone only, never facts, code or messages to agents.
pub const RULES: &str = include_str!("../../personas/rules.md");

const EMBEDDED: [(&str, &str); 2] = [
    ("poirot", include_str!("../../personas/poirot.md")),
    ("pistache", include_str!("../../personas/pistache.md")),
];

pub struct Personas {
    manifest: Manifest,
    /// `$XDG_CONFIG_HOME/rexomp/personas`.
    dir: std::path::PathBuf,
}

impl Personas {
    pub fn new(manifest: Manifest, config_dir: &Path) -> Personas {
        Personas {
            manifest,
            dir: config_dir.join("personas"),
        }
    }

    /// `*.md` files of a directory, by name; a user file shadows an embedded one.
    pub fn read_dir(dir: &Path) -> Vec<Persona> {
        let mut found: Vec<Persona> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let name = path
                    .extension()
                    .filter(|e| *e == "md")
                    .and(path.file_stem())?
                    .to_str()?
                    .to_owned();
                Some(Persona {
                    name,
                    text: std::fs::read_to_string(&path).ok()?,
                })
            })
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        found
    }

    pub fn all(&self) -> Vec<Persona> {
        let own = Self::read_dir(&self.dir);
        let mut all: Vec<Persona> = EMBEDDED
            .iter()
            .filter(|(name, _)| !own.iter().any(|p| p.name == *name))
            .map(|(name, text)| Persona {
                name: (*name).to_owned(),
                text: (*text).to_owned(),
            })
            .collect();
        all.extend(own);
        all
    }
}

impl Plugin for Personas {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn call(&self, method: &str, _: Value, _: Duration) -> Result<Value, PluginError> {
        match method {
            method::PERSONA_LIST => Ok(json!(self.all())),
            other => Err(PluginError::unsupported("personas", other)),
        }
    }
}
