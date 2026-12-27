//! What names lines of the work tree stays on them through the edits made to their files: findings
//! (AGENT-6), the steps of a tour (AGENT-5), and the options of a question (AGENT-4).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use detente_core::command::{Answer, Lines, Place, TourStatus};
use detente_core::line_shift::{LineShift, Trail, Version};
use gpui::{AppContext as _, Context, Task};

use crate::questions::Asked;
use crate::tours::Touring;
use crate::workspace::Workspace;

use super::Found;

/// How often the files are looked at.
const EVERY: Duration = Duration::from_secs(1);

/// A file as the lines held in it are of it.
#[derive(Clone)]
struct Seen {
    /// Its size and modification time. None for one whose conflicts a view shows, where the lines are
    /// those of the result.
    stamp: Option<(u64, SystemTime)>,
    text: Version,
}

/// What has lines in a file.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Holder {
    Finding(u64),
    /// A step of a tour, by the tour's id.
    Step(u64, usize),
    /// A highlight of such a step.
    Mark(u64, usize, usize),
    /// An option of a question, by the question's id.
    Choice(u64, usize),
}

/// The files whose lines are held.
#[derive(Default)]
pub(crate) struct Followed {
    files: HashMap<PathBuf, Seen>,
    /// Where the lines of each were.
    trails: HashMap<Holder, Trail>,
    /// Whether they are looked at every [`EVERY`].
    looking: bool,
}

/// The file `place` is in, when that is the work tree's.
fn file_of(place: &Place) -> Option<PathBuf> {
    (place.rev.is_none() && place.pull.is_none()).then(|| place.repo.join(&place.path))
}

/// The lines of the work tree's files that `findings` have, and those of `tours` and `questions`
/// that are not over, each with its file.
fn held<'a>(
    findings: &'a mut [Found],
    tours: &'a mut [Touring],
    questions: &'a mut [Asked],
) -> Vec<(Holder, PathBuf, &'a mut Lines)> {
    let mut held = Vec::new();
    for found in findings {
        let place = &mut found.finding.place;
        let lines = file_of(place).zip(place.lines.as_mut());
        held.extend(lines.map(|(file, lines)| (Holder::Finding(found.id), file, lines)));
    }
    let tours = (tours.iter_mut()).filter(|tour| tour.status == TourStatus::Pending);
    for tour in tours {
        for (at, step) in tour.steps.iter_mut().enumerate() {
            let Some(file) = file_of(&step.place) else {
                continue;
            };
            let lines = step.place.lines.as_mut();
            held.extend(lines.map(|lines| (Holder::Step(tour.id, at), file.clone(), lines)));
            let marks = step.highlights.iter_mut().enumerate();
            held.extend(marks.map(|(i, mark)| {
                let holder = Holder::Mark(tour.id, at, i);
                (holder, file.clone(), &mut mark.lines)
            }));
        }
    }
    let questions = (questions.iter_mut()).filter(|asked| asked.answer == Answer::Pending);
    for asked in questions {
        for (i, option) in asked.question.options.iter_mut().enumerate() {
            let Some(place) = &mut option.anchor else {
                continue;
            };
            let lines = file_of(place).zip(place.lines.as_mut());
            held.extend(lines.map(|(file, lines)| (Holder::Choice(asked.id, i), file, lines)));
        }
    }
    held
}

/// A file read again: how it is, and what it was before with the edit made since.
struct Again {
    file: PathBuf,
    now: Seen,
    before: Option<(Version, LineShift)>,
}

impl Again {
    /// Reads `file`, `seen` before, or takes `shown`, the result of its conflicts. `None` when it is
    /// as it was, or can not be read.
    fn read(file: PathBuf, seen: Option<Seen>, shown: Option<String>) -> Option<Again> {
        let (stamp, text) = match shown {
            Some(text) => (None, text),
            None => {
                let meta = std::fs::metadata(&file).ok()?;
                let stamp = meta.modified().ok().map(|at| (meta.len(), at));
                let same = |seen: &Seen| stamp.is_some() && seen.stamp == stamp;
                if seen.as_ref().is_some_and(same) {
                    return None;
                }
                (stamp, std::fs::read_to_string(&file).ok()?)
            }
        };
        let text = Version::of(text);
        if stamp.is_none() && seen.as_ref().is_some_and(|seen| seen.text == text) {
            return None;
        }
        let before = seen.map(|seen| {
            let shift = seen.text.shift_to(&text);
            (seen.text, shift)
        });
        let now = Seen { stamp, text };
        Some(Again { file, now, before })
    }
}

impl Workspace {
    /// Moves the lines held to where the edits made to their files since the last look took them.
    /// The task ends once that is done.
    pub(crate) fn follow_lines(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let held = held(&mut self.findings, &mut self.tours, &mut self.questions);
        let (holders, files): (HashSet<Holder>, HashSet<PathBuf>) = held
            .into_iter()
            .map(|(holder, file, _)| (holder, file))
            .unzip();
        self.followed.files.retain(|file, _| files.contains(file));
        self.followed
            .trails
            .retain(|holder, _| holders.contains(holder));
        if files.is_empty() {
            return Task::ready(());
        }
        let seen = |file: PathBuf| {
            let shown = crate::conflicts::text_shown(&file, cx);
            (self.followed.files.get(&file).cloned(), shown, file)
        };
        let files: Vec<_> = files.into_iter().map(seen).collect();
        let reading = cx.background_spawn(async move {
            let files = files.into_iter();
            (files.filter_map(|(seen, shown, file)| Again::read(file, seen, shown)))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                for again in read {
                    this.move_lines(again, cx);
                }
            });
        })
    }

    fn move_lines(&mut self, again: Again, cx: &mut Context<Self>) {
        let Again { file, now, before } = again;
        // Unless another look at it was done first.
        let known = self.followed.files.get(&file).map(|seen| &seen.text);
        let was = before.as_ref().map(|(text, _)| text);
        if known != was {
            return;
        }
        if let Some((was, shift)) = before {
            // Those of lines that are all gone from `was`.
            let mut others: Vec<(Version, LineShift)> = vec![(was.clone(), shift)];
            let mut shift = |from: &Version| {
                let known = others.iter().find(|(had, _)| had == from);
                known.map(|(_, shift)| shift.clone()).unwrap_or_else(|| {
                    let shift = from.shift_to(&now.text);
                    others.push((from.clone(), shift.clone()));
                    shift
                })
            };
            let held = held(&mut self.findings, &mut self.tours, &mut self.questions);
            for (holder, _, lines) in held.into_iter().filter(|(_, of, _)| *of == file) {
                let trail = self.followed.trails.entry(holder).or_default();
                *lines = trail.follow(&was, *lines, &now.text, &mut shift);
            }
            cx.notify();
        }
        self.followed.files.insert(file, now);
    }

    /// Looks at the files for edits for as long as lines are held in any.
    pub(crate) fn watch_lines(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.followed.looking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let look = this.update(cx, |this, cx| {
                    let held = held(&mut this.findings, &mut this.tours, &mut this.questions);
                    this.followed.looking = !held.is_empty();
                    this.followed.looking.then(|| this.follow_lines(cx))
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
