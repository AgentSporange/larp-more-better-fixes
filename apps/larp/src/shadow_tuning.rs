//! Tuning of the title's sun and lamp shadows. Everything is off by default, and no byte of the
//! title is changed then.
//!
//! The addresses and their meaning are from Peacerabbit's lmb-sun-shadow-fix (GPL-3.0,
//! github.com/Peacerabbit/lmb-sun-shadow-fix, v0.8.1-shadowfix-3, also pull request #736). The code
//! is new: each hook is installed only when it is asked for, and it reports what it finds. In
//! v0.9.1 all of these sites are still the title's own code and data.
//!
//! Sun and moon (cascaded shadow maps):
//! - `LARP_CSM_NO_HALFRES=1`: the title's quality manager may no longer halve the size of the sun's
//!   shadow maps. `watch` only counts how often it does.
//! - `LARP_CSM_LAMBDA=0.78` (0.5 to 0.95): the sharper cascades reach further from the camera. The
//!   title's own values are about 0.90 to 0.96. With it set, the F10 row "Sharp Sun Shadows Reach
//!   Further" works live.
//! - `LARP_CSM_FULL_FRUSTUM=1`: the sharpest cascade covers the whole view near the camera instead
//!   of a small sphere around the player.
//! - `LARP_CSM_RES=2560` (1024 to 4096 in steps of 256): the map size at High, 2048 by default.
//! - `LARP_FIRST_SPEED=1`: an object without a previous position gets no velocity. The title takes
//!   its whole world position for its velocity, and the shadows of objects that had just been
//!   streamed in or had changed their detail broke up into dots while the camera moved (pull
//!   request #578 by manupa14).
//!
//! Lamps and headlights:
//! - `LARP_LOCAL_TIER_BOOST=2.5` (1 to 10): lamps keep a sharper map from further away, within the
//!   title's own limits on how many may.
//! - `LARP_LOCAL_NO_DEMOTE=1`: a lamp near the player keeps its sharp map as well.
//! - `LARP_LOCAL_BUBBLE_SCALE=2.5` (1 to 6): scales the close-up range around the player. With it
//!   set, the F10 row "Sharp Lamp Shadows Reach Further" works live.
//! - `LARP_LOCAL_RES=768` (256 to 1024 in steps of 128): the map size at Medium and High, 512 by
//!   default.

use std::ffi::c_void;
use std::ops::RangeInclusive;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// BLAKE3 hash of the only build these addresses apply to.
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// `ShouldUseHalfResShadows(quality manager) -> bool`, which has one caller.
const HALF_SIZE: usize = 0x0328_2450;
/// push rsi; push rdi; sub rsp, 58h
const HALF_SIZE_ENTRY: [u8; 6] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x58];
/// `ApplyPSSMSplits(lambda: f32)`: the range of each of the four cascades.
const SPLITS: usize = 0x00CC_1690;
/// push r14; push rsi; push rdi; push rbx; sub rsp, 1C8h
const SPLITS_ENTRY: [u8; 12] = [
    0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xC8, 0x01, 0x00, 0x00,
];
/// Its output: the near plane and the end of each cascade, in metres.
const REACHES: usize = 0x084D_DB40;
/// The sun's call for a small sphere around the player (`call 0x2EE0F0`).
const SUN_BALL: usize = 0x0098_142E;
const SUN_BALL_CALL: [u8; 5] = [0xE8, 0xBD, 0xCC, 0x96, 0xFF];
/// xor eax, eax; nop; nop; nop: "no sphere", an answer the title handles itself.
const NO_BALL: [u8; 5] = [0x31, 0xC0, 0x90, 0x90, 0x90];
/// Map sizes of the sun at Low, Medium, High and Ultra.
const SUN_SIZES: usize = 0x063D_EFF8;
const SUN_SIZES_TITLE: [u32; 4] = [1536, 1280, 2048, 4096];
/// The same for lamps.
const LAMP_SIZES: usize = 0x063D_EF88;
const LAMP_SIZES_TITLE: [u32; 4] = [384, 512, 512, 1024];
/// `ComputeLocalShadowTier(kind, closeness, flags, force) -> tier`.
const LAMP_TIER: usize = 0x0011_7AB0;
/// push r14; push rsi; push rdi; push rbp; push rbx; sub rsp, 30h
const LAMP_TIER_ENTRY: [u8; 10] = [0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x30];
/// cmovne ecx, edx: lowers the tier of a lamp that has a close-up map by one.
const DEMOTE: usize = 0x0151_9270;
const DEMOTE_CODE: [u8; 3] = [0x0F, 0x45, 0xCA];
/// `ComputeBubbleSphere(ball: out [x, y, z, radius], f32, f32) -> bool`.
const LAMP_BALL: usize = 0x002E_E0F0;
/// push rsi; push rdi; push rbx; sub rsp, E0h
const LAMP_BALL_ENTRY: [u8; 10] = [0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xE0, 0x00, 0x00, 0x00];
/// The distance, in multiples of its range, up to which a lamp keeps its close-up map.
const KEEP_RATIO: usize = 0x0849_C024;
const KEEP_RATIO_TITLE: f32 = 2.25;

/// `mov [rdi+0xF4], eax`: stores the object's movement (eax, packed) in the object (rdi). `rsi`
/// points at its old matrix, whose position in whole metres is at `+0x30`; the title loads `rax`,
/// `rcx` and the flags anew before it reads them again.
const FIRST_SPEED: usize = 0x0008_FBD8;
const FIRST_SPEED_CODE: [u8; 6] = [0x89, 0x87, 0xF4, 0x00, 0x00, 0x00];
/// The same, with 0 for an object whose old position is 0, 0, 0 and for a move of 64 m or more in
/// one frame (the shared exponent in the top five bits is 22 or more then):
///
/// ```text
/// mov ecx, [rsi+0x30]; or ecx, [rsi+0x34]; or ecx, [rsi+0x38]; jz none
/// cmp eax, 22 << 27; jb keep
/// none: xor eax, eax
/// keep: mov [rdi+0xF4], eax; ret
/// ```
const FIRST_SPEED_STUB: [u8; 27] = [
    0x8B, 0x4E, 0x30, 0x0B, 0x4E, 0x34, 0x0B, 0x4E, 0x38, 0x74, 0x07, 0x3D, 0x00, 0x00, 0x00, 0xB0,
    0x72, 0x02, 0x31, 0xC0, 0x89, 0x87, 0xF4, 0x00, 0x00, 0x00, 0xC3,
];

static BASE: AtomicUsize = AtomicUsize::new(0);
static HALF_SIZE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SPLITS_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LAMP_TIER_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LAMP_BALL_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static KEEP_FULL: AtomicBool = AtomicBool::new(false);
static TIER_BOOST: AtomicU32 = AtomicU32::new(0);
static LAST_SCALE: AtomicU32 = AtomicU32::new(0);
static LOOKS: AtomicU64 = AtomicU64::new(0);
static ASKED: AtomicU64 = AtomicU64::new(0);
static SPLIT_CALLS: AtomicU64 = AtomicU64::new(0);

fn means_on(value: &str) -> bool {
    matches!(value, "1" | "on" | "true" | "yes")
}

/// Parses `value`, if it lies in `range` and `fits`. Returns `None` for "off".
fn number<T: FromStr + PartialOrd + Copy>(
    name: &str,
    value: &str,
    range: RangeInclusive<T>,
    fits: impl Fn(T) -> bool,
) -> Option<T> {
    if matches!(value, "" | "0" | "off" | "stock" | "false" | "no") {
        return None;
    }
    let found = value
        .parse::<T>()
        .ok()
        .filter(|v| range.contains(v) && fits(*v));
    if found.is_none() {
        tracing::warn!("shadows: {name}={value} is out of range; the title's own value stays");
    }
    found
}

/// Lines are logged early, then about every three minutes.
fn time_to_log(calls: u64) -> bool {
    calls == 600 || calls.is_multiple_of(3600)
}

extern "system" fn half_size(manager: *const c_void) -> u8 {
    // SAFETY: `install` stored the original function, which has this signature.
    let original: extern "system" fn(*const c_void) -> u8 =
        unsafe { std::mem::transmute(HALF_SIZE_ORIGINAL.load(Ordering::Acquire)) };
    let wanted = original(manager) != 0;
    let asked = ASKED.fetch_add(u64::from(wanted), Ordering::Relaxed) + u64::from(wanted);
    let looks = LOOKS.fetch_add(1, Ordering::Relaxed) + 1;
    let keep = KEEP_FULL.load(Ordering::Relaxed);
    if time_to_log(looks) {
        let done = if keep {
            "kept at full size"
        } else {
            "left to the title"
        };
        tracing::info!("sun shadows: half size wanted in {asked} of {looks} frames, {done}");
    }
    u8::from(wanted && !keep)
}

extern "system" fn splits(lambda: f32) {
    // SAFETY: as in `half_size`.
    let original: extern "system" fn(f32) =
        unsafe { std::mem::transmute(SPLITS_ORIGINAL.load(Ordering::Acquire)) };
    // Only ever extends the range: 0 and values below ours are special cases of the title.
    let ours = larp_hle::shadows::lambda();
    let used = if ours > 0.0 { lambda.min(ours) } else { lambda };
    original(used);
    if time_to_log(SPLIT_CALLS.fetch_add(1, Ordering::Relaxed) + 1) {
        let at = BASE.load(Ordering::Acquire) + REACHES;
        // SAFETY: five floats in the title's own data, just written by `original`.
        let [_, a, b, c, d] = unsafe { std::ptr::read_unaligned(at as *const [f32; 5]) };
        tracing::info!(
            "sun shadows: maps reach {a:.1}, {b:.1}, {c:.1} and {d:.1} m (lambda {lambda:.2} made {used:.2})"
        );
    }
}

extern "system" fn lamp_tier(kind: u32, closeness: f32, flags: u32, force: u8) -> u8 {
    // SAFETY: as in `half_size`.
    let original: extern "system" fn(u32, f32, u32, u8) -> u8 =
        unsafe { std::mem::transmute(LAMP_TIER_ORIGINAL.load(Ordering::Acquire)) };
    let boost = f32::from_bits(TIER_BOOST.load(Ordering::Relaxed));
    let closer = if closeness > 0.0 {
        closeness * boost
    } else {
        closeness
    };
    original(kind, closer, flags, force)
}

extern "system" fn lamp_ball(ball: *mut [f32; 4], a: f32, b: f32) -> u8 {
    // SAFETY: as in `half_size`.
    let original: extern "system" fn(*mut [f32; 4], f32, f32) -> u8 =
        unsafe { std::mem::transmute(LAMP_BALL_ORIGINAL.load(Ordering::Acquire)) };
    let found = original(ball, a, b);
    if found != 0 && !ball.is_null() {
        let scale = larp_hle::shadows::lamp_range();
        if LAST_SCALE.swap(scale.to_bits(), Ordering::Relaxed) != scale.to_bits() {
            let at = BASE.load(Ordering::Acquire) + KEEP_RATIO;
            // SAFETY: the title's own float in its data, set before it ever finds a ball.
            unsafe { std::ptr::write_unaligned(at as *mut f32, KEEP_RATIO_TITLE * scale) };
        }
        if scale > 1.0 {
            // SAFETY: the four floats `original` has just filled in.
            unsafe { (*ball)[3] *= scale };
        }
    }
    found
}

fn sizes(of: [u32; 4]) -> [u8; 16] {
    let mut bytes = [0; 16];
    for (to, size) in bytes.chunks_exact_mut(4).zip(of) {
        to.copy_from_slice(&size.to_le_bytes());
    }
    bytes
}

/// Replaces `old` with `new`, or logs that the title has something else there.
fn put(at: usize, old: &[u8], new: &[u8], done: &str) {
    // SAFETY: `install` is called for this exact build before the title runs, and each
    // place it names holds whole instructions or data of the lengths given.
    match unsafe { larp_loader::patch(at, old, new) } {
        Ok(()) => tracing::info!("{done}"),
        Err(e) => tracing::warn!("not placed: {done}: {e}"),
    }
}

/// Installs `hook` at the title's function that starts with `entry`.
fn hook(at: usize, entry: &[u8], hook: usize, original: &AtomicUsize, done: &str) {
    // SAFETY: as in `put`; each entry is whole instructions without branches or
    // RIP-relative operands, and each hook has its function's signature.
    match unsafe { larp_loader::detour(at, entry, &[], hook, original) } {
        Ok(()) => tracing::info!("{done}"),
        Err(e) => tracing::warn!("not placed: {done}: {e}"),
    }
}

/// Installs what the environment asks for. Everything compares the title's bytes first and leaves
/// them alone if they differ. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if blake3_hex != RETAIL_BUILD {
        return;
    }
    BASE.store(base, Ordering::Release);
    let set = |name: &str| {
        std::env::var(name)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
    };
    let decimal = |name: &str, range| number::<f32>(name, &set(name), range, |_| true);
    let size = |name: &str, range, step: u32| {
        number::<u32>(name, &set(name), range, |v| v.is_multiple_of(step))
    };

    larp_hle::shadows::init();
    let half = set("LARP_CSM_NO_HALFRES");
    if means_on(&half) || half == "watch" {
        KEEP_FULL.store(half != "watch", Ordering::Relaxed);
        let done = if half == "watch" {
            "sun shadows: counting half size only (LARP_CSM_NO_HALFRES=watch)"
        } else {
            "sun shadows: always full size (LARP_CSM_NO_HALFRES=1)"
        };
        hook(
            base + HALF_SIZE,
            &HALF_SIZE_ENTRY,
            half_size as *const () as usize,
            &HALF_SIZE_ORIGINAL,
            done,
        );
    }
    if means_on(&set("LARP_FIRST_SPEED")) {
        // SAFETY: as in `put`; no branch enters the instruction but at its start, and the stub
        // changes only what the title loads anew.
        match unsafe {
            larp_loader::call_stub(base + FIRST_SPEED, &FIRST_SPEED_CODE, &FIRST_SPEED_STUB)
        } {
            Ok(()) => tracing::info!(
                "shadows: no velocity for objects without a previous position (LARP_FIRST_SPEED=1)"
            ),
            Err(e) => tracing::warn!(
                "not placed: shadows: no velocity for objects without a previous position: {e}"
            ),
        }
    }
    if let Some(lambda) = decimal("LARP_CSM_LAMBDA", 0.5..=0.95) {
        let done = format!("sun shadows: sharp range widened (LARP_CSM_LAMBDA={lambda:.2})");
        hook(
            base + SPLITS,
            &SPLITS_ENTRY,
            splits as *const () as usize,
            &SPLITS_ORIGINAL,
            &done,
        );
    }
    if means_on(&set("LARP_CSM_FULL_FRUSTUM")) {
        let done = "sun shadows: sharpest map covers the whole view (LARP_CSM_FULL_FRUSTUM=1)";
        put(base + SUN_BALL, &SUN_BALL_CALL, &NO_BALL, done);
    }
    if let Some(high) = size("LARP_CSM_RES", 1024..=4096, 256) {
        let [low, medium, was, ultra] = SUN_SIZES_TITLE;
        let done = format!("sun shadows: maps at {high} instead of {was} (LARP_CSM_RES)");
        put(
            base + SUN_SIZES,
            &sizes(SUN_SIZES_TITLE),
            &sizes([low, medium, high, ultra]),
            &done,
        );
    }
    if let Some(boost) = decimal("LARP_LOCAL_TIER_BOOST", 1.0..=10.0) {
        TIER_BOOST.store(boost.to_bits(), Ordering::Relaxed);
        let done = format!("lamp shadows: sharp from further away (LARP_LOCAL_TIER_BOOST={boost})");
        hook(
            base + LAMP_TIER,
            &LAMP_TIER_ENTRY,
            lamp_tier as *const () as usize,
            &LAMP_TIER_ORIGINAL,
            &done,
        );
    }
    if means_on(&set("LARP_LOCAL_NO_DEMOTE")) {
        let done = "lamp shadows: near lamps keep their sharp map (LARP_LOCAL_NO_DEMOTE=1)";
        put(base + DEMOTE, &DEMOTE_CODE, &[0x90; 3], done);
    }
    if let Some(scale) = decimal("LARP_LOCAL_BUBBLE_SCALE", 1.0..=6.0) {
        let done = format!("lamp shadows: close-up range times {scale} (LARP_LOCAL_BUBBLE_SCALE)");
        hook(
            base + LAMP_BALL,
            &LAMP_BALL_ENTRY,
            lamp_ball as *const () as usize,
            &LAMP_BALL_ORIGINAL,
            &done,
        );
    }
    if let Some(to) = size("LARP_LOCAL_RES", 256..=1024, 128) {
        let [low, was, _, ultra] = LAMP_SIZES_TITLE;
        let done = format!("lamp shadows: maps at {to} instead of {was} (LARP_LOCAL_RES)");
        put(
            base + LAMP_SIZES,
            &sizes(LAMP_SIZES_TITLE),
            &sizes([low, to, to, ultra]),
            &done,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{LAMP_SIZES_TITLE, SUN_SIZES_TITLE, means_on, number, sizes};

    #[test]
    fn only_values_that_fit_are_taken() {
        let lambda = |v| number::<f32>("L", v, 0.5..=0.95, |_| true);
        assert_eq!(
            (lambda("0.78"), lambda("stock"), lambda("")),
            (Some(0.78), None, None)
        );
        for bad in ["0.2", "1", "-0.8", "nan", "inf", "wide"] {
            assert_eq!(lambda(bad), None, "{bad:?}");
        }
        let size = |v| number::<u32>("S", v, 1024..=4096, |s| s % 256 == 0);
        assert_eq!(
            (size("2560"), size("2500"), size("8192"), size("off")),
            (Some(2560), None, None, None)
        );
        assert!(
            means_on("1")
                && means_on("yes")
                && !means_on("0")
                && !means_on("")
                && !means_on("watch")
        );
    }

    #[test]
    fn the_tables_are_the_titles_bytes() {
        assert_eq!(
            sizes(SUN_SIZES_TITLE),
            [0, 6, 0, 0, 0, 5, 0, 0, 0, 8, 0, 0, 0, 16, 0, 0]
        );
        assert_eq!(
            sizes(LAMP_SIZES_TITLE),
            [0x80, 1, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 4, 0, 0]
        );
    }
}
