//! Findings listed in workspace windows (AGENT-6), in gpui's headless test platform.

use std::path::{Path, PathBuf};
use std::process::Command as Std;

use detente_core::command::{
    Command, Finding, FindingState, Lines, Outcome, Place, Request, Severity, Target, Triage,
};
use detente_gui::instance::Instance;
use detente_gui::workspace::SideTab;
use gpui::{Focusable, TestAppContext, VisualTestContext};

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
    std::fs::write(d.join("a.rs"), "one\ntwo\n").unwrap();
    std::fs::write(d.join("b.rs"), "b1\nb2\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    std::fs::write(d.join("a.rs"), "one\n2\n").unwrap();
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

fn finding(repo: &Path, severity: Severity, path: &str, line: usize, diff: bool) -> Finding {
    Finding {
        severity,
        title: format!("about {path}"),
        body: "**why**".into(),
        place: Place {
            repo: repo.to_path_buf(),
            path: path.into(),
            rev: None,
            lines: Some(Lines {
                start: line,
                end: line,
            }),
            diff,
            base: None,
            pull: None,
        },
    }
}

fn listed(cx: &mut TestAppContext) -> Vec<FindingState> {
    match run(cx, Command::ListFindings) {
        Ok(Outcome::Findings { findings, .. }) => findings,
        other => panic!("{other:?}"),
    }
}

#[gpui::test]
fn findings_are_listed_shown_and_triaged(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();

    let refused = run(
        cx,
        Command::AddFindings {
            findings: vec![finding(d, Severity::High, "b.rs", 1, true)],
        },
    );
    let why = "finding 1 (about b.rs): b.rs did not change from HEAD to the work tree: give base";
    assert!(refused.unwrap_err().starts_with(why));
    // A base alone is of a diff, and lines are to be there. All are checked.
    let mut of_base = finding(d, Severity::High, "b.rs", 1, false);
    of_base.place.base = Some("HEAD".into());
    let findings = vec![
        of_base,
        finding(d, Severity::High, "a.rs", 1, true),
        finding(d, Severity::High, "b.rs", 3, false),
        finding(d, Severity::High, "a.rs", 9, true),
    ];
    assert_eq!(
        run(cx, Command::AddFindings { findings }),
        Err(
            "finding 1 (about b.rs): b.rs did not change from HEAD to the work tree\n\
             finding 3 (about b.rs): line 3 is not in b.rs, which has 2 lines\n\
             finding 4 (about a.rs): line 9 is not in the new version of a.rs, which has 2 lines\n\
             nothing was added"
                .into()
        )
    );
    assert_eq!(
        run(
            cx,
            Command::AddFindings {
                findings: Vec::new()
            }
        ),
        Err("no findings to add".into())
    );

    let added = run(
        cx,
        Command::AddFindings {
            findings: vec![
                finding(d, Severity::Low, "a.rs", 2, true),
                finding(
                    d,
                    Severity::High,
                    d.join("b.rs").to_str().unwrap(),
                    2,
                    false,
                ),
            ],
        },
    );
    let Ok(Outcome::Findings { window, findings }) = added else {
        panic!("{added:?}");
    };
    assert_eq!(window, 1);
    let ids: Vec<u64> = findings.iter().map(|f| f.id).collect();
    assert_eq!(ids, [1, 2]);
    let root = std::fs::canonicalize(d).unwrap();
    let place = &findings[1].finding.place;
    assert_eq!(
        (std::fs::canonicalize(&place.repo).unwrap(), &place.path),
        (root, &PathBuf::from("b.rs")),
        "paths are relative to the repository root"
    );
    assert_eq!(findings[0].finding.place.base.as_deref(), Some("HEAD"));
    assert!(findings.iter().all(|f| f.status == Triage::Open));

    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    assert!(
        vcx.update(|_, cx| ws.read(cx).active_view().is_none()),
        "adding findings shows nothing"
    );
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let view = ws.active_view().unwrap();
            match (view.code(), view.diff()) {
                (Some(code), _) => (code.read(cx).location.path.clone(), false),
                (_, Some(diff)) => (diff.read(cx).path().to_path_buf(), true),
                _ => unreachable!(),
            }
        })
    };

    // Selecting shows the code; comments stay with their finding.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.select_finding(1, window, cx)))
        .unwrap();
    assert_eq!(shown(vcx), ("a.rs".into(), true));
    let comment = vcx.update(|_, cx| ws.read(cx).finding_comment.clone().unwrap());
    vcx.update(|window, cx| window.focus(&comment.focus_handle(cx), cx));
    vcx.simulate_input("real");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.select_finding(2, window, cx)))
        .unwrap();
    assert_eq!(shown(vcx), ("b.rs".into(), false));
    assert_eq!(vcx.update(|_, cx| comment.read(cx).value().to_string()), "");
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| {
            ws.triage(1, Triage::Accepted, cx).unwrap();
            ws.triage(2, Triage::Accepted, cx).unwrap();
            ws.triage(2, Triage::Accepted, cx).unwrap();
            ws.triage(2, Triage::Dismissed, cx).unwrap();
        })
    });
    vcx.update(|window, cx| window.focus(&comment.focus_handle(cx), cx));
    vcx.simulate_input("nit");
    let states = listed(vcx);
    let triage: Vec<(Triage, Option<&str>)> = states
        .iter()
        .map(|s| (s.status, s.comment.as_deref()))
        .collect();
    assert_eq!(
        triage,
        [
            (Triage::Accepted, Some("real")),
            (Triage::Dismissed, Some("nit"))
        ]
    );

    // Selecting the selected finding closes its detail and keeps its comment.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.select_finding(2, window, cx)))
        .unwrap();
    assert_eq!(vcx.update(|_, cx| ws.read(cx).selected_finding), None);
    assert_eq!(listed(vcx)[1].comment.as_deref(), Some("nit"));

    let updated = run(
        vcx,
        Command::UpdateFinding {
            finding: 1,
            severity: Some(Severity::Medium),
            title: Some("renamed".into()),
            body: None,
            lines: None,
            fixed: false,
            note: None,
        },
    );
    let Ok(Outcome::Findings { findings, .. }) = updated else {
        panic!("{updated:?}");
    };
    assert_eq!(
        (
            findings[0].finding.severity,
            findings[0].finding.title.as_str(),
            findings[0].finding.body.as_str(),
            findings[0].status
        ),
        (Severity::Medium, "renamed", "**why**", Triage::Accepted)
    );
    assert_eq!(
        run(
            vcx,
            Command::UpdateFinding {
                finding: 9,
                severity: None,
                title: None,
                body: None,
                lines: None,
                fixed: false,
                note: None,
            }
        ),
        Err("no finding 9".into())
    );
}

#[gpui::test]
fn findings_stay_on_their_lines_as_their_file_is_edited(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let mut whole = finding(d, Severity::Low, "b.rs", 1, false);
    whole.place.lines = None;
    let findings = vec![
        finding(d, Severity::Low, "b.rs", 1, false),
        finding(d, Severity::High, "b.rs", 2, false),
        finding(d, Severity::Medium, "a.rs", 2, true),
        whole,
    ];
    run(cx, Command::AddFindings { findings }).unwrap();
    let at = |cx: &mut TestAppContext| -> Vec<Option<(usize, usize)>> {
        let lines = listed(cx).into_iter().map(|f| f.finding.place.lines);
        lines.map(|l| l.map(|l| (l.start, l.end))).collect()
    };
    let line = |n| Some((n, n));
    assert_eq!(at(cx), [line(1), line(2), line(2), None]);
    std::fs::write(d.join("b.rs"), "b1\nnew\nnewer\nb2\n").unwrap();
    std::fs::write(d.join("a.rs"), "zero\none\n2\n").unwrap();
    assert_eq!(at(cx), [line(1), line(4), line(3), None]);

    // The window follows them without being asked.
    std::fs::write(d.join("b.rs"), "b0\nb1\nnew\nnewer\nb2\n").unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    let shown = cx.update(|cx| {
        let ws = cx.global::<Instance>().windows[0].workspace.read(cx);
        ws.findings[1].finding.place.lines
    });
    assert_eq!(shown, Some(Lines { start: 5, end: 5 }));

    // The agent moves one itself where the edit was in it.
    let update = |start, end| Command::UpdateFinding {
        finding: 2,
        severity: None,
        title: None,
        body: None,
        lines: Some(Lines { start, end }),
        fixed: false,
        note: None,
    };
    assert_eq!(
        run(cx, update(5, 6)),
        Err("lines 5-6 are not in b.rs, which has 5 lines".into())
    );
    run(cx, update(3, 5)).unwrap();
    assert_eq!(at(cx), [line(2), Some((3, 5)), line(3), None]);

    // Changes stashed and put back, with a look in between.
    git(d, &["stash", "-q"]);
    assert_eq!(at(cx), [line(1), line(2), line(2), None]);
    git(d, &["stash", "pop", "-q"]);
    assert_eq!(at(cx), [line(2), Some((3, 5)), line(3), None]);
}

#[gpui::test]
fn findings_are_chosen_and_sent_to_the_agent_to_fix(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let findings = vec![
        finding(d, Severity::Low, "b.rs", 1, false),
        finding(d, Severity::High, "b.rs", 2, false),
        finding(d, Severity::Medium, "a.rs", 1, false),
    ];
    run(cx, Command::AddFindings { findings }).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let triage = |vcx: &mut VisualTestContext| -> Vec<Triage> {
        listed(vcx).iter().map(|s| s.status).collect()
    };
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| {
            ws.triage(3, Triage::Dismissed, cx).unwrap();
            assert_eq!(ws.ask_to_fix(cx), Err("no findings are chosen".into()));
            ws.choose_all(true, None, cx);
        })
    });
    assert_eq!(
        triage(vcx),
        [Triage::Accepted, Triage::Accepted, Triage::Dismissed],
        "all but those not an issue"
    );
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.choose_all(false, None, cx)));
    assert_eq!(triage(vcx), [Triage::Open, Triage::Open, Triage::Dismissed]);

    // Choose two and note one; the message names them most severe first, with the note.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.triage(1, Triage::Accepted, cx).unwrap();
            ws.triage(2, Triage::Accepted, cx).unwrap();
            ws.select_finding(1, window, cx).unwrap();
            let comment = ws.finding_comment.clone().unwrap();
            comment.update(cx, |c, cx| c.set_value("only the\nfirst call", window, cx));
            assert_eq!(ws.ask_to_fix(cx), Ok(2));
        })
    });
    let messages = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.take_messages(cx)));
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].selection, None);
    let note = &messages[0].note;
    assert!(
        note.starts_with("Fix these findings (list_findings has them in full; mark each with update_finding once fixed):\n- finding 2: "),
        "{note}"
    );
    assert!(
        note.contains("\n- finding 1: ") && note.ends_with("\n  my note: only the\n  first call"),
        "{note}"
    );
    assert!(!note.contains("finding 3"), "{note}");

    // Those sent are unchosen and marked, and All leaves them.
    let sent =
        |vcx: &mut VisualTestContext| -> Vec<bool> { listed(vcx).iter().map(|s| s.sent).collect() };
    vcx.run_until_parked();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.choose_all(true, None, cx)));
    assert_eq!(triage(vcx), [Triage::Open, Triage::Open, Triage::Dismissed]);
    assert_eq!(sent(vcx), [true, true, false]);
    // Nor does a tour go through them.
    assert_eq!(
        run(vcx, Command::TourFindings),
        Err("every open finding was sent to the agent to fix".into())
    );
    let more = vec![finding(d, Severity::Low, "a.rs", 1, false)];
    run(vcx, Command::AddFindings { findings: more }).unwrap();
    run(vcx, Command::TourFindings).unwrap();
    let toured = vcx.update(|_, cx| ws.read(cx).tours[0].findings.clone());
    assert_eq!(toured, [4]);
    run(vcx, Command::CancelTour { tour: 1 }).unwrap();
    run(vcx, Command::RemoveFindings { ids: vec![4] }).unwrap();
    // Rewriting the selected one's note, or triaging one, takes the mark off.
    vcx.update(|window, cx| {
        let comment = ws.read(cx).finding_comment.clone().unwrap();
        comment.update(cx, |c, cx| c.set_value("both calls", window, cx));
        comment.update(cx, |_, cx| cx.notify());
    });
    vcx.run_until_parked();
    assert_eq!(sent(vcx), [false, true, false]);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.triage(2, Triage::Dismissed, cx).unwrap()));
    assert_eq!(sent(vcx), [false, false, false]);

    // The dismissed are removed once confirmed.
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        vcx.run_until_parked();
        let at = vcx.debug_bounds(selector).expect(selector).center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let ids =
        |vcx: &mut VisualTestContext| -> Vec<u64> { listed(vcx).iter().map(|s| s.id).collect() };
    click(vcx, "remove-settled-findings");
    assert_eq!(ids(vcx), [1, 2, 3], "asked first");
    click(vcx, "confirm-remove-finding");
    assert_eq!(ids(vcx), [1]);
    // The selected one has its own button.
    click(vcx, "remove-finding");
    click(vcx, "confirm-remove-finding");
    assert_eq!(ids(vcx), [0u64; 0]);
    assert_eq!(vcx.update(|_, cx| ws.read(cx).selected_finding), None);

    // An agent removes them too, all or none, and a tour of them goes on without.
    let findings = vec![
        finding(d, Severity::High, "b.rs", 1, false),
        finding(d, Severity::Low, "b.rs", 2, false),
    ];
    run(vcx, Command::AddFindings { findings }).unwrap();
    run(vcx, Command::TourFindings).unwrap();
    assert_eq!(
        run(vcx, Command::RemoveFindings { ids: vec![5, 9] }),
        Err("no finding 9".into())
    );
    assert_eq!(ids(vcx), [5, 6]);
    run(vcx, Command::RemoveFindings { ids: vec![5] }).unwrap();
    assert_eq!(ids(vcx), [6]);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.judge(2, detente_core::command::Verdict::Agree, cx)
                .unwrap();
            ws.step_tour(1, window, cx);
            ws.finish_tour(2, cx).unwrap();
        })
    });
    assert_eq!(triage(vcx), [Triage::Open]);
}

#[gpui::test]
fn a_fixed_finding_stays_in_the_list(cx: &mut TestAppContext) {
    use detente_gui::workspace::SideTab;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let findings = vec![
        finding(d, Severity::High, "b.rs", 1, false),
        finding(d, Severity::Low, "b.rs", 2, false),
        finding(d, Severity::Low, "a.rs", 1, false),
    ];
    run(cx, Command::AddFindings { findings }).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let update = |finding, fixed, note: Option<&str>| Command::UpdateFinding {
        finding,
        severity: None,
        title: None,
        body: None,
        lines: None,
        fixed,
        note: note.map(str::to_owned),
    };
    let state = |vcx: &mut VisualTestContext| -> Vec<(Triage, Option<String>, bool)> {
        let listed = listed(vcx).into_iter();
        listed.map(|s| (s.status, s.note, s.sent)).collect()
    };

    // The message has the note on the dismissed one too, once.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.select_finding(2, window, cx).unwrap();
            let comment = ws.finding_comment.clone().unwrap();
            comment.update(cx, |c, cx| c.set_value("on purpose", window, cx));
            ws.triage(2, Triage::Dismissed, cx).unwrap();
            ws.triage(3, Triage::Dismissed, cx).unwrap();
            ws.triage(1, Triage::Accepted, cx).unwrap();
            assert_eq!(ws.ask_to_fix(cx), Ok(1));
            ws.triage(1, Triage::Accepted, cx).unwrap();
            assert_eq!(ws.ask_to_fix(cx), Ok(1));
        })
    });
    let messages = vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.take_messages(cx)));
    let fix = "Fix these findings (list_findings has them in full; mark each with update_finding once fixed):\n- finding 1: about b.rs (b.rs:1)";
    let dismissed =
        "\nThese are not issues:\n- finding 2: about b.rs (b.rs:2)\n  my note: on purpose";
    let notes: Vec<&str> = messages.iter().map(|m| m.note.as_str()).collect();
    assert_eq!(notes, [&format!("{fix}{dismissed}"), fix]);

    let noted = run(vcx, update(1, false, Some("so")));
    assert_eq!(noted, Err("note goes with status fixed".into()));
    run(vcx, update(1, true, Some("in `b1`"))).unwrap();
    let first = (Triage::Fixed, Some("in `b1`".into()), true);
    assert_eq!(state(vcx)[0], first);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("fixed-findings").is_some());
    assert_eq!(vcx.debug_bounds("choose-high"), None, "none of it is left");

    // All leaves it, and the user can choose it again.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.choose_all(true, None, cx)));
    assert_eq!(state(vcx)[0], first);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.triage(1, Triage::Accepted, cx)))
        .unwrap();
    assert_eq!(state(vcx)[0], (Triage::Accepted, None, false));

    // The activity has what was done with them, and leads to those left.
    run(vcx, Command::RemoveFindings { ids: vec![2, 3] }).unwrap();
    let listed = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let entries = ws.activity.iter();
        entries
            .map(|e| (e.summary(), ws.activity_live(e, cx)))
            .collect::<Vec<_>>()
    });
    let sent = "finding about b.rs: sent to the agent";
    let expected = [
        ("3 findings: added", true),
        (sent, true),
        (sent, true),
        ("finding about b.rs: fixed", true),
        ("2 findings: removed", false),
    ];
    assert_eq!(listed, expected.map(|(said, live)| (said.into(), live)));
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.show_side_tab(SideTab::Activity, cx);
            ws.show_activity(0, window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    let (front, selected) = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        (ws.side_front(), ws.selected_finding)
    });
    assert_eq!((front, selected), (Some(SideTab::Findings), Some(1)));
}

#[gpui::test]
fn findings_added_to_a_window_not_in_front_are_notified(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let add = |cx: &mut TestAppContext, n: usize| {
        let findings = vec![finding(d, Severity::High, "b.rs", 1, false); n];
        run(cx, Command::AddFindings { findings }).unwrap();
    };
    add(cx, 1);
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| vcx.cx.shown_system_notifications();
    let before = shown(vcx).len();

    vcx.deactivate_window();
    add(vcx, 3);
    assert!(
        !vcx.update(|window, _| window.is_window_active()),
        "the window is not raised for them"
    );
    let all = shown(vcx);
    assert_eq!(all.len(), before + 1);
    let last = all.last().unwrap();
    assert_eq!(last.tag, "window-1/findings-0");
    assert_eq!(last.title, "detente: findings from the agent");
    assert_eq!(last.body, "about b.rs (and 2 more)");

    // Clicking it brings the window and the findings forward.
    vcx.update(|_, cx| {
        w.workspace.update(cx, |ws, cx| {
            ws.show_side_tab(SideTab::Activity, cx);
            ws.toggle_side_panel(cx);
        })
    });
    vcx.cx
        .simulate_system_notification_response(gpui::SystemNotificationResponse {
            tag: last.tag.clone(),
            action_id: None,
        });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        assert!(window.is_window_active());
        let ws = w.workspace.read(cx);
        assert!(!ws.side_panel_hidden());
        assert_eq!(ws.side_front(), Some(SideTab::Findings));
    });

    // In front, nothing is sent.
    let count = shown(vcx).len();
    add(vcx, 1);
    assert_eq!(shown(vcx).len(), count);
}

#[gpui::test]
fn a_window_with_findings_chosen_and_not_sent_asks_before_it_closes(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let findings = vec![finding(dir.path(), Severity::High, "b.rs", 1, false)];
    run(cx, Command::AddFindings { findings }).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let lost = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).loss(cx).findings);
    let triage = |vcx: &mut VisualTestContext, status| {
        vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.triage(1, status, cx).unwrap()));
    };
    assert!(!lost(vcx), "the user made nothing of it yet");
    // A note counts as a tick does.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.select_finding(1, window, cx).unwrap();
            let comment = ws.finding_comment.clone().unwrap();
            comment.update(cx, |c, cx| c.set_value("why?", window, cx));
        })
    });
    assert!(lost(vcx));
    vcx.update(|window, cx| {
        let comment = ws.read(cx).finding_comment.clone().unwrap();
        comment.update(cx, |c, cx| c.set_value("", window, cx));
    });
    assert!(!lost(vcx));

    triage(vcx, Triage::Accepted);
    assert!(!vcx.simulate_close(), "held back");
    let (title, detail) = vcx.pending_prompt().unwrap();
    assert_eq!(title, "Discard the findings you chose?");
    assert!(detail.contains("were not sent to the agent"), "{detail}");
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert_eq!(vcx.read(|cx| cx.windows().len()), 1);

    // The agent has them once asked to fix them.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.ask_to_fix(cx).unwrap()));
    assert!(!lost(vcx));
}

#[gpui::test]
fn findings_are_stepped_and_triaged_with_keys(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let findings = vec![
        finding(d, Severity::Low, "b.rs", 1, false),
        finding(d, Severity::High, "b.rs", 2, false),
    ];
    run(cx, Command::AddFindings { findings }).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    // The keys work wherever the focus is in the window, e.g. a file.
    let open = Command::Open {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(vcx, open).unwrap();
    let selected = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).selected_finding);

    vcx.simulate_keystrokes("f10");
    assert_eq!(
        selected(vcx),
        Some(2),
        "the list starts with the most severe"
    );
    vcx.simulate_keystrokes("f10");
    assert_eq!(selected(vcx), Some(1));
    vcx.simulate_keystrokes("f10");
    assert_eq!(selected(vcx), Some(1), "past the end stays on the last");
    let accept = format!("{}-alt-a", detente_gui::SECONDARY);
    let dismiss = format!("{}-alt-d", detente_gui::SECONDARY);
    vcx.simulate_keystrokes(&accept);
    vcx.simulate_keystrokes("shift-f10");
    assert_eq!(selected(vcx), Some(2));
    vcx.simulate_keystrokes(&dismiss);
    let triage: Vec<Triage> = listed(vcx).iter().map(|s| s.status).collect();
    assert_eq!(triage, [Triage::Accepted, Triage::Dismissed]);
    vcx.simulate_keystrokes(&dismiss);
    assert_eq!(
        listed(vcx)[1].status,
        Triage::Open,
        "pressing it again reopens"
    );
}

#[gpui::test]
fn keys_judge_the_step_of_the_tour_shown(cx: &mut TestAppContext) {
    use detente_core::command::TourStatus;
    use detente_gui::workspace::SideTab;
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let findings = vec![
        finding(d, Severity::High, "b.rs", 1, false),
        finding(d, Severity::Medium, "b.rs", 2, false),
        finding(d, Severity::Low, "a.rs", 1, false),
    ];
    run(cx, Command::AddFindings { findings }).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let triage = |vcx: &mut VisualTestContext| -> Vec<Triage> {
        listed(vcx).iter().map(|s| s.status).collect()
    };
    let accept = format!("{}-alt-a", detente_gui::SECONDARY);
    let dismiss = format!("{}-alt-d", detente_gui::SECONDARY);

    // The last is selected in the list, which the tour hides.
    vcx.simulate_keystrokes("shift-f10");
    run(vcx, Command::TourFindings).unwrap();
    vcx.simulate_keystrokes(&accept);
    let first = [Triage::Accepted, Triage::Open, Triage::Open];
    assert_eq!(triage(vcx), first);
    vcx.simulate_keystrokes("f9");
    vcx.simulate_keystrokes(&dismiss);
    let second = [Triage::Accepted, Triage::Dismissed, Triage::Open];
    assert_eq!(triage(vcx), second);

    // The list back in front has them.
    vcx.simulate_keystrokes("shift-f10");
    let front = vcx.update(|_, cx| ws.read(cx).side_front());
    assert_eq!(front, Some(SideTab::Findings));
    vcx.simulate_keystrokes(&accept);
    assert_eq!(triage(vcx)[1], Triage::Accepted);

    // One past the last step ends the tour.
    vcx.simulate_keystrokes("f9 f9");
    let status = vcx.update(|_, cx| ws.read(cx).tours[0].status);
    assert_eq!(status, TourStatus::Done);
}

#[gpui::test]
fn triage_in_the_list_during_a_tour_stays(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let findings = vec![
        finding(d, Severity::High, "b.rs", 1, false),
        finding(d, Severity::Low, "b.rs", 2, false),
    ];
    run(cx, Command::AddFindings { findings }).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    run(vcx, Command::TourFindings).unwrap();

    // Both triaged in the list while the tour shows the first, then the tour moves on and ends.
    vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| {
            ws.triage(1, Triage::Accepted, cx).unwrap();
            ws.triage(2, Triage::Dismissed, cx).unwrap();
        })
    });
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.step_tour(1, window, cx)));
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.finish_tour(1, cx)))
        .unwrap();
    let state: Vec<Triage> = listed(vcx).into_iter().map(|s| s.status).collect();
    assert_eq!(state, [Triage::Accepted, Triage::Dismissed]);
}

#[gpui::test]
fn open_findings_are_toured_and_triaged_by_the_tour(cx: &mut TestAppContext) {
    use detente_core::command::{TourStatus, Verdict};
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let findings = vec![
        finding(d, Severity::Low, "b.rs", 1, false),
        finding(d, Severity::High, "b.rs", 2, false),
        finding(d, Severity::Medium, "a.rs", 2, true),
    ];
    run(cx, Command::AddFindings { findings }).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    // The medium one is settled already, and the low one has a comment being written.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.triage(3, Triage::Accepted, cx)))
        .unwrap();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.select_finding(1, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let box_ = vcx.update(|_, cx| ws.read(cx).finding_comment.clone().unwrap());
    vcx.update(|window, cx| box_.update(cx, |c, cx| c.set_value("hm", window, cx)));

    assert_eq!(
        run(vcx, Command::TourFindings),
        Ok(Outcome::TourStarted { window: 1, tour: 1 })
    );
    let (notes, of) = vcx.update(|_, cx| {
        let tour = &ws.read(cx).tours[0];
        let notes: Vec<String> = tour.steps.iter().map(|s| s.note.clone()).collect();
        (notes, tour.findings.clone())
    });
    assert_eq!(of, [2, 1], "the open ones, most severe first");
    assert_eq!(notes[0], "**about b.rs** (high)\n\n**why**");
    let state = |vcx: &mut VisualTestContext| -> Vec<(Triage, Option<String>)> {
        listed(vcx)
            .into_iter()
            .map(|s| (s.status, s.comment))
            .collect()
    };
    let judge = |vcx: &mut VisualTestContext, tour, verdict| {
        vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.judge(tour, verdict, cx)))
            .unwrap();
    };

    judge(vcx, 1, Verdict::Agree);
    assert_eq!(state(vcx)[1], (Triage::Accepted, None));
    let comment = vcx.update(|_, cx| ws.read(cx).tours[0].comment.clone());
    vcx.update(|window, cx| comment.update(cx, |c, cx| c.set_value("ok", window, cx)));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.step_tour(1, window, cx)));
    assert_eq!(state(vcx)[1], (Triage::Accepted, Some("ok".into())));
    assert_eq!(
        vcx.update(|_, cx| comment.read(cx).value().to_string()),
        "hm",
        "a step starts from the comment on its finding"
    );

    judge(vcx, 1, Verdict::Dismiss);
    assert_eq!(state(vcx)[0], (Triage::Dismissed, Some("hm".into())));
    judge(vcx, 1, Verdict::Dismiss);
    assert_eq!(state(vcx)[0].0, Triage::Open, "a cleared verdict reopens");
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.finish_tour(1, cx)))
        .unwrap();
    let status = vcx.update(|_, cx| ws.read(cx).tours[0].status);
    assert_eq!(status, TourStatus::Done);
    assert_eq!(
        state(vcx),
        [
            (Triage::Open, Some("hm".into())),
            (Triage::Accepted, Some("ok".into())),
            (Triage::Accepted, None),
        ]
    );

    // The agent reads which finding each reaction is about.
    let Ok(Outcome::Tour { reactions, .. }) = run(vcx, Command::GetTour { tour: 1 }) else {
        panic!("no tour");
    };
    let of: Vec<_> = reactions.iter().map(|r| (r.finding, r.seen)).collect();
    assert_eq!(of, [(Some(2), true), (Some(1), true)]);

    // Only the one still open is toured next; with none open there is no tour.
    run(vcx, Command::TourFindings).unwrap();
    assert_eq!(
        vcx.update(|_, cx| ws.read(cx).tours[1].findings.clone()),
        [1]
    );
    judge(vcx, 2, Verdict::Agree);
    assert_eq!(
        run(vcx, Command::TourFindings),
        Err("no findings are open".into())
    );
}

#[gpui::test]
fn a_severity_is_chosen_at_once_and_the_actions_stay_in_view(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let mut findings: Vec<_> = (0..40)
        .map(|_| finding(d, Severity::Low, "b.rs", 1, false))
        .collect();
    findings.push(finding(d, Severity::High, "b.rs", 2, false));
    findings.push(finding(d, Severity::High, "a.rs", 1, false));
    run(cx, Command::AddFindings { findings }).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let accepted = |vcx: &mut VisualTestContext| -> Vec<u64> {
        (listed(vcx).iter())
            .filter(|s| s.status == Triage::Accepted)
            .map(|s| s.id)
            .collect()
    };
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        let at = vcx.debug_bounds(selector).expect(selector).center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    // Again, it chooses none of them.
    click(vcx, "choose-high");
    assert_eq!(accepted(vcx), [41, 42]);
    let window = vcx.update(|window, _| window.viewport_size().height);
    let fix = vcx.debug_bounds("fix-findings").unwrap();
    assert!(fix.bottom() <= window, "{fix:?} in {window:?}");
    click(vcx, "choose-high");
    assert_eq!(accepted(vcx), [0u64; 0]);

    // The one stepped to is scrolled into view, the last in the list here.
    let top =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).finding_scroll.offset().y);
    assert_eq!(top(vcx), gpui::px(0.));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.step_finding(-1, window, cx)));
    vcx.run_until_parked();
    assert!(top(vcx) < gpui::px(0.));
}

#[gpui::test]
fn an_id_names_nothing_else_once_its_window_closed(cx: &mut TestAppContext) {
    use detente_core::command::{Question, Step, Style};
    cx.update(detente_gui::init);
    let dir = repo();
    let d = dir.path();
    let patch = "--- a/b.rs\n+++ b/b.rs\n@@ -1,2 +1,2 @@\n-b1\n+B1\n b2\n";
    let add = |cx: &mut TestAppContext| -> Vec<u64> {
        let finding = finding(d, Severity::High, "b.rs", 1, false);
        let steps = vec![Step {
            note: "n".into(),
            place: finding.place.clone(),
            highlights: Vec::new(),
        }];
        let question = Question {
            text: "?".into(),
            options: Vec::new(),
            multiple: false,
            free_text: true,
        };
        let open = Command::Open {
            repo: d.to_path_buf(),
            path: "b.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        };
        let Ok(Outcome::Opened { view, .. }) = run(cx, open) else {
            panic!("not opened");
        };
        let lines = Lines { start: 1, end: 1 };
        let commands = [
            Command::Highlight {
                view,
                path: None,
                lines,
                columns: None,
                style: Style::Info,
            },
            Command::AddFindings {
                findings: vec![finding],
            },
            Command::Ask { question },
            Command::Tour { steps },
            Command::ProposePatch {
                repo: d.to_path_buf(),
                patch: patch.into(),
                title: None,
            },
        ];
        let id = |command| match run(cx, command).unwrap() {
            Outcome::Highlighted { highlight, .. } => highlight,
            Outcome::Findings { findings, .. } => findings[0].id,
            Outcome::Asked { question, .. } => question,
            Outcome::TourStarted { tour, .. } => tour,
            Outcome::Proposed { proposal, .. } => proposal,
            other => panic!("{other:?}"),
        };
        commands.map(id).to_vec()
    };
    let first = add(cx);
    let handle = cx.update(|cx| cx.global::<Instance>().windows[0].handle);
    (handle.update(cx, |_, window, _| window.remove_window())).unwrap();
    cx.run_until_parked();
    assert!(cx.update(|cx| cx.global::<Instance>().windows.is_empty()));

    let second = add(cx);
    for (first, second) in first.iter().zip(&second) {
        assert!(second > first, "{second} after {first}");
    }
    let old = Command::RemoveFindings {
        ids: vec![first[1]],
    };
    assert_eq!(run(cx, old), Err(format!("no finding {}", first[1])));
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let front = cx.update(|cx| w.workspace.read(cx).side_front());
    assert_eq!(front, Some(SideTab::Patch), "what the agent added last");
}
