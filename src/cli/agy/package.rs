//! What agy loads for one session (`--add-dir`): rexomp's hooks, the role prompt as rules and the
//! `/rx-*` commands as skills. Real files: agy ignores links that leave the folder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rexomp_plugin::host::SlashCommand;
use serde_json::{Value, json};

/// agy cuts a rule file above 24,000 bytes, without a word.
const RULE_MAX: usize = 24_000;
const RULE_HEAD: &str = "---\ntrigger: always_on\n---\n";
const REFUSED: &str = "rexomp: the write guard could not run; refused.";

pub(super) struct Package<'a> {
    pub(super) bin: &'a Path,
    pub(super) prompt: &'a str,
    /// The files shared with Claude Code.
    pub(super) shared: &'a Path,
    pub(super) commands: &'a [SlashCommand],
}

impl Package<'_> {
    /// Replaces the package of an earlier launch in `folder`.
    pub(super) fn write(&self, folder: &Path) -> io::Result<PathBuf> {
        let next = folder.join("package.next");
        remove(&next)?;
        let root = next.join(".agents");
        let rules = root.join("rules");
        fs::create_dir_all(&rules)?;
        fs::write(root.join("hooks.json"), hooks(self.bin).to_string())?;
        for (index, rule) in split_rules(self.prompt).iter().enumerate() {
            fs::write(
                rules.join(format!("rexomp-{:02}.md", index + 1)),
                format!("{RULE_HEAD}{rule}"),
            )?;
        }
        for (name, text) in self.skills()? {
            let skill = root.join("skills").join(name);
            fs::create_dir_all(&skill)?;
            fs::write(skill.join("SKILL.md"), text)?;
        }
        let package = folder.join("package");
        remove(&package)?;
        fs::rename(&next, &package)?;
        package.canonicalize()
    }

    fn skills(&self) -> io::Result<Vec<(String, String)>> {
        let wrap = self.shared.join("skills/rx-cli/wrap.md");
        let mut skills = Vec::new();
        for entry in fs::read_dir(self.shared.join("rx-commands"))? {
            let path = entry?.path();
            let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let markdown = fs::read_to_string(&path)?;
            let (description, body) = front_matter(&markdown);
            let body = body
                .replace("skill://rx-cli/wrap.md", &wrap.display().to_string())
                .replace("with the `ask` tool", "in chat")
                .replace("$ARGUMENTS", &arguments(name));
            skills.push((name.to_owned(), skill(name, description, &body)));
        }
        skills.extend(self.commands.iter().map(|command| {
            let body = format!("{}\n\n{}", command.template, arguments(&command.name));
            (
                command.name.clone(),
                skill(&command.name, &command.description, &body),
            )
        }));
        Ok(skills)
    }
}

fn remove(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// agy lets a tool call through when its hook crashes, so the shell answers for it. A hook that
/// hangs ends itself before agy's timeout.
fn hooks(bin: &Path) -> Value {
    let run = format!(
        "'{}' _agy-hook",
        bin.to_string_lossy().replace('\'', "'\\''")
    );
    let refusal = json!({"decision": "deny", "reason": REFUSED});
    let guarded = format!("{run} || printf '%s' '{refusal}'");
    let hook = |command: &str, timeout: u32| json!([{"command": command, "timeout": timeout}]);
    json!({"rexomp": {
        "SessionStart": hook(&run, 10),
        "PreInvocation": hook(&run, 10),
        "PreToolUse": [{"matcher": "*", "hooks": hook(&guarded, 5)}],
        "PostToolUse": [{"matcher": "*", "hooks": hook(&run, 5)}],
        "Stop": hook(&run, 10),
    }})
}

/// The prompt in parts agy keeps whole, cut after a line; a line longer than a part is cut too.
fn split_rules(prompt: &str) -> Vec<&str> {
    let max = RULE_MAX - RULE_HEAD.len() - 1;
    let mut parts = Vec::new();
    let mut rest = prompt;
    while rest.len() > max {
        let head = &rest[..rest.floor_char_boundary(max)];
        let end = head.rfind('\n').map_or(head.len(), |at| at + 1);
        let (part, tail) = rest.split_at(end);
        parts.push(part);
        rest = tail;
    }
    parts.push(rest);
    parts
}

/// The description of a command file, and its text.
fn front_matter(markdown: &str) -> (&str, &str) {
    let Some((head, body)) = markdown
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
    else {
        return ("", markdown);
    };
    let description = head
        .lines()
        .find_map(|line| line.strip_prefix("description: "))
        .unwrap_or_default();
    (description, body)
}

/// agy sends the user's message and the skill together, without replacing anything in it.
fn arguments(name: &str) -> String {
    format!("(the text after `/{name}` in the user's message, empty if there is none)")
}

/// Only the user starts it: hidden from the model, it stays a `/` command.
fn skill(name: &str, description: &str, body: &str) -> String {
    let description = if description.is_empty() {
        "rexomp command"
    } else {
        description
    };
    format!(
        "---\nname: {name}\ndescription: {}\ndisable-model-invocation: true\n---\n{body}\n",
        json!(description)
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use rexomp_plugin::host::SlashCommand;

    use super::{Package, RULE_HEAD, RULE_MAX, hooks, split_rules};

    #[test]
    fn a_long_prompt_is_split_after_lines_and_nothing_is_lost() {
        let prompt = "- é line of the prompt\n".repeat(2_500);
        let parts = split_rules(&prompt);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts.concat(), prompt);
        for part in &parts {
            assert!(part.len() + RULE_HEAD.len() < RULE_MAX && part.ends_with('\n'));
        }
        assert_eq!(split_rules("short"), ["short"]);

        let line = "é".repeat(RULE_MAX);
        let parts = split_rules(&line);
        assert_eq!(parts.concat(), line);
        assert!(parts.iter().all(|part| part.len() < RULE_MAX));
    }

    #[test]
    fn a_write_guard_that_cannot_run_refuses_the_call() {
        let hooks = hooks(Path::new("/no'where/rexomp"));
        let command = hooks["rexomp"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        let output = Command::new("sh").arg("-c").arg(command).output().unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(answer["decision"], "deny");
        assert!(output.status.success());
    }

    #[test]
    fn commands_become_skills_and_an_old_package_is_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let shared = tmp.path().join("shared");
        fs::create_dir_all(shared.join("rx-commands")).unwrap();
        fs::write(
            shared.join("rx-commands/rx-wrap.md"),
            "---\ndescription: Finish: now\nargument-hint: [x]\n---\nResult: $ARGUMENTS\nRead `skill://rx-cli/wrap.md`.\n",
        )
        .unwrap();
        let commands = [SlashCommand {
            plugin: "p".to_owned(),
            name: "rx-p-do".to_owned(),
            description: String::new(),
            template: "Do it.".to_owned(),
        }];
        let write = |prompt: &str| {
            Package {
                bin: Path::new("/bin/rexomp"),
                prompt,
                shared: &shared,
                commands: &commands,
            }
            .write(tmp.path())
            .unwrap()
        };
        let long = "line\n".repeat(10_000);
        let package = write(&long);
        assert!(package.join(".agents/rules/rexomp-03.md").is_file());
        assert_eq!(write("short"), package);
        let read = |path: &str| fs::read_to_string(package.join(".agents").join(path)).unwrap();
        assert_eq!(read("rules/rexomp-01.md"), format!("{RULE_HEAD}short"));
        assert!(!package.join(".agents/rules/rexomp-02.md").exists());

        let wrap = read("skills/rx-wrap/SKILL.md");
        assert!(wrap.starts_with(
            "---\nname: rx-wrap\ndescription: \"Finish: now\"\ndisable-model-invocation: true\n---\nResult: (the text after `/rx-wrap`"
        ));
        assert!(wrap.contains(&format!("`{}/skills/rx-cli/wrap.md`", shared.display())));
        assert!(read("skills/rx-p-do/SKILL.md").contains("Do it.\n\n(the text after `/rx-p-do`"));
    }
}
