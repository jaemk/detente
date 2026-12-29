//! Runs of GitHub Actions workflows (REVIEW-14): how each stands, its jobs, and what it waits
//! for a person to approve.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Client, Repository, RestMethod, percent_encoded, refuses_app};

/// A run of a workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRun {
    pub id: u64,
    /// What it is of, e.g. its commit's first line.
    pub title: String,
    /// The workflow's name.
    pub workflow: String,
    /// Which of its workflow's runs it is, from 1.
    pub number: u64,
    /// How many times it was started.
    pub attempt: u64,
    /// What started it: `push`, `pull_request`, ...
    pub event: String,
    /// As [`super::Check::state`]: how it ended, else what it is doing (`queued`, `in_progress`,
    /// `waiting`).
    pub state: String,
    pub branch: Option<String>,
    /// The commit it is of.
    pub head: String,
    /// Who started it.
    pub actor: Option<String>,
    /// When it was started last (RFC 3339).
    pub started_at: String,
    pub updated_at: String,
    pub url: String,
    /// The workflow's file, from the repository's root.
    pub file: Option<String>,
    /// The repository's pull requests whose head it is of; none for one from a fork.
    pub pulls: Vec<u64>,
}

impl ActionRun {
    /// Whether it waits for someone to approve deploying to an environment ([`Gate`]).
    pub fn waits_to_deploy(&self) -> bool {
        self.state == "waiting"
    }

    /// Whether it was not started, as its author is new to the repository, until a maintainer
    /// approves it ([`Client::approve_run`]).
    pub fn waits_to_start(&self) -> bool {
        self.state == "action_required"
    }

    /// Whether a person has to approve something for it to go on.
    pub fn waits(&self) -> bool {
        self.waits_to_deploy() || self.waits_to_start()
    }

    /// Whether it is queued, runs, or waits to deploy: it can be cancelled, and not run again.
    pub fn going(&self) -> bool {
        matches!(
            self.state.as_str(),
            "queued" | "in_progress" | "waiting" | "requested" | "pending"
        )
    }

    /// Whether some of its jobs can be run again without the others.
    pub fn failed(&self) -> bool {
        matches!(
            self.state.as_str(),
            "failure" | "timed_out" | "cancelled" | "startup_failure"
        )
    }
}

/// A job of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub name: String,
    /// As [`ActionRun::state`].
    pub state: String,
    /// When it started and ended (RFC 3339), as far as it did.
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub url: Option<String>,
    /// Its steps, in order.
    pub steps: Vec<Step>,
    /// What GitHub says of it besides, e.g. why no machine took it or that it ran out of time:
    /// read for the first few that failed or were cancelled, once the run is over.
    #[serde(default)]
    pub notes: Vec<String>,
}

impl Job {
    /// Whether it ended without having started: it has no steps, and no log.
    pub fn never_ran(&self) -> bool {
        self.steps.is_empty() && matches!(self.state.as_str(), "failure" | "cancelled")
    }

    fn broke(&self) -> bool {
        matches!(
            self.state.as_str(),
            "failure" | "timed_out" | "cancelled" | "startup_failure"
        )
    }
}

/// A step of a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    /// As [`ActionRun::state`].
    pub state: String,
    /// As [`Job::started_at`].
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
}

/// Files a run left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub id: u64,
    pub name: String,
    /// In bytes.
    pub size: u64,
    /// Whether GitHub no longer has it.
    pub expired: bool,
}

/// An environment a run waits to deploy to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gate {
    /// The environment's id, which [`Client::review_deployment`] takes.
    pub environment: u64,
    pub name: String,
    /// Whether the viewer is one who may approve it.
    pub can_approve: bool,
    /// The users and teams who may.
    pub reviewers: Vec<String>,
    /// How many minutes it waits by itself besides.
    pub wait: u64,
}

/// A run with its jobs and what it waits for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunPage {
    pub run: ActionRun,
    pub jobs: Vec<Job>,
    pub gates: Vec<Gate>,
    /// What it left, once it ended, the first 100.
    pub artifacts: Vec<Artifact>,
}

/// Which runs of a repository are listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Runs {
    #[default]
    All,
    /// Those a person has to approve something for.
    Waiting,
    /// Those queued or running.
    Going,
    Failed,
}

impl Runs {
    pub const ALL: [Runs; 4] = [Runs::All, Runs::Waiting, Runs::Going, Runs::Failed];

    pub fn name(self) -> &'static str {
        match self {
            Runs::All => "All",
            Runs::Waiting => "Waiting for approval",
            Runs::Going => "Running",
            Runs::Failed => "Failed",
        }
    }

    /// The statuses GitHub is asked for, one at a time as it takes them.
    fn statuses(self) -> &'static [&'static str] {
        match self {
            Runs::All => &[""],
            Runs::Waiting => &["&status=waiting", "&status=action_required"],
            Runs::Going => &["&status=in_progress", "&status=queued", "&status=pending"],
            // GitHub's `failure` has neither of the others.
            Runs::Failed => &[
                "&status=startup_failure",
                "&status=timed_out",
                "&status=failure",
            ],
        }
    }
}

/// What the runs of a repository are listed by.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunFilter {
    pub which: Runs,
    /// Only those of this workflow ([`Workflow::id`]).
    pub workflow: Option<u64>,
    /// Only those of this branch.
    pub branch: Option<String>,
}

/// A workflow of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workflow {
    pub id: u64,
    pub name: String,
}

/// How many runs are listed.
pub const RUNS_LISTED: usize = 50;
/// How many jobs are read at once, the most GitHub gives, and in how many pages at most.
const JOBS: usize = 100;
const JOB_PAGES: usize = 5;
/// How many of a run's jobs that failed or were cancelled are asked about ([`Job::notes`]).
const NOTED: usize = 5;

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn some_text(value: &Value) -> Option<String> {
    value.as_str().filter(|t| !t.is_empty()).map(str::to_owned)
}

/// The line of `log`, each led by when it was written, where the step that started at `since`
/// begins. That is to the second, in which the step before it may still have written.
fn step_line(log: &str, since: &str) -> Option<usize> {
    const SECOND: usize = "2026-01-02T03:04:05".len();
    let since = since.get(..SECOND)?;
    let at = |line: &str| (line.trim_start_matches('\u{feff}').get(..SECOND)).map(str::to_owned);
    let lines: Vec<&str> = log.lines().collect();
    let first = (lines.iter()).position(|line| at(line).is_some_and(|at| at.as_str() >= since))?;
    let runs = (lines[first..].iter())
        .take_while(|line| at(line).is_some_and(|at| at == since))
        .position(|line| line.contains("##[group]Run "));
    Some(first + runs.unwrap_or(0))
}

/// How a run, job, or step ended, else what it is doing.
fn state(node: &Value) -> String {
    some_text(&node["conclusion"])
        .filter(|_| node["status"] == "completed")
        .unwrap_or_else(|| text(&node["status"]))
}

fn read_run(node: &Value) -> Option<ActionRun> {
    let workflow = text(&node["name"]);
    let pulls = node["pull_requests"].as_array().into_iter().flatten();
    let here = &node["repository"]["id"];
    Some(ActionRun {
        id: node["id"].as_u64()?,
        title: some_text(&node["display_title"]).unwrap_or_else(|| workflow.clone()),
        workflow,
        number: node["run_number"].as_u64().unwrap_or(0),
        attempt: node["run_attempt"].as_u64().unwrap_or(1),
        event: text(&node["event"]),
        state: state(node),
        branch: some_text(&node["head_branch"]),
        head: text(&node["head_sha"]),
        actor: some_text(&node["triggering_actor"]["login"])
            .or_else(|| some_text(&node["actor"]["login"])),
        started_at: some_text(&node["run_started_at"]).unwrap_or(text(&node["created_at"])),
        updated_at: text(&node["updated_at"]),
        url: text(&node["html_url"]),
        // A reusable workflow's has its revision after it.
        file: some_text(&node["path"])
            .map(|path| path.split('@').next().unwrap_or_default().to_owned()),
        // Of a fork's run some are the other repository's.
        pulls: pulls
            .filter(|pull| pull["base"]["repo"]["id"] == *here)
            .filter_map(|pull| pull["number"].as_u64())
            .collect(),
    })
}

fn read_job(node: &Value) -> Option<Job> {
    let steps = node["steps"].as_array().into_iter().flatten();
    Some(Job {
        id: node["id"].as_u64()?,
        name: text(&node["name"]),
        state: state(node),
        started_at: some_text(&node["started_at"]),
        completed_at: some_text(&node["completed_at"]),
        url: some_text(&node["html_url"]),
        steps: steps
            .map(|step| Step {
                name: text(&step["name"]),
                state: state(step),
                started_at: some_text(&step["started_at"]),
                completed_at: some_text(&step["completed_at"]),
            })
            .collect(),
        notes: Vec::new(),
    })
}

/// What the annotations of a job say went wrong with the job itself, not at a line of a file, but
/// for the code it exited with, which its log has. Of one that never ran, `all` it says.
fn read_notes(annotations: &Value, all: bool) -> Vec<String> {
    let mut notes = Vec::new();
    for node in annotations.as_array().into_iter().flatten() {
        let of_job = (all || node["annotation_level"] == "failure")
            && (node["path"].as_str()).is_none_or(|path| path.is_empty() || path == ".github");
        let said = some_text(&node["message"]).filter(|said| {
            of_job && !said.starts_with("Process completed with exit code") && !notes.contains(said)
        });
        notes.extend(said);
    }
    notes
}

fn read_artifact(node: &Value) -> Option<Artifact> {
    Some(Artifact {
        id: node["id"].as_u64()?,
        name: text(&node["name"]),
        size: node["size_in_bytes"].as_u64().unwrap_or(0),
        expired: node["expired"].as_bool() == Some(true),
    })
}

fn read_gate(node: &Value) -> Option<Gate> {
    let reviewers = node["reviewers"].as_array().into_iter().flatten();
    Some(Gate {
        environment: node["environment"]["id"].as_u64()?,
        name: text(&node["environment"]["name"]),
        can_approve: node["current_user_can_approve"].as_bool() == Some(true),
        reviewers: reviewers
            .filter_map(|r| {
                some_text(&r["reviewer"]["login"]).or(some_text(&r["reviewer"]["name"]))
            })
            .collect(),
        wait: node["wait_timer"].as_u64().unwrap_or(0),
    })
}

impl Client {
    /// The answer to a GET of `path`, under `repository`'s Actions.
    fn read_actions(&mut self, repository: &Repository, path: &str) -> Result<Value, String> {
        let answer = self.ask_actions(repository, RestMethod::Get, path)?;
        serde_json::from_slice(&answer).map_err(|e| format!("GitHub's answer was not read: {e}"))
    }

    fn ask_actions(
        &mut self,
        repository: &Repository,
        method: RestMethod,
        path: &str,
    ) -> Result<Vec<u8>, String> {
        self.owns(repository)?;
        let Repository { owner, name, .. } = repository;
        self.rest(method, &format!("/repos/{owner}/{name}/actions/{path}"))
    }

    fn post_actions(
        &mut self,
        repository: &Repository,
        body: Option<Value>,
        path: &str,
    ) -> Result<(), String> {
        self.ask_actions(repository, RestMethod::Post(body), path)
            .map(drop)
    }

    /// Run `id` of `repository` with the jobs of its last attempt, and what it waits for.
    pub fn action_run(&mut self, repository: &Repository, id: u64) -> Result<RunPage, String> {
        let run = self.read_actions(repository, &format!("runs/{id}"))?;
        let run = read_run(&run).ok_or_else(|| format!("no run {id} of {repository}"))?;
        let mut jobs = Vec::new();
        for page in 1..=JOB_PAGES {
            let path = format!("runs/{id}/jobs?per_page={JOBS}&page={page}");
            let read = self.read_actions(repository, &path)?;
            let listed = read["jobs"].as_array().map_or(0, Vec::len);
            jobs.extend((read["jobs"].as_array().into_iter().flatten()).filter_map(read_job));
            if listed < JOBS {
                break;
            }
        }
        // Another of its jobs may still run.
        let waits = run.waits_to_deploy() || jobs.iter().any(|job| job.state == "waiting");
        let gates = match waits {
            true => {
                let read =
                    self.read_actions(repository, &format!("runs/{id}/pending_deployments"))?;
                let gates = read.as_array().into_iter().flatten();
                gates.filter_map(read_gate).collect()
            }
            false => Vec::new(),
        };
        let over = !run.going() && !run.waits_to_start();
        if over {
            self.read_job_notes(repository, &mut jobs);
        }
        // The run is there without them.
        let left = over
            .then(|| self.read_actions(repository, &format!("runs/{id}/artifacts?per_page=100")));
        let left = left.and_then(Result::ok).unwrap_or_default();
        let artifacts = left["artifacts"].as_array().into_iter().flatten();
        Ok(RunPage {
            run,
            jobs,
            gates,
            artifacts: artifacts.filter_map(read_artifact).collect(),
        })
    }

    /// Reads the notes of the first of `jobs` that failed or were cancelled, those that never
    /// ran before the others. Without what cannot be read, the jobs are there all the same.
    fn read_job_notes(&mut self, repository: &Repository, jobs: &mut [Job]) {
        let Repository { owner, name, .. } = repository;
        let mut broke: Vec<&mut Job> = jobs.iter_mut().filter(|job| job.broke()).collect();
        broke.sort_by_key(|job| !job.never_ran());
        for job in broke.into_iter().take(NOTED) {
            let path = format!("/repos/{owner}/{name}/check-runs/{}/annotations", job.id);
            let Ok(read) = self.rest(RestMethod::Get, &path) else {
                return;
            };
            let read: Value = serde_json::from_slice(&read).unwrap_or_default();
            job.notes = read_notes(&read, job.never_ran());
        }
    }

    /// Whether the viewer can write to `repository`, as starting and stopping its runs takes.
    pub fn can_write(&mut self, repository: &Repository) -> Result<bool, String> {
        self.owns(repository)?;
        let query = "query($owner: String!, $name: String!) { \
             repository(owner: $owner, name: $name) { viewerPermission } }";
        let variables = json!({ "owner": repository.owner, "name": repository.name });
        let data = self.graphql(query, variables)?;
        let permission = &data["repository"]["viewerPermission"];
        Ok(matches!(
            permission.as_str(),
            Some("WRITE" | "MAINTAIN" | "ADMIN")
        ))
    }

    /// The workflows of `repository` that are not disabled, by name, the first 100 of them.
    pub fn workflows(&mut self, repository: &Repository) -> Result<Vec<Workflow>, String> {
        let read = self.read_actions(repository, "workflows?per_page=100")?;
        let workflows = read["workflows"].as_array().into_iter().flatten();
        let mut workflows: Vec<_> = workflows
            .filter(|node| node["state"] == "active")
            .filter_map(|node| {
                Some(Workflow {
                    id: node["id"].as_u64()?,
                    name: some_text(&node["name"])?,
                })
            })
            .collect();
        workflows.sort_by_cached_key(|workflow| workflow.name.to_lowercase());
        Ok(workflows)
    }

    /// The runs of `repository` that `filter` lets through, the newest first, as many as are
    /// listed.
    pub fn action_runs(
        &mut self,
        repository: &Repository,
        filter: &RunFilter,
    ) -> Result<Vec<ActionRun>, String> {
        let branch = match &filter.branch {
            Some(branch) => format!("&branch={}", percent_encoded(branch.as_bytes())),
            None => String::new(),
        };
        let mut runs = Vec::new();
        for status in filter.which.statuses() {
            let query = format!("{status}{branch}");
            runs.extend(self.runs_of(repository, filter.workflow, &query)?);
        }
        runs.sort_by(|a: &ActionRun, b| b.started_at.cmp(&a.started_at).then(b.id.cmp(&a.id)));
        runs.dedup_by_key(|run| run.id);
        runs.truncate(RUNS_LISTED);
        Ok(runs)
    }

    /// The runs of commit `head` that wait for a person ([`ActionRun::waits`]): what a pull
    /// request's checks do not say.
    pub fn waiting_runs(
        &mut self,
        repository: &Repository,
        head: &str,
    ) -> Result<Vec<ActionRun>, String> {
        let mut runs = self.runs_of(repository, None, &format!("&head_sha={head}"))?;
        runs.retain(ActionRun::waits);
        Ok(runs)
    }

    fn runs_of(
        &mut self,
        repository: &Repository,
        workflow: Option<u64>,
        query: &str,
    ) -> Result<Vec<ActionRun>, String> {
        let of = workflow.map_or(String::new(), |id| format!("workflows/{id}/"));
        let read = self.read_actions(
            repository,
            &format!("{of}runs?per_page={RUNS_LISTED}{query}"),
        )?;
        let runs = read["workflow_runs"].as_array().into_iter().flatten();
        Ok(runs.filter_map(read_run).collect())
    }

    /// The log of job `job` as plain text, its lines' timestamps and colors left out.
    pub fn check_log(&mut self, repository: &Repository, job: u64) -> Result<String, String> {
        self.check_log_since(repository, job, None)
            .map(|(log, _)| log)
    }

    /// [`Self::check_log`], with its line, from 0, where the step that started at `since`
    /// ([`Step::started_at`]) begins.
    pub fn check_log_since(
        &mut self,
        repository: &Repository,
        job: u64,
        since: Option<&str>,
    ) -> Result<(String, Option<usize>), String> {
        let log = self.ask_actions(repository, RestMethod::Get, &format!("jobs/{job}/logs"))?;
        let log = String::from_utf8_lossy(&log);
        let line = since.and_then(|since| step_line(&log, since));
        Ok((super::plain_log(&log), line))
    }

    /// Starts all jobs of run `run` again.
    pub fn rerun(&mut self, repository: &Repository, run: u64) -> Result<(), String> {
        self.post_actions(repository, None, &format!("runs/{run}/rerun"))
    }

    /// Starts the failed jobs of run `run` again.
    pub fn rerun_failed_jobs(&mut self, repository: &Repository, run: u64) -> Result<(), String> {
        self.post_actions(repository, None, &format!("runs/{run}/rerun-failed-jobs"))
    }

    /// Starts job `job` again, and those that need it.
    pub fn rerun_job(&mut self, repository: &Repository, job: u64) -> Result<(), String> {
        self.post_actions(repository, None, &format!("jobs/{job}/rerun"))
    }

    pub fn cancel_run(&mut self, repository: &Repository, run: u64) -> Result<(), String> {
        self.post_actions(repository, None, &format!("runs/{run}/cancel"))
    }

    /// Lets run `run`, of a pull request whose author is new to the repository, start.
    pub fn approve_run(&mut self, repository: &Repository, run: u64) -> Result<(), String> {
        self.post_actions(repository, None, &format!("runs/{run}/approve"))
    }

    /// Lets run `run` deploy to `environments` ([`Gate::environment`]), or refuses it, which
    /// fails the run, with `comment` for those who look at it.
    pub fn review_deployment(
        &mut self,
        repository: &Repository,
        run: u64,
        environments: &[u64],
        approve: bool,
        comment: &str,
    ) -> Result<(), String> {
        let state = if approve { "approved" } else { "rejected" };
        let body = json!({ "environment_ids": environments, "state": state, "comment": comment });
        let path = format!("runs/{run}/pending_deployments");
        (self.post_actions(repository, Some(body), &path)).map_err(|error| {
            match refuses_app(&error) {
                true => "the GitHub App may not approve deployments here: it needs the \
                         Deployments permission (read and write), accepted where it is installed"
                    .into(),
                false => error,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    type Sent = Arc<Mutex<Vec<(RestMethod, String)>>>;

    /// A client whose REST requests are answered by `answer`, and what it was asked.
    fn client(answer: impl Fn(&str) -> Result<Value, String> + Send + 'static) -> (Client, Sent) {
        let sent = Sent::default();
        let seen = sent.clone();
        let client = Client::new(Box::new(|_| Err("no GraphQL".into())));
        let client = client.with_rest(Box::new(move |method, path| {
            seen.lock().unwrap().push((method, path.to_owned()));
            answer(path).map(|answer| answer.to_string().into_bytes())
        }));
        (client, sent)
    }

    fn node(id: u64, status: &str, conclusion: Option<&str>) -> Value {
        json!({"id": id, "name": "release", "display_title": "release 1.0", "run_number": 7,
            "run_attempt": 2, "event": "push", "status": status, "conclusion": conclusion,
            "head_branch": "main", "head_sha": "abc", "actor": {"login": "ann"},
            "triggering_actor": {"login": "bo"}, "created_at": "2026-01-01T00:00:00Z",
            "run_started_at": format!("2026-01-02T00:00:{id:02}Z"),
            "updated_at": "2026-01-02T00:10:00Z",
            "html_url": format!("https://github.com/o/r/actions/runs/{id}")})
    }

    #[test]
    fn a_run_is_read_with_its_jobs_and_what_it_waits_for() {
        let (mut client, sent) = client(|path| {
            Ok(match path.rsplit('/').next().unwrap() {
                "9" => {
                    let mut run = node(9, "waiting", None);
                    run["path"] = json!(".github/workflows/release.yml@main");
                    run["repository"] = json!({ "id": 1 });
                    let pull = |number: u64, of: u64| json!({"number": number, "base": {"repo": {"id": of}}});
                    run["pull_requests"] = json!([pull(12, 1), pull(3, 2)]);
                    run
                }
                "pending_deployments" => json!([{"environment": {"id": 5, "name": "release"},
                    "wait_timer": 0, "current_user_can_approve": true, "reviewers": [
                        {"type": "User", "reviewer": {"login": "ann"}},
                        {"type": "Team", "reviewer": {"name": "ops"}}]}]),
                _ => json!({"jobs": [
                    {"id": 1, "name": "build", "status": "completed", "conclusion": "success",
                     "started_at": "2026-01-02T00:00:00Z", "completed_at": "2026-01-02T00:01:00Z",
                     "html_url": "https://github.com/o/r/actions/runs/9/job/1",
                     "steps": [{"name": "checkout", "status": "completed",
                                "conclusion": "success", "number": 1,
                                "started_at": "2026-01-02T00:00:01Z",
                                "completed_at": "2026-01-02T00:00:03Z"}]},
                    {"id": 2, "name": "publish", "status": "waiting", "conclusion": null}]}),
            })
        });
        let page = client.action_run(&Repository::new("o", "r"), 9).unwrap();
        assert!(page.run.waits_to_deploy() && page.run.waits() && page.run.going());
        assert_eq!(page.run.actor.as_deref(), Some("bo"));
        assert_eq!((page.run.number, page.run.attempt), (7, 2));
        let file = page.run.file.as_deref();
        assert_eq!(file, Some(".github/workflows/release.yml"));
        assert_eq!(page.run.pulls, [12], "of this repository");
        let states: Vec<_> = (page.jobs.iter())
            .map(|j| (j.name.as_str(), j.state.as_str(), j.steps.len()))
            .collect();
        assert_eq!(states, [("build", "success", 1), ("publish", "waiting", 0)]);
        let step = &page.jobs[0].steps[0];
        assert_eq!((&*step.name, &*step.state), ("checkout", "success"));
        assert_eq!(step.completed_at.as_deref(), Some("2026-01-02T00:00:03Z"));
        assert_eq!(
            page.gates,
            [Gate {
                environment: 5,
                name: "release".into(),
                can_approve: true,
                reviewers: vec!["ann".into(), "ops".into()],
                wait: 0,
            }]
        );
        let asked: Vec<_> = sent.lock().unwrap().iter().map(|s| s.1.clone()).collect();
        let on = |rest: &str| format!("/repos/o/r/actions/runs/9{rest}");
        let jobs = on("/jobs?per_page=100&page=1");
        assert_eq!(asked, [on(""), jobs, on("/pending_deployments")]);
    }

    #[test]
    fn a_job_waits_to_deploy_while_another_runs() {
        let (mut client, _) = client(|path| {
            Ok(match path.rsplit('/').next().unwrap() {
                "9" => node(9, "in_progress", None),
                "pending_deployments" => json!([{"environment": {"id": 5, "name": "release"},
                    "wait_timer": 0, "current_user_can_approve": true, "reviewers": []}]),
                _ => json!({"jobs": [
                    {"id": 1, "name": "build", "status": "in_progress", "conclusion": null},
                    {"id": 2, "name": "publish", "status": "waiting", "conclusion": null}]}),
            })
        });
        let page = client.action_run(&Repository::new("o", "r"), 9).unwrap();
        assert!(!page.run.waits_to_deploy());
        assert_eq!(page.gates.len(), 1);
    }

    #[test]
    fn a_run_that_ended_waits_for_nothing() {
        let (mut client, sent) = client(|path| {
            Ok(match path.rsplit('/').next().unwrap() {
                "3" => node(3, "completed", Some("failure")),
                "artifacts?per_page=100" => json!({"artifacts": [
                    {"id": 4, "name": "report", "size_in_bytes": 2048, "expired": false},
                    {"id": 5, "name": "old", "size_in_bytes": 1, "expired": true}]}),
                _ => json!({ "jobs": [] }),
            })
        });
        let page = client.action_run(&Repository::new("o", "r"), 3).unwrap();
        assert!(page.run.failed() && !page.run.waits() && !page.run.going());
        let left = |id, name: &str, size, expired| Artifact {
            id,
            name: name.into(),
            size,
            expired,
        };
        let left = [left(4, "report", 2048, false), left(5, "old", 1, true)];
        assert_eq!(page.artifacts, left);
        assert_eq!(sent.lock().unwrap().len(), 3);
    }

    #[test]
    fn a_job_that_never_ran_says_why() {
        let (mut client, sent) = client(|path| {
            let note = |level: &str, path: &str, message: &str| json!({"annotation_level": level, "path": path, "message": message});
            Ok(match path.rsplit('/').next().unwrap() {
                "3" => node(3, "completed", Some("failure")),
                "annotations" if path.contains("/12/") => json!([
                    note("failure", ".github", "No machine took it."),
                    note("failure", ".github", "No machine took it."),
                    note("notice", ".github", "They are busy.")
                ]),
                "annotations" => json!([
                    note("failure", ".github", "Process completed with exit code 1."),
                    note("warning", ".github", "A tag moves soon."),
                    note("failure", "src/a.rs", "mismatched types")
                ]),
                "artifacts?per_page=100" => json!({ "artifacts": [] }),
                _ => json!({"jobs": [
                    {"id": 10, "name": "ok", "status": "completed", "conclusion": "success"},
                    {"id": 11, "name": "test", "status": "completed", "conclusion": "failure",
                     "steps": [{"name": "make", "status": "completed", "conclusion": "failure"}]},
                    {"id": 12, "name": "mac", "status": "completed", "conclusion": "cancelled"}]}),
            })
        });
        let page = client.action_run(&Repository::new("o", "r"), 3).unwrap();
        let said: Vec<_> = (page.jobs.iter())
            .map(|job| (job.never_ran(), job.notes.join("|")))
            .collect();
        let why = "No machine took it.|They are busy.".to_owned();
        let none = String::new;
        assert_eq!(said, [(false, none()), (false, none()), (true, why)]);
        let sent = sent.lock().unwrap();
        let asked = |job: u64| {
            let path = format!("/repos/o/r/check-runs/{job}/annotations");
            sent.iter().position(|(_, at)| *at == path)
        };
        assert!(asked(12) < asked(11) && asked(12).is_some() && asked(10).is_none());
    }

    #[test]
    fn a_step_s_place_in_the_log_is_told_by_when_it_started() {
        let log = "\u{feff}2026-01-02T00:00:01.1Z Set up\n\
                   2026-01-02T00:00:03.1Z done\n\
                   2026-01-02T00:00:03.5Z ##[group]Run make\n\
                   2026-01-02T00:00:03.6Z made\n\
                   2026-01-02T00:00:09.1Z Post job cleanup.\n";
        let line = |second: u32| step_line(log, &format!("2026-01-02T00:00:{second:02}Z"));
        assert_eq!(line(1), Some(0));
        assert_eq!(line(3), Some(2), "after what the step before it wrote then");
        assert_eq!(line(5), Some(4), "the next line, when it wrote none then");
        assert_eq!(line(10), None);
        assert_eq!(step_line(log, ""), None);
    }

    #[test]
    fn runs_are_listed_by_how_they_stand() {
        let (mut client, sent) = client(|path| {
            Ok(match path {
                p if p.contains("=waiting") => json!({"workflow_runs": [node(1, "waiting", None)]}),
                p if p.contains("=action_required") => {
                    json!({"workflow_runs": [node(4, "completed", Some("action_required"))]})
                }
                _ => json!({"workflow_runs": [node(8, "completed", Some("success")),
                    node(7, "waiting", None), node(6, "completed", Some("action_required"))]}),
            })
        });
        let repository = Repository::new("o", "r");
        let ids = |runs: Vec<ActionRun>| runs.iter().map(|r| r.id).collect::<Vec<_>>();
        let waiting = RunFilter {
            which: Runs::Waiting,
            ..RunFilter::default()
        };
        let waiting = client.action_runs(&repository, &waiting).unwrap();
        assert!(waiting[0].waits_to_start() && waiting[1].waits_to_deploy());
        assert_eq!(ids(waiting), [4, 1]);
        assert_eq!(
            ids(client
                .action_runs(&repository, &RunFilter::default())
                .unwrap()),
            [8, 7, 6]
        );
        assert_eq!(
            ids(client.waiting_runs(&repository, "abc").unwrap()),
            [7, 6]
        );
        let last = sent.lock().unwrap().last().unwrap().1.clone();
        assert_eq!(last, "/repos/o/r/actions/runs?per_page=50&head_sha=abc");
    }

    #[test]
    fn runs_are_listed_by_workflow_and_branch() {
        let (mut client, sent) = client(|path| {
            Ok(match path.contains("/workflows?") {
                true => json!({"workflows": [
                    {"id": 3, "name": "release", "state": "active"},
                    {"id": 2, "name": "old", "state": "disabled_manually"},
                    {"id": 1, "name": "CI", "state": "active"}]}),
                false => json!({"workflow_runs": [node(8, "completed", Some("failure"))]}),
            })
        });
        let repository = Repository::new("o", "r");
        let workflows = client.workflows(&repository).unwrap();
        let names: Vec<_> = workflows.iter().map(|w| (w.id, w.name.as_str())).collect();
        assert_eq!(names, [(1, "CI"), (3, "release")]);
        let filter = RunFilter {
            which: Runs::Failed,
            workflow: Some(3),
            branch: Some("fix/a&b".into()),
        };
        assert_eq!(client.action_runs(&repository, &filter).unwrap().len(), 1);
        let last = sent.lock().unwrap().last().unwrap().1.clone();
        let of = "/repos/o/r/actions/workflows/3/runs";
        assert_eq!(
            last,
            format!("{of}?per_page=50&status=failure&branch=fix/a%26b")
        );
        let asked: Vec<_> = sent.lock().unwrap().iter().map(|s| s.1.clone()).collect();
        for status in ["startup_failure", "timed_out"] {
            assert!(asked.iter().any(|path| path.contains(status)), "{status}");
        }
    }

    #[test]
    fn a_run_is_started_stopped_and_approved() {
        let (mut client, sent) = client(|_| Ok(json!({})));
        let repository = Repository::new("o", "r");
        client.rerun(&repository, 9).unwrap();
        client.rerun_failed_jobs(&repository, 9).unwrap();
        client.rerun_job(&repository, 2).unwrap();
        client.cancel_run(&repository, 9).unwrap();
        client.approve_run(&repository, 9).unwrap();
        (client.review_deployment(&repository, 9, &[5, 6], true, "go")).unwrap();
        (client.review_deployment(&repository, 9, &[5], false, "")).unwrap();
        let sent = sent.lock().unwrap().clone();
        let post = |path: &str| {
            let path = format!("/repos/o/r/actions/{path}");
            (RestMethod::Post(None), path)
        };
        assert_eq!(
            sent[..5],
            [
                post("runs/9/rerun"),
                post("runs/9/rerun-failed-jobs"),
                post("jobs/2/rerun"),
                post("runs/9/cancel"),
                post("runs/9/approve"),
            ]
        );
        let review = |body: Value| {
            let path = "/repos/o/r/actions/runs/9/pending_deployments".to_owned();
            (RestMethod::Post(Some(body)), path)
        };
        let (go, stop) = (
            json!({"environment_ids": [5, 6], "state": "approved", "comment": "go"}),
            json!({"environment_ids": [5], "state": "rejected", "comment": ""}),
        );
        assert_eq!(sent[5..], [review(go), review(stop)]);
    }

    #[test]
    fn an_app_that_may_not_deploy_says_which_permission_it_needs() {
        let refusal = format!("403 Forbidden: {}", super::super::NOT_INSTALLED);
        let repository = Repository::new("o", "r");
        for refusal in [super::super::explained(&refusal, "github.com"), refusal] {
            let (mut client, _) = client(move |_| Err(refusal.clone()));
            let error = (client.review_deployment(&repository, 9, &[5], true, "")).unwrap_err();
            assert!(error.contains("Deployments permission"), "{error}");
        }
    }

    #[test]
    fn another_host_s_run_is_not_read_here() {
        let (mut client, sent) = client(|_| Ok(json!({})));
        let mut there = Repository::new("o", "r");
        there.host = "ghe.example.com".into();
        assert!(client.action_run(&there, 9).is_err() && client.cancel_run(&there, 9).is_err());
        assert!(sent.lock().unwrap().is_empty());
    }
}
