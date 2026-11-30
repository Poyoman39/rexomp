use crate::{Result, run};
use std::env;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

const FIELDS: [(&str, &str); 4] = [
    (
        "REXOMP_NOTION_TOKEN",
        "secret of an internal integration created at https://www.notion.so/profile/integrations (https://developers.notion.com/docs/create-a-notion-integration); share the database with it via its ... menu > Connections",
    ),
    (
        "REXOMP_NOTION_DATABASE",
        "32-character id in the database URL, notion.so/<workspace>/<DATABASE_ID>?v=... (https://developers.notion.com/reference/retrieve-a-database)",
    ),
    (
        "REXOMP_NOTION_USER",
        "your user id: the id of your entry in GET /v1/users (https://developers.notion.com/reference/get-users); needs the integration's \"Read user information\" capability",
    ),
    (
        "REXOMP_NOTION_ASSIGNEE",
        "name of the database's people column, empty for Assignee",
    ),
];

fn ask(question: &str) -> Result<String> {
    print!("{question}");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(answer.trim().to_owned())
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
    let lines = FIELDS
        .into_iter()
        .map(|(name, hint)| ask(&format!("{name}\n  {hint}\n> ")).map(|value| (name, value)))
        .collect::<Result<Vec<_>>>()?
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
