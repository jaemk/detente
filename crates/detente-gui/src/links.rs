//! Opening links (WORKSP-17): `detente://` ones the system hands over, and those and GitHub's
//! typed or pasted in the palette. What a link is to opens from the folder on disk that has its
//! repository, which can be cloned when there is none.

use std::path::PathBuf;

use detente_core::git::Repo;
use detente_core::github::{PullRequest, Repository};
use detente_core::links::{self, Link, Place};
use gpui::{App, AppContext as _, AsyncApp, Context, Window};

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

/// What a link opens, found on disk.
enum Found {
    Pull(Repo, Repository, u64),
    /// A file, with its text when it is one.
    File(Repo, Place, Option<String>),
    Repository(Repo),
    /// No folder has its repository.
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

/// Finds what `link` is to in the first of `folders` that has its repository, `shown` being the
/// work tree in front.
fn find(link: Link, shown: Option<Repo>, folders: Vec<PathBuf>) -> Result<Found, String> {
    let Some(repository) = link.repository().cloned() else {
        let Link::Pull { number, .. } = link else {
            return Ok(Found::Nowhere);
        };
        let repo = shown.ok_or("no repository is shown")?;
        let (_, repository) = repo.github()?;
        return Ok(Found::Pull(repo, repository, number));
    };
    let others = folders
        .iter()
        .filter_map(|folder| Repo::discover(folder).ok());
    let found =
        (shown.into_iter().chain(others)).find(|repo| repo.remote_naming(&repository).is_some());
    let Some(repo) = found else {
        return Ok(Found::Nowhere);
    };
    Ok(match link {
        Link::Pull { number, .. } => Found::Pull(repo, repository, number),
        Link::Repository(_) => Found::Repository(repo),
        Link::File { places, .. } => {
            let place = repo.place_of(&repository, &places).ok_or("no such file")?;
            let text = match repo.read(place.rev.as_deref(), &place.path) {
                Ok(text) => Some(text),
                // An image, or a file that says why it is not shown.
                Err(_) if repo.size(place.rev.as_deref(), &place.path).is_some() => None,
                Err(error) => return Err(format!("{}: {error}", place.path.display())),
            };
            Found::File(repo, place, text)
        }
    })
}

/// Opens each of `urls`, which the system handed over, in the window in front, or in a new one.
pub fn open_all(urls: Vec<String>, cx: &mut App) {
    cx.spawn(async move |cx| {
        for url in urls {
            if let Err(error) = open_url(url, cx).await {
                log::error!("{error}");
            }
        }
    })
    .detach();
}

/// Opens `url` in the window in front, or in a new one, and brings it forward.
pub(crate) async fn open_url(url: String, cx: &mut AsyncApp) -> Result<(), String> {
    in_front(cx, |ws, window, cx| ws.follow_link(&url, window, cx)).await
}

/// Opens what `link` is to, at `thread` of a pull request, as [`open_url`] does.
pub(crate) async fn open(
    link: Link,
    thread: Option<String>,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    in_front(cx, |ws, window, cx| ws.open_link(link, thread, window, cx)).await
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
        let placeholder = "Paste a link to a pull request, file, or repository, or OWNER/NAME#N";
        self.palette_show(Vec::new(), placeholder, "not a link", window, cx);
        self.palette_types(&copied.unwrap_or_default(), Box::new(entry), window, cx);
    }

    /// Opens what the link `text` is to in this window (`detente_core::links`).
    pub fn follow_link(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = links::parse(text) else {
            return self.tell(format!("not a link detente opens: {text}"), cx);
        };
        self.open_link(link, None, window, cx);
    }

    /// Opens what `link` is to in this window, at `thread` (a node id) of a pull request. What
    /// stops it is said here; a link whose repository is in no folder known offers to clone it.
    fn open_link(
        &mut self,
        link: Link,
        thread: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut folders: Vec<PathBuf> = (cx.try_global::<RecentFolders>())
            .map(|recent| recent.folders.clone())
            .unwrap_or_default();
        let clones = &crate::settings::settings(cx).clone;
        folders.extend((link.repository()).and_then(|r| clones.folder_of(r).ok()));
        let (wanted, shown) = (link.clone(), self.shown_repo(cx));
        let found = cx.background_spawn(async move { find(wanted, shown, folders) });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let opened =
                    found.and_then(|found| this.open_found(found, &link, thread, window, cx));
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

    fn open_found(
        &mut self,
        found: Found,
        link: &Link,
        thread: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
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
                if let (Some(thread), Some(diff)) = (thread, self.diff(id).cloned()) {
                    diff.update(cx, |diff, cx| {
                        diff.go_once_read(GoTo::Thread(thread), window, cx)
                    });
                }
                Ok(())
            }
            Found::Repository(repo) => {
                record_recent(repo.root(), cx);
                self.open_repository(repo, None, window, cx)
            }
            Found::File(repo, place, text) => {
                record_recent(repo.root(), cx);
                let lines = match link {
                    Link::File { lines, .. } => *lines,
                    _ => None,
                };
                self.open_text(repo, place.rev, place.path, text, lines, None, window, cx)?;
                if let Some(rev) = place.missing {
                    self.tell(
                        format!("{rev} is not here: this is the work tree's file"),
                        cx,
                    );
                }
                Ok(())
            }
            Found::Nowhere => {
                if let Some(repository) = link.repository() {
                    self.offer_clone(
                        link,
                        format!("{repository} is in no folder opened here"),
                        cx,
                    );
                }
                Ok(())
            }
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
        let cloned = clone(&repository, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let cloned = cloned.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match cloned {
                    // It has it now, and is among the folders looked in.
                    Ok(_) => this.open_link(link, None, window, cx),
                    Err(error) => {
                        let why = format!("could not clone {repository}: {error}");
                        this.offer_clone(&link, why, cx)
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
