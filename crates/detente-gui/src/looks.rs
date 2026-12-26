//! When a work tree is looked at again. What follows one (a diff, the file tree's marks) reads it in
//! full only when its [`Pulse`] is another than at the last look that left nothing to do: a full look
//! takes ten git commands and more, a pulse one or two.

use std::time::{Duration, Instant};

use detente_core::pulse::Pulse;

/// How long full looks are gone by without: what a pulse does not tell of, as a setting of the
/// user's git, shows within this.
pub const SETTLED_FOR: Duration = Duration::from_secs(60);

/// The longest [`rest`].
const LONGEST: Duration = Duration::from_secs(15);

/// A look at a work tree that left nothing to do.
pub(crate) struct Settled<K> {
    pulse: Pulse,
    /// What was looked for: a look for something else has yet to be taken.
    of: K,
    at: Instant,
}

impl<K: PartialEq> Settled<K> {
    pub(crate) fn new(pulse: Pulse, of: K, at: Instant) -> Self {
        Self { pulse, of, at }
    }

    /// The pulse with which a work tree needs no other look for `of` at `now`.
    pub(crate) fn pulse_for(&self, of: &K, now: Instant) -> Option<Pulse> {
        let lasts = now.saturating_duration_since(self.at) < SETTLED_FOR;
        (lasts && self.of == *of).then(|| self.pulse.clone())
    }
}

/// How long to wait after a look that took `took`, for looks to take a sixth of the time at most:
/// `least` or more.
pub(crate) fn rest(took: Duration, least: Duration) -> Duration {
    took.saturating_mul(5).clamp(least, LONGEST.max(least))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_grows_with_what_a_look_takes() {
        let least = Duration::from_secs(2);
        let after = |ms| rest(Duration::from_millis(ms), least);
        assert_eq!(after(0), least);
        assert_eq!(after(400), least);
        assert_eq!(after(1000), Duration::from_secs(5));
        assert_eq!(after(60_000), LONGEST);
        assert_eq!(rest(Duration::ZERO, LONGEST * 2), LONGEST * 2);
    }
}
