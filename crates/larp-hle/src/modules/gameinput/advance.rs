//! Passes the title's first screen, "Play (Cross button)", in an unattended scripted flight.
//!
//! `LARP_TEST_ADVANCE=1`, and only together with `LARP_BENCH_ROUTE`: while such a flight waits for
//! the world, Cross (A) is pressed for a fifth of a second every two seconds, on every connected
//! controller, or as Enter where there is none. LMB reads controllers whichever window has the
//! focus, and this is added after that, so the title does not need it. Nothing is pressed while LMB
//! itself keeps input from the title (its own menu, or the shader compilation at start), and never
//! again once the flight has reported that the world is visible. If the title looks as if it were
//! being played already, it gets [`PLAYING`] first: either the world is about to appear, or the
//! first screen only looks that way. Without both variables, nothing here runs.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use super::{A, KeyState, PADS, PadState};

/// Interval and duration of a press, ms.
const EVERY: u64 = 2000;
const HELD: u64 = 200;
/// How long the title has to look as if it were being played before the button is pressed there
/// too, ms.
const PLAYING: u64 = 10_000;
/// Enter: its key and its scan code.
const ENTER: (u8, u32) = (0x0D, 0x1C);

static WAITING: AtomicBool = AtomicBool::new(false);
/// When the title last began to accept input, and to look as if it were being played, ms since the
/// start; 0 while it does not.
static SINCE: AtomicU64 = AtomicU64::new(0);
static PLAYED_SINCE: AtomicU64 = AtomicU64::new(0);
static PRESSED: AtomicU64 = AtomicU64::new(0);

fn wanted(advance: Option<&str>, route: Option<&str>) -> bool {
    advance.map(str::trim) == Some("1") && route.is_some_and(|route| !route.trim().is_empty())
}

/// Called when a scripted flight starts to wait for the world.
pub fn wait_for_world() {
    let var = |name: &str| std::env::var(name).ok();
    WAITING.store(
        wanted(
            var("LARP_TEST_ADVANCE").as_deref(),
            var("LARP_BENCH_ROUTE").as_deref(),
        ),
        Relaxed,
    );
}

/// Called when the world is visible, or the flight is over.
pub fn world_shows() {
    if WAITING.swap(false, Relaxed) {
        tracing::info!(
            "flight: in the world, after Cross was pressed {} times by itself (LARP_TEST_ADVANCE)",
            PRESSED.load(Relaxed)
        );
    }
}

/// Whether the button is down at `now` (ms) if the title has accepted input since `since`: first
/// after one interval.
fn down(since: u64, now: u64) -> bool {
    let at = now.saturating_sub(since);
    at >= EVERY && at % EVERY < HELD
}

/// Adds the press to the controller and keyboard state that the title reads.
pub(super) fn add(pads: &mut [Option<PadState>; PADS], keys: &mut Vec<KeyState>, blocked: bool) {
    if !WAITING.load(Relaxed) {
        return;
    }
    static START: OnceLock<Instant> = OnceLock::new();
    let now = START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1;
    let played = crate::mousehook::pause_state() == larp_ingame_ui::GamePauseState::Playing;
    press(
        pads,
        keys,
        may(&SINCE, &PLAYED_SINCE, blocked, played, now),
        now,
    );
}

/// Since when the button may be pressed; `None` while it may not.
fn may(
    since: &AtomicU64,
    played_since: &AtomicU64,
    blocked: bool,
    played: bool,
    now: u64,
) -> Option<u64> {
    let begin = |at: &AtomicU64, on: bool| match (on, at.load(Relaxed)) {
        (true, 0) => {
            at.store(now, Relaxed);
            now
        }
        (true, was) => was,
        (false, _) => {
            at.store(0, Relaxed);
            0
        }
    };
    let (since, played_since) = (
        begin(since, !blocked),
        begin(played_since, !blocked && played),
    );
    (!blocked && (!played || now - played_since >= PLAYING)).then_some(since)
}

fn press(
    pads: &mut [Option<PadState>; PADS],
    keys: &mut Vec<KeyState>,
    since: Option<u64>,
    now: u64,
) {
    static WAS_DOWN: AtomicBool = AtomicBool::new(false);
    let down = since.is_some_and(|since| down(since, now));
    if !WAS_DOWN.swap(down, Relaxed) && down {
        let n = PRESSED.fetch_add(1, Relaxed) + 1;
        if n == 1 || n % 10 == 0 {
            tracing::info!(
                "flight: Cross is pressed at the game's first screen, {n} times so far (LARP_TEST_ADVANCE)"
            );
        }
    }
    if !down {
        return;
    }
    let mut pressed = false;
    for pad in pads.iter_mut().flatten() {
        pad.buttons |= A;
        pressed = true;
    }
    if !pressed && !keys.iter().any(|key| key.virtual_key == ENTER.0) {
        keys.push(KeyState {
            scan_code: ENTER.1,
            virtual_key: ENTER.0,
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_flight_that_asks_for_it() {
        assert!(wanted(Some("1"), Some("C:\\flight.txt")));
        for (advance, route) in [
            (None, Some("a")),
            (Some("0"), Some("a")),
            (Some("1"), None),
            (Some("1"), Some("  ")),
        ] {
            assert!(!wanted(advance, route), "{advance:?} {route:?}");
        }
    }

    #[test]
    fn a_short_press_every_two_seconds_and_none_at_once() {
        let presses = |from: u64, to: u64| {
            (from..to)
                .filter(|&now| down(1000, now) && !down(1000, now - 1))
                .count()
        };
        assert_eq!((presses(1000, 2999), presses(1000, 11_000)), (0, 4));
        assert_eq!(
            (3000..3500).filter(|&now| down(1000, now)).count() as u64,
            HELD
        );
    }

    #[test]
    fn not_while_input_is_kept_back_and_later_where_the_game_looks_played() {
        let (since, played) = (AtomicU64::new(0), AtomicU64::new(0));
        let may = |blocked, playing, now| super::may(&since, &played, blocked, playing, now);
        assert_eq!(may(true, false, 500), None);
        assert_eq!(
            (may(false, false, 1000), may(false, false, 9000)),
            (Some(1000), Some(1000))
        );
        // A shader compilation in between restarts the interval.
        assert_eq!(
            (may(true, false, 9500), may(false, false, 10_000)),
            (None, Some(10_000))
        );
        // The world is loaded and about to appear.
        assert_eq!(
            (
                may(false, true, 20_000),
                may(false, true, 29_999),
                may(false, true, 30_000)
            ),
            (None, None, Some(10_000))
        );
        assert_eq!(
            (may(false, false, 31_000), may(false, true, 32_000)),
            (Some(10_000), None)
        );
    }

    #[test]
    fn a_controller_gets_the_button_and_enter_stands_in_for_one() {
        let (mut pads, mut keys): ([Option<PadState>; PADS], _) =
            (std::array::from_fn(|_| None), Vec::new());
        press(&mut pads, &mut keys, Some(1), 2100);
        assert_eq!(
            (
                pads.iter().flatten().count(),
                keys.len(),
                keys[0].virtual_key
            ),
            (0, 1, 0x0D)
        );
        keys.clear();
        pads[1] = Some(PadState {
            buttons: 0,
            left_x: 0.25,
            ..Default::default()
        });
        press(&mut pads, &mut keys, Some(1), 2100);
        assert_eq!(
            (pads[1].map(|p| (p.buttons, p.left_x)), pads[0], keys.len()),
            (Some((A, 0.25)), None, 0)
        );
        pads[1] = Some(PadState::default());
        press(&mut pads, &mut keys, Some(1), 3000);
        press(&mut pads, &mut keys, None, 2100);
        assert_eq!(pads[1], Some(PadState::default()));
    }
}
