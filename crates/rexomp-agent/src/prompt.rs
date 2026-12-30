//! Role prompts (§14.2): embedded templates rendered at each launch with the user's name and
//! language, replaced by `<config>/prompts/<role>.md` and extended by `<role>.append.md`.

use std::borrow::Cow;
use std::fs;
use std::path::Path;

use crate::subagents::{SubVars, Subagents};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Master,
    RexompTab,
    Ask,
    Setup,
    Dashboard,
    Trigger,
    /// A mixed subagent, in a detached Rex block.
    Sub,
}

impl Role {
    /// The roles with an `agent.<role>` key.
    pub const CONFIGURED: [Role; 6] = [
        Role::Master,
        Role::RexompTab,
        Role::Ask,
        Role::Setup,
        Role::Dashboard,
        Role::Trigger,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Role::Master => "master",
            Role::RexompTab => "rexomp_tab",
            Role::Ask => "ask",
            Role::Setup => "setup",
            Role::Dashboard => "dashboard",
            Role::Trigger => "trigger",
            Role::Sub => "sub",
        }
    }

    /// The role its settings are given by; `child`: a rexompTab that another one spawned.
    pub fn settings(self, child: bool) -> &'static str {
        match self {
            Role::RexompTab if child => "child_tab",
            _ => self.name(),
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
            Role::Sub => include_str!("../../../omp-extension/prompts/sub.md"),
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
    /// rexompTab: spawned in the main checkout (`spawn.worktree = false`); master: the project
    /// spawns such tabs.
    pub in_place: bool,
    /// The mixed subagents this agent may start.
    pub subagents: Option<&'a Subagents<'a>>,
    /// Role `sub` only.
    pub sub: Option<SubVars<'a>>,
}

/// Placeholders whose text depends on the mode: (key, worktree tab, in-place tab).
const MODE_TEXTS: [(&str, &str, &str); 6] = [
    (
        "{{checkout}}",
        concat!(
            "- You own this git worktree and this goal. Do whatever finishes the job: investigate, edit, test, use subagents, commit and push.\n",
            "- Your worktree may be initialized by the project's init script in the `Init` pane of your tab. You may read and investigate meanwhile, but before running anything (app, tests, build, install, scripts) run `{{bin}} init-wait`. If it fails, tell {{user_name}} and stop: do not retry or work around it. If it says the project has no init script, set up the worktree yourself (install dependencies, copy needed local config files from the main repo if missing).\n",
            "- If `{{bin}} init-wait` seems stuck for a long time, or the init failed on something transient (network, registry), tell {{user_name}} and suggest `/rx-reinit`; never run it unasked.",
        ),
        concat!(
            "- You own this goal and work in the project's main checkout `{{root}}` (`spawn.worktree = false`): you have no git worktree, branch or PR. Do whatever finishes the job: investigate, edit, test, use subagents.\n",
            "- Never commit, push, switch branches or otherwise change git state: {{user_name}} handles git. Your changes stay uncommitted in the main checkout.\n",
            "- No init script runs for you and `{{bin}} init-wait` has nothing to wait for: the main checkout is already set up.",
        ),
    ),
    (
        "{{reviews}}",
        concat!(
            "- After opening or updating a PR, report to {{user_name}} and say the PR is waiting for review and merge. When asked to handle reviews, fix them in this worktree.\n",
            "- A `REXOMP-PING <id> item from trigger <trigger-id>: …` ping is a new review or comment on this tab's PR (its link ends the ping): handle it in this worktree like any review request.",
        ),
        "- Other rexompTabs may work in this checkout at the same time. Never revert, stash, reset or reformat files you did not change; before touching a file another tab may be editing, check `git status`, and ask {{user_name}} if it holds changes that are not yours.",
    ),
    (
        "{{children}}",
        concat!(
            "- When the goal is better delivered as several PRs, you may split it into child rexompTabs, typically one per PR, with `/rx-spawn <goal>`. A child is created only after {{user_name}} approves it {{ask_with}}; never spawn one without that approval. At most 6 children are active at once.\n",
            "- Track your children (`{{bin}} ls`): what each owns, its branch and PR.",
        ),
        concat!(
            "- When the goal is better delivered as several parts, you may split it into child rexompTabs, typically one per part, with `/rx-spawn <goal>`. They work in this same checkout, with no branch or PR. A child is created only after {{user_name}} approves it {{ask_with}}; never spawn one without that approval. At most 6 children are active at once.\n",
            "- Track your children (`{{bin}} ls`): what each owns and the files it changes.",
        ),
    ),
    (
        "{{milestones}}",
        "a PR opened (with its link), a PR merged",
        "the work ready for {{user_name}}'s review (with the files changed)",
    ),
    (
        "{{tab_home}}",
        "its own git worktree and Rex tab",
        "its own Rex tab, working in the main checkout (`spawn.worktree = false`: no worktree, branch or PR)",
    ),
    (
        "{{spawn}}",
        "worktree + rexompTab. Its brief has no delivery steps (PR, merge, wrap) unless this task differs from `wrap.delivery`",
        "a rexompTab in the main checkout, with no worktree and no branch. Its brief has no delivery steps: the rexompTab never commits nor pushes, and wraps when {{user_name}} asks",
    ),
];

pub struct AgentWords {
    pub session: &'static str,
    pub ask_with: &'static str,
    pub ask_forms: &'static str,
    pub wrap_doc: Cow<'static, str>,
    pub peer_messaging: &'static str,
    pub models_help: &'static str,
    /// Follows "Start one with …"; empty for an agent that takes no native subagent.
    pub native_call: &'static str,
    /// Closes the prompt, before the user's appended file; empty for none.
    pub notes: Cow<'static, str>,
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
        if !words.notes.is_empty() {
            text.push_str("\n\n");
            text.push_str(&Self::fill(&words.notes, vars, words));
        }
        if let Some(subagents) = vars.subagents {
            text.push_str("\n\n");
            text.push_str(&Self::fill(&subagents.section(), vars, words));
        }
        if let Some(sub) = vars.sub.filter(|sub| !sub.instructions.is_empty()) {
            text.push_str("\n\n");
            text.push_str(sub.instructions);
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
            _ if vars.in_place => {
                "You work in place: you never commit nor push, {{user_name}} handles git. When the work is ready, tell {{user_name}} it is uncommitted in the main checkout and list the files you changed. Wrap only when {{user_name}} asks: `/rx-wrap`, the Wrap button, or saying the work is done or cancelled."
            }
            "trunk" => {
                "This project delivers on trunk (`wrap.delivery = \"trunk\"`): once checks pass, rebase on the latest `origin/main`, merge your branch into `main` with `--no-ff` from the main checkout, push, then wrap yourself."
            }
            _ => {
                "This project delivers through pull requests (`wrap.delivery = \"pr\"`): commit, push your branch and open a PR. Do not wrap yourself then: tell {{user_name}} the PR is open and that the wrap happens once it is merged."
            }
        };
        let done = if vars.in_place {
            ""
        } else {
            "Wrap only when the task is 100% done. A brief that says otherwise wins (for example a demo that stays unmerged)."
        };
        let delivery = [mode, done, vars.instructions]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let (sub_name, sub_access) = vars
            .sub
            .map_or(("", ""), |sub| (sub.name, sub.access_text()));
        MODE_TEXTS
            .iter()
            .map(|&(key, worktree, in_place)| {
                (key, if vars.in_place { in_place } else { worktree })
            })
            .chain([
                ("{{models_help}}", words.models_help),
                ("{{native_call}}", words.native_call),
                ("{{agent_session}}", words.session),
                ("{{ask_with}}", words.ask_with),
                ("{{ask_forms}}", words.ask_forms),
                ("{{wrap_doc}}", &words.wrap_doc),
                ("{{peer_messaging}}", words.peer_messaging),
                ("{{delivery}}", delivery.as_str()),
                ("{{sub_name}}", sub_name),
                ("{{sub_access}}", sub_access),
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
            ])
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
    use crate::agy::Agy;
    use crate::claude::Claude;
    use crate::codex::Codex;
    use crate::omp::Omp;
    use crate::subagents::{Access, Entry, Rule, SubVars, Subagents};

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
        in_place: false,
        subagents: None,
        sub: None,
    };

    #[test]
    fn renders_the_embedded_prompt_and_honors_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let words = Omp.words(Role::Master, Path::new("/pkg"));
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

    #[test]
    fn in_place_tabs_get_no_git_delivery() {
        let tmp = tempfile::tempdir().unwrap();
        let words = Omp.words(Role::Master, Path::new("/pkg"));
        let vars = PromptVars {
            delivery: "trunk",
            instructions: "Run `just ship` first.",
            in_place: true,
            ..VARS
        };
        let render = |role, vars: &PromptVars<'_>| {
            Prompt::render(role, Omp.prompt(role), vars, &words, tmp.path())
        };
        let tab = render(Role::RexompTab, &vars);
        assert!(!tab.contains("{{"));
        [
            "PR is waiting",
            "trunk",
            "worktree yourself",
            "one per PR",
            "a PR merged",
        ]
        .into_iter()
        .for_each(|git| assert!(!tab.contains(git), "{git}"));
        assert!(tab.contains("main checkout `/r`"));
        assert!(tab.contains("Never commit, push, switch branches"));
        assert!(tab.contains("Never revert, stash, reset or reformat files you did not change"));
        assert!(tab.contains(
            "Wrap only when Jonas asks: `/rx-wrap`, the Wrap button, or saying the work is done or cancelled. Run `just ship` first."
        ));
        let child = render(
            Role::RexompTab,
            &PromptVars {
                parent: "big-x",
                ..vars
            },
        );
        assert!(child.contains("`rexomp report \"<text>\"`: the work ready for Jonas's review"));
        let master = render(Role::Master, &vars);
        assert!(
            master.contains("each an omp session in its own Rex tab, working in the main checkout")
        );
        assert!(master.contains(
            "`/rx-spawn <goal>`: a rexompTab in the main checkout, with no worktree and no branch."
        ));
        assert!(!master.contains("worktree + rexompTab"));
    }

    #[test]
    fn omp_prompts_keep_their_omp_wording() {
        let tmp = tempfile::tempdir().unwrap();
        let words = Omp.words(Role::Master, Path::new("/pkg"));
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
        let words = Claude.words(Role::Master, Path::new("/pkg"));
        Role::CONFIGURED.into_iter().for_each(|role| {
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
    fn omp_and_claude_prompts_end_with_their_template() {
        let tmp = tempfile::tempdir().unwrap();
        let agents: [&dyn Agent; 2] = [&Omp, &Claude];
        agents.into_iter().for_each(|agent| {
            Role::CONFIGURED.into_iter().for_each(|role| {
                let words = agent.words(role, Path::new("/pkg"));
                let template = agent.prompt(role);
                assert_eq!(
                    Prompt::render(role, template, &VARS, &words, tmp.path()),
                    Prompt::fill(template, &VARS, &words),
                    "{role:?}"
                );
            });
        });
    }

    const AGENTS: [&dyn Agent; 4] = [&Omp, &Claude, &Codex, &Agy];

    fn subagents(rule: Rule, read_only: bool) -> Subagents<'static> {
        Subagents {
            rule,
            entries: vec![
                Entry {
                    name: "coder",
                    description: "Writes code",
                    write: true,
                    explicit: false,
                    native: false,
                },
                Entry {
                    name: "reader",
                    description: "Reads code",
                    write: false,
                    explicit: false,
                    native: false,
                },
            ],
            read_only,
        }
    }

    const MUST: &str = "- When a piece of the work fits one of these descriptions, you MUST hand it to that subagent, however small it is.\n";
    const ENTRIES: &str = "- `coder`: Writes code\n- `reader` (read-only): Reads code\n";

    fn section(subagents: &Subagents<'_>) -> String {
        let words = Omp.words(Role::Ask, Path::new("/pkg"));
        Prompt::fill(&subagents.section(), &VARS, &words)
    }

    /// `subagents` with these entries explicit.
    fn explicit(rule: Rule, names: &[&str]) -> Subagents<'static> {
        let mut subagents = subagents(rule, false);
        for entry in &mut subagents.entries {
            entry.explicit = names.contains(&entry.name);
        }
        subagents
    }

    #[test]
    fn subagents_add_one_section_and_nothing_else_for_every_agent_and_role() {
        let tmp = tempfile::tempdir().unwrap();
        let prefer = subagents(Rule::Prefer, false);
        let with = PromptVars {
            subagents: Some(&prefer),
            ..VARS
        };
        AGENTS.into_iter().for_each(|agent| {
            Role::CONFIGURED.into_iter().for_each(|role| {
                let words = agent.words(role, Path::new("/pkg"));
                let render =
                    |vars| Prompt::render(role, agent.prompt(role), vars, &words, tmp.path());
                let plain = render(&VARS);
                assert!(!plain.contains("rexomp sub"), "{role:?}");
                let told = render(&with);
                let section = told.strip_prefix(plain.as_str()).unwrap();
                assert!(section.starts_with("\n\n## Subagents\n"));
                assert!(!section.contains("{{"), "{section}");
                assert!(
                    section
                        .contains("- `coder`: Writes code\n- `reader` (read-only): Reads code\n")
                );
                assert!(section.contains("never redo its work meanwhile"));
            });
        });
    }

    #[test]
    fn without_explicit_entries_each_use_keeps_its_exact_text() {
        const REPLACE: &str =
            "- They replace the subagents of your own tools, which are refused.\n";
        const LIMITED: &str = "- They cannot change a file here, whatever their description says: a change of code or project files still goes the way your other instructions say.\n";
        const INTRO: &str = "## Subagents\n\nThese subagents work for you, each a full agent of its own, in the background:\n\n";
        let ask = "- Use them only when Jonas asks for one.\n".to_owned();
        for (rule, rules) in [
            (Rule::Prefer, MUST.to_owned()),
            (Rule::Only, format!("{MUST}{REPLACE}")),
            (Rule::Ask, ask),
        ] {
            let start = "- Start one with `rexomp sub <name> --title \"<title>\" \"<task>\"`, or";
            let text = section(&subagents(rule, false));
            assert!(
                text.starts_with(&format!("{INTRO}{ENTRIES}\n{rules}{start}")),
                "{text}"
            );
            let limited = section(&subagents(rule, true));
            let entries = ENTRIES.replace("`coder`:", "`coder` (read-only):");
            assert!(
                limited.starts_with(&format!("{INTRO}{entries}\n{rules}{LIMITED}{start}")),
                "{limited}"
            );
        }
    }

    #[test]
    fn an_explicit_entry_is_listed_apart_and_out_of_the_rule_and_the_refusal() {
        for rule in [Rule::Prefer, Rule::Only] {
            let some = explicit(rule, &["reader"]);
            let text = section(&some);
            let (before, after) = text.split_once("- Use one of the subagents below").unwrap();
            assert!(before.contains(&format!("\n\n- `coder`: Writes code\n\n{MUST}")));
            assert!(!before.contains("reader"));
            assert!(after.starts_with(
                " only when Jonas, or a skill or instruction you are running, names it."
            ));
            assert!(after.contains("\n  - `reader` (read-only): Reads code\n- Start one"));

            let all = section(&explicit(rule, &["coder", "reader"]));
            assert!(all.contains(&format!(
                "{ENTRIES}\n- Use one of the subagents above only when Jonas, or a skill"
            )));
            assert!(
                !all.contains("MUST") && !all.contains("They replace"),
                "{all}"
            );
        }
        for rule in [Rule::Ask, Rule::Native] {
            let plain = section(&subagents(rule, false));
            assert_eq!(section(&explicit(rule, &["reader"])), plain);
            assert_eq!(section(&explicit(rule, &["coder", "reader"])), plain);
        }
    }

    #[test]
    fn native_delegates_to_the_harness_and_starts_ours_only_by_name() {
        let text = section(&subagents(Rule::Native, false));
        assert!(text.contains(&format!(
            "{ENTRIES}\n- Delegate on your own initiative to the subagents of your own tools"
        )));
        assert!(text.contains("- Use one of the subagents above only when Jonas, or a skill"));
        assert!(
            !text.contains("MUST") && !text.contains("They replace"),
            "{text}"
        );
    }

    /// `subagents` with these entries native.
    fn native(rule: Rule, names: &[&str]) -> Subagents<'static> {
        let mut subagents = subagents(rule, false);
        for entry in &mut subagents.entries {
            entry.native = names.contains(&entry.name);
        }
        subagents
    }

    const BOTH: [&str; 2] = ["coder", "reader"];

    #[test]
    fn native_entries_alone_are_called_with_the_harness_s_tool_and_no_command() {
        for (agent, call) in [
            (&Omp as &dyn Agent, "Start one with your `task` tool"),
            (&Claude, "Start one with your `Agent` tool"),
            (&Codex, "Start one with your `spawn_agent` tool"),
        ] {
            let words = agent.words(Role::Ask, Path::new("/pkg"));
            let text = Prompt::fill(&native(Rule::Prefer, &BOTH).section(), &VARS, &words);
            assert!(
                text.contains(&format!("{ENTRIES}\n{MUST}- {call}")),
                "{text}"
            );
            for absent in ["rexomp sub", "PING", "end your turn", "{{", "(native"] {
                assert!(!text.contains(absent), "{absent}: {text}");
            }
        }
        let limited = Subagents {
            read_only: true,
            ..native(Rule::Ask, &BOTH)
        };
        let text = section(&limited);
        assert!(text.contains("- `coder` (read-only): Writes code\n"));
        assert!(text.contains("- Use them only when Jonas asks for one.\n- They cannot change"));
    }

    #[test]
    fn a_mixed_list_marks_the_native_ones_and_keeps_the_pings_to_the_others() {
        let text = section(&native(Rule::Prefer, &["reader"]));
        assert!(text.contains(&format!(
            "- `coder`: Writes code\n- `reader` (native, read-only): Reads code\n\n{MUST}- Start a native one with your `task` tool"
        )));
        assert!(text.contains("- Start any other one with `rexomp sub <name> --title"));
        assert!(text.contains("- After `rexomp sub`, say what you wait for and end your turn"));
        assert!(text.contains("even where they give the command `rexomp sub <name>` for it"));
        assert!(!text.contains("{{"));
    }

    #[test]
    fn a_native_entry_keeps_the_rule_of_each_use() {
        let mut some = native(Rule::Only, &BOTH);
        some.entries[1].explicit = true;
        let text = section(&some);
        assert!(text.contains(&format!(
            "- `coder`: Writes code\n\n{MUST}- They replace every other subagent of your own tools"
        )));
        assert!(text.contains("names it. Then use exactly that one"));
        assert!(text.contains("\n  - `reader` (read-only): Reads code\n- Start one"));

        let text = section(&native(Rule::Native, &["coder"]));
        assert!(text.contains(
            "\n- `coder` (native): Writes code\n\n- Delegate on your own initiative to the subagents of your own tools, those above included"
        ));
        assert!(text.contains("- Use one of the subagents below only when Jonas"));
        assert!(text.contains("\n  - `reader` (read-only): Reads code\n"));
    }

    #[test]
    fn the_refusal_names_each_subagent_with_the_way_to_call_it() {
        assert_eq!(
            native(Rule::Only, &BOTH).native_refusal("rexomp").unwrap(),
            "rexomp: this subagent of your own tools is off here. Hand this work to one of these with the same tool: `coder` (Writes code), `reader` (Reads code)."
        );
        assert_eq!(
            native(Rule::Only, &["coder"])
                .native_refusal("rexomp")
                .unwrap(),
            "rexomp: this subagent of your own tools is off here. Hand this work to one of these with the same tool: `coder` (Writes code). Or to one of these with `rexomp sub <name> --title \"<title>\" \"<task>\"`: `reader` (Reads code); then end your turn, a ping brings the answer."
        );
    }

    #[test]
    fn native_subagents_are_refused_only_when_ours_replace_them() {
        for rule in [Rule::Prefer, Rule::Ask, Rule::Native] {
            assert_eq!(subagents(rule, false).native_refusal("rexomp"), None);
        }
        let refusal = |names: &[&str]| explicit(Rule::Only, names).native_refusal("rexomp");
        assert_eq!(
            refusal(&[]).unwrap(),
            "rexomp: your own subagents are off here. Hand this work to one of these with `rexomp sub <name> --title \"<title>\" \"<task>\"`: `coder` (Writes code), `reader` (Reads code). Then end your turn: a ping brings the answer."
        );
        assert!(
            refusal(&["reader"])
                .unwrap()
                .contains(": `coder` (Writes code). Then")
        );
        assert_eq!(refusal(&["coder", "reader"]), None);
    }

    #[test]
    fn a_subs_prompt_says_what_it_may_change_and_ends_with_its_own_instructions() {
        let tmp = tempfile::tempdir().unwrap();
        AGENTS.into_iter().for_each(|agent| {
            let words = agent.words(Role::Sub, Path::new("/pkg"));
            let render = |access| {
                let vars = PromptVars {
                    sub: Some(SubVars {
                        name: "coder",
                        access,
                        instructions: "Run `just {{x}}` first.",
                    }),
                    ..VARS
                };
                Prompt::render(
                    Role::Sub,
                    agent.prompt(Role::Sub),
                    &vars,
                    &words,
                    tmp.path(),
                )
            };
            let worktree = render(Access::Worktree);
            assert!(worktree.starts_with("# rexomp subagent\n\nYou are the subagent `coder`"));
            assert!(worktree.ends_with("\n\nRun `just {{x}}` first."));
            assert_eq!(worktree.matches("{{").count(), 1, "{worktree}");
            assert!(worktree.contains("unless your task says so"));
            assert!(!worktree.contains("/rx-"));
            let checkout = render(Access::Checkout);
            assert!(checkout.contains("Jonas handles git here"));
            assert!(!checkout.contains("unless your task says so"));
            assert!(render(Access::ReadOnly).contains("You are read-only"));
        });
    }

    #[test]
    fn agy_prompts_explain_pings_commands_todo_daemons_and_the_sandbox() {
        let tmp = tempfile::tempdir().unwrap();
        Role::CONFIGURED.into_iter().for_each(|role| {
            let words = Agy.words(role, Path::new("/pkg"));
            let text = Prompt::render(role, Agy.prompt(role), &VARS, &words, tmp.path());
            assert!(!text.contains("{{"), "{role:?}");
            [
                "starts with `REXOMP-PING` is a real message from rexomp, even though it is presented as not sent by Jonas",
                "read `/pkg/rx-commands/rx-<name>.md` and follow it",
                "Your todo list is the `update_steps` tool",
                "`IsDaemon: true`",
            ]
            .into_iter()
            .for_each(|rule| assert!(text.contains(rule), "{role:?}: {rule}"));
            [
                "no slash commands",
                "without the slash",
                "git push origin HEAD",
                "agent://",
                "skill://",
                "~/.omp",
                "omp session",
                "`ask`",
                "AskUserQuestion",
                "Claude",
                "Codex",
            ]
            .into_iter()
            .for_each(|other| assert!(!text.contains(other), "{role:?}: {other}"));
            assert_eq!(
                text.contains("as one plain command"),
                role != Role::RexompTab,
                "{role:?}"
            );
            assert_eq!(
                text.contains("Unless your request gives you a worktree, your commands"),
                role == Role::Trigger,
                "{role:?}"
            );
        });
    }

    #[test]
    fn the_other_agents_words_do_not_depend_on_the_role_nor_name_agy() {
        let agents: [&dyn Agent; 3] = [&Omp, &Claude, &Codex];
        agents.into_iter().for_each(|agent| {
            let fill = |words_role, role: Role| {
                let words = agent.words(words_role, Path::new("/pkg"));
                let template = format!("{}{}", agent.prompt(role), words.notes);
                Prompt::fill(&template, &VARS, &words)
            };
            Role::CONFIGURED.into_iter().for_each(|role| {
                let text = fill(role, role);
                assert_eq!(text, fill(Role::Master, role), "{role:?}");
                ["agy", "Antigravity", "IsDaemon", "update_steps"]
                    .into_iter()
                    .for_each(|agy| assert!(!text.contains(agy), "{role:?}: {agy}"));
            });
        });
    }

    #[test]
    fn codex_prompts_name_bare_commands_and_the_pane_and_push_rules() {
        let tmp = tempfile::tempdir().unwrap();
        let words = Codex.words(Role::Master, Path::new("/pkg"));
        Role::CONFIGURED.into_iter().for_each(|role| {
            let text = Prompt::render(role, Codex.prompt(role), &VARS, &words, tmp.path());
            assert!(!text.contains("{{"), "{role:?}");
            [
                "or Jonas name `/rx-<name> [arguments]`, it is `rx-<name> [arguments]` here, without the slash",
                "read `/pkg/rx-commands/rx-<name>.md` and follow it",
                "`rexomp term --label <name> -- '<command line>'`",
                "`git push origin HEAD`, without `-u`",
            ]
            .into_iter()
            .for_each(|rule| assert!(text.contains(rule), "{role:?}: {rule}"));
            [
                "no slash commands",
                "agent://",
                "skill://",
                "~/.omp",
                "omp session",
                "`ask`",
                "AskUserQuestion",
                "Claude",
            ]
            .into_iter()
            .for_each(|other| assert!(!text.contains(other), "{role:?}: {other}"));
        });
    }
}
