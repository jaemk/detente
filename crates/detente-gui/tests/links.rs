//! Opening links to pull requests, files, and repositories (WORKSP-17), in gpui's headless test
//! platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::github::Client;
use detente_gui::diff::GitHub;
use detente_gui::instance::Instance;
use detente_gui::links::StandIns;
use detente_gui::pulls::Recent;
use detente_gui::start::RecentFolders;
use detente_gui::workspace::{View, Workspace};
use gpui::{ClipboardItem, Entity, Modifiers, TestAppContext, VisualTestContext};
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
    assert!(out.status.success(), "git {args:?}");
}

/// A repository at `dir` whose remote is `name` on github.com.
fn make(dir: &Path, name: &str) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("a.rs"), "one\ntwo\nthree\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "one"]);
    git(dir, &["tag", "v1"]);
    std::fs::write(dir.join("a.rs"), "now\ntwo\nthree\n").unwrap();
    let url = format!("https://github.com/{name}.git");
    git(dir, &["remote", "add", "origin", &url]);
}

/// Opens an empty window as the system does for a link, with `folders` opened lately and clones
/// kept in `clones`.
fn open<'a>(
    cx: &'a mut TestAppContext,
    folders: &[&Path],
    clones: &Path,
    link: &str,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let folders = folders.iter().map(|folder| folder.to_path_buf()).collect();
    cx.update(|cx| {
        detente_gui::init(cx);
        let mut settings = detente_gui::settings::settings(cx).clone();
        settings.clone.dir = clones.display().to_string();
        detente_gui::settings::set(settings, cx);
        cx.set_global(Recent(None));
        cx.set_global(RecentFolders {
            file: None,
            folders,
        });
        cx.set_global(GitHub(Arc::new(|_: &str| Err("offline".into()))));
        detente_gui::links::open_all(vec![link.into()], cx);
    });
    cx.run_until_parked();
    let window = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(window.handle, cx).into_mut();
    (window.workspace, vcx)
}

/// What the tab in front shows: `REPOSITORY#N`, or `PATH@REV:LINE`.
fn shown(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    cx.run_until_parked();
    cx.update(|_, cx| {
        let view = ws.read(cx).active_view()?;
        if let Some(diff) = view.diff() {
            let pull = diff.read(cx).pull.as_ref()?;
            return Some(format!("{}#{}", pull.repository, pull.number));
        }
        let code = view.code()?.read(cx);
        let at = &code.location;
        let rev = code.rev.as_deref().unwrap_or("");
        Some(format!("{}@{rev}:{}", at.path.display(), at.line + 1))
    })
}

fn notice(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| ws.read(cx).notice.clone().unwrap_or_default())
}

fn follow(ws: &Entity<Workspace>, cx: &mut VisualTestContext, link: &str) {
    cx.update(|window, cx| ws.update(cx, |ws, cx| ws.follow_link(link, window, cx)));
    cx.run_until_parked();
}

#[gpui::test]
fn a_link_opens_from_the_folder_with_its_repository(cx: &mut TestAppContext) {
    let (dir, clones) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (one, two) = (dir.path().join("one"), dir.path().join("two"));
    make(&one, "o/one");
    make(&two, "o/two");
    let link = "detente://pr/o/two/7";
    let (ws, cx) = open(cx, &[&one, &two], clones.path(), link);
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/two#7"));

    follow(&ws, cx, "detente://open?repo=o/one&path=a.rs&line=2");
    assert_eq!(shown(&ws, cx).as_deref(), Some("a.rs@:2"));
    assert_eq!(notice(&ws, cx), "");
    follow(&ws, cx, "https://github.com/o/one/blob/v1/a.rs#L3");
    assert_eq!(shown(&ws, cx).as_deref(), Some("a.rs@v1:3"));
    // At a revision not here, the work tree's file shows and says so.
    follow(&ws, cx, "https://github.com/o/one/blob/gone/a.rs#L1");
    assert_eq!(shown(&ws, cx).as_deref(), Some("a.rs@:1"));
    assert!(notice(&ws, cx).contains("gone is not here"));

    follow(&ws, cx, "detente://open?repo=o/one&path=no.rs");
    assert!(notice(&ws, cx).starts_with("could not open no.rs in o/one"));
    let page = cx.debug_bounds("notice-page").expect("its page");
    cx.simulate_click(page.center(), Modifiers::none());
    let page = "https://github.com/o/one/blob/HEAD/no.rs";
    assert_eq!(cx.opened_url().as_deref(), Some(page));
    follow(&ws, cx, "detente://quit");
    assert!(notice(&ws, cx).starts_with("not a link"));

    // Another link from the system opens in the same window.
    cx.update(|_, cx| detente_gui::links::open_all(vec!["o/one#3".into()], cx));
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#3"));
    assert_eq!(cx.update(|_, cx| cx.windows().len()), 1);
}

#[gpui::test]
fn a_link_to_a_repository_not_on_disk_offers_to_clone_it(cx: &mut TestAppContext) {
    let clones = tempfile::tempdir().unwrap();
    let to = clones.path().join("who/else");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(to.join("mine"), "").unwrap();
    let (ws, cx) = open(cx, &[], clones.path(), "detente://pr/who/else/4");
    assert_eq!(notice(&ws, cx), "who/else is in no folder opened here");
    let clone = |cx: &mut VisualTestContext| {
        let button = cx.debug_bounds("notice-clone").expect("the button");
        cx.simulate_click(button.center(), Modifiers::none());
        cx.run_until_parked();
    };
    clone(cx);
    let error = notice(&ws, cx);
    assert!(error.starts_with("could not clone who/else"), "{error}");
    assert!(error.contains("not a clone of it"), "{error}");
    assert_eq!(shown(&ws, cx), None);

    // Offered again; one made meanwhile is used.
    std::fs::remove_file(to.join("mine")).unwrap();
    make(&to, "who/else");
    clone(cx);
    assert_eq!(shown(&ws, cx).as_deref(), Some("who/else#4"));
    let root = to.canonicalize().unwrap();
    let lately = cx.update(|_, cx| cx.global::<RecentFolders>().folders.clone());
    assert_eq!(lately, [root]);
}

#[gpui::test]
fn a_page_a_text_links_to_opens_here_or_in_the_browser(cx: &mut TestAppContext) {
    let (dir, clones) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let one = dir.path().join("one");
    make(&one, "o/one");
    let (ws, cx) = open(
        cx,
        &[&one],
        clones.path(),
        "detente://open?repo=o/one&path=a.rs",
    );
    // 7 is a pull request, 8 an issue.
    cx.update(|_, cx| {
        cx.set_global(GitHub(Arc::new(|_: &str| {
            Ok(Client::new(Box::new(|body: Value| {
                let kind = match body["variables"]["number"].as_u64() {
                    Some(7) => "PullRequest",
                    _ => "Issue",
                };
                let query = body["query"].as_str().unwrap_or_default();
                match query.contains("{ __typename }") {
                    true => Ok(json!({"data": {"repository": {
                        "issueOrPullRequest": {"__typename": kind}}}})),
                    false => Err("offline".into()),
                }
            })))
        })))
    });
    let page = |cx: &mut VisualTestContext, path: &str| {
        let url = format!("https://github.com/{path}");
        cx.dispatch_action(detente_gui::links::OpenPage { url });
        cx.run_until_parked();
    };
    page(cx, "o/one/issues/7");
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#7"));
    page(cx, "o/one/issues/8");
    let title = cx.update(|_, cx| ws.read(cx).active_view().unwrap().title(cx));
    assert_eq!(title, "#8");
    assert_eq!(cx.opened_url(), None);
    // No folder has its repository: nothing is asked.
    page(cx, "who/else/issues/7");
    let url = "https://github.com/who/else/issues/7";
    assert_eq!(cx.opened_url().as_deref(), Some(url));
    assert_eq!(notice(&ws, cx), "");

    // An issue and a run need no clone, and leave the folders opened lately and the repository
    // shown as they are; a pull request does.
    let stand_ins = tempfile::tempdir().unwrap();
    let dir = Some(stand_ins.path().to_path_buf());
    cx.update(|_, cx| cx.set_global(StandIns(dir)));
    let lately = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.global::<RecentFolders>().folders.clone())
    };
    let folders = lately(cx);
    page(cx, "who/else/issues/8");
    let root = stand_ins.path().canonicalize().unwrap().join("who/else");
    let issue = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| match ws.read(cx).views(cx).pop() {
            Some(view) => (view.repo, view.path.display().to_string()),
            None => Default::default(),
        })
    };
    assert_eq!(issue(cx), (root.clone(), "issue #8".into()));
    let button = cx.debug_bounds("issue-github").expect("its page");
    cx.simulate_click(button.center(), Modifiers::none());
    let url = "https://github.com/who/else/issues/8";
    assert_eq!(cx.opened_url().as_deref(), Some(url));
    page(cx, "who/else/actions/runs/5");
    assert_eq!(issue(cx), (root, "run 5".into()));
    assert_eq!(lately(cx), folders);
    follow(&ws, cx, "https://github.com/who/else/issues/7");
    assert_eq!(notice(&ws, cx), "who/else is in no folder opened here");
    follow(&ws, cx, "#7");
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#7"));
}

/// The bounds of the comment a link led to, when it is marked and in the window.
fn led_to(cx: &mut VisualTestContext) -> Option<gpui::Bounds<gpui::Pixels>> {
    let height = cx.update(|window, _| window.viewport_size().height);
    let at = cx.debug_bounds("comment-led-to")?;
    (at.top() >= gpui::px(0.) && at.top() < height).then_some(at)
}

#[gpui::test]
fn a_link_to_a_comment_brings_it_up(cx: &mut TestAppContext) {
    let (dir, clones) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let one = dir.path().join("one");
    make(&one, "o/one");
    let rev = |rev: &str| {
        let out = Std::new("git")
            .args(["rev-parse", rev])
            .current_dir(&one)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let base = rev("HEAD");
    git(&one, &["commit", "-qam", "two"]);
    let head = rev("HEAD");
    let (ws, cx) = open(
        cx,
        &[&one],
        clones.path(),
        "detente://open?repo=o/one&path=a.rs",
    );
    // How many comments GitHub has on pull request 7 and on issue 8.
    let count = Arc::new(std::sync::Mutex::new(40));
    let has = count.clone();
    cx.update(|_, cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let (has, base, head) = (has.clone(), base.clone(), head.clone());
            Ok(Client::new(Box::new(move |body: Value| {
                let number = body["variables"]["number"].as_u64();
                let (kind, page) = match number {
                    Some(7) => ("PullRequest", "pull/7"),
                    _ => ("Issue", "issues/8"),
                };
                let end = json!({"hasNextPage": false});
                let comment = |n: &u64| {
                    json!({"__typename": "IssueComment", "id": format!("C_{n}"),
                        "body": format!("Comment {n}"), "createdAt": "2026-12-01T00:00:00Z",
                        "url": format!("https://github.com/o/one/{page}#issuecomment-{n}"),
                        "author": {"login": "bo"}})
                };
                let comments: Vec<_> = (1..=*has.lock().unwrap()).collect();
                let comments: Vec<_> = comments.iter().map(comment).collect();
                let on_line = json!({"id": "R_1", "body": "Why?", "author": {"login": "bo"},
                    "createdAt": "2026-12-01T00:00:00Z",
                    "url": "https://github.com/o/one/pull/7#discussion_r5"});
                let query = body["query"].as_str().unwrap_or_default();
                if query.contains("{ __typename }") {
                    let found = json!({"issueOrPullRequest": {"__typename": kind}});
                    Ok(json!({"data": {"repository": found}}))
                } else if query.contains("pullRequest(number") {
                    Ok(json!({"data": {"repository": {"pullRequest": {
                        "id": "PR_7", "number": 7, "title": "Fix", "body": "Why",
                        "url": "https://github.com/o/one/pull/7", "state": "OPEN",
                        "isDraft": false, "author": {"login": "ann"}, "baseRefName": "main",
                        "headRefName": "fix", "baseRefOid": base, "headRefOid": head,
                        "additions": 1, "deletions": 1, "files": {"pageInfo": end, "nodes": []},
                        "reviewThreads": {"pageInfo": end, "nodes": [{"id": "T_1",
                            "isResolved": true, "isOutdated": false, "path": "a.rs", "line": 1,
                            "originalLine": 1, "startLine": null, "diffSide": "RIGHT",
                            "startDiffSide": null, "subjectType": "LINE",
                            "comments": {"pageInfo": end, "nodes": [on_line]}}]},
                        "timelineItems": {"pageInfo": end, "nodes": comments},
                    }}}}))
                } else if query.contains("issue(number") {
                    Ok(
                        json!({"data": {"repository": {"issue": {"id": "I_8", "number": 8,
                        "title": "Crash", "body": "It does.", "state": "OPEN",
                        "url": "https://github.com/o/one/issues/8",
                        "createdAt": "2026-12-01T00:00:00Z", "author": {"login": "ann"},
                        "comments": {"pageInfo": end, "nodes": comments}}}}}),
                    )
                } else {
                    Err("not read".into())
                }
            })))
        })))
    });
    let to = |page: &str, n: u64| format!("https://github.com/o/one/{page}#issuecomment-{n}");
    for page in ["pull/7", "issues/8"] {
        *count.lock().unwrap() = 40;
        follow(&ws, cx, &to(page, 20));
        let first = led_to(cx).expect("the comment is in view").top();
        // Another is brought to the same place, and marked in its stead.
        follow(&ws, cx, &to(page, 10));
        assert_eq!(led_to(cx).unwrap().top(), first, "{page}");
        // It is let go once the user scrolls.
        let position = led_to(cx).unwrap().center();
        cx.simulate_event(gpui::ScrollEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(60.))),
            ..Default::default()
        });
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert_eq!(led_to(cx).unwrap().top(), first + gpui::px(60.), "{page}");
        // One written since is read.
        *count.lock().unwrap() = 41;
        follow(&ws, cx, &to(page, 41));
        assert!(led_to(cx).is_some(), "{page}");
    }
    // One that is gone is said to be.
    let issue = |cx: &mut VisualTestContext| {
        let find = |ws: &Workspace| {
            let shown = ws.issue_tabs.values().next().unwrap();
            shown.error.clone().unwrap_or_default()
        };
        cx.update(|_, cx| find(ws.read(cx)))
    };
    assert_eq!(issue(cx), "");
    follow(&ws, cx, &to("issues/8", 99));
    assert!(issue(cx).contains("was deleted"));
    follow(&ws, cx, &to("pull/7", 99));
    let pull = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| ws.read(cx).active_view().unwrap().diff().unwrap().clone())
    };
    let diff = pull(cx);
    let notice = cx.update(|_, cx| diff.read(cx).notice.clone().unwrap_or_default());
    assert!(notice.contains("could not show the comment"), "{notice}");

    // One on a line shows its thread in the diff, resolved as it is.
    follow(&ws, cx, "https://github.com/o/one/pull/7/files#r5");
    cx.update(|_, cx| {
        let expanded = &diff.read(cx).pr.expanded;
        assert!(expanded.contains("T_1"), "{expanded:?}");
    });
}

#[gpui::test]
fn the_palette_opens_a_link_copied_or_pasted(cx: &mut TestAppContext) {
    let (dir, clones) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    make(dir.path(), "o/one");
    let link = "detente://open?repo=o/one&path=a.rs";
    let (ws, cx) = open(cx, &[dir.path()], clones.path(), link);
    let titles = |cx: &mut VisualTestContext| -> Vec<String> {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let palette = ws.read(cx).palette.as_ref().expect("open");
            let shown = palette.shown.iter();
            shown.map(|&at| palette.entries[at].title.clone()).collect()
        })
    };
    cx.write_to_clipboard(ClipboardItem::new_string("some text".into()));
    cx.dispatch_action(detente_gui::OpenLink);
    assert!(titles(cx).is_empty());
    cx.simulate_input("#9");
    assert_eq!(titles(cx), ["Open #9"]);
    cx.simulate_keystrokes("escape");

    let copied = "https://github.com/o/one/pull/5/files";
    cx.write_to_clipboard(ClipboardItem::new_string(copied.into()));
    cx.dispatch_action(detente_gui::OpenLink);
    assert_eq!(titles(cx), ["Open o/one#5"]);
    // Typing another takes its place.
    cx.simulate_input("#8");
    assert_eq!(titles(cx), ["Open #8"]);
    cx.simulate_keystrokes("escape");
    cx.dispatch_action(detente_gui::OpenLink);
    assert_eq!(titles(cx), ["Open o/one#5"]);
    cx.simulate_keystrokes("enter");
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#5"));

    // Among the commands too, where it is none to run again.
    cx.dispatch_action(detente_gui::CommandPalette);
    cx.simulate_input("o/one#6");
    assert_eq!(titles(cx), ["Open o/one#6"]);
    cx.simulate_keystrokes("enter");
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#6"));
    let ran = cx.update(|_, cx| {
        let ran = cx.try_global::<detente_gui::palette::RecentCommands>();
        ran.map(|ran| ran.0.clone()).unwrap_or_default()
    });
    assert!(ran.is_empty(), "{ran:?}");
}

#[gpui::test]
fn the_command_line_hands_a_link_over(cx: &mut TestAppContext) {
    let (dir, clones) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (one, two) = (dir.path().join("one"), dir.path().join("two"));
    make(&one, "o/one");
    make(&two, "o/two");
    let link = "detente://pr/o/one/1";
    let (ws, cx) = open(cx, &[&one], clones.path(), link);
    let start = |cx: &mut VisualTestContext, link: &str, from: Option<&Path>| {
        let command = Command::Start {
            path: Some(link.into()),
            from: from.map(Path::to_owned),
        };
        let request = Request {
            id: 1,
            target: Target::Focused,
            session: None,
            named: false,
            command,
        };
        let started = cx.update(|_, cx| detente_gui::instance::execute(request, cx));
        assert!(matches!(started, Ok(Outcome::Starting)));
    };
    start(cx, "https://github.com/o/one/pull/2", None);
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#2"));
    // The folder it was asked for in needs not be one opened before.
    start(cx, "https://github.com/o/two/pull/3", Some(&one));
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#2"));
    assert_eq!(notice(&ws, cx), "o/two is in no folder opened here");
    start(cx, "https://github.com/o/two/pull/3", Some(&two));
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/two#3"));
}

/// Has GitHub say commits came from the pull request `number`, or none, and nothing else.
/// Returns the commits asked of.
fn commits_of(cx: &mut VisualTestContext, number: Option<u64>) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    cx.update(|_, cx| {
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            let seen = seen.clone();
            Ok(Client::new(Box::new(move |body: Value| {
                let Some(sha) = body["variables"]["sha"].as_str() else {
                    return Err("offline".into());
                };
                seen.lock().unwrap().push(sha.to_owned());
                let pulls: Vec<Value> = (number.iter())
                    .map(|number| {
                        json!({"number": number, "state": "MERGED",
                            "repository": {"nameWithOwner": "o/one"}})
                    })
                    .collect();
                Ok(json!({"data": {"repository": {"object":
                    {"associatedPullRequests": {"nodes": pulls}}}}}))
            })))
        })))
    });
    asked
}

fn hash(dir: &Path, rev: &str) -> String {
    let out = Std::new("git")
        .args(["rev-parse", rev])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[gpui::test]
fn a_line_leads_to_the_pull_request_it_came_from(cx: &mut TestAppContext) {
    let (dir, clones) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let one = dir.path().join("one");
    make(&one, "o/one");
    let file = "detente://open?repo=o/one&path=a.rs&line=1";
    let (ws, cx) = open(cx, &[&one], clones.path(), file);
    let asked = commits_of(cx, Some(5));

    // The first line is changed in the work tree.
    cx.dispatch_action(detente_gui::PullOfLine);
    cx.run_until_parked();
    assert_eq!(notice(&ws, cx), "the line is not committed yet");
    assert!(asked.lock().unwrap().is_empty());

    follow(&ws, cx, "detente://open?repo=o/one&path=a.rs&line=2");
    cx.dispatch_action(detente_gui::PullOfLine);
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#5"));
    assert_eq!(*asked.lock().unwrap(), [hash(&one, "v1")]);
}

#[gpui::test]
fn a_link_to_a_comparison_shows_what_changed(cx: &mut TestAppContext) {
    let (dir, clones) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let one = dir.path().join("one");
    make(&one, "o/one");
    git(&one, &["checkout", "-q", "-b", "fix/x"]);
    git(&one, &["commit", "-qam", "two"]);
    git(&one, &["checkout", "-q", "main"]);
    git(&one, &["commit", "-q", "--allow-empty", "-m", "three"]);
    let page = "https://github.com/o/one/compare/";
    let link = format!("{page}v1...fix/x");
    let (ws, cx) = open(cx, &[&one], clones.path(), &link);
    let between = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_, cx| {
            let ws = ws.read(cx);
            let diff = ws.active_view().unwrap().diff().unwrap().read(cx);
            (diff.base.clone(), diff.rev.clone())
        })
    };
    let to = Some("fix/x".to_owned());
    assert_eq!(between(cx), ("v1".into(), to.clone()));
    // From where the two parted, unless the link says otherwise.
    follow(&ws, cx, &format!("{page}main...fix/x"));
    assert_eq!(between(cx), (hash(&one, "v1"), to.clone()));
    follow(&ws, cx, &format!("{page}main..fix/x"));
    assert_eq!(between(cx), ("main".into(), to));
}

#[gpui::test]
fn a_commit_without_a_pull_request_leads_to_its_page(cx: &mut TestAppContext) {
    let (dir, clones) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let one = dir.path().join("one");
    make(&one, "o/one");
    let sha = hash(&one, "v1");
    let commit = format!("https://github.com/o/one/commit/{sha}");
    let (ws, cx) = open(cx, &[&one], clones.path(), &commit);
    commits_of(cx, None);
    let click = |cx: &mut VisualTestContext| {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let button = cx.debug_bounds("pull-of-commit").expect("a button");
        cx.simulate_click(button.center(), Modifiers::default());
        cx.run_until_parked();
    };
    click(cx);
    let title = cx.update(|_, cx| {
        let ws = ws.read(cx);
        ws.active_view().unwrap().diff().unwrap().read(cx).title()
    });
    assert_eq!(title, format!("detente: a.rs {} one", &sha[..7]));
    let why = format!("no pull request of o/one has commit {}", &sha[..7]);
    assert_eq!(notice(&ws, cx), why);
    let page = cx.debug_bounds("notice-page").expect("a button");
    cx.simulate_click(page.center(), Modifiers::default());
    assert_eq!(cx.opened_url(), Some(commit));

    commits_of(cx, Some(5));
    click(cx);
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#5"));
}

#[gpui::test]
fn a_removed_line_of_a_renamed_file_is_of_the_old_path(cx: &mut TestAppContext) {
    let (dir, clones) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let one = dir.path().join("one");
    make(&one, "o/one");
    std::fs::write(one.join("a.rs"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
    git(&one, &["commit", "-qam", "more"]);
    git(&one, &["mv", "a.rs", "b.rs"]);
    std::fs::write(one.join("b.rs"), "one\ntwo\nthree\nfour\n").unwrap();
    git(&one, &["commit", "-qam", "move"]);
    let sha = hash(&one, "HEAD");
    let commit = format!("https://github.com/o/one/commit/{sha}");
    let (ws, cx) = open(cx, &[&one], clones.path(), &commit);
    let link = cx.update(|_, cx| ws.read(cx).github_link(cx)).unwrap().url;
    let base = hash(&one, "HEAD~1");
    assert_eq!(
        link,
        format!("https://github.com/o/one/blob/{base}/a.rs#L5")
    );

    let asked = commits_of(cx, Some(5));
    cx.dispatch_action(detente_gui::PullOfLine);
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#5"));
    assert_eq!(*asked.lock().unwrap(), [base]);
}

/// What the user went on to while a link's repository was looked for stays in front of it.
#[gpui::test]
fn what_a_link_leads_to_opens_behind_what_was_gone_on_to(cx: &mut TestAppContext) {
    let (dir, clones) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let one = dir.path().join("one");
    make(&one, "o/one");
    let (ws, cx) = open(cx, &[&one], clones.path(), "o/one#1");
    // Of two links handed over at once, the last is in front, in an empty window too.
    let close = |cx: &mut VisualTestContext, id: u64| {
        let closed = cx.update(|window, cx| ws.update(cx, |ws, cx| ws.close(id, window, cx)));
        closed.unwrap();
    };
    close(cx, 1);
    for (first, last) in [("o/one#1", "o/one#2"), ("o/one#3", "o/one#4")] {
        let urls = [first, last].map(String::from).to_vec();
        cx.update(|_, cx| detente_gui::links::open_all(urls, cx));
        assert_eq!(shown(&ws, cx).as_deref(), Some(last));
    }
    let tabs = |cx: &mut VisualTestContext| cx.update(|_, cx| ws.read(cx).tabs().count());
    assert_eq!(tabs(cx), 4);

    let front = |cx: &mut VisualTestContext, ask: &dyn Fn(&mut VisualTestContext)| {
        ask(cx);
        cx.update(|window, cx| ws.update(cx, |ws, cx| ws.show_settings(None, window, cx)));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let settings = matches!(ws.read(cx).active_view(), Some(View::Settings(_)));
            assert!(settings, "what was gone on to");
        });
        notice(&ws, cx)
    };
    let file = "detente://open?repo=o/one&path=a.rs&line=2";
    let said = front(cx, &|cx| {
        cx.update(|window, cx| ws.update(cx, |ws, cx| ws.follow_link(file, window, cx)))
    });
    assert_eq!(said, "a.rs is open in another tab");
    assert_eq!(tabs(cx), 6);

    // So does the pull request a line came from.
    follow(&ws, cx, file);
    commits_of(cx, Some(5));
    let said = front(cx, &|cx| {
        cx.update(|window, cx| ws.update(cx, |ws, cx| ws.pull_of_line(window, cx)))
    });
    assert_eq!(said, "#5 is open in another tab");
    assert_eq!(tabs(cx), 7);
}
