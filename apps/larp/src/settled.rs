//! Tells when the title has caught up with streaming, for the screenshots of a scripted flight
//! (`shot` in a route, `LARP_BENCH_ROUTE`).
//!
//! `settle` in a route is a fixed time. After it, a flight waits until no texture has been created
//! for half a second, for ten seconds at most. That says little about a screenshot: geometry of
//! buildings, finer mip levels and pipelines of what has just come into view arrive through other
//! queues, while an 8 GB card creates textures all the time. Those queues are polled here once per
//! frame:
//!
//! - the title's two lists of texture detail changes: requested, and being read;
//! - reads from disk into the title's memory: geometry, animations, collision;
//! - pipelines that were requested and are not ready yet.
//!
//! The title has caught up once each of the three was empty in at least half of the frames of the
//! last [`WINDOW`] seconds. A single late sound or texture therefore delays nothing, while a queue
//! that never drains does, for at most [`MOST`] seconds after `settle`. The log says how each wait
//! ended.

use std::collections::VecDeque;

/// The window in which the queues are observed, and the longest wait after the route's own
/// `settle`, in seconds.
const WINDOW: f32 = 2.0;
const MOST: f32 = 14.0;
/// The longest time a single frame counts for, so that a hitch is not taken for a quiet period.
const MOST_FRAME: f32 = 0.25;
const KINDS: usize = 3;
const NAMES: [&str; KINDS] = ["textures", "shapes", "pipelines"];

#[derive(Default)]
pub struct Place {
    /// The latest frames: their durations, and which queues were not empty.
    frames: VecDeque<(f32, [bool; KINDS])>,
    seconds: f32,
    waited: f32,
}

impl Place {
    fn look(&mut self, dt: f32, busy: [bool; KINDS]) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, MOST_FRAME)
        } else {
            0.0
        };
        self.frames.push_back((dt, busy));
        self.seconds += dt;
        while let Some(&(first, _)) = self.frames.front()
            && self.seconds - first >= WINDOW
        {
            self.frames.pop_front();
            self.seconds -= first;
        }
    }

    /// The share of time each queue was empty, 0 to 1.
    fn idle(&self) -> [f32; KINDS] {
        std::array::from_fn(|kind| {
            let idle: f32 = self.frames.iter().filter(|f| !f.1[kind]).map(|f| f.0).sum();
            if self.seconds > 0.0 {
                idle / self.seconds
            } else {
                0.0
            }
        })
    }

    /// Adds a frame of `dt` seconds. Returns `Some` once the screenshot can be taken: whether
    /// everything is there.
    fn ready(&mut self, dt: f32, settled: bool, busy: [bool; KINDS]) -> Option<bool> {
        self.look(dt, busy);
        if !settled {
            return None;
        }
        self.waited += dt.clamp(0.0, MOST_FRAME);
        let there = self.seconds >= WINDOW * 0.9 && self.idle().iter().all(|&share| share >= 0.5);
        (there || self.waited >= MOST).then_some(there)
    }

    /// Called once per frame while the camera stands where the part `name` of a flight begins;
    /// `settled` once the route's own wait is over. Returns whether the part begins now.
    pub fn go(&mut self, base: usize, dt: f32, settled: bool, name: &str) -> bool {
        let Some(there) = self.ready(dt, settled, busy(base)) else {
            return false;
        };
        let idle: Vec<String> = NAMES
            .iter()
            .zip(self.idle())
            .map(|(name, share)| format!("{name} {:.0}%", share * 100.0))
            .collect();
        let how = if there {
            "all of it is there"
        } else {
            "still loading, and taken all the same"
        };
        tracing::info!(
            "flight: screenshot '{name}': {how}, {:.1} s after the route's settle time (queues empty: {})",
            self.waited,
            idle.join(", ")
        );
        true
    }
}

/// Which queues are not empty now.
fn busy(base: usize) -> [bool; KINDS] {
    let textures = crate::mips::AT.get().is_some_and(|at| {
        let lists = [at.m.globals.jobs_pending, at.m.globals.jobs_reading];
        // SAFETY: two pointers of the game's in its mapped image, which are only compared with
        // null.
        at.base == base
            && lists
                .iter()
                .any(|list| unsafe { ((base + list) as *const usize).read_volatile() } != 0)
    });
    [
        textures,
        larp_hle::modules::dstorage::destination_in_flight(0, usize::MAX),
        larp_gpu::drive::pipelines_waiting() != 0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [bool; KINDS] = [false; KINDS];
    const FRAME: f32 = 0.05;

    /// How long after `settle` (here 8 s) the screenshot is taken, and whether everything was
    /// there.
    fn wait(busy: impl Fn(f32) -> [bool; KINDS]) -> (f32, bool) {
        let mut place = Place::default();
        for frame in 0..1000 {
            let t = frame as f32 * FRAME;
            if let Some(there) = place.ready(FRAME, t >= 8.0, busy(t)) {
                return (t - 8.0, there);
            }
        }
        panic!("no picture at all");
    }

    #[test]
    fn a_quiet_place_is_taken_at_once_and_a_busy_one_when_it_is_quiet() {
        assert!(matches!(wait(|_| NONE), (w, true) if w < 0.1));
        // Geometry is read until 11 s: one second later, half of the last two seconds has been
        // quiet.
        let (waited, there) = wait(|t| [false, t < 11.0, false]);
        assert!(there && (3.9..4.2).contains(&waited), "{waited}");
        // One frame in three has a pending texture, as with textures that come and go: it does not
        // get better than that.
        assert!(
            matches!(wait(|t| [(t / FRAME) as u32 % 3 == 0, false, false]), (w, true) if w < 0.1)
        );
    }

    #[test]
    fn a_queue_that_never_empties_ends_at_the_longest_wait() {
        for kind in 0..KINDS {
            let (waited, there) = wait(|_| std::array::from_fn(|k| k == kind));
            assert!(
                !there && (MOST - 0.2..MOST + 0.2).contains(&waited),
                "{waited}"
            );
        }
    }

    #[test]
    fn a_hitch_is_not_a_quiet_time() {
        let mut place = Place::default();
        for _ in 0..60 {
            place.look(FRAME, [true, false, false]);
        }
        place.look(30.0, NONE);
        place.look(f32::NAN, NONE);
        assert!(place.idle()[0] < 0.2, "{:?}", place.idle());
    }
}
