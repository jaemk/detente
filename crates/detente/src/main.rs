#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

#[macro_use]
mod say;

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod desktop;
mod update;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use detente_core::command::Target;
use detente_core::conflict;

/// What `detente --help` ends with.
const EXAMPLES: &str = "\
Examples:
  detente                       Open the repository here
  detente diff                  Show the uncommitted changes
  detente review                List the pull requests to review, and your own
  detente review 34             Show a pull request
  detente diff main...          Show what the branch changed since it left main
  detente open src/lib.rs:40    Show a file at a line
  detente auth login            Sign in to GitHub
  claude mcp add detente -- detente mcp
                                Let Claude Code drive the window

Docs: https://jaemk.github.io/detente/";

/// Review code changes and GitHub pull requests, on your own or with a coding agent.
///
/// With no command, opens the app on the repository containing PATH (the current directory by
/// default): its merge conflicts if it has any, else the tabs it had when it was open last, else
/// its uncommitted changes, else its README or first file. Outside a repository, shows a welcome page.
#[derive(Debug, Parser)]
#[command(
    name = "detente",
    version,
    about,
    args_conflicts_with_subcommands = true,
    after_help = EXAMPLES
)]
struct Cli {
    /// A directory or file in the repository to open: a file is shown when there are no
    /// conflicts. Or a link: `detente://...`, or GitHub's to a pull request, issue, Actions run,
    /// commit, comparison, file, or repository.
    path: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Show a GitHub pull request in the detente window, or list those to review and your own.
    ///
    /// Reads it with the GitHub token (see `detente auth`), fetches its commits
    /// into the current repository when they are missing, and prints `#N TITLE: window W, view
    /// V`. Without a pull request, prints the open ones that ask for your review, your own, and
    /// those you opened lately.
    /// Exits 2 when it can't be read or shown.
    Review {
        /// `N` or `#N` (of the repository's GitHub remote, upstream first),
        /// `OWNER/NAME#N`, `HOST/OWNER/NAME#N`, or a URL.
        pull: Option<String>,
        /// Open in the window with this id.
        #[arg(long, conflicts_with = "new_window", requires = "pull")]
        window: Option<u64>,
        /// Open in a new window.
        #[arg(long, requires = "pull")]
        new_window: bool,
    },
    /// Show the work tree's changes, or those between two revisions, in the detente window.
    ///
    /// With no revisions, shows the work tree's changes from `HEAD`; with BASE only, from BASE
    /// to the work tree. BASE may be a range as git writes it: `A..B` is from A to B, and
    /// `A...B` from their merge base to B, an empty side being `HEAD`. BASE `reviewed` is the
    /// last review snapshot, which Mark Work Tree Reviewed in the app makes. Prints
    /// `window W, view V`. Exits 2 when nothing changed or the app can't be reached.
    Diff {
        /// The revision to compare from: `HEAD` by default.
        base: Option<String>,
        /// The revision to compare to: the work tree by default.
        rev: Option<String>,
        /// Only the changes within this file or directory.
        #[arg(last = true)]
        path: Option<PathBuf>,
        /// Open in the window with this id.
        #[arg(long, conflicts_with = "new_window")]
        window: Option<u64>,
        /// Open in a new window.
        #[arg(long)]
        new_window: bool,
    },
    /// Show files in the detente window.
    ///
    /// Starts the app when it is not running, as every command that shows something does.
    /// Prints `PATH: window W, view V` for each file opened, and `, highlight H` for the focus
    /// highlight of its lines. Exits 2 when a file can't be
    /// opened or the app can't be reached.
    Open {
        /// Files as `PATH`, `PATH:LINE`, or `PATH:START-END`, or links as `detente` itself takes.
        #[arg(required = true)]
        paths: Vec<String>,
        /// Show the files at this revision instead of the work tree.
        #[arg(long)]
        rev: Option<String>,
        /// Open in the window with this id.
        #[arg(long, conflicts_with = "new_window")]
        window: Option<u64>,
        /// Open in a new window.
        #[arg(long)]
        new_window: bool,
    },
    /// List the issues of the current repository's GitHub remote.
    ///
    /// Prints `#N TITLE (AUTHOR) [LABEL]... N comments` lines, most recently updated first (up to 100).
    /// Exits 2 when they can't be read.
    Issues {
        /// Words to search for, in GitHub's search syntax, e.g. `label:bug crash`.
        query: Vec<String>,
        /// List closed issues instead of open ones.
        #[arg(long, conflicts_with = "all")]
        closed: bool,
        /// List open and closed issues.
        #[arg(long)]
        all: bool,
    },
    /// Clone a GitHub repository, or find its clone, and print the folder.
    ///
    /// The folder is `OWNER/NAME` under `[clone] dir` (`~/src` by default) unless FOLDER is
    /// given. The clone has every commit, and gets a file's contents when they are first read.
    /// Exits 2 when it can't be cloned.
    Clone {
        /// `OWNER/NAME`, `HOST/OWNER/NAME`, or a GitHub URL.
        repository: String,
        /// Clone to this folder instead.
        folder: Option<PathBuf>,
        /// Then open it, as `detente PATH` does.
        #[arg(long)]
        open: bool,
    },
    /// List the conflict hunks in files with git conflict markers.
    ///
    /// Exits 1 when any file has a conflict, 2 when a file can't be read or has malformed
    /// markers.
    Conflicts {
        /// Files to read; the repository's unmerged text files when omitted.
        files: Vec<PathBuf>,
    },
    /// Settle the obvious conflicts of the current merge, rebase, or cherry-pick.
    ///
    /// Does what the app's magic wand does to each unmerged file. A file that resolves fully is
    /// written and staged. Any other is rewritten with only its remaining conflicts, as
    /// diff3-style markers, when anything in it was resolved; one with nothing resolved keeps
    /// git's markers. A file edited by hand since the merge wrote it is left as it is, unless
    /// --force. Exits 1 when conflicts remain, 2 on errors.
    Resolve {
        /// Unmerged files to resolve; all of them when omitted.
        files: Vec<PathBuf>,
        /// Print what would be resolved without writing or staging anything.
        #[arg(long)]
        dry_run: bool,
        /// Resolve files edited by hand too, overwriting the edits.
        #[arg(long)]
        force: bool,
        /// Keep one side of files that are not text merges (deleted on a side, binary, a link,
        /// or a submodule): its version, or no file when that side deleted it. Needs the files named.
        #[arg(long, value_enum, requires = "files")]
        keep: Option<KeepSide>,
    },
    /// Sign in to GitHub, and check the token used.
    ///
    /// The settings file's `[github]` table picks where the token comes from: `token = "auto"`
    /// (the default: the keychain, else `gh auth token`, else the variable `token_env` names,
    /// `GITHUB_TOKEN` by default), `"gh"`, `"env"`, or `"keychain"`.
    Auth {
        #[command(subcommand)]
        action: Auth,
    },
    /// Print, edit, or check the settings file.
    ///
    /// Without an action, prints the file. The file is `~/.config/detente/config.toml`, or the
    /// one `DETENTE_CONFIG` names.
    Config {
        #[command(subcommand)]
        action: Option<Config>,
    },
    /// Print the link to give someone for a page on GitHub: GitHub's, the web app's, or detente's.
    ///
    /// The setting `[agent] links` says which. `github` (the default) prints it as it is, `web`
    /// its page in the web app at `[web] url`, and `desktop` a `detente://` link, which opens it
    /// in the app. A page the one chosen does not show keeps its GitHub link. Agents run it
    /// before giving the user a link.
    Link {
        /// Links to pull requests, issues, commits, comparisons, files, or runs on GitHub.
        #[arg(required = true)]
        urls: Vec<String>,
        /// Where they lead, whatever the setting says.
        #[arg(long, value_enum)]
        to: Option<LinksTo>,
    },
    /// Call an agent tool from the shell, for agents without MCP.
    ///
    /// Runs one tool of `detente mcp` with ARGS, a JSON object (`-` reads it from standard
    /// input), and prints its result as JSON, e.g.
    /// `detente agent open '{"path":"src/lib.rs","start_line":40}'`. `detente agent tools` lists
    /// the tools and `detente agent tools TOOL` prints one's description and arguments. Calls
    /// with the same session name share a window; `detente agent end` marks it disconnected.
    /// Exits 1 when the tool fails and 2 on a bad call.
    ///
    /// The `detente` skill tells an agent when to use which tool:
    /// https://github.com/jaemk/detente/tree/main/skills/detente. `ask`, `tour`, and
    /// `propose_patch` return at once with `wait`, a `detente wait` command: run it in the
    /// background, and it prints the user's decision when it ends.
    Agent {
        /// The tool to call, `tools`, or `end`.
        tool: String,
        /// The tool's arguments as a JSON object (default `{}`), `-` to read them from standard
        /// input; after `tools`, a tool to describe.
        args: Option<String>,
        /// The session's name; by default `DETENTE_SESSION`, else the repository's directory name.
        #[arg(long)]
        session: Option<String>,
    },
    /// Serve the agent tools over MCP, on standard input and output.
    ///
    /// Each server is one agent session with its own window, opened by its first tool call that
    /// shows something. Connects to the app on the first tool call, starting it when it is not
    /// running. Set up Claude Code with `claude mcp add detente -- detente mcp`.
    Mcp,
    /// Wait for an answer to an agent's question, tour, or patch, or for a message.
    ///
    /// Waits until the user answers the question, finishes the tour, or decides on the patch in
    /// the detente window, then prints the result as JSON; or until they send a message from it.
    /// The MCP tools `ask`, `tour`, and `propose_patch` return this command for an agent to
    /// run in the background. `detente wait message` leaves the messages for `get_messages`
    /// to read. When the window is closed first, prints the result as cancelled, with the
    /// `reason`. Exits 1 when `--timeout` passes first (printing the pending result), 2 when
    /// the app can't be reached or has no such item.
    Wait {
        /// What to wait for.
        what: Waited,
        /// The question, tour, or proposal id; none for a message.
        id: Option<u64>,
        /// The window it is in; for a message, the focused one without it.
        #[arg(long)]
        window: Option<u64>,
        /// Give up after this many seconds.
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// Print a completion script for a shell.
    ///
    /// E.g. `detente completions bash > ~/.local/share/bash-completion/completions/detente`.
    Completions {
        /// The shell to complete in.
        shell: clap_complete::Shell,
    },
    /// Print the man page, or write one per command to a directory.
    ///
    /// E.g. `detente man --dir ~/.local/share/man/man1`. A page is printed as roff.
    Man {
        /// Write `detente.1` and a `detente-COMMAND.1` for each command into this directory.
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Put detente among the desktop's applications, and open `detente://` links with it.
    ///
    /// Writes `detente.desktop` and its icon under `~/.local/share` and prints their paths. Run it
    /// again when detente is moved. `Detente.app` does the same on macOS by being installed.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    InstallDesktop {
        /// Remove them instead.
        #[arg(long)]
        remove: bool,
    },
    /// Update detente to its latest release, the way it was installed.
    ///
    /// Asks first. A binary from a release, or `Detente.app`, is replaced once the download's checksum
    /// is checked; for Homebrew runs `brew upgrade`, and for cargo `cargo install`, which builds it.
    /// Exits 2 when it is not updated for an error.
    #[command(visible_alias = "self-update")]
    Update(update::Args),
    /// Run the app with no window, serving `detente open` and agents.
    #[command(hide = true)]
    Serve {
        /// Leave the terminal it is started in, which a ctrl-c then does not end it from.
        #[arg(long)]
        detached: bool,
    },
    /// Write the environment, for the app to have the one the user's shell gives.
    #[cfg(unix)]
    #[command(hide = true, name = detente_core::shell_env::COMMAND)]
    ShellEnv,
    /// Send one command to the app as JSON, e.g. `{"command":"get_layout"}`, and print its
    /// outcome as JSON. For scripts and the acceptance suite.
    #[command(hide = true)]
    Send {
        /// The command, as a JSON object.
        command: String,
        /// Send to the window with this id.
        #[arg(long, conflicts_with = "new_window")]
        window: Option<u64>,
        /// Send to a new window.
        #[arg(long)]
        new_window: bool,
        /// Send as the agent session with this label.
        #[arg(long)]
        session: Option<String>,
    },
}

/// What `detente auth` does.
#[derive(Debug, Subcommand)]
enum Auth {
    /// Sign in through detente's GitHub App in the browser (the device flow), and keep its token
    /// in the system keychain, where it renews itself.
    Login {
        /// The host to sign in to: github.com, or one listed in `[github.hosts]`.
        #[arg(long, default_value = "github.com")]
        host: String,
        /// The client id of the GitHub App to sign in through, with the device flow allowed.
        /// Needed on a host other than github.com.
        #[arg(long)]
        client_id: Option<String>,
    },
    /// Store a GitHub token (a personal access token) in the system keychain, read from
    /// standard input or typed at a hidden prompt.
    SetToken {
        /// The host the token is for: github.com, or one listed in `[github.hosts]`.
        #[arg(long, default_value = "github.com")]
        host: String,
    },
    /// Remove the token from the system keychain.
    #[command(visible_alias = "logout")]
    ClearToken {
        /// The host whose token to remove.
        #[arg(long, default_value = "github.com")]
        host: String,
    },
    /// Print where the token comes from, and the login GitHub knows it as. Exits 1 when there
    /// is none, or GitHub refuses it.
    Status {
        /// Only say where the token comes from, without asking GitHub.
        #[arg(long)]
        offline: bool,
        /// The host whose token to say: github.com, or one listed in `[github.hosts]`. Only
        /// that host is asked whose it is.
        #[arg(long, default_value = "github.com")]
        host: String,
    },
}

/// The side `detente resolve --keep` keeps.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum KeepSide {
    Ours,
    Theirs,
}

/// What `detente config` does.
#[derive(Debug, Clone, Copy, Subcommand)]
enum Config {
    /// Print the settings file. Exits 1 when there is none.
    Show,
    /// Open the settings file in the editor `$VISUAL` or `$EDITOR` names (`vi` without either),
    /// first writing one with every option commented out when there is none. Exits with the
    /// editor's status.
    Edit,
    /// Print the path of the settings file, whether or not it exists.
    Path,
    /// Check the settings file: exits 1 with what is wrong in it, a key it does not know
    /// included. The app says which key bindings cannot be made.
    Check,
    /// Print the default key bindings on this platform (context, keys, action), the actions
    /// without any, then the settings file's `[keys]`.
    Keys,
    /// Print the path of the app's socket: `DETENTE_SOCKET`, else the setting
    /// `socket`, else the default place. Exits 2 when it can't be made.
    Socket,
}

/// Where `detente link` leads to.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum LinksTo {
    Github,
    Web,
    Desktop,
}

/// What `detente wait` waits for.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum Waited {
    Question,
    Tour,
    Patch,
    Message,
}

/// How long one request of `detente wait` holds in the app ([`Cmd::Await`]), in milliseconds;
/// `DETENTE_WAIT_POLL_MS` changes it.
const WAIT_POLL_MS: u64 = 30_000;

#[cfg(unix)]
fn wait(what: Waited, id: Option<u64>, window: Option<u64>, timeout: Option<u64>) -> ExitCode {
    use detente_core::command::{Command as Cmd, Outcome};
    use std::time::{Duration, Instant};

    let (check, target) = match waited(what, id, window) {
        Ok(waited) => waited,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(2);
        }
    };
    let poll = std::env::var("DETENTE_WAIT_POLL_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .unwrap_or(WAIT_POLL_MS);
    // A running app holds what is waited on: a new one would not.
    let mut client = match reach() {
        Ok(client) => client,
        Err(error) => {
            eprintln!("error: could not reach the detente app: {error}");
            return ExitCode::from(2);
        }
    };
    let start = Instant::now();
    let (mut answers, mut dropped) = (false, false);
    loop {
        let held = Instant::now();
        let left = timeout.map_or(Duration::MAX, |secs| {
            Duration::from_secs(secs).saturating_sub(start.elapsed())
        });
        let hold = Duration::from_millis(poll).min(left);
        let wait = Cmd::Await {
            check: Box::new(check.clone()),
            timeout_ms: hold.as_millis() as u64,
        };
        let answered = client.call(target, wait);
        // The connection may have gone with the app still there.
        if !dropped
            && answered.as_ref().is_err_and(dropped_by)
            && let Ok(again) = reach()
        {
            client = again;
            (answers, dropped) = (false, true);
            continue;
        }
        if let Some(why) = gone(target, &answered, answers) {
            return match cancelled(&check, &why) {
                Some(ended) => {
                    println!("{ended}");
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("error: {why}");
                    ExitCode::from(2)
                }
            };
        }
        let outcome = match answered {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(error)) => {
                eprintln!("error: {error}");
                return ExitCode::from(2);
            }
            Err(error) => {
                eprintln!("error: could not reach the detente app: {error}");
                return ExitCode::from(2);
            }
        };
        (answers, dropped) = (true, false);
        let pending = outcome.pending();
        let late = timeout.is_some_and(|secs| start.elapsed() >= Duration::from_secs(secs));
        if !pending || late {
            match (&outcome, serde_json::to_string(&outcome)) {
                (
                    &Outcome::MessageCount {
                        count: count @ 1.., ..
                    },
                    _,
                ) => {
                    let s = if count == 1 { "" } else { "s" };
                    println!("{count} message{s} waiting; read them with get_messages");
                }
                (_, Ok(json)) => println!("{json}"),
                (_, Err(error)) => {
                    eprintln!("error: {error}");
                    return ExitCode::from(2);
                }
            }
            return ExitCode::from(u8::from(pending));
        }
        // The rest of a wait the app cut short.
        std::thread::sleep(hold.saturating_sub(held.elapsed()));
    }
}

/// Why there is no window to ask, when what the app `answered` for `target` says so; `before`,
/// when it was there.
#[cfg(unix)]
fn gone(
    target: Target,
    answered: &std::io::Result<Result<detente_core::command::Outcome, String>>,
    before: bool,
) -> Option<String> {
    match (answered, target) {
        (Ok(Err(error)), Target::Window(id)) if *error == format!("no window {id}") => {
            Some(match before {
                true => format!("window {id} is not open: the user closed it"),
                false => format!(
                    "window {id} is not open: the user closed it, the app quit since, or there \
                     never was one; what was asked in it has to be asked again"
                ),
            })
        }
        (Err(error), _) => {
            dropped_by(error).then(|| "the detente app quit, and its windows with it".into())
        }
        _ => None,
    }
}

/// Whether `error` is that the other end of a connection closed it.
#[cfg(unix)]
fn dropped_by(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionReset, UnexpectedEof};

    matches!(error.kind(), BrokenPipe | ConnectionReset | UnexpectedEof)
}

/// How what `check` asks about ended when its window is gone, and `why`. Messages do not end.
#[cfg(unix)]
fn cancelled(check: &detente_core::command::Command, why: &str) -> Option<serde_json::Value> {
    use detente_core::command::{Answer, Command as Cmd, Outcome, ProposalStatus, TourStatus};

    let outcome = match *check {
        Cmd::GetAnswer { question } => Outcome::Answer {
            question,
            answer: Answer::Cancelled { text: None },
        },
        Cmd::GetTour { tour } => Outcome::Tour {
            tour,
            status: TourStatus::Cancelled,
            step: 0,
            reactions: Vec::new(),
        },
        Cmd::GetProposal { proposal } => Outcome::Proposal {
            proposal,
            status: ProposalStatus::Cancelled,
            error: None,
            edited: None,
            note: None,
            files: None,
        },
        _ => return None,
    };
    let mut ended = serde_json::to_value(outcome).ok()?;
    ended["reason"] = why.into();
    Some(ended)
}

/// The check `detente wait` repeats for `what`, and the window it asks.
#[cfg(unix)]
fn waited(
    what: Waited,
    id: Option<u64>,
    window: Option<u64>,
) -> Result<(detente_core::command::Command, Target), String> {
    use detente_core::command::Command as Cmd;

    let (name, check): (&str, fn(u64) -> Cmd) = match what {
        Waited::Question => ("question", |question| Cmd::GetAnswer { question }),
        Waited::Tour => ("tour", |tour| Cmd::GetTour { tour }),
        Waited::Patch => ("patch", |proposal| Cmd::GetProposal { proposal }),
        Waited::Message => {
            return match id {
                Some(_) => Err("wait message takes no id".into()),
                None => Ok((
                    Cmd::CountMessages,
                    window.map_or(Target::Focused, Target::Window),
                )),
            };
        }
    };
    let id = id.ok_or(format!("wait {name} needs its id"))?;
    let window = window.ok_or(format!("wait {name} needs --window"))?;
    Ok((check(id), Target::Window(window)))
}

#[cfg(not(unix))]
fn wait(_what: Waited, _id: Option<u64>, _window: Option<u64>, _timeout: Option<u64>) -> ExitCode {
    eprintln!("error: `detente wait` needs a Unix socket, which this platform lacks");
    ExitCode::from(2)
}

/// `file` as a path from `root`, its last part as named: a conflicted link is not followed, and
/// a file either side deleted need not exist.
fn within(root: &std::path::Path, file: &std::path::Path) -> Option<PathBuf> {
    let parent = file.parent().filter(|p| !p.as_os_str().is_empty());
    let parent = std::fs::canonicalize(parent.unwrap_or(std::path::Path::new("."))).ok()?;
    let path = parent.join(file.file_name()?);
    path.strip_prefix(root).ok().map(PathBuf::from)
}

/// Keeps `side` of each of the session's files (CONFLI-7); a text conflict is refused.
fn keep(
    repo: &detente_core::git::Repo,
    session: &detente_core::resolution::Session,
    side: KeepSide,
    dry_run: bool,
    mut failed: bool,
) -> ExitCode {
    use detente_core::git::Keep;

    let (side, whose, as_it) = match side {
        KeepSide::Ours => (Keep::Ours, "our", "ours"),
        KeepSide::Theirs => (Keep::Theirs, "their", "theirs"),
    };
    for file in &session.files {
        eprintln!(
            "error: {} is a text conflict; resolve it without --keep",
            file.path.display()
        );
        failed = true;
    }
    for (path, _) in &session.other {
        let shown = path.display();
        if dry_run {
            println!("{shown}: would keep {whose} side");
            continue;
        }
        match repo.keep(path, side) {
            Ok(true) => {
                println!("{shown}: kept {whose} version");
            }
            Ok(false) => {
                println!("{shown}: deleted, as {as_it} did");
            }
            Err(error) => {
                eprintln!("error: {shown}: {error}");
                failed = true;
            }
        }
    }
    match failed {
        true => ExitCode::from(2),
        false => ExitCode::SUCCESS,
    }
}

fn resolve(files: &[PathBuf], dry_run: bool, force: bool, side: Option<KeepSide>) -> ExitCode {
    use detente_core::git::Repo;
    use detente_core::resolution::Session;

    let cwd = std::env::current_dir().unwrap_or_default();
    let repo = match Repo::discover(&cwd) {
        Ok(repo) => repo,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(2);
        }
    };
    let mut session = match Session::load(&repo) {
        Ok(session) => session,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(2);
        }
    };
    let mut failed = false;
    if files.is_empty() && session.files.is_empty() && session.other.is_empty() {
        eprintln!("no unmerged files");
    }
    if !files.is_empty() {
        let root = std::fs::canonicalize(repo.root()).unwrap_or_else(|_| repo.root().into());
        let mut wanted = Vec::new();
        for file in files {
            let unmerged = |rel: &PathBuf| {
                session.files.iter().any(|f| &f.path == rel)
                    || session.other.iter().any(|(p, _)| p == rel)
            };
            let followed = || {
                let path = std::fs::canonicalize(file).ok()?;
                path.strip_prefix(&root).ok().map(PathBuf::from)
            };
            let rel = within(&root, file)
                .filter(unmerged)
                .or_else(|| followed().filter(unmerged));
            match rel {
                Some(rel) => wanted.push(rel),
                None => {
                    eprintln!("error: {}: not an unmerged file", file.display());
                    failed = true;
                }
            }
        }
        session.files.retain(|f| wanted.contains(&f.path));
        session.other.retain(|(p, _)| wanted.contains(p));
    }
    if let Some(side) = side {
        return keep(&repo, &session, side, dry_run, failed);
    }
    for (path, error) in &session.other {
        let reason = &error.message;
        eprintln!(
            "error: {}: {reason}; keep a side with `detente resolve --keep ours|theirs FILE`",
            path.display()
        );
        failed = true;
    }
    let mut remaining = false;
    for file in &mut session.files {
        let edited = if force {
            Ok(false)
        } else {
            file.edited_by_hand(&repo)
        };
        match edited {
            Ok(false) => {}
            Ok(true) => {
                eprintln!(
                    "error: {}: edited by hand, so left as it is; --force overwrites it",
                    file.path.display()
                );
                failed = true;
                continue;
            }
            Err(error) => {
                eprintln!("error: {}: {error}", file.path.display());
                failed = true;
                continue;
            }
        }
        let settled = file.magic_wand();
        let path = &file.path;
        let left = file.open().count();
        // A file the wand settled nothing in keeps git's markers, with their labels and style.
        let result = if dry_run || settled == 0 && left > 0 {
            Ok(left)
        } else {
            std::fs::write(repo.root().join(path), file.result_for_work_tree(&repo))
                .map_err(|e| e.to_string())
                .and_then(|()| {
                    if left == 0 {
                        repo.add(path).map_err(|e| e.to_string())
                    } else {
                        Ok(())
                    }
                })
                .map(|()| left)
        };
        match result {
            Ok(0) => {
                println!("{}: resolved", path.display());
            }
            Ok(left) => {
                remaining = true;
                let s = if left == 1 { "" } else { "s" };
                println!("{}: {left} conflict{s} left", path.display());
            }
            Err(error) => {
                eprintln!("error: {}: {error}", path.display());
                failed = true;
            }
        }
    }
    if failed {
        ExitCode::from(2)
    } else if remaining {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// The repository's unmerged text files, as paths from its root with where to read each, and
/// whether there are others, which are named on stderr.
fn unmerged_texts() -> Result<(Vec<(PathBuf, PathBuf)>, bool), detente_core::git::Error> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let repo = detente_core::git::Repo::discover(&cwd)?;
    let (mut texts, mut others) = (Vec::new(), false);
    for path in repo.unmerged()? {
        match repo.stages(&path) {
            Ok(_) => texts.push((path.clone(), repo.root().join(&path))),
            Err(error) => {
                eprintln!("{}: not a text merge: {}", path.display(), error.message);
                others = true;
            }
        }
    }
    Ok((texts, others))
}

/// The size of the conflict markers git writes into the file at `path`, in a repository or not.
fn marker_size(path: &Path) -> usize {
    let sized = || {
        let path = path.canonicalize().ok()?;
        let repo = detente_core::git::Repo::discover(path.parent()?).ok()?;
        Some(repo.marker_size(&path))
    };
    sized().unwrap_or(conflict::MARKER_SIZE)
}

fn conflicts(files: &[PathBuf]) -> ExitCode {
    let mut any = false;
    let mut failed = false;
    let named = |path: &PathBuf| (path.clone(), path.clone());
    let files = match files.is_empty() {
        false => files.iter().map(named).collect(),
        true => match unmerged_texts() {
            Ok((texts, others)) => {
                if texts.is_empty() && !others {
                    eprintln!("no unmerged files");
                }
                any = others;
                texts
            }
            Err(error) => {
                eprintln!("error: {error}");
                return ExitCode::from(2);
            }
        },
    };
    for (name, path) in &files {
        let shown = name.display();
        let parsed = std::fs::read_to_string(path)
            .map_err(|e| detente_core::files::said(&e))
            .and_then(|text| {
                conflict::parse_sized(&text, marker_size(path)).map_err(|e| e.to_string())
            });
        match parsed {
            Ok(found) => {
                for c in &found {
                    println!(
                        "{shown}:{}-{}: {} <-> {}",
                        c.start, c.end, c.ours_label, c.theirs_label
                    );
                }
                any |= !found.is_empty();
            }
            Err(error) => {
                eprintln!("error: {shown}: {error}");
                failed = true;
            }
        }
    }
    if failed {
        ExitCode::from(2)
    } else if any {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn main() -> ExitCode {
    // Read now: an upgrade may replace the file while this runs.
    detente_core::update::program();
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Conflicts { files }) => conflicts(&files),
        Some(Command::Resolve {
            files,
            dry_run,
            force,
            keep,
        }) => resolve(&files, dry_run, force, keep),
        Some(Command::Open {
            paths,
            rev,
            window,
            new_window,
        }) => {
            let target = match (window, new_window) {
                (Some(id), _) => Target::Window(id),
                (None, true) => Target::New,
                (None, false) => Target::Focused,
            };
            open(&paths, rev, target)
        }
        Some(Command::Diff {
            base,
            rev,
            path,
            window,
            new_window,
        }) => {
            let target = match (window, new_window) {
                (Some(id), _) => Target::Window(id),
                (None, true) => Target::New,
                (None, false) => Target::Focused,
            };
            diff(base, rev, path, target)
        }
        Some(Command::Review {
            pull,
            window,
            new_window,
        }) => {
            let target = match (window, new_window) {
                (Some(id), _) => Target::Window(id),
                (None, true) => Target::New,
                (None, false) => Target::Focused,
            };
            match pull {
                Some(pull) => review(&pull, target),
                None => list_pulls(),
            }
        }
        Some(Command::Clone {
            repository,
            folder,
            open,
        }) => clone(&repository, folder, open),
        Some(Command::Issues { query, closed, all }) => {
            use detente_core::github::Open;
            let open = match (closed, all) {
                (_, true) => Open::All,
                (true, _) => Open::Closed,
                _ => Open::Open,
            };
            list_issues(&query.join(" "), open)
        }
        Some(Command::Send {
            command,
            window,
            new_window,
            session,
        }) => {
            let target = match (window, new_window) {
                (Some(id), _) => Target::Window(id),
                (None, true) => Target::New,
                (None, false) => Target::Focused,
            };
            send(&command, target, session)
        }
        Some(Command::Wait {
            what,
            id,
            window,
            timeout,
        }) => wait(what, id, window, timeout),
        Some(Command::Auth { action }) => auth(action),
        Some(Command::Link { urls, to }) => link(&urls, to),
        Some(Command::Config { action }) => config(action.unwrap_or(Config::Show)),
        Some(Command::Mcp) => mcp(),
        Some(Command::Agent {
            tool,
            args,
            session,
        }) => agent(&tool, args.as_deref(), session),
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        Some(Command::InstallDesktop { remove }) => {
            let done = match remove {
                true => desktop::remove(),
                false => desktop::install().map(Vec::from),
            };
            match done {
                Ok(files) => {
                    for file in files {
                        println!("{}", file.display());
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("error: {error}");
                    ExitCode::from(2)
                }
            }
        }
        Some(Command::Update(args)) => match update::run(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::from(2)
            }
        },
        Some(Command::Serve { detached }) => {
            #[cfg(unix)]
            if detached {
                detente_core::shell_env::leave_terminal();
            }
            #[cfg(not(unix))]
            let _ = detached;
            serve()
        }
        #[cfg(unix)]
        Some(Command::ShellEnv) => {
            match detente_core::shell_env::write(&mut std::io::stdout().lock()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::from(2),
            }
        }
        Some(Command::Completions { shell }) => {
            let mut cli = <Cli as clap::CommandFactory>::command();
            clap_complete::generate(shell, &mut cli, "detente", &mut std::io::stdout());
            ExitCode::SUCCESS
        }
        Some(Command::Man { dir }) => {
            let cli = <Cli as clap::CommandFactory>::command();
            let written = match dir {
                Some(dir) => {
                    std::fs::create_dir_all(&dir).and_then(|()| clap_mangen::generate_to(cli, &dir))
                }
                None => clap_mangen::Man::new(cli).render(&mut std::io::stdout()),
            };
            match written {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("error: {error}");
                    ExitCode::from(2)
                }
            }
        }
        None => open_gui(cli.path),
    }
}

/// Says who `host` knows its `token` as (ARCH-3); 1 when it refuses it. Not reaching it says
/// nothing about the token, so it is not a failure.
fn confirm(host: &str, token: &str) -> ExitCode {
    use detente_core::github::{self, Unconfirmed};

    let name = match host.eq_ignore_ascii_case(github::GITHUB) {
        true => "GitHub",
        false => host,
    };
    match github::viewer_login(host, token) {
        Ok(login) => {
            println!("{name} accepts it, as {login}");
            ExitCode::SUCCESS
        }
        Err(Unconfirmed::Refused(why)) => {
            eprintln!("{why}");
            ExitCode::from(1)
        }
        Err(Unconfirmed::Unasked(why)) => {
            println!("could not check it with {name}: {why}");
            ExitCode::SUCCESS
        }
    }
}

fn auth(action: Auth) -> ExitCode {
    use detente_core::github;
    use detente_core::settings::{Settings, TokenSource};

    let settings = match detente_core::settings::path() {
        Some(path) => match Settings::load(&path) {
            Ok(settings) => settings,
            Err(error) => {
                eprintln!("error: {}: {error}", path.display());
                return ExitCode::from(2);
            }
        },
        None => Settings::default(),
    };
    let source = |source: TokenSource, host: &str| match source {
        TokenSource::Auto => "auto".to_owned(),
        TokenSource::Gh => "`gh auth token`".to_owned(),
        TokenSource::Env => github::token_setting(&settings.github, host)
            .ok()
            .and_then(|(_, name)| name)
            .unwrap_or("token_env")
            .to_owned(),
        TokenSource::Keychain => "the keychain".to_owned(),
    };
    // The host, where a command says which token; nothing for github.com's.
    let of = |host: &str| match host.eq_ignore_ascii_case(github::GITHUB) {
        true => String::new(),
        false => format!(" for {host}"),
    };
    // A note when the settings read another source than the keychain.
    let unused = |host: &str| match github::token_setting(&settings.github, host) {
        Ok((TokenSource::Keychain | TokenSource::Auto, _)) => String::new(),
        Ok((other, _)) => format!(
            "\nnote that the settings read the token from {}; set `token = \"keychain\"` to use \
             this one",
            source(other, host)
        ),
        Err(why) => format!("\nnote that {why}"),
    };
    let result = match action {
        Auth::Login { host, client_id } => login(&host, client_id).map(|(login, installed)| {
            let mut said = format!(
                "signed in{} as {login} through the GitHub App; its token is in the keychain and \
                 renews itself",
                of(&host)
            );
            if !installed {
                said.push_str(
                    "\nnote that the GitHub App is not installed on any repository yet: install \
                     it on the ones to review, else private ones cannot be read and none written",
                );
            }
            said + &unused(&host)
        }),
        Auth::SetToken { host } => read_token().and_then(|token| {
            if token.trim().is_empty() {
                return Err("no token given".into());
            }
            github::store_token(&host, &token)?;
            let said = format!("stored the GitHub token{} in the keychain", of(&host));
            Ok(said + &unused(&host))
        }),
        Auth::ClearToken { host } => {
            // Said before it is gone: a GitHub App's sign in stays authorized on GitHub.
            let app = matches!(
                github::kept_token(&host),
                Ok(Some(github::Kept::App { .. }))
            );
            github::delete_token(&host).map(|deleted| match (deleted, app) {
                (true, true) => format!(
                    "removed the GitHub App's token{} from the keychain; the app stays \
                     authorized on GitHub until it is revoked there (Settings, Applications, \
                     Authorized GitHub Apps)",
                    of(&host)
                ),
                (true, false) => {
                    format!("removed the GitHub token{} from the keychain", of(&host))
                }
                (false, _) => format!("no GitHub token{} was stored in the keychain", of(&host)),
            })
        }
        Auth::Status { offline, host } => {
            let found = github::find_token(
                &settings.github,
                &host,
                github::from_gh,
                github::env,
                github::keychain_token,
            );
            return match found {
                Ok((token, from)) => {
                    println!(
                        "the GitHub token{} comes from {}",
                        of(&host),
                        source(from, &host)
                    );
                    if from == TokenSource::Keychain {
                        say_kept(&host, &token, offline);
                    }
                    // Each token is checked with its own host only.
                    if offline {
                        ExitCode::SUCCESS
                    } else {
                        confirm(&host, &token)
                    }
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::from(1)
                }
            };
        }
    };
    match result {
        Ok(said) => {
            println!("{said}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(unix)]
fn socket() -> ExitCode {
    match detente_core::ipc::socket_path() {
        Ok(path) => {
            println!("{}", path.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(not(unix))]
fn socket() -> ExitCode {
    eprintln!("error: the app has no socket on this platform");
    ExitCode::from(2)
}

fn link(urls: &[String], to: Option<LinksTo>) -> ExitCode {
    use detente_core::settings::{self, Settings};
    let mut settings = match settings::path().map(|path| (Settings::load(&path), path)) {
        None => Settings::default(),
        Some((Ok(settings), _)) => settings,
        Some((Err(e), path)) => {
            eprintln!("error: {}: {e}", path.display());
            return ExitCode::from(2);
        }
    };
    if let Some(to) = to {
        settings.agent.links = match to {
            LinksTo::Github => settings::LinksTo::GitHub,
            LinksTo::Web => settings::LinksTo::Web,
            LinksTo::Desktop => settings::LinksTo::Desktop,
        };
    }
    for url in urls {
        println!("{}", detente_core::links::given(url, &settings));
    }
    ExitCode::SUCCESS
}

fn config(action: Config) -> ExitCode {
    let Some(path) = detente_core::settings::path() else {
        eprintln!("error: no settings directory: set HOME, XDG_CONFIG_HOME, or DETENTE_CONFIG");
        return ExitCode::from(2);
    };
    match action {
        Config::Path => {
            println!("{}", path.display());
            ExitCode::SUCCESS
        }
        Config::Socket => socket(),
        Config::Check => match detente_core::settings::Settings::load(&path) {
            Ok(_) if path.exists() => {
                println!("{}: ok", path.display());
                ExitCode::SUCCESS
            }
            Ok(_) => {
                println!("no settings file at {}: the defaults", path.display());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {}: {e}", path.display());
                ExitCode::from(1)
            }
        },
        Config::Keys => {
            #[cfg(feature = "gui")]
            print!("{}", detente_gui::keys::text());
            #[cfg(not(feature = "gui"))]
            eprintln!("this build has no GUI, so no default key bindings");
            if path.exists() {
                match detente_core::settings::Settings::load(&path) {
                    Ok(settings) => {
                        for (context, keys) in &settings.keys {
                            for (keystrokes, action) in keys {
                                println!("{context}  {keystrokes}  {action}  (settings)");
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("error: {}: {e}", path.display());
                        return ExitCode::from(2);
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Config::Show => match std::fs::read_to_string(&path) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!(
                    "no settings file at {}, so the defaults: `detente config edit` writes one",
                    path.display()
                );
                ExitCode::from(1)
            }
            Err(e) => {
                eprintln!("error: {}: {e}", path.display());
                ExitCode::from(2)
            }
        },
        Config::Edit => {
            let var = |name| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
            let editor = var("VISUAL")
                .or_else(|| var("EDITOR"))
                .unwrap_or("vi".into());
            // The variable may carry arguments, as in `code --wait`, and quotes around a path.
            let mut words = shlex::split(&editor).unwrap_or_default().into_iter();
            let Some(program) = words.next() else {
                eprintln!("error: could not read the editor's command: {editor}");
                return ExitCode::from(2);
            };
            // A new file starts as the sample; one already there is left alone.
            if let Err(e) = detente_core::settings::start_file(&path) {
                eprintln!("error: {}: {e}", path.display());
                return ExitCode::from(2);
            }
            match std::process::Command::new(&program)
                .args(words)
                .arg(&path)
                .status()
            {
                Ok(status) if status.success() => ExitCode::SUCCESS,
                Ok(status) => ExitCode::from(status.code().map_or(2, |c| c.clamp(1, 255) as u8)),
                Err(e) => {
                    eprintln!("error: could not run {program}: {e}");
                    ExitCode::from(2)
                }
            }
        }
    }
}

/// Signs in to `host` through a GitHub App with the device flow and keeps its token: the login
/// it is of, and whether the app is installed anywhere (true when that is not known).
fn login(host: &str, client_id: Option<String>) -> Result<(String, bool), String> {
    use detente_core::{github, github_app};
    use std::time::{Duration, Instant};

    let client_id = match client_id {
        Some(id) => id,
        None if host.eq_ignore_ascii_case(github::GITHUB) => github_app::CLIENT_ID.to_owned(),
        None => {
            return Err(format!(
                "{host} needs --client-id: the client id of a GitHub App there that allows the \
                 device flow"
            ));
        }
    };
    // detente's own app, when no other is named: it can be installed from here.
    let slug = (client_id == github_app::CLIENT_ID).then_some(github_app::SLUG);
    github::keychain_ready(host)?;
    let code = github_app::start(host, &client_id)?;
    let copied = match copy_to_clipboard(&code.user_code) {
        true => " (copied to the clipboard)",
        false => "",
    };
    eprintln!(
        "open {} and enter the code {}{copied}",
        code.uri, code.user_code
    );
    open_browser(&code.uri);
    eprintln!("waiting for GitHub...");
    let until = Instant::now() + code.expires_in;
    let token = github_app::wait(
        code.interval,
        || github_app::poll(host, &client_id, &code, github_app::now()),
        std::thread::sleep,
        || Instant::now() >= until,
    )?;
    // Said, as the token it takes the place of may be one the user typed in.
    if matches!(github::kept_token(host), Ok(Some(github::Kept::Personal))) {
        eprintln!("the personal access token stored in the keychain is replaced");
    }
    let login = github::viewer_login(host, &token.token).map_err(|why| match why {
        github::Unconfirmed::Refused(said) | github::Unconfirmed::Unasked(said) => said,
    })?;
    github::store_token(host, &token.to_stored())
        .map_err(|e| format!("signed in as {login}, but the token was not kept: {e}"))?;
    let installed = |token: &str| github::installations(host, token).map_or(true, |i| i.count > 0);
    if installed(&token.token) {
        return Ok((login, true));
    }
    let Some(slug) = slug else {
        return Ok((login, false));
    };
    // Without an installation, private repositories cannot be read and nothing written.
    let install = github_app::install_url(host, slug);
    eprintln!("signed in as {login}; now install the GitHub App on the repositories to review:");
    eprintln!("{install}");
    open_browser(&install);
    eprintln!("waiting for it to be installed (ctrl-c to do it later)...");
    let until = Instant::now() + Duration::from_secs(15 * 60);
    while Instant::now() < until {
        std::thread::sleep(Duration::from_secs(5));
        if installed(&token.token) {
            return Ok((login, true));
        }
    }
    Ok((login, false))
}

/// Says what the keychain's token is: a personal one, or a GitHub App's with when it is next
/// renewed, and unless `offline`, whether the app is installed anywhere.
fn say_kept(host: &str, token: &str, offline: bool) {
    use detente_core::{github, github_app};

    match github::kept_token(host) {
        Ok(Some(github::Kept::Personal)) => println!("it is a personal access token"),
        Ok(Some(github::Kept::App { expires })) => {
            let renewed = match expires.map(|at| at - github_app::now()) {
                Some(left) if left > 0 => {
                    format!(", renewed in {} minutes", left.div_euclid(60) + 1)
                }
                Some(_) => ", renewed when next used".to_owned(),
                None => String::new(),
            };
            println!("it is the GitHub App's{renewed}");
            if offline {
                return;
            }
            match github::installations(host, token) {
                Ok(installed) if installed.count == 0 => println!(
                    "the GitHub App is not installed on any repository: install it at {}, or use \
                     another token (see {})",
                    github_app::install_url(host, github_app::SLUG),
                    github::OTHER_TOKENS
                ),
                Ok(installed) => {
                    let s = if installed.count == 1 { "" } else { "s" };
                    println!(
                        "the GitHub App is installed for {} account{s}",
                        installed.count
                    );
                    for lacking in installed.lacking {
                        println!("{}: accept them at {}", lacking.said(), lacking.url);
                    }
                }
                Err(_) => {}
            }
        }
        _ => {}
    }
}

/// Puts `text` on the clipboard with the system's own command, when it has one. Whether it did.
fn copy_to_clipboard(text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};

    #[cfg(target_os = "macos")]
    let commands: [&[&str]; 1] = [&["pbcopy"]];
    #[cfg(not(target_os = "macos"))]
    let commands: [&[&str]; 3] = [
        &["wl-copy"],
        &["xclip", "-selection", "clipboard"],
        &["xsel", "--clipboard", "--input"],
    ];
    commands.iter().any(|command| {
        let child = Command::new(command[0])
            .args(&command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else {
            return false;
        };
        let written =
            (child.stdin.take()).is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
        // One that cannot reach a display fails at once. Some keep running to serve the
        // selection: not waited for.
        for _ in 0..20 {
            match child.try_wait() {
                Ok(Some(status)) => return written && status.success(),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(_) => return false,
            }
        }
        std::thread::spawn(move || child.wait());
        written
    })
}

/// Opens `url` in the default browser, when one can be.
fn open_browser(url: &str) {
    use std::process::{Command, Stdio};

    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("cmd");
        command.args(["/c", "start", ""]);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    let opened = (command.arg(url).stdin(Stdio::null()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    // Reaped when it ends, so it is no zombie meanwhile.
    if let Ok(mut child) = opened {
        std::thread::spawn(move || child.wait());
    }
}

/// A token from a hidden prompt when standard input is a terminal, else its first line.
fn read_token() -> Result<String, String> {
    use std::io::IsTerminal;

    if std::io::stdin().is_terminal() {
        rpassword::prompt_password("GitHub token: ").map_err(|e| e.to_string())
    } else {
        let mut line = String::new();
        std::io::stdin()
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        Ok(line)
    }
}

/// `error`, of opening `arg`, with `arg` before it unless it starts with the file's own path.
#[cfg(unix)]
fn naming(arg: &str, error: &str) -> String {
    let (path, _) = detente_core::command::parse_location(arg);
    let named = error
        .split_once(": ")
        .map(|(of, _)| std::path::Path::new(of));
    match path.file_name().is_some() && named.and_then(|of| of.file_name()) == path.file_name() {
        true => error.to_owned(),
        false => format!("{arg}: {error}"),
    }
}

#[cfg(unix)]
fn open(paths: &[String], rev: Option<String>, mut target: Target) -> ExitCode {
    use detente_core::command::{self, Outcome};
    use detente_core::links;

    let cwd = std::env::current_dir().unwrap_or_default();
    let mut client = match connect() {
        Ok(client) => client,
        Err(error) => {
            eprintln!("error: could not reach the detente app: {error}");
            return ExitCode::from(2);
        }
    };
    let mut failed = false;
    for arg in paths {
        let open = match links::is_url(arg) {
            true if links::parse(arg).is_none() => Err(format!("detente does not show {arg}")),
            true => Ok(command::Command::Follow {
                repo: cwd.clone(),
                link: arg.clone(),
            }),
            false if rev.is_none() && cwd.join(command::parse_location(arg).0).is_dir() => {
                Err(format!("{arg}: a folder; `detente {arg}` opens it"))
            }
            false => command::open_command(&cwd, arg, rev.clone(), None),
        };
        let open = match open {
            Ok(open) => open,
            Err(error) => {
                eprintln!("error: {error}");
                failed = true;
                continue;
            }
        };
        match client.call(target, open) {
            Ok(Ok(Outcome::Opened {
                window,
                view,
                highlight,
                ..
            })) => {
                match highlight {
                    Some(id) => println!("{arg}: window {window}, view {view}, highlight {id}"),
                    None => println!("{arg}: window {window}, view {view}"),
                }
                target = Target::Window(window);
            }
            Ok(Ok(other)) => {
                eprintln!("error: {arg}: unexpected reply {other:?}");
                failed = true;
            }
            Ok(Err(error)) => {
                eprintln!("error: {}", naming(arg, &error));
                failed = true;
            }
            Err(error) => {
                eprintln!("error: lost the detente app: {error}");
                return ExitCode::from(2);
            }
        }
    }
    if failed {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

/// `A..B` or `A...B` split into its sides, an empty one being `HEAD`, and whether it is from
/// their merge base.
#[cfg(unix)]
fn range(text: &str) -> Option<(&str, &str, bool)> {
    let (a, b, merged) = match text.split_once("...") {
        Some((a, b)) => (a, b, true),
        None => {
            let (a, b) = text.split_once("..")?;
            (a, b, false)
        }
    };
    let side = |s| if str::is_empty(s) { "HEAD" } else { s };
    Some((side(a), side(b), merged))
}

/// The revisions `detente diff`'s arguments name: a BASE that is a range, rather than a
/// revision, gives both.
#[cfg(unix)]
fn revisions(
    cwd: &std::path::Path,
    base: Option<String>,
    rev: Option<String>,
) -> Result<(Option<String>, Option<String>), String> {
    use detente_core::git::Repo;

    let Some((a, b, merged)) = base.as_deref().and_then(range) else {
        return Ok((base, rev));
    };
    // Outside a repository, or for a name git has, the argument is left as it is.
    let Ok(repo) = Repo::discover(cwd) else {
        return Ok((base, rev));
    };
    if base.as_deref().is_some_and(|text| repo.has_commit(text)) {
        return Ok((base, rev));
    }
    if rev.is_some() {
        return Err("give either A..B or two revisions".into());
    }
    // The app finds where B left A, and follows it.
    let from = match merged {
        true => format!("{a}..."),
        false => a.to_owned(),
    };
    Ok((Some(from), Some(b.to_owned())))
}

#[cfg(unix)]
fn diff(
    base: Option<String>,
    rev: Option<String>,
    path: Option<PathBuf>,
    target: Target,
) -> ExitCode {
    use detente_core::command::{Command as Cmd, Outcome};

    let cwd = std::env::current_dir().unwrap_or_default();
    let (base, rev) = match revisions(&cwd, base, rev) {
        Ok(revisions) => revisions,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(2);
        }
    };
    let diff = Cmd::OpenDiff {
        repo: cwd.clone(),
        path: path.map(|path| cwd.join(path)),
        base,
        rev,
        pane: None,
        lines: None,
    };
    match connect().and_then(|mut client| client.call(target, diff)) {
        Ok(Ok(Outcome::Opened { window, view, .. })) => {
            println!("window {window}, view {view}");
            ExitCode::SUCCESS
        }
        Ok(Ok(other)) => {
            eprintln!("error: unexpected reply {other:?}");
            ExitCode::from(2)
        }
        Ok(Err(error)) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
        Err(error) => {
            eprintln!("error: could not reach the detente app: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(not(unix))]
fn diff(
    _base: Option<String>,
    _rev: Option<String>,
    _path: Option<PathBuf>,
    _target: Target,
) -> ExitCode {
    eprintln!("error: `detente diff` needs a Unix socket, which this platform lacks");
    ExitCode::from(2)
}

#[cfg(unix)]
fn review(arg: &str, target: Target) -> ExitCode {
    use detente_core::command::{self, Outcome};
    use detente_core::github;

    let cwd = std::env::current_dir().unwrap_or_default();
    if github::parse_pull(arg).is_none() {
        eprintln!(
            "error: {arg}: not a pull request (N, #N, OWNER/NAME#N, HOST/OWNER/NAME#N, or a URL)"
        );
        return ExitCode::from(2);
    }
    let loaded = say::while_reading(&format!("pull request {arg}"), || {
        let host = github::pull_host(&cwd, arg)?;
        github::load(&cwd, arg, &mut github::Connection::new().client(&host)?)
    });
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("error: {arg}: {error}");
            return ExitCode::from(2);
        }
    };
    if let Some(recent) = detente_core::recent::path() {
        // Best effort: the pull request still opens when the file cannot be written.
        let _ = detente_core::recent::record(&recent, &loaded.pull);
    }
    let name = format!("#{} {}", loaded.pull.number, loaded.pull.title);
    let root = loaded.repo.root().to_path_buf();
    let open = command::Command::OpenPr {
        repo: root.clone(),
        pull: Box::new(loaded.pull),
        base: loaded.base,
        pane: None,
    };
    let result = connect().and_then(|mut client| client.call(target, open));
    match result {
        Ok(Ok(Outcome::Opened { window, view, .. })) => {
            println!("{name}: window {window}, view {view}");
            // One to a comment goes on to it.
            let comment = detente_core::links::parse(arg);
            if comment.is_some_and(|link| link.comment().is_some()) {
                let to = command::Command::Follow {
                    repo: root,
                    link: arg.to_owned(),
                };
                let went = connect()
                    .and_then(|mut client| client.call(Target::Window(window), to))
                    .map_err(|error| error.to_string())
                    .and_then(|went| went.map_err(|error| error.to_string()));
                if let Err(error) = went {
                    eprintln!("note: could not go to the comment: {error}");
                }
            }
            ExitCode::SUCCESS
        }
        Ok(Ok(other)) => {
            eprintln!("error: {arg}: unexpected reply {other:?}");
            ExitCode::from(2)
        }
        Ok(Err(error)) => {
            eprintln!("error: {arg}: {error}");
            ExitCode::from(2)
        }
        Err(error) => {
            eprintln!("error: could not reach the detente app: {error}");
            ExitCode::from(2)
        }
    }
}

/// Prints the open pull requests of the current repository that ask for the user's review, and
/// the user's own (REVIEW-1).
fn list_pulls() -> ExitCode {
    use detente_core::github;

    let cwd = std::env::current_dir().unwrap_or_default();
    let listed = say::while_reading("the pull requests", || {
        let mut client = github::Connection::new().client(&github::repo_host(&cwd)?)?;
        let (repository, mut lists) = github::list(&cwd, &mut client)?;
        if let Some(recent) = detente_core::recent::path() {
            let recent = detente_core::recent::of(&recent, &repository);
            lists.recent = client.viewed(&repository, recent);
        }
        Ok::<_, String>((repository, lists))
    });
    match listed {
        Ok((repository, lists)) => {
            println!("{repository}\n");
            print!("{}", lists.text());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

fn list_issues(query: &str, open: detente_core::github::Open) -> ExitCode {
    use detente_core::github::{self, Kind, Page};

    let cwd = std::env::current_dir().unwrap_or_default();
    let listed = say::while_reading("the issues", || {
        let mut client = github::Connection::new().client(&github::repo_host(&cwd)?)?;
        let page = Page::first(100);
        github::search(&cwd, Kind::Issues, open, query, page, &mut client)
    });
    match listed {
        Ok(found) => {
            for item in &found.items {
                println!("{}", item.line());
            }
            if found.items.is_empty() {
                println!("no issues");
            } else if found.total > found.items.len() as u64 {
                println!("({}; narrow the query for the rest)", found.count());
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(unix)]
fn send(json: &str, target: Target, session: Option<String>) -> ExitCode {
    let command: detente_core::command::Command = match serde_json::from_str(json) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("error: not a command: {error}");
            return ExitCode::from(2);
        }
    };
    let connected = connect().map(|client| match session {
        Some(label) => client.with_session(label),
        None => client,
    });
    match connected.and_then(|mut client| client.call(target, command)) {
        Ok(Ok(outcome)) => match serde_json::to_string(&outcome) {
            Ok(json) => {
                println!("{json}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::from(2)
            }
        },
        Ok(Err(error)) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
        Err(error) => {
            eprintln!("error: could not reach the detente app: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(not(unix))]
fn send(_json: &str, _target: Target, _session: Option<String>) -> ExitCode {
    eprintln!("error: `detente send` needs a Unix socket, which this platform lacks");
    ExitCode::from(2)
}

#[cfg(not(unix))]
fn review(_arg: &str, _target: Target) -> ExitCode {
    eprintln!("error: `detente review` needs a Unix socket, which this platform lacks");
    ExitCode::from(2)
}

/// Clones `repository` (REVIEW-11) and prints the folder.
fn clone(repository: &str, folder: Option<PathBuf>, open: bool) -> ExitCode {
    use detente_core::{clones, recent};

    let cloned = clones::parse_repository(repository)
        .ok_or("not a repository (OWNER/NAME or a URL)".to_owned())
        .and_then(|named| {
            let clones = clones::configured()?;
            let to = match folder {
                Some(folder) => std::path::absolute(folder).map_err(|e| e.to_string())?,
                None => clones.folder_of(&named)?,
            };
            if !to.exists() {
                eprintln!("Cloning {named}...");
            }
            clones.clone_to(&named, &to)
        });
    let repo = match cloned {
        Ok(repo) => repo,
        Err(error) => {
            eprintln!("error: {repository}: {error}");
            return ExitCode::from(2);
        }
    };
    if let Some(folders) = recent::folders_path() {
        // Best effort: a pull request of it is then found from anywhere.
        let _ = recent::record_folder(&folders, repo.root());
    }
    println!("{}", repo.root().display());
    match open {
        true => open_gui(Some(repo.root().to_path_buf())),
        false => ExitCode::SUCCESS,
    }
}

#[cfg(unix)]
fn mcp() -> ExitCode {
    use detente_core::command::{Command as Cmd, Outcome, Target};
    use detente_core::ipc::Reconnecting;
    use detente_core::mcp::Server;

    // An app that starts agents gives them its own short environment. What the startup files set
    // may also say where the app's socket is.
    if let Err(error) = detente_core::shell_env::take() {
        eprintln!("warning: {error}");
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    // Started for a named session (AGENT-11), it uses the window that holds, and gives it back.
    let name = session_variable();
    let named = name.is_some();
    let name = name.unwrap_or_else(|| session_label(&cwd));
    let joined = |client: detente_core::ipc::Client| match named {
        true => client.with_named_session(name.clone()),
        false => client,
    };
    // Reconnecting restarts the app if it exited.
    let mut client = Reconnecting::new(|| connect().map(joined));
    // A watched selection is read from a running app only: one the user quit stays closed.
    let mut watching = Reconnecting::new(|| reach().map(joined));
    let mut asking = Reconnecting::new(|| reach().map(joined));
    let mut ask = |command| asking.call(&name, Target::Focused, command);
    let find = || Cmd::SessionWindow { name: name.clone() };
    let window = match named.then(|| ask(find())) {
        Some(Ok(Ok(Outcome::Session { window }))) => window,
        _ => None,
    };
    let mut server = Server::new(cwd, |target, command| client.call(&name, target, command))
        .with_window(window)
        .with_watch(|target, command| watching.call(&name, target, command))
        .with_recent(detente_core::recent::path())
        // Pending results name this program, which may not be on the agent's `PATH`.
        .with_exe(detente_core::update::program);
    if !named {
        server = server.resuming();
    }
    let input = std::io::BufReader::new(std::io::stdin());
    let ran = server.run(input, std::io::stdout().lock());
    drop(server);
    if named {
        // Marks the window disconnected; with no app running there is none.
        let _ = ask(Cmd::EndSession { name: name.clone() });
    }
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

/// The tools `detente agent` calls: those of `detente mcp` but `set_label`, since a named
/// session's label is its name.
fn agent_tools() -> Vec<serde_json::Value> {
    let tools = detente_core::mcp::tools();
    let tools = tools.as_array().cloned().unwrap_or_default();
    tools
        .into_iter()
        .filter(|tool| tool["name"] != "set_label")
        .collect()
}

/// What `detente agent end` does.
const END: &str = "Mark the session's window disconnected, until the session's next call.";

/// Lists `detente agent`'s tools with the first sentence of each description, or with `tool`,
/// prints that one's description and arguments.
fn describe_tools(tool: Option<&str>) -> ExitCode {
    let tools = agent_tools();
    let Some(name) = tool else {
        for tool in &tools {
            let name = tool["name"].as_str().unwrap_or_default();
            let description = tool["description"].as_str().unwrap_or_default();
            println!("{name:<20} {}", first_sentence(description));
        }
        println!("{:<20} {END}", "end");
        return ExitCode::SUCCESS;
    };
    if name == "end" {
        println!("{END}\n\nArguments: none.");
        return ExitCode::SUCCESS;
    }
    match tools.iter().find(|t| t["name"] == name) {
        Some(tool) => {
            println!("{}\n", tool["description"].as_str().unwrap_or_default());
            let schema = serde_json::to_string_pretty(&tool["inputSchema"]).unwrap_or_default();
            println!("Arguments (JSON schema):\n{schema}");
            ExitCode::SUCCESS
        }
        None => {
            eprintln!("error: no tool {name}; `detente agent tools` lists them");
            ExitCode::from(2)
        }
    }
}

/// The first sentence of `text`: up to the first period before a space (not that of an
/// abbreviation such as "e.g."), or all of it.
fn first_sentence(text: &str) -> &str {
    let mut from = 0;
    while let Some(at) = text[from..].find(". ").map(|at| from + at) {
        let before = &text[..at];
        if !(before.ends_with("e.g") || before.ends_with("i.e")) {
            return &text[..=at];
        }
        from = at + 2;
    }
    text
}

/// Runs `detente agent TOOL [ARGS]` (CLI-12) as named session `session` (AGENT-10).
#[cfg(unix)]
fn agent(tool: &str, args: Option<&str>, session: Option<String>) -> ExitCode {
    use detente_core::command::{Command as Cmd, Outcome};
    use detente_core::mcp::Server;
    use serde_json::Value;
    use std::io::Read;

    if tool == "tools" {
        return describe_tools(args);
    }
    if tool == "set_label" {
        eprintln!("error: a named session's label is its name; pass --session NAME instead");
        return ExitCode::from(2);
    }
    if tool != "end" && !agent_tools().iter().any(|t| t["name"] == tool) {
        eprintln!("error: no tool {tool}; `detente agent tools` lists them");
        return ExitCode::from(2);
    }
    let text = match args {
        None => "{}".to_string(),
        Some("-") => {
            let mut text = String::new();
            if let Err(error) = std::io::stdin().read_to_string(&mut text) {
                eprintln!("error: could not read the arguments: {error}");
                return ExitCode::from(2);
            }
            text
        }
        Some(text) => text.to_string(),
    };
    let args = match serde_json::from_str::<Value>(&text) {
        Ok(args) if args.is_object() => args,
        Ok(_) => {
            eprintln!(
                "error: the arguments must be a JSON object, e.g. '{{\"path\":\"src/lib.rs\"}}'"
            );
            return ExitCode::from(2);
        }
        Err(error) => {
            eprintln!("error: the arguments are not JSON: {error}");
            return ExitCode::from(2);
        }
    };
    let cwd = std::env::current_dir().unwrap_or_default();
    let name = session
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .or_else(session_variable)
        .unwrap_or_else(|| session_label(&cwd));
    // Connects on the first command, starting the app when it is not running.
    let mut client = None;
    let mut call = |target, command| {
        let client = match &mut client {
            Some(client) => client,
            None => client.insert(connect()?.with_named_session(name.clone())),
        };
        client.call(target, command)
    };
    let reached = |result: std::io::Result<Result<Outcome, String>>| {
        result.unwrap_or_else(|error| Err(format!("could not reach the detente app: {error}")))
    };
    if tool == "end" {
        // Nothing to end when no app is running, so this does not start one.
        let path = match detente_core::ipc::socket_path() {
            Ok(path) => path,
            Err(error) => return print_result(Err(error.to_string())),
        };
        match detente_core::ipc::Client::connect(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                return print_result(Err(blocked(&path, error).to_string()));
            }
            Err(_) => return print_result(Ok(serde_json::json!({ "outcome": "session" }))),
        }
        let ended = reached(call(
            Target::Focused,
            Cmd::EndSession { name: name.clone() },
        ));
        return print_result(
            ended.and_then(|outcome| {
                serde_json::to_value(outcome).map_err(|error| error.to_string())
            }),
        );
    }
    let window = if reads_only(tool) {
        None
    } else {
        match reached(call(
            Target::Focused,
            Cmd::SessionWindow { name: name.clone() },
        )) {
            Ok(Outcome::Session { window }) => window,
            Ok(other) => return print_result(Err(format!("unexpected answer {other:?}"))),
            Err(error) => return print_result(Err(error)),
        }
    };
    let mut server = Server::new(cwd.clone(), call)
        .with_window(window)
        .with_recent(detente_core::recent::path())
        // Pending results name this program, which may not be on the agent's `PATH`.
        .with_exe(detente_core::update::program);
    let result = server.call(tool, &args);
    print_result(
        result.map_err(|error| match error.contains("the session has no window") {
            true => format!("{error}{}", sessions_in(cwd)),
            false => error,
        }),
    )
}

/// What to add to the refusal of a tool for a session without a window: the sessions that have one
/// where the agent works in `dir`, of which it may have lost the name.
#[cfg(unix)]
fn sessions_in(dir: std::path::PathBuf) -> String {
    use detente_core::command::{Command as Cmd, Outcome};

    let read = reach().and_then(|mut app| app.call(Target::Focused, Cmd::SessionsIn { dir }));
    match read {
        Ok(Ok(Outcome::Sessions { names })) if !names.is_empty() => format!(
            ". Sessions with a window here: {}. If one is yours, pass its name with --session",
            names.join(", ")
        ),
        _ => String::new(),
    }
}

/// Whether `tool` reads GitHub only, so `detente agent` does not start the app for it.
fn reads_only(tool: &str) -> bool {
    matches!(
        tool,
        "list_pull_requests"
            | "list_issues"
            | "get_issue"
            | "get_checks"
            | "get_check_log"
            | "get_pull_request"
    )
}

/// Prints a tool's result as JSON and exits 0, or its error and exits 1.
#[cfg(unix)]
fn print_result(result: Result<serde_json::Value, String>) -> ExitCode {
    match result {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(1)
        }
    }
}

#[cfg(not(unix))]
fn agent(tool: &str, args: Option<&str>, _session: Option<String>) -> ExitCode {
    if tool == "tools" {
        return describe_tools(args);
    }
    eprintln!("error: `detente agent` needs a Unix socket, which this platform lacks");
    ExitCode::from(2)
}

/// The session named by `DETENTE_SESSION`, if one is.
#[cfg(unix)]
fn session_variable() -> Option<String> {
    let name = std::env::var(detente_core::terminal::SESSION_ENV).ok()?;
    Some(name.trim().to_owned()).filter(|name| !name.is_empty())
}

/// An agent session's label (AGENT-1): the name of the repository containing `dir`, else of
/// `dir`.
#[cfg(unix)]
fn session_label(dir: &std::path::Path) -> String {
    let root = detente_core::git::Repo::discover(dir)
        .map(|repo| repo.root().to_path_buf())
        .unwrap_or_else(|_| dir.to_path_buf());
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "agent".into())
}

#[cfg(not(unix))]
fn mcp() -> ExitCode {
    eprintln!("error: `detente mcp` needs a Unix socket, which this platform lacks");
    ExitCode::from(2)
}

#[cfg(not(unix))]
fn open(_paths: &[String], _rev: Option<String>, _target: Target) -> ExitCode {
    eprintln!("error: `detente open` needs a Unix socket, which this platform lacks");
    ExitCode::from(2)
}

/// Connects to the app, starting it with `detente serve` when nothing answers.
#[cfg(unix)]
fn connect() -> std::io::Result<detente_core::ipc::Client> {
    use detente_core::ipc;
    use std::time::Duration;

    let path = ipc::socket_path()?;
    match reach() {
        Ok(client) => return Ok(client),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return Err(error),
        Err(_) => {}
    }
    let log = path.with_file_name("serve.log");
    let mut app = start_app(&log)?;
    let client = await_app(&path, &mut app, &log, Duration::from_secs(10))?;
    // Waited for once it quits, by an agent's session that may run for days: it would be kept
    // as a process that ended.
    std::thread::spawn(move || app.wait());
    Ok(client)
}

/// Connects to the app at socket `path` that `app` is starting, its errors written to `log`:
/// when it exits first, the error is what it wrote, and after `wait`, that it did not start.
#[cfg(unix)]
fn await_app(
    path: &std::path::Path,
    app: &mut std::process::Child,
    log: &std::path::Path,
    wait: std::time::Duration,
) -> std::io::Result<detente_core::ipc::Client> {
    await_app_with(app, log, wait, &mut || {
        detente_core::ipc::Client::connect(path)
    })
}

/// [`await_app`], connecting with `connect`.
#[cfg(unix)]
fn await_app_with(
    app: &mut std::process::Child,
    log: &std::path::Path,
    wait: std::time::Duration,
    connect: &mut dyn FnMut() -> std::io::Result<detente_core::ipc::Client>,
) -> std::io::Result<detente_core::ipc::Client> {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + wait;
    loop {
        let error = match connect() {
            Ok(client) => return Ok(client),
            Err(error) => error,
        };
        if let Ok(Some(status)) = app.try_wait() {
            // Done at once without an error: another app took the socket meanwhile, e.g. one
            // a command started at the same time.
            if status.success()
                && let Ok(client) = connect()
            {
                return Ok(client);
            }
            let wrote = std::fs::read_to_string(log).unwrap_or_default();
            let wrote = wrote.trim();
            return Err(std::io::Error::other(match wrote.is_empty() {
                true => format!("`detente serve` {status}"),
                false => format!("`detente serve` {status}: {wrote}"),
            }));
        }
        if Instant::now() >= deadline {
            return Err(std::io::Error::new(
                error.kind(),
                format!(
                    "the app did not start within {}s ({error}); see {}",
                    wait.as_secs(),
                    log.display()
                ),
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Connects to the running app, without starting one.
#[cfg(unix)]
fn reach() -> std::io::Result<detente_core::ipc::Client> {
    let path = detente_core::ipc::socket_path()?;
    detente_core::ipc::Client::connect(&path).map_err(|error| match error.kind() {
        std::io::ErrorKind::PermissionDenied => blocked(&path, error),
        _ => error,
    })
}

/// The error for a socket this process may not connect to, as in a sandbox that blocks Unix
/// sockets.
#[cfg(unix)]
fn blocked(path: &std::path::Path, error: std::io::Error) -> std::io::Error {
    std::io::Error::new(
        error.kind(),
        format!(
            "not allowed to connect to the app's socket {} ({error}). In a sandbox, allow \
             it: in Claude Code, `sandbox.network.allowUnixSockets` with this path (macOS) or \
             `sandbox.network.allowAllUnixSockets` (Linux). The setting `socket` fixes the \
             path; see https://jaemk.github.io/detente/guide/agents.html#in-a-sandbox",
            path.display()
        ),
    )
}

/// Starts the app with `detente serve`, its errors written to `log`.
#[cfg(all(unix, feature = "gui"))]
fn start_app(log: &std::path::Path) -> std::io::Result<std::process::Child> {
    use std::process::Stdio;

    let log = std::fs::File::create(log)?;
    // A ctrl-c in the terminal, or a signal to the agent's process group, ends this command, not
    // the app and its windows. What the app runs has no terminal to ask on either.
    std::process::Command::new(detente_core::update::program())
        .args(["serve", "--detached"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
}

#[cfg(all(unix, not(feature = "gui")))]
fn start_app(_log: &std::path::Path) -> std::io::Result<std::process::Child> {
    Err(std::io::Error::other(
        "the app is not running, and this build has no GUI to start",
    ))
}

/// Before windows are opened here: refuses without a display to open them on, and starts over with
/// the environment of the user's shell when no shell started this (CLI-17). Gives why that could
/// not be read, for the first window to say.
#[cfg(feature = "gui")]
fn before_windows() -> Result<Option<String>, ExitCode> {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .all(|name| std::env::var_os(name).is_none_or(|value| value.is_empty()))
    {
        eprintln!(
            "error: no display to open a window on: neither WAYLAND_DISPLAY nor DISPLAY is set"
        );
        return Err(ExitCode::from(2));
    }
    #[cfg(unix)]
    if let Err(error) = detente_core::shell_env::take() {
        eprintln!("warning: {error}");
        return Ok(Some(error));
    }
    Ok(None)
}

#[cfg(feature = "gui")]
fn serve() -> ExitCode {
    let warning = match before_windows() {
        Ok(warning) => warning,
        Err(code) => return code,
    };
    match detente_gui::serve(warning) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(2)
        }
    }
}

#[cfg(not(feature = "gui"))]
fn serve() -> ExitCode {
    eprintln!("error: this build has no GUI");
    ExitCode::from(2)
}

/// Says that nothing is at `path`, given as `detente PATH`: a single word may have been meant as
/// a command, and the one most like it is named.
fn nothing_at(path: &std::path::Path) -> String {
    use clap::CommandFactory;

    let shown = path.display().to_string();
    if path.components().count() > 1 {
        return format!("{shown}: no such file or folder");
    }
    let mut command = Cli::command();
    command.build();
    let like = (command.get_subcommands().filter(|c| !c.is_hide_set()))
        .map(|c| (strsim::jaro(c.get_name(), &shown), c.get_name()))
        // As clap has it for the names it corrects itself.
        .filter(|(likeness, _)| *likeness > 0.7)
        .max_by(|(a, _), (b, _)| a.total_cmp(b));
    let commands = match like {
        Some((_, name)) => format!("did you mean `detente {name}`?"),
        None => "`detente help` lists the commands".to_owned(),
    };
    format!("{shown}: no such file, folder, or command; {commands}")
}

#[cfg(feature = "gui")]
fn open_gui(path: Option<PathBuf>) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_default();
    // Started plainly outside a repository (e.g. from its icon), it opens the welcome page.
    let path = match path {
        // A link is no path from here.
        Some(path) if (path.to_str()).is_some_and(detente_core::links::is_url) => Some(path),
        Some(path) => {
            let there = cwd.join(&path);
            if there.symlink_metadata().is_err() {
                eprintln!("error: {}", nothing_at(&path));
                return ExitCode::from(2);
            }
            Some(there)
        }
        None => (!detente_core::git::Repo::is_outside(&cwd)).then_some(cwd),
    };
    // An app already running opens the window, and this returns (CLI-1).
    #[cfg(unix)]
    if let Some(result) = hand_off(path.clone()) {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::from(2)
            }
        };
    }
    let warning = match before_windows() {
        Ok(warning) => warning,
        Err(code) => return code,
    };
    detente_gui::run(path.as_deref(), warning);
    ExitCode::SUCCESS
}

/// Asks the app serving the socket to open `path`, or the welcome page without one; `None` when
/// no app answers.
#[cfg(all(unix, feature = "gui"))]
fn hand_off(path: Option<PathBuf>) -> Option<Result<(), String>> {
    use detente_core::command::{Command, Target};
    use detente_core::ipc::{self, Client};

    let mut client = Client::connect(&ipc::socket_path().ok()?).ok()?;
    let link =
        (path.as_ref().and_then(|path| path.to_str())).is_some_and(detente_core::links::is_url);
    let from = std::env::current_dir().ok().filter(|_| link);
    Some(
        match client.call(Target::Focused, Command::Start { path, from }) {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(error),
            Err(error) => Err(error.to_string()),
        },
    )
}

#[cfg(not(feature = "gui"))]
fn open_gui(path: Option<PathBuf>) -> ExitCode {
    let missing = path.filter(|path| {
        let link = (path.to_str()).is_some_and(detente_core::links::is_url);
        !link && path.symlink_metadata().is_err()
    });
    let said = match missing {
        Some(path) => nothing_at(&path),
        None => "this build has no GUI; see `detente --help` for the CLI commands".to_owned(),
    };
    eprintln!("error: {said}");
    ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn an_app_that_exits_while_starting_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let (socket, log) = (
            dir.path().join("detente.sock"),
            dir.path().join("serve.log"),
        );
        let start = |script: &str| {
            std::process::Command::new("sh")
                .args(["-c", script])
                .stderr(std::fs::File::create(&log).unwrap())
                .spawn()
                .unwrap()
        };
        let mut app = start("echo 'error: no display' >&2; exit 2");
        let wait = std::time::Duration::from_secs(10);
        let error = await_app(&socket, &mut app, &log, wait).err().unwrap();
        let error = error.to_string();
        assert!(error.contains("error: no display"), "{error}");
        assert!(error.contains('2'), "the exit status: {error}");

        // One that does not answer in time names its log.
        let mut app = start("sleep 5");
        let wait = std::time::Duration::from_millis(100);
        let error = await_app(&socket, &mut app, &log, wait).err().unwrap();
        assert!(error.to_string().contains("serve.log"), "{error}");
        app.kill().unwrap();
        app.wait().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_app_that_finds_another_serving_connects_to_that_one() {
        use detente_core::ipc::{self, Bound, Client};

        let dir = tempfile::tempdir().unwrap();
        let (socket, log) = (
            dir.path().join("detente.sock"),
            dir.path().join("serve.log"),
        );
        let wait = std::time::Duration::from_secs(10);
        // The app started finds another serving the socket, and exits without an error.
        let exits = || {
            let mut app = std::process::Command::new("sh")
                .args(["-c", "exit 0"])
                .spawn()
                .unwrap();
            app.wait().unwrap();
            app
        };

        // Nothing answers: its exit is the error.
        let mut app = exits();
        let error = await_app(&socket, &mut app, &log, wait).err().unwrap();
        assert!(
            error.to_string().contains("`detente serve` exit status: 0"),
            "{error}"
        );

        // The other app bound the socket after the first try to connect, before the started
        // one exited: that one is connected to.
        let Ok(Bound::Server(_server)) = ipc::bind(&socket) else {
            panic!("bind {}", socket.display());
        };
        let mut app = exits();
        let mut tries = 0;
        let mut connect = || {
            tries += 1;
            match tries {
                1 => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
                _ => Client::connect(&socket),
            }
        };
        let connected = await_app_with(&mut app, &log, wait, &mut connect);
        assert!(connected.is_ok(), "{:?}", connected.err());
        assert_eq!(tries, 2, "once more after it exited");
    }

    #[test]
    fn the_tools_that_read_github_only_need_no_app() {
        for tool in [
            "get_issue",
            "get_checks",
            "get_check_log",
            "get_pull_request",
        ] {
            assert!(reads_only(tool), "{tool}");
        }
        assert!(!reads_only("open_pr"));
    }

    #[test]
    fn the_help_says_what_everything_is_and_cites_no_spec() {
        use clap::CommandFactory;

        fn check(command: &mut clap::Command) {
            let name = command.get_name().to_owned();
            let help = command.render_long_help().to_string();
            for word in help.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
                let cites = word.split_once('-').is_some_and(|(topic, number)| {
                    topic.len() >= 3
                        && topic.chars().all(|c| c.is_ascii_uppercase())
                        && number.parse::<u32>().is_ok()
                });
                assert!(!cites, "{name} cites {word}");
            }
            let about = command.get_about().map(ToString::to_string);
            let about = about.unwrap_or_default();
            assert!(!about.is_empty(), "{name} says nothing");
            for argument in command.get_arguments() {
                let said = argument.get_help().is_some() || argument.is_hide_set();
                assert!(said, "{name}: {}", argument.get_id());
            }
            for command in command.get_subcommands_mut() {
                check(command);
            }
        }
        let mut command = Cli::command();
        command.build();
        check(&mut command);

        // Each line of the list fits a wide terminal.
        for listed in command.get_subcommands().filter(|c| !c.is_hide_set()) {
            let about = listed.get_about().map(ToString::to_string);
            let about = about.unwrap_or_default();
            assert!(about.len() <= 100, "{}: {about}", listed.get_name());
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_open_names_its_file_once() {
        assert_eq!(
            naming("a.rs:3", "src/a.rs: no such file"),
            "src/a.rs: no such file"
        );
        assert_eq!(naming("a.rs", "no such window"), "a.rs: no such window");
        assert_eq!(naming("..", "src: x"), "..: src: x");
    }

    #[test]
    fn a_path_with_nothing_there_may_be_a_mistyped_command() {
        let said = |path: &str| nothing_at(std::path::Path::new(path));
        assert_eq!(
            said("status"),
            "status: no such file, folder, or command; `detente help` lists the commands"
        );
        assert_eq!(
            said("reveiw"),
            "reveiw: no such file, folder, or command; did you mean `detente review`?"
        );
        assert!(!said("serv").contains("`detente serve`"), "a hidden one");
        assert_eq!(said("src/gone.rs"), "src/gone.rs: no such file or folder");
    }

    #[test]
    fn first_sentences_skip_abbreviations() {
        assert_eq!(first_sentence("Show a file. Then more."), "Show a file.");
        assert_eq!(
            first_sentence("Walk through, e.g. a review. More."),
            "Walk through, e.g. a review."
        );
        assert_eq!(
            first_sentence("Add findings (e.g. a review)"),
            "Add findings (e.g. a review)"
        );
        assert_eq!(first_sentence("No period at all"), "No period at all");
    }

    #[test]
    fn a_path_opens_the_gui_and_commands_still_parse() {
        let cli = Cli::try_parse_from(["detente", "."]).unwrap();
        assert_eq!((cli.path, cli.command.is_none()), (Some(".".into()), true));
        let cli = Cli::try_parse_from(["detente"]).unwrap();
        assert_eq!((cli.path, cli.command.is_none()), (None, true));
        let cli = Cli::try_parse_from(["detente", "conflicts", "a.rs"]).unwrap();
        assert!(cli.path.is_none() && cli.command.is_some());
        assert!(Cli::try_parse_from(["detente", ".", "conflicts", "a.rs"]).is_err());
        let cli = Cli::try_parse_from(["detente", "issues", "label:bug", "crash", "--all"]);
        assert!(matches!(
            cli.unwrap().command,
            Some(Command::Issues { query, closed: false, all: true }) if query == ["label:bug", "crash"]
        ));
        assert!(Cli::try_parse_from(["detente", "issues", "--closed", "--all"]).is_err());
    }
}
