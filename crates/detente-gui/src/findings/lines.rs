//! Findings of the work tree stay on their lines through the edits made to their files (AGENT-6).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use detente_core::command::{Lines, Place};
use detente_core::line_shift::{LineShift, Trail, Version};
use gpui::{AppContext as _, Context, Task};

use crate::workspace::Workspace;

/// How often the files with findings are looked at.
const EVERY: Duration = Duration::from_secs(1);

/// A file as the lines of its findings are of it.
#[derive(Clone)]
struct Seen {
    /// Its size and modification time.
    stamp: Option<(u64, SystemTime)>,
    text: Version,
}

/// The files the window's findings are about.
#[derive(Default)]
pub(crate) struct Followed {
    files: HashMap<PathBuf, Seen>,
    /// Where each finding's lines were, by its id.
    trails: HashMap<u64, Trail>,
    /// Whether they are looked at every [`EVERY`].
    looking: bool,
}

/// The file `place` is in, when that is the work tree's.
fn file_of(place: &Place) -> Option<PathBuf> {
    (place.rev.is_none() && place.pull.is_none()).then(|| place.repo.join(&place.path))
}

/// The file `place` has lines of, when that is the work tree's.
fn followed(place: &Place) -> Option<PathBuf> {
    file_of(place).filter(|_| place.lines.is_some())
}

/// A file read again: how it is, and what it was before with the edit made since.
struct Again {
    file: PathBuf,
    now: Seen,
    before: Option<(Version, LineShift)>,
}

impl Again {
    /// Reads `file`, `seen` before. `None` when it is as it was, or can not be read.
    fn read(file: PathBuf, seen: Option<Seen>) -> Option<Again> {
        let meta = std::fs::metadata(&file).ok()?;
        let stamp = meta.modified().ok().map(|at| (meta.len(), at));
        let same = |seen: &Seen| stamp.is_some() && seen.stamp == stamp;
        if seen.as_ref().is_some_and(same) {
            return None;
        }
        let text = Version::of(std::fs::read_to_string(&file).ok()?);
        let before = seen.map(|seen| {
            let shift = seen.text.shift_to(&text);
            (seen.text, shift)
        });
        let now = Seen { stamp, text };
        Some(Again { file, now, before })
    }
}

impl Workspace {
    /// Moves the findings to where the edits made to their files since the last look took their
    /// lines. The task ends once that is done.
    pub(crate) fn follow_findings(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let places = self.findings.iter().map(|found| &found.finding.place);
        let files: HashSet<PathBuf> = places.filter_map(followed).collect();
        self.followed.files.retain(|file, _| files.contains(file));
        let found = |id: &u64| self.findings.iter().any(|found| found.id == *id);
        self.followed.trails.retain(|id, _| found(id));
        if files.is_empty() {
            return Task::ready(());
        }
        let seen = |file: PathBuf| (self.followed.files.get(&file).cloned(), file);
        let files: Vec<_> = files.into_iter().map(seen).collect();
        let reading = cx.background_spawn(async move {
            let files = files.into_iter();
            (files.filter_map(|(seen, file)| Again::read(file, seen))).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                for again in read {
                    this.move_findings(again, cx);
                }
            });
        })
    }

    fn move_findings(&mut self, again: Again, cx: &mut Context<Self>) {
        let Again { file, now, before } = again;
        // Unless another look at it was done first.
        let known = self.followed.files.get(&file).map(|seen| &seen.text);
        let was = before.as_ref().map(|(text, _)| text);
        if known != was {
            return;
        }
        if let Some((was, shift)) = before {
            // Those of findings whose lines are all gone from `was`.
            let mut others: Vec<(Version, LineShift)> = vec![(was.clone(), shift)];
            let mut shift = |from: &Version| {
                let known = others.iter().find(|(had, _)| had == from);
                known.map(|(_, shift)| shift.clone()).unwrap_or_else(|| {
                    let shift = from.shift_to(&now.text);
                    others.push((from.clone(), shift.clone()));
                    shift
                })
            };
            for found in &mut self.findings {
                let place = &mut found.finding.place;
                if followed(place).as_ref() == Some(&file)
                    && let Some(lines) = &mut place.lines
                {
                    let trail = self.followed.trails.entry(found.id).or_default();
                    *lines = trail.follow(&was, *lines, &now.text, &mut shift);
                }
            }
            cx.notify();
        }
        self.followed.files.insert(file, now);
    }

    /// Looks at the files of findings for edits for as long as there are any.
    pub(super) fn watch_findings(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.followed.looking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let look = this.update(cx, |this, cx| {
                    let mut places = this.findings.iter().map(|found| &found.finding.place);
                    this.followed.looking = places.any(|place| followed(place).is_some());
                    this.followed.looking.then(|| this.follow_findings(cx))
                });
                let Ok(Some(look)) = look else {
                    return;
                };
                look.await;
                cx.background_executor().timer(EVERY).await;
            }
        })
        .detach();
    }

    /// Refuses `lines` for a finding at `place` when its file, as last looked at, does not have
    /// them.
    pub(super) fn check_moved(&self, place: &Place, lines: Lines) -> Result<(), String> {
        let seen = file_of(place).and_then(|file| self.followed.files.get(&file));
        match seen {
            Some(seen) => lines.check(&seen.text.text, &place.path.display().to_string()),
            None => Ok(()),
        }
    }
}
