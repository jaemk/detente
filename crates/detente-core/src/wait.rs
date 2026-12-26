//! A wait on the network that says how far it is and can be ended early (WORKSP-15). The caller
//! runs the work in [`Wait::during`]; a git command to a remote that the work runs reports its
//! progress there, and is killed when the wait is cancelled.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

thread_local! {
    static CURRENT: RefCell<Option<Wait>> = const { RefCell::new(None) };
}

/// What an ended wait's work fails with.
pub const CANCELLED: &str = "cancelled";

/// A wait, shared by who shows it and the thread that does its work.
#[derive(Clone, Default)]
pub struct Wait(Arc<Inner>);

#[derive(Default)]
struct Inner {
    progress: Mutex<Option<String>>,
    sent: AtomicBool,
    cancelled: AtomicBool,
}

impl Wait {
    /// Runs `work` as this wait's, on this thread.
    pub fn during<R>(&self, work: impl FnOnce() -> R) -> R {
        /// Puts back the wait the thread had, also when the work panics.
        struct Before(Option<Wait>);
        impl Drop for Before {
            fn drop(&mut self) {
                CURRENT.set(self.0.take());
            }
        }
        let _before = Before(CURRENT.replace(Some(self.clone())));
        work()
    }

    /// The wait whose work this thread is doing.
    pub(crate) fn current() -> Option<Wait> {
        CURRENT.with_borrow(Clone::clone)
    }

    /// How far it is (`45%, 12 MiB`), once known.
    pub fn progress(&self) -> Option<String> {
        self.said().clone()
    }

    pub(crate) fn say(&self, progress: String) {
        *self.said() = Some(progress);
    }

    /// Whether a push it runs may have reached the other side.
    pub(crate) fn sent(&self) -> bool {
        self.0.sent.load(Ordering::Relaxed)
    }

    pub(crate) fn sending(&self) {
        self.0.sent.store(true, Ordering::Relaxed);
    }

    fn said(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.0.progress.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends it: a git command it runs is killed, and it starts no other to a remote.
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Relaxed)
    }
}

/// Whether `line` is one git reports progress with (`Receiving objects:  45% (9/20)`, with
/// `remote: ` before what the other side counts), not one of an error.
pub(crate) fn is_progress(line: &str) -> bool {
    let line = line.trim_start_matches("remote: ").trim_start();
    if line.starts_with("Total ") {
        return true;
    }
    line.split_once(": ").is_some_and(|(what, rest)| {
        what.starts_with(|c: char| c.is_ascii_uppercase())
            && rest.trim_start().starts_with(|c: char| c.is_ascii_digit())
            && (rest.contains('%') || rest.contains("done"))
    })
}

/// How far the transfer in progress line `line` is: `45%`, with how much came when it says so
/// (`45%, 12 MiB`). `None` for the steps before and after it.
pub(crate) fn transferred(line: &str) -> Option<String> {
    let (what, rest) = line.split_once(": ")?;
    if !matches!(
        what,
        "Receiving objects" | "Unpacking objects" | "Writing objects"
    ) {
        return None;
    }
    let (percent, rest) = rest.trim_start().split_once('%')?;
    // `(450/1000), 12.34 MiB | 3.20 MiB/s`
    let size = rest.split_once("), ").and_then(|(_, size)| {
        let mut words = size.split_whitespace();
        let (amount, unit) = (words.next()?, words.next()?);
        let amount: f64 = amount.parse().ok()?;
        Some(format!(", {amount:.0} {}", unit.trim_end_matches(',')))
    });
    Some(format!("{percent}%{}", size.unwrap_or_default()))
}

/// Whether progress line `line` says that a push sends its objects, or did: one without any the
/// other side lacks has only the total.
pub(crate) fn sends(line: &str) -> bool {
    line.starts_with("Writing objects: ") || line.starts_with("Total ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_has_the_wait_it_works_for() {
        assert!(Wait::current().is_none());
        let (outer, inner) = (Wait::default(), Wait::default());
        outer.during(|| {
            inner.during(|| Wait::current().unwrap().say("5%".into()));
            assert_eq!(Wait::current().unwrap().progress(), None);
            let panicked = std::panic::catch_unwind(|| inner.during(|| panic!("work")));
            assert!(panicked.is_err());
            Wait::current().unwrap().cancel();
        });
        assert_eq!(inner.progress().as_deref(), Some("5%"));
        assert!(outer.is_cancelled() && !inner.is_cancelled());
        assert!(Wait::current().is_none());
    }

    #[test]
    fn progress_is_told_from_errors() {
        for line in [
            "Receiving objects:  45% (450/1000), 12.34 MiB | 3.20 MiB/s",
            "remote: Counting objects: 100% (5/5), done.",
            "remote: Enumerating objects: 5, done.",
            "Total 3 (delta 0), reused 0 (delta 0), pack-reused 0",
        ] {
            assert!(is_progress(line), "{line}");
        }
        for line in [
            "fatal: could not read from remote repository.",
            "error: 403 Forbidden",
            "ERROR: Repository not found.",
            "remote: Repository not found.",
            "",
        ] {
            assert!(!is_progress(line), "{line}");
        }
        let far = |line| transferred(line);
        assert_eq!(
            far("Receiving objects:  45% (450/1000), 12.34 MiB | 3.20 MiB/s").as_deref(),
            Some("45%, 12 MiB")
        );
        assert_eq!(
            far("Receiving objects: 100% (9/9), 1.51 KiB | 1.51 MiB/s, done.").as_deref(),
            Some("100%, 2 KiB")
        );
        assert_eq!(far("Unpacking objects:   7% (1/14)").as_deref(), Some("7%"));
        assert_eq!(far("Resolving deltas:  10% (1/10)"), None);
        assert_eq!(far("Receiving objects: soon"), None);
    }
}
