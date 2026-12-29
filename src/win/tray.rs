//! The run that is there all day: the icon, its menu, the notifications, and
//! the links that are opened. It opens the window's run and never loads WinUI.

use std::cell::{OnceCell, RefCell};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::time::SystemTime;

use tokio::runtime::Handle;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::bar::Bar;
use super::mailbox::{self, Reader, Told};
use super::{Options, administrator, dialog, wide};
use crate::app::{Desktop, Question, Yes};
use crate::model::{Going, Look, Motion, Notice};
use crate::service;

type App = crate::app::App<Tray>;

pub struct Tray {
    options: Options,
    bar: Bar,
    window: RefCell<Option<Window>>,
}

/// The window's run.
struct Window {
    process: u32,
    /// Where it is told things, once it is up.
    mailbox: Option<HWND>,
}

thread_local! {
    /// The mailbox's thread's.
    static APP: OnceCell<Rc<App>> = const { OnceCell::new() };
}

fn app() -> Rc<App> {
    APP.with(|app| app.get().expect("the app is made before anything asks for it").clone())
}

/// Tells the app that is there, or is it from now on.
pub fn run(options: Options, calls: Handle) {
    // Before it is the app, so that nobody's link goes to a run that then ends.
    if options.login && !calls.block_on(service::stays_at_login(&options.start_socket, &options.socket)) {
        return;
    }
    let link = options.link.clone();
    // Of two starts at once the second finds the first.
    let one = unsafe { CreateMutexW(null(), 0, wide("thinkpol.starts").as_ptr()) };
    unsafe { WaitForSingleObject(one, 10_000) };
    if let Some(other) = mailbox::find(mailbox::TRAY) {
        if !options.login {
            let told = if link.is_some() { Told::Link } else { Told::Open };
            mailbox::tell(other, told, &link.unwrap_or_default());
        }
        return;
    }
    mailbox::open(mailbox::TRAY, Reader { told, message });
    unsafe { ReleaseMutex(one) };

    let (socket, start_socket) = (options.socket.clone(), options.start_socket.clone());
    let login = options.login;
    let tray = Tray { options, bar: Bar::new(), window: RefCell::default() };
    let app = Rc::new(App::new(tray, socket, start_socket, calls));
    let _ = APP.with(|cell| cell.set(app.clone()));
    match link {
        Some(link) => app.link_opened(link),
        None if login => app.stay(),
        None => app.open_window(),
    }
    drop(app);
    // SAFETY: a message is read where it was written.
    unsafe {
        let mut message = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

fn told(told: Told, text: String, from: usize) {
    let app = app();
    match told {
        Told::Open => app.reopen(),
        Told::Link => app.link_opened(text),
        Told::Up => {
            let from = from as HWND;
            if let Some(window) = app.desktop.window.borrow_mut().as_mut()
                && window.process == mailbox::process_of(from)
            {
                window.mailbox = Some(from);
            }
            app.desktop.hand_over();
        }
        Told::Goes => app.other_goes(mailbox::told_going(&text)),
        Told::Refused | Told::End => {}
    }
}

fn message(message: u32, w: WPARAM, l: LPARAM) -> bool {
    // The first ones come before there is an app.
    let Some(app) = APP.with(|app| app.get().cloned()) else { return false };
    app.desktop.bar.message(&app, message, w, l)
}

impl Desktop for Tray {
    fn post(then: impl FnOnce(&App) + Send + 'static) {
        mailbox::post(move || then(&app()));
    }

    fn show(&self, look: &Look, motion: Option<Motion>) {
        self.bar.show(look, motion);
    }

    fn open_window(&self, _: &Look) {
        if self.window.borrow().is_some() {
            // One on its way up asks for it itself.
            return self.hand_over();
        }
        match self.start_window() {
            Ok(process) => self.window.replace(Some(Window { process, mailbox: None })),
            Err(_) => return,
        };
    }

    fn close_window(&self) {
        if let Some(mailbox) = self.mailbox() {
            mailbox::tell(mailbox, Told::End, "");
        }
    }

    /// It is another run's, which has to be told.
    fn window_shows(&self) -> bool {
        false
    }

    fn confirm(&self, question: Question, yes: Yes<Tray>) {
        if self.bar.asking.replace(true) {
            return;
        }
        unsafe { SetForegroundWindow(mailbox::window()) };
        let said = dialog::ask(&question, None).is_some();
        self.bar.asking.set(false);
        if said {
            yes(&app());
        }
    }

    fn ask(&self) {
        std::thread::spawn(|| {
            let answer = administrator::allow();
            Tray::post(move |app| app.answered(answer));
        });
    }

    fn tell(&self, notice: Notice) {
        self.bar.tell(notice);
    }

    fn goes(&self, going: Option<&Going>) {
        mailbox::tell_going(self.mailbox(), going);
    }

    fn show_file(&self, path: &Path) {
        // The quotes are for the path alone, which Explorer reads in its own way.
        let _ = Command::new("explorer.exe").raw_arg(format!(r#"/select,"{}""#, path.display())).spawn();
    }

    fn kill_switch_told() -> Option<SystemTime> {
        super::kill_switch_told()
    }

    fn keep_kill_switch_told(told: SystemTime) {
        super::keep_kill_switch_told(told);
    }

    fn end(&self) {
        self.close_window();
        self.bar.remove();
        std::process::exit(0);
    }
}

impl Tray {
    fn mailbox(&self) -> Option<HWND> {
        self.window.borrow().as_ref().and_then(|w| w.mailbox)
    }

    /// Brings the window to the front, with the link or the refusal that is for it.
    fn hand_over(&self) {
        let Some(mailbox) = self.mailbox() else { return };
        let (link, refused) = app().model.borrow_mut().for_the_window();
        match (link, refused) {
            (Some(link), _) => mailbox::tell(mailbox, Told::Link, &link),
            (None, Some(refused)) => mailbox::tell(mailbox, Told::Refused, &refused),
            (None, None) => mailbox::tell(mailbox, Told::Open, ""),
        };
    }

    fn start_window(&self) -> std::io::Result<u32> {
        let mut command = Command::new(std::env::current_exe()?);
        command.arg("--socket").arg(&self.options.socket).arg("--start-socket").arg(&self.options.start_socket);
        let mut window = command.arg("--window").spawn()?;
        let process = window.id();
        unsafe { AllowSetForegroundWindow(process) };
        std::thread::spawn(move || {
            let _ = window.wait();
            Tray::post(|app| {
                app.desktop.window.take();
                app.window_closed();
            });
        });
        Ok(process)
    }
}
