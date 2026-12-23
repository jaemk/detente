//! Opening an issue from the list panel (REVIEW-1), in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Request, Target};
use detente_core::github::Client;
use detente_gui::diff::GitHub;
use detente_gui::instance::Instance;
use detente_gui::new_issue::NewIssueForm;
use detente_gui::pulls::{ListTab, Recent};
use gpui::{App, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) {
    let out = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// What the faked GitHub was sent to open issues, and why it refuses to, if it does.
#[derive(Default)]
struct Fake {
    created: Vec<Value>,
    refuse: Option<String>,
}

#[gpui::test]
fn an_issue_is_opened_from_a_template(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "start"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );

    let github = Arc::new(Mutex::new(Fake::default()));
    let state = github.clone();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let state = state.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                let mut state = state.lock().unwrap();
                if query.contains("createIssue(") {
                    if let Some(why) = &state.refuse {
                        return Err(why.clone());
                    }
                    state.created.push(body["variables"].clone());
                    return Ok(json!({"data": {"createIssue": {"issue": {"number": 7}}}}));
                }
                if query.contains("issueTemplates") {
                    return Ok(json!({"data": {"repository": {"id": "R_1",
                        "hasIssuesEnabled": true, "issueTemplates": [
                            {"name": "Bug", "title": "bug: ", "body": "## Seen"},
                            {"name": "Idea", "title": "", "body": "## Want"}]}}}));
                }
                if query.contains("orderBy: {field: NAME") {
                    return Ok(json!({"data": {"repository": {"labels": {"nodes": [
                        {"id": "L_1", "name": "crash"}]}}}}));
                }
                if query.contains("issue(number: $number)") {
                    return Ok(json!({"data": {"repository": {"issue": {
                        "id": "I_7", "number": 7, "title": "bug: it fails", "body": "## Seen",
                        "url": "u", "state": "OPEN", "createdAt": "2026-12-20T00:00:00Z",
                        "comments": {"nodes": []}}}}}));
                }
                if query.contains("requested") {
                    return Ok(
                        json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": []}}}),
                    );
                }
                Err("not faked".into())
            })))
        })));
    });

    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command: Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    };
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    cx.foreground_executor().block_test(running).unwrap();
    cx.run_until_parked();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();

    fn form<'a>(
        ws: &gpui::Entity<detente_gui::workspace::Workspace>,
        cx: &'a App,
    ) -> &'a NewIssueForm {
        ws.read(cx).new_issues.values().next().unwrap()
    }
    // The title, the description, and the error shown.
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let form = form(&ws, cx);
            (
                form.title.read(cx).value().to_string(),
                form.body.read(cx).value().to_string(),
                form.error.clone(),
            )
        })
    };
    let texts = |title: &str, body: &str| (title.to_owned(), body.to_owned(), None);
    let set = |vcx: &mut VisualTestContext, title: &str, body: &str| {
        vcx.update(|window, cx| {
            let form = form(&ws, cx);
            let (title_box, body_box) = (form.title.clone(), form.body.clone());
            title_box.update(cx, |state, cx| {
                state.set_value(title.to_owned(), window, cx)
            });
            body_box.update(cx, |state, cx| state.set_value(body.to_owned(), window, cx));
        });
    };
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        vcx.run_until_parked();
        let bounds = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector}"));
        vcx.simulate_click(bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    };
    let unsaved = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).has_unsaved(cx));
    let writing = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().map(|l| l.writing_issue))
    };

    // The issues tab's + opens the form.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.list_pulls(cx).unwrap();
            ws.set_list_tab(ListTab::Issues, window, cx);
        })
    });
    click(vcx, "list-new");
    assert_eq!(writing(vcx), Some(true));
    assert_eq!(shown(vcx), texts("", ""));

    // A template fills the boxes, which is nothing to lose; another replaces it unasked.
    click(vcx, "new-issue-template-0");
    assert_eq!(shown(vcx), texts("bug: ", "## Seen"));
    assert!(!unsaved(vcx));
    click(vcx, "new-issue-template-1");
    assert_eq!(shown(vcx), texts("", "## Want"));

    // What was typed is replaced only when asked to; a template without a title keeps the
    // one typed.
    set(vcx, "it fails", "badly");
    assert!(unsaved(vcx));
    click(vcx, "new-issue-template-1");
    assert_eq!(shown(vcx), texts("it fails", "badly"));
    click(vcx, "new-issue-replace");
    assert_eq!(shown(vcx), texts("it fails", "## Want"));
    assert_eq!(vcx.debug_bounds("new-issue-replace"), None);

    // Escape goes back to the list, and what is written is there again.
    vcx.simulate_keystrokes("escape");
    assert_eq!(writing(vcx), Some(false));
    assert!(unsaved(vcx));
    vcx.dispatch_action(detente_gui::NewIssue);
    assert_eq!(writing(vcx), Some(true));
    assert_eq!(shown(vcx), texts("it fails", "## Want"));

    // Enter presses the button reached with tab: Back is the first.
    vcx.update(|window, cx| {
        let focus = ws.read(cx).pull_list.as_ref().unwrap().focus.clone();
        window.focus(&focus, cx);
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    assert_eq!(writing(vcx), Some(false));
    vcx.dispatch_action(detente_gui::NewIssue);
    assert_eq!(writing(vcx), Some(true));

    // Without a title nothing is sent; refused, the form stays with its text.
    let create = |vcx: &mut VisualTestContext| {
        click(vcx, "new-issue-create");
    };
    set(vcx, "", "## Seen");
    create(vcx);
    assert_eq!(shown(vcx).2.as_deref(), Some("it needs a title"));
    set(vcx, "bug: it fails", "## Seen");
    github.lock().unwrap().refuse = Some("no".into());
    create(vcx);
    let refused = shown(vcx);
    assert_eq!(
        (refused.0.as_str(), refused.2.as_deref()),
        ("bug: it fails", Some("no"))
    );
    github.lock().unwrap().refuse = None;

    click(vcx, "add-label");
    click(vcx, "pick-L_1");
    create(vcx);
    assert_eq!(
        github.lock().unwrap().created,
        [
            json!({"repository": "R_1", "title": "bug: it fails", "body": "## Seen",
            "labels": ["L_1"]})
        ]
    );
    assert_eq!(writing(vcx), Some(false));
    assert!(!unsaved(vcx));
    let number = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        assert!(ws.new_issues.is_empty());
        let issue = ws.pull_list.as_ref().unwrap().issue.as_ref().unwrap();
        issue.number
    });
    assert_eq!(number, 7);
}
