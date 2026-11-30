use crate::{Result, run};
use serde::Deserialize;

#[derive(Deserialize)]
struct Session {
    label: String,
    #[serde(default)]
    windows: Vec<Window>,
}

#[derive(Deserialize)]
struct Window {
    window_id: String,
    label: String,
}

#[derive(Deserialize)]
struct Blocks {
    blocks: Vec<Block>,
}

#[derive(Deserialize)]
pub struct Block {
    pub block_id: String,
    pub window_id: String,
    label: String,
}

pub fn session_label() -> Result<String> {
    Ok(serde_json::from_str::<Session>(&run("rex", &["session", "inspect", "--json"])?)?.label)
}

pub fn window(label: &str) -> Result<Option<String>> {
    Ok(
        serde_json::from_str::<Session>(&run("rex", &["session", "inspect", "--json"])?)?
            .windows
            .into_iter()
            .find(|window| window.label == label)
            .map(|window| window.window_id),
    )
}

pub fn close_window(window: &str) -> Result<()> {
    run("rex", &["window", "close", window]).map(drop)
}

pub fn director() -> Result<Option<Block>> {
    Ok(
        serde_json::from_str::<Blocks>(&run("rex", &["block", "ls", "--json", "--short=false"])?)?
            .blocks
            .into_iter()
            .find(|block| block.label == "Director"),
    )
}

pub fn rename_session(label: &str) -> Result<()> {
    run("rex", &["session", "rename", label]).map(drop)
}

pub fn rename_block(block: &str, label: &str) -> Result<()> {
    run("rex", &["block", "rename", block, label]).map(drop)
}

pub fn focus(target: &str) -> Result<()> {
    run("rex", &["focus", target]).map(drop)
}

#[derive(Deserialize)]
struct Created {
    block_ids: Vec<String>,
}

fn created(output: &str) -> Result<String> {
    serde_json::from_str::<Created>(output)?
        .block_ids
        .into_iter()
        .next()
        .ok_or_else(|| "rex returned no block".into())
}

pub fn split(
    block: &str,
    direction: &str,
    ratio: u8,
    label: &str,
    cwd: &str,
    command: &[&str],
) -> Result<String> {
    created(&run(
        "rex",
        &[
            &[
                "split",
                "-b",
                block,
                "--split",
                direction,
                "--ratio",
                &ratio.to_string(),
                "--label",
                label,
                "-c",
                cwd,
                "--focus=false",
                "--json",
                "--",
            ],
            command,
        ]
        .concat(),
    )?)
}

pub fn new_window(label: &str, cwd: &str, command: &[&str]) -> Result<String> {
    created(&run(
        "rex",
        &[
            &["window", "new", label, "-c", cwd, "--json", "--"],
            command,
        ]
        .concat(),
    )?)
}

pub fn send(block: &str, text: &str) -> Result<()> {
    run("rex", &["send", "-b", block, "--", text])?;
    run("rex", &["send-key", "-b", block, "enter"]).map(drop)
}
