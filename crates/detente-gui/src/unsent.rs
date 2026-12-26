//! Text written and not sent or saved, kept on disk as it is typed and given back after a crash
//! (ARCH-5): each view and window says what its boxes hold, and a new one asks for what was left
//! where it is. A window closed or an app quit as usual leaves nothing: it asked first.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use detente_core::command::Message;
use detente_core::github::Repository;
use detente_core::unsent::{self, PullText, Unsent};
use gpui::{App, AppContext as _, BorrowAppContext as _, Context, EntityId, Global, Window};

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
    notice: Option<(String, Option<NoticeMore>)>,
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
    let kept = (!left.is_empty()).then(|| {
        format!(
            "What you had not {} is kept for {}, and is back when you open it.",
            unsent::undone(&left),
            unsent::places(&left)
        )
    });
    let notice = match (crashed, kept) {
        (Some(log), kept) => {
            let said = ["detente quit unexpectedly.".to_owned()];
            let said: Vec<String> = said.into_iter().chain(kept).collect();
            Some((said.join(" "), Some(NoticeMore::Log(log))))
        }
        (None, Some(kept)) => Some((kept, None)),
        (None, None) => None,
    };
    cx.set_global(Texts {
        path,
        left,
        live: BTreeMap::new(),
        writing: false,
        notice,
    });
    cx.on_app_quit(|cx| {
        cx.update_global(|texts: &mut Texts, _| {
            texts.live.clear();
            save(&texts.path, &texts.left);
        });
        async {}
    })
    .detach();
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

/// The comment left on issue `number` of the repository of the work tree `root`.
pub(crate) fn take_issue(root: &Path, number: u64, cx: &mut App) -> Option<String> {
    take(
        |unsent| match unsent {
            Unsent::Issue {
                root: r,
                number: n,
                text,
            } if r == root && *n == number => Some(text.clone()),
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
            self.notice_more = more.map(|more| (notice.clone(), vec![more]));
            self.notice = Some(notice);
        }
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
