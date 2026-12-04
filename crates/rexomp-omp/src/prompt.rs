//! Role prompts (§14.2): embedded templates rendered at each launch with the user's name and
//! language, replaced by `<config>/prompts/<role>.md` and extended by `<role>.append.md`.

use std::fs;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Master,
    RexompTab,
    Ask,
    Setup,
    Dashboard,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Master => "master",
            Role::RexompTab => "rexomp_tab",
            Role::Ask => "ask",
            Role::Setup => "setup",
            Role::Dashboard => "dashboard",
        }
    }

    fn template(self) -> &'static str {
        match self {
            Role::Master => include_str!("../../../omp-extension/prompts/master.md"),
            Role::RexompTab => include_str!("../../../omp-extension/prompts/rexomp_tab.md"),
            Role::Ask => include_str!("../../../omp-extension/prompts/ask.md"),
            Role::Setup => include_str!("../../../omp-extension/prompts/setup.md"),
            Role::Dashboard => include_str!("../../../omp-extension/prompts/dashboard.md"),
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
}

pub struct Prompt;

impl Prompt {
    /// The prompt for `role`, with the user's overrides from `config_dir` when present.
    pub fn render(role: Role, vars: &PromptVars<'_>, config_dir: &Path) -> String {
        let dir = config_dir.join("prompts");
        let base = fs::read_to_string(dir.join(format!("{}.md", role.name())))
            .unwrap_or_else(|_| role.template().to_owned());
        let mut text = Self::fill(&base, vars);
        if let Ok(extra) = fs::read_to_string(dir.join(format!("{}.append.md", role.name()))) {
            text.push('\n');
            text.push_str(&Self::fill(&extra, vars));
        }
        text
    }

    fn fill(template: &str, vars: &PromptVars<'_>) -> String {
        let (parent, dir) = match vars.parent {
            "" => ("none", String::new()),
            parent => (parent, format!("{parent}/")),
        };
        let brief = format!("briefs/{dir}{}.md", vars.slug);
        let summary = format!("summaries/{dir}{}.md", vars.slug);
        [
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
    use super::{Prompt, PromptVars, Role};

    const VARS: PromptVars<'static> = PromptVars {
        user_name: "Jonas",
        language: "French",
        project: "demo",
        root: "/r",
        memory: "/s/memory",
        bin: "rexomp",
        slug: "fix-x",
        parent: "",
    };

    #[test]
    fn renders_the_embedded_prompt_and_honors_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let rexomp_tab = Prompt::render(Role::RexompTab, &VARS, tmp.path());
        assert!(rexomp_tab.contains("slug `fix-x`"));
        assert!(rexomp_tab.contains("Talk to Jonas in French"));
        assert!(rexomp_tab.contains("`rexomp memory get briefs/fix-x.md`"));
        assert!(!rexomp_tab.contains("{{"));
        let child = Prompt::render(
            Role::RexompTab,
            &PromptVars {
                parent: "big-x",
                ..VARS
            },
            tmp.path(),
        );
        assert!(child.contains("`rexomp memory get briefs/big-x/fix-x.md`"));
        assert!(child.contains("Your summary is `summaries/big-x/fix-x.md`"));
        let prompts = tmp.path().join("prompts");
        std::fs::create_dir_all(&prompts).unwrap();
        std::fs::write(prompts.join("ask.append.md"), "Always cite {{project}}.").unwrap();
        assert!(Prompt::render(Role::Ask, &VARS, tmp.path()).ends_with("Always cite demo."));
        std::fs::write(prompts.join("master.md"), "Mine, {{user_name}}.").unwrap();
        assert_eq!(
            Prompt::render(Role::Master, &VARS, tmp.path()),
            "Mine, Jonas."
        );
    }
}
