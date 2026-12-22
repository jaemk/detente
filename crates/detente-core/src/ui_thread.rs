//! What may wait on the network, or on another program, does not run on the thread that draws
//! the window: it would freeze until that is done.

use std::sync::OnceLock;
use std::thread::ThreadId;

static UI: OnceLock<ThreadId> = OnceLock::new();

/// Has [`waits`] refuse this thread: the app says which one draws. A program without windows
/// names none.
pub fn claim() {
    let _ = UI.set(std::thread::current().id());
}

/// Whether this is the thread that draws.
pub(crate) fn is_current() -> bool {
    UI.get() == Some(&std::thread::current().id())
}

/// Called where `what` (e.g. "a request to GitHub") starts, which is a mistake on the thread
/// that draws: debug builds panic there.
pub(crate) fn waits(what: &str) {
    debug_assert!(!is_current(), "{what} on the UI thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_claimed_thread_is_refused() {
        // Its own thread, as the claim lasts for the whole test program.
        let claimed = std::thread::spawn(|| {
            claim();
            std::panic::catch_unwind(|| waits("a request")).is_err()
        });
        assert_eq!(claimed.join().unwrap(), cfg!(debug_assertions));
        waits("a request");
        std::thread::spawn(claim).join().unwrap();
        assert!(!is_current());
    }
}
