//! Mixed subagents: what an agent that may start them is told, and what refuses its native ones.

/// What a hook answers when the agent calls its harness's own subagent tool; unset where that tool
/// is allowed.
pub const NATIVE_REFUSAL_ENV: &str = "REXOMP_NATIVE_REFUSAL";
/// Set for an agent told of subagents: it also delivers the inbox of its block.
pub const CALLER_ENV: &str = "REXOMP_SUBAGENTS";
/// A subagent's own id.
pub const SUB_ENV: &str = "REXOMP_SUB";

/// The native refusal inside a subagent.
pub const NO_NESTING: &str =
    "rexomp: a subagent starts no other subagent. Do the work yourself, then answer.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rule {
    Prefer,
    Only,
    Ask,
    /// The harness's own subagents do the delegated work; these are started by name.
    Native,
}

/// Follows "Use one of …".
const BY_NAME: &str = "only when {{user_name}}, or a skill or instruction you are running, names it. Then use exactly that one, never another in its place: such a call needs no other permission.";

pub struct Entry<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub write: bool,
    /// Never started on the caller's own initiative.
    pub explicit: bool,
}

/// The subagents an agent may start, at least one.
pub struct Subagents<'a> {
    pub rule: Rule,
    pub entries: Vec<Entry<'a>>,
    /// The caller cannot change this folder, so none of them can.
    pub read_only: bool,
}

impl Subagents<'_> {
    /// The section of the caller's prompt, with the prompt's own placeholders.
    pub(crate) fn section(&self) -> String {
        let (apart, listed): (Vec<_>, Vec<_>) = self
            .entries
            .iter()
            .partition(|entry| entry.explicit && self.has_initiative());
        let mut rules = match self.rule {
            Rule::Ask => "- Use them only when {{user_name}} asks for one.".to_owned(),
            Rule::Native => format!(
                "- Delegate on your own initiative to the subagents of your own tools, whenever a piece of the work deserves it.\n- Use one of the subagents above {BY_NAME}"
            ),
            Rule::Prefer | Rule::Only if self.has_initiative() => {
                "- When a piece of the work fits one of these descriptions, you MUST hand it to that subagent, however small it is.".to_owned()
            }
            Rule::Prefer | Rule::Only => format!("- Use one of the subagents above {BY_NAME}"),
        };
        if self.refuses_native() {
            rules.push_str("\n- They replace the subagents of your own tools, which are refused.");
        }
        if self.read_only {
            rules.push_str("\n- They cannot change a file here, whatever their description says: a change of code or project files still goes the way your other instructions say.");
        }
        if !apart.is_empty() {
            rules.push_str(&format!(
                "\n- Use one of the subagents below {BY_NAME}\n{}",
                self.list(&apart, "  ")
            ));
        }
        include_str!("../../../omp-extension/prompts/subagents.md")
            .replace("{{subagent_list}}", &self.list(&listed, ""))
            .replace("{{subagent_rules}}", &rules)
    }

    fn list(&self, entries: &[&Entry<'_>], indent: &str) -> String {
        entries
            .iter()
            .map(|entry| {
                let limit = if entry.write && !self.read_only {
                    ""
                } else {
                    " (read-only)"
                };
                format!("{indent}- `{}`{limit}: {}", entry.name, entry.description)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Whether the caller must start some of them by itself.
    fn has_initiative(&self) -> bool {
        matches!(self.rule, Rule::Prefer | Rule::Only)
            && self.entries.iter().any(|entry| !entry.explicit)
    }

    /// Whether the caller's native subagents are off: never when nothing would replace them.
    fn refuses_native(&self) -> bool {
        self.rule == Rule::Only && self.has_initiative()
    }

    /// The refusal of the caller's native subagent tool, with `bin` as agents run it.
    pub fn native_refusal(&self, bin: &str) -> Option<String> {
        self.refuses_native().then(|| {
            let list = self
                .entries
                .iter()
                .filter(|entry| !entry.explicit)
                .map(|entry| format!("`{}` ({})", entry.name, entry.description))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "rexomp: your own subagents are off here. Hand this work to one of these with `{bin} sub <name> --title \"<title>\" \"<task>\"`: {list}. Then end your turn: a ping brings the answer."
            )
        })
    }
}

/// What a subagent may change.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    ReadOnly,
    /// The main checkout, whose git state is the user's.
    Checkout,
    Worktree,
}

/// The part of a subagent's prompt that is its own.
#[derive(Clone, Copy)]
pub struct SubVars<'a> {
    pub name: &'a str,
    pub access: Access,
    /// `subagents.<name>.prompt`; empty for none.
    pub instructions: &'a str,
}

impl SubVars<'_> {
    pub(crate) fn access_text(&self) -> &'static str {
        match self.access {
            Access::ReadOnly => {
                "- You are read-only: never change, create or delete a file of this folder, with a tool or a shell command, and never touch its git state. Scratch files go to `/tmp`. If the task needs a change, describe it exactly in your answer."
            }
            Access::Checkout => concat!(
                "- Others work in this folder at the same time: never revert, stash, reset or reformat changes that are not yours.\n",
                "- Never commit, push, switch branches or otherwise change git state: {{user_name}} handles git here."
            ),
            Access::Worktree => concat!(
                "- Others work in this folder at the same time: never revert, stash, reset or reformat changes that are not yours.\n",
                "- Never commit, push, switch branches or otherwise change git state unless your task says so."
            ),
        }
    }
}
