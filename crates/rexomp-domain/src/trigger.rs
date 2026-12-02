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
    match &trigger.action {
        Action::Notify => format!("trigger {} notify: {}", trigger.id, event.summary),
        Action::Spawn(spawn) => [
            Some(format!("trigger {} spawn: {}", trigger.id, event.summary)),
            spawn
                .kind
                .as_ref()
                .map(|kind| format!("type: {}", render(kind, &event.fields))),
            spawn
                .title
                .as_ref()
                .map(|title| format!("title: {}", render(title, &event.fields))),
            Some(format!("brief:\n{}", render(&spawn.brief, &event.fields))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n"),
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

    #[test]
    fn a_spawn_message_carries_the_rendered_brief_title_and_type() {
        let trigger = Trigger {
            id: "pr-comments".to_owned(),
            source: Source::GithubPrReview,
            every: DEFAULT_EVERY,
            action: Action::Spawn(SpawnTemplates {
                brief: "fix the comments on PR #{number}".to_owned(),
                title: Some("Address review on PR #{number}".to_owned()),
                kind: Some("Fix".to_owned()),
            }),
        };
        assert_eq!(
            message(&trigger, &event("a")),
            "trigger pr-comments spawn: event a\ntype: Fix\ntitle: Address review on PR #12\nbrief:\nfix the comments on PR #12"
        );
        let notify = Trigger {
            action: Action::Notify,
            ..trigger
        };
        assert_eq!(
            message(&notify, &event("a")),
            "trigger pr-comments notify: event a"
        );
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
