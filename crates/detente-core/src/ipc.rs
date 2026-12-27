//! The app instance's socket (ARCH-6): one app per user listens on a Unix socket only the user
//! can reach, and clients send it newline-delimited JSON [`Request`]s, one [`Response`] each.

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::command::{Command, Outcome, Request, Response, Target};
use crate::update::{RUNNING, Version};

/// Overrides the socket path, e.g. to run an isolated instance in tests.
pub const SOCKET_ENV: &str = "DETENTE_SOCKET";

/// Where the app listens: `$DETENTE_SOCKET`, else the settings file's `socket`, else
/// `detente/detente.sock` in `$XDG_RUNTIME_DIR`, else in a `detente-<uid>` directory in the
/// temporary directory. Except with `$DETENTE_SOCKET`, the socket's directory is created
/// private to the user, and one that someone else owns or can open is an error.
pub fn socket_path() -> io::Result<PathBuf> {
    if let Some(path) = std::env::var_os(SOCKET_ENV) {
        return Ok(PathBuf::from(path));
    }
    let configured = crate::settings::configured_socket()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    if let Some(path) = configured {
        let dir = path.parent().unwrap_or(Path::new("/"));
        if let Some(parent) = dir.parent() {
            fs::create_dir_all(parent)?;
        }
        private_dir(dir).map_err(|error| match error.kind() {
            io::ErrorKind::PermissionDenied => io::Error::new(
                error.kind(),
                format!(
                    "{error}; give the setting `socket` a directory of its own, e.g. \
                     ~/.detente/detente.sock"
                ),
            ),
            _ => error,
        })?;
        return Ok(path);
    }
    let dir = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(runtime) if !runtime.is_empty() => PathBuf::from(runtime).join("detente"),
        _ => {
            let tmp = std::env::temp_dir();
            tmp.join(format!("detente-{}", current_uid()))
        }
    };
    private_dir(&dir)?;
    Ok(dir.join("detente.sock"))
}

/// How the app's answer to a line it can not read starts, e.g. a command it does not know.
const UNREAD: &str = "not a request: ";

/// The user's uid, which the files this process creates get.
fn current_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// Creates `dir` readable only by the user, or checks that an existing one is.
fn private_dir(dir: &Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    let meta = fs::symlink_metadata(dir)?;
    let private =
        meta.is_dir() && meta.uid() == current_uid() && meta.permissions().mode() & 0o077 == 0;
    if private {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is not a directory private to this user", dir.display()),
        ))
    }
}

/// The result of [`bind`].
pub enum Bound {
    /// This process now owns the socket.
    Server(Server),
    /// An app is already listening there.
    Running,
}

/// Listens on `path`. A socket file nobody answers on is left over from an app that exited,
/// and is replaced. Apps starting at once take turns, through a lock file beside the socket,
/// so one cannot remove the socket another has just bound.
pub fn bind(path: &Path) -> io::Result<Bound> {
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)?;
    // Released when the file closes, on return.
    lock.lock()?;
    match UnixListener::bind(path) {
        Ok(listener) => Ok(Bound::Server(Server {
            listener,
            path: path.to_path_buf(),
        })),
        Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
            if UnixStream::connect(path).is_ok() {
                return Ok(Bound::Running);
            }
            fs::remove_file(path)?;
            let listener = UnixListener::bind(path)?;
            Ok(Bound::Server(Server {
                listener,
                path: path.to_path_buf(),
            }))
        }
        Err(err) => Err(err),
    }
}

/// A bound socket. Dropping it removes the socket file.
pub struct Server {
    listener: UnixListener,
    path: PathBuf,
}

impl Server {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Accepts connections until the listener fails, answering each on its own thread:
    /// `handler` runs once per request, in order per connection. A line that is not a
    /// request gets a response with id 0 and the parse error.
    pub fn serve<F>(&self, handler: F) -> io::Result<()>
    where
        F: Fn(Request) -> Result<Outcome, String> + Send + Sync + 'static,
    {
        self.serve_connections(move |_, request, _| handler(request), |_| {})
    }

    /// Like [`Server::serve`], numbering connections from 1: `handler` gets the number of the
    /// connection a request came on, and its other end, and `closed` runs once with the number
    /// when the connection ends.
    pub fn serve_connections<F, C>(&self, handler: F, closed: C) -> io::Result<()>
    where
        F: Fn(u64, Request, &Peer) -> Result<Outcome, String> + Send + Sync + 'static,
        C: Fn(u64) + Send + Sync + 'static,
    {
        let handler = Arc::new(handler);
        let closed = Arc::new(closed);
        let mut number = 0;
        accept(self.listener.incoming(), |stream| {
            number += 1;
            let handler = Arc::clone(&handler);
            let closed = Arc::clone(&closed);
            thread::spawn(move || {
                let handler = |request, peer: &Peer| handler(number, request, peer);
                if let Err(err) = connection(stream, &handler) {
                    log_error(&err);
                }
                closed(number);
            });
        })
    }
}

/// The other end of a connection.
pub struct Peer<'a>(&'a UnixStream);

impl Peer<'_> {
    /// Whether it closed the connection, as when its process was killed.
    pub fn gone(&self) -> bool {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let mut looked = [PollFd::new(self.0, PollFlags::IN)];
        let now = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        poll(&mut looked, Some(&now)).is_ok() && looked[0].revents().contains(PollFlags::HUP)
    }
}

/// Hands each of `incoming`'s connections to `serve`, going on past errors that pass.
fn accept<T>(
    incoming: impl Iterator<Item = io::Result<T>>,
    mut serve: impl FnMut(T),
) -> io::Result<()> {
    for stream in incoming {
        match stream {
            Ok(stream) => serve(stream),
            Err(err) if passes(&err) => {
                log_error(&err);
                // Out of descriptors, the next accept fails at once until one is closed.
                thread::sleep(Duration::from_millis(100));
            }
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

/// Whether accepting may work again later: the client gave up, a signal arrived, or the
/// process or system ran short of descriptors or memory.
fn passes(err: &io::Error) -> bool {
    // The same numbers on Linux and macOS.
    const ENFILE: i32 = 23;
    const EMFILE: i32 = 24;
    matches!(
        err.kind(),
        io::ErrorKind::ConnectionAborted | io::ErrorKind::Interrupted | io::ErrorKind::OutOfMemory
    ) || matches!(err.raw_os_error(), Some(ENFILE | EMFILE))
}

fn log_error(err: &io::Error) {
    if err.kind() != io::ErrorKind::BrokenPipe {
        eprintln!("detente: connection failed: {err}");
    }
}

fn connection(
    stream: UnixStream,
    handler: &dyn Fn(Request, &Peer) -> Result<Outcome, String>,
) -> io::Result<()> {
    let mut writer = stream.try_clone()?;
    // Lines of bytes: one that is not UTF-8 is answered, not taken for a broken connection.
    for line in BufReader::new(stream).split(b'\n') {
        let line = line?;
        if line.trim_ascii().is_empty() {
            continue;
        }
        let response = match serde_json::from_slice::<Request>(&line) {
            Ok(request) => Response {
                id: request.id,
                result: handler(request, &Peer(&writer)),
            },
            // Answered as the request it names, when it names one: e.g. a command this
            // version does not know.
            Err(err) => Response {
                id: serde_json::from_slice::<serde_json::Value>(&line)
                    .ok()
                    .and_then(|v| v.get("id")?.as_u64())
                    .unwrap_or(0),
                result: Err(format!("{UNREAD}{err}")),
            },
        };
        send(&mut writer, &response)?;
    }
    Ok(())
}

fn send<T: serde::Serialize>(writer: &mut UnixStream, value: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(value).map_err(io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line)
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// A connection to the app.
pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: u64,
    session: Option<String>,
    /// Whether `session` is a named session's name (AGENT-10).
    named: bool,
}

impl Client {
    pub fn connect(path: &Path) -> io::Result<Client> {
        let writer = UnixStream::connect(path)?;
        Ok(Client {
            reader: BufReader::new(writer.try_clone()?),
            writer,
            next_id: 1,
            session: None,
            named: false,
        })
    }

    /// Sends each request as agent session `label`'s (AGENT-1).
    pub fn with_session(mut self, label: impl Into<String>) -> Client {
        self.session = Some(label.into());
        self
    }

    /// Sends each request as named session `name`'s (AGENT-10), whose window outlives this
    /// connection.
    pub fn with_named_session(mut self, name: impl Into<String>) -> Client {
        self.session = Some(name.into());
        self.named = true;
        self
    }

    /// Sends later requests as agent session `label`'s.
    pub fn set_session(&mut self, label: impl Into<String>) {
        self.session = Some(label.into());
    }

    /// Sends `command` for `target` and waits for its result. The outer error is the
    /// connection failing; the inner one is the app refusing the command.
    pub fn call(
        &mut self,
        target: Target,
        command: Command,
    ) -> io::Result<Result<Outcome, String>> {
        let id = self.request(target, command)?;
        self.answer(id)
    }

    /// The result of request `id`. When the app could not read the request, or this program can
    /// not read its result, the error says which of the two is older.
    fn answer(&mut self, id: u64) -> io::Result<Result<Outcome, String>> {
        let error = match self.response(id) {
            Ok(Err(error)) if error.starts_with(UNREAD) => error,
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                format!("the app's answer could not be read: {error}")
            }
            answered => return answered,
        };
        // Without the names of all the commands there are.
        let error = error.split(", expected one of").next().unwrap_or_default();
        let ping = self.request(Target::Focused, Command::Ping);
        Ok(Err(match ping.and_then(|id| self.response(id)) {
            Ok(Ok(Outcome::Pong { version })) => format!("{} ({error})", mismatch(&version)),
            _ => error.to_owned(),
        }))
    }

    /// Sends `command` for `target`, giving the id its response carries. An error means the
    /// app never got the request: a line is written whole or the write fails.
    fn request(&mut self, target: Target, command: Command) -> io::Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        send(
            &mut self.writer,
            &Request {
                id,
                target,
                session: self.session.clone(),
                named: self.named,
                command,
            },
        )?;
        Ok(id)
    }

    /// Whether the app has not closed the connection, nor sent anything unasked. A write to a
    /// connection the app closed can still succeed on some systems (macOS), and only the read
    /// of its response then fails, too late to tell the app never got it.
    fn open(&mut self) -> bool {
        if !self.reader.buffer().is_empty() || self.writer.set_nonblocking(true).is_err() {
            return false;
        }
        let read = self.reader.get_mut().read(&mut [0]);
        let restored = self.writer.set_nonblocking(false).is_ok();
        restored && matches!(read, Err(e) if e.kind() == io::ErrorKind::WouldBlock)
    }

    /// Waits for the response to request `id`.
    fn response(&mut self, id: u64) -> io::Result<Result<Outcome, String>> {
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let response: Response = serde_json::from_str(&line)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        // Id 0 answers a request the app could not read an id from: this one.
        if response.id != id && !(response.id == 0 && response.result.is_err()) {
            return Err(io::Error::other(format!(
                "expected the response to {id}, got {}",
                response.id
            )));
        }
        Ok(response.result)
    }
}

/// Why the app, of version `app`, and this program do not read each other, and what to do.
fn mismatch(app: &str) -> String {
    const QUIT: &str = "quit it (detente > Quit) and call again to start this version";
    match (Version::parse(app), Version::running()) {
        (Some(theirs), Some(own)) if theirs < own => format!(
            "the running detente app is version {app}, older than this command ({RUNNING}); {QUIT}"
        ),
        (Some(theirs), Some(own)) if theirs > own => format!(
            "this command is detente {RUNNING}, older than the running app ({app}); start it \
             again, or what started it (in Claude Code, /mcp reconnects the MCP server)"
        ),
        _ => format!("the running detente app is another build of version {app}; {QUIT}"),
    }
}

/// A [`Client`] kept between calls and replaced when its connection fails, e.g. because the
/// app exited and another was started since.
pub struct Reconnecting<F> {
    connect: F,
    client: Option<Client>,
}

impl<F: FnMut() -> io::Result<Client>> Reconnecting<F> {
    /// Connects with `connect` on the first call and after a connection fails.
    pub fn new(connect: F) -> Reconnecting<F> {
        Reconnecting {
            connect,
            client: None,
        }
    }

    /// Like [`Client::call`], as agent session `session`. A request the kept connection could
    /// not send is sent once more on a new one. A connection that fails after the request was
    /// sent is an error, since the app may have run the command; the next call reconnects.
    pub fn call(
        &mut self,
        session: &str,
        target: Target,
        command: Command,
    ) -> io::Result<Result<Outcome, String>> {
        // A connection the app closed is not written to: the request goes on a new one.
        let kept = self.client.take().and_then(|mut c| c.open().then_some(c));
        if let Some(mut client) = kept {
            client.set_session(session);
            if let Ok(id) = client.request(target, command.clone()) {
                let result = client.answer(id)?;
                self.client = Some(client);
                return Ok(result);
            }
        }
        let mut client = (self.connect)()?;
        client.set_session(session);
        let result = client.call(target, command)?;
        self.client = Some(client);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serve(path: &Path) {
        let Ok(Bound::Server(server)) = bind(path) else {
            panic!("expected to bind {}", path.display());
        };
        thread::spawn(move || {
            server.serve(|request| match request.command {
                Command::Ping => Ok(Outcome::Pong {
                    version: "test".into(),
                }),
                Command::Open { path, .. } => match request.target {
                    Target::Window(window) => Ok(Outcome::Opened {
                        window,
                        view: 1,
                        highlight: None,
                        held: false,
                        edits: Default::default(),
                    }),
                    _ => Err(format!("no window for {}", path.display())),
                },
                _ => Err("unsupported".into()),
            })
        });
    }

    #[test]
    fn clients_get_their_results() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente.sock");
        serve(&path);

        let mut client = Client::connect(&path).unwrap();
        let pong = client.call(Target::Focused, Command::Ping).unwrap();
        assert_eq!(
            pong,
            Ok(Outcome::Pong {
                version: "test".into()
            })
        );
        let open = |path: &str| Command::Open {
            repo: "/r".into(),
            path: path.into(),
            rev: None,
            lines: None,
            pane: None,
        };
        assert_eq!(
            client.call(Target::Window(4), open("a.rs")).unwrap(),
            Ok(Outcome::Opened {
                window: 4,
                view: 1,
                highlight: None,
                held: false,
                edits: Default::default(),
            })
        );
        assert_eq!(
            client.call(Target::New, open("b.rs")).unwrap(),
            Err("no window for b.rs".into())
        );

        let mut other = Client::connect(&path).unwrap();
        assert!(other.call(Target::Focused, Command::Ping).unwrap().is_ok());
    }

    #[test]
    fn connections_are_numbered_carry_their_session_and_report_closing() {
        use std::sync::Mutex;
        use std::sync::mpsc;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente.sock");
        let Ok(Bound::Server(server)) = bind(&path) else {
            panic!("expected to bind");
        };
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let (closed, closes) = mpsc::channel();
        let closed = Mutex::new(closed);
        thread::spawn(move || {
            server.serve_connections(
                move |number, request, _| {
                    record.lock().unwrap().push((number, request.session));
                    Ok(Outcome::Pong {
                        version: "test".into(),
                    })
                },
                move |number| closed.lock().unwrap().send(number).unwrap(),
            )
        });

        let mut agent = Client::connect(&path).unwrap().with_session("repo");
        let mut cli = Client::connect(&path).unwrap();
        agent.call(Target::Focused, Command::Ping).unwrap().unwrap();
        cli.call(Target::Focused, Command::Ping).unwrap().unwrap();
        agent.call(Target::Focused, Command::Ping).unwrap().unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            [
                (1, Some("repo".into())),
                (2, None),
                (1, Some("repo".into()))
            ]
        );
        drop(agent);
        let timeout = std::time::Duration::from_secs(5);
        assert_eq!(closes.recv_timeout(timeout), Ok(1));
        drop(cli);
        assert_eq!(closes.recv_timeout(timeout), Ok(2));
    }

    #[test]
    fn a_request_held_sees_that_its_client_is_gone() {
        use std::sync::Mutex;
        use std::sync::mpsc;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente.sock");
        let Ok(Bound::Server(server)) = bind(&path) else {
            panic!("expected to bind");
        };
        let (seen, sees) = mpsc::channel();
        let seen = Mutex::new(seen);
        thread::spawn(move || {
            server.serve_connections(
                move |_, _, peer| {
                    let seen = seen.lock().unwrap();
                    seen.send(peer.gone()).unwrap();
                    while !peer.gone() {
                        thread::sleep(Duration::from_millis(1));
                    }
                    seen.send(true).unwrap();
                    Err("nobody hears this".into())
                },
                |_| {},
            )
        });

        let mut client = Client::connect(&path).unwrap();
        client.request(Target::Focused, Command::Ping).unwrap();
        let timeout = Duration::from_secs(5);
        assert_eq!(sees.recv_timeout(timeout), Ok(false), "it waits");
        // As when its process ends; a child another test forked may hold a copy.
        client.writer.shutdown(std::net::Shutdown::Both).unwrap();
        assert_eq!(sees.recv_timeout(timeout), Ok(true));
    }

    /// A stand-in app that takes one request per connection, answers it when `answer`, and
    /// closes. `closed` gets a message after each connection ends.
    fn one_request_app(path: &Path, answer: bool) -> std::sync::mpsc::Receiver<()> {
        let listener = UnixListener::bind(path).unwrap();
        let (closed, closes) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut line = String::new();
                BufReader::new(stream.try_clone().unwrap())
                    .read_line(&mut line)
                    .unwrap();
                let request: Request = serde_json::from_str(&line).unwrap();
                if answer {
                    let result = Ok(Outcome::Pong {
                        version: request.session.unwrap_or_default(),
                    });
                    let response = Response {
                        id: request.id,
                        result,
                    };
                    send(&mut stream, &response).unwrap();
                }
                // Dropping alone leaves the connection open while a child another test forked
                // still holds a copy of it.
                stream.shutdown(std::net::Shutdown::Both).unwrap();
                drop(stream);
                if closed.send(()).is_err() {
                    break;
                }
            }
        });
        closes
    }

    #[test]
    fn an_unsent_request_is_sent_again_on_a_new_connection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente.sock");
        let closes = one_request_app(&path, true);
        let mut connects = 0;
        let mut client = Reconnecting::new(|| {
            connects += 1;
            Client::connect(&path)
        });
        let pong = |label: &str| {
            Ok(Ok(Outcome::Pong {
                version: label.into(),
            }))
        };

        let first = client.call("one", Target::Focused, Command::Ping);
        assert_eq!(first.map_err(|e| e.kind()), pong("one"));
        // The app closed the connection, as an app that exited does.
        closes
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let second = client.call("two", Target::Focused, Command::Ping);
        assert_eq!(second.map_err(|e| e.kind()), pong("two"));
        drop(client);
        assert_eq!(connects, 2);
    }

    #[test]
    fn a_request_the_app_got_is_not_sent_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente.sock");
        let closes = one_request_app(&path, false);
        let mut connects = 0;
        let mut client = Reconnecting::new(|| {
            connects += 1;
            Client::connect(&path)
        });

        let lost = client.call("one", Target::Focused, Command::Ping);
        assert_eq!(
            lost.map_err(|e| e.kind()),
            Err(io::ErrorKind::UnexpectedEof)
        );
        closes
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        // The failed connection was dropped, so this call starts on a new one.
        let again = client.call("one", Target::Focused, Command::Ping);
        assert_eq!(
            again.map_err(|e| e.kind()),
            Err(io::ErrorKind::UnexpectedEof)
        );
        drop(client);
        assert_eq!(connects, 2);
    }

    #[test]
    fn a_request_or_result_of_another_version_names_the_older_side() {
        // An app of `version` that answers all but a ping with `line`, which has `ID` for the id.
        let ask = |version: &str, line: &str| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("detente.sock");
            let listener = UnixListener::bind(&path).unwrap();
            let (version, line) = (version.to_owned(), line.to_owned());
            thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let mut writer = stream.try_clone().unwrap();
                for request in BufReader::new(stream).lines() {
                    let request: Request = serde_json::from_str(&request.unwrap()).unwrap();
                    let id = request.id;
                    if request.command != Command::Ping {
                        writeln!(writer, "{}", line.replace("ID", &id.to_string())).unwrap();
                        continue;
                    }
                    let result = Ok(Outcome::Pong {
                        version: version.clone(),
                    });
                    send(&mut writer, &Response { id, result }).unwrap();
                }
            });
            let mut client = Reconnecting::new(|| Client::connect(&path));
            (client.call("one", Target::Focused, Command::GetLayout))
                .unwrap()
                .unwrap_err()
        };
        let unknown = r#"{"id":ID,"result":{"Err":"not a request: unknown variant `get_layout`, expected one of `ping`, `open`"}}"#;
        let own = RUNNING;
        assert_eq!(
            ask("0.1.0", unknown),
            format!(
                "the running detente app is version 0.1.0, older than this command ({own}); quit it (detente > Quit) and call again to start this version (not a request: unknown variant `get_layout`)"
            )
        );
        let ahead = ask("999.0.0", r#"{"id":ID,"result":{"Ok":{"outcome":"sung"}}}"#);
        let newer =
            format!("this command is detente {own}, older than the running app (999.0.0); ");
        assert!(ahead.starts_with(&newer), "{ahead}");
        assert!(ahead.contains("unknown variant `sung`"), "{ahead}");
        let same = ask(own, unknown);
        let build = format!("the running detente app is another build of version {own}; quit it");
        assert!(same.starts_with(&build), "{same}");
        // An app that refuses a command it knows is not told apart from it.
        let refused = r#"{"id":ID,"result":{"Err":"no window 4"}}"#;
        assert_eq!(ask("0.1.0", refused), "no window 4");
    }

    #[test]
    fn bad_lines_get_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente.sock");
        serve(&path);

        let mut stream = UnixStream::connect(&path).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut answer = |stream: &mut UnixStream, line: &[u8]| -> Response {
            stream.write_all(line).unwrap();
            let mut answer = String::new();
            reader.read_line(&mut answer).unwrap();
            serde_json::from_str(&answer).unwrap()
        };
        // Answered as the request it names.
        let response = answer(&mut stream, b"{\"id\":3}\n");
        assert_eq!(response.id, 3);
        assert!(response.result.unwrap_err().starts_with("not a request"));
        // A line that is not UTF-8 is answered too, and the connection stays.
        let response = answer(&mut stream, b"{\"id\":4,\"x\":\"\xff\"}\n");
        assert_eq!(response.id, 0);
        assert!(response.result.unwrap_err().starts_with("not a request"));
        let response = answer(&mut stream, b"[]\n");
        assert_eq!(response.id, 0);
        assert!(response.result.is_err());
    }

    #[test]
    fn a_second_bind_finds_the_running_app() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente.sock");
        serve(&path);
        assert!(matches!(bind(&path).unwrap(), Bound::Running));
    }

    #[test]
    fn stale_sockets_are_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente.sock");
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists(), "an exited app leaves its socket file");
        // A child another test forked can hold a copy of the listener until it execs, and the
        // socket answers until then.
        let replaced = (0..200).any(|_| {
            let bound = matches!(bind(&path).unwrap(), Bound::Server(_));
            if !bound {
                thread::sleep(std::time::Duration::from_millis(10));
            }
            bound
        });
        assert!(replaced);
    }

    #[test]
    fn apps_starting_at_once_agree_on_one_server() {
        let dir = tempfile::tempdir().unwrap();
        for round in 0..200 {
            let path = dir.path().join(format!("{round}.sock"));
            drop(UnixListener::bind(&path).unwrap());
            // A child another test forked can hold a copy of the listener until it execs.
            while UnixStream::connect(&path).is_ok() {
                thread::sleep(std::time::Duration::from_millis(1));
            }
            let start = std::sync::Barrier::new(4);
            let bound: Vec<Bound> = thread::scope(|scope| {
                let apps: Vec<_> = (0..4)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            bind(&path).unwrap()
                        })
                    })
                    .collect();
                apps.into_iter().map(|app| app.join().unwrap()).collect()
            });
            let servers = bound
                .iter()
                .filter(|b| matches!(b, Bound::Server(_)))
                .count();
            assert_eq!(servers, 1, "round {round}");
        }
    }

    #[test]
    fn accepting_goes_on_past_errors_that_pass() {
        let os = io::Error::from_raw_os_error;
        let incoming = [
            Ok(1),
            Err(os(24)),
            Err(io::Error::from(io::ErrorKind::ConnectionAborted)),
            Ok(2),
            Err(os(9)),
            Ok(3),
        ];
        let mut served = Vec::new();
        let ended = accept(incoming.into_iter(), |n| served.push(n));
        assert_eq!(served, [1, 2]);
        assert_eq!(
            ended.unwrap_err().raw_os_error(),
            Some(9),
            "a bad descriptor"
        );
    }

    #[test]
    fn dropping_the_server_removes_the_socket() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente.sock");
        let Bound::Server(server) = bind(&path).unwrap() else {
            panic!("expected to bind");
        };
        assert!(path.exists());
        drop(server);
        assert!(!path.exists());
    }

    #[test]
    fn socket_directories_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let private = dir.path().join("detente");
        private_dir(&private).unwrap();
        let mode = fs::metadata(&private).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        private_dir(&private).unwrap();

        let open = dir.path().join("open");
        fs::create_dir(&open).unwrap();
        fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
        let err = private_dir(&open).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

        // An existing private directory is fine though its parent cannot be written, as
        // `/run/user/UID` under `/run/user`.
        let parent = dir.path().join("locked");
        let inner = parent.join("detente");
        fs::create_dir(&parent).unwrap();
        private_dir(&inner).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o500)).unwrap();
        let checked = private_dir(&inner);
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
        checked.unwrap();
    }
}
