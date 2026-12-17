//! gh port of rexomp (architecture §8.2): the domain's [`Gh`] over the gh CLI, 5 s deadline.

use std::collections::BTreeMap;
use std::iter::repeat_n;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rexomp_domain::checks::{CheckState, Checks, is_review_cleared};
use rexomp_domain::ports::{Gh, PortError, PortResult, Pr, PrState};
use rexomp_domain::trigger::Event;
use rexomp_exec::{Cmd, ExecError, Runner, System};
use serde::de::DeserializeOwned;
use serde_json::Value;

#[derive(Clone)]
pub struct GhCli {
    runner: Arc<dyn Runner>,
    deadline: Duration,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PrRef {
    pub owner: String,
    pub name: String,
    pub number: u64,
}

impl PrRef {
    pub fn parse(url: &str) -> Option<PrRef> {
        let path = url
            .strip_prefix("https://github.com/")?
            .split(['?', '#'])
            .next()?;
        match path.split('/').collect::<Vec<_>>().as_slice() {
            [owner, name, "pull", number, ..] if !owner.is_empty() && !name.is_empty() => {
                Some(PrRef {
                    owner: (*owner).to_owned(),
                    name: (*name).to_owned(),
                    number: number.parse().ok()?,
                })
            }
            _ => None,
        }
    }

    pub fn url(&self) -> String {
        format!(
            "https://github.com/{}/{}/pull/{}",
            self.owner, self.name, self.number
        )
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DraftThread {
    pub path: String,
    pub line: u64,
    pub side: String,
    pub body: String,
}

const THREADS_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) { \
repository(owner: $owner, name: $name) { pullRequest(number: $number) { viewerDidAuthor \
reviewThreads(first: 100) { nodes { id isResolved path line diffSide \
comments(first: 100) { nodes { author { login } body createdAt } } } } } } }";

const PR_NODE_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) { \
repository(owner: $owner, name: $name) { pullRequest(number: $number) { id viewerDidAuthor } } }";

const REPLY_MUTATION: &str = "mutation($thread: ID!, $body: String!) { \
addPullRequestReviewThreadReply(input: { pullRequestReviewThreadId: $thread, body: $body }) \
{ comment { id } } }";

const PR_FIELDS: &str = "number state url title headRefOid isDraft reviewDecision updatedAt \
commits(last: 1) { nodes { commit { statusCheckRollup { contexts(first: 1) { \
checkRunCountsByState { state count } statusContextCountsByState { state count } } } } } }";

const FEEDBACKS_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) { \
viewer { login } repository(owner: $owner, name: $name) { pullRequest(number: $number) { \
reviewThreads(first: 100) { nodes { isResolved isOutdated path line \
comments(first: 100) { nodes { author { login } body createdAt url pullRequestReview { state } } } } } \
reviews(first: 100) { nodes { author { login } body state createdAt url } } } } }";

const FEEDBACKS_JQ: &str = "{viewer: .data.viewer.login, \
threads: .data.repository.pullRequest.reviewThreads.nodes, \
reviews: .data.repository.pullRequest.reviews.nodes}";

impl GhCli {
    pub fn new(deadline: Duration) -> GhCli {
        GhCli::with_runner(Arc::new(System), deadline)
    }

    pub fn with_runner(runner: Arc<dyn Runner>, deadline: Duration) -> GhCli {
        GhCli { runner, deadline }
    }

    fn prs_cmd(&self, repo: &Path, branches: &[&str]) -> Cmd {
        let variables: String = (0..branches.len())
            .map(|index| format!(", $b{index}: String!"))
            .collect();
        let aliases: String = (0..branches.len())
            .map(|index| {
                format!(
                    " b{index}: pullRequests(headRefName: $b{index}, first: 5, \
                     orderBy: {{field: CREATED_AT, direction: DESC}}) {{ nodes {{ {PR_FIELDS} }} }}"
                )
            })
            .collect();
        let query = format!(
            "query($owner: String!, $name: String!{variables}) {{ \
             repository(owner: $owner, name: $name) {{{aliases} }} }}"
        );
        self.graphql(repo, &query)
            .args(["-F", "owner={owner}", "-F", "name={repo}"])
            .args(
                branches
                    .iter()
                    .enumerate()
                    .flat_map(|(index, branch)| ["-f".to_owned(), format!("b{index}={branch}")]),
            )
            .args(["--jq", ".data.repository"])
    }

    fn pr_activity_cmd(&self, repo: &Path) -> Cmd {
        self.gh(repo).args([
            "pr",
            "list",
            "--author",
            "@me",
            "--state",
            "open",
            "--limit",
            "100",
            "--json",
            "number,title,url,author,reviews,comments,headRefName",
        ])
    }

    fn pr_status_cmd(&self, repo: &Path) -> Cmd {
        self.gh(repo).args([
            "pr",
            "list",
            "--author",
            "@me",
            "--state",
            "open",
            "--limit",
            "100",
            "--json",
            "number,title,url,headRefName,headRefOid,isDraft,reviewDecision,statusCheckRollup",
        ])
    }

    fn gh(&self, repo: &Path) -> Cmd {
        Cmd::gh(self.deadline).cwd(repo)
    }

    pub fn pr_activity(&self, repo: &Path) -> PortResult<Vec<Event>> {
        let prs: Vec<Value> = self.json(&self.pr_activity_cmd(repo))?;
        Ok(prs.iter().flat_map(to_activity).collect())
    }

    pub fn pr_status(&self, repo: &Path) -> PortResult<Vec<Event>> {
        let prs: Vec<Value> = self.json(&self.pr_status_cmd(repo))?;
        Ok(prs.iter().filter_map(to_status).collect())
    }

    fn json<T: DeserializeOwned>(&self, cmd: &Cmd) -> PortResult<T> {
        serde_json::from_str(&self.stdout(cmd)?).map_err(|error| PortError::Parse {
            cmd: cmd.to_string(),
            reason: error.to_string(),
        })
    }

    fn stdout(&self, cmd: &Cmd) -> PortResult<String> {
        let output = self.runner.run(cmd).map_err(|error| match error {
            ExecError::Timeout { cmd, after } => PortError::Timeout {
                cmd,
                after_ms: u64::try_from(after.as_millis()).unwrap_or(u64::MAX),
            },
            ExecError::Spawn { cmd, source } => PortError::Unavailable {
                cmd,
                reason: source.to_string(),
            },
        })?;
        if output.success() {
            Ok(output.stdout)
        } else {
            Err(PortError::Failed {
                cmd: cmd.to_string(),
                code: output.code,
                stderr: output.stderr.trim().to_owned(),
            })
        }
    }

    fn preferred(prs: Vec<Pr>) -> Option<Pr> {
        let preferred = [PrState::Open, PrState::Merged]
            .iter()
            .find_map(|state| prs.iter().position(|pr| pr.state == *state))
            .unwrap_or(0);
        prs.into_iter().nth(preferred)
    }

    pub fn pr_view(&self, repo: &Path, url: &str) -> PortResult<Value> {
        let cmd = self
            .gh(repo)
            .args(["pr", "view", url, "--json"])
            .arg("number,title,url,author,headRefName,baseRefName,headRefOid,baseRefOid");
        self.json(&cmd)
    }

    pub fn pr_feedbacks(&self, repo: &Path, number: u64) -> PortResult<Value> {
        let cmd = self.graphql(repo, FEEDBACKS_QUERY).args([
            "-F".to_owned(),
            "owner={owner}".to_owned(),
            "-F".to_owned(),
            "name={repo}".to_owned(),
            "-F".to_owned(),
            format!("number={number}"),
            "--jq".to_owned(),
            FEEDBACKS_JQ.to_owned(),
        ]);
        self.json(&cmd)
    }

    pub fn compare(&self, repo: &Path, pr: &PrRef, base: &str, head: &str) -> PortResult<Value> {
        let cmd = self.gh(repo).args([
            "api".to_owned(),
            format!("repos/{}/{}/compare/{base}...{head}", pr.owner, pr.name),
            "--jq".to_owned(),
            "{merge_base: .merge_base_commit.sha, files: [.files[] | {filename, status, previous_filename}]}".to_owned(),
        ]);
        self.json(&cmd)
    }

    pub fn fetch_file(
        &self,
        repo: &Path,
        pr: &PrRef,
        path: &str,
        sha: &str,
        file: &Path,
    ) -> PortResult<()> {
        let cmd = self
            .gh(repo)
            .args(["api", "-H", "Accept: application/vnd.github.raw"])
            .arg(format!(
                "repos/{}/{}/contents/{}?ref={sha}",
                pr.owner,
                pr.name,
                encode_path(path)
            ))
            .stdout_to(file);
        self.stdout(&cmd).map(drop)
    }

    pub fn pr_diff(&self, repo: &Path, url: &str) -> PortResult<String> {
        self.stdout(&self.gh(repo).args(["pr", "diff", url]))
    }

    pub fn review_threads(&self, repo: &Path, pr: &PrRef) -> PortResult<(bool, Vec<Value>)> {
        self.json(&self.pr_query(
            repo,
            pr,
            THREADS_QUERY,
            "[.viewerDidAuthor, .reviewThreads.nodes]",
        ))
    }

    pub fn pr_node(&self, repo: &Path, pr: &PrRef) -> PortResult<(String, bool)> {
        self.json(&self.pr_query(repo, pr, PR_NODE_QUERY, "[.id, .viewerDidAuthor]"))
    }

    fn pr_query(&self, repo: &Path, pr: &PrRef, query: &str, jq: &str) -> Cmd {
        self.graphql(repo, query).args([
            "-f".to_owned(),
            format!("owner={}", pr.owner),
            "-f".to_owned(),
            format!("name={}", pr.name),
            "-F".to_owned(),
            format!("number={}", pr.number),
            "--jq".to_owned(),
            format!(".data.repository.pullRequest | {jq}"),
        ])
    }

    pub fn reply_to_thread(&self, repo: &Path, thread: &str, body: &str) -> PortResult<()> {
        let cmd = self.graphql(repo, REPLY_MUTATION).args([
            "-f".to_owned(),
            format!("thread={thread}"),
            "-f".to_owned(),
            format!("body={body}"),
        ]);
        self.stdout(&cmd).map(drop)
    }

    pub fn add_review(
        &self,
        repo: &Path,
        pr_id: &str,
        event: &str,
        body: Option<&str>,
        threads: &[DraftThread],
    ) -> PortResult<()> {
        let cmd = self
            .gh(repo)
            .args(["api", "graphql"])
            .args(Self::review_args(pr_id, event, body, threads));
        self.stdout(&cmd).map(drop)
    }

    pub fn review_args(
        pr_id: &str,
        event: &str,
        body: Option<&str>,
        threads: &[DraftThread],
    ) -> Vec<String> {
        let declared: String = (0..threads.len())
            .map(|n| {
                format!(
                    ", $path{n}: String!, $line{n}: Int!, $side{n}: DiffSide!, $body{n}: String!"
                )
            })
            .collect();
        let inputs: Vec<String> = (0..threads.len())
            .map(|n| {
                format!("{{ path: $path{n}, line: $line{n}, side: $side{n}, body: $body{n} }}")
            })
            .collect();
        let query = format!(
            "query=mutation($pr: ID!, $event: PullRequestReviewEvent!, $body: String{declared}) {{ \
             addPullRequestReview(input: {{ pullRequestId: $pr, event: $event, body: $body, threads: [{}] }}) \
             {{ pullRequestReview {{ id }} }} }}",
            inputs.join(", ")
        );
        let fields = threads.iter().enumerate().flat_map(|(n, thread)| {
            [
                ("-f", format!("path{n}={}", thread.path)),
                ("-F", format!("line{n}={}", thread.line)),
                ("-f", format!("side{n}={}", thread.side)),
                ("-f", format!("body{n}={}", thread.body)),
            ]
        });
        [
            ("-f", query),
            ("-f", format!("pr={pr_id}")),
            ("-f", format!("event={event}")),
        ]
        .into_iter()
        .chain(body.map(|body| ("-f", format!("body={body}"))))
        .chain(fields)
        .flat_map(|(flag, field)| [flag.to_owned(), field])
        .collect()
    }

    fn graphql(&self, repo: &Path, query: &str) -> Cmd {
        self.gh(repo)
            .args(["api", "graphql", "-f"])
            .arg(format!("query={query}"))
    }
}

impl Gh for GhCli {
    fn pr_for_branch(&self, repo: &Path, branch: &str) -> PortResult<Option<Pr>> {
        if branch.is_empty() || branch == "HEAD" || branch.starts_with('-') {
            return Err(PortError::Refused(format!(
                "gh pr lookup needs a branch name, not {branch:?}"
            )));
        }
        Ok(self.prs_by_branch(repo, &[branch])?.remove(branch))
    }

    fn prs_by_branch(&self, repo: &Path, branches: &[&str]) -> PortResult<BTreeMap<String, Pr>> {
        if branches.is_empty() {
            return Ok(BTreeMap::new());
        }
        let found: BTreeMap<String, Value> = self.json(&self.prs_cmd(repo, branches))?;
        Ok(branches
            .iter()
            .enumerate()
            .filter_map(|(index, branch)| {
                let prs = found.get(&format!("b{index}"))?["nodes"]
                    .as_array()?
                    .iter()
                    .map(to_pr)
                    .collect::<Option<Vec<_>>>()?;
                Self::preferred(prs).map(|pr| ((*branch).to_owned(), pr))
            })
            .collect())
    }
}

fn to_pr(node: &Value) -> Option<Pr> {
    Some(Pr {
        number: node["number"].as_u64()?,
        state: serde_json::from_value(node["state"].clone()).ok()?,
        url: text(&node["url"]),
        title: text(&node["title"]),
        head: text(&node["headRefOid"]),
        is_draft: node["isDraft"].as_bool().unwrap_or_default(),
        review_decision: text(&node["reviewDecision"]),
        updated_at: text(&node["updatedAt"]),
        checks: to_rollup_checks(
            &node["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"],
        ),
    })
}

fn to_rollup_checks(contexts: &Value) -> Checks {
    Checks::tally(
        ["checkRunCountsByState", "statusContextCountsByState"]
            .iter()
            .flat_map(|key| contexts[key].as_array().into_iter().flatten())
            .flat_map(|count| {
                repeat_n(
                    count["state"].as_str().unwrap_or_default(),
                    count["count"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .unwrap_or_default(),
                )
            }),
    )
}

fn encode_path(path: &str) -> String {
    path.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn to_checks(pr: &Value) -> Checks {
    Checks::tally(
        pr["statusCheckRollup"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|check| {
                check["conclusion"]
                    .as_str()
                    .filter(|conclusion| !conclusion.is_empty())
                    .or(check["state"].as_str())
                    .unwrap_or_default()
            }),
    )
}

fn to_status(pr: &Value) -> Option<Event> {
    let checks = to_checks(pr);
    let approved = !pr["isDraft"].as_bool().unwrap_or(false)
        && is_review_cleared(pr["reviewDecision"].as_str().unwrap_or(""));
    let (status, detail) = match checks.state() {
        CheckState::Failed => Some((
            "failed",
            format!("checks failed: {}/{} failed", checks.failed, checks.total),
        )),
        CheckState::Passed if approved => {
            Some(("ready", "ready: checks passed, review approved".to_owned()))
        }
        CheckState::Passed | CheckState::Pending => None,
    }?;
    let number = pr["number"].as_u64().unwrap_or_default().to_string();
    let (title, url) = (text(&pr["title"]), text(&pr["url"]));
    let fields = [
        ("number", number.clone()),
        ("title", title.clone()),
        ("url", url.clone()),
        ("branch", text(&pr["headRefName"])),
        ("status", status.to_owned()),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value))
    .collect();
    Some(Event {
        id: format!("{url}:{status}:{}", text(&pr["headRefOid"])),
        summary: format!("PR #{number} \"{title}\" {detail}"),
        url,
        fields,
    })
}

fn to_activity(pr: &Value) -> Vec<Event> {
    let number = pr["number"].as_u64().unwrap_or_default().to_string();
    let (title, pr_url, owner, branch) = (
        text(&pr["title"]),
        text(&pr["url"]),
        text(&pr["author"]["login"]),
        text(&pr["headRefName"]),
    );
    let reviews = pr["reviews"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|review| {
            (
                "review",
                review,
                text(&review["state"]).to_lowercase().replace('_', " "),
            )
        });
    let comments = pr["comments"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|comment| ("comment", comment, String::new()));
    reviews
        .chain(comments)
        .filter(|(_, item, state)| {
            text(&item["author"]["login"]) != owner
                && state != "pending"
                && item["id"].as_str().is_some_and(|id| !id.is_empty())
        })
        .map(|(kind, item, state)| {
            let author = text(&item["author"]["login"]);
            let url = item["url"]
                .as_str()
                .filter(|url| !url.is_empty())
                .map_or_else(|| pr_url.clone(), str::to_owned);
            let what = if state.is_empty() {
                kind.to_owned()
            } else {
                format!("{kind} ({state})")
            };
            let fields = [
                ("number", number.clone()),
                ("title", title.clone()),
                ("url", url.clone()),
                ("pr_url", pr_url.clone()),
                ("author", author.clone()),
                ("kind", kind.to_owned()),
                ("state", state),
                ("body", text(&item["body"])),
                ("branch", branch.clone()),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect::<BTreeMap<_, _>>();
            Event {
                id: format!("{kind}:{}", text(&item["id"])),
                summary: format!("{what} by @{author} on PR #{number} \"{title}\""),
                url,
                fields,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use rexomp_domain::ports::{Gh, PortError, PrState};
    use rexomp_exec::{Cmd, ExecError, Output, Runner};

    use super::GhCli;

    /// Answers every command with the same result and records the command lines.
    struct Scripted {
        answer: fn(&Cmd) -> Result<Output, ExecError>,
        seen: Mutex<Vec<String>>,
    }

    impl Runner for Scripted {
        fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
            self.seen.lock().unwrap().push(cmd.to_string());
            (self.answer)(cmd)
        }
    }

    fn scripted(answer: fn(&Cmd) -> Result<Output, ExecError>) -> (GhCli, Arc<Scripted>) {
        let runner = Arc::new(Scripted {
            answer,
            seen: Mutex::new(Vec::new()),
        });
        (
            GhCli::with_runner(runner.clone(), Duration::from_secs(5)),
            runner,
        )
    }

    fn stdout(text: &str) -> Output {
        Output {
            code: 0,
            stdout: text.to_owned(),
            stderr: String::new(),
        }
    }

    #[test]
    fn looks_up_by_branch_name_and_reads_the_state() {
        let (cli, runner) = scripted(|_| {
            Ok(stdout(
                r#"{"b0":{"nodes":[{"number":12,"state":"MERGED","url":"https://x/12","title":"T","headRefOid":"abc"}]}}"#,
            ))
        });
        let pr = cli
            .pr_for_branch(Path::new("/repo"), "feat/x")
            .unwrap()
            .unwrap();
        assert_eq!(
            (pr.number, pr.state, pr.head.as_str()),
            (12, PrState::Merged, "abc")
        );
        assert!(runner.seen.lock().unwrap()[0].contains("-f b0=feat/x"));
        let (none, _) = scripted(|_| Ok(stdout(r#"{"b0":{"nodes":[]}}"#)));
        assert_eq!(none.pr_for_branch(Path::new("/repo"), "b").unwrap(), None);
    }

    #[test]
    fn prefers_open_then_most_recent_merged() {
        let open = GhCli::preferred(
            serde_json::from_str(r#"[{"number":3,"state":"MERGED"},{"number":2,"state":"OPEN"}]"#)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(open.number, 2);
        let merged = GhCli::preferred(
            serde_json::from_str(
                r#"[{"number":5,"state":"CLOSED"},{"number":4,"state":"MERGED"},{"number":1,"state":"MERGED"}]"#,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(merged.number, 4);
    }

    #[test]
    fn batches_branches_in_one_query_and_keeps_the_preferred_pr_with_its_checks() {
        let (cli, runner) = scripted(|_| {
            Ok(stdout(
                r#"{"b0":{"nodes":[]},"b1":{"nodes":[
                    {"number":5,"state":"CLOSED","reviewDecision":null,"commits":{"nodes":[]}},
                    {"number":4,"state":"OPEN","isDraft":true,"reviewDecision":"APPROVED","commits":{"nodes":[{"commit":{"statusCheckRollup":{"contexts":{
                        "checkRunCountsByState":[{"state":"SUCCESS","count":2},{"state":"FAILURE","count":1},{"state":"QUEUED","count":0}],
                        "statusContextCountsByState":[{"state":"PENDING","count":1}]}}}}]}}]}}"#,
            ))
        });
        let prs = cli
            .prs_by_branch(Path::new("/repo"), &["feat/none", "feat/x"])
            .unwrap();
        let pr = &prs["feat/x"];
        assert_eq!(prs.len(), 1);
        assert_eq!(
            (pr.number, pr.is_draft, pr.review_decision.as_str()),
            (4, true, "APPROVED")
        );
        assert_eq!(
            (pr.checks.passed, pr.checks.failed, pr.checks.total),
            (2, 1, 4)
        );
        let seen = runner.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(
            seen[0].contains("-f b0=feat/none -f b1=feat/x"),
            "{}",
            seen[0]
        );
        assert!(
            cli.prs_by_branch(Path::new("/repo"), &[])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn head_and_empty_names_are_refused_before_running_gh() {
        let (cli, runner) = scripted(|_| Ok(stdout("[]")));
        for branch in ["HEAD", "", "--web"] {
            let error = cli.pr_for_branch(Path::new("/repo"), branch).unwrap_err();
            assert!(matches!(error, PortError::Refused(_)), "{branch}");
        }
        assert!(runner.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn timeouts_failures_and_bad_json_are_errors() {
        let (slow, _) = scripted(|cmd| {
            Err(ExecError::Timeout {
                cmd: cmd.to_string(),
                after: Duration::from_secs(5),
            })
        });
        let error = slow.pr_for_branch(Path::new("/r"), "b").unwrap_err();
        assert!(matches!(error, PortError::Timeout { after_ms: 5000, .. }));
        let (failing, _) = scripted(|_| {
            Ok(Output {
                code: 1,
                stdout: String::new(),
                stderr: "not logged in".to_owned(),
            })
        });
        assert!(
            failing
                .pr_for_branch(Path::new("/r"), "b")
                .unwrap_err()
                .to_string()
                .contains("not logged in")
        );
        let (garbled, _) = scripted(|_| Ok(stdout("<html>")));
        assert!(matches!(
            garbled.pr_for_branch(Path::new("/r"), "b"),
            Err(PortError::Parse { .. })
        ));
    }

    #[test]
    fn activity_on_my_prs_skips_my_own_and_pending_items() {
        let json = r#"[{"number":12,"title":"Fix login","url":"https://x/pull/12","author":{"login":"me"},"headRefName":"fix-login",
            "reviews":[
                {"id":"PRR_1","author":{"login":"bob"},"state":"CHANGES_REQUESTED","body":"nope"},
                {"id":"PRR_2","author":{"login":"me"},"state":"COMMENTED","body":"reply"},
                {"id":"PRR_3","author":{"login":"bob"},"state":"PENDING","body":""}],
            "comments":[{"id":"IC_1","author":{"login":"ann"},"body":"why?","url":"https://x/pull/12#issuecomment-1"}]}]"#;
        let prs: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        let events: Vec<_> = prs.iter().flat_map(super::to_activity).collect();
        let seen: Vec<(&str, &str, &str)> = events
            .iter()
            .map(|event| {
                (
                    event.id.as_str(),
                    event.url.as_str(),
                    event.summary.as_str(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "review:PRR_1",
                    "https://x/pull/12",
                    "review (changes requested) by @bob on PR #12 \"Fix login\""
                ),
                (
                    "comment:IC_1",
                    "https://x/pull/12#issuecomment-1",
                    "comment by @ann on PR #12 \"Fix login\""
                ),
            ]
        );
        assert_eq!(events[1].fields["body"], "why?");
        assert_eq!(events[1].fields["branch"], "fix-login");
    }

    #[test]
    fn pr_status_fires_on_ready_and_failed_prs_only() {
        let json = r#"[
            {"number":1,"title":"Ready","url":"https://x/pull/1","headRefName":"ready","headRefOid":"a1","isDraft":false,"reviewDecision":"APPROVED",
             "statusCheckRollup":[{"conclusion":"SUCCESS"},{"conclusion":"SKIPPED"},{"state":"SUCCESS"}]},
            {"number":2,"title":"Broken","url":"https://x/pull/2","headRefName":"broken","headRefOid":"b2","isDraft":true,"reviewDecision":"",
             "statusCheckRollup":[{"conclusion":"FAILURE"},{"conclusion":""},{"conclusion":"SUCCESS"},{"state":"ERROR"}]},
            {"number":3,"title":"Pending","url":"https://x/pull/3","headRefName":"p","headRefOid":"c3","isDraft":false,"reviewDecision":"APPROVED",
             "statusCheckRollup":[{"conclusion":"SUCCESS"},{"status":"IN_PROGRESS","conclusion":""}]},
            {"number":4,"title":"Draft","url":"https://x/pull/4","headRefName":"d","headRefOid":"d4","isDraft":true,"reviewDecision":"APPROVED",
             "statusCheckRollup":[]},
            {"number":5,"title":"Changes","url":"https://x/pull/5","headRefName":"c","headRefOid":"e5","isDraft":false,"reviewDecision":"CHANGES_REQUESTED",
             "statusCheckRollup":[{"conclusion":"SUCCESS"}]},
            {"number":6,"title":"No checks","url":"https://x/pull/6","headRefName":"n","headRefOid":"f6","isDraft":false,"reviewDecision":"APPROVED",
             "statusCheckRollup":[]},
            {"number":7,"title":"No review","url":"https://x/pull/7","headRefName":"r","headRefOid":"g7","isDraft":false,"reviewDecision":"",
             "statusCheckRollup":[{"conclusion":"SUCCESS"}]},
            {"number":8,"title":"Null review","url":"https://x/pull/8","headRefName":"u","headRefOid":"h8","isDraft":false,"reviewDecision":null,
             "statusCheckRollup":[{"conclusion":"SUCCESS"}]}]"#;
        let prs: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        let events: Vec<_> = prs.iter().filter_map(super::to_status).collect();
        let seen: Vec<(&str, &str)> = events
            .iter()
            .map(|event| (event.id.as_str(), event.summary.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "https://x/pull/1:ready:a1",
                    "PR #1 \"Ready\" ready: checks passed, review approved"
                ),
                (
                    "https://x/pull/2:failed:b2",
                    "PR #2 \"Broken\" checks failed: 2/4 failed"
                ),
                (
                    "https://x/pull/6:ready:f6",
                    "PR #6 \"No checks\" ready: checks passed, review approved"
                ),
                (
                    "https://x/pull/7:ready:g7",
                    "PR #7 \"No review\" ready: checks passed, review approved"
                ),
                (
                    "https://x/pull/8:ready:h8",
                    "PR #8 \"Null review\" ready: checks passed, review approved"
                ),
            ]
        );
        assert_eq!(events[1].fields["branch"], "broken");
        assert_eq!(events[1].fields["status"], "failed");
    }
}
