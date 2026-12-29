//! Lets the user who runs the app use the service, once an administrator
//! answers the system's own question. The app never sees the password.

use std::ffi::CStr;

use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker, msg_send};
use objc2_app_kit::{NSApplication, NSEventMask};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleScript, NSAppleScriptErrorNumber, NSDefaultRunLoopMode, NSDictionary, NSNumber,
    NSString,
};

use crate::model::Answer;

/// What AppleScript calls a question the user cancelled.
const CANCELLED: i32 = -128;

/// Asks, and returns once it is answered: AppleScript is only for the main
/// thread, so the app stands still meanwhile.
pub fn ask(mtm: MainThreadMarker) -> Answer {
    let Some(user) = user() else { return failed() };
    let answer = run(&format!("{} with administrator privileges", adding(&user)));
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

/// AppleScript that adds the user to the group. The kernel would keep its
/// answer that they aren't in it for up to two minutes, unless told to ask again.
/// It fails when they aren't in it afterwards: one who already was is no failure.
fn adding(user: &str) -> String {
    // In quotes for the shell, and then all of it for AppleScript.
    let user = format!("'{}'", user.replace('\'', r"'\''"));
    let add = format!("/usr/sbin/dseditgroup -o edit -a {user} -t user thinkpol");
    let check = format!("/usr/sbin/dseditgroup -o checkmember -m {user} thinkpol");
    let command = format!("{add}; /usr/bin/dsmemberutil flushcache; {check}");
    format!("do shell script \"{}\"", command.replace('\\', r"\\").replace('"', "\\\""))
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
    let number = error.and_then(|error| error.objectForKey(unsafe { NSAppleScriptErrorNumber }));
    match number.and_then(|number| number.downcast::<NSNumber>().ok()) {
        Some(number) if number.intValue() == CANCELLED => Answer::Cancelled,
        _ => failed(),
    }
}

fn failed() -> Answer {
    Answer::Failed(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn said(command: &mut Command) -> String {
        let run = command.output().unwrap();
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        String::from_utf8(run.stdout).unwrap().trim_end_matches('\n').into()
    }

    #[test]
    fn a_name_stays_one_word_whatever_is_in_it() {
        for name in [
            "olya",
            "olya smith",
            "o'brien",
            "'; echo out; '",
            "\" & (do shell script \"echo out\") & \"",
            r"back\slash\",
            r#"\" \\" \'"#,
            "$(echo out) `echo out` $HOME * ~ # %s !!",
            "-d",
            "Оля 🦉",
        ] {
            // Says the words instead of changing the group.
            let script = adding(name)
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
        assert_eq!(run("error number -60005"), failed());
        assert_eq!(run("not AppleScript ("), failed());
    }

    #[test]
    fn it_is_who_runs_the_app() {
        assert_eq!(user().unwrap(), said(Command::new("/usr/bin/id").arg("-un")));
    }
}
