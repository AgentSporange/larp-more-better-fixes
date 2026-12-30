//! Fixes two rendering faults of the title's own (`LARP_PICTURE_FAULTS=1`; off by default). Build
//! 1.0.2.1 only, and each only if its code matches the code analysed here.
//!
//! - *Small objects near the player flicker.* The title keeps objects within a volume around the
//!   player in full detail. It derives that volume from the four far corners of the view, some
//!   10,000 units away, and unprojects each through three matrices in single precision, which is
//!   exhausted at that distance. The corners therefore jump by hundreds of units from frame to
//!   frame while the camera stands still, and an object at the edge of the volume is missing for
//!   single frames. The far corner is computed again here in double precision, from the same
//!   matrices. Eight calls ask for these corners; no other call is changed.
//! - *Windows are black from under water.* Glass is drawn a second time after the water, with a
//!   copy of the scene behind it, and the title then binds its black texture over that copy.
//!
//! Ported from `near_detail.rs` and `picture_fixes.rs` of clancy-larp 2.2.0 by ka1qux and
//! contributors (<https://github.com/ka1qux/clancy-larp>), which names MandyFR's mandy (commit
//! d41df1c7c by OreoFR) and Coroq's coroq (commit 761f18cf) as its sources. All GPL-3.0-or-later.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const SWITCH: &str = "LARP_PICTURE_FAULTS";
/// BLAKE3 hash of the only build these addresses apply to.
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// `(view, x, y, near, far)`, a leaf function: its address, its length and the FNV-1a hash of its
/// bytes. It is compared, not changed.
const CORNER: (usize, usize, u64) = (0x55C_A220, 964, 0x50F0_F85C_1E64_7A6C);
/// The calls for the volume: four for a perspective view, then four for an orthographic one.
const CALLS: [usize; 8] = [
    0xA1_C6C9, 0xA1_C6E6, 0xA1_C703, 0xA1_C720, 0xA1_C8AB, 0xA1_C8CD, 0xA1_C8EF, 0xA1_C914,
];
/// Offsets of three 4x4 matrices in a view, for row vectors: view, projection and viewport.
const MATRICES: [usize; 3] = [0x40, 0x80, 0x200];

/// `mov eax, esi; or eax, 20h; cmp eax, 2Bh`: glass, or glass in a mirror, gets the black texture.
/// `esi` is the pass, `edi` whether it is the one after the water.
const BLACK_BEHIND: (usize, [u8; 8]) =
    (0x20_5046, [0x89, 0xF0, 0x83, 0xC8, 0x20, 0x83, 0xF8, 0x2B]);
/// `lea eax, [rsi-0Bh]; and al, 0DFh; or al, dil`: the same, but not after the water.
const SCENE_BEHIND: [u8; 8] = [0x8D, 0x46, 0xF5, 0x24, 0xDF, 0x40, 0x08, 0xF8];
/// The code around it, so that `esi` and `edi` are what they are taken for.
const GLASS_AROUND: [(usize, &[u8]); 3] = [
    (0x20_4CC0, &[0x89, 0xD6]),
    (0x20_4CD8, &[0x44, 0x89, 0xCF, 0x44, 0x89, 0xC5]),
    (
        0x20_504E,
        &[
            0x0F, 0x84, 0xEA, 0x02, 0x00, 0x00, 0x89, 0xE9, 0x89, 0xFA, 0x41, 0x89, 0xD8,
        ],
    ),
];

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3)
    })
}

/// The bytes of the call at `at` of the function above.
fn call_of(at: usize) -> [u8; 5] {
    let to = (CORNER.0 as i64 - (at as i64 + 5)) as i32;
    let mut code = [0xE8; 5];
    code[1..].copy_from_slice(&to.to_le_bytes());
    code
}

/// The title's function: a position on screen in pixels, and its points on the near and far planes
/// in world space, each with a fourth component of 1.
type Corner = unsafe extern "system" fn(*const u8, f32, f32, *mut [f32; 4], *mut [f32; 4]);

static TITLE: AtomicUsize = AtomicUsize::new(0);
static ASKED: AtomicU32 = AtomicU32::new(0);
/// The largest error of the title's far corner, as the bits of a non-negative float: these compare
/// as the floats do.
static OFF: AtomicU32 = AtomicU32::new(0);
/// Corners after which the log reports the error: some two minutes.
const SAY_AFTER: u32 = 30_000;

type Matrix = [[f64; 4]; 4];

/// `first`, followed by `then`.
fn product(first: &Matrix, then: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| first[r][k] * then[k][c]).sum()))
}

fn determinant(m: &Matrix) -> f64 {
    let pair = |r: usize, a: usize, b: usize| m[r][a] * m[r + 1][b] - m[r][b] * m[r + 1][a];
    pair(0, 0, 1) * pair(2, 2, 3) - pair(0, 0, 2) * pair(2, 1, 3)
        + pair(0, 0, 3) * pair(2, 1, 2)
        + pair(0, 1, 2) * pair(2, 0, 3)
        - pair(0, 1, 3) * pair(2, 0, 2)
        + pair(0, 2, 3) * pair(2, 0, 1)
}

/// The world position that `to_screen` maps to `on_screen`, by Cramer's rule, or `None` if there is
/// none.
fn seen_through(to_screen: &Matrix, on_screen: [f64; 4]) -> Option<[f32; 4]> {
    let [x, y, z, w] = std::array::from_fn(|row| {
        let mut replaced = *to_screen;
        replaced[row] = on_screen;
        determinant(&replaced)
    });
    let [x, y, z] = [x / w, y / w, z / w].map(|v| v as f32);
    [x, y, z]
        .iter()
        .all(|v| v.is_finite())
        .then_some([x, y, z, 1.0])
}

/// The far-plane point behind (`x`, `y`) on screen.
///
/// # Safety
/// `view` is one of the game's views.
unsafe fn far_point(view: *const u8, x: f32, y: f32) -> Option<[f32; 4]> {
    // SAFETY: by the contract.
    let [camera, lens, screen]: [Matrix; 3] = MATRICES.map(|at| {
        unsafe { view.add(at).cast::<[[f32; 4]; 4]>().read_unaligned() }
            .map(|row| row.map(f64::from))
    });
    seen_through(
        &product(&product(&camera, &lens), &screen),
        [f64::from(x), f64::from(y), 1.0, 1.0],
    )
}

/// Replaces the title's function in the eight calls.
///
/// # Safety
/// Called by the game alone, with the arguments of the function it stands for.
unsafe extern "system" fn corner(
    view: *const u8,
    x: f32,
    y: f32,
    near: *mut [f32; 4],
    far: *mut [f32; 4],
) {
    // SAFETY: the game's function was stored before the first call was changed, and these are its
    // arguments; it has just read the view and written the point.
    unsafe {
        std::mem::transmute::<usize, Corner>(TITLE.load(Ordering::Acquire))(view, x, y, near, far);
        let Some(point) = far_point(view, x, y) else {
            return;
        };
        let was = far.read_unaligned();
        let off = (0..3)
            .map(|i| (was[i] - point[i]).abs())
            .fold(0.0, f32::max);
        if off.is_finite() {
            OFF.fetch_max(off.to_bits(), Ordering::Relaxed);
        }
        if ASKED.fetch_add(1, Ordering::Relaxed) + 1 == SAY_AFTER {
            tracing::info!(
                "picture faults: the title's far corners of the view were off by up to {:.0} units ({SWITCH})",
                f32::from_bits(OFF.load(Ordering::Relaxed))
            );
        }
        far.write_unaligned(point);
    }
}

/// Installs both fixes in the image at `base` whose BLAKE3 is `blake3_hex`. Call before the title's
/// code runs.
pub fn install(blake3_hex: &str, base: usize) {
    if std::env::var(SWITCH).ok().as_deref().map(str::trim) != Some("1") {
        return;
    }
    if blake3_hex != RETAIL_BUILD {
        tracing::warn!("picture faults: unsupported title build, not installed ({SWITCH})");
        return;
    }
    // SAFETY: the retail image (its hash), mapped at `base`.
    let code = |at: usize, len: usize| unsafe {
        std::slice::from_raw_parts((base + at) as *const u8, len)
    };
    let mut mended = 0;
    if fnv(code(CORNER.0, CORNER.1)) == CORNER.2
        && CALLS.iter().all(|&at| code(at, 5) == call_of(at))
    {
        TITLE.store(base + CORNER.0, Ordering::Release);
        // SAFETY: direct calls of this image, compared above; none of them runs yet, and the hook
        // has the signature of the function they call. One call alone is as good as eight.
        let put = CALLS.iter().try_for_each(|&at| unsafe {
            larp_loader::call_site(base + at, &call_of(at), corner as *const () as usize)
        });
        match put {
            Ok(()) => mended += 1,
            Err(e) => tracing::warn!(
                "picture faults: flicker of small objects: not fixed: {e} ({SWITCH})"
            ),
        }
    }
    if GLASS_AROUND
        .iter()
        .all(|&(at, bytes)| code(at, bytes.len()) == bytes)
    {
        // SAFETY: as long as the test it stands for, compared by the loader, and it ends in the
        // flag that the next jump reads.
        match unsafe { larp_loader::patch(base + BLACK_BEHIND.0, &BLACK_BEHIND.1, &SCENE_BEHIND) } {
            Ok(()) => mended += 1,
            Err(e) => tracing::warn!(
                "picture faults: black windows from under water: not fixed: {e} ({SWITCH})"
            ),
        }
    }
    tracing::info!("picture faults: {mended} of 2 fixes installed ({SWITCH})");
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [2560.0, 1440.0];
    const NEAR: f64 = 0.05;
    const FAR: f64 = 10_000.0;
    /// Tangents of the half angles of view, horizontal and vertical.
    const HALF: [f64; 2] = [0.8, 0.45];
    const EYE: [f64; 3] = [-3805.5, -6096.5, 12.5];

    /// A view as the title stores it, in single precision: the camera at `EYE`, turned by `turn`,
    /// with a projection jitter of `jitter` pixels.
    fn view(turn: f64, jitter: [f64; 2]) -> Vec<u8> {
        let (sin, cos) = turn.sin_cos();
        let axes = [[cos, sin, 0.0], [0.0, 0.0, 1.0], [sin, -cos, 0.0]];
        let mut camera = [[0.0; 4]; 4];
        for (c, axis) in axes.iter().enumerate() {
            for r in 0..3 {
                camera[r][c] = axis[r];
                camera[3][c] -= axis[r] * EYE[r];
            }
        }
        camera[3][3] = 1.0;
        let size = SIZE.map(f64::from);
        let deep = FAR / (NEAR - FAR);
        let lens = [
            [1.0 / HALF[0], 0.0, 0.0, 0.0],
            [0.0, 1.0 / HALF[1], 0.0, 0.0],
            [
                2.0 * jitter[0] / size[0],
                2.0 * jitter[1] / size[1],
                deep,
                -1.0,
            ],
            [0.0, 0.0, deep * NEAR, 0.0],
        ];
        let [w, h] = size.map(|v| v / 2.0);
        let screen = [
            [w, 0.0, 0.0, 0.0],
            [0.0, -h, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [w, h, 0.0, 1.0],
        ];
        let mut bytes = vec![0xA5; 0x240];
        for (at, m) in MATRICES.into_iter().zip([camera, lens, screen]) {
            for (i, value) in m.iter().flatten().enumerate() {
                bytes[at + 4 * i..at + 4 * i + 4].copy_from_slice(&(*value as f32).to_le_bytes());
            }
        }
        bytes
    }

    #[test]
    fn the_far_corners_hold_still_and_are_where_the_lens_puts_them() {
        let corners = [[0.0, 0.0], [SIZE[0], 0.0], SIZE, [0.0, SIZE[1]]];
        for turn in [0.3_f64, 1.9, 4.4] {
            let (sin, cos) = turn.sin_cos();
            for at in corners {
                // SAFETY: a view of ours with every matrix in it.
                let seen = |jitter| {
                    unsafe { far_point(view(turn, jitter).as_ptr(), at[0], at[1]) }
                        .expect("a point")
                };
                let still = seen([0.0, 0.0]);
                for jitter in [[0.25, -0.17], [-0.375, 0.28], [0.125, 0.39], [-0.44, -0.06]] {
                    let moved = seen(jitter);
                    assert!(
                        (0..3).all(|i| (moved[i] - still[i]).abs() < 10.0),
                        "{turn} {at:?} {jitter:?}: {still:?} {moved:?}"
                    );
                }
                let side = [
                    2.0 * f64::from(at[0] / SIZE[0]) - 1.0,
                    1.0 - 2.0 * f64::from(at[1] / SIZE[1]),
                ];
                // The far plane that results from the title's rounded values is up to 2% off the
                // nominal one.
                let expected = [
                    EYE[0] + FAR * (side[0] * HALF[0] * cos - sin),
                    EYE[1] + FAR * (side[0] * HALF[0] * sin + cos),
                    EYE[2] + FAR * side[1] * HALF[1],
                ];
                assert!(
                    (0..3).all(|i| (f64::from(still[i]) - expected[i]).abs() < 0.03 * FAR),
                    "{turn} {at:?}: {still:?}, not {expected:?}"
                );
            }
        }
        let mut flat = view(0.3, [0.0, 0.0]);
        flat[MATRICES[1]..MATRICES[1] + 64].fill(0);
        // SAFETY: as above.
        assert_eq!(unsafe { far_point(flat.as_ptr(), 0.0, 0.0) }, None);
    }
}
