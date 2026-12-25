//! Running a repository's tests in a tab (REVIEW-12), in gpui's headless test platform. The
//! commands are run by the shell.
#![cfg(unix)]

use std::path::Path;
use std::process::Command as Std;
use std::time::{Duration, Instant};

use detente_core::command::{Command, Request, Target};
use detente_core::github::PullRequest;
use detente_core::navigate::Location;
use detente_core::runs::End;
use detente_core::settings::Settings;
use detente_gui::hidden::HiddenTrees;
use detente_gui::instance::Instance;
use detente_gui::test_run::{State, TestRun};
use detente_gui::workspace::{View, Workspace};
use detente_gui::{Confirm, RunFailedTests, RunTests, SelectNext, SelectPrevious};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::json;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn run(cx: &mut TestAppContext, command: Command) {
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command,
    };
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    cx.foreground_executor().block_test(running).unwrap();
    cx.run_until_parked();
}

struct Setup {
    dir: tempfile::TempDir,
    trees: tempfile::TempDir,
    workspace: Entity<Workspace>,
    vcx: &'static mut VisualTestContext,
}

/// A window on `a.rs` of a repository whose tests are run by `command`.
fn setup(command: &str, cx: &mut TestAppContext) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("a.rs"), "one\ntwo\nthree\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let trees = tempfile::tempdir().unwrap();
    cx.update(detente_gui::init);
    cx.update(|cx| {
        let mut settings = Settings::default();
        settings.tests.command = command.into();
        detente_gui::settings::set(settings, cx);
        cx.set_global(HiddenTrees::at(trees.path().to_owned()));
    });
    let open = Command::Open {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open);
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    Setup {
        dir,
        trees,
        workspace: w.workspace,
        vcx,
    }
}

impl Setup {
    /// The run in front.
    fn shown(&mut self) -> Entity<TestRun> {
        self.vcx.run_until_parked();
        let view = (self.vcx).update(|_, cx| self.workspace.read(cx).active_view().cloned());
        match view {
            Some(View::TestRun(run)) => run,
            _ => panic!("no run of tests in front"),
        }
    }

    /// Lets time pass until `run` is as `done` says.
    fn wait(&mut self, run: &Entity<TestRun>, done: impl Fn(&TestRun) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !self.vcx.update(|_, cx| done(run.read(cx))) {
            let status = self.vcx.update(|_, cx| run.read(cx).status());
            assert!(Instant::now() < deadline, "{status}");
            std::thread::sleep(Duration::from_millis(10));
            self.vcx
                .executor()
                .advance_clock(Duration::from_millis(100));
            self.vcx.run_until_parked();
        }
    }

    fn code_shown(&mut self) -> (Location, Option<String>) {
        self.vcx.run_until_parked();
        self.vcx.update(|_, cx| {
            let ws = self.workspace.read(cx);
            let code = ws.active_view().unwrap().code().unwrap().read(cx);
            (code.location.clone(), code.rev.clone())
        })
    }
}

fn ended(run: &TestRun) -> bool {
    matches!(run.state, State::Ended(_))
}

#[gpui::test]
fn the_work_trees_tests_run_in_a_tab_whose_places_open(cx: &mut TestAppContext) {
    let command = "echo 'warning: a.rs:1:1'; echo; echo; echo 'error at a.rs:2:3'; exit 3";
    let mut s = setup(command, cx);
    s.vcx.dispatch_action(RunTests);
    let run = s.shown();
    s.wait(&run, ended);
    s.vcx.update(|_, cx| {
        let run = run.read(cx);
        assert_eq!(run.state, State::Ended(End::Failed(Some(3))));
        assert!(run.status().starts_with("failed (exit 3) in "));
        // The box has what ran.
        assert_eq!(run.command.read(cx).value(), command);
        // It is at the failure, past the warning.
        let at = run.selected.unwrap();
        assert_eq!(run.lines[at], "error at a.rs:2:3");
        assert_eq!(run.places.len(), 2);
    });

    // The keys go through the places, around the ends, and open one.
    let line = |s: &mut Setup| {
        s.vcx.update(|_, cx| {
            let run = run.read(cx);
            run.lines[run.selected.unwrap()].clone()
        })
    };
    s.vcx.dispatch_action(SelectNext);
    assert_eq!(line(&mut s), "warning: a.rs:1:1");
    s.vcx.dispatch_action(SelectPrevious);
    assert_eq!(line(&mut s), "error at a.rs:2:3");
    s.vcx.dispatch_action(Confirm);
    let to = Location {
        path: "a.rs".into(),
        line: 1,
        column: 2,
    };
    assert_eq!(s.code_shown(), (to, None));

    // Run again from the file, in the same tab, with the command typed there.
    s.vcx.update(|window, cx| {
        run.update(cx, |run, cx| {
            (run.command).update(cx, |input, cx| input.set_value("echo fine", window, cx))
        })
    });
    s.vcx.dispatch_action(RunTests);
    assert_eq!(s.shown(), run);
    s.wait(&run, ended);
    s.vcx.update(|_, cx| {
        let run = run.read(cx);
        assert_eq!(run.state, State::Ended(End::Passed));
        assert_eq!(run.lines.last().map(String::as_str), Some("fine"));
        assert!(run.places.is_empty() && run.selected.is_none());
    });
}

#[gpui::test]
fn the_tests_that_failed_are_counted_listed_and_run_again(cx: &mut TestAppContext) {
    // Stands for cargo: what it writes is by the tests asked for.
    let bin = tempfile::tempdir().unwrap();
    let cargo = bin.path().join("cargo");
    let script = "#!/bin/sh
if [ \"$3\" = --exact ]; then
    echo \"test $4 ... ok\"; echo \"test $5 ... FAILED\"; echo
    echo \"---- $5 stdout ----\"; echo 'panicked at a.rs:3:1'; echo
    echo 'test result: FAILED. 1 passed; 1 failed; 0 ignored'
    exit 101
fi
echo 'warning: unused'; echo ' --> a.rs:1:1'
echo 'test a ... ok'; echo 'test b ... FAILED'; echo 'test c ... FAILED'; echo
echo '---- b stdout ----'; echo 'panicked at a.rs:2:3'; echo
echo '---- c stdout ----'; echo 'no place'; echo
echo 'failures:'; echo '    b'; echo '    c'; echo
echo 'test result: FAILED. 1 passed; 2 failed; 0 ignored'; echo 'see a.rs:1:1'
exit 101
";
    std::fs::write(&cargo, script).unwrap();
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    let command = format!("{} test", cargo.display());
    let mut s = setup(&command, cx);
    s.vcx.dispatch_action(RunTests);
    let run = s.shown();
    s.wait(&run, ended);
    let selected = |s: &mut Setup| {
        s.vcx.run_until_parked();
        s.vcx.update(|_, cx| {
            let run = run.read(cx);
            (run.lines[run.selected.unwrap()].clone(), run.failure)
        })
    };
    let status = |s: &mut Setup| s.vcx.update(|_, cx| run.read(cx).status());
    assert!(status(&mut s).starts_with("2 failed, 1 passed in "));
    assert_eq!(selected(&mut s), ("panicked at a.rs:2:3".into(), Some(0)));
    let click = |s: &mut Setup, selector: &'static str| {
        s.vcx.run_until_parked();
        let at = s.vcx.debug_bounds(selector).unwrap().center();
        s.vcx.simulate_click(at, Modifiers::none());
        s.vcx.run_until_parked();
    };
    // One that names no place shows where it is said to have failed.
    click(&mut s, "failed-test-1");
    assert_eq!(selected(&mut s), ("---- c stdout ----".into(), Some(1)));
    click(&mut s, "failed-test-0");
    assert_eq!(selected(&mut s).1, Some(0));

    // A command of a path is not known to be cargo's.
    s.vcx.update(|_, cx| assert_eq!(run.read(cx).again(), None));
    let path = format!("PATH={}:$PATH", bin.path().display());
    let command = format!("{path} cargo test");
    s.vcx.update(|window, cx| {
        run.update(cx, |run, cx| {
            let command = command.clone();
            (run.command).update(cx, |input, cx| input.set_value(command, window, cx));
            run.start(window, cx);
        })
    });
    s.wait(&run, ended);
    s.vcx.run_until_parked();
    s.vcx.dispatch_action(RunFailedTests);
    s.wait(&run, |run| ended(run) && run.only_failed);
    assert!(status(&mut s).starts_with("1 failed, 1 passed in "));
    s.vcx.update(|_, cx| {
        let run = run.read(cx);
        assert_eq!(run.results.failures()[0].name, "c");
        // The box keeps the command for all of them, and what failed is run of that.
        assert_eq!(run.command.read(cx).value(), command);
        let again = format!("{command} -- --exact c");
        assert_eq!(run.again(), Some(again));
    });

    // Behind other windows it says when it ends, and a click shows its tab.
    assert_eq!(s.vcx.cx.shown_system_notifications(), []);
    s.vcx.dispatch_action(Confirm);
    assert_eq!(s.code_shown().0.line, 2);
    s.vcx.deactivate_window();
    (s.vcx).update(|window, cx| run.update(cx, |run, cx| run.start_failed(window, cx)));
    s.wait(&run, ended);
    s.vcx.run_until_parked();
    let told = s.vcx.cx.shown_system_notifications();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].title, "detente: tests failed");
    assert!(told[0].body.contains(": 1 failed, 1 passed in "));
    s.vcx
        .cx
        .simulate_system_notification_response(gpui::SystemNotificationResponse {
            tag: told[0].tag.clone(),
            action_id: None,
        });
    assert_eq!(s.shown(), run);
}

#[gpui::test]
fn a_run_is_stopped_and_one_without_a_command_asks_for_it(cx: &mut TestAppContext) {
    let mut s = setup("", cx);
    s.vcx.dispatch_action(RunTests);
    let run = s.shown();
    s.wait(&run, |run| run.state == State::Waiting);
    s.vcx.update(|window, cx| {
        run.update(cx, |run, cx| {
            let sleep = "echo started; sleep 90";
            (run.command).update(cx, |input, cx| input.set_value(sleep, window, cx));
            run.start(window, cx);
        })
    });
    s.wait(&run, |run| run.lines.iter().any(|line| line == "started"));
    s.vcx.update(|_, cx| run.update(cx, |run, cx| run.stop(cx)));
    s.wait(&run, ended);
    let state = s.vcx.update(|_, cx| run.read(cx).state.clone());
    assert_eq!(state, State::Ended(End::Stopped));
}

#[gpui::test]
fn quitting_stops_what_runs(cx: &mut TestAppContext) {
    let mut s = setup(
        "trap 'echo done > stopped; exit' TERM; echo started; read _ < fifo",
        cx,
    );
    let made = std::process::Command::new("mkfifo")
        .arg(s.dir.path().join("fifo"))
        .status();
    assert!(made.unwrap().success());
    s.vcx.dispatch_action(RunTests);
    let run = s.shown();
    s.wait(&run, |run| run.lines.iter().any(|line| line == "started"));
    // Not `quit` of the test's context, which frees that.
    s.vcx.cx.update(|cx| cx.shutdown());
    let stopped = s.dir.path().join("stopped");
    let deadline = Instant::now() + Duration::from_secs(60);
    while !stopped.exists() {
        assert!(Instant::now() < deadline, "still running");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui::test]
fn a_pull_requests_tests_run_in_its_code_once_allowed(cx: &mut TestAppContext) {
    let mut s = setup("pwd; echo a.rs:1; grep . a.rs", cx);
    let d = s.dir.path().to_owned();
    let base = git(&d, &["rev-parse", "HEAD"]);
    git(&d, &["checkout", "-qb", "fix"]);
    std::fs::write(d.join("a.rs"), "fixed\n").unwrap();
    git(&d, &["commit", "-qam", "two"]);
    let head = git(&d, &["rev-parse", "HEAD"]);
    git(&d, &["checkout", "-q", "main"]);
    let pull: PullRequest = serde_json::from_value(json!({
        "id": "PR_1", "repository": {"owner": "o", "name": "n"}, "number": 7, "title": "t",
        "body": "", "url": "u", "state": "open", "draft": false, "author": "ana",
        "base_ref": "main", "head_ref": "fix", "base_oid": base, "head_oid": head,
        "head_repository": "o/n", "additions": 1, "deletions": 3, "files": [], "threads": [],
    }))
    .unwrap();
    let open = Command::OpenPr {
        repo: d.clone(),
        pull: Box::new(pull),
        base,
        pane: None,
    };
    run(s.vcx, open);

    s.vcx.dispatch_action(RunTests);
    s.vcx.simulate_prompt_answer("Cancel");
    s.vcx.run_until_parked();
    let tabs = |s: &mut Setup| s.vcx.update(|_, cx| s.workspace.read(cx).tabs().count());
    assert_eq!(tabs(&mut s), 2, "not run");
    s.vcx.dispatch_action(RunTests);
    s.vcx.simulate_prompt_answer("Run");
    let run = s.shown();
    s.wait(&run, ended);
    let trees = s.trees.path().canonicalize().unwrap();
    let (title, lines) = (s.vcx).update(|_, cx| (run.read(cx).title(), run.read(cx).lines.clone()));
    assert_eq!(title, "Tests: #7");
    let [.., root, _, text] = &lines[..] else {
        panic!("{lines:?}");
    };
    assert!(Path::new(root).starts_with(&trees), "{root}");
    assert_eq!(text, "fixed");

    // Its places are in the pull request's head.
    s.vcx.dispatch_action(SelectNext);
    s.vcx.dispatch_action(Confirm);
    let (to, rev) = s.code_shown();
    assert_eq!((to.path.as_path(), rev), (Path::new("a.rs"), Some(head)));

    // Closed, its copy of the code goes.
    let root = Path::new(root).to_owned();
    s.vcx.update(|window, cx| {
        let view = View::TestRun(run.clone());
        window.focus(&view.focus_handle(cx), cx);
    });
    let id = s.vcx.update(|_, cx| {
        let ws = s.workspace.read(cx);
        let mut tabs = ws.tabs();
        tabs.find(|tab| matches!(tab.view, View::TestRun(_)))
            .unwrap()
            .id
    });
    s.vcx.update(|window, cx| {
        s.workspace.update(cx, |ws, cx| {
            ws.focus_view(Some(id), None, window, cx).unwrap()
        })
    });
    s.vcx.dispatch_action(detente_gui::CloseTab);
    s.vcx.run_until_parked();
    drop(run);
    s.vcx.update(|_, _| ());
    s.vcx.run_until_parked();
    assert!(!root.exists());
}
