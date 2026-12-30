//! The state of resolving a set of unmerged files: each conflict's choice, magic wand results
//! that can be reverted, and stepping through what is left (CONFLI-3, CONFLI-4).

use std::collections::HashSet;
use std::path::PathBuf;

use similar::{Algorithm, DiffOp, capture_diff_slices};

use crate::conflict::MARKER_SIZE;
use crate::git::{self, Repo};
use crate::merge::{Chunk, Conflict, How, Merge};

/// How a conflict was settled by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Ours,
    Theirs,
    OursThenTheirs,
    TheirsThenOurs,
    Base,
    /// Text typed into the result.
    Custom(String),
}

impl Choice {
    /// The result text for `c` under this choice.
    pub fn apply(&self, c: &Conflict) -> String {
        match self {
            Choice::Ours => c.ours.clone(),
            Choice::Theirs => c.theirs.clone(),
            Choice::OursThenTheirs => joined(&c.ours, &c.theirs),
            Choice::TheirsThenOurs => joined(&c.theirs, &c.ours),
            Choice::Base => c.base.clone(),
            Choice::Custom(text) => text.clone(),
        }
    }
}

/// `text` with LF line endings and conflict markers of `size` without their labels.
fn unlabelled(text: &str, size: usize) -> String {
    let markers = ["<", "|", "=", ">"].map(|mark| mark.repeat(size));
    text.split_inclusive('\n')
        .map(|line| {
            let content = line.trim_end_matches(['\n', '\r']);
            let marker = markers.iter().find(|marker| {
                (content.strip_prefix(marker.as_str()))
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            });
            let end = if line.ends_with('\n') { "\n" } else { "" };
            format!("{}{end}", marker.map_or(content, String::as_str))
        })
        .collect()
}

/// Whether `text` has whole conflicts in it, as git marks them.
pub(crate) fn has_conflicts(text: &str) -> bool {
    sides_of(text).is_some_and(|(ours, _)| ours != text)
}

/// The texts `text` holds on each side of its conflicts: every conflict taken as its first
/// side, then as its last (a common ancestor's lines dropped). Markers are of any one length
/// of at least seven in a conflict; `None` when one has no closing marker.
fn sides_of(text: &str) -> Option<(String, String)> {
    enum At {
        Outside,
        Ours(usize),
        Base(usize),
        Theirs(usize),
    }
    // The length of the marker of `c`s `line` starts, followed by nothing or a label.
    let marker = |line: &str, c: char| {
        let body = line.trim_end_matches(['\n', '\r']);
        let n = body.chars().take_while(|&x| x == c).count();
        let rest = &body[n..];
        (n >= 7 && (rest.is_empty() || (c != '=' && rest.starts_with(' ')))).then_some(n)
    };
    let (mut ours, mut theirs) = (String::new(), String::new());
    let mut at = At::Outside;
    for line in text.split_inclusive('\n') {
        at = match at {
            At::Outside => match marker(line, '<') {
                Some(n) => At::Ours(n),
                None => {
                    ours.push_str(line);
                    theirs.push_str(line);
                    At::Outside
                }
            },
            At::Ours(n) if marker(line, '|') == Some(n) => At::Base(n),
            At::Ours(n) | At::Base(n) if marker(line, '=') == Some(n) => At::Theirs(n),
            At::Ours(n) => {
                ours.push_str(line);
                At::Ours(n)
            }
            At::Base(n) => At::Base(n),
            At::Theirs(n) if marker(line, '>') == Some(n) => At::Outside,
            At::Theirs(n) => {
                theirs.push_str(line);
                At::Theirs(n)
            }
        };
    }
    matches!(at, At::Outside).then_some((ours, theirs))
}

/// Whether most of `bytes`' lines end in CRLF.
fn uses_crlf(bytes: &[u8]) -> bool {
    let crlf = bytes.windows(2).filter(|w| w == b"\r\n").count();
    let lf = bytes.iter().filter(|b| **b == b'\n').count();
    crlf > 0 && crlf * 2 >= lf
}

/// `text` with `end` for each line break.
fn with_line_breaks(text: &str, end: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', end)
}

/// `a` then `b`, with a line break between them when `a` lacks one.
fn joined(a: &str, b: &str) -> String {
    let mut out = a.to_owned();
    if !out.is_empty() && !b.is_empty() && !out.ends_with('\n') {
        let crlf = [a, b].iter().any(|text| text.contains("\r\n"));
        out.push_str(if crlf { "\r\n" } else { "\n" });
    }
    out.push_str(b);
    out
}

/// Where a conflict stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Open,
    /// Settled by the magic wand's word-level merge, with that text.
    Auto(String),
    Chosen(Choice),
}

/// One region of a file being resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Region {
    /// Text neither side changed.
    Unchanged(String),
    /// A change from one side, or the same change from both: never a conflict. `base` is what
    /// it replaced.
    Merged {
        text: String,
        base: String,
        how: How,
    },
    Conflict {
        conflict: Conflict,
        state: State,
    },
    /// `was`, which is no conflict, with its text in the result edited by hand.
    Edited {
        was: Box<Region>,
        text: String,
    },
}

impl Region {
    /// The region's text in our version.
    pub fn ours(&self) -> &str {
        match self {
            Region::Unchanged(text) => text,
            Region::Merged {
                base,
                how: How::Theirs,
                ..
            } => base,
            Region::Merged { text, .. } => text,
            Region::Conflict { conflict, .. } => &conflict.ours,
            Region::Edited { was, .. } => was.ours(),
        }
    }

    /// The region's text in their version.
    pub fn theirs(&self) -> &str {
        match self {
            Region::Unchanged(text) => text,
            Region::Merged {
                base,
                how: How::Ours,
                ..
            } => base,
            Region::Merged { text, .. } => text,
            Region::Conflict { conflict, .. } => &conflict.theirs,
            Region::Edited { was, .. } => was.theirs(),
        }
    }

    /// The region's text in the merge base.
    pub fn base(&self) -> &str {
        match self {
            Region::Unchanged(text) => text,
            Region::Merged { base, .. } => base,
            Region::Conflict { conflict, .. } => &conflict.base,
            Region::Edited { was, .. } => was.base(),
        }
    }

    /// The region's text in the result; `None` for an open conflict.
    pub fn result(&self) -> Option<String> {
        match self {
            Region::Unchanged(text) | Region::Merged { text, .. } | Region::Edited { text, .. } => {
                Some(text.clone())
            }
            Region::Conflict { conflict, state } => match state {
                State::Open => None,
                State::Auto(text) => Some(text.clone()),
                State::Chosen(choice) => Some(choice.apply(conflict)),
            },
        }
    }
}

/// One unmerged file's regions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileResolution {
    /// Relative to the repository root.
    pub path: PathBuf,
    pub regions: Vec<Region>,
}

impl FileResolution {
    /// The line-level merge of the three versions, every conflict open.
    pub fn new(path: PathBuf, base: &str, ours: &str, theirs: &str) -> FileResolution {
        let regions = Merge::lines(base, ours, theirs)
            .chunks
            .into_iter()
            .map(|chunk| match chunk {
                Chunk::Unchanged(text) => Region::Unchanged(text),
                Chunk::Resolved { text, base, how } => Region::Merged { text, base, how },
                Chunk::Conflict(conflict) => Region::Conflict {
                    conflict,
                    state: State::Open,
                },
            })
            .collect();
        FileResolution { path, regions }
    }

    /// Settles the open conflicts that merge cleanly word by word; returns how many.
    pub fn magic_wand(&mut self) -> usize {
        let mut settled = 0;
        for region in &mut self.regions {
            if let Region::Conflict { conflict, state } = region
                && *state == State::Open
                && let Some(text) = conflict.combine()
            {
                *state = State::Auto(text);
                settled += 1;
            }
        }
        settled
    }

    /// The line break both sides end every line with; `None` when they mix them or have none.
    fn line_break(&self) -> Option<&'static str> {
        let (mut all, mut crlf) = (0, 0);
        for side in (self.regions.iter()).flat_map(|r| [r.ours(), r.theirs()]) {
            all += side.matches('\n').count();
            crlf += side.matches("\r\n").count();
        }
        match crlf {
            _ if all == 0 => None,
            0 => Some("\n"),
            _ if crlf == all => Some("\r\n"),
            _ => None,
        }
    }

    /// `text`, put into the result, with the file's line breaks when it has one kind.
    fn put(&self, text: String) -> String {
        match self.line_break() {
            Some(end) => with_line_breaks(&text, end),
            None => text,
        }
    }

    /// Sets conflict region `index`'s state; false when it is not a conflict. Text typed as its
    /// result takes the file's line breaks.
    pub fn set(&mut self, index: usize, new: State) -> bool {
        let new = match new {
            State::Chosen(Choice::Custom(text)) => State::Chosen(Choice::Custom(self.put(text))),
            other => other,
        };
        match self.regions.get_mut(index) {
            Some(Region::Conflict { state, .. }) => {
                *state = new;
                true
            }
            _ => false,
        }
    }

    /// Indexes of the conflict regions, in order.
    pub fn conflicts(&self) -> impl Iterator<Item = usize> + '_ {
        self.regions
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r, Region::Conflict { .. }))
            .map(|(i, _)| i)
    }

    /// Indexes of the open conflict regions, in order.
    pub fn open(&self) -> impl Iterator<Item = usize> + '_ {
        self.regions
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                matches!(
                    r,
                    Region::Conflict {
                        state: State::Open,
                        ..
                    }
                )
            })
            .map(|(i, _)| i)
    }

    /// Whether `other` merges the same three versions of the file, however its conflicts were
    /// settled.
    pub fn same_versions(&self, other: &FileResolution) -> bool {
        let text = |f: &FileResolution, side: fn(&Region) -> &str| -> String {
            f.regions.iter().map(side).collect()
        };
        let sides: [fn(&Region) -> &str; 3] = [Region::ours, Region::base, Region::theirs];
        self.path == other.path
            && sides
                .iter()
                .all(|&side| text(self, side) == text(other, side))
    }

    pub fn is_resolved(&self) -> bool {
        self.open().next().is_none()
    }

    /// The file settled as its copy in the work tree is, when that has no conflict left.
    fn as_in_work_tree(&self, repo: &Repo) -> Option<FileResolution> {
        let text = match repo.filtered(&self.path).ok()? {
            true => String::from_utf8(repo.cleaned(&self.path).ok()?).ok()?,
            false => std::fs::read_to_string(repo.root().join(&self.path)).ok()?,
        };
        let settled = self.edited(&text).ok()?;
        (settled.is_resolved() && settled.stray_marker().is_none()).then_some(settled)
    }

    /// Whether the work tree's copy of the file holds something that neither git's merge nor
    /// the magic wand wrote, so that writing a result would lose it. Choices made since the
    /// file was loaded do not count. Line endings, the labels and lengths of markers, and how
    /// git grouped lines into conflicts are not compared, and a file with a filter driver is
    /// compared as its clean filter gives it, the form the versions merged are in.
    pub fn edited_by_hand(&self, repo: &Repo) -> Result<bool, git::Error> {
        let found = match repo.filtered(&self.path)? {
            true => (repo.cleaned(&self.path).ok()).and_then(|b| String::from_utf8(b).ok()),
            false => std::fs::read_to_string(repo.root().join(&self.path)).ok(),
        };
        let Some(found) = found else {
            // Removed, or no longer text.
            return Ok(true);
        };
        // The markers written here before were of git's own size, whatever is asked for.
        let sizes = [repo.marker_size(&self.path), MARKER_SIZE];
        let wrote = |file: &FileResolution| {
            sizes.into_iter().any(|size| {
                let written = file.pieces(false, size).concat();
                unlabelled(&written, size) == unlabelled(&found, size)
            })
        };
        if wrote(self) {
            return Ok(false);
        }
        let mut loaded = self.clone();
        for region in &mut loaded.regions {
            match region {
                Region::Conflict { state, .. } => *state = State::Open,
                Region::Edited { was, .. } => *region = (**was).clone(),
                Region::Unchanged(_) | Region::Merged { .. } => {}
            }
        }
        let mut wand = loaded.clone();
        wand.magic_wand();
        if wrote(&loaded) || wrote(&wand) {
            return Ok(false);
        }
        // Git's own markers group lines into conflicts its own way and may be longer than
        // seven characters: the file is as git wrote it when taking every conflict's one side,
        // then every one's other, gives the merged text with that side in each conflict. A
        // conflict git grouped wider than ours takes in the side's whole version of what
        // merged next to it.
        let lf = |text: &str| text.replace("\r\n", "\n");
        let Some(sides) = sides_of(&lf(&found)) else {
            return Ok(true);
        };
        let side = |of: fn(&Region) -> &str, merged: bool| -> String {
            let text = |region: &Region| match region {
                Region::Conflict { .. } => of(region).to_owned(),
                _ if merged => region.result().unwrap_or_default(),
                _ => of(region).to_owned(),
            };
            lf(&loaded.regions.iter().map(text).collect::<String>())
        };
        let merged = (side(Region::ours, true), side(Region::theirs, true));
        let versions = (side(Region::ours, false), side(Region::theirs, false));
        if sides == merged || sides == versions {
            return Ok(false);
        }
        // Git may have paired the lines of the versions another way.
        let by_git = repo.merged_by_git(&self.path)?;
        Ok(!(by_git.iter()).any(|written| sides_of(&lf(written)).as_ref() == Some(&sides)))
    }

    /// `result`, in the line endings the work tree's copy of the file has: git writes CRLF there
    /// when `core.autocrlf` or `core.eol` ask for it, while the versions merged are read from the
    /// index with LF. A file with a filter driver goes through its smudge filter, as git wrote
    /// the merge's result.
    pub fn result_for_work_tree(&self, repo: &Repo) -> String {
        let size = match self.open().next() {
            Some(_) => repo.marker_size(&self.path),
            None => MARKER_SIZE,
        };
        let result = self.pieces(false, size).concat();
        if repo.filtered(&self.path).unwrap_or(false)
            && let Ok(smudged) = repo.smudged(&self.path, result.as_bytes())
            && let Ok(smudged) = String::from_utf8(smudged)
        {
            return smudged;
        }
        // Line breaks git converts on checkout: the versions have none of the work tree's CRs.
        // Versions that carry their own CRs keep them as they are, mixed or not.
        if result.contains('\r') {
            return result;
        }
        match std::fs::read(repo.root().join(&self.path)) {
            Ok(found) if uses_crlf(&found) => with_line_breaks(&result, "\r\n"),
            _ => result,
        }
    }

    /// The 1-based line of the result holding a conflict marker that is not a line of either
    /// version of the file (CONFLI-8): one left in text written into a conflict's result.
    /// Only a `<<<<<<<`, `|||||||`, or `>>>>>>>` line counts, as a `=======` alone is often
    /// text. An open conflict is not looked at, and its lines are counted as our side's.
    pub fn stray_marker(&self) -> Option<usize> {
        let markers = |text: String| -> HashSet<String> {
            (text.lines())
                .filter(|line| crate::conflict::is_marker(line))
                .map(str::to_owned)
                .collect()
        };
        let ours = markers(self.regions.iter().map(Region::ours).collect());
        let theirs = markers(self.regions.iter().map(Region::theirs).collect());
        let mut line = 1;
        for region in &self.regions {
            let Some(result) = region.result() else {
                line += region.ours().lines().count();
                continue;
            };
            for found in result.lines() {
                let stray = crate::conflict::is_marker(found)
                    && !ours.contains(found)
                    && !theirs.contains(found);
                if stray {
                    return Some(line);
                }
                line += 1;
            }
        }
        None
    }

    /// The result text, with each open conflict as diff3-style markers.
    pub fn result(&self) -> String {
        self.pieces(false, MARKER_SIZE).concat()
    }

    /// The result to edit as a whole ([`Self::edited`]): each open conflict's markers have its
    /// number, so that they are told apart.
    pub fn editable(&self) -> String {
        self.pieces(true, MARKER_SIZE).concat()
    }

    /// Each region's text in the result, an open conflict's with markers of `size`,
    /// `numbered` or not, that have the file's line breaks.
    fn pieces(&self, numbered: bool, size: usize) -> Vec<String> {
        let line_break = self.line_break();
        // Whether the text before a region ends its line, as a marker starts one.
        let mut ended = true;
        let mut number = 0;
        (self.regions.iter())
            .map(|region| {
                let piece = match (region, region.result()) {
                    (Region::Conflict { conflict, .. }, None) => {
                        number += 1;
                        let label = |side: &str| match numbered {
                            true => format!("{side}, conflict {number}"),
                            false => side.to_owned(),
                        };
                        let chunks = vec![Chunk::Conflict(conflict.clone())];
                        let (ours, theirs) = (label("ours"), label("theirs"));
                        let marked = Merge { chunks }.text_with_markers_of(size, &ours, &theirs);
                        let start = if ended { "" } else { "\n" };
                        let piece = format!("{start}{marked}");
                        match line_break {
                            Some(end) => with_line_breaks(&piece, end),
                            None => piece,
                        }
                    }
                    (_, result) => result.unwrap_or_default(),
                };
                if !piece.is_empty() {
                    ended = piece.ends_with('\n');
                }
                piece
            })
            .collect()
    }

    /// The first line (from 0) of region `index` in [`Self::editable`].
    pub fn editable_line(&self, index: usize) -> usize {
        let before = self.pieces(true, MARKER_SIZE).into_iter().take(index);
        before.map(|piece| piece.matches('\n').count()).sum()
    }

    /// The file once [`Self::editable`] is edited to `text`: a conflict it changes is settled by
    /// hand, and other text it changes is a [`Region::Edited`]. An open conflict whose markers
    /// are left as they were stays open; one with only some of them gone is refused, with the
    /// line (from 0) of one that is left and why. Text added between two regions is the first's,
    /// unless that is an open conflict.
    pub fn edited(&self, text: &str) -> Result<FileResolution, (usize, String)> {
        let text = &self.put(text.to_owned());
        let pieces = self.pieces(true, MARKER_SIZE);
        let open: HashSet<usize> = self.open().collect();
        // Where each region starts, in lines.
        let mut starts = vec![0];
        let mut old: Vec<&str> = Vec::new();
        for piece in &pieces {
            old.extend(piece.split_inclusive('\n'));
            starts.push(old.len());
        }
        let new: Vec<&str> = text.split_inclusive('\n').collect();
        // The line of `new` each line of `old` is still at.
        let mut kept: Vec<Option<usize>> = vec![None; old.len()];
        for op in capture_diff_slices(Algorithm::Myers, &old, &new) {
            if let DiffOp::Equal {
                old_index,
                new_index,
                len,
            } = op
            {
                for i in 0..len {
                    kept[old_index + i] = Some(new_index + i);
                }
            }
        }
        // Where region `i` starts in `new`. Beside a line that was kept: its own first one, or
        // the last of the region before, when its own is gone (what replaced it is this
        // region's) or that is an open conflict (which nothing is added to).
        let start = |i: usize| {
            let at = starts[i];
            let first = kept.get(at).copied().flatten();
            let before = at.checked_sub(1).and_then(|last| kept[last]);
            match before {
                Some(last) if first.is_none() || open.contains(&(i - 1)) => last + 1,
                _ => kept[at..].iter().flatten().next().map_or(new.len(), |i| *i),
            }
        };
        let mut regions = Vec::new();
        for (i, region) in self.regions.iter().enumerate() {
            let from = if i == 0 { 0 } else { start(i) };
            let to = match i + 1 == self.regions.len() {
                true => new.len(),
                false => start(i + 1),
            };
            let lines = &new[from.min(to)..to];
            let text = lines.concat();
            if text == pieces[i] {
                regions.push(region.clone());
                continue;
            }
            regions.push(match region {
                Region::Conflict { conflict, .. } => {
                    if open.contains(&i) {
                        let sides = [&conflict.ours, &conflict.base, &conflict.theirs];
                        let left = lines.iter().position(|line| {
                            let line = line.trim_end_matches(['\n', '\r']);
                            (line == "=======" || crate::conflict::is_marker(line))
                                && !sides.iter().any(|side| side.lines().any(|l| l == line))
                        });
                        if let Some(left) = left {
                            let why = "a conflict is settled once all its markers are gone, and \
                                       left open with all of them and nothing changed between them";
                            return Err((from + left, why.to_owned()));
                        }
                    }
                    Region::Conflict {
                        conflict: conflict.clone(),
                        state: State::Chosen(Choice::Custom(text)),
                    }
                }
                Region::Edited { was, .. } if was.result().as_ref() == Some(&text) => {
                    (**was).clone()
                }
                Region::Edited { was, .. } => Region::Edited {
                    was: was.clone(),
                    text,
                },
                Region::Merged { .. } => Region::Edited {
                    was: Box::new(region.clone()),
                    text,
                },
                Region::Unchanged(was) => {
                    // Only the lines from the first changed to the last.
                    let was: Vec<&str> = was.split_inclusive('\n').collect();
                    let same = |(a, b): &(&&str, &&str)| a == b;
                    let top = was.iter().zip(lines).take_while(same).count();
                    let (was_left, left) = (&was[top..], &lines[top..]);
                    let end = (was_left.iter().rev().zip(left.iter().rev()))
                        .take_while(same)
                        .count();
                    let (was_middle, bottom) = was_left.split_at(was_left.len() - end);
                    if top > 0 {
                        regions.push(Region::Unchanged(was[..top].concat()));
                    }
                    regions.push(Region::Edited {
                        was: Box::new(Region::Unchanged(was_middle.concat())),
                        text: left[..left.len() - end].concat(),
                    });
                    if end > 0 {
                        regions.push(Region::Unchanged(bottom.concat()));
                    }
                    continue;
                }
            });
        }
        Ok(FileResolution {
            path: self.path.clone(),
            regions,
        })
    }
}

/// A conflict's position: a file of the session and a region of that file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor {
    pub file: usize,
    pub region: usize,
}

/// Every unmerged file of a merge, rebase, cherry-pick, or revert.
#[derive(Debug, Clone, Default)]
pub struct Session {
    pub files: Vec<FileResolution>,
    /// Unmerged files that are not a three-way text merge (CONFLI-7), with the reason.
    pub other: Vec<(PathBuf, git::Error)>,
}

impl Session {
    /// The repository's unmerged files, from their index stages.
    pub fn load(repo: &Repo) -> Result<Session, git::Error> {
        let mut session = Session::default();
        let unmerged = repo.unmerged()?;
        let left = match unmerged.is_empty() {
            true => None,
            false => repo.not_resolved_before(),
        };
        for path in unmerged {
            match repo.stages(&path) {
                Ok(s) => {
                    let before = left.as_ref().is_some_and(|left| !left.contains(&path));
                    let file = FileResolution::new(path, &s.base, &s.ours, &s.theirs);
                    let as_before = before.then(|| file.as_in_work_tree(repo)).flatten();
                    session.files.push(as_before.unwrap_or(file));
                }
                Err(error) => session.other.push((path, error)),
            }
        }
        Ok(session)
    }

    /// The magic wand over every file; returns how many conflicts it settled.
    pub fn magic_wand(&mut self) -> usize {
        self.files.iter_mut().map(FileResolution::magic_wand).sum()
    }

    /// The conflicts still open in the text files.
    pub fn open_count(&self) -> usize {
        self.files.iter().map(|f| f.open().count()).sum()
    }

    /// What is left to resolve: the open conflicts, and one for each file that is not a text
    /// merge.
    pub fn left(&self) -> usize {
        self.open_count() + self.other.len()
    }

    fn open_cursors(&self) -> impl DoubleEndedIterator<Item = Cursor> + '_ {
        self.files.iter().enumerate().flat_map(|(file, f)| {
            f.open()
                .map(move |region| Cursor { file, region })
                .collect::<Vec<_>>()
        })
    }

    fn all_cursors(&self) -> impl DoubleEndedIterator<Item = Cursor> + '_ {
        self.files.iter().enumerate().flat_map(|(file, f)| {
            f.conflicts()
                .map(move |region| Cursor { file, region })
                .collect::<Vec<_>>()
        })
    }

    /// The first open conflict after `from` (from the start when `None`), wrapping around.
    pub fn next_open(&self, from: Option<Cursor>) -> Option<Cursor> {
        after(|| self.open_cursors(), from)
    }

    /// The last open conflict before `from` (from the end when `None`), wrapping around.
    pub fn previous_open(&self, from: Option<Cursor>) -> Option<Cursor> {
        before(|| self.open_cursors(), from)
    }

    /// As [`Session::next_open`], stepping through every conflict, settled ones too.
    pub fn next_any(&self, from: Option<Cursor>) -> Option<Cursor> {
        after(|| self.all_cursors(), from)
    }

    /// As [`Session::previous_open`], stepping through every conflict, settled ones too.
    pub fn previous_any(&self, from: Option<Cursor>) -> Option<Cursor> {
        before(|| self.all_cursors(), from)
    }
}

/// The first of `cursors` after `from`, else the first.
fn after<I: Iterator<Item = Cursor>>(
    cursors: impl Fn() -> I,
    from: Option<Cursor>,
) -> Option<Cursor> {
    let next = from.and_then(|from| cursors().find(|c| *c > from));
    next.or_else(|| cursors().next())
}

/// The last of `cursors` before `from`, else the last.
fn before<I: DoubleEndedIterator<Item = Cursor>>(
    cursors: impl Fn() -> I,
    from: Option<Cursor>,
) -> Option<Cursor> {
    let previous = from.and_then(|from| cursors().rev().find(|c| *c < from));
    previous.or_else(|| cursors().next_back())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflicts_resolve_to_either_side_whatever_their_markers() {
        let sides = |text: &str| sides_of(text);
        let both = |ours: &str, theirs: &str| Some((ours.to_owned(), theirs.to_owned()));
        let text = "a\n<<<<<<< HEAD\nx\n||||||| base\nb\n=======\ny\n>>>>>>> topic\nz\n";
        assert_eq!(sides(text), both("a\nx\nz\n", "a\ny\nz\n"));
        // Longer markers; a shorter one inside is text.
        let text = "<<<<<<<<<\nx\n=======\n=========\ny\n>>>>>>>>> t\n";
        assert_eq!(sides(text), both("x\n=======\n", "y\n"));
        // A lone separator outside a conflict is text.
        assert_eq!(sides("h\n=======\n"), both("h\n=======\n", "h\n=======\n"));
        assert_eq!(sides("<<<<<<< a\nx\n=======\n"), None);
    }

    fn conflict() -> Conflict {
        Conflict {
            base: "b\n".into(),
            ours: "o\n".into(),
            theirs: "t\n".into(),
        }
    }

    #[test]
    fn choices_apply() {
        let c = conflict();
        assert_eq!(Choice::Ours.apply(&c), "o\n");
        assert_eq!(Choice::Theirs.apply(&c), "t\n");
        assert_eq!(Choice::OursThenTheirs.apply(&c), "o\nt\n");
        assert_eq!(Choice::TheirsThenOurs.apply(&c), "t\no\n");
        assert_eq!(Choice::Base.apply(&c), "b\n");
        assert_eq!(Choice::Custom("x\n".into()).apply(&c), "x\n");
        // At the end of a file without a final newline, both sides stay on their own lines.
        let c = Conflict {
            base: String::new(),
            ours: "o".into(),
            theirs: "t".into(),
        };
        assert_eq!(Choice::OursThenTheirs.apply(&c), "o\nt");
        assert_eq!(joined("", "t"), "t");
        assert_eq!(joined("o\r\np", "t"), "o\r\np\r\nt");
    }

    #[test]
    fn regions_show_each_version() {
        let f = FileResolution::new("f".into(), "a\nb\nc\nd\n", "A\nb\nc\nX\n", "a\nb\nC\nY\n");
        let panes: Vec<_> = f
            .regions
            .iter()
            .map(|r| (r.ours(), r.base(), r.theirs(), r.result()))
            .collect();
        assert_eq!(
            panes,
            [
                ("A\n", "a\n", "a\n", Some("A\n".into())),
                ("b\n", "b\n", "b\n", Some("b\n".into())),
                ("c\nX\n", "c\nd\n", "C\nY\n", None),
            ]
        );
        let f = FileResolution::new("f".into(), "a\n", "a\n", "z\n");
        assert_eq!((f.regions[0].ours(), f.regions[0].theirs()), ("a\n", "z\n"));
    }

    #[test]
    fn wand_choose_and_revert() {
        let mut f = FileResolution::new(
            "f".into(),
            "a b c\nx = 1\nend\n",
            "A b c\nx = 2\nend\n",
            "a b C\nx = 3\nend\n",
        );
        assert_eq!(f.conflicts().count(), 1);
        // The word-level change and the real conflict touch, so they are one line region:
        // the wand can't settle it.
        assert_eq!(f.magic_wand(), 0);

        let mut f = FileResolution::new(
            "f".into(),
            "a b c\nkeep\nx = 1\n",
            "A b c\nkeep\nx = 2\n",
            "a b C\nkeep\nx = 3\n",
        );
        assert_eq!(f.open().count(), 2);
        assert_eq!(f.magic_wand(), 1);
        assert_eq!(f.open().count(), 1);
        assert!(!f.is_resolved());
        assert_eq!(
            f.result(),
            "A b C\nkeep\n<<<<<<< ours\nx = 2\n||||||| base\nx = 1\n=======\nx = 3\n>>>>>>> theirs\n"
        );

        let open = f.open().next().unwrap();
        assert!(f.set(open, State::Chosen(Choice::Theirs)));
        assert!(f.is_resolved());
        assert_eq!(f.result(), "A b C\nkeep\nx = 3\n");

        // Reverting the wand's result reopens the conflict.
        let first = f.conflicts().next().unwrap();
        assert!(f.set(first, State::Open));
        assert_eq!(f.open().count(), 1);
        assert!(!f.set(1, State::Open), "region 1 is unchanged text");
    }

    #[test]
    fn markers_left_in_a_result_are_found() {
        // The file's own marker-like lines, on both sides, are not stray.
        let mut f = FileResolution::new(
            "f".into(),
            ">>>>>>> kept\nx = 1\nkeep\ny = 1\n",
            ">>>>>>> kept\nx = 2\nkeep\ny = 2\n",
            ">>>>>>> kept\nx = 3\nkeep\ny = 3\n",
        );
        let (first, second) = {
            let mut conflicts = f.conflicts();
            (conflicts.next().unwrap(), conflicts.next().unwrap())
        };
        let text = |text: &str| State::Chosen(Choice::Custom(text.into()));
        f.set(first, State::Chosen(Choice::Ours));
        f.set(second, text("<<<<<<< ours\ny = 2\n=======\n"));
        assert_eq!(f.stray_marker(), Some(4));
        // Counted as our side while the first is open.
        f.set(first, State::Open);
        assert_eq!(f.stray_marker(), Some(4));
        f.set(second, text("y = 2\n=======\n"));
        assert_eq!(f.stray_marker(), None, "a separator alone is text");
        f.set(second, text("y = 2\n>>>>>>> kept\n"));
        assert_eq!(f.stray_marker(), None, "a line the versions have");
    }

    #[test]
    fn session_steps_through_open_conflicts_across_files() {
        let file =
            |name: &str| FileResolution::new(name.into(), "1\n-\n2\n", "a\n-\nb\n", "c\n-\nd\n");
        let mut s = Session {
            files: vec![file("x"), file("y")],
            other: Vec::new(),
        };
        assert_eq!(s.open_count(), 4);
        let at = |file, region| Some(Cursor { file, region });
        assert_eq!(s.next_open(None), at(0, 0));
        assert_eq!(s.next_open(at(0, 0)), at(0, 2));
        assert_eq!(s.next_open(at(0, 2)), at(1, 0));
        assert_eq!(s.next_open(at(1, 2)), at(0, 0), "wraps to the start");
        assert_eq!(s.previous_open(None), at(1, 2));
        assert_eq!(s.previous_open(at(1, 0)), at(0, 2));
        assert_eq!(s.previous_open(at(0, 0)), at(1, 2), "wraps to the end");

        s.files[0].set(2, State::Chosen(Choice::Ours));
        assert_eq!(s.next_open(at(0, 0)), at(1, 0), "skips settled conflicts");
        assert_eq!(s.magic_wand(), 0);
        for f in &mut s.files {
            for i in f.conflicts().collect::<Vec<_>>() {
                f.set(i, State::Chosen(Choice::Base));
            }
        }
        assert_eq!(s.next_open(None), None);
        assert_eq!(s.previous_open(at(0, 0)), None);
        // Settled ones are still stepped through.
        assert_eq!(s.next_any(None), at(0, 0));
        assert_eq!(s.next_any(at(0, 2)), at(1, 0));
        assert_eq!(s.next_any(at(1, 2)), at(0, 0), "wraps to the start");
        assert_eq!(s.previous_any(None), at(1, 2));
        assert_eq!(s.previous_any(at(1, 0)), at(0, 2));
        assert_eq!(s.previous_any(at(0, 0)), at(1, 2), "wraps to the end");
    }

    #[test]
    fn the_result_takes_the_work_tree_files_line_endings() {
        let dir = tempfile::tempdir().unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(init.success());
        let repo = Repo::discover(dir.path()).unwrap();
        let mut file = FileResolution::new("f".into(), "1\nk\n", "a\nk\n", "c\nk\n");
        file.set(0, State::Chosen(Choice::Ours));
        assert_eq!(file.result(), "a\nk\n");

        std::fs::write(
            dir.path().join("f"),
            "<<<<<<< ours\r\na\r\n=======\r\nc\r\n",
        )
        .unwrap();
        assert_eq!(file.result_for_work_tree(&repo), "a\r\nk\r\n");

        std::fs::write(dir.path().join("f"), "<<<<<<< ours\na\n=======\nc\n").unwrap();
        assert_eq!(file.result_for_work_tree(&repo), "a\nk\n");

        std::fs::remove_file(dir.path().join("f")).unwrap();
        assert_eq!(file.result_for_work_tree(&repo), "a\nk\n", "no file yet");

        // Versions with their own CRs keep them, line by line: a file mixing line breaks is
        // not made all CRLF.
        let mut mixed = FileResolution::new("f".into(), "1\r\nk\n", "a\r\nk\n", "c\r\nk\n");
        mixed.set(0, State::Chosen(Choice::Ours));
        std::fs::write(
            dir.path().join("f"),
            "<<<<<<< ours\r\na\r\n=======\r\nc\r\nk\n",
        )
        .unwrap();
        assert_eq!(mixed.result_for_work_tree(&repo), "a\r\nk\n");
    }

    #[test]
    fn text_put_in_a_result_takes_the_files_line_breaks() {
        let file = |end: &str| {
            let text = |b: &str| format!("a\n{b}\nc\n").replace('\n', end);
            FileResolution::new("f".into(), &text("b"), &text("x"), &text("y"))
        };
        let typed = |text: &str| State::Chosen(Choice::Custom(text.into()));

        let mut crlf = file("\r\n");
        let marked = "a\n<<<<<<< ours\nx\n||||||| base\nb\n=======\ny\n>>>>>>> theirs\nc\n";
        assert_eq!(crlf.result(), marked.replace('\n', "\r\n"));
        assert_eq!(crlf.edited(&crlf.editable()), Ok(crlf.clone()));
        let edited = crlf.edited("a\r\np\nq\r\nc\r\nd\n").unwrap();
        assert_eq!(edited.result(), "a\r\np\r\nq\r\nc\r\nd\r\n");
        assert!(crlf.set(1, typed("p\nq\r\n")));
        assert_eq!(crlf.result(), "a\r\np\r\nq\r\nc\r\n");

        let mut lf = file("\n");
        assert!(lf.set(1, typed("p\r\nq\n")));
        assert_eq!(lf.result(), "a\np\nq\nc\n");

        // With both kinds in the file, what is typed is left as it is.
        let mut mixed = FileResolution::new("f".into(), "a\r\nb\n", "a\r\nx\n", "a\r\ny\n");
        assert!(mixed.set(1, typed("p\r\nq\n")));
        assert_eq!(mixed.result(), "a\r\np\r\nq\n");
    }

    /// Two conflicts with a change of theirs before them, and text around each.
    fn file() -> FileResolution {
        let text = |a: &str, x: &str, y: &str| {
            format!("one\n{a}\nthree\nfour\n{x}\nfive\nsix\n{y}\nseven\n")
        };
        let base = text("two", "x", "y");
        let theirs = text("2", "xt", "yt");
        FileResolution::new("a".into(), &base, &text("two", "xo", "yo"), &theirs)
    }

    fn edit(file: &FileResolution, text: &str) -> FileResolution {
        file.edited(text).unwrap()
    }

    #[test]
    fn the_whole_result_is_edited() {
        let file = file();
        let text = file.editable();
        assert_eq!(text.matches("conflict 1").count(), 2, "{text}");
        assert_eq!(text.matches("conflict 2").count(), 2);
        assert_eq!(file.edited(&text).as_ref(), Ok(&file));
        let line = file.editable_line(file.open().next().unwrap());
        assert_eq!(text.lines().nth(line), Some("<<<<<<< ours, conflict 1"));

        // The first conflict is settled, and text away from any changed.
        let first = &text[text.find("<<<<<<<").unwrap()..text.find("five").unwrap()];
        let settled = text
            .replace(first, "x!\nand\n")
            .replace("one\n2\n", "one\nTWO\n")
            .replace("seven\n", "seven\neight\n");
        let edited = edit(&file, &settled);
        assert_eq!(edited.open().count(), 1);
        assert_eq!(
            edited.editable(),
            settled.replace("conflict 2", "conflict 1")
        );
        assert!(edited.same_versions(&file));
        let settled_as = edited.regions.iter().find_map(|r| match r {
            Region::Conflict { state, .. } => Some(state.clone()),
            _ => None,
        });
        let custom = Choice::Custom("x!\nand\n".into());
        assert_eq!(settled_as, Some(State::Chosen(custom)));

        // Of unchanged text, only the lines changed are apart from the rest.
        let added = edited.regions.last().unwrap();
        let was = Box::new(Region::Unchanged(String::new()));
        let text = "eight\n".into();
        assert_eq!(*added, Region::Edited { was, text });

        // Put back, a region is what it was.
        let back = edited.editable().replace("one\nTWO\n", "one\n2\n");
        let back = edit(&edited, &back);
        assert_eq!(back.regions[..2], file.regions[..2]);
        // Text removed over several regions.
        assert_eq!(edit(&back, "all\n").editable(), "all\n");
        assert!(edit(&back, "").is_resolved());
    }

    #[test]
    fn text_added_beside_an_open_conflict_leaves_it_open() {
        let file = file();
        let text = file.editable();
        let beside = (text.replace(
            "<<<<<<< ours, conflict 1",
            "above\n<<<<<<< ours, conflict 1",
        ))
        .replace(
            ">>>>>>> theirs, conflict 1",
            ">>>>>>> theirs, conflict 1\nbelow",
        );
        let edited = edit(&file, &beside);
        assert_eq!(edited.open().count(), 2);
        assert_eq!(edited.editable(), beside);
    }

    #[test]
    fn a_conflict_with_some_of_its_markers_left_is_refused() {
        let file = file();
        let text = file.editable();
        let (line, why) = file.edited(&text.replacen("=======\n", "", 1)).unwrap_err();
        assert_eq!(text.lines().nth(line), Some("<<<<<<< ours, conflict 1"));
        assert!(why.starts_with("a conflict is settled once all its markers are gone"));
        // Changed between its markers.
        assert!(file.edited(&text.replacen("xo\n", "xo!\n", 1)).is_err());
    }
}
