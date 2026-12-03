//! Dependency rules of docs/architecture.md §11, checked on `cargo metadata`.

use std::collections::BTreeSet;
use std::process::Command;

use serde_json::Value;

const DOMAIN: &str = "rexomp-domain";
const PROTO: &str = "rexomp-proto";
const STORE: &str = "rexomp-store";
const MEMORY: &str = "rexomp-memory";
const CONFIG: &str = "rexomp-config";
const EXEC: &str = "rexomp-exec";
const PTY: &str = "rexomp-pty";
const REX: &str = "rexomp-rex";
const GIT: &str = "rexomp-git";
const GH: &str = "rexomp-gh";
const OMP: &str = "rexomp-omp";
const PLUGIN: &str = "rexomp-plugin";
const CORE: &str = "rexomp-core";
const CLIENT: &str = "rexomp-client";
const TUI: &str = "rexomp-tui";
const BIN: &str = "rexomp";

/// Every workspace member and the internal crates it may depend on.
/// A new crate needs a row here, so no tracker crate can slip in (P6).
const RULES: &[(&str, &[&str])] = &[
    (DOMAIN, &[]),
    (PROTO, &[DOMAIN]),
    (EXEC, &[]),
    (PTY, &[DOMAIN, EXEC]),
    (REX, &[DOMAIN, EXEC]),
    (GIT, &[DOMAIN, EXEC]),
    (GH, &[DOMAIN, EXEC]),
    (OMP, &[DOMAIN, EXEC]),
    (STORE, &[DOMAIN, PROTO]),
    (MEMORY, &[DOMAIN, PROTO]),
    (CONFIG, &[DOMAIN, PROTO]),
    (PLUGIN, &[DOMAIN, PROTO, EXEC]),
    (
        CORE,
        &[
            DOMAIN, PROTO, STORE, MEMORY, CONFIG, EXEC, PTY, REX, GIT, GH, OMP, PLUGIN, CLIENT,
        ],
    ),
    (
        CLIENT,
        &[STORE, MEMORY, PROTO, REX, GIT, EXEC, CONFIG, DOMAIN, PLUGIN],
    ),
    (TUI, &[CLIENT, CONFIG, DOMAIN, PROTO]),
    (
        BIN,
        &[
            DOMAIN, PROTO, STORE, MEMORY, CONFIG, EXEC, PTY, REX, GIT, GH, OMP, PLUGIN, CORE,
            CLIENT, TUI,
        ],
    ),
];

/// The only external crates the pure layers may use: no IO, no async runtime.
const PURE_EXTERNAL: &[(&str, &[&str])] = &[
    (DOMAIN, &["serde", "thiserror"]),
    (PROTO, &["serde", "serde_json", "thiserror"]),
];

const UI_CRATES: &[&str] = &["ratatui", "crossterm", "ratatui-crossterm"];
const UI_ALLOWED: &[&str] = &[TUI, BIN];

const FORBIDDEN: &[&str] = &["dinoculus", "gpui"];

struct Package {
    name: String,
    /// Normal and build dependencies; dev-dependencies are free for tests and fakes.
    deps: BTreeSet<String>,
}

fn workspace() -> Result<Vec<Package>, String> {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
        ])
        .args(["--manifest-path", manifest])
        .output()
        .map_err(|error| format!("cargo metadata: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let metadata: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let packages = metadata["packages"].as_array().ok_or("no packages")?;
    Ok(packages
        .iter()
        .map(|package| Package {
            name: package["name"].as_str().unwrap_or_default().to_owned(),
            deps: package["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|dep| dep["kind"].as_str() != Some("dev"))
                .filter_map(|dep| dep["name"].as_str().map(str::to_owned))
                .collect(),
        })
        .collect())
}

fn rule<'a>(table: &'a [(&str, &[&'a str])], name: &str) -> Option<&'a [&'a str]> {
    table
        .iter()
        .find(|(crate_name, _)| *crate_name == name)
        .map(|(_, allowed)| *allowed)
}

fn violations(packages: &[Package]) -> Vec<String> {
    let members: BTreeSet<&str> = packages.iter().map(|p| p.name.as_str()).collect();
    let mut found = Vec::new();
    for package in packages {
        let name = package.name.as_str();
        let Some(allowed) = rule(RULES, name) else {
            found.push(format!("{name}: no dependency rule for this crate"));
            continue;
        };
        for dep in &package.deps {
            let dep = dep.as_str();
            if members.contains(dep) && !allowed.contains(&dep) {
                found.push(format!("{name} must not depend on {dep}"));
            }
            if let Some(external) = rule(PURE_EXTERNAL, name)
                && !members.contains(dep)
                && !external.contains(&dep)
            {
                found.push(format!("{name} must stay pure, not depend on {dep}"));
            }
            if FORBIDDEN.contains(&dep) || dep.starts_with("dinoculus-") {
                found.push(format!("{name} must not depend on {dep}"));
            }
            if UI_CRATES.contains(&dep) && !UI_ALLOWED.contains(&name) {
                found.push(format!("{name} must not depend on the UI crate {dep}"));
            }
        }
    }
    found
}

#[test]
fn crates_follow_the_dependency_rules() -> Result<(), String> {
    let found = violations(&workspace()?);
    assert!(found.is_empty(), "\n{}", found.join("\n"));
    Ok(())
}
