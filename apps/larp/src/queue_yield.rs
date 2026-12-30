//! Adds a back-off to the spin wait of the title's multi-producer queue (`LARP_QUEUE_PUT_YIELD=1`;
//! off by default).
//!
//! The title's put (title+0x2425D0) claims a slot with one counter (`queue+0x12`), writes its
//! entry, and then publishes the slots in order with a second counter (`queue+0x14`). Until the
//! slot before its own is published, a thread retries without a pause. If the thread ahead has been
//! preempted, the others keep all cores busy without doing any work, and on a processor with few
//! cores the frame can stall for a third of a second. With the switch on, the wait first pauses,
//! then yields its core, then sleeps until its slot is due. The slots, their order and the entries
//! are the title's own, and a put that does not have to wait is as fast as before.
//!
//! Ported from `queue_put.rs` of clancy-larp by ka1qux and contributors (GPL-3.0-or-later),
//! <https://github.com/ka1qux/clancy-larp>.

use std::sync::atomic::Ordering::{Relaxed, SeqCst};
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64};
use std::time::Instant;

const SWITCH: &str = "LARP_QUEUE_PUT_YIELD";
/// BLAKE3 hash of the only build these addresses apply to.
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
/// The wait: `mov eax, edi; lock cmpxchg [rsi+14h], dx; jne` back to its start.
const WAIT: usize = 0x24_26C3;
const WAIT_BYTES: [u8; 10] = [0x89, 0xF8, 0x66, 0xF0, 0x0F, 0xB1, 0x56, 0x14, 0x75, 0xF6];
/// The code around it: the entry of the put, its test for a full queue, and its epilogue.
const AROUND: [(usize, &[u8]); 3] = [
    (
        0x24_25D0,
        &[0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x20],
    ),
    (
        0x24_26B9,
        &[0x0F, 0xB7, 0x46, 0x10, 0x66, 0x39, 0xD0, 0x75, 0x01, 0xCC],
    ),
    (
        WAIT + WAIT_BYTES.len(),
        &[
            0x48, 0x83, 0xC4, 0x20, 0x5B, 0x5D, 0x5F, 0x5E, 0x41, 0x5E, 0xC3,
        ],
    ),
];

/// Retries with a pause between them, then retries that yield the core, before the thread sleeps.
const PAUSES: u32 = 64;
const YIELDS: u32 = 16;
/// The longest a thread sleeps without being woken, ms: only for a counter that other code
/// advances.
const NAP_MS: u32 = 2;

/// Sleeps while `*at` is `was`, for `most` ms at most.
#[cfg(windows)]
fn sleep_while(at: &AtomicU32, was: u32, most: u32) {
    // SAFETY: both addresses are of live 4-byte values, and the call only reads them.
    unsafe {
        windows_sys::Win32::System::Threading::WaitOnAddress(
            at.as_ptr().cast(),
            (&raw const was).cast(),
            4,
            most,
        )
    };
}

#[cfg(windows)]
fn wake_all(at: &AtomicU32) {
    // SAFETY: the address of a static.
    unsafe { windows_sys::Win32::System::Threading::WakeByAddressAll(at.as_ptr().cast()) };
}

/// Substitute for tests on other systems.
#[cfg(not(windows))]
fn sleep_while(at: &AtomicU32, was: u32, most: u32) {
    let began = Instant::now();
    while at.load(SeqCst) == was && began.elapsed().as_millis() < u128::from(most) {
        std::thread::yield_now();
    }
}

#[cfg(not(windows))]
fn wake_all(_: &AtomicU32) {}

/// Where threads sleep until the slot they wait for is published.
#[repr(align(64))]
struct Bed {
    /// Incremented with each wake.
    call: AtomicU32,
    /// Threads sleeping here, or about to.
    taken: AtomicU32,
}

static BEDS: [Bed; 256] = [const {
    Bed {
        call: AtomicU32::new(0),
        taken: AtomicU32::new(0),
    }
}; 256];

/// The bed for one slot of one queue. Two slots that share a bed only check again when it is not
/// their turn.
fn bed(counter: &AtomicU16, place: u16) -> &'static Bed {
    let queue = counter.as_ptr() as usize;
    &BEDS[((queue >> 4) ^ (queue >> 12)).wrapping_add(usize::from(place)) % BEDS.len()]
}

fn sleep_until(counter: &AtomicU16, place: u16) {
    let bed = bed(counter, place);
    // Registered before the counter is read again: whoever publishes the slot either sees this
    // thread here, or its store was seen by the read.
    bed.taken.fetch_add(1, SeqCst);
    let call = bed.call.load(SeqCst);
    if counter.load(SeqCst) != place {
        sleep_while(&bed.call, call, NAP_MS);
    }
    bed.taken.fetch_sub(1, SeqCst);
}

static SLEPT: AtomicU64 = AtomicU64::new(0);
static LONGEST_US: AtomicU64 = AtomicU64::new(0);

/// Replaces the wait: `counter` is the queue's second counter, `mine` the slot before this
/// thread's, and `next` its own.
extern "win64" fn open_in_turn(counter: usize, mine: u32, next: u32) {
    // SAFETY: the 16-bit counter that the title's own locked exchange changes.
    let counter = unsafe { &*(counter as *const AtomicU16) };
    let (mine, next) = (mine as u16, next as u16);
    let mut tries = 0u32;
    let mut began = None;
    while counter
        .compare_exchange(mine, next, SeqCst, SeqCst)
        .is_err()
    {
        match tries {
            0..PAUSES => std::hint::spin_loop(),
            PAUSES.. if tries < PAUSES + YIELDS => std::thread::yield_now(),
            _ => {
                began.get_or_insert_with(Instant::now);
                sleep_until(counter, mine);
            }
        }
        tries = tries.saturating_add(1);
    }
    let bed = bed(counter, next);
    if bed.taken.load(SeqCst) != 0 {
        bed.call.fetch_add(1, SeqCst);
        wake_all(&bed.call);
    }
    if let Some(began) = began {
        let us = began.elapsed().as_micros() as u64;
        let times = SLEPT.fetch_add(1, Relaxed) + 1;
        let longest = LONGEST_US.fetch_max(us, Relaxed).max(us);
        if times.is_power_of_two() {
            tracing::info!(
                "queue put: {times} waits long enough to sleep so far, the longest {:.2} ms ({SWITCH})",
                longest as f64 / 1000.0
            );
        }
    }
}

/// The stub that is called in place of the wait. The put ends right after it, so nothing else has
/// to be preserved.
fn stub() -> Vec<u8> {
    let mut code = vec![
        0x44, 0x0F, 0xB7, 0xC2, // movzx r8d, dx
        0x0F, 0xB7, 0xD7, // movzx edx, di
        0x48, 0x8D, 0x4E, 0x14, // lea rcx, [rsi+14h]
        0x48, 0x83, 0xEC, 0x28, // sub rsp, 28h
        0x48, 0xB8, // mov rax, open_in_turn
    ];
    code.extend_from_slice(&(open_in_turn as *const () as u64).to_le_bytes());
    code.extend_from_slice(&[
        0xFF, 0xD0, // call rax
        0x48, 0x83, 0xC4, 0x28, // add rsp, 28h
        0x89, 0xF8, // mov eax, edi
        0xC3, // ret
    ]);
    code
}

/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !std::env::var(SWITCH).is_ok_and(|v| v.trim() == "1") || blake3_hex != RETAIL_BUILD {
        return;
    }
    for (at, bytes) in AROUND {
        // SAFETY: this exact build, mapped at `base`.
        if unsafe { std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) } != bytes {
            tracing::warn!(
                "queue put: title code does not match at title+{at:#x}, not installed ({SWITCH})"
            );
            return;
        }
    }
    // SAFETY: ten bytes of this build, whole instructions that are entered only at their first.
    // They are compared before anything is written, and no title code runs yet.
    match unsafe { larp_loader::call_stub(base + WAIT, &WAIT_BYTES, &stub()) } {
        Ok(()) => tracing::info!("queue put: back-off installed ({SWITCH})"),
        Err(e) => tracing::warn!("queue put: not patched at title+{WAIT:#x}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_places_open_in_their_order_whoever_puts() {
        let (taken, open) = (AtomicU16::new(65_000), AtomicU16::new(65_000));
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..2_000 {
                        let mine = taken.fetch_add(1, SeqCst);
                        open_in_turn(
                            &open as *const AtomicU16 as usize,
                            u32::from(mine),
                            u32::from(mine.wrapping_add(1)),
                        );
                    }
                });
            }
        });
        assert_eq!(
            open.load(SeqCst),
            65_000u16.wrapping_add(16_000),
            "also past the end of 16 bits"
        );
    }

    #[test]
    fn a_thread_that_sleeps_goes_on_once_its_place_is_open() {
        let open = AtomicU16::new(0);
        std::thread::scope(|s| {
            let (sent, done) = std::sync::mpsc::channel();
            let counter = &open;
            s.spawn(move || {
                open_in_turn(counter as *const AtomicU16 as usize, 1, 2);
                sent.send(()).unwrap();
            });
            assert!(
                done.recv_timeout(std::time::Duration::from_millis(60))
                    .is_err(),
                "it waits for the one ahead"
            );
            open_in_turn(counter as *const AtomicU16 as usize, 0, 1);
            done.recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
        });
        assert_eq!(open.load(SeqCst), 2);
        assert!(SLEPT.load(Relaxed) > 0 && BEDS.iter().all(|b| b.taken.load(SeqCst) == 0));
    }

    #[test]
    fn the_places_in_the_title_fit_together() {
        let [(entry, _), (full, test), (out, _)] = AROUND;
        assert!(entry < full && full + test.len() == WAIT && WAIT + WAIT_BYTES.len() == out);
        assert_eq!((stub().len(), stub().last()), (34, Some(&0xC3)));
    }
}
