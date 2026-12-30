//! Two shadow settings that F10 changes live, in hundredths; 0 is the title's own value.
//! `apps/larp` (`shadow_tuning.rs`) applies them if their variables were set at start.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

static LAMBDA: AtomicU32 = AtomicU32::new(0);
static LAMPS: AtomicU32 = AtomicU32::new(0);

/// Parses a decimal number into hundredths if it lies between `least` and `most`; 0 otherwise.
fn hundredths(value: Option<&str>, least: u32, most: u32) -> u32 {
    let read = value
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v > 0.0);
    read.map(|v| (v * 100.0).round() as u32)
        .filter(|v| (least..=most).contains(v))
        .unwrap_or(0)
}

/// Reads the two variables. Call before the title runs.
pub fn init() {
    let var =
        |name: &str, least, most| hundredths(std::env::var(name).ok().as_deref(), least, most);
    set_lambda_percent(var("LARP_CSM_LAMBDA", 50, 95));
    set_lamps_percent(var("LARP_LOCAL_BUBBLE_SCALE", 100, 600));
}

/// The split parameter of the sun's four cascades; 0.0: the title's own.
pub fn lambda() -> f32 {
    LAMBDA.load(Relaxed) as f32 / 100.0
}

pub fn lambda_percent() -> u32 {
    LAMBDA.load(Relaxed)
}

pub fn set_lambda_percent(to: u32) {
    LAMBDA.store(to.min(95), Relaxed);
}

/// The factor for the range in which lamps keep their close-up map; 1.0: the title's own.
pub fn lamp_range() -> f32 {
    LAMPS.load(Relaxed).max(100) as f32 / 100.0
}

pub fn lamps_percent() -> u32 {
    LAMPS.load(Relaxed)
}

pub fn set_lamps_percent(to: u32) {
    LAMPS.store(to.min(600), Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_values_that_fit_are_read() {
        assert_eq!(
            [
                Some("0.78"),
                Some(" 0.95 "),
                Some("1"),
                Some("0.2"),
                Some("off"),
                Some("nan"),
                None
            ]
            .map(|v| hundredths(v, 50, 95)),
            [78, 95, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            [Some("2.50"), Some("1"), Some("9")].map(|v| hundredths(v, 100, 600)),
            [250, 100, 0]
        );
    }
}
