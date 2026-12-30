//! Running a repository's tests (REVIEW-12): a command in the user's shell, its output line by
//! line, and the places in the repository's files the output names.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::git::UntilEnded;
use crate::settings::Tests;

/// The most lines kept of a run's output, the last ones: failures are named at the end.
const MOST_LINES: usize = 100_000;
/// How many are dropped at a time once there are more.
const DROPPED: usize = 10_000;
/// The most of a line that is kept, in bytes.
const MOST_LINE: usize = 4_000;

/// The command that tests the repository named one of `names` (its name on GitHub, its
/// directory's) with its files at `root`: the settings' for it, else theirs for any, else the
/// usual one for the files there.
pub fn command(settings: &Tests, names: &[String], root: &Path) -> Option<String> {
    let own = names.iter().find_map(|name| {
        let mut set = settings.repositories.iter();
        set.find(|(of, _)| of.eq_ignore_ascii_case(name))
            .map(|(_, command)| command)
    });
    own.or(Some(&settings.command))
        .map(|command| command.trim())
        .filter(|command| !command.is_empty())
        .map(str::to_owned)
        .or_else(|| usual(root).map(str::to_owned))
}

/// What usually runs the tests of the project at `root`, by its files.
fn usual(root: &Path) -> Option<&'static str> {
    [
        ("Cargo.toml", "cargo test"),
        ("go.mod", "go test ./..."),
        ("package.json", "npm test"),
        ("pyproject.toml", "pytest"),
        ("pytest.ini", "pytest"),
        ("mix.exs", "mix test"),
        ("Gemfile", "bundle exec rake test"),
        ("pom.xml", "mvn test"),
        ("gradlew", "./gradlew test"),
    ]
    .into_iter()
    .find_map(|(file, command)| root.join(file).is_file().then_some(command))
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Passed,
    /// Its exit status, none when a signal ended it.
    Failed(Option<i32>),
    Stopped,
}

/// A command running, or one that ended.
#[derive(Clone)]
pub struct Run(Arc<Inner>);

struct Inner {
    output: Mutex<Output>,
    stopped: AtomicBool,
    pid: u32,
}

#[derive(Default)]
struct Output {
    lines: Vec<String>,
    /// How many lines before them were dropped.
    dropped: usize,
    end: Option<End>,
}

impl Run {
    /// Runs `command` in `dir` by the user's login shell, which has their `PATH`.
    pub fn start(command: &str, dir: &Path) -> Result<Run, String> {
        let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty());
        let shell = shell.unwrap_or_else(|| "sh".into());
        let failed = |e: std::io::Error| format!("{}: {e}", shell.to_string_lossy());
        // One pipe for both, so their lines are in the order they were written.
        let (output, out) = std::io::pipe().map_err(failed)?;
        let err = out.try_clone().map_err(failed)?;
        #[cfg(unix)]
        let options = crate::shell_env::login_options(&shell);
        #[cfg(not(unix))]
        let options = ["-l", "-c"];
        let mut shell_command = Command::new(&shell);
        if waits_for_keys(command, dir) && std::env::var_os("CI").is_none() {
            shell_command.env("CI", "true");
        }
        shell_command
            .args(options)
            .arg(command)
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err);
        // Its own group, for `stop` to end what it started too.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut shell_command, 0);
        let mut child = shell_command.spawn().map_err(failed)?;
        // Its ends of the pipe: the output ends when the processes' do.
        drop(shell_command);
        let run = Run(Arc::new(Inner {
            output: Mutex::default(),
            stopped: AtomicBool::new(false),
            pid: child.id(),
        }));
        let ended = Arc::<AtomicBool>::default();
        #[cfg(unix)]
        {
            let (run, ended) = (run.clone(), ended.clone());
            (std::thread::Builder::new().name("test-run-wait".into()))
                .spawn(move || run.wait_for_end(&ended))
                .map_err(failed)?;
        }
        let reading = run.clone();
        let read = move || {
            let mut output = UntilEnded::new(output, ended);
            reading.read(&mut output);
            let status = child.wait();
            let end = match status {
                _ if reading.0.stopped.load(Ordering::Relaxed) => End::Stopped,
                Ok(status) if status.success() => End::Passed,
                Ok(status) => End::Failed(status.code()),
                Err(_) => End::Failed(None),
            };
            reading.output().end = Some(end);
            output.drain();
        };
        (std::thread::Builder::new().name("test-run".into()))
            .spawn(read)
            .map_err(failed)?;
        Ok(run)
    }

    fn read(&self, output: impl Read) {
        let mut output = BufReader::new(output);
        let mut line = Vec::new();
        while output.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            let text = plain(&String::from_utf8_lossy(&line));
            line.clear();
            let mut output = self.output();
            output.lines.push(text);
            if output.lines.len() > MOST_LINES {
                output.lines.drain(..DROPPED);
                output.dropped += DROPPED;
            }
        }
    }

    fn output(&self) -> MutexGuard<'_, Output> {
        self.0.output.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The lines written after the first `seen`, and the number of the first of them: more than
    /// `seen` when some were dropped since.
    pub fn lines(&self, seen: usize) -> (usize, Vec<String>) {
        let output = self.output();
        let from = seen.max(output.dropped);
        let lines = output.lines.get(from - output.dropped..);
        (from, lines.unwrap_or_default().to_vec())
    }

    /// How it ended, once it did and all it wrote is read; when stopped, once what it started
    /// ended too. What it leaves running in the background goes on.
    pub fn end(&self) -> Option<End> {
        self.output().end.clone()
    }

    /// Ends the command and what it started: asks it to end, and the second time makes it.
    pub fn stop(&self) {
        if self.end().is_some() {
            return;
        }
        #[cfg_attr(not(unix), allow(unused_variables))]
        let asked = self.0.stopped.swap(true, Ordering::Relaxed);
        let pid = self.0.pid;
        #[cfg(unix)]
        let mut kill = Command::new("kill");
        #[cfg(unix)]
        kill.args([if asked { "-KILL" } else { "-TERM" }, "--"]);
        #[cfg(unix)]
        kill.arg(format!("-{pid}"));
        #[cfg(not(unix))]
        let mut kill = Command::new("taskkill");
        #[cfg(not(unix))]
        kill.args(["/T", "/F", "/PID", &pid.to_string()]);
        let _ = kill
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    /// Waits for the command itself to end, then has its output read no further than what it wrote:
    /// a server it started has that open for as long as it runs. When it was stopped, what it
    /// started is asked to end once more, and waited for: macOS does not signal a group at once,
    /// so a process started meanwhile is left out.
    #[cfg(unix)]
    fn wait_for_end(&self, ended: &AtomicBool) {
        use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
        let Some(command) = i32::try_from(self.0.pid).ok().and_then(Pid::from_raw) else {
            return;
        };
        // Left to be waited for by the thread that reads: until then no other process has its id.
        let look = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
        let there = loop {
            match waitid(WaitId::Pid(command), look) {
                Err(rustix::io::Errno::INTR) => {}
                waited => break waited.is_ok(),
            }
        };
        if !self.0.stopped.load(Ordering::Relaxed) {
            ended.store(true, Ordering::Release);
        } else if there {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let _ = kill_process_group(command, Signal::TERM);
        }
    }
}

/// Whether `command`, run in `dir`, tests an app made with create-react-app, whose tests are run
/// again at each change of a file until a key is pressed, unless `CI` is set.
fn waits_for_keys(command: &str, dir: &Path) -> bool {
    let script = || {
        let package = std::fs::read_to_string(dir.join("package.json")).ok()?;
        let package: serde_json::Value = serde_json::from_str(&package).ok()?;
        Some(package["scripts"]["test"].as_str()?.to_owned())
    };
    [Some(command.to_owned()), script()]
        .iter()
        .flatten()
        .any(|command| command.contains("react-scripts"))
}

/// `line` as a terminal would leave it, without colors: of parts that each take the last one's
/// place (a progress bar's), the last one.
fn plain(line: &str) -> String {
    let line = line.trim_end_matches(['\n', '\r']);
    let line = line.rsplit('\r').find(|part| !part.is_empty());
    let mut plain = crate::github::without_escapes(line.unwrap_or_default());
    if plain.len() > MOST_LINE {
        plain.truncate(plain.floor_char_boundary(MOST_LINE));
        plain.push_str("...");
    }
    // A tab has no width where the output is drawn.
    plain.replace('\t', "    ")
}

/// The first of `named` (the lines of `lines` that name a place, in order) that is about a
/// failure: it says so, or one of the two lines before it does (rustc names the place under the
/// error).
pub fn first_failure(lines: &[String], named: &[usize]) -> Option<usize> {
    let fails = |line: &String| {
        let line = line.to_lowercase();
        ["error", "panicked", "fail", "assert"]
            .iter()
            .any(|word| line.contains(word))
    };
    (named.iter().copied()).find(|at| lines[at.saturating_sub(2)..=*at].iter().any(fails))
}

/// A place in a file that a line of output names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// Where the line names it, in bytes.
    pub at: Range<usize>,
    /// From the repository's root.
    pub path: PathBuf,
    /// From 0.
    pub line: usize,
    pub column: usize,
}

/// The files of a repository, by name, to find those that output names.
#[derive(Debug, Default)]
pub struct Files {
    root: PathBuf,
    by_name: HashMap<String, Vec<PathBuf>>,
}

impl Files {
    /// `files`, from the root of the directory at `root` the output is written in.
    pub fn new(root: &Path, files: Vec<PathBuf>) -> Files {
        let mut by_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for file in files {
            if let Some(name) = file.file_name() {
                let name = name.to_string_lossy().into_owned();
                by_name.entry(name).or_default().push(file);
            }
        }
        Files {
            root: root.to_owned(),
            by_name,
        }
    }

    /// The file `named` in output: from the root or by its full path, else the only one whose
    /// path ends so (Go names a test's file by its name, and a package's tools by its path in
    /// the package).
    fn find(&self, named: &str) -> Option<&PathBuf> {
        let named = Path::new(named);
        let named = named.strip_prefix(&self.root).unwrap_or(named);
        if named.is_absolute() {
            return None;
        }
        let named: PathBuf = (named.components())
            .filter(|c| !matches!(c, Component::CurDir))
            .collect();
        let of_name = self.by_name.get(&*named.file_name()?.to_string_lossy())?;
        if let Some(file) = of_name.iter().find(|file| **file == named) {
            return Some(file);
        }
        let mut ending = of_name.iter().filter(|file| file.ends_with(&named));
        ending.next().filter(|_| ending.next().is_none())
    }

    /// The places of the repository's files that `line` names, in order: `path:12`,
    /// `path:12:5`, `path(12,5)`, and Python's `File "path", line 12`.
    pub fn places(&self, line: &str) -> Vec<Place> {
        let mut places = Vec::new();
        let mut from = 0;
        while let Some((name, end)) = next_name(line, from) {
            from = end;
            let rest = &line[end..];
            let Some((length, at, column)) = numbers(rest) else {
                continue;
            };
            let Some(path) = self.find(&line[name.clone()]) else {
                continue;
            };
            from = end + length;
            places.push(Place {
                at: name.start..from,
                path: path.clone(),
                line: at.saturating_sub(1),
                column: column.saturating_sub(1),
            });
        }
        places
    }
}

/// The next run of characters of a path with a `.` in `line` from byte `from` on, and where it
/// ends.
fn next_name(line: &str, from: usize) -> Option<(Range<usize>, usize)> {
    let in_path = |c: char| c.is_alphanumeric() || "/\\._-+@$[]".contains(c);
    let mut from = from;
    loop {
        let start = from + line[from..].find(in_path)?;
        let end = line[start..]
            .find(|c| !in_path(c))
            .map_or(line.len(), |n| start + n);
        // Not a bracket around it: `[a.rs:1]`.
        let name = start + line[start..end].len() - line[start..end].trim_start_matches('[').len();
        if name < end && line[name..end].contains('.') {
            return Some((name..end, end));
        }
        from = end;
    }
}

/// The line and column that `rest`, what follows a path, starts with, and their length.
fn numbers(rest: &str) -> Option<(usize, usize, usize)> {
    let number = |from: usize| -> Option<(usize, usize)> {
        let digits = rest.get(from..)?;
        let length = (digits.find(|c: char| !c.is_ascii_digit())).unwrap_or(digits.len());
        let n = digits[..length].parse().ok().filter(|n| *n > 0)?;
        Some((n, from + length))
    };
    let (open, between) = match rest.chars().next()? {
        ':' => (1, ':'),
        '(' => (1, ','),
        '"' => ("\", line ".len(), '\0'),
        _ => return None,
    };
    if between == '\0' && !rest.starts_with("\", line ") {
        return None;
    }
    let (line, end) = number(open)?;
    match rest[end..].starts_with(between).then(|| number(end + 1)) {
        Some(Some((column, end))) => Some((end, line, column)),
        _ => Some((end, line, 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::time::{Duration, Instant};

    fn files() -> Files {
        let files = [
            "src/a.rs",
            "src/b.rs",
            "tests/a.rs",
            "pkg/x_test.go",
            "app/[id]/p.ts",
        ];
        Files::new(Path::new("/r"), files.map(PathBuf::from).to_vec())
    }

    #[test]
    fn output_names_places_in_the_repositorys_files() {
        let files = files();
        let found = |line: &str| -> Vec<(String, String, usize, usize)> {
            let place = |p: Place| {
                let path = p.path.to_string_lossy().into_owned();
                (line[p.at].to_owned(), path, p.line, p.column)
            };
            files.places(line).into_iter().map(place).collect()
        };
        let one = |text: &str, path: &str, line, column| {
            vec![(text.to_owned(), path.to_owned(), line, column)]
        };
        for (line, expected) in [
            (
                "thread 't' (12) panicked at src/a.rs:12:5:",
                one("src/a.rs:12:5", "src/a.rs", 11, 4),
            ),
            (
                "  --> ./src/b.rs:3:1",
                one("./src/b.rs:3:1", "src/b.rs", 2, 0),
            ),
            (
                "at f (/r/tests/a.rs:7)",
                one("/r/tests/a.rs:7", "tests/a.rs", 6, 0),
            ),
            (
                "    x_test.go:9: wrong",
                one("x_test.go:9", "pkg/x_test.go", 8, 0),
            ),
            ("[b.rs:4]", one("b.rs:4", "src/b.rs", 3, 0)),
            (
                "app/[id]/p.ts(5,3): error",
                one("app/[id]/p.ts(5,3", "app/[id]/p.ts", 4, 2),
            ),
            (
                r#"  File "/r/src/a.rs", line 8, in f"#,
                one(r#"/r/src/a.rs", line 8"#, "src/a.rs", 7, 0),
            ),
        ] {
            assert_eq!(found(line), expected, "{line}");
        }
        for line in [
            "a.rs:1 is one of two",
            "src/none.rs:1",
            "/other/src/b.rs:1",
            "src/b.rs",
            "src/b.rs:0",
            "src/b.rs:x",
            r#"src/b.rs", or"#,
            "1.5:20",
            "",
            "h\u{e9}.rs:1 \u{1f600}:2",
        ] {
            assert_eq!(found(line), [], "{line}");
        }
        assert_eq!(found("src/a.rs:1 and src/b.rs:2").len(), 2);
    }

    #[test]
    fn the_first_failure_is_past_the_warnings() {
        let lines = [
            "warning: unused",
            " --> src/a.rs:1:1",
            "",
            "error[E0308]: mismatched types",
            " --> src/b.rs:2:1",
            "test t ... FAILED",
        ]
        .map(str::to_owned);
        assert_eq!(first_failure(&lines, &[1, 4]), Some(4));
        assert_eq!(first_failure(&lines, &[1]), None);
        assert_eq!(first_failure(&lines, &[]), None);
    }

    #[test]
    fn the_command_is_the_repositorys_then_any_then_by_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let names = ["o/n".to_owned(), "n".into()];
        let mut settings = Tests::default();
        assert_eq!(command(&settings, &names, dir.path()), None);
        std::fs::write(dir.path().join("package.json"), "{}").unwrap();
        let found = command(&settings, &names, dir.path());
        assert_eq!(found.as_deref(), Some("npm test"));
        std::fs::write(dir.path().join("Cargo.toml"), "").unwrap();
        let found = command(&settings, &names, dir.path());
        assert_eq!(found.as_deref(), Some("cargo test"));
        settings.command = "make test".into();
        let found = command(&settings, &names, dir.path());
        assert_eq!(found.as_deref(), Some("make test"));
        settings.repositories.insert("O/N".into(), "just t".into());
        let found = command(&settings, &names, dir.path());
        assert_eq!(found.as_deref(), Some("just t"));
    }

    #[test]
    fn lines_are_kept_as_a_terminal_leaves_them() {
        assert_eq!(plain("\u{1b}[31mred\u{1b}[0m\tx\r\n"), "red    x");
        assert_eq!(plain("1%\r50%\r100%\r\n"), "100%");
        assert_eq!(plain("\n"), "");
        assert_eq!(plain(&"\u{e9}".repeat(3000)).len(), MOST_LINE + 3);
    }

    #[cfg(unix)]
    fn start(command: &str) -> (tempfile::TempDir, Run) {
        let dir = tempfile::tempdir().unwrap();
        let run = Run::start(command, dir.path()).unwrap();
        (dir, run)
    }

    #[cfg(unix)]
    fn end(run: &Run) -> End {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(end) = run.end() {
                return end;
            }
            assert!(Instant::now() < deadline, "the run did not end");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_run_gives_its_output_and_how_it_ended() {
        let (_dir, run) = start("echo one; echo two >&2; printf three; exit 3");
        assert_eq!(end(&run), End::Failed(Some(3)));
        // A login shell may write of its own first.
        let (first, lines) = run.lines(0);
        assert_eq!(first, 0);
        assert!(lines.ends_with(&["one".into(), "two".into(), "three".into()]));
        assert_eq!(run.lines(lines.len() - 1).1, ["three"]);
        assert_eq!(run.lines(lines.len()), (lines.len(), Vec::new()));

        let (_dir, run) = start("true");
        assert_eq!(end(&run), End::Passed);

        // Stopped, what it started ends too: else the output would not.
        let (_dir, run) = start("sleep 90 & sleep 90");
        assert_eq!(run.end(), None);
        run.stop();
        assert_eq!(end(&run), End::Stopped);

        // So does one that was missed: this takes the first signal, and ends at the next, which
        // comes after the command ended. That waits for the first to be taken, however long.
        let (_dir, run) = start(concat!(
            "trap 'until [ -e taken ]; do sleep 0.01; done; exit' TERM; ",
            r#"sh -c "trap 'trap - TERM; : > taken' TERM; echo ready; while :; do sleep 0.1; done" "#,
            "& sleep 90",
        ));
        while !run.lines(0).1.contains(&"ready".to_owned()) {
            std::thread::sleep(Duration::from_millis(10));
        }
        run.stop();
        assert_eq!(end(&run), End::Stopped);

        // One that does not end when asked to does the second time.
        let (_dir, run) = start("trap '' TERM; echo ready; while :; do sleep 0.1; done");
        while !run.lines(0).1.contains(&"ready".to_owned()) {
            std::thread::sleep(Duration::from_millis(10));
        }
        run.stop();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(run.end(), None);
        run.stop();
        assert_eq!(end(&run), End::Stopped);
    }

    #[cfg(unix)]
    #[test]
    fn a_run_ends_with_its_command_not_with_what_that_left_running() {
        let (dir, run) = start("sleep 60 & echo $! > left; echo one; exit 3");
        let from = Instant::now();
        assert_eq!(end(&run), End::Failed(Some(3)));
        assert!(from.elapsed() < Duration::from_secs(30));
        assert_eq!(run.lines(0).1.last().map(String::as_str), Some("one"));
        // It goes on, as in a terminal.
        let left = std::fs::read_to_string(dir.path().join("left")).unwrap();
        let kill = Command::new("kill").arg(left.trim()).status().unwrap();
        assert!(kill.success(), "it was ended");
    }

    #[test]
    fn a_create_react_app_is_told_not_to_wait_for_keys() {
        let dir = tempfile::tempdir().unwrap();
        let waits = |command: &str| waits_for_keys(command, dir.path());
        assert!(!waits("npm test"));
        assert!(waits("npx react-scripts test"));
        let package = |test: &str| {
            let package = format!(r#"{{"scripts": {{"test": "{test}"}}}}"#);
            std::fs::write(dir.path().join("package.json"), package).unwrap();
        };
        package("jest");
        assert!(!waits("npm test"));
        package("react-scripts test --env=jsdom");
        assert!(waits("npm test"));
    }

    #[cfg(unix)]
    #[test]
    fn the_first_lines_of_a_long_output_are_dropped() {
        let (_dir, run) = start("seq 1 100001");
        assert_eq!(end(&run), End::Passed);
        let (first, lines) = run.lines(5);
        assert_eq!(first, DROPPED);
        assert_eq!(lines.last().map(String::as_str), Some("100001"));
    }
}
