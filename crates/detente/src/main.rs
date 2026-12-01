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

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use detente_core::conflict;

/// GitHub PR review, git merge conflict resolution, and code navigation.
///
/// With no command, opens the GUI.
#[derive(Debug, Parser)]
#[command(name = "detente", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List the conflict hunks in files with git conflict markers.
    ///
    /// Exits 1 when any file has a conflict, 2 when a file can't be read or has malformed
    /// markers.
    Conflicts {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
}

fn conflicts(files: &[PathBuf]) -> ExitCode {
    let mut out = std::io::stdout().lock();
    let mut any = false;
    let mut failed = false;
    for path in files {
        let shown = path.display();
        let parsed = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| conflict::parse(&text).map_err(|e| e.to_string()));
        match parsed {
            Ok(found) => {
                for c in &found {
                    let _ = writeln!(
                        out,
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
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Conflicts { files }) => conflicts(&files),
        None => open_gui(),
    }
}

#[cfg(feature = "gui")]
fn open_gui() -> ExitCode {
    detente_gui::run();
    ExitCode::SUCCESS
}

#[cfg(not(feature = "gui"))]
fn open_gui() -> ExitCode {
    eprintln!("error: this build has no GUI; see `detente --help` for the CLI commands");
    ExitCode::from(2)
}
