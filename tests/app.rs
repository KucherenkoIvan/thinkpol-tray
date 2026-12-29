//! What a click comes to, against the stand-in, on a desktop that only notes what it is told.

mod standin;

use std::cell::{OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, SystemTime};
use thinkpol_tray::{app, menu, model, service};

use app::{Desktop, Question, Yes};
use menu::Command;
use model::{Ask, Going, Look, Motion, Notice, Page};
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
}

/// The one test's, since there is one queue.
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
    fn ask(&self, _: Ask) {}
    fn tell(&self, notice: Notice) {
        self.told.borrow_mut().push(notice);
    }
    fn goes(&self, going: Option<&Going>) {
        self.goes.borrow_mut().push(going.cloned());
    }
    fn show_file(&self, path: &Path) {
        let _ = self.file.set(path.into());
    }
    fn kill_switch_told() -> Option<SystemTime> {
        Some(SystemTime::now())
    }
    fn keep_kill_switch_told(_: SystemTime) {}
    fn end(&self) {}
}

struct Running {
    app: App,
    service: StandIn,
    work: mpsc::Receiver<Work>,
    folder: PathBuf,
    _runtime: tokio::runtime::Runtime,
}

impl Running {
    /// The app with its window open, and a service that comes back when a call has ended it.
    fn new(name: &str) -> Running {
        let folder = std::env::temp_dir().join(format!("tray-app-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // SAFETY: no other thread is there yet. Reports go here, and not to the person's own desktop.
        unsafe { ["HOME", "USERPROFILE"].iter().for_each(|home| std::env::set_var(home, &folder)) };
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
        app.open_window();
        Running { app, service, work, folder, _runtime: runtime }
    }

    /// Does what is posted until the look is as wanted.
    fn until(&self, wanted: impl Fn(&Look) -> bool) -> Look {
        while !self.app.with_look(&wanted) {
            let work = self.work.recv_timeout(Duration::from_secs(20)).expect("it gets there");
            work(&self.app);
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

    // Whatever thinkpol is installed here, or none: a file is shown.
    app.command(Command::Report);
    running.until(|_| app.desktop.file.get().is_some());
    let file = app.desktop.file.get().unwrap();
    assert!(file.starts_with(&running.folder) && std::fs::read_to_string(file).unwrap().starts_with("thinkpol report"));
}
