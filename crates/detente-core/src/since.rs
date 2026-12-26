//! What changed in a branch since an earlier head of it, without what only its base branch
//! changed (REVIEW-7).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::diff::Changed;
use crate::git::{Error, Repo, own_identity};

/// The changes of a branch since an earlier head of it ([`Repo::since`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Since {
    /// The commit they are diffed from: the earlier head, or, when the branch has another base
    /// since, a commit of detente's own that has the earlier head's changes on that base.
    pub from: String,
    pub changed: Vec<Changed>,
    /// How many other files differ from the earlier head, as only the base changed them.
    pub left_out: usize,
    /// The files whose diff has the base's changes too: the earlier head's changes to them
    /// conflict with those.
    pub mixed: Vec<PathBuf>,
}

impl Repo {
    /// What a branch at commit `head`, which left its base branch at commit `base`, changed
    /// since it was at commit `earlier`. A merge of the base branch or a rebase onto it brings
    /// changes that are not the branch's: they are left out, by diffing from what `earlier`
    /// makes merged with `base`. Where git cannot tell (before 2.38), everything that differs
    /// from `earlier` is in it.
    pub fn since(&self, earlier: &str, base: &str, head: &str) -> Result<Since, Error> {
        let Ok(Some((from, mixed))) = self.brought_onto(earlier, base) else {
            return Ok(Since {
                changed: self.changed(earlier, Some(head), None)?,
                from: earlier.to_owned(),
                left_out: 0,
                mixed: Vec::new(),
            });
        };
        let changed = self.changed(&from, Some(head), None)?;
        let args = ["diff", "--name-only", "-z", "-M", earlier, head, "--"];
        let all = self.git(&args)?;
        let shown: HashSet<&Path> = (changed.iter())
            .flat_map(|file| [Some(&file.path), file.from.as_ref()])
            .flatten()
            .map(PathBuf::as_path)
            .collect();
        let left_out = (all.split(|b| *b == 0))
            .filter(|path| !path.is_empty())
            .filter(|path| !shown.contains(Path::new(String::from_utf8_lossy(path).as_ref())))
            .count();
        let mixed = (mixed.into_iter().map(PathBuf::from))
            .filter(|path| shown.contains(path.as_path()))
            .collect();
        Ok(Since {
            from,
            changed,
            left_out,
            mixed,
        })
    }

    /// The commit `earlier` makes merged with `base`, and the files that conflict in it, which
    /// it has as `earlier` does. `None` when `earlier` has all of `base`, or git cannot merge
    /// them. No branch leads to the commit, and it is the same one each time.
    fn brought_onto(
        &self,
        earlier: &str,
        base: &str,
    ) -> Result<Option<(String, Vec<String>)>, Error> {
        let text = |out: Vec<u8>| String::from_utf8_lossy(&out).trim().to_owned();
        let spec = format!("{base}^{{commit}}");
        let base = text(self.git(&["rev-parse", "--verify", "-q", "--end-of-options", &spec])?);
        if self.merge_base(earlier, &base)? == base {
            return Ok(None);
        }
        let Some((merged, conflicts)) = self.merged(&base, earlier)? else {
            return Ok(None);
        };
        let tree = match conflicts.is_empty() {
            true => merged,
            false => self.with_index_copy(|env| {
                self.git_with(&["read-tree", &merged], env, b"")?;
                let mut list = vec!["--literal-pathspecs", "ls-tree", "-r", "-z", earlier, "--"];
                list.extend(conflicts.iter().map(String::as_str));
                let theirs = self.git(&list)?;
                // `MODE ID TAB PATH`: mode 0 takes the path out.
                let none = "0".repeat(base.len());
                let gone = conflicts.iter().map(|path| format!("0 {none}\t{path}\0"));
                let entries = [gone.collect::<String>().into_bytes(), theirs].concat();
                self.git_with(&["update-index", "-z", "--index-info"], env, &entries)?;
                Ok(text(self.git_with(&["write-tree"], env, b"")?))
            })?,
        };
        let at = Path::new("@0 +0000");
        let dates = [("GIT_AUTHOR_DATE", at), ("GIT_COMMITTER_DATE", at)];
        let args = [
            "commit-tree",
            &tree,
            "-m",
            "detente: an earlier head on the base of now",
            "-p",
            &base,
            "-p",
            earlier,
        ];
        let commit = self.git_with(&args, &[&own_identity()[..], &dates[..]].concat(), b"")?;
        Ok(Some((text(commit), conflicts)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// Commits `files` (`None` takes one away) as `message`: the commit.
    fn commit(dir: &Path, message: &str, files: &[(&str, Option<&str>)]) -> String {
        for (path, text) in files {
            match text {
                Some(text) => std::fs::write(dir.join(path), text).unwrap(),
                None => std::fs::remove_file(dir.join(path)).unwrap(),
            }
        }
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", message]);
        git(dir, &["rev-parse", "HEAD"])
    }

    /// main with a.rs, b.rs, and old.rs, and fix, which changed a.rs's first line, at the commit
    /// reviewed.
    fn reviewed(d: &Path) -> (Repo, String) {
        git(d, &["init", "-q", "-b", "main"]);
        let lines = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let files = [
            ("a.rs", Some(lines)),
            ("b.rs", Some("b\n")),
            ("old.rs", Some("a file that is moved\n")),
        ];
        commit(d, "one", &files);
        git(d, &["checkout", "-q", "-b", "fix"]);
        let one = lines.replacen('1', "one", 1);
        let earlier = commit(d, "fix", &[("a.rs", Some(&one))]);
        (Repo::discover(d).unwrap(), earlier)
    }

    fn names(since: &Since) -> Vec<String> {
        let paths = since.changed.iter().map(|file| file.path.display());
        paths.map(|path| path.to_string()).collect()
    }

    #[test]
    fn what_the_base_brought_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let (repo, earlier) = reviewed(d);
        let base = git(d, &["rev-parse", "main"]);
        let pushed = commit(d, "more", &[("c.rs", Some("c\n"))]);
        // Commits pushed on it: from the commit reviewed itself.
        let since = repo.since(&earlier, &base, &pushed).unwrap();
        assert_eq!((names(&since), since.left_out), (vec!["c.rs".into()], 0));
        assert_eq!(since.from, earlier);

        // main changes a line of a.rs and of b.rs, and moves a file.
        git(d, &["checkout", "-q", "main"]);
        let nine = "1\n2\n3\n4\n5\n6\n7\n8\nnine\n";
        let moved = "a file that is moved\n";
        let files = [
            ("a.rs", Some(nine)),
            ("b.rs", Some("b of main\n")),
            ("old.rs", None),
            ("new.rs", Some(moved)),
        ];
        let base = commit(d, "main", &files);

        // Merged into the branch, or the branch rebased onto it: only its own c.rs is new.
        git(d, &["checkout", "-q", "fix"]);
        git(d, &["merge", "-q", "--no-edit", "main"]);
        let merged = git(d, &["rev-parse", "HEAD"]);
        git(d, &["reset", "-q", "--hard", &pushed]);
        git(d, &["rebase", "-q", "main"]);
        let rebased = git(d, &["rev-parse", "HEAD"]);
        for head in [&merged, &rebased] {
            let since = repo.since(&earlier, &base, head).unwrap();
            assert_eq!(names(&since), ["c.rs"]);
            // a.rs, b.rs, and the moved file, once.
            assert_eq!((since.left_out, since.mixed.len()), (3, 0));
            assert_ne!(since.from, earlier);
            let again = repo.since(&earlier, &base, head).unwrap();
            assert_eq!(again, since, "the same commit each time");
        }
        assert_eq!(git(d, &["status", "--porcelain"]), "", "nothing is touched");

        // Only brought up to date.
        git(d, &["checkout", "-q", "-B", "fix", &earlier]);
        git(d, &["merge", "-q", "--no-edit", "main"]);
        let head = git(d, &["rev-parse", "HEAD"]);
        let since = repo.since(&earlier, &base, &head).unwrap();
        assert_eq!((names(&since), since.left_out), (vec![], 3));
    }

    #[test]
    fn a_file_that_conflicts_shows_what_the_base_changed_too() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let (repo, _) = reviewed(d);
        let files = [("b.rs", None), ("old.rs", Some("a file of fix\n"))];
        let earlier = commit(d, "take b away", &files);
        git(d, &["checkout", "-q", "main"]);
        let files = [
            ("a.rs", Some("of main\n")),
            ("b.rs", Some("b of main\n")),
            ("c.rs", Some("c of main\n")),
        ];
        let base = commit(d, "main", &files);
        // The branch's author resolves both, a.rs with a change of their own.
        git(d, &["checkout", "-q", "-b", "again", "main"]);
        let files = [
            ("a.rs", Some("one of main\n")),
            ("b.rs", None),
            ("old.rs", Some("a file of fix\n")),
        ];
        let head = commit(d, "fix", &files);

        let since = repo.since(&earlier, &base, &head).unwrap();
        assert_eq!(names(&since), ["a.rs"]);
        assert_eq!(since.mixed, [PathBuf::from("a.rs")]);
        assert_eq!(since.left_out, 1, "c.rs");
        let old = repo.read_all(Some(&since.from), &["a.rs".into(), "b.rs".into()]);
        let old = old.unwrap();
        assert!(old[0].as_ref().unwrap().starts_with("one\n2\n"), "{old:?}");
        assert_eq!(old[1], None, "gone in the earlier head");
    }

    #[test]
    fn commits_with_nothing_in_common_are_diffed_as_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let (repo, earlier) = reviewed(d);
        git(d, &["checkout", "-q", "--orphan", "other"]);
        let base = commit(d, "other", &[("b.rs", Some("else\n"))]);
        let head = commit(d, "on it", &[("c.rs", Some("c\n"))]);
        let since = repo.since(&earlier, &base, &head).unwrap();
        assert_eq!((since.from.as_str(), since.left_out), (&*earlier, 0));
        assert_eq!(names(&since), ["b.rs", "c.rs"]);
    }
}
