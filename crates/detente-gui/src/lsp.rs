//! The work trees' language servers in the code view (ARCH-4, NAVIGA-8): started when one of
//! their files is shown, asked for definitions, references, and hovers, with `git grep` when
//! none answers.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use detente_core::command::{Command, Diagnostic, Outcome, SourcePlace, SymbolAsk};
use detente_core::git::Repo;
use detente_core::lsp::{
    Client, DiskState, FileEdit, Problem, Reader, Servers, State, changes_since, language_of,
};
use detente_core::navigate::{Declared, Location};
use detente_core::within::Within;
use gpui::assets::IconName;
use gpui::base::input::DiagnosticEntry;
use gpui::component::input::{HoverProvider, Rope, RopeExt as _};
use gpui::component::tooltip::Tooltip;
use gpui::component::{ActiveTheme, Icon, Sizable, h_flex};
use gpui::{
    App, AppContext, AsyncApp, Div, EntityId, Global, InteractiveElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Task, Window,
};
use lsp_types::DiagnosticSeverity;

use crate::diff::ServerPlace;

/// How long a definition or reference request waits for the server before searching instead.
pub const WAIT: Duration = Duration::from_secs(5);

/// How long a hover waits for the server.
const HOVER_WAIT: Duration = Duration::from_secs(3);

/// The app's language servers. Without it, as in tests that do not set one, none are used.
pub struct LanguageServers(pub Arc<Servers>);

impl Global for LanguageServers {}

/// How often the work trees with servers are checked for changes on disk while a window is
/// active.
const DISK_CHECK: Duration = Duration::from_secs(3);

/// Starts language servers as the settings say, from now on, and tells them of files changed
/// on disk.
pub fn init(cx: &mut App) {
    let settings = crate::settings::settings(cx).lsp;
    let servers = Arc::new(Servers::new(settings));
    cx.set_global(LanguageServers(servers.clone()));
    // A server ends with its input, unless it hangs.
    cx.on_app_quit(move |_| {
        servers.kill_all();
        async {}
    })
    .detach();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(DISK_CHECK).await;
            cx.update(|cx| {
                if cx.active_window().is_some() {
                    check_disk(cx);
                }
            });
        }
    })
    .detach();
}

/// The last [`DiskState`] read of each work tree with a server, which one check at a time
/// holds.
#[derive(Default)]
struct Watched(std::collections::HashMap<PathBuf, Arc<Mutex<Option<DiskState>>>>);

impl Global for Watched {}

fn watched(root: &Path, cx: &mut App) -> Arc<Mutex<Option<DiskState>>> {
    let watched = cx.default_global::<Watched>();
    watched.0.entry(root.to_owned()).or_default().clone()
}

/// The files of the work tree at `root` with unsaved edits in a view, but for the view `but`.
fn edited(root: &Path, but: Option<EntityId>, cx: &App) -> HashSet<PathBuf> {
    let views = crate::code::views(cx).into_iter();
    let others = views.filter(|view| Some(view.entity_id()) != but);
    let edited = others.flat_map(|view| {
        let view = view.read(cx);
        let here = view.rev.is_none() && view.repo().root() == root;
        match here {
            true => view.all_unsaved(cx),
            false => Vec::new(),
        }
    });
    edited.collect()
}

/// Reads the work tree at `root` and tells its servers what changed on disk since `last` was
/// read: of a file they have open its text, which a view that does not show has not read again,
/// unless it is `edited`. The first read only remembers. Blocks.
fn report_changes(
    root: &Path,
    last: &mut Option<DiskState>,
    servers: &Servers,
    edited: &HashSet<PathBuf>,
) {
    let read = Repo::discover(root).and_then(|repo| Ok((DiskState::read(&repo)?, repo)));
    let (now, repo) = match read {
        Ok(read) => read,
        Err(error) => {
            log::debug!("language server: {error}");
            return;
        }
    };
    if let Some(before) = last {
        let changes = changes_since(&repo, before, &now);
        for client in servers.clients(root) {
            let unopened: Vec<_> = (changes.iter())
                .filter(|(path, _)| !client.is_open(path))
                .cloned()
                .collect();
            if let Err(error) = client.files_changed(&unopened) {
                log::debug!("language server: {error}");
            }
            for (path, _) in &changes {
                if !client.is_open(path) || edited.contains(path) {
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(root.join(path))
                    && let Err(error) = client.sync(path, &text)
                {
                    log::debug!("language server: {error}");
                }
            }
        }
    }
    *last = Some(now);
}

/// What tells the servers of the work tree at `root` what changed on disk since they last heard, to
/// run before one is asked for edits or places: they are else told every few seconds. It blocks,
/// and gives how the work tree was then, for [`unchanged_since`]. `asking` is the view that asks,
/// if one does, which can not be read while it does, and its files with unsaved edits.
pub(crate) fn tell_changes(
    root: &Path,
    asking: Option<(EntityId, Vec<PathBuf>)>,
    cx: &mut App,
) -> impl FnOnce() -> Option<DiskState> + Send + use<> {
    let (last, servers) = (watched(root, cx), servers(cx));
    let mut edited = edited(root, asking.as_ref().map(|(view, _)| *view), cx);
    edited.extend(asking.into_iter().flat_map(|(_, unsaved)| unsaved));
    let root = root.to_owned();
    move || {
        let servers = servers?;
        let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
        report_changes(&root, &mut last, &servers, &edited);
        last.clone()
    }
}

/// Refuses `edits`, which a server gave for the work tree at `root` as it was `before`, when a
/// file of theirs that the server does not have open changed on disk since: they are of the text
/// it had. Blocks.
pub(crate) fn unchanged_since(
    root: &Path,
    before: Option<&DiskState>,
    client: &Client,
    edits: &[FileEdit],
) -> Result<(), String> {
    let Some(before) = before else {
        return Ok(());
    };
    let repo = Repo::discover(root).map_err(|e| e.to_string())?;
    let now = DiskState::read(&repo).map_err(|e| e.to_string())?;
    let changes = changes_since(&repo, before, &now);
    let is = |path: &Path| changes.iter().any(|(changed, _)| changed == path);
    match (edits.iter()).find(|file| is(&file.path) && !client.is_open(&file.path)) {
        Some(file) => Err(format!(
            "{} changed meanwhile; try again",
            file.path.display()
        )),
        None => Ok(()),
    }
}

/// Checks each work tree with a server for changes on disk, off the UI thread. One already
/// being checked is left to that check.
pub fn check_disk(cx: &mut App) {
    let Some(servers) = servers(cx) else {
        return;
    };
    for root in servers.roots() {
        check_root(&root, servers.clone(), cx);
    }
}

fn check_root(root: &Path, servers: Arc<Servers>, cx: &mut App) {
    let last = watched(root, cx);
    let root = root.to_owned();
    // The view that has a server started can not be read until it is done.
    cx.spawn(async move |cx| {
        let edited = cx.update(|cx| edited(&root, None, cx));
        let checking = cx.background_executor().spawn(async move {
            let mut last = match last.try_lock() {
                Ok(last) => last,
                Err(TryLockError::Poisoned(last)) => last.into_inner(),
                Err(TryLockError::WouldBlock) => return,
            };
            report_changes(&root, &mut last, &servers, &edited);
        });
        checking.await;
    })
    .detach();
}

/// The app's language servers, if it uses any.
pub fn servers(cx: &App) -> Option<Arc<Servers>> {
    cx.try_global::<LanguageServers>().map(|s| s.0.clone())
}

/// Starts the server for `path` in the work tree at `root` in the background, unless it is
/// running, starting, did not start, or stops too often; a failure is logged. A server whose
/// program is not on `PATH` is listed in [`MissingServers`] for the windows to offer to install.
/// Returns whether it starts one.
pub fn start(root: &Path, path: &Path, cx: &mut App) -> bool {
    let Some(servers) = servers(cx) else {
        return false;
    };
    let started = servers.start(root, path, |started| {
        if let Err(error) = started {
            log::warn!("language server not started: {error}");
        }
    });
    // Checked here, not when the start fails on its thread, which the app's executor may not
    // be woken from.
    if started {
        missing(root.to_owned(), path.to_owned(), cx);
        // What the server will have read, to tell it what changes from here.
        check_root(root, servers, cx);
    }
    started
}

/// Starts the server for `path` in the work tree at `root` again when it stopped, unless it does
/// so too often. Returns whether it starts it, and what to say, when it stopped.
pub(crate) fn revive(root: &Path, path: &Path, cx: &mut App) -> Option<(bool, String)> {
    let (program, State::Stopped(logged)) = state(root, path, cx)? else {
        return None;
    };
    let why = match logged.is_empty() {
        true => String::new(),
        false => format!(": {logged}"),
    };
    let again = start(root, path, cx);
    let said = match again {
        true => format!("restarting {program}, which stopped{why}"),
        false => format!("{program} stopped{why}"),
    };
    Some((again, said))
}

/// A language server that is not installed, offered to be installed (ARCH-4).
#[derive(Clone, Debug)]
pub struct Missing {
    /// The language's name.
    pub language: &'static str,
    /// The server's command.
    pub command: Vec<String>,
    /// The command that installs it: none for a command from the settings, or a server the
    /// system's package manager installs.
    pub install: Option<Vec<String>>,
    /// How to install it.
    pub how: String,
    /// The work tree and file whose server did not start, started again once it is installed.
    pub root: PathBuf,
    pub path: PathBuf,
    pub state: Install,
    /// The install command run last.
    running: Arc<Mutex<Running>>,
}

/// An install command, for [`cancel_install`] to end.
#[derive(Debug, Default)]
struct Running {
    cancelled: bool,
    /// Its process group, while it runs.
    group: Option<rustix::process::Pid>,
    /// How it ended.
    done: Option<Result<(), String>>,
}

fn lock(running: &Mutex<Running>) -> std::sync::MutexGuard<'_, Running> {
    running.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How often a running install is looked at.
const INSTALL_POLL: Duration = Duration::from_millis(100);

/// Where installing a missing server is.
#[derive(Clone, Debug, PartialEq)]
pub enum Install {
    /// Offered.
    Asking,
    /// Its install command is running.
    Installing,
    /// Its install command failed, with the last line it printed.
    Failed(String),
}

/// The language servers that are not installed, by first noticed, and those the user said not
/// to install this run.
#[derive(Default)]
pub struct MissingServers {
    pub missing: Vec<Missing>,
    pub dismissed: Vec<Vec<String>>,
}

impl Global for MissingServers {}

impl Missing {
    /// The server's program.
    pub fn program(&self) -> &str {
        self.command.first().map_or("", String::as_str)
    }
}

/// The server missing first, which a window offers to install: none for a program in
/// `lsp.dont_ask`.
pub fn first_missing(cx: &App) -> Option<Missing> {
    let list = cx.try_global::<MissingServers>()?;
    let dont_ask = crate::settings::settings(cx).lsp.dont_ask;
    list.missing
        .iter()
        .find(|m| !dont_ask.iter().any(|p| p == m.program()))
        .cloned()
}

/// Lists the server for `path` as missing when its program is not installed and the user has
/// not said not to install it.
fn missing(root: PathBuf, path: PathBuf, cx: &mut App) {
    let Some(servers) = servers(cx) else {
        return;
    };
    let (Some(command), Some((language, _))) = (servers.command(&path), language_of(&path)) else {
        return;
    };
    if detente_core::lsp::on_path(&command[0]) {
        return;
    }
    let list = cx.default_global::<MissingServers>();
    if list.dismissed.contains(&command) || list.missing.iter().any(|m| m.command == command) {
        return;
    }
    let default = command.iter().eq(language.command.iter());
    let install = (default && !language.install.is_empty())
        .then(|| language.install.iter().map(|s| (*s).to_owned()).collect());
    let how = match default {
        true => language.how.to_owned(),
        false => format!(
            "Install it, or change `lsp.servers.{}` in the settings.",
            language.name
        ),
    };
    list.missing.push(Missing {
        language: language.name,
        command,
        install,
        how,
        root,
        path,
        state: Install::Asking,
        running: Arc::default(),
    });
    cx.refresh_windows();
}

/// Stops offering to install the server run by `command` until the app starts again.
pub fn dismiss_missing(command: &[String], cx: &mut App) {
    let list = cx.default_global::<MissingServers>();
    list.missing.retain(|m| m.command != command);
    list.dismissed.push(command.to_vec());
    cx.refresh_windows();
}

/// Runs the install command of the missing server run by `command` in the background, then
/// starts it for the file that asked for it, or says why it could not be installed.
pub fn install(command: &[String], cx: &mut App) {
    let list = cx.default_global::<MissingServers>();
    let Some(missing) = list.missing.iter_mut().find(|m| m.command == command) else {
        return;
    };
    let Some(install) = missing.install.clone() else {
        return;
    };
    missing.state = Install::Installing;
    missing.running = Arc::default();
    let running = missing.running.clone();
    let command = command.to_vec();
    cx.refresh_windows();
    // On a thread of its own: an install takes minutes. How it ended is looked for, as a
    // thread of the app's cannot wake its executor in tests.
    let ran = running.clone();
    let thread = std::thread::Builder::new()
        .name("lsp-install".into())
        .spawn(move || {
            let installed = run_install(&install, &ran);
            lock(&ran).done = Some(installed);
        });
    if let Err(error) = thread {
        lock(&running).done = Some(Err(error.to_string()));
    }
    cx.spawn(async move |cx| {
        let installed = loop {
            cx.background_executor().timer(INSTALL_POLL).await;
            if let Some(done) = lock(&running).done.take() {
                break done;
            }
        };
        cx.update(|cx| installed_server(&command, &running, installed, cx));
    })
    .detach();
}

/// Runs `install` to its end, in its own process group so that cancelling ends what it
/// started too. A failure is the last line it printed.
fn run_install(install: &[String], running: &Mutex<Running>) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    let could_not = |e: std::io::Error| format!("could not run {}: {e}", install[0]);
    let child = {
        let mut running = lock(running);
        if running.cancelled {
            return Err("cancelled".into());
        }
        let child = std::process::Command::new(&install[0])
            .args(&install[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(could_not)?;
        running.group = rustix::process::Pid::from_raw(child.id().cast_signed());
        child
    };
    let output = child.wait_with_output();
    lock(running).group = None;
    let output = output.map_err(could_not)?;
    if output.status.success() {
        return Ok(());
    }
    let printed = String::from_utf8_lossy(&output.stderr).into_owned()
        + &String::from_utf8_lossy(&output.stdout);
    let last = printed.lines().rev().find(|l| !l.trim().is_empty());
    Err(last.map_or_else(|| output.status.to_string(), str::to_owned))
}

/// Ends the install command of the missing server run by `command`, which is offered again.
pub fn cancel_install(command: &[String], cx: &mut App) {
    let list = cx.default_global::<MissingServers>();
    let Some(missing) = list
        .missing
        .iter_mut()
        .find(|m| m.command == command && m.state == Install::Installing)
    else {
        return;
    };
    {
        let mut running = lock(&missing.running);
        running.cancelled = true;
        if let Some(group) = running.group {
            let signal = rustix::process::Signal::TERM;
            if let Err(error) = rustix::process::kill_process_group(group, signal) {
                log::warn!("install not cancelled: {error}");
            }
        }
    }
    missing.state = Install::Asking;
    cx.refresh_windows();
}

fn installed_server(
    command: &[String],
    running: &Arc<Mutex<Running>>,
    installed: Result<(), String>,
    cx: &mut App,
) {
    let list = cx.default_global::<MissingServers>();
    // A cancelled install, or one another has replaced, says nothing.
    let current = |m: &Missing| {
        m.command == command && m.state == Install::Installing && Arc::ptr_eq(&m.running, running)
    };
    let Some(at) = list.missing.iter().position(current) else {
        return;
    };
    match installed {
        Ok(()) if !detente_core::lsp::on_path(&command[0]) => {
            list.missing[at].state =
                Install::Failed(format!("it installed, but {} is not on PATH", command[0]));
        }
        Ok(()) => {
            let missing = list.missing.remove(at);
            if let Some(servers) = servers(cx) {
                servers.forget_failed(command);
            }
            start(&missing.root, &missing.path, cx);
        }
        Err(error) => list.missing[at].state = Install::Failed(error),
    }
    cx.refresh_windows();
}

/// How many views give each work tree file to its server, by work tree and path: the last
/// one to stop closes it there ([`close`]).
#[derive(Default)]
struct Showing(std::collections::HashMap<(PathBuf, PathBuf), usize>);

impl Global for Showing {}

/// Notes that a view gives `path` of the work tree at `root` to its server, until it calls
/// [`close`].
pub fn showing(root: &Path, path: &Path, cx: &mut App) {
    let key = (root.to_owned(), path.to_owned());
    *cx.default_global::<Showing>().0.entry(key).or_default() += 1;
}

/// Notes that a view no longer gives `path` to its server. True when no other does.
fn shown_no_more(root: &Path, path: &Path, cx: &mut App) -> bool {
    let key = (root.to_owned(), path.to_owned());
    let showing = &mut cx.default_global::<Showing>().0;
    match showing.get_mut(&key) {
        Some(views) if *views > 1 => {
            *views -= 1;
            false
        }
        _ => {
            showing.remove(&key);
            true
        }
    }
}

/// Closes `path` in the running server of the work tree at `root`, when it was opened there
/// and no other view still gives it the file ([`showing`]), off the UI thread.
pub fn close(root: &Path, path: &Path, cx: &mut App) {
    if !shown_no_more(root, path, cx) {
        return;
    }
    let Some(client) = running(root, path, cx) else {
        return;
    };
    let path = path.to_owned();
    cx.background_spawn(async move {
        if let Err(error) = client.close(&path) {
            log::debug!("language server: {error}");
        }
    })
    .detach();
}

/// Gives `client` the `text` of `path`, off the UI thread.
pub(crate) fn give(client: Arc<Client>, path: PathBuf, text: String, cx: &App) {
    cx.background_spawn(async move {
        if let Err(error) = client.sync(&path, &text) {
            log::debug!("language server: {error}");
        }
    })
    .detach();
}

/// Tells the running server of the work tree at `root` that `path` was saved holding `text`,
/// off the UI thread. A view that `left` the file no longer gives it to the server, which then
/// closes it as [`close`] does.
pub(crate) fn saved(root: &Path, path: &Path, text: &str, left: bool, cx: &mut App) {
    let closes = left && shown_no_more(root, path, cx);
    let Some(client) = running(root, path, cx) else {
        return;
    };
    let (path, text) = (path.to_owned(), text.to_owned());
    cx.background_spawn(async move {
        let told = client.sync(&path, &text).and_then(|()| {
            // Some check the work tree when a file is saved (NAVIGA-10).
            client.saved(&path)?;
            match closes {
                true => client.close(&path),
                false => Ok(()),
            }
        });
        if let Err(error) = told {
            log::debug!("language server: {error}");
        }
    })
    .detach();
}

/// Forgets which files of the work tree at `root` views give its servers: it holds other files
/// now, or is going away.
pub(crate) fn forget_shown(root: &Path, cx: &mut App) {
    let showing = &mut cx.default_global::<Showing>().0;
    showing.retain(|(r, _), _| r != root);
}

/// Ends the servers of the work tree at `root`, which is going away, off the UI thread.
pub(crate) fn stop_root(root: &Path, cx: &mut App) -> gpui::Task<()> {
    forget_shown(root, cx);
    cx.default_global::<Watched>().0.remove(root);
    let clients = servers(cx).map(|servers| servers.remove_root(root));
    cx.background_spawn(async move {
        for client in clients.into_iter().flatten() {
            client.stop();
        }
    })
}

/// The running server for `path` in the work tree at `root`.
pub fn running(root: &Path, path: &Path, cx: &App) -> Option<Arc<Client>> {
    servers(cx)?.running(root, path)
}

/// The program of the server for `path` in the work tree at `root` and where it is: none for a
/// file with no server, or one not started.
pub fn state(root: &Path, path: &Path, cx: &App) -> Option<(String, State)> {
    let servers = servers(cx)?;
    let program = detente_core::lsp::program(&servers.command(path)?);
    match servers.state(root, path) {
        State::None => None,
        state => Some((program, state)),
    }
}

/// The diagnostics the running servers of the work tree at `root` published, sorted by place
/// (NAVIGA-10), or why there are none ([`no_problems`]).
pub fn problems(root: &Path, cx: &App) -> Result<Vec<Problem>, String> {
    let clients = servers(cx).map_or(Vec::new(), |servers| servers.clients(root));
    let mut problems: Vec<Problem> = clients.iter().flat_map(|c| c.problems()).collect();
    if problems.is_empty() {
        return Err(no_problems(root, "", cx));
    }
    problems.sort_by(|a, b| a.location.cmp(&b.location));
    Ok(problems)
}

/// What a running server of the work tree at `root` says is wrong with it: it may know of few
/// problems, or none, for that.
pub(crate) fn trouble(root: &Path, cx: &App) -> Option<String> {
    let running = servers(cx)?.named_clients(root);
    (running.iter()).find_map(|(program, client)| {
        let trouble = client.trouble()?;
        Some(format!("{program}: {}", trouble.line()))
    })
}

/// Why a revision without a server's work tree has no problems to show.
pub(crate) const NONE_READS: &str = "no language server reads this revision";

/// What is said where the servers of the work tree at `root` published no problems `within` (" in
/// this file", or nothing for all of it): that there are none only when they would know.
pub(crate) fn no_problems(root: &Path, within: &str, cx: &App) -> String {
    let servers = servers(cx);
    let running = (servers.as_ref()).map_or(Vec::new(), |servers| servers.named_clients(root));
    if running.is_empty() {
        let starting = |servers: Arc<Servers>| servers.readers(root).iter().any(|r| r.starting);
        return match servers.is_some_and(starting) {
            true => "the language server is starting".into(),
            false => "no language server is running".into(),
        };
    }
    let none = format!("no problems{within}");
    let busy = (running.iter()).find_map(|(program, client)| Some((program, client.busy()?)));
    match (trouble(root, cx), busy) {
        (Some(trouble), _) => trouble,
        (None, Some((program, work))) => format!("{none} so far ({program}: {work})"),
        (None, None) => none,
    }
}

/// How many errors and warnings the servers of a work tree published for each of its files, for a
/// list of files to show (NAVIGA-10).
#[derive(Debug, Default, Clone)]
pub struct FileProblems {
    counts: BTreeMap<PathBuf, (usize, usize)>,
    /// The work tree, and its servers with how many times each had published.
    from: Option<(PathBuf, Vec<(usize, u64)>)>,
}

impl FileProblems {
    /// Counts those of the work tree at `root` again when its servers published since. True when
    /// a file's changed.
    pub(crate) fn follow(&mut self, root: Option<&Path>, cx: &App) -> bool {
        let clients = root
            .zip(servers(cx))
            .map_or(Vec::new(), |(root, servers)| servers.clients(root));
        let mut published: Vec<(usize, u64)> = (clients.iter())
            .map(|client| (Arc::as_ptr(client) as usize, client.published()))
            .collect();
        published.sort_unstable();
        let from = root.map(|root| (root.to_owned(), published));
        if self.from == from {
            return false;
        }
        self.from = from;
        let mut counts: BTreeMap<PathBuf, (usize, usize)> = BTreeMap::new();
        for (path, (errors, warnings)) in clients.iter().flat_map(|c| c.problem_counts()) {
            if errors + warnings > 0 {
                let of = counts.entry(path).or_default();
                *of = (of.0 + errors, of.1 + warnings);
            }
        }
        let changed = self.counts != counts;
        self.counts = counts;
        changed
    }

    /// The errors and warnings of `path`, or for a directory, of the files below it.
    pub fn of(&self, path: &Path) -> (usize, usize) {
        (self.counts.range(path.to_owned()..))
            .take_while(|(file, _)| file.starts_with(path))
            .fold((0, 0), |sum, (_, of)| (sum.0 + of.0, sum.1 + of.1))
    }

    /// The errors and warnings of `path` for its row in a list: how many errors there are, or
    /// with none how many warnings, and both on hover.
    pub(crate) fn chip(&self, path: &Path, cx: &App) -> Option<Stateful<Div>> {
        let (errors, warnings) = self.of(path);
        let (icon, count, color) = match (errors, warnings) {
            (0, 0) => return None,
            (0, warnings) => (IconName::TriangleAlert, warnings, cx.theme().warning),
            (errors, _) => (IconName::CircleX, errors, cx.theme().danger),
        };
        let all = [(errors, "error"), (warnings, "warning")];
        let all: Vec<String> = (all.into_iter())
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| plural(n, what))
            .collect();
        let all = all.join(", ");
        let name = SharedString::from(format!("problems-{}", path.display()));
        let chip = h_flex()
            .id(name.clone())
            .debug_selector(move || name.to_string())
            .flex_none()
            .gap_0p5()
            .text_xs()
            .text_color(color)
            .child(Icon::from(icon).xsmall())
            .child(count.to_string())
            .tooltip(move |window, cx| Tooltip::new(all.clone()).build(window, cx));
        Some(chip)
    }
}

/// A problem as the picker lists it: its severity and the first line of its message.
pub fn problem_label(problem: &Problem) -> String {
    let message = problem.message.lines().next().unwrap_or_default();
    format!("{}: {message}", severity_name(problem.severity))
}

/// How a severity is named.
pub fn severity_name(severity: Option<DiagnosticSeverity>) -> &'static str {
    match severity {
        Some(DiagnosticSeverity::ERROR) => "error",
        Some(DiagnosticSeverity::WARNING) => "warning",
        Some(DiagnosticSeverity::HINT) => "hint",
        _ => "info",
    }
}

/// How severe a severity is, most first: errors, warnings, information, hints.
pub fn severity_rank(severity: Option<DiagnosticSeverity>) -> u8 {
    match severity {
        Some(DiagnosticSeverity::ERROR) => 0,
        Some(DiagnosticSeverity::WARNING) => 1,
        Some(DiagnosticSeverity::HINT) => 3,
        _ => 2,
    }
}

/// How a severity is colored.
pub fn severity_color(severity: Option<DiagnosticSeverity>, cx: &App) -> gpui::Hsla {
    let theme = cx.theme();
    match severity {
        Some(DiagnosticSeverity::ERROR) => theme.danger,
        Some(DiagnosticSeverity::WARNING) => theme.warning,
        Some(DiagnosticSeverity::HINT) => theme.muted_foreground,
        _ => theme.info,
    }
}

/// `1 error`, `2 errors`.
pub(crate) fn plural(n: usize, what: &str) -> String {
    match n {
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    }
}

/// How many problems there are, and how many of each severity: `4 problems: 1 error, 2 warnings,
/// 1 hint`.
pub fn problem_counts(problems: &[Problem]) -> String {
    let count = |rank| {
        let of = problems.iter().map(|p| severity_rank(p.severity));
        of.filter(|r| *r == rank).count()
    };
    let counts = [
        (count(0), plural(count(0), "error")),
        (count(1), plural(count(1), "warning")),
        (count(2), format!("{} info", count(2))),
        (count(3), plural(count(3), "hint")),
    ];
    let counts: Vec<String> = (counts.into_iter())
        .filter(|(n, _)| *n > 0)
        .map(|(_, said)| said)
        .collect();
    let all = plural(problems.len(), "problem");
    match counts.is_empty() {
        true => all,
        false => format!("{all}: {}", counts.join(", ")),
    }
}

/// Diagnostics as the editor shows them: those of the same range as one, as severe as the most
/// severe of them, whose message has the others' below it. The editor underlines a range in the
/// color of the last of its diagnostics, and shows the first one's message.
fn joined(found: Vec<lsp_types::Diagnostic>) -> Vec<lsp_types::Diagnostic> {
    let mut ranges: Vec<Vec<lsp_types::Diagnostic>> = Vec::new();
    for diagnostic in found {
        let same = (ranges.iter_mut().rev())
            .take_while(|same| same[0].range.start == diagnostic.range.start)
            .find(|same| same[0].range == diagnostic.range);
        match same {
            Some(same) => same.push(diagnostic),
            None => ranges.push(vec![diagnostic]),
        }
    }
    (ranges.into_iter())
        .filter_map(|mut same| {
            same.sort_by_key(|d| severity_rank(d.severity));
            let mut same = same.into_iter();
            let mut worst = same.next()?;
            let mut said = vec![worst.message.clone()];
            for other in same {
                worst.tags = match (worst.tags.take(), other.tags) {
                    (Some(tags), Some(more)) => Some([tags, more].concat()),
                    (tags, more) => tags.or(more),
                };
                if !said.contains(&other.message) {
                    let severity = severity_name(other.severity);
                    worst.message += &format!("\n\n{severity}: {}", other.message);
                    said.push(other.message);
                }
            }
            Some(worst)
        })
        .collect()
}

/// The diagnostics `found` for the editor showing `text`: each underlines something, and those of the
/// same range are one. The box the editor shows at the mouse reads a message, which is plain text, as
/// Markdown: it gets one that is drawn the same, and [`said`] the message.
pub(crate) fn for_editor(
    mut found: Vec<lsp_types::Diagnostic>,
    text: &Rope,
) -> Vec<lsp_types::Diagnostic> {
    for diagnostic in &mut found {
        let (start, end) = (&mut diagnostic.range.start, &mut diagnostic.range.end);
        if start.line == end.line {
            let line = text.slice_line(start.line as usize).to_string();
            let length = line.trim_end_matches('\r').chars().count();
            let columns = underlined(start.character..end.character, length as u32);
            (start.character, end.character) = (columns.start, columns.end);
        }
    }
    found.sort_by_key(|d| (d.range.start.line, d.range.start.character));
    let mut shown = joined(found);
    for diagnostic in &mut shown {
        let markdown = detente_core::github::plain_markdown(&diagnostic.message);
        let message = std::mem::replace(&mut diagnostic.message, markdown);
        diagnostic.data = Some(message.into());
    }
    shown
}

/// The message of one of the diagnostics [`for_editor`] gave the editor.
pub(crate) fn said(diagnostic: &DiagnosticEntry) -> SharedString {
    match &diagnostic.data {
        Some(serde_json::Value::String(message)) => message.clone().into(),
        _ => diagnostic.message.clone(),
    }
}

/// The characters to underline in a line `length` long for a problem at `columns`. One between two
/// characters, as a missing `;` is, has the one after it, or at the end of the line the one before.
pub(crate) fn underlined(columns: Range<u32>, length: u32) -> Range<u32> {
    match columns.start {
        _ if !columns.is_empty() => columns,
        start if start < length => start..start + 1,
        _ => length.saturating_sub(1)..length,
    }
}

/// What to ask a server about a symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Definitions,
    References,
    Implementations,
    TypeDefinitions,
    Callers,
}

impl Ask {
    /// What is found of a name, as in "no callers of x".
    pub fn of(self) -> &'static str {
        match self {
            Ask::Definitions => "definitions of",
            Ask::References => "references to",
            Ask::Implementations => "implementations of",
            Ask::TypeDefinitions => "type definitions of",
            Ask::Callers => "callers of",
        }
    }

    /// What is found, as in "3 callers".
    pub fn noun(self) -> &'static str {
        self.of().rsplit_once(' ').map_or("", |(noun, _)| noun)
    }

    /// Whether the revision is searched by name when no server answers.
    pub fn searched(self) -> bool {
        matches!(self, Ask::Definitions | Ask::References)
    }
}

/// What `client` answers to `ask`: the places in the work tree, and, for one of the go to
/// questions, those outside it when it named any.
fn places(
    client: &Client,
    ask: Ask,
    path: &Path,
    text: &str,
    offset: usize,
) -> Result<(Vec<Location>, Option<Vec<Location>>), String> {
    match ask {
        Ask::Definitions => client.definitions_and_outside(path, text, offset, WAIT),
        Ask::Implementations => client.implementations(path, text, offset, WAIT),
        Ask::TypeDefinitions => client.type_definitions(path, text, offset, WAIT),
        Ask::References => (client.references(path, text, offset, WAIT)).map(|f| (f, None)),
        Ask::Callers => (client.callers(path, text, offset, WAIT)).map(|f| (f, None)),
    }
}

/// Why a name is searched for, in place of what a server says of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByName {
    /// No server reads the revision.
    Revision,
    NoServer,
    Starting,
    NoAnswer,
    /// The server found none, and is still indexing: it may not have read every file.
    NoneYet,
    FoundNone,
}

impl ByName {
    /// What follows what a search found: ` by name (no language server)`.
    pub fn said(self) -> &'static str {
        match self {
            ByName::Revision => " by name",
            ByName::NoServer => " by name (no language server)",
            ByName::Starting => " by name (the language server is starting)",
            ByName::NoAnswer => " by name (the language server did not answer)",
            ByName::NoneYet => " by name (the language server found none yet)",
            ByName::FoundNone => " by name (the language server found none)",
        }
    }

    /// The same of the server of `language`, one of several: `python's is starting`.
    fn of(self, language: &str) -> String {
        let why = match self {
            ByName::Revision | ByName::NoServer => "does not run",
            ByName::Starting => "is starting",
            ByName::NoAnswer => "did not answer",
            ByName::NoneYet => "is still indexing",
            ByName::FoundNone => "found none",
        };
        format!("{language}'s {why}")
    }
}

/// What follows what was found, by a search when `by_name`.
pub(crate) fn found_by(by_name: Option<ByName>) -> &'static str {
    by_name.map_or("", ByName::said)
}

/// The running server for `path` in the work tree at `root`, where one reads the revision, else why
/// a search stands in.
pub(crate) fn reading(root: Option<&Path>, path: &Path, cx: &App) -> Result<Arc<Client>, ByName> {
    let root = root.ok_or(ByName::Revision)?;
    running(root, path, cx).ok_or_else(|| match state(root, path, cx) {
        Some((_, State::Starting)) => ByName::Starting,
        _ => ByName::NoServer,
    })
}

/// What `client` answers to `ask` about the symbol at byte `offset` of `path` (holding
/// `text`), when it finds some; when it finds none, fails, or takes longer than [`WAIT`], why to
/// search instead. Definitions only outside the work tree (a library's) are given by
/// absolute path, and are an empty answer when none of them is a file: a search would find
/// another symbol of the name. Blocks.
pub fn ask(
    client: &Client,
    ask: Ask,
    path: &Path,
    text: &str,
    offset: usize,
) -> Result<Vec<Location>, ByName> {
    match places(client, ask, path, text, offset) {
        Ok((found, _)) if !found.is_empty() => Ok(found),
        Ok((_, outside)) => outside.ok_or_else(|| found_none(client)),
        Err(error) => {
            log::debug!("language server: {error}");
            Err(ByName::NoAnswer)
        }
    }
}

/// Why to search for what `client` did not find.
fn found_none(client: &Client) -> ByName {
    match client.indexing() {
        Some(_) => ByName::NoneYet,
        None => ByName::FoundNone,
    }
}

/// The symbols matching `query` in `rev` of `repo`, best first, and how many are from where: `5 from
/// the language server, 2 by name (python's is still indexing)`. The servers `readers` of the work
/// tree are asked. The name is searched for in the languages of those that do not know all of theirs
/// or find none, and in every file when no server finds any; `none` is why when none runs. Blocks.
pub(crate) fn symbols(
    repo: &Repo,
    rev: Option<&str>,
    readers: &[Reader],
    none: ByName,
    query: &str,
    limit: usize,
) -> Result<(Vec<Declared>, String), detente_core::git::Error> {
    let clients: Vec<_> = readers.iter().filter_map(|r| r.client.clone()).collect();
    // Before they are asked: one that finishes meanwhile may have answered with less.
    let indexing: Vec<bool> = clients.iter().map(|c| c.indexing().is_some()).collect();
    let answers = detente_core::lsp::workspace_symbols(&clients, query, WAIT);
    let mut answers = answers.into_iter().zip(indexing);
    let mut found = Vec::new();
    let mut left: Vec<(&Reader, ByName)> = Vec::new();
    for reader in readers {
        let answer = reader.client.as_ref().and_then(|_| answers.next());
        let why = match answer {
            None if reader.starting => ByName::Starting,
            None => ByName::NoServer,
            Some((Err(_), _)) => ByName::NoAnswer,
            Some((Ok(known), indexing)) => {
                let some = !known.is_empty();
                found.extend(known);
                match indexing {
                    true => ByName::NoneYet,
                    false if some => continue,
                    false => ByName::FoundNone,
                }
            }
        };
        left.push((reader, why));
    }
    if found.is_empty() {
        let whys = [
            ByName::NoneYet,
            ByName::Starting,
            ByName::FoundNone,
            ByName::NoAnswer,
        ];
        let why = (whys.into_iter())
            .find(|why| !clients.is_empty() && left.iter().any(|(_, left)| left == why))
            .unwrap_or(none);
        let found = repo.symbols(rev, query, limit)?;
        let said = format!("{}{}", found.len(), why.said());
        return Ok((found, said));
    }
    let place = |declared: &Declared| (declared.at.path.clone(), declared.at.line);
    let known: HashSet<_> = found.iter().map(place).collect();
    let by_name = |declared: &&Declared| !known.contains(&place(declared));
    let extensions = (left.iter().flat_map(|(reader, _)| &reader.languages))
        .flat_map(|language| language.extensions);
    let files: Vec<String> = extensions.map(|(e, _)| format!("*.{e}")).collect();
    if !files.is_empty() {
        let within = Within::read(&files.join(", "));
        let named = repo.symbols_within(rev, query, &within, limit)?;
        found.extend(named.into_iter().filter(|declared| by_name(&declared)));
    }
    let found = detente_core::navigate::ranked(found, query, limit);
    let named: Vec<&Declared> = found.iter().filter(by_name).collect();
    let mut said = format!("{} from the language server", found.len() - named.len());
    if !named.is_empty() {
        let whys = left.iter().filter_map(|(reader, why)| {
            let mut languages = named.iter().filter_map(|d| language_of(&d.at.path));
            let (language, _) = languages.find(|(l, _)| reader.languages.contains(l))?;
            Some(why.of(language.name))
        });
        let whys = whys.collect::<Vec<_>>().join(", ");
        said += &format!(", {} by name ({whys})", named.len());
    }
    Ok((found, said))
}

/// [`ask`] for what no search finds: with no server, or one that cannot answer, why. Blocks.
pub fn ask_server(
    client: Option<Arc<Client>>,
    ask: Ask,
    path: &Path,
    text: &str,
    offset: usize,
) -> Result<Vec<Location>, String> {
    let client = client.ok_or("needs a language server")?;
    Ok(match places(&client, ask, path, text, offset)? {
        (found, Some(outside)) if found.is_empty() => outside,
        (found, _) => found,
    })
}

/// What [`look_up`] found.
pub struct Found {
    /// Whether the server says the name is defined only outside the work tree, in no file.
    pub outside: bool,
    pub places: Vec<Location>,
    /// Why they are what a search found, unless a server gave them.
    pub by_name: Option<ByName>,
    /// The first's path and text when it is outside the work tree.
    pub read: Option<(PathBuf, String)>,
}

/// Looks `name` up in revision `rev` of `repo` (the work tree when `None`), off the UI thread: the
/// language server answers first when one reads the file `at` is in (NAVIGA-8), else the revision
/// is searched for what a search finds.
pub fn look_up(
    repo: Repo,
    rev: Option<String>,
    name: String,
    ask: Ask,
    at: Option<ServerPlace>,
    cx: &mut App,
) -> Task<Result<Found, String>> {
    let asked = at.ok_or(ByName::Revision).and_then(|at| {
        start(&at.root, &at.path, cx);
        Ok((reading(Some(&at.root), &at.path, cx)?, at))
    });
    cx.background_spawn(async move {
        let asked = asked.and_then(|(client, at)| {
            let (text, byte) = at.read().ok_or(ByName::NoAnswer)?;
            Ok((client, at.path, text, byte))
        });
        let found = |outside, places: Vec<Location>, by_name| Found {
            outside,
            read: crate::code::read_outside(&places),
            places,
            by_name,
        };
        if !ask.searched() {
            let (client, path, text, byte) = match asked {
                Ok((client, path, text, byte)) => (Some(client), path, text, byte),
                Err(_) => (None, PathBuf::new(), String::new(), 0),
            };
            let places = ask_server(client, ask, &path, &text, byte)?;
            return Ok(found(false, places, None));
        }
        let answer = asked
            .and_then(|(client, path, text, byte)| self::ask(&client, ask, &path, &text, byte));
        let why = match answer {
            // An empty answer from the server: defined outside the work tree only.
            Ok(places) => return Ok(found(places.is_empty(), places, None)),
            Err(why) => why,
        };
        let places = match ask {
            Ask::References => repo.references(rev.as_deref(), &name),
            _ => repo.definitions(rev.as_deref(), &name),
        };
        Ok(found(false, places.map_err(|e| e.to_string())?, Some(why)))
    })
}

/// Asks the server that reads the file `at` is in, if one runs, what it says of the symbol there, as
/// Markdown (NAVIGA-7).
pub fn hover(
    at: ServerPlace,
    cx: &App,
) -> Option<impl FnOnce(&App) -> Task<Option<String>> + use<>> {
    let client = running(&at.root, &at.path, cx)?;
    Some(move |cx: &App| {
        cx.background_spawn(async move {
            let (text, byte) = at.read()?;
            match client.hover(&at.path, &text, byte, HOVER_WAIT) {
                Ok(hover) => hover.map(|hover| hover_markdown(hover.contents)),
                Err(error) => {
                    log::debug!("language server: {error}");
                    None
                }
            }
        })
    })
}

/// How long an agent's question waits for the server, which may have just started.
const AGENT_WAIT: Duration = Duration::from_secs(20);

/// How long an agent's question waits for a server that has not finished its work, when other
/// than [`AGENT_WAIT`], as in tests.
pub struct IndexWait(pub Duration);

impl Global for IndexWait {}

/// How long a server that just started has to say what it begins.
const BEGINS: Duration = Duration::from_secs(1);

/// How long a server is without work before it counts as finished: one step of it ends before
/// the next begins.
const BETWEEN: Duration = Duration::from_millis(300);

/// How long [`answer`] waits for diagnostics of a file it gave the server.
const PUBLISH_WAIT: Duration = Duration::from_secs(5);

/// Waits until `client` has no `work` left, or `until`: the work it still has then. One that
/// just started (`fresh`) is given time to begin some. Blocks.
fn finished(
    client: &Client,
    work: impl Fn(&Client) -> Option<String>,
    fresh: bool,
    until: Instant,
) -> Option<String> {
    let mut idle = Instant::now();
    let mut enough = if fresh { BEGINS } else { Duration::ZERO };
    while !client.stopped() {
        match work(client) {
            Some(work) if Instant::now() >= until => return Some(work),
            Some(_) => (idle, enough) = (Instant::now(), BETWEEN),
            None if idle.elapsed() >= enough => return None,
            None => {}
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// Answers [`Command::Symbol`] and [`Command::Diagnostics`] from the work tree's language
/// servers, off the UI thread: with the text a code view shows of the file, else the file's.
/// A file no view shows is closed in its server again after. A server that is still reading the
/// work tree is waited for, for a while, and the answer says when it did not finish.
pub async fn answer(command: Command, cx: &mut AsyncApp) -> Result<Outcome, String> {
    let (dir, path) = match &command {
        Command::Symbol { repo, path, .. } => (repo, Some(path)),
        Command::Diagnostics { repo, path } => (repo, path.as_ref()),
        _ => return Err("not a language server question".into()),
    };
    let repo = Repo::discover(dir).map_err(|e| e.to_string())?;
    let root = repo.root().to_owned();
    let path = match path {
        Some(path) => Some(crate::instance::within(&repo, path)?),
        None => None,
    };
    let servers = cx
        .update(|cx| servers(cx))
        .ok_or("language servers are off")?;
    let tell = cx.update(|cx| tell_changes(&root, None, cx));
    cx.background_executor().spawn(async move { tell() }).await;
    let wait = cx.update(|cx| {
        cx.try_global::<IndexWait>()
            .map_or(AGENT_WAIT, |wait| wait.0)
    });
    let Some(path) = path else {
        let clients = servers.clients(&root);
        if clients.is_empty() {
            return Err(format!(
                "no language server runs for {}; name a file to start its server",
                root.display()
            ));
        }
        let published = cx.background_executor().spawn(async move {
            let until = Instant::now() + wait;
            let left = |client: &Arc<Client>| finished(client, Client::busy, false, until);
            let indexing = clients.iter().filter_map(left).collect::<Vec<_>>();
            let problems = clients.iter().flat_map(|client| client.problems());
            let mut diagnostics: Vec<_> = problems.map(|problem| diagnostic(&problem)).collect();
            diagnostics
                .sort_by(|a, b| (&a.place.path, a.place.line).cmp(&(&b.place.path, b.place.line)));
            Outcome::Diagnostics {
                diagnostics,
                indexing: indexing.into_iter().next(),
            }
        });
        return Ok(published.await);
    };
    let (viewed, shown) = cx.update(|cx| shown_text(&root, &path, cx));
    let (at, file) = (root.clone(), path.clone());
    let asking = cx.background_executor().spawn(async move {
        let text = match shown {
            Some(text) => text,
            None => std::fs::read_to_string(at.join(&file))
                .map_err(|e| format!("{}: {e}", file.display()))?,
        };
        let fresh = servers.running(&at, &file).is_none();
        let client = servers
            .get(&at, &file)
            .map_err(|e| format!("the language server did not start: {e}"))?
            .ok_or(format!("no language server is set for {}", file.display()))?;
        let answered = ask_client(&client, &command, &repo, (&file, &text), fresh, wait);
        Ok::<_, String>((client, answered))
    });
    let (client, answered) = asking.await?;
    if !viewed {
        cx.update(|cx| {
            let showing = cx.try_global::<Showing>();
            if !showing.is_some_and(|s| s.0.contains_key(&(root.clone(), path.clone()))) {
                cx.background_spawn(async move {
                    if let Err(error) = client.close(&path) {
                        log::debug!("language server: {error}");
                    }
                })
                .detach();
            }
        });
    }
    answered
}

/// [`answer`]'s question to `client`, which just started when `fresh`, about the file of `repo`
/// and its text, after waiting up to `wait` for what it is at. Blocks.
fn ask_client(
    client: &Client,
    command: &Command,
    repo: &Repo,
    (path, text): (&Path, &str),
    fresh: bool,
    wait: Duration,
) -> Result<Outcome, String> {
    let until = Instant::now() + wait;
    let published = client.published();
    let held = client.holds(path, text);
    // Some servers begin their work with the first file they are given.
    client.sync(path, text)?;
    let Command::Symbol {
        line, column, ask, ..
    } = *command
    else {
        let indexing = finished(client, Client::busy, fresh, until);
        // Given the text, the server publishes for it.
        let waited = Instant::now();
        while !held && client.published() == published && waited.elapsed() < PUBLISH_WAIT {
            std::thread::sleep(Duration::from_millis(50));
        }
        let diagnostics = (client.problems().iter())
            .filter(|problem| problem.location.path == path)
            .map(diagnostic)
            .collect();
        return Ok(Outcome::Diagnostics {
            diagnostics,
            indexing,
        });
    };
    let offset =
        detente_core::vim::line_byte(text, line.saturating_sub(1), column.saturating_sub(1))
            .ok_or(format!("{} has no line {line}", path.display()))?;
    let indexing = finished(client, Client::indexing, fresh, until);
    let found = match ask {
        SymbolAsk::Hover => {
            return Ok(Outcome::Hover {
                hover: client
                    .hover(path, text, offset, AGENT_WAIT)?
                    .map(|hover| hover_markdown(hover.contents))
                    .filter(|text| !text.trim().is_empty()),
                indexing,
            });
        }
        SymbolAsk::Definition => client.definitions(path, text, offset, AGENT_WAIT),
        SymbolAsk::References => client.references(path, text, offset, AGENT_WAIT),
        SymbolAsk::Implementations => {
            (client.implementations(path, text, offset, AGENT_WAIT)).map(|(found, _)| found)
        }
        SymbolAsk::TypeDefinition => {
            (client.type_definitions(path, text, offset, AGENT_WAIT)).map(|(found, _)| found)
        }
        SymbolAsk::Callers => client.callers(path, text, offset, AGENT_WAIT),
    };
    let none = found.as_ref().map_or(true, Vec::is_empty);
    // The search by name knows what an unfinished server does not yet.
    let named = (none && indexing.is_some())
        .then(|| by_name(repo, ask, text, offset))
        .flatten();
    let by_name = named.is_some();
    let places = match named {
        Some(named) => named,
        None => found?,
    };
    let place = |l: Location| SourcePlace {
        path: l.path,
        line: l.line + 1,
        column: l.column + 1,
    };
    Ok(Outcome::Places {
        places: places.into_iter().map(place).collect(),
        indexing,
        by_name,
    })
}

/// What a search of `repo`'s work tree finds of the name at byte `offset` of `text`, when `ask`
/// is something one finds, and it finds some.
fn by_name(repo: &Repo, ask: SymbolAsk, text: &str, offset: usize) -> Option<Vec<Location>> {
    let (_, name) = detente_core::navigate::word_at(text, offset)?;
    let found = match ask {
        SymbolAsk::Definition => repo.definitions(None, name),
        SymbolAsk::References => repo.references(None, name),
        _ => return None,
    };
    found.ok().filter(|found| !found.is_empty())
}

/// `problem` as a command's outcome names it.
fn diagnostic(problem: &Problem) -> Diagnostic {
    Diagnostic {
        place: SourcePlace {
            path: problem.location.path.clone(),
            line: problem.location.line + 1,
            column: problem.location.column + 1,
        },
        severity: severity_name(problem.severity).into(),
        message: problem.message.clone(),
        source: problem.source.clone(),
    }
}

/// A hover's contents as Markdown: marked code as fenced blocks.
fn hover_markdown(contents: lsp_types::HoverContents) -> String {
    use lsp_types::{HoverContents, MarkedString};
    let marked = |marked: MarkedString| match marked {
        MarkedString::String(text) => text,
        MarkedString::LanguageString(code) => {
            format!("```{}\n{}\n```", code.language, code.value)
        }
    };
    match contents {
        HoverContents::Scalar(one) => marked(one),
        HoverContents::Array(many) => many
            .into_iter()
            .map(marked)
            .collect::<Vec<_>>()
            .join("\n\n"),
        HoverContents::Markup(markup) => markup.value,
    }
}

/// Whether a code view shows work tree file `path` of the repository at `root`, and its text
/// with the unsaved edits of one that has any. Without, the file on disk is what there is, which a
/// view that does not show has not read again.
fn shown_text(root: &Path, path: &Path, cx: &App) -> (bool, Option<String>) {
    let views = crate::code::views(cx).into_iter();
    let views = views.filter(|view| {
        let code = view.read(cx);
        code.rev.is_none() && code.repo().root() == root && code.location.path == path
    });
    let views: Vec<_> = views.collect();
    let edited = views.iter().find(|view| view.read(cx).keeps(path, cx));
    let text = edited.map(|view| view.read(cx).editor.read(cx).text().to_string());
    (!views.is_empty(), text)
}

/// Hovers from the server that reads the shown revision, if one does (NAVIGA-7).
pub struct Hovers {
    pub repo: Repo,
    pub rev: Option<String>,
    /// The file shown.
    pub path: Rc<RefCell<PathBuf>>,
}

impl HoverProvider for Hovers {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Option<lsp_types::Hover>>> {
        let path = self.path.borrow().clone();
        let root = crate::hidden::root(&self.repo, self.rev.as_deref(), cx);
        let Some(client) = root.and_then(|root| running(&root, &path, cx)) else {
            return Task::ready(Ok(None));
        };
        let text = text.to_string();
        let boxed = boxes_code(window, cx);
        cx.background_spawn(async move {
            let hover = client.hover(&path, &text, offset, HOVER_WAIT);
            let hover = hover.unwrap_or_else(|error| {
                log::debug!("language server: {error}");
                None
            });
            Ok(hover.map(|hover| match boxed {
                true => hover,
                false => without_boxes(hover),
            }))
        })
    }
}

/// Whether the editor's own Markdown can draw a box behind code in text. It is as high as the font's
/// capitals, and for a font that does not say how high those are (DejaVu Sans Mono) it is a bar
/// through the text.
fn boxes_code(window: &Window, cx: &App) -> bool {
    let theme = cx.theme();
    let fonts = window.text_system();
    let font = fonts.resolve_font(&gpui::font(theme.mono_font_family.clone()));
    fonts.cap_height(font, theme.mono_font_size) > gpui::px(0.)
}

/// `hover` with the code in its text as plain text.
fn without_boxes(hover: lsp_types::Hover) -> lsp_types::Hover {
    let markdown = hover_markdown(hover.contents);
    let contents = lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
        kind: lsp_types::MarkupKind::Markdown,
        value: detente_core::github::with_plain_code(&markdown),
    });
    lsp_types::Hover { contents, ..hover }
}
