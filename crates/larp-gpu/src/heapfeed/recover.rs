//! Restores the fast path for draw constants after a shader that this layer does not know
//! (`LARP_CONSTANTS_RECOVER=<flips>`; off by default).
//!
//! The title's draws read their constants straight from CPU memory as long as no shader can have
//! written to them. A compute shader that is given the whole heap as writable could have. The layer
//! knows 27 that stay clear of the constants, and after any other it stopped trusting the CPU's
//! copy for good: from then on the constants of every draw were copied on the GPU until the title
//! was restarted. Explosions bring at least one such shader (issue #984).
//!
//! With the switch, trust returns that many flips after the last such shader. Until then the layer
//! is as careful as before. The pool of the title's transient constants stays trusted meanwhile: it
//! is only accepted where the title created it as read-only for the GPU, so no shader can write to
//! it. A store that is known to hit constants, and a pool that has moved, still end the trust for
//! good. Unset or `0`: as before.
//!
//! With the switch on, the shader that lights the surroundings of fires and explosions ([`FIRE`])
//! counts among the known ones. Two contributors to LMB treat it that way (pull request #1142 and
//! the fork of brunofgmag), so nothing slows down while something burns.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

const SWITCH: &str = "LARP_CONSTANTS_RECOVER";
const MOST: u32 = 100_000;
/// Index of the title's transient constants among the pools.
const READ_ONLY: u8 = 1;
/// Writes the light volumes of fires, not constants.
const FIRE: &str = "[compute e99d19aac5b0bcb4]";
/// Flips after which a shader that keeps coming is logged.
const LONG: u32 = 1800;

fn flips_of(value: Option<&str>) -> u32 {
    value
        .and_then(|v| v.trim().parse().ok())
        .map_or(0, |n: u32| n.min(MOST))
}

/// Flips until trust returns; 0: never.
pub(super) fn flips() -> u32 {
    static FLIPS: OnceLock<u32> = OnceLock::new();
    *FLIPS.get_or_init(|| {
        let flips = flips_of(std::env::var(SWITCH).ok().as_deref());
        if flips != 0 {
            tracing::info!("cpu constants: the fast path returns {flips} flips after a shader that could have written them ({SWITCH})");
        }
        flips
    })
}

/// Whether `pipeline` is known here to stay clear of the constants.
pub(super) fn known(pipeline: &str) -> bool {
    pipeline == FIRE && flips() != 0
}

#[derive(Default)]
struct State {
    /// Flips until the pools in `held` are trusted again.
    left: u32,
    /// Pools that are not trusted for now, and those that never will be again.
    held: u8,
    gone: u8,
    /// For how many flips that has been so, and how often it has happened.
    lasts: u32,
    times: u32,
}

/// The result of a flip.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Flip {
    Nothing,
    /// Trusted again: the number of flips without trust, and how often that has happened.
    Back {
        flips: u32,
        times: u32,
    },
    /// The shader keeps being dispatched.
    Long,
}

pub(super) struct Recover {
    state: Mutex<State>,
    /// A copy of `held`, so that a flip without work takes no lock.
    waits: AtomicU8,
}

impl Recover {
    pub(super) const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                left: 0,
                held: 0,
                gone: 0,
                lasts: 0,
                times: 0,
            }),
            waits: AtomicU8::new(0),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A shader could have written to `pools`: they are not trusted until `flips` more have passed
    /// without one.
    pub(super) fn hold(&self, pools: u8, flips: u32, out: &[AtomicBool]) {
        let mut s = self.state();
        let pools = pools & !READ_ONLY & !s.gone;
        if pools == 0 {
            return;
        }
        if s.held == 0 {
            (s.lasts, s.times) = (0, s.times.saturating_add(1));
        }
        (s.left, s.held) = (flips, s.held | pools);
        set(pools, out, true);
        self.waits.store(s.held, Ordering::Release);
    }

    /// `pool` is never trusted again.
    pub(super) fn gone(&self, pool: usize) {
        let mut s = self.state();
        s.gone |= 1 << pool;
        s.held &= !s.gone;
        self.waits.store(s.held, Ordering::Release);
    }

    pub(super) fn flipped(&self, out: &[AtomicBool]) -> Flip {
        if self.waits.load(Ordering::Acquire) == 0 {
            return Flip::Nothing;
        }
        let mut s = self.state();
        if s.held == 0 {
            // Another thread has ended the trust in all of them for good since.
            return Flip::Nothing;
        }
        s.lasts = s.lasts.saturating_add(1);
        s.left = s.left.saturating_sub(1);
        if s.left == 0 {
            set(std::mem::take(&mut s.held), out, false);
            self.waits.store(0, Ordering::Release);
            Flip::Back {
                flips: s.lasts,
                times: s.times,
            }
        } else if s.lasts == LONG {
            Flip::Long
        } else {
            Flip::Nothing
        }
    }
}

fn set(pools: u8, out: &[AtomicBool], value: bool) {
    for (slot, out) in out.iter().enumerate() {
        if pools >> slot & 1 != 0 {
            out.store(value, Ordering::Relaxed);
        }
    }
}

/// Call once per flip.
pub(super) fn flip(recover: &Recover, out: &[AtomicBool]) {
    if flips() == 0 {
        return;
    }
    match recover.flipped(out) {
        Flip::Nothing => {}
        Flip::Back { flips, times } if times <= 20 || times % 100 == 0 => {
            tracing::info!(
                "cpu constants: the fast path is back after {flips} flips, {times} so far ({SWITCH})"
            );
        }
        Flip::Back { .. } => {}
        Flip::Long => tracing::warn!(
            "cpu constants: on the slow path for {LONG} flips, as the shader keeps coming ({SWITCH})"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POOLS: usize = 8;

    fn pools() -> [AtomicBool; POOLS] {
        [const { AtomicBool::new(false) }; POOLS]
    }

    fn out(pools: &[AtomicBool]) -> u8 {
        pools.iter().enumerate().fold(0, |mask, (slot, out)| {
            mask | u8::from(out.load(Ordering::Relaxed)) << slot
        })
    }

    #[test]
    fn only_a_number_switches_it_on() {
        assert_eq!(
            [
                None,
                Some(""),
                Some("0"),
                Some("off"),
                Some("-3"),
                Some(" 60 "),
                Some("999999")
            ]
            .map(flips_of),
            [0, 0, 0, 0, 0, 60, MOST]
        );
    }

    #[test]
    fn the_trust_comes_back_after_the_last_shader() {
        let (recover, pools) = (Recover::new(), pools());
        assert_eq!(recover.flipped(&pools), Flip::Nothing);
        recover.hold(0b1111, 3, &pools);
        assert_eq!(
            out(&pools),
            0b1110,
            "the pool that no shader can write to stays"
        );
        assert_eq!(recover.flipped(&pools), Flip::Nothing);
        assert_eq!(recover.flipped(&pools), Flip::Nothing);
        recover.hold(0b1_0001, 3, &pools);
        assert_eq!(
            out(&pools),
            0b1_1110,
            "another one starts the wait anew, for all of them"
        );
        assert_eq!(
            [(); 2].map(|()| recover.flipped(&pools)),
            [Flip::Nothing, Flip::Nothing]
        );
        assert_eq!(out(&pools), 0b1_1110);
        assert_eq!(recover.flipped(&pools), Flip::Back { flips: 5, times: 1 });
        assert_eq!(out(&pools), 0);
        assert_eq!(recover.flipped(&pools), Flip::Nothing);
        recover.hold(0b10, 1, &pools);
        assert_eq!(recover.flipped(&pools), Flip::Back { flips: 1, times: 2 });
    }

    #[test]
    fn what_is_gone_for_good_stays_so() {
        let (recover, pools) = (Recover::new(), pools());
        recover.hold(0b110, 2, &pools);
        recover.gone(1);
        pools[1].store(true, Ordering::Relaxed);
        assert_eq!(
            [(); 2].map(|()| recover.flipped(&pools)),
            [Flip::Nothing, Flip::Back { flips: 2, times: 1 }]
        );
        assert_eq!(out(&pools), 0b10);
        recover.hold(0b10, 2, &pools);
        assert_eq!(
            (recover.flipped(&pools), out(&pools)),
            (Flip::Nothing, 0b10),
            "nothing to wait for"
        );
        recover.gone(2);
        recover.hold(0b100, 1, &pools);
        assert_eq!(recover.flipped(&pools), Flip::Nothing);
        // It can happen between the two checks of a flip.
        recover.waits.store(0b100, Ordering::Release);
        assert_eq!(recover.flipped(&pools), Flip::Nothing, "nothing came back");
    }

    #[test]
    fn the_pool_that_no_shader_can_write_to_is_never_held() {
        let (recover, pools) = (Recover::new(), pools());
        recover.hold(1, 5, &pools);
        assert_eq!((out(&pools), recover.flipped(&pools)), (0, Flip::Nothing));
    }

    #[test]
    fn a_shader_that_keeps_coming_is_said_once() {
        let (recover, pools) = (Recover::new(), pools());
        let mut long = 0;
        for _ in 0..3 * LONG {
            recover.hold(0b10, 2, &pools);
            long += u32::from(recover.flipped(&pools) == Flip::Long);
        }
        assert_eq!((long, out(&pools)), (1, 0b10));
    }

    #[test]
    fn threads_that_report_at_once_leave_nothing_behind() {
        let (recover, pools) = (Recover::new(), pools());
        std::thread::scope(|s| {
            for slot in 1..POOLS {
                let (recover, pools) = (&recover, &pools);
                s.spawn(move || (0..2000).for_each(|_| recover.hold(1 << slot, 2, pools)));
            }
            s.spawn(|| (0..2000).for_each(|_| drop(recover.flipped(&pools))));
        });
        assert!(
            [(); 3]
                .map(|()| recover.flipped(&pools))
                .iter()
                .any(|f| matches!(f, Flip::Back { .. }))
                || out(&pools) == 0
        );
        assert_eq!((out(&pools), recover.flipped(&pools)), (0, Flip::Nothing));
    }
}
