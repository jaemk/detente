//! Whose token GitHub is asked with, and using another (ARCH-3), in gpui's headless test
//! platform.

use std::path::Path;
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Request, Target};
use detente_core::github::{Account, Lacking, Repository};
use detente_core::settings::{GitHub as Settings, TokenSource};
use detente_gui::account::Service;
use detente_gui::diff::GitHub;
use detente_gui::instance::Instance;
use detente_gui::pulls::Recent;
use detente_gui::workspace::Workspace;
use gpui::{App, Entity, Modifiers, TestAppContext, VisualTestContext};

const NOT_INSTALLED: &str = "the GitHub App is not installed on this repository, or may not do \
                             this there: install the GitHub App at \
                             https://github.com/apps/detente-app/installations/new, or use another \
                             token (see https://jaemk.github.io/detente/guide/github-token.html\
                             #where-the-app-cannot-be-installed)";

/// The keychain and `gh`.
#[derive(Default)]
struct Fake {
    /// Whether the keychain has the GitHub App's token still.
    signed_out: Mutex<bool>,
    /// Whether `gh` has no token.
    no_gh: bool,
    /// Where the app lacks a permission.
    lacking: Mutex<Vec<Lacking>>,
    /// What was done, in order.
    did: Mutex<Vec<&'static str>>,
}

impl Service for Fake {
    fn read(&self, settings: &Settings) -> Result<Account, String> {
        self.did.lock().unwrap().push("read");
        let gh = settings.token == TokenSource::Gh || *self.signed_out.lock().unwrap();
        Ok(Account {
            login: if gh { "hubber" } else { "octo" }.into(),
            source: if gh {
                TokenSource::Gh
            } else {
                TokenSource::Keychain
            },
            app: !gh,
            gh: !gh && !self.no_gh,
            lacking: self.lacking.lock().unwrap().clone(),
        })
    }

    fn sign_out(&self) -> Result<(), String> {
        self.did.lock().unwrap().push("sign out");
        *self.signed_out.lock().unwrap() = true;
        Ok(())
    }

    fn used(&self, _: &mut App) {
        self.did.lock().unwrap().push("used");
    }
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

/// Has no token anywhere.
struct NoToken;

impl Service for NoToken {
    fn read(&self, _: &Settings) -> Result<Account, String> {
        Err("no GitHub token".into())
    }

    fn sign_out(&self) -> Result<(), String> {
        Ok(())
    }

    fn used(&self, _: &mut App) {}
}

#[gpui::test]
fn the_welcome_page_has_the_next_steps_until_a_repository_was_opened(cx: &mut TestAppContext) {
    use detente_gui::start::RecentFolders;
    let fake = Arc::new(Fake::default());
    let recent = |folders| RecentFolders {
        file: None,
        folders,
    };
    cx.update(|cx| {
        detente_gui::init(cx);
        cx.set_global(recent(vec![]));
        detente_gui::account::init_with(fake.clone(), cx);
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
    assert_eq!(*fake.did.lock().unwrap(), ["read"], "once");
    assert!(vcx.debug_bounds("signed-in").is_some());
    assert!(vcx.debug_bounds("first-sign-in").is_none());
    click(vcx, "copy-connect");
    let copied = vcx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(detente_gui::first_run::CONNECT));
    // It says so for a moment.
    assert!(vcx.debug_bounds("copy-connect-copied").is_some());
    assert!(vcx.debug_bounds("copy-connect").is_none());
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("copy-connect").is_some());

    // Not signed in, it offers to.
    vcx.update(|_, cx| {
        detente_gui::account::init_with(Arc::new(NoToken), cx);
        cx.refresh_windows();
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("signed-in").is_none());
    assert!(vcx.debug_bounds("first-sign-in").is_some());

    vcx.update(|_, cx| {
        cx.set_global(recent(vec!["/r".into()]));
        cx.refresh_windows();
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("welcome").is_some());
    assert!(vcx.debug_bounds("first-steps").is_none());
}

/// A window on a repository of github.com where every request to GitHub is refused, as the app
/// is not installed there.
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
    let config = dir.join("config.toml");
    std::fs::write(&config, "").unwrap();
    cx.update(|cx| {
        detente_gui::init(cx);
        detente_gui::settings::load(config, cx);
        cx.set_global(Recent(None));
        cx.set_global(GitHub(Arc::new(|_: &str| Err(NOT_INSTALLED.into()))));
        detente_gui::account::init_with(fake.clone(), cx);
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

fn click(vcx: &mut VisualTestContext, id: &'static str) {
    vcx.run_until_parked();
    let at = vcx.debug_bounds(id).unwrap_or_else(|| panic!("no {id}"));
    vcx.simulate_click(at.center(), Modifiers::default());
    vcx.run_until_parked();
}

fn login(vcx: &mut VisualTestContext) -> String {
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let account = detente_gui::account::current(cx).expect("not read");
        account.clone().unwrap().login
    })
}

fn list(ws: &Entity<Workspace>, vcx: &mut VisualTestContext) {
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_pulls(cx)))
        .unwrap();
    vcx.run_until_parked();
}

#[gpui::test]
fn the_list_says_whose_token_is_used_and_the_settings_sign_out(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let (ws, vcx) = window(dir.path(), &fake, cx);
    // Reading it may ask for the keychain: not before it is of use.
    assert!(vcx.update(|_, cx| detente_gui::account::current(cx).is_none()));
    list(&ws, vcx);
    assert_eq!(login(vcx), "octo");
    click(vcx, "account");
    assert!(vcx.debug_bounds("settings-account").is_some());

    click(vcx, "settings-sign-out");
    vcx.simulate_prompt_answer("Cancel");
    assert_eq!(login(vcx), "octo");
    click(vcx, "settings-sign-out");
    vcx.simulate_prompt_answer("Sign Out");
    // What is used now is `gh`'s token, which is not detente's to remove.
    assert_eq!(login(vcx), "hubber");
    assert!(vcx.debug_bounds("settings-sign-out").is_none());
    assert!(vcx.debug_bounds("settings-sign-in").is_some());
    let did = fake.did.lock().unwrap().clone();
    assert_eq!(did, ["read", "sign out", "used", "read"]);
}

#[gpui::test]
fn what_the_app_may_not_do_offers_to_install_it_or_gh_s_token(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let (ws, vcx) = window(dir.path(), &fake, cx);
    list(&ws, vcx);
    click(vcx, "list-sign-in-page");
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://github.com/o/n/pulls")
    );
    click(vcx, "install-app");
    let install = "https://github.com/apps/detente-app/installations/new";
    assert_eq!(vcx.opened_url().as_deref(), Some(install));

    click(vcx, "use-gh");
    let config = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
    assert_eq!(config, "[github]\ntoken = \"gh\"\n");
    assert_eq!(login(vcx), "hubber");
    // Still refused, there is no other token to offer.
    assert!(vcx.debug_bounds("install-app").is_some());
    assert!(vcx.debug_bounds("use-gh").is_none());
}

#[gpui::test]
fn without_gh_other_tokens_are_explained(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake {
        no_gh: true,
        ..Fake::default()
    });
    let (ws, vcx) = window(dir.path(), &fake, cx);
    list(&ws, vcx);
    assert!(vcx.debug_bounds("use-gh").is_none());
    assert!(vcx.debug_bounds("accept-permissions-0").is_none());
    click(vcx, "other-token");
    let page = vcx.opened_url();
    assert_eq!(page.as_deref(), Some(detente_core::github::OTHER_TOKENS));
}

#[gpui::test]
fn permissions_the_app_lacks_are_accepted_on_github(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let url = "https://github.com/settings/installations/1";
    let fake = Arc::new(Fake::default());
    fake.lacking.lock().unwrap().push(Lacking {
        account: "o".into(),
        url: url.into(),
        permissions: vec!["Deployments"],
    });
    let (ws, vcx) = window(dir.path(), &fake, cx);
    // Beside what was refused, where installing the app would not mend it.
    list(&ws, vcx);
    assert!(vcx.debug_bounds("install-app").is_some());
    click(vcx, "accept-permissions-0");
    assert_eq!(vcx.opened_url().as_deref(), Some(url));

    // And in the settings, until they are accepted: looked for when the window is come back to.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.close_pull_list(window, cx)));
    vcx.dispatch_action(detente_gui::ShowGitHubSettings);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("accept-permissions-0").is_some());
    fake.lacking.lock().unwrap().clear();
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-account").is_some());
    assert!(vcx.debug_bounds("accept-permissions-0").is_none());
    let reads = fake.did.lock().unwrap().len();
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert_eq!(fake.did.lock().unwrap().len(), reads, "nothing lacks");
}

#[gpui::test]
fn a_log_that_cannot_be_read_links_to_github(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (ws, vcx) = window(dir.path(), &Arc::default(), cx);
    vcx.dispatch_action(detente_gui::ShowCheckLog {
        root: dir.path().to_path_buf(),
        repository: Repository {
            host: "github.com".into(),
            owner: "o".into(),
            name: "n".into(),
        },
        job: 7,
        name: "build".into(),
        step: None,
        failed: false,
    });
    click(vcx, "notice-page");
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://github.com/o/n/runs/7")
    );
    // Another notice is not of that page.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.tell("something else", cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("notice-page").is_none());
}
