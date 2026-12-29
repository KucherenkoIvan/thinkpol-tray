//! What `windows/pack.py` puts into the setup; empty in any other build.

use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lzma_rust2::XzReader;
use sha2::{Digest, Sha256};

/// Every file with its SHA-256, as `sha256sum` writes them.
pub const LIST: &str = include_str!(concat!(env!("OUT_DIR"), "/files.sha256"));
/// The files, and the list too.
pub const FILES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/files.tar.xz"));

/// A folder of this run's own, which goes with it.
pub struct Unpacked(pub PathBuf);

impl Unpacked {
    pub fn new(files: &[u8], under: &Path) -> io::Result<Unpacked> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let folder = under.join(format!("thinkpol-setup-{}-{now}", std::process::id()));
        // Fails if there is one.
        fs::create_dir(&folder)?;
        let unpacked = Unpacked(folder);
        tar::Archive::new(XzReader::new(files, false)).unpack(&unpacked.0).map_err(|error| {
            // It names the file, and what is under it has the system's reason.
            let (mut says, mut under) = (error.to_string(), error.source());
            while let Some(why) = under {
                says += &format!(": {why}");
                under = why.source();
            }
            io::Error::other(says)
        })?;
        Ok(unpacked)
    }
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        // Windows may still look for viruses in a file that has just ended.
        for _ in 0..20 {
            if fs::remove_dir_all(&self.0).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

pub fn sha256(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether the list has this file as it is.
pub fn has(list: &str, name: &str, data: &[u8]) -> bool {
    let line = format!("{}  {name}", sha256(data));
    list.lines().any(|its| its == line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn two_setups_unpack_to_folders_of_their_own_and_leave_nothing() {
        let under = std::env::temp_dir().join(format!("thinkpol-setup-test-{}", std::process::id()));
        fs::create_dir(&under).unwrap();
        let from = under.join("from");
        fs::create_dir_all(from.join("sub")).unwrap();
        fs::write(from.join("sub/ui.dll"), "ui").unwrap();
        // As pack.py does.
        let packs = "import sys, tarfile; tarfile.open(sys.argv[1], 'w:xz').add(sys.argv[2], '.')";
        let packed = under.join("files.tar.xz");
        assert!(Command::new("python3").args(["-c", packs]).args([&packed, &from]).status().unwrap().success());
        let files = fs::read(packed).unwrap();

        let (one, other) = (Unpacked::new(&files, &under).unwrap(), Unpacked::new(&files, &under).unwrap());
        let folders = [one.0.clone(), other.0.clone()];
        assert_ne!(folders[0], folders[1]);
        drop(one);
        assert_eq!(fs::read(folders[1].join("sub/ui.dll")).unwrap(), b"ui");
        drop(other);
        assert!(Unpacked::new(&files[..files.len() / 2], &under).is_err());
        assert_eq!(fs::read_dir(&under).unwrap().count(), 2, "only what the test made");
        fs::remove_dir_all(&under).unwrap();
    }

    #[test]
    fn only_a_file_as_it_is_in_the_list_is_run() {
        let list = format!("{}  a.dll\n{}  thinkpol.exe\n", sha256(b"library"), sha256(b"service"));
        assert!(has(&list, "thinkpol.exe", b"service"));
        assert!(!has(&list, "thinkpol.exe", b"changed"));
        assert!(!has(&list, "thinkpol.exe", b"library"));
        assert!(!has("", "thinkpol.exe", b""));
    }
}
