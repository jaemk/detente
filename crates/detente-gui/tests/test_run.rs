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
use detente_gui::test_run::{State, TestRun, Which};
use detente_gui::workspace::{View, Workspace};
use detente_gui::{Confirm, RunFailedTests, RunTestHere, RunTests, SelectNext, SelectPrevious};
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
fn a_run_that_ends_leaves_the_user_at_the_line_they_went_to(cx: &mut TestAppContext) {
    let command = "echo 'error at a.rs:1:1'; echo 'error at a.rs:2:3'
        until [ -e go ]; do sleep 0.05; done; exit 1";
    let mut s = setup(command, cx);
    s.vcx.dispatch_action(RunTests);
    let run = s.shown();
    s.wait(&run, |run| run.lines.len() == 2);
    s.vcx.dispatch_action(SelectNext);
    s.vcx.dispatch_action(SelectNext);
    let selected = |s: &mut Setup| s.vcx.update(|_, cx| run.read(cx).selected);
    assert_eq!(selected(&mut s), Some(1));
    std::fs::write(s.dir.path().join("go"), "").unwrap();
    s.wait(&run, ended);
    assert_eq!(selected(&mut s), Some(1));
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
    s.wait(&run, |run| {
        ended(run) && matches!(run.which, Which::Failed(_))
    });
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

/// Writes a `pytest` to `dir` that says what it is given, and tests for it.
fn python(dir: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let program = dir.join("pytest");
    std::fs::write(&program, "#!/bin/sh\necho \"given: $*\"\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let tests =
        "def helper():\n    pass\n\ndef test_one():\n    pass\n\ndef test_two():\n    pass\n";
    std::fs::write(dir.join("test_a.py"), tests).unwrap();
}

#[gpui::test]
fn the_test_at_the_cursor_or_clicked_is_run_by_itself(cx: &mut TestAppContext) {
    let mut s = setup("./pytest -q", cx);
    python(s.dir.path());
    let open = Command::Open {
        repo: s.dir.path().to_path_buf(),
        path: "test_a.py".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(s.vcx, open.clone());
    let code = s.vcx.update(|_, cx| {
        let code = s.workspace.read(cx).active_view().unwrap().code();
        code.unwrap().clone()
    });
    s.vcx.run_until_parked();
    let marked = s.vcx.update(|_, cx| code.read(cx).tests_marked().to_vec());
    assert_eq!(marked, [3, 6]);

    // By its mark.
    let mark = (s.vcx).update(|_, cx| code.read(cx).test_bounds(6, cx).unwrap());
    s.vcx.simulate_click(mark.center(), Modifiers::default());
    let run_ = s.shown();
    s.wait(&run_, ended);
    let said = |s: &mut Setup| {
        s.vcx.update(|_, cx| {
            let run = run_.read(cx);
            let command = run.command.read(cx).value().to_string();
            (run.lines.clone(), command)
        })
    };
    let whole = "./pytest -q".to_owned();
    let of = |given: &str| vec![format!("given: -q{given}")];
    assert_eq!(said(&mut s), (of(" test_a.py::test_two"), whole.clone()));

    // Again from its tab, then all of them.
    s.vcx.dispatch_action(RunTestHere);
    s.wait(&run_, ended);
    assert_eq!(said(&mut s).0, of(" test_a.py::test_two"));
    s.vcx.dispatch_action(RunTests);
    s.wait(&run_, ended);
    assert_eq!(said(&mut s), (of(""), whole.clone()));
    assert!(s.vcx.update(|_, cx| run_.read(cx).one().is_none()));

    // By the cursor, whose file is saved first: a line typed above does not lose it.
    run(s.vcx, open);
    s.vcx.simulate_input("import x\n");
    s.vcx.dispatch_action(RunTestHere);
    s.wait(&run_, ended);
    assert_eq!(said(&mut s).0, of(" test_a.py"), "in no test, the file's");
    let saved = std::fs::read_to_string(s.dir.path().join("test_a.py")).unwrap();
    assert!(saved.starts_with("import x\n"));
}

#[gpui::test]
fn the_marks_beside_tests_say_how_they_ended(cx: &mut TestAppContext) {
    let mut s = setup("./pytest", cx);
    python(s.dir.path());
    let program = "#!/bin/sh
if [ -e broken ]; then
    echo '=================== FAILURES ==================='
    echo '___________________ test_two ___________________'
    echo 'test_a.py:8: AssertionError'
    echo '=========== short test summary info ============'
    echo 'FAILED test_a.py::test_two - assert 0'
    echo '========= 1 failed, 1 passed in 0.01s =========='
    exit 1
fi
echo '============== 1 passed in 0.01s ==============='
";
    std::fs::write(s.dir.path().join("pytest"), program).unwrap();
    std::fs::write(s.dir.path().join("broken"), "").unwrap();
    let open = Command::Open {
        repo: s.dir.path().to_path_buf(),
        path: "test_a.py".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(s.vcx, open.clone());
    let code = s.vcx.update(|_, cx| {
        let code = s.workspace.read(cx).active_view().unwrap().code();
        code.unwrap().clone()
    });
    s.vcx.run_until_parked();
    let passed = |s: &mut Setup| {
        s.vcx.run_until_parked();
        (s.vcx).update(|_, cx| [3, 6].map(|line| code.read(cx).test_passed(line, cx)))
    };
    assert_eq!(passed(&mut s), [None, None]);

    s.vcx.dispatch_action(RunTests);
    let run_ = s.shown();
    s.wait(&run_, ended);
    assert_eq!(passed(&mut s), [None, Some(false)]);

    // Those that failed again, then the other by itself.
    std::fs::remove_file(s.dir.path().join("broken")).unwrap();
    (s.vcx).update(|window, cx| run_.update(cx, |run, cx| run.start_failed(window, cx)));
    s.wait(&run_, ended);
    assert_eq!(passed(&mut s), [None, Some(true)]);
    run(s.vcx, open.clone());
    let mark = (s.vcx).update(|_, cx| code.read(cx).test_bounds(3, cx).unwrap());
    s.vcx.simulate_click(mark.center(), Modifiers::default());
    s.wait(&run_, ended);
    assert_eq!(passed(&mut s), [Some(true), Some(true)]);

    // They go with their tests when lines are typed over them.
    run(s.vcx, open);
    s.vcx.simulate_input("import x\n");
    s.vcx.executor().advance_clock(Duration::from_secs(1));
    s.vcx.run_until_parked();
    let passed = (s.vcx).update(|_, cx| [4, 7].map(|line| code.read(cx).test_passed(line, cx)));
    assert_eq!(passed, [Some(true), Some(true)]);
}

#[gpui::test]
fn unsaved_edits_are_saved_before_the_tests_run(cx: &mut TestAppContext) {
    let mut s = setup("grep . a.rs", cx);
    let code = s.vcx.update(|_, cx| {
        let code = s.workspace.read(cx).active_view().unwrap().code();
        code.unwrap().clone()
    });
    s.vcx.simulate_input("a");
    s.vcx.dispatch_action(RunTests);
    let run = s.shown();
    s.wait(&run, ended);
    let first = |s: &mut Setup| s.vcx.update(|_, cx| run.read(cx).lines[0].clone());
    assert_eq!(first(&mut s), "aone");

    // From the run's tab too.
    let edit = |text: &str, s: &mut Setup| {
        code.update_in(s.vcx, |code, window, cx| {
            let editor = code.editor.clone();
            editor.update(cx, |state, cx| state.replace(text, window, cx));
        });
        s.vcx.dispatch_action(RunTests);
        assert_eq!(s.shown(), run);
        s.wait(&run, |run| !run.running());
    };
    edit("b", &mut s);
    assert_eq!(first(&mut s), "abone");

    // Not over a change made on disk since.
    std::fs::write(s.dir.path().join("a.rs"), "theirs\n").unwrap();
    edit("c", &mut s);
    let status = s.vcx.update(|_, cx| run.read(cx).status());
    assert_eq!(status, "not started: could not save a.rs: changed on disk");

    // One deleted on disk is not written again for them.
    code.update_in(s.vcx, |code, window, cx| code.save(window, cx));
    code.update_in(s.vcx, |code, window, cx| code.save(window, cx));
    std::fs::remove_file(s.dir.path().join("a.rs")).unwrap();
    code.update_in(s.vcx, |code, window, cx| code.check_disk(window, cx));
    s.vcx.dispatch_action(RunTests);
    s.wait(&run, |run| !run.running());
    assert!(!s.dir.path().join("a.rs").exists());
}

#[gpui::test]
fn a_run_still_going_is_named_when_another_is_asked_for(cx: &mut TestAppContext) {
    let mut s = setup("./pytest", cx);
    python(s.dir.path());
    let slow = "#!/bin/sh\necho \"given: $*\"\nsleep 90\n";
    std::fs::write(s.dir.path().join("pytest"), slow).unwrap();
    let open = Command::Open {
        repo: s.dir.path().to_path_buf(),
        path: "test_a.py".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(s.vcx, open.clone());
    let run_here = |line: usize, s: &mut Setup| {
        s.vcx.update(|window, cx| {
            (s.workspace).update(cx, |ws, cx| ws.run_test_here(Some(line), window, cx))
        });
        s.shown()
    };
    let shown = run_here(3, &mut s);
    s.wait(&shown, |run| !run.lines.is_empty());
    run(s.vcx, open);
    assert_eq!(run_here(6, &mut s), shown);
    let lines = s.vcx.update(|_, cx| shown.read(cx).lines.clone());
    assert_eq!(lines, ["given: test_a.py::test_one"]);
    let notice = |s: &mut Setup| s.vcx.update(|_, cx| s.workspace.read(cx).notice.clone());
    let going = "not started: the run of test_one is still going";
    assert_eq!(notice(&mut s).as_deref(), Some(going));
    s.vcx
        .update(|_, cx| shown.update(cx, |run, cx| run.stop(cx)));
    s.wait(&shown, ended);
}

#[gpui::test]
fn a_file_without_tests_says_so(cx: &mut TestAppContext) {
    let s = setup("./pytest", cx);
    std::fs::write(s.dir.path().join("notes.txt"), "one\n").unwrap();
    let open = Command::Open {
        repo: s.dir.path().to_path_buf(),
        path: "notes.txt".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(s.vcx, open);
    s.vcx.dispatch_action(RunTestHere);
    s.vcx.run_until_parked();
    let told = s.vcx.update(|_, cx| {
        let ws = s.workspace.read(cx);
        assert!(!ws.tabs().any(|tab| matches!(tab.view, View::TestRun(_))));
        ws.notice.clone()
    });
    let expected = "notes.txt has no tests to run by themselves";
    assert_eq!(told.as_deref(), Some(expected));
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
fn a_test_in_a_pull_requests_diff_is_run_in_its_code(cx: &mut TestAppContext) {
    let mut s = setup("./pytest", cx);
    let d = s.dir.path().to_owned();
    let base = git(&d, &["rev-parse", "HEAD"]);
    git(&d, &["checkout", "-qb", "fix"]);
    python(&d);
    git(&d, &["add", "test_a.py", "pytest"]);
    git(&d, &["commit", "-qm", "two"]);
    let head = git(&d, &["rev-parse", "HEAD"]);
    git(&d, &["checkout", "-q", "main"]);
    let pull: PullRequest = serde_json::from_value(json!({
        "id": "PR_1", "repository": {"owner": "o", "name": "n"}, "number": 7, "title": "t",
        "body": "", "url": "u", "state": "open", "draft": false, "author": "ana",
        "viewer_is_author": true,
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
    let diff = s.vcx.update(|_, cx| {
        let diff = s.workspace.read(cx).active_view().unwrap().diff();
        diff.unwrap().clone()
    });
    s.vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            let paths = diff.files.iter().map(|file| file.path.as_path());
            let at = paths.collect::<Vec<_>>();
            let at = at.iter().position(|path| *path == Path::new("test_a.py"));
            diff.select(at.unwrap(), window, cx);
        })
    });
    let row = s.vcx.debug_bounds("row-4").unwrap();
    s.vcx.simulate_click(row.center(), Modifiers::default());
    s.vcx.dispatch_action(RunTestHere);
    let shown = s.shown();
    s.wait(&shown, ended);
    let (title, lines) =
        (s.vcx).update(|_, cx| (shown.read(cx).title(), shown.read(cx).lines.clone()));
    assert_eq!(title, "Tests: #7");
    assert_eq!(lines, ["given: test_a.py::test_one"]);
}

#[gpui::test]
fn a_pull_request_that_moved_on_is_tested_as_it_is_now(cx: &mut TestAppContext) {
    let mut s = setup("grep . a.rs", cx);
    let d = s.dir.path().to_owned();
    let base = git(&d, &["rev-parse", "HEAD"]);
    git(&d, &["checkout", "-qb", "fix"]);
    let commit = |text: &str| {
        std::fs::write(d.join("a.rs"), text).unwrap();
        git(&d, &["commit", "-qam", text]);
        git(&d, &["rev-parse", "HEAD"])
    };
    let open = |head: &str, s: &mut Setup| {
        let pull: PullRequest = serde_json::from_value(json!({
            "id": "PR_1", "repository": {"owner": "o", "name": "n"}, "number": 7, "title": "t",
            "body": "", "url": "u", "state": "open", "draft": false, "author": "ana",
            "viewer_is_author": true,
            "base_ref": "main", "head_ref": "fix", "base_oid": base, "head_oid": head,
            "head_repository": "o/n", "additions": 1, "deletions": 3, "files": [], "threads": [],
        }))
        .unwrap();
        let open = Command::OpenPr {
            repo: d.clone(),
            pull: Box::new(pull),
            base: base.clone(),
            pane: None,
        };
        run(s.vcx, open);
    };
    open(&commit("first"), &mut s);
    s.vcx.dispatch_action(RunTests);
    let shown = s.shown();
    s.wait(&shown, ended);
    let of = |s: &mut Setup| {
        s.vcx.run_until_parked();
        let newer = s.vcx.debug_bounds("test-newer").is_some();
        (s.vcx).update(|_, cx| (shown.read(cx).lines.clone(), newer))
    };
    assert_eq!(of(&mut s), (vec!["first".into()], false));

    // Its tab says so, and runs them there.
    let head = commit("second");
    open(&head, &mut s);
    let focus = |s: &mut Setup| {
        s.vcx.update(|window, cx| {
            s.workspace.update(cx, |ws, cx| {
                let mut tabs = ws.tabs();
                let tab = tabs.find(|tab| matches!(tab.view, View::TestRun(_)));
                let id = tab.unwrap().id;
                drop(tabs);
                ws.focus_view(Some(id), None, window, cx).unwrap()
            })
        });
    };
    focus(&mut s);
    assert_eq!(of(&mut s), (vec!["first".into()], true));
    s.vcx.dispatch_action(RunTests);
    s.wait(&shown, |run| {
        ended(run) && run.lines.first().is_some_and(|line| line == "second")
    });
    assert_eq!(of(&mut s), (vec!["second".into()], false));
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
