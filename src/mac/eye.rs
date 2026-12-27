//! The eye: one drawing for the menu bar, the window's tile and the app's
//! icon, in a box 20 wide and high whose y runs down.

use std::f64::consts::PI;
use std::ptr::null;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2_app_kit::{NSColor, NSGraphicsContext, NSImage, NSWorkspace};
use objc2_core_foundation::{CFRetained, CGAffineTransform, CGFloat, CGPoint, CGRect, CGSize, Type};
use objc2_core_graphics::{CGColor, CGContext, CGLineCap, CGLineJoin, CGMutablePath, CGPath};
use objc2_foundation::{NSArray, NSNumber, NSRect, NSSize, NSValue, ns_string};
use objc2_quartz_core::{
    CABasicAnimation, CACurrentMediaTime, CAGradientLayer, CAKeyframeAnimation, CALayer, CAMediaTiming,
    CAMediaTimingFunction, CAShapeLayer, CATransform3D, NSValueCATransform3DAdditions, kCAAnimationDiscrete,
    kCAGradientLayerRadial,
};

use crate::model::{Eye, Motion};

const BOX: CGFloat = 20.0;
const MIDDLE: CGPoint = CGPoint { x: 10.0, y: 10.0 };
const CROSS_TAKES: f64 = 0.28;
const WAVE_TAKES: f64 = 1.1;
/// The hourglass turns once in this long, for the first minute.
const TURN_TAKES: f64 = 4.0;

type Path = CFRetained<CGPath>;

fn at(x: CGFloat, y: CGFloat) -> CGPoint {
    CGPoint { x, y }
}

fn around(middle: CGPoint, rx: CGFloat, ry: CGFloat) -> CGRect {
    CGRect::new(at(middle.x - rx, middle.y - ry), CGSize::new(rx * 2.0, ry * 2.0))
}

// SAFETY, here and below: a null transform is the identity.

fn polygon(points: &[CGPoint]) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    unsafe { CGMutablePath::move_to_point(Some(&path), null(), points[0].x, points[0].y) };
    for p in &points[1..] {
        unsafe { CGMutablePath::add_line_to_point(Some(&path), null(), p.x, p.y) };
    }
    path
}

fn disc(middle: CGPoint, r: CGFloat) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    unsafe { CGMutablePath::add_ellipse_in_rect(Some(&path), null(), around(middle, r, r)) };
    path
}

fn stroked(path: &CGPath, width: CGFloat) -> Path {
    unsafe { CGPath::new_copy_by_stroking_path(Some(path), null(), width, CGLineCap::Round, CGLineJoin::Round, 4.0) }
        .expect("a path that isn't empty has an outline")
}

fn without(path: &CGPath, cut: &CGPath) -> Path {
    CGPath::new_copy_by_subtracting_path(Some(path), Some(cut), false).expect("both paths are valid")
}

/// A path that is no longer added to.
fn whole_path(path: &CGPath) -> Path {
    path.retain()
}

fn together(parts: &[&CGPath]) -> Path {
    let all = CGMutablePath::new();
    for part in parts {
        unsafe { CGMutablePath::add_path(Some(&all), null(), Some(part)) };
    }
    whole_path(&all)
}

fn lid() -> Path {
    let path = polygon(&[at(1.5, 10.0)]);
    for [ax, ay, bx, by, x, y] in [
        [4.0, 5.7, 7.0, 4.0, 10.0, 4.0],
        [13.0, 4.0, 16.0, 5.7, 18.5, 10.0],
        [16.0, 14.3, 13.0, 16.0, 10.0, 16.0],
        [7.0, 16.0, 4.0, 14.3, 1.5, 10.0],
    ] {
        unsafe { CGMutablePath::add_curve_to_point(Some(&path), null(), ax, ay, bx, by, x, y) };
    }
    CGMutablePath::close_subpath(Some(&path));
    whole_path(&path)
}

fn hourglass() -> Path {
    let half = [at(7.1, 6.3), at(12.9, 6.3), at(12.9, 7.0), at(10.7, 10.0), at(12.9, 13.0), at(12.9, 13.7)];
    let rest = [at(7.1, 13.7), at(7.1, 13.0), at(9.3, 10.0), at(7.1, 7.0)];
    whole_path(&polygon(&[&half[..], &rest].concat()))
}

fn spinner() -> Path {
    let arc = CGMutablePath::new();
    unsafe { CGMutablePath::add_arc(Some(&arc), null(), 10.0, 10.0, 3.2, 0.0, 1.4 * PI, false) };
    stroked(&arc, 1.3)
}

/// The eye crossed out as far as `drawn`, from 0 to 1.
fn crossed(drawn: CGFloat) -> Path {
    let line = |from: CGPoint, to: CGPoint| {
        polygon(&[from, at(from.x + (to.x - from.x) * drawn, from.y + (to.y - from.y) * drawn)])
    };
    let eye = together(&[&stroked(&lid(), 1.6), &disc(MIDDLE, 3.0)]);
    let gap = stroked(&line(at(3.8, 2.2), at(16.8, 17.2)), 5.0);
    let slash = stroked(&line(at(3.2, 2.9), at(16.8, 17.1)), 1.6);
    together(&[&without(&eye, &gap), &slash])
}

/// The part of the eye that stands still while the rest moves.
fn outline(eye: Eye) -> Path {
    let lid = stroked(&lid(), 1.6);
    match eye {
        Eye::Open => together(&[&lid, &disc(MIDDLE, 3.0)]),
        Eye::Busy | Eye::Wait => lid,
        Eye::Alarm => {
            let mark = stroked(&polygon(&[at(10.0, 7.2), at(10.0, 10.4)]), 1.6);
            together(&[&lid, &mark, &disc(at(10.0, 13.0), 1.0)])
        }
        Eye::Shut => crossed(1.0),
    }
}

fn pupil(eye: Eye) -> Option<Path> {
    match eye {
        Eye::Busy => Some(spinner()),
        Eye::Wait => Some(hourglass()),
        _ => None,
    }
}

fn whole(eye: Eye) -> Path {
    match pupil(eye) {
        Some(pupil) => together(&[&outline(eye), &pupil]),
        None => outline(eye),
    }
}

/// Fills the eye in a square of the context, whose y runs down.
fn fill(context: &CGContext, eye: &CGPath, square: CGRect, color: &NSColor) {
    CGContext::save_g_state(Some(context));
    CGContext::translate_ctm(Some(context), square.origin.x, square.origin.y);
    CGContext::scale_ctm(Some(context), square.size.width / BOX, square.size.height / BOX);
    CGContext::add_path(Some(context), Some(eye));
    CGContext::set_fill_color_with_color(Some(context), Some(&color.CGColor()));
    CGContext::fill_path(Some(context));
    CGContext::restore_g_state(Some(context));
}

fn picture(side: CGFloat, draw: impl Fn(&CGContext) + 'static) -> Retained<NSImage> {
    let draw = RcBlock::new(move |_: NSRect| {
        let Some(context) = NSGraphicsContext::currentContext() else { return Bool::NO };
        draw(&context.CGContext());
        Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), true, &draw)
}

/// The eye alone. Without a colour it takes the menu bar's.
pub fn image(eye: Eye, side: CGFloat, color: Option<Retained<NSColor>>) -> Retained<NSImage> {
    let shape = whole(eye);
    let template = color.is_none();
    let color = color.unwrap_or_else(NSColor::blackColor);
    let square = CGRect::new(at(0.0, 0.0), CGSize::new(side, side));
    let image = picture(side, move |context| fill(context, &shape, square, &color));
    image.setTemplate(template);
    image
}

/// The eye on its tile, as the app's icon and in a question; `margin` around it.
pub fn tile(
    eye: Eye,
    side: CGFloat,
    margin: CGFloat,
    tile: Retained<NSColor>,
    ink: Retained<NSColor>,
) -> Retained<NSImage> {
    let shape = whole(eye);
    let wide = side - 2.0 * margin;
    picture(side, move |context| {
        let square = CGRect::new(at(margin, margin), CGSize::new(wide, wide));
        let radius = wide * 0.225;
        let path = unsafe { CGPath::with_rounded_rect(square, radius, radius, null()) };
        CGContext::add_path(Some(context), Some(&path));
        CGContext::set_fill_color_with_color(Some(context), Some(&tile.CGColor()));
        CGContext::fill_path(Some(context));
        let inset = wide * 0.175;
        let eye = CGRect::new(at(margin + inset, margin + inset), CGSize::new(wide - 2.0 * inset, wide - 2.0 * inset));
        fill(context, &shape, eye, &ink);
    })
}

/// Where the eye's layers are shown.
#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    /// The waves fade before the bar's edge.
    MenuBar,
    /// The waves run to the tile's edge, which cuts them.
    Tile,
}

/// The eye as layers, in a layer `side` wide: those that move, and unless the
/// menu bar's image shows it, the part that stands still. None when the image
/// alone will do.
pub fn layers(
    eye: Eye,
    motion: Option<Motion>,
    side: CGFloat,
    scale: CGFloat,
    color: &CGColor,
    place: Place,
    _: MainThreadMarker,
) -> Option<Retained<CALayer>> {
    let still = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    let motion = motion.filter(|_| !still);
    let moves = !still && matches!(eye, Eye::Busy | Eye::Wait);
    if place == Place::MenuBar && motion.is_none() && !moves {
        return None;
    }

    let root = CALayer::new();
    root.setBounds(CGRect::new(at(0.0, 0.0), CGSize::new(side, side)));
    root.setGeometryFlipped(true);
    let eye_layers = Eyes { side, scale, color };
    if motion == Some(Motion::Waves) {
        root.addSublayer(&eye_layers.waves(place));
    }
    let shape = eye_layers.shape(&outline(eye));
    if motion == Some(Motion::Cross) {
        shape.addAnimation_forKey(&eye_layers.crossing(), None);
    }
    root.addSublayer(&shape);
    if let Some(pupil) = pupil(eye) {
        let pupil = eye_layers.shape(&pupil);
        if !still {
            let animation = if eye == Eye::Busy { spinning() } else { turning() };
            pupil.addAnimation_forKey(&animation, None);
        }
        root.addSublayer(&pupil);
    }
    Some(root)
}

struct Eyes<'a> {
    side: CGFloat,
    scale: CGFloat,
    color: &'a CGColor,
}

impl Eyes<'_> {
    fn scaled(&self, path: &CGPath) -> Path {
        let by = self.side / BOX;
        let transform = CGAffineTransform { a: by, b: 0.0, c: 0.0, d: by, tx: 0.0, ty: 0.0 };
        unsafe { CGPath::new_copy_by_transforming_path(Some(path), &transform) }.expect("scaling keeps a path")
    }

    fn shape(&self, path: &CGPath) -> Retained<CAShapeLayer> {
        let layer = CAShapeLayer::new();
        layer.setFrame(CGRect::new(at(0.0, 0.0), CGSize::new(self.side, self.side)));
        layer.setContentsScale(self.scale);
        layer.setPath(Some(&self.scaled(path)));
        layer.setFillColor(Some(self.color));
        layer
    }

    fn crossing(&self) -> Retained<CAKeyframeAnimation> {
        let paths: Vec<_> = (0..=16)
            .map(|frame| {
                let left = 1.0 - f64::from(frame) / 16.0;
                self.scaled(&crossed((1.0 - left * left).max(0.001)))
            })
            .collect();
        let paths: Vec<&AnyObject> = paths.iter().map(|path| AsRef::<AnyObject>::as_ref(&**path)).collect();
        let animation = CAKeyframeAnimation::animationWithKeyPath(Some(ns_string!("path")));
        unsafe {
            animation.setValues(Some(&NSArray::from_slice(&paths)));
            animation.setCalculationMode(kCAAnimationDiscrete);
        }
        animation.setDuration(CROSS_TAKES);
        animation
    }

    /// Two rings that run outwards from behind the eye, never inside it.
    fn waves(&self, place: Place) -> Retained<CALayer> {
        let middle = at(self.side / 2.0, self.side / 2.0);
        let units = |n: CGFloat| n * self.side / BOX;
        let all = around(middle, units(30.0), units(30.0));
        let clear = CGColor::new_copy_with_alpha(Some(self.color), 0.0).expect("a colour has an alpha");

        // The layers inside have the eye's own coordinates.
        let waves = CALayer::new();
        waves.setBounds(all);
        waves.setPosition(middle);
        for delay in [0.0, 0.32] {
            let ring =
                radial(around(middle, units(24.0), units(24.0)), &[(0.56, &clear), (0.78, self.color), (0.94, &clear)]);
            ring.setOpacity(0.0);
            let grow = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform")));
            let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
            unsafe {
                grow.setFromValue(Some(&NSValue::valueWithCATransform3D(CATransform3D::new_scale(0.46, 0.35, 1.0))));
                fade.setFromValue(Some(&NSNumber::new_f64(0.6)));
            }
            for animation in [grow, fade] {
                animation.setDuration(WAVE_TAKES);
                animation.setBeginTime(CACurrentMediaTime() + delay);
                animation
                    .setTimingFunction(Some(&CAMediaTimingFunction::functionWithControlPoints(0.25, 0.6, 0.5, 1.0)));
                ring.addAnimation_forKey(&animation, None);
            }
            waves.addSublayer(&ring);
        }

        let eye = together(&[&lid(), &stroked(&lid(), 3.0)]);
        let around_eye = unsafe { CGPath::with_rect(around(MIDDLE, 30.0, 30.0), null()) };
        let mask = self.shape(&without(&around_eye, &eye));
        unsafe { waves.setMask(Some(&mask)) };
        if place == Place::Tile {
            return waves;
        }
        let bar = CALayer::new();
        bar.setBounds(all);
        bar.setPosition(middle);
        bar.addSublayer(&waves);
        let edge = radial(around(middle, units(16.5), units(11.3)), &[(0.72, self.color), (1.0, &clear)]);
        unsafe { bar.setMask(Some(&edge)) };
        bar
    }
}

fn radial(frame: CGRect, stops: &[(CGFloat, &CGColor)]) -> Retained<CAGradientLayer> {
    let layer = CAGradientLayer::new();
    layer.setFrame(frame);
    layer.setType(unsafe { kCAGradientLayerRadial });
    layer.setStartPoint(at(0.5, 0.5));
    layer.setEndPoint(at(1.0, 1.0));
    let colors: Vec<&AnyObject> = stops.iter().map(|(_, color)| AsRef::<AnyObject>::as_ref(*color)).collect();
    let stops: Vec<_> = stops.iter().map(|(at, _)| NSNumber::new_f64(*at)).collect();
    unsafe { layer.setColors(Some(&NSArray::from_slice(&colors))) };
    layer.setLocations(Some(&NSArray::from_retained_slice(&stops)));
    layer
}

fn rotating(angles: &[f64], takes: f64, times: f32) -> Retained<CAKeyframeAnimation> {
    let animation = CAKeyframeAnimation::animationWithKeyPath(Some(ns_string!("transform.rotation.z")));
    let angles: Vec<_> = angles.iter().map(|angle| NSNumber::new_f64(*angle)).collect();
    let angles: Vec<&AnyObject> = angles.iter().map(|angle| -> &AnyObject { angle }).collect();
    unsafe { animation.setValues(Some(&NSArray::from_slice(&angles))) };
    animation.setDuration(takes);
    animation.setRepeatCount(times);
    animation
}

fn spinning() -> Retained<CAKeyframeAnimation> {
    // For a minute: then the eye says enough at rest.
    rotating(&[0.0, 2.0 * PI], 0.9, 66.0)
}

fn turning() -> Retained<CAKeyframeAnimation> {
    let animation = rotating(&[0.0, 0.0, PI, PI], TURN_TAKES, (60.0 / TURN_TAKES) as f32);
    let times = [0.0, 0.75, 0.9, 1.0].map(NSNumber::new_f64);
    animation.setKeyTimes(Some(&NSArray::from_retained_slice(&times)));
    animation
}
