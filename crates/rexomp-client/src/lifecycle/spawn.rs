//! `spawn` (§7, E-W1, E-W2, R-W1): refusals first and local, then the effects in order, each
//! recorded by an intent. It never waits for the core.

use std::fs;
use std::path::{Path, PathBuf};

use rexomp_domain::naming::ROLE_REXOMP_TAB;
use rexomp_domain::ops::Op;
use rexomp_domain::ports::{FetchOutcome, Terminal, WorktreeStart};
use rexomp_domain::spawn::{Spawn, SpawnInput, SpawnRefusal};
use rexomp_domain::state::{Link, Project, RexompTab, RexompTabStatus};

use crate::agent::{ModelFlags, StartSettings};

use super::claim::Claim;
use super::init::{Init, InitFiles};
use super::ready::ReadyWorktree;
use super::{Console, Ctx, Failure, TabFiles, exists, rexomp_tab_json};
use rexomp_memory::tree::MemoryPath;
use rexomp_plugin::builtin::scripts::{CLEANUP, INIT, ScriptFiles, Trust};
use rexomp_plugin::manifest::Hook;

pub struct SpawnArgs<'a> {
    pub slug: &'a str,
    pub brief: &'a Path,
    /// The brief as the new agent can read it, or why it cannot.
    pub hand_over: &'a dyn Fn(String) -> Result<String, Failure>,
    pub branch: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub title: Option<&'a str>,
    /// Its agent, and the model and effort it starts with.
    pub start: StartSettings,
    pub issue: Option<&'a str>,
    pub branch_template: &'a str,
    /// `worktree.location` as resolved for the project, recorded on the rexompTab.
    pub location_policy: &'a str,
    /// Where the worktree of `(slug, branch)` goes (§7.3).
    pub placement: &'a dyn Fn(&str, &str) -> PathBuf,
    /// `--base`: the branch to start from instead of the default base.
    pub base: Option<&'a str>,
    /// `--parent`: spawn a child of the calling rexompTab (`$REXOMP_SLUG`), which needs `yes`.
    pub parent: bool,
    pub yes: bool,
    pub ready_worktree: bool,
    /// `spawn.worktree`: false runs the rexompTab in the main checkout, with no branch or PR.
    pub worktree: bool,
}

pub struct SpawnCommand;

impl SpawnCommand {
    /// The parent a `--parent` spawn names: the calling rexompTab. A rexompTab spawns only
    /// its own children (§7.1).
    fn parent<'a>(ctx: &'a Ctx<'_>, args: &SpawnArgs<'_>) -> Result<Option<&'a str>, Failure> {
        let caller = match (ctx.env.role.as_deref(), ctx.env.slug.as_deref()) {
            (Some(ROLE_REXOMP_TAB), Some(slug)) => Some(slug),
            _ => None,
        };
        match (args.parent, caller) {
            (false, None) => Ok(None),
            (false, Some(_)) => Err(Failure::new(
                1,
                "a rexompTab spawns only its own children: pass --parent --yes once the user approved",
            )),
            (true, None) => Err(Failure::new(
                1,
                "--parent runs in a rexompTab's pane: the parent is $REXOMP_SLUG",
            )),
            (true, Some(_)) if !args.yes => {
                Err(Failure::new(1, SpawnRefusal::ParentNeedsYes.to_string()))
            }
            (true, Some(slug)) => Ok(Some(slug)),
        }
    }

    /// `--base`: a local branch as is, else origin's (fetched when not cached); without it the
    /// default base.
    fn base(ctx: &Ctx<'_>, given: Option<&str>) -> Result<String, Failure> {
        let Some(given) = given else {
            return Ok(ctx.git.default_base(&ctx.root)?);
        };
        if ctx.git.branch_exists(&ctx.root, given)? {
            return Ok(given.to_owned());
        }
        let remote = given.strip_prefix("origin/").unwrap_or(given);
        let tracking = format!("refs/remotes/origin/{remote}");
        if ctx.git.rev(&ctx.root, &tracking)?.is_none() {
            ctx.git.fetch(&ctx.root, remote, false);
        }
        if ctx.git.rev(&ctx.root, &tracking)?.is_some() {
            return Ok(format!("origin/{remote}"));
        }
        Err(Failure::new(
            1,
            format!("base {given} exists neither locally nor on origin"),
        ))
    }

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
        let in_place = !args.worktree;
        if in_place && args.base.is_some() {
            return Err(refuse(SpawnRefusal::InPlace("--base")));
        }
        let parent = Self::parent(ctx, args)?;
        let state = ctx.state()?;
        let plan = Spawn::plan(
            &SpawnInput {
                slug: args.slug,
                branch: args.branch,
                kind: args.kind,
                title: args.title,
                branch_template: args.branch_template,
                parent,
                in_place,
            },
            &state,
        )
        .map_err(refuse)?;
        let brief_path = TabFiles::nested("briefs", parent, &plan.slug);
        MemoryPath::kind(&brief_path).map_err(|error| Failure::new(1, error))?;
        let brief = fs::read_to_string(args.brief).unwrap_or_default();
        if brief.trim().is_empty() {
            return Err(refuse(SpawnRefusal::Brief(
                args.brief.display().to_string(),
            )));
        }
        let brief = (args.hand_over)(brief)?;
        let (worktree, preexisting) = if in_place {
            (ctx.root.clone(), false)
        } else {
            Self::claim(ctx, args, &plan.slug, &plan.branch)?
        };
        let Some(master) = ctx.env.rex_block.clone() else {
            return Err(refuse(SpawnRefusal::NoMaster));
        };
        if !in_place {
            Self::check_scripts(ctx)?;
        }
        let session = ctx.session_of(&master)?;
        let base = if in_place {
            String::new()
        } else {
            Self::base(ctx, args.base)?
        };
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
        let start = if in_place {
            None
        } else {
            Some(Self::create(
                ctx,
                args,
                &plan.branch,
                &base,
                &worktree,
                preexisting,
                console,
            )?)
        };
        let leftover = |failure: Failure| {
            if in_place {
                return failure;
            }
            Failure::new(
                failure.code,
                format!(
                    "{}; the worktree {} is left over: remove it with `git worktree remove`",
                    failure.message,
                    worktree.display()
                ),
            )
        };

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
            })
            .map_err(leftover)?;
        }
        if state.memory.get(&brief_path) != Some(&brief) {
            ctx.queue(Op::MemoryPut {
                base: state.memory.get(&brief_path).cloned(),
                path: brief_path,
                content: brief,
            })
            .map_err(leftover)?;
        }
        let started = args.start.resolve(ctx, &worktree);
        let rexomp_tab = RexompTab {
            slug: plan.slug.clone(),
            kind: plan.kind.clone(),
            title: plan.title.clone(),
            branch: plan.branch.clone(),
            base: base.clone(),
            worktree: worktree.display().to_string(),
            location_policy: if in_place {
                "none"
            } else {
                args.location_policy
            }
            .to_owned(),
            rex_session: Some(session.clone()),
            block: None,
            window: None,
            tab: Some("opening".to_owned()),
            status: RexompTabStatus::Active,
            model: args.start.named.model.clone(),
            effort: args.start.named.effort.clone(),
            defaults: Some(args.start.defaults_of(&started)),
            prepared: false,
            links: args
                .issue
                .map(|url| Link {
                    source: "url".to_owned(),
                    id: url.to_owned(),
                    url: url.to_owned(),
                    title: String::new(),
                })
                .into_iter()
                .collect(),
            session_file: None,
            agent: Some(args.start.kind.name().to_owned()),
            agent_process: None,
            created_at: ctx.now(),
            wrapped_at: None,
            result: None,
            spawned_by: None,
            wrap: None,
            branch_preexisting: preexisting,
            parent: parent.map(str::to_owned),
            pr: None,
            in_place,
        };
        ctx.queue(Op::RexompTabSpawned {
            rexomp_tab: Box::new(rexomp_tab.clone()),
        })
        .map_err(leftover)?;

        let opened = Claim::take(ctx)
            .and_then(|claim| Self::open_tab(ctx, &claim, &rexomp_tab, &session, false));
        let place = match &start {
            None => "in the main checkout".to_owned(),
            Some(start) => {
                let from = match start {
                    WorktreeStart::New { base } => format!("from {base}"),
                    WorktreeStart::Existing => "(existing local branch)".to_owned(),
                    WorktreeStart::Tracking => format!("tracking origin/{}", plan.branch),
                };
                format!(
                    "branch {} {from}, worktree {}",
                    plan.branch,
                    worktree.display()
                )
            }
        };
        let summary = format!(
            "spawned {}: [{}] {}, {place}",
            plan.slug, plan.kind, plan.title
        );
        match opened {
            Ok(block) => {
                console.out(&summary);
                if !in_place {
                    if let Err(error) = InitFiles::new(ctx, &plan.slug).reset() {
                        console.warn(&format!(
                            "rexomp: could not prepare the init files: {error}"
                        ));
                    } else if let Err(error) = Init::open(ctx, &rexomp_tab, &block, "Init") {
                        console.warn(&format!("rexomp: could not open the Init pane: {error}"));
                    }
                }
                ctx.hooks(Hook::PostSpawn, &rexomp_tab_json(&rexomp_tab), console);
            }
            Err(error) => {
                console.out(&summary);
                console.warn(&format!(
                    "rexomp: could not open the rexompTab's Rex tab ({error}); run `rexomp respawn {}`",
                    plan.slug
                ));
            }
        }
        if !in_place {
            ReadyWorktree::refresh(ctx, args.ready_worktree, console);
        }
        Ok(())
    }

    /// The free worktree path of `(slug, branch)`, and whether the branch already exists (and is
    /// not checked out elsewhere).
    fn claim(
        ctx: &Ctx<'_>,
        args: &SpawnArgs<'_>,
        slug: &str,
        branch: &str,
    ) -> Result<(PathBuf, bool), Failure> {
        let refuse = |refusal: SpawnRefusal| Failure::new(1, refusal.to_string());
        if !ctx.git.branch_name_valid(&ctx.root, branch)? {
            return Err(refuse(SpawnRefusal::Branch(branch.to_owned())));
        }
        let worktree = (args.placement)(slug, branch);
        if exists(&worktree) {
            return Err(refuse(SpawnRefusal::WorktreeExists(
                worktree.display().to_string(),
            )));
        }
        // An existing branch is reused (§7.2): local as is, or a colleague's from origin.
        let preexisting = ctx.git.branch_exists(&ctx.root, branch)?;
        if preexisting
            && let Some(taken) = ctx
                .git
                .worktrees(&ctx.root)?
                .into_iter()
                .find(|entry| entry.branch.as_deref() == Some(branch))
        {
            return Err(refuse(SpawnRefusal::BranchCheckedOut {
                branch: branch.to_owned(),
                worktree: taken.path.display().to_string(),
            }));
        }
        Ok((worktree, preexisting))
    }

    /// The init and init-cleanup scripts must come from a trusted repo before a worktree runs them.
    fn check_scripts(ctx: &Ctx<'_>) -> Result<(), Failure> {
        let scripts = ScriptFiles::new(
            ctx.env.config_dir.join("projects").join(&ctx.project),
            &ctx.root,
        );
        let trust = Trust::new(&ctx.root, ctx.dir.path());
        match [INIT, CLEANUP]
            .into_iter()
            .find_map(|name| scripts.find_runnable(name, &trust).err())
        {
            Some(untrusted) => Err(Failure::new(1, untrusted)),
            None => Ok(()),
        }
    }

    /// Creates the worktree: from the ready one when it fits, else with `git worktree add`.
    fn create(
        ctx: &Ctx<'_>,
        args: &SpawnArgs<'_>,
        branch: &str,
        base: &str,
        worktree: &Path,
        preexisting: bool,
        console: &mut dyn Console,
    ) -> Result<WorktreeStart, Failure> {
        let start = if preexisting {
            WorktreeStart::Existing
        } else {
            Self::remote_start(ctx, branch, base, console)?
        };
        if let Some(parent) = worktree.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| Failure::new(1, format!("{}: {e}", parent.display())))?;
        }
        let taken = match &start {
            WorktreeStart::New { base } if args.ready_worktree && args.base.is_none() => {
                ReadyWorktree::take(ctx, worktree, branch, base)
            }
            _ => false,
        };
        if taken {
            console.out("rexomp: took the ready worktree");
        } else {
            ctx.git
                .worktree_add(&ctx.root, worktree, branch, &start)
                .map_err(|error| Failure::new(1, format!("git worktree add failed: {error}")))?;
        }
        match &start {
            WorktreeStart::Existing => {
                console.out(&format!("rexomp: reusing the local branch {branch}"))
            }
            WorktreeStart::Tracking => console.out(&format!(
                "rexomp: checking out origin/{branch} (tracking it)"
            )),
            WorktreeStart::New { .. } => {}
        }
        Ok(start)
    }

    /// Opens the rexompTab's tab and records it; returns its block. Its agent waits for the claim,
    /// so it finds the tab recorded.
    pub fn open_tab(
        ctx: &Ctx<'_>,
        _claim: &Claim,
        rexomp_tab: &RexompTab,
        session: &str,
        respawn: bool,
    ) -> Result<String, Failure> {
        let mut args = vec!["_run", ROLE_REXOMP_TAB, rexomp_tab.slug.as_str()];
        let named = ModelFlags {
            model: rexomp_tab.model.as_deref(),
            effort: rexomp_tab.effort.as_deref(),
        };
        args.extend(named.args());
        if respawn {
            args.push("--respawn");
        }
        let mut extra = vec![("REXOMP_SLUG", rexomp_tab.slug.clone())];
        if !rexomp_tab.in_place {
            extra.push(("REXOMP_WORKTREE_PATH", rexomp_tab.worktree.clone()));
        }
        let terminal = Terminal {
            label: TabFiles::label(
                &rexomp_tab.kind,
                &rexomp_tab.title,
                rexomp_tab.parent.is_some(),
                None,
            ),
            cwd: PathBuf::from(&rexomp_tab.worktree),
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
            .block_rename(&block, &format!("rexompTab: {}", rexomp_tab.slug));
        ctx.queue(Op::RexompTabRexTab {
            slug: rexomp_tab.slug.clone(),
            rex_session: session.to_owned(),
            block: block.clone(),
            window: window.clone(),
            tab: "open".to_owned(),
            model: rexomp_tab.model.clone(),
            effort: rexomp_tab.effort.clone(),
        })?;
        // After the last active sibling spawned before it, else after the parent, so Rex shows
        // children in spawn order. Cosmetic: a closed tab or another session leaves it in place.
        if let Some(parent) = rexomp_tab.parent.as_deref()
            && let Ok(state) = ctx.state()
        {
            let parent_window = state
                .rexomp_tabs
                .iter()
                .find(|tab| tab.slug == parent)
                .and_then(|tab| tab.window.as_ref());
            let after = state
                .active_children(parent)
                .take_while(|tab| tab.slug != rexomp_tab.slug)
                .filter_map(|tab| tab.window.as_ref())
                .last()
                .or(parent_window);
            if let Some(after) = after {
                let _ = ctx.rex.window_move_after(session, &window, after);
            }
        }
        Ok(block)
    }
}
