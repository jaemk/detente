//! Which tests of a repository passed and failed when they were last run (REVIEW-16), by the
//! lines that start them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{Kind, RustPlace, Test, first_line, is_ignored, lines, nearest};
use crate::declarations::outline;
use crate::navigate::Symbol;

/// A test by what it is called and what the line that starts it says, which stay as lines before
/// it change.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Named {
    path: PathBuf,
    names: Vec<String>,
    says: String,
    /// The modules its file is in its crate, for Rust's; `None` when they are not known.
    modules: Option<Vec<String>>,
}

/// What a run that names its tests says of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    Passed,
    Failed,
    /// It is not named: it was not run, or skipped.
    Nothing,
    /// One is named that it may be.
    Unsure,
}

impl Named {
    /// What a run said of it that named the tests `named`, with whether each passed.
    fn said(&self, named: &BTreeMap<String, bool>) -> Said {
        if Kind::of(&self.path) != Some(Kind::Rust) || self.names.is_empty() {
            return Said::Nothing;
        }
        let own = self.names.join("::");
        let Some(modules) = &self.modules else {
            let ends = |name: &String| {
                (name.strip_suffix(&own)).is_some_and(|over| over.is_empty() || over.ends_with(':'))
            };
            return match named.keys().any(ends) {
                true => Said::Unsure,
                false => Said::Nothing,
            };
        };
        let mut whole = modules.join("::");
        if !whole.is_empty() {
            whole += "::";
        }
        whole += &own;
        // One that runs as several has more to its name for each of them.
        let is = |name: &str| {
            let rest = name.strip_prefix(whole.as_str());
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
        };
        let from = named.range(whole.clone()..);
        let mut said = from
            .take_while(|(name, _)| name.starts_with(&whole))
            .filter(|(name, _)| is(name));
        match said.next() {
            None => Said::Nothing,
            Some((_, true)) if said.all(|(_, passed)| *passed) => Said::Passed,
            Some(_) => Said::Failed,
        }
    }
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
    let rust = Kind::of(path) == Some(Kind::Rust);
    let modules = (rust && !starts.is_empty()).then(|| {
        let package = nearest(root, path, "Cargo.toml").unwrap_or_default();
        let file = path.strip_prefix(&package).unwrap_or(path);
        RustPlace::of(file, &root.join(&package)).modules
    });
    let modules = modules.flatten();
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
                modules: modules.clone(),
            },
            end: declared.map_or(next.saturating_sub(1), |symbol| symbol.end),
            ignored: rust && is_ignored(&lines[above]),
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
    /// Whether it was the command known to run the repository's tests, not one typed.
    pub usual: bool,
    /// Whether the command said that all is well.
    pub passed: bool,
    /// Whether tests passed, and whether none that was asked for was skipped.
    pub ran: bool,
    pub every: bool,
    /// The first place that the output names about each test that failed, its line 0-based.
    pub failed: Vec<Option<(PathBuf, usize)>>,
    /// The tests that the output names, and whether they passed ([`Results::named`]).
    ///
    /// [`Results::named`]: crate::results::Results::named
    pub named: BTreeMap<String, bool>,
}

/// What a run says of the tests known before that it does not name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Others {
    /// They were not run, or may not have been.
    #[default]
    Left,
    /// They were run and passed.
    Passed,
    /// There is no telling whether one of those that failed before failed again.
    FailedUnsure,
    /// One of any of them failed.
    AllUnsure,
}

/// What a run says of the tests of a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    others: Others,
    named: BTreeMap<String, bool>,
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
            } else {
                let all = sure && self.every;
                for mark in covered {
                    let passed = match mark.test.said(&self.named) {
                        Said::Passed => true,
                        Said::Failed => false,
                        _ if all && !mark.ignored => true,
                        _ => continue,
                    };
                    tests.entry(mark.test.clone()).or_insert(passed);
                }
            }
        }
        let named = match self.one {
            Some(_) => BTreeMap::new(),
            None => self.named.clone(),
        };
        // Whether it was to run those that failed before.
        let whole = self.usual || self.again;
        let others = match self.one {
            Some(_) => Others::Left,
            None if !sure && self.again => Others::FailedUnsure,
            None if !sure => Others::AllUnsure,
            // One that is not named was not run: cargo stops at the first crate with a failure,
            // and tests only the package it is in.
            None if !named.is_empty() || !whole => Others::Left,
            None if self.passed && self.every => Others::Passed,
            // It may have been skipped, or a failure ended the run before it.
            None => Others::FailedUnsure,
        };
        Some(Change {
            others,
            named,
            tests,
        })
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
        self.0.retain(|test, passed| {
            match (test.said(&change.named), change.others) {
                (Said::Passed, _) => *passed = true,
                (Said::Failed, _) => *passed = false,
                (_, Others::AllUnsure) => return false,
                (_, Others::FailedUnsure) => return *passed,
                (Said::Unsure, Others::Left) => return *passed,
                (Said::Nothing, Others::Left) => {}
                (_, Others::Passed) => *passed = true,
            }
            true
        });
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
            usual: true,
            passed: failed.is_empty(),
            ran: passed > 0,
            every: true,
            failed: failed.iter().map(|at| at.map(place)).collect(),
            named: BTreeMap::new(),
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

        // A cross stays when what was run may not have had the test, and goes when it was
        // skipped or a failure may have ended the run before it.
        let typed = |of: Ended| Ended { usual: false, ..of };
        let crossed = || one(7, all(0, &[Some(("a.rs", 7))]));
        assert_eq!(ran(crossed()), [no, None, None]);
        assert_eq!(ran(typed(all(1, &[]))), [no, None, None]);
        assert_eq!(ran(typed(all(1, &[Some(("a.rs", 12))]))), [no, no, None]);
        assert_eq!(ran(some(all(1, &[]))), [None; 3]);
        assert_eq!(ran(crossed()), [no, None, None]);
        assert_eq!(ran(all(1, &[Some(("a.rs", 12))])), [None, no, None]);
    }

    #[test]
    fn a_test_that_is_named_is_known_by_it() {
        let dir = repository(&[("Cargo.toml", "[package]"), ("own.rs", RUST)]);
        let root = dir.path();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), RUST).unwrap();
        let mut outcomes = Outcomes::default();
        let mut ran = |ended: Ended, named: &[(&str, bool)], path: &str| {
            let named = named.iter().map(|(name, passed)| ((*name).into(), *passed));
            let ended = Ended {
                named: named.collect(),
                ..ended
            };
            if let Some(change) = ended.change(root) {
                outcomes.take_in(change);
            }
            let known = known(&outcomes, root, path).into_iter();
            known.map(|(_, passed)| passed).collect::<Vec<_>>()
        };
        let one = |path: &str, line: usize, of: Ended| Ended {
            one: Test::at(Path::new(path), RUST, line),
            ..of
        };
        let (yes, no) = (Some(true), Some(false));
        let (adds, calls) = ("a::tests::adds", "a::tests::calls");

        // A run that passes without it does not make it one that passed.
        let failed = || one("src/a.rs", 7, all(0, &[Some(("src/a.rs", 7))]));
        assert_eq!(
            ran(failed(), &[(adds, false)], "src/a.rs"),
            [no, None, None]
        );
        let others = [("tests::adds", true), ("a::tests::adds_more", true)];
        assert_eq!(ran(all(2, &[]), &others, "src/a.rs"), [no, None, None]);
        assert_eq!(
            ran(all(1, &[]), &[(adds, true)], "src/a.rs"),
            [yes, None, None]
        );
        // One that fails says which did, also when the place of the failure does not.
        assert_eq!(
            ran(all(1, &[None]), &[(adds, false)], "src/a.rs"),
            [no, None, None]
        );
        assert_eq!(
            ran(all(1, &[None]), &[(calls, false)], "src/a.rs"),
            [None; 3]
        );
        // Of a group, those named, though another was skipped.
        let some = Ended {
            every: false,
            ..all(1, &[])
        };
        let of = [(adds, true)];
        assert_eq!(
            ran(one("src/a.rs", 4, some), &of, "src/a.rs"),
            [yes, None, None]
        );
        // Each of those it runs as.
        let cases = [
            ("a::tests::adds::case_1", true),
            ("a::tests::adds::case_2", false),
        ];
        assert_eq!(ran(all(1, &[None]), &cases, "src/a.rs"), [no, None, None]);

        // Where the module of a file is not known, there is no telling.
        let failed = || one("own.rs", 7, all(0, &[Some(("own.rs", 7))]));
        assert_eq!(ran(failed(), &[], "own.rs"), [no, None, None]);
        assert_eq!(
            ran(all(1, &[]), &[("b::other", true)], "own.rs"),
            [no, None, None]
        );
        assert_eq!(
            ran(all(1, &[]), &[("own::tests::adds", true)], "own.rs"),
            [None; 3]
        );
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
