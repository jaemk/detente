//! Opening a pull request from the branch checked out (REVIEW-9), in gpui's headless test
//! platform.

use std::path::{Path, PathBuf};
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::github::{Client, RestMethod};
use detente_gui::diff::GitHub;
use detente_gui::instance::Instance;
use detente_gui::new_pull::{NewPullForm, SetNewPullBase};
use detente_gui::picker::Choice;
use detente_gui::pulls::Recent;
use detente_gui::workspace::Workspace;
use gpui::{App, Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) -> String {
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
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn commit(dir: &Path, message: &str) {
    git(dir, &["commit", "-q", "--allow-empty", "-m", message]);
}

/// A repository in `dir` with a commit on `main`, whose pushes to GitHub go to a bare one: the
/// bare one and the work tree.
fn work_tree(dir: &Path) -> (PathBuf, PathBuf) {
    let (bare, work) = (dir.join("bare"), dir.join("work"));
    std::fs::create_dir_all(&work).unwrap();
    let url = "https://github.com/o/n.git";
    git(dir, &["init", "-q", "--bare", bare.to_str().unwrap()]);
    git(&work, &["init", "-q", "-b", "main"]);
    std::fs::write(work.join("a.rs"), "one\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "start"]);
    git(&work, &["remote", "add", "origin", url]);
    let to = format!("url.{}.pushInsteadOf", bare.display());
    git(&work, &["config", &to, url]);
    git(&work, &["push", "-q", "origin", "main"]);
    (bare, work)
}

/// A window on the work tree `work`.
fn opened<'a>(
    work: &Path,
    cx: &'a mut TestAppContext,
) -> (&'a mut VisualTestContext, Entity<Workspace>) {
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command: Command::Open {
            repo: work.to_path_buf(),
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
    (vcx, w.workspace.clone())
}

/// The form of the only work tree with one.
fn form<'a>(ws: &Entity<Workspace>, cx: &'a App) -> &'a NewPullForm {
    ws.read(cx).new_pulls.values().next().unwrap()
}

/// What the faked GitHub was sent to open pull requests, and why it refuses to, if it does.
#[derive(Default)]
struct Fake {
    created: Vec<Value>,
    /// The variables of each write adding to the pull request opened.
    added: Vec<Value>,
    refuse: Option<String>,
}

#[gpui::test]
fn a_pull_request_is_opened_from_the_branch_checked_out(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (bare, work) = work_tree(dir.path());
    let d = work.as_path();
    git(d, &["switch", "-q", "-c", "next"]);
    commit(d, "on next");
    git(d, &["push", "-q", "origin", "next"]);

    let github = Arc::new(Mutex::new(Fake::default()));
    let state = github.clone();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let state = state.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                let mut state = state.lock().unwrap();
                if query.contains("createPullRequest(") {
                    if let Some(why) = &state.refuse {
                        return Err(why.clone());
                    }
                    state.created.push(body["variables"].clone());
                    let pull = json!({"number": 12, "id": "PR_12"});
                    return Ok(json!({"data": {"createPullRequest": {"pullRequest": pull}}}));
                }
                if query.contains("addAssigneesToAssignable") {
                    return Err("not allowed".into());
                }
                if query.contains("addLabelsToLabelable") || query.contains("requestReviews") {
                    state.added.push(body["variables"].clone());
                    return Ok(json!({"data": {}}));
                }
                if query.contains("assignableUsers") {
                    return Ok(
                        json!({"data": {"repository": {"assignableUsers": {"nodes": [
                        {"id": "U_me", "login": "Me"}, {"id": "U_al", "login": "al"}]}}}}),
                    );
                }
                if query.contains("suggestedReviewerActors") {
                    let robot = json!({"reviewer": {"__typename": "Bot", "login": "robot"}});
                    let last = json!([{"suggestedReviewerActors": {"nodes": [robot]}}]);
                    return Ok(json!({"data": {"repository": {"pullRequests": {"nodes": last}}}}));
                }
                if query.contains("orderBy: {field: NAME") {
                    return Ok(json!({"data": {"repository": {"labels": {"nodes": [
                        {"id": "L_1", "name": "bug"}]}}}}));
                }
                if query.contains("pullRequestTemplates") {
                    return Ok(json!({"data": {"viewer": {"id": "U_me", "login": "Me"},
                        "repository": {"id": "R_1",
                        "defaultBranchRef": {"name": "main"}, "pullRequestTemplates": [],
                        "pullRequests": {"nodes": []}}}}));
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

    let (vcx, ws) = opened(d, cx);
    // The base, the subjects of the commits, the title, the description, and the error shown.
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let form = form(&ws, cx);
            let subjects = form.commits.iter().map(|c| c.subject().to_owned());
            (
                form.base.clone(),
                subjects.collect::<Vec<_>>(),
                form.title.read(cx).value().to_string(),
                form.body.read(cx).value().to_string(),
                form.error.clone(),
            )
        })
    };
    let reread = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.read_new_pull(window, cx)));
    };
    let set_title = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| {
            let title = form(&ws, cx).title.clone();
            title.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
        });
    };
    let create = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.create_pull(window, cx)));
        vcx.run_until_parked();
    };
    let unsaved = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).has_unsaved(cx));
    let on_github = |branch: &str| git(&bare, &["branch", "--list", branch]);
    let strings = |all: &[&str]| all.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();

    // A branch with nothing over the base opens nothing.
    git(d, &["switch", "-q", "-c", "fix", "main"]);
    vcx.dispatch_action(detente_gui::NewPull);
    let (base, commits, title, _, error) = shown(vcx);
    assert_eq!((base.as_str(), title.as_str(), error), ("main", "", None));
    assert!(commits.is_empty());
    set_title(vcx, "Nothing");
    create(vcx);
    assert!(github.lock().unwrap().created.is_empty());
    assert!(on_github("fix").is_empty());
    set_title(vcx, "");

    // The commits suggest the texts, anew while nothing else is typed.
    commit(d, "fix it\n\nIt was broken.");
    reread(vcx);
    let one = (
        "main".to_owned(),
        strings(&["fix it"]),
        "fix it".to_owned(),
        "It was broken.".to_owned(),
        None,
    );
    assert_eq!(shown(vcx), one);
    assert!(!unsaved(vcx), "nothing typed");
    commit(d, "test it");
    reread(vcx);
    assert_eq!(shown(vcx).3, "- fix it\n- test it");
    set_title(vcx, "Fix the thing");
    assert!(unsaved(vcx));

    // Another base lists the commits over it, and stays through a read.
    vcx.dispatch_action(SetNewPullBase {
        name: "next".into(),
    });
    let over_next = shown(vcx);
    assert_eq!(over_next.0, "next");
    assert_eq!(over_next.1, ["test it", "fix it"]);
    assert_eq!(over_next.2, "Fix the thing", "what is typed stays");
    reread(vcx);
    assert_eq!(shown(vcx).0, "next");

    // Escape goes back to the list, and what is written is there again.
    vcx.simulate_keystrokes("escape");
    let creating = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().map(|l| l.creating))
    };
    assert_eq!(creating(vcx), Some(false));
    assert!(unsaved(vcx));
    vcx.dispatch_action(detente_gui::NewPull);
    assert_eq!(creating(vcx), Some(true));
    assert_eq!(shown(vcx).2, "Fix the thing");

    // A branch that moved since it was read is not pushed.
    commit(d, "more");
    create(vcx);
    assert_eq!(
        shown(vcx).4.as_deref(),
        Some("fix has moved: read it again")
    );
    assert!(on_github("fix").is_empty());
    reread(vcx);
    assert_eq!(shown(vcx).1, ["more", "test it", "fix it"]);

    // Refused by GitHub, the form stays with its text.
    github.lock().unwrap().refuse = Some("no".into());
    create(vcx);
    let refused = shown(vcx);
    assert_eq!(
        (refused.2.as_str(), refused.4.as_deref()),
        ("Fix the thing", Some("no"))
    );
    github.lock().unwrap().refuse = None;

    // An agent's draft does not replace what the user typed.
    let agent = |vcx: &mut VisualTestContext, title: &str, body: &str, base: Option<&str>| {
        let request = Request {
            id: 2,
            target: Target::Focused,
            session: None,
            named: false,
            command: Command::DraftPull {
                repo: d.to_path_buf(),
                title: title.to_owned(),
                body: body.to_owned(),
                base: base.map(str::to_owned),
                draft: false,
            },
        };
        // Outside the window's update, as a command from the socket runs.
        let outcome = vcx
            .cx
            .update(|cx| detente_gui::instance::execute(request, cx));
        vcx.run_until_parked();
        outcome
    };
    assert_eq!(
        agent(vcx, "Theirs", "", None),
        Err("the user is writing a pull request".into())
    );
    assert_eq!(shown(vcx).2, "Fix the thing");
    // With nothing typed it fills the form and shows it, opening nothing; an empty body is
    // left to the commits, and another draft replaces it.
    set_title(vcx, "");
    vcx.simulate_keystrokes("escape");
    let window = vcx.update(|_, cx| ws.read(cx).id);
    let drafted = Ok(Outcome::Drafted { window });
    assert_eq!(agent(vcx, "Agent's", "As asked.", None), drafted);
    assert_eq!(creating(vcx), Some(true));
    let texts = |vcx: &mut VisualTestContext| {
        let form = shown(vcx);
        (form.0, form.2, form.3)
    };
    let owned = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
    assert_eq!(texts(vcx), owned("main", "Agent's", "As asked."));
    assert!(unsaved(vcx), "a draft is not lost unasked");
    assert_eq!(agent(vcx, "Again", "", Some("next")), drafted);
    assert_eq!(
        texts(vcx),
        owned("next", "Again", "- fix it\n- test it\n- more")
    );
    assert_eq!(
        agent(vcx, "No", "", Some("gone")),
        Err("no branch gone of origin is fetched".into())
    );
    assert!(github.lock().unwrap().created.is_empty());
    set_title(vcx, "Fix the thing");

    // Reviewers, assignees, and labels are chosen in the form; the author is not offered as
    // reviewer, and one taken back is not added.
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        vcx.run_until_parked();
        let bounds = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector}"));
        vcx.simulate_click(bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    };
    click(vcx, "add-reviewer");
    assert_eq!(vcx.debug_bounds("pick-U_me"), None);
    click(vcx, "pick-U_al");
    assert_eq!(vcx.debug_bounds("pick-U_al"), None, "chosen");
    let place = vcx
        .debug_bounds("picked-U_al")
        .expect("stays, marked")
        .origin;
    // A second click takes it off, and it is where it was.
    click(vcx, "picked-U_al");
    assert!(vcx.update(|_, cx| form(&ws, cx).chosen_people.reviewers.is_empty()));
    assert_eq!(vcx.debug_bounds("pick-U_al").map(|b| b.origin), Some(place));
    click(vcx, "pick-U_al");
    click(vcx, "pick-robot[bot]");
    vcx.simulate_input("acme/core");
    click(vcx, "pick-acme/core");
    click(vcx, "assign-yourself");
    assert_eq!(vcx.debug_bounds("assign-yourself"), None);
    click(vcx, "add-label");
    click(vcx, "pick-L_1");
    let chosen = vcx.update(|_, cx| {
        let chosen = form(&ws, cx).chosen_people.clone();
        let names = |all: &[Choice]| all.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        (
            names(&chosen.reviewers),
            names(&chosen.assignees),
            names(&chosen.labels),
        )
    });
    assert_eq!(
        chosen,
        (
            strings(&["al", "robot", "acme/core"]),
            strings(&["Me"]),
            strings(&["bug"])
        )
    );
    click(vcx, "unpick-L_1");
    assert!(vcx.update(|_, cx| form(&ws, cx).chosen_people.labels.is_empty()));
    click(vcx, "pick-L_1");

    // Opened: the branch is on GitHub, and the pull request shows in a tab.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.set_new_pull_draft(true, cx)));
    vcx.run_until_parked();
    let button = vcx.debug_bounds("new-pull-create").expect("the button");
    vcx.simulate_click(button.center(), Modifiers::none());
    vcx.run_until_parked();
    assert!(on_github("fix").contains("fix"));
    let created = github.lock().unwrap().created.clone();
    assert_eq!(
        created,
        [
            json!({"repository": "R_1", "base": "next", "head": "fix", "title": "Fix the thing",
            "body": "- fix it\n- test it\n- more", "draft": true})
        ]
    );
    // Each kind is added whatever the others did; the pull request stands.
    assert_eq!(
        github.lock().unwrap().added,
        [
            json!({"to": "PR_12", "labels": ["L_1"]}),
            json!({"pull": "PR_12", "user": "U_al"}),
            json!({"pull": "PR_12", "user": "robot[bot]"}),
            json!({"pull": "PR_12", "user": "acme/core"}),
        ]
    );
    let told = vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert_eq!(
        told.as_deref(),
        Some("Opened pull request #12, but could not add the assignees: not allowed")
    );
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(60));
    vcx.run_until_parked();
    let after = vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert_eq!(after, told, "what failed stays until it is dismissed");
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.tell("nothing to undo", cx)));
    let said = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert_eq!(said(vcx).as_deref(), Some("nothing to undo"));
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(60));
    vcx.run_until_parked();
    assert_eq!(said(vcx), None, "why nothing was done leaves");
    assert_eq!(creating(vcx), Some(false));
    assert!(!unsaved(vcx));
    let pull = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        assert!(ws.new_pulls.is_empty());
        let diff = ws.active_view().unwrap().diff().unwrap().read(cx);
        let pull = diff.pull.as_ref().unwrap();
        (pull.number, pull.title.clone(), pull.draft)
    });
    assert_eq!(pull, (12, "Fix the thing".into(), true));
}

#[gpui::test]
fn a_pull_request_whose_answer_was_lost_is_looked_for_and_given_its_people(
    cx: &mut TestAppContext,
) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (_bare, work) = work_tree(dir.path());
    let d = work.as_path();
    git(d, &["switch", "-q", "-c", "fix", "main"]);
    commit(d, "fix it");

    // What GitHub has open for the branch, and the variables of what was added to a pull request.
    let state = Arc::new(Mutex::new((Vec::<Value>::new(), Vec::<Value>::new())));
    let shared = state.clone();
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let state = shared.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                let mut state = state.lock().unwrap();
                if query.contains("createPullRequest(") {
                    return Err("GitHub did not answer: timeout: global".into());
                }
                if query.contains("viewerDidAuthor") {
                    let nodes = state.0.clone();
                    return Ok(json!({"data": {"node": {"pullRequests": {"nodes": nodes}}}}));
                }
                if query.contains("requestReviews") {
                    state.1.push(body["variables"].clone());
                    return Ok(json!({"data": {}}));
                }
                if query.contains("assignableUsers") {
                    return Ok(
                        json!({"data": {"repository": {"assignableUsers": {"nodes": [
                        {"id": "U_al", "login": "al"}]}}}}),
                    );
                }
                if query.contains("suggestedReviewerActors") {
                    return Ok(json!({"data": {"repository": {"pullRequests": {"nodes": []}}}}));
                }
                if query.contains("orderBy: {field: NAME") {
                    return Ok(json!({"data": {"repository": {"labels": {"nodes": []}}}}));
                }
                if query.contains("pullRequestTemplates") {
                    return Ok(json!({"data": {"viewer": {"id": "U_me", "login": "Me"},
                        "repository": {"id": "R_1", "viewerPermission": "WRITE",
                        "defaultBranchRef": {"name": "main"}, "pullRequestTemplates": [],
                        "pullRequests": {"nodes": []}}}}));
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
    let (vcx, ws) = opened(d, cx);
    vcx.dispatch_action(detente_gui::NewPull);
    vcx.run_until_parked();
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        let bounds = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector}"));
        vcx.simulate_click(bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    };
    click(vcx, "add-reviewer");
    click(vcx, "pick-U_al");
    vcx.update(|window, cx| {
        let title = form(&ws, cx).title.clone();
        title.update(cx, |state, cx| {
            state.set_value("Fix".to_owned(), window, cx)
        });
    });
    let create = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.create_pull(window, cx)));
        vcx.run_until_parked();
    };

    // One that was there before the send is not it, and the error says to look.
    state.lock().unwrap().0 = vec![json!({"number": 3, "id": "PR_3", "viewerDidAuthor": true,
        "createdAt": "2020-01-01T00:00:00Z",
        "headRepositoryOwner": {"login": "o"}})];
    create(vcx);
    let failed = vcx.update(|_, cx| form(&ws, cx).failed.clone()).unwrap();
    assert!(
        failed.starts_with("the pull request may have been opened, look before"),
        "{failed}"
    );
    assert!(state.lock().unwrap().1.is_empty());
    // Reading the branch again does not take it away.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.read_new_pull(window, cx)));
    vcx.run_until_parked();
    assert!(vcx.update(|_, cx| form(&ws, cx).failed.is_some()));

    // One the viewer opened since is it: it is opened, and its reviewer asked.
    state.lock().unwrap().0 = vec![json!({"number": 12, "id": "PR_12", "viewerDidAuthor": true,
        "createdAt": "2100-01-01T00:00:00Z",
        "headRepositoryOwner": {"login": "o"}})];
    create(vcx);
    assert_eq!(
        state.lock().unwrap().1,
        [json!({"pull": "PR_12", "user": "U_al"})]
    );
    vcx.update(|_, cx| assert!(ws.read(cx).new_pulls.is_empty()));
}

#[gpui::test]
fn a_pull_request_is_stacked_on_the_one_it_is_opened_into(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (_bare, work) = work_tree(dir.path());
    let d = work.as_path();
    // `low` and `linked` have pull requests, `linked` one in a stack; `fix` is on top of `low`.
    git(d, &["switch", "-q", "-c", "linked"]);
    commit(d, "linked");
    git(d, &["push", "-q", "origin", "linked"]);
    git(d, &["switch", "-q", "-c", "low", "main"]);
    commit(d, "low");
    git(d, &["push", "-q", "origin", "low"]);
    git(d, &["switch", "-q", "-c", "fix"]);
    commit(d, "fix it");

    // The numbers linked as a stack, and the branches opened into.
    let linked = Arc::new(Mutex::new(Vec::<Value>::new()));
    let bases = Arc::new(Mutex::new(Vec::<Value>::new()));
    let (link, base) = (linked.clone(), bases.clone());
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let base = base.clone();
            let link = link.clone();
            let client = Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                let low = json!({"number": 7, "title": "Lower the `floor`", "headRefName": "low",
                    "baseRefName": "main", "state": "OPEN", "isCrossRepository": false,
                    "stackEntry": null});
                if query.contains("createPullRequest(") {
                    base.lock().unwrap().push(body["variables"]["base"].clone());
                    let pull = json!({"number": 12, "id": "PR_12"});
                    return Ok(json!({"data": {"createPullRequest": {"pullRequest": pull}}}));
                }
                if query.contains("pullRequestTemplates") {
                    let linked = json!({"number": 8, "title": "Linked", "headRefName": "linked",
                        "isCrossRepository": false,
                        "stackEntry": {"position": 2, "stack": {"number": 1, "size": 2}}});
                    return Ok(json!({"data": {"viewer": {"login": "me"}, "repository": {
                        "id": "R_1", "defaultBranchRef": {"name": "main"},
                        "pullRequestTemplates": [], "pullRequests": {"nodes": []},
                        "others": {"nodes": [low, linked]}}}}));
                }
                if query.contains("fragment stacked") {
                    let down = match body["variables"]["down"].as_str() {
                        Some("low") => vec![low],
                        _ => Vec::new(),
                    };
                    return Ok(json!({"data": {"repository": {
                        "defaultBranchRef": {"name": "main"},
                        "pullRequest": {"stackEntry": null},
                        "down": {"nodes": down}, "up0": {"nodes": []}}}}));
                }
                Err("not faked".into())
            }));
            Ok(client.with_rest(Box::new(move |method, path| match method {
                RestMethod::Post(Some(body)) if path.ends_with("/stacks") => {
                    link.lock().unwrap().push(body);
                    Ok(b"{}".to_vec())
                }
                _ => Err("not faked".into()),
            })))
        })));
    });
    let (vcx, ws) = opened(d, cx);
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        let bounds = vcx.debug_bounds(selector).expect(selector);
        vcx.simulate_click(bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    };
    let stacks = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let form = form(&ws, cx);
            (
                form.base.clone(),
                form.under().map(|p| p.number),
                form.stacks(),
            )
        })
    };

    // One click opens it into the branch it is on top of.
    vcx.dispatch_action(detente_gui::NewPull);
    vcx.run_until_parked();
    assert_eq!(stacks(vcx), ("main".into(), None, false));
    assert_eq!(vcx.debug_bounds("new-pull-stack"), None);
    click(vcx, "new-pull-near");
    assert_eq!(
        stacks(vcx),
        ("low".into(), Some(7), false),
        "left to the user"
    );
    assert_eq!(vcx.debug_bounds("new-pull-near"), None);
    // One opened into a stack's top joins it, unless the user says otherwise.
    let into = |vcx: &mut VisualTestContext, name: &str| {
        vcx.dispatch_action(SetNewPullBase { name: name.into() });
        vcx.run_until_parked();
    };
    into(vcx, "linked");
    assert_eq!(stacks(vcx), ("linked".into(), Some(8), true));
    click(vcx, "new-pull-stack");
    assert!(!stacks(vcx).2);
    into(vcx, "low");
    assert!(!stacks(vcx).2);
    click(vcx, "new-pull-stack");
    assert!(stacks(vcx).2);

    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.create_pull(window, cx)));
    vcx.run_until_parked();
    assert_eq!(*bases.lock().unwrap(), ["low"]);
    assert_eq!(*linked.lock().unwrap(), [json!({"pull_requests": [7, 12]})]);
    assert_eq!(vcx.update(|_, cx| ws.read(cx).notice.clone()), None);
}

#[gpui::test]
fn what_it_changes_is_shown_before_it_is_opened(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (_bare, work) = work_tree(dir.path());
    let d = work.as_path();
    let write = |name: &str, text: &str| {
        std::fs::write(d.join(name), text).unwrap();
        git(d, &["add", "."]);
        commit(d, name);
    };
    // Ten commits over the base, which then changes the line the last one does.
    git(d, &["switch", "-q", "-c", "fix"]);
    for i in 0..9 {
        write(&format!("new{i}.rs"), "a\nb\n");
    }
    write("a.rs", "two\n");
    let ids = git(d, &["log", "--format=%H", "main..fix"]);
    let ids: Vec<&str> = ids.lines().collect();
    let from = git(d, &["rev-parse", "main"]);
    git(d, &["switch", "-q", "main"]);
    write("a.rs", "three\n");
    git(d, &["push", "-q", "origin", "main"]);
    git(d, &["switch", "-q", "fix"]);
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(|_: &str| Err("offline".into()))));
    });
    let (vcx, ws) = opened(d, cx);
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        vcx.run_until_parked();
        let bounds = vcx.debug_bounds(selector).expect(selector);
        vcx.simulate_click(bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    };
    // The base, the revision, and the number of files of the diff in front.
    let diff = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let diff = ws.read(cx).active_view().unwrap().diff().unwrap().read(cx);
            let rev = diff.rev.clone().unwrap();
            (diff.base.clone(), rev, diff.files.len())
        })
    };

    // Also without GitHub: it is read of the clone.
    vcx.dispatch_action(detente_gui::NewPull);
    vcx.run_until_parked();
    let brings = vcx.update(|_, cx| form(&ws, cx).brings.clone().unwrap());
    assert_eq!(
        (brings.files, brings.additions, brings.deletions),
        (10, 19, 1)
    );
    assert_eq!(brings.conflicts, ["a.rs"]);
    assert!(vcx.debug_bounds("new-pull-conflicts").is_some());
    // In a narrow panel the button goes under the counts, and stays in the panel.
    let wide = vcx.debug_bounds("new-pull-changes").unwrap();
    vcx.simulate_resize(gpui::size(gpui::px(600.), gpui::px(900.)));
    vcx.run_until_parked();
    let narrow = vcx.debug_bounds("new-pull-changes").unwrap();
    assert!(narrow.right() <= gpui::px(600.), "{narrow:?}");
    assert!(narrow.top() > wide.top(), "{narrow:?} under {wide:?}");
    vcx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
    vcx.run_until_parked();
    let there = vcx.debug_bounds("new-pull-on-github");
    assert!(there.is_none(), "GitHub does not have the branch");

    click(vcx, "new-pull-changes");
    assert_eq!(diff(vcx), (from, ids[0].to_owned(), 10));
    click(vcx, "new-pull-commit-1");
    assert_eq!(diff(vcx).1, ids[1]);
    assert_eq!(diff(vcx).2, 1);
    // The commits past the first few are a click away.
    assert!(vcx.debug_bounds("new-pull-commit-9").is_none());
    click(vcx, "new-pull-more");
    assert!(vcx.debug_bounds("new-pull-commit-9").is_some());
    assert!(vcx.debug_bounds("new-pull-more").is_none());

    // What is not committed shows in a diff, and the form reads the branch again once it is.
    let later = |vcx: &mut VisualTestContext| {
        for _ in 0..2 {
            vcx.executor()
                .advance_clock(detente_gui::tree::MARKS_EVERY * 2);
            ws.update(vcx, |_, cx| cx.notify());
            vcx.run_until_parked();
        }
    };
    assert!(vcx.debug_bounds("new-pull-uncommitted").is_none());
    std::fs::write(d.join("a.rs"), "four\n").unwrap();
    later(vcx);
    click(vcx, "new-pull-uncommitted");
    let shown = vcx.update(|_, cx| {
        let diff = ws.read(cx).active_view().unwrap().diff().unwrap().read(cx);
        (diff.base.clone(), diff.rev.clone())
    });
    assert_eq!(shown, ("HEAD".to_owned(), None));
    commit(d, "nothing");
    git(d, &["commit", "-qam", "again"]);
    later(vcx);
    let read = vcx.update(|_, cx| form(&ws, cx).commits.len());
    assert_eq!(read, 12);
    assert!(vcx.debug_bounds("new-pull-uncommitted").is_none());

    // Once pushed it can be opened on GitHub instead.
    git(d, &["push", "-q", "origin", "fix"]);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.read_new_pull(window, cx)));
    click(vcx, "new-pull-on-github");
    let url = "https://github.com/o/n/compare/main...fix?expand=1";
    assert_eq!(vcx.opened_url().as_deref(), Some(url));
}

#[gpui::test]
fn the_description_starts_from_a_template_or_the_commits(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (_bare, work) = work_tree(dir.path());
    let d = work.as_path();
    git(d, &["switch", "-q", "-c", "fix"]);
    commit(d, "fix it\n\nIt was broken.");
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(|_: &str| {
            Ok(Client::new(Box::new(|_: Value| {
                Ok(json!({"data": {
                    "viewer": {"id": "U_me", "login": "me"},
                    "repository": {
                        "id": "R", "viewerPermission": "WRITE",
                        "defaultBranchRef": {"name": "main"},
                        "pullRequestTemplates": [
                            {"filename": "bug.md", "body": "## Bug"},
                            {"filename": "PULL_REQUEST_TEMPLATE.md", "body": "## What"}],
                        "pullRequests": {"nodes": []}, "others": {"nodes": []}}}}))
            })))
        })));
    });
    let (vcx, ws) = opened(d, cx);
    let click = |vcx: &mut VisualTestContext, selector: &'static str| {
        vcx.run_until_parked();
        let bounds = vcx.debug_bounds(selector).expect(selector);
        vcx.simulate_click(bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    };
    let body = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| form(&ws, cx).body.read(cx).value().to_string())
    };
    vcx.dispatch_action(detente_gui::NewPull);
    vcx.run_until_parked();
    assert_eq!(
        body(vcx),
        "## What",
        "GitHub's choice, though not the first"
    );
    click(vcx, "new-pull-template-1");
    assert_eq!(body(vcx), "## Bug");
    click(vcx, "new-pull-template-0");
    assert_eq!(body(vcx), "It was broken.");
    // What was chosen stays when the branch is read again.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.read_new_pull(window, cx)));
    vcx.run_until_parked();
    assert_eq!(body(vcx), "It was broken.");

    // What was typed is replaced only once that is said.
    let typed = vcx.update(|_, cx| form(&ws, cx).body.clone());
    typed.update_in(vcx, |state, window, cx| state.set_value("Mine", window, cx));
    click(vcx, "new-pull-template-2");
    assert_eq!(body(vcx), "Mine");
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.keep_pull_text(cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("new-pull-replace").is_none());
    click(vcx, "new-pull-template-2");
    click(vcx, "new-pull-replace");
    assert_eq!(body(vcx), "## What");
    assert!(vcx.debug_bounds("new-pull-replace").is_none());
}

#[gpui::test]
fn what_is_chosen_for_one_branch_is_not_for_the_next(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let (_bare, work) = work_tree(dir.path());
    let d = work.as_path();
    git(d, &["switch", "-q", "-c", "next"]);
    commit(d, "on next");
    git(d, &["push", "-q", "origin", "next"]);
    git(
        d,
        &[
            "fetch",
            "-q",
            &dir.path().join("bare").display().to_string(),
            "+refs/heads/*:refs/remotes/origin/*",
        ],
    );
    git(d, &["switch", "-q", "-c", "fix"]);
    commit(d, "on fix");
    cx.update(|cx| {
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            Ok(Client::new(Box::new(move |body: Value| {
                let query = body["query"].as_str().unwrap_or_default();
                if query.contains("pullRequestTemplates") {
                    return Ok(json!({"data": {"viewer": {"id": "U_me", "login": "Me"},
                        "repository": {"id": "R_1",
                        "defaultBranchRef": {"name": "main"}, "pullRequestTemplates": [],
                        "pullRequests": {"nodes": []}}}}));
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
    let (vcx, ws) = opened(d, cx);
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let form = form(&ws, cx);
            let subjects = form.commits.iter().map(|c| c.subject().to_owned());
            (form.base.clone(), subjects.collect::<Vec<_>>(), form.draft)
        })
    };
    vcx.dispatch_action(detente_gui::NewPull);
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_new_pull_base("next", window, cx);
            ws.new_pulls.values_mut().next().unwrap().draft = true;
        })
    });
    assert_eq!(shown(vcx), ("next".into(), vec!["on fix".into()], true));
    // Read again, the branch keeps them.
    let reread = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.read_new_pull(window, cx)));
    };
    reread(vcx);
    assert_eq!(shown(vcx), ("next".into(), vec!["on fix".into()], true));

    git(d, &["switch", "-q", "-c", "other", "main"]);
    commit(d, "on other");
    reread(vcx);
    assert_eq!(shown(vcx), ("main".into(), vec!["on other".into()], false));
}
