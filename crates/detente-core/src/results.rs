//! What the output of a run of tests says of them (REVIEW-12): how many passed, which failed and
//! where it says why, and the command that runs those again. It reads what Rust's (`cargo test`
//! and nextest), Go's, Python's (pytest), JavaScript's (Jest, Vitest, Mocha, Node), Elixir's, and
//! Ruby's (RSpec) runners write; of others there is nothing to say.

use std::collections::BTreeMap;

/// How many tests ended each way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
}

impl Tally {
    fn add(&mut self, other: Tally) {
        self.passed += other.passed;
        self.failed += other.failed;
        self.skipped += other.skipped;
    }
}

/// A test that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// As the runner names it.
    pub name: String,
    /// The line of the output that says why, or the one that says it failed.
    pub line: usize,
    /// Whether `line` says why, not only that it failed.
    told: bool,
}

/// What the output read so far says.
#[derive(Debug, Clone, Default)]
pub struct Results {
    /// Of the runs that said how many ended how: a workspace has one for each of its crates.
    summed: Tally,
    /// Of the tests named one by one since the last of those.
    counted: Tally,
    /// Whether Go said that the tests of a package passed, which it does without their number.
    package: bool,
    /// Whether a run said that it ran none.
    none: bool,
    /// The tests that Rust's runners named, and whether each passed. A crate's are not told from
    /// those of another with the same name: it is one that passed in all of them.
    named: BTreeMap<String, bool>,
    failures: Vec<Failure>,
    /// Pytest's headings over why a test failed, which come before its names.
    headings: Vec<(String, usize)>,
}

/// What a line of the output is about, to color it by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Tests that failed, or an error.
    Bad,
    Warning,
    /// All of a run's tests passed.
    Good,
    /// One test that passed or was skipped, which there may be many of.
    Quiet,
}

impl Results {
    pub fn tally(&self) -> Tally {
        let mut tally = self.summed;
        tally.add(self.counted);
        tally.failed = tally.failed.max(self.failures.len());
        tally
    }

    /// Whether tests ran and passed.
    pub fn any_passed(&self) -> bool {
        self.package || self.tally().passed > 0
    }

    /// Whether the output says that not one test ran: there is none, or what was asked for is not
    /// the name of one.
    pub fn none_ran(&self) -> bool {
        let tally = self.tally();
        !self.any_passed() && tally.failed == 0 && (self.none || tally.skipped > 0)
    }

    /// The tests that Rust's runners named, by their names in their crate, and whether they
    /// passed.
    pub fn named(&self) -> &BTreeMap<String, bool> {
        &self.named
    }

    /// The tests that failed, in the order the output names them.
    pub fn failures(&self) -> &[Failure] {
        &self.failures
    }

    /// Reads `line`, the output's number `at`.
    pub fn read(&mut self, at: usize, line: &str) {
        if let Some(tally) = summary(line) {
            self.summed.add(tally);
            self.counted = Tally::default();
            self.none |= tally == Tally::default();
            return;
        }
        let bare = line.trim();
        if let Some(ran) = go_package(line) {
            self.package |= ran;
            self.none |= !ran;
        }
        if let Some((name, end)) = cargo_test(line) {
            match end {
                "ok" => {
                    self.counted.passed += 1;
                    self.name(name, true);
                }
                "FAILED" => {
                    self.counted.failed += 1;
                    self.name(name, false);
                    self.push(name, at, false);
                }
                _ => self.counted.skipped += 1,
            }
        } else if let Some(name) = cargo_heading(line) {
            // Of a quiet run's tests it is all that names them.
            let named = (self.failures.iter_mut()).find(|f| !f.told && f.name == name);
            match named {
                Some(failure) => (failure.line, failure.told) = (at, true),
                None => self.push(name, at, true),
            }
        } else if let Some((passed, name)) = nextest(bare) {
            self.name(name.rsplit(' ').next().unwrap_or(name), passed);
            // The failed ones are named again at the end.
            match (passed, self.failures.iter().any(|f| f.name == name)) {
                (true, _) => self.counted.passed += 1,
                (false, false) => {
                    self.counted.failed += 1;
                    self.push(name, at, true);
                }
                (false, true) => {}
            }
        } else if let Some((end, name)) = go_test(bare) {
            match end {
                "FAIL" => {
                    // One with tests in it failed as they did, and is named before them.
                    let within = |f: &Failure| {
                        (name.strip_prefix(&f.name)).is_some_and(|rest| rest.starts_with('/'))
                    };
                    if self.failures.last().is_some_and(within) {
                        self.failures.pop();
                    }
                    self.push(name, at, true);
                }
                _ if line.starts_with(' ') => {}
                "PASS" => self.counted.passed += 1,
                _ => self.counted.skipped += 1,
            }
        } else if let Some(name) = pytest_heading(line) {
            self.headings.push((name.to_owned(), at));
        } else if let Some(name) = pytest_failure(line) {
            let own = name.split_once("::").map(|(_, own)| own.replace("::", "."));
            let headed = own.and_then(|own| {
                let found = self.headings.iter().position(|(name, _)| *name == own)?;
                Some(self.headings.remove(found).1)
            });
            self.push(name, headed.unwrap_or(at), true);
        } else if let Some(name) = other_failure(line)
            && !self.failures.iter().any(|f| f.name == name)
        {
            self.push(name, at, true);
        }
    }

    fn name(&mut self, name: &str, passed: bool) {
        let all = self.named.entry(name.to_owned()).or_insert(true);
        *all &= passed;
    }

    fn push(&mut self, name: &str, line: usize, told: bool) {
        let name = name.to_owned();
        self.failures.push(Failure { name, line, told });
    }

    /// `command`, which these are the results of, for only the tests that failed: `None` when
    /// none did, or it is not known how to ask for them.
    pub fn again(&self, command: &str) -> Option<String> {
        if self.failures.is_empty() {
            return None;
        }
        let command = command.trim();
        let words = words(command);
        let has = |word: &str| words.contains(&word);
        let names = || self.failures.iter().map(|f| f.name.as_str());
        match runner(command)? {
            Runner::Cargo => {
                // The tests in documentation have names that cannot be given.
                let named = names().filter(|n| !n.contains(' '));
                let named: Vec<String> = named.map(quoted).collect();
                // Given twice it is refused.
                let split = match (has("--"), has("--exact")) {
                    (_, true) => "",
                    (true, false) => " --exact",
                    (false, false) => " -- --exact",
                };
                (!named.is_empty()).then(|| format!("{command}{split} {}", named.join(" ")))
            }
            Runner::Nextest => {
                let each = names().map(|name| {
                    let name = name.rsplit(' ').next().unwrap_or(name);
                    format!("test(={name})")
                });
                let any = each.collect::<Vec<_>>().join(" | ");
                Some(with_filter_set(&words, &quoted(&any)))
            }
            Runner::Go => {
                let mut tops: Vec<&str> =
                    names().map(|n| n.split('/').next().unwrap_or(n)).collect();
                tops.dedup();
                let any = format!("^({})$", tops.join("|"));
                Some(format!("{command} -run {}", quoted(&any)))
            }
            Runner::Pytest => match has("--last-failed") || has("--lf") {
                true => Some(command.to_owned()),
                false => Some(format!("{command} --last-failed")),
            },
            Runner::Mix => match has("--failed") {
                true => Some(command.to_owned()),
                false => Some(format!("{command} --failed")),
            },
            Runner::Rspec => None,
        }
    }
}

/// The command of cargo-nextest that `words` are, running the tests of `set` in place of those
/// of its own filter sets: a test in any one set is run. After `--` none is read.
fn with_filter_set(words: &[&str], set: &str) -> String {
    let end = words.iter().position(|word| *word == "--");
    let (options, rest) = words.split_at(end.unwrap_or(words.len()));
    let mut kept = Vec::new();
    let mut options = options.iter();
    while let Some(word) = options.next() {
        match *word {
            "-E" | "--filterset" | "--filter-expr" => {
                options.next();
            }
            _ if word.starts_with("--filterset=") || word.starts_with("--filter-expr=") => {}
            _ => kept.push(*word),
        }
    }
    kept.extend(["-E", set]);
    kept.extend(rest);
    kept.join(" ")
}

/// A program that runs tests and can be told which.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Runner {
    Cargo,
    Nextest,
    Go,
    Pytest,
    Mix,
    Rspec,
}

/// What `command` runs tests with. `None` when it is not known, and for several commands: there
/// is no telling which to narrow.
pub(crate) fn runner(command: &str) -> Option<Runner> {
    if has_operator(command) {
        return None;
    }
    let words = words(command);
    let after = |program: &str, sub: &[&str]| {
        let mut rest = words.iter().skip_while(|word| **word != program).skip(1);
        let mut next = rest.find(|word| !word.starts_with('+'));
        // `go -C DIR test`
        if next == Some(&"-C") {
            next = rest.nth(1);
        }
        next.is_some_and(|word| sub.contains(word))
    };
    let runs = |program: &str| {
        let named = |word: &&str| word.rsplit('/').next() == Some(program);
        words.iter().any(named)
    };
    let known = [
        (after("cargo", &["test", "t"]), Runner::Cargo),
        (after("cargo", &["nextest"]), Runner::Nextest),
        (after("go", &["test"]), Runner::Go),
        (runs("pytest"), Runner::Pytest),
        (after("mix", &["test"]), Runner::Mix),
        (runs("rspec"), Runner::Rspec),
    ];
    let known = known.into_iter().find(|(is, _)| *is);
    known.map(|(_, runner)| runner)
}

/// Whether a shell reads `command` as several, or with its input or output elsewhere: it has an
/// operator outside quotes. Quotes left open are taken for one, as what they hold is not known.
fn has_operator(command: &str) -> bool {
    let mut quote = None;
    for c in command.chars() {
        match quote {
            Some(open) if open == c => quote = None,
            Some(_) => {}
            None if matches!(c, '\'' | '"') => quote = Some(c),
            None if matches!(c, '&' | '|' | ';' | '<' | '>' | '\n') => return true,
            None => {}
        }
    }
    quote.is_some()
}

/// The words of a shell's `command` as they are written, quotes and all.
pub(crate) fn words(command: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let (mut start, mut quote) = (None, None);
    for (at, c) in command.char_indices() {
        if quote.is_none() && c.is_whitespace() {
            words.extend(start.take().map(|start| &command[start..at]));
            continue;
        }
        start.get_or_insert(at);
        match quote {
            None if matches!(c, '\'' | '"') => quote = Some(c),
            Some(open) if open == c => quote = None,
            _ => {}
        }
    }
    words.extend(start.map(|start| &command[start..]));
    words
}

/// `text` as one word of a shell's command.
pub(crate) fn quoted(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_:./-".contains(c);
    match !text.is_empty() && text.chars().all(plain) {
        true => text.to_owned(),
        false => format!("'{}'", text.replace('\'', r"'\''")),
    }
}

/// What a line that says how many tests ended how says.
fn summary(line: &str) -> Option<Tally> {
    let bare = line.trim();
    if let Some(rest) = line.strip_prefix("test result: ") {
        return tally(rest.split_once(". ")?.1);
    }
    if let Some(rest) = bare.strip_prefix("Summary [") {
        return tally(rest.split_once("run: ")?.1);
    }
    // Jest's, then Vitest's: `Tests:  1 failed, 2 passed, 3 total`, `Tests  1 failed | 2 passed`.
    if let Some(rest) = (bare.strip_prefix("Tests:")).or_else(|| bare.strip_prefix("Tests  ")) {
        return tally(rest);
    }
    // Node's: `# pass 2`, a line for each.
    if let Some(rest) = (line.strip_prefix("# ")).or_else(|| line.strip_prefix("\u{2139} ")) {
        let (word, n) = rest.split_once(' ')?;
        let known = matches!(word, "pass" | "fail" | "skipped" | "todo");
        return tally(&format!("{} {word}", n.parse::<usize>().ok()?)).filter(|_| known);
    }
    // Mocha's: `10 passing (5ms)`, a line for each.
    let mut words = bare.split(' ');
    if let (Some(n), Some("passing" | "failing" | "pending")) = (words.next(), words.next())
        && n.parse::<usize>().is_ok()
        && words.next().is_none_or(|time| time.starts_with('('))
    {
        return tally(bare);
    }
    // Pytest's: `=== 1 failed, 2 passed in 0.12s ===`, without the lines when it is quiet.
    let within = bare.trim_matches('=').trim();
    if let Some((counts, time)) = within.rsplit_once(" in ")
        && time.starts_with(|c: char| c.is_ascii_digit())
        && time
            .split(' ')
            .next()
            .is_some_and(|time| time.ends_with('s'))
    {
        return each_counts(counts).then(|| tally(counts)).flatten();
    }
    // Elixir's and RSpec's: `3 tests, 1 failure`, `3 examples, 1 failure, 1 pending`.
    let total = ["tests,", "test,", "examples,", "example,"];
    if bare
        .split(' ')
        .nth(1)
        .is_some_and(|word| total.contains(&word))
        && each_counts(bare)
    {
        return tally(bare);
    }
    None
}

/// Whether `counts` is only numbers of something, with commas between.
fn each_counts(counts: &str) -> bool {
    counts
        .split(", ")
        .all(|count| (count.split_once(' ')).is_some_and(|(n, _)| n.parse::<usize>().is_ok()))
}

/// The tests that `counts` counts: `30 passed; 2 failed`.
fn tally(counts: &str) -> Option<Tally> {
    let (mut tally, mut total, mut any) = (Tally::default(), 0, false);
    for count in counts.split([',', ';', '|']) {
        let mut words = count.split_whitespace();
        let Some(n) = words.next().and_then(|n| n.parse::<usize>().ok()) else {
            continue;
        };
        *match words.next() {
            Some("passed" | "passing" | "pass") => &mut tally.passed,
            Some("failed" | "failing" | "failure" | "failures" | "fail" | "error" | "errors") => {
                &mut tally.failed
            }
            Some("ignored" | "skipped" | "pending" | "todo" | "excluded") => &mut tally.skipped,
            Some("test" | "tests" | "example" | "examples") => &mut total,
            _ => continue,
        } += n;
        any = true;
    }
    if tally.passed == 0 {
        tally.passed = total.saturating_sub(tally.failed + tally.skipped);
    }
    any.then_some(tally)
}

/// `test NAME ... ok`, by name and how it ended.
fn cargo_test(line: &str) -> Option<(&str, &str)> {
    let (name, end) = line.strip_prefix("test ")?.rsplit_once(" ... ")?;
    let word = end.split([',', ' ']).next()?;
    let name = name.strip_suffix(" - should panic").unwrap_or(name);
    matches!(word, "ok" | "FAILED" | "ignored").then_some((name, word))
}

/// The test whose output is below `---- NAME stdout ----`.
fn cargo_heading(line: &str) -> Option<&str> {
    let within = line.strip_prefix("---- ")?.strip_suffix(" ----")?;
    within.strip_suffix(" stdout")
}

/// `PASS [   0.004s] (1/3) CRATE NAME`: whether it passed, and which.
fn nextest(bare: &str) -> Option<(bool, &str)> {
    let (word, rest) = bare.split_once(' ')?;
    let passed = matches!(word, "PASS" | "LEAK" | "FLAKY");
    if !passed && !matches!(word, "FAIL" | "TIMEOUT") && !word.starts_with("SIG") {
        return None;
    }
    let name = rest.trim_start().strip_prefix('[')?.split_once("] ")?.1;
    let name = name.trim_start();
    let name = match name.strip_prefix('(').and_then(|n| n.split_once(')')) {
        Some((_, name)) => name.trim_start(),
        None => name,
    };
    name.contains(' ').then_some((passed, name))
}

/// Whether tests ran, of the package that `line` says is all right: `ok example.com/a 0.01s`, or
/// `? example.com/b [no test files]`, with tabs between, which are spaces in the lines of a run.
fn go_package(line: &str) -> Option<bool> {
    let none = ["[no test files]", "[no tests to run]"];
    let none = none.iter().any(|end| line.trim_end().ends_with(end));
    let rest = line.strip_prefix("ok").or_else(|| line.strip_prefix('?'))?;
    let package = rest.trim_start();
    // Another runner has one space after its `ok`, and more words.
    let apart = rest.len() - package.len() > 2 || rest.contains('\t');
    (apart && !package.is_empty()).then_some(!none && line.starts_with("ok"))
}

/// `--- FAIL: TestName (0.00s)`: how it ended, and which.
fn go_test(bare: &str) -> Option<(&str, &str)> {
    let (end, name) = bare.strip_prefix("--- ")?.split_once(": ")?;
    let name = name.rsplit_once(" (")?.0;
    matches!(end, "PASS" | "FAIL" | "SKIP").then_some((end, name))
}

/// `____ test_name ____`, over why it failed.
fn pytest_heading(line: &str) -> Option<&str> {
    let within = line.strip_prefix("__")?.strip_suffix("__")?;
    let name = within.trim_matches('_');
    // Its own underscores are inside the spaces.
    let name = name.strip_prefix(' ')?.strip_suffix(' ')?;
    (!name.is_empty()).then_some(name)
}

/// `FAILED tests/test_a.py::test_name - why`, or an `ERROR` of one.
fn pytest_failure(line: &str) -> Option<&str> {
    let rest = (line.strip_prefix("FAILED ")).or_else(|| line.strip_prefix("ERROR "))?;
    let name = rest.split_once(" - ").map_or(rest, |(name, _)| name);
    let file = name.split("::").next().unwrap_or(name);
    file.ends_with(".py").then_some(name)
}

/// The test that a line of another runner says failed.
fn other_failure(line: &str) -> Option<&str> {
    let bare = line.trim();
    // Jest's `\u{25cf} suite \u{203a} name`, whose other headings have no `\u{203a}`.
    if let Some(name) = line.strip_prefix("  \u{25cf} ") {
        return name.contains(" \u{203a} ").then_some(name);
    }
    // Vitest's `FAIL  src/a.test.ts > suite > name`.
    if let Some(name) = bare.strip_prefix("FAIL  ") {
        return name.contains(" > ").then_some(name.trim());
    }
    // Node's `not ok 2 - name`: those within it are indented.
    if let Some(rest) = line.strip_prefix("not ok ") {
        let name = rest.split_once(" - ")?.1;
        return (!name.contains(" # ")).then_some(name);
    }
    // RSpec's `rspec ./spec/a_spec.rb:12 # name`.
    if let Some(rest) = line.strip_prefix("rspec ./") {
        return Some(rest.split_once(" # ")?.1);
    }
    // Elixir's `  1) test name (Module)`.
    let (n, name) = line.strip_prefix("  ")?.split_once(") test ")?;
    (n.parse::<usize>().is_ok() && name.ends_with(')')).then_some(name)
}

/// Whether what was said of a failed test ends before `line`: a list of the tests or how many
/// there are follows.
pub fn ends_failure(line: &str) -> bool {
    line == "failures:" || summary(line).is_some()
}

/// What `line` of the output is about, when that is worth a color.
pub fn tone(line: &str) -> Option<Tone> {
    let bare = line.trim_start();
    if let Some(rest) = line.strip_prefix("test result: ") {
        return Some(match rest.starts_with("ok") {
            true => Tone::Good,
            false => Tone::Bad,
        });
    }
    if let Some(tally) = summary(line) {
        return match (tally.failed, tally.passed) {
            (1.., _) => Some(Tone::Bad),
            (0, 1..) => Some(Tone::Good),
            _ => None,
        };
    }
    if let Some((_, end)) = cargo_test(line) {
        return Some(match end {
            "FAILED" => Tone::Bad,
            _ => Tone::Quiet,
        });
    }
    if let Some((passed, _)) = nextest(bare) {
        return Some(if passed { Tone::Quiet } else { Tone::Bad });
    }
    if let Some((end, _)) = go_test(bare) {
        return Some(match end {
            "FAIL" => Tone::Bad,
            _ => Tone::Quiet,
        });
    }
    let starts = |of: &[&str]| of.iter().any(|start| line.starts_with(start));
    let named = cargo_heading(line).or_else(|| pytest_heading(line));
    let failed = named.or_else(|| pytest_failure(line).or_else(|| other_failure(line)));
    // `E   ` is before what pytest says was wrong, and Go names the packages after the words.
    if failed.is_some() || starts(&["error:", "error[", "E   ", "FAIL    "]) {
        Some(Tone::Bad)
    } else if starts(&["warning:", "warning["]) {
        Some(Tone::Warning)
    } else if starts(&["ok  "]) {
        Some(Tone::Good)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(output: &str) -> Results {
        let mut results = Results::default();
        for (at, line) in output.lines().enumerate() {
            results.read(at, line);
        }
        results
    }

    fn tally(passed: usize, failed: usize, skipped: usize) -> Tally {
        Tally {
            passed,
            failed,
            skipped,
        }
    }

    /// The tests that failed in `output`, each with the line it leads to.
    fn failures(output: &str) -> Vec<(String, String)> {
        let lines: Vec<&str> = output.lines().collect();
        let of = |f: &Failure| (f.name.clone(), lines[f.line].trim().to_owned());
        read(output).failures().iter().map(of).collect()
    }

    fn one(name: &str, line: &str) -> (String, String) {
        (name.to_owned(), line.to_owned())
    }

    const CARGO: &str = "\
running 4 tests
test tests::a ... ok
test tests::b ... FAILED
test tests::c - should panic ... FAILED
test tests::d ... ignored, slow

failures:

---- tests::b stdout ----

thread 'tests::b' (7) panicked at src/lib.rs:3:9:
attempt to divide by zero

---- tests::c stdout ----
note: test did not panic as expected

failures:
    tests::b
    tests::c

test result: FAILED. 1 passed; 2 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s

running 1 test
test src/lib.rs - f (line 3) ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.2s
";

    #[test]
    fn cargos_tests_are_counted_as_they_end_then_by_what_each_run_says() {
        assert_eq!(read(CARGO).tally(), tally(2, 2, 1));
        assert_eq!(
            failures(CARGO),
            [
                one("tests::b", "---- tests::b stdout ----"),
                one("tests::c", "---- tests::c stdout ----"),
            ]
        );
        let half: String = CARGO.lines().take(4).map(|l| format!("{l}\n")).collect();
        assert_eq!(read(&half).tally(), tally(1, 2, 0));
        assert_eq!(
            failures(&half)[0],
            one("tests::b", "test tests::b ... FAILED")
        );
        // A quiet one names only those that failed.
        let quiet: Vec<&str> = CARGO.lines().filter(|l| !l.starts_with("test ")).collect();
        assert_eq!(read(&quiet.join("\n")).tally().failed, 2);
        // The same name in two crates is two tests.
        let twice = format!("{CARGO}{CARGO}");
        assert_eq!(read(&twice).failures().len(), 4);
        assert_eq!(read(&twice).tally(), tally(4, 4, 2));
    }

    #[test]
    fn what_other_runners_say_is_read_too() {
        let nextest = "\
        PASS [   0.004s] (1/3) sums tests::a
        FAIL [   0.005s] (2/3) sums tests::b
  stderr
    thread 'tests::b' panicked at src/lib.rs:3:9:
        SKIP [         ] (3/3) sums tests::c
     Summary [   0.008s] 2 tests run: 1 passed, 1 failed, 1 skipped
        FAIL [   0.005s] (2/3) sums tests::b
";
        assert_eq!(read(nextest).tally(), tally(1, 1, 1));
        let at = "FAIL [   0.005s] (2/3) sums tests::b";
        assert_eq!(failures(nextest), [one("sums tests::b", at)]);
        assert_eq!(read(nextest).failures()[0].line, 1);

        let go = "\
=== RUN   TestSum
--- PASS: TestSum (0.00s)
--- FAIL: TestMean (0.00s)
    --- PASS: TestMean/one (0.00s)
    --- FAIL: TestMean/none (0.00s)
        mean_test.go:9: got 1
--- SKIP: TestSlow (0.00s)
FAIL
FAIL    example.com/sums    0.002s
";
        assert_eq!(read(go).tally(), tally(1, 1, 1));
        let at = "--- FAIL: TestMean/none (0.00s)";
        assert_eq!(failures(go), [one("TestMean/none", at)]);

        let pytest = "\
tests/test_a.py .FF                                    [100%]
=================================== FAILURES ===================================
__________________________________ test_mean ___________________________________
E       assert 1 == 2
tests/test_a.py:5: AssertionError
_________________________________ TestB.test_x _________________________________
=========================== short test summary info ============================
FAILED tests/test_a.py::test_mean - assert 1 == 2
FAILED tests/test_a.py::TestB::test_x - assert 0
ERROR tests/test_b.py
==================== 2 failed, 1 passed, 1 skipped, 1 warning, 1 error in 0.12s ====================
";
        assert_eq!(read(pytest).tally(), tally(1, 3, 1));
        let found = failures(pytest);
        assert_eq!(found[0].0, "tests/test_a.py::test_mean");
        assert!(found[0].1.starts_with("____") && found[0].1.contains("test_mean"));
        assert!(found[1].1.contains("TestB.test_x"));
        assert_eq!(found[2], one("tests/test_b.py", "ERROR tests/test_b.py"));
        assert_eq!(read("3 passed in 0.01s").tally(), tally(3, 0, 0));

        let jest = "\
  \u{25cf} Console
  \u{25cf} sums \u{203a} means
    expect(received).toBe(expected)
  \u{25cf} sums \u{203a} means
Test Suites: 1 failed, 1 total
Tests:       1 failed, 1 skipped, 2 passed, 4 total
";
        assert_eq!(read(jest).tally(), tally(2, 1, 1));
        assert_eq!(read(jest).failures()[0].line, 1);
        assert_eq!(read(jest).failures().len(), 1);

        let vitest = "\
 FAIL  src/a.test.ts > sums > means
 Test Files  1 failed (1)
      Tests  1 failed | 2 passed (3)
";
        assert_eq!(read(vitest).tally(), tally(2, 1, 0));
        assert_eq!(failures(vitest)[0].0, "src/a.test.ts > sums > means");

        let node = "\
ok 1 - adds
not ok 2 - means
not ok 3 - later # TODO
# tests 3
# pass 1
# fail 1
# todo 1
";
        assert_eq!(read(node).tally(), tally(1, 1, 1));
        assert_eq!(failures(node), [one("means", "not ok 2 - means")]);
        assert_eq!(
            read("  10 passing (5ms)\n  1 failing\n").tally(),
            tally(10, 1, 0)
        );

        let mix = "  1) test means (SumsTest)\n     test/sums_test.exs:5\n3 tests, 1 failure\n";
        assert_eq!(read(mix).tally(), tally(2, 1, 0));
        assert_eq!(failures(mix)[0].0, "means (SumsTest)");
        let rspec = "3 examples, 1 failure, 1 pending\nrspec ./spec/a_spec.rb:4 # Sums means\n";
        assert_eq!(read(rspec).tally(), tally(1, 1, 1));
        assert_eq!(failures(rspec)[0].0, "Sums means");
    }

    #[test]
    fn go_names_packages_and_no_number() {
        for tab in ["\t", "    "] {
            let ran = |line: &str| {
                let results = read(&line.replace('\t', tab));
                (results.any_passed(), results.none_ran())
            };
            assert_eq!(ran("ok  \texample.com/a\t0.01s"), (true, false));
            assert_eq!(ran("ok  \texample.com/a\t(cached)"), (true, false));
            let without = "?   \texample.com/b\t[no test files]";
            assert_eq!(ran(without), (false, true));
            assert_eq!(
                ran("ok  \texample.com/a\t0.01s [no tests to run]"),
                (false, true)
            );
            let both = format!("{without}\nok  \texample.com/a\t0.01s");
            assert_eq!(ran(&both), (true, false));
        }
        assert!(!read("ok 1 - adds").any_passed());
    }

    #[test]
    fn a_run_without_a_test_says_so() {
        let of = |passed: usize, ignored: usize| {
            format!(
                "test result: ok. {passed} passed; 0 failed; {ignored} ignored; 0 measured; \
                 9 filtered out; finished in 0.00s\n"
            )
        };
        assert!(read(&of(0, 0)).none_ran());
        assert!(read(&of(0, 2)).none_ran(), "all are skipped");
        assert!(!read(&(of(0, 0) + &of(1, 0))).none_ran());
        assert!(!read(CARGO).none_ran());
        assert!(!read("building\n").none_ran(), "it does not say");
        assert!(read("# tests 0\n# pass 0\n# fail 0\n").none_ran());
    }

    #[test]
    fn rusts_tests_are_known_by_name() {
        let named = |output: &str| -> Vec<(String, bool)> {
            read(output).named().clone().into_iter().collect()
        };
        let said = |name: &str, passed: bool| (name.to_owned(), passed);
        let cargo = [
            said("src/lib.rs - f (line 3)", true),
            said("tests::a", true),
            said("tests::b", false),
            said("tests::c", false),
        ];
        assert_eq!(named(CARGO), cargo);
        let nextest = "\
        PASS [   0.004s] (1/2) sums tests::a
        FAIL [   0.005s] (2/2) sums::it b
";
        assert_eq!(named(nextest), [said("b", false), said("tests::a", true)]);
        // Of two crates that both have it, it failed in one.
        let twice = "test a ... ok\ntest a ... FAILED\ntest a ... ok\n";
        assert_eq!(named(twice), [said("a", false)]);
    }

    #[test]
    fn what_a_test_prints_is_not_counted() {
        for line in [
            "test the water ... it is cold",
            "Tests are run by hand",
            "12 passing cars",
            "passed in 3s",
            "2 cats, 1 dog in 3s",
            "# a heading",
            "# pass the salt",
            "",
            "--- a/src/lib.rs",
            "____",
            "FAILED to connect",
            "  1) first",
            "h\u{e9}llo ... ok",
        ] {
            let results = read(line);
            assert_eq!(results.tally(), Tally::default(), "{line}");
            assert_eq!(results.failures(), [], "{line}");
        }
    }

    #[test]
    fn the_failed_tests_run_again_by_the_same_command() {
        let cargo = read(CARGO);
        let exact = "--exact tests::b tests::c";
        for (command, expected) in [
            ("cargo test", format!("cargo test -- {exact}")),
            (
                "cargo +nightly test -p sums -- --nocapture",
                format!("cargo +nightly test -p sums -- --nocapture {exact}"),
            ),
            ("pytest -q", "pytest -q --last-failed".to_owned()),
            ("python -m pytest --lf", "python -m pytest --lf".to_owned()),
            ("mix test", "mix test --failed".to_owned()),
        ] {
            assert_eq!(cargo.again(command), Some(expected), "{command}");
        }
        for command in [
            "cargo test && echo done",
            "cargo test 'a|b' | wc",
            "cargo test 'a",
            "npm test",
            "cargo build",
            "make",
        ] {
            assert_eq!(cargo.again(command), None, "{command}");
        }
        assert_eq!(read("test a ... ok").again("cargo test"), None);
        // A test in documentation cannot be asked for by its name.
        let doc = read("test src/lib.rs - f (line 3) ... FAILED");
        assert_eq!(doc.again("cargo test"), None);

        let next = read("  FAIL [   0.1s] sums tests::b\n  FAIL [   0.1s] sums tests::c\n");
        let set = "-E 'test(=tests::b) | test(=tests::c)'";
        for (command, expected) in [
            ("cargo nextest run", format!("cargo nextest run {set}")),
            (
                "cargo nextest run --lib -- tests::",
                format!("cargo nextest run --lib {set} -- tests::"),
            ),
            // The command of the last time, or one with a set of its own.
            (
                "cargo nextest run -E 'test(=tests::a) | test(=tests::b)' --lib",
                format!("cargo nextest run --lib {set}"),
            ),
            (
                "cargo nextest run --filterset='not test(slow)'",
                format!("cargo nextest run {set}"),
            ),
        ] {
            assert_eq!(next.again(command), Some(expected), "{command}");
        }
        let go =
            read("--- FAIL: TestA (0s)\n    --- FAIL: TestA/x (0s)\n    --- FAIL: TestA/y (0s)");
        let expected = "go test ./... -run '^(TestA)$'";
        assert_eq!(go.again("go test ./...").as_deref(), Some(expected));
        // The last pattern given is the one that counts.
        let before = "go test ./... -run '^(TestA|TestB)$'";
        let expected = format!("{before} -run '^(TestA)$'");
        assert_eq!(go.again(before), Some(expected));
        assert_eq!(quoted("it's"), r"'it'\''s'");
    }

    #[test]
    fn lines_are_colored_by_what_they_say() {
        for (line, expected) in [
            ("test a ... ok", Some(Tone::Quiet)),
            ("test a ... FAILED", Some(Tone::Bad)),
            ("test a ... ignored", Some(Tone::Quiet)),
            ("---- a stdout ----", Some(Tone::Bad)),
            ("test result: ok. 1 passed; 0 failed", Some(Tone::Good)),
            ("test result: FAILED. 1 passed; 1 failed", Some(Tone::Bad)),
            ("error[E0308]: mismatched types", Some(Tone::Bad)),
            ("warning: unused variable", Some(Tone::Warning)),
            ("E       assert 1 == 2", Some(Tone::Bad)),
            ("FAIL    example.com/sums    0.002s", Some(Tone::Bad)),
            ("ok      example.com/sums    0.002s", Some(Tone::Good)),
            ("=== 2 passed in 0.1s ===", Some(Tone::Good)),
            ("=== 1 failed, 2 passed in 0.1s ===", Some(Tone::Bad)),
            ("PASS [   0.1s] sums a", Some(Tone::Quiet)),
            ("--- FAIL: TestA (0s)", Some(Tone::Bad)),
            ("# fail 0", None),
            ("Compiling sums v0.1.0", None),
            ("errors are expected", None),
        ] {
            assert_eq!(tone(line), expected, "{line}");
        }
    }
}
