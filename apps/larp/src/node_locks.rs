//! Releases the node lock of an animation step that is cancelled between its two halves
//! (`LARP_NODE_LOCKS=1`; off by default).
//!
//! Characters are animated by tasks that work on nodes. A step of such a task has two halves: the
//! first acquires the node's lock and returns with it held, the second releases it. A step can
//! yield in between, and the lock then stays held from one turn of its job to the next. The driver
//! of the steps and both halves first query whether the task is to be skipped by now (its network
//! is gone, or physics moves its body) and return "finished" at once if so. Another thread can
//! change that answer while a step is under way. The job then ends without releasing the lock: the
//! next job that needs the node blocks for good, the frame never completes, and the title's
//! watchdog ends the process about half a minute later. In the opposite case, a second half without
//! its first releases a lock that nobody acquired, and from then on two threads can enter the node.
//!
//! The three call sites of that query therefore record which steps hold their lock. A step that is
//! skipped while it holds the lock releases it. A second half whose step does not hold the lock
//! acquires it first. Every other answer is passed on unchanged. Build 1.0.2.1 only, and only if
//! all three calls match.
//!
//! Ported from Tequila by recompdev (`hooks/node_lock.rs`, commit 41e52f4f, GPL-3.0-or-later),
//! whose author recorded the freeze once in 36 minutes of play.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const SWITCH: &str = "LARP_NODE_LOCKS";
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// Whether the task is to be skipped: `(the node's +0x20, its +0x28)`.
const ASK: usize = 0x50E_49A0;
/// Wakes threads that sleep on a lock. Returns 0 if the lock had changed; the caller's copy of it
/// is then up to date.
const WAKE: usize = 0x62D0;

/// The calls of [`ASK`]: in the driver of the steps, and at the start of the two kinds of halves.
const DRIVER: (usize, [u8; 5]) = (0x50E_477F, [0xE8, 0x1C, 0x02, 0x00, 0x00]);
const TIMED: (usize, [u8; 5]) = (0x21_7E36, [0xE8, 0x65, 0xCB, 0xEC, 0x04]);
const UNTIMED: (usize, [u8; 5]) = (0x50E_4B88, [0xE8, 0x13, 0xFE, 0xFF, 0xFF]);

/// Offsets in a task: its node, and the state of its steps.
const TASK_NODE: usize = 0x50;
const TASK_STATE: usize = 0x60;
/// Offset of the lock in a node. The upper half is a signed count (1: free, 0: held, -n: held with
/// n threads sleeping on it), the lower half belongs to the title.
const NODE_LOCK: usize = 0x8;
const ONE: u64 = 1 << 32;

/// How long a second half waits for a lock that its step has lost. The title holds it for
/// microseconds.
const PATIENCE: Duration = Duration::from_millis(100);

type Ask = unsafe extern "system" fn(usize, usize) -> u8;
type Wake = unsafe extern "system" fn(*const AtomicU64, u32, *mut u64) -> u8;

static ASK_AT: AtomicUsize = AtomicUsize::new(0);
static WAKE_AT: AtomicUsize = AtomicUsize::new(0);
/// Set once all three calls are hooked: with fewer, the records would be wrong.
static ON: AtomicBool = AtomicBool::new(false);
static HELD: Held = Held::new();

/// The two kinds of steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Timed,
    Untimed,
}

impl Step {
    /// Whether this step has yielded, by the task's state: its bit is clear only then.
    fn waits(self, state: u8) -> bool {
        state & if self == Self::Timed { 1 } else { 2 } == 0
    }
}

const SHARDS: usize = 64;

/// The steps that hold their node's lock; only a few at any time.
struct Held([Mutex<Vec<(usize, Step)>>; SHARDS]);

impl Held {
    const fn new() -> Self {
        Self([const { Mutex::new(Vec::new()) }; SHARDS])
    }

    fn of(&self, node: usize) -> MutexGuard<'_, Vec<(usize, Step)>> {
        self.0[((node >> 4) ^ (node >> 10)) % SHARDS]
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn note(&self, node: usize, step: Step) {
        let mut held = self.of(node);
        if !held.contains(&(node, step)) {
            held.push((node, step));
        }
    }

    /// Removes the record. Returns false if there was none.
    fn end(&self, node: usize, step: Step) -> bool {
        let mut held = self.of(node);
        let at = held.iter().position(|&h| h == (node, step));
        at.map(|at| held.swap_remove(at)).is_some()
    }
}

fn count(lock: u64) -> i32 {
    (lock >> 32) as i32
}

/// Releases the lock as the title's second half does. Returns false if it is free: the record then
/// belonged to a node that is gone.
fn give_back(lock: &AtomicU64, wake: Wake) -> bool {
    let mut seen = lock.load(Ordering::Acquire);
    loop {
        match count(seen) {
            1.. => return false,
            0 => match lock.compare_exchange(seen, seen + ONE, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return true,
                Err(now) => seen = now,
            },
            // SAFETY: the game's own function on its own lock, as the half calls it when threads
            // sleep.
            _ if unsafe { wake(lock, 1, &mut seen) } != 0 => return true,
            _ => {}
        }
    }
}

/// Acquires the lock if it becomes free in time. Waiting without a limit would be the same freeze
/// again.
fn take(lock: &AtomicU64, patience: Duration) -> bool {
    let began = Instant::now();
    loop {
        let seen = lock.load(Ordering::Acquire);
        if count(seen) > 0 {
            if lock
                .compare_exchange(seen, seen - ONE, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return true;
            }
        } else if began.elapsed() < patience {
            std::thread::sleep(Duration::from_millis(1));
        } else {
            return false;
        }
    }
}

/// What was done in addition to the title's own answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Done {
    Nothing,
    GivenBack,
    Taken,
    LeftOut,
}

/// The driver was told to skip a step.
fn driver_leaves_out(
    held: &Held,
    node: usize,
    lock: &AtomicU64,
    step: Step,
    waits: bool,
    wake: Wake,
) -> Done {
    if waits && held.end(node, step) && give_back(lock, wake) {
        Done::GivenBack
    } else {
        Done::Nothing
    }
}

/// Query of a first half: unless it is skipped, it acquires the lock next.
fn begins(held: &Held, node: usize, step: Step, skip: bool) {
    if skip {
        held.end(node, step);
    } else {
        held.note(node, step);
    }
}

/// Query of a second half: unless it is skipped, it releases the lock at its end.
fn ends(
    held: &Held,
    node: usize,
    lock: &AtomicU64,
    step: Step,
    skip: bool,
    wake: Wake,
    patience: Duration,
) -> Done {
    let noted = held.end(node, step);
    if skip {
        return if noted && give_back(lock, wake) {
            Done::GivenBack
        } else {
            Done::Nothing
        };
    }
    // A free lock is not held by this step, whatever a stale record says.
    if noted && count(lock.load(Ordering::Acquire)) <= 0 {
        Done::Nothing
    } else if take(lock, patience) {
        Done::Taken
    } else {
        Done::LeftOut
    }
}

/// Logs what was done, the first time and then with increasing intervals.
#[cold]
fn said(done: Done) {
    static TIMES: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
    let (n, what) = match done {
        Done::Nothing => return,
        Done::GivenBack => (0, "was skipped while it held its lock, which was released"),
        Done::Taken => (1, "resumed without its lock, which was acquired first"),
        Done::LeftOut => (
            2,
            "resumed without its lock and could not acquire it in time, so it was skipped",
        ),
    };
    let times = TIMES[n].fetch_add(1, Ordering::Relaxed) + 1;
    if times.is_power_of_two() {
        tracing::warn!("animation locks: a step {what} ({times} so far, {SWITCH})");
    }
}

/// # Safety
/// `node` is a live node of the game's.
unsafe fn lock_of<'a>(node: usize) -> &'a AtomicU64 {
    // SAFETY: by contract; the game changes it with locked instructions.
    unsafe { &*((node + NODE_LOCK) as *const AtomicU64) }
}

/// The title's two functions.
fn game() -> (Ask, Wake) {
    // SAFETY: two functions of this exact image, stored before the calls were ours.
    unsafe {
        (
            std::mem::transmute::<usize, Ask>(ASK_AT.load(Ordering::Acquire)),
            std::mem::transmute::<usize, Wake>(WAKE_AT.load(Ordering::Acquire)),
        )
    }
}

unsafe extern "system" fn driver_asked(
    network: usize,
    owner: usize,
    task: usize,
    timed: u32,
) -> u8 {
    let (ask, wake) = game();
    // SAFETY: the game's own arguments.
    let answer = unsafe { ask(network, owner) };
    if answer != 0 && ON.load(Ordering::Relaxed) {
        // SAFETY: the driver has just read the node from this task, whose turn is on this thread.
        let (node, state) = unsafe {
            (
                ((task + TASK_NODE) as *const usize).read(),
                ((task + TASK_STATE) as *const u8).read(),
            )
        };
        let step = if timed as u8 != 0 {
            Step::Timed
        } else {
            Step::Untimed
        };
        // SAFETY: as above.
        said(driver_leaves_out(
            &HELD,
            node,
            unsafe { lock_of(node) },
            step,
            step.waits(state),
            wake,
        ));
    }
    answer
}

fn half_asked(network: usize, owner: usize, node: usize, first: bool, step: Step) -> u8 {
    let (ask, wake) = game();
    // SAFETY: the game's own arguments.
    let answer = unsafe { ask(network, owner) };
    if !ON.load(Ordering::Relaxed) {
        return answer;
    }
    if first {
        begins(&HELD, node, step, answer != 0);
        return answer;
    }
    // SAFETY: the node this half works on.
    let done = ends(
        &HELD,
        node,
        unsafe { lock_of(node) },
        step,
        answer != 0,
        wake,
        PATIENCE,
    );
    said(done);
    if done == Done::LeftOut { 1 } else { answer }
}

unsafe extern "system" fn timed_asked(network: usize, owner: usize, node: usize, first: u32) -> u8 {
    half_asked(network, owner, node, first as u8 != 0, Step::Timed)
}

unsafe extern "system" fn untimed_asked(
    network: usize,
    owner: usize,
    node: usize,
    first: u32,
) -> u8 {
    half_asked(network, owner, node, first as u8 != 0, Step::Untimed)
}

// The arguments of the query do not identify the step. At each of the three calls, the title keeps
// it in callee-saved registers.

/// The driver has its task in rsi, and in r15d the kind of step.
#[unsafe(naked)]
unsafe extern "system" fn driver_asks(network: usize, owner: usize) -> u8 {
    core::arch::naked_asm!("mov r8, rsi", "mov r9d, r15d", "jmp {to}", to = sym driver_asked)
}

/// The timed halves have their node in rdi, and in ebx whether it is the first.
#[unsafe(naked)]
unsafe extern "system" fn timed_asks(network: usize, owner: usize) -> u8 {
    core::arch::naked_asm!("mov r8, rdi", "mov r9d, ebx", "jmp {to}", to = sym timed_asked)
}

/// The untimed halves have their node in rsi, and in ebx whether it is the first.
#[unsafe(naked)]
unsafe extern "system" fn untimed_asks(network: usize, owner: usize) -> u8 {
    core::arch::naked_asm!("mov r8, rsi", "mov r9d, ebx", "jmp {to}", to = sym untimed_asked)
}

/// Hooks the three calls. Called once, before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if std::env::var(SWITCH).ok().as_deref().map(str::trim) != Some("1") {
        return;
    }
    if blake3_hex != RETAIL_BUILD {
        tracing::warn!("animation locks: unsupported title build, not installed ({SWITCH})");
        return;
    }
    let calls = [
        (DRIVER, driver_asks as *const () as usize),
        (TIMED, timed_asks as *const () as usize),
        (UNTIMED, untimed_asks as *const () as usize),
    ];
    // SAFETY: the retail image (its hash), mapped at `base`: reads of its code.
    if !calls.iter().all(|((at, code), _)| unsafe { std::slice::from_raw_parts((base + at) as *const u8, code.len()) } == code) {
        tracing::warn!("animation locks: title code does not match, not installed ({SWITCH})");
        return;
    }
    ASK_AT.store(base + ASK, Ordering::Release);
    WAKE_AT.store(base + WAKE, Ordering::Release);
    for ((at, code), hook) in calls {
        // SAFETY: the call was compared just now, by the loader too; the hook takes what the
        // function it stands for takes, and no code of the game runs yet. Until all three are ours,
        // each only hands the answer on.
        if let Err(e) = unsafe { larp_loader::call_site(base + at, &code, hook) } {
            tracing::warn!("animation locks: not installed: {e} ({SWITCH})");
            return;
        }
    }
    ON.store(true, Ordering::Release);
    tracing::info!(
        "animation locks: 3 of 3 calls hooked, a cancelled step releases its lock ({SWITCH})"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const FREE: u64 = 0x1_0000_007f;
    const TAKEN: u64 = 0x7f;

    /// The title's wake function for one thread: with more sleepers than that, the lock stays
    /// taken.
    unsafe extern "system" fn wake(lock: *const AtomicU64, n: u32, seen: *mut u64) -> u8 {
        // SAFETY: the test's own lock and copy.
        let (lock, seen) = unsafe { (&*lock, &mut *seen) };
        let next = if count(*seen).unsigned_abs() > n {
            seen.wrapping_add(u64::from(n) << 32)
        } else {
            u64::from((count(*seen) + n as i32) as u32) << 32 | *seen & 0x7fff_ff80 | 0x7f
        };
        match lock.compare_exchange(*seen, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => 1,
            Err(now) => {
                *seen = now;
                0
            }
        }
    }

    /// The title's halves around the query.
    fn first_half(held: &Held, lock: &AtomicU64, step: Step, skip: bool) {
        begins(held, 0x1000, step, skip);
        if !skip {
            assert!(take(lock, Duration::ZERO));
        }
    }

    fn second_half(held: &Held, lock: &AtomicU64, step: Step, skip: bool) -> Done {
        let done = ends(
            held,
            0x1000,
            lock,
            step,
            skip,
            wake,
            Duration::from_millis(5),
        );
        if !skip && done != Done::LeftOut {
            lock.fetch_add(ONE, Ordering::AcqRel);
        }
        done
    }

    fn open(held: &Held) -> usize {
        held.0.iter().map(|s| s.lock().unwrap().len()).sum()
    }

    #[test]
    fn the_calls_name_the_question() {
        for (at, code) in [DRIVER, TIMED, UNTIMED] {
            let to = i32::from_le_bytes(code[1..].try_into().unwrap());
            assert_eq!((at + 5).wrapping_add_signed(to as isize), ASK);
        }
    }

    #[test]
    fn a_step_that_runs_to_its_end_is_left_to_the_game() {
        let (held, lock) = (Held::new(), AtomicU64::new(FREE));
        for step in [Step::Timed, Step::Untimed] {
            first_half(&held, &lock, step, false);
            assert_eq!(lock.load(Ordering::Relaxed), TAKEN);
            assert_eq!(second_half(&held, &lock, step, false), Done::Nothing);
            // Skipped from start to end: the lock is never touched.
            first_half(&held, &lock, step, true);
            assert_eq!(second_half(&held, &lock, step, true), Done::Nothing);
            assert_eq!((lock.load(Ordering::Relaxed), open(&held)), (FREE, 0));
        }
    }

    #[test]
    fn a_waiting_step_that_is_left_out_does_not_keep_the_lock() {
        let (held, lock) = (Held::new(), AtomicU64::new(FREE));
        let left_out = |step: Step, state: u8| {
            driver_leaves_out(&held, 0x1000, &lock, step, step.waits(state), wake)
        };
        first_half(&held, &lock, Step::Timed, false);
        // Another kind of step of the task, or one that has not yielded: not its lock.
        assert_eq!(
            (left_out(Step::Untimed, 2), left_out(Step::Timed, 1)),
            (Done::Nothing, Done::Nothing)
        );
        assert_eq!(lock.load(Ordering::Relaxed), TAKEN);
        // Skipped in its next turn: this is where the lock stayed held.
        assert_eq!(left_out(Step::Timed, 2), Done::GivenBack);
        assert_eq!(left_out(Step::Timed, 2), Done::Nothing);
        assert_eq!(lock.load(Ordering::Relaxed), FREE);
        // No longer skipped: its second half runs with the lock, once.
        assert_eq!(second_half(&held, &lock, Step::Timed, false), Done::Taken);
        assert_eq!((lock.load(Ordering::Relaxed), open(&held)), (FREE, 0));
    }

    #[test]
    fn a_second_half_left_out_gives_the_lock_to_who_sleeps() {
        let (held, lock) = (Held::new(), AtomicU64::new(FREE));
        first_half(&held, &lock, Step::Timed, false);
        // Two threads are sleeping on it.
        lock.fetch_sub(2 * ONE, Ordering::AcqRel);
        assert_eq!(
            second_half(&held, &lock, Step::Timed, true),
            Done::GivenBack
        );
        assert_eq!(count(lock.load(Ordering::Relaxed)), -1);
    }

    #[test]
    fn a_second_half_does_not_wait_for_good() {
        let (held, lock) = (Held::new(), AtomicU64::new(TAKEN));
        assert_eq!(second_half(&held, &lock, Step::Timed, false), Done::LeftOut);
        assert_eq!(lock.load(Ordering::Relaxed), TAKEN);
    }
}
