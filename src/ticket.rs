use crate::config::{Finish, Notion, Workflow};
use crate::{Result, git, notion, prompt};
use serde_json::{Map, Value, json};

pub struct Plan {
    id: String,
    title: String,
    properties: Map<String, Value>,
}

impl Plan {
    pub fn question(&self) -> String {
        format!("Set {} on \"{}\"?", describe(&self.properties), self.title)
    }
}

struct Ticket {
    id: String,
    url: String,
    title: String,
    page: Value,
}

fn token(notion: &Notion) -> Result<&str> {
    notion
        .token
        .as_deref()
        .ok_or_else(|| "No Notion token in the Rexomp config".into())
}

fn page_id(url: &str) -> Option<String> {
    let segment = url
        .split(['?', '#'])
        .next()?
        .rsplit('/')
        .next()?
        .replace('-', "");
    let id = segment.get(segment.len().checked_sub(32)?..)?;
    id.chars()
        .all(|character| character.is_ascii_hexdigit())
        .then(|| id.to_owned())
}

fn plain(texts: &Value) -> String {
    texts
        .as_array()
        .map(|texts| {
            texts
                .iter()
                .filter_map(|text| text["plain_text"].as_str())
                .collect()
        })
        .unwrap_or_default()
}

fn title(page: &Value) -> String {
    page["properties"]
        .as_object()
        .and_then(|properties| {
            properties
                .values()
                .find(|property| property["type"] == "title")
        })
        .map(|property| plain(&property["title"]))
        .unwrap_or_default()
}

fn is_empty(property: &Value) -> bool {
    let Some(kind) = property["type"].as_str() else {
        return true;
    };
    match &property[kind] {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) if kind == "title" || kind == "rich_text" => {
            plain(&property[kind]).trim().is_empty() || items.is_empty()
        }
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

fn option(property: &Value) -> Option<&str> {
    property[property["type"].as_str()?]["name"].as_str()
}

fn describe(properties: &Map<String, Value>) -> String {
    properties
        .iter()
        .map(|(name, value)| {
            let shown = ["select", "status"]
                .iter()
                .find_map(|kind| value[kind]["name"].as_str().map(str::to_owned))
                .unwrap_or_else(|| value.to_string());
            format!("{name} to {shown}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn load(notion: &Notion, url: &str) -> Result<Ticket> {
    let id = page_id(url).ok_or_else(|| format!("No Notion page id in {url}"))?;
    let page = notion::page(token(notion)?, &id)?;
    Ok(Ticket {
        title: title(&page),
        url: url.to_owned(),
        id,
        page,
    })
}

fn current_url() -> Result<String> {
    let branch = git::status()?.branch;
    git::branch_config(&branch, git::TICKET).ok_or_else(|| {
        format!(
            "Branch {branch} has no ticket (git config branch.{branch}.{})",
            git::TICKET
        )
        .into()
    })
}

fn current_id() -> Result<(String, String)> {
    let url = current_url()?;
    let id = page_id(&url).ok_or_else(|| format!("No Notion page id in {url}"))?;
    Ok((id, url))
}

fn current(notion: &Notion) -> Result<Ticket> {
    load(notion, &current_url()?)
}

fn workflow<'a>(notion: &'a Notion, ticket: &Ticket) -> Option<&'a Workflow> {
    let database = ticket.page["parent"]["database_id"]
        .as_str()?
        .replace('-', "");
    notion
        .sources
        .iter()
        .find(|source| source.database.replace('-', "") == database)?
        .workflow
        .iter()
        .find(|rule| {
            rule.title_contains
                .as_deref()
                .is_none_or(|needle| ticket.title.contains(needle))
        })
}

fn finish_rule<'a>(notion: &'a Notion, ticket: &Ticket) -> Result<&'a Finish> {
    workflow(notion, ticket)
        .and_then(|rule| rule.on_finish.as_ref())
        .ok_or_else(|| format!("No finish workflow applies to \"{}\"", ticket.title).into())
}

fn object(value: Option<&Value>) -> Map<String, Value> {
    value
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub fn start_plan(notion: &Notion, url: &str) -> Result<Option<Plan>> {
    let ticket = load(notion, url)?;
    let properties = object(
        workflow(notion, &ticket)
            .and_then(|rule| rule.on_start.as_ref())
            .and_then(|start| start.set.as_ref()),
    );
    Ok((!properties.is_empty()).then_some(Plan {
        id: ticket.id,
        title: ticket.title,
        properties,
    }))
}

pub fn apply(notion: &Notion, plan: &Plan) -> Result<String> {
    notion::update(
        token(notion)?,
        &plan.id,
        &Value::Object(plan.properties.clone()),
    )?;
    Ok(format!(
        "Set {} on \"{}\"",
        describe(&plan.properties),
        plan.title
    ))
}

fn confirm_and_apply(notion: &Notion, plan: &Plan, yes: bool) -> Result<()> {
    if prompt::approve(&plan.question(), yes)? {
        println!("{}", apply(notion, plan)?);
    } else {
        println!("Nothing written.");
    }
    Ok(())
}

pub fn show(notion: &Notion) -> Result<()> {
    let ticket = current(notion)?;
    let finish = workflow(notion, &ticket).and_then(|rule| rule.on_finish.as_ref());
    let schema = ticket.page["parent"]["database_id"]
        .as_str()
        .map(|database| notion::schema(token(notion)?, database))
        .transpose()?
        .unwrap_or(Value::Null);
    let workflow = finish.map(|finish| {
        let options: Map<String, Value> = finish
            .require
            .iter()
            .filter_map(|name| {
                let property = &schema["properties"][name];
                let kind = property["type"].as_str()?;
                let names: Vec<Value> = property[kind]["options"]
                    .as_array()?
                    .iter()
                    .filter_map(|option| option["name"].as_str().map(Value::from))
                    .collect();
                Some((name.clone(), Value::Array(names)))
            })
            .collect();
        json!({
            "require": finish.require,
            "empty": finish
                .require
                .iter()
                .filter(|name| is_empty(&ticket.page["properties"][name.as_str()]))
                .collect::<Vec<_>>(),
            "options": options,
            "guide": finish.guide,
            "comment_unless": finish.comment_unless,
            "set_by": finish.set_by.as_ref().map(|set_by| json!({
                "property": set_by.property,
                "values": set_by.values,
            })),
        })
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "url": ticket.url,
            "title": ticket.title,
            "properties": ticket.page["properties"],
            "finish": workflow,
        }))?
    );
    Ok(())
}

pub fn set(notion: &Notion, property: &str, value: &str, yes: bool) -> Result<()> {
    let (id, url) = current_id()?;
    let value: Value =
        serde_json::from_str(value).map_err(|error| format!("Invalid JSON value: {error}"))?;
    confirm_and_apply(
        notion,
        &Plan {
            id,
            title: url,
            properties: Map::from_iter([(property.to_owned(), value)]),
        },
        yes,
    )
}

pub fn finish(notion: &Notion, yes: bool) -> Result<()> {
    let ticket = current(notion)?;
    let finish = finish_rule(notion, &ticket)?;
    let empty: Vec<&String> = finish
        .require
        .iter()
        .filter(|name| is_empty(&ticket.page["properties"][name.as_str()]))
        .collect();
    if !empty.is_empty() {
        return Err(format!(
            "Fill these properties first: {}",
            empty
                .iter()
                .map(|name| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
        .into());
    }
    let properties: Map<String, Value> = object(finish.set.as_ref())
        .into_iter()
        .chain(object(finish.set_by.as_ref().and_then(|set_by| {
            set_by.values.get(option(
                &ticket.page["properties"][set_by.property.as_str()],
            )?)
        })))
        .collect();
    if properties.is_empty() {
        println!("Every required property is filled; nothing to set.");
    } else {
        confirm_and_apply(
            notion,
            &Plan {
                id: ticket.id.clone(),
                title: ticket.title.clone(),
                properties: properties.clone(),
            },
            yes,
        )?;
    }
    let names: Vec<&str> = properties
        .values()
        .filter_map(|value| {
            ["select", "status"]
                .iter()
                .find_map(|kind| value[kind]["name"].as_str())
        })
        .collect();
    if !finish.comment_unless.is_empty()
        && !names
            .iter()
            .any(|name| finish.comment_unless.iter().any(|keep| keep == name))
    {
        println!(
            "This outcome needs a comment on the ticket: run `rexomp ticket comment \"<text>\"`."
        );
    }
    Ok(())
}

pub fn comment(notion: &Notion, text: &str, yes: bool) -> Result<()> {
    let (id, url) = current_id()?;
    if prompt::approve(&format!("Post this comment on {url}?\n{text}"), yes)? {
        notion::comment(token(notion)?, &id, text)?;
        println!("Comment posted on {url}");
    } else {
        println!("Nothing written.");
    }
    Ok(())
}
