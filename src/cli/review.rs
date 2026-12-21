use std::fs;
use std::io;
use std::iter;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread;

use clap::ValueEnum;
use rexomp_client::editor::Editor;
use rexomp_client::lifecycle::{Console, Ctx, Failure};
use rexomp_config::Config;
use rexomp_domain::ports::{Git, PortResult, PrState, Status};
use rexomp_domain::state::{RexompTab, RexompTabStatus};
use rexomp_exec::{Detached, find_on_path};
use rexomp_gh::{DraftThread, GhCli, PrRef};
use rexomp_git::GitCli;
use rexomp_store::paths::StateDir;
use serde::Deserialize;
use serde_json::{Value, json};

use super::review_attention::{add_attention, warm_attention};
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
static EVENTS: [&str; 3] = ["COMMENT", "APPROVE", "REQUEST_CHANGES"];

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
    body: Option<String>,
    #[serde(default)]
    comments: Vec<DraftComment>,
    #[serde(default)]
    replies: Vec<Reply>,
}

impl Submission {
    fn has_verdict(&self) -> bool {
        self.body.is_some()
            || self
                .event
                .as_deref()
                .is_some_and(|event| event != EVENTS[0])
    }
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
        Some(text) => {
            if let Some(tab) = state
                .rexomp_tabs
                .iter()
                .find(|w| w.slug == text && w.in_place)
            {
                return Err(Failure::new(
                    1,
                    format!(
                        "rexompTab {} works in the main checkout (spawn.worktree = false): it has no branch to review",
                        tab.slug
                    ),
                ));
            }
            Target::parse(&text, &state.rexomp_tabs)
        }
        None => {
            let cwd = std::env::current_dir().map_err(|e| Failure::new(1, e.to_string()))?;
            state
                .rexomp_tabs
                .iter()
                .filter(|w| w.status != RexompTabStatus::Wrapped && !w.in_place)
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
    language: &str,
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
            language,
        )?,
        Target::Pr(pr) => load_pr(gh, ctx, &pr)?,
    };
    let review = add_attention(review, ctx.dir, language);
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
            submit_review(gh, &ctx.root, pr, &submission, &submission.comments)?,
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
    find_on_path("dinoculus")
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
        .filter(|w| w.status != RexompTabStatus::Wrapped && !w.in_place)
        .find(|w| canonical(Path::new(&w.worktree)) == worktree)
}

fn load_worktree(
    git: &GitCli,
    gh: &GhCli,
    ctx: &Ctx<'_>,
    worktree: &Path,
    owner: Option<&RexompTab>,
    selected: Option<SelectedDiff>,
    language: &str,
) -> Result<Value, Failure> {
    let (status, branch_pr) = thread::scope(|scope| {
        let status = scope.spawn(|| git.git_status(worktree));
        let branch_pr = find_head_branch(git, worktree)
            .map(|branch| (ctx.gh.pr_for_branch(worktree, &branch), branch));
        (
            status
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            branch_pr,
        )
    });
    let status = status?;
    let (found, branch) = branch_pr?;
    let review = WorktreeReview {
        worktree,
        untracked: &status.untracked,
        base: find_base(ctx, worktree, owner)?,
        name: owner.map_or_else(|| branch.clone(), |w| w.slug.clone()),
        branch,
    };
    let known = found.is_err().then(|| find_known_pr(owner)).flatten();
    let pr = found.ok().flatten();
    let open = pr
        .as_ref()
        .filter(|pr| pr.state == PrState::Open)
        .and_then(|pr| PrRef::parse(&pr.url).map(|open| (open, pr.head.as_str())));
    match (open, known) {
        (Some((open, head)), _) => {
            load_named(git, gh, ctx, &review, &open, head, selected, language)
        }
        (None, Some(known)) => load_named(
            git,
            gh,
            ctx,
            &review,
            &known,
            &to_pushed(&review.branch),
            selected,
            language,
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
    if local {
        eprintln!("step: Computing local diff");
    } else {
        eprintln!("step: Computing diff against base");
    }
    let changes = build_worktree_diff(git, ctx.dir, review, &from)?;
    let threads = pr
        .as_ref()
        .and_then(|pr| {
            eprintln!("step: Fetching PR threads");
            gh.review_threads(review.worktree, pr).ok()
        })
        .map(|(_, threads)| threads)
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

#[allow(clippy::too_many_arguments)]
fn load_named(
    git: &GitCli,
    gh: &GhCli,
    ctx: &Ctx<'_>,
    review: &WorktreeReview<'_>,
    pr: &PrRef,
    head: &str,
    selected: Option<SelectedDiff>,
    language: &str,
) -> Result<Value, Failure> {
    let worktree = review.worktree;
    let dir = ctx.dir;
    let pushed = to_pushed(&review.branch);
    let pushed_sha = find_pr_head(ctx.git, worktree, head)?;
    let (local, both, pr_diff, threads) = thread::scope(|scope| {
        let pr_diff = scope.spawn(|| {
            eprintln!("step: Fetching PR diff");
            gh.pr_diff(worktree, &pr.url())
                .inspect(|pr_diff| warm_attention(pr_diff, PR_DIFF, dir, language))
        });
        let threads = scope.spawn(|| {
            eprintln!("step: Fetching PR threads");
            gh.review_threads(worktree, pr)
                .map(|(_, threads)| threads.iter().map(to_thread).collect::<Vec<_>>())
                .unwrap_or_default()
        });
        eprintln!("step: Computing local diff");
        let local = build_worktree_diff(git, dir, review, &pushed_sha)?;
        let both = if local.diff.is_empty() {
            None
        } else {
            eprintln!("step: Computing diff against base");
            let merge_base = git.merge_base(worktree, "HEAD", &review.base)?;
            Some(build_worktree_diff(git, dir, review, &merge_base)?)
        };
        if let Some(both) = &both {
            thread::scope(|warming| {
                warming.spawn(|| warm_attention(&local.diff, LOCAL_DIFF, dir, language));
                warm_attention(&both.diff, BOTH_DIFF, dir, language);
            });
        }
        Ok::<_, Failure>((
            local,
            both,
            pr_diff
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))?,
            threads
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        ))
    })?;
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
            "events": EVENTS,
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

fn find_head_branch(git: &GitCli, worktree: &Path) -> Result<String, Failure> {
    let head = git.rev_parse(worktree, &["--symbolic-full-name", "HEAD"])?;
    let head = head.trim();
    Ok(head.strip_prefix("refs/heads/").unwrap_or(head).to_owned())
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
            eprintln!("step: Fetching PR head");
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
    eprintln!("step: Fetching PR diff");
    let diff = gh.pr_diff(repo, &url)?;
    eprintln!("step: Fetching PR threads");
    let (own, threads) = gh.review_threads(repo, pr)?;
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
            "events": find_events(own),
        },
        "refs": { "head": field("headRefName"), "base": field("baseRefName") },
        "link": build_link(pr),
        "diff": diff,
        "threads": threads.iter().map(to_thread).collect::<Vec<_>>(),
        "images": images,
    }))
}

fn find_events(own: bool) -> &'static [&'static str] {
    if own { &EVENTS[..1] } else { &EVENTS }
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
    if !is_on(PR_DIFF) && !is_on(BOTH_DIFF) && !submission.has_verdict() {
        return Ok(None);
    }
    let status = git.git_status(worktree)?;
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
        submission,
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
    if submission.comments.is_empty() && submission.replies.is_empty() && !submission.has_verdict()
    {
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
    submission: &Submission,
    comments: &[DraftComment],
) -> Result<Option<String>, Failure> {
    if comments.is_empty() && !submission.has_verdict() {
        return Ok(None);
    }
    let event = submission
        .event
        .as_deref()
        .ok_or_else(|| Failure::new(1, "no review event"))?;
    let (id, own) = gh.pr_node(repo, pr)?;
    if own && comments.is_empty() && submission.body.is_none() {
        return Ok(None);
    }
    gh.add_review(
        repo,
        &id,
        if own { EVENTS[0] } else { event },
        submission.body.as_deref(),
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
    let verdict = match submission.event.as_deref() {
        Some("APPROVE") => Some("Verdict: Approve".to_owned()),
        Some("REQUEST_CHANGES") => Some("Verdict: Request changes".to_owned()),
        _ => None,
    };
    let body = submission
        .body
        .as_deref()
        .map(|body| format!("General comment: {}", Shared::collapse_whitespace(body)));
    let entries: Vec<String> = submission
        .comments
        .iter()
        .map(format_entry)
        .chain(submission.replies.iter().map(format_reply))
        .collect();
    let entries = (!entries.is_empty())
        .then(|| format!("Apply these review comments: {}", entries.join(" · ")));
    let parts: Vec<String> = [verdict, body, entries].into_iter().flatten().collect();
    format!("Review from dinoculus. {}", parts.join(". "))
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
mod tests;
