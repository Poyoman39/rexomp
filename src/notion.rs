use crate::Result;
use crate::config::{Notion, Source};
use reqwest::StatusCode;
use reqwest::blocking::{Client, RequestBuilder};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

const API: &str = "https://api.notion.com/v1";

#[derive(Deserialize)]
struct List<T> {
    results: Vec<T>,
}

#[derive(Deserialize)]
struct Page {
    id: String,
    url: String,
    properties: HashMap<String, Property>,
}

#[derive(Clone)]
pub struct Ticket {
    pub id: String,
    pub title: String,
    pub url: String,
}

#[derive(Deserialize)]
struct Property {
    #[serde(default)]
    title: Vec<Text>,
}

#[derive(Deserialize)]
struct Text {
    plain_text: String,
}

#[derive(Deserialize)]
struct Database {
    id: String,
    #[serde(default)]
    title: Vec<Text>,
}

#[derive(Deserialize)]
struct User {
    id: String,
    name: Option<String>,
    person: Option<Person>,
}

#[derive(Deserialize)]
struct Person {
    email: Option<String>,
}

#[derive(Deserialize)]
struct Schema {
    properties: BTreeMap<String, Column>,
}

#[derive(Deserialize)]
struct Column {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct Failure {
    message: String,
}

fn plain(texts: Vec<Text>) -> String {
    texts.into_iter().map(|text| text.plain_text).collect()
}

fn call<T: DeserializeOwned>(request: RequestBuilder, token: &str) -> Result<T> {
    let response = request
        .bearer_auth(token)
        .header("Notion-Version", "2022-06-28")
        .send()?;
    if !response.status().is_success() {
        return Err(response.json::<Failure>()?.message.into());
    }
    Ok(response.json()?)
}

fn write(request: RequestBuilder, token: &str, capability: &str) -> Result<()> {
    let response = request
        .bearer_auth(token)
        .header("Notion-Version", "2022-06-28")
        .send()?;
    if response.status() == StatusCode::FORBIDDEN {
        return Err(format!(
            "Notion refused the write: give the integration the \"{capability}\" capability at https://www.notion.so/profile/integrations ({})",
            response.json::<Failure>()?.message
        )
        .into());
    }
    if !response.status().is_success() {
        return Err(response.json::<Failure>()?.message.into());
    }
    Ok(())
}

pub fn page(token: &str, id: &str) -> Result<Value> {
    call(Client::new().get(format!("{API}/pages/{id}")), token)
}

pub fn schema(token: &str, database: &str) -> Result<Value> {
    call(
        Client::new().get(format!("{API}/databases/{database}")),
        token,
    )
}

pub fn update(token: &str, id: &str, properties: &Value) -> Result<()> {
    write(
        Client::new()
            .patch(format!("{API}/pages/{id}"))
            .json(&json!({ "properties": properties })),
        token,
        "Update content",
    )
}

pub fn comment(token: &str, id: &str, text: &str) -> Result<()> {
    write(
        Client::new().post(format!("{API}/comments")).json(&json!({
            "parent": { "page_id": id },
            "rich_text": [{ "text": { "content": text } }],
        })),
        token,
        "Insert comments",
    )
}

#[cfg(debug_assertions)]
fn fake() -> Option<Vec<(String, Vec<Ticket>)>> {
    let spec = std::env::var("REXOMP_NOTION_FAKE").ok()?;
    Some(
        spec.split(';')
            .filter_map(|source| {
                let (title, tickets) = source.split_once(':')?;
                let tickets = tickets
                    .split('|')
                    .enumerate()
                    .map(|(index, ticket)| Ticket {
                        id: format!("{title}-{index}"),
                        title: ticket.to_owned(),
                        url: "https://example.com".to_owned(),
                    })
                    .collect();
                Some((title.to_owned(), tickets))
            })
            .collect(),
    )
}

#[cfg(not(debug_assertions))]
fn fake() -> Option<Vec<(String, Vec<Ticket>)>> {
    None
}

pub fn titles(notion: &Notion) -> Vec<String> {
    if let Some(sources) = fake() {
        return sources.into_iter().map(|(title, _)| title).collect();
    }
    notion
        .sources
        .iter()
        .map(|source| {
            call::<Database>(
                Client::new().get(format!("{API}/databases/{}", source.database)),
                notion.token.as_deref().unwrap_or_default(),
            )
            .map_or_else(|_| source.database.clone(), |found| plain(found.title))
        })
        .collect()
}

pub fn tickets(notion: &Notion) -> Vec<Result<Vec<Ticket>>> {
    if let Some(sources) = fake() {
        return sources
            .into_iter()
            .map(|(_, tickets)| Ok(tickets))
            .collect();
    }
    notion
        .sources
        .iter()
        .map(|source| query(notion.token.as_deref().unwrap_or_default(), source))
        .collect()
}

fn query(token: &str, source: &Source) -> Result<Vec<Ticket>> {
    Ok(call::<List<Page>>(
        Client::new()
            .post(format!("{API}/databases/{}/query", source.database))
            .json(&json!({ "filter": source.filter })),
        token,
    )?
    .results
    .into_iter()
    .map(|page| Ticket {
        title: page
            .properties
            .into_values()
            .find(|property| !property.title.is_empty())
            .map_or_else(|| "Untitled".to_owned(), |property| plain(property.title)),
        id: page.id,
        url: page.url,
    })
    .collect())
}

pub fn people_filter(property: &str, user: &str) -> Value {
    json!({ "property": property, "people": { "contains": user } })
}

pub fn databases(token: &str) -> Result<Vec<(String, String)>> {
    Ok(call::<List<Database>>(
        Client::new()
            .post(format!("{API}/search"))
            .json(&json!({ "filter": { "property": "object", "value": "database" } })),
        token,
    )?
    .results
    .into_iter()
    .map(|database| {
        let title = plain(database.title);
        (database.id.clone(), format!("{title}  {}", database.id))
    })
    .collect())
}

pub fn people(token: &str) -> Result<Vec<(String, String)>> {
    Ok(
        call::<List<User>>(Client::new().get(format!("{API}/users")), token)?
            .results
            .into_iter()
            .filter_map(|user| {
                let email = user.person?.email.map(|email| format!(" <{email}>"));
                Some((
                    user.id,
                    format!(
                        "{}{}",
                        user.name.unwrap_or_default(),
                        email.unwrap_or_default()
                    ),
                ))
            })
            .collect(),
    )
}

pub fn people_properties(token: &str, database: &str) -> Result<Vec<(String, String)>> {
    Ok(call::<Schema>(
        Client::new().get(format!("{API}/databases/{database}")),
        token,
    )?
    .properties
    .into_iter()
    .filter(|(_, column)| column.kind == "people")
    .map(|(name, _)| (name.clone(), name))
    .collect())
}
