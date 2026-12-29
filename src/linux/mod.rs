//! The app on Linux, through GTK and libadwaita. Everything here runs on the main
//! thread, but for the calls to the service, which end back on it.

mod tray;
mod window;

use std::cell::{Cell, OnceCell, RefCell};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk::{gio, glib};
use tokio::runtime::Handle;

use crate::app::{Desktop, Question, Yes};
use crate::model::{Answer, Look, Motion, Notice, Page, clean};
use crate::service;
use tray::Tray;
use window::Window;

/// What the desktop has the app by: its file's name, its icon's, and its name on the bus.
const ID: &str = "org.thinkpol.app";
/// Its members may use the service.
const GROUP: &str = "thinkpol";
/// How a join link begins.
pub const LINKS: &str = "thinkpol:";
pub const LOGIN: &str = "--login";
/// Another run of the installed app, with the link that waits for its form or with [LOGIN].
const AGAIN: &str = r#"/usr/bin/thinkpol-tray ${THINKPOL_ARGUMENT:+"$THINKPOL_ARGUMENT"} &"#;
/// The window opens with what the service answers, but doesn't wait longer for it.
const OPENS_AFTER: Duration = Duration::from_millis(500);

pub struct Options {
    pub socket: PathBuf,
    pub start_socket: PathBuf,
    /// The system opened it, at a login.
    pub login: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            socket: "/run/thinkpol-api/api.sock".into(),
            start_socket: "/run/thinkpol-start.sock".into(),
            login: false,
        }
    }
}

pub type App = crate::app::App<Linux>;

pub struct Linux {
    application: adw::Application,
    tray: Rc<Tray>,
    window: RefCell<Option<Rc<Window>>>,
    /// A question is open.
    asking: Cell<bool>,
}

thread_local! {
    /// The main thread's.
    static APP: OnceCell<Rc<App>> = const { OnceCell::new() };
}

fn app() -> Rc<App> {
    APP.with(|app| app.get().expect("the app is made before anything asks for it").clone())
}

/// Is the app from now on, or hands its command line to the one that is there.
pub fn run(options: Options, calls: Handle) {
    if options.socket == Options::default().socket
        && installed()
        && !in_group(None)
        && in_group(Some(glib::user_name()))
    {
        let argument = std::env::args().find(|argument| argument.starts_with(LINKS) || argument == LOGIN);
        run_again(&mut through_group(), argument);
    }
    // Before it is the app, so that nobody's link goes to a run that then ends.
    if options.login && !calls.block_on(service::stays_at_login(&options.start_socket, &options.socket)) {
        return;
    }
    let application =
        adw::Application::builder().application_id(ID).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    application.connect_startup(move |application| {
        // It stays without a window.
        std::mem::forget(application.hold());
        let tray = Tray::new();
        let linux = Linux {
            application: application.clone(),
            tray: tray.clone(),
            window: RefCell::default(),
            asking: Cell::default(),
        };
        let app = App::new(linux, options.socket.clone(), options.start_socket.clone(), calls.clone());
        let _ = APP.with(|cell| cell.set(Rc::new(app)));
        window::set_up(application);
        if let Some(bus) = application.dbus_connection() {
            tray.offer(&bus);
        }
    });
    application.connect_command_line(|_, line| {
        let mut arguments = line.arguments().into_iter().filter_map(|argument| argument.into_string().ok());
        match arguments.find(|argument| argument.starts_with(LINKS) || argument == LOGIN) {
            Some(argument) if argument == LOGIN => {
                // The one that is there already needs nothing.
                if !line.is_remote() {
                    app().stay();
                }
                return glib::ExitCode::SUCCESS;
            }
            Some(link) => app().link_opened(link),
            None => app().reopen(),
        }
        // An update has put another app there.
        if std::env::current_exe().is_ok_and(|exe| exe.to_string_lossy().ends_with(" (deleted)") && installed()) {
            run_again(Command::new("/bin/sh").args(["-c", AGAIN]), app().model.borrow().link.clone());
        }
        glib::ExitCode::SUCCESS
    });
    application.run();
}

impl Desktop for Linux {
    fn post(then: impl FnOnce(&App) + Send + 'static) {
        glib::idle_add_once(move || then(&app()));
    }

    fn show(&self, look: &Look, motion: Option<Motion>) {
        self.tray.show(look);
        if let Some(window) = self.window() {
            window.show(look, motion);
            if look.page != Page::Nothing && !window.window.is_visible() {
                self.raise(&window);
            }
        }
    }

    fn open_window(&self, look: &Look) {
        let window = self.window().unwrap_or_else(|| {
            let window = Window::new(&self.application);
            self.window.replace(Some(window.clone()));
            window
        });
        window.show(look, None);
        if look.page != Page::Nothing || window.window.is_visible() {
            return self.raise(&window);
        }
        let window = Rc::downgrade(&window);
        glib::timeout_add_local_once(OPENS_AFTER, move || {
            window.upgrade().inspect(|window| window.window.present());
        });
    }

    fn close_window(&self) {
        if let Some(window) = self.window() {
            window.window.close();
        }
    }

    fn window_shows(&self) -> bool {
        self.window.borrow().is_some()
    }

    fn confirm(&self, question: Question, yes: Yes<Linux>) {
        if self.asking.replace(true) {
            return;
        }
        let dialog = adw::AlertDialog::new(Some(&clean(&question.title)), Some(&clean(&question.says)));
        dialog.add_responses(&[("cancel", "Cancel"), ("yes", question.yes)]);
        dialog.set_close_response("cancel");
        dialog.set_default_response(Some(if question.careful { "cancel" } else { "yes" }));
        let appearance = match question.careful {
            true => adw::ResponseAppearance::Destructive,
            false => adw::ResponseAppearance::Suggested,
        };
        dialog.set_response_appearance("yes", appearance);
        dialog.connect_response(None, move |_, response| {
            app().desktop.asking.set(false);
            if response == "yes" {
                yes(&app());
            }
        });
        let window = self.window();
        // Asked from the eye's menu, it may be behind others.
        window.iter().for_each(|window| self.raise(window));
        dialog.present(window.map(|window| window.window.clone()).as_ref());
    }

    fn ask(&self) {
        std::thread::spawn(move || {
            let answer = allow();
            Linux::post(move |app| {
                if answer == Answer::Allowed {
                    run_again(&mut through_group(), app.model.borrow().link.clone());
                }
                app.answered(if answer == Answer::Cancelled { answer } else { Answer::Failed(String::new()) });
            });
        });
    }

    fn tell(&self, notice: Notice) {
        self.application.send_notification(None, &gio::Notification::new(notice.text()));
    }

    fn show_file(&self, path: &Path) {
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(path)));
        launcher.open_containing_folder(None::<&gtk::Window>, gio::Cancellable::NONE, |_| {});
    }

    fn kill_switch_told() -> Option<SystemTime> {
        let told = std::fs::read_to_string(told_file()).ok()?.trim().parse().ok()?;
        UNIX_EPOCH.checked_add(Duration::from_secs(told))
    }

    fn keep_kill_switch_told(told: SystemTime) {
        let told = told.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let file = told_file();
        // Without it the member is told once more.
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, told.to_string());
    }

    fn end(&self) {
        self.application.quit();
    }
}

impl Linux {
    fn window(&self) -> Option<Rc<Window>> {
        self.window.borrow().clone()
    }

    fn raise(&self, window: &Window) {
        if let Some(token) = self.tray.token.take() {
            window.window.set_startup_id(&token);
        }
        window.window.present();
    }
}

/// This run's groups, or those that the user's next login has.
fn in_group(user: Option<std::ffi::OsString>) -> bool {
    let groups = Command::new("/usr/bin/id").arg("-nG").args(user).output();
    groups.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).split_whitespace().any(|name| name == GROUP))
}

/// A login that is older than the group's new member gets the group this way only.
/// It runs what it is given in the user's own shell, which may be none that `AGAIN` is for.
fn through_group() -> Command {
    let mut sg = Command::new("/usr/bin/sg");
    sg.args([GROUP, "-c", &format!("/bin/sh -c '{AGAIN}'")]);
    sg
}

/// Has the system ask for an administrator, unless the user is in the group already.
fn allow() -> Answer {
    let allowed = || in_group(Some(glib::user_name()));
    if allowed() {
        return Answer::Allowed;
    }
    let asked = Command::new("/usr/bin/pkexec").arg("/usr/lib/thinkpol/allow-user").stdin(Stdio::null()).status();
    match asked.ok().and_then(|status| status.code()) {
        Some(0) if allowed() => Answer::Allowed,
        Some(126) => Answer::Cancelled,
        _ => Answer::Failed(String::new()),
    }
}

/// Ends this run for another one, and returns only if it can't. The other is a process
/// of its own: GNOME's extension would take the eye of this one for the old.
fn run_again(through: &mut Command, argument: Option<String>) {
    let error = through.env("THINKPOL_ARGUMENT", argument.unwrap_or_default()).exec();
    eprintln!("running again: {error}");
}

fn installed() -> bool {
    Path::new("/usr/bin/thinkpol-tray").exists()
}

fn told_file() -> PathBuf {
    glib::user_data_dir().join("thinkpol").join("kill-switch-told")
}
