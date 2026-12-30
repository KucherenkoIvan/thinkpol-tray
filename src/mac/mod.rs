//! The app on the Mac. Everything here runs on the main thread, but for the
//! calls to the service, which end back on it.

mod administrator;
mod bar;
mod controls;
pub mod eye;
mod login;
mod notify;
mod picker;
#[cfg(debug_assertions)]
mod shot;
mod window;

use std::cell::{OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAppearance, NSApplication, NSApplicationActivationPolicy,
    NSApplicationDelegate, NSColor, NSMenu, NSMenuItem, NSWorkspace,
};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGColor;
use objc2_foundation::{NSArray, NSNotification, NSObject, NSObjectProtocol, NSString, NSURL, ns_string};
use objc2_user_notifications::{
    UNNotification, UNNotificationPresentationOptions, UNNotificationResponse, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use tokio::runtime::Handle;

use crate::app::{Desktop, Question, Yes};
use crate::model::{Bundled, Eye, Look, Motion, Notice, Offer, clean};
use bar::Bar;
use window::Window;

pub struct Options {
    pub socket: PathBuf,
    pub start_socket: PathBuf,
    #[cfg(debug_assertions)]
    pub shot: Option<shot::Shot>,
    #[cfg(debug_assertions)]
    pub bundled: Option<Bundled>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            socket: "/private/var/db/thinkpol-api/api.sock".into(),
            start_socket: "/private/var/run/org.thinkpol.start.sock".into(),
            #[cfg(debug_assertions)]
            shot: None,
            #[cfg(debug_assertions)]
            bundled: None,
        }
    }
}

#[cfg(debug_assertions)]
pub use administrator::in_applications;
pub use administrator::takes_code;
#[cfg(debug_assertions)]
pub use shot::Shot;

pub type App = crate::app::App<Mac>;

pub struct Mac {
    mtm: MainThreadMarker,
    bar: OnceCell<Retained<Bar>>,
    window: RefCell<Option<Retained<Window>>>,
    #[cfg(debug_assertions)]
    shot: Option<Shot>,
    #[cfg(debug_assertions)]
    bundled: Option<Bundled>,
}

thread_local! {
    /// The main thread's.
    static APP: OnceCell<Rc<App>> = const { OnceCell::new() };
}

fn app() -> Rc<App> {
    APP.with(|app| app.get().expect("the app is made before anything asks for it").clone())
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self, _: &NSNotification) {
            notify::answer_with(ProtocolObject::from_ref(self));
            let app = app();
            if login::opened() {
                app.stay_or_end()
            } else {
                app.open_window()
            }
            #[cfg(debug_assertions)]
            if let Some(shot) = &app.desktop.shot {
                shot.take(&app);
            }
        }

        /// The app was opened again: by its icon in Finder, say.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopened(&self, _: &NSApplication, _: bool) -> bool {
            app().reopen();
            false
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            let link = urls.firstObject().and_then(|url| url.absoluteString());
            if let Some(link) = link {
                app().link_opened(link.to_string());
            }
        }
    }

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// Shown while the window is in front too.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            present: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            present.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(&self, _: &UNUserNotificationCenter, _: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
            Mac::post(|app| app.open_window());
            done.call(());
        }
    }
);

impl Desktop for Mac {
    fn post(then: impl FnOnce(&App) + Send + 'static) {
        DispatchQueue::main().exec_async(move || then(&app()));
    }

    fn show(&self, look: &Look, motion: Option<Motion>) {
        // Not before the app is known to stay.
        self.bar.get_or_init(|| Bar::new(self.mtm)).show(look, motion);
        if let Some(window) = self.window() {
            window.show(look, motion);
        }
    }

    fn open_window(&self, look: &Look) {
        let window = self.window().unwrap_or_else(|| {
            let window = Window::new(self.mtm);
            self.window.replace(Some(window.clone()));
            window
        });
        window.show(look, None);
        window.bring_forward();
    }

    fn close_window(&self) {
        if let Some(window) = self.window() {
            window.close();
        }
    }

    fn window_shows(&self) -> bool {
        self.window.borrow().is_some()
    }

    fn confirm(&self, question: Question, yes: Yes<Mac>) {
        let application = NSApplication::sharedApplication(self.mtm);
        if application.modalWindow().is_some() {
            return;
        }
        let alert = alert(&question, self.mtm);
        application.activate();
        if alert.runModal() == NSAlertFirstButtonReturn {
            yes(&app());
        }
    }

    fn ask(&self) {
        let answer = administrator::allow(self.mtm);
        // After the refusals that came while the question was open.
        Mac::post(move |app| app.answered(answer));
    }

    fn bundled(&self) -> Option<Bundled> {
        #[cfg(debug_assertions)]
        if self.bundled.is_some() {
            return self.bundled.clone();
        }
        administrator::bundled()
    }

    fn install(&self, offer: Offer) {
        // Once the window says so: it stands still from then on.
        DispatchQueue::main().exec_async(move || {
            let mac = &app().desktop;
            if let Some(window) = mac.window() {
                window.draw();
            }
            let answer = administrator::install(offer, mac.mtm);
            Mac::post(move |app| app.answered(answer));
        });
    }

    fn tell(&self, notice: Notice) {
        notify::tell(notice);
    }

    fn open_at_login(&self, on: bool) {
        login::set(on);
    }

    fn show_file(&self, path: &Path) {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
    }

    fn kill_switch_told() -> Option<SystemTime> {
        notify::kill_switch_told()
    }

    fn keep_kill_switch_told(told: SystemTime) {
        notify::keep_kill_switch_told(told);
    }

    fn end(&self) {
        // The system doesn't end an app with a sheet open.
        self.close_window();
        NSApplication::sharedApplication(self.mtm).terminate(None);
    }
}

impl Mac {
    fn window(&self) -> Option<Retained<Window>> {
        self.window.borrow().clone()
    }

    fn bar(&self, then: impl FnOnce(&Bar)) {
        if let Some(bar) = self.bar.get() {
            then(bar);
        }
    }
}

fn alert(question: &Question, mtm: MainThreadMarker) -> Retained<NSAlert> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&text(&question.title));
    alert.setInformativeText(&text(&question.says));
    let icon = eye::tile(Eye::Shut, 64.0, 4.0, NSColor::labelColor(), NSColor::windowBackgroundColor());
    unsafe { alert.setIcon(Some(&icon)) };
    let yes = alert.addButtonWithTitle(&text(question.yes));
    let cancel = alert.addButtonWithTitle(ns_string!("Cancel"));
    if question.careful {
        yes.setKeyEquivalent(ns_string!(""));
        cancel.setKeyEquivalent(ns_string!("\r"));
    }
    alert
}

/// The one way a string of the service's gets on the screen.
fn text(string: &str) -> Retained<NSString> {
    NSString::from_str(&clean(string))
}

fn resolved(color: &NSColor, appearance: &NSAppearance) -> CFRetained<CGColor> {
    let resolved = OnceCell::new();
    appearance.performAsCurrentDrawingAppearance(&RcBlock::new(|| drop(resolved.set(color.CGColor()))));
    resolved.into_inner().expect("the block runs at once").into()
}

/// The keys of editing and of the window, which come with a menu that a menu bar app never shows.
fn edit_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let main = NSMenu::new(mtm);
    let edit = NSMenu::new(mtm);
    for (title, action, key) in [
        (ns_string!("Undo"), sel!(undo:), ns_string!("z")),
        (ns_string!("Cut"), sel!(cut:), ns_string!("x")),
        (ns_string!("Copy"), sel!(copy:), ns_string!("c")),
        (ns_string!("Paste"), sel!(paste:), ns_string!("v")),
        (ns_string!("Select All"), sel!(selectAll:), ns_string!("a")),
        (ns_string!("Refresh"), sel!(refresh:), ns_string!("r")),
        (ns_string!("Close"), sel!(performClose:), ns_string!("w")),
    ] {
        unsafe { edit.addItemWithTitle_action_keyEquivalent(title, Some(action), key) };
    }
    let item = NSMenuItem::new(mtm);
    item.setSubmenu(Some(&edit));
    main.addItem(&item);
    main
}

pub fn run(options: Options, calls: Handle) {
    let mtm = MainThreadMarker::new().expect("main runs on the main thread");
    let application = NSApplication::sharedApplication(mtm);
    application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    application.setMainMenu(Some(&edit_menu(mtm)));
    // Among the windows that macOS opens again it would come with its own; [login] is the way.
    application.disableRelaunchOnLogin();
    let Options { socket, start_socket, .. } = options;
    let mac = Mac {
        mtm,
        bar: OnceCell::new(),
        window: RefCell::default(),
        #[cfg(debug_assertions)]
        shot: options.shot,
        #[cfg(debug_assertions)]
        bundled: options.bundled,
    };
    let _ = APP.with(|cell| cell.set(Rc::new(App::new(mac, socket, start_socket, calls))));
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(mtm), init] };
    // The application doesn't keep it.
    application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    application.run();
}
