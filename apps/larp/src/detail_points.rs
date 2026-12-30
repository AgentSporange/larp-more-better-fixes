//! Prevents a stack overflow in the title's vehicle detail update after a long pause
//! (`LARP_DETAIL_POINTS=1`; off by default).
//!
//! Every frame the title appends reference points to a list of each vehicle, without checking its
//! length or whether the point is in it already. Every 0.5 to 1 seconds a second function writes
//! the vehicle's distance to each point, up to seven floats per point (one per camera), into a
//! buffer of 256 floats on its stack, again without a bound, and clears the list. In the pause menu
//! that function is suspended while the first one keeps running. After a while in the menu, the
//! copy overwrites the return address. The higher the frame rate, the sooner this happens; at the
//! console's 30 FPS it takes far longer.
//!
//! Before a point is appended to a list that holds [`MOST`] of them, the list is reduced to its
//! latest distinct points, one fewer than the reader has room for. Shorter lists are left alone, at
//! the cost of one comparison per point. Build 1.0.2.1 only, and only if the code matches the code
//! analysed here.
//!
//! Ported from `engine/detail_points.rs` of clancy-larp by ka1qux and contributors (commit
//! 8555a522, GPL-3.0-or-later), <https://github.com/ka1qux/clancy-larp>, where it belongs to the
//! native engine. Which registers are live at the patched site is taken from there.

use std::sync::atomic::{AtomicU64, Ordering};

const SWITCH: &str = "LARP_DETAIL_POINTS";
/// BLAKE3 hash of the only build these addresses apply to.
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// Offsets in the list's owner: its capacity, its length and its elements.
const ROOM: usize = 0x4C8;
const COUNT: usize = 0x4CC;
const POINTS: usize = 0x4D0;
/// Appends a point: `mov rdx, [rsp+40h]; mov eax, [rbp+COUNT]; cmp eax, [rbp+ROOM]; jne`. The
/// list's owner is in `rbp`.
const AROUND: (usize, [u8; 23]) = (
    0x314_BC8F,
    [
        0x48, 0x8B, 0x54, 0x24, 0x40, 0x8B, 0x85, 0xCC, 0x04, 0x00, 0x00, 0x3B, 0x85, 0xC8, 0x04,
        0x00, 0x00, 0x0F, 0x85, 0xB1, 0x02, 0x00, 0x00,
    ],
);
/// Its two instructions that compare length and capacity.
const LOOKS: usize = AROUND.0 + 5;
const LOOK: usize = 12;
/// The function that copies the points and clears the list.
const READER: (usize, [u8; 16]) = (
    0x3D4_3BD0,
    [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC,
        0x68,
    ],
);

/// The floats on the reader's stack, and the most a point takes: its distance to the player's
/// camera and to six others.
const FLOATS: usize = 256;
const A_POINT: usize = 7;
/// The points that fit behind the vehicle's own entry.
const MOST: usize = FLOATS / A_POINT - 1;

/// A point: position, scale and a flag, which are [`SAID`] bytes, and padding that is never
/// written.
type Point = [u8; 32];
const SAID: usize = 21;

static SHORTENED: AtomicU64 = AtomicU64::new(0);

/// Reduces `points` to the latest `most` distinct ones, in their order. Returns how many are left.
fn shortened(points: &mut [Point], most: usize) -> usize {
    let mut kept: [Point; MOST] = [[0; 32]; MOST];
    let most = most.min(MOST);
    let mut n = 0;
    for point in points.iter().rev() {
        if n == most {
            break;
        }
        if !kept[..n].iter().any(|k| k[..SAID] == point[..SAID]) {
            kept[n] = *point;
            n += 1;
        }
    }
    kept[..n].reverse();
    points[..n].copy_from_slice(&kept[..n]);
    n
}

/// Makes room for one more point in the list of `owner`, which has [`MOST`] or more.
///
/// # Safety
/// `owner` is the game's object, whose list this thread is about to add to.
unsafe extern "system" fn make_room(owner: *mut u8) {
    // SAFETY: by the contract: its count, and its points, aligned to 16 bytes.
    unsafe {
        let count = owner.add(COUNT).cast::<u32>();
        let points = owner.add(POINTS).cast::<*mut Point>().read();
        if !points.is_null() {
            let points = std::slice::from_raw_parts_mut(points, count.read() as usize);
            count.write(shortened(points, MOST - 1) as u32);
        }
    }
    let times = SHORTENED.fetch_add(1, Ordering::Relaxed) + 1;
    if times.is_power_of_two() {
        tracing::info!(
            "detail points: shortened a vehicle's list that would have overflowed its reader's buffer, {times} times so far ({SWITCH})"
        );
    }
}

/// Replaces `mov eax, [rbp+COUNT]; cmp eax, [rbp+ROOM]`, whose flags the title's next jump reads.
/// The title's stack is aligned to 16 bytes here, and of the registers that a call may change it
/// needs `rdx` alone.
#[unsafe(naked)]
unsafe extern "system" fn room() {
    core::arch::naked_asm!(
        "mov eax, dword ptr [rbp + {count}]",
        "cmp eax, {most}",
        "jb 2f",
        "push rdx",
        "sub rsp, 0x20",
        "mov rcx, rbp",
        "call {make_room}",
        "add rsp, 0x20",
        "pop rdx",
        "mov eax, dword ptr [rbp + {count}]",
        "2:",
        "cmp eax, dword ptr [rbp + {room}]",
        "ret",
        count = const COUNT,
        room = const ROOM,
        most = const MOST,
        make_room = sym make_room,
    )
}

/// `mov rax, to; jmp rax`. The first of the two replaced instructions overwrites `rax` anyway.
fn jump_to(to: usize) -> [u8; 12] {
    let mut code = [0x48, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xE0];
    code[2..10].copy_from_slice(&(to as u64).to_le_bytes());
    code
}

/// Installs the guard in the image at `base` whose BLAKE3 is `blake3_hex`. Call before the title's
/// code runs.
pub fn install(blake3_hex: &str, base: usize) {
    if std::env::var(SWITCH).ok().as_deref().map(str::trim) != Some("1") {
        return;
    }
    if blake3_hex != RETAIL_BUILD {
        tracing::warn!("detail points: unsupported title build, not installed ({SWITCH})");
        return;
    }
    // SAFETY: the retail image (its hash), mapped at `base`: reads of its code.
    let same = |at: usize, code: &[u8]| unsafe { std::slice::from_raw_parts((base + at) as *const u8, code.len()) } == code;
    if !same(AROUND.0, &AROUND.1) || !same(READER.0, &READER.1) {
        tracing::warn!("detail points: title code does not match, not installed ({SWITCH})");
        return;
    }
    // SAFETY: two whole instructions, compared just now, that are entered at the first alone; what
    // stands in for them does what they did and leaves what the game still needs; none of the
    // game's code runs yet.
    match unsafe {
        larp_loader::call_stub(
            base + LOOKS,
            &AROUND.1[5..5 + LOOK],
            &jump_to(room as *const () as usize),
        )
    } {
        Ok(()) => {
            tracing::info!("detail points: vehicle lists limited to {MOST} points ({SWITCH})")
        }
        Err(e) => tracing::warn!("detail points: not installed: {e} ({SWITCH})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(n: usize) -> Point {
        let mut p = [0xEE; 32];
        p[..8].copy_from_slice(&n.to_le_bytes());
        p
    }

    /// The part of the object that the title's code reads here.
    #[repr(C, align(16))]
    struct Owner([u8; POINTS + 8]);

    impl Owner {
        fn new(points: &mut [Point]) -> Self {
            let mut owner = Owner([0; POINTS + 8]);
            owner.0[ROOM..][..4].copy_from_slice(&(points.len() as u32).to_le_bytes());
            owner.0[POINTS..][..8].copy_from_slice(&(points.as_mut_ptr() as usize).to_le_bytes());
            owner
        }

        fn count(&self) -> u32 {
            u32::from_le_bytes(self.0[COUNT..][..4].try_into().unwrap())
        }

        fn set(&mut self, count: u32) {
            self.0[COUNT..][..4].copy_from_slice(&count.to_le_bytes());
        }

        /// Runs the replacement of the two instructions through the same jump. Returns `eax`,
        /// whether the list is full, and `rdx`.
        fn look(&mut self, stub: usize) -> (u32, bool, u64) {
            let (count, full, rdx): (u32, u8, u64);
            // SAFETY: the test's own code, entered as the game's place enters it, with the stack on
            // 16 bytes.
            unsafe {
                std::arch::asm!(
                    "push rbp",
                    "push rbx",
                    "mov rbp, rsi",
                    "mov rbx, rsp",
                    "and rsp, -16",
                    "call rdi",
                    "mov rsp, rbx",
                    "pop rbx",
                    "pop rbp",
                    "sete r8b",
                    in("rsi") self.0.as_mut_ptr(),
                    in("rdi") stub,
                    out("eax") count,
                    inout("rdx") 0x1234_5678_9ABC_u64 => rdx,
                    out("r8b") full,
                    out("rcx") _, out("r9") _, out("r10") _, out("r11") _,
                    out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _, out("xmm4") _, out("xmm5") _,
                );
            }
            (count, full != 0, rdx)
        }
    }

    /// The same three points every frame, for a thousand frames, while the reader is suspended.
    #[test]
    fn a_list_that_nobody_reads_stays_within_its_readers_room() {
        let stub = room as *const () as usize;
        let mut points = vec![point(0); 64];
        let mut owner = Owner::new(&mut points);
        for n in 0..3000 {
            let (count, full, rdx) = owner.look(stub);
            assert_eq!((count, full, rdx), (owner.count(), false, 0x1234_5678_9ABC));
            points[count as usize] = point(n % 3);
            owner.set(count + 1);
            assert!((1 + owner.count() as usize) * A_POINT <= FLOATS);
        }
        assert!(SHORTENED.load(Ordering::Relaxed) > 0);
        // A list at its capacity reports so, as the title's comparison does.
        owner.set(20);
        owner.0[ROOM..][..4].copy_from_slice(&20u32.to_le_bytes());
        assert!(owner.look(stub).1);
    }

    #[test]
    fn the_latest_different_points_stay_in_their_order() {
        let mut points: Vec<Point> = [1, 2, 3, 2, 4, 4].map(point).to_vec();
        points[5][SAID] = 0; // Padding: the same point.
        assert_eq!(shortened(&mut points, 3), 3);
        assert_eq!([points[0], points[1], points[2]].map(|p| p[0]), [3, 2, 4]);
        let mut all: Vec<Point> = (0..1000).map(point).collect();
        assert_eq!(shortened(&mut all, MOST - 1), MOST - 1);
        assert_eq!(
            (all[MOST - 2], all[0]),
            (point(999), point(1000 - (MOST - 1)))
        );
    }

    #[test]
    fn the_two_instructions_read_the_count_and_the_room() {
        let look = &AROUND.1[5..5 + LOOK];
        assert_eq!(
            (&look[..2], &look[6..8]),
            (&[0x8B, 0x85][..], &[0x3B, 0x85][..])
        );
        assert_eq!(
            (&look[2..6], &look[8..]),
            (
                &(COUNT as u32).to_le_bytes()[..],
                &(ROOM as u32).to_le_bytes()[..]
            )
        );
        assert_eq!(
            jump_to(0x1122_3344_5566_7788)[2..10],
            0x1122_3344_5566_7788u64.to_le_bytes()
        );
    }
}
