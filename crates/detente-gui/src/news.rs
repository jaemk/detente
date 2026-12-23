//! Desktop notifications of what others did on GitHub (WORKSP-7): asked for the user's review,
//! replied in a thread of theirs, or reviewed a pull request of theirs. GitHub is asked every few
//! minutes, for the host of the repository in front.

use std::collections::HashMap;
use std::time::Duration;

use detente_core::github::{self, News, Repository, Told, What};
use detente_core::links::Link;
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
    /// The node id of the thread replied in.
    pub thread: Option<String>,
}

impl About {
    /// `news:HOST/OWNER/NAME#NUMBER`, and `@THREAD`: a newer one with the same tag replaces it.
    fn tag(&self) -> String {
        let Repository { host, owner, name } = &self.repository;
        let thread = self.thread.as_ref().map(|id| format!("@{id}"));
        let thread = thread.unwrap_or_default();
        format!("{TAG}{host}/{owner}/{name}#{}{thread}", self.number)
    }

    /// What `tag`, as [`About::tag`] writes it, is of.
    pub(crate) fn read(tag: &str) -> Option<About> {
        let (repository, place) = tag.strip_prefix(TAG)?.split_once('#')?;
        let mut parts = repository.splitn(3, '/').map(str::to_owned);
        let (number, thread) = match place.split_once('@') {
            Some((number, thread)) => (number, Some(thread.to_owned())),
            None => (place, None),
        };
        Some(About {
            repository: Repository {
                host: parts.next()?,
                owner: parts.next()?,
                name: parts.next()?,
            },
            number: number.parse().ok()?,
            thread,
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
    let mut thread = None;
    let title = match &news.what {
        What::Asked => {
            body = format!("{body} by {who}");
            "detente: your review is asked for".to_owned()
        }
        What::Replied { thread: of, text } => {
            thread = Some(of.clone());
            let line = text.lines().find(|line| !line.trim().is_empty());
            let line: String = line.unwrap_or_default().trim().chars().take(200).collect();
            body = format!("{line}\n{body}");
            format!("detente: {who} replied")
        }
        What::Reviewed { approved: true } => format!("detente: {who} approved"),
        What::Reviewed { approved: false } => format!("detente: {who} asked for changes"),
    };
    let about = About {
        repository: news.repository.clone(),
        number: news.number,
        thread,
    };
    crate::notify::listen(cx);
    cx.show_system_notification(SystemNotification {
        tag: about.tag().into(),
        title: title.into(),
        body: body.into(),
        actions: Vec::new(),
    });
}

/// Shows what a clicked notification is about, in the window in front or a new one.
pub(crate) fn clicked(about: About, cx: &mut App) {
    cx.spawn(async move |cx| {
        let link = Link::Pull {
            repository: Some(about.repository),
            number: about.number,
            comment: None,
        };
        if let Err(error) = crate::links::open(link, about.thread, cx).await {
            log::error!("{error}");
        }
    })
    .detach();
}
