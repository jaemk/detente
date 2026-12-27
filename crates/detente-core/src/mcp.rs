//! The agent API's MCP server (AGENT-1): JSON-RPC 2.0 over newline-delimited stdio, with each
//! tool a command (ARCH-6) sent to the app. One server is one agent session with its own window.

use std::collections::VecDeque;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::command::{self, Command, Layout, Lines, Outcome, Style, Target};
use crate::github::{self, Side};
use crate::job_log::JobLog;
use crate::settings::{LinksTo, Settings};

/// The protocol version answered when the client asks for none.
const PROTOCOL_VERSION: &str = "2025-06-18";

/// The MCP revisions this server speaks: a client asking for another gets [`PROTOCOL_VERSION`].
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// The resource of the user's selection (AGENT-9).
const SELECTION: &str = "detente://selection";

/// How long `step_operation` waits for its step to end before answering with it running.
const STEP_WAIT: Duration = Duration::from_secs(60);

/// Refuses what needs the session's window when it has none.
pub const NO_WINDOW: &str = "the session has no window; call open first (if it had one, the user \
                         closed it, and its findings, questions, and patches are gone)";

/// Refuses what was sent to the session's window after the user closed it.
const WINDOW_CLOSED: &str = "the user closed the session's window, and its findings, questions, \
                             and patches are gone with it; call open to show something again";

/// The lines of a job's log `get_check_log` returns when not told how many.
const LOG_LINES: usize = 200;

/// The places or diagnostics a tool lists when not told how many.
const LISTED: usize = 100;

/// The changed files `get_pull_request` lists unless asked for all.
const FILES: usize = 100;

/// Sends a command to the app: the outer error is the app being unreachable, the inner one the
/// app refusing the command.
pub type Call<'a> = dyn FnMut(Target, Command) -> io::Result<Result<Outcome, String>> + 'a;

/// Makes a GitHub client of the host named.
type Clients<'a> = dyn FnMut(&str) -> Result<github::Client, String> + 'a;

pub struct Server<'a> {
    call: Box<Call<'a>>,
    /// Sends the commands of a watched selection, when other than `call`: one that does not
    /// start an app that is not running, so a watch does not start it again after the user
    /// quit it.
    watch: Option<Box<Call<'a>>>,
    /// Where relative paths start.
    dir: PathBuf,
    /// The session's window, once its first `open` or `ask` made one.
    window: Option<u64>,
    /// How long one wait of a waiting call (`ask`, `await_answer`, ...) holds in the app
    /// ([`Command::Await`]) before the server looks for its cancellation.
    poll: Duration,
    /// Makes the GitHub client of a host, which `open_pr` reads pull requests with.
    github: Box<Clients<'a>>,
    /// What `set_label` titles the session's windows with, in place of the session's name.
    label: Option<String>,
    /// Since when it runs, when it takes back the window an earlier process of the session left.
    resumes: Option<Instant>,
    /// Whether the user closed a window of the session: it does not take back another's then.
    lost_window: bool,
    /// The file of recently viewed pull requests (REVIEW-1), when they are kept.
    recent: Option<PathBuf>,
    /// The selection last seen, while a client is subscribed to it (AGENT-9).
    watched: Option<Value>,
    /// How often `run` checks a watched selection for changes.
    watch_every: Duration,
    /// The program pending results say to wait with, asked each time as an upgrade may move it.
    exe: Box<dyn Fn() -> PathBuf + 'a>,
    /// What `run` reads, so a call that waits can see the messages meanwhile.
    incoming: Option<mpsc::Receiver<io::Result<Vec<u8>>>>,
    /// Messages read while a call waited, for `run` to answer next.
    backlog: VecDeque<String>,
    /// The id of the request being answered.
    current: Option<Value>,
}

impl<'a> Server<'a> {
    pub fn new(
        dir: PathBuf,
        call: impl FnMut(Target, Command) -> io::Result<Result<Outcome, String>> + 'a,
    ) -> Self {
        Server {
            call: Box::new(call),
            watch: None,
            dir,
            window: None,
            poll: Duration::from_secs(1),
            github: {
                // One connection for the session: each host's token is read once.
                let connection = github::Connection::new();
                Box::new(move |host| connection.client(host))
            },
            label: None,
            resumes: None,
            lost_window: false,
            recent: None,
            watched: None,
            watch_every: Duration::from_millis(500),
            exe: Box::new(|| "detente".into()),
            incoming: None,
            backlog: VecDeque::new(),
            current: None,
        }
    }

    /// Has pending results say to wait with the program `exe` gives, e.g. this one's path when
    /// it may not be on the agent's `PATH`.
    pub fn with_exe(mut self, exe: impl Fn() -> PathBuf + 'a) -> Self {
        self.exe = Box::new(exe);
        self
    }

    /// The `detente` command pending results say to wait with, as a shell takes it.
    fn shell_exe(&self) -> String {
        let exe = (self.exe)().display().to_string();
        let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
        match exe.chars().all(plain) {
            true => exe,
            false => format!("'{}'", exe.replace('\'', "'\\''")),
        }
    }

    /// The result of asking where question, tour, or patch (`kind`) `id` stands: `outcome`,
    /// and while it is pending `wait`, a shell command that waits for the user in its place, with
    /// how to run it when the agent is not told yet.
    fn standing(&mut self, kind: &str, id: u64, outcome: Outcome) -> Result<Value, String> {
        let pending = outcome.pending();
        let mut value = to_value(outcome)?;
        if let (true, Some(window)) = (pending, self.window) {
            let exe = self.shell_exe();
            value["wait"] = json!(format!("{exe} wait {kind} {id} --window {window}"));
            let told = self.send(Target::Window(window), Command::Advise);
            if matches!(told, Ok(Outcome::Advised { first: false })) {
                return Ok(value);
            }
            value["next"] = json!(format!(
                "Run `wait` as a background shell command (in Claude Code, Bash with \
                 run_in_background) and go on; you are told when it exits, with the user's \
                 result as JSON. If it was stopped and printed none, run it again: the {kind} is \
                 still open. Do not run it in the foreground, sleep, poll, or call \
                 await_{await_kind}: each stalls you until the user decides, and they cannot \
                 talk to you meanwhile. If they answer in the chat instead, call cancel_{kind}.",
                await_kind = match kind {
                    "question" => "answer",
                    other => other,
                },
            ));
        }
        Ok(value)
    }

    /// Starts with `window` as the session's window, e.g. the one a named session holds
    /// (AGENT-10).
    pub fn with_window(mut self, window: Option<u64>) -> Self {
        self.window = window;
        self
    }

    /// Takes back the window an earlier process of the session left (AGENT-1), when it needs one.
    pub fn resuming(mut self) -> Self {
        self.resumes = Some(Instant::now());
        self
    }

    /// Reads pull requests with the clients `make` returns instead of GitHub's API.
    pub fn with_github(
        mut self,
        make: impl FnMut(&str) -> Result<github::Client, String> + 'a,
    ) -> Self {
        self.github = Box::new(make);
        self
    }

    /// Keeps the pull requests `open_pr` shows in the file at `path`, for `list_pull_requests`.
    pub fn with_recent(mut self, path: Option<PathBuf>) -> Self {
        self.recent = path;
        self
    }

    /// Sends a watched selection's commands with `watch` instead of the server's call.
    pub fn with_watch(
        mut self,
        watch: impl FnMut(Target, Command) -> io::Result<Result<Outcome, String>> + 'a,
    ) -> Self {
        self.watch = Some(Box::new(watch));
        self
    }

    /// Answers each request line of `input` on `output` until `input` ends, and between them,
    /// while the selection is subscribed to, notifies its changes.
    pub fn run(&mut self, input: impl BufRead + Send, mut output: impl Write) -> io::Result<()> {
        let (lines, received) = mpsc::channel();
        self.incoming = Some(received);
        let done = std::thread::scope(|scope| {
            scope.spawn(move || {
                // Split on bytes: a line that is not UTF-8 is answered with an error, and
                // does not end the server.
                for line in input.split(b'\n') {
                    if lines.send(line).is_err() {
                        break;
                    }
                }
            });
            let mut checked = Instant::now();
            loop {
                let wait = self.watch_every.saturating_sub(checked.elapsed());
                let line = match self.backlog.pop_front() {
                    Some(line) => Ok(Some(line)),
                    None => {
                        let read = self
                            .incoming
                            .as_ref()
                            .map(|incoming| incoming.recv_timeout(wait));
                        match read {
                            Some(Ok(bytes)) => match String::from_utf8(bytes?) {
                                Ok(line) => Ok(Some(line)),
                                Err(_) => Err(error(Value::Null, -32700, "parse error: not UTF-8")),
                            },
                            Some(Err(mpsc::RecvTimeoutError::Timeout)) => Ok(None),
                            _ => return Ok(()),
                        }
                    }
                };
                let message = match line {
                    Ok(Some(line)) if !line.trim().is_empty() => self.handle(&line),
                    Ok(_) => None,
                    Err(reply) => Some(reply),
                };
                let changed = if checked.elapsed() >= self.watch_every {
                    checked = Instant::now();
                    self.changes()
                } else {
                    None
                };
                for message in message.into_iter().chain(changed) {
                    output.write_all(message.to_string().as_bytes())?;
                    output.write_all(b"\n")?;
                    output.flush()?;
                }
            }
        });
        self.incoming = None;
        done
    }

    /// Waits up to `wait`, reading what `run` is sent meanwhile: a `notifications/cancelled`
    /// for the request being answered ends the wait (`true`); any other message is kept for `run`
    /// to answer after.
    fn pause(&mut self, wait: Duration) -> bool {
        let Some(incoming) = &self.incoming else {
            std::thread::sleep(wait);
            return false;
        };
        let deadline = Instant::now() + wait;
        let mut cancelled = false;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let bytes = match incoming.recv_timeout(left) {
                Ok(Ok(bytes)) => bytes,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    // Input ended: the call still finishes its wait.
                    std::thread::sleep(left);
                    break;
                }
                _ => break,
            };
            let line = String::from_utf8_lossy(&bytes).into_owned();
            let message: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            if message.get("method").and_then(Value::as_str) == Some("notifications/cancelled")
                && self.current.is_some()
                && message["params"].get("requestId") == self.current.as_ref()
            {
                cancelled = true;
                break;
            }
            self.backlog.push_back(line);
        }
        cancelled
    }

    /// Checks a watched selection for changes every `every` in `run`.
    pub fn with_watch_every(mut self, every: Duration) -> Self {
        self.watch_every = every;
        self
    }

    /// The reply to one JSON-RPC message, or to each of a batch of them; `None` for
    /// notifications.
    pub fn handle(&mut self, line: &str) -> Option<Value> {
        let message: Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(e) => return Some(error(Value::Null, -32700, &format!("parse error: {e}"))),
        };
        match message {
            Value::Array(batch) if batch.is_empty() => Some(error(
                Value::Null,
                -32600,
                "invalid request: an empty batch",
            )),
            Value::Array(batch) => {
                let replies: Vec<Value> = (batch.into_iter())
                    .filter_map(|message| self.handle_message(message))
                    .collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            message => self.handle_message(message),
        }
    }

    /// The reply to the JSON-RPC message `message`; `None` for a notification.
    fn handle_message(&mut self, message: Value) -> Option<Value> {
        if !message.is_object() {
            return Some(error(Value::Null, -32600, "invalid request: not an object"));
        }
        let id = message.get("id").cloned()?;
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        self.current = Some(id.clone());
        let result = match method {
            "initialize" => Ok(initialize(&params, &settings())),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => Ok(self.call_tool(&params)),
            "resources/list" => Ok(json!({ "resources": [{
                "uri": SELECTION,
                "name": "selection",
                "title": "The selection in detente",
                "description": "What the user selected in this session's detente window (before the session opened one, the window the user focused last), as get_selection gives it: the view, file, lines, and text.",
                "mimeType": "application/json",
            }] })),
            "resources/read" => self.read_resource(&params),
            "resources/subscribe" => self.subscribe(&params, true),
            "resources/unsubscribe" => self.subscribe(&params, false),
            _ => Err((-32601, format!("unknown method {method}"))),
        };
        self.current = None;
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, text)) => error(id, code, &text),
        })
    }

    /// Subscribes to resource `params.uri`, or unsubscribes when not `on`. A subscription
    /// starts from the selection as it is, so only later changes are notified.
    fn subscribe(&mut self, params: &Value, on: bool) -> Result<Value, (i64, String)> {
        let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
        if uri != SELECTION {
            return Err((-32002, format!("no resource {uri}")));
        }
        self.watched = if on {
            Some(self.selection().unwrap_or(Value::Null))
        } else {
            None
        };
        Ok(json!({}))
    }

    /// The `notifications/resources/updated` message when the selection changed since it was
    /// last seen and a subscription watches it.
    pub fn changes(&mut self) -> Option<Value> {
        let seen = self.watched.as_ref()?.clone();
        // An unreachable app or a refusal reads as no selection.
        let now = self.watched_selection().unwrap_or(Value::Null);
        if now == seen {
            return None;
        }
        self.watched = Some(now);
        Some(json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/updated",
            "params": { "uri": SELECTION },
        }))
    }

    /// `get_selection`'s outcome in the session's window, else the one the user focused last.
    fn selection(&mut self) -> Result<Value, String> {
        let target = self.window.map_or(Target::Focused, Target::Window);
        let outcome = self.send(target, Command::GetSelection { view: None })?;
        serde_json::to_value(&outcome).map_err(|e| e.to_string())
    }

    /// [`Server::selection`] for a watch, sent with its own call when there is one.
    fn watched_selection(&mut self) -> Result<Value, String> {
        let Some(watch) = self.watch.as_mut() else {
            return self.selection();
        };
        let target = self.window.map_or(Target::Focused, Target::Window);
        let outcome = match watch(target, Command::GetSelection { view: None }) {
            Ok(result) => result?,
            Err(error) => return Err(error.to_string()),
        };
        serde_json::to_value(&outcome).map_err(|e| e.to_string())
    }

    /// The contents of resource `params.uri`; only `detente://selection` exists.
    fn read_resource(&mut self, params: &Value) -> Result<Value, (i64, String)> {
        let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
        if uri != SELECTION {
            return Err((-32002, format!("no resource {uri}")));
        }
        let outcome = self.selection().map_err(|e| (-32603, e))?;
        let text = serde_json::to_string(&outcome).map_err(|e| (-32603, e.to_string()))?;
        Ok(
            json!({ "contents": [{ "uri": SELECTION, "mimeType": "application/json", "text": text }] }),
        )
    }

    fn call_tool(&mut self, params: &Value) -> Value {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or(json!({}));
        match self.call(name, &args) {
            Ok(value) => json!({
                "content": [{ "type": "text", "text": value.to_string() }],
                "structuredContent": value,
                "isError": false,
            }),
            Err(text) => json!({
                "content": [{ "type": "text", "text": text }],
                "isError": true,
            }),
        }
    }

    /// Runs tool `name` with `args`, as `tools/call` does (and `detente agent`, AGENT-10): its
    /// result, or why it failed.
    pub fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let tools = tools();
        let Some(tool) = (tools.as_array().into_iter().flatten()).find(|t| t["name"] == name)
        else {
            return Err(format!("unknown tool {name}"));
        };
        let args = &match args {
            Value::Null => json!({}),
            args => given(name, "", &tool["inputSchema"], &own_names(name, args))?,
        };
        match name {
            "open" => self.open(args),
            "open_diff" => self.open_diff(args),
            "open_pr" => self.open_pr(args),
            "open_link" => self.open_link(args),
            "list_pull_requests" => self.list_pull_requests(args),
            "definition" => self.symbol(args, command::SymbolAsk::Definition),
            "references" => self.symbol(args, command::SymbolAsk::References),
            "hover" => self.symbol(args, command::SymbolAsk::Hover),
            "implementations" => self.symbol(args, command::SymbolAsk::Implementations),
            "type_definition" => self.symbol(args, command::SymbolAsk::TypeDefinition),
            "callers" => self.symbol(args, command::SymbolAsk::Callers),
            "diagnostics" => self.diagnostics(args),
            "list_issues" => self.list_issues(args),
            "get_issue" => self.get_issue(args),
            "get_checks" => self.get_checks(args),
            "get_check_log" => self.get_check_log(args),
            "get_pull_request" => self.get_pull_request(args),
            "highlight" => self.highlight(args),
            "annotate" => self.annotate(args),
            "clear" => self.clear(args),
            "get_layout" => self
                .own_window()
                .and_then(|t| self.send(t, Command::GetLayout))
                .and_then(to_value),
            "layout" => self.set_layout(args),
            "raise" => self
                .own_window()
                .and_then(|t| self.send(t, Command::Raise))
                .and_then(to_value),
            "get_selection" => int(args, "view")
                .and_then(|view| self.send_own_or_focused(Command::GetSelection { view }))
                .and_then(to_value),
            "set_label" => self.set_label(args),
            "ask" => self.ask(args),
            "draft_pull_request" => self.draft_pull_request(args),
            "await_answer" => self.await_answer(args),
            "cancel_question" => self.cancel_question(args),
            "tour" => self.tour(args),
            "tour_findings" => self.tour_findings(args),
            "review_findings" => self
                .own_window()
                .and_then(|t| self.send(t, Command::ReviewFindings))
                .and_then(to_value),
            "mark_reviewed" => string(args, "repo").and_then(|repo| {
                let dir = match repo {
                    Some(repo) => self.dir.join(repo),
                    None => self.dir.clone(),
                };
                let repo = crate::git::Repo::discover(&dir).map_err(|e| e.to_string())?;
                let repo = repo.root().to_path_buf();
                to_value(self.send(Target::Focused, Command::MarkReviewed { repo })?)
            }),
            "get_status" => self.work_status(args),
            "stage" => self.stage(args),
            "commit" => self.commit(args),
            "add_review_comments" => self.add_review_comments(args),
            "get_review" => int(args, "pull").and_then(|pull| {
                let target = self.own_window()?;
                to_value(self.send(target, Command::GetReview { pull })?)
            }),
            "remove_review_comment" => self.remove_review_comment(args),
            "submit_review" => self.submit_review(args),
            "get_threads" => self.get_threads(args),
            "get_conflicts" => self.repo_dir(args).and_then(|repo| {
                let settled = flag(args, "settled")?;
                let outcome = self.send_making_window(Command::GetConflicts { repo })?;
                conflicts(outcome, settled)
            }),
            "resolve_conflict" => self.resolve_conflict(args),
            "mark_resolved" => self.repo_dir(args).and_then(|repo| {
                let path = string(args, "path")?.ok_or("mark_resolved needs a path")?;
                let mark = Command::MarkResolved {
                    path: repo.join(path),
                    repo,
                };
                to_value(self.send_making_window(mark)?)
            }),
            "step_operation" => self.repo_dir(args).and_then(|repo| {
                let step = match args.get("step") {
                    None | Some(Value::Null) => return Err("step_operation needs a step".into()),
                    Some(value) => serde_json::from_value(value.clone())
                        .map_err(|_| "step must be continue, skip, or abort")?,
                };
                let step = Command::StepOperation {
                    repo: repo.clone(),
                    step,
                };
                let started = self.send_making_window(step)?;
                if !started.pending() {
                    return conflicts(started, false);
                }
                // The step runs in the background: answered once it ends.
                let check = Command::GetConflicts { repo };
                let target = self.window.map_or(Target::New, Target::Window);
                conflicts(self.settle(target, check, STEP_WAIT)?, false)
            }),
            "reply_to_thread" => self.reply_to_thread(args),
            "resolve_thread" => self.resolve_thread(args),
            "await_tour" => self.await_tour(args),
            "cancel_tour" => self.cancel_tour(args),
            "add_findings" => self.add_findings(args),
            "update_finding" => self.update_finding(args),
            "remove_findings" => self.remove_findings(args),
            "list_findings" => self
                .own_window()
                .and_then(|t| self.send(t, Command::ListFindings))
                .and_then(to_value),
            "list_highlights" => self
                .own_window()
                .and_then(|t| self.send(t, Command::ListHighlights))
                .and_then(to_value),
            "close" => int(args, "view")
                .and_then(|view| view.ok_or_else(|| "close needs a view".to_string()))
                .and_then(|view| {
                    let target = self.own_window()?;
                    self.send(target, Command::Close { view })
                })
                .and_then(arranged),
            "focus" => int(args, "view")
                .and_then(|view| Ok((view, int(args, "pane")?)))
                .and_then(|(view, pane)| {
                    if view.is_none() && pane.is_none() {
                        return Err("focus needs a view or a pane".to_string());
                    }
                    let target = self.own_window()?;
                    self.send(target, Command::Focus { view, pane })
                })
                .and_then(arranged),
            "scroll" => int(args, "view")
                .and_then(|view| view.ok_or_else(|| "scroll needs a view".to_string()))
                .and_then(|view| {
                    let lines = lines(args)?;
                    let path = string(args, "path")?.map(|path| self.dir.join(path));
                    if lines.is_none() && path.is_none() {
                        return Err("scroll needs start_line or a path".to_string());
                    }
                    let target = self.own_window()?;
                    self.send(target, Command::Scroll { view, lines, path })
                })
                .and_then(arranged),
            "propose_patch" => self.propose_patch(args),
            "await_patch" => self.await_patch(args),
            "cancel_patch" => self.cancel_patch(args),
            "get_messages" => {
                self.take_back();
                self.send_own_or_focused(Command::GetMessages)
                    .and_then(messages)
            }
            "get_visible" => self
                .own_window()
                .and_then(|t| self.send(t, Command::GetVisible))
                .and_then(to_value),
            _ => Err(format!("unknown tool {name}")),
        }
    }

    fn send(&mut self, target: Target, command: Command) -> Result<Outcome, String> {
        let result = match (self.call)(target, command) {
            Ok(result) => result,
            Err(e) => Err(format!("could not reach the detente app: {e}")),
        };
        // The user closed the session's window: it is forgotten, and the next open makes one.
        match (target, self.window) {
            (Target::Window(id), Some(own)) if id == own => match result {
                Err(e) if e == format!("no window {id}") => {
                    self.window = None;
                    self.lost_window = true;
                    Err(WINDOW_CLOSED.into())
                }
                other => other,
            },
            _ => result,
        }
    }

    /// Sends `command` to the session's window, or before it has one (or once it was closed)
    /// to the window the user focused last.
    fn send_own_or_focused(&mut self, command: Command) -> Result<Outcome, String> {
        if let Some(id) = self.window {
            match self.send(Target::Window(id), command.clone()) {
                Err(_) if self.window.is_none() => {}
                other => return other,
            }
        }
        self.send(Target::Focused, command)
    }

    /// Labels the session's window, and those it makes after.
    fn set_label(&mut self, args: &Value) -> Result<Value, String> {
        let label = string(args, "label")?
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .ok_or("set_label needs a label")?;
        self.label = Some(label.clone());
        if let Some(id) = self.window {
            match self.describe(id) {
                Err(_) if self.window.is_none() => {}
                other => {
                    other?;
                }
            }
        }
        Ok(json!({ "label": label, "window": self.window }))
    }

    /// Gives the session's window `window` its label and directory.
    fn describe(&mut self, window: u64) -> Result<Outcome, String> {
        let describe = Command::DescribeSession {
            label: self.label.clone(),
            dir: self.dir.clone(),
        };
        self.send(Target::Window(window), describe)
    }

    /// The session's window, one an earlier process of it left, or an error when nothing has
    /// been opened.
    fn own_window(&mut self) -> Result<Target, String> {
        self.take_back();
        self.window
            .map(Target::Window)
            .ok_or_else(|| NO_WINDOW.into())
    }

    /// Makes the window an earlier process of the session left this one's, when it has none.
    /// Does not start an app that is not running: that has no windows.
    fn take_back(&mut self) {
        if self.window.is_some() || self.lost_window {
            return;
        }
        let Some(since) = self.resumes else {
            return;
        };
        let left = Command::LeftWindow {
            dir: self.dir.clone(),
            running: since.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
        };
        let call = self.watch.as_mut().unwrap_or(&mut self.call);
        if let Ok(Ok(Outcome::Session { window })) = call(Target::Focused, left)
            && let Some(id) = window
        {
            self.window = window;
            let _ = self.describe(id);
        }
    }

    fn open(&mut self, args: &Value) -> Result<Value, String> {
        let path = string(args, "path")?.ok_or("open needs a path")?;
        let rev = string(args, "rev")?;
        let note = note(args)?;
        let lines = lines(args)?;
        let dir = match string(args, "repo")? {
            Some(repo) => self.dir.join(repo),
            None => self.dir.clone(),
        };
        let mut open = command::open_command(&dir, &path, rev, lines)?;
        let mut at = None;
        if let Command::Open { pane, lines, .. } = &mut open {
            *pane = int(args, "pane")?;
            at = *lines;
        }
        self.open_noted(open, None, at, note)
    }

    /// Sends `open`, which shows `lines`, and puts `note` on them; for a diff, those of `path`.
    fn open_noted(
        &mut self,
        open: Command,
        path: Option<PathBuf>,
        lines: Option<Lines>,
        note: Option<String>,
    ) -> Result<Value, String> {
        let noted = match (note, lines) {
            (Some(note), Some(lines)) => Some((note, lines)),
            (Some(_), None) => return Err("note needs start_line".into()),
            (None, _) => None,
        };
        let opened = self.send_making_window(open)?;
        let (window, view) = match &opened {
            Outcome::Opened { window, view, .. } => (*window, *view),
            other => return Err(format!("unexpected answer {other:?}")),
        };
        let mut value = to_value(opened)?;
        if let Some((note, lines)) = noted {
            let annotate = Command::Annotate {
                view,
                path,
                lines,
                note,
                style: None,
            };
            if let Outcome::Highlighted { highlight, .. } =
                self.send(Target::Window(window), annotate)?
            {
                value["note"] = json!(highlight);
            }
        }
        Ok(value)
    }

    fn open_diff(&mut self, args: &Value) -> Result<Value, String> {
        let dir = match string(args, "repo")? {
            Some(repo) => self.dir.join(repo),
            None => self.dir.clone(),
        };
        let note = note(args)?;
        let given = lines(args)?;
        let (repo, path, lines) = match string(args, "path")? {
            Some(path) => match command::open_command(&dir, &path, None, given)? {
                Command::Open {
                    repo, path, lines, ..
                } => (repo, Some(path), lines),
                _ => return Err(format!("{path}: not a location")),
            },
            None if given.is_some() => return Err("start_line needs path, a changed file".into()),
            None => {
                let repo = crate::git::Repo::discover(&dir).map_err(|e| e.to_string())?;
                (repo.root().to_path_buf(), None, None)
            }
        };
        let diff = Command::OpenDiff {
            repo,
            path: path.clone(),
            base: string(args, "base")?,
            rev: string(args, "rev")?,
            lines,
            pane: int(args, "pane")?,
        };
        self.open_noted(diff, path, lines, note)
    }

    fn open_pr(&mut self, args: &Value) -> Result<Value, String> {
        let pull = match args.get("pull") {
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::String(s)) => s.clone(),
            _ => return Err("open_pr needs a pull request number or URL".into()),
        };
        let dir = match string(args, "repo")? {
            Some(repo) => self.dir.join(repo),
            None => self.dir.clone(),
        };
        let mut client = (self.github)(&github::pull_host(&dir, &pull)?)?;
        let loaded = github::load(&dir, &pull, &mut client)?;
        if let Some(recent) = &self.recent {
            // Best effort: the pull request still opens when the file cannot be written.
            let _ = crate::recent::record(recent, &loaded.pull);
        }
        let open = Command::OpenPr {
            repo: loaded.repo.root().to_path_buf(),
            pull: Box::new(loaded.pull),
            base: loaded.base,
            pane: int(args, "pane")?,
        };
        let outcome = self.send_making_window(open)?;
        to_value(outcome)
    }

    fn open_link(&mut self, args: &Value) -> Result<Value, String> {
        let link = string(args, "url")?.ok_or("open_link needs a url")?;
        // A pull request opens read, as open_pr opens it.
        if let Some(crate::links::Link::Pull { .. }) = crate::links::parse(&link)
            && github::parse_pull(&link).is_some()
        {
            let mut args = args.clone();
            args["pull"] = json!(link);
            return self.open_pr(&args);
        }
        if crate::links::parse(&link).is_none() {
            return Err(format!("detente does not show {link}"));
        }
        let repo = self.repo_dir(args)?;
        to_value(self.send_making_window(Command::Follow { repo, link })?)
    }

    /// The repository and work tree file `args`' `path` names, from `repo` or the server's
    /// directory.
    fn file_of(&self, args: &Value, tool: &str) -> Result<(PathBuf, PathBuf), String> {
        let path = string(args, "path")?.ok_or(format!("{tool} needs a path"))?;
        match command::open_command(&self.repo_dir(args)?, &path, None, None)? {
            Command::Open { repo, path, .. } => Ok((repo, path)),
            _ => Err(format!("{path}: not a file")),
        }
    }

    fn symbol(&mut self, args: &Value, ask: command::SymbolAsk) -> Result<Value, String> {
        let tool = match ask {
            command::SymbolAsk::Definition => "definition",
            command::SymbolAsk::References => "references",
            command::SymbolAsk::Hover => "hover",
            command::SymbolAsk::Implementations => "implementations",
            command::SymbolAsk::TypeDefinition => "type_definition",
            command::SymbolAsk::Callers => "callers",
        };
        let (repo, path) = self.file_of(args, tool)?;
        let line = int(args, "line")?.ok_or(format!("{tool} needs a line"))?;
        let column = int(args, "column")?.ok_or(format!("{tool} needs a column"))?;
        let limit = limit(args)?;
        let symbol = Command::Symbol {
            repo,
            path,
            line: usize::try_from(line).map_err(|e| e.to_string())?,
            column: usize::try_from(column).map_err(|e| e.to_string())?,
            ask,
        };
        let mut outcome = self.send(Target::Focused, symbol)?;
        let left_out = match &mut outcome {
            Outcome::Places { places, .. } => cut(places, limit),
            _ => 0,
        };
        shortened(outcome, left_out)
    }

    fn diagnostics(&mut self, args: &Value) -> Result<Value, String> {
        let (repo, path) = match args.get("path") {
            None | Some(Value::Null) => (self.repo_dir(args)?, None),
            Some(_) => {
                let (repo, path) = self.file_of(args, "diagnostics")?;
                (repo, Some(path))
            }
        };
        let limit = limit(args)?;
        let mut outcome = self.send(Target::Focused, Command::Diagnostics { repo, path })?;
        let left_out = match &mut outcome {
            Outcome::Diagnostics { diagnostics, .. } => {
                let least = ["error", "warning", "info"];
                diagnostics
                    .sort_by_key(|d| least.iter().position(|s| *s == d.severity).unwrap_or(3));
                cut(diagnostics, limit)
            }
            _ => 0,
        };
        shortened(outcome, left_out)
    }

    fn list_issues(&mut self, args: &Value) -> Result<Value, String> {
        self.search(args, github::Kind::Issues, "issues")
    }

    /// The issues or pull requests of the repository that match `args`' `query` and `state`,
    /// `limit` of them after `after`, named `key`.
    fn search(&mut self, args: &Value, kind: github::Kind, key: &str) -> Result<Value, String> {
        let dir = self.repo_dir(args)?;
        let open = match string(args, "state")?.as_deref() {
            None | Some("open") => github::Open::Open,
            Some("closed") => github::Open::Closed,
            Some("all") => github::Open::All,
            Some(other) => return Err(format!("state must be open, closed, or all, not {other}")),
        };
        let limit = match int(args, "limit")? {
            Some(limit) => usize::try_from(limit.clamp(1, 100)).unwrap_or(100),
            None => 50,
        };
        let page = github::Page {
            limit,
            after: string(args, "after")?,
        };
        let text = string(args, "query")?.unwrap_or_default();
        let mut client = (self.github)(&github::repo_host(&dir)?)?;
        let found = github::search(&dir, kind, open, &text, page, &mut client)?;
        Ok(json!({
            key: found.items,
            "total": found.total,
            "next": found.next,
        }))
    }

    fn get_issue(&mut self, args: &Value) -> Result<Value, String> {
        let dir = self.repo_dir(args)?;
        let number = int(args, "number")?.ok_or("get_issue needs a number")?;
        let mut client = (self.github)(&github::repo_host(&dir)?)?;
        let issue = github::issue(&dir, number, &mut client)?;
        // A line each: most are of labels and mentions, which take no more to say.
        let events: Vec<String> = github::rows(&issue.events)
            .map(|row| format!("{} {}", row[0].at, github::row_summary(row, false)))
            .collect();
        let mut issue = serde_json::to_value(issue).map_err(|e| e.to_string())?;
        // Node ids are for writes, which no tool makes.
        if let Some(fields) = issue.as_object_mut() {
            fields.remove("id");
            fields.remove("label_ids");
            fields.insert("events".into(), json!(events));
        }
        Ok(issue)
    }

    fn get_checks(&mut self, args: &Value) -> Result<Value, String> {
        let dir = self.repo_dir(args)?;
        let pull = match args.get("pull") {
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::String(s)) => s.clone(),
            _ => return Err("get_checks needs a pull request number or URL".into()),
        };
        let mut client = (self.github)(&github::pull_host(&dir, &pull)?)?;
        let pull = github::read_pull(&dir, &pull, &mut client)?.pull;
        Ok(json!({
            "number": pull.number,
            "head": pull.head_oid,
            "state": pull.checks_state,
            "checks": pull.checks,
            "checks_unread": pull.checks_unread,
            "merge_state": pull.merge_state,
            "missing": pull.missing(),
        }))
    }

    fn get_check_log(&mut self, args: &Value) -> Result<Value, String> {
        let dir = self.repo_dir(args)?;
        let pull = match args.get("pull") {
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::String(s)) => s.clone(),
            _ => return Err("get_check_log needs a pull request number or URL".into()),
        };
        let name = string(args, "check")?.ok_or("get_check_log needs a check's name")?;
        let lines = match int(args, "lines")? {
            None => LOG_LINES,
            Some(0) => return Err("lines must be at least 1".into()),
            Some(lines) => usize::try_from(lines).map_err(|e| e.to_string())?,
        };
        let mut client = (self.github)(&github::pull_host(&dir, &pull)?)?;
        let pull = github::read_pull(&dir, &pull, &mut client)?.pull;
        // By a name several have, the failed one is the one asked about.
        let named = || (pull.checks.iter()).filter(|c| c.shown() == name || c.name == name);
        let check = (named().find(|c| c.state == "failure"))
            .or_else(|| named().next())
            .ok_or_else(|| format!("{name}: no such check on pull request #{}", pull.number))?;
        let job = check.job.ok_or_else(|| {
            format!("{name}: not a GitHub Actions job, so it has no log to read (see its url)")
        })?;
        let log = JobLog::new(&client.check_log(&pull.repository, job)?);
        Ok(json!({
            "name": check.shown(),
            "state": check.state,
            "url": check.url,
            "total_lines": log.text.lines().count(),
            "first_error_line": log.first_error.map(|at| at + 1),
            "log": log_excerpt(&log, lines),
        }))
    }

    fn get_pull_request(&mut self, args: &Value) -> Result<Value, String> {
        let dir = self.repo_dir(args)?;
        let pull = match (int(args, "number")?, string(args, "url")?) {
            (Some(number), None) => number.to_string(),
            (None, Some(url)) => url,
            _ => return Err("get_pull_request needs one of number and url".into()),
        };
        let include = args.get("include").and_then(Value::as_array);
        let include: Vec<&str> = (include.into_iter().flatten())
            .map(|part| part.as_str().unwrap_or_default())
            .collect();
        let parts = ["conversation", "files", "resolved_threads"];
        if let Some(other) = include.iter().find(|part| !parts.contains(part)) {
            return Err(format!("include takes {}, not {other}", parts.join(", ")));
        }
        let mut client = (self.github)(&github::pull_host(&dir, &pull)?)?;
        let mut pull = github::read_pull(&dir, &pull, &mut client)?.pull;
        // What it is stacked with is beside the rest: it is given without when that fails.
        let stack = client.stack(&pull).unwrap_or_default();
        let place = stack.place.map(|place| place.stack);
        let around = |of: &[github::Stacked]| -> Vec<Value> {
            of.iter()
                .map(|p| {
                    json!({ "number": p.number, "title": p.title, "state": p.state,
                        "draft": p.draft, "base": p.base_ref, "head": p.head_ref,
                        "checks_state": p.checks_state, "merge_state": p.merge_state })
                })
                .collect()
        };
        let stack = (!stack.is_empty()).then(|| {
            json!({ "number": place, "below": around(&stack.below),
                "above": around(&stack.above) })
        });
        // Without the node ids and marks only the window uses.
        let reviewers: Vec<Value> = (pull.reviewers.iter())
            .map(|r| json!({ "name": r.name, "state": r.state, "blocks": r.against() }))
            .collect();
        let mut left_out = serde_json::Map::new();
        let mut leave = |part: &str, count: usize| {
            if count > 0 {
                left_out.insert(part.into(), json!(count));
            }
        };
        if !include.contains(&"files") {
            leave("files", cut(&mut pull.files, FILES));
        }
        if !include.contains(&"resolved_threads") {
            leave("resolved_threads", unresolved(&mut pull.threads));
        }
        if !include.contains(&"conversation") {
            leave("conversation", cut(&mut pull.timeline, 0));
        }
        let labels: Vec<&str> = pull.labels.iter().map(|l| l.name.as_str()).collect();
        let files: Vec<Value> = (pull.files.iter())
            .map(|f| json!({ "path": f.path, "additions": f.additions, "deletions": f.deletions }))
            .collect();
        let mut read = json!({
            "number": pull.number,
            "url": pull.url,
            "title": pull.title,
            "body": pull.body,
            "author": pull.author,
            "state": pull.state,
            "draft": pull.draft,
            "base": { "ref": pull.base_ref, "oid": pull.base_oid },
            "head": {
                "ref": pull.head_ref,
                "oid": pull.head_oid,
                "repository": pull.head_repository,
            },
            "merge_state": pull.merge_state,
            "missing": pull.missing(),
            "stack": stack,
            "reviewers": reviewers,
            "labels": labels,
            "checks_state": pull.checks_state,
            "checks": pull.checks,
            "checks_unread": pull.checks_unread,
            "files": files,
            "threads": pull.threads,
        });
        if include.contains(&"conversation") {
            read["conversation"] = json!(pull.timeline);
        }
        if !left_out.is_empty() {
            read["left_out"] = Value::Object(left_out);
        }
        Ok(read)
    }

    fn list_pull_requests(&mut self, args: &Value) -> Result<Value, String> {
        let given = |name: &str| args.get(name).is_some_and(|v| !v.is_null());
        if given("query") || given("state") {
            return self.search(args, github::Kind::Pulls, "pull_requests");
        }
        if given("limit") || given("after") {
            return Err("limit and after page a search: give query or state too".into());
        }
        let dir = self.repo_dir(args)?;
        let mut client = (self.github)(&github::repo_host(&dir)?)?;
        let (repository, lists) = github::list(&dir, &mut client)?;
        let recent = match &self.recent {
            Some(recent) => client.viewed(&repository, crate::recent::of(recent, &repository)),
            None => Vec::new(),
        };
        Ok(json!({
            "repository": repository.to_string(),
            "review_requested": lists.review_requested,
            "mine": lists.mine,
            "recent": recent,
        }))
    }

    /// Sends `command` to the session's window, making one when there is none or the user
    /// closed it (AGENT-1), and remembers the window it ran in.
    fn send_making_window(&mut self, command: Command) -> Result<Outcome, String> {
        self.take_back();
        let outcome = match self.window {
            Some(id) => match self.send(Target::Window(id), command.clone()) {
                Err(_) if self.window.is_none() => self.send(Target::New, command),
                other => other,
            },
            None => self.send(Target::New, command),
        }?;
        if let Some(window) = outcome.window()
            && self.window != Some(window)
        {
            self.window = Some(window);
            // What was asked for is done whether or not the window takes this.
            let _ = self.describe(window);
        }
        Ok(outcome)
    }

    fn draft_pull_request(&mut self, args: &Value) -> Result<Value, String> {
        let title = string(args, "title")?.ok_or("draft_pull_request needs a title")?;
        if title.trim().is_empty() {
            return Err("draft_pull_request needs a title".into());
        }
        let repo = match string(args, "repo")? {
            Some(repo) => self.dir.join(repo),
            None => self.dir.clone(),
        };
        let command = Command::DraftPull {
            repo,
            title,
            body: string(args, "body")?.unwrap_or_default(),
            base: string(args, "base")?,
            draft: flag(args, "draft")?,
        };
        self.send_making_window(command).and_then(to_value)
    }

    fn ask(&mut self, args: &Value) -> Result<Value, String> {
        let text = string(args, "question")?.ok_or("ask needs a question")?;
        let options = items(args, "options", |option| {
            let label = string(option, "label")?.ok_or("needs a label")?;
            let anchor = match option.get("path") {
                Some(_) => Some(self.place(option)?),
                None if option.get("start_line").is_some() && option.get("patch").is_none() => {
                    return Err("start_line needs a path".into());
                }
                None => None,
            };
            let patch = match string(option, "patch")? {
                Some(_) if anchor.is_some() => {
                    return Err("takes a path or a patch, not both".into());
                }
                Some(patch) => {
                    let dir = match string(option, "repo")? {
                        Some(repo) => self.dir.join(repo),
                        None => self.dir.clone(),
                    };
                    let repo = crate::git::Repo::discover(&dir).map_err(|e| e.to_string())?;
                    Some(command::PatchAnchor {
                        repo: repo.root().to_path_buf(),
                        patch,
                    })
                }
                None => None,
            };
            Ok(command::Choice {
                label,
                anchor,
                patch,
            })
        })?;
        let question = command::Question {
            text,
            options,
            multiple: flag(args, "multiple")?,
            free_text: flag(args, "free_text")?,
        };
        if let Some(problem) = question.problem() {
            return Err(problem.into());
        }
        let timeout = timeout(args, 0)?;
        let Outcome::Asked { question, .. } = self.send_making_window(Command::Ask { question })?
        else {
            return Err("the app did not ask the question".into());
        };
        let outcome = self.wait(question, timeout)?;
        self.standing("question", question, outcome)
    }

    fn tour(&mut self, args: &Value) -> Result<Value, String> {
        let steps = items(args, "steps", |step| {
            Ok(command::Step {
                note: string(step, "note")?.ok_or("needs a note")?,
                place: self.place(step)?,
                highlights: marks(step)?,
            })
        })?;
        if steps.is_empty() {
            return Err("a tour needs steps".into());
        }
        let timeout = timeout(args, 0)?;
        let Outcome::TourStarted { tour, .. } = self.send_making_window(Command::Tour { steps })?
        else {
            return Err("the app did not start the tour".into());
        };
        let outcome = self.poll_until_settled(Command::GetTour { tour }, timeout)?;
        self.standing("tour", tour, outcome)
    }

    fn tour_findings(&mut self, args: &Value) -> Result<Value, String> {
        let timeout = timeout(args, 0)?;
        let target = self.own_window()?;
        let Outcome::TourStarted { tour, .. } = self.send(target, Command::TourFindings)? else {
            return Err("the app did not start the tour".into());
        };
        let outcome = self.poll_until_settled(Command::GetTour { tour }, timeout)?;
        self.standing("tour", tour, outcome)
    }

    /// The place `args` names with `path`, `repo`, `rev`, lines, `diff`, and `base`.
    fn place(&self, args: &Value) -> Result<command::Place, String> {
        let path = string(args, "path")?.ok_or("needs a path")?;
        let dir = match string(args, "repo")? {
            Some(repo) => self.dir.join(repo),
            None => self.dir.clone(),
        };
        let rev = string(args, "rev")?;
        let Command::Open {
            repo,
            path,
            rev,
            lines,
            ..
        } = command::open_command(&dir, &path, rev, lines(args)?)?
        else {
            return Err("not a location".into());
        };
        Ok(command::Place {
            repo,
            path,
            rev,
            lines,
            diff: flag(args, "diff")?,
            base: string(args, "base")?,
            pull: match args.get("pull") {
                None | Some(Value::Null) => None,
                Some(number) => Some(number.as_u64().ok_or("pull is a number")?),
            },
        })
    }

    fn add_findings(&mut self, args: &Value) -> Result<Value, String> {
        let findings = items(args, "findings", |item| {
            Ok(command::Finding {
                severity: severity(item)?.unwrap_or_default(),
                title: string(item, "title")?.ok_or("needs a title")?,
                body: string(item, "body")?.unwrap_or_default(),
                place: self.place(item)?,
            })
        })?;
        if findings.is_empty() {
            return Err("add_findings needs findings".into());
        }
        let added = self.send_making_window(Command::AddFindings { findings })?;
        let window = added.window();
        let mut value = finding_ids(added)?;
        if let Some(window) = window {
            let exe = self.shell_exe();
            value["wait"] = json!(format!("{exe} wait message --window {window}"));
        }
        Ok(value)
    }

    fn add_review_comments(&mut self, args: &Value) -> Result<Value, String> {
        let dir = match string(args, "repo")? {
            Some(repo) => self.dir.join(repo),
            None => self.dir.clone(),
        };
        let comments = items(args, "comments", |item| {
            Ok(command::ReviewComment {
                id: None,
                path: dir.join(string(item, "path")?.ok_or("needs a path")?),
                side: side(item)?,
                lines: lines(item)?,
                body: string(item, "body")?
                    .filter(|body| !body.trim().is_empty())
                    .ok_or("needs a body")?,
            })
        })?;
        if comments.is_empty() {
            return Err("add_review_comments needs comments".into());
        }
        let pull = int(args, "pull")?;
        let target = self.own_window()?;
        let outcome = self.send(target, Command::AddReviewComments { pull, comments })?;
        to_value(outcome)
    }

    fn remove_review_comment(&mut self, args: &Value) -> Result<Value, String> {
        let remove = Command::RemoveReviewComment {
            pull: int(args, "pull")?,
            comment: string(args, "comment")?.ok_or("remove_review_comment needs a comment")?,
        };
        let target = self.own_window()?;
        to_value(self.send(target, remove)?)
    }

    fn submit_review(&mut self, args: &Value) -> Result<Value, String> {
        let event = match args.get("event") {
            None | Some(Value::Null) => return Err("submit_review needs an event".into()),
            Some(value) => serde_json::from_value(value.clone())
                .map_err(|_| "event must be comment, approve, or request_changes")?,
        };
        let submit = Command::SubmitReview {
            pull: int(args, "pull")?,
            event,
            body: string(args, "body")?,
        };
        let target = self.own_window()?;
        to_value(self.send(target, submit)?)
    }

    fn repo(&self, args: &Value) -> Result<crate::git::Repo, String> {
        crate::git::Repo::discover(&self.repo_dir(args)?).map_err(|e| e.to_string())
    }

    /// What is checked out, changed, and staged, and what has edits in a window that are not
    /// saved, when the app runs.
    fn work_status(&mut self, args: &Value) -> Result<Value, String> {
        let repo = self.repo(args)?;
        let mut status = repo.work_status().map_err(|e| e.to_string())?;
        for file in self.unsaved_files(repo.root()) {
            status.note_unsaved(file);
        }
        serde_json::to_value(status).map_err(|e| e.to_string())
    }

    /// The files of the work tree at `root` with edits in a window that are not saved, when the app
    /// runs.
    fn unsaved_files(&mut self, root: &Path) -> Vec<command::UnsavedFile> {
        let repo = root.to_path_buf();
        let call = self.watch.as_mut().unwrap_or(&mut self.call);
        match call(Target::Focused, Command::UnsavedFiles { repo }) {
            Ok(Ok(Outcome::UnsavedFiles { files })) => files,
            _ => Vec::new(),
        }
    }

    /// Stages files, or the changes at lines of one, or takes them out of the index. The status
    /// then, as [`Self::work_status`] says it.
    fn stage(&mut self, args: &Value) -> Result<Value, String> {
        let dir = self.repo_dir(args)?;
        let repo = self.repo(args)?;
        let paths = args.get("paths").and_then(Value::as_array);
        let paths = (paths.into_iter().flatten())
            .map(|path| {
                let path = path.as_str().ok_or("paths must be strings")?;
                in_repo(&repo, &dir, path)
            })
            .collect::<Result<Vec<_>, String>>()?;
        if paths.is_empty() {
            return Err("stage needs paths (\".\" for all of the directory)".into());
        }
        let stage = !flag(args, "unstage")?;
        match lines(args)? {
            None => repo.stage_paths(&paths, stage)?,
            Some(at) => {
                let [path] = &paths[..] else {
                    return Err("lines are of one file: give one path".into());
                };
                let changes = repo.changes_at(path, at.start, at.end)?;
                let file = crate::staging::ChangedPath {
                    path: path.clone(),
                    old: None,
                };
                repo.stage_lines(&file, &changes, stage)?;
            }
        }
        self.work_status(args)
    }

    /// Commits what is staged, and lists the commit in the session's window when it has one.
    fn commit(&mut self, args: &Value) -> Result<Value, String> {
        let repo = self.repo(args)?;
        let message = string(args, "message")?.ok_or("commit needs a message")?;
        let how = crate::staging::CommitAs {
            amend: flag(args, "amend")?,
            ..Default::default()
        };
        let commit = repo
            .commit_staged(&message, how)
            .map_err(|e| format!("could not commit: {e}"))?;
        let subject = message.trim().lines().next().unwrap_or_default().to_owned();
        let made = Command::Committed {
            repo: repo.root().to_path_buf(),
            base: repo.parent_or_empty(&commit),
            commit: commit.clone(),
            subject: subject.clone(),
        };
        // It is made whether or not a window lists it.
        let window = (self.own_window().and_then(|window| self.send(window, made))).ok();
        let mut said = json!({ "commit": commit, "subject": subject });
        if let Some(Outcome::Recorded { window }) = window {
            said["window"] = json!(window);
        }
        Ok(said)
    }

    /// The directory `repo` names, relative to the server's working directory, else that.
    fn repo_dir(&self, args: &Value) -> Result<PathBuf, String> {
        Ok(match string(args, "repo")? {
            Some(repo) => self.dir.join(repo),
            None => self.dir.clone(),
        })
    }

    fn resolve_conflict(&mut self, args: &Value) -> Result<Value, String> {
        let repo = self.repo_dir(args)?;
        let path = string(args, "path")?.ok_or("resolve_conflict needs a path")?;
        let conflict = int(args, "conflict")?.ok_or("resolve_conflict needs a conflict")?;
        let take = match args.get("take") {
            None | Some(Value::Null) => None,
            Some(value) => Some(serde_json::from_value(value.clone()).map_err(|_| {
                "take must be ours, theirs, ours_then_theirs, theirs_then_ours, base, wand, or open"
            })?),
        };
        let text = string(args, "text")?;
        if take.is_some() == text.is_some() {
            return Err("resolve_conflict needs one of take and text".into());
        }
        let resolve = Command::ResolveConflict {
            path: repo.join(path),
            repo,
            conflict: conflict as usize,
            take,
            text,
            replace: flag(args, "replace")?,
            note: note(args)?,
        };
        // The agent has read the texts; only what the wand made of them is news.
        let made = take == Some(command::Take::Wand);
        let mut value = to_value(self.send_making_window(resolve)?)?;
        if let Some(conflict) = value.get_mut("conflict") {
            leave_out(conflict, &["ours", "base", "theirs"]);
            if !made {
                leave_out(conflict, &["result"]);
            }
        }
        Ok(value)
    }

    fn reply_to_thread(&mut self, args: &Value) -> Result<Value, String> {
        let thread = string(args, "thread")?.ok_or("reply_to_thread needs a thread")?;
        let body = string(args, "body")?
            .filter(|body| !body.trim().is_empty())
            .ok_or("reply_to_thread needs a body")?;
        let reply = Command::ReplyToThread {
            pull: int(args, "pull")?,
            thread,
            body,
        };
        let target = self.own_window()?;
        to_value(self.send(target, reply)?)
    }

    /// The unresolved review threads, or with `all` the resolved ones too.
    fn get_threads(&mut self, args: &Value) -> Result<Value, String> {
        let all = flag(args, "all")?;
        let get = Command::GetThreads {
            pull: int(args, "pull")?,
        };
        let target = self.own_window()?;
        let mut outcome = self.send(target, get)?;
        let left_out = match &mut outcome {
            Outcome::Threads { threads, .. } if !all => unresolved(threads),
            _ => 0,
        };
        shortened(outcome, left_out)
    }

    fn resolve_thread(&mut self, args: &Value) -> Result<Value, String> {
        let thread = string(args, "thread")?.ok_or("resolve_thread needs a thread")?;
        let resolve = Command::ResolveThread {
            pull: int(args, "pull")?,
            thread: thread.clone(),
            resolved: args.get("resolved").is_none() || flag(args, "resolved")?,
        };
        let target = self.own_window()?;
        let mut outcome = self.send(target, resolve)?;
        if let Outcome::Threads { threads, .. } = &mut outcome {
            threads.retain(|t| t.id == thread);
        }
        to_value(outcome)
    }

    fn update_finding(&mut self, args: &Value) -> Result<Value, String> {
        let finding = int(args, "finding")?.ok_or("update_finding needs a finding")?;
        let update = Command::UpdateFinding {
            finding,
            severity: severity(args)?,
            title: string(args, "title")?,
            body: string(args, "body")?,
            lines: lines(args)?,
            fixed: match string(args, "status")?.as_deref() {
                None => false,
                Some("fixed") => true,
                Some(_) => return Err("status can only be fixed: the user says the rest".into()),
            },
            note: string(args, "note")?,
        };
        let target = self.own_window()?;
        let outcome = self.send(target, update)?;
        to_value(outcome)
    }

    fn remove_findings(&mut self, args: &Value) -> Result<Value, String> {
        let ids = (args.get("ids").and_then(Value::as_array))
            .filter(|ids| !ids.is_empty())
            .ok_or("remove_findings needs ids")?
            .iter()
            .map(|id| id.as_u64().ok_or("ids must be finding ids"))
            .collect::<Result<_, _>>()?;
        let target = self.own_window()?;
        finding_ids(self.send(target, Command::RemoveFindings { ids })?)
    }

    fn await_tour(&mut self, args: &Value) -> Result<Value, String> {
        let tour = int(args, "tour")?.ok_or("await_tour needs a tour")?;
        let timeout = timeout(args, 50)?;
        let outcome = self.poll_until_settled(Command::GetTour { tour }, timeout)?;
        self.standing("tour", tour, outcome)
    }

    fn cancel_tour(&mut self, args: &Value) -> Result<Value, String> {
        let tour = int(args, "tour")?.ok_or("cancel_tour needs a tour")?;
        let target = self.own_window()?;
        let outcome = self.send(target, Command::CancelTour { tour })?;
        to_value(outcome)
    }

    fn propose_patch(&mut self, args: &Value) -> Result<Value, String> {
        let dir = self.repo_dir(args)?;
        let repo = crate::git::Repo::discover(&dir).map_err(|e| e.to_string())?;
        let edits = edits(args, &repo, &dir)?;
        let patch = match (string(args, "patch")?, edits.is_empty()) {
            (Some(patch), true) => patch,
            (None, false) => repo.edited(&edits)?,
            _ => return Err("propose_patch needs one of patch and edits".into()),
        };
        let timeout = timeout(args, 0)?;
        let propose = Command::ProposePatch {
            repo: repo.root().to_path_buf(),
            patch: patch.clone(),
            title: string(args, "title")?,
        };
        let Outcome::Proposed { proposal, .. } = self.send_making_window(propose)? else {
            return Err("the app did not show the patch".into());
        };
        let outcome = self.poll_until_settled(Command::GetProposal { proposal }, timeout)?;
        let pending = outcome.pending();
        let mut value = self.standing("patch", proposal, outcome)?;
        if pending {
            // Accept is refused until these are saved.
            let mut unsaved = self.unsaved_files(repo.root());
            unsaved.retain(|file| in_patch(&patch, &file.path));
            if !unsaved.is_empty() {
                let paths: Vec<_> = unsaved.into_iter().map(|file| file.path).collect();
                value["unsaved"] = json!(paths);
            }
        }
        Ok(value)
    }

    fn await_patch(&mut self, args: &Value) -> Result<Value, String> {
        let proposal = int(args, "proposal")?.ok_or("await_patch needs a proposal")?;
        let timeout = timeout(args, 50)?;
        let outcome = self.poll_until_settled(Command::GetProposal { proposal }, timeout)?;
        self.standing("patch", proposal, outcome)
    }

    fn cancel_patch(&mut self, args: &Value) -> Result<Value, String> {
        let proposal = int(args, "proposal")?.ok_or("cancel_patch needs a proposal")?;
        let target = self.own_window()?;
        let outcome = self.send(target, Command::CancelProposal { proposal })?;
        to_value(outcome)
    }

    fn await_answer(&mut self, args: &Value) -> Result<Value, String> {
        let question = int(args, "question")?.ok_or("await_answer needs a question")?;
        let timeout = timeout(args, 50)?;
        let outcome = self.wait(question, timeout)?;
        self.standing("question", question, outcome)
    }

    fn cancel_question(&mut self, args: &Value) -> Result<Value, String> {
        let question = int(args, "question")?.ok_or("cancel_question needs a question")?;
        let target = self.own_window()?;
        let outcome = self.send(target, Command::CancelQuestion { question })?;
        to_value(outcome)
    }

    /// Asks the app where question `question` stands until it is no longer pending or
    /// `timeout` passes.
    fn wait(&mut self, question: u64, timeout: Duration) -> Result<Outcome, String> {
        self.poll_until_settled(Command::GetAnswer { question }, timeout)
    }

    /// Has the app answer `check` (a `get_answer`, `get_tour`, or `get_proposal`) once its
    /// outcome is no longer pending or `timeout` passes, in waits of up to `poll` between which
    /// a cancellation of the request is looked for.
    fn poll_until_settled(&mut self, check: Command, timeout: Duration) -> Result<Outcome, String> {
        let target = self.own_window()?;
        self.settle(target, check, timeout)
    }

    /// [`Self::poll_until_settled`] in window `target`.
    fn settle(
        &mut self,
        target: Target,
        check: Command,
        timeout: Duration,
    ) -> Result<Outcome, String> {
        let start = Instant::now();
        loop {
            let held = Instant::now();
            let hold = self.poll.min(timeout.saturating_sub(start.elapsed()));
            let wait = Command::Await {
                check: Box::new(check.clone()),
                timeout_ms: hold.as_millis() as u64,
            };
            let outcome = self.send(target, wait)?;
            if !outcome.pending() || start.elapsed() >= timeout {
                return Ok(outcome);
            }
            // The rest of a wait the app cut short, looking for a cancellation, after which
            // the request returns as it stands.
            if self.pause(hold.saturating_sub(held.elapsed())) {
                return Ok(outcome);
            }
        }
    }

    fn highlight(&mut self, args: &Value) -> Result<Value, String> {
        let path = string(args, "path")?.map(|path| self.dir.join(path));
        let lines = lines(args)?.ok_or("highlight needs start_line")?;
        let style = style(args)?.unwrap_or_default();
        let columns = match (int(args, "start_column")?, int(args, "end_column")?) {
            (None, None) => None,
            (Some(start), Some(end)) if start > 0 && end > 0 => Some(command::Columns {
                start: start as usize,
                end: end as usize,
            }),
            (Some(_), Some(_)) => return Err("columns are counted from 1".into()),
            _ => return Err("start_column and end_column go together".into()),
        };
        self.mark("highlight", args, path.as_deref(), |view| {
            Command::Highlight {
                view,
                path: path.clone(),
                lines,
                columns,
                style,
            }
        })
    }

    /// Sends what `mark` makes for the view `args` name, else for the one that shows `path`,
    /// which the answer then names.
    fn mark(
        &mut self,
        tool: &str,
        args: &Value,
        path: Option<&Path>,
        mark: impl Fn(u64) -> Command,
    ) -> Result<Value, String> {
        let target = self.own_window()?;
        if let Some(view) = int(args, "view")? {
            return to_value(self.send(target, mark(view))?);
        }
        let path = path
            .ok_or_else(|| format!("{tool} needs a view, or the path of a file one shows"))?
            .to_path_buf();
        let Outcome::Found { view } = self.send(target, Command::FindView { path })? else {
            return Err("the app did not find the view".into());
        };
        let mut value = to_value(self.send(target, mark(view))?)?;
        value["view"] = json!(view);
        Ok(value)
    }

    fn annotate(&mut self, args: &Value) -> Result<Value, String> {
        let path = string(args, "path")?.map(|path| self.dir.join(path));
        let lines = lines(args)?.ok_or("annotate needs start_line")?;
        let note = string(args, "note")?.ok_or("annotate needs a note")?;
        let style = style(args)?;
        self.mark("annotate", args, path.as_deref(), |view| {
            Command::Annotate {
                view,
                path: path.clone(),
                lines,
                note: note.clone(),
                style,
            }
        })
    }

    fn clear(&mut self, args: &Value) -> Result<Value, String> {
        let view = int(args, "view")?;
        let highlight = int(args, "highlight")?;
        let owner = match string(args, "owner")?.as_deref() {
            None => None,
            Some("agent") => Some(command::Owner::Agent),
            Some("user") => Some(command::Owner::User),
            Some(other) => return Err(format!("owner must be agent or user, not {other}")),
        };
        let target = self.own_window()?;
        let outcome = self.send(
            target,
            Command::Clear {
                view,
                highlight,
                owner,
            },
        )?;
        to_value(outcome)
    }

    fn set_layout(&mut self, args: &Value) -> Result<Value, String> {
        let layout = args.get("layout").ok_or("layout needs a layout")?;
        let layout = serde_json::from_value::<Layout>(layout.clone()).map_err(|_| {
            "layout must be a pane {\"views\": [ids], \"pane\"?: id, \"active\"?: id} or a split \
             {\"split\": \"row\" | \"column\", \"children\": [layouts]}"
                .to_string()
        })?;
        let target = self.own_window()?;
        let outcome = self.send(target, Command::SetLayout { layout })?;
        arranged(outcome)
    }
}

/// At most `lines` of the lines of a job's log: those around its first error and the last
/// ones, saying how many are left out between them.
fn log_excerpt(log: &JobLog, lines: usize) -> String {
    let all: Vec<&str> = log.text.lines().collect();
    let total = all.len();
    if total <= lines {
        return all.join("\n");
    }
    let error = log.first_error;
    let tail = if error.is_some() { lines / 2 } else { lines };
    // The last lines, and before them those around the error.
    let mut end = total - tail;
    let mut around = None;
    if let Some(at) = error {
        let head = lines - tail;
        // A quarter of them lead up to the error.
        let from = at.saturating_sub(head / 4);
        let to = (from + head).min(total);
        // Where the two meet, the last `lines` hold both.
        if to >= end {
            end = total - lines;
        } else {
            around = Some(from..to);
        }
    }
    let mut out = Vec::new();
    let mut after = 0;
    for range in around.into_iter().chain(std::iter::once(end..total)) {
        if range.start > after {
            out.push(format!("... {} lines left out ...", range.start - after));
        }
        after = range.end;
        out.extend(all[range].iter().map(|line| (*line).to_owned()));
    }
    if total > after {
        out.push(format!("... {} lines left out ...", total - after));
    }
    out.join("\n")
}

fn to_value(outcome: Outcome) -> Result<Value, String> {
    serde_json::to_value(outcome).map_err(|e| e.to_string())
}

/// Takes `fields` out of object `value`.
fn leave_out(value: &mut Value, fields: &[&str]) {
    if let Some(object) = value.as_object_mut() {
        object.retain(|name, _| !fields.contains(&name.as_str()));
    }
}

/// `outcome` of `get_conflicts`, with the texts of settled conflicts only if `settled`.
fn conflicts(outcome: Outcome, settled: bool) -> Result<Value, String> {
    let mut value = to_value(outcome)?;
    let files = value.get_mut("files").and_then(Value::as_array_mut);
    let conflicts = files.into_iter().flatten().filter_map(|file| {
        let conflicts = file.get_mut("conflicts")?;
        conflicts.as_array_mut()
    });
    for conflict in conflicts.flatten() {
        if !settled && conflict["state"] != "open" {
            leave_out(conflict, &["ours", "base", "theirs", "result"]);
        }
    }
    Ok(value)
}

/// `outcome`, a layout a tool changed, with the repository of its views once: a view has its own
/// `repo` where it shows another.
fn arranged(outcome: Outcome) -> Result<Value, String> {
    let mut value = to_value(outcome)?;
    let views = value.get_mut("views").and_then(Value::as_array_mut);
    let Some(views) = views else { return Ok(value) };
    let shown = views.iter().map(|view| view["repo"].clone());
    let Some(repo) = shown.into_iter().find(|repo| repo != "") else {
        return Ok(value);
    };
    for view in views {
        if view["repo"] == repo {
            leave_out(view, &["repo"]);
        }
    }
    value["repo"] = repo;
    Ok(value)
}

/// `outcome`, findings, as their ids alone: the agent has their texts.
fn finding_ids(outcome: Outcome) -> Result<Value, String> {
    let Outcome::Findings { window, findings } = outcome else {
        return Err("the app did not list the findings".into());
    };
    let ids: Vec<u64> = findings.iter().map(|finding| finding.id).collect();
    Ok(json!({ "outcome": "findings", "window": window, "count": ids.len(), "ids": ids }))
}

/// Whether `patch` changes the file at `path` of the work tree.
fn in_patch(patch: &str, path: &Path) -> bool {
    let named = |line: &str| {
        let starts = ["--- a/", "+++ b/", "rename from ", "rename to "];
        let name = starts.iter().find_map(|start| line.strip_prefix(start));
        name.is_some_and(|name| Path::new(name.trim_end_matches(['\t', '\r'])) == path)
    };
    patch.lines().any(named)
}

/// `outcome` of `get_messages`, with the call that reads each thing asked.
fn messages(outcome: Outcome) -> Result<Value, String> {
    let mut value = to_value(outcome)?;
    let asked = value.get_mut("asked").and_then(Value::as_array_mut);
    for item in asked.into_iter().flatten() {
        let (tool, takes) = match item["kind"].as_str() {
            Some("question") => ("await_answer", "question"),
            Some("tour") => ("await_tour", "tour"),
            _ => ("await_patch", "proposal"),
        };
        let args = json!({ takes: item["id"], "timeout_seconds": 0 });
        item["read"] = json!(format!("{tool} {args}"));
    }
    Ok(value)
}

/// `outcome`, saying how many of what it lists were left out.
fn shortened(outcome: Outcome, left_out: usize) -> Result<Value, String> {
    let mut value = to_value(outcome)?;
    if left_out > 0 {
        value["left_out"] = json!(left_out);
    }
    Ok(value)
}

/// Keeps the first `limit` of `items`. How many it left out.
fn cut<T>(items: &mut Vec<T>, limit: usize) -> usize {
    let left_out = items.len().saturating_sub(limit);
    items.truncate(limit);
    left_out
}

/// Keeps the threads that are not resolved. How many it left out.
fn unresolved(threads: &mut Vec<github::ReviewThread>) -> usize {
    let all = threads.len();
    threads.retain(|thread| !thread.resolved);
    all - threads.len()
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// The user's settings, the defaults when they cannot be read.
fn settings() -> Settings {
    let path = crate::settings::path();
    (path.and_then(|path| Settings::load(&path).ok())).unwrap_or_default()
}

/// What an agent is told of the links the user wants (AGENT-12), after the instructions.
fn links_wanted(settings: &Settings) -> String {
    match settings.agent.links {
        LinksTo::Web if !settings.web.url.trim().is_empty() => format!(
            " When you give the user a link to a pull request, issue, Actions run, commit, \
             comparison, or list of pull requests on github.com, give it on {site} in place of GitHub: \
             {site}/pr/OWNER/NAME/N, /issue/OWNER/NAME/N, /run/OWNER/NAME/ID, \
             /commit/OWNER/NAME/SHA, \
             /compare/OWNER/NAME/A...B, /pr/OWNER/NAME. `detente link URL` prints it, and those of \
             other pages, such as lines of a file at a commit.",
            site = settings.web.url.trim().trim_end_matches('/'),
        ),
        LinksTo::Desktop => " The user reads GitHub in detente: show a pull request with open_pr \
            and an issue, Actions run, commit, or file with open_link in place of giving a \
            GitHub link. In a list, give detente://pr/OWNER/NAME/N links; `detente link URL` \
            prints them."
            .into(),
        _ => String::new(),
    }
}

fn initialize(params: &Value, settings: &Settings) -> Value {
    let version = (params.get("protocolVersion").and_then(Value::as_str))
        .filter(|asked| PROTOCOL_VERSIONS.contains(asked))
        .unwrap_or(PROTOCOL_VERSION);
    let mut told = json!({
        "protocolVersion": version,
        "capabilities": { "tools": {}, "resources": { "subscribe": true } },
        "serverInfo": { "name": "detente", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "Shows code to the user in the detente window beside the terminal. \
            open shows a file (optionally at a revision, scrolled to and highlighting lines) in \
            this session's window and returns the view id; open_diff shows what changed \
            (in the repository, a directory, or a file) between revisions or against the work \
            tree; open_pr shows a GitHub pull request and its changes; open_link shows what \
            another GitHub link is to: an issue, an Actions run (which the user can approve \
            there), a commit, a comparison, or a file; highlight and clear mark lines in a \
            view; get_layout and layout read and arrange the window's panes, e.g. to show two \
            files side by side; get_selection reads what the user selected; ask puts a question \
            with options (each optionally pointing at code) in the window; tour walks the user \
            through steps of code or diffs with notes and collects their reactions; \
            propose_patch shows a change to accept or reject; add_findings lists review \
            findings for the user to accept or dismiss, and list_findings reads their triage. \
            Use them to point the user at the code you are discussing. \
            Never wait for the user in the foreground: ask, tour, tour_findings, and \
            propose_patch return at once with status pending and `wait`, a shell command that \
            exits with the result when the user is done. Run `wait` as a background shell \
            command (in Claude Code, Bash with run_in_background) and go on; you are told when \
            it exits. Running it in the foreground, sleeping, polling, timeout_seconds, and the \
            await_ tools all stall you until the user decides, and the user cannot talk to you \
            meanwhile. The user can also send messages from the window: whenever you end your \
            turn, have `detente wait message --window W` (W is the window id open returns) \
            running in the background; call get_messages when it ends, then run it again. If your \
            sandbox blocks `wait`, tell the user the setting its error names, and call \
            get_messages once they say they answered. Paths in results are relative to `repo`, \
            the repository's root: pass both back.",
    });
    if let Some(Value::String(instructions)) = told.get_mut("instructions") {
        instructions.push_str(&links_wanted(settings));
    }
    told
}

/// The `style` argument; `None` when missing or null.
fn style(args: &Value) -> Result<Option<Style>, String> {
    match args.get("style") {
        None | Some(Value::Null) => Ok(None),
        Some(style) => serde_json::from_value::<Style>(style.clone())
            .map(Some)
            .map_err(|e| format!("style: {e}")),
    }
}

/// `path`, which is absolute or relative to `dir`, from the root of `repo`. It need not exist.
fn in_repo(repo: &crate::git::Repo, dir: &Path, path: &str) -> Result<PathBuf, String> {
    // By name, as a file to stage may be deleted; the directory it is in is looked up.
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut whole = real(dir);
    for part in Path::new(path).components() {
        match part {
            std::path::Component::ParentDir => drop(whole.pop()),
            std::path::Component::CurDir => {}
            part => whole.push(part),
        }
    }
    let within = whole
        .strip_prefix(real(repo.root()))
        .or(whole.strip_prefix(repo.root()));
    within
        .map(Path::to_path_buf)
        .map_err(|_| format!("{path} is not in {}", repo.root().display()))
}

/// `args` of tool `name`, with an argument that `detente wait` or another tool names otherwise
/// under the name it has here.
fn own_names(name: &str, args: &Value) -> Value {
    let mut args = args.clone();
    let (other, own) = match name {
        "await_patch" | "cancel_patch" => ("patch", "proposal"),
        "annotate" => ("text", "note"),
        _ => return args,
    };
    if let Some(args) = args.as_object_mut()
        && args.get(own).is_none_or(Value::is_null)
        && let Some(value) = args.remove(other)
    {
        args.insert(own.to_owned(), value);
    }
    args
}

/// `args` of `name` (a tool, or an item of a list one takes) without the nulls, which count as
/// absent. One that `schema` does not have is refused rather than ignored, as is a list or a
/// boolean given as something else; the tool checks the rest. An item that needs only a label may be
/// that, as a string. What is wrong in an item is said after `within`.
fn given(name: &str, within: &str, schema: &Value, args: &Value) -> Result<Value, String> {
    let Some(known) = schema["properties"].as_object() else {
        return Ok(args.clone());
    };
    let args = args
        .as_object()
        .ok_or_else(|| format!("{name} needs an object of arguments"))?;
    let mut kept = serde_json::Map::new();
    for (key, value) in args.iter().filter(|(_, value)| !value.is_null()) {
        let Some(schema) = known.get(key) else {
            let mut takes: Vec<&str> = known.keys().map(String::as_str).collect();
            takes.sort_unstable();
            return Err(match takes.is_empty() {
                true => format!("{name} takes no arguments, not {key}"),
                false => format!(
                    "{name} has no argument {key}; it takes {}",
                    takes.join(", ")
                ),
            });
        };
        let value = match (schema["type"].as_str(), value) {
            (Some("array"), Value::Array(items)) => {
                let (mut kept, mut refused) = (Vec::new(), Vec::new());
                for (i, item) in items.iter().enumerate() {
                    let labelled = (item.as_str())
                        .filter(|_| schema["items"]["required"] == json!(["label"]))
                        .map(|label| json!({ "label": label }));
                    let item = labelled.as_ref().unwrap_or(item);
                    let kind = key.trim_end_matches('s');
                    let name = format!("{within}{}", command::item_name(kind, i, title(&item)));
                    match given(&name, &format!("{name}: "), &schema["items"], item) {
                        Ok(item) => kept.push(item),
                        Err(problem) => refused.push(problem),
                    }
                }
                match refused.is_empty() {
                    true => Value::Array(kept),
                    false if within.is_empty() => return Err(command::none_added(refused)),
                    false => return Err(refused.join("\n")),
                }
            }
            (Some("array"), _) => return Err(format!("{within}{key} must be an array")),
            (Some("boolean"), value) if !value.is_boolean() => {
                return Err(format!("{within}{key} must be a boolean"));
            }
            _ => value.clone(),
        };
        kept.insert(key.clone(), value);
    }
    Ok(Value::Object(kept))
}

/// What an item of a list is called in an error.
fn title<'a>(item: &'a &Value) -> &'a str {
    (["title", "label", "note", "body", "path"].iter())
        .filter_map(|key| item.get(key)?.as_str())
        .find(|said| !said.trim().is_empty())
        .unwrap_or_default()
}

/// The items of list `key` in `args`, each as `take` gives it, all or none ([`check_each`]).
///
/// [`check_each`]: command::check_each
fn items<T>(
    args: &Value,
    key: &str,
    take: impl FnMut(&Value) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    let items = args.get(key).and_then(Value::as_array);
    let kind = key.trim_end_matches('s');
    command::check_each(kind, items.into_iter().flatten(), title, take)
}

/// The `edits` argument of `propose_patch` for `dir` in `repo`.
fn edits(
    args: &Value,
    repo: &crate::git::Repo,
    dir: &Path,
) -> Result<Vec<crate::replace::Edit>, String> {
    let edits = args.get("edits").and_then(Value::as_array);
    (edits.into_iter().flatten().zip(1..))
        .map(|(item, i)| {
            let given = |key: &str| {
                (string(item, key).map_err(|e| format!("edit {i}: {e}"))?)
                    .ok_or_else(|| format!("edit {i} needs {key}"))
            };
            let (path, old, new) = (given("path")?, given("old")?, given("new")?);
            if old.is_empty() {
                return Err(format!("edit {i} needs old text to replace"));
            }
            let path = in_repo(repo, dir, &path)?;
            Ok(crate::replace::Edit { path, old, new })
        })
        .collect()
}

fn string(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn flag(args: &Value, key: &str) -> Result<bool, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{key} must be a boolean")),
    }
}

/// The side of the diff a comment's lines are on: the new version's unless given.
fn side(args: &Value) -> Result<Side, String> {
    match args.get("side") {
        None | Some(Value::Null) => Ok(Side::Right),
        Some(value) => {
            serde_json::from_value(value.clone()).map_err(|_| "side must be left or right".into())
        }
    }
}

fn severity(args: &Value) -> Result<Option<command::Severity>, String> {
    match args.get("severity") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|_| "severity must be high, medium, or low".into()),
    }
}

/// How long to wait for the user: `timeout_seconds`, else `default` seconds (AGENT-4).
fn timeout(args: &Value, default: u64) -> Result<Duration, String> {
    Ok(Duration::from_secs(
        int(args, "timeout_seconds")?.unwrap_or(default),
    ))
}

fn int(args: &Value, key: &str) -> Result<Option<u64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("{key} must be a positive integer")),
    }
}

/// How many places or diagnostics to list: `limit`, else [`LISTED`].
fn limit(args: &Value) -> Result<usize, String> {
    match int(args, "limit")? {
        None => Ok(LISTED),
        Some(0) => Err("limit must be at least 1".into()),
        Some(limit) => usize::try_from(limit).map_err(|e| e.to_string()),
    }
}

/// `start_line` and `end_line` (default `start_line`), 1-based and inclusive.
fn lines(args: &Value) -> Result<Option<Lines>, String> {
    let Some(start) = int(args, "start_line")? else {
        return match int(args, "end_line")? {
            Some(_) => Err("end_line needs start_line".into()),
            None => Ok(None),
        };
    };
    let end = int(args, "end_line")?.unwrap_or(start);
    if start == 0 || end < start {
        return Err(format!(
            "lines {start}-{end} are not a range of 1-based lines"
        ));
    }
    Ok(Some(Lines {
        start: start as usize,
        end: end as usize,
    }))
}

/// A `note` for the lines to open; refused when it says nothing.
fn note(args: &Value) -> Result<Option<String>, String> {
    match string(args, "note")? {
        Some(note) if note.trim().is_empty() => Err("the note is empty".into()),
        note => Ok(note),
    }
}

/// A tour step's `highlights`: each with lines, and optionally a `style` and a `note`.
fn marks(step: &Value) -> Result<Vec<command::Mark>, String> {
    let Some(items) = step.get("highlights").filter(|items| !items.is_null()) else {
        return Ok(Vec::new());
    };
    let items = items.as_array().ok_or("highlights must be an array")?;
    let mut marks = Vec::new();
    for (item, i) in items.iter().zip(1..) {
        let lines = lines(item)?.ok_or(format!("highlight {i} needs start_line"))?;
        let style = style(item).map_err(|e| format!("highlight {i}: {e}"))?;
        let note = string(item, "note")?.filter(|n| !n.trim().is_empty());
        marks.push(command::Mark { lines, style, note });
    }
    Ok(marks)
}

/// The tools, as `tools/list` lists them: each with its name, description, and input schema.
pub fn tools() -> Value {
    let lines = json!({
        "start_line": { "type": "integer", "minimum": 1, "description": "First line, 1-based." },
        "end_line": { "type": "integer", "minimum": 1, "description": "Last line, inclusive; defaults to start_line." },
    });
    let mut open = json!({
        "path": { "type": "string", "description": "File path, absolute or relative to `repo`. `PATH:LINE` and `PATH:START-END` also give lines." },
        "rev": { "type": "string", "description": "Revision to show (any tree-ish); the work tree when omitted." },
        "repo": { "type": "string", "description": "Directory relative paths start from; default the server's." },
        "pane": { "type": "integer", "description": "Pane id (from get_layout) to open in; default the focused one. With a pane, only a tab of that pane is reused." },
    });
    let mut highlight = json!({
        "view": { "type": "integer", "description": "View id returned by open; the view that shows path when omitted." },
        "path": { "type": "string", "description": "In a diff view, the changed file the lines are of, absolute or relative to the server's directory: give it, as the user may have another in front. That one when omitted." },
        "style": {
            "type": "string",
            "enum": ["focus", "info", "warning", "error", "added", "removed"],
            "description": "Defaults to focus.",
        },
    });
    for (key, value) in lines.as_object().into_iter().flatten() {
        open[key] = value.clone();
        highlight[key] = value.clone();
    }
    open["note"] = json!({ "type": "string", "description": "Markdown shown below the lines." });
    let mut annotate = highlight.clone();
    highlight["start_column"] = json!({ "type": "integer", "minimum": 1, "description": "With end_column, highlights only characters of the lines: the first character, 1-based, in start_line. get_selection's `columns` are these." });
    highlight["end_column"] = json!({ "type": "integer", "minimum": 1, "description": "The column after the last character, in end_line." });
    annotate["note"] =
        json!({ "type": "string", "description": "Markdown. `text` is taken for it too." });
    annotate["style"]["description"] = json!("Defaults to info.");
    let mut mark = annotate.clone();
    if let Some(fields) = mark.as_object_mut() {
        fields.remove("view");
        fields.remove("path");
    }
    mark["note"]["description"] = json!("Markdown, shown below the lines.");
    let pull_place = json!({ "type": "integer", "description": "A pull request the window shows (open_pr), by number, in place of rev and base: lines are in the new version of its file. Pass it for every place in its review: without it, lines are the work tree's." });
    let mut choice = json!({
        "label": { "type": "string" },
        "path": { "type": "string", "description": "Code this option is about, as for open (PATH:START-END works)." },
        "rev": { "type": "string" },
        "repo": { "type": "string" },
        "diff": { "type": "boolean", "description": "Show the file's changes from base to rev; lines are in the new version." },
        "base": { "type": "string", "description": "Compare from this revision, as for open_diff (`main...` for a branch's changes); implies diff. Without it, only uncommitted changes count." },
        "pull": pull_place,
        "patch": { "type": "string", "description": "Instead of path: a unified diff against the work tree, as for propose_patch, shown as a diff when the user picks the option. It is not applied." },
    });
    for (key, value) in lines.as_object().into_iter().flatten() {
        choice[key] = value.clone();
    }
    let step_highlights = json!({
        "type": "array",
        "description": "More lines of the file to highlight while the step is shown, e.g. the callers of the step's lines; with diff, lines of the new version.",
        "items": { "type": "object", "properties": mark, "required": ["start_line"] },
    });
    let review_findings = json!({
        "name": "review_findings",
        "title": "Add accepted findings to the review",
        "description": "Add this session's accepted findings to the pending GitHub review of the pull request the window shows (starting a review when there is none), each as a comment on its lines in the new version (on the whole file for one without lines) with its title, body, and the user's comment. Only findings in files the pull request changes are added. One added without pull is on lines of the work tree, so it is left out, and named in refused, where the file is not as at the pull request's head: add findings on a pull request with its number as pull. Nothing is published until the review is submitted (submit_review, when the user asks). Returns the ids of the findings being sent; list_findings shows in_review on each once GitHub has it.",
        "inputSchema": { "type": "object", "properties": {} },
    });
    let in_repo = json!({ "type": "string", "description": "A directory in the repository; default the server's." });
    let list_issues = json!({
        "name": "list_issues",
        "title": "List issues",
        "description": "List the issues of the repository's GitHub remote, most recently updated first: each with its number, title, author, state, labels, comment count, update time, and URL. Returns them with the number that matched in all and, when more matched, next: the cursor of the next page. Opens nothing.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Words to search for, in GitHub's search syntax (e.g. `label:bug crash`)." },
                "state": { "type": "string", "enum": ["open", "closed", "all"], "description": "Defaults to open." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "How many to list; 50 by default." },
                "after": { "type": "string", "description": "A previous result's next: list the page after it." },
                "repo": in_repo,
            },
        },
    });
    let get_issue = json!({
        "name": "get_issue",
        "title": "Read an issue",
        "description": "Read an issue of the repository's GitHub remote: its title, body, state (and why it was closed), author, labels, assignees, creation time, URL, comments, and events (a line each: labels, what closed it, what mentions it), oldest first. Opens nothing.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "number": { "type": "integer", "minimum": 1 },
                "repo": in_repo,
            },
            "required": ["number"],
        },
    });
    let get_checks = json!({
        "name": "get_checks",
        "title": "Read a pull request's checks",
        "description": "Read the checks and commit statuses of a pull request's head commit: the combined state (success, failure, pending, ...) and each check's name, state, and URL of its details, and for those that share a name a `label` with their workflow and event, `CI / build (push)`; none when the token may not read them (`checks_unread`). Also whether an open one can be merged (`merge_state`): clean, unstable (checks that are not required fail or have not finished), behind (it needs the base branch's commits first), blocked (a required review or check is missing: `missing` says which, when known), conflicts, or unknown while GitHub works it out; ask again for that. Opens nothing.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "pull": { "type": ["integer", "string"], "description": "Number (of the repository's GitHub remote, upstream first), OWNER/NAME#N, or URL." },
                "repo": in_repo,
            },
            "required": ["pull"],
        },
    });
    let get_check_log = json!({
        "name": "get_check_log",
        "title": "Read a failed check's log",
        "description": "Read the log of a GitHub Actions check of a pull request's head commit, as plain text: the lines around its first error and its last lines, saying how many are left out. get_checks names the checks. Checks of other services have no log to read. The token needs read access to Actions. Opens nothing.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "pull": { "type": ["integer", "string"], "description": "Number (of the repository's GitHub remote, upstream first), OWNER/NAME#N, or URL." },
                "check": { "type": "string", "description": "The check's name or label, as get_checks gives it. By a name several have, one that failed." },
                "lines": { "type": "integer", "minimum": 1, "description": "The most lines of the log to return; 200 when omitted." },
                "repo": in_repo,
            },
            "required": ["pull", "check"],
        },
    });
    let draft_pull_request = json!({
        "name": "draft_pull_request",
        "title": "Draft a pull request",
        "description": "Fill the form for a new pull request from the branch checked out, in this session's window, and raise it. Nothing is pushed or opened: the user edits it and presses Open. get_pull_request reads it once they have. A form the user has typed in is left as it is.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "title": { "type": "string" },
                "body": { "type": "string", "description": "Markdown; when omitted, what the commits or the repository's template suggest." },
                "base": { "type": "string", "description": "The branch to open it into; the default branch when omitted." },
                "draft": { "type": "boolean", "description": "Open it as a draft." },
                "repo": { "type": "string", "description": "The repository directory; default the server's." },
            },
            "required": ["title"],
        },
    });
    let get_pull_request = json!({
        "name": "get_pull_request",
        "title": "Read a pull request",
        "description": "Read a pull request: its title, body, author, state, draft, base and head, merge state (as get_checks says), stack (the pull requests below it, the lowest first, and those above it; number is null when GitHub has not linked them, and stack is null when it is in none), reviewers, labels, checks, the first 100 changed files, and the unresolved review threads (as get_threads gives them). left_out counts what is not in it: files, resolved_threads, and conversation (comments, reviews, commits, and other events, oldest first); name those you need in include. Give number or url. Opens nothing; open_pr shows it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "number": { "type": "integer", "minimum": 1, "description": "Of the repository's GitHub remote, upstream first." },
                "url": { "type": "string", "description": "Instead of number: its URL, or OWNER/NAME#N." },
                "include": {
                    "type": "array",
                    "items": { "type": "string", "enum": ["conversation", "files", "resolved_threads"] },
                    "description": "What to give besides: the conversation, every changed file, the resolved threads.",
                },
                "repo": in_repo,
            },
        },
    });
    let at_symbol = json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "description": "A work tree file, absolute or relative to `repo`." },
            "line": { "type": "integer", "minimum": 1, "description": "The symbol's line, 1-based." },
            "column": { "type": "integer", "minimum": 1, "description": "A character of the symbol in the line, 1-based." },
            "repo": { "type": "string", "description": "Directory relative paths start from; default the server's." },
        },
        "required": ["path", "line", "column"],
    });
    let mut listed_at = at_symbol.clone();
    listed_at["properties"]["limit"] = json!({ "type": "integer", "minimum": 1, "description": "How many to list; 100 by default." });
    let server_note = "Answered by the file's language server in the app, unsaved edits included. Places are relative to the repository root, 1-based. With `indexing` in the result the server was still reading the repository after 20 seconds: ask again later for what is missing.";
    let language = [
        ("definition", "Go to a definition", "Where the symbol at a place in a file is defined, in the work tree. `by_name` places come from a search for the name, as the server had none yet."),
        ("references", "Find references", "Where the symbol at a place in a file is referenced in the work tree, its declaration included; left_out counts those past limit. `by_name` places come from a search for the name, as the server had none yet."),
        ("hover", "Read a hover", "What the language server says about the symbol at a place in a file (its type, signature, and documentation), as Markdown; none when it says nothing."),
        ("implementations", "Find implementations", "Where the trait, interface, or method at a place in a file is implemented in the work tree; left_out counts those past limit."),
        ("type_definition", "Go to a type definition", "Where the type of the symbol at a place in a file is defined, in the work tree."),
        ("callers", "Find callers", "Where the function at a place in a file is called in the work tree: each caller's first call; left_out counts those past limit."),
    ]
    .map(|(name, title, does)| {
        json!({
            "name": name,
            "title": title,
            "description": format!("{does} {server_note} Opens nothing."),
            "inputSchema": match does.contains("left_out") {
                true => &listed_at,
                false => &at_symbol,
            },
        })
    });
    let diagnostics = json!({
        "name": "diagnostics",
        "title": "Read diagnostics",
        "description": format!("The errors, warnings, and hints the language servers published: for a file, or with no path, for every file of the repository the running servers checked. Errors come first, then warnings; left_out counts those past limit. {server_note} A file no view shows is given to its server first, waiting a few seconds for its diagnostics. Opens nothing."),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "A work tree file, absolute or relative to `repo`; every file the running servers checked when omitted." },
                "limit": { "type": "integer", "minimum": 1, "description": "How many to list; 100 by default." },
                "repo": { "type": "string", "description": "Directory relative paths start from; default the server's." },
            },
        },
    });
    let tools = json!([
        {
            "name": "open",
            "title": "Open a file",
            "description": "Show a file in this session's detente window, as a new tab or the tab already showing it. With lines, moves the cursor there and highlights them, in place of those of the previous open in that tab; a note is shown below them and stays, as with annotate. Returns the ids of the window, the view, the highlight, and the note, and unsaved: true when the view has edits of the user's that are not saved, which it shows in place of the file's text, with changed_on_disk: true when the file on disk is no longer the text they edited. With held: true the window did not move, as the user was writing, or using it with follow_agent off: it shows a bar they can follow, so do not repeat the call.",
            "inputSchema": { "type": "object", "properties": open, "required": ["path"] },
        },
        {
            "name": "open_diff",
            "title": "Open a diff",
            "description": "Show the files changed between two revisions, or a revision and the work tree (untracked files included), in this session's window: a list of them beside the unified diff of one, at its first change, or at start_line of path, highlighted and with a note as open does. The tab already showing the same diff is reloaded. Returns what open does.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "File or directory to limit the diff to, absolute or relative to `repo`; the whole repository when omitted. With lines, a changed file." },
                    "start_line": { "type": "integer", "minimum": 1, "description": "First line to show, of the file's new version." },
                    "end_line": { "type": "integer", "minimum": 1, "description": "Last line to show, inclusive; start_line when omitted." },
                    "note": { "type": "string", "description": "Markdown shown below the lines." },
                    "base": { "type": "string", "description": "Revision to compare from; the parent of rev, or HEAD when rev is omitted. For a branch's changes `main...`, where it left main: with `main` alone, what main gained since shows as removed. \"reviewed\" is the last review snapshot (mark_reviewed)." },
                    "rev": { "type": "string", "description": "Revision to compare to; the work tree when omitted." },
                    "repo": { "type": "string", "description": "Directory relative paths start from; default the server's." },
                    "pane": { "type": "integer", "description": "Pane id (from get_layout) to open in; default the focused one." },
                },
            },
        },
        {
            "name": "open_pr",
            "title": "Open a pull request",
            "description": "Show a GitHub pull request in this session's window: its title, state, branches, and description beside the files it changes, diffed from the merge base to its head. Fetches its commits into the repository when they are missing. Returns the window and view ids, and held as open does.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pull": { "type": ["integer", "string"], "description": "Number (of the repository's GitHub remote, upstream first), OWNER/NAME#N, or URL." },
                    "repo": { "type": "string", "description": "A directory in the repository to fetch into; default the server's." },
                    "pane": { "type": "integer", "description": "Pane id (from get_layout) to open in; default the focused one." },
                },
                "required": ["pull"],
            },
        },
        {
            "name": "open_link",
            "title": "Open a GitHub page",
            "description": "Show what a github.com (or detente://) link is to in this session's window: an issue, a GitHub Actions run, a commit, a comparison, a file, or a pull request. A run has the buttons with which the user approves a deployment or a release it waits for: open it for them and leave approving to them. Other pages are refused, and, but for an issue or a run, those of a repository no folder on this machine has. Returns as open does.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "e.g. https://github.com/OWNER/NAME/actions/runs/ID" },
                    "repo": { "type": "string", "description": "A directory in the repository; default the server's. When it is of another, the folders the user opened lately are looked in." },
                },
                "required": ["url"],
            },
        },
        {
            "name": "list_pull_requests",
            "title": "List pull requests",
            "description": "List the open pull requests of the repository's GitHub remote that ask for the user's review, and the user's own, most recently updated first (up to 50 each), with checks_state, the combined state of the head commit's checks, when it has any, and in recent those opened in detente lately, open or not, latest first. With query or state it searches all of the repository's instead, as list_issues does: pull_requests, total, and next. Opens nothing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Words to search for, in GitHub's search syntax (e.g. `author:ann label:bug`)." },
                    "state": { "type": "string", "enum": ["open", "closed", "all"], "description": "Defaults to open." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "How many of a search to list; 50 by default." },
                    "after": { "type": "string", "description": "A previous search's next: list the page after it." },
                    "repo": { "type": "string", "description": "A directory in the repository; default the server's." },
                },
            },
        },
        {
            "name": "highlight",
            "title": "Highlight lines",
            "description": "Highlight lines, or with columns a range of characters, of the file a view shows; in a diff view, lines of the new version of path, colored at their line numbers. Returns the highlight id, and in a diff view the path of the file.",
            "inputSchema": { "type": "object", "properties": highlight, "required": ["start_line"] },
        },
        {
            "name": "clear",
            "title": "Clear highlights",
            "description": "Remove one highlight, every highlight of a view, or (with neither) every highlight in this session's window; with `owner`, only those the agent made (`agent`) or the user (`user`): pass `agent` to leave the user's marks alone. The user's highlights of a work tree or a commit are kept between runs, so they go only by id or with owner `user`. Returns how many were removed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "view": { "type": "integer" },
                    "highlight": { "type": "integer" },
                    "owner": { "type": "string", "enum": ["agent", "user"] },
                },
            },
        },
        {
            "name": "get_layout",
            "title": "Read the layout",
            "description": "Read this session's window: its split tree of panes (each with its tabs as view ids and the shown view), what each view shows (repo, path, rev, and shows for one that is neither a file nor a diff: conflicts, issue, settings, graph, tests, or run; unsaved and changed_on_disk as for open), the focused pane, and the side panel (the section in front, hidden when it is folded away).",
            "inputSchema": { "type": "object", "properties": {} },
        },
        {
            "name": "layout",
            "title": "Arrange views",
            "description": "Rearrange this session's window into a split tree, e.g. two files side by side: {\"split\": \"row\", \"children\": [{\"views\": [1]}, {\"views\": [2]}]}. Every open view must be placed exactly once and every pane needs a view. Returns the new layout as get_layout does, but with the repository once, as repo, and at a view only when it is another.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "layout": {
                        "$ref": "#/$defs/layout",
                    },
                },
                "required": ["layout"],
                "$defs": {
                    "layout": {
                        "oneOf": [
                            {
                                "type": "object",
                                "description": "A pane of tabs.",
                                "properties": {
                                    "views": { "type": "array", "items": { "type": "integer" }, "description": "View ids, in tab order." },
                                    "active": { "type": "integer", "description": "The view shown; the first when omitted." },
                                    "pane": { "type": "integer", "description": "An existing pane id to keep." },
                                },
                                "required": ["views"],
                                "additionalProperties": false,
                            },
                            {
                                "type": "object",
                                "description": "A split: row places children side by side, column stacks them.",
                                "properties": {
                                    "split": { "type": "string", "enum": ["row", "column"] },
                                    "children": { "type": "array", "items": { "$ref": "#/$defs/layout" } },
                                },
                                "required": ["split", "children"],
                                "additionalProperties": false,
                            },
                        ],
                    },
                },
            },
        },
        {
            "name": "raise",
            "title": "Raise the window",
            "description": "Bring this session's window to the foreground, e.g. to show the user something while it is behind other windows. When their settings do not allow it, the window asks for attention instead (an urgency hint or dock bounce) and the result has raised: false.",
            "inputSchema": { "type": "object", "properties": {} },
        },
        {
            "name": "set_label",
            "title": "Set the session label",
            "description": "Label the session's window, e.g. after its task: the label starts the window's title, and is the repository's name at first, so set one when other agents work there too. Returns the label and the window, if there is one.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "label": { "type": "string" },
                },
                "required": ["label"],
            },
        },
        {
            "name": "get_selection",
            "title": "Read the user's selection",
            "description": "Read what the user selected in this session's window (before the session opened one, the detente window the user focused last): the view and file, the lines the selection spans (the cursor's line when nothing is selected), and the selected text; unsaved and changed_on_disk as for open. In a diff, `lines` are in `rev` and `base_lines` in `base`; a selection of removed lines only has both in `base`. `columns` are the 1-based characters it starts at in its first line and ends before in its last: always in a code view (the cursor's column when nothing is selected), and in a diff when the user selected text within lines. Use it when the user refers to code they selected or the place their cursor is.",
            "inputSchema": {
                "type": "object",
                "properties": { "view": { "type": "integer", "description": "View id; the focused pane's shown view when omitted." } },
            },
        },
        {
            "name": "close",
            "title": "Close a view",
            "description": "Close a view's tab, and its pane when that was the pane's last tab. A view with unsaved edits by the user is not closed. Returns the new layout as layout does.",
            "inputSchema": {
                "type": "object",
                "properties": { "view": { "type": "integer" } },
                "required": ["view"],
            },
        },
        {
            "name": "ask",
            "title": "Ask the user",
            "description": "Show a question in this session's window, with options to choose one of (or several, with multiple) and optionally a free-text answer. An option with a path shows that code (or with diff, its changes) when the user picks it; one with a patch shows the change it would make. Returns at once, pending, with the question id and `wait`, a shell command: run it in the background, never in the foreground and without polling, so that the user can keep talking to you. It prints the result as JSON when they are done. If they answer in the chat instead, call cancel_question. Statuses: answered (chosen option indexes, from 0, and labels, and any text), dismissed (closed without an answer: do not ask it again), cancelled, pending.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "question": { "type": "string", "description": "The question, in Markdown." },
                    "options": {
                        "type": "array",
                        "description": "One without code to show may be its label alone, as a string.",
                        "items": { "type": "object", "properties": choice, "required": ["label"] },
                    },
                    "multiple": { "type": "boolean", "description": "Allow choosing several options." },
                    "free_text": { "type": "boolean", "description": "Offer a text box for an answer of the user's own." },
                    "timeout_seconds": { "type": "integer", "minimum": 0, "description": "Seconds the call itself waits first, which blocks the chat; default 0." },
                },
                "required": ["question"],
            },
        },
        {
            "name": "await_answer",
            "title": "Wait for an answer",
            "description": "Blocks you, and the chat, until the user answers a pending question or timeout_seconds (default 50) passes: only for when the user asked you to wait, or with 0, which answers at once, to read what get_messages lists. Else run the `wait` of the pending result in the background. Returns as ask does.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "question": { "type": "integer" },
                    "timeout_seconds": { "type": "integer", "minimum": 0, "description": "Default 50." },
                },
                "required": ["question"],
            },
        },
        {
            "name": "cancel_question",
            "title": "Cancel a question",
            "description": "Take a pending question off the window. Returns where it stands: cancelled, with any text the user had typed, or the answer if the user answered first.",
            "inputSchema": {
                "type": "object",
                "properties": { "question": { "type": "integer" } },
                "required": ["question"],
            },
        },
        {
            "name": "tour",
            "title": "Walk the user through code",
            "description": "Walk the user through ordered steps in this session's window, e.g. to present a review or explain a code path. Each step shows a file at lines, or with diff the file's changes (in the list of all changed files) at those lines, beside a Markdown note. The user moves with next and back, may agree with or dismiss each step and comment on it, and finishes the tour. Returns at once, pending, with the tour id and `wait`, a shell command: run it in the background, never in the foreground and without polling, so that the user can keep talking to you. It prints the result as JSON when they are done. A question of theirs about a step does not end it: answer and leave it open, and call cancel_tour only when they are done with it. The result has the status (pending, done, ended: the user ended it before the last step, cancelled), the step shown (0-based), and each step's reaction (seen, when the user was shown it, verdict agree or dismiss, comment).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "note": { "type": "string", "description": "What to say about this step, in Markdown." },
                                "path": { "type": "string", "description": "File, as for open (PATH:START-END works)." },
                                "rev": { "type": "string", "description": "Revision; the work tree when omitted." },
                                "repo": { "type": "string" },
                                "start_line": { "type": "integer", "minimum": 1 },
                                "end_line": { "type": "integer", "minimum": 1 },
                                "diff": { "type": "boolean", "description": "Show the file's changes from base to rev; lines are in the new version." },
                                "base": { "type": "string", "description": "Compare from this revision, as for open_diff (`main...` for a branch's changes); implies diff. Without it, only uncommitted changes count." },
                                "pull": pull_place,
                                "highlights": step_highlights,
                            },
                            "required": ["note", "path"],
                        },
                    },
                    "timeout_seconds": { "type": "integer", "minimum": 0, "description": "Seconds the call itself waits first, which blocks the chat; default 0." },
                },
                "required": ["steps"],
            },
        },
        {
            "name": "await_tour",
            "title": "Wait for a tour",
            "description": "Blocks you, and the chat, until the user finishes a pending tour or timeout_seconds (default 50) passes: only for when the user asked you to wait, or with 0, which answers at once with the step they are at and their reactions so far. Else run the `wait` of the pending result in the background. Returns as tour does.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tour": { "type": "integer" },
                    "timeout_seconds": { "type": "integer", "minimum": 0 },
                },
                "required": ["tour"],
            },
        },
        {
            "name": "cancel_tour",
            "title": "Cancel a tour",
            "description": "Take a pending tour off the window. Returns where it stands, with the reactions so far.",
            "inputSchema": {
                "type": "object",
                "properties": { "tour": { "type": "integer" } },
                "required": ["tour"],
            },
        },
        {
            "name": "tour_findings",
            "title": "Walk the user through the findings",
            "description": "Start a tour of this session's open findings, but for those sent to you to fix, most severe first: each step shows a finding's code beside its title and body. Agreeing with a step accepts its finding, dismissing it dismisses the finding, and the step's comment is the finding's comment, so list_findings reads the triage afterwards. Each reaction in the result names its finding. Returns as tour does, at once with `wait` to run in the background; await_tour and cancel_tour take the tour id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "timeout_seconds": { "type": "integer", "minimum": 0, "description": "Seconds the call itself waits first, which blocks the chat; default 0." },
                },
            },
        },
        {
            "name": "add_findings",
            "title": "Add review findings",
            "description": "Add findings (e.g. from a code review) to the findings list in this session's window, each about a file at lines, or with diff the file's changes at those lines. The user selects a finding to see its code, and accepts or dismisses it with an optional comment; read that with list_findings. On a later round leave out what is listed there, dismissed ones too. Returns the ids of those added, in order, their count, and `wait`: tell the user to tick the ones to act on and press Ask the agent to fix, and run it in the background; it exits when they do.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "findings": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "severity": { "type": "string", "enum": ["high", "medium", "low"], "description": "Default medium." },
                                "title": { "type": "string", "description": "One line." },
                                "body": { "type": "string", "description": "Details, in Markdown." },
                                "path": { "type": "string", "description": "File, as for open (PATH:START-END works)." },
                                "rev": { "type": "string", "description": "Revision; the work tree when omitted." },
                                "repo": { "type": "string" },
                                "start_line": { "type": "integer", "minimum": 1 },
                                "end_line": { "type": "integer", "minimum": 1 },
                                "diff": { "type": "boolean", "description": "Show the file's changes from base to rev; lines are in the new version." },
                                "base": { "type": "string", "description": "Compare from this revision, as for open_diff (`main...` for a branch's changes); implies diff. Without it, only uncommitted changes count." },
                                "pull": pull_place,
                            },
                            "required": ["title", "path"],
                        },
                    },
                },
                "required": ["findings"],
            },
        },
        {
            "name": "update_finding",
            "title": "Change a finding",
            "description": "Change a finding's severity, title, or body, or the lines it is about; the user's triage stays. With status fixed, mark it as fixed: it stays in the list, struck through, with note under it, so do this rather than remove it. Lines of the work tree follow the edits to their file by themselves. Returns the finding.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "finding": { "type": "integer" },
                    "severity": { "type": "string", "enum": ["high", "medium", "low"] },
                    "title": { "type": "string" },
                    "body": { "type": "string" },
                    "start_line": { "type": "integer", "minimum": 1 },
                    "end_line": { "type": "integer", "minimum": 1 },
                    "status": { "type": "string", "enum": ["fixed"], "description": "Once you fixed it." },
                    "note": { "type": "string", "description": "With status, what you did, in Markdown." },
                },
                "required": ["finding"],
            },
        },
        {
            "name": "list_findings",
            "title": "Read the findings",
            "description": "Read this session's findings with the user's triage: status open, accepted (the user ticked it to act on), dismissed (not an issue), or fixed (as you marked it with update_finding, with your note), comment, the user's note to you about it, and sent, set once the user pressed Ask the agent to fix: fix those with it that are open (sending clears the tick), while on a dismissed one it only says that you were given their note.",
            "inputSchema": { "type": "object", "properties": {} },
        },
    ]);
    // In a second list: one is past `json!`'s recursion limit.
    let views = json!([
        {
            "name": "remove_findings",
            "title": "Remove findings",
            "description": "Remove findings from this session's list, e.g. ones you withdraw (mark those you fixed with update_finding instead). Returns the ids left and their count. Removes none when an id is not there.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ids": { "type": "array", "items": { "type": "integer" } },
                },
                "required": ["ids"],
            },
        },
        {
            "name": "focus",
            "title": "Focus a view",
            "description": "Show a view in its pane and focus it, or focus a pane (showing its shown view). Returns the new layout as layout does, and held as open does.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "view": { "type": "integer" },
                    "pane": { "type": "integer", "description": "Used when view is omitted." },
                },
            },
        },
        {
            "name": "scroll",
            "title": "Scroll a view",
            "description": "Scroll a view to lines without highlighting them: of its file, in a diff of the shown file's new version, and among conflicts to the one that has them. Where a view has several files, path chooses the one shown, with or without lines. Needs start_line or path. Returns the new layout as layout does, and held as open does.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "view": { "type": "integer" },
                    "start_line": { "type": "integer", "minimum": 1 },
                    "end_line": { "type": "integer", "minimum": 1 },
                    "path": { "type": "string", "description": "A changed file of a diff view to show, absolute or relative to the server's directory." },
                },
                "required": ["view"],
            },
        },
        {
            "name": "get_visible",
            "title": "Read what is in view",
            "description": "Read what each pane of this session's window shows: the pane, its shown view and file (unsaved and changed_on_disk as for open), and the lines in view (in a diff, of the shown file's new version; its old version when only removed lines are). Use it to see what the user is looking at.",
            "inputSchema": { "type": "object", "properties": {} },
        },
        {
            "name": "get_messages",
            "title": "Read the user's messages",
            "description": "Read and clear the messages the user sent from this session's window and, when no other agent is connected, from windows that are no agent's, oldest first: each a note and the selection when it was written, as get_selection gives it. The user sends them from the window's side panel (ctrl-alt-m, or cmd-alt-m on macOS), and as comments on lines of a diff that is no pull request's. Call it when the user says they sent something from detente. asked lists the questions, tours, and patches of this session the user has yet to decide (pending) and those they decided whose result you have not read, each with read, the call that reads it: use it when you lost track of them, e.g. after your context was compacted. To hear of messages as they are sent, run `detente wait message --window W` in the background whenever you end your turn, call this when it ends, and run it again.",
            "inputSchema": { "type": "object", "properties": {} },
        },
        {
            "name": "propose_patch",
            "title": "Propose a patch",
            "description": "Show changes to files to the user as a diff view without applying them, with Accept and Reject in the window's side panel. Give edits, or a patch, which can also make, delete, and rename files. Accepting applies it with git apply. Returns at once, pending, with the proposal id and `wait`, a shell command: run it in the background, never in the foreground and without polling, so that the user can keep talking to you. It prints the result as JSON when they are done. If they answer in the chat instead, call cancel_patch. Statuses: accepted, rejected, cancelled, pending, and failed: the user accepted it and it could not be applied, as error says. That is told once, and the patch stays open: when the error is about unsaved edits it still fits, so run `wait` again, and they save and accept it. Otherwise call cancel_patch and propose one that fits the files as they are now. unsaved in the pending result lists files of it with such edits: ask the user to save them first. edited is the patch as the user edited it before deciding, when they did (an accepted patch was applied as edited); files lists the files of an accepted patch the user chose to apply, when not all of them; note is what they said rejecting it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "edits": {
                        "type": "array",
                        "description": "The changes, those of one file made in turn; in place of patch.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string", "description": "Absolute, or relative to `repo`." },
                                "old": { "type": "string", "description": "Text of the file, also of several lines, exactly as it is there. The file must have it once: give more of what is around it otherwise." },
                                "new": { "type": "string", "description": "What it becomes; empty to remove it." },
                            },
                            "required": ["path", "old", "new"],
                        },
                    },
                    "patch": { "type": "string", "description": "A unified diff against the work tree, as git diff prints it from the repository root; in place of edits." },
                    "title": { "type": "string", "description": "What the patch does, shown above Accept." },
                    "repo": { "type": "string", "description": "The repository directory; default the server's." },
                    "timeout_seconds": { "type": "integer", "minimum": 0 },
                },
            },
        },
        {
            "name": "await_patch",
            "title": "Wait for a patch decision",
            "description": "Blocks you, and the chat, until the user accepts or rejects a proposed patch or timeout_seconds (default 50) passes: only for when the user asked you to wait, or with 0, as for await_answer. Else run the `wait` of the pending result in the background. Returns as propose_patch does.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "proposal": { "type": "integer", "description": "The proposal's id. `patch` is taken for it too." },
                    "timeout_seconds": { "type": "integer", "minimum": 0 },
                },
                "required": ["proposal"],
            },
        },
        {
            "name": "cancel_patch",
            "title": "Withdraw a patch",
            "description": "Withdraw a proposed patch the user has not decided on, closing its diff.",
            "inputSchema": {
                "type": "object",
                "properties": { "proposal": { "type": "integer", "description": "The proposal's id. `patch` is taken for it too." } },
                "required": ["proposal"],
            },
        },
        {
            "name": "annotate",
            "title": "Annotate lines",
            "description": "Highlight lines of the file a view shows with a Markdown note, drawn below them. In a diff view the lines are of the new version of path. Returns the highlight id, and in a diff view the path of the file; clear removes it.",
            "inputSchema": { "type": "object", "properties": annotate, "required": ["start_line", "note"] },
        },
        {
            "name": "list_highlights",
            "title": "Read the highlights",
            "description": "Read the highlights and annotations in this session's window, by view then id: each with its id, view, file, lines, columns (when not whole lines), style, owner, and note. Those with owner `user` are lines the user marked in the window (alt-h, or cmd-ctrl-h on macOS) to point at them; the rest are `agent`. Those a tour or the lines of an open placed are listed too; clear removes one by its id.",
            "inputSchema": { "type": "object", "properties": {} },
        },
    ]);
    let mut all = tools.as_array().cloned().unwrap_or_default();
    // After list_pull_requests, apart from the list for `json!`'s recursion limit.
    let at = all
        .iter()
        .position(|t| t["name"] == "list_pull_requests")
        .map_or(all.len(), |i| i + 1);
    let [
        definition,
        references,
        hover,
        implementations,
        type_definition,
        callers,
    ] = language;
    all.splice(
        at..at,
        [
            definition,
            references,
            hover,
            implementations,
            type_definition,
            callers,
            diagnostics,
            list_issues,
            get_issue,
            get_checks,
            get_check_log,
            get_pull_request,
            draft_pull_request,
        ],
    );
    all.push(review_findings);
    let mut comment = json!({
        "path": { "type": "string", "description": "A file the pull request changes, absolute or relative to `repo`." },
        "side": { "type": "string", "enum": ["left", "right"], "description": "left for lines the pull request removed or had before it, numbered as in the old version; right, for lines of the new version, when omitted." },
        "body": { "type": "string", "description": "The comment, in Markdown; a ```suggestion block proposes replacing the lines (of the new version)." },
    });
    for (key, value) in lines.as_object().into_iter().flatten() {
        comment[key] = value.clone();
    }
    all.push(json!({
        "name": "add_review_comments",
        "title": "Add comments to the review",
        "description": "Add comments to the pending GitHub review of a pull request the window shows (starting a review when there is none), each on lines of a file the pull request changes, or without start_line on the whole file. Nothing is published until the review is submitted (submit_review, when the user asks). Returns the pull request, how many comments are being sent, and how many the review already had; get_review then tells which of them GitHub took (it refuses lines outside the diff).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "comments": {
                    "type": "array",
                    "minItems": 1,
                    "items": { "type": "object", "properties": comment, "required": ["path", "body"] },
                },
                "pull": { "type": "integer", "description": "Its number; default the one in front." },
                "repo": { "type": "string", "description": "Directory relative paths start from; default the server's." },
            },
            "required": ["comments"],
        },
    }));
    all.push(json!({
        "name": "mark_reviewed",
        "title": "Mark the work tree reviewed",
        "description": "Record a review snapshot of the repository's work tree: a commit of its files (untracked ones included, ignored ones not), kept under refs/worktree/detente/reviewed. Nothing in the work tree or index changes. Afterwards open_diff with base \"reviewed\" shows what changed since. Call it when the user has looked at the changes so far. Returns the snapshot's commit and the previous one.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "repo": { "type": "string", "description": "A directory in the repository; default the server's." },
            },
        },
    }));
    all.push(json!({
        "name": "get_status",
        "title": "Read what is changed and staged",
        "description": "Read the state of a repository's work tree: the branch checked out, its upstream and how many commits it is ahead and behind (`upstream_gone` when it was deleted), the operation in progress (a merge, a rebase), and each changed file with its change (added, modified, deleted, untracked, unmerged) and how much of it is staged (no, part, all, conflict). A renamed file is listed as one deleted and one added. A file the user edited in a window without saving has unsaved, and changed_on_disk, as for open; one with nothing else changed is unchanged.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "repo": { "type": "string", "description": "A directory in the repository; default the server's." },
            },
        },
    }));
    let mut stage = json!({
        "paths": {
            "type": "array",
            "minItems": 1,
            "items": { "type": "string" },
            "description": "Changed files, and directories for every changed file in them (\".\" for all). Untracked and deleted files count as changed.",
        },
        "unstage": { "type": "boolean", "description": "Take them out of the index instead. The work tree stays as it is." },
        "repo": { "type": "string", "description": "A directory in the repository, which paths are relative to; default the server's." },
    });
    let at = json!({
        "start_line": { "type": "integer", "minimum": 1, "description": "With one path: stage only the changes touching these lines of the file as the work tree has it, each change whole. Lines removed count as touching the lines around them." },
        "end_line": { "type": "integer", "minimum": 1 },
    });
    for (key, value) in at.as_object().into_iter().flatten() {
        stage[key] = value.clone();
    }
    all.push(json!({
        "name": "stage",
        "title": "Stage changes",
        "description": "Stage changed files, or the changes at lines of one file (what `git add -p` does by hand), or take them out of the index with unstage. The user sees what is staged in the work tree's diff. Returns the status as get_status does. Nothing is staged when a path has no changes or a conflict.",
        "inputSchema": { "type": "object", "properties": stage, "required": ["paths"] },
    }));
    all.push(json!({
        "name": "commit",
        "title": "Commit what is staged",
        "description": "Commit what is staged, with the user's own git configuration (author, signing, hooks), and list it in the activity of this session's window, where the user can open what it changed. Commit when the user asked for commits, as with git itself. Returns the commit and its subject.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "message": { "type": "string", "description": "The commit message: a subject line, then optionally a blank line and a body." },
                "amend": { "type": "boolean", "description": "Replace the last commit, with this message." },
                "repo": { "type": "string", "description": "A directory in the repository; default the server's." },
            },
            "required": ["message"],
        },
    }));
    all.push(json!({
        "name": "get_review",
        "title": "Read the pending review",
        "description": "Read the pending GitHub review of a pull request the window shows: whether a comment or review is still being sent, the review's comments (id, path, side, lines, body), and the error when GitHub refused the last change. Call it after add_review_comments or review_findings, once sending is false, to see which comments GitHub took. An empty list with no error means there is no pending review, or the user submitted or discarded it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "pull": { "type": "integer", "description": "Its number; default the one in front." },
            },
        },
    }));
    all.push(json!({
        "name": "remove_review_comment",
        "title": "Remove a comment from the review",
        "description": "Remove a comment from the pending GitHub review of a pull request the window shows, such as one you added that turned out wrong. The review holds the user's own comments too: remove those only when the user asks. Returns the review's state as that is sent; call get_review until sending is false to see whether GitHub took it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "comment": { "type": "string", "description": "The comment's id, from get_review." },
                "pull": { "type": "integer", "description": "Its number; default the one in front." },
            },
            "required": ["comment"],
        },
    }));
    all.push(json!({
        "name": "submit_review",
        "title": "Submit the review",
        "description": "Submit the pending GitHub review of a pull request the window shows, publishing its comments, as a comment, an approval, or a request for changes (starting a review when there is none). This posts to GitHub as the user: call it only when the user asked for the review to be submitted. Returns the review's state as it is sent; call get_review until sending is false: an empty list with no error means GitHub took it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "event": { "type": "string", "enum": ["comment", "approve", "request_changes"] },
                "body": { "type": "string", "description": "The review's summary, in Markdown, in place of the text in the window's summary box." },
                "pull": { "type": "integer", "description": "Its number; default the one in front." },
            },
            "required": ["event"],
        },
    }));
    all.push(json!({
        "name": "get_threads",
        "title": "Read the review threads",
        "description": "Read the unresolved review threads of a pull request the window shows, as the window has them (left_out counts the resolved ones, which all gives too): each thread's id, path, side (left for old lines, right for new), line and start_line on that side at the head (null when outdated), original_line, resolved, outdated, and comments (author, Markdown body, pending when in the user's pending review). Also whether a change is still being sent and the error when GitHub refused the last one. Use a thread's id with reply_to_thread and resolve_thread.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "pull": { "type": "integer", "description": "Its number; default the one in front." },
                "all": { "type": "boolean", "description": "The resolved threads too." },
            },
        },
    }));
    all.push(json!({
        "name": "reply_to_thread",
        "title": "Reply to a review thread",
        "description": "Add a reply to a review thread of a pull request the window shows, in the pending GitHub review (starting a review when there is none). Nothing is published until the review is submitted (submit_review, when the user asks). Returns the pending review as it is sent; call get_review or get_threads until sending is false to see whether GitHub took it.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "thread": { "type": "string", "description": "The thread's id, from get_threads." },
                "body": { "type": "string", "description": "The reply, in Markdown." },
                "pull": { "type": "integer", "description": "Its number; default the one in front." },
            },
            "required": ["thread", "body"],
        },
    }));
    all.push(json!({
        "name": "resolve_thread",
        "title": "Resolve a review thread",
        "description": "Resolve a review thread of a pull request the window shows, or unresolve it with resolved false. This changes the thread on GitHub at once, as the user: resolve threads only when the user asks, or when the user agreed that the change fixed them. Returns the thread as it is sent; when GitHub refuses, it goes back and get_threads reports the error.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "thread": { "type": "string", "description": "The thread's id, from get_threads." },
                "resolved": { "type": "boolean", "description": "false to unresolve; true when omitted." },
                "pull": { "type": "integer", "description": "Its number; default the one in front." },
            },
            "required": ["thread"],
        },
    }));
    all.push(json!({
        "name": "get_conflicts",
        "title": "Read the conflicts",
        "description": "Read the unmerged files of a merge, rebase, cherry-pick, or revert stopped on conflicts, from the repository's conflict tab, opening one in the session's window when none is open, and showing it when it is behind another tab there. Returns the operation, how many conflicts are open, and for each file its path, whether the window wrote and staged it, and its conflicts: number (from 0), line (where it starts in the result, 1-based; a place of an option, tour step, or finding in a file with conflicts is such a line, and opens the conflict that has it), state (open, or what settled it: a take of resolve_conflict, or text), by (agent or user: who settled it), note (why, as given to resolve_conflict), and the ours, base, and theirs text, with the result of a settled one (the texts of settled ones only with settled: true). A file or block both sides added has a conflict, with an empty base, for each place the two differ, not one for all of it. Files that are not a text merge (deleted on one side, binary, a link or submodule) are listed under other with the reason.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "settled": { "type": "boolean", "description": "The texts of settled conflicts too." },
                "repo": { "type": "string", "description": "A directory in the repository; default the server's." },
            },
        },
    }));
    all.push(json!({
        "name": "resolve_conflict",
        "title": "Settle a conflict",
        "description": "Settle a conflict in the repository's conflict tab, as the user would there, for the user to review: with take (a side, both sides in either order, the merge base, the magic wand's word-by-word merge, or open to reopen it), or with text as its result. Nothing is written to the file until it is marked resolved, by the user in the window or with mark_resolved. A file listed under other (not a text merge) has one conflict, 0, settled with take ours or theirs: that side's version, or its deletion, is kept and staged at once. One the user settled is refused: ask them, then pass replace. Returns the conflict as get_conflicts gives it, without its texts (but for the wand's result), and how many are open in the file (open_in_file) and in all (open). When the user settles it otherwise later, a get_messages note says so, and `detente wait message` ends.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "The unmerged file, absolute or relative to `repo`." },
                "conflict": { "type": "integer", "description": "The conflict's number in the file, from get_conflicts." },
                "take": { "type": "string", "enum": ["ours", "theirs", "ours_then_theirs", "theirs_then_ours", "base", "wand", "open"] },
                "text": { "type": "string", "description": "The conflict's result instead of take: whole lines, without markers." },
                "replace": { "type": "boolean", "description": "Replace what the user settled it with." },
                "note": { "type": "string", "description": "Why it is settled so, shown under the result for the user." },
                "repo": { "type": "string", "description": "A directory in the repository; default the server's." },
            },
            "required": ["path", "conflict"],
        },
    }));
    all.push(json!({
        "name": "mark_resolved",
        "title": "Mark a file resolved",
        "description": "Mark an unmerged file resolved in the repository's conflict tab, as the user would there: write the result settled in the window to the file and stage it (git add). Call it once the user has reviewed the file's resolutions, or asked you to. A file edited outside the window, and a result with a conflict marker left in it, is written only when marked a second time (ask the user first); one already added with git is left as it is. Returns how many conflicts are open in all, and the status.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "The unmerged file, absolute or relative to `repo`." },
                "repo": { "type": "string", "description": "A directory in the repository; default the server's." },
            },
            "required": ["path"],
        },
    }));
    all.push(json!({
        "name": "step_operation",
        "title": "Continue, skip, or abort",
        "description": "Continue, skip, or abort the merge, rebase, cherry-pick, revert, or git am in progress, as the conflict tab's toolbar does. continue first writes and stages every settled file, also those not marked resolved, and commits them: call it once the user has looked at the resolutions. It needs no open conflicts; skip and abort lose the resolutions, so call them only when the user asks. Answers once the git command ends, or after a minute with running true (then call get_conflicts until it is false; get_messages says what the user changed of those you settled), with the conflicts as get_conflicts gives them: read the status, and the conflicts of a later commit the operation stopped on.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "step": { "type": "string", "enum": ["continue", "skip", "abort"] },
                "repo": { "type": "string", "description": "A directory in the repository; default the server's." },
            },
            "required": ["step"],
        },
    }));
    all.extend(views.as_array().cloned().unwrap_or_default());
    Value::Array(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::process::Command as Std;

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let ok = Std::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success();
        assert!(ok);
        dir
    }

    /// A stand-in app: opens in window `window` (or 5 for a new one), refusing window 9.
    fn app(
        sent: &RefCell<Vec<(Target, Command)>>,
    ) -> impl FnMut(Target, Command) -> io::Result<Result<Outcome, String>> + '_ {
        // Questions are answered on the third check.
        let mut checks = 0;
        let mut advised = false;
        move |target, command| {
            // Answered at once, as a check of it.
            let command = match command {
                Command::Await { check, .. } => *check,
                Command::Advise => {
                    let first = !std::mem::replace(&mut advised, true);
                    return Ok(Ok(Outcome::Advised { first }));
                }
                // Follows each window made: left out of what a tool sent.
                Command::DescribeSession { label: None, .. } => {
                    return Ok(Ok(Outcome::Session { window: None }));
                }
                command => command,
            };
            sent.borrow_mut().push((target, command.clone()));
            Ok(match (target, command) {
                (Target::Window(9), _) => Err("no window 9".into()),
                (target, Command::Ask { .. }) => Ok(Outcome::Asked {
                    window: match target {
                        Target::Window(id) => id,
                        _ => 5,
                    },
                    question: 7,
                }),
                (_, Command::GetAnswer { question }) => {
                    checks += 1;
                    let answer = match checks {
                        ..3 => command::Answer::Pending,
                        _ => command::Answer::Answered {
                            chosen: vec![1],
                            labels: vec!["b".into()],
                            text: None,
                        },
                    };
                    Ok(Outcome::Answer { question, answer })
                }
                (target, Command::DraftPull { .. }) => Ok(Outcome::Drafted {
                    window: match target {
                        Target::Window(id) => id,
                        _ => 5,
                    },
                }),
                (target, Command::ProposePatch { .. }) => Ok(Outcome::Proposed {
                    window: match target {
                        Target::Window(id) => id,
                        _ => 5,
                    },
                    proposal: 4,
                    view: 1,
                }),
                (_, Command::GetProposal { proposal }) => {
                    checks += 1;
                    Ok(Outcome::Proposal {
                        proposal,
                        status: match checks {
                            ..2 => command::ProposalStatus::Pending,
                            _ => command::ProposalStatus::Accepted,
                        },
                        error: None,
                        edited: None,
                        note: None,
                        files: None,
                    })
                }
                (_, Command::CancelProposal { proposal }) => Ok(Outcome::Proposal {
                    proposal,
                    status: command::ProposalStatus::Cancelled,
                    error: None,
                    edited: None,
                    note: None,
                    files: None,
                }),
                (target, Command::Tour { .. } | Command::TourFindings) => {
                    Ok(Outcome::TourStarted {
                        window: match target {
                            Target::Window(id) => id,
                            _ => 5,
                        },
                        tour: 3,
                    })
                }
                (_, Command::GetTour { tour }) => {
                    checks += 1;
                    Ok(Outcome::Tour {
                        tour,
                        status: match checks {
                            ..2 => command::TourStatus::Pending,
                            _ => command::TourStatus::Done,
                        },
                        step: 1,
                        reactions: vec![
                            command::Reaction {
                                finding: Some(4),
                                seen: true,
                                verdict: Some(command::Verdict::Agree),
                                comment: None,
                            },
                            command::Reaction::default(),
                        ],
                    })
                }
                (_, Command::CancelTour { tour }) => Ok(Outcome::Tour {
                    tour,
                    status: command::TourStatus::Cancelled,
                    step: 0,
                    reactions: Vec::new(),
                }),
                (_, Command::CancelQuestion { question }) => Ok(Outcome::Answer {
                    question,
                    answer: command::Answer::Cancelled { text: None },
                }),
                (target, Command::Open { lines, .. }) => Ok(Outcome::Opened {
                    window: match target {
                        Target::Window(id) => id,
                        _ => 5,
                    },
                    view: 1,
                    highlight: lines.map(|_| 2),
                    held: false,
                    edits: Default::default(),
                }),
                (target, Command::OpenPr { .. } | Command::Follow { .. }) => Ok(Outcome::Opened {
                    window: match target {
                        Target::Window(id) => id,
                        _ => 5,
                    },
                    view: 6,
                    highlight: None,
                    held: false,
                    edits: Default::default(),
                }),
                (target, Command::OpenDiff { lines, .. }) => Ok(Outcome::Opened {
                    window: match target {
                        Target::Window(id) => id,
                        _ => 5,
                    },
                    view: 4,
                    highlight: lines.map(|_| 2),
                    held: false,
                    edits: Default::default(),
                }),
                (target, Command::AddFindings { findings }) => Ok(Outcome::Findings {
                    window: match target {
                        Target::Window(id) => id,
                        _ => 5,
                    },
                    findings: findings
                        .into_iter()
                        .zip(1..)
                        .map(|(finding, id)| command::FindingState {
                            id,
                            finding,
                            status: command::Triage::Open,
                            note: None,
                            comment: None,
                            in_review: false,
                            sent: false,
                        })
                        .collect(),
                }),
                (Target::Window(window), Command::ListFindings) => Ok(Outcome::Findings {
                    window,
                    findings: Vec::new(),
                }),
                (Target::Window(window), Command::ReviewFindings) => {
                    Ok(Outcome::ReviewingFindings {
                        window,
                        findings: vec![2],
                        refused: Vec::new(),
                    })
                }
                (Target::Window(window), Command::AddReviewComments { pull, comments }) => {
                    Ok(Outcome::Reviewing {
                        window,
                        pull: pull.unwrap_or(12),
                        sending: comments.len(),
                        pending: 0,
                    })
                }
                (Target::Window(window), Command::Committed { .. }) => {
                    Ok(Outcome::Recorded { window })
                }
                (_, Command::MarkReviewed { .. }) => Ok(Outcome::Snapshot {
                    commit: "abc".into(),
                    previous: None,
                }),
                (_, Command::UnsavedFiles { .. }) => Ok(Outcome::UnsavedFiles {
                    files: vec![command::UnsavedFile {
                        path: "edited.rs".into(),
                        edits: command::Unsaved {
                            unsaved: true,
                            changed_on_disk: false,
                        },
                    }],
                }),
                (Target::Window(window), Command::GetReview { pull }) => Ok(Outcome::Review {
                    window,
                    pull: pull.unwrap_or(12),
                    sending: false,
                    comments: Vec::new(),
                    error: Some("no".into()),
                }),
                (Target::Window(window), Command::SubmitReview { pull, .. }) => {
                    Ok(Outcome::Review {
                        window,
                        pull: pull.unwrap_or(12),
                        sending: true,
                        comments: Vec::new(),
                        error: None,
                    })
                }
                (
                    target,
                    Command::ResolveConflict { path, .. } | Command::MarkResolved { path, .. },
                ) => Ok(Outcome::Settled {
                    window: match target {
                        Target::Window(id) => Some(id),
                        _ => Some(5),
                    },
                    path,
                    conflict: None,
                    open_in_file: 0,
                    open: 1,
                    status: "1 conflict left".into(),
                }),
                (target, Command::GetConflicts { repo }) => Ok(Outcome::Conflicts {
                    window: match target {
                        Target::Window(id) => Some(id),
                        _ => Some(5),
                    },
                    repo,
                    operation: Some("merge".into()),
                    open: 1,
                    files: Vec::new(),
                    other: Vec::new(),
                    status: "1 conflict left".into(),
                    running: false,
                }),
                (_, Command::StepOperation { repo, .. }) => Ok(Outcome::Conflicts {
                    window: None,
                    repo,
                    operation: Some("merge".into()),
                    open: 0,
                    files: Vec::new(),
                    other: Vec::new(),
                    status: "merge: running...".into(),
                    running: true,
                }),
                (
                    Target::Window(window),
                    Command::ReplyToThread { pull, .. } | Command::RemoveReviewComment { pull, .. },
                ) => Ok(Outcome::Review {
                    window,
                    pull: pull.unwrap_or(12),
                    sending: true,
                    comments: Vec::new(),
                    error: None,
                }),
                (
                    Target::Window(window),
                    Command::GetThreads { pull } | Command::ResolveThread { pull, .. },
                ) => Ok(Outcome::Threads {
                    window,
                    pull: pull.unwrap_or(12),
                    sending: false,
                    threads: Vec::new(),
                    error: None,
                }),
                (_, Command::UpdateFinding { finding, .. }) => Err(format!("no finding {finding}")),
                (_, Command::Highlight { .. }) => Ok(Outcome::Highlighted {
                    highlight: 3,
                    path: None,
                }),
                (_, Command::Annotate { .. }) => Ok(Outcome::Highlighted {
                    highlight: 3,
                    path: None,
                }),
                (_, Command::Clear { .. }) => Ok(Outcome::Cleared { count: 1 }),
                (Target::Window(window), Command::ListHighlights) => Ok(Outcome::Highlights {
                    window,
                    highlights: vec![command::Highlighted {
                        highlight: 3,
                        view: 1,
                        path: "a.rs".into(),
                        lines: Lines { start: 2, end: 3 },
                        columns: None,
                        style: Style::Info,
                        owner: command::Owner::User,
                        note: Some("why".into()),
                    }],
                }),
                (Target::Window(window), Command::SetLayout { layout }) => Ok(Outcome::Layout {
                    window,
                    layout,
                    views: Vec::new(),
                    focused: 1,
                    side: None,
                    held: false,
                }),
                (_, Command::FindView { path }) => match path.ends_with("a.rs") {
                    true => Ok(Outcome::Found { view: 1 }),
                    false => Err("no view shows it".into()),
                },
                (Target::Window(window), Command::GetLayout) => Ok(Outcome::Layout {
                    window,
                    layout: Layout::Pane(command::Pane {
                        pane: Some(1),
                        views: Vec::new(),
                        active: None,
                    }),
                    views: Vec::new(),
                    focused: 1,
                    side: None,
                    held: false,
                }),
                (Target::Window(window), Command::Raise) => Ok(Outcome::Raised {
                    window,
                    raised: true,
                }),
                (Target::Window(window), Command::Close { view }) => Ok(Outcome::Layout {
                    window,
                    layout: Layout::Pane(command::Pane {
                        pane: Some(1),
                        views: vec![view + 1],
                        active: Some(view + 1),
                    }),
                    views: Vec::new(),
                    focused: 1,
                    side: None,
                    held: false,
                }),
                (
                    Target::Window(window),
                    Command::Focus {
                        view: Some(view), ..
                    }
                    | Command::Scroll { view, .. },
                ) => Ok(Outcome::Layout {
                    window,
                    layout: Layout::Pane(command::Pane {
                        pane: Some(1),
                        views: vec![view],
                        active: Some(view),
                    }),
                    views: Vec::new(),
                    focused: 1,
                    side: None,
                    held: false,
                }),
                (Target::Window(window), Command::GetVisible) => Ok(Outcome::Visible {
                    window,
                    panes: vec![command::Visible {
                        pane: 1,
                        view: command::ViewInfo {
                            view: 1,
                            repo: "/r".into(),
                            path: "a.rs".into(),
                            rev: None,
                            base: None,
                            agent: false,
                            shows: None,
                            edits: Default::default(),
                        },
                        lines: Some(Lines { start: 1, end: 40 }),
                    }],
                }),
                (target, Command::GetMessages) => Ok(Outcome::Messages {
                    window: match target {
                        Target::Window(id) => id,
                        _ => 6,
                    },
                    messages: vec![command::Message {
                        note: "why?".into(),
                        selection: None,
                    }],
                    asked: match target {
                        Target::Window(_) => vec![command::AskedItem {
                            kind: command::AskedKind::Question,
                            id: 1,
                            title: "Which?".into(),
                            pending: true,
                        }],
                        _ => Vec::new(),
                    },
                }),
                (target, Command::GetSelection { view }) => Ok(Outcome::Selection {
                    window: match target {
                        Target::Window(id) => id,
                        _ => 6,
                    },
                    selection: command::Selected {
                        view: command::ViewInfo {
                            view: view.unwrap_or(1),
                            repo: "/r".into(),
                            path: "a.rs".into(),
                            rev: None,
                            base: None,
                            agent: false,
                            shows: None,
                            edits: Default::default(),
                        },
                        lines: Lines { start: 2, end: 3 },
                        base_lines: None,
                        columns: Some(command::Columns { start: 1, end: 6 }),
                        text: "two\nthree".into(),
                    },
                }),
                (Target::Window(window), Command::DescribeSession { .. }) => Ok(Outcome::Session {
                    window: Some(window),
                }),
                (_, Command::Symbol { .. }) => Ok(Outcome::Places {
                    places: Vec::new(),
                    indexing: None,
                    by_name: false,
                }),
                (_, Command::Diagnostics { .. }) => Ok(Outcome::Diagnostics {
                    diagnostics: Vec::new(),
                    indexing: None,
                }),
                (
                    _,
                    Command::Ping
                    | Command::Start { .. }
                    | Command::GetLayout
                    | Command::ListFindings
                    | Command::ListHighlights
                    | Command::ReviewFindings
                    | Command::AddReviewComments { .. }
                    | Command::GetReview { .. }
                    | Command::RemoveReviewComment { .. }
                    | Command::SubmitReview { .. }
                    | Command::GetThreads { .. }
                    | Command::ReplyToThread { .. }
                    | Command::ResolveThread { .. }
                    | Command::SetLayout { .. }
                    | Command::Raise
                    | Command::Focus { .. }
                    | Command::Scroll { .. }
                    | Command::GetVisible
                    | Command::Close { .. }
                    | Command::DescribeSession { .. }
                    | Command::LeftWindow { .. }
                    | Command::SessionWindow { .. }
                    | Command::SessionsIn { .. }
                    | Command::EndSession { .. }
                    | Command::CountMessages
                    | Command::RemoveFindings { .. }
                    | Command::Advise
                    | Command::Committed { .. }
                    | Command::Await { .. },
                ) => Err("unexpected".into()),
            })
        }
    }

    fn call(server: &mut Server, id: u64, tool: &str, args: Value) -> Value {
        let request = json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": tool, "arguments": args },
        });
        let reply = server.handle(&request.to_string()).unwrap();
        assert_eq!(reply["id"], id);
        reply["result"].clone()
    }

    #[test]
    fn a_step_s_highlights_may_be_null() {
        assert_eq!(marks(&json!({ "highlights": null })), Ok(Vec::new()));
    }

    #[test]
    fn initializes_and_lists_tools() {
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(PathBuf::from("/"), app(&sent));
        let mut out = Vec::new();
        let input = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "prompts/list"}),
        ]
        .map(|m| m.to_string())
        .join("\n");
        server.run(input.as_bytes(), &mut out).unwrap();
        let replies: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(replies.len(), 3, "notifications get no reply");
        assert_eq!(replies[0]["result"]["protocolVersion"], "2025-03-26");
        // One it does not speak gets the latest it does.
        let told = |text: &str| {
            let settings = Settings::parse(text).unwrap();
            let told = initialize(&json!({}), &settings);
            told["instructions"].as_str().unwrap().to_owned()
        };
        let plain = told("");
        assert!(!plain.contains("detente link"), "{plain}");
        let site = told("[agent]\nlinks = \"web\"\n[web]\nurl = \"https://phone.example/\"\n");
        assert!(
            site.contains("https://phone.example/pr/OWNER/NAME/N"),
            "{site}"
        );
        assert_eq!(told("[agent]\nlinks = \"web\"\n[web]\nurl = \"\"\n"), plain);
        let app = told("[agent]\nlinks = \"desktop\"\n");
        assert!(app.starts_with(&plain) && app.contains("detente://pr/OWNER/NAME/N"));

        let unknown = initialize(
            &json!({"protocolVersion": "2099-01-01"}),
            &Settings::default(),
        );
        assert_eq!(unknown["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(replies[0]["result"]["serverInfo"]["name"], "detente");
        let names: Vec<&str> = replies[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "open",
                "open_diff",
                "open_pr",
                "open_link",
                "list_pull_requests",
                "definition",
                "references",
                "hover",
                "implementations",
                "type_definition",
                "callers",
                "diagnostics",
                "list_issues",
                "get_issue",
                "get_checks",
                "get_check_log",
                "get_pull_request",
                "draft_pull_request",
                "highlight",
                "clear",
                "get_layout",
                "layout",
                "raise",
                "set_label",
                "get_selection",
                "close",
                "ask",
                "await_answer",
                "cancel_question",
                "tour",
                "await_tour",
                "cancel_tour",
                "tour_findings",
                "add_findings",
                "update_finding",
                "list_findings",
                "review_findings",
                "add_review_comments",
                "mark_reviewed",
                "get_status",
                "stage",
                "commit",
                "get_review",
                "remove_review_comment",
                "submit_review",
                "get_threads",
                "reply_to_thread",
                "resolve_thread",
                "get_conflicts",
                "resolve_conflict",
                "mark_resolved",
                "step_operation",
                "remove_findings",
                "focus",
                "scroll",
                "get_visible",
                "get_messages",
                "propose_patch",
                "await_patch",
                "cancel_patch",
                "annotate",
                "list_highlights"
            ]
        );
        assert_eq!(replies[2]["error"]["code"], -32601);
        assert!(
            sent.borrow().is_empty(),
            "the app is not called until a tool is"
        );
    }

    #[test]
    fn open_diff_sends_revisions() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let first = call(&mut server, 2, "open_diff", json!({}));
        assert_eq!(
            first["structuredContent"],
            json!({"outcome": "opened", "window": 5, "view": 4})
        );
        call(
            &mut server,
            3,
            "open_diff",
            json!({"path": "a.rs", "base": "main", "rev": "HEAD", "pane": 2}),
        );
        let root = crate::git::Repo::discover(dir.path())
            .unwrap()
            .root()
            .to_path_buf();
        let diff = |path, base: Option<&str>, rev: Option<&str>, pane| Command::OpenDiff {
            repo: root.clone(),
            path,
            base: base.map(Into::into),
            rev: rev.map(Into::into),
            lines: None,
            pane,
        };
        assert_eq!(
            *sent.borrow(),
            [
                (Target::New, diff(None, None, None, None)),
                (
                    Target::Window(5),
                    diff(
                        Some(dir.path().join("a.rs")),
                        Some("main"),
                        Some("HEAD"),
                        Some(2)
                    )
                ),
            ]
        );
    }

    #[test]
    fn open_and_open_diff_take_lines_and_a_note_for_them() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let mut open = |tool: &str, args: Value| {
            let result = call(&mut server, 1, tool, args);
            let commands: Vec<Command> = sent.borrow_mut().drain(..).map(|(_, c)| c).collect();
            let error = result["content"][0]["text"].as_str().map(str::to_owned);
            (result["structuredContent"].clone(), error, commands)
        };
        let lines = Lines { start: 2, end: 3 };
        let file = dir.path().join("a.rs");
        for (tool, args, path) in [
            (
                "open_diff",
                json!({"path": "a.rs", "start_line": 2, "end_line": 3}),
                Some(&file),
            ),
            // As the lines of a location are given.
            ("open_diff", json!({"path": "a.rs:2-3"}), Some(&file)),
            (
                "open",
                json!({"path": "a.rs", "start_line": 2, "end_line": 3}),
                None,
            ),
        ] {
            let shown = |command: &Command| match command {
                Command::Open { lines, .. } | Command::OpenDiff { lines, .. } => *lines,
                other => panic!("{other:?}"),
            };
            let (opened, _, commands) = open(tool, args.clone());
            assert_eq!(
                (&opened["highlight"], opened.get("note")),
                (&json!(2), None)
            );
            assert_eq!((commands.len(), shown(&commands[0])), (1, Some(lines)));

            let mut noted = args;
            noted["note"] = json!("*why*");
            let (opened, _, commands) = open(tool, noted);
            assert!(opened["note"].is_u64(), "{opened}");
            assert_eq!(shown(&commands[0]), Some(lines));
            assert_eq!(
                commands[1..],
                [Command::Annotate {
                    view: opened["view"].as_u64().unwrap(),
                    path: path.cloned(),
                    lines,
                    note: "*why*".into(),
                    style: None,
                }]
            );
        }
        for (tool, args, why) in [
            (
                "open",
                json!({"path": "a.rs", "note": "n"}),
                "note needs start_line",
            ),
            (
                "open_diff",
                json!({"path": "a.rs", "note": "n"}),
                "note needs start_line",
            ),
            (
                "open_diff",
                json!({"start_line": 2}),
                "start_line needs path, a changed file",
            ),
            (
                "open_diff",
                json!({"path": "a.rs:2", "note": " "}),
                "the note is empty",
            ),
        ] {
            let (_, error, commands) = open(tool, args);
            assert_eq!(error.as_deref(), Some(why));
            assert!(commands.is_empty(), "{commands:?}");
        }
    }

    #[test]
    fn open_link_sends_what_the_app_shows() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let mut open = |id, args: Value| call(&mut server, id, "open_link", args);
        let refused = |result: Value| result["content"][0]["text"].as_str().unwrap().to_owned();
        assert_eq!(refused(open(1, json!({}))), "open_link needs a url");
        let page = "https://github.com/o/n/releases";
        assert_eq!(
            refused(open(2, json!({"url": page}))),
            format!("detente does not show {page}")
        );
        assert!(sent.borrow().is_empty());

        let run = "https://github.com/o/n/actions/runs/7";
        let opened = open(3, json!({"url": run}));
        assert_eq!(opened["structuredContent"]["outcome"], "opened");
        let repo = crate::git::Repo::discover(dir.path()).unwrap();
        let sent = sent.borrow();
        let Command::Follow { repo: from, link } = &sent[0].1 else {
            panic!("{:?}", sent[0]);
        };
        assert_eq!(link, run);
        assert_eq!(
            crate::git::Repo::discover(from).unwrap().root(),
            repo.root()
        );
    }

    #[test]
    fn open_pr_loads_the_pull_request_and_sends_it() {
        let dir = repo();
        let d = dir.path();
        let git = |args: &[&str]| {
            let out = Std::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(d)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        std::fs::write(d.join("a.rs"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "one"]);
        let base = git(&["rev-parse", "HEAD"]);
        std::fs::write(d.join("a.rs"), "two\n").unwrap();
        git(&["commit", "-qam", "two"]);
        let head = git(&["rev-parse", "HEAD"]);
        git(&["remote", "add", "origin", "git@github.com:o/n.git"]);
        let answer = json!({"data": {"repository": {"pullRequest": {
            "id": "PR_2", "number": 2, "title": "Fix", "body": "b", "url": "u", "state": "OPEN",
            "isDraft": false, "author": {"login": "me"}, "baseRefName": "main",
            "headRefName": "fix", "baseRefOid": base, "headRefOid": head,
            "additions": 1, "deletions": 1,
            "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
        }}}});
        let sent = RefCell::new(Vec::new());
        let state = tempfile::tempdir().unwrap();
        let recent = state.path().join("detente").join("recent.json");
        let mut server = Server::new(d.to_path_buf(), app(&sent))
            .with_recent(Some(recent.clone()))
            .with_github(move |_: &str| {
                let answer = answer.clone();
                Ok(github::Client::new(Box::new(move |_| Ok(answer.clone()))))
            });
        let text = |result: Value| result["content"][0]["text"].as_str().unwrap().to_owned();
        assert_eq!(
            text(call(&mut server, 1, "open_pr", json!({}))),
            "open_pr needs a pull request number or URL"
        );
        let opened = call(&mut server, 2, "open_pr", json!({"pull": 2, "pane": 1}));
        assert_eq!(
            opened["structuredContent"],
            json!({"outcome": "opened", "window": 5, "view": 6})
        );
        assert_eq!(server.window, Some(5));
        let sent = sent.borrow();
        let Command::OpenPr {
            repo,
            pull,
            base: from,
            pane,
        } = &sent[0].1
        else {
            panic!("{:?}", sent[0]);
        };
        let root = crate::git::Repo::discover(d).unwrap().root().to_path_buf();
        assert_eq!(
            (repo, pull.number, pull.title.as_str(), from, *pane),
            (&root, 2, "Fix", &base, Some(1))
        );
        let viewed: Vec<(String, u64)> = crate::recent::load(&recent)
            .into_iter()
            .map(|v| (v.repository, v.pull.number))
            .collect();
        assert_eq!(viewed, [("o/n".to_owned(), 2)], "it is recently viewed");
    }

    #[test]
    fn pull_requests_are_listed_without_the_app() {
        let dir = repo();
        let d = dir.path();
        let out = Std::new("git")
            .args(["remote", "add", "origin", "https://github.com/o/n.git"])
            .current_dir(d)
            .output()
            .unwrap();
        assert!(out.status.success());
        let pull = json!({"number": 3, "title": "T", "url": "u", "isDraft": false,
            "updatedAt": "2026-12-07T00:00:00Z", "author": {"login": "a"},
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]}});
        let answer = json!({"data": {"requested": {"nodes": [pull]}, "mine": {"nodes": []}}});
        let sent = RefCell::new(Vec::new());
        // Pull requests of this repository and another were viewed.
        let state = tempfile::tempdir().unwrap();
        let recent = state.path().join("recent.json");
        let viewed = json!([
            {"repository": "o/n", "number": 9, "title": "Old", "author": null, "draft": false, "url": "u9"},
            {"repository": "o/other", "number": 1, "title": "Else", "author": "b", "draft": false, "url": "u1"},
        ]);
        std::fs::write(&recent, viewed.to_string()).unwrap();
        let mut server = Server::new(d.to_path_buf(), app(&sent))
            .with_recent(Some(recent))
            .with_github(move |_: &str| {
                let answer = answer.clone();
                Ok(github::Client::new(Box::new(move |_| Ok(answer.clone()))))
            });
        let listed = call(&mut server, 1, "list_pull_requests", json!({}));
        assert_eq!(
            listed["structuredContent"],
            json!({
                "repository": "o/n",
                "review_requested": [{"number": 3, "title": "T", "author": "a", "draft": false,
                    "updated_at": "2026-12-07T00:00:00Z", "url": "u", "checks_state": "success"}],
                "mine": [],
                "recent": [{"number": 9, "title": "Old", "author": null, "draft": false, "url": "u9"}],
            })
        );
        assert!(sent.borrow().is_empty(), "nothing is opened");
        assert_eq!(server.window, None);

        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let record = asked.clone();
        let found = json!({"data": {"search": {"issueCount": 1, "nodes": [{"number": 4,
            "title": "Fix", "url": "u4", "state": "MERGED", "updatedAt": "t"}]}}});
        let mut server = server.with_github(move |_: &str| {
            let (record, found) = (record.clone(), found.clone());
            Ok(github::Client::new(Box::new(move |body: Value| {
                record.lock().unwrap().push(body["variables"].clone());
                Ok(found.clone())
            })))
        });
        let searched = call(
            &mut server,
            2,
            "list_pull_requests",
            json!({"query": "fix", "state": "all", "limit": 5, "after": "c1"}),
        );
        let searched = &searched["structuredContent"];
        assert_eq!(searched["pull_requests"][0]["number"], 4);
        assert_eq!(searched["pull_requests"][0]["state"], "merged");
        assert_eq!(
            (&searched["total"], &searched["next"]),
            (&json!(1), &json!(null))
        );
        assert_eq!(
            asked.lock().unwrap()[0],
            json!({"q": "repo:o/n is:pr fix sort:updated-desc", "limit": 5, "after": "c1"})
        );
        let paged = call(&mut server, 3, "list_pull_requests", json!({"limit": 5}));
        assert_eq!(
            paged["content"][0]["text"],
            "limit and after page a search: give query or state too"
        );
    }

    #[test]
    fn language_tools_ask_the_app_about_a_file() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let root = crate::git::Repo::discover(dir.path())
            .unwrap()
            .root()
            .to_path_buf();
        let text = |result: Value| result["content"][0]["text"].as_str().unwrap().to_owned();

        assert_eq!(
            text(call(
                &mut server,
                1,
                "hover",
                json!({"path": "src/a.rs", "line": 2})
            )),
            "hover needs a column"
        );
        call(
            &mut server,
            2,
            "references",
            json!({"path": "src/a.rs", "line": 2, "column": 5}),
        );
        call(&mut server, 3, "diagnostics", json!({}));
        call(&mut server, 4, "diagnostics", json!({"path": "src/a.rs"}));
        let sent = sent.borrow();
        let commands: Vec<&Command> = sent.iter().map(|(_, c)| c).collect();
        assert_eq!(
            commands,
            [
                &Command::Symbol {
                    repo: root.clone(),
                    path: dir.path().join("src/a.rs"),
                    line: 2,
                    column: 5,
                    ask: command::SymbolAsk::References,
                },
                &Command::Diagnostics {
                    repo: dir.path().to_path_buf(),
                    path: None,
                },
                &Command::Diagnostics {
                    repo: root,
                    path: Some(dir.path().join("src/a.rs")),
                },
            ]
        );
        assert!(sent.iter().all(|(target, _)| *target == Target::Focused));
        assert_eq!(server.window, None, "no window is made");
    }

    #[test]
    fn long_answers_are_cut_and_say_by_how_much() {
        let dir = repo();
        let place = |line| command::SourcePlace {
            path: "a.rs".into(),
            line,
            column: 1,
        };
        let thread = |id: &str, resolved| github::ReviewThread {
            id: id.into(),
            path: "a.rs".into(),
            side: Side::Right,
            line: Some(1),
            start_line: None,
            start_side: None,
            original_line: Some(1),
            resolved,
            outdated: false,
            file: false,
            comments: Vec::new(),
        };
        let mut server = Server::new(dir.path().to_path_buf(), move |_, command| {
            Ok(Ok(match command {
                Command::Symbol { .. } => Outcome::Places {
                    places: (1..=130).map(place).collect(),
                    indexing: None,
                    by_name: false,
                },
                Command::Diagnostics { .. } => Outcome::Diagnostics {
                    diagnostics: ["hint", "warning", "error", "warning"]
                        .into_iter()
                        .zip(1..)
                        .map(|(severity, line)| command::Diagnostic {
                            place: place(line),
                            severity: severity.into(),
                            message: "m".into(),
                            source: None,
                        })
                        .collect(),
                    indexing: None,
                },
                Command::GetThreads { .. } | Command::ResolveThread { .. } => Outcome::Threads {
                    window: 5,
                    pull: 7,
                    sending: false,
                    threads: vec![thread("a", true), thread("b", false), thread("c", true)],
                    error: None,
                },
                _ => Outcome::Opened {
                    window: 5,
                    view: 1,
                    highlight: None,
                    held: false,
                    edits: Default::default(),
                },
            }))
        });
        let mut read = |tool: &str, args: Value| server.call(tool, &args).unwrap();
        let at = |limit: Value| json!({"path": "a.rs", "line": 1, "column": 1, "limit": limit});

        let found = read("references", at(Value::Null));
        assert_eq!(found["places"].as_array().unwrap().len(), 100);
        assert_eq!(found["left_out"], 30);
        let found = read("callers", at(json!(130)));
        assert_eq!(found["places"].as_array().unwrap().len(), 130);
        assert_eq!(found.get("left_out"), None);

        let problems = read("diagnostics", json!({"limit": 3}));
        let severities = problems["diagnostics"].as_array().unwrap().iter();
        assert_eq!(
            severities.map(|d| &d["severity"]).collect::<Vec<_>>(),
            ["error", "warning", "warning"]
        );
        assert_eq!(problems["left_out"], 1);

        let ids = |read: &Value| {
            let threads = read["threads"].as_array().unwrap().iter();
            threads.map(|t| t["id"].clone()).collect::<Vec<_>>()
        };
        read("open", json!({"path": "a.rs"}));
        let open = read("get_threads", json!({}));
        assert_eq!(
            (ids(&open), &open["left_out"]),
            (vec![json!("b")], &json!(2))
        );
        let all = read("get_threads", json!({"all": true}));
        assert_eq!((ids(&all).len(), all.get("left_out")), (3, None));
        let resolved = read("resolve_thread", json!({"thread": "c"}));
        assert_eq!(
            (ids(&resolved), resolved.get("left_out")),
            (vec![json!("c")], None)
        );
    }

    #[test]
    fn issues_and_checks_are_read_without_the_app() {
        let dir = repo();
        let d = dir.path();
        let out = Std::new("git")
            .args(["remote", "add", "origin", "https://github.com/o/n.git"])
            .current_dir(d)
            .output()
            .unwrap();
        assert!(out.status.success());
        let search = json!({"data": {"search": {"issueCount": 9, "nodes": [
            {"number": 7, "title": "Crash", "url": "u7", "state": "OPEN", "updatedAt": "t",
             "author": {"login": "ann"}, "labels": {"nodes": [{"name": "bug"}]},
             "comments": {"totalCount": 3}}],
            "pageInfo": {"hasNextPage": true, "endCursor": "c2"}}}});
        let issue = json!({"data": {"repository": {"issue": {
            "id": "I_1", "number": 7, "title": "Crash", "body": "It crashes", "url": "u7",
            "state": "OPEN", "createdAt": "s", "author": {"login": "ann"},
            "labels": {"nodes": [{"id": "L1", "name": "bug"}]}, "assignees": {"nodes": []},
            "comments": {"pageInfo": {"hasNextPage": false}, "nodes": []},
            "timelineItems": {"pageInfo": {"hasNextPage": false}, "nodes": [
                {"__typename": "LabeledEvent", "createdAt": "t1", "actor": {"login": "bob"},
                 "label": {"name": "bug", "color": "d73a4a"}},
                {"__typename": "LabeledEvent", "createdAt": "t2", "actor": {"login": "bob"},
                 "label": {"name": "ui", "color": "d73a4a"}}]}}}}});
        let mut pull = json!({"data": {"repository": {"pullRequest": {
            "id": "PR_2", "number": 2, "title": "Fix", "body": "", "url": "u", "state": "OPEN",
            "isDraft": false, "author": {"login": "me"}, "baseRefName": "main",
            "headRefName": "fix", "baseRefOid": "b", "headRefOid": "h",
            "additions": 1, "deletions": 1, "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED",
            "files": {"pageInfo": {"hasNextPage": false}, "nodes": [
                {"path": "a.rs", "additions": 1, "deletions": 1, "viewerViewedState": "VIEWED"}]},
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "FAILURE",
                "contexts": {"nodes": [{"__typename": "CheckRun", "name": "test",
                    "conclusion": "FAILURE", "status": "COMPLETED", "detailsUrl": "d"}]}}}}]},
        }}}});
        // Set apart: together they are past `json!`'s recursion limit.
        let node = &mut pull["data"]["repository"]["pullRequest"];
        node["labels"] = json!({"nodes": [{"name": "bug", "color": "f00"}]});
        node["baseRef"] = json!({"rules": {"nodes": [{"parameters":
            {"requiredStatusChecks": [{"context": "test"}]}}]}});
        node["reviewThreads"] = json!({"pageInfo": {"hasNextPage": false}, "nodes": [{
            "id": "T1", "path": "a.rs", "diffSide": "RIGHT", "line": 1,
            "comments": {"pageInfo": {"hasNextPage": false}, "nodes": [{"id": "C1",
                "author": {"login": "ann"}, "body": "why", "createdAt": "t", "url": "c1"}]}},
            {"id": "T2", "path": "a.rs", "diffSide": "RIGHT", "line": 1, "isResolved": true,
            "comments": {"pageInfo": {"hasNextPage": false}, "nodes": []}}]});
        node["timelineItems"] = json!({"pageInfo": {"hasNextPage": false}, "nodes": [
            {"__typename": "IssueComment", "id": "IC1", "createdAt": "t",
             "author": {"login": "bo"}, "body": "ship it", "url": "c"}]});
        let sent = RefCell::new(Vec::new());
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let asks = asked.clone();
        let mut server = Server::new(d.to_path_buf(), app(&sent)).with_github(move |_: &str| {
            let (search, issue, pull) = (search.clone(), issue.clone(), pull.clone());
            let asks = asks.clone();
            Ok(github::Client::new(Box::new(move |request: Value| {
                let query = request["query"].as_str().unwrap_or_default().to_owned();
                asks.lock().unwrap().push(request["variables"].clone());
                Ok(match () {
                    _ if query.contains("search(") => search.clone(),
                    _ if query.contains("issue(") => issue.clone(),
                    _ if query.contains("defaultBranchRef") && query.contains("$down") => {
                        json!({"data": {"repository": {
                            "defaultBranchRef": {"name": "trunk"},
                            "down": {"nodes": [{"number": 1, "title": "Lay it",
                                "baseRefName": "trunk", "headRefName": "main",
                                "isDraft": false, "state": "OPEN"}]}}}})
                    }
                    _ => pull.clone(),
                })
            })))
        });

        let listed = call(
            &mut server,
            1,
            "list_issues",
            json!({"query": "crash", "state": "all", "limit": 5, "after": "c1"}),
        );
        assert_eq!(listed["structuredContent"]["total"], 9);
        assert_eq!(listed["structuredContent"]["next"], "c2");
        assert_eq!(listed["structuredContent"]["issues"][0]["title"], "Crash");
        assert_eq!(
            asked.lock().unwrap()[0],
            json!({"q": "repo:o/n is:issue crash sort:updated-desc", "limit": 5, "after": "c1"})
        );
        let bad = call(&mut server, 2, "list_issues", json!({"state": "shut"}));
        assert_eq!(bad["isError"], true);

        let read = call(&mut server, 3, "get_issue", json!({"number": 7}));
        let read = &read["structuredContent"];
        assert_eq!(
            (read["body"].as_str(), read["labels"][0].as_str()),
            (Some("It crashes"), Some("bug"))
        );
        assert_eq!(
            read["events"],
            json!(["t1 bob added the labels bug and ui"])
        );
        assert!(
            read.get("id").is_none() && read.get("label_ids").is_none(),
            "no node ids"
        );

        let checks = call(&mut server, 4, "get_checks", json!({"pull": "#2"}));
        assert_eq!(
            checks["structuredContent"],
            json!({"number": 2, "head": "h", "state": "failure", "merge_state": "blocked",
                   "missing": ["required check test failed"], "checks_unread": false,
                   "checks": [{"name": "test", "state": "failure", "url": "d"}]})
        );

        for (id, args) in [(5, json!({"number": 2})), (6, json!({"url": "o/n#2"}))] {
            let read = call(&mut server, id, "get_pull_request", args);
            let read = &read["structuredContent"];
            assert_eq!(
                (&read["title"], &read["head"]["oid"], &read["labels"]),
                (&json!("Fix"), &json!("h"), &json!(["bug"]))
            );
            assert_eq!(
                read["files"],
                json!([{"path": "a.rs", "additions": 1, "deletions": 1}])
            );
            assert_eq!(read["threads"][0]["comments"][0]["body"], "why", "{read}");
            assert_eq!(read.get("conversation"), None);
            assert_eq!(
                read["left_out"],
                json!({"conversation": 1, "resolved_threads": 1})
            );
            let stack = &read["stack"];
            assert_eq!(
                (
                    &stack["number"],
                    &stack["below"][0]["number"],
                    &stack["above"]
                ),
                (&Value::Null, &json!(1), &json!([]))
            );
        }
        let all = json!({"number": 2, "include": ["conversation", "resolved_threads", "files"]});
        let read = call(&mut server, 8, "get_pull_request", all);
        let read = &read["structuredContent"];
        assert_eq!(read["conversation"][0]["body"], "ship it", "{read}");
        assert_eq!(read["threads"][1]["id"], "T2", "{read}");
        assert_eq!(read.get("left_out"), None);
        let other = json!({"number": 2, "include": ["timeline"]});
        let refused = call(&mut server, 9, "get_pull_request", other);
        assert_eq!(
            refused["content"][0]["text"],
            "include takes conversation, files, resolved_threads, not timeline"
        );

        let neither = call(&mut server, 7, "get_pull_request", json!({}));
        assert_eq!(neither["isError"], true);
        assert!(sent.borrow().is_empty(), "nothing is opened");
    }

    #[test]
    fn a_failed_check_s_log_is_read_around_its_error() {
        let d = repo();
        let mut pull = json!({"data": {"repository": {"pullRequest": {
            "id": "PR_2", "number": 2, "title": "Fix", "body": "", "state": "OPEN",
            "url": "https://github.com/o/n/pull/2",
            "isDraft": false, "author": {"login": "me"}, "baseRefName": "main",
            "headRefName": "fix", "baseRefOid": "b", "headRefOid": "h",
            "additions": 1, "deletions": 1, "mergeable": "MERGEABLE",
            "files": {"pageInfo": {"hasNextPage": false}, "nodes": []},
        }}}});
        // Set apart: together they are past `json!`'s recursion limit.
        let node = &mut pull["data"]["repository"]["pullRequest"];
        node["reviewThreads"] = json!({"pageInfo": {"hasNextPage": false}, "nodes": []});
        node["timelineItems"] = json!({"pageInfo": {"hasNextPage": false}, "nodes": []});
        let run = json!({"__typename": "CheckRun", "name": "test", "conclusion": "FAILURE",
            "status": "COMPLETED", "detailsUrl": "d", "databaseId": 41,
            "checkSuite": {"workflowRun": {"workflow": {"name": "ci"}}}});
        let mut pushed = run.clone();
        pushed["databaseId"] = 42.into();
        pushed["checkSuite"]["workflowRun"]["event"] = "push".into();
        let status = json!({"__typename": "StatusContext", "context": "other",
            "state": "FAILURE", "targetUrl": "t"});
        node["commits"] = json!({"nodes": [{"commit": {"statusCheckRollup": {"state": "FAILURE",
            "contexts": {"nodes": [run, status, pushed]}}}}]});
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let asks = asked.clone();
        let sent = RefCell::new(Vec::new());
        let mut server =
            Server::new(d.path().to_path_buf(), app(&sent)).with_github(move |_: &str| {
                let (pull, asks) = (pull.clone(), asks.clone());
                let client = github::Client::new(Box::new(move |_: Value| Ok(pull.clone())));
                Ok(client.with_rest(Box::new(move |_, path: &str| {
                    asks.lock().unwrap().push(path.to_owned());
                    let log: String = (1..=100)
                        .map(|n| match n {
                            30 => "##[error]boom\n".to_owned(),
                            n => format!("line {n}\n"),
                        })
                        .collect();
                    Ok(log.into_bytes())
                })))
            });

        let args = json!({"pull": "o/n#2", "check": "test", "lines": 8});
        let read = call(&mut server, 1, "get_check_log", args);
        let read = &read["structuredContent"];
        assert_eq!(
            (&read["total_lines"], &read["first_error_line"]),
            (&json!(100), &json!(30)),
            "{read}"
        );
        assert_eq!(
            read["log"],
            "... 28 lines left out ...\nline 29\nError: boom\nline 31\nline 32\n\
             ... 64 lines left out ...\nline 97\nline 98\nline 99\nline 100"
        );
        assert_eq!(asked.lock().unwrap()[0], "/repos/o/n/actions/jobs/41/logs");

        for (id, check) in [(2, "other"), (3, "none")] {
            let args = json!({"pull": "o/n#2", "check": check});
            let refused = call(&mut server, id, "get_check_log", args);
            assert_eq!(refused["isError"], true, "{refused}");
        }
        assert_eq!(asked.lock().unwrap().len(), 1, "no log to ask for");

        // Another of its name is asked for by its label.
        let checks = call(&mut server, 4, "get_checks", json!({"pull": "o/n#2"}));
        let label = &checks["structuredContent"]["checks"][2]["label"];
        assert_eq!(label, "ci / test (push)");
        let args = json!({"pull": "o/n#2", "check": label});
        let read = call(&mut server, 5, "get_check_log", args);
        assert_eq!(read["structuredContent"]["name"], *label);
        assert_eq!(asked.lock().unwrap()[1], "/repos/o/n/actions/jobs/42/logs");
        assert!(sent.borrow().is_empty(), "nothing is opened");
    }

    #[test]
    fn a_log_s_excerpt_keeps_its_end_and_its_error() {
        let log: String = (1..=10).map(|n| format!("{n}\n")).collect();
        let excerpt = |log: &str, lines| log_excerpt(&JobLog::new(log), lines);
        assert_eq!(excerpt(&log, 3), "... 7 lines left out ...\n8\n9\n10");
        assert_eq!(excerpt(&log, 20), log.trim_end());
        // The error's lines reach the last ones: one block.
        let near = log.replace("8\n", "##[error]no\n");
        assert_eq!(
            excerpt(&near, 4),
            "... 6 lines left out ...\n7\nError: no\n9\n10"
        );
    }

    #[test]
    fn a_pull_request_is_drafted_in_the_session_window() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));

        for args in [json!({}), json!({"title": "  "})] {
            let refused = call(&mut server, 1, "draft_pull_request", args);
            assert_eq!(refused["isError"], true, "{refused}");
        }
        let args = json!({"title": "Fix", "base": "next", "draft": true});
        let drafted = call(&mut server, 2, "draft_pull_request", args);
        assert_eq!(
            drafted["structuredContent"],
            json!({"outcome": "drafted", "window": 5})
        );
        // The window made for it is the session's.
        call(
            &mut server,
            3,
            "draft_pull_request",
            json!({"title": "Fix"}),
        );
        let draft = |base: Option<&str>, draft| Command::DraftPull {
            repo: dir.path().to_path_buf(),
            title: "Fix".into(),
            body: String::new(),
            base: base.map(str::to_owned),
            draft,
        };
        assert_eq!(
            *sent.borrow(),
            [
                (Target::New, draft(Some("next"), true)),
                (Target::Window(5), draft(None, false)),
            ]
        );
    }

    #[test]
    fn open_makes_and_keeps_the_session_window() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));

        let first = call(&mut server, 1, "open", json!({"path": "src/a.rs:3-4"}));
        assert_eq!(first["isError"], false);
        assert_eq!(
            first["structuredContent"],
            json!({"outcome": "opened", "window": 5, "view": 1, "highlight": 2})
        );
        let second = call(
            &mut server,
            2,
            "open",
            json!({"path": "b.rs", "rev": "HEAD", "start_line": 7, "pane": 2}),
        );
        assert_eq!(second["structuredContent"]["window"], 5);

        let sent = sent.borrow();
        let root = crate::git::Repo::discover(dir.path())
            .unwrap()
            .root()
            .to_path_buf();
        assert_eq!(
            sent[0],
            (
                Target::New,
                Command::Open {
                    repo: root.clone(),
                    path: dir.path().join("src/a.rs"),
                    rev: None,
                    lines: Some(Lines { start: 3, end: 4 }),
                    pane: None,
                }
            )
        );
        assert_eq!(
            sent[1],
            (
                Target::Window(5),
                Command::Open {
                    repo: root,
                    path: dir.path().join("b.rs"),
                    rev: Some("HEAD".into()),
                    lines: Some(Lines { start: 7, end: 7 }),
                    pane: Some(2),
                }
            )
        );
    }

    #[test]
    fn a_closed_window_is_replaced() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        server.window = Some(9);
        let result = call(&mut server, 1, "open", json!({"path": "a.rs"}));
        assert_eq!(result["structuredContent"]["window"], 5);
        let targets: Vec<Target> = sent.borrow().iter().map(|(t, _)| *t).collect();
        assert_eq!(targets, [Target::Window(9), Target::New]);
        assert_eq!(server.window, Some(5));
    }

    #[test]
    fn set_label_labels_the_session_s_windows() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let labeled = |label: &str| {
            let describe = Command::DescribeSession {
                label: Some(label.into()),
                dir: dir.path().to_path_buf(),
            };
            (Target::Window(5), describe)
        };
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let empty = call(&mut server, 2, "set_label", json!({ "label": "  " }));
        assert_eq!(empty["isError"], true);
        let before = call(&mut server, 3, "set_label", json!({ "label": " review " }));
        assert_eq!(
            before["structuredContent"],
            json!({ "label": "review", "window": null })
        );
        assert!(sent.borrow().is_empty(), "nothing is sent without a window");

        call(&mut server, 4, "open", json!({ "path": "a.rs" }));
        assert_eq!(sent.borrow().last().unwrap(), &labeled("review"));
        let after = call(&mut server, 5, "set_label", json!({ "label": "fix" }));
        assert_eq!(
            after["structuredContent"],
            json!({ "label": "fix", "window": 5 })
        );
        assert_eq!(sent.borrow().last().unwrap(), &labeled("fix"));
    }

    #[test]
    fn a_window_an_earlier_process_left_is_taken_back() {
        let repo = repo();
        let dir = repo.path().to_path_buf();
        // What a server that starts anew sends for `tool`, with window `left` disconnected.
        let started = |left: Option<u64>, tool: &str, args: Value| {
            let sent = RefCell::new(Vec::new());
            let log = &sent;
            let mut app = app(log);
            let answer = move |target, command| match command {
                Command::LeftWindow { .. } => Ok(Ok(Outcome::Session { window: left })),
                command => {
                    if matches!(command, Command::DescribeSession { .. }) {
                        log.borrow_mut().push((target, command.clone()));
                    }
                    app(target, command)
                }
            };
            let mut server = Server::new(dir.clone(), answer).resuming();
            let result = call(&mut server, 1, tool, args);
            assert_eq!(result["isError"], false, "{result}");
            drop(server);
            sent.into_inner()
        };
        let described = |window| {
            let dir = dir.clone();
            let describe = Command::DescribeSession { label: None, dir };
            (Target::Window(window), describe)
        };

        let open = json!({ "path": "a.rs" });
        let taken = started(Some(3), "open", open.clone());
        assert_eq!(taken[0], described(3));
        assert_eq!(taken[1].0, Target::Window(3));
        let layout = started(Some(3), "get_layout", json!({}));
        assert_eq!(layout[1], (Target::Window(3), Command::GetLayout));
        let messages = started(Some(3), "get_messages", json!({}));
        assert_eq!(messages[1], (Target::Window(3), Command::GetMessages));

        // With none left the session makes one, and says where the next one can find it.
        let made = started(None, "open", open);
        assert_eq!(made[0].0, Target::New);
        assert_eq!(made[1..], [described(5)]);
    }

    #[test]
    fn a_session_whose_window_was_closed_takes_none_back() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut app = app(&sent);
        // Another session's window is left once this one's is closed.
        let answer = |target, command| match command {
            Command::LeftWindow { .. } => Ok(Ok(Outcome::Session { window: Some(3) })),
            command => app(target, command),
        };
        let mut server = Server::new(dir.path().to_path_buf(), answer)
            .resuming()
            .with_window(Some(9));
        let lost = call(&mut server, 1, "list_highlights", json!({}));
        assert_eq!(lost["content"][0]["text"], WINDOW_CLOSED);
        let messages = call(&mut server, 2, "get_messages", json!({}));
        assert_eq!(messages["isError"], false, "{messages}");
        call(&mut server, 3, "open", json!({ "path": "a.rs" }));
        drop(server);
        drop(app);
        let sent = sent.into_inner();
        assert!(sent.iter().all(|(target, _)| *target != Target::Window(3)));
        assert!(sent.iter().any(|(target, _)| *target == Target::New));
    }

    #[test]
    fn a_closed_session_window_is_forgotten() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        // The stand-in has no window 9: the user closed it.
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent)).with_window(Some(9));
        let lost = call(&mut server, 1, "list_highlights", json!({}));
        assert_eq!(lost["content"][0]["text"], WINDOW_CLOSED);
        let early = call(&mut server, 2, "list_highlights", json!({}));
        assert_eq!(early["content"][0]["text"], NO_WINDOW);
        // Reading messages falls back to the focused window, at once.
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent)).with_window(Some(9));
        let read = call(&mut server, 3, "get_messages", json!({}));
        assert_eq!(read["isError"], false, "{read}");
        assert_eq!(sent.borrow().last().unwrap().0, Target::Focused);
    }

    #[test]
    fn marks_go_to_the_view_that_shows_their_path() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        call(&mut server, 1, "open", json!({"path": "a.rs"}));
        let note = json!({"path": "a.rs", "start_line": 3, "note": "n"});
        let noted = call(&mut server, 2, "annotate", note);
        assert_eq!(noted["structuredContent"]["view"], 1, "{noted}");
        let lines = json!({"path": "a.rs", "start_line": 3});
        let marked = call(&mut server, 3, "highlight", lines);
        assert_eq!(marked["structuredContent"]["view"], 1, "{marked}");
        let missing = json!({"path": "b.rs", "start_line": 3, "note": "n"});
        let missing = call(&mut server, 4, "annotate", missing);
        assert_eq!(missing["content"][0]["text"], "no view shows it");
        let bare = json!({"start_line": 3, "note": "n"});
        let bare = call(&mut server, 5, "annotate", bare);
        assert_eq!(
            bare["content"][0]["text"],
            "annotate needs a view, or the path of a file one shows"
        );
        let sent = sent.borrow();
        assert!(matches!(&sent[2].1, Command::Annotate { view: 1, .. }));
        assert!(matches!(&sent[4].1, Command::Highlight { view: 1, .. }));
    }

    #[test]
    fn arguments_may_have_the_name_another_tool_gives_them() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        call(&mut server, 1, "open", json!({"path": "a.rs"}));
        let waited = json!({"patch": 4, "timeout_seconds": 0});
        let waited = call(&mut server, 2, "await_patch", waited);
        assert_eq!(waited["structuredContent"]["proposal"], 4, "{waited}");
        let cancelled = call(&mut server, 3, "cancel_patch", json!({"patch": 4}));
        assert_eq!(cancelled["isError"], false, "{cancelled}");
        let text = json!({"view": 1, "start_line": 3, "text": "why", "note": null});
        call(&mut server, 4, "annotate", text);
        assert!(sent.borrow().iter().any(|(_, command)| matches!(
            command,
            Command::Annotate { note, .. } if note == "why"
        )));
        // Not in place of the one given.
        let both = json!({"view": 1, "start_line": 3, "text": "why", "note": "n"});
        let both = call(&mut server, 5, "annotate", both);
        assert_eq!(both["isError"], true, "{both}");
    }

    #[test]
    fn an_option_with_lines_needs_a_path() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let options = json!([{"label": "a", "path": "a.rs"}, {"label": "b", "start_line": 2}]);
        let asked = json!({"question": "Which?", "options": options});
        let asked = call(&mut server, 1, "ask", asked);
        assert_eq!(
            asked["content"][0]["text"],
            "option 2 (b): start_line needs a path\nnothing was added"
        );
        assert!(sent.borrow().is_empty());
    }

    #[test]
    fn highlight_and_clear_use_the_session_window() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));

        let early = call(
            &mut server,
            1,
            "highlight",
            json!({"view": 1, "start_line": 2}),
        );
        assert_eq!(early["isError"], true);
        assert_eq!(early["content"][0]["text"], NO_WINDOW);

        call(&mut server, 2, "open", json!({"path": "a.rs"}));
        let added = call(
            &mut server,
            3,
            "highlight",
            json!({
                "view": 1, "start_line": 2, "end_line": 4, "style": "warning",
                "start_column": 5, "end_column": 9,
            }),
        );
        assert_eq!(
            added["structuredContent"],
            json!({"outcome": "highlighted", "highlight": 3})
        );
        let cleared = call(
            &mut server,
            4,
            "clear",
            json!({"view": 1, "owner": "agent"}),
        );
        assert_eq!(cleared["structuredContent"]["count"], 1);
        let annotated = call(
            &mut server,
            5,
            "annotate",
            json!({"view": 1, "start_line": 3, "note": "Reads the *cache*", "style": null}),
        );
        assert_eq!(annotated["structuredContent"]["highlight"], 3);
        let unnoted = call(
            &mut server,
            6,
            "annotate",
            json!({"view": 1, "start_line": 3}),
        );
        assert_eq!(unnoted["content"][0]["text"], "annotate needs a note");
        let listed = call(&mut server, 7, "list_highlights", json!({}));
        assert_eq!(
            listed["structuredContent"]["highlights"],
            json!([{
                "highlight": 3, "view": 1, "path": "a.rs",
                "lines": {"start": 2, "end": 3}, "style": "info", "owner": "user",
                "note": "why",
            }])
        );

        let sent = sent.borrow();
        assert_eq!(
            sent[3],
            (
                Target::Window(5),
                Command::Annotate {
                    view: 1,
                    lines: Lines { start: 3, end: 3 },
                    note: "Reads the *cache*".into(),
                    style: None,
                    path: None,
                }
            )
        );
        assert_eq!(
            sent[1],
            (
                Target::Window(5),
                Command::Highlight {
                    view: 1,
                    lines: Lines { start: 2, end: 4 },
                    columns: Some(command::Columns { start: 5, end: 9 }),
                    style: Style::Warning,
                    path: None,
                }
            )
        );
        assert_eq!(
            sent[2],
            (
                Target::Window(5),
                Command::Clear {
                    view: Some(1),
                    highlight: None,
                    owner: Some(command::Owner::Agent),
                }
            )
        );
    }

    #[test]
    fn get_selection_reads_the_focused_window_until_the_session_has_one() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let before = call(&mut server, 1, "get_selection", json!({}));
        assert_eq!(
            before["structuredContent"],
            json!({
                "outcome": "selection", "window": 6, "view": 1, "repo": "/r", "path": "a.rs",
                "lines": {"start": 2, "end": 3}, "columns": {"start": 1, "end": 6},
                "text": "two\nthree",
            })
        );
        call(&mut server, 2, "open", json!({"path": "a.rs"}));
        let after = call(&mut server, 3, "get_selection", json!({"view": 4}));
        assert_eq!(after["structuredContent"]["window"], 5);
        assert_eq!(after["structuredContent"]["view"], 4);
        let targets: Vec<(Target, Command)> = sent.borrow().clone();
        assert_eq!(
            targets[0],
            (Target::Focused, Command::GetSelection { view: None })
        );
        assert_eq!(
            targets[2],
            (Target::Window(5), Command::GetSelection { view: Some(4) })
        );
    }

    #[test]
    fn the_selection_is_a_resource() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let request = |server: &mut Server, id, method: &str, params: Value| {
            let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
            server.handle(&line.to_string()).unwrap()
        };
        let init = request(&mut server, 1, "initialize", json!({}));
        assert_eq!(
            init["result"]["capabilities"]["resources"],
            json!({"subscribe": true})
        );
        let listed = request(&mut server, 2, "resources/list", json!({}));
        assert_eq!(
            listed["result"]["resources"][0]["uri"],
            "detente://selection"
        );
        let read = request(
            &mut server,
            3,
            "resources/read",
            json!({"uri": "detente://selection"}),
        );
        let contents = &read["result"]["contents"][0];
        assert_eq!(contents["uri"], "detente://selection");
        assert_eq!(contents["mimeType"], "application/json");
        let selection: Value = serde_json::from_str(contents["text"].as_str().unwrap()).unwrap();
        assert_eq!(selection["path"], "a.rs");
        assert_eq!(selection["text"], "two\nthree");
        let missing = request(
            &mut server,
            4,
            "resources/read",
            json!({"uri": "detente://x"}),
        );
        assert_eq!(missing["error"]["code"], -32002);
        assert_eq!(
            sent.borrow()[0],
            (Target::Focused, Command::GetSelection { view: None })
        );
    }

    /// What `run` reads from, fed by the test while the server runs.
    struct Fed(mpsc::Receiver<Vec<u8>>, io::Cursor<Vec<u8>>);

    impl io::Read for Fed {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.1.position() as usize >= self.1.get_ref().len() {
                match self.0.recv() {
                    Ok(bytes) => self.1 = io::Cursor::new(bytes),
                    Err(_) => return Ok(0),
                }
            }
            self.1.read(buf)
        }
    }

    #[test]
    fn a_line_that_is_not_utf8_is_answered_with_an_error() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let ping = |id: u64| json!({"jsonrpc": "2.0", "id": id, "method": "ping"}).to_string();
        let mut input = format!("{}\n", ping(1)).into_bytes();
        input.extend_from_slice(b"\xff\xfe not json\n");
        input.extend_from_slice(format!("{}\n", ping(2)).as_bytes());
        let mut out = Vec::new();
        server.run(input.as_slice(), &mut out).unwrap();
        let out: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(out.len(), 3);
        assert_eq!(out[0]["id"], 1);
        assert_eq!(out[1]["error"]["code"], -32700);
        assert_eq!(out[2]["id"], 2, "the server went on");
    }

    #[test]
    fn batches_are_answered_together() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let ping = |id: u64| json!({"jsonrpc": "2.0", "id": id, "method": "ping"});
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let batch = json!([ping(1), note, ping(2)]).to_string();
        let replies = server.handle(&batch).unwrap();
        let ids: Vec<&Value> = replies
            .as_array()
            .unwrap()
            .iter()
            .map(|r| &r["id"])
            .collect();
        assert_eq!(ids, [&json!(1), &json!(2)]);
        assert_eq!(
            server.handle(&json!([note]).to_string()),
            None,
            "notifications only"
        );
        let empty = server.handle("[]").unwrap();
        assert_eq!(empty["error"]["code"], -32600);
        let odd = server.handle(&json!([5]).to_string()).unwrap();
        assert_eq!(odd[0]["error"]["code"], -32600);
    }

    #[test]
    fn a_cancelled_wait_ends_and_other_requests_are_answered_after() {
        let dir = repo();
        // Each wait is one request the app holds for up to `poll`, here cut short.
        let mut server = Server::new(dir.path().to_path_buf(), |_, command| {
            let Command::Await { check, timeout_ms } = command else {
                return Ok(Err("unexpected".into()));
            };
            assert!(timeout_ms <= 5, "{timeout_ms}");
            Ok(match *check {
                Command::GetAnswer { question } => Ok(Outcome::Answer {
                    question,
                    answer: command::Answer::Pending,
                }),
                _ => Err("unexpected".into()),
            })
        });
        server.window = Some(5);
        server.poll = Duration::from_millis(5);
        let (feed, fed) = mpsc::channel();
        let send = |value: Value| feed.send(format!("{value}\n").into_bytes()).unwrap();
        // Waits a minute for the answer, with a ping and a cancellation after it.
        send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "await_answer", "arguments": {"question": 7, "timeout_seconds": 60}}}));
        send(json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}));
        send(
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": {"requestId": 2}}),
        );
        drop(feed);
        let started = Instant::now();
        let mut out = Vec::new();
        server
            .run(
                io::BufReader::new(Fed(fed, io::Cursor::new(Vec::new()))),
                &mut out,
            )
            .unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the wait ended"
        );
        let out: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["id"], 2);
        assert_eq!(out[0]["result"]["structuredContent"]["status"], "pending");
        assert_eq!(out[1], json!({"jsonrpc": "2.0", "id": 3, "result": {}}));
    }

    #[test]
    fn selection_changes_are_notified_to_subscribers() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut app = app(&sent);
        // Nothing is selected until the second read.
        let mut reads = 0;
        let mut server = Server::new(dir.path().to_path_buf(), move |target, command| {
            if command == (Command::GetSelection { view: None }) {
                reads += 1;
                if reads == 1 {
                    return Ok(Err("nothing selected".into()));
                }
            }
            app(target, command)
        })
        .with_watch_every(Duration::ZERO);
        let lines = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "resources/subscribe", "params": {"uri": "detente://selection"}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "resources/unsubscribe", "params": {"uri": "detente://selection"}}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "resources/subscribe", "params": {"uri": "detente://x"}}),
        ];
        let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut out = Vec::new();
        server.run(input.as_bytes(), &mut out).unwrap();
        let out: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            out[0]["result"]["capabilities"]["resources"],
            json!({"subscribe": true})
        );
        assert_eq!(out[1], json!({"jsonrpc": "2.0", "id": 2, "result": {}}));
        assert_eq!(
            out[2],
            json!({"jsonrpc": "2.0", "method": "notifications/resources/updated", "params": {"uri": "detente://selection"}})
        );
        assert_eq!(out[3], json!({"jsonrpc": "2.0", "id": 3, "result": {}}));
        assert_eq!(out[4]["error"]["code"], -32002);
        assert_eq!(out.len(), 5, "nothing is watched once unsubscribed");
    }

    #[test]
    fn a_watch_sends_with_its_own_call() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let app = app(&sent);
        let watched = RefCell::new(0);
        let mut server = Server::new(dir.path().to_path_buf(), app)
            .with_watch(|_, _| {
                *watched.borrow_mut() += 1;
                Err(io::Error::from(io::ErrorKind::ConnectionRefused))
            })
            .with_watch_every(Duration::ZERO);
        let lines = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "resources/subscribe", "params": {"uri": "detente://selection"}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
        ];
        let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
        server.run(input.as_bytes(), &mut Vec::new()).unwrap();
        drop(server);
        assert!(*watched.borrow() > 0, "the watch's call");
        let selections = sent
            .borrow()
            .iter()
            .filter(|c| matches!(c, (_, Command::GetSelection { .. })))
            .count();
        assert_eq!(selections, 1, "only the subscription's own read");
    }

    #[test]
    fn propose_patch_waits_for_the_decision() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        server.poll = Duration::from_millis(1);
        let result = call(
            &mut server,
            1,
            "propose_patch",
            json!({"patch": "diff --git a/a.rs b/a.rs\n", "title": "Fix", "timeout_seconds": 5}),
        );
        assert_eq!(
            result["structuredContent"],
            json!({"outcome": "proposal", "proposal": 4, "status": "accepted"})
        );
        let root = crate::git::Repo::discover(dir.path())
            .unwrap()
            .root()
            .to_path_buf();
        assert_eq!(
            sent.borrow()[0],
            (
                Target::New,
                Command::ProposePatch {
                    repo: root,
                    patch: "diff --git a/a.rs b/a.rs\n".into(),
                    title: Some("Fix".into()),
                }
            )
        );
        let waited = call(&mut server, 2, "await_patch", json!({"proposal": 4}));
        assert_eq!(waited["structuredContent"]["status"], "accepted");
        let cancelled = call(&mut server, 3, "cancel_patch", json!({"proposal": 4}));
        assert_eq!(cancelled["structuredContent"]["status"], "cancelled");
        assert_eq!(
            sent.borrow().last().unwrap(),
            &(Target::Window(5), Command::CancelProposal { proposal: 4 })
        );
        let edit = json!({"path": "a.rs", "old": "a", "new": "b"});
        for args in [json!({}), json!({"patch": "", "edits": [edit]})] {
            let refused = call(&mut server, 4, "propose_patch", args);
            assert_eq!(
                refused["content"][0]["text"],
                "propose_patch needs one of patch and edits"
            );
        }
    }

    #[test]
    fn a_pending_patch_names_its_files_with_unsaved_edits() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let mut unsaved = |patch: &str| {
            let proposed = call(&mut server, 1, "propose_patch", json!({ "patch": patch }));
            proposed["structuredContent"].clone()
        };
        let one = unsaved("--- a/edited.rs\n+++ b/edited.rs\n@@ -1 +1 @@\n-a\n+b\n");
        assert_eq!(
            (&one["status"], &one["unsaved"]),
            (&json!("pending"), &json!(["edited.rs"]))
        );
        assert!(in_patch(
            "rename from edited.rs\nrename to b.rs\n",
            Path::new("edited.rs")
        ));
        let other = "--- a/src/edited.rs\n+++ b/src/edited.rs\n@@ -1 +1 @@\n-edited.rs\n+b\n";
        assert!(!in_patch(other, Path::new("edited.rs")));
    }

    #[test]
    fn propose_patch_takes_edits() {
        let dir = repo();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), "one\ntwo\n").unwrap();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().join("src"), app(&sent));
        server.poll = Duration::from_millis(1);
        let mut propose = |edits: Value| {
            call(
                &mut server,
                1,
                "propose_patch",
                json!({"edits": edits, "timeout_seconds": 5}),
            )
        };
        let shown = propose(json!([{"path": "a.rs", "old": "two", "new": "2"}]));
        assert_eq!(shown["structuredContent"]["status"], "accepted");
        for (edits, refusal) in [
            (
                json!([{"path": "a.rs", "old": "o", "new": ""}]),
                "edit 1: src/a.rs has the old text 2 times; give more of what is around it",
            ),
            (json!([{"path": "a.rs", "old": "one"}]), "edit 1 needs new"),
            (
                json!([{"path": "a.rs", "old": "", "new": "x"}]),
                "edit 1 needs old text to replace",
            ),
        ] {
            assert_eq!(propose(edits)["content"][0]["text"], refusal);
        }
        let sent = sent.borrow();
        let patches: Vec<&str> = (sent.iter())
            .filter_map(|(_, command)| match command {
                Command::ProposePatch { patch, .. } => Some(patch.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            patches,
            [
                "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n one\n-two\n+2\n"
            ]
        );
    }

    #[test]
    fn get_messages_reads_the_focused_window_until_the_session_has_one() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let before = call(&mut server, 1, "get_messages", json!({}));
        assert_eq!(
            before["structuredContent"],
            json!({"outcome": "messages", "window": 6, "messages": [{"note": "why?"}]})
        );
        call(&mut server, 2, "open", json!({"path": "a.rs"}));
        let after = call(&mut server, 3, "get_messages", json!({}));
        assert_eq!(after["structuredContent"]["window"], 5);
        assert_eq!(
            after["structuredContent"]["asked"],
            json!([{
                "kind": "question", "id": 1, "title": "Which?", "pending": true,
                "read": "await_answer {\"question\":1,\"timeout_seconds\":0}",
            }]),
            "what is asked, with the call that reads its result"
        );
        let targets: Vec<Target> = sent.borrow().iter().map(|(t, _)| *t).collect();
        assert_eq!(targets[0], Target::Focused);
        assert_eq!(targets[2], Target::Window(5));
    }

    #[test]
    fn tour_findings_tours_the_session_window() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        server.poll = Duration::from_millis(1);
        let early = call(&mut server, 1, "tour_findings", json!({}));
        assert_eq!(early["content"][0]["text"], NO_WINDOW);
        call(&mut server, 2, "open", json!({"path": "a.rs"}));
        let pending = call(&mut server, 3, "tour_findings", json!({}));
        assert_eq!(
            pending["structuredContent"]["wait"],
            "detente wait tour 3 --window 5"
        );
        let next = pending["structuredContent"]["next"]
            .as_str()
            .unwrap_or_default();
        assert!(
            next.contains("background")
                && next.contains("await_tour")
                && next.contains("cancel_tour"),
            "the pending result says how to wait: {next}"
        );
        let done = call(&mut server, 4, "await_tour", json!({"tour": 3}));
        assert_eq!(done["structuredContent"]["status"], "done");
        assert_eq!(done["structuredContent"]["tour"], 3);
        assert_eq!(sent.borrow()[1], (Target::Window(5), Command::TourFindings));
    }

    #[test]
    fn the_list_of_tools_stays_short() {
        // An agent has all of it in its context.
        let size = tools().to_string().chars().count();
        assert!(size < 57_000, "{size} characters");
    }

    #[test]
    fn the_first_pending_result_of_a_session_says_how_to_wait() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let args = json!({"question": "Which?", "options": ["a", "b"]});
        let first = call(&mut server, 1, "ask", args.clone());
        assert!(first["structuredContent"]["next"].is_string(), "{first}");
        let again = call(&mut server, 2, "ask", args);
        let again = &again["structuredContent"];
        assert_eq!(again["status"], "pending");
        assert_eq!(again["wait"], "detente wait question 7 --window 5");
        assert_eq!(again["next"], Value::Null, "{again}");
    }

    #[test]
    fn settled_conflicts_are_told_without_their_texts() {
        let conflict = |conflict, state, result: Option<&str>| command::ConflictState {
            conflict,
            line: 1 + conflict,
            state,
            by: result.map(|_| command::Owner::Agent),
            note: result.map(|_| "the newer one".into()),
            ours: "a".into(),
            base: "b".into(),
            theirs: "c".into(),
            result: result.map(str::to_owned),
        };
        let file = command::ConflictFile {
            path: "a.rs".into(),
            staged: false,
            conflicts: vec![
                conflict(0, command::Settled::Open, None),
                conflict(1, command::Settled::Wand, Some("ac")),
            ],
        };
        let dir = repo();
        let mut server = Server::new(dir.path().to_path_buf(), |_, command| {
            Ok(Ok(match command {
                Command::ResolveConflict { path, .. } => Outcome::Settled {
                    window: Some(5),
                    path,
                    conflict: Some(file.conflicts[1].clone()),
                    open_in_file: 1,
                    open: 1,
                    status: "1 conflict left".into(),
                },
                _ => Outcome::Conflicts {
                    window: Some(5),
                    repo: "/r".into(),
                    operation: Some("merge".into()),
                    open: 1,
                    files: vec![file.clone()],
                    other: Vec::new(),
                    status: "1 conflict left".into(),
                    running: false,
                },
            }))
        });
        let of = |answer: &Value| answer["structuredContent"]["files"][0]["conflicts"].clone();
        let short = json!({"conflict": 1, "line": 2, "state": "wand", "by": "agent",
            "note": "the newer one"});
        let read = of(&call(&mut server, 1, "get_conflicts", json!({})));
        assert_eq!(read[0]["ours"], "a", "an open one in full");
        assert_eq!(read[1], short);
        let read = of(&call(
            &mut server,
            2,
            "get_conflicts",
            json!({"settled": true}),
        ));
        assert_eq!(read[1]["ours"], "a");
        assert_eq!(read[1]["result"], "ac");

        let settle = |take| json!({"path": "a.rs", "conflict": 1, "take": take});
        let ours = call(&mut server, 3, "resolve_conflict", settle("ours"));
        assert_eq!(ours["structuredContent"]["conflict"], short);
        assert_eq!(ours["structuredContent"]["open_in_file"], 1);
        let wand = call(&mut server, 4, "resolve_conflict", settle("wand"));
        let wand = &wand["structuredContent"]["conflict"];
        assert_eq!(wand["result"], "ac", "what the wand made is news");
        assert_eq!(wand["ours"], Value::Null);
    }

    #[test]
    fn a_changed_layout_names_a_repository_once() {
        let dir = repo();
        let view = |view, repo: &str| command::ViewInfo {
            view,
            repo: repo.into(),
            path: "a.rs".into(),
            rev: None,
            base: None,
            agent: false,
            shows: None,
            edits: Default::default(),
        };
        let views = [view(1, ""), view(2, "/r"), view(3, "/r"), view(4, "/other")];
        let mut server = Server::new(dir.path().to_path_buf(), |_, _| {
            Ok(Ok(Outcome::Layout {
                window: 5,
                layout: Layout::Pane(command::Pane {
                    pane: Some(1),
                    views: vec![1, 2, 3, 4],
                    active: Some(1),
                }),
                views: views.to_vec(),
                focused: 1,
                side: None,
                held: false,
            }))
        });
        server.window = Some(5);
        let tree = json!({"layout": {"views": [1, 2, 3, 4]}});
        for (tool, args) in [
            ("focus", json!({"view": 1})),
            ("scroll", json!({"view": 1, "start_line": 2})),
            ("close", json!({"view": 9})),
            ("layout", tree),
        ] {
            let answer = call(&mut server, 1, tool, args);
            let answer = &answer["structuredContent"];
            assert_eq!(answer["repo"], "/r", "{tool}");
            let repos = [0, 1, 2, 3].map(|i| answer["views"][i]["repo"].clone());
            assert_eq!(
                repos,
                [json!(""), Value::Null, Value::Null, json!("/other")]
            );
        }
        let read = call(&mut server, 2, "get_layout", json!({}));
        assert_eq!(read["structuredContent"]["views"][1]["repo"], "/r");
    }

    #[test]
    fn removing_findings_answers_with_the_ids_left() {
        let dir = repo();
        let left = command::FindingState {
            id: 2,
            finding: command::Finding {
                severity: Default::default(),
                title: "t".into(),
                body: "long".into(),
                place: command::Place {
                    repo: "/r".into(),
                    path: "a.rs".into(),
                    rev: None,
                    lines: None,
                    diff: false,
                    base: None,
                    pull: None,
                },
            },
            status: Default::default(),
            comment: None,
            note: None,
            in_review: false,
            sent: false,
        };
        let mut server = Server::new(dir.path().to_path_buf(), |_, _| {
            Ok(Ok(Outcome::Findings {
                window: 5,
                findings: vec![left.clone()],
            }))
        });
        server.window = Some(5);
        let removed = call(&mut server, 1, "remove_findings", json!({"ids": [1]}));
        assert_eq!(
            removed["structuredContent"],
            json!({"outcome": "findings", "window": 5, "count": 1, "ids": [2]})
        );
    }

    #[test]
    fn review_findings_runs_in_the_session_window() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let early = call(&mut server, 1, "review_findings", json!({}));
        assert_eq!(early["content"][0]["text"], NO_WINDOW);
        call(&mut server, 2, "open", json!({"path": "a.rs"}));
        let done = call(&mut server, 3, "review_findings", json!({}));
        assert_eq!(
            done["structuredContent"],
            json!({"outcome": "reviewing_findings", "window": 5, "findings": [2]})
        );
        assert_eq!(
            sent.borrow()[1],
            (Target::Window(5), Command::ReviewFindings)
        );
    }

    #[test]
    fn mark_reviewed_names_the_repository() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let done = call(&mut server, 1, "mark_reviewed", json!({}));
        assert_eq!(
            done["structuredContent"],
            json!({"outcome": "snapshot", "commit": "abc"})
        );
        let root = crate::git::Repo::discover(dir.path())
            .unwrap()
            .root()
            .to_path_buf();
        assert_eq!(
            sent.borrow()[0],
            (Target::Focused, Command::MarkReviewed { repo: root })
        );
    }

    #[test]
    fn stage_and_commit_change_the_repository_and_tell_the_window() {
        let dir = repo();
        let d = dir.path();
        let git = |args: &[&str]| {
            let out = Std::new("git").args(args).current_dir(d).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        for (name, value) in [
            ("user.name", "Me"),
            ("user.email", "me@example.com"),
            ("commit.gpgsign", "false"),
        ] {
            git(&["config", name, value]);
        }
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(d.to_path_buf(), app(&sent));
        let lines: String = (1..=9).map(|n| format!("{n}\n")).collect();
        std::fs::write(d.join("a.rs"), &lines).unwrap();
        let staged = call(&mut server, 1, "stage", json!({"paths": ["."]}));
        let files = &staged["structuredContent"]["files"];
        assert_eq!(
            files[0],
            json!({"path": "a.rs", "change": "added", "staged": "all"})
        );
        // With no window, it is only made.
        let made = call(
            &mut server,
            2,
            "commit",
            json!({"message": "one\n\nbody\n"}),
        );
        let made = &made["structuredContent"];
        assert_eq!(made["subject"], "one");
        assert_eq!(made["commit"], git(&["rev-parse", "HEAD"]));
        assert!(made.get("window").is_none());
        let told = |sent: &(Target, Command)| matches!(sent.1, Command::Committed { .. });
        assert!(!sent.borrow().iter().any(told));

        call(&mut server, 3, "open", json!({"path": "a.rs"}));
        let edited = lines.replace("2\n", "two\n").replace("8\n", "eight\n");
        std::fs::write(d.join("a.rs"), edited).unwrap();
        let at = json!({"paths": ["a.rs"], "start_line": 8, "end_line": 8});
        let part = call(&mut server, 4, "stage", at);
        assert_eq!(part["structuredContent"]["files"][0]["staged"], "part");
        let made = call(&mut server, 5, "commit", json!({"message": "two"}));
        assert_eq!(made["structuredContent"]["window"], 5);
        assert!(git(&["show", "HEAD:a.rs"]).ends_with("7\neight\n9"));
        let commit = git(&["rev-parse", "HEAD"]);
        let root = crate::git::Repo::discover(d).unwrap().root().to_path_buf();
        assert_eq!(
            sent.borrow().last().unwrap(),
            &(
                Target::Window(5),
                Command::Committed {
                    repo: root,
                    base: format!("{commit}^"),
                    commit,
                    subject: "two".into(),
                }
            )
        );

        let status = call(&mut server, 6, "get_status", json!({}));
        let files = &status["structuredContent"]["files"];
        assert_eq!(
            files,
            &json!([
                {"path": "a.rs", "change": "modified", "staged": "no"},
                {"path": "edited.rs", "change": "unchanged", "staged": "no", "unsaved": true},
            ])
        );
        for (args, why) in [
            (json!({}), "stage needs paths"),
            (json!({"paths": ["no"]}), "nothing is changed in no"),
            (json!({"paths": ["../x"]}), "../x is not in"),
        ] {
            let refused = call(&mut server, 7, "stage", args);
            let said = refused["content"][0]["text"].as_str().unwrap();
            assert!(said.starts_with(why), "{said}");
        }
        let refused = call(&mut server, 8, "commit", json!({"message": "three"}));
        assert_eq!(
            refused["content"][0]["text"],
            "could not commit: nothing is staged"
        );
    }

    #[test]
    fn add_review_comments_runs_in_the_session_window() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let comment = json!({"path": "a.rs", "start_line": 2, "end_line": 3, "body": "why"});
        let removed = json!({"path": "a.rs", "side": "left", "start_line": 4, "body": "keep it"});
        let early = call(
            &mut server,
            1,
            "add_review_comments",
            json!({"comments": [comment]}),
        );
        assert_eq!(early["content"][0]["text"], NO_WINDOW);
        call(&mut server, 2, "open", json!({"path": "a.rs"}));
        for (args, refusal) in [
            (json!({}), "add_review_comments needs comments"),
            (
                json!({"comments": [{"path": "a.rs", "end_line": 2, "body": "b"}]}),
                "comment 1 (b): end_line needs start_line\nnothing was added",
            ),
            (
                json!({"comments": [{"path": "a.rs", "start_line": 1, "body": " "}]}),
                "comment 1 (a.rs): needs a body\nnothing was added",
            ),
            (
                json!({"comments": [{"path": "a.rs", "side": "old", "body": "b"}]}),
                "comment 1 (b): side must be left or right\nnothing was added",
            ),
        ] {
            let refused = call(&mut server, 3, "add_review_comments", args);
            assert_eq!(refused["content"][0]["text"], refusal);
        }
        let done = call(
            &mut server,
            4,
            "add_review_comments",
            json!({"comments": [comment, removed], "pull": 7}),
        );
        assert_eq!(
            done["structuredContent"],
            json!({"outcome": "reviewing", "window": 5, "pull": 7, "sending": 2, "pending": 0})
        );
        let review = call(&mut server, 5, "get_review", json!({}));
        assert_eq!(
            review["structuredContent"],
            json!({"outcome": "review", "window": 5, "pull": 12, "sending": false,
                "comments": [], "error": "no"})
        );
        assert_eq!(
            sent.borrow()[2],
            (Target::Window(5), Command::GetReview { pull: None })
        );
        for (args, refusal) in [
            (json!({}), "submit_review needs an event"),
            (
                json!({"event": "merge"}),
                "event must be comment, approve, or request_changes",
            ),
        ] {
            let refused = call(&mut server, 6, "submit_review", args);
            assert_eq!(refused["content"][0]["text"], refusal);
        }
        let submitted = call(
            &mut server,
            7,
            "submit_review",
            json!({"event": "request_changes", "body": "see the comments", "pull": 7}),
        );
        assert_eq!(
            submitted["structuredContent"],
            json!({"outcome": "review", "window": 5, "pull": 7, "sending": true, "comments": []})
        );
        assert_eq!(
            sent.borrow()[3],
            (
                Target::Window(5),
                Command::SubmitReview {
                    pull: Some(7),
                    event: crate::github::ReviewEvent::RequestChanges,
                    body: Some("see the comments".into()),
                }
            )
        );
        assert_eq!(
            sent.borrow()[1],
            (
                Target::Window(5),
                Command::AddReviewComments {
                    pull: Some(7),
                    comments: vec![
                        command::ReviewComment {
                            id: None,
                            path: dir.path().join("a.rs"),
                            side: Side::Right,
                            lines: Some(Lines { start: 2, end: 3 }),
                            body: "why".into(),
                        },
                        command::ReviewComment {
                            id: None,
                            path: dir.path().join("a.rs"),
                            side: Side::Left,
                            lines: Some(Lines { start: 4, end: 4 }),
                            body: "keep it".into(),
                        },
                    ],
                }
            )
        );

        let refused = call(&mut server, 8, "remove_review_comment", json!({}));
        let needs = "remove_review_comment needs a comment";
        assert_eq!(refused["content"][0]["text"], needs);
        let removing = json!({"comment": "PRRC_1"});
        let removing = call(&mut server, 9, "remove_review_comment", removing);
        assert_eq!(removing["structuredContent"]["sending"], true);
        assert_eq!(
            sent.borrow()[4],
            (
                Target::Window(5),
                Command::RemoveReviewComment {
                    pull: None,
                    comment: "PRRC_1".into(),
                }
            )
        );
    }

    #[test]
    fn review_threads_are_read_replied_to_and_resolved_in_the_session_window() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let early = call(&mut server, 1, "get_threads", json!({}));
        assert_eq!(early["content"][0]["text"], NO_WINDOW);
        call(&mut server, 2, "open", json!({"path": "a.rs"}));
        for (tool, args, refusal) in [
            (
                "reply_to_thread",
                json!({"body": "b"}),
                "reply_to_thread needs a thread",
            ),
            (
                "reply_to_thread",
                json!({"thread": "T_1", "body": " "}),
                "reply_to_thread needs a body",
            ),
            ("resolve_thread", json!({}), "resolve_thread needs a thread"),
            (
                "resolve_thread",
                json!({"thread": "T_1", "resolved": "no"}),
                "resolved must be a boolean",
            ),
        ] {
            let refused = call(&mut server, 3, tool, args);
            assert_eq!(refused["content"][0]["text"], refusal, "{tool}");
        }
        let threads = call(&mut server, 4, "get_threads", json!({"pull": 7}));
        assert_eq!(
            threads["structuredContent"],
            json!({"outcome": "threads", "window": 5, "pull": 7, "sending": false,
                "threads": []})
        );
        let replied = call(
            &mut server,
            5,
            "reply_to_thread",
            json!({"thread": "T_1", "body": "done"}),
        );
        assert_eq!(replied["structuredContent"]["outcome"], "review");
        call(&mut server, 6, "resolve_thread", json!({"thread": "T_1"}));
        call(
            &mut server,
            7,
            "resolve_thread",
            json!({"thread": "T_1", "resolved": false, "pull": 7}),
        );
        assert_eq!(
            sent.borrow()[1..],
            [
                (Target::Window(5), Command::GetThreads { pull: Some(7) }),
                (
                    Target::Window(5),
                    Command::ReplyToThread {
                        pull: None,
                        thread: "T_1".into(),
                        body: "done".into(),
                    }
                ),
                (
                    Target::Window(5),
                    Command::ResolveThread {
                        pull: None,
                        thread: "T_1".into(),
                        resolved: true,
                    }
                ),
                (
                    Target::Window(5),
                    Command::ResolveThread {
                        pull: Some(7),
                        thread: "T_1".into(),
                        resolved: false,
                    }
                ),
            ]
        );
        // The command defaults to resolving.
        let command: Command =
            serde_json::from_value(json!({"command": "resolve_thread", "thread": "T_1"})).unwrap();
        assert_eq!(
            command,
            Command::ResolveThread {
                pull: None,
                thread: "T_1".into(),
                resolved: true,
            }
        );
    }

    #[test]
    fn conflicts_are_read_and_settled_in_the_repository_s_conflict_tab() {
        let dir = repo();
        let d = dir.path();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(d.to_path_buf(), app(&sent));
        // The session's window is made for the first one.
        let read = call(&mut server, 1, "get_conflicts", json!({}));
        assert_eq!(
            read["structuredContent"],
            json!({"outcome": "conflicts", "window": 5, "repo": d, "operation": "merge",
                "open": 1, "files": [], "status": "1 conflict left"})
        );
        for (args, refusal) in [
            (
                json!({"conflict": 0, "take": "ours"}),
                "resolve_conflict needs a path",
            ),
            (
                json!({"path": "a.rs", "take": "ours"}),
                "resolve_conflict needs a conflict",
            ),
            (
                json!({"path": "a.rs", "conflict": 0}),
                "resolve_conflict needs one of take and text",
            ),
            (
                json!({"path": "a.rs", "conflict": 0, "take": "ours", "text": "x\n"}),
                "resolve_conflict needs one of take and text",
            ),
            (
                json!({"path": "a.rs", "conflict": 0, "take": "mine"}),
                "take must be ours, theirs, ours_then_theirs, theirs_then_ours, base, wand, or open",
            ),
        ] {
            let refused = call(&mut server, 2, "resolve_conflict", args);
            assert_eq!(refused["content"][0]["text"], refusal);
        }
        let settled = call(
            &mut server,
            3,
            "resolve_conflict",
            json!({"path": "a.rs", "conflict": 1, "take": "ours_then_theirs"}),
        );
        assert_eq!(
            settled["structuredContent"],
            json!({"outcome": "settled", "window": 5, "path": d.join("a.rs"),
                "open_in_file": 0, "open": 1, "status": "1 conflict left"})
        );
        call(
            &mut server,
            4,
            "resolve_conflict",
            json!({"path": "a.rs", "conflict": 0, "text": "x = 4\n", "repo": "."}),
        );
        assert_eq!(
            sent.borrow()[..],
            [
                (
                    Target::New,
                    Command::GetConflicts {
                        repo: d.to_path_buf()
                    }
                ),
                (
                    Target::Window(5),
                    Command::ResolveConflict {
                        repo: d.to_path_buf(),
                        path: d.join("a.rs"),
                        conflict: 1,
                        take: Some(command::Take::OursThenTheirs),
                        text: None,
                        replace: false,
                        note: None,
                    }
                ),
                (
                    Target::Window(5),
                    Command::ResolveConflict {
                        repo: d.join("."),
                        path: d.join(".").join("a.rs"),
                        conflict: 0,
                        take: None,
                        text: Some("x = 4\n".into()),
                        replace: false,
                        note: None,
                    }
                ),
            ]
        );

        sent.borrow_mut().clear();
        for (tool, args, refusal) in [
            ("mark_resolved", json!({}), "mark_resolved needs a path"),
            ("step_operation", json!({}), "step_operation needs a step"),
            (
                "step_operation",
                json!({"step": "commit"}),
                "step must be continue, skip, or abort",
            ),
        ] {
            let refused = call(&mut server, 5, tool, args);
            assert_eq!(refused["content"][0]["text"], refusal, "{tool}");
        }
        call(&mut server, 6, "mark_resolved", json!({"path": "a.rs"}));
        // Answered once the step that started running ends.
        let stepped = call(&mut server, 7, "step_operation", json!({"step": "abort"}));
        assert_eq!(stepped["structuredContent"]["running"], Value::Null);
        assert_eq!(
            sent.borrow()[..],
            [
                (
                    Target::Window(5),
                    Command::MarkResolved {
                        repo: d.to_path_buf(),
                        path: d.join("a.rs"),
                    }
                ),
                (
                    Target::Window(5),
                    Command::StepOperation {
                        repo: d.to_path_buf(),
                        step: command::OperationStep::Abort,
                    }
                ),
                (
                    Target::Window(5),
                    Command::GetConflicts {
                        repo: d.to_path_buf()
                    }
                ),
            ]
        );
    }

    #[test]
    fn misnamed_arguments_are_refused_and_nulls_are_absent() {
        let dir = repo();
        let d = dir.path();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(d.to_path_buf(), app(&sent));
        for (tool, args, refusal) in [
            (
                "highlight",
                json!({"view": 1, "line": 4}),
                "highlight has no argument line; it takes end_column, end_line, path, start_column, \
                 start_line, style, view",
            ),
            (
                "raise",
                json!({"view": 1}),
                "raise takes no arguments, not view",
            ),
            (
                "add_findings",
                json!({"findings": [{"title": "a", "path": "a.rs"},
                    {"title": "b", "file": "a.rs"}, {"title": "c", "path": "a.rs", "diff": 1}]}),
                "finding 2 (b) has no argument file; it takes base, body, diff, end_line, path, \
                 pull, repo, rev, severity, start_line, title\n\
                 finding 3 (c): diff must be a boolean\n\
                 nothing was added",
            ),
            (
                "tour",
                json!({"steps": [{"path": "a.rs", "note": "n",
                    "highlights": [{"start_line": 1, "text": "x"}]}]}),
                "step 1 (n): highlight 1 has no argument text; it takes end_line, note, \
                 start_line, style\nnothing was added",
            ),
            (
                "tour",
                json!({"steps": {"path": "a.rs", "note": "n"}}),
                "steps must be an array",
            ),
            (
                "ask",
                json!({"question": "q", "options": ["yes", 2]}),
                "option 2 needs an object of arguments\nnothing was added",
            ),
            (
                "draft_pull_request",
                json!({"title": "t", "draft": "yes"}),
                "draft must be a boolean",
            ),
            (
                "ask",
                json!({"question": "q", "options": [{"label": "a", "path": "a.rs", "diff": 1}]}),
                "option 1 (a): diff must be a boolean\nnothing was added",
            ),
        ] {
            let refused = call(&mut server, 1, tool, args);
            assert_eq!(refused["content"][0]["text"], refusal, "{tool}");
        }
        assert!(sent.borrow().is_empty());

        // As some clients send the arguments left out.
        let asked = call(
            &mut server,
            2,
            "ask",
            json!({"question": "q", "free_text": null, "timeout_seconds": null,
                "options": [{"label": "a", "path": null, "patch": null, "start_line": null}]}),
        );
        assert_eq!(asked["isError"], false, "{asked}");
        assert!(matches!(
            &sent.borrow()[0].1,
            Command::Ask { question } if question.options[0].anchor.is_none()
        ));
        sent.borrow_mut().clear();
        let labels = json!({"question": "q", "options": ["yes", {"label": "no"}]});
        let asked = call(&mut server, 2, "ask", labels);
        assert_eq!(asked["isError"], false, "{asked}");
        assert!(matches!(
            &sent.borrow()[0].1,
            Command::Ask { question }
                if question.options.iter().map(|o| o.label.as_str()).eq(["yes", "no"])
        ));
        let layout = call(&mut server, 3, "layout", json!({"layout": null}));
        assert_eq!(layout["content"][0]["text"], "layout needs a layout");
        assert_eq!(
            server.call("list_findings", &Value::Null).unwrap()["findings"],
            json!([])
        );
    }

    #[test]
    fn tour_waits_for_the_user() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        server.poll = Duration::from_millis(1);
        let refused = call(&mut server, 1, "tour", json!({"steps": []}));
        assert_eq!(refused["content"][0]["text"], "a tour needs steps");
        let refused = call(&mut server, 2, "tour", json!({"steps": [{"path": "a.rs"}]}));
        assert_eq!(
            refused["content"][0]["text"],
            "step 1 (a.rs): needs a note\nnothing was added"
        );
        let refused = call(
            &mut server,
            2,
            "tour",
            json!({"steps": [{"note": "n", "path": "a.rs", "highlights": [{"note": "x"}]}]}),
        );
        assert_eq!(
            refused["content"][0]["text"],
            "step 1 (n): highlight 1 needs start_line\nnothing was added"
        );
        let refused = call(
            &mut server,
            2,
            "tour",
            json!({"steps": [{"note": "n", "path": "a.rs", "pull": "12"}]}),
        );
        assert_eq!(
            refused["content"][0]["text"],
            "step 1 (n): pull is a number\nnothing was added"
        );

        let pending = call(
            &mut server,
            3,
            "tour",
            json!({
                "steps": [
                    {"note": "here", "path": "a.rs:2-3", "highlights": [
                        {"start_line": 5, "end_line": 6, "style": "warning", "note": "caller"},
                    ]},
                    {"note": "*changed*", "path": "b.rs", "diff": true, "base": "main"},
                ],
                "timeout_seconds": 0,
            }),
        );
        assert_eq!(pending["structuredContent"]["status"], "pending");
        assert_eq!(server.window, Some(5));
        let done = call(&mut server, 4, "await_tour", json!({"tour": 3}));
        assert_eq!(
            done["structuredContent"],
            json!({"outcome": "tour", "tour": 3, "status": "done", "step": 1, "reactions": [
                {"finding": 4, "seen": true, "verdict": "agree"}, {}
            ]})
        );
        let cancelled = call(&mut server, 5, "cancel_tour", json!({"tour": 3}));
        assert_eq!(cancelled["structuredContent"]["status"], "cancelled");

        let root = crate::git::Repo::discover(dir.path())
            .unwrap()
            .root()
            .to_path_buf();
        let step = |note: &str, path: &str, lines, diff, base: Option<&str>| command::Step {
            note: note.into(),
            place: command::Place {
                repo: root.clone(),
                path: dir.path().join(path),
                rev: None,
                lines,
                diff,
                base: base.map(Into::into),
                pull: None,
            },
            highlights: Vec::new(),
        };
        let mut first = step(
            "here",
            "a.rs",
            Some(Lines { start: 2, end: 3 }),
            false,
            None,
        );
        first.highlights = vec![command::Mark {
            lines: Lines { start: 5, end: 6 },
            style: Some(Style::Warning),
            note: Some("caller".into()),
        }];
        assert_eq!(
            sent.borrow()[0],
            (
                Target::New,
                Command::Tour {
                    steps: vec![first, step("*changed*", "b.rs", None, true, Some("main")),]
                }
            )
        );
    }

    #[test]
    fn findings_are_added_and_read() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let text = |result: Value| result["content"][0]["text"].as_str().unwrap().to_owned();
        assert_eq!(
            text(call(&mut server, 1, "list_findings", json!({}))),
            NO_WINDOW
        );
        assert_eq!(
            text(call(
                &mut server,
                2,
                "add_findings",
                json!({"findings": []})
            )),
            "add_findings needs findings"
        );
        assert_eq!(
            text(call(
                &mut server,
                3,
                "add_findings",
                json!({"findings": [{"title": "t", "path": "a.rs", "severity": "huge"}]})
            )),
            "finding 1 (t): severity must be high, medium, or low\nnothing was added"
        );
        assert_eq!(
            text(call(
                &mut server,
                4,
                "add_findings",
                json!({"findings": [{"title": "t"}, {"title": "u", "path": "a.rs"}, {"path": "a.rs"}]})
            )),
            "finding 1 (t): needs a path\nfinding 3 (a.rs): needs a title\nnothing was added"
        );

        let added = call(
            &mut server,
            5,
            "add_findings",
            json!({"findings": [
                {"title": "leak", "body": "*here*", "path": "a.rs:4", "severity": "high"},
                {"title": "naming", "path": "b.rs", "diff": true},
            ]}),
        );
        let root = crate::git::Repo::discover(dir.path())
            .unwrap()
            .root()
            .to_path_buf();
        assert_eq!(
            added["structuredContent"],
            json!({
                "outcome": "findings",
                "window": 5,
                "count": 2,
                "ids": [1, 2],
                "wait": "detente wait message --window 5",
            })
        );
        let place = |path: &str, lines, diff| command::Place {
            repo: root.clone(),
            path: dir.path().join(path),
            rev: None,
            lines,
            diff,
            base: None,
            pull: None,
        };
        let finding = |severity, title: &str, body: &str, place| command::Finding {
            severity,
            title: title.into(),
            body: body.into(),
            place,
        };
        assert_eq!(
            sent.borrow().last().unwrap().1,
            Command::AddFindings {
                findings: vec![
                    finding(
                        command::Severity::High,
                        "leak",
                        "*here*",
                        place("a.rs", Some(Lines { start: 4, end: 4 }), false),
                    ),
                    finding(
                        command::Severity::Medium,
                        "naming",
                        "",
                        place("b.rs", None, true)
                    ),
                ]
            }
        );
        assert_eq!(server.window, Some(5));
        let listed = call(&mut server, 6, "list_findings", json!({}));
        assert_eq!(listed["structuredContent"]["window"], 5);
        call(
            &mut server,
            7,
            "update_finding",
            json!({"finding": 2, "severity": "low", "title": "names", "status": "fixed",
                "note": "renamed"}),
        );
        assert_eq!(
            sent.borrow().last().unwrap(),
            &(
                Target::Window(5),
                Command::UpdateFinding {
                    finding: 2,
                    severity: Some(command::Severity::Low),
                    title: Some("names".into()),
                    body: None,
                    lines: None,
                    fixed: true,
                    note: Some("renamed".into()),
                }
            )
        );
        let other = json!({"finding": 2, "status": "dismissed"});
        assert_eq!(
            call(&mut server, 8, "update_finding", other)["content"][0]["text"],
            "status can only be fixed: the user says the rest"
        );
    }

    #[test]
    fn ask_waits_for_the_answer() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        server.poll = Duration::from_millis(1);
        let result = call(
            &mut server,
            1,
            "ask",
            json!({
                "question": "Which?",
                "options": [
                    {"label": "a", "path": "a.rs:2-3"},
                    {"label": "b"},
                    {"label": "c", "path": "a.rs", "diff": true, "base": "main"},
                    {"label": "d", "patch": "--- a/a.rs\n"},
                ],
                "timeout_seconds": 5,
            }),
        );
        assert_eq!(
            result["structuredContent"],
            json!({"outcome": "answer", "question": 7, "status": "answered", "chosen": [1], "labels": ["b"]})
        );
        let sent = sent.borrow();
        let root = crate::git::Repo::discover(dir.path())
            .unwrap()
            .root()
            .to_path_buf();
        assert_eq!(
            sent[0],
            (
                Target::New,
                Command::Ask {
                    question: command::Question {
                        text: "Which?".into(),
                        options: vec![
                            command::Choice {
                                label: "a".into(),
                                anchor: Some(command::Anchor {
                                    repo: root.clone(),
                                    path: dir.path().join("a.rs"),
                                    rev: None,
                                    lines: Some(Lines { start: 2, end: 3 }),
                                    diff: false,
                                    base: None,
                                    pull: None,
                                }),
                                patch: None,
                            },
                            command::Choice {
                                label: "b".into(),
                                anchor: None,
                                patch: None,
                            },
                            command::Choice {
                                label: "c".into(),
                                anchor: Some(command::Anchor {
                                    repo: root.clone(),
                                    path: dir.path().join("a.rs"),
                                    rev: None,
                                    lines: None,
                                    diff: true,
                                    base: Some("main".into()),
                                    pull: None,
                                }),
                                patch: None,
                            },
                            command::Choice {
                                label: "d".into(),
                                anchor: None,
                                patch: Some(command::PatchAnchor {
                                    repo: root,
                                    patch: "--- a/a.rs\n".into(),
                                }),
                            },
                        ],
                        multiple: false,
                        free_text: false,
                    }
                }
            )
        );
        assert_eq!(sent.len(), 4, "asked, then checked until answered");
        assert_eq!(server.window, Some(5), "ask makes the session's window");
    }

    #[test]
    fn unanswered_questions_are_pending_until_awaited() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        server.poll = Duration::from_millis(1);
        let mut server = server.with_exe(|| "/opt/my apps/detente".into());
        let ask = json!({"question": "Why?", "free_text": true});
        let pending = call(&mut server, 1, "ask", ask);
        assert_eq!(
            pending["structuredContent"],
            json!({
                "outcome": "answer", "question": 7, "status": "pending",
                "wait": "'/opt/my apps/detente' wait question 7 --window 5",
                "next": "Run `wait` as a background shell command (in Claude Code, Bash with run_in_background) and go on; you are told when it exits, with the user's result as JSON. If it was stopped and printed none, run it again: the question is still open. Do not run it in the foreground, sleep, poll, or call await_answer: each stalls you until the user decides, and they cannot talk to you meanwhile. If they answer in the chat instead, call cancel_question.",
            }),
            "ask does not wait unless told to"
        );
        let answered = call(&mut server, 2, "await_answer", json!({"question": 7}));
        assert_eq!(answered["structuredContent"]["status"], "answered");
        let cancelled = call(&mut server, 3, "cancel_question", json!({"question": 7}));
        assert_eq!(cancelled["structuredContent"]["status"], "cancelled");

        let text = |result: Value| result["content"][0]["text"].as_str().unwrap().to_owned();
        assert_eq!(
            text(call(&mut server, 4, "ask", json!({"question": "?"}))),
            "a question needs options or free_text"
        );
        assert_eq!(
            text(call(
                &mut server,
                5,
                "ask",
                json!({"question": "?", "options": [{}]})
            )),
            "option 1: needs a label\nnothing was added"
        );
        assert_eq!(
            text(call(
                &mut server,
                6,
                "ask",
                json!({"question": "?", "options": [{"label": "a", "path": "a.rs", "patch": "p"}]})
            )),
            "option 1 (a): takes a path or a patch, not both\nnothing was added"
        );
    }

    #[test]
    fn layout_sends_the_tree() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        call(&mut server, 1, "open", json!({"path": "a.rs"}));
        let tree = json!({"split": "row", "children": [{"views": [1]}, {"views": [2], "pane": 3}]});
        let result = call(&mut server, 2, "layout", json!({ "layout": tree }));
        assert_eq!(result["isError"], false);
        assert_eq!(result["structuredContent"]["layout"], tree);
        let bad = call(
            &mut server,
            3,
            "layout",
            json!({"layout": {"split": "diagonal"}}),
        );
        assert_eq!(bad["isError"], true);
        assert!(
            bad["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("layout must be")
        );
        assert_eq!(sent.borrow().len(), 2, "a bad layout is not sent");

        let closed = call(&mut server, 4, "close", json!({"view": 1}));
        assert_eq!(closed["structuredContent"]["layout"]["views"], json!([2]));
        assert_eq!(sent.borrow().last().unwrap().1, Command::Close { view: 1 });
        let bare = call(&mut server, 5, "close", json!({}));
        assert_eq!(bare["content"][0]["text"], "close needs a view");

        let raised = call(&mut server, 6, "raise", json!({}));
        assert_eq!(raised["structuredContent"]["outcome"], "raised");
        assert_eq!(raised["structuredContent"]["raised"], true);
        assert_eq!(sent.borrow().last().unwrap().1, Command::Raise);

        let focused = call(&mut server, 7, "focus", json!({"view": 2}));
        assert_eq!(focused["structuredContent"]["layout"]["active"], 2);
        assert_eq!(
            sent.borrow().last().unwrap().1,
            Command::Focus {
                view: Some(2),
                pane: None
            }
        );
        let bare = call(&mut server, 8, "focus", json!({}));
        assert_eq!(bare["content"][0]["text"], "focus needs a view or a pane");

        call(
            &mut server,
            9,
            "scroll",
            json!({"view": 2, "start_line": 10, "end_line": 20}),
        );
        assert_eq!(
            sent.borrow().last().unwrap().1,
            Command::Scroll {
                view: 2,
                lines: Some(Lines { start: 10, end: 20 }),
                path: None,
            }
        );
        let lineless = call(&mut server, 10, "scroll", json!({"view": 2}));
        assert_eq!(
            lineless["content"][0]["text"],
            "scroll needs start_line or a path"
        );
        call(
            &mut server,
            10,
            "scroll",
            json!({"view": 2, "path": "b.rs"}),
        );
        assert_eq!(
            sent.borrow().last().unwrap().1,
            Command::Scroll {
                view: 2,
                lines: None,
                path: Some(dir.path().join("b.rs")),
            }
        );

        let visible = call(&mut server, 11, "get_visible", json!({}));
        assert_eq!(
            visible["structuredContent"]["panes"],
            json!([{"pane": 1, "view": 1, "repo": "/r", "path": "a.rs", "lines": {"start": 1, "end": 40}}])
        );
    }

    #[test]
    fn bad_arguments_are_tool_errors() {
        let dir = repo();
        let sent = RefCell::new(Vec::new());
        let mut server = Server::new(dir.path().to_path_buf(), app(&sent));
        let text = |result: Value| {
            assert_eq!(result["isError"], true);
            result["content"][0]["text"].as_str().unwrap().to_owned()
        };
        assert_eq!(
            text(call(&mut server, 1, "open", json!({}))),
            "open needs a path"
        );
        assert_eq!(
            text(call(
                &mut server,
                2,
                "open",
                json!({"path": "a", "start_line": 5, "end_line": 2})
            )),
            "lines 5-2 are not a range of 1-based lines"
        );
        call(&mut server, 3, "open", json!({"path": "a"}));
        assert!(
            text(call(
                &mut server,
                4,
                "highlight",
                json!({"view": 1, "start_line": 1, "style": "loud"})
            ))
            .starts_with("style: ")
        );
        assert_eq!(
            text(call(
                &mut server,
                40,
                "highlight",
                json!({"view": 1, "start_line": 1, "start_column": 2})
            )),
            "start_column and end_column go together"
        );
        assert_eq!(
            text(call(&mut server, 5, "nope", json!({}))),
            "unknown tool nope"
        );
    }

    #[test]
    fn an_unreachable_app_is_a_tool_error() {
        let dir = repo();
        let mut server = Server::new(dir.path().to_path_buf(), |_, _| {
            Err(io::Error::from(io::ErrorKind::ConnectionRefused))
        });
        let result = call(&mut server, 1, "open", json!({"path": "a"}));
        assert_eq!(result["isError"], true);
        assert!(
            result["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("could not reach the detente app")
        );
    }
}
