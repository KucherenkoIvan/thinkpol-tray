//! Pictures of the app for its maker, light and dark, drawn from inside it:
//! `--shot PATH OF`, where OF is "window", "refresh", "addresses", "quit", "leave", "leave NAME" of
//! another space, a link or the name of an entry node, for its picker; "failed" for an install that
//! did; or "closed", which draws nothing and leaves the app running without its window. Debug builds
//! only.

use std::path::{Path, PathBuf};

use block2::RcBlock;
use objc2::ffi::class_replaceMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{AnyThread, ClassType};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSBitmapImageFileType,
    NSBitmapImageRep, NSColor, NSCompositingOperation, NSDeviceRGBColorSpace, NSGraphicsContext, NSImage, NSRectFill,
    NSRectFillUsingOperation, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSDate, NSDictionary, NSPoint, NSRect, NSRunLoop, NSSize, NSString};

use super::bar::Bar;
use super::{App, alert};
use crate::app::{Desktop, leaving, quitting};
use crate::model::{Answer, Offer};

pub struct Shot {
    pub path: PathBuf,
    pub of: String,
}

/// Controls lose their colour while another app is in front, which one that
/// nobody clicked can't change: windows say they are the front one all the same.
fn seem_in_front() {
    extern "C-unwind" fn yes(_: &AnyObject, _: Sel) -> Bool {
        Bool::YES
    }
    // SAFETY: each takes nothing and answers with a BOOL.
    let yes: Imp = unsafe { std::mem::transmute(yes as extern "C-unwind" fn(_, _) -> _) };
    for name in [c"isKeyWindow", c"isMainWindow", c"hasKeyAppearance", c"hasMainAppearance", c"_hasActiveAppearance"] {
        let class: *const AnyClass = NSWindow::class();
        unsafe { class_replaceMethod(class.cast_mut(), Sel::register(name), yes, c"c@:".as_ptr()) };
    }
}

fn pause(ms: u64) {
    let until = NSDate::dateWithTimeIntervalSinceNow(ms as f64 / 1000.0);
    NSRunLoop::currentRunLoop().runUntilDate(&until);
}

impl Shot {
    pub fn take(&self, app: &App) {
        seem_in_front();
        pause(700);
        if self.of == "closed" {
            return app.desktop.close_window();
        }
        if self.of.starts_with("thinkpol://") {
            app.link_opened(self.of.clone());
        }
        if let ("addresses", Some(window)) = (self.of.as_str(), app.desktop.window.borrow().clone()) {
            window.open_addresses();
        }
        pause(1800);
        if let Some(window) = app.desktop.window.borrow().clone() {
            window.open_picker(&self.of);
        }
        // Some answers take their time.
        for _ in 0..12 {
            if app.with_look(|look| look.says != "Starting…") {
                break;
            }
            pause(1000);
        }
        for items in [crate::menu::items, crate::menu::spaces] {
            app.with_look(items).iter().for_each(|item| println!("{item:?}"));
        }
        if self.of == "failed" {
            app.model.borrow_mut().installing = Some(Offer::Install);
            app.answered(Answer::Failed("this node can't run yet: the reason".into()));
            pause(4000);
        }
        if self.of == "refresh" {
            app.refresh();
        }
        for (dark, suffix) in [(false, "light"), (true, "dark")] {
            let name = unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
            let look = NSAppearance::appearanceNamed(name).expect("the system's own");
            NSApplication::sharedApplication(app.desktop.mtm).setAppearance(Some(&look));
            let model = app.model.borrow();
            let question = match self.of.as_str() {
                "quit" => {
                    Some(alert(&quitting(model.quit_question().unwrap_or("(asks nothing)".into())), app.desktop.mtm))
                }
                of => of.strip_prefix("leave").map(|name| {
                    let status = model.status().expect("the service answers");
                    let other = status.spaces.iter().find(|s| s.name == name.trim());
                    let id = other.map_or(&status.space_id, |s| &s.id);
                    alert(&leaving(model.leave_question(id, false).expect("in a space")), app.desktop.mtm)
                }),
            };
            drop(model);
            let window = match &question {
                Some(alert) => {
                    alert.layout();
                    alert.window()
                }
                None => app.desktop.window.borrow().as_ref().expect("opened at the start").on_screen(),
            };
            pause(400);
            let file = |what: &str| {
                let name = self.path.file_name().unwrap_or_default().display();
                self.path.with_file_name(format!("{name}{what}-{suffix}.png"))
            };
            let content = window.contentView().expect("a window has content");
            // An alert's frame is of glass, which a picture can't show, and so is a picker's.
            let glass = question.is_some() || !window.styleMask().contains(NSWindowStyleMask::Titled);
            let frame = if glass { None } else { unsafe { content.superview() } };
            let picture = view_picture(&frame.unwrap_or(content));
            look.performAsCurrentDrawingAppearance(&RcBlock::new(|| put_on_ground(&picture)));
            save(&picture, &file(""));
            let icon = app.with_look(Bar::picture);
            let draw = RcBlock::new(|| save(&icon_picture(&icon, dark), &file("-icon")));
            look.performAsCurrentDrawingAppearance(&draw);
        }
        app.desktop.end();
    }
}

fn view_picture(view: &NSView) -> Retained<NSBitmapImageRep> {
    let picture = view.bitmapImageRepForCachingDisplayInRect(view.bounds()).expect("the window has a size");
    view.cacheDisplayInRect_toBitmapImageRep(view.bounds(), &picture);
    picture
}

fn put_on_ground(picture: &NSBitmapImageRep) {
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(NSGraphicsContext::graphicsContextWithBitmapImageRep(picture).as_deref());
    NSColor::windowBackgroundColor().setFill();
    NSRectFillUsingOperation(NSRect::new(NSPoint::ZERO, picture.size()), NSCompositingOperation::DestinationOver);
    NSGraphicsContext::restoreGraphicsState_class();
}

/// The menu bar's icon, eight times its size, on a bar's ground.
fn icon_picture(icon: &NSImage, dark: bool) -> Retained<NSBitmapImageRep> {
    let side = 8.0 * 22.0;
    let picture = blank(side as isize);
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(NSGraphicsContext::graphicsContextWithBitmapImageRep(&picture).as_deref());
    let all = NSRect::new(NSPoint::ZERO, NSSize::new(side, side));
    NSColor::colorWithWhite_alpha(if dark { 0.15 } else { 0.96 }, 1.0).setFill();
    NSRectFill(all);
    icon.drawInRect(NSRect::new(NSPoint::new(16.0, 16.0), NSSize::new(side - 32.0, side - 32.0)));
    NSGraphicsContext::restoreGraphicsState_class();
    picture
}

fn blank(side: isize) -> Retained<NSBitmapImageRep> {
    unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), side, side, 8, 4, true, false, NSDeviceRGBColorSpace, 0, 0,
        )
    }
    .expect("a small picture")
}

fn save(picture: &NSBitmapImageRep, path: &Path) {
    let png = unsafe { picture.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
    let written = png.is_some_and(|png| png.writeToFile_atomically(&NSString::from_str(&path.to_string_lossy()), true));
    println!("{} {}", if written { "wrote" } else { "NOT written:" }, path.display());
}
