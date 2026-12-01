use crate::Result;
use crate::process::run;
use serde::Deserialize;

#[derive(Deserialize)]
struct Session {
    label: String,
    #[serde(default)]
    windows: Vec<Window>,
}

#[derive(Deserialize, Clone)]
pub struct Window {
    pub window_id: String,
    pub label: String,
}

#[derive(Deserialize)]
struct Blocks {
    blocks: Vec<Block>,
}

#[derive(Deserialize, Clone)]
pub struct Block {
    pub block_id: String,
    pub window_id: String,
    pub label: String,
}

pub const NO_DIRECTOR: &str = "The director pane of this session is closed: run \"rexomp repair\" in a pane of this session to set it up again.";

pub fn blocks() -> Result<Vec<Block>> {
    Ok(
        serde_json::from_str::<Blocks>(&run("rex", &["block", "ls", "--json", "--short=false"])?)?
            .blocks,
    )
}

pub fn session_label() -> Result<String> {
    Ok(serde_json::from_str::<Session>(&run("rex", &["session", "inspect", "--json"])?)?.label)
}

pub fn windows() -> Result<Vec<Window>> {
    Ok(serde_json::from_str::<Session>(&run("rex", &["session", "inspect", "--json"])?)?.windows)
}

pub fn rename_window(window: &str, label: &str) -> Result<()> {
    run("rex", &["window", "rename", window, label]).map(drop)
}

pub fn close_window(window: &str) -> Result<()> {
    run("rex", &["window", "close", window]).map(drop)
}

pub fn director() -> Result<Option<Block>> {
    Ok(blocks()?
        .into_iter()
        .find(|block| block.label == "Director"))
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
    focus: bool,
    command: &[&str],
) -> Result<String> {
    let ratio = ratio.to_string();
    let separator: &[&str] = if command.is_empty() { &[] } else { &["--"] };
    let options: &[&str] = &[
        "split",
        "-b",
        block,
        "--split",
        direction,
        "--ratio",
        &ratio,
        "--label",
        label,
        "-c",
        cwd,
        if focus {
            "--focus=true"
        } else {
            "--focus=false"
        },
        "--json",
    ];
    created(&run("rex", &[options, separator, command].concat())?)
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

#[derive(Deserialize)]
struct Process {
    foreground: Foreground,
}

#[derive(Deserialize)]
struct Foreground {
    pid: u32,
    name: String,
}

fn foreground(block: &str) -> Result<Foreground> {
    Ok(
        serde_json::from_str::<Process>(&run("rex", &["block", "call", "-b", block, "process"])?)?
            .foreground,
    )
}

pub fn foreground_pid(block: &str) -> Result<u32> {
    Ok(foreground(block)?.pid)
}

pub fn foreground_name(block: &str) -> Result<String> {
    Ok(foreground(block)?.name)
}

pub fn send(block: &str, text: &str) -> Result<()> {
    run("rex", &["send", "-b", block, "--", text])?;
    run("rex", &["send-key", "-b", block, "enter"]).map(drop)
}
