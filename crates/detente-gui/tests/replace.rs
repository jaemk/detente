//! Replacing text in the work tree's files (NAVIGA-13).

use std::path::Path;
use std::process::Command as Std;

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::git::Repo;
use detente_core::recent::{Reopen, SavedNode, SavedTab, SavedTabs, save_tabs};
use detente_gui::code::{CodeView, RunTestAt};
use detente_gui::instance::{self, Instance};
use detente_gui::workspace::{View, Workspace};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

fn git(dir: &Path, args: &[&str]) {
    let done = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
}

/// A window on `a.rs` of a repository with `a.rs`, `b.rs`, and `src/c.rs`.
struct Shown<'a> {
    dir: tempfile::TempDir,
    ws: Entity<Workspace>,
    vcx: &'a mut VisualTestContext,
}

fn files() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::create_dir(d.join("src")).unwrap();
    for (file, text) in [
        ("a.rs", "old one\nOld older\n"),
        ("b.rs", "b old\n"),
        ("src/c.rs", "c\nold\n"),
    ] {
        std::fs::write(d.join(file), text).unwrap();
    }
    git(d, &["add", "."]);
    git(d, &["commit", "-q", "-m", "first"]);
    dir
}

fn shown<'a>(cx: &'a mut TestAppContext, rev: Option<&str>) -> Shown<'a> {
    cx.update(detente_gui::init);
    let dir = files();
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command: Command::Open {
            repo: dir.path().to_path_buf(),
            path: "a.rs".into(),
            rev: rev.map(str::to_owned),
            lines: None,
            pane: None,
        },
    };
    let running = cx.update(|cx| cx.spawn(async move |cx| instance::run(None, request, cx).await));
    let done = cx.foreground_executor().block_test(running);
    assert!(matches!(done, Ok(Outcome::Opened { .. })), "{done:?}");
    opened(cx, dir)
}

/// The window opened on the files in `dir`.
fn opened(cx: &mut TestAppContext, dir: tempfile::TempDir) -> Shown<'_> {
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    Shown {
        dir,
        ws: w.workspace.clone(),
        vcx,
    }
}

impl Shown<'_> {
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(path)).unwrap()
    }

    fn code(&mut self) -> Entity<CodeView> {
        self.vcx
            .update(|_, cx| match self.ws.read(cx).active_view() {
                Some(View::Code(code)) => code.clone(),
                _ => panic!("no code view in front"),
            })
    }

    /// Lets a search start and finish.
    fn settle(&mut self) {
        self.vcx
            .executor()
            .advance_clock(std::time::Duration::from_millis(300));
        self.vcx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        self.vcx.run_until_parked();
        let at = self
            .vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no {selector}"));
        self.vcx.simulate_click(at.center(), Modifiers::default());
        self.vcx.run_until_parked();
    }

    /// The picker's heading and the lines it lists, as `PATH:LINE`.
    fn listed(&mut self) -> (String, Vec<String>) {
        self.settle();
        let code = self.code();
        self.vcx.update(|_, cx| {
            let code = code.read(cx);
            let lines = (code.choices.iter())
                .map(|at| format!("{}:{}", at.path.display(), at.line + 1))
                .collect();
            (code.choices_title.clone(), lines)
        })
    }

    /// Opens the boxes, and types both.
    fn replace(&mut self, query: &str, with: &str) {
        self.vcx.simulate_keystrokes("secondary-shift-h");
        self.vcx.simulate_input(query);
        self.vcx.simulate_keystrokes("tab");
        self.vcx.simulate_input(with);
    }

    /// The pending patches' titles and how many places each changes.
    fn pending(&mut self) -> Option<(Option<String>, Option<usize>)> {
        self.vcx.run_until_parked();
        self.vcx.update(|_, cx| {
            let shown = self.ws.read(cx).shown_proposal()?;
            Some((shown.title.clone(), shown.replaces))
        })
    }

    fn notice(&mut self) -> String {
        self.vcx.run_until_parked();
        self.vcx
            .update(|_, cx| self.ws.read(cx).notice.clone().unwrap_or_default())
    }
}

#[gpui::test]
fn text_is_replaced_in_the_files_chosen_and_taken_back_one_by_one(cx: &mut TestAppContext) {
    let mut s = shown(cx, None);
    s.replace("old", "new");
    let (title, lines) = s.listed();
    assert_eq!(title, "Replace everywhere: 4 lines in 3 files");
    assert_eq!(lines, ["a.rs:1", "a.rs:2", "b.rs:1", "src/c.rs:2"]);

    // Which occurrences count changes the list, and what the picker fills.
    s.click("match-word");
    assert_eq!(s.listed().1, ["a.rs:1", "b.rs:1", "src/c.rs:2"]);
    s.click("match-case");
    assert_eq!(s.listed().1, ["a.rs:1", "a.rs:2", "b.rs:1", "src/c.rs:2"]);
    let code = s.code();
    s.vcx.update(|_, cx| {
        assert_eq!(code.read(cx).picker_fills("Old older"), vec![0..3]);
    });

    s.click("replace-preview");
    let title = "\"old\" with \"new\"".to_string();
    assert_eq!(s.pending(), Some((Some(title), Some(4))));
    s.vcx.update(|_, cx| {
        let ws = s.ws.read(cx);
        let diff = ws.diff(ws.proposals[0].view).expect("its diff");
        let label = diff.read(cx).label.clone();
        assert_eq!(label.as_deref(), Some("replace \"old\" with \"new\""));
    });
    assert_eq!(s.read("a.rs"), "old one\nOld older\n", "not made yet");

    // Only in the files left checked, of which none is not accepted.
    s.click("choose-no-files");
    s.click("accept-patch");
    assert!(s.pending().is_some());
    s.click("choose-all-files");
    s.click("patch-file-1");
    s.click("accept-patch");
    assert_eq!(s.read("a.rs"), "new one\nnew older\n");
    assert_eq!(s.read("b.rs"), "b old\n");
    assert_eq!(s.read("src/c.rs"), "c\nnew\n");

    // One file's changes are taken back, then the rest; no agent is told.
    s.click("undo-patch-file-0");
    assert_eq!(s.read("a.rs"), "old one\nOld older\n");
    assert_eq!(s.read("src/c.rs"), "c\nnew\n");
    assert!(
        s.vcx.debug_bounds("undo-patch-file-0").is_none(),
        "one left"
    );
    s.click("undo-patch");
    assert_eq!(s.read("src/c.rs"), "c\nold\n");
    s.vcx.update(|_, cx| {
        let ws = s.ws.read(cx);
        assert!(ws.taken.is_none() && ws.messages.is_empty());
    });
}

#[gpui::test]
fn a_tab_shown_again_replaces_and_runs_tests(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let (kept, dir) = (tempfile::tempdir().unwrap(), files());
    std::fs::write(dir.path().join("notes.txt"), "one\n").unwrap();
    let repo = Repo::discover(dir.path()).unwrap();
    let root = repo.root().to_path_buf();
    let what = Reopen::Code {
        root: root.clone(),
        rev: None,
        path: "notes.txt".into(),
        line: 0,
    };
    let title = "notes.txt".to_owned();
    let layout = SavedNode::Pane {
        tabs: vec![SavedTab { what, title }],
        active: 0,
    };
    let saved = SavedTabs {
        root,
        layout,
        focused: 0,
        expanded: Vec::new(),
    };
    save_tabs(kept.path(), &saved).unwrap();
    let opening = cx.update(|cx| {
        detente_gui::restore::init_at(kept.path().to_path_buf(), cx);
        detente_gui::start::open_window(repo, None, cx)
    });
    cx.foreground_executor().block_test(opening).unwrap();

    let mut s = opened(cx, dir);
    let code = s.code();
    s.vcx
        .update(|_, cx| code.update(cx, |_, cx| cx.emit(RunTestAt(0))));
    assert_eq!(s.notice(), "notes.txt has no tests to run by themselves");
    s.replace("old", "new");
    s.settle();
    s.click("replace-preview");
    let title = "\"old\" with \"new\"".to_string();
    assert_eq!(s.pending(), Some((Some(title), Some(4))));
}

#[gpui::test]
fn what_an_expression_matches_is_replaced(cx: &mut TestAppContext) {
    let mut s = shown(cx, None);
    s.replace("(o)ld (\\w+)", "$2 $1");
    assert_eq!(s.listed().1, Vec::<String>::new());
    s.click("match-expression");
    let (title, lines) = s.listed();
    assert_eq!(title, "Replace everywhere: 1 line in 1 file");
    assert_eq!(lines, ["a.rs:1"]);
    s.click("replace-preview");
    s.click("accept-patch");
    assert_eq!(s.read("a.rs"), "one o\nOld older\n");
}

#[gpui::test]
fn a_file_not_in_git_yet_is_replaced_in_and_taken_back(cx: &mut TestAppContext) {
    let mut s = shown(cx, None);
    let new = s.dir.path().join("new.rs");
    std::fs::write(&new, "newer old\n").unwrap();
    s.replace("newer old", "done");
    assert_eq!(s.listed().1, ["new.rs:1"]);
    s.click("replace-preview");
    s.click("accept-patch");
    assert_eq!(s.read("new.rs"), "done\n");
    s.click("undo-patch");
    assert_eq!(s.read("new.rs"), "newer old\n");
}

#[gpui::test]
fn text_is_replaced_in_the_files_named(cx: &mut TestAppContext) {
    let mut s = shown(cx, None);
    s.replace("old", "new");
    s.vcx.simulate_keystrokes("tab");
    s.vcx.simulate_input("*.rs, !/src, !b.rs");
    let (title, lines) = s.listed();
    assert_eq!(title, "Replace everywhere: 2 lines in 1 file");
    assert_eq!(lines, ["a.rs:1", "a.rs:2"]);
    s.vcx.simulate_keystrokes("enter");
    let title = "\"old\" with \"new\" in *.rs, !/src, !b.rs".to_string();
    assert_eq!(s.pending(), Some((Some(title), Some(2))));
    s.click("accept-patch");
    assert_eq!(s.read("a.rs"), "new one\nOld newer\n");
    assert_eq!(s.read("b.rs"), "b old\n");
}

#[gpui::test]
fn enter_previews_and_cancel_drops_the_replacement(cx: &mut TestAppContext) {
    let mut s = shown(cx, None);
    // In the first box it goes to the line instead.
    s.vcx.simulate_keystrokes("secondary-shift-h");
    s.vcx.simulate_input("older");
    s.settle();
    s.vcx.simulate_keystrokes("enter");
    let code = s.code();
    s.vcx.update(|_, cx| {
        let code = code.read(cx);
        assert_eq!((code.finding, code.location.line), (false, 1));
    });

    s.replace("b old", "");
    s.settle();
    s.vcx.simulate_keystrokes("enter");
    let title = "\"b old\" with \"\"".to_string();
    assert_eq!(s.pending(), Some((Some(title), Some(1))));
    // No reason is asked for.
    s.click("reject-patch");
    assert_eq!(s.pending(), None);
    assert_eq!(s.read("b.rs"), "b old\n");

    // What was typed last is typed over, in both boxes.
    for with in ["x", "y"] {
        s.replace("b old", with);
        s.settle();
        s.vcx.simulate_keystrokes("enter");
        let title = format!("\"b old\" with \"{with}\"");
        assert_eq!(s.pending(), Some((Some(title), Some(1))));
        s.click("reject-patch");
    }

    s.replace("absent", "x");
    s.vcx.simulate_keystrokes("enter");
    assert_eq!(s.notice(), "nothing to replace");
    assert_eq!(s.pending(), None);
}

#[gpui::test]
fn a_file_with_unsaved_edits_is_not_replaced_in(cx: &mut TestAppContext) {
    let mut s = shown(cx, None);
    let edit = |s: &mut Shown, code: &Entity<CodeView>| {
        s.vcx.update(|window, cx| {
            code.update(cx, |code, cx| {
                code.editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.insert("x", window, cx);
                })
            })
        });
        s.vcx.run_until_parked();
    };
    let code = s.code();
    s.replace("old", "new");
    s.vcx.simulate_keystrokes("enter");
    assert!(s.pending().is_some());

    // Edited since: not made, until its file is left out.
    edit(&mut s, &code);
    s.click("accept-patch");
    let why = "a.rs has unsaved edits: save it first";
    assert_eq!(s.notice(), why);
    assert_eq!(s.read("b.rs"), "b old\n");
    s.click("patch-file-0");
    s.click("accept-patch");
    assert_eq!(s.read("a.rs"), "old one\nOld older\n");
    assert_eq!(s.read("b.rs"), "b new\n");

    // Nor shown.
    s.replace("one", "two");
    s.vcx.simulate_keystrokes("enter");
    assert_eq!(s.notice(), why);
    assert_eq!(s.pending(), None);
}

#[gpui::test]
fn a_revision_is_not_replaced_in(cx: &mut TestAppContext) {
    let mut s = shown(cx, Some("HEAD"));
    s.vcx.simulate_keystrokes("secondary-shift-h");
    s.vcx.run_until_parked();
    let code = s.code();
    s.vcx.update(|_, cx| {
        let code = code.read(cx);
        assert!(!code.finding);
        assert_eq!(code.status, "replacing is for the work tree");
    });
}

#[gpui::test]
fn selected_text_is_what_is_replaced(cx: &mut TestAppContext) {
    let mut s = shown(cx, None);
    s.vcx.simulate_keystrokes("shift-end secondary-shift-h");
    // The keys are in the second box.
    s.vcx.simulate_input("new");
    s.vcx.simulate_keystrokes("enter");
    let title = "\"old one\" with \"new\"".to_string();
    assert_eq!(s.pending(), Some((Some(title), Some(1))));
}
