use crate::config::{self, Config, Notion, Source};
use crate::{Result, notion};
use std::env;
use std::io::{self, Write};
use std::iter;

const TOKEN_HINT: &str = "secret of an internal integration created at https://www.notion.so/profile/integrations (https://developers.notion.com/docs/create-a-notion-integration)";

const DATABASE_HINT: &str = "Yours is missing? Connect the integration to the source database: on a linked view, ... > Source to open it, then ... > Connections > your integration (https://developers.notion.com/reference/retrieve-a-database).";

const USER_HINT: &str = "On an error, enable \"Read user information\" in the integration's Capabilities, or paste your user id (https://developers.notion.com/reference/get-users).";

const PROPERTY_HINT: &str = "The people column that holds you on your tickets.";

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

fn source(token: &str, user: &str, number: usize) -> Result<Source> {
    let database = answered(|| {
        pick(
            &format!("Database {number}"),
            notion::databases(token),
            DATABASE_HINT,
            "empty to list again",
        )
    })?;
    let property = answered(|| {
        pick(
            &format!("People column of database {number}"),
            notion::people_properties(token, &database),
            PROPERTY_HINT,
            "empty to list again",
        )
    })?;
    Ok(Source {
        database,
        filter: notion::people_filter(&property, user),
    })
}

fn sources(token: &str, user: &str, number: usize) -> Result<Vec<Source>> {
    let first = source(token, user, number)?;
    if ask("Add another database? [y/N] ")?
        .to_lowercase()
        .starts_with('y')
    {
        return Ok(iter::once(first)
            .chain(sources(token, user, number + 1)?)
            .collect());
    }
    Ok(vec![first])
}

fn manual() -> Result<()> {
    let token = ask(&format!("Notion token\n  {TOKEN_HINT}\n> "))?;
    let user = answered(|| {
        pick(
            "Your Notion user",
            notion::people(&token),
            USER_HINT,
            "empty to list again",
        )
    })?;
    let sources = sources(&token, &user, 1)?;
    let path = config::write(&Config {
        notion: Some(Notion {
            token: Some(token),
            sources,
        }),
        worktree: None,
        editor: None,
        persona: None,
        projects: Default::default(),
    })?;
    println!("Wrote {}", path.display());
    Ok(())
}

pub fn run() -> Result<bool> {
    if [env::current_dir().ok(), env::home_dir()]
        .into_iter()
        .flatten()
        .any(|dir| dir.join(".rexomp").is_file())
    {
        println!(
            "Found an old .rexomp; settings now live in ~/.config/rexomp/config.toml. Run \"rexomp setup\" to migrate."
        );
    }
    match ask("No Rexomp config found. [A]gent setup (recommended), [m]anual, [s]kip? ")?
        .to_lowercase()
        .as_str()
    {
        "" | "a" => Ok(true),
        "m" => manual().map(|()| false),
        _ => Ok(false),
    }
}
