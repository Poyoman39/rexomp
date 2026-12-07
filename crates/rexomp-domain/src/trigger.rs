use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub const DEFAULT_EVERY: Duration = Duration::from_secs(120);
pub const SEEN_MAX: usize = 500;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    GithubPrReview,
    NotionAssigned,
}

struct SourceInfo {
    name: &'static str,
    fields: &'static [&'static str],
}

const GITHUB_PR_REVIEW: SourceInfo = SourceInfo {
    name: "builtin:github.pr_review",
    fields: &[
        "number", "title", "url", "pr_url", "author", "kind", "state", "body",
    ],
};

const NOTION_ASSIGNED: SourceInfo = SourceInfo {
    name: "builtin:notion.assigned",
    fields: &["id", "title", "url", "source"],
};

impl Source {
    pub const ALL: [Source; 2] = [Source::GithubPrReview, Source::NotionAssigned];

    fn info(self) -> &'static SourceInfo {
        match self {
            Source::GithubPrReview => &GITHUB_PR_REVIEW,
            Source::NotionAssigned => &NOTION_ASSIGNED,
        }
    }

    pub fn parse(name: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|source| source.name() == name)
    }

    pub fn name(self) -> &'static str {
        self.info().name
    }

    pub fn fields(self) -> &'static [&'static str] {
        self.info().fields
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SpawnTemplates {
    pub brief: String,
    pub title: Option<String>,
    pub kind: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Action {
    Notify,
    Spawn(SpawnTemplates),
}

impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Action::Notify => "notify",
            Action::Spawn(_) => "spawn",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Trigger {
    pub id: String,
    pub source: Source,
    pub every: Duration,
    pub action: Action,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Event {
    pub id: String,
    pub url: String,
    pub summary: String,
    pub fields: BTreeMap<String, String>,
}

pub fn placeholders(template: &str) -> impl Iterator<Item = &str> {
    template
        .split('{')
        .skip(1)
        .filter_map(|part| part.split_once('}').map(|(name, _)| name))
}

pub fn render(template: &str, fields: &BTreeMap<String, String>) -> String {
    template
        .split('{')
        .enumerate()
        .map(|(index, part)| match (index, part.split_once('}')) {
            (0, _) => part.to_owned(),
            (_, Some((name, rest))) => fields.get(name).map_or_else(
                || format!("{{{name}}}{rest}"),
                |value| format!("{value}{rest}"),
            ),
            (_, None) => format!("{{{part}"),
        })
        .collect()
}

pub fn sift(seen: Option<&[String]>, events: Vec<Event>) -> (Vec<Event>, Vec<String>) {
    let mut unique = BTreeSet::new();
    let events: Vec<Event> = events
        .into_iter()
        .filter(|event| unique.insert(event.id.clone()))
        .collect();
    let known: BTreeSet<&String> = seen.into_iter().flatten().collect();
    let kept: Vec<String> = events
        .iter()
        .map(|event| event.id.clone())
        .chain(
            seen.into_iter()
                .flatten()
                .filter(|id| !unique.contains(*id))
                .cloned(),
        )
        .take(SEEN_MAX)
        .collect();
    let fresh = seen.map_or_else(Vec::new, |_| {
        events
            .into_iter()
            .filter(|event| !known.contains(&event.id))
            .collect()
    });
    (fresh, kept)
}

pub fn message(trigger: &Trigger, event: &Event) -> String {
    format!("trigger {} notify: {}", trigger.id, event.summary)
}

fn to_kebab(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

pub fn build_slug(trigger: &Trigger, event: &Event, taken: impl Fn(&str) -> bool) -> String {
    let field = |name: &str| {
        event
            .fields
            .get(name)
            .map(String::as_str)
            .unwrap_or_default()
    };
    let base = Some(match trigger.source {
        Source::GithubPrReview => format!("review-pr-{}", to_kebab(field("number"))),
        Source::NotionAssigned => to_kebab(field("id")),
    })
    .filter(|base| !base.is_empty() && base != "review-pr-")
    .unwrap_or_else(|| trigger.id.clone());
    std::iter::once(base.clone())
        .chain((2..).map(|n| format!("{base}-{n}")))
        .find(|slug| !taken(slug))
        .unwrap_or(base)
}

pub fn build_brief(spawn: &SpawnTemplates, event: &Event) -> String {
    let brief = render(&spawn.brief, &event.fields);
    if event.url.is_empty() {
        brief
    } else {
        format!("{brief}\n\n{}", event.url)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn fields(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn event(id: &str) -> Event {
        Event {
            id: id.to_owned(),
            url: format!("https://x/{id}"),
            summary: format!("event {id}"),
            fields: fields(&[("number", "12"), ("title", "Fix login")]),
        }
    }

    fn ids(events: &[Event]) -> Vec<&str> {
        events.iter().map(|event| event.id.as_str()).collect()
    }

    #[test]
    fn templates_fill_known_fields_and_keep_the_rest() {
        let values = fields(&[("number", "12"), ("title", "Fix login")]);
        assert_eq!(
            render("fix the comments on PR #{number}: {title}", &values),
            "fix the comments on PR #12: Fix login"
        );
        assert_eq!(render("{missing} and {", &values), "{missing} and {");
        assert_eq!(render("plain", &values), "plain");
        assert_eq!(render("{number}", &values), "12");
        assert_eq!(placeholders("{a} x {b} {c").collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn the_first_run_records_every_event_and_posts_none() {
        let (fresh, seen) = sift(None, vec![event("a"), event("b"), event("a")]);
        assert!(fresh.is_empty());
        assert_eq!(seen, ["a", "b"]);
    }

    #[test]
    fn later_runs_post_only_unseen_events_once() {
        let seen = vec!["a".to_owned(), "gone".to_owned()];
        let (fresh, kept) = sift(Some(&seen), vec![event("a"), event("b")]);
        assert_eq!(ids(&fresh), ["b"]);
        assert_eq!(kept, ["a", "b", "gone"]);
        let (again, _) = sift(Some(&kept), vec![event("a"), event("b")]);
        assert!(again.is_empty());
    }

    #[test]
    fn seen_ids_are_capped_keeping_the_current_ones() {
        let old: Vec<String> = (0..SEEN_MAX).map(|n| format!("old{n}")).collect();
        let (_, kept) = sift(Some(&old), vec![event("new")]);
        assert_eq!(kept.len(), SEEN_MAX);
        assert_eq!(kept[0], "new");
    }

    fn build_trigger(source: Source) -> Trigger {
        Trigger {
            id: "pr-comments".to_owned(),
            source,
            every: DEFAULT_EVERY,
            action: Action::Notify,
        }
    }

    fn build_ticket(id: &str) -> Event {
        Event {
            fields: fields(&[("id", id)]),
            ..event("t")
        }
    }

    #[test]
    fn a_notify_message_names_the_trigger_and_the_event() {
        assert_eq!(
            message(&build_trigger(Source::GithubPrReview), &event("a")),
            "trigger pr-comments notify: event a"
        );
    }

    #[test]
    fn spawn_slugs_come_from_the_pr_number_or_the_kebab_cased_ticket_id() {
        let free = |_: &str| false;
        assert_eq!(
            build_slug(&build_trigger(Source::GithubPrReview), &event("a"), free),
            "review-pr-12"
        );
        assert_eq!(
            build_slug(
                &build_trigger(Source::NotionAssigned),
                &build_ticket("--LEM 42: Fix_login!--"),
                free
            ),
            "lem-42-fix-login"
        );
        assert_eq!(
            build_slug(
                &build_trigger(Source::NotionAssigned),
                &build_ticket("é!"),
                free
            ),
            "pr-comments"
        );
    }

    #[test]
    fn a_taken_slug_gets_the_first_free_numeric_suffix() {
        let taken = ["review-pr-12", "review-pr-12-2"];
        assert_eq!(
            build_slug(
                &build_trigger(Source::GithubPrReview),
                &event("a"),
                |slug| taken.contains(&slug)
            ),
            "review-pr-12-3"
        );
    }

    #[test]
    fn a_spawn_brief_is_the_rendered_template_then_the_event_url() {
        let spawn = SpawnTemplates {
            brief: "fix the comments on PR #{number}".to_owned(),
            title: None,
            kind: None,
        };
        assert_eq!(
            build_brief(&spawn, &event("a")),
            "fix the comments on PR #12\n\nhttps://x/a"
        );
        let no_url = Event {
            url: String::new(),
            ..event("a")
        };
        assert_eq!(build_brief(&spawn, &no_url), "fix the comments on PR #12");
    }

    #[test]
    fn sources_parse_by_name() {
        assert_eq!(
            Source::parse("builtin:github.pr_review"),
            Some(Source::GithubPrReview)
        );
        assert_eq!(Source::parse("builtin:slack.mentions"), None);
        assert!(Source::NotionAssigned.fields().contains(&"url"));
    }
}
