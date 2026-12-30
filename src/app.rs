//! The app behind its icon and window: what a click does, and what comes of
//! the service's answers. All of it runs on the window's thread, but for the
//! calls to the service, which end back on it.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use tokio::runtime::Handle;
use tokio::task::AbortHandle;

use crate::menu::Command;
use crate::model::{Answer, Bundled, Going, Look, Model, Motion, Notice, Offer, Page, motion};
use crate::report;
use crate::service::{self, Action, Failure, api};

/// Between two statuses while the window is open, and while it is closed.
const OPEN_INTERVAL: Duration = Duration::from_secs(1);
const CLOSED_INTERVAL: Duration = Duration::from_secs(3);

/// What the app needs of the system it runs on.
pub trait Desktop: Sized + 'static {
    /// Runs it on the window's thread, once what runs there now is over.
    fn post(then: impl FnOnce(&App<Self>) + Send + 'static);
    /// Shows it in the icon, and in the window if that is open.
    fn show(&self, look: &Look, motion: Option<Motion>);
    /// Opens the window unless it is open, and brings it to the front.
    fn open_window(&self, look: &Look);
    fn close_window(&self);
    /// Whether the window is open and shows what is refused here.
    fn window_shows(&self) -> bool;
    /// Asks the member, and goes on if they say yes; not while another question is open.
    fn confirm(&self, question: Question, yes: Yes<Self>);
    /// Has the system ask an administrator to allow this user; the answer goes to [App::answered].
    fn ask(&self);
    /// The service that the app brings, where no package or setup installs it.
    fn bundled(&self) -> Option<Bundled> {
        None
    }
    /// The same for an administrator to install that one.
    fn install(&self, _: Offer) {}
    fn tell(&self, notice: Notice);
    /// Where the machine goes, or None that it stays, for a window that is another run of
    /// the app, or for that run's icon.
    fn goes(&self, _: Option<&Going>) {}
    /// Has the system open the app at a login, or not, where no install does.
    fn open_at_login(&self, _: bool) {}
    /// Where the report is that it writes.
    fn save_report(socket: &Path, shows: &str) -> std::io::Result<PathBuf> {
        report::save(socket, shows)
    }
    /// Shows the file in its folder.
    fn show_file(&self, _: &Path) {}
    fn kill_switch_told() -> Option<SystemTime>;
    fn keep_kill_switch_told(told: SystemTime);
    fn end(&self);
}

/// What follows a yes.
pub type Yes<D> = Rc<dyn Fn(&App<D>)>;

pub struct Question {
    pub title: String,
    pub says: String,
    pub yes: &'static str,
    /// There is no way back from this one: Return is Cancel's.
    pub careful: bool,
}

pub fn quitting(says: String) -> Question {
    Question { title: "Quit thinkpol?".into(), says, yes: "Quit", careful: false }
}

pub fn leaving((title, says): (String, String)) -> Question {
    Question { title, says, yes: "Leave", careful: true }
}

pub struct App<D> {
    pub desktop: D,
    socket: PathBuf,
    start_socket: PathBuf,
    calls: Handle,
    pub model: RefCell<Model>,
    /// What the icon and the window show.
    look: RefCell<Option<Look>>,
    watching: RefCell<Option<AbortHandle>>,
    /// Joins again the space that is being left for it.
    rejoining: RefCell<Option<api::JoinRequest>>,
}

impl<D: Desktop> App<D> {
    pub fn new(desktop: D, socket: PathBuf, start_socket: PathBuf, calls: Handle) -> App<D> {
        let mut model = Model::new(D::kill_switch_told());
        model.bundled = desktop.bundled();
        App {
            desktop,
            socket,
            start_socket,
            calls,
            model: RefCell::new(model),
            look: RefCell::default(),
            watching: RefCell::default(),
            rejoining: RefCell::default(),
        }
    }

    /// Opens the window, and starts a service that is down.
    pub fn reopen(&self) {
        self.model.borrow_mut().opened();
        self.open_window();
    }

    /// The system opened it at a login: it stays without a window.
    pub fn stay(&self) {
        self.watch(CLOSED_INTERVAL);
        self.render(None);
    }

    /// The system opened it at a login: it stays or ends, unless somebody opens it meanwhile.
    pub fn stay_or_end(&self) {
        let (socket, start_socket) = (self.socket.clone(), self.start_socket.clone());
        self.call(async move { service::stays_at_login(&start_socket, &socket).await }, |app, stays| {
            if app.watching.borrow().is_some() {
                return;
            }
            if stays {
                return app.stay();
            }
            app.desktop.open_at_login(false);
            app.desktop.end();
        });
    }

    pub fn link_opened(&self, link: String) {
        self.model.borrow_mut().link_opened(link);
        self.reopen();
    }

    /// Another run of the app was refused something, and this one has the window.
    pub fn refused(&self, says: String) {
        self.model.borrow_mut().refused(says);
        self.open_window();
    }

    pub fn command(&self, command: Command) {
        match command {
            Command::Act(action) => self.act(action),
            Command::Window => self.reopen(),
            Command::Allow => self.ask(),
            Command::Install(offer) => self.install(offer),
            Command::StopJoin => self.stop_join(),
            Command::Activate(id) => self.activate(id),
            Command::Leave(id) => self.leave(id, None),
            Command::Report => self.report(),
            Command::Quit => self.quit(),
        }
    }

    /// Does the call off the window's thread, and hands its end back to it.
    fn call<T: Send + 'static>(
        &self,
        call: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&App<D>, T) + Send + 'static,
    ) {
        self.calls.spawn(async move {
            let result = call.await;
            D::post(move |app| then(app, result));
        });
    }

    pub fn act(&self, action: Action) {
        let id = self.model.borrow_mut().begin(action.clone());
        self.render(None);
        let socket = self.socket.clone();
        self.call(async move { service::act(&socket, action).await }, move |app, result| {
            let refused = result.is_err();
            if !app.model.borrow_mut().done(id, result, SystemTime::now()) {
                return;
            }
            app.changed();
            if refused {
                app.show_refusal();
            }
        });
    }

    /// Asks how every link is now. The status goes on saying what is wrong, so a failure of
    /// this says nothing.
    pub fn refresh(&self) {
        if !self.model.borrow_mut().refresh() {
            return;
        }
        self.render(None);
        let socket = self.socket.clone();
        self.call(async move { service::refresh(&socket).await }, |app, result| {
            app.model.borrow_mut().refreshed();
            match result {
                Ok(status) => app.heard(Ok(status)),
                Err(_) => app.render(None),
            }
        });
    }

    /// A refusal is read in the window, wherever the click was, and beside
    /// what the service made of the click all the same.
    fn show_refusal(&self) {
        if self.desktop.window_shows() {
            self.watch(OPEN_INTERVAL);
        } else {
            self.open_window();
        }
    }

    fn failed(&self, failure: &Failure) {
        self.model.borrow_mut().failed(failure);
        self.render(None);
        self.show_refusal();
    }

    pub fn join(&self, form: api::JoinRequest) {
        // Pressed again before the form went.
        if self.model.borrow().is_away() {
            return;
        }
        let request = self.model.borrow().join_request(form);
        let socket = self.socket.clone();
        let goes = self.go(Going::Joining);
        let again = request.clone();
        self.call(async move { service::join(&socket, request).await }, move |app, result| {
            let went = goes && app.went(result.as_ref().err());
            match result {
                Ok(progress) => {
                    app.model.borrow_mut().joining(progress);
                    app.changed();
                }
                Err(_) if went => app.render(None),
                Err(failure) => {
                    let is_in = app.model.borrow().is_in(&failure);
                    match is_in {
                        Some(id) => app.leave(id, Some(again)),
                        None => app.failed(&failure),
                    }
                }
            }
        });
    }

    /// Once the machine is out, and the service back.
    fn rejoin(&self) {
        if !self.model.borrow().is_away()
            && let Some(request) = self.rejoining.take()
        {
            self.join(request);
        }
    }

    fn activate(&self, id: String) {
        if !self.go(Going::To(id.clone())) {
            return;
        }
        let socket = self.socket.clone();
        self.call(async move { service::activate(&socket, id).await }, |app, result| match result {
            Err(failure) if !app.went(Some(&failure)) => app.failed(&failure),
            Err(_) => {}
            Ok(()) => drop(app.went(None)),
        });
    }

    /// False if the machine doesn't go, for all the app knows.
    fn go(&self, going: Going) -> bool {
        let goes = self.model.borrow_mut().go(going.clone(), None);
        if goes {
            self.desktop.goes(Some(&going));
            self.render(None);
        }
        goes
    }

    /// The end of the call for it. The service may be gone before its answer is here.
    fn went(&self, failure: Option<&Failure>) -> bool {
        let went = matches!(failure, None | Some(Failure::Stopped));
        if went {
            self.model.borrow_mut().went(SystemTime::now());
        } else {
            self.model.borrow_mut().stays();
            self.desktop.goes(None);
        }
        went
    }

    /// Another run of the app has the machine go there, or not after all.
    pub fn other_goes(&self, going: Option<Going>) {
        // It knows better than a wait of this run's.
        self.model.borrow_mut().stays();
        if let Some(going) = going {
            self.model.borrow_mut().go(going, Some(SystemTime::now()));
        }
        self.render(None);
    }

    fn ask(&self) {
        // A menu that stayed open may still offer it.
        if self.model.borrow().asking || self.with_look(|look| look.page != Page::NotAllowed) {
            return;
        }
        self.model.borrow_mut().asking = true;
        self.render(None);
        self.desktop.ask();
    }

    fn install(&self, offer: Offer) {
        // As in ask. Being installed, it is offered no more.
        if self.with_look(|look| look.offer != Some(offer)) {
            return;
        }
        self.model.borrow_mut().installing = Some(offer);
        self.render(None);
        self.desktop.install(offer);
    }

    pub fn answered(&self, answer: Answer) {
        let cancelled = answer == Answer::Cancelled;
        self.model.borrow_mut().asked(answer);
        if cancelled {
            return self.render(None);
        }
        // Asks the service again at once.
        self.reopen();
    }

    fn report(&self) {
        let (socket, shows) = (self.socket.clone(), self.with_look(Look::for_a_report));
        let saving = self.calls.spawn_blocking(move || D::save_report(&socket, &shows));
        self.call(async { saving.await.map_err(std::io::Error::other).flatten() }, |app, saved| match saved {
            Ok(path) => app.desktop.show_file(&path),
            Err(error) => app.refused(format!("Couldn’t save the report: {error}")),
        });
    }

    fn stop_join(&self) {
        let socket = self.socket.clone();
        self.call(async move { service::stop_join(&socket).await }, |app, result| match result {
            Ok(()) => {
                app.desktop.close_window();
                app.model.borrow_mut().join_dropped();
                app.render(None);
            }
            Err(failure) => app.failed(&failure),
        });
    }

    fn quit(&self) {
        let question = self.model.borrow().quit_question();
        match question {
            Some(says) => self.desktop.confirm(quitting(says), Rc::new(App::quit_now)),
            None => self.quit_now(),
        }
    }

    fn quit_now(&self) {
        if !self.model.borrow().can_quit_service() {
            return self.desktop.end();
        }
        let socket = self.socket.clone();
        // The service that is gone then comes back.
        let away = self.model.borrow().is_away();
        self.call(async move { service::quit(&socket).await }, move |app, result| match result {
            Err(failure @ Failure::Stopped) if away => app.end_failed("quit", &failure),
            Ok(()) | Err(Failure::Stopped) => app.desktop.end(),
            Err(failure) => app.end_failed("quit", &failure),
        });
    }

    fn end_failed(&self, what: &str, failure: &Failure) {
        self.model.borrow_mut().end_failed(what, failure);
        self.render(None);
        self.show_refusal();
    }

    fn leave(&self, id: String, rejoin: Option<api::JoinRequest>) {
        let rejoins = rejoin.is_some();
        let Some(question) = self.model.borrow().leave_question(&id, rejoins) else { return };
        let asked = question.clone();
        let yes = move |app: &App<D>| {
            let still = app.model.borrow().leave_question(&id, rejoins).as_ref() == Some(&asked);
            // Asked again if it has come to take more, or less, than the question said.
            let next = if still { App::leave_now } else { App::leave };
            next(app, id.clone(), rejoin.clone());
        };
        self.desktop.confirm(leaving(question), Rc::new(yes));
    }

    fn leave_now(&self, id: String, rejoin: Option<api::JoinRequest>) {
        let socket = self.socket.clone();
        let rejoin = rejoin.map(|request| self.model.borrow().rejoin_request(request));
        let goes = self.go(Going::Out(id.clone()));
        self.call(async move { service::leave(&socket, id).await }, move |app, result| {
            let went = goes && app.went(result.as_ref().err());
            match result {
                Err(failure) if !went => app.end_failed("leave", &failure),
                _ => {
                    app.render(None);
                    app.rejoining.replace(rejoin);
                    app.rejoin();
                }
            }
        });
    }

    pub fn open_window(&self) {
        self.watch(OPEN_INTERVAL);
        self.with_look(|look| self.desktop.open_window(look));
        self.render(None);
    }

    /// The window has closed.
    pub fn window_closed(&self) {
        self.model.borrow_mut().window_closed();
        self.render(None);
        self.watch(CLOSED_INTERVAL);
    }

    /// Follows the service's status from now on, once every interval.
    fn watch(&self, interval: Duration) {
        let socket = self.socket.clone();
        let watching = self.calls.spawn(async move {
            let show = |answer| D::post(move |app| app.heard(answer));
            service::watch(&socket, interval, show).await;
        });
        if let Some(before) = self.watching.replace(Some(watching.abort_handle())) {
            before.abort();
        }
    }

    fn heard(&self, answer: Result<api::Status, Failure>) {
        let start = self.model.borrow_mut().heard(answer, SystemTime::now());
        self.changed();
        self.rejoin();
        if start {
            let (socket, start_socket) = (self.socket.clone(), self.start_socket.clone());
            self.call(async move { service::start(&start_socket, &socket).await }, |app, result| {
                app.model.borrow_mut().started(result);
                app.render(None);
            });
        }
    }

    fn changed(&self) {
        if let Some(status) = self.model.borrow().status() {
            self.desktop.open_at_login(status.connect_on_boot);
        }
        let (notices, follow) = {
            let mut model = self.model.borrow_mut();
            let told = model.kill_switch_told;
            let notices = model.notices(SystemTime::now());
            if let Some(told) = model.kill_switch_told.filter(|_| model.kill_switch_told != told) {
                D::keep_kill_switch_told(told);
            }
            (notices, model.follow_join())
        };
        self.render((!notices.is_empty()).then_some(Motion::Waves));
        notices.into_iter().for_each(|notice| self.desktop.tell(notice));
        if follow {
            let socket = self.socket.clone();
            let following = async move {
                service::watch_join(&socket, |progress| D::post(move |app| app.join_moved(progress))).await;
            };
            self.call(following, |app, ()| {
                app.model.borrow_mut().join_unfollowed();
                app.render(None);
            });
        }
    }

    fn join_moved(&self, progress: api::JoinProgress) {
        let notice = self.model.borrow_mut().join_moved(progress);
        self.render(None);
        if let Some(notice) = notice {
            self.desktop.tell(notice);
        }
    }

    /// Shows what changed, with the change's motion or else this one.
    fn render(&self, or: Option<Motion>) {
        let look = self.model.borrow().look();
        let was = self.look.borrow().clone();
        if was.as_ref() == Some(&look) && or.is_none() {
            return;
        }
        let motion = was.and_then(|was| motion((was.eye, was.tint), (look.eye, look.tint))).or(or);
        self.look.replace(Some(look.clone()));
        self.desktop.show(&look, motion);
    }

    pub fn with_look<T>(&self, then: impl FnOnce(&Look) -> T) -> T {
        let look = self.model.borrow().look();
        then(&look)
    }
}
