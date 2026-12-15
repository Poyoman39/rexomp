use std::fs;
use std::io;
use std::iter;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use clap::ValueEnum;
use rexomp_client::editor::Editor;
use rexomp_client::lifecycle::{Console, Ctx, Failure};
use rexomp_config::Config;
use rexomp_domain::ports::{Git, PortResult, PrState, Status};
use rexomp_domain::state::{RexompTab, RexompTabStatus};
use rexomp_exec::Detached;
use rexomp_gh::{DraftThread, GhCli, PrRef};
use rexomp_git::GitCli;
use rexomp_store::paths::StateDir;
use serde::Deserialize;
use serde_json::{Value, json};

use super::review_hunks::{
    DiffFile, Side, build_origins, find_github_line, parse_diff, remap_threads,
};
use super::shared::Shared;

const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "svg"];
const IMAGE_LIMIT: u64 = 20 * 1024 * 1024;
const INSTALL: &str = "cargo install --git https://github.com/Poyoman39/dinoculus --locked";
const LOAD_VERSION: u64 = 1;
const NAMED_LOAD_VERSION: u64 = 2;
const LOCAL_DIFF: &str = "Local";
const BOTH_DIFF: &str = "Both";
const PR_DIFF: &str = "PR";

#[derive(Clone, Copy, ValueEnum)]
pub enum SelectedDiff {
    Pr,
    Both,
}

impl SelectedDiff {
    fn name(self) -> &'static str {
        match self {
            SelectedDiff::Pr => PR_DIFF,
            SelectedDiff::Both => BOTH_DIFF,
        }
    }

    fn flag(self) -> &'static str {
        match self {
            SelectedDiff::Pr => "pr",
            SelectedDiff::Both => "both",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Target {
    Worktree(PathBuf),
    Pr(PrRef),
}

impl Target {
    fn parse(text: &str, rexomp_tabs: &[RexompTab]) -> Target {
        PrRef::parse(text).map_or_else(
            || {
                let path = rexomp_tabs
                    .iter()
                    .find(|w| w.slug == text)
                    .map_or(text, |w| w.worktree.as_str());
                Target::Worktree(canonical(Path::new(path)))
            },
            Target::Pr,
        )
    }

    fn argument(&self) -> String {
        match self {
            Target::Worktree(path) => path.display().to_string(),
            Target::Pr(pr) => pr.url(),
        }
    }
}

struct ChangedFile {
    path: String,
    old: Option<String>,
    new: bool,
}

struct WorktreeReview<'a> {
    worktree: &'a Path,
    untracked: &'a [String],
    branch: String,
    base: String,
    name: String,
}

struct WorktreeDiff {
    diff: String,
    images: Vec<Value>,
}

struct NamedLoad<'a> {
    name: &'a str,
    branch: &'a str,
    base: &'a str,
    pushed: &'a str,
    pr: &'a PrRef,
    local: WorktreeDiff,
    both: Option<WorktreeDiff>,
    pr_diff: String,
    threads: Vec<Value>,
    selected: Option<SelectedDiff>,
}

#[derive(Deserialize)]
struct Submission {
    event: Option<String>,
    #[serde(default)]
    comments: Vec<DraftComment>,
    #[serde(default)]
    replies: Vec<Reply>,
}

#[derive(Deserialize, Clone)]
struct DraftComment {
    path: String,
    line: u64,
    side: String,
    quote: String,
    body: String,
    #[serde(default)]
    diff: Option<String>,
}

#[derive(Deserialize)]
struct Reply {
    thread: String,
    body: String,
}

pub(super) fn open(
    ctx: &Ctx<'_>,
    config: &Config,
    target: Option<String>,
    selected: Option<SelectedDiff>,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    let state = ctx.state()?;
    let target = match target.or_else(|| ctx.env.slug.clone()) {
        Some(text) => Target::parse(&text, &state.rexomp_tabs),
        None => {
            let cwd = std::env::current_dir().map_err(|e| Failure::new(1, e.to_string()))?;
            state
                .rexomp_tabs
                .iter()
                .filter(|w| w.status != RexompTabStatus::Wrapped)
                .map(|w| canonical(Path::new(&w.worktree)))
                .find(|worktree| cwd.starts_with(worktree))
                .map(Target::Worktree)
                .ok_or_else(|| {
                    Failure::new(1, "no rexompTab holds the current directory: pass its slug")
                })?
        }
    };
    let cwd = match &target {
        Target::Worktree(path) if path.is_dir() => path.clone(),
        Target::Worktree(path) => {
            return Err(Failure::new(
                1,
                format!("no rexompTab or worktree {}", path.display()),
            ));
        }
        Target::Pr(_) => ctx.root.clone(),
    };
    let Some(dinoculus) = find_dinoculus() else {
        let app = open_fallback(ctx, config, &target)?;
        console.out(&format!(
            "dinoculus is not installed ({INSTALL}); opened {} in {app} instead",
            target.argument()
        ));
        return Ok(ExitCode::SUCCESS);
    };
    let (program, args) = match &target {
        Target::Worktree(_) => (
            ctx.env.bin.clone(),
            ["_review-run".to_owned(), target.argument()]
                .into_iter()
                .chain(
                    selected
                        .into_iter()
                        .flat_map(|selected| ["--diff".to_owned(), selected.flag().to_owned()]),
                )
                .collect::<Vec<_>>(),
        ),
        Target::Pr(_) => (
            dinoculus,
            vec![
                "--load".to_owned(),
                build_load_command(ctx, &target, selected),
                "--submit".to_owned(),
                build_submit_command(ctx, &target),
            ],
        ),
    };
    ctx.dir.create()?;
    Detached::spawn(
        &program,
        &args,
        &[],
        &cwd,
        &ctx.dir.logs().join("dinoculus.log"),
    )
    .map_err(|e| Failure::new(1, format!("dinoculus did not start: {e}")))?;
    console.out(&format!("opened dinoculus on {}", target.argument()));
    Ok(ExitCode::SUCCESS)
}

pub(super) fn run(
    ctx: &Ctx<'_>,
    target: &str,
    selected: Option<SelectedDiff>,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    let state = ctx.state()?;
    let target = Target::parse(target, &state.rexomp_tabs);
    let Target::Worktree(worktree) = &target else {
        return Err(Failure::new(1, "_review-run reviews a worktree"));
    };
    let dinoculus = find_dinoculus()
        .ok_or_else(|| Failure::new(1, format!("dinoculus is not installed ({INSTALL})")))?;
    let owner = find_owner(&state.rexomp_tabs, worktree);
    let submit = find_known_pr(owner).map(|_| build_submit_command(ctx, &target));
    let output = Command::new(&dinoculus)
        .args([
            "--load",
            &build_load_command(ctx, &target, selected),
            "--stdout",
        ])
        .args(
            submit
                .iter()
                .flat_map(|submit| ["--submit", submit.as_str()]),
        )
        .current_dir(worktree)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| Failure::new(1, format!("dinoculus did not start: {e}")))?;
    let text = String::from_utf8_lossy(&output.stdout);
    if text.trim().is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    let submission: Submission = serde_json::from_str(&text)
        .map_err(|e| Failure::new(1, format!("bad review submission: {e}")))?;
    let status = send_feedback(ctx, owner, worktree, &submission)?;
    console.out(&status.unwrap_or_else(|| "no feedback to send".to_owned()));
    Ok(ExitCode::SUCCESS)
}

pub(super) fn load(
    git: &GitCli,
    gh: &GhCli,
    ctx: &Ctx<'_>,
    target: &str,
    selected: Option<SelectedDiff>,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    let state = ctx.state()?;
    let review = match Target::parse(target, &state.rexomp_tabs) {
        Target::Worktree(worktree) => load_worktree(
            git,
            gh,
            ctx,
            &worktree,
            find_owner(&state.rexomp_tabs, &worktree),
            selected,
        )?,
        Target::Pr(pr) => load_pr(gh, ctx, &pr)?,
    };
    console.out(&review.to_string());
    Ok(ExitCode::SUCCESS)
}

pub(super) fn submit(
    git: &GitCli,
    gh: &GhCli,
    ctx: &Ctx<'_>,
    target: &str,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    let submission: Submission = io::read_to_string(io::stdin())
        .map_err(|e| e.to_string())
        .and_then(|text| serde_json::from_str(&text).map_err(|e| e.to_string()))
        .map_err(|e| Failure::new(1, format!("bad review submission: {e}")))?;
    let state = ctx.state()?;
    let target = Target::parse(target, &state.rexomp_tabs);
    let (repo, status) = match &target {
        Target::Worktree(worktree) => (
            worktree.clone(),
            submit_worktree(
                git,
                gh,
                ctx,
                find_owner(&state.rexomp_tabs, worktree),
                worktree,
                &submission,
            )?,
        ),
        Target::Pr(pr) => (
            ctx.root.clone(),
            submit_review(
                gh,
                &ctx.root,
                pr,
                submission.event.as_deref(),
                &submission.comments,
            )?,
        ),
    };
    submission
        .replies
        .iter()
        .try_for_each(|reply| gh.reply_to_thread(&repo, &reply.thread, &reply.body))?;
    console
        .out(&status.unwrap_or_else(|| format!("replied on {} threads", submission.replies.len())));
    Ok(ExitCode::SUCCESS)
}

fn build_load_command(ctx: &Ctx<'_>, target: &Target, selected: Option<SelectedDiff>) -> String {
    let diff = selected.map_or_else(String::new, |selected| {
        format!(" --diff {}", selected.flag())
    });
    format!(
        "{} _review-load {}{diff}",
        Shared::quote(&ctx.env.bin.to_string_lossy()),
        Shared::quote(&target.argument())
    )
}

fn build_submit_command(ctx: &Ctx<'_>, target: &Target) -> String {
    format!(
        "{} _review-submit {}",
        Shared::quote(&ctx.env.bin.to_string_lossy()),
        Shared::quote(&target.argument())
    )
}

pub(super) fn find_dinoculus() -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join("dinoculus"))
            .find(|file| file.is_file())
    })
}

fn open_fallback(ctx: &Ctx<'_>, config: &Config, target: &Target) -> Result<String, Failure> {
    match target {
        Target::Worktree(path) => {
            let editor = Editor::from_config(config).map_err(|e| Failure::new(1, e))?;
            editor
                .open(path, path, &ctx.dir.logs().join("editor.log"))
                .map_err(|e| Failure::new(1, e))?;
            Ok(editor.name)
        }
        Target::Pr(pr) => {
            Shared::open_url(&format!("{}/files", pr.url())).map_err(|e| Failure::new(1, e))?;
            Ok("the browser".to_owned())
        }
    }
}

fn find_owner<'a>(rexomp_tabs: &'a [RexompTab], worktree: &Path) -> Option<&'a RexompTab> {
    rexomp_tabs
        .iter()
        .filter(|w| w.status != RexompTabStatus::Wrapped)
        .find(|w| canonical(Path::new(&w.worktree)) == worktree)
}

fn load_worktree(
    git: &GitCli,
    gh: &GhCli,
    ctx: &Ctx<'_>,
    worktree: &Path,
    owner: Option<&RexompTab>,
    selected: Option<SelectedDiff>,
) -> Result<Value, Failure> {
    let status = git.review_status(worktree)?;
    let branch = find_branch(&status);
    let review = WorktreeReview {
        worktree,
        untracked: &status.untracked,
        base: find_base(ctx, worktree, owner)?,
        name: owner.map_or_else(|| branch.clone(), |w| w.slug.clone()),
        branch,
    };
    let found = ctx.gh.pr_for_branch(worktree, &review.branch);
    let known = found.is_err().then(|| find_known_pr(owner)).flatten();
    let pr = found.ok().flatten();
    let open = pr
        .as_ref()
        .filter(|pr| pr.state == PrState::Open)
        .and_then(|pr| PrRef::parse(&pr.url).map(|open| (open, pr.head.as_str())));
    match (open, known) {
        (Some((open, head)), _) => load_named(git, gh, ctx, &review, &open, head, selected),
        (None, Some(known)) => load_named(
            git,
            gh,
            ctx,
            &review,
            &known,
            &to_pushed(&review.branch),
            selected,
        )
        .or_else(|_| load_single(git, gh, ctx, &review, !status.clean(), None)),
        (None, None) => load_single(
            git,
            gh,
            ctx,
            &review,
            !status.clean(),
            pr.and_then(|pr| PrRef::parse(&pr.url)),
        ),
    }
}

fn find_known_pr(owner: Option<&RexompTab>) -> Option<PrRef> {
    owner
        .and_then(|w| w.pr.as_ref())
        .and_then(|pr| PrRef::parse(&pr.url))
}

fn load_single(
    git: &GitCli,
    gh: &GhCli,
    ctx: &Ctx<'_>,
    review: &WorktreeReview<'_>,
    local: bool,
    pr: Option<PrRef>,
) -> Result<Value, Failure> {
    let from = find_from(git, review, local)?;
    let changes = build_worktree_diff(git, ctx.dir, review, &from)?;
    let threads = pr
        .as_ref()
        .and_then(|pr| gh.review_threads(review.worktree, pr).ok())
        .unwrap_or_default();
    let name = &review.name;
    Ok(json!({
        "version": LOAD_VERSION,
        "title": review.branch,
        "mode": {
            "label": format!("🦖 Agent · {name}"),
            "accent": "violet",
            "empty_hint": format!("Click a line to comment. Feedback goes to {name}."),
            "submit_label": "Send feedback",
            "events": [],
            "outputs": pr.as_ref().map(|_| build_outputs()),
        },
        "refs": { "head": review.branch, "base": if local { "HEAD" } else { review.base.as_str() } },
        "link": pr.as_ref().map(build_link),
        "diff": changes.diff,
        "threads": threads.iter().map(to_thread).collect::<Vec<_>>(),
        "images": changes.images,
    }))
}

fn load_named(
    git: &GitCli,
    gh: &GhCli,
    ctx: &Ctx<'_>,
    review: &WorktreeReview<'_>,
    pr: &PrRef,
    head: &str,
    selected: Option<SelectedDiff>,
) -> Result<Value, Failure> {
    let worktree = review.worktree;
    let pushed = to_pushed(&review.branch);
    let pushed_sha = find_pr_head(ctx.git, worktree, head)?;
    let local = build_worktree_diff(git, ctx.dir, review, &pushed_sha)?;
    let both = if local.diff.is_empty() {
        None
    } else {
        let merge_base = git.merge_base(worktree, "HEAD", &review.base)?;
        Some(build_worktree_diff(git, ctx.dir, review, &merge_base)?)
    };
    let pr_diff = gh.pr_diff(worktree, &pr.url())?;
    let threads = gh
        .review_threads(worktree, pr)
        .map(|threads| threads.iter().map(to_thread).collect())
        .unwrap_or_default();
    Ok(build_named_load(NamedLoad {
        name: &review.name,
        branch: &review.branch,
        base: &review.base,
        pushed: &pushed,
        pr,
        local,
        both,
        pr_diff,
        threads,
        selected,
    }))
}

fn build_named_load(load: NamedLoad<'_>) -> Value {
    let name = load.name;
    let number = load.pr.number;
    let both = load.both.map(|both| {
        let local_files = parse_diff(&load.local.diff);
        let origins = build_origins(
            &parse_diff(&both.diff),
            &local_files,
            &parse_diff(&load.pr_diff),
        );
        json!({
            "name": BOTH_DIFF,
            "refs": { "head": "working tree", "base": load.base },
            "diff": both.diff,
            "images": both.images,
            "threads": remap_threads(&load.threads, &local_files),
            "origins": origins,
        })
    });
    let pr = json!({
        "name": PR_DIFF,
        "refs": { "head": load.branch, "base": load.base },
        "diff": load.pr_diff,
        "threads": load.threads,
    });
    let diffs = match both {
        None => vec![pr],
        Some(both) => {
            let local = json!({
                "name": LOCAL_DIFF,
                "refs": { "head": "working tree", "base": load.pushed },
                "diff": load.local.diff,
                "images": load.local.images,
            });
            vec![pr, local, both]
        }
    };
    let selected = load
        .selected
        .map(SelectedDiff::name)
        .filter(|name| diffs.iter().any(|diff| diff["name"] == *name));
    json!({
        "version": NAMED_LOAD_VERSION,
        "title": load.branch,
        "mode": {
            "label": format!("🦖 Agent · {name}"),
            "accent": "violet",
            "empty_hint": format!("Click a line to comment. On submit, pick where feedback goes: {name}, a GitHub review on #{number}, or both."),
            "submit_label": "Send feedback",
            "events": ["COMMENT", "REQUEST_CHANGES"],
            "outputs": build_outputs(),
        },
        "link": build_link(load.pr),
        "diffs": diffs,
        "selected": selected,
    })
}

fn build_outputs() -> Value {
    json!({ "stdout": "omp", "submit": "GitHub" })
}

fn find_branch(status: &Status) -> String {
    status.branch.clone().unwrap_or_else(|| "HEAD".to_owned())
}

fn find_base(ctx: &Ctx<'_>, worktree: &Path, owner: Option<&RexompTab>) -> Result<String, Failure> {
    match owner {
        Some(w) => Ok(w.base.clone()),
        None => Ok(ctx.git.default_base(worktree)?),
    }
}

fn to_pushed(branch: &str) -> String {
    format!("origin/{branch}")
}

fn find_from(git: &GitCli, review: &WorktreeReview<'_>, local: bool) -> Result<String, Failure> {
    if local {
        Ok(git.rev_parse(review.worktree, &["HEAD"])?.trim().to_owned())
    } else {
        Ok(git.merge_base(review.worktree, "HEAD", &review.base)?)
    }
}

fn find_pr_head(git: &dyn Git, worktree: &Path, head: &str) -> Result<String, Failure> {
    match git.rev(worktree, head)? {
        Some(sha) => Ok(sha),
        None => {
            git.fetch(worktree, head, false);
            git.rev(worktree, head)?
                .ok_or_else(|| Failure::new(1, format!("PR head {head} is not on origin")))
        }
    }
}

fn build_worktree_diff(
    git: &GitCli,
    dir: &StateDir,
    review: &WorktreeReview<'_>,
    from: &str,
) -> Result<WorktreeDiff, Failure> {
    Ok(WorktreeDiff {
        diff: build_diff(git, review.worktree, review.untracked, from)?,
        images: build_images(git, dir, review.worktree, review.untracked, from)?,
    })
}

fn build_diff(
    git: &GitCli,
    worktree: &Path,
    untracked: &[String],
    from: &str,
) -> Result<String, Failure> {
    let added = untracked
        .iter()
        .map(|path| git.diff_new_file(worktree, path))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(iter::once(git.diff(worktree, from)?).chain(added).collect())
}

fn build_images(
    git: &GitCli,
    dir: &StateDir,
    worktree: &Path,
    untracked: &[String],
    from: &str,
) -> Result<Vec<Value>, Failure> {
    let added = untracked.iter().map(|path| ChangedFile {
        path: path.clone(),
        old: None,
        new: true,
    });
    Ok(parse_name_status(&git.diff_names(worktree, from)?)
        .into_iter()
        .chain(added)
        .filter(|file| is_image(&file.path))
        .map(|file| {
            let old = file.old.as_deref().and_then(|old| {
                cache_file(dir, from, old, |into| {
                    git.show_to(worktree, from, old, into)
                })
            });
            let new = Some(worktree.join(&file.path))
                .filter(|path| file.new && fits(path))
                .map(|path| path.display().to_string());
            json!({ "path": file.path, "old": old, "new": new })
        })
        .collect())
}

fn load_pr(gh: &GhCli, ctx: &Ctx<'_>, pr: &PrRef) -> Result<Value, Failure> {
    let repo = ctx.root.as_path();
    let url = pr.url();
    let view = gh.pr_view(repo, &url)?;
    let diff = gh.pr_diff(repo, &url)?;
    let threads = gh.review_threads(repo, pr)?;
    let field = |key: &str| view[key].as_str().unwrap_or_default();
    let author = view["author"]["login"].as_str().unwrap_or("ghost");
    let images = gh
        .compare(repo, pr, field("baseRefOid"), field("headRefOid"))
        .map(|comparison| fetch_pr_images(gh, ctx.dir, repo, pr, &comparison, field("headRefOid")))
        .unwrap_or_default();
    let number = pr.number;
    Ok(json!({
        "version": LOAD_VERSION,
        "title": format!("#{number} {}", field("title")),
        "mode": {
            "label": format!("GitHub · #{number} by {author}"),
            "accent": "green",
            "empty_hint": format!("Click a line to comment. Comments become a GitHub review on #{number}."),
            "submit_label": "Submit review",
            "events": ["COMMENT", "REQUEST_CHANGES"],
        },
        "refs": { "head": field("headRefName"), "base": field("baseRefName") },
        "link": build_link(pr),
        "diff": diff,
        "threads": threads.iter().map(to_thread).collect::<Vec<_>>(),
        "images": images,
    }))
}

fn fetch_pr_images(
    gh: &GhCli,
    dir: &StateDir,
    repo: &Path,
    pr: &PrRef,
    comparison: &Value,
    head: &str,
) -> Vec<Value> {
    let base = comparison["merge_base"].as_str().unwrap_or_default();
    comparison["files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(to_changed_file)
        .filter(|file| is_image(&file.path))
        .map(|file| {
            let fetch = |sha: &str, path: &str| {
                cache_file(dir, sha, path, |into| {
                    gh.fetch_file(repo, pr, path, sha, into)
                })
            };
            let old = file.old.as_deref().and_then(|old| fetch(base, old));
            let new = file.new.then(|| fetch(head, &file.path)).flatten();
            json!({ "path": file.path, "old": old, "new": new })
        })
        .collect()
}

fn to_changed_file(file: &Value) -> ChangedFile {
    let path = file["filename"].as_str().unwrap_or_default().to_owned();
    let status = file["status"].as_str().unwrap_or_default();
    ChangedFile {
        old: match status {
            "added" => None,
            "renamed" | "copied" => file["previous_filename"].as_str().map(str::to_owned),
            _ => Some(path.clone()),
        },
        new: status != "removed",
        path,
    }
}

fn parse_name_status(text: &str) -> Vec<ChangedFile> {
    text.lines()
        .filter_map(
            |line| match line.split('\t').collect::<Vec<_>>().as_slice() {
                [_, old, path] => Some(ChangedFile {
                    path: (*path).to_owned(),
                    old: Some((*old).to_owned()),
                    new: true,
                }),
                [status, path] => Some(ChangedFile {
                    path: (*path).to_owned(),
                    old: (!status.starts_with('A')).then(|| (*path).to_owned()),
                    new: !status.starts_with('D'),
                }),
                _ => None,
            },
        )
        .collect()
}

fn is_image(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            IMAGE_EXTENSIONS
                .iter()
                .any(|image| extension.eq_ignore_ascii_case(image))
        })
}

fn fits(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|meta| meta.is_file() && meta.len() <= IMAGE_LIMIT)
}

fn cache_file(
    dir: &StateDir,
    sha: &str,
    path: &str,
    fetch: impl FnOnce(&Path) -> PortResult<()>,
) -> Option<String> {
    let file = dir
        .path()
        .join("cache")
        .join("dinoculus")
        .join(sha)
        .join(path);
    let cached = file.is_file() || fetch_into(&file, fetch);
    (cached && fits(&file)).then(|| file.display().to_string())
}

fn fetch_into(file: &Path, fetch: impl FnOnce(&Path) -> PortResult<()>) -> bool {
    let part = file.with_file_name(format!(
        "{}.part",
        file.file_name().unwrap_or_default().to_string_lossy()
    ));
    let fetched = file
        .parent()
        .is_some_and(|parent| fs::create_dir_all(parent).is_ok())
        && fetch(&part).is_ok()
        && fs::rename(&part, file).is_ok();
    fetched || {
        let _ = fs::remove_file(&part);
        false
    }
}

fn build_link(pr: &PrRef) -> Value {
    json!({ "label": format!("#{}", pr.number), "url": pr.url() })
}

fn to_thread(node: &Value) -> Value {
    let comments: Vec<Value> = node["comments"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|comment| {
            json!({
                "author": comment["author"]["login"].as_str().unwrap_or("ghost"),
                "body": comment["body"],
                "created_at": comment["createdAt"],
            })
        })
        .collect();
    json!({
        "id": node["id"],
        "path": node["path"],
        "line": node["line"],
        "side": node["diffSide"],
        "resolved": node["isResolved"],
        "comments": comments,
    })
}

fn submit_worktree(
    git: &GitCli,
    gh: &GhCli,
    ctx: &Ctx<'_>,
    owner: Option<&RexompTab>,
    worktree: &Path,
    submission: &Submission,
) -> Result<Option<String>, Failure> {
    let comments = &submission.comments;
    let is_on = |name: &str| comments.iter().any(|c| c.diff.as_deref() == Some(name));
    if !is_on(PR_DIFF) && !is_on(BOTH_DIFF) {
        return Ok(None);
    }
    let status = git.review_status(worktree)?;
    let branch = find_branch(&status);
    let (pr, head) = find_pr(ctx, owner, worktree, &branch)?;
    let (both, local) = if is_on(BOTH_DIFF) {
        let merge_base = git.merge_base(worktree, "HEAD", &find_base(ctx, worktree, owner)?)?;
        let head_sha = find_pr_head(ctx.git, worktree, &head)?;
        (
            parse_diff(&build_diff(git, worktree, &status.untracked, &merge_base)?),
            parse_diff(&build_diff(git, worktree, &status.untracked, &head_sha)?),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    submit_review(
        gh,
        worktree,
        &pr,
        submission.event.as_deref(),
        &to_github_comments(comments, &both, &local),
    )
}

fn find_pr(
    ctx: &Ctx<'_>,
    owner: Option<&RexompTab>,
    worktree: &Path,
    branch: &str,
) -> Result<(PrRef, String), Failure> {
    match ctx.gh.pr_for_branch(worktree, branch) {
        Ok(pr) => pr
            .and_then(|pr| PrRef::parse(&pr.url).map(|found| (found, pr.head)))
            .ok_or_else(|| Failure::new(1, format!("no PR for branch {branch}"))),
        Err(error) => find_known_pr(owner)
            .map(|known| (known, to_pushed(branch)))
            .ok_or_else(|| error.into()),
    }
}

fn to_github_comments(
    comments: &[DraftComment],
    both: &[DiffFile],
    local: &[DiffFile],
) -> Vec<DraftComment> {
    comments
        .iter()
        .filter_map(|comment| to_github_comment(comment, both, local))
        .collect()
}

fn to_github_comment(
    comment: &DraftComment,
    both: &[DiffFile],
    local: &[DiffFile],
) -> Option<DraftComment> {
    let side = if comment.side == "LEFT" {
        Side::Old
    } else {
        Side::New
    };
    match comment.diff.as_deref() {
        Some(PR_DIFF) => Some(comment.clone()),
        Some(BOTH_DIFF) => {
            find_github_line(both, local, &comment.path, comment.line, side).map(|line| {
                DraftComment {
                    line,
                    ..comment.clone()
                }
            })
        }
        _ => None,
    }
}

fn send_feedback(
    ctx: &Ctx<'_>,
    owner: Option<&RexompTab>,
    worktree: &Path,
    submission: &Submission,
) -> Result<Option<String>, Failure> {
    if submission.comments.is_empty() && submission.replies.is_empty() {
        return Ok(None);
    }
    let owner = owner
        .ok_or_else(|| Failure::new(1, format!("no rexompTab owns {}", worktree.display())))?;
    let block = owner.block.as_deref().unwrap_or_default();
    let notice = Shared::send_to_agent(
        ctx.rex,
        ctx.dir,
        "dinoculus",
        Some(&owner.slug),
        block,
        &build_message(submission),
    )
    .map_err(|error| Failure::new(1, error))?;
    Ok(Some(
        notice.unwrap_or_else(|| format!("sent to {}", owner.slug)),
    ))
}

fn submit_review(
    gh: &GhCli,
    repo: &Path,
    pr: &PrRef,
    event: Option<&str>,
    comments: &[DraftComment],
) -> Result<Option<String>, Failure> {
    if comments.is_empty() {
        return Ok(None);
    }
    let event = event.ok_or_else(|| Failure::new(1, "no review event"))?;
    let view = gh.pr_view(repo, &pr.url())?;
    gh.add_review(
        repo,
        view["id"].as_str().unwrap_or_default(),
        event,
        &to_draft_threads(comments),
    )?;
    Ok(Some(format!("review submitted on #{}", pr.number)))
}

fn to_draft_threads(comments: &[DraftComment]) -> Vec<DraftThread> {
    comments
        .iter()
        .map(|comment| DraftThread {
            path: comment.path.clone(),
            line: comment.line,
            side: comment.side.clone(),
            body: comment.body.clone(),
        })
        .collect()
}

fn build_message(submission: &Submission) -> String {
    let entries: Vec<String> = submission
        .comments
        .iter()
        .map(format_entry)
        .chain(submission.replies.iter().map(format_reply))
        .collect();
    format!(
        "Apply these review comments from dinoculus: {}",
        entries.join(" · ")
    )
}

fn format_reply(reply: &Reply) -> String {
    format!(
        "reply on thread {}: {}",
        reply.thread,
        Shared::collapse_whitespace(&reply.body)
    )
}

fn format_entry(comment: &DraftComment) -> String {
    let place = if comment.side == "LEFT" {
        format!("{}:{} (removed)", comment.path, comment.line)
    } else {
        format!("{}:{}", comment.path, comment.line)
    };
    format!(
        "{place} `{}` {}",
        Shared::collapse_whitespace(&comment.quote),
        Shared::collapse_whitespace(&comment.body)
    )
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use rexomp_domain::state::RexompTab;
    use rexomp_gh::{GhCli, PrRef};
    use rexomp_git::{GitCli, GitDeadlines};
    use rexomp_store::paths::StateDir;
    use serde_json::json;

    use super::{
        NamedLoad, SelectedDiff, Submission, Target, WorktreeDiff, WorktreeReview, build_images,
        build_message, build_named_load, find_from, find_pr_head, is_image, parse_diff,
        to_draft_threads, to_github_comments,
    };

    fn rexomp_tab(slug: &str, worktree: &str) -> RexompTab {
        serde_json::from_value(json!({
            "slug": slug, "type": "Fix", "title": "t", "branch": slug, "base": "origin/main",
            "worktree": worktree, "location_policy": "sibling", "status": "active", "created_at": 0,
        }))
        .unwrap()
    }

    #[test]
    fn a_target_is_a_pr_url_then_a_slug_then_a_path() {
        let tabs = [rexomp_tab("fix-login", "/no/such/fix-login")];
        let pr = PrRef {
            owner: "o".to_owned(),
            name: "r".to_owned(),
            number: 21815,
        };
        assert_eq!(
            Target::parse("https://github.com/o/r/pull/21815/files?w=1#top", &tabs),
            Target::Pr(pr.clone())
        );
        assert_eq!(pr.url(), "https://github.com/o/r/pull/21815");
        assert_eq!(
            Target::parse("fix-login", &tabs),
            Target::Worktree(PathBuf::from("/no/such/fix-login"))
        );
        assert_eq!(
            Target::parse("/no/such/other", &tabs),
            Target::Worktree(PathBuf::from("/no/such/other"))
        );
        assert_eq!(
            Target::parse("https://github.com/o/r/issues/3", &tabs),
            Target::Worktree(PathBuf::from("https://github.com/o/r/issues/3"))
        );
    }

    fn submission() -> Submission {
        serde_json::from_value(json!({
            "event": "REQUEST_CHANGES",
            "comments": [
                { "path": "src/a.rs", "line": 12, "side": "RIGHT", "quote": "    let  total =\tsum(values);  ", "body": "Rename\nthis   variable" },
                { "path": "src/b.rs", "line": 40, "side": "LEFT", "quote": "fn legacy() {}", "body": "Keep it" },
            ],
            "replies": [{ "thread": "PRRT_1", "body": "Fixed" }],
        }))
        .unwrap()
    }

    #[test]
    fn agent_feedback_becomes_one_line_with_removed_lines_marked_and_replies_last() {
        assert_eq!(
            build_message(&submission()),
            "Apply these review comments from dinoculus: \
             src/a.rs:12 `let total = sum(values);` Rename this variable · \
             src/b.rs:40 (removed) `fn legacy() {}` Keep it · \
             reply on thread PRRT_1: Fixed"
        );
    }

    #[test]
    fn pr_comments_become_one_review_with_a_variable_set_per_thread() {
        let args = GhCli::review_args(
            "PR_kw1",
            "REQUEST_CHANGES",
            &to_draft_threads(&submission().comments),
        );
        let fields: Vec<&str> = args.iter().skip(2).map(String::as_str).collect();
        assert_eq!(
            fields,
            [
                "-f",
                "pr=PR_kw1",
                "-f",
                "event=REQUEST_CHANGES",
                "-f",
                "path0=src/a.rs",
                "-F",
                "line0=12",
                "-f",
                "side0=RIGHT",
                "-f",
                "body0=Rename\nthis   variable",
                "-f",
                "path1=src/b.rs",
                "-F",
                "line1=40",
                "-f",
                "side1=LEFT",
                "-f",
                "body1=Keep it",
            ]
        );
        assert!(args[1].starts_with(
            "query=mutation($pr: ID!, $event: PullRequestReviewEvent!, $path0: String!, $line0: Int!, $side0: DiffSide!, $body0: String!, $path1:"
        ));
        assert!(args[1].contains(
            "threads: [{ path: $path0, line: $line0, side: $side0, body: $body0 }, { path: $path1, line: $line1, side: $side1, body: $body1 }]"
        ));
    }

    const LOCAL: &str = "\
--- a/src/a.rs
+++ b/src/a.rs
@@ -2,0 +3,2 @@
+local one
+local two
";

    const BOTH: &str = "\
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,2 +1,5 @@
 m1
+pr a
+local one
+local two
 m2
@@ -20 +23 @@
-old twenty
+new twenty
";

    const PR: &str = "\
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,0 +2 @@
+pr a
@@ -20 +21 @@
-old twenty
+new twenty
";

    #[test]
    fn github_gets_pr_and_mapped_both_comments_and_skips_the_rest() {
        let submission: Submission = serde_json::from_value(json!({
            "event": "COMMENT",
            "comments": [
                { "path": "src/a.rs", "line": 3, "side": "RIGHT", "quote": "", "body": "local", "diff": "Local" },
                { "path": "src/a.rs", "line": 21, "side": "RIGHT", "quote": "", "body": "pr", "diff": "PR" },
                { "path": "src/a.rs", "line": 23, "side": "RIGHT", "quote": "", "body": "both on pr", "diff": "Both" },
                { "path": "src/a.rs", "line": 20, "side": "LEFT", "quote": "", "body": "both removed", "diff": "Both" },
                { "path": "src/a.rs", "line": 2, "side": "RIGHT", "quote": "", "body": "both mixed", "diff": "Both" },
                { "path": "src/a.rs", "line": 9, "side": "RIGHT", "quote": "", "body": "single" },
            ],
        }))
        .unwrap();
        let github =
            to_github_comments(&submission.comments, &parse_diff(BOTH), &parse_diff(LOCAL));
        let github: Vec<(&str, u64, &str)> = github
            .iter()
            .map(|c| (c.body.as_str(), c.line, c.side.as_str()))
            .collect();
        assert_eq!(
            github,
            [
                ("pr", 21, "RIGHT"),
                ("both on pr", 21, "RIGHT"),
                ("both removed", 20, "LEFT")
            ]
        );
    }

    fn load_with_local(
        local: &str,
        thread: &serde_json::Value,
        selected: Option<SelectedDiff>,
    ) -> serde_json::Value {
        let pr = PrRef {
            owner: "o".to_owned(),
            name: "r".to_owned(),
            number: 7,
        };
        build_named_load(NamedLoad {
            name: "fix-login",
            branch: "fix-login",
            base: "origin/main",
            pushed: "origin/fix-login",
            pr: &pr,
            local: WorktreeDiff {
                diff: local.to_owned(),
                images: Vec::new(),
            },
            both: (!local.is_empty()).then(|| WorktreeDiff {
                diff: BOTH.to_owned(),
                images: Vec::new(),
            }),
            pr_diff: PR.to_owned(),
            threads: vec![thread.clone()],
            selected,
        })
    }

    #[test]
    fn an_open_pr_loads_pr_local_and_both_diffs() {
        let thread = json!({ "id": "T1", "path": "src/a.rs", "line": 21, "side": "RIGHT" });
        let load = load_with_local(LOCAL, &thread, None);
        assert_eq!(load["version"], 2);
        assert!(load["selected"].is_null());
        assert_eq!(
            load["mode"]["events"],
            json!(["COMMENT", "REQUEST_CHANGES"])
        );
        assert_eq!(
            load["mode"]["outputs"],
            json!({ "stdout": "omp", "submit": "GitHub" })
        );
        assert_eq!(load["link"]["url"], "https://github.com/o/r/pull/7");
        let diffs = load["diffs"].as_array().unwrap();
        let names: Vec<&str> = diffs.iter().filter_map(|d| d["name"].as_str()).collect();
        assert_eq!(names, ["PR", "Local", "Both"]);
        assert_eq!(diffs[1]["refs"]["base"], "origin/fix-login");
        assert!(diffs[1].get("threads").is_none());
        assert_eq!(
            diffs[2]["origins"],
            json!([
                { "path": "src/a.rs", "hunk": 0, "origin": "Local + PR" },
                { "path": "src/a.rs", "hunk": 1, "origin": "PR" },
            ])
        );
        assert_eq!(diffs[2]["threads"][0]["line"], 23);
        assert_eq!(diffs[0]["threads"], json!([thread]));
        assert_eq!(
            diffs[0]["refs"],
            json!({ "head": "fix-login", "base": "origin/main" })
        );
    }

    #[test]
    fn an_open_pr_without_local_changes_loads_only_the_pr_diff() {
        let thread = json!({ "id": "T1", "path": "src/a.rs", "line": 21, "side": "RIGHT" });
        let load = load_with_local("", &thread, None);
        let names: Vec<&str> = load["diffs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|d| d["name"].as_str())
            .collect();
        assert_eq!(names, ["PR"]);
    }

    #[test]
    fn the_selected_diff_is_sent_only_when_loaded() {
        let thread = json!({ "id": "T1", "path": "src/a.rs", "line": 21, "side": "RIGHT" });
        let load = load_with_local(LOCAL, &thread, Some(SelectedDiff::Both));
        assert_eq!(load["selected"], "Both");
        let load = load_with_local("", &thread, Some(SelectedDiff::Both));
        assert!(load["selected"].is_null());
    }

    fn run_git(repo: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?} failed");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit_file(repo: &Path, path: &str, content: &str) -> String {
        fs::write(repo.join(path), content).unwrap();
        run_git(repo, &["add", path]);
        run_git(repo, &["commit", "--quiet", "-m", path]);
        run_git(repo, &["rev-parse", "HEAD"])
    }

    #[test]
    fn a_pr_head_missing_locally_is_fetched_from_origin() {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("origin.git");
        let pusher = dir.path().join("pusher");
        let worktree = dir.path().join("worktree");
        run_git(
            dir.path(),
            &["init", "--quiet", "--bare", origin.to_str().unwrap()],
        );
        run_git(
            dir.path(),
            &[
                "clone",
                "--quiet",
                origin.to_str().unwrap(),
                pusher.to_str().unwrap(),
            ],
        );
        commit_file(&pusher, "a.txt", "one\n");
        run_git(
            &pusher,
            &["push", "--quiet", "origin", "HEAD:refs/heads/fix"],
        );
        run_git(
            dir.path(),
            &[
                "clone",
                "--quiet",
                origin.to_str().unwrap(),
                worktree.to_str().unwrap(),
            ],
        );
        let head = commit_file(&pusher, "a.txt", "two\n");
        run_git(
            &pusher,
            &["push", "--quiet", "origin", "HEAD:refs/heads/fix"],
        );
        let git = GitCli::new(GitDeadlines::default());
        let found = find_pr_head(&git, &worktree, &head).ok();
        assert_eq!(found.as_deref(), Some(head.as_str()));
        assert_eq!(
            run_git(&worktree, &["show", &format!("{head}:a.txt")]),
            "two"
        );
    }

    #[test]
    fn a_single_diff_old_image_follows_the_current_head() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        fs::create_dir(&repo).unwrap();
        run_git(&repo, &["init", "--quiet"]);
        let state = StateDir::new(dir.path().join("state"));
        let git = GitCli::new(GitDeadlines::default());
        let review = WorktreeReview {
            worktree: &repo,
            untracked: &[],
            branch: "main".to_owned(),
            base: "main".to_owned(),
            name: "main".to_owned(),
        };
        let old_image = |content: &str| {
            fs::write(repo.join("a.svg"), content).unwrap();
            let from = find_from(&git, &review, true).ok().unwrap();
            let images = build_images(&git, &state, &repo, &[], &from).ok().unwrap();
            fs::read_to_string(images[0]["old"].as_str().unwrap()).unwrap()
        };
        commit_file(&repo, "a.svg", "<svg>1</svg>");
        assert_eq!(old_image("<svg>edited</svg>"), "<svg>1</svg>");
        commit_file(&repo, "a.svg", "<svg>2</svg>");
        assert_eq!(old_image("<svg>edited</svg>"), "<svg>2</svg>");
    }

    #[test]
    fn images_are_found_by_extension_whatever_its_case() {
        let found: Vec<&str> = [
            "a.png",
            "b.JPG",
            "c.jpeg",
            "d.Gif",
            "e.webp",
            "icons/f.SVG",
            "g.bmp",
            "png",
            "h.png.txt",
            ".png",
        ]
        .into_iter()
        .filter(|path| is_image(path))
        .collect();
        assert_eq!(
            found,
            ["a.png", "b.JPG", "c.jpeg", "d.Gif", "e.webp", "icons/f.SVG"]
        );
    }
}
