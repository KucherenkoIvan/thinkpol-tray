//! The app among what macOS opens at a login. Nothing installs it on a Mac, so it puts
//! itself there, once: what the member then takes out or turns off in System Settings stays so.

use objc2::msg_send;
use objc2::rc::Retained;
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager, NSBundle, ns_string};
use objc2_service_management::SMAppService;

use super::notify::{bundled, defaults};

/// Whether macOS opened this run at a login, asked while it launches.
pub fn opened() -> bool {
    let code = |name: &[u8; 4]| u32::from_be_bytes(*name);
    let Some(event) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else { return false };
    // keyAEPropData, and keyAELaunchedAsLogInItem in it.
    let why: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![&event, paramDescriptorForKeyword: code(b"prdt")] };
    why.is_some_and(|why| why.enumCodeValue() == code(b"lgit"))
}

pub fn set(on: bool) {
    // Where the app was when it put itself there; it does so again from another place.
    let key = ns_string!("opensAtLoginFrom");
    let place = NSBundle::mainBundle().bundlePath();
    // Opened where it was downloaded, it runs from a place that is another each time.
    if !bundled() || place.containsString(ns_string!("/AppTranslocation/")) {
        return;
    }
    let from = defaults().stringForKey(key);
    // An error is a refusal of the member's, or would be the same at the next try.
    if on && from.as_ref() != Some(&place) {
        let _ = unsafe { SMAppService::mainAppService().registerAndReturnError() };
        unsafe { defaults().setObject_forKey(Some(&place), key) };
    } else if !on && from.is_some() {
        let _ = unsafe { SMAppService::mainAppService().unregisterAndReturnError() };
        defaults().removeObjectForKey(key);
    }
}
