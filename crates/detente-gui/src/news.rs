//! Desktop notifications of what others did on GitHub (WORKSP-7): asked for the user's review,
//! replied in a thread of theirs, named them, or reviewed or commented on a pull request of theirs.
//! GitHub is asked every few minutes, for the host of the repository in front.

use std::collections::HashMap;
use std::time::Duration;

use detente_core::github::{self, News, Repository, Told, Verdict, What};
use detente_core::links::{Link, comment_at};
use gpui::{App, AppContext as _, AsyncApp, Global, SystemNotification};

use crate::diff::GitHub;

/// How long after the app starts GitHub is first asked.
const FIRST: Duration = Duration::from_secs(20);

/// How long after each time it is asked again.
const EVERY: Duration = Duration::from_secs(3 * 60);

/// How long until it is asked again when it could not be: without a token, or a connection.
const AGAIN: Duration = Duration::from_secs(15 * 60);

/// How far back of the last time replies and reviews are read, for clocks that differ and what
/// GitHub's search is late to find.
const OVERLAP: Duration = Duration::from_secs(10 * 60);

/// What was told of each host, and when it was last asked.
#[derive(Default)]
struct Asked(HashMap<String, (Told, jiff::Timestamp)>);

impl Global for Asked {}

/// What the tag of a notification starts with, before the [`About`] it is of.
const TAG: &str = "news:";

/// The place in a pull request a notification leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct About {
    pub repository: Repository,
    pub number: u64,
    /// The node id of the thread replied in, or the comment or review as [`Link`] names it.
    pub place: Option<String>,
}

impl About {
    /// `news:HOST/OWNER/NAME#NUMBER`, and `@PLACE`: a newer one with the same tag replaces it.
    fn tag(&self) -> String {
        let Repository { host, owner, name } = &self.repository;
        let place = self.place.as_ref().map(|place| format!("@{place}"));
        let place = place.unwrap_or_default();
        format!("{TAG}{host}/{owner}/{name}#{}{place}", self.number)
    }

    /// What `tag`, as [`About::tag`] writes it, is of.
    pub(crate) fn read(tag: &str) -> Option<About> {
        let (repository, rest) = tag.strip_prefix(TAG)?.split_once('#')?;
        let mut parts = repository.splitn(3, '/').map(str::to_owned);
        let (number, place) = match rest.split_once('@') {
            Some((number, place)) => (number, Some(place.to_owned())),
            None => (rest, None),
        };
        Some(About {
            repository: Repository {
                host: parts.next()?,
                owner: parts.next()?,
                name: parts.next()?,
            },
            number: number.parse().ok()?,
            place,
        })
    }
}

/// Asks GitHub what is new while the app runs, and notifies of it.
pub fn watch(cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut wait = FIRST;
        loop {
            cx.background_executor().timer(wait).await;
            wait = look(cx).await;
        }
    })
    .detach();
}

/// Asks once, and says how long to wait before the next time. The first time says nothing: what
/// it finds was there already.
pub async fn look(cx: &mut AsyncApp) -> Duration {
    let asking = cx.update(|cx| {
        if !crate::settings::settings(cx).notify.reviews {
            // Turned on again, what happened meanwhile is not news.
            cx.set_global(Asked::default());
            return None;
        }
        let front = crate::instance::front(cx);
        let repo = front.and_then(|front| {
            let workspace = front.workspace.clone();
            workspace.update(cx, |ws, cx| ws.shown_repo(cx))
        });
        Some((cx.default_global::<GitHub>().clone(), repo))
    });
    let Some((connect, repo)) = asking else {
        return EVERY;
    };
    let now = jiff::Timestamp::now();
    let host = cx.background_spawn(async move {
        let host = repo.and_then(|repo| Some(repo.github().ok()?.1.host));
        host.unwrap_or_else(|| github::GITHUB.into())
    });
    let host = host.await;
    let last = cx.update(|cx| {
        let asked = &cx.default_global::<Asked>().0;
        asked.get(&host).map_or(now, |(_, last)| *last)
    });
    let at = host.clone();
    let reading = cx.background_spawn(async move {
        let since = last.checked_sub(OVERLAP).unwrap_or(last);
        connect.0(&at)?.news(&since.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
    });
    let read = match reading.await {
        Ok(read) => read,
        Err(error) => {
            log::info!("could not ask {host} what is new: {error}");
            return AGAIN;
        }
    };
    cx.update(|cx| {
        let asked = cx.default_global::<Asked>().0.entry(host);
        let (told, last) = asked.or_insert_with(|| (Told::default(), now));
        *last = now;
        for news in told.new_in(read) {
            notify(&news, cx);
        }
    });
    EVERY
}

/// Notifies of `news`, unless its pull request is what the user is looking at.
fn notify(news: &News, cx: &mut App) {
    if crate::instance::looks_at(&news.repository, news.number, cx) {
        return;
    }
    let who = news.who.as_deref().unwrap_or("someone");
    let mut body = format!("#{} {} ({})", news.number, news.title, news.repository);
    let mut place = news.comment.clone();
    let mut text = String::new();
    let did = match &news.what {
        What::Asked => {
            body = format!("{body} by {who}");
            "your review is asked for".to_owned()
        }
        What::Replied { thread, text: of } => {
            place = Some(thread.clone());
            text.clone_from(of);
            format!("{who} replied")
        }
        What::Named { thread, text: of } => {
            place = thread.clone().or(place);
            text.clone_from(of);
            format!("{who} mentioned you")
        }
        What::Commented { text: of } => {
            text.clone_from(of);
            format!("{who} commented")
        }
        What::Reviewed {
            verdict,
            text: of,
            comments,
        } => {
            text = match (of.trim(), comments) {
                ("", 1..) => crate::activity::counted(*comments as usize, "comment"),
                _ => of.clone(),
            };
            match verdict {
                Verdict::Approved => format!("{who} approved"),
                Verdict::ChangesAsked => format!("{who} asked for changes"),
                Verdict::Commented => format!("{who} reviewed"),
            }
        }
    };
    if let Some(line) = text.lines().map(str::trim).find(|line| !line.is_empty()) {
        let line: String = line.chars().take(200).collect();
        body = format!("{line}\n{body}");
    }
    let about = About {
        repository: news.repository.clone(),
        number: news.number,
        place,
    };
    crate::notify::listen(cx);
    cx.show_system_notification(SystemNotification {
        tag: about.tag().into(),
        title: format!("detente: {did}").into(),
        body: body.into(),
        actions: Vec::new(),
    });
}

/// Shows what a clicked notification is about, in the window in front or a new one.
pub(crate) fn clicked(about: About, cx: &mut App) {
    cx.spawn(async move |cx| {
        let comment = about.place.as_deref().and_then(comment_at);
        let thread = about.place.filter(|_| comment.is_none());
        let link = Link::Pull {
            repository: Some(about.repository),
            number: about.number,
            comment,
        };
        if let Err(error) = crate::links::open(link, thread, cx).await {
            log::error!("{error}");
        }
    })
    .detach();
}
