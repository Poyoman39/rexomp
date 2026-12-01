use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use rexomp_domain::layout::Rect;
use rexomp_domain::ports::{Rex, Side, Terminal};
use rexomp_rex::RexCli;

use super::shared::Shared;

pub fn run(pane: Option<String>, dir: Option<PathBuf>) -> ExitCode {
    let Some(block) = std::env::var("REX_BLOCK").ok().filter(|b| !b.is_empty()) else {
        return Shared::fail("not in a Rex pane: REX_BLOCK is not set");
    };
    match (pane, dir) {
        (Some(title), Some(dir)) => run_pane(block, title, dir),
        (Some(_), None) => Shared::fail("--pane needs --dir"),
        (None, _) => run_launcher(&block),
    }
}

fn run_launcher(block: &str) -> ExitCode {
    launch(block).unwrap_or_else(Shared::fail)
}

fn launch(block: &str) -> Result<ExitCode, String> {
    let rex = RexCli::new(Shared::timeouts().rex);
    let session = rex.block_inspect(block).map_err(|e| e.to_string())?.session_id;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis();
    let dir = Shared::state_dir()?
        .path()
        .join("screensaver-demo")
        .join(millis.to_string());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let build_terminal = |title: &str, focus: bool| Terminal {
        label: title.to_string(),
        cwd: cwd.clone(),
        argv: [
            exe.to_string_lossy().as_ref(),
            "debug",
            "screensaver-demo",
            "--pane",
            title,
            "--dir",
            dir.to_string_lossy().as_ref(),
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect(),
        focus,
    };
    let window = Terminal {
        label: "Screensaver demo".to_string(),
        ..build_terminal("Preview", true)
    };
    let created = rex.window_new(&session, &window).map_err(|e| e.to_string())?;
    let preview = created
        .block_ids
        .first()
        .ok_or("window.new returned no block")?;
    let dashboard = rex
        .split(&session, preview, Side::Right, 40, &build_terminal("Dashboard", false))
        .map_err(|e| e.to_string())?;
    rex.split(&session, &dashboard, Side::Below, 50, &build_terminal("Work", false))
        .map_err(|e| e.to_string())?;
    println!("window  {}", created.window_id.unwrap_or_default());
    println!("dir     {}", dir.display());
    Ok(ExitCode::SUCCESS)
}

fn run_pane(block: String, title: String, dir: PathBuf) -> ExitCode {
    let own = block.clone();
    let session = std::sync::OnceLock::<String>::new();
    let locate = move || -> Option<Rect> {
        let rex = RexCli::new(Shared::timeouts().rex);
        let id = match session.get() {
            Some(id) => id.clone(),
            None => rex.block_inspect(&own).ok()?.session_id,
        };
        let rect = rex.session_view(&id).ok()?.tree_of(&own)?.rect(&own);
        let _ = session.set(id);
        rect
    };
    let result = rexomp_tui::screensaver::demo::run(dir, block.clone(), title, locate);
    let closed = RexCli::new(Shared::timeouts().rex).block_close(&block);
    match (result, closed) {
        (Err(error), _) => Shared::fail(error),
        (_, Err(error)) => Shared::fail(error),
        _ => ExitCode::SUCCESS,
    }
}
