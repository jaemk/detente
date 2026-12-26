//! What is typed in vim's `/` and `:` boxes: the texts typed before, the files of `:e` and the like
//! completed, and registers put in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Weak;

use detente_core::navigate::Location;
use detente_core::vim;
use gpui::base::input::RopeExt;
use gpui::{Context, WeakEntity, Window};

use super::{Pending, Played, Register, Search, from_root};
use crate::code::CodeView;

/// How many texts typed in each box are kept.
const KEPT: usize = 200;

/// A mark of an uppercase letter.
pub struct SetMarkOf {
    /// Where it was set.
    pub at: Location,
    /// The view it was set in, whose own keeps to its line as the text changes.
    pub by: WeakEntity<CodeView>,
    /// That view's editor, which it knows itself by.
    pub editor: gpui::EntityId,
}

/// What vim mode shares between files and windows, as vim does between its buffers.
#[derive(Default)]
pub struct Shared {
    /// The registers: `"` is the unnamed one every yank and delete sets, `0` the last yank's,
    /// and `a` to `z` are named.
    pub registers: HashMap<char, Register>,
    /// The recorded macros, by register.
    pub macros: HashMap<char, Vec<gpui::Keystroke>>,
    /// The register of the last macro played, for `@@`.
    pub last_macro: Option<char>,
    /// The macro being recorded, in whichever file is typed in: its register and the keys so far.
    pub recording: Option<(char, Vec<gpui::Keystroke>)>,
    /// The keys being typed for `@` and `.`: a macro's wait for those of what it plays, the last.
    pub(super) played: Vec<Played>,
    /// Held while [`Shared::played`] are typed.
    pub(super) typing: Weak<()>,
    /// The keys of the last change, which `.` types again.
    pub last_change: Vec<gpui::Keystroke>,
    /// The last search, for `n` and `N`.
    pub search: Option<Search>,
    /// The last `:s`: its pattern, replacement, and flags.
    pub last_substitute: Option<(String, String, vim::SubstituteFlags)>,
    /// The marks of uppercase letters, by the root of the repository they were set in.
    pub marks: HashMap<(PathBuf, char), SetMarkOf>,
    /// What was entered after `/` and `?`, and after `:`, each text once, the last one last.
    searches: Vec<String>,
    commands: Vec<String>,
}

impl gpui::Global for Shared {}

impl Shared {
    /// Whether `@` or `.` is typing keys: not once the window it typed them in is closed.
    pub(super) fn playing(&self) -> bool {
        !self.played.is_empty() && self.typing.strong_count() > 0
    }

    fn typed(&mut self, ex: bool) -> &mut Vec<String> {
        match ex {
            true => &mut self.commands,
            false => &mut self.searches,
        }
    }

    /// Keeps `text`, entered in the box for an ex command (`ex`) or a search.
    pub(super) fn entered(&mut self, text: &str, ex: bool) {
        if text.trim().is_empty() {
            return;
        }
        let kept = self.typed(ex);
        kept.retain(|kept| kept != text);
        kept.push(text.to_owned());
        if kept.len() > KEPT {
            kept.remove(0);
        }
    }
}

/// Where the keys of a box went on from what was typed in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offered {
    /// To the `back`th text before that starts with what was `typed` (up, down).
    Before { typed: String, back: usize },
    /// To one of the files that what was typed can be completed to (tab).
    Files { all: Vec<String>, at: usize },
}

impl CodeView {
    /// Puts `text` in the box, as one offered for what was typed.
    fn vim_offer(
        &mut self,
        text: &str,
        offered: Offered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim_search.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            let end = input.text().offset_to_position(text.len());
            input.set_cursor_position(end, window, cx);
        });
        // Setting it says nothing of a change.
        self.vim_search_typed(cx);
        self.vim.offered = Some(offered);
        cx.notify();
    }

    /// Puts the text entered before the one in the box there, of those that start with what was
    /// typed, or with `older` false the one after it, up to what was typed.
    pub(super) fn vim_typed_before(
        &mut self,
        older: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (typed, back) = match self.vim.offered.take() {
            Some(Offered::Before { typed, back }) => (typed, back),
            _ => (self.vim_search.read(cx).value().to_string(), 0),
        };
        let to = match older {
            true => back + 1,
            false => back.saturating_sub(1),
        };
        let kept = cx.global_mut::<Shared>().typed(self.vim.ex);
        let mut matching = (kept.iter().rev()).filter(|kept| kept.starts_with(&typed));
        let text = match to {
            0 => Some(typed.clone()),
            to => matching.nth(to - 1).cloned(),
        };
        let (text, back) = match text {
            Some(text) => (text, to),
            None => {
                self.vim.offered = Some(Offered::Before { typed, back });
                return self.vim_beep(cx);
            }
        };
        self.vim_offer(&text, Offered::Before { typed, back }, window, cx);
    }

    /// Completes the file that an ex command is given, from the repository's root, else from beside
    /// the shown file; again, goes on through those it can be, or back.
    pub(super) fn vim_complete(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.vim.ex {
            return;
        }
        let text = self.vim_search.read(cx).value().to_string();
        let Some(start) = vim::ex_file(&text) else {
            return;
        };
        let (all, at) = match self.vim.offered.take() {
            Some(Offered::Files { all, at }) => {
                let by = if back { all.len() - 1 } else { 1 };
                let at = (at + by) % all.len();
                (all, at)
            }
            _ => {
                let root = self.repo().root().to_path_buf();
                let beside = self.location.path.parent().unwrap_or(Path::new(""));
                let typed = &text[start..];
                let all = [Path::new(""), beside]
                    .into_iter()
                    .map(|dir| files_from(&root, dir, typed))
                    .find(|found| !found.is_empty());
                let Some(all) = all else {
                    return self.vim_beep(cx);
                };
                let at = if back { all.len() - 1 } else { 0 };
                (all, at)
            }
        };
        let done = format!("{}{}", &text[..start], all[at]);
        // The only one is taken: the next key completes what is in it.
        let only = all.len() == 1;
        self.vim_offer(&done, Offered::Files { all, at }, window, cx);
        if only {
            self.vim.offered = None;
        }
    }

    /// Puts the word at the cursor of the text in the box (`ctrl-r ctrl-w`).
    pub(super) fn vim_box_word(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, at) = self.vim_at(cx);
        match vim::word_at(&text, at) {
            Some((_, word)) => self.vim_box_put(word, window, cx),
            None => self.vim_beep(cx),
        }
    }

    /// Puts `text` in the box, at its cursor: its first line.
    pub(super) fn vim_box_put(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let line = text.lines().next().unwrap_or_default().to_owned();
        (self.vim_search).update(cx, |input, cx| input.replace(line, window, cx));
        self.vim_search_typed(cx);
    }

    /// Waits for the letter of the register to put in the box, or in the text in insert mode.
    pub(super) fn vim_await_register(&mut self, cx: &mut Context<Self>) {
        let count = self.vim.count;
        self.vim_pend(Pending::InsertRegister, cx);
        // One typed before the search (`3/foo`).
        if self.vim.typing.is_some() {
            self.vim.count = count;
        }
    }
}

/// The files and folders in `root` that `typed`, from its folder `dir`, is the start of, as they are
/// typed whole: a folder with a `/`.
fn files_from(root: &Path, dir: &Path, typed: &str) -> Vec<String> {
    let (folder, name) = match typed.rfind('/') {
        Some(slash) => typed.split_at(slash + 1),
        None => ("", typed),
    };
    let listed = match (folder, dir.as_os_str().is_empty()) {
        ("", true) => Some(root.to_path_buf()),
        ("", false) => Some(root.join(dir)),
        _ => from_root(root, dir, folder).map(|path| root.join(path)),
    };
    let Some(Ok(listed)) = listed.map(std::fs::read_dir) else {
        return Vec::new();
    };
    let mut found: Vec<String> = (listed.flatten())
        .filter_map(|entry| {
            let own = entry.file_name().into_string().ok()?;
            // Hidden ones once the dot is typed, and git's own never.
            let shown = own.starts_with(name) && (name.starts_with('.') || !own.starts_with('.'));
            let is_folder = entry.path().is_dir();
            (shown && own != ".git")
                .then(|| format!("{folder}{own}{}", if is_folder { "/" } else { "" }))
        })
        .collect();
    found.sort();
    found
}
