//! Random actions, keys, clicks, scrolls, and window sizes against a window with every kind of
//! tab, in gpui's headless test platform: whatever is done, nothing may panic. Run by
//! `scripts/monkey.sh`, which keeps it from the network and from the user's files, with
//! `MONKEY_SEED` and `MONKEY_STEPS`. Each step is written to stderr before it is done.
#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::path::Path;
use std::process::Command as Std;
use std::time::Duration;

use detente_core::command::{Command, Request, Take, Target};
use detente_core::github::PullRequest;
use detente_core::settings::Settings;
use detente_gui::hidden::HiddenTrees;
use detente_gui::instance::Instance;
use gpui::{
    AnyWindowHandle, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext, point, px, size,
};
use serde_json::json;

/// Leaves the app, would only fail for want of a network, or is not in the test platform.
const LEFT_OUT: [&str; 7] = [
    "input::ShowCharacterPalette",
    "detente::Quit",
    "detente::SignIn",
    "detente::CheckForUpdates",
    "detente::StartAgent",
    "detente::OpenInEditor",
    "detente::OpenTerminal",
];

const KEYS: [&str; 44] = [
    "enter",
    "enter",
    "escape",
    "escape",
    "tab",
    "shift-tab",
    "up",
    "down",
    "left",
    "right",
    "down",
    "up",
    "pageup",
    "pagedown",
    "home",
    "end",
    "backspace",
    "delete",
    "space",
    "a",
    "b",
    "f",
    "g",
    "j",
    "k",
    "n",
    "p",
    "v",
    "x",
    "z",
    "0",
    "1",
    "/",
    ".",
    ":",
    "#",
    "@",
    "secondary-a",
    "secondary-z",
    "secondary-shift-z",
    "secondary-x",
    "secondary-v",
    "shift-down",
    "shift-up",
];

/// xorshift64*.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap()
    }

    fn of<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.below(all.len())]
    }

    #[expect(clippy::cast_precision_loss)]
    fn up_to(&mut self, n: f32) -> f32 {
        (self.next() % 10_000) as f32 / 10_000. * n
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Std::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn run(cx: &mut TestAppContext, command: Command) {
    let request = Request {
        id: 1,
        target: Target::Focused,
        session: None,
        named: false,
        command,
    };
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    if let Err(error) = cx.foreground_executor().block_test(running) {
        eprintln!("not opened: {error}");
    }
    cx.run_until_parked();
}

/// A repository with a branch, a rename, a test, Markdown, a picture, and changes staged and not.
fn repository(d: &Path) -> (String, String) {
    git(d, &["init", "-q"]);
    std::fs::create_dir_all(d.join("src/deep/er")).unwrap();
    let code = |n: usize| {
        (0..n)
            .map(|i| format!("/// Says {i}.\npub fn f{i}(x: u32) -> u32 {{\n    x + {i}\n}}\n\n"))
            .collect::<String>()
    };
    let tests = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {\n        assert_eq!(super::f1(1), 2);\n    }\n}\n";
    std::fs::write(d.join("src/lib.rs"), code(60) + tests).unwrap();
    std::fs::write(d.join("src/deep/er/one.rs"), code(3)).unwrap();
    std::fs::write(d.join("README.md"), "# Title\n\n- [ ] one\n- [x] two\n\n```rust\nfn a() {}\n```\n\n| a | b |\n| - | - |\n| 1 | \u{e9}\u{1f600} |\n").unwrap();
    std::fs::write(d.join("empty.txt"), "").unwrap();
    std::fs::write(d.join("wide.txt"), "\t\u{4f60}\u{597d} ".repeat(400)).unwrap();
    std::fs::write(
        d.join("pic.png"),
        include_bytes!("../../../docs/landing/web.png"),
    )
    .unwrap();
    git(d, &["add", "."]);
    git(
        d,
        &[
            "commit",
            "-qm",
            "one\n\nWith a body, #12, https://example.com/a?b=c.",
        ],
    );
    let base = git(d, &["rev-parse", "HEAD"]);
    git(d, &["switch", "-qc", "topic"]);
    std::fs::write(
        d.join("src/lib.rs"),
        code(61).replace("x + 7", "x * 7") + tests,
    )
    .unwrap();
    git(d, &["mv", "src/deep/er/one.rs", "src/deep/two.rs"]);
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "two"]);
    std::fs::remove_file(d.join("empty.txt")).unwrap();
    git(d, &["commit", "-qam", "three"]);
    let last = git(d, &["rev-parse", "HEAD"]);
    std::fs::write(
        d.join("src/lib.rs"),
        code(59).replace("x + 9", "x - 9") + tests,
    )
    .unwrap();
    git(d, &["add", "."]);
    std::fs::write(d.join("README.md"), "# Title\n\nno end of line").unwrap();
    std::fs::write(d.join("untracked.py"), "def test_a():\n    pass\n").unwrap();
    (base, last)
}

/// A repository in a merge that stopped on a file with two conflicts, and on a deleted one.
fn conflicted(d: &Path) {
    git(d, &["init", "-q"]);
    let text = |a: &str, b: &str| format!("one\n{a}\nthree\nfour\nfive\nsix\n{b}\neight\n");
    std::fs::write(d.join("a.rs"), text("two", "seven")).unwrap();
    std::fs::write(d.join("gone.rs"), "gone\n").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "base"]);
    git(d, &["switch", "-qc", "other"]);
    std::fs::write(d.join("a.rs"), text("two of theirs", "7")).unwrap();
    std::fs::write(d.join("gone.rs"), "changed\n").unwrap();
    git(d, &["commit", "-qam", "theirs"]);
    git(d, &["switch", "-q", "main"]);
    std::fs::write(d.join("a.rs"), text("two of ours", "VII")).unwrap();
    std::fs::remove_file(d.join("gone.rs")).unwrap();
    git(d, &["commit", "-qam", "ours"]);
    git(d, &["merge", "other"]);
}

fn pull(base: &str, last: &str) -> PullRequest {
    let comment = |id: &str, body: &str| json!({"id": id, "author": "bo", "body": body, "created_at": "2026-01-02T03:04:05Z", "url": "u"});
    serde_json::from_value(json!({
        "id": "PR_1", "repository": {"owner": "o", "name": "n"}, "number": 7, "title": "A `title`",
        "body": "Does *things*.\n\n- [ ] task", "url": "https://github.com/o/n/pull/7",
        "state": "open", "draft": false, "author": "ana",
        "base_ref": "main", "head_ref": "topic", "base_oid": base, "head_oid": last,
        "head_repository": "o/n", "additions": 1, "deletions": 3, "files": [],
        "threads": [
            {"id": "T1", "path": "src/lib.rs", "line": 38, "side": "right", "resolved": false,
             "outdated": false, "comments": [comment("C1", "why?"), comment("C2", "```suggestion\n    x\n```")]},
            {"id": "T2", "path": "src/lib.rs", "line": null, "side": "right", "resolved": true,
             "outdated": true, "comments": [comment("C3", "old")]},
        ],
    }))
    .unwrap()
}

/// The windows still open, the workspace's first.
fn windows(cx: &mut TestAppContext) -> Vec<AnyWindowHandle> {
    cx.update(|cx| {
        let of = cx.global::<Instance>().windows.iter().map(|w| w.handle);
        of.collect::<Vec<_>>()
    })
}

#[gpui::test]
#[ignore = "run by scripts/monkey.sh"]
fn it_stands_whatever_is_done(cx: &mut TestAppContext) {
    let number =
        |name: &str, or: u64| std::env::var(name).map_or(or, |given| given.parse::<u64>().unwrap());
    let (seed, steps) = (number("MONKEY_SEED", 1), number("MONKEY_STEPS", 300));
    let mut random = Random((seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));

    let (one, two, trees) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (base, last) = repository(one.path());
    conflicted(two.path());
    cx.update(detente_gui::init);
    cx.update(|cx| {
        let mut settings = Settings::default();
        settings.tests.command = "echo ran".into();
        settings.vim = seed % 3 == 0;
        detente_gui::settings::set(settings, cx);
        cx.set_global(HiddenTrees::at(trees.path().to_owned()));
    });
    let repo = one.path().to_path_buf();
    let opened = |path: &str| Command::Open {
        repo: repo.clone(),
        path: path.into(),
        rev: None,
        lines: None,
        pane: None,
    };
    let diff = |base: Option<&str>, rev: Option<&str>| Command::OpenDiff {
        repo: repo.clone(),
        path: None,
        base: base.map(Into::into),
        rev: rev.map(Into::into),
        pane: None,
        lines: None,
    };
    let start = [
        opened("src/lib.rs"),
        opened("README.md"),
        opened("pic.png"),
        opened("wide.txt"),
        diff(None, None),
        diff(Some(&base), Some(&last)),
        Command::OpenPr {
            repo: repo.clone(),
            pull: Box::new(pull(&base, &last)),
            base: base.clone(),
            pane: None,
        },
        Command::ResolveConflict {
            repo: two.path().to_path_buf(),
            path: "a.rs".into(),
            conflict: 0,
            take: Some(Take::Ours),
            text: None,
            replace: false,
            note: None,
        },
    ];
    for command in start.iter().cloned() {
        run(cx, command);
    }

    let actions = cx.update(|cx| {
        let mut names: Vec<&str> = cx.all_action_names().to_vec();
        names.sort_unstable();
        let ours = |name: &&str| name.starts_with("detente::") && !LEFT_OUT.contains(name);
        (
            names.iter().copied().filter(ours).collect::<Vec<_>>(),
            names,
        )
    });
    let (ours, all) = actions;
    // The buttons of the prompts seen, which are only told by a wrong answer.
    let mut prompts: HashMap<String, Vec<String>> = HashMap::new();
    for step in 0..steps {
        let open = windows(cx);
        if open.is_empty() {
            eprintln!("{step}: every window closed, one opened again");
            run(cx, random.of(&start).clone());
            continue;
        }
        let handle = *random.of(&open);
        let vcx = VisualTestContext::from_window(handle, cx).into_mut();
        match random.below(100) {
            0..=49 => {
                let from = if random.below(8) > 0 { &ours } else { &all };
                let name = *random.of(from);
                if LEFT_OUT.contains(&name) {
                    continue;
                }
                eprintln!("{step}: action {name}");
                vcx.update(|window, cx| {
                    if let Ok(action) = cx.build_action(name, None) {
                        window.dispatch_action(action, cx);
                    }
                });
            }
            50..=79 => {
                let key = *random.of(&KEYS);
                eprintln!("{step}: key {key}");
                vcx.simulate_keystrokes(key);
            }
            80..=91 => {
                let area = vcx.update(|window, _| window.viewport_size());
                let at = point(
                    px(random.up_to(f32::from(area.width))),
                    px(random.up_to(f32::from(area.height))),
                );
                let modifiers = match random.below(5) {
                    0 => Modifiers::control(),
                    1 => Modifiers::shift(),
                    _ => Modifiers::default(),
                };
                let button = if random.below(4) == 0 {
                    MouseButton::Right
                } else {
                    MouseButton::Left
                };
                eprintln!("{step}: {button:?} click at {at:?} {modifiers:?}");
                vcx.simulate_mouse_move(at, None, modifiers);
                vcx.simulate_mouse_down(at, button, modifiers);
                vcx.simulate_mouse_up(at, button, modifiers);
            }
            92..=95 => {
                let area = vcx.update(|window, _| window.viewport_size());
                let position = point(area.width / 2., area.height / 2.);
                let by = px(random.up_to(4000.) - 2000.);
                eprintln!("{step}: scroll by {by:?}");
                vcx.simulate_event(ScrollEvent {
                    position,
                    delta: ScrollDelta::Pixels(point(px(0.), by)),
                    ..Default::default()
                });
            }
            96..=97 => {
                let to = size(
                    px(320. + random.up_to(1600.)),
                    px(200. + random.up_to(1000.)),
                );
                eprintln!("{step}: size {to:?}");
                vcx.simulate_resize(to);
            }
            _ => {
                let command = random.of(&start).clone();
                eprintln!(
                    "{step}: opens {}",
                    serde_json::to_string(&command)
                        .unwrap()
                        .chars()
                        .take(80)
                        .collect::<String>()
                );
                run(cx, command);
            }
        }
        cx.run_until_parked();
        if let Some((asked, _)) = cx.pending_prompt() {
            let buttons = prompts.get(&asked).map_or(&[][..], Vec::as_slice);
            let button = if buttons.is_empty() {
                "?".to_owned()
            } else {
                random.of(buttons).clone()
            };
            eprintln!("{step}: {button} to {asked:?}");
            if let Err(has) = answer(cx, &button) {
                prompts.insert(asked, has);
            }
        }
        if random.below(3) == 0 {
            cx.executor().advance_clock(Duration::from_millis(400));
            cx.run_until_parked();
        }
    }
    let tabs = cx.update(|cx| {
        let windows = cx.global::<Instance>().windows.iter();
        let tabs = windows.map(|w| w.workspace.read(cx).tabs().count());
        tabs.collect::<Vec<_>>()
    });
    eprintln!("done, with {tabs:?} tabs in the windows");
}

/// Presses `button` of the prompt shown. Without that one the prompt is closed, and the ones it
/// has are given.
fn answer(cx: &mut TestAppContext, button: &str) -> Result<(), Vec<String>> {
    let press = || cx.simulate_prompt_answer(button);
    let pressed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(press));
    cx.run_until_parked();
    pressed.map_err(|said| {
        let said = said.downcast_ref::<String>().cloned().unwrap_or_default();
        let has = said.lines().rev().find(|line| line.starts_with('['));
        has.and_then(|has| serde_json::from_str(has).ok())
            .unwrap_or_default()
    })
}
