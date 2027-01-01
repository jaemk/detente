//! Staging, discarding, and committing in a work tree diff (GITOPS-1, GITOPS-2), in gpui's
//! headless test platform.

use std::path::Path;
use std::process::Command as Std;

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::diff::Row;
use detente_core::staging::Staged;
use detente_gui::diff::DiffView;
use detente_gui::instance::Instance;
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Std::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn run(cx: &mut TestAppContext, command: Command) -> Result<Outcome, String> {
    let request = Request {
        id: 1,
        target: Target::Focused,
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

/// A repository with `a.rs` and `b.rs` changed in its work tree and `new.rs` untracked.
fn changed_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    for (name, value) in [("user.name", "Me"), ("user.email", "me@example.com")] {
        git(d, &["config", name, value]);
    }
    let lines: String = (1..=20).map(|n| format!("line {n}\n")).collect();
    std::fs::write(d.join("a.rs"), &lines).unwrap();
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "one"]);
    let edited = lines
        .replace("line 2\n", "line two\n")
        .replace("line 18\n", "line 18\nafter\n");
    std::fs::write(d.join("a.rs"), edited).unwrap();
    std::fs::write(d.join("b.rs"), "bb\n").unwrap();
    std::fs::write(d.join("new.rs"), "new\n").unwrap();
    dir
}

/// Shows the work tree diff of `d`.
fn open<'a>(cx: &'a mut TestAppContext, d: &Path) -> (Entity<DiffView>, &'a mut VisualTestContext) {
    cx.update(detente_gui::init);
    let command = Command::OpenDiff {
        repo: d.to_path_buf(),
        base: None,
        rev: None,
        path: None,
        pane: None,
        lines: None,
    };
    run(cx, command).unwrap();
    let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
    let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
    vcx.run_until_parked();
    let ws = w.workspace.clone();
    let diff = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().diff().unwrap().clone());
    vcx.update(|window, cx| {
        let focus = gpui::Focusable::focus_handle(diff.read(cx), cx);
        window.focus(&focus, cx);
    });
    (diff, vcx)
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let at = vcx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("no {name}"));
    vcx.simulate_click(at.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
}

fn staged(vcx: &mut VisualTestContext, diff: &Entity<DiffView>) -> Vec<Staged> {
    vcx.update(|_, cx| {
        let diff = diff.read(cx);
        (0..diff.files.len()).map(|i| diff.staged(i)).collect()
    })
}

fn error(vcx: &mut VisualTestContext, diff: &Entity<DiffView>) -> Option<String> {
    vcx.update(|_, cx| diff.read(cx).pr.sync_error.clone())
}

fn write(vcx: &mut VisualTestContext, diff: &Entity<DiffView>, text: &str) {
    vcx.update(|window, cx| {
        let message = diff.read(cx).staging.message.clone();
        message.update(cx, |state, cx| state.set_value(text.to_owned(), window, cx));
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn files_and_lines_are_staged_and_committed(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    let (no, part, all) = (Staged::No, Staged::Part, Staged::All);
    assert_eq!(staged(vcx, &diff), [no, no, no]);

    // The box of a file, then the one of all of them.
    click(vcx, "stage-1");
    assert_eq!(staged(vcx, &diff), [no, all, no]);
    click(vcx, "stage-1");
    assert_eq!(staged(vcx, &diff), [no, no, no]);
    click(vcx, "stage-all");
    assert_eq!(staged(vcx, &diff), [all, all, all]);
    click(vcx, "stage-all");
    assert_eq!(staged(vcx, &diff), [no, no, no]);

    // The change at the cursor, the first of the shown file: both lines of it.
    vcx.dispatch_action(detente_gui::ToggleStaged);
    vcx.run_until_parked();
    assert_eq!(staged(vcx, &diff), [part, no, no]);
    let ticked = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let diff = diff.read(cx);
            (0..diff.diff.rows.len())
                .filter(|&row| diff.row_staged(row))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(ticked(vcx), [1, 2]);
    let index = git(d, &["show", ":a.rs"]);
    assert!(index.contains("line two") && !index.contains("after"));
    vcx.dispatch_action(detente_gui::NextChange);
    vcx.dispatch_action(detente_gui::ToggleStaged);
    vcx.run_until_parked();
    assert_eq!(staged(vcx, &diff), [all, no, no]);
    assert_eq!(ticked(vcx), [1, 2, 19]);
    vcx.dispatch_action(detente_gui::ToggleStaged);
    vcx.run_until_parked();
    assert_eq!(ticked(vcx), [1, 2]);
    // Not where nothing changed.
    vcx.dispatch_action(detente_gui::LineDown);
    vcx.dispatch_action(detente_gui::ToggleStaged);
    vcx.run_until_parked();
    let none = "no changed line is selected, or at the cursor";
    assert_eq!(error(vcx, &diff).as_deref(), Some(none));
    assert!(vcx.debug_bounds("dismiss-pull-error").is_some(), "it shows");

    // Committed once there is a message; the rest stays changed.
    let why = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).uncommittable(cx));
    assert_eq!(why(vcx), Some("the commit needs a message"));
    write(vcx, &diff, "change line two");
    assert!(vcx.update(|_, cx| diff.read(cx).has_unsent(cx)));
    assert_eq!(why(vcx), None);
    click(vcx, "commit");
    assert_eq!(git(d, &["log", "-1", "--format=%s"]), "change line two\n");
    assert_eq!(staged(vcx, &diff), [no, no, no]);
    let notice = vcx.update(|_, cx| diff.read(cx).notice.clone().unwrap());
    assert!(notice.ends_with(" change line two"), "{notice}");
    assert!(!vcx.update(|_, cx| diff.read(cx).has_unsent(cx)));
    assert_eq!(why(vcx), Some("nothing is staged"));

    // Amended: the last message is given to edit.
    click(vcx, "stage-all");
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_amend(true, window, cx)));
    vcx.run_until_parked();
    let text = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).staging.message.read(cx).value().to_string())
    };
    assert_eq!(text(vcx), "change line two");
    // As it was given it is no one's to lose.
    let unsent = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).has_unsent(cx));
    assert!(!unsent(vcx));
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_amend(false, window, cx)));
    vcx.run_until_parked();
    assert_eq!(text(vcx), "");
    assert!(vcx.debug_bounds("amends-pushed").is_none());
    git(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_amend(true, window, cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("amends-pushed").is_some());
    write(vcx, &diff, "change all of it");
    assert!(unsent(vcx));
    let branch = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.check_work_tree(window, cx)));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("commit-branch").is_some());
        vcx.update(|_, cx| diff.read(cx).staging.branch.clone().unwrap())
    };
    git(d, &["checkout", "-q", "--detach"]);
    assert_eq!(branch(vcx), None);
    git(d, &["checkout", "-q", "-b", "fix/it"]);
    assert_eq!(branch(vcx).as_deref(), Some("fix/it"));
    let was = git(d, &["rev-parse", "--short=8", "HEAD"]);
    click(vcx, "commit");
    assert_eq!(git(d, &["log", "--format=%s"]), "change all of it\none\n");
    let notice = vcx.update(|_, cx| diff.read(cx).notice.clone().unwrap());
    let said = format!("change all of it, was {}", was.trim());
    assert!(notice.ends_with(&said), "{notice}");
    // Nothing is left.
    assert_eq!(git(d, &["status", "--porcelain"]), "");
    assert_eq!(staged(vcx, &diff), []);
    assert!(vcx.debug_bounds("nothing-changed").is_some());
    assert!(vcx.debug_bounds("commit-box").is_some());

    // A change made then is listed.
    std::fs::write(d.join("b.rs"), "bbb\n").unwrap();
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.check_work_tree(window, cx)));
    vcx.run_until_parked();
    assert_eq!(staged(vcx, &diff), [no]);
    assert!(vcx.debug_bounds("nothing-changed").is_none());
}

#[gpui::test]
fn a_work_tree_is_read_in_full_only_once_it_is_another(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    let (no, all) = (Staged::No, Staged::All);
    let poll = |vcx: &mut VisualTestContext| {
        (vcx.executor()).advance_clock(std::time::Duration::from_millis(2001));
        vcx.run_until_parked();
    };
    let checks = |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).full_checks);
    // Settles within a few checks, and none is made after.
    let settled = |vcx: &mut VisualTestContext, after: &str| {
        (0..3).for_each(|_| poll(vcx));
        let before = checks(vcx);
        (0..3).for_each(|_| poll(vcx));
        assert_eq!(checks(vcx), before, "{after}");
    };
    let rows = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let diff = diff.read(cx);
            diff.rows_text(0..diff.diff.rows.len())
        })
    };
    settled(vcx, "opened");

    // The text of the shown file, twice, as the list stays the same.
    for text in ["again", "twice"] {
        std::fs::write(d.join("a.rs"), format!("{text}\n")).unwrap();
        poll(vcx);
        assert!(rows(vcx).contains(text), "{}", rows(vcx));
        settled(vcx, text);
    }

    // The index, by another program.
    git(d, &["add", "b.rs"]);
    poll(vcx);
    assert_eq!(staged(vcx, &diff), [no, all, no]);
    settled(vcx, "staged elsewhere");

    // A box here, and the file shown.
    click(vcx, "stage-0");
    assert_eq!(staged(vcx, &diff), [all, all, no]);
    settled(vcx, "staged here");
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.select(1, window, cx)));
    vcx.run_until_parked();
    settled(vcx, "another file shown");

    // The list of files.
    std::fs::write(d.join("newer.rs"), "n\n").unwrap();
    poll(vcx);
    assert_eq!(staged(vcx, &diff), [all, all, no, no]);
    settled(vcx, "a file is new");

    // The commit.
    git(d, &["commit", "-qm", "two"]);
    poll(vcx);
    assert_eq!(staged(vcx, &diff), [no, no]);
    settled(vcx, "committed elsewhere");

    // The message git has for the next one.
    let other = git(d, &["rev-parse", "HEAD~1"]);
    std::fs::write(d.join(".git/MERGE_MSG"), "Merge x\n").unwrap();
    std::fs::write(d.join(".git/MERGE_HEAD"), other).unwrap();
    poll(vcx);
    let message = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).staging.message.read(cx).value().to_string())
    };
    assert_eq!(message(vcx).trim(), "Merge x");
    settled(vcx, "a merge is prepared");

    // What none of that tells of shows within a minute.
    let before = checks(vcx);
    vcx.executor()
        .advance_clock(detente_gui::looks::SETTLED_FOR);
    vcx.run_until_parked();
    poll(vcx);
    assert_eq!(checks(vcx), before + 1);
}

#[gpui::test]
fn boxes_clicked_while_the_index_changes_are_not_lost(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    let (no, all) = (Staged::No, Staged::All);
    let toggle = |vcx: &mut VisualTestContext, files: &[&[usize]]| {
        vcx.update(|window, cx| {
            diff.update(cx, |diff, cx| {
                for file in files {
                    diff.toggle_staged(file, window, cx).unwrap();
                }
            });
        });
    };
    // Shown at once, and done one after the other.
    toggle(vcx, &[&[0], &[1], &[2], &[1]]);
    assert_eq!(staged(vcx, &diff), [all, no, all]);
    vcx.run_until_parked();
    assert_eq!(staged(vcx, &diff), [all, no, all]);
    let status = git(d, &["status", "--porcelain"]);
    assert_eq!(status, "M  a.rs\n M b.rs\nA  new.rs\n");

    // What was read of the index before a click does not undo it.
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.check_work_tree(window, cx)));
    toggle(vcx, &[&[0, 1, 2]]);
    vcx.run_until_parked();
    assert_eq!(staged(vcx, &diff), [all, all, all]);

    // Lines wait their turn as well.
    toggle(vcx, &[&[0, 1, 2]]);
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| diff.toggle_staged_lines(window, cx).unwrap())
    });
    vcx.run_until_parked();
    let first = staged(vcx, &diff);
    assert_eq!(&first[1..], [no, no]);
    assert_eq!(error(vcx, &diff), None);
    toggle(vcx, &[&[0, 1, 2]]);
    vcx.run_until_parked();
    assert_eq!(staged(vcx, &diff), [all, all, all]);

    // One that fails says so, and the boxes are as the index is.
    std::fs::write(d.join(".git/index.lock"), "").unwrap();
    toggle(vcx, &[&[0], &[1]]);
    assert_eq!(staged(vcx, &diff), [no, no, all]);
    vcx.run_until_parked();
    assert_eq!(staged(vcx, &diff), [all, all, all]);
    let said = error(vcx, &diff).unwrap();
    assert!(said.contains("index.lock"), "{said}");
    std::fs::remove_file(d.join(".git/index.lock")).unwrap();
    toggle(vcx, &[&[0]]);
    vcx.run_until_parked();
    assert_eq!(staged(vcx, &diff), [no, all, all]);
    assert_eq!(error(vcx, &diff), None);
}

#[cfg(unix)]
#[gpui::test]
fn what_a_hook_says_shows_and_the_message_stays(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let dir = changed_repo();
    let d = dir.path();
    let hook = d.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho 'not formatted: a.rs'\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (diff, vcx) = open(cx, d);
    click(vcx, "stage-all");
    write(vcx, &diff, "change");
    assert!(vcx.debug_bounds("skip-hooks").is_none());
    click(vcx, "commit");
    let said = vcx.update(|_, cx| {
        let staging = &diff.read(cx).staging;
        let message = staging.message.read(cx).value().to_string();
        (staging.error.clone(), message, staging.working)
    });
    let error = Some("not formatted: a.rs".to_string());
    assert_eq!(said, (error, "change".into(), false));
    assert!(vcx.debug_bounds("commit-error").is_some());
    assert_eq!(git(d, &["log", "--format=%s"]), "one\n");

    // Only then it can be left out, for this commit.
    click(vcx, "skip-hooks");
    click(vcx, "commit");
    assert_eq!(git(d, &["log", "--format=%s"]), "change\none\n");
    assert!(vcx.debug_bounds("skip-hooks").is_none());
}

/// Shows the file at `path`.
fn open_file(vcx: &mut VisualTestContext, d: &Path, path: &str) {
    let command = Command::Open {
        repo: d.to_path_buf(),
        path: path.into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(&mut vcx.cx, command).unwrap();
    vcx.run_until_parked();
}

/// Shows `path` of `d` in a tab of its own and types `text` at its start, without saving.
fn type_in(vcx: &mut VisualTestContext, d: &Path, path: &str, text: &str) {
    open_file(vcx, d, path);
    let ws = vcx.update(|_, cx| cx.global::<Instance>().windows[0].workspace.clone());
    vcx.update(|window, cx| {
        let view = ws.read(cx).active_view().unwrap().code().unwrap().clone();
        let editor = view.read(cx).editor.clone();
        editor.update(cx, |state, cx| {
            let edited = format!("{text}{}", state.value());
            state.set_value(edited, window, cx);
        });
        assert!(view.read(cx).modified(cx));
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn a_commit_asks_about_unsaved_edits_of_its_files(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    let commit = |vcx: &mut VisualTestContext, text: &str| {
        // As when its tab is shown again.
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.check_work_tree(window, cx)));
        write(vcx, &diff, text);
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.commit(window, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    let last = |path: &str| git(d, &["log", "-1", "--format=%s", "-p", "--", path]);
    type_in(vcx, d, "a.rs", "typed\n");
    type_in(vcx, d, "b.rs", "typed\n");

    // Not about files it does not have.
    git(d, &["add", "new.rs"]);
    commit(vcx, "new");
    assert_eq!(vcx.pending_prompt(), None);
    assert!(last("new.rs").starts_with("new"));

    git(d, &["add", "b.rs"]);
    commit(vcx, "change b");
    let asked = vcx.pending_prompt().expect("a question");
    let detail = "b.rs has unsaved edits, which the commit would not have.";
    assert_eq!(asked.1, detail);
    vcx.simulate_prompt_answer("Back");
    vcx.run_until_parked();
    assert_eq!(last("b.rs").lines().next(), Some("one"));
    commit(vcx, "change b");
    vcx.simulate_prompt_answer("Commit Without Them");
    vcx.run_until_parked();
    assert!(last("b.rs").ends_with("-b\n+bb\n"));
    assert_eq!(std::fs::read_to_string(d.join("b.rs")).unwrap(), "bb\n");

    // What is saved is staged only of a file that was staged whole.
    std::fs::write(d.join("b.rs"), "bbb\n").unwrap();
    git(d, &["add", "a.rs"]);
    std::fs::write(d.join("c.rs"), "c\n").unwrap();
    git(d, &["add", "c.rs"]);
    std::fs::write(d.join("c.rs"), "cc\n").unwrap();
    type_in(vcx, d, "c.rs", "typed\n");
    commit(vcx, "change a");
    let (_, detail) = vcx.pending_prompt().expect("a question");
    let named = "a.rs and c.rs have unsaved edits";
    assert!(detail.starts_with(named), "{detail}");
    assert!(detail.contains("committed as it is staged"), "{detail}");
    vcx.simulate_prompt_answer("Save and Commit");
    vcx.run_until_parked();
    assert_eq!(error(vcx, &diff), None);
    assert!(last("a.rs").contains("+typed\n"));
    assert!(last("c.rs").ends_with("+c\n"));
    let read = |path: &str| std::fs::read_to_string(d.join(path)).unwrap();
    assert!(read("a.rs").starts_with("typed\n"));
    assert_eq!(read("c.rs"), "typed\ncc\n");
    assert_eq!(read("b.rs"), "bbb\n", "not of the commit");
}

#[gpui::test]
fn changes_are_discarded_once_confirmed_and_put_back(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    let read = |name: &str| std::fs::read_to_string(d.join(name)).ok();
    let edited = read("a.rs").unwrap();

    vcx.dispatch_action(detente_gui::DiscardLines);
    vcx.run_until_parked();
    assert_eq!(read("a.rs").unwrap(), edited, "asked first");
    vcx.dispatch_action(detente_gui::ClearSelection);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("ask-discard").is_none(), "escape is no");
    assert_eq!(read("a.rs").unwrap(), edited);
    vcx.dispatch_action(detente_gui::DiscardLines);
    vcx.run_until_parked();
    click(vcx, "discard-yes");
    let left = read("a.rs").unwrap();
    assert!(left.contains("line 2\n") && left.contains("after"));
    assert!(vcx.debug_bounds("ask-discard").is_none());
    click(vcx, "undo-discard");
    assert_eq!(read("a.rs").unwrap(), edited);
    assert!(vcx.debug_bounds("discarded").is_none());

    // An untracked file is deleted, and comes back too.
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.ask_discard_file(2, cx)))
        .unwrap();
    vcx.run_until_parked();
    let asked = vcx.update(|_, cx| diff.read(cx).staging.asking.clone());
    assert_eq!(asked.unwrap().what(), "the new file new.rs");
    click(vcx, "discard-yes");
    assert_eq!(read("new.rs"), None);
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).path().display().to_string())
    };
    assert_eq!(shown(vcx), "a.rs");
    click(vcx, "undo-discard");
    assert_eq!(read("new.rs").as_deref(), Some("new\n"));

    // The file listed after a discarded one is shown next; the one before it after the last.
    for (index, next) in [(1, "new.rs"), (1, "a.rs")] {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.select(index, window, cx)));
        vcx.update(|_, cx| diff.update(cx, |d, cx| d.ask_discard_file(index, cx)))
            .unwrap();
        vcx.run_until_parked();
        click(vcx, "discard-yes");
        assert_eq!(shown(vcx), next);
    }
}

#[gpui::test]
fn discards_are_confirmed_and_put_back_with_the_keys(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    let read = |name: &str| std::fs::read_to_string(d.join(name)).ok();
    let was = ["a.rs", "new.rs"].map(read);
    let press = |vcx: &mut VisualTestContext, keys: &str| {
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
    };
    vcx.update(|window, cx| window.focus(&diff.focus_handle(cx), cx));

    // Escape goes back to the diff from a button, and from the commit message.
    let in_diff = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.focus_handle(cx).is_focused(window))
    };
    for keys in ["tab", "alt-m"] {
        press(vcx, keys);
        assert!(!in_diff(vcx), "{keys}");
        press(vcx, "escape");
        assert!(in_diff(vcx), "{keys}");
    }

    // With nothing asked, enter discards nothing.
    press(vcx, "enter");
    assert_eq!(["a.rs", "new.rs"].map(read), was);
    // On the button for no, it is no.
    press(vcx, "alt-backspace");
    // It is the last button of the window.
    vcx.update(|window, cx| window.blur(cx));
    vcx.run_until_parked();
    press(vcx, "shift-tab");
    press(vcx, "enter");
    // A button is pressed once the key is up.
    vcx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    vcx.run_until_parked();
    assert_eq!(["a.rs", "new.rs"].map(read), was);
    assert!(vcx.debug_bounds("ask-discard").is_none());
    vcx.update(|window, cx| window.focus(&diff.focus_handle(cx), cx));
    press(vcx, "alt-backspace enter");
    let first = read("a.rs");
    assert_ne!(first, was[0]);
    // Another discard keeps the one before.
    vcx.update(|_, cx| diff.update(cx, |d, cx| d.ask_discard_file(2, cx)))
        .unwrap();
    vcx.run_until_parked();
    press(vcx, "enter");
    assert_eq!(read("new.rs"), None);
    press(vcx, "alt-shift-backspace");
    assert_eq!([read("a.rs"), read("new.rs")], [first, was[1].clone()]);
    assert!(vcx.debug_bounds("discarded").is_some());
    press(vcx, "alt-shift-backspace");
    assert_eq!(["a.rs", "new.rs"].map(read), was);
    assert!(vcx.debug_bounds("discarded").is_none());
}

#[gpui::test]
fn a_new_question_takes_away_why_the_last_was_refused(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    // A directory in the place of a file.
    std::fs::remove_file(d.join("b.rs")).unwrap();
    std::fs::create_dir(d.join("b.rs")).unwrap();
    std::fs::write(d.join("b.rs/in"), "in\n").unwrap();
    let (diff, vcx) = open(cx, d);
    let index = |vcx: &mut VisualTestContext, path: &str| {
        let at = |file: &detente_core::diff::Changed| file.path == Path::new(path);
        vcx.update(|_, cx| diff.read(cx).files.iter().position(at).unwrap())
    };
    let ask = |vcx: &mut VisualTestContext, index: usize| {
        vcx.update(|_, cx| diff.update(cx, |d, cx| d.ask_discard_file(index, cx)))
            .unwrap();
        vcx.run_until_parked();
    };
    let gone = index(vcx, "b.rs");
    ask(vcx, gone);
    click(vcx, "discard-yes");
    let why = Some("b.rs/in is in the place of b.rs: discard or move it first");
    assert_eq!(error(vcx, &diff).as_deref(), why);
    let within = index(vcx, "b.rs/in");
    ask(vcx, within);
    assert_eq!(error(vcx, &diff), None);
}

#[gpui::test]
fn a_staged_file_the_list_does_not_have_is_named(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    // Staged, then put back in the work tree: the same as in `HEAD`, but committed.
    git(d, &["add", "b.rs"]);
    std::fs::write(d.join("b.rs"), "b\n").unwrap();
    let (diff, vcx) = open(cx, d);
    assert_eq!(staged(vcx, &diff), [Staged::No, Staged::No]);
    let unlisted =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| diff.read(cx).staged_unlisted().to_vec());
    assert_eq!(unlisted(vcx), [Path::new("b.rs")]);
    assert!(vcx.debug_bounds("staged-unlisted").is_some());
    write(vcx, &diff, "change b");
    click(vcx, "commit");
    assert_eq!(git(d, &["show", "HEAD:b.rs"]), "bb\n");
    assert_eq!(unlisted(vcx), Vec::<std::path::PathBuf>::new());
    assert!(vcx.debug_bounds("staged-unlisted").is_none());
}

/// [`changed_repo`] with its changes put away, in a merge of `topic` that `b.rs` conflicts in.
fn merging() -> tempfile::TempDir {
    let dir = changed_repo();
    let d = dir.path();
    git(d, &["stash", "-q"]);
    std::fs::remove_file(d.join("new.rs")).unwrap();
    git(d, &["switch", "-qc", "topic"]);
    std::fs::write(d.join("b.rs"), "theirs\n").unwrap();
    git(d, &["commit", "-qam", "theirs"]);
    git(d, &["switch", "-q", "main"]);
    std::fs::write(d.join("b.rs"), "ours\n").unwrap();
    git(d, &["commit", "-qam", "ours"]);
    let merged = Std::new("git")
        .args(["merge", "-q", "topic"])
        .current_dir(d)
        .status();
    assert!(!merged.unwrap().success());
    dir
}

#[gpui::test]
fn the_message_git_prepared_is_offered_until_the_merge_ends(cx: &mut TestAppContext) {
    let dir = merging();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    // What the box holds, and whether closing would lose it.
    let holds = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let diff = diff.read(cx);
            let message = diff.staging.message.read(cx).value().to_string();
            (message, diff.has_unsent(cx))
        })
    };
    let checked = |vcx: &mut VisualTestContext| {
        let wait = std::time::Duration::from_secs(3);
        vcx.executor().advance_clock(wait);
        vcx.run_until_parked();
    };
    let prepared = || ("Merge branch 'topic'".to_owned(), false);
    assert_eq!(holds(vcx), prepared());

    // Once: a box emptied stays so, and what is written over it is the user's.
    write(vcx, &diff, "");
    checked(vcx);
    assert_eq!(holds(vcx), (String::new(), false));
    write(vcx, &diff, "mine");
    checked(vcx);
    assert_eq!(holds(vcx), ("mine".into(), true));
    git(d, &["merge", "--abort"]);
    checked(vcx);
    assert_eq!(holds(vcx), ("mine".into(), true));
    write(vcx, &diff, "");

    // Started again it is offered again, and goes when the merge does.
    let merge = || {
        let merge = ["merge", "-q", "topic"];
        let merged = Std::new("git").args(merge).current_dir(d).status();
        assert!(!merged.unwrap().success());
    };
    merge();
    checked(vcx);
    assert_eq!(holds(vcx), prepared());
    git(d, &["merge", "--abort"]);
    checked(vcx);
    assert_eq!(holds(vcx), (String::new(), false));

    // It commits a merge that keeps our side, which changes no file.
    merge();
    git(d, &["checkout", "-q", "--ours", "b.rs"]);
    git(d, &["add", "b.rs"]);
    checked(vcx);
    assert_eq!(holds(vcx), prepared());
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.commit(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let head = git(d, &["log", "-1", "--format=%s %p"]);
    assert!(head.starts_with("Merge branch 'topic' "), "{head}");
    assert_eq!(head.split_whitespace().count(), 5, "two parents: {head}");
    assert_eq!(holds(vcx), (String::new(), false));
}

#[gpui::test]
fn files_that_conflict_lead_to_the_conflicts(cx: &mut TestAppContext) {
    let dir = merging();
    let d = dir.path();
    for from in ["stage-0", "resolve-conflicts", "tree-operation"] {
        let command = Command::OpenDiff {
            repo: d.to_path_buf(),
            base: None,
            rev: None,
            path: None,
            pane: None,
            lines: None,
        };
        if !cx.update(|cx| cx.has_global::<Instance>()) {
            cx.update(detente_gui::init);
        }
        run(cx, command).unwrap();
        let w = cx.update(|cx| cx.global::<Instance>().windows[0].clone());
        let ws = w.workspace.clone();
        let vcx = VisualTestContext::from_window(w.handle, cx).into_mut();
        if from == "tree-operation" {
            // The tree lists the files in place of the changes.
            vcx.update(|window, cx| {
                ws.update(cx, |ws, cx| ws.reveal_in_tree(None, false, window, cx))
            });
        }
        vcx.run_until_parked();
        click(vcx, from);
        let shown = vcx.update(|_, cx| ws.read(cx).active_view().unwrap().conflicts().is_some());
        assert!(shown, "{from}");
    }
}

#[gpui::test]
fn a_submodule_left_behind_is_updated_in_place_of_discarded(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let sub = d.join("sub");
    git(d, &["init", "-q", "sub"]);
    for (key, value) in [("url", "./gone"), ("path", "sub")] {
        let key = format!("submodule.sub.{key}");
        git(d, &["config", "-f", ".gitmodules", &key, value]);
    }
    let me = ["-c", "user.name=Me", "-c", "user.email=me@example.com"];
    let commit = ["commit", "-q", "--allow-empty", "-m", "sub"];
    std::fs::write(sub.join("in.rs"), "of it\n").unwrap();
    git(&sub, &["add", "."]);
    for _ in 0..2 {
        git(&sub, &[&me[..], &commit].concat());
        let add = ["-c", "advice.addEmbeddedRepo=false", "add", "."];
        git(d, &add);
        git(d, &["commit", "-qm", "all"]);
    }
    git(&sub, &["checkout", "-q", "HEAD~1"]);
    std::fs::write(d.join("a.rs"), "a\n").unwrap();
    let (diff, vcx) = open(cx, d);
    let paths = vcx.update(|_, cx| {
        let files = diff.read(cx).files.iter();
        files.map(|f| f.path.clone()).collect::<Vec<_>>()
    });
    assert_eq!(paths, [Path::new("a.rs"), Path::new("sub")]);

    // As after a pull: it would be committed back.
    click(vcx, "stage-all");
    assert_eq!(staged(vcx, &diff), [Staged::All, Staged::No]);
    click(vcx, "discard-1");
    click(vcx, "discard-yes");
    assert_eq!(error(vcx, &diff), None);
    let done = vcx.update(|_, cx| diff.read(cx).notice.clone());
    assert!(done.is_some_and(|said| said.starts_with("updated sub to ")));
    assert_eq!(git(d, &["status", "--porcelain"]), "M  a.rs\n");

    // What is changed in it is staged and discarded there.
    std::fs::write(sub.join("in.rs"), "in\n").unwrap();
    vcx.update(|window, cx| diff.update(cx, |diff, cx| diff.check_work_tree(window, cx)));
    vcx.run_until_parked();
    assert_eq!(staged(vcx, &diff), [Staged::All, Staged::No]);
    let of_its_own = "sub only has changes of its own:";
    for (button, then) in [
        ("stage-1", "commit them in it first"),
        ("discard-1", "discard them in it"),
    ] {
        click(vcx, button);
        let said = format!("{of_its_own} {then}");
        assert_eq!(error(vcx, &diff).as_deref(), Some(said.as_str()));
    }
    // All of the rest is staged, which the box over the list says.
    click(vcx, "stage-all");
    assert_eq!(staged(vcx, &diff), [Staged::No, Staged::No]);
}

#[gpui::test]
fn a_submodule_whose_folder_is_gone_is_checked_out_again(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    git(d, &["init", "-q", "sub"]);
    for (key, value) in [("url", "./gone"), ("path", "sub")] {
        let key = format!("submodule.sub.{key}");
        git(d, &["config", "-f", ".gitmodules", &key, value]);
    }
    std::fs::write(d.join("sub/s"), "s\n").unwrap();
    git(&d.join("sub"), &["add", "."]);
    let me = ["-c", "user.name=Me", "-c", "user.email=me@example.com"];
    git(
        &d.join("sub"),
        &[&me[..], &["commit", "-qm", "sub"]].concat(),
    );
    git(d, &["-c", "advice.addEmbeddedRepo=false", "add", "."]);
    git(d, &["commit", "-qm", "all"]);
    git(d, &["submodule", "--quiet", "absorbgitdirs"]);
    std::fs::remove_dir_all(d.join("sub")).unwrap();
    std::fs::write(d.join("a.rs"), "a\n").unwrap();
    let (diff, vcx) = open(cx, d);
    // What was discarded before it can be put back after it.
    click(vcx, "discard-0");
    click(vcx, "discard-yes");
    click(vcx, "discard-0");
    click(vcx, "discard-yes");
    assert_eq!(error(vcx, &diff), None);
    let said = vcx.update(|_, cx| diff.read(cx).notice.clone().unwrap());
    assert!(said.starts_with("checked out sub at "), "{said}");
    assert_eq!(git(d, &["status", "--porcelain"]), "");
    assert_eq!(std::fs::read(d.join("sub/s")).unwrap(), b"s\n");
    click(vcx, "undo-discard");
    assert_eq!(std::fs::read(d.join("a.rs")).unwrap(), b"a\n");
}

#[gpui::test]
fn the_list_goes_on_when_the_branch_loses_its_only_commit(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    let paths = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |diff, cx| diff.check_work_tree(window, cx)));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let files = diff.read(cx).files.iter();
            files
                .map(|f| f.path.display().to_string())
                .collect::<Vec<_>>()
        })
    };
    git(
        d,
        &["switch", "-q", "--orphan", "pages", "--discard-changes"],
    );
    std::fs::write(d.join("index.html"), "<p>\n").unwrap();
    assert_eq!(paths(vcx), ["index.html", "new.rs"]);
    assert_eq!(vcx.update(|_, cx| diff.read(cx).notice.clone()), None);
    assert!(vcx.update(|_, cx| diff.read(cx).stages()));

    // The first commit, made elsewhere.
    git(d, &["add", "index.html"]);
    git(d, &["commit", "-qm", "pages"]);
    assert_eq!(paths(vcx), ["new.rs"]);
}

#[gpui::test]
fn a_commit_asked_for_while_a_file_is_staged_waits_for_it(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    write(vcx, &diff, "two files");
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.toggle_staged(&[0], window, cx).unwrap();
            diff.toggle_staged(&[2], window, cx).unwrap();
            diff.commit(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    assert_eq!(error(vcx, &diff), None);
    let files = git(d, &["show", "--format=%s", "--name-only"]);
    assert_eq!(files, "two files\n\na.rs\nnew.rs\n");

    // Not when that failed.
    write(vcx, &diff, "locked");
    std::fs::write(d.join(".git/index.lock"), "").unwrap();
    vcx.update(|window, cx| {
        diff.update(cx, |diff, cx| {
            diff.toggle_staged(&[0], window, cx).unwrap();
            diff.commit(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    let why = error(vcx, &diff).unwrap();
    assert!(why.ends_with("index.lock behind: delete it"), "{why}");
    assert_eq!(git(d, &["log", "-1", "--format=%s"]), "two files\n");
}

#[gpui::test]
fn the_last_commit_is_undone_with_its_message(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    let subjects = || git(d, &["log", "--format=%s"]);
    let undone = |vcx: &mut VisualTestContext| {
        assert_eq!(subjects(), "one\n");
        assert_eq!(staged(vcx, &diff), [Staged::All; 3]);
        let message = vcx.update(|_, cx| diff.read(cx).staging.message.read(cx).value());
        assert_eq!(message.as_str(), "change");
    };
    click(vcx, "stage-all");
    write(vcx, &diff, "change");
    click(vcx, "commit");
    assert_eq!(staged(vcx, &diff), []);
    vcx.dispatch_action(detente_gui::UndoCommit);
    vcx.run_until_parked();
    undone(vcx);

    // It is asked about once it is pushed.
    click(vcx, "commit");
    git(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    for (answer, left) in [("Cancel", "change\none\n"), ("Undo Commit", "one\n")] {
        vcx.dispatch_action(detente_gui::UndoCommit);
        vcx.run_until_parked();
        let (_, detail) = vcx.pending_prompt().expect("a question");
        assert!(detail.starts_with("\"change\" is pushed."), "{detail}");
        vcx.simulate_prompt_answer(answer);
        vcx.run_until_parked();
        assert_eq!(subjects(), left);
    }
    undone(vcx);

    // Another branch at the same commit keeps it.
    click(vcx, "commit");
    git(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    vcx.dispatch_action(detente_gui::UndoCommit);
    vcx.run_until_parked();
    git(d, &["switch", "-q", "-c", "other"]);
    vcx.simulate_prompt_answer("Undo Commit");
    vcx.run_until_parked();
    assert_eq!(subjects(), "change\none\n");
}

#[gpui::test]
fn commits_undone_one_after_the_other_keep_all_their_messages(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    git(d, &["commit", "-qam", "two"]);
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "three\n\nIts body."]);
    std::fs::write(d.join("b.rs"), "bbb\n").unwrap();
    let (diff, vcx) = open(cx, d);
    let message = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| diff.read(cx).staging.message.read(cx).value().to_string())
    };
    vcx.dispatch_action(detente_gui::UndoCommit);
    vcx.run_until_parked();
    assert_eq!(message(vcx).trim_end(), "three\n\nIts body.");
    vcx.dispatch_action(detente_gui::UndoCommit);
    vcx.run_until_parked();
    assert_eq!(git(d, &["log", "--format=%s"]), "one\n");
    assert_eq!(message(vcx).trim_end(), "two\n\nthree\n\nIts body.");

    // What is written there since is the user's.
    git(d, &["commit", "-qam", "two"]);
    write(vcx, &diff, "mine");
    vcx.dispatch_action(detente_gui::UndoCommit);
    vcx.run_until_parked();
    assert_eq!(git(d, &["log", "--format=%s"]), "one\n");
    assert_eq!(message(vcx), "mine");
}

#[gpui::test]
fn the_commit_box_says_that_a_commit_is_being_made(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let (diff, vcx) = open(cx, dir.path());
    let ws = vcx.update(|_, cx| cx.global::<Instance>().windows[0].workspace.clone());
    click(vcx, "stage-all");
    write(vcx, &diff, "change");
    // As a hook that takes its time.
    let work = vcx.update(|_, cx| {
        let (id, work) =
            detente_gui::busy::transfer_as("Committing...", cx, std::future::pending::<()>());
        diff.update(cx, |diff, _| {
            diff.staging.working = true;
            diff.staging.committing = Some(id);
        });
        work
    });
    for _ in 0..20 {
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(100));
        vcx.run_until_parked();
    }
    let shown = |vcx: &mut VisualTestContext| {
        ["busy", "committing", "commit"].map(|name| vcx.debug_bounds(name).is_some())
    };
    assert_eq!(shown(vcx), [false, true, false]);
    // With the box out of sight the sign says it.
    vcx.update(|_, cx| ws.update(cx, |ws, cx| ws.list_all_files(true, cx)));
    vcx.run_until_parked();
    assert_eq!(shown(vcx), [true, false, false]);
    drop(work);
}

#[gpui::test]
fn the_commit_message_is_reached_from_a_file(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (_, vcx) = open(cx, d);
    let w = vcx.update(|_, cx| cx.global::<Instance>().windows[0].clone());
    let ws = w.workspace;
    let shown = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            let ws = ws.read(cx);
            let diff = ws.active_view()?.diff()?.read(cx);
            let message = diff.staging.message.read(cx);
            Some((diff.stages(), message.focus_handle(cx).is_focused(window)))
        })
    };
    open_file(vcx, d, "a.rs");
    assert_eq!(shown(vcx), None);
    vcx.dispatch_action(detente_gui::WriteCommit);
    vcx.run_until_parked();
    assert_eq!(shown(vcx), Some((true, true)));

    // Also with all files listed in place of the changes.
    vcx.update(|window, cx| ws.update(cx, |ws, cx| ws.reveal_in_tree(None, false, window, cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("commit-box").is_none());
    vcx.dispatch_action(detente_gui::WriteCommit);
    vcx.run_until_parked();
    assert_eq!(shown(vcx), Some((true, true)));
    assert!(vcx.debug_bounds("commit-box").is_some());
}

#[gpui::test]
fn lines_of_a_file_edited_since_are_left_alone(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    std::fs::write(d.join("new.rs"), "one\ntwo\nthree\n").unwrap();
    let (diff, vcx) = open(cx, d);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.select(2, window, cx)));
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::LineDown);
    vcx.dispatch_action(detente_gui::ExtendDown);
    vcx.dispatch_action(detente_gui::DiscardLines);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("ask-discard").is_some());
    // Lines 2 and 3 are other lines now, added ones as well.
    let edited = "zero\nand\none\ntwo\nthree\n";
    std::fs::write(d.join("new.rs"), edited).unwrap();
    click(vcx, "discard-yes");
    assert_eq!(std::fs::read_to_string(d.join("new.rs")).unwrap(), edited);
    let why = Some("the file changed: select its lines again");
    assert_eq!(error(vcx, &diff).as_deref(), why);
    // It is read again, and its lines are staged as they are now.
    let rows = vcx.update(|_, cx| diff.read(cx).diff.rows.len());
    assert_eq!(rows, 5);
    std::fs::write(d.join("new.rs"), format!("first\n{edited}")).unwrap();
    vcx.dispatch_action(detente_gui::ToggleStaged);
    vcx.run_until_parked();
    assert_eq!(error(vcx, &diff).as_deref(), why);
    assert_eq!(git(d, &["diff", "--cached", "--name-only"]), "");
}

#[gpui::test]
fn only_a_diff_from_head_stages(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    git(d, &["commit", "-qam", "two"]);
    std::fs::write(d.join("b.rs"), "bbb\n").unwrap();
    let (diff, vcx) = open(cx, d);
    assert!(vcx.debug_bounds("commit-box").is_some());
    vcx.update(|window, cx| {
        diff.update(cx, |d, cx| {
            d.base = "HEAD~1".into();
            d.reload(window, cx).unwrap();
        })
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("commit-box").is_none());
    assert!(vcx.debug_bounds("stage-0").is_none());
    let refused = vcx.update(|window, cx| diff.update(cx, |d, cx| d.commit(window, cx)));
    let why = "only the changes of the work tree from HEAD can be staged";
    assert_eq!(refused, Err(why.to_string()));
}

#[gpui::test]
fn commits_are_listed_and_show_what_they_changed(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let (diff, vcx) = open(cx, d);
    click(vcx, "stage-1");
    write(vcx, &diff, "change b");
    click(vcx, "commit");
    // One the agent made, as its `commit` tool tells the window.
    git(d, &["commit", "-qam", "change a"]);
    let commit = git(d, &["rev-parse", "HEAD"]).trim().to_owned();
    let made = Command::Committed {
        repo: d.to_path_buf(),
        base: format!("{commit}^"),
        commit,
        subject: "change a".into(),
    };
    let told = run(&mut vcx.cx, made);
    assert!(matches!(told, Ok(Outcome::Recorded { .. })), "{told:?}");

    let ws = vcx.update(|_, cx| cx.global::<Instance>().windows[0].workspace.clone());
    let listed: Vec<String> = vcx.update(|_, cx| {
        let commits = ws.read(cx).activity.iter().map(|a| a.summary());
        commits.filter(|s| s.starts_with("commit ")).collect()
    });
    let subjects: Vec<_> = listed.iter().map(|s| &s[s.len() - 8..]).collect();
    assert_eq!(subjects, ["change b", "change a"]);
    for (back, path) in [(1, "a.rs"), (2, "b.rs")] {
        vcx.update(|window, cx| {
            ws.update(cx, |ws, cx| {
                let at = ws.activity.len() - back;
                ws.show_activity(at, window, cx).unwrap();
            })
        });
        vcx.run_until_parked();
        let shown = vcx.update(|_, cx| {
            let shown = ws.read(cx).active_view().unwrap().diff().unwrap().read(cx);
            assert!(shown.rev.is_some());
            shown
                .files
                .iter()
                .map(|f| f.path.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(shown, [Path::new(path)]);
    }
}

#[gpui::test]
fn amend_is_for_the_commit_it_was_ticked_for(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    for (text, message) in [("two\n", "two"), ("three\n", "three")] {
        std::fs::write(d.join("b.rs"), text).unwrap();
        git(d, &["add", "b.rs"]);
        git(d, &["commit", "-qm", message, "--", "b.rs"]);
    }
    git(d, &["branch", "side", "HEAD~1"]);
    let (diff, vcx) = open(cx, d);
    let of = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let staging = &diff.read(cx).staging;
            (
                staging.amend,
                staging.message.read(cx).value().trim().to_owned(),
            )
        })
    };
    let tick = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| diff.update(cx, |d, cx| d.set_amend(true, window, cx)));
        vcx.run_until_parked();
    };
    tick(vcx);
    assert_eq!(of(vcx), (true, "three".into()));

    // Undone, its message is there for a commit of its own.
    vcx.dispatch_action(detente_gui::UndoCommit);
    vcx.run_until_parked();
    assert_eq!(of(vcx), (false, "three".into()));
    vcx.dispatch_action(detente_gui::WriteCommit);
    vcx.run_until_parked();
    // From the box to tick as well.
    vcx.simulate_keystrokes("tab secondary-enter");
    vcx.run_until_parked();
    assert_eq!(git(d, &["log", "--format=%s"]), "three\ntwo\none\n");

    // Another branch is checked out meanwhile.
    tick(vcx);
    git(d, &["checkout", "-q", "side"]);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.check_work_tree(window, cx)));
    vcx.run_until_parked();
    assert_eq!(of(vcx), (false, String::new()));
    let notice = vcx.update(|_, cx| diff.read(cx).notice.clone().unwrap());
    assert!(notice.starts_with("Amend is off: "), "{notice}");

    // Not known yet when it is pressed, the commit is refused.
    tick(vcx);
    write(vcx, &diff, "mine");
    git(d, &["checkout", "-q", "main"]);
    vcx.update(|window, cx| diff.update(cx, |d, cx| d.commit(window, cx).unwrap()));
    vcx.run_until_parked();
    assert_eq!(git(d, &["log", "--format=%s"]), "three\ntwo\none\n");
    assert_eq!(of(vcx), (false, "mine".into()));
}

#[gpui::test]
fn the_lines_ticked_are_those_staged_once_a_commit_is_undone(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    let text = std::fs::read_to_string(d.join("a.rs")).unwrap();
    let text = text.replace("line 10\n", "line ten\n");
    std::fs::write(d.join("a.rs"), text).unwrap();
    let (diff, vcx) = open(cx, d);
    // The new lines ticked.
    let ticked = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let diff = diff.read(cx);
            let shown = &diff.diff;
            (0..shown.rows.len())
                .filter(|&row| matches!(shown.rows[row], Row::Added { .. }) && diff.row_staged(row))
                .map(|row| shown.text[shown.spans[row].clone()].to_owned())
                .collect::<Vec<_>>()
        })
    };
    let stage = |vcx: &mut VisualTestContext| {
        vcx.dispatch_action(detente_gui::ToggleStaged);
        vcx.run_until_parked();
    };
    stage(vcx);
    assert_eq!(ticked(vcx), ["line two"]);
    write(vcx, &diff, "change");
    click(vcx, "commit");
    assert_eq!(ticked(vcx), [""; 0]);
    vcx.update(|window, cx| {
        let focus = diff.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        diff.update(cx, |diff, cx| {
            let ten = (diff.diff.spans.iter())
                .position(|span| diff.diff.text[span.clone()] == *"line ten");
            // Puts the cursor there.
            diff.comment_on(ten.unwrap(), window, cx);
            diff.close_draft(window, cx);
        });
    });
    stage(vcx);
    assert_eq!(ticked(vcx), ["line ten"]);

    // The index is the same after, and the commit to compare it with is not.
    vcx.dispatch_action(detente_gui::UndoCommit);
    vcx.run_until_parked();
    assert_eq!(git(d, &["log", "--format=%s"]), "one\n");
    assert_eq!(ticked(vcx), ["line two", "line ten"]);
}

#[gpui::test]
fn a_commit_starts_from_the_template(cx: &mut TestAppContext) {
    let dir = changed_repo();
    let d = dir.path();
    std::fs::write(d.join(".git/template"), "# Say why.\nTicket:\n").unwrap();
    git(d, &["config", "commit.template", ".git/template"]);
    let (diff, vcx) = open(cx, d);
    // What the box holds, whether closing would lose it, and why it can not be committed.
    let holds = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let diff = diff.read(cx);
            let message = diff.staging.message.read(cx).value().to_string();
            (message, diff.has_unsent(cx), diff.uncommittable(cx))
        })
    };
    let nothing = Some("nothing is staged");
    assert_eq!(holds(vcx), ("Ticket:".into(), false, nothing));

    click(vcx, "stage-1");
    vcx.update(|window, cx| diff.update(cx, |diff, cx| diff.commit(window, cx)))
        .unwrap();
    vcx.run_until_parked();
    let why = vcx.update(|_, cx| diff.read(cx).staging.error.clone());
    let why = why.unwrap();
    assert!(why.contains("template"), "{why}");
    assert_eq!(git(d, &["log", "--format=%s"]), "one\n");

    // The next one starts from it too.
    write(vcx, &diff, "Ticket: 12");
    click(vcx, "commit");
    assert_eq!(git(d, &["log", "-1", "--format=%s"]), "Ticket: 12\n");
    assert_eq!(holds(vcx), ("Ticket:".into(), false, nothing));
}
