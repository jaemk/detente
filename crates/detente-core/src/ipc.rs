//! The app instance's socket (ARCH-6): one app per user listens on a Unix socket only the user
//! can reach, and clients send it newline-delimited JSON [`Request`]s, one [`Response`] each.

use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use crate::command::{Command, Outcome, Request, Response, Target};

/// Overrides the socket path, e.g. to run an isolated instance in tests.
pub const SOCKET_ENV: &str = "DETENTE_SOCKET";

/// Where the app listens: `$DETENTE_SOCKET`, else `detente/detente.sock` in
/// `$XDG_RUNTIME_DIR`, else in a `detente-<uid>` directory in the temporary directory. The
/// directory is created private to the user, and one that someone else owns or can open is an
/// error.
pub fn socket_path() -> io::Result<PathBuf> {
    if let Some(path) = std::env::var_os(SOCKET_ENV) {
        return Ok(PathBuf::from(path));
    }
    let dir = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(runtime) if !runtime.is_empty() => PathBuf::from(runtime).join("detente"),
        _ => {
            let tmp = std::env::temp_dir();
            tmp.join(format!("detente-{}", current_uid(&tmp)?))
        }
    };
    private_dir(&dir)?;
    Ok(dir.join("detente.sock"))
}

/// The uid files this process creates in `dir` get: the user's.
fn current_uid(dir: &Path) -> io::Result<u32> {
    let probe = dir.join(format!("detente-uid-{}", std::process::id()));
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe);
    let uid = file.and_then(|file| file.metadata()).map(|meta| meta.uid());
    let _ = fs::remove_file(&probe);
    uid
}

/// Creates `dir` readable only by the user, or checks that an existing one is.
fn private_dir(dir: &Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    let parent = dir.parent().unwrap_or(Path::new("/"));
    let meta = fs::symlink_metadata(dir)?;
    let private = meta.is_dir()
        && meta.uid() == current_uid(parent)?
        && meta.permissions().mode() & 0o077 == 0;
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
/// and is replaced.
pub fn bind(path: &Path) -> io::Result<Bound> {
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
        self.serve_connections(move |_, request| handler(request), |_| {})
    }

    /// Like [`Server::serve`], numbering connections from 1: `handler` gets the number of the
    /// connection a request came on, and `closed` runs once with it when the connection ends.
    pub fn serve_connections<F, C>(&self, handler: F, closed: C) -> io::Result<()>
    where
        F: Fn(u64, Request) -> Result<Outcome, String> + Send + Sync + 'static,
        C: Fn(u64) + Send + Sync + 'static,
    {
        let handler = Arc::new(handler);
        let closed = Arc::new(closed);
        for (stream, number) in self.listener.incoming().zip(1..) {
            let stream = stream?;
            let handler = Arc::clone(&handler);
            let closed = Arc::clone(&closed);
            thread::spawn(move || {
                if let Err(err) = connection(stream, &|request| handler(number, request)) {
                    log_error(&err);
                }
                closed(number);
            });
        }
        Ok(())
    }
}

fn log_error(err: &io::Error) {
    if err.kind() != io::ErrorKind::BrokenPipe {
        eprintln!("detente: connection failed: {err}");
    }
}

fn connection(
    stream: UnixStream,
    handler: &dyn Fn(Request) -> Result<Outcome, String>,
) -> io::Result<()> {
    let mut writer = stream.try_clone()?;
    for line in BufReader::new(stream).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Request>(&line) {
            Ok(request) => Response {
                id: request.id,
                result: handler(request),
            },
            Err(err) => Response {
                id: 0,
                result: Err(format!("not a request: {err}")),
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
}

impl Client {
    pub fn connect(path: &Path) -> io::Result<Client> {
        let writer = UnixStream::connect(path)?;
        Ok(Client {
            reader: BufReader::new(writer.try_clone()?),
            writer,
            next_id: 1,
            session: None,
        })
    }

    /// Sends each request as agent session `label`'s (AGENT-1).
    pub fn with_session(mut self, label: impl Into<String>) -> Client {
        self.session = Some(label.into());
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
        let id = self.next_id;
        self.next_id += 1;
        send(
            &mut self.writer,
            &Request {
                id,
                target,
                session: self.session.clone(),
                command,
            },
        )?;
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let response: Response = serde_json::from_str(&line).map_err(io::Error::other)?;
        if response.id != id {
            return Err(io::Error::other(format!(
                "expected the response to {id}, got {}",
                response.id
            )));
        }
        Ok(response.result)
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
                move |number, request| {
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
    fn bad_lines_get_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detente.sock");
        serve(&path);

        let mut stream = UnixStream::connect(&path).unwrap();
        stream.write_all(b"{\"id\":3}\n").unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let response: Response = serde_json::from_str(&line).unwrap();
        assert_eq!(response.id, 0);
        assert!(response.result.unwrap_err().starts_with("not a request"));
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
        assert!(matches!(bind(&path).unwrap(), Bound::Server(_)));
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
    }
}
