//! The review requests on the welcome page (WORKSP-14), in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Request, Target};
use detente_core::github::Client;
use detente_gui::diff::GitHub;
use detente_gui::instance::Instance;
use detente_gui::pulls::Recent;
use detente_gui::start::RecentFolders;
use gpui::{Modifiers, TestAppContext, VisualTestContext};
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

/// The answer to the search for them: `requests` as (number, repository of `them`).
fn answer(total: u64, requests: &[(u64, &str)]) -> Value {
    let nodes: Vec<Value> = (requests.iter())
        .map(|(number, name)| {
            json!({"number": number, "title": format!("Fix {name}"),
                "url": format!("https://github.com/them/{name}/pull/{number}"),
                "state": "OPEN", "author": {"login": "ann"},
                "repository": {"name": name, "owner": {"login": "them"}}})
        })
        .collect();
    json!({"data": {"search": {"issueCount": total, "nodes": nodes}}})
}

#[gpui::test]
fn the_welcome_page_lists_and_opens_review_requests(cx: &mut TestAppContext) {
    let tool = tempfile::tempdir().unwrap();
    let d = tool.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let origin = "https://github.com/them/tool.git";
    git(d, &["remote", "add", "origin", origin]);

    // What the search answers, and the searches made.
    let found = Arc::new(Mutex::new(Err::<Value, String>("no GitHub token".into())));
    let searched = Arc::new(Mutex::new(Vec::<String>::new()));
    let (answers, record) = (found.clone(), searched.clone());
    let clones = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        detente_gui::init(cx);
        let mut settings = detente_gui::settings::settings(cx).clone();
        settings.clone.dir = clones.path().display().to_string();
        detente_gui::settings::set(settings, cx);
        cx.set_global(Recent(None));
        cx.set_global(RecentFolders {
            file: None,
            folders: vec![d.to_path_buf()],
        });
        cx.set_global(GitHub(Arc::new(move |host: &str| {
            assert_eq!(host, "github.com");
            let (answers, record) = (answers.clone(), record.clone());
            Ok(Client::new(Box::new(
                move |body: Value| match body["variables"]["q"].as_str() {
                    Some(q) => {
                        record.lock().unwrap().push(q.to_owned());
                        answers.lock().unwrap().clone()
                    }
                    None => Err("offline".into()),
                },
            )))
        })));
        detente_gui::requests::init(cx);
    });
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command: Command::Start {
            path: None,
            from: None,
        },
    };
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    cx.foreground_executor().block_test(running).unwrap();
    cx.run_until_parked();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let asked = || std::mem::take(&mut *searched.lock().unwrap()).len();
    let forget = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| detente_gui::requests::forget(cx));
        vcx.run_until_parked();
    };

    // Without a token the page does not mention them, and does not ask again as it is drawn.
    assert!(vcx.debug_bounds("welcome").is_some());
    assert!(vcx.debug_bounds("welcome-requests").is_none());
    assert_eq!(asked(), 1);
    vcx.update(|_, cx| cx.refresh_windows());
    vcx.run_until_parked();
    assert_eq!(asked(), 0);

    // Signed in, it reads them; without any it does not mention them either.
    *found.lock().unwrap() = Ok(answer(0, &[]));
    forget(vcx);
    assert_eq!(asked(), 1);
    assert!(vcx.debug_bounds("welcome-requests").is_none());

    *found.lock().unwrap() = Ok(answer(7, &[(3, "tool"), (4, "else")]));
    forget(vcx);
    assert!(vcx.debug_bounds("welcome-requests").is_some());
    let row = |vcx: &mut VisualTestContext, row: &'static str| {
        let bounds = vcx.debug_bounds(row).unwrap();
        vcx.simulate_click(bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    };

    // One of a repository in no folder known offers to clone it.
    row(vcx, "welcome-request-1");
    let ws = w.workspace.clone();
    let notice = vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert_eq!(
        notice.as_deref(),
        Some("them/else is in no folder opened here")
    );
    assert_eq!(vcx.update(|_, cx| ws.read(cx).tabs().count()), 0);

    row(vcx, "welcome-request-0");
    let shown = vcx.update(|_, cx| {
        let ws = ws.read(cx);
        ws.tabs().count()
    });
    assert_eq!(shown, 1, "its tab, in this window");
    assert!(vcx.debug_bounds("welcome").is_none());
}
