//! What was written on pull requests without a connection, sent once GitHub is reached again
//! (REVIEW-13): one list for the app, kept on disk, which each view shows its own part of.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use detente_core::github::{Failure, PullRequest, Repository, unreached};
use detente_core::outbox::{self, Waiting, Write, Written};
use gpui::component::ActiveTheme;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global,
    InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, Task, div,
};

use crate::diff::GitHub;
use crate::workspace::Workspace;

/// How long after GitHub was not reached it is tried again.
const TRY_AGAIN: Duration = Duration::from_secs(15);

/// How long after what is left turned out to be someone else's who is signed in now is asked again.
const OTHERS_AGAIN: Duration = Duration::from_secs(5 * 60);

/// How long after a change the list is written.
const WRITE_AFTER: Duration = Duration::from_millis(200);

/// The app's outbox. Without it (in tests), nothing waits: a write that fails is reported.
struct Shared(Entity<Outbox>);

impl Global for Shared {}

pub struct Outbox {
    path: PathBuf,
    /// In the order they were written.
    waiting: Vec<Waiting>,
    /// The highest number given to one: none is given twice, as views go by it.
    last: u64,
    /// How many times GitHub's answer to one was lost, or said nothing.
    unknown: HashMap<u64, u32>,
    /// The one being sent.
    going: Option<u64>,
    /// Those being edited, by the view they are in: they are not sent meanwhile.
    held: HashMap<EntityId, u64>,
    /// Why the last one could not be sent, when that was not for want of a connection.
    stuck: Option<String>,
    /// Who was signed in to each host when they were last sent.
    signed_in: HashMap<String, String>,
    sending: Option<Task<()>>,
    /// Whether that is only to see who is signed in, in a while ([`OTHERS_AGAIN`]).
    resting: bool,
    /// Whether a write of the file is waiting or under way.
    saving: bool,
}

/// What became of a write that waited.
pub enum Sent {
    /// GitHub has it.
    Taken(Waiting, Written),
    /// GitHub refused it, and why. A comment is kept, a viewed mark is not.
    Refused(Waiting, String),
}

impl EventEmitter<Sent> for Outbox {}

/// Keeps what waits in the user's directory, and sends what the last run left.
pub fn init(cx: &mut App) {
    if let Some(path) = outbox::path() {
        init_at(path, cx);
    }
}

/// Keeps what waits in the file at `path`, and sends what is in it.
pub fn init_at(path: PathBuf, cx: &mut App) {
    let outbox = cx.new(|cx| {
        let waiting = outbox::load(&path);
        let mut outbox = Outbox {
            last: waiting.iter().map(|w| w.id).max().unwrap_or(0),
            waiting,
            unknown: HashMap::new(),
            path,
            going: None,
            held: HashMap::new(),
            stuck: None,
            signed_in: HashMap::new(),
            sending: None,
            resting: false,
            saving: false,
        };
        outbox.send_after(Duration::ZERO, cx);
        outbox
    });
    cx.set_global(Shared(outbox));
    cx.on_app_quit(|cx| {
        if let Some(outbox) = shared(cx) {
            let outbox = outbox.read(cx);
            save(&outbox.path, &outbox.waiting);
        }
        async {}
    })
    .detach();
}

/// The app's outbox, when it has one.
pub(crate) fn shared(cx: &App) -> Option<Entity<Outbox>> {
    cx.try_global::<Shared>().map(|shared| shared.0.clone())
}

fn save(path: &std::path::Path, waiting: &[Waiting]) {
    if let Err(error) = outbox::save(path, waiting) {
        log::warn!("could not keep what is not sent: {error}");
    }
}

/// The waiting write whose comment has node id `node`.
fn waiting<'a>(node: &str, cx: &'a App) -> Option<&'a Waiting> {
    let id = outbox::waiting_id(node)?;
    let outbox = cx.try_global::<Shared>()?.0.read(cx);
    outbox.waiting.iter().find(|w| w.id == id)
}

/// Whether the comment with node id `node` is a reply that waits, which can be posted as a
/// comment on the pull request instead.
pub(crate) fn is_reply(node: &str, cx: &App) -> bool {
    waiting(node, cx).is_some_and(|w| w.write.as_comment().is_some())
}

/// Posts the waiting reply with node id `node` as a comment on the pull request.
pub(crate) fn post_as_comment(node: &str, cx: &mut App) -> Result<(), String> {
    let id = outbox::waiting_id(node).ok_or("not a comment waiting to be sent")?;
    let outbox = shared(cx).ok_or("nothing is kept to be sent")?;
    outbox.update(cx, |outbox, cx| outbox.post_as_comment(id, cx))
}

/// Who wrote `waiting`, and who is signed in, when that is someone else: it is not sent then.
pub(crate) fn of_another<'a>(waiting: &'a Waiting, cx: &'a App) -> Option<(&'a str, &'a str)> {
    let outbox = cx.try_global::<Shared>()?.0.read(cx);
    let viewer = outbox.signed_in.get(&waiting.repository.host)?;
    Some((waiting.of_another(viewer)?, viewer))
}

/// Says beside a comment that GitHub does not have it yet, or refused it.
pub(crate) fn chip(node: &str, cx: &App) -> Option<AnyElement> {
    outbox::waiting_id(node)?;
    let theme = cx.theme();
    let waiting = waiting(node, cx);
    let refused = waiting.and_then(|w| w.refused.clone());
    let chip = match (&refused, waiting.is_some_and(|w| w.unanswered)) {
        (Some(_), _) => crate::chrome::chip("refused", theme.red),
        (None, true) => crate::chrome::chip("maybe sent", theme.warning),
        (None, false) => crate::chrome::chip("not sent yet", theme.warning),
    };
    let others = waiting.and_then(|waiting| of_another(waiting, cx));
    let why: SharedString = match (refused, waiting.is_some_and(|w| w.unanswered)) {
        (None, _) if let Some((by, _)) = others => {
            format!("It is sent once {by} is signed in, who wrote it").into()
        }
        (Some(why), _) => format!("GitHub refused it: {why}").into(),
        (None, true) => {
            "GitHub's answer was lost: it is sent again if GitHub does not have it".into()
        }
        (None, false) => "It is sent once GitHub is reached".into(),
    };
    let selector = format!("unsent-{node}");
    Some(
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .flex_none()
            .child(chip)
            .tooltip(move |window, cx| {
                gpui::component::tooltip::Tooltip::new(why.clone()).build(window, cx)
            })
            .into_any_element(),
    )
}

impl Outbox {
    /// Has `write` on `pull` sent once GitHub is reached, and tells its number. A viewed mark
    /// takes the place of the one waiting for its file.
    pub fn add(&mut self, pull: &PullRequest, write: Write, cx: &mut Context<Self>) -> u64 {
        if let Write::Viewed { path, .. } = &write {
            self.forget_viewed(&pull.repository, pull.number, path, cx);
        }
        self.last += 1;
        let id = self.last;
        let account = || crate::account::current(cx).and_then(|account| account.as_ref().ok());
        let by = pull.viewer.as_ref().map(|viewer| &viewer.login);
        let by = by.or_else(|| Some(&account()?.login)).cloned();
        self.waiting.push(Waiting {
            id,
            repository: pull.repository.clone(),
            number: pull.number,
            pull: pull.id.clone(),
            head: Some(pull.head_oid.clone()).filter(|head| !head.is_empty()),
            at: jiff::Timestamp::now().to_string(),
            by,
            write,
            unanswered: false,
            refused: None,
        });
        self.changed(cx);
        self.see_to_it(TRY_AGAIN, cx);
        id
    }

    /// Those for pull request `number` of `repository`.
    pub fn of<'a>(
        &'a self,
        repository: &'a Repository,
        number: u64,
    ) -> impl Iterator<Item = &'a Waiting> + Clone {
        (self.waiting.iter()).filter(move |w| w.number == number && w.repository.same(repository))
    }

    pub fn waiting(&self) -> &[Waiting] {
        &self.waiting
    }

    /// Why those not refused are not sent, when that is not for want of a connection.
    pub fn stuck(&self) -> Option<&str> {
        self.stuck.as_deref()
    }

    /// The one with number `id`, unless it is being sent.
    fn at_rest(&mut self, id: u64) -> Result<usize, String> {
        if self.going == Some(id) {
            return Err("the comment is being sent".into());
        }
        let at = self.waiting.iter().position(|w| w.id == id);
        at.ok_or_else(|| "the comment was sent meanwhile".into())
    }

    /// Replaces the text of the comment with number `id`; one GitHub refused is sent again. One
    /// GitHub may have is looked for first, so its text stays as it was sent.
    pub fn edit(&mut self, id: u64, text: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let at = self.at_rest(id)?;
        let waiting = &mut self.waiting[at];
        if waiting.unanswered {
            return Err("GitHub may have the comment: that is found out first".into());
        }
        *waiting.write.body_mut().ok_or("not a comment")? = text.to_owned();
        waiting.refused = None;
        self.changed(cx);
        self.see_to_it(Duration::ZERO, cx);
        Ok(())
    }

    /// Turns the reply with number `id` into a comment on the pull request, and sends it. That
    /// is for a reply whose thread is gone, which GitHub would refuse.
    pub fn post_as_comment(&mut self, id: u64, cx: &mut Context<Self>) -> Result<(), String> {
        let at = self.at_rest(id)?;
        let waiting = &mut self.waiting[at];
        if waiting.unanswered {
            return Err("GitHub may have the reply: that is found out first".into());
        }
        waiting.write = waiting.write.as_comment().ok_or("not a reply")?;
        waiting.refused = None;
        self.changed(cx);
        self.see_to_it(Duration::ZERO, cx);
        Ok(())
    }

    /// Drops the comment with number `id`, which is then never sent.
    pub fn remove(&mut self, id: u64, cx: &mut Context<Self>) -> Result<(), String> {
        let at = self.at_rest(id)?;
        self.waiting.remove(at);
        self.changed(cx);
        Ok(())
    }

    /// Drops the viewed mark waiting for the file at `path` of a pull request.
    pub fn forget_viewed(
        &mut self,
        repository: &Repository,
        number: u64,
        path: &str,
        cx: &mut Context<Self>,
    ) {
        let (going, before) = (self.going, self.waiting.len());
        self.waiting.retain(|w| {
            let same = w.number == number
                && w.repository.same(repository)
                && matches!(&w.write, Write::Viewed { path: p, .. } if p == path);
            !same || going == Some(w.id)
        });
        if self.waiting.len() != before {
            self.changed(cx);
        }
    }

    /// Keeps the comment with number `id`, which `view` edits, from being sent until it calls
    /// this with another or `None`.
    pub(crate) fn hold(&mut self, view: EntityId, id: Option<u64>) {
        match id {
            Some(id) => self.held.insert(view, id),
            None => self.held.remove(&view),
        };
    }

    /// Sends what waits now, those too that GitHub refused of pull request `number` of
    /// `repository`.
    pub fn send_now(&mut self, repository: &Repository, number: u64, cx: &mut Context<Self>) {
        for waiting in &mut self.waiting {
            if waiting.number == number && waiting.repository.same(repository) {
                waiting.refused = None;
            }
        }
        self.changed(cx);
        // One under way goes on to the rest by itself, and is not to be cut off.
        if self.going.is_none() {
            self.send_after(Duration::ZERO, cx);
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if std::mem::replace(&mut self.saving, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WRITE_AFTER).await;
                let read = this.read_with(cx, |this, _| (this.path.clone(), this.waiting.clone()));
                let Ok((path, waiting)) = read else {
                    break;
                };
                let written = waiting.clone();
                cx.background_spawn(async move { save(&path, &written) })
                    .await;
                let done = this.update(cx, |this, _| {
                    this.saving = this.waiting != waiting;
                    !this.saving
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Has what waits sent after `delay`, unless it is about to be.
    fn see_to_it(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if self.sending.is_none() || self.resting {
            self.send_after(delay, cx);
        }
    }

    /// Sends what waits after `delay`, and again each [`TRY_AGAIN`] until all is sent or
    /// refused.
    fn send_after(&mut self, mut delay: Duration, cx: &mut Context<Self>) {
        self.sending = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(delay).await;
                delay = TRY_AGAIN;
                // The hosts not reached this time round.
                let mut lost = HashSet::new();
                // Someone else may be signed in by now.
                let _ = this.update(cx, |this, _| {
                    this.resting = false;
                    this.signed_in.clear();
                });
                while let Ok(Some(next)) = this.update(cx, |this, _| this.next(&lost)) {
                    let github = cx.update(|cx| cx.default_global::<GitHub>().clone());
                    let (host, sent) = (next.repository.host.clone(), next.clone());
                    let known = this.update(cx, |this, _| this.signed_in.contains_key(&host));
                    if next.by.is_some() && !known.unwrap_or(true) {
                        let at = host.clone();
                        let viewer = cx.background_spawn(async move { (github.0)(&at)?.viewer() });
                        let viewer = viewer.await;
                        let _ = this.update(cx, |this, cx| match viewer {
                            Ok(viewer) => {
                                this.signed_in.insert(host, viewer);
                            }
                            Err(error) => {
                                this.answered(next, Err((error, false)), cx);
                                lost.insert(host);
                            }
                        });
                        continue;
                    }
                    let answer = cx
                        .background_spawn(async move {
                            let mut client =
                                (github.0)(&sent.repository.host).map_err(|e| (e, false))?;
                            sent.send(&mut client).map_err(|e| (e, true))
                        })
                        .await;
                    let stays = this.update(cx, |this, cx| this.answered(next, answer, cx));
                    if stays.unwrap_or(true) {
                        lost.insert(host);
                    }
                }
                let done = this.update(cx, |this, cx| {
                    let mut left = this.waiting.iter().filter(|w| w.refused.is_none());
                    let done = left.clone().next().is_none();
                    if !done && left.all(|waiting| this.is_of_another(waiting)) {
                        (delay, this.resting) = (OTHERS_AGAIN, true);
                        cx.notify();
                    }
                    if done {
                        this.sending = None;
                    }
                    done
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        }));
    }

    /// The next to send, to a host not in `lost`: the first of those GitHub failed at least
    /// often, as it may fail at one each time. One being edited waits, unless GitHub may have it:
    /// it is looked for as it was sent.
    fn next(&mut self, lost: &HashSet<String>) -> Option<Waiting> {
        let ready = self.waiting.iter().filter(|w| {
            w.refused.is_none()
                && !lost.contains(&w.repository.host)
                && !self.is_of_another(w)
                && (w.unanswered || !self.held.values().any(|held| *held == w.id))
        });
        let next = ready.min_by_key(|w| self.unknown.get(&w.id)).cloned();
        self.going = next.as_ref().map(|w| w.id);
        next
    }

    /// Whether someone else than who wrote `waiting` is signed in, as far as is known.
    fn is_of_another(&self, waiting: &Waiting) -> bool {
        let viewer = self.signed_in.get(&waiting.repository.host);
        viewer.is_some_and(|viewer| waiting.of_another(viewer).is_some())
    }

    /// Takes the answer to `sent`: what GitHub made of it, or the error and whether GitHub was
    /// asked. Whether it still waits, with the others for its host.
    fn answered(
        &mut self,
        mut sent: Waiting,
        answer: Result<Written, (String, bool)>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.going = None;
        let at = self.waiting.iter().position(|w| w.id == sent.id);
        match answer {
            Ok(written) => {
                self.stuck = None;
                at.map(|at| self.waiting.remove(at));
                cx.emit(Sent::Taken(sent, written));
            }
            Err((error, asked)) if !asked || Failure::of(&error) != Failure::Refused => {
                let failure = asked.then(|| Failure::of(&error));
                if failure == Some(Failure::Unknown) {
                    *self.unknown.entry(sent.id).or_default() += 1;
                    // A comment GitHub may have is not to be there twice; a mark can be made again.
                    if !matches!(sent.write, Write::Viewed { .. })
                        && let Some(at) = at.filter(|at| !self.waiting[*at].unanswered)
                    {
                        self.waiting[at].unanswered = true;
                        self.changed(cx);
                    }
                }
                // Without a connection there is no more to say, unless another server answered.
                let offline = unreached(&error) && !error.contains("certificate");
                let stuck = (!offline).then_some(error);
                if self.stuck != stuck {
                    self.stuck = stuck;
                    cx.notify();
                }
                return true;
            }
            Err((error, _)) => {
                self.stuck = None;
                if let Some(at) = at {
                    match sent.write {
                        Write::Viewed { .. } => drop(self.waiting.remove(at)),
                        _ => self.waiting[at].refused = Some(error.clone()),
                    }
                }
                sent.refused = Some(error.clone());
                cx.emit(Sent::Refused(sent, error));
            }
        }
        self.changed(cx);
        false
    }
}

impl Workspace {
    /// Says in this window when GitHub refuses what was written on a pull request it does not
    /// show: one it shows says so itself.
    pub(crate) fn watch_outbox(cx: &mut Context<Self>) {
        let Some(outbox) = shared(cx) else {
            return;
        };
        cx.subscribe(&outbox, |this, _, sent, cx| {
            let Sent::Refused(waiting, why) = sent else {
                return;
            };
            let (repository, number) = (&waiting.repository, waiting.number);
            let shown = this.tabs().any(|tab| {
                let diff = tab.view.diff().map(|diff| diff.read(cx));
                (diff.and_then(|diff| diff.pull.as_ref()))
                    .is_some_and(|p| p.number == number && p.repository.same(repository))
            });
            if !shown {
                let what = outbox::said([waiting]);
                this.tell(
                    format!("could not send {what} on {repository}#{number}: {why}"),
                    cx,
                );
            }
        })
        .detach();
    }
}
