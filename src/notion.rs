use crate::Result;
use reqwest::blocking::{Client, RequestBuilder};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::env;

const API: &str = "https://api.notion.com/v1";

const HINT: &str = "Set REXOMP_NOTION_TOKEN, REXOMP_NOTION_1_DATABASE and REXOMP_NOTION_1_FILTER to see your tickets.";

pub struct Notion {
    token: String,
    sources: Vec<Source>,
}

struct Source {
    title: String,
    database: String,
    filter: Value,
}

#[derive(Deserialize)]
struct List<T> {
    results: Vec<T>,
}

#[derive(Deserialize)]
struct Page {
    properties: HashMap<String, Property>,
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

pub fn load() -> Result<Notion> {
    let token = env::var("REXOMP_NOTION_TOKEN").map_err(|_| HINT)?;
    let sources = (1..)
        .map_while(|number| {
            env::var(format!("REXOMP_NOTION_{number}_DATABASE"))
                .ok()
                .map(|database| (number, database))
        })
        .map(|(number, database)| {
            let name = format!("REXOMP_NOTION_{number}_FILTER");
            let filter =
                serde_json::from_str(&env::var(&name).map_err(|_| format!("{name} is not set"))?)
                    .map_err(|error| format!("{name}: {error}"))?;
            Ok(Source {
                title: call::<Database>(
                    Client::new().get(format!("{API}/databases/{database}")),
                    &token,
                )
                .map_or_else(|_| database.clone(), |found| plain(found.title)),
                database,
                filter,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if sources.is_empty() {
        return Err(HINT.into());
    }
    Ok(Notion { token, sources })
}

impl Notion {
    pub fn tickets(&self) -> Vec<(&str, Result<Vec<String>>)> {
        self.sources
            .iter()
            .map(|source| (source.title.as_str(), query(&self.token, source)))
            .collect()
    }
}

fn query(token: &str, source: &Source) -> Result<Vec<String>> {
    Ok(call::<List<Page>>(
        Client::new()
            .post(format!("{API}/databases/{}/query", source.database))
            .json(&json!({ "filter": source.filter })),
        token,
    )?
    .results
    .into_iter()
    .map(|page| {
        page.properties
            .into_values()
            .find(|property| !property.title.is_empty())
            .map_or_else(|| "Untitled".to_owned(), |property| plain(property.title))
    })
    .collect())
}

pub fn people_filter(property: &str, user: &str) -> String {
    json!({ "property": property, "people": { "contains": user } }).to_string()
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
