//! The pull request list of a workspace window (REVIEW-1), in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::github::{
    Client, Event, Item, Open, PullSummary, RestMethod, Reviews, StackPlace,
};
use detente_gui::diff::{DiffView, GitHub};
use detente_gui::instance::Instance;
use detente_gui::pulls::{ListTab, Listed, Recent, item_label, row_label};
use detente_gui::workspace::{SideTab, View, Workspace};
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

/// The description of an issue with a task.
const TASK: &str = "It **crashes**\n\n- [ ] look";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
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

#[test]
fn rows_name_the_pull_request() {
    let mut pull = PullSummary {
        number: 12,
        title: "Fix".into(),
        author: Some("me".into()),
        draft: true,
        url: "u".into(),
        ..PullSummary::default()
    };
    assert_eq!(row_label(&pull), "#12 Fix (me) draft");
    pull.author = None;
    pull.draft = false;
    assert_eq!(row_label(&pull), "#12 Fix");
    pull.reviews.approved = 2;
    assert_eq!(row_label(&pull), "#12 Fix 2 approved");
    pull.checks_state = Some("success".into());
    assert_eq!(row_label(&pull), "#12 Fix 2 approved, checks pass");
    pull.stack = Some(StackPlace {
        stack: 9,
        position: 2,
        size: 3,
    });
    let label = row_label(&pull);
    assert!(label.ends_with("checks pass, 2 of 3 in stack 9"), "{label}");
}

#[gpui::test]
fn opening_another_repository_lists_its_pull_requests(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let repo = |name: &str| {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q", "-b", "main"]);
        std::fs::write(d.join("a.rs"), "one\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        let url = format!("https://github.com/o/{name}.git");
        git(d, &["remote", "add", "origin", &url]);
        dir
    };
    let (a, b) = (repo("a"), repo("b"));
    let searched = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = searched.clone();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                if let Some(q) = body["variables"]["q"].as_str() {
                    record.lock().unwrap().push(q.to_owned());
                    return Ok(json!({"data": {"search": {"nodes": []}}}));
                }
                Ok(json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": []}}}))
            })))
        })));
    });
    let open = |d: &Path| Command::Open {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open(a.path())).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let listed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref()?;
            list.repository.as_ref().map(|r| r.to_string())
        })
    };
    let show = |vcx: &mut VisualTestContext, d: &Path| {
        let repo = detente_core::git::Repo::discover(d).unwrap();
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_repository(repo, None, window, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    show(vcx, a.path());
    assert_eq!(listed(vcx).as_deref(), Some("o/a"));
    show(vcx, b.path());
    assert_eq!(listed(vcx).as_deref(), Some("o/b"), "listed, not closed");

    // With nothing to list, a button goes to the repository's every pull request.
    let all = vcx.debug_bounds("all-pulls").expect("the button");
    vcx.simulate_click(all.center(), gpui::Modifiers::none());
    let tab = vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().map(|l| l.tab));
    assert!(tab == Some(ListTab::Pulls));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("no-pulls").is_none());

    // A search of one repository's list that another list replaced is not sent.
    show(vcx, a.path());
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.set_list_tab(ListTab::Pulls, window, cx)));
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    vcx.run_until_parked();
    let searched = searched.lock().unwrap();
    assert_eq!(searched.len(), 1, "{searched:?}");
    assert!(searched[0].contains("repo:o/a"), "{searched:?}");
}

#[gpui::test]
fn a_window_opened_on_kept_tabs_lists_its_pull_requests(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        detente_gui::init(cx);
        detente_gui::restore::init_at(state.path().join("tabs"), cx);
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(|_: &str| {
            let answer = json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": []}}});
            Ok(Client::new(Box::new(move |_| Ok(answer.clone()))))
        })));
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let url = "https://github.com/o/n.git";
    git(d, &["remote", "add", "origin", url]);
    // Its window opens on a diff, which is read only when it is first shown the next time.
    std::fs::write(d.join("a.rs"), "two\n").unwrap();
    let repo = detente_core::git::Repo::discover(d).unwrap();
    for kept in [false, true] {
        let opening = cx.update(|cx| detente_gui::start::open_window(repo.clone(), None, cx));
        cx.foreground_executor().block_test(opening).unwrap();
        let w = cx.update(|cx| cx.global::<Instance>().windows.last().unwrap().clone());
        let (waiting, notice) = w.workspace.read_with(cx, |ws, _| {
            let tab = ws.panes()[0].tabs.first();
            let waiting = tab.is_some_and(|tab| matches!(tab.view, View::Waiting(_)));
            (waiting, ws.notice.clone())
        });
        assert_eq!((waiting, notice), (kept, None));
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        let listed = w.workspace.read_with(cx, |ws, _| {
            let of = ws.pull_list.as_ref()?.repository.as_ref()?;
            Some(of.to_string())
        });
        assert_eq!(listed.as_deref(), Some("o/n"));
        w.handle
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    }
}

#[gpui::test]
fn the_lists_are_read_again_while_the_app_is_in_front(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    // The user's own pull requests, and whether GitHub answers.
    let mine = Arc::new(Mutex::new(Some(vec![12, 11])));
    let listed = mine.clone();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let mine = listed.lock().unwrap().clone().ok_or("no network")?;
            let mine: Vec<Value> = (mine.into_iter())
                .map(|n| json!({"number": n, "title": "Fix", "url": "u", "updatedAt": "t"}))
                .collect();
            let answer = json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": mine}}});
            Ok(Client::new(Box::new(move |_| Ok(answer.clone()))))
        })));
    });
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|window, cx| {
        window.activate_window();
        ws.update(cx, |ws, cx| ws.list_pulls(cx)).unwrap();
    });
    vcx.run_until_parked();
    // The numbers listed after `seconds`, the one the keys are at, and the error shown.
    let after = |vcx: &mut VisualTestContext, seconds: u64| {
        for _ in 0..seconds / 15 {
            vcx.executor()
                .advance_clock(std::time::Duration::from_secs(15));
            vcx.run_until_parked();
        }
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let numbers: Vec<u64> = list.lists.mine.iter().map(|p| p.number).collect();
            let at = list.cursor.map(|at| list.rows()[at]);
            (numbers, at, list.error.clone())
        })
    };
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.list_move(1, window, cx)));
    let twelve = Some(Listed::Pull(12));
    *mine.lock().unwrap() = Some(vec![14, 13, 12]);
    assert_eq!(after(vcx, 165), (vec![12, 11], twelve, None), "not yet");
    assert_eq!(
        after(vcx, 15),
        (vec![14, 13, 12], twelve, None),
        "the keys stay on the pull request they were at"
    );

    // A read that fails changes nothing; so does one while another app is in front.
    *mine.lock().unwrap() = None;
    assert_eq!(after(vcx, 180), (vec![14, 13, 12], twelve, None));
    *mine.lock().unwrap() = Some(vec![14]);
    vcx.deactivate_window();
    assert_eq!(after(vcx, 600), (vec![14, 13, 12], twelve, None));
    vcx.update(|window, _| window.activate_window());
    assert_eq!(
        after(vcx, 15),
        (vec![14], Some(Listed::Pull(14)), None),
        "read soon after coming back; the keys go to the row left"
    );
}

#[gpui::test]
fn pull_requests_are_listed_and_opened_in_the_window(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let base = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "-b", "fix"]);
    std::fs::write(d.join("a.rs"), "two\n").unwrap();
    git(d, &["commit", "-qam", "fix"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "main"]);

    // GitHub lists #12 as asking for review, has no #13, and reads any other as #12's commits.
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let (record, base_oid, head_oid) = (sent.clone(), base.clone(), head.clone());
    let title = Arc::new(Mutex::new("Fix"));
    let titled = title.clone();
    let state = tempfile::tempdir().unwrap();
    let recent = state.path().join("recent.json");
    cx.update(|cx| {
        cx.set_global(Recent(Some(recent.clone())));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (record, base, head) = (record.clone(), base_oid.clone(), head_oid.clone());
            let title = titled.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let title = *title.lock().unwrap();
                record.lock().unwrap().push(body.clone());
                let listing = body["query"]
                    .as_str()
                    .is_some_and(|q| q.contains("search("));
                let number = body["variables"]["number"].as_u64();
                Ok(if listing {
                    json!({"data": {
                        "requested": {"nodes": [{}, {
                            "number": 12, "title": "Fix", "url": "u", "isDraft": false,
                            "updatedAt": "t", "author": {"login": "them"},
                            "commits": {"nodes": [{"commit": {
                                "statusCheckRollup": {"state": "PENDING"}}}]},
                            "stackEntry": {"position": 2, "stack": {"number": 9, "size": 3}},
                        }]},
                        "mine": {"nodes": []},
                    }})
                } else if number == Some(13) {
                    json!({"data": {"repository": {"pullRequest": null}}})
                } else {
                    json!({"data": {"repository": {"pullRequest": {
                        "id": "PR", "number": number, "title": title, "body": "", "url": "u",
                        "state": "OPEN", "isDraft": false, "author": {"login": "them"},
                        "baseRefName": "main", "headRefName": "fix",
                        "baseRefOid": base, "headRefOid": head,
                        "additions": 1, "deletions": 1,
                        "files": {"pageInfo": {"hasNextPage": false}, "nodes": [{
                            "path": "a.rs", "additions": 1, "deletions": 1,
                            "viewerViewedState": "UNVIEWED",
                        }]},
                    }}}})
                })
            })))
        })))
    });

    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let listed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let numbers = |pulls: &[PullSummary]| pulls.iter().map(|p| p.number).collect();
            let lists: [Vec<u64>; 3] = [
                numbers(&list.lists.review_requested),
                numbers(&list.lists.mine),
                numbers(&list.lists.recent),
            ];
            (
                list.repository.as_ref().map(|r| r.to_string()),
                lists,
                list.loading,
                ws.read(cx).listed_shown(cx),
                list.error.clone(),
            )
        })
    };
    // The focused pane's pull request: its title, its files, whether its diff is still to
    // come, and why it could not be read.
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = ws.read(cx).active_view()?.diff()?.read(cx);
            let pull = view.pull.as_ref()?;
            let files: Vec<String> = (view.files.iter())
                .map(|f| f.path.display().to_string())
                .collect();
            Some((
                format!("#{} {}", pull.number, pull.title),
                files.join(" "),
                view.pr.opening.map(|opening| opening.fetching),
                view.pr.sync_error.clone(),
            ))
        })
    };

    assert_eq!(
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(12, window, cx))),
        Err("no pull requests are listed".into())
    );
    assert_eq!(
        vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx))),
        Ok(()),
        "the list opens, and says why it is empty"
    );
    vcx.run_until_parked();
    assert!(listed(vcx).4.unwrap().ends_with("has no github.com remote"));

    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    vcx.dispatch_action(detente_gui::ListPulls);
    assert!(
        vcx.update(|_, cx| ws.read(cx).pull_list.is_none()),
        "the key closes the list"
    );
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    assert!(listed(vcx).2, "reading");
    vcx.run_until_parked();
    assert_eq!(
        listed(vcx),
        (
            Some("o/n".into()),
            [vec![12], vec![], vec![]],
            false,
            (vec![], None),
            None
        )
    );
    assert!(
        vcx.debug_bounds("checks").is_some(),
        "its row says how its checks are"
    );
    assert!(
        vcx.debug_bounds("stack-mark").is_some(),
        "and its place in its stack"
    );

    // It shows at once with what the list has of it, its conversation in front.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(12, window, cx)))
        .unwrap();
    assert_eq!(
        shown(vcx),
        Some(("#12 Fix".into(), "".into(), Some(false), None))
    );
    assert_eq!(listed(vcx).3, (vec![12], Some(12)));
    assert_eq!(
        vcx.update(|_, cx| ws.read(cx).side_tab),
        Some(SideTab::Conversation)
    );
    // A second click on it (a double click) changes nothing; nor does reading the list again.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(12, window, cx)))
        .unwrap();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    assert_eq!(listed(vcx).3, (vec![12], Some(12)));
    vcx.run_until_parked();
    assert_eq!((listed(vcx).3, listed(vcx).4), ((vec![], Some(12)), None));
    assert_eq!(
        shown(vcx),
        Some(("#12 Fix".into(), "a.rs".into(), None, None)),
        "the pull request shows in the focused pane"
    );

    // The list is of the same repository from the pull request's view, and now has it as
    // viewed lately.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(listed(vcx).1, [vec![12], vec![], vec![12]]);

    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(13, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let refused = "could not read the pull request: no pull request o/n#13";
    assert_eq!(
        shown(vcx),
        Some(("#13 ".into(), "".into(), Some(false), Some(refused.into()))),
        "its tab says why it did not open"
    );
    assert_eq!(listed(vcx).3, (vec![], Some(13)));
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    let numbers: Vec<Value> = sent
        .lock()
        .unwrap()
        .iter()
        // The details and the stack of the one shown are read after it.
        .filter(|body| {
            let query = body["query"].as_str().unwrap();
            !query.contains("issueOrPullRequest") && !query.contains("defaultBranchRef")
        })
        .map(|body| body["variables"]["number"].clone())
        .filter(|n| !n.is_null())
        .collect();
    assert_eq!(numbers, [json!(12), json!(13)]);

    // Closed and opened again, it shows at once as it was shown, then as read again.
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    assert_eq!(shown(vcx), None);
    *title.lock().unwrap() = "Fix it";
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(12, window, cx)))
        .unwrap();
    assert_eq!(
        shown(vcx),
        Some(("#12 Fix".into(), "".into(), Some(true), None))
    );
    assert_eq!(listed(vcx).3.0, [12], "and is being read");
    vcx.run_until_parked();
    assert_eq!(
        shown(vcx),
        Some(("#12 Fix it".into(), "a.rs".into(), None, None))
    );
    assert_eq!((listed(vcx).3, listed(vcx).4), ((vec![], Some(12)), None));
    let tabs = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let diffs = ws.panes().into_iter().flat_map(|p| &p.tabs);
        diffs.filter(|tab| tab.view.diff().is_some()).count()
    });
    assert_eq!(tabs, 1, "in the one tab");
}

#[gpui::test]
fn the_conversation_shows_before_the_commits_are_here(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let base = git(d, &["rev-parse", "HEAD"]);
    // The pull request's commit is only at the remote, reached by a command written later.
    let remote = tempfile::tempdir().unwrap();
    let (there, ssh) = (remote.path().join("n"), remote.path().join("ssh.sh"));
    git(
        d,
        &[
            "clone",
            "-q",
            &d.display().to_string(),
            there.to_str().unwrap(),
        ],
    );
    std::fs::write(there.join("a.rs"), "two\n").unwrap();
    git(&there, &["commit", "-qam", "fix"]);
    git(&there, &["update-ref", "refs/pull/7/head", "HEAD"]);
    let head = git(&there, &["rev-parse", "HEAD"]);
    git(d, &["remote", "add", "origin", "git@github.com:o/n.git"]);
    git(
        d,
        &[
            "config",
            "core.sshCommand",
            &format!("sh '{}'", ssh.display()),
        ],
    );
    git(d, &["config", "ssh.variant", "simple"]);
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (base, head) = (base.clone(), head.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                let number = body["variables"]["number"].as_u64();
                let listed = [7, 8].map(|n| {
                    json!({"number": n, "title": "Listed", "url": "u", "isDraft": false,
                           "updatedAt": "t", "author": {"login": "them"}})
                });
                let head = match number {
                    Some(7) => head.clone(),
                    _ => "8".repeat(40),
                };
                Ok(match number {
                    None => json!({"data": {
                        "requested": {"nodes": listed}, "mine": {"nodes": []},
                    }}),
                    // #8 has no commits to fetch.
                    Some(number) => json!({"data": {"repository": {"pullRequest": {
                        "id": "PR", "number": number, "title": "Fix", "body": "Why", "url": "u",
                        "state": "OPEN", "isDraft": false, "author": {"login": "them"},
                        "baseRefName": "main", "headRefName": "fix", "baseRefOid": base,
                        "headRefOid": head,
                        "additions": 1, "deletions": 1,
                        "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
                    }}}}),
                })
            })))
        })));
    });
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = ws.read(cx).active_view().unwrap().diff().unwrap().read(cx);
            let pull = view.pull.as_ref().unwrap();
            (
                pull.number,
                pull.body.clone(),
                view.files.len(),
                view.pr.opening.map(|opening| opening.fetching),
            )
        })
    };
    let drawn = |vcx: &mut VisualTestContext, name: &'static str| vcx.debug_bounds(name).is_some();

    // Two are read at once; the one picked last stays in front.
    let open = |vcx: &mut VisualTestContext, number: u64| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(number, window, cx)))
            .unwrap();
    };
    open(vcx, 8);
    open(vcx, 7);
    let reading = vcx.update(|_, cx| ws.read(cx).listed_shown(cx));
    assert_eq!(reading, (vec![8, 7], Some(7)));
    assert_eq!(shown(vcx), (7, "".into(), 0, Some(false)));
    vcx.run_until_parked();
    assert_eq!(
        shown(vcx),
        (7, "Why".into(), 0, Some(true)),
        "read, and its commits could not be fetched"
    );
    assert!(drawn(vcx, "conversation") && drawn(vcx, "opening"));
    let refused = vcx.update(|window, cx| {
        let diff = ws.read(cx).active_view().unwrap().diff().unwrap().clone();
        diff.update(cx, |d, cx| {
            let error = d.pr.sync_error.clone().unwrap();
            assert!(
                error.starts_with("could not read the pull request: could not fetch"),
                "{error}"
            );
            (
                d.show_file(Path::new("a.rs"), None, window, cx),
                d.limit(Some(("a".into(), "b".into())), window, cx),
            )
        })
    });
    let not_here = Err("the pull request's commits are not here yet".to_string());
    assert_eq!(refused, (not_here.clone(), not_here));

    // Read again, once the remote answers, its diff shows.
    let script = format!("exec git upload-pack '{}'\n", there.display());
    std::fs::write(&ssh, script).unwrap();
    vcx.dispatch_action(detente_gui::RefreshPull);
    vcx.run_until_parked();
    assert_eq!(shown(vcx), (7, "Why".into(), 1, None));
    assert!(!drawn(vcx, "opening"));
    // The other is still there, with its conversation.
    open(vcx, 8);
    vcx.run_until_parked();
    assert_eq!(shown(vcx), (8, "Why".into(), 0, Some(true)));
}

#[gpui::test]
fn a_copy_kept_on_disk_shows_until_the_pull_request_is_read(cx: &mut TestAppContext) {
    use detente_core::github::{PullRequest, Repository};
    use detente_core::saved::{self, SavedPull};

    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let base = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "-b", "fix"]);
    std::fs::write(d.join("a.rs"), "two\n").unwrap();
    git(d, &["commit", "-qam", "fix"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    let repository = Repository::new("o", "n");
    let copies = tempfile::tempdir().unwrap();
    let mut copy = SavedPull {
        pull: PullRequest::unread(repository.clone(), 12),
        base: base.clone(),
    };
    copy.pull.id = "PR".into();
    copy.pull.title = "Kept".into();
    copy.pull.body = "Why".into();
    (copy.pull.base_oid, copy.pull.head_oid) = (base.clone(), head.clone());
    saved::save(copies.path(), &copy).unwrap();

    // GitHub does not answer until it is back.
    let back = Arc::new(Mutex::new(false));
    let answers = back.clone();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(detente_gui::diff::PullCopies(Some(
            copies.path().to_path_buf(),
        )));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            if !*answers.lock().unwrap() {
                return Err("no network".into());
            }
            let (base, head) = (base.clone(), head.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                let number = body["variables"]["number"].clone();
                Ok(json!({"data": {"repository": {"pullRequest": {
                    "id": "PR", "number": number, "title": "Read", "body": "Why", "url": "u",
                    "state": "OPEN", "isDraft": false, "author": {"login": "them"},
                    "baseRefName": "main", "headRefName": "fix",
                    "baseRefOid": base, "headRefOid": head, "additions": 1, "deletions": 1,
                    "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
                }}}}))
            })))
        })));
    });
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(12, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = ws.read(cx).active_view().unwrap().diff().unwrap().read(cx);
            (
                view.pull.as_ref().unwrap().title.clone(),
                view.files.len(),
                view.pr.opening.is_some(),
                view.pr.sync_error.clone(),
            )
        })
    };
    // The failed read names what it did by whether the copy was showing yet, which is up to
    // the order the two finish in.
    let (title, files, opening, refused) = shown(vcx);
    assert_eq!((title, files, opening), ("Kept".into(), 1, false));
    let refused = refused.expect("why it was not read");
    let either = [
        "could not read the pull request: no network",
        "could not refresh: no network",
    ];
    assert!(either.contains(&refused.as_str()), "{refused}");

    // Once it is read, so is the copy.
    *back.lock().unwrap() = true;
    vcx.dispatch_action(detente_gui::RefreshPull);
    vcx.run_until_parked();
    assert_eq!(shown(vcx), ("Read".into(), 1, false, None));
    let copy = saved::load(copies.path(), &repository, 12).unwrap();
    assert_eq!(copy.pull.title, "Read");
}

#[gpui::test]
fn the_diff_shows_before_what_is_said_on_the_pull_request(cx: &mut TestAppContext) {
    use detente_core::github::Repository;
    use detente_core::saved;

    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let base = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "-b", "fix"]);
    std::fs::write(d.join("a.rs"), "two\n").unwrap();
    git(d, &["commit", "-qam", "fix"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    let copies = tempfile::tempdir().unwrap();
    let kept = copies.path().to_path_buf();
    // What GitHub says of the timeline: nothing, until it answers.
    let said = Arc::new(Mutex::new(None::<&str>));
    let says = said.clone();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(detente_gui::diff::PullCopies(Some(kept)));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (base, head) = (base.clone(), head.clone());
            let talk = (says.clone(), head.clone());
            let more = move || {
                let (says, head) = talk.clone();
                Ok(Client::new(Box::new(move |_: Value| {
                    let said = says.lock().unwrap().ok_or("no answer")?;
                    let comment = json!({"__typename": "IssueComment", "id": "IC_1",
                        "body": said, "createdAt": "t", "url": "c", "author": {"login": "them"}});
                    let end = json!({"hasNextPage": false});
                    Ok(json!({"data": {"repository": {"pullRequest": {
                        "headRefOid": head,
                        "reviewThreads": {"pageInfo": end, "nodes": []},
                        "timelineItems": {"pageInfo": end, "nodes": [comment]},
                    }}}}))
                })))
            };
            let client = Client::new(Box::new(move |body: Value| {
                let number = body["variables"]["number"].clone();
                Ok(json!({"data": {"repository": {"pullRequest": {
                    "id": "PR", "number": number, "title": "Read", "body": "Why", "url": "u",
                    "state": "OPEN", "isDraft": false, "author": {"login": "them"},
                    "baseRefName": "main", "headRefName": "fix",
                    "baseRefOid": base, "headRefOid": head, "additions": 1, "deletions": 1,
                    "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
                }}}}))
            }));
            Ok(client.with_more(Box::new(more)))
        })));
    });
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
    let open = |vcx: &mut VisualTestContext, number: u64| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(number, window, cx)))
            .unwrap();
        vcx.update(|_, cx| ws.read(cx).active_view().unwrap().diff().unwrap().clone())
    };
    let copied = |number| saved::load(copies.path(), &Repository::new("o", "n"), number).is_some();

    // The timeline is not read: the diff shows, and why the rest does not.
    let diff = open(vcx, 12);
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let view = diff.read(cx);
        let pull = view.pull.as_ref().unwrap();
        assert_eq!((pull.title.as_str(), view.files.len()), ("Read", 1));
        assert!(view.pr.partial && view.pr.opening.is_none());
        let error = view.pr.sync_error.clone().unwrap();
        assert!(error.ends_with("no answer"), "{error}");
    });
    assert!(vcx.debug_bounds("timeline-unread").is_some());
    assert!(!copied(12), "only all of it is kept");

    // Nor does the list of threads say there are none.
    let threads = |vcx: &mut VisualTestContext, diff: &gpui::Entity<DiffView>, open: bool| {
        vcx.update(|window, cx| {
            diff.update(cx, |d, cx| match open {
                true => d.show_threads(true, window, cx),
                false => d.show_conversation(true, window, cx),
            });
            window.draw(cx).clear(cx);
        });
        vcx.debug_bounds("threads-reading").is_some()
    };
    assert!(!threads(vcx, &diff, true));
    assert!(vcx.debug_bounds("threads").is_some());
    threads(vcx, &diff, false);

    // Read again, it is all there.
    *said.lock().unwrap() = Some("Nice");
    vcx.dispatch_action(detente_gui::RefreshPull);
    vcx.run_until_parked();
    let whole = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let view = diff.read(cx);
            let timeline = view.pull.as_ref().unwrap().timeline.len();
            (timeline, view.pr.partial, view.pr.sync_error.clone())
        })
    };
    assert_eq!(whole(vcx), (1, false, None));
    assert!(vcx.debug_bounds("timeline-unread").is_none());
    assert!(copied(12));

    // When GitHub does answer, the diff shows first.
    let diff = open(vcx, 13);
    assert!(threads(vcx, &diff, true), "rows where they will be");
    threads(vcx, &diff, false);
    assert!(vcx.debug_bounds("conversation-reading").is_some());
    let states = Arc::new(Mutex::new(Vec::new()));
    let record = states.clone();
    let _watching = vcx.update(|_, cx| {
        cx.observe(&diff, move |diff, cx| {
            let view = diff.read(cx);
            let timeline = view.pull.as_ref().map_or(0, |p| p.timeline.len());
            let state = (view.files.len(), view.pr.partial, timeline);
            let mut states = record.lock().unwrap();
            if states.last() != Some(&state) {
                states.push(state);
            }
        })
    });
    vcx.run_until_parked();
    let states = states.lock().unwrap().clone();
    assert_eq!(states.last(), Some(&(1, false, 1)));
    assert!(states.contains(&(1, true, 0)), "{states:?}");
}

#[gpui::test]
fn pull_requests_asking_for_review_are_read_ahead(cx: &mut TestAppContext) {
    use detente_core::github::Repository;
    use detente_core::saved;

    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let base = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "-b", "fix"]);
    std::fs::write(d.join("a.rs"), "two\n").unwrap();
    git(d, &["commit", "-qam", "fix"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    let origin = "https://github.com/o/n.git";
    git(d, &["remote", "add", "origin", origin]);

    // Which were read, when GitHub says they last changed, and the one it fails on.
    let read = Arc::new(Mutex::new(Vec::<u64>::new()));
    let updated = Arc::new(Mutex::new("t1"));
    let fails = Arc::new(Mutex::new(None::<u64>));
    let (record, at, refused) = (read.clone(), updated.clone(), fails.clone());
    let copies = tempfile::tempdir().unwrap();
    let kept = copies.path().to_path_buf();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(detente_gui::diff::PullCopies(Some(kept)));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (base, head) = (base.clone(), head.clone());
            let (record, at, refused) = (record.clone(), at.clone(), refused.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                let at = *at.lock().unwrap();
                let Some(number) = body["variables"]["number"].as_u64() else {
                    let listed = |n: u64| {
                        json!({"number": n, "title": "Listed", "url": "u", "isDraft": false,
                               "updatedAt": at, "author": {"login": "them"}})
                    };
                    let (requested, mine) = ([1, 2, 3].map(listed), [listed(4)]);
                    return Ok(json!({"data": {
                        "requested": {"nodes": requested}, "mine": {"nodes": mine},
                    }}));
                };
                record.lock().unwrap().push(number);
                if *refused.lock().unwrap() == Some(number) {
                    return Err("no network".into());
                }
                Ok(json!({"data": {"repository": {"pullRequest": {
                    "id": "PR", "number": number, "title": "Read", "body": "Why", "url": "u",
                    "state": "OPEN", "isDraft": false, "author": {"login": "them"},
                    "baseRefName": "main", "headRefName": "fix", "updatedAt": at,
                    "baseRefOid": base, "headRefOid": head, "additions": 1, "deletions": 1,
                    "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
                }}}}))
            })))
        })));
    });
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    // Lists them, and says which were read for it.
    let list = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
            .unwrap();
        vcx.run_until_parked();
        std::mem::take(&mut *read.lock().unwrap())
    };
    let set = |vcx: &mut VisualTestContext, ahead: bool| {
        vcx.update(|_, cx| {
            let mut settings = detente_gui::settings::settings(cx);
            settings.github.read_ahead = ahead;
            detente_gui::settings::set(settings, cx);
        });
    };

    set(vcx, false);
    assert_eq!(list(vcx), [0; 0], "turned off");
    set(vcx, true);
    assert_eq!(list(vcx), [1, 2, 3], "not the user's own");
    let repository = Repository::new("o", "n");
    let copy = saved::load(copies.path(), &repository, 2).unwrap();
    assert_eq!((copy.pull.title.as_str(), copy.base.len()), ("Read", 40));
    let tabs = vcx.update(|_, cx| ws.read(cx).tabs().count());
    assert_eq!(tabs, 1, "none opened");
    assert_eq!(list(vcx), [0; 0], "none changed");

    // One open in a tab is read there; the others again once they change.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(2, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    read.lock().unwrap().clear();
    *updated.lock().unwrap() = "t2";
    assert_eq!(list(vcx), [1, 3]);

    // A failure ends it, and is not tried again until the pull request changes.
    *updated.lock().unwrap() = "t3";
    *fails.lock().unwrap() = Some(1);
    assert_eq!(list(vcx), [1]);
    assert_eq!(list(vcx), [3]);

    // One of the user's own is, once it was opened.
    *fails.lock().unwrap() = None;
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(4, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    read.lock().unwrap().clear();
    *updated.lock().unwrap() = "t4";
    assert_eq!(list(vcx), [1, 3, 4]);
}

#[test]
fn search_results_name_labels_comments_and_state() {
    let mut item = Item {
        number: 4,
        title: "Crash".into(),
        author: Some("ann".into()),
        state: "open".into(),
        draft: false,
        labels: vec!["bug".into(), "ui".into()],
        comments: 2,
        updated_at: String::new(),
        url: "u".into(),
        ..Item::default()
    };
    assert_eq!(item_label(&item), "#4 Crash (ann) [bug] [ui] 2 comments");
    item.reviews.changes_requested = 1;
    let label = item_label(&item);
    assert!(
        label.ends_with("2 comments, 1 requesting changes"),
        "{label}"
    );
    item.reviews = Reviews::default();
    item.state = "merged".into();
    item.draft = true;
    item.labels.clear();
    item.comments = 0;
    assert_eq!(item_label(&item), "#4 Crash (ann) merged, draft");
}

#[gpui::test]
fn the_recently_viewed_list_without_github(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    let state = tempfile::tempdir().unwrap();
    let recent = state.path().join("recent.json");
    std::fs::write(
        &recent,
        r#"[{"repository": "o/n", "number": 3, "title": "Old", "author": null,
             "draft": false, "url": "u3"},
            {"repository": "x/y", "number": 4, "title": "Other", "author": null,
             "draft": false, "url": "u4"}]"#,
    )
    .unwrap();
    cx.update(|cx| {
        cx.set_global(Recent(Some(recent.clone())));
        cx.set_global(GitHub(Arc::new(|_: &str| Err("no GitHub token".into()))));
    });
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
    let listed = vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        (
            list.repository.as_ref().map(|r| r.to_string()),
            list.lists
                .recent
                .iter()
                .map(|p| p.number)
                .collect::<Vec<_>>(),
            list.error.clone(),
        )
    });
    assert_eq!(
        listed,
        (Some("o/n".into()), vec![3], Some("no GitHub token".into()))
    );
    assert!(vcx.debug_bounds("line-counts").is_none());

    // With GitHub, it is shown as it is now, and stays so while it is read again.
    let answers = Arc::new(Mutex::new(vec![json!({"data": {"repository": {"p3": {
        "number": 3, "title": "New", "url": "u3", "state": "MERGED", "isDraft": false,
        "additions": 5, "deletions": 2, "comments": {"totalCount": 4}}}}})]));
    vcx.update(|_, cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let answers = answers.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                if body["query"].as_str().unwrap().contains("p3:") {
                    return answers.lock().unwrap().pop().ok_or("offline".into());
                }
                Ok(json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": []}}}))
            })))
        })));
    });
    for _ in 0..2 {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.refresh_list(window, cx)))
            .unwrap();
        vcx.run_until_parked();
        let lines = vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            assert_eq!(list.error, None);
            let recent = list.lists.recent.iter();
            recent.map(|p| (p.line(), p.lines)).collect::<Vec<_>>()
        });
        assert_eq!(lines, [("#3 New merged".to_owned(), Some((5, 2)))]);
    }
    assert!(vcx.debug_bounds("line-counts").is_some());
}

#[gpui::test]
fn the_list_takes_keys(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    let state = tempfile::tempdir().unwrap();
    let recent = state.path().join("recent.json");
    let viewed = [3, 5, 7].map(|n| {
        json!({"repository": "o/n", "number": n, "title": "T", "author": null,
               "draft": false, "url": "u"})
    });
    std::fs::write(&recent, json!(viewed).to_string()).unwrap();
    cx.update(|cx| {
        cx.set_global(Recent(Some(recent.clone())));
        cx.set_global(GitHub(Arc::new(|_: &str| Err("no GitHub token".into()))));
    });
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    // The list comes to a side panel the user had hidden, in this window.
    vcx.update(|_, cx| ws.update(cx, |ws, _| ws.side_hidden = true));
    vcx.simulate_keystrokes(&format!("{}-alt-p", detente_gui::SECONDARY));
    vcx.run_until_parked();
    let at = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let focused = list.focus_handle().is_focused(window);
            let row = list.cursor.map(|at| list.rows()[at]);
            (focused, row, list.error.clone())
        })
    };
    assert_eq!(
        at(vcx),
        (true, None, Some("no GitHub token".into())),
        "the key gives the list the keys"
    );
    vcx.simulate_keystrokes("down");
    assert_eq!(at(vcx).1, Some(Listed::Pull(3)));
    // What a client reads of it.
    let Ok(Outcome::Layout { side, .. }) = run(vcx, Command::GetLayout) else {
        panic!("a layout");
    };
    let side = side.unwrap();
    assert_eq!(side.section, "pull_requests");
    assert_eq!(side.row.as_deref(), Some("#3 T"));
    assert!(!side.hidden);
    vcx.simulate_keystrokes("down down down up");
    assert_eq!(at(vcx).1, Some(Listed::Pull(5)), "the end stops it");
    vcx.simulate_keystrokes("escape");
    assert!(!at(vcx).0, "escape goes back to the view");
    // The key shows a list that is behind another section, or in a hidden panel; it closes the
    // one in front.
    let key = format!("{}-alt-p", detente_gui::SECONDARY);
    let front = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        ws.read_with(vcx, |ws, _| (ws.pull_list.is_some(), ws.list_in_front()))
    };
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.show_side_tab(SideTab::Activity, cx)));
    assert_eq!(front(vcx), (true, false));
    vcx.simulate_keystrokes(&key);
    assert_eq!(front(vcx), (true, true));
    assert!(at(vcx).0, "with the keys");
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.toggle_side_panel(cx)));
    assert_eq!(front(vcx), (true, false));
    vcx.simulate_keystrokes(&key);
    assert_eq!(front(vcx), (true, true));
    vcx.simulate_keystrokes(&key);
    assert_eq!(front(vcx), (false, false));
    vcx.simulate_keystrokes(&key);
    assert_eq!(front(vcx), (true, true));
    vcx.simulate_keystrokes("down down down down up escape");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_pull_list(window, cx)));
    // Narrow, the longest tab's name is a short one, so the others have room.
    let mut long = |width: f32| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        vcx.run_until_parked();
        let mut width = |tab| vcx.debug_bounds(tab).expect(tab).size.width;
        width("tab-pulls") > width("tab-for-you")
    };
    assert!(long(1600.));
    assert!(!long(700.));
    vcx.simulate_keystrokes("enter");
    assert!(!at(vcx).0, "the pull request has the keys");
    let opened = vcx.update(|_, cx| {
        let view = ws.read(cx).active_view()?.diff()?.read(cx);
        let number = view.pull.as_ref().map(|p| p.number);
        Some((number, view.pr.sync_error.clone()))
    });
    let refused = "could not read the pull request: no GitHub token".into();
    assert_eq!(
        opened,
        Some((Some(5), Some(refused))),
        "enter opens the row"
    );

    // In vim mode, as the tree has them; a box in it still takes the letters.
    vcx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_pull_list(window, cx)));
    vcx.run_until_parked();
    vcx.simulate_keystrokes("k");
    assert!(at(vcx).0);
    assert_eq!(at(vcx).1, Some(Listed::Pull(3)));
    vcx.simulate_keystrokes("shift-g");
    assert_eq!(at(vcx).1, Some(Listed::Pull(7)));
    vcx.simulate_keystrokes("g g j");
    assert_eq!(at(vcx).1, Some(Listed::Pull(5)));
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| ws.set_list_tab(ListTab::Pulls, window, cx));
        ws.update(cx, |ws, cx| ws.focus_pull_list(window, cx));
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("j");
    let typed = vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        let search = list.search.as_ref().unwrap();
        search.input.read(cx).value().to_string()
    });
    assert_eq!(typed, "j");
}

#[gpui::test]
fn more_results_are_read_a_page_at_a_time(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    // Three pages: #1 and #2, then #2 again (updated meanwhile) and #3, then #4.
    let afters = Arc::new(Mutex::new(Vec::<Value>::new()));
    let record = afters.clone();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                if body["variables"]["q"].is_null() {
                    return Ok(
                        json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": []}}}),
                    );
                }
                let after = body["variables"]["after"].clone();
                record.lock().unwrap().push(after.clone());
                let node = |n: u64| {
                    json!({"number": n, "title": "T", "url": "u", "state": "OPEN",
                        "updatedAt": "t", "author": null, "labels": {"nodes": []},
                        "comments": {"totalCount": 0}})
                };
                let (nodes, next) = match after.as_str() {
                    None => (vec![node(1), node(2)], Some("c1")),
                    Some("c1") => (vec![node(2), node(3)], Some("c2")),
                    _ => (vec![node(4)], None),
                };
                Ok(json!({"data": {"search": {"issueCount": 4, "nodes": nodes,
                    "pageInfo": {"hasNextPage": next.is_some(), "endCursor": next}}}}))
            })))
        })));
    });
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.set_list_tab(ListTab::Pulls, window, cx)));
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    vcx.run_until_parked();
    let listed = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let search = list.search.as_ref().unwrap();
            let numbers: Vec<u64> = search.items.iter().map(|i| i.number).collect();
            (numbers, search.next.clone(), search.more)
        })
    };
    assert_eq!(listed(vcx), (vec![1, 2], Some("c1".into()), false));

    // Load more adds the next page, less what is listed already.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.load_more_items(cx)));
    assert!(vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        list.search.as_ref().unwrap().more
    }));
    assert_eq!(listed(vcx), (vec![1, 2, 3], Some("c2".into()), false));

    // Down from the last row reads the next page; the cursor stays until it is there.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_pull_list(window, cx)));
    vcx.simulate_keystrokes("down down down");
    assert_eq!(listed(vcx).0, [1, 2, 3], "at the last row");
    vcx.simulate_keystrokes("down");
    assert_eq!(listed(vcx), (vec![1, 2, 3, 4], None, false));
    let at = vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().unwrap().cursor);
    assert_eq!(at, Some(2));
    vcx.simulate_keystrokes("down");
    let at = vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().unwrap().cursor);
    assert_eq!(at, Some(3));
    vcx.simulate_keystrokes("down");
    assert_eq!(
        *afters.lock().unwrap(),
        [Value::Null, json!("c1"), json!("c2")],
        "no page after the last"
    );
}

#[gpui::test]
fn issue_comments_are_edited_deleted_and_reacted_to(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );

    // Issue #7's comments on GitHub, as (id, body, whether the user may change it, hearts of
    // theirs), and whether it refuses changes.
    type Comments = Vec<(String, String, bool, bool)>;
    let comments: Comments = vec![
        ("IC_1".into(), "Same here".into(), false, false),
        ("IC_2".into(), "Mine".into(), true, false),
    ];
    let github = Arc::new(Mutex::new((comments, false)));
    let state = github.clone();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let state = state.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                let vars = &body["variables"];
                let mut state = state.lock().unwrap();
                let (comments, refuse) = &mut *state;
                if query.contains("labels(first: 100, after") {
                    return Ok(json!({"data": {"repository": {"labels": {"nodes": []}}}}));
                }
                if query.contains("issue(number") {
                    let nodes: Vec<Value> = comments
                        .iter()
                        .map(|(id, text, mine, heart)| {
                            json!({"__typename": "IssueComment", "id": id, "body": text,
                                "createdAt": "2026-12-02T00:00:00Z", "url": "c",
                                "author": {"login": "bob"},
                                "viewerCanUpdate": mine, "viewerCanDelete": mine,
                                "reactionGroups": [{"content": "HEART",
                                    "viewerHasReacted": heart,
                                    "reactors": {"totalCount": 1 + u64::from(*heart)}}]})
                        })
                        .collect();
                    return Ok(json!({"data": {"repository": {"issue": {
                        "id": "I_7", "number": 7, "title": "Crash", "body": "", "url": "u7",
                        "state": "OPEN", "createdAt": "2026-12-01T00:00:00Z",
                        "author": {"login": "ann"}, "labels": {"nodes": []},
                        "assignees": {"nodes": []},
                        "comments": {"pageInfo": {"hasNextPage": false}, "nodes": nodes},
                    }}}}));
                }
                if query.contains("... on IssueComment { body }") {
                    let comment = comments.iter().find(|c| vars["id"] == c.0).unwrap();
                    return Ok(json!({"data": {"node": {"body": comment.1}}}));
                }
                if query.contains("... on Reactable") {
                    if *refuse {
                        return Err("no".into());
                    }
                    assert_eq!(vars["subject"], "IC_1");
                    return Ok(json!({"data": {"viewer": {"login": "me"}, "node": {
                        "reactionGroups": [{"content": "HEART", "reactors": {"totalCount": 40,
                            "nodes": [{"login": "bo"}]}}],
                    }}}));
                }
                if !query.contains("mutation") {
                    return Ok(
                        json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": []}}}),
                    );
                }
                if *refuse {
                    return Err("no".into());
                }
                let id = (vars["id"].as_str().or(vars["subject"].as_str())).unwrap();
                if query.contains("deleteIssueComment(") {
                    comments.retain(|c| c.0 != id);
                    return Ok(json!({"data": {}}));
                }
                let comment = comments.iter_mut().find(|c| c.0 == id).unwrap();
                if query.contains("updateIssueComment(") {
                    comment.1 = vars["body"].as_str().unwrap().to_owned();
                } else {
                    assert_eq!(vars["content"], "HEART");
                    comment.3 = query.contains("addReaction(");
                }
                Ok(json!({"data": {}}))
            })))
        })))
    });

    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    vcx.run_until_parked();

    // The comments as shown: body, and the hearts with whether one is the user's.
    let shown = |vcx: &mut VisualTestContext| -> Vec<(String, u64, bool)> {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let issue = list.issue.as_ref().unwrap().issue.as_ref().unwrap();
            let comments = issue.comments.iter().filter_map(|c| match &c.event {
                Event::Comment {
                    body, reactions, ..
                } => {
                    let heart = reactions.iter().find(|r| r.content == "heart");
                    let (count, viewer) = heart.map_or((0, false), |r| (r.count, r.viewer));
                    Some((body.clone(), count, viewer))
                }
                _ => None,
            });
            comments.collect()
        })
    };
    // The comment being edited, the text in its box, and the error shown under a comment.
    let open = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let issue = list.issue.as_ref().unwrap();
            (
                issue.editing.clone(),
                issue.edit.read(cx).value().to_string(),
                issue.comment_error.clone(),
            )
        })
    };
    let edit = |vcx: &mut VisualTestContext, id: Option<&str>| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| ws.edit_issue_comment(id, window, cx));
        });
    };
    let type_edit = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let edit = list.issue.as_ref().unwrap().edit.clone();
            edit.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
        });
    };
    let save = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.save_issue_edit(window, cx)));
    };
    let react = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.react_to_issue_comment("IC_1", "heart", window, cx)
            });
        });
    };
    let delete = |vcx: &mut VisualTestContext, id: &str| {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| ws.delete_issue_comment(id, window, cx));
        });
        vcx.run_until_parked();
    };
    let reread = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.read_issue(cx)));
    };
    let unsaved = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).has_unsaved(cx));
    let refuse = |on: bool| github.lock().unwrap().1 = on;
    let same = ("Same here".to_owned(), 1, false);
    assert_eq!(shown(vcx), [same.clone(), ("Mine".into(), 1, false)]);

    // A reaction shows at once, and goes back when GitHub refuses, saying so under the comment.
    react(vcx);
    assert_eq!(shown(vcx)[0], ("Same here".into(), 2, true));
    vcx.run_until_parked();
    assert_eq!(shown(vcx)[0], ("Same here".into(), 2, true));
    refuse(true);
    react(vcx);
    assert_eq!(shown(vcx)[0], same);
    vcx.run_until_parked();
    assert_eq!(shown(vcx)[0], ("Same here".into(), 2, true));
    let error = |what: &str| Some(("IC_1".to_owned(), format!("could not {what}: no")));
    assert_eq!(open(vcx).2, error("take the reaction away"));
    refuse(false);
    react(vcx);
    vcx.run_until_parked();
    assert_eq!(shown(vcx)[0], same);
    assert_eq!(open(vcx).2, None);

    // Who left it shows once the mouse rests on it, or why that cannot be read.
    let mut point = |on: bool| {
        let heart = vcx.debug_bounds("reaction-heart-IC_1").unwrap();
        let to = match on {
            true => heart.center(),
            false => gpui::point(heart.right() + gpui::px(200.), heart.center().y),
        };
        vcx.simulate_mouse_move(to, None, gpui::Modifiers::none());
        (vcx.executor()).advance_clock(std::time::Duration::from_secs(1));
        vcx.run_until_parked();
        (
            vcx.debug_bounds("heart: bo and 39 more").is_some(),
            (vcx.debug_bounds("heart: could not read who: no")).is_some(),
        )
    };
    assert_eq!(point(true), (true, false));
    assert_eq!(point(false), (false, false));
    refuse(true);
    assert_eq!(point(true), (false, true));
    refuse(false);
    assert_eq!(point(false), (false, false));

    // Only the user's own comments are edited and deleted.
    edit(vcx, Some("IC_1"));
    assert_eq!(open(vcx).0, None);
    delete(vcx, "IC_1");
    assert_eq!(shown(vcx).len(), 2);

    // An edit refused keeps its box; one taken closes it.
    edit(vcx, Some("IC_2"));
    assert_eq!(open(vcx), (Some("IC_2".into()), "Mine".into(), None));
    assert!(!unsaved(vcx), "nothing typed");
    type_edit(vcx, " ");
    save(vcx);
    vcx.run_until_parked();
    let empty = "the comment is empty: delete it instead";
    assert_eq!(open(vcx).2, Some(("IC_2".into(), empty.into())));
    type_edit(vcx, "Changed");
    assert!(unsaved(vcx));
    refuse(true);
    save(vcx);
    vcx.run_until_parked();
    assert_eq!(
        open(vcx),
        (
            Some("IC_2".into()),
            "Changed".into(),
            Some(("IC_2".into(), "could not edit the comment: no".into()))
        )
    );
    assert_eq!(shown(vcx)[1].0, "Mine");
    refuse(false);

    // Left unsaved, it is there again when the issue is.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_issue(window, cx)));
    assert!(unsaved(vcx));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    vcx.run_until_parked();
    assert_eq!(open(vcx), (Some("IC_2".into()), "Changed".into(), None));
    save(vcx);
    vcx.run_until_parked();
    assert_eq!(shown(vcx)[1].0, "Changed");
    assert_eq!(open(vcx).0, None);
    assert!(!unsaved(vcx));

    // A read racing an edit does not bring the old text back.
    for (read_first, text) in [(true, "Again"), (false, "And again")] {
        edit(vcx, Some("IC_2"));
        type_edit(vcx, text);
        if read_first {
            reread(vcx);
        }
        save(vcx);
        if !read_first {
            reread(vcx);
        }
        vcx.run_until_parked();
        assert_eq!(shown(vcx)[1].0, text, "read first: {read_first}");
    }

    // Saved while the issue is left, it is not kept to be saved again.
    edit(vcx, Some("IC_2"));
    type_edit(vcx, "Last");
    save(vcx);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_issue(window, cx)));
    assert!(unsaved(vcx));
    vcx.run_until_parked();
    assert!(!unsaved(vcx));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    vcx.run_until_parked();
    assert_eq!(shown(vcx)[1].0, "Last");

    // A deleted comment goes once GitHub has deleted it.
    refuse(true);
    delete(vcx, "IC_2");
    assert_eq!(shown(vcx).len(), 2);
    let refused = "could not delete the comment: no";
    assert_eq!(open(vcx).2, Some(("IC_2".into(), refused.into())));
    refuse(false);
    delete(vcx, "IC_2");
    assert_eq!(shown(vcx), [same]);

    // One deleted elsewhere while it is edited says so.
    github
        .lock()
        .unwrap()
        .0
        .push(("IC_3".into(), "Other".into(), true, false));
    reread(vcx);
    vcx.run_until_parked();
    edit(vcx, Some("IC_3"));
    // What is typed for it is not lost to editing another, nor to editing it again.
    type_edit(vcx, "Typed");
    github.lock().unwrap().0[0].2 = true;
    reread(vcx);
    vcx.run_until_parked();
    let typed = (Some("IC_3".into()), "Typed".into(), None);
    for id in ["IC_1", "IC_3"] {
        edit(vcx, Some(id));
        assert_eq!(open(vcx), typed, "{id}");
        let told = vcx.update(|_, cx| ws.update(cx, |ws, _| ws.notice.take()));
        let other = "the edit of another comment is not saved: save or cancel that first";
        assert_eq!(told.as_deref(), (id == "IC_1").then_some(other));
    }
    github.lock().unwrap().0.pop();
    reread(vcx);
    vcx.run_until_parked();
    assert_eq!(open(vcx).0, None);
    let error = vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        list.issue.as_ref().unwrap().error.clone()
    });
    assert_eq!(
        error.as_deref(),
        Some("the comment being edited was deleted: what you wrote is in the box to comment in")
    );
}

#[gpui::test]
fn all_pull_requests_and_issues_are_searched_and_filtered(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );

    // GitHub answers a search by the kind and state it names.
    let sent = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = sent.clone();
    // Issue #7's state and labels, as closing, reopening, and labeling leave them.
    let issue_state = Arc::new(Mutex::new(("OPEN", vec!["bug"])));
    let changes = issue_state.clone();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (record, changes) = (record.clone(), changes.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                let mut issue_state = changes.lock().unwrap();
                if query.contains("closeIssue") || query.contains("reopenIssue") {
                    assert_eq!(body["variables"]["issue"], "I_7");
                    if query.contains("closeIssue") {
                        assert_eq!(body["variables"]["reason"], "NOT_PLANNED");
                    }
                    issue_state.0 = if query.contains("closeIssue") {
                        "CLOSED"
                    } else {
                        "OPEN"
                    };
                    return Ok(json!({"data": {}}));
                }
                if query.contains("LabelsToLabelable") || query.contains("LabelsFromLabelable") {
                    let name = match body["variables"]["labels"][0].as_str() {
                        Some("L1") => "bug",
                        _ => "ui",
                    };
                    issue_state.1.retain(|n| *n != name);
                    if query.contains("addLabels") {
                        issue_state.1.push(name);
                    }
                    return Ok(json!({"data": {}}));
                }
                if query.contains("labels(first: 100, after") {
                    return Ok(json!({"data": {"repository": {"labels": {"nodes": [
                        {"id": "L1", "name": "bug"}, {"id": "L2", "name": "ui"}]}}}}));
                }
                if query.contains("issue(number") {
                    let labels: Vec<Value> = issue_state
                        .1
                        .iter()
                        .map(|n| json!({"id": if *n == "bug" { "L1" } else { "L2" }, "name": n}))
                        .collect();
                    return Ok(json!({"data": {"repository": {"issue": {
                        "id": "I_7", "number": 7, "title": "Crash", "body": TASK,
                        "url": "u7", "state": issue_state.0, "createdAt": "2026-12-01T00:00:00Z",
                        "author": {"login": "ann"}, "labels": {"nodes": labels},
                        "viewerCanUpdate": true,
                        "assignees": {"nodes": [{"id": "U_bob", "login": "bob"}]},
                        "comments": {"pageInfo": {"hasNextPage": false}, "nodes": [
                            {"__typename": "IssueComment", "id": "IC_1",
                             "createdAt": "2026-12-02T00:00:00Z", "author": {"login": "bob"},
                             "body": "Same here", "url": "c1"}]},
                    }}}}));
                }
                if query.contains("... on Issue { title body }") {
                    return Ok(json!({"data": {"node": {"title": "Crash", "body": TASK}}}));
                }
                if query.contains("node(id: $id) { ... on PullRequest { body }") {
                    return Ok(json!({"data": {"node": {"body": TASK}}}));
                }
                if query.contains("updateIssue(") {
                    let v = &body["variables"];
                    if v["title"].is_null() {
                        assert_eq!(v["body"], "It **crashes**\n\n- [x] look");
                        return Err("no".into());
                    }
                    assert_eq!((&v["title"], &v["body"]), (&json!("Boom"), &json!("Why")));
                    return Err("no".into());
                }
                if query.contains("AssigneesToAssignable")
                    || query.contains("AssigneesFromAssignable")
                {
                    return Err(format!("{} {}", body["variables"]["users"][0], "refused"));
                }
                if query.contains("assignableUsers") {
                    return Ok(
                        json!({"data": {"repository": {"assignableUsers": {"nodes": [
                        {"id": "U_cat", "login": "cat"}]}}}}),
                    );
                }
                if query.contains("addReaction") {
                    return Ok(json!({"data": {}}));
                }
                if query.contains("addComment") {
                    assert_eq!(body["variables"]["pull"], "I_7");
                    return Ok(json!({"data": {"addComment": {"commentEdge": {"node": {
                        "__typename": "IssueComment", "id": "IC_2",
                        "createdAt": "2026-12-03T00:00:00Z", "author": {"login": "me"},
                        "body": body["variables"]["body"], "url": "c2"}}}}}));
                }
                let Some(q) = body["variables"]["q"].as_str() else {
                    return Ok(
                        json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": []}}}),
                    );
                };
                record.lock().unwrap().push(q.to_owned());
                let node = |n: u64, title: &str, state: &str| {
                    json!({"number": n, "title": title, "url": format!("u{n}"), "state": state,
                        "updatedAt": "t", "author": {"login": "ann"},
                        "labels": {"nodes": [{"name": "bug"}]}, "comments": {"totalCount": 1}})
                };
                Ok(
                    json!({"data": {"search": {"nodes": if q.contains("is:issue") {
                        vec![node(7, "Crash", "OPEN")]
                    } else if q.contains("is:closed") {
                        vec![node(2, "Old", "MERGED")]
                    } else {
                        vec![node(5, "New", "OPEN"), node(6, "Newer", "OPEN")]
                    }}}}),
                )
            })))
        })))
    });

    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let settle = |vcx: &mut VisualTestContext| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        vcx.run_until_parked();
    };
    let shown = |vcx: &mut VisualTestContext| -> (ListTab, Vec<u64>, bool) {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let items = list
                .search
                .as_ref()
                .map(|s| &s.items[..])
                .unwrap_or_default();
            (
                list.tab,
                items.iter().map(|i| i.number).collect(),
                list.search.as_ref().is_some_and(|s| s.searching),
            )
        })
    };

    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
    assert_eq!(shown(vcx), (ListTab::Yours, vec![], false));

    // All pull requests, open ones first.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.set_list_tab(ListTab::Pulls, window, cx)));
    assert!(shown(vcx).2, "searching");
    settle(vcx);
    assert_eq!(shown(vcx), (ListTab::Pulls, vec![5, 6], false));

    // The closed filter, and a search typed in the box, go to GitHub.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.set_list_open(Open::Closed, window, cx)));
    settle(vcx);
    assert_eq!(shown(vcx).1, [2]);
    vcx.update(|window, cx| {
        let input = ws
            .read(cx)
            .pull_list
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .input
            .clone();
        input.update(cx, |input, cx| input.focus(window, cx));
    });
    vcx.simulate_input("label:bug");
    settle(vcx);

    // Issues are another list, and show the same box.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.set_list_tab(ListTab::Issues, window, cx)));
    assert_eq!(
        shown(vcx).1,
        Vec::<u64>::new(),
        "the pull requests are gone at once"
    );
    settle(vcx);
    assert_eq!(shown(vcx), (ListTab::Issues, vec![7], false));

    let queries = sent.lock().unwrap().clone();
    assert_eq!(
        queries,
        [
            "repo:o/n is:pr is:open sort:updated-desc",
            "repo:o/n is:pr is:closed sort:updated-desc",
            "repo:o/n is:pr is:closed label:bug sort:updated-desc",
            "repo:o/n is:issue is:closed label:bug sort:updated-desc",
        ]
    );

    // An issue is read in the panel, with its comments, and commented on there.
    let issue = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let shown = ws.read(cx).pull_list.as_ref().unwrap().issue.as_ref()?;
            let issue = shown.issue.as_ref()?;
            let comments: Vec<String> = issue
                .comments
                .iter()
                .filter_map(|c| match &c.event {
                    Event::Comment { body, .. } => Some(body.clone()),
                    _ => None,
                })
                .collect();
            Some((issue.title.clone(), comments, shown.error.clone()))
        })
    };
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    assert!(vcx.update(|_, cx| {
        ws.read(cx)
            .pull_list
            .as_ref()
            .unwrap()
            .issue
            .as_ref()
            .unwrap()
            .loading
    }));
    vcx.run_until_parked();
    assert_eq!(
        issue(vcx),
        Some(("Crash".into(), vec!["Same here".into()], None))
    );
    vcx.update(|window, cx| {
        let reply = ws
            .read(cx)
            .pull_list
            .as_ref()
            .unwrap()
            .issue
            .as_ref()
            .unwrap()
            .reply
            .clone();
        reply.update(cx, |state, cx| state.set_value("Fixed in #8", window, cx));
        ws.update(cx, |ws, cx| ws.post_issue_comment(window, cx));
    });
    vcx.run_until_parked();
    assert_eq!(
        issue(vcx),
        Some((
            "Crash".into(),
            vec!["Same here".into(), "Fixed in #8".into()],
            None
        ))
    );
    let emptied = vcx.update(|_, cx| {
        let shown = ws
            .read(cx)
            .pull_list
            .as_ref()
            .unwrap()
            .issue
            .as_ref()
            .unwrap();
        shown.reply.read(cx).value().is_empty()
    });
    assert!(emptied, "the box is emptied once posted");
    let comments = vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        list.search.as_ref().unwrap().items[0].comments
    });
    assert_eq!(comments, 2, "the row counts the posted comment");

    // A read of the issue racing a post (the read here is from before it) neither loses the
    // comment nor shows it twice.
    for read_first in [true, false] {
        vcx.update(|window, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let reply = list.issue.as_ref().unwrap().reply.clone();
            reply.update(cx, |state, cx| state.set_value("Again", window, cx));
            ws.update(cx, |ws, cx| {
                if read_first {
                    ws.read_issue(cx);
                }
                ws.post_issue_comment(window, cx);
                if !read_first {
                    ws.read_issue(cx);
                }
            });
        });
        vcx.run_until_parked();
        assert_eq!(
            issue(vcx).unwrap().1,
            ["Same here", "Again"],
            "read first: {read_first}"
        );
        let comments = vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            list.search.as_ref().unwrap().items[0].comments
        });
        assert_eq!(comments, 2);
    }

    // A comment posted while the issue was left is not kept to be posted again.
    vcx.update(|window, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        let reply = list.issue.as_ref().unwrap().reply.clone();
        reply.update(cx, |state, cx| state.set_value("Bye", window, cx));
        ws.update(cx, |ws, cx| {
            ws.post_issue_comment(window, cx);
            ws.close_issue(window, cx);
        });
    });
    assert!(vcx.update(|_, cx| !ws.read(cx).issue_drafts.is_empty()));
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| ws.read(cx).issue_drafts.is_empty()));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    vcx.run_until_parked();

    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        vcx.run_until_parked();
        let bounds = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector}"));
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    // Closing, reopening, and labeling change it on GitHub and read it again.
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let shown = ws
                .read(cx)
                .pull_list
                .as_ref()
                .unwrap()
                .issue
                .as_ref()
                .unwrap();
            let issue = shown.issue.as_ref().unwrap();
            (issue.state.clone(), issue.labels.clone())
        })
    };
    assert_eq!(state(vcx), ("open".into(), vec!["bug".into()]));
    click(vcx, "issue-state");
    click(vcx, "issue-not-planned");
    assert_eq!(state(vcx).0, "closed");
    let row = vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        let item = &list.search.as_ref().unwrap().items[0];
        (item.number, item.state.clone(), item.comments)
    });
    assert_eq!(
        row,
        (7, "closed".into(), 1),
        "the search row follows the issue as read again"
    );
    click(vcx, "issue-state");
    assert_eq!(state(vcx).0, "open");
    // Those it has are not offered, and the box over the others narrows them.
    click(vcx, "add-label");
    assert!(vcx.debug_bounds("pick-L1").is_none());
    assert!(vcx.debug_bounds("picked-L1").is_some(), "it stays, marked");
    vcx.simulate_input("x");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("pick-L2").is_none());
    vcx.simulate_keystrokes("enter");
    assert_eq!(state(vcx).1, ["bug"], "none matches");
    vcx.simulate_keystrokes("backspace");
    vcx.simulate_input("U");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(state(vcx).1, ["bug", "ui"], "enter adds the first left");
    click(vcx, "remove-label-L1");
    assert_eq!(state(vcx).1, ["ui"], "removed");
    assert!(vcx.debug_bounds("pick-L1").is_some(), "the list stays open");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("pick-L1").is_none(), "until escape");

    // The description is reacted to and quoted as a comment is.
    let quoted = vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.react_to_issue_comment("I_7", "heart", window, cx);
            ws.quote_in_issue("It **crashes**", window, cx);
        });
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        let reply = list.issue.as_ref().unwrap().reply.clone();
        let quoted = reply.read(cx).value().to_string();
        reply.update(cx, |state, cx| state.set_value("", window, cx));
        quoted
    });
    assert_eq!(quoted, "> It **crashes**\n\n");
    vcx.run_until_parked();
    let reactions = vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        let shown = list.issue.as_ref().unwrap();
        let reactions = &shown.issue.as_ref().unwrap().reactions;
        (
            reactions
                .iter()
                .map(|r| r.content.clone())
                .collect::<Vec<_>>(),
            shown.comment_error.clone(),
        )
    });
    assert_eq!(reactions, (vec!["heart".to_owned()], None));

    // The title and description are edited in boxes, which a refusal leaves as they were,
    // and which are kept for the issue.
    let boxes = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            list.issue.as_ref().unwrap().texts.clone()
        })
    };
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.edit_issue(window, cx)));
    let (title, description) = boxes(vcx).expect("the boxes");
    assert!(!vcx.update(|_, cx| ws.read(cx).has_unsaved(cx)));
    vcx.update(|window, cx| {
        title.update(cx, |state, cx| state.set_value("Boom", window, cx));
        description.update(cx, |state, cx| state.set_value("Why", window, cx));
        ws.update(cx, |ws, cx| ws.save_issue_texts(window, cx));
    });
    vcx.run_until_parked();
    let error = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            list.issue.as_ref().unwrap().error.clone()
        })
    };
    assert_eq!(error(vcx).as_deref(), Some("not changed: no"));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_issue(window, cx)));
    assert!(vcx.update(|_, cx| ws.read(cx).has_unsaved(cx)));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    vcx.run_until_parked();
    let (title, _) = boxes(vcx).expect("given back");
    assert_eq!(
        vcx.update(|_, cx| title.read(cx).value().to_string()),
        "Boom"
    );
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.cancel_issue_edit(cx)));
    assert!(boxes(vcx).is_none());
    assert!(!vcx.update(|_, cx| ws.read(cx).has_unsaved(cx)));

    // A task ticked shows so at once, and is not once GitHub refused.
    let body = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let shown = list.issue.as_ref().unwrap();
            shown.issue.as_ref().unwrap().body.clone()
        })
    };
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.tick_issue_task(0, true, cx)));
    assert_eq!(body(vcx), TASK.replace("[ ]", "[x]"));
    vcx.run_until_parked();
    assert_eq!(body(vcx), TASK);
    assert_eq!(error(vcx).as_deref(), Some("could not change the task: no"));

    // Assignees are taken off and added.
    click(vcx, "unassign-U_bob");
    assert_eq!(
        error(vcx).as_deref(),
        Some("could not change the assignees: \"U_bob\" refused")
    );
    click(vcx, "add-assignee");
    click(vcx, "pick-U_cat");
    assert_eq!(
        error(vcx).as_deref(),
        Some("could not change the assignees: \"U_cat\" refused")
    );

    // The issue moves to a tab with what is written, and is acted on there.
    let tab = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let view = ws.active_view().unwrap();
            let shown = ws.issue_tabs.values().next();
            let listed = ws.pull_list.as_ref().unwrap().issue.as_ref();
            assert!(listed.is_none(), "not in the panel too");
            let typed = shown.map(|s| {
                let error = s.error.clone();
                (s.reply.read(cx).value().to_string(), error)
            });
            (view.title(cx), ws.shown(), typed)
        })
    };
    let typed = vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        list.issue.as_ref().unwrap().reply.clone()
    });
    vcx.update(|window, cx| typed.update(cx, |state, cx| state.set_value("Half", window, cx)));
    click(vcx, "issue-open-tab");
    let (title, view, shown_there) = tab(vcx);
    assert_eq!(title, "#7 Crash");
    let refused = Some("could not change the assignees: \"U_cat\" refused".to_owned());
    assert_eq!(shown_there, Some(("Half".into(), refused)));
    // Who it is assigned to is beside what it says with room for both, else over it.
    for (width, beside) in [(1000., false), (1900., true)] {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(800.)));
        vcx.run_until_parked();
        let assigned = vcx.debug_bounds("unassign-U_bob").unwrap();
        let aside = vcx.debug_bounds("issue-aside");
        assert_eq!(aside.is_some(), beside, "{width}");
        assert!(aside.is_none_or(|aside| aside.contains(&assigned.center())));
    }
    click(vcx, "unassign-U_bob");
    let refused = Some("could not change the assignees: \"U_bob\" refused".to_owned());
    assert_eq!(tab(vcx).2, Some(("Half".into(), refused)));
    // Opening it from the list shows its tab; closing the tab keeps what is written, and
    // reopening gives it back.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    assert_eq!(tab(vcx).1, view);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close(view.unwrap(), window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| ws.read(cx).issue_tabs.is_empty()));
    assert!(vcx.update(|_, cx| ws.read(cx).has_unsaved(cx)));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.reopen_closed(window, cx)));
    let (title, view, shown_there) = tab(vcx);
    assert_eq!(title, "#7 Crash");
    assert_eq!(shown_there, Some(("Half".into(), None)));
    vcx.update(|window, cx| {
        let shown = ws.read(cx).issue_tabs.values().next().unwrap();
        let reply = shown.reply.clone();
        reply.update(cx, |state, cx| state.set_value("", window, cx));
        ws.update(cx, |ws, cx| ws.close(view.unwrap(), window, cx))
    })
    .unwrap();
    vcx.run_until_parked();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    vcx.run_until_parked();

    // A comment written and not posted counts as unsaved, and is kept for the issue.
    let reply = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            list.issue.as_ref().unwrap().reply.clone()
        })
    };
    let unsaved = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).has_unsaved(cx));
    assert!(!unsaved(vcx));
    let typed = reply(vcx);
    vcx.update(|window, cx| typed.update(cx, |state, cx| state.set_value("Draft", window, cx)));
    assert!(unsaved(vcx), "the box holds a comment");

    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_issue(window, cx)));
    assert!(unsaved(vcx), "kept after going back to the list");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_issue(7, window, cx)));
    vcx.run_until_parked();
    let restored = reply(vcx);
    assert_eq!(
        vcx.update(|_, cx| restored.read(cx).value().to_string()),
        "Draft"
    );
    vcx.update(|window, cx| restored.update(cx, |state, cx| state.set_value("", window, cx)));
    assert!(!unsaved(vcx), "emptied");

    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_issue(window, cx)));
    assert!(!unsaved(vcx));
    assert_eq!(
        shown(vcx),
        (ListTab::Issues, vec![7], false),
        "back to the list"
    );
    let focused = vcx.update(|window, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        let input = list.search.as_ref().unwrap().input.clone();
        input.read(cx).focus_handle(cx).is_focused(window)
    });
    assert!(focused, "the search box takes the focus");

    // Down goes from the box to the results; enter opens one, escape goes back.
    vcx.simulate_keystrokes("down");
    let keyed = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            (
                list.focus_handle().is_focused(window),
                list.cursor.map(|at| list.rows()[at]),
                list.issue.as_ref().map(|i| i.number),
            )
        })
    };
    assert_eq!(keyed(vcx), (true, Some(Listed::Issue(7)), None));
    vcx.simulate_keystrokes("enter");
    assert_eq!(keyed(vcx).2, Some(7));
    vcx.simulate_keystrokes("escape");
    assert_eq!(keyed(vcx).2, None);
    vcx.simulate_keystrokes("down");
    assert!(keyed(vcx).0);
    vcx.simulate_keystrokes("up");
    let focused = vcx.update(|window, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        let input = list.search.as_ref().unwrap().input.clone();
        input.read(cx).focus_handle(cx).is_focused(window)
    });
    assert!(focused, "up from the first result goes back to the box");

    // The issues key closes the list open on issues, and the list opens on the tab shown last.
    vcx.dispatch_action(detente_gui::ListIssues);
    assert!(vcx.update(|_, cx| ws.read(cx).pull_list.is_none()));
    vcx.dispatch_action(detente_gui::ListPulls);
    settle(vcx);
    assert_eq!(shown(vcx), (ListTab::Issues, vec![7], false));
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.set_list_tab(ListTab::Yours, window, cx)));
    vcx.dispatch_action(detente_gui::ListIssues);
    settle(vcx);
    assert_eq!(
        shown(vcx),
        (ListTab::Issues, vec![7], false),
        "the key shows issues"
    );

    // Refresh searches the shown tab again.
    let before = sent.lock().unwrap().len();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.refresh_list(window, cx)))
        .unwrap();
    settle(vcx);
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), before + 1);
    assert!(sent.last().unwrap().contains("is:issue"));
}

#[gpui::test]
fn review_requests_of_every_repository_open_from_a_known_folder(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let repo = |name: &str| {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q", "-b", "main"]);
        std::fs::write(d.join("a.rs"), "one\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        let url = format!("https://github.com/{name}.git");
        git(d, &["remote", "add", "origin", &url]);
        dir
    };
    let (here, tool) = (repo("o/n"), repo("them/tool"));
    let request = |number: u64, owner: &str, name: &str| {
        json!({"number": number, "title": format!("Fix {name}"), "url": format!("u{number}"),
            "state": "OPEN", "author": {"login": "ann"},
            "repository": {"name": name, "owner": {"login": owner}}})
    };
    let requests = [request(3, "them", "tool"), request(4, "who", "else")];
    let searched = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = searched.clone();
    let folder = tool.path().to_path_buf();
    let clones = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        let mut settings = detente_gui::settings::settings(cx).clone();
        settings.clone.dir = clones.path().display().to_string();
        detente_gui::settings::set(settings, cx);
        cx.set_global(Recent(None));
        cx.set_global(detente_gui::start::RecentFolders {
            file: None,
            folders: vec![folder],
        });
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (record, requests) = (record.clone(), requests.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                if let Some(q) = body["variables"]["q0"].as_str() {
                    record.lock().unwrap().push(q.to_owned());
                    let mut found = requests.clone();
                    // Of those reviewed, the second was pushed to since.
                    if q.contains("reviewed-by") {
                        for (pull, commit) in found.iter_mut().zip(["h1", "h0"]) {
                            pull["headRefOid"] = json!("h1");
                            pull["viewerLatestReview"] =
                                json!({"state": "APPROVED", "commit": {"oid": commit}});
                        }
                    }
                    return Ok(json!({"data": {"s0": {"issueCount": 2, "nodes": found}}}));
                }
                if body["variables"]["requested"].is_string() {
                    return Ok(
                        json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": []}}}),
                    );
                }
                Err("offline".into())
            })))
        })));
    });
    run(
        cx,
        Command::Open {
            repo: here.path().to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();

    let tab = vcx.debug_bounds("tab-for-you").expect("the tab");
    vcx.simulate_click(tab.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let rows = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            (list.tab, list.rows(), list.for_you.total)
        })
    };
    let both = vec![Listed::Request(0), Listed::Request(1)];
    assert!(rows(vcx) == (ListTab::ForYou, both.clone(), 2));
    assert_eq!(
        searched.lock().unwrap().as_slice(),
        ["is:pr is:open review-requested:@me archived:false sort:updated-desc"]
    );

    // Those assigned to the viewer, or mentioning them, list there too, and those they reviewed.
    let reviewed = "reviewed-by:@me -author:@me -review-requested:@me";
    let places = |vcx: &mut VisualTestContext| {
        [
            "concern-review",
            "concern-reviewed",
            "concern-opened",
            "concern-mentioned",
            "show-inbox",
        ]
        .map(|id| vcx.debug_bounds(id).expect("a choice"))
    };
    let placed = places(vcx);
    for (button, qualifiers, first) in [
        ("concern-opened", "author:@me", "#3 Fix tool"),
        ("concern-reviewed", reviewed, "#4 Fix else"),
        ("concern-assigned", "assignee:@me", "#3 Fix tool"),
        ("concern-mentioned", "mentions:@me", "#3 Fix tool"),
        ("concern-review", "review-requested:@me", "#3 Fix tool"),
    ] {
        let button = vcx.debug_bounds(button).expect("the button");
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
        let last = searched.lock().unwrap().last().cloned();
        let query = format!("is:pr is:open {qualifiers} archived:false sort:updated-desc");
        assert_eq!(last, Some(query));
        assert!(rows(vcx) == (ListTab::ForYou, both.clone(), 2));
        assert_eq!(places(vcx), placed, "choosing one moved a button");
        // Those pushed to since the review come first, and say so.
        let pushed = ["pushed-3", "pushed-4"].map(|chip| vcx.debug_bounds(chip).is_some());
        assert_eq!(pushed, [false, qualifiers == reviewed]);
        let at_first = vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                ws.list_move(1, window, cx);
                ws.pull_list.as_ref().unwrap().row_at_keys()
            })
        });
        assert_eq!(at_first.as_deref(), Some(first));
    }

    // With no folder of its repository, it says so and offers its page.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_request(1, window, cx)));
    vcx.run_until_parked();
    let unfound = vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        let unfound = list.for_you.unfound.clone();
        unfound.map(|unfound| (unfound.repository.to_string(), unfound.item.url))
    });
    assert_eq!(unfound, Some(("who/else".into(), "u4".into())));
    let page = vcx.debug_bounds("open-unfound").expect("the button");
    vcx.simulate_click(page.center(), gpui::Modifiers::none());
    assert_eq!(vcx.opened_url().as_deref(), Some("u4"));

    // Clone opens it from where the settings keep clones, here one made meanwhile.
    let to = clones.path().join("who/else");
    std::fs::create_dir_all(&to).unwrap();
    let clone = |vcx: &mut VisualTestContext| {
        let button = vcx.debug_bounds("clone-unfound").expect("the button");
        vcx.simulate_click(button.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    std::fs::write(to.join("mine"), "").unwrap();
    clone(vcx);
    let error = vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        list.for_you.unfound.as_ref().expect("shown").error.clone()
    });
    let error = error.expect("a folder in the way is left alone");
    assert!(error.contains("not a clone of it"), "{error}");
    git(&to, &["init", "-q", "-b", "main"]);
    git(
        &to,
        &["remote", "add", "origin", "https://github.com/who/else"],
    );
    clone(vcx);
    let (unfound, root) = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        let view = ws.active_view().and_then(|v| v.diff().cloned());
        let view = view.expect("a diff").read(cx);
        let list = ws.pull_list.as_ref().unwrap();
        (
            list.for_you.unfound.is_some(),
            view.repo().root().to_path_buf(),
        )
    });
    assert!(!unfound);
    assert_eq!(root, to.canonicalize().unwrap());

    // One of a folder shown lately opens from it.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_request(0, window, cx)));
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| {
        let view = ws.read(cx).active_view().and_then(|v| v.diff().cloned());
        let view = view.expect("a diff").read(cx);
        let pull = view.pull.as_ref().expect("a pull request");
        (
            view.repo().root().file_name().map(|n| n.to_owned()),
            pull.repository.to_string(),
            pull.number,
        )
    });
    assert_eq!(
        shown,
        (
            tool.path().file_name().map(|n| n.to_owned()),
            "them/tool".into(),
            3
        )
    );

    // Listing again moves to that work tree and stays on the tab.
    let before = searched.lock().unwrap().len();
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.refresh_list(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    assert!(rows(vcx) == (ListTab::ForYou, both, 2));
    let listed = vcx.update(|_, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        list.repository.as_ref().map(|r| r.to_string())
    });
    assert_eq!(listed.as_deref(), Some("them/tool"));
    assert_eq!(searched.lock().unwrap().len(), before + 1, "read again");
}

#[gpui::test]
fn for_you_searches_every_repository_and_keeps_searches(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    let origin = "https://github.com/o/n.git";
    git(d, &["remote", "add", "origin", origin]);
    let config = d.join("config.toml");
    std::fs::write(&config, "[github]\n# mine\nread_ahead = false\n").unwrap();
    let sent = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = sent.clone();
    cx.update(|cx| {
        detente_gui::settings::load(config.clone(), cx);
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let record = record.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let Some(q) = body["variables"]["q0"].as_str() else {
                    return Ok(
                        json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": []}}}),
                    );
                };
                record.lock().unwrap().push(q.to_owned());
                let numbers = match q {
                    _ if q.contains("broken") => return Err("offline".into()),
                    _ if q.contains("nothing") => vec![],
                    _ if q.contains("crash") => vec![7],
                    _ => vec![3, 4],
                };
                let nodes: Vec<Value> = (numbers.into_iter())
                    .map(|n| {
                        json!({"number": n, "title": "Fix", "url": "u", "state": "OPEN",
                            "repository": {"name": "tool", "owner": {"login": "acme"}}})
                    })
                    .collect();
                let found = json!({"issueCount": nodes.len(), "nodes": nodes});
                Ok(json!({"data": {"s0": found}}))
            })))
        })));
    });
    let open = Command::Open {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let click = |vcx: &mut VisualTestContext, id: &'static str| {
        let bounds = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let settle = |vcx: &mut VisualTestContext| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        vcx.run_until_parked();
    };
    // The search listed, the numbers it found, and whether it is still read.
    let listed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let numbers: Vec<u64> = (list.for_you.requests.iter())
                .map(|(_, item)| item.number)
                .collect();
            (list.for_you.search.clone(), numbers, list.for_you.loading)
        })
    };
    let kept = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| detente_gui::settings::settings(cx).github.searches)
    };
    let searched = |text: &str| format!("is:pr is:open {text} archived:false sort:updated-desc");
    let last = || sent.lock().unwrap().last().cloned().unwrap();
    let count = || sent.lock().unwrap().len();

    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
    click(vcx, "tab-for-you");
    assert_eq!(listed(vcx), (String::new(), vec![3, 4], false));
    assert!(vcx.debug_bounds("keep-search").is_none(), "nothing to keep");

    // Up from the first row goes to the box. What is typed is searched for once typing pauses.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.focus_pull_list(window, cx)));
    vcx.simulate_keystrokes("down up");
    let before = count();
    vcx.simulate_input("crash");
    assert_eq!(listed(vcx), ("crash".into(), vec![3, 4], true));
    settle(vcx);
    assert_eq!(listed(vcx), ("crash".into(), vec![7], false));
    assert_eq!((count(), last()), (before + 1, searched("crash")));
    vcx.simulate_keystrokes("down");
    let at_keys = vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().unwrap().row_at_keys());
    assert_eq!(at_keys.as_deref(), Some("#7 Fix"));

    // What it finds asks for no review.
    vcx.dispatch_action(detente_gui::NextReview);
    vcx.run_until_parked();
    let notice = ws.read_with(vcx, |ws, _| ws.notice.clone());
    let none = "no other pull request asks for your review";
    assert_eq!(notice.as_deref(), Some(none));

    // The star keeps it in the settings file, beside the choices, one of which ends the search.
    click(vcx, "keep-search");
    assert_eq!(kept(vcx), ["crash"]);
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(
        text.contains("# mine\n") && text.contains("searches = [\"crash\"]"),
        "{text}"
    );
    assert_eq!(listed(vcx).1, [7], "still listed");
    click(vcx, "concern-review");
    assert_eq!(listed(vcx), (String::new(), vec![3, 4], false));
    assert_eq!(last(), searched("review-requested:@me"));
    assert!(
        vcx.debug_bounds("keep-search").is_none(),
        "the box is empty"
    );
    click(vcx, "kept-search-0");
    assert_eq!(listed(vcx), ("crash".into(), vec![7], false));
    settle(vcx);
    assert_eq!(last(), searched("crash"));
    vcx.dispatch_action(detente_gui::KeepSearch);
    vcx.run_until_parked();
    assert!(kept(vcx).is_empty());
    assert!(vcx.debug_bounds("kept-search-0").is_none());

    // One that failed lists nothing, and enter tries it again. An empty box ends the search.
    click(vcx, "for-you-typed");
    vcx.simulate_keystrokes("secondary-a");
    vcx.simulate_input("broken");
    settle(vcx);
    assert_eq!(listed(vcx), ("broken".into(), vec![], false));
    let before = count();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!((count(), last()), (before + 1, searched("broken")));
    vcx.simulate_keystrokes("secondary-a backspace");
    settle(vcx);
    assert_eq!(listed(vcx), (String::new(), vec![3, 4], false));

    // A choice or the inbox taken before the pause is over drops what was typed.
    for (choice, asked) in [
        ("concern-mentioned", searched("mentions:@me")),
        ("show-inbox", searched("mentions:@me")),
    ] {
        click(vcx, "for-you-typed");
        vcx.simulate_input("nothing");
        click(vcx, choice);
        settle(vcx);
        assert_eq!((listed(vcx).0, last()), (String::new(), asked));
    }
    click(vcx, "concern-mentioned");
    assert_eq!(listed(vcx), (String::new(), vec![3, 4], false));
}

#[gpui::test]
fn the_inbox_lists_notifications_and_takes_them_out(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let url = "https://github.com/o/n.git";
    git(d, &["remote", "add", "origin", url]);
    let row = |id: &str, kind: &str, rest: &str| {
        let name = if id == "9" { "other" } else { "n" };
        json!({"id": id, "reason": "subscribed", "updated_at": "2026-01-02T00:00:00Z",
            "unread": true, "repository": {"name": name, "owner": {"login": "o"}},
            "subject": {"title": format!("About {rest}"), "type": kind,
                "url": format!("https://api.github.com/repos/o/n/{rest}")}})
    };
    let rows = json!([
        row("1", "Release", "releases/5"),
        row("9", "Issue", "issues/1"),
        row("2", "Issue", "issues/8"),
        row("3", "Issue", "issues/9"),
    ]);
    let told = Arc::new(Mutex::new(Vec::<(RestMethod, String)>::new()));
    let refuses = Arc::new(Mutex::new(false));
    let (record, refused) = (told.clone(), refuses.clone());
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (rows, record, refused) = (rows.clone(), record.clone(), refused.clone());
            let client = Client::new(Box::new(|_: Value| Err("offline".into())));
            Ok(client.with_rest(Box::new(move |method, path| {
                if method == RestMethod::Get {
                    return match path.starts_with("/notifications") {
                        true => Ok(rows.to_string().into_bytes()),
                        false => Err(format!("404: {path}")),
                    };
                }
                record.lock().unwrap().push((method, path.to_owned()));
                match *refused.lock().unwrap() {
                    true => Err("no connection".into()),
                    false => Ok(Vec::new()),
                }
            })))
        })));
    });
    let command = Command::Open {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, command).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let bounds = vcx.debug_bounds(name).expect(name);
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let ids = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let ids: Vec<_> = list.inbox.notices.iter().map(|n| n.id.clone()).collect();
            (ids, list.rows().len(), list.inbox.error.clone())
        })
    };
    click(vcx, "tab-for-you");
    click(vcx, "show-inbox");
    // Those of a repository are together.
    let listed = |of: &[&str]| of.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    assert_eq!(ids(vcx), (listed(&["1", "2", "3", "9"]), 4, None));
    // It has the keys, at the first one.
    let cursor = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().unwrap().cursor)
    };
    assert_eq!(cursor(vcx), Some(0));
    vcx.simulate_keystrokes("down down");
    assert_eq!(cursor(vcx), Some(2));
    assert!(vcx.debug_bounds("finish-group-0").is_some());
    assert!(vcx.debug_bounds("finish-group-3").is_none(), "one alone");

    // What the app has no tab for opens in the browser, and is read.
    assert!(vcx.debug_bounds("unread-0").is_some());
    click(vcx, "notice-0");
    let page = "https://github.com/o/n/releases";
    assert_eq!(vcx.opened_url().as_deref(), Some(page));
    assert!(vcx.debug_bounds("unread-0").is_none(), "read");
    assert!(vcx.debug_bounds("unread-1").is_some());
    assert_eq!(cursor(vcx), Some(0), "the keys are at it");
    let thread = |id: &str| format!("/notifications/threads/{id}");
    let sent = |told: &Mutex<Vec<_>>| std::mem::take(&mut *told.lock().unwrap());
    assert_eq!(sent(&told), [(RestMethod::Patch, thread("1"))]);

    // Done takes one out, and does not open it.
    click(vcx, "finish-notice-1");
    assert_eq!(ids(vcx), (listed(&["1", "3", "9"]), 3, None));
    assert_eq!(sent(&told), [(RestMethod::Delete, thread("2"))]);

    // One GitHub keeps is back, with why, and so are the others of its repository.
    *refuses.lock().unwrap() = true;
    let error = Some("no connection".to_owned());
    click(vcx, "finish-notice-1");
    assert_eq!(ids(vcx), (listed(&["1", "3", "9"]), 3, error.clone()));
    sent(&told);
    click(vcx, "finish-group-0");
    assert_eq!(ids(vcx), (listed(&["1", "3", "9"]), 3, error));
    assert_eq!(sent(&told), [(RestMethod::Delete, thread("1"))]);
    *refuses.lock().unwrap() = false;

    // One of a repository that is in no folder here is offered to be cloned.
    click(vcx, "notice-2");
    let notice = vcx.update(|_, cx| ws.read(cx).notice.clone());
    let notice = notice.unwrap_or_default();
    assert!(notice.contains("o/other is in no folder"), "{notice}");

    // Listing again reads them again, but for one taken out that GitHub still lists.
    let refresh = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.refresh_list(window, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    refresh(vcx);
    assert_eq!(ids(vcx), (listed(&["1", "3", "9"]), 3, None));

    // With the keys: the one they are at. They stay at it when it is back, and where it was.
    *refuses.lock().unwrap() = true;
    vcx.simulate_keystrokes("down down down up e");
    vcx.run_until_parked();
    let error = Some("no connection".to_owned());
    assert_eq!(ids(vcx), (listed(&["1", "3", "9"]), 3, error));
    assert_eq!(cursor(vcx), Some(1));
    *refuses.lock().unwrap() = false;
    vcx.simulate_keystrokes("down e");
    vcx.run_until_parked();
    assert_eq!(ids(vcx), (listed(&["1", "3"]), 2, None));
    assert_eq!(cursor(vcx), Some(1));

    // All of a repository, one after the other.
    sent(&told);
    click(vcx, "finish-group-0");
    assert_eq!(ids(vcx), (Vec::new(), 0, None));
    assert_eq!(cursor(vcx), None);
    let deleted = |id: &str| (RestMethod::Delete, thread(id));
    assert_eq!(sent(&told), [deleted("1"), deleted("3")]);
    refresh(vcx);
    assert_eq!(ids(vcx), (Vec::new(), 0, None));
    click(vcx, "concern-review");
    let shown = vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().unwrap().inbox.shown);
    assert!(!shown);
    assert_eq!(ids(vcx).1, 0);
}

#[gpui::test]
fn changed_pull_requests_are_marked_and_searches_filtered(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    let commit = git(d, &["rev-parse", "HEAD"]);
    // #5 was viewed before it changed, #6 after.
    let state = tempfile::tempdir().unwrap();
    let recent = state.path().join("recent.json");
    let viewed = |number: u64, at: u64| {
        json!({"repository": "O/N", "number": number, "title": "T", "author": null,
            "draft": false, "url": "u", "viewed_at": at})
    };
    let file = json!([viewed(5, 1), viewed(6, 4_000_000_000)]).to_string();
    std::fs::write(&recent, file).unwrap();
    let searched = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = searched.clone();
    cx.update(|cx| {
        cx.set_global(Recent(Some(recent.clone())));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (record, commit) = (record.clone(), commit.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if let Some(q) = body["variables"]["q"].as_str() {
                    record.lock().unwrap().push(q.to_owned());
                    let item = |number: u64| {
                        json!({"number": number, "title": "T", "url": "u", "state": "OPEN",
                            "updatedAt": "2026-12-01T00:00:00Z"})
                    };
                    return Ok(json!({"data": {"search": {"nodes": [item(5), item(6), item(7)]}}}));
                }
                if let Some(number) = body["variables"]["number"].as_u64() {
                    return Ok(json!({"data": {"repository": {"pullRequest": {
                        "id": "PR", "number": number, "title": "T", "body": "", "url": "u",
                        "state": "OPEN", "isDraft": false, "author": null,
                        "baseRefName": "main", "headRefName": "fix", "baseRefOid": commit,
                        "headRefOid": commit, "additions": 0, "deletions": 0,
                        "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
                    }}}}));
                }
                if query.contains("labels(first: 100") {
                    return Ok(json!({"data": {"repository": {"labels": {"nodes": [
                        {"id": "L1", "name": "good first issue"},
                        {"id": "L2", "name": "ui", "color": "d73a4a"}]}}}}));
                }
                Ok(json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": []}}}))
            })))
        })));
    });
    run(
        cx,
        Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    )
    .unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    let settle = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        vcx.run_until_parked();
    };
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    settle(vcx);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.set_list_tab(ListTab::Pulls, window, cx)));
    settle(vcx);
    assert!(vcx.debug_bounds("unseen-5").is_some(), "changed since");
    assert!(vcx.debug_bounds("unseen-6").is_none(), "viewed since");
    assert!(vcx.debug_bounds("unseen-7").is_none(), "never viewed");

    let typed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let input = list.search.as_ref().unwrap().input.clone();
            input.read(cx).value().to_string()
        })
    };
    let click = |vcx: &mut VisualTestContext, id: &'static str| {
        let at = vcx.debug_bounds(id).expect(id);
        vcx.simulate_click(at.center(), gpui::Modifiers::none());
        settle(vcx);
    };
    let sent = || searched.lock().unwrap().last().cloned().unwrap();

    click(vcx, "filter-draft");
    assert_eq!(typed(vcx), "draft:true");
    assert_eq!(
        sent(),
        "repo:o/n is:pr is:open draft:true sort:updated-desc"
    );
    click(vcx, "filter-draft");
    assert_eq!(typed(vcx), "");
    click(vcx, "filter-assigned");
    assert_eq!(typed(vcx), "assignee:@me");
    click(vcx, "filter-assigned");
    assert_eq!(typed(vcx), "");

    // The labels are read once asked for, and one with spaces is quoted.
    click(vcx, "filter-label");
    click(vcx, "filter-by-label-0");
    assert_eq!(typed(vcx), "label:\"good first issue\"");
    assert_eq!(
        sent(),
        "repo:o/n is:pr is:open label:\"good first issue\" sort:updated-desc"
    );
    click(vcx, "filter-by-label-0");
    assert_eq!(typed(vcx), "");
    // Typing narrows them, and enter picks the first left.
    click(vcx, "label-typed");
    vcx.simulate_input("UI");
    settle(vcx);
    assert!(vcx.debug_bounds("filter-by-label-1").is_none());
    vcx.simulate_keystrokes("enter");
    settle(vcx);
    assert_eq!(typed(vcx), "label:\"ui\"");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.filter_search("label:\"ui\"", window, cx)));
    settle(vcx);
    assert_eq!(typed(vcx), "");

    // An order replaces the one named, and the usual one names none.
    let sort = |vcx: &mut VisualTestContext, term: &str| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.sort_search(term, window, cx)));
        settle(vcx);
    };
    assert!(vcx.debug_bounds("sort-search").is_some());
    sort(vcx, "sort:comments-desc");
    sort(vcx, "sort:created-asc");
    assert_eq!(typed(vcx), "sort:created-asc");
    assert_eq!(sent(), "repo:o/n is:pr is:open sort:created-asc");
    sort(vcx, "");
    assert_eq!(sent(), "repo:o/n is:pr is:open sort:updated-desc");

    // `author:` waits for a login, typed at its end, and replaces the one named.
    click(vcx, "filter-author");
    assert_eq!(typed(vcx), "author:");
    assert_eq!(sent(), "repo:o/n is:pr is:open sort:updated-desc");
    vcx.simulate_input("ann");
    settle(vcx);
    assert_eq!(typed(vcx), "author:ann");
    assert_eq!(
        sent(),
        "repo:o/n is:pr is:open author:ann sort:updated-desc"
    );
    click(vcx, "filter-author");
    assert_eq!(typed(vcx), "author:");

    // One opened loses its mark, also once another is in front.
    for number in [5, 7] {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_listed(number, window, cx)))
            .unwrap();
        settle(vcx);
    }
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.show_side_tab(SideTab::PullRequests, cx)));
    settle(vcx);
    assert!(
        vcx.debug_bounds("filter-author").is_some(),
        "the list shows"
    );
    assert!(vcx.debug_bounds("unseen-5").is_none(), "viewed");
}

/// A row of labels as wide as the window.
struct Labels(Vec<(String, String)>);

impl gpui::Render for Labels {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        (gpui::div().flex().w_full()).child(detente_gui::chrome::labels(self.0.clone(), cx))
    }
}

#[gpui::test]
fn labels_without_room_are_counted(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let names = ["enhancement", "priority-3", "gh-release"];
    let labels = names.map(|name| (name.to_owned(), "d73a4a".to_owned()));
    let (_, vcx) = cx.add_window_view(|_, _| Labels(labels.to_vec()));
    let mut drawn = |width: f32| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(100.)));
        vcx.run_until_parked();
        let labels = ["label-0", "label-1", "label-2"].map(|label| vcx.debug_bounds(label));
        (labels, vcx.debug_bounds("more-labels"))
    };
    let (all, more) = drawn(1000.);
    let [Some(first), Some(second), Some(third)] = all else {
        panic!("{all:?}");
    };
    assert_eq!(more, None);

    let (some, more) = drawn(f32::from(third.right()) - 4.);
    assert_eq!(some, [Some(first), Some(second), None]);
    assert!(more.unwrap().left() > second.right());

    // One is cut short, but not to next to nothing.
    let (one, more) = drawn(f32::from(first.right()) - 4.);
    let [Some(cut), None, None] = one else {
        panic!("{one:?}");
    };
    assert!(cut.right() < first.right());
    assert!(more.unwrap().right() <= first.right());
    let (none, more) = drawn(40.);
    assert_eq!(none, [None; 3]);
    assert!(more.is_some());
}

#[test]
fn an_empty_search_says_what_there_is_none_of() {
    use detente_core::github::Open;
    use detente_gui::pulls::none_found;
    assert_eq!(none_found(true, Open::Open, ""), "No open issues");
    assert_eq!(
        none_found(false, Open::Closed, " sort:created-asc "),
        "No closed pull requests"
    );
    assert_eq!(
        none_found(false, Open::All, "label:bug"),
        "No pull request matches"
    );
    assert_eq!(none_found(true, Open::Open, "x"), "No open issue matches");
}

/// A title as wide as the window.
struct Title;

impl gpui::Render for Title {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        let title = detente_gui::chrome::title_line("Fix `gh pr` with a long title", cx);
        gpui::div().flex().w_full().child(title)
    }
}

#[gpui::test]
fn a_title_with_room_has_no_tooltip(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let (_, vcx) = cx.add_window_view(|_, _| Title);
    let mut cut = |width: f32| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(100.)));
        vcx.run_until_parked();
        vcx.debug_bounds("title-cut")
    };
    assert_eq!(cut(1000.), None);
    let short = cut(100.).expect("cut short");
    assert!(short.size.width <= gpui::px(100.) && short.size.height > gpui::px(0.));
}

/// A file's name as wide as the window.
struct FileName;

impl gpui::Render for FileName {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        let name = detente_gui::chrome::file_name("refreshable_log_test.go", cx);
        gpui::div().flex().w_full().child(name)
    }
}

#[gpui::test]
fn a_file_name_cut_short_shows_whole_on_hover(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let (_, vcx) = cx.add_window_view(|_, _| FileName);
    let mut cut = |width: f32| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(100.)));
        vcx.run_until_parked();
        (
            vcx.debug_bounds("title-cut"),
            vcx.debug_bounds("file-extension"),
        )
    };
    assert_eq!(cut(1000.).0, None);
    let (line, extension) = cut(100.);
    let (line, extension) = (line.expect("cut short"), extension.expect("its extension"));
    assert!(line.size.width <= gpui::px(100.) && line.size.height > gpui::px(0.));
    assert!(extension.right() <= line.right() && extension.size.width > gpui::px(0.));
}

#[gpui::test]
fn stacked_pull_requests_are_joined_in_the_lists(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    git(
        d,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    let pull = |n: u64, head: &str, base: &str| {
        json!({"number": n, "title": format!("T{n}"), "url": format!("u{n}"), "state": "OPEN",
            "baseRefName": base, "headRefName": head, "updatedAt": "t",
            "author": {"login": "me"}, "repository": {"name": "n", "owner": {"login": "o"}}})
    };
    // main <- a (1) <- b (2) and c (3), the newest first, with 9 between them.
    let pulls = [
        pull(3, "c", "a"),
        pull(9, "x", "main"),
        pull(2, "b", "a"),
        pull(1, "a", "main"),
    ];
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let pulls = pulls.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let found = json!({"issueCount": 4, "nodes": pulls});
                Ok(match body["variables"]["requested"].is_string() {
                    true => json!({"data": {"mine": found}}),
                    false => json!({"data": {"search": found, "s0": found}}),
                })
            })))
        })));
    });
    let open = Command::Open {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
    let lines = |vcx: &mut VisualTestContext| {
        let names = [
            "stack-line-1",
            "stack-line-2",
            "stack-line-3",
            "stack-line-9",
        ];
        names.map(|name| vcx.debug_bounds(name).is_some())
    };
    let rows = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().unwrap().rows())
    };
    // Kept together, and 2, right over 1, joined to it.
    let kept = [3, 2, 1, 9].map(Listed::Pull);
    assert!(rows(vcx) == kept);
    assert_eq!(lines(vcx), [false, true, false, false]);

    // Those found stay in the order asked for, joined where they are next to each other.
    for tab in ["tab-pulls", "tab-for-you"] {
        let tab = vcx.debug_bounds(tab).expect("the tab");
        vcx.simulate_click(tab.center(), gpui::Modifiers::none());
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        vcx.run_until_parked();
        assert_eq!(rows(vcx).len(), 4);
        assert_eq!(lines(vcx), [false, true, false, false]);
    }
}

/// A repository whose remote is `name` on GitHub.
fn remote_repo(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let url = format!("https://github.com/{name}.git");
    git(d, &["remote", "add", "origin", &url]);
    dir
}

fn open_file(d: &Path) -> Command {
    Command::Open {
        repo: d.to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    }
}

/// A window on `d` with its lists shown, on a GitHub that answers what `answer` and `rest` do.
fn listing<'a>(
    d: &Path,
    cx: &'a mut TestAppContext,
    answer: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
    rest: impl Fn(RestMethod, &str) -> Result<Vec<u8>, String> + Send + Sync + 'static,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let (answer, rest) = (Arc::new(answer), Arc::new(rest));
    cx.update(|cx| {
        detente_gui::init(cx);
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (answer, rest) = (answer.clone(), rest.clone());
            let client = Client::new(Box::new(move |body: Value| answer(&body)));
            Ok(client.with_rest(Box::new(move |method, path| rest(method, path))))
        })));
    });
    run(cx, open_file(d)).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    let ws = w.workspace.clone();
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
    (ws, vcx)
}

fn press(vcx: &mut VisualTestContext, name: &'static str) {
    let bounds = vcx.debug_bounds(name).expect(name);
    vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// The lists of pull requests that ask for the viewer's review and of theirs, `mine` being the
/// latter's numbers.
fn lists(mine: &[u64]) -> Value {
    let mine: Vec<Value> = (mine.iter())
        .map(|n| json!({"number": n, "title": "T", "url": "u", "author": {"login": "me"}}))
        .collect();
    json!({"data": {"requested": {"nodes": []}, "mine": {"nodes": mine}}})
}

fn no_rest(_: RestMethod, path: &str) -> Result<Vec<u8>, String> {
    Err(format!("404: {path}"))
}

#[gpui::test]
fn a_request_opens_from_a_folder_whose_remote_has_the_old_name(cx: &mut TestAppContext) {
    let (here, old) = (remote_repo("o/n"), remote_repo("them/old"));
    let folder = old.path().to_path_buf();
    let answer = |body: &Value| {
        let vars = &body["variables"];
        if vars["q0"].is_string() {
            let request = json!({"number": 3, "title": "Fix", "url": "u3", "state": "OPEN",
                "author": {"login": "ann"},
                "repository": {"name": "tool", "owner": {"login": "them"}}});
            return Ok(json!({"data": {"s0": {"issueCount": 1, "nodes": [request]}}}));
        }
        if vars["requested"].is_string() {
            return Ok(lists(&[]));
        }
        if vars["o0"].is_string() {
            let mut now = json!({});
            for i in 0..3 {
                let part = |of: &str| vars[format!("{of}{i}")].as_str().unwrap_or_default();
                let was = format!("{}/{}", part("o"), part("n"));
                let is = if was == "them/old" {
                    "them/tool".into()
                } else {
                    was
                };
                now[format!("r{i}")] = json!({"nameWithOwner": is});
            }
            return Ok(json!({ "data": now }));
        }
        Err("offline".into())
    };
    cx.update(|cx| {
        cx.set_global(detente_gui::start::RecentFolders {
            file: None,
            folders: vec![folder],
        });
    });
    let (ws, vcx) = listing(here.path(), cx, answer, no_rest);
    press(vcx, "tab-for-you");
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.open_request(0, window, cx)));
    vcx.run_until_parked();
    let root = vcx.update(|_, cx| {
        let view = ws.read(cx).active_view().and_then(|v| v.diff().cloned());
        view.map(|view| view.read(cx).repo().root().to_path_buf())
    });
    assert_eq!(root, Some(old.path().canonicalize().unwrap()));
}

#[gpui::test]
fn the_next_notifications_are_read_once_all_shown_are_done(cx: &mut TestAppContext) {
    let dir = remote_repo("o/n");
    // One more than are read at once.
    let left = Arc::new(Mutex::new((1..=51).collect::<Vec<u64>>()));
    let state = left.clone();
    let rest = move |method: RestMethod, path: &str| {
        let mut left = state.lock().unwrap();
        if method == RestMethod::Delete {
            let id = path.rsplit('/').next().unwrap().parse::<u64>().unwrap();
            left.retain(|other| *other != id);
            return Ok(Vec::new());
        }
        if !path.starts_with("/notifications") {
            return Err(format!("404: {path}"));
        }
        let rows: Vec<Value> = (left.iter().take(50))
            .map(|id| {
                json!({"id": id.to_string(), "reason": "subscribed", "unread": true,
                    "updated_at": "2026-01-02T00:00:00Z",
                    "repository": {"name": "n", "owner": {"login": "o"}},
                    "subject": {"title": "T", "type": "Issue",
                        "url": format!("https://api.github.com/repos/o/n/issues/{id}")}})
            })
            .collect();
        Ok(json!(rows).to_string().into_bytes())
    };
    let answer = |body: &Value| match body["variables"]["requested"].is_string() {
        true => Ok(lists(&[21, 22, 23])),
        false => Err("offline".into()),
    };
    let (ws, vcx) = listing(dir.path(), cx, answer, rest);
    press(vcx, "tab-for-you");
    press(vcx, "show-inbox");
    let ids = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let inbox = &ws.read(cx).pull_list.as_ref().unwrap().inbox;
            inbox
                .notices
                .iter()
                .map(|n| n.id.clone())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(ids(vcx).len(), 50);
    press(vcx, "finish-group-0");
    assert_eq!(*left.lock().unwrap(), [51]);
    assert_eq!(ids(vcx), ["51"]);

    // What is read of them once another list shows leaves its row.
    let cursor = |cx: &gpui::App| ws.read(cx).pull_list.as_ref().unwrap().cursor;
    let at = vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.refresh_list(window, cx).unwrap();
            ws.set_list_tab(ListTab::Yours, window, cx);
            for _ in 0..2 {
                ws.list_move(1, window, cx);
            }
        });
        cursor(cx)
    });
    assert_eq!(at, Some(1));
    vcx.run_until_parked();
    assert_eq!(vcx.update(|_, cx| cursor(cx)), Some(1));
}

#[gpui::test]
fn a_search_that_fails_has_no_more_to_load(cx: &mut TestAppContext) {
    let dir = remote_repo("o/n");
    let away = Arc::new(Mutex::new(false));
    let fails = away.clone();
    let answer = move |body: &Value| {
        if !body["variables"]["q"].is_string() {
            return Ok(lists(&[]));
        }
        if *fails.lock().unwrap() {
            return Err("offline".into());
        }
        let item = json!({"number": 1, "title": "T", "url": "u", "state": "OPEN",
            "updatedAt": "t", "author": null, "labels": {"nodes": []},
            "comments": {"totalCount": 0}});
        Ok(json!({"data": {"search": {"issueCount": 2, "nodes": [item],
            "pageInfo": {"hasNextPage": true, "endCursor": "c1"}}}}))
    };
    let (ws, vcx) = listing(dir.path(), cx, answer, no_rest);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.set_list_tab(ListTab::Pulls, window, cx)));
    let next = |vcx: &mut VisualTestContext| {
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            let search = list.search.as_ref().unwrap();
            (search.next.clone(), search.error.is_some())
        })
    };
    assert_eq!(next(vcx), (Some("c1".into()), false));
    *away.lock().unwrap() = true;
    vcx.update(|window, cx| {
        let list = ws.read(cx).pull_list.as_ref().unwrap();
        let input = list.search.as_ref().unwrap().input.clone();
        input.update(cx, |state, cx| state.focus(window, cx));
    });
    vcx.simulate_input("other");
    assert_eq!(next(vcx), (None, true));
}

#[gpui::test]
fn the_button_reads_the_lists_of_the_repository_listed_again(cx: &mut TestAppContext) {
    let (a, b) = (remote_repo("o/a"), remote_repo("o/b"));
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let record = asked.clone();
    let answer = move |body: &Value| {
        if let Some(q) = body["variables"]["requested"].as_str() {
            record.lock().unwrap().push(q.to_owned());
        }
        Ok(lists(&[]))
    };
    let (ws, vcx) = listing(a.path(), cx, answer, no_rest);
    // A file of another one comes to the front.
    run(vcx, open_file(b.path())).unwrap();
    vcx.run_until_parked();
    let listed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let list = ws.read(cx).pull_list.as_ref().unwrap();
            list.repository.as_ref().map(|r| r.to_string())
        })
    };
    assert_eq!(listed(vcx).as_deref(), Some("o/a"));
    asked.lock().unwrap().clear();
    press(vcx, "refresh-pulls");
    assert_eq!(listed(vcx).as_deref(), Some("o/a"));
    let asked = asked.lock().unwrap();
    assert!(
        !asked.is_empty() && asked.iter().all(|q| q.contains("repo:o/a")),
        "{asked:?}"
    );
}
