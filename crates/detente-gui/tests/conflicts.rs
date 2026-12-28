//! The conflict view in gpui's headless test platform (CONFLI-1 to CONFLI-6, GITOPS-6).

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use detente_core::command::Take;
use detente_core::git::{Keep, Repo};
use detente_core::operation::Operation;
use detente_core::resolution::{Choice, Cursor, FileResolution, Region, Session, State};
use detente_gui::conflicts::{
    self, ConflictView, Show, Side, display, display_numbers, display_styles,
};
use detente_gui::instance::Instance;
use detente_gui::workspace::{View, Workspace};
use detente_gui::{
    AbortOperation, AcceptOurs, AcceptTheirs, ContinueOperation, EditResult, EditWholeResult,
    GoBack, GoForward, MagicWand, MarkResolved, SkipOperation,
};
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};

fn open(
    cx: &mut TestAppContext,
    session: Session,
    repo: Option<Repo>,
) -> (Entity<ConflictView>, &'static mut VisualTestContext) {
    cx.update(detente_gui::init);
    let opening = cx.update(|cx| conflicts::open(session, repo, cx));
    let (handle, view) = cx
        .foreground_executor()
        .block_test(opening)
        .expect("open a window");
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    (view, vcx)
}

/// Two files, each with a word-level conflict the wand settles, unchanged text, and a real
/// conflict.
fn session() -> Session {
    let file = |name: &str| {
        FileResolution::new(
            name.into(),
            "a b c\nkeep\nx = 1\n",
            "A b c\nkeep\nx = 2\n",
            "a b C\nkeep\nx = 3\n",
        )
    };
    Session {
        files: vec![file("one"), file("two")],
        other: Vec::new(),
    }
}

fn at(file: usize, region: usize) -> Option<Cursor> {
    Some(Cursor { file, region })
}

/// What is said once `op` is done in `d`: the commit the branch was at before it too.
fn finished(d: &Path, op: &str) -> String {
    let was = git(d, &["rev-parse", "ORIG_HEAD"]);
    format!("{op} finished, was at {}", &was[..8])
}

#[gpui::test]
fn opens_at_the_first_conflict(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    assert_eq!(cx.window_title().as_deref(), Some("detente: conflicts"));
    view.read_with(cx, |v, _| {
        assert_eq!((v.file, v.cursor), (0, at(0, 0)));
        assert_eq!(v.status, "4 conflicts left");
    });
}

#[gpui::test]
fn cells_are_highlighted_by_the_file_s_language(cx: &mut TestAppContext) {
    let file = |name: &str| {
        FileResolution::new(name.into(), "let x = 1;\n", "let x = 2;\n", "let x = 3;\n")
    };
    let session = Session {
        files: vec![file("a.rs")],
        other: Vec::new(),
    };
    let (view, cx) = open(cx, session, None);
    let styled = |v: &ConflictView, side: Side, text: &str| -> Vec<String> {
        v.cell_styles(0, 0, side, text, Show::All)
            .into_iter()
            .map(|(r, _)| text[r].to_owned())
            .collect()
    };
    view.update(cx, |v, cx| {
        v.highlight(0, Side::Ours, cx);
        let ours = styled(v, Side::Ours, "let x = 2;\n");
        assert!(ours.contains(&"let".to_owned()), "{ours:?}");
        assert!(ours.contains(&"2".to_owned()), "{ours:?}");
        // Text that is not the cell's gets none.
        assert!(styled(v, Side::Ours, "fn f() {}").is_empty());
    });
    // A changed column is highlighted again when the view draws.
    cx.dispatch_action(AcceptTheirs);
    cx.run_until_parked();
    view.update(cx, |v, _| {
        let result = styled(v, Side::Result, "let x = 3;\n");
        assert!(result.contains(&"3".to_owned()), "{result:?}");
    });
}

#[gpui::test]
fn each_side_s_changes_from_the_base_are_found(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    view.update(cx, |v, _| {
        let changed = |v: &mut ConflictView, file: usize, region: usize| {
            let (ours, theirs) = v.side_changes(file, region);
            let r = &v.session.files[file].regions[region];
            let words = |text: &str, ranges: Vec<std::ops::Range<usize>>| -> Vec<String> {
                ranges.into_iter().map(|r| text[r].to_owned()).collect()
            };
            (words(r.ours(), ours), words(r.theirs(), theirs))
        };
        assert_eq!(changed(v, 0, 0), (vec!["A".into()], vec!["C".into()]));
        assert_eq!(changed(v, 0, 1), (vec![], vec![]), "unchanged");
        assert_eq!(changed(v, 0, 2), (vec!["2".into()], vec!["3".into()]));

        // In a file both added, what differs between them.
        v.session.files[1] =
            FileResolution::new("two".into(), "", "same\nx = 2\n", "same\nx = 3\n");
        assert_eq!(changed(v, 1, 0), (vec![], vec![]));
        assert_eq!(changed(v, 1, 1), (vec!["2".into()], vec!["3".into()]));
    });
}

#[test]
fn settled_regions_are_labelled_with_what_settled_them() {
    let mut f = FileResolution::new(
        "f".into(),
        "a\n-\nb\n-\nc\n-\nd d\n-\ne\n",
        "A\n-\nb\n-\nC\n-\nD d\n-\ne1\n",
        "a\n-\nB\n-\nC\n-\nd D\n-\ne2\n",
    );
    let labels = |f: &FileResolution| -> Vec<Option<&'static str>> {
        (f.regions.iter())
            .map(|r| conflicts::settled_by(r).map(|(_, tip)| tip))
            .collect()
    };
    assert_eq!(
        labels(&f).into_iter().flatten().collect::<Vec<_>>(),
        [
            "only ours changed",
            "only theirs changed",
            "same on both sides"
        ],
        "open conflicts and unchanged text have none"
    );
    f.magic_wand();
    let last = f.conflicts().last().unwrap();
    f.set(last, State::Chosen(Choice::TheirsThenOurs));
    let labels = labels(&f);
    let conflicts: Vec<_> = f.conflicts().map(|i| labels[i]).collect();
    assert_eq!(
        conflicts,
        [
            Some("magic wand: merged by words"),
            Some("took theirs, then ours")
        ]
    );
    f.set(last, State::Chosen(Choice::Custom("e\n".into())));
    let edited = Some(("edited", "edited by hand"));
    assert_eq!(conflicts::settled_by(&f.regions[last]), edited);
}

#[test]
fn collapsed_text_numbers_the_lines_it_shows() {
    let text: String = (0..10).map(|i| format!("{i}\n")).collect();
    assert_eq!(display_numbers("a\nb\n", Show::All, 4), [Some(5), Some(6)]);
    assert_eq!(
        display_numbers(&text, Show::Ends, 0),
        [Some(1), Some(2), Some(3), None, Some(8), Some(9), Some(10)]
    );
    assert_eq!(display(&text, Show::Ends).lines().count(), 7);
}

#[test]
fn a_part_of_a_text_is_shown_as_it_is_in_the_whole() {
    let count = conflicts::ROW_LINES + 2;
    let text: String = (0..count).map(|i| format!("{i}\n")).collect();
    let part = Show::Part(1);
    let lines = [count - 2, count - 1].map(|i| i.to_string());
    assert_eq!(display(&text, part), lines.join("\n"));
    assert_eq!(
        display_numbers(&text, part, 5),
        [Some(count + 4), Some(count + 5)]
    );
    let last = text.rfind(&lines[1]).unwrap();
    let styles = [(0..1), (last..last + 2)].map(|r| (r, gpui::HighlightStyle::default()));
    assert_eq!(display_styles(&text, part, 0, &styles)[0].0, 3..5);
    assert_eq!(&text[part.bytes(&text)], format!("{}\n", lines.join("\n")));
    // Past its end there is nothing.
    let past = Show::Part(2);
    assert_eq!(display(&text, past), "");
    assert_eq!(display_numbers(&text, past, 5), [None]);
}

#[test]
fn collapsed_text_shows_the_lines_around_one() {
    let text: String = (0..40).map(|i| format!("{i}\n")).collect();
    let shown = |line: usize| {
        let show = Show::Around(line);
        let (text, numbers) = (display(&text, show), display_numbers(&text, show, 0));
        // Each line is beside its own number.
        for (line, number) in text.split('\n').zip(&numbers) {
            match number {
                Some(n) => assert_eq!(line, (n - 1).to_string()),
                None => assert!(line.ends_with(" unchanged lines ..."), "{line}"),
            }
        }
        assert_eq!(text.split('\n').count(), numbers.len());
        let hidden: Vec<String> = (text.lines())
            .filter(|l| l.starts_with("..."))
            .map(|l| l.split(' ').nth(1).unwrap().to_owned())
            .collect();
        (numbers.iter().flatten().count(), hidden.join(" "))
    };
    assert_eq!(shown(20), (13, "14 13".into()));
    assert_eq!(shown(0), (7, "33".into()), "with the first lines");
    assert_eq!(shown(6), (13, "27".into()), "nothing is hidden before it");
    assert_eq!(shown(7), (14, "26".into()), "nor one line alone");
    assert_eq!(shown(8), (13, "2 25".into()));
    assert_eq!(shown(39), (7, "33".into()));
    assert_eq!(shown(99), (6, "34".into()), "no such line");

    // Styles go with their lines.
    let styles: Vec<_> = (text.match_indices("20").chain(text.match_indices("38")))
        .map(|(at, m)| (at..at + m.len(), gpui::HighlightStyle::default()))
        .collect();
    let show = Show::Around(20);
    let display = display(&text, show);
    let styled: Vec<&str> = (display_styles(&text, show, 0, &styles).into_iter())
        .map(|(r, _)| &display[r])
        .collect();
    assert_eq!(styled, ["20", "38"]);
}

#[gpui::test]
fn cells_are_numbered_by_their_side_s_lines(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    view.update(cx, |v, cx| {
        v.highlight(0, Side::Ours, cx);
        v.highlight(0, Side::Theirs, cx);
        let regions = v.session.files[0].regions.clone();
        let numbers = |v: &ConflictView, side: Side, i: usize| {
            let text = match side {
                Side::Ours => regions[i].ours(),
                _ => regions[i].theirs(),
            };
            v.cell_numbers(0, i, side, text, Show::All).map(|(n, _)| n)
        };
        // a b c / keep / x = 1: a conflict, the unchanged line, a conflict.
        assert_eq!(numbers(v, Side::Ours, 0), Some(vec![Some(1)]));
        assert_eq!(numbers(v, Side::Ours, 1), Some(vec![Some(2)]));
        assert_eq!(numbers(v, Side::Theirs, 2), Some(vec![Some(3)]));
    });
}

#[gpui::test]
fn the_base_shows_as_a_column_on_request(cx: &mut TestAppContext) {
    let file = FileResolution::new(
        "a.rs".into(),
        "let x = 1;\nkeep();\nlet y = 1;\n",
        "let x = 2;\nkeep();\nlet y = 2;\n",
        "let x = 3;\nkeep();\nlet y = 3;\n",
    );
    let session = Session {
        files: vec![file],
        other: Vec::new(),
    };
    let (view, cx) = open(cx, session, None);
    let shown = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds("base-heading").is_some()
    };
    assert!(!shown(cx), "hidden at first");
    cx.simulate_keystrokes("alt-shift-b");
    assert!(view.read_with(cx, |v, _| v.show_base));
    assert!(shown(cx));
    view.update(cx, |v, _| {
        let text = v.session.files[0].regions[2].base().to_owned();
        let styled: Vec<String> = (v
            .cell_styles(0, 2, Side::Base, &text, Show::All)
            .into_iter())
        .map(|(r, _)| text[r].to_owned())
        .collect();
        assert!(styled.contains(&"let".to_owned()), "{styled:?}");
        let numbers = v.cell_numbers(0, 2, Side::Base, &text, Show::All);
        assert_eq!(numbers.map(|(n, _)| n), Some(vec![Some(3)]));
    });
    cx.dispatch_action(detente_gui::ToggleBase);
    assert!(!view.read_with(cx, |v, _| v.show_base));
}

#[test]
fn collapsed_text_keeps_the_styles_of_the_lines_it_shows() {
    let text: String = (0..10).map(|i| format!("let a = {i};\n")).collect();
    // "let" on each line, with the text at 5 in a larger one.
    let styles: Vec<_> = (0..10)
        .map(|i| (5 + 11 * i..5 + 11 * i + 3, gpui::HighlightStyle::default()))
        .collect();
    let shown = display(&text, Show::Ends);
    let styled: Vec<_> = display_styles(&text, Show::Ends, 5, &styles)
        .into_iter()
        .map(|(r, _)| r)
        .collect();
    assert_eq!(styled.len(), 6, "{shown:?} {styled:?}");
    let lines: Vec<usize> = shown.match_indices("let").map(|(at, _)| at).collect();
    assert_eq!(styled.iter().map(|r| r.start).collect::<Vec<_>>(), lines);
    assert!(styled.iter().all(|r| &shown[r.clone()] == "let"));
}

#[gpui::test]
fn closing_over_unwritten_resolutions_asks_first(cx: &mut TestAppContext) {
    let (view2, cx) = open(cx, session(), None);
    view2.read_with(cx, |v, _| assert!(!v.has_unwritten(), "nothing chosen yet"));
    cx.dispatch_action(AcceptOurs);
    view2.read_with(cx, |v, _| assert!(v.has_unwritten()));
    assert!(!cx.simulate_close(), "held back");
    let (title, detail) = cx.pending_prompt().expect("a question");
    assert_eq!(title, "Discard the settled conflicts?");
    assert_eq!(detail, "1 settled conflict in one is not written.");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    view2.read_with(cx, |v, _| {
        assert_eq!(v.session.open_count(), 3, "still there")
    });
    assert!(!cx.simulate_close());
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.windows().len()), 0, "the window is gone");
}

#[gpui::test]
fn wand_then_step_and_accept_with_keys(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.dispatch_action(MagicWand);
    view.read_with(cx, |v, _| {
        assert_eq!(v.session.open_count(), 2);
        assert_eq!(v.cursor, at(0, 2), "moved off the settled conflict");
        assert_eq!(v.status, "magic wand settled 2; 2 conflicts left");
    });

    cx.simulate_keystrokes("alt-right");
    view.read_with(cx, |v, _| {
        assert!(matches!(
            v.session.files[0].regions[2],
            Region::Conflict {
                state: State::Chosen(Choice::Theirs),
                ..
            }
        ));
        assert_eq!((v.file, v.cursor), (1, at(1, 2)), "on to the next file");
        assert_eq!(v.session.files[0].result(), "A b C\nkeep\nx = 3\n");
    });

    cx.simulate_keystrokes("alt-up");
    view.read_with(cx, |v, _| {
        assert_eq!(v.cursor, at(1, 2), "the only open one")
    });

    cx.simulate_keystrokes("alt-shift-left");
    view.read_with(cx, |v, _| {
        assert_eq!(v.session.files[1].result(), "A b C\nkeep\nx = 2\nx = 3\n");
        assert_eq!(v.status, "no conflicts left");
    });

    cx.simulate_keystrokes("alt-backspace");
    view.read_with(cx, |v, _| assert_eq!(v.session.open_count(), 1));
}

#[gpui::test]
fn choices_are_undone_and_settled_conflicts_stepped_to(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    let open_count = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.session.open_count());
    let cursor = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.cursor);
    let undo = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    cx.dispatch_action(MagicWand);
    cx.simulate_keystrokes("alt-right");
    cx.simulate_keystrokes("alt-left");
    assert_eq!(open_count(cx), 0);

    // Settled conflicts are stepped to from a settled one.
    cx.simulate_keystrokes("shift-n");
    assert_eq!(cursor(cx), at(0, 0));
    cx.simulate_keystrokes("shift-p");
    assert_eq!(cursor(cx), at(1, 2), "wraps");

    cx.simulate_keystrokes(undo);
    assert_eq!((open_count(cx), cursor(cx)), (1, at(1, 2)));
    cx.simulate_keystrokes(undo);
    assert_eq!((open_count(cx), cursor(cx)), (2, at(0, 2)));
    // The wand's run is one step.
    cx.simulate_keystrokes(undo);
    assert_eq!((open_count(cx), cursor(cx)), (4, at(0, 0)));
    cx.simulate_keystrokes(undo);
    view.read_with(cx, |v, _| assert_eq!(v.status, "nothing to undo"));
}

#[gpui::test]
fn selecting_files_and_regions(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    view.update(cx, |v, _| {
        v.select_file(1);
        assert_eq!((v.file, v.cursor), (1, at(1, 0)));
        v.select_file(9);
        assert_eq!(v.file, 1, "out of range is ignored");
        v.select_region(2);
        assert_eq!(v.cursor, at(1, 2));
    });
    cx.simulate_keystrokes("alt-b");
    view.read_with(cx, |v, _| {
        assert!(matches!(
            v.session.files[1].regions[2],
            Region::Conflict {
                state: State::Chosen(Choice::Base),
                ..
            }
        ));
    });
}

#[gpui::test]
fn a_file_with_nothing_open_is_at_its_first_conflict(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.simulate_keystrokes("alt-left alt-left");
    view.update(cx, |v, _| {
        v.select_file(0);
        assert_eq!((v.file, v.cursor), (0, at(0, 0)));
    });
    cx.simulate_keystrokes("alt-right");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 0), State::Chosen(Choice::Theirs));
        assert_eq!(v.cursor, at(1, 0), "on to the next open one");
    });

    // With nothing left to step to, the cursor stays and the status says so.
    cx.simulate_keystrokes("alt-left alt-left");
    for keys in ["f7", "shift-f7"] {
        view.update(cx, |v, _| v.status.clear());
        cx.simulate_keystrokes(keys);
        view.read_with(cx, |v, _| {
            assert_eq!(v.cursor, at(1, 2));
            assert_eq!(v.status, "no conflicts left");
        });
    }
}

#[gpui::test]
fn keys_say_that_a_file_has_no_conflict(cx: &mut TestAppContext) {
    let session = Session {
        files: vec![FileResolution::new("one".into(), "a\n", "b\n", "a\n")],
        other: Vec::new(),
    };
    let (view, cx) = open(cx, session, None);
    for keys in ["alt-left", "enter"] {
        view.update(cx, |v, _| v.status.clear());
        cx.simulate_keystrokes(keys);
        view.read_with(cx, |v, _| assert_eq!(v.status, "no conflict in this file"));
    }
}

#[gpui::test]
fn sides_are_taken_from_the_conflict_s_row(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    let chosen = |cx: &mut VisualTestContext, region: usize| {
        view.read_with(cx, |v, _| match &v.session.files[0].regions[region] {
            Region::Conflict {
                state: State::Chosen(choice),
                ..
            } => Some(choice.clone()),
            _ => None,
        })
    };
    let click = |cx: &mut VisualTestContext, selector: &'static str| {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "take-both-0");
    assert_eq!(chosen(cx, 0), Some(Choice::OursThenTheirs));
    // The second conflict's Theirs, though the first is the one acted on.
    click(cx, "take-theirs-2");
    assert_eq!(chosen(cx, 2), Some(Choice::Theirs));
}

#[gpui::test]
fn mark_resolved_needs_a_resolved_file(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.dispatch_action(MarkResolved);
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "one still has open conflicts");
    });
    view.update(cx, |v, _| {
        for i in [0, 2] {
            v.select_region(i);
            v.set(State::Chosen(Choice::Ours));
        }
        v.select_file(0);
    });
    cx.dispatch_action(MarkResolved);
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "one: no repository to write to");
        assert!(v.staged.is_empty());
    });
}

fn state(v: &ConflictView, file: usize, region: usize) -> State {
    match &v.session.files[file].regions[region] {
        Region::Conflict { state, .. } => state.clone(),
        other => panic!("not a conflict: {other:?}"),
    }
}

#[gpui::test]
fn enter_on_a_button_does_not_edit_the_result(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.simulate_keystrokes("tab");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert!(v.editing.is_none()));
    // The button for it does.
    let edit = cx.debug_bounds("edit-result").unwrap().center();
    cx.simulate_click(edit, gpui::Modifiers::none());
    view.read_with(cx, |v, _| assert!(v.editing.is_some()));
}

#[gpui::test]
fn edit_and_apply_the_result(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |v, _| assert!(v.editing.is_some()));

    cx.simulate_keystrokes("alt-b alt-right");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 0), State::Open, "keys go to the editor");
    });
    cx.simulate_input("z");
    cx.simulate_keystrokes("alt-enter");
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_none());
        let State::Chosen(Choice::Custom(text)) = state(v, 0, 0) else {
            panic!("not custom: {:?}", state(v, 0, 0));
        };
        assert!(text.contains('z') && text.ends_with('\n'), "{text:?}");
        assert_eq!(v.cursor, at(0, 2), "on to the next conflict");
    });

    cx.simulate_keystrokes("alt-right");
    view.read_with(cx, |v, _| {
        assert_eq!(
            state(v, 0, 2),
            State::Chosen(Choice::Theirs),
            "view has focus"
        );
    });
}

#[gpui::test]
fn escape_cancels_the_edit(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.dispatch_action(EditResult);
    cx.simulate_input("q");
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_some(), "edited: escape asks first");
        assert!(v.status.contains("escape again"), "{}", v.status);
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_none());
        assert_eq!(state(v, 0, 0), State::Open);
        assert_eq!(v.status, "4 conflicts left");
    });
    cx.simulate_keystrokes("alt-left");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 0), State::Chosen(Choice::Ours));
    });
}

/// The text of the open result editor.
fn edited_text(view: &Entity<ConflictView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, cx| {
        let open = v.editing.as_ref().expect("an open editor");
        open.editor.read(cx).editor.read(cx).value().to_string()
    })
}

/// The line (from 0) the cursor of the open result editor is on.
fn edited_line(view: &Entity<ConflictView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |v, cx| {
        let open = v.editing.as_ref().expect("an open editor");
        let editor = open.editor.read(cx).editor.read(cx);
        editor.cursor_position().line as usize
    })
}

/// Replaces the text of the open result editor.
fn retype(view: &Entity<ConflictView>, text: &str, cx: &mut VisualTestContext) {
    let editor = view.read_with(cx, |v, cx| {
        let open = v.editing.as_ref().expect("an open editor");
        open.editor.read(cx).editor.clone()
    });
    cx.update(|window, cx| editor.update(cx, |e, cx| e.set_value(text, window, cx)));
    cx.run_until_parked();
}

#[gpui::test]
fn the_whole_result_is_edited(cx: &mut TestAppContext) {
    let mut session = session();
    session.files[0] = FileResolution::new(
        "one".into(),
        "a b c\nk1\nk2\nk3\nx = 1\n",
        "A b c\nk1\nk2\nk3\nx = 2\n",
        "a b C\nk1\nk2\nk3\nx = 3\n",
    );
    let (view, cx) = open(cx, session, None);
    let before = view.read_with(cx, |v, _| v.session.files[0].clone());
    let row = cx.debug_bounds("take-ours-0");
    assert!(row.is_some(), "the rows are drawn");
    let button = cx.debug_bounds("edit-whole").expect("the button");
    cx.simulate_click(button.center(), Default::default());
    cx.run_until_parked();
    let text = edited_text(&view, cx);
    assert!(text.starts_with("<<<<<<< ours, conflict 1\n"), "{text}");
    assert!(text.contains("k3\n<<<<<<< ours, conflict 2\n"), "{text}");
    assert!(
        cx.debug_bounds("take-ours-0").is_none(),
        "the editor is in the rows' place"
    );

    // The first conflict settled, a line of the kept ones changed, and the second conflict left.
    let second = text.find("<<<<<<< ours, conflict 2").expect("the second");
    retype(
        &view,
        &format!("mine\nk1\nkept\nk3\n{}", &text[second..]),
        cx,
    );
    cx.simulate_keystrokes("alt-enter");
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_none());
        assert_eq!(
            state(v, 0, 0),
            State::Chosen(Choice::Custom("mine\n".into()))
        );
        // The kept text is split, so that only the changed line is an edit.
        let regions = &v.session.files[0].regions;
        assert_eq!(regions.len(), 5);
        let kept = &regions[2];
        assert_eq!(kept.result().as_deref(), Some("kept\n"));
        assert_eq!(kept.ours(), "k2\n", "the sides stay as they were");
        assert_eq!(
            conflicts::settled_by(kept).map(|(label, _)| label),
            Some("edited")
        );
        assert_eq!(state(v, 0, 4), State::Open);
        assert_eq!(v.cursor, at(0, 4), "at the conflict that is left");
        assert_eq!(v.status, "3 conflicts left");
        assert!(v.has_unwritten());
    });

    // One undo takes all of it back, and choices are made as before.
    cx.simulate_keystrokes("secondary-z");
    view.read_with(cx, |v, _| {
        assert_eq!(v.session.files[0], before);
        assert_eq!(v.cursor, at(0, 0));
        assert_eq!(v.status, "4 conflicts left");
        assert!(!v.has_unwritten());
    });
    cx.simulate_keystrokes("alt-left");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 0), State::Chosen(Choice::Ours));
    });
}

#[gpui::test]
fn a_whole_result_with_part_of_a_conflict_s_markers_stays_open(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    view.update(cx, |v, _| v.select_region(2));
    cx.simulate_keystrokes("shift-enter");
    cx.run_until_parked();
    let text = edited_text(&view, cx);
    let current = text.lines().nth(edited_line(&view, cx));
    assert_eq!(current, Some("<<<<<<< ours, conflict 2"));
    let broken = text.replace("<<<<<<< ours, conflict 2\n", "");
    let markers = broken.lines().enumerate();
    let (left, _) = (markers.filter(|(_, l)| l.starts_with("|||||||")).last()).expect("a marker");
    retype(&view, &broken, cx);
    cx.simulate_keystrokes("alt-enter");
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_some(), "the edits are kept");
        assert!(v.status.starts_with("line "), "{}", v.status);
        assert_eq!(state(v, 0, 0), State::Open);
        assert_eq!(state(v, 0, 2), State::Open);
    });
    assert_eq!(edited_text(&view, cx), broken);
    assert_eq!(edited_line(&view, cx), left, "at the marker that is left");
    // An edit that is dropped asks first, as a conflict's does.
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(v.editing.is_some()));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_none());
        assert_eq!(v.status, "4 conflicts left");
        assert!(!v.has_unwritten());
    });
}

#[gpui::test]
fn what_is_typed_in_the_whole_result_is_not_the_view_s_keys(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.simulate_keystrokes("shift-enter");
    // `shift-n` goes to the next conflict in the view.
    cx.simulate_keystrokes("shift-n shift-p");
    cx.simulate_input("NP");
    cx.run_until_parked();
    let text = edited_text(&view, cx);
    assert!(text.contains("NP"), "{text}");
    view.read_with(cx, |v, _| assert_eq!(v.cursor, at(0, 0)));

    // Nor is what is typed in the editor's own boxes, such as vim's `:`.
    cx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes(": u");
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_some());
        assert_eq!(
            v.status,
            "editing the result: alt-enter applies, escape cancels"
        );
    });
}

#[gpui::test]
fn choices_wait_for_the_whole_result_s_edit(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.dispatch_action(EditWholeResult);
    let refused = "finish editing the whole result first";
    view.update(cx, |v, cx| {
        v.set(State::Chosen(Choice::Ours));
        assert_eq!((state(v, 0, 0), v.status.as_str()), (State::Open, refused));
        v.status.clear();
        v.magic_wand();
        assert_eq!((state(v, 0, 0), v.status.as_str()), (State::Open, refused));
        v.status.clear();
        v.undo();
        assert_eq!(v.status, refused);
        v.status.clear();
        v.mark_resolved(cx);
        assert_eq!(v.status, refused);
        let taken = v.take(Path::new("one"), 1, Some(Take::Ours), None, false, cx);
        assert!(taken.is_err_and(|e| e.contains("the user is editing")));
        // The other file's conflicts are not in the editor.
        let taken = v.take(Path::new("two"), 0, Some(Take::Ours), None, false, cx);
        assert_eq!(taken, Ok(()));
    });

    // The other file shows its rows, and editing again goes back to the editor.
    let other = cx.debug_bounds("conflict-file-1").expect("the other file");
    cx.simulate_click(other.center(), Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("take-ours-2").is_some());
    cx.dispatch_action(EditWholeResult);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.file, 0);
        assert!(v.status.starts_with("finish editing"), "{}", v.status);
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_none(), "nothing was typed");
        assert_eq!(state(v, 0, 0), State::Open);
    });
}

#[gpui::test]
fn undoing_the_whole_result_s_edit_waits_for_the_one_open(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.dispatch_action(EditWholeResult);
    let text = edited_text(&view, cx);
    let second = text.find("<<<<<<< ours, conflict 2").expect("the second");
    retype(&view, &format!("mine\nkeep\n{}", &text[second..]), cx);
    cx.simulate_keystrokes("alt-enter");
    view.read_with(cx, |v, _| assert_eq!(v.cursor, at(0, 2)));

    cx.simulate_keystrokes("enter");
    retype(&view, "typed", cx);
    view.update(cx, |v, _| {
        v.undo();
        assert_eq!(v.status, "finish editing the result first");
    });
    cx.simulate_keystrokes("alt-enter");
    view.update(cx, |v, _| {
        assert_eq!(v.session.files[0].result(), "mine\nkeep\ntyped\n");
        v.undo();
        assert_eq!(state(v, 0, 2), State::Open);
        v.undo();
        assert_eq!(state(v, 0, 0), State::Open);
        assert_eq!(v.session.files[0], session().files[0]);
    });
}

#[gpui::test]
fn an_open_edit_is_kept(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.dispatch_action(EditResult);
    cx.simulate_input("z");
    // Editing again, or stepping the operation, keeps the edit.
    cx.update(|window, cx| view.update(cx, |v, cx| v.edit(window, cx)));
    cx.dispatch_action(detente_gui::ContinueOperation);
    view.read_with(cx, |v, cx| {
        let open = v.editing.as_ref().expect("still editing");
        assert!(open.editor.read(cx).editor.read(cx).value().contains('z'));
        assert!(v.status.starts_with("finish editing"), "{}", v.status);
    });
}

#[gpui::test]
fn an_unchanged_edit_keeps_blank_lines(cx: &mut TestAppContext) {
    let file = FileResolution::new("one".into(), "a\n", "a\nb\n\n", "a\nc\n");
    let session = Session {
        files: vec![file],
        other: Vec::new(),
    };
    let (view, cx) = open(cx, session, None);
    cx.dispatch_action(EditResult);
    cx.simulate_keystrokes("alt-enter");
    view.read_with(cx, |v, _| {
        assert_eq!(
            state(v, 0, 1),
            State::Chosen(Choice::Custom("b\n\n".into()))
        );
    });
}

#[gpui::test]
fn an_edit_keeps_a_crlf_file_s_line_breaks(cx: &mut TestAppContext) {
    let text = |a: &str, b: &str| format!("{a}\r\nkeep\r\n{b}\r\n");
    let file = FileResolution::new(
        "one".into(),
        &text("1", "2"),
        &text("x", "y"),
        &text("z", "w"),
    );
    let session = Session {
        files: vec![file],
        other: Vec::new(),
    };
    let (view, cx) = open(cx, session, None);
    let result =
        |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.session.files[0].result());
    cx.dispatch_action(EditResult);
    assert_eq!(
        edited_text(&view, cx),
        "x",
        "without a part of its line break"
    );
    retype(&view, "p\nq", cx);
    cx.simulate_keystrokes("alt-enter");
    view.update(cx, |v, cx| {
        let taken = v.take(Path::new("one"), 1, None, Some("r\ns".into()), false, cx);
        assert_eq!(taken, Ok(()));
        v.credit(Path::new("one"), 1, conflicts::By::default(), None, cx);
    });
    assert_eq!(result(cx), "p\r\nq\r\nkeep\r\nr\r\ns\r\n");
    // Which is still the agent's, to be changed by it.
    let refused = view.read_with(cx, |v, _| v.check_not_users(Path::new("one"), 1));
    assert_eq!(refused, Ok(()));

    cx.dispatch_action(EditWholeResult);
    retype(&view, "p\r\nkept\ns", cx);
    cx.simulate_keystrokes("alt-enter");
    assert_eq!(result(cx), "p\r\nkept\r\ns\r\n");
}

#[gpui::test]
fn text_put_in_an_empty_conflict_ends_its_line(cx: &mut TestAppContext) {
    // Ours deleted the line theirs changed: the conflict is empty on our side.
    let file = FileResolution::new("one".into(), "x\nold\ny\n", "x\ny\n", "x\nnew\ny\n");
    let session = Session {
        files: vec![file],
        other: Vec::new(),
    };
    let (view, cx) = open(cx, session, None);
    cx.dispatch_action(EditResult);
    cx.simulate_input("kept");
    cx.simulate_keystrokes("alt-enter");
    view.read_with(cx, |v, _| {
        assert_eq!(
            state(v, 0, 1),
            State::Chosen(Choice::Custom("kept\n".into()))
        );
    });
}

/// A conflict on the first line and one after 1200 unchanged lines.
fn far_conflict() -> Session {
    let keep = "keep\n".repeat(1200);
    let file = FileResolution::new(
        "one".into(),
        &format!("a\n{keep}x\n"),
        &format!("A\n{keep}X\n"),
        &format!("b\n{keep}y\n"),
    );
    Session {
        files: vec![file],
        other: Vec::new(),
    }
}

#[gpui::test]
fn the_result_editor_numbers_the_file_s_lines(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, far_conflict(), None);
    let editor = |view: &Entity<ConflictView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            v.editing.as_ref().expect("editing").editor.clone()
        })
    };
    let gutter = |view: &Entity<ConflictView>, cx: &mut VisualTestContext| {
        let code = editor(view, cx);
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            code.read(cx).editor.read(cx).line_number_width()
        })
    };
    cx.dispatch_action(EditResult);
    assert_eq!(editor(&view, cx).read_with(cx, |c, _| c.first_line), 0);
    let near = gutter(&view, cx);
    cx.update(|window, cx| view.update(cx, |v, cx| v.cancel_edit(true, window, cx)));

    view.update(cx, |v, _| v.select_region(2));
    cx.dispatch_action(EditResult);
    let code = editor(&view, cx);
    code.read_with(cx, |c, cx| {
        assert_eq!(c.first_line, 1201);
        assert_eq!(c.position_text(cx), "Ln 1202, Col 1");
        // Go to Line and `:N` take the file's numbers.
        assert_eq!(c.text_line(1201), 0);
        assert_eq!(
            c.text_line(3),
            0,
            "a line before the text goes to its first"
        );
    });
    // Four digits where the editor's own numbers take three.
    assert!(gutter(&view, cx) > near, "the gutter widens for 1202");

    // A conflict above settled with more lines moves its lines down.
    view.update(cx, |v, _| {
        v.session.files[0].set(0, State::Chosen(Choice::Custom("x\ny\n".into())));
    });
    gutter(&view, cx);
    code.read_with(cx, |c, cx| {
        assert_eq!(c.first_line, 1202);
        assert_eq!(c.position_text(cx), "Ln 1203, Col 1");
    });
}

#[gpui::test]
fn vim_line_numbers_in_the_result_editor_are_the_file_s(cx: &mut TestAppContext) {
    let keep = "keep\n".repeat(20);
    let file = FileResolution::new(
        "one".into(),
        &format!("{keep}a\nb\nc\n"),
        &format!("{keep}A\nB\nC\n"),
        &format!("{keep}1\n2\n3\n"),
    );
    let session = Session {
        files: vec![file],
        other: Vec::new(),
    };
    let (view, cx) = open(cx, session, None);
    cx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    cx.run_until_parked();
    cx.dispatch_action(EditResult);
    cx.run_until_parked();
    let ex = |command: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(command);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    let code = view.read_with(cx, |v, _| {
        v.editing.as_ref().expect("editing").editor.clone()
    });
    // The conflict's lines are 21 to 23 of the file.
    ex("22", cx);
    let line = |cx: &mut VisualTestContext| {
        code.read_with(cx, |c, cx| c.editor.read(cx).cursor_position().line)
    };
    assert_eq!(line(cx), 1);
    ex("22,23s/./z/", cx);
    let text = |cx: &mut VisualTestContext| {
        code.read_with(cx, |c, cx| c.editor.read(cx).value().to_string())
    };
    assert_eq!(text(cx), "A\nz\nz");
    // Lines of the file outside the conflict are not the result's.
    for (range, outside) in [("3,4", 3), ("21,30", 30)] {
        ex(&format!("{range}s/./q/"), cx);
        assert_eq!(text(cx), "A\nz\nz", "{range}");
        let status = code.read_with(cx, |c, _| c.status.clone());
        assert_eq!(
            status,
            format!("line {outside} is not in the result being edited")
        );
    }
}

#[gpui::test]
fn edit_needs_a_conflict(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    view.update(cx, |v, _| v.select_region(1));
    cx.dispatch_action(EditResult);
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_none(), "region 1 is unchanged")
    });
}

#[gpui::test]
fn a_long_conflict_is_laid_out_near_the_view_only(cx: &mut TestAppContext) {
    let lines =
        |side: &str, n: usize| -> String { (0..n).map(|i| format!("{side} {i}\n")).collect() };
    let (ours, theirs) = (lines("ours", 3000), lines("theirs", 1000));
    let session = Session {
        files: vec![FileResolution::new("big".into(), "base\n", &ours, &theirs)],
        other: Vec::new(),
    };
    let (view, cx) = open(cx, session, None);
    let drawn = |cx: &mut VisualTestContext, line: &'static str| {
        cx.run_until_parked();
        cx.debug_bounds(line).is_some()
    };
    assert!(drawn(cx, "Ours-0-0") && drawn(cx, "Theirs-0-0") && drawn(cx, "take-ours-0"));
    assert!(!drawn(cx, "Ours-0-200"), "far below the view");
    view.read_with(cx, |v, _| assert!(v.rows_built < 20, "{}", v.rows_built));

    // Its last lines are ours alone, and its buttons stay at its top.
    cx.simulate_keystrokes("end");
    assert!(drawn(cx, "Ours-0-2999"));
    for line in ["Ours-0-0", "Theirs-0-999", "take-ours-0"] {
        assert!(!drawn(cx, line), "{line}");
    }

    // A match is gone to in the row it is in.
    cx.simulate_keystrokes("secondary-f");
    cx.simulate_input("theirs 777");
    cx.run_until_parked();
    assert!(drawn(cx, "Theirs-0-777"));
    cx.simulate_keystrokes("escape");

    // A longer result has more rows, and taking it back fewer again.
    cx.simulate_keystrokes("alt-shift-left end");
    assert!(drawn(cx, "Result-0-3999"));
    assert!(!drawn(cx, "Ours-0-2999"));
    cx.simulate_keystrokes("secondary-z end");
    assert!(drawn(cx, "Ours-0-2999"));
    view.read_with(cx, |v, _| assert!(v.rows_built < 200, "{}", v.rows_built));
}

/// `n` conflicts of a line, each after an unchanged one.
fn many_conflicts(n: usize) -> Session {
    let text = |side: &str| -> String {
        (0..n)
            .map(|i| format!("keep {i}\nx{i} = {side}\n"))
            .collect()
    };
    let file = FileResolution::new("big".into(), &text("1"), &text("2"), &text("3"));
    assert_eq!(file.regions.len(), 2 * n);
    Session {
        files: vec![file],
        other: Vec::new(),
    }
}

#[gpui::test]
fn keys_scroll_the_conflicts(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, many_conflicts(500), None);
    let press = |cx: &mut VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.scroll_top())
    };
    let pages = |cx: &mut VisualTestContext, down: &str, up: &str| {
        let page = press(cx, down);
        assert!((10..100).contains(&page), "{page}");
        assert!(press(cx, down) > page);
        assert_eq!(press(cx, &format!("{up} {up}")), 0);
    };
    let lines = |cx: &mut VisualTestContext, down: &str, up: &str| {
        let four = press(cx, &[down; 4].join(" "));
        assert!((2..8).contains(&four), "{four}");
        assert_eq!(press(cx, &[up; 4].join(" ")), 0);
    };
    pages(cx, "pagedown", "pageup");
    lines(cx, "down", "up");
    let last = press(cx, "end");
    assert!(last > 900, "{last}");
    // Over rows not laid out before, a page is still about a page.
    let above = press(cx, "pageup");
    assert!((last - 100..last).contains(&above), "{above} of {last}");
    assert_eq!(press(cx, "home"), 0);
    view.read_with(cx, |v, _| assert_eq!(v.cursor, at(0, 1), "it stays"));
    // Several before a frame stop at rows not laid out yet.
    cx.update(|window, cx| {
        for _ in 0..5 {
            window.dispatch_action(Box::new(detente_gui::PageDown), cx);
        }
    });
    let some = view.read_with(cx, |v, _| v.scroll_top());
    assert!((40..200).contains(&some), "{some} of {last}");
    assert_eq!(press(cx, "home"), 0);

    cx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    cx.run_until_parked();
    pages(cx, "ctrl-d", "ctrl-u");
    lines(cx, "j", "k");
    assert_eq!(press(cx, "shift-g"), last);
    assert_eq!(press(cx, "g g"), 0);
}

#[gpui::test]
fn a_step_shows_the_whole_conflict(cx: &mut TestAppContext) {
    // Ten lines of each side, after three unchanged ones.
    let text = |side: &str| -> String {
        let of = |i: usize| {
            let lines = (0..10).map(|n| format!("x{i}.{n} = {side}\n"));
            format!("keep {i}\nand\nthis\n{}", lines.collect::<String>())
        };
        (0..30).map(of).collect()
    };
    let file = FileResolution::new("big".into(), &text("1"), &text("2"), &text("3"));
    let session = Session {
        files: vec![file],
        other: Vec::new(),
    };
    let (view, cx) = open(cx, session, None);
    for keys in ["f7"; 29].into_iter().chain(["shift-f7"; 29]) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        let region = view.read_with(cx, |v, _| v.cursor.unwrap().region);
        let seen = cx.debug_bounds("conflict-files").unwrap();
        for line in [0, 9] {
            let bounds = cx.debug_bounds(format!("Ours-{region}-{line}").leak());
            let bounds = bounds.unwrap_or_else(|| panic!("{keys}: {region}, {line}"));
            assert!(
                bounds.top() >= seen.top() && bounds.bottom() <= seen.bottom(),
                "{keys}: {region}, {line}"
            );
        }
    }
}

#[gpui::test]
fn large_files_build_only_rows_in_view(cx: &mut TestAppContext) {
    let session = many_conflicts(2000);
    let regions = session.files[0].regions.len();
    let (view, cx) = open(cx, session, None);
    view.read_with(cx, |v, _| {
        assert!(v.rows_built > 0);
        assert!(v.rows_built < 200, "built {} rows", v.rows_built);
        assert_eq!(v.scroll_top(), 0);
    });

    cx.simulate_keystrokes("alt-up");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.cursor, at(0, regions - 1), "wrapped to the last conflict");
        assert!(
            v.scroll_top() > regions - 100,
            "scrolled to {}",
            v.scroll_top()
        );
        assert!(v.rows_built < 400, "built {} rows", v.rows_built);
    });
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap()
}

/// A merge where `main.rs` conflicts: ours calls `ours_fn`, defined in `ours.rs`, and theirs
/// `theirs_fn`, in `theirs.rs`.
fn side_definitions() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    git(d, &["config", "user.name", "t"]);
    git(d, &["config", "user.email", "t@example.com"]);
    std::fs::write(d.join("main.rs"), "x = helper();\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("main.rs"), "x = theirs_fn();\n").unwrap();
    std::fs::write(d.join("theirs.rs"), "fn theirs_fn() {}\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("main.rs"), "x = ours_fn();\n").unwrap();
    std::fs::write(d.join("ours.rs"), "fn ours_fn() {}\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "ours"]);
    git(d, &["merge", "-q", "topic"]);
    dir
}

#[gpui::test]
fn definitions_open_in_each_side_revision(cx: &mut TestAppContext) {
    let dir = side_definitions();
    let (session, repo) = detente_gui::load(dir.path()).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let code = |_: &Entity<ConflictView>, cx: &mut VisualTestContext| {
        let code = shown_code(cx).expect("a code view");
        code.read_with(cx, |code, _| (code.location.path.clone(), code.rev.clone()))
    };

    view.update(cx, |v, cx| {
        v.open_definition(Side::Ours, "ours_fn".into(), cx)
    });
    cx.run_until_parked();
    assert_eq!(code(&view, cx), ("ours.rs".into(), Some("HEAD".into())));
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "ours_fn: ours.rs:1 in HEAD")
    });

    view.update(cx, |v, cx| {
        v.open_definition(Side::Theirs, "theirs_fn".into(), cx)
    });
    cx.run_until_parked();
    assert_eq!(
        code(&view, cx),
        ("theirs.rs".into(), Some("MERGE_HEAD".into()))
    );

    view.update(cx, |v, cx| {
        v.open_definition(Side::Result, "theirs_fn".into(), cx)
    });
    cx.run_until_parked();
    assert_eq!(
        code(&view, cx),
        ("theirs.rs".into(), None),
        "merged into the work tree"
    );

    view.update(cx, |v, cx| {
        v.open_definition(Side::Ours, "theirs_fn".into(), cx)
    });
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "no definition of theirs_fn in HEAD")
    });
}

/// A merge stopped on a call: ours calls `ours_fn`, which our side defines twice and uses in a
/// second file, theirs `theirs_fn`.
fn side_calls() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let commit = |main: &str, other: Option<(&str, &str)>, message: &str| {
        std::fs::write(d.join("main.rs"), main).unwrap();
        if let Some((path, text)) = other {
            std::fs::write(d.join(path), text).unwrap();
        }
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", message]);
    };
    git(d, &["init", "-q"]);
    commit("helper();\n", None, "base");
    git(d, &["checkout", "-qb", "topic"]);
    commit(
        "theirs_fn();\n",
        Some(("theirs.rs", "fn theirs_fn() {}\n")),
        "theirs",
    );
    git(d, &["checkout", "-q", "main"]);
    let ours = "// a\n// b\n// c\nfn ours_fn() {}\n\nmod b {\n    fn ours_fn() {}\n}\n";
    commit("ours_fn();\n", Some(("ours.rs", ours)), "ours");
    git(d, &["merge", "-q", "topic"]);
    dir
}

/// Clicks the start of a line of a cell, by its selector.
fn click_line(line: &'static str, button: gpui::MouseButton, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(line).expect(line);
    let at = bounds.origin + gpui::point(gpui::px(3.), bounds.size.height / 2.);
    cx.simulate_mouse_down(at, button, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, button, gpui::Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn the_identifier_clicked_is_navigated_from(cx: &mut TestAppContext) {
    let dir = side_calls();
    let (session, repo) = detente_gui::load(dir.path()).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("shift-f12");
    assert_eq!(status(&view, cx), "click an identifier first");

    click_line("Theirs-0-0", gpui::MouseButton::Left, cx);
    let word = view
        .read_with(cx, |v, _| v.word().cloned())
        .expect("a word");
    assert_eq!((word.name.as_str(), word.side), ("theirs_fn", Side::Theirs));
    cx.simulate_keystrokes("f12");
    cx.run_until_parked();
    let code = shown_code(cx).expect("the definition");
    code.read_with(cx, |code, _| {
        assert_eq!(code.location.path, Path::new("theirs.rs"));
        assert_eq!(code.rev.as_deref(), Some("MERGE_HEAD"));
    });
    assert_eq!(status(&view, cx), "theirs_fn: theirs.rs:1 in MERGE_HEAD");
}

#[gpui::test]
fn references_are_listed_from_a_side(cx: &mut TestAppContext) {
    let dir = side_calls();
    let (session, repo) = detente_gui::load(dir.path()).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    click_line("Ours-0-0", gpui::MouseButton::Left, cx);
    cx.simulate_keystrokes("shift-f12");
    cx.run_until_parked();
    let listed = "3 references to ours_fn in HEAD";
    assert_eq!(status(&view, cx), listed);
    let code = shown_code(cx).expect("the references");
    code.read_with(cx, |code, _| {
        assert_eq!(code.choices.len(), 3);
        assert_eq!(code.choices[0].path, Path::new("main.rs"), "the file first");
        assert_eq!(code.choices_title, listed);
        assert_eq!(code.rev.as_deref(), Some("HEAD"));
    });
}

#[gpui::test]
fn a_right_click_offers_what_is_there(cx: &mut TestAppContext) {
    let dir = side_calls();
    let (session, repo) = detente_gui::load(dir.path()).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let labels = |v: &ConflictView| -> Vec<&'static str> {
        (v.menu_items(0).into_iter().flatten())
            .map(|(label, _)| label)
            .collect()
    };
    let conflict = ["Take Ours", "Take Theirs", "Edit Result"];
    view.read_with(cx, |v, _| assert_eq!(labels(v)[..3], conflict));
    click_line("Ours-0-0", gpui::MouseButton::Right, cx);
    view.read_with(cx, |v, _| {
        assert_eq!(v.word().map(|w| w.name.as_str()), Some("ours_fn"));
        let named = ["Go to Definition", "Peek Definition", "Find References"];
        assert_eq!(labels(v)[..3], named);
        assert_eq!(labels(v)[3..6], conflict);
    });
}

#[gpui::test]
fn a_definition_is_peeked_at_over_the_conflict(cx: &mut TestAppContext) {
    let dir = side_calls();
    let (session, repo) = detente_gui::load(dir.path()).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let peeked = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, _| {
            let peek = v.peek()?;
            let to = peek.shown()?;
            let lines = peek.lines();
            let (_, text) = lines.iter().find(|(number, _)| *number == to.line + 1)?;
            Some((to.line, text.trim().to_owned()))
        })
    };
    click_line("Ours-0-0", gpui::MouseButton::Left, cx);
    cx.simulate_keystrokes("alt-f12");
    assert_eq!(peeked(cx), Some((3, "fn ours_fn() {}".into())));
    assert!(cx.debug_bounds("conflict-peek").is_some());
    assert!(shown_code(cx).is_none(), "the conflicts stay in front");
    // Keys go to the peek: `down` is its next definition.
    cx.simulate_keystrokes("down");
    assert_eq!(peeked(cx), Some((6, "fn ours_fn() {}".into())));
    cx.simulate_keystrokes("down");
    assert_eq!(peeked(cx).map(|(line, _)| line), Some(3), "around");
    cx.simulate_keystrokes("escape");
    assert_eq!(peeked(cx), None);
    // The view has the keys again.
    cx.simulate_keystrokes("alt-f12 down");
    assert_eq!(peeked(cx).map(|(line, _)| line), Some(3));
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    let code = shown_code(cx).expect("the definition gone to");
    code.read_with(cx, |code, _| {
        assert_eq!(code.location.path, Path::new("ours.rs"));
        assert_eq!(code.location.line, 6);
        assert!(code.choices.is_empty(), "no picker");
    });
    view.read_with(cx, |v, _| {
        assert!(v.peek().is_none());
        assert_eq!(state(v, 0, 0), State::Open);
    });
}

/// A file with a conflict, 60 unchanged lines, and another conflict.
fn long_file() -> Session {
    let middle: String = (0..60).map(|i| format!("line {i}\n")).collect();
    let text = |a: &str, b: &str| format!("{a}\n{middle}{b}\n");
    Session {
        files: vec![FileResolution::new(
            "long".into(),
            &text("first", "last"),
            &text("first Ours needle", "last ours"),
            &text("first theirs needle", "last needle theirs"),
        )],
        other: Vec::new(),
    }
}

#[gpui::test]
fn text_is_found_across_the_columns(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, long_file(), None);
    cx.simulate_keystrokes("secondary-f");
    cx.simulate_input("needle");
    cx.run_until_parked();
    let place = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            let at = v
                .find
                .at
                .map(|i| (v.find.found[i].region, v.find.found[i].side));
            (v.find_place(), at)
        })
    };
    assert_eq!(place(cx), ("1 of 3".into(), Some((0, Side::Ours))));
    cx.simulate_keystrokes("enter");
    assert_eq!(place(cx), ("2 of 3".into(), Some((0, Side::Theirs))));
    cx.simulate_keystrokes("f3");
    assert_eq!(place(cx), ("3 of 3".into(), Some((2, Side::Theirs))));
    view.read_with(cx, |v, _| {
        assert_eq!(v.cursor, at(0, 2), "its conflict is current")
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(place(cx).0, "1 of 3", "around");
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(place(cx).0, "3 of 3");

    // Taking a side changes what the result has, and so what is found.
    view.update(cx, |v, _| v.set(State::Chosen(Choice::Theirs)));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert_eq!(place(cx).0, "4 of 4", "the result's is before theirs");

    cx.simulate_keystrokes("escape");
    view.read_with(cx, |v, _| assert!(!v.find.open));
    // The view has the keys again, and f3 goes on.
    cx.simulate_keystrokes("f3");
    assert_eq!(place(cx).0, "1 of 4");
    cx.simulate_keystrokes("alt-left");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 0), State::Chosen(Choice::Ours));
    });
}

#[gpui::test]
fn what_counts_as_a_match_is_chosen_in_conflicts(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, long_file(), None);
    let place = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        view.read_with(cx, |v, _| v.find_place())
    };
    cx.simulate_keystrokes("secondary-f");
    cx.simulate_input("line 3");
    assert_eq!(place(cx), "1 of 11", "line 3 and line 30 to 39");
    let word = cx.debug_bounds("match-word").expect("the button");
    cx.simulate_click(word.center(), gpui::Modifiers::none());
    assert_eq!(place(cx), "1 of 1");
    let regex = cx.debug_bounds("match-expression").expect("the button");
    cx.simulate_click(regex.center(), gpui::Modifiers::none());
    cx.simulate_keystrokes("secondary-f");
    cx.simulate_input("line [12]0");
    assert_eq!(place(cx), "1 of 2");
    cx.simulate_keystrokes("enter");
    assert_eq!(place(cx), "2 of 2");
    cx.simulate_input("(");
    assert_eq!(place(cx), "not a regular expression: unclosed group");
    // Finished, it goes on from where it was.
    cx.simulate_input("|x)");
    assert_eq!(place(cx), "2 of 2");
}

#[gpui::test]
fn vim_s_capital_n_goes_back_through_a_search(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, long_file(), None);
    cx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    cx.run_until_parked();
    // With no search, it goes on through the conflicts as it does without vim.
    cx.simulate_keystrokes("shift-n");
    view.read_with(cx, |v, _| assert_eq!(v.cursor, at(0, 2)));
    cx.simulate_keystrokes("shift-p");
    view.read_with(cx, |v, _| assert_eq!(v.cursor, at(0, 0)));

    cx.simulate_keystrokes("/");
    cx.simulate_input("needle");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let place = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| v.find_place());
    assert_eq!(place(cx), "1 of 3");
    cx.simulate_keystrokes("n n");
    assert_eq!(place(cx), "3 of 3");
    cx.simulate_keystrokes("shift-n");
    assert_eq!(place(cx), "2 of 3");
    view.read_with(cx, |v, _| assert_eq!(v.cursor, at(0, 0)));
}

#[gpui::test]
fn a_match_in_collapsed_text_is_shown(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, long_file(), None);
    // The match, after the first lines, the count of those hidden, and the lines before it.
    assert!(cx.debug_bounds("Ours-1-7").is_none());
    cx.simulate_keystrokes("secondary-f");
    cx.simulate_input("line 30");
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(v.find_place(), "1 of 1", "unchanged text counts once");
        assert_eq!(v.find.found[0].line, 30);
    });
    for line in ["Ours-1-7", "Result-1-7", "Theirs-1-7"] {
        assert!(cx.debug_bounds(line).is_some(), "{line}");
    }
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.update(cx, |v, _| v.select_file(0));
        window.refresh();
    });
    let text = "nowhere";
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input(text);
    cx.run_until_parked();
    assert_eq!(status(&view, cx), "\"nowhere\" is not in this file");
}

#[gpui::test]
fn back_from_a_definition_returns_to_the_conflict(cx: &mut TestAppContext) {
    let dir = side_definitions();
    let (session, repo) = detente_gui::load(dir.path()).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let conflict = view.read_with(cx, |v, _| v.cursor);
    assert!(conflict.is_some());

    view.update(cx, |v, cx| {
        v.open_definition(Side::Ours, "ours_fn".into(), cx)
    });
    cx.run_until_parked();
    let code = shown_code(cx).expect("the definition shown in a tab");
    assert_eq!(cx.read(|cx| cx.windows().len()), 1, "in the same window");

    code.update_in(cx, |c, window, cx| {
        let focus = c.editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    cx.dispatch_action(GoBack);
    cx.run_until_parked();
    assert!(shown_code(cx).is_none(), "the conflicts are shown again");
    view.read_with(cx, |v, _| assert_eq!(v.cursor, conflict));

    // Forward shows the definition again.
    cx.dispatch_action(GoForward);
    cx.run_until_parked();
    assert_eq!(shown_code(cx), Some(code));
}

#[gpui::test]
fn conflicts_open_in_a_workspace_tab_used_again(cx: &mut TestAppContext) {
    let dir = side_definitions();
    let (session, repo) = detente_gui::load(dir.path()).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let workspace = workspace(cx);
    let name = dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    workspace.read_with(cx, |ws, cx| {
        let shown = ws.active_view().expect("a tab");
        assert_eq!(shown.conflicts(), Some(&view));
        assert_eq!(shown.label(cx), format!("1 conflict in {name}"));
    });
    assert_eq!(
        cx.window_title().as_deref(),
        Some(format!("detente: conflicts in {name}").as_str())
    );

    // A file opened beside the conflicts, then the repository again: its conflict tab shows.
    workspace
        .update_in(cx, |ws, window, cx| {
            let repo = Repo::discover(dir.path()).unwrap();
            ws.open_repository(repo, Some("ours.rs".into()), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(shown_code(cx).is_some(), "the file in a tab of its own");
    workspace.update_in(cx, |ws, window, cx| ws.open_path(dir.path(), window, cx));
    cx.run_until_parked();
    workspace.read_with(cx, |ws, _| {
        assert!(matches!(ws.active_view(), Some(View::Conflicts(_))));
        assert_eq!(ws.tabs().count(), 2);
    });
    assert_eq!(cx.read(|cx| cx.windows().len()), 1);
}

#[gpui::test]
fn coming_back_to_an_edited_result_gives_the_editor_the_keys(cx: &mut TestAppContext) {
    let dir = side_definitions();
    let (session, repo) = detente_gui::load(dir.path()).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.dispatch_action(EditWholeResult);
    cx.run_until_parked();
    cx.simulate_input("a");
    assert!(edited_text(&view, cx).contains('a'));

    let workspace = workspace(cx);
    workspace
        .update_in(cx, |ws, window, cx| {
            let repo = Repo::discover(dir.path()).unwrap();
            ws.open_repository(repo, Some("ours.rs".into()), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert!(shown_code(cx).is_some(), "another tab in front");
    workspace.update_in(cx, |ws, window, cx| ws.open_path(dir.path(), window, cx));
    cx.run_until_parked();
    cx.simulate_input("bbb");
    assert!(edited_text(&view, cx).contains("bbb"));
}

/// The window's workspace.
fn workspace(cx: &mut VisualTestContext) -> Entity<Workspace> {
    cx.update(|window, cx| {
        let handle = window.window_handle();
        let windows = &cx.global::<Instance>().windows;
        let shown = windows.iter().find(|w| w.handle == handle);
        shown.expect("a workspace window").workspace.clone()
    })
}

/// The code view the window shows, if it shows one.
fn shown_code(cx: &mut VisualTestContext) -> Option<Entity<detente_gui::code::CodeView>> {
    let workspace = workspace(cx);
    workspace.read_with(cx, |ws, _| ws.active_view().and_then(|v| v.code()).cloned())
}

#[gpui::test]
fn definitions_need_a_repository(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    view.update(cx, |v, cx| v.open_definition(Side::Ours, "x".into(), cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "x: no repository to search");
    });
    assert!(shown_code(cx).is_none());
}

#[gpui::test]
fn mark_resolved_writes_and_stages(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("file"), "x = 1\n").unwrap();
    git(d, &["add", "file"]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("file"), "x = 3\n").unwrap();
    git(d, &["commit", "-qam", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("file"), "x = 2\n").unwrap();
    git(d, &["commit", "-qam", "ours"]);
    git(d, &["merge", "-q", "topic"]);

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("alt-left");
    cx.dispatch_action(MarkResolved);
    view.read_with(cx, |v, _| {
        assert_eq!(v.status, "file resolved and staged; no conflicts left");
        assert!(v.staged.contains(&0));
    });
    assert_eq!(std::fs::read_to_string(d.join("file")).unwrap(), "x = 2\n");
    assert_eq!(git(d, &["diff", "--name-only", "--diff-filter=U"]), "");
    assert!(
        detente_gui::load(d)
            .unwrap_err()
            .starts_with("no unmerged files in ")
    );
}

/// A merge stopped on a conflict in `file`, which is then edited by hand.
fn edited_conflict() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    git(d, &["config", "user.name", "t"]);
    git(d, &["config", "user.email", "t@example.com"]);
    std::fs::write(d.join("file"), "x = 1\n").unwrap();
    git(d, &["add", "file"]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("file"), "x = 3\n").unwrap();
    git(d, &["commit", "-qam", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("file"), "x = 2\n").unwrap();
    git(d, &["commit", "-qam", "ours"]);
    git(d, &["merge", "-q", "topic"]);
    std::fs::write(d.join("file"), "x = 23\n").unwrap();
    dir
}

#[gpui::test]
fn a_file_edited_by_hand_is_overwritten_when_marked_twice(cx: &mut TestAppContext) {
    let dir = edited_conflict();
    let d = dir.path();
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let read = || std::fs::read_to_string(d.join("file")).unwrap();
    cx.simulate_keystrokes("alt-left");

    cx.dispatch_action(MarkResolved);
    view.read_with(cx, |v, _| {
        assert!(
            v.status.starts_with("file was edited by hand"),
            "{}",
            v.status
        );
        assert!(v.staged.is_empty());
    });
    assert_eq!(read(), "x = 23\n");

    cx.dispatch_action(MarkResolved);
    view.read_with(cx, |v, _| assert!(v.staged.contains(&0)));
    assert_eq!(read(), "x = 2\n");

    // What the view wrote is not an edit.
    view.update(cx, |v, _| {
        v.select_region(0);
        v.set(State::Chosen(Choice::Theirs));
    });
    cx.dispatch_action(MarkResolved);
    view.read_with(cx, |v, _| assert!(v.staged.contains(&0)));
    assert_eq!(read(), "x = 3\n");
}

#[gpui::test]
fn a_result_with_markers_left_is_saved_when_marked_again(cx: &mut TestAppContext) {
    // Also edited by hand: each question is asked once.
    let dir = edited_conflict();
    let d = dir.path();
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let read = || std::fs::read_to_string(d.join("file")).unwrap();
    let take = |cx: &mut VisualTestContext, text: &str| {
        view.update(cx, |v, _| {
            v.select_region(0);
            v.set(State::Chosen(Choice::Custom(text.into())));
        })
    };
    let mark = |cx: &mut VisualTestContext| {
        cx.dispatch_action(MarkResolved);
        view.read_with(cx, |v, _| v.status.clone())
    };
    let asked = "file has a conflict marker on line 2; mark resolved again to save it as it is";
    take(cx, "x = 2\n<<<<<<< HEAD\n");
    assert_eq!(mark(cx), asked);
    assert_eq!(read(), "x = 23\n");
    // A change in between asks again.
    take(cx, "x = 4\n<<<<<<< HEAD\n");
    assert_eq!(mark(cx), asked);
    assert!(mark(cx).starts_with("file was edited by hand"));
    assert_eq!(read(), "x = 23\n");
    assert_eq!(mark(cx), "file resolved and staged; no conflicts left");
    assert_eq!(read(), "x = 4\n<<<<<<< HEAD\n");
}

#[gpui::test]
fn longer_markers_git_wrote_are_not_edits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    git(d, &["config", "user.name", "t"]);
    git(d, &["config", "user.email", "t@example.com"]);
    std::fs::write(d.join(".gitattributes"), "file conflict-marker-size=9\n").unwrap();
    std::fs::write(d.join("file"), "a\nx = 1\nb\ny = 1\nc\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("file"), "a\nx = 3\nb\ny = 3\nc\n").unwrap();
    git(d, &["commit", "-qam", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("file"), "a\nx = 2\nb\ny = 2\nc\n").unwrap();
    git(d, &["commit", "-qam", "ours"]);
    git(d, &["merge", "-q", "topic"]);
    assert!(
        std::fs::read_to_string(d.join("file"))
            .unwrap()
            .contains("<<<<<<<<< ")
    );

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    view.update(cx, |v, _| {
        for region in 0..v.session.files[0].regions.len() {
            v.select_region(region);
            v.set(State::Chosen(Choice::Ours));
        }
    });
    cx.dispatch_action(MarkResolved);
    view.read_with(cx, |v, _| {
        assert!(v.staged.contains(&0), "{}", v.status);
    });
    let written = std::fs::read_to_string(d.join("file")).unwrap();
    assert_eq!(written, "a\nx = 2\nb\ny = 2\nc\n");
}

#[gpui::test]
fn files_through_a_filter_are_compared_and_written_as_git_does(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    git(d, &["config", "user.name", "t"]);
    git(d, &["config", "user.email", "t@example.com"]);
    // Upper case in the repository, lower case in the work tree.
    git(d, &["config", "filter.up.clean", "tr a-z A-Z"]);
    git(d, &["config", "filter.up.smudge", "tr A-Z a-z"]);
    std::fs::write(d.join(".gitattributes"), "file filter=up\n").unwrap();
    std::fs::write(d.join("file"), "x = 1\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("file"), "x = 3\n").unwrap();
    git(d, &["commit", "-qam", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("file"), "x = 2\n").unwrap();
    git(d, &["commit", "-qam", "ours"]);
    git(d, &["merge", "-q", "topic"]);
    let read = || std::fs::read_to_string(d.join("file")).unwrap();
    assert!(read().contains("<<<<<<< head\nx = 2\n"), "{}", read());

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("alt-left");
    cx.dispatch_action(MarkResolved);
    view.read_with(cx, |v, _| {
        assert!(v.staged.contains(&0), "not an edit: {}", v.status);
    });
    assert_eq!(read(), "x = 2\n", "written through the smudge filter");
    assert_eq!(git(d, &["show", ":file"]), "X = 2\n");
}

#[gpui::test]
fn continuing_keeps_a_file_edited_and_added_with_git(cx: &mut TestAppContext) {
    let dir = edited_conflict();
    let d = dir.path();
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("alt-left");

    cx.dispatch_action(ContinueOperation);
    view.read_with(cx, |v, _| {
        assert!(
            v.status.starts_with("file was edited by hand"),
            "{}",
            v.status
        );
        assert!(!v.busy);
    });

    git(d, &["add", "file"]);
    go_on(cx);
    view.read_with(cx, |v, _| assert_eq!(v.status, finished(d, "merge")));
    assert_eq!(git(d, &["show", "HEAD:file"]), "x = 23\n");
}

/// A repository on `topic` whose two commits conflict with `main`, one in `f` and one in `g`.
/// The identity is in the repository's config, so the view's git commands can commit.
fn two_conflicting_commits() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    git(d, &["config", "user.name", "t"]);
    git(d, &["config", "user.email", "t@example.com"]);
    std::fs::write(d.join("f"), "base\n").unwrap();
    std::fs::write(d.join("g"), "base\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("f"), "topic\n").unwrap();
    git(d, &["commit", "-qam", "topic f"]);
    std::fs::write(d.join("g"), "topic\n").unwrap();
    git(d, &["commit", "-qam", "topic g"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("f"), "main\n").unwrap();
    std::fs::write(d.join("g"), "main\n").unwrap();
    git(d, &["commit", "-qam", "main"]);
    dir
}

fn status(view: &Entity<ConflictView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |v, _| v.status.clone())
}

/// Continue, then Continue again with the message it showed.
fn go_on(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.dispatch_action(ContinueOperation);
        cx.run_until_parked();
    }
}

#[gpui::test]
fn continuing_shows_the_message_to_edit(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("alt-right alt-right");
    let message = |view: &Entity<ConflictView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            (v.message.as_ref()).map(|input| input.read(cx).value().to_string())
        })
    };
    assert_eq!(message(&view, cx), None);

    cx.dispatch_action(ContinueOperation);
    cx.run_until_parked();
    assert_eq!(message(&view, cx).as_deref(), Some("Merge branch 'topic'"));
    assert_eq!(status(&view, cx), "edit the commit message, then continue");
    view.read_with(cx, |v, _| assert_eq!(v.operation, Some(Operation::Merge)));

    // Closed, and opened again.
    cx.simulate_keystrokes("escape");
    assert_eq!(message(&view, cx), None);
    cx.dispatch_action(ContinueOperation);
    cx.run_until_parked();
    assert!(cx.debug_bounds("commit-message").is_some());

    let input = view.read_with(cx, |v, _| v.message.clone().unwrap());
    cx.update(|window, cx| input.update(cx, |state, cx| state.set_value(" ", window, cx)));
    cx.dispatch_action(ContinueOperation);
    assert_eq!(status(&view, cx), "the commit message is empty");

    let mine = "#9 mine\n\n# why";
    cx.update(|window, cx| input.update(cx, |state, cx| state.set_value(mine, window, cx)));
    cx.simulate_keystrokes("secondary-enter");
    cx.run_until_parked();
    assert_eq!(status(&view, cx), finished(d, "merge"));
    assert_eq!(message(&view, cx), None);
    assert_eq!(git(d, &["log", "-1", "--format=%B"]).trim_end(), mine);
}

#[gpui::test]
fn a_pick_with_nothing_left_is_skipped_not_continued(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["cherry-pick", "topic~1"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("alt-left");
    cx.dispatch_action(ContinueOperation);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert!(v.message.is_none(), "no message for a commit not made");
        assert!(v.nothing_left);
        assert_eq!(v.operation, Some(Operation::CherryPick));
    });
    assert_eq!(status(&view, cx), "nothing is left of this commit: skip it");

    // Taking the other side leaves something to commit.
    cx.simulate_keystrokes("alt-backspace alt-right");
    view.read_with(cx, |v, _| assert!(!v.nothing_left));
    cx.dispatch_action(ContinueOperation);
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.message.is_some() && !v.nothing_left));
    cx.simulate_keystrokes("escape alt-backspace alt-left");
    cx.dispatch_action(ContinueOperation);
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.nothing_left));

    cx.dispatch_action(SkipOperation);
    cx.dispatch_action(SkipOperation);
    cx.run_until_parked();
    assert_eq!(status(&view, cx), "cherry-pick finished");
    assert_eq!(git(d, &["log", "-1", "--format=%s"]), "main\n");
}

#[gpui::test]
fn rebase_continues_into_the_next_conflict(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["checkout", "-q", "topic"]);
    git(d, &["rebase", "-q", "main"]);

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let sides = |view: &Entity<ConflictView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            let (ours, theirs) = v.sides.clone();
            (ours.unwrap(), theirs.unwrap())
        })
    };
    view.read_with(cx, |v, _| assert_eq!(v.operation, Some(Operation::Rebase)));
    let (ours, theirs) = sides(&view, cx);
    assert_eq!(ours, "onto main", "the rebase starts on main");
    assert_eq!(theirs, "your commit 1 of 2: topic f");

    cx.dispatch_action(ContinueOperation);
    assert_eq!(
        status(&view, cx),
        "1 conflict left; resolve them before continuing"
    );

    cx.simulate_keystrokes("alt-right");
    go_on(cx);
    assert_eq!(
        status(&view, cx),
        "the rebase stopped again; 1 conflict left"
    );
    view.read_with(cx, |v, _| {
        assert_eq!(v.session.files.len(), 1);
        assert_eq!(v.session.files[0].path, Path::new("g"));
        assert_eq!((v.file, v.cursor), (0, at(0, 0)));
        assert!(v.staged.is_empty());
    });
    let (ours, theirs) = sides(&view, cx);
    assert_eq!(ours, "onto main", "the commit replayed does not name it");
    assert_eq!(theirs, "your commit 2 of 2: topic g");
    assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "topic\n");

    cx.simulate_keystrokes("alt-right");
    go_on(cx);
    assert_eq!(status(&view, cx), finished(d, "rebase"));
    view.read_with(cx, |v, _| {
        assert_eq!(v.operation, None);
        assert!(v.session.files.is_empty());
    });
    assert_eq!(std::fs::read_to_string(d.join("g")).unwrap(), "topic\n");
    assert_eq!(git(d, &["log", "-1", "--format=%s"]), "topic g\n");
}

#[gpui::test]
fn conflicts_git_resolves_as_before_are_continued(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["config", "rerere.enabled", "true"]);
    git(d, &["config", "rerere.autoupdate", "true"]);
    git(d, &["merge", "-q", "topic"]);
    std::fs::write(d.join("g"), "both\n").unwrap();
    git(d, &["add", "g"]);
    git(d, &["rerere"]);
    git(d, &["merge", "--abort"]);
    // Another conflict than the one in `g`, which git would resolve too.
    std::fs::write(d.join("f"), "main's f\n").unwrap();
    git(d, &["commit", "-qam", "main f"]);
    git(d, &["checkout", "-q", "topic"]);
    git(d, &["rebase", "-q", "main"]);

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let marked = |cx: &mut VisualTestContext| {
        let workspace = workspace(cx);
        workspace.read_with(cx, |ws, _| ws.tree.marks.clone())
    };
    assert_eq!(marked(cx), [("f".into(), 'U')].into());
    cx.simulate_keystrokes("alt-right");
    go_on(cx);
    assert_eq!(
        status(&view, cx),
        "the rebase stopped again; no conflicts left: continue the rebase"
    );
    assert_eq!(marked(cx), [("g".into(), 'M')].into());
    go_on(cx);
    assert_eq!(status(&view, cx), finished(d, "rebase"));
    assert_eq!(marked(cx), [].into(), "the file tree says so too, at once");
    assert_eq!(git(d, &["show", "HEAD:g"]), "both\n");
}

#[gpui::test]
fn a_finished_rebase_shows_the_conflicts_of_stashed_changes(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["config", "rebase.autoStash", "true"]);
    git(d, &["checkout", "-qb", "one", "topic~1"]);
    std::fs::write(d.join("g"), "mine\n").unwrap();
    git(d, &["rebase", "-q", "main"]);

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("alt-right");
    go_on(cx);
    let said = status(&view, cx);
    let done = finished(d, "rebase") + ", but your uncommitted changes conflict with it";
    assert!(said.starts_with(&done), "{said}");
    assert!(said.ends_with("stash too; 1 conflict left"), "{said}");
    view.read_with(cx, |v, _| {
        assert_eq!(v.operation, None);
        assert_eq!(v.session.files[0].path, Path::new("g"));
    });
}

#[gpui::test]
fn rebase_skips_a_commit(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["checkout", "-q", "topic"]);
    git(d, &["rebase", "-q", "main"]);

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    // Asked first, as abort is: the commit's resolutions would be lost.
    cx.dispatch_action(SkipOperation);
    cx.run_until_parked();
    assert_eq!(
        status(&view, cx),
        "skip this commit? its resolutions are lost"
    );
    cx.dispatch_action(SkipOperation);
    cx.run_until_parked();
    assert_eq!(
        status(&view, cx),
        "the rebase stopped again; 1 conflict left"
    );
    assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "main\n");
}

#[test]
fn files_with_nul_bytes_are_left_to_git() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    std::fs::write(d.join("b"), "x\0base\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("b"), "x\0topic\n").unwrap();
    git(d, &["commit", "-qam", "topic"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("b"), "x\0main\n").unwrap();
    git(d, &["commit", "-qam", "main"]);
    git(d, &["merge", "-q", "topic"]);
    let (session, _) = detente_gui::load(d).unwrap();
    assert!(session.files.is_empty(), "not a text merge");
    let reasons: Vec<String> = (session.other.iter())
        .map(|(path, error)| format!("{}: {}", path.display(), error.message))
        .collect();
    assert_eq!(reasons, ["b: a binary file"]);
}

#[gpui::test]
fn continue_waits_for_conflicts_git_resolves(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    // g also deleted on a branch of main: a conflict that is not a text merge.
    git(d, &["checkout", "-qb", "gone", "main~1"]);
    git(d, &["rm", "-q", "g"]);
    git(d, &["commit", "-qm", "gone"]);
    git(d, &["checkout", "-q", "topic"]);
    git(d, &["merge", "-q", "gone"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    view.read_with(cx, |v, _| {
        assert_eq!(v.session.other.len(), 1, "{:?}", v.session.other);
        assert_eq!(v.session.open_count(), 0);
    });
    cx.dispatch_action(ContinueOperation);
    cx.run_until_parked();
    assert_eq!(status(&view, cx), "keep a side of g before continuing");
    view.read_with(cx, |v, _| assert_eq!(v.operation, Some(Operation::Merge)));
}

#[gpui::test]
fn non_text_conflicts_keep_a_side(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    // g deleted on one branch of main, f on another.
    git(d, &["checkout", "-qb", "gone", "main~1"]);
    git(d, &["rm", "-q", "f", "g"]);
    git(d, &["commit", "-qm", "gone"]);
    git(d, &["checkout", "-q", "topic"]);
    git(d, &["merge", "-q", "gone"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let reasons = |view: &Entity<ConflictView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| {
            (v.session.other.iter())
                .map(|(path, error)| format!("{}: {}", path.display(), error.message))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        reasons(&view, cx),
        [
            "f: changed on our side and deleted on theirs",
            "g: changed on our side and deleted on theirs"
        ]
    );
    // Each counts as a conflict left, though neither is one of text.
    view.read_with(cx, |v, _| {
        assert_eq!(v.summary(), "2 conflicts left");
        assert!(v.label().starts_with("2 conflicts"), "{}", v.label());
    });

    view.update(cx, |v, _| v.keep_side(0, Keep::Ours)).unwrap();
    assert_eq!(status(&view, cx), "kept our version of f");
    assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "topic\n");
    view.update(cx, |v, _| v.keep_side(0, Keep::Theirs))
        .unwrap();
    assert_eq!(status(&view, cx), "deleted g, as their side did");
    assert!(!d.join("g").exists());
    assert_eq!(reasons(&view, cx), Vec::<String>::new());

    go_on(cx);
    view.read_with(cx, |v, _| assert_eq!(v.operation, None));
    let tree = git(d, &["ls-tree", "--name-only", "HEAD"]);
    assert_eq!(tree, "f\n");
}

#[gpui::test]
fn a_side_kept_of_a_non_text_conflict_can_be_undone_in_place(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["checkout", "-qb", "gone", "main~1"]);
    git(d, &["rm", "-q", "f", "g"]);
    git(d, &["commit", "-qm", "gone"]);
    git(d, &["checkout", "-q", "topic"]);
    git(d, &["merge", "-q", "gone"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let stages = git(d, &["ls-files", "-s", "f"]);
    assert!(
        stages.contains("\t") && stages.lines().count() >= 2,
        "{stages}"
    );

    view.update(cx, |v, cx| {
        let kept = v.keep_side(0, Keep::Ours);
        cx.notify();
        kept
    })
    .unwrap();
    cx.run_until_parked();
    // Its row stays first, marked, and the other one is still open.
    assert!(cx.debug_bounds("conflict-kept-0").is_some());
    let kept = cx.debug_bounds("conflict-kept-0").unwrap();
    let open = cx.debug_bounds("conflict-other-0").unwrap();
    assert!(kept.origin.y < open.origin.y);
    assert_eq!(git(d, &["ls-files", "-s", "f"]).lines().count(), 1);

    cx.simulate_keystrokes("secondary-z");
    assert_eq!(status(&view, cx), "put f back as it was");
    assert_eq!(git(d, &["ls-files", "-s", "f"]), stages);
    assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "topic\n");
    view.read_with(cx, |v, _| {
        let paths: Vec<&Path> = v.session.other.iter().map(|(p, _)| p.as_path()).collect();
        assert_eq!(paths, [Path::new("f"), Path::new("g")]);
    });
    assert!(cx.debug_bounds("conflict-kept-0").is_none());

    // What was made of the file since is not undone with it.
    view.update(cx, |v, _| v.keep_side(0, Keep::Ours)).unwrap();
    std::fs::write(d.join("f"), "edited\n").unwrap();
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(status(&view, cx), "f changed since: undo that first");
    assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "edited\n");
    // It does not keep what was done before it from being undone.
    view.update(cx, |v, _| v.keep_side(0, Keep::Ours)).unwrap();
    std::fs::write(d.join("g"), "edited\n").unwrap();
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(status(&view, cx), "g changed since: undo that first");
    std::fs::write(d.join("f"), "topic\n").unwrap();
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(status(&view, cx), "put f back as it was");
    std::fs::write(d.join("g"), "topic\n").unwrap();
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(status(&view, cx), "put g back as it was");
    view.update(cx, |v, _| v.keep_side(0, Keep::Ours)).unwrap();
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(status(&view, cx), "put f back as it was");

    // Deleting one, then taking it back, puts the file's absence back too.
    view.update(cx, |v, _| v.keep_side(1, Keep::Theirs))
        .unwrap();
    assert!(!d.join("g").exists());
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(git(d, &["ls-files", "-s", "g"]).lines().count(), 2);
}

#[gpui::test]
fn the_file_of_a_non_text_conflict_opens_from_its_row(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["checkout", "-qb", "gone", "main~1"]);
    git(d, &["rm", "-q", "f", "g"]);
    git(d, &["commit", "-qm", "gone"]);
    git(d, &["checkout", "-q", "topic"]);
    git(d, &["merge", "-q", "gone"]);
    std::fs::remove_file(d.join("g")).unwrap();
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let click = |cx: &mut VisualTestContext, row, x| {
        let row = cx.debug_bounds(row).expect(row);
        let at = gpui::point(row.origin.x + row.size.width * x, row.center().y);
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "conflict-other-1", 0.1);
    assert!(shown_code(cx).is_none());
    assert_eq!(
        status(&view, cx),
        "g: changed on our side and deleted on theirs"
    );
    click(cx, "conflict-other-0", 0.1);
    let shown = shown_code(cx).expect("a tab with the file");
    shown.read_with(cx, |v, _| assert_eq!(v.location.path, Path::new("f")));
    cx.dispatch_action(GoBack);
    cx.run_until_parked();

    // A button in the row keeps a side, and opens nothing.
    click(cx, "keep-theirs-0", 0.5);
    assert!(shown_code(cx).is_none());
    assert_eq!(status(&view, cx), "deleted f, as their side did");
}

#[gpui::test]
fn agents_keep_a_side_of_non_text_conflicts(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Do, Take};
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["checkout", "-qb", "gone", "main~1"]);
    git(d, &["rm", "-q", "g"]);
    git(d, &["commit", "-qm", "gone"]);
    git(d, &["checkout", "-q", "topic"]);
    git(d, &["merge", "-q", "gone"]);
    cx.update(detente_gui::init);
    let resolve = |conflict, take| Do::ResolveConflict {
        repo: d.to_path_buf(),
        path: "g".into(),
        conflict,
        take,
        text: None,
        replace: false,
        note: None,
    };
    let refused = run(cx, resolve(0, Some(Take::Wand))).unwrap_err();
    assert_eq!(
        refused,
        "g is not a text conflict (changed on our side and deleted on theirs); take ours or theirs"
    );
    let refused = run(cx, resolve(1, Some(Take::Ours))).unwrap_err();
    assert_eq!(refused, "g has 1 conflict; there is no conflict 1");
    let state = run(
        cx,
        Do::GetConflicts {
            repo: d.to_path_buf(),
        },
    )
    .unwrap();
    let detente_core::command::Outcome::Conflicts { open, .. } = state else {
        panic!("{state:?}");
    };
    assert_eq!(open, 1, "the file that is not text");
    assert_eq!(
        run(cx, resolve(0, Some(Take::Theirs))),
        Ok(detente_core::command::Outcome::Settled {
            window: None,
            path: "g".into(),
            conflict: None,
            open_in_file: 0,
            open: 0,
            status: "deleted g, as their side did".into(),
        })
    );
    assert!(!d.join("g").exists());
}

fn paths(view: &Entity<ConflictView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |v, _| {
        (v.session.files.iter())
            .map(|f| f.path.display().to_string())
            .collect()
    })
}

/// Lets the view check the index.
fn tick(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

#[gpui::test]
fn files_added_with_git_leave_the_list(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    assert_eq!(paths(&view, cx), ["f", "g"]);
    cx.dispatch_action(AcceptOurs);
    tick(cx);
    assert_eq!(paths(&view, cx), ["f", "g"], "nothing changed on disk");

    std::fs::write(d.join("g"), "both\n").unwrap();
    git(d, &["add", "g"]);
    tick(cx);
    assert_eq!(paths(&view, cx), ["f"]);
    assert_eq!(status(&view, cx), "g was added with git; no conflicts left");
    view.read_with(cx, |v, _| {
        assert_eq!(
            state(v, 0, 0),
            State::Chosen(Choice::Ours),
            "f keeps its choice"
        );
    });

    // A file the view staged stays in the list.
    cx.dispatch_action(MarkResolved);
    cx.run_until_parked();
    tick(cx);
    assert_eq!(paths(&view, cx), ["f"]);
    view.read_with(cx, |v, _| assert!(v.staged.contains(&0)));
}

#[gpui::test]
fn a_file_reopened_after_it_was_marked_stays(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let choose = |cx: &mut VisualTestContext, file, choice| {
        view.update(cx, |v, _| {
            v.select_file(file);
            v.select_region(0);
            v.set(choice);
        })
    };
    choose(cx, 0, State::Chosen(Choice::Ours));
    view.update(cx, |v, cx| {
        v.select_file(0);
        v.mark_resolved(cx);
    });
    cx.run_until_parked();
    choose(cx, 0, State::Open);
    tick(cx);
    assert_eq!(paths(&view, cx), ["f", "g"]);
    view.read_with(cx, |v, _| assert_eq!(v.session.open_count(), 2));

    choose(cx, 0, State::Chosen(Choice::Theirs));
    choose(cx, 1, State::Chosen(Choice::Ours));
    go_on(cx);
    assert_eq!(status(&view, cx), finished(d, "merge"));
    assert_eq!(git(d, &["show", "HEAD:f"]), "topic\n");

    // One that is added again with git leaves the list.
    git(d, &["reset", "-q", "--hard", "HEAD~"]);
    git(d, &["merge", "-q", "topic"]);
    tick(cx);
    choose(cx, 0, State::Chosen(Choice::Ours));
    view.update(cx, |v, cx| {
        v.select_file(0);
        v.mark_resolved(cx);
    });
    cx.run_until_parked();
    choose(cx, 0, State::Open);
    std::fs::write(d.join("f"), "both\n").unwrap();
    git(d, &["add", "f"]);
    tick(cx);
    assert_eq!(paths(&view, cx), ["g"]);
}

#[gpui::test]
fn choices_are_kept_when_a_branch_is_renamed(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.dispatch_action(AcceptOurs);

    git(d, &["branch", "-m", "topic", "feature"]);
    std::fs::write(d.join("g"), "both\n").unwrap();
    git(d, &["add", "g"]);
    tick(cx);
    assert_eq!(paths(&view, cx), ["f"]);
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 0), State::Chosen(Choice::Ours));
        assert_eq!(v.sides, (Some("main".into()), Some("feature".into())));
    });
}

#[gpui::test]
fn files_whose_versions_change_are_read_again(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.dispatch_action(AcceptOurs);
    cx.dispatch_action(AcceptOurs);
    view.read_with(cx, |v, _| assert_eq!(v.session.open_count(), 0));
    let theirs = |cx: &mut VisualTestContext| {
        view.update(cx, |v, _| {
            let (_, changed) = v.side_changes(1, 0);
            let text = v.session.files[1].regions[0].theirs().to_owned();
            (text, changed)
        })
    };
    let (_, before) = theirs(cx);

    // Their version of g changes in the index: g is read again and loses its choice; f keeps
    // its.
    std::fs::write(d.join("g.new"), "newest\n").unwrap();
    let blob = git(d, &["hash-object", "-w", "g.new"]);
    let entry = format!("100644 {} 3\tg\n", blob.trim());
    let mut update = Command::new("git")
        .args(["update-index", "--index-info"])
        .current_dir(d)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write as _;
    (update.stdin.take().unwrap())
        .write_all(entry.as_bytes())
        .unwrap();
    assert!(update.wait().unwrap().success());
    std::fs::remove_file(d.join("g.new")).unwrap();
    tick(cx);
    assert_eq!(paths(&view, cx), ["f", "g"]);
    assert_eq!(status(&view, cx), "the index changed; 1 conflict left");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 0), State::Chosen(Choice::Ours));
        assert_eq!(state(v, 1, 0), State::Open);
        assert_eq!(v.session.files[1].regions[0].theirs(), "newest\n");
    });
    let (text, after) = theirs(cx);
    assert_ne!(before, after, "the highlights are of the new text");
    assert_eq!(
        after,
        detente_core::diff::Diff::changed_from("base\n", &text).to_vec()
    );

    // Another merge of the same path is read again in full.
    git(d, &["merge", "--abort"]);
    git(d, &["checkout", "-qb", "other", "topic~1"]);
    std::fs::write(d.join("f"), "other\n").unwrap();
    git(d, &["commit", "-qam", "other f"]);
    git(d, &["checkout", "-q", "main"]);
    git(d, &["merge", "-q", "other"]);
    tick(cx);
    assert_eq!(
        status(&view, cx),
        "the merge moved on outside the view; 1 conflict left"
    );
    assert_eq!(paths(&view, cx), ["f"]);
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 0), State::Open);
        assert_eq!(v.session.files[0].regions[0].theirs(), "other\n");
    });
}

#[gpui::test]
fn an_operation_ended_outside_the_view_is_noticed(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    git(d, &["merge", "--abort"]);
    tick(cx);
    assert_eq!(status(&view, cx), "the merge ended outside the view");
    view.read_with(cx, |v, _| assert_eq!(v.operation, None));
    assert_eq!(paths(&view, cx), Vec::<String>::new());
    assert_over(&view, "The merge ended outside the view.", cx);

    // One started since is named for what it merges, and the page gives way to its files.
    git(d, &["merge", "-q", "topic"]);
    tick(cx);
    assert_eq!(status(&view, cx), "merge of topic: 2 conflicts left");
    assert!(cx.debug_bounds("conflicts-ended").is_none());
    assert!(cx.debug_bounds("conflict-files").is_some());
}

#[gpui::test]
fn a_merge_quit_outside_the_view_leaves_its_conflicts(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));

    // The index stays as it is.
    git(d, &["merge", "--quit"]);
    tick(cx);
    let said = "the merge was quit outside the view; 2 conflicts left";
    assert_eq!(status(&view, cx), said);
    view.read_with(cx, |v, _| assert_eq!(v.operation, None));
    assert_eq!(paths(&view, cx), ["f", "g"]);
    assert!(cx.debug_bounds("conflicts-ended").is_none());
}

#[gpui::test]
fn a_file_git_did_not_add_is_not_taken_for_edited_by_hand(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("alt-left");
    view.update(cx, |v, _| v.select_file(0));

    let lock = d.join(".git/index.lock");
    std::fs::write(&lock, "").unwrap();
    cx.dispatch_action(MarkResolved);
    cx.run_until_parked();
    let refused = status(&view, cx);
    let said = "f was written, but not staged: ";
    assert!(refused.starts_with(said), "{refused}");
    assert!(refused.contains("index.lock"), "{refused}");
    assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "main\n");
    view.read_with(cx, |v, _| assert!(v.staged.is_empty()));

    std::fs::remove_file(&lock).unwrap();
    cx.dispatch_action(MarkResolved);
    cx.run_until_parked();
    let done = status(&view, cx);
    assert!(done.starts_with("f resolved and staged"), "{done}");
    view.read_with(cx, |v, _| assert!(v.staged.contains(&0)));
}

#[gpui::test]
fn a_skip_or_an_abort_git_refuses_keeps_the_choices(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["cherry-pick", "topic~1"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("alt-right");
    let theirs = State::Chosen(Choice::Theirs);
    view.read_with(cx, |v, _| assert_eq!(state(v, 0, 0), theirs));

    let lock = d.join(".git/index.lock");
    std::fs::write(&lock, "").unwrap();
    for step in [conflicts::Step::Skip, conflicts::Step::Abort] {
        // Asked, then done.
        for _ in 0..2 {
            view.update(cx, |v, cx| v.step(step, cx));
            cx.run_until_parked();
        }
        let refused = status(&view, cx);
        assert!(refused.contains("index.lock"), "{refused}");
        view.read_with(cx, |v, _| {
            assert_eq!(v.operation, Some(Operation::CherryPick));
            assert_eq!(state(v, 0, 0), theirs);
        });
    }
}

#[gpui::test]
fn an_agent_that_continues_takes_the_message_being_typed(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("alt-right alt-right");
    cx.dispatch_action(ContinueOperation);
    cx.run_until_parked();
    let input = view.read_with(cx, |v, _| v.message.clone().unwrap());
    let mine = "typed so far";
    cx.update(|window, cx| input.update(cx, |state, cx| state.set_value(mine, window, cx)));

    // As an agent's command does, past the box.
    view.update(cx, |v, cx| v.step(conflicts::Step::Continue, cx));
    cx.run_until_parked();
    assert_eq!(status(&view, cx), finished(d, "merge"));
    assert_eq!(git(d, &["log", "-1", "--format=%B"]).trim_end(), mine);
}

#[gpui::test]
fn conflicts_after_the_operation_take_the_place_of_the_page_that_it_ended(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    std::fs::write(d.join("f"), "stashed\n").unwrap();
    git(d, &["stash", "-q"]);
    git(d, &["merge", "-q", "topic"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    cx.simulate_keystrokes("alt-right alt-right");
    go_on(cx);
    assert!(cx.debug_bounds("conflicts-ended").is_some());
    view.read_with(cx, |v, _| assert!(v.label().starts_with("no conflicts")));

    git(d, &["stash", "apply", "-q"]);
    tick(cx);
    assert_eq!(paths(&view, cx), ["f"]);
    assert!(cx.debug_bounds("conflicts-ended").is_none());
    assert!(cx.debug_bounds("conflict-files").is_some());
}

/// Asserts that the view says `said` in place of its columns, with no toolbar.
fn assert_over(view: &Entity<ConflictView>, said: &str, cx: &mut VisualTestContext) {
    view.read_with(cx, |v, _| assert_eq!(v.ended.as_deref(), Some(said)));
    assert!(cx.debug_bounds("conflicts-ended").is_some());
    assert!(cx.debug_bounds("close-tab").is_some());
    assert!(cx.debug_bounds("show-graph").is_some());
    for gone in ["edit-result", "edit-whole", "conflict-files"] {
        assert!(cx.debug_bounds(gone).is_none(), "{gone}");
    }
}

#[gpui::test]
fn an_aborted_operation_leaves_a_page_that_says_so(cx: &mut TestAppContext) {
    let dir = side_definitions();
    let (session, repo) = detente_gui::load(dir.path()).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let workspace = workspace(cx);
    cx.dispatch_action(AbortOperation);
    cx.dispatch_action(AbortOperation);
    cx.run_until_parked();
    assert_eq!(status(&view, cx), "merge aborted");
    assert_over(&view, "The merge was aborted.", cx);

    let graph = cx.debug_bounds("show-graph").unwrap().center();
    cx.simulate_click(graph, gpui::Modifiers::none());
    cx.run_until_parked();
    workspace.read_with(cx, |ws, _| {
        assert!(matches!(ws.active_view(), Some(View::Graph(_))));
    });
}

#[gpui::test]
fn a_finished_operation_s_page_closes_its_tab(cx: &mut TestAppContext) {
    let dir = side_definitions();
    let (session, repo) = detente_gui::load(dir.path()).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    // Another tab is open besides, so the window stays when this one closes.
    let workspace = workspace(cx);
    workspace
        .update_in(cx, |ws, window, cx| {
            let repo = Repo::discover(dir.path()).unwrap();
            ws.open_repository(repo, Some("ours.rs".into()), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    workspace.update_in(cx, |ws, window, cx| ws.open_path(dir.path(), window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("alt-left");
    go_on(cx);
    let said = view.read_with(cx, |v, _| v.ended.clone()).unwrap();
    let was = git(dir.path(), &["rev-parse", "HEAD^1"]);
    assert_eq!(
        said,
        format!("The merge finished. The branch was at {}.", &was[..8])
    );
    assert_over(&view, &said, cx);
    let tabs = workspace.read_with(cx, |ws, _| ws.tabs().count());
    let close = cx.debug_bounds("close-tab").unwrap().center();
    cx.simulate_click(close, gpui::Modifiers::none());
    cx.run_until_parked();
    workspace.read_with(cx, |ws, _| assert_eq!(ws.tabs().count(), tabs - 1));
}

#[gpui::test]
fn agents_open_conflicts_in_the_focused_window(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = side_definitions();
    let repo = Repo::discover(dir.path()).unwrap();
    let opening = cx.update(|cx| detente_gui::start::open_window(repo, None, cx));
    cx.foreground_executor().block_test(opening).unwrap();
    cx.run_until_parked();
    let command = detente_core::command::Command::GetConflicts {
        repo: dir.path().to_path_buf(),
    };
    run(cx, command).unwrap();
    cx.update(|cx| {
        let windows = &cx.global::<Instance>().windows;
        assert_eq!(windows.len(), 1, "no other window opened");
        let ws = windows[0].workspace.read(cx);
        assert!(matches!(ws.active_view(), Some(View::Conflicts(_))));
    });
}

#[gpui::test]
fn a_session_s_conflicts_open_in_its_own_window(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Do, Outcome, Request, Target};
    cx.update(detente_gui::init);
    let user_dir = side_definitions();
    let repo = Repo::discover(user_dir.path()).unwrap();
    let opening = cx.update(|cx| detente_gui::start::open_window(repo, None, cx));
    cx.foreground_executor().block_test(opening).unwrap();
    cx.run_until_parked();
    let get = |cx: &mut TestAppContext, target, dir: &Path| {
        let request = Request {
            id: 1,
            target,
            session: Some("fixes".into()),
            named: false,
            command: Do::GetConflicts {
                repo: dir.to_path_buf(),
            },
        };
        let running = cx.update(|cx| {
            cx.spawn(async move |cx| detente_gui::instance::run(Some(7), request, cx).await)
        });
        let result = cx.foreground_executor().block_test(running);
        cx.run_until_parked();
        match result {
            Ok(Outcome::Conflicts { window, .. }) => Ok(window),
            Ok(other) => panic!("{other:?}"),
            Err(error) => Err(error),
        }
    };
    let held = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let windows = &cx.global::<Instance>().windows;
            (windows.iter())
                .map(|w| w.workspace.read(cx).session.is_some())
                .collect::<Vec<_>>()
        })
    };

    // The user's, in the window they are in.
    let user_repo = user_dir.path().to_path_buf();
    run(cx, Do::GetConflicts { repo: user_repo }).unwrap();

    // Not in the window the user is in: the session gets one of its own.
    let dir = side_definitions();
    assert_eq!(get(cx, Target::New, dir.path()), Ok(Some(2)));
    assert_eq!(held(cx), [false, true]);
    assert_eq!(get(cx, Target::Window(2), dir.path()), Ok(Some(2)));
    let opened = cx.update(|cx| {
        let windows = &cx.global::<Instance>().windows;
        let conflicts = |ws: &Workspace| {
            let tabs = ws.tabs().filter(|tab| tab.view.conflicts().is_some());
            tabs.count()
        };
        (windows.iter())
            .map(|w| conflicts(w.workspace.read(cx)))
            .collect::<Vec<_>>()
    });
    assert_eq!(opened, [1, 1]);

    // A tab the user has open is used where it is, and its window stays theirs.
    assert_eq!(get(cx, Target::New, user_dir.path()), Ok(None));
    assert_eq!(held(cx), [false, true]);

    // A window the user closed is said to be gone.
    let other = side_definitions();
    assert_eq!(
        get(cx, Target::Window(9), other.path()),
        Err("no window 9".into())
    );
}

/// A repository's conflicts are settled in one window: another asked for them brings that one
/// forward. What was gone on to while they were read stays in front.
#[gpui::test]
fn conflicts_open_in_one_window(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let file = |path: &str| detente_core::command::Command::Open {
        repo: d.to_path_buf(),
        path: path.into(),
        rev: None,
        lines: None,
        pane: None,
    };
    let window = |cx: &mut TestAppContext, n: usize| {
        let window = cx.update(|cx| cx.global::<Instance>().windows[n].clone());
        let vcx = VisualTestContext::from_window(window.handle, cx).into_mut();
        vcx.run_until_parked();
        (window.workspace, vcx)
    };
    let kinds = |ws: &Entity<Workspace>, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        ws.read_with(cx, |ws, _| {
            let front = ws.active_view().map(|view| view.conflicts().is_some());
            let all = ws.tabs().filter(|tab| tab.view.conflicts().is_some());
            (front, all.count())
        })
    };
    run(cx, file("f")).unwrap();
    let (first, vcx) = window(cx, 0);
    vcx.update(|window, cx| {
        window.dispatch_action(Box::new(detente_gui::ShowConflicts), cx);
    });
    vcx.update(|window, cx| first.update(cx, |ws, cx| ws.show_settings(None, window, cx)));
    assert_eq!(kinds(&first, vcx), (Some(false), 1), "behind the settings");
    let said = first.read_with(vcx, |ws, _| ws.notice.clone()).unwrap();
    assert!(said.ends_with(" is open in another tab"), "{said}");

    cx.update(|cx| cx.dispatch_action(&detente_gui::NewWindow));
    cx.run_until_parked();
    let made = detente_core::command::Target::Window(2);
    run_in(cx, made, file("g")).unwrap();
    let (second, vcx) = window(cx, 1);
    vcx.dispatch_action(detente_gui::ShowConflicts);
    assert_eq!(kinds(&second, vcx), (Some(false), 0));
    let (_, vcx) = window(cx, 0);
    assert_eq!(kinds(&first, vcx), (Some(true), 1));
    assert!(vcx.update(|window, _| window.is_window_active()));
}

#[gpui::test]
fn agents_see_the_index_as_it_is(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);

    let repo = d.to_path_buf();
    let get = |cx: &mut TestAppContext| {
        let outcome = run(
            cx,
            detente_core::command::Command::GetConflicts { repo: repo.clone() },
        )
        .unwrap();
        let detente_core::command::Outcome::Conflicts { files, .. } = outcome else {
            panic!("{outcome:?}");
        };
        (files.into_iter())
            .map(|f| f.path.display().to_string())
            .collect::<Vec<_>>()
    };
    cx.update(detente_gui::init);
    assert_eq!(get(cx), ["f", "g"]);
    std::fs::write(d.join("g"), "both\n").unwrap();
    git(d, &["add", "g"]);
    // Without waiting for the next check.
    assert_eq!(get(cx), ["f"]);
}

#[gpui::test]
fn marking_a_file_goes_on_to_the_next_with_conflicts(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let shown = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| (v.file, v.cursor));

    // The last file first: the next open one is the first again.
    view.update(cx, |v, _| v.select_file(1));
    cx.simulate_keystrokes("alt-left");
    view.update(cx, |v, _| v.select_file(1));
    cx.dispatch_action(MarkResolved);
    assert_eq!(shown(cx), (0, at(0, 0)));
    cx.simulate_keystrokes("alt-left");
    cx.dispatch_action(MarkResolved);
    assert_eq!(shown(cx).0, 0, "nothing left to go to");
}

#[gpui::test]
fn files_are_staged_off_the_ui_thread(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let read = |name: &str| std::fs::read_to_string(d.join(name)).unwrap();
    let staged = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| (v.staged.clone(), v.busy));
    cx.simulate_keystrokes("alt-left alt-left");

    view.update(cx, |v, cx| {
        v.select_file(0);
        v.mark_resolved(cx);
        assert_eq!((v.busy, v.status.as_str()), (true, "staging f..."));
        assert!(v.staged.is_empty() && read("f").contains("<<<<<<< "));
        // A choice made before it is done is still to be staged.
        v.select_region(0);
        v.set(State::Chosen(Choice::Theirs));
    });
    cx.run_until_parked();
    assert_eq!(read("f"), "main\n");
    assert_eq!(staged(cx), ([].into(), false));
    // What was written is no edit by hand.
    view.update(cx, |v, _| v.select_file(0));
    cx.dispatch_action(MarkResolved);
    assert_eq!(read("f"), "topic\n");
    assert_eq!(staged(cx), ([0].into(), false));

    view.update(cx, |v, cx| {
        v.step(conflicts::Step::Continue, cx);
        assert_eq!((v.busy, v.status.as_str()), (true, "staging g..."));
    });
    cx.run_until_parked();
    assert_eq!(status(&view, cx), finished(d, "merge"));
    assert_eq!(git(d, &["show", "HEAD:f", "HEAD:g"]), "topic\nmain\n");
}

#[gpui::test]
fn merge_aborts_after_asking(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);

    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    view.read_with(cx, |v, _| assert_eq!(v.operation, Some(Operation::Merge)));
    cx.dispatch_action(SkipOperation);
    assert_eq!(status(&view, cx), "a merge has no commit to skip");

    cx.dispatch_action(AbortOperation);
    assert_eq!(status(&view, cx), "abort the merge? resolutions are lost");
    view.read_with(cx, |v, _| assert_eq!(v.operation, Some(Operation::Merge)));

    // The toolbar asks, and Not yet drops the question.
    let click = |cx: &mut VisualTestContext, button| {
        cx.run_until_parked();
        let at = cx.debug_bounds(button).expect(button).center();
        cx.simulate_click(at, gpui::Modifiers::none());
    };
    click(cx, "not-yet");
    assert_eq!(status(&view, cx), "2 conflicts left");
    assert!(cx.debug_bounds("confirm-abort").is_none());
    cx.dispatch_action(AbortOperation);
    view.read_with(cx, |v, _| assert_eq!(v.operation, Some(Operation::Merge)));

    // Doing anything else first drops the question: abort asks again.
    cx.dispatch_action(MagicWand);
    cx.dispatch_action(AbortOperation);
    assert_eq!(status(&view, cx), "abort the merge? resolutions are lost");
    view.read_with(cx, |v, _| assert_eq!(v.operation, Some(Operation::Merge)));

    // An abort git refuses says why, and the merge stays.
    let lock = d.join(".git/index.lock");
    std::fs::write(&lock, "").unwrap();
    cx.dispatch_action(AbortOperation);
    cx.run_until_parked();
    let refused = status(&view, cx);
    assert!(refused.contains("index.lock"), "{refused}");
    view.read_with(cx, |v, _| assert_eq!(v.operation, Some(Operation::Merge)));
    std::fs::remove_file(&lock).unwrap();

    cx.dispatch_action(AbortOperation);
    click(cx, "confirm-abort");
    cx.run_until_parked();
    assert_eq!(status(&view, cx), "merge aborted");
    view.read_with(cx, |v, _| assert_eq!(v.operation, None));
    assert_eq!(std::fs::read_to_string(d.join("f")).unwrap(), "main\n");
}

#[gpui::test]
fn the_toolbar_keeps_still_under_a_question_and_a_message(cx: &mut TestAppContext) {
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let (session, repo) = detente_gui::load(d).unwrap();
    let (view, cx) = open(cx, session, Some(repo));
    let places = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        ["continue", "abort"].map(|id| cx.debug_bounds(id))
    };
    let at_rest = places(cx);
    assert!(at_rest[0].is_some() && at_rest[1].is_some(), "{at_rest:?}");

    cx.dispatch_action(AbortOperation);
    assert!(cx.debug_bounds("confirm-abort").is_some());
    assert_eq!(places(cx), at_rest, "the question moved a button");
    let question = cx.debug_bounds("confirm-abort").unwrap();
    let toolbar = at_rest[1].unwrap();
    assert!(
        question.origin.y > toolbar.origin.y,
        "it is under the toolbar"
    );
    click_not_yet(cx);

    cx.simulate_keystrokes("alt-right alt-right");
    cx.dispatch_action(ContinueOperation);
    cx.run_until_parked();
    assert!(cx.debug_bounds("commit-message").is_some());
    assert_eq!(places(cx), at_rest, "the message box moved a button");
    let message = cx.debug_bounds("commit-message").unwrap();
    assert!(
        message.origin.y > toolbar.origin.y,
        "it is under the toolbar"
    );
    view.read_with(cx, |v, _| assert!(v.message.is_some()));
}

fn click_not_yet(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    if let Some(bounds) = cx.debug_bounds("not-yet") {
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    }
}

#[gpui::test]
fn steps_need_an_operation(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.dispatch_action(ContinueOperation);
    assert_eq!(
        status(&view, cx),
        "no merge, rebase, cherry-pick, revert, or am in progress"
    );
}

#[gpui::test]
fn vim_keys_choose_sides(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.simulate_keystrokes("c o");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 0), State::Open, "vim's keys need vim")
    });
    cx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("c o");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 0), State::Chosen(Choice::Ours));
        assert_eq!(v.cursor, at(0, 2), "on to the next conflict");
    });
    // `] x` and `[ x` go through the open conflicts.
    cx.simulate_keystrokes("] x");
    view.read_with(cx, |v, _| assert_eq!(v.cursor, at(1, 0)));
    cx.simulate_keystrokes("[ x c t");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 0, 2), State::Chosen(Choice::Theirs));
        assert_eq!(v.cursor, at(1, 0));
    });
    cx.simulate_keystrokes("c b");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 1, 0), State::Chosen(Choice::OursThenTheirs));
    });
    view.update(cx, |v, _| v.select_region(0));
    cx.simulate_keystrokes("u");
    view.read_with(cx, |v, _| {
        assert_eq!(state(v, 1, 0), State::Open, "u reopens it")
    });
    cx.simulate_keystrokes("i");
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_some(), "i edits the result")
    });
}

#[gpui::test]
fn the_result_editor_is_modal_with_vim(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, session(), None);
    cx.update(|_, cx| {
        let settings = detente_core::settings::Settings::parse("vim = true").unwrap();
        detente_gui::settings::set(settings, cx);
    });
    cx.run_until_parked();
    let ex = |command: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(":");
        cx.simulate_input(command);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    };
    let result = |view: &Entity<ConflictView>, cx: &mut VisualTestContext| {
        view.read_with(cx, |v, cx| {
            let open = v.editing.as_ref().expect("editing");
            open.editor.read(cx).editor.read(cx).value().to_string()
        })
    };
    cx.simulate_keystrokes("i");
    view.read_with(cx, |v, _| {
        assert!(v.status.contains(":w applies, :q cancels"), "{}", v.status)
    });
    // Normal mode keys are commands; escape leaves insert mode and keeps the editor open.
    cx.simulate_keystrokes("w c w");
    cx.simulate_input("B");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(result(&view, cx), "A B c");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.editing.is_some(), "escape stays"));
    ex("w", cx);
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_none());
        assert_eq!(
            state(v, 0, 0),
            State::Chosen(Choice::Custom("A B c\n".into()))
        );
        assert_eq!(v.cursor, at(0, 2));
    });
    // `:q` asks when the text changed; `:q!` closes it unchanged.
    cx.simulate_keystrokes("i d d");
    cx.run_until_parked();
    assert_eq!(result(&view, cx), "");
    ex("q", cx);
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_some());
        assert!(v.status.contains(":q! drops"), "{}", v.status);
    });
    ex("q!", cx);
    view.read_with(cx, |v, _| {
        assert!(v.editing.is_none());
        assert_eq!(state(v, 0, 2), State::Open);
    });
    // Saving applies it too.
    cx.simulate_keystrokes("i x");
    cx.dispatch_action(detente_gui::Save);
    cx.run_until_parked();
    view.read_with(cx, |v, _| {
        assert_eq!(
            state(v, 0, 2),
            State::Chosen(Choice::Custom(" = 2\n".into()))
        );
    });
}

#[gpui::test]
fn opening_a_path_beside_conflicts_opens_a_tab(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(status.success());
    };
    git(&["init", "-q"]);
    std::fs::write(dir.path().join("a.txt"), "a\n").unwrap();
    let (_view, cx) = open(cx, session(), None);
    let path = std::fs::canonicalize(dir.path().join("a.txt")).unwrap();
    cx.dispatch_action(detente_gui::OpenPath { path });
    cx.run_until_parked();
    let tabs = cx.update(|_, cx| {
        let instance = cx.global::<detente_gui::instance::Instance>();
        let windows = &instance.windows;
        assert_eq!(windows.len(), 1, "no other window opened");
        windows[0].workspace.read(cx).panes()[0].tabs.len()
    });
    assert_eq!(tabs, 2, "the file beside the conflicts");
}

fn run(
    cx: &mut TestAppContext,
    command: detente_core::command::Command,
) -> Result<detente_core::command::Outcome, String> {
    run_in(cx, detente_core::command::Target::Focused, command)
}

fn run_in(
    cx: &mut TestAppContext,
    target: detente_core::command::Target,
    command: detente_core::command::Command,
) -> Result<detente_core::command::Outcome, String> {
    let request = detente_core::command::Request {
        id: 1,
        target,
        session: None,
        named: false,
        command,
    };
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    let result = cx.foreground_executor().block_test(running);
    cx.run_until_parked();
    result
}

/// A merge where `file` has a conflict the wand settles, then one it does not.
fn wand_then_conflict() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    git(d, &["config", "user.name", "t"]);
    git(d, &["config", "user.email", "t@example.com"]);
    std::fs::write(d.join("file"), "a b c\nkeep\nx = 1\n").unwrap();
    git(d, &["add", "file"]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["checkout", "-qb", "topic"]);
    std::fs::write(d.join("file"), "a b C\nkeep\nx = 3\n").unwrap();
    git(d, &["commit", "-qam", "theirs"]);
    git(d, &["checkout", "-q", "main"]);
    std::fs::write(d.join("file"), "A b c\nkeep\nx = 2\n").unwrap();
    git(d, &["commit", "-qam", "ours"]);
    git(d, &["merge", "-q", "topic"]);
    dir
}

#[gpui::test]
fn agents_mark_files_resolved_and_end_the_operation(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Cmd, OperationStep, Outcome, Take};

    cx.update(detente_gui::init);
    let dir = wand_then_conflict();
    let d = dir.path();
    let resolve = |conflict, take| Cmd::ResolveConflict {
        repo: d.to_path_buf(),
        path: "file".into(),
        conflict,
        take: Some(take),
        text: None,
        replace: false,
        note: None,
    };
    let mark = |path: &str| Cmd::MarkResolved {
        repo: d.to_path_buf(),
        path: path.into(),
    };
    let step = |step| Cmd::StepOperation {
        repo: d.to_path_buf(),
        step,
    };
    run(cx, resolve(0, Take::Wand)).unwrap();
    for (command, refusal) in [
        (mark("nope"), "nope is not an unmerged file here"),
        (mark("file"), "file still has open conflicts"),
        (
            step(OperationStep::Continue),
            "1 conflict left; resolve them before continuing",
        ),
        (step(OperationStep::Skip), "a merge has no commit to skip"),
    ] {
        assert_eq!(run(cx, command), Err(refusal.into()));
    }

    run(cx, resolve(1, Take::Theirs)).unwrap();
    let Ok(Outcome::Settled {
        path,
        conflict,
        open_in_file,
        open,
        status,
        ..
    }) = run(cx, mark("file"))
    else {
        panic!("not marked");
    };
    assert_eq!((path, conflict), ("file".into(), None));
    assert_eq!((open_in_file, open), (0, 0));
    assert_eq!(status, "file resolved and staged; no conflicts left");
    assert_eq!(
        std::fs::read_to_string(d.join("file")).unwrap(),
        "A b C\nkeep\nx = 3\n"
    );
    assert_eq!(git(d, &["diff", "--name-only", "--diff-filter=U"]), "");

    let started = run(cx, step(OperationStep::Continue));
    assert!(matches!(
        started,
        Ok(Outcome::Conflicts { running: true, .. })
    ));
    let done = run(
        cx,
        Cmd::GetConflicts {
            repo: d.to_path_buf(),
        },
    );
    let Ok(Outcome::Conflicts {
        operation,
        files,
        status,
        running,
        ..
    }) = done
    else {
        panic!("no conflicts");
    };
    assert_eq!((operation, running), (None, false));
    assert!(files.is_empty());
    assert_eq!(status, finished(d, "merge"));
    assert_eq!(
        git(d, &["log", "-1", "--format=%s"]).trim(),
        "Merge branch 'topic'"
    );

    // Aborting runs without asking first.
    let dir = wand_then_conflict();
    let d = dir.path();
    let abort = Cmd::StepOperation {
        repo: d.to_path_buf(),
        step: OperationStep::Abort,
    };
    run(cx, abort).unwrap();
    let get = Cmd::GetConflicts {
        repo: d.to_path_buf(),
    };
    let Ok(Outcome::Conflicts { status, .. }) = run(cx, get) else {
        panic!("no conflicts");
    };
    assert_eq!(status, "merge aborted");
    assert_eq!(git(d, &["log", "-1", "--format=%s"]).trim(), "ours");
}

#[gpui::test]
fn agents_are_told_of_a_file_edited_by_hand(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Cmd, OperationStep, Take};

    cx.update(detente_gui::init);
    let dir = edited_conflict();
    let d = dir.path();
    let repo = || d.to_path_buf();
    let resolve = Cmd::ResolveConflict {
        repo: repo(),
        path: "file".into(),
        conflict: 0,
        take: Some(Take::Ours),
        text: None,
        replace: false,
        note: None,
    };
    run(cx, resolve).unwrap();
    let mark = || Cmd::MarkResolved {
        repo: repo(),
        path: "file".into(),
    };
    let go_on = Cmd::StepOperation {
        repo: repo(),
        step: OperationStep::Continue,
    };
    for command in [mark(), go_on] {
        let refused = run(cx, command).unwrap_err();
        assert!(refused.starts_with("file was edited by hand"), "{refused}");
    }
    // Another question takes the place of that one, with a button of its own.
    let vcx = VisualTestContext::from_window(cx.windows()[0], cx).into_mut();
    assert!(vcx.debug_bounds("confirm-overwrite").is_some());
    vcx.dispatch_action(AbortOperation);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("confirm-overwrite").is_none());
    assert!(vcx.debug_bounds("confirm-abort").is_some());
    run(vcx, mark()).unwrap_err();
    assert!(vcx.debug_bounds("confirm-abort").is_none());
    run(cx, mark()).unwrap();
    assert_eq!(git(d, &["diff", "--name-only", "--diff-filter=U"]), "");
    assert_eq!(std::fs::read_to_string(d.join("file")).unwrap(), "x = 2\n");
}

#[gpui::test]
fn agents_read_and_settle_conflicts(cx: &mut TestAppContext) {
    use detente_core::command::{
        Command as Cmd, ConflictFile, ConflictState, Outcome, Owner, Settled, Take,
    };

    cx.update(detente_gui::init);
    let dir = wand_then_conflict();
    let d = dir.path();
    let merged = std::fs::read_to_string(d.join("file")).unwrap();
    let root = Repo::discover(d).unwrap().root().to_path_buf();

    let clean = tempfile::tempdir().unwrap();
    git(clean.path(), &["init", "-q"]);
    let refused = run(
        cx,
        Cmd::GetConflicts {
            repo: clean.path().to_path_buf(),
        },
    );
    assert!(refused.unwrap_err().starts_with("no unmerged files in "));
    assert!(cx.windows().is_empty(), "no window opened for it");

    let conflict = |conflict, line, state, sides: [&str; 3], result: Option<&str>| ConflictState {
        conflict,
        line,
        state,
        by: (state != Settled::Open).then_some(Owner::Agent),
        ours: sides[0].into(),
        base: sides[1].into(),
        theirs: sides[2].into(),
        result: result.map(Into::into),
        note: None,
    };
    let first = ["A b c\n", "a b c\n", "a b C\n"];
    let second = ["x = 2\n", "x = 1\n", "x = 3\n"];
    let get = || Cmd::GetConflicts {
        repo: d.to_path_buf(),
    };
    assert_eq!(
        run(cx, get()),
        Ok(Outcome::Conflicts {
            window: Some(1),
            repo: root.clone(),
            operation: Some("merge".into()),
            open: 2,
            files: vec![ConflictFile {
                path: "file".into(),
                staged: false,
                conflicts: vec![
                    conflict(0, 1, Settled::Open, first, None),
                    conflict(1, 3, Settled::Open, second, None),
                ],
            }],
            other: Vec::new(),
            status: "2 conflicts left".into(),
            running: false,
        }),
        "the window opens for it"
    );
    run(cx, get()).unwrap();
    assert_eq!(cx.windows().len(), 1, "and is used again");

    let resolve = |path: &str, conflict, take, text: Option<&str>| Cmd::ResolveConflict {
        repo: d.to_path_buf(),
        path: path.into(),
        conflict,
        take,
        text: text.map(Into::into),
        replace: false,
        note: None,
    };
    for (command, refusal) in [
        (
            resolve("nope", 0, Some(Take::Ours), None),
            "nope is not an unmerged file here",
        ),
        (
            resolve("file", 2, Some(Take::Ours), None),
            "file has 2 conflicts; there is no conflict 2",
        ),
        (resolve("file", 0, None, None), "give one of take and text"),
        (
            resolve("file", 1, Some(Take::Wand), None),
            "the magic wand cannot merge conflict 1 of file word by word",
        ),
    ] {
        assert_eq!(run(cx, command), Err(refusal.into()));
    }

    let answer = |conflict, open, status: &str| {
        Ok(Outcome::Settled {
            window: None,
            path: "file".into(),
            conflict: Some(conflict),
            open_in_file: open,
            open,
            status: status.into(),
        })
    };
    assert_eq!(
        run(cx, resolve("file", 0, Some(Take::Wand), None)),
        answer(
            conflict(0, 1, Settled::Wand, first, Some("A b C\n")),
            1,
            "1 conflict left"
        ),
        "that conflict alone"
    );
    assert_eq!(
        run(
            cx,
            resolve(&d.join("file").to_string_lossy(), 1, None, Some("x = 4"))
        ),
        answer(
            conflict(1, 3, Settled::Text, second, Some("x = 4\n")),
            0,
            "no conflicts left"
        ),
        "text ends its line as the sides do"
    );
    assert_eq!(
        std::fs::read_to_string(d.join("file")).unwrap(),
        merged,
        "nothing is written"
    );

    // Reopened, it is where the window is.
    assert_eq!(
        run(cx, resolve("file", 1, Some(Take::Open), None)),
        answer(
            conflict(1, 3, Settled::Open, second, None),
            1,
            "1 conflict left"
        )
    );
    let view = cx.update(|cx| conflicts::view_of(&root, cx)).unwrap();
    let cursor = cx.read(|cx| view.read(cx).cursor);
    assert_eq!(cursor, at(0, 2));

    // Not while the user edits its result.
    let handle = cx.windows()[0];
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.dispatch_action(EditResult);
    vcx.run_until_parked();
    assert_eq!(
        run(vcx, resolve("file", 1, Some(Take::Theirs), None)),
        Err("the user is editing the result of conflict 1 of file".into())
    );
    run(vcx, resolve("file", 0, Some(Take::Theirs), None)).unwrap();

    // What the user settled is theirs, until the agent says that it replaces it.
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.apply_edit(window, cx);
            v.select_region(2);
            v.set(State::Chosen(Choice::Ours));
        })
    });
    let by = |vcx: &mut VisualTestContext| match run(vcx, get()) {
        Ok(Outcome::Conflicts { files, .. }) => files[0]
            .conflicts
            .iter()
            .map(|c| (c.state, c.by))
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let agents = (Settled::Theirs, Some(Owner::Agent));
    assert_eq!(by(vcx), [agents, (Settled::Ours, Some(Owner::User))]);
    let refused = run(vcx, resolve("file", 1, Some(Take::Theirs), None));
    let why = "the user settled conflict 1 of file: ask them, then pass replace";
    assert_eq!(refused, Err(why.into()));
    let mut replacing = resolve("file", 1, Some(Take::Theirs), None);
    if let Cmd::ResolveConflict { replace, .. } = &mut replacing {
        *replace = true;
    }
    run(vcx, replacing).unwrap();
    assert_eq!(by(vcx), [agents, agents]);
    // The user's when they take the same.
    vcx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.select_region(2);
            v.set(State::Chosen(Choice::Theirs));
        })
    });
    assert_eq!(by(vcx), [agents, (Settled::Theirs, Some(Owner::User))]);
}

#[gpui::test]
fn a_conflict_an_agent_settles_is_shown(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Cmd, Target};

    cx.update(detente_gui::init);
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let get = || Cmd::GetConflicts {
        repo: d.to_path_buf(),
    };
    run(cx, get()).unwrap();
    let open = Cmd::Open {
        repo: d.to_path_buf(),
        path: "f".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, open).unwrap();
    let workspace = cx.update(|cx| cx.global::<Instance>().windows[0].workspace.clone());
    let shown = |cx: &mut TestAppContext| workspace.read_with(cx, |ws, _| ws.shown());
    assert_eq!(shown(cx), Some(2), "the file is in front");
    let on = |cx: &mut TestAppContext, command: Cmd| {
        run_in(cx, Target::Window(1), command).unwrap();
    };

    // Waiting for the user does not move their tabs.
    let wait = Cmd::Await {
        check: Box::new(get()),
        timeout_ms: 0,
    };
    on(cx, wait);
    assert_eq!(shown(cx), Some(2));
    on(
        cx,
        Cmd::ResolveConflict {
            repo: d.to_path_buf(),
            path: "g".into(),
            conflict: 0,
            take: Some(Take::Ours),
            text: None,
            replace: false,
            note: None,
        },
    );
    assert_eq!(shown(cx), Some(1));
}

#[gpui::test]
fn agents_leave_the_conflict_a_busy_user_is_at(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Cmd, OperationStep};

    cx.update(detente_gui::init);
    let dir = two_conflicting_commits();
    let d = dir.path();
    git(d, &["merge", "-q", "topic"]);
    let resolve = |take| Cmd::ResolveConflict {
        repo: d.to_path_buf(),
        path: "g".into(),
        conflict: 0,
        take: Some(take),
        text: None,
        replace: false,
        note: None,
    };
    let mark = || Cmd::MarkResolved {
        repo: d.to_path_buf(),
        path: "g".into(),
    };
    let go_on = Cmd::StepOperation {
        repo: d.to_path_buf(),
        step: OperationStep::Continue,
    };
    run(cx, resolve(Take::Open)).unwrap();
    let root = Repo::discover(d).unwrap().root().to_path_buf();
    let view = cx.update(|cx| conflicts::view_of(&root, cx)).unwrap();
    let shown = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.file, v.cursor));
    assert_eq!(shown(cx), (1, at(1, 0)), "nobody is at work there");

    let workspace = cx.update(|cx| cx.global::<Instance>().windows[0].workspace.clone());
    view.update(cx, |v, _| v.select_file(0));
    let run_busy = |cx: &mut TestAppContext, command: Cmd| {
        workspace.update(cx, |ws, _| ws.touched());
        let answer = run(cx, command);
        assert_eq!(shown(cx), (0, at(0, 0)));
        answer
    };
    run_busy(cx, mark()).unwrap_err();
    run_busy(cx, resolve(Take::Ours)).unwrap();
    run_busy(cx, resolve(Take::Open)).unwrap();
    run_busy(cx, resolve(Take::Theirs)).unwrap();

    // Nor does continuing show the file that stands in its way.
    std::fs::write(d.join("g"), "by hand\n").unwrap();
    view.update(cx, |v, _| v.set(State::Chosen(Choice::Ours)));
    let refused = run_busy(cx, go_on).unwrap_err();
    assert!(refused.starts_with("g was edited by hand"), "{refused}");
    run_busy(cx, mark()).unwrap();
    assert_eq!(std::fs::read_to_string(d.join("g")).unwrap(), "topic\n");
}

#[gpui::test]
fn a_narrow_view_says_only_what_settled_a_conflict(cx: &mut TestAppContext) {
    // A region only ours changed, then a conflict.
    let file = FileResolution::new("f".into(), "a\n-\nb\n", "A\n-\nx\n", "a\n-\ny\n");
    let session = Session {
        files: vec![file],
        other: Vec::new(),
    };
    let (view, cx) = open(cx, session, None);
    view.update(cx, |v, cx| {
        v.set(State::Chosen(Choice::Ours));
        cx.notify();
    });
    let labels = |cx: &mut VisualTestContext, width: f32| {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        cx.run_until_parked();
        ["settled-0", "settled-2"].map(|id| {
            let label = cx.debug_bounds(id);
            label.is_some_and(|label| label.right() <= gpui::px(width))
        })
    };
    assert_eq!(labels(cx, 1400.), [true, true]);
    assert_eq!(labels(cx, 720.), [false, true], "the code has the room");
}

/// Conflict 1 of the merge in `d` ([`wand_then_conflict`]), settled with ours by the agent of
/// window 1, and the conflict view.
fn agent_takes_ours(d: &Path, note: Option<&str>, cx: &mut TestAppContext) -> Entity<ConflictView> {
    use detente_core::command::{Command as Cmd, Target};

    let repo = d.to_path_buf();
    run(cx, Cmd::GetConflicts { repo: repo.clone() }).unwrap();
    let resolve = Cmd::ResolveConflict {
        repo,
        path: "file".into(),
        conflict: 1,
        take: Some(Take::Ours),
        text: None,
        replace: false,
        note: note.map(Into::into),
    };
    run_in(cx, Target::Window(1), resolve).unwrap();
    let root = Repo::discover(d).unwrap().root().to_path_buf();
    cx.update(|cx| conflicts::view_of(&root, cx)).unwrap()
}

#[gpui::test]
fn what_an_agent_settled_is_told_from_the_users(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Cmd, Outcome};

    cx.update(detente_gui::init);
    let dir = wand_then_conflict();
    let d = dir.path();
    let view = agent_takes_ours(d, Some("Ours has the fix."), cx);
    let get = Cmd::GetConflicts {
        repo: d.to_path_buf(),
    };
    let Ok(Outcome::Conflicts { files, .. }) = run(cx, get) else {
        panic!("no conflicts");
    };
    let notes = files[0].conflicts.iter().map(|c| c.note.as_deref());
    assert_eq!(notes.collect::<Vec<_>>(), [None, Some("Ours has the fix.")]);

    let vcx = VisualTestContext::from_window(cx.windows()[0], cx).into_mut();
    let label = |vcx: &mut VisualTestContext| view.read_with(vcx, |v, _| v.settled_label(0, 2));
    let marks = ["agent-settled-0", "settled-2", "agent-note-2"];
    assert_eq!(label(vcx), Some(("agent: ours", "the agent took ours")));
    for width in [1600., 1000.] {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        vcx.run_until_parked();
        for id in marks {
            let shown = vcx.debug_bounds(id);
            assert!(
                shown.is_some_and(|shown| shown.right() <= gpui::px(width)),
                "{id} at {width}: {shown:?}"
            );
        }
    }

    // The user taking the same makes it theirs.
    vcx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.select_region(2);
            v.set(State::Chosen(Choice::Ours));
            cx.notify();
        })
    });
    vcx.run_until_parked();
    assert_eq!(label(vcx), Some(("ours", "took ours")));
    assert_eq!(
        marks.map(|id| vcx.debug_bounds(id).is_some()),
        [false, true, false]
    );
}

#[gpui::test]
fn an_agent_is_told_what_the_user_made_of_a_conflict_it_settled(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Cmd, Outcome, Target};

    cx.update(detente_gui::init);
    let dir = wand_then_conflict();
    let view = agent_takes_ours(dir.path(), None, cx);
    let on = |cx: &mut TestAppContext, command| run_in(cx, Target::Window(1), command).unwrap();
    let count = |cx: &mut TestAppContext| match on(cx, Cmd::CountMessages) {
        Outcome::MessageCount { count, .. } => count,
        other => panic!("{other:?}"),
    };
    let messages = |cx: &mut TestAppContext| match on(cx, Cmd::GetMessages) {
        Outcome::Messages { messages, .. } => {
            (messages.into_iter().map(|m| m.note)).collect::<Vec<String>>()
        }
        other => panic!("{other:?}"),
    };
    let changed = |now: &str| {
        format!(
            "The user changed conflict 1 of file, which you settled with ours: it is now {now}."
        )
    };
    assert_eq!(count(cx), 0, "nothing of its own choice");

    let set = |cx: &mut TestAppContext, choice| {
        view.update(cx, |v, _| {
            v.select_region(2);
            v.set(State::Chosen(choice));
        });
    };
    set(cx, Choice::Theirs);
    assert_eq!(count(cx), 1);
    assert_eq!(messages(cx), [changed("theirs")]);
    assert_eq!((count(cx), messages(cx)), (0, Vec::new()), "told once");
    // As it is when the agent asks.
    set(cx, Choice::Base);
    set(cx, Choice::Custom("x = 9\n".into()));
    assert_eq!(
        messages(cx),
        [changed(
            "text they wrote (get_conflicts has it, with settled: true)"
        )]
    );
    view.update(cx, |v, _| {
        v.undo();
        v.undo();
        v.undo();
    });
    assert_eq!(messages(cx), [changed("ours")], "taken back");
}

#[gpui::test]
fn an_agent_is_told_what_became_of_its_conflicts_once_the_view_is_past_them(
    cx: &mut TestAppContext,
) {
    use detente_core::command::{Command as Cmd, OperationStep, Outcome, Target};

    cx.update(detente_gui::init);
    let messages = |cx: &mut TestAppContext| match run_in(cx, Target::Window(1), Cmd::GetMessages) {
        Ok(Outcome::Messages { messages, .. }) => {
            (messages.into_iter().map(|m| m.note)).collect::<Vec<String>>()
        }
        other => panic!("{other:?}"),
    };
    let ended = [
        "The user changed conflict 1 of file, which you settled with ours: it ended as \
                  theirs.",
    ];
    let dir = wand_then_conflict();
    let d = dir.path();
    let users = |cx: &mut TestAppContext| {
        let view = agent_takes_ours(d, None, cx);
        view.update(cx, |v, _| {
            v.select_region(2);
            v.set(State::Chosen(Choice::Theirs));
        });
        view
    };
    let _ = users(cx);
    let step = Cmd::StepOperation {
        repo: d.to_path_buf(),
        step: OperationStep::Abort,
    };
    run_in(cx, Target::Window(1), step).unwrap();
    assert_eq!(messages(cx), ended);
    assert_eq!(messages(cx), [""; 0], "told once");

    // The tab closed.
    git(d, &["merge", "-q", "topic"]);
    let view = users(cx).downgrade();
    let handle = cx.windows()[0];
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    let ws = workspace(vcx);
    vcx.update(|window, cx| {
        ws.update(cx, |ws, cx| {
            let id = ws.tabs().find(|t| t.view.conflicts().is_some()).unwrap().id;
            ws.close_asking(vec![id], window, cx);
        })
    });
    vcx.run_until_parked();
    vcx.simulate_prompt_answer("Discard");
    vcx.run_until_parked();
    assert!(view.upgrade().is_none());
    assert_eq!(messages(cx), ended);
}

#[gpui::test]
fn an_agent_without_a_window_is_told_in_the_one_it_opens(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Cmd, Outcome, Request, Target};

    cx.update(detente_gui::init);
    let dir = wand_then_conflict();
    let repo = dir.path().to_path_buf();
    // The user has the conflicts open.
    run(cx, Cmd::GetConflicts { repo: repo.clone() }).unwrap();
    let send = |cx: &mut TestAppContext, connection, target, command| {
        let request = Request {
            id: 1,
            target,
            session: Some("repo".into()),
            named: false,
            command,
        };
        let running = cx.update(|cx| {
            cx.spawn(async move |cx| {
                detente_gui::instance::run(Some(connection), request, cx).await
            })
        });
        let result = cx.foreground_executor().block_test(running);
        cx.run_until_parked();
        result.unwrap()
    };
    let resolve = Cmd::ResolveConflict {
        repo: repo.clone(),
        path: "file".into(),
        conflict: 1,
        take: Some(Take::Ours),
        text: None,
        replace: false,
        note: None,
    };
    let settled = send(cx, 1, Target::New, resolve);
    assert_eq!(settled.window(), None, "it is in the user's window");
    let root = Repo::discover(&repo).unwrap().root().to_path_buf();
    let view = cx.update(|cx| conflicts::view_of(&root, cx)).unwrap();
    view.update(cx, |v, _| {
        v.select_region(2);
        v.set(State::Chosen(Choice::Theirs));
    });

    // Another session of the same name is not told.
    let mut told = |connection| {
        let open = Cmd::Open {
            repo: repo.clone(),
            path: "file".into(),
            rev: Some("HEAD".into()),
            lines: None,
            pane: None,
        };
        let window = send(cx, connection, Target::New, open).window().unwrap();
        match send(cx, connection, Target::Window(window), Cmd::GetMessages) {
            Outcome::Messages { messages, .. } => messages.len(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!((told(2), told(1)), (0, 1));
}

#[gpui::test]
fn a_place_in_a_file_with_conflicts_opens_the_conflict_there(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Cmd, Finding, Lines, Place, Severity};

    cx.update(detente_gui::init);
    let dir = wand_then_conflict();
    let d = dir.path();
    let finding = |line| Finding {
        severity: Severity::High,
        title: "here".into(),
        body: String::new(),
        place: Place {
            repo: d.to_path_buf(),
            path: "file".into(),
            rev: None,
            lines: Some(Lines {
                start: line,
                end: line,
            }),
            diff: false,
            base: None,
            pull: None,
        },
    };
    let add = Cmd::AddFindings {
        findings: vec![finding(1), finding(3)],
    };
    run(cx, add).unwrap();
    let root = Repo::discover(d).unwrap().root().to_path_buf();
    let vcx = VisualTestContext::from_window(cx.windows()[0], cx).into_mut();
    let ws = workspace(vcx);
    let mut cursor = |id| {
        vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.select_finding(id, window, cx)))
            .unwrap();
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let view = conflicts::view_of(&root, cx).expect("the conflicts are open");
            assert!(matches!(
                ws.read(cx).active_view(),
                Some(View::Conflicts(shown)) if *shown == view
            ));
            view.read(cx).cursor
        })
    };
    // By the lines of the result, as `get_conflicts` counts them.
    assert_eq!(cursor(2), at(0, 2));
    assert_eq!(cursor(1), at(0, 0));

    let view = cx.update(|cx| conflicts::view_of(&root, cx)).unwrap();
    let id = cx.update(|cx| {
        let ws = cx.global::<Instance>().windows[0].workspace.read(cx);
        ws.shown().unwrap()
    });
    let lines = Lines { start: 3, end: 3 };
    let scroll = Cmd::Scroll {
        view: id,
        lines: Some(lines),
        path: None,
    };
    run(cx, scroll).unwrap();
    assert_eq!(cx.read(|cx| view.read(cx).cursor), at(0, 2));
    let annotate = Cmd::Annotate {
        view: id,
        path: None,
        lines,
        note: "why".into(),
        style: None,
    };
    let refused = run(cx, annotate).unwrap_err();
    assert_eq!(
        refused,
        format!(
            "view {id} shows conflicts, not a file: say why you settled one with the note of \
             resolve_conflict"
        )
    );
}

#[gpui::test]
fn the_file_list_is_dragged_wider_and_the_width_is_kept(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("layout.json");
    cx.update(|cx| {
        detente_gui::init(cx);
        detente_gui::layout::init_at(file.clone(), cx);
    });
    let (view, cx) = open(cx, session(), None);
    cx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(700.)));
    cx.run_until_parked();
    let width = |cx: &mut VisualTestContext| cx.debug_bounds("conflict-files").unwrap().size.width;
    let before = width(cx);
    let edge = cx.debug_bounds("conflict-files-resize").unwrap().center();
    let to = gpui::point(edge.x + gpui::px(120.), edge.y);
    cx.simulate_mouse_down(edge, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_move(
        gpui::point(edge.x + gpui::px(60.), edge.y),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    cx.simulate_mouse_move(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    let after = width(cx);
    assert!(after > before + gpui::px(100.), "{before:?} to {after:?}");
    view.read_with(cx, |v, _| assert_eq!(v.list_width, Some(f32::from(after))));
    cx.update(|_, cx| {
        assert_eq!(
            detente_gui::layout::conflicts_width(cx),
            Some(f32::from(after))
        )
    });

    // Dragged back past the least, it stops there.
    let edge = cx.debug_bounds("conflict-files-resize").unwrap().center();
    cx.simulate_mouse_down(edge, gpui::MouseButton::Left, gpui::Modifiers::none());
    let far = gpui::point(gpui::px(0.), edge.y);
    cx.simulate_mouse_move(
        gpui::point(edge.x - gpui::px(60.), edge.y),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    cx.simulate_mouse_move(far, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_up(far, gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(width(cx), gpui::px(120.));

    // What a view opened later starts at.
    cx.update(|_, cx| assert_eq!(detente_gui::layout::conflicts_width(cx), Some(120.)));
}

#[gpui::test]
fn a_narrow_view_gives_its_columns_some_of_the_files_room(cx: &mut TestAppContext) {
    let (_view, cx) = open(cx, session(), None);
    let mut files = |width: f32| {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        cx.run_until_parked();
        let take = cx.debug_bounds("take-both-0").expect("take-both-0");
        assert!(take.right() < gpui::px(width), "{take:?} at {width}");
        cx.debug_bounds("conflict-files").unwrap().size.width
    };
    let (wide, narrow) = (files(1400.), files(720.));
    assert!(narrow < wide, "{narrow:?} of {wide:?}");
    assert_eq!(files(1400.), wide);
}

#[gpui::test]
fn a_place_stays_on_its_conflict_as_those_before_it_are_settled(cx: &mut TestAppContext) {
    use detente_core::command::{Command as Cmd, Finding, Lines, Outcome, Place, Severity};

    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let write = |a: &str, b: &str| {
        let text = format!("1\n2\n3\na {a}\n5\n6\n7\nb {b}\n9\n");
        std::fs::write(d.join("file"), text).unwrap();
        git(d, &["add", "file"]);
        git(d, &["commit", "-qm", a]);
    };
    git(d, &["init", "-q"]);
    write("base", "base");
    git(d, &["checkout", "-qb", "topic"]);
    write("theirs", "theirs");
    git(d, &["checkout", "-q", "main"]);
    write("ours", "ours");
    git(d, &["merge", "-q", "topic"]);

    let repo = d.to_path_buf();
    let read = run(cx, Cmd::GetConflicts { repo: repo.clone() }).unwrap();
    let Outcome::Conflicts { files, .. } = read else {
        panic!("{read:?}");
    };
    let lines: Vec<usize> = files[0].conflicts.iter().map(|c| c.line).collect();
    assert_eq!(lines, [4, 8]);
    let finding = Finding {
        severity: Severity::High,
        title: "here".into(),
        body: String::new(),
        place: Place {
            repo: repo.clone(),
            path: "file".into(),
            rev: None,
            lines: Some(Lines { start: 8, end: 8 }),
            diff: false,
            base: None,
            pull: None,
        },
    };
    let findings = vec![finding];
    run(cx, Cmd::AddFindings { findings }).unwrap();
    let root = Repo::discover(d).unwrap().root().to_path_buf();
    let view = cx.update(|cx| conflicts::view_of(&root, cx)).unwrap();
    let at = |cx: &mut TestAppContext| {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();
        let Ok(Outcome::Findings { findings, .. }) = run(cx, Cmd::ListFindings) else {
            panic!("no findings");
        };
        findings[0].finding.place.lines.unwrap().start
    };
    assert_eq!(at(cx), 8);
    let choose = |cx: &mut TestAppContext, region, choice| {
        view.update(cx, |v, cx| {
            v.select_region(region);
            v.set(State::Chosen(choice));
            cx.notify();
        });
    };
    choose(cx, 1, Choice::OursThenTheirs);
    assert_eq!(at(cx), 9);
    let vcx = VisualTestContext::from_window(cx.windows()[0], cx).into_mut();
    let ws = workspace(vcx);
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.select_finding(1, window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let cursor = view.read_with(vcx, |v, _| v.cursor);
    assert_eq!(cursor, Some(Cursor { file: 0, region: 3 }));

    // Written to disk, which had both conflicts' markers, it is where it was.
    choose(cx, 3, Choice::Ours);
    let path = "file".into();
    run(cx, Cmd::MarkResolved { repo, path }).unwrap();
    assert_eq!(at(cx), 9);
    git(d, &["commit", "-qm", "merged"]);
    let text = std::fs::read_to_string(d.join("file")).unwrap();
    assert_eq!(text.lines().nth(at(cx) - 1), Some("b ours"));
}
