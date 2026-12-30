//! Waits for a per-frame pool that is used before it is initialised (`LARP_START_POOL=1`; off by
//! default).
//!
//! Per-frame data comes from a few pools, each with one word that says what is free in it. The
//! title's threads do not wait for each other during start-up, so one can allocate from a pool
//! before another has set it up. The word is still 0 then, which the title takes for "out of
//! memory" and answers with a debug break (title+0x31F50): the process ends as it starts. It is a
//! race and therefore rare: 28 of 1,013 PCs that sent a report to VODKA had stopped there, all of
//! them with that 0.
//!
//! Here the thread polls until the word is set, for ten seconds at most, and then allocates again.
//! A pool that is initialised and really full is handled by the title as before.
//!
//! After Darner by TrustNo1 (commit 94172d25 by trustno1-coder), ported to VODKA (pull request 274,
//! 2bfc2617) and to Tequila by recompdev (07fdd6c9), which wait at the debug break itself. All
//! GPL-3.0-or-later.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const SWITCH: &str = "LARP_START_POOL";
const PATIENCE: Duration = Duration::from_secs(10);

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var(SWITCH).ok().as_deref().map(str::trim) == Some("1"))
}

/// Logs that the guard is on. Called once, before the title runs.
pub fn install() {
    if on() {
        tracing::info!("start pool: waits for pools that are not initialised yet ({SWITCH})");
    }
}

/// Polls every millisecond until the word is set and returns how long that took, or `None` if it
/// stayed 0.
fn wait_for(number: &AtomicU64, patience: Duration) -> Option<Duration> {
    let began = Instant::now();
    while number.load(Ordering::Acquire) == 0 {
        if began.elapsed() >= patience {
            return None;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Some(began.elapsed())
}

/// Called when an allocation returned nothing. If the pool is not initialised yet, waits for it and
/// allocates again.
#[cold]
pub fn again(pool: usize, number: &AtomicU64, ask: impl FnOnce() -> u64) -> Option<u64> {
    if number.load(Ordering::Acquire) != 0 || !on() {
        return None;
    }
    let Some(waited) = wait_for(number, PATIENCE) else {
        tracing::warn!(
            "start pool: pool {pool} was used before its initialisation and is still not ready after ten seconds ({SWITCH})"
        );
        return None;
    };
    // The word is the last thing the title writes for a pool, as far as is known. One more
    // millisecond costs nothing.
    std::thread::sleep(Duration::from_millis(1));
    tracing::warn!(
        "start pool: pool {pool} was used before its initialisation: waited {} ms ({SWITCH})",
        waited.as_millis() + 1
    );
    Some(ask())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pool_is_waited_for_and_no_longer_than_told() {
        let number = AtomicU64::new(7);
        assert!(wait_for(&number, Duration::ZERO).is_some());
        number.store(0, Ordering::Release);
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(20));
                number.store(0x0010_0000_0000_0000, Ordering::Release);
            });
            assert!(wait_for(&number, Duration::from_secs(5)).is_some());
        });
        number.store(0, Ordering::Release);
        let began = Instant::now();
        assert!(wait_for(&number, Duration::from_millis(30)).is_none());
        assert!(began.elapsed() >= Duration::from_millis(30));
    }
}
