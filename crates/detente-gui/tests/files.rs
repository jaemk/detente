//! Making, renaming, copying, moving, and trashing files from the file tree (WORKSP-18).

use std::path::{Path, PathBuf};
use std::process::Command as Std;
use std::sync::{Arc, Mutex};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_gui::files::Trash;
use detente_gui::instance::{self, Instance};
use detente_gui::workspace::Workspace;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};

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

fn open(cx: &mut TestAppContext, repo: &Path, rev: Option<&str>) {
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command: Command::Open {
            repo: repo.to_path_buf(),
            path: "a.rs".into(),
            rev: rev.map(str::to_owned),
            lines: None,
            pane: None,
        },
    };
    let running = cx.update(|cx| cx.spawn(async move |cx| instance::run(None, request, cx).await));
    let done = cx.foreground_executor().block_test(running);
    assert!(matches!(done, Ok(Outcome::Opened { .. })), "{done:?}");
    cx.run_until_parked();
}

/// A window on `a.rs` of a repository with `a.rs`, `README.md`, and `src/lib.rs`, and the paths
/// moved to the trash, which here deletes them.
struct Shown<'a> {
    dir: tempfile::TempDir,
    ws: Entity<Workspace>,
    vcx: &'a mut VisualTestContext,
    trashed: Arc<Mutex<Vec<PathBuf>>>,
}

fn shown(cx: &mut TestAppContext, vim: bool) -> Shown<'_> {
    cx.update(detente_gui::init);
    let trashed = Arc::new(Mutex::new(Vec::new()));
    let record = trashed.clone();
    cx.update(|cx| {
        cx.set_global(Trash(Arc::new(move |path| {
            record.lock().unwrap().push(path.to_path_buf());
            match path.is_dir() {
                true => std::fs::remove_dir_all(path),
                false => std::fs::remove_file(path),
            }
            .map_err(|e| e.to_string())
        })));
        let settings = detente_core::settings::Settings {
            vim,
            ..Default::default()
        };
        detente_gui::settings::set(settings, cx);
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    std::fs::create_dir(d.join("src")).unwrap();
    for (file, text) in [
        ("a.rs", "one\ntwo\n"),
        ("README.md", "r\n"),
        ("src/lib.rs", "l\n"),
    ] {
        std::fs::write(d.join(file), text).unwrap();
    }
    git(d, &["add", "."]);
    git(d, &["commit", "-q", "-m", "first"]);
    open(cx, d, None);
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    Shown {
        dir,
        ws: w.workspace.clone(),
        vcx,
        trashed,
    }
}

impl Shown<'_> {
    /// The tree's rows, the one at the cursor in brackets.
    fn rows(&mut self) -> Vec<String> {
        self.vcx.run_until_parked();
        self.vcx.update(|_, cx| {
            let tree = &self.ws.read(cx).tree;
            (tree.rows().iter())
                .map(|row| match tree.cursor.as_ref() == Some(&row.path) {
                    true => format!("[{}]", row.path.display()),
                    false => row.path.display().to_string(),
                })
                .collect()
        })
    }

    /// The titles of the open tabs.
    fn tabs(&mut self) -> Vec<String> {
        self.vcx.run_until_parked();
        self.vcx.update(|_, cx| {
            let ws = self.ws.read(cx);
            ws.views(cx)
                .iter()
                .map(|v| v.path.display().to_string())
                .collect()
        })
    }

    fn notice(&mut self) -> String {
        self.vcx.run_until_parked();
        self.vcx
            .update(|_, cx| self.ws.read(cx).notice.clone().unwrap_or_default())
    }

    /// Puts the tree's cursor on `path`, with the keys.
    fn on(&mut self, path: &str) {
        self.vcx.update(|window, cx| {
            self.ws.update(cx, |ws, cx| {
                ws.reveal_in_tree(Some(path.into()), false, window, cx)
            })
        });
        self.vcx.run_until_parked();
    }

    /// Replaces what the palette has typed with `text` and takes it.
    fn answer(&mut self, text: &str) {
        self.vcx.run_until_parked();
        self.vcx.simulate_keystrokes("secondary-a");
        self.vcx.simulate_input(text);
        self.vcx.simulate_keystrokes("enter");
        self.vcx.run_until_parked();
    }

    /// What the palette, which is open, offers for what is typed.
    fn offered(&mut self) -> Vec<String> {
        self.vcx.run_until_parked();
        self.vcx.update(|_, cx| {
            let palette = self.ws.read(cx).palette.as_ref().expect("it stays open");
            let shown = palette.shown.iter();
            shown.map(|&at| palette.entries[at].title.clone()).collect()
        })
    }

    fn typed(&mut self) -> String {
        self.vcx.run_until_parked();
        self.vcx.update(|_, cx| {
            let palette = self.ws.read(cx).palette.as_ref().unwrap();
            palette.text(cx)
        })
    }
}

#[gpui::test]
fn files_and_folders_are_made_where_the_tree_is(cx: &mut TestAppContext) {
    let mut s = shown(cx, false);
    s.on("src");
    s.vcx.dispatch_action(detente_gui::NewFile);
    assert_eq!(s.typed(), "src/", "in the directory at the cursor");
    s.answer("src/deep/new.rs");
    assert_eq!(s.notice(), "made src/deep/new.rs");
    assert!(s.dir.path().join("src/deep/new.rs").exists());
    assert_eq!(s.tabs(), ["a.rs", "src/deep/new.rs"], "it opens");
    let rows = [
        "src",
        "src/deep",
        "[src/deep/new.rs]",
        "src/lib.rs",
        "README.md",
        "a.rs",
    ];
    assert_eq!(s.rows(), rows);

    // An empty directory is listed though git does not know it, until it is gone.
    s.on("a.rs");
    s.vcx.dispatch_action(detente_gui::NewFolder);
    assert_eq!(s.typed(), "", "beside the file at the cursor");
    s.answer("empty");
    assert_eq!(s.rows()[0], "[empty]");
    s.vcx.dispatch_action(detente_gui::NewFolder);
    s.answer("empty");
    assert_eq!(s.offered(), ["empty is there already"]);
    s.vcx.simulate_keystrokes("escape");
    std::fs::remove_dir(s.dir.path().join("empty")).unwrap();
    s.vcx
        .update(|_, cx| s.ws.update(cx, |ws, cx| ws.refresh_file_tree(cx)));
    assert_eq!(s.rows()[0], "src");
}

#[gpui::test]
fn the_box_for_a_path_stays_until_it_has_one(cx: &mut TestAppContext) {
    let mut s = shown(cx, false);
    s.on("src");
    s.vcx.dispatch_action(detente_gui::NewFile);
    // Enter before the name: the rest of it is typed into the box still.
    assert_eq!(s.typed(), "src/");
    assert!(s.offered().is_empty());
    s.vcx.simulate_keystrokes("enter");
    s.vcx.simulate_input("lib.rs");
    s.vcx.simulate_keystrokes("enter");
    assert_eq!(s.typed(), "src/lib.rs");
    for (path, why) in [
        ("src/lib.rs", "src/lib.rs is there already"),
        ("a.rs/b.rs", "a.rs is not a folder"),
        ("../b.rs", "../b.rs: not a path in the repository"),
        (".git/b.rs", "git's own files are not changed here"),
    ] {
        s.answer(path);
        assert_eq!(s.offered(), [why]);
    }
    s.answer("src/new.rs");
    assert_eq!(s.notice(), "made src/new.rs");

    // A folder's can end in a slash, which one there is only the start of.
    s.on("src");
    s.vcx.dispatch_action(detente_gui::NewFolder);
    assert_eq!(s.typed(), "src/");
    assert!(s.offered().is_empty());
    s.vcx.simulate_input("more/");
    assert_eq!(s.offered(), ["New folder src/more"]);
    s.vcx.simulate_keystrokes("enter");
    assert_eq!(s.notice(), "made src/more/");

    // So does the box for a name of anything else.
    s.vcx.dispatch_action(detente_gui::NewBranch);
    s.vcx.run_until_parked();
    s.vcx.simulate_keystrokes("enter");
    assert!(s.offered().is_empty());
}

#[gpui::test]
fn a_renamed_file_is_followed_by_its_view(cx: &mut TestAppContext) {
    let mut s = shown(cx, false);
    let view = s.vcx.update(|_, cx| s.ws.read(cx).view(1).unwrap().clone());
    let insert = |s: &mut Shown| {
        s.vcx.update(|window, cx| {
            let editor = view.read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_cursor_position(gpui::component::input::Position::new(1, 2), window, cx);
                editor.insert("X", window, cx)
            })
        });
        s.vcx.run_until_parked();
    };
    // Unsaved edits would be left behind.
    insert(&mut s);
    s.on("a.rs");
    s.vcx.simulate_keystrokes("f2");
    assert_eq!(s.typed(), "a.rs");
    s.answer("src/b.rs");
    assert_eq!(s.notice(), "a.rs has unsaved edits: save it first");
    assert!(s.dir.path().join("a.rs").exists());

    s.vcx.update(|window, cx| {
        view.update(cx, |view, cx| view.save(window, cx));
    });
    s.on("a.rs");
    s.vcx.simulate_keystrokes("f2");
    s.answer("src/b.rs");
    assert_eq!(s.notice(), "moved a.rs to src/b.rs");
    assert_eq!(s.tabs(), ["src/b.rs"]);
    // Where git had it, it is listed as deleted.
    let rows = ["src", "[src/b.rs]", "src/lib.rs", "README.md", "a.rs"];
    assert_eq!(s.rows(), rows);
    let (at, text) = s.vcx.update(|_, cx| {
        let editor = view.read(cx).editor.read(cx);
        (editor.cursor_position(), editor.value().to_string())
    });
    assert_eq!((at.line, at.character), (1, 3), "the cursor stays");
    assert_eq!(text, "one\ntwXo\n");

    // A directory takes its views and stays open.
    s.on("src");
    s.vcx.simulate_keystrokes("f2");
    s.answer("lib");
    assert_eq!(s.tabs(), ["lib/b.rs"]);
    let rows = [
        "[lib]",
        "lib/b.rs",
        "lib/lib.rs",
        "src",
        "README.md",
        "a.rs",
    ];
    assert_eq!(s.rows(), rows);

    // Nothing is written over.
    s.on("README.md");
    s.vcx.simulate_keystrokes("f2");
    s.answer("lib/b.rs");
    assert_eq!(s.offered(), ["lib/b.rs is there already"]);
    assert!(s.dir.path().join("README.md").exists());
}

#[gpui::test]
fn a_name_with_a_line_break_shows_it_and_keeps_it(cx: &mut TestAppContext) {
    let mut s = shown(cx, false);
    let (old, new) = ("src/old\nname.rs", "src/new\nname.rs");
    std::fs::write(s.dir.path().join(old), "o\n").unwrap();
    s.vcx
        .update(|_, cx| s.ws.update(cx, |ws, cx| ws.refresh_file_tree(cx)));
    s.vcx.run_until_parked();
    s.on(old);
    s.vcx.simulate_keystrokes("enter");
    let title = (s.vcx).update(|_, cx| s.ws.read(cx).active_view().unwrap().title(cx));
    assert_eq!(title, "detente: src/old[U+000A]name.rs @ work tree");
    s.on(old);
    s.vcx.simulate_keystrokes("f2");
    assert_eq!(s.typed(), "src/old[U+000A]name.rs");
    s.answer("src/new[U+000A]name.rs");
    let said = "moved src/old[U+000A]name.rs to src/new[U+000A]name.rs";
    assert_eq!(s.notice(), said);
    assert!(s.dir.path().join(new).exists() && !s.dir.path().join(old).exists());
}

#[gpui::test]
fn what_is_kept_of_a_renamed_file_goes_with_it(cx: &mut TestAppContext) {
    let mut s = shown(cx, true);
    let view = s.vcx.update(|_, cx| s.ws.read(cx).view(1).unwrap().clone());
    let show = |s: &mut Shown, path: &str, line| {
        let to = detente_core::navigate::Location {
            path: path.into(),
            line,
            column: 0,
        };
        s.vcx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.navigate(to, window, cx);
                let editor = gpui::Focusable::focus_handle(&view.editor, cx);
                window.focus(&editor, cx);
            })
        });
        s.vcx.run_until_parked();
    };
    let shows = |s: &mut Shown| {
        s.vcx.run_until_parked();
        s.vcx.update(|_, cx| {
            let view = view.read(cx);
            let editor = view.editor.read(cx);
            let path = view.location.path.display().to_string();
            (
                path,
                editor.cursor_position().line,
                editor.value().to_string(),
            )
        })
    };
    let rename = |s: &mut Shown, from: &str, to: &str| {
        s.on(from);
        s.vcx.dispatch_action(detente_gui::RenameFile);
        s.answer(to);
        assert_eq!(s.notice(), format!("moved {from} to {to}"));
    };
    let (edited, original) = ("one\nwo\n".to_owned(), "one\ntwo\n".to_owned());

    // One navigated away from: a mark in it, its last change, and the way back to it.
    show(&mut s, "a.rs", 1);
    s.vcx.simulate_keystrokes("m a m shift-a x secondary-s");
    let lines = detente_core::command::Lines { start: 2, end: 2 };
    let (style, owner) = (
        detente_core::command::Style::Info,
        detente_core::command::Owner::Agent,
    );
    s.vcx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.highlight(9, lines, style, owner, None, cx)
        })
    });
    show(&mut s, "README.md", 0);
    rename(&mut s, "a.rs", "src/b.rs");
    show(&mut s, "README.md", 0);
    s.vcx.simulate_keystrokes("ctrl-o ctrl-o");
    assert_eq!(shows(&mut s), ("src/b.rs".into(), 1, edited.clone()));
    let marked = (s.vcx).update(|_, cx| view.read(cx).highlights[0].path.clone());
    assert_eq!(marked, Path::new("src/b.rs"));
    s.vcx.simulate_keystrokes("g g ' a");
    assert_eq!(shows(&mut s).1, 1);
    s.vcx.simulate_keystrokes("u");
    assert_eq!(shows(&mut s).2, original);
    s.vcx.simulate_keystrokes("ctrl-r");
    assert_eq!(shows(&mut s).2, edited);

    // The one shown, with a directory.
    rename(&mut s, "src", "lib");
    show(&mut s, "lib/b.rs", 0);
    s.vcx.simulate_keystrokes("u");
    assert_eq!(shows(&mut s), ("lib/b.rs".into(), 1, original));
    s.vcx.simulate_keystrokes("ctrl-r secondary-s");
    show(&mut s, "README.md", 0);
    s.vcx.simulate_keystrokes("' shift-a");
    assert_eq!(shows(&mut s), ("lib/b.rs".into(), 1, edited));
}

#[gpui::test]
fn the_places_last_listed_go_with_a_renamed_file(cx: &mut TestAppContext) {
    let mut s = shown(cx, false);
    let view = s.vcx.update(|_, cx| s.ws.read(cx).view(1).unwrap().clone());
    s.vcx.simulate_keystrokes("secondary-shift-f");
    s.vcx.simulate_input("two");
    let pause = std::time::Duration::from_millis(300);
    s.vcx.executor().advance_clock(pause);
    s.vcx.run_until_parked();
    view.update_in(s.vcx, |view, window, cx| {
        assert_eq!((view.name_matches, view.choices.len()), (0, 1));
        view.pick(0, window, cx);
    });
    s.on("a.rs");
    s.vcx.dispatch_action(detente_gui::RenameFile);
    s.answer("b.rs");
    view.update_in(s.vcx, |view, window, cx| {
        assert!(view.step_result(true, window, cx));
        assert_eq!(view.status, "1 of 1 lines with two");
        assert_eq!(view.location.path, Path::new("b.rs"));
    });
}

#[gpui::test]
fn a_file_is_duplicated_and_trashed_once_confirmed(cx: &mut TestAppContext) {
    let mut s = shown(cx, false);
    // Without the tree's keys, the shown file is meant.
    s.vcx.dispatch_action(detente_gui::DuplicateFile);
    assert_eq!(s.typed(), "a copy.rs");
    s.vcx.simulate_keystrokes("enter");
    assert_eq!(s.notice(), "copied a.rs to a copy.rs");
    assert_eq!(s.tabs(), ["a.rs", "a copy.rs"]);

    s.on("a.rs");
    s.vcx.simulate_keystrokes("delete");
    s.vcx.simulate_prompt_answer("Cancel");
    s.vcx.run_until_parked();
    assert!(s.trashed.lock().unwrap().is_empty());
    s.vcx.simulate_keystrokes("delete");
    s.vcx.simulate_prompt_answer("Move to Trash");
    assert_eq!(s.notice(), "moved a.rs to the trash");
    let gone = s.dir.path().canonicalize().unwrap().join("a.rs");
    assert_eq!(*s.trashed.lock().unwrap(), [gone]);
    assert_eq!(s.tabs(), ["a copy.rs"], "its view closes");

    s.on("src");
    s.vcx.dispatch_action(detente_gui::DuplicateFile);
    assert_eq!(s.notice(), "only a file can be duplicated");
}

#[gpui::test]
fn a_file_dragged_onto_a_directory_moves_there(cx: &mut TestAppContext) {
    let mut s = shown(cx, false);
    let none = Modifiers::none();
    let drag = |s: &mut Shown, from: &'static str, to: &'static str| {
        s.vcx.run_until_parked();
        let from = s.vcx.debug_bounds(from).unwrap().center();
        let to = s.vcx.debug_bounds(to).unwrap().center();
        s.vcx.simulate_mouse_down(from, MouseButton::Left, none);
        let nudged = from + gpui::point(gpui::px(6.), gpui::px(0.));
        s.vcx.simulate_mouse_move(nudged, MouseButton::Left, none);
        s.vcx.simulate_mouse_move(to, MouseButton::Left, none);
        s.vcx.simulate_mouse_up(to, MouseButton::Left, none);
        s.vcx.run_until_parked();
    };
    drag(&mut s, "tree-README.md", "tree-src");
    s.vcx.simulate_prompt_answer("Move");
    assert_eq!(s.notice(), "moved README.md to src/README.md");
    let tree_has_keys = s
        .vcx
        .update(|window, cx| (s.ws).update(cx, |ws, cx| ws.tree_focus(cx).is_focused(window)));
    assert!(tree_has_keys);
    let rows = ["src", "[src/README.md]", "src/lib.rs", "README.md", "a.rs"];
    assert_eq!(s.rows(), rows);

    // Beside a file at the root is the root, and onto its own directory is nowhere new.
    drag(&mut s, "tree-src/README.md", "tree-src");
    assert!(!s.vcx.has_pending_prompt());
    drag(&mut s, "tree-src/README.md", "tree-a.rs");
    s.vcx.simulate_prompt_answer("Move");
    assert_eq!(s.notice(), "moved src/README.md to README.md");
}

#[gpui::test]
fn vim_keys_change_the_files_of_the_tree(cx: &mut TestAppContext) {
    let mut s = shown(cx, true);
    s.on("src/lib.rs");
    s.vcx.simulate_keystrokes("a");
    assert_eq!(s.typed(), "src/");
    s.vcx.simulate_keystrokes("escape");
    s.on("src/lib.rs");
    s.vcx.simulate_keystrokes("r");
    assert_eq!(s.typed(), "src/lib.rs");
    s.vcx.simulate_keystrokes("escape");
    s.on("src/lib.rs");
    s.vcx.simulate_keystrokes("d");
    assert!(s.vcx.has_pending_prompt());
}

#[gpui::test]
fn a_revision_s_files_are_not_changed(cx: &mut TestAppContext) {
    let mut s = shown(cx, false);
    open(s.vcx, s.dir.path(), Some("HEAD"));
    s.vcx.run_until_parked();
    s.vcx.dispatch_action(detente_gui::TrashFile);
    let said = "the file tree lists no work tree to change files in";
    assert_eq!(s.notice(), said);
}

/// Another repository, with an `a.rs` and `README.md` too, whose `a.rs` is shown in front of the
/// window's.
fn beside(s: &mut Shown) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    for file in ["a.rs", "README.md"] {
        std::fs::write(d.join(file), "other\n").unwrap();
    }
    git(d, &["add", "."]);
    git(d, &["commit", "-q", "-m", "first"]);
    open(s.vcx, d, None);
    dir
}

/// What is asked about is changed in the repository it was asked of, whichever one the window
/// shows by the time of the answer.
#[gpui::test]
fn an_answer_changes_the_files_asked_about(cx: &mut TestAppContext) {
    let mut s = shown(cx, false);
    let own = s.dir.path().canonicalize().unwrap();
    s.on("README.md");
    s.vcx.simulate_keystrokes("delete");
    let (_, detail) = s.vcx.pending_prompt().unwrap();
    assert_eq!(detail, "It can be put back from there.");
    let other = beside(&mut s);
    s.vcx.simulate_prompt_answer("Move to Trash");
    assert_eq!(s.notice(), "moved README.md to the trash");
    assert_eq!(*s.trashed.lock().unwrap(), [own.join("README.md")]);
    assert_eq!(s.rows(), ["[README.md]", "a.rs"], "the other's");

    // With two shown, the question names its repository.
    s.on("README.md");
    s.vcx.simulate_keystrokes("delete");
    let (_, detail) = s.vcx.pending_prompt().unwrap();
    let name = other.path().canonicalize().unwrap();
    let name = name.file_name().unwrap().display().to_string();
    let named = format!("In {name}. It can be put back from there.");
    assert_eq!(detail, named);
    s.vcx.simulate_prompt_answer("Cancel");

    // A path typed is one in the repository it was asked for.
    s.vcx.dispatch_action(detente_gui::NewFile);
    open(s.vcx, &own, None);
    s.answer("b.rs");
    assert_eq!(s.notice(), "made b.rs");
    assert!(other.path().join("b.rs").exists() && !own.join("b.rs").exists());
    let root = s.vcx.update(|_, cx| {
        let view = s.ws.read(cx).active_view().unwrap().code().unwrap();
        view.read(cx).repo().root().to_path_buf()
    });
    assert_eq!(root, other.path().canonicalize().unwrap(), "it is shown");
}

/// The tree lists the repository of the file to show in it, coming from a tab behind another's.
#[gpui::test]
fn a_file_of_another_repository_is_shown_in_its_tree(cx: &mut TestAppContext) {
    let mut s = shown(cx, false);
    let own = s.dir.path().canonicalize().unwrap();
    let _other = beside(&mut s);
    assert_eq!(s.rows(), ["README.md", "a.rs"]);
    let reveal = detente_gui::RevealPath {
        root: own,
        path: "src/lib.rs".into(),
        dir: false,
    };
    s.vcx.dispatch_action(reveal);
    let rows = ["src", "[src/lib.rs]", "README.md", "a.rs"];
    assert_eq!(s.rows(), rows);
    let shown = s.vcx.update(|_, cx| s.ws.read(cx).shown());
    assert_eq!(shown, Some(1));
}
