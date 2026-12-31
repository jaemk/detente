//! The bar over the diff of a commit that is not shown as part of a pull request, and going from
//! it to the commits beside it: the file's, when the diff is of one (NAVIGA-12).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use detente_core::diff::Changed;
use detente_core::git::{Commit, Repo};
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::{ActiveTheme, Sizable, h_flex};
use gpui::{AnyElement, ClipboardItem, Context, SharedString, Window, div, prelude::*, px};

use super::range::has_body;
use super::{
    Compute, Computed, DiffView, compute_prepared, folds_unseen, local_viewed, read_hunks,
};

/// A commit read to be shown in place of the one beside it.
struct Beside {
    base: String,
    rev: String,
    scope: Option<PathBuf>,
    commit: Option<Commit>,
    files: Vec<Changed>,
    /// The file to show, its diff computed; none in a commit that changed nothing.
    shown: Option<(usize, Computed)>,
}

/// How a view computes its diffs, and the file it shows, which is shown again when it is there.
pub(super) struct Showing {
    pub path: PathBuf,
    unfolded: HashSet<PathBuf>,
    ignore_whitespace: bool,
}

impl Showing {
    pub fn of(view: &DiffView) -> Showing {
        Showing {
            path: view.path().to_path_buf(),
            unfolded: view.shown_folded.clone(),
            ignore_whitespace: view.ignore_whitespace,
        }
    }

    /// Which of `files`, changed from `base` to `rev`, to show, with its diff: the file shown,
    /// else the first.
    pub fn compute(
        &self,
        repo: &Repo,
        files: &[Changed],
        base: &str,
        rev: Option<&str>,
    ) -> Option<(usize, Computed)> {
        let same = |file: &Changed| {
            file.path == self.path || file.from.as_deref() == Some(self.path.as_path())
        };
        let at = files.iter().position(same).unwrap_or(0);
        let file = files.get(at)?;
        let computed = match folds_unseen(file, &self.unfolded) {
            true => Computed::folded(repo, &file.path, rev),
            false => {
                let how = Compute {
                    limit: !self.unfolded.contains(&file.path),
                    ignore_whitespace: self.ignore_whitespace,
                };
                compute_prepared(repo, &file.path, file.from.as_deref(), base, rev, how)
            }
        };
        Some((at, computed))
    }
}

impl Beside {
    /// Reads the commit beside `id`, among those that changed `scope` when there is one.
    fn read(
        repo: &Repo,
        id: &str,
        scope: Option<&Path>,
        newer: bool,
        showing: &Showing,
    ) -> Result<Option<Beside>, String> {
        let found = repo.commit_beside(id, scope, newer);
        let Some((rev, scope)) = found.map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let base = repo.parent_or_empty(&rev);
        let files = (repo.changed(&base, Some(&rev), scope.as_deref()))
            .map_err(|error| error.to_string())?;
        let shown = showing.compute(repo, &files, &base, Some(&rev));
        Ok(Some(Beside {
            commit: repo.commit(&rev),
            base,
            rev,
            scope,
            files,
            shown,
        }))
    }
}

impl DiffView {
    /// The commit shown, when it is not as part of a pull request.
    pub(super) fn own_commit(&self) -> Option<&Commit> {
        (self.commit.as_ref()).filter(|_| self.pull.is_none() && self.label.is_none())
    }

    /// What the diff compares: its base and revision. A commit is the same one however it was
    /// named, as `HEAD` or by its hash.
    pub(super) fn compares(&self) -> (String, Option<String>) {
        match self.own_commit() {
            Some(commit) => (String::new(), Some(commit.id.clone())),
            None => (self.base.clone(), self.rev.clone()),
        }
    }

    /// Shows the commit after the one shown (`newer`) or before it in its place, read off the UI
    /// thread: of those that changed the file, when the diff is of one. Another asked for
    /// meanwhile is dropped.
    pub(super) fn step_own_commit(
        &mut self,
        newer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let commit = self.own_commit().ok_or("this diff is not a commit's")?;
        let id = commit.id.clone();
        if self.stepping {
            return Ok(());
        }
        self.stepping = true;
        let (repo, scope) = (self.repo.clone(), self.scope.clone());
        let showing = Showing::of(self);
        let reading = cx.background_spawn(async move {
            Beside::read(&repo, &id, scope.as_deref(), newer, &showing)
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.stepping = false;
                match read {
                    Ok(Some(beside)) => this.show_beside(beside, window, cx),
                    Ok(None) => {
                        let cut = this.own_commit().is_some_and(|commit| commit.cut);
                        let which = match newer {
                            true => "no newer commit on this branch",
                            false if cut => "older commits were not fetched: this clone is shallow",
                            false => "no older commit",
                        };
                        let of = (this.scope.as_ref().filter(|_| newer || !cut))
                            .map(|path| format!(" changed {}", path.display()))
                            .unwrap_or_default();
                        this.say_done(format!("{which}{of}"), cx);
                    }
                    Err(error) => this.report(Err(error), cx),
                }
            });
        })
        .detach();
        Ok(())
    }

    fn show_beside(&mut self, beside: Beside, window: &mut Window, cx: &mut Context<Self>) {
        self.viewed_marks = local_viewed::marks(self.repo.root(), &beside.base, cx);
        self.read_marks = read_hunks::of_tree(self.repo.root(), &beside.base, cx);
        self.base = beside.base;
        self.rev = Some(beside.rev);
        self.scope = beside.scope;
        self.commit = beside.commit;
        // Those of an agent are on the lines of the commit that was shown.
        self.marks.clear();
        self.ahead = None;
        self.read_commit_talk(window, cx);
        let Some((at, computed)) = beside.shown else {
            return self.show_files(Vec::new(), window, cx);
        };
        self.files = beside.files;
        self.selected = at;
        self.files_listed(cx);
        self.show(at, computed, window, cx);
    }

    /// The bar over a commit's diff: the commits beside it, its hash, subject, author, and age,
    /// and what it leads to.
    pub(super) fn commit_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let commit = self.own_commit()?;
        let (root, rev) = (self.repo.root().to_path_buf(), self.rev.clone()?);
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let (foreground, mono) = (theme.foreground, theme.mono_font_family.clone());
        let of_file = self.scope.is_some();
        let step = |id: &'static str, newer: bool, icon, words: &'static str| {
            let action: Box<dyn gpui::Action> = match newer {
                true => Box::new(crate::NextCommit),
                false => Box::new(crate::PreviousCommit),
            };
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip_with_action(words, action.as_ref(), Some(crate::DIFF_CONTEXT))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let result = this.step_own_commit(newer, window, cx);
                    this.report(result, cx);
                }))
        };
        let (previous, next) = match of_file {
            true => (
                "The commit before that changed it",
                "The commit after that changed it",
            ),
            false => ("Previous commit", "Next commit"),
        };
        let steps = crate::chrome::group(cx)
            .child(step(
                "previous-commit",
                false,
                IconName::ChevronUp,
                previous,
            ))
            .child(step("next-commit", true, IconName::ChevronDown, next));
        let (short, id) = (commit.hash.clone(), commit.id.clone());
        let hash = div()
            .id("commit-hash")
            .debug_selector(|| "commit-hash".into())
            .flex_none()
            .font_family(mono)
            .cursor_pointer()
            .child(short)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                this.say_done("copied", cx);
            }))
            .tooltip(|window, cx| {
                gpui::component::tooltip::Tooltip::new("Copy the full hash").build(window, cx)
            });
        let cut = commit.cut.then(|| crate::graph::cut_chip(muted));
        let message = SharedString::from(commit.message.clone());
        let view = cx.entity().downgrade();
        let subject = h_flex()
            .id("commit-subject")
            .debug_selector(|| "commit-subject".into())
            .flex_1()
            .min_w_0()
            .gap_1()
            .cursor_pointer()
            .text_color(foreground)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(crate::chrome::title(commit.subject(), cx)),
            )
            // There is more to read.
            .when(has_body(commit) && !self.message_shown, |d| {
                d.child(div().flex_none().text_color(muted).child("..."))
            })
            .on_click(cx.listener(|this, _, _, cx| this.toggle_message(cx)))
            .tooltip(move |window, cx| {
                // One waiting to open when it is clicked is of before.
                let shown = (view.upgrade()).is_some_and(|view| view.read(cx).message_shown);
                let text = match shown {
                    true => "Hide the message".into(),
                    false => message.clone(),
                };
                gpui::component::tooltip::Tooltip::new(text).build(window, cx)
            });
        let made = jiff::Timestamp::from_second(commit.time).map(|at| at.to_string());
        let whole = of_file.then(|| {
            let (root, rev) = (root.clone(), rev.clone());
            Button::new("whole-commit")
                .debug_selector(|| "whole-commit".into())
                .outline()
                .xsmall()
                .label("Whole commit")
                .tooltip("Show everything the commit changed")
                .on_click(move |_, window, cx| {
                    let (root, rev) = (root.clone(), rev.clone());
                    let action = crate::ShowCommitDiff { root, rev };
                    window.dispatch_action(Box::new(action), cx)
                })
        });
        let pull = Button::new("pull-of-commit")
            .debug_selector(|| "pull-of-commit".into())
            .ghost()
            .xsmall()
            .icon(IconName::GitPullRequest)
            .tooltip("Open the commit's pull request")
            .on_click(move |_, window, cx| {
                let (root, rev) = (root.clone(), rev.clone());
                let action = crate::PullOfCommit { root, rev };
                window.dispatch_action(Box::new(action), cx)
            });
        Some(
            h_flex()
                .debug_selector(|| "commit-bar".into())
                .h(px(28.))
                .flex_none()
                .gap_2()
                .px_3()
                .border_b_1()
                .border_color(border)
                .text_sm()
                .text_color(muted)
                .child(steps)
                .child(hash)
                .child(subject)
                .children(cut)
                .child(
                    div()
                        .max_w(px(160.))
                        .truncate()
                        .child(format!("{},", commit.author)),
                )
                .children(made.ok().map(|at| crate::chrome::ago(&at)))
                .children(whole)
                .child(
                    crate::chrome::group(cx)
                        .child(self.talk_button(cx))
                        .child(pull),
                )
                .into_any_element(),
        )
    }
}
