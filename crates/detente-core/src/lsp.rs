//! Language servers (ARCH-4): a client of the Language Server Protocol over a server's
//! standard input and output, and the servers of each work tree and language.
//!
//! A server answers go to definition, references, and hover for the work tree's files
//! (NAVIGA-1, NAVIGA-2, NAVIGA-7). Other revisions, and a server that cannot answer, are
//! searched with `git grep` instead ([`crate::git::Repo::definitions`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime};

use lsp_types::{
    CallHierarchyIncomingCall, GotoDefinitionResponse, Hover, PublishDiagnosticsParams, Uri,
};
use serde_json::{Value, json};

use crate::git::{self, Repo};
use crate::navigate::{Declared, Location};
use crate::settings;

/// How a file changed on disk, as `workspace/didChangeWatchedFiles` numbers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileChange {
    Created = 1,
    Changed = 2,
    Deleted = 3,
}

/// What of a work tree differs from its commit, read to tell what changed on disk since
/// ([`changes_since`]).
#[derive(Debug, Clone, Default)]
pub struct DiskState {
    head: Option<String>,
    /// Each changed file: its size and modification time (none when it is not there), and
    /// whether it is new.
    files: BTreeMap<PathBuf, (Option<(u64, SystemTime)>, bool)>,
}

impl DiskState {
    /// Reads the work tree of `repo`.
    pub fn read(repo: &Repo) -> Result<DiskState, git::Error> {
        let files = repo.changed_files()?.into_iter().map(|(path, new)| {
            let stamp = stamp(&repo.root().join(&path));
            (path, (stamp, new))
        });
        Ok(DiskState {
            head: repo.head_id(),
            files: files.collect(),
        })
    }
}

/// The size and modification time of the file at `path`.
fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// The files of `repo`'s work tree that changed on disk from `old` to `new`, by path: those
/// edited, made, or deleted, and those a commit, checkout, or reset changed.
pub fn changes_since(repo: &Repo, old: &DiskState, new: &DiskState) -> Vec<(PathBuf, FileChange)> {
    let on_disk = |path: &Path| match stamp(&repo.root().join(path)) {
        Some(_) => FileChange::Changed,
        None => FileChange::Deleted,
    };
    let mut changes = BTreeMap::new();
    // The commit moved: its files changed too, though `git status` names none of them.
    if let (Some(from), Some(to)) = (&old.head, &new.head)
        && from != to
    {
        for path in repo.files_between(from, to).unwrap_or_default() {
            let change = on_disk(&path);
            changes.insert(path, change);
        }
    }
    let paths: BTreeSet<&PathBuf> = old.files.keys().chain(new.files.keys()).collect();
    for path in paths {
        let change = match (old.files.get(path), new.files.get(path)) {
            (Some((was, _)), Some((is, _))) if was == is => continue,
            (_, Some((None, _))) => FileChange::Deleted,
            (None, Some((Some(_), true))) | (Some((None, _)), Some(_)) => FileChange::Created,
            (_, Some(_)) => FileChange::Changed,
            // No longer listed: reverted, committed, or an untracked file removed.
            (_, None) => on_disk(path),
        };
        changes.insert(path.clone(), change);
    }
    changes.into_iter().collect()
}

/// A language with a server: its name in the settings, its files' extensions with the
/// language id each is opened as, the command of its default server, and how that server is
/// installed: a command that installs it (empty when the system's package manager does), and
/// what to tell the user.
#[derive(Debug, PartialEq, Eq)]
pub struct Language {
    pub name: &'static str,
    pub extensions: &'static [(&'static str, &'static str)],
    pub command: &'static [&'static str],
    pub install: &'static [&'static str],
    pub how: &'static str,
}

/// How clangd is installed: with the system's package manager.
const CLANGD: &str = "Install it with your package manager: `xcode-select --install` on macOS, \
                      `apt install clangd` on Debian and Ubuntu, `dnf install clang-tools-extra` \
                      on Fedora.";

/// The languages with servers, and the servers started for them by default when found.
pub const LANGUAGES: &[Language] = &[
    Language {
        name: "rust",
        extensions: &[("rs", "rust")],
        command: &["rust-analyzer"],
        install: &["rustup", "component", "add", "rust-analyzer"],
        how: "Install it with `rustup component add rust-analyzer`.",
    },
    Language {
        name: "go",
        extensions: &[("go", "go")],
        command: &["gopls"],
        install: &["go", "install", "golang.org/x/tools/gopls@latest"],
        how: "Install it with `go install golang.org/x/tools/gopls@latest`.",
    },
    Language {
        name: "python",
        extensions: &[("py", "python"), ("pyi", "python")],
        command: &["pyright-langserver", "--stdio"],
        install: &["npm", "install", "-g", "pyright"],
        how: "Install it with `npm install -g pyright`.",
    },
    Language {
        name: "typescript",
        extensions: &[
            ("ts", "typescript"),
            ("mts", "typescript"),
            ("cts", "typescript"),
            ("tsx", "typescriptreact"),
        ],
        command: &["typescript-language-server", "--stdio"],
        install: &[
            "npm",
            "install",
            "-g",
            "typescript-language-server",
            "typescript",
        ],
        how: "Install it with `npm install -g typescript-language-server typescript`.",
    },
    Language {
        name: "javascript",
        extensions: &[
            ("js", "javascript"),
            ("mjs", "javascript"),
            ("cjs", "javascript"),
            ("jsx", "javascriptreact"),
        ],
        command: &["typescript-language-server", "--stdio"],
        install: &[
            "npm",
            "install",
            "-g",
            "typescript-language-server",
            "typescript",
        ],
        how: "Install it with `npm install -g typescript-language-server typescript`.",
    },
    Language {
        name: "c",
        extensions: &[("c", "c"), ("h", "c")],
        command: &["clangd"],
        install: &[],
        how: CLANGD,
    },
    Language {
        name: "cpp",
        extensions: &[
            ("cc", "cpp"),
            ("cpp", "cpp"),
            ("cxx", "cpp"),
            ("hh", "cpp"),
            ("hpp", "cpp"),
            ("hxx", "cpp"),
        ],
        command: &["clangd"],
        install: &[],
        how: CLANGD,
    },
];

/// The language of `path`, by its extension, and the id it is opened as.
pub fn language_of(path: &Path) -> Option<(&'static Language, &'static str)> {
    let extension = path.extension()?.to_str()?;
    LANGUAGES.iter().find_map(|language| {
        let (_, id) = language
            .extensions
            .iter()
            .find(|(e, _)| e.eq_ignore_ascii_case(extension))?;
        Some((language, *id))
    })
}

/// The name of the program `command` runs, without its directory.
pub fn program(command: &[String]) -> String {
    let program = command.first().map_or("", String::as_str);
    (Path::new(program).file_name())
        .map_or(program.into(), |name| name.to_string_lossy().into_owned())
}

/// Whether `program` can be run: a path to a file, or a name found in a `PATH` directory.
pub fn on_path(program: &str) -> bool {
    if Path::new(program).components().count() > 1 {
        return Path::new(program).is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

/// How long a server has to answer `initialize`.
const START_TIMEOUT: Duration = Duration::from_secs(20);

/// How long a server that is ended has to answer `shutdown`, and then to exit.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(500);

/// What a request is answered with: its result, or the error the server answered with.
type Reply = Result<Value, Refused>;

/// An error a server answers a request with.
struct Refused {
    code: i64,
    message: String,
}

impl From<String> for Refused {
    /// An error of this side's, which has no code.
    fn from(message: String) -> Self {
        Refused { code: 0, message }
    }
}

/// The code of the error that says a file changed while the server worked on the answer: it has
/// one when it is asked again.
const CONTENT_MODIFIED: i64 = -32801;

/// How long a request answered with [`CONTENT_MODIFIED`] waits before each time it is made again.
const ASK_AGAIN: [Duration; 2] = [Duration::from_millis(50), Duration::from_millis(250)];

/// What is to be written to a server. One thread writes it, so that nobody who sends something
/// waits for a server that does not read.
#[derive(Default)]
struct Outbox {
    messages: VecDeque<Message>,
    /// Nothing more is taken, and the server's input ends once this is written.
    ended: bool,
}

struct Message {
    value: Value,
    /// The file whose whole text it gives the server anew.
    text_of: Option<PathBuf>,
}

/// The part of a client the threads that write to the server and read from it share.
struct Shared {
    next_id: AtomicI64,
    outbox: Mutex<Outbox>,
    /// Told when `outbox` changes.
    queued: Condvar,
    /// Requests waiting for their answer, by id.
    pending: Mutex<HashMap<i64, mpsc::Sender<Reply>>>,
    /// Set once the server's output ends: it stopped.
    closed: AtomicBool,
    /// The last line of the server's log (its standard error).
    logged: Mutex<String>,
    /// The last line of its log that is an error of a program it ran, as cargo writes them.
    error: Mutex<Option<String>>,
    /// The workspace folders, for `workspace/workspaceFolders`.
    folders: Value,
    /// The diagnostics the server last published for each file, by its path as published.
    diagnostics: Mutex<HashMap<PathBuf, Vec<lsp_types::Diagnostic>>>,
    /// How many times the server published diagnostics.
    published: AtomicU64,
    /// The server's settings (`lsp.settings` in the settings file): null when there are none.
    settings: Value,
    /// The work the server said it began and has not ended, oldest first.
    progress: Mutex<Vec<Work>>,
    status: Mutex<Status>,
}

/// What a server last said of itself as a whole (`experimental/serverStatus`), which few do.
#[derive(Default)]
struct Status {
    trouble: Option<Trouble>,
    /// Whether it has not read the whole work tree yet.
    loading: bool,
}

/// Why a server that runs can not do its work, or not all of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trouble {
    /// Whether it is an error, else a warning.
    pub error: bool,
    pub message: String,
}

impl Trouble {
    /// The first line of the message.
    pub fn line(&self) -> &str {
        self.message.lines().next().unwrap_or_default()
    }
}

/// Work a server reports the progress of.
struct Work {
    token: Value,
    title: String,
    message: Option<String>,
}

impl Shared {
    /// Queues `value` to be written to the server.
    fn send(&self, value: Value) -> Result<(), String> {
        let text_of = None;
        self.queue(Message { value, text_of })
    }

    /// Queues `message`. A text that waits to be written is not when the next one is of the same
    /// file: a server that hangs gets only the last.
    fn queue(&self, message: Message) -> Result<(), String> {
        let mut outbox = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
        if outbox.ended {
            return Err(STOPPED.into());
        }
        let last = outbox.messages.back();
        if message.text_of.is_some() && last.is_some_and(|last| last.text_of == message.text_of) {
            outbox.messages.pop_back();
        }
        outbox.messages.push_back(message);
        self.queued.notify_one();
        Ok(())
    }

    /// The next message to write, waited for; none once the server is to end.
    fn next(&self) -> Option<Message> {
        let mut outbox = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(message) = outbox.messages.pop_front() {
                return Some(message);
            }
            if outbox.ended {
                return None;
            }
            outbox = (self.queued.wait(outbox)).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// Ends the server's input once what is queued is written.
    fn finish(&self) {
        let mut outbox = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
        outbox.ended = true;
        self.queued.notify_one();
    }

    /// Notes that the server stopped, which is the answer to what waits for one.
    fn stop(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        for (_, waiting) in pending.drain() {
            let _ = waiting.send(Err(STOPPED.to_owned().into()));
        }
        drop(pending);
        let mut outbox = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
        outbox.messages.clear();
        drop(outbox);
        self.finish();
    }

    /// `error`, with the last line of the server's log when there is one.
    fn with_log(&self, error: &str) -> String {
        let logged = self.logged.lock().unwrap_or_else(|e| e.into_inner());
        match logged.is_empty() {
            true => error.to_owned(),
            false => format!("{error}: {logged}"),
        }
    }

    /// Sends request `method` and waits up to `timeout` for its result. One that a file changed
    /// under is made again.
    fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let until = Instant::now() + timeout;
        let mut again = ASK_AGAIN.into_iter();
        loop {
            let refused = match self.ask(method, params.clone(), until - Instant::now()) {
                Ok(result) => return Ok(result),
                Err(refused) => refused,
            };
            match again.next().filter(|_| refused.code == CONTENT_MODIFIED) {
                Some(wait) if Instant::now() + wait < until => std::thread::sleep(wait),
                _ => return Err(refused.message),
            }
        }
    }

    /// Sends request `method` once and waits up to `timeout` for its answer.
    fn ask(&self, method: &str, params: Value, timeout: Duration) -> Reply {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        let pending = || self.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending().insert(id, tx);
        // Checked after waiting is noted, so a server stopping meanwhile is not missed.
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let sent = match self.closed.load(Ordering::SeqCst) {
            true => Err(STOPPED.to_owned()),
            false => self.send(message),
        };
        if let Err(error) = sent {
            pending().remove(&id);
            return Err(error.into());
        }
        match rx.recv_timeout(timeout) {
            Ok(reply) => reply,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                pending().remove(&id);
                let _ = self.notify("$/cancelRequest", json!({"id": id}));
                let error = format!("the language server did not answer {method} in time");
                Err(error.into())
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(STOPPED.to_owned().into()),
        }
    }

    /// Sends notification `method`.
    fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// Keeps what a `$/progress` notification says of the server's work.
    fn progress(&self, params: &Value) {
        let (Some(token), Some(value)) = (params.get("token"), params.get("value")) else {
            return;
        };
        let text = |key| value.get(key).and_then(Value::as_str).map(str::to_owned);
        let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        match value.get("kind").and_then(Value::as_str) {
            Some("begin") => progress.push(Work {
                token: token.clone(),
                title: text("title").unwrap_or_default(),
                message: text("message"),
            }),
            Some("report") => {
                if let Some(work) = progress.iter_mut().find(|w| w.token == *token) {
                    // A report without a message keeps the last one.
                    work.message = text("message").or_else(|| work.message.take());
                }
            }
            Some("end") => progress.retain(|w| w.token != *token),
            _ => {}
        }
    }

    /// Keeps what an `experimental/serverStatus` notification says of the server.
    fn say_status(&self, params: &Value) {
        let text = |key| params.get(key).and_then(Value::as_str);
        let error = match text("health") {
            Some("error") => Some(true),
            Some("warning") => Some(false),
            _ => None,
        };
        let message = text("message").unwrap_or("something is wrong, it does not say what");
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = Status {
            trouble: error.map(|error| Trouble {
                error,
                message: message.trim().to_owned(),
            }),
            loading: params.get("quiescent") == Some(&Value::Bool(false)),
        };
    }

    /// Answers a request the server made of the client.
    fn answer(&self, id: &Value, method: &str, params: Option<&Value>) {
        let result = match method {
            // What the settings say of each section asked for; null leaves its default.
            "workspace/configuration" => {
                let items = params
                    .and_then(|p| p.get("items"))
                    .and_then(Value::as_array);
                let sections = items.into_iter().flatten().map(|item| {
                    let section = item.get("section").and_then(Value::as_str);
                    at_section(&self.settings, section.unwrap_or_default())
                });
                Ok(Value::Array(sections.collect()))
            }
            "workspace/workspaceFolders" => Ok(self.folders.clone()),
            "client/registerCapability"
            | "client/unregisterCapability"
            | "window/workDoneProgress/create"
            | "window/showMessageRequest" => Ok(Value::Null),
            _ => Err(json!({"code": -32601, "message": format!("{method} is not supported")})),
        };
        let message = match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        };
        let _ = self.send(message);
    }
}

/// The value of `settings` at dotted `section`: all of them for none, null when missing.
fn at_section(settings: &Value, section: &str) -> Value {
    let mut at = settings;
    for key in section.split('.').filter(|key| !key.is_empty()) {
        at = at.get(key).unwrap_or(&Value::Null);
    }
    at.clone()
}

/// Reads one message: `None` at the end of the output, `Some(Value::Null)` for a message that
/// is not JSON.
fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0; length?];
    reader.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// How long the end of a stopped server's log is waited for.
const LOG_TIMEOUT: Duration = Duration::from_millis(100);

/// Reads the server's log so that its pipe never fills, keeping the last line and the last error.
fn log_loop(log: impl Read, shared: &Shared) {
    for line in BufReader::new(log).lines().map_while(Result::ok) {
        if line.starts_with("error") {
            let mut error = shared.error.lock().unwrap_or_else(|e| e.into_inner());
            *error = Some(line.trim().to_owned());
        }
        if !line.trim().is_empty() {
            let mut logged = shared.logged.lock().unwrap_or_else(|e| e.into_inner());
            *logged = line.trim().to_owned();
        }
    }
}

/// Hands the server's answers to the requests waiting for them and answers its requests,
/// until its output ends, and its log, which `logging` closes with.
fn read_loop(reader: impl Read, shared: Arc<Shared>, logging: mpsc::Receiver<()>) {
    let mut reader = BufReader::new(reader);
    while let Some(message) = read_message(&mut reader) {
        let method = message.get("method").and_then(Value::as_str);
        match (message.get("id"), method) {
            (Some(id), Some(method)) => shared.answer(id, method, message.get("params")),
            (Some(id), None) => {
                let waiting = id.as_i64().and_then(|id| {
                    let mut pending = shared.pending.lock().unwrap_or_else(|e| e.into_inner());
                    pending.remove(&id)
                });
                if let Some(waiting) = waiting {
                    let reply = match message.get("error") {
                        Some(error) => Err(Refused {
                            code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                            message: (error.get("message").and_then(Value::as_str))
                                .unwrap_or("the language server answered with an error")
                                .to_owned(),
                        }),
                        None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    let _ = waiting.send(reply);
                }
            }
            (None, Some("textDocument/publishDiagnostics")) => {
                let published = message
                    .get("params")
                    .cloned()
                    .and_then(|p| serde_json::from_value::<PublishDiagnosticsParams>(p).ok());
                if let Some(published) = published
                    && let Some(path) = path_of(published.uri.as_str())
                {
                    let mut diagnostics =
                        shared.diagnostics.lock().unwrap_or_else(|e| e.into_inner());
                    diagnostics.insert(path, published.diagnostics);
                    drop(diagnostics);
                    shared.published.fetch_add(1, Ordering::SeqCst);
                }
            }
            (None, Some("$/progress")) => {
                if let Some(params) = message.get("params") {
                    shared.progress(params);
                }
            }
            (None, Some("experimental/serverStatus")) => {
                if let Some(params) = message.get("params") {
                    shared.say_status(params);
                }
            }
            // Other notifications (log messages) are not shown.
            _ => {}
        }
    }
    let _ = logging.recv_timeout(LOG_TIMEOUT);
    shared.stop();
}

/// Writes what is queued for the server to `writer`, until the server is to end or no longer
/// takes it.
fn write_loop(mut writer: impl Write, shared: Arc<Shared>) {
    while let Some(message) = shared.next() {
        let body = message.value.to_string();
        let written = write!(writer, "Content-Length: {}\r\n\r\n{body}", body.len())
            .and_then(|()| writer.flush());
        if written.is_err() {
            return shared.stop();
        }
    }
}

/// Ends the server with process `child`: asks it to shut down, and kills it when it does not in
/// time.
fn end(shared: &Shared, child: Option<Child>) {
    let asked = (shared.call("shutdown", Value::Null, SHUTDOWN_TIMEOUT))
        .and_then(|_| shared.notify("exit", Value::Null));
    shared.finish();
    let Some(mut child) = child else {
        return;
    };
    let until = Instant::now() + SHUTDOWN_TIMEOUT;
    while asked.is_ok() && Instant::now() < until && matches!(child.try_wait(), Ok(None)) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
}

const STOPPED: &str = "the language server stopped";

/// A diagnostic a server published for a file of the work tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    /// Where it starts, its column in characters.
    pub location: Location,
    pub severity: Option<lsp_types::DiagnosticSeverity>,
    pub message: String,
    /// What reported it (`rustc`, `clippy`).
    pub source: Option<String>,
}

/// The edits a server asks for in one file of the work tree, their positions in its encoding
/// (see [`Client::apply`]).
#[derive(Debug, Clone, PartialEq)]
pub struct FileEdit {
    /// Relative to the work tree.
    pub path: PathBuf,
    pub edits: Vec<lsp_types::TextEdit>,
}

/// A code action that edits files (see [`Client::code_actions`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CodeAction {
    pub title: String,
    /// Whether the server marks it the fix to take.
    pub preferred: bool,
    pub edits: Vec<FileEdit>,
}

/// A position in a text document, as the protocol counts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub line: u32,
    /// In UTF-8 bytes or UTF-16 code units, whichever the server chose.
    pub character: u32,
}

/// A connection to one language server, for the files of one work tree.
pub struct Client {
    shared: Arc<Shared>,
    /// The work tree, as given and as the file system resolves it: servers report either.
    root: PathBuf,
    canonical_root: PathBuf,
    /// Whether positions count UTF-8 bytes; else UTF-16 code units, the protocol's default.
    utf8: bool,
    /// What the server said it can do.
    capabilities: Value,
    /// The version and text hash of each file opened in the server, by path in the work tree.
    documents: Mutex<HashMap<PathBuf, (i32, u64)>>,
    /// The server's process, until it is ended.
    child: Mutex<Option<Child>>,
}

impl Client {
    /// Starts `command` in the work tree at `root` and initializes it, with `settings` as
    /// [`Client::connect`] takes them.
    pub fn spawn(command: &[String], root: &Path, settings: &Value) -> Result<Client, String> {
        let (program, args) = command
            .split_first()
            .ok_or("the language server's command is empty")?;
        let mut child = Command::new(program)
            .args(args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start {program}: {e}"))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(format!("could not connect to {program}"));
        };
        let settings = settings.clone();
        Client::connect(stdout, stdin, root, settings, Some(child), START_TIMEOUT)
            .map_err(|e| format!("{program}: {e}"))
    }

    /// Initializes the server reading from `reader` and writing to `writer`, for the work
    /// tree at `root`, waiting `timeout` for its answer. `settings` are what the server is
    /// configured with, null for its defaults. `child` is its process, if any, whose standard
    /// error is its log.
    pub fn connect(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        root: &Path,
        settings: Value,
        mut child: Option<Child>,
        timeout: Duration,
    ) -> Result<Client, String> {
        let root = &std::path::absolute(root).map_err(|e| e.to_string())?;
        let root_uri = file_uri(root);
        let name = root
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let folders = json!([{"uri": root_uri, "name": name}]);
        let shared = Arc::new(Shared {
            next_id: AtomicI64::new(1),
            outbox: Mutex::default(),
            queued: Condvar::new(),
            pending: Mutex::default(),
            closed: AtomicBool::new(false),
            logged: Mutex::default(),
            error: Mutex::default(),
            folders: folders.clone(),
            diagnostics: Mutex::default(),
            published: AtomicU64::new(0),
            settings: settings.clone(),
            progress: Mutex::default(),
            status: Mutex::default(),
        });
        let log = child.as_mut().and_then(|child| child.stderr.take());
        let mut client = Client {
            shared: shared.clone(),
            root: root.to_owned(),
            canonical_root: root.canonicalize().unwrap_or_else(|_| root.to_owned()),
            utf8: false,
            capabilities: Value::Null,
            documents: Mutex::default(),
            child: Mutex::new(child),
        };
        let thread = |name: &str| std::thread::Builder::new().name(name.into());
        let (ends_with_log, logging) = mpsc::channel::<()>();
        if let Some(log) = log {
            let shared = shared.clone();
            let _ = thread("lsp-stderr").spawn(move || {
                log_loop(log, &shared);
                drop(ends_with_log);
            });
        } else {
            drop(ends_with_log);
        }
        let reading = shared.clone();
        (thread("lsp-reader").spawn(move || read_loop(reader, reading, logging)))
            .and_then(|_| thread("lsp-writer").spawn(move || write_loop(writer, shared)))
            .map_err(|e| e.to_string())?;
        let mut params = json!({
            "processId": std::process::id(),
            "clientInfo": {"name": "detente", "version": env!("CARGO_PKG_VERSION")},
            "rootUri": root_uri,
            "rootPath": root,
            "workspaceFolders": folders,
            "capabilities": {
                "general": {"positionEncodings": ["utf-8", "utf-16"]},
                "textDocument": {
                    "synchronization": {"dynamicRegistration": false, "didSave": true},
                    "definition": {"linkSupport": true},
                    "typeDefinition": {"linkSupport": true},
                    "implementation": {"linkSupport": true},
                    "callHierarchy": {},
                    "references": {},
                    "hover": {"contentFormat": ["markdown", "plaintext"]},
                    "publishDiagnostics": {"tagSupport": {"valueSet": [1, 2]}},
                    "rename": {},
                    "formatting": {"dynamicRegistration": false},
                    "codeAction": {
                        "codeActionLiteralSupport": {"codeActionKind": {"valueSet": [
                            "", "quickfix", "refactor", "refactor.extract", "refactor.inline",
                            "refactor.rewrite", "source", "source.organizeImports",
                        ]}},
                        "isPreferredSupport": true,
                        "disabledSupport": true,
                    },
                },
                "workspace": {
                    "workspaceFolders": true,
                    "configuration": true,
                    "symbol": {},
                    "workspaceEdit": {"documentChanges": true},
                    // Left out on purpose: `didChangeWatchedFiles`. Some servers
                    // (rust-analyzer, pyright) watch the files themselves unless the client
                    // declares it does. Changes are sent all the same, for those that do not.
                },
                "window": {"workDoneProgress": true},
                "experimental": {"serverStatusNotification": true},
            },
        });
        if !settings.is_null() {
            params["initializationOptions"] = settings.clone();
        }
        let result = (client.call("initialize", params, timeout))
            .map_err(|error| client.shared.with_log(&error))?;
        client.utf8 = result
            .pointer("/capabilities/positionEncoding")
            .and_then(Value::as_str)
            == Some("utf-8");
        client.capabilities = result["capabilities"].clone();
        client.notify("initialized", json!({}))?;
        if !settings.is_null() {
            let changed = json!({"settings": settings});
            client.notify("workspace/didChangeConfiguration", changed)?;
        }
        Ok(client)
    }

    /// How many times the server published diagnostics, to tell when they changed.
    pub fn published(&self) -> u64 {
        self.shared.published.load(Ordering::SeqCst)
    }

    /// What `take` makes of the diagnostics the server last published for each file of the work
    /// tree, by its path there.
    fn published_for<T>(&self, take: impl Fn(&[lsp_types::Diagnostic]) -> T) -> Vec<(PathBuf, T)> {
        let diagnostics = self.shared.diagnostics.lock();
        let diagnostics = diagnostics.unwrap_or_else(|e| e.into_inner());
        (diagnostics.iter())
            .filter(|(_, d)| !d.is_empty())
            .filter_map(|(file, d)| {
                let relative = file
                    .strip_prefix(&self.root)
                    .or_else(|_| file.strip_prefix(&self.canonical_root))
                    .ok()?;
                Some((relative.to_owned(), take(d)))
            })
            .collect()
    }

    /// How many errors and warnings the server last published for each file of the work tree.
    pub fn problem_counts(&self) -> Vec<(PathBuf, (usize, usize))> {
        use lsp_types::DiagnosticSeverity as Severity;
        self.published_for(|diagnostics| {
            let count = |severity| {
                let of = diagnostics.iter().filter(|d| d.severity == Some(severity));
                of.count()
            };
            (count(Severity::ERROR), count(Severity::WARNING))
        })
    }

    /// Every diagnostic the server last published for the work tree's files, at its start in
    /// characters (the files read from disk), sorted by place.
    pub fn problems(&self) -> Vec<Problem> {
        let published = self.published_for(<[_]>::to_vec);
        let mut problems = Vec::new();
        for (path, diagnostics) in published {
            let text = std::fs::read_to_string(self.root.join(&path)).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            for mut diagnostic in diagnostics {
                self.in_characters(&lines, &mut diagnostic.range);
                let at = diagnostic.range.start;
                problems.push(Problem {
                    location: Location {
                        path: path.clone(),
                        line: at.line as usize,
                        column: at.character as usize,
                    },
                    severity: diagnostic.severity,
                    message: diagnostic.message,
                    source: diagnostic.source,
                });
            }
        }
        problems.sort_by(|a, b| a.location.cmp(&b.location));
        problems
    }

    /// Tells the server `path` (opened with [`Client::sync`]) was saved, which some servers
    /// check the work tree on (rust-analyzer runs `cargo check`).
    pub fn saved(&self, path: &Path) -> Result<(), String> {
        if !self.is_open(path) {
            return Ok(());
        }
        let uri = file_uri(&self.root.join(path));
        self.notify(
            "textDocument/didSave",
            json!({"textDocument": {"uri": uri}}),
        )
    }

    /// The diagnostics the server last published for `path` (holding `text`), their ranges
    /// counting characters.
    pub fn diagnostics(&self, path: &Path, text: &str) -> Vec<lsp_types::Diagnostic> {
        let mut found = {
            let diagnostics = self
                .shared
                .diagnostics
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            [&self.root, &self.canonical_root]
                .iter()
                .find_map(|root| diagnostics.get(&root.join(path)))
                .cloned()
                .unwrap_or_default()
        };
        let lines: Vec<&str> = text.lines().collect();
        for diagnostic in &mut found {
            self.in_characters(&lines, &mut diagnostic.range);
        }
        // In order of place, as the editor's set of them looks them up; servers publish them
        // in their own order (rust-analyzer's own, then cargo check's).
        found.sort_by_key(|d| (d.range.start.line, d.range.start.character));
        found
    }

    /// Makes `range`, in the text of `lines`, count characters rather than the server's units.
    fn in_characters(&self, lines: &[&str], range: &mut lsp_types::Range) {
        for at in [&mut range.start, &mut range.end] {
            let line = lines.get(at.line as usize).copied().unwrap_or("");
            at.character = self.column(line, at.character) as u32;
        }
    }

    /// Whether the server stopped.
    pub fn stopped(&self) -> bool {
        self.shared.closed.load(Ordering::SeqCst)
    }

    /// The last line of the server's log, empty when it wrote none: why it stopped, once it did.
    pub fn logged(&self) -> String {
        let logged = self.shared.logged.lock();
        logged.unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The oldest work the server reports not finished, as it names it: `Indexing: 3/10`.
    pub fn busy(&self) -> Option<String> {
        self.work(|_| true)
    }

    /// As [`Client::busy`], but not of a check of the code (rust-analyzer's `cargo check`),
    /// during which the server knows its symbols.
    pub fn indexing(&self) -> Option<String> {
        self.work(|work| !work.title.starts_with("cargo "))
    }

    /// The oldest work not finished that is `of`, else that the server says it is not ready.
    fn work(&self, of: impl Fn(&&Work) -> bool) -> Option<String> {
        let progress = self.shared.progress.lock();
        let progress = progress.unwrap_or_else(|e| e.into_inner());
        let work = progress.iter().find(of).map(|work| match &work.message {
            Some(message) => format!("{}: {message}", work.title),
            None => work.title.clone(),
        });
        let status = self.shared.status.lock();
        let loading = status.unwrap_or_else(|e| e.into_inner()).loading;
        work.or_else(|| loading.then(|| "loading".into()))
    }

    /// What the server says is wrong with it. An error has under it what the program it ran
    /// wrote, which rust-analyzer names in its log alone.
    pub fn trouble(&self) -> Option<Trouble> {
        let status = self.shared.status.lock();
        let mut trouble = (status.unwrap_or_else(|e| e.into_inner()).trouble).clone()?;
        let error = self.shared.error.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(error) = error.as_ref().filter(|_| trouble.error) {
            trouble.message += &format!("\n{error}");
        }
        Some(trouble)
    }

    /// Sends request `method` and waits up to `timeout` for its result.
    pub fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.shared.call(method, params, timeout)
    }

    /// Sends notification `method`, without waiting for the server to read it.
    pub fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.shared.notify(method, params)
    }

    /// Ends the server: asks it to shut down, and kills it when it does not in time. Blocks;
    /// dropping the client does the same on another thread.
    pub fn stop(&self) {
        let child = (self.child.lock().unwrap_or_else(|e| e.into_inner())).take();
        end(&self.shared, child);
    }

    /// Kills the server's process at once.
    pub fn kill(&self) {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(child) = child.as_mut() {
            let _ = child.kill();
        }
    }

    /// Tells the server that files of the work tree changed on disk. Servers that watch the
    /// files themselves ignore it.
    pub fn files_changed(&self, changes: &[(PathBuf, FileChange)]) -> Result<(), String> {
        if changes.is_empty() {
            return Ok(());
        }
        let changes: Vec<Value> = changes
            .iter()
            .map(|(path, change)| {
                json!({"uri": file_uri(&self.root.join(path)), "type": *change as u8})
            })
            .collect();
        self.notify(
            "workspace/didChangeWatchedFiles",
            json!({"changes": changes}),
        )
    }

    /// Gives the server `text` as the contents of `path` (in the work tree): opens it the
    /// first time, and sends it again when it changed since.
    pub fn sync(&self, path: &Path, text: &str) -> Result<(), String> {
        let Some((_, language_id)) = language_of(path) else {
            return Ok(());
        };
        let uri = file_uri(&self.root.join(path));
        let hash = text_hash(text);
        let mut documents = self.documents.lock().unwrap_or_else(|e| e.into_inner());
        match documents.get_mut(path) {
            None => {
                self.notify(
                    "textDocument/didOpen",
                    json!({"textDocument": {
                        "uri": uri, "languageId": language_id, "version": 1, "text": text,
                    }}),
                )?;
                documents.insert(path.to_owned(), (1, hash));
            }
            Some((version, known)) if *known != hash => {
                *version += 1;
                *known = hash;
                let params = json!({
                    "textDocument": {"uri": uri, "version": *version},
                    "contentChanges": [{"text": text}],
                });
                let method = "textDocument/didChange";
                self.shared.queue(Message {
                    value: json!({"jsonrpc": "2.0", "method": method, "params": params}),
                    text_of: Some(path.to_owned()),
                })?;
            }
            Some(_) => {}
        }
        Ok(())
    }

    /// Whether the server has `path` open with `text`, as [`Client::sync`] last gave it: its
    /// diagnostics are of that text. Another view of the file may have given it other text.
    pub fn holds(&self, path: &Path, text: &str) -> bool {
        let documents = self.documents.lock().unwrap_or_else(|e| e.into_inner());
        documents
            .get(path)
            .is_some_and(|(_, hash)| *hash == text_hash(text))
    }

    /// Tells the server `path` is no longer open, when [`Client::sync`] opened it: the server
    /// reads it from disk again, as a change there makes it.
    pub fn close(&self, path: &Path) -> Result<(), String> {
        let mut documents = self.documents.lock().unwrap_or_else(|e| e.into_inner());
        if documents.remove(path).is_none() {
            return Ok(());
        }
        let uri = file_uri(&self.root.join(path));
        self.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": uri}}),
        )
    }

    /// Closes every file open, as [`Client::close`] does one.
    pub fn close_all(&self) -> Result<(), String> {
        let open: Vec<PathBuf> = {
            let documents = self.documents.lock().unwrap_or_else(|e| e.into_inner());
            documents.keys().cloned().collect()
        };
        open.iter().try_for_each(|path| self.close(path))
    }

    /// Whether `path` was opened in the server with [`Client::sync`].
    pub fn is_open(&self, path: &Path) -> bool {
        let documents = self.documents.lock().unwrap_or_else(|e| e.into_inner());
        documents.contains_key(path)
    }

    /// The position of byte `offset` of `text`, in the server's encoding.
    pub fn position(&self, text: &str, offset: usize) -> Position {
        let offset = text.floor_char_boundary(offset.min(text.len()));
        let start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
        let line = text.as_bytes()[..start]
            .iter()
            .filter(|b| **b == b'\n')
            .count();
        let before = &text[start..offset];
        let character = if self.utf8 {
            before.len()
        } else {
            before.encode_utf16().count()
        };
        Position {
            line: line as u32,
            character: character as u32,
        }
    }

    /// The parameters of a request about byte `offset` of `path` holding `text`.
    fn at(&self, path: &Path, text: &str, offset: usize) -> Result<Value, String> {
        self.sync(path, text)?;
        let at = self.position(text, offset);
        Ok(json!({
            "textDocument": {"uri": file_uri(&self.root.join(path))},
            "position": {"line": at.line, "character": at.character},
        }))
    }

    /// Where the symbol at byte `offset` of `path` (holding `text`) is defined, in the work
    /// tree. A definition outside it, such as a library's, is left out.
    pub fn definitions(
        &self,
        path: &Path,
        text: &str,
        offset: usize,
        timeout: Duration,
    ) -> Result<Vec<Location>, String> {
        self.definitions_and_outside(path, text, offset, timeout)
            .map(|(found, _)| found)
    }

    /// [`Client::definitions`], and, when the server named definitions outside the work tree
    /// (a library's), the places of those that are files, their paths absolute. A symbol
    /// defined only there has no definition in the work tree to search for.
    pub fn definitions_and_outside(
        &self,
        path: &Path,
        text: &str,
        offset: usize,
        timeout: Duration,
    ) -> Result<(Vec<Location>, Option<Vec<Location>>), String> {
        self.go_to("textDocument/definition", path, text, offset, timeout)
    }

    /// An error unless the server said it provides `capability`.
    fn supports(&self, capability: &str) -> Result<(), String> {
        match self.capabilities.get(capability) {
            None | Some(Value::Null | Value::Bool(false)) => {
                Err("the language server does not support this".into())
            }
            Some(_) => Ok(()),
        }
    }

    /// The implementations of the symbol at byte `offset` of `path` (holding `text`), as
    /// [`Client::definitions_and_outside`] gives definitions.
    pub fn implementations(
        &self,
        path: &Path,
        text: &str,
        offset: usize,
        timeout: Duration,
    ) -> Result<(Vec<Location>, Option<Vec<Location>>), String> {
        self.supports("implementationProvider")?;
        self.go_to("textDocument/implementation", path, text, offset, timeout)
    }

    /// Where the type of the symbol at byte `offset` of `path` (holding `text`) is defined, as
    /// [`Client::definitions_and_outside`] gives definitions.
    pub fn type_definitions(
        &self,
        path: &Path,
        text: &str,
        offset: usize,
        timeout: Duration,
    ) -> Result<(Vec<Location>, Option<Vec<Location>>), String> {
        self.supports("typeDefinitionProvider")?;
        self.go_to("textDocument/typeDefinition", path, text, offset, timeout)
    }

    /// Where the function at byte `offset` of `path` (holding `text`) is called in the work
    /// tree: each caller's first call of it, by path and position.
    pub fn callers(
        &self,
        path: &Path,
        text: &str,
        offset: usize,
        timeout: Duration,
    ) -> Result<Vec<Location>, String> {
        self.supports("callHierarchyProvider")?;
        let params = self.at(path, text, offset)?;
        let items = self.call("textDocument/prepareCallHierarchy", params, timeout)?;
        let Some(item) = items.as_array().and_then(|items| items.first()) else {
            return Ok(Vec::new());
        };
        let params = json!({"item": item});
        let answer = self.call("callHierarchy/incomingCalls", params, timeout)?;
        let calls: Option<Vec<CallHierarchyIncomingCall>> =
            serde_json::from_value(answer).map_err(|e| e.to_string())?;
        let targets = calls
            .unwrap_or_default()
            .into_iter()
            .map(|call| {
                let first = call.from_ranges.first();
                let at = first.map_or(call.from.selection_range.start, |range| range.start);
                (call.from.uri, at)
            })
            .collect();
        let mut found = self.locations(path, text, targets);
        found.sort();
        found.dedup();
        Ok(found)
    }

    /// The places the server answers `method`, one of the go to requests, with: those in the
    /// work tree, and, when it named any outside it, those of them that are files.
    fn go_to(
        &self,
        method: &str,
        path: &Path,
        text: &str,
        offset: usize,
        timeout: Duration,
    ) -> Result<(Vec<Location>, Option<Vec<Location>>), String> {
        let params = self.at(path, text, offset)?;
        let answer = self.call(method, params, timeout)?;
        let answer: Option<GotoDefinitionResponse> =
            serde_json::from_value(answer).map_err(|e| e.to_string())?;
        let targets = match answer {
            None => Vec::new(),
            Some(GotoDefinitionResponse::Scalar(l)) => vec![(l.uri, l.range.start)],
            Some(GotoDefinitionResponse::Array(ls)) => {
                ls.into_iter().map(|l| (l.uri, l.range.start)).collect()
            }
            Some(GotoDefinitionResponse::Link(ls)) => ls
                .into_iter()
                .map(|l| (l.target_uri, l.target_selection_range.start))
                .collect(),
        };
        let named = targets.len();
        let (found, outside): (Vec<_>, Vec<_>) = (self.each_place(path, text, targets))
            .into_iter()
            .flatten()
            .partition(|place| place.path.is_relative());
        let elsewhere = found.len() < named;
        Ok((found, elsewhere.then_some(outside)))
    }

    /// The references to the symbol at byte `offset` of `path` (holding `text`), its
    /// declaration included, in the work tree, by path and position.
    pub fn references(
        &self,
        path: &Path,
        text: &str,
        offset: usize,
        timeout: Duration,
    ) -> Result<Vec<Location>, String> {
        let mut params = self.at(path, text, offset)?;
        params["context"] = json!({"includeDeclaration": true});
        let answer = self.call("textDocument/references", params, timeout)?;
        let answer: Option<Vec<lsp_types::Location>> =
            serde_json::from_value(answer).map_err(|e| e.to_string())?;
        let targets = answer
            .unwrap_or_default()
            .into_iter()
            .map(|l| (l.uri, l.range.start))
            .collect();
        let mut found = self.locations(path, text, targets);
        found.sort();
        found.dedup();
        Ok(found)
    }

    /// What the server says about the symbol at byte `offset` of `path` (holding `text`), its
    /// range counting characters.
    pub fn hover(
        &self,
        path: &Path,
        text: &str,
        offset: usize,
        timeout: Duration,
    ) -> Result<Option<Hover>, String> {
        let params = self.at(path, text, offset)?;
        let answer = self.call("textDocument/hover", params, timeout)?;
        let hover: Option<Hover> = serde_json::from_value(answer).map_err(|e| e.to_string())?;
        Ok(hover.map(|mut hover| {
            if let Some(range) = hover.range.as_mut() {
                let lines: Vec<&str> = text.lines().collect();
                self.in_characters(&lines, range);
            }
            hover
        }))
    }

    /// The edits renaming the symbol at byte `offset` of `path` (holding `text`) to `name`,
    /// by file. An error when the server cannot rename it, or the rename would change a file
    /// outside the work tree or create, rename, or delete files.
    pub fn rename(
        &self,
        path: &Path,
        text: &str,
        offset: usize,
        name: &str,
        timeout: Duration,
    ) -> Result<Vec<FileEdit>, String> {
        let mut params = self.at(path, text, offset)?;
        params["newName"] = json!(name);
        let answer = self.call("textDocument/rename", params, timeout)?;
        let edit: Option<lsp_types::WorkspaceEdit> =
            serde_json::from_value(answer).map_err(|e| e.to_string())?;
        edit.map_or(Ok(Vec::new()), |edit| self.file_edits(edit))
    }

    /// Whether the server said it formats documents.
    pub fn formats(&self) -> bool {
        self.supports("documentFormattingProvider").is_ok()
    }

    /// The edits laying out `path` (holding `text`) as the server's formatter does, told the
    /// file's own indentation ([`crate::vim::indent_unit`]; a tab stop of 4 for tabs). An
    /// error when the server does not format.
    pub fn format(
        &self,
        path: &Path,
        text: &str,
        timeout: Duration,
    ) -> Result<Vec<lsp_types::TextEdit>, String> {
        self.supports("documentFormattingProvider")?;
        self.sync(path, text)?;
        let unit = crate::vim::indent_unit(path, text);
        let spaces = unit.starts_with(' ');
        let params = json!({
            "textDocument": {"uri": file_uri(&self.root.join(path))},
            "options": {"tabSize": if spaces { unit.len() } else { 4 }, "insertSpaces": spaces},
        });
        let answer = self.call("textDocument/formatting", params, timeout)?;
        let edits: Option<Vec<lsp_types::TextEdit>> =
            serde_json::from_value(answer).map_err(|e| e.to_string())?;
        Ok(edits.unwrap_or_default())
    }

    /// The code actions the server offers for bytes `range` of `path` (holding `text`), with
    /// the diagnostics it published there. Only those that are edits are kept: one that runs a
    /// command of the server, or the server says cannot apply, is left out.
    pub fn code_actions(
        &self,
        path: &Path,
        text: &str,
        range: std::ops::Range<usize>,
        timeout: Duration,
    ) -> Result<Vec<CodeAction>, String> {
        self.sync(path, text)?;
        let (start, end) = (
            self.position(text, range.start),
            self.position(text, range.end),
        );
        let overlaps = |d: &lsp_types::Diagnostic| {
            let (from, to) = (d.range.start, d.range.end);
            (from.line, from.character) <= (end.line, end.character)
                && (to.line, to.character) >= (start.line, start.character)
        };
        let diagnostics: Vec<lsp_types::Diagnostic> = {
            let published = (self.shared.diagnostics.lock()).unwrap_or_else(|e| e.into_inner());
            [&self.root, &self.canonical_root]
                .iter()
                .find_map(|root| published.get(&root.join(path)))
                .map(|found| found.iter().filter(|d| overlaps(d)).cloned().collect())
                .unwrap_or_default()
        };
        let params = json!({
            "textDocument": {"uri": file_uri(&self.root.join(path))},
            "range": {
                "start": {"line": start.line, "character": start.character},
                "end": {"line": end.line, "character": end.character},
            },
            "context": {"diagnostics": diagnostics},
        });
        let answer = self.call("textDocument/codeAction", params, timeout)?;
        let answer: Option<lsp_types::CodeActionResponse> =
            serde_json::from_value(answer).map_err(|e| e.to_string())?;
        let mut actions = Vec::new();
        for offered in answer.unwrap_or_default() {
            let lsp_types::CodeActionOrCommand::CodeAction(action) = offered else {
                continue;
            };
            let (Some(edit), None, None) = (action.edit, &action.command, &action.disabled) else {
                continue;
            };
            let Ok(edits) = self.file_edits(edit) else {
                continue;
            };
            actions.push(CodeAction {
                title: action.title,
                preferred: action.is_preferred.unwrap_or(false),
                edits,
            });
        }
        // The server's preferred fixes first, otherwise in its order.
        actions.sort_by_key(|a| !a.preferred);
        Ok(actions)
    }

    /// `edit`'s text edits by file in the work tree.
    fn file_edits(&self, edit: lsp_types::WorkspaceEdit) -> Result<Vec<FileEdit>, String> {
        let mut by_uri: Vec<(Uri, Vec<lsp_types::TextEdit>)> = Vec::new();
        if let Some(changes) = edit.document_changes {
            let documents = match changes {
                lsp_types::DocumentChanges::Edits(edits) => edits,
                lsp_types::DocumentChanges::Operations(operations) => {
                    let mut edits = Vec::new();
                    for operation in operations {
                        match operation {
                            lsp_types::DocumentChangeOperation::Edit(edit) => edits.push(edit),
                            lsp_types::DocumentChangeOperation::Op(_) => {
                                return Err("the change creates, renames, or deletes files, \
                                            which is not supported"
                                    .into());
                            }
                        }
                    }
                    edits
                }
            };
            for document in documents {
                let edits = (document.edits.into_iter())
                    .map(|e| match e {
                        lsp_types::OneOf::Left(edit) => edit,
                        lsp_types::OneOf::Right(annotated) => annotated.text_edit,
                    })
                    .collect();
                by_uri.push((document.text_document.uri, edits));
            }
        } else if let Some(changes) = edit.changes {
            by_uri.extend(changes);
        }
        let mut files = Vec::new();
        for (uri, edits) in by_uri {
            let relative = path_of(uri.as_str()).and_then(|file| {
                (file.strip_prefix(&self.root))
                    .or_else(|_| file.strip_prefix(&self.canonical_root))
                    .ok()
                    .map(Path::to_owned)
            });
            let Some(path) = relative else {
                return Err(format!(
                    "the change edits {}, outside the work tree",
                    uri.as_str()
                ));
            };
            // A server can name a file more than once.
            match files
                .iter_mut()
                .find(|file: &&mut FileEdit| file.path == path)
            {
                Some(file) => file.edits.extend(edits),
                None => files.push(FileEdit { path, edits }),
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }

    /// `text` with `edits` made, their positions in the server's encoding. An error when two
    /// overlap.
    pub fn apply(&self, text: &str, edits: &[lsp_types::TextEdit]) -> Result<String, String> {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for (range, with) in self.byte_edits(text, edits)? {
            out.push_str(&text[at..range.start]);
            out.push_str(with);
            at = range.end;
        }
        out.push_str(&text[at..]);
        Ok(out)
    }

    /// `edits` of `text` as the bytes each replaces and its new text, in order. An error when
    /// two overlap.
    pub fn byte_edits<'a>(
        &self,
        text: &str,
        edits: &'a [lsp_types::TextEdit],
    ) -> Result<Vec<(std::ops::Range<usize>, &'a str)>, String> {
        let mut ranges: Vec<(std::ops::Range<usize>, &str)> = (edits.iter())
            .map(|e| {
                let (from, to) = (
                    self.offset(text, e.range.start),
                    self.offset(text, e.range.end),
                );
                (from.min(to)..to.max(from), e.new_text.as_str())
            })
            .collect();
        ranges.sort_by_key(|(r, _)| (r.start, r.end));
        if ranges.windows(2).any(|w| w[0].0.end > w[1].0.start) {
            return Err("the language server's edits overlap".into());
        }
        Ok(ranges)
    }

    /// The byte of `text` position `at` (in the server's encoding) is at, clamped to its line.
    fn offset(&self, text: &str, at: lsp_types::Position) -> usize {
        let mut start = 0;
        for _ in 0..at.line {
            match text[start..].find('\n') {
                Some(i) => start += i + 1,
                None => return text.len(),
            }
        }
        let line = &text[start..];
        let line = &line[..line.find('\n').unwrap_or(line.len())];
        let mut units = 0;
        for (i, c) in line.char_indices() {
            if units >= at.character as usize {
                return start + i;
            }
            units += if self.utf8 {
                c.len_utf8()
            } else {
                c.len_utf16()
            };
        }
        start + line.len()
    }

    /// The symbols of the whole workspace matching `query`, as the server matches it, in the
    /// work tree; those outside it, such as a library's, are left out.
    pub fn workspace_symbols(
        &self,
        query: &str,
        timeout: Duration,
    ) -> Result<Vec<Declared>, String> {
        let answer = self.call("workspace/symbol", json!({"query": query}), timeout)?;
        let answer: Option<lsp_types::WorkspaceSymbolResponse> =
            serde_json::from_value(answer).map_err(|e| e.to_string())?;
        let symbols: Vec<(String, lsp_types::SymbolKind, Uri, lsp_types::Position)> = match answer {
            None => Vec::new(),
            Some(lsp_types::WorkspaceSymbolResponse::Flat(found)) => found
                .into_iter()
                .map(|s| (s.name, s.kind, s.location.uri, s.location.range.start))
                .collect(),
            Some(lsp_types::WorkspaceSymbolResponse::Nested(found)) => found
                .into_iter()
                .map(|s| {
                    let (uri, at) = match s.location {
                        lsp_types::OneOf::Left(l) => (l.uri, l.range.start),
                        lsp_types::OneOf::Right(l) => (l.uri, lsp_types::Position::default()),
                    };
                    (s.name, s.kind, uri, at)
                })
                .collect(),
        };
        let targets = symbols.iter().map(|s| (s.2.clone(), s.3)).collect();
        let places = self.each_location(Path::new(""), "", targets);
        Ok(symbols
            .into_iter()
            .zip(places)
            .filter_map(|((name, kind, _, _), at)| {
                let kind = symbol_kind(kind).to_owned();
                Some(Declared {
                    at: at?,
                    kind,
                    name,
                })
            })
            .collect())
    }

    /// `targets` as places in the work tree, their columns in characters, reading the files
    /// other than `path` (holding `text`) from the work tree; those outside it are left out.
    fn locations(
        &self,
        path: &Path,
        text: &str,
        targets: Vec<(Uri, lsp_types::Position)>,
    ) -> Vec<Location> {
        self.each_location(path, text, targets)
            .into_iter()
            .flatten()
            .collect()
    }

    /// [`Client::locations`], one for each of `targets`, `None` for those outside the work
    /// tree.
    fn each_location(
        &self,
        path: &Path,
        text: &str,
        targets: Vec<(Uri, lsp_types::Position)>,
    ) -> Vec<Option<Location>> {
        (self.each_place(path, text, targets))
            .into_iter()
            .map(|place| place.filter(|place| place.path.is_relative()))
            .collect()
    }

    /// Where each of `targets` is, its column in characters: by path in the work tree, else by
    /// absolute path; `None` for one that names no file.
    fn each_place(
        &self,
        path: &Path,
        text: &str,
        targets: Vec<(Uri, lsp_types::Position)>,
    ) -> Vec<Option<Location>> {
        let mut read: HashMap<PathBuf, Option<String>> = HashMap::new();
        targets
            .into_iter()
            .map(|(uri, at)| {
                let file = path_of(uri.as_str())?;
                let shown = file
                    .strip_prefix(&self.root)
                    .or_else(|_| file.strip_prefix(&self.canonical_root))
                    .unwrap_or(&file)
                    .to_owned();
                let contents = if shown == path {
                    Some(text)
                } else {
                    read.entry(shown.clone())
                        .or_insert_with(|| std::fs::read_to_string(&file).ok())
                        .as_deref()
                };
                let line = contents.and_then(|t| t.split('\n').nth(at.line as usize));
                let column = line.map_or(at.character as usize, |line| {
                    self.column(line, at.character)
                });
                Some(Location {
                    path: shown,
                    line: at.line as usize,
                    column,
                })
            })
            .collect()
    }

    /// The character `character` (in the server's encoding) of `line` is at.
    fn column(&self, line: &str, character: u32) -> usize {
        let mut units = 0;
        for (i, c) in line.chars().enumerate() {
            if units >= character as usize {
                return i;
            }
            units += if self.utf8 {
                c.len_utf8()
            } else {
                c.len_utf16()
            };
        }
        line.chars().count()
    }
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("root", &self.root)
            .field("utf8", &self.utf8)
            .field("stopped", &self.stopped())
            .finish_non_exhaustive()
    }
}

impl Drop for Client {
    /// [`Client::stop`] on another thread: what drops a client may be drawing the window.
    fn drop(&mut self) {
        let child = self
            .child
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let shared = self.shared.clone();
        let ending = std::thread::Builder::new()
            .name("lsp-end".into())
            .spawn(move || end(&shared, child));
        if ending.is_err() {
            // Servers end with their input.
            self.shared.finish();
        }
    }
}

/// The name of a kind of symbol, as the protocol names it, in lower case.
fn symbol_kind(kind: lsp_types::SymbolKind) -> &'static str {
    use lsp_types::SymbolKind as K;
    match kind {
        K::FILE => "file",
        K::MODULE => "module",
        K::NAMESPACE => "namespace",
        K::PACKAGE => "package",
        K::CLASS => "class",
        K::METHOD => "method",
        K::PROPERTY => "property",
        K::FIELD => "field",
        K::CONSTRUCTOR => "constructor",
        K::ENUM => "enum",
        K::INTERFACE => "interface",
        K::FUNCTION => "function",
        K::VARIABLE => "variable",
        K::CONSTANT => "constant",
        K::STRUCT => "struct",
        K::ENUM_MEMBER => "variant",
        K::EVENT => "event",
        K::OPERATOR => "operator",
        K::TYPE_PARAMETER => "type parameter",
        _ => "symbol",
    }
}

/// The bytes a path keeps unescaped in a `file` URI.
fn unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~/".contains(&b)
}

/// The `file` URI of absolute path `path`.
pub fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut uri = String::from("file://");
    if !text.starts_with('/') {
        // A Windows path: `file:///C:/...`.
        uri.push('/');
    }
    for b in text.bytes() {
        if unreserved(b) || b == b':' {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// The path of a `file` URI.
pub fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // A host, which local files do not have, ends at the path's slash.
    let rest = &rest[rest.find('/')?..];
    let mut bytes = Vec::with_capacity(rest.len());
    let mut it = rest.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hex = [it.next()?, it.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    // `/C:/...` on Windows.
    let windows = text.len() > 2 && text.as_bytes()[2] == b':';
    Some(PathBuf::from(if windows { &text[1..] } else { &text }))
}

/// The symbols matching `query` in the work tree that the server of each of `clients` knows, asked at
/// the same time.
pub fn workspace_symbols(
    clients: &[Arc<Client>],
    query: &str,
    timeout: Duration,
) -> Vec<Result<Vec<Declared>, String>> {
    std::thread::scope(|scope| {
        let asked: Vec<_> = (clients.iter())
            .map(|client| scope.spawn(|| client.workspace_symbols(query, timeout)))
            .collect();
        (asked.into_iter())
            .map(|asked| asked.join().unwrap_or_else(|_| Err(STOPPED.into())))
            .collect()
    })
}

/// A server started for a work tree, with the languages it reads there.
pub struct Reader {
    pub languages: Vec<&'static Language>,
    /// `None` while it starts, and once it failed to or stopped.
    pub client: Option<Arc<Client>>,
    pub starting: bool,
}

/// Where the server of a file's language is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// The language has none, or it is not started.
    None,
    Starting,
    /// Running, and reporting work it has not finished, as it names it.
    Busy(String),
    Ready,
    /// Running, and not able to do all of its work.
    Troubled(Trouble),
    /// It did not start, and why.
    Failed(String),
    /// It ran, and stopped, with the last line of its log.
    Stopped(String),
}

/// How often a server that stops is started again, in how much time.
const RESTARTS: (usize, Duration) = (3, Duration::from_secs(5 * 60));

/// Whether a server that was started again at `times` may be once more at `now`. Forgets the
/// times that no longer count.
fn may_restart(times: &mut Vec<Instant>, now: Instant) -> bool {
    times.retain(|at| now.duration_since(*at) < RESTARTS.1);
    times.len() < RESTARTS.0
}

/// The user's settings `own` for the server of `language` over what detente gives it: rust-analyzer
/// has 128 types answer a search for symbols, and functions only when it finds no type.
fn with_defaults(language: &str, own: Value) -> Value {
    if language != "rust" {
        return own;
    }
    let search = json!({"kind": "all_symbols", "limit": 500});
    let defaults = json!({"workspace": {"symbol": {"search": search}}});
    // Settings without the section are read as the section itself, once at the start.
    let bare =
        (own.as_object()).is_some_and(|own| !own.is_empty() && !own.contains_key("rust-analyzer"));
    let mut settings = match bare {
        true => defaults,
        false => json!({"rust-analyzer": defaults}),
    };
    merge(&mut settings, own);
    settings
}

/// Puts what `over` sets into `settings`, table by table.
fn merge(settings: &mut Value, over: Value) {
    match (settings, over) {
        (Value::Object(settings), Value::Object(over)) => {
            for (key, value) in over {
                merge(settings.entry(key).or_insert(Value::Null), value);
            }
        }
        (_, Value::Null) => {}
        (settings, over) => *settings = over,
    }
}

/// Starts a server: its command, the work tree it serves, and its settings.
pub type Starter = dyn Fn(&[String], &Path, &Value) -> Result<Client, String> + Send + Sync;

/// A server once it started, or why it did not.
type Slot = Arc<OnceLock<Result<Arc<Client>, String>>>;

/// The work tree a server serves, and its command.
type Key = (PathBuf, Vec<String>);

/// The language servers of the work trees: one for each work tree and command, started the
/// first time a file of its language asks for it.
pub struct Servers {
    settings: Mutex<settings::Lsp>,
    running: Mutex<HashMap<Key, Slot>>,
    /// The servers [`Servers::start`] is starting.
    starting: Mutex<HashSet<Key>>,
    /// When those that stopped were started again.
    restarts: Mutex<HashMap<Key, Vec<Instant>>>,
    start: Box<Starter>,
}

impl Servers {
    /// Servers started as their commands say.
    pub fn new(settings: settings::Lsp) -> Servers {
        Servers::with_starter(settings, Box::new(Client::spawn))
    }

    /// Servers started by `start`, in place of running their commands.
    pub fn with_starter(settings: settings::Lsp, start: Box<Starter>) -> Servers {
        Servers {
            settings: Mutex::new(settings),
            running: Mutex::default(),
            starting: Mutex::default(),
            restarts: Mutex::default(),
            start,
        }
    }

    /// Uses `settings` for the servers started from now on.
    pub fn set_settings(&self, settings: settings::Lsp) {
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = settings;
    }

    /// The command of the server for `path`'s language: the settings', else the default;
    /// none when servers are off or the language has none.
    pub fn command(&self, path: &Path) -> Option<Vec<String>> {
        let settings = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        if !settings.enabled {
            return None;
        }
        let (language, _) = language_of(path)?;
        let command = match settings.servers.get(language.name) {
            Some(command) => command.clone(),
            None => language.command.iter().map(|s| (*s).to_owned()).collect(),
        };
        (!command.is_empty()).then_some(command)
    }

    /// The settings of the server for `path`'s language: the user's over the defaults, null when
    /// there are none.
    fn configured(&self, path: &Path) -> Value {
        let settings = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        let Some((language, _)) = language_of(path) else {
            return Value::Null;
        };
        let own = settings.settings.get(language.name);
        with_defaults(language.name, own.cloned().unwrap_or_default())
    }

    /// Whether the server of `key`, which stopped, may be started again now; noted as done when
    /// `restarts`.
    fn starts_again(&self, key: &Key, restarts: bool) -> bool {
        let mut times = self.restarts.lock().unwrap_or_else(|e| e.into_inner());
        let times = times.entry(key.clone()).or_default();
        let now = Instant::now();
        let may = may_restart(times, now);
        if may && restarts {
            times.push(now);
        }
        may
    }

    /// The place of the server run by `command` for the work tree at `root`, empty when it is to
    /// be started. One that stopped is started again, but for one that stops too often.
    fn slot(&self, root: &Path, command: Vec<String>) -> Result<Slot, String> {
        let program = command.first().cloned().unwrap_or_default();
        let key = (root.to_owned(), command);
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let slot = running.entry(key.clone()).or_default();
        if let Some(Ok(client)) = slot.get()
            && client.stopped()
        {
            if !self.starts_again(&key, true) {
                let error = client.shared.with_log(STOPPED);
                return Err(format!("{program}: {error}"));
            }
            *slot = Slot::default();
        }
        Ok(slot.clone())
    }

    /// The server for `path` in the work tree at `root`, started if it is not running,
    /// waiting while it starts: none when its language has no server, and an error when it
    /// did not start, which is remembered rather than tried again, or stops too often.
    pub fn get(&self, root: &Path, path: &Path) -> Result<Option<Arc<Client>>, String> {
        let Some(command) = self.command(path) else {
            return Ok(None);
        };
        let slot = self.slot(root, command.clone())?;
        let configured = self.configured(path);
        slot.get_or_init(|| (self.start)(&command, root, &configured).map(Arc::new))
            .clone()
            .map(Some)
    }

    /// Starts the server for `path` in the work tree at `root` on another thread, then calls
    /// `done` with what [`Servers::get`] gives, unless the server is running, starting, failed to
    /// start, or stops too often, or its language has none. Returns whether it starts one.
    pub fn start(
        self: &Arc<Self>,
        root: &Path,
        path: &Path,
        done: impl FnOnce(Result<Option<Arc<Client>>, String>) + Send + 'static,
    ) -> bool {
        let Some(command) = self.command(path) else {
            return false;
        };
        let key = (root.to_owned(), command);
        let started = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .and_then(|slot| slot.get())
            .is_some_and(|server| match server {
                Ok(client) => !client.stopped() || !self.starts_again(&key, false),
                Err(_) => true,
            });
        let mut starting = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        if started || !starting.insert(key.clone()) {
            return false;
        }
        drop(starting);
        let (servers, root, path) = (self.clone(), root.to_owned(), path.to_owned());
        let started_key = key.clone();
        let spawned = std::thread::Builder::new()
            .name("lsp-start".into())
            .spawn(move || {
                let started = servers.get(&root, &path);
                servers.not_starting(&started_key);
                done(started);
            });
        if spawned.is_err() {
            self.not_starting(&key);
            return false;
        }
        true
    }

    fn not_starting(&self, key: &Key) {
        let mut starting = self.starting.lock().unwrap_or_else(|e| e.into_inner());
        starting.remove(key);
    }

    /// Forgets that the servers run by `command` failed to start, so they are tried again (once
    /// the server is installed).
    pub fn forget_failed(&self, command: &[String]) {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        running.retain(|(_, c), slot| c != command || !slot.get().is_some_and(|s| s.is_err()));
    }

    /// Where the server for `path` in the work tree at `root` is, without starting one or
    /// waiting for it.
    pub fn state(&self, root: &Path, path: &Path) -> State {
        let Some(command) = self.command(path) else {
            return State::None;
        };
        let key = (root.to_owned(), command);
        let starting = || {
            let starting = self.starting.lock().unwrap_or_else(|e| e.into_inner());
            starting.contains(&key)
        };
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let Some(slot) = running.get(&key) else {
            drop(running);
            return match starting() {
                true => State::Starting,
                false => State::None,
            };
        };
        match slot.get() {
            None => State::Starting,
            Some(Err(error)) => State::Failed(error.clone()),
            Some(Ok(client)) if client.stopped() => {
                let logged = client.logged();
                drop(running);
                match starting() {
                    true => State::Starting,
                    false => State::Stopped(logged),
                }
            }
            Some(Ok(client)) => match (client.busy(), client.trouble()) {
                (Some(work), _) => State::Busy(work),
                (None, Some(trouble)) => State::Troubled(trouble),
                (None, None) => State::Ready,
            },
        }
    }

    /// Forgets the server for `path` in the work tree at `root`, one that runs, stopped, or did
    /// not start, so [`Servers::start`] starts another. One still starting is left to it.
    /// Returns the running one, which ends once it is dropped.
    pub fn remove(&self, root: &Path, path: &Path) -> Option<Arc<Client>> {
        let key = (root.to_owned(), self.command(path)?);
        let mut restarts = self.restarts.lock().unwrap_or_else(|e| e.into_inner());
        restarts.remove(&key);
        drop(restarts);
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        running.get(&key)?.get()?;
        running.remove(&key)?.get()?.clone().ok()
    }

    /// Forgets the servers of the work tree at `root`, which is going away: one still starting
    /// ends once it started. Returns the running ones, which end once they are dropped.
    pub fn remove_root(&self, root: &Path) -> Vec<Arc<Client>> {
        let mut restarts = self.restarts.lock().unwrap_or_else(|e| e.into_inner());
        restarts.retain(|(r, _), _| r != root);
        drop(restarts);
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        (running.extract_if(|(r, _), _| r == root))
            .filter_map(|(_, slot)| slot.get()?.clone().ok())
            .collect()
    }

    /// Kills every server at once, as the app is quitting.
    pub fn kill_all(&self) {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        for client in running
            .values()
            .filter_map(|slot| slot.get()?.as_ref().ok())
        {
            client.kill();
        }
    }

    /// The work trees with a running server.
    pub fn roots(&self) -> Vec<PathBuf> {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let roots: BTreeSet<PathBuf> = running
            .iter()
            .filter(|(_, slot)| {
                slot.get()
                    .is_some_and(|s| s.as_ref().is_ok_and(|c| !c.stopped()))
            })
            .map(|((root, _), _)| root.clone())
            .collect();
        roots.into_iter().collect()
    }

    /// The running servers of the work tree at `root`.
    pub fn clients(&self, root: &Path) -> Vec<Arc<Client>> {
        let named = self.named_clients(root).into_iter();
        named.map(|(_, client)| client).collect()
    }

    /// [`Servers::clients`], each with the name of its program.
    pub fn named_clients(&self, root: &Path) -> Vec<(String, Arc<Client>)> {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        (running.iter().filter(|((r, _), _)| r == root))
            .filter_map(|((_, command), slot)| {
                let client = slot.get()?.as_ref().ok().filter(|c| !c.stopped())?;
                Some((program(command), client.clone()))
            })
            .collect()
    }

    /// The servers started for the work tree at `root`, also those that do not run.
    pub fn readers(&self, root: &Path) -> Vec<Reader> {
        let mut readers: Vec<(Vec<String>, Reader)> = Vec::new();
        for language in LANGUAGES {
            let extension = language.extensions.first().map_or("", |(e, _)| *e);
            let path = PathBuf::from(format!("a.{extension}"));
            let Some(command) = self.command(&path) else {
                continue;
            };
            if let Some((_, reader)) = readers.iter_mut().find(|(c, _)| *c == command) {
                reader.languages.push(language);
                continue;
            }
            let state = self.state(root, &path);
            if state != State::None {
                let reader = Reader {
                    languages: vec![language],
                    client: self.running(root, &path),
                    starting: state == State::Starting,
                };
                readers.push((command, reader));
            }
        }
        readers.into_iter().map(|(_, reader)| reader).collect()
    }

    /// The server for `path` in the work tree at `root` if it is running, without starting
    /// one or waiting for one to start.
    pub fn running(&self, root: &Path, path: &Path) -> Option<Arc<Client>> {
        let command = self.command(path)?;
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let client = running
            .get(&(root.to_owned(), command))?
            .get()?
            .as_ref()
            .ok()?;
        (!client.stopped()).then(|| client.clone())
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod fake;

/// What [`Client::sync`] knows a text by.
fn text_hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests;
