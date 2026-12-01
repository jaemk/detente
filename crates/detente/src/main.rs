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
    /// Apply every obvious resolution to the unmerged files of the current merge, rebase, or
    /// cherry-pick (the magic wand, CONFLI-3).
    ///
    /// A file that resolves fully is written and staged. Any other is rewritten with only its
    /// remaining conflicts, as diff3-style markers. Exits 1 when conflicts remain, 2 on errors.
    Resolve {
        /// Unmerged files to resolve; all of them when omitted.
        files: Vec<PathBuf>,
        /// Print what would be resolved without writing or staging anything.
        #[arg(long)]
        dry_run: bool,
    },
}

fn resolve(files: &[PathBuf], dry_run: bool) -> ExitCode {
    use detente_core::git::Repo;
    use detente_core::merge::Merge;

    let cwd = std::env::current_dir().unwrap_or_default();
    let repo = match Repo::discover(&cwd) {
        Ok(repo) => repo,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(2);
        }
    };
    let mut unmerged = match repo.unmerged() {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(2);
        }
    };
    let mut failed = false;
    if !files.is_empty() {
        let root = std::fs::canonicalize(repo.root()).unwrap_or_else(|_| repo.root().into());
        let mut wanted = Vec::new();
        for file in files {
            let rel = std::fs::canonicalize(file)
                .ok()
                .and_then(|p| p.strip_prefix(&root).ok().map(PathBuf::from));
            match rel {
                Some(rel) if unmerged.contains(&rel) => wanted.push(rel),
                _ => {
                    eprintln!("error: {}: not an unmerged file", file.display());
                    failed = true;
                }
            }
        }
        unmerged = wanted;
    }
    let mut out = std::io::stdout().lock();
    let mut remaining = false;
    for path in &unmerged {
        let result = repo.stages(path).and_then(|s| {
            let merge = Merge::lines(&s.base, &s.ours, &s.theirs).magic_wand();
            let left = merge.conflicts().count();
            if !dry_run {
                let text = merge
                    .text()
                    .unwrap_or_else(|| merge.text_with_markers("ours", "theirs"));
                std::fs::write(repo.root().join(path), text).map_err(|e| {
                    detente_core::git::Error {
                        command: "write".into(),
                        message: e.to_string(),
                    }
                })?;
                if left == 0 {
                    repo.add(path)?;
                }
            }
            Ok(left)
        });
        match result {
            Ok(0) => {
                let _ = writeln!(out, "{}: resolved", path.display());
            }
            Ok(left) => {
                remaining = true;
                let _ = writeln!(out, "{}: {left} conflicts left", path.display());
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
        Some(Command::Resolve { files, dry_run }) => resolve(&files, dry_run),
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
