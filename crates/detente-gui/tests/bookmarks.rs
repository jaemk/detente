//! The user's highlights kept between runs (WORKSP-4).

use std::path::{Path, PathBuf};
use std::process::Command as Std;
use std::slice::from_ref;
use std::time::Duration;

use detente_core::bookmarks::Bookmark;
use detente_core::command::{Command, Lines, Outcome, Owner, Request, Style, Target};
use detente_gui::bookmarks::{self, Bookmarks};
use detente_gui::code::CodeView;
use detente_gui::instance::{self, Instance};
use detente_gui::workspace::{View, Workspace};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

fn git(dir: &Path, args: &[&str]) -> String {
    let done = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
    String::from_utf8(done.stdout).unwrap().trim().to_owned()
}

/// A window on `a.rs` of a repository with `a.rs` and `b.rs`, keeping highlights in `kept`.
struct Shown<'a> {
    dir: tempfile::TempDir,
    kept: PathBuf,
    root: PathBuf,
    ws: Entity<Workspace>,
    vcx: &'a mut VisualTestContext,
}

fn open(dir: &Path, path: &str, rev: Option<&str>, lines: Option<Lines>) -> Command {
    Command::Open {
        repo: dir.to_path_buf(),
        path: path.into(),
        rev: rev.map(str::to_owned),
        lines,
        pane: None,
    }
}

fn run(cx: &mut TestAppContext, command: Command) -> Outcome {
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command,
    };
    let running = cx.update(|cx| cx.spawn(async move |cx| instance::run(None, request, cx).await));
    let done = cx.foreground_executor().block_test(running);
    done.unwrap_or_else(|error| panic!("{error}"))
}

fn shown(cx: &mut TestAppContext) -> Shown<'_> {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().join("repo");
    std::fs::create_dir(&d).unwrap();
    git(&d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("a.rs"), "one\ntwo\nthree\nfour\n").unwrap();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-q", "-m", "first"]);
    let kept = dir.path().join("state").join("bookmarks");
    cx.update(|cx| bookmarks::init_at(kept.clone(), cx));
    run(cx, open(&d, "a.rs", None, None));
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    Shown {
        root: detente_core::git::Repo::discover(&d)
            .unwrap()
            .root()
            .to_path_buf(),
        dir,
        kept,
        ws: w.workspace.clone(),
        vcx,
    }
}

const fn lines(start: usize, end: usize) -> Lines {
    Lines { start, end }
}

impl Shown<'_> {
    fn repo(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    /// What is written, without the text lines are found by.
    fn written(&mut self) -> Vec<(String, Lines, Option<String>)> {
        self.vcx.run_until_parked();
        let kept = detente_core::bookmarks::load(&self.kept, &self.root).unwrap();
        (kept.into_iter())
            .map(|b| (b.path.display().to_string(), b.lines, b.note))
            .collect()
    }

    /// The user's highlights shown in the window's views: the view's file, lines, and note.
    fn marked(&mut self) -> Vec<(String, Lines, Option<String>)> {
        self.vcx.run_until_parked();
        self.vcx.update(|_, cx| {
            (self.ws.read(cx).listed_highlights(cx).into_iter())
                .filter(|h| h.owner == Owner::User)
                .map(|h| (h.path.display().to_string(), h.lines, h.note))
                .collect()
        })
    }

    fn code(&mut self) -> Entity<CodeView> {
        let ws = self.ws.clone();
        self.vcx.update(|_, cx| match ws.read(cx).active_view() {
            Some(View::Code(code)) => code.clone(),
            _ => panic!("no code view in front"),
        })
    }

    /// Highlights `lines` of the shown file, after selecting them.
    fn highlight(&mut self, lines: Lines) {
        self.select(lines);
        self.vcx.dispatch_action(detente_gui::ToggleHighlight);
        self.vcx.run_until_parked();
    }

    fn select(&mut self, lines: Lines) {
        let code = self.code();
        self.vcx.update(|window, cx| {
            let editor = code.read(cx).editor.clone();
            editor.update(cx, |state, cx| {
                state.focus(window, cx);
                let text = state.text().to_string();
                let range = lines.byte_range(&text).unwrap();
                state.set_selected_range(range, cx);
            })
        });
        self.vcx.run_until_parked();
    }

    fn click(&mut self, selector: &'static str) {
        self.vcx.run_until_parked();
        let at = (self.vcx.debug_bounds(selector)).unwrap_or_else(|| panic!("no {selector}"));
        self.vcx.simulate_click(at.center(), Modifiers::default());
        self.vcx.run_until_parked();
    }

    /// Lets the view look at the file on disk.
    fn poll(&mut self) {
        self.vcx.executor().advance_clock(Duration::from_secs(2));
        self.vcx.run_until_parked();
    }

    fn close_tabs(&mut self) {
        let ws = self.ws.clone();
        self.vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                for view in ws.views(cx) {
                    ws.close(view.view, window, cx).unwrap();
                }
            })
        });
        self.vcx.run_until_parked();
    }

    /// Forgets what is in memory, as another run of the app starts.
    fn restart(&mut self) {
        self.close_tabs();
        let kept = self.kept.clone();
        self.vcx.update(|_, cx| {
            cx.set_global(Bookmarks::default());
            bookmarks::init_at(kept, cx);
        });
    }
}

#[gpui::test]
fn highlights_and_their_notes_last_between_runs(cx: &mut TestAppContext) {
    let mut w = shown(cx);
    let d = w.repo();
    w.highlight(lines(2, 3));
    let two = ("a.rs".to_owned(), lines(2, 3), None);
    assert_eq!(w.marked(), from_ref(&two));
    assert_eq!(w.written(), [two]);

    // A note is asked for with what it says now.
    w.vcx.dispatch_action(detente_gui::NoteLines);
    w.vcx.simulate_input("why *two*");
    w.vcx.simulate_keystrokes("enter");
    let noted = ("a.rs".to_owned(), lines(2, 3), Some("why *two*".to_owned()));
    assert_eq!(w.written(), from_ref(&noted));
    assert_eq!(w.marked(), from_ref(&noted));

    // Another run shows it, in the file and in a diff of the work tree.
    w.restart();
    assert!(w.marked().is_empty());
    run(w.vcx, open(&d, "a.rs", None, None));
    assert_eq!(w.marked(), from_ref(&noted));
    std::fs::write(d.join("a.rs"), "zero\none\ntwo\nthree\nfour\n").unwrap();
    w.close_tabs();
    let diff = Command::OpenDiff {
        repo: d.clone(),
        path: None,
        base: None,
        rev: None,
        pane: None,
        lines: None,
    };
    run(w.vcx, diff);
    let moved = ("a.rs".to_owned(), lines(3, 4), noted.2.clone());
    assert_eq!(w.marked(), from_ref(&moved), "found by its first line");
    w.close_tabs();
    run(w.vcx, open(&d, "a.rs", None, None));
    assert_eq!(w.marked(), [moved]);

    // A file of a commit has its own.
    let head = git(&d, &["rev-parse", "HEAD"]);
    run(w.vcx, open(&d, "a.rs", Some(&head), None));
    w.highlight(lines(1, 1));
    assert_eq!(w.written().len(), 2);
    let here = ("a.rs".to_owned(), lines(1, 1), None);
    assert_eq!(w.marked().last(), Some(&here));

    // The same key takes it away again.
    w.highlight(lines(1, 1));
    assert_eq!(w.written().len(), 1);
}

#[gpui::test]
fn a_highlight_keeps_up_with_its_file(cx: &mut TestAppContext) {
    let mut w = shown(cx);
    let d = w.repo();
    w.highlight(lines(2, 3));

    // The user's edit takes it along, and is kept when it is saved.
    let code = w.code();
    let type_at = |w: &mut Shown, line: u32, text: &str| {
        w.vcx.update(|window, cx| {
            let editor = code.read(cx).editor.clone();
            editor.update(cx, |state, cx| {
                state.set_cursor_position(
                    gpui::component::input::Position::new(line, 0),
                    window,
                    cx,
                );
                state.insert(text.to_owned(), window, cx);
            })
        });
        w.vcx.run_until_parked();
    };
    type_at(&mut w, 0, "zero\n");
    assert_eq!(w.marked()[0].1, lines(3, 4));
    w.poll();
    assert_eq!(w.written()[0].1, lines(2, 3), "not saved yet");
    type_at(&mut w, 2, "now ");
    w.vcx
        .update(|window, cx| code.update(cx, |code, cx| code.save(window, cx)));
    assert_eq!(w.written()[0].1, lines(3, 4));

    // Another program's change moves it to where its first line is.
    std::fs::write(d.join("a.rs"), "now two\nthree\n").unwrap();
    w.poll();
    assert_eq!(w.marked()[0].1, lines(1, 2));
    assert_eq!(w.written()[0].1, lines(1, 2));
}

#[gpui::test]
fn an_agent_clears_kept_highlights_only_by_name(cx: &mut TestAppContext) {
    let mut w = shown(cx);
    w.highlight(lines(1, 1));
    w.highlight(lines(3, 3));
    let view = w.vcx.update(|_, cx| w.ws.read(cx).views(cx)[0].view);
    let highlight = Command::Highlight {
        view,
        lines: lines(2, 2),
        columns: None,
        style: Style::Info,
        path: None,
    };
    run(w.vcx, highlight);
    let clear = |view, highlight, owner| Command::Clear {
        view,
        highlight,
        owner,
    };
    let all = |w: &mut Shown| {
        w.vcx.run_until_parked();
        let ws = w.ws.clone();
        w.vcx.update(|_, cx| ws.read(cx).listed_highlights(cx))
    };
    run(w.vcx, clear(None, None, None));
    assert_eq!(all(&mut w).len(), 2, "the agent's went");
    let first = all(&mut w)[0].id;
    run(w.vcx, clear(None, Some(first), None));
    assert_eq!(w.written().len(), 1);
    run(w.vcx, clear(Some(view), None, Some(Owner::User)));
    assert!(w.written().is_empty() && w.marked().is_empty());
}

#[gpui::test]
fn the_side_panel_lists_a_repositorys_highlights(cx: &mut TestAppContext) {
    let mut w = shown(cx);
    let d = w.repo();
    w.highlight(lines(3, 3));
    run(w.vcx, open(&d, "b.rs", None, None));
    w.highlight(lines(1, 1));
    let ws = w.ws.clone();
    w.vcx.update(|_, cx| {
        ws.update(cx, |ws, cx| {
            ws.toggle_side_panel(cx);
            cx.notify();
        })
    });

    // In the order of their files. The one of a closed file opens it at the line, found again.
    w.close_tabs();
    run(w.vcx, open(&d, "b.rs", None, None));
    std::fs::write(d.join("a.rs"), "zero\none\ntwo\nthree\nfour\n").unwrap();
    w.click("bookmark-0");
    let code = w.code();
    let at = w.vcx.update(|_, cx| {
        let code = code.read(cx);
        let line = code.editor.read(cx).cursor_position().line;
        (code.location.path.clone(), line)
    });
    assert_eq!(at, ("a.rs".into(), 3));

    // One shown already is gone to where it is.
    w.click("bookmark-1");
    let code = w.code();
    let path = w.vcx.update(|_, cx| code.read(cx).location.path.clone());
    assert_eq!(path, PathBuf::from("b.rs"));

    // They are gone to by name too, or by what they mark.
    w.vcx.dispatch_action(detente_gui::GoToHighlight);
    w.vcx.simulate_input("three");
    w.vcx.simulate_keystrokes("enter");
    w.vcx.run_until_parked();
    let code = w.code();
    let path = w.vcx.update(|_, cx| code.read(cx).location.path.clone());
    assert_eq!(path, PathBuf::from("a.rs"));

    w.click("bookmark-note-1");
    w.vcx.simulate_input("look");
    w.vcx.simulate_keystrokes("enter");
    assert_eq!(w.written()[1].2.as_deref(), Some("look"));
    // An empty note takes it away.
    w.click("bookmark-note-1");
    w.vcx.simulate_keystrokes("secondary-a backspace enter");
    assert_eq!(w.written()[1].2, None);

    w.click("bookmark-remove-0");
    assert_eq!(w.written().len(), 1);
    assert_eq!(w.marked().len(), 1);
    w.click("bookmark-remove-0");
    assert!(w.written().is_empty());
    assert!(w.vcx.debug_bounds("bookmark-0").is_none());
    w.vcx.dispatch_action(detente_gui::GoToHighlight);
    let said = w.vcx.update(|_, cx| ws.read(cx).notice.clone());
    assert!(said.is_some_and(|said| said.starts_with("no lines are highlighted")));
}

#[gpui::test]
fn a_file_that_cannot_be_read_is_not_written_over(cx: &mut TestAppContext) {
    let mut w = shown(cx);
    w.highlight(lines(1, 1));
    w.written();
    let file = std::fs::read_dir(&w.kept).unwrap().next().unwrap();
    let file = file.unwrap().path();
    w.restart();
    std::fs::write(&file, "from a later version").unwrap();
    let d = w.repo();
    run(w.vcx, open(&d, "a.rs", None, None));
    w.highlight(lines(2, 2));
    assert_eq!(w.marked().len(), 1);
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, "from a later version");
    let mark = Bookmark {
        rev: None,
        path: "a.rs".into(),
        lines: lines(1, 1),
        text: "one".into(),
        note: None,
    };
    // Nor are those there before the window read them lost.
    detente_core::bookmarks::save(&w.kept, &w.root, vec![mark]).unwrap();
    w.restart();
    run(w.vcx, open(&d, "a.rs", None, None));
    w.highlight(lines(4, 4));
    assert_eq!(w.written().len(), 2);
}

#[gpui::test]
fn a_highlight_goes_with_its_renamed_file(cx: &mut TestAppContext) {
    let mut w = shown(cx);
    w.highlight(lines(2, 3));
    let ws = w.ws.clone();
    w.vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            ws.reveal_in_tree(Some("a.rs".into()), false, window, cx)
        })
    });
    w.vcx.run_until_parked();
    w.vcx.dispatch_action(detente_gui::RenameFile);
    w.vcx.run_until_parked();
    w.vcx.simulate_keystrokes("secondary-a");
    w.vcx.simulate_input("src/c.rs");
    w.vcx.simulate_keystrokes("enter");
    w.vcx.run_until_parked();
    assert!(w.repo().join("src/c.rs").exists());
    let there = [("src/c.rs".to_owned(), lines(2, 3), None)];
    assert_eq!(w.written(), there);
    assert_eq!(w.marked(), there);
}
