use std::fs;
use std::io;
use std::iter;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use rexomp_client::editor::Editor;
use rexomp_client::lifecycle::{Console, Ctx, Failure};
use rexomp_config::Config;
use rexomp_domain::ports::PortResult;
use rexomp_domain::state::{RexompTab, RexompTabStatus};
use rexomp_exec::{Cmd, Detached, Runner, System};
use rexomp_gh::{DraftThread, GhCli, PrRef};
use rexomp_git::GitCli;
use rexomp_store::paths::StateDir;
use serde::Deserialize;
use serde_json::{Value, json};

use super::shared::Shared;

const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "svg"];
const IMAGE_LIMIT: u64 = 20 * 1024 * 1024;
const INSTALL: &str = "cargo install --git https://github.com/Poyoman39/dinoculus --locked";
const LOAD_VERSION: u64 = 1;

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

#[derive(Deserialize)]
struct Submission {
    event: Option<String>,
    #[serde(default)]
    comments: Vec<DraftComment>,
    #[serde(default)]
    replies: Vec<Reply>,
}

#[derive(Deserialize)]
struct DraftComment {
    path: String,
    line: u64,
    side: String,
    quote: String,
    body: String,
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
    let bin = Shared::quote(&ctx.env.bin.to_string_lossy());
    let argument = Shared::quote(&target.argument());
    let load = format!("{bin} _review-load {argument}");
    let submit = format!("{bin} _review-submit {argument}");
    ctx.dir.create()?;
    Detached::spawn(
        &dinoculus,
        ["--load", load.as_str(), "--submit", submit.as_str()],
        &[],
        &cwd,
        &ctx.dir.logs().join("dinoculus.log"),
    )
    .map_err(|e| Failure::new(1, format!("dinoculus did not start: {e}")))?;
    console.out(&format!("opened dinoculus on {}", target.argument()));
    Ok(ExitCode::SUCCESS)
}

pub(super) fn load(
    git: &GitCli,
    gh: &GhCli,
    ctx: &Ctx<'_>,
    target: &str,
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
        )?,
        Target::Pr(pr) => load_pr(gh, ctx, &pr)?,
    };
    console.out(&review.to_string());
    Ok(ExitCode::SUCCESS)
}

pub(super) fn submit(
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
            send_comments(
                ctx,
                find_owner(&state.rexomp_tabs, worktree),
                worktree,
                &submission.comments,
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
            let opener = if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            };
            System
                .run(&Cmd::new(opener, Duration::from_secs(5)).arg(format!("{}/files", pr.url())))
                .map_err(|e| Failure::new(1, e.to_string()))?;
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
) -> Result<Value, Failure> {
    let status = ctx.git.status(worktree)?;
    let local = !status.clean();
    let branch = status.branch.unwrap_or_else(|| "HEAD".to_owned());
    let base = match owner {
        Some(w) => w.base.clone(),
        None => ctx.git.default_base(worktree)?,
    };
    let from = if local {
        "HEAD".to_owned()
    } else {
        git.merge_base(worktree, "HEAD", &base)?
    };
    let untracked = status
        .untracked
        .iter()
        .map(|path| git.diff_new_file(worktree, path))
        .collect::<Result<Vec<_>, _>>()?;
    let diff: String = iter::once(git.diff(worktree, &from)?)
        .chain(untracked)
        .collect();
    let added = status.untracked.iter().map(|path| ChangedFile {
        path: path.clone(),
        old: None,
        new: true,
    });
    let images: Vec<Value> = parse_name_status(&git.diff_names(worktree, &from)?)
        .into_iter()
        .chain(added)
        .filter(|file| is_image(&file.path))
        .map(|file| {
            let old = file.old.as_deref().and_then(|old| {
                cache_file(ctx.dir, &from, old, |into| {
                    git.show_to(worktree, &from, old, into)
                })
            });
            let new = Some(worktree.join(&file.path))
                .filter(|path| file.new && fits(path))
                .map(|path| path.display().to_string());
            json!({ "path": file.path, "old": old, "new": new })
        })
        .collect();
    let name = owner.map_or_else(|| branch.clone(), |w| w.slug.clone());
    let pr = ctx
        .gh
        .pr_for_branch(worktree, &branch)
        .ok()
        .flatten()
        .and_then(|pr| PrRef::parse(&pr.url));
    let threads = pr
        .as_ref()
        .and_then(|pr| gh.review_threads(worktree, pr).ok())
        .unwrap_or_default();
    Ok(json!({
        "version": LOAD_VERSION,
        "title": branch,
        "mode": {
            "label": format!("🦖 Agent · {name}"),
            "accent": "violet",
            "empty_hint": format!("Click a line to comment. Feedback goes to {name}."),
            "submit_label": "Send feedback",
            "events": [],
        },
        "refs": { "head": branch, "base": if local { "HEAD" } else { base.as_str() } },
        "link": pr.as_ref().map(build_link),
        "diff": diff,
        "threads": threads.iter().map(to_thread).collect::<Vec<_>>(),
        "images": images,
    }))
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

fn send_comments(
    ctx: &Ctx<'_>,
    owner: Option<&RexompTab>,
    worktree: &Path,
    comments: &[DraftComment],
) -> Result<Option<String>, Failure> {
    if comments.is_empty() {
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
        &build_message(comments),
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

fn build_message(comments: &[DraftComment]) -> String {
    let entries: Vec<String> = comments.iter().map(format_entry).collect();
    format!(
        "Apply these review comments from dinoculus: {}",
        entries.join(" · ")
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
        collapse_whitespace(&comment.quote),
        collapse_whitespace(&comment.body)
    )
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use rexomp_domain::state::RexompTab;
    use rexomp_gh::{GhCli, PrRef};
    use serde_json::json;

    use super::{Submission, Target, build_message, is_image, to_draft_threads};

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
    fn agent_comments_become_one_line_with_removed_lines_marked() {
        assert_eq!(
            build_message(&submission().comments),
            "Apply these review comments from dinoculus: \
             src/a.rs:12 `let total = sum(values);` Rename this variable · \
             src/b.rs:40 (removed) `fn legacy() {}` Keep it"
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
