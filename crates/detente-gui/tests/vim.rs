//! Vim's keys beyond one file's text: across files, panes, the file tree, diffs, the commit graph, and
//! conflicts (WORKSP-12). What they do to a text is tested in `code.rs`.

use std::path::{Path, PathBuf};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::settings::Settings;
use detente_gui::code::CodeView;
use detente_gui::diff::DiffView;
use detente_gui::instance::{self, Instance};
use detente_gui::workspace::{View, Workspace};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

fn git(dir: &Path, args: &[&str]) -> bool {
    let done = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    done.status.success()
}

/// Lines `1` to `n`, a word before each, with one empty line after every fifth.
fn lines(n: usize) -> String {
    let line = |i| match i % 5 {
        0 => format!("line {i} end\n\n"),
        _ => format!("line {i} end\n"),
    };
    (1..=n).map(line).collect()
}

/// A window on `a.rs` of a repository with `a.rs`, `b.rs`, `README.md`, and `src/lib.rs`.
struct Shown<'a> {
    dir: tempfile::TempDir,
    ws: Entity<Workspace>,
    vcx: &'a mut VisualTestContext,
}

fn shown<'a>(cx: &'a mut TestAppContext, settings: &str) -> Shown<'a> {
    cx.update(detente_gui::init);
    let settings = Settings::parse(settings).unwrap();
    cx.update(|cx| detente_gui::settings::set(settings, cx));
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    assert!(git(d, &["init", "-q", "-b", "main"]));
    std::fs::create_dir(d.join("src")).unwrap();
    for (file, text) in [
        ("a.rs", "one two\nthree\n"),
        ("b.rs", "four\nfive two\n"),
        ("README.md", "see src/lib.rs:2\n"),
        ("src/lib.rs", "first\nsecond\n"),
    ] {
        std::fs::write(d.join(file), text).unwrap();
    }
    assert!(git(d, &["add", "."]));
    assert!(git(d, &["commit", "-q", "-m", "first"]));
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command: Command::Open {
            repo: d.to_path_buf(),
            path: "a.rs".into(),
            rev: None,
            lines: None,
            pane: None,
        },
    };
    let running = cx.update(|cx| cx.spawn(async move |cx| instance::run(None, request, cx).await));
    let done = cx.foreground_executor().block_test(running);
    assert!(matches!(done, Ok(Outcome::Opened { .. })), "{done:?}");
    cx.run_until_parked();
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
    /// Presses `keys`, and waits for what they begin.
    fn keys(&mut self, keys: &str) {
        let keys = keys.replace("secondary", detente_gui::SECONDARY);
        self.vcx.simulate_keystrokes(&keys);
        self.vcx.run_until_parked();
    }

    /// Types `text` and then presses enter, waiting for nothing in between.
    fn enter(&mut self, text: &str) {
        self.vcx.simulate_input(text);
        self.keys("enter");
    }

    /// Has the app show `file` of `repo` in `target`.
    fn open(&mut self, repo: PathBuf, file: &str, target: Target) {
        let request = Request {
            id: 1,
            target,
            session: None,
            named: false,
            command: Command::Open {
                repo,
                path: file.into(),
                rev: None,
                lines: None,
                pane: None,
            },
        };
        let running = (self.vcx)
            .update(|_, cx| cx.spawn(async move |cx| instance::run(None, request, cx).await));
        self.vcx.run_until_parked();
        assert!(running.is_ready());
    }

    fn view(&mut self) -> View {
        let ws = self.ws.clone();
        (self.vcx).update(|_, cx| ws.read(cx).active_view().expect("a view").clone())
    }

    fn code(&mut self) -> Entity<CodeView> {
        self.view().code().expect("a file").clone()
    }

    fn diff(&mut self) -> Entity<DiffView> {
        self.view().diff().expect("a diff").clone()
    }

    /// The path of the shown file, and the line and column of its cursor.
    fn at(&mut self) -> (String, u32, u32) {
        let code = self.code();
        self.vcx.update(|_, cx| {
            let code = code.read(cx);
            let at = code.editor.read(cx).cursor_position();
            let path = code.location.path.display().to_string();
            (path, at.line, at.character)
        })
    }

    fn text(&mut self) -> String {
        let code = self.code();
        (self.vcx).update(|_, cx| code.read(cx).editor.read(cx).value().to_string())
    }

    /// What the box of a search or a command has.
    fn typed(&mut self) -> String {
        let code = self.code();
        self.vcx.update(|_, cx| {
            let code = code.read(cx);
            assert!(code.vim.typing.is_some(), "no box");
            code.vim_search.read(cx).value().to_string()
        })
    }

    fn status(&mut self) -> String {
        let code = self.code();
        self.vcx.update(|_, cx| code.read(cx).status.clone())
    }

    fn notice(&mut self) -> Option<String> {
        self.vcx.update(|_, cx| self.ws.read(cx).notice.clone())
    }

    /// The files of each pane's tabs, the focused pane's after a `*`.
    fn panes(&mut self) -> Vec<String> {
        self.vcx.update(|_, cx| {
            let ws = self.ws.read(cx);
            let panes = ws.panes().into_iter().map(|pane| {
                let tabs = pane.tabs.iter().map(|tab| tab.view.label(cx));
                let tabs = tabs.collect::<Vec<_>>().join(" ");
                match pane.id == ws.focused {
                    true => format!("*{tabs}"),
                    false => tabs,
                }
            });
            panes.collect()
        })
    }

    fn tree_has_keys(&mut self) -> bool {
        self.vcx.update(|window, cx| {
            let focus = self.ws.update(cx, |ws, cx| ws.tree_focus(cx));
            focus.is_focused(window)
        })
    }
}

const VIM: &str = "vim = true";

#[gpui::test]
fn the_boxes_keep_what_was_entered_and_delete_words(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    s.keys("/");
    s.enter("three");
    assert_eq!(s.at(), ("a.rs".into(), 1, 0));
    s.keys("/");
    s.enter("two");
    // `ctrl-w` closed the tab.
    s.keys("/");
    s.vcx.simulate_input("some words");
    s.keys("ctrl-w");
    assert_eq!(s.typed(), "some ");
    s.keys("ctrl-u");
    assert_eq!(s.typed(), "");
    // Back through what was searched for, and only what begins as this does.
    s.keys("up");
    assert_eq!(s.typed(), "two");
    s.keys("ctrl-p");
    assert_eq!(s.typed(), "three");
    s.keys("ctrl-n down");
    assert_eq!(s.typed(), "");
    s.vcx.simulate_input("th");
    s.keys("up");
    assert_eq!(s.typed(), "three");
    // Backspace in an empty box closes it.
    s.keys("ctrl-u backspace");
    let code = s.code();
    let closed = (s.vcx).update(|_, cx| code.read(cx).vim.typing.is_none());
    assert!(closed);
    // The commands are kept apart, in every file.
    s.keys(":");
    s.keys("up");
    assert_eq!(s.typed(), "");
    s.enter("e b.rs");
    s.keys(":");
    s.keys("up");
    assert_eq!(s.typed(), "e b.rs");
    assert_eq!(s.panes(), ["*a.rs b.rs"]);
}

#[gpui::test]
fn a_command_s_file_is_completed(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    s.keys(":");
    s.vcx.simulate_input("e sr");
    s.keys("tab");
    assert_eq!(s.typed(), "e src/");
    s.keys("tab");
    assert_eq!(s.typed(), "e src/lib.rs");
    s.keys("enter");
    assert_eq!(s.at().0, "src/lib.rs");
    // A register and the word at the cursor are put in.
    s.keys("y i w :");
    s.keys("ctrl-r \"");
    assert_eq!(s.typed(), "first");
    s.keys("ctrl-u ctrl-r ctrl-w");
    assert_eq!(s.typed(), "first");
}

#[gpui::test]
fn keys_after_a_file_s_name_are_typed_in_that_file(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    s.vcx.simulate_keystrokes(": e space b . r s enter x x");
    s.vcx.run_until_parked();
    assert_eq!(
        (s.at().0, s.text()),
        ("b.rs".into(), "ur\nfive two\n".into())
    );
    s.keys("g t");
    assert_eq!(
        (s.at().0, s.text()),
        ("a.rs".into(), "one two\nthree\n".into())
    );
}

#[gpui::test]
fn a_file_s_name_is_of_the_repository_of_the_file_shown(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    let other = tempfile::tempdir().unwrap();
    assert!(git(other.path(), &["init", "-q", "-b", "main"]));
    for file in ["a.rs", "b.rs"] {
        std::fs::write(other.path().join(file), format!("other {file}\n")).unwrap();
    }
    // Over what the tree reads while something else may be done.
    let large = "large\n".repeat(400_000);
    std::fs::write(other.path().join("large.txt"), &large).unwrap();
    s.open(other.path().to_owned(), "a.rs", Target::Window(1));
    assert_eq!(s.text(), "other a.rs\n");
    // Before the file tree lists the repository of the tab gone to.
    s.keys("g t : e space b . r s enter x");
    assert_eq!(s.text(), "our\nfive two\n");
    s.keys("g t g t : e space l a r g e . t x t enter x");
    let large = &large[1..];
    assert!(s.at().0 == "large.txt" && s.text() == large);
}

#[gpui::test]
fn a_macro_goes_on_in_the_files_it_opens(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    let recording = |s: &mut Shown| {
        let code = s.code();
        (s.vcx).update(|_, cx| code.read(cx).vim_recording(cx))
    };
    s.keys("q a :");
    s.enter("e b.rs");
    assert_eq!(recording(&mut s).as_deref(), Some("recording @a"));
    s.keys("d d q");
    assert_eq!(
        (s.status(), recording(&mut s)),
        ("recorded @a".into(), None)
    );
    assert_eq!(s.text(), "five two\n");
    s.keys("g t @ a");
    assert_eq!((s.at().0, s.text()), ("b.rs".into(), "".into()));
    s.keys("u u g t");
    assert_eq!(
        (s.at().0, s.text()),
        ("a.rs".into(), "one two\nthree\n".into())
    );

    // What fails in the file opened ends it.
    s.keys("q c :");
    s.enter("e b.rs");
    s.keys("/");
    s.enter("two");
    s.keys("x q u g g :");
    s.enter("s/two/2/");
    s.keys("2 g g :");
    s.enter("s/two/2/");
    s.keys("g t @ c");
    assert_eq!(s.at().0, "b.rs");
    assert_eq!(s.status(), "not found: two");
    assert_eq!(s.text(), "four\nfive 2\n");

    // It goes on where closing its tab leads, and in no view that has other keys.
    let play = |s: &mut Shown, keys: &'static str| {
        let keys = keys.split(' ').map(gpui::Keystroke::parse);
        let keys = keys.collect::<Result<_, _>>().unwrap();
        (s.vcx).update(|_, cx| {
            let shared = cx.global_mut::<detente_gui::vim::Shared>();
            shared.macros.insert('z', keys);
        });
        s.keys("@ z");
    };
    play(&mut s, "shift-z shift-z x");
    assert_eq!(s.panes(), ["*a.rs *"], "with edits");
    assert_eq!(s.text(), "ne two\nthree\n");
    play(&mut s, "ctrl-w h j d");
    assert!(s.tree_has_keys());
    assert_eq!(s.vcx.pending_prompt(), None);
    // The next is not held up by the one that ended.
    s.keys("ctrl-w l");
    play(&mut s, "x");
    assert_eq!(s.text(), "e two\nthree\n");
}

#[gpui::test]
fn a_macro_ends_with_its_window(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    let keys = ["x", "x"].map(|key| gpui::Keystroke::parse(key).unwrap());
    let code = s.code();
    s.open(s.dir.path().to_owned(), "b.rs", Target::New);
    // The window goes before the first of them is typed.
    s.vcx.update(|window, cx| {
        let shared = cx.global_mut::<detente_gui::vim::Shared>();
        shared.macros.insert('z', keys.into());
        code.update(cx, |code, cx| code.vim_play_macro('z', None, window, cx));
        window.remove_window();
    });
    s.vcx.cx.run_until_parked();
    let w = (s.vcx.cx).update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, &s.vcx.cx).into_mut();
    let mut s = Shown {
        dir: s.dir,
        ws: w.workspace.clone(),
        vcx,
    };
    s.keys("@ z");
    assert_eq!(s.text(), "ur\nfive two\n");
}

#[gpui::test]
fn registers_searches_and_marks_are_of_every_file(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    s.keys("/");
    s.enter("two");
    s.keys("\" a y i w m shift-a");
    s.keys("q q x q");
    s.keys("u :");
    s.enter("e b.rs");
    s.keys("n");
    assert_eq!(s.at(), ("b.rs".into(), 1, 5));
    s.keys("g g \" a shift-p");
    assert_eq!(s.text(), "twofour\nfive two\n");
    s.keys("0 @ q");
    assert_eq!(s.text(), "wofour\nfive two\n");
    s.keys("u u");
    // The mark leads to its file, and to its line there after edits above it.
    s.keys("' shift-a");
    assert_eq!(s.at().0, "a.rs", "{}", s.status());
}

#[gpui::test]
fn a_mark_of_another_file_follows_that_file_s_edits(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    s.keys("j m shift-a g g shift-o x escape :");
    s.enter("w");
    s.keys(":");
    s.enter("e b.rs");
    s.keys("' shift-a");
    assert_eq!(s.at(), ("a.rs".into(), 2, 0));
    // Set again elsewhere, it is there.
    s.keys(":");
    s.enter("e README.md");
    s.keys("m shift-a :");
    s.enter("e b.rs");
    s.keys("' shift-a");
    assert_eq!(s.at().0, "README.md");
}

#[gpui::test]
fn window_keys_go_to_the_pane_on_that_side(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    // The file is shown in both, as `:vs` has it.
    s.keys("ctrl-w v");
    assert_eq!(s.panes(), ["a.rs", "*a.rs"]);
    s.keys("ctrl-w s");
    s.keys(":");
    s.enter("e b.rs");
    // a.rs | a.rs
    //      | a.rs b.rs
    assert_eq!(s.panes(), ["a.rs", "a.rs", "*a.rs b.rs"]);
    s.keys("ctrl-w k");
    assert_eq!(s.panes(), ["a.rs", "*a.rs", "a.rs b.rs"]);
    // Nothing is above, or to the right.
    s.keys("ctrl-w k ctrl-w l");
    assert_eq!(s.panes(), ["a.rs", "*a.rs", "a.rs b.rs"]);
    s.keys("ctrl-w h");
    assert_eq!(s.panes(), ["*a.rs", "a.rs", "a.rs b.rs"]);
    // Of the two to the right, to the one used last.
    s.keys("ctrl-w l");
    assert_eq!(s.panes(), ["a.rs", "*a.rs", "a.rs b.rs"]);
    s.keys("ctrl-w down ctrl-w left ctrl-w right");
    assert_eq!(s.panes(), ["a.rs", "a.rs", "*a.rs b.rs"]);
    // From the left edge to the file tree, and back.
    s.keys("ctrl-w h ctrl-w h");
    assert!(s.tree_has_keys());
    s.keys("ctrl-w l");
    assert!(!s.tree_has_keys());
    assert_eq!(s.panes(), ["*a.rs", "a.rs", "a.rs b.rs"]);
}

#[gpui::test]
fn closing_a_pane_goes_back_to_the_one_used_before(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    s.keys("ctrl-w v ctrl-w v");
    s.keys("ctrl-w h ctrl-w l");
    assert_eq!(s.panes(), ["a.rs", "a.rs", "*a.rs"]);
    s.keys("ctrl-w q");
    assert_eq!(s.panes(), ["a.rs", "*a.rs"]);
}

#[gpui::test]
fn the_file_before_and_the_file_named_are_gone_to(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    s.keys("ctrl-^");
    assert_eq!(
        s.notice().as_deref(),
        Some("nothing else was shown in this window yet")
    );
    s.keys(":");
    s.enter("e README.md");
    s.keys("ctrl-^");
    assert_eq!(s.at().0, "a.rs");
    s.keys("ctrl-6");
    assert_eq!(s.at().0, "README.md");
    s.keys("w g f");
    assert_eq!(s.at(), ("src/lib.rs".into(), 1, 0));
}

#[gpui::test]
fn a_tab_is_closed_with_its_edits_or_without(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    s.keys(":");
    s.enter("e b.rs");
    s.keys("x shift-z shift-z");
    assert_eq!(s.panes(), ["*a.rs"]);
    let kept = |s: &Shown, file| std::fs::read_to_string(s.dir.path().join(file)).unwrap();
    assert_eq!(kept(&s, "b.rs"), "our\nfive two\n");
    s.keys("x shift-z shift-q");
    assert_eq!(s.panes(), ["*"]);
    assert_eq!(kept(&s, "a.rs"), "one two\nthree\n");
}

#[gpui::test]
fn a_search_in_the_file_tree_types_no_commands(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    s.vcx.dispatch_action(detente_gui::FocusFileTree);
    s.vcx.run_until_parked();
    s.keys("g g /");
    s.vcx.simulate_input("lib");
    s.vcx
        .executor()
        .advance_clock(std::time::Duration::from_millis(300));
    s.keys("enter");
    assert_eq!(s.at().0, "src/lib.rs");
    assert!(s.dir.path().join("src/lib.rs").exists());
    s.vcx.dispatch_action(detente_gui::FocusFileTree);
    s.keys("g g ctrl-d ctrl-u");
    assert!(s.tree_has_keys());
}

#[gpui::test]
fn escape_dismisses_a_notice(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    let say = |s: &mut Shown| {
        let ws = s.ws.clone();
        (s.vcx).update(|_, cx| ws.update(cx, |ws, cx| ws.tell("it could not be done", cx)));
        s.vcx.run_until_parked();
        assert!(s.notice().is_some());
    };
    say(&mut s);
    s.keys("i");
    assert!(s.notice().is_some(), "INSERT");
    s.keys("escape");
    assert!(s.notice().is_some(), "that left insert mode");
    s.keys("escape");
    assert_eq!(s.notice(), None);
    // Where vim's keys do not go too.
    let settings = Settings::default();
    (s.vcx).update(|_, cx| detente_gui::settings::set(settings, cx));
    s.vcx.run_until_parked();
    say(&mut s);
    s.vcx.dispatch_action(detente_gui::FocusFileTree);
    s.keys("escape");
    assert!(s.notice().is_some(), "that left the tree");
    s.keys("escape");
    assert_eq!(s.notice(), None);
}

/// The diff of `a.rs`, with 40 lines more than what is committed.
fn changed<'a>(cx: &'a mut TestAppContext, settings: &str) -> Shown<'a> {
    let mut s = shown(cx, settings);
    std::fs::write(
        s.dir.path().join("a.rs"),
        format!("one 2\nthree\n{}", lines(40)),
    )
    .unwrap();
    s.vcx.dispatch_action(detente_gui::ShowChanges);
    s.vcx.run_until_parked();
    let diff = s.diff();
    s.vcx.update(|window, cx| {
        let focus = diff.focus_handle(cx);
        window.focus(&focus, cx);
    });
    s.vcx.run_until_parked();
    s
}

impl Shown<'_> {
    /// The text of the diff's row the cursor is on.
    fn row(&mut self) -> String {
        let diff = self.diff();
        self.vcx.update(|_, cx| {
            let diff = diff.read(cx);
            diff.rows_text(diff.selected_rows()).trim_end().to_owned()
        })
    }

    fn selected(&mut self) -> Vec<String> {
        let diff = self.diff();
        self.vcx.update(|_, cx| {
            let (_, _, text) = diff.read(cx).selection();
            text.lines().map(str::to_owned).collect()
        })
    }
}

#[gpui::test]
fn a_diff_takes_counts_and_vim_s_motions(cx: &mut TestAppContext) {
    let mut s = changed(cx, VIM);
    s.keys("g g");
    assert_eq!(s.row(), "one two");
    s.keys("3 j");
    assert_eq!(s.row(), "line 1 end");
    s.keys("2 k");
    assert_eq!(s.row(), "one 2");
    // A count is of the next command only.
    s.keys("3 shift-j escape j");
    assert_eq!(s.row(), "line 3 end");
    s.keys("7 l j");
    assert_eq!(s.row(), "line 4 end");
    s.keys("}");
    assert_eq!(s.row(), "");
    s.keys("2 }");
    s.keys("k");
    assert_eq!(s.row(), "line 15 end");
    s.keys("{ {");
    s.keys("j");
    assert_eq!(s.row(), "line 6 end");
    // The line of the new version.
    s.keys("4 shift-g");
    assert_eq!(s.row(), "line 2 end");
    s.keys("1 0 j k");
    assert_eq!(s.row(), "line 10 end");
    s.keys("shift-g");
    let last = s.row();
    s.keys("9 9 j");
    assert_eq!(s.row(), last);
}

#[gpui::test]
fn a_diff_s_lines_are_selected_and_copied(cx: &mut TestAppContext) {
    let mut s = changed(cx, VIM);
    s.keys("g g 3 j shift-v 2 j");
    assert_eq!(s.selected(), ["line 1 end", "line 2 end", "line 3 end"]);
    s.keys("k y");
    let copied = s.vcx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("line 1 end\nline 2 end\n"));
    // It is over, at its first line.
    assert_eq!((s.selected(), s.row()), (vec![], "line 1 end".into()));
    s.keys("shift-v j shift-v j");
    assert_eq!((s.selected(), s.row()), (vec![], "line 3 end".into()));
    s.keys("shift-v } escape j");
    assert_eq!((s.selected(), s.row()), (vec![], "line 6 end".into()));
}

#[gpui::test]
fn lines_selected_are_of_one_file_of_a_diff(cx: &mut TestAppContext) {
    let mut s = changed(cx, VIM);
    std::fs::write(s.dir.path().join("b.rs"), "4\nfive two\n6\n").unwrap();
    s.vcx.dispatch_action(detente_gui::ShowChanges);
    s.vcx.run_until_parked();
    s.keys("g g shift-v 2 j");
    assert_eq!(s.selected().len(), 3);
    s.keys("] f");
    assert_eq!((s.selected(), s.row()), (vec![], "four".into()));
    s.keys("j j");
    assert_eq!((s.selected(), s.row()), (vec![], "five two".into()));
}

#[gpui::test]
fn a_count_of_changes_ends_at_a_file_not_read_yet(cx: &mut TestAppContext) {
    let mut s = changed(cx, VIM);
    for file in ["b.rs", "c.rs", "d.rs", "e.rs", "f.rs"] {
        std::fs::write(s.dir.path().join(file), format!("{file}\n")).unwrap();
    }
    s.vcx.dispatch_action(detente_gui::ShowChanges);
    s.vcx.run_until_parked();
    let path = |s: &mut Shown| {
        let diff = s.diff();
        (s.vcx).update(|_, cx| diff.read(cx).path().display().to_string())
    };
    // Of the files after the shown one, only the first is read before it is gone to.
    s.keys("shift-g");
    assert_eq!(path(&mut s), "a.rs");
    s.keys("5 ] c");
    assert_eq!(path(&mut s), "c.rs");
    s.keys("5 [ c");
    assert_eq!(path(&mut s), "b.rs");
}

#[gpui::test]
fn a_count_of_changes_goes_on_while_the_file_shown_is_read_again(cx: &mut TestAppContext) {
    let mut s = changed(cx, VIM);
    let d = s.dir.path().to_owned();
    assert!(git(&d, &["commit", "-qam", "second"]));
    let text = std::fs::read_to_string(d.join("a.rs")).unwrap();
    let edited = (text.replace("line 7 end", "seven"))
        .replace("line 21 end", "then")
        .replace("line 34 end", "last");
    std::fs::write(d.join("a.rs"), edited).unwrap();
    s.vcx.dispatch_action(detente_gui::ShowChanges);
    s.vcx.run_until_parked();
    s.keys("g g ] c");
    let next = s.row();
    s.keys("g g 2 ] c");
    let after = s.row();
    assert_ne!(after, next);
    s.keys("g g");
    let diff = s.diff();
    s.vcx.update(|_, cx| {
        diff.update(cx, |diff, _| diff.loading = Some(diff.selected));
    });
    s.keys("2 ] c");
    assert_eq!(s.row(), after);
}

#[gpui::test]
fn the_words_of_a_diff_are_gone_through_and_found(cx: &mut TestAppContext) {
    let mut s = changed(cx, VIM);
    let place = |s: &mut Shown| {
        let diff = s.diff();
        (s.vcx).update(|_, cx| {
            diff.read(cx)
                .caret()
                .map(|(line, at)| line[at..].to_owned())
        })
    };
    s.keys("g g 0 w");
    assert_eq!(place(&mut s).as_deref(), Some("two"));
    s.keys("w");
    assert_eq!(
        (s.row(), place(&mut s).unwrap()),
        ("one 2".into(), "one 2".into())
    );
    s.keys("b");
    assert_eq!(
        (s.row(), place(&mut s).unwrap()),
        ("one two".into(), "two".into())
    );
    s.keys("$");
    assert_eq!(place(&mut s).as_deref(), Some("o"));
    // A whole word, around the end: not that of line 12.
    s.keys("4 shift-g 0 w *");
    assert_eq!(s.row(), "one 2");
    s.keys("n");
    assert_eq!(s.row(), "line 2 end");
    // What is typed next is found inside words again.
    s.keys("/");
    s.enter("2 en");
    s.keys("n");
    assert_eq!(s.row(), "line 12 end");
    s.keys("4 shift-g");
    s.keys("0 *");
    assert_eq!(s.row(), "line 3 end");
    s.keys("# #");
    assert_eq!(s.row(), "line 1 end");
}

#[gpui::test]
fn enter_takes_the_match_of_a_diff_s_search(cx: &mut TestAppContext) {
    let mut s = changed(cx, VIM);
    s.keys("g g /");
    s.enter("line");
    assert_eq!(s.row(), "line 1 end");
    s.keys("n n");
    assert_eq!(s.row(), "line 3 end");
    s.keys("shift-n");
    assert_eq!(s.row(), "line 2 end");
}

#[gpui::test]
fn without_vim_enter_goes_on_to_the_next_match(cx: &mut TestAppContext) {
    let mut s = changed(cx, "");
    s.keys("secondary-f");
    s.enter("line");
    s.keys("enter");
    assert_eq!(s.row(), "line 3 end");
}

#[gpui::test]
fn going_back_leaves_a_diff(cx: &mut TestAppContext) {
    let mut s = changed(cx, VIM);
    s.keys("ctrl-o");
    assert_eq!(s.at().0, "a.rs");
    s.keys("ctrl-i");
    s.diff();
}

#[gpui::test]
fn a_search_from_a_diff_is_of_its_new_side_and_goes_back(cx: &mut TestAppContext) {
    let mut s = changed(cx, "");
    // On the removed line.
    let diff = s.diff();
    assert_eq!(s.row(), "one two");
    s.keys("secondary-p");
    let code = s.code();
    let rev = (s.vcx).update(|_, cx| code.read(cx).rev.clone());
    assert_eq!(rev, None, "the work tree's");
    // It was open already, and stays.
    s.keys("escape");
    assert_eq!(s.diff(), diff);
    assert_eq!(s.panes().len(), 1);
    let tabs = |s: &mut Shown| {
        let ws = s.ws.clone();
        (s.vcx).update(|_, cx| ws.read(cx).panes()[0].tabs.len())
    };
    assert_eq!(tabs(&mut s), 2);
    // One opened for the search goes with it.
    s.vcx.dispatch_action(detente_gui::PreviousTab);
    s.vcx.dispatch_action(detente_gui::CloseTab);
    s.vcx.run_until_parked();
    assert_eq!((tabs(&mut s), s.diff()), (1, diff.clone()));
    s.keys("secondary-p");
    assert_eq!(tabs(&mut s), 2);
    s.keys("escape");
    assert_eq!((tabs(&mut s), s.diff()), (1, diff.clone()));
    // Going to what it found keeps it.
    s.keys("secondary-p");
    s.keys("secondary-a");
    s.vcx.simulate_input("lib.rs");
    s.vcx
        .executor()
        .advance_clock(std::time::Duration::from_millis(300));
    s.keys("enter");
    assert_eq!((tabs(&mut s), s.at().0), (2, "src/lib.rs".into()));
}

#[gpui::test]
fn a_closing_bracket_on_its_own_line_goes_where_it_belongs(cx: &mut TestAppContext) {
    let mut s = shown(cx, "");
    s.keys("secondary-a");
    // The closing ones that came with the opening ones are gone behind.
    for typed in ["fn a() {", "if b {", "c;"] {
        s.enter(typed);
    }
    s.vcx.simulate_input("}");
    s.keys("enter");
    s.vcx.simulate_input("}");
    let nested = "fn a() {\n    if b {\n        c;\n    }\n}";
    assert_eq!(s.text(), nested);
    s.vcx.simulate_input("x");
    assert_eq!(s.text(), format!("{nested}x"));
}

#[gpui::test]
fn closing_brackets_are_added_only_with_the_setting(cx: &mut TestAppContext) {
    let mut s = shown(cx, "close_brackets = false\nvim = true");
    s.keys("d d i");
    for typed in ["fn a() {", "c;"] {
        s.enter(typed);
    }
    assert_eq!(s.text(), "fn a() {\n    c;\n    three\n");
    s.keys("enter up");
    s.vcx.simulate_input("}");
    assert_eq!(s.text(), "fn a() {\n    c;\n}\n    three\n");
    s.vcx.simulate_input("(\"");
    assert_eq!(s.text(), "fn a() {\n    c;\n}(\"\n    three\n");
}

#[gpui::test]
fn the_commit_graph_is_walked_and_searched(cx: &mut TestAppContext) {
    let mut s = shown(cx, VIM);
    for n in 0..4 {
        std::fs::write(s.dir.path().join("b.rs"), format!("{n}\n")).unwrap();
        assert!(git(
            s.dir.path(),
            &["commit", "-qam", &format!("commit {n}")]
        ));
    }
    s.vcx.dispatch_action(detente_gui::ShowGraph);
    s.vcx.run_until_parked();
    let graph = s.view().graph().expect("the graph").clone();
    let chosen = |s: &mut Shown| {
        s.vcx.update(|_, cx| {
            let graph = graph.read(cx);
            let chosen = graph
                .commits
                .iter()
                .find(|c| Some(&c.hash) == graph.selected.as_ref());
            chosen.expect("a commit").subject.clone()
        })
    };
    s.keys("g g j");
    assert_eq!(chosen(&mut s), "commit 2");
    s.keys("shift-g");
    assert_eq!(chosen(&mut s), "first");
    s.keys("k k");
    assert_eq!(chosen(&mut s), "commit 1");
    // A rebase asked for goes from the commit chosen.
    s.vcx.dispatch_action(detente_gui::InteractiveRebase);
    s.vcx.run_until_parked();
    let planned = |s: &mut Shown| -> Vec<bool> {
        s.vcx.update(|_, cx| {
            let planning = graph.read(cx).planning.as_ref().expect("a rebase");
            let steps = planning.plan.steps.iter();
            steps
                .map(|step| step.action == detente_core::rebase::Action::Drop)
                .collect()
        })
    };
    s.keys("g g j d");
    assert_eq!(planned(&mut s), [false, true, false]);
    s.keys("p shift-g k d");
    assert_eq!(planned(&mut s), [false, true, false]);
    s.keys("p escape");
    // `/` types a search, in which letters are letters.
    s.keys("/");
    s.enter("jj");
    let typed = |cx: &gpui::App| graph.read(cx).search.read(cx).value().to_string();
    assert_eq!(s.vcx.update(|_, cx| typed(cx)), "jj");
}

#[gpui::test]
fn a_commit_s_menu_opens_with_a_key(cx: &mut TestAppContext) {
    let mut s = shown(cx, "");
    s.vcx.dispatch_action(detente_gui::ShowGraph);
    s.vcx.run_until_parked();
    s.keys("shift-f10");
    // Its first entry shows the commit's changes.
    s.keys("down enter");
    s.diff();
}

/// `a.rs` with two conflicts of a merge, shown.
fn conflicted<'a>(cx: &'a mut TestAppContext) -> Shown<'a> {
    let mut s = shown(cx, VIM);
    let d = s.dir.path().to_path_buf();
    let write = |first: &str, last: &str| {
        let text = format!("{first}\nb\nc\nd\ne\n{last}\n");
        std::fs::write(d.join("a.rs"), text).unwrap();
        assert!(git(&d, &["commit", "-qam", first]));
    };
    write("base", "base");
    assert!(git(&d, &["switch", "-qc", "other"]));
    write("theirs", "theirs");
    assert!(git(&d, &["switch", "-q", "main"]));
    write("ours", "ours");
    s.vcx.dispatch_action(detente_gui::ShowConflicts);
    s.vcx.run_until_parked();
    assert_eq!(s.notice().as_deref(), Some("nothing is in conflict"));
    assert!(!git(&d, &["merge", "-q", "other"]));
    s.vcx.dispatch_action(detente_gui::ShowConflicts);
    s.vcx.run_until_parked();
    assert!(s.view().conflicts().is_some());
    s
}

#[gpui::test]
fn u_takes_back_the_last_choice_in_a_conflict(cx: &mut TestAppContext) {
    let mut s = conflicted(cx);
    let view = s.view().conflicts().unwrap().clone();
    let open = |s: &mut Shown| (s.vcx).update(|_, cx| view.read(cx).session.open_count());
    assert_eq!(open(&mut s), 2);
    s.keys("c t");
    assert_eq!(open(&mut s), 1);
    s.keys("u");
    assert_eq!(open(&mut s), 2);
    // Enter gives a search's keys back.
    s.keys("/");
    s.enter("theirs");
    s.keys("n c o");
    assert_eq!(open(&mut s), 1);
}

#[gpui::test]
fn a_closed_tab_of_conflicts_is_opened_again(cx: &mut TestAppContext) {
    let mut s = conflicted(cx);
    s.keys("ctrl-w c");
    assert!(s.view().conflicts().is_none());
    s.vcx.dispatch_action(detente_gui::ReopenTab);
    s.vcx.run_until_parked();
    assert!(s.view().conflicts().is_some());
    // Once the merge is over, enter closes it.
    assert!(git(s.dir.path(), &["merge", "--abort"]));
    s.vcx
        .executor()
        .advance_clock(std::time::Duration::from_secs(5));
    s.vcx.run_until_parked();
    assert!(s.vcx.debug_bounds("conflicts-ended").is_some());
    s.keys("enter");
    assert!(s.view().conflicts().is_none());
}

#[gpui::test]
fn the_brackets_of_lines_typed_with_a_count_line_up(cx: &mut TestAppContext) {
    let mut s = shown(cx, "close_brackets = false\nvim = true");
    s.keys("c c");
    s.enter("  if a {");
    s.vcx.simulate_input("b;");
    s.keys("escape 3 o");
    s.vcx.simulate_input("}");
    s.keys("escape");
    assert_eq!(s.text(), "  if a {\n      b;\n  }\n  }\n  }\nthree\n");
}
