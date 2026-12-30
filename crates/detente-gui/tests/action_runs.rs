//! GitHub Actions runs (REVIEW-14): listing them, their tab, and approving what they wait for,
//! in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::github::{Check, Client, PullRequest, Repository, RestMethod};
use detente_gui::diff::GitHub;
use detente_gui::instance::Instance;
use detente_gui::run_page::{RunAct, RunTab};
use detente_gui::start::RecentFolders;
use detente_gui::start_run::StartForm;
use detente_gui::workspace::{View, Workspace};
use gpui::component::input::InputState;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// What GitHub has of run 9, and what it was sent.
#[derive(Default)]
struct Hub {
    /// Its status and conclusion.
    state: Mutex<(String, Option<String>)>,
    posted: Mutex<Vec<(String, Option<Value>)>>,
    read: Mutex<Vec<String>>,
    /// Whether GitHub has no jobs for the run.
    no_jobs: Mutex<bool>,
    /// The viewer's permission on the repository, when GitHub says it.
    permission: Mutex<Option<&'static str>>,
    refuses: Mutex<Option<String>>,
    /// Whether the repository has more runs than are listed.
    many: Mutex<bool>,
    /// Whether GitHub can not be reached.
    away: Mutex<bool>,
    /// How many steps that passed the first job has before its others.
    passed: Mutex<usize>,
    /// How many times it was run again.
    again: Mutex<u64>,
    /// Whether no machine took the second job.
    untaken: Mutex<bool>,
    /// Whether GitHub says which run a workflow started by hand became.
    silent: Mutex<bool>,
    /// The branches or tags whose workflows were read.
    looked: Mutex<Vec<Value>>,
}

impl Hub {
    fn stand(&self, status: &str, conclusion: Option<&str>) {
        *self.state.lock().unwrap() = (status.into(), conclusion.map(str::to_owned));
    }

    fn posted(&self) -> Vec<(String, Option<Value>)> {
        std::mem::take(&mut *self.posted.lock().unwrap())
    }

    fn run(&self) -> Value {
        let (status, conclusion) = self.state.lock().unwrap().clone();
        json!({"id": 9, "name": "release", "display_title": "release 1.0", "run_number": 7,
            "run_attempt": 1 + *self.again.lock().unwrap(), "event": "push", "status": status, "conclusion": conclusion,
            "head_branch": "main", "head_sha": "0123456789", "actor": {"login": "ann"},
            "path": ".github/workflows/release.yml", "repository": {"id": 1},
            "pull_requests": [{"number": 12, "base": {"repo": {"id": 1}}}],
            "run_started_at": "2026-01-02T00:00:00Z", "updated_at": "2026-01-02T00:10:00Z",
            "html_url": "https://github.com/o/r/actions/runs/9"})
    }

    /// The workflow files, as they are read to start one by hand.
    fn files(&self, at: &Value) -> Value {
        self.looked.lock().unwrap().push(at.clone());
        let may = self.permission.lock().unwrap().unwrap_or("WRITE");
        let release = "name: release
on:
  workflow_dispatch:
    inputs:
      version: { description: What to release, required: true }
      level: { type: choice, options: [patch, minor], default: patch }
      dry-run: { type: boolean, default: true }
      note: { type: string }
";
        let zip = "name: zip
on:
  workflow_dispatch:
    inputs:
      version: { default: latest }
      target: { type: environment, default: staging }
      level: { type: choice, options: [patch, minor], default: minor }
";
        let files = match at == "docs" {
            true => json!([{"name": "ci.yml", "object": {"text": "on: push"}}]),
            false => json!([
                {"name": "nightly.yml", "object": {"text": "name: nightly\non: workflow_dispatch"}},
                {"name": "release.yml", "object": {"text": release}},
                {"name": "zip.yml", "object": {"text": zip}}]),
        };
        json!({"viewerPermission": may, "isArchived": false, "defaultBranchRef": {"name": "main"},
            "at": {"oid": "abc"}, "files": {"entries": files}})
    }

    fn answer(&self, method: RestMethod, path: &str) -> Result<Vec<u8>, String> {
        let path = path.trim_start_matches("/repos/o/r/actions/").to_owned();
        let answer = match method {
            RestMethod::Post(body) => {
                self.posted.lock().unwrap().push((path, body));
                match self.refuses.lock().unwrap().clone() {
                    Some(error) => return Err(error),
                    None if *self.silent.lock().unwrap() => json!({}),
                    None => json!({"workflow_run_id": 9}),
                }
            }
            RestMethod::Put(_)
            | RestMethod::Patch
            | RestMethod::Delete
            | RestMethod::DeleteOf(_) => {
                return Err(format!("405: {path}"));
            }
            RestMethod::Get => {
                self.read.lock().unwrap().push(path.clone());
                if *self.away.lock().unwrap() {
                    return Err("no route to host".into());
                }
                let (state, conclusion) = self.state.lock().unwrap().clone();
                let ended = conclusion.is_some();
                let publish = if state == "waiting" {
                    "waiting"
                } else {
                    "queued"
                };
                match path.as_str() {
                    "runs/9" => self.run(),
                    "runs/9/pending_deployments" => json!([
                        {"environment": {"id": 5, "name": "production"},
                         "current_user_can_approve": true, "reviewers": []},
                        {"environment": {"id": 6, "name": "docs"},
                         "current_user_can_approve": false,
                         "reviewers": [{"type": "User", "reviewer": {"login": "bo"}}]}]),
                    path if path.starts_with("runs/9/jobs") && *self.no_jobs.lock().unwrap() => {
                        json!({"jobs": []})
                    }
                    path if path.starts_with("runs/9/jobs") => {
                        let mut answer = json!({"jobs": [
                        {"id": 1, "name": "build", "status": "completed",
                         "conclusion": if ended { "failure" } else { "success" },
                         "started_at": "2026-01-02T00:00:00Z",
                         "completed_at": "2026-01-02T00:01:05Z",
                         "steps": [
                            {"name": "fetch", "status": "completed", "conclusion": "success",
                             "started_at": "2026-01-02T00:00:01Z",
                             "completed_at": "2026-01-02T00:00:03Z"},
                            {"name": "compile", "status": "completed", "conclusion": "failure",
                             "started_at": "2026-01-02T00:00:03Z",
                             "completed_at": "2026-01-02T00:01:05Z"},
                            {"name": "test", "status": "completed", "conclusion": "skipped",
                             "started_at": "2026-01-02T00:01:05Z",
                             "completed_at": "2026-01-02T00:01:05Z"}]},
                        {"id": 2, "name": "publish", "status": publish}]});
                        let set_up = json!({"name": "set up", "status": "completed",
                            "conclusion": "success"});
                        let set_up = std::iter::repeat_n(set_up, *self.passed.lock().unwrap());
                        let steps = answer["jobs"][0]["steps"].as_array_mut().unwrap();
                        steps.splice(0..0, set_up);
                        if *self.untaken.lock().unwrap() {
                            answer["jobs"][1]["status"] = json!("completed");
                            answer["jobs"][1]["conclusion"] = json!("cancelled");
                            answer["jobs"][1]["completed_at"] = json!("2026-01-02T00:05:00Z");
                        }
                        answer
                    }
                    "/repos/o/r/environments?per_page=100" => {
                        json!({"environments": [{"name": "staging"}, {"name": "live"}]})
                    }
                    "/repos/o/r/check-runs/2/annotations" => {
                        json!([{"annotation_level": "failure", "path": ".github",
                            "message": "No machine took it."}])
                    }
                    "jobs/1/logs" => {
                        let log = "2026-01-02T00:00:01.1Z ##[group]Run fetch\n\
                                   2026-01-02T00:00:01.2Z ##[error]tried again\n\
                                   2026-01-02T00:00:03.1Z fetched\n\
                                   2026-01-02T00:00:03.2Z ##[group]Run compile\n\
                                   2026-01-02T00:01:05.1Z ##[error]no\n";
                        return Ok(log.into());
                    }
                    "runs/9/artifacts?per_page=100" => json!({"artifacts": [
                        {"id": 4, "name": "report", "size_in_bytes": 2048, "expired": false},
                        {"id": 5, "name": "old", "size_in_bytes": 1, "expired": true}]}),
                    "workflows?per_page=100" => json!({"workflows": [
                        {"id": 3, "name": "release", "state": "active"},
                        {"id": 4, "name": "nightly", "state": "active"}]}),
                    path if path.starts_with("workflows/3/runs?") => {
                        json!({ "workflow_runs": [self.run()] })
                    }
                    path if path.starts_with("workflows/4/runs?") => json!({"workflow_runs": []}),
                    path if [
                        "status=failure",
                        "status=startup_failure",
                        "status=timed_out",
                    ]
                    .iter()
                    .any(|failed| path.contains(failed)) =>
                    {
                        json!({"workflow_runs": []})
                    }
                    path if path.starts_with("runs?") && *self.many.lock().unwrap() => {
                        let runs = (100..150).map(|id| {
                            let mut run = self.run();
                            run["id"] = json!(id);
                            run
                        });
                        json!({ "workflow_runs": runs.collect::<Vec<_>>() })
                    }
                    path if path.starts_with("runs?") => json!({ "workflow_runs": [self.run()] }),
                    _ => return Err(format!("404: {path}")),
                }
            }
        };
        Ok(answer.to_string().into_bytes())
    }
}

/// A window on a repository whose remote is `o/r`, and the GitHub it reads.
fn open(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Arc<Hub>,
    Entity<Workspace>,
    &mut VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(dir.path().join("a.rs"), "one\n").unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-qm", "one"]);
    let url = "https://github.com/o/r.git";
    git(dir.path(), &["remote", "add", "origin", url]);
    let hub = Arc::new(Hub::default());
    hub.stand("waiting", None);
    let asked = hub.clone();
    cx.update(|cx| {
        detente_gui::init(cx);
        cx.set_global(RecentFolders {
            file: None,
            folders: Vec::new(),
        });
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let asked = asked.clone();
            let may = asked.clone();
            let client = Client::new(Box::new(move |body| {
                if body.to_string().contains(".github/workflows") {
                    let files = may.files(&body["variables"]["at"]);
                    return Ok(json!({ "data": { "repository": files } }));
                }
                let permission = *may.permission.lock().unwrap();
                match permission.filter(|_| body.to_string().contains("viewerPermission")) {
                    Some(may) => Ok(json!({"data": {"repository": {"viewerPermission": may}}})),
                    None => Err("no GraphQL".into()),
                }
            }));
            Ok(client.with_rest(Box::new(move |method, path| asked.answer(method, path))))
        })));
    });
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let window = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(window.handle, cx).into_mut();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    (dir, hub, window.workspace, vcx)
}

fn run(cx: &mut TestAppContext, command: Command) -> Result<Outcome, String> {
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command,
    };
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    let result = cx.foreground_executor().block_test(running);
    cx.run_until_parked();
    result
}

fn follow(ws: &Entity<Workspace>, vcx: &mut VisualTestContext, link: &str) {
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.follow_link(link, window, cx)));
    vcx.run_until_parked();
}

fn click(vcx: &mut VisualTestContext, id: &'static str) {
    let bounds = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
    vcx.simulate_click(bounds.center(), Modifiers::none());
    vcx.run_until_parked();
}

/// The run's tab in front.
fn shown(ws: &Entity<Workspace>, vcx: &mut VisualTestContext) -> Entity<RunTab> {
    let run = vcx.update(|_, cx| match ws.read(cx).active_view() {
        Some(View::Run(run)) => Some(run.clone()),
        _ => None,
    });
    run.expect("a run is in front")
}

const LINK: &str = "https://github.com/o/r/actions/runs/9/job/1";

#[gpui::test]
fn a_run_without_jobs_says_so(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    hub.stand("completed", Some("failure"));
    follow(&ws, vcx, LINK);
    assert!(vcx.debug_bounds("run-no-jobs").is_none());
    assert!(vcx.debug_bounds("run-rerun-failed").is_some());
    *hub.no_jobs.lock().unwrap() = true;
    click(vcx, "run-refresh");
    assert!(vcx.debug_bounds("run-no-jobs").is_some());
    // There are no failed jobs to run again.
    assert!(vcx.debug_bounds("run-rerun-failed").is_none());
}

#[gpui::test]
fn a_job_no_machine_took_says_why_and_has_no_log(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    hub.stand("completed", Some("failure"));
    *hub.untaken.lock().unwrap() = true;
    follow(&ws, vcx, LINK);
    assert!(vcx.debug_bounds("job-note-2-0").is_some());
    assert!(vcx.debug_bounds("job-note-2-1").is_some());
    let notes = shown(&ws, vcx).read_with(vcx, |run, _| {
        let jobs = &run.page.as_ref().unwrap().jobs;
        jobs.iter().find(|job| job.id == 2).unwrap().notes.clone()
    });
    assert_eq!(notes, ["No machine took it."]);
    assert!(vcx.debug_bounds("job-log-2").is_none());
    assert!(vcx.debug_bounds("job-rerun-2").is_some());
    // One that ran has its log, and nothing to say when GitHub has not.
    assert!(vcx.debug_bounds("job-log-1").is_some());
    assert!(vcx.debug_bounds("job-note-1-0").is_none());
}

/// The form that starts a workflow by hand, shown in the Runs tab.
fn start_form(ws: &Entity<Workspace>, vcx: &mut VisualTestContext) -> Entity<StartForm> {
    vcx.dispatch_action(detente_gui::ListRuns);
    vcx.run_until_parked();
    click(vcx, "runs-start");
    let form = vcx.update(|_, cx| ws.read(cx).pull_list.as_ref()?.runs.starting.clone());
    form.expect("the form shows")
}

fn write(vcx: &mut VisualTestContext, state: &Entity<InputState>, text: &str) {
    let text = text.to_owned();
    vcx.update(|window, cx| state.update(cx, |state, cx| state.set_value(text, window, cx)));
    vcx.run_until_parked();
}

#[gpui::test]
fn a_workflow_is_started_by_hand_with_its_inputs(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    let form = start_form(&ws, vcx);
    // The first by name, which has no inputs.
    let name = |vcx: &mut VisualTestContext| {
        form.read_with(vcx, |form, _| form.workflow().map(|w| w.name.clone()))
    };
    assert_eq!(name(vcx).as_deref(), Some("nightly"));
    assert!(vcx.debug_bounds("start-input-version").is_none());
    vcx.update(|window, cx| form.update(cx, |form, cx| form.choose("release.yml", window, cx)));
    vcx.run_until_parked();
    for input in ["version", "level", "dry-run", "note"] {
        let id: &'static str = format!("start-input-{input}").leak();
        assert!(vcx.debug_bounds(id).is_some(), "{input}");
    }

    // What is required is asked for before anything is sent.
    click(vcx, "start-run");
    let error = |vcx: &mut VisualTestContext| form.read_with(vcx, |form, _| form.error.clone());
    assert_eq!(error(vcx).as_deref(), Some("version is required"));
    assert_eq!(hub.posted(), []);

    let version = form.read_with(vcx, |form, _| form.typed["version"].clone());
    write(vcx, &version, "1.2");
    // The box is at the start of its row.
    let check = vcx.debug_bounds("start-input-dry-run").unwrap();
    let at = gpui::point(check.left() + gpui::px(6.), check.center().y);
    vcx.simulate_click(at, Modifiers::none());
    vcx.run_until_parked();
    vcx.update(|_, cx| form.update(cx, |form, cx| form.pick("level", "minor".into(), cx)));
    // A refusal leaves the form as it is filled in.
    *hub.refuses.lock().unwrap() = Some("422: no".into());
    click(vcx, "start-run");
    assert_eq!(error(vcx).as_deref(), Some("422: no"));
    *hub.refuses.lock().unwrap() = None;
    hub.posted();
    click(vcx, "start-run");
    let inputs = json!({"version": "1.2", "level": "minor", "dry-run": "false"});
    let sent = Some(json!({"ref": "main", "inputs": inputs}));
    let path = "workflows/release.yml/dispatches".to_owned();
    assert_eq!(hub.posted(), [(path, sent)]);
    // The run it became is in front, and the form is gone.
    assert_eq!(shown(&ws, vcx).read_with(vcx, |run, _| run.id), 9);
    assert!(vcx.debug_bounds("start-form").is_none());
    hub.read.lock().unwrap().clear();
    vcx.executor().advance_clock(Duration::from_secs(3));
    vcx.run_until_parked();
    let read = hub.read.lock().unwrap().clone();
    assert!(
        read.iter().any(|path| path.starts_with("runs?")),
        "{read:?}"
    );
}

#[gpui::test]
fn a_workflow_is_started_from_the_branch_written(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    let form = start_form(&ws, vcx);
    let at = form.read_with(vcx, |form, _| form.at.clone());
    assert_eq!(at.read_with(vcx, |at, _| at.value().to_string()), "main");
    // Its workflows are read before one is started.
    write(vcx, &at, "docs");
    click(vcx, "start-run");
    assert_eq!(hub.posted(), []);
    assert!(vcx.debug_bounds("start-none").is_some());
    assert_eq!(*hub.looked.lock().unwrap(), [json!("HEAD"), json!("docs")]);
    write(vcx, &at, "v1");
    click(vcx, "start-run");
    // A server that does not name the run has it listed.
    *hub.silent.lock().unwrap() = true;
    click(vcx, "start-run");
    let sent = Some(json!({"ref": "v1", "inputs": {}}));
    let path = "workflows/nightly.yml/dispatches".to_owned();
    assert_eq!(hub.posted(), [(path, sent)]);
    assert!(vcx.debug_bounds("start-form").is_none());
    assert!(vcx.debug_bounds("run-tab").is_none());
}

#[gpui::test]
fn what_was_not_filled_in_is_the_default_of_the_workflow_chosen(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    let form = start_form(&ws, vcx);
    let choose = |vcx: &mut VisualTestContext, file: &str| {
        vcx.update(|window, cx| form.update(cx, |form, cx| form.choose(file, window, cx)));
        vcx.run_until_parked();
        let version = form.read_with(vcx, |form, _| form.typed["version"].clone());
        version.read_with(vcx, |version, _| version.value().to_string())
    };
    assert_eq!(choose(vcx, "release.yml"), "");
    assert_eq!(choose(vcx, "zip.yml"), "latest");
    assert_eq!(choose(vcx, "release.yml"), "");
    assert_eq!(choose(vcx, "zip.yml"), "latest");
    let version = form.read_with(vcx, |form, _| form.typed["version"].clone());
    write(vcx, &version, "2");
    assert_eq!(choose(vcx, "release.yml"), "2", "what was typed stays");
    choose(vcx, "zip.yml");
    // No environment can be chosen in place of the default, but a choice is one of its options.
    for input in ["target", "level"] {
        vcx.update(|_, cx| form.update(cx, |form, cx| form.pick(input, String::new(), cx)));
    }
    click(vcx, "start-run");
    let inputs = json!({"version": "2", "target": "", "level": "minor"});
    let sent = Some(json!({"ref": "main", "inputs": inputs}));
    assert_eq!(
        hub.posted(),
        [("workflows/zip.yml/dispatches".to_owned(), sent)]
    );
}

#[gpui::test]
fn without_a_branch_the_default_one_is_read(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    let form = start_form(&ws, vcx);
    let at = form.read_with(vcx, |form, _| form.at.clone());
    write(vcx, &at, "v1");
    click(vcx, "start-run");
    write(vcx, &at, "");
    click(vcx, "start-run");
    assert_eq!(hub.posted(), []);
    assert_eq!(at.read_with(vcx, |at, _| at.value().to_string()), "main");
    let looked = [json!("HEAD"), json!("v1"), json!("HEAD")];
    assert_eq!(*hub.looked.lock().unwrap(), looked);
}

#[gpui::test]
fn what_comes_of_a_form_closed_meanwhile_is_told(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    vcx.dispatch_action(detente_gui::ListRuns);
    vcx.run_until_parked();
    for (refuses, told) in [(None, "Started nightly."), (Some("422: no"), "422: no")] {
        *hub.refuses.lock().unwrap() = refuses.map(str::to_owned);
        click(vcx, "runs-start");
        let form = vcx.update(|_, cx| ws.read(cx).pull_list.as_ref()?.runs.starting.clone());
        let form = form.expect("the form shows");
        vcx.update(|window, cx| {
            form.update(cx, |form, cx| form.start(cx));
            ws.update(cx, |ws, cx| ws.toggle_start_run(window, cx));
        });
        drop(form);
        assert!(vcx.debug_bounds("start-form").is_none());
        vcx.run_until_parked();
        assert_eq!(hub.posted().len(), 1);
        let notice = vcx.update(|_, cx| ws.read(cx).notice.clone());
        assert_eq!(notice.as_deref(), Some(told));
    }
}

#[gpui::test]
fn a_reader_is_told_they_can_not_start_a_workflow(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    *hub.permission.lock().unwrap() = Some("READ");
    start_form(&ws, vcx);
    assert!(vcx.debug_bounds("start-none").is_some());
    assert!(vcx.debug_bounds("start-workflow").is_none());
    click(vcx, "start-run");
    assert_eq!(hub.posted(), []);
    click(vcx, "start-close");
    assert!(vcx.debug_bounds("start-form").is_none());
}

#[gpui::test]
fn a_job_s_name_cut_short_shows_whole_on_hover(cx: &mut TestAppContext) {
    let (_dir, _hub, ws, vcx) = open(cx);
    follow(&ws, vcx, LINK);
    assert!(vcx.debug_bounds("job-1").is_some());
    assert_eq!(vcx.debug_bounds("title-cut"), None);
    let run = shown(&ws, vcx);
    run.update(vcx, |run, cx| {
        let jobs = &mut run.page.as_mut().unwrap().jobs;
        jobs.iter_mut().find(|job| job.id == 1).unwrap().name = "x".repeat(300);
        cx.notify();
    });
    vcx.run_until_parked();
    let row = vcx.debug_bounds("job-1").unwrap();
    let cut = vcx.debug_bounds("title-cut").expect("cut short");
    assert!(row.contains(&cut.center()) && cut.right() <= row.right());
}

#[gpui::test]
fn a_run_leads_to_its_commit_its_steps_logs_and_what_it_left(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    // The jobs still to finish are over those that passed, and the failed ones over both.
    let jobs = |vcx: &mut VisualTestContext| {
        let run = shown(&ws, vcx);
        run.read_with(vcx, |run, _| {
            let jobs = run.page.iter().flat_map(|page| &page.jobs);
            jobs.map(|job| job.id).collect::<Vec<_>>()
        })
    };
    follow(&ws, vcx, LINK);
    assert_eq!(jobs(vcx), [2, 1]);
    hub.stand("completed", Some("failure"));
    follow(&ws, vcx, LINK);
    assert_eq!(jobs(vcx), [1, 2]);
    for lead in ["run-file", "run-pull-12", "run-commit"] {
        assert!(vcx.debug_bounds(lead).is_some(), "{lead}");
    }
    // What is left is downloaded from its page, while GitHub has it.
    click(vcx, "artifact-4");
    let opened = vcx.opened_url();
    let run = "https://github.com/o/r/actions/runs/9";
    assert_eq!(opened, Some(format!("{run}/artifacts/4")));
    click(vcx, "artifact-5");
    assert_eq!(vcx.opened_url(), opened, "expired");

    // A step of the failed job, whose steps show, opens the log where it begins, or at its error
    // when it failed.
    click(vcx, "step-1-2");
    assert!(
        hub.read
            .lock()
            .unwrap()
            .iter()
            .all(|path| path != "jobs/1/logs")
    );
    let at = |vcx: &mut VisualTestContext, step: &'static str| {
        click(vcx, step);
        let line = vcx.update(|_, cx| match ws.read(cx).active_view() {
            Some(View::Code(code)) => code.read(cx).location.line,
            _ => panic!("no log"),
        });
        follow(&ws, vcx, LINK);
        line
    };
    assert_eq!(at(vcx, "step-1-0"), 0);
    assert_eq!(at(vcx, "step-1-1"), 4);
    assert_eq!(at(vcx, "job-log-1"), 4, "that of the step that failed");
}

#[gpui::test]
fn the_steps_that_passed_in_a_failed_job_are_counted_until_asked_for(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    hub.stand("completed", Some("failure"));
    *hub.passed.lock().unwrap() = 20;
    follow(&ws, vcx, LINK);
    assert!(vcx.debug_bounds("run-counted").is_some());
    let has = |vcx: &mut VisualTestContext, id| vcx.debug_bounds(id).is_some();
    // The one that failed shows, as does the one after it, alone.
    assert!(has(vcx, "step-1-21") && has(vcx, "step-1-22"));
    assert!(!has(vcx, "step-1-0"));
    click(vcx, "steps-1-0");
    assert!(has(vcx, "step-1-0") && has(vcx, "step-1-20"));
    // Closed and opened again, it shows what failed.
    click(vcx, "job-1");
    assert!(!has(vcx, "step-1-21"));
    click(vcx, "job-1");
    assert!(has(vcx, "steps-1-0") && has(vcx, "step-1-21"));
}

#[gpui::test]
fn only_those_with_write_access_start_and_stop_a_run(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    *hub.permission.lock().unwrap() = Some("READ");
    hub.stand("completed", Some("failure"));
    follow(&ws, vcx, LINK);
    let run = shown(&ws, vcx);
    for button in ["run-rerun", "run-rerun-failed", "job-rerun-1"] {
        assert!(vcx.debug_bounds(button).is_none(), "{button}");
    }
    assert!(vcx.debug_bounds("run-not-yours").is_some());
    vcx.update(|window, cx| run.update(cx, |run, cx| run.press(RunAct::Rerun, window, cx)));
    vcx.run_until_parked();
    assert_eq!(hub.posted(), []);

    // One that waits to start waits for another, and an environment says who may approve.
    hub.stand("completed", Some("action_required"));
    click(vcx, "run-refresh");
    assert!(vcx.debug_bounds("run-to-start").is_some());
    assert!(vcx.debug_bounds("run-start").is_none());
    hub.stand("waiting", None);
    click(vcx, "run-refresh");
    assert!(vcx.debug_bounds("run-cancel").is_none());
    assert!(vcx.debug_bounds("run-approve-5").is_some());
}

#[gpui::test]
fn a_run_that_waits_to_deploy_is_approved_once_asked(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    follow(&ws, vcx, LINK);
    let run = shown(&ws, vcx);
    assert_eq!(
        vcx.update(|_, cx| ws.read(cx).active_view().unwrap().title(cx)),
        "release #7"
    );
    // Another's environment is theirs to approve.
    assert!(vcx.debug_bounds("run-approve-6").is_none());

    // It is asked about first, and can be left.
    click(vcx, "run-approve-5");
    assert_eq!(hub.posted(), []);
    click(vcx, "run-leave");
    assert!(vcx.debug_bounds("run-sure").is_none());

    vcx.update(|window, cx| {
        let comment = run.read(cx).comment.clone();
        comment.update(cx, |box_, cx| box_.set_value(" ship it ", window, cx));
    });
    click(vcx, "run-approve-5");
    hub.stand("in_progress", None);
    click(vcx, "run-sure");
    let sent = json!({"environment_ids": [5], "state": "approved", "comment": "ship it"});
    assert_eq!(
        hub.posted(),
        [("runs/9/pending_deployments".to_owned(), Some(sent))]
    );
    // Read again, it goes on, and nothing is left to approve.
    vcx.update(|_, cx| {
        let run = run.read(cx);
        assert_eq!(run.page.as_ref().unwrap().run.state, "in_progress");
        assert_eq!(run.done, Some("approved: it goes on"));
        assert_eq!(run.comment.read(cx).value().as_ref(), "");
    });
    assert!(vcx.debug_bounds("run-gates").is_none());
    assert!(vcx.debug_bounds("run-done").is_some());
    // It does not go on once it has ended.
    hub.stand("completed", Some("success"));
    click(vcx, "run-refresh");
    assert!(vcx.debug_bounds("run-done").is_none());
}

#[gpui::test]
fn a_deployment_is_rejected_and_a_refusal_is_said(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    follow(&ws, vcx, LINK);
    *hub.refuses.lock().unwrap() =
        Some("403 Forbidden: Resource not accessible by integration".into());
    click(vcx, "run-reject-5");
    click(vcx, "run-sure");
    let sent = json!({"environment_ids": [5], "state": "rejected", "comment": ""});
    assert_eq!(hub.posted()[0].1, Some(sent));
    let run = shown(&ws, vcx);
    let error = vcx.update(|_, cx| run.read(cx).error.clone()).unwrap();
    assert!(error.contains("Deployments permission"), "{error}");
    assert!(vcx.debug_bounds("run-error").is_some());
    assert!(vcx.debug_bounds("run-approve-5").is_some(), "still to do");
}

#[gpui::test]
fn a_run_is_cancelled_run_again_and_let_start(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    hub.stand("in_progress", None);
    follow(&ws, vcx, LINK);
    let run = shown(&ws, vcx);
    assert!(vcx.debug_bounds("run-rerun").is_none(), "it still goes");
    click(vcx, "run-cancel");
    hub.stand("completed", Some("cancelled"));
    click(vcx, "run-sure");
    assert_eq!(hub.posted(), [("runs/9/cancel".to_owned(), None)]);

    assert!(vcx.debug_bounds("run-cancel").is_none(), "it ended");
    click(vcx, "run-rerun-failed");
    click(vcx, "run-rerun");
    click(vcx, "job-rerun-1");
    let posted: Vec<String> = hub.posted().into_iter().map(|(path, _)| path).collect();
    assert_eq!(
        posted,
        ["runs/9/rerun-failed-jobs", "runs/9/rerun", "jobs/1/rerun"]
    );
    // What the run as shown does not take is not sent.
    vcx.update(|window, cx| run.update(cx, |run, cx| run.press(RunAct::Start, window, cx)));
    vcx.run_until_parked();
    assert_eq!(hub.posted(), []);

    // One of a contributor new to the repository.
    hub.stand("completed", Some("action_required"));
    click(vcx, "run-refresh");
    assert!(vcx.debug_bounds("run-rerun").is_none());
    click(vcx, "run-start");
    assert_eq!(hub.posted(), [("runs/9/approve".to_owned(), None)]);
}

#[gpui::test]
fn a_run_that_goes_on_is_read_again_until_it_ends(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    hub.stand("in_progress", None);
    follow(&ws, vcx, LINK);
    let reads = |vcx: &mut VisualTestContext| {
        for _ in 0..8 {
            vcx.executor().advance_clock(Duration::from_secs(3));
            vcx.run_until_parked();
        }
        let read = std::mem::take(&mut *hub.read.lock().unwrap());
        read.iter().filter(|path| *path == "runs/9").count()
    };
    assert_eq!(reads(vcx), 3, "when opened, then twice");
    hub.stand("completed", Some("success"));
    assert_eq!(reads(vcx), 1);
    assert_eq!(reads(vcx), 0, "it ended");

    // Behind another tab it is not read.
    hub.stand("in_progress", None);
    follow(&ws, vcx, LINK);
    assert!(reads(vcx) > 0);
    follow(&ws, vcx, "detente://open?repo=o/r&path=a.rs");
    assert_eq!(reads(vcx), 0);
}

#[gpui::test]
fn a_run_opened_without_the_network_comes_once_it_is_back(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    hub.stand("completed", Some("success"));
    let away = |on: bool| *hub.away.lock().unwrap() = on;
    let of = |vcx: &mut VisualTestContext| {
        let run = shown(&ws, vcx);
        run.read_with(vcx, |run, _| (run.title(), run.error.is_some()))
    };
    away(true);
    follow(&ws, vcx, LINK);
    assert_eq!(of(vcx), ("Run 9".into(), true));
    assert!(vcx.debug_bounds("run-error").is_some());
    // By itself, while it is in front.
    away(false);
    for _ in 0..4 {
        vcx.executor().advance_clock(Duration::from_secs(3));
        vcx.run_until_parked();
    }
    assert_eq!(of(vcx), ("release #7".into(), false));

    // Or asked for.
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    away(true);
    follow(&ws, vcx, LINK);
    away(false);
    click(vcx, "run-refresh");
    assert_eq!(of(vcx), ("release #7".into(), false));
}

#[gpui::test]
fn a_log_that_comes_late_does_not_take_the_user_off_what_they_went_to(cx: &mut TestAppContext) {
    let (dir, hub, ws, vcx) = open(cx);
    hub.stand("completed", Some("failure"));
    follow(&ws, vcx, LINK);
    let front = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.read(cx).active_view().unwrap().title(cx))
    };
    let tabs = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).tabs().count());
    let ask = |vcx: &mut VisualTestContext, name: &str| {
        let show = detente_gui::ShowCheckLog {
            root: dir.path().to_path_buf(),
            repository: Repository::new("o", "r"),
            job: 1,
            name: name.into(),
            step: None,
            failed: true,
        };
        vcx.update(|window, cx| window.dispatch_action(Box::new(show), cx));
    };
    ask(vcx, "build");
    let first = vcx.update(|_, cx| ws.read(cx).tabs().next().unwrap().id);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_view(Some(first), None, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(front(vcx), "detente: a.rs @ work tree", "behind");
    assert_eq!(tabs(vcx), 3);

    // Asked for from where they stay, it shows.
    ask(vcx, "test");
    vcx.run_until_parked();
    assert_ne!(front(vcx), "detente: a.rs @ work tree");
}

#[gpui::test]
fn runs_are_listed_and_open_in_one_tab_which_reopens(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    vcx.dispatch_action(detente_gui::ListRuns);
    vcx.run_until_parked();
    click(vcx, "run-9");
    let run = shown(&ws, vcx).entity_id();
    // The keys open it too, in the tab it has.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_pull_list(window, cx)));
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert_eq!(shown(&ws, vcx).entity_id(), run);

    vcx.dispatch_action(detente_gui::OpenInGitHub);
    let page = "https://github.com/o/r/actions/runs/9";
    assert_eq!(vcx.opened_url().as_deref(), Some(page));

    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("run-tab").is_none());
    vcx.dispatch_action(detente_gui::ReopenTab);
    vcx.run_until_parked();
    assert_ne!(shown(&ws, vcx).entity_id(), run);

    hub.read.lock().unwrap().clear();
    click(vcx, "runs-waiting");
    let read = hub.read.lock().unwrap().clone();
    assert!(read.contains(&"runs?per_page=50&status=action_required".to_owned()));
    assert!(vcx.debug_bounds("run-9").is_some());
    click(vcx, "runs-failed");
    assert!(vcx.debug_bounds("run-9").is_none());

    // That older ones are left out is said.
    assert!(vcx.debug_bounds("runs-more").is_none());
    *hub.many.lock().unwrap() = true;
    click(vcx, "runs-all");
    assert!(vcx.debug_bounds("run-149").is_some());
    assert!(vcx.debug_bounds("runs-more").is_some());
}

#[gpui::test]
fn runs_are_listed_by_workflow_and_checked_out_branch(cx: &mut TestAppContext) {
    let (dir, hub, _ws, vcx) = open(cx);
    vcx.dispatch_action(detente_gui::ListRuns);
    vcx.run_until_parked();
    let last = || hub.read.lock().unwrap().last().unwrap().clone();
    click(vcx, "runs-workflow");
    click(vcx, "runs-of-4");
    assert_eq!(last(), "workflows/4/runs?per_page=50");
    assert!(vcx.debug_bounds("run-9").is_none());
    // Choosing one hides them.
    assert!(vcx.debug_bounds("runs-of-3").is_none());

    click(vcx, "runs-workflow");
    click(vcx, "runs-of-3");
    assert!(vcx.debug_bounds("run-9").is_some());
    click(vcx, "runs-here");
    assert_eq!(last(), "workflows/3/runs?per_page=50&branch=main");
    // What else is listed by stays.
    click(vcx, "runs-failed");
    assert_eq!(
        last(),
        "workflows/3/runs?per_page=50&status=failure&branch=main"
    );
    click(vcx, "runs-all");

    // Choosing the workflow listed only hides them.
    hub.read.lock().unwrap().clear();
    click(vcx, "runs-workflow");
    click(vcx, "runs-of-3");
    assert!(hub.read.lock().unwrap().is_empty());
    assert!(vcx.debug_bounds("runs-of-3").is_none());
    click(vcx, "runs-workflow");
    click(vcx, "runs-of-all");
    assert_eq!(last(), "runs?per_page=50&branch=main");

    // Without a branch there is nothing to list by.
    git(dir.path(), &["checkout", "-q", "--detach"]);
    hub.read.lock().unwrap().clear();
    click(vcx, "refresh-pulls");
    assert!(hub.read.lock().unwrap().is_empty());
    assert!(vcx.debug_bounds("runs-here").is_some());
    click(vcx, "runs-here");
    assert!(vcx.debug_bounds("run-9").is_some());
}

#[gpui::test]
fn a_pull_request_shows_the_runs_that_wait_and_opens_a_check_s_run(cx: &mut TestAppContext) {
    let (dir, _hub, ws, vcx) = open(cx);
    let d = dir.path();
    let base = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "-b", "fix"]);
    std::fs::write(d.join("a.rs"), "two\n").unwrap();
    git(d, &["commit", "-qam", "fix"]);
    let mut pull = PullRequest::unread(Repository::new("o", "r"), 3);
    (pull.base_oid, pull.head_oid) = (base.clone(), git(d, &["rev-parse", "HEAD"]));
    // Its conversation opens when it has a description.
    pull.body = "Fixes it.".into();
    pull.checks = vec![Check {
        name: "build".into(),
        label: None,
        state: "success".into(),
        url: Some("https://github.com/o/r/actions/runs/9/job/1".into()),
        job: Some(1),
        run: Some(9),
    }];
    let open = Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull),
        base,
        pane: None,
    };
    run(vcx, open).unwrap();
    assert!(vcx.debug_bounds("waiting-run-9").is_some());
    click(vcx, "check-0");
    let run = shown(&ws, vcx).entity_id();
    vcx.dispatch_action(detente_gui::GoBack);
    vcx.run_until_parked();
    click(vcx, "review-run-9");
    assert_eq!(shown(&ws, vcx).entity_id(), run);
}

#[gpui::test]
fn an_agent_opens_what_a_link_is_to(cx: &mut TestAppContext) {
    let (dir, _hub, ws, vcx) = open(cx);
    let head = git(dir.path(), &["rev-parse", "HEAD"]);
    let mut follow = |link: &str| {
        let command = Command::Follow {
            repo: dir.path().to_path_buf(),
            link: link.into(),
        };
        let outcome = run(vcx, command);
        let front = vcx.update(|_, cx| {
            let ws = ws.read(cx);
            (ws.shown(), ws.active_view().map(|view| view.title(cx)))
        });
        match outcome {
            Ok(Outcome::Opened { view, .. }) => {
                assert_eq!(front.0, Some(view), "{link}");
                Ok(front.1.unwrap())
            }
            Ok(other) => panic!("{other:?}"),
            Err(error) => Err(error),
        }
    };
    assert_eq!(follow(LINK).unwrap(), "release #7");
    assert_eq!(follow("https://github.com/o/r/issues/4").unwrap(), "#4");
    let commit = follow(&format!("https://github.com/o/r/commit/{head}")).unwrap();
    assert!(commit.contains(&head[..7]), "{commit}");
    let gone = "https://github.com/o/r/commit/0123456";
    assert!(follow(gone).unwrap_err().contains("not in the repository"));
    let error = follow("https://github.com/o/other/issues/4").unwrap_err();
    assert!(error.contains("o/other is in no folder"), "{error}");
    let error = follow("https://github.com/o/r/releases").unwrap_err();
    assert!(error.contains("does not show"), "{error}");
}

#[gpui::test]
fn the_lists_are_of_the_repository_of_the_run_or_issue_in_front(cx: &mut TestAppContext) {
    let (_dir, _hub, ws, vcx) = open(cx);
    for link in [LINK, "https://github.com/o/r/issues/4"] {
        follow(&ws, vcx, link);
        let ids: Vec<u64> = vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let front = ws.shown();
            ws.panes()
                .iter()
                .flat_map(|pane| &pane.tabs)
                .map(|tab| tab.id)
                .filter(|id| Some(*id) != front)
                .collect()
        });
        for id in ids {
            vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close(id, window, cx)))
                .unwrap();
        }
        vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
            .unwrap();
        vcx.run_until_parked();
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_pull_list(window, cx)));
    }
}

#[gpui::test]
fn the_attempt_before_a_runs_last_is_a_click_away(cx: &mut TestAppContext) {
    let (_dir, hub, ws, vcx) = open(cx);
    follow(&ws, vcx, LINK);
    assert!(vcx.debug_bounds("run-attempts").is_none());
    *hub.again.lock().unwrap() = 2;
    click(vcx, "run-refresh");
    click(vcx, "run-attempts");
    let before = "https://github.com/o/r/actions/runs/9/attempts/2";
    assert_eq!(vcx.opened_url().as_deref(), Some(before));
}
