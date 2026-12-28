//! Making, renaming, copying, moving, and trashing files from the file tree (WORKSP-18).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use detente_core::command::{Unsaved, UnsavedFile};
use detente_core::files;
use detente_core::navigate::Location;
use gpui::{AppContext as _, Context, Entity, PromptLevel, Window};

use crate::chrome::path_text;
use crate::code::CodeView;
use crate::palette::{Entry, Typed};
use crate::workspace::Workspace;

/// Make `change` in the work tree at `root`: the choice made in the palette's list.
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = detente, no_json, no_register)]
pub struct ChangeFiles {
    pub root: PathBuf,
    pub change: Change,
}

/// A change to the files of a work tree, by paths from its root.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    File(PathBuf),
    Folder(PathBuf),
    /// Move the first to the second.
    Rename(PathBuf, PathBuf),
    /// Copy the first to the second.
    Copy(PathBuf, PathBuf),
    Trash(PathBuf),
}

/// What asks for a change to the files, with what the tree's cursor or the shown view is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    File,
    Folder,
    Rename,
    Copy,
    Trash,
}

/// Moves the file or directory at an absolute path to the trash.
type TrashFn = dyn Fn(&Path) -> Result<(), String> + Send + Sync;

/// What moves a file to the trash. The system's; another in tests.
#[derive(Clone)]
pub struct Trash(pub Arc<TrashFn>);

impl gpui::Global for Trash {}

impl Default for Trash {
    fn default() -> Self {
        Trash(Arc::new(|path| {
            let now = jiff::ZonedDateTime::now();
            files::trash(path, &now.strftime("%Y-%m-%dT%H:%M:%S").to_string())
        }))
    }
}

/// A row of the file tree being dragged into a directory.
#[derive(Clone)]
pub struct DraggedFile {
    /// The work tree listed when the drag began.
    pub root: PathBuf,
    /// From the repository root.
    pub path: PathBuf,
}

impl Change {
    /// Makes the change in the work tree at `root`, and says what was done.
    fn make(&self, root: &Path, trash: &Trash) -> Result<String, String> {
        match self {
            Change::File(path) => {
                files::create_file(root, path)?;
                Ok(format!("made {}", path_text(path)))
            }
            Change::Folder(path) => {
                files::create_folder(root, path)?;
                Ok(format!("made {}/", path_text(path)))
            }
            Change::Rename(from, to) => {
                files::rename(root, from, to)?;
                Ok(format!("moved {} to {}", path_text(from), path_text(to)))
            }
            Change::Copy(from, to) => {
                files::copy(root, from, to)?;
                Ok(format!("copied {} to {}", path_text(from), path_text(to)))
            }
            Change::Trash(path) => {
                (trash.0)(&root.join(path)).map_err(|error| {
                    format!("could not move {} to the trash: {error}", path_text(path))
                })?;
                Ok(format!("moved {} to the trash", path_text(path)))
            }
        }
    }

    /// Why it cannot be made in the work tree at `root`, as far as the paths say.
    fn refused(&self, root: &Path) -> Option<String> {
        let allowed = match self {
            Change::File(path) | Change::Folder(path) | Change::Copy(_, path) => {
                files::refuse_taken(root, path)
            }
            Change::Rename(from, to) => files::refuse_move(root, from, to),
            Change::Trash(_) => Ok(()),
        };
        allowed.err()
    }

    /// What is taken from where it was.
    fn takes(&self) -> Option<&Path> {
        match self {
            Change::Rename(path, _) | Change::Trash(path) => Some(path),
            _ => None,
        }
    }

    /// What is there after it.
    fn leaves(&self) -> Option<&Path> {
        match self {
            Change::File(path)
            | Change::Folder(path)
            | Change::Rename(_, path)
            | Change::Copy(_, path) => Some(path),
            Change::Trash(_) => None,
        }
    }
}

/// The entry that makes the change `change` gives for a path typed in the work tree at `root`, or
/// says why it cannot be made. A path that ends in `/` has its name still to come, unless it can be
/// a folder's. What was there to type over, if anything, was `over`.
fn typed(
    root: PathBuf,
    over: Option<PathBuf>,
    verb: &'static str,
    change: impl Fn(PathBuf) -> Option<Change> + 'static,
) -> Typed {
    Box::new(move |text| {
        let to_come = text.ends_with('/');
        let path = match &over {
            Some(over) => files::typed_over(over, text),
            None => files::typed_path(text),
        };
        let path = match path {
            Ok(path) => path,
            Err(_) if to_come => return None,
            Err(why) => return Some(Entry::refused(why)),
        };
        let title = format!("{verb} {}", path_text(&path));
        let change = change(path)?;
        let refused = change.refused(&root);
        if to_come && (refused.is_some() || !matches!(change, Change::Folder(_))) {
            return None;
        }
        Some(match refused {
            Some(why) => Entry::refused(why),
            None => {
                let root = root.clone();
                Entry::new(ChangeFiles { root, change }, title, None)
            }
        })
    })
}

/// Why a file with unsaved edits is not changed.
pub(crate) fn unsaved(path: &Path) -> String {
    format!("{} has unsaved edits: save it first", path_text(path))
}

impl Workspace {
    /// The work tree the file tree lists, saying so when it lists none.
    fn files_root(&mut self, cx: &mut Context<Self>) -> Option<PathBuf> {
        let root = self.tree_repo().map(|repo| repo.root().to_path_buf());
        if root.is_none() {
            self.tell("the file tree lists no work tree to change files in", cx);
        }
        root
    }

    /// Asks for what `ask` needs, for the row at the tree's cursor when the tree has the keys,
    /// else the shown file.
    pub fn ask_files(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.files_root(cx) else {
            return;
        };
        let at = self.file_at(window, cx);
        if matches!(ask, Ask::File | Ask::Folder) {
            let folder = match &at {
                Some((path, true)) => Some(path.as_path()),
                Some((path, false)) => path.parent(),
                None => None,
            };
            let folder = folder.filter(|folder| !folder.as_os_str().is_empty());
            let start = folder.map_or_else(String::new, |folder| format!("{}/", path_text(folder)));
            let over = folder.map(Path::to_path_buf);
            return match ask {
                Ask::File => self.ask_path(
                    "The new file's path",
                    &start,
                    typed(root, over, "New file", |path| Some(Change::File(path))),
                    window,
                    cx,
                ),
                _ => self.ask_path(
                    "The new folder's path",
                    &start,
                    typed(root, over, "New folder", |path| Some(Change::Folder(path))),
                    window,
                    cx,
                ),
            };
        }
        let Some((path, dir)) = at else {
            return self.tell("no file is chosen in the file tree", cx);
        };
        match ask {
            Ask::Copy if dir => self.tell("only a file can be duplicated", cx),
            Ask::Copy => {
                let start = files::copy_name(&root, &path);
                let copy = move |to: PathBuf| Some(Change::Copy(path.clone(), to));
                let shown = path_text(&start);
                let copy = typed(root, Some(start), "Copy to", copy);
                self.ask_path("The copy's path", &shown, copy, window, cx);
            }
            Ask::Trash => {
                let what = path_text(&path);
                let detail = match dir {
                    true => "The folder goes with everything in it, ignored files too.",
                    false => "It can be put back from there.",
                };
                let title = format!("Move {what} to the trash?");
                let change = (root, Change::Trash(path));
                self.confirm_files(title, detail, "Move to Trash", change, window, cx);
            }
            _ => {
                let (start, over) = (path_text(&path), Some(path.clone()));
                let rename =
                    move |to: PathBuf| (to != path).then(|| Change::Rename(path.clone(), to));
                let rename = typed(root, over, "Move to", rename);
                self.ask_path("Its new path", &start, rename, window, cx);
            }
        }
    }

    /// Asks for a path in the palette, with `start` typed already.
    fn ask_path(
        &mut self,
        placeholder: &'static str,
        start: &str,
        make: Typed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let empty = "type a path from the repository's root";
        self.palette_show(Vec::new(), placeholder, empty, window, cx);
        self.palette_types(start, make, window, cx);
    }

    /// Asks `title`, and makes `change` in the work tree at `root` when `yes` is the answer. The
    /// repository is named when the window shows files of others too.
    fn confirm_files(
        &mut self,
        title: String,
        detail: &str,
        yes: &'static str,
        (root, change): (PathBuf, Change),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let several = self.tabs().any(|tab| {
            let repo = self.info(tab, cx).repo;
            !repo.as_os_str().is_empty() && repo != root
        });
        let detail = match root.file_name().filter(|_| several) {
            Some(name) => format!("In {}. {detail}", path_text(name.as_ref())),
            None => detail.to_owned(),
        };
        let answers = [yes, "Cancel"];
        let answer = window.prompt(PromptLevel::Info, &title, Some(&detail), &answers, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.change_files(root, change, window, cx)
                });
            }
        })
        .detach();
    }

    /// Asks to move the row dragged into the directory `into`, from the repository root (empty
    /// for the root itself).
    pub fn drop_file(
        &mut self,
        dragged: &DraggedFile,
        into: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = &dragged.path;
        let Some(name) = from.file_name() else {
            return;
        };
        let to = into.join(name);
        // Let go of where it was, or over itself.
        if to == *from || into.starts_with(from) {
            return;
        }
        // Another repository's files may be listed since it was picked up.
        if self.files_root(cx).is_none_or(|root| root != dragged.root) {
            return;
        }
        // The keys are then the moved row's, not those of the file in front.
        window.focus(&self.tree_focus(cx), cx);
        let place = match into.as_os_str().is_empty() {
            true => "the repository's root".to_owned(),
            false => path_text(into),
        };
        self.confirm_files(
            format!("Move {} to {place}?", path_text(name.as_ref())),
            "Nothing is staged by it.",
            "Move",
            (dragged.root.clone(), Change::Rename(from.clone(), to)),
            window,
            cx,
        );
    }

    /// The code views of files at or in `path` of the work tree at `root`.
    fn views_in(&self, root: &Path, path: &Path, cx: &gpui::App) -> Vec<(u64, Entity<CodeView>)> {
        self.tabs()
            .filter_map(|tab| Some((tab.id, tab.view.code()?.clone())))
            .filter(|(_, view)| {
                let view = view.read(cx);
                view.rev.is_none()
                    && view.outside().is_none()
                    && view.repo().root() == root
                    && view.location.path.starts_with(path)
            })
            .collect()
    }

    /// Why `paths` of the work tree at `root`, or what is in directories of them, are not
    /// changed: a view, in any window, has unsaved edits of one.
    pub(crate) fn unsaved_among(
        &self,
        root: &Path,
        paths: &[PathBuf],
        cx: &gpui::App,
    ) -> Option<String> {
        let edited = |view: &Entity<CodeView>| {
            let view = view.read(cx);
            let here = view.rev.is_none() && view.repo().root() == root;
            (paths.iter().filter(|_| here)).find_map(|path| view.unsaved_in(path, cx))
        };
        let mut own = self.tabs().filter_map(|tab| tab.view.code());
        if let Some(path) = own.find_map(edited) {
            return Some(unsaved(&path));
        }
        let path = crate::code::views(cx).iter().find_map(edited)?;
        let path = path_text(&path);
        Some(format!(
            "{path} has unsaved edits in another window: save it first"
        ))
    }

    /// Makes `change` in the work tree at `root`, off the UI thread, then lists it again, when it
    /// is the one listed, with the cursor on what it made. Views of a file moved follow it, and
    /// those of one trashed close. A file with unsaved edits is neither moved nor trashed.
    pub fn change_files(
        &mut self,
        root: PathBuf,
        change: Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(taken) = change.takes()
            && let Some(why) = self.unsaved_among(&root, &[taken.to_path_buf()], cx)
        {
            return self.tell(why, cx);
        }
        let trash = cx.default_global::<Trash>().clone();
        let making = {
            let (change, root) = (change.clone(), root.clone());
            cx.background_spawn(async move { change.make(&root, &trash) })
        };
        cx.spawn_in(window, async move |this, cx| {
            let made = making.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match made {
                    Ok(said) => {
                        this.files_changed(&change, &root, window, cx);
                        this.tell_done(said, cx);
                    }
                    Err(error) => this.tell(error, cx),
                };
            });
        })
        .detach();
    }

    /// Brings the tree and the views up to `change`, just made in the work tree at `root`.
    fn files_changed(
        &mut self,
        change: &Change,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tree_changed(root, change, cx);
        match change {
            Change::Rename(from, to) => {
                for (_, view) in self.views_in(root, from, cx) {
                    view.update(cx, |view, cx| view.follow(from, to, window, cx));
                }
                crate::bookmarks::follow_paths(root, from, to, cx);
                crate::code::follow_paths(root, from, to, cx);
            }
            Change::Trash(path) => {
                for (id, view) in self.views_in(root, path, cx) {
                    view.update(cx, |view, cx| view.drop_shown(window, cx));
                    if let Err(error) = self.close(id, window, cx) {
                        self.tell(error, cx);
                    }
                }
            }
            Change::File(path) | Change::Copy(_, path) => {
                let of = Some((root.to_path_buf(), None));
                self.open_tree_file(path.clone(), of, None, None, window, cx)
            }
            Change::Folder(_) => {}
        }
    }
}

/// The files of the work tree at `root` with unsaved edits in a view of any window.
pub(crate) fn unsaved_files(root: &Path, cx: &gpui::App) -> BTreeSet<PathBuf> {
    let views = crate::code::views(cx);
    let views = views.iter().map(|view| view.read(cx));
    (views.filter(|view| view.repo().root() == root))
        .flat_map(|view| view.edited(cx).cloned())
        .collect()
}

/// [`unsaved_files`], with how each stands to its file on disk.
pub(crate) fn unsaved_edits(root: &Path, cx: &gpui::App) -> Vec<UnsavedFile> {
    let mut files = BTreeMap::new();
    for view in crate::code::views(cx) {
        let view = view.read(cx);
        if view.repo().root() != root {
            continue;
        }
        for path in view.edited(cx) {
            *files.entry(path.clone()).or_default() |= view.differs_on_disk(path);
        }
    }
    let files = files
        .into_iter()
        .map(|(path, changed_on_disk)| UnsavedFile {
            path,
            edits: Unsaved {
                unsaved: true,
                changed_on_disk,
            },
        });
    files.collect()
}

impl CodeView {
    /// The files with unsaved edits, shown here or navigated away from.
    fn edited(&self, cx: &gpui::App) -> impl Iterator<Item = &PathBuf> {
        let shown = (self.modified(cx)).then_some(&self.location.path);
        let left = (self.unsaved.iter()).filter(|(_, (saved, edited))| saved != edited);
        shown.into_iter().chain(left.map(|(path, _)| path))
    }

    /// A file at or in `path` with unsaved edits, shown here or navigated away from.
    pub(crate) fn unsaved_in(&self, path: &Path, cx: &gpui::App) -> Option<PathBuf> {
        (self.edited(cx).find(|file| file.starts_with(path))).cloned()
    }

    /// Whether the text of the file at `path` is only here: it has unsaved edits, or it was
    /// deleted on disk and navigated away from.
    pub(crate) fn keeps(&self, path: &Path, cx: &gpui::App) -> bool {
        self.unsaved.contains_key(path) || (self.modified(cx) && self.location.path == path)
    }

    /// Shows the file at its new path, once `from` has moved to `to`, with the cursor where it
    /// was.
    fn follow(&mut self, from: &Path, to: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.here(cx);
        if let Some(path) = files::moved(&here.path, from, to) {
            self.show_moved(Location { path, ..here }, window, cx);
        }
    }
}

impl Change {
    /// The directories open or made in the tree at `dirs`, once it is made.
    pub(crate) fn applied(&self, dirs: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
        let follow = |dir: PathBuf| match self {
            Change::Rename(from, to) => files::moved(&dir, from, to).or(Some(dir)),
            Change::Trash(path) => Some(dir).filter(|dir| !dir.starts_with(path)),
            _ => Some(dir),
        };
        dirs.into_iter().filter_map(follow).collect()
    }

    /// The row to put the tree's cursor on, and whether it is a new, empty directory.
    pub(crate) fn row(&self) -> Option<(&Path, bool)> {
        Some((self.leaves()?, matches!(self, Change::Folder(_))))
    }
}
