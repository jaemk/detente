//! Signing in to GitHub from the window (ARCH-3), in gpui's headless test platform.

use std::collections::VecDeque;
use std::path::Path;
use std::process::Command as Std;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use detente_core::command::{Command, Request, Target};
use detente_core::git::Repo;
use detente_core::github::Repository;
use detente_core::github_app::{AppToken, Code, Polled};
use detente_gui::diff::GitHub;
use detente_gui::instance::Instance;
use detente_gui::pulls::{ListTab, Recent};
use detente_gui::sign_in::{Service, SigningIn, Step};
use detente_gui::workspace::{View, Workspace};
use gpui::{App, Entity, Modifiers, TestAppContext, VisualTestContext};

const NO_TOKEN: &str = "no GitHub token: run `detente auth login` or `gh auth login`";

/// GitHub and the keychain, answering what the test has put here.
#[derive(Default)]
struct Fake {
    starts: AtomicU64,
    refuse_start: Mutex<Option<String>>,
    polls: Mutex<VecDeque<Result<Polled, String>>>,
    kept: Mutex<Vec<String>>,
    installed: AtomicBool,
    used: Arc<AtomicBool>,
}

impl Service for Fake {
    fn start(&self) -> Result<Code, String> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        if let Some(error) = self.refuse_start.lock().unwrap().take() {
            return Err(error);
        }
        Ok(Code {
            device_code: "device".into(),
            user_code: "ABCD-1234".into(),
            uri: "https://github.com/login/device".into(),
            interval: Duration::from_secs(5),
            expires_in: Duration::from_secs(60),
        })
    }

    fn poll(&self, _: &Code) -> Result<Polled, String> {
        (self.polls.lock().unwrap().pop_front()).unwrap_or(Ok(Polled::Waiting))
    }

    fn keep(&self, token: &AppToken) -> Result<String, String> {
        self.kept.lock().unwrap().push(token.token.clone());
        Ok("octo".into())
    }

    fn installed(&self, _: &AppToken) -> bool {
        self.installed.load(Ordering::SeqCst)
    }

    fn used(&self, _: &mut App) {
        self.used.store(true, Ordering::SeqCst);
    }
}

impl Fake {
    fn then_poll(&self, answer: Result<Polled, String>) {
        self.polls.lock().unwrap().push_back(answer);
    }
}

fn done() -> Result<Polled, String> {
    Ok(Polled::Done(AppToken {
        token: "ghu_new".into(),
        expires: None,
        refresh: None,
        client_id: "client".into(),
    }))
}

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

/// A window on a repository of github.com, with `fake` to sign in with. Until the sign in is
/// used, GitHub cannot be asked for want of a token; then it answers that it is down.
fn window<'a>(
    dir: &Path,
    fake: &Arc<Fake>,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    git(dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("a.rs"), "one\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "one"]);
    git(
        dir,
        &["remote", "add", "origin", "https://github.com/o/n.git"],
    );
    let used = fake.used.clone();
    cx.update(|cx| {
        detente_gui::init(cx);
        cx.set_global(Recent(None));
        cx.set_global(SigningIn(fake.clone()));
        cx.set_global(GitHub(Arc::new(move |_: &str| {
            Err(match used.load(Ordering::SeqCst) {
                true => "GitHub is down".into(),
                false => NO_TOKEN.into(),
            })
        })));
    });
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command: Command::Open {
            repo: dir.to_path_buf(),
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
    let window = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(window.handle, cx).into_mut();
    (window.workspace, vcx)
}

fn step(ws: &Entity<Workspace>, vcx: &mut VisualTestContext) -> Option<Step> {
    vcx.run_until_parked();
    vcx.update(|_, cx| Some(ws.read(cx).signing_in.as_ref()?.step.clone()))
}

fn pass(vcx: &mut VisualTestContext, secs: u64) {
    vcx.executor().advance_clock(Duration::from_secs(secs));
    vcx.run_until_parked();
}

fn click(vcx: &mut VisualTestContext, id: &'static str) {
    vcx.run_until_parked();
    let at = vcx.debug_bounds(id).unwrap_or_else(|| panic!("no {id}"));
    vcx.simulate_click(at.center(), Modifiers::default());
    vcx.run_until_parked();
}

#[gpui::test]
fn an_error_for_want_of_a_token_signs_in(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let (ws, vcx) = window(dir.path(), &fake, cx);
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    let error = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| ws.read(cx).pull_list.as_ref().unwrap().error.clone())
    };
    vcx.run_until_parked();
    assert_eq!(error(vcx).as_deref(), Some(NO_TOKEN));

    // A tab that could not be read for the same reason says it once.
    let show = |vcx: &mut VisualTestContext, tab| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.set_list_tab(tab, window, cx)));
        // A search waits for the typing to end.
        pass(vcx, 1);
        ["list-sign-in", "search-sign-in"].map(|id| vcx.debug_bounds(id).is_some())
    };
    assert_eq!(show(vcx, ListTab::Issues), [false, true]);
    assert_eq!(show(vcx, ListTab::Yours), [true, false]);

    click(vcx, "list-sign-in");
    let code = Step::Code {
        code: "ABCD-1234".into(),
        uri: "https://github.com/login/device".into(),
    };
    assert_eq!(step(&ws, vcx), Some(code.clone()));
    click(vcx, "sign-in-copy");
    let copied = vcx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("ABCD-1234"));
    click(vcx, "sign-in-open");
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://github.com/login/device")
    );

    // Asked for again, it goes on with the same code.
    vcx.dispatch_action(detente_gui::SignIn);
    assert_eq!(fake.starts.load(Ordering::SeqCst), 1);
    fake.then_poll(Err("could not reach GitHub: timed out".into()));
    fake.then_poll(done());
    pass(vcx, 5);
    assert_eq!(step(&ws, vcx), Some(code));
    pass(vcx, 5);

    // Signed in, the lists are read again with the new token, and the app is to be installed.
    let login = "octo".to_owned();
    assert_eq!(
        step(&ws, vcx),
        Some(Step::Install {
            login: login.clone()
        })
    );
    assert_eq!(*fake.kept.lock().unwrap(), ["ghu_new"]);
    assert_eq!(error(vcx).as_deref(), Some("GitHub is down"));
    assert!(vcx.debug_bounds("list-sign-in").is_none());
    click(vcx, "sign-in-install");
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://github.com/apps/detente-app/installations/new")
    );
    // Where an organization does not allow it, there are other tokens.
    click(vcx, "other-token");
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some(detente_core::github::OTHER_TOKENS)
    );
    fake.installed.store(true, Ordering::SeqCst);
    pass(vcx, 5);
    assert_eq!(step(&ws, vcx), Some(Step::Done { login }));
    click(vcx, "sign-in-close");
    assert_eq!(step(&ws, vcx), None);
}

#[gpui::test]
fn open_issues_and_runs_are_read_again_once_signed_in(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let (ws, vcx) = window(dir.path(), &fake, cx);
    let repo = Repo::discover(dir.path()).unwrap();
    let run = vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.list_pulls(cx).unwrap();
            ws.open_issue(7, window, cx);
            ws.open_issue_tab(window, cx);
            let of = Repository::new("o", "n");
            ws.open_run(repo, of, 9, window, cx).unwrap();
            match ws.active_view() {
                Some(View::Run(run)) => run.clone(),
                _ => panic!("the run is not in front"),
            }
        })
    });
    vcx.run_until_parked();
    let errors = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let issue = ws.read(cx).issue_tabs.values().next().unwrap();
            [issue.error.clone(), run.read(cx).error.clone()].map(Option::unwrap_or_default)
        })
    };
    assert_eq!(errors(vcx), [NO_TOKEN, NO_TOKEN]);
    vcx.dispatch_action(detente_gui::SignIn);
    vcx.run_until_parked();
    fake.then_poll(done());
    pass(vcx, 5);
    assert_eq!(errors(vcx), ["GitHub is down", "GitHub is down"]);
}

#[gpui::test]
fn a_failed_sign_in_is_tried_again(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    fake.installed.store(true, Ordering::SeqCst);
    let (ws, vcx) = window(dir.path(), &fake, cx);
    let failed = |error: &str| Some(Step::Failed(error.into()));

    *fake.refuse_start.lock().unwrap() = Some("the keychain cannot be read".into());
    vcx.dispatch_action(detente_gui::SignIn);
    assert_eq!(step(&ws, vcx), failed("the keychain cannot be read"));

    // A code nobody types.
    click(vcx, "sign-in-again");
    assert!(matches!(step(&ws, vcx), Some(Step::Code { .. })));
    for _ in 0..12 {
        pass(vcx, 5);
    }
    assert_eq!(step(&ws, vcx), failed("the code expired"));

    click(vcx, "sign-in-again");
    fake.then_poll(done());
    pass(vcx, 5);
    let login = "octo".to_owned();
    assert_eq!(step(&ws, vcx), Some(Step::Done { login }));
}

#[gpui::test]
fn escape_ends_the_sign_in(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let (ws, vcx) = window(dir.path(), &fake, cx);
    let keys_at = |vcx: &mut VisualTestContext| vcx.update(|window, cx| window.focused(cx));
    let before = keys_at(vcx);
    vcx.dispatch_action(detente_gui::SignIn);
    assert!(matches!(step(&ws, vcx), Some(Step::Code { .. })));
    assert_ne!(keys_at(vcx), before);
    fake.then_poll(done());
    vcx.simulate_keystrokes("escape");
    assert_eq!(step(&ws, vcx), None);
    assert_eq!(keys_at(vcx), before, "the keys go back");
    pass(vcx, 10);
    assert!(
        fake.kept.lock().unwrap().is_empty(),
        "nothing is asked after"
    );
}

#[gpui::test]
fn settings_that_take_the_token_from_elsewhere_are_said(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let (ws, vcx) = window(dir.path(), &fake, cx);
    vcx.update(|_, cx| {
        let text = "[github]\ntoken = \"gh\"";
        let settings = detente_core::settings::Settings::parse(text).unwrap();
        detente_gui::settings::set(settings, cx);
    });
    vcx.dispatch_action(detente_gui::SignIn);
    let Some(Step::Failed(error)) = step(&ws, vcx) else {
        panic!("it went on");
    };
    assert!(error.contains("from `gh auth token`"), "{error}");
    assert_eq!(fake.starts.load(Ordering::SeqCst), 0);
}

#[gpui::test]
fn the_notice_and_the_pull_request_offer_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let (ws, vcx) = window(dir.path(), &fake, cx);
    let say = |notice: &str, vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            ws.update(cx, |ws, cx| {
                ws.notice = Some(notice.to_owned());
                cx.notify();
            })
        });
        vcx.run_until_parked();
        vcx.debug_bounds("notice-sign-in").is_some()
    };
    assert!(say(&format!("could not open: {NO_TOKEN}"), vcx));
    assert!(!say("could not open: no such file", vcx));

    // A pull request viewed before opens with why it was not read, and is read once signed in.
    let state = tempfile::tempdir().unwrap();
    let recent = state.path().join("recent.json");
    let viewed = r#"[{"repository": "o/n", "number": 3, "title": "Old", "author": null,
                      "draft": false, "url": "u3"}]"#;
    std::fs::write(&recent, viewed).unwrap();
    vcx.update(|window, cx| {
        cx.set_global(Recent(Some(recent)));
        ws.update(cx, |ws, cx| ws.list_pulls(cx)).unwrap();
        ws.update(cx, |ws, cx| ws.focus_pull_list(window, cx));
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("down enter");
    let error = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let view = ws.read(cx).active_view()?.diff()?.read(cx);
            view.pr.sync_error.clone()
        })
    };
    let refused = format!("could not read the pull request: {NO_TOKEN}");
    assert_eq!(error(vcx), Some(refused));
    fake.then_poll(done());
    click(vcx, "pull-sign-in");
    pass(vcx, 5);
    let down = "could not read the pull request: GitHub is down";
    assert_eq!(error(vcx).as_deref(), Some(down));
    assert!(vcx.debug_bounds("pull-sign-in").is_none());
}

#[gpui::test]
fn every_window_is_read_again_once_one_signs_in(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let (first, vcx) = window(dir.path(), &fake, cx);
    let request = Request {
        id: 2,
        target: Target::New,
        session: None,
        named: false,
        command: Command::Open {
            repo: dir.path().to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    };
    let running = vcx.update(|_, cx| {
        cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await)
    });
    vcx.foreground_executor().block_test(running).unwrap();
    vcx.run_until_parked();
    let windows = vcx.update(|_, cx| cx.global::<Instance>().windows.clone());
    let workspaces: Vec<_> = windows.into_iter().map(|w| w.workspace).collect();
    assert_eq!(workspaces.len(), 2);
    vcx.update(|_, cx| {
        for ws in &workspaces {
            ws.update(cx, |ws, cx| ws.list_pulls(cx)).unwrap();
        }
    });
    vcx.run_until_parked();
    let errors = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let error = |ws: &Entity<Workspace>| ws.read(cx).pull_list.as_ref()?.error.clone();
            workspaces.iter().filter_map(error).collect::<Vec<_>>()
        })
    };
    assert_eq!(errors(vcx), [NO_TOKEN, NO_TOKEN]);
    vcx.update(|window, cx| first.update(cx, |ws, cx| ws.sign_in(window, cx)));
    vcx.run_until_parked();
    fake.then_poll(done());
    pass(vcx, 5);
    assert_eq!(errors(vcx), ["GitHub is down", "GitHub is down"]);
}
