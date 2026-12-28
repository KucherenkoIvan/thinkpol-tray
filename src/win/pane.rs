//! The window's run: its app is the same one, without the icon and the
//! notifications, which the tray's run has.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use std::time::SystemTime;

use tokio::runtime::Handle;
use windows_reactor::LocalSender;

use super::mailbox::{self, Reader, Told};
use super::window::{Message, Page};
use super::{Options, install};
use crate::app::{Desktop, Question, Yes};
use crate::model::{Ask, Going, Look, Motion, Notice};

pub type App = crate::app::App<Pane>;

pub struct Pane {
    /// To the window's one component, once it is there.
    page: RefCell<Option<LocalSender<Message>>>,
}

thread_local! {
    /// The window's thread's.
    static APP: OnceCell<Rc<App>> = const { OnceCell::new() };
}

pub fn app() -> Rc<App> {
    APP.with(|app| app.get().expect("the app is made before anything asks for it").clone())
}

pub fn run(options: Options, calls: Handle) {
    mailbox::open(mailbox::WINDOW, Reader { told, message: |_, _, _| false });
    let (socket, start_socket) = (options.socket.clone(), options.start_socket.clone());
    let pane = Pane { page: RefCell::default() };
    let _ = APP.with(|cell| cell.set(Rc::new(App::new(pane, socket, start_socket, calls))));
    if let Err(error) = windows_reactor::App::run_component::<Page>(()) {
        eprintln!("the window can’t be opened: {error}");
        std::process::exit(1);
    }
}

fn told(told: Told, text: String, _: usize) {
    match told {
        Told::Open => app().reopen(),
        Told::Link => app().link_opened(text),
        Told::Refused => app().refused(text),
        Told::Goes => app().other_goes(mailbox::told_going(&text)),
        Told::End => app().desktop.end(),
        Told::Up => {}
    }
}

impl Pane {
    /// The window is there: shows it what is known, and asks the tray for what is for it.
    pub fn opened(&self, page: LocalSender<Message>) {
        self.page.replace(Some(page));
        Pane::post(|app| app.open_window());
        if let Some(tray) = mailbox::find(mailbox::TRAY) {
            mailbox::tell(tray, Told::Up, "");
        }
    }

    fn page(&self, message: Message) {
        if let Some(page) = &*self.page.borrow() {
            // False once the window has closed, and this run is about to end.
            let _ = page.send(message);
        }
    }
}

impl Desktop for Pane {
    fn post(then: impl FnOnce(&App) + Send + 'static) {
        mailbox::post(move || then(&app()));
    }

    fn show(&self, _: &Look, motion: Option<Motion>) {
        self.page(Message::Show(motion));
    }

    fn open_window(&self, _: &Look) {
        self.page(Message::Front);
    }

    fn close_window(&self) {
        self.page(Message::Close);
    }

    fn window_is_open(&self) -> bool {
        true
    }

    fn confirm(&self, question: Question, yes: Yes<Pane>) {
        self.page(Message::Ask(Rc::new(question), yes));
    }

    fn ask(&self, ask: Ask) {
        std::thread::spawn(move || {
            let answer = install::ask(ask);
            Pane::post(move |app| app.answered(ask, answer));
        });
    }

    fn tell(&self, _: Notice) {}

    fn goes(&self, going: Option<&Going>) {
        mailbox::tell_going(mailbox::find(mailbox::TRAY), going);
    }

    fn kill_switch_told() -> Option<SystemTime> {
        super::kill_switch_told()
    }

    fn keep_kill_switch_told(_: SystemTime) {}

    fn end(&self) {
        self.close_window();
    }
}
