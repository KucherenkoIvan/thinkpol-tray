//! Reads the service's API; for Windows also the app's icon and names, and
//! WinUI's own files beside the program.

#[allow(dead_code)]
#[path = "src/win/eye.rs"]
mod eye;
/// What the eye's drawing needs of the app's model.
#[allow(dead_code)]
mod model {
    #[derive(Clone, Copy, PartialEq)]
    pub enum Eye {
        Open,
        Busy,
        Alarm,
        Wait,
        Shut,
    }
    #[derive(Clone, Copy, PartialEq)]
    pub enum Motion {
        Waves,
        Cross,
    }
}

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() -> std::io::Result<()> {
    prost_build::compile_protos(&["proto/localapi.proto"], &["proto"])?;
    // Rust's other Windows target has no WinUI, but runs the tests under Wine.
    let is = |name: &str, value: &str| env::var(name).is_ok_and(|is| is == value);
    if is("CARGO_CFG_TARGET_OS", "windows") && !(is("CARGO_CFG_TARGET_ENV", "gnu") && is("CARGO_CFG_TARGET_ABI", "")) {
        windows_reactor_setup::as_self_contained();
        // For the system's dialog: without this it is not in the library at all.
        println!(
            "cargo:rustc-link-arg-bins=-Wl,/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' \
             version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
        resources()?;
    }
    Ok(())
}

fn resources() -> std::io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo says where"));
    let sides = [16, 20, 24, 32, 40, 48, 64, 128];
    let icon = eye::ico(model::Eye::Open, &sides, 0xff_ff_ff, Some(0x0a_6b_ff), eye::Moment::REST);
    std::fs::write(out.join("thinkpol.ico"), icon)?;
    let script = concat!(
        "1 ICON \"thinkpol.ico\"\n",
        "1 VERSIONINFO\nBEGIN\n",
        "BLOCK \"StringFileInfo\"\nBEGIN\nBLOCK \"040904b0\"\nBEGIN\n",
        "VALUE \"FileDescription\", \"thinkpol\"\nVALUE \"ProductName\", \"thinkpol\"\n",
        "END\nEND\nBLOCK \"VarFileInfo\"\nBEGIN\nVALUE \"Translation\", 0x409, 1200\nEND\nEND\n",
    );
    std::fs::write(out.join("app.rc"), script)?;
    let done = Command::new("llvm-windres").args(["-F", "pe-x86-64", "app.rc", "app.o"]).current_dir(&out).status()?;
    assert!(done.success(), "llvm-windres makes no resources");
    println!("cargo:rustc-link-arg-bins={}", out.join("app.o").display());
    Ok(())
}
