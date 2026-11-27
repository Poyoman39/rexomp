use crate::Result;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::env;

const VARIABLES: [&str; 3] = [
    "REXOMP_NOTION_TOKEN",
    "REXOMP_NOTION_DATABASE",
    "REXOMP_NOTION_USER",
];

#[derive(Deserialize)]
struct Query {
    results: Vec<Page>,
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
struct Failure {
    message: String,
}

pub fn tickets() -> Result<Vec<String>> {
    let missing: Vec<&str> = VARIABLES
        .into_iter()
        .filter(|name| env::var(name).is_err())
        .collect();
    if !missing.is_empty() {
        return Err(format!("Set {} to see your tickets.", missing.join(", ")).into());
    }
    let [token, database, user] = VARIABLES.map(|name| env::var(name).unwrap_or_default());
    let assignee = env::var("REXOMP_NOTION_ASSIGNEE").unwrap_or_else(|_| "Assignee".to_owned());
    let response = reqwest::blocking::Client::new()
        .post(format!(
            "https://api.notion.com/v1/databases/{database}/query"
        ))
        .bearer_auth(token)
        .header("Notion-Version", "2022-06-28")
        .json(&json!({ "filter": { "property": assignee, "people": { "contains": user } } }))
        .send()?;
    if !response.status().is_success() {
        return Err(response.json::<Failure>()?.message.into());
    }
    Ok(response
        .json::<Query>()?
        .results
        .into_iter()
        .map(|page| {
            page.properties
                .into_values()
                .find(|property| !property.title.is_empty())
                .map_or_else(
                    || "Untitled".to_owned(),
                    |property| {
                        property
                            .title
                            .into_iter()
                            .map(|text| text.plain_text)
                            .collect()
                    },
                )
        })
        .collect())
}
