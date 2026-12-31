//! The code view in gpui's headless test platform (NAVIGA-1, NAVIGA-2, NAVIGA-3, NAVIGA-8,
//! NAVIGA-9, WORKSP-12).

use std::path::Path;
use std::process::Command;

use detente_core::diff::MarkKind;
use detente_core::git::Repo;
use detente_core::navigate::Location;
use detente_gui::code::{self, CodeView};
use gpui::base::text::CaretAffinity;
use gpui::component::input::GoToDefinition;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// A repository where `main.rs` calls `helper`, defined in `lib.rs`.
fn repo() -> (tempfile::TempDir, Repo) {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("lib.rs"), "pub fn helper() {}\n").unwrap();
    std::fs::write(d.join("main.rs"), "fn main() {\n    helper();\n}\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let repo = Repo::discover(d).unwrap();
    (dir, repo)
}

fn at(path: &str, line: usize, column: usize) -> Location {
    Location {
        path: path.into(),
        line,
        column,
    }
}

fn open(
    cx: &mut TestAppContext,
    repo: Repo,
    rev: Option<&str>,
    location: Location,
) -> (Entity<CodeView>, &'static mut VisualTestContext) {
    cx.update(detente_gui::init);
    let rev = rev.map(str::to_owned);
    let opening = cx.update(|cx| code::open(repo, rev, location, cx));
    let (handle, view) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("open a window");
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    (view, vcx)
}

fn text(view: &Entity<CodeView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, cx| v.editor.read(cx).value().to_string())
}

#[gpui::test]
fn large_files_are_shown_unwrapped_until_wrapped(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let many: String = (0..5_001).map(|n| format!("line {n}\n")).collect();
    std::fs::write(dir.path().join("many.txt"), many).unwrap();
    let wide = ("1,".repeat(100_000) + "\n").repeat(6);
    std::fs::write(dir.path().join("wide.json"), &wide).unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    let wrapped =
        |view: &Entity<CodeView>, cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.wrapped);
    assert!(wrapped(&view, cx), "a small file is wrapped");

    view.update_in(cx, |v, window, cx| {
        v.navigate(at("many.txt", 0, 0), window, cx)
    });
    assert!(!wrapped(&view, cx), "over 5,000 lines");
    view.update_in(cx, |v, window, cx| v.toggle_wrap(window, cx));
    assert!(wrapped(&view, cx), "wrapped when asked");
    view.update_in(cx, |v, window, cx| v.toggle_wrap(window, cx));
    assert!(!wrapped(&view, cx));

    view.update_in(cx, |v, window, cx| {
        v.navigate(at("main.rs", 0, 0), window, cx)
    });
    assert!(wrapped(&view, cx), "the next file goes by its own size");
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("wide.json", 0, 0), window, cx)
    });
    assert!(!wrapped(&view, cx), "over 1 MiB in a few lines");
    assert_eq!(text(&view, cx).len(), wide.len(), "and shown whole");

    // With the setting off, none is until it is asked to be.
    cx.update(|_, cx| {
        let mut settings = detente_gui::settings::settings(cx);
        settings.wrap_lines = false;
        detente_gui::settings::set(settings, cx);
    });
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("main.rs", 0, 0), window, cx)
    });
    assert!(!wrapped(&view, cx));
    view.update_in(cx, |v, window, cx| v.toggle_wrap(window, cx));
    assert!(wrapped(&view, cx));
}

#[gpui::test]
fn what_is_read_stays_in_place_when_the_lines_wrap_anew(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let long = "word ".repeat(30);
    let lines: String = (0..300).map(|n| format!("{n} {long}\n")).collect();
    std::fs::write(dir.path().join("long.txt"), lines).unwrap();
    let (view, cx) = open(cx, repo, None, at("long.txt", 0, 0));
    let resize = |cx: &mut VisualTestContext, width: f32| {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(600.)));
        cx.run_until_parked();
    };
    // How many rows the text has, and the first line in view.
    let seen = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, cx| {
            let rows = v.editor.read(cx).display_map().display_row_count();
            (rows, v.visible_lines(cx).unwrap().start)
        })
    };

    // With the cursor out of view the first line stays, whether or not the editor has the keys.
    resize(cx, 1400.);
    let (rows, _) = seen(cx);
    view.update(cx, |v, cx| {
        v.editor.update(cx, |state, cx| {
            let height = f64::from(f32::from(state.line_height().unwrap()));
            let row = state.display_map().buffer_line_to_display_row(200);
            state.scroll_by_y_f64(-height * row as f64, cx);
        })
    });
    assert_eq!(seen(cx), (rows, 201));
    for focused in [true, false] {
        cx.update(|window, cx| match focused {
            true => view.update(cx, |v, cx| {
                v.editor.update(cx, |state, cx| state.focus(window, cx))
            }),
            false => window.blur(cx),
        });
        resize(cx, 500.);
        let (narrow, first) = seen(cx);
        assert!(narrow > rows, "{narrow} > {rows}");
        assert_eq!(first, 201);
        resize(cx, 1400.);
        assert_eq!(seen(cx), (rows, 201));
    }
    // So it does when wrapping is turned off and on.
    view.update_in(cx, |v, window, cx| v.toggle_wrap(window, cx));
    assert_eq!(seen(cx).1, 201);
    view.update_in(cx, |v, window, cx| v.toggle_wrap(window, cx));
    assert_eq!(seen(cx), (rows, 201));

    // A cursor in view stays where it is in it.
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("long.txt", 150, 0), window, cx)
    });
    cx.run_until_parked();
    let cursor = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            let state = v.editor.read(cx);
            let at = state.cursor();
            state.range_to_bounds(&(at..at)).map(|b| b.top())
        })
    };
    let before = cursor(cx).expect("in view");
    resize(cx, 500.);
    assert_eq!(cursor(cx), Some(before));
    resize(cx, 1400.);
    assert_eq!(cursor(cx), Some(before));

    // Going somewhere else while the width changes goes there.
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("long.txt", 20, 0), window, cx)
    });
    resize(cx, 500.);
    let lines = view.read_with(cx, |v, cx| v.visible_lines(cx).unwrap());
    assert!((lines.start..=lines.end).contains(&21), "{lines:?}");
}

#[gpui::test]
fn a_narrow_status_line_keeps_the_cursors_position(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    view.update(cx, |v, cx| {
        v.status = "reloaded, it changed on disk".into();
        cx.notify();
    });
    // The right end of the position, and whether the language and the line ending are in view.
    let shown = |cx: &mut VisualTestContext, width: f32| {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(300.)));
        cx.run_until_parked();
        let position = cx.debug_bounds("cursor-position").unwrap();
        let in_line = |part: gpui::Bounds<gpui::Pixels>| part.top() < position.center().y;
        (
            position.right() <= gpui::px(width) && position.size.height < gpui::px(30.),
            cx.debug_bounds("file-language").is_some_and(in_line),
            cx.debug_bounds("file-ending").is_some_and(in_line),
        )
    };
    assert_eq!(shown(cx, 900.), (true, true, true));
    let mut seen = vec![(true, true, true)];
    for width in (110..=600).rev().step_by(5) {
        let now = shown(cx, width as f32);
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    let less = [
        (true, true, true),
        (true, true, false),
        (true, false, false),
    ];
    assert_eq!(seen, less, "the line ending goes first, then the language");
}

#[gpui::test]
fn a_location_that_cannot_be_shown_leaves_the_history(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("gone.rs", 0, 0), window, cx)
    });
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("main.rs", 1, 6), "not moved");
        assert!(v.back.is_empty(), "no jump to go back from");
    });

    // Files gone since they were left are passed over, both ways, and named once.
    let go = |cx: &mut VisualTestContext, path: &str, line| {
        view.update_in(cx, |v, window, cx| {
            v.navigate(at(path, line, 0), window, cx)
        })
    };
    let state = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| (v.location.clone(), v.status.clone()))
    };
    for name in ["a.rs", "b.rs"] {
        std::fs::write(dir.path().join(name), "one\ntwo\n").unwrap();
    }
    for (path, line) in [("a.rs", 0), ("a.rs", 1), ("b.rs", 0), ("lib.rs", 0)] {
        go(cx, path, line);
    }
    std::fs::remove_file(dir.path().join("a.rs")).unwrap();
    std::fs::remove_file(dir.path().join("b.rs")).unwrap();
    view.update_in(cx, |v, window, cx| v.go_back(window, cx));
    let said = "b.rs and 1 more are gone".to_owned();
    assert_eq!(state(cx), (at("main.rs", 1, 6), said));
    view.update_in(cx, |v, window, cx| v.go_forward(window, cx));
    assert_eq!(state(cx), (at("lib.rs", 0, 0), String::new()));

    // With no other place left the view stays.
    std::fs::remove_file(dir.path().join("main.rs")).unwrap();
    view.update_in(cx, |v, window, cx| v.go_back(window, cx));
    assert_eq!(state(cx), (at("lib.rs", 0, 0), "main.rs is gone".into()));
    view.read_with(cx, |v, _| {
        assert!(v.back.is_empty() && v.forward.is_empty());
    });
}

#[gpui::test]
fn a_place_lands_a_third_down_and_back_shows_the_view_as_it_was(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let lines: String = (0..300).map(|n| format!("{n}\n")).collect();
    let wide = lines.replace("250\n", &format!("{}\n", "wide ".repeat(400)));
    std::fs::write(dir.path().join("a.txt"), &lines).unwrap();
    std::fs::write(dir.path().join("wide.txt"), wide).unwrap();
    let (view, cx) = open(cx, repo, None, at("a.txt", 0, 0));
    cx.update(|_, cx| {
        let mut settings = detente_gui::settings::settings(cx);
        settings.wrap_lines = false;
        detente_gui::settings::set(settings, cx);
    });
    // How far the text is scrolled, in rows and sideways in pixels, and the rows in view.
    let seen = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, cx| {
            let editor = v.editor.read(cx);
            let height = f64::from(f32::from(editor.line_height().unwrap()));
            let rows = f64::from(f32::from(editor.input_bounds().size.height)) / height;
            let top = (-editor.scroll_y_f64() / height * 100.).round() / 100.;
            (top, f32::from(editor.scroll_offset().x), rows)
        })
    };
    let go = |cx: &mut VisualTestContext, path: &str, line, column| {
        view.update_in(cx, |v, window, cx| {
            v.navigate(at(path, line, column), window, cx)
        });
        seen(cx)
    };
    let scroll = |cx: &mut VisualTestContext, rows: f64| {
        view.update(cx, |v, cx| {
            v.editor.update(cx, |state, cx| {
                let height = f64::from(f32::from(state.line_height().unwrap()));
                state.scroll_by_y_f64(-height * rows, cx);
            })
        });
        seen(cx)
    };
    let back = |cx: &mut VisualTestContext, forward: bool| {
        view.update_in(cx, |v, window, cx| match forward {
            true => v.go_forward(window, cx),
            false => v.go_back(window, cx),
        });
        (seen(cx), view.read_with(cx, |v, _| v.location.line))
    };
    let (_, _, rows) = seen(cx);
    let third = (rows / 3.).floor();

    // The cursor stays behind, out of view.
    let first = scroll(cx, 37.25);
    assert_eq!(first.0, 37.25);
    assert_eq!(go(cx, "a.txt", 45, 0), first, "in view: nothing moves");
    assert_eq!(go(cx, "a.txt", 200, 0).0, 200. - third);
    let second = scroll(cx, -3.5);
    assert_eq!(go(cx, "wide.txt", 100, 0).0, 100. - third);
    let third_down = go(cx, "wide.txt", 250, 1500);
    assert_eq!(third_down.0, 250. - third);
    assert!(third_down.1 < -100., "to its column: {third_down:?}");
    // The end of the text is no further up than the bottom of the view.
    let end = go(cx, "a.txt", 299, 0);
    assert!(end.0 > 299. - rows && end.1 == 0., "{end:?}");

    assert_eq!(back(cx, false), (third_down, 250));
    back(cx, false);
    assert_eq!(back(cx, false), (second, 200));
    assert_eq!(back(cx, false), (first, 45));
    assert_eq!(back(cx, false), (first, 0));
    back(cx, true);
    assert_eq!(back(cx, true), (second, 200));
}

#[gpui::test]
fn a_choice_gone_to_lands_under_the_picker(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let lines: String = (0..300).map(|n| format!("{n}\n")).collect();
    std::fs::write(dir.path().join("a.txt"), lines).unwrap();
    let (view, cx) = open(cx, repo, None, at("a.txt", 0, 0));
    view.update_in(cx, |v, window, cx| {
        let lines = [5, 100, 200].map(|line| at("a.txt", line, 0));
        v.choose(lines.into(), "lines", window, cx);
    });
    // How far down the view the cursor's line is, from 0 to 1, with the picker open.
    let mut down = |ix| {
        cx.run_until_parked();
        view.update_in(cx, |v, window, cx| v.open_choice(ix, window, cx));
        cx.run_until_parked();
        view.read_with(cx, |v, cx| {
            let editor = v.editor.read(cx);
            let (at, view) = (editor.cursor(), editor.input_bounds());
            let line = editor.range_to_bounds(&(at..at)).expect("in view");
            (line.top() - view.top()) / view.size.height
        })
    };
    for ix in [1, 2] {
        let down = down(ix);
        assert!((0.6..0.9).contains(&down), "{down}");
    }
}

#[gpui::test]
fn go_to_definition_then_back_and_forward(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    assert_eq!(
        cx.window_title().as_deref(),
        Some("detente: main.rs @ work tree")
    );
    assert_eq!(text(&view, cx), "fn main() {\n    helper();\n}\n");

    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 7));
        assert_eq!(v.back, vec![at("main.rs", 1, 6)]);
        assert_eq!(
            v.status,
            "definition of helper by name (no language server)"
        );
    });
    assert_eq!(text(&view, cx), "pub fn helper() {}\n");
    assert_eq!(
        cx.window_title().as_deref(),
        Some("detente: lib.rs @ work tree")
    );

    cx.simulate_keystrokes(&format!("{}-alt-left", detente_gui::SECONDARY));
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("main.rs", 1, 6));
        assert_eq!(v.forward, vec![at("lib.rs", 0, 7)]);
        assert!(v.back.is_empty());
    });

    cx.simulate_keystrokes(&format!("{}-alt-right", detente_gui::SECONDARY));
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 7));
        assert!(v.forward.is_empty());
    });

    // The bracket keys too, over the editor's indent and outdent.
    cx.simulate_keystrokes(&format!("{}-[", detente_gui::SECONDARY));
    view.read_with(cx, |v, _| assert_eq!(v.location, at("main.rs", 1, 6)));
    assert_eq!(
        text(&view, cx),
        "fn main() {\n    helper();\n}\n",
        "not outdented"
    );
    cx.simulate_keystrokes(&format!("{}-]", detente_gui::SECONDARY));
    view.read_with(cx, |v, _| assert_eq!(v.location, at("lib.rs", 0, 7)));
    assert_eq!(text(&view, cx), "pub fn helper() {}\n", "not indented");
}

#[gpui::test]
fn a_peek_found_after_leaving_the_file_is_dropped(cx: &mut TestAppContext) {
    let (_dir, repo) = two_definitions();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    view.update_in(cx, |v, window, cx| {
        v.peek_definition(window, cx);
        v.navigate(at("util.rs", 0, 0), window, cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.peek.is_none(), "not on a line of util.rs");
        assert_eq!(v.searching, None);
        assert_eq!(v.location, at("util.rs", 0, 0));
    });
}

#[gpui::test]
fn answers_leave_a_focus_moved_meanwhile_where_it_is(cx: &mut TestAppContext) {
    let (_dir, repo) = two_definitions();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    // Something else in the window takes the focus while the search runs.
    let elsewhere = cx.update(|_, cx| cx.focus_handle());
    let away = |cx: &mut VisualTestContext| cx.update(|window, cx| window.focus(&elsewhere, cx));
    let still_away = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| window.focused(cx).as_ref() == Some(&elsewhere))
    };

    view.update_in(cx, |v, window, cx| v.peek_definition(window, cx));
    away(cx);
    cx.run_until_parked();
    assert!(still_away(cx));
    view.read_with(cx, |v, _| {
        assert!(v.peek.is_none());
        assert_eq!(
            v.status,
            "2 definitions of helper by name (no language server) (not shown: the focus moved)"
        );
    });

    view.update_in(cx, |v, window, cx| {
        window.focus(&gpui::Focusable::focus_handle(&v.editor, cx), cx);
        v.find_references(window, cx);
    });
    away(cx);
    cx.run_until_parked();
    assert!(still_away(cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices.len(), 3, "listed");
    });
}

#[gpui::test]
fn peek_shows_definitions_without_leaving(cx: &mut TestAppContext) {
    let (_dir, repo) = two_definitions();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    let peeked = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            let peek = v.peek.as_ref()?;
            Some((peek.choices[peek.chosen].clone(), peek.lines()))
        })
    };
    let numbered =
        |lines: &[(usize, &str)]| lines.iter().map(|(n, t)| (*n, t.to_string())).collect();

    let lib = (at("lib.rs", 0, 7), numbered(&[(1, "pub fn helper() {}")]));
    let util = (
        at("util.rs", 1, 3),
        numbered(&[(1, "// x"), (2, "fn helper(n: u8) {}")]),
    );
    cx.simulate_keystrokes("alt-f12");
    cx.run_until_parked();
    assert_eq!(peeked(cx), Some(lib.clone()));
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("main.rs", 1, 6), "the view stays");
        let said = "2 definitions of helper by name (no language server)";
        assert_eq!(v.status, said);
    });

    // Up and down step through them; escape closes it where the view was.
    cx.simulate_keystrokes("down");
    assert_eq!(peeked(cx), Some(util));
    cx.simulate_keystrokes("down");
    assert_eq!(peeked(cx), Some(lib));
    cx.simulate_keystrokes("escape");
    assert_eq!(peeked(cx), None);
    view.read_with(cx, |v, _| assert_eq!(v.location, at("main.rs", 1, 6)));
    assert_eq!(text(&view, cx), "fn main() {\n    helper();\n}\n");

    // Enter goes to the one shown.
    cx.simulate_keystrokes("alt-f12");
    cx.run_until_parked();
    cx.simulate_keystrokes("up enter");
    assert_eq!(peeked(cx), None);
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("util.rs", 1, 3));
        assert_eq!(v.back, vec![at("main.rs", 1, 6)]);
    });

    // Nothing to peek at.
    view.update_in(cx, |v, window, cx| {
        v.editor.update(cx, |state, cx| {
            state.set_cursor_position(gpui::component::input::Position::new(0, 0), window, cx);
        });
    });
    cx.simulate_keystrokes("alt-f12");
    cx.run_until_parked();
    assert_eq!(peeked(cx), None);
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "no identifier at the cursor")
    });
}

#[gpui::test]
fn notes_are_drawn_in_rows_below_their_lines(cx: &mut TestAppContext) {
    use detente_core::command::{Lines, Owner, Style};
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    let note = |cx: &mut VisualTestContext, id, start, end, note: Option<&str>| {
        view.update(cx, |v, cx| {
            let lines = Lines { start, end };
            let note = note.map(str::to_owned);
            v.highlight(id, lines, Style::Warning, Owner::Agent, note, cx);
        });
        cx.run_until_parked();
    };
    let lines = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            v.note_rows(cx)
                .into_iter()
                .map(|(line, rows)| {
                    assert!(rows > 0);
                    line
                })
                .collect::<Vec<_>>()
        })
    };
    let spacer_rows = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            let state = v.editor.read(cx);
            let map = state.display_map();
            (0..12).filter(|&r| map.is_spacer_row(r)).count()
        })
    };

    // A highlight alone makes no room; a note makes it below its last line.
    note(cx, 1, 3, 3, None);
    assert_eq!(lines(cx), Vec::<usize>::new());
    assert_eq!(spacer_rows(cx), 0);
    note(cx, 2, 1, 2, Some("Calls *helper*"));
    assert_eq!(lines(cx), vec![1]);
    let rows = view.read_with(cx, |v, cx| v.note_rows(cx)[0].1);
    assert_eq!(spacer_rows(cx), rows, "the editor made the rows");
    view.read_with(cx, |v, cx| {
        let map = v.editor.read(cx).display_map();
        assert!(!map.is_spacer_row(1) && map.is_spacer_row(2));
    });

    // Notes ending on one line share its rows, which follow it through edits above it.
    note(cx, 3, 2, 2, Some("Also"));
    note(cx, 4, 3, 3, Some("End"));
    assert_eq!(lines(cx), vec![1, 2]);
    cx.simulate_input("// x\n");
    cx.run_until_parked();
    assert_eq!(lines(cx), vec![2, 3]);

    // Clearing the notes takes the rows away.
    view.update(cx, |v, cx| {
        v.clear_highlights(|h| h.note.is_some(), cx);
    });
    cx.run_until_parked();
    assert_eq!(lines(cx), Vec::<usize>::new());
    assert_eq!(spacer_rows(cx), 0);
}

#[gpui::test]
fn notes_out_of_view_are_measured(cx: &mut TestAppContext) {
    use detente_core::command::{Lines, Owner, Style};
    let (dir, repo) = repo();
    let long: String = (1..=300).map(|n| format!("let x{n} = {n};\n")).collect();
    std::fs::write(dir.path().join("long.rs"), long).unwrap();
    let (view, cx) = open(cx, repo, None, at("long.rs", 0, 0));
    let words = "word ".repeat(400);
    view.update(cx, |v, cx| {
        let lines = Lines {
            start: 280,
            end: 280,
        };
        v.highlight(1, lines, Style::Info, Owner::Agent, Some(words), cx);
    });
    cx.run_until_parked();
    let (line, rows) = view.read_with(cx, |v, cx| {
        assert_eq!(
            v.visible_lines(cx).map(|l| l.start),
            Some(1),
            "not scrolled to it"
        );
        v.note_rows(cx)[0]
    });
    assert_eq!(line, 279);
    // One line of text guesses two rows; wrapped at the editor's width it takes more.
    assert!(rows > 2, "{rows}");
}

#[gpui::test]
fn highlights_follow_edits(cx: &mut TestAppContext) {
    use detente_core::command::{Columns, Lines, Owner, Style};
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    let mark = |cx: &mut VisualTestContext, id, line, note: Option<&str>| {
        view.update(cx, |v, cx| {
            let lines = Lines {
                start: line,
                end: line,
            };
            let note = note.map(str::to_owned);
            v.highlight(id, lines, Style::Info, Owner::Agent, note, cx);
        });
        cx.run_until_parked();
    };
    let places = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            v.highlights
                .iter()
                .map(|h| {
                    (
                        h.id,
                        h.lines.start,
                        h.lines.end,
                        h.columns.map(|c| (c.start, c.end)),
                    )
                })
                .collect::<Vec<_>>()
        })
    };
    mark(cx, 1, 2, Some("Calls it"));
    mark(cx, 2, 2, None);
    // `helper` in `    helper();`.
    view.update(cx, |v, cx| v.narrow(2, Columns { start: 5, end: 11 }, cx));
    cx.run_until_parked();

    // A line added above moves them down.
    cx.simulate_input("// x\n");
    cx.run_until_parked();
    assert_eq!(places(cx), vec![(1, 3, 3, None), (2, 3, 3, Some((5, 11)))]);
    // The whole-line one's band moves with it.
    assert_eq!(view.read_with(cx, |v, cx| v.bands(cx)), vec![2..=2]);

    // A highlight added afterwards leaves them where the edit took them.
    mark(cx, 3, 1, None);
    assert_eq!(
        places(cx),
        vec![(1, 3, 3, None), (2, 3, 3, Some((5, 11))), (3, 1, 1, None)]
    );
    assert_eq!(view.read_with(cx, |v, cx| v.note_rows(cx))[0].0, 2);

    // Text typed before a column range moves its columns.
    view.update_in(cx, |v, window, cx| {
        v.editor.update(cx, |state, cx| {
            let at = gpui::component::input::Position::new(2, 0);
            state.set_cursor_position(at, window, cx);
        });
    });
    cx.simulate_input("  ");
    cx.run_until_parked();
    assert_eq!(places(cx)[1], (2, 3, 3, Some((7, 13))));
}

/// `repo()` with a second definition of `helper`, in `util.rs`.
fn two_definitions() -> (tempfile::TempDir, Repo) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("util.rs"), "// x\nfn helper(n: u8) {}\n").unwrap();
    git(dir.path(), &["add", "."]);
    (dir, repo)
}

#[gpui::test]
fn several_definitions_open_a_picker(cx: &mut TestAppContext) {
    let (_dir, repo) = two_definitions();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices, vec![at("lib.rs", 0, 7), at("util.rs", 1, 3)]);
        assert_eq!(v.location, at("main.rs", 1, 6), "not moved yet");
        let said = "2 definitions of helper by name (no language server)";
        assert_eq!((v.status.as_str(), v.choices_title.as_str()), (said, said));
        assert_eq!(v.previews, ["pub fn helper() {}", "fn helper(n: u8) {}"]);
    });

    cx.simulate_keystrokes("down");
    view.read_with(cx, |v, _| assert_eq!(v.chosen, 1));
    cx.simulate_keystrokes("down");
    view.read_with(cx, |v, _| assert_eq!(v.chosen, 0, "wraps"));
    cx.simulate_keystrokes("up enter");
    view.read_with(cx, |v, _| {
        assert!(v.choices.is_empty());
        assert_eq!(v.location, at("util.rs", 1, 3));
        assert_eq!(v.back, vec![at("main.rs", 1, 6)]);
    });
}

#[test]
fn offsets_of_lines_and_columns() {
    let text = "ab\nc\u{e9}d\n\nx";
    assert_eq!(code::offset_at(text, 0, 1), 1);
    assert_eq!(code::offset_at(text, 1, 2), 6, "columns are characters");
    assert_eq!(code::offset_at(text, 1, 9), 7, "to the line's end");
    assert_eq!(code::offset_at(text, 2, 3), 8);
    assert_eq!(code::offset_at(text, 3, 0), 9);
    // A line's end is before its `\r\n`, so typing there keeps the line break whole.
    assert_eq!(code::offset_at("ab\r\ncd", 0, 9), 2);
    assert_eq!(code::offset_at("ab\r\n\r\n", 1, 0), 4);
    assert_eq!(
        code::offset_at(text, 7, 0),
        text.len(),
        "past the last line"
    );
}

#[gpui::test]
fn a_file_with_characters_that_hide_code_says_so(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let hidden = "one\nif a \u{202e}{\nthree\nb\u{200b}c\n";
    std::fs::write(dir.path().join("hidden.rs"), hidden).unwrap();
    std::fs::write(dir.path().join("plain.rs"), "\u{feff}one \u{2192} two\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("hidden.rs", 0, 0));
    let click = |cx: &mut VisualTestContext, selector| {
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    let cursor = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            let at = v.editor.read(cx).cursor_position();
            (at.line, at.character)
        })
    };
    let go = |cx: &mut VisualTestContext, path| {
        view.update_in(cx, |v, window, cx| v.navigate(at(path, 0, 0), window, cx));
        cx.run_until_parked();
    };
    for to in [(1, 5), (3, 1), (1, 5)] {
        click(cx, "next-hidden");
        assert_eq!(cursor(cx), to);
    }

    go(cx, "plain.rs");
    assert!(cx.debug_bounds("hidden-characters").is_none());
    // Put away, it stays so until the file is opened again.
    go(cx, "hidden.rs");
    click(cx, "dismiss-hidden");
    assert!(cx.debug_bounds("hidden-characters").is_none());
    go(cx, "plain.rs");
    go(cx, "hidden.rs");
    assert!(cx.debug_bounds("hidden-characters").is_some());
}

#[gpui::test]
fn clicking_a_choice_goes_there_and_keeps_the_picker_open(cx: &mut TestAppContext) {
    let (_dir, repo) = two_definitions();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    let click = |cx: &mut VisualTestContext, ix| {
        view.update_in(cx, |v, window, cx| v.open_choice(ix, window, cx));
        cx.run_until_parked();
    };
    click(cx, 1);
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices.len(), 2, "still open");
        assert_eq!((v.chosen, v.location.clone()), (1, at("util.rs", 1, 3)));
    });
    click(cx, 0);
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices.len(), 2, "still open");
        assert_eq!((v.chosen, v.location.clone()), (0, at("lib.rs", 0, 7)));
        assert_eq!(v.back, vec![at("main.rs", 1, 6), at("util.rs", 1, 3)]);
    });
    click(cx, 0);
    view.read_with(cx, |v, _| assert_eq!(v.back.len(), 2, "no new history"));

    // The picker keeps the keys: arrows move in it and escape closes it, staying put.
    cx.simulate_keystrokes("down");
    view.read_with(cx, |v, _| assert_eq!(v.chosen, 1));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert!(v.choices.is_empty());
        assert_eq!(v.location, at("lib.rs", 0, 7));
    });
}

/// The status with the references to `helper` in [`repo`].
const TWO_REFERENCES: &str = "2 references to helper by name (no language server)";

#[gpui::test]
fn a_search_shows_while_it_runs(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("lib.rs", 0, 9));
    view.update_in(cx, |v, window, cx| v.find_references(window, cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.searching.as_deref(), Some("helper"));
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.searching, None, "done");
        assert_eq!(v.status, TWO_REFERENCES);
        // Each line fills the name where it is a whole word.
        assert_eq!(v.picker_fills("helper(helpers, Helper)"), vec![(0..6)]);
    });
}

#[gpui::test]
fn references_are_on_the_lines_unsaved_edits_moved_them_to(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("lib.rs", 0, 0));
    cx.simulate_keystrokes("enter");
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 1, 9), window, cx);
        v.find_references(window, cx)
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, TWO_REFERENCES);
        assert_eq!(v.choices, [at("lib.rs", 1, 7), at("main.rs", 1, 4)]);
    });
}

#[gpui::test]
fn escape_cancels_a_search_and_its_result_is_dropped(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("lib.rs", 0, 9));
    view.update_in(cx, |v, window, cx| v.find_references(window, cx));
    view.read_with(cx, |v, _| assert!(v.searching.is_some()));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert_eq!(v.searching, None);
        assert_eq!(v.status, "search for helper cancelled");
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.choices.is_empty(), "the cancelled search showed nothing");
        assert_eq!(v.status, "search for helper cancelled");
    });

    // A search started after a cancelled one shows its own result.
    view.update_in(cx, |v, window, cx| v.find_references(window, cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, TWO_REFERENCES);
        assert_eq!(v.choices.len(), 2);
    });
}

#[gpui::test]
fn the_places_last_listed_are_gone_through_without_the_list(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("lib.rs", 0, 9));
    let step = |cx: &mut VisualTestContext, forward| {
        let went = view.update_in(cx, |v, window, cx| v.step_result(forward, window, cx));
        cx.run_until_parked();
        let (at, said) = view.read_with(cx, |v, _| (v.location.clone(), v.status.clone()));
        (went, at, said)
    };
    let said = |n| format!("{n} of {TWO_REFERENCES}");
    assert!(!step(cx, true).0, "nothing was listed");

    // From the reference the cursor is on, around at the ends.
    cx.simulate_keystrokes("shift-f12");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    let main = (true, at("main.rs", 1, 4), said(2));
    assert_eq!(step(cx, true), main);
    assert_eq!(step(cx, true), (true, at("lib.rs", 0, 7), said(1)));
    assert_eq!(step(cx, false), main);
    // The cursor was moved onto the next one.
    step(cx, true);
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("main.rs", 0, 0), window, cx)
    });
    cx.simulate_keystrokes("down right right right right");
    assert_eq!(cursor(&view, cx), (1, 4));
    assert_eq!(step(cx, true).2, said(2));

    // With the list open it closes, going on from the one chosen there.
    view.update_in(cx, |v, window, cx| v.find_references(window, cx));
    cx.run_until_parked();
    view.update_in(cx, |v, window, cx| v.open_choice(0, window, cx));
    assert_eq!(step(cx, true), main);
    view.update_in(cx, |v, window, cx| {
        assert!(v.choices.is_empty());
        let editor = gpui::Focusable::focus_handle(&v.editor, cx);
        assert_eq!(window.focused(cx), Some(editor));
    });

    // A file that is gone is said, and gone past.
    std::fs::remove_file(dir.path().join("lib.rs")).unwrap();
    let (went, stays, gone) = step(cx, true);
    assert!(
        went && gone.starts_with(&format!("{}: ", said(1))),
        "{gone}"
    );
    assert_eq!(stays, at("main.rs", 1, 4));
    assert_eq!(step(cx, true), main);

    // The lines of a search, once one is gone to: not the files found by their names.
    std::fs::write(dir.path().join("main.txt"), "main\nmain\n").unwrap();
    cx.simulate_keystrokes(&format!("{}-shift-f", detente_gui::SECONDARY));
    cx.simulate_input("main");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    let (names, lines) = view.read_with(cx, |v, _| (v.name_matches, v.choices.len()));
    assert_eq!((names, lines), (2, 5));
    view.update_in(cx, |v, window, cx| v.pick(names + 1, window, cx));
    let (_, there, which) = step(cx, true);
    assert_eq!(which, "3 of 3 lines with main");
    assert_eq!(there, at("main.txt", 1, 0));
}

#[gpui::test]
fn places_kept_in_a_file_follow_its_edits(cx: &mut TestAppContext) {
    use gpui::AppContext as _;
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo.clone(), None, at("lib.rs", 0, 9));
    let step = |cx: &mut VisualTestContext| {
        view.update_in(cx, |v, window, cx| v.step_result(true, window, cx));
        cx.run_until_parked();
        (
            view.read_with(cx, |v, _| v.location.clone()),
            cursor(&view, cx),
        )
    };
    cx.simulate_keystrokes("shift-f12");
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    assert_eq!(step(cx), (at("main.rs", 1, 4), (1, 4)));

    // The results last listed, with two lines put above one.
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("main.rs", 0, 0), window, cx)
    });
    cx.simulate_input("//");
    cx.simulate_keystrokes("enter enter");
    let edited = "//\n\nfn main() {\n    helper();\n}\n";
    assert_eq!(text(&view, cx), edited);
    let other = cx.update(|window, cx| {
        cx.new(|cx| CodeView::new(repo, None, at("main.rs", 0, 0), window, cx))
    });
    assert_eq!(step(cx).0, at("lib.rs", 0, 7));
    assert_eq!(step(cx), (at("main.rs", 3, 4), (3, 4)));
    // Once, though another view of the file reads them from disk.
    cx.simulate_keystrokes("secondary-s");
    other.update_in(cx, |v, window, cx| assert!(v.check_disk(window, cx)));
    cx.run_until_parked();
    assert_eq!(text(&other, cx), edited);
    step(cx);
    assert_eq!(step(cx), (at("main.rs", 3, 4), (3, 4)));

    // So does the history: back to where this went from `main`, now in the third line.
    let go = |cx: &mut VisualTestContext, forward| {
        view.update_in(cx, |v, window, cx| match forward {
            true => v.go_forward(window, cx),
            false => v.go_back(window, cx),
        });
        cx.run_until_parked();
        cursor(&view, cx)
    };
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("main.rs", 2, 3), window, cx);
        v.navigate(at("main.rs", 0, 0), window, cx);
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(go(cx, false), (3, 3));
    assert_eq!(go(cx, false), (4, 4));
    assert_eq!(go(cx, true), (3, 3));
    // A place on a line deleted stays, on the line that is there now.
    view.update_in(cx, |v, window, cx| {
        let call = text_range(v, "    helper();\n", cx);
        v.editor.update(cx, |editor, cx| {
            editor.set_selected_range(call, cx);
            editor.replace("", window, cx);
        });
    });
    assert_eq!(go(cx, false), (4, 1), "the line of `}}`, to its end");
}

/// The bytes of `part` in the text `view` shows.
fn text_range(view: &CodeView, part: &str, cx: &gpui::App) -> std::ops::Range<usize> {
    let text = view.editor.read(cx).value();
    let start = text.find(part).unwrap();
    start..start + part.len()
}

#[gpui::test]
fn a_name_without_a_definition_says_so(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(
        dir.path().join("main.rs"),
        "fn main() {\n    nowhere();\n}\n",
    )
    .unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.searching, None);
        assert_eq!(v.status, "no definition of nowhere");
        assert_eq!(v.location, at("main.rs", 1, 6));
    });
}

/// The mouse on a name with the key for shortcuts held, as while saving by key, looks for its
/// definition without a word, and leaves another search alone.
#[gpui::test]
fn a_name_under_the_mouse_is_looked_up_quietly(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let text = "fn main() {\n    nowhere(helper());\n}\n";
    std::fs::write(dir.path().join("main.rs"), text).unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    let place = |cx: &mut VisualTestContext, name: &str| {
        view.read_with(cx, |v, cx| {
            let range = text_range(v, name, cx);
            let drawn = v.editor.read(cx).range_to_bounds(&range);
            drawn.unwrap().center()
        })
    };
    let held = cx.update(|_, cx| gpui::Modifiers::secondary_key(cx));
    let rest = std::time::Duration::from_millis(200);
    view.update(cx, |v, _| v.status = "saved".into());
    let searches = view.read_with(cx, |v, _| v.search_id);
    for name in ["nowhere", "fn", "helper"] {
        let at = place(cx, name);
        cx.simulate_mouse_move(at, None, held);
        cx.executor().advance_clock(rest);
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            assert_eq!(
                (v.status.as_str(), &v.searching),
                ("saved", &None),
                "{name}"
            );
            assert_eq!(v.search_id, searches, "{name}");
        });
    }

    // One found is gone to by a click, as is one clicked before it was.
    for _ in 0..2 {
        let on_name = place(cx, "helper");
        cx.simulate_click(on_name, held);
        cx.run_until_parked();
        view.read_with(cx, |v, _| assert_eq!(v.location, at("lib.rs", 0, 7)));
        view.update_in(cx, |v, window, cx| v.go_back(window, cx));
        cx.run_until_parked();
    }
    // Beside a name, on a keyword, or without the key, it only puts the cursor there.
    let on_name = place(cx, "helper");
    let beside = on_name + gpui::point(gpui::px(300.), gpui::px(0.));
    let keyword = place(cx, "fn");
    let none = gpui::Modifiers::none();
    for (at, held) in [(beside, held), (keyword, held), (on_name, none)] {
        cx.simulate_click(at, held);
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            assert_eq!(v.location.path, Path::new("main.rs"));
            assert_eq!(v.searching, None);
        });
    }
}

#[gpui::test]
fn escape_closes_the_picker(cx: &mut TestAppContext) {
    let (_dir, repo) = two_definitions();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert!(v.choices.is_empty());
        assert_eq!(v.location, at("main.rs", 1, 6));
        assert_eq!(v.status, "");
    });
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices.len(), 2, "editor has focus again")
    });
}

#[gpui::test]
fn open_choices_starts_with_the_picker(cx: &mut TestAppContext) {
    let (_dir, repo) = two_definitions();
    cx.update(detente_gui::init);
    let choices = vec![at("lib.rs", 0, 7), at("util.rs", 1, 3)];
    let opening = cx.update(|cx| code::open_choices(repo, None, choices.clone(), cx));
    let (handle, view) = cx.foreground_executor().block_test(opening).unwrap();
    let cx = VisualTestContext::from_window(handle, cx).into_mut();
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 7));
        assert_eq!(v.choices, choices);
    });
    cx.simulate_keystrokes("down enter");
    view.read_with(cx, |v, _| assert_eq!(v.location, at("util.rs", 1, 3)));
}

#[gpui::test]
fn references_open_in_the_picker(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("lib.rs", 0, 9));
    view.read_with(cx, |v, cx| {
        assert_eq!(v.word_at_cursor(cx).as_deref(), Some("helper"))
    });
    cx.simulate_keystrokes("shift-f12");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices, vec![at("lib.rs", 0, 7), at("main.rs", 1, 4)]);
        assert_eq!(v.previews, ["pub fn helper() {}", "helper();"]);
        // The preview shows the lines around the highlighted one, numbered from 1.
        assert_eq!(v.choice_lines(), [(1, "pub fn helper() {}")]);
        assert_eq!(v.status, TWO_REFERENCES);
    });
    cx.simulate_keystrokes("down");
    view.read_with(cx, |v, _| {
        let lines = [(1, "fn main() {"), (2, "    helper();"), (3, "}")];
        assert_eq!(v.choice_lines(), lines);
    });
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert_eq!(v.location, at("main.rs", 1, 4)));
}

#[gpui::test]
fn typing_indents_as_the_file_is_indented(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let files = [
        ("a.go", "func a() {\n\tb()\n}\n", "\t"),
        ("two.js", "a {\n  b\n}\n", "  "),
        ("four.js", "a {\n    b\n}\n", "    "),
        ("new.go", "package a\n", "\t"),
    ];
    for (name, text, _) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    for (name, before, unit) in files {
        view.update_in(cx, |v, window, cx| {
            v.navigate(at(name, 0, 0), window, cx);
            let focus = gpui::Focusable::focus_handle(&v.editor, cx);
            window.focus(&focus, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("tab");
        assert_eq!(text(&view, cx), format!("{unit}{before}"), "{name}");
    }
}

#[gpui::test]
fn the_places_of_the_name_at_the_cursor_are_filled(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let code = "fn add(left: u8) {\n    left + left_over;\n    // left\n}\n";
    std::fs::write(dir.path().join("a.rs"), code).unwrap();
    let (view, cx) = open(cx, repo, None, at("a.rs", 0, 7));
    let filled = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        (cx.executor()).advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        view.read_with(cx, |v, cx| v.occurrences(cx))
    };
    let go = |cx: &mut VisualTestContext, path: &str, line, column| {
        view.update_in(cx, |v, window, cx| {
            v.navigate(at(path, line, column), window, cx);
            let focus = gpui::Focusable::focus_handle(&v.editor, cx);
            window.focus(&focus, cx);
        });
    };
    assert_eq!(filled(cx), [7..11, 23..27, 48..52], "whole words");
    go(cx, "a.rs", 1, 13);
    assert!(filled(cx).is_empty(), "the only one");
    go(cx, "a.rs", 0, 1);
    assert!(filled(cx).is_empty(), "a keyword");
    // An edit moves them and adds the one typed.
    go(cx, "a.rs", 0, 0);
    cx.simulate_input("left ");
    go(cx, "a.rs", 0, 1);
    assert_eq!(filled(cx), [0..4, 12..16, 28..32, 53..57]);
    // Another file's are its own.
    go(cx, "main.rs", 1, 5);
    assert!(filled(cx).is_empty());
}

#[gpui::test]
fn tabs_are_as_wide_as_the_setting_has_them(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("a.go"), "func a() {\n\tb()\n}\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("a.go", 0, 0));
    let set = |cx: &mut VisualTestContext, width: u8| {
        cx.update(|_, cx| {
            let mut settings = detente_gui::settings::settings(cx);
            settings.tab_width = width;
            detente_gui::settings::set(settings, cx);
        });
        cx.run_until_parked();
    };
    let tabs =
        |cx: &mut VisualTestContext| view.read_with(cx, |v, _| (v.tabs.hard_tabs, v.tabs.tab_size));
    assert_eq!(tabs(cx), (true, 4));
    set(cx, 8);
    assert_eq!(tabs(cx), (true, 8), "the open file's too");
}

#[gpui::test]
fn long_lines_leave_the_picker_s_preview_its_room(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let line = format!("\thelper(); // {}\n", "long ".repeat(200));
    std::fs::write(dir.path().join("long.rs"), line.repeat(3)).unwrap();
    git(dir.path(), &["add", "long.rs"]);
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    cx.simulate_keystrokes("shift-f12");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices.len(), 5);
        assert!(
            v.previews
                .iter()
                .any(|line| line.starts_with("helper(); // long"))
        );
    });
    let picker = cx.debug_bounds("picker").expect("the picker");
    let preview = cx.debug_bounds("picker-preview").expect("the preview");
    assert!((preview.size.width - picker.size.width / 2.).abs() < gpui::px(2.));
    assert!(preview.right() <= picker.right(), "{preview:?} {picker:?}");
}

#[gpui::test]
fn a_long_picker_scrolls_inside_its_box(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("many.rs"), "helper();\n".repeat(600)).unwrap();
    git(dir.path(), &["add", "many.rs"]);
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    let key: &'static str = format!("{}-shift-f", detente_gui::SECONDARY).leak();
    cx.simulate_keystrokes(key);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices.len(), 500);
        assert_eq!(v.choices_title, "500+ lines in 3 files");
    });
    let body = cx.debug_bounds("code-body").expect("the editor");
    let picker = cx.debug_bounds("picker").expect("the picker");
    let list = cx.debug_bounds("picker-list").expect("the list");
    assert!(picker.size.height < body.size.height);
    assert!(
        list.bottom() <= picker.bottom(),
        "{body:?} {picker:?} {list:?}"
    );
}

/// Whether the picker draws choice `ix` within its list.
fn in_view(ix: usize, cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    let row: &'static str = format!("choice-{ix}").leak();
    let list = cx.debug_bounds("picker-list").expect("the list");
    let shown = |row: gpui::Bounds<gpui::Pixels>| {
        row.top() >= list.top() - gpui::px(1.) && row.bottom() <= list.bottom() + gpui::px(1.)
    };
    cx.debug_bounds(row).is_some_and(shown)
}

#[gpui::test]
fn the_highlighted_choice_stays_in_view(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("many.rs"), "helper();\n".repeat(3000)).unwrap();
    git(dir.path(), &["add", "many.rs"]);
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    cx.simulate_keystrokes("shift-f12");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices.len(), 3002);
        assert_eq!(v.previews.len(), 3002);
    });
    assert!(in_view(0, cx));
    assert!(!in_view(100, cx));
    assert!(cx.debug_bounds("choice-100").is_none(), "drawn out of view");
    view.update(cx, |v, cx| v.move_choice(100, cx));
    assert!(in_view(100, cx));
    // Around the end, and back to the start with the heading over the first.
    view.update(cx, |v, cx| v.move_choice(-101, cx));
    view.read_with(cx, |v, _| assert_eq!(v.chosen, 3001));
    assert!(in_view(3001, cx));
    view.update(cx, |v, cx| v.move_choice(1, cx));
    assert!(in_view(0, cx));
    let list = cx.debug_bounds("picker-list").expect("the list");
    let first = cx.debug_bounds("choice-0").expect("the first");
    assert!(
        first.top() > list.top() + first.size.height / 2.,
        "its heading shows"
    );
}

#[gpui::test]
fn the_outline_opens_with_the_cursor_s_declaration_in_view(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let code: String = (0..200).map(|n| format!("fn f{n}() {{}}\n")).collect();
    std::fs::write(dir.path().join("many.rs"), code).unwrap();
    let (view, cx) = open(cx, repo, None, at("many.rs", 150, 3));
    let key: &'static str = format!("{}-shift-o", detente_gui::SECONDARY).leak();
    cx.simulate_keystrokes(key);
    view.read_with(cx, |v, _| {
        assert_eq!((v.choices.len(), v.chosen), (200, 150));
    });
    assert!(
        in_view(150, cx) && in_view(153, cx) && in_view(147, cx),
        "in the middle"
    );
    cx.simulate_input("f7");
    assert!(in_view(0, cx), "from the top again");
}

#[gpui::test]
fn what_a_search_finds_late_does_not_replace_another_list(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    let press = |cx: &mut VisualTestContext, key: &str| {
        cx.simulate_keystrokes(&format!("{}-{key}", detente_gui::SECONDARY));
    };
    let settle = |cx: &mut VisualTestContext| {
        (cx.executor()).advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
    };
    press(cx, "t");
    press(cx, "shift-o");
    settle(cx);
    view.read_with(cx, |v, _| {
        assert!(v.finding && v.outlining && !v.symboling);
        assert_eq!(v.choices_title, "Outline: 1 declaration");
        assert_eq!(v.searching, None);
    });

    // References after a search are not drawn as its results are.
    press(cx, "t");
    settle(cx);
    view.update_in(cx, |v, window, cx| {
        let places = vec![at("lib.rs", 0, 7), at("main.rs", 1, 4)];
        v.choose(places, "references", window, cx);
        assert!(!v.finding && !v.symboling && !v.outlining);
    });
}

#[gpui::test]
fn many_files_named_leave_the_lines_in_view(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    for n in 10..30 {
        std::fs::write(dir.path().join(format!("helper_{n}.md")), "").unwrap();
    }
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    let key: &'static str = format!("{}-shift-f", detente_gui::SECONDARY).leak();
    cx.simulate_keystrokes(key);
    (cx.executor()).advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!((v.name_matches, v.names_left()), (8, 12));
        assert_eq!(v.choices_title, "20 files named, 2 lines in 2 files");
        // The shown file's first.
        assert_eq!(v.choices[8], at("main.rs", 1, 4));
        assert_eq!(v.previews[9], "pub fn helper() {}");
    });
    view.update(cx, |v, cx| v.move_choice(8, cx));
    let all = cx.debug_bounds("all-names").expect("the button");
    cx.simulate_click(all.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!((v.name_matches, v.names_left()), (20, 0));
        assert_eq!(v.choices.len(), 22);
        assert_eq!(v.choices[v.chosen], at("main.rs", 1, 4), "the same one");
        assert_eq!(v.previews[v.chosen], "helper();");
    });
    assert!(cx.debug_bounds("all-names").is_none());
}

#[gpui::test]
fn find_everywhere_lists_files_and_lines_as_typed(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("helper_notes.md"), "see helper\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    let settle = |cx: &mut VisualTestContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
    };
    let key: &'static str = format!("{}-shift-f", detente_gui::SECONDARY).leak();
    // In the editor, the key wins over the editor's replace on macOS, which moves to cmd-alt-f.
    fn action_in_editor(keys: &'static str, cx: &mut VisualTestContext) -> Option<&'static str> {
        let keys = [gpui::Keystroke::parse(keys).unwrap()];
        cx.update(move |_, cx| {
            let stack: Vec<gpui::KeyContext> = ["Workspace", "Code", "Input"]
                .iter()
                .map(|context| gpui::KeyContext::parse(context).unwrap())
                .collect();
            let keymap = cx.key_bindings();
            let (bindings, _) = keymap.borrow().bindings_for_input(&keys, &stack);
            bindings.first().map(|b| b.action().name())
        })
    }
    assert_eq!(action_in_editor(key, cx), Some("detente::FindEverywhere"));
    let replace = if cfg!(target_os = "macos") {
        "cmd-alt-f"
    } else {
        "ctrl-h"
    };
    assert_eq!(action_in_editor(replace, cx), Some("input::Replace"));

    // It starts with the word at the cursor: files whose path matches, then lines. It opens
    // over the editor, which stays where it was.
    let body = cx.debug_bounds("code-body").expect("the editor");
    cx.simulate_keystrokes(key);
    settle(cx);
    assert_eq!(cx.debug_bounds("code-body"), Some(body));
    let picker = cx.debug_bounds("picker").expect("the picker");
    assert_eq!(picker.top(), body.top());
    view.read_with(cx, |v, cx| {
        assert!(v.finding);
        assert_eq!(v.find_box.read(cx).value().as_ref(), "helper");
        assert_eq!(v.name_matches, 1);
        assert_eq!(
            v.choices,
            [
                at("helper_notes.md", 0, 0),
                at("main.rs", 1, 4),
                at("helper_notes.md", 0, 4),
                at("lib.rs", 0, 7)
            ]
        );
        assert_eq!(v.choices_title, "1 file named, 3 lines in 3 files");
    });

    // Typing replaces the query; up and down choose, enter goes there and closes it.
    cx.simulate_input("main");
    settle(cx);
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices, [at("main.rs", 0, 0), at("main.rs", 0, 3)]);
        assert_eq!(v.name_matches, 1);
        assert_eq!(v.chosen, 0);
    });
    cx.simulate_keystrokes("down");
    view.read_with(cx, |v, _| assert_eq!(v.chosen, 1));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(!v.finding && v.choices.is_empty());
        assert_eq!(v.location, at("main.rs", 0, 3));
    });

    // Opened again, it starts with the last search; nothing typed lists nothing; escape closes
    // it without moving.
    cx.simulate_keystrokes(key);
    view.read_with(cx, |v, cx| {
        assert_eq!(v.find_box.read(cx).value().as_ref(), "main")
    });
    cx.simulate_keystrokes("backspace");
    settle(cx);
    view.read_with(cx, |v, _| {
        assert!(v.finding && v.choices.is_empty());
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert!(!v.finding);
        assert_eq!(v.location, at("main.rs", 0, 3));
    });

    // Selected text comes first.
    cx.simulate_keystrokes("shift-end");
    cx.simulate_keystrokes(key);
    view.read_with(cx, |v, cx| {
        assert_eq!(v.find_box.read(cx).value().as_ref(), "main() {")
    });

    // Enter before the search of what was typed ends opens its first result, not one of the
    // search before.
    settle(cx);
    cx.simulate_input("helper");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert!(v.finding, "waiting for the search"));
    settle(cx);
    view.read_with(cx, |v, _| {
        assert!(!v.finding);
        assert_eq!(v.location, at("helper_notes.md", 0, 0));
    });
}

#[gpui::test]
fn find_everywhere_looks_in_the_files_named(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let d = dir.path();
    std::fs::create_dir(d.join("docs")).unwrap();
    std::fs::write(d.join("docs/helper.md"), "a helper\n").unwrap();
    git(d, &["add", "."]);
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    let settle = |cx: &mut VisualTestContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
    };
    let found = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.choices.clone());
    let key = format!("{}-shift-f", detente_gui::SECONDARY);
    cx.simulate_keystrokes(&key);
    settle(cx);
    assert_eq!(found(cx).len(), 4);

    // Tab goes to the box of the files, which are searched again as they are named.
    cx.simulate_keystrokes("tab");
    cx.simulate_input("docs");
    settle(cx);
    let in_docs = [at("docs/helper.md", 0, 0), at("docs/helper.md", 0, 2)];
    assert_eq!(found(cx), in_docs);
    cx.simulate_input(", *.rs, !main.rs");
    settle(cx);
    let [name, line] = in_docs;
    assert_eq!(found(cx), [name, line, at("lib.rs", 0, 7)]);
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(!v.finding);
        assert_eq!(v.location, at("lib.rs", 0, 7));
    });

    // The next search is of every file again.
    cx.simulate_keystrokes(&key);
    settle(cx);
    assert_eq!(found(cx).len(), 4);
    cx.debug_bounds("picker-within").expect("the files' box");
    cx.simulate_keystrokes("escape");
    let outline = format!("{}-shift-o", detente_gui::SECONDARY);
    cx.simulate_keystrokes(&outline);
    assert!(cx.debug_bounds("picker-within").is_none(), "one file's");
}

#[gpui::test]
fn find_everywhere_matches_as_chosen(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let d = dir.path();
    std::fs::write(d.join("notes.md"), "Helper 12\nhelpers 3\n").unwrap();
    git(d, &["add", "."]);
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    let found = |keys: &str, typed: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.simulate_input(typed);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            (v.choices.iter())
                .map(|at| format!("{}:{}", at.path.display(), at.line + 1))
                .collect::<Vec<_>>()
        })
    };
    let find = format!("{}-shift-f", detente_gui::SECONDARY);
    let (case, word, regex) = match detente_gui::SECONDARY {
        "cmd" => ("cmd-alt-c", "cmd-alt-w", "cmd-alt-r"),
        _ => ("alt-c", "alt-w", "alt-r"),
    };
    let all = ["main.rs:2", "lib.rs:1", "notes.md:1", "notes.md:2"];
    assert_eq!(found(&find, "", cx), all);
    assert_eq!(found(case, "", cx), ["main.rs:2", "lib.rs:1", "notes.md:2"]);
    assert_eq!(found(word, "", cx), ["main.rs:2", "lib.rs:1"]);
    assert_eq!(found(case, "", cx), ["main.rs:2", "lib.rs:1", "notes.md:1"]);
    cx.simulate_keystrokes(word);

    // An expression, of paths too; what it matches is filled.
    let typed = "helpers? \\d+$";
    assert_eq!(found("", typed, cx), Vec::<String>::new());
    assert_eq!(found(regex, "", cx), ["notes.md:1", "notes.md:2"]);
    view.read_with(cx, |v, _| {
        assert_eq!(v.picker_fills("helpers 3"), vec![0..9]);
    });
    cx.simulate_keystrokes("secondary-a");
    assert_eq!(found("", "^(lib|main)\\.", cx), ["lib.rs:1", "main.rs:1"]);
    cx.simulate_keystrokes("secondary-a");
    assert_eq!(found("", "(lib", cx), Vec::<String>::new());
    view.read_with(cx, |v, _| assert_eq!(v.choices_title, "Nothing searched"));

    // The last search starts the next one as it was; the word at the cursor would not.
    cx.simulate_keystrokes("secondary-a");
    found("", "helpers? \\d", cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(found(&find, "", cx), ["notes.md:1", "notes.md:2"]);
    view.read_with(cx, |v, _| assert!(v.matching.regex));
    // Selected text is not an expression.
    cx.simulate_keystrokes("escape shift-end");
    found(&find, "", cx);
    view.read_with(cx, |v, _| assert!(!v.matching.regex));
}

#[gpui::test]
fn the_outline_lists_declarations_filtered_as_typed(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(
        dir.path().join("shapes.rs"),
        "struct Shape;\n\nimpl Shape {\n    fn area(&self) {}\n\n    fn perimeter(&self) {}\n}\n",
    )
    .unwrap();
    let (view, cx) = open(cx, repo, None, at("shapes.rs", 5, 4));
    let key = format!("{}-shift-o", detente_gui::SECONDARY);
    let picker = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            (v.choices_title.clone(), v.previews.clone(), v.chosen)
        })
    };

    // It opens at the declaration the cursor is in, each indented by depth.
    cx.simulate_keystrokes(&key);
    assert_eq!(
        picker(cx),
        (
            "Outline: 4 declarations".into(),
            vec![
                "struct Shape".into(),
                "impl Shape".into(),
                "  fn area".into(),
                "  fn perimeter".into()
            ],
            3
        )
    );

    // Typing filters by the name's letters in order; enter goes there.
    cx.simulate_input("re");
    assert_eq!(
        picker(cx),
        (
            "Outline: 2 of 4 declarations".into(),
            vec!["  fn area".into(), "  fn perimeter".into()],
            0
        )
    );
    cx.simulate_input("a");
    assert_eq!(picker(cx).1, ["  fn area"]);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(!v.finding && !v.outlining && v.choices.is_empty());
        assert_eq!(v.location, at("shapes.rs", 3, 7));
    });
}

#[gpui::test]
fn a_markdown_file_is_outlined_by_its_headings(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let text = "# App\n\n## Install\n\n```sh\n# not one\n```\n\n## Use\ntype this\n";
    std::fs::write(dir.path().join("notes.md"), text).unwrap();
    let (view, cx) = open(cx, repo, None, at("notes.md", 5, 0));
    let around = view.read_with(cx, |v, cx| {
        let around = v.declarations_around(cx);
        around.iter().map(|s| s.name.clone()).collect::<Vec<_>>()
    });
    assert_eq!(around, ["App", "Install"]);
    cx.simulate_keystrokes(&format!("{}-shift-o", detente_gui::SECONDARY));
    view.read_with(cx, |v, _| {
        assert_eq!(v.choices_title, "Outline: 3 sections");
        assert_eq!(v.previews, ["# App", "  ## Install", "  ## Use"]);
        assert_eq!(v.chosen, 1);
    });
    cx.simulate_input("use");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.location, at("notes.md", 8, 0)));
}

#[gpui::test]
fn go_to_symbol_lists_the_repository_s_declarations_by_name(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let d = dir.path();
    let helpers = "fn helperz() {}\nfn helper_long_name() {}\n";
    std::fs::write(d.join("helpers.rs"), helpers).unwrap();
    std::fs::write(d.join("other.rs"), "fn helper_x() {}\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "two"]);
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    let settle = |cx: &mut VisualTestContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
    };

    // No language server runs: found by name, the exact name first, then the shorter ones.
    cx.simulate_keystrokes(&format!("{}-t", detente_gui::SECONDARY));
    settle(cx);
    view.read_with(cx, |v, cx| {
        assert!(v.finding && v.symboling);
        assert_eq!(v.find_box.read(cx).value().as_ref(), "helper");
        assert_eq!(v.choices_title, "Symbols: 4 by name (no language server)");
        assert_eq!(
            v.previews,
            [
                "fn helper",
                "fn helperz",
                "fn helper_x",
                "fn helper_long_name"
            ]
        );
        assert_eq!(
            v.choices,
            [
                at("lib.rs", 0, 7),
                at("helpers.rs", 0, 3),
                at("other.rs", 0, 3),
                at("helpers.rs", 1, 3)
            ]
        );
    });

    // Typing narrows it; enter goes there and closes it.
    cx.simulate_input("helper_x");
    settle(cx);
    view.read_with(cx, |v, _| assert_eq!(v.previews, ["fn helper_x"]));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(!v.finding && !v.symboling && v.choices.is_empty());
        assert_eq!(v.location, at("other.rs", 0, 3));
    });

    // Find everywhere afterwards searches files and lines again.
    cx.simulate_keystrokes(&format!("{}-shift-f", detente_gui::SECONDARY));
    view.read_with(cx, |v, _| assert!(v.finding && !v.symboling));
}

#[gpui::test]
fn references_need_an_identifier(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("lib.rs", 0, 16));
    cx.simulate_keystrokes("shift-f12");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.choices.is_empty());
        assert_eq!(v.status, "no identifier at the cursor");
    });
}

#[gpui::test]
fn not_an_identifier_goes_nowhere(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 0));
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("main.rs", 1, 0));
        assert!(v.back.is_empty());
    });
}

#[gpui::test]
fn revisions_read_from_git_objects(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("lib.rs"), "// moved\n").unwrap();
    std::fs::write(dir.path().join("util.rs"), "pub fn helper() {}\n").unwrap();
    let (view, cx) = open(cx, repo, Some("HEAD"), at("main.rs", 1, 6));
    cx.dispatch_action(GoToDefinition);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 7), "HEAD's definition");
    });
    assert_eq!(text(&view, cx), "pub fn helper() {}\n");
    assert_eq!(cx.window_title().as_deref(), Some("detente: lib.rs @ HEAD"));
}

#[gpui::test]
fn work_tree_edits_are_saved(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    view.read_with(cx, |v, cx| assert!(!v.modified(cx)));
    cx.simulate_input("x");
    assert_eq!(text(&view, cx), "xfn main() {\n    helper();\n}\n");
    view.read_with(cx, |v, cx| assert!(v.modified(cx)));

    cx.simulate_keystrokes(&format!("{}-s", detente_gui::SECONDARY));
    let disk = std::fs::read_to_string(dir.path().join("main.rs")).unwrap();
    assert_eq!(disk, "xfn main() {\n    helper();\n}\n");
    view.read_with(cx, |v, cx| {
        assert!(!v.modified(cx));
        assert_eq!(v.status, "saved main.rs");
    });
}

#[gpui::test]
fn a_file_is_read_again_only_when_its_size_or_time_changed(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    let file = dir.path().join("main.rs");
    let now = std::time::SystemTime::now();
    let write = |text: &str, ago: u64| {
        std::fs::write(&file, text).unwrap();
        let at = now - std::time::Duration::from_secs(ago);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(at)
            .unwrap();
    };
    let check = |cx: &mut VisualTestContext| view.update_in(cx, |v, w, cx| v.check_disk(w, cx));

    // A change settled long ago is read once.
    write("fn one() {}\n", 3600);
    assert!(check(cx));
    // The same size and time: not read, so a change hidden that way is not seen.
    write("fn two() {}\n", 3600);
    assert!(!check(cx));
    assert_eq!(text(&view, cx), "fn one() {}\n");
    // A new time is.
    write("fn two() {}\n", 0);
    assert!(check(cx));
    assert_eq!(text(&view, cx), "fn two() {}\n");
}

#[gpui::test]
fn an_opened_file_is_not_read_again_by_the_first_disk_check(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let file = dir.path().join("main.rs");
    let settled = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let touch = || {
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(settled)
            .unwrap();
    };
    touch();
    let shown = std::fs::read_to_string(&file).unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));

    // The same size and time as when it was opened: the check does not read it.
    std::fs::write(&file, shown.replace("main", "mian")).unwrap();
    touch();
    assert!(!view.update_in(cx, |v, w, cx| v.check_disk(w, cx)));
    assert_eq!(text(&view, cx), shown);
}

#[gpui::test]
fn a_file_changed_on_disk_is_reloaded_unless_it_has_unsaved_edits(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    let file = dir.path().join("main.rs");

    // The poll picks it up by itself, with the cursor where it was, leaving the focus where
    // it is.
    let elsewhere = cx.update(|window, cx| {
        let handle = cx.focus_handle();
        window.focus(&handle, cx);
        handle
    });
    std::fs::write(&file, "// new\nfn main() {\n    helper();\n}\n").unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "// new\nfn main() {\n    helper();\n}\n");
    view.read_with(cx, |v, cx| {
        assert!(!v.modified(cx));
        assert_eq!(v.status, "changed on disk; reloaded");
        assert_eq!(
            v.editor.read(cx).cursor_position().line,
            1,
            "the cursor stays on its line"
        );
    });
    cx.update(|window, cx| {
        let editor = gpui::Focusable::focus_handle(view.read(cx).editor.read(cx), cx);
        assert!(
            !editor.is_focused(window),
            "the editor did not take the focus"
        );
        assert!(elsewhere.is_focused(window));
        window.focus(&editor, cx);
    });

    // Unsaved edits are kept, and the change is said once.
    cx.simulate_input("x");
    let edited = text(&view, cx);
    std::fs::write(&file, "theirs\n").unwrap();
    view.update_in(cx, |v, window, cx| assert!(!v.check_disk(window, cx)));
    assert_eq!(text(&view, cx), edited);
    view.update_in(cx, |v, window, cx| {
        assert_eq!(v.status, "changed on disk; your unsaved edits are kept");
        v.status.clear();
        assert!(!v.check_disk(window, cx));
        assert_eq!(v.status, "", "not said again");
    });

    // Saving still asks before overwriting it.
    cx.simulate_keystrokes(&format!("{}-s", detente_gui::SECONDARY));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs\n");
}

#[gpui::test]
fn a_bar_stays_while_unsaved_edits_and_the_file_on_disk_differ(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    let file = dir.path().join("main.rs");
    let was = text(&view, cx);
    let check = |cx: &mut VisualTestContext| {
        view.update_in(cx, |v, window, cx| v.check_disk(window, cx));
        cx.run_until_parked();
    };
    let click = |cx: &mut VisualTestContext, button: &'static str| {
        let at = cx.debug_bounds(button).expect(button).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    let shown = |cx: &mut VisualTestContext| cx.debug_bounds("changed-on-disk").is_some();

    // Merge puts the line added on disk into the edited text, as edits still to save.
    cx.simulate_input("x");
    check(cx);
    assert!(!shown(cx));
    let disk = format!("{was}// theirs\n");
    std::fs::write(&file, &disk).unwrap();
    check(cx);
    assert!(shown(cx));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(60));
    cx.run_until_parked();
    assert!(shown(cx), "it does not leave by itself");
    click(cx, "disk-merge");
    let merged = format!("x{disk}");
    assert_eq!(text(&view, cx), merged);
    assert!(!shown(cx));
    view.read_with(cx, |v, cx| assert!(v.modified(cx)));
    let save = format!("{}-s", detente_gui::SECONDARY);
    cx.simulate_keystrokes(&save);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), merged);

    // Where both changed one line nothing is merged, and Merge goes until more is typed.
    cx.simulate_input("y");
    std::fs::write(&file, merged.replacen('x', "z", 1)).unwrap();
    check(cx);
    let edited = text(&view, cx);
    click(cx, "disk-merge");
    assert_eq!(text(&view, cx), edited);
    assert!(shown(cx) && cx.debug_bounds("disk-merge").is_none());
    cx.simulate_input("y");
    cx.run_until_parked();
    assert!(cx.debug_bounds("disk-merge").is_some());
    let edited = text(&view, cx);

    // Keep Mine writes over it.
    click(cx, "disk-keep");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
    assert!(!shown(cx));

    // Reload asks, and drops the edits.
    cx.simulate_input("w");
    std::fs::write(&file, "theirs\n").unwrap();
    check(cx);
    let edited = text(&view, cx);
    click(cx, "disk-reload");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), edited);
    click(cx, "disk-reload");
    cx.simulate_prompt_answer("Reload");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "theirs\n");
    assert!(!shown(cx));
}

#[gpui::test]
fn a_refused_save_shows_the_bar_and_undone_edits_give_way_to_the_disk(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    let file = dir.path().join("main.rs");
    let was = text(&view, cx);
    cx.simulate_input("x");
    std::fs::write(&file, "theirs\n").unwrap();
    // As long ago as a file read before has settled.
    let settled = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let touched = std::fs::File::options().write(true).open(&file).unwrap();
    touched.set_modified(settled).unwrap();
    cx.simulate_keystrokes(&format!("{}-s", detente_gui::SECONDARY));
    cx.run_until_parked();
    assert!(cx.debug_bounds("changed-on-disk").is_some());

    view.update_in(cx, |v, window, cx| {
        assert!(!v.check_disk(window, cx));
        (v.editor).update(cx, |editor, cx| editor.set_value(was, window, cx));
        assert!(!v.modified(cx));
        assert!(v.check_disk(window, cx));
    });
    assert_eq!(text(&view, cx), "theirs\n");
    // The bar was of the other file, not of this one.
    cx.simulate_input("y");
    std::fs::write(&file, "theirs again\n").unwrap();
    view.update_in(cx, |v, window, cx| {
        v.check_disk(window, cx);
        v.navigate(at("lib.rs", 0, 0), window, cx);
    });
    cx.simulate_input("z");
    cx.run_until_parked();
    assert!(cx.debug_bounds("changed-on-disk").is_none());
}

#[gpui::test]
fn a_file_deleted_while_open_says_so_and_saving_writes_it_again(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let file = sub.join("gone.rs");
    std::fs::write(&file, "one\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("sub/gone.rs", 0, 0));
    let save = format!("{}-s", detente_gui::SECONDARY);
    let check =
        |cx: &mut VisualTestContext| view.update_in(cx, |v, window, cx| v.check_disk(window, cx));
    let shown =
        |cx: &mut VisualTestContext| view.read_with(cx, |v, _| (v.gone(), v.status.clone()));

    // Its directory goes too, and saving makes both again.
    std::fs::remove_dir_all(&sub).unwrap();
    assert!(!check(cx));
    assert_eq!(
        shown(cx),
        (true, "deleted on disk; saving writes it again".into())
    );
    assert_eq!(text(&view, cx), "one\n");
    view.update_in(cx, |v, _, _| v.status.clear());
    assert!(!check(cx));
    assert_eq!(shown(cx), (true, String::new()), "not said again");
    cx.simulate_keystrokes(&save);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n");
    assert!(!shown(cx).0);

    // Deleted, then written by someone else: the new text is read.
    std::fs::remove_file(&file).unwrap();
    check(cx);
    assert!(shown(cx).0);
    std::fs::write(&file, "other\n").unwrap();
    assert!(check(cx));
    assert_eq!(text(&view, cx), "other\n");
    assert_eq!(shown(cx), (false, "changed on disk; reloaded".into()));

    // Back as it was, nothing is said about it.
    std::fs::remove_file(&file).unwrap();
    check(cx);
    std::fs::write(&file, "other\n").unwrap();
    check(cx);
    assert_eq!(shown(cx), (false, String::new()));
}

#[gpui::test]
fn the_text_of_a_deleted_file_is_kept_like_unsaved_edits(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    let file = dir.path().join("main.rs");
    let was = text(&view, cx);
    let check = |cx: &mut VisualTestContext| {
        view.update_in(cx, |v, window, cx| v.check_disk(window, cx));
        view.read_with(cx, |v, cx| (v.gone(), v.has_unsaved(cx)))
    };
    let go = |to: Location, cx: &mut VisualTestContext| {
        view.update_in(cx, |v, window, cx| v.navigate(to, window, cx))
    };
    std::fs::remove_file(&file).unwrap();
    assert_eq!(check(cx), (true, true));

    // Going to another file and back.
    go(at("lib.rs", 0, 0), cx);
    assert_eq!(check(cx), (false, true));
    go(at("main.rs", 0, 0), cx);
    assert_eq!(text(&view, cx), was);
    view.read_with(cx, |v, _| {
        assert!(v.gone());
        assert_eq!(v.status, "deleted on disk; saving writes it again");
    });

    // Closing asks, and Save writes it, also from another file.
    go(at("lib.rs", 0, 0), cx);
    assert!(!cx.simulate_close(), "held back");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    view.update_in(cx, |v, window, cx| v.save_all(window, cx).unwrap());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), was);
    assert_eq!(check(cx), (false, false));

    // Written by someone else while another file is shown: nothing is kept.
    go(at("main.rs", 0, 0), cx);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(check(cx), (true, true));
    go(at("lib.rs", 0, 0), cx);
    std::fs::write(&file, "other\n").unwrap();
    assert_eq!(check(cx), (false, false));
    go(at("main.rs", 0, 0), cx);
    assert_eq!(text(&view, cx), "other\n");
}

#[gpui::test]
fn saving_over_a_change_on_disk_takes_a_second_save(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    let file = dir.path().join("main.rs");
    let save = format!("{}-s", detente_gui::SECONDARY);
    cx.simulate_input("x");
    std::fs::write(&file, "theirs\n").unwrap();

    // Leaving and returning must not forget what the edit was made to.
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 0, 0), window, cx);
        assert!(v.has_unsaved(cx), "main.rs is still unsaved");
        v.go_back(window, cx);
    });
    cx.simulate_keystrokes(&save);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs\n");
    view.read_with(cx, |v, cx| {
        assert!(v.modified(cx));
        assert_eq!(v.status, "changed on disk; save again to overwrite it");
    });

    // A further change is asked about again.
    std::fs::write(&file, "theirs again\n").unwrap();
    cx.simulate_keystrokes(&save);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs again\n");
    cx.simulate_keystrokes(&save);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text(&view, cx));
    view.read_with(cx, |v, cx| assert!(!v.has_unsaved(cx)));
}

#[gpui::test]
fn closing_a_window_with_unsaved_edits_asks_first(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    cx.simulate_input("x");
    assert!(!cx.simulate_close(), "held back");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    view.read_with(cx, |v, cx| {
        assert!(v.modified(cx), "still open, still edited")
    });
    assert_eq!(cx.update(|_, cx| cx.windows().len()), 1);

    assert!(!cx.simulate_close());
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.windows().len()), 0, "the window is gone");
}

#[gpui::test]
fn quitting_with_unsaved_edits_asks_first(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    cx.simulate_input("x");
    cx.update(|_, cx| detente_gui::guard::quit(cx));
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    view.read_with(cx, |v, cx| assert!(v.modified(cx), "not quit"));
    assert_eq!(cx.update(|_, cx| cx.windows().len()), 1);
}

#[gpui::test]
fn quitting_asks_about_each_window_with_unsaved_edits(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (_view, first) = open(cx, repo.clone(), None, at("main.rs", 0, 0));
    first.simulate_input("x");
    let (_view, second) = open(cx, repo, None, at("lib.rs", 0, 0));
    second.simulate_input("y");
    second.update(|_, cx| detente_gui::guard::quit(cx));
    second.run_until_parked();
    assert!(second.has_pending_prompt());
    second.simulate_prompt_answer("Discard");
    second.run_until_parked();
    assert!(second.has_pending_prompt(), "then the other window");
    second.simulate_prompt_answer("Cancel");
    second.run_until_parked();
    assert_eq!(second.update(|_, cx| cx.windows().len()), 2, "not quit");
}

#[gpui::test]
fn closing_a_saved_window_does_not_ask(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (_view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    cx.simulate_input("x");
    cx.simulate_keystrokes(&format!("{}-s", detente_gui::SECONDARY));
    assert!(cx.simulate_close());
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn unsaved_edits_survive_navigation(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    cx.simulate_input("x");
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 0, 7), window, cx)
    });
    assert_eq!(text(&view, cx), "pub fn helper() {}\n");
    view.read_with(cx, |v, cx| {
        assert!(!v.modified(cx));
        assert!(v.unsaved.contains_key(Path::new("main.rs")));
    });

    cx.simulate_keystrokes(&format!("{}-alt-left", detente_gui::SECONDARY));
    assert_eq!(text(&view, cx), "xfn main() {\n    helper();\n}\n");
    view.read_with(cx, |v, cx| {
        assert!(v.modified(cx));
        assert!(v.unsaved.is_empty());
    });
    let disk = std::fs::read_to_string(dir.path().join("main.rs")).unwrap();
    assert_eq!(disk, "fn main() {\n    helper();\n}\n", "not saved");
}

#[gpui::test]
fn a_file_left_is_shown_as_it_was(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "fn a() {\n    one();\n}\n\nfn b() {\n    two();\n}\n";
    std::fs::write(dir.path().join("main.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 4, 3));
    let folds = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| v.editor.read(cx).fold_candidates().len())
    };
    // What can be folded comes from the same tree as the colors.
    assert_eq!(folds(cx), 2);
    cx.simulate_input("x");
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 0, 7), window, cx)
    });
    cx.run_until_parked();

    // Found by its name.
    cx.simulate_keystrokes(&format!("{}-shift-f", detente_gui::SECONDARY));
    cx.simulate_input("main.rs");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), source.replace("fn b", "fn xb"));
    assert_eq!(cursor(&view, cx), (4, 4));
    assert_eq!(folds(cx), 2);
}

#[gpui::test]
fn revisions_are_read_only(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, Some("HEAD"), at("main.rs", 0, 0));
    cx.simulate_input("x");
    assert_eq!(text(&view, cx), "fn main() {\n    helper();\n}\n");
    cx.simulate_keystrokes(&format!("{}-s", detente_gui::SECONDARY));
    view.read_with(cx, |v, cx| {
        assert!(!v.modified(cx));
        assert_eq!(v.status, "only the work tree can be saved");
    });
}

#[gpui::test]
fn a_missing_file_is_reported(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, Some("HEAD"), at("gone.rs", 0, 0));
    view.read_with(cx, |v, _| {
        assert!(v.status.contains("gone.rs"), "{}", v.status);
    });
}

/// The cursor's line and column.
fn cursor(view: &Entity<CodeView>, cx: &mut VisualTestContext) -> (u32, u32) {
    view.read_with(cx, |v, cx| {
        let at = v.editor.read(cx).cursor_position();
        (at.line, at.character)
    })
}

fn vim(cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    cx.run_until_parked();
}

#[test]
fn a_line_target_is_a_line_and_column_from_one() {
    assert_eq!(code::line_target("42"), Some((41, 0)));
    assert_eq!(code::line_target(" :42 "), Some((41, 0)), "as vim's :42");
    assert_eq!(code::line_target("42:5"), Some((41, 4)));
    for bad in ["", "0", "x", "4x", "42:", "42:0", "-1"] {
        assert_eq!(code::line_target(bad), None, "{bad:?}");
    }
}

#[gpui::test]
fn go_to_line_asks_for_a_line_and_jumps_there(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));

    cx.simulate_keystrokes("ctrl-g");
    view.read_with(cx, |v, _| assert!(v.going_to_line));
    cx.simulate_input("2:5");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| {
        assert!(!v.going_to_line);
        assert_eq!(v.location, at("main.rs", 1, 4));
        assert_eq!(v.back, vec![at("main.rs", 0, 0)], "a jump");
    });
    assert_eq!(cursor(&view, cx), (1, 4));
    assert_eq!(
        text(&view, cx),
        "fn main() {\n    helper();\n}\n",
        "nothing typed"
    );

    // Past the end is the last line; escape closes the box where the view was.
    cx.simulate_keystrokes("ctrl-g");
    cx.simulate_input("99");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert_eq!(v.location.line, 2));
    cx.simulate_keystrokes("ctrl-g");
    cx.simulate_input("1");
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert!(!v.going_to_line);
        assert_eq!(v.location.line, 2);
    });

    cx.simulate_keystrokes("ctrl-g");
    cx.simulate_input("two");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert_eq!(v.status, "not a line number: two"));
}

#[gpui::test]
fn vim_colon_goes_to_a_line(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    vim(cx);
    cx.simulate_keystrokes(":");
    view.read_with(cx, |v, _| assert!(v.vim.ex && v.vim.typing.is_some()));
    // Typed as text, not as normal mode's commands.
    cx.simulate_input("2");
    cx.simulate_keystrokes("enter");
    assert_eq!(cursor(&view, cx), (1, 4));
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));
    assert_eq!(text(&view, cx), "fn main() {\n    helper();\n}\n");
}

#[test]
fn relative_numbers_count_from_the_cursors_line() {
    // The cursor on line 5: its own number, then distances either way.
    let shown: Vec<usize> = (1..=8).map(|n| code::relative_number(n, 5)).collect();
    assert_eq!(shown, [4, 3, 2, 1, 5, 1, 2, 3]);
}

#[gpui::test]
fn vim_normal_mode_moves_and_insert_mode_types(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    // Off by default: keys are text.
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), None));
    vim(cx);
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));

    let source = "fn main() {\n    helper();\n}\n";
    for (keys, expected) in [
        ("l l", (0, 2)),
        ("w", (0, 3)),
        ("j", (1, 3)),
        ("$", (1, 12)),
        ("0", (1, 0)),
        ("^", (1, 4)),
        ("e", (1, 9)),
        ("b", (1, 4)),
        ("k", (0, 4)),
        ("shift-g", (2, 0)),
        ("g g", (0, 0)),
        ("2 shift-g", (1, 4)),
        ("3 l", (1, 7)),
        ("1 0 h", (1, 0)),
        ("h", (1, 0)),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(cursor(&view, cx), expected, "after {keys}");
        assert_eq!(text(&view, cx), source, "{keys} typed nothing");
    }
    // Keys that are not commands type nothing either.
    cx.simulate_input("!");
    assert_eq!(text(&view, cx), source);

    cx.simulate_keystrokes("w i");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("INSERT")));
    cx.simulate_input("jk");
    assert_eq!(text(&view, cx), "fn main() {\n    jkhelper();\n}\n");
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));
    assert_eq!(cursor(&view, cx), (1, 5), "on the last character typed");

    // `a` inserts after the cursor's character.
    cx.simulate_keystrokes("$ a");
    cx.simulate_input("!");
    assert_eq!(text(&view, cx), "fn main() {\n    jkhelper();!\n}\n");
    cx.simulate_keystrokes("escape");
    assert_eq!(cursor(&view, cx), (1, 15));
}

#[gpui::test]
fn vim_insert_mode_is_for_the_work_tree(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, Some("HEAD"), at("main.rs", 0, 0));
    vim(cx);
    cx.simulate_keystrokes("l i");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.vim_mode(cx), Some("NORMAL"));
        assert_eq!(v.status, "a revision's file is read-only");
    });
    assert_eq!(cursor(&view, cx), (0, 1));
}

#[gpui::test]
fn vim_keys_are_rebound_in_settings(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    cx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse(
            "vim = true\n[keys.VimNormal]\n\"h\" = \"vim::Right\"\n\"l\" = \"\"\n",
        )
        .unwrap();
        detente_gui::settings::set(settings, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("h h");
    assert_eq!(cursor(&view, cx), (0, 2));
    cx.simulate_keystrokes("l");
    assert_eq!(cursor(&view, cx), (0, 2), "unbound");
}

#[gpui::test]
fn vim_ctrl_e_and_ctrl_y_scroll_a_line_keeping_the_cursor_in_view(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source: String = (1..=400).map(|n| format!("    line {n}\n")).collect();
    std::fs::write(dir.path().join("long.txt"), &source).unwrap();
    let (view, cx) = open(cx, repo, None, at("long.txt", 0, 0));
    vim(cx);
    // The editor's own bindings of these keys (macOS's `ctrl-e`, redo's `ctrl-y` elsewhere)
    // are deeper than the view's; vim's must still come first.
    for (keys, action) in [("ctrl-e", "vim::ScrollDown"), ("ctrl-y", "vim::ScrollUp")] {
        let first = cx.update(|_, cx| {
            let stack: Vec<gpui::KeyContext> = ["Workspace", "Code VimNormal", "Input"]
                .into_iter()
                .map(|c| gpui::KeyContext::parse(c).unwrap())
                .collect();
            let keystroke = gpui::Keystroke::parse(keys).unwrap();
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            let (bindings, _) = keymap.bindings_for_input(&[keystroke], &stack);
            bindings.first().map(|b| b.action().name())
        });
        assert_eq!(first, Some(action), "{keys}");
    }
    let top = |view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, cx| {
            let editor = v.editor.read(cx);
            let height = f64::from(f32::from(editor.line_height().unwrap()));
            (-editor.scroll_y_f64() / height).round() as usize
        })
    };
    cx.simulate_keystrokes("5 j l l");
    assert_eq!((top(&view, cx), cursor(&view, cx)), (0, (5, 2)));

    // The view moves and the cursor stays while it is in view.
    cx.simulate_keystrokes("ctrl-e");
    assert_eq!((top(&view, cx), cursor(&view, cx)), (1, (5, 2)));
    cx.simulate_keystrokes("4 ctrl-e");
    assert_eq!((top(&view, cx), cursor(&view, cx)), (5, (5, 2)));
    // Past it, the cursor moves to the first line in view, keeping its column.
    cx.simulate_keystrokes("ctrl-e");
    assert_eq!((top(&view, cx), cursor(&view, cx)), (6, (6, 2)));
    cx.simulate_keystrokes("ctrl-y");
    assert_eq!((top(&view, cx), cursor(&view, cx)), (5, (6, 2)));

    // Scrolling up past the cursor moves it to the last line wholly in view.
    let rows = view.read_with(cx, |v, cx| {
        let editor = v.editor.read(cx);
        let height = f32::from(editor.line_height().unwrap());
        (f32::from(editor.input_bounds().size.height) / height).floor() as usize
    });
    assert!((4..90).contains(&rows), "{rows} lines in view");
    cx.simulate_keystrokes("9 5 ctrl-e");
    assert_eq!((top(&view, cx), cursor(&view, cx)), (100, (100, 2)));
    cx.simulate_keystrokes(&format!("{} ctrl-y", keys_of(rows)));
    assert_eq!(top(&view, cx), 100 - rows);
    assert_eq!(
        cursor(&view, cx),
        (99, 2),
        "the line above the old top, the last in view"
    );
    assert_eq!(text(&view, cx), source, "nothing typed");
}

#[gpui::test]
fn vim_jumps_go_back_and_forward(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "fn main() {\n    helper();\n}\n\nfn other(a: [u8; 2]) {}\n";
    std::fs::write(dir.path().join("main.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    vim(cx);

    for (keys, expected) in [
        ("%", (0, 8)),
        ("%", (0, 7)),
        ("$ %", (2, 0)),
        ("}", (3, 0)),
        ("}", (4, 22)),
        ("{", (3, 0)),
        ("j %", (4, 19)),
        ("g g", (0, 0)),
        // More of the lines that fit in view than there are, then the count's.
        ("ctrl-d", (4, 0)),
        ("2 ctrl-u", (2, 0)),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(cursor(&view, cx), expected, "after {keys}");
    }
    assert_eq!(text(&view, cx), source);

    // Jumps are gone back to, most recent first; moves by lines are not jumps.
    view.update(cx, |v, _| v.back.clear());
    cx.simulate_keystrokes("shift-g");
    assert_eq!(cursor(&view, cx), (4, 0));
    cx.simulate_keystrokes("k k k");
    cx.simulate_keystrokes("ctrl-o");
    assert_eq!(cursor(&view, cx), (2, 0));
    cx.simulate_keystrokes("ctrl-i");
    assert_eq!(cursor(&view, cx), (1, 0));

    // gd goes to the definition, and ctrl-o comes back.
    cx.simulate_keystrokes("w g d");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.location, at("lib.rs", 0, 7)));
    cx.simulate_keystrokes("ctrl-o");
    view.read_with(cx, |v, _| assert_eq!(v.location, at("main.rs", 1, 4)));
    // So does `ctrl-]`, as in vim.
    cx.simulate_keystrokes("ctrl-]");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.location, at("lib.rs", 0, 7)));
}

#[gpui::test]
fn vim_ctrl_bracket_is_escape_in_every_mode(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "    one two\n    three\n";
    std::fs::write(dir.path().join("e.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("e.txt", 0, 0));
    vim(cx);
    let mode = |view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| v.vim_mode(cx).unwrap())
    };
    // Normal mode stays where it is: it is not the window's Back.
    cx.simulate_keystrokes("shift-g 0 ctrl-[");
    assert_eq!(cursor(&view, cx), (1, 0));
    // The count and the operator before it are dropped.
    cx.simulate_keystrokes("3 d ctrl-[ l");
    assert_eq!(text(&view, cx), source);
    assert_eq!(cursor(&view, cx), (1, 1));
    cx.simulate_keystrokes("v l");
    assert_eq!(mode(&view, cx), "VISUAL");
    cx.simulate_keystrokes("ctrl-[");
    assert_eq!(mode(&view, cx), "NORMAL");
    // A command that waits for a letter.
    cx.simulate_keystrokes("f ctrl-[");
    view.read_with(cx, |v, _| assert!(v.vim.pending.is_none()));
    // The boxes for a search, an ex command, and a line.
    for keys in ["/", ":", "ctrl-g"] {
        let was = cursor(&view, cx);
        cx.simulate_keystrokes(keys);
        cx.simulate_input("o");
        cx.simulate_keystrokes("ctrl-[");
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            assert!(v.vim.typing.is_none() && !v.going_to_line, "after {keys}");
        });
        assert_eq!(cursor(&view, cx), was, "after {keys}");
        assert_eq!(mode(&view, cx), "NORMAL");
    }
    assert_eq!(text(&view, cx), source);
    // A line opened and left with nothing typed is empty, as after escape.
    cx.simulate_keystrokes("o ctrl-[");
    assert_eq!(text(&view, cx), "    one two\n    three\n\n");
}

#[gpui::test]
fn vim_searches(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "fn main() {\n    helper();\n    help();\n}\n\nfn help() {}\n";
    std::fs::write(dir.path().join("main.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    vim(cx);

    cx.simulate_keystrokes("n");
    view.read_with(cx, |v, _| assert_eq!(v.status, "no search to repeat"));

    // Keys typed in the search box are its text, not commands.
    cx.simulate_keystrokes("/");
    view.read_with(cx, |v, _| assert_eq!(v.vim.typing, Some(true)));
    cx.simulate_input("help");
    assert_eq!(cursor(&view, cx), (0, 0));
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| {
        assert_eq!(v.vim.typing, None);
        assert_eq!(v.status, "/help  1 of 3");
    });
    assert_eq!(cursor(&view, cx), (1, 4));
    assert_eq!(text(&view, cx), source);

    for (keys, expected) in [
        ("n", (2, 4)),
        ("n", (5, 3)),
        ("n", (1, 4)),
        ("shift-n", (5, 3)),
        ("2 n", (2, 4)),
        // The word at the cursor, as a whole word: not the help of helper.
        ("*", (5, 3)),
        ("*", (2, 4)),
        ("#", (5, 3)),
        ("n", (2, 4)),
        ("shift-n", (5, 3)),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(cursor(&view, cx), expected, "after {keys}");
    }
    view.read_with(cx, |v, _| assert_eq!(v.status, "/help  2 of 2"));

    // Backward, and escape leaves the box without searching.
    cx.simulate_keystrokes("?");
    cx.simulate_input("main");
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert_eq!(v.vim.typing, None));
    assert_eq!(cursor(&view, cx), (5, 3));
    cx.simulate_keystrokes("k");
    assert_eq!(cursor(&view, cx), (4, 0), "the text has the keys again");
    cx.simulate_keystrokes("?");
    cx.simulate_input("fn");
    cx.simulate_keystrokes("enter");
    assert_eq!(cursor(&view, cx), (0, 0));
    cx.simulate_keystrokes("n");
    assert_eq!(cursor(&view, cx), (5, 0), "around the start");
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "?fn  2 of 2, around the start")
    });

    cx.simulate_keystrokes("/");
    cx.simulate_input("nope");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert_eq!(v.status, "not found: nope"));
    assert_eq!(cursor(&view, cx), (5, 0));

    // A search is a jump.
    view.update(cx, |v, _| v.back.clear());
    cx.simulate_keystrokes("*");
    assert_eq!(cursor(&view, cx), (0, 0));
    cx.simulate_keystrokes("ctrl-o");
    assert_eq!(cursor(&view, cx), (5, 0));
}

#[gpui::test]
fn a_vim_search_shows_what_it_finds_as_it_is_typed(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = (0..200).map(|n| format!("line {n}\n")).collect::<String>();
    std::fs::write(dir.path().join("b.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("b.txt", 0, 0));
    vim(cx);
    let seen = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, cx| {
            let said = v.vim.trying.as_ref().map(|trying| trying.said.clone());
            (
                v.visible_lines(cx).unwrap().start,
                v.vim_matches(cx).len(),
                said,
            )
        })
    };
    let said = |text: &str| Some(text.to_owned());
    assert_eq!(seen(cx), (1, 0, None));
    cx.simulate_keystrokes("/");
    cx.simulate_input("line 15");
    // In view, and 150 to 159 further on.
    assert_eq!(seen(cx), (1, 11, said("1 of 11")));
    cx.simulate_input("0");
    let (top, matches, at_150) = seen(cx);
    assert!((100..=151).contains(&top), "{top}");
    assert_eq!((matches, at_150), (1, said("1 of 1")));
    assert_eq!(cursor(&view, cx), (0, 0), "the cursor stays");

    // With nothing found, and once it is left, the view is as it was.
    cx.simulate_input("0");
    assert_eq!(seen(cx), (1, 0, said("not found")));
    cx.simulate_keystrokes("backspace");
    assert!(seen(cx).0 > 100);
    cx.simulate_keystrokes("escape");
    assert_eq!(seen(cx), (1, 0, None));

    cx.simulate_keystrokes("/");
    cx.simulate_input("(");
    assert!(seen(cx).2.unwrap().contains("unclosed group"));
    cx.simulate_keystrokes("escape /");
    cx.simulate_input("line 150");
    let shown = seen(cx).0;
    cx.simulate_keystrokes("enter");
    assert_eq!(cursor(&view, cx), (150, 0));
    assert_eq!(seen(cx), (shown, 1, None), "it does not scroll again");
}

#[gpui::test]
fn vims_visual_modes_scroll_to_the_end_that_moves(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let lines = (0..200).map(|n| format!("line {n}\n")).collect::<String>();
    let source = format!("{}\n{lines}", "long ".repeat(200));
    std::fs::write(dir.path().join("b.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("b.txt", 0, 0));
    vim(cx);
    let visible = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, cx| v.visible_lines(cx).unwrap())
    };
    for mode in ["v", "shift-v", "ctrl-v"] {
        cx.simulate_keystrokes("g g");
        assert_eq!(visible(cx).start, 1);
        cx.simulate_keystrokes(mode);
        cx.simulate_keystrokes("1 2 0 j");
        let lines = visible(cx);
        assert!(
            (lines.start..=lines.end).contains(&121),
            "{mode}: {lines:?}"
        );
        cx.simulate_keystrokes("1 1 9 k");
        let lines = visible(cx);
        assert!((lines.start..=lines.end).contains(&2), "{mode}: {lines:?}");
        cx.simulate_keystrokes("escape");
    }

    // Along a line that is not wrapped too.
    view.update_in(cx, |v, window, cx| v.toggle_wrap(window, cx));
    let across = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, cx| v.editor.read(cx).scroll_offset().x)
    };
    cx.simulate_keystrokes("g g");
    assert_eq!(across(cx), gpui::px(0.));
    cx.simulate_keystrokes("v $");
    assert!(across(cx) < gpui::px(-100.));
    cx.simulate_keystrokes("0");
    assert_eq!(across(cx), gpui::px(0.));
}

#[gpui::test]
fn vim_search_matches_are_filled_until_noh(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "help\nhelper\nhelp\n";
    std::fs::write(dir.path().join("b.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("b.txt", 0, 0));
    vim(cx);
    let matches = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, cx| v.vim_matches(cx))
    };
    let search = |cx: &mut VisualTestContext, keys: &str, typed: &str| {
        cx.simulate_keystrokes(keys);
        cx.simulate_input(typed);
        cx.simulate_keystrokes("enter");
    };
    assert!(matches(cx).is_empty());
    search(cx, "/", "help");
    assert_eq!(matches(cx), [0..4, 5..9, 12..16]);

    // They follow edits.
    cx.simulate_keystrokes("g g shift-o escape");
    assert_eq!(matches(cx), [1..5, 6..10, 13..17]);
    cx.simulate_keystrokes("u");
    assert_eq!(matches(cx), [0..4, 5..9, 12..16]);

    // `:noh` hides them until the next search or `n`.
    search(cx, ":", "noh");
    assert!(matches(cx).is_empty());
    cx.simulate_keystrokes("n");
    assert_eq!(matches(cx), [0..4, 5..9, 12..16]);

    // A word's matches are whole words, and the next search replaces them.
    search(cx, ":", "1");
    cx.simulate_keystrokes("*");
    assert_eq!(matches(cx), [0..4, 12..16]);

    // A substitution's pattern is the last search.
    search(cx, ":", "%s/per/PER/");
    assert!(matches(cx).is_empty(), "none left");
    cx.simulate_keystrokes("u");
    assert_eq!(matches(cx), std::iter::once(8..11).collect::<Vec<_>>());
}

#[gpui::test]
fn vim_folds_close_and_open(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "fn a() {\n    if true {\n        one();\n    }\n}\n\nfn b() {\n    two();\n}\n";
    std::fs::write(dir.path().join("main.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    vim(cx);
    cx.run_until_parked();
    let folded = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, cx| {
            let editor = v.editor.read(cx);
            // Rows shown: the text's ten less what the folds hide.
            10 - editor.display_map().display_row_count()
        })
    };
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };
    run("j j", cx);
    assert_eq!(cursor(&view, cx), (2, 0));
    // The innermost fold, the cursor on its first line.
    run("z c", cx);
    assert_eq!((cursor(&view, cx), folded(cx)), ((1, 4), 1));
    run("z o", cx);
    assert_eq!(folded(cx), 0);
    run("z a", cx);
    assert_eq!(folded(cx), 1);
    run("z a", cx);
    assert_eq!(folded(cx), 0);
    run("z shift-m", cx);
    assert_eq!(cursor(&view, cx), (0, 0), "on the outermost");
    assert_eq!(folded(cx), 4);
    run("z shift-r", cx);
    assert_eq!(folded(cx), 0);

    // A search landing in a fold opens it.
    run("z shift-m", cx);
    cx.simulate_keystrokes("/");
    cx.simulate_input("one");
    run("enter", cx);
    assert_eq!(cursor(&view, cx), (2, 8));
    assert_eq!(folded(cx), 1, "the other stays closed");
    // Closing from inside leaves the cursor on the first line.
    run("g g j j j j j j z o j", cx);
    assert_eq!((cursor(&view, cx).0, folded(cx)), (7, 0));
    run("z c", cx);
    assert_eq!((cursor(&view, cx), folded(cx)), ((6, 0), 1));
}

#[gpui::test]
fn vim_searches_take_regular_expressions(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "fn main() {\n    helper(1);\n    help(22);\n}\n";
    std::fs::write(dir.path().join("main.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    vim(cx);
    let search = |cx: &mut VisualTestContext, keys: &str, typed: &str| {
        cx.simulate_keystrokes(keys);
        cx.simulate_input(typed);
        cx.simulate_keystrokes("enter");
    };

    search(cx, "/", r"\d\d");
    assert_eq!(cursor(&view, cx), (2, 9));
    search(cx, "?", r"^\s+h\w+\(");
    assert_eq!(cursor(&view, cx), (2, 0));
    cx.simulate_keystrokes("n");
    assert_eq!(cursor(&view, cx), (1, 0));
    search(cx, "/", "help(er)?");
    assert_eq!(cursor(&view, cx), (1, 4));
    cx.simulate_keystrokes("n");
    assert_eq!(cursor(&view, cx), (2, 4));

    // A pattern that is not one says why, and the cursor stays.
    search(cx, "/", "help(");
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "bad pattern help(: unclosed group");
    });
    assert_eq!(cursor(&view, cx), (2, 4));
}

#[gpui::test]
fn vim_operators_yank_indent_and_change_case(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 3));
    vim(cx);
    let clipboard = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
    };

    // y over a motion copies, and leaves the text and the cursor.
    cx.simulate_keystrokes("y e");
    assert_eq!(clipboard(cx).as_deref(), Some("main"));
    assert_eq!(cursor(&view, cx), (0, 3));
    cx.simulate_keystrokes("y b");
    assert_eq!(clipboard(cx).as_deref(), Some("fn "));
    assert_eq!(cursor(&view, cx), (0, 0), "to the start of what was copied");
    cx.simulate_keystrokes("j l y k");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("fn main() {\n    helper();\n")
    );
    assert_eq!(cursor(&view, cx), (0, 1), "up to the first line copied");
    cx.simulate_keystrokes("0");
    cx.simulate_keystrokes("2 y y");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("fn main() {\n    helper();\n")
    );
    assert_eq!(cursor(&view, cx), (0, 0));

    // Case over a motion, the lines, or the cursor's characters.
    cx.simulate_keystrokes("g shift-u e");
    assert_eq!(text(&view, cx), "FN main() {\n    helper();\n}\n");
    cx.simulate_keystrokes("w g ~ e");
    assert_eq!(text(&view, cx), "FN MAIN() {\n    helper();\n}\n");
    cx.simulate_keystrokes("g u u");
    assert_eq!(text(&view, cx), "fn main() {\n    helper();\n}\n");
    cx.simulate_keystrokes("0 2 ~");
    assert_eq!(text(&view, cx), "FN main() {\n    helper();\n}\n");
    assert_eq!(cursor(&view, cx), (0, 2), "past them");

    // Indenting by the file's level, the lines a motion covers; empty lines stay empty.
    cx.simulate_keystrokes("> j");
    assert_eq!(text(&view, cx), "    FN main() {\n        helper();\n}\n");
    assert_eq!(cursor(&view, cx), (0, 4));
    cx.simulate_keystrokes("j < <");
    assert_eq!(text(&view, cx), "    FN main() {\n    helper();\n}\n");
    cx.simulate_keystrokes("k shift-v j <");
    assert_eq!(text(&view, cx), "FN main() {\nhelper();\n}\n");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));

    // In a visual mode, u, U, and ~ change the selection's case.
    cx.simulate_keystrokes("v e u");
    assert_eq!(text(&view, cx), "fn main() {\nhelper();\n}\n");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));
}

#[gpui::test]
fn vim_text_objects(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "let a = f(x, (y + z), \"s t\");\n";
    std::fs::write(dir.path().join("main.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 15));
    vim(cx);

    cx.simulate_keystrokes("c i (");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("INSERT")));
    cx.simulate_input("w");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&view, cx), "let a = f(x, (w), \"s t\");\n");
    cx.simulate_keystrokes("d a b");
    assert_eq!(text(&view, cx), "let a = f(x, , \"s t\");\n");
    cx.simulate_keystrokes("d i \"");
    assert_eq!(
        text(&view, cx),
        "let a = f(x, , \"\");\n",
        "the next string in the line"
    );
    cx.simulate_keystrokes("0 d a w");
    assert_eq!(text(&view, cx), "a = f(x, , \"\");\n");
    cx.simulate_keystrokes("y i w");
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("a".into())
    );

    // In a visual mode, a text object is selected; i and a do not insert there.
    cx.simulate_keystrokes("0 6 l v i (");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("VISUAL")));
    assert_eq!(selected(&view, cx), "x, , \"\"");
    cx.simulate_keystrokes("a (");
    assert_eq!(selected(&view, cx), "(x, , \"\")");
    cx.simulate_keystrokes("d");
    assert_eq!(text(&view, cx), "a = f;\n");
}

/// The text of `view`, with `|` where its cursors are and `[` and `]` around what is selected.
fn marked(view: &Entity<CodeView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, cx| {
        let editor = v.editor.read(cx);
        let mut text = editor.value().to_string();
        let mut selections = editor.selections();
        selections.sort_by_key(|(range, _)| range.start);
        for (range, _) in selections.into_iter().rev() {
            if range.is_empty() {
                text.insert(range.start, '|');
                continue;
            }
            text.insert(range.end, ']');
            text.insert(range.start, '[');
        }
        text
    })
}

/// Selects from one byte to another in `view`, for each of `ranges`.
fn select(view: &Entity<CodeView>, ranges: &[(usize, usize)], cx: &mut VisualTestContext) {
    let selections = (ranges.iter())
        .map(|(start, end)| (*start..*end, false))
        .collect();
    view.update(cx, |v, cx| {
        v.editor
            .update(cx, |state, cx| state.set_selections(selections, cx))
    });
}

#[gpui::test]
fn lines_are_commented_moved_duplicated_and_deleted(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("a.rs"), "a;\n  bb;\nc;\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("a.rs", 1, 3));
    let mac = cfg!(target_os = "macos");
    let key = |mac_key: &'static str, other: &'static str| if mac { mac_key } else { other };
    let undo = key("cmd-z", "ctrl-z");
    let comment = key("cmd-/", "ctrl-/");
    let delete = key("cmd-shift-k", "ctrl-shift-k");
    let up = key("alt-shift-up", "ctrl-alt-shift-up");
    let down = key("alt-shift-down", "ctrl-alt-shift-down");
    for (keys, after) in [
        (comment, "a;\n  // bx|b;\nc;\n"),
        ("alt-up", "  bx|b;\na;\nc;\n"),
        ("alt-down", "a;\nc;\n  bx|b;\n"),
        (up, "a;\n  bx|b;\n  bxb;\nc;\n"),
        (down, "a;\n  bxb;\n  bx|b;\nc;\n"),
        (delete, "a;\nc;|\n"),
    ] {
        // What is typed first is a step of its own.
        cx.simulate_input("x");
        cx.simulate_keystrokes(keys);
        assert_eq!(marked(&view, cx), after, "{keys}");
        cx.simulate_keystrokes(undo);
        assert_eq!(marked(&view, cx), "a;\n  bx|b;\nc;\n", "{keys} undone");
        cx.simulate_keystrokes(undo);
        assert_eq!(
            marked(&view, cx),
            "a;\n  b|b;\nc;\n",
            "{keys} and the typing"
        );
    }

    // Of what is selected, which stays so, and of several cursors.
    select(&view, &[(0, 9)], cx);
    cx.simulate_keystrokes("alt-down");
    assert_eq!(marked(&view, cx), "c;\n[a;\n  bb;\n]");
    cx.simulate_keystrokes("alt-down");
    assert_eq!(
        marked(&view, cx),
        "c;\n[a;\n  bb;\n]",
        "there is no line below"
    );
    cx.simulate_keystrokes("alt-up");
    assert_eq!(marked(&view, cx), "[a;\n  bb;\n]c;\n");
    cx.simulate_keystrokes(comment);
    assert_eq!(marked(&view, cx), "// [a;\n//   bb;\n]c;\n");
    cx.simulate_keystrokes(comment);
    select(&view, &[(1, 1), (10, 10)], cx);
    cx.simulate_keystrokes(comment);
    assert_eq!(marked(&view, cx), "// a|;\n  bb;\n// c|;\n");
    cx.simulate_keystrokes(delete);
    assert_eq!(marked(&view, cx), "  bb|;\n|");

    // Not from a box of the view.
    cx.simulate_keystrokes("ctrl-g");
    cx.simulate_keystrokes(comment);
    cx.simulate_keystrokes(delete);
    assert_eq!(marked(&view, cx), "  bb|;\n|");
}

#[gpui::test]
fn line_edits_leave_a_read_only_file(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, Some("HEAD"), at("main.rs", 1, 0));
    let edits: [&dyn gpui::Action; 6] = [
        &detente_gui::ToggleComment,
        &detente_gui::MoveLinesUp,
        &detente_gui::MoveLinesDown,
        &detente_gui::DuplicateLinesUp,
        &detente_gui::DuplicateLinesDown,
        &detente_gui::DeleteLines,
    ];
    let before = text(&view, cx);
    for edit in edits {
        cx.update(|window, cx| window.dispatch_action(edit.boxed_clone(), cx));
        cx.run_until_parked();
        assert_eq!(text(&view, cx), before, "{}", edit.name());
        view.read_with(cx, |v, _| {
            assert_eq!(v.status, "a revision's file is read-only")
        });
    }
}

#[gpui::test]
fn a_file_whose_comments_are_not_known_says_so(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("notes.zzz"), "a\nb\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("notes.zzz", 0, 0));
    cx.simulate_keystrokes(&format!("{}-/", detente_gui::SECONDARY));
    assert_eq!(text(&view, cx), "a\nb\n");
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "no comment known for notes.zzz")
    });
}

#[gpui::test]
fn a_line_is_cut_copied_and_pasted_whole(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("a.rs"), "one\ntwo\nthree").unwrap();
    let (view, cx) = open(cx, repo, None, at("a.rs", 1, 1));
    let press = |key: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(&format!("{}-{key}", detente_gui::SECONDARY));
        marked(&view, cx)
    };
    let clipboard = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
    };
    assert_eq!(press("c", cx), "one\nt|wo\nthree");
    assert_eq!(clipboard(cx).as_deref(), Some("two\n"));
    // Above the line, not in its middle.
    assert_eq!(press("v", cx), "one\ntwo\nt|wo\nthree");
    assert_eq!(press("z", cx), "one\nt|wo\nthree");
    assert_eq!(press("x", cx), "one\nt|hree");
    assert_eq!(
        press("x", cx),
        "o|ne",
        "the last line goes with its line break"
    );
    assert_eq!(clipboard(cx).as_deref(), Some("three\n"));
    assert_eq!(press("v", cx), "three\no|ne");

    // Each cursor its own.
    select(&view, &[(1, 1), (7, 7)], cx);
    assert_eq!(press("c", cx), "t|hree\no|ne");
    assert_eq!(press("v", cx), "three\nt|hree\none\no|ne");

    // What is selected is cut, copied, and replaced as before, as is text from elsewhere.
    select(&view, &[(0, 2)], cx);
    assert_eq!(press("x", cx), "|ree\nthree\none\none");
    assert_eq!(clipboard(cx).as_deref(), Some("th"));
    assert_eq!(press("v", cx), "th|ree\nthree\none\none");
}

// macOS draws this menu itself, so that no keys reach it here.
#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn the_right_click_menu_copies_the_line_with_nothing_selected(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("a.rs"), "one\ntwo\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("a.rs", 1, 1));
    let bounds = view.read_with(cx, |v, cx| v.editor.read(cx).range_to_bounds(&(5..6)));
    let at = bounds.expect("in view").center();
    let none = gpui::Modifiers::none();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, none);
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, none);
    cx.run_until_parked();
    // Go to Definition, Find References, Cut, Copy.
    cx.simulate_keystrokes("down down down down enter");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("two\n"));
}

#[gpui::test]
fn line_edits_keep_vims_modes(cx: &mut TestAppContext) {
    let (_dir, view, cx) = vim_on_text(cx, "aa\nbb\ncc\ndd\n", 1);
    let mode = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.vim_mode(cx));
    cx.simulate_keystrokes("alt-down");
    assert_eq!(marked(&view, cx), "bb\na|a\ncc\ndd\n");
    assert_eq!(mode(cx), Some("NORMAL"));
    cx.simulate_keystrokes("shift-v j alt-down");
    assert_eq!(mode(cx), Some("VISUAL LINE"));
    assert_eq!(text(&view, cx), "bb\ndd\naa\ncc\n");
    cx.simulate_keystrokes("alt-up alt-up");
    assert_eq!(text(&view, cx), "aa\ncc\nbb\ndd\n");
    cx.simulate_keystrokes("d");
    assert_eq!(text(&view, cx), "bb\ndd\n", "the lines moved are selected");
    for before in [
        "aa\ncc\nbb\ndd\n",
        "bb\naa\ncc\ndd\n",
        "bb\ndd\naa\ncc\n",
        "bb\naa\ncc\ndd\n",
        "aa\nbb\ncc\ndd\n",
    ] {
        cx.simulate_keystrokes("u");
        assert_eq!(text(&view, cx), before);
    }

    // The cursor stays on a character when its line goes.
    let (_dir, view, cx) = vim_on_text(cx, "a longer line\nbb\n", 10);
    cx.dispatch_action(detente_gui::DeleteLines);
    assert_eq!(marked(&view, cx), "b|b\n");
}

#[gpui::test]
fn line_edits_keep_crlf_in_vims_normal_mode(cx: &mut TestAppContext) {
    let (_dir, view, cx) = vim_on_text(cx, "ab\r\n\r\ncd\r\n", 0);
    cx.dispatch_action(detente_gui::DuplicateLinesDown);
    assert_eq!(text(&view, cx), "ab\r\nab\r\n\r\ncd\r\n");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&view, cx), "ab\r\n\r\ncd\r\n");
}

/// The place the find bar of `view` says the cursor is at among the matches.
fn find_place(view: &Entity<CodeView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, cx| v.find_place(cx))
}

/// The keys that open the bar to replace text in a file.
const REPLACE: &str = if cfg!(target_os = "macos") {
    "cmd-alt-f"
} else {
    "ctrl-h"
};

#[gpui::test]
fn finding_in_a_file_takes_the_cursor_to_the_match(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("a.txt"), "foo a\nfob b\nfoo c\nfoo d\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("a.txt", 1, 5));
    let find: &str = &format!("{}-f", detente_gui::SECONDARY);
    let body = cx.debug_bounds("code-body").expect("the text");
    cx.simulate_keystrokes(find);
    assert!(cx.debug_bounds("find-in-file").is_some());
    let below = cx.debug_bounds("code-body").expect("the text");
    assert!(below.top() > body.top(), "the bar is over the text");
    assert_eq!(marked(&view, cx), "foo a\nfob b|\nfoo c\nfoo d\n");

    // As one types, the next match from where the cursor was, going round at the file's end.
    cx.simulate_input("fo");
    assert_eq!(marked(&view, cx), "foo a\nfob b\n[fo]o c\nfoo d\n");
    assert_eq!(find_place(&view, cx), "3 of 4");
    let filled = view.read_with(cx, |v, cx| v.found_in_file(cx));
    assert_eq!(filled, [0..2, 6..8, 12..14, 18..20]);
    cx.simulate_input("b");
    assert_eq!(marked(&view, cx), "foo a\n[fob] b\nfoo c\nfoo d\n");
    cx.simulate_input("x");
    assert_eq!(marked(&view, cx), "foo a\nfob b|\nfoo c\nfoo d\n");
    assert_eq!(find_place(&view, cx), "no matches");
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "\"fobx\" is not in this file")
    });
    cx.simulate_keystrokes("backspace backspace");
    cx.simulate_input("o");
    assert_eq!(find_place(&view, cx), "2 of 3");

    // Enter goes on, and escape leaves the cursor there.
    cx.simulate_keystrokes("enter enter");
    assert_eq!(find_place(&view, cx), "1 of 3");
    cx.simulate_keystrokes("shift-enter escape");
    assert!(cx.debug_bounds("find-in-file").is_none());
    assert_eq!(marked(&view, cx), "foo a\nfob b\nfoo c\n[foo] d\n");
    view.read_with(cx, |v, cx| assert!(v.found_in_file(cx).is_empty()));
    cx.simulate_input("Z");
    assert_eq!(marked(&view, cx), "foo a\nfob b\nfoo c\nZ| d\n");

    // F3 finds it again without the bar, and with it in the text as in its box.
    cx.simulate_keystrokes("f3");
    assert_eq!(marked(&view, cx), "[foo] a\nfob b\nfoo c\nZ d\n");
    cx.simulate_keystrokes("shift-f3");
    assert_eq!(marked(&view, cx), "foo a\nfob b\n[foo] c\nZ d\n");
    cx.simulate_keystrokes(find);
    cx.simulate_keystrokes("f3");
    assert_eq!(marked(&view, cx), "[foo] a\nfob b\nfoo c\nZ d\n");

    // It starts with the selected text. Escape in the text closes it too.
    cx.simulate_keystrokes("escape");
    select(&view, &[(10, 11)], cx);
    cx.simulate_keystrokes(find);
    assert_eq!(find_place(&view, cx), "2 of 2");
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.editor.update(cx, |e, cx| e.focus(window, cx)))
    });
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("find-in-file").is_none());
}

#[gpui::test]
fn finding_in_a_file_opens_the_fold_of_the_match(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "fn a() {\n    one();\n    two();\n}\nfn b() {}\n";
    std::fs::write(dir.path().join("a.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("a.rs", 0, 0));
    let rows = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            v.editor.read(cx).display_map().display_row_count()
        })
    };
    let all = rows(cx);
    let folded = view.update(cx, |v, cx| {
        (v.editor).update(cx, |state, cx| state.set_folded(0, true, cx))
    });
    assert!(folded);
    cx.run_until_parked();
    assert!(rows(cx) < all);
    cx.simulate_keystrokes(&format!("{}-f", detente_gui::SECONDARY));
    cx.simulate_input("two");
    assert_eq!(rows(cx), all);
    assert_eq!(find_place(&view, cx), "1 of 1");
}

#[gpui::test]
fn finding_in_a_file_matches_case_words_and_expressions(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("a.txt"), "Run rerun run_all run\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("a.txt", 0, 0));
    cx.simulate_keystrokes(&format!("{}-f", detente_gui::SECONDARY));
    cx.simulate_input("run");
    assert_eq!(find_place(&view, cx), "1 of 4");
    let key = |letter: &str| match cfg!(target_os = "macos") {
        true => format!("cmd-alt-{letter}"),
        false => format!("alt-{letter}"),
    };
    cx.simulate_keystrokes(&key("c"));
    assert_eq!(find_place(&view, cx), "1 of 3");
    cx.simulate_keystrokes(&key("w"));
    assert_eq!(marked(&view, cx), "Run rerun run_all [run]\n");
    assert_eq!(find_place(&view, cx), "1 of 1");
    cx.simulate_keystrokes(&key("w"));
    let button = cx.debug_bounds("match-expression").expect("the button");
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    cx.simulate_keystrokes("end");
    cx.simulate_input("_\\w+");
    assert_eq!(marked(&view, cx), "Run rerun [run_all] run\n");
    cx.simulate_input("(");
    assert_eq!(
        find_place(&view, cx),
        "not a regular expression: unclosed group"
    );
}

#[gpui::test]
fn enter_in_the_replace_box_replaces_and_goes_on(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "let a = x;\nlet b = x;\nlet c = x;\n";
    std::fs::write(dir.path().join("a.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("a.rs", 1, 0));
    let undo: &str = &format!("{}-z", detente_gui::SECONDARY);
    let editor = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            view.update(cx, |v, cx| v.editor.update(cx, |e, cx| e.focus(window, cx)))
        })
    };
    cx.simulate_keystrokes(REPLACE);
    cx.simulate_input("let");
    assert_eq!(find_place(&view, cx), "2 of 3", "the next from the cursor");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("var");
    cx.simulate_keystrokes("enter");
    assert_eq!(marked(&view, cx), "let a = x;\nvar b = x;\n[let] c = x;\n");
    cx.simulate_keystrokes("enter");
    assert_eq!(marked(&view, cx), "[let] a = x;\nvar b = x;\nvar c = x;\n");
    editor(cx);
    cx.simulate_keystrokes(undo);
    assert_eq!(text(&view, cx), "let a = x;\nvar b = x;\nlet c = x;\n");
    cx.simulate_keystrokes(undo);
    assert_eq!(text(&view, cx), source);

    // On no match it goes to one first.
    select(&view, &[(12, 12)], cx);
    view.update_in(cx, |v, window, cx| v.replace_found(window, cx));
    assert_eq!(marked(&view, cx), "let a = x;\nlet b = x;\n[let] c = x;\n");

    // All of them are one step to undo, and the groups of an expression go in what replaces it.
    select(&view, &[(21, 21)], cx);
    cx.simulate_keystrokes(REPLACE);
    let button = cx.debug_bounds("match-expression").expect("the button");
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    cx.simulate_input("let (\\w) = (\\w)");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("$2 = $1");
    cx.simulate_keystrokes(&format!("{}-enter", detente_gui::SECONDARY));
    assert_eq!(text(&view, cx), "x = a;\nx = b;\nx = c;\n");
    view.read_with(cx, |v, _| assert_eq!(v.status, "replaced 3 matches"));
    editor(cx);
    cx.simulate_keystrokes(undo);
    assert_eq!(text(&view, cx), source);
}

#[gpui::test]
fn a_read_only_file_is_found_in_and_not_replaced(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, Some("HEAD"), at("main.rs", 0, 0));
    let before = text(&view, cx);
    cx.simulate_keystrokes(REPLACE);
    view.read_with(cx, |v, _| {
        assert!(v.in_file.open && !v.in_file.replacing);
        assert_eq!(v.status, "a revision's file is read-only");
    });
    cx.simulate_input("helper");
    assert_eq!(find_place(&view, cx), "1 of 1");
    view.update_in(cx, |v, window, cx| {
        v.replace_found(window, cx);
        v.replace_all_found(window, cx);
    });
    assert_eq!(text(&view, cx), before);
}

#[gpui::test]
fn finding_in_a_file_keeps_vims_modes(cx: &mut TestAppContext) {
    let (_dir, view, cx) = vim_on_text(cx, "foo a\nfoo b\nfoo c\n", 1);
    let mode = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.vim_mode(cx));
    cx.dispatch_action(gpui::component::input::Search);
    cx.simulate_input("foo");
    assert_eq!(cursor(&view, cx), (1, 0));
    assert_eq!(find_place(&view, cx), "2 of 3");
    cx.simulate_keystrokes("enter");
    assert_eq!(cursor(&view, cx), (2, 0));
    cx.simulate_keystrokes("escape");
    assert_eq!(mode(cx), Some("NORMAL"));
    cx.simulate_keystrokes("f3");
    assert_eq!(cursor(&view, cx), (0, 0));

    cx.dispatch_action(gpui::component::input::Replace);
    cx.simulate_keystrokes("tab");
    cx.simulate_input("x");
    cx.simulate_keystrokes("enter enter escape");
    assert_eq!(text(&view, cx), "x a\nx b\nfoo c\n");
    assert_eq!(cursor(&view, cx), (2, 0));
    cx.simulate_keystrokes("u");
    assert_eq!(text(&view, cx), "x a\nfoo b\nfoo c\n");

    // Escape in the box leaves insert mode on.
    cx.simulate_keystrokes("i");
    cx.dispatch_action(gpui::component::input::Search);
    cx.simulate_keystrokes("escape");
    assert_eq!(mode(cx), Some("INSERT"));
}

/// A view of `source`, a work tree file, in vim's normal mode with the cursor on its first line's
/// `column`.
fn vim_on_text<'a>(
    cx: &'a mut TestAppContext,
    source: &str,
    column: usize,
) -> (
    tempfile::TempDir,
    Entity<CodeView>,
    &'a mut VisualTestContext,
) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("a.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("a.rs", 0, column));
    vim(cx);
    (dir, view, cx)
}

#[gpui::test]
fn vim_keys_that_are_no_command_end_the_operator(cx: &mut TestAppContext) {
    let source = "foo.bar = \"a b c\";\nlet (x, y);\n";
    let (_dir, view, cx) = vim_on_text(cx, source, 5);
    for keys in [
        "d g x",
        "d g shift-x",
        "d i x",
        "c a n",
        "d [ {",
        "d ] }",
        "d x",
        "c s",
        "d q",
        "d p",
        "d v",
        "d shift-d",
        "d shift-y",
        "d z z",
        "d g d",
        "d .",
        "2 d 3 g x",
        "\" a d g x",
        "> g x",
        "y ctrl-e",
        "d ctrl-w l",
        // With no operator, the keys are no command together either.
        "g x",
        "g shift-x",
        "z x",
        "3 g x",
        "ctrl-w x",
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(text(&view, cx), source, "{keys}");
        assert_eq!(cursor(&view, cx), (0, 5), "{keys}");
        view.read_with(cx, |v, cx| {
            assert_eq!(v.vim_mode(cx), Some("NORMAL"), "{keys}");
            let vim = &v.vim;
            let left = (vim.operator, vim.count, vim.register, vim.pending.clone());
            assert_eq!(left, (None, None, None, None), "{keys}");
        });
    }
    // The next key is a command of its own.
    cx.simulate_keystrokes("d g x x");
    assert_eq!(text(&view, cx), source.replacen("bar", "br", 1));
    cx.simulate_keystrokes("u v i x");
    assert_eq!(text(&view, cx), source);
    assert_eq!(selected(&view, cx), "a", "the selection stays as it was");
    // Escape is itself after the first key of a sequence.
    cx.simulate_keystrokes("i escape");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));
    cx.simulate_keystrokes("d i escape w");
    assert_eq!(text(&view, cx), source);
    // After `ctrl-o` it was the one command.
    cx.simulate_keystrokes("i ctrl-o d g x");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("INSERT")));
}

#[gpui::test]
fn vim_a_count_that_cannot_be_met_does_nothing(cx: &mut TestAppContext) {
    let source = "one \"two\" x\n\n  three\nfour\n";
    let (_dir, view, cx) = vim_on_text(cx, source, 1);
    for keys in [
        "3 }", "3 {", "d 3 }", "d 2 {", "d 4 i p", "d 3 a p", "c 4 i p",
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(text(&view, cx), source, "{keys}");
        assert_eq!(cursor(&view, cx), (0, 1), "{keys}");
        view.read_with(cx, |v, cx| {
            assert_eq!(v.vim_mode(cx), Some("NORMAL"), "{keys}")
        });
    }
    // A macro ends at one, as at any motion that fails.
    cx.simulate_keystrokes("q a 3 } x q");
    assert_eq!(text(&view, cx), source.replacen("one", "oe", 1));
    cx.simulate_keystrokes("u @ a");
    assert_eq!(text(&view, cx), source, "x is not done");

    cx.simulate_keystrokes("g g d a \"");
    assert_eq!(text(&view, cx), source.replacen("\"two\" ", "", 1));
    // Lines with nothing left in them go, and are put back as lines.
    cx.simulate_keystrokes("u j j ^ d 2 e");
    assert_eq!(text(&view, cx), "one \"two\" x\n\n");
    cx.simulate_keystrokes("g g shift-p");
    assert_eq!(text(&view, cx), "  three\nfour\none \"two\" x\n\n");
    cx.simulate_keystrokes("j j 3 shift-j");
    assert_eq!(text(&view, cx), "  three\nfour\none \"two\" x\n");
    assert_eq!(cursor(&view, cx), (2, 10));
}

#[gpui::test]
fn vim_a_sequence_waits_for_the_rest_of_it(cx: &mut TestAppContext) {
    let source = "foo bar baz\n";
    let (_dir, view, cx) = vim_on_text(cx, source, 0);
    let wait = |cx: &mut VisualTestContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(20));
        cx.run_until_parked();
    };
    cx.simulate_keystrokes("d i");
    wait(cx);
    cx.simulate_keystrokes("w");
    assert_eq!(text(&view, cx), " bar baz\n");
    cx.simulate_keystrokes("$ g");
    wait(cx);
    cx.simulate_keystrokes("U");
    wait(cx);
    cx.simulate_keystrokes("i");
    wait(cx);
    cx.simulate_keystrokes("w");
    assert_eq!(text(&view, cx), " bar BAZ\n");
    // Escape ends it.
    cx.simulate_keystrokes("d i");
    wait(cx);
    cx.simulate_keystrokes("escape w");
    assert_eq!(text(&view, cx), " bar BAZ\n");
    view.read_with(cx, |v, _| assert_eq!(v.vim.operator, None));
}

#[gpui::test]
fn vim_keys_that_are_a_command_too_do_it_when_no_more_come(cx: &mut TestAppContext) {
    let source = "foo\nbar\nbaz\n";
    let (_dir, view, cx) = vim_on_text(cx, source, 0);
    let wait = |cx: &mut VisualTestContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();
    };
    cx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse(
            "vim = true\n[keys.VimNormal]\n\"z q\" = \"vim::DeleteToEnd\"\n\"z q q\" = \"vim::Right\"\n",
        )
        .unwrap();
        detente_gui::settings::set(settings, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("z");
    wait(cx);
    assert_eq!(text(&view, cx), source);
    cx.simulate_keystrokes("q");
    assert_eq!(text(&view, cx), source, "the longer one may come");
    wait(cx);
    assert_eq!(text(&view, cx), "\nbar\nbaz\n");
}

#[gpui::test]
fn vim_a_key_of_the_window_ends_the_operator_and_works(cx: &mut TestAppContext) {
    let (_dir, view, cx) = vim_on_text(cx, "foo\nbar\n", 0);
    cx.simulate_keystrokes("d ctrl-g");
    view.read_with(cx, |v, _| {
        assert!(v.going_to_line);
        assert_eq!(v.vim.operator, None);
    });
    cx.simulate_keystrokes("escape d down");
    assert_eq!(cursor(&view, cx), (1, 0));
    view.read_with(cx, |v, _| assert_eq!(v.vim.operator, None));
}

#[gpui::test]
fn vim_text_objects_of_big_words(cx: &mut TestAppContext) {
    let source = "foo.bar = \"a b c\";\n";
    let (_dir, view, cx) = vim_on_text(cx, source, 5);
    cx.simulate_keystrokes("y i shift-w");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("foo.bar"));
    cx.simulate_keystrokes("4 l d a shift-w");
    assert_eq!(
        text(&view, cx),
        "foo.bar = \"a b c\";\n".replacen("foo.bar ", "", 1)
    );
    cx.simulate_keystrokes("u 0 c i shift-w");
    cx.simulate_input("X");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&view, cx), "X = \"a b c\";\n");
    cx.simulate_keystrokes("$ v i shift-w");
    assert_eq!(selected(&view, cx), "c\";");
}

#[gpui::test]
fn vim_brackets_ahead_of_the_cursor(cx: &mut TestAppContext) {
    let source = "let a = f(x, [y]);\ng {\n    b;\n}\n";
    let (_dir, view, cx) = vim_on_text(cx, source, 0);
    cx.simulate_keystrokes("c i (");
    cx.simulate_input("z");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&view, cx), source.replace("x, [y]", "z"));
    cx.simulate_keystrokes("u 0 d a [");
    assert_eq!(text(&view, cx), source.replace("[y]", ""));
    // Also in the lines after.
    cx.simulate_keystrokes("u 0 d i {");
    assert_eq!(text(&view, cx), source.replace("    b;\n", ""));
    cx.simulate_keystrokes("u g g v i (");
    assert_eq!(selected(&view, cx), "x, [y]");
}

#[gpui::test]
fn vim_moves_by_sentences_lines_and_columns(cx: &mut TestAppContext) {
    let source = "One. Two three.\n  four\n\nfive\n";
    let (_dir, view, cx) = vim_on_text(cx, source, 0);
    for (keys, expected) in [
        (")", (0, 5)),
        (")", (1, 2)),
        ("(", (0, 5)),
        ("+", (1, 2)),
        ("$ _", (1, 2)),
        ("2 _", (2, 0)),
        ("-", (1, 2)),
        ("-", (0, 0)),
        ("8 |", (0, 7)),
        ("|", (0, 0)),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(cursor(&view, cx), expected, "after {keys}");
    }
    cx.simulate_keystrokes("d )");
    assert_eq!(text(&view, cx), "Two three.\n  four\n\nfive\n");
    cx.simulate_keystrokes("3 | x");
    assert_eq!(text(&view, cx), "Tw three.\n  four\n\nfive\n");
    cx.simulate_keystrokes("d +");
    assert_eq!(text(&view, cx), "\nfive\n");
    // As a jump, `ctrl-o` goes back from it.
    cx.simulate_keystrokes(") ctrl-o");
    assert_eq!(cursor(&view, cx), (0, 0));
}

#[gpui::test]
fn vim_takes_the_searchs_match(cx: &mut TestAppContext) {
    let source = "foo bar foo\nxfoo y\nend\n";
    let (_dir, view, cx) = vim_on_text(cx, source, 4);
    cx.simulate_keystrokes("g n");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.vim_mode(cx), Some("NORMAL"));
        assert_eq!(v.status, "no search to repeat");
    });
    cx.simulate_keystrokes("/");
    cx.simulate_input("foo");
    cx.simulate_keystrokes("enter g g c g n");
    cx.simulate_input("ab");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&view, cx), "ab bar foo\nxfoo y\nend\n");
    cx.simulate_keystrokes(".");
    assert_eq!(text(&view, cx), "ab bar ab\nxfoo y\nend\n");
    cx.simulate_keystrokes("shift-g d g shift-n");
    assert_eq!(text(&view, cx), "ab bar ab\nx y\nend\n");

    // With none waiting it is selected, and in a visual mode the selection goes on to the next.
    cx.simulate_keystrokes("u u u g g 4 l g n");
    assert_eq!(selected(&view, cx), "foo");
    cx.simulate_keystrokes("g n");
    assert_eq!(selected(&view, cx), "foo\nxfoo");
    cx.simulate_keystrokes("escape g shift-n o d");
    assert_eq!(text(&view, cx), "foo bar foo\nx y\nend\n");
}

#[gpui::test]
fn vim_an_operator_goes_to_the_word_searched_for(cx: &mut TestAppContext) {
    let (_dir, view, cx) = vim_on_text(cx, "one two one\none\n", 1);
    cx.simulate_keystrokes("d *");
    assert_eq!(text(&view, cx), "oone\none\n");
    cx.simulate_keystrokes("j 0 d #");
    assert_eq!(text(&view, cx), "oone\none\n", "no other whole word");
}

#[gpui::test]
fn vim_insert_ctrl_t_and_ctrl_d_indent_the_line(cx: &mut TestAppContext) {
    let (_dir, view, cx) = vim_on_text(cx, "fn f() {\n    a;\n  b\n}\ng {\n    c\n}\n", 0);
    cx.simulate_keystrokes("j shift-a ctrl-t");
    cx.simulate_input("!");
    assert_eq!(
        text(&view, cx),
        "fn f() {\n        a;!\n  b\n}\ng {\n    c\n}\n"
    );
    cx.simulate_keystrokes("ctrl-d ctrl-d");
    assert_eq!(text(&view, cx), "fn f() {\na;!\n  b\n}\ng {\n    c\n}\n");
    assert_eq!(cursor(&view, cx), (1, 3));
    // Part of a level is made one, or taken.
    cx.simulate_keystrokes("escape j shift-a ctrl-t");
    assert_eq!(text(&view, cx), "fn f() {\na;!\n    b\n}\ng {\n    c\n}\n");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("INSERT")));
}

#[gpui::test]
fn vim_blocks_and_exclusive_motions_over_lines(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "fn f() {\n    a;\n    b;\n}\nx = 1\ny\n\nz\n";
    std::fs::write(dir.path().join("b.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("b.rs", 1, 4));
    vim(cx);
    let register = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
    };

    // The lines between the braces go; the braces' lines stay.
    cx.simulate_keystrokes("d i {");
    assert_eq!(text(&view, cx), "fn f() {\n}\nx = 1\ny\n\nz\n");
    assert_eq!(register(cx), Some("    a;\n    b;\n".into()));
    cx.simulate_keystrokes("u");
    // A change leaves a line to type on, indented as the first one was.
    cx.simulate_keystrokes("c i {");
    cx.simulate_input("c;");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&view, cx), "fn f() {\n    c;\n}\nx = 1\ny\n\nz\n");

    // `d}` from within a line stops at the end of the paragraph's last line.
    cx.simulate_keystrokes("2 j 0 l d }");
    assert_eq!(text(&view, cx), "fn f() {\n    c;\n}\nx\n\nz\n");
    // From the line's start, it takes whole lines.
    cx.simulate_keystrokes("0 d }");
    assert_eq!(text(&view, cx), "fn f() {\n    c;\n}\n\nz\n");
    assert_eq!(register(cx), Some("x\n".into()));
}

#[gpui::test]
fn vim_j_and_k_keep_their_column(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("c.txt"), "abcdef\nab\nabcdef\n\nxyz\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("c.txt", 0, 4));
    vim(cx);
    let mut went = Vec::new();
    for keys in ["j", "j", "j", "j", "k k"] {
        cx.simulate_keystrokes(keys);
        went.push(cursor(&view, cx));
    }
    assert_eq!(went, [(1, 1), (2, 4), (3, 0), (4, 2), (2, 4)]);
    // After `$`, each line's end.
    cx.simulate_keystrokes("g g $ j");
    assert_eq!(cursor(&view, cx), (1, 1));
    cx.simulate_keystrokes("j");
    assert_eq!(cursor(&view, cx), (2, 5));
    // Another motion starts from its column.
    cx.simulate_keystrokes("h h j");
    assert_eq!(cursor(&view, cx), (3, 0));
    cx.simulate_keystrokes("j");
    assert_eq!(cursor(&view, cx), (4, 2));
    cx.simulate_keystrokes("0 k k");
    assert_eq!(cursor(&view, cx), (2, 0));
}

#[gpui::test]
fn vim_puts_over_selections_of_the_other_kind(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("p.txt"), "abc\nd\ne\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("p.txt", 1, 0));
    vim(cx);
    // Characters over lines: a line of them.
    cx.simulate_keystrokes("y l j shift-v p");
    assert_eq!(text(&view, cx), "abc\nd\nd\n");
    // Lines over characters: between the line's two parts.
    cx.simulate_keystrokes("g g y y l v p");
    assert_eq!(text(&view, cx), "a\nabc\nc\nd\nd\n");
    assert_eq!(cursor(&view, cx), (1, 0));
}

#[gpui::test]
fn vim_dot_repeats_an_operator_to_a_search(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("s.txt"), "a x b x c x\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("s.txt", 0, 0));
    vim(cx);
    cx.simulate_keystrokes("d / x enter");
    assert_eq!(text(&view, cx), "x b x c x\n");
    cx.simulate_keystrokes("l .");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "xx c x\n", "to the next x");
}

/// The editor's selected text.
fn selected(view: &Entity<CodeView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, cx| v.editor.read(cx).selected_value().to_string())
}

#[gpui::test]
fn vim_visual_modes_select(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 3));
    vim(cx);
    let mode = |view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| v.vim_mode(cx))
    };

    cx.simulate_keystrokes("v");
    assert_eq!(mode(&view, cx), Some("VISUAL"));
    for (keys, expected) in [
        ("", "m"),
        ("e", "main"),
        ("j", "main() {\n    hel"),
        // Back past where it started: the selection turns around.
        ("g g", "fn m"),
        ("w", "m"),
        ("$", "main() {"),
        ("shift-v", "fn main() {\n"),
        ("j", "fn main() {\n    helper();\n"),
        // `j` after `$` went to the line's end.
        ("v", "main() {\n    helper();"),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(selected(&view, cx), expected, "after {keys}");
    }
    assert_eq!(mode(&view, cx), Some("VISUAL"));
    // Nothing is typed or inserted while selecting.
    cx.simulate_keystrokes("i");
    assert_eq!(mode(&view, cx), Some("VISUAL"));
    assert_eq!(text(&view, cx), "fn main() {\n    helper();\n}\n");

    // Escape leaves the cursor where the selection's moving end was.
    cx.simulate_keystrokes("escape");
    assert_eq!(mode(&view, cx), Some("NORMAL"));
    assert_eq!(selected(&view, cx), "");
    assert_eq!(cursor(&view, cx), (1, 12));

    cx.simulate_keystrokes("shift-v");
    assert_eq!(mode(&view, cx), Some("VISUAL LINE"));
    assert_eq!(selected(&view, cx), "    helper();\n");
    cx.simulate_keystrokes("shift-v");
    assert_eq!(mode(&view, cx), Some("NORMAL"));

    // A search extends the selection to its match.
    cx.simulate_keystrokes("g g v /");
    cx.simulate_input("help");
    cx.simulate_keystrokes("enter");
    assert_eq!(selected(&view, cx), "fn main() {\n    h");

    // Going elsewhere ends the mode.
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 0, 7), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(mode(&view, cx), Some("NORMAL"));
    cx.simulate_keystrokes("l");
    assert_eq!(cursor(&view, cx), (0, 8));
    assert_eq!(selected(&view, cx), "");
}

#[gpui::test]
fn vim_marks(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 6));
    vim(cx);

    // The letter after m is the mark's, not a command.
    cx.simulate_keystrokes("m h");
    assert_eq!(cursor(&view, cx), (1, 6));
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "mark h: main.rs:2");
        assert_eq!(v.vim.marks[&("main.rs".into(), 'h')], at("main.rs", 1, 6));
        assert_eq!(v.vim.pending, None);
    });

    cx.simulate_keystrokes("g g ` h");
    assert_eq!(cursor(&view, cx), (1, 6));
    cx.simulate_keystrokes("shift-g ' h");
    assert_eq!(
        cursor(&view, cx),
        (1, 4),
        "the line's first character that is not blank"
    );
    // Going to a mark is a jump.
    cx.simulate_keystrokes("ctrl-o");
    assert_eq!(cursor(&view, cx), (2, 0));

    cx.simulate_keystrokes("` z");
    view.read_with(cx, |v, _| assert_eq!(v.status, "mark z is not set"));
    cx.simulate_keystrokes("m 1");
    view.read_with(cx, |v, _| assert_eq!(v.status, "not a mark: 1"));
    cx.simulate_keystrokes("m escape h");
    assert_eq!(cursor(&view, cx), (2, 0));
    view.read_with(cx, |v, _| assert_eq!(v.vim.marks.len(), 1));
    cx.simulate_keystrokes("` h m shift-h");
    view.read_with(cx, |v, _| assert_eq!(v.vim.marks.len(), 2));

    // An uppercase mark in another file shows that file, and ctrl-o comes back; a lowercase
    // one is of its own file.
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 0, 7), window, cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("` h");
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "mark h is not set");
        assert_eq!(v.location.path, Path::new("lib.rs"));
    });
    cx.simulate_keystrokes("` shift-h");
    view.read_with(cx, |v, _| assert_eq!(v.location, at("main.rs", 1, 6)));
    cx.simulate_keystrokes("ctrl-o");
    view.read_with(cx, |v, _| assert_eq!(v.location, at("lib.rs", 0, 7)));
    assert_eq!(text(&view, cx), "pub fn helper() {}\n");

    // `'` to a mark in another file stays on the line's first non-blank once it shows.
    cx.simulate_keystrokes("' shift-h");
    cx.run_until_parked();
    assert_eq!(cursor(&view, cx), (1, 4));
}

#[gpui::test]
fn vim_goes_back_to_where_the_last_jump_was_made(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("j.txt"), "one\n  two\nthree\nfour\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("j.txt", 1, 3));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cursor(&view, cx)
    };
    assert_eq!(run("shift-g", cx), (3, 0));
    assert_eq!(run("` `", cx), (1, 3));
    assert_eq!(run("` `", cx), (3, 0), "a jump too");
    assert_eq!(run("' '", cx), (1, 2), "the line's first character");
    run("d ' '", cx);
    assert_eq!(text(&view, cx), "one\n");
}

#[gpui::test]
fn vim_searches_take_a_count(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "foo foo\nx foo\nfoo y foo\n";
    std::fs::write(dir.path().join("s.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("s.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cursor(&view, cx)
    };
    assert_eq!(run("3 / f o o enter", cx), (2, 0));
    assert_eq!(run("n", cx), (2, 6), "of the search alone");
    assert_eq!(run("2 ? f o o enter", cx), (1, 2));
    assert_eq!(run("3 / escape j", cx), (2, 2), "left, it has no count");
    run("g g 0 d 2 / f o o enter", cx);
    assert_eq!(text(&view, cx), "foo\nfoo y foo\n");
}

#[gpui::test]
fn vim_leaves_a_line_with_only_its_indentation_empty(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "  a\n";
    std::fs::write(dir.path().join("i.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("i.txt", 0, 0));
    vim(cx);
    for (keys, changed, at) in [
        ("o escape", "  a\n\n", (1, 0)),
        ("shift-o escape", "\n  a\n", (0, 0)),
        ("2 o escape", "  a\n\n\n", (2, 0)),
        ("shift-a enter escape", "  a\n\n", (1, 0)),
        ("c c escape", "\n", (0, 0)),
        ("shift-s escape", "\n", (0, 0)),
        // Not blanks that were typed.
        ("o space escape", "  a\n   \n", (1, 2)),
        ("o x escape", "  a\n  x\n", (1, 2)),
    ] {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        let shown = (text(&view, cx), cursor(&view, cx));
        assert_eq!(shown, (changed.into(), at), "{keys}");
        cx.simulate_keystrokes("u");
        cx.run_until_parked();
        assert_eq!(text(&view, cx), source, "{keys} is one change");
        cx.simulate_keystrokes("g g");
    }
}

#[gpui::test]
fn vim_ex_commands_edit_lines(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "d\n  b\nc\na\n";
    std::fs::write(dir.path().join("l.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("l.txt", 1, 2));
    vim(cx);
    for (command, changed, at) in [
        ("d", "d\nc\na\n", (1, 0)),
        ("2,3d", "d\na\n", (1, 0)),
        ("m0", "  b\nd\nc\na\n", (0, 2)),
        ("m$", "d\nc\na\n  b\n", (3, 2)),
        ("1,2m3", "c\nd\n  b\na\n", (2, 2)),
        ("m-2", "  b\nd\nc\na\n", (0, 2)),
        ("t.", "d\n  b\n  b\nc\na\n", (2, 2)),
        ("sort", "  b\na\nc\nd\n", (0, 2)),
        ("1,3sort!", "d\nc\n  b\na\n", (0, 0)),
        ("g/[bc]/d", "d\na\n", (1, 0)),
        ("v/[bc]/d", "  b\nc\n", (1, 0)),
    ] {
        cx.simulate_keystrokes(":");
        cx.simulate_input(command);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let shown = (text(&view, cx), cursor(&view, cx));
        assert_eq!(shown, (changed.into(), at), ":{command}");
        cx.simulate_keystrokes("u");
        cx.run_until_parked();
        assert_eq!(text(&view, cx), source, ":{command} is one change");
        cx.simulate_keystrokes("2 shift-g");
    }
    let status = |command: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(command);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.status.clone())
    };
    assert_eq!(status("1,3m2", cx), "lines cannot be moved into themselves");
    assert_eq!(status("m9999", cx), "", "to the last line");
    assert_eq!(text(&view, cx), "d\nc\na\n  b\n");
    assert_eq!(status("g/zz/d", cx), "not found: zz");
    assert_eq!(status("g/[bc]/d", cx), "2 lines deleted");
    cx.simulate_keystrokes("p");
    assert_eq!(text(&view, cx), "d\na\n  b\nc\n", "what `:d` deleted");
}

#[gpui::test]
fn vim_marks_follow_edits(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("m.txt"), "a\nb\nc\nd\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("m.txt", 2, 0));
    vim(cx);
    let line_of = |cx: &mut VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        let status = view.read_with(cx, |v, _| v.status.clone());
        (cursor(&view, cx).0, status)
    };
    cx.simulate_keystrokes("m c");

    // A line put above moves it down; one deleted above moves it up.
    cx.simulate_keystrokes("g g shift-o x escape");
    assert_eq!(line_of(cx, "g g ' c").0, 3);
    cx.simulate_keystrokes("g g d d");
    assert_eq!(line_of(cx, "g g ' c").0, 2);
    // `d'c` takes the lines up to it, as they are now.
    cx.simulate_keystrokes("g g j d ' c");
    assert_eq!(text(&view, cx), "a\nd\n");
    // Its line went, so it did too; undoing brings both back, and redoing takes them again.
    let (_, status) = line_of(cx, "' c");
    assert_eq!(status, "mark c is not set");
    cx.simulate_keystrokes("u");
    assert_eq!(line_of(cx, "g g ' c").0, 2);
    cx.simulate_keystrokes("ctrl-r");
    assert_eq!(line_of(cx, "' c").1, "mark c is not set");
    // A change within a line keeps it.
    cx.simulate_keystrokes("j m d x");
    assert_eq!(line_of(cx, "g g ' d").0, 1);
    // A mark set after a change stays when it is undone, moved with it, and when redone.
    cx.simulate_keystrokes("g g shift-o y escape");
    assert_eq!(text(&view, cx), "y\na\n\n");
    cx.simulate_keystrokes("j j m e");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&view, cx), "a\n\n");
    assert_eq!(line_of(cx, "g g ' e").0, 1);
    assert_eq!(line_of(cx, "g g ' d").0, 1);
    cx.simulate_keystrokes("ctrl-r");
    assert_eq!(line_of(cx, "g g ' e").0, 2);
}

#[gpui::test]
fn vim_places_follow_edits(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("p.txt"), "a\nb\nc\nd\ne\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("p.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cursor(&view, cx)
    };
    // Where jumps were made from, with a line put above them.
    run("3 shift-g shift-g g g shift-o x escape", cx);
    assert_eq!(text(&view, cx), "x\na\nb\nc\nd\ne\n");
    assert_eq!(run("ctrl-o", cx), (5, 0));
    assert_eq!(run("ctrl-o", cx), (3, 0));
    assert_eq!(run("ctrl-i", cx), (5, 0));
    assert_eq!(run("g g d d ' '", cx), (4, 0));
    assert_eq!(text(&view, cx), "a\nb\nc\nd\ne\n");

    // The lines selected last, which a change does not shorten the selection of.
    run("g g j shift-v j j > g v >", cx);
    let twice = "a\n        b\n        c\n        d\ne\n";
    assert_eq!(text(&view, cx), twice);
    run("g g shift-o x escape g v < g v < :", cx);
    assert_eq!(text(&view, cx), "x\na\nb\nc\nd\ne\n");
    cx.simulate_input("'<,'>t0");
    run("enter", cx);
    assert_eq!(text(&view, cx), "b\nc\nd\nx\na\nb\nc\nd\ne\n");
    run("u", cx);

    // The changes `g;` goes to, and where `gi` inserts.
    run("4 shift-g shift-a ! escape", cx);
    assert_eq!(text(&view, cx), "x\na\nb\nc!\nd\ne\n");
    run("g g d d", cx);
    assert_eq!(run("g ;", cx), (0, 0));
    assert_eq!(run("g ;", cx), (2, 1), "the `!`");
    run("g g g i ? escape", cx);
    assert_eq!(text(&view, cx), "a\nb\nc!?\nd\ne\n");
    // Undone and redone, it is still known where.
    run("u u ctrl-r g g", cx);
    assert_eq!(text(&view, cx), "a\nb\nc!\nd\ne\n");
    assert_eq!(run("g ;", cx), (0, 0));
    assert_eq!(run("g ;", cx), (2, 1));
    // As in vim, that line gone, `gi` inserts at the cursor.
    run("d d g g g i ? escape", cx);
    assert_eq!(text(&view, cx), "?a\nb\nd\ne\n");
}

#[gpui::test]
fn vim_swaps_ends_and_copies(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 3));
    vim(cx);
    let clipboard = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
    };

    cx.simulate_keystrokes("v e");
    assert_eq!(selected(&view, cx), "main");
    cx.simulate_keystrokes("o");
    assert_eq!(selected(&view, cx), "main");
    cx.simulate_keystrokes("h");
    assert_eq!(selected(&view, cx), " main", "the other end moves");
    cx.simulate_keystrokes("y");
    assert_eq!(clipboard(cx).as_deref(), Some(" main"));
    view.read_with(cx, |v, cx| {
        assert_eq!(v.vim_mode(cx), Some("NORMAL"));
        assert_eq!(v.status, "copied");
    });
    assert_eq!(cursor(&view, cx), (0, 2), "at the selection's start");

    cx.simulate_keystrokes("j shift-v y");
    assert_eq!(clipboard(cx).as_deref(), Some("    helper();\n"));
    assert_eq!(cursor(&view, cx), (1, 0));

    // yy and Y copy lines, from the cursor's.
    cx.simulate_keystrokes("g g 2 y y");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("fn main() {\n    helper();\n")
    );
    view.read_with(cx, |v, _| assert_eq!(v.status, "copied 2 lines"));
    cx.simulate_keystrokes("y y");
    assert_eq!(clipboard(cx).as_deref(), Some("fn main() {\n"), "one line");
    cx.simulate_keystrokes("shift-g shift-y");
    assert_eq!(clipboard(cx).as_deref(), Some("}\n"));
}

#[test]
fn a_count_on_dot_takes_the_changes_place() {
    let keys = |text: &str| -> Vec<gpui::Keystroke> {
        let text: &'static str = Box::leak(text.to_owned().into_boxed_str());
        text.split(' ')
            .map(|k| gpui::Keystroke::parse(k).unwrap())
            .collect()
    };
    let typed = |keys: Vec<gpui::Keystroke>| -> String {
        keys.iter()
            .map(|k| k.key.clone())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let with = detente_gui::vim::with_count;
    assert_eq!(typed(with(&keys("3 d w"), 2)), "2 d w");
    assert_eq!(typed(with(&keys("d 3 w"), 2)), "2 d w");
    assert_eq!(typed(with(&keys("1 2 d d"), 4)), "4 d d");
    assert_eq!(typed(with(&keys("d 0"), 2)), "2 d 0", "0 is a motion");
    assert_eq!(typed(with(&keys("\" a 3 d w"), 5)), "\" a 5 d w");
    assert_eq!(typed(with(&keys("3 \" a d w"), 5)), "\" a 5 d w");
    assert_eq!(typed(with(&keys("g shift-u 2 w"), 3)), "3 g u w");
    // Text, not a count.
    assert_eq!(typed(with(&keys("i 1 0 escape"), 2)), "2 i 1 0 escape");
    assert_eq!(typed(with(&keys("r 3"), 2)), "2 r 3");
}

#[gpui::test]
fn vim_dot_with_a_count_replaces_the_changes(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("w.txt"), "a b c d e f g h\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("w.txt", 0, 0));
    vim(cx);
    cx.simulate_keystrokes("3 d w");
    assert_eq!(text(&view, cx), "d e f g h\n");
    cx.simulate_keystrokes("2 .");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "f g h\n", "two words, not six");
}

#[gpui::test]
fn vim_operators_at_the_text_ends(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("end.txt"), "ab(c\nlast word").unwrap();
    let (view, cx) = open(cx, repo, None, at("end.txt", 0, 0));
    vim(cx);
    // A motion that fails deletes nothing, not the character under the cursor.
    cx.simulate_keystrokes("d f z d t z d %");
    assert_eq!(text(&view, cx), "ab(c\nlast word");
    cx.simulate_keystrokes("shift-g d j");
    assert_eq!(text(&view, cx), "ab(c\nlast word", "dj on the last line");

    // dw on the last word takes all of it.
    cx.simulate_keystrokes("w d w");
    assert_eq!(text(&view, cx), "ab(c\nlast ");

    // dd on the last line keeps it as a line: p puts it back below, with no blank line.
    cx.simulate_keystrokes("d d");
    assert_eq!(text(&view, cx), "ab(c");
    cx.simulate_keystrokes("p");
    assert_eq!(text(&view, cx), "ab(c\nlast ");

    // 2D deletes to the end of the next line.
    cx.simulate_keystrokes("g g l 2 shift-d");
    assert_eq!(text(&view, cx), "a");
}

#[gpui::test]
fn vim_deletes_and_changes(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    vim(cx);
    let clipboard = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
    };

    cx.simulate_keystrokes("d w");
    assert_eq!(text(&view, cx), "main() {\n    helper();\n}\n");
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("fn "),
        "what d removes is copied"
    );
    view.read_with(cx, |v, cx| {
        assert_eq!(v.vim_mode(cx), Some("NORMAL"));
        assert!(v.modified(cx));
    });

    // c deletes, then types.
    cx.simulate_keystrokes("c w");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("INSERT")));
    cx.simulate_input("start");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&view, cx), "start() {\n    helper();\n}\n");
    assert_eq!(cursor(&view, cx), (0, 4));

    // dd deletes the line, to the next line's first character that is not blank.
    cx.simulate_keystrokes("d d");
    assert_eq!(text(&view, cx), "    helper();\n}\n");
    assert_eq!(clipboard(cx).as_deref(), Some("start() {\n"));
    assert_eq!(cursor(&view, cx), (0, 4));

    // cc keeps the line's break and indentation and types in its place.
    cx.simulate_keystrokes("c c");
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&view, cx), "    x\n}\n");
    cx.simulate_keystrokes("0 d w");
    assert_eq!(text(&view, cx), "x\n}\n");

    // D and C go to the line's end; another operator cancels the waiting one.
    cx.simulate_keystrokes("d c shift-c");
    cx.simulate_input("y();");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&view, cx), "y();\n}\n");
    cx.simulate_keystrokes("0 l shift-d");
    assert_eq!(text(&view, cx), "y\n}\n");
    assert_eq!(cursor(&view, cx), (0, 0), "not after the line's end");

    // Counts before and after the operator multiply.
    cx.simulate_keystrokes("2 d 1 d");
    assert_eq!(text(&view, cx), "");
}

#[gpui::test]
fn vim_deletes_and_changes_selections(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 3));
    vim(cx);

    cx.simulate_keystrokes("v e d");
    assert_eq!(text(&view, cx), "fn () {\n    helper();\n}\n");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));

    cx.simulate_keystrokes("j shift-v j c");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("INSERT")));
    cx.simulate_input("x");
    cx.simulate_keystrokes("escape");
    assert_eq!(
        text(&view, cx),
        "fn () {\n    x\n",
        "the first line's indentation stays"
    );

    cx.simulate_keystrokes("g g shift-v j d");
    assert_eq!(text(&view, cx), "");
}

#[gpui::test]
fn vim_operators_are_for_the_work_tree(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, Some("HEAD"), at("main.rs", 0, 0));
    vim(cx);
    for keys in [
        "d d",
        "c w",
        "shift-d",
        "v d",
        "p",
        "shift-p",
        "v p",
        "> >",
        "g u u",
        "~",
        "v shift-u",
        "c i w",
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(text(&view, cx), "fn main() {\n    helper();\n}\n", "{keys}");
        view.read_with(cx, |v, cx| {
            assert_eq!(v.vim_mode(cx), Some("NORMAL"), "{keys}");
            assert_eq!(v.status, "a revision's file is read-only");
        });
    }
    // Copying changes nothing, so it works there.
    cx.simulate_keystrokes("0 y e");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("fn"));
}

#[gpui::test]
fn vim_puts_what_was_yanked_or_deleted(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    vim(cx);

    // Whole lines go below or above the cursor's line, which the cursor moves to.
    cx.simulate_keystrokes("d d p");
    assert_eq!(text(&view, cx), "    helper();\nfn main() {\n}\n");
    assert_eq!(cursor(&view, cx), (1, 0));
    cx.simulate_keystrokes("shift-p");
    assert_eq!(
        text(&view, cx),
        "    helper();\nfn main() {\nfn main() {\n}\n"
    );

    // A named register survives other yanks and deletes, and takes a count.
    cx.simulate_keystrokes("g g \" a y y d d \" a 2 p");
    assert_eq!(
        text(&view, cx),
        "fn main() {\n    helper();\n    helper();\nfn main() {\n}\n"
    );
    assert_eq!(cursor(&view, cx), (1, 4));
    cx.simulate_keystrokes("\" b p");
    view.read_with(cx, |v, _| assert_eq!(v.status, "register b is empty"));

    // Characters go after the cursor; a visual selection is replaced, and held by the register.
    cx.simulate_keystrokes("g g d w");
    assert_eq!(&text(&view, cx)[..8], "main() {");
    cx.simulate_keystrokes("v e p");
    assert_eq!(&text(&view, cx)[..8], "fn () {\n");
    cx.simulate_keystrokes("shift-p");
    assert_eq!(&text(&view, cx)[..13], "fnmain () {\n ");
    assert_eq!(cursor(&view, cx), (0, 5));
}

#[gpui::test]
fn vim_insert_keys_edit_and_ctrl_f_pages(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let mut source = String::from("one two three\n");
    source.extend((1..=200).map(|n| format!("line {n}\n")));
    std::fs::write(dir.path().join("long.txt"), &source).unwrap();
    let (view, cx) = open(cx, repo, None, at("long.txt", 0, 0));
    vim(cx);
    let line = |view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        text(view, cx).lines().next().unwrap().to_owned()
    };

    // `ctrl-w` deletes the word before the cursor, `ctrl-u` the line before it, and `ctrl-[`
    // returns to normal mode, as escape does.
    cx.simulate_keystrokes("$ a");
    cx.simulate_keystrokes("ctrl-w");
    assert_eq!(line(&view, cx), "one two ");
    cx.simulate_keystrokes("ctrl-h");
    assert_eq!(line(&view, cx), "one two");
    cx.simulate_keystrokes("ctrl-u");
    assert_eq!(line(&view, cx), "");
    cx.simulate_input("new");
    cx.simulate_keystrokes("ctrl-[");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));
    assert_eq!(line(&view, cx), "new");
    assert_eq!(cursor(&view, cx), (0, 2));

    // `ctrl-f` and `ctrl-b` move a page, the count's pages.
    cx.simulate_keystrokes("ctrl-f");
    let page = cursor(&view, cx).0;
    assert!(page > 5, "a page down: {page}");
    cx.simulate_keystrokes("g g 2 ctrl-f");
    assert_eq!(cursor(&view, cx).0, 2 * page);
}

#[gpui::test]
fn vim_pages_scroll_the_text(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source: String = (1..=100).map(|n| format!("    line {n}\n")).collect();
    std::fs::write(dir.path().join("long.txt"), &source).unwrap();
    let (view, cx) = open(cx, repo, None, at("long.txt", 0, 0));
    vim(cx);
    // The first line in view, and the cursor.
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        view.read_with(cx, |v, cx| {
            let editor = v.editor.read(cx);
            let height = f64::from(f32::from(editor.line_height().unwrap()));
            let top = (-editor.scroll_y_f64() / height).round() as usize;
            let at = editor.cursor_position();
            (top, (at.line as usize, at.character))
        })
    };
    cx.run_until_parked();
    let rows = view.read_with(cx, |v, cx| {
        let editor = v.editor.read(cx);
        let height = f32::from(editor.line_height().unwrap());
        (f32::from(editor.input_bounds().size.height) / height) as usize
    });
    assert!((10..45).contains(&rows), "{rows} rows in view");
    let half = rows / 2;

    // Half pages: the cursor keeps its place in the view and its column.
    assert_eq!(run("5 j 3 l", cx), (0, (5, 3)));
    assert_eq!(run("ctrl-d", cx), (half, (5 + half, 3)));
    assert_eq!(run("3 ctrl-d", cx), (half + 3, (8 + half, 3)));
    assert_eq!(run("3 ctrl-u", cx), (half, (5 + half, 3)));
    assert_eq!(run("ctrl-u", cx), (0, (5, 3)));
    // At the top of the file it goes on, and so it does at the end.
    assert_eq!(run("ctrl-u", cx), (0, (0, 3)));
    let (end, _) = run("shift-g", cx);
    assert!(end > 100 - rows - 3, "{end}");
    let near = 100 - half / 2;
    assert_eq!(run(&format!("{} shift-g", keys_of(near)), cx).0, end);
    assert_eq!(run("ctrl-d", cx), (end, (99, 4)));

    // Pages: two lines stay in view, with the cursor on the first line in it, or on the last on the
    // way up.
    let page = rows - 2;
    assert_eq!(run("g g ctrl-f", cx), (page, (page, 4)));
    assert_eq!(run("ctrl-b", cx), (0, (rows - 1, 4)));
    assert_eq!(run("ctrl-b", cx), (0, (rows - 1, 4)));
    assert_eq!(run("5 0 shift-g z z ctrl-e", cx).1.0, 49);
    let (top, _) = run("ctrl-y", cx);
    let (over, at) = run("ctrl-f", cx);
    assert_eq!(over, top + page);
    assert!(at.0 == over || at.0 == over + 1, "{at:?} in the first line");
    // At the end it goes to the last line, and the text as far up as the editor has it.
    let (top, at) = run("9 ctrl-f", cx);
    assert!(top >= end, "{top}");
    assert_eq!(at, (99, 4));
    assert_eq!(run("ctrl-d", cx), (top, (99, 4)));

    // A selection goes with the cursor. An operator is dropped: these are no motions.
    run("g g 0 v ctrl-d", cx);
    view.read_with(cx, |v, cx| {
        let selected = v.editor.read(cx).selected_range();
        let lines = source[selected].matches('\n').count();
        assert_eq!(lines, half);
        assert_eq!(v.vim_mode(cx), Some("VISUAL"));
    });
    run("escape g g d ctrl-d", cx);
    run("g g d ctrl-f", cx);
    assert_eq!(text(&view, cx), source);
    assert_eq!(run("j", cx), (0, (1, 4)));
}

/// The keys that type `count`.
fn keys_of(count: usize) -> String {
    let digits: Vec<String> = count.to_string().chars().map(String::from).collect();
    digits.join(" ")
}

#[gpui::test]
fn vim_edit_keys_undo_and_repeat(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "alpha beta gamma delta\n    second line\nthird\n";
    std::fs::write(dir.path().join("edit.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("edit.txt", 0, 0));
    vim(cx);
    let lines = |view: &Entity<CodeView>, cx: &mut VisualTestContext| -> Vec<String> {
        cx.run_until_parked();
        text(view, cx).lines().map(str::to_owned).collect()
    };

    // `x` deletes, `u` undoes, `ctrl-r` redoes, and `.` repeats with the count it had.
    cx.simulate_keystrokes("x");
    assert_eq!(lines(&view, cx)[0], "lpha beta gamma delta");
    cx.simulate_keystrokes("u");
    assert_eq!(lines(&view, cx)[0], "alpha beta gamma delta");
    cx.simulate_keystrokes("ctrl-r");
    assert_eq!(lines(&view, cx)[0], "lpha beta gamma delta");
    cx.simulate_keystrokes("u 3 x");
    assert_eq!(lines(&view, cx)[0], "ha beta gamma delta");
    cx.simulate_keystrokes(".");
    assert_eq!(lines(&view, cx)[0], "beta gamma delta");
    // An undo is not a change to repeat: `.` repeats the `3x` still.
    cx.simulate_keystrokes("u .");
    assert_eq!(lines(&view, cx)[0], "beta gamma delta");

    // `cw` and what was typed, repeated on the next word.
    cx.simulate_keystrokes("c w N E W escape w .");
    assert_eq!(lines(&view, cx)[0], "NEW NEW delta");
    assert_eq!(cursor(&view, cx), (0, 6));

    // `r`, `X`, `s`, and `J`.
    cx.simulate_keystrokes("0 2 r z");
    assert_eq!(lines(&view, cx)[0], "zzW NEW delta");
    cx.simulate_keystrokes("$ X");
    assert_eq!(lines(&view, cx)[0], "zzW NEW dela");
    cx.simulate_keystrokes("0 s Y escape");
    assert_eq!(lines(&view, cx)[0], "YzW NEW dela");
    cx.simulate_keystrokes("shift-j");
    assert_eq!(lines(&view, cx)[0], "YzW NEW dela second line");

    // `o` and `O` open indented lines; `A` and `I` insert at the line's ends; `S` changes
    // the line keeping its indentation.
    cx.simulate_keystrokes("j o n e x t escape");
    assert_eq!(lines(&view, cx)[1..], ["third", "next"]);
    cx.simulate_keystrokes("shift-o p r e v escape");
    assert_eq!(lines(&view, cx)[1..], ["third", "prev", "next"]);
    cx.simulate_keystrokes("shift-a ! escape shift-i # escape");
    assert_eq!(lines(&view, cx)[2], "#prev!");
    cx.simulate_keystrokes("shift-s a l l escape");
    assert_eq!(lines(&view, cx)[2], "all");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));
    // An indented line keeps its indentation; the register has all of it.
    cx.simulate_keystrokes("shift-i space space escape shift-s b escape");
    assert_eq!(lines(&view, cx)[2], "  b");
    cx.simulate_keystrokes("p");
    assert_eq!(lines(&view, cx)[2..4], ["  b", "  all"]);
    cx.simulate_keystrokes("k k c c t w o escape");
    assert_eq!(lines(&view, cx)[1..3], ["two", "  b"], "none to keep");
}

#[gpui::test]
fn vim_edit_keys_leave_a_revisions_file_alone(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, Some("HEAD"), at("main.rs", 0, 0));
    vim(cx);
    let before = text(&view, cx);
    cx.simulate_keystrokes("x r z o shift-j shift-a");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), before);
    view.read_with(cx, |v, cx| {
        assert_eq!(v.vim_mode(cx), Some("NORMAL"));
        assert_eq!(v.status, "a revision's file is read-only");
    });
}

#[gpui::test]
fn vim_motions_find_words_and_jump_for_operators(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "let a.b = f(x, y) + g(z);\nsecond line here\nthird\nfourth\n";
    std::fs::write(dir.path().join("m.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("m.txt", 0, 0));
    vim(cx);
    let first = |view: &Entity<CodeView>, cx: &mut VisualTestContext| -> String {
        cx.run_until_parked();
        text(view, cx).lines().next().unwrap_or_default().to_owned()
    };
    for (keys, expected) in [
        ("shift-w", (0, 4)),
        ("shift-w", (0, 8)),
        ("shift-b", (0, 4)),
        ("shift-e", (0, 6)),
        ("g e", (0, 5)),
        ("g shift-e", (0, 2)),
        ("0 f (", (0, 11)),
        (";", (0, 21)),
        (",", (0, 11)),
        ("t )", (0, 15)),
        ("0 2 f (", (0, 21)),
        ("0 3 f (", (0, 0)),
        ("$ shift-f (", (0, 21)),
        ("shift-t f", (0, 11)),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(cursor(&view, cx), expected, "after {keys}");
    }
    // Operators over finds: `dt)` keeps the `)`, `df,` takes the `,`.
    cx.simulate_keystrokes("0 f x d t )");
    assert_eq!(first(&view, cx), "let a.b = f() + g(z);");
    cx.simulate_keystrokes("u 0 f x d f ,");
    assert_eq!(first(&view, cx), "let a.b = f( y) + g(z);");
    cx.simulate_keystrokes("u");

    // Searches and marks are motions too: `d/` deletes up to what it finds, `d'a` whole lines.
    cx.simulate_keystrokes("0 d / s e c");
    cx.simulate_keystrokes("enter");
    assert_eq!(first(&view, cx), "second line here");
    cx.simulate_keystrokes("u g g");
    cx.simulate_keystrokes("j j m a g g d ' a");
    assert_eq!(first(&view, cx), "fourth");
    cx.simulate_keystrokes("u g g w y ` a");
    view.read_with(cx, |v, _| assert_eq!(v.status, "copied 2 lines"));
}

#[gpui::test]
fn vim_screen_lines_scroll_and_reselect(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source: String = (1..=300).map(|n| format!("line {n}\n")).collect();
    std::fs::write(dir.path().join("long.txt"), &source).unwrap();
    let (view, cx) = open(cx, repo, None, at("long.txt", 0, 0));
    vim(cx);
    cx.run_until_parked();
    let first_in_view = |view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, cx| {
            // The first line wholly in view, from the scroll offset (the layout's rows include
            // one above it).
            let editor = v.editor.read(cx);
            let height = f64::from(f32::from(editor.line_height().unwrap()));
            (-editor.scroll_y_f64() / height).round() as usize
        })
    };

    cx.simulate_keystrokes("shift-l");
    let (bottom, _) = cursor(&view, cx);
    assert!(bottom > 5, "L: the last line in view, {bottom}");
    cx.simulate_keystrokes("shift-m");
    let (middle, _) = cursor(&view, cx);
    assert!(middle > 0 && middle < bottom, "M: between, {middle}");
    cx.simulate_keystrokes("shift-h");
    assert_eq!(cursor(&view, cx), (0, 0), "H");
    cx.simulate_keystrokes("3 shift-h");
    assert_eq!(cursor(&view, cx), (2, 0), "3H: the third line in view");

    // zt puts the cursor's line at the top, zb at the bottom, zz in the middle.
    cx.simulate_keystrokes("1 0 0 shift-g z t");
    assert_eq!(first_in_view(&view, cx), 99);
    cx.simulate_keystrokes("z b");
    let top = first_in_view(&view, cx);
    assert!(top < 99, "zb scrolls the line to the bottom, {top}");
    cx.simulate_keystrokes("z z");
    let top = first_in_view(&view, cx);
    assert!(
        top < 99 && top > 99 - bottom as usize,
        "zz: the middle, {top}"
    );
    assert_eq!(cursor(&view, cx), (99, 0), "the cursor stays");

    // gv selects the last visual selection again.
    cx.simulate_keystrokes("g g v l l escape j g v");
    cx.run_until_parked();
    view.read_with(cx, |v, cx| {
        assert_eq!(v.vim_mode(cx), Some("VISUAL"));
        assert_eq!(v.editor.read(cx).selected_range(), 0..3);
    });
    // dL deletes to the last line in view, whole lines.
    cx.simulate_keystrokes("escape g g d shift-l");
    cx.run_until_parked();
    let left = text(&view, cx);
    assert!(
        left.starts_with(&format!("line {}\n", bottom + 2)),
        "{}",
        &left[..20]
    );
}

#[gpui::test]
fn vim_paragraph_and_tag_objects(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "one\ntwo\n\nthree\n<a><b>x</b> y</a>\n";
    std::fs::write(dir.path().join("p.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("p.txt", 0, 0));
    vim(cx);
    let after = |keys: &str, view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        let text = text(view, cx);
        cx.simulate_keystrokes("u");
        cx.run_until_parked();
        text
    };
    assert_eq!(after("j d i p", &view, cx), "\nthree\n<a><b>x</b> y</a>\n");
    assert_eq!(after("d a p", &view, cx), "three\n<a><b>x</b> y</a>\n");
    cx.simulate_keystrokes("y a p");
    view.read_with(cx, |v, _| assert_eq!(v.status, "copied 3 lines"));
    cx.simulate_keystrokes("g g v i p");
    cx.run_until_parked();
    view.read_with(cx, |v, cx| {
        assert_eq!(v.vim_mode(cx), Some("VISUAL LINE"));
        assert_eq!(v.editor.read(cx).selected_range(), 0..8);
    });
    cx.simulate_keystrokes("escape");
    // On `x`, inside the `<b>`; then out to the `<a>` with a count.
    let x = source.find('x').unwrap();
    let to_x = format!("5 shift-g 0 {} l", x - source.find("<a>").unwrap());
    cx.simulate_keystrokes(&to_x);
    assert_eq!(
        after("d i t", &view, cx),
        "one\ntwo\n\nthree\n<a><b></b> y</a>\n"
    );
    assert_eq!(after("d a t", &view, cx), "one\ntwo\n\nthree\n<a> y</a>\n");
    assert_eq!(after("c 2 i t", &view, cx), "one\ntwo\n\nthree\n<a></a>\n");
}

#[gpui::test]
fn vim_ex_commands_write_and_substitute(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let file = dir.path().join("s.txt");
    std::fs::write(&file, "a a\nb a\nc a\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("s.txt", 0, 0));
    vim(cx);
    let ex = |command: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(command);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    // A line past the end goes to the last one, not the empty one after its line break.
    ex("99", cx);
    assert_eq!(cursor(&view, cx), (2, 0));
    ex("s/a/x/", cx);
    assert_eq!(text(&view, cx), "a a\nb a\nc x\n");
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    ex("1", cx);
    // `\r` breaks the line, as in vim.
    ex("s/ /\\r/", cx);
    assert_eq!(text(&view, cx), "a\na\nb a\nc a\n");
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    ex("1", cx);
    ex("s/a/x/", cx);
    assert_eq!(text(&view, cx), "x a\nb a\nc a\n");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.status, "1 line changed");
        assert_eq!(v.vim_mode(cx), Some("NORMAL"));
    });
    ex("%s/a/y/g", cx);
    assert_eq!(text(&view, cx), "x y\nb y\nc y\n");
    view.read_with(cx, |v, _| assert_eq!(v.status, "3 lines changed"));
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "x a\nb a\nc a\n", "one change to undo");
    // From visual line mode, over its lines.
    cx.simulate_keystrokes("j shift-v j");
    cx.simulate_keystrokes(":");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.vim_search.read(cx).value(), "'<,'>")
    });
    cx.simulate_input("s/\\w$/[&]/");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "x a\nb [a]\nc [a]\n");
    ex("s/zzz/q/", cx);
    view.read_with(cx, |v, _| assert_eq!(v.status, "not found: zzz"));
    ex("e other", cx);
    view.read_with(cx, |v, _| assert_eq!(v.status, "no file other"));
    // `:q` keeps unsaved edits; `:w` writes them.
    ex("q", cx);
    view.read_with(cx, |v, _| {
        assert!(v.status.contains("unsaved edits"), "{}", v.status)
    });
    ex("w", cx);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "x a\nb [a]\nc [a]\n"
    );
    ex("3", cx);
    assert_eq!(cursor(&view, cx), (2, 0));
}

#[gpui::test]
fn vim_ranges_count_lines_from_marks_and_the_cursor(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source: String = (1..=10).map(|n| format!("{n}\n")).collect();
    std::fs::write(dir.path().join("n.txt"), &source).unwrap();
    let (view, cx) = open(cx, repo, None, at("n.txt", 1, 0));
    vim(cx);
    // Marks `a` and `b` on the lines 2 and 6, and the cursor on 4.
    cx.simulate_keystrokes("m a 4 j m b 2 k");
    cx.run_until_parked();
    let mut ex = |command: &str| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(command);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let status = view.read_with(cx, |v, _| v.status.clone());
        let (new, line) = (text(&view, cx), cursor(&view, cx).0 + 1);
        cx.simulate_keystrokes("u 4 shift-g");
        cx.run_until_parked();
        let left: Vec<String> = (source.lines())
            .filter(|n| !new.lines().any(|line| line == *n))
            .map(String::from)
            .collect();
        (left.join(" "), line, status)
    };
    for (command, deleted) in [
        (".,+3d", "4 5 6 7"),
        ("'a,'b-1d", "2 3 4 5"),
        ("$-1,$d", "9 10"),
        (",+1d", "4 5"),
        ("9,d", "4 5 6 7 8 9"),
        ("100-95d", "5"),
        ("$s/10/x/", "10"),
    ] {
        assert_eq!(ex(command).0, deleted, "{command}");
    }
    for (command, why) in [
        (".,+100d", "no such line"),
        ("-9d", "no such line"),
        ("'c,.d", "mark c is not set in this file"),
        ("'<,.d", "no visual selection"),
    ] {
        assert_eq!(ex(command), (String::new(), 4, why.to_owned()), "{command}");
    }
    // Alone, a range goes to its last line.
    for (command, line) in [("+3", 7), ("$", 10), ("'a", 2), ("'a,'b-1", 5), ("$-2", 8)] {
        assert_eq!(ex(command).1, line, "{command}");
    }
}

#[gpui::test]
fn vim_ctrl_r_types_a_register_in_insert_mode(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "one two\nthree\n";
    std::fs::write(dir.path().join("r.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("r.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(&view, cx)
    };
    run("\" a y i w w \" b y y", cx);
    assert_eq!(run("shift-a ctrl-r a !", cx), "one twoone!\nthree\n");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("INSERT")));
    // One change with the rest typed, which `.` makes again.
    assert_eq!(run("escape j .", cx), "one twoone!\nthreeone!\n");
    assert_eq!(run("u u", cx), source);
    // Whole lines with their line break; `\"` is the last yank's.
    let twice = "one twoone two\n\nthree\n";
    assert_eq!(run("g g shift-a ctrl-r b escape", cx), twice);
    assert_eq!(run("u", cx), source);
    assert_eq!(run("g g shift-a ctrl-r \" escape", cx), twice);
    assert_eq!(run("u", cx), source);

    // Escape, a register with nothing, and what is none leave it in insert mode.
    run("g g 0 i ctrl-r escape", cx);
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("INSERT")));
    assert_eq!(run("ctrl-r z", cx), source);
    view.read_with(cx, |v, _| assert_eq!(v.status, "register z is empty"));
    assert_eq!(run("ctrl-r & x", cx), format!("x{source}"));
    run("escape u", cx);

    // In replace mode it goes over the characters, which backspace puts back.
    assert_eq!(run("0 shift-r x ctrl-r a", cx), "xonetwo\nthree\n");
    assert_eq!(run("backspace backspace", cx), "xoe two\nthree\n");
    assert_eq!(run("backspace backspace", cx), source);
}

#[gpui::test]
fn vim_substitute_asks_at_each_match(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = format!("a a a\nb\n  a a\n{}a\n", "c\n".repeat(200));
    std::fs::write(dir.path().join("s.txt"), &source).unwrap();
    let (view, cx) = open(cx, repo, None, at("s.txt", 1, 0));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(&view, cx).replace(&"c\n".repeat(200), "...\n")
    };
    let ex = |command: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(command);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    let asked = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            (v.vim_question()).map(|question| (question, v.editor.read(cx).selected_range()))
        })
    };
    let status = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.status.clone());
    let question = |at: usize| format!("replace with \"x\"? ({at} of 6)");
    let same = "a a a\nb\n  a a\n...\na\n";

    // The matches are asked about one after another, each selected; other keys are no answer.
    ex("%s/a/x/gc", cx);
    assert_eq!(asked(cx), Some((question(1), 0..1)));
    assert_eq!(run("j shift-y", cx), same);
    assert_eq!(asked(cx), Some((question(1), 0..1)));
    assert_eq!(run("y", cx), "x a a\nb\n  a a\n...\na\n");
    assert_eq!(asked(cx), Some((question(2), 2..3)));
    assert_eq!(run("n", cx), "x a a\nb\n  a a\n...\na\n");
    assert_eq!(asked(cx), Some((question(3), 4..5)));
    // All the rest, with the cursor on the last line changed, and all of it one change.
    assert_eq!(run("a", cx), "x a x\nb\n  x x\n...\nx\n");
    assert_eq!(asked(cx), None);
    assert_eq!(cursor(&view, cx), (203, 0));
    assert_eq!(status(cx), "3 lines changed");
    assert_eq!(run("u", cx), same);
    assert_eq!(run("ctrl-r", cx), "x a x\nb\n  x x\n...\nx\n");
    assert_eq!(run("u", cx), same);

    // `q` and escape stop at the match asked about; `l` replaces it first.
    ex("%s/a/x/gc", cx);
    assert_eq!(run("y y y n q", cx), "x x x\nb\n  a a\n...\na\n");
    assert_eq!(cursor(&view, cx), (2, 4));
    assert_eq!(status(cx), "1 line changed");
    assert_eq!(run("u", cx), same);
    ex("%s/a/x/gc", cx);
    assert_eq!(run("n escape", cx), same);
    assert_eq!((asked(cx), cursor(&view, cx)), (None, (0, 2)));
    ex("%s/a/x/gc", cx);
    assert_eq!(run("n l", cx), "a x a\nb\n  a a\n...\na\n");
    assert_eq!((asked(cx), cursor(&view, cx)), (None, (0, 0)));
    assert_eq!(run("u", cx), same);

    // Without `g` it asks about the first in each line. One further down comes into view.
    ex("%s/a/xy/c", cx);
    assert_eq!(run("n y", cx), "a a a\nb\n  xy a\n...\na\n");
    let last = source.len() + 1 - 2;
    assert_eq!(asked(cx).unwrap().1, last..last + 1);
    let rows = view.read_with(cx, |v, cx| v.editor.read(cx).visible_row_range());
    assert!(rows.unwrap().contains(&203));
    // Breaks put in lines move the matches after them.
    run("q u", cx);
    ex("1,3s/a/\\r-/gc", cx);
    assert_eq!(run("n y y y", cx), "a \n- \n-\nb\n  \n- a\n...\na\n");
    assert_eq!(run("q", cx), "a \n- \n-\nb\n  \n- a\n...\na\n");
    assert_eq!(run("u", cx), same);

    // `g&` asks as the last one did, and `&` does not.
    run("g g", cx);
    ex("s/a/x/gc", cx);
    run("q", cx);
    assert_eq!(run("g & n y q", cx), "a x a\nb\n  a a\n...\na\n");
    assert_eq!(run("&", cx), "x x a\nb\n  a a\n...\na\n");
    run("u u", cx);
    // Not a change for `.`: that is still the `x` before it.
    run("j x u", cx);
    ex("%s/a/x/gc", cx);
    run("n q", cx);
    assert_eq!(run(".", cx), "a  a\nb\n  a a\n...\na\n");
}

#[gpui::test]
fn vim_substitute_stops_asking_once_the_text_is_another(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("s.txt"), "a\na\n").unwrap();
    std::fs::write(dir.path().join("other.txt"), "a\na\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("s.txt", 0, 0));
    vim(cx);
    let ask = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input("%s/a/x/c");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert!(view.read_with(cx, |v, _| v.vim_question().is_some()));
    };
    ask(cx);
    view.update_in(cx, |v, window, cx| {
        (v.editor).update(cx, |state, cx| state.set_value("b\na\n", window, cx));
    });
    cx.simulate_keystrokes("y");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "b\na\n");
    view.read_with(cx, |v, _| {
        assert_eq!(v.vim_question(), None);
        assert!(v.status.starts_with("the text changed"), "{}", v.status);
    });
    // Another file shown in its place.
    ask(cx);
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("other.txt", 0, 0), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.vim_question()), None);
}

#[gpui::test]
fn vim_insert_ctrl_o_runs_one_command(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("o.txt"), "one two\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("o.txt", 0, 0));
    vim(cx);
    cx.simulate_keystrokes("$ a");
    cx.simulate_keystrokes("ctrl-o");
    cx.run_until_parked();
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("(INSERT)")));
    cx.simulate_keystrokes("0");
    cx.run_until_parked();
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("INSERT")));
    cx.simulate_input("!");
    // An operator and its motion are one command.
    cx.simulate_keystrokes("ctrl-o d w");
    cx.run_until_parked();
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("INSERT")));
    cx.simulate_input("?");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "!?two\n");
}

#[gpui::test]
fn vim_comment_and_reindent(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    // `b` is not indented, `}` too much.
    std::fs::write(dir.path().join("c.rs"), "fn a() {\nb();\n    c();\n    }\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("c.rs", 0, 0));
    vim(cx);
    let run = |keys: &str, view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(view, cx)
    };
    assert_eq!(
        run("g g = shift-g", &view, cx),
        "fn a() {\n    b();\n    c();\n}\n"
    );
    assert_eq!(
        run("j g c c", &view, cx),
        "fn a() {\n    // b();\n    c();\n}\n"
    );
    assert_eq!(
        run("g c j", &view, cx),
        "fn a() {\n    // // b();\n    // c();\n}\n"
    );
    assert_eq!(run("u u", &view, cx), "fn a() {\n    b();\n    c();\n}\n");
    assert_eq!(
        run("shift-v j g c", &view, cx),
        "fn a() {\n    // b();\n    // c();\n}\n"
    );
    assert_eq!(
        run("g c j", &view, cx),
        "fn a() {\n    b();\n    c();\n}\n",
        "back in"
    );
    run("0 i space space escape", &view, cx);
    assert_eq!(run("= =", &view, cx), "fn a() {\n    b();\n    c();\n}\n");
}

#[gpui::test]
fn vim_repeats_a_change_whose_keys_start_with_g(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "ONE TWO\nTHREE\n\nFOUR\nFIVE\n";
    std::fs::write(dir.path().join("r.rs"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("r.rs", 0, 0));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(&view, cx)
    };
    let commented = "// ONE TWO\n// THREE\n\nFOUR\nFIVE\n";
    assert_eq!(run("g c c j .", cx), commented);
    assert_eq!(run("u u", cx), source);
    assert_eq!(run("g c i p", cx), commented);
    assert_eq!(
        run("shift-g .", cx),
        "// ONE TWO\n// THREE\n\n// FOUR\n// FIVE\n"
    );
    assert_eq!(run("u u", cx), source);
    assert_eq!(run("g g 0 g u w w .", cx), "one two\nTHREE\n\nFOUR\nFIVE\n");
}

#[gpui::test]
fn vim_comment_needs_a_known_file_type(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("c.unknown"), "x\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("c.unknown", 0, 0));
    vim(cx);
    cx.simulate_keystrokes("g c c");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "x\n");
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "no comment known for c.unknown")
    });
}

#[gpui::test]
fn vim_macros_record_and_play(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("m.txt"), "a\nb\nc\nd\nef\nf\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("m.txt", 0, 0));
    vim(cx);
    cx.simulate_keystrokes("q q");
    let recording = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.vim_recording(cx));
    assert_eq!(recording(cx).as_deref(), Some("recording @q"));
    cx.simulate_keystrokes("shift-a ; escape j q");
    cx.run_until_parked();
    assert_eq!(recording(cx), None);
    view.read_with(cx, |v, _| assert_eq!(v.status, "recorded @q"));
    assert_eq!(text(&view, cx), "a;\nb\nc\nd\nef\nf\n");
    cx.simulate_keystrokes("@ q");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "a;\nb;\nc\nd\nef\nf\n");
    cx.simulate_keystrokes("2 @ @");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "a;\nb;\nc;\nd;\nef\nf\n");
    // A search typed in a macro is in it.
    cx.simulate_keystrokes("q w / f");
    cx.simulate_keystrokes("enter x q g g @ w");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "a;\nb;\nc;\nd;\ne\n\n");
    cx.simulate_keystrokes("@ z");
    view.read_with(cx, |v, _| assert_eq!(v.status, "no macro in @z"));
}

#[gpui::test]
fn vim_macros_type_each_key_once_the_one_before_is_done(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "abcdef\n".repeat(5);
    std::fs::write(dir.path().join("m.txt"), &source).unwrap();
    let (view, cx) = open(cx, repo, None, at("m.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(&view, cx)
    };
    let keys_of = |name: char, cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.global::<detente_gui::vim::Shared>().macros[&name].len())
    };
    // An ex command, entered before the key after it.
    run("q e : s / a / X enter j q", cx);
    assert_eq!(run("2 @ e", cx), "Xbcdef\nXbcdef\nXbcdef\nabcdef\nabcdef\n");
    run("u u u g g", cx);
    // `.` in its place, and typed again when the macro is: only the `.` is recorded.
    run("q r x . j 0 q", cx);
    assert_eq!(keys_of('r', cx), 4);
    assert_eq!(run("@ r", cx), "cdef\ncdef\nabcdef\nabcdef\nabcdef\n");
    // A macro in a macro, up to the motion that fails on the last line.
    run("q s @ r $ x 0 q", cx);
    assert_eq!(keys_of('s', cx), 5);
    assert_eq!(run("1 0 0 @ s", cx), "cdef\ncdef\ncdef\ncde\ncde\n");
}

#[gpui::test]
fn what_fails_ends_a_vim_macro_and_a_repeated_change(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("m.txt"), "ab)\ncd\nef\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("m.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(&view, cx)
    };
    // `f)` finds nothing on the second line, so what was typed after it is not.
    run("c f ) d d escape", cx);
    assert_eq!(run("j .", cx), "dd\ncd\nef\n");
    // Nor after a search that finds nothing.
    run("q q / d enter x q", cx);
    assert_eq!(run("3 @ q", cx), "\nc\nef\n");
    view.read_with(cx, |v, _| assert_eq!(v.status, "not found: d"));
    // One that plays itself ends on the last line.
    assert_eq!(run("g g q w shift-i - escape j @ w q", cx), "-\nc\nef\n");
    assert_eq!(run("@ w", cx), "-\n-c\n-ef\n");
}

#[gpui::test]
fn vim_block_visual_mode(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "abcdef\nab\nabcdef\nabcdef\n";
    std::fs::write(dir.path().join("b.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("b.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(view, cx)
    };
    run("l ctrl-v j j l l", &view, cx);
    view.read_with(cx, |v, cx| {
        assert_eq!(v.vim_mode(cx), Some("VISUAL BLOCK"));
        assert_eq!(v.vim_block_fills(), [1..4, 8..9, 11..14]);
    });
    assert_eq!(run("d", &view, cx), "aef\na\naef\nabcdef\n");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.vim_mode(cx), Some("NORMAL"));
        assert!(v.vim_block_fills().is_empty(), "the fills go with the mode");
    });
    assert_eq!(cursor(&view, cx), (0, 1));
    assert_eq!(run("u", &view, cx), source);

    // `I` and `A` type on each line; `A` fills a short line to the block's edge.
    run("g g 0 l ctrl-v j j shift-i X Y", &view, cx);
    assert_eq!(
        run("escape", &view, cx),
        "aXYbcdef\naXYb\naXYbcdef\nabcdef\n"
    );
    assert_eq!(run("u", &view, cx), source, "one change");
    run("g g 0 l ctrl-v j j l shift-a !", &view, cx);
    assert_eq!(run("escape", &view, cx), "abc!def\nab !\nabc!def\nabcdef\n");
    run("u g g 0 ctrl-v j c Z", &view, cx);
    assert_eq!(run("escape", &view, cx), "Zbcdef\nZb\nabcdef\nabcdef\n");
    assert_eq!(run("u", &view, cx), source);

    // `$` reaches each line's end, `j` keeps it, and `A` then appends at each end.
    run("g g 0 l ctrl-v j $ j", &view, cx);
    view.read_with(cx, |v, _| {
        assert_eq!(v.vim_block_fills(), [1..6, 8..9, 11..16]);
    });
    run("shift-a ;", &view, cx);
    assert_eq!(
        run("escape", &view, cx),
        "abcdef;
ab;
abcdef;
abcdef
"
    );
    assert_eq!(run("u", &view, cx), source);
    // Another motion across the line ends it.
    run("g g 0 l ctrl-v j $ h", &view, cx);
    view.read_with(cx, |v, _| assert_eq!(v.vim_block_fills(), [0..2, 7..9]));
    run("escape", &view, cx);

    // Case, and copying.
    assert_eq!(
        run("g g 0 ctrl-v j j l shift-u", &view, cx),
        "ABcdef\nAB\nABcdef\nabcdef\n"
    );
    run("u ctrl-v j l y", &view, cx);
    view.read_with(cx, |v, _| assert_eq!(v.status, "copied block"));
    // `gv` selects the block again.
    run("g v", &view, cx);
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("VISUAL BLOCK")));

    // `p` over a block: a block goes in its place, and a word in each line's part.
    run("escape g g 0 ctrl-v j l y", &view, cx);
    assert_eq!(
        run("g g j j 0 l l ctrl-v j l p", &view, cx),
        "abcdef\nab\nababef\nababef\n"
    );
    assert_eq!(run("u", &view, cx), source);
    run("g g 0 y w j j 0 l ctrl-v j l", &view, cx);
    assert_eq!(run("p", &view, cx), "abcdef\nab\naabcdefdef\naabcdefdef\n");
    assert_eq!(run("u", &view, cx), source);
}

#[gpui::test]
fn the_status_line_shows_the_cursor(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("main.rs", 1, 4));
    let position = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, cx| v.position_text(cx))
    };
    assert_eq!(position(cx), "Ln 2, Col 5");
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "", "no message of where it opened");
        let kind = detente_gui::chrome::FileKind {
            language: "Rust",
            crlf: false,
        };
        assert_eq!(v.kind, kind, "its language and line ending follow");
    });
    vim(cx);
    cx.simulate_keystrokes("l l");
    assert_eq!(position(cx), "Ln 2, Col 7");
    cx.simulate_keystrokes("v l l");
    assert_eq!(position(cx), "Ln 2, Col 9 (3 selected)");
    cx.simulate_keystrokes("escape shift-v");
    assert_eq!(position(cx), "Ln 2, Col 9 (1 line selected)");
    cx.simulate_keystrokes("k");
    assert_eq!(position(cx), "Ln 1, Col 9 (2 lines selected)");
}

#[test]
fn find_summaries_count_names_lines_and_files() {
    use detente_gui::code::{find_summary, matches_in};
    assert_eq!(find_summary(0, 100, 23, 100), "100+ lines in 23 files");
    assert_eq!(
        find_summary(2, 1, 1, 100),
        "2 files named, 1 line in 1 file"
    );
    assert_eq!(find_summary(1, 0, 0, 100), "1 file named");
    assert_eq!(find_summary(0, 0, 0, 100), "No matches");
    assert_eq!(
        matches_in("Find the find", "find"),
        [0..4, 9..13],
        "case ignored"
    );
    assert_eq!(
        matches_in("Find the find", "Find"),
        vec![(0..4)],
        "unless typed"
    );
    assert!(
        matches_in("x", "x").is_empty(),
        "one character matches only paths"
    );
}

#[test]
fn identifiers_match_as_whole_words() {
    use detente_gui::code::word_matches;
    assert_eq!(word_matches("u32 -> u32", "u32"), [0..3, 7..10]);
    assert!(word_matches("u320 xu32", "u32").is_empty());
    assert!(word_matches("U32", "u32").is_empty(), "as typed");
}

#[gpui::test]
fn vim_blocks_put_down_a_column(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("b.txt"), "abc\nabc\nx\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("b.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(view, cx)
    };
    // Copy the `bc` column of the first two lines, then put it after the first column.
    run("l ctrl-v j l y", &view, cx);
    assert_eq!(run("g g 0 p", &view, cx), "abcbc\nabcbc\nx\n");
    assert_eq!(cursor(&view, cx), (0, 1));
    assert_eq!(run("u", &view, cx), "abc\nabc\nx\n", "one change");
    // Before the cursor, adding lines past the end.
    assert_eq!(run("j j shift-p", &view, cx), "abc\nabc\nbcx\nbc\n");
    // A short line is filled with spaces to the column.
    assert_eq!(run("u g g j $ p", &view, cx), "abc\nabcbc\nx  bc\n");
    // A delete in block mode keeps a block too.
    run("u g g 0 ctrl-v j d", &view, cx);
    assert_eq!(text(&view, cx), "bc\nbc\nx\n");
    assert_eq!(run("$ p", &view, cx), "bca\nbca\nx\n");
}

#[gpui::test]
fn vim_numbers_joins_and_puts_that_move(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("n.txt"), "x = 9;\nv1\nv2\n  end\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("n.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(view, cx)
    };
    assert_eq!(run("ctrl-a", &view, cx), "x = 10;\nv1\nv2\n  end\n");
    assert_eq!(cursor(&view, cx), (0, 5), "on the number's end");
    assert_eq!(run("1 2 ctrl-x", &view, cx), "x = -2;\nv1\nv2\n  end\n");
    assert_eq!(run(".", &view, cx), "x = -14;\nv1\nv2\n  end\n", "repeats");
    // In visual mode, each line's first number.
    assert_eq!(
        run("j shift-v j ctrl-a", &view, cx),
        "x = -14;\nv2\nv3\n  end\n"
    );
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));
    // In block visual mode, numbers in the block's columns only: not line 1's `-14`.
    assert_eq!(
        run("g g 0 ctrl-v j j l ctrl-a", &view, cx),
        "x = -14;\nv3\nv4\n  end\n"
    );
    assert_eq!(run("u", &view, cx), "x = -14;\nv2\nv3\n  end\n");
    // `gJ` keeps the blanks.
    assert_eq!(run("j g shift-j", &view, cx), "x = -14;\nv2\nv3  end\n");
    // `gp` leaves the cursor after the text put.
    run("g g y y", &view, cx);
    assert_eq!(run("g p", &view, cx), "x = -14;\nx = -14;\nv2\nv3  end\n");
    assert_eq!(cursor(&view, cx), (2, 0));
    run("u g g 0 y l", &view, cx);
    assert_eq!(run("g shift-p", &view, cx), "xx = -14;\nv2\nv3  end\n");
    assert_eq!(cursor(&view, cx), (0, 1));
}

#[gpui::test]
fn vim_change_list_insert_again_and_repeated_substitutes(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(
        dir.path().join("c.txt"),
        "one a a\ntwo\nthree a a\nfoo foobar\n",
    )
    .unwrap();
    let (view, cx) = open(cx, repo, None, at("c.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(view, cx)
    };
    let ex = |command: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(command);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    // Two changes, then `g;` back through them and `g,` forward.
    run("j shift-a", &view, cx);
    cx.simulate_input("!");
    run("escape j j 0 x", &view, cx);
    run("g g", &view, cx);
    run("g ;", &view, cx);
    assert_eq!(cursor(&view, cx), (3, 0), "the last change");
    run("g ;", &view, cx);
    assert_eq!(cursor(&view, cx), (1, 3), "the one before");
    run("g ;", &view, cx);
    view.read_with(cx, |v, _| assert_eq!(v.status, "at the oldest change"));
    run("g ,", &view, cx);
    assert_eq!(cursor(&view, cx), (3, 0));
    // `gi` inserts where insert mode was left: after the `!`.
    run("g g g i", &view, cx);
    cx.simulate_input("?");
    assert_eq!(
        run("escape", &view, cx),
        "one a a\ntwo!?\nthree a a\noo foobar\n"
    );
    // `&` repeats `:s` on the cursor's line without `g`; `g&` everywhere with it.
    run("g g", &view, cx);
    ex("s/a/b/g", cx);
    assert_eq!(text(&view, cx), "one b b\ntwo!?\nthree a a\noo foobar\n");
    assert_eq!(
        run("j j &", &view, cx),
        "one b b\ntwo!?\nthree b a\noo foobar\n"
    );
    assert_eq!(
        run("g &", &view, cx),
        "one b b\ntwo!?\nthree b b\noo foobbr\n"
    );
    // `g*` finds the word inside others too; `*` only whole.
    run("shift-g 0", &view, cx);
    run("*", &view, cx);
    assert_eq!(cursor(&view, cx), (3, 0), "only itself");
    run("g *", &view, cx);
    assert_eq!(cursor(&view, cx), (3, 4));
}

#[gpui::test]
fn vim_an_empty_pattern_after_a_search_for_a_word_is_the_word_whole(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "foo a foobar\nfoo\nfoobar\nfoobar foo\n";
    std::fs::write(dir.path().join("w.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("w.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(&view, cx)
    };
    let ex = |command: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(command);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        text(&view, cx)
    };
    run("*", cx);
    assert_eq!(cursor(&view, cx), (1, 0));
    assert_eq!(ex("s//x/", cx), "foo a foobar\nx\nfoobar\nfoobar foo\n");
    // `&` and `g&` repeat it so.
    let once = "foo a foobar\nx\nfoobar\nfoobar x\n";
    assert_eq!(run("j j &", cx), once);
    assert_eq!(run("g &", cx), "x a foobar\nx\nfoobar\nfoobar x\n");
    assert_eq!(run("u u u", cx), source);
    run("g g 0 *", cx);
    assert_eq!(
        ex("%s//new/g", cx),
        "new a foobar\nnew\nfoobar\nfoobar new\n"
    );
    assert_eq!(run("u", cx), source);
    run("g g 0 *", cx);
    assert_eq!(ex("g//d", cx), "foobar\n");
    // `g*` looks for the text inside words too.
    assert_eq!(run("u", cx), source);
    run("g g 0 g *", cx);
    assert_eq!(ex("%s//x/", cx), "x a foobar\nx\nxbar\nxbar foo\n");
}

#[gpui::test]
fn vim_replace_mode_types_over_characters(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("r.txt"), "abcd\nxy\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("r.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(view, cx)
    };
    assert_eq!(run("l shift-r 1 2", &view, cx), "a12d\nxy\n");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("REPLACE")));
    // Past the line's end, characters are added.
    assert_eq!(run("3 4", &view, cx), "a1234\nxy\n");
    // Backspace takes those away and puts back what was replaced.
    assert_eq!(
        run("backspace backspace backspace", &view, cx),
        "a1cd\nxy\n"
    );
    assert_eq!(cursor(&view, cx), (0, 2));
    assert_eq!(run("escape", &view, cx), "a1cd\nxy\n");
    view.read_with(cx, |v, cx| assert_eq!(v.vim_mode(cx), Some("NORMAL")));
    // One change for `u` and `.`.
    assert_eq!(run("j 0 .", &view, cx), "a1cd\n1y\n");
    assert_eq!(run("u", &view, cx), "a1cd\nxy\n");
    // Enter adds a line break, which backspace takes back.
    assert_eq!(run("g g 0 shift-r z enter", &view, cx), "z\n1cd\nxy\n");
    assert_eq!(run("backspace", &view, cx), "z1cd\nxy\n");
    assert_eq!(run("backspace", &view, cx), "a1cd\nxy\n");
    // After the cursor moves, backspace only moves back.
    assert_eq!(
        run("escape 0 shift-r q right backspace", &view, cx),
        "q1cd\nxy\n"
    );
    run("escape", &view, cx);
}

#[gpui::test]
fn vim_visual_modes_take_the_commands_of_lines(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "abcdef\n  ghijk\nlmnopq\nrs\n";
    std::fs::write(dir.path().join("v.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("v.txt", 0, 0));
    vim(cx);
    // From the second column of the first line, back in the text as it was.
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        let changed = text(&view, cx);
        cx.simulate_keystrokes("escape u");
        cx.run_until_parked();
        assert_eq!(text(&view, cx), source, "{keys} is one change");
        cx.simulate_keystrokes("g g 0 l");
        changed
    };
    let register = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let kept = &cx.global::<detente_gui::vim::Shared>().registers[&'"'];
            (kept.text.clone(), kept.linewise)
        })
    };
    cx.simulate_keystrokes("l");

    assert_eq!(run("v j shift-j", cx), "abcdef ghijk\nlmnopq\nrs\n");
    assert_eq!(run("v shift-j", cx), "abcdef ghijk\nlmnopq\nrs\n");
    assert_eq!(
        run("shift-v 2 j g shift-j", cx),
        "abcdef  ghijklmnopq\nrs\n"
    );
    assert_eq!(run("v j r -", cx), "a-----\n--ghijk\nlmnopq\nrs\n");
    assert_eq!(
        run("ctrl-v l l j j r -", cx),
        "a---ef\n ---ijk\nl---pq\nrs\n"
    );

    // The lines selected, whole.
    for keys in ["v j shift-d", "v j shift-x"] {
        assert_eq!(run(keys, cx), "lmnopq\nrs\n");
        assert_eq!(register(cx), ("abcdef\n  ghijk\n".into(), true));
    }
    for key in ["shift-c", "shift-s", "shift-r"] {
        assert_eq!(run(&format!("v j {key} z"), cx), "z\nlmnopq\nrs\n");
    }
    cx.simulate_keystrokes("j j v h shift-y");
    cx.run_until_parked();
    assert_eq!(register(cx), ("lmnopq\n".into(), true));
    assert_eq!(cursor(&view, cx), (2, 0));

    // A block, to its lines' ends for `D` and `C`, itself for `X`, and its lines for `S`.
    cx.simulate_keystrokes("g g 0 l");
    assert_eq!(run("ctrl-v j l shift-d", cx), "a\n \nlmnopq\nrs\n");
    assert_eq!(
        run("ctrl-v j l shift-c z escape", cx),
        "az\n z\nlmnopq\nrs\n"
    );
    assert_eq!(run("ctrl-v j l shift-x", cx), "adef\n hijk\nlmnopq\nrs\n");
    assert_eq!(run("ctrl-v j l shift-s z", cx), "z\nlmnopq\nrs\n");

    // `P` over a selection keeps the register, which `p` gives the selection.
    assert_eq!(run("y l v l shift-p", cx), "abdef\n  ghijk\nlmnopq\nrs\n");
    assert_eq!(register(cx), ("b".into(), false));
    assert_eq!(run("v l p", cx), "abdef\n  ghijk\nlmnopq\nrs\n");
    assert_eq!(register(cx), ("bc".into(), false));
}

#[gpui::test]
fn vim_repeats_nothing_before_a_change_and_ends_on_the_last_line_shifted(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("n.txt"), "a\nb\nc\nd\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("n.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        (text(&view, cx), cursor(&view, cx))
    };
    assert_eq!(run("3 . d d", cx), ("b\nc\nd\n".into(), (0, 0)));
    let shifted = "    b\n    c\nd\n";
    assert_eq!(run(": 1 , 2 > enter", cx), (shifted.into(), (1, 4)));
    assert_eq!(run("g g : 1 , 2 < enter", cx), ("b\nc\nd\n".into(), (1, 0)));
}

#[gpui::test]
fn vim_types_an_insert_as_many_times_as_its_count(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "a\n  b\n";
    std::fs::write(dir.path().join("n.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("n.txt", 0, 0));
    vim(cx);
    let run = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        (text(&view, cx), cursor(&view, cx))
    };
    let undone = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("u");
        cx.run_until_parked();
        assert_eq!(text(&view, cx), source, "one change");
        cx.simulate_keystrokes("g g 0");
    };
    for (keys, changed, at) in [
        ("3 i x escape", "xxxa\n  b\n", (0, 2)),
        ("2 shift-a x y escape", "axyxy\n  b\n", (0, 4)),
        ("2 o b enter c escape", "a\nb\nc\nb\nc\n  b\n", (4, 0)),
        ("j 2 shift-o c escape", "a\n  c\n  c\n  b\n", (2, 2)),
        // Not once the cursor was moved, as in vim.
        ("3 i x left y escape", "yxa\n  b\n", (0, 0)),
        ("2 shift-r x y escape", "xyxy\n  b\n", (0, 3)),
        ("2 shift-r x enter y escape", "x\nyx\ny\n  b\n", (2, 0)),
        ("j 0 3 shift-r x backspace y escape", "a\nyyy\n", (1, 2)),
        ("3 shift-r x down y escape", "x\n yb\n", (1, 1)),
        ("3 shift-r x down escape", "x\n  b\n", (1, 0)),
    ] {
        assert_eq!(run(keys, cx), (changed.into(), at), "{keys}");
        undone(cx);
    }

    // `.` types it as often, or with a count that many times, which later ones keep.
    assert_eq!(run("3 i x escape .", cx).0, "xxxxxxa\n  b\n");
    assert_eq!(run("2 .", cx).0, "xxxxxxxxa\n  b\n");
    assert_eq!(run(".", cx).0, "xxxxxxxxxxa\n  b\n");
    // Digits typed are text, not a count.
    cx.simulate_keystrokes("j 0 shift-d");
    assert_eq!(run("i 1 0 0 escape 2 .", cx).0, "xxxxxxxxxxa\n101001000\n");
    assert_eq!(run("0 r 3 2 .", cx).0, "xxxxxxxxxxa\n331001000\n");
}

#[gpui::test]
fn vim_text_objects_take_counts_and_extend_a_selection(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let source = "one two three\n\nfour\n\nfive\n";
    std::fs::write(dir.path().join("o.txt"), source).unwrap();
    let (view, cx) = open(cx, repo, None, at("o.txt", 0, 0));
    vim(cx);
    for (keys, changed) in [
        ("d 2 a w", "three\n\nfour\n\nfive\n"),
        ("2 d a w", "three\n\nfour\n\nfive\n"),
        ("c 2 i w x escape", "xtwo three\n\nfour\n\nfive\n"),
        ("d 9 9 i w", source),
        // On the blank after a word, and on an empty line.
        ("e l d a w", "one three\n\nfour\n\nfive\n"),
        ("j c i w x escape", "one two three\nx\nfour\n\nfive\n"),
        ("j d a w", "one two three\n\nfive\n"),
        ("v i w i w d", "two three\n\nfour\n\nfive\n"),
        ("v a w a w d", "three\n\nfour\n\nfive\n"),
        ("v a p a p d", "five\n"),
        ("v 2 i p d", "four\n\nfive\n"),
    ] {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        assert_eq!(text(&view, cx), changed, "{keys}");
        if changed != source {
            cx.simulate_keystrokes("u");
        }
        cx.run_until_parked();
        assert_eq!(text(&view, cx), source, "{keys} is one change");
        cx.simulate_keystrokes("g g 0");
    }
}

#[gpui::test]
fn vim_moves_past_wide_characters(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("e.txt"), "\u{1F600}ab\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("e.txt", 0, 0));
    vim(cx);
    let position = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.position_text(cx));
    // `l` after a character outside the BMP goes to the next one.
    cx.simulate_keystrokes("l");
    cx.run_until_parked();
    assert_eq!(position(cx), "Ln 1, Col 2");
    cx.simulate_keystrokes("v");
    cx.run_until_parked();
    assert_eq!(position(cx), "Ln 1, Col 2 (1 selected)");
    cx.simulate_keystrokes("escape x");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "\u{1F600}b\n");
}

#[gpui::test]
fn vim_undo_stays_with_its_file(cx: &mut TestAppContext) {
    let (_dir, repo) = repo();
    let root = repo.root().to_owned();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    vim(cx);
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "n main() {\n    helper();\n}\n");
    // Another file: `u` has nothing of its to undo.
    cx.update(|window, cx| view.update(cx, |v, cx| v.navigate(at("lib.rs", 0, 0), window, cx)));
    cx.run_until_parked();
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "pub fn helper() {}\n");
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "already at the oldest change")
    });
    // A reload from disk: `x` then `u` puts back the reloaded text, not the old one.
    std::fs::write(root.join("lib.rs"), "fn other() {}\n").unwrap();
    cx.update(|window, cx| view.update(cx, |v, cx| v.check_disk(window, cx)));
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "fn other() {}\n");
    cx.simulate_keystrokes("x u");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "fn other() {}\n");
    // The reload is a change too, and not one `.` repeats.
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "pub fn helper() {}\n");
    cx.simulate_keystrokes("ctrl-r .");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "n other() {}\n");
    // Back in the first file, its changes are undone and redone, and one made on disk since is
    // undone before them.
    cx.simulate_keystrokes("u secondary-s");
    cx.update(|window, cx| view.update(cx, |v, cx| v.go_back(window, cx)));
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "n main() {\n    helper();\n}\n");
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "fn main() {\n    helper();\n}\n");
    cx.update(|window, cx| view.update(cx, |v, cx| v.go_forward(window, cx)));
    std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
    cx.update(|window, cx| view.update(cx, |v, cx| v.go_back(window, cx)));
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "fn main() {}\n");
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "fn main() {\n    helper();\n}\n");
}

#[gpui::test]
fn undo_goes_back_over_a_reload_and_the_edits_of_a_file_left(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let (view, cx) = open(cx, repo, None, at("lib.rs", 0, 0));
    let undo = format!("{}-z", detente_gui::SECONDARY);
    let press = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        text(&view, cx)
    };
    cx.simulate_input("// a");
    assert_eq!(press("enter", cx), "// a\npub fn helper() {}\n");
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.navigate(at("main.rs", 0, 0), window, cx);
            v.go_back(window, cx);
        })
    });
    assert_eq!(press(&undo, cx), "pub fn helper() {}\n");
    view.read_with(cx, |v, cx| assert!(!v.modified(cx)));

    std::fs::write(dir.path().join("lib.rs"), "fn theirs() {}\n").unwrap();
    assert!(view.update_in(cx, |v, window, cx| v.check_disk(window, cx)));
    assert_eq!(text(&view, cx), "fn theirs() {}\n");
    assert_eq!(press(&undo, cx), "pub fn helper() {}\n");
    view.read_with(cx, |v, cx| assert!(v.modified(cx)));
}

#[gpui::test]
fn lines_typed_in_a_crlf_file_end_as_the_others_do(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let file = dir.path().join("w.txt");
    std::fs::write(&file, "ab\r\ncd\r\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("w.txt", 0, 2));
    cx.simulate_keystrokes("enter");
    cx.simulate_input("x");
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();

    assert_eq!(std::fs::read(&file).unwrap(), b"ab\r\nx\r\ncd\r\n");
    assert_eq!(text(&view, cx), "ab\r\nx\r\ncd\r\n");
    view.read_with(cx, |v, cx| {
        assert!(!v.modified(cx));
        let cursor = v.editor.read(cx).cursor_position();
        assert_eq!((cursor.line, cursor.character), (1, 1));
    });
}

#[gpui::test]
fn vim_keeps_crlf_line_breaks(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("w.txt"), "ab\r\n\r\ncd\r\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("w.txt", 0, 0));
    vim(cx);
    cx.simulate_keystrokes("shift-a x escape");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "abx\r\n\r\ncd\r\n", "before the `\\r`");
    cx.simulate_keystrokes("j a y escape");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "abx\r\ny\r\ncd\r\n", "on an empty line");
    cx.simulate_keystrokes("j d $");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "abx\r\ny\r\n\r\n");
    cx.simulate_keystrokes("g g shift-j");
    cx.run_until_parked();
    assert_eq!(text(&view, cx), "abx y\r\n\r\n", "joined without the `\\r`");
}

/// Each mark's kind and the lines it is beside.
fn marks(
    view: &Entity<CodeView>,
    cx: &mut VisualTestContext,
) -> Vec<(MarkKind, std::ops::Range<usize>)> {
    view.read_with(cx, |v, _| {
        (v.line_marks().iter())
            .map(|mark| (mark.kind, mark.lines.clone()))
            .collect()
    })
}

#[gpui::test]
fn lines_changed_since_head_are_marked_and_stepped_through(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let d = dir.path();
    std::fs::write(d.join("notes.txt"), "a\nb\nc\nd\ne\nf\ng\nh\n").unwrap();
    git(d, &["add", "notes.txt"]);
    git(d, &["commit", "-qm", "notes"]);
    std::fs::write(d.join("notes.txt"), "a\nB\nc\nnew\nd\ne\ng\nh\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("notes.txt", 0, 0));
    let changed = (MarkKind::Changed, 1..2);
    let added = (MarkKind::Added, 3..4);
    let removed = (MarkKind::Removed, 6..6);
    assert_eq!(marks(&view, cx), [changed, added, removed]);
    // Beside the scrollbar too, a removed line as a place.
    let beside = |cx: &mut VisualTestContext| view.read_with(cx, |v, cx| v.changes_marked(cx));
    assert_eq!(beside(cx), [2..3, 6..9, 14..14]);

    let line =
        |cx: &mut VisualTestContext| view.read_with(cx, |v, _| (v.location.line, v.status.clone()));
    for to in [1, 3, 6] {
        cx.simulate_keystrokes("f7");
        assert_eq!(line(cx), (to, String::new()));
    }
    cx.simulate_keystrokes("f7");
    assert_eq!(line(cx), (6, "no next change".into()));
    cx.simulate_keystrokes("shift-f7");
    assert_eq!(line(cx).0, 3);
    view.read_with(cx, |v, _| assert!(v.back.is_empty(), "not jumps"));

    // Clicking a mark shows what was there before.
    let bounds = view
        .read_with(cx, |v, cx| v.mark_bounds(0, cx))
        .expect("drawn");
    cx.simulate_click(bounds.center(), Default::default());
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.change_peek()), Some(0));
    assert!(cx.debug_bounds("change-peek").is_some());
    cx.simulate_keystrokes("escape");
    assert_eq!(view.read_with(cx, |v, _| v.change_peek()), None);

    // Typing is compared once it settles.
    cx.simulate_keystrokes("shift-f7 shift-f7");
    cx.run_until_parked();
    assert_eq!(line(cx).0, 1);
    cx.simulate_keystrokes("up");
    cx.simulate_input("x");
    let settle = |cx: &mut VisualTestContext, ms| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        cx.run_until_parked();
    };
    assert_eq!(marks(&view, cx).len(), 3, "not yet");
    assert_eq!(marks(&view, cx)[0], (MarkKind::Changed, 1..2));
    settle(cx, 300);
    assert_eq!(marks(&view, cx)[0], (MarkKind::Changed, 0..2));

    // Once `HEAD` moves the text is compared with its new one, unsaved edits and all.
    git(d, &["commit", "-qam", "more"]);
    settle(cx, 2_000);
    assert_eq!(marks(&view, cx), [(MarkKind::Changed, 0..1)]);
}

#[gpui::test]
fn a_file_not_in_head_has_no_marks(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    std::fs::write(dir.path().join("fresh.txt"), "a\nb\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("fresh.txt", 0, 0));
    assert_eq!(marks(&view, cx), []);
    cx.simulate_keystrokes("f7");
    view.read_with(cx, |v, _| assert_eq!(v.status, "no changes from HEAD"));
}

#[gpui::test]
fn a_narrow_path_bar_keeps_the_file_and_the_innermost_declaration(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let text = "mod shapes {\n    mod square {\n        fn area_of_it() {\n            side();\n        }\n    }\n}\n";
    std::fs::create_dir_all(dir.path().join("crates/drawing")).unwrap();
    std::fs::write(dir.path().join("crates/drawing/shapes.rs"), text).unwrap();
    let (_view, cx) = open(cx, repo, None, at("crates/drawing/shapes.rs", 3, 12));
    // The declarations in view, and whether some are left out. Nothing is over another part.
    let shown = |cx: &mut VisualTestContext, width: f32| {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(300.)));
        cx.run_until_parked();
        let file = cx.debug_bounds("breadcrumb-file").unwrap();
        let more = cx.debug_bounds("symbols-left-out");
        let named = ["symbol-0", "symbol-1", "symbol-2"].map(|s| cx.debug_bounds(s));
        let parts = [Some(file), more].into_iter().chain(named).flatten();
        let parts: Vec<_> = parts.collect();
        for pair in parts.windows(2) {
            assert!(pair[0].right() <= pair[1].left(), "{width}: {parts:?}");
        }
        assert!(parts.last().unwrap().right() <= gpui::px(width));
        assert!(file.size.width > gpui::px(20.), "{width}: {file:?}");
        (named.map(|s| s.is_some()), more.is_some())
    };
    let mut seen = Vec::new();
    for width in (160..=900).rev().step_by(10) {
        let now = shown(cx, width as f32);
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    let less = [
        ([true, true, true], false),
        ([false, true, true], true),
        ([false, false, true], true),
        ([false, false, true], false),
    ];
    assert_eq!(seen[..4], less, "{seen:?}");
    assert!(seen[4..].iter().all(|(named, _)| *named == [false; 3]));
}

#[gpui::test]
fn the_path_bar_names_the_declarations_around_the_cursor(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let text = "mod shapes {\n    struct Square;\n\n    fn area() {\n        side();\n    }\n}\n";
    std::fs::write(dir.path().join("shapes.rs"), text).unwrap();
    std::fs::write(dir.path().join("notes.md"), "type this\nfn that\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("shapes.rs", 4, 8));
    let around = |view: &Entity<CodeView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            (v.declarations_around(cx).iter())
                .map(|s| s.name.clone())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(around(&view, cx), ["shapes", "area"]);

    // Clicking one goes to it, and back returns.
    let outer = cx.debug_bounds("symbol-0").expect("the outer one");
    cx.simulate_click(outer.center(), Default::default());
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("shapes.rs", 0, 4));
        assert_eq!(v.back, [at("shapes.rs", 4, 8)]);
    });
    assert_eq!(around(&view, cx), ["shapes"]);

    // An edit is read once it settles.
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("shapes.rs", 4, 8), window, cx);
        let editor = gpui::Focusable::focus_handle(v.editor.read(cx), cx);
        window.focus(&editor, cx);
    });
    view.update_in(cx, |v, window, cx| {
        v.editor.update(cx, |state, cx| {
            state.set_cursor_position(gpui::component::input::Position::new(3, 7), window, cx)
        });
    });
    cx.simulate_input("x_");
    cx.run_until_parked();
    assert_eq!(around(&view, cx), ["shapes", "area"], "not yet");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(around(&view, cx), ["shapes", "x_area"]);

    // Another file has its own, and prose has none.
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("notes.md", 1, 0), window, cx)
    });
    cx.run_until_parked();
    assert!(around(&view, cx).is_empty());
    view.update_in(cx, |v, window, cx| {
        v.navigate(at("lib.rs", 0, 0), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(around(&view, cx), ["helper"]);
}

#[gpui::test]
fn code_in_markdown_is_copied_with_its_button(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let readme = "# App\n\n```sh\nmake\nmake test\n```\n";
    std::fs::write(dir.path().join("README.md"), readme).unwrap();
    let (_view, cx) = open(cx, repo, None, at("README.md", 0, 0));
    let keys = "secondary-shift-v".replace("secondary", detente_gui::SECONDARY);
    cx.simulate_keystrokes(&keys);
    cx.run_until_parked();
    let copy = cx.debug_bounds("copy-code").expect("beside the code");
    cx.simulate_click(copy.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("make\nmake test"));
    assert!(cx.debug_bounds("copy-code-copied").is_some());
}

#[gpui::test]
fn a_markdown_file_is_drawn_and_its_links_followed(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let d = dir.path();
    let long: String = (0..200).map(|i| format!("line {i}\n\n")).collect();
    let readme = format!("# App\n\n[more](docs/more.md#end)\n\n{long}## Last\n");
    std::fs::write(d.join("README.md"), &readme).unwrap();
    std::fs::create_dir(d.join("docs")).unwrap();
    std::fs::write(d.join("docs/more.md"), "# More\n\n## End\n").unwrap();
    let (view, cx) = open(cx, repo, None, at("README.md", 0, 0));
    let toggle = |cx: &mut VisualTestContext| {
        let keys = "secondary-shift-v".replace("secondary", detente_gui::SECONDARY);
        cx.simulate_keystrokes(&keys);
        cx.run_until_parked();
    };
    let state = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        let drawn = cx.debug_bounds("preview").is_some();
        view.read_with(cx, |v, _| {
            assert_eq!(v.previewing(), drawn);
            (v.location.path.display().to_string(), drawn)
        })
    };
    let follow = |cx: &mut VisualTestContext, link: &str| {
        cx.update(|window, cx| view.update(cx, |v, cx| v.follow_link(link, window, cx)));
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.status.clone())
    };
    let text = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| v.editor.read(cx).text().to_string())
    };
    assert_eq!(state(cx), ("README.md".into(), false));
    toggle(cx);
    assert_eq!(state(cx), ("README.md".into(), true));
    // Keys do not reach the text not shown.
    cx.simulate_input("x");
    assert_eq!(text(cx), readme);

    // A file taller than the pane scrolls.
    let top = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            let state = v.preview().expect("drawn").read(cx);
            state.list_state().logical_scroll_top().item_ix
        })
    };
    assert_eq!(top(cx), 0);
    let bounds = cx.debug_bounds("preview").unwrap();
    cx.simulate_event(gpui::ScrollEvent {
        position: bounds.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-900.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let scrolled = top(cx);
    assert!(scrolled > 0);

    assert_eq!(follow(cx, "#last"), "");
    assert!(top(cx) > scrolled, "at the heading");
    assert_eq!(follow(cx, "#nowhere"), "no heading #nowhere");
    assert_eq!(follow(cx, "../out.md"), "not opened: ../out.md");
    assert_eq!(follow(cx, "docs/more.md#end"), "");
    assert_eq!(state(cx), ("docs/more.md".into(), true));
    assert_eq!(text(cx), "# More\n\n## End\n");
    let missing = follow(cx, "none.md");
    assert!(!missing.is_empty(), "says why");
    assert_eq!(state(cx), ("docs/more.md".into(), true));

    // Going back is to the file drawn before; a line of code is shown as text.
    cx.update(|window, cx| view.update(cx, |v, cx| v.go_back(window, cx)));
    assert_eq!(state(cx), ("README.md".into(), true));
    assert_eq!(follow(cx, "main.rs#L2"), "");
    assert_eq!(state(cx), ("main.rs".into(), false));
    let line = view.read_with(cx, |v, cx| v.editor.read(cx).cursor_position().line);
    assert_eq!(line, 1);
    toggle(cx);
    assert_eq!(state(cx), ("main.rs".into(), false));
    let status = view.read_with(cx, |v, _| v.status.clone());
    assert_eq!(status, "only a Markdown file has a preview");
}

#[gpui::test]
fn the_text_and_its_preview_show_the_same_place(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let words = "Some words of it, which wrap in a narrow view. ".repeat(12);
    let long: String = (0..120).map(|i| format!("part {i}. {words}\n\n")).collect();
    std::fs::write(dir.path().join("README.md"), long).unwrap();
    let (view, cx) = open(cx, repo, None, at("README.md", 0, 0));
    let toggle = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| view.update(cx, |v, cx| v.toggle_preview(window, cx)));
        cx.run_until_parked();
    };
    let cursor = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| v.editor.read(cx).cursor_position().line)
    };
    // The block at the top of the preview: one for each part.
    let top = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            let state = v.preview().expect("drawn").read(cx);
            state.list_state().logical_scroll_top().item_ix as u32
        })
    };
    let scroll = |cx: &mut VisualTestContext, by: f32| {
        let bounds = cx.debug_bounds("preview").unwrap();
        cx.simulate_event(gpui::ScrollEvent {
            position: bounds.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(by))),
            ..Default::default()
        });
        cx.run_until_parked();
    };

    // With the cursor's line in view it stays there.
    toggle(cx);
    scroll(cx, -10.);
    toggle(cx);
    assert_eq!(cursor(cx), 0);

    toggle(cx);
    scroll(cx, -4000.);
    let read = top(cx);
    assert!(read > 5, "{read}");
    toggle(cx);
    let line = cursor(cx);
    assert!(
        (2 * read..=2 * read + 2).contains(&line),
        "{line} for {read}"
    );
    let seen = view.read_with(cx, |v, cx| v.visible_lines(cx)).unwrap();
    assert_eq!(seen.start as u32, line + 1, "at the top of the view");

    // Back in the preview it is there again, also once its lines wrap anew.
    toggle(cx);
    // It scrolls to a place once that is laid out, in the frames after.
    for _ in 0..4 {
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    let again = top(cx);
    assert!(again.abs_diff(line / 2) <= 1, "{again} for line {line}");
    cx.simulate_resize(gpui::size(gpui::px(500.), gpui::px(700.)));
    cx.run_until_parked();
    assert!(top(cx).abs_diff(again) <= 1, "{} for {again}", top(cx));
}

#[gpui::test]
fn the_preview_goes_to_a_heading_in_html_and_to_a_section_of_the_outline(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let words = |name: &str| -> String { (0..60).map(|i| format!("{name} {i}\n\n")).collect() };
    let (one, two, three) = (words("one"), words("two"), words("three"));
    let readme =
        format!("<h1>App</h1>\n\n{one}<h2 align=\"center\">Use it</h2>\n\n{two}## Last\n\n{three}");
    std::fs::write(dir.path().join("README.md"), &readme).unwrap();
    let (view, cx) = open(cx, repo, None, at("README.md", 0, 0));
    cx.update(|window, cx| view.update(cx, |v, cx| v.toggle_preview(window, cx)));
    // It scrolls to a place once that is laid out, in the frames after.
    let settle = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        for _ in 0..4 {
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
    };
    let follow = |cx: &mut VisualTestContext, link: &str| {
        cx.update(|window, cx| view.update(cx, |v, cx| v.follow_link(link, window, cx)));
        settle(cx);
        view.read_with(cx, |v, _| assert_eq!(v.status, ""));
    };
    // How far below the top of the view the line `text` is drawn.
    let below = |cx: &mut VisualTestContext, text: &str| {
        let offset = readme.find(&format!("{text}\n")).unwrap();
        view.read_with(cx, |v, cx| {
            let state = v.preview().expect("still drawn").read(cx);
            let drawn = state.bounds_for_source_offset(offset, CaretAffinity::Downstream);
            drawn.map(|drawn| f32::from(drawn.top() - state.bounds().top()))
        })
    };
    settle(cx);
    follow(cx, "#use-it");
    // The heading, of a line and its margins, is between the top and the text after it.
    let after = below(cx, "two 0").expect("in view");
    assert!((20. ..90.).contains(&after), "{after}");
    let before = below(cx, "one 59");
    assert!(before.is_none_or(|before| before < 0.), "{before:?}");

    // The outline keeps the preview, and scrolls it.
    let section = |cx: &mut VisualTestContext, name: &str| {
        cx.simulate_keystrokes(&format!("{}-shift-o", detente_gui::SECONDARY));
        cx.simulate_input(name);
        cx.simulate_keystrokes("enter");
        settle(cx);
    };
    section(cx, "last");
    let last = below(cx, "## Last").expect("in view");
    assert!((0. ..20.).contains(&last), "{last}");
    let line = view.read_with(cx, |v, cx| v.editor.read(cx).cursor_position().line);
    let headed = readme.lines().position(|l| l == "## Last").unwrap();
    assert_eq!(line as usize, headed, "for the text, once shown");
    section(cx, "use");
    assert_eq!(below(cx, "two 0"), Some(after));

    // One with no text before it is at the start.
    follow(cx, "#app");
    let top = view.read_with(cx, |v, cx| {
        let state = v.preview().unwrap().read(cx);
        state.list_state().logical_scroll_top()
    });
    assert_eq!((top.item_ix, f32::from(top.offset_in_item)), (0, 0.));
}

#[gpui::test]
fn an_address_in_a_file_opens_its_page(cx: &mut TestAppContext) {
    let (dir, repo) = repo();
    let line = "// \u{e9}: see (https://example.com/a?b=1#c), or helper\n";
    std::fs::write(dir.path().join("main.rs"), line).unwrap();
    let (view, cx) = open(cx, repo, None, at("main.rs", 0, 0));
    let go = |cx: &mut VisualTestContext, column: usize| {
        view.update_in(cx, |v, window, cx| {
            v.navigate(at("main.rs", 0, column), window, cx)
        });
        cx.dispatch_action(GoToDefinition);
        cx.run_until_parked();
    };
    go(cx, 20);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://example.com/a?b=1#c")
    );
    view.read_with(cx, |v, _| {
        assert_eq!(v.location.path, Path::new("main.rs"), "still there");
        assert_eq!(v.status, "");
    });
    go(cx, line.chars().count() - 3);
    view.read_with(cx, |v, _| {
        assert_eq!(v.location, at("lib.rs", 0, 7), "a name beside it is one")
    });

    // So is a ticket that has a page, once it has one.
    std::fs::write(dir.path().join("main.rs"), "// AB-12\n").unwrap();
    go(cx, 5);
    view.read_with(cx, |v, _| assert_ne!(v.status, "", "no such name"));
    let mut settings = detente_core::settings::Settings::default();
    let page = "https://example.com/<num>".to_owned();
    settings.tickets.insert("AB-".into(), page);
    cx.update(|_, cx| detente_gui::settings::set(settings, cx));
    go(cx, 5);
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/12"));
}
