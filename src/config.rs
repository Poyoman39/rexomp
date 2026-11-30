use crate::{Result, notion, run};
use std::env;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::iter;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

const TOKEN_HINT: &str = "secret of an internal integration created at https://www.notion.so/profile/integrations (https://developers.notion.com/docs/create-a-notion-integration)";

const DATABASE_HINT: &str = "Yours is missing? Connect the integration to the source database: on a linked view, ... > Source to open it, then ... > Connections > your integration (https://developers.notion.com/reference/retrieve-a-database).";

const USER_HINT: &str = "On an error, enable \"Read user information\" in the integration's Capabilities, or paste your user id (https://developers.notion.com/reference/get-users).";

const ASSIGNEE_HINT: &str = "The people column holding the assignee.";

fn ask(question: &str) -> Result<String> {
    print!("{question}");
    io::stdout().flush()?;
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer)? == 0 {
        return Err("no input".into());
    }
    Ok(answer.trim().to_owned())
}

fn pick(
    name: &str,
    choices: Result<Vec<(String, String)>>,
    hint: &str,
    empty: &str,
) -> Result<String> {
    println!("{name}");
    let ids: Vec<String> = choices.map_or_else(
        |error| {
            println!("  Notion: {error}");
            Vec::new()
        },
        |choices| {
            choices
                .into_iter()
                .enumerate()
                .map(|(index, (id, label))| {
                    println!("  {}. {label}", index + 1);
                    id
                })
                .collect()
        },
    );
    println!("  {hint}");
    let answer = ask(&format!("> number or id ({empty}): "))?;
    Ok(answer
        .parse::<usize>()
        .ok()
        .and_then(|number| ids.get(number.checked_sub(1)?).cloned())
        .unwrap_or(answer))
}

fn answered(question: impl Fn() -> Result<String>) -> Result<String> {
    iter::repeat_with(question)
        .find(|answer| !matches!(answer, Ok(value) if value.is_empty()))
        .unwrap_or_else(|| Ok(String::new()))
}

pub fn setup() -> Result<bool> {
    match ask("No .rexomp found. [A]gent setup (recommended), [m]anual, [s]kip? ")?
        .to_lowercase()
        .as_str()
    {
        "" | "a" => Ok(true),
        "m" => manual().map(|()| false),
        _ => Ok(false),
    }
}

fn manual() -> Result<()> {
    let token = ask(&format!("REXOMP_NOTION_TOKEN\n  {TOKEN_HINT}\n> "))?;
    let database = answered(|| {
        pick(
            "REXOMP_NOTION_DATABASE",
            notion::databases(&token),
            DATABASE_HINT,
            "empty to list again",
        )
    })?;
    let user = answered(|| {
        pick(
            "REXOMP_NOTION_USER",
            notion::people(&token),
            USER_HINT,
            "empty to list again",
        )
    })?;
    let assignee = pick(
        "REXOMP_NOTION_ASSIGNEE",
        notion::people_properties(&token, &database),
        ASSIGNEE_HINT,
        "empty for Assignee",
    )?;
    let lines = [
        ("REXOMP_NOTION_TOKEN", token),
        ("REXOMP_NOTION_DATABASE", database),
        ("REXOMP_NOTION_USER", user),
        ("REXOMP_NOTION_ASSIGNEE", assignee),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(name, value)| format!("{name}={value}\n"))
    .collect::<String>();
    let path = env::home_dir().ok_or("no home directory")?.join(".rexomp");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?
        .write_all(lines.as_bytes())?;
    println!("Wrote {}", path.display());
    Ok(())
}

pub fn load() -> Result<bool> {
    [
        env::current_dir().ok(),
        run("git", &["rev-parse", "--show-toplevel"])
            .ok()
            .map(|root| PathBuf::from(root.trim())),
        env::home_dir(),
    ]
    .into_iter()
    .flatten()
    .map(|dir| dir.join(".rexomp"))
    .find(|path| path.is_file())
    .map_or(Ok(false), |path| {
        dotenvy::from_path(path).map(|()| true).map_err(Into::into)
    })
}
