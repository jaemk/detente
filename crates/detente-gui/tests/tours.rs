//! Tours given in workspace windows (AGENT-5), in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;

use detente_core::command::{
    Command, Lines, Mark, Outcome, Place, Reaction, Request, Step, Style, Target, TourStatus,
    Verdict,
};
use detente_core::diff::Row;
use detente_gui::instance::{Instance, WorkspaceWindow};
use gpui::{Focusable, Modifiers, TestAppContext, VisualTestContext};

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

/// A repository with `a.rs` changed in the work tree and `b.rs` not.
fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("a.rs"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(d.join("b.rs"), "b1\nb2\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    std::fs::write(d.join("a.rs"), "zero\none\ntwo\nthree\n").unwrap();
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

fn step(repo: &Path, path: &str, lines: Option<Lines>, diff: bool) -> Step {
    Step {
        note: format!("about **{path}**"),
        place: Place {
            repo: repo.to_path_buf(),
            path: path.into(),
            rev: None,
            lines,
            diff,
            base: None,
            pull: None,
        },
        highlights: Vec::new(),
    }
}

fn state(cx: &mut TestAppContext, tour: u64) -> (TourStatus, usize, Vec<Reaction>) {
    match run(cx, Command::GetTour { tour }) {
        Ok(Outcome::Tour {
            status,
            step,
            reactions,
            ..
        }) => (status, step, reactions),
        other => panic!("{other:?}"),
    }
}

/// The reaction to a step seen without a word.
fn seen() -> Reaction {
    Reaction {
        seen: true,
        ..Reaction::default()
    }
}

fn window(cx: &mut TestAppContext) -> WorkspaceWindow {
    cx.update(|cx| cx.global::<Instance>().windows[0].clone())
}

#[gpui::test]
fn tours_walk_through_files_and_diffs(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let line = |n| Some(Lines { start: n, end: n });

    assert_eq!(
        run(cx, Command::Tour { steps: Vec::new() }),
        Err("a tour needs steps".into())
    );
    let missing = run(
        cx,
        Command::Tour {
            steps: vec![step(d, "nope.rs", None, false)],
        },
    );
    assert!(
        missing
            .unwrap_err()
            .starts_with("step 1 (about nope.rs): nope.rs: ")
    );
    assert_eq!(
        run(
            cx,
            Command::Tour {
                steps: vec![step(d, "a.rs", None, false), step(d, "b.rs", None, true)]
            }
        ),
        Err(
            "step 2 (about b.rs): b.rs did not change from HEAD to the work tree: give base to \
             compare from another revision, e.g. for a branch's changes\nnothing was added"
                .into()
        )
    );

    let steps = vec![
        step(d, "b.rs", line(2), false),
        step(d, "a.rs", line(1), true),
    ];
    assert_eq!(
        run(cx, Command::Tour { steps }),
        Ok(Outcome::TourStarted { window: 1, tour: 1 })
    );
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let view = ws.active_view().unwrap();
            let path = match (view.code(), view.diff()) {
                (Some(code), _) => code.read(cx).location.path.clone(),
                (_, Some(diff)) => diff.read(cx).path().to_path_buf(),
                _ => unreachable!(),
            };
            let row = view.diff().and_then(|d| d.read(cx).cursor_row());
            (path, row)
        })
    };
    assert_eq!(shown(vcx), ("b.rs".into(), None), "the first step shows");
    assert_eq!(
        state(vcx, 1),
        (TourStatus::Pending, 0, vec![seen(), Reaction::default()])
    );

    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| ws.judge(1, Verdict::Agree, cx))
            .unwrap()
    });
    let comment = vcx.update(|_, cx| ws.read(cx).tours[0].comment.clone());
    vcx.update(|window, cx| window.focus(&comment.focus_handle(cx), cx));
    vcx.simulate_input("fine");
    vcx.simulate_keystrokes("f9");
    assert_eq!(
        shown(vcx),
        ("a.rs".into(), Some(Row::Added { new: 1 })),
        "a diff step shows its file at the line in the new version"
    );
    let agreed = Reaction {
        verdict: Some(Verdict::Agree),
        comment: Some("fine".into()),
        ..seen()
    };
    assert_eq!(
        state(vcx, 1),
        (TourStatus::Pending, 1, vec![agreed.clone(), seen()])
    );

    // Back restores the step's comment; the verdict toggles off when chosen again.
    vcx.update(|window, cx| window.focus(&comment.focus_handle(cx), cx));
    vcx.simulate_keystrokes("shift-f9");
    assert_eq!(shown(vcx).0, Path::new("b.rs"));
    assert_eq!(
        vcx.update(|_, cx| comment.read(cx).value().to_string()),
        "fine"
    );
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| ws.judge(1, Verdict::Agree, cx))
            .unwrap()
    });
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.finish_tour(1, cx)).unwrap());
    let (status, at, reactions) = state(vcx, 1);
    assert_eq!((status, at), (TourStatus::Done, 0));
    assert_eq!(reactions[0].verdict, None);
    assert_eq!(
        run(vcx, Command::CancelTour { tour: 1 }).map(|_| state(vcx, 1).0),
        Ok(TourStatus::Done),
        "a finished tour stays finished"
    );

    let steps = vec![step(d, "b.rs", None, false)];
    run(vcx, Command::Tour { steps }).unwrap();
    run(vcx, Command::CancelTour { tour: 2 }).unwrap();
    assert_eq!(state(vcx, 2).0, TourStatus::Cancelled);
    assert_eq!(
        run(vcx, Command::GetTour { tour: 9 }),
        Err("no tour 9".into())
    );
    assert!(vcx.update(|_, cx| ws.read(cx).open_tour().is_none()));
}

#[gpui::test]
fn step_highlights_show_while_the_step_does(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let lines = |start, end| Lines { start, end };

    let mut first = step(d, "a.rs", Some(lines(1, 1)), false);
    first.highlights = vec![
        Mark {
            lines: lines(3, 4),
            style: None,
            note: Some("the *callers*".into()),
        },
        Mark {
            lines: lines(2, 2),
            style: Some(Style::Warning),
            note: None,
        },
    ];
    let steps = vec![first, step(d, "b.rs", None, false)];
    run(cx, Command::Tour { steps }).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let marks = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let code = ws.tabs().find_map(|t| t.view.code().cloned()).unwrap();
            code.read(cx)
                .highlights
                .iter()
                .map(|h| (h.lines, h.style, h.note.clone()))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        marks(vcx),
        [
            (lines(1, 1), Style::Focus, None),
            (lines(3, 4), Style::Info, Some("the *callers*".into())),
            (lines(2, 2), Style::Warning, None),
        ],
        "the step's lines, then its highlights"
    );

    vcx.simulate_keystrokes("f9");
    assert_eq!(
        marks(vcx),
        [(lines(1, 1), Style::Focus, None)],
        "leaving the step clears its highlights"
    );
    vcx.simulate_keystrokes("shift-f9");
    assert_eq!(marks(vcx).len(), 3, "going back shows them again");
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.cancel_tour(1, cx)).unwrap());
    assert_eq!(marks(vcx).len(), 1, "ending the tour clears them");
}

#[gpui::test]
fn steps_stay_on_their_lines_as_their_files_are_edited(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let line = |n| Lines { start: n, end: n };
    let mut second = step(d, "a.rs", Some(line(1)), false);
    second.highlights = vec![Mark {
        lines: line(3),
        style: None,
        note: Some("the callers".into()),
    }];
    let steps = vec![step(d, "b.rs", None, false), second];
    run(cx, Command::Tour { steps }).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();

    let text = std::fs::read_to_string(d.join("a.rs")).unwrap();
    std::fs::write(d.join("a.rs"), format!("new\nnewer\n{text}")).unwrap();
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    vcx.run_until_parked();
    vcx.simulate_keystrokes("f9");
    vcx.run_until_parked();
    let marks = vcx.update(|_, cx| {
        let ws = w.workspace.read(cx);
        let code = ws.active_view().unwrap().code().unwrap().read(cx);
        let marks = code.highlights.iter();
        marks.map(|h| (h.lines, h.note.clone())).collect::<Vec<_>>()
    });
    assert_eq!(
        marks,
        [(line(3), None), (line(5), Some("the callers".into()))]
    );
}

#[gpui::test]
fn diff_step_highlights_show_while_the_step_does(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let lines = |start, end| Lines { start, end };
    let mut first = step(d, "a.rs", Some(lines(1, 1)), true);
    first.highlights = vec![
        Mark {
            lines: lines(2, 3),
            style: None,
            note: Some("moved *down*".into()),
        },
        Mark {
            lines: lines(4, 4),
            style: Some(Style::Warning),
            note: None,
        },
    ];
    let steps = vec![first, step(d, "b.rs", None, false)];
    run(cx, Command::Tour { steps }).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let marks = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let diff = ws.tabs().find_map(|t| t.view.diff().cloned()).unwrap();
            diff.read(cx)
                .marks
                .iter()
                .map(|m| (m.path.clone(), m.lines, m.style, m.note.clone()))
                .collect::<Vec<_>>()
        })
    };
    // The step's own line is marked as well.
    let at = ("a.rs".into(), lines(1, 1), Style::Focus, None);
    assert_eq!(
        marks(vcx),
        [
            at.clone(),
            (
                "a.rs".into(),
                lines(2, 3),
                Style::Info,
                Some("moved *down*".into())
            ),
            ("a.rs".into(), lines(4, 4), Style::Warning, None),
        ]
    );
    // Their rows are filled, as a code view fills a highlight's lines.
    let rows = vcx.update(|_, cx| {
        let diff = ws.read(cx).tabs().find_map(|t| t.view.diff().cloned());
        diff.unwrap().read(cx).diff.rows.clone()
    });
    let filled: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(r, _)| {
            let selector: &'static str = format!("mark-fill-{r}").leak();
            vcx.debug_bounds(selector).is_some()
        })
        .filter_map(|(_, row)| match row {
            Row::Same { new, .. } | Row::Added { new } => Some(*new),
            Row::Removed { .. } => None,
        })
        .collect();
    assert_eq!(filled, [1, 2, 3, 4]);
    vcx.simulate_keystrokes("f9");
    assert_eq!(
        marks(vcx),
        std::slice::from_ref(&at),
        "leaving the step clears its highlights"
    );
    vcx.simulate_keystrokes("shift-f9");
    assert_eq!(marks(vcx).len(), 3, "going back shows them again");
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.cancel_tour(1, cx)).unwrap());
    assert_eq!(marks(vcx), [at], "ending the tour clears them");
}

#[gpui::test]
fn a_tour_lists_its_steps_and_is_ended_early(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let steps = vec![
        step(d, "b.rs", None, false),
        step(d, "a.rs", None, false),
        step(d, "b.rs", None, false),
    ];
    run(cx, Command::Tour { steps }).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        let at = vcx.debug_bounds(selector).expect(selector).center();
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
    };

    assert_eq!(vcx.debug_bounds("tour-step-0"), None, "listed on request");
    click(vcx, "tour-steps");
    click(vcx, "tour-step-1");
    assert_eq!(state(vcx, 1).1, 1);
    // The line's parts go to their steps too.
    click(vcx, "tour-part-0");
    assert_eq!(state(vcx, 1).1, 0);
    click(vcx, "tour-part-1");
    assert_eq!(state(vcx, 1).1, 1);
    let ws = w.workspace.clone();
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| ws.judge(1, Verdict::Dismiss, cx))
            .unwrap()
    });
    click(vcx, "end-tour");
    let dismissed = Reaction {
        verdict: Some(Verdict::Dismiss),
        ..seen()
    };
    assert_eq!(
        state(vcx, 1),
        (
            TourStatus::Ended,
            1,
            vec![seen(), dismissed, Reaction::default()]
        )
    );
    let listed = vcx.update(|_, cx| ws.read(cx).activity.last().unwrap().summary());
    assert_eq!(listed, "tour about b.rs: ended at step 2 of 3");
}

#[gpui::test]
fn the_next_tour_shows_when_one_ends(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let line = |n| Some(Lines { start: n, end: n });
    let first = vec![
        step(d, "b.rs", None, false),
        step(d, "b.rs", line(2), false),
    ];
    let second = vec![
        step(d, "a.rs", line(2), false),
        step(d, "b.rs", None, false),
    ];
    run(cx, Command::Tour { steps: first }).unwrap();
    run(cx, Command::Tour { steps: second }).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = ws.read(cx).active_view().unwrap().code().unwrap().clone();
            view.read(cx).location.path.clone()
        })
    };
    assert_eq!(shown(vcx), Path::new("b.rs"));

    // Cancelled while its comment is being written, it stays until the user leaves it. Then the
    // next tour's first step shows, and the keys work.
    let comment = vcx.update(|_, cx| ws.read(cx).tours[0].comment.clone());
    vcx.update(|window, cx| window.focus(&comment.focus_handle(cx), cx));
    vcx.simulate_input("half");
    run(vcx, Command::CancelTour { tour: 1 }).unwrap();
    vcx.simulate_input(" a word");
    assert_eq!(shown(vcx), Path::new("b.rs"));
    let (status, _, reactions) = state(vcx, 1);
    assert_eq!(status, TourStatus::Cancelled);
    assert_eq!(reactions[0].comment.as_deref(), Some("half"));
    let text = vcx.update(|_, cx| comment.read(cx).value().to_string());
    assert_eq!(text, "half a word");
    let close = vcx.debug_bounds("close-withdrawn").unwrap().center();
    vcx.simulate_click(close, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(shown(vcx), Path::new("a.rs"));
    vcx.simulate_keystrokes("f9");
    assert_eq!(state(vcx, 2).1, 1);
    assert_eq!(shown(vcx), Path::new("b.rs"));

    // A tour waiting behind the open one is cancelled without showing anything.
    let third = vec![step(d, "a.rs", None, false)];
    run(vcx, Command::Tour { steps: third }).unwrap();
    run(vcx, Command::CancelTour { tour: 3 }).unwrap();
    assert_eq!(shown(vcx), Path::new("b.rs"));
    assert_eq!(state(vcx, 2), (TourStatus::Pending, 1, vec![seen(); 2]));
}

#[gpui::test]
fn tours_and_questions_wait_while_the_user_is_busy_and_not_following(cx: &mut TestAppContext) {
    use detente_core::command::Question;
    use detente_core::settings::Settings;
    use detente_gui::follow::Pending;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let open = Command::Open {
        repo: d.to_path_buf(),
        path: "b.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let held = Settings::parse("follow_agent = false").unwrap();
    vcx.update(|_, cx| detente_gui::settings::set(held, cx));
    vcx.simulate_keystrokes("alt-[");
    let focused = vcx.update(|window, cx| window.focused(cx));

    // The tour starts, but its first step's place waits behind the bar.
    let steps = vec![step(d, "a.rs", Some(Lines { start: 1, end: 1 }), true)];
    assert_eq!(
        run(vcx, Command::Tour { steps }),
        Ok(Outcome::TourStarted { window: 1, tour: 1 })
    );
    let at = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            (ws.shown(), ws.pending.clone())
        })
    };
    let pending = Pending {
        view: 2,
        lines: Some(Lines { start: 1, end: 1 }),
        path: Some("a.rs".into()),
    };
    assert_eq!(at(vcx), (Some(1), Some(pending.clone())));

    // A question with a text box does not take the focus.
    let question = Question {
        text: "Why?".into(),
        options: Vec::new(),
        multiple: false,
        free_text: true,
    };
    run(vcx, Command::Ask { question }).unwrap();
    assert_eq!(vcx.update(|window, cx| window.focused(cx)), focused);
    assert_eq!(at(vcx), (Some(1), Some(pending)));

    vcx.dispatch_action(detente_gui::GoToAgent);
    assert_eq!(at(vcx), (Some(2), None));
}

#[gpui::test]
fn stepping_a_tour_keeps_the_keys_in_its_comment_box(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let steps = vec![
        step(d, "b.rs", Some(Lines { start: 1, end: 1 }), false),
        step(d, "a.rs", Some(Lines { start: 1, end: 3 }), true),
    ];
    run(cx, Command::Tour { steps }).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let comment = vcx.update(|_, cx| ws.read(cx).tours[0].comment.clone());
    vcx.update(|window, cx| window.focus(&comment.focus_handle(cx), cx));
    vcx.simulate_input("fine");
    vcx.simulate_keystrokes("f9");
    vcx.run_until_parked();
    vcx.simulate_input("why?");
    let (_, at, reactions) = state(vcx, 1);
    let comments: Vec<_> = reactions.iter().map(|r| r.comment.as_deref()).collect();
    assert_eq!((at, comments), (1, vec![Some("fine"), Some("why?")]));
    // All the step's lines are marked in the diff, not its first alone.
    let marked = vcx.update(|_, cx| {
        let diff = ws.read(cx).active_view().unwrap().diff().unwrap();
        let marks = diff.read(cx).marks.iter();
        marks.map(|mark| mark.lines).collect::<Vec<_>>()
    });
    assert_eq!(marked, [Lines { start: 1, end: 3 }]);
}

#[gpui::test]
fn a_long_note_leaves_the_steps_buttons_in_view(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let long = Step {
        note: "It is long.\n\n".repeat(80),
        ..step(d, "a.rs", None, false)
    };
    let steps = vec![long, step(d, "b.rs", None, false)];
    run(cx, Command::Tour { steps }).unwrap();
    let w = window(cx);
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let bottom = vcx.update(|window, _| window.viewport_size().height);
    let next = vcx.debug_bounds("next").unwrap();
    assert!(next.bottom() <= bottom, "{next:?} in {bottom:?}");
    vcx.simulate_click(next.center(), Modifiers::none());
    assert_eq!(state(vcx, 1).1, 1);
}
