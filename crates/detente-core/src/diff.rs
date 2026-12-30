//! Line diffs of a file between two versions (WORKSP-8), laid out as one unified text: every
//! line of both versions in order, removed lines before the lines that replace them.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use std::collections::HashSet;

use similar::{Algorithm, DiffOp, capture_diff_slices};

use crate::git::{Error, Repo};

/// How a file changed between two revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Added,
    Modified,
    Deleted,
    /// Moved from another path, with or without changes.
    Renamed,
}

/// A file that changed between two revisions, relative to the repository root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub path: PathBuf,
    /// The path a renamed file had in the old revision.
    pub from: Option<PathBuf>,
    pub status: Status,
    /// Lines added and removed; 0 for a binary file.
    pub additions: usize,
    pub deletions: usize,
    /// Whether git finds the file binary, on either side.
    pub binary: bool,
    /// Whether it is text that its `diff` attribute (`-diff`, `binary`) keeps out of diffs.
    pub left_out: bool,
    /// Whether the file is generated, vendored, or a lock file (REVIEW-3): by the work tree's
    /// `linguist-generated` or `linguist-vendored` attribute, else by its name.
    pub generated: bool,
    /// What it became when it is another kind of file than it was, e.g. `now executable`.
    pub mode: Option<&'static str>,
}

/// What a file with git's mode `old` became with `new`; `None` when it is of the same kind, or
/// on one side only.
fn mode_change(old: &str, new: &str) -> Option<&'static str> {
    let none = |mode: &str| mode.bytes().all(|b| b == b'0');
    if old == new || none(old) || none(new) {
        return None;
    }
    Some(match (old, new) {
        (_, "120000") => "now a symbolic link",
        (_, "160000") => "now a submodule",
        ("120000" | "160000", _) => "now a file",
        (_, "100755") => "now executable",
        _ => "no longer executable",
    })
}

impl Repo {
    /// The files that differ from `base` to `rev` (the work tree, untracked files included,
    /// when `None`), within `scope` (a file or directory) when given, by path. A file git
    /// finds renamed is one entry at its new path, with the old one in `from`.
    pub fn changed(
        &self,
        base: &str,
        rev: Option<&str>,
        scope: Option<&Path>,
    ) -> Result<Vec<Changed>, Error> {
        let base = self.revision("diff", base)?;
        let rev = rev.map(|rev| self.revision("diff", rev)).transpose()?;
        // A path, not a pattern: `:gen` or `app/[id]` are names.
        let scope = scope.map(|s| format!(":(literal){}", s.to_string_lossy()));
        let revs: Vec<&str> = [base].into_iter().chain(rev).collect();
        let scope = scope.as_deref();
        let mut changed = match rev {
            Some(_) => self.diffed(&revs, scope, &[])?,
            None => self.with_untracked(scope, |env| self.diffed(&revs, scope, env))?,
        };
        changed.sort_by(|a, b| a.path.cmp(&b.path));
        self.mark_generated(&mut changed)?;
        Ok(changed)
    }

    /// The commits submodule `path` was at in `base` and is at in `rev` (the work tree when
    /// `None`), each as the line git diffs it as, empty where it is not a submodule; `None` when
    /// it is one in neither, or did not change.
    pub fn submodule_change(
        &self,
        base: &str,
        rev: Option<&str>,
        path: &Path,
    ) -> Result<Option<(String, String)>, Error> {
        let base = self.revision("diff", base)?;
        let rev = rev.map(|rev| self.revision("diff", rev)).transpose()?;
        let path = format!(":(literal){}", path.to_string_lossy());
        let options = ["--submodule=short", "--no-ext-diff", "--no-color"];
        let mut args = vec!["diff"];
        args.extend(options);
        args.push(base);
        args.extend(rev);
        args.extend(["--", &path]);
        let out = self.git(&args)?;
        let out = String::from_utf8_lossy(&out);
        let of = |sign: char| {
            let line = (out.lines())
                .filter_map(|line| line.strip_prefix(sign))
                .find(|line| line.starts_with("Subproject commit "));
            line.map(|line| format!("{line}\n"))
        };
        Ok(match (of('-'), of('+')) {
            (None, None) => None,
            (old, new) => Some((old.unwrap_or_default(), new.unwrap_or_default())),
        })
    }

    /// Runs `diff`, a diff of the work tree within the pathspec `scope`, with the environment
    /// it needs to have the untracked files: they are diffed as files meant to be added, in a
    /// copy of the index, so that one the other side holds (a review snapshot, WORKSP-9) shows
    /// its changes since.
    pub(crate) fn with_untracked<T>(
        &self,
        scope: Option<&str>,
        diff: impl FnOnce(&[(&str, &Path)]) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut args = vec!["ls-files", "-z", "--others", "--exclude-standard", "--"];
        args.extend(scope);
        // A repository inside the work tree, listed as its directory (`sub/`), cannot be added.
        let listed = self.git(&args)?;
        let untracked: Vec<u8> = (listed.split(|b| *b == 0))
            .filter(|p| !p.is_empty() && !p.ends_with(b"/"))
            .flat_map(|p| p.iter().copied().chain([0]))
            .collect();
        if untracked.is_empty() {
            return diff(&[]);
        }
        let add = [
            "--literal-pathspecs",
            "add",
            "-N",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ];
        self.with_index_copy(|env| {
            self.git_with(&add, env, &untracked)?;
            diff(env)
        })
    }

    /// The files that differ between `revs` (or one and the work tree) within the pathspec
    /// `scope`, diffed with `env`.
    fn diffed(
        &self,
        revs: &[&str],
        scope: Option<&str>,
        env: &[(&str, &Path)],
    ) -> Result<Vec<Changed>, Error> {
        let args = |kind| {
            let revs = revs.iter().copied();
            let args = ["diff", kind, "-z", "-M"].into_iter().chain(revs);
            args.chain(["--"]).chain(scope).collect::<Vec<_>>()
        };
        let counts = line_counts(&self.git_with(&args("--numstat"), env, b"")?);
        let names = args("--raw");
        let out = self.git_with(&names, env, b"")?;
        let mut fields = out.split(|b| *b == 0).filter(|f| !f.is_empty());
        let mut changed = Vec::new();
        let path = |bytes: &[u8]| PathBuf::from(String::from_utf8_lossy(bytes).into_owned());
        while let (Some(about), Some(first)) = (fields.next(), fields.next()) {
            // `:<old mode> <new mode> <old blob> <new blob> <status>`.
            let about = String::from_utf8_lossy(about);
            let about: Vec<&str> = about.trim_start_matches(':').split(' ').collect();
            let mode = mode_change(
                about.first().copied().unwrap_or_default(),
                about.get(1).copied().unwrap_or_default(),
            );
            let status = match about.last().and_then(|status| status.bytes().next()) {
                Some(b'A') => Status::Added,
                Some(b'D') => Status::Deleted,
                Some(b'R') => Status::Renamed,
                _ => Status::Modified,
            };
            // A rename is `R<score>`, with the old path and the new one.
            let new = match status {
                Status::Renamed => fields.next(),
                _ => None,
            };
            let (from, path) = match new {
                Some(new) => (Some(path(first)), path(new)),
                None => (None, path(first)),
            };
            let (additions, deletions, binary) = counts.get(&path).copied().unwrap_or_default();
            changed.push(Changed {
                path,
                from,
                status,
                additions,
                deletions,
                binary,
                left_out: false,
                generated: false,
                mode,
            });
        }
        self.mark_left_out(&mut changed, revs, env)?;
        Ok(changed)
    }

    /// Of `files`, which differ between `revs`, tells those that are text left out of diffs from
    /// the binary ones, and counts their lines.
    fn mark_left_out(
        &self,
        files: &mut [Changed],
        revs: &[&str],
        env: &[(&str, &Path)],
    ) -> Result<(), Error> {
        let binary = files.iter().filter(|f| f.binary);
        let left_out = self.attributes(&["diff"], binary.map(|f| f.path.as_path()))?;
        let mut left_out: Vec<&mut Changed> = (files.iter_mut())
            .filter(|f| left_out.contains_key(&*f.path.to_string_lossy()))
            .collect();
        if left_out.is_empty() {
            return Ok(());
        }
        // With the attributes of a tree without files, git goes by what is in the files.
        let source = format!("--attr-source={}", self.empty_tree());
        for chunk in left_out.chunks_mut(CHUNK) {
            let mut args: Vec<String> = [&source, "diff", "--numstat", "-z", "-M"]
                .map(str::to_owned)
                .into();
            args.extend(revs.iter().map(|rev| (*rev).to_owned()));
            args.push("--".into());
            let paths = (chunk.iter()).flat_map(|f| [Some(&f.path), f.from.as_ref()]);
            args.extend((paths.flatten()).map(|p| format!(":(literal){}", p.to_string_lossy())));
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            // git before 2.41 has no such option: they stay binary.
            let Ok(out) = self.git_with(&args, env, b"") else {
                return Ok(());
            };
            let counts = line_counts(&out);
            for file in chunk {
                if let Some((additions, deletions, false)) = counts.get(&file.path) {
                    (file.additions, file.deletions) = (*additions, *deletions);
                    (file.binary, file.left_out) = (false, true);
                }
            }
        }
        Ok(())
    }

    /// Of `paths`, those with one of the attributes `names` set or unset: whether any is set.
    fn attributes<'a>(
        &self,
        names: &[&str],
        paths: impl Iterator<Item = &'a Path>,
    ) -> Result<HashMap<String, bool>, Error> {
        let mut attributes: HashMap<String, bool> = HashMap::new();
        let paths: Vec<_> = paths.map(Path::to_string_lossy).collect();
        for chunk in paths.chunks(CHUNK) {
            let mut args = vec!["check-attr", "-z"];
            args.extend(names);
            args.push("--");
            args.extend(chunk.iter().map(|path| &**path));
            let out = self.git(&args)?;
            // `path NUL attribute NUL value NUL` for each path and attribute.
            let fields: Vec<String> = out
                .split(|b| *b == 0)
                .map(|f| String::from_utf8_lossy(f).into_owned())
                .collect();
            for [path, _, value] in fields.as_chunks::<3>().0 {
                let set = match value.as_str() {
                    "set" | "true" => Some(true),
                    "unset" | "false" => Some(false),
                    _ => None,
                };
                if let Some(set) = set {
                    let entry = attributes.entry(path.clone()).or_insert(set);
                    *entry |= set;
                }
            }
        }
        Ok(attributes)
    }

    /// Sets `generated` on each of `files` by its attributes, else its name.
    fn mark_generated(&self, files: &mut [Changed]) -> Result<(), Error> {
        let names = ["linguist-generated", "linguist-vendored"];
        let attributes = self.attributes(&names, files.iter().map(|f| f.path.as_path()))?;
        for file in files {
            let path = file.path.to_string_lossy();
            file.generated = attributes
                .get(path.as_ref())
                .copied()
                .unwrap_or_else(|| generated_by_name(&file.path));
        }
        Ok(())
    }
}

/// The most paths given to one git command.
const CHUNK: usize = 500;

/// The lines added to and removed from each file by its path, and whether git finds it binary, as
/// `git diff --numstat -z` printed them.
fn line_counts(numstat: &[u8]) -> HashMap<PathBuf, (usize, usize, bool)> {
    // `added<TAB>deleted<TAB>path`, with `-` for both counts of a binary file. A renamed file's
    // path is empty, and its old and new paths are the next two records.
    let mut counts = HashMap::new();
    let mut records = numstat.split(|b| *b == 0);
    while let Some(record) = records.next() {
        let text = String::from_utf8_lossy(record);
        let mut parts = text.splitn(3, '\t');
        if let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        {
            let binary = added == "-" && deleted == "-";
            let count = |n: &str| n.parse().unwrap_or(0);
            let path = match path.is_empty() {
                true => records.nth(1).map(String::from_utf8_lossy),
                false => Some(path.into()),
            };
            if let Some(path) = path {
                let path = PathBuf::from(path.as_ref());
                counts.insert(path, (count(added), count(deleted), binary));
            }
        }
    }
    counts
}

/// Lock files, and files under vendored or generated directories or with minified names.
fn generated_by_name(path: &Path) -> bool {
    const LOCKS: &[&str] = &[
        "Cargo.lock",
        "package-lock.json",
        "npm-shrinkwrap.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "bun.lockb",
        "Gemfile.lock",
        "composer.lock",
        "poetry.lock",
        "Pipfile.lock",
        "uv.lock",
        "go.sum",
        "flake.lock",
        "mix.lock",
        "pubspec.lock",
        "Podfile.lock",
    ];
    const DIRS: &[&str] = &["vendor", "node_modules", "third_party", "dist"];
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    LOCKS.contains(&name.as_ref())
        || name.ends_with(".min.js")
        || name.ends_with(".min.css")
        || path
            .parent()
            .is_some_and(|p| p.iter().any(|c| DIRS.iter().any(|d| c == *d)))
}

/// A line of a unified diff, with its 1-based line numbers in the old and new versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Same { old: usize, new: usize },
    Removed { old: usize },
    Added { new: usize },
}

/// Whether a run of rows was removed or added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Removed,
    Added,
}

/// What a change did to the lines of the new version it is marked beside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Added,
    Changed,
    Removed,
}

/// A change of a [`Diff`], as marked beside the lines of its new version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMark {
    /// The new version's lines, from 0: empty for lines only removed, at the line that now
    /// follows where they were.
    pub lines: Range<usize>,
    /// The old version's lines it replaces or removes, from 0.
    pub old: Range<usize>,
    pub kind: MarkKind,
}

/// The changes of `diff`, a line diff, by the lines of its new version, in order.
pub fn marks(diff: &Diff) -> Vec<LineMark> {
    let (mut old, mut new) = (0, 0);
    let mut marks = Vec::new();
    // Where the run of removed and added rows being read began.
    let mut run: Option<(usize, usize)> = None;
    // A row past the end closes the last run.
    for row in diff.rows.iter().map(Some).chain([None]) {
        match row {
            Some(Row::Removed { .. }) => {
                run.get_or_insert((old, new));
                old += 1;
            }
            Some(Row::Added { .. }) => {
                run.get_or_insert((old, new));
                new += 1;
            }
            Some(Row::Same { .. }) | None => {
                if let Some((was, at)) = run.take() {
                    let kind = match (old > was, new > at) {
                        (true, true) => MarkKind::Changed,
                        (false, _) => MarkKind::Added,
                        (true, false) => MarkKind::Removed,
                    };
                    marks.push(LineMark {
                        lines: at..new,
                        old: was..old,
                        kind,
                    });
                }
                old += 1;
                new += 1;
            }
        }
    }
    marks
}

/// Two versions of a text as a unified diff.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Diff {
    /// The rows' lines, joined by line breaks.
    pub text: String,
    /// One row per line of `text`.
    pub rows: Vec<Row>,
    /// The byte range in `text` of each row, without its line break.
    pub spans: Vec<Range<usize>>,
    /// What there is to say when there is no row to show a change: the versions differ but no
    /// line does (line rows compare lines without their breaks), or both have no text.
    pub unseen: Option<&'static str>,
    /// Whether the new version's lines end in CRLF (the old version's when there is no new).
    pub crlf: bool,
}

/// The indexes of the tokens `old` and `new` share, each pair after the one before in both.
///
/// A diff takes time in proportion to the length times the number of differences, so it gets
/// only the tokens both have: the others cannot be shared.
pub(crate) fn shared(algorithm: Algorithm, old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    let common = |of: &[&str], other: &[&str]| -> Vec<usize> {
        let other: HashSet<&str> = other.iter().copied().collect();
        (0..of.len()).filter(|&i| other.contains(of[i])).collect()
    };
    let (old_at, new_at) = (common(old, new), common(new, old));
    let kept_old: Vec<&str> = old_at.iter().map(|&i| old[i]).collect();
    let kept_new: Vec<&str> = new_at.iter().map(|&i| new[i]).collect();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for op in capture_diff_slices(algorithm, &kept_old, &kept_new) {
        let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        else {
            continue;
        };
        for k in 0..len {
            let (i, j) = (old_at[old_index + k], new_at[new_index + k]);
            // The ops of a diff can come out overlapping, so only pairs that advance both
            // sides count.
            if pairs.last().is_none_or(|&(x, y)| i > x && j > y) {
                pairs.push((i, j));
            }
        }
    }
    pairs
}

/// What changed from `old` to `new` that `diff`, of their lines, shows no row for.
fn unseen_change(old: &str, new: &str, diff: &Diff) -> Option<&'static str> {
    let changed = (diff.rows.iter()).any(|row| !matches!(row, Row::Same { .. }));
    if old.is_empty() && new.is_empty() {
        return Some("Empty file");
    }
    if changed || old == new {
        return None;
    }
    let lf = |text: &str| text.replace("\r\n", "\n");
    let bare = |text: &str| text.split_whitespace().collect::<String>();
    Some(if lf(old) == lf(new) {
        "Only line endings changed"
    } else if lf(old).trim_end_matches('\n') == lf(new).trim_end_matches('\n') {
        "Only the line break at the end changed"
    } else if bare(old) == bare(new) {
        "Only whitespace changed"
    } else {
        "Only the line break at the end changed"
    })
}

/// `line` without its whitespace: lines equal so are the same when whitespace is ignored.
fn without_whitespace(line: &str) -> String {
    line.split_whitespace().collect()
}

impl Diff {
    /// The diff of `old` to `new` by lines.
    pub fn lines(old: &str, new: &str) -> Diff {
        Diff::lines_by(old, new, false)
    }

    /// The diff of `old` to `new` by lines, as `git diff -w`: lines that differ only in
    /// whitespace are the same, shown as the new version has them.
    pub fn lines_ignoring_whitespace(old: &str, new: &str) -> Diff {
        Diff::lines_by(old, new, true)
    }

    fn lines_by(old: &str, new: &str, ignore_whitespace: bool) -> Diff {
        let (old_text, new_text) = (old, new);
        let old: Vec<&str> = old.lines().collect();
        let new: Vec<&str> = new.lines().collect();
        let mut diff = Diff::default();
        let (mut was, mut now) = (0, 0);
        let pairs = match ignore_whitespace {
            false => shared(Algorithm::Patience, &old, &new),
            true => {
                let bare = |lines: &[&str]| -> Vec<String> {
                    lines.iter().map(|l| without_whitespace(l)).collect()
                };
                let (old_bare, new_bare) = (bare(&old), bare(&new));
                let old_refs: Vec<&str> = old_bare.iter().map(String::as_str).collect();
                let new_refs: Vec<&str> = new_bare.iter().map(String::as_str).collect();
                shared(Algorithm::Patience, &old_refs, &new_refs)
            }
        };
        // The end of both, as one more pair, closes the last change.
        let pairs = pairs.into_iter().chain([(old.len(), new.len())]);
        for (at_old, at_new) in pairs {
            diff.removed(&old, was, at_old - was);
            diff.added(&new, now, at_new - now);
            if at_old < old.len() {
                let row = Row::Same {
                    old: at_old + 1,
                    new: at_new + 1,
                };
                diff.push(row, new[at_new]);
            }
            (was, now) = (at_old + 1, at_new + 1);
        }
        diff.unseen = unseen_change(old_text, new_text, &diff);
        diff.crlf = match new_text.is_empty() {
            true => old_text.contains("\r\n"),
            false => new_text.contains("\r\n"),
        };
        diff
    }

    fn removed(&mut self, old: &[&str], at: usize, len: usize) {
        for (i, line) in old.iter().enumerate().skip(at).take(len) {
            self.push(Row::Removed { old: i + 1 }, line);
        }
    }

    fn added(&mut self, new: &[&str], at: usize, len: usize) {
        for (i, line) in new.iter().enumerate().skip(at).take(len) {
            self.push(Row::Added { new: i + 1 }, line);
        }
    }

    fn push(&mut self, row: Row, line: &str) {
        if !self.rows.is_empty() {
            self.text.push('\n');
        }
        let start = self.text.len();
        self.text.push_str(line);
        self.spans.push(start..self.text.len());
        self.rows.push(row);
    }

    /// The runs of removed or added rows: each run's kind, rows, and byte range in `text`.
    pub fn changes(&self) -> Vec<(Change, Range<usize>, Range<usize>)> {
        let mut out: Vec<(Change, Range<usize>, Range<usize>)> = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            let change = match row {
                Row::Same { .. } => continue,
                Row::Removed { .. } => Change::Removed,
                Row::Added { .. } => Change::Added,
            };
            match out.last_mut() {
                Some((kind, rows, bytes)) if *kind == change && rows.end == i => {
                    rows.end = i + 1;
                    bytes.end = self.spans[i].end;
                }
                _ => out.push((change, i..i + 1, self.spans[i].clone())),
            }
        }
        out
    }

    /// The words that differ between each removed line and the added line that replaced it,
    /// as byte ranges within the row's line, by row. Lines are paired in order where a run of
    /// removed rows is followed by as many added rows. Other rows have none, and so do pairs
    /// with no word in common.
    pub fn words(&self) -> Vec<Vec<Range<usize>>> {
        let mut out = vec![Vec::new(); self.rows.len()];
        let changes = self.changes();
        for pair in changes.windows(2) {
            let [(Change::Removed, removed, _), (Change::Added, added, _)] = pair else {
                continue;
            };
            if removed.end != added.start || removed.len() != added.len() {
                continue;
            }
            for (old, new) in removed.clone().zip(added.clone()) {
                let line = |row: usize| &self.text[self.spans[row].clone()];
                (out[old], out[new]) = changed_words(line(old), line(new));
            }
        }
        out
    }

    /// What `text` changed from `base`, as byte ranges in `text`: the words that differ in each
    /// line that replaced one of `base` ([`Diff::words`]), and each other line added whole.
    pub fn changed_from(base: &str, text: &str) -> Vec<Range<usize>> {
        let diff = Diff::lines(base, text);
        let words = diff.words();
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        let mut out = Vec::new();
        for (i, row) in diff.rows.iter().enumerate() {
            let Row::Added { new } = *row else {
                continue;
            };
            let Some(&start) = starts.get(new - 1) else {
                continue;
            };
            match words[i].is_empty() {
                true if !diff.spans[i].is_empty() => {
                    out.push(start..start + diff.spans[i].len());
                }
                true => {}
                false => out.extend(words[i].iter().map(|r| start + r.start..start + r.end)),
            }
        }
        out
    }

    /// The first row of each hunk: a run of removed and added rows between unchanged ones.
    pub fn hunks(&self) -> Vec<usize> {
        let changed = |row: &Row| !matches!(row, Row::Same { .. });
        (0..self.rows.len())
            .filter(|&i| changed(&self.rows[i]) && (i == 0 || !changed(&self.rows[i - 1])))
            .collect()
    }

    /// Each hunk's rows, with a number that tells it from the file's others: made from its
    /// lines, and how many of the same come before it, so a later diff that has the hunk
    /// elsewhere has the same number for it, also in another run of the app.
    pub fn numbered_hunks(&self) -> Vec<(Range<usize>, u64)> {
        let mut before: HashMap<u64, u64> = HashMap::new();
        let hunks = self.hunks().into_iter().map(|start| {
            let changed = |row: &Row| !matches!(row, Row::Same { .. });
            let count = self.rows[start..].iter().take_while(|row| changed(row));
            let rows = start..start + count.count();
            let mut hash = StableHash::default();
            for row in rows.clone() {
                hash.add(&[matches!(self.rows[row], Row::Added { .. }).into()]);
                hash.add(self.text[self.spans[row].clone()].as_bytes());
                hash.add(b"\n");
            }
            let same = before.entry(hash.0).or_default();
            *same += 1;
            (rows, hash.0.wrapping_add(*same - 1))
        });
        hunks.collect()
    }

    /// How many lines were removed and added.
    pub fn counts(&self) -> (usize, usize) {
        self.rows.iter().fold((0, 0), |(r, a), row| match row {
            Row::Same { .. } => (r, a),
            Row::Removed { .. } => (r + 1, a),
            Row::Added { .. } => (r, a + 1),
        })
    }
}

/// The words that differ between two versions of a line, as byte ranges in each; none when they
/// have no word in common.
pub(crate) fn changed_words(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (a, b) = (tokens(old), tokens(new));
    let (was, now): (Vec<&str>, Vec<&str>) = (
        a.iter().map(|t| t.1).collect(),
        b.iter().map(|t| t.1).collect(),
    );
    let ops = capture_diff_slices(Algorithm::Myers, &was, &now);
    let common = ops.iter().any(|op| match op {
        DiffOp::Equal { old_index, len, .. } => was[*old_index..old_index + len]
            .iter()
            .any(|word| !word.trim().is_empty()),
        _ => false,
    });
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    for op in ops {
        if !common || matches!(op, DiffOp::Equal { .. }) {
            continue;
        }
        let (was, now) = (op.old_range(), op.new_range());
        let bytes = |of: &[(Range<usize>, &str)], at: &Range<usize>| {
            (!at.is_empty()).then(|| of[at.start].0.start..of[at.end - 1].0.end)
        };
        let (mut was, mut now) = (bytes(&a, &was), bytes(&b, &now));
        if let (Some(was), Some(now)) = (&mut was, &mut now) {
            let (start, end) = same_ends(&old[was.clone()], &new[now.clone()]);
            for range in [was, now] {
                *range = range.start + start..range.end - end;
            }
        }
        removed.extend(was.filter(|r| !r.is_empty()));
        added.extend(now.filter(|r| !r.is_empty()));
    }
    (removed, added)
}

/// How many bytes `old` and `new` share at the start and at the end, when they are long and
/// mostly the same (encoded data, a minified line); none when not, as the words are then told
/// apart better whole.
fn same_ends(old: &str, new: &str) -> (usize, usize) {
    const LONG: usize = 64;
    let shorter = old.len().min(new.len());
    if shorter < LONG {
        return (0, 0);
    }
    let shared = |pairs: &mut dyn Iterator<Item = (char, char)>| -> usize {
        (pairs.take_while(|(a, b)| a == b))
            .map(|(a, _)| a.len_utf8())
            .sum()
    };
    let start = shared(&mut old.chars().zip(new.chars()));
    let (old, new) = (&old[start..], &new[start..]);
    let end = shared(&mut old.chars().rev().zip(new.chars().rev()));
    match (start + end) * 2 >= shorter {
        true => (start, end),
        false => (0, 0),
    }
}

/// The words of `line` with their byte ranges: runs of letters, digits and `_`, runs of
/// white space, and each other character alone.
fn tokens(line: &str) -> Vec<(Range<usize>, &str)> {
    let class = |c: char| match c {
        c if c.is_alphanumeric() || c == '_' => 0,
        c if c.is_whitespace() => 1,
        _ => 2,
    };
    let mut out: Vec<(Range<usize>, &str)> = Vec::new();
    let mut last = None;
    for (at, c) in line.char_indices() {
        let end = at + c.len_utf8();
        let kind = class(c);
        match out.last_mut() {
            Some((range, word)) if kind != 2 && last == Some(kind) => {
                range.end = end;
                *word = &line[range.clone()];
            }
            _ => out.push((at..end, &line[at..end])),
        }
        last = Some(kind);
    }
    out
}

/// The 64-bit FNV-1a hash of the bytes added, for what is kept on disk: it stays the same between
/// versions of Rust.
#[derive(Debug, Clone, Copy)]
pub struct StableHash(pub u64);

impl Default for StableHash {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl StableHash {
    pub fn add(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hunk_keeps_its_number_while_its_lines_stay() {
        let numbers = |old: &str, new: &str| Diff::lines(old, new).numbered_hunks();
        let first = numbers("a\nb\nc\nd\ne\n", "a\nx\nc\nd\nx\ny\n");
        assert_eq!((&first[0].0, &first[1].0), (&(1..3), &(5..8)));
        // Moved down by a line, with another under it.
        let moved = numbers("a\nb\nc\nd\ne\n", "0\na\nx\nc\nd\nz\n");
        assert_eq!(moved[1].1, first[0].1);
        assert_ne!(moved[2].1, first[1].1);
        // Two with the same lines are told apart, and one added is not one removed.
        let same = numbers("a\nb\n", "x\na\nx\nb\n");
        assert_ne!(same[0].1, same[1].1);
        assert_ne!(numbers("", "x\n")[0].1, numbers("x\n", "")[0].1);
        // Kept on disk: the same in every version.
        assert_eq!(numbers("", "x\n")[0].1, 0xd12b_8118_679a_a542);
    }

    #[test]
    fn marks_name_the_new_lines_each_change_is_beside() {
        let mark = |lines, old, kind| LineMark { lines, old, kind };
        let old = "a\nb\nc\nd\ne\nf\n";
        let new = "top\na\nB\nc\ne\nf\n";
        assert_eq!(
            marks(&Diff::lines(old, new)),
            [
                mark(0..1, 0..0, MarkKind::Added),
                mark(2..3, 1..2, MarkKind::Changed),
                mark(4..4, 3..4, MarkKind::Removed),
            ]
        );
        assert_eq!(
            marks(&Diff::lines("a\nb\n", "a\n")),
            [mark(1..1, 1..2, MarkKind::Removed)],
            "at the end"
        );
        assert_eq!(marks(&Diff::lines("a\n", "a\n")), []);
    }

    #[test]
    fn changes_no_line_shows_are_named() {
        assert_eq!(
            Diff::lines("a\r\nb\r\n", "a\nb\n").unseen,
            Some("Only line endings changed")
        );
        assert_eq!(
            Diff::lines("a\nb", "a\nb\n").unseen,
            Some("Only the line break at the end changed")
        );
        assert_eq!(Diff::lines("a\n", "a\n").unseen, None, "nothing changed");
        assert_eq!(Diff::lines("", "").unseen, Some("Empty file"));
        assert_eq!(Diff::lines("", "a").unseen, None);
        assert_eq!(Diff::lines("a\r\n", "b\n").unseen, None, "a line changed");
    }

    #[test]
    fn line_endings_are_the_shown_versions() {
        assert!(Diff::lines("a\n", "a\r\n").crlf);
        assert!(!Diff::lines("a\r\n", "a\n").crlf);
        assert!(Diff::lines("a\r\n", "").crlf, "a deleted file's");
    }

    #[test]
    fn whitespace_is_ignored_on_request() {
        let (old, new) = (
            "fn a() {\nx(1, 2);\n}\n",
            "fn a() {\n    x(1,2);\n    y();\n}\n",
        );
        let changed = |diff: &Diff| -> Vec<Row> {
            (diff.rows.iter().copied())
                .filter(|row| !matches!(row, Row::Same { .. }))
                .collect()
        };
        assert_eq!(
            changed(&Diff::lines(old, new)),
            [
                Row::Removed { old: 2 },
                Row::Added { new: 2 },
                Row::Added { new: 3 }
            ]
        );
        let diff = Diff::lines_ignoring_whitespace(old, new);
        assert_eq!(changed(&diff), [Row::Added { new: 3 }]);
        assert_eq!(
            diff.text, "fn a() {\n    x(1,2);\n    y();\n}",
            "unchanged lines as the new version has them"
        );
        assert_eq!(diff.unseen, None);
        let diff = Diff::lines_ignoring_whitespace("a b\n", "a  b\n");
        assert_eq!(diff.unseen, Some("Only whitespace changed"));
    }

    #[test]
    fn words_that_differ_are_found_in_replaced_lines() {
        let diff = Diff::lines(
            "let a = one(x);\nkeep\nfoo\nlast\n",
            "let a = two(x, y);\nkeep\n+++\nlast\nmore\n",
        );
        let at = |row: usize| -> Vec<&str> {
            let line = &diff.text[diff.spans[row].clone()];
            diff.words()[row].iter().map(|r| &line[r.clone()]).collect()
        };
        assert_eq!(at(0), ["one"]);
        assert_eq!(at(1), ["two", ", y"]);
        assert_eq!(at(2), Vec::<&str>::new(), "unchanged");
        assert_eq!(at(3), Vec::<&str>::new(), "nothing in common");
        assert_eq!(at(4), Vec::<&str>::new());
        assert_eq!(at(6), Vec::<&str>::new(), "added without a removed line");

        // Of a long word, what differs in it; of one with little in common, all of it.
        let long = "x".repeat(100);
        let changed = |old: &str, new: &str| {
            let (was, now) = changed_words(old, new);
            let of = |text: &str, at: Vec<Range<usize>>| -> Vec<String> {
                at.into_iter().map(|r| text[r].to_owned()).collect()
            };
            (of(old, was), of(new, now))
        };
        let (old, new) = (format!("k {long}a\u{e9}{long}"), format!("k {long}b{long}"));
        assert_eq!(
            changed(&old, &new),
            (vec!["a\u{e9}".to_owned()], vec!["b".to_owned()])
        );
        let (old, new) = (format!("k {long}"), format!("k {long}more"));
        assert_eq!(changed(&old, &new), (vec![], vec!["more".to_owned()]));
        let other = format!("x{}", "y".repeat(99));
        let (old, new) = (format!("k {long}"), format!("k {other}"));
        assert_eq!(changed(&old, &new), (vec![long.clone()], vec![other]));

        // Runs of different lengths are not paired.
        let diff = Diff::lines("a b\n", "a c\na d\n");
        assert!(diff.words().iter().all(Vec::is_empty));
    }

    #[test]
    fn what_a_side_changed_from_the_base_is_found_in_its_text() {
        let text = "let a = two(x, y);\r\nkeep\n+++\n\nmore";
        let base = "let a = one(x);\nkeep\nfoo\n";
        let changed: Vec<&str> = (Diff::changed_from(base, text).into_iter())
            .map(|r| &text[r])
            .collect();
        // A replaced line's words, lines with nothing in common and added lines whole; the
        // empty line has nothing to fill.
        assert_eq!(changed, ["two", ", y", "+++", "more"]);
        assert!(Diff::changed_from(text, text).is_empty());
    }

    #[test]
    fn replaced_lines_come_before_their_replacements() {
        let diff = Diff::lines("a\nb\nc\nd\n", "a\nB\nc\nd\ne");
        assert_eq!(diff.text, "a\nb\nB\nc\nd\ne");
        assert_eq!(
            diff.rows,
            [
                Row::Same { old: 1, new: 1 },
                Row::Removed { old: 2 },
                Row::Added { new: 2 },
                Row::Same { old: 3, new: 3 },
                Row::Same { old: 4, new: 4 },
                Row::Added { new: 5 },
            ]
        );
        assert_eq!(diff.spans[2], 4..5);
        assert_eq!(
            diff.changes(),
            [
                (Change::Removed, 1..2, 2..3),
                (Change::Added, 2..3, 4..5),
                (Change::Added, 5..6, 10..11),
            ]
        );
        assert_eq!(diff.counts(), (1, 2));
        assert_eq!(diff.hunks(), [1, 5], "a replacement is one hunk");
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn changed_files_between_revisions_and_the_work_tree() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::create_dir(d.join("src")).unwrap();
        for f in ["a.rs", "gone.rs", "src/b.rs"] {
            std::fs::write(d.join(f), "x\n").unwrap();
        }
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        std::fs::write(d.join("src/b.rs"), "y\n").unwrap();
        std::fs::write(d.join("src/new.rs"), "n\n").unwrap();
        std::fs::write(d.join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(d.join("x.log"), "ignored\n").unwrap();
        git(d, &["rm", "-q", "gone.rs"]);
        git(d, &["commit", "-qam", "two"]);
        // A different size, so git sees the change even within the index's timestamp.
        std::fs::write(d.join("a.rs"), "zz\n").unwrap();

        let repo = Repo::discover(d).unwrap();
        let list = |base, rev, scope: Option<&str>| -> Vec<(String, Status)> {
            repo.changed(base, rev, scope.map(Path::new))
                .unwrap()
                .into_iter()
                .map(|c| (c.path.display().to_string(), c.status))
                .collect()
        };
        let m = |p: &str, s| (p.to_string(), s);
        let m3 = |p: &str, s, added: usize| (p.to_string(), s, added);
        assert_eq!(
            list("HEAD", None, None),
            [
                m(".gitignore", Status::Added),
                m("a.rs", Status::Modified),
                m("src/new.rs", Status::Added),
            ],
            "untracked files count; ignored ones do not"
        );
        assert_eq!(
            list("HEAD^", Some("HEAD"), None),
            [
                m("gone.rs", Status::Deleted),
                m("src/b.rs", Status::Modified)
            ]
        );
        assert_eq!(
            list("HEAD^", None, Some("src")),
            [
                m("src/b.rs", Status::Modified),
                m("src/new.rs", Status::Added)
            ]
        );
        assert!(list("HEAD", Some("HEAD"), None).is_empty());
        // A scope is a path, not a pattern.
        std::fs::create_dir(d.join("[s]")).unwrap();
        std::fs::write(d.join("[s]/c.rs"), "c\n").unwrap();
        assert_eq!(
            list("HEAD", None, Some("[s]")),
            [m("[s]/c.rs", Status::Added)]
        );
        assert!(list("HEAD", None, Some(":/")).is_empty(), "no magic");
        std::fs::remove_dir_all(d.join("[s]")).unwrap();
        assert!(repo.changed("nope", None, None).is_err());

        // Line counts, untracked files and binary ones included.
        std::fs::write(d.join("a.rs"), "z\nw\nv").unwrap();
        std::fs::write(d.join("bin"), b"\0\x01").unwrap();
        let counts: Vec<(String, usize, usize, bool)> = repo
            .changed("HEAD", None, None)
            .unwrap()
            .into_iter()
            .map(|c| {
                (
                    c.path.display().to_string(),
                    c.additions,
                    c.deletions,
                    c.binary,
                )
            })
            .collect();
        assert_eq!(
            counts,
            [
                (".gitignore".to_string(), 1, 0, false),
                ("a.rs".to_string(), 3, 1, false),
                ("bin".to_string(), 0, 0, true),
                ("src/new.rs".to_string(), 1, 0, false),
            ]
        );

        // An untracked file the base holds shows what changed in it since, and the index is
        // as it was.
        git(d, &["config", "user.name", "t"]);
        git(d, &["config", "user.email", "t@example.com"]);
        let status = repo.git(&["status", "--porcelain"]).unwrap();
        let snapshot = repo.mark_reviewed().unwrap();
        assert!(list(&snapshot, None, None).is_empty());
        std::fs::write(d.join("src/new.rs"), "n\nmore\n").unwrap();
        std::fs::remove_file(d.join("bin")).unwrap();
        let since: Vec<_> = repo
            .changed(&snapshot, None, None)
            .unwrap()
            .into_iter()
            .map(|c| (c.path.display().to_string(), c.status, c.additions))
            .collect();
        assert_eq!(
            since,
            [
                m3("bin", Status::Deleted, 0),
                m3("src/new.rs", Status::Modified, 1)
            ]
        );
        std::fs::write(d.join("bin"), b"\0\x01").unwrap();
        std::fs::write(d.join("src/new.rs"), "n\n").unwrap();
        assert_eq!(repo.git(&["status", "--porcelain"]).unwrap(), status);
    }

    #[cfg(unix)]
    #[test]
    fn a_change_of_kind_and_a_submodules_commits_are_told() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("main");
        let sub = d.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        for at in [&d, &sub] {
            git(at, &["init", "-q"]);
            git(at, &["config", "user.name", "t"]);
            git(at, &["config", "user.email", "t@example.com"]);
        }
        let commit = |text: &str| {
            std::fs::write(sub.join("s"), text).unwrap();
            git(&sub, &["add", "."]);
            git(&sub, &["commit", "-qm", text]);
            let head = Repo::at(sub.clone()).git(&["rev-parse", "HEAD"]).unwrap();
            format!("Subproject commit {}", String::from_utf8(head).unwrap())
        };
        let one = commit("one");
        for (name, text) in [("run", "a\n"), ("plain", "b\n"), ("link", "c\n")] {
            std::fs::write(d.join(name), text).unwrap();
        }
        let mode = |name: &str, mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(d.join(name), mode).unwrap();
        };
        mode("plain", 0o755);
        git(&d, &["-c", "advice.addEmbeddedRepo=false", "add", "."]);
        git(&d, &["commit", "-qm", "one"]);
        let two = commit("two");
        mode("run", 0o755);
        mode("plain", 0o644);
        std::fs::remove_file(d.join("link")).unwrap();
        symlink("run", d.join("link")).unwrap();
        std::fs::write(d.join("new"), "").unwrap();

        let repo = Repo::at(d.clone());
        let check = |base: &str, rev: Option<&str>| {
            let changed = repo.changed(base, rev, None).unwrap();
            let kinds: Vec<_> = changed
                .iter()
                .map(|c| (c.path.to_str().unwrap(), c.status, c.mode))
                .collect();
            assert_eq!(
                kinds,
                [
                    ("link", Status::Modified, Some("now a symbolic link")),
                    ("new", Status::Added, None),
                    ("plain", Status::Modified, Some("no longer executable")),
                    ("run", Status::Modified, Some("now executable")),
                    ("sub", Status::Modified, None),
                ]
            );
            let of = |path: &str| repo.submodule_change(base, rev, Path::new(path)).unwrap();
            assert_eq!(of("sub"), Some((one.clone(), two.clone())));
            assert_eq!(of("run"), None);
        };
        check("HEAD", None);
        git(&d, &["add", "."]);
        git(&d, &["commit", "-qm", "two"]);
        check("HEAD^", Some("HEAD"));
        // Taken away, it was at a commit and is at none.
        git(&d, &["rm", "-qf", "--cached", "sub"]);
        git(&d, &["commit", "-qm", "three"]);
        let gone = repo.submodule_change("HEAD^", Some("HEAD"), Path::new("sub"));
        assert_eq!(gone.unwrap(), Some((two, String::new())));
    }

    #[test]
    fn renamed_files_are_one_entry_with_the_old_path() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        let body = "one\ntwo\nthree\nfour\nfive\nsix\n";
        std::fs::write(d.join("old.rs"), body).unwrap();
        std::fs::write(d.join("stays.rs"), "x\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        git(d, &["mv", "old.rs", "new.rs"]);
        std::fs::write(d.join("new.rs"), format!("{body}seven\n")).unwrap();
        git(d, &["commit", "-qam", "two"]);

        let repo = Repo::discover(d).unwrap();
        let list = |rev: Option<&str>| -> Vec<(String, Option<String>, Status, usize, usize)> {
            repo.changed("HEAD^", rev, None)
                .unwrap()
                .into_iter()
                .map(|c| {
                    let from = c.from.map(|p| p.display().to_string());
                    let path = c.path.display().to_string();
                    (path, from, c.status, c.additions, c.deletions)
                })
                .collect()
        };
        let renamed = (
            "new.rs".to_string(),
            Some("old.rs".to_string()),
            Status::Renamed,
            1,
            0,
        );
        assert_eq!(list(Some("HEAD")), std::slice::from_ref(&renamed));

        // In the work tree too, beside an untracked file.
        std::fs::write(d.join("other.rs"), "y\n").unwrap();
        assert_eq!(
            list(None),
            [renamed, ("other.rs".to_string(), None, Status::Added, 1, 0)]
        );
    }

    #[test]
    fn text_left_out_of_diffs_is_not_binary() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        let text = "one\ntwo\nthree\nfour\nfive\nsix\n";
        std::fs::write(d.join(".gitattributes"), "*.lock -diff\n*.dat binary\n").unwrap();
        for file in ["a.lock", "moves.lock"] {
            std::fs::write(d.join(file), text).unwrap();
        }
        std::fs::write(d.join("real.dat"), b"\0one").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);

        std::fs::write(d.join("a.lock"), text.replace("two", "2")).unwrap();
        std::fs::rename(d.join("moves.lock"), d.join("moved.lock")).unwrap();
        std::fs::write(d.join("moved.lock"), format!("{text}seven\n")).unwrap();
        std::fs::write(d.join("real.dat"), b"\0two").unwrap();
        std::fs::write(d.join("text.dat"), "new\n").unwrap();
        let repo = Repo::discover(d).unwrap();
        let listed = |base, rev| {
            let changed = repo.changed(base, rev, None).unwrap().into_iter();
            let of = |c: Changed| {
                let path = c.path.display().to_string();
                (path, c.additions, c.deletions, c.binary, c.left_out)
            };
            changed.map(of).collect::<Vec<_>>()
        };
        let changed = [
            ("a.lock".to_owned(), 1, 1, false, true),
            ("moved.lock".to_owned(), 1, 0, false, true),
            ("real.dat".to_owned(), 0, 0, true, false),
            ("text.dat".to_owned(), 1, 0, false, true),
        ];
        assert_eq!(listed("HEAD", None), changed);
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "two"]);
        assert_eq!(listed("HEAD~1", Some("HEAD")), changed);
    }

    #[test]
    fn a_change_in_the_second_a_file_was_added_is_found_beside_an_untracked_one() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        // The one time that cannot be set here.
        git(d, &["config", "core.trustCtime", "false"]);
        let second = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let at_once = |path: &str| {
            let file = std::fs::File::options().write(true).open(d.join(path));
            file.unwrap().set_modified(second).unwrap();
        };
        std::fs::write(d.join("a"), "one\n").unwrap();
        at_once("a");
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        std::fs::write(d.join("a"), "two\n").unwrap();
        at_once("a");
        at_once(".git/index");
        std::fs::write(d.join("b"), "new\n").unwrap();
        let repo = Repo::discover(d).unwrap();
        let changed = repo.changed("HEAD", None, None).unwrap();
        let paths: Vec<_> = changed
            .iter()
            .map(|c| c.path.display().to_string())
            .collect();
        assert_eq!(paths, ["a", "b"]);
    }

    #[test]
    fn generated_files_are_marked_by_attribute_and_name() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(d.join("a.rs"), "x\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        for dir in ["gen", "vendor/lib", "src"] {
            std::fs::create_dir_all(d.join(dir)).unwrap();
        }
        let files = [
            ".gitattributes",
            "Cargo.lock",
            "app.min.js",
            "gen/out.rs",
            "src/main.rs",
            "src/schema.rs",
            "vendor/lib/x.c",
            "yarn.lock",
        ];
        for f in files {
            std::fs::write(d.join(f), "x\n").unwrap();
        }
        std::fs::write(
            d.join(".gitattributes"),
            "gen/** linguist-generated\nsrc/schema.rs linguist-generated=true\nyarn.lock -linguist-generated\n",
        )
        .unwrap();

        let repo = Repo::discover(d).unwrap();
        let generated: Vec<String> = repo
            .changed("HEAD", None, None)
            .unwrap()
            .into_iter()
            .filter(|c| c.generated)
            .map(|c| c.path.display().to_string())
            .collect();
        assert_eq!(
            generated,
            [
                "Cargo.lock",
                "app.min.js",
                "gen/out.rs",
                "src/schema.rs",
                "vendor/lib/x.c"
            ],
            "yarn.lock is unmarked by its attribute"
        );
    }

    #[test]
    fn runs_join_and_crlf_is_dropped() {
        let diff = Diff::lines("x\r\ny\r\nz\r\n", "z\r\n");
        assert_eq!(diff.text, "x\ny\nz");
        assert_eq!(diff.changes(), [(Change::Removed, 0..2, 0..3)]);
        assert_eq!(diff.counts(), (2, 0));
    }

    #[test]
    fn new_and_deleted_files() {
        let added = Diff::lines("", "one\ntwo\n");
        assert_eq!(added.rows, [Row::Added { new: 1 }, Row::Added { new: 2 }]);
        assert_eq!(added.counts(), (0, 2));
        let same = Diff::lines("one\n", "one\n");
        assert!(same.changes().is_empty());
        assert!(Diff::lines("", "").rows.is_empty());
    }
}
