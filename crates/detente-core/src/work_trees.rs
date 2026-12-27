//! A branch checked out in a folder of its own, beside the repository's (REVIEW-8): another work
//! tree of it (`git worktree`), which shares its commits and branches.

use std::path::{Path, PathBuf};

use crate::branches::Switched;
use crate::git::{Error, Repo, Stands, short};
use crate::remotes::commits;

/// A folder that has a commit of the repository checked out.
struct WorkTree {
    folder: PathBuf,
    /// `None` when no branch is checked out there.
    branch: Option<String>,
    /// Whether it has no files, but the repository's own.
    bare: bool,
}

/// Whether `a` and `b` are the same folder.
fn same(a: &Path, b: &Path) -> bool {
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    real(a) == real(b)
}

impl Repo {
    /// The work trees, the repository's first one before those added to it.
    fn work_trees(&self) -> Result<Vec<WorkTree>, Error> {
        let out = self.git(&["worktree", "list", "--porcelain"])?;
        let out = String::from_utf8_lossy(&out);
        let trees = out.split("\n\n").filter_map(|tree| {
            let of = |name: &str| tree.lines().find_map(|line| line.strip_prefix(name));
            Some(WorkTree {
                folder: PathBuf::from(of("worktree ")?),
                branch: of("branch refs/heads/").map(str::to_owned),
                bare: tree.lines().any(|line| line == "bare"),
            })
        });
        Ok(trees.collect())
    }

    /// The folder added to the repository that has `branch` checked out, when it is still there.
    pub fn folder_of(&self, branch: &str) -> Option<PathBuf> {
        let added = self.work_trees().ok()?.into_iter().skip(1);
        (added.filter(|tree| tree.branch.as_deref() == Some(branch)))
            .map(|tree| tree.folder)
            .find(|folder| folder.is_dir())
    }

    /// The other folder that has `branch` checked out, when it is still there.
    pub(crate) fn elsewhere(&self, branch: &str) -> Option<PathBuf> {
        let trees = self.work_trees().ok()?.into_iter();
        (trees.filter(|tree| tree.branch.as_deref() == Some(branch)))
            .map(|tree| tree.folder)
            .find(|folder| folder.is_dir() && !same(folder, self.root()))
    }

    /// Checks out `branch` at commit `oid` in a folder of its own, making the branch when there is
    /// none or moving it forward, as [`Repo::check_out`] does, and leaving this work tree alone.
    /// The folder is beside the repository's: `NAME-BRANCH`, or `BRANCH` when that one is bare. One
    /// that has the branch already is taken, and the branch moved forward there when nothing is
    /// in the way. Returns the folder, and what was done, in a line.
    pub fn check_out_beside(&self, branch: &str, oid: &str) -> Result<(PathBuf, String), Error> {
        let failed = |message: String| Error {
            command: format!("worktree add {branch}"),
            message,
        };
        let trees = self.work_trees()?;
        let has = |tree: &&WorkTree| tree.branch.as_deref() == Some(branch) && tree.folder.is_dir();
        if let Some(WorkTree { folder, .. }) = trees.iter().find(has) {
            if same(folder, self.root()) {
                return Err(failed("it is checked out here".into()));
            }
            let said = format!("{branch} is checked out in {}", folder.display());
            return Ok((
                folder.clone(),
                said + &Repo::at(folder).forward(branch, oid),
            ));
        }
        let (stands, oid) = self.stands(branch, oid)?;
        let first = trees.first();
        let of = first.map_or(self.root(), |tree| &tree.folder);
        let bare = first.is_some_and(|tree| tree.bare);
        let mut name = branch.replace('/', "-");
        if let Some(of) = of.file_name().filter(|_| !bare) {
            name = format!("{}-{name}", of.to_string_lossy());
        }
        // Beside a bare one's work trees, which can be anywhere.
        let folder = (if bare { self.root() } else { of }).with_file_name(name);
        if folder.exists() {
            return Err(failed(format!("{} is there already", folder.display())));
        }
        let path = (folder.to_str()).ok_or_else(|| failed("its path is not UTF-8".into()))?;
        // Forced: git may know the branch or the folder as those of a work tree that is gone.
        let mut args = vec!["worktree", "add", "--quiet", "--force"];
        match stands {
            Stands::Missing => args.extend(["-b", branch, "--", path, &oid]),
            Stands::Has(_) => args.extend(["--", path, branch]),
            Stands::Behind(..) => args.extend(["-B", branch, "--", path, &oid]),
        }
        self.git(&args)?;
        let mut said = format!("checked out {branch} in {}", folder.display());
        if let Stands::Behind(by, was) = stands {
            let (by, was) = (commits(by), short(&was));
            said += &format!(", moved forward {by}: it was at {was}");
        }
        Ok((folder, said))
    }

    /// Moves `branch`, checked out here, forward to commit `oid` when it is behind it. Returns what
    /// to say of that after where it is checked out.
    fn forward(&self, branch: &str, oid: &str) -> String {
        match self.stands(branch, oid) {
            Ok((Stands::Behind(by, _), _)) => match self.check_out(branch, oid) {
                Ok(Switched::Done(said)) => format!(": {said}"),
                Ok(_) => format!(
                    ", {} behind the pull request: changes there are in the way",
                    commits(by)
                ),
                Err(error) => format!(", {} behind the pull request: {error}", commits(by)),
            },
            Ok(_) => String::new(),
            Err(error) => format!(": {}", error.message),
        }
    }

    /// Removes `folder`, a work tree added to the repository, with the files git ignores in it. One
    /// with changes that are not committed, or files git does not have, is kept.
    pub fn remove_folder(&self, folder: &Path) -> Result<(), String> {
        let shown = folder.display();
        let path = folder.to_str().ok_or("its path is not UTF-8")?;
        let removed = self.git(&["worktree", "remove", "--", path]);
        removed.map(drop).map_err(|error| {
            match error.message.contains("modified or untracked files") {
                true => format!("{shown} is kept: it has changes that are not committed"),
                false => format!("could not remove {shown}: {}", error.message.trim()),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::branches::Deleted;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// `main` with two commits in `repo` of a folder, which is returned with the first commit.
    fn repo() -> (tempfile::TempDir, PathBuf, String) {
        let dir = tempfile::tempdir().unwrap();
        let d = std::fs::canonicalize(dir.path()).unwrap().join("repo");
        std::fs::create_dir(&d).unwrap();
        git(&d, &["init", "-q", "-b", "main"]);
        for text in ["one\n", "two\n"] {
            std::fs::write(d.join("a"), text).unwrap();
            std::fs::write(d.join(".gitignore"), "built\n").unwrap();
            git(&d, &["add", "."]);
            git(&d, &["commit", "-qm", "c"]);
        }
        let first = git(&d, &["rev-parse", "HEAD~1"]);
        (dir, d, first)
    }

    #[test]
    fn a_branch_has_a_folder_beside_the_repository() {
        let (_dir, d, first) = repo();
        let repo = Repo::at(&d);
        std::fs::write(d.join("a"), "mine\n").unwrap();
        assert_eq!(repo.folder_of("o/fix"), None);
        let (folder, said) = repo.check_out_beside("o/fix", &first).unwrap();
        assert_eq!(folder, d.with_file_name("repo-o-fix"));
        assert_eq!(said, format!("checked out o/fix in {}", folder.display()));
        assert_eq!(std::fs::read_to_string(folder.join("a")).unwrap(), "one\n");
        assert_eq!(git(&folder, &["branch", "--show-current"]), "o/fix");
        // What is here is left alone.
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "mine\n");
        assert_eq!(git(&d, &["branch", "--show-current"]), "main");

        // The next is beside the first too, and one that is there is taken.
        let second = Repo::at(&folder);
        let (other, _) = second.check_out_beside("other", &first).unwrap();
        assert_eq!(other, d.with_file_name("repo-other"));
        let (again, said) = repo.check_out_beside("o/fix", &first).unwrap();
        assert_eq!(again, folder);
        assert!(said.starts_with("o/fix is checked out in "), "{said}");
        let refused = second.check_out_beside("o/fix", &first).unwrap_err();
        assert_eq!(refused.message, "it is checked out here");
        let branches = repo.branch_list().unwrap();
        let of = |name: &str| branches.iter().find(|b| b.name == name).unwrap();
        assert_eq!(of("o/fix").folder.as_ref(), Some(&folder));
        assert_eq!(of("main").folder, None, "this one's");

        // Not one that is something else's, nor a branch that is elsewhere, nor this one's.
        std::fs::create_dir(d.with_file_name("repo-taken")).unwrap();
        let refused = repo.check_out_beside("taken", &first).unwrap_err();
        assert!(refused.message.ends_with("repo-taken is there already"));
        git(&d, &["branch", "own", "main"]);
        let own = git(
            &d,
            &["commit-tree", "-p", &first, "-m", "own", "main^{tree}"],
        );
        git(&d, &["branch", "-f", "own", &own]);
        let refused = repo.check_out_beside("own", "main").unwrap_err();
        assert!(refused.message.starts_with("branch own has 1 commit "));
        for name in ["main", "-b", "a..b"] {
            assert!(repo.check_out_beside(name, "main").is_err(), "{name}");
        }
        assert!(!d.with_file_name("repo-main").exists());
        assert_eq!(second.check_out_beside("main", "main").unwrap().0, d);

        // One removed by hand is made again.
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(repo.folder_of("o/fix"), None);
        assert_eq!(repo.check_out_beside("o/fix", &first).unwrap().0, folder);
        assert!(folder.join("a").exists());
    }

    #[test]
    fn a_branch_in_a_folder_moves_forward_there() {
        let (_dir, d, first) = repo();
        let repo = Repo::at(&d);
        let (one, two) = (&first[..7], &git(&d, &["rev-parse", "main"])[..7]);
        git(&d, &["branch", "fix", &first]);
        let (folder, said) = repo.check_out_beside("fix", "main").unwrap();
        let made = format!("checked out fix in {}", folder.display());
        let forward = format!("{made}, moved forward 1 commit: it was at {one}");
        assert_eq!(said, forward);
        assert_eq!(std::fs::read_to_string(folder.join("a")).unwrap(), "two\n");

        // Not over changes there, which are kept.
        let there = format!("fix is checked out in {}", folder.display());
        git(&folder, &["reset", "-q", "--hard", &first]);
        std::fs::write(folder.join("a"), "mine\n").unwrap();
        let (_, said) = repo.check_out_beside("fix", "main").unwrap();
        let behind = "1 commit behind the pull request: changes there are in the way";
        assert_eq!(said, format!("{there}, {behind}"));
        assert_eq!(std::fs::read_to_string(folder.join("a")).unwrap(), "mine\n");
        git(&folder, &["checkout", "-q", "a"]);
        let (_, said) = repo.check_out_beside("fix", "main").unwrap();
        let moved = format!("moved fix forward 1 commit to {two}: it was at {one}");
        assert_eq!(said, format!("{there}: {moved}"));
        assert_eq!(std::fs::read_to_string(folder.join("a")).unwrap(), "two\n");
        let elsewhere = Ok(Switched::InFolder(folder));
        assert_eq!(repo.check_out("fix", "main"), elsewhere);
    }

    #[test]
    fn work_trees_of_a_bare_repository_are_beside_each_other() {
        let (_dir, d, first) = repo();
        let all = d.with_file_name("all");
        std::fs::create_dir(&all).unwrap();
        let from = d.to_str().unwrap();
        git(&all, &["clone", "-q", "--bare", from, ".bare"]);
        git(
            &all.join(".bare"),
            &["worktree", "add", "-q", "../main", "main"],
        );
        let repo = Repo::at(all.join("main"));
        let (folder, _) = repo.check_out_beside("fix", &first).unwrap();
        assert_eq!(folder, all.join("fix"));
    }

    #[test]
    fn a_branch_with_a_folder_is_deleted_with_it() {
        let (_dir, d, first) = repo();
        let repo = Repo::at(&d);
        let (folder, _) = repo.check_out_beside("fix", &first).unwrap();
        let in_folder = |alone| Ok(Deleted::InFolder(folder.clone(), alone));
        assert_eq!(repo.delete_branch("fix", 1), in_folder(0));
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "alone"]);
        assert_eq!(repo.delete_branch("fix", 0), in_folder(1));
        git(&folder, &["reset", "-q", "--hard", "HEAD^"]);
        std::fs::write(folder.join("built"), "").unwrap();
        std::fs::write(folder.join("new"), "").unwrap();
        let kept = repo.remove_folder(&folder).unwrap_err();
        assert!(kept.ends_with("is kept: it has changes that are not committed"));
        assert!(folder.join("built").exists());
        std::fs::remove_file(folder.join("new")).unwrap();
        // One with a commit made since it was asked about stays.
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "since"]);
        assert_eq!(repo.delete_with_folder("fix", &folder, 0), in_folder(1));
        assert!(folder.exists());
        let gone = repo.delete_with_folder("fix", &folder, 1);
        assert!(matches!(gone, Ok(Deleted::Done(_))), "{gone:?}");
        assert!(!folder.exists());

        // As does the folder once another branch is checked out there.
        let (folder, _) = repo.check_out_beside("fix", &first).unwrap();
        git(&folder, &["switch", "-q", "-c", "other"]);
        let gone = repo.delete_with_folder("fix", &folder, 0);
        assert!(matches!(gone, Ok(Deleted::Done(_))), "{gone:?}");
        assert!(folder.exists());
        let refused = repo.remove_folder(&d).unwrap_err();
        assert!(refused.starts_with("could not remove"), "{refused}");
        assert!(d.join("a").exists());
    }
}
