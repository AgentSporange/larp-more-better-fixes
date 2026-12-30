//! Reproducible conditions for benchmark drives and flights. Each setting is off by default:
//!
//! - `LARP_TEST_WEATHER=<name>` (such as `sunny`): fixed weather. Rain, fog and clouds change the
//!   cost of a frame, and clouds hide the sun's shadows.
//! - `LARP_TEST_CLOCK=<hour>[:<minute>]`: a fixed time of day. The sun's position decides the
//!   length of the shadows, and the hour the number of pedestrians and vehicles.
//! - `LARP_TEST_CALM=1`: no wanted level.
//! - `LARP_TEST_RECORD=<file>`: records the camera path, so that a scripted flight
//!   (`LARP_BENCH_ROUTE`) can repeat it.
//! - `LARP_TEST_PREVIEW=<seconds>`: once the time of the drive is up (`larp_gpu::drive`), replays
//!   the last part of that path, which shows whether such a flight works.
//!
//! All of it goes through the title's own script commands, once the world is visible. A mission
//! keeps the weather, the time and the police it brings.
//!
//! The dynamic weather fix (`LARP_WEATHER=fix`) takes weather that is held in free roam for stuck
//! and releases it after two minutes, so set `LARP_WEATHER=off` along with this.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use larp_game::hooks::WeatherGlobals;

use crate::spawn_spot::{Native, PLAYER_PED_ID, call_native, float_bits, from_vector};

// Handlers of the script natives in build 1.0.2.1. The first three are the same as in
// `bench_route`.
const IS_SCREEN_FADED_IN: Native = Native {
    rva: 0x3CD48C0,
    cells: 0,
};
const SET_WEATHER_TYPE: Native = Native {
    rva: 0x3E920D0,
    cells: 7,
};
const SET_CLOCK_TIME: Native = Native {
    rva: 0x3CD69A0,
    cells: 4,
};
const PAUSE_CLOCK: Native = Native {
    rva: 0x3CD53C0,
    cells: 2,
};
const SET_MAX_WANTED_LEVEL: Native = Native {
    rva: 0x3E90B70,
    cells: 1,
};
const GET_FINAL_RENDERED_CAM_COORD: Native = Native {
    rva: 0x3CD2F10,
    cells: 0,
};
const GET_FINAL_RENDERED_CAM_ROT: Native = Native {
    rva: 0x3CD3090,
    cells: 1,
};
const GET_FINAL_RENDERED_CAM_FOV: Native = Native {
    rva: 0x3CD2FD0,
    cells: 0,
};
const YAW_PITCH_ROLL: u64 = 2;

/// Interval for checking whether something has to be set, ms.
const LOOK_EVERY_MS: u64 = 500;
/// Interval for recording the camera, ms.
const RECORD_EVERY_MS: u64 = 200;
/// How long the world has to be visible first, ms.
const SETTLE_MS: u64 = 2000;
/// Interval for clearing the wanted level, ms.
const CALM_EVERY_MS: u64 = 5000;
/// If something has to be set this often, the title itself wants another value and keeps it.
const MOST_TIMES: u32 = 20;

/// The camera path: the file, and what a preview needs of it: time, position, pitch and yaw, the
/// angles as the title gives them ([`in_degrees`]).
struct Record {
    file: BufWriter<File>,
    way: Vec<[f32; 6]>,
    fov: f32,
}

struct Wanted {
    weather: Option<(String, u32)>,
    clock: Option<(u32, u32)>,
    calm: bool,
    record: Option<Mutex<Record>>,
    preview: Option<f32>,
    globals: WeatherGlobals,
    started: Instant,
}

static WANTED: OnceLock<Wanted> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static LOOKING: AtomicBool = AtomicBool::new(false);
static NEXT_LOOK_MS: AtomicU64 = AtomicU64::new(0);
static NEXT_RECORD_MS: AtomicU64 = AtomicU64::new(0);
static NEXT_CALM_MS: AtomicU64 = AtomicU64::new(0);
/// When the world became visible; 0 while it is not.
static SHOWN_AT_MS: AtomicU64 = AtomicU64::new(0);
/// How often the weather and the time have been set.
static WEATHER_TIMES: AtomicU32 = AtomicU32::new(0);
static CLOCK_TIMES: AtomicU32 = AtomicU32::new(0);
/// The title's index of the weather, once it is held.
static HELD: AtomicI32 = AtomicI32::new(-1);
/// Whether the time has been set since the world last became visible.
static CLOCK_SET: AtomicBool = AtomicBool::new(false);
/// The title's clock cannot be paused, so it is reset every time.
static CLOCK_RUNS: AtomicBool = AtomicBool::new(false);
/// The weather and the time that the current part of a scripted flight asks for. They replace the
/// ones above; unset: 0 and `NO_TIME`.
static ROUTE_WEATHER: AtomicU32 = AtomicU32::new(0);
static ROUTE_CLOCK: AtomicU32 = AtomicU32::new(NO_TIME);
const NO_TIME: u32 = u32::MAX;
static RECORDED: AtomicU32 = AtomicU32::new(0);
/// Whether recording is over: the preview has begun, or nothing is to be recorded.
static RECORDED_ALL: AtomicBool = AtomicBool::new(false);

/// Whether anything is asked for. One relaxed load where it isn't.
#[inline]
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Sets the weather a scripted flight asks for, which is held from now on.
pub fn take_weather(hash: u32) {
    if active() && hash != 0 && ROUTE_WEATHER.swap(hash, Ordering::Relaxed) != hash {
        HELD.store(-1, Ordering::Relaxed);
        WEATHER_TIMES.store(0, Ordering::Relaxed);
    }
}

/// Sets the time of day it asks for.
pub fn take_clock(hour: u32, minute: u32) {
    let time = hour * 60 + minute;
    if active() && ROUTE_CLOCK.swap(time, Ordering::Relaxed) != time {
        CLOCK_SET.store(false, Ordering::Relaxed);
        CLOCK_TIMES.store(0, Ordering::Relaxed);
    }
}

/// `14` or `14:30`.
fn parse_clock(value: &str) -> Option<(u32, u32)> {
    let (h, m) = value.trim().split_once(':').unwrap_or((value.trim(), "0"));
    let (h, m) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// Reads the variables. Call before the title runs, with the weather table of its build.
pub fn init(globals: WeatherGlobals) {
    let var = |name: &str| {
        let value = std::env::var(name).unwrap_or_default().trim().to_owned();
        (!matches!(value.to_ascii_lowercase().as_str(), "" | "0" | "off")).then_some(value)
    };
    let weather = var("LARP_TEST_WEATHER").and_then(|name| {
        let name = name.to_ascii_lowercase();
        match crate::bench_route::parse_weather_hash(&name) {
            Ok(hash) => Some((name, hash)),
            Err(_) => {
                tracing::warn!("test weather: unknown weather {name}");
                None
            }
        }
    });
    let clock = var("LARP_TEST_CLOCK").and_then(|value| {
        let time = parse_clock(&value);
        if time.is_none() {
            tracing::warn!("test clock: {value} is not a time");
        }
        time
    });
    let calm = var("LARP_TEST_CALM").is_some();
    let record = var("LARP_TEST_RECORD").and_then(|path| match File::create(&path) {
        Ok(file) => {
            tracing::info!("test drive: recording the camera path to {path}");
            let mut file = BufWriter::new(file);
            let _ = file.write_all(b"angles as the game gives them\n");
            Some(Mutex::new(Record {
                file,
                way: Vec::new(),
                fov: 50.0,
            }))
        }
        Err(e) => {
            tracing::warn!("test drive: camera path not recorded, {path}: {e}");
            None
        }
    });
    let preview = var("LARP_TEST_PREVIEW")
        .and_then(|s| s.parse().ok())
        .filter(|s| (5.0..=600.0).contains(s));
    if let Some((name, _)) = &weather {
        tracing::info!("test weather: {name} requested");
    }
    if let Some((h, m)) = clock {
        tracing::info!("test clock: {h}:{m:02} requested");
    }
    if calm {
        tracing::info!("test drive: no police requested");
    }
    if weather.is_none() && clock.is_none() && !calm && record.is_none() {
        return;
    }
    if WANTED
        .set(Wanted {
            weather,
            clock,
            calm,
            record,
            preview,
            globals,
            started: Instant::now(),
        })
        .is_ok()
    {
        ACTIVE.store(true, Ordering::Release);
    }
}

/// Called from the `PLAYER_PED_ID` hook, on the game's script thread.
pub fn on_script_tick(base: usize) {
    let Some(wanted) = WANTED.get() else { return };
    let now = wanted.started.elapsed().as_millis() as u64;
    let (look_now, record_now) = (
        now >= NEXT_LOOK_MS.load(Ordering::Relaxed),
        wanted.record.is_some()
            && now >= NEXT_RECORD_MS.load(Ordering::Relaxed)
            && !RECORDED_ALL.load(Ordering::Relaxed),
    );
    if !(look_now || record_now) || LOOKING.swap(true, Ordering::Acquire) {
        return;
    }
    if record_now {
        NEXT_RECORD_MS.store(now + RECORD_EVERY_MS, Ordering::Relaxed);
        if larp_gpu::drive::over() {
            RECORDED_ALL.store(true, Ordering::Relaxed);
            finish_record(wanted);
        } else if SHOWN_AT_MS.load(Ordering::Relaxed) != 0 {
            // SAFETY: on the live script thread, inside one of the game's own commands.
            unsafe { write_down(base, wanted, now) };
        }
    }
    if look_now {
        NEXT_LOOK_MS.store(now + LOOK_EVERY_MS, Ordering::Relaxed);
        // SAFETY: as above.
        unsafe { look(base, wanted, now.max(1)) };
    }
    LOOKING.store(false, Ordering::Release);
}

/// The index of the weather that is forced; -1 if the title follows its schedule.
unsafe fn forced(base: usize, wanted: &Wanted) -> i32 {
    unsafe { ((base + wanted.globals.force_type_idx) as *const i32).read_volatile() }
}

unsafe fn flag(at: usize) -> bool {
    unsafe { (at as *const u8).read_volatile() != 0 }
}

unsafe fn look(base: usize, wanted: &Wanted, now: u64) {
    let player = unsafe { call_native(base, PLAYER_PED_ID, &[]) }
        .is_some_and(|out| (out[0], out[1]) != (0, 0));
    let shown =
        unsafe { call_native(base, IS_SCREEN_FADED_IN, &[]) }.is_some_and(|out| out[0] & 0xFF != 0);
    if !(player && shown) {
        SHOWN_AT_MS.store(0, Ordering::Relaxed);
        CLOCK_SET.store(false, Ordering::Relaxed);
        return;
    }
    let shown_at = SHOWN_AT_MS.load(Ordering::Relaxed);
    if shown_at == 0 {
        SHOWN_AT_MS.store(now, Ordering::Relaxed);
        return;
    }
    let on_mission = unsafe { flag(base + wanted.globals.on_mission_flag) };
    if on_mission || now - shown_at < SETTLE_MS {
        return;
    }
    if let Some((name, hash)) = &wanted.weather {
        match ROUTE_WEATHER.load(Ordering::Relaxed) {
            other if other != 0 && other != *hash => unsafe {
                hold_weather(base, wanted, "the one of this part of the flight", other)
            },
            _ => unsafe { hold_weather(base, wanted, name, *hash) },
        }
    }
    if let Some(time) = wanted.clock {
        let time = match ROUTE_CLOCK.load(Ordering::Relaxed) {
            NO_TIME => time,
            minutes => (minutes / 60, minutes % 60),
        };
        unsafe { hold_clock(base, wanted, time) };
    }
    if wanted.calm && now >= NEXT_CALM_MS.load(Ordering::Relaxed) {
        NEXT_CALM_MS.store(now + CALM_EVERY_MS, Ordering::Relaxed);
        let _ = unsafe { call_native(base, SET_MAX_WANTED_LEVEL, &[0]) };
    }
}

unsafe fn hold_weather(base: usize, wanted: &Wanted, name: &str, hash: u32) {
    let held = HELD.load(Ordering::Relaxed);
    if WEATHER_TIMES.load(Ordering::Relaxed) >= MOST_TIMES
        || (held >= 0 && unsafe { forced(base, wanted) } == held)
    {
        return;
    }
    // Immediately, held, without a transition.
    let _ = unsafe {
        call_native(
            base,
            SET_WEATHER_TYPE,
            &[u64::from(hash), 1, 1, 0, float_bits(0.0), 0, 0],
        )
    };
    let times = WEATHER_TIMES.fetch_add(1, Ordering::Relaxed) + 1;
    let number = unsafe { forced(base, wanted) };
    HELD.store(number, Ordering::Relaxed);
    if number >= 0 && times == 1 {
        tracing::info!("test weather: {name} is held");
    } else if number >= 0 {
        tracing::info!("test weather: {name} is held again (set {times} times)");
    }
    if times >= MOST_TIMES {
        tracing::warn!("test weather: {name} cannot be held, the title's own weather continues");
    }
}

unsafe fn hold_clock(base: usize, wanted: &Wanted, (hour, minute): (u32, u32)) {
    let paused = || unsafe { flag(base + wanted.globals.clock_paused_flag) };
    let runs = CLOCK_RUNS.load(Ordering::Relaxed);
    if CLOCK_SET.load(Ordering::Relaxed) && !runs && paused() {
        return;
    }
    let times = CLOCK_TIMES.load(Ordering::Relaxed);
    if !runs && times >= MOST_TIMES {
        return;
    }
    let _ = unsafe {
        call_native(
            base,
            SET_CLOCK_TIME,
            &[u64::from(hour), u64::from(minute), 0, 0],
        )
    };
    CLOCK_SET.store(true, Ordering::Relaxed);
    if runs {
        return;
    }
    let _ = unsafe { call_native(base, PAUSE_CLOCK, &[1, 0]) };
    CLOCK_TIMES.store(times + 1, Ordering::Relaxed);
    if !paused() {
        CLOCK_RUNS.store(true, Ordering::Relaxed);
        tracing::info!(
            "test clock: {hour}:{minute:02}, reset twice a second because the title's clock cannot be paused"
        );
    } else if times == 0 {
        tracing::info!("test clock: {hour}:{minute:02}, paused");
    } else if times + 1 >= MOST_TIMES {
        tracing::warn!("test clock: the title keeps restarting it, so it runs on");
    } else {
        tracing::info!(
            "test clock: {hour}:{minute:02} again (set {} times)",
            times + 1
        );
    }
}

/// Whether these angles are in degrees. LMB's own flights show that the title's cameras use radians
/// (`bench_route::readback_deg`), which never exceed 3.15, while degrees do so at once. Either way,
/// the path is replayed correctly.
fn in_degrees(way: &[[f32; 6]]) -> bool {
    way.iter().any(|p| p[4].abs() > 7.0 || p[5].abs() > 7.0)
}

/// Seconds, the camera's position in metres, its pitch, yaw and field of view as the title has
/// them, and whether the player drives.
unsafe fn write_down(base: usize, wanted: &Wanted, now: u64) {
    let Some(record) = &wanted.record else { return };
    let place = unsafe { call_native(base, GET_FINAL_RENDERED_CAM_COORD, &[]) }.map(from_vector);
    let turned = unsafe { call_native(base, GET_FINAL_RENDERED_CAM_ROT, &[YAW_PITCH_ROLL]) }
        .map(from_vector);
    let fov = unsafe { call_native(base, GET_FINAL_RENDERED_CAM_FOV, &[]) }
        .map(|out| f32::from_bits(out[0] as u32));
    let (Some(p), Some(r), Some(fov)) = (place, turned, fov) else {
        return;
    };
    if !p.iter().chain(&r).chain(&[fov]).all(|v| v.is_finite()) {
        return;
    }
    let driving = matches!(larp_hle::vehicle::seat(), larp_hle::vehicle::Seat::Driver);
    let (t, pitch, yaw) = (now as f64 / 1000.0, r[0], r[2]);
    let mut record = record.lock().unwrap_or_else(|e| e.into_inner());
    record.fov = fov;
    record.way.push([t as f32, p[0], p[1], p[2], pitch, yaw]);
    let line = format_args!(
        "{t:.3} {:.2} {:.2} {:.2} {pitch:.5} {yaw:.5} {fov:.4} {}\n",
        p[0],
        p[1],
        p[2],
        u8::from(driving)
    );
    let _ = record.file.write_fmt(line);
    if RECORDED.fetch_add(1, Ordering::Relaxed) % 25 == 24 {
        let _ = record.file.flush();
    }
}

/// Called when the time of the drive is up: closes the file and starts the preview.
fn finish_record(wanted: &Wanted) {
    let Some(record) = &wanted.record else { return };
    let mut record = record.lock().unwrap_or_else(|e| e.into_inner());
    let _ = record
        .file
        .write_all(b"over\n")
        .and_then(|()| record.file.flush());
    tracing::info!(
        "test drive: camera path recorded, {} points",
        record.way.len()
    );
    let Some(seconds) = wanted.preview else {
        return;
    };
    match preview_of(&record.way, record.fov, seconds)
        .ok_or_else(|| String::from("too short"))
        .and_then(|text| crate::bench_route::parse_route(&text))
    {
        Ok(route) => {
            tracing::info!("test drive: replaying the last {seconds:.0} s of the camera path");
            crate::bench_route::begin(route);
        }
        Err(why) => tracing::warn!("test drive: no preview of the camera path: {why}"),
    }
}

/// The last `seconds` of a recorded path as a route file.
fn preview_of(way: &[[f32; 6]], fov: f32, seconds: f32) -> Option<String> {
    let end = way.last()?[0];
    let part = &way[way.partition_point(|p| p[0] < end - seconds)..];
    let first = part.first()?[0];
    if part.len() < 10 {
        return None;
    }
    let fov = if fov < 3.2 { fov.to_degrees() } else { fov };
    let turned = |angle: f32| {
        if in_degrees(way) {
            angle
        } else {
            angle.to_degrees()
        }
    };
    let mut text = format!("route preview\nstart 1\nsettle 3\nfov {fov:.2}\nzone preview\n");
    for [t, x, y, z, pitch, yaw] in part {
        text += &format!(
            "point {:.3} {x:.2} {y:.2} {z:.2} {:.2} {:.2}\n",
            t - first,
            turned(*pitch).clamp(-60.0, 60.0),
            turned(*yaw)
        );
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_of_day() {
        assert_eq!(
            ["15", " 22:30 ", "0:00", "24", "12:60", "noon", "", "-3"].map(parse_clock),
            [
                Some((15, 0)),
                Some((22, 30)),
                Some((0, 0)),
                None,
                None,
                None,
                None,
                None
            ]
        );
    }

    #[test]
    fn the_last_part_of_a_way_is_a_route() {
        let way: Vec<[f32; 6]> = (0..600)
            .map(|i| i as f32 * 0.2)
            .map(|t| [70.0 + t, 10.0 * t, -5.0, 3.5, 2.0, 178.0 + t])
            .collect();
        let route =
            crate::bench_route::parse_route(&preview_of(&way, 0.75, 45.0).unwrap()).unwrap();
        let zone = &route.zones[0];
        assert_eq!((route.zones.len(), zone.points[0][0]), (1, 0.0));
        assert!(
            (zone.seconds - 45.0).abs() < 0.3 && (route.fov - 42.97).abs() < 0.01,
            "{} {}",
            zone.seconds,
            route.fov
        );
        assert_eq!(zone.points.last().unwrap()[1], 1198.0);
        // The same path in radians gives the same route.
        let radians: Vec<[f32; 6]> = way
            .iter()
            .map(|p| {
                [
                    p[0],
                    p[1],
                    p[2],
                    p[3],
                    p[4].to_radians(),
                    (p[5] - 270.0).to_radians(),
                ]
            })
            .collect();
        assert!(in_degrees(&way) && !in_degrees(&radians));
        let again =
            crate::bench_route::parse_route(&preview_of(&radians, 42.97, 45.0).unwrap()).unwrap();
        for (a, b) in again.zones[0].points.iter().zip(&zone.points) {
            assert!(
                (a[4] - b[4]).abs() < 0.02 && (a[5] + 270.0 - b[5]).abs() < 0.02,
                "{a:?} {b:?}"
            );
        }
        assert!(
            preview_of(&way[..5], 50.0, 45.0).is_none() && preview_of(&[], 50.0, 45.0).is_none()
        );
    }
}
