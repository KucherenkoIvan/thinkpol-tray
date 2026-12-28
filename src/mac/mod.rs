//! The app on the Mac. Everything here runs on the main thread, but for the
//! calls to the service, which end back on it.

mod allow;
mod bar;
mod controls;
pub mod eye;
mod notify;
mod picker;
#[cfg(debug_assertions)]
mod shot;
mod window;

use std::cell::{OnceCell, RefCell};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAppearance, NSApplication, NSApplicationActivationPolicy,
    NSApplicationDelegate, NSColor, NSMenu, NSMenuItem,
};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGColor;
use objc2_foundation::{NSArray, NSNotification, NSObject, NSObjectProtocol, NSString, NSURL, ns_string};
use objc2_user_notifications::{
    UNNotification, UNNotificationPresentationOptions, UNNotificationResponse, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use tokio::runtime::Handle;
use tokio::task::AbortHandle;

use crate::menu::Command;
use crate::model::{Answer, Eye, Look, Model, Motion, Page, clean, motion};
use crate::service::{self, Action, Failure, api};
use bar::Bar;
use window::Window;

/// Between two statuses while the window is open, and while it is closed.
const OPEN_INTERVAL: Duration = Duration::from_secs(1);
const CLOSED_INTERVAL: Duration = Duration::from_secs(3);

pub struct Options {
    pub socket: PathBuf,
    pub start_socket: PathBuf,
    #[cfg(debug_assertions)]
    pub shot: Option<shot::Shot>,
}

#[cfg(debug_assertions)]
pub use shot::Shot;

pub struct Ivars {
    options: Options,
    calls: Handle,
    model: RefCell<Model>,
    /// What the icon and the window show.
    look: RefCell<Option<Look>>,
    watching: RefCell<Option<AbortHandle>>,
    bar: OnceCell<Retained<Bar>>,
    window: RefCell<Option<Retained<Window>>>,
}

thread_local! {
    /// The main thread's.
    static APP: OnceCell<Retained<App>> = const { OnceCell::new() };
}

fn app() -> Retained<App> {
    APP.with(|app| app.get().expect("the app is made before anything asks for it").clone())
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct App;

    unsafe impl NSObjectProtocol for App {}

    unsafe impl NSApplicationDelegate for App {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self, _: &NSNotification) {
            notify::answer_with(ProtocolObject::from_ref(self));
            let _ = self.ivars().bar.set(Bar::new(self.mtm()));
            self.open_window();
            #[cfg(debug_assertions)]
            if let Some(shot) = &self.ivars().options.shot {
                shot.take(self);
            }
        }

        /// The app was opened again: by its icon in Finder, say.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopened(&self, _: &NSApplication, _: bool) -> bool {
            self.reopen();
            false
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            let link = urls.firstObject().and_then(|url| url.absoluteString());
            if let Some(link) = link {
                self.link_opened(link.to_string());
            }
        }
    }

    unsafe impl UNUserNotificationCenterDelegate for App {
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
            on_main(|app| app.open_window());
            done.call(());
        }
    }
);

fn on_main(then: impl FnOnce(&App) + Send + 'static) {
    DispatchQueue::main().exec_async(move || then(&app()));
}

impl App {
    /// Opens the window, and starts a service that is down.
    fn reopen(&self) {
        self.ivars().model.borrow_mut().opened();
        self.open_window();
    }

    fn link_opened(&self, link: String) {
        self.ivars().model.borrow_mut().link_opened(link);
        self.reopen();
    }

    fn command(&self, command: Command) {
        match command {
            Command::Act(action) => self.act(action),
            Command::Window => self.reopen(),
            Command::Allow => self.allow(),
            Command::StopJoin => self.stop_join(),
            Command::Leave => self.leave(),
            Command::Quit => self.quit(),
        }
    }

    fn act(&self, action: Action) {
        let id = self.ivars().model.borrow_mut().begin(action.clone());
        self.render(None);
        let socket = self.ivars().options.socket.clone();
        self.ivars().calls.spawn(async move {
            let result = service::act(&socket, action).await;
            on_main(move |app| {
                let refused = result.is_err();
                app.ivars().model.borrow_mut().done(id, result, SystemTime::now());
                app.changed();
                if refused {
                    app.show_refusal();
                }
            });
        });
    }

    /// A refusal is read in the window, wherever the click was, and beside
    /// what the service made of the click all the same.
    fn show_refusal(&self) {
        if self.ivars().window.borrow().is_none() {
            self.open_window();
        } else {
            self.watch(OPEN_INTERVAL);
        }
    }

    fn failed(&self, failure: &Failure) {
        self.ivars().model.borrow_mut().failed(failure);
        self.render(None);
        self.show_refusal();
    }

    fn join(&self, form: api::JoinRequest) {
        let request = self.ivars().model.borrow().join_request(form);
        let socket = self.ivars().options.socket.clone();
        self.ivars().calls.spawn(async move {
            let result = service::join(&socket, request).await;
            on_main(move |app| match result {
                Ok(progress) => {
                    app.ivars().model.borrow_mut().joining(progress);
                    app.changed();
                }
                Err(failure) => app.failed(&failure),
            });
        });
    }

    fn allow(&self) {
        // A menu that stayed open may still offer it.
        if self.with_look(|look| look.page != Page::NotAllowed) {
            return;
        }
        let answer = allow::ask(self.mtm());
        // After the refusals that came while the question was open.
        on_main(move |app| {
            app.ivars().model.borrow_mut().asked_to_allow(answer);
            if answer == Answer::Cancelled {
                return app.render(None);
            }
            // Asks the service again at once.
            app.reopen();
        });
    }

    fn stop_join(&self) {
        let socket = self.ivars().options.socket.clone();
        self.ivars().calls.spawn(async move {
            let result = service::stop_join(&socket).await;
            on_main(move |app| match result {
                Ok(()) => {
                    app.close_window();
                    app.ivars().model.borrow_mut().join_dropped();
                    app.render(None);
                }
                Err(failure) => app.failed(&failure),
            });
        });
    }

    fn quit(&self) {
        let mtm = self.mtm();
        if NSApplication::sharedApplication(mtm).modalWindow().is_some() {
            return;
        }
        let question = self.ivars().model.borrow().quit_question();
        if question.is_some_and(|question| !confirmed(&quit_alert(question, mtm))) {
            return;
        }
        if !self.ivars().model.borrow().can_quit_service() {
            return self.end();
        }
        let socket = self.ivars().options.socket.clone();
        self.ivars().calls.spawn(async move {
            let result = service::quit(&socket).await;
            on_main(move |app| match result {
                Ok(()) | Err(Failure::Stopped) => app.end(),
                Err(failure) => app.end_failed("quit", &failure),
            });
        });
    }

    fn end_failed(&self, what: &str, failure: &Failure) {
        self.ivars().model.borrow_mut().end_failed(what, failure);
        self.render(None);
        self.show_refusal();
    }

    fn leave(&self) {
        let mtm = self.mtm();
        if NSApplication::sharedApplication(mtm).modalWindow().is_some() {
            return;
        }
        let question = self.ivars().model.borrow().leave_question();
        if !question.is_some_and(|question| confirmed(&leave_alert(&question, mtm))) {
            return;
        }
        let socket = self.ivars().options.socket.clone();
        self.ivars().calls.spawn(async move {
            let result = service::leave(&socket).await;
            on_main(move |app| match result {
                Ok(()) | Err(Failure::Stopped) => {
                    app.ivars().model.borrow_mut().left(SystemTime::now());
                    app.render(None);
                }
                Err(failure) => app.end_failed("leave", &failure),
            });
        });
    }

    fn end(&self) {
        // The system doesn't end an app with a sheet open.
        self.close_window();
        NSApplication::sharedApplication(self.mtm()).terminate(None);
    }

    fn open_window(&self) {
        let open = self.ivars().window.borrow().clone();
        let window = open.unwrap_or_else(|| {
            let window = Window::new(self.mtm());
            self.ivars().window.replace(Some(window.clone()));
            window
        });
        self.watch(OPEN_INTERVAL);
        self.with_look(|look| window.show(look, None));
        self.render(None);
        window.bring_forward();
    }

    fn close_window(&self) {
        let window = self.ivars().window.borrow().clone();
        if let Some(window) = window {
            window.close();
        }
    }

    /// The window is closing, and its views go with it.
    fn window_closed(&self) {
        self.ivars().window.take();
        self.ivars().model.borrow_mut().window_closed();
        self.render(None);
        self.watch(CLOSED_INTERVAL);
    }

    /// Follows the service's status from now on, once every interval.
    fn watch(&self, interval: Duration) {
        let socket = self.ivars().options.socket.clone();
        let watching = self.ivars().calls.spawn(async move {
            let show = |answer| on_main(move |app| app.heard(answer));
            service::watch(&socket, interval, show).await;
        });
        if let Some(before) = self.ivars().watching.replace(Some(watching.abort_handle())) {
            before.abort();
        }
    }

    fn heard(&self, answer: Result<api::Status, Failure>) {
        let start = self.ivars().model.borrow_mut().heard(answer, SystemTime::now());
        self.changed();
        if start {
            let Options { socket, start_socket, .. } = &self.ivars().options;
            let (socket, start_socket) = (socket.clone(), start_socket.clone());
            self.ivars().calls.spawn(async move {
                let result = service::start(&start_socket, &socket).await;
                on_main(move |app| {
                    app.ivars().model.borrow_mut().started(result);
                    app.render(None);
                });
            });
        }
    }

    fn changed(&self) {
        let (notices, follow) = {
            let mut model = self.ivars().model.borrow_mut();
            let told = model.kill_switch_told;
            let notices = model.notices(SystemTime::now());
            if let Some(told) = model.kill_switch_told.filter(|_| model.kill_switch_told != told) {
                notify::keep_kill_switch_told(told);
            }
            (notices, model.follow_join())
        };
        self.render((!notices.is_empty()).then_some(Motion::Waves));
        notices.into_iter().for_each(notify::tell);
        if follow {
            let socket = self.ivars().options.socket.clone();
            self.ivars().calls.spawn(async move {
                service::watch_join(&socket, |progress| on_main(move |app| app.join_moved(progress))).await;
                on_main(|app| {
                    app.ivars().model.borrow_mut().join_unfollowed();
                    app.render(None);
                });
            });
        }
    }

    fn join_moved(&self, progress: api::JoinProgress) {
        let notice = self.ivars().model.borrow_mut().join_moved(progress);
        self.render(None);
        if let Some(notice) = notice {
            notify::tell(notice);
        }
    }

    /// Shows what changed, with the change's motion or else this one.
    fn render(&self, or: Option<Motion>) {
        let look = self.ivars().model.borrow().look();
        let was = self.ivars().look.borrow().clone();
        if was.as_ref() == Some(&look) && or.is_none() {
            return;
        }
        let motion = was.and_then(|was| motion((was.eye, was.tint), (look.eye, look.tint))).or(or);
        self.ivars().look.replace(Some(look.clone()));
        self.bar(|bar| bar.show(&look, motion));
        let window = self.ivars().window.borrow().clone();
        if let Some(window) = window {
            window.show(&look, motion);
        }
    }

    fn with_look<T>(&self, then: impl FnOnce(&Look) -> T) -> T {
        let look = self.ivars().model.borrow().look();
        then(&look)
    }

    fn bar(&self, then: impl FnOnce(&Bar)) {
        if let Some(bar) = self.ivars().bar.get() {
            then(bar);
        }
    }
}

fn quit_alert(question: &str, mtm: MainThreadMarker) -> Retained<NSAlert> {
    alert("Quit thinkpol?", question, ns_string!("Quit"), mtm)
}

fn leave_alert((title, does): &(String, &str), mtm: MainThreadMarker) -> Retained<NSAlert> {
    let alert = alert(title, does, ns_string!("Leave"), mtm);
    // Return is Cancel's: there is no way back from this one.
    let buttons = alert.buttons();
    buttons.objectAtIndex(0).setKeyEquivalent(ns_string!(""));
    buttons.objectAtIndex(1).setKeyEquivalent(ns_string!("\r"));
    alert
}

fn alert(title: &str, says: &str, yes: &NSString, mtm: MainThreadMarker) -> Retained<NSAlert> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&text(title));
    alert.setInformativeText(&text(says));
    let icon = eye::tile(Eye::Shut, 64.0, 4.0, NSColor::labelColor(), NSColor::windowBackgroundColor());
    unsafe { alert.setIcon(Some(&icon)) };
    alert.addButtonWithTitle(yes);
    alert.addButtonWithTitle(ns_string!("Cancel"));
    alert
}

fn confirmed(alert: &NSAlert) -> bool {
    NSApplication::sharedApplication(alert.mtm()).activate();
    alert.runModal() == NSAlertFirstButtonReturn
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

/// The keys of editing, which come with a menu that a menu bar app never shows.
fn edit_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let main = NSMenu::new(mtm);
    let edit = NSMenu::new(mtm);
    for (title, action, key) in [
        (ns_string!("Undo"), sel!(undo:), ns_string!("z")),
        (ns_string!("Cut"), sel!(cut:), ns_string!("x")),
        (ns_string!("Copy"), sel!(copy:), ns_string!("c")),
        (ns_string!("Paste"), sel!(paste:), ns_string!("v")),
        (ns_string!("Select All"), sel!(selectAll:), ns_string!("a")),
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
    let app = App::alloc(mtm).set_ivars(Ivars {
        options,
        calls,
        model: RefCell::new(Model::new(notify::kill_switch_told())),
        look: RefCell::default(),
        watching: RefCell::default(),
        bar: OnceCell::new(),
        window: RefCell::default(),
    });
    let app: Retained<App> = unsafe { msg_send![super(app), init] };
    application.setDelegate(Some(ProtocolObject::from_ref(&*app)));
    let _ = APP.with(|cell| cell.set(app));
    application.run();
}
