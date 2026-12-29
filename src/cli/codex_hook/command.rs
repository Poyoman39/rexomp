use std::fs;
use std::path::Path;

use rexomp_agent::AgentKind;
use rexomp_memory::Kit;
use rexomp_store::overlay::Overlay;

use super::super::master::Launch;
use super::super::shared::Shared;

const COMMANDS: [&str; 7] = [
    "rx-spawn",
    "rx-wrap",
    "rx-ask",
    "rx-respawn",
    "rx-reinit",
    "rx-dashboard",
    "rx-config",
];

/// A command typed as a message: `rx-<name> <args>`, or `$rx-<name> <args>`. Codex rejects an
/// unknown `/` command, and its popup on `$` never lets a `$rx-<name>` without arguments go.
#[derive(PartialEq, Eq, Debug)]
pub struct RxCommand<'a> {
    name: &'a str,
    args: &'a str,
    /// Without the `$`: it may also be a sentence that starts with the command's name.
    bare: bool,
}

impl<'a> RxCommand<'a> {
    pub fn parse(prompt: &'a str) -> Option<RxCommand<'a>> {
        let marked = prompt.trim_start().strip_prefix('$');
        let text = marked.unwrap_or(prompt);
        let (name, args) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let known = name.strip_prefix("rx-").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        });
        known.then_some(RxCommand {
            name,
            args: args.trim(),
            bare: marked.is_none(),
        })
    }

    /// How to type `text` in a Codex pane when it is a known `/rx-<name>` command.
    pub fn typed(text: &str) -> Option<&str> {
        let bare = text.strip_prefix('/')?;
        let name = bare.split_whitespace().next()?;
        (bare.starts_with(name) && (COMMANDS.contains(&name) || Self::is_plugin(name)))
            .then_some(bare)
    }

    fn is_plugin(name: &str) -> bool {
        name.starts_with("rx-")
            && Shared::session().is_ok_and(|session| {
                session
                    .plugins
                    .slash_commands()
                    .iter()
                    .any(|command| command.name == name)
            })
    }

    /// The command's instructions; `None` for a name neither rexomp nor an enabled plugin has, and
    /// for a sentence that only starts with one.
    pub fn context(&self) -> Option<String> {
        let session = Shared::session().ok()?;
        let is_tab = |slug: &str| {
            Overlay::read_state(&session.dir, &Kit)
                .is_ok_and(|read| read.state.rexomp_tabs.iter().any(|tab| tab.slug == slug))
        };
        if self.bare && !self.fits(is_tab) {
            return None;
        }
        let body = if COMMANDS.contains(&self.name) {
            let package = Launch::package(&session, AgentKind::Codex.agent()).ok()?;
            self.builtin(&package)?
        } else {
            let commands = session.plugins.slash_commands();
            let command = commands.iter().find(|command| command.name == self.name)?;
            self.plugin(&command.template)
        };
        Some(format!(
            "The user ran the rexomp command `{}`. Follow its instructions now:\n\n{body}",
            self.name
        ))
    }

    /// Whether the arguments are ones the command takes; those that take free text take anything.
    fn fits(&self, is_tab: impl Fn(&str) -> bool) -> bool {
        let words: Vec<&str> = self.args.split_whitespace().collect();
        match (self.name, words.as_slice()) {
            ("rx-wrap", []) | ("rx-reinit", []) => true,
            ("rx-wrap", [result]) => matches!(*result, "success" | "cancelled" | "error"),
            ("rx-reinit", [slug]) => is_tab(slug),
            ("rx-respawn", words) => {
                let slugs = words
                    .iter()
                    .take_while(|word| !word.starts_with("--"))
                    .count();
                let (slugs, flags) = words.split_at(slugs);
                !slugs.is_empty()
                    && slugs.iter().all(|slug| is_tab(slug))
                    && flags
                        .chunks(2)
                        .all(|flag| matches!(flag, ["--model" | "--effort", _]))
            }
            ("rx-wrap" | "rx-reinit", _) => false,
            _ => true,
        }
    }

    fn builtin(&self, package: &Path) -> Option<String> {
        let file = package
            .join("rx-commands")
            .join(format!("{}.md", self.name));
        let markdown = fs::read_to_string(file).ok()?;
        let body = Self::adapt(Self::body(&markdown), package);
        Some(body.replace("$ARGUMENTS", &Self::words(self.args).join(" ")))
    }

    fn plugin(&self, template: &str) -> String {
        if self.args.is_empty() {
            template.to_owned()
        } else {
            format!("{template}\n\n{}", self.args)
        }
    }

    fn body(markdown: &str) -> &str {
        markdown
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---"))
            .map_or(markdown, |(_, body)| {
                body.strip_prefix('\n').unwrap_or(body)
            })
    }

    fn adapt(body: &str, package: &Path) -> String {
        body.replace("`/rx-", "`rx-")
            .replace(
                "skill://rx-cli/wrap.md",
                &package.join("skills/rx-cli/wrap.md").display().to_string(),
            )
            .replace("with the `ask` tool", "in chat")
    }

    /// Splits as Claude Code's commands do: a quoted part is one word, without its quotes.
    fn words(args: &str) -> Vec<&str> {
        let mut words = Vec::new();
        let mut rest = args.trim_start();
        while let Some(first) = rest.chars().next() {
            let quoted = matches!(first, '"' | '\'')
                .then(|| rest[1..].find(first))
                .flatten();
            let end = match quoted {
                Some(close) => {
                    words.push(&rest[1..=close]);
                    close + 2
                }
                None => {
                    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                    words.push(&rest[..end]);
                    end
                }
            };
            rest = rest[end..].trim_start();
        }
        words
    }
}

#[cfg(test)]
mod tests {
    use rexomp_agent::AgentKind;

    use super::{COMMANDS, RxCommand};

    #[test]
    fn only_a_leading_rx_name_is_a_command() {
        assert_eq!(
            RxCommand::parse("$rx-spawn fix the bug"),
            Some(RxCommand {
                name: "rx-spawn",
                args: "fix the bug",
                bare: false,
            })
        );
        assert_eq!(
            RxCommand::parse(" $rx-spawn\nfix\n").map(|command| command.args),
            Some("fix")
        );
        assert_eq!(
            RxCommand::parse("$rx-wrap"),
            Some(RxCommand {
                name: "rx-wrap",
                args: "",
                bare: false,
            })
        );
        for prompt in [
            "stop once",
            "use $rx-spawn",
            "/rx-spawn x",
            "$rx-",
            "$rx-../x",
            "$HOME",
            " rx-spawn x",
            "Rx-spawn x",
            "rx-spawn, please",
        ] {
            assert_eq!(RxCommand::parse(prompt), None, "{prompt}");
        }
    }

    #[test]
    fn a_sentence_that_starts_with_a_command_is_not_that_command() {
        let fits = |prompt: &str| {
            let command = RxCommand::parse(prompt).unwrap();
            assert!(command.bare);
            command.fits(|slug| slug == "a" || slug == "b")
        };
        for prompt in [
            "rx-wrap",
            "rx-wrap cancelled",
            "rx-reinit",
            "rx-reinit a",
            "rx-respawn a",
            "rx-respawn a b --model m",
            "rx-respawn a --effort high --model m",
            "rx-spawn is what I want to discuss",
            "rx-ask why?",
            "rx-config",
            "rx-dashboard add a clock",
            "rx-deploy-prod now",
        ] {
            assert!(fits(prompt), "{prompt}");
        }
        for prompt in [
            "rx-wrap is broken, look at the hook",
            "rx-wrap broken",
            "rx-wrap success please",
            "rx-reinit fails",
            "rx-reinit a b",
            "rx-respawn",
            "rx-respawn is broken",
            "rx-respawn --model m",
            "rx-respawn a --effort",
        ] {
            assert!(!fits(prompt), "{prompt}");
        }
    }

    #[test]
    fn only_a_known_slash_command_is_typed_another_way() {
        assert_eq!(RxCommand::typed("/rx-wrap"), Some("rx-wrap"));
        assert_eq!(
            RxCommand::typed("/rx-wrap cancelled"),
            Some("rx-wrap cancelled")
        );
        for text in [
            "/wrap",
            "/ rx-wrap",
            "rx-wrap",
            "run /rx-wrap",
            "/",
            "Rebase.",
        ] {
            assert_eq!(RxCommand::typed(text), None, "{text}");
        }
    }

    #[test]
    fn arguments_are_filled_as_claude_code_fills_them() {
        assert_eq!(
            RxCommand::words(r#"fix "the  login" 'a b' it's  --model x"#),
            ["fix", "the  login", "a b", "it's", "--model", "x"]
        );
        assert_eq!(RxCommand::words(r#"say "open"#), ["say", "\"open"]);
        assert!(RxCommand::words("  ").is_empty());
    }

    #[test]
    fn every_command_of_the_package_is_adapted_to_codex() {
        let tmp = tempfile::tempdir().unwrap();
        let package = AgentKind::Codex.agent().package(tmp.path()).unwrap();
        for name in COMMANDS {
            let body = RxCommand {
                name,
                args: "the goal",
                bare: true,
            }
            .builtin(&package)
            .unwrap();
            assert!(!body.starts_with("---"), "{name}: header kept");
            assert!(body.contains("the goal"), "{name}: arguments not filled");
            for left in ["$ARGUMENTS", "skill://", "`ask` tool", "`/rx-"] {
                assert!(!body.contains(left), "{name}: {left} left");
            }
        }
    }

    #[test]
    fn a_plugin_template_gets_its_arguments_below() {
        let run = |args| {
            RxCommand {
                name: "rx-deploy-prod",
                args,
                bare: true,
            }
            .plugin("Deploy.")
        };
        assert_eq!(run("now"), "Deploy.\n\nnow");
        assert_eq!(run(""), "Deploy.");
    }
}
