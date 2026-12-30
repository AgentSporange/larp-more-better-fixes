//! Applies the traffic and pedestrian densities of `larp_hle::crowds` through the title's script
//! natives.
//!
//! The density natives only hold for the frame they are called in. They are issued at the first
//! script command of each frame and repeated while scripts run, because other scripts set values of
//! their own. Nothing is issued during a mission, so missions keep the densities they ask for.
//!
//! The addresses of the natives are from the Amelo32 fork of larp-more-better (GPL-3.0-or-later).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use larp_hle::crowds;

use crate::spawn_spot::{Native, call_native, float_bits};

// Handlers of the script natives in build 1.0.2.1.
const GET_FRAME_COUNT: Native = Native {
    rva: 0x3E85700,
    cells: 0,
};
/// `SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME`, and its counterparts for vehicles without a fixed
/// route and for parked ones.
const VEHICLES: [Native; 3] = [
    Native {
        rva: 0x4A92990,
        cells: 1,
    },
    Native {
        rva: 0x4A90FD0,
        cells: 1,
    },
    Native {
        rva: 0x4A908C0,
        cells: 1,
    },
];
/// `SET_PED_DENSITY_MULTIPLIER_THIS_FRAME`, and its counterpart for pedestrians in scenarios.
const PEOPLE: [Native; 2] = [
    Native {
        rva: 0x4BD8960,
        cells: 1,
    },
    Native {
        rva: 0x4BDB5E0,
        cells: 1,
    },
];

/// Calls of the hook between two repetitions within a frame.
const AGAIN_AFTER: u32 = 64;

/// The last frame in which the densities were issued, and the calls of the hook since.
static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
static CALLS: AtomicU32 = AtomicU32::new(0);
/// The values last written to the log.
static SAID: AtomicU32 = AtomicU32::new(u32::MAX);

#[inline]
pub fn active() -> bool {
    crowds::fewer()
}

/// Called from the `PLAYER_PED_ID` hook, on the title's script thread. `on_mission` is the address
/// of the title's flag for a running mission.
pub fn on_script_tick(base: usize, on_mission: usize) {
    // SAFETY: a byte of this build, in its mapped image.
    if on_mission != 0 && unsafe { (on_mission as *const u8).read_volatile() } != 0 {
        return;
    }
    // SAFETY: on the live script thread, inside one of the game's own commands.
    let Some(frame) =
        unsafe { call_native(base, GET_FRAME_COUNT, &[]) }.map(|out| u64::from(out[0] as u32))
    else {
        return;
    };
    if FRAME.swap(frame, Relaxed) != frame {
        CALLS.store(0, Relaxed);
    } else if CALLS.fetch_add(1, Relaxed) % AGAIN_AFTER != AGAIN_AFTER - 1 {
        return;
    }
    let (traffic, people) = (crowds::traffic(), crowds::people());
    for (commands, percent) in [(&VEHICLES[..], traffic), (&PEOPLE[..], people)] {
        if percent < 100 {
            for &command in commands {
                // SAFETY: as above.
                let _ =
                    unsafe { call_native(base, command, &[float_bits(percent as f32 / 100.0)]) };
            }
        }
    }
    if SAID.swap(traffic << 8 | people, Relaxed) != traffic << 8 | people {
        tracing::info!(
            "density: traffic {traffic}%, pedestrians {people}% (LARP_TRAFFIC, LARP_PEOPLE)"
        );
    }
}
