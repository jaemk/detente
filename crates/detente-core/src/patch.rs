//! Proposed patches (AGENT-7): a unified diff shown against the work tree without applying it,
//! and applied with `git apply` once accepted.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::git::{Error, Repo};

/// Numbers the temporary indexes, so patches diffed at the same time each have their own.
static INDEXES: AtomicU64 = AtomicU64::new(0);

impl Repo {
    /// The trees of the work tree before and after `patch` is applied to it, made in a
    /// temporary index so neither the work tree nor the index changes. Only the files the patch
    /// touches differ from `HEAD` in them, so a diff of the two shows the patch. Fails when the
    /// patch does not apply to the work tree.
    pub fn patch_trees(&self, patch: &str) -> Result<(String, String), Error> {
        let input = patch.as_bytes();
        self.git_with(&["apply", "--check"], &[], input)?;
        // A renamed or copied file is listed by its new name, and by its old one when the
        // patch is read in reverse.
        let mut paths = self.patch_paths(patch)?;
        paths.extend(self.numstat(&["--reverse"], patch)?);
        paths.sort();
        paths.dedup();
        let name = format!(
            "detente-patch-index-{}-{}",
            std::process::id(),
            INDEXES.fetch_add(1, Ordering::Relaxed)
        );
        let index = self.git(&["rev-parse", "--git-path", &name])?;
        let index = self.root().join(String::from_utf8_lossy(&index).trim_end());
        let result = (|| {
            let env = [("GIT_INDEX_FILE", index.as_path())];
            let git = |args: &[&str], input: &[u8]| self.git_with(args, &env, input);
            if self.has_commit("HEAD") {
                git(&["read-tree", "HEAD"], b"")?;
            } else {
                git(&["read-tree", "--empty"], b"")?;
            }
            // The touched files as they are in the work tree; missing ones drop out.
            let mut update = vec!["update-index", "--add", "--remove", "--"];
            let paths: Vec<String> = paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            update.extend(paths.iter().map(String::as_str));
            git(&update, b"")?;
            let tree = |out: Vec<u8>| String::from_utf8_lossy(&out).trim_end().to_owned();
            let base = tree(git(&["write-tree"], b"")?);
            git(&["apply", "--cached"], input)?;
            let proposed = tree(git(&["write-tree"], b"")?);
            Ok((base, proposed))
        })();
        let _ = std::fs::remove_file(&index);
        result
    }

    /// The files `patch` changes, a renamed one by its new name.
    pub fn patch_paths(&self, patch: &str) -> Result<Vec<PathBuf>, Error> {
        self.numstat(&[], patch)
    }

    /// The paths `git apply --numstat` lists for `patch`.
    fn numstat(&self, options: &[&str], patch: &str) -> Result<Vec<PathBuf>, Error> {
        let args = [&["apply", "--numstat", "-z"], options].concat();
        let out = self.git_with(&args, &[], patch.as_bytes())?;
        // `added<TAB>deleted<TAB>path<NUL>` for each file.
        Ok(out
            .split(|b| *b == 0)
            .filter_map(|record| {
                let record = String::from_utf8_lossy(record);
                record.splitn(3, '\t').nth(2).map(PathBuf::from)
            })
            .collect())
    }

    /// Applies `patch` to the work tree.
    pub fn apply_patch(&self, patch: &str) -> Result<(), Error> {
        self.git_with(&["apply"], &[], patch.as_bytes()).map(drop)
    }

    /// Takes `patch`'s changes out of the work tree. Fails, changing nothing, when it does not
    /// apply in reverse, as when a file it changed was edited since.
    pub fn revert_patch(&self, patch: &str) -> Result<(), Error> {
        let input = patch.as_bytes();
        self.git_with(&["apply", "--reverse", "--check"], &[], input)?;
        self.git_with(&["apply", "--reverse"], &[], input).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "init.defaultBranch=main"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    const PATCH: &str = "\
diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1,2 +1,2 @@
 one
-two
+TWO
diff --git a/new.txt b/new.txt
new file mode 100644
--- /dev/null
+++ b/new.txt
@@ -0,0 +1 @@
+new
";

    #[test]
    fn patches_are_diffed_without_changing_anything_then_applied() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "one\n").unwrap();
        std::fs::write(d.join("b.txt"), "b\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        // The patch is against the work tree, which differs from HEAD.
        std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(d.join("b.txt"), "b changed\n").unwrap();
        let repo = Repo::discover(d).unwrap();

        assert_eq!(
            repo.patch_paths(PATCH).unwrap(),
            [PathBuf::from("a.txt"), PathBuf::from("new.txt")]
        );
        let status = git(d, &["status", "--porcelain"]);
        let (base, proposed) = repo.patch_trees(PATCH).unwrap();
        assert_eq!(
            git(d, &["status", "--porcelain"]),
            status,
            "nothing changed"
        );
        assert_eq!(
            git(d, &["diff", "--name-status", &base, &proposed]),
            "M\ta.txt\nA\tnew.txt\n",
            "only the patch's changes, not b.txt's"
        );
        assert_eq!(git(d, &["show", &format!("{base}:a.txt")]), "one\ntwo\n");
        assert_eq!(
            git(d, &["show", &format!("{proposed}:a.txt")]),
            "one\nTWO\n"
        );

        let stale = PATCH.replace("-two", "-three");
        let error = repo.patch_trees(&stale).unwrap_err();
        assert_eq!(error.command, "apply --check");

        repo.apply_patch(PATCH).unwrap();
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "one\nTWO\n"
        );
        assert_eq!(std::fs::read_to_string(d.join("new.txt")).unwrap(), "new\n");

        // Edited since: nothing of it is taken back.
        std::fs::write(d.join("new.txt"), "edited\n").unwrap();
        let error = repo.revert_patch(PATCH).unwrap_err();
        assert_eq!(error.command, "apply --reverse --check");
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "one\nTWO\n"
        );
        std::fs::write(d.join("new.txt"), "new\n").unwrap();
        repo.revert_patch(PATCH).unwrap();
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "one\ntwo\n"
        );
        assert!(!d.join("new.txt").exists());
    }

    #[test]
    fn renames_start_from_the_work_tree_s_copy_of_the_old_name() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(d.join("old name.txt"), "one\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        // Not what HEAD has.
        std::fs::write(d.join("old name.txt"), "one\ntwo\n").unwrap();
        let repo = Repo::discover(d).unwrap();
        let patch = "\
diff --git a/old name.txt b/new.txt
similarity index 50%
rename from old name.txt
rename to new.txt
--- a/old name.txt\t
+++ b/new.txt
@@ -1,2 +1,2 @@
 one
-two
+TWO
";

        assert_eq!(repo.patch_paths(patch).unwrap(), [PathBuf::from("new.txt")]);
        let (base, proposed) = repo.patch_trees(patch).unwrap();
        assert_eq!(
            git(d, &["show", &format!("{base}:old name.txt")]),
            "one\ntwo\n"
        );
        assert_eq!(git(d, &["ls-tree", "--name-only", &proposed]), "new.txt\n");
        assert_eq!(
            git(d, &["show", &format!("{proposed}:new.txt")]),
            "one\nTWO\n"
        );
    }

    #[test]
    fn patches_can_be_diffed_at_the_same_time() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "one"]);
        let repo = Repo::discover(d).unwrap();
        let patch = &PATCH[..PATCH.find("diff --git a/new.txt").unwrap()];

        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..10 {
                        repo.patch_trees(patch).unwrap();
                    }
                });
            }
        });
    }
}
