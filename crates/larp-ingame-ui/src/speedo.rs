//! Draws the speedometer in the bottom right corner and the clock of a benchmark drive above it.
//!
//! The values come from outside ([`Gauge`]); this module only draws them, in a font of its own
//! (`Dial.ttf`, from Tektur by The Tektur Project Authors).

use larp_ui::primitives::Rect;
use larp_ui::theme::{Rgba, TypeToken, ty, vd};
use larp_ui::views::Painter;

use crate::line::Line;

/// The available sizes, in percent.
pub const SIZES: [&str; 8] = ["60", "80", "100", "120", "140", "160", "180", "200"];

const MPH: f32 = 2.236_936;
const KMH: f32 = 3.6;
/// The distance of the outer corner from the edges of the screen.
const EDGE: [f32; 2] = [44.0, 40.0];
/// The slant of the font, as a slope.
const LEAN: f32 = 0.158;
const WHITE: Rgba = Rgba::hex(0xFFFFFF);
const VISIBLE: f32 = 0.002;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dial {
    #[default]
    Off,
    Digital,
    Analog,
}

/// The state of a benchmark drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    /// It begins when the vehicle moves.
    Waiting,
    /// Whole seconds left.
    Left(u32),
    Over,
}

#[derive(Clone, Copy, Debug)]
pub struct Drive {
    pub name: Line<48>,
    /// What to watch, in a few words.
    pub watch: Line<64>,
    pub clock: Clock,
    /// The elapsed share of the time, 0 to 1.
    pub done: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Gauge {
    pub dial: Dial,
    /// 1 is the default size.
    pub size: f32,
    pub kmh: bool,
    /// Metres per second.
    pub speed: f32,
    /// Opacity of the dial, 0 to 1. It fades when the player gets in or out.
    pub shown: f32,
    pub drive: Option<Drive>,
}

impl Gauge {
    /// Whether there is anything to draw.
    pub fn visible(&self) -> bool {
        self.drive.is_some() || (self.dial != Dial::Off && self.shown > VISIBLE)
    }

    /// The speed in the dial's unit, that unit, and the end of the scale.
    fn reading(&self) -> (f32, &'static str, f32) {
        let speed = if self.speed.is_finite() {
            self.speed.max(0.0)
        } else {
            0.0
        };
        if self.kmh {
            (speed * KMH, "KM/H", 260.0)
        } else {
            (speed * MPH, "MPH", 160.0)
        }
    }

    /// Width and height of the dial.
    fn extent(&self) -> [f32; 2] {
        match self.dial {
            Dial::Off => [0.0; 2],
            Dial::Digital => [286.0, 146.0].map(|v| v * self.size),
            Dial::Analog => [248.0; 2].map(|v| v * self.size),
        }
    }
}

/// Draws `g` to the left of `right` and above `bottom`, the edges of the free screen area.
pub fn paint(p: &mut Painter, g: &Gauge, right: f32, bottom: f32) {
    let corner = [right - EDGE[0], bottom - EDGE[1]];
    if g.dial != Dial::Off && g.shown > VISIBLE {
        p.set_opacity(g.shown);
        match g.dial {
            Dial::Digital => digital(p, g, corner),
            Dial::Analog => analog(p, g, corner),
            Dial::Off => {}
        }
        p.set_opacity(1.0);
    }
    if let Some(d) = &g.drive {
        let above = if g.dial == Dial::Off {
            0.0
        } else {
            g.extent()[1] + 14.0
        };
        banner(p, d, [corner[0], corner[1] - above]);
    }
}

/// From cyan at low speed through magenta to coral at the end of the scale.
fn heat(at: f32) -> Rgba {
    let at = at.clamp(0.0, 1.0);
    if at < 0.55 {
        vd::ACCENT_CYAN.mix_srgb(vd::ACCENT_MAGENTA, at / 0.55)
    } else {
        vd::ACCENT_MAGENTA.mix_srgb(vd::ACCENT_SUNSET, (at - 0.55) / 0.45)
    }
}

fn digital(p: &mut Painter, g: &Gauge, [right, bottom]: [f32; 2]) {
    let k = g.size;
    let (speed, unit, end) = g.reading();
    let [w, h] = g.extent();
    let dark = |alpha: u8| vd::SURFACE_VOID.with_alpha(alpha);
    p.gradient(
        Rect::new(right - w, bottom - h, w, h),
        [dark(0), dark(150), dark(208)],
        90.0,
        16.0 * k,
    );

    // Bars that light up one after another and grow with the speed.
    const BARS: usize = 24;
    let (step, foot) = (10.0 * k, bottom - 16.0 * k);
    let first = right - 20.0 * k - (BARS - 1) as f32 * step;
    let lit = speed / end * BARS as f32;
    for i in 0..BARS {
        let at = i as f32 / (BARS - 1) as f32;
        let tall = (7.0 + 19.0 * at * at) * k;
        let x = first + i as f32 * step;
        let on = (lit - i as f32).clamp(0.0, 1.0);
        let ends = |x: f32| ([x, foot], [x + LEAN * tall, foot - tall]);
        let (a, b) = ends(x);
        p.segment(a, b, 5.4 * k, WHITE.alpha(0.16));
        if on > 0.0 {
            p.segment(a, b, 5.4 * k, heat(at).alpha(on));
        }
    }

    let (size, line) = (110.0 * k, bottom - 54.0 * k);
    let unit_size = 25.0 * k;
    let unit_x = right - 20.0 * k - p.dial_measure(unit, unit_size);
    p.dial_text(unit, unit_x, line, unit_size, vd::ACCENT_MAGENTA);
    // Rasterises all ten digits at once, so that none is missing while driving.
    let cell = p.dial_measure("0123456789", size) / 10.0;
    let whole = speed.round().min(999.0) as u32;
    let digits = [whole / 100, whole / 10 % 10, whole % 10];
    let mut x = unit_x - 10.0 * k - 3.0 * cell;
    for (i, digit) in digits.into_iter().enumerate() {
        let leading = i < 2 && digits[..=i].iter().all(|&d| d == 0);
        let color = if leading { WHITE.alpha(0.13) } else { WHITE };
        p.dial_text(
            Line::<4>::format(format_args!("{digit}")).as_str(),
            x,
            line,
            size,
            color,
        );
        x += cell;
    }
}

fn analog(p: &mut Painter, g: &Gauge, [right, bottom]: [f32; 2]) {
    let k = g.size;
    let (speed, unit, end) = g.reading();
    let r = g.extent()[0] * 0.5;
    let [cx, cy] = [right - r, bottom - r];
    let disc = |r: f32| Rect::new(cx - r, cy - r, 2.0 * r, 2.0 * r);
    // From the lower left over the top to the lower right, clockwise.
    let turn = |at: f32| (135.0 + 270.0 * at.clamp(0.0, 1.0)).to_radians();
    let point = |at: f32, far: f32| [cx + far * turn(at).cos(), cy + far * turn(at).sin()];
    let now = (speed / end).clamp(0.0, 1.0);

    p.rect(disc(r), vd::SURFACE_VOID.with_alpha(196), r);
    p.border(disc(r), WHITE.alpha(0.22), 1.5 * k, r, None);
    p.border(
        disc(r - 7.5 * k),
        WHITE.alpha(0.12),
        5.0 * k,
        r - 7.5 * k,
        None,
    );

    // The outer ring lights up to the position of the needle.
    const PIECES: usize = 60;
    for i in 0..PIECES {
        let [from, to] = [i, i + 1].map(|n| n as f32 / PIECES as f32);
        if from < now {
            p.segment(
                point(from, r - 10.0 * k),
                point(to.min(now), r - 10.0 * k),
                5.0 * k,
                heat(from),
            );
        }
    }

    let (small, large) = if g.kmh { (10, 40) } else { (10, 20) };
    for mark in (0..=end as u32).step_by(small) {
        let at = mark as f32 / end;
        let main = mark % large == 0;
        let (length, width, alpha) = if main {
            (13.0, 3.0, 0.95)
        } else {
            (7.0, 1.8, 0.5)
        };
        p.segment(
            point(at, r - 19.0 * k),
            point(at, r - (19.0 + length) * k),
            width * k,
            WHITE.alpha(alpha),
        );
        if main {
            let text = Line::<8>::format(format_args!("{mark}"));
            let size = 17.0 * k;
            let wide = p.dial_measure(text.as_str(), size);
            // Longer numbers are moved inwards, so that all of them clear the marks.
            let [x, y] = point(at, r - 44.0 * k - 0.34 * wide * turn(at).cos().abs());
            p.dial_text(
                text.as_str(),
                x - wide * 0.5,
                y + 0.35 * size,
                size,
                vd::TEXT_PRIMARY,
            );
        }
    }

    let size = 42.0 * k;
    let text = Line::<8>::format(format_args!("{:.0}", speed.round().min(999.0)));
    let wide = p.dial_measure(text.as_str(), size);
    p.dial_text(text.as_str(), cx - wide * 0.5, cy + 91.0 * k, size, WHITE);
    let size = 14.0 * k;
    let wide = p.dial_measure(unit, size);
    p.dial_text(
        unit,
        cx - wide * 0.5,
        cy + 46.0 * k,
        size,
        vd::ACCENT_MAGENTA,
    );

    let [tail, waist, tip] = [-0.16, 0.45, 0.80].map(|far| point(now, far * r));
    p.segment(tail, tip, 9.0 * k, vd::ACCENT_CORAL.alpha(0.20));
    p.segment(tail, waist, 5.0 * k, vd::ACCENT_CORAL);
    p.segment(waist, tip, 3.0 * k, vd::ACCENT_CORAL);
    p.rect(disc(11.0 * k), vd::SURFACE_RAISED, 11.0 * k);
    p.border(disc(11.0 * k), WHITE.alpha(0.55), 2.0 * k, 11.0 * k, None);
    p.rect(disc(3.5 * k), vd::ACCENT_CORAL, 3.5 * k);
}

/// The name of the test and the time left.
fn banner(p: &mut Painter, d: &Drive, [right, bottom]: [f32; 2]) {
    const W: f32 = 372.0;
    const H: f32 = 76.0;
    const NAME: f32 = 21.0;
    const TIME: f32 = 32.0;
    const WATCH: TypeToken = ty::CAPTION;
    let (clock, color, below) = match d.clock {
        Clock::Waiting => (
            Line::<16>::format(format_args!("DRIVE")),
            vd::ACCENT_CYAN,
            "The clock starts when you drive",
        ),
        Clock::Left(s) => (
            Line::format(format_args!("{}:{:02}", s / 60, s % 60)),
            WHITE,
            d.watch.as_str(),
        ),
        Clock::Over => (
            Line::format(format_args!("TIME\u{2019}S UP")),
            vd::STATUS_SUCCESS,
            "Pause, then Exit Game",
        ),
    };
    let plate = Rect::new(right - W, bottom - H, W, H);
    p.rect(plate, vd::SURFACE_VOID.with_alpha(196), 12.0);
    p.rect(
        Rect::new(plate.x, plate.y + 14.0, 4.0, H - 28.0),
        color,
        2.0,
    );
    let wide = p.dial_measure(clock.as_str(), TIME);
    p.dial_text(
        clock.as_str(),
        right - 18.0 - wide,
        plate.y + 39.0,
        TIME,
        color,
    );
    // "TEST 5, FIXES": the number is dimmed relative to the name.
    let (number, name) = d
        .name
        .as_str()
        .split_once(", ")
        .unwrap_or(("", d.name.as_str()));
    let gap = if number.is_empty() { 0.0 } else { 9.0 };
    let long = p.dial_measure(number, NAME) + gap + p.dial_measure(name, NAME);
    let size = NAME * ((W - 48.0 - wide) / long.max(1.0)).min(1.0);
    let x = plate.x + 18.0;
    let after = p.dial_text(number, x, plate.y + 32.0, size, vd::TEXT_TERTIARY);
    p.dial_text(name, x + after + gap, plate.y + 32.0, size, WHITE);
    p.text(
        below,
        plate.x + 18.0,
        plate.y + 56.0,
        WATCH,
        vd::TEXT_SECONDARY,
        false,
    );
    let way = W - 36.0;
    p.rect(
        Rect::new(plate.x + 18.0, plate.bottom() - 9.0, way, 3.0),
        WHITE.alpha(0.14),
        1.5,
    );
    let done = way * d.done.clamp(0.0, 1.0);
    if done >= 3.0 {
        p.rect(
            Rect::new(plate.x + 18.0, plate.bottom() - 9.0, done, 3.0),
            color,
            1.5,
        );
    }
}
