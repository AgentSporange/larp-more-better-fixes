//! Enlarges a small pool of the title's that can run out in a long session
//! (`LARP_SMALLPOOL_SCALE=<n>`, 2 to 64; off by default).
//!
//! The allocation at title+0x3E42545 reads the free list of a pool of 16-byte elements and stops
//! the title (`int3` at title+0x3E425DA) when the list is empty. Two sessions on one PC ended that
//! way, after 61 and 69 minutes (issue #345). The pool is created once at start, with the count
//! from the title's configuration. The switch multiplies that count, up to what the pool's 16-bit
//! indices allow: 1.6 times the title's 40,000, for 400 KB.
//!
//! After pull request #873. The title looks up the size of every pool with one function, so only
//! this pool's call of it is redirected: the one call in its constructor that goes to the lookup,
//! after the pool's hash. If there is not exactly one, nothing is changed.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const SWITCH: &str = "LARP_SMALLPOOL_SCALE";
/// BLAKE3 hash of the only build these addresses apply to.
const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
/// The pool's constructor, and the title's lookup of a pool's size: `(table, buckets, hash,
/// default) -> count`.
const MAKER: std::ops::Range<usize> = 0x05DC_1000..0x05DC_1061;
const LOOKUP: usize = 0x050C_EF40;
/// Hash of the pool's name in the title's configuration.
const HASH: u32 = 0xFD0C_01EF;
/// Upper limit: below the 0xFFFE that marks an empty list, which is as far as the pool's 16-bit
/// index goes. The title asks for 40,000.
const MOST: u32 = 0xFF00;

static LOOKUP_AT: AtomicUsize = AtomicUsize::new(0);
static SCALE: AtomicU32 = AtomicU32::new(1);

fn scale_of(value: Option<&str>) -> Option<u32> {
    value?.trim().parse().ok().filter(|n| (2..=64).contains(n))
}

/// The count the pool is created with: never less than the title asks for.
fn scaled(count: u32, scale: u32) -> u32 {
    count.saturating_mul(scale).min(MOST).max(count)
}

/// Finds the call in `code` (at address `start`) that looks up the pool's size, and its bytes.
fn find_call(code: &[u8], start: usize) -> Option<(usize, [u8; 5])> {
    let mut calls = code.windows(5).enumerate().filter_map(|(at, w)| {
        let bytes: [u8; 5] = w.try_into().ok()?;
        let distance = i32::from_le_bytes([w[1], w[2], w[3], w[4]]);
        (w[0] == 0xE8 && (start + at + 5).checked_add_signed(distance as isize) == Some(LOOKUP))
            .then_some((at, bytes))
    });
    let found = calls.next()?;
    (calls.next().is_none() && code[..found.0].windows(4).any(|w| w == HASH.to_le_bytes()))
        .then_some(found)
}

extern "system" fn size_looked_up(table: usize, buckets: u32, hash: u32, default: u32) -> u32 {
    // SAFETY: the title's own lookup, with its own arguments; `install` stored where it is.
    let lookup: extern "system" fn(usize, u32, u32, u32) -> u32 =
        unsafe { std::mem::transmute(LOOKUP_AT.load(Ordering::Acquire)) };
    let count = lookup(table, buckets, hash, default);
    if hash != HASH {
        return count;
    }
    let made = scaled(count, SCALE.load(Ordering::Relaxed));
    if made > count {
        tracing::info!("small pool: {made} elements instead of {count} ({SWITCH})");
    } else {
        tracing::warn!("small pool: unchanged, {count} elements ({SWITCH})");
    }
    made
}

/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let Some(scale) = scale_of(std::env::var(SWITCH).ok().as_deref()) else {
        return;
    };
    if blake3_hex != RETAIL_BUILD {
        return;
    }
    // SAFETY: this exact build, mapped at `base`.
    let code =
        unsafe { std::slice::from_raw_parts((base + MAKER.start) as *const u8, MAKER.len()) };
    let Some((at, bytes)) = find_call(code, MAKER.start) else {
        tracing::warn!("small pool: not found in the title, not changed");
        return;
    };
    LOOKUP_AT.store(base + LOOKUP, Ordering::Release);
    SCALE.store(scale, Ordering::Relaxed);
    let site = MAKER.start + at;
    // SAFETY: a direct call of the lookup, its bytes just read; the hook has the lookup's
    // signature, and no title code runs yet.
    match unsafe {
        larp_loader::call_site(base + site, &bytes, size_looked_up as *const () as usize)
    } {
        Ok(()) => tracing::info!("small pool: scale {scale} requested ({SWITCH})"),
        Err(e) => tracing::warn!("small pool: not changed at title+{site:#x}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_scale_that_makes_sense_counts() {
        assert_eq!(
            [
                None,
                Some(""),
                Some("0"),
                Some("1"),
                Some(" 4 "),
                Some("64"),
                Some("65"),
                Some("off")
            ]
            .map(scale_of),
            [None, None, None, None, Some(4), Some(64), None, None]
        );
        assert_eq!(
            (scaled(1000, 4), scaled(20000, 4), scaled(40000, 4)),
            (4000, 0xFF00, 0xFF00)
        );
    }

    #[test]
    fn the_call_is_found_only_where_there_is_no_doubt() {
        let start = MAKER.start;
        let call = |at: usize| {
            let mut bytes = [0xE8, 0, 0, 0, 0];
            bytes[1..]
                .copy_from_slice(&((LOOKUP as i64 - (start + at + 5) as i64) as i32).to_le_bytes());
            bytes
        };
        let mut code = vec![0x90u8; MAKER.len()];
        code[10..14].copy_from_slice(&HASH.to_le_bytes());
        code[30..35].copy_from_slice(&call(30));
        assert_eq!(find_call(&code, start), Some((30, call(30))));
        let mut two = code.clone();
        two[50..55].copy_from_slice(&call(50));
        assert_eq!(find_call(&two, start), None, "two calls");
        code[10..14].fill(0x90);
        assert_eq!(find_call(&code, start), None, "another pool");
    }
}
