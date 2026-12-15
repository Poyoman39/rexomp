//! Role prompts (§14.2): embedded templates rendered at each launch with the user's name and
//! language, replaced by `<config>/prompts/<role>.md` and extended by `<role>.append.md`.

use std::borrow::Cow;
use std::fs;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Master,
    RexompTab,
    Ask,
    Setup,
    Dashboard,
    Trigger,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Master => "master",
            Role::RexompTab => "rexomp_tab",
            Role::Ask => "ask",
            Role::Setup => "setup",
            Role::Dashboard => "dashboard",
            Role::Trigger => "trigger",
        }
    }

    pub fn template(self) -> &'static str {
        match self {
            Role::Master => include_str!("../../../omp-extension/prompts/master.md"),
            Role::RexompTab => include_str!("../../../omp-extension/prompts/rexomp_tab.md"),
            Role::Ask => include_str!("../../../omp-extension/prompts/ask.md"),
            Role::Setup => include_str!("../../../omp-extension/prompts/setup.md"),
            Role::Dashboard => include_str!("../../../omp-extension/prompts/dashboard.md"),
            Role::Trigger => include_str!("../../../omp-extension/prompts/trigger.md"),
        }
    }
}

/// Values of the `{{…}}` placeholders.
pub struct PromptVars<'a> {
    pub user_name: &'a str,
    pub language: &'a str,
    pub project: &'a str,
    pub root: &'a str,
    pub memory: &'a str,
    /// The command agents run, by name (its directory is first on their PATH).
    pub bin: &'a str,
    pub slug: &'a str,
    /// A child rexompTab's parent slug; empty for every other tab and role.
    pub parent: &'a str,
    /// `wrap.delivery`: `pr` or `trunk`.
    pub delivery: &'a str,
    /// `wrap.instructions`, added after the delivery text; empty for none.
    pub instructions: &'a str,
}

pub struct AgentWords {
    pub session: &'static str,
    pub ask_with: &'static str,
    pub ask_forms: &'static str,
    pub wrap_doc: Cow<'static, str>,
    pub peer_messaging: &'static str,
    pub models_help: &'static str,
    pub commands: Cow<'static, str>,
}

pub struct Prompt;

impl Prompt {
    /// The prompt for `role`, with the user's overrides from `config_dir` when present.
    pub fn render(
        role: Role,
        template: &str,
        vars: &PromptVars<'_>,
        words: &AgentWords,
        config_dir: &Path,
    ) -> String {
        let dir = config_dir.join("prompts");
        let base = fs::read_to_string(dir.join(format!("{}.md", role.name())))
            .unwrap_or_else(|_| template.to_owned());
        let mut text = Self::fill(&base, vars, words);
        if !words.commands.is_empty() {
            text.push_str(&format!(
                "\n\nThis agent has no slash commands. Wherever these instructions or {} name `/rx-<name> [arguments]`, read `{}/rx-<name>.md` and follow it, with the arguments in place of `$ARGUMENTS`.",
                vars.user_name, words.commands
            ));
        }
        if let Ok(extra) = fs::read_to_string(dir.join(format!("{}.append.md", role.name()))) {
            text.push('\n');
            text.push_str(&Self::fill(&extra, vars, words));
        }
        text
    }

    fn fill(template: &str, vars: &PromptVars<'_>, words: &AgentWords) -> String {
        let (parent, dir) = match vars.parent {
            "" => ("none", String::new()),
            parent => (parent, format!("{parent}/")),
        };
        let brief = format!("briefs/{dir}{}.md", vars.slug);
        let summary = format!("summaries/{dir}{}.md", vars.slug);
        let mode = match vars.delivery {
            "trunk" => {
                "This project delivers on trunk (`wrap.delivery = \"trunk\"`): once checks pass, rebase on the latest `origin/main`, merge your branch into `main` with `--no-ff` from the main checkout, push, then wrap yourself."
            }
            _ => {
                "This project delivers through pull requests (`wrap.delivery = \"pr\"`): commit, push your branch and open a PR. Do not wrap yourself then: tell {{user_name}} the PR is open and that the wrap happens once it is merged."
            }
        };
        let delivery = [
            mode,
            "Wrap only when the task is 100% done. A brief that says otherwise wins (for example a demo that stays unmerged).",
            vars.instructions,
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
        [
            ("{{models_help}}", words.models_help),
            ("{{agent_session}}", words.session),
            ("{{ask_with}}", words.ask_with),
            ("{{ask_forms}}", words.ask_forms),
            ("{{wrap_doc}}", &words.wrap_doc),
            ("{{peer_messaging}}", words.peer_messaging),
            ("{{delivery}}", delivery.as_str()),
            ("{{user_name}}", vars.user_name),
            ("{{language}}", vars.language),
            ("{{project}}", vars.project),
            ("{{root}}", vars.root),
            ("{{memory}}", vars.memory),
            ("{{bin}}", vars.bin),
            ("{{slug}}", vars.slug),
            ("{{parent}}", parent),
            ("{{brief}}", &brief),
            ("{{summary}}", &summary),
        ]
        .into_iter()
        .fold(template.to_owned(), |text, (key, value)| {
            text.replace(key, value)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Prompt, PromptVars, Role};
    use crate::Agent;
    use crate::claude::Claude;
    use crate::command::Command;
    use crate::omp::Omp;

    const VARS: PromptVars<'static> = PromptVars {
        user_name: "Jonas",
        language: "French",
        project: "demo",
        root: "/r",
        memory: "/s/memory",
        bin: "rexomp",
        slug: "fix-x",
        parent: "",
        delivery: "pr",
        instructions: "",
    };

    #[test]
    fn renders_the_embedded_prompt_and_honors_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let words = Omp.words(Path::new("/pkg"));
        let rexomp_tab = Prompt::render(
            Role::RexompTab,
            Omp.prompt(Role::RexompTab),
            &VARS,
            &words,
            tmp.path(),
        );
        assert!(rexomp_tab.contains("slug `fix-x`"));
        assert!(rexomp_tab.contains("Talk to Jonas in French"));
        assert!(rexomp_tab.contains("`rexomp memory get briefs/fix-x.md`"));
        assert!(!rexomp_tab.contains("{{"));
        let child = Prompt::render(
            Role::RexompTab,
            Omp.prompt(Role::RexompTab),
            &PromptVars {
                parent: "big-x",
                ..VARS
            },
            &words,
            tmp.path(),
        );
        assert!(child.contains("`rexomp memory get briefs/big-x/fix-x.md`"));
        assert!(child.contains("Your summary is `summaries/big-x/fix-x.md`"));
        assert!(
            rexomp_tab.contains("open a PR. Do not wrap yourself then: tell Jonas the PR is open")
        );
        let trunk = Prompt::render(
            Role::RexompTab,
            Omp.prompt(Role::RexompTab),
            &PromptVars {
                delivery: "trunk",
                instructions: "Run `just ship` first.",
                ..VARS
            },
            &words,
            tmp.path(),
        );
        assert!(trunk.contains("with `--no-ff` from the main checkout, push, then wrap yourself. Wrap only when the task is 100% done."));
        assert!(trunk.contains("stays unmerged). Run `just ship` first."));
        let prompts = tmp.path().join("prompts");
        std::fs::create_dir_all(&prompts).unwrap();
        std::fs::write(prompts.join("ask.append.md"), "Always cite {{project}}.").unwrap();
        assert!(
            Prompt::render(Role::Ask, Omp.prompt(Role::Ask), &VARS, &words, tmp.path())
                .ends_with("Always cite demo.")
        );
        std::fs::write(prompts.join("master.md"), "Mine, {{user_name}}.").unwrap();
        assert_eq!(
            Prompt::render(
                Role::Master,
                Omp.prompt(Role::Master),
                &VARS,
                &words,
                tmp.path()
            ),
            "Mine, Jonas."
        );
    }

    const ROLES: [Role; 6] = [
        Role::Master,
        Role::RexompTab,
        Role::Ask,
        Role::Setup,
        Role::Dashboard,
        Role::Trigger,
    ];

    #[test]
    fn omp_prompts_keep_their_omp_wording() {
        let tmp = tempfile::tempdir().unwrap();
        let words = Omp.words(Path::new("/pkg"));
        let render = |role| Prompt::render(role, Omp.prompt(role), &VARS, &words, tmp.path());
        let expected: [(Role, &[&str]); 6] = [
            (
                Role::Master,
                &[
                    "delegate every change to rexompTabs, each an omp session in its own git worktree and Rex tab.",
                    "one yes/no question in the `ask` tool, in French",
                    "(replies, todo items and phases, `ask` forms, progress notes)",
                ],
            ),
            (
                Role::RexompTab,
                &[
                    "Wrapping follows `skill://rx-cli/wrap.md`, the steps `/rx-wrap` runs",
                    "write only your wrap summary (`skill://rx-cli/wrap.md` explains how).",
                    "approves it in the `ask` tool; never spawn",
                    "`ask` forms, progress notes, final reports",
                ],
            ),
            (
                Role::Ask,
                &[
                    "sees only that text and your request. Never reach the master through omp peer messaging (`agent://<pid>`).\n",
                    "`ask` forms, progress notes)",
                ],
            ),
            (
                Role::Setup,
                &[
                    "(they are refused); scratch files go to `/tmp`.\n- Before each change, show it",
                    "`ask` forms, progress notes, final reports",
                ],
            ),
            (
                Role::Dashboard,
                &["`ask` forms, progress notes, final reports"],
            ),
            (
                Role::Trigger,
                &[
                    "since the master sees only that text. Never reach the master through omp peer messaging (`agent://<pid>`).\n",
                    "`ask` forms, progress notes, reports",
                ],
            ),
        ];
        expected.iter().for_each(|(role, phrases)| {
            let text = render(*role);
            assert!(!text.contains("{{"), "{role:?}");
            phrases
                .iter()
                .for_each(|phrase| assert!(text.contains(phrase), "{role:?}: {phrase}"));
        });
    }

    #[test]
    fn claude_prompts_use_claude_wording() {
        let tmp = tempfile::tempdir().unwrap();
        let words = Claude.words(Path::new("/pkg"));
        ROLES.into_iter().for_each(|role| {
            let text = Prompt::render(role, Claude.prompt(role), &VARS, &words, tmp.path());
            assert!(!text.contains("{{"), "{role:?}");
            ["agent://", "skill://", "~/.omp", "omp session", "`ask`"]
                .into_iter()
                .for_each(|omp| assert!(!text.contains(omp), "{role:?}: {omp}"));
        });
        let tab = Prompt::render(
            Role::RexompTab,
            Claude.prompt(Role::RexompTab),
            &VARS,
            &words,
            tmp.path(),
        );
        assert!(tab.contains("Wrapping follows `/pkg/skills/rx-cli/wrap.md`"));
        assert!(tab.contains("approves it in the `AskUserQuestion` tool"));
        assert!(tab.contains("`AskUserQuestion` forms"));
        let master = Prompt::render(
            Role::Master,
            Claude.prompt(Role::Master),
            &VARS,
            &words,
            tmp.path(),
        );
        assert!(master.contains("one yes/no question in the `AskUserQuestion` tool"));
        let ask = Prompt::render(
            Role::Ask,
            Claude.prompt(Role::Ask),
            &VARS,
            &words,
            tmp.path(),
        );
        assert!(ask.contains("sees only that text and your request.\n"));
        let setup = Prompt::render(
            Role::Setup,
            Claude.prompt(Role::Setup),
            &VARS,
            &words,
            tmp.path(),
        );
        assert!(setup.contains("`agents.claude.models.<role>`"));
    }

    #[test]
    fn command_prompts_point_to_the_command_files() {
        let tmp = tempfile::tempdir().unwrap();
        let words = Command.words(Path::new("/pkg"));
        ROLES.into_iter().for_each(|role| {
            let text = Prompt::render(role, Command.prompt(role), &VARS, &words, tmp.path());
            assert!(!text.contains("{{"), "{role:?}");
            assert!(
                text.contains("name `/rx-<name> [arguments]`, read `/pkg/rx-commands/rx-<name>.md` and follow it"),
                "{role:?}"
            );
            ["agent://", "skill://", "~/.omp", "omp session", "`ask`", "AskUserQuestion"]
                .into_iter()
                .for_each(|other| assert!(!text.contains(other), "{role:?}: {other}"));
        });
        let tab = Prompt::render(
            Role::RexompTab,
            Command.prompt(Role::RexompTab),
            &VARS,
            &words,
            tmp.path(),
        );
        assert!(tab.contains("Wrapping follows `/pkg/skills/rx-cli/wrap.md`"));
        assert!(tab.contains("approves it in chat; never spawn"));
        assert!(tab.contains(", questions, progress notes, final reports"));
        let master = Prompt::render(
            Role::Master,
            Command.prompt(Role::Master),
            &VARS,
            &words,
            tmp.path(),
        );
        assert!(master.contains("one yes/no question in chat"));
    }
}
