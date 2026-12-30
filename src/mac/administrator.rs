//! What only an administrator can do, once one answers the system's own question: this
//! user may use the service, or the service in the app's bundle is installed. The app never
//! sees the password.

use std::ffi::{CStr, OsStr};
use std::path::Path;
use std::process::Command;

use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker, msg_send};
use objc2_app_kit::{NSApplication, NSEventMask};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleScript, NSAppleScriptErrorMessage, NSAppleScriptErrorNumber, NSBundle,
    NSDefaultRunLoopMode, NSDictionary, NSNumber, NSString, ns_string,
};

use crate::model::{Answer, Bundled, Offer, is_newer};

/// What AppleScript calls a question the user cancelled.
const CANCELLED: i32 = -128;
const INSTALLED: &str = "/usr/local/bin/thinkpol";
/// A folder of root's that nobody else can change.
const ROOTS: &str = "/private/var/root";

unsafe extern "C" {
    /// CommonCrypto's, which every program here is linked with.
    fn CC_SHA256(data: *const u8, len: u32, digest: *mut u8) -> *mut u8;
}

/// The service in the bundle, or None where the app isn't in one that has it.
pub fn bundled() -> Option<Bundled> {
    let bundle = NSBundle::mainBundle();
    let version = bundle.objectForInfoDictionaryKey(ns_string!("ThinkpolServiceVersion"))?;
    let version = version.downcast::<NSString>().ok()?.to_string();
    Some(Bundled { version, in_applications: in_applications(Path::new(&bundle.bundlePath().to_string())) })
}

/// Not on a disk image, among the downloads, or where macOS runs a download from.
pub fn in_applications(bundle: &Path) -> bool {
    let own = std::env::home_dir().is_some_and(|home| bundle.starts_with(home.join("Applications")));
    own || bundle.starts_with("/Applications")
}

pub fn allow(mtm: MainThreadMarker) -> Answer {
    let Some(user) = user() else { return failed() };
    ask(&adding(&user), mtm)
}

pub fn install(offer: Offer, mtm: MainThreadMarker) -> Answer {
    let Some(user) = user() else { return failed() };
    let program = Path::new(&NSBundle::mainBundle().bundlePath().to_string()).join("Contents/Helpers/thinkpol");
    let hash = match std::fs::read(&program) {
        Ok(data) => sha256(&data),
        Err(error) => return Answer::Failed(error.to_string()),
    };
    // One whose service was only taken out of launchd looks like none.
    if offer == Offer::Install
        && let (Some(there), Some(bundled)) = (version(Path::new(INSTALLED)), bundled())
        && is_newer(&there, &bundled.version)
    {
        return Answer::Failed(format!("{INSTALLED} is newer, {there}"));
    }
    ask(&installing(offer, &program.to_string_lossy(), &hash, &user, ROOTS), mtm)
}

/// What a thinkpol says it is.
fn version(program: &Path) -> Option<String> {
    let out = Command::new(program).arg("version").output().ok()?;
    String::from_utf8_lossy(&out.stdout).split_whitespace().nth(1).map(str::to_owned)
}

/// Whether the shell would take code from this variable of its environment: a function, or an
/// option that has it run what is in another variable. The shell that runs as root may get
/// the app's, so the app begins with putting these out of its own.
pub fn takes_code(name: &OsStr, value: &OsStr) -> bool {
    name == "SHELLOPTS" || value.as_encoded_bytes().starts_with(b"() {")
}

fn sha256(data: &[u8]) -> String {
    let mut digest = [0; 32];
    // SAFETY: it reads that many bytes and writes 32.
    unsafe { CC_SHA256(data.as_ptr(), data.len() as u32, digest.as_mut_ptr()) };
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Asks, and returns once it is answered: AppleScript is only for the main
/// thread, so the app stands still meanwhile.
fn ask(command: &str, mtm: MainThreadMarker) -> Answer {
    let answer = run(&format!("{} with administrator privileges", script(command)));
    // Clicks the app couldn't take meanwhile would ask again.
    let clicks = NSEventMask::LeftMouseDown | NSEventMask::LeftMouseUp | NSEventMask::KeyDown;
    let next = || {
        NSApplication::sharedApplication(mtm).nextEventMatchingMask_untilDate_inMode_dequeue(
            clicks,
            None,
            unsafe { NSDefaultRunLoopMode },
            true,
        )
    };
    while next().is_some() {}
    answer
}

/// The user database's name for who runs the app.
fn user() -> Option<String> {
    // SAFETY: the entry stays until this thread asks for another.
    let name = unsafe {
        let entry = libc::getpwuid(libc::getuid()).as_ref()?;
        CStr::from_ptr(entry.pw_name)
    };
    name.to_str().ok().map(str::to_owned)
}

/// One word for the shell.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// AppleScript that has the shell do it.
fn script(command: &str) -> String {
    format!("do shell script \"{}\"", command.replace('\\', r"\\").replace('"', "\\\""))
}

/// The user can change the bundle while the question is open, so what runs is a copy in a
/// folder of root's own, and only if it is what the app has read. Without the user's
/// environment, which shasum, a Perl script, would take code from; see also [takes_code]. The kernel is told to ask
/// again who is in the group, as in [adding].
fn installing(offer: Offer, program: &str, hash: &str, user: &str, roots: &str) -> String {
    let does = match offer {
        Offer::Install => format!("\"$copy/thinkpol\" service install -user {}", quoted(user)),
        Offer::Update => "\"$copy/thinkpol\" service update \"$copy/thinkpol\"".into(),
    };
    [
        // The folders that thinkpol makes are for everybody to read.
        "umask 022",
        &format!("copy=$(/usr/bin/mktemp -d {}/thinkpol.XXXXXXXX) || exit", quoted(roots)),
        "trap '/bin/rm -rf \"$copy\"' EXIT",
        &format!("/bin/cat {} > \"$copy/thinkpol\" || exit", quoted(program)),
        "hash=$(/usr/bin/env -i /usr/bin/shasum -a 256 < \"$copy/thinkpol\")",
        &format!("[ \"$hash\" = '{hash}  -' ] || {{ echo 'the app has changed meanwhile' >&2; exit 1; }}"),
        "/bin/chmod 700 \"$copy/thinkpol\" || exit",
        &format!("/usr/bin/env -i {does} || exit"),
        "/usr/bin/dsmemberutil flushcache; true",
    ]
    .join("\n")
}

/// Shell that adds the user to the group. The kernel would keep its
/// answer that they aren't in it for up to two minutes, unless told to ask again.
/// It fails when they aren't in it afterwards: one who already was is no failure.
fn adding(user: &str) -> String {
    let user = quoted(user);
    let add = format!("/usr/sbin/dseditgroup -o edit -a {user} -t user thinkpol");
    let check = format!("/usr/sbin/dseditgroup -o checkmember -m {user} thinkpol");
    format!("{add}; /usr/bin/dsmemberutil flushcache; {check}")
}

fn run(script: &str) -> Answer {
    let Some(script) = NSAppleScript::initWithSource(NSAppleScript::alloc(), &NSString::from_str(script)) else {
        return failed();
    };
    let mut error: Option<Retained<NSDictionary<NSString>>> = None;
    // The binding's own method doesn't know that a failed script returns nothing.
    let done: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![&script, executeAndReturnError: &mut error] };
    if done.is_some() {
        return Answer::Allowed;
    }
    let Some(error) = error else { return failed() };
    let number = error.objectForKey(unsafe { NSAppleScriptErrorNumber });
    match number.and_then(|number| number.downcast::<NSNumber>().ok()) {
        Some(number) if number.intValue() == CANCELLED => Answer::Cancelled,
        _ => {
            let says = error.objectForKey(unsafe { NSAppleScriptErrorMessage });
            let says = says.and_then(|says| says.downcast::<NSString>().ok());
            Answer::Failed(says.map(|says| in_a_line(&says.to_string())).unwrap_or_default())
        }
    }
}

/// What a command said as it failed, without its own name.
fn in_a_line(says: &str) -> String {
    let line = says.split_whitespace().collect::<Vec<_>>().join(" ");
    let named = ["install", "update"].iter().find_map(|name| line.strip_prefix(&format!("thinkpol service {name}: ")));
    named.map(str::to_owned).unwrap_or(line)
}

fn failed() -> Answer {
    Answer::Failed(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn said(command: &mut Command) -> String {
        let run = command.output().unwrap();
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        String::from_utf8(run.stdout).unwrap().trim_end_matches('\n').into()
    }

    #[test]
    fn a_name_stays_one_word_whatever_is_in_it() {
        for name in [
            "ann",
            "ann smith",
            "o'brien",
            "'; echo out; '",
            "\" & (do shell script \"echo out\") & \"",
            r"back\slash\",
            r#"\" \\" \'"#,
            "$(echo out) `echo out` $HOME * ~ # %s !!",
            "-d",
            "Ελένη 🦉",
        ] {
            // Says the words instead of changing the group.
            let script = script(&adding(name))
                .replace("/usr/sbin/dseditgroup", "/usr/bin/printf '[%s]'")
                .replace("/usr/bin/dsmemberutil flushcache", "/usr/bin/printf ' then '");
            assert!(!script.contains("/dse") && !script.contains("/dsm"));
            let words = said(Command::new("/usr/bin/osascript").args(["-e", &script]));
            assert_eq!(
                words,
                format!("[-o][edit][-a][{name}][-t][user][thinkpol] then [-o][checkmember][-m][{name}][thinkpol]")
            );
        }
    }

    /// In one test, since only one thread at a time may use AppleScript.
    #[test]
    fn a_cancelled_question_is_told_from_a_failed_one() {
        assert_eq!(run("return 1"), Answer::Allowed);
        assert_eq!(run("error number -128"), Answer::Cancelled);
        assert!(matches!(run("error number -60005"), Answer::Failed(_)));
        assert!(matches!(run("not AppleScript ("), Answer::Failed(_)));
        let fails =
            "echo 'thinkpol service install: this node can'\"'\"'t run yet:' >&2; echo 'no \\ keys' >&2; exit 3";
        assert_eq!(run(&script(fails)), Answer::Failed(r"this node can't run yet: no \ keys".into()));
    }

    /// A folder for root's copies, and a bundle's program that says what it is run with.
    struct Folders(PathBuf);

    impl Folders {
        fn new(name: &str) -> Folders {
            let all = std::env::temp_dir().join(format!("tray-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&all);
            fs::create_dir_all(all.join("root's")).unwrap();
            let folders = Folders(all);
            let says = "#!/bin/sh\necho \"$0\" >> \"$(dirname \"$0\")/../../ran\"\nstat -f %Lp \"$0\" \"$(dirname \"$0\")\"\n\
                        echo \"${TRAY_TEST-clean}\"\numask\nshift\nprintf '[%s]' \"$@\"\n";
            fs::write(folders.program(), says).unwrap();
            folders
        }

        fn program(&self) -> PathBuf {
            self.0.join("it's \"the\" $(app)")
        }

        /// As this user, without the one command that would change the Mac.
        fn run(&self, offer: Offer, hash: &str, user: &str) -> std::process::Output {
            let roots = self.0.join("root's");
            let command = installing(offer, self.program().to_str().unwrap(), hash, user, roots.to_str().unwrap());
            let command = command.replace("/usr/bin/dsmemberutil flushcache", "/usr/bin/printf ' then'");
            assert!(!command.contains("/dsm") && !command.contains(ROOTS));
            let mut shell = Command::new("/usr/bin/osascript");
            let out = shell.args(["-e", &script(&command)]).env("TRAY_TEST", "the user's").output().unwrap();
            assert_eq!(fs::read_dir(roots).unwrap().count(), 0, "the copy is gone");
            out
        }

        fn ran(&self) -> bool {
            self.0.join("ran").exists()
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_was_in_the_bundle_runs_from_a_folder_nobody_else_can_change() {
        let folders = Folders::new("installs");
        let hash = sha256(&fs::read(folders.program()).unwrap());
        let out = folders.run(Offer::Install, &hash, "o'brien \"x\" $HOME");
        let says = String::from_utf8(out.stdout).unwrap().replace('\r', "\n");
        assert_eq!(
            says.trim_end(),
            "700\n700\nclean\n0022\n[install][-user][o'brien \"x\" $HOME] then",
            "{:?}",
            out.stderr
        );

        let out = folders.run(Offer::Update, &hash, "ann");
        let ran = fs::read_to_string(folders.0.join("ran")).unwrap();
        let says = String::from_utf8(out.stdout).unwrap().replace('\r', "\n");
        let itself = ran.lines().last().unwrap();
        assert!(!itself.starts_with(folders.program().to_str().unwrap()));
        assert_eq!(says.trim_end(), format!("700\n700\nclean\n0022\n[update][{itself}] then"));
    }

    #[test]
    fn nothing_runs_that_was_changed_or_cant_be_read() {
        let folders = Folders::new("changed");
        let hash = sha256(&fs::read(folders.program()).unwrap());
        fs::write(folders.program(), "#!/bin/sh\necho other > \"$(dirname \"$0\")/../../ran\"\n").unwrap();
        assert!(!folders.run(Offer::Install, &hash, "ann").status.success() && !folders.ran());
        fs::set_permissions(folders.program(), fs::Permissions::from_mode(0o000)).unwrap();
        assert!(!folders.run(Offer::Update, &hash, "ann").status.success() && !folders.ran());
        fs::remove_file(folders.program()).unwrap();
        assert!(!folders.run(Offer::Install, &hash, "ann").status.success() && !folders.ran());
    }

    #[test]
    fn the_shell_gets_no_code_from_the_environment() {
        let env = said(Command::new("/bin/bash").args(["-xc", "f() { :; }; export -f f; export SHELLOPTS; env"]));
        let taken: Vec<_> = env.lines().filter_map(|line| line.split_once('=')).collect();
        let taken = taken.iter().filter(|(name, value)| takes_code(name.as_ref(), value.as_ref()));
        assert_eq!(taken.count(), 2, "{env}");
        assert!(!takes_code("HOME".as_ref(), "/".as_ref()));
    }

    #[test]
    fn a_failure_of_the_program_is_the_scripts() {
        let folders = Folders::new("fails");
        fs::write(folders.program(), "#!/bin/sh\necho 'thinkpol service update: no' >&2\nexit 1\n").unwrap();
        let hash = sha256(&fs::read(folders.program()).unwrap());
        let out = folders.run(Offer::Update, &hash, "ann");
        assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("service update: no"));
    }

    #[test]
    fn the_app_installs_only_from_applications() {
        let own = std::env::home_dir().unwrap();
        for (place, is) in [
            ("/Applications/thinkpol.app".into(), true),
            ("/Applications/Network/thinkpol.app".into(), true),
            (own.join("Applications/thinkpol.app"), true),
            (own.join("Downloads/thinkpol.app"), false),
            ("/Volumes/thinkpol/thinkpol.app".into(), false),
            ("/Volumes/thinkpol/Applications/thinkpol.app".into(), false),
            ("/private/var/folders/x/T/AppTranslocation/1234/d/thinkpol.app".into(), false),
        ] {
            assert_eq!(in_applications(&place), is, "{place:?}");
        }
    }

    #[test]
    fn it_is_who_runs_the_app() {
        assert_eq!(user().unwrap(), said(Command::new("/usr/bin/id").arg("-un")));
    }
}
