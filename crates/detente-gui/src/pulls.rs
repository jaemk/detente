//! The pull request list of a workspace window (REVIEW-1): the open pull requests of a
//! repository that ask for the user's review, the user's own, and those viewed lately, each
//! opened from the list.

use std::path::PathBuf;

use detente_core::git::Repo;
use detente_core::github::{self, PullLists, PullSummary, Repository};
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Sizable, h_flex, v_flex};
use gpui::{AnyElement, Context, Global, Window, div, prelude::*};

use crate::diff::GitHub;
use crate::workspace::Workspace;

/// The file the pull requests viewed lately are kept in (`detente_core::recent`); an app global
/// so tests name their own.
#[derive(Clone)]
pub struct Recent(pub Option<PathBuf>);

impl Global for Recent {}

impl Default for Recent {
    fn default() -> Self {
        Recent(detente_core::recent::path())
    }
}

/// The pull requests listed in a window.
pub struct PullList {
    /// The work tree whose `github.com` repository is listed.
    pub repo: Repo,
    /// That repository, once read.
    pub repository: Option<Repository>,
    pub lists: PullLists,
    /// Whether the lists are being read.
    pub loading: bool,
    /// The number of the pull request being opened.
    pub opening: Option<u64>,
    /// Why the lists could not be read, or a pull request not opened.
    pub error: Option<String>,
}

impl Workspace {
    /// The work tree of the focused pane's view, else of the first view.
    pub(crate) fn shown_repo(&self, cx: &gpui::App) -> Option<Repo> {
        let repo = |view: &crate::workspace::View| match (view.code(), view.diff()) {
            (Some(code), _) => Some(code.read(cx).repo().clone()),
            (_, Some(diff)) => Some(diff.read(cx).repo().clone()),
            _ => None,
        };
        self.active_view()
            .and_then(repo)
            .or_else(|| self.tabs().find_map(|tab| repo(&tab.view)))
    }

    /// Lists the pull requests of the shown view's repository in the side panel, reading them
    /// again when they are listed already.
    pub fn list_pulls(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let repo = match (&self.pull_list, self.shown_repo(cx)) {
            (_, Some(repo)) => repo,
            (Some(list), None) => list.repo.clone(),
            (None, None) => return Err("no repository is shown".into()),
        };
        let kept = self
            .pull_list
            .take()
            .filter(|list| list.repo.root() == repo.root());
        let (repository, lists) = kept.map_or((None, PullLists::default()), |list| {
            (list.repository, list.lists)
        });
        self.pull_list = Some(PullList {
            repo: repo.clone(),
            repository,
            lists,
            loading: true,
            opening: None,
            error: None,
        });
        cx.notify();
        let connect = cx.default_global::<GitHub>().clone();
        let recent = cx.default_global::<Recent>().0.clone();
        let read = cx.background_spawn(async move {
            let (repository, mut lists) = github::list(repo.root(), &mut connect.0()?)?;
            if let Some(recent) = recent {
                lists.recent = detente_core::recent::of(&recent, &repository);
            }
            Ok::<_, String>((repository, lists))
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let Some(list) = this.pull_list.as_mut() else {
                    return;
                };
                list.loading = false;
                match read {
                    Ok((repository, lists)) => {
                        list.repository = Some(repository);
                        list.lists = lists;
                    }
                    Err(error) => list.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Closes the pull request list.
    pub fn close_pull_list(&mut self, cx: &mut Context<Self>) {
        self.pull_list = None;
        cx.notify();
    }

    /// Reads pull request `number` of the listed repository, fetches its commits, and shows it
    /// in the focused pane, recording it as viewed.
    pub fn open_listed(
        &mut self,
        number: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let list = self
            .pull_list
            .as_mut()
            .ok_or("no pull requests are listed")?;
        if list.opening.is_some() {
            return Err("a pull request is being opened".into());
        }
        list.opening = Some(number);
        list.error = None;
        let root = list.repo.root().to_path_buf();
        cx.notify();
        let connect = cx.default_global::<GitHub>().clone();
        let recent = cx.default_global::<Recent>().0.clone();
        let loaded = cx.background_spawn(async move {
            let loaded = github::load(&root, &number.to_string(), &mut connect.0()?)?;
            if let Some(recent) = recent {
                // Best effort: the pull request still opens when the file cannot be written.
                let _ = detente_core::recent::record(&recent, &loaded.pull);
            }
            Ok::<_, String>(loaded)
        });
        cx.spawn_in(window, async move |this, cx| {
            let loaded = loaded.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let opened = loaded.and_then(|loaded| {
                    this.open_pull(loaded.repo, loaded.pull, loaded.base, None, window, cx)
                });
                if let Some(list) = this.pull_list.as_mut() {
                    list.opening = None;
                    list.error = opened.err().map(|error| format!("#{number}: {error}"));
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// The panel listing pull requests, while they are listed.
    pub(crate) fn pull_list_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.pull_list.as_ref()?;
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let name = list.repository.as_ref().map_or_else(
            || "Pull requests".to_string(),
            |repository| format!("Pull requests of {repository}"),
        );
        let header = h_flex()
            .justify_between()
            .text_sm()
            .text_color(muted)
            .child(name)
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("refresh-pulls")
                            .ghost()
                            .xsmall()
                            .label(if list.loading { "Reading" } else { "Refresh" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Err(error) = this.list_pulls(cx) {
                                    log::info!("{error}");
                                }
                            })),
                    )
                    .child(
                        Button::new("close-pulls")
                            .ghost()
                            .xsmall()
                            .label("Close")
                            .on_click(cx.listener(|this, _, _, cx| this.close_pull_list(cx))),
                    ),
            );
        let opening = list.opening;
        let mut body = v_flex().gap_2();
        let sections = [
            (
                "Review requested",
                "requested",
                &list.lists.review_requested,
            ),
            ("Mine", "mine", &list.lists.mine),
            ("Recently viewed", "recent", &list.lists.recent),
        ];
        for (heading, key, pulls) in sections {
            let rows = pulls.iter().map(|pull| {
                let number = pull.number;
                Button::new((key, number as usize))
                    .ghost()
                    .small()
                    .w_full()
                    .justify_start()
                    .label(row_label(pull, opening == Some(number)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Err(error) = this.open_listed(number, window, cx) {
                            log::info!("{error}");
                        }
                    }))
            });
            body = body.child(
                v_flex()
                    .child(div().text_xs().text_color(muted).child(heading))
                    .children(rows)
                    .when(pulls.is_empty(), |d| {
                        d.child(div().text_xs().text_color(muted).pl_2().child("none"))
                    }),
            );
        }
        Some(
            v_flex()
                .id("pull-list")
                .flex_shrink(1.)
                .min_h_0()
                .overflow_y_scroll()
                .gap_2()
                .p_3()
                .child(header)
                .children(
                    list.error
                        .clone()
                        .map(|error| div().text_xs().text_color(danger).child(error)),
                )
                .child(body)
                .into_any_element(),
        )
    }
}

/// A pull request's line in the list: `#N TITLE (AUTHOR)`, with `draft` and `opening` marked.
pub fn row_label(pull: &PullSummary, opening: bool) -> String {
    let mut label = format!("#{} {}", pull.number, pull.title);
    if let Some(author) = &pull.author {
        label.push_str(&format!(" ({author})"));
    }
    if pull.draft {
        label.push_str(" draft");
    }
    if opening {
        label.push_str(" (opening)");
    }
    label
}
