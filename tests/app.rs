//! What a click comes to, against the stand-in, on a desktop that only notes what it is told.

mod standin;

use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, mpsc};
use std::time::{Duration, SystemTime};
use thinkpol_tray::{app, menu, model, service};

use app::{Desktop, Question, Yes};
use menu::Command;
use model::{Answer, Bundled, Going, Look, Motion, Notice, Offer, Page};
use standin::StandIn;
use standin::scenes::{id, scene};

type App = app::App<Noted>;
type Work = Box<dyn FnOnce(&App) + Send>;

#[derive(Default)]
struct Noted {
    looks: RefCell<Vec<Look>>,
    asked: RefCell<Vec<(String, Yes<Noted>)>>,
    told: RefCell<Vec<Notice>>,
    goes: RefCell<Vec<Option<Going>>>,
    open: OnceCell<()>,
    file: OnceCell<PathBuf>,
    at_login: Cell<Option<bool>>,
    ended: Cell<bool>,
    installs: RefCell<Vec<Offer>>,
}

/// One test's at a time, since there is one queue.
static ONE: Mutex<()> = Mutex::new(());
static WORK: Mutex<Option<mpsc::Sender<Work>>> = Mutex::new(None);

impl Desktop for Noted {
    fn post(then: impl FnOnce(&App) + Send + 'static) {
        if let Some(work) = &*WORK.lock().unwrap() {
            let _ = work.send(Box::new(then));
        }
    }
    fn show(&self, look: &Look, _: Option<Motion>) {
        self.looks.borrow_mut().push(look.clone());
    }
    fn open_window(&self, _: &Look) {
        let _ = self.open.set(());
    }
    fn close_window(&self) {}
    fn window_shows(&self) -> bool {
        self.open.get().is_some()
    }
    fn confirm(&self, question: Question, yes: Yes<Noted>) {
        self.asked.borrow_mut().push((question.title + " " + &question.says, yes));
    }
    fn ask(&self) {}
    fn bundled(&self) -> Option<Bundled> {
        Some(Bundled { version: "v0.5.0".into(), in_applications: true })
    }
    fn install(&self, offer: Offer) {
        self.installs.borrow_mut().push(offer);
    }
    fn tell(&self, notice: Notice) {
        self.told.borrow_mut().push(notice);
    }
    fn goes(&self, going: Option<&Going>) {
        self.goes.borrow_mut().push(going.cloned());
    }
    fn save_report(socket: &Path, shows: &str) -> std::io::Result<PathBuf> {
        assert!(shows.starts_with("In no space"), "{shows}");
        Ok(socket.with_file_name("report.txt"))
    }
    fn show_file(&self, path: &Path) {
        let _ = self.file.set(path.into());
    }
    fn kill_switch_told() -> Option<SystemTime> {
        Some(SystemTime::now())
    }
    fn keep_kill_switch_told(_: SystemTime) {}
    fn open_at_login(&self, on: bool) {
        self.at_login.set(Some(on));
    }
    fn end(&self) {
        self.ended.set(true);
    }
}

struct Running {
    app: App,
    service: StandIn,
    work: mpsc::Receiver<Work>,
    folder: PathBuf,
    _runtime: tokio::runtime::Runtime,
    _one: MutexGuard<'static, ()>,
}

impl Running {
    /// The app with its window open.
    fn new(name: &str) -> Running {
        let running = Running::closed(name);
        running.app.open_window();
        running
    }

    /// The app before it does anything, and a service that comes back when a call has ended it.
    fn closed(name: &str) -> Running {
        let one = ONE.lock().unwrap_or_else(|failed| failed.into_inner());
        let folder = std::env::temp_dir().join(format!("tray-app-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let socket = if cfg!(windows) { r"\\.\pipe\tray-app".into() } else { folder.join("api.sock") };
        let service = StandIn::new(scene(name).unwrap());
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let (serves, at) = (service.clone(), socket.clone());
        runtime.spawn(async move {
            loop {
                serves.serve(&at).await.unwrap();
                serves.change(|s| s.ended = false);
            }
        });
        let (send, work) = mpsc::channel();
        WORK.lock().unwrap().replace(send);
        let app = App::new(Noted::default(), socket, folder.join("start.sock"), runtime.handle().clone());
        Running { app, service, work, folder, _runtime: runtime, _one: one }
    }

    fn next(&self) -> Work {
        self.work.recv_timeout(Duration::from_secs(20)).expect("it gets there")
    }

    /// Does what is posted until the look is as wanted.
    fn until(&self, wanted: impl Fn(&Look) -> bool) -> Look {
        while !self.app.with_look(&wanted) {
            self.next()(&self.app);
        }
        self.app.with_look(Look::clone)
    }

    fn says_yes(&self) {
        let (_, yes) = self.app.desktop.asked.borrow_mut().pop().expect("a question was asked");
        yes(&self.app);
    }

    fn last_question(&self) -> String {
        self.app.desktop.asked.borrow().last().map(|(says, _)| says.clone()).unwrap_or_default()
    }

    fn names(look: &Look) -> Vec<&str> {
        look.spaces.iter().map(|s| s.name.as_str()).collect()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn a_member_goes_between_their_spaces_and_joins_a_third() {
    let running = Running::new("two spaces");
    let app = &running.app;
    let at = |name: &'static str| move |look: &Look| matches!(&look.page, Page::Space(c) if c.space == name);
    running.until(at("home"));

    // One refresh at a time, and none of the form's; one that fails says nothing.
    let refreshing = |look: &Look| matches!(&look.page, Page::Space(c) if c.refreshing);
    let refreshes = || running.service.change(|s| s.calls.iter().filter(|call| *call == "Refresh").count());
    app.refresh();
    app.refresh();
    assert!(app.with_look(refreshing));
    running.until(|look| !refreshing(look));
    assert_eq!(refreshes(), 1);
    running.service.change(|s| s.refuse = Some("unimplemented".into()));
    app.refresh();
    running.until(|look| !refreshing(look));
    assert_eq!(refreshes(), 2);
    running.service.change(|s| s.refuse = None);
    app.link_opened("thinkpol://join/x".into());
    app.refresh();
    assert!(!app.with_look(refreshing));

    app.command(Command::Activate(id("0b")));
    running.until(at("office"));
    app.command(Command::Activate(id("0a")));
    running.until(at("home"));

    // A link, and nothing before Join.
    app.link_opened("thinkpol://join/x".into());
    assert_eq!(app.with_look(Look::in_window).page, Page::Join { has_link: true });
    app.join(service::api::JoinRequest::default());
    running.until(|look| look.says == "417 702" && look.spaces.len() == 2);
    app.command(Command::Activate(id("0b")));
    running.until(at("office"));
    app.link_opened("thinkpol://join/x".into());
    app.join(service::api::JoinRequest::default());
    running.until(|look| look.says == "417 702" && look.spaces.len() == 2);
    running.service.change(|s| s.joining(service::api::JoinState::Joined));
    let look = running.until(at("friends"));
    assert_eq!(Running::names(&look), ["friends", "home", "office"]);
    assert_eq!(app.desktop.told.take(), [Notice::Approved]);

    // None of it looked like a failure.
    for look in app.desktop.looks.take() {
        assert!(look.failure.is_none() && look.tint == model::Tint::Plain, "{look:?}");
        assert_ne!(look.says, "Not running");
    }

    // A refusal: it stays, and the other run of the app is told so.
    app.desktop.goes.take();
    running.service.change(|s| s.refuse = Some("files_elsewhere".into()));
    app.command(Command::Activate(id("0b")));
    let look = running.until(|look| look.failure.is_some());
    assert_eq!((look.title.as_str(), look.failure.as_deref()), ("friends", Some("Started with other files")));
    assert_eq!(app.desktop.goes.take(), [Some(Going::To(id("0b"))), None]);

    // A second press of Join is none.
    app.link_opened("thinkpol://join/x".into());
    app.join(service::api::JoinRequest::default());
    app.join(service::api::JoinRequest::default());
    running.until(|look| look.failure.is_some());
    app.window_closed();
    let joins = running.service.change(|s| s.calls.iter().filter(|call| call.starts_with("Join ")).count());
    assert_eq!(joins, 3);
    running.service.change(|s| s.refuse = None);

    // Another space than the active is left, and only that one.
    app.command(Command::Leave(id("0b")));
    assert!(running.last_question().starts_with("Leave office?") && !running.last_question().contains("kill switch"));
    running.says_yes();
    running.until(|look| Running::names(look) == ["friends", "home"]);

    // While this question is open the space becomes the active one, so that leaving it takes
    // the kill switch too: that is asked first.
    app.command(Command::Leave(id("0a")));
    app.command(Command::Activate(id("0a")));
    running.until(at("home"));
    let calls = running.service.change(|s| s.calls.len());
    running.says_yes();
    assert!(running.last_question().starts_with("Leave home?") && running.last_question().contains("kill switch"));
    assert_eq!(running.service.change(|s| s.calls.len()), calls);
    running.says_yes();
    let look = running.until(|look| look.title == "In no space");
    assert_eq!(Running::names(&look), ["friends"]);

    app.command(Command::Report);
    running.until(|_| app.desktop.file.get().is_some());
    assert!(app.desktop.file.get().unwrap().ends_with("report.txt"));
}

#[test]
fn a_link_to_a_space_the_machine_is_in_joins_it_anew() {
    let running = Running::new("two spaces");
    let app = &running.app;
    let joins = || {
        running.service.change(|s| s.calls.iter().filter(|call| call.starts_with("Join ")).cloned().collect::<Vec<_>>())
    };
    let ends = |look: &Look| matches!(look.page, Page::Join { .. }) || matches!(look.page, Page::Space(_));
    running.until(ends);
    let asked = |name: &str| {
        while app.desktop.asked.borrow().is_empty() {
            running.next()(app);
        }
        assert!(running.last_question().starts_with(&format!("Leave {name}?")), "{}", running.last_question());
    };
    let form = || service::api::JoinRequest { name: "desk".into(), lan: true, ..Default::default() };

    // Without a yes nothing happens, and the form stays with its link.
    let link = format!("thinkpol://join/{}", id("0b"));
    app.link_opened(link.clone());
    app.join(form());
    asked("office");
    assert_eq!(app.with_look(Look::in_window).page, Page::Join { has_link: true });
    assert!(app.with_look(|look| look.failure.is_none()));
    assert_eq!(running.service.change(|s| s.calls.iter().filter(|call| call.starts_with("Leave")).count()), 0);

    // Another space than the active one: the service stays.
    running.says_yes();
    running.until(|look| look.says == "417 702" && look.spaces.len() == 1);
    let said = |link: &str| format!("{link} desk true false false, connects at start: Some(true)");
    assert_eq!(joins(), [format!("Join {}", said(&link))]);

    // The active one, whose service ends first.
    app.command(Command::Activate(id("0a")));
    running.until(|look| matches!(&look.page, Page::Space(c) if c.space == "home"));
    let link = format!("thinkpol://join/{}", id("0a"));
    app.link_opened(link.clone());
    app.join(form());
    asked("home");
    running.says_yes();
    let look = running.until(|look| look.says == "417 702");
    assert!(look.failure.is_none() && look.spaces.is_empty(), "{look:?}");
    assert_eq!(joins().last(), Some(&format!("Join {}", said(&link))));
}

#[test]
fn an_older_service_is_updated_once_and_only_by_a_click() {
    let running = Running::new("connected");
    let app = &running.app;
    let update = Command::Install(Offer::Update);
    app.command(update.clone());
    running.until(|look| look.offer == Some(Offer::Update));
    // From a menu that stayed open.
    app.command(Command::Install(Offer::Install));
    assert!(app.desktop.installs.borrow().is_empty());

    app.command(update.clone());
    app.command(update.clone());
    assert_eq!(app.desktop.installs.take(), [Offer::Update]);
    app.answered(Answer::Cancelled);
    running.until(|look| look.offer == Some(Offer::Update) && look.failure.is_none());

    app.command(update.clone());
    running.service.change(|s| s.status.agent_version = "v0.5.0".into());
    app.answered(Answer::Allowed);
    let look = running.until(|look| matches!(look.page, Page::Space(_)));
    assert!(look.offer.is_none() && look.failure.is_none());
    app.command(update);
    assert_eq!(app.desktop.installs.take(), [Offer::Update]);
}

#[test]
fn opened_at_a_login_it_stays_without_a_window_or_ends_unseen() {
    let on = Running::closed("connected");
    on.app.stay_or_end();
    on.until(|look| matches!(look.page, Page::Space(_)));
    assert!(!on.app.desktop.window_shows() && !on.app.desktop.ended.get());
    assert_eq!(on.app.desktop.at_login.get(), Some(true));
    // Turned off now, it is only for the next login.
    on.app.act(service::Action::ConnectOnBoot(false));
    while on.app.desktop.at_login.get() != Some(false) {
        on.next()(&on.app);
    }
    assert!(!on.app.desktop.ended.get());
    drop(on);

    let off = Running::closed("connected");
    off.service.change(|s| s.status.connect_on_boot = false);
    off.app.stay_or_end();
    off.next()(&off.app);
    assert!(off.app.desktop.ended.get() && off.app.desktop.looks.borrow().is_empty());
    assert_eq!(off.app.desktop.at_login.get(), Some(false), "it opens at the next login too");

    // Somebody opens a link before it has ended.
    off.app.desktop.ended.set(false);
    off.app.stay_or_end();
    let answer = off.next();
    off.app.link_opened("thinkpol://join/x".into());
    answer(&off.app);
    assert!(off.app.desktop.window_shows() && !off.app.desktop.ended.get());
    off.until(|look| look.in_window().page == Page::Join { has_link: true });
}
