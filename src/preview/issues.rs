use super::{LinkedPrs, Row};
use crate::config::{self, Github, Notion};
use crate::git;
use crate::github::{self, Pr};
use crate::issue::{Issue, PanelSource};
use crate::notion;
use std::iter;
use std::time::{Duration, Instant};

const NO_TICKETS: &str = "No open tickets";

fn section(heading: String, items: crate::Result<Vec<Row>>, empty: &'static str) -> Vec<Row> {
    iter::once(Row::Heading(heading))
        .chain(items.map_or_else(
            |error| vec![Row::Error(error.to_string())],
            |items| {
                if items.is_empty() {
                    vec![Row::Empty(empty.to_owned())]
                } else {
                    items
                }
            },
        ))
        .collect()
}

fn get_linked_pr(linked: &LinkedPrs, selector: &str) -> Option<Pr> {
    let lifetime = Duration::from_secs(config::tuning().preview.pr_cache_seconds);
    let cached = linked.lock().ok().and_then(|prs| {
        prs.get(selector)
            .filter(|(checked, _)| checked.elapsed() < lifetime)
            .map(|(_, pr)| pr.clone())
    });
    if let Some(pr) = cached {
        return pr;
    }
    let pr = github::pr(selector);
    if let Ok(mut prs) = linked.lock() {
        prs.insert(selector.to_owned(), (Instant::now(), pr.clone()));
    }
    pr
}

fn find_linked_pr(ticket: &Issue, branches: &[(String, String)], linked: &LinkedPrs) -> Option<Pr> {
    branches
        .iter()
        .find(|(url, _)| *url == ticket.url)
        .and_then(|(_, branch)| get_linked_pr(linked, branch))
}

fn notion_rows(notion: Option<&Notion>, titles: &[String], linked: &LinkedPrs) -> Vec<Row> {
    if notion.is_some_and(Notion::is_off) {
        return vec![Row::Heading("Notion is off for this project.".to_owned())];
    }
    notion.map_or_else(
        || {
            vec![Row::Error(format!(
                "No Notion settings: run `rexomp setup`, or add a [notion] section to {}.",
                config::path().map_or_else(
                    |_| "your config".to_owned(),
                    |path| path.display().to_string()
                )
            ))]
        },
        |notion| {
            let branches = git::get_ticket_branches();
            notion::get_boards(notion, titles)
                .iter()
                .flat_map(|board| {
                    section(
                        board.get_heading(),
                        board.list().map(|tickets| {
                            tickets
                                .into_iter()
                                .map(|ticket| {
                                    let pr = find_linked_pr(&ticket, &branches, linked);
                                    Row::Issue(ticket, pr)
                                })
                                .collect()
                        }),
                        NO_TICKETS,
                    )
                })
                .collect()
        },
    )
}

pub(super) fn rows(
    notion: Option<&Notion>,
    github: Option<&Github>,
    titles: &[String],
    linked: &LinkedPrs,
) -> Vec<Row> {
    let notion_hidden = github.is_some() && notion.is_none_or(Notion::is_off);
    let notion_section = if notion_hidden {
        Vec::new()
    } else {
        notion_rows(notion, titles, linked)
    };
    let repo = github
        .map(|github| github.repo.clone())
        .or_else(git::get_github_repo);
    let requests = repo.as_deref().map(github::ReviewRequests);
    notion_section
        .into_iter()
        .chain(github.into_iter().flat_map(|github| {
            let issues = github::Issues(&github.repo);
            section(
                issues.get_heading(),
                issues.list().map(|found| {
                    found
                        .into_iter()
                        .map(|(issue, selector)| {
                            let pr = selector.and_then(|selector| get_linked_pr(linked, &selector));
                            Row::Issue(issue, pr)
                        })
                        .collect()
                }),
                NO_TICKETS,
            )
        }))
        .chain(requests.iter().flat_map(|requests| {
            requests.list().ok().into_iter().flat_map(move |found| {
                section(
                    requests.get_heading(),
                    Ok(found.into_iter().map(Row::Review).collect()),
                    "No review requests",
                )
            })
        }))
        .collect()
}
