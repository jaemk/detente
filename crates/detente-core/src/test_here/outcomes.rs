//! Which tests of a repository passed and failed when they were last run (REVIEW-16), by the
//! lines that start them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{Kind, Test, first_line, is_ignored, lines};
use crate::declarations::outline;
use crate::navigate::Symbol;

/// A test by what it is called and what the line that starts it says, which stay as lines before
/// it change.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Named {
    path: PathBuf,
    names: Vec<String>,
    says: String,
}

/// A line that starts a test that can be run by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// 0-based.
    pub line: usize,
    pub test: Named,
    /// The last line that is of the test.
    end: usize,
    /// Whether it only runs when asked for by itself.
    ignored: bool,
}

/// The tests that the lines of `text` start, the file at `path` of the repository at `root`.
/// `symbols` are its declarations.
pub fn marks(root: &Path, path: &Path, text: &str, symbols: &[Symbol]) -> Vec<Mark> {
    let starts = lines(root, path, text, symbols);
    let lines: Vec<&str> = text.lines().collect();
    let mark = |(at, &line): (usize, &usize)| {
        let declared = symbols.iter().find(|symbol| symbol.line == line);
        let next = starts.get(at + 1).map_or(lines.len(), |next| *next);
        let above = first_line(&lines, line)..line;
        Mark {
            line,
            test: Named {
                path: path.to_owned(),
                names: Test::in_lines(path, &lines, symbols, line).map_or(Vec::new(), |t| t.names),
                says: lines[line].trim().to_owned(),
            },
            end: declared.map_or(next.saturating_sub(1), |symbol| symbol.end),
            ignored: Kind::of(path) == Some(Kind::Rust) && is_ignored(&lines[above]),
        }
    };
    starts.iter().enumerate().map(mark).collect()
}

/// A run of tests that ended.
#[derive(Debug, Clone)]
pub struct Ended {
    /// What was run, unless it was all of them or those that failed before.
    pub one: Option<Test>,
    /// Whether it was those that failed before.
    pub again: bool,
    /// Whether the command said that all is well.
    pub passed: bool,
    /// Whether tests passed, and whether none that was asked for was skipped.
    pub ran: bool,
    pub every: bool,
    /// The first place that the output names about each test that failed, its line 0-based.
    pub failed: Vec<Option<(PathBuf, usize)>>,
}

/// What a run says of the tests known before that it does not name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Others {
    /// They were not run.
    #[default]
    Left,
    /// Those that were run passed.
    Passed,
    /// One of those that failed before failed again, which one is not known.
    FailedUnsure,
    /// One of any of them failed.
    AllUnsure,
}

/// What a run says of the tests of a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    others: Others,
    tests: BTreeMap<Named, bool>,
}

impl Ended {
    /// What it says of the tests of the files at `root`, as they are now. `None` when that is
    /// nothing: it did not build, or no test ran.
    pub fn change(&self, root: &Path) -> Option<Change> {
        let failed = !self.failed.is_empty();
        if self.passed == failed || (self.passed && !self.ran) {
            return None;
        }
        let read = |path: &Path| {
            let text = std::fs::read_to_string(root.join(path)).unwrap_or_default();
            marks(root, path, &text, &outline(path, &text))
        };
        let places = self.failed.iter().flatten();
        let mut files: BTreeMap<&Path, Vec<Mark>> = BTreeMap::new();
        let mut tests = BTreeMap::new();
        let mut found = 0;
        for (path, line) in places {
            let marks = files.entry(path).or_insert_with(|| read(path));
            let around = marks.iter().rfind(|mark| mark.line <= *line);
            if let Some(mark) = around.filter(|mark| *line <= mark.end) {
                found += 1;
                tests.insert(mark.test.clone(), false);
            }
        }
        let sure = found == self.failed.len();
        if let Some(one) = &self.one {
            let of = read(&one.path);
            let covered = of.iter().filter(|mark| one.covers(mark));
            if one.one || one.by_line() {
                // Where it failed can be in what it calls.
                tests.extend(covered.map(|mark| (mark.test.clone(), self.passed)));
            } else if sure && self.every {
                for mark in covered.filter(|mark| !mark.ignored) {
                    tests.entry(mark.test.clone()).or_insert(true);
                }
            }
        }
        let others = match self.one {
            Some(_) => Others::Left,
            None if sure => Others::Passed,
            None if self.again => Others::FailedUnsure,
            None => Others::AllUnsure,
        };
        Some(Change { others, tests })
    }
}

impl Test {
    /// Whether its runner finds it by its line alone.
    fn by_line(&self) -> bool {
        matches!(self.kind, Kind::Elixir | Kind::Ruby)
    }

    /// Whether `mark`, of its file, is this test or one within it.
    fn covers(&self, mark: &Mark) -> bool {
        match self.by_line() {
            true => mark.line == self.line,
            false => mark.test.names.starts_with(&self.names),
        }
    }
}

/// How the tests of a repository ended when they were last run, as far as that is known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcomes(BTreeMap<Named, bool>);

impl Outcomes {
    /// Whether `test` passed. `None` when it did not run, or there is no telling.
    pub fn passed(&self, test: &Named) -> Option<bool> {
        self.0.get(test).copied()
    }

    pub fn take_in(&mut self, change: Change) {
        match change.others {
            Others::Left => {}
            Others::Passed => self.0.values_mut().for_each(|passed| *passed = true),
            Others::FailedUnsure => self.0.retain(|_, passed| *passed),
            Others::AllUnsure => self.0.clear(),
        }
        self.0.extend(change.tests);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUST: &str = "\
fn helper() {
    panic!();
}

mod tests {
    #[test]
    fn adds() {
        assert!(false);
    }

    #[test]
    fn calls() {
        helper();
    }

    #[test]
    #[ignore]
    fn slow() {}
}
";

    fn repository(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            std::fs::write(dir.path().join(path), text).unwrap();
        }
        dir
    }

    fn all(passed: usize, failed: &[Option<(&str, usize)>]) -> Ended {
        let place = |(path, line): (&str, usize)| (PathBuf::from(path), line);
        Ended {
            one: None,
            again: false,
            passed: failed.is_empty(),
            ran: passed > 0,
            every: true,
            failed: failed.iter().map(|at| at.map(place)).collect(),
        }
    }

    /// What `outcomes` says of the tests of `path`, by what they are called.
    fn known(outcomes: &Outcomes, root: &Path, path: &str) -> Vec<(String, Option<bool>)> {
        let text = std::fs::read_to_string(root.join(path)).unwrap();
        let path = Path::new(path);
        let marks = marks(root, path, &text, &outline(path, &text));
        let marks = marks.into_iter().map(|mark| {
            let passed = outcomes.passed(&mark.test);
            (mark.test.says, passed)
        });
        marks.collect()
    }

    #[test]
    fn a_test_is_known_by_the_runs_it_was_in() {
        let dir = repository(&[("a.rs", RUST)]);
        let root = dir.path();
        let mut outcomes = Outcomes::default();
        let mut ran = |ended: Ended| {
            if let Some(change) = ended.change(root) {
                outcomes.take_in(change);
            }
            let known = known(&outcomes, root, "a.rs");
            known
                .into_iter()
                .map(|(_, passed)| passed)
                .collect::<Vec<_>>()
        };
        let one = |line: usize, of: Ended| Ended {
            one: Test::at(Path::new("a.rs"), RUST, line),
            ..of
        };
        let (yes, no) = (Some(true), Some(false));

        // Of a run of all, those whose own lines the output names.
        assert_eq!(ran(all(2, &[])), [None; 3]);
        assert_eq!(ran(all(1, &[Some(("a.rs", 7))])), [no, None, None]);
        // It does not build, and no test ran: nothing is known anew.
        let broken = Ended {
            passed: false,
            ..all(0, &[])
        };
        assert_eq!(ran(broken.clone()), [no, None, None]);
        assert_eq!(ran(one(7, broken)), [no, None, None]);
        assert_eq!(ran(one(7, all(0, &[]))), [no, None, None]);

        // One by itself failed also where it calls another.
        assert_eq!(ran(one(12, all(0, &[Some(("a.rs", 1))]))), [no, no, None]);
        // Which of two failed again is not known.
        let again = |of: Ended| Ended { again: true, ..of };
        assert_eq!(ran(again(all(1, &[Some(("a.rs", 1))]))), [None; 3]);
        assert_eq!(ran(one(12, all(1, &[]))), [None, yes, None]);
        assert_eq!(ran(all(1, &[Some(("a.rs", 7))])), [no, yes, None]);
        assert_eq!(ran(again(all(1, &[]))), [yes, yes, None]);
        assert_eq!(ran(all(1, &[None])), [None; 3]);

        // A group's all, but for those that run only when asked for.
        assert_eq!(ran(one(4, all(1, &[Some(("a.rs", 7))]))), [no, yes, None]);
        assert_eq!(ran(one(4, all(2, &[]))), [yes, yes, None]);
        assert_eq!(ran(one(17, all(1, &[]))), [yes; 3]);
        assert_eq!(ran(all(3, &[])), [yes; 3]);
        // Unless some were left out.
        let some = |of: Ended| Ended { every: false, ..of };
        assert_eq!(ran(all(1, &[None])), [None; 3]);
        assert_eq!(ran(some(one(4, all(2, &[])))), [None; 3]);
    }

    #[test]
    fn a_test_is_known_again_when_it_moves() {
        let script =
            "test('adds', () => {\n  expect(1).toBe(2);\n});\ntest('subtracts', () => {});\n";
        let ruby = "it \"adds\" do\n  expect(1).to eq(2)\nend\n";
        let dir = repository(&[
            ("a.test.js", script),
            ("package.json", r#"{"scripts": {"test": "jest"}}"#),
            ("a_spec.rb", ruby),
        ]);
        let root = dir.path();
        let mut outcomes = Outcomes::default();
        let failed = [Some(("a.test.js", 1)), Some(("a_spec.rb", 1))];
        outcomes.take_in(all(1, &failed).change(root).unwrap());
        for (path, text) in [("a.test.js", script), ("a_spec.rb", ruby)] {
            std::fs::write(root.join(path), format!("\n\n{text}")).unwrap();
        }
        let passed = |path| -> Vec<Option<bool>> {
            known(&outcomes, root, path)
                .into_iter()
                .map(|(_, passed)| passed)
                .collect()
        };
        assert_eq!(passed("a.test.js"), [Some(false), None]);
        assert_eq!(passed("a_spec.rb"), [Some(false)]);
    }
}
