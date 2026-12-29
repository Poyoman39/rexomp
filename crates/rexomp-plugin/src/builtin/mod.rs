//! The built-in plugins (§16.5): rexomp's own modules, enabled and disabled like any plugin.

use std::sync::Arc;

use serde_json::Value;

use crate::api::{Context, Plugin, Services};
use crate::manifest::Manifest;

pub mod issues;
pub mod personas;
pub mod scripts;
pub mod usage;
pub mod zed;

pub const NAMES: [&str; 5] = ["issues", "personas", "scripts", "usage", "zed"];

pub fn manifest(name: &str) -> Option<Manifest> {
    let text = match name {
        "issues" => issues::MANIFEST,
        "personas" => personas::MANIFEST,
        "scripts" => scripts::MANIFEST,
        "usage" => usage::MANIFEST,
        "zed" => zed::MANIFEST,
        _ => return None,
    };
    Manifest::parse(text).ok()
}

pub fn create(
    manifest: Manifest,
    ctx: &Context,
    config: &Value,
    services: Arc<dyn Services>,
) -> Option<Arc<dyn Plugin>> {
    Some(match manifest.name.as_str() {
        "issues" => Arc::new(issues::Issues::new(manifest, ctx, config)),
        "personas" => Arc::new(personas::Personas::new(manifest, &ctx.config)),
        "scripts" => Arc::new(scripts::Scripts::new(manifest, ctx.clone(), services)),
        "usage" => Arc::new(usage::Usage::new(manifest, ctx, config)),
        "zed" => Arc::new(zed::Zed::new(manifest, ctx.clone())),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_builtin_manifest_is_valid() {
        for name in super::NAMES {
            assert_eq!(super::manifest(name).map(|m| m.name), Some(name.to_owned()));
        }
    }
}
