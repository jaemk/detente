//! Randomized checks of the pure text code, run for as long as asked. Ignored by `cargo test`;
//! run them with `scripts/fuzz.sh`, which limits their memory and CPU.
//!
//! `FUZZ_SECONDS` is how long to run (default 5). A failure is reported with its target and
//! seed; `FUZZ_TARGET` and `FUZZ_SEED` run that case alone.

use std::collections::BTreeSet;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use detente_core::conflict;
use detente_core::declarations;
use detente_core::diff::{Diff, Row};
use detente_core::markdown;
use detente_core::merge::Merge;
use detente_core::resolution::{Choice, FileResolution, Region, State};
use detente_core::settings::Settings;
use detente_core::vim::{self, Motion, Operator};

struct Random(u64);

impl Random {
    fn new(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }

    fn join(&mut self, of: &[&str], max: usize) -> String {
        let count = self.below(max + 1);
        (0..count).map(|_| *self.pick(of)).collect()
    }

    /// Short lines from a small set, so two texts share and repeat many, now and then long.
    fn lines(&mut self) -> String {
        let max = if self.below(20) == 0 { 80 } else { 8 };
        let mut text = self.join(
            &[
                "a\n",
                "b\n",
                "c\n",
                "a b\n",
                "b a\n",
                "\n",
                "  a(b, c);\n",
                "\u{e9} \u{1f980}\n",
                "d\r\n",
                "}\n",
            ],
            max,
        );
        if self.below(4) == 0 {
            text.pop();
        }
        text
    }
}

/// `text` without the numbers its conflicts' markers have.
fn unnumbered(text: &str) -> String {
    text.lines()
        .map(|line| line.split(", conflict ").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

fn merge(random: &mut Random) {
    let (base, ours, theirs) = (random.lines(), random.lines(), random.lines());
    let case = format!("base {base:?} ours {ours:?} theirs {theirs:?}");

    let merged = Merge::lines(&base, &ours, &theirs);
    let swapped = Merge::lines(&base, &theirs, &ours);
    assert_eq!(merged.text(), swapped.text(), "not symmetric: {case}");
    let wand = merged.clone().magic_wand();
    assert!(
        wand.conflicts().count() <= merged.conflicts().count(),
        "{case}"
    );

    let mut file = FileResolution::new(PathBuf::from("f"), &base, &ours, &theirs);
    let side = |of: fn(&Region) -> &str, file: &FileResolution| -> String {
        file.regions.iter().map(of).collect()
    };
    assert_eq!(side(Region::base, &file), base, "base side: {case}");
    assert_eq!(side(Region::ours, &file), ours, "our side: {case}");
    assert_eq!(side(Region::theirs, &file), theirs, "their side: {case}");

    // Open conflicts are written as markers that read back as the same hunks.
    let written = file.result();
    let hunks =
        conflict::parse(&written).unwrap_or_else(|e| panic!("markers do not parse: {e}: {case}"));
    assert_eq!(hunks.len(), file.open().count(), "{case}");

    // Edited as a whole, the result is what was typed, or the edit is refused.
    let mut typed = file.editable();
    let changed = random.lines();
    if let Some(line) = typed.lines().nth(random.below(6)).map(str::to_owned) {
        typed = typed.replacen(&line, &changed, 1);
    }
    if let Ok(edited) = file.edited(&typed) {
        assert_eq!(unnumbered(&edited.editable()), unnumbered(&typed), "{case}");
        assert!(edited.same_versions(&file), "{case}");
    }

    file.magic_wand();
    let conflicts: Vec<usize> = file.conflicts().collect();
    for index in conflicts {
        let choice = random
            .pick(&[
                Choice::Ours,
                Choice::Theirs,
                Choice::OursThenTheirs,
                Choice::TheirsThenOurs,
                Choice::Base,
            ])
            .clone();
        assert!(file.set(index, State::Chosen(choice)));
    }
    assert!(file.is_resolved(), "{case}");
    file.result();
}

fn markers(random: &mut Random) {
    let text = random.join(
        &[
            "<<<<<<<", ">>>>>>>", "=======", "|||||||", " x", "x", "\n", "\r\n", "\u{e9}", "<",
        ],
        30,
    );
    if let Ok(hunks) = conflict::parse(&text) {
        let lines = text.split_inclusive('\n').count();
        let mut after = 0;
        for hunk in hunks {
            assert!(
                after < hunk.start && hunk.start < hunk.end && hunk.end <= lines,
                "{text:?}: {hunk:?}"
            );
            after = hunk.end;
        }
    }
}

fn diff(random: &mut Random) {
    let (old, new) = (random.lines(), random.lines());
    let case = format!("old {old:?} new {new:?}");
    let diff = Diff::lines(&old, &new);

    let (mut was, mut now) = (Vec::new(), Vec::new());
    for (row, span) in diff.rows.iter().zip(&diff.spans) {
        let line = &diff.text[span.clone()];
        match *row {
            Row::Same { old, new } => {
                was.push((old, line));
                now.push((new, line));
            }
            Row::Removed { old } => was.push((old, line)),
            Row::Added { new } => now.push((new, line)),
        }
    }
    let numbered = |text: &str| -> Vec<(usize, String)> {
        text.lines()
            .enumerate()
            .map(|(i, l)| (i + 1, l.to_owned()))
            .collect()
    };
    let owned = |rows: Vec<(usize, &str)>| -> Vec<(usize, String)> {
        rows.into_iter().map(|(n, l)| (n, l.to_owned())).collect()
    };
    assert_eq!(owned(was), numbered(&old), "old lines: {case}");
    assert_eq!(owned(now), numbered(&new), "new lines: {case}");

    for (words, span) in diff.words().iter().zip(&diff.spans) {
        let line = &diff.text[span.clone()];
        let mut end = 0;
        for word in words {
            assert!(
                word.start >= end && line.get(word.clone()).is_some(),
                "words {words:?} of {line:?}: {case}"
            );
            end = word.end;
        }
    }
    diff.hunks();
    diff.counts();
}

fn motions(random: &mut Random) {
    use Motion::*;
    let text = random.join(
        &[
            "a",
            "b",
            " ",
            "\t",
            "\n",
            "\r\n",
            "(",
            ")",
            "{",
            "}",
            ".",
            "\u{e9}",
            "\u{1f980}",
        ],
        40,
    );
    let boundaries: Vec<usize> = (0..=text.len())
        .filter(|&i| text.is_char_boundary(i))
        .collect();
    let at = *random.pick(&boundaries);
    let anchor = *random.pick(&boundaries);
    let count = *random.pick(&[None, Some(1), Some(2), Some(1000)]);
    let motion = *random.pick(&[
        Left,
        Right,
        Up,
        Down,
        NextWord,
        PreviousWord,
        WordEnd,
        LineStart,
        FirstNonBlank,
        LineEnd,
        FileStart,
        FileEnd,
        ParagraphForward,
        ParagraphBack,
        MatchingBracket,
    ]);
    let case = format!("{text:?} at {at} {motion:?} {count:?}");

    let to = vim::apply(&text, at, motion, count);
    assert!(text.is_char_boundary(to), "{case}");
    for operator in [Operator::Delete, Operator::Change] {
        let (range, line) = vim::motion_range(&text, at, motion, count, operator);
        let mut left = text.clone();
        assert!(text.get(range.clone()).is_some(), "{case}: {range:?}");
        left.replace_range(range.clone(), "");
        let cursor = vim::after_delete(&left, range.start, line);
        assert!(left.is_char_boundary(cursor), "{case}: {range:?}");
    }
    for line in [false, true] {
        let range = vim::visual_range(&text, anchor, at, line);
        assert!(text.get(range).is_some(), "{case}");
    }
    if let Some((start, word)) = vim::word_at(&text, at) {
        for forward in [false, true] {
            let found = vim::search(&text, start, word, forward, true);
            assert!(found.is_some_and(|i| text.is_char_boundary(i)), "{case}");
        }
    }
}

fn settings(random: &mut Random) {
    let text = random.join(
        &[
            "theme",
            "raise",
            "vim",
            "display",
            "[github]\n",
            "[colors.dark]\n",
            "token",
            "background",
            "keyword",
            " = ",
            "\"dark\"",
            "\"#fff\"",
            "\"#\u{e9}\u{e9}\u{e9}\"",
            "\"#12345678\"",
            "true",
            "1",
            "\n",
            "[",
            "\"",
            ".",
        ],
        20,
    );
    // Any answer will do: it must not panic.
    let _ = Settings::parse(&text);
}

fn headings(random: &mut Random) {
    let text = random.join(
        &[
            "# ",
            "## ",
            "#",
            "a",
            "b c",
            "\u{e9}\u{1f980}",
            "\u{a0}",
            "\n",
            "\n",
            "\n\n",
            "\r\n",
            "\r",
            "\t",
            "    ",
            "===\n",
            "---\n",
            "```\n",
            "~~~",
            "`",
            "> ",
            "- ",
            "1. ",
            "<h2 id=\"a\">",
            "</h2>",
            "<a name=b>",
            "<!--",
            "-->",
            "[a](b)",
            "|a|b|\n|-|-|\n",
            "\\",
            "&amp;",
            "\0",
        ],
        24,
    );
    let lines: Vec<&str> = text.split('\n').collect();
    let sections = declarations::outline(Path::new("a.md"), &text);
    for (nth, section) in sections.iter().enumerate() {
        let case = format!("{text:?}: {section:?}");
        assert!(
            section.line <= section.end && section.end < lines.len(),
            "{case}"
        );
        assert!(
            section.column <= lines[section.line].chars().count(),
            "{case}"
        );
        assert!(!section.name.trim().is_empty(), "{case}");
        let before = nth.checked_sub(1).map(|before| &sections[before]);
        assert!(
            before.is_none_or(|before| before.line <= section.line),
            "{case}"
        );
        assert!(
            section.depth <= before.map_or(0, |before| before.depth + 1),
            "{case}"
        );
    }
    for anchor in ["a", "b", "b-c", "a-1", "\u{e9}"] {
        if let Some(at) = markdown::heading(&text, anchor) {
            assert!(text.get(at.clone()).is_some(), "{text:?}: {at:?}");
        }
    }
}

type Target = (&'static str, fn(&mut Random));

const TARGETS: [Target; 6] = [
    ("merge", merge),
    ("markers", markers),
    ("diff", diff),
    ("motions", motions),
    ("settings", settings),
    ("headings", headings),
];

#[test]
#[ignore = "run with scripts/fuzz.sh"]
fn fuzz() {
    let var = |name: &str| std::env::var(name).ok();
    let seconds = var("FUZZ_SECONDS").map_or(5, |s| s.parse().expect("FUZZ_SECONDS"));
    let only = var("FUZZ_TARGET");
    let replay: Option<u64> = var("FUZZ_SEED").map(|s| s.parse().expect("FUZZ_SEED"));

    // Each panic's message is kept for the report instead of printed as it happens.
    let message = Arc::new(Mutex::new(String::new()));
    let kept = message.clone();
    panic::set_hook(Box::new(move |info| {
        *kept.lock().unwrap() = info.to_string();
    }));

    // A case that does not come back is a failure too.
    let current = Arc::new(AtomicU64::new(0));
    let watched = current.clone();
    std::thread::spawn(move || {
        let mut last = u64::MAX;
        loop {
            std::thread::sleep(Duration::from_secs(20));
            let seed = watched.load(Ordering::Relaxed);
            if seed == last {
                eprintln!("HANG: seed {seed}");
                std::process::abort();
            }
            last = seed;
        }
    });

    let started = Instant::now();
    let mut reported = Instant::now();
    let mut failures = BTreeSet::new();
    let mut seed = replay.unwrap_or(0);
    loop {
        current.store(seed, Ordering::Relaxed);
        for (name, target) in TARGETS {
            if only.as_deref().is_some_and(|only| only != name) {
                continue;
            }
            let run = panic::catch_unwind(AssertUnwindSafe(|| target(&mut Random::new(seed))));
            if run.is_err() {
                let message = message.lock().unwrap().clone();
                // The first case of each place that fails.
                let place = message.lines().next().unwrap_or_default().to_owned();
                if failures.insert((name, place)) {
                    eprintln!("FAILED {name} seed {seed}: {message}\n");
                }
            }
        }
        if replay.is_some() || started.elapsed() >= Duration::from_secs(seconds) {
            break;
        }
        if reported.elapsed() >= Duration::from_secs(60) {
            reported = Instant::now();
            eprintln!("{seed} cases, {} failing places", failures.len());
        }
        seed += 1;
    }
    let _ = panic::take_hook();
    println!("ran {} cases per target", seed + 1);
    assert!(failures.is_empty(), "{} failing places", failures.len());
}
