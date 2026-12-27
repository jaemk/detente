//! Questions asked in workspace windows (AGENT-4), in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;
use std::time::Duration;

use detente_core::command::{
    Anchor, Answer, Choice, Command, Lines, Outcome, Owner, PatchAnchor, Request, Target, ViewInfo,
};
use detente_core::settings::Settings;
use detente_gui::instance::{Instance, WorkspaceWindow};
use detente_gui::workspace::SideTab;
use gpui::{SystemNotificationResponse, TestAppContext, VisualTestContext};

/// What chooses an option of the question with its number.
const CHOOSE: &str = if cfg!(target_os = "macos") {
    "cmd-alt"
} else {
    "alt"
};

fn git(dir: &Path, args: &[&str]) {
    let ok = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// A repository with `a.rs`.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    std::fs::write(dir.path().join("a.rs"), "one\ntwo\nthree\n").unwrap();
    dir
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

fn choice(label: &str, anchor: Option<Anchor>) -> Choice {
    Choice {
        label: label.into(),
        anchor,
        patch: None,
    }
}

fn patch_choice(label: &str, repo: &Path, patch: &str) -> Choice {
    Choice {
        label: label.into(),
        anchor: None,
        patch: Some(PatchAnchor {
            repo: repo.to_path_buf(),
            patch: patch.into(),
        }),
    }
}

fn ask(options: Vec<Choice>, multiple: bool, free_text: bool) -> Command {
    Command::Ask {
        question: detente_core::command::Question {
            text: "Which?".into(),
            options,
            multiple,
            free_text,
        },
    }
}

fn answer(cx: &mut TestAppContext, question: u64) -> Result<Answer, String> {
    match run(cx, Command::GetAnswer { question })? {
        Outcome::Answer { answer, .. } => Ok(answer),
        other => panic!("{other:?}"),
    }
}

fn window(cx: &mut TestAppContext) -> WorkspaceWindow {
    cx.update(|cx| cx.global::<Instance>().windows[0].clone())
}

fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    let at = vcx.debug_bounds(selector).expect(selector).center();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
}

#[gpui::test]
fn a_question_takes_the_front_of_the_side_panel(cx: &mut TestAppContext) {
    use detente_gui::workspace::SideTab;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let anchor = Anchor {
        repo: d.to_path_buf(),
        path: d.join("a.rs"),
        rev: None,
        lines: Some(Lines { start: 2, end: 3 }),
        diff: false,
        base: None,
        pull: None,
    };
    let open = Command::Open {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    run(cx, ask(vec![choice("a", Some(anchor))], false, false)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let side = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            (
                ws.side_present.clone(),
                ws.side_front(),
                ws.side_panel_hidden(),
            )
        })
    };
    let (present, front, _) = side(vcx);
    assert_eq!(present, [SideTab::Question, SideTab::Activity]);
    assert_eq!(front, Some(SideTab::Question), "the question is in front");

    // The activity's tab shows it in the question's place.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.show_side_tab(SideTab::Activity, cx)));
    let (present, front, _) = side(vcx);
    assert_eq!(present, [SideTab::Question, SideTab::Activity]);
    assert_eq!(front, Some(SideTab::Activity));

    // Another question brings them to the front again.
    run(cx, ask(vec![choice("b", None)], false, false)).unwrap();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let (_, front, _) = side(vcx);
    assert_eq!(front, Some(SideTab::Question));
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.show_side_tab(SideTab::Activity, cx)));
    assert_eq!(side(vcx).1, Some(SideTab::Activity));

    // Once they are settled, the activity alone is hidden to its strip.
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| {
            ws.dismiss(1, cx).unwrap();
            ws.dismiss(2, cx).unwrap();
        })
    });
    let (present, front, hidden) = side(vcx);
    assert_eq!(present, [SideTab::Activity]);
    assert_eq!(front, Some(SideTab::Activity));
    assert!(hidden);
}

#[gpui::test]
fn questions_are_answered_in_the_panel(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let anchor = Anchor {
        repo: d.to_path_buf(),
        path: d.join("a.rs"),
        rev: None,
        lines: Some(Lines { start: 2, end: 3 }),
        diff: false,
        base: None,
        pull: None,
    };
    let missing = Anchor {
        path: "nope.rs".into(),
        ..anchor.clone()
    };
    let refused = run(cx, ask(vec![choice("x", Some(missing))], false, false));
    assert!(refused.unwrap_err().starts_with("option 1 (x): nope.rs: "));
    assert_eq!(
        run(cx, ask(Vec::new(), false, false)),
        Err("a question needs options or free_text".into())
    );

    let asked = run(
        cx,
        ask(
            vec![choice("a", Some(anchor)), choice("b", None)],
            false,
            true,
        ),
    );
    assert_eq!(
        asked,
        Ok(Outcome::Asked {
            window: 1,
            question: 1
        })
    );
    assert_eq!(answer(cx, 1), Ok(Answer::Pending));
    assert_eq!(answer(cx, 9), Err("no question 9".into()));

    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| ws.choose(1, 0, window, cx)).unwrap();
    });
    vcx.run_until_parked();
    let views = vcx.update(|_, cx| ws.read(cx).views(cx));
    assert_eq!(
        views
            .iter()
            .map(|v: &ViewInfo| v.path.clone())
            .collect::<Vec<_>>(),
        [Path::new("a.rs")],
        "choosing an option shows its anchor"
    );
    // A click on an option's radio chooses it, as one anywhere on its row does.
    vcx.run_until_parked();
    let mark = vcx
        .debug_bounds("option-mark-1")
        .expect("the second option's radio");
    assert!(
        vcx.debug_bounds("option-keys-1").is_some(),
        "the key that chooses it is shown"
    );
    vcx.simulate_click(mark.center(), gpui::Modifiers::none());
    assert_eq!(
        vcx.update(|_, cx| ws.read(cx).questions[0].chosen.clone()),
        [1]
    );

    // The text box took the focus when the question was asked, and has it still.
    vcx.simulate_input("because");
    let submitted = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.submit(1, cx)));
    let answered = Answer::Answered {
        chosen: vec![1],
        labels: vec!["b".into()],
        text: Some("because".into()),
    };
    assert_eq!(submitted, Ok(answered.clone()));
    assert_eq!(answer(vcx, 1), Ok(answered.clone()));
    assert_eq!(
        run(vcx, Command::CancelQuestion { question: 1 }),
        Ok(Outcome::Answer {
            question: 1,
            answer: answered
        }),
        "an answered question stays answered"
    );
}

#[gpui::test]
fn an_awaited_question_is_answered_once_settled(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let _dir = repo();
    run(
        cx,
        ask(vec![choice("a", None), choice("b", None)], false, false),
    )
    .unwrap();
    let wait = |timeout_ms| {
        let request = Request {
            id: 1,
            target: Target::Focused,
            session: None,
            named: false,
            command: Command::Await {
                check: Box::new(Command::GetAnswer { question: 1 }),
                timeout_ms,
            },
        };
        cx.update(|cx| {
            cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await)
        })
    };
    let pending = Ok(Outcome::Answer {
        question: 1,
        answer: Answer::Pending,
    });

    // Still pending when the wait runs out.
    let waiting = wait(200);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(150));
    cx.run_until_parked();
    assert!(!waiting.is_ready(), "held while pending");
    cx.executor().advance_clock(Duration::from_millis(100));
    assert_eq!(cx.foreground_executor().block_test(waiting), pending);

    // Answered while it waits.
    let waiting = wait(60_000);
    cx.run_until_parked();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| ws.choose(1, 1, window, cx)).unwrap();
        ws.update(cx, |ws, cx| ws.submit(1, cx)).unwrap();
    });
    vcx.executor().advance_clock(Duration::from_millis(50));
    let answered = Answer::Answered {
        chosen: vec![1],
        labels: vec!["b".into()],
        text: None,
    };
    assert_eq!(
        vcx.foreground_executor().block_test(waiting),
        Ok(Outcome::Answer {
            question: 1,
            answer: answered
        })
    );

    let refused = run(
        vcx,
        Command::Await {
            check: Box::new(Command::Ping),
            timeout_ms: 0,
        },
    );
    assert_eq!(
        refused,
        Err(
            "await takes get_answer, get_tour, get_proposal, get_conflicts, or count_messages"
                .into()
        )
    );
}

#[gpui::test]
fn options_can_show_changes(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    std::fs::write(d.join("a.rs"), "zero\none\ntwo\nthree\n").unwrap();
    let changes = |path: &str| Anchor {
        repo: d.to_path_buf(),
        path: path.into(),
        rev: None,
        lines: Some(Lines { start: 1, end: 1 }),
        diff: true,
        base: None,
        pull: None,
    };
    assert_eq!(
        run(
            cx,
            ask(vec![choice("x", Some(changes("b.rs")))], false, false)
        ),
        Err(
            "option 1 (x): b.rs did not change from HEAD to the work tree: give base to compare \
             from another revision, e.g. for a branch's changes\nnothing was added"
                .into()
        )
    );
    run(
        cx,
        ask(vec![choice("a", Some(changes("a.rs")))], false, false),
    )
    .unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| ws.choose(1, 0, window, cx)).unwrap();
    });
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let diff = ws.active_view().and_then(|v| v.diff().cloned()).unwrap();
        let diff = diff.read(cx);
        (diff.path().to_path_buf(), diff.cursor_row())
    });
    assert_eq!(
        shown,
        (
            "a.rs".into(),
            Some(detente_core::diff::Row::Added { new: 1 })
        ),
        "choosing it shows the file's changes at its line"
    );
}

#[gpui::test]
fn options_stay_on_their_lines_as_their_files_are_edited(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let anchor = Anchor {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: Some(Lines { start: 2, end: 3 }),
        diff: false,
        base: None,
        pull: None,
    };
    let options = vec![choice("a", Some(anchor)), choice("b", None)];
    run(cx, ask(options, false, false)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();

    std::fs::write(d.join("a.rs"), "zero\none\ntwo\nthree\n").unwrap();
    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    vcx.simulate_keystrokes(&format!("{CHOOSE}-1"));
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let ws = w.workspace.read(cx);
        let place = ws.questions[0].question.options[0].anchor.as_ref().unwrap();
        assert_eq!(place.describe(), "a.rs:3-4", "as the option says");
        let code = ws.active_view().unwrap().code().unwrap().read(cx);
        let shown: Vec<Lines> = code.highlights.iter().map(|h| h.lines).collect();
        assert_eq!(shown, [Lines { start: 3, end: 4 }]);
    });
}

#[gpui::test]
fn an_answer_is_listed_with_its_place_and_until_read_that_it_was_not(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let anchor = Anchor {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: Some(Lines { start: 2, end: 2 }),
        diff: false,
        base: None,
        pull: None,
    };
    let options = vec![choice("a", None), choice("b", Some(anchor))];
    run(cx, ask(options, false, true)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    vcx.simulate_input("because");
    vcx.simulate_keystrokes(&format!("{CHOOSE}-1"));
    vcx.simulate_keystrokes(&format!("{}-enter", detente_gui::SECONDARY));
    vcx.run_until_parked();
    // The activity alone is hidden to its strip.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.toggle_side_panel(cx)));
    vcx.run_until_parked();
    let summary = vcx.update(|_, cx| ws.read(cx).activity[0].summary());
    assert_eq!(summary, "question Which?: a, because");

    assert!(vcx.debug_bounds("activity-unread-0").is_some());
    answer(vcx, 1).unwrap();
    assert_eq!(vcx.debug_bounds("activity-unread-0"), None);

    click(vcx, "activity-0");
    let views = vcx.update(|_, cx| ws.read(cx).views(cx));
    let shown: Vec<_> = views.iter().map(|v| v.path.clone()).collect();
    assert_eq!(shown, [Path::new("a.rs")]);
}

#[gpui::test]
fn options_can_show_patches(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let first = "--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n-one\n+ONE\n two\n three\n";
    let second = "--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n one\n two\n-three\n+THREE\n";
    let stale = "--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,1 @@\n-nope\n+NOPE\n";
    let refused = run(cx, ask(vec![patch_choice("x", d, stale)], false, false));
    assert!(refused.unwrap_err().starts_with("option 1 (x): "));
    let both = Choice {
        anchor: Some(Anchor {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            diff: false,
            base: None,
            pull: None,
        }),
        ..patch_choice("x", d, first)
    };
    assert_eq!(
        run(cx, ask(vec![both], false, false)),
        Err("an option takes a path or a patch, not both".into())
    );

    let options = vec![patch_choice("a", d, first), patch_choice("b", d, second)];
    run(cx, ask(options, false, true)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let choose = |vcx: &mut VisualTestContext, index: usize| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| ws.choose(1, index, window, cx))
                .unwrap();
        });
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let active = ws.active_view().and_then(|v| v.diff().cloned()).unwrap();
            let label = active.read(cx).label.clone();
            (label, ws.tabs().count())
        })
    };
    assert_eq!(choose(vcx, 0), (Some("option: a".into()), 1));
    assert_eq!(choose(vcx, 1), (Some("option: b".into()), 2));
    assert_eq!(
        choose(vcx, 0),
        (Some("option: a".into()), 2),
        "an option's patch shows again in its view"
    );
    // What is typed meanwhile goes on being the answer.
    vcx.simulate_input("why");
    vcx.update(|_, cx| {
        let text = ws.read(cx).questions[0].text.clone().unwrap();
        assert_eq!(text.read(cx).value().as_ref(), "why");
    });
    assert_eq!(
        std::fs::read_to_string(d.join("a.rs")).unwrap(),
        "one\ntwo\nthree\n",
        "nothing is applied"
    );

    run(vcx, Command::CancelQuestion { question: 1 }).unwrap();
    vcx.simulate_input(" not");
    vcx.update(|_, cx| {
        let text = ws.read(cx).questions[0].text.clone().unwrap();
        assert_eq!(text.read(cx).value().as_ref(), "why not");
    });
    assert_eq!(
        vcx.update(|_, cx| ws.read(cx).tabs().count()),
        0,
        "the patches' views close with the question"
    );
}

#[gpui::test]
fn questions_of_several_options_dismissed_and_cancelled(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let options = || vec![choice("a", None), choice("b", None), choice("c", None)];
    run(cx, ask(options(), true, false)).unwrap();
    run(cx, ask(options(), false, false)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();

    let submitted = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.submit(1, cx)));
    assert_eq!(submitted, Err("choose an option or write an answer".into()));
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            for i in [2, 0, 1, 0] {
                ws.choose(1, i, window, cx).unwrap();
            }
            assert_eq!(ws.choose(1, 5, window, cx), Err("no option 5".into()));
        })
    });
    let submitted = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.submit(1, cx)));
    assert_eq!(
        submitted,
        Ok(Answer::Answered {
            chosen: vec![1, 2],
            labels: vec!["b".into(), "c".into()],
            text: None,
        })
    );
    assert_eq!(
        vcx.update(|_, cx| ws.read(cx).open_question().map(|q| q.id)),
        Some(2),
        "the next question shows"
    );
    assert_eq!(
        run(vcx, Command::CancelQuestion { question: 2 }),
        Ok(Outcome::Answer {
            question: 2,
            answer: Answer::Cancelled { text: None }
        })
    );
    run(vcx, ask(options(), false, false)).unwrap();
    let dismissed = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.dismiss(3, cx)));
    assert_eq!(dismissed, Ok(Answer::Dismissed));
    let again = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.dismiss(3, cx)));
    assert_eq!(again, Err("question 3 is closed".into()));
    assert!(vcx.update(|_, cx| ws.read(cx).open_question().is_none()));
    // The activity has what became of each.
    let listed: Vec<(Owner, String)> = vcx.update(|_, cx| {
        let entries = ws.read(cx).activity.iter();
        entries.map(|e| (e.owner, e.summary())).collect()
    });
    let expected = [
        (Owner::User, "question Which?: b, c"),
        (Owner::Agent, "question Which?: withdrawn"),
        (Owner::User, "question Which?: dismissed"),
    ];
    assert_eq!(listed, expected.map(|(owner, said)| (owner, said.into())));
}

#[gpui::test]
fn questions_are_answered_with_keys(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let options = || vec![choice("a", None), choice("b", None), choice("c", None)];
    run(cx, ask(options(), true, true)).unwrap();
    run(cx, ask(options(), false, false)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();

    // The text box has the focus; the keys work from it.
    vcx.simulate_input("why");
    vcx.simulate_keystrokes(&format!("{CHOOSE}-3 {CHOOSE}-1 {CHOOSE}-9"));
    let enter = format!("{}-enter", detente_gui::SECONDARY);
    vcx.simulate_keystrokes(&enter);
    assert_eq!(
        answer(vcx, 1),
        Ok(Answer::Answered {
            chosen: vec![0, 2],
            labels: vec!["a".into(), "c".into()],
            text: Some("why".into()),
        })
    );
    assert_eq!(
        answer(vcx, 2),
        Ok(Answer::Pending),
        "one key answers one question"
    );

    vcx.simulate_keystrokes(&enter);
    assert_eq!(answer(vcx, 2), Ok(Answer::Pending), "nothing chosen yet");
    vcx.simulate_keystrokes(&format!("{CHOOSE}-2"));
    vcx.simulate_keystrokes(&enter);
    assert_eq!(
        answer(vcx, 2),
        Ok(Answer::Answered {
            chosen: vec![1],
            labels: vec!["b".into()],
            text: None,
        })
    );
}

#[gpui::test]
fn a_question_leaves_the_focus_where_the_user_types(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let written = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = w.workspace.read(cx);
            let code = ws.tabs().next().unwrap().view.code().unwrap().read(cx);
            let text = ws.questions[0].text.as_ref();
            let answer = text.map(|text| text.read(cx).value().to_string());
            (code.editor.read(cx).value().to_string(), answer)
        })
    };
    let ask = || ask(vec![choice("a", None)], false, true);

    vcx.simulate_input("// wh");
    run(vcx, ask()).unwrap();
    vcx.simulate_input("y ");
    let text = "// why one\ntwo\nthree\n".to_owned();
    assert_eq!(written(vcx), (text.clone(), Some(String::new())));

    // Its box takes the focus from what is not one for text, as the file tree.
    vcx.update(|_, cx| w.workspace.update(cx, |ws, cx| ws.dismiss(1, cx)))
        .unwrap();
    vcx.dispatch_action(detente_gui::FocusFileTree);
    vcx.run_until_parked();
    run(vcx, ask()).unwrap();
    vcx.simulate_input("so");
    vcx.update(|_, cx| {
        let ws = w.workspace.read(cx);
        let answer = ws.questions[1].text.as_ref().unwrap().read(cx).value();
        assert_eq!(answer, "so");
    });
    assert_eq!(written(vcx).0, text);
}

#[gpui::test]
fn keys_meant_for_another_box_answer_no_question(cx: &mut TestAppContext) {
    use gpui::Focusable as _;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let anchor = Anchor {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: Some(Lines { start: 2, end: 2 }),
        diff: false,
        base: None,
        pull: None,
    };
    let options = vec![choice("a", Some(anchor)), choice("b", None)];
    run(cx, ask(options, false, true)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let send = format!("{}-enter", detente_gui::SECONDARY);

    // The key that sends a message for the agent.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
    vcx.simulate_input("wait");
    vcx.simulate_keystrokes(&format!("{CHOOSE}-2"));
    vcx.simulate_keystrokes(&send);
    vcx.run_until_parked();
    let sent = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.take_messages(cx)));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].note, "wait");
    assert_eq!(answer(vcx, 1), Ok(Answer::Pending));

    // Choosing with a key shows the option's code, and what is typed next goes on in the box.
    let text = vcx.update(|_, cx| ws.read(cx).questions[0].text.clone().unwrap());
    vcx.update(|window, cx| window.focus(&text.focus_handle(cx), cx));
    vcx.simulate_input("be");
    vcx.simulate_keystrokes(&format!("{CHOOSE}-1"));
    vcx.run_until_parked();
    assert_eq!(vcx.update(|_, cx| ws.read(cx).views(cx).len()), 1);
    vcx.simulate_input("cause");
    vcx.simulate_keystrokes(&send);
    vcx.run_until_parked();
    let answered = Answer::Answered {
        chosen: vec![0],
        labels: vec!["a".into()],
        text: Some("because".into()),
    };
    assert_eq!(answer(vcx, 1), Ok(answered));
    assert_eq!(vcx.update(|_, cx| ws.read(cx).notice.clone()), None);
}

/// What the agent adds waits behind a section of the side panel that is being written in.
#[gpui::test]
fn a_question_leaves_the_box_written_in_where_it_is(cx: &mut TestAppContext) {
    use detente_gui::workspace::SideTab;
    cx.update(detente_gui::init);
    let dir = repo();
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = window(cx);
    let ws = w.workspace.clone();
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
    let front = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| ws.read(cx).side_front())
    };
    assert_eq!(front(vcx), Some(SideTab::Messages));
    vcx.simulate_input("wa");
    run(vcx, ask(vec![choice("a", None)], false, false)).unwrap();
    assert_eq!(front(vcx), Some(SideTab::Messages));
    vcx.simulate_input("it");
    vcx.simulate_keystrokes(&format!("{}-enter", detente_gui::SECONDARY));
    let sent = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.take_messages(cx)));
    assert_eq!(sent[0].note, "wait");

    // One that comes while nothing is written there takes the front.
    vcx.dispatch_action(detente_gui::FocusFileTree);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.show_side_tab(SideTab::Activity, cx)));
    assert_eq!(front(vcx), Some(SideTab::Activity));
    run(vcx, ask(vec![choice("b", None)], false, false)).unwrap();
    assert_eq!(front(vcx), Some(SideTab::Question));
}

#[gpui::test]
fn open_questions_are_stepped_through(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let options = || vec![choice("a", None), choice("b", None)];
    run(cx, ask(options(), false, false)).unwrap();
    run(cx, ask(options(), false, false)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let shown =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).open_question().map(|q| q.id));

    assert_eq!(shown(vcx), Some(1), "the oldest");
    click(vcx, "next-question");
    assert_eq!(shown(vcx), Some(2));
    run(vcx, ask(options(), false, false)).unwrap();
    assert_eq!(shown(vcx), Some(2), "a new one does not change it");

    // The keys act on the one shown.
    vcx.simulate_keystrokes(&format!("{CHOOSE}-2"));
    vcx.simulate_keystrokes(&format!("{}-enter", detente_gui::SECONDARY));
    vcx.run_until_parked();
    assert!(matches!(answer(vcx, 2), Ok(Answer::Answered { .. })));
    assert_eq!(answer(vcx, 1), Ok(Answer::Pending));
    assert_eq!(shown(vcx), Some(1));
    click(vcx, "previous-question");
    assert_eq!(shown(vcx), Some(3), "around the end");
}

#[gpui::test]
fn a_question_is_dismissed_by_its_action(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let options = || vec![choice("a", None), choice("b", None)];
    run(cx, ask(options(), false, false)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();

    vcx.dispatch_action(detente_gui::DismissQuestion);
    vcx.run_until_parked();
    assert_eq!(answer(vcx, 1), Ok(Answer::Dismissed));
}

#[gpui::test]
fn a_question_cancelled_while_typing_its_answer_leaves_the_keys_working(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let options = || vec![choice("a", None), choice("b", None)];
    run(cx, ask(options(), false, true)).unwrap();
    run(cx, ask(options(), false, false)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();

    // The first question's text box has the focus when the agent cancels it: it stays there with
    // what was written, and the keys answer nothing else.
    vcx.simulate_input("half");
    let cancelled = Answer::Cancelled {
        text: Some("half".into()),
    };
    let outcome = run(vcx, Command::CancelQuestion { question: 1 }).unwrap();
    let expected = Outcome::Answer {
        question: 1,
        answer: cancelled.clone(),
    };
    assert_eq!(outcome, expected);
    assert!(vcx.debug_bounds("close-withdrawn").is_some());
    vcx.simulate_input(" a word");
    let enter = format!("{}-enter", detente_gui::SECONDARY);
    vcx.simulate_keystrokes(&format!("{CHOOSE}-2 {enter}"));
    let (shown, text) = vcx.update(|_, cx| {
        let open = w.workspace.read(cx).open_question().unwrap();
        (open.id, open.text.as_ref().unwrap().read(cx).value())
    });
    assert_eq!((shown, text.as_ref()), (1, "half a word"));
    assert_eq!(answer(vcx, 1), Ok(cancelled));
    assert_eq!(answer(vcx, 2), Ok(Answer::Pending));

    // Left, the next question has the keys.
    click(vcx, "close-withdrawn");
    vcx.simulate_keystrokes(&format!("{CHOOSE}-2"));
    vcx.simulate_keystrokes(&enter);
    assert_eq!(
        answer(vcx, 2),
        Ok(Answer::Answered {
            chosen: vec![1],
            labels: vec!["b".into()],
            text: None,
        })
    );
}

#[gpui::test]
fn a_withdrawn_question_stays_while_the_user_is_at_its_box(cx: &mut TestAppContext) {
    use gpui::Focusable as _;
    cx.update(detente_gui::init);
    let dir = repo();
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let ask = || ask(vec![choice("a", None)], false, true);
    let shown =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).open_question().map(|q| q.id));
    let focus = |vcx: &mut VisualTestContext, question: Option<usize>| {
        vcx.update(|window, cx| {
            let at = match question {
                Some(i) => (ws.read(cx).questions[i].text.as_ref().unwrap()).focus_handle(cx),
                None => ws.read(cx).active_view().unwrap().focus_handle(cx),
            };
            window.focus(&at, cx);
        });
        vcx.run_until_parked();
    };

    // With its box empty, until the focus leaves that.
    run(vcx, ask()).unwrap();
    run(vcx, Command::CancelQuestion { question: 1 }).unwrap();
    assert_eq!(answer(vcx, 1), Ok(Answer::Cancelled { text: None }));
    assert_eq!(shown(vcx), Some(1));
    focus(vcx, None);
    assert_eq!(shown(vcx), None);

    // With something written, also once the focus left it. Another one takes its place.
    run(vcx, ask()).unwrap();
    vcx.simulate_input("half");
    focus(vcx, None);
    run(vcx, Command::CancelQuestion { question: 2 }).unwrap();
    assert_eq!(shown(vcx), Some(2));
    run(vcx, ask()).unwrap();
    assert_eq!(shown(vcx), Some(3));

    // Not when the user is at it.
    focus(vcx, Some(2));
    vcx.simulate_input("so");
    run(vcx, Command::CancelQuestion { question: 3 }).unwrap();
    run(vcx, ask()).unwrap();
    assert_eq!(shown(vcx), Some(3));
    vcx.dispatch_action(detente_gui::DismissQuestion);
    vcx.run_until_parked();
    assert_eq!(shown(vcx), Some(4));
    vcx.simulate_input("mine");
    let texts = vcx.update(|_, cx| {
        let text = |i: usize| {
            let ws = ws.read(cx);
            let text = ws.questions[i].text.as_ref().unwrap();
            text.read(cx).value().to_string()
        };
        [text(1), text(2), text(3)]
    });
    assert_eq!(texts, ["half", "so", "mine"]);
    let code = vcx.update(|_, cx| {
        let view = ws.read(cx).active_view().unwrap().code().unwrap().read(cx);
        view.editor.read(cx).value().to_string()
    });
    assert_eq!(code, "one\ntwo\nthree\n");
}

#[gpui::test]
fn the_next_question_has_the_keys_once_one_is_answered(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ask = || ask(vec![choice("a", None)], false, true);
    let enter = format!("{}-enter", detente_gui::SECONDARY);

    // The file under the panel has the focus between the two, but nothing was typed there.
    run(vcx, ask()).unwrap();
    vcx.simulate_input("first");
    vcx.simulate_keystrokes(&enter);
    run(vcx, ask()).unwrap();
    vcx.simulate_input("second");
    vcx.simulate_keystrokes(&format!("{CHOOSE}-1 {enter}"));
    run(vcx, ask()).unwrap();
    vcx.simulate_input("third");
    vcx.simulate_keystrokes(&enter);
    let texts = [1, 2, 3].map(|question| match answer(vcx, question) {
        Ok(Answer::Answered { text, .. }) => text.unwrap(),
        other => panic!("{other:?}"),
    });
    assert_eq!(texts, ["first", "second", "third"]);
    let code = vcx.update(|_, cx| {
        let view = w.workspace.read(cx).active_view().unwrap();
        let code = view.code().unwrap().read(cx);
        code.editor.read(cx).value().to_string()
    });
    assert_eq!(code, "one\ntwo\nthree\n");
}

#[gpui::test]
fn a_question_in_a_window_not_in_front_is_notified(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    run(cx, ask(vec![choice("yes", None)], false, false)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| vcx.cx.shown_system_notifications();
    let in_front = vcx.update(|window, _| window.is_window_active());
    let before = shown(vcx).len();

    vcx.deactivate_window();
    let asked = run(vcx, ask(vec![choice("yes", None)], false, false)).unwrap();
    let Outcome::Asked {
        window: id,
        question,
    } = asked
    else {
        panic!("{asked:?}");
    };
    let all = shown(vcx);
    assert_eq!(all.len(), before + 1, "in front before: {in_front}");
    let last = all.last().unwrap();
    assert_eq!(last.tag, format!("window-{id}/question-{question}"));
    assert_eq!(last.title, "detente: the agent asks");
    assert_eq!(last.body, "Which?");

    // Clicking it brings the window and the question forward.
    vcx.update(|_, cx| {
        w.workspace.update(cx, |ws, cx| {
            ws.toggle_side_panel(cx);
            assert!(ws.side_panel_hidden());
        })
    });
    vcx.deactivate_window();
    vcx.cx
        .simulate_system_notification_response(SystemNotificationResponse {
            tag: last.tag.clone(),
            action_id: None,
        });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        assert!(window.is_window_active());
        let ws = w.workspace.read(cx);
        assert!(!ws.side_panel_hidden());
        assert_eq!(ws.side_front(), Some(SideTab::Question));
        let open = ws.open_question().map(|q| q.id);
        assert_eq!(open, Some(question), "the one it was about, not the oldest");
    });

    // In front, and turned off, nothing is sent.
    let count = shown(vcx).len();
    run(vcx, ask(vec![choice("yes", None)], false, false)).unwrap();
    assert_eq!(shown(vcx).len(), count, "in front");
    vcx.update(|_, cx| {
        let settings = Settings::parse("raise = false\n[notify]\nagent = false").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.deactivate_window();
    run(vcx, ask(vec![choice("yes", None)], false, false)).unwrap();
    assert_eq!(shown(vcx).len(), count, "turned off");
}

#[gpui::test]
fn the_side_panel_is_put_away_until_the_agent_adds_something(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    run(cx, ask(vec![choice("yes", None)], false, false)).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let hidden = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        let folded = vcx.update(|_, cx| ws.read(cx).side().unwrap().hidden);
        assert_eq!(folded, vcx.debug_bounds("show-side").is_some());
        folded
    };
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        let at = vcx.debug_bounds(selector).expect(selector).center();
        vcx.simulate_click(at, gpui::Modifiers::none());
    };
    assert!(!hidden(vcx));
    // Hidden with its question open, the strip marks that something waits.
    click(vcx, "hide-side");
    assert!(hidden(vcx));
    assert!(vcx.debug_bounds("side-waits").is_some());
    click(vcx, "show-side");
    assert!(!hidden(vcx));

    // Another question brings it back.
    click(vcx, "hide-side");
    assert!(hidden(vcx));
    run(vcx, ask(vec![choice("yes", None)], false, false)).unwrap();
    assert!(!hidden(vcx));

    // As does a message the user starts, in front of the questions.
    click(vcx, "hide-side");
    assert!(hidden(vcx));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
    assert!(!hidden(vcx));
    let front = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).side_front());
    assert_eq!(front(vcx), Some(SideTab::Messages));
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.show_side_tab(SideTab::Question, cx)));
    vcx.run_until_parked();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.compose_message(window, cx)));
    vcx.run_until_parked();
    assert_eq!(front(vcx), Some(SideTab::Messages));
}

#[gpui::test]
fn a_long_question_leaves_its_buttons_in_view(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let options = (0..60).map(|i| choice(&format!("option {i}"), None));
    let question = detente_core::command::Question {
        text: "It is long.\n\n".repeat(60),
        options: options.collect(),
        multiple: false,
        free_text: true,
    };
    run(cx, Command::Ask { question }).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let bottom = vcx.update(|window, _| window.viewport_size().height);
    let answer = vcx.debug_bounds("answer").unwrap();
    assert!(answer.bottom() <= bottom, "{answer:?} in {bottom:?}");
    let last = vcx.debug_bounds("option-mark-59").unwrap();
    assert!(last.top() > bottom, "{last:?} is scrolled to");
}
