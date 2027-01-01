//! The app instance (ARCH-6): executes [`Command`]s against workspace windows, and serves them
//! on the user's socket.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use detente_core::command::{
    AskedKind, Command, Finding, FindingState, Lines, OperationStep, Outcome, Owner, Place,
    ProposalStatus, Request, Step, Style, Target, check_each,
};
use detente_core::git::Repo;
use gpui::{AnyWindowHandle, App, AsyncApp, Entity, Global, Window};

use crate::activity::Did;
use crate::notify::{Subject, notify};
use crate::workspace::{AgentSession, Link, Workspace};

/// A workspace window.
#[derive(Clone)]
pub struct WorkspaceWindow {
    pub handle: AnyWindowHandle,
    pub workspace: Entity<Workspace>,
}

/// The workspace windows, oldest first.
#[derive(Default)]
pub struct Instance {
    pub windows: Vec<WorkspaceWindow>,
    next_window: u64,
    /// Drops a window from `windows` when it closes, so its views go with it.
    closes: Option<gpui::Subscription>,
    /// Where the last window id is kept, so a new run does not give an id an agent session
    /// still holds from the last one to another window.
    ids: Option<std::path::PathBuf>,
    /// The workspace window the user focused last.
    last_focused: Option<AnyWindowHandle>,
    /// What the first window says went wrong before there was one.
    warning: Option<String>,
    /// The named sessions a window is being opened for, while the [`Turn`] is held.
    opening: HashMap<String, std::rc::Weak<()>>,
    /// The connections whose other end is gone while a wait of theirs is still held.
    gone: HashSet<u64>,
}

impl Global for Instance {}

/// Held while a command opens the window of a named session, until the session has it.
type Turn = std::rc::Rc<()>;

/// Runs `request` as [`execute_on`] does (as [`execute`] without a connection), first opening
/// the window it runs in when it needs a new one: windows open on a later turn of the app's
/// loop. A refused command closes the window opened for it.
pub async fn run(
    connection: Option<u64>,
    request: Request,
    cx: &mut AsyncApp,
) -> Result<Outcome, String> {
    run_once(connection, request, true, cx).await
}

/// [`run`], bringing the view a conflict command is about to the front only when it `shows`.
async fn run_once(
    connection: Option<u64>,
    mut request: Request,
    shows: bool,
    cx: &mut AsyncApp,
) -> Result<Outcome, String> {
    if let Command::Await { check, timeout_ms } = request.command {
        let check = Request {
            command: *check,
            ..request
        };
        return settle(connection, check, timeout_ms, cx).await;
    }
    // Git runs off the UI thread: a snapshot entirely, and what opening a file or diff reads,
    // before any window opens for it.
    if let Command::MarkReviewed { repo } = &request.command {
        let repo = repo.clone();
        let marking = cx
            .background_executor()
            .spawn(async move { mark_reviewed(&repo) });
        return marking.await;
    }
    if let Command::Symbol { .. } | Command::Diagnostics { .. } = &request.command {
        return crate::lsp::answer(request.command, cx).await;
    }
    let mut read = match &request.command {
        Command::Follow { repo, link } => {
            let (repo, link) = (repo.clone(), link.clone());
            let places = cx.update(|cx| crate::links::places(&link, cx));
            let finding = cx
                .background_executor()
                .spawn(async move { find_link(&repo, &link, &places) });
            finding.await?
        }
        Command::Open { .. }
        | Command::OpenDiff { .. }
        | Command::OpenPr { .. }
        | Command::GetConflicts { .. }
        | Command::ResolveConflict { .. }
        | Command::MarkResolved { .. }
        | Command::StepOperation { .. }
        | Command::Ask { .. }
        | Command::Tour { .. }
        | Command::AddFindings { .. }
        | Command::DraftPull { .. }
        | Command::ProposePatch { .. } => {
            let command = request.command.clone();
            let reading = cx
                .background_executor()
                .spawn(async move { read(&command) });
            reading.await?
        }
        Command::ReviewFindings => {
            let (window, reading) = cx.update(|cx| {
                let window = window(request.target, false, cx)?;
                let reading = window.workspace.read(cx).off_head(cx)?;
                Ok::<_, String>((window, reading))
            })?;
            Read::OffHead(window, reading.await?)
        }
        Command::Highlight {
            view,
            path: Some(path),
            lines,
            ..
        }
        | Command::Annotate {
            view,
            path: Some(path),
            lines,
            ..
        } => {
            let checking = cx.update(|cx| {
                let window = window(request.target, false, cx)?;
                let workspace = window.workspace.read(cx);
                workspace.check_lines(*view, path, *lines, cx)
            })?;
            checking.await?;
            Read::Nothing
        }
        _ => Read::Nothing,
    };
    if let (Some(_), Command::Open { lines, .. }, Read::File(_, path, Some(text))) =
        (&request.session, &request.command, &read)
        && let Some(lines) = lines
    {
        // An agent's are from a file that changed since. A user's open it all the same.
        lines.check_start(text, &path.display().to_string())?;
    }
    // Calls made at once under one name share the window the first of them opens.
    let turn = take_turn(&mut request, cx).await;
    if let Read::Conflicts(repo) = &read {
        let repo = repo.clone();
        let shows = shows.then_some(request.session.is_some());
        request.target = open_conflicts(repo.root(), request.target, shows, cx).await?;
        stage_conflicts(&repo, &request.command, cx).await?;
        if let Command::MarkResolved { .. } = request.command {
            read = Read::Marked(repo);
        }
    }
    let mut opened = None;
    if cx.update(|cx| opens_window(&request, cx)) {
        let window = new_window(cx).await?;
        request.target = Target::Window(cx.update(|cx| window.workspace.read(cx).id));
        opened = Some(window);
    }
    // Lines given for findings, a tour, or a question, and those answered, are of their files as
    // they are now.
    let adds = matches!(
        request.command,
        Command::AddFindings { .. } | Command::Tour { .. } | Command::Ask { .. }
    );
    let of_lines = matches!(
        request.command,
        Command::UpdateFinding { .. }
            | Command::ListFindings
            | Command::RemoveFindings { .. }
            | Command::TourFindings
            | Command::ReviewFindings
    );
    if adds || of_lines {
        follow_lines(request.target, cx).await;
    }
    let result = cx.update(|cx| match connection {
        Some(connection) => execute_read_on(connection, request, read, cx),
        None => execute_read(request, read, None, cx),
    });
    drop(turn);
    if let (
        true,
        Ok(
            Outcome::Findings { window, .. }
            | Outcome::TourStarted { window, .. }
            | Outcome::Asked { window, .. },
        ),
    ) = (adds, &result)
    {
        follow_lines(Target::Window(*window), cx).await;
    }
    if let (Err(_), Some(window)) = (&result, opened) {
        cx.update(|cx| {
            // Its id goes to the next window, as no outcome named it.
            let id = window.workspace.read(cx).id;
            let instance = cx.default_global::<Instance>();
            instance.windows.retain(|w| w.handle != window.handle);
            if instance.next_window == id {
                instance.next_window -= 1;
            }
            let _ = window
                .handle
                .update(cx, |_, window, _| window.remove_window());
        });
    }
    result
}

/// Brings the lines held in the window `target` names up to date with the edits to their files.
async fn follow_lines(target: Target, cx: &mut AsyncApp) {
    let following = cx.update(|cx| {
        let target = window(target, false, cx).ok()?;
        Some((target.workspace).update(cx, |ws, cx| ws.follow_lines(cx)))
    });
    if let Some(following) = following {
        following.await;
    }
}

/// Waits until no window is being opened for the named session of `request`, when it is to run in
/// a new one, and has it run in the window the session has by then. Else the turn to open one is
/// this request's, for as long as what is returned is kept.
async fn take_turn(request: &mut Request, cx: &mut AsyncApp) -> Option<Turn> {
    let name = (request.session.clone()).filter(|_| request.named)?;
    let clock = cx.background_executor().clone();
    loop {
        if request.target != Target::New {
            return None;
        }
        let turn = cx.update(|cx| {
            let opening = &mut cx.default_global::<Instance>().opening;
            opening.retain(|_, turn| turn.strong_count() > 0);
            if opening.contains_key(&name) {
                return None;
            }
            let own = session_windows(|held| held.is_named(&name), cx);
            if let Some(own) = own.last() {
                request.target = Target::Window(own.workspace.read(cx).id);
                return None;
            }
            let turn = Turn::new(());
            let opening = &mut cx.default_global::<Instance>().opening;
            opening.insert(name.clone(), std::rc::Rc::downgrade(&turn));
            Some(turn)
        });
        if turn.is_some() {
            return turn;
        }
        if request.target == Target::New {
            clock.timer(AWAIT_EVERY).await;
        }
    }
}

/// How often an awaited check runs again while its outcome is pending.
const AWAIT_EVERY: Duration = Duration::from_millis(50);

/// Runs `check` every [`AWAIT_EVERY`] until its outcome is no longer pending or `timeout_ms`
/// passes ([`Command::Await`]), answering with the outcome as it then stands. It ends unanswered
/// once the other end of `connection` is gone: nobody is told then.
async fn settle(
    connection: Option<u64>,
    check: Request,
    timeout_ms: u64,
    cx: &mut AsyncApp,
) -> Result<Outcome, String> {
    if !check.command.awaitable() {
        return Err(
            "await takes get_answer, get_tour, get_proposal, get_conflicts, or count_messages"
                .into(),
        );
    }
    let clock = cx.background_executor().clone();
    let deadline = clock.now() + Duration::from_millis(timeout_ms);
    let mut listening = (check.command == Command::CountMessages)
        .then(|| cx.update(|cx| listen(&check, cx)))
        .flatten();
    loop {
        if connection.is_some_and(|connection| cx.update(|cx| is_gone(connection, cx))) {
            if let Some(listening) = &mut listening {
                listening.gone = true;
            }
            return Err("the connection closed".into());
        }
        // Where the user is by now is not the awaited command's to change.
        let outcome = Box::pin(run_once(connection, check.clone(), false, cx)).await?;
        let left = deadline.saturating_duration_since(clock.now());
        if !outcome.pending() || left.is_zero() {
            if let Some(listening) = listening.filter(|_| !outcome.pending()) {
                listening.told(cx);
            }
            return Ok(outcome);
        }
        clock.timer(AWAIT_EVERY.min(left)).await;
    }
}

/// How long an agent counts as listening after a wait for messages ended: it asks for the next.
const LISTENS_ON: Duration = Duration::from_secs(2);

/// An agent's wait for messages, which the windows whose messages it is told of show while it is
/// kept, and [`LISTENS_ON`] longer unless the agent is `gone`.
struct Listening {
    held: Option<std::rc::Rc<()>>,
    gone: bool,
    windows: Vec<gpui::WeakEntity<Workspace>>,
    cx: AsyncApp,
}

impl Listening {
    /// Ends as the agent is told that there are messages.
    fn told(&self, cx: &mut AsyncApp) {
        for window in &self.windows {
            let _ = window.update(cx, |ws, cx| ws.told_of_messages(cx));
        }
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let (held, windows) = (self.held.take(), std::mem::take(&mut self.windows));
        let gone = self.gone;
        self.cx
            .spawn(async move |cx| {
                if !gone {
                    cx.background_executor().timer(LISTENS_ON).await;
                }
                drop(held);
                for window in windows {
                    let _ = window.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
    }
}

/// Has the windows whose messages `check`, a [`Command::CountMessages`], counts show that an agent
/// waits for them.
fn listen(check: &Request, cx: &mut App) -> Option<Listening> {
    let held = std::rc::Rc::new(());
    let windows = message_windows(check.session.is_some(), check.target, cx).ok()?;
    for window in &windows {
        window.workspace.update(cx, |ws, cx| ws.listen(&held, cx));
    }
    Some(Listening {
        held: Some(held),
        gone: false,
        windows: windows.iter().map(|w| w.workspace.downgrade()).collect(),
        cx: cx.to_async(),
    })
}

/// Opens a conflict tab for the repository at `root` unless one is open (AGENT-8): in
/// the window `target` names, else in a new one, which is the target returned. An open one
/// first takes in a change to the index made since it last checked (CONFLI-1), as the agent's
/// own git commands make, and with `shows` comes to the front ([`show_conflicts`]).
async fn open_conflicts(
    root: &Path,
    target: Target,
    // Whether an agent's session asks.
    shows: Option<bool>,
    cx: &mut AsyncApp,
) -> Result<Target, String> {
    if let Some(view) = cx.update(|cx| crate::conflicts::view_of(root, cx)) {
        if let Some(reading) = cx.update(|cx| view.update(cx, |view, cx| view.check_index(cx))) {
            reading.await;
        }
        if let Some(by_agent) = shows {
            cx.update(|cx| show_conflicts(target, &view, by_agent, cx));
        }
        return Ok(target);
    }
    let dir = root.to_path_buf();
    let loading = cx
        .background_executor()
        .spawn(async move { crate::load(&dir) });
    let (session, repo) = loading.await?;
    // Another command may have opened one while this one's files were read.
    if cx.update(|cx| crate::conflicts::view_of(root, cx).is_some()) {
        return Ok(target);
    }
    cx.update(|cx| crate::start::record_recent(repo.root(), cx));
    let (shown, target) = match cx.update(|cx| window(target, false, cx)) {
        Ok(shown) => (shown, target),
        // The session's window was closed: it is told so.
        Err(error) if matches!(target, Target::Window(_)) => return Err(error),
        Err(_) => {
            let made = new_window(cx).await?;
            let id = cx.update(|cx| made.workspace.read(cx).id);
            (made, Target::Window(id))
        }
    };
    let workspace = shown.workspace.clone();
    cx.update(|cx| {
        shown.handle.update(cx, |_, window, cx| {
            workspace.update(cx, |ws, cx| {
                ws.open_conflicts(session, Some(repo), window, cx)
            })
        })
    })
    .map_err(|e| e.to_string())??;
    Ok(target)
}

/// Brings the tab of `view` to the front of its pane when the window `target` names has it behind
/// another, held as other moves are ([`Workspace::moving`]).
fn show_conflicts(
    target: Target,
    view: &Entity<crate::conflicts::ConflictView>,
    by_agent: bool,
    cx: &mut App,
) {
    let Target::Window(id) = target else {
        return;
    };
    let Some(target) = find_window(id, cx) else {
        return;
    };
    let workspace = target.workspace.clone();
    let shown = target.handle.update(cx, |_, window, cx| {
        workspace.update(cx, |ws, cx| {
            let is = |tab: &&crate::workspace::Tab| tab.view.conflicts() == Some(view);
            let behind = (ws.panes().into_iter())
                .filter(|pane| !pane.tabs.get(pane.active).as_ref().is_some_and(is))
                .find_map(|pane| pane.tabs.iter().find(is).map(|tab| tab.id));
            if let Some(tab) = behind {
                let _ = ws.moving(by_agent, window, cx, |ws, window, cx| {
                    ws.focus_view(Some(tab), None, window, cx)
                });
            }
        })
    });
    if let Err(error) = shown {
        log::warn!("could not show the conflicts: {error}");
    }
}

/// Stages in the open conflict view of `repo` what `command` does before it is answered, off the
/// UI thread: the file marked resolved, or the resolved files before the operation goes on.
async fn stage_conflicts(repo: &Repo, command: &Command, cx: &mut AsyncApp) -> Result<(), String> {
    let staging = match command {
        Command::MarkResolved { path, .. } => {
            let path = within(repo, path)?;
            let view = cx.update(|cx| view_of(repo, cx))?;
            cx.update(|cx| {
                let stay = busy_with(&view, cx);
                view.update(cx, |view, cx| view.mark_path(&path, stay, cx))
            })
        }
        Command::StepOperation {
            step: OperationStep::Continue,
            ..
        } => {
            let view = cx.update(|cx| view_of(repo, cx))?;
            cx.update(|cx| {
                let stay = busy_with(&view, cx);
                view.update(cx, |view, cx| view.stage_resolved(stay, cx))
            })
        }
        _ => return Ok(()),
    };
    staging.await
}

/// The open conflict view of `repo`.
fn view_of(repo: &Repo, cx: &App) -> Result<Entity<crate::conflicts::ConflictView>, String> {
    crate::conflicts::view_of(repo.root(), cx).ok_or(format!(
        "no conflict view is open for {}",
        repo.root().display()
    ))
}

/// Whether the user is at work in the window of `view`: their next key is for the conflict they
/// see, so an agent's command leaves it the current one, whether or not the window follows the
/// agent (WORKSP-7).
fn busy_with(view: &Entity<crate::conflicts::ConflictView>, cx: &App) -> bool {
    workspaces(cx).iter().any(|ws| {
        let ws = ws.read(cx);
        ws.busy() && holds(ws, view)
    })
}

/// Whether `view` is a tab of `ws`.
fn holds(ws: &Workspace, view: &Entity<crate::conflicts::ConflictView>) -> bool {
    (ws.tabs()).any(|tab| tab.view.conflicts() == Some(view))
}

/// The window `target` names, when `view` is in that one.
fn shown_in(
    target: Target,
    view: &Entity<crate::conflicts::ConflictView>,
    cx: &App,
) -> Option<u64> {
    match target {
        Target::Window(id) => find_window(id, cx)
            .is_some_and(|w| holds(w.workspace.read(cx), view))
            .then_some(id),
        _ => None,
    }
}

/// The open conflict view of the repository `read` found for a conflict command.
fn conflict_view(
    read: Read,
    cx: &App,
) -> Result<(Repo, Entity<crate::conflicts::ConflictView>), String> {
    let Read::Conflicts(repo) = read else {
        return Err("the repository was not read".into());
    };
    let view = view_of(&repo, cx)?;
    Ok((repo, view))
}

/// Whether `request` makes views in a window that is not open yet: one sent to a new window,
/// or to the focused one while none is open.
fn opens_window(request: &Request, cx: &mut App) -> bool {
    let makes_views = matches!(
        request.command,
        Command::Open { .. }
            | Command::OpenDiff { .. }
            | Command::OpenPr { .. }
            | Command::Follow { .. }
            | Command::Ask { .. }
            | Command::Tour { .. }
            | Command::AddFindings { .. }
            | Command::DraftPull { .. }
            | Command::ProposePatch { .. }
    );
    makes_views
        && match request.target {
            Target::New => true,
            Target::Window(_) => false,
            Target::Focused => {
                let alive = cx.windows();
                !cx.try_global::<Instance>()
                    .is_some_and(|i| i.windows.iter().any(|w| alive.contains(&w.handle)))
            }
        }
}

/// Runs `request`, which came on app connection `connection`, and when it is an agent
/// session's, gives the window it ran in to the session (AGENT-1), unless it reached the
/// window as the focused one.
pub fn execute_on(connection: u64, request: Request, cx: &mut App) -> Result<Outcome, String> {
    let read = read(&request.command)?;
    execute_read_on(connection, request, read, cx)
}

/// [`execute_on`], with what the command reads from git read already.
fn execute_read_on(
    connection: u64,
    request: Request,
    read: Read,
    cx: &mut App,
) -> Result<Outcome, String> {
    let session = request.session.clone();
    let link = match request.named {
        true => Link::Named,
        false => Link::Connection(connection),
    };
    let target = request.target;
    // The views each window has before, to tell which ones the session opens.
    let before: Vec<(u64, u64)> = match (&session, cx.try_global::<Instance>()) {
        (Some(_), Some(instance)) => instance
            .windows
            .iter()
            .map(|w| {
                let ws = w.workspace.read(cx);
                (ws.id, ws.next_view())
            })
            .collect(),
        _ => Vec::new(),
    };
    let result = execute_read(request, read, Some(link), cx);
    // A request that reached the window the user focused (e.g. reading the selection before
    // the session made a window) leaves it to the user.
    let claims = !matches!(target, Target::Focused);
    if let (Some(name), Ok(outcome), true) = (session, &result, claims) {
        let id = outcome.window().or(match target {
            Target::Window(id) => Some(id),
            _ => None,
        });
        if let Some(window) = id.and_then(|id| find_window(id, cx)) {
            let workspace = window.workspace.clone();
            let _ = window.handle.update(cx, |_, window, cx| {
                workspace.update(cx, |ws, cx| {
                    let from = before
                        .iter()
                        .find(|(id, _)| *id == ws.id)
                        .map_or(0, |b| b.1);
                    ws.mark_agent_views(from, cx);
                    ws.attach(name, link, window, cx)
                })
            });
        }
    }
    result
}

/// Ends the wait held for `connection`, whose other end is gone.
pub fn connection_gone(connection: u64, cx: &mut App) {
    cx.default_global::<Instance>().gone.insert(connection);
}

fn is_gone(connection: u64, cx: &App) -> bool {
    (cx.try_global::<Instance>()).is_some_and(|instance| instance.gone.contains(&connection))
}

/// Marks the windows of the agent session that sent on `connection` disconnected, now that
/// the connection closed.
pub fn connection_closed(connection: u64, cx: &mut App) {
    cx.default_global::<Instance>().gone.remove(&connection);
    let windows = cx
        .try_global::<Instance>()
        .map(|i| i.windows.clone())
        .unwrap_or_default();
    for window in windows {
        let workspace = window.workspace.clone();
        let _ = window.handle.update(cx, |_, window, cx| {
            workspace.update(cx, |ws, cx| ws.detach(connection, window, cx))
        });
    }
}

/// Tells an agent session that has no window of its own, so no messages either, how it gets one.
const NO_WINDOW_YET: &str = "the session has no window yet for the user to write in; call open, \
                             ask, tour, or add_findings first";

/// The windows whose messages are read or counted for the agent of the window `to`, that one
/// first: also those that no session holds, when no other agent is connected (AGENT-9). An
/// agent session (`session`) reading the focused window has none of its own yet, and does not
/// take another session's messages.
fn message_windows(
    session: bool,
    to: Target,
    cx: &mut App,
) -> Result<Vec<WorkspaceWindow>, String> {
    let own = !(session && matches!(to, Target::Focused));
    let target = window(to, false, cx).map_err(|error| match own {
        true => error,
        false => NO_WINDOW_YET.to_owned(),
    })?;
    let id = target.workspace.entity_id();
    let held = target.workspace.read(cx).session.clone();
    if !session && !held.as_ref().is_some_and(AgentSession::connected) {
        return Ok(vec![target]);
    }
    let others = session_windows(AgentSession::connected, cx)
        .iter()
        .any(|w| !own || w.workspace.entity_id() != id);
    let mut windows = match own || held.is_none() {
        true => vec![target],
        false => Vec::new(),
    };
    if !others {
        let open = cx.global::<Instance>().windows.clone();
        windows.extend(
            open.into_iter().filter(|w| {
                w.workspace.entity_id() != id && w.workspace.read(cx).session.is_none()
            }),
        );
    } else if !own && held.is_none() {
        return Err(
            "other agents are connected too, so messages from a window that is no agent's go to \
             none of them: open a window of your own for the user to write in"
                .into(),
        );
    }
    match windows.is_empty() {
        true => Err(NO_WINDOW_YET.into()),
        false => Ok(windows),
    }
}

/// The open window with id `id`.
fn find_window(id: u64, cx: &App) -> Option<WorkspaceWindow> {
    let alive = cx.windows();
    cx.try_global::<Instance>()?
        .windows
        .iter()
        .find(|w| alive.contains(&w.handle) && w.workspace.read(cx).id == id)
        .cloned()
}

/// Runs `request`'s command in the window it targets.
pub fn execute(request: Request, cx: &mut App) -> Result<Outcome, String> {
    let read = read(&request.command)?;
    execute_read(request, read, None, cx)
}

/// What a command reads from git before it runs: [`run`] reads it off the UI thread.
enum Read {
    Nothing,
    /// `open`: the repository, the file's path within it, and its text in the revision; `None`
    /// for an image that is not text, which the view reads and draws.
    File(Repo, PathBuf, Option<String>),
    /// `open_diff`: the repository, the path the diff is limited to, the base, and what the
    /// diff reads.
    Diff(Repo, Option<PathBuf>, String, Box<crate::diff::Read>),
    /// `open_pr`: the repository and what the pull request's diff reads.
    Pull(Repo, Box<crate::diff::Read>),
    /// `open_link`: the link, and what it is to.
    Link(detente_core::links::Link, Box<crate::links::Found>),
    /// `get_conflicts`, `resolve_conflict`, `mark_resolved`, and `step_operation`: the
    /// repository.
    Conflicts(Repo),
    /// `mark_resolved`, once the file is staged.
    Marked(Repo),
    /// `ask`, `tour`, and `add_findings`: the command with its places checked, to run.
    Checked(Box<Command>),
    /// `propose_patch`: the repository and what the patch's diff reads.
    Patch(Repo, Box<crate::proposals::Patched>),
    /// `draft_pull_request`: the repository, whose checked out branch can be read.
    Draft(Repo),
    /// `review_findings`: the window, and the files of the work tree that are not as at the head
    /// of the pull request it shows.
    OffHead(WorkspaceWindow, crate::findings::OffHead),
}

/// Finds what `link` is to in the repository at `repo`, else in the first of `places` that has
/// its repository.
fn find_link(repo: &Path, link: &str, places: &crate::links::Places) -> Result<Read, String> {
    let link = detente_core::links::parse(link).ok_or(format!("detente does not show {link}"))?;
    match crate::links::find(link.clone(), Repo::discover(repo).ok(), places)? {
        crate::links::Found::Nowhere => {
            let of = link.repository().map(|r| r.to_string()).unwrap_or_default();
            Err(format!("{of} is in no folder opened here: clone it first"))
        }
        found => Ok(Read::Link(link, Box::new(found))),
    }
}

/// Reads what `command` needs from git before it runs.
fn read(command: &Command) -> Result<Read, String> {
    match command {
        Command::Open {
            repo, path, rev, ..
        } => {
            let repo = Repo::discover(repo).map_err(|e| e.to_string())?;
            let path = within(&repo, path)?;
            let text = match repo.read(rev.as_deref(), &path) {
                Ok(text) => Some(text),
                Err(_)
                    if crate::picture::format_of(&path).is_some()
                        && repo.size(rev.as_deref(), &path).is_some() =>
                {
                    None
                }
                Err(error) => return Err(error.to_string()),
            };
            Ok(Read::File(repo, path, text))
        }
        Command::OpenDiff {
            repo,
            path,
            base,
            rev,
            lines,
            ..
        } => {
            let repo = Repo::discover(repo).map_err(|e| e.to_string())?;
            let scope = match path {
                Some(path) => Some(within(&repo, path)?),
                None => None,
            }
            .filter(|p| !p.as_os_str().is_empty() && p != Path::new("."));
            let base = match base {
                // Where the branch left it is found as the diff is read, and again later.
                Some(base) if base.ends_with("...") => base.clone(),
                _ => diff_base(&repo, base.clone(), rev.as_deref())?,
            };
            let read = crate::diff::Read::new(&repo, &base, rev.as_deref(), scope.as_deref())?;
            if let Some(lines) = lines {
                let file = (scope.as_ref())
                    .filter(|scope| read.files.iter().any(|file| file.path == **scope))
                    .ok_or("lines need the path of one changed file")?;
                check_new_lines(&repo, rev.as_deref(), file, *lines)?;
            }
            Ok(Read::Diff(repo, scope, base, Box::new(read)))
        }
        Command::OpenPr {
            repo, pull, base, ..
        } => {
            let repo = Repo::discover(repo).map_err(|e| e.to_string())?;
            for rev in [base, &pull.head_oid] {
                if !repo.has_commit(rev) {
                    return Err(format!("no revision {rev}"));
                }
            }
            let read = crate::diff::Read::new(&repo, base, Some(&pull.head_oid), None)?;
            Ok(Read::Pull(repo, Box::new(read)))
        }
        Command::Follow { repo, link } => find_link(repo, link, &Default::default()),
        Command::GetConflicts { repo }
        | Command::ResolveConflict { repo, .. }
        | Command::MarkResolved { repo, .. }
        | Command::StepOperation { repo, .. } => Repo::discover(repo)
            .map(Read::Conflicts)
            .map_err(|e| e.to_string()),
        Command::Ask { .. } | Command::Tour { .. } | Command::AddFindings { .. } => {
            checked(command.clone()).map(|command| Read::Checked(Box::new(command)))
        }
        Command::ProposePatch { repo, patch, .. } => {
            let repo = Repo::discover(repo).map_err(|e| e.to_string())?;
            let patched = crate::proposals::Patched::read(&repo, patch)?;
            Ok(Read::Patch(repo, Box::new(patched)))
        }
        Command::DraftPull { repo, base, .. } => {
            let repo = Repo::discover(repo).map_err(|e| e.to_string())?;
            let head = repo.head_branch()?;
            match base {
                Some(base) if !head.bases.contains(base) => {
                    Err(format!("no branch {base} of {} is fetched", head.remote))
                }
                _ => Ok(Read::Draft(repo)),
            }
        }
        _ => Ok(Read::Nothing),
    }
}

/// `command` with every place it names checked ([`check_place`]), and an option's patch checked
/// against its repository.
fn checked(mut command: Command) -> Result<Command, String> {
    match &mut command {
        Command::Ask { question } => {
            let options = std::mem::take(&mut question.options);
            question.options = check_each(
                "option",
                options,
                |option| &option.label,
                |mut option| {
                    option.anchor = option.anchor.map(check_place).transpose()?;
                    if let Some(patch) = &mut option.patch {
                        let repo = Repo::discover(&patch.repo)
                            .and_then(|repo| repo.patch_trees(&patch.patch).map(|_| repo))
                            .map_err(|e| e.to_string())?;
                        patch.repo = repo.root().to_path_buf();
                    }
                    Ok(option)
                },
            )?;
        }
        Command::Tour { steps } => {
            let given = std::mem::take(steps);
            *steps = check_each(
                "step",
                given,
                |step| &step.note,
                |step| {
                    let place = check_place(step.place)?;
                    Ok(Step { place, ..step })
                },
            )?;
        }
        Command::AddFindings { findings } => {
            let given = std::mem::take(findings);
            *findings = check_each(
                "finding",
                given,
                |finding| &finding.title,
                |finding| {
                    let place = check_place(finding.place)?;
                    Ok(Finding { place, ..finding })
                },
            )?;
        }
        _ => {}
    }
    Ok(command)
}

/// Records a snapshot of `repo`'s work tree as reviewed.
fn mark_reviewed(repo: &Path) -> Result<Outcome, String> {
    let repo = Repo::discover(repo).map_err(|e| e.to_string())?;
    let previous = repo.last_reviewed();
    let commit = repo.mark_reviewed().map_err(|e| e.to_string())?;
    Ok(Outcome::Snapshot { commit, previous })
}

/// [`execute`], with what the command reads from git read already, for a session that reaches the
/// app over `link`.
fn execute_read(
    request: Request,
    read: Read,
    link: Option<Link>,
    cx: &mut App,
) -> Result<Outcome, String> {
    let by_agent = request.session.is_some();
    // A command whose places were checked runs as checked.
    let (command, read) = match read {
        Read::Checked(command) => (*command, Read::Nothing),
        read => (request.command, read),
    };
    match command {
        Command::Ping => Ok(Outcome::Pong {
            version: env!("CARGO_PKG_VERSION").into(),
        }),
        // Waits, so only [`run`] takes it.
        Command::Await { .. } => Err("await runs only through the app's socket".into()),
        // Wait for a language server, so only [`run`] takes them.
        Command::Symbol { .. } | Command::Diagnostics { .. } => {
            Err("language server questions run only through the app's socket".into())
        }
        // Staged off the UI thread, by [`run`].
        Command::MarkResolved { path, .. } => {
            let Read::Marked(repo) = read else {
                return Err("mark_resolved runs only through the app's socket".into());
            };
            let view = view_of(&repo, cx)?;
            let shown = shown_in(request.target, &view, cx);
            Ok(view
                .read(cx)
                .settled_state(shown, &within(&repo, &path)?, None))
        }
        Command::Start { path, from } => {
            let opening = crate::Start::new(path.as_deref()).asked_in(from).open(cx);
            cx.spawn(async move |cx| match opening.await {
                Ok(()) => cx.update(|cx| cx.activate(true)),
                Err(error) => log::error!("could not open a window: {error:#}"),
            })
            .detach();
            Ok(Outcome::Starting)
        }
        Command::MarkReviewed { repo } => mark_reviewed(&repo),
        Command::Open {
            rev, lines, pane, ..
        } => {
            let Read::File(repo, path, text) = read else {
                return Err("the file was not read".into());
            };
            let target = window(request.target, true, cx)?;
            let workspace = target.workspace.clone();
            let (view, highlight) = target
                .handle
                .update(cx, |_, window, cx| {
                    bring_forward(window, cx);
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            let opened = ws.open_text(
                                repo,
                                rev,
                                path.clone(),
                                text,
                                lines,
                                pane,
                                window,
                                cx,
                            )?;
                            ws.record(opened.0, Some(path), Did::Opened { lines }, cx);
                            Ok::<_, String>(opened)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            let ws = target.workspace.read(cx);
            Ok(Outcome::Opened {
                window: ws.id,
                view,
                highlight,
                held: ws.held,
                edits: (ws.view(view)).map_or_else(Default::default, |v| v.read(cx).edits(cx)),
            })
        }
        Command::OpenDiff {
            rev, lines, pane, ..
        } => {
            let Read::Diff(repo, path, base, read) = read else {
                return Err("the diff was not read".into());
            };
            let target = window(request.target, true, cx)?;
            let workspace = target.workspace.clone();
            let (view, highlight) = target
                .handle
                .update(cx, |_, window, cx| {
                    bring_forward(window, cx);
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            let did = Did::Diffed {
                                base: base.clone(),
                                rev: rev.clone(),
                            };
                            let view = ws.open_diff_read(
                                repo,
                                path.clone(),
                                base,
                                rev,
                                Some(*read),
                                pane,
                                window,
                                cx,
                            )?;
                            let highlight = match path.as_deref().zip(lines) {
                                Some((path, lines)) => {
                                    ws.go_in_diff(view, path, lines, window, cx)?
                                }
                                None => None,
                            };
                            ws.record(view, path, did, cx);
                            Ok::<_, String>((view, highlight))
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            Ok(Outcome::Opened {
                window: target.workspace.read(cx).id,
                view,
                highlight,
                held: target.workspace.read(cx).held,
                edits: Default::default(),
            })
        }
        Command::OpenPr {
            pull, base, pane, ..
        } => {
            let Read::Pull(repo, read) = read else {
                return Err("the pull request's diff was not read".into());
            };
            let target = window(request.target, true, cx)?;
            let workspace = target.workspace.clone();
            let view = target
                .handle
                .update(cx, |_, window, cx| {
                    bring_forward(window, cx);
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            let did = Did::OpenedPull {
                                number: pull.number,
                                title: pull.title.clone(),
                            };
                            let view = ws.open_pull(repo, *pull, base, *read, pane, window, cx)?;
                            ws.record(view, None, did, cx);
                            Ok::<_, String>(view)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            Ok(Outcome::Opened {
                window: target.workspace.read(cx).id,
                view,
                highlight: None,
                held: target.workspace.read(cx).held,
                edits: Default::default(),
            })
        }
        Command::Follow { .. } => {
            let Read::Link(link, found) = read else {
                return Err("the link was not read".into());
            };
            let target = window(request.target, true, cx)?;
            let workspace = target.workspace.clone();
            let view = target
                .handle
                .update(cx, |_, window, cx| {
                    bring_forward(window, cx);
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            let view = ws.open_found(*found, &link, None, window, cx)?;
                            let title = link.title();
                            ws.record(view, None, Did::Followed { title }, cx);
                            Ok::<_, String>(view)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            Ok(Outcome::Opened {
                window: target.workspace.read(cx).id,
                view,
                highlight: None,
                held: target.workspace.read(cx).held,
                edits: Default::default(),
            })
        }
        Command::Highlight {
            view,
            path,
            lines,
            columns,
            style,
        } => {
            let target = window(request.target, false, cx)?;
            take_in(&target, view, cx);
            target.workspace.update(cx, |ws, cx| {
                let highlight = ws.highlight(view, path.as_deref(), lines, columns, style, cx)?;
                Ok(marked(ws, view, highlight, lines, style, None, cx))
            })
        }
        Command::Annotate {
            view,
            path,
            lines,
            note,
            style,
        } => {
            let target = window(request.target, false, cx)?;
            let style = style.unwrap_or(Style::Info);
            take_in(&target, view, cx);
            target.workspace.update(cx, |ws, cx| {
                let said = Some(note.clone());
                let highlight = ws.annotate(view, path.as_deref(), lines, note, style, cx)?;
                Ok(marked(ws, view, highlight, lines, style, said, cx))
            })
        }
        Command::Clear {
            view,
            highlight,
            owner,
        } => {
            let target = window(request.target, false, cx)?;
            let count = target
                .workspace
                .update(cx, |ws, cx| ws.clear(view, highlight, owner, cx))?;
            Ok(Outcome::Cleared { count })
        }
        Command::ListHighlights => {
            let target = window(request.target, false, cx)?;
            let ws = target.workspace.read(cx);
            let highlights = ws
                .listed_highlights(cx)
                .into_iter()
                .map(|h| detente_core::command::Highlighted {
                    highlight: h.id,
                    view: h.view,
                    path: h.path,
                    lines: h.lines,
                    columns: h.columns,
                    style: h.style,
                    owner: h.owner,
                    note: h.note,
                })
                .collect();
            Ok(Outcome::Highlights {
                window: ws.id,
                highlights,
            })
        }
        Command::Raise => {
            let target = window(request.target, false, cx)?;
            let raised = target
                .handle
                .update(cx, |_, window, cx| bring_forward(window, cx))
                .map_err(|e| e.to_string())?;
            Ok(Outcome::Raised {
                window: target.workspace.read(cx).id,
                raised,
            })
        }
        Command::DraftPull {
            title,
            body,
            base,
            draft,
            ..
        } => {
            let Read::Draft(repo) = read else {
                return Err("the repository was not read".into());
            };
            let target = window(request.target, true, cx)?;
            let workspace = target.workspace.clone();
            let drafted = crate::new_pull::Drafted {
                title,
                body,
                base,
                draft,
            };
            target
                .handle
                .update(cx, |_, window, cx| {
                    bring_forward(window, cx);
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.draft_pull(repo, drafted, window, cx)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            Ok(Outcome::Drafted {
                window: target.workspace.read(cx).id,
            })
        }
        Command::GetLayout => {
            let target = window(request.target, false, cx)?;
            Ok(layout(&target, cx))
        }
        Command::Advise => {
            let target = window(request.target, false, cx)?;
            let first = target.workspace.update(cx, |ws, _| ws.advise());
            Ok(Outcome::Advised { first })
        }
        Command::FindView { path } => {
            let target = window(request.target, false, cx)?;
            let view = target.workspace.read(cx).view_with(&path, cx)?;
            Ok(Outcome::Found { view })
        }
        Command::SetLayout { layout: new } => {
            let target = window(request.target, false, cx)?;
            let workspace = target.workspace.clone();
            target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.set_layout(new, window, cx)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            Ok(layout(&target, cx))
        }
        Command::Ask { question } => {
            let target = window(request.target, true, cx)?;
            let workspace = target.workspace.clone();
            let text = first_line(&question.text);
            let (question, in_front) = target
                .handle
                .update(cx, |_, window, cx| {
                    let in_front = window.is_window_active();
                    bring_forward(window, cx);
                    let asked = workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.ask(question, window, cx)
                        })
                    });
                    asked.map(|asked| (asked, in_front))
                })
                .map_err(|e| e.to_string())??;
            let id = target.workspace.read(cx).id;
            agent_asks(in_front, id, Subject::Question(question), &text, cx);
            Ok(Outcome::Asked {
                window: id,
                question,
            })
        }
        Command::Tour { steps } => {
            let target = window(request.target, true, cx)?;
            let workspace = target.workspace.clone();
            let text = steps
                .first()
                .map(|s| first_line(&s.note))
                .unwrap_or_default();
            let (tour, in_front) = target
                .handle
                .update(cx, |_, window, cx| {
                    let in_front = window.is_window_active();
                    bring_forward(window, cx);
                    let started = workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.tour(steps, window, cx)
                        })
                    });
                    started.map(|tour| (tour, in_front))
                })
                .map_err(|e| e.to_string())??;
            let id = target.workspace.read(cx).id;
            agent_asks(in_front, id, Subject::Tour(tour), &text, cx);
            Ok(Outcome::TourStarted { window: id, tour })
        }
        Command::TourFindings => {
            let target = window(request.target, false, cx)?;
            let workspace = target.workspace.clone();
            let tour = target
                .handle
                .update(cx, |_, window, cx| {
                    bring_forward(window, cx);
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.tour_findings(window, cx)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            Ok(Outcome::TourStarted {
                window: target.workspace.read(cx).id,
                tour,
            })
        }
        Command::ReviewFindings => {
            let Read::OffHead(target, off_head) = read else {
                return Err("the pull request's files were not read".into());
            };
            let workspace = target.workspace.clone();
            let (findings, refused) = target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| ws.review_findings(&off_head, window, cx))
                })
                .map_err(|e| e.to_string())??;
            target.workspace.update(cx, |ws, cx| {
                ws.record_review(off_head.number, findings.len(), cx)
            });
            Ok(Outcome::ReviewingFindings {
                window: target.workspace.read(cx).id,
                findings,
                refused,
            })
        }
        Command::AddReviewComments { pull, comments } => {
            let target = window(request.target, false, cx)?;
            let workspace = target.workspace.clone();
            let (pull, sending, pending) = target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| {
                        ws.add_review_comments(pull, comments, window, cx)
                    })
                })
                .map_err(|e| e.to_string())??;
            target
                .workspace
                .update(cx, |ws, cx| ws.record_review(pull, sending, cx));
            Ok(Outcome::Reviewing {
                window: target.workspace.read(cx).id,
                pull,
                sending,
                pending,
            })
        }
        Command::SubmitReview { pull, event, body } => {
            let target = window(request.target, false, cx)?;
            let workspace = target.workspace.clone();
            target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| ws.submit_review(pull, event, body, window, cx))
                })
                .map_err(|e| e.to_string())??;
            target.workspace.read(cx).review_state(pull, cx)
        }
        Command::RemoveReviewComment { pull, comment } => {
            let target = window(request.target, false, cx)?;
            target
                .workspace
                .update(cx, |ws, cx| ws.remove_review_comment(pull, &comment, cx))?;
            target.workspace.read(cx).review_state(pull, cx)
        }
        Command::GetReview { pull } => {
            let target = window(request.target, false, cx)?;
            target.workspace.read(cx).review_state(pull, cx)
        }
        Command::UnsavedFiles { repo } => Ok(Outcome::UnsavedFiles {
            files: crate::files::unsaved_edits(&repo, cx),
        }),
        Command::GetConflicts { .. } => {
            let (_, view) = conflict_view(read, cx)?;
            let shown = shown_in(request.target, &view, cx);
            Ok(view.read(cx).conflicts_state(shown))
        }
        Command::ResolveConflict {
            path,
            conflict,
            take,
            text,
            replace,
            note,
            ..
        } => {
            let (repo, view) = conflict_view(read, cx)?;
            let path = within(&repo, &path)?;
            if !replace {
                view.read(cx).check_not_users(&path, conflict)?;
            }
            let stay = busy_with(&view, cx);
            let of = crate::conflicts::By {
                window: match request.target {
                    Target::Window(id) => Some(id),
                    _ => None,
                },
                session: request.session.zip(link),
            };
            view.update(cx, |view, cx| {
                view.take(&path, conflict, take, text, stay, cx)?;
                view.credit(&path, conflict, of, note, cx);
                Ok::<_, String>(())
            })?;
            let shown = shown_in(request.target, &view, cx);
            Ok(view.read(cx).settled_state(shown, &path, Some(conflict)))
        }
        Command::StepOperation { step, .. } => {
            let (_, view) = conflict_view(read, cx)?;
            view.update(cx, |view, cx| view.run_step(step, cx))?;
            let shown = shown_in(request.target, &view, cx);
            Ok(view.read(cx).conflicts_state(shown))
        }
        Command::GetThreads { pull } => {
            let target = window(request.target, false, cx)?;
            target.workspace.read(cx).threads_state(pull, cx)
        }
        Command::ReplyToThread { pull, thread, body } => {
            let target = window(request.target, false, cx)?;
            target
                .workspace
                .update(cx, |ws, cx| ws.reply_to_thread(pull, &thread, &body, cx))?;
            target.workspace.read(cx).review_state(pull, cx)
        }
        Command::ResolveThread {
            pull,
            thread,
            resolved,
        } => {
            let target = window(request.target, false, cx)?;
            target
                .workspace
                .update(cx, |ws, cx| ws.resolve_thread(pull, &thread, resolved, cx))?;
            target.workspace.read(cx).threads_state(pull, cx)
        }
        Command::GetTour { tour } => {
            let target = window(request.target, false, cx)?;
            tour_outcome(&target, tour, cx)
        }
        Command::CancelTour { tour } => {
            let target = window(request.target, false, cx)?;
            let workspace = target.workspace.clone();
            target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| {
                        // The next tour's step is a move, held as `tour`'s first is.
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.close_tour(tour, false, window, cx)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            tour_outcome(&target, tour, cx)
        }
        Command::AddFindings { findings } => {
            let target = window(request.target, true, cx)?;
            let workspace = target.workspace.clone();
            let (in_front, findings) = target
                .handle
                .update(cx, |_, window, cx| {
                    let added =
                        workspace.update(cx, |ws, cx| ws.add_findings(findings, window, cx));
                    added.map(|added| (window.is_window_active(), added))
                })
                .map_err(|e| e.to_string())??;
            let id = target.workspace.read(cx).id;
            // Not raised: they need no answer, and may come one by one.
            let (title, text) = ("detente: findings from the agent", named(&findings));
            notify(in_front, id, Subject::Findings, title, &text, cx);
            Ok(Outcome::Findings {
                window: id,
                findings,
            })
        }
        Command::UpdateFinding {
            finding,
            severity,
            title,
            body,
            lines,
            fixed,
            note,
        } => {
            if note.is_some() && !fixed {
                return Err("note goes with status fixed".into());
            }
            let target = window(request.target, false, cx)?;
            let finding = target.workspace.update(cx, |ws, cx| {
                let updated = ws.update_finding(finding, severity, title, body, lines, cx)?;
                match fixed {
                    true => ws.mark_fixed(finding, note, cx),
                    false => Ok(updated),
                }
            })?;
            Ok(Outcome::Findings {
                window: target.workspace.read(cx).id,
                findings: vec![finding],
            })
        }
        Command::RemoveFindings { ids } => {
            let target = window(request.target, false, cx)?;
            target
                .workspace
                .update(cx, |ws, cx| ws.remove_findings(&ids, Owner::Agent, cx))?;
            let ws = target.workspace.read(cx);
            Ok(Outcome::Findings {
                window: ws.id,
                findings: ws.finding_states(cx),
            })
        }
        Command::Committed {
            repo,
            base,
            commit,
            subject,
        } => {
            let target = window(request.target, false, cx)?;
            target.workspace.update(cx, |ws, cx| {
                let did = Did::Committed {
                    base,
                    commit,
                    subject,
                };
                ws.record_commit(repo, did, Owner::Agent, cx);
                Ok(Outcome::Recorded { window: ws.id })
            })
        }
        Command::ListFindings => {
            let target = window(request.target, false, cx)?;
            let ws = target.workspace.read(cx);
            Ok(Outcome::Findings {
                window: ws.id,
                findings: ws.finding_states(cx),
            })
        }
        Command::GetAnswer { question } => {
            let target = window(request.target, false, cx)?;
            let answer = target.workspace.read(cx).answer(question)?;
            told(&target, AskedKind::Question, question, cx);
            Ok(Outcome::Answer { question, answer })
        }
        Command::CancelQuestion { question } => {
            let target = window(request.target, false, cx)?;
            let workspace = target.workspace.clone();
            let answer = target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| {
                        ws.cancel_question(question, by_agent, window, cx)
                    })
                })
                .map_err(|e| e.to_string())??;
            told(&target, AskedKind::Question, question, cx);
            Ok(Outcome::Answer { question, answer })
        }
        Command::GetSelection { view } => {
            let target = window(request.target, false, cx)?;
            let ws = target.workspace.read(cx);
            let selection = ws.selection(view, cx)?;
            Ok(Outcome::Selection {
                window: ws.id,
                selection,
            })
        }
        Command::Focus { view, pane } => {
            let target = window(request.target, false, cx)?;
            let workspace = target.workspace.clone();
            target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.focus_view(view, pane, window, cx)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            Ok(moved(&target, cx))
        }
        Command::Scroll { view, lines, path } => {
            let target = window(request.target, false, cx)?;
            take_in(&target, view, cx);
            let workspace = target.workspace.clone();
            target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.scroll(view, lines, path, window, cx)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            Ok(moved(&target, cx))
        }
        Command::ProposePatch { patch, title, .. } => {
            let Read::Patch(repo, patched) = read else {
                return Err("the patch was not read".into());
            };
            let target = window(request.target, true, cx)?;
            let workspace = target.workspace.clone();
            let text = first_line(title.as_deref().unwrap_or("a patch to accept or reject"));
            let ((proposal, view), in_front) = target
                .handle
                .update(cx, |_, window, cx| {
                    let in_front = window.is_window_active();
                    bring_forward(window, cx);
                    let proposed = workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.propose(repo, patch, title, *patched, window, cx)
                        })
                    });
                    proposed.map(|proposed| (proposed, in_front))
                })
                .map_err(|e| e.to_string())??;
            let id = target.workspace.read(cx).id;
            agent_asks(in_front, id, Subject::Patch(proposal), &text, cx);
            Ok(Outcome::Proposed {
                window: id,
                proposal,
                view,
            })
        }
        Command::GetProposal { proposal } => {
            let target = window(request.target, false, cx)?;
            let outcome = (target.workspace).update(cx, |ws, cx| ws.told_proposal(proposal, cx))?;
            told(&target, AskedKind::Patch, proposal, cx);
            Ok(outcome)
        }
        Command::CancelProposal { proposal } => {
            let target = window(request.target, false, cx)?;
            let workspace = target.workspace.clone();
            let outcome = target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.decide(proposal, ProposalStatus::Cancelled, window, cx)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            told(&target, AskedKind::Patch, proposal, cx);
            Ok(outcome)
        }
        Command::GetMessages => {
            let windows = message_windows(request.session.is_some(), request.target, cx)?;
            let mut messages: Vec<_> = (windows.iter())
                .flat_map(|w| w.workspace.update(cx, |ws, cx| ws.take_messages(cx)))
                .collect();
            for w in &windows {
                let overruled = crate::conflicts::take_overruled(&w.workspace, cx).into_iter();
                messages.extend(overruled.map(|note| detente_core::command::Message {
                    note,
                    selection: None,
                }));
            }
            // The focused window is not the agent's, so neither is what is asked there.
            let own = matches!(request.target, Target::Window(_));
            let first = windows[0].workspace.read(cx);
            Ok(Outcome::Messages {
                window: first.id,
                messages,
                asked: match own {
                    true => first.asked(),
                    false => Vec::new(),
                },
            })
        }
        Command::CountMessages => {
            let windows = message_windows(request.session.is_some(), request.target, cx)?;
            Ok(Outcome::MessageCount {
                window: windows[0].workspace.read(cx).id,
                count: (windows.iter())
                    .map(|w| w.workspace.read(cx))
                    .map(|ws| ws.messages.len() + crate::conflicts::overruled(ws, cx).len())
                    .sum(),
            })
        }
        Command::GetVisible => {
            let target = window(request.target, false, cx)?;
            Ok(visible(&target, cx))
        }
        Command::Close { view } => {
            let target = window(request.target, false, cx)?;
            let workspace = target.workspace.clone();
            target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| {
                        ws.moving(by_agent, window, cx, |ws, window, cx| {
                            ws.close(view, window, cx)
                        })
                    })
                })
                .map_err(|e| e.to_string())??;
            Ok(layout(&target, cx))
        }
        Command::DescribeSession { label, dir } => {
            let name = (request.session).ok_or("the window is no session's to describe")?;
            let target = window(request.target, false, cx)?;
            let workspace = target.workspace.clone();
            target
                .handle
                .update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| {
                        ws.describe_session(name, label, dir, window, cx)
                    })
                })
                .map_err(|e| e.to_string())?;
            let window = Some(target.workspace.read(cx).id);
            Ok(Outcome::Session { window })
        }
        Command::LeftWindow { dir, running } => {
            let name = request.session.unwrap_or_default();
            let running = Duration::from_millis(running);
            let left = session_windows(|held| held.left_to(&name, &dir, running), cx);
            let window = match &left[..] {
                [left] => Some(left.workspace.read(cx).id),
                _ => None,
            };
            Ok(Outcome::Session { window })
        }
        // The named session's windows (AGENT-10): the newest is its own.
        Command::SessionWindow { name } => Ok(Outcome::Session {
            window: session_windows(|held| held.is_named(&name), cx)
                .last()
                .map(|w| w.workspace.read(cx).id),
        }),
        Command::SessionsIn { dir } => {
            let there = |of: &Path| of.starts_with(&dir) || dir.starts_with(of);
            let named = |held: &AgentSession| {
                held.is_named(&held.name) && held.dir.as_deref().is_some_and(there)
            };
            let mut names: Vec<_> = (session_windows(named, cx).iter())
                .filter_map(|w| Some(w.workspace.read(cx).session.as_ref()?.name.clone()))
                .collect();
            names.sort();
            names.dedup();
            Ok(Outcome::Sessions { names })
        }
        Command::EndSession { name } => {
            let mut ended = None;
            for target in session_windows(|held| held.is_named(&name), cx) {
                let workspace = target.workspace.clone();
                let did = target.handle.update(cx, |_, window, cx| {
                    workspace.update(cx, |ws, cx| ws.end_named(&name, window, cx))
                });
                if did.is_ok_and(|did| did) {
                    ended = Some(target.workspace.read(cx).id);
                }
            }
            Ok(Outcome::Session { window: ended })
        }
    }
}

/// The names of the sessions holding the windows but `except`'s, ended ones too.
pub(crate) fn sessions(except: gpui::EntityId, cx: &App) -> Vec<String> {
    let windows = cx.try_global::<Instance>().map(|i| i.windows.as_slice());
    (windows.unwrap_or_default().iter())
        .filter(|w| w.workspace.entity_id() != except)
        .filter_map(|w| Some(w.workspace.read(cx).session.as_ref()?.name.clone()))
        .collect()
}

/// The labels of the sessions connected that hold the windows but `except`'s.
pub(crate) fn connected(except: gpui::EntityId, cx: &App) -> Vec<String> {
    let windows = cx.try_global::<Instance>().map(|i| i.windows.as_slice());
    (windows.unwrap_or_default().iter())
        .filter(|w| w.workspace.entity_id() != except)
        .filter_map(|w| w.workspace.read(cx).session.as_ref())
        .filter(|session| session.connected())
        .map(|session| session.label.clone())
        .collect()
}

/// The open windows of the sessions that are `held`, whether or not they ended, oldest first.
fn session_windows(held: impl Fn(&AgentSession) -> bool, cx: &App) -> Vec<WorkspaceWindow> {
    let alive = cx.windows();
    let Some(instance) = cx.try_global::<Instance>() else {
        return Vec::new();
    };
    instance
        .windows
        .iter()
        .filter(|w| alive.contains(&w.handle))
        .filter(|w| w.workspace.read(cx).session.as_ref().is_some_and(&held))
        .cloned()
        .collect()
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}

/// Notifies that the agent put `subject` in window `window`, which was `in_front` before it
/// was asked to come forward.
fn agent_asks(in_front: bool, window: u64, subject: Subject, text: &str, cx: &mut App) {
    notify(
        in_front,
        window,
        subject,
        "detente: the agent asks",
        text,
        cx,
    );
}

/// What a notification of `findings` says: the title of the first, and how many more there are.
fn named(findings: &[FindingState]) -> String {
    let first = findings.first().map_or("", |f| f.finding.title.as_str());
    match findings.len() {
        0 | 1 => first_line(first),
        n => format!("{} (and {} more)", first_line(first), n - 1),
    }
}

/// Brings `window` to the foreground and returns true, or, when the settings turn raising off,
/// asks for the user's attention and returns false.
fn bring_forward(window: &mut Window, cx: &App) -> bool {
    if crate::settings::settings(cx).raise {
        window.activate_window();
        true
    } else {
        window.request_attention();
        false
    }
}

/// The revision a diff to `rev` compares from: `base`, else the parent of `rev`, else `HEAD`,
/// or the empty tree where there is no such commit yet. Any other must name a commit, or with `...`
/// after it stands for the one it has in common with `rev`, or `HEAD`.
pub(crate) fn diff_base(
    repo: &Repo,
    base: Option<String>,
    rev: Option<&str>,
) -> Result<String, String> {
    let empty = repo.empty_tree();
    // Before the first commit, the work tree is compared with nothing.
    let unborn = rev.is_none() && !repo.has_commit("HEAD");
    let base = match base {
        Some(base) if base == "HEAD" && unborn => empty.clone(),
        // The last review snapshot (WORKSP-9), unless a revision has the name.
        Some(base) if base == "reviewed" && !repo.has_commit("reviewed") => repo
            .last_reviewed()
            .ok_or("the work tree was not marked reviewed")?,
        // Where the branch left it, as git reads `main...`.
        Some(base) if base.ends_with("...") => {
            let of = base.trim_end_matches('.');
            let to = rev.unwrap_or("HEAD");
            for rev in [of, to] {
                if !repo.has_commit(rev) {
                    return Err(format!("no revision {rev}"));
                }
            }
            (repo.merge_base(of, to))
                .map_err(|_| format!("{of} and {to} have no commit in common"))?
        }
        Some(base) => base,
        None => match rev {
            // A root commit is compared with nothing: the empty tree.
            Some(rev) if repo.has_commit(rev) && !repo.has_commit(&format!("{rev}^")) => {
                empty.clone()
            }
            Some(rev) => format!("{rev}^"),
            None if unborn => empty.clone(),
            None => "HEAD".into(),
        },
    };
    let base_checked = (base != empty).then_some(base.as_str());
    for rev in base_checked.into_iter().chain(rev) {
        if !repo.has_commit(rev) {
            return Err(format!("no revision {rev}"));
        }
    }
    Ok(base)
}

/// `place` with its repository's root, its path relative to it, and for a diff its base, which one
/// with a base is; refused when the file is not there (or, for a diff, did not change), or does
/// not have the lines.
fn check_place(mut place: Place) -> Result<Place, String> {
    let repo = Repo::discover(&place.repo).map_err(|e| e.to_string())?;
    place.path = within(&repo, &place.path)?;
    if let Some(problem) = place.problem() {
        return Err(problem.into());
    }
    let shown = place.path.display().to_string();
    if place.pull.is_some() {
        // The window checks it against the pull request it shows.
        place.diff = true;
    } else if place.diff || place.base.is_some() {
        place.diff = true;
        let given = place.base.take();
        let base = diff_base(&repo, given.clone(), place.rev.as_deref())?;
        let changed = repo
            .changed(&base, place.rev.as_deref(), Some(&place.path))
            .map_err(|e| e.to_string())?;
        if changed.is_empty() {
            let to = place.rev.as_deref().unwrap_or("the work tree");
            return Err(match given {
                Some(from) => format!("{shown} did not change from {from} to {to}"),
                None => format!(
                    "{shown} did not change from {base} to {to}: give base to compare from another \
                     revision, e.g. for a branch's changes"
                ),
            });
        }
        place.base = Some(base);
        if let Some(lines) = place.lines {
            check_new_lines(&repo, place.rev.as_deref(), &place.path, lines)?;
        }
    } else {
        let text = repo
            .read(place.rev.as_deref(), &place.path)
            .map_err(|e| e.to_string())?;
        if let Some(lines) = place.lines {
            lines.check(&text, &shown)?;
        }
    }
    place.repo = repo.root().to_path_buf();
    Ok(place)
}

/// Refuses `lines` unless they are in the new version of `path`, a file changed up to `rev`.
pub(crate) fn check_new_lines(
    repo: &Repo,
    rev: Option<&str>,
    path: &Path,
    lines: Lines,
) -> Result<(), String> {
    let shown = path.display();
    match repo.read(rev, path) {
        Ok(text) => lines.check(&text, &format!("the new version of {shown}")),
        // A picture, for one, has none.
        Err(_) if repo.size(rev, path).is_some() => Err(format!("{shown} is not text")),
        Err(_) => Err(format!("{shown} was deleted: leave out the lines")),
    }
}

/// Has the file view `view` shows take in what changed on disk, so that an agent's lines are of the
/// text shown.
fn take_in(target: &WorkspaceWindow, view: u64, cx: &mut App) {
    if let Some(code) = target.workspace.read(cx).view(view).cloned() {
        let _ = target.handle.update(cx, |_, window, cx| {
            code.update(cx, |code, cx| code.check_disk(window, cx));
        });
    }
}

/// Lists highlight `highlight`, just added to `lines` of view `view`, in the activity.
fn marked(
    ws: &mut Workspace,
    view: u64,
    highlight: u64,
    lines: Lines,
    style: Style,
    note: Option<String>,
    cx: &mut gpui::Context<Workspace>,
) -> Outcome {
    let listed = ws.listed_highlights(cx).into_iter();
    let path = listed.clone().find(|h| h.id == highlight).map(|h| h.path);
    let did = Did::Highlighted {
        highlight,
        lines,
        style,
        note,
    };
    ws.record(view, path.clone(), did, cx);
    Outcome::Highlighted {
        highlight,
        path: path.filter(|_| ws.diff(view).is_some()),
    }
}

/// Notes that the agent was given the result of `kind` `id`, unless it has none yet.
fn told(target: &WorkspaceWindow, kind: AskedKind, id: u64, cx: &mut App) {
    (target.workspace).update(cx, |ws, cx| ws.told_result(kind, id, cx));
}

fn tour_outcome(target: &WorkspaceWindow, tour: u64, cx: &mut App) -> Result<Outcome, String> {
    let (status, step, reactions) = target.workspace.read(cx).tour_state(tour, cx)?;
    told(target, AskedKind::Tour, tour, cx);
    Ok(Outcome::Tour {
        tour,
        status,
        step,
        reactions,
    })
}

fn layout(target: &WorkspaceWindow, cx: &App) -> Outcome {
    let ws = target.workspace.read(cx);
    Outcome::Layout {
        window: ws.id,
        layout: ws.layout(),
        views: ws.views(cx),
        focused: ws.focused,
        side: ws.side(),
        held: false,
    }
}

/// The layout after a `focus` or `scroll`, saying whether the move was held.
fn moved(target: &WorkspaceWindow, cx: &App) -> Outcome {
    let was = target.workspace.read(cx).held;
    match layout(target, cx) {
        Outcome::Layout {
            window,
            layout,
            views,
            focused,
            side,
            ..
        } => Outcome::Layout {
            window,
            layout,
            views,
            focused,
            side,
            held: was,
        },
        other => other,
    }
}

fn visible(target: &WorkspaceWindow, cx: &App) -> Outcome {
    let ws = target.workspace.read(cx);
    Outcome::Visible {
        window: ws.id,
        panes: ws.visible(cx),
    }
}

/// `path` relative to the root of `repo`: from the root when relative, else with the root
/// removed. `.` and `..` are resolved; a path that leaves the root is refused.
pub(crate) fn within(repo: &Repo, path: &Path) -> Result<PathBuf, String> {
    if path.is_relative() {
        use std::path::Component;
        let mut inside = PathBuf::new();
        for part in path.components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir if inside.pop() => {}
                Component::Normal(name) => inside.push(name),
                _ => {
                    return Err(format!(
                        "{} is not in {}",
                        path.display(),
                        repo.root().display()
                    ));
                }
            }
        }
        return Ok(inside);
    }
    // Canonical up to the deepest directory that exists: a file only at a revision may be in
    // directories the work tree does not have.
    let canonical = |p: &Path| {
        let mut rest = Vec::new();
        let mut at = p;
        loop {
            if let Ok(found) = std::fs::canonicalize(at) {
                return rest.iter().rev().fold(found, |path, name| path.join(name));
            }
            match (at.parent(), at.components().next_back()) {
                (Some(parent), Some(last)) => {
                    rest.push(last.as_os_str().to_owned());
                    at = parent;
                }
                _ => return p.to_path_buf(),
            }
        }
    };
    let root = canonical(repo.root());
    let full = match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => canonical(dir).join(name),
        _ => path.to_path_buf(),
    };
    let inside = full
        .strip_prefix(&root)
        .map_err(|_| format!("{} is not in {}", path.display(), root.display()))?;
    // `..` after a directory that does not exist is resolved as a relative path's is.
    within(repo, inside)
}

/// The window `target` names. A command that makes views (`create`) has its window opened
/// by [`run`] before it runs.
fn window(target: Target, create: bool, cx: &mut App) -> Result<WorkspaceWindow, String> {
    let alive = cx.windows();
    let instance = cx.default_global::<Instance>();
    instance.windows.retain(|w| alive.contains(&w.handle));
    let open = instance.windows.clone();
    match target {
        Target::New if create => Err("no window was opened for the command".into()),
        Target::New => Err("a new window has nothing to change".into()),
        Target::Window(id) => open
            .into_iter()
            .find(|w| w.workspace.read(cx).id == id)
            .ok_or_else(|| format!("no window {id}")),
        Target::Focused => {
            let last = cx.global::<Instance>().last_focused;
            let active = cx.active_window();
            let is = |handle: Option<AnyWindowHandle>| {
                move |w: &&WorkspaceWindow| Some(w.handle) == handle
            };
            let focused = (open.iter().find(is(active)))
                .or(open.iter().find(is(last)))
                .or(open.last())
                .cloned();
            match focused {
                Some(window) => Ok(window),
                None => Err("no window is open".into()),
            }
        }
    }
}

/// The window in front, or the one the user focused last.
pub(crate) fn front(cx: &mut App) -> Option<WorkspaceWindow> {
    window(Target::Focused, false, cx).ok()
}

/// Says `error` in the window in front, for what no window did.
pub(crate) fn tell_in_front(error: String, cx: &mut App) {
    // The window may be handling what failed right now.
    cx.defer(move |cx| match front(cx) {
        Some(front) => {
            (front.workspace).update(cx, |workspace, cx| workspace.tell_failed(error, cx))
        }
        None => log::error!("{error}"),
    });
}

/// Whether pull request `number` of `repository` is in front in the window the user is in.
pub(crate) fn looks_at(
    repository: &detente_core::github::Repository,
    number: u64,
    cx: &mut App,
) -> bool {
    let active = cx.active_window();
    let front = front(cx).filter(|front| active == Some(front.handle));
    front.is_some_and(|front| {
        let workspace = front.workspace.read(cx);
        let diff = workspace.active_view().and_then(|view| view.diff());
        let pull = diff.and_then(|diff| diff.read(cx).pull.as_ref());
        pull.is_some_and(|p| p.number == number && p.repository == *repository)
    })
}

/// The open windows' workspaces.
pub(crate) fn workspaces(cx: &App) -> Vec<Entity<Workspace>> {
    let windows = cx.try_global::<Instance>().map(|i| i.windows.iter());
    windows
        .into_iter()
        .flatten()
        .map(|w| w.workspace.clone())
        .collect()
}

/// Continues window ids from those of the app's last run, kept in `file`.
pub fn continue_window_ids(file: std::path::PathBuf, cx: &mut App) {
    let last = detente_core::recent::load_window(&file);
    let instance = cx.default_global::<Instance>();
    instance.next_window = instance.next_window.max(last);
    instance.ids = Some(file);
}

/// Has the first window say `warning`, of what went wrong before there was one.
pub fn say_first(warning: Option<String>, cx: &mut App) {
    cx.default_global::<Instance>().warning = warning;
}

/// Opens an empty workspace window.
pub async fn new_window(cx: &mut AsyncApp) -> Result<WorkspaceWindow, String> {
    let (id, opening) = cx.update(|cx| {
        let instance = cx.default_global::<Instance>();
        instance.next_window += 1;
        let id = instance.next_window;
        if let Some(file) = &instance.ids
            && let Err(error) = detente_core::recent::save_window(file, id)
        {
            log::warn!("{error}");
        }
        let opening = crate::open_window(
            "detente",
            cx,
            move |window, cx: &mut gpui::Context<Workspace>| {
                let mut workspace = Workspace::new(id);
                // The widths the panels were last dragged to.
                let (side, tree) = crate::layout::widths(cx);
                workspace.side_width = side.unwrap_or(workspace.side_width);
                workspace.tree.width = tree.unwrap_or(workspace.tree.width);
                // Hidden ones stay so; something waiting for the user still shows the side.
                (workspace.tree.hidden, workspace.side_hidden) = crate::layout::hidden(cx);
                if let Some(warning) = cx.default_global::<Instance>().warning.take() {
                    workspace.tell_failed(warning, cx);
                }
                workspace.tell_of_last_run(cx);
                Workspace::watch_unsent(cx);
                Workspace::watch_outbox(cx);
                cx.on_focus_lost(window, Workspace::take_lost_focus)
                    .detach();
                cx.observe_window_activation(window, |this: &mut Workspace, window, cx| {
                    if window.is_window_active() {
                        this.refresh_issues(cx);
                        let handle = window.window_handle();
                        cx.default_global::<Instance>().last_focused = Some(handle);
                        crate::lsp::check_disk(cx);
                    }
                })
                .detach();
                let this = cx.entity().downgrade();
                let (saving, leaving) = (this.clone(), this.clone());
                crate::guard::watch(
                    window,
                    cx,
                    move |window, cx| {
                        let _ = leaving.update(cx, |ws, cx| ws.write_settings(None, window, cx));
                    },
                    move |cx| this.read_with(cx, |ws, cx| ws.loss(cx)).unwrap_or_default(),
                    move |window, cx| {
                        saving
                            .update(cx, |ws, cx| ws.save_all(window, cx))
                            .unwrap_or(Ok(()))
                    },
                );
                workspace
            },
        );
        (id, opening)
    });
    let (handle, workspace) = match opening.await {
        Ok(opened) => opened,
        Err(error) => {
            // No window has the id: the next one takes it.
            cx.update(|cx| {
                let instance = cx.default_global::<Instance>();
                if instance.next_window == id {
                    instance.next_window -= 1;
                }
            });
            return Err(format!("could not open a window: {error:#}"));
        }
    };
    let window = WorkspaceWindow { handle, workspace };
    cx.update(|cx| {
        let closes = (cx.default_global::<Instance>().closes.is_none()).then(|| {
            cx.on_window_closed(|cx, closed| {
                let instance = cx.default_global::<Instance>();
                let shown = (instance.windows.iter())
                    .find(|w| w.handle.window_id() == closed)
                    .map(|w| w.workspace.clone());
                instance.windows.retain(|w| w.handle.window_id() != closed);
                if let Some(workspace) = shown {
                    workspace.read(cx).write_tabs_now(cx);
                }
                // The others say who reads their messages.
                cx.refresh_windows();
            })
        });
        let instance = cx.default_global::<Instance>();
        if closes.is_some() {
            instance.closes = closes;
        }
        instance.windows.push(window.clone());
    });
    Ok(window)
}

/// What a connection's thread hands to the app's.
#[cfg(unix)]
enum Message {
    Request(
        u64,
        Box<Request>,
        std::sync::mpsc::Sender<Result<Outcome, String>>,
    ),
    /// The other end of a connection went while a wait of its is held.
    Gone(u64),
    Closed(u64),
}

/// How often a thread that holds a wait looks whether its other end is still there.
#[cfg(unix)]
const LOOKS_EVERY: Duration = Duration::from_millis(250);

/// Whether other connections' requests run while `command` does: it waits for the user, a
/// language server, or GitHub. A connection sends its next request once it has its answer.
#[cfg(unix)]
fn runs_beside(command: &Command) -> bool {
    matches!(
        command,
        Command::Await { .. }
            | Command::Symbol { .. }
            | Command::Diagnostics { .. }
            | Command::Follow { .. }
    )
}

/// Answers the requests of `receive` with `run`, one at a time but for those that
/// [`runs_beside`] others.
#[cfg(unix)]
async fn answer_requests(
    receive: async_channel::Receiver<Message>,
    run: impl AsyncFn(u64, Request, &mut AsyncApp) -> Result<Outcome, String> + 'static,
    cx: &mut AsyncApp,
) {
    let run = std::rc::Rc::new(run);
    while let Ok(message) = receive.recv().await {
        match message {
            Message::Request(connection, request, reply) if runs_beside(&request.command) => {
                let run = run.clone();
                cx.spawn(async move |cx| {
                    let _ = reply.send(run(connection, *request, cx).await);
                })
                .detach();
            }
            Message::Request(connection, request, reply) => {
                let _ = reply.send(run(connection, *request, cx).await);
            }
            Message::Gone(connection) => cx.update(|cx| connection_gone(connection, cx)),
            Message::Closed(connection) => cx.update(|cx| connection_closed(connection, cx)),
        }
    }
}

/// Serves `server` until the app exits: requests from connection threads run on the app's
/// thread.
#[cfg(unix)]
pub fn serve(server: detente_core::ipc::Server, cx: &mut App) {
    use std::sync::mpsc::{self, RecvTimeoutError};

    let (send, receive) = async_channel::unbounded::<Message>();
    cx.spawn(async move |cx| {
        let run =
            async |connection, request, cx: &mut AsyncApp| run(Some(connection), request, cx).await;
        answer_requests(receive, run, cx).await;
    })
    .detach();
    std::thread::spawn(move || {
        let close = send.clone();
        let served = server.serve_connections(
            move |connection, request, peer| {
                let (reply, result) = mpsc::channel();
                let held = matches!(request.command, Command::Await { .. });
                let exiting = || "the app is exiting".to_string();
                send.send_blocking(Message::Request(connection, Box::new(request), reply))
                    .map_err(|_| exiting())?;
                while held && !peer.gone() {
                    match result.recv_timeout(LOOKS_EVERY) {
                        Ok(answer) => return answer,
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return Err(exiting()),
                    }
                }
                if held {
                    let _ = send.send_blocking(Message::Gone(connection));
                }
                // The wait ends before its connection counts as closed.
                result.recv().unwrap_or_else(|_| Err(exiting()))
            },
            move |connection| {
                let _ = close.send_blocking(Message::Closed(connection));
            },
        );
        if let Err(error) = served {
            log::error!("stopped serving {}: {error}", server.path().display());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[gpui::test]
    fn requests_are_answered_while_a_slow_one_runs(cx: &mut gpui::TestAppContext) {
        use std::sync::mpsc;
        let (send, receive) = async_channel::unbounded();
        let (finish, finished) = async_channel::bounded::<()>(1);
        // Only a ping is answered at once.
        let run = async move |_, request: Request, _: &mut AsyncApp| {
            if request.command != Command::Ping {
                let _ = finished.recv().await;
            }
            Ok(Outcome::Starting)
        };
        let answering =
            cx.update(|cx| cx.spawn(async move |cx| answer_requests(receive, run, cx).await));
        let ask = |command| {
            let (reply, answer) = mpsc::channel();
            let request = Request {
                id: 1,
                target: Target::Focused,
                session: None,
                named: false,
                command,
            };
            let asked = Message::Request(1, Box::new(request), reply);
            send.try_send(asked).unwrap();
            answer
        };

        let repo = std::path::PathBuf::from("/r");
        let slow = ask(Command::Diagnostics {
            repo: repo.clone(),
            path: None,
        });
        let link = "https://github.com/o/n/pull/1".to_owned();
        let link = ask(Command::Follow { repo, link });
        let quick = ask(Command::Ping);
        cx.run_until_parked();
        assert!(quick.try_recv().is_ok(), "it does not wait for the others");
        assert!(slow.try_recv().is_err() && link.try_recv().is_err());
        drop(finish);
        cx.run_until_parked();
        assert!(slow.try_recv().is_ok() && link.try_recv().is_ok());
        drop(answering);
    }

    #[test]
    fn paths_through_a_link_to_the_repository_are_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&real)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        std::fs::write(real.join("a.rs"), "a\n").unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let repo = Repo::discover(&link).unwrap();

        assert_eq!(within(&repo, &link.join("a.rs")), Ok("a.rs".into()));
        // In directories only a revision has.
        assert_eq!(
            within(&repo, &link.join("gone/deeper/b.rs")),
            Ok("gone/deeper/b.rs".into())
        );
        assert_eq!(within(&repo, &link.join("gone/../a.rs")), Ok("a.rs".into()));
        assert!(within(&repo, &link.join("gone/../../x.rs")).is_err());
        assert!(within(&repo, &dir.path().join("x.rs")).is_err());
    }
}
