use super::actions;
use super::{Entry, WorktreeRow};
use crate::rex::{self, Window};
use crate::session::State;
use crate::{git, session, worktree};
use std::collections::BTreeMap;
use std::iter;
use std::path::Path;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Working,
    Waiting,
    Finished,
    Open,
    NoTab,
    Removed,
}

impl Group {
    fn of(entry: &Entry) -> Group {
        match (&entry.worktree, &entry.tab, entry.state) {
            (None, _, _) => Group::Removed,
            (Some(_), None, _) => Group::NoTab,
            (Some(_), Some(_), Some(State::Working)) => Group::Working,
            (Some(_), Some(_), Some(State::Waiting)) => Group::Waiting,
            (Some(_), Some(_), Some(State::Finished)) => Group::Finished,
            (Some(_), Some(_), None) => Group::Open,
        }
    }

    fn get_heading(&self) -> &'static str {
        match self {
            Group::Working => "Working",
            Group::Waiting => "Waiting",
            Group::Finished => "Finished",
            Group::Open => "Open",
            Group::NoTab => "No tab",
            Group::Removed => "Removed",
        }
    }
}

pub(super) fn group(entries: Vec<Entry>) -> Vec<WorktreeRow> {
    entries
        .into_iter()
        .fold(BTreeMap::<Group, Vec<Entry>>::new(), |mut groups, entry| {
            groups.entry(Group::of(&entry)).or_default().push(entry);
            groups
        })
        .into_iter()
        .flat_map(|(group, entries)| {
            iter::once(WorktreeRow::Heading(group.get_heading().to_owned()))
                .chain(entries.into_iter().map(WorktreeRow::Entry))
        })
        .collect()
}

fn has_work_block(window: &Window, blocks: &[rex::Block]) -> bool {
    blocks
        .iter()
        .any(|block| block.label == "Work" && block.window_id == window.window_id)
}

pub(super) fn read_entries() -> Result<Vec<Entry>, String> {
    let worktrees = git::worktrees().map_err(|error| error.to_string())?;
    let windows = rex::windows().unwrap_or_default();
    let blocks = rex::blocks().unwrap_or_default();
    let main = worktrees
        .first()
        .and_then(|worktree| worktree.branch.clone());
    let configs = git::get_all_branch_configs();
    let opened: Vec<Entry> = worktrees
        .into_iter()
        .skip(1)
        .map(|worktree| {
            let branch = actions::name(&worktree);
            let branch_configs = configs.get(&branch);
            let stored = branch_configs.and_then(|values| values.get(git::TAB));
            let prepared = branch_configs
                .and_then(|values| values.get(git::PREPARED))
                .is_some_and(|value| value == "true");
            let tab = worktree::find_tab(&branch, stored.map(String::as_str), prepared, &windows)
                .map(|window| window.window_id.clone());
            let state = tab
                .as_ref()
                .and_then(|_| session::read_state(Path::new(&worktree.path)));
            let diffstat = main
                .as_deref()
                .and_then(|main| git::diffstat(&worktree.path, main));
            let usage = session::read_usage(Path::new(&worktree.path))
                .map(|usage| session::to_usage_text(&usage));
            let behind = main
                .as_deref()
                .and_then(|main| git::behind(&worktree.path, main))
                .unwrap_or(0);
            let task = matches!(state, Some(State::Working))
                .then(|| session::read_todo(Path::new(&worktree.path)))
                .flatten()
                .and_then(|items| {
                    items
                        .into_iter()
                        .find(|item| item.status == "in_progress")
                        .map(|item| item.content)
                });
            Entry {
                branch,
                worktree: Some(worktree),
                tab,
                state,
                diffstat,
                usage,
                behind,
                task,
            }
        })
        .collect();
    let removed: Vec<Entry> = windows
        .iter()
        .filter(|window| has_work_block(window, &blocks))
        .filter(|window| {
            !opened
                .iter()
                .any(|entry| entry.tab.as_ref() == Some(&window.window_id))
        })
        .map(|window| Entry {
            branch: worktree::to_branch(&window.label),
            worktree: None,
            tab: Some(window.window_id.clone()),
            state: None,
            diffstat: None,
            usage: None,
            behind: 0,
            task: None,
        })
        .collect();
    Ok(opened.into_iter().chain(removed).collect())
}
