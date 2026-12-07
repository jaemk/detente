//! Repository access through the `git` executable (ARCH-2).

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A failed `git` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The arguments after `git`.
    pub command: String,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "git {}: {}", self.command, self.message)
    }
}

impl std::error::Error for Error {}

/// A work tree.
#[derive(Debug, Clone)]
pub struct Repo {
    root: PathBuf,
}

/// The three index stages of an unmerged text file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stages {
    /// The merge base's version; empty when both sides added the file.
    pub base: String,
    pub ours: String,
    pub theirs: String,
}

impl Repo {
    /// The work tree containing `dir`.
    pub fn discover(dir: &Path) -> Result<Repo, Error> {
        let out = run(dir, &["rev-parse", "--show-toplevel"])?;
        let root = String::from_utf8_lossy(&out).trim_end().to_owned();
        Ok(Repo {
            root: PathBuf::from(root),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn git(&self, args: &[&str]) -> Result<Vec<u8>, Error> {
        run(&self.root, args)
    }

    /// Runs `git grep`-like `args`, where exit status 1 means no matches.
    pub(crate) fn grep(&self, args: &[&str]) -> Result<Vec<u8>, Error> {
        match run(&self.root, args) {
            Err(e) if e.message.is_empty() => Ok(Vec::new()),
            other => other,
        }
    }

    /// Whether `rev` names a commit.
    pub fn has_commit(&self, rev: &str) -> bool {
        let spec = format!("{rev}^{{commit}}");
        self.git(&["rev-parse", "--verify", "-q", "--end-of-options", &spec])
            .is_ok()
    }

    /// Paths with unmerged index entries, relative to the root.
    pub fn unmerged(&self) -> Result<Vec<PathBuf>, Error> {
        let out = self.git(&["diff", "--name-only", "--diff-filter=U", "-z"])?;
        Ok(out
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| PathBuf::from(String::from_utf8_lossy(p).into_owned()))
            .collect())
    }

    /// The base, ours, and theirs versions of an unmerged file. Fails for a file one side
    /// deleted or that is not UTF-8 text.
    pub fn stages(&self, path: &Path) -> Result<Stages, Error> {
        let path = path.to_string_lossy();
        let stage = |n: u8, required: bool| -> Result<String, Error> {
            let spec = format!(":{n}:{path}");
            match self.git(&["show", &spec]) {
                Ok(bytes) => String::from_utf8(bytes).map_err(|_| Error {
                    command: format!("show {spec}"),
                    message: "not UTF-8 text".into(),
                }),
                Err(_) if !required => Ok(String::new()),
                Err(e) => Err(e),
            }
        };
        Ok(Stages {
            base: stage(1, false)?,
            ours: stage(2, true)?,
            theirs: stage(3, true)?,
        })
    }

    /// Marks `path` resolved by staging its work tree contents.
    pub fn add(&self, path: &Path) -> Result<(), Error> {
        self.git(&["add", "--", &path.to_string_lossy()]).map(drop)
    }
}

impl Repo {
    /// Runs `git args` with `env` set and `input` on its standard input.
    pub(crate) fn git_with(
        &self,
        args: &[&str],
        env: &[(&str, &Path)],
        input: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let command = args.join(" ");
        let failed = |e: std::io::Error| Error {
            command: command.clone(),
            message: e.to_string(),
        };
        let mut child = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .env("GIT_EDITOR", "true")
            .envs(env.iter().copied())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(failed)?;
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            // git may exit before reading it all, e.g. on a bad option; its status says why.
            let _ = stdin.write_all(input);
        }
        let out = child.wait_with_output().map_err(failed)?;
        finish(command, out)
    }
}

/// Runs `git` in `dir`. Commands that would open an editor (a merge or rebase continuing)
/// keep the message git prepared instead.
fn run(dir: &Path, args: &[&str]) -> Result<Vec<u8>, Error> {
    let command = args.join(" ");
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_EDITOR", "true")
        .output()
        .map_err(|e| Error {
            command: command.clone(),
            message: e.to_string(),
        })?;
    finish(command, out)
}

/// The output of `git command`, or its error when it failed.
fn finish(command: String, out: std::process::Output) -> Result<Vec<u8>, Error> {
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(Error {
            command,
            message: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }
}
