//! Patches an agent proposes (AGENT-7): each shown as a diff of the work tree before and after
//! it, with a side panel to accept (applying it, or the files of it chosen, with `git apply`) or
//! reject it, saying why. A replacement everywhere (NAVIGA-13) is shown the same way.

use std::path::{Path, PathBuf};

use detente_core::command::{AskedKind, Message, Outcome, Owner, Place, ProposalStatus};
use detente_core::git::Repo;
use gpui::assets::IconName;
use gpui::component::button::{Button, ButtonVariants};
use gpui::component::checkbox::Checkbox;
use gpui::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui::component::{ActiveTheme, Disableable, Sizable, StyledExt, h_flex, v_flex};
use gpui::{AnyElement, Context, Entity, Window, div, prelude::*};

use crate::activity::{Did, counted};
use crate::chrome::Answers as _;
use crate::chrome::{PathText, focused};
use crate::comments::fill;
use crate::ids::{self, Counted};
use crate::workspace::Workspace;

/// A patch proposed in a window.
pub struct Proposing {
    /// Unique within the app.
    pub id: u64,
    pub repo: Repo,
    pub patch: String,
    pub title: Option<String>,
    /// How many places it changes when it is the user's own replacement, not an agent's patch.
    pub replaces: Option<usize>,
    /// The diff view showing it, closed once it is decided.
    pub view: u64,
    /// The files it changes, a renamed one by its new name.
    pub paths: Vec<PathBuf>,
    renamed: Renamed,
    /// The files of it to apply, or applied, when not all of them.
    pub files: Option<Vec<PathBuf>>,
    /// What the user said rejecting it.
    pub note: Option<String>,
    /// The box for that, while Reject is asking.
    pub rejecting: Option<Entity<InputState>>,
    pub status: ProposalStatus,
    /// Why accepting it last failed, or the last edit was refused.
    pub error: Option<String>,
    /// Whether accepting it failed, or was refused for unsaved edits, since the agent last read
    /// where it stands.
    pub(crate) failed: bool,
    /// Whether `error` is git's, of applying it.
    unapplied: bool,
    /// Whether the user changed the patch.
    pub edited: bool,
    /// The box editing the patch, while it is open.
    pub editor: Option<Entity<TextareaState>>,
    /// Whether Cancel is asking before it drops the box's edits.
    pub cancelling: bool,
    /// Whether git is applying it, or checking an edit of it; its buttons wait.
    pub deciding: bool,
}

/// The files a patch renames, each by its new name and its old one.
type Renamed = Vec<(PathBuf, PathBuf)>;

/// `files` of a patch, and those it renames by their old names too.
fn both_names(files: &[PathBuf], renamed: &Renamed) -> Vec<PathBuf> {
    let old = renamed.iter().filter(|(new, _)| files.contains(new));
    (files.iter().chain(old.map(|(_, old)| old)).cloned()).collect()
}

/// What proposing a patch reads from git: the trees before and after it, the files it changes,
/// and their diff.
pub struct Patched {
    base: String,
    proposed: String,
    pub(crate) paths: Vec<PathBuf>,
    renamed: Renamed,
    /// As [`Proposing::replaces`].
    replaces: Option<usize>,
    read: crate::diff::Read,
}

impl Patched {
    /// Checks that `patch` applies to `repo`'s work tree and changes it, and reads its diff.
    pub fn read(repo: &Repo, patch: &str) -> Result<Self, String> {
        if patch.trim().is_empty() {
            return Err("the patch is empty".into());
        }
        let (base, proposed) = repo.patch_trees(patch).map_err(|e| e.to_string())?;
        if base == proposed {
            return Err("the patch changes nothing".into());
        }
        let mut renamed = repo.patch_names(patch).map_err(|e| e.to_string())?;
        let paths = renamed.iter().map(|(new, _)| new.clone()).collect();
        renamed.retain(|(new, old)| new != old);
        let read = crate::diff::Read::new(repo, &base, Some(&proposed), None)?;
        Ok(Self {
            base,
            proposed,
            paths,
            renamed,
            replaces: None,
            read,
        })
    }

    /// As the user's own replacement of `places`.
    pub fn replacing(self, places: usize) -> Self {
        Self {
            replaces: Some(places),
            ..self
        }
    }
}

impl Proposing {
    /// Its title, else the files it changes.
    pub(crate) fn name(&self) -> String {
        self.title.clone().unwrap_or_else(|| {
            let files = self.paths.iter().map(|path| path.display().to_string());
            files.collect::<Vec<_>>().join(", ")
        })
    }

    /// What the user, or the agent, decided about it.
    fn outcome(&self) -> String {
        match (self.status, &self.files, &self.note) {
            (ProposalStatus::Accepted, Some(files), _) => {
                let of = counted(self.paths.len(), "file");
                format!("accepted {} of {of}", files.len())
            }
            (ProposalStatus::Accepted, None, _) => "accepted".into(),
            (ProposalStatus::Rejected, _, Some(note)) => format!("rejected: {note}"),
            (ProposalStatus::Rejected, _, None) => "rejected".into(),
            _ => "withdrawn".into(),
        }
    }

    /// The entry of the activity list for it, settled as `said`, which leads to the first of its
    /// files.
    fn settled(&self, said: String) -> Did {
        let files = self.files.as_ref().unwrap_or(&self.paths);
        let place = files.first().map(|path| Place {
            repo: self.repo.root().to_path_buf(),
            path: path.clone(),
            rev: None,
            lines: None,
            diff: false,
            base: None,
            pull: None,
        });
        Did::Settled {
            kind: AskedKind::Patch,
            id: self.id,
            title: self.name(),
            said,
            place,
        }
    }

    /// What went wrong, for the user: the agent is told what git said, once it asks.
    pub fn said(&self) -> Option<String> {
        let error = self.error.clone()?;
        let stale = "it does not apply to its files as they are now";
        Some(match (self.unapplied, self.replaces.is_some()) {
            (false, _) => error,
            (true, true) => stale.into(),
            (true, false) if self.failed => {
                format!("{stale}. The agent reads that when it next asks about the patch")
            }
            (true, false) => format!("{stale}: the agent was told, and can propose it again"),
        })
    }

    /// Whether the box editing the patch holds a change not saved.
    pub(crate) fn has_unsaved_edit(&self, cx: &gpui::App) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|e| e.read(cx).value().as_str() != self.patch)
    }
}

/// What the user wrote of a patch, an edit or a note, when the agent cancelled it.
pub(crate) struct Withdrawn {
    pub(crate) text: Entity<TextareaState>,
    /// What the box held before they wrote there.
    began: String,
}

impl Withdrawn {
    pub(crate) fn written(&self, cx: &gpui::App) -> bool {
        self.text.read(cx).value().trim() != self.began.trim()
    }
}

/// The patch accepted last, which can be taken back (AGENT-7).
pub struct Taken {
    /// Its proposal's id.
    pub id: u64,
    pub repo: Repo,
    /// What was applied, with the user's edits.
    pub patch: String,
    /// The files of it applied and not taken back.
    pub files: Vec<PathBuf>,
    renamed: Renamed,
    /// Whether they are all of its files.
    whole: bool,
    pub title: Option<String>,
    /// Whether it is the user's own replacement, of which the agent is not told.
    own: bool,
    /// Whether it is being taken back.
    pub undoing: bool,
}

/// Why a proposal git is working on refuses to change.
fn busy(id: u64) -> String {
    format!("git is still working on proposal {id}")
}

impl Workspace {
    /// Shows `patch` against `repo`'s work tree, as `patched` read it, as a diff in the focused
    /// pane, behind what is there while the user is writing about another patch. Returns the
    /// proposal's id and the diff view's.
    pub fn propose(
        &mut self,
        repo: Repo,
        patch: String,
        title: Option<String>,
        patched: Patched,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(u64, u64), String> {
        let (paths, replaces) = (patched.paths.clone(), patched.replaces);
        let renamed = patched.renamed.clone();
        let writing = |p: &Proposing| {
            p.status == ProposalStatus::Pending && (p.editor.is_some() || p.rejecting.is_some())
        };
        let behind = !self.holding && self.proposals.iter().any(writing);
        let view = self.resume(behind, window, cx, |this, window, cx| {
            this.proposal_diff(&repo, title.as_deref(), patched, window, cx)
        })?;
        let id = ids::next(Counted::Patch, cx);
        self.proposals.push(Proposing {
            id,
            repo,
            patch,
            title,
            replaces,
            view,
            paths,
            renamed,
            files: None,
            note: None,
            rejecting: None,
            status: ProposalStatus::Pending,
            error: None,
            failed: false,
            unapplied: false,
            edited: false,
            editor: None,
            cancelling: false,
            deciding: false,
        });
        self.choose_patch_in_front();
        cx.notify();
        Ok((id, view))
    }

    /// Opens the diff of a proposed patch's trees in the focused pane; returns its view.
    fn proposal_diff(
        &mut self,
        repo: &Repo,
        title: Option<&str>,
        patched: Patched,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        let Patched {
            base,
            proposed,
            read,
            replaces,
            ..
        } = patched;
        let view = self.open_diff_read(
            repo.clone(),
            None,
            base,
            Some(proposed),
            Some(read),
            None,
            window,
            cx,
        )?;
        if let Some(diff) = self.diff(view) {
            let label = match (title, replaces) {
                (Some(title), Some(_)) => format!("replace {title}"),
                (Some(title), None) => {
                    format!("proposed: {}", crate::chrome::plain_title(title))
                }
                (None, _) => "proposed patch".into(),
            };
            diff.update(cx, |diff, cx| {
                diff.label = Some(label);
                cx.notify();
            });
        }
        Ok(view)
    }

    /// Focuses proposal `id`'s diff, opening it again if its tab was closed, once git has read
    /// it.
    pub fn show_proposal(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let p = self.proposing(id)?;
        let (repo, patch, view, status) = (p.repo.clone(), p.patch.clone(), p.view, p.status);
        // A later one asked for replaces this one.
        let asked = self.next_show();
        if self.tabs().any(|t| t.id == view) {
            return self.focus_view(Some(view), None, window, cx);
        }
        let reading = cx.background_spawn(async move { Patched::read(&repo, &patch) });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.shows_asked != asked {
                    return;
                }
                let Ok(p) = this.proposing(id) else {
                    return;
                };
                if p.status != status {
                    return;
                }
                let (repo, title) = (p.repo.clone(), p.title.clone());
                let replaces = p.replaces;
                // The box kept of a cancelled one is still written in.
                let own = (this.patches_withdrawn.iter().map(|w| w.text.clone()))
                    .find(|text| focused(text, window, cx));
                let shown = read.and_then(|patched| {
                    let patched = Patched {
                        replaces,
                        ..patched
                    };
                    this.proposal_diff(&repo, title.as_deref(), patched, window, cx)
                });
                if let Some(text) = own {
                    text.update(cx, |text, cx| text.focus(window, cx));
                }
                let failed = match this.proposing(id) {
                    Ok(p) => match shown {
                        Ok(view) => {
                            p.view = view;
                            None
                        }
                        Err(error) => {
                            p.error = Some(error.clone());
                            Some(error)
                        }
                    },
                    Err(error) => Some(error),
                };
                if let Some(error) = failed {
                    this.tell(error, cx);
                }
                this.choose_patch_in_front();
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn proposing(&mut self, id: u64) -> Result<&mut Proposing, String> {
        self.proposals
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or(format!("no proposal {id}"))
    }

    /// Where proposal `id` stands.
    pub fn proposal(&self, id: u64) -> Result<Outcome, String> {
        let p = self
            .proposals
            .iter()
            .find(|p| p.id == id)
            .ok_or(format!("no proposal {id}"))?;
        Ok(Outcome::Proposal {
            proposal: id,
            status: p.status,
            error: p.error.clone(),
            edited: p.edited.then(|| p.patch.clone()),
            note: p.note.clone(),
            files: (p.files.clone()).filter(|_| p.status == ProposalStatus::Accepted),
        })
    }

    /// [`Self::proposal`] for the agent, which it tells once that accepting it failed: what
    /// waits for the user then ends, though the proposal is still pending.
    pub(crate) fn told_proposal(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
    ) -> Result<Outcome, String> {
        let p = self.proposing(id)?;
        let failed = std::mem::take(&mut p.failed) && p.status == ProposalStatus::Pending;
        if failed {
            cx.notify();
        }
        let mut outcome = self.proposal(id)?;
        if let (true, Outcome::Proposal { status, .. }) = (failed, &mut outcome) {
            *status = ProposalStatus::Failed;
        }
        Ok(outcome)
    }

    /// Opens the box editing pending proposal `id`'s patch, or closes it unsaved when not `open`.
    pub fn edit_proposal(
        &mut self,
        id: u64,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let p = self.proposing(id)?;
        if p.status != ProposalStatus::Pending {
            return Err(format!("proposal {id} is decided"));
        }
        if p.deciding {
            return Err(busy(id));
        }
        let typing = p.editor.take().is_some_and(|e| focused(&e, window, cx));
        p.cancelling = false;
        p.rejecting = None;
        p.editor = open.then(|| {
            let patch = p.patch.clone();
            let editor = cx.new(|cx| TextareaState::new(window, cx).rows(16));
            editor.update(cx, |state, cx| {
                state.set_value(patch, window, cx);
                state.focus(window, cx);
            });
            editor
        });
        if typing && !open {
            self.focus_shown(window, cx);
        }
        cx.notify();
        Ok(())
    }

    /// Replaces pending proposal `id`'s patch with `patch`, checked off the UI thread as when
    /// proposed, and shows it in the proposal's diff view; the box editing it closes. A patch
    /// that is refused leaves the box open, and the proposal and window say why.
    pub fn save_proposal(
        &mut self,
        id: u64,
        patch: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let p = self.proposing(id)?;
        if p.status != ProposalStatus::Pending {
            return Err(format!("proposal {id} is decided"));
        }
        if p.deciding {
            return Err(busy(id));
        }
        p.deciding = true;
        let repo = p.repo.clone();
        // What the box holds now: it stays open if more is typed while the patch is checked.
        let typed = p.editor.as_ref().map(|e| e.read(cx).value().to_string());
        let reading = cx.background_spawn(async move {
            Patched::read(&repo, &patch).map(|patched| (patch, patched))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = this.saved(id, read, typed, window, cx) {
                    this.tell(error, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }

    /// Takes in what checking an edit of proposal `id` read; `typed` is what its box held then.
    fn saved(
        &mut self,
        id: u64,
        read: Result<(String, Patched), String>,
        typed: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let p = self.proposing(id)?;
        p.deciding = false;
        let (patch, patched) = match read {
            Ok(read) => read,
            Err(error) => {
                p.error = Some(error.clone());
                p.unapplied = false;
                return Err(error);
            }
        };
        if patch != p.patch {
            p.patch = patch;
            p.edited = true;
        }
        if p.paths != patched.paths {
            p.paths = patched.paths;
            p.files = None;
        }
        p.renamed = patched.renamed;
        p.error = None;
        p.failed = false;
        p.cancelling = false;
        let same = p.editor.as_ref().map(|e| e.read(cx).value().to_string()) == typed;
        let typing = same && p.editor.take().is_some_and(|e| focused(&e, window, cx));
        let view = p.view;
        if typing {
            self.focus_shown(window, cx);
        }
        if let Some(diff) = self.diff(view) {
            diff.update(cx, |diff, cx| {
                diff.base = patched.base;
                diff.rev = Some(patched.proposed);
                diff.reload_with(patched.read.files, window, cx);
            });
        }
        Ok(())
    }

    /// Decides pending proposal `id`. `Accepted` applies it to the work tree off the UI thread:
    /// the outcome is still pending, and it stays so with the error when applying fails. Its
    /// diff view closes once it is decided.
    pub fn decide(
        &mut self,
        id: u64,
        status: ProposalStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Outcome, String> {
        let p = self.proposing(id)?;
        if p.status != ProposalStatus::Pending {
            return self.proposal(id);
        }
        if p.deciding {
            return Err(busy(id));
        }
        if status != ProposalStatus::Accepted {
            return self.settle(id, status, window, cx);
        }
        if p.files.as_ref().is_some_and(Vec::is_empty) {
            return Err(format!("no files of proposal {id} are chosen"));
        }
        let files = both_names(p.files.as_ref().unwrap_or(&p.paths), &p.renamed);
        let root = p.repo.root().to_path_buf();
        if let Some(why) = self.unsaved_among(&root, &files, cx) {
            let p = self.proposing(id)?;
            p.error = Some(why.clone());
            p.failed = true;
            p.unapplied = false;
            cx.notify();
            return Err(why);
        }
        let p = self.proposing(id)?;
        p.deciding = true;
        p.error = None;
        p.failed = false;
        p.unapplied = false;
        p.rejecting = None;
        let (repo, patch, files) = (p.repo.clone(), p.patch.clone(), p.files.clone());
        let applying =
            cx.background_spawn(async move { repo.apply_patch(&patch, files.as_deref()) });
        cx.spawn_in(window, async move |this, cx| {
            let applied = applying.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Ok(p) = this.proposing(id) else {
                    return;
                };
                p.deciding = false;
                match applied {
                    Ok(()) => {
                        if let Err(error) = this.settle(id, ProposalStatus::Accepted, window, cx) {
                            this.tell(error, cx);
                        }
                    }
                    Err(error) => {
                        p.error = Some(error.to_string());
                        p.failed = true;
                        p.unapplied = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        self.proposal(id)
    }

    /// Reject: asks for a note first, and rejects with it, which may be empty, when asked
    /// again. The user's own replacement is dropped at once.
    pub fn reject_proposal(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let p = self.proposing(id)?;
        let told = p.rejecting.is_some() || p.replaces.is_some();
        if p.status != ProposalStatus::Pending || told || p.deciding {
            return self
                .decide(id, ProposalStatus::Rejected, window, cx)
                .map(drop);
        }
        let note = cx.new(|cx| InputState::new(window, cx).placeholder("Why (optional)"));
        cx.subscribe_in(
            &note,
            window,
            move |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event
                    && let Err(error) = this.reject_proposal(id, window, cx)
                {
                    this.tell(error, cx);
                }
            },
        )
        .detach();
        note.update(cx, |note, cx| note.focus(window, cx));
        self.proposing(id)?.rejecting = Some(note);
        cx.notify();
        Ok(())
    }

    /// Closes the box Reject opened on proposal `id`, leaving it pending.
    fn keep_proposal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(p) = self.proposing(id) else {
            return;
        };
        let typing = p.rejecting.take().is_some_and(|e| {
            use gpui::Focusable;
            e.focus_handle(cx).is_focused(window)
        });
        if typing {
            self.focus_shown(window, cx);
        }
        cx.notify();
    }

    /// Chooses whether accepting proposal `id` applies its file `path`.
    pub fn choose_patch_file(
        &mut self,
        id: u64,
        path: &Path,
        chosen: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let p = self.proposing(id)?;
        if p.status != ProposalStatus::Pending {
            return Err(format!("proposal {id} is decided"));
        }
        if p.deciding {
            return Err(busy(id));
        }
        let before = p.files.take().unwrap_or_else(|| p.paths.clone());
        let files: Vec<PathBuf> = (p.paths.iter())
            .filter(|of| match of.as_path() == path {
                true => chosen,
                false => before.contains(of),
            })
            .cloned()
            .collect();
        p.files = (files.len() < p.paths.len()).then_some(files);
        cx.notify();
        Ok(())
    }

    /// Chooses every file of proposal `id`, or none.
    pub fn choose_patch_files(
        &mut self,
        id: u64,
        all: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let paths = self.proposing(id)?.paths.clone();
        for path in paths {
            self.choose_patch_file(id, &path, all, cx)?;
        }
        Ok(())
    }

    /// A checkbox for each file of a proposal that changes more than one.
    fn patch_files(&self, p: &Proposing, cx: &mut Context<Self>) -> Option<AnyElement> {
        if p.paths.len() < 2 {
            return None;
        }
        let id = p.id;
        let rows = p.paths.iter().enumerate().map(|(i, path)| {
            let chosen = p.files.as_ref().is_none_or(|files| files.contains(path));
            let name = crate::chrome::path_text(path);
            let path = path.clone();
            div()
                .debug_selector(move || format!("patch-file-{i}"))
                .text_xs()
                .child(
                    Checkbox::new(("patch-file", i))
                        .label(name)
                        .checked(chosen)
                        .disabled(p.deciding)
                        .on_click(cx.listener(move |this, chosen: &bool, _, cx| {
                            if let Err(error) = this.choose_patch_file(id, &path, *chosen, cx) {
                                this.tell(error, cx);
                            }
                        })),
                )
        });
        Some(
            crate::chrome::section_body(("patch-files", id))
                .gap_1()
                .children(rows)
                .into_any_element(),
        )
    }

    /// Records pending proposal `id` as decided, once an accepted one is applied, and closes its
    /// diff view and its box, which stays with what the user wrote when the agent cancelled it.
    fn settle(
        &mut self,
        id: u64,
        status: ProposalStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Outcome, String> {
        let p = self.proposing(id)?;
        let edited = p.has_unsaved_edit(cx);
        p.status = status;
        p.error = None;
        let rejecting = p.rejecting.take();
        if status == ProposalStatus::Rejected
            && let Some(note) = &rejecting
        {
            let note = note.read(cx).value().trim().to_owned();
            p.note = (!note.is_empty()).then_some(note);
        }
        if status == ProposalStatus::Accepted {
            self.taken = Some(Taken {
                id,
                repo: p.repo.clone(),
                patch: p.patch.clone(),
                files: p.files.clone().unwrap_or_else(|| p.paths.clone()),
                renamed: p.renamed.clone(),
                whole: p.files.is_none(),
                title: p.title.clone(),
                own: p.replaces.is_some(),
                undoing: false,
            });
        }
        let p = self.proposing(id)?;
        let settled = (p.replaces.is_none()).then(|| p.settled(p.outcome()));
        let editor = p.editor.take();
        let typing = editor.as_ref().is_some_and(|e| focused(e, window, cx))
            || rejecting.as_ref().is_some_and(|e| {
                use gpui::Focusable;
                e.focus_handle(cx).is_focused(window)
            });
        let view = p.view;
        let note = rejecting.map(|note| note.read(cx).value().to_string());
        let wrote = edited || note.as_ref().is_some_and(|note| !note.trim().is_empty());
        let withdrawn = status == ProposalStatus::Cancelled && (typing || wrote);
        let began = editor.as_ref().map(|_| p.patch.clone());
        if withdrawn {
            let text = editor.or_else(|| {
                let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 10));
                fill(&text, note?, window, cx);
                Some(text)
            });
            self.patches_withdrawn.extend(text.map(|text| Withdrawn {
                text,
                began: began.unwrap_or_default(),
            }));
        }
        if let Some(settled) = settled {
            let owner = match status {
                ProposalStatus::Cancelled => Owner::Agent,
                _ => Owner::User,
            };
            self.record_apart(settled, owner, cx);
        }
        let in_front = self.shown() == Some(view);
        if self.tabs().any(|t| t.id == view)
            && let Err(error) = self.close(view, window, cx)
        {
            log::warn!("{error}");
        }
        // The next patch waiting takes its place.
        if in_front
            && let Some(next) = self.shown_proposal().map(|p| p.id)
            && let Err(error) = self.show_proposal(next, window, cx)
        {
            self.tell(error, cx);
        }
        if typing {
            // The box the user was typing in went: the focus moves on, held or not.
            let holding = std::mem::take(&mut self.holding);
            self.refocused |= holding;
            let last = self.patches_withdrawn.last().filter(|_| withdrawn);
            match last.map(|w| w.text.clone()) {
                Some(text) => text.update(cx, |text, cx| text.focus(window, cx)),
                None => self.focus_shown(window, cx),
            }
            self.holding = holding;
        }
        self.leave_decided_patches(cx);
        cx.notify();
        self.proposal(id)
    }

    /// Takes the patch accepted last back out of the work tree, only its changes to `file` when
    /// given, off the UI thread, and tells the agent whose it was with a message. When it no
    /// longer applies in reverse, nothing changes and the window says why.
    pub fn undo_patch(
        &mut self,
        file: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let taken = self.taken.as_ref().ok_or("no patch was accepted")?;
        if taken.undoing {
            return Err("the patch is being taken back".into());
        }
        let files = file.as_ref().map_or(&taken.files[..], std::slice::from_ref);
        let files = both_names(files, &taken.renamed);
        if let Some(why) = self.unsaved_among(taken.repo.root(), &files, cx) {
            return Err(why);
        }
        let taken = self.taken.as_mut().ok_or("no patch was accepted")?;
        taken.undoing = true;
        let (id, repo, patch) = (taken.id, taken.repo.clone(), taken.patch.clone());
        let (title, own) = (taken.title.clone(), taken.own);
        let only = match &file {
            Some(file) => Some(vec![file.clone()]),
            None => (!taken.whole).then(|| taken.files.clone()),
        };
        let reverted =
            cx.background_spawn(async move { repo.revert_patch(&patch, only.as_deref()) });
        cx.spawn(async move |this, cx| {
            let result = reverted.await;
            let _ = this.update(cx, |this, cx| {
                // Another patch may have been accepted meanwhile.
                let shown = this.taken.as_ref().is_some_and(|t| t.id == id);
                match result {
                    Ok(()) => {
                        if let Some(taken) = this.taken.as_mut().filter(|_| shown) {
                            taken.undoing = false;
                            taken.whole = false;
                            (taken.files).retain(|of| file.as_ref().is_some_and(|f| f != of));
                            if taken.files.is_empty() {
                                this.taken = None;
                            }
                        }
                        if !own {
                            let title = title.map_or_else(String::new, |t| format!(" ({t})"));
                            let of = (file.as_ref())
                                .map_or_else(String::new, |f| format!("{} of ", f.display()));
                            this.messages.push(Message {
                                note: format!(
                                    "The user took back {of}patch {id}{title}; its changes were \
                                     removed from the work tree."
                                ),
                                selection: None,
                            });
                            let said = (file.as_ref()).map_or("undone".into(), |file| {
                                format!("undone in {}", file.display())
                            });
                            if let Ok(did) = this.proposing(id).map(|p| p.settled(said)) {
                                this.record_apart(did, Owner::User, cx);
                            }
                        }
                    }
                    Err(error) => {
                        if let Some(taken) = this.taken.as_mut().filter(|_| shown) {
                            taken.undoing = false;
                        }
                        this.tell(format!("could not take the patch back: {error}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }

    /// The line saying which patch was accepted last, with buttons to take it back and to
    /// drop the line, and each of its files with one to take only that back.
    fn taken_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let taken = self.taken.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let what = taken.title.clone().unwrap_or_else(|| "patch".into());
        let pending = self.shown_proposal().is_some();
        let undo = Button::new("undo-patch")
            .ghost()
            .xsmall()
            .label("Undo")
            .disabled(taken.undoing)
            .tooltip("Take its changes out of the work tree")
            .debug_selector(|| "undo-patch".into())
            .on_click(cx.listener(|this, _, _, cx| {
                if let Err(error) = this.undo_patch(None, cx) {
                    this.tell(error, cx);
                }
            }));
        let dismiss = Button::new("dismiss-patch")
            .ghost()
            .xsmall()
            .icon(IconName::X)
            .tooltip("Dismiss")
            .debug_selector(|| "dismiss-patch".into())
            .on_click(cx.listener(|this, _, _, cx| {
                this.taken = None;
                cx.notify();
            }));
        let said = match taken.own {
            true => format!("Replaced {what}").into_any_element(),
            false => crate::chrome::title_line(&format!("Accepted {what}"), cx).into_any_element(),
        };
        let line = h_flex()
            .gap_2()
            .text_sm()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(said),
            )
            .child(undo)
            .child(dismiss);
        let files = (taken.files.len() > 1).then(|| {
            crate::chrome::section_body("taken-files")
                // A pending one has the rest of the panel.
                .when(pending, |d| d.max_h_40())
                .children(
                    (taken.files.iter().enumerate())
                        .map(|(i, path)| self.taken_file(i, path, taken.undoing, cx)),
                )
        });
        Some(
            v_flex()
                .min_h_0()
                .px_3()
                .py_2()
                .gap_1()
                .child(line)
                .children(files)
                .into_any_element(),
        )
    }

    /// File `path` of the patch accepted last, with a button to take its changes back.
    fn taken_file(
        &self,
        i: usize,
        path: &Path,
        undoing: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let file = path.to_path_buf();
        h_flex()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .truncate_path()
                    .child(crate::chrome::path_text(path)),
            )
            .child(
                Button::new(("undo-patch-file", i))
                    .ghost()
                    .xsmall()
                    .label("Undo")
                    .disabled(undoing)
                    .tooltip("Take the changes to this file out of the work tree")
                    .debug_selector(move || format!("undo-patch-file-{i}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = this.undo_patch(Some(file.clone()), cx) {
                            this.tell(error, cx);
                        }
                    })),
            )
    }

    /// The pending proposal shown: the one whose diff was in front last, or that was stepped to,
    /// while it is pending, else the oldest.
    pub fn shown_proposal(&self) -> Option<&Proposing> {
        let pending = |p: &&Proposing| p.status == ProposalStatus::Pending;
        let chosen = (self.proposal_shown)
            .and_then(|id| self.proposals.iter().find(|p| p.id == id))
            .filter(pending);
        chosen.or_else(|| self.proposals.iter().find(pending))
    }

    /// Has the panel show the patch whose diff is in front, when one is.
    pub(crate) fn choose_patch_in_front(&mut self) {
        let front = self.shown();
        // Two of the same changes are shown in one view.
        if self.shown_proposal().is_some_and(|p| Some(p.view) == front) {
            return;
        }
        let shown = (self.proposals.iter())
            .find(|p| p.status == ProposalStatus::Pending && Some(p.view) == front);
        if let Some(id) = shown.map(|p| p.id) {
            self.proposal_shown = Some(id);
        }
    }

    /// Whether a pane shows the diff of `p`.
    fn patch_in_view(&self, p: &Proposing) -> bool {
        (self.panes().iter()).any(|pane| pane.tabs.get(pane.active).is_some_and(|t| t.id == p.view))
    }

    /// Shows the pending proposal `by` after the shown one, around the ends, and its diff.
    pub fn step_proposal(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let pending: Vec<u64> = (self.proposals.iter())
            .filter(|p| p.status == ProposalStatus::Pending)
            .map(|p| p.id)
            .collect();
        let shown = self.shown_proposal().map(|p| p.id);
        let Some(at) = pending.iter().position(|&id| Some(id) == shown) else {
            return;
        };
        let next = (at as isize + by).rem_euclid(pending.len() as isize);
        self.choose_proposal(pending[next as usize], window, cx);
    }

    /// Shows proposal `id` in the panel, and its diff, while it is pending.
    pub(crate) fn choose_proposal(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !(self.proposals.iter()).any(|p| p.id == id && p.status == ProposalStatus::Pending) {
            return;
        }
        self.proposal_shown = Some(id);
        if let Err(error) = self.show_proposal(id, window, cx) {
            self.tell(error, cx);
        }
        cx.notify();
    }

    /// The patch section of the side panel: the patch accepted last, what was written of one the
    /// agent cancelled, and the pending proposal shown.
    pub(crate) fn proposal_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let taken = self.taken_line(cx);
        let withdrawn = self.patches_withdrawn.iter().map(|Withdrawn { text, .. }| {
            let id = text.entity_id();
            let close = cx.listener(move |this, _, window, cx| {
                let at = |w: &Withdrawn| w.text.entity_id() == id;
                let Some(at) = this.patches_withdrawn.iter().position(at) else {
                    return;
                };
                let gone = this.patches_withdrawn.remove(at);
                if focused(&gone.text, window, cx) {
                    this.focus_shown(window, cx);
                }
                this.leave_decided_patches(cx);
                cx.notify();
            });
            let said = "The agent withdrew the patch you wrote this for";
            let foot = crate::chrome::withdrawn(said, text, close, cx).border_t_0();
            div().id(("withdrawn", id)).px_3().child(foot)
        });
        let withdrawn: Vec<_> = withdrawn.collect();
        let pending = self.pending_panel(cx);
        if taken.is_none() && withdrawn.is_empty() {
            return pending;
        }
        Some(
            v_flex()
                .flex_1()
                .min_h_0()
                .children(taken)
                .children(withdrawn)
                .children(pending)
                .into_any_element(),
        )
    }

    /// The panel of the pending proposal shown, if there is one.
    fn pending_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.shown_proposal()?;
        let id = p.id;
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let waiting = || (self.proposals.iter()).filter(|p| p.status == ProposalStatus::Pending);
        let pending = waiting().count();
        let at = waiting().position(|p| p.id == id).unwrap_or_default();
        let previous = cx.listener(|this, _, window, cx| this.step_proposal(-1, window, cx));
        let next = cx.listener(|this, _, window, cx| this.step_proposal(1, window, cx));
        let all = p.paths.len();
        let chosen = p.files.as_ref().map_or(all, Vec::len);
        let files = match all {
            1 => "1 file".to_string(),
            n if chosen < n => format!("{chosen} of {n} files"),
            n => format!("{n} files"),
        };
        let files = match p.replaces.filter(|_| chosen == all) {
            Some(1) => format!("1 place in {files}"),
            Some(places) => format!("{places} places in {files}"),
            None => files,
        };
        let own = p.replaces.is_some();
        // Only what the user can see is applied.
        let in_view = self.patch_in_view(p);
        let accept = cx.listener(move |this, _, window, cx| {
            if let Err(error) = this.decide(id, ProposalStatus::Accepted, window, cx) {
                this.tell(error, cx);
            }
        });
        let reject = cx.listener(move |this, _, window, cx| {
            if let Err(error) = this.reject_proposal(id, window, cx) {
                this.tell(error, cx);
            }
        });
        let rejecting = p.rejecting.clone();
        let asking = rejecting.is_some();
        let (edited, deciding) = (p.edited, p.deciding);
        if let Some(editor) = p.editor.clone() {
            let save = cx.listener(move |this, _, window, cx| {
                let patch = this
                    .proposals
                    .iter()
                    .find(|p| p.id == id)
                    .and_then(|p| p.editor.as_ref())
                    .map(|e| e.read(cx).value().to_string());
                if let Some(patch) = patch
                    && let Err(error) = this.save_proposal(id, patch, window, cx)
                {
                    this.tell(error, cx);
                }
            });
            // Dropping an edited box asks first.
            let cancel = cx.listener(move |this, _, window, cx| {
                if let Some(p) = this.proposals.iter_mut().find(|p| p.id == id)
                    && !p.cancelling
                    && p.has_unsaved_edit(cx)
                {
                    p.cancelling = true;
                    cx.notify();
                    return;
                }
                if let Err(error) = this.edit_proposal(id, false, window, cx) {
                    this.tell(error, cx);
                }
            });
            let keep = cx.listener(move |this, _, _, cx| {
                if let Some(p) = this.proposals.iter_mut().find(|p| p.id == id) {
                    p.cancelling = false;
                    cx.notify();
                }
            });
            return Some(
                v_flex()
                    .id("proposal")
                    .flex_none()
                    .gap_2()
                    .p_3()
                    .child(div().text_sm().font_semibold().child("Edit the patch"))
                    .child(
                        Textarea::new(&editor)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_xs(),
                    )
                    .children(
                        p.said()
                            .map(|e| div().text_xs().text_color(danger).child(e)),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("save-patch")
                                    .primary()
                                    .label("Save")
                                    .disabled(deciding)
                                    .on_click(save),
                            )
                            .map(|row| {
                                if !p.cancelling {
                                    return row.child(
                                        Button::new("cancel-patch-edit")
                                            .ghost()
                                            .label("Cancel")
                                            .disabled(deciding)
                                            .debug_selector(|| "cancel-patch-edit".into())
                                            .on_click(cancel),
                                    );
                                }
                                row.child(
                                    Button::new("confirm-cancel-patch-edit")
                                        .danger()
                                        .label("Confirm: drop edits")
                                        .disabled(deciding)
                                        .debug_selector(|| "confirm-cancel-patch-edit".into())
                                        .on_answer(cancel),
                                )
                                .child(
                                    Button::new("keep-patch-edit")
                                        .ghost()
                                        .label("Not yet")
                                        .disabled(deciding)
                                        .on_click(keep),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }
        let edit = cx.listener(move |this, _, window, cx| {
            if let Err(error) = this.edit_proposal(id, true, window, cx) {
                this.tell(error, cx);
            }
        });
        let choose = |name: &'static str, label: &'static str, all: bool| {
            (Button::new(name).ghost().xsmall())
                .label(label)
                .disabled(deciding)
                .debug_selector(move || name.into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Err(error) = this.choose_patch_files(id, all, cx) {
                        this.tell(error, cx);
                    }
                }))
        };
        let choices = (all > 2).then(|| {
            (h_flex().flex_none())
                .child(choose("choose-all-files", "All", true))
                .child(choose("choose-no-files", "None", false))
        });
        Some(
            v_flex()
                .id("proposal")
                .flex_1()
                .min_h_0()
                .gap_2()
                .p_3()
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .child(div().font_semibold().child(if own {
                            "Replace"
                        } else {
                            "Proposed patch"
                        }))
                        .when(pending > 1, |d| {
                            d.child(crate::chrome::pager("patch", at, pending, previous, next))
                        }),
                )
                .children((p.title.as_ref()).map(|t| div().child(crate::chrome::title(t, cx))))
                .child(
                    (h_flex().justify_between())
                        .child(div().text_xs().text_color(muted).child(if edited {
                            format!("{files}, edited")
                        } else {
                            files
                        }))
                        .children(choices),
                )
                .children(self.patch_files(p, cx))
                .children(
                    p.said()
                        .map(|e| div().text_xs().text_color(danger).child(e)),
                )
                .children(rejecting.map(|note| Input::new(&note).small()))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("accept-patch")
                                .primary()
                                .label(if own { "Replace" } else { "Accept" })
                                .disabled(deciding || chosen == 0 || !in_view)
                                .when(!in_view, |button| button.tooltip("Show its diff first"))
                                .debug_selector(|| "accept-patch".into())
                                .on_click(accept),
                        )
                        .child(
                            Button::new("reject-patch")
                                .outline()
                                .label(if own { "Cancel" } else { "Reject" })
                                .disabled(deciding)
                                .debug_selector(|| "reject-patch".into())
                                .on_click(reject),
                        )
                        .when(asking, |row| {
                            row.child(
                                Button::new("keep-patch")
                                    .ghost()
                                    .label("Not yet")
                                    .debug_selector(|| "keep-patch".into())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.keep_proposal(id, window, cx)
                                    })),
                            )
                        })
                        .when(!own, |row| {
                            row.child(
                                Button::new("edit-patch")
                                    .outline()
                                    .label("Edit")
                                    .disabled(deciding)
                                    .on_click(edit),
                            )
                        })
                        .child(
                            Button::new("show-patch")
                                .map(|button| match in_view {
                                    true => button.outline(),
                                    false => button.primary(),
                                })
                                .label("Show")
                                .debug_selector(|| "show-patch".into())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Err(error) = this.show_proposal(id, window, cx) {
                                        this.tell(error, cx);
                                    }
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}
