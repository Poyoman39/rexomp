//! Mixed subagents: what an agent that may start them is told, and what refuses its native ones.

/// What a hook answers when the agent calls its harness's own subagent tool; unset where that tool
/// is allowed.
pub const NATIVE_REFUSAL_ENV: &str = "REXOMP_NATIVE_REFUSAL";
/// Set for an agent told of subagents: it also delivers the inbox of its block.
pub const CALLER_ENV: &str = "REXOMP_SUBAGENTS";
/// A subagent's own id.
pub const SUB_ENV: &str = "REXOMP_SUB";

/// The role prompt of a native subagent, under the user's overrides for `sub`.
pub const NATIVE_TEMPLATE: &str = include_str!("../../../omp-extension/prompts/native_sub.md");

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
    /// A type of the caller's own subagent tool.
    pub native: bool,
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
        let (apart, listed): (Vec<_>, Vec<_>) =
            self.entries.iter().partition(|entry| self.is_apart(entry));
        let mut rules = match self.rule {
            Rule::Ask => "- Use them only when {{user_name}} asks for one.".to_owned(),
            Rule::Native if self.is_native_free() => {
                "- Delegate on your own initiative to the subagents of your own tools, those above included, whenever a piece of the work deserves it.".to_owned()
            }
            Rule::Native => format!(
                "- Delegate on your own initiative to the subagents of your own tools, whenever a piece of the work deserves it.\n- Use one of the subagents above {BY_NAME}"
            ),
            Rule::Prefer | Rule::Only if self.has_initiative() => {
                "- When a piece of the work fits one of these descriptions, you MUST hand it to that subagent, however small it is.".to_owned()
            }
            Rule::Prefer | Rule::Only => format!("- Use one of the subagents above {BY_NAME}"),
        };
        if self.refuses_native() {
            rules.push_str(if self.has_native() {
                "\n- They replace every other subagent of your own tools: those are refused."
            } else {
                "\n- They replace the subagents of your own tools, which are refused."
            });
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
        let template = if !self.has_native() {
            include_str!("../../../omp-extension/prompts/subagents.md")
        } else if self.is_mixed() {
            include_str!("../../../omp-extension/prompts/subagents_mixed.md")
        } else {
            include_str!("../../../omp-extension/prompts/subagents_native.md")
        };
        template
            .replace("{{subagent_list}}", &self.list(&listed, ""))
            .replace("{{subagent_rules}}", &rules)
    }

    fn list(&self, entries: &[&Entry<'_>], indent: &str) -> String {
        entries
            .iter()
            .map(|entry| {
                let native = entry.native && self.is_mixed();
                let limit = match (native, entry.write && !self.read_only) {
                    (false, true) => "",
                    (false, false) => " (read-only)",
                    (true, true) => " (native)",
                    (true, false) => " (native, read-only)",
                };
                format!("{indent}- `{}`{limit}: {}", entry.name, entry.description)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn has_native(&self) -> bool {
        self.entries.iter().any(|entry| entry.native)
    }

    /// Whether some are native and some are not.
    fn is_mixed(&self) -> bool {
        self.has_native() && self.has_sub()
    }

    /// Whether some are started with `rexomp sub`.
    pub fn has_sub(&self) -> bool {
        self.entries.iter().any(|entry| !entry.native)
    }

    /// Whether `native` lets the caller start some of them by itself.
    fn is_native_free(&self) -> bool {
        self.rule == Rule::Native
            && self
                .entries
                .iter()
                .any(|entry| entry.native && !entry.explicit)
    }

    /// Listed under the by-name rule, below those the caller starts by itself.
    fn is_apart(&self, entry: &Entry<'_>) -> bool {
        (entry.explicit && self.has_initiative())
            || (self.is_native_free() && (entry.explicit || !entry.native))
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

    /// The refusal of the caller's native subagents but those listed, with `bin` as agents run it.
    pub fn native_refusal(&self, bin: &str) -> Option<String> {
        self.refuses_native().then(|| {
            let list = |native: bool| {
                self.entries
                    .iter()
                    .filter(|entry| !entry.explicit && entry.native == native)
                    .map(|entry| format!("`{}` ({})", entry.name, entry.description))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let (natives, subs) = (list(true), list(false));
            let command = format!("`{bin} sub <name> --title \"<title>\" \"<task>\"`");
            if natives.is_empty() {
                return format!(
                    "rexomp: your own subagents are off here. Hand this work to one of these with {command}: {subs}. Then end your turn: a ping brings the answer."
                );
            }
            let mut refusal = format!(
                "rexomp: this subagent of your own tools is off here. Hand this work to one of these with the same tool: {natives}."
            );
            if !subs.is_empty() {
                refusal.push_str(&format!(
                    " Or to one of these with {command}: {subs}; then end your turn, a ping brings the answer."
                ));
            }
            refusal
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
