//! The command that runs the test a line of a file is in, or else that file's tests (REVIEW-16).

use std::path::{Path, PathBuf};

use crate::declarations::outline;
use crate::navigate::Symbol;
use crate::results::{Runner, quoted, runner, words};

pub mod outcomes;

/// How a file's tests are run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Rust,
    Go,
    Python,
    /// JavaScript and TypeScript, by Jest or Vitest.
    Script,
    Elixir,
    Ruby,
}

impl Kind {
    /// Of the file at `path`, by its name. Code of Python and Rust may have tests anywhere.
    fn of(path: &Path) -> Option<Kind> {
        let name = path.file_name()?.to_str()?;
        let has = |end: &str| name.ends_with(end);
        Some(match () {
            () if has(".rs") => Kind::Rust,
            () if has(".go") => Kind::Go,
            () if has(".py") => Kind::Python,
            () if has("_test.exs") => Kind::Elixir,
            () if has("_spec.rb") => Kind::Ruby,
            () if name.contains(".test.")
                || name.contains(".spec.")
                || path.iter().any(|part| part == "__tests__") =>
            {
                Kind::Script
            }
            () => return None,
        })
    }
}

/// Whether pytest looks for tests in a file so named.
fn is_pytests(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.starts_with("test_") || name.ends_with("_test.py")
}

/// Whether the file at `path` may have tests that can be run by themselves, by its name.
pub fn may_have(path: &Path) -> bool {
    Kind::of(path).is_some_and(|kind| kind != Kind::Python || is_pytests(path))
}

/// The lines (0-based) of `text`, the file at `path` of the repository at `root`, that name a
/// test that can be run by itself. `outline` is its declarations.
pub fn lines(root: &Path, path: &Path, text: &str, outline: &[Symbol]) -> Vec<usize> {
    let Some(kind) = Kind::of(path) else {
        return Vec::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let declared = |is: &dyn Fn(&Symbol) -> bool| {
        let tests = outline.iter().filter(|symbol| is(symbol));
        tests.map(|symbol| symbol.line).collect()
    };
    let starting = |starts: &[&str]| {
        let starts = |line: &str| {
            starts
                .iter()
                .any(|start| line.trim_start().starts_with(start))
        };
        let found = lines.iter().enumerate().filter(|(_, line)| starts(line));
        found.map(|(at, _)| at).collect()
    };
    match kind {
        Kind::Rust => declared(&|s| {
            s.kind == "fn" && rust_test(&lines[first_line(&lines, s.line)..s.line]).is_some()
        }),
        Kind::Go => declared(&|s| is_go_test(path, &lines, s)),
        Kind::Python if !is_pytests(path) => Vec::new(),
        Kind::Python => declared(&|s| s.kind == "def" && s.name.starts_with("test")),
        Kind::Elixir => starting(&["test \"", "property \""]),
        Kind::Ruby => starting(&["it \"", "it '", "specify \"", "specify '"]),
        Kind::Script if script_package(root, path).is_err() => Vec::new(),
        Kind::Script => {
            let is = |line: &str| titled(line.trim_start()).is_some_and(|(test, _)| test);
            let found = lines.iter().enumerate().filter(|(_, line)| is(line));
            found.map(|(at, _)| at).collect()
        }
    }
}

/// Whether `symbol` of the file at `path`, of these `lines`, is one that `go test -run` runs: not a
/// method, as those of a suite (testify) are, nor `TestMain`, nor an example that says no output.
fn is_go_test(path: &Path, lines: &[&str], symbol: &Symbol) -> bool {
    let after = |start: &str| symbol.name.strip_prefix(start);
    let named = |rest: &str| !rest.starts_with(char::is_lowercase);
    let method = |line: &&str| line.trim_start().starts_with("func (");
    let has_output = || {
        let within = symbol.line..(symbol.end + 1).min(lines.len());
        lines[within].iter().any(|line| {
            let said = line.trim_start().strip_prefix("//").unwrap_or_default();
            let said = said.trim_start().to_ascii_lowercase();
            said.starts_with("output:") || said.starts_with("unordered output:")
        })
    };
    symbol.depth == 0
        && path.to_string_lossy().ends_with("_test.go")
        && !lines.get(symbol.line).is_some_and(method)
        && symbol.name != "TestMain"
        && (after("Test").or(after("Fuzz")).is_some_and(named)
            || after("Example").is_some_and(named) && has_output())
}

/// The directory of the package that the JavaScript at `path` is of, from `root`, and what tests
/// it. An error when that is not Jest or Vitest.
fn script_package(root: &Path, path: &Path) -> Result<(PathBuf, String), String> {
    let package = nearest(root, path, "package.json")
        .ok_or_else(|| format!("{} is in no package", path.display()))?;
    let read = std::fs::read_to_string(root.join(&package).join("package.json"));
    let read: serde_json::Value =
        serde_json::from_str(&read.unwrap_or_default()).unwrap_or_default();
    let script = read["scripts"]["test"].as_str().unwrap_or_default();
    match ["jest", "vitest", "react-scripts test"]
        .iter()
        .any(|name| script.contains(name))
    {
        true => Ok((package, script.to_owned())),
        false => Err("only Jest's and Vitest's tests can be run one at a time".into()),
    }
}

/// The test a line is in, or the group of tests it is in, or a file's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Test {
    kind: Kind,
    /// The file, from the repository's root.
    path: PathBuf,
    /// 0-based.
    line: usize,
    /// The names it goes by in its file, outermost first: of modules, classes, or groups, then
    /// of the test. Without any it is the file.
    names: Vec<String>,
    /// Whether the last of `names` is a test's.
    one: bool,
    /// Whether that test runs as several, each with more to its name (`rstest`).
    cases: bool,
    /// Whether that test is one of Rust's that only runs when asked for (`#[ignore]`).
    ignored: bool,
}

impl Test {
    /// The test at `line` (0-based) of the file at `path`, which holds `text`. `None` for a file
    /// that has no tests detente can run by themselves.
    pub fn at(path: &Path, text: &str, line: usize) -> Option<Test> {
        let lines: Vec<&str> = text.lines().collect();
        Test::in_lines(path, &lines, &outline(path, text), line)
    }

    /// [`Self::at`], of a file of these `lines`, which declares `symbols`.
    fn in_lines(path: &Path, lines: &[&str], symbols: &[Symbol], line: usize) -> Option<Test> {
        let kind = Kind::of(path)?;
        let mut test = Test {
            kind,
            path: path.to_owned(),
            line,
            names: Vec::new(),
            one: false,
            cases: false,
            ignored: false,
        };
        // A test's own lines start with what is said of it: `#[test]`, a decorator.
        let around = || {
            let holds = |s: &&Symbol| (first_line(lines, s.line)..=s.end).contains(&line);
            symbols.iter().filter(holds).cloned()
        };
        match kind {
            Kind::Rust => {
                for symbol in around() {
                    let above = &lines[first_line(lines, symbol.line)..symbol.line];
                    match (symbol.kind, rust_test(above)) {
                        ("mod", _) => test.names.push(symbol.name),
                        ("fn", Some(cases)) if !test.one => {
                            test.names.push(symbol.name);
                            (test.one, test.cases) = (true, cases);
                            test.ignored = is_ignored(above);
                        }
                        _ => {}
                    }
                }
            }
            Kind::Go => {
                if let Some(found) = around().find(|s| is_go_test(path, lines, s)) {
                    (test.names, test.one) = (vec![found.name], true);
                }
            }
            Kind::Python => {
                for symbol in around() {
                    let is_test = symbol.kind == "def" && symbol.name.starts_with("test");
                    if !test.one && (symbol.kind == "class" || is_test) {
                        test.names.push(symbol.name);
                        test.one = is_test;
                    }
                }
                if !test.one && !is_pytests(path) {
                    return None;
                }
            }
            Kind::Script => (test.names, test.one) = script_names(lines, line),
            // By their line.
            Kind::Elixir | Kind::Ruby => {}
        }
        Some(test)
    }

    /// What it is called: `tests::sums`, `TestBox::test_open`, `src/a.rs`.
    pub fn label(&self) -> String {
        let path = self.path.display();
        match self.kind {
            Kind::Elixir | Kind::Ruby => format!("{path}:{}", self.line + 1),
            _ if self.names.is_empty() => path.to_string(),
            Kind::Script => self.names.join(" > "),
            _ => self.names.join("::"),
        }
    }

    /// The command that runs it where the repository's files are at `root`, made of `usual`,
    /// which runs all of its tests, where that is one that can be narrowed.
    pub fn command(&self, usual: Option<&str>, root: &Path) -> Result<String, String> {
        let is =
            |wanted: &[Runner]| usual.filter(|c| runner(c).is_some_and(|r| wanted.contains(&r)));
        Ok(match self.kind {
            Kind::Rust => {
                let usual = is(&[Runner::Cargo, Runner::Nextest]).unwrap_or("cargo test");
                self.cargo(usual, root)
            }
            Kind::Go => self.go(is(&[Runner::Go]).unwrap_or("go test"), root),
            Kind::Python => {
                let usual = is(&[Runner::Pytest]).unwrap_or("pytest");
                let names = self.names.iter().map(|name| format!("::{name}"));
                let which = format!("{}{}", shown(&self.path), names.collect::<String>());
                format!("{} {}", without_paths(usual, root), quoted(&which))
            }
            Kind::Elixir | Kind::Ruby => {
                let usual = match self.kind {
                    Kind::Elixir => is(&[Runner::Mix]).unwrap_or("mix test"),
                    _ => is(&[Runner::Rspec]).unwrap_or("bundle exec rspec"),
                };
                let which = format!("{}:{}", shown(&self.path), self.line + 1);
                format!("{} {}", without_paths(usual, root), quoted(&which))
            }
            Kind::Script => self.script(root)?,
        })
    }

    fn cargo(&self, usual: &str, root: &Path) -> String {
        let nextest = runner(usual) == Some(Runner::Nextest);
        let (usual, mut rest) = match usual.split_once(" -- ") {
            Some((usual, rest)) => (usual, format!(" {rest}")),
            None => (usual.strip_suffix(" --").unwrap_or(usual), String::new()),
        };
        let mut command = without_choice(usual);
        // Both programs refuse to be told twice.
        let told = usual.contains("--run-ignored") || rest.contains("ignored");
        if self.ignored && !told {
            match nextest {
                true => command += " --run-ignored all",
                false => rest += " --include-ignored",
            }
        }
        let package = nearest(root, &self.path, "Cargo.toml").unwrap_or_default();
        if package != Path::new("") {
            let manifest = shown(&package.join("Cargo.toml"));
            command += &format!(" --manifest-path {}", quoted(&manifest));
        }
        let file = self.path.strip_prefix(&package).unwrap_or(&self.path);
        let place = RustPlace::of(file, &root.join(&package));
        for flag in &place.target {
            command += &format!(" {}", quoted(flag));
        }
        let known = place.modules.is_some();
        let mut name = place.modules.unwrap_or_default();
        name.extend(self.names.iter().cloned());
        let exact = known && self.one && !self.cases;
        let mut name = name.join("::");
        if name.is_empty() {
            return match rest.is_empty() {
                true => command,
                false => format!("{command} --{rest}"),
            };
        }
        if !self.one {
            name += "::";
        }
        match (nextest, exact) {
            (true, true) => {
                let only = quoted(&format!("test(={name})"));
                command += &format!(" -E {only}");
                match rest.is_empty() {
                    true => command,
                    false => format!("{command} --{rest}"),
                }
            }
            (true, false) => format!("{command} --{rest} {}", quoted(&name)),
            (false, true) => format!("{command} --{rest} --exact {}", quoted(&name)),
            (false, false) => format!("{command} --{rest} {}", quoted(&name)),
        }
    }

    fn go(&self, usual: &str, root: &Path) -> String {
        let mut kept: Vec<&str> = Vec::new();
        let mut words = words(usual).into_iter();
        while let Some(word) = words.next() {
            match word {
                "-run" | "--run" | "-C" => {
                    words.next();
                }
                // The packages: another is tested.
                _ if word.starts_with('.') || word.ends_with("...") => {}
                _ if word.starts_with("-run=") || word.starts_with("--run=") => {}
                _ => kept.push(word),
            }
        }
        let module = nearest(root, &self.path, "go.mod").unwrap_or_default();
        let dir = self.path.parent().unwrap_or(Path::new(""));
        let dir = dir.strip_prefix(&module).unwrap_or(dir);
        let mut command = kept.join(" ");
        if module != Path::new("") {
            let within = format!("go -C {} test", quoted(&shown(&module)));
            command = command.replacen("go test", &within, 1);
        }
        if let Some(name) = self.names.first() {
            command += &format!(" -run {}", quoted(&format!("^({name})$")));
        }
        let dir = match shown(dir) {
            dir if dir.is_empty() => ".".to_owned(),
            dir => format!("./{dir}"),
        };
        format!("{command} {}", quoted(&dir))
    }

    fn script(&self, root: &Path) -> Result<String, String> {
        let (package, script) = script_package(root, &self.path)?;
        let dir = root.join(&package);
        let has = |file: &str| dir.join(file).is_file() || root.join(file).is_file();
        // The program, how it is told of a directory, and what comes before a script's arguments.
        let (program, within, before) = match () {
            () if has("pnpm-lock.yaml") => ("pnpm", "--dir", ""),
            () if has("yarn.lock") => ("yarn", "--cwd", ""),
            () => ("npm", "--prefix", " --"),
        };
        let mut command = program.to_owned();
        if package != Path::new("") {
            command += &format!(" {within} {}", quoted(&shown(&package)));
        }
        let file = self.path.strip_prefix(&package).unwrap_or(&self.path);
        command += &format!(" test{before} {}", quoted(&shown(file)));
        // One made of values goes by what comes before the first of them.
        let name = self.names.join(" ");
        let name = name.split(['%', '$']).next().unwrap_or_default().trim_end();
        if !name.is_empty() {
            command += &format!(" -t {}", quoted(&regex::escape(name)));
        }
        // It waits for changes of the files otherwise, and never ends.
        if script.contains("react-scripts") {
            command += " --watchAll=false";
        }
        Ok(command)
    }
}

/// `path` as commands take it.
fn shown(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The first line of the declaration whose name is on the line `at`: that of the attributes,
/// decorators, and comments right above it.
fn first_line(lines: &[&str], at: usize) -> usize {
    let mut first = at.min(lines.len());
    while first > 0 {
        let above = lines[first - 1].trim();
        if ["#[", "//", "@"]
            .iter()
            .any(|start| above.starts_with(start))
        {
            first -= 1;
        } else if above.ends_with(")]") {
            // The end of an attribute of several lines.
            let start = lines[..first]
                .iter()
                .rposition(|l| l.trim_start().starts_with("#["));
            match start.filter(|start| lines[*start..first].iter().all(|l| !l.trim().is_empty())) {
                Some(start) => first = start,
                None => break,
            }
        } else {
            break;
        }
    }
    first
}

/// Whether what is `above` a function makes it a test, and then whether one that runs as several.
fn rust_test(above: &[&str]) -> Option<bool> {
    let attributes = above
        .iter()
        .filter_map(|line| line.trim().strip_prefix("#["));
    let last = attributes.map(|attribute| {
        let path = attribute
            .split(['(', ']', '=', ' '])
            .next()
            .unwrap_or_default();
        path.rsplit("::").next().unwrap_or_default()
    });
    let last: Vec<&str> = last.collect();
    let tests = last.iter().any(|name| name.contains("test"));
    let several = |name: &&str| name.contains("case") || (name.contains("test") && *name != "test");
    tests.then(|| last.iter().any(several))
}

/// Whether the attributes in what is `above` a test have it run only when asked for.
fn is_ignored(above: &[&str]) -> bool {
    above.iter().any(|line| {
        let Some(attribute) = line.trim().strip_prefix("#[") else {
            return false;
        };
        let mut words = attribute.split(|c: char| !c.is_alphanumeric() && c != '_');
        match words.next() {
            Some("cfg_attr") => words.any(|word| word == "ignore"),
            name => name == Some("ignore"),
        }
    })
}

/// The titles of the groups and the test of Jest's or Vitest's that `line` is in, outermost
/// first, and whether the last is a test's. They are told by their indentation.
fn script_names(lines: &[&str], line: usize) -> (Vec<String>, bool) {
    let mut names = Vec::new();
    let mut one = false;
    let mut within = usize::MAX;
    for text in lines.iter().take(line.saturating_add(1)).rev() {
        let start = text.trim_start();
        let indent = text.len() - start.len();
        if start.is_empty() || indent >= within {
            continue;
        }
        if let Some((test, title)) = titled(start) {
            one |= test && names.is_empty();
            names.push(title);
            within = indent;
        } else if within == usize::MAX || start.starts_with(['}', ')']) {
            // What the line is in is less indented than it.
            within = within.min(indent + usize::from(!start.starts_with(['}', ')'])));
        }
        if within == 0 {
            break;
        }
    }
    names.reverse();
    (names, one)
}

/// The title of the test or the group that `text` starts, and whether it is a test.
fn titled(text: &str) -> Option<(bool, String)> {
    let word = text.split(|c: char| !c.is_ascii_alphanumeric()).next()?;
    let test = match word {
        "test" | "it" => true,
        "describe" | "suite" => false,
        _ => return None,
    };
    // `test("..."`, `it.only('...'`, `` test.each([...])(`...` ``
    let from = text.find(['"', '\'', '`'])?;
    if !text[..from].ends_with('(') {
        return None;
    }
    let quote = text[from..].chars().next()?;
    let mut title = String::new();
    let mut chars = text[from + 1..].chars();
    loop {
        match chars.next()? {
            c if c == quote => return Some((test, title)),
            '\\' => title.push(chars.next()?),
            c => title.push(c),
        }
    }
}

/// The nearest directory over the file at `path`, both from `root`, that holds a file `named`.
fn nearest(root: &Path, path: &Path, named: &str) -> Option<PathBuf> {
    let mut over = path.ancestors().skip(1);
    over.find(|dir| root.join(dir).join(named).is_file())
        .map(Path::to_owned)
}

/// Where a file of a Rust package is.
struct RustPlace {
    /// What cargo builds that has its tests.
    target: Vec<String>,
    /// The modules it is, outermost first. `None` when that is not known.
    modules: Option<Vec<String>>,
}

impl RustPlace {
    /// Of the `file` of the package at `root`.
    fn of(file: &Path, root: &Path) -> RustPlace {
        let parts: Vec<String> = file
            .with_extension("")
            .iter()
            .map(|part| part.to_string_lossy().into_owned())
            .collect();
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let modules = |parts: &[&str]| {
            let parts = match parts.split_last() {
                Some((&("mod" | "main" | "lib"), over)) => over,
                _ => parts,
            };
            Some(parts.iter().map(|part| (*part).to_owned()).collect())
        };
        let is = |file: String| root.join(file).is_file();
        let one = |flag: &str, name: &str| vec![flag.to_owned(), name.to_owned()];
        match parts.as_slice() {
            ["src", "bin", name, rest @ ..] => RustPlace {
                target: one("--bin", name),
                modules: modules(rest),
            },
            ["src", rest @ ..] => {
                let (lib, main) = (is("src/lib.rs".into()), is("src/main.rs".into()));
                let target = [(lib, "--lib"), (main, "--bins")];
                let target = target.into_iter().filter(|(is, flag)| match rest {
                    ["lib"] => *flag == "--lib",
                    ["main"] => *flag == "--bins",
                    _ => *is,
                });
                RustPlace {
                    target: target.map(|(_, flag)| flag.to_owned()).collect(),
                    modules: modules(rest),
                }
            }
            [of @ ("tests" | "examples" | "benches"), name, rest @ ..]
                if rest.is_empty() || is(format!("{of}/{name}/main.rs")) =>
            {
                let flag = match *of {
                    "tests" => "--test",
                    "examples" => "--example",
                    _ => "--bench",
                };
                RustPlace {
                    target: one(flag, name),
                    modules: modules(rest),
                }
            }
            _ => RustPlace {
                target: Vec::new(),
                modules: None,
            },
        }
    }
}

/// `command`, which runs cargo, without what it says of the packages, targets, and tests to run.
fn without_choice(command: &str) -> String {
    /// What chooses, with a value.
    const NAMED: [&str; 12] = [
        "-p",
        "--package",
        "--exclude",
        "--manifest-path",
        "--bin",
        "--test",
        "--example",
        "--bench",
        "-E",
        "--filterset",
        "--filter-expr",
        "--partition",
    ];
    const ALL: [&str; 9] = [
        "--workspace",
        "--all",
        "--lib",
        "--bins",
        "--tests",
        "--examples",
        "--benches",
        "--all-targets",
        "--doc",
    ];
    /// What does not choose, with a value.
    const OTHER: [&str; 15] = [
        "--features",
        "-F",
        "--target",
        "--target-dir",
        "--profile",
        "--cargo-profile",
        "-j",
        "--jobs",
        "--build-jobs",
        "--color",
        "--config",
        "-Z",
        "--test-threads",
        "--retries",
        "--run-ignored",
    ];
    let words = words(command);
    let cargo = words.iter().position(|word| *word == "cargo");
    // `cargo`, its toolchain, `test`; `cargo nextest run`.
    let mut kept: Vec<&str> = Vec::new();
    let mut said = cargo.map_or(0, |at| at + 1);
    let named = |word: &&str| !word.starts_with('+');
    said += words[said..].iter().position(named).unwrap_or(0) + 1;
    if words.get(said - 1) == Some(&"nextest") {
        said += 1;
    }
    let (start, rest) = words.split_at(said.min(words.len()));
    kept.extend(start);
    let mut rest = rest.iter();
    while let Some(word) = rest.next() {
        let flag = word.split_once('=').map_or(*word, |(flag, _)| flag);
        if NAMED.contains(&flag) {
            if flag == *word {
                rest.next();
            }
        } else if OTHER.contains(word) {
            kept.push(word);
            kept.extend(rest.next());
        } else if word.starts_with('-') && !ALL.contains(word) {
            kept.push(word);
        }
    }
    kept.join(" ")
}

/// `command` without the files and directories at `root` that it gives the program to test.
fn without_paths(command: &str, root: &Path) -> String {
    let mut words = words(command);
    let program = |word: &&str| matches!(word.rsplit('/').next(), Some("pytest" | "rspec"));
    let after = match words.iter().position(program) {
        Some(at) => at + 1,
        // `mix test`
        None => words.iter().position(|word| *word == "test").unwrap_or(0) + 1,
    };
    let given = words.split_off(after.min(words.len()));
    // `test_a.py::test_open`, `a_test.exs:12`
    let file = |word: &str| word.split(':').next().unwrap_or(word).to_owned();
    let is_path = |word: &&str| !word.starts_with('-') && root.join(file(word)).exists();
    words.extend(given.into_iter().filter(|word| !is_path(word)));
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str, text: &str, line: usize) -> Option<Test> {
        Test::at(Path::new(path), text, line)
    }

    fn label(path: &str, text: &str, line: usize) -> Option<String> {
        at(path, text, line).map(|test| test.label())
    }

    /// A directory with `files`, empty but for those given with their text.
    fn root(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    const RUST: &str = "\
fn add() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper() {}

    /// Sums.
    #[test]
    #[should_panic(
        expected = \"x\",
    )]
    fn sums() {
        add();
    }

    #[tokio::test]
    async fn waits() {}

    #[rstest]
    #[case(1)]
    fn each(#[case] n: u8) {}

    mod inner {
        #[test]
        fn deep() {}
    }
}
";

    #[test]
    fn the_test_a_line_of_rust_is_in_is_told() {
        let label = |line| label("src/a.rs", RUST, line).unwrap();
        assert_eq!(label(0), "src/a.rs");
        // What is said of a test is its own: comments, and attributes of several lines.
        for line in 8..=15 {
            assert_eq!(label(line), "tests::sums", "{line}");
        }
        assert_eq!(label(6), "tests", "a function that is no test");
        assert_eq!(label(16), "tests");
        assert_eq!(label(17), "tests::waits");
        assert_eq!(label(26), "tests::inner::deep");
        assert_eq!(label(24), "tests::inner");
    }

    #[test]
    fn the_lines_that_name_tests_are_found() {
        let dir = root(&[
            ("package.json", r#"{"scripts": {"test": "vitest"}}"#),
            (
                "api/package.json",
                r#"{"scripts": {"test": "node --test"}}"#,
            ),
        ]);
        let of = |path: &str, text: &str| {
            let path = Path::new(path);
            lines(dir.path(), path, text, &outline(path, text))
        };
        assert_eq!(of("a.rs", RUST), [13, 18, 22, 26]);
        let go = "func TestA(t *testing.T) {}\nfunc add() {}\nfunc FuzzB(f *testing.F) {}\n";
        assert_eq!(of("a_test.go", go), [0, 2]);
        assert!(of("a.go", go).is_empty());
        // Those of Go that `-run` finds none of: a suite's methods, and what is only named so.
        let go = "\
func (s *Suite) TestOpen() {}
func TestMain(m *testing.M) {}
func Testable() {}
func TestSuite(t *testing.T) {}
func ExampleOpen() {
\tfmt.Println(1)
\t// Output: 1
}
func ExampleClose() {
\tfmt.Println(1)
}
";
        assert_eq!(of("a_test.go", go), [3, 4]);
        assert_eq!(label("a_test.go", go, 0).unwrap(), "a_test.go");
        let python =
            "class TestA:\n    def test_b(self):\n        pass\n\ndef test_c():\n    pass\n";
        assert_eq!(of("test_a.py", python), [1, 4]);
        assert!(of("a.py", python).is_empty());
        let script = "describe('a', () => {\n  it.each([1])('b', () => {});\n});\ntest(\"c\", f);\ntested('d');\n";
        assert_eq!(of("a.test.ts", script), [1, 3]);
        assert!(of("api/a.test.ts", script).is_empty(), "run by Node");
        assert_eq!(
            of("a_test.exs", "describe \"a\" do\n  test \"b\" do\n"),
            [1]
        );
        assert_eq!(of("a_spec.rb", "describe A do\n  it 'b' do\n  item\n"), [1]);
        assert!(of("README.md", "test \"a\"").is_empty());

        assert!(may_have(Path::new("src/a.rs")) && may_have(Path::new("test_a.py")));
        assert!(!may_have(Path::new("a.py")) && !may_have(Path::new("a.ts")));
    }

    #[test]
    fn a_test_of_rust_is_run_by_its_whole_name() {
        let dir = root(&[
            ("Cargo.toml", ""),
            ("src/lib.rs", ""),
            ("crates/b/Cargo.toml", ""),
            ("crates/b/src/lib.rs", ""),
            ("crates/b/src/main.rs", ""),
            ("crates/b/tests/all/main.rs", ""),
        ]);
        let run = |path: &str, line: usize, usual: &str| {
            let test = at(path, RUST, line).unwrap();
            test.command(Some(usual), dir.path()).unwrap()
        };
        let of = |path: &str, line: usize| run(path, line, "cargo test");
        assert_eq!(
            of("src/a.rs", 13),
            "cargo test --lib -- --exact a::tests::sums"
        );
        assert_eq!(
            of("src/lib.rs", 13),
            "cargo test --lib -- --exact tests::sums"
        );
        assert_eq!(
            of("src/a/mod.rs", 13),
            "cargo test --lib -- --exact a::tests::sums"
        );
        // One that runs as several, and a module, go by how their names start.
        assert_eq!(
            of("src/a/b.rs", 21),
            "cargo test --lib -- a::b::tests::each"
        );
        assert_eq!(of("src/a.rs", 6), "cargo test --lib -- a::tests::");
        assert_eq!(of("src/a.rs", 0), "cargo test --lib -- a::");
        assert_eq!(of("src/lib.rs", 0), "cargo test --lib");
        // The package and the target that have it, so no more is built.
        let b = "cargo test --manifest-path crates/b/Cargo.toml";
        for (file, target) in [
            ("src/c.rs", "--lib --bins -- --exact c::tests::sums"),
            ("src/main.rs", "--bins -- --exact tests::sums"),
            ("src/bin/tool.rs", "--bin tool -- --exact tests::sums"),
            ("tests/one.rs", "--test one -- --exact tests::sums"),
            ("tests/all/x.rs", "--test all -- --exact x::tests::sums"),
            ("tests/all/main.rs", "--test all -- --exact tests::sums"),
            ("examples/e.rs", "--example e -- --exact tests::sums"),
            ("benches/e.rs", "--bench e -- --exact tests::sums"),
            // In a file that is part of others, by the end of its name.
            ("tests/common/mod.rs", "-- tests::sums"),
        ] {
            assert_eq!(of(&format!("crates/b/{file}"), 13), format!("{b} {target}"));
        }
        // Of the usual command, what does not choose the tests is kept.
        for (usual, expected) in [
            (
                "RUSTFLAGS='-C debuginfo=0' cargo +nightly test -p x --features a,b --workspace \
                 --test=y sums --locked -j 2 -- --nocapture",
                "RUSTFLAGS='-C debuginfo=0' cargo +nightly test --features a,b --locked -j 2 \
                 --lib -- --nocapture --exact a::tests::sums",
            ),
            (
                "cargo nextest run --all",
                "cargo nextest run --lib -E 'test(=a::tests::sums)'",
            ),
            ("make test", "cargo test --lib -- --exact a::tests::sums"),
            (
                "cargo fmt && cargo test",
                "cargo test --lib -- --exact a::tests::sums",
            ),
        ] {
            assert_eq!(run("src/a.rs", 13, usual), expected, "{usual}");
        }
        assert_eq!(
            run("src/a.rs", 21, "cargo nextest run"),
            "cargo nextest run --lib -- a::tests::each"
        );
        let unknown = at("src/a.rs", RUST, 13).unwrap().command(None, dir.path());
        assert_eq!(
            unknown.unwrap(),
            "cargo test --lib -- --exact a::tests::sums"
        );
    }

    #[test]
    fn a_test_of_rust_that_is_ignored_is_run_when_asked_for() {
        let dir = root(&[("Cargo.toml", ""), ("src/lib.rs", "")]);
        let text = "\
#[test]
#[ignore = \"slow\"]
fn slow() {}

#[cfg_attr(windows, ignore)]
#[test]
fn elsewhere() {}

/// Not `#[ignore]`d.
#[test]
fn quick() {}
";
        let run = |line: usize, usual: &str| {
            let test = at("src/lib.rs", text, line).unwrap();
            test.command(Some(usual), dir.path()).unwrap()
        };
        for (line, usual, expected) in [
            (2, "cargo test", "--lib -- --include-ignored --exact slow"),
            (
                6,
                "cargo test",
                "--lib -- --include-ignored --exact elsewhere",
            ),
            (10, "cargo test", "--lib -- --exact quick"),
            (3, "cargo test", "--lib"),
            (
                2,
                "cargo test -- --nocapture --ignored",
                "--lib -- --nocapture --ignored --exact slow",
            ),
        ] {
            assert_eq!(run(line, usual), format!("cargo test {expected}"));
        }
        assert_eq!(
            run(2, "cargo nextest run"),
            "cargo nextest run --run-ignored all --lib -E 'test(=slow)'"
        );
        assert_eq!(
            run(2, "cargo nextest run --run-ignored only"),
            "cargo nextest run --run-ignored only --lib -E 'test(=slow)'"
        );
    }

    #[test]
    fn a_test_of_go_is_run_in_its_package() {
        let text =
            "package a\n\nfunc add() {}\n\n// Adds.\nfunc TestAdd(t *testing.T) {\n\tadd()\n}\n";
        let dir = root(&[("go.mod", ""), ("tool/go.mod", "")]);
        let run = |path: &str, line: usize, usual: Option<&str>| {
            at(path, text, line)
                .unwrap()
                .command(usual, dir.path())
                .unwrap()
        };
        assert_eq!(label("a/a_test.go", text, 4).unwrap(), "TestAdd");
        let usual = Some("go test -race -run Other ./...");
        assert_eq!(
            run("a/a_test.go", 6, usual),
            "go test -race -run '^(TestAdd)$' ./a"
        );
        assert_eq!(run("a_test.go", 6, None), "go test -run '^(TestAdd)$' .");
        assert_eq!(
            run("a/a.go", 6, usual),
            "go test -race ./a",
            "the package's, from its code"
        );
        assert_eq!(
            run("tool/x/a_test.go", 6, None),
            "go -C tool test -run '^(TestAdd)$' ./x"
        );
    }

    #[test]
    fn a_test_of_python_is_run_by_its_id() {
        let text = "import x\n\nclass TestBox:\n    @mark.slow\n    def test_open(self):\n        pass\n\n    def close(self):\n        pass\n\ndef test_all():\n    pass\n";
        let dir = root(&[("tests/test_a.py", text)]);
        let run = |line: usize, usual: &str| {
            let test = at("tests/test_a.py", text, line).unwrap();
            test.command(Some(usual), dir.path()).unwrap()
        };
        std::fs::create_dir(dir.path().join("test")).unwrap();
        let one = "tests/test_a.py::TestBox::test_open";
        assert_eq!(run(3, "pytest"), format!("pytest {one}"));
        assert_eq!(
            run(5, "uv run pytest -n 4 tests ./test"),
            format!("uv run pytest -n 4 {one}")
        );
        assert_eq!(run(7, "tox"), "pytest tests/test_a.py::TestBox");
        assert_eq!(run(10, "pytest"), "pytest tests/test_a.py::test_all");
        assert_eq!(run(0, "pytest"), "pytest tests/test_a.py");
        assert_eq!(label("a.py", "def add():\n    pass\n", 1), None);
        assert_eq!(
            label("a.py", "def test_add():\n    pass\n", 1).unwrap(),
            "test_add"
        );
    }

    #[test]
    fn a_test_of_a_script_is_run_by_its_titles() {
        let text = "\
import { add } from './add';

describe('add (all)', () => {
  const one = 1;

  it(\"adds 'two'\", () => {
    expect(add(one, 1)).toBe(2);
  });

  test.each([1, 2])('takes %i', (n) => {
    add(n);
  });
});

test('alone', () => {});
";
        let dir = root(&[
            ("package.json", r#"{"scripts": {"test": "vitest run"}}"#),
            ("web/package.json", r#"{"scripts": {"test": "jest"}}"#),
            ("web/yarn.lock", ""),
            (
                "api/package.json",
                r#"{"scripts": {"test": "node --test"}}"#,
            ),
        ]);
        let label = |line| label("src/add.test.ts", text, line).unwrap();
        assert_eq!(label(0), "src/add.test.ts");
        assert_eq!(label(3), "add (all)");
        assert_eq!(label(5), "add (all) > adds 'two'");
        assert_eq!(label(6), "add (all) > adds 'two'");
        assert_eq!(label(8), "add (all)", "past the test's end");
        assert_eq!(label(10), "add (all) > takes %i");
        assert_eq!(label(14), "alone");
        let run = |path: &str, line| at(path, text, line).unwrap().command(None, dir.path());
        assert_eq!(
            run("src/add.test.ts", 6).unwrap(),
            r"npm test -- src/add.test.ts -t 'add \(all\) adds '\''two'\'''"
        );
        assert_eq!(
            run("web/__tests__/add.js", 10).unwrap(),
            r"yarn --cwd web test __tests__/add.js -t 'add \(all\) takes'"
        );
        assert_eq!(
            run("src/add.test.ts", 0).unwrap(),
            "npm test -- src/add.test.ts"
        );
        assert!(run("api/add.spec.js", 6).unwrap_err().contains("Vitest"));
        let script = r#"{"scripts": {"test": "react-scripts test"}}"#;
        std::fs::write(dir.path().join("web/package.json"), script).unwrap();
        assert_eq!(
            run("web/__tests__/add.js", 0).unwrap(),
            "yarn --cwd web test __tests__/add.js --watchAll=false"
        );
        assert_eq!(at("src/add.ts", text, 6), None);
    }

    #[test]
    fn tests_of_elixir_and_ruby_are_run_by_their_line() {
        let dir = root(&[("test/a_test.exs", ""), ("spec/a_spec.rb", "")]);
        let run = |path: &str, usual: &str| {
            at(path, "", 4)
                .unwrap()
                .command(Some(usual), dir.path())
                .unwrap()
        };
        assert_eq!(
            run("test/a_test.exs", "mix test --trace test/a_test.exs:2"),
            "mix test --trace test/a_test.exs:5"
        );
        assert_eq!(
            run("spec/a_spec.rb", "bundle exec rake test"),
            "bundle exec rspec spec/a_spec.rb:5"
        );
        assert_eq!(
            run("spec/a_spec.rb", "bin/rspec spec"),
            "bin/rspec spec/a_spec.rb:5"
        );
        assert_eq!(
            label("test/a_test.exs", "", 4).unwrap(),
            "test/a_test.exs:5"
        );
        assert_eq!(label("README.md", "", 0), None);
    }
}
