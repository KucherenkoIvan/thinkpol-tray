//! The system's notifications, which only a bundled app may send.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2_foundation::{NSBundle, NSError, NSString, NSUserDefaults, ns_string};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use crate::model::Notice;

pub fn bundled() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

pub fn answer_with(delegate: &ProtocolObject<dyn UNUserNotificationCenterDelegate>) {
    if bundled() {
        UNUserNotificationCenter::currentNotificationCenter().setDelegate(Some(delegate));
    }
}

/// Tells the member; the first time, the system asks them whether it may.
pub fn tell(notice: Notice) {
    if !bundled() {
        eprintln!("notification: {}", notice.text());
        return;
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let allowed = RcBlock::new(move |allowed: Bool, _: *mut NSError| {
        if allowed.as_bool() {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(notice.text()));
            // The same notice again takes the earlier one's place.
            let id = NSString::from_str(&format!("{notice:?}"));
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
            UNUserNotificationCenter::currentNotificationCenter()
                .addNotificationRequest_withCompletionHandler(&request, None);
        }
    });
    center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &allowed);
}

fn told_key() -> &'static NSString {
    ns_string!("killSwitchTold")
}

pub fn kill_switch_told() -> Option<SystemTime> {
    let told = if bundled() { defaults().doubleForKey(told_key()) } else { 0.0 };
    (told > 0.0).then(|| Duration::try_from_secs_f64(told).ok()).flatten().map(|told| UNIX_EPOCH + told)
}

pub fn keep_kill_switch_told(told: SystemTime) {
    if bundled() {
        let told = told.duration_since(UNIX_EPOCH).unwrap_or_default();
        defaults().setDouble_forKey(told.as_secs_f64(), told_key());
    }
}

pub fn defaults() -> Retained<NSUserDefaults> {
    NSUserDefaults::standardUserDefaults()
}
