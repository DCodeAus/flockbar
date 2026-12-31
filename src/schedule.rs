//! How often each kind of reading is taken by programs that refresh over
//! and over (the menu bar app and `flockbar --watch`).
//!
//! WHY NOT EVERYTHING, EVERY TIME
//!   Sessions are what people watch, so the process list and Claude Code's
//!   status files are read on every refresh (every 3 seconds in the menu
//!   bar app). The other readings cost more and change more slowly: on
//!   macOS the GPU, battery, heat and memory pressure each mean running a
//!   small program (`ioreg`, `pmset`, `sysctl`), and Docker's containers
//!   mean running `docker ps`. Running those every 3 seconds was most of
//!   the menu bar app's CPU (see docs/PERFORMANCE.md), so they're taken on
//!   their own, slower schedules and the last value is shown in between.
//!
//!   A one-off run (`flockbar`, `--json`, `doctor`) takes every reading
//!   fresh; none of this applies to it.
//!
//! THE SCHEDULES
//!   * Machine readings: every 15 seconds, or every 60 seconds while no AI
//!     session is running (nothing to compare them with; sessions are still
//!     looked for every refresh, so a new one shows up at once).
//!   * Docker containers: every 30 seconds.
//!   * Local model servers: their CPU and memory every refresh, but which
//!     models they have loaded every 15 seconds, asked on a background
//!     thread so a slow server never holds up the session list.

use std::time::{Duration, Instant, SystemTime};

/// Machine readings (GPU, battery, heat, memory pressure) while sessions run.
pub const MACHINE_EVERY: Duration = Duration::from_secs(15);
/// Machine readings while no AI session is running.
pub const MACHINE_EVERY_IDLE: Duration = Duration::from_secs(60);
/// Docker containers (`docker ps` and friends).
pub const DOCKER_EVERY: Duration = Duration::from_secs(30);
/// Asking local model servers which models they have loaded.
pub const MODELS_EVERY: Duration = Duration::from_secs(15);

/// More wall-clock time than this between two refreshes means the
/// computer was probably asleep (see `woke_up`).
pub const WAKE_GAP: Duration = Duration::from_secs(30);

/// Did the computer sleep (or the clock jump) since the last refresh at
/// `last` (None: this is the first)? `Instant`, which the schedules use,
/// doesn't move while a Mac sleeps, so without this the battery, GPU and
/// heat from before the sleep would be shown for up to a minute after
/// waking. The wall clock does move, so a gap of more than `WAKE_GAP` on
/// it (or a clock that went backwards) means: take every reading again.
pub fn woke_up(last: Option<SystemTime>, now: SystemTime) -> bool {
    match last {
        None => false,
        Some(t) => now.duration_since(t).map_or(true, |gap| gap > WAKE_GAP),
    }
}

/// Is a reading last taken at `last` (None: never) due again at `now`,
/// if it's taken every `every`?
pub fn due(last: Option<Instant>, every: Duration, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= every)
}

/// How often to take machine readings, given how many AI sessions there are.
pub fn machine_every(sessions: usize) -> Duration {
    if sessions == 0 {
        MACHINE_EVERY_IDLE
    } else {
        MACHINE_EVERY
    }
}

/// A reading kept between refreshes, with when it was taken.
#[derive(Debug)]
pub struct Cached<T> {
    value: Option<T>,
    taken: Option<Instant>,
}

impl<T> Default for Cached<T> {
    fn default() -> Self {
        Cached {
            value: None,
            taken: None,
        }
    }
}

impl<T> Cached<T> {
    /// The kept value, after taking a new one with `read` if it's due
    /// (or there isn't one yet).
    pub fn get(&mut self, every: Duration, now: Instant, read: impl FnOnce() -> T) -> &T {
        if due(self.taken, every, now) {
            self.value = None;
        }
        if self.value.is_none() {
            self.taken = Some(now);
        }
        self.value.get_or_insert_with(read)
    }

    /// Make the kept value due, so the next `get` takes a new one.
    pub fn expire(&mut self) {
        self.taken = None;
    }

    /// How long ago the kept value was taken (zero if never).
    pub fn age(&self, now: Instant) -> Duration {
        self.taken
            .map(|t| now.saturating_duration_since(t))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_wall_clock_gap_means_the_computer_slept() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        // First refresh: nothing to compare with.
        assert!(!woke_up(None, t0));
        // Normal refreshes, 3 s apart, or right at the limit.
        assert!(!woke_up(Some(t0), t0 + Duration::from_secs(3)));
        assert!(!woke_up(Some(t0), t0 + WAKE_GAP));
        // An hour's sleep.
        assert!(woke_up(Some(t0), t0 + Duration::from_secs(3600)));
        assert!(woke_up(Some(t0), t0 + WAKE_GAP + Duration::from_secs(1)));
        // The clock was set back.
        assert!(woke_up(Some(t0), t0 - Duration::from_secs(5)));
    }

    #[test]
    fn due_when_never_taken_or_old_enough() {
        let t0 = Instant::now();
        let every = Duration::from_secs(15);
        assert!(due(None, every, t0));
        assert!(!due(Some(t0), every, t0));
        assert!(!due(Some(t0), every, t0 + Duration::from_secs(14)));
        assert!(due(Some(t0), every, t0 + every));
        assert!(due(Some(t0), every, t0 + Duration::from_secs(90)));
        // A "last" later than "now" (shouldn't happen) isn't due, and
        // doesn't panic.
        assert!(!due(Some(t0 + every), every, t0));
    }

    #[test]
    fn slower_when_there_are_no_sessions() {
        assert_eq!(machine_every(0), MACHINE_EVERY_IDLE);
        assert_eq!(machine_every(1), MACHINE_EVERY);
        assert_eq!(machine_every(40), MACHINE_EVERY);
        // Going from none to some makes a reading taken 20 s ago due.
        let t0 = Instant::now();
        let now = t0 + Duration::from_secs(20);
        assert!(!due(Some(t0), machine_every(0), now));
        assert!(due(Some(t0), machine_every(1), now));
    }

    #[test]
    fn cached_reads_only_when_due() {
        let t0 = Instant::now();
        let every = Duration::from_secs(15);
        let mut c = Cached::default();
        let reads = std::cell::Cell::new(0);
        let read = |n| {
            reads.set(reads.get() + 1);
            n
        };
        assert_eq!(*c.get(every, t0, || read(1)), 1);
        assert_eq!(*c.get(every, t0 + Duration::from_secs(3), || read(2)), 1);
        assert_eq!(c.age(t0 + Duration::from_secs(3)), Duration::from_secs(3));
        assert_eq!(*c.get(every, t0 + Duration::from_secs(15), || read(3)), 3);
        assert_eq!(reads.get(), 2);
        // Expired: taken again at once, however recent it was.
        c.expire();
        assert_eq!(*c.get(every, t0 + Duration::from_secs(16), || read(4)), 4);
        assert_eq!(reads.get(), 3);
        assert_eq!(Cached::<u8>::default().age(t0), Duration::ZERO);
    }
}
