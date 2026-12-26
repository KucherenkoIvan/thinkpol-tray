//! Draws the app's icon, for `make app`: cargo run --example icon -- FOLDER.iconset

#[path = "../src/mac/eye.rs"]
#[allow(dead_code)]
mod eye;
#[path = "../src/model.rs"]
#[allow(dead_code)]
mod model;
#[path = "../src/service.rs"]
#[allow(dead_code)]
mod service;

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSColor, NSDeviceRGBColorSpace, NSGraphicsContext, NSImage,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize};

fn main() -> std::io::Result<()> {
    let folder = std::env::args().nth(1).expect("a folder's name");
    std::fs::create_dir_all(&folder)?;
    let blue = NSColor::colorWithSRGBRed_green_blue_alpha(0.04, 0.42, 1.0, 1.0);
    for size in [16, 32, 128, 256, 512] {
        for scale in [1, 2] {
            let side = f64::from(size * scale);
            // Apple's grid: a tile of 824 in 1024.
            let icon = eye::tile(model::Eye::Open, side, side * 100.0 / 1024.0, blue.clone(), NSColor::whiteColor());
            let name =
                if scale == 1 { format!("icon_{size}x{size}.png") } else { format!("icon_{size}x{size}@2x.png") };
            std::fs::write(format!("{folder}/{name}"), png(&icon, side))?;
        }
    }
    Ok(())
}

fn png(image: &NSImage, side: f64) -> Vec<u8> {
    let picture: Option<Retained<NSBitmapImageRep>> = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), side as isize, side as isize, 8, 4, true, false, NSDeviceRGBColorSpace, 0, 0,
        )
    };
    let picture = picture.expect("a picture of that size");
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&picture);
    NSGraphicsContext::setCurrentContext(context.as_deref());
    image.drawInRect(NSRect::new(NSPoint::ZERO, NSSize::new(side, side)));
    let png = unsafe { picture.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
    png.expect("a picture is a PNG").to_vec()
}
