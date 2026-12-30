//! Guards for nine sites where the title's own code crashes or hangs (`LARP_DEAD_ENDS=1`; off by
//! default).
//!
//! Build 1.0.2.1 only. Each site is patched only if all of its code matches the code analysed here:
//!
//! - *Two slot allocators* (40 events for job batches, 16 locks). A 64-bit word marks the free
//!   slots. The search is correct, but the mask of the slot found is built in 32 bits (`rol edx,
//!   cl; movsxd rdx, edx`). Taking slot 31 therefore clears every slot above it for good, and a
//!   slot above 31 can be handed out twice. With no slot left, the allocator indexes past the end:
//!   the batch is not waited for, and a worker runs a job that has been freed. This needs many
//!   batches in flight, which is the case when worker threads are preempted. The replacement takes
//!   a slot by its own bit and waits while none is free.
//! - *Stale bone index.* When an object breaks in two, attachments move to the other half by bone
//!   index. The index is not compared with the bone count of that half and reads out of bounds
//!   (title+0x4DA10D5).
//! - *Endless probe.* A table of draws is probed in groups of 16. One of its lookups ignores the
//!   marker that ends a probe sequence and never returns for a key that is not there. The title's
//!   watchdog ends the process after 30 seconds (title+0x50EB750).
//! - *Debug break on the way out* (title+0x3DDE8AD).
//! - *Shader freed while a frame still draws with it*, after a change of graphics settings
//!   (title+0x5387667). The old object is kept, a few KB each time.
//! - *List of queues that continues when it is empty* and then moves memory past its end, seen
//!   after a teleport (title+0x53FEB7B).
//! - *Request cleared while its lock was waited for* (title+0x1EC8C2F).
//! - *Debug break after a few slow frames* that the title finds no reason for (title+0x2279DAA).
//!   The jump behind it leads to the usual end of the function.
//!
//! Ported from `slot_pools.rs` and `dead_ends.rs` of clancy-larp 2.2.0 by ka1qux and contributors
//! (<https://github.com/ka1qux/clancy-larp>), which names as its sources MandyFR's mandy (commits
//! 253acfc4f by OreoFR and `broken_halves.rs`, `list_search.rs`, `title_faults.rs`) and ByBogdy's
//! VIctory Bogdy, after Darner by TrustNo1. The last site is from VODKA (commit 2bfc2617) and
//! Tequila by recompdev (07fdd6c9), which have it from Darner (973d06ff by trustno1-coder). All
//! GPL-3.0-or-later.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

const SWITCH: &str = "LARP_DEAD_ENDS";
/// BLAKE3 hash of the only build these addresses apply to.
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// Title code at an offset in its image, compared before anything is written.
type Code = (usize, &'static [u8]);

/// A slot allocator: its function (no arguments, returns the slot's address) in full, the addresses
/// of its free mask and its first slot, the stride, and the number of slots.
struct Pool {
    take: Code,
    free: usize,
    slots: usize,
    stride: usize,
    count: u32,
}

/// The first instruction of the allocator, `mov rax, [rip+free]`.
const POOL_ENTRY: usize = 7;

const POOLS: [Pool; 2] = [
    Pool {
        take: (
            0x55D_43A0,
            &[
                0x48, 0x8B, 0x05, 0x59, 0x1B, 0xA1, 0x04, 0xF3, 0x48, 0x0F, 0xBC, 0xC8, 0xBA, 0xFE,
                0xFF, 0xFF, 0xFF, 0xD3, 0xC2, 0x48, 0x63, 0xD2, 0x48, 0x21, 0xC2, 0xF0, 0x48, 0x0F,
                0xB1, 0x15, 0x3E, 0x1B, 0xA1, 0x04, 0x75, 0xE3, 0x48, 0x8D, 0x05, 0xF5, 0x17, 0xA1,
                0x04, 0x48, 0x8D, 0x04, 0xC8, 0xC3,
            ],
        ),
        free: 0x9FE_5F00,
        slots: 0x9FE_5BC0,
        stride: 8,
        count: 40,
    },
    Pool {
        take: (
            0xAD_5DB0,
            &[
                0x48, 0x8B, 0x05, 0x51, 0x01, 0x51, 0x09, 0xF3, 0x48, 0x0F, 0xBC, 0xC8, 0xBA, 0xFE,
                0xFF, 0xFF, 0xFF, 0xD3, 0xC2, 0x48, 0x63, 0xD2, 0x48, 0x21, 0xC2, 0xF0, 0x48, 0x0F,
                0xB1, 0x15, 0x36, 0x01, 0x51, 0x09, 0x75, 0xE3, 0xC1, 0xE1, 0x05, 0x48, 0x8D, 0x05,
                0xE2, 0xFD, 0x50, 0x09, 0x48, 0x8D, 0x84, 0x01, 0x40, 0x01, 0x00, 0x00, 0xC3,
            ],
        ),
        free: 0x9FE_5F08,
        slots: 0x9FE_5D00,
        stride: 0x20,
        count: 16,
    },
];

/// `(skeleton, index, out) -> bone record`, in full, and its one call for a moved attachment.
const BONE: Code = (
    0x4DA_1090,
    &[
        0x41, 0xC7, 0x00, 0x00, 0x00, 0x00, 0x00, 0x45, 0x31, 0xC9, 0x4C, 0x8B, 0x59, 0x18, 0x41,
        0x0F, 0xB7, 0x43, 0x6C, 0x39, 0xD0, 0x7F, 0x1B, 0x41, 0xBA, 0x04, 0x00, 0x00, 0x00, 0x4E,
        0x8B, 0x1C, 0xD1, 0x41, 0x01, 0xC1, 0x29, 0xC2, 0x49, 0xFF, 0xC2, 0x41, 0x0F, 0xB7, 0x43,
        0x6C, 0x39, 0xC2, 0x7D, 0xEB, 0x49, 0x8B, 0x4B, 0x28, 0x48, 0x63, 0xC2, 0x48, 0x8D, 0x14,
        0x80, 0x48, 0xC1, 0xE2, 0x04, 0x48, 0x8D, 0x04, 0x11, 0x0F, 0xB7, 0x4C, 0x11, 0x4E, 0x44,
        0x01, 0xC9, 0x41, 0x89, 0x08, 0xC3,
    ],
);
const BONE_CALL: (usize, [u8; 5]) = (0x131_A8FA, [0xE8, 0x91, 0x67, 0xA8, 0x03]);
/// `(skeleton, out, name) -> found`, in full, and the call that follows the one above.
const NAMED: Code = (
    0x6_E840,
    &[
        0x56, 0x48, 0x83, 0xEC, 0x30, 0x44, 0x89, 0xC0, 0x48, 0x89, 0xD6, 0x4C, 0x8D, 0x44, 0x24,
        0x2C, 0x89, 0xC2, 0xE8, 0x89, 0x5E, 0x00, 0x00, 0x84, 0xC0, 0x74, 0x0B, 0x8B, 0x44, 0x24,
        0x2C, 0x89, 0x46, 0x04, 0xB0, 0x01, 0xEB, 0x06, 0x31, 0xC0, 0xC6, 0x46, 0x04, 0x00, 0x88,
        0x06, 0x48, 0x83, 0xC4, 0x30, 0x5E, 0xC3,
    ],
);
const NAMED_CALL: (usize, [u8; 5]) = (0x131_A940, [0xE8, 0xFB, 0x3E, 0xD5, 0xFE]);

/// The probe of one group (its number in `eax`, the groups at `rdx`), up to the test of its places.
const LOOK: Code = (
    0x50E_B80F,
    &[
        0x44, 0x21, 0xD0, 0x48, 0x8D, 0x1C, 0xC0, 0x48, 0xC1, 0xE3, 0x04, 0xC5, 0xF9, 0x74, 0x0C,
        0x1A, 0xC5, 0x79, 0xD7, 0xD9, 0x45, 0x85, 0xDB, 0x0F, 0x84, 0xA5, 0x01, 0x00, 0x00, 0x48,
        0x01, 0xD3, 0x45, 0x0F, 0xB7, 0xF3,
    ],
);
/// Its epilogue.
const LEAVE: Code = (
    0x50E_B910,
    &[
        0x48, 0x83, 0xC4, 0x28, 0x5B, 0x5D, 0x5F, 0x5E, 0x41, 0x5C, 0x41, 0x5D, 0x41, 0x5E, 0x41,
        0x5F, 0xC3,
    ],
);
/// `inc eax`, and the jump back to the probe.
const NEXT: Code = (0x50E_B9D1, &[0xFF, 0xC0, 0xE9, 0x37, 0xFE, 0xFF, 0xFF]);
const NEXT_JUMP: usize = NEXT.0 + 2;

/// A pool's marks are cleared, the debug break, and the pool is released.
const END: Code = (
    0x3DD_E89C,
    &[
        0x83, 0x7E, 0x2C, 0x00, 0x74, 0x0B, 0x49, 0xC1, 0xE0, 0x02, 0x31, 0xD2, 0xE8, 0xD3, 0x1C,
        0x16, 0x02, 0xCC, 0x8B, 0x3E, 0x85, 0xFF, 0x74, 0x46,
    ],
);
const END_STOP: usize = 0x3DD_E8AD;

/// The debug break after slow frames, and the jump to the usual end of the function.
const SLOW_STOP: Code = (0x227_9DAA, &[0xCC, 0xEB]);

/// The shader is freed: `mov rcx, rsi; call` destroys it, `mov edx, 40h; mov rcx, rsi; call`
/// releases its 64 bytes.
const SHADER_FREED: Code = (
    0x328_F9A1,
    &[
        0x48, 0x89, 0xF1, 0xE8, 0x87, 0x06, 0xD2, 0x01, 0xBA, 0x40, 0x00, 0x00, 0x00, 0x48, 0x89,
        0xF1, 0xE8, 0x7A, 0xC7, 0xB0, 0x01,
    ],
);
/// A jump past both, to where the pointer is cleared.
const SHADER_KEPT: [u8; 2] = [0xEB, 0x13];

/// A queue has been removed and the list is one shorter: `mov eax, [rsi+4]; dec eax; mov [rsi+4],
/// eax; jmp` to the next. Right behind it is the end of the job.
const LIST_ON: Code = (
    0x53F_EB7B,
    &[0x8B, 0x46, 0x04, 0xFF, 0xC8, 0x89, 0x46, 0x04, 0xEB, 0xAF],
);
/// `dec dword [rsi+4]; mov eax, [rsi+4]; jnz` to the next, otherwise the end.
const LIST_ENDS: [u8; 10] = [0xFF, 0x4E, 0x04, 0x8B, 0x46, 0x04, 0x75, 0xB1, 0x66, 0x90];

/// Reads the contents of a request: `mov rax, [rdi+10h]; mov r12, 0FFFFFFFF00000000h; cmp byte
/// [rax+28h], 0; js next`.
const REQUEST_READ: Code = (
    0x1EC_8C2F,
    &[
        0x48, 0x8B, 0x47, 0x10, 0x49, 0xBC, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x80,
        0x78, 0x28, 0x00, 0x0F, 0x88, 0x0C, 0x01, 0x00, 0x00,
    ],
);
/// The same, but a null pointer is skipped too: `mov rax, [rdi+10h]; imul r12, rbp, -1; cmp rax, 1;
/// js` to the jump`; cmp byte [rax+28h], 0;` the jump`: js next`. Of all pointers, only null minus
/// one is negative. `rbp` is 100000000h on every path to this site. `rax` and the flags are left as
/// by the title's own code.
const REQUEST_ASKED: [u8; 24] = [
    0x48, 0x8B, 0x47, 0x10, 0x4C, 0x6B, 0xE5, 0xFF, 0x48, 0x83, 0xF8, 0x01, 0x78, 0x04, 0x80, 0x78,
    0x28, 0x00, 0x0F, 0x88, 0x0C, 0x01, 0x00, 0x00,
];

type Bone = unsafe extern "system" fn(*const u8, i32, *mut u32) -> *const u8;
type Named = unsafe extern "system" fn(*const u8, *mut u8, u32) -> u8;

static BASE: AtomicUsize = AtomicUsize::new(0);
static BONE_AT: AtomicUsize = AtomicUsize::new(0);
static NAMED_AT: AtomicUsize = AtomicUsize::new(0);
static LOOK_AT: AtomicUsize = AtomicUsize::new(0);
static LEAVE_AT: AtomicUsize = AtomicUsize::new(0);
/// How often each guard has acted: a slot waited for, a bone that is gone, a probe ended.
static WAITED: AtomicU64 = AtomicU64::new(0);
static MISSING: AtomicU64 = AtomicU64::new(0);
static ENDED: AtomicU64 = AtomicU64::new(0);

/// Logs the 1st, 2nd, 4th, 8th ... time a guard acts.
fn needed(times: &AtomicU64, what: &str) {
    let n = times.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::warn!("dead ends: {what}; {n} so far ({SWITCH})");
    }
}

/// Takes the lowest free one of the `count` slots marked in `free`. The second value says whether
/// it had to wait.
fn take(free: &AtomicU64, count: u32) -> (usize, bool) {
    let all = (1u64 << count) - 1;
    let mut looks = 0u32;
    let mut word = free.load(Ordering::Acquire);
    loop {
        let there = word & all;
        if there == 0 {
            looks = looks.saturating_add(1);
            match looks {
                0..64 => std::hint::spin_loop(),
                64..16_384 => std::thread::yield_now(),
                _ => std::thread::sleep(std::time::Duration::from_millis(1)),
            }
            word = free.load(Ordering::Acquire);
            continue;
        }
        let slot = there.trailing_zeros();
        match free.compare_exchange_weak(
            word,
            word & !(1 << slot),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return (slot as usize, looks != 0),
            Err(now) => word = now,
        }
    }
}

/// Replaces the allocation function of pool `POOL`.
extern "system" fn slot<const POOL: usize>() -> usize {
    let (base, pool) = (BASE.load(Ordering::Relaxed), &POOLS[POOL]);
    // SAFETY: the pool's word in the mapped image, on eight bytes, which the game changes with
    // atomic instructions only.
    let free = unsafe { AtomicU64::from_ptr((base + pool.free) as *mut u64) };
    let (slot, waited) = take(free, pool.count);
    if waited {
        needed(
            &WAITED,
            "a slot allocator was exhausted, and a thread waited for a slot",
        );
    }
    base + pool.slots + slot * pool.stride
}

/// Offsets in a skeleton: its number of parts, their addresses, its number of bones. In a part: its
/// bone records and their number.
const PIECES_AT: usize = 0x14;
const PIECE_AT: usize = 0x18;
const BONES_AT: usize = 0x1D4;
const PIECE_RECORDS_AT: usize = 0x28;
const PIECE_BONES_AT: usize = 0x6C;
const MOST_PIECES: u32 = 48;

/// A bone record of 80 bytes whose name (at 1Ch) is 0, which no bone has.
#[repr(C, align(16))]
struct Record([u8; 80]);
static NO_BONE: Record = Record([0; 80]);

/// Whether the skeleton has a bone with this index.
///
/// # Safety
/// `skeleton` is null or one of the game's, with its pieces there up to its count.
unsafe fn has(skeleton: *const u8, number: i32) -> bool {
    if skeleton.is_null() {
        return false;
    }
    // SAFETY: by the contract.
    unsafe {
        let pieces = skeleton.add(PIECES_AT).cast::<u32>().read();
        let bones = skeleton.add(BONES_AT).cast::<i32>().read();
        if !(1..=MOST_PIECES).contains(&pieces) || !(0..bones).contains(&number) {
            return false;
        }
        let mut left = number as u32;
        for i in 0..pieces as usize {
            let piece = skeleton.add(PIECE_AT + 8 * i).cast::<*const u8>().read();
            if piece.is_null() {
                return false;
            }
            let here = u32::from(piece.add(PIECE_BONES_AT).cast::<u16>().read());
            if left < here {
                return !piece
                    .add(PIECE_RECORDS_AT)
                    .cast::<*const u8>()
                    .read()
                    .is_null();
            }
            left -= here;
        }
    }
    false
}

const GONE: &str = "an attachment named a bone that is gone since its object broke";

/// Replaces the lookup in the first half: an index without a bone gets a bone without a name, and
/// the title goes on to the next attachment.
///
/// # Safety
/// Called by the game alone, with the arguments of the function it stands for.
unsafe extern "system" fn bone(skeleton: *const u8, number: i32, out: *mut u32) -> *const u8 {
    // SAFETY: by the contract; the game's function was stored before this was put in place.
    unsafe {
        if has(skeleton, number) {
            return std::mem::transmute::<usize, Bone>(BONE_AT.load(Ordering::Relaxed))(
                skeleton, number, out,
            );
        }
        needed(&MISSING, GONE);
        out.write(0);
    }
    NO_BONE.0.as_ptr()
}

/// Replaces the lookup in the other half: without a skeleton there is no bone.
///
/// # Safety
/// As [`bone`].
unsafe extern "system" fn named(skeleton: *const u8, out: *mut u8, name: u32) -> u8 {
    // SAFETY: as in [`bone`]; "not found" is said as the game's function says it.
    unsafe {
        if !skeleton.is_null() {
            return std::mem::transmute::<usize, Named>(NAMED_AT.load(Ordering::Relaxed))(
                skeleton, out, name,
            );
        }
        needed(&MISSING, GONE);
        out.write(0);
        out.add(4).write(0);
    }
    0
}

extern "system" fn ended() {
    needed(&ENDED, "an endless probe for a missing draw was ended");
}

/// Replaces the jump back to the probe. `eax` is the number of the next group, so the one just
/// probed is the one before it; the groups are at `rdx`, 144 bytes each, and their first 16 bytes
/// are the marks of their places, 80h for one that was never used. A group with such a mark is the
/// last. The probe sets `rbx`, `r11`, `xmm1` and the flags anew, and the epilogue uses no register
/// that a call may change. The function makes calls from this very frame, so the stack is aligned
/// and has room for a callee.
#[unsafe(naked)]
unsafe extern "system" fn next_group() {
    core::arch::naked_asm!(
        "lea ebx, [rax - 1]",
        "lea rbx, [rbx + rbx*8]",
        "shl rbx, 4",
        "vmovdqu xmm1, xmmword ptr [rdx + rbx]",
        "vpsignb xmm1, xmm1, xmm1", // The absolute value: only 80h keeps its top bit.
        "vpmovmskb r11d, xmm1",
        "test r11d, r11d",
        "jnz 2f",
        "jmp qword ptr [rip + {look}]",
        "2:",
        "call {ended}",
        "jmp qword ptr [rip + {leave}]",
        look = sym LOOK_AT,
        leave = sym LEAVE_AT,
        ended = sym ended,
    )
}

/// Installs the guards in the image at `base` whose BLAKE3 is `blake3_hex`. Call before the title's
/// code runs.
pub fn install(blake3_hex: &str, base: usize) {
    if std::env::var(SWITCH).ok().as_deref().map(str::trim) != Some("1") {
        return;
    }
    if blake3_hex != RETAIL_BUILD {
        tracing::warn!("dead ends: unsupported title build, not installed ({SWITCH})");
        return;
    }
    // SAFETY: the retail image (its hash), mapped at `base`.
    let same = |code: &Code| unsafe { std::slice::from_raw_parts((base + code.0) as *const u8, code.1.len()) } == code.1;
    let mut guarded = 0;
    let mut place =
        |what: &str, codes: &[Code], put: &dyn Fn() -> Result<(), larp_loader::DetourError>| {
            if !codes.iter().all(same) {
                tracing::warn!(
                    "dead ends: {what}: title code does not match, not installed ({SWITCH})"
                );
                return;
            }
            match put() {
                Ok(()) => guarded += 1,
                Err(e) => tracing::warn!("dead ends: {what}: not patched: {e} ({SWITCH})"),
            }
        };
    BASE.store(base, Ordering::Relaxed);
    BONE_AT.store(base + BONE.0, Ordering::Relaxed);
    NAMED_AT.store(base + NAMED.0, Ordering::Relaxed);
    LOOK_AT.store(base + LOOK.0, Ordering::Relaxed);
    LEAVE_AT.store(base + LEAVE.0, Ordering::Relaxed);
    let hooks = [
        slot::<0> as *const () as usize,
        slot::<1> as *const () as usize,
    ];
    // SAFETY (all of them): the code was compared, by the loader too, and none of it runs yet. The
    // takes, the two questions and the group's step have the signatures or the registers of what
    // they stand for, and the rest writes no more bytes than were compared.
    unsafe {
        for (pool, hook) in POOLS.iter().zip(hooks) {
            place("slot allocator", &[pool.take], &|| {
                larp_loader::replace(base + pool.take.0, &pool.take.1[..POOL_ENTRY], hook)
            });
        }
        // The two lookups belong together: the second is only made with the result of the first.
        place(
            "stale bone index",
            &[BONE, NAMED, (NAMED_CALL.0, &NAMED_CALL.1)],
            &|| {
                larp_loader::call_site(
                    base + BONE_CALL.0,
                    &BONE_CALL.1,
                    bone as *const () as usize,
                )?;
                larp_loader::call_site(
                    base + NAMED_CALL.0,
                    &NAMED_CALL.1,
                    named as *const () as usize,
                )
            },
        );
        place("endless probe", &[LOOK, LEAVE, NEXT], &|| {
            let jump = NEXT.1.last_chunk::<5>().expect("a jump of five bytes");
            larp_loader::jmp_site(base + NEXT_JUMP, jump, next_group as *const () as usize)
        });
        place("debug break on the way out", &[END], &|| {
            larp_loader::patch(base + END_STOP, &[0xCC], &[0x90])
        });
        place("debug break after slow frames", &[SLOW_STOP], &|| {
            larp_loader::patch(base + SLOW_STOP.0, &SLOW_STOP.1[..1], &[0x90])
        });
        place("shader freed while in use", &[SHADER_FREED], &|| {
            larp_loader::patch(base + SHADER_FREED.0, &SHADER_FREED.1[..2], &SHADER_KEPT)
        });
        place("list of queues past its end", &[LIST_ON], &|| {
            larp_loader::patch(base + LIST_ON.0, LIST_ON.1, &LIST_ENDS)
        });
        place("cleared request", &[REQUEST_READ], &|| {
            larp_loader::patch(base + REQUEST_READ.0, REQUEST_READ.1, &REQUEST_ASKED)
        });
    }
    tracing::info!("dead ends: {guarded} of 9 crash sites guarded ({SWITCH})");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_goes_where_the_table_says() {
        let to = |at: usize, code: &[u8]| {
            (at + 5)
                .wrapping_add_signed(i32::from_le_bytes(code[1..5].try_into().unwrap()) as isize)
        };
        assert_eq!(
            (
                to(BONE_CALL.0, &BONE_CALL.1),
                to(NAMED_CALL.0, &NAMED_CALL.1),
                to(NEXT_JUMP, &NEXT.1[2..])
            ),
            (BONE.0, NAMED.0, LOOK.0)
        );
        assert_eq!(END.1[END_STOP - END.0], 0xCC);
        assert_eq!(
            (SHADER_KEPT[0], 2 + usize::from(SHADER_KEPT[1])),
            (0xEB, SHADER_FREED.1.len())
        );
        for p in &POOLS {
            let at = |i: usize| i32::from_le_bytes(p.take.1[i..i + 4].try_into().unwrap());
            let free = |end: usize, i: usize| (p.take.0 + end).wrapping_add_signed(at(i) as isize);
            assert_eq!((free(POOL_ENTRY, 3), free(34, 30)), (p.free, p.free));
        }
    }

    #[test]
    fn every_slot_is_taken_once_and_by_its_own_bit() {
        let free = AtomicU64::new((1 << 40) - 1);
        for slot in 0..40 {
            assert_eq!(take(&free, 40), (slot, false));
            assert_eq!(free.load(Ordering::Relaxed), (1u64 << 40) - (2 << slot));
        }
        for slot in [37, 31, 5] {
            free.fetch_or(1 << slot, Ordering::Relaxed);
            assert_eq!(take(&free, 40), (slot, false));
        }
        assert_eq!(free.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_bone_is_there_only_within_the_counts() {
        let piece = |bones: u16, records: usize| {
            let mut p = [0u64; 16];
            p[PIECE_RECORDS_AT / 8] = records as u64;
            // SAFETY: within the array.
            unsafe {
                p.as_mut_ptr()
                    .cast::<u8>()
                    .add(PIECE_BONES_AT)
                    .cast::<u16>()
                    .write(bones)
            };
            p
        };
        let (a, b, unread) = (piece(3, 1), piece(2, 1), piece(4, 0));
        let skeleton = |pieces: u32, bones: i32| {
            let mut s = [0u64; 64];
            for (i, p) in [&a, &b, &unread].into_iter().enumerate() {
                s[PIECE_AT / 8 + i] = p.as_ptr() as u64;
            }
            // SAFETY: within the array.
            unsafe {
                s.as_mut_ptr()
                    .cast::<u8>()
                    .add(PIECES_AT)
                    .cast::<u32>()
                    .write(pieces);
                s.as_mut_ptr()
                    .cast::<u8>()
                    .add(BONES_AT)
                    .cast::<i32>()
                    .write(bones);
            }
            s
        };
        // SAFETY: skeletons made here.
        let has = |s: &[u64; 64], n: i32| unsafe { super::has(s.as_ptr().cast(), n) };
        let two = skeleton(2, 5);
        assert_eq!(
            [-1, 0, 2, 3, 4, 5, 900].map(|n| has(&two, n)),
            [false, true, true, true, true, false, false]
        );
        assert!(
            !has(&skeleton(1, 5), 3)
                && !has(&skeleton(0, 5), 0)
                && !has(&skeleton(49, 5), 0)
                && !has(&skeleton(3, 9), 5)
        );
        // SAFETY: null is allowed, and `out` is there.
        unsafe {
            let (mut out, mut found) = (7u32, [9u8; 8]);
            assert_eq!(
                (
                    bone(std::ptr::null(), 0, &mut out)
                        .add(0x1C)
                        .cast::<u32>()
                        .read(),
                    out
                ),
                (0, 0)
            );
            assert_eq!(
                (
                    named(std::ptr::null(), found.as_mut_ptr(), 1),
                    found[0],
                    found[4]
                ),
                (0, 0, 0)
            );
        }
    }
}
