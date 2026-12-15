use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use rexomp_domain::trigger::{
    Action, DEFAULT_EVERY, Source, SpawnTemplates, Trigger, placeholders,
};
use toml::{Table, Value};
use toml_edit::DocumentMut;

use crate::history::Versioned;
use crate::migrate::stamped;

const KEYS: [&str; 8] = [
    "v", "source", "command", "every", "action", "brief", "title", "type",
];
const SPAWN_KEYS: [&str; 3] = ["brief", "title", "type"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Defined {
    pub trigger: Trigger,
    pub file: PathBuf,
    pub layer: Layer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    User,
    Project,
    Temp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerError {
    pub id: String,
    pub file: PathBuf,
    pub message: String,
}

impl fmt::Display for TriggerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file.display(), self.message)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    pub triggers: Vec<Defined>,
    pub errors: Vec<TriggerError>,
}

pub struct TriggerFiles {
    user: PathBuf,
    project: PathBuf,
    temp: PathBuf,
}

impl TriggerFiles {
    pub fn new(config_dir: &Path, project: &str) -> TriggerFiles {
        let user = config_dir.join("triggers");
        let project = user.join("projects").join(project);
        TriggerFiles {
            temp: project.join("temp"),
            project,
            user,
        }
    }

    pub fn root(&self) -> &Path {
        &self.user
    }

    fn dir(&self, layer: Layer) -> &Path {
        match layer {
            Layer::User => &self.user,
            Layer::Project => &self.project,
            Layer::Temp => &self.temp,
        }
    }

    pub fn file(&self, id: &str, layer: Layer) -> PathBuf {
        self.dir(layer).join(format!("{id}.toml"))
    }

    pub fn clear_temp(&self) -> std::io::Result<Vec<String>> {
        let ids: Vec<String> = toml_files(&self.temp)
            .filter_map(|file| Some(file.file_stem()?.to_str()?.to_owned()))
            .collect();
        match std::fs::remove_dir_all(&self.temp) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(ids),
            cleared => cleared.map(|()| ids),
        }
    }

    pub fn load(&self) -> Loaded {
        let files: BTreeMap<String, (PathBuf, Layer)> = [Layer::User, Layer::Project, Layer::Temp]
            .into_iter()
            .flat_map(|layer| toml_files(self.dir(layer)).map(move |file| (file, layer)))
            .filter_map(|(file, layer)| {
                Some((file.file_stem()?.to_str()?.to_owned(), (file, layer)))
            })
            .collect();
        let (triggers, errors): (Vec<_>, Vec<_>) = files
            .into_iter()
            .map(|(id, (file, layer))| {
                std::fs::read_to_string(&file)
                    .map_err(|error| error.to_string())
                    .and_then(|text| parse(&id, &text))
                    .map(|trigger| Defined {
                        trigger,
                        file: file.clone(),
                        layer,
                    })
                    .map_err(|message| TriggerError { id, file, message })
            })
            .partition(Result::is_ok);
        Loaded {
            triggers: triggers.into_iter().filter_map(Result::ok).collect(),
            errors: errors.into_iter().filter_map(Result::err).collect(),
        }
    }

    pub fn set(&self, id: &str, text: &str, layer: Layer) -> Result<PathBuf, String> {
        let doc = text
            .parse::<DocumentMut>()
            .map_err(|error| format!("invalid TOML: {}", error.message().trim()))?;
        let text = stamped(doc).to_string();
        parse(id, &text)?;
        let file = self.file(id, layer);
        Versioned::new(&file)
            .write(&text, false)
            .map_err(|error| format!("{}: {error}", file.display()))?;
        Ok(file)
    }

    pub fn remove(&self, id: &str, layer: Layer) -> Result<Option<PathBuf>, String> {
        check_id(id)?;
        let file = self.file(id, layer);
        Versioned::new(&file)
            .remove()
            .map(|removed| removed.then_some(file.clone()))
            .map_err(|error| format!("{}: {error}", file.display()))
    }
}

fn toml_files(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "toml"))
}

pub fn parse(id: &str, text: &str) -> Result<Trigger, String> {
    check_id(id)?;
    let table = text
        .parse::<Table>()
        .map_err(|error| format!("invalid TOML: {}", error.message().trim()))?;
    if let Some(key) = table.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Err(format!(
            "unknown key `{key}` (expected {})",
            KEYS.join(", ")
        ));
    }
    text_of(&table, "v")?;
    let names = || {
        Source::ALL
            .iter()
            .map(|source| source.name())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let source = text_of(&table, "source")?
        .ok_or_else(|| format!("`source` is missing (one of {})", names()))
        .and_then(|name| {
            Source::parse(&name)
                .ok_or_else(|| format!("unknown source {name:?} (one of {})", names()))
        })?;
    let command = match (source, text_of(&table, "command")?) {
        (Source::Command, command) => Some(
            command
                .filter(|command| !command.trim().is_empty())
                .ok_or_else(|| format!("{} needs a `command`", source.name()))?,
        ),
        (_, Some(_)) => {
            return Err(format!(
                "`command` is only for source = \"{}\"",
                Source::Command.name()
            ));
        }
        (_, None) => None,
    };
    let every = text_of(&table, "every")?
        .map(|every| {
            rexomp_domain::duration::parse(&every)
                .filter(|duration| !duration.is_zero())
                .ok_or_else(|| format!("every: {every:?} is not a duration (30s, 2m, 1h)"))
        })
        .transpose()?
        .unwrap_or(DEFAULT_EVERY);
    let action = match text_of(&table, "action")?.as_deref().unwrap_or("notify") {
        "notify" => to_notify(&table),
        "spawn" if source == Source::GithubPrStatus => Err(format!(
            "action: {} only notifies the master; use action = \"notify\"",
            source.name()
        )),
        "spawn" => to_spawn(&table, source),
        other => Err(format!("action: {other:?} is not notify or spawn")),
    }?;
    Ok(Trigger {
        id: id.to_owned(),
        source,
        command,
        every,
        action,
    })
}

fn to_notify(table: &Table) -> Result<Action, String> {
    match SPAWN_KEYS.iter().find(|key| table.contains_key(**key)) {
        Some(key) => Err(format!("`{key}` needs action = \"spawn\"")),
        None => Ok(Action::Notify),
    }
}

fn to_spawn(table: &Table, source: Source) -> Result<Action, String> {
    let brief = text_of(table, "brief")?.ok_or("action = \"spawn\" needs a `brief` template")?;
    let title = text_of(table, "title")?;
    let kind = text_of(table, "type")?;
    let templates = [
        ("brief", Some(&brief)),
        ("title", title.as_ref()),
        ("type", kind.as_ref()),
    ];
    let unknown = templates.iter().find_map(|(key, template)| {
        template
            .and_then(|template| {
                placeholders(template).find(|name| !source.fields().contains(name))
            })
            .map(|name| (key, name.to_owned()))
    });
    match unknown {
        Some((key, name)) => Err(format!(
            "{key}: unknown field {{{name}}} (fields of {}: {})",
            source.name(),
            source.fields().join(", ")
        )),
        None => Ok(Action::Spawn(SpawnTemplates { brief, title, kind })),
    }
}

fn text_of(table: &Table, key: &str) -> Result<Option<String>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("`{key}` must be a string")),
    }
}

fn check_id(id: &str) -> Result<(), String> {
    if is_id(id) {
        Ok(())
    } else {
        Err(format!(
            "trigger id {id:?}: use lowercase letters, digits, `-` and `_`"
        ))
    }
}

fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rexomp_domain::trigger::{Action, Source, SpawnTemplates};

    use super::{Layer, TriggerFiles, parse};
    use crate::version::current;

    const SPAWN: &str = r#"
source = "builtin:github.pr_review"
every = "5m"
action = "spawn"
brief = "fix the comments on PR #{number}"
title = "Address review on PR #{number}"
type = "Fix"
"#;

    #[test]
    fn a_spawn_trigger_parses_with_its_templates() {
        let trigger = parse("pr-comments", SPAWN).unwrap();
        assert_eq!(trigger.source, Source::GithubPrReview);
        assert_eq!(trigger.every, Duration::from_secs(300));
        assert_eq!(
            trigger.action,
            Action::Spawn(SpawnTemplates {
                brief: "fix the comments on PR #{number}".to_owned(),
                title: Some("Address review on PR #{number}".to_owned()),
                kind: Some("Fix".to_owned()),
            })
        );
        let notify = parse(
            "tickets",
            "v = \"1.5\"\nsource = \"builtin:notion.assigned\"",
        )
        .unwrap();
        assert_eq!(
            (notify.action, notify.every),
            (Action::Notify, Duration::from_secs(120))
        );
    }

    #[test]
    fn bad_definitions_say_what_is_wrong() {
        let error = |id: &str, text: &str| parse(id, text).unwrap_err();
        assert!(error("x", "").contains("`source` is missing"));
        assert!(error("x", "source = \"builtin:slack.mentions\"").contains("unknown source"));
        assert!(
            error("x", "source = \"builtin:notion.assigned\"\ncolor = 1")
                .contains("unknown key `color`")
        );
        assert!(
            error("x", "source = \"builtin:notion.assigned\"\nevery = \"0s\"")
                .contains("not a duration")
        );
        assert!(
            error("x", "source = \"builtin:notion.assigned\"\nbrief = \"b\"")
                .contains("needs action = \"spawn\"")
        );
        assert!(
            error(
                "x",
                "source = \"builtin:notion.assigned\"\naction = \"spawn\""
            )
            .contains("needs a `brief`")
        );
        assert!(
            error(
                "x",
                "source = \"builtin:notion.assigned\"\naction = \"spawn\"\nbrief = \"PR #{number}\""
            )
            .contains("unknown field {number}")
        );
        assert!(error("Bad Id", SPAWN).contains("trigger id"));
        assert!(
            error(
                "x",
                "source = \"builtin:github.pr_status\"\naction = \"spawn\"\nbrief = \"merge PR #{number}\""
            )
            .contains("only notifies the master")
        );
        assert_eq!(
            parse("ready", "source = \"builtin:github.pr_status\"")
                .unwrap()
                .action,
            Action::Notify
        );
        assert!(error("x", "source = \"builtin:command\"").contains("needs a `command`"));
        assert!(
            error("x", "source = \"builtin:command\"\ncommand = \" \"")
                .contains("needs a `command`")
        );
        assert!(
            error(
                "x",
                "source = \"builtin:notion.assigned\"\ncommand = \"ls\""
            )
            .contains("only for source = \"builtin:command\"")
        );
        assert_eq!(
            parse("x", "source = \"builtin:command\"\ncommand = \"ls\"")
                .unwrap()
                .command
                .as_deref(),
            Some("ls")
        );
    }

    #[test]
    fn the_project_layer_replaces_a_user_trigger_and_bad_files_are_reported() {
        let config = tempfile::tempdir().unwrap();
        let files = TriggerFiles::new(config.path(), "app");
        files
            .set(
                "reviews",
                "source = \"builtin:github.pr_review\"",
                Layer::User,
            )
            .unwrap();
        files
            .set(
                "tickets",
                "source = \"builtin:notion.assigned\"",
                Layer::User,
            )
            .unwrap();
        files
            .set(
                "reviews",
                "source = \"builtin:github.pr_review\"\nevery = \"10m\"",
                Layer::Project,
            )
            .unwrap();
        std::fs::write(files.file("broken", Layer::User), "source = 1").unwrap();
        let loaded = files.load();
        let ids: Vec<(&str, Duration)> = loaded
            .triggers
            .iter()
            .map(|defined| (defined.trigger.id.as_str(), defined.trigger.every))
            .collect();
        assert_eq!(
            ids,
            [
                ("reviews", Duration::from_secs(600)),
                ("tickets", Duration::from_secs(120))
            ]
        );
        assert_eq!(
            loaded.triggers[0].file,
            files.file("reviews", Layer::Project)
        );
        assert_eq!(loaded.errors.len(), 1);
        assert_eq!(loaded.errors[0].id, "broken");
        let written = std::fs::read_to_string(files.file("tickets", Layer::User)).unwrap();
        assert!(written.starts_with(&format!("v = \"{}\"", current())));
        assert!(files.set("bad", "source = \"nope\"", Layer::User).is_err());
        assert!(!files.file("bad", Layer::User).exists());
        assert_eq!(
            files.remove("tickets", Layer::User).unwrap(),
            Some(files.file("tickets", Layer::User))
        );
        assert_eq!(files.remove("tickets", Layer::User).unwrap(), None);
    }

    #[test]
    fn a_temporary_trigger_replaces_the_same_id_until_the_temp_layer_is_cleared() {
        let config = tempfile::tempdir().unwrap();
        let files = TriggerFiles::new(config.path(), "app");
        files
            .set(
                "reviews",
                "source = \"builtin:github.pr_review\"",
                Layer::Project,
            )
            .unwrap();
        files
            .set(
                "reviews",
                "source = \"builtin:command\"\ncommand = \"git status\"",
                Layer::Temp,
            )
            .unwrap();
        let layers = |files: &TriggerFiles| {
            files
                .load()
                .triggers
                .into_iter()
                .map(|defined| (defined.trigger.source, defined.layer))
                .collect::<Vec<_>>()
        };
        assert_eq!(layers(&files), [(Source::Command, Layer::Temp)]);
        assert_eq!(files.clear_temp().unwrap(), ["reviews"]);
        assert!(files.clear_temp().unwrap().is_empty());
        assert_eq!(layers(&files), [(Source::GithubPrReview, Layer::Project)]);
    }

    #[test]
    fn removing_an_id_that_leaves_the_triggers_dir_is_refused() {
        let config = tempfile::tempdir().unwrap();
        let files = TriggerFiles::new(config.path(), "app");
        let outside = config.path().join("config.toml");
        std::fs::write(&outside, "v = 1").unwrap();
        let error = files.remove("../config", Layer::User).unwrap_err();
        assert!(error.contains("trigger id"));
        assert!(outside.exists());
    }
}
