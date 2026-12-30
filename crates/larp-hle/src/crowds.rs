//! Traffic and pedestrian density in percent of the title's own: `LARP_TRAFFIC` and `LARP_PEOPLE`
//! (0 to 100; unset: the title's own), and two rows in F10. On an older processor, their simulation
//! is a large part of a frame's CPU time.
//!
//! The values are kept here, and the script hook in `apps/larp` (`crowds.rs`) applies them.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

static TRAFFIC: AtomicU32 = AtomicU32::new(100);
static PEOPLE: AtomicU32 = AtomicU32::new(100);

fn percent(value: Option<&str>) -> u32 {
    value
        .and_then(|v| v.trim().trim_end_matches('%').trim().parse().ok())
        .map_or(100, |v: u32| v.min(100))
}

/// Reads the two variables. Call before the title runs.
pub fn init() {
    let var = |name: &str| percent(std::env::var(name).ok().as_deref());
    set_traffic(var("LARP_TRAFFIC"));
    set_people(var("LARP_PEOPLE"));
}

/// Vehicles, in percent.
pub fn traffic() -> u32 {
    TRAFFIC.load(Relaxed)
}

pub fn set_traffic(percent: u32) {
    TRAFFIC.store(percent.min(100), Relaxed);
}

/// Pedestrians, in percent.
pub fn people() -> u32 {
    PEOPLE.load(Relaxed)
}

pub fn set_people(percent: u32) {
    PEOPLE.store(percent.min(100), Relaxed);
}

/// Whether either density is reduced.
#[inline]
pub fn fewer() -> bool {
    traffic() < 100 || people() < 100
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percents_are_read() {
        assert_eq!(
            [
                None,
                Some("50"),
                Some(" 0 % "),
                Some("250"),
                Some("few"),
                Some("")
            ]
            .map(percent),
            [100, 50, 0, 100, 100, 100]
        );
    }
}
