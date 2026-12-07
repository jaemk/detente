//! Pull requests shown in workspace windows (REVIEW-1), in gpui's headless test platform.

use std::path::Path;
use std::process::Command as Std;

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::github::{PullFile, PullRequest, PullState, Repository, Viewed};
use detente_gui::instance::{Instance, execute};
use gpui::{TestAppContext, VisualTestContext};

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
        command,
    };
    let result = cx.update(|cx| execute(request, cx));
    cx.run_until_parked();
    result
}

fn pull(base_oid: &str, head_oid: &str, title: &str) -> PullRequest {
    let file = |path: &str, viewed| PullFile {
        path: path.into(),
        additions: 1,
        deletions: 1,
        viewed,
    };
    PullRequest {
        repository: Repository {
            owner: "o".into(),
            name: "n".into(),
        },
        number: 12,
        title: title.into(),
        body: "Fixes **it**.".into(),
        url: "https://github.com/o/n/pull/12".into(),
        state: PullState::Open,
        draft: false,
        author: Some("me".into()),
        base_ref: "main".into(),
        head_ref: "fix".into(),
        base_oid: base_oid.into(),
        head_oid: head_oid.into(),
        additions: 2,
        deletions: 2,
        files: vec![
            file("a.rs", Viewed::Viewed),
            file("b.rs", Viewed::Dismissed),
        ],
    }
}

#[gpui::test]
fn pull_requests_show_their_changes_from_the_merge_base(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\n").unwrap();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let fork = git(d, &["rev-parse", "HEAD"]);
    git(d, &["checkout", "-q", "-b", "fix"]);
    std::fs::write(d.join("a.rs"), "two\n").unwrap();
    std::fs::write(d.join("b.rs"), "b2\n").unwrap();
    git(d, &["commit", "-qam", "fix"]);
    let head = git(d, &["rev-parse", "HEAD"]);
    // The base branch moves on; its change is not the pull request's.
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("c.rs"), "c\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "main"]);
    let base_tip = git(d, &["rev-parse", "HEAD"]);

    let open = |title: &str, base: &str| Command::OpenPr {
        repo: d.to_path_buf(),
        pull: Box::new(pull(&base_tip, &head, title)),
        base: base.into(),
        pane: None,
    };
    assert_eq!(run(cx, open("Fix", "feed")), Err("no revision feed".into()));
    assert_eq!(
        run(cx, open("Fix", &fork)),
        Ok(Outcome::Opened {
            window: 1,
            view: 1,
            highlight: None
        })
    );
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let ws = ws.read(cx);
            let diff = ws.diff(1).unwrap().read(cx);
            let files: Vec<String> = diff
                .files
                .iter()
                .map(|f| f.path.display().to_string())
                .collect();
            let viewed: Vec<Option<Viewed>> =
                diff.files.iter().map(|f| diff.viewed(&f.path)).collect();
            (
                files,
                viewed,
                diff.pull.as_ref().unwrap().title.clone(),
                diff.description,
                diff.title(),
            )
        })
    };
    let (files, viewed, title, description, window_title) = shown(vcx);
    assert_eq!(files, ["a.rs", "b.rs"], "c.rs is the base branch's change");
    assert_eq!(viewed, [Some(Viewed::Viewed), Some(Viewed::Dismissed)]);
    assert_eq!((title.as_str(), description), ("Fix", true));
    assert_eq!(window_title, "detente: #12 Fix");

    // Opening it again updates the same tab; a plain diff of the same revisions is its own tab.
    assert_eq!(
        run(vcx, open("Fix again", &fork)),
        Ok(Outcome::Opened {
            window: 1,
            view: 1,
            highlight: None
        })
    );
    assert_eq!(shown(vcx).2, "Fix again");
    let diff = run(
        vcx,
        Command::OpenDiff {
            repo: d.to_path_buf(),
            path: None,
            base: Some(fork.clone()),
            rev: Some(head.clone()),
            pane: None,
        },
    );
    assert_eq!(
        diff,
        Ok(Outcome::Opened {
            window: 1,
            view: 2,
            highlight: None
        })
    );
    let labels = vcx.update(|_, cx| {
        ws.read(cx)
            .tabs()
            .map(|t| t.view.title(cx))
            .collect::<Vec<_>>()
    });
    assert_eq!(labels[0], "detente: #12 Fix again");
}
