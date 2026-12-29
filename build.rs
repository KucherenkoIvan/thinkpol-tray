//! Reads the service's API; for Windows also the app's icon and names, and
//! WinUI's own files beside the program. `windows/setup` is built by this too.

#[allow(dead_code)]
#[path = "src/eye.rs"]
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
    if env::var("CARGO_PKG_NAME").is_ok_and(|name| name == "thinkpol-setup") {
        return setup();
    }
    prost_build::compile_protos(&["proto/localapi.proto"], &["proto"])?;
    if has_resources() {
        windows_reactor_setup::as_self_contained();
        // For the system's dialog: without this it is not in the library at all.
        println!(
            "cargo:rustc-link-arg-bins=-Wl,/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' \
             version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
        resources("thinkpol", "")?;
    }
    Ok(())
}

/// Puts what `windows/pack.py` has packed where the setup takes it into itself.
fn setup() -> std::io::Result<()> {
    println!("cargo:rerun-if-env-changed=THINKPOL_PACKED");
    for name in ["files.sha256", "files.tar.xz"] {
        let data = match env::var_os("THINKPOL_PACKED") {
            Some(packed) => std::fs::read(PathBuf::from(packed).join(name))?,
            None => vec![],
        };
        std::fs::write(out().join(name), data)?;
    }
    if has_resources() {
        std::fs::copy("setup.manifest", out().join("setup.manifest"))?;
        resources("thinkpol setup", "1 24 \"setup.manifest\"\n")?;
    }
    Ok(())
}

/// Rust's other Windows target has no WinUI, but runs the tests under Wine.
fn has_resources() -> bool {
    let is = |name: &str, value: &str| env::var(name).is_ok_and(|is| is == value);
    is("CARGO_CFG_TARGET_OS", "windows") && !(is("CARGO_CFG_TARGET_ENV", "gnu") && is("CARGO_CFG_TARGET_ABI", ""))
}

fn out() -> PathBuf {
    env::var_os("OUT_DIR").expect("cargo says where").into()
}

fn resources(name: &str, more: &str) -> std::io::Result<()> {
    let out = out();
    let sides = [16, 20, 24, 32, 40, 48, 64, 128];
    let icon = eye::ico(model::Eye::Open, &sides, 0xff_ff_ff, Some(0x0a_6b_ff), eye::Moment::REST);
    std::fs::write(out.join("thinkpol.ico"), icon)?;
    let script = format!(
        concat!(
            "1 ICON \"thinkpol.ico\"\n{more}1 VERSIONINFO\nBEGIN\n",
            "BLOCK \"StringFileInfo\"\nBEGIN\nBLOCK \"040904b0\"\nBEGIN\n",
            "VALUE \"FileDescription\", \"{name}\"\nVALUE \"ProductName\", \"thinkpol\"\n",
            "END\nEND\nBLOCK \"VarFileInfo\"\nBEGIN\nVALUE \"Translation\", 0x409, 1200\nEND\nEND\n",
        ),
        name = name,
        more = more
    );
    std::fs::write(out.join("app.rc"), script)?;
    let done = Command::new("llvm-windres").args(["-F", "pe-x86-64", "app.rc", "app.o"]).current_dir(&out).status()?;
    assert!(done.success(), "llvm-windres makes no resources");
    println!("cargo:rustc-link-arg-bins={}", out.join("app.o").display());
    Ok(())
}
