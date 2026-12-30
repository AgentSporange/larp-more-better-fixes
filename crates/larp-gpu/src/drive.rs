//! The speedometer, and the clock of benchmark drives.
//!
//! `LARP_SPEEDOMETER=digital` or `analog` shows the speed in the bottom right corner while the
//! player sits in a vehicle. `LARP_SPEEDOMETER_SIZE` (percent) and `LARP_SPEEDOMETER_UNIT` (`mph`,
//! `kmh`) go with it, and F10 changes all three live. `LARP_HUD_SHOWS` (`vram`, `fps`) shortens
//! LMB's own compact performance line; it is independent of the speedometer.
//!
//! `LARP_DRIVE_HUD=<name>:<minutes>` times a benchmark drive and shows its name and the time left.
//! A name may end in ` | <what to watch>`. The clock starts when the vehicle moves, stops in menus
//! and waits again after a save has been loaded. The log says when it starts and when the time is
//! up, so that an external tool needs no clock of its own, and gets the average speed every five
//! seconds. With neither set, nothing here runs.
//!
//! The speed is the one the title streams its textures by (`larp_game::hooks` `MipCounts::motion`),
//! which is only read. Its unit is not documented, so it is derived from the camera's movement
//! ([`Speed::unit`]).

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use larp_ingame_ui::line::Line;
use larp_ingame_ui::speedo::{self, Dial, Gauge};

/// Miles per hour in one metre per second.
const MPH: f64 = 2.236_936;
/// Candidates for the title's unit, in metres per second: that, a kilometre or a mile per hour.
const UNITS: [f64; 3] = [1.0, 1.0 / 3.6, 1.0 / MPH];
/// Seconds at speed after which the camera's movement is trusted to give the unit.
const SURE: f64 = 10.0;
/// Intervals for deriving the unit and for querying the player's state.
const LOOK_EVERY: f64 = 0.5;
const ASK_EVERY: f64 = 0.1;
const LOG_EVERY: f64 = 5.0;
/// The clock starts once a vehicle has kept this speed (metres per second) for the time below.
const MOVING: f64 = 2.5;
/// Faster than a person can run, so it starts the clock even where the vehicle is not found.
const SURELY_DRIVING: f64 = 9.0;
const LASTED: f64 = 0.3;
/// After this long without a player, a save is being loaded. A change of character is shorter.
const LOADING: f64 = 1.0;

/// The state of the player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rider {
    /// The world is loaded and the player is in it.
    pub there: bool,
    /// No menu, map or loading screen is open.
    pub playing: bool,
    /// The player sits in a vehicle.
    pub seated: bool,
}

/// The test named by `LARP_DRIVE_HUD`: its name, what to watch, and its duration in minutes.
#[derive(Debug, PartialEq, Eq)]
struct Test {
    name: String,
    watch: String,
    minutes: u32,
}

fn parse(value: Option<&str>) -> Option<Test> {
    let (name, minutes) = value?.trim().rsplit_once(':')?;
    let minutes = minutes
        .trim()
        .parse()
        .ok()
        .filter(|m| (1..=600).contains(m))?;
    let (name, watch) = name.split_once('|').unwrap_or((name, ""));
    Some(Test {
        name: name.trim().to_uppercase(),
        watch: watch.trim().to_owned(),
        minutes,
    })
}

fn test() -> Option<&'static Test> {
    static TEST: OnceLock<Option<Test>> = OnceLock::new();
    TEST.get_or_init(|| parse(std::env::var("LARP_DRIVE_HUD").ok().as_deref()))
        .as_ref()
}

/// The number of pipelines that were requested and are not ready yet, for callers that wait until a
/// scene is complete.
pub fn pipelines_waiting() -> u64 {
    crate::pipeline::making()
}

static DIAL: AtomicU8 = AtomicU8::new(0);
static SIZE: AtomicU32 = AtomicU32::new(100);
static KMH: AtomicBool = AtomicBool::new(false);
static TESTING: AtomicBool = AtomicBool::new(false);
static OVER: AtomicBool = AtomicBool::new(false);
static SHOWS: AtomicU8 = AtomicU8::new(0);

const DIALS: [Dial; 3] = [Dial::Off, Dial::Digital, Dial::Analog];

fn dial_of(value: &str) -> u8 {
    match value.trim().to_ascii_lowercase().as_str() {
        "digital" | "1" | "on" => 1,
        "analog" | "analogue" => 2,
        _ => 0,
    }
}

/// The dial, by its index in F10: off, digital, analog.
pub fn dial() -> u8 {
    DIAL.load(Relaxed)
}

pub fn set_dial(dial: u8) {
    DIAL.store(dial.min(2), Relaxed);
}

/// The size in percent.
pub fn size() -> u32 {
    SIZE.load(Relaxed)
}

pub fn set_size(percent: u32) {
    SIZE.store(percent.clamp(40, 300), Relaxed);
}

pub fn kmh() -> bool {
    KMH.load(Relaxed)
}

pub fn set_kmh(on: bool) {
    KMH.store(on, Relaxed);
}

/// What LMB's compact performance line shows: 0 everything, 1 FPS and video memory, 2 FPS only.
pub fn shows() -> u8 {
    SHOWS.load(Relaxed)
}

pub fn set_shows(what: u8) {
    SHOWS.store(what.min(2), Relaxed);
}

/// Whether the time of the benchmark drive is up.
pub fn over() -> bool {
    OVER.load(Relaxed)
}

/// Whether the overlay has to query this module every frame.
pub(crate) fn wanted() -> bool {
    DIAL.load(Relaxed) != 0 || TESTING.load(Relaxed)
}

struct Sources {
    speed: Option<usize>,
    camera: fn() -> Option<[f32; 3]>,
    rider: fn() -> Rider,
}

static SOURCES: OnceLock<Sources> = OnceLock::new();

/// Registers the address of the title's speed (an f32 in its mapped image), and the functions that
/// return the camera's position in metres and the state of the player. Call before the title runs.
pub fn install(speed: Option<usize>, camera: fn() -> Option<[f32; 3]>, rider: fn() -> Rider) {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    set_dial(dial_of(&var("LARP_SPEEDOMETER")));
    if let Ok(percent) = var("LARP_SPEEDOMETER_SIZE").trim().parse() {
        set_size(percent);
    }
    set_kmh(
        var("LARP_SPEEDOMETER_UNIT")
            .trim()
            .eq_ignore_ascii_case("kmh"),
    );
    set_shows(
        match var("LARP_HUD_SHOWS").trim().to_ascii_lowercase().as_str() {
            "vram" => 1,
            "fps" => 2,
            _ => 0,
        },
    );
    TESTING.store(test().is_some(), Relaxed);
    if SOURCES
        .set(Sources {
            speed,
            camera,
            rider,
        })
        .is_ok()
    {
        if wanted() {
            tracing::info!(speed_known = speed.is_some(), dial = ?DIALS[usize::from(dial())], size = size(), "speedometer: on (LARP_SPEEDOMETER)");
        }
        if let Some(t) = test() {
            tracing::info!(
                "test drive: {} minutes, and the clock starts when the vehicle moves (LARP_DRIVE_HUD)",
                t.minutes
            );
        }
    }
}

/// The title's speed, its unit, and the values for the log.
struct Speed {
    last: Option<f64>,
    place: Option<[f32; 3]>,
    playing: bool,
    /// The camera's speed at the last sample.
    camera: Option<f64>,
    /// While the camera moved at 8 m/s or more: the seconds, the distance in metres, and the
    /// integral of the title's speed.
    at_speed: [f64; 3],
    unit_told: bool,
    /// Since the last log line: the seconds, the metres, and the highest speed in metres per
    /// second.
    lately: [f64; 3],
}

impl Speed {
    const fn new() -> Self {
        Self {
            last: None,
            place: None,
            playing: false,
            camera: None,
            at_speed: [0.0; 3],
            unit_told: false,
            lately: [0.0; 3],
        }
    }

    /// Takes a sample at `now` (seconds), every half second or so.
    fn look(&mut self, now: f64, playing: bool, title: Option<f64>, place: Option<[f32; 3]>) {
        let passed = self.last.replace(now).map_or(0.0, |last| now - last);
        let before = std::mem::replace(&mut self.place, place);
        let was_playing = std::mem::replace(&mut self.playing, playing);
        let way = before.zip(place).map(|(a, b)| {
            (0..3)
                .map(|i| f64::from(b[i] - a[i]).powi(2))
                .sum::<f64>()
                .sqrt()
        });
        // After a longer gap the camera can be anywhere, and a jump is not driving.
        let steady = playing && was_playing && (0.05..=2.0).contains(&passed);
        self.camera = way
            .map(|way| way / passed)
            .filter(|v| steady && (0.0..=150.0).contains(v));
        if let (Some(camera), Some(title)) = (self.camera.filter(|&v| v >= 8.0), title) {
            for (sum, more) in self.at_speed.iter_mut().zip([1.0, camera, title]) {
                *sum += more * passed;
            }
        }
        if steady {
            let speed = self.now(title);
            self.lately = [
                self.lately[0] + passed,
                self.lately[1] + speed * passed,
                self.lately[2].max(speed),
            ];
        }
    }

    /// The title's speed in metres per second, or the camera's where the two are unrelated.
    fn now(&self, title: Option<f64>) -> f64 {
        let Some(title) = title else {
            return self.camera.unwrap_or(0.0);
        };
        match self.unit() {
            None => title,
            Some(Some(unit)) => title * unit,
            Some(None) => self.camera.unwrap_or(0.0),
        }
    }

    /// `None` until it can be determined, then the title's unit in metres per second, if it is one
    /// of [`UNITS`].
    fn unit(&self) -> Option<Option<f64>> {
        let [seconds, metres, units] = self.at_speed;
        if seconds < SURE {
            return None;
        }
        let off = |unit: f64| (metres / units.max(1e-9) / unit).ln().abs();
        Some(
            UNITS
                .into_iter()
                .min_by(|&a, &b| off(a).total_cmp(&off(b)))
                .filter(|&unit| off(unit) < 0.25),
        )
    }

    fn log(&mut self, clock: Option<&Clock>) {
        if !self.unit_told && self.unit().is_some() {
            self.unit_told = true;
            let [seconds, metres, units] = self.at_speed;
            tracing::info!(
                "speedometer: in {seconds:.0} s at speed the camera went {metres:.0} m and the title's speed adds up to {units:.0}, so one of its unit is taken as {:?} m/s",
                self.unit().flatten()
            );
        }
        if self.lately[0] >= LOG_EVERY {
            let [seconds, metres, most] = std::mem::replace(&mut self.lately, [0.0; 3]);
            let (average, most) = (metres / seconds * MPH, most * MPH);
            match clock {
                Some(c) => tracing::info!(
                    "drive: {average:.0} mph on average, {most:.0} mph at most, over {seconds:.1} s; the test's clock is at {:.0} of {:.0} s",
                    c.run,
                    c.all
                ),
                None => tracing::info!(
                    "drive: {average:.0} mph on average, {most:.0} mph at most, over {seconds:.1} s"
                ),
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    Started,
    WaitsAgain,
    Over,
}

/// The clock of a benchmark drive.
struct Clock {
    /// Seconds driven, and the planned duration.
    run: f64,
    all: f64,
    running: bool,
    over: bool,
    /// How long the vehicle has been moving, and how long there has been no player.
    moving: f64,
    gone: f64,
}

impl Clock {
    const fn new(minutes: u32) -> Self {
        Self {
            run: 0.0,
            all: 60.0 * minutes as f64,
            running: false,
            over: false,
            moving: 0.0,
            gone: 0.0,
        }
    }

    /// Advances by `passed` seconds, with the player's state `rider` and a speed of `speed` metres
    /// per second.
    fn step(&mut self, passed: f64, rider: Rider, speed: f64) -> Option<Told> {
        if self.over {
            return None;
        }
        self.gone = if rider.there { 0.0 } else { self.gone + passed };
        if self.gone >= LOADING && self.running {
            (self.running, self.run, self.moving) = (false, 0.0, 0.0);
            return Some(Told::WaitsAgain);
        }
        if !rider.playing {
            self.moving = 0.0;
            return None;
        }
        if self.running {
            self.run += passed;
            self.over = self.run >= self.all;
            return self.over.then_some(Told::Over);
        }
        let moves = (rider.seated && speed >= MOVING) || speed >= SURELY_DRIVING;
        self.moving = if moves { self.moving + passed } else { 0.0 };
        self.running = self.moving >= LASTED;
        self.running.then_some(Told::Started)
    }

    fn shown(&self) -> speedo::Clock {
        if self.over {
            speedo::Clock::Over
        } else if self.running {
            speedo::Clock::Left((self.all - self.run).ceil().max(0.0) as u32)
        } else {
            speedo::Clock::Waiting
        }
    }
}

/// The state kept between frames.
struct State {
    last: Option<f64>,
    looked: f64,
    asked: f64,
    rider: Rider,
    speed: Speed,
    clock: Option<Clock>,
    /// The speed on the dial, and its opacity.
    needle: f64,
    shown: f64,
}

impl State {
    const fn new() -> Self {
        Self {
            last: None,
            looked: f64::NEG_INFINITY,
            asked: f64::NEG_INFINITY,
            rider: Rider {
                there: false,
                playing: false,
                seated: false,
            },
            speed: Speed::new(),
            clock: None,
            needle: 0.0,
            shown: 0.0,
        }
    }

    fn step(
        &mut self,
        now: f64,
        title: Option<f64>,
        camera: impl FnOnce() -> Option<[f32; 3]>,
        rider: impl FnOnce() -> Rider,
    ) -> Option<Told> {
        // A long stall does not count as driving, and the dial continues from where it was.
        let passed = self
            .last
            .replace(now)
            .map_or(0.0, |last| (now - last).clamp(0.0, 2.0));
        if now - self.asked >= ASK_EVERY {
            self.asked = now;
            self.rider = rider();
        }
        if now - self.looked >= LOOK_EVERY {
            self.looked = now;
            self.speed.look(now, self.rider.playing, title, camera());
            self.speed.log(self.clock.as_ref());
        }
        let speed = self.speed.now(title);
        self.needle += (speed - self.needle) * (1.0 - (-passed / 0.12).exp());
        if speed < 0.2 && self.needle < 0.3 {
            self.needle = 0.0;
        }
        let there = self.rider.playing && self.rider.seated;
        self.shown = (self.shown + if there { passed } else { -passed } / 0.3).clamp(0.0, 1.0);
        self.clock
            .as_mut()
            .and_then(|c| c.step(passed, self.rider, speed))
    }
}

/// What the overlay draws at `now` (seconds). With `trying`, one of the speedometer's rows in F10
/// is selected, and it is shown without a vehicle.
pub(crate) fn gauge(now: f64, trying: bool) -> Option<Gauge> {
    static STATE: Mutex<State> = Mutex::new(State::new());
    if !wanted() {
        return None;
    }
    let sources = SOURCES.get();
    // SAFETY: four bytes of the title's own data in its mapped image, only read.
    let title = sources
        .and_then(|s| s.speed)
        .map(|at| f64::from(unsafe { (at as *const f32).read_volatile() }));
    let title = title.filter(|v| (0.0..=1000.0).contains(v));
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let test = test();
    if let Some(t) = test {
        state.clock.get_or_insert_with(|| Clock::new(t.minutes));
    }
    let told = state.step(
        now,
        title,
        || sources.and_then(|s| (s.camera)()),
        || sources.map_or(Rider::default(), |s| (s.rider)()),
    );
    match told {
        Some(Told::Started) => tracing::info!("test drive: the clock starts"),
        Some(Told::WaitsAgain) => {
            tracing::info!("test drive: a save was loaded, so the clock waits again")
        }
        Some(Told::Over) => {
            OVER.store(true, Relaxed);
            tracing::info!("test drive: the time is up");
        }
        None => {}
    }
    let trying = trying && state.shown < 1.0;
    let gauge = Gauge {
        dial: DIALS[usize::from(dial())],
        size: size() as f32 / 100.0,
        kmh: kmh(),
        speed: if trying {
            (22.0 + 16.0 * (now * 0.9).sin()) as f32
        } else {
            state.needle as f32
        },
        shown: if trying { 1.0 } else { state.shown as f32 },
        drive: test.zip(state.clock.as_ref()).map(|(t, c)| speedo::Drive {
            name: Line::format(format_args!("{}", t.name)),
            watch: Line::format(format_args!("{}", t.watch)),
            clock: c.shown(),
            done: (c.run / c.all) as f32,
        }),
    };
    gauge.visible().then_some(gauge)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRIVING: Rider = Rider {
        there: true,
        playing: true,
        seated: true,
    };
    const ON_FOOT: Rider = Rider {
        seated: false,
        ..DRIVING
    };
    const MENU: Rider = Rider {
        playing: false,
        seated: false,
        ..DRIVING
    };
    const LOADS: Rider = Rider {
        there: false,
        playing: false,
        seated: false,
    };

    /// Runs `seconds` at 50 FPS. Returns what the clock reported.
    fn pass(c: &mut Clock, seconds: f64, rider: Rider, speed: f64) -> Vec<Told> {
        (0..(seconds * 50.0).round() as u32)
            .filter_map(|_| c.step(0.02, rider, speed))
            .collect()
    }

    /// Drives along x at `metres` per second for `seconds`, sampled twice a second, with the
    /// title's speed as given. Returns the last speed in miles per hour.
    fn drive(d: &mut Speed, from: f64, seconds: f64, metres: f64, title: Option<f64>) -> f64 {
        for i in 0..=(seconds * 2.0) as u32 {
            let t = from + f64::from(i) * 0.5;
            d.look(t, true, title, Some([(metres * t) as f32, 7.0, 3.0]));
        }
        d.now(title) * MPH
    }

    #[test]
    fn the_switches_are_read() {
        for none in [
            None,
            Some(""),
            Some("1"),
            Some("off"),
            Some("fixes:soon"),
            Some("fixes:0"),
        ] {
            assert_eq!(parse(none), None, "{none:?}");
        }
        let t = |name: &str, watch: &str, minutes| {
            Some(Test {
                name: name.into(),
                watch: watch.into(),
                minutes,
            })
        };
        assert_eq!(
            parse(Some("test 5, fixes | any hitches?:5")),
            t("TEST 5, FIXES", "any hitches?", 5)
        );
        assert_eq!(parse(Some(" best so far: 25 ")), t("BEST SO FAR", "", 25));
        assert_eq!(
            ["", "off", "0", "digital", " Analog ", "1", "nonsense"].map(dial_of),
            [0, 0, 0, 1, 2, 1, 0]
        );
    }

    #[test]
    fn the_clock_starts_when_the_car_moves_and_not_before() {
        let mut c = Clock::new(5);
        // The save has loaded with the player at the wheel, but the vehicle does not move yet.
        assert_eq!(pass(&mut c, 45.0, DRIVING, 0.0), []);
        assert_eq!((c.shown(), c.run), (speedo::Clock::Waiting, 0.0));
        // A jolt while the world settles does not start the clock.
        assert_eq!(pass(&mut c, 0.2, DRIVING, 6.0), []);
        assert_eq!(pass(&mut c, 1.0, DRIVING, 0.0), []);
        assert_eq!(pass(&mut c, 0.5, DRIVING, 3.0), [Told::Started]);
        assert_eq!(c.shown(), speedo::Clock::Left(300));
        // Stops count, like everything else until the time is up.
        assert_eq!(pass(&mut c, 100.0, DRIVING, 0.0), []);
        assert_eq!(c.shown(), speedo::Clock::Left(200));
        assert_eq!(pass(&mut c, 250.0, DRIVING, 20.0), [Told::Over]);
        assert_eq!(c.shown(), speedo::Clock::Over);
        assert_eq!(pass(&mut c, 5.0, LOADS, 0.0), [], "it stays over");
    }

    #[test]
    fn walking_doesnt_start_it_and_a_vehicle_that_isnt_found_still_does() {
        let mut c = Clock::new(5);
        assert_eq!(pass(&mut c, 30.0, ON_FOOT, 7.0), []);
        assert_eq!(pass(&mut c, 1.0, ON_FOOT, 12.0), [Told::Started]);
    }

    #[test]
    fn menus_stop_it_and_a_loaded_save_sends_it_back() {
        let mut c = Clock::new(3);
        pass(&mut c, 61.0, DRIVING, 20.0);
        let run = c.run;
        assert_eq!(pass(&mut c, 40.0, MENU, 0.0), []);
        assert_eq!(c.run, run, "the map in the first minute only stops it");
        // A change of character: no player for a moment.
        assert_eq!(pass(&mut c, 0.6, LOADS, 0.0), []);
        assert_eq!(pass(&mut c, 1.0, DRIVING, 20.0), []);
        assert!((c.run - run - 1.0).abs() < 1e-6);
        assert_eq!(
            pass(&mut c, 20.0, LOADS, 0.0),
            [Told::WaitsAgain],
            "said once"
        );
        assert_eq!((c.shown(), c.run), (speedo::Clock::Waiting, 0.0));
        assert_eq!(
            pass(&mut c, 181.0, DRIVING, 20.0),
            [Told::Started, Told::Over]
        );
    }

    #[test]
    fn the_dial_follows_the_car_and_fades_in_and_out() {
        let mut s = State::new();
        let mut at = 0.0;
        let mut go = |s: &mut State, seconds: f64, rider: Rider, speed: f64| {
            for _ in 0..(seconds * 25.0) as u32 {
                at += 0.04;
                s.step(at, Some(speed), || None, || rider);
            }
        };
        go(&mut s, 1.0, ON_FOOT, 2.0);
        assert_eq!(s.shown, 0.0);
        go(&mut s, 0.6, DRIVING, 20.0);
        assert_eq!(s.shown, 1.0);
        assert!((s.needle - 20.0).abs() < 0.3, "{}", s.needle);
        go(&mut s, 0.12, DRIVING, 0.0);
        assert!((4.0..=12.0).contains(&s.needle), "it glides: {}", s.needle);
        go(&mut s, 2.0, DRIVING, 0.0);
        assert_eq!(s.needle, 0.0);
        go(&mut s, 0.6, MENU, 0.0);
        assert_eq!(s.shown, 0.0);
    }

    #[test]
    fn the_speed_is_right_whichever_unit_the_title_counts_in() {
        for (unit, name) in [(1.0, "m/s"), (3.6, "km/h"), (MPH, "mph")] {
            let mut d = Speed::new();
            let mph = drive(&mut d, 0.0, 15.0, 20.0, Some(20.0 * unit));
            assert!((mph - 44.74).abs() < 0.1, "{name}: {mph}");
            // Standing still, whatever the camera does around the vehicle.
            d.look(15.5, true, Some(0.0), Some([303.0, 7.0, 3.0]));
            assert_eq!(d.now(Some(0.0)), 0.0, "{name}");
        }
        // A value unrelated to the camera's movement: the camera's speed is shown.
        let mut d = Speed::new();
        assert!((drive(&mut d, 0.0, 15.0, 20.0, Some(0.02)) - 44.74).abs() < 0.5);
        // Unknown title build: the camera's speed as well.
        assert!((drive(&mut Speed::new(), 0.0, 3.0, 20.0, None) - 44.74).abs() < 0.5);
    }

    #[test]
    fn jumps_and_long_gaps_are_no_driving() {
        let mut d = Speed::new();
        drive(&mut d, 0.0, 12.0, 20.0, Some(20.0));
        let sums = d.at_speed;
        d.look(12.5, true, Some(20.0), Some([90_000.0, 7.0, 3.0]));
        d.look(40.0, true, Some(20.0), Some([90_100.0, 7.0, 3.0]));
        assert_eq!((d.at_speed, d.now(Some(20.0))), (sums, 20.0));
    }

    #[test]
    fn the_average_covers_what_was_driven_since_the_last_line() {
        let mut d = Speed::new();
        drive(&mut d, 0.0, 2.0, 20.0, Some(20.0));
        drive(&mut d, 2.5, 2.5, 10.0, Some(10.0));
        let [seconds, metres, most] = d.lately;
        assert_eq!((seconds, most), (5.0, 20.0));
        assert!((metres / seconds - 14.0).abs() < 1e-6, "{metres}");
        d.log(None);
        assert_eq!(d.lately, [0.0; 3]);
    }
}
