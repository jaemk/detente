//! Opening links (WORKSP-17): `detente://` ones the system hands over, and those and GitHub's
//! typed or pasted in the palette. What a link is to opens from the folder on disk that has its
//! repository, which can be cloned when there is none. An issue and a run open without one.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use detente_core::git::Repo;
use detente_core::github::{PullRequest, Repository};
use detente_core::links::{self, Link, Place};
use detente_core::settings::Settings;
use detente_core::stand_in;
use detente_core::tickets::Tickets;
use gpui::assets::IconName;
use gpui::component::ActiveTheme;
use gpui::{AnyElement, App, AsyncApp, Context, Global, Window, prelude::*};

use crate::diff::GoTo;
use crate::palette::Entry;
use crate::start::{RecentFolders, home_relative, record_recent};
use crate::workspace::{NoticeMore, Workspace};

/// Open a link: what the palette runs for one typed in it.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct FollowLink {
    pub link: String,
}

/// Open a page of GitHub's that a text links to, in the app when a folder here has its
/// repository, else in the browser.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct OpenPage {
    pub url: String,
}

thread_local! {
    static TICKETS: RefCell<Rc<Tickets>> = RefCell::default();
}

/// The tickets of other trackers that are links in what the windows show, as the settings say.
pub(crate) fn tickets() -> Rc<Tickets> {
    TICKETS.with_borrow(Rc::clone)
}

/// Has [`tickets`] be those of `settings`.
pub(crate) fn set_tickets(settings: &Settings) {
    TICKETS.set(Rc::new(Tickets::new(&settings.tickets)));
}

/// The tickets that `texts` name, once each, a click opening the page of one; `None` without any.
pub(crate) fn tickets_row(texts: &[&str], cx: &App) -> Option<AnyElement> {
    let tickets = tickets();
    let mut named: Vec<(&str, String)> = Vec::new();
    for text in texts {
        for (range, page) in tickets.named_in(text) {
            if !named.iter().any(|(_, known)| *known == page) {
                named.push((&text[range], page));
            }
        }
    }
    if named.is_empty() {
        return None;
    }
    let pills = named.into_iter().enumerate().map(|(i, (name, page))| {
        let id = ("ticket", i);
        crate::picker::pill(id, name, IconName::ExternalLink, "Open its page", cx)
            .debug_selector(move || format!("ticket-{i}"))
            .on_click(move |_, window, cx| go_to(page.clone(), window, cx))
            .into_any_element()
    });
    let row = crate::chrome::field("Tickets", pills.collect(), cx);
    Some(row.into_any_element())
}

/// Opens `url`, which a text links to: in the app when it shows what is there, else in the
/// browser.
pub(crate) fn go_to(url: String, window: &mut Window, cx: &mut App) {
    match links::shown_here(&url) {
        true => window.dispatch_action(Box::new(OpenPage { url }), cx),
        false => cx.open_url(&url),
    }
}

/// Plain `text`, as a commit's message, with what it names as links
/// ([`detente_core::github::plain_links`]): a click opens one, with secondary held in the browser.
/// `repository` is the URL on GitHub of the one it is of.
pub(crate) fn linked(
    id: impl Into<gpui::ElementId>,
    text: String,
    repository: Option<&str>,
    cx: &App,
) -> gpui::InteractiveText {
    let (ranges, urls): (Vec<_>, Vec<_>) =
        (detente_core::github::plain_links(&text, repository, &tickets()).into_iter()).unzip();
    let color = cx.theme().link;
    let style = gpui::HighlightStyle {
        color: Some(color),
        underline: Some(gpui::UnderlineStyle {
            thickness: gpui::px(1.),
            color: Some(color.opacity(0.5)),
            wavy: false,
        }),
        ..Default::default()
    };
    let styles: Vec<_> = ranges.iter().map(|range| (range.clone(), style)).collect();
    let text = gpui::StyledText::new(text).with_highlights(styles);
    gpui::InteractiveText::new(id, text).on_click(ranges, move |at, window, cx| {
        match urls.get(at).cloned() {
            Some(url) if window.modifiers().secondary(cx) => cx.open_url(&url),
            Some(url) => go_to(url, window, cx),
            None => {}
        }
    })
}

/// What is done with a link whose repository is in no folder known.
enum Elsewhere {
    /// Offer to clone it.
    Offer,
    /// Open this page in the browser.
    Browse(String),
}

/// A link to open, and how.
struct Asked {
    link: Link,
    /// Of a pull request, by its node id.
    thread: Option<String>,
    /// The folder looked in first for its repository.
    from: Option<PathBuf>,
    elsewhere: Elsewhere,
    /// The view shown when it was asked for.
    here: Option<u64>,
}

impl Asked {
    /// `link`, asked for in `workspace` now, whose repository is offered to be cloned.
    fn of(link: Link, workspace: &Workspace) -> Self {
        Asked {
            link,
            thread: None,
            from: None,
            elsewhere: Elsewhere::Offer,
            here: workspace.shown(),
        }
    }
}

/// Where stand-ins for repositories not on disk are kept (`detente_core::stand_in`); with none known,
/// as in tests that give none, nothing of such a repository opens here.
#[derive(Default)]
pub struct StandIns(pub Option<PathBuf>);

impl Global for StandIns {}

/// Where a link's repository is looked for.
#[derive(Default)]
pub(crate) struct Places {
    folders: Vec<PathBuf>,
    stand_ins: Option<PathBuf>,
}

/// What a link opens, found on disk.
pub(crate) enum Found {
    Pull(Repo, Repository, u64),
    /// A file, with its text when it is one.
    File(Repo, Place, Option<String>),
    /// A repository, with what it opens on.
    Repository(Repo, Result<crate::start::First, String>),
    Issue(Repo, u64),
    Run(Repo, Repository, u64),
    /// What changed from one revision to another, read.
    Changes(Repo, String, String, Box<crate::diff::Read>),
    /// No folder has its repository, and showing it takes one.
    Nowhere,
}

/// The palette's entry for `text`, when it is a link.
pub(crate) fn entry(text: &str) -> Option<Entry> {
    let link = links::parse(text)?;
    let title = format!("Open {}", link.title());
    let action = FollowLink {
        link: text.trim().to_owned(),
    };
    Some(Entry::new(action, title, link.page()))
}

/// Finds what `link` is to in the first of the folders that has its repository, `shown` being the
/// work tree in front. An issue and a run, which are GitHub's alone, do without one.
pub(crate) fn find(link: Link, shown: Option<Repo>, places: &Places) -> Result<Found, String> {
    let Some(repository) = link.repository().cloned() else {
        let Link::Pull { number, .. } = link else {
            return Ok(Found::Nowhere);
        };
        let repo = shown.ok_or("no repository is shown")?;
        let (_, repository) = repo.github()?;
        return Ok(Found::Pull(repo, repository, number));
    };
    let others = (places.folders.iter()).filter_map(|folder| Repo::discover(folder).ok());
    let stand_in = || {
        let made = |dir: &PathBuf| stand_in::of(&repository, dir);
        places.stand_ins.as_ref().map(made).transpose()
    };
    let found =
        (shown.into_iter().chain(others)).find(|repo| repo.remote_naming(&repository).is_some());
    let Some(repo) = found else {
        let stand_in = match link {
            Link::Issue { .. } | Link::Run { .. } => stand_in()?,
            _ => None,
        };
        return Ok(match (stand_in, link) {
            (Some(repo), Link::Issue { number, .. }) => Found::Issue(repo, number),
            (Some(repo), Link::Run { id, .. }) => Found::Run(repo, repository, id),
            _ => Found::Nowhere,
        });
    };
    Ok(match link {
        Link::Pull { number, .. } => Found::Pull(repo, repository, number),
        Link::Repository(_) => {
            let first = crate::start::First::read(&repo);
            Found::Repository(repo, first)
        }
        Link::Issue { number, .. } => {
            // Issues are read of one of its remotes: a fork's clone has two.
            let (_, read) = repo.github()?;
            match read.same(&repository) {
                true => Found::Issue(repo, number),
                false => match stand_in()? {
                    Some(repo) => Found::Issue(repo, number),
                    None => return Err(format!("the issues shown here are {read}'s")),
                },
            }
        }
        Link::Run { id, .. } => Found::Run(repo, repository, id),
        Link::Commit { sha, .. } => {
            // One not here yet is fetched, which takes its whole hash.
            if !repo.has_commit(&sha)
                && sha.len() >= 40
                && let Some(remote) = repo.remote_naming(&repository)
            {
                repo.fetch_commit(&remote, &sha)?;
            }
            if !repo.has_commit(&sha) {
                return Err("the commit is not in the repository here".into());
            }
            let base = repo.parent_or_empty(&sha);
            let read = crate::diff::Read::new(&repo, &base, Some(&sha), None)?;
            Found::Changes(repo, base, sha, Box::new(read))
        }
        Link::Compare {
            from, to, parted, ..
        } => {
            let (base, rev) = repo.compared(&repository, &from, &to, parted)?;
            let read = crate::diff::Read::new(&repo, &base, Some(&rev), None)?;
            Found::Changes(repo, base, rev, Box::new(read))
        }
        Link::File { places, .. } => {
            let place = repo.place_of(&repository, &places).ok_or("no such file")?;
            let text = match repo.read(place.rev.as_deref(), &place.path) {
                Ok(text) => Some(text),
                // An image, or a file that says why it is not shown.
                Err(_) if repo.size(place.rev.as_deref(), &place.path).is_some() => None,
                Err(error) => return Err(error.to_string()),
            };
            Found::File(repo, place, text)
        }
    })
}

/// `found` of `link`, a pull request when it was taken for an issue: GitHub's links to `#N` name
/// both the same way. Left as it is when GitHub cannot be asked.
fn told_apart(found: Found, link: &Link, github: &crate::diff::GitHub) -> Found {
    let (Found::Issue(_, number), Some(repository)) = (&found, link.repository()) else {
        return found;
    };
    let pull = (github.0)(&repository.host)
        .and_then(|mut client| client.is_pull(repository, *number))
        .unwrap_or(false);
    match found {
        // Its commits are what is shown of it.
        Found::Issue(repo, _) if pull && stand_in::is(&repo) => Found::Nowhere,
        Found::Issue(repo, number) if pull => Found::Pull(repo, repository.clone(), number),
        found => found,
    }
}

/// Puts `repo` among the folders opened lately, unless it only stands in for one.
fn opened_lately(repo: &Repo, cx: &mut App) {
    if !stand_in::is(repo) {
        record_recent(repo.root(), cx);
    }
}

/// The folders the repository of the link `text` is looked for in: those opened lately, then
/// where it would be cloned to.
pub(crate) fn places(text: &str, cx: &App) -> Places {
    links::parse(text).map_or(Places::default(), |link| places_of(&link, cx))
}

fn places_of(link: &Link, cx: &App) -> Places {
    let mut folders: Vec<PathBuf> = (cx.try_global::<RecentFolders>())
        .map(|recent| recent.folders.clone())
        .unwrap_or_default();
    let clones = &crate::settings::settings(cx).clone;
    folders.extend((link.repository()).and_then(|r| clones.folder_of(r).ok()));
    Places {
        folders,
        stand_ins: cx.try_global::<StandIns>().and_then(|dir| dir.0.clone()),
    }
}

/// Opens each of `urls`, which the system handed over, in the window in front, or in a new one.
pub fn open_all(urls: Vec<String>, cx: &mut App) {
    cx.spawn(async move |cx| {
        for url in urls {
            if let Err(error) = open_url(url, None, cx).await {
                cx.update(|cx| crate::instance::tell_in_front(error, cx));
            }
        }
    })
    .detach();
}

/// Opens `url` in the window in front, or in a new one, and brings it forward. Its repository is
/// looked for in the folder `from` first.
pub(crate) async fn open_url(
    url: String,
    from: Option<PathBuf>,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    in_front(cx, |ws, window, cx| {
        ws.follow_link_from(&url, from, window, cx)
    })
    .await
}

/// Opens what `link` is to, at `thread` of a pull request, as [`open_url`] does.
pub(crate) async fn open(
    link: Link,
    thread: Option<String>,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    in_front(cx, |ws, window, cx| {
        let asked = Asked {
            thread,
            ..Asked::of(link, ws)
        };
        ws.open_link(asked, window, cx)
    })
    .await
}

/// Has the window in front, or a new one, do `what`, and brings it forward.
async fn in_front(
    cx: &mut AsyncApp,
    what: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>),
) -> Result<(), String> {
    let window = match cx.update(crate::instance::front) {
        Some(window) => window,
        None => crate::instance::new_window(cx).await?,
    };
    let workspace = window.workspace.clone();
    let shown = window.handle.update(cx, |_, window, cx| {
        window.activate_window();
        cx.activate(true);
        workspace.update(cx, |ws, cx| what(ws, window, cx));
    });
    shown.map_err(|e| e.to_string())
}

impl Workspace {
    /// Asks for a link in the palette, with the one on the clipboard typed already (`OpenLink`).
    pub fn ask_for_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        let copied = copied.filter(|text| links::parse(text).is_some());
        let placeholder = "Paste a link to a pull request, issue, run, commit, comparison, or file, or OWNER/NAME#N";
        self.palette_show(Vec::new(), placeholder, "not a link", window, cx);
        self.palette_types(&copied.unwrap_or_default(), Box::new(entry), window, cx);
        // Typing another takes its place.
        self.palette_select_all(window, cx);
    }

    /// Opens what the link `text` is to in this window (`detente_core::links`).
    pub fn follow_link(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_link_from(text, None, window, cx);
    }

    /// [`Workspace::follow_link`], with the link's repository looked for in the folder `from` first.
    fn follow_link_from(
        &mut self,
        text: &str,
        from: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = links::parse(text) else {
            return self.tell(format!("not a link detente opens: {text}"), cx);
        };
        let asked = Asked {
            from,
            ..Asked::of(link, self)
        };
        self.open_link(asked, window, cx);
    }

    /// Opens the page `url` that a text links to ([`OpenPage`]).
    pub(crate) fn open_page(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        match links::parse(url) {
            Some(link) => {
                let asked = Asked {
                    elsewhere: Elsewhere::Browse(url.to_owned()),
                    ..Asked::of(link, self)
                };
                self.open_link(asked, window, cx)
            }
            None => cx.open_url(url),
        }
    }

    /// Opens what is `asked` for in this window. What the user went on to while it was looked for
    /// stays in front, as does something asked for since. What stops it is said here.
    fn open_link(&mut self, asked: Asked, window: &mut Window, cx: &mut Context<Self>) {
        let Asked {
            link,
            thread,
            from,
            elsewhere,
            here,
        } = asked;
        let nth = self.next_show();
        let mut places = places_of(&link, cx);
        places.folders.splice(0..0, from);
        let (wanted, shown) = (link.clone(), self.shown_repo(cx));
        let looking = format!("Opening {}...", link.title());
        let github = cx.default_global::<crate::diff::GitHub>().clone();
        let found = crate::busy::transfer(looking, cx, async move {
            find(wanted.clone(), shown, &places).map(|found| told_apart(found, &wanted, &github))
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let opened = match found {
                    Ok(Found::Nowhere) => {
                        if let Elsewhere::Browse(url) = elsewhere {
                            cx.open_url(&url);
                        } else if let Some(repository) = link.repository() {
                            let why = format!("{repository} is in no folder opened here");
                            this.offer_clone(&link, why, cx);
                        }
                        return;
                    }
                    Ok(found) => {
                        // In a window without tabs, one asked for before has opened since.
                        let here = match this.shows_asked == nth {
                            true => here.or(this.shown()),
                            false => None,
                        };
                        this.keep_front(here, window, cx, |this, window, cx| {
                            this.open_found(found, &link, thread, window, cx)
                        })
                    }
                    Err(error) => Err(error),
                };
                if let Err(error) = opened {
                    let error = format!("could not open {}: {error}", link.title());
                    this.tell(&error, cx);
                    let page = link.page().map(NoticeMore::Page);
                    this.notice_more = Some((error, page.into_iter().collect()));
                }
            });
        })
        .detach();
    }

    /// Opens what `link` was found to be. Returns the view that shows it.
    pub(crate) fn open_found(
        &mut self,
        found: Found,
        link: &Link,
        thread: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        self.notice = None;
        cx.notify();
        match found {
            Found::Pull(repo, repository, number) => {
                record_recent(repo.root(), cx);
                let shown = crate::diff::last_shown(repo.root(), &repository, number, cx);
                let (pull, base) = match shown {
                    Some((pull, base)) => (pull, Some(base)),
                    None => (PullRequest::unread(repository, number), None),
                };
                let id = self.start_pull(repo, pull, base, window, cx)?;
                let comment = link.comment().map(str::to_owned);
                // One on lines shows in the diff.
                if (comment.as_ref()).is_some_and(|comment| !comment.starts_with("discussion")) {
                    self.show_side_tab(crate::workspace::SideTab::Conversation, cx);
                }
                let comment = comment.map(|comment| GoTo::Comment {
                    comment,
                    read: false,
                });
                let to = thread.map(GoTo::Thread).or(comment);
                if let (Some(to), Some(diff)) = (to, self.diff(id).cloned()) {
                    diff.update(cx, |diff, cx| diff.go_once_read(to, window, cx));
                }
                Ok(id)
            }
            Found::Repository(repo, first) => {
                record_recent(repo.root(), cx);
                self.open_repository_on(&repo, first, window, cx)?;
                self.shown().ok_or_else(|| "nothing is open".into())
            }
            Found::Issue(repo, number) => {
                opened_lately(&repo, cx);
                let view = self.reopen_issue_tab(&repo, number, window, cx)?;
                if let Some(comment) = link.comment() {
                    self.go_to_issue_comment(repo.root(), number, comment, cx);
                }
                Ok(view)
            }
            Found::Run(repo, repository, id) => {
                opened_lately(&repo, cx);
                self.open_run(repo, repository, id, window, cx)
            }
            Found::Changes(repo, base, rev, read) => {
                record_recent(repo.root(), cx);
                self.open_diff_read(repo, None, base, Some(rev), Some(*read), None, window, cx)
            }
            Found::File(repo, place, text) => {
                record_recent(repo.root(), cx);
                let lines = match link {
                    Link::File { lines, .. } => *lines,
                    _ => None,
                };
                let (view, _) =
                    self.open_text(repo, place.rev, place.path, text, lines, None, window, cx)?;
                if let Some(rev) = place.missing {
                    self.tell(
                        format!("{rev} is not here: this is the work tree's file"),
                        cx,
                    );
                }
                Ok(view)
            }
            Found::Nowhere => Err("its repository is in no folder opened here".into()),
        }
    }

    /// Says `why` with buttons to clone `link`'s repository and to open its page.
    fn offer_clone(&mut self, link: &Link, why: String, cx: &mut Context<Self>) {
        let mut more = Vec::new();
        let clones = &crate::settings::settings(cx).clone;
        if let Some(Ok(to)) = link.repository().map(|r| clones.folder_of(r)) {
            more.push(NoticeMore::Clone(link.clone(), home_relative(&to)));
        }
        more.extend(link.page().map(NoticeMore::Page));
        self.tell(&why, cx);
        // It is a question, which waits for its answer.
        self.notice_leaves = None;
        self.notice_more = Some((why, more));
    }

    /// Clones the repository of `link` (REVIEW-11), then opens it.
    pub(crate) fn clone_link(&mut self, link: Link, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repository) = link.repository().cloned() else {
            return;
        };
        self.notice = None;
        let asked = Asked::of(link, self);
        let cloned = clone(&repository, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let cloned = cloned.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match cloned {
                    // It has it now, and is among the folders looked in.
                    Ok(_) => this.open_link(asked, window, cx),
                    Err(error) => {
                        let why = format!("could not clone {repository}: {error}");
                        this.offer_clone(&asked.link, why, cx)
                    }
                }
            });
        })
        .detach();
    }
}

/// Clones `repository` to where the settings say, or finds it there, and puts it among the
/// folders opened lately.
pub(crate) fn clone(repository: &Repository, cx: &mut App) -> gpui::Task<Result<Repo, String>> {
    let clones = crate::settings::settings(cx).clone.clone();
    let (label, wanted) = (format!("Cloning {repository}..."), repository.clone());
    let cloning = crate::busy::transfer(label, cx, async move {
        clones.clone_to(&wanted, &clones.folder_of(&wanted)?)
    });
    cx.spawn(async move |cx| {
        let repo = cloning.await?;
        cx.update(|cx| record_recent(repo.root(), cx));
        Ok(repo)
    })
}
