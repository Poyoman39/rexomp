//! Which agent a role runs (§14.9): `--agent`, else `agent.<role>`, else `agent.kind`, else the
//! first of omp and claude installed. One that was named is never replaced by another.

use std::cell::LazyCell;

use rexomp_agent::AgentKind;
use rexomp_agent::agent::AgentCommand;
use rexomp_agent::prompt::Role;
use rexomp_config::Config;

use crate::lifecycle::Failure;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AgentChoice {
    pub kind: AgentKind,
    pub source: AgentSource,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AgentSource {
    Flag,
    /// The config key: `agent.<role>` or `agent.kind`.
    Key(String),
    Automatic,
}

impl AgentChoice {
    pub const FLAG: &str = "--agent";

    /// The agent `role` runs, `flag` being the user's `--agent`. Refuses a named agent that is not
    /// installed, so call it before any side effect.
    pub fn resolve(
        config: &Config,
        role: &str,
        flag: Option<&str>,
    ) -> Result<AgentChoice, Failure> {
        Self::decide(config, role, flag, |kind| kind.agent().installed())?.if_installed()
    }

    /// The names of the agents `config` uses, installed or not: every role's, and those of the
    /// subagents agents may call.
    pub fn used(config: &Config) -> Vec<&'static str> {
        Self::used_with(config, |kind| kind.agent().installed())
    }

    fn used_with(config: &Config, installed: impl Fn(AgentKind) -> bool) -> Vec<&'static str> {
        let automatic = LazyCell::new(|| AgentKind::automatic(&installed));
        let roles =
            Role::CONFIGURED
                .into_iter()
                .filter_map(|role| match config.agent(role.name()) {
                    Some(setting) => AgentKind::parse(&setting.name).ok(),
                    None => Some(*automatic),
                });
        let subagents = config.subagents();
        let mut used: Vec<&str> = roles
            .chain(
                subagents
                    .enabled()
                    .filter_map(|(_, def)| AgentKind::parse(&def.agent).ok()),
            )
            .map(AgentKind::name)
            .collect();
        used.sort_unstable();
        used.dedup();
        used
    }

    /// Refuses a named agent that is not installed.
    pub fn if_installed(self) -> Result<AgentChoice, Failure> {
        match self
            .missing(|kind| AgentCommand::test_command().is_some() || kind.agent().installed())
        {
            Some(refusal) => Err(Failure::new(1, refusal)),
            None => Ok(self),
        }
    }

    fn decide(
        config: &Config,
        role: &str,
        flag: Option<&str>,
        installed: impl Fn(AgentKind) -> bool,
    ) -> Result<AgentChoice, Failure> {
        if let Some(name) = flag {
            let kind = AgentKind::parse(name)
                .map_err(|error| Failure::new(1, format!("`{}`: {error}", Self::FLAG)))?;
            return Ok(AgentChoice {
                kind,
                source: AgentSource::Flag,
            });
        }
        let Some(setting) = config.agent(role) else {
            return Ok(AgentChoice {
                kind: AgentKind::automatic(installed),
                source: AgentSource::Automatic,
            });
        };
        let kind = AgentKind::parse(&setting.name).map_err(|error| {
            let scope = if setting.project { " --project" } else { "" };
            Failure::new(
                1,
                format!(
                    "`{key}` ({}): {error}; pick omp, claude, codex or agy with `rexomp config set {key} <agent>{scope}`",
                    setting.origin,
                    key = setting.key,
                ),
            )
        })?;
        Ok(AgentChoice {
            kind,
            source: AgentSource::Key(setting.key),
        })
    }

    fn missing(&self, installed: impl Fn(AgentKind) -> bool) -> Option<String> {
        let source = match &self.source {
            AgentSource::Flag => Self::FLAG,
            AgentSource::Key(key) => key,
            AgentSource::Automatic => return None,
        };
        (!installed(self.kind)).then(|| {
            format!(
                "the agent {} is not installed (chosen by `{source}`): install it or choose another one",
                self.kind.name()
            )
        })
    }

    /// Hands a named agent over to the process that starts it, in a new tab or pane.
    pub fn args(&self) -> Vec<String> {
        match self.source {
            AgentSource::Automatic => Vec::new(),
            AgentSource::Flag | AgentSource::Key(_) => {
                vec![Self::FLAG.to_owned(), self.kind.name().to_owned()]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use rexomp_config::{Loader, Project, Sources};

    use super::*;

    fn load(home: &Path, global: &str, project: &str) -> Config {
        let rexomp = home.join("rexomp");
        std::fs::create_dir_all(rexomp.join("projects/demo")).unwrap();
        std::fs::write(rexomp.join("config.toml"), global).unwrap();
        std::fs::write(rexomp.join("projects/demo/config.toml"), project).unwrap();
        let sources = Sources {
            config_home: home.to_owned(),
            home: None,
            project: Some(Project {
                root: home.join("demo"),
                name: "demo".to_owned(),
            }),
            env: Vec::new(),
        };
        Loader::default()
            .load(&sources, Duration::from_secs(10))
            .config
    }

    fn decide(config: &Config, role: &str, flag: Option<&str>) -> (AgentKind, AgentSource) {
        let choice =
            AgentChoice::decide(config, role, flag, |kind| kind == AgentKind::Claude).unwrap();
        (choice.kind, choice.source)
    }

    #[test]
    fn the_flag_then_the_role_s_key_then_the_kind_then_the_first_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let key = |name: &str| AgentSource::Key(name.to_owned());
        let config = load(tmp.path(), "", "");
        assert_eq!(
            decide(&config, "ask", None),
            (AgentKind::Claude, AgentSource::Automatic)
        );
        // The role's key wins whatever the layer of `agent.kind`.
        let config = load(
            tmp.path(),
            "[agent]\nkind = \"claude\"\nask = \"agy\"\n",
            "agent.kind = \"omp\"\n",
        );
        assert_eq!(
            decide(&config, "master", None),
            (AgentKind::Omp, key("agent.kind"))
        );
        assert_eq!(
            decide(&config, "ask", None),
            (AgentKind::Agy, key("agent.ask"))
        );
        assert_eq!(
            decide(&config, "ask", Some("codex")),
            (AgentKind::Codex, AgentSource::Flag)
        );
    }

    #[test]
    fn the_used_agents_are_the_roles_and_the_subagents_that_can_run() {
        let tmp = tempfile::tempdir().unwrap();
        let used = |global: &str| {
            AgentChoice::used_with(&load(tmp.path(), global, ""), |kind| kind == AgentKind::Omp)
        };
        assert_eq!(used(""), ["omp"]);
        let subagents = "[agent]\nask = \"agy\"\ntrigger = \"nope\"\n\
            [subagents.a]\ndescription = \"a\"\nagent = \"codex\"\n\
            [subagents.b]\ndescription = \"b\"\nagent = \"claude\"\nenabled = false\n";
        assert_eq!(used(subagents), ["agy", "codex", "omp"]);
        assert_eq!(
            used(&format!("{subagents}[subagents]\nuse = \"off\"\n")),
            ["agy", "omp"]
        );
        assert_eq!(used("agent.kind = \"claude\"\n"), ["claude"]);
    }

    #[test]
    fn a_named_agent_that_is_not_installed_is_refused_with_its_source() {
        let refusal = |source| {
            AgentChoice {
                kind: AgentKind::Codex,
                source,
            }
            .missing(|_| false)
        };
        assert_eq!(
            refusal(AgentSource::Flag).unwrap(),
            "the agent codex is not installed (chosen by `--agent`): install it or choose another one"
        );
        assert!(
            refusal(AgentSource::Key("agent.ask".to_owned()))
                .unwrap()
                .contains("(chosen by `agent.ask`)")
        );
        assert_eq!(refusal(AgentSource::Automatic), None);
    }

    #[test]
    fn a_removed_or_unknown_agent_is_refused_never_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let refusal = |global: &str, project: &str| {
            let config = load(tmp.path(), global, project);
            AgentChoice::decide(&config, "ask", None, |_| true)
                .unwrap_err()
                .message
        };
        let old = "agent.kind = \"command\"\n[agents.command]\nargv = [\"gemini\"]\n";
        assert_eq!(
            refusal(old, ""),
            format!(
                "`agent.kind` ({}:1:14): the `command` agent was removed in rexomp 1.60.0; pick omp, claude, codex or agy with `rexomp config set agent.kind <agent>`",
                tmp.path().join("rexomp/config.toml").display()
            )
        );
        assert!(refusal("", old).ends_with("`rexomp config set agent.kind <agent> --project`"));
        assert!(refusal("agent.ask = \"agi\"\n", "").contains("unknown agent `agi`"));
    }
}
