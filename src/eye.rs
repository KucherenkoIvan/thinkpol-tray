//! The eye of `src/mac/eye.rs` as pixels, for Windows and Linux: for the panel, the
//! window's tile and the app's icon. The same box, 20 wide and high, whose y runs down.
//! Every shape is its distance from a point, below 0 inside, which gives soft
//! edges at any size.

use std::f64::consts::PI;
use std::time::Duration;

use crate::model::{Eye, Motion};

type Point = (f64, f64);

const MIDDLE: Point = (10.0, 10.0);
const CROSS_TAKES: f64 = 0.28;
const WAVE_TAKES: f64 = 1.1;
/// From one wave to the next.
const WAVE_AFTER: f64 = 0.32;
const SPIN_TAKES: f64 = 0.9;
/// The hourglass turns once in this long.
const TURN_TAKES: f64 = 4.0;
/// Then the eye says enough at rest.
const MOVES_FOR: f64 = 60.0;

/// What of the eye moves, as it is at one time.
#[derive(Clone, Copy, PartialEq)]
pub struct Moment {
    /// Since the waves set out.
    pub waves: Option<f64>,
    /// How far the eye is crossed out, from 0 to 1.
    pub crossed: f64,
    /// How far the spinner or the hourglass has turned; None leaves it out.
    pub turned: Option<f64>,
}

impl Moment {
    pub const REST: Moment = Moment { waves: None, crossed: 1.0, turned: Some(0.0) };

    /// This long after a change with this motion; None once nothing moves.
    pub fn after(eye: Eye, motion: Option<Motion>, since: Duration) -> Option<Moment> {
        let t = since.as_secs_f64();
        let waves = (motion == Some(Motion::Waves) && t < WAVE_TAKES + WAVE_AFTER).then_some(t);
        let crosses = motion == Some(Motion::Cross) && t < CROSS_TAKES;
        let turned = match eye {
            _ if t >= MOVES_FOR => None,
            Eye::Busy => Some(2.0 * PI * (t / SPIN_TAKES).fract()),
            Eye::Wait => Some(PI * (((t / TURN_TAKES).fract() - 0.75) / 0.15).clamp(0.0, 1.0)),
            _ => None,
        };
        (waves.is_some() || crosses || turned.is_some()).then(|| Moment {
            waves,
            crossed: if crosses { 1.0 - (1.0 - t / CROSS_TAKES).powi(2) } else { 1.0 },
            turned: turned.or(Some(0.0)),
        })
    }
}

/// The eye in a square of this many pixels, as rows of blue, green, red and
/// alpha from the top; on a tile if it has a colour. Colours are 0xRRGGBB.
pub fn draw(eye: Eye, side: usize, ink: u32, tile: Option<u32>, moment: Moment) -> Vec<u8> {
    let shapes = Shapes::new();
    // The tile's margin around the eye.
    let inset = if tile.is_some() { 0.175 * side as f64 } else { 0.0 };
    let unit = (side as f64 - 2.0 * inset) / 20.0;
    let cover = |distance: f64, unit: f64| (0.5 - distance * unit).clamp(0.0, 1.0);
    let mut pixels = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let (x, y) = (x as f64 + 0.5, y as f64 + 0.5);
            let p = ((x - inset) / unit, (y - inset) / unit);
            let eye = cover(shapes.eye(eye, p, moment), unit);
            let eye = moment.waves.map_or(eye, |t| eye.max(shapes.waves(p, t)));
            let (color, alpha) = match tile {
                Some(tile) => (mixed(tile, ink, eye), cover(rounded(side as f64, (x, y)), 1.0)),
                None => (ink, eye),
            };
            let [_, r, g, b] = color.to_be_bytes();
            pixels.extend([b, g, r, (alpha * 255.0).round() as u8]);
        }
    }
    pixels
}

fn mixed(from: u32, to: u32, part: f64) -> u32 {
    let (from, to) = (from.to_be_bytes(), to.to_be_bytes());
    let byte = |i: usize| (f64::from(from[i]) + (f64::from(to[i]) - f64::from(from[i])) * part).round() as u8;
    u32::from_be_bytes([0, byte(1), byte(2), byte(3)])
}

/// The same as an .ico file with a picture of each size.
pub fn ico(eye: Eye, sides: &[usize], ink: u32, tile: Option<u32>, moment: Moment) -> Vec<u8> {
    let mut head = vec![0, 0, 1, 0, sides.len() as u8, 0];
    let mut pictures = vec![];
    for &side in sides {
        let pixels = draw(eye, side, ink, tile, moment);
        // The mask that comes after the pixels: the alpha says it all.
        let mask = vec![0; side.div_ceil(32) * 4 * side];
        let at = 6 + 16 * sides.len() + pictures.len();
        head.extend([side as u8, side as u8, 0, 0, 1, 0, 32, 0]);
        head.extend(((40 + pixels.len() + mask.len()) as u32).to_le_bytes());
        head.extend((at as u32).to_le_bytes());
        let header = [40, side as u32, 2 * side as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0];
        pictures.extend(header.iter().flat_map(|n: &u32| n.to_le_bytes()));
        pixels.chunks(side * 4).rev().for_each(|row| pictures.extend(row));
        pictures.extend(mask);
    }
    [head, pictures].concat()
}

struct Shapes {
    lid: Vec<Point>,
    spinner: Vec<Point>,
}

const HOURGLASS: [Point; 10] = [
    (7.1, 6.3),
    (12.9, 6.3),
    (12.9, 7.0),
    (10.7, 10.0),
    (12.9, 13.0),
    (12.9, 13.7),
    (7.1, 13.7),
    (7.1, 13.0),
    (9.3, 10.0),
    (7.1, 7.0),
];

impl Shapes {
    fn new() -> Shapes {
        let mut lid = vec![(1.5, 10.0)];
        for [a, b, end] in [
            [(4.0, 5.7), (7.0, 4.0), (10.0, 4.0)],
            [(13.0, 4.0), (16.0, 5.7), (18.5, 10.0)],
            [(16.0, 14.3), (13.0, 16.0), (10.0, 16.0)],
            [(7.0, 16.0), (4.0, 14.3), (1.5, 10.0)],
        ] {
            let start = lid[lid.len() - 1];
            lid.extend((1..=8).map(|i| {
                let (t, u) = (f64::from(i) / 8.0, 1.0 - f64::from(i) / 8.0);
                let on = |s: f64, a: f64, b: f64, e: f64| {
                    u * u * u * s + 3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t * e
                };
                (on(start.0, a.0, b.0, end.0), on(start.1, a.1, b.1, end.1))
            }));
        }
        let arc = |i: i32| 1.4 * PI * f64::from(i) / 16.0;
        let spinner = (0..=16).map(|i| (10.0 + 3.2 * arc(i).cos(), 10.0 + 3.2 * arc(i).sin())).collect();
        Shapes { lid, spinner }
    }

    fn eye(&self, eye: Eye, p: Point, moment: Moment) -> f64 {
        let lid = line(&self.lid, p) - 0.8;
        let pupil =
            |shape: &dyn Fn(Point) -> f64| moment.turned.map_or(lid, |turned| lid.min(shape(rotated(p, -turned))));
        match eye {
            Eye::Open => lid.min(disc(MIDDLE, 3.0, p)),
            Eye::Busy => pupil(&|p| line(&self.spinner, p) - 0.65),
            Eye::Wait => pupil(&|p| area(&HOURGLASS, p)),
            Eye::Alarm => lid.min(line(&[(10.0, 7.2), (10.0, 10.4)], p) - 0.8).min(disc((10.0, 13.0), 1.0, p)),
            Eye::Shut => {
                let drawn = |from: Point, to: Point| {
                    let end = |from: f64, to: f64| from + (to - from) * moment.crossed;
                    line(&[from, (end(from.0, to.0), end(from.1, to.1))], p)
                };
                let gap = drawn((3.8, 2.2), (16.8, 17.2)) - 2.5;
                let slash = drawn((3.2, 2.9), (16.8, 17.1)) - 0.8;
                lid.min(disc(MIDDLE, 3.0, p)).max(-gap).min(slash)
            }
        }
    }

    /// Two rings that run outwards from behind the eye, never inside it.
    fn waves(&self, p: Point, t: f64) -> f64 {
        if area(&self.lid, p) < 1.5 {
            return 0.0;
        }
        let ring = |since: f64| {
            let part = since / WAVE_TAKES;
            if !(0.0..1.0).contains(&part) {
                return 0.0;
            }
            let grown = 1.0 - (1.0 - part).powi(2);
            let wide = |from: f64| 24.0 * (from + (1.0 - from) * grown);
            let out = ((p.0 - 10.0) / wide(0.46)).hypot((p.1 - 10.0) / wide(0.35));
            let strong = if out < 0.78 { (out - 0.56) / 0.22 } else { (0.94 - out) / 0.16 };
            0.6 * (1.0 - grown) * strong.max(0.0)
        };
        ring(t).max(ring(t - WAVE_AFTER))
    }
}

fn disc(middle: Point, r: f64, p: Point) -> f64 {
    (p.0 - middle.0).hypot(p.1 - middle.1) - r
}

/// From a line through these points, without its width.
fn line(points: &[Point], p: Point) -> f64 {
    let from = |a: Point, b: Point| {
        let (bx, by) = (b.0 - a.0, b.1 - a.1);
        let (px, py) = (p.0 - a.0, p.1 - a.1);
        let along = ((px * bx + py * by) / (bx * bx + by * by).max(1e-9)).clamp(0.0, 1.0);
        (px - bx * along).hypot(py - by * along)
    };
    points.windows(2).map(|ends| from(ends[0], ends[1])).fold(f64::INFINITY, f64::min)
}

/// From what a line through these points and back goes around.
fn area(points: &[Point], p: Point) -> f64 {
    let back = [points[points.len() - 1], points[0]];
    let edge = line(points, p).min(line(&back, p));
    let ends = points.windows(2).chain([&back[..]]);
    let crossed = ends.filter(|ends| {
        let (a, b) = (ends[0], ends[1]);
        (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0
    });
    if crossed.count() % 2 == 1 { -edge } else { edge }
}

/// From a square of this side with round corners.
fn rounded(side: f64, p: Point) -> f64 {
    let (half, r) = (side / 2.0, side * 0.225);
    let out = |at: f64| (at - half).abs() - half + r;
    let (x, y) = (out(p.0), out(p.1));
    x.max(0.0).hypot(y.max(0.0)) + x.max(y).min(0.0) - r
}

fn rotated(p: Point, angle: f64) -> Point {
    let ((x, y), (sin, cos)) = ((p.0 - MIDDLE.0, p.1 - MIDDLE.1), angle.sin_cos());
    (MIDDLE.0 + x * cos - y * sin, MIDDLE.1 + x * sin + y * cos)
}
