//! `spawn` (§7, E-W1, E-W2, R-W1): refusals first and local, then the effects in order, each
//! recorded by an intent. It never waits for the core.

use std::fs;
use std::path::{Path, PathBuf};

use rexomp_domain::ops::Op;
use rexomp_domain::ports::{FetchOutcome, Terminal, WorktreeStart};
use rexomp_domain::spawn::{Spawn, SpawnInput, SpawnRefusal};
use rexomp_domain::state::{Project, Worker, WorkerStatus};

use super::init::{Init, InitFiles};
use super::{Console, Ctx, Failure, exists, worker_json};
use rexomp_plugin::builtin::scripts::{CLEANUP, INIT, ScriptFiles, Trust};
use rexomp_plugin::manifest::Hook;

pub struct SpawnArgs<'a> {
    pub slug: &'a str,
    pub brief: &'a Path,
    pub branch: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub title: Option<&'a str>,
    pub model: Option<&'a str>,
    pub branch_template: &'a str,
    /// `worktree.location` as resolved for the project, recorded on the worker.
    pub location_policy: &'a str,
    /// Where the worktree of `(slug, branch)` goes (§7.3).
    pub placement: &'a dyn Fn(&str, &str) -> PathBuf,
}

pub struct SpawnCommand;

impl SpawnCommand {
    /// A branch that is not local: track it when origin has it (a colleague's branch), else
    /// create it from the base. Each fetch is capped by the interactive fetch deadline.
    fn remote_start(
        ctx: &Ctx<'_>,
        branch: &str,
        base: &str,
        console: &mut dyn Console,
    ) -> Result<WorktreeStart, Failure> {
        let Some(remote_base) = base.strip_prefix("origin/") else {
            return Ok(WorktreeStart::New {
                base: base.to_owned(),
            });
        };
        let fetched = ctx.git.fetch(&ctx.root, branch, false) == FetchOutcome::Fetched;
        if ctx
            .git
            .rev(&ctx.root, &format!("refs/remotes/origin/{branch}"))?
            .is_some()
        {
            if !fetched {
                console.warn(&format!(
                    "rexomp: could not fetch {branch}; using the cached origin/{branch}"
                ));
            }
            return Ok(WorktreeStart::Tracking);
        }
        if ctx.git.fetch(&ctx.root, remote_base, false) == FetchOutcome::Stale {
            console.warn(&format!(
                "rexomp: could not fetch {base}; branching from the cached ref"
            ));
        }
        Ok(WorktreeStart::New {
            base: base.to_owned(),
        })
    }

    pub fn run(
        ctx: &Ctx<'_>,
        args: &SpawnArgs<'_>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        let refuse = |refusal: SpawnRefusal| Failure::new(1, refusal.to_string());
        let state = ctx.state()?;
        let plan = Spawn::plan(
            &SpawnInput {
                slug: args.slug,
                branch: args.branch,
                kind: args.kind,
                title: args.title,
                branch_template: args.branch_template,
            },
            &state,
        )
        .map_err(refuse)?;
        let brief = fs::read_to_string(args.brief).unwrap_or_default();
        if brief.trim().is_empty() {
            return Err(refuse(SpawnRefusal::Brief(
                args.brief.display().to_string(),
            )));
        }
        if !ctx.git.branch_name_valid(&ctx.root, &plan.branch)? {
            return Err(refuse(SpawnRefusal::Branch(plan.branch)));
        }
        let worktree = (args.placement)(&plan.slug, &plan.branch);
        if exists(&worktree) {
            return Err(refuse(SpawnRefusal::WorktreeExists(
                worktree.display().to_string(),
            )));
        }
        // An existing branch is reused (§7.2): local as is, or a colleague's from origin.
        let preexisting = ctx.git.branch_exists(&ctx.root, &plan.branch)?;
        if preexisting
            && let Some(taken) = ctx
                .git
                .worktrees(&ctx.root)?
                .into_iter()
                .find(|entry| entry.branch.as_deref() == Some(plan.branch.as_str()))
        {
            return Err(refuse(SpawnRefusal::BranchCheckedOut {
                branch: plan.branch,
                worktree: taken.path.display().to_string(),
            }));
        }
        let Some(master) = ctx.env.rex_block.clone() else {
            return Err(refuse(SpawnRefusal::NoMaster));
        };
        let scripts = ScriptFiles::new(
            ctx.env.config_dir.join("projects").join(&ctx.project),
            &ctx.root,
        );
        let trust = Trust::new(&ctx.root, ctx.dir.path());
        if let Some(untrusted) = [INIT, CLEANUP]
            .into_iter()
            .find_map(|name| scripts.find_runnable(name, &trust).err())
        {
            return Err(Failure::new(1, untrusted));
        }
        let session = ctx.session_of(&master)?;
        let request = serde_json::json!({
            "slug": plan.slug,
            "branch": plan.branch,
            "kind": plan.kind,
            "title": plan.title,
            "brief": brief,
            "worktree": worktree,
        });
        // §16.4: a plugin may refuse before anything exists.
        if let Some((plugin, reason, guide)) = ctx.hooks(Hook::PreSpawn, &request, console).veto {
            let guide = guide.map(|g| format!("\n{g}")).unwrap_or_default();
            return Err(Failure::new(
                1,
                format!("spawn refused by {plugin}: {reason}{guide}"),
            ));
        }

        let base = ctx.git.default_base(&ctx.root)?;
        let start = if preexisting {
            WorktreeStart::Existing
        } else {
            Self::remote_start(ctx, &plan.branch, &base, console)?
        };
        if let Some(parent) = worktree.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| Failure::new(1, format!("{}: {e}", parent.display())))?;
        }
        ctx.git
            .worktree_add(&ctx.root, &worktree, &plan.branch, &start)
            .map_err(|error| Failure::new(1, format!("git worktree add failed: {error}")))?;
        match start {
            WorktreeStart::Existing => {
                console.out(&format!("rexomp: reusing the local branch {}", plan.branch))
            }
            WorktreeStart::Tracking => console.out(&format!(
                "rexomp: checking out origin/{} (tracking it)",
                plan.branch
            )),
            WorktreeStart::New { .. } => {}
        }

        if state.project.is_none() {
            ctx.queue(Op::ProjectCreated {
                project: Project {
                    id: ctx
                        .dir
                        .path()
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    name: ctx.project.clone(),
                    root: ctx.root.display().to_string(),
                    created_at: ctx.now(),
                    imported_from: None,
                },
            })?;
        }
        let brief_path = format!("briefs/{}.md", plan.slug);
        if state.memory.get(&brief_path) != Some(&brief) {
            ctx.queue(Op::MemoryPut {
                path: brief_path,
                base: state
                    .memory
                    .get(&format!("briefs/{}.md", plan.slug))
                    .cloned(),
                content: brief,
            })?;
        }
        let worker = Worker {
            slug: plan.slug.clone(),
            kind: plan.kind.clone(),
            title: plan.title.clone(),
            branch: plan.branch.clone(),
            base: base.clone(),
            worktree: worktree.display().to_string(),
            location_policy: args.location_policy.to_owned(),
            rex_session: Some(session.clone()),
            block: None,
            window: None,
            tab: Some("opening".to_owned()),
            status: WorkerStatus::Active,
            model: args.model.map(str::to_owned),
            prepared: false,
            links: Vec::new(),
            omp_session_file: None,
            created_at: ctx.now(),
            wrapped_at: None,
            result: None,
            spawned_by: None,
            wrap: None,
            branch_preexisting: preexisting,
        };
        ctx.queue(Op::WorkerSpawned {
            worker: Box::new(worker.clone()),
        })?;

        let opened = Self::open_tab(ctx, &worker, &session, false);
        let from = match &start {
            WorktreeStart::New { base } => format!("from {base}"),
            WorktreeStart::Existing => "(existing local branch)".to_owned(),
            WorktreeStart::Tracking => format!("tracking origin/{}", plan.branch),
        };
        let summary = format!(
            "spawned {}: [{}] {}, branch {} {from}, worktree {}",
            plan.slug,
            plan.kind,
            plan.title,
            plan.branch,
            worktree.display()
        );
        match opened {
            Ok(block) => {
                console.out(&summary);
                InitFiles::new(ctx, &plan.slug)
                    .reset()
                    .map_err(|e| Failure::new(1, e.to_string()))?;
                if let Err(error) = Init::open(ctx, &worker, &block, "Init") {
                    console.warn(&format!("rexomp: could not open the Init pane: {error}"));
                }
                ctx.hooks(Hook::PostSpawn, &worker_json(&worker), console);
            }
            Err(error) => {
                console.out(&summary);
                console.warn(&format!(
                    "rexomp: could not open the worker tab ({error}); run `rexomp respawn {}`",
                    plan.slug
                ));
            }
        }
        Ok(())
    }

    /// Opens the worker's tab and records it; returns its block.
    pub fn open_tab(
        ctx: &Ctx<'_>,
        worker: &Worker,
        session: &str,
        respawn: bool,
    ) -> Result<String, Failure> {
        let mut args = vec!["_run", "worker", worker.slug.as_str()];
        if let Some(model) = worker.model.as_deref() {
            args.extend(["--model", model]);
        }
        if respawn {
            args.push("--respawn");
        }
        let extra = [
            ("REXOMP_SLUG", worker.slug.clone()),
            ("REXOMP_WORKTREE_PATH", worker.worktree.clone()),
        ];
        let terminal = Terminal {
            label: rexomp_domain::naming::Naming::tab(&worker.kind, &worker.title),
            cwd: PathBuf::from(&worker.worktree),
            argv: ctx.pane_argv(&extra, &args),
            focus: false,
        };
        let created = ctx.rex.window_new(session, &terminal)?;
        let (Some(window), Some(block)) = (created.window_id, created.block_ids.into_iter().next())
        else {
            return Err(Failure::new(
                1,
                "rex window new returned no window or block",
            ));
        };
        let _ = ctx
            .rex
            .block_rename(&block, &format!("rexomp:{}", worker.slug));
        ctx.queue(Op::WorkerTab {
            slug: worker.slug.clone(),
            rex_session: session.to_owned(),
            block: block.clone(),
            window,
            tab: "open".to_owned(),
        })?;
        Ok(block)
    }
}
