//! Opening an issue from the list panel (REVIEW-1), in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Request, Target};
use detente_core::github::Client;
use detente_gui::diff::GitHub;
use detente_gui::instance::Instance;
use detente_gui::new_issue::NewIssueForm;
use detente_gui::picker::Choice;
use detente_gui::pulls::{ListTab, Recent};
use detente_gui::workspace::Workspace;
use gpui::{App, Entity, Modifiers, TestAppContext, VisualTestContext};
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

/// What the faked GitHub was sent to open issues, why it refuses to, if it does, and what the
/// viewer may do in the repository.
struct Fake {
    created: Vec<Value>,
    /// How many times the lists were read.
    listed: usize,
    refuse: Option<String>,
    permission: &'static str,
    /// The comments after the first of each issue.
    said: Vec<String>,
    /// The issues read, in order.
    read: Vec<u64>,
}

/// The issues of a repository `d` whose GitHub is faked, for a viewer with `permission` in it,
/// with the form for a new one open.
fn writing_one<'a>(
    d: &Path,
    permission: &'static str,
    cx: &'a mut TestAppContext,
) -> (
    &'a mut VisualTestContext,
    Entity<Workspace>,
    Arc<Mutex<Fake>>,
) {
    cx.update(detente_gui::init);
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "start"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );

    let github = Arc::new(Mutex::new(Fake {
        created: Vec::new(),
        listed: 0,
        refuse: None,
        permission,
        said: Vec::new(),
        read: Vec::new(),
    }));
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
                    let labels = json!([{"id": "L_1", "name": "crash", "color": "d73a4a"},
                        {"id": "L_2", "name": "new", "color": "0e8a16"}]);
                    let assignees = json!([{"id": "U_al", "login": "al"}]);
                    return Ok(json!({"data": {"viewer": {"id": "U_me", "login": "me"},
                        "repository": {"id": "R_1", "viewerPermission": state.permission,
                        "hasIssuesEnabled": true, "issueTemplates": [
                            {"name": "Bug", "about": "It fails", "title": "bug: ",
                             "body": "## Seen", "labels": {"nodes": labels},
                             "assignees": {"nodes": assignees}},
                            {"name": "Idea", "title": "", "body": "## Want"}]}}}));
                }
                if query.contains("orderBy: {field: NAME") {
                    return Ok(json!({"data": {"repository": {"labels": {"nodes": [
                        {"id": "L_1", "name": "crash"}, {"id": "L_3", "name": "docs"}]}}}}));
                }
                if query.contains("issue(number: $number)") {
                    let number = body["variables"]["number"].as_u64().unwrap();
                    state.read.push(number);
                    let page = format!("https://github.com/o/n/issues/{number}");
                    let said = std::iter::once("And here.").chain(state.said.iter().map(|s| &**s));
                    let comments: Vec<Value> = (said.enumerate())
                        .map(|(i, said)| {
                            json!({"__typename": "IssueComment", "id": format!("IC_{}", i + 1),
                                "createdAt": "2026-12-21T00:00:00Z", "author": {"login": "ann"},
                                "body": said, "url": format!("{page}#issuecomment-{}", i + 1)})
                        })
                        .collect();
                    return Ok(json!({"data": {"repository": {"issue": {
                        "id": format!("I_{number}"), "number": number, "title": "bug: it fails",
                        "body": "## Seen", "url": page, "state": "OPEN", "viewerCanUpdate": true,
                        "createdAt": "2026-12-20T00:00:00Z", "comments": {"nodes": comments}}}}}));
                }
                if query.contains("... on Issue { title body }") {
                    let texts = json!({"title": "bug: it fails", "body": "## Seen"});
                    return Ok(json!({"data": {"node": texts}}));
                }
                if query.contains("updateIssue(") {
                    state.created.push(body["variables"].clone());
                    return Ok(json!({"data": {}}));
                }
                if query.contains("requested") {
                    state.listed += 1;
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

    // The issues tab's + opens the form.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.list_pulls(cx).unwrap();
            ws.set_list_tab(ListTab::Issues, window, cx);
        })
    });
    click(vcx, "list-new");
    (vcx, ws, github)
}

fn form<'a>(ws: &Entity<Workspace>, cx: &'a App) -> &'a NewIssueForm {
    ws.read(cx).new_issues.values().next().unwrap()
}

fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    vcx.run_until_parked();
    let bounds = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector}"));
    vcx.simulate_click(bounds.center(), Modifiers::none());
    vcx.run_until_parked();
}

/// The names of the labels and of the assignees chosen in the form.
fn chosen(vcx: &mut VisualTestContext, ws: &Entity<Workspace>) -> (Vec<String>, Vec<String>) {
    let names = |all: &[Choice]| all.iter().map(|c| c.name.clone()).collect();
    vcx.update(|_, cx| {
        let chosen = &form(ws, cx).chosen;
        (names(&chosen.labels), names(&chosen.assignees))
    })
}

#[gpui::test]
fn an_issue_is_opened_from_a_template(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (vcx, ws, github) = writing_one(dir.path(), "WRITE", cx);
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
    let unsaved = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).has_unsaved(cx));
    let writing = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().map(|l| l.writing_issue))
    };

    assert_eq!(writing(vcx), Some(true));
    assert_eq!(shown(vcx), texts("", ""));

    // A template fills the boxes, which is nothing to lose; another replaces it unasked. What
    // it labels and assigns goes with it, and what was chosen besides stays.
    let names = |all: &[&str]| all.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    click(vcx, "add-label");
    click(vcx, "pick-L_3");
    click(vcx, "new-issue-template-0");
    assert_eq!(shown(vcx), texts("bug: ", "## Seen"));
    assert_eq!(
        chosen(vcx, &ws),
        (names(&["docs", "crash", "new"]), names(&["al"]))
    );
    assert!(!unsaved(vcx));
    click(vcx, "new-issue-template-1");
    assert_eq!(shown(vcx), texts("", "## Want"));
    assert_eq!(chosen(vcx, &ws), (names(&["docs"]), names(&[])));
    click(vcx, "unpick-L_3");

    // What was typed is replaced only when asked to; a template without a title keeps the
    // one typed.
    set(vcx, "it fails", "badly");
    assert!(unsaved(vcx));
    click(vcx, "new-issue-template-1");
    assert_eq!(shown(vcx), texts("it fails", "badly"));
    click(vcx, "new-issue-replace");
    assert_eq!(shown(vcx), texts("it fails", "## Want"));
    assert_eq!(vcx.debug_bounds("new-issue-replace"), None);

    // Escape closes the list of labels, whose box has kept the keys, then goes back to the list
    // of issues, and what is written is there again.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(vcx.debug_bounds("pick-L_3"), None);
    assert_eq!(writing(vcx), Some(true));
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

    // One whose answer was lost may be there: the lists are read again, to look.
    let listed = github.lock().unwrap().listed;
    github.lock().unwrap().refuse = Some("GitHub did not answer: timeout: global".into());
    create(vcx);
    let lost = shown(vcx);
    assert_eq!(
        (lost.0.as_str(), lost.2.as_deref()),
        (
            "bug: it fails",
            Some(
                "the issue may have been opened, look before you send it again: GitHub did not \
                 answer: timeout: global"
            )
        )
    );
    assert!(github.lock().unwrap().listed > listed);
    github.lock().unwrap().refuse = None;

    // The viewer is assigned with one click, while nobody is.
    click(vcx, "assign-yourself");
    assert_eq!(vcx.debug_bounds("assign-yourself"), None);
    click(vcx, "add-label");
    click(vcx, "pick-L_1");
    create(vcx);
    assert_eq!(
        github.lock().unwrap().created,
        [
            json!({"repository": "R_1", "title": "bug: it fails", "body": "## Seen",
            "labels": ["L_1"], "assignees": ["U_me"], "template": null})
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

#[gpui::test]
fn an_issue_opened_over_the_form_shows_and_the_form_keeps_its_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (vcx, ws, _) = writing_one(dir.path(), "WRITE", cx);
    vcx.simulate_input("It fails");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("issue-comment-0").is_some());

    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_issue(window, cx)));
    click(vcx, "list-new");
    let title = vcx.update(|_, cx| form(&ws, cx).title.read(cx).value());
    assert_eq!(&*title, "It fails");
}

// On macOS the menu is the system's, which needs a real window.
#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn an_issue_is_written_from_a_comment_of_another(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (vcx, ws, _) = writing_one(dir.path(), "WRITE", cx);
    let copied =
        |vcx: &mut VisualTestContext| vcx.read_from_clipboard().and_then(|item| item.text());
    let menu = |vcx: &mut VisualTestContext, keys: &str| {
        let at = vcx.debug_bounds("issue-comment-0").unwrap().center();
        vcx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
        vcx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
        vcx.run_until_parked();
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
    };
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.leave_new_issue(window, cx);
            ws.open_issue(7, window, cx);
        })
    });
    vcx.run_until_parked();
    // With no comment a link led to, the command is for the issue itself.
    vcx.dispatch_action(detente_gui::CopyCommentLink);
    let issue = "https://github.com/o/n/issues/7";
    assert_eq!(copied(vcx).as_deref(), Some(issue));
    menu(vcx, "down enter");
    let comment = format!("{issue}#issuecomment-1");
    assert_eq!(copied(vcx).as_deref(), Some(&*comment));

    menu(vcx, "down down enter");
    vcx.simulate_input("Here too");
    let (title, body) = vcx.update(|_, cx| {
        let form = form(&ws, cx);
        (form.title.read(cx).value(), form.body.read(cx).value())
    });
    let quoted = format!("> And here.\n\n_Originally posted by @ann in {comment}_\n");
    assert_eq!((&*title, &*body), ("Here too", &*quoted));
}

#[gpui::test]
fn github_labels_the_issue_of_one_who_may_not(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (vcx, ws, github) = writing_one(dir.path(), "READ", cx);
    for hidden in ["add-label", "add-assignee", "assign-yourself"] {
        assert_eq!(vcx.debug_bounds(hidden), None, "{hidden}");
    }
    click(vcx, "new-issue-template-0");
    assert_eq!(chosen(vcx, &ws), (Vec::new(), Vec::new()));
    // GitHub is told the template, whose labels and assignees it adds.
    click(vcx, "new-issue-create");
    assert_eq!(
        github.lock().unwrap().created,
        [
            json!({"repository": "R_1", "title": "bug:", "body": "## Seen", "labels": [],
            "assignees": [], "template": "Bug"})
        ]
    );

    // Its page there has the forms it does not give.
    vcx.dispatch_action(detente_gui::NewIssue);
    click(vcx, "new-issue-on-github");
    let opened = vcx.opened_url();
    assert_eq!(
        opened.as_deref(),
        Some("https://github.com/o/n/issues/new/choose")
    );
}

/// Issues 7 and 8 in tabs, 8 in front.
fn in_tabs(vcx: &mut VisualTestContext, ws: &Entity<Workspace>) {
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.leave_new_issue(window, cx);
            for number in [7, 8] {
                ws.open_issue(number, window, cx);
                ws.open_issue_tab(window, cx);
            }
        })
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn an_issue_in_a_tab_is_read_again_when_it_is_come_back_to(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (vcx, ws, github) = writing_one(dir.path(), "WRITE", cx);
    in_tabs(vcx, &ws);
    let read = || std::mem::take(&mut github.lock().unwrap().read);
    assert_eq!(read(), [7, 8]);
    let go = |vcx: &mut VisualTestContext, number| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(number, window, cx)));
        vcx.run_until_parked();
    };
    go(vcx, 7);
    assert_eq!(read(), [0; 0], "just read");

    github.lock().unwrap().said.push("Me too.".into());
    let wait = |vcx: &mut VisualTestContext| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(61));
        vcx.run_until_parked();
    };
    wait(vcx);
    let shown = |vcx: &mut VisualTestContext, number: u64| {
        vcx.update(|_, cx| {
            let tabs = &ws.read(cx).issue_tabs;
            let (_, shown) = tabs.iter().find(|((_, of), _)| *of == number).unwrap();
            let comments = shown.issue.as_ref().unwrap().comments.len();
            (
                comments,
                shown.reply.read(cx).value().to_string(),
                shown.error.clone(),
            )
        })
    };
    // What is being written stays.
    vcx.update(|window, cx| {
        let tabs = &ws.read(cx).issue_tabs;
        let reply =
            (tabs.values().find(|shown| shown.number == 8)).map(|shown| shown.reply.clone());
        reply
            .unwrap()
            .update(cx, |state, cx| state.set_value("So do I", window, cx));
    });
    go(vcx, 8);
    assert_eq!(read(), [8]);
    assert_eq!(shown(vcx, 8), (2, "So do I".into(), None));
    assert_eq!(shown(vcx, 7).0, 1, "not in front");

    // As is the one in front once the window is.
    wait(vcx);
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert_eq!(read(), [8]);
}

#[gpui::test]
fn the_box_of_a_long_issue_stays_in_view_and_takes_a_quote(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (vcx, ws, github) = writing_one(dir.path(), "WRITE", cx);
    github.lock().unwrap().said = (0..60).map(|i| format!("Comment {i}")).collect();
    let in_view = |vcx: &mut VisualTestContext| {
        let foot = vcx.debug_bounds("issue-foot").unwrap();
        let page = vcx.debug_bounds("issue-comment-0").unwrap();
        let window = vcx.update(|window, _| window.viewport_size());
        foot.bottom() <= window.height && page.top() < foot.top()
    };
    // In the list panel as in a tab.
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.leave_new_issue(window, cx);
            ws.open_issue(7, window, cx);
        })
    });
    vcx.run_until_parked();
    assert!(in_view(vcx));
    click(vcx, "issue-open-tab");
    assert!(in_view(vcx));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.quote_in_issue("And here.", window, cx)));
    vcx.run_until_parked();
    vcx.simulate_input("Where?");
    let written = vcx.update(|_, cx| {
        let shown = ws.read(cx).issue_tabs.values().next().unwrap();
        shown.reply.read(cx).value().to_string()
    });
    assert_eq!(written, "> And here.\n\nWhere?");
}

#[gpui::test]
fn commands_are_about_the_issue_in_front(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (vcx, ws, _) = writing_one(dir.path(), "WRITE", cx);
    in_tabs(vcx, &ws);
    let link = |vcx: &mut VisualTestContext| {
        vcx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
        vcx.dispatch_action(detente_gui::CopyCommentLink);
        let copied = vcx.read_from_clipboard().and_then(|item| item.text());
        copied
            .unwrap_or_default()
            .rsplit('/')
            .next()
            .unwrap()
            .to_owned()
    };
    assert_eq!(link(vcx), "8");
    // Gone to by its tab's key, without a click in it.
    vcx.dispatch_action(detente_gui::PreviousTab);
    vcx.run_until_parked();
    assert_eq!(link(vcx), "7");
    // Behind a file, none is.
    vcx.dispatch_action(detente_gui::PreviousTab);
    vcx.run_until_parked();
    assert_eq!(link(vcx), "");
}

#[gpui::test]
fn an_edit_begun_in_the_panel_is_saved_from_the_issues_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (vcx, ws, github) = writing_one(dir.path(), "WRITE", cx);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.leave_new_issue(window, cx);
            ws.open_issue(7, window, cx);
        })
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_issue(window, cx)));
    click(vcx, "issue-open-tab");
    // Another one takes its place in the panel.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(8, window, cx)));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let shown = ws.read(cx).issue_tabs.values().next().unwrap();
        let (title, _) = shown.texts.clone().expect("still being edited");
        title.update(cx, |state, cx| {
            state.set_value("It fails", window, cx);
            state.focus(window, cx);
        });
    });
    vcx.simulate_keystrokes(&format!("{}-enter", detente_gui::SECONDARY));
    vcx.run_until_parked();
    let saved = github.lock().unwrap().created.clone();
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert_eq!(saved[0]["title"], "It fails");
    assert!(saved[0].to_string().contains("I_7"), "{saved:?}");
}
