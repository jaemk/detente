//! Opening links to pull requests, files, and repositories (WORKSP-17), in gpui's headless test
//! platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::Arc;

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::github::Client;
use detente_gui::diff::GitHub;
use detente_gui::instance::Instance;
use detente_gui::pulls::Recent;
use detente_gui::start::RecentFolders;
use detente_gui::workspace::Workspace;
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
    make(dir.path(), "o/one");
    let link = "detente://pr/o/one/1";
    let (ws, cx) = open(cx, &[dir.path()], clones.path(), link);
    let started = cx.update(|_, cx| {
        let command = Command::Start {
            path: Some("https://github.com/o/one/pull/2".into()),
        };
        let request = Request {
            id: 1,
            target: Target::Focused,
            session: None,
            named: false,
            command,
        };
        detente_gui::instance::execute(request, cx)
    });
    assert!(matches!(started, Ok(Outcome::Starting)));
    assert_eq!(shown(&ws, cx).as_deref(), Some("o/one#2"));
}
