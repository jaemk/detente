//! Titles, descriptions, and comments edited while those on GitHub are changed or deleted by
//! someone else (REVIEW-5), in gpui's headless test platform.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command as Process;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Request, Target};
use detente_core::git::Repo;
use detente_core::github::{
    Client, Event, PullRequest, Repository, ReviewComment, ReviewThread, Side, TimelineItem,
};
use detente_gui::diff::{DiffView, GitHub, Read};
use detente_gui::instance::{self, Instance};
use detente_gui::pulls::Recent;
use detente_gui::workspace::Workspace;
use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

const MARKED: &str =
    "both versions are in the box, between marks: leave what it is to say, then save";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Process::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// GitHub: the title and text of each thing by its node id, and the changes sent to it.
#[derive(Default)]
struct Hub {
    texts: Mutex<BTreeMap<&'static str, (String, String)>>,
    sent: Mutex<Vec<Value>>,
}

impl Hub {
    fn has(&self, id: &'static str, title: &str, body: &str) {
        let texts = (title.to_owned(), body.to_owned());
        self.texts.lock().unwrap().insert(id, texts);
    }

    fn deletes(&self, id: &str) {
        self.texts.lock().unwrap().remove(id);
    }

    /// What was sent since the last call.
    fn sent(&self) -> Vec<Value> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }

    fn answer(&self, body: &Value) -> Result<Value, String> {
        let (query, vars) = (body["query"].as_str().unwrap(), &body["variables"]);
        let mut texts = self.texts.lock().unwrap();
        if query.starts_with("mutation") {
            let id = ["pull", "issue", "id"].map(|name| vars[name].as_str().unwrap_or_default());
            let id = id.concat();
            let of = texts.get_mut(id.as_str()).ok_or("no such thing")?;
            if let Some(title) = vars["title"].as_str() {
                of.0 = title.to_owned();
            }
            if let Some(body) = vars["body"].as_str() {
                of.1 = body.to_owned();
            }
            self.sent.lock().unwrap().push(vars.clone());
            return Ok(json!({"data": {}}));
        }
        if query.contains("... on Issue { title body }") {
            return Ok(match texts.get(vars["id"].as_str().unwrap()) {
                Some((title, body)) => json!({"data": {"node": {"title": title, "body": body}}}),
                None => json!({"data": {"node": null}, "errors": [{"type": "NOT_FOUND",
                    "path": ["node"], "message": "Could not resolve to a node"}]}),
            });
        }
        if query.contains("issue(number: $number)") {
            let (title, body) = &texts["I_7"];
            let comments: Vec<Value> = (texts.get("IC_7").iter())
                .map(|(_, body)| {
                    json!({"__typename": "IssueComment", "id": "IC_7", "url": "c7", "body": body,
                        "viewerCanUpdate": true, "author": {"login": "me"},
                        "createdAt": "2026-12-20T00:00:00Z"})
                })
                .collect();
            return Ok(json!({"data": {"repository": {"issue": {
                "id": "I_7", "number": 7, "title": title, "body": body, "url": "u",
                "state": "OPEN", "createdAt": "2026-12-20T00:00:00Z", "viewerCanUpdate": true,
                "comments": {"pageInfo": {"hasNextPage": false}, "nodes": comments}}}}}));
        }
        Err("not faked".into())
    }
}

/// A window on a repository in `d` with `hub` as its GitHub.
fn open<'a>(
    cx: &'a mut TestAppContext,
    d: &Path,
    hub: &Arc<Hub>,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    git(d, &["init", "-q", "-b", "main"]);
    let origin = "https://github.com/o/n.git";
    git(d, &["remote", "add", "origin", origin]);
    std::fs::write(d.join("a.rs"), "one\ntwo\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    std::fs::write(d.join("a.rs"), "one\n2\n").unwrap();
    git(d, &["commit", "-qam", "fix"]);
    let hub = hub.clone();
    cx.update(|cx| {
        detente_gui::init(cx);
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let hub = hub.clone();
            Ok(Client::new(Box::new(move |body| hub.answer(&body))))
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
    let running = cx.update(|cx| cx.spawn(async move |cx| instance::run(None, request, cx).await));
    cx.foreground_executor().block_test(running).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    (w.workspace, vcx)
}

/// Pull request 12 of the repository in `d`, with a thread `T_1` of the comment `C_1` when there
/// is one, as `hub` has them, and what it changes.
fn read_pull(d: &Path, hub: &Hub) -> (PullRequest, String, Read) {
    let mut pull = PullRequest::unread(Repository::new("o", "n"), 12);
    let texts = hub.texts.lock().unwrap();
    pull.id = "PR_12".into();
    (pull.title, pull.body) = texts["PR_12"].clone();
    pull.can_edit = true;
    pull.base_oid = git(d, &["rev-parse", "HEAD~"]);
    pull.head_oid = git(d, &["rev-parse", "HEAD"]);
    let comment = |body: &str| ReviewComment {
        id: "C_1".into(),
        author: Some("me".into()),
        body: body.into(),
        created_at: "2026-12-01T00:00:00Z".into(),
        url: "u".into(),
        pending: false,
        can_edit: true,
        can_delete: true,
        hiding: Default::default(),
        reactions: vec![],
    };
    let thread = |(_, body): &(String, String)| ReviewThread {
        id: "T_1".into(),
        path: "a.rs".into(),
        side: Side::Right,
        line: Some(2),
        start_line: None,
        start_side: None,
        original_line: Some(2),
        resolved: false,
        outdated: false,
        file: false,
        comments: vec![comment(body)],
    };
    pull.threads = texts.get("C_1").map(thread).into_iter().collect();
    let at = |(_, body): &(String, String)| TimelineItem {
        at: "2026-12-01T00:00:00Z".into(),
        actor: Some("me".into()),
        event: Event::Comment {
            id: "IC_1".into(),
            body: body.clone(),
            url: "u".into(),
            can_edit: true,
            can_delete: true,
            hiding: Default::default(),
            reactions: vec![],
        },
    };
    pull.timeline = texts.get("IC_1").map(at).into_iter().collect();
    let repo = Repo::discover(d).unwrap();
    let base = pull.base_oid.clone();
    let read = Read::new(&repo, &base, Some(&pull.head_oid), None).unwrap();
    (pull, base, read)
}

fn open_pull(
    ws: &Entity<Workspace>,
    vcx: &mut VisualTestContext,
    d: &Path,
    hub: &Hub,
) -> Entity<DiffView> {
    let (pull, base, read) = read_pull(d, hub);
    let repo = Repo::discover(d).unwrap();
    let diff = vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_pull(repo, pull, base, read, None, window, cx)
                .unwrap();
            ws.active_view().unwrap().diff().unwrap().clone()
        })
    });
    vcx.run_until_parked();
    diff
}

/// Shows the pull request as `hub` has it by now.
fn read_again(diff: &Entity<DiffView>, vcx: &mut VisualTestContext, d: &Path, hub: &Hub) {
    let (pull, base, read) = read_pull(d, hub);
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| d.update_pull(pull, base, read, window, cx));
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn a_description_changed_meanwhile_is_not_written_over(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (d, hub) = (dir.path(), Arc::new(Hub::default()));
    hub.has("PR_12", "Fix", "One.\n\nTwo.");
    let (ws, vcx) = open(cx, d, &hub);
    let diff = open_pull(&ws, vcx, d, &hub);
    let edit = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.edit_pull(window, cx)))
            .unwrap();
    };
    let write = |vcx: &mut VisualTestContext, title: Option<&'static str>, body: Option<&str>| {
        vcx.update(|window, cx| {
            let pr = &diff.read(cx).pr;
            let boxes = (pr.pull_title.clone(), pr.pull_description.clone());
            if let Some(title) = title {
                boxes.0.update(cx, |b, cx| b.set_value(title, window, cx));
            }
            if let Some(body) = body.map(str::to_owned) {
                boxes.1.update(cx, |b, cx| b.set_value(body, window, cx));
            }
        });
    };
    let save = |vcx: &mut VisualTestContext| {
        let saved = vcx.update(|window, cx| diff.update(cx, |d, cx| d.save_pull_edit(window, cx)));
        vcx.run_until_parked();
        saved
    };
    // The title and description shown, those in the boxes while they are open, and what is said.
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let pull = d.pull.as_ref().unwrap();
            let boxes = d.pr.editing_pull.then(|| {
                let title = d.pr.pull_title.read(cx).value().to_string();
                (title, d.pr.pull_description.read(cx).value().to_string())
            });
            let shown = (pull.title.clone(), pull.body.clone());
            (shown, boxes, d.pr.sync_error.clone())
        })
    };
    let texts = |title: &str, body: &str| (title.to_owned(), body.to_owned());

    // The title alone is saved, though the description was changed and read again since.
    edit(vcx);
    hub.has("PR_12", "Fix", "One!\n\nTwo.");
    read_again(&diff, vcx, d, &hub);
    assert!(!vcx.update(|_, cx| diff.read(cx).has_unsent(cx)));
    write(vcx, Some("Mend"), None);
    assert!(vcx.update(|_, cx| diff.read(cx).has_unsent(cx)));
    save(vcx).unwrap();
    assert_eq!(hub.sent(), [json!({"pull": "PR_12", "title": "Mend"})]);
    assert_eq!(state(vcx), (texts("Mend", "One!\n\nTwo."), None, None));

    // Changed here and there in other places: both are in the box, and saved once looked at.
    edit(vcx);
    hub.has("PR_12", "Mend", "One!\r\n\r\nTwo, theirs.");
    write(vcx, None, Some("One, mine!\n\nTwo."));
    save(vcx).unwrap();
    assert_eq!(hub.sent(), [] as [Value; 0]);
    let said = "the description was changed on GitHub meanwhile, too: both changes are in the \
                box. Look at them, then save again";
    let both = "One, mine!\n\nTwo, theirs.";
    assert_eq!(
        state(vcx),
        (
            texts("Mend", "One!\r\n\r\nTwo, theirs."),
            Some(texts("Mend", both)),
            Some(said.into())
        )
    );
    save(vcx).unwrap();
    assert_eq!(hub.sent(), [json!({"pull": "PR_12", "body": both})]);
    assert_eq!(state(vcx).0, texts("Mend", both));
    assert_eq!(state(vcx).1, None);

    // In the same place: both are there between marks, which are not sent.
    edit(vcx);
    hub.has("PR_12", "Theirs", "Theirs.");
    write(vcx, Some("Mine"), Some("Mine."));
    save(vcx).unwrap();
    let (_, boxes, error) = state(vcx);
    let (title, body) = boxes.unwrap();
    assert_eq!(title, "Mine");
    assert!(body.contains("<<<<<<< yours\nMine.\n"), "{body}");
    assert!(body.ends_with("Theirs.\n>>>>>>> on GitHub"), "{body}");
    let error = error.unwrap();
    let of_title = "the title was changed to \"Theirs\" on GitHub meanwhile: save again to \
                    replace that. the description was changed on GitHub meanwhile, in the same \
                    place as here";
    assert!(error.starts_with(of_title), "{error}");
    assert_eq!(save(vcx), Err(MARKED.into()));
    write(vcx, None, Some("Ours."));
    save(vcx).unwrap();
    let ours = json!({"pull": "PR_12", "title": "Mine", "body": "Ours."});
    assert_eq!(hub.sent(), [ours]);
    assert_eq!(state(vcx).0, texts("Mine", "Ours."));

    // Opened and saved with nothing changed, nothing is sent.
    edit(vcx);
    hub.has("PR_12", "Other", "Other.");
    save(vcx).unwrap();
    assert_eq!((hub.sent(), state(vcx).1), (vec![], None));
}

#[gpui::test]
fn a_comment_changed_or_deleted_meanwhile_keeps_what_is_written(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (d, hub) = (dir.path(), Arc::new(Hub::default()));
    hub.has("PR_12", "Fix", "");
    hub.has("C_1", "", "One.\n\nTwo.");
    hub.has("IC_1", "", "top");
    let (ws, vcx) = open(cx, d, &hub);
    let diff = open_pull(&ws, vcx, d, &hub);
    let edit = |vcx: &mut VisualTestContext, id: &str, text: &str| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| {
                d.edit_comment(Some(id), false, window, cx).unwrap();
                d.set_edit_text(text, window, cx);
            })
        });
    };
    let save = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.save_edit(window, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let d = diff.read(cx);
            let editing = d.pr.editing.is_some().then(|| d.edit_text(cx));
            (editing, d.pr.sync_error.clone(), d.comment_text(cx))
        })
    };

    edit(vcx, "C_1", "One, mine.\n\nTwo.");
    hub.has("C_1", "", "One.\n\nTwo, theirs.");
    save(vcx);
    assert_eq!(hub.sent(), [] as [Value; 0]);
    let both = "One, mine.\n\nTwo, theirs.";
    let (editing, error, _) = state(vcx);
    assert_eq!(editing.as_deref(), Some(both));
    let said = "the comment was changed on GitHub meanwhile, too";
    assert!(error.unwrap().starts_with(said));
    save(vcx);
    assert_eq!(hub.sent(), [json!({"id": "C_1", "body": both})]);
    assert_eq!(state(vcx).0, None);

    // Deleted there, its edit and the replies on its thread go in the box for another comment.
    edit(vcx, "C_1", "why?");
    hub.deletes("C_1");
    save(vcx);
    let error = "could not edit the comment: it was deleted on GitHub";
    assert_eq!(state(vcx).1.as_deref(), Some(error));
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.set_comment_text("Also:\n", window, cx);
            d.open_reply(Some(0), window, cx).unwrap();
            d.set_reply_text("because", window, cx);
        })
    });
    read_again(&diff, vcx, d, &hub);
    let (editing, _, comment) = state(vcx);
    assert_eq!(
        (editing, comment.as_str()),
        (None, "Also:\n\nbecause\n\nwhy?")
    );
    vcx.update(|_, cx| {
        let d = diff.read(cx);
        assert_eq!(d.pr.replying, None);
        assert_eq!(
            d.notice.as_deref(),
            Some(
                "the comment you were editing was deleted: what you wrote is in the box for a \
                 comment on the pull request"
            )
        );
    });

    // Nothing is said of an edit with nothing written.
    edit(vcx, "IC_1", "top");
    hub.deletes("IC_1");
    vcx.update(|_, cx| diff.update(cx, |d, _| d.notice = None));
    read_again(&diff, vcx, d, &hub);
    let (editing, _, comment) = state(vcx);
    assert_eq!(
        (editing, comment.as_str()),
        (None, "Also:\n\nbecause\n\nwhy?")
    );
    assert_eq!(vcx.update(|_, cx| diff.read(cx).notice.clone()), None);
}

#[gpui::test]
fn an_edit_of_a_comment_holds_the_next_read_of_the_pull_request(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (d, hub) = (dir.path(), Arc::new(Hub::default()));
    hub.has("PR_12", "Fix", "");
    hub.has("IC_1", "", "top");
    let (ws, vcx) = open(cx, d, &hub);
    let diff = open_pull(&ws, vcx, d, &hub);
    let held = |vcx: &mut VisualTestContext| {
        let status = |at: &str| detente_core::github::PullStatus {
            updated_at: at.into(),
            checks_state: None,
            merge_state: None,
        };
        vcx.update(|window, cx| {
            window.activate_window();
            diff.update(cx, |d, cx| {
                d.notice = None;
                d.polled(status("2026-12-20T00:00:00Z"), window, cx);
                d.polled(status("2026-12-21T00:00:00Z"), window, cx);
                d.notice.is_some()
            })
        })
    };
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.edit_comment(Some("IC_1"), true, window, cx).unwrap()
        });
    });
    assert!(held(vcx));
}

#[gpui::test]
fn an_issue_changed_or_deleted_from_meanwhile_keeps_what_is_written(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (d, hub) = (dir.path(), Arc::new(Hub::default()));
    hub.has("I_7", "Crash", "One.\n\nTwo.");
    hub.has("IC_7", "", "One.\n\nTwo.");
    let (ws, vcx) = open(cx, d, &hub);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    let show = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
        vcx.run_until_parked();
    };
    show(vcx);
    // The description in its box, the edit of the comment, the box to comment in, and what is
    // said of the issue and of its comment.
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let shown = list.issue.as_ref().unwrap();
            let texts = shown.texts.as_ref();
            (
                texts.map(|(_, body)| body.read(cx).value().to_string()),
                (shown.editing.as_ref()).map(|_| shown.edit.read(cx).value().to_string()),
                shown.reply.read(cx).value().to_string(),
                shown.error.clone(),
                shown.comment_error.clone().map(|(_, error)| error),
            )
        })
    };
    let write = |vcx: &mut VisualTestContext, text: &'static str| {
        vcx.update(|window, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let (_, body) = list.issue.as_ref().unwrap().texts.clone().unwrap();
            body.update(cx, |b, cx| b.set_value(text, window, cx));
        });
    };
    let save = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.save_issue_texts(window, cx)));
        vcx.run_until_parked();
    };
    let reopen = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_issue(window, cx)));
        show(vcx);
    };

    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_issue(window, cx)));
    write(vcx, "One, mine.\n\nTwo.");
    hub.has("I_7", "Crash", "One.\n\nTwo, theirs.");
    // What the edit was made to is kept with it.
    reopen(vcx);
    save(vcx);
    assert_eq!(hub.sent(), [] as [Value; 0]);
    let both = "One, mine.\n\nTwo, theirs.";
    let (text, _, _, error, _) = state(vcx);
    assert_eq!(text.as_deref(), Some(both));
    let said = "the description was changed on GitHub meanwhile, too";
    assert!(error.unwrap().starts_with(said));
    save(vcx);
    assert_eq!(hub.sent(), [json!({"issue": "I_7", "body": both})]);
    assert_eq!(state(vcx).0, None);

    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_issue(window, cx)));
    write(vcx, "Mine.");
    hub.has("I_7", "Crash", "Theirs.");
    save(vcx);
    save(vcx);
    assert_eq!(hub.sent(), [] as [Value; 0]);
    assert_eq!(state(vcx).3.as_deref(), Some(MARKED));
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.cancel_issue_edit(cx)));
    assert_eq!(state(vcx).3, None, "what was said of saving it goes too");

    // Its comment.
    let edit = |vcx: &mut VisualTestContext, text: &'static str| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.edit_issue_comment(Some("IC_7"), window, cx);
                let shown = ws.pull_list.as_ref().unwrap().issue.as_ref().unwrap();
                let edit = shown.edit.clone();
                edit.update(cx, |b, cx| b.set_value(text, window, cx));
            })
        });
    };
    let save = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.save_issue_edit(window, cx)));
        vcx.run_until_parked();
    };
    edit(vcx, "One, mine.\n\nTwo.");
    hub.has("IC_7", "", "One.\n\nTwo, theirs.");
    reopen(vcx);
    save(vcx);
    assert_eq!(hub.sent(), [] as [Value; 0]);
    let (_, text, _, _, error) = state(vcx);
    assert_eq!(text.as_deref(), Some(both));
    let said = "the comment was changed on GitHub meanwhile, too";
    assert!(error.unwrap().starts_with(said));
    save(vcx);
    assert_eq!(hub.sent(), [json!({"id": "IC_7", "body": both})]);
    assert_eq!(state(vcx).1, None);

    // Deleted there, what was written goes in the box to comment in.
    edit(vcx, "why?");
    hub.deletes("IC_7");
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.read_issue(cx)));
    vcx.run_until_parked();
    let (_, text, reply, error, _) = state(vcx);
    assert_eq!((text, reply.as_str()), (None, "why?"));
    let said = "the comment being edited was deleted: what you wrote is in the box to comment in";
    assert_eq!(error.as_deref(), Some(said));
}
