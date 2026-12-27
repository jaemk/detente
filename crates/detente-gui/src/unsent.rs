//! Text written and not sent or saved, kept on disk as it is typed and given back after a crash
//! (ARCH-5): each view and window says what its boxes hold, and a new one asks for what was left
//! where it is. A window closed or an app quit as usual leaves nothing: it asked first. One the
//! system ends, as when the user logs out, leaves all of it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use detente_core::command::Message;
use detente_core::github::Repository;
use detente_core::recent::Reopen;
use detente_core::unsent::{self, CommentEdit, PullText, TextsEdit, Unsent};
use gpui::{App, AppContext as _, Context, EntityId, Global, PromptLevel, Window};

use crate::workspace::{NoticeMore, Workspace};

/// How long after a change the texts are written.
const WRITE_AFTER: Duration = Duration::from_millis(500);

/// The texts and their file. Only the app sets it (`init`); in tests nothing is kept unless a
/// test sets one.
struct Texts {
    path: PathBuf,
    /// Those of the last run not given back yet.
    left: Vec<Unsent>,
    /// Those in the boxes now, by the view or window they are in.
    live: BTreeMap<u64, Vec<Unsent>>,
    /// Whether a write is waiting or under way.
    writing: bool,
    /// What the first window says of the last run.
    notice: Option<(String, Vec<NoticeMore>)>,
    /// Whether the user was asked about those in the boxes, as the app is about to quit.
    settled: bool,
}

impl Global for Texts {}

impl Texts {
    fn all(&self) -> Vec<Unsent> {
        (self.left.iter())
            .chain(self.live.values().flatten())
            .cloned()
            .collect()
    }
}

/// Keeps texts in the user's directory, and reads what the last run left there and in its crash
/// log.
pub fn init(cx: &mut App) {
    if let Some(path) = unsent::path() {
        init_at(path, detente_core::crash::path(), cx);
    }
}

/// Keeps texts in the file at `path`; the last run's panics are in the file at `log`.
pub fn init_at(path: PathBuf, log: Option<PathBuf>, cx: &mut App) {
    let mut left = unsent::load(&path);
    left.retain(|unsent| !unsent.is_saved());
    let crashed = log.filter(|log| detente_core::crash::ended(log));
    let notice = last_run(&left, crashed);
    cx.set_global(Texts {
        path,
        left,
        live: BTreeMap::new(),
        writing: false,
        notice,
        settled: false,
    });
    cx.on_app_quit(|cx| {
        let texts = cx.global::<Texts>();
        match texts.settled {
            true => save(&texts.path, &texts.left),
            false => save(&texts.path, &texts.all()),
        }
        async {}
    })
    .detach();
}

/// What there is to say of the last run: that it crashed, when its log is at `crashed`, and where
/// what it `left` is.
fn last_run(left: &[Unsent], crashed: Option<PathBuf>) -> Option<(String, Vec<NoticeMore>)> {
    let kept = (!left.is_empty()).then(|| {
        format!(
            "What you had not {} is kept for {}, and is back when you open it.",
            unsent::undone(left),
            unsent::places(left)
        )
    });
    let quit = (crashed.is_some()).then(|| "detente quit unexpectedly.".to_owned());
    let said: Vec<String> = quit.into_iter().chain(kept).collect();
    (!said.is_empty()).then(|| {
        let more = [NoticeMore::OpenKept, NoticeMore::DropKept];
        let more = more.into_iter().chain(crashed.map(NoticeMore::Log));
        (said.join(" "), more.collect())
    })
}

/// Says that the user was asked about what is in the boxes, and that the app is about to quit.
pub(crate) fn settled(cx: &mut App) {
    if cx.has_global::<Texts>() {
        cx.global_mut::<Texts>().settled = true;
    }
}

fn save(path: &Path, unsent: &[Unsent]) {
    if let Err(error) = unsent::save(path, unsent) {
        log::warn!("could not keep the text not sent: {error}");
    }
}

/// Has `now` kept as what the boxes of `owner` hold, in place of what they held.
pub(crate) fn hold(owner: EntityId, now: Vec<Unsent>, cx: &mut App) {
    let Some(texts) = cx.try_global::<Texts>() else {
        return;
    };
    let owner = owner.as_u64();
    if texts.live.get(&owner).map_or(&[][..], Vec::as_slice) == now {
        return;
    }
    let texts = cx.global_mut::<Texts>();
    // It went on without a window, and has one again.
    texts.settled &= now.is_empty();
    match now.is_empty() {
        true => texts.live.remove(&owner),
        false => texts.live.insert(owner, now),
    };
    write_later(cx);
}

/// Writes the texts shortly, off the UI thread, and again when they change meanwhile.
fn write_later(cx: &mut App) {
    if std::mem::replace(&mut cx.global_mut::<Texts>().writing, true) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(WRITE_AFTER).await;
            let (path, all) = cx.update(|cx| {
                let texts = cx.global::<Texts>();
                (texts.path.clone(), texts.all())
            });
            let written = all.clone();
            cx.background_spawn(async move { save(&path, &written) })
                .await;
            let done = cx.update(|cx| {
                let texts = cx.global_mut::<Texts>();
                texts.writing = texts.all() != all;
                !texts.writing
            });
            if done {
                break;
            }
        }
    })
    .detach();
}

/// What the last run left that `wanted` picks, which is given back once.
fn take<T>(wanted: impl Fn(&Unsent) -> Option<T>, cx: &mut App) -> Option<T> {
    let left = &cx.try_global::<Texts>()?.left;
    let (index, found) =
        (left.iter().enumerate()).find_map(|(i, unsent)| Some((i, wanted(unsent)?)))?;
    cx.global_mut::<Texts>().left.remove(index);
    write_later(cx);
    Some(found)
}

/// What was left in the boxes of issue `number` of the repository of the work tree `root`: the
/// comment, the title and description, and the edit of a comment.
pub(crate) fn take_issue(
    root: &Path,
    number: u64,
    cx: &mut App,
) -> Option<(String, Option<TextsEdit>, Option<CommentEdit>)> {
    take(
        |unsent| match unsent {
            Unsent::Issue {
                root: r,
                number: n,
                text,
                texts,
                edit,
            } if r == root && *n == number => Some((text.clone(), texts.clone(), edit.clone())),
            _ => None,
        },
        cx,
    )
}

/// The title and description left in the form for a pull request from the work tree `root`.
pub(crate) fn take_new_pull(root: &Path, cx: &mut App) -> Option<(String, String)> {
    take(
        |unsent| match unsent {
            Unsent::NewPull {
                root: r,
                title,
                body,
            } if r == root => Some((title.clone(), body.clone())),
            _ => None,
        },
        cx,
    )
}

/// The title and description left in the form for an issue of the repository of the work tree
/// `root`.
pub(crate) fn take_new_issue(root: &Path, cx: &mut App) -> Option<(String, String)> {
    take(
        |unsent| match unsent {
            Unsent::NewIssue {
                root: r,
                title,
                body,
            } if r == root => Some((title.clone(), body.clone())),
            _ => None,
        },
        cx,
    )
}

/// What was left in the boxes of pull request `number` of `repository`.
pub(crate) fn take_pull(repository: &Repository, number: u64, cx: &mut App) -> Option<PullText> {
    take(
        |unsent| match unsent {
            Unsent::Pull(text) if text.number == number && text.repository.same(repository) => {
                Some(text.clone())
            }
            _ => None,
        },
        cx,
    )
}

/// The edits left of file `path` in the work tree `root`: its text as it was read, and as edited.
pub(crate) fn take_file(root: &Path, path: &Path, cx: &mut App) -> Option<(String, String)> {
    take(|unsent| edits(unsent, root, path), cx)
}

/// Whether there are edits left of file `path` in the work tree `root`.
pub(crate) fn has_file(root: &Path, path: &Path, cx: &App) -> bool {
    (cx.try_global::<Texts>())
        .is_some_and(|texts| texts.left.iter().any(|u| edits(u, root, path).is_some()))
}

/// The edits left of files.
pub(crate) fn files(cx: &App) -> impl Iterator<Item = &Unsent> {
    (cx.try_global::<Texts>().into_iter())
        .flat_map(|texts| &texts.left)
        .filter(|unsent| matches!(unsent, Unsent::File { .. }))
}

/// Lets go of `edits`, some of [`files`].
fn drop_files(edits: &[Unsent], cx: &mut App) {
    (cx.global_mut::<Texts>().left).retain(|unsent| !edits.contains(unsent));
    write_later(cx);
}

fn edits(unsent: &Unsent, root: &Path, path: &Path) -> Option<(String, String)> {
    match unsent {
        Unsent::File {
            root: r,
            path: p,
            read,
            text,
        } if r == root && p == path => Some((read.clone(), text.clone())),
        _ => None,
    }
}

/// The messages left for the agent in a window on `root`, or on no repository, and the one that
/// was being written.
fn take_messages(root: Option<&Path>, cx: &mut App) -> Option<(Vec<Message>, Option<Message>)> {
    take(
        |unsent| match unsent {
            Unsent::Agent {
                root: r,
                messages,
                writing,
            } if r.is_none() || r.as_deref() == root => Some((messages.clone(), writing.clone())),
            _ => None,
        },
        cx,
    )
}

impl Workspace {
    /// Says in this window, the first, how the last run ended.
    pub(crate) fn tell_of_last_run(&mut self, cx: &mut Context<Self>) {
        let notice = (cx.has_global::<Texts>())
            .then(|| cx.global_mut::<Texts>().notice.take())
            .flatten();
        if let Some((notice, more)) = notice {
            self.notice_more = Some((notice.clone(), more));
            self.notice = Some(notice);
        }
    }

    /// Has the notice of the last run, while it shows, name what is still kept.
    fn follow_kept(&mut self, cx: &App) {
        let Some((said, more)) = &self.notice_more else {
            return;
        };
        if self.notice.as_ref() != Some(said) || !more.contains(&NoticeMore::OpenKept) {
            return;
        }
        let log = more.iter().find_map(|more| match more {
            NoticeMore::Log(log) => Some(log.clone()),
            _ => None,
        });
        let now = last_run(&cx.global::<Texts>().left, log);
        if now != self.notice_more {
            self.notice = now.as_ref().map(|(said, _)| said.clone());
            self.notice_more = now;
        }
    }

    /// Opens each file with edits left, which gives them back.
    pub(crate) fn open_kept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        let kept = files(cx).filter_map(|unsent| match unsent {
            Unsent::File { root, path, .. } => Some(Reopen::Code {
                root: root.clone(),
                rev: None,
                path: path.clone(),
                line: 0,
            }),
            _ => None,
        });
        for file in kept.collect::<Vec<_>>() {
            self.reopen(file, None, window, cx);
        }
        cx.notify();
    }

    /// Asks whether to let go of the edits left of files, and does on Discard.
    pub(crate) fn drop_kept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let edits: Vec<_> = files(cx).cloned().collect();
        let title = "Discard the edits kept?";
        let detail = format!("Those of {} are lost.", unsent::places(&edits));
        // The first is enter's.
        let answers = ["Cancel", "Discard"];
        let answer = window.prompt(PromptLevel::Warning, title, Some(&detail), &answers, cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = this.update(cx, |this, cx| {
                    drop_files(&edits, cx);
                    this.notice = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Keeps what the window's own boxes hold (issues, the forms, and what is for the agent), and
    /// puts back what a crash left for the agent in a window on this repository.
    pub(crate) fn keep_unsent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(texts) = cx.try_global::<Texts>() else {
            return;
        };
        if !texts.left.is_empty() {
            let root = self.repository().map(Path::to_path_buf);
            if let Some((messages, writing)) = take_messages(root.as_deref(), cx) {
                self.messages.splice(0..0, messages);
                if let Some(writing) = writing.filter(|_| self.composing.is_none()) {
                    self.write_message(writing, window, cx);
                }
            }
        }
        self.follow_kept(cx);
        let now = self.unsent(cx);
        hold(cx.entity_id(), now, cx);
    }

    fn unsent(&self, cx: &App) -> Vec<Unsent> {
        let mut unsent = self.unposted(cx);
        for (root, form) in self.new_pulls.iter().filter(|(_, form)| form.written(cx)) {
            unsent.push(Unsent::NewPull {
                root: root.clone(),
                title: form.title.read(cx).value().to_string(),
                body: form.body.read(cx).value().to_string(),
            });
        }
        for (root, form) in self.new_issues.iter().filter(|(_, form)| form.written(cx)) {
            unsent.push(Unsent::NewIssue {
                root: root.clone(),
                title: form.title.read(cx).value().to_string(),
                body: form.body.read(cx).value().to_string(),
            });
        }
        let writing = (self.composing.as_ref())
            .map(|composing| Message {
                note: composing.note.read(cx).value().to_string(),
                selection: composing.selection.clone(),
            })
            .filter(|message| !message.note.trim().is_empty());
        if writing.is_some() || !self.messages.is_empty() {
            unsent.push(Unsent::Agent {
                root: self.repository().map(Path::to_path_buf),
                messages: self.messages.clone(),
                writing,
            });
        }
        unsent
    }

    /// Stops keeping what the window's boxes hold once it is gone.
    pub(crate) fn watch_unsent(cx: &mut Context<Self>) {
        let owner = cx.entity_id();
        cx.on_release(move |_, cx| hold(owner, Vec::new(), cx))
            .detach();
    }
}
