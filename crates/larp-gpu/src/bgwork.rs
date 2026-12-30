//! Background shader work of the graphics driver (`LARP_D3D_BG_WORK=1`, `LARP_DRIVER_TUNING=1`;
//! both off by default).
//!
//! A driver first compiles a shader quickly and then again with more optimisation in the
//! background, where it may also measure the running shader. LMB forbids both as soon as Windows'
//! Developer Mode is on, because NVIDIA's threads for it took up to a third of the processor for
//! minutes. On a system whose graphics card is the limit, that is the wrong trade.
//!
//! `LARP_DRIVER_TUNING=1` in addition is for a session that lets the driver learn. The driver may
//! measure in ways that cost performance, and every [`EVERY`] it is told to apply what it has
//! measured (`ID3D12Device6::SetBackgroundProcessingMode`).

use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Interface;

const EVERY: Duration = Duration::from_secs(45);
/// The most rounds: a quarter of an hour.
const ROUNDS: u32 = 20;
/// How long the driver may take to recompile, ms.
const TAKES: u32 = 40_000;

fn on(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "on"))
}

/// Whether to continue after `round` rounds, the last `idle` of which brought nothing new.
fn goes_on(round: u32, idle: u32) -> bool {
    round < ROUNDS && idle < 3
}

/// Logs what the driver may do, and starts the measurements if they are asked for. `developer`:
/// Windows' Developer Mode is on, without which the mode cannot be set.
pub(crate) fn start(device: &ID3D12Device, developer: bool) {
    let set = |name: &str| std::env::var(name).ok();
    // (LMB checks for exactly this value.)
    if set("LARP_D3D_BG_WORK").as_deref() != Some("1") {
        return;
    }
    tracing::info!(
        developer,
        "host device: background shader optimisation allowed (LARP_D3D_BG_WORK=1)"
    );
    if !developer || !on(set("LARP_DRIVER_TUNING").as_deref()) {
        return;
    }
    let Ok(device) = device.cast::<ID3D12Device6>() else {
        tracing::info!("host device: driver measurements need ID3D12Device6 (LARP_DRIVER_TUNING)");
        return;
    };
    // SAFETY: a call without pointers on a live device.
    let asked = unsafe {
        device.SetBackgroundProcessingMode(
            D3D12_BACKGROUND_PROCESSING_MODE_ALLOW_INTRUSIVE_MEASUREMENTS,
            D3D12_MEASUREMENTS_ACTION_KEEP_ALL,
            None,
            None,
        )
    };
    if let Err(error) = asked {
        tracing::info!(%error, "host device: the driver refused measurements (LARP_DRIVER_TUNING)");
        return;
    }
    tracing::info!("host device: driver measurements started (LARP_DRIVER_TUNING)");
    let measure = move || {
        let (mut round, mut idle) = (0, 0);
        while goes_on(round, idle) {
            std::thread::sleep(EVERY);
            round += 1;
            let mut more = windows::core::BOOL(0);
            // SAFETY: an event of ours that is closed after the wait, and a place for the answer
            // that lives through the call.
            let done = unsafe {
                CreateEventW(None, true, false, None).and_then(|event| {
                    let told = device.SetBackgroundProcessingMode(
                        D3D12_BACKGROUND_PROCESSING_MODE_ALLOW_INTRUSIVE_MEASUREMENTS,
                        D3D12_MEASUREMENTS_ACTION_COMMIT_RESULTS,
                        Some(event),
                        Some(&raw mut more),
                    );
                    let done = told.is_ok() && WaitForSingleObject(event, TAKES) == WAIT_OBJECT_0;
                    // (After a timeout the driver may still signal the event, so it is not closed.)
                    if done || told.is_err() {
                        let _ = CloseHandle(event);
                    }
                    told.map(|()| done)
                })
            };
            idle = if more.as_bool() { 0 } else { idle + 1 };
            match done {
                Ok(done) => tracing::info!(
                    round,
                    done,
                    wants_more = more.as_bool(),
                    "host device: driver measurements applied (LARP_DRIVER_TUNING)"
                ),
                Err(error) => {
                    tracing::info!(%error, round, "host device: driver measurements not applied (LARP_DRIVER_TUNING)");
                    break;
                }
            }
        }
        // Back to the default mode.
        // SAFETY: as above.
        let _ = unsafe {
            device.SetBackgroundProcessingMode(
                D3D12_BACKGROUND_PROCESSING_MODE_ALLOWED,
                D3D12_MEASUREMENTS_ACTION_KEEP_ALL,
                None,
                None,
            )
        };
    };
    if let Err(error) = std::thread::Builder::new()
        .name("driver tuning".into())
        .spawn(measure)
    {
        tracing::warn!(%error, "host device: no thread for driver measurements (LARP_DRIVER_TUNING)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_measures_until_there_is_nothing_new() {
        assert!(on(Some("1")) && on(Some(" on ")) && !on(Some("0")) && !on(Some("")) && !on(None));
        assert!(goes_on(0, 0) && goes_on(19, 2) && !goes_on(20, 0) && !goes_on(5, 3));
    }
}
