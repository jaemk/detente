//! What a window showed lately, listed to go back to (WORKSP-2).

use std::path::Path;

use detente_core::recent::Reopen;
use gpui::{App, Context, Window};

use crate::palette::Entry;
use crate::workspace::{Tab, Workspace};

/// How many are kept.
const KEPT: usize = 50;

/// What a tab showed.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// It can be shown again.
    Again(Reopen),
    /// Only the tab of this view shows it.
    Tab(u64),
}

/// Show this again, chosen in the list of [`crate::GoToRecent`].
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct ShowUsed(pub What);

/// Something shown, and how it is listed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Used {
    what: What,
    title: String,
    /// The file's path, or the title in full.
    doc: String,
}

impl What {
    fn of(tab: &Tab, cx: &App) -> Self {
        crate::reopen::of(&tab.view, cx).map_or(What::Tab(tab.id), What::Again)
    }

    /// Whether both are one thing: a file is at whatever line.
    fn same(&self, other: &Self) -> bool {
        fn file(what: &What) -> Option<(&Path, &Path, Option<&str>)> {
            match what {
                What::Again(Reopen::Code {
                    root, rev, path, ..
                }) => Some((root, path, rev.as_deref())),
                _ => None,
            }
        }
        match (file(self), file(other)) {
            (Some(one), Some(another)) => one == another,
            _ => self == other,
        }
    }
}

impl Used {
    fn of(tab: &Tab, cx: &App) -> Self {
        let what = What::of(tab, cx);
        let label = tab.view.label(cx);
        let title = tab.view.title(cx);
        let doc = match &what {
            What::Again(Reopen::Code { path, .. }) => crate::chrome::path_text(path),
            _ => title.strip_prefix("detente: ").unwrap_or(&title).to_owned(),
        };
        Used {
            what,
            title: label.strip_suffix(" *").unwrap_or(&label).to_owned(),
            doc,
        }
    }

    /// The repository of what is shown again.
    fn root(&self) -> Option<&Path> {
        match &self.what {
            What::Tab(_) => None,
            What::Again(
                Reopen::Code { root, .. }
                | Reopen::Diff { root, .. }
                | Reopen::Pull { root, .. }
                | Reopen::Issue { root, .. }
                | Reopen::Run { root, .. },
            ) => Some(root),
        }
    }
}

impl Workspace {
    fn shown_tab(&self) -> Option<&Tab> {
        let pane = self.panes().into_iter().find(|p| p.id == self.focused)?;
        pane.tabs.get(pane.active)
    }

    /// Puts what is shown last in the list.
    pub(crate) fn note_used(&mut self, cx: &App) {
        let Some(now) = self.shown_tab().map(|tab| Used::of(tab, cx)) else {
            return;
        };
        if self.used.last() == Some(&now) {
            return;
        }
        self.used.retain(|used| !used.what.same(&now.what));
        self.used.push(now);
        if self.used.len() > KEPT {
            self.used.remove(0);
        }
    }

    /// Lists what was shown in this window, last first and without what is shown now, then the
    /// tabs not looked at yet, to go to one. When it is listed already, chooses the next one, so
    /// the same key goes on through them.
    pub fn list_used(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listed = (self.palette.as_ref())
            .and_then(|palette| palette.entries.first())
            .is_some_and(|entry| entry.action.as_any().is::<ShowUsed>());
        if listed {
            return self.palette_move(1, cx);
        }
        self.note_used(cx);
        let mut used: Vec<Used> = self.used.iter().rev().cloned().collect();
        for tab in self.tabs() {
            let of = Used::of(tab, cx);
            if !used.iter().any(|used| used.what.same(&of.what)) {
                used.push(of);
            }
        }
        let now = self.shown_tab().map(|tab| What::of(tab, cx));
        used.retain(|used| {
            let open = match used.what {
                What::Tab(id) => self.tabs().any(|tab| tab.id == id),
                What::Again(_) => true,
            };
            open && !now.as_ref().is_some_and(|now| now.same(&used.what))
        });
        if used.is_empty() {
            return self.tell("nothing else was shown in this window yet", cx);
        }
        let here = self.repository().map(Path::to_path_buf);
        let entries = used.into_iter().map(|used| {
            let elsewhere = used.root().filter(|root| Some(*root) != here.as_deref());
            let name = elsewhere.and_then(Path::file_name);
            let name = name.map(|name| name.to_string_lossy().into_owned());
            // A file at the root, and a title that is not cut, are not said twice.
            let doc = (used.doc != used.title).then_some(used.doc);
            let doc = match (doc, name) {
                (Some(doc), Some(name)) => Some(format!("{doc} in {name}")),
                (None, Some(name)) => Some(format!("in {name}")),
                (doc, None) => doc,
            };
            Entry::new(ShowUsed(used.what), used.title, doc).found_by_doc()
        });
        self.palette_show(
            entries.collect(),
            "Go to a tab or file shown lately",
            "nothing shown lately matches",
            window,
            cx,
        );
    }

    /// Shows what was shown last before what is shown now, of what can be shown again.
    pub fn show_previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_used(cx);
        let now = self.shown_tab().map(|tab| What::of(tab, cx));
        let open = |what: &What| match what {
            What::Tab(id) => self.tabs().any(|tab| tab.id == *id),
            What::Again(_) => true,
        };
        let is_now = |what: &What| now.as_ref().is_some_and(|now| now.same(what));
        let before = (self.used.iter().rev())
            .map(|used| &used.what)
            .find(|what| open(what) && !is_now(what));
        match before.cloned() {
            Some(before) => self.show_used(&before, window, cx),
            None => self.tell("nothing else was shown in this window yet", cx),
        }
    }

    /// Shows `what`: the tab that has it, else in one made for it.
    pub(crate) fn show_used(&mut self, what: &What, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.panes().into_iter().find_map(|pane| {
            let has = |tab: &Tab| What::of(tab, cx).same(what);
            Some((pane.id, pane.tabs.iter().position(has)?))
        });
        match (open, what) {
            (Some((pane, index)), _) => self.activate(pane, index, window, cx),
            (None, What::Again(what)) => self.reopen(what.clone(), None, window, cx),
            (None, What::Tab(_)) => self.tell("its tab is closed", cx),
        }
    }
}
