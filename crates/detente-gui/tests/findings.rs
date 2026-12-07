//! Findings listed in workspace windows (AGENT-6), in gpui's headless test platform.

use std::path::{Path, PathBuf};
use std::process::Command as Std;

use detente_core::command::{
    Command, Finding, FindingState, Lines, Outcome, Place, Request, Severity, Target, Triage,
};
use detente_gui::instance::{Instance, execute};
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
        command,
    };
    let result = cx.update(|cx| execute(request, cx));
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
    assert_eq!(refused, Err("finding 0: b.rs did not change".into()));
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
                body: None
            }
        ),
        Err("no finding 9".into())
    );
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
