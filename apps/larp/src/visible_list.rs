//! Bounds checks for the title's list of visible instances (`LARP_VISIBLE_LIST=1`; off by default).
//!
//! The list has room for 47,500 instances and lies right before the counter that says where the
//! next one goes. The title appends to it in two places and checks the capacity in neither. The
//! first instance past the end overwrites that counter, the next one goes to an invalid address,
//! and the sort that follows runs through the title's memory. The list of the batches they come in
//! has 5,500 entries and the same defect: a job that comes later looks for a free entry in the
//! count itself and never finds one. The result is a crash in views with very many objects.
//!
//! Both functions are hooked at their entry. A single instance is dropped when there is no room,
//! and a batch (320 instances at most) is cut to the room left. What is dropped is not drawn in
//! that frame. Nothing changes as long as there is room. Build 1.0.2.1 only, and only if the code
//! matches the code analysed here.
//!
//! Ported from `instance_list.rs` of Darner by TrustNo1 (commit 3a2e403d by grosterr), which has it
//! from VODKA by skuza (pull request 96 by grosterr, on the guard of the first function by
//! sanleesam). All GPL-3.0-or-later. Here, only batches claim their entries first. Single instances
//! are appended thousands of times per frame by all threads at once, so for them one check has to
//! do; the last 256 entries are kept free for those that have checked and not appended yet.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

const SWITCH: &str = "LARP_VISIBLE_LIST";
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// `(instance) -> its slot`: push rsi, rdi, rbx; mov eax, 20h. Both callers ignore the result.
const ADD: (usize, [u8; 8]) = (0x25E_6310, [0x56, 0x57, 0x53, 0xB8, 0x20, 0x00, 0x00, 0x00]);
/// `(job, batch)`: push rsi, rdi, rbx; sub rsp, 20h. The batch's second number is its instance
/// count.
const ADD_BATCH: (usize, [u8; 7]) = (0x4F2_AAD0, [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20]);
/// Offset in the settings that a job names first: the index of the list its batch goes to.
const NEXT_AT: usize = 0x2_8578;
/// The list, and right behind it the index of its next free slot.
const LIST: usize = 0x940_BFF0;
const NEXT: usize = 0x957_F170;
const THING: usize = 32;
const MOST: usize = (NEXT - LIST) / THING;
/// The list of batches, and right behind it their count.
const BATCHES: usize = 0x93F_6820;
const BATCHES_USED: usize = 0x940_BFE0;
const MOST_BATCHES: usize = (BATCHES_USED - BATCHES) / 16;
/// More than there are threads that can append a single instance at the same moment. These last
/// slots are never claimed.
const SPARE: usize = 256;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The title's two original functions.
static ADD_AS_WAS: AtomicUsize = AtomicUsize::new(0);
static BATCH_AS_WAS: AtomicUsize = AtomicUsize::new(0);
/// Slots claimed by calls in progress.
static THINGS_CLAIMED: AtomicUsize = AtomicUsize::new(0);
static BATCHES_CLAIMED: AtomicUsize = AtomicUsize::new(0);
static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

/// Slots of a list claimed for the duration of one call. A call adds its own to `claimed` before it
/// reads how full the list is, so the last of several readers counts all the others: those that are
/// done are in the list, those in progress are here, or in both, which only errs towards dropping
/// something.
struct Claim<'a> {
    claimed: &'a AtomicUsize,
    places: usize,
}

impl<'a> Claim<'a> {
    /// Claims up to `wanted` slots of a list with room for `most`; none if it is full.
    fn take(
        claimed: &'a AtomicUsize,
        most: usize,
        wanted: usize,
        used: impl Fn() -> usize,
    ) -> Option<Self> {
        let mut places = wanted;
        while places != 0 {
            let others = claimed.fetch_add(places, Ordering::SeqCst);
            let claim = Self { claimed, places };
            let free = most.saturating_sub(used().saturating_add(others));
            if free >= places {
                return Some(claim);
            }
            drop(claim);
            places = free;
        }
        None
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.claimed.fetch_sub(self.places, Ordering::SeqCst);
    }
}

/// The number of instances in a list whose next one goes to `next`. An index outside the list (it
/// was overwritten) counts as full.
fn things(base: usize, next: usize) -> usize {
    match next.checked_sub(base + LIST) {
        Some(bytes) if bytes.is_multiple_of(THING) => bytes / THING,
        _ => MOST,
    }
}

fn used(base: usize) -> usize {
    // SAFETY: the game's number, aligned, in its mapped image; it changes it with locked
    // instructions and whole stores.
    things(
        base,
        unsafe { AtomicUsize::from_ptr((base + NEXT) as *mut usize) }.load(Ordering::SeqCst),
    )
}

/// Whether there is room for one instance, whatever else is in progress: everything that batches
/// have claimed, and one from every other thread that has checked and not appended yet.
fn room_for_one(used: usize, claimed: usize) -> bool {
    used.saturating_add(claimed).saturating_add(SPARE) <= MOST
}

#[cold]
fn left_out(n: usize) {
    let before = LEFT_OUT.fetch_add(n as u64, Ordering::Relaxed);
    let now = before + n as u64;
    // The first time, and then each time the count has doubled.
    if before == 0 || before.ilog2() != now.ilog2() {
        tracing::warn!(
            "visible list: the title's list of visible instances is full; {now} instances dropped so far ({SWITCH})"
        );
    }
}

type Add = extern "system" fn(usize) -> usize;
type AddBatch = extern "system" fn(*const usize, *mut u32) -> usize;

extern "system" fn add(thing: usize) -> usize {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the function as it was, stored before the hook could run.
    let as_was: Add = unsafe { std::mem::transmute(ADD_AS_WAS.load(Ordering::Acquire)) };
    if room_for_one(used(base), THINGS_CLAIMED.load(Ordering::SeqCst)) {
        return as_was(thing);
    }
    left_out(1);
    0
}

extern "system" fn add_batch(job: *const usize, batch: *mut u32) -> usize {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: as in `add`.
    let as_was: AddBatch = unsafe { std::mem::transmute(BATCH_AS_WAS.load(Ordering::Acquire)) };
    // SAFETY: the game's job and the batch on its stack, for this call; the function reads the same
    // numbers.
    let (next_at, found) = unsafe { (*((*job + NEXT_AT) as *const usize), *batch.add(1)) };
    if next_at != base + NEXT || found == 0 {
        return as_was(job, batch);
    }
    let one = Claim::take(&BATCHES_CLAIMED, MOST_BATCHES, 1, || {
        // SAFETY: as in `used`.
        unsafe { AtomicU32::from_ptr((base + BATCHES_USED) as *mut u32) }.load(Ordering::SeqCst)
            as usize
    });
    let room = one
        .as_ref()
        .and_then(|_| Claim::take(&THINGS_CLAIMED, MOST - SPARE, found as usize, || used(base)));
    let kept = room.as_ref().map_or(0, |r| r.places as u32);
    if kept < found {
        left_out((found - kept) as usize);
        // SAFETY: the job's own batch; the function adds as many as it says, and with none it does
        // nothing.
        unsafe { *batch.add(1) = kept };
    }
    as_was(job, batch)
}

/// Installs the hooks. Called once, before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if std::env::var(SWITCH).ok().as_deref().map(str::trim) != Some("1") {
        return;
    }
    if blake3_hex != RETAIL_BUILD {
        tracing::warn!("visible list: unsupported title build, not installed ({SWITCH})");
        return;
    }
    // SAFETY: the retail image (its hash), mapped at `base`: reads of its code.
    let same = |at: usize, code: &[u8]| unsafe { std::slice::from_raw_parts((base + at) as *const u8, code.len()) } == code;
    if !same(ADD.0, &ADD.1) || !same(ADD_BATCH.0, &ADD_BATCH.1) {
        tracing::warn!("visible list: title code does not match, not installed ({SWITCH})");
        return;
    }
    BASE.store(base, Ordering::Relaxed);
    // SAFETY: both were compared just now, are whole instructions without a relative operand and
    // not run yet; the hooks have the functions' signatures. Each works without the other.
    let put = unsafe {
        larp_loader::detour(
            base + ADD.0,
            &ADD.1,
            &[],
            add as *const () as usize,
            &ADD_AS_WAS,
        )
        .and_then(|()| {
            larp_loader::detour(
                base + ADD_BATCH.0,
                &ADD_BATCH.1,
                &[],
                add_batch as *const () as usize,
                &BATCH_AS_WAS,
            )
        })
    };
    match put {
        Ok(()) => tracing::info!(
            "visible list: limited to {MOST} instances and {MOST_BATCHES} batches ({SWITCH})"
        ),
        Err(e) => tracing::warn!("visible list: not installed: {e} ({SWITCH})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_have_the_room_the_game_sets_up() {
        assert_eq!((MOST, MOST_BATCHES), (0xB98C, 0x157C));
        assert_eq!(
            ((NEXT - LIST) % THING, (BATCHES_USED - BATCHES) % 16),
            (0, 0)
        );
    }

    #[test]
    fn a_next_place_that_is_none_of_the_lists_counts_as_full() {
        const BASE: usize = 0x7ffd_1ea4_0000;
        let first = BASE + LIST;
        assert_eq!(
            (
                things(BASE, first),
                things(BASE, first + 96),
                things(BASE, BASE + NEXT)
            ),
            (0, 3, MOST)
        );
        for next in [0, 0x2_6728_2200, first - 32, first + 1, usize::MAX] {
            assert!(things(BASE, next) >= MOST, "{next:#x}");
        }
    }

    #[test]
    fn a_claim_takes_what_is_left_and_gives_it_back() {
        let claimed = AtomicUsize::new(0);
        let take = |wanted, used| Claim::take(&claimed, 100, wanted, move || used);
        let places = |wanted, used| take(wanted, used).map(|c| c.places);
        assert_eq!(
            (places(20, 80), places(20, 81), places(20, 100)),
            (Some(20), Some(19), None)
        );
        // A batch in progress counts, even while its instances are not in the list yet.
        let (first, second) = (take(20, 70).unwrap(), take(20, 70).unwrap());
        assert_eq!((first.places, second.places), (20, 10));
        assert!(take(1, 70).is_none());
        drop((first, second));
        assert_eq!(claimed.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_single_thing_has_room_only_while_nothing_on_its_way_can_fill_the_list() {
        assert!(
            room_for_one(0, 0)
                && room_for_one(MOST - SPARE, 0)
                && room_for_one(MOST - SPARE - 320, 320)
        );
        assert!(
            !room_for_one(MOST - SPARE + 1, 0)
                && !room_for_one(MOST - SPARE, 1)
                && !room_for_one(usize::MAX, 9)
        );
    }

    /// Many threads append single instances and batches to a list with little room, as the title
    /// does: unchecked.
    #[test]
    fn no_thread_adds_past_the_end() {
        static NEXT_PLACE: AtomicUsize = AtomicUsize::new(0);
        let claimed = AtomicUsize::new(0);
        let used = || NEXT_PLACE.load(Ordering::SeqCst);
        NEXT_PLACE.store(MOST - 4000, Ordering::SeqCst);
        std::thread::scope(|s| {
            for t in 0..12 {
                let claimed = &claimed;
                s.spawn(move || {
                    for i in 0..4000usize {
                        if (i + t) % 9 == 0 {
                            if let Some(c) = Claim::take(claimed, MOST - SPARE, 320, used) {
                                NEXT_PLACE.fetch_add(c.places, Ordering::SeqCst);
                            }
                        } else if room_for_one(used(), claimed.load(Ordering::SeqCst)) {
                            if i % 64 == 0 {
                                std::thread::yield_now();
                            }
                            NEXT_PLACE.fetch_add(1, Ordering::SeqCst);
                        }
                        assert!(used() <= MOST);
                    }
                });
            }
        });
        assert!((MOST - SPARE..=MOST).contains(&used()));
    }
}
