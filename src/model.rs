//! What the app shows and says, from what the service answers. Nothing here
//! belongs to one system.

use std::time::{Duration, SystemTime};

use crate::service::api::{
    self, AddressRule, ConnectionState, HealthLevel, JoinFailure, JoinProgress, JoinRequest, JoinState, Mode, Neighbor,
    NeighborState, Status, TransportChoice,
};
use crate::service::{ACTION_TIMEOUT, Action, Failure};

/// A tunnel just up, or transports just picked, have this long until a missing
/// answer counts.
const FIRST_ANSWER: Duration = Duration::from_secs(10);
/// A kill switch on but not in place, which a retry may mend.
const NOT_IN_PLACE_FOR: Duration = Duration::from_secs(10);
/// From the service's end, for the machine to go to another space or to none, to its next
/// start.
const BETWEEN_STARTS: Duration = Duration::from_secs(20);
const NO_SERVER_FOR: Duration = Duration::from_secs(60);
/// The machine in a sentence, and as a title.
pub const THIS_MACHINE: &str = if cfg!(windows) {
    "This PC"
} else if cfg!(target_os = "macos") {
    "This Mac"
} else {
    "This computer"
};
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Eye {
    Open,
    Busy,
    Alarm,
    Wait,
    Shut,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tint {
    Plain,
    Red,
    Orange,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    Waves,
    Cross,
}

/// The motion of a change, None without one.
pub fn motion(was: (Eye, Tint), now: (Eye, Tint)) -> Option<Motion> {
    match (was.0, now.0) {
        _ if was == now => None,
        (Eye::Wait, Eye::Shut) => Some(Motion::Waves), // declined
        (before, Eye::Shut) if before != Eye::Shut => Some(Motion::Cross),
        (_, Eye::Busy | Eye::Wait) if was.0 != Eye::Wait => None,
        _ => Some(Motion::Waves),
    }
}

/// Strings of the service's in it are as they came: show them through [clean].
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub eye: Eye,
    pub tint: Tint,
    pub title: String,
    pub says: String,
    /// Why the last action was refused.
    pub failure: Option<String>,
    /// The problems.
    pub lines: Vec<String>,
    /// On without a space, as it stays over a restart until somebody turns it off.
    pub kill_switch: Option<bool>,
    /// The machine's, where there is another one than the active to go to.
    pub spaces: Vec<Space>,
    /// A link was opened in a space, which goes on until the member joins.
    pub link_waits: bool,
    /// What the app can do with the service that it brings.
    pub offer: Option<Offer>,
    pub page: Page,
}

impl Look {
    /// Without the join code, which is what it says while an admin decides.
    pub fn for_a_report(&self) -> String {
        let says = (!matches!(self.page, Page::Joining { .. })).then_some(&self.says);
        let all = [&self.title].into_iter().chain(says).chain(&self.failure).chain(&self.lines);
        all.map(|line| clean(line)).collect::<Vec<_>>().join("\n")
    }

    /// As the window has it: with the form for a link that waits.
    pub fn in_window(&self) -> Look {
        if !self.link_waits {
            return self.clone();
        }
        // The form takes the place of the page that has it.
        let on = matches!(&self.page, Page::Space(controls) if controls.kill_switch);
        let kill_switch = self.kill_switch.or(on.then_some(true));
        let page = Page::Join { has_link: true };
        Look { says: String::new(), lines: vec![], kill_switch, spaces: vec![], page, ..self.clone() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub id: String,
    /// No other one is called the same.
    pub name: String,
    /// Its mode, or what is wrong with it.
    pub says: &'static str,
    pub active: bool,
    pub unreadable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    /// Nothing to control: no service, or a server.
    Nothing,
    /// The user may not use the service, until an administrator allows it.
    NotAllowed,
    Space(Controls),
    /// The form; has_link when a link was opened.
    Join {
        has_link: bool,
    },
    Joining {
        join_code: String,
        until: Option<SystemTime>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Controls {
    /// As a sentence has it: its name, if it has one.
    pub space: String,
    pub space_id: String,
    /// The links are being asked how they are.
    pub refreshing: bool,
    /// Meant to be up, whether or not it is.
    pub on: bool,
    pub lan: bool,
    pub exits: Vec<String>,
    pub exit: String,
    pub split_tunnel: String,
    pub rules: Vec<AddressRule>,
    pub entry_nodes: Vec<EntryNode>,
    pub devices: Vec<Device>,
    pub kill_switch: bool,
    pub allow_local_network: bool,
    pub connect_on_boot: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EntryNode {
    pub node_id: String,
    pub name: String,
    pub transports: Vec<api::EntryNodeTransport>,
    /// Neither off nor with an order: the space's order.
    pub choice: TransportChoice,
    pub link: Link,
}

impl EntryNode {
    /// What the button says.
    pub fn choice_says(&self) -> String {
        match &self.choice {
            choice if choice.off => "Off".into(),
            choice if choice.order.is_empty() => "Automatic".into(),
            choice => choice.order.join(", "),
        }
    }

    /// The choice after a click on a transport: in at the end, or out. None left is off.
    pub fn ticked(&self, transport: &str) -> TransportChoice {
        let mut order = self.choice.order.clone();
        match order.iter().position(|t| t == transport) {
            Some(i) => drop(order.remove(i)),
            None => order.push(transport.into()),
        }
        TransportChoice { off: order.is_empty(), order }
    }
}

/// Another device with an open link to this one.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    /// As in [Link::Up].
    pub link: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// There is none to speak of: not connected, or turned off.
    Off,
    Up(String),
    /// Nobody knows yet: it is being dialed, or was never used.
    Untold(&'static str),
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Notice {
    KillSwitchOff,
    NoServer,
    Approved,
    Declined,
    LinkUsed,
    LinkEnded,
}

impl Notice {
    pub fn text(self) -> &'static str {
        match self {
            Notice::KillSwitchOff => "Kill switch off",
            Notice::NoServer => "No answer from the space",
            Notice::Approved => "Approved",
            Notice::Declined => "Declined",
            Notice::LinkUsed => "Another machine used the join link",
            Notice::LinkEnded => "The join link has ended",
        }
    }
}

/// The service that the app has in itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Bundled {
    pub version: String,
    /// The app is where it stays, and may install it.
    pub in_applications: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Offer {
    Install,
    /// In place of an older one that runs.
    Update,
}

impl Offer {
    pub fn label(self) -> &'static str {
        match self {
            Offer::Install => "Install",
            Offer::Update => "Update",
        }
    }
}

/// Whether one version of the service comes after another: v1.2.3, or v1.2.3-4-gabcdef for
/// the fourth commit after it. False where either says less than that.
pub fn is_newer(version: &str, than: &str) -> bool {
    let read = |version: &str| {
        let version = version.strip_prefix('v')?;
        let (release, rest) = version.split_once(['-', '+']).unwrap_or((version, ""));
        let release = release.split('.').map(|part| part.parse().ok()).collect::<Option<Vec<u32>>>()?;
        let commits = rest.split_once("-g").and_then(|(commits, _)| commits.parse::<u32>().ok());
        (release.len() == 3).then_some((release, commits.unwrap_or(0)))
    };
    matches!((read(version), read(than)), (Some(version), Some(than)) if version > than)
}

/// How an administrator answered the system's question.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Allowed,
    Cancelled,
    /// Why, or "" where that isn't known or was shown already.
    Failed(String),
}

/// What became of the `thinkpol.exe` that Windows was asked to run as an administrator:
/// its exit code, or why it didn't run.
pub fn answer(ran: std::io::Result<u32>) -> Answer {
    const ERROR_CANCELLED: i32 = 1223;
    match ran {
        Ok(0) => Answer::Allowed,
        // What it exits with after it said why in a window (`-window`).
        Ok(1 | 66..=78) => Answer::Failed(String::new()),
        Ok(code) => Answer::Failed(format!("thinkpol.exe ended with {code:#x}")),
        Err(error) if error.raw_os_error() == Some(ERROR_CANCELLED) => Answer::Cancelled,
        Err(error) => Answer::Failed(error.to_string()),
    }
}

/// Where the member has the machine go. The service ends for it and starts again there.
#[derive(Clone, Debug, PartialEq)]
pub enum Going {
    /// To the space of this id.
    To(String),
    /// Out of the active space, of this id.
    Out(String),
    /// Out of the active space, to join another.
    Joining,
}

struct Away {
    going: Going,
    /// Where it was, "" in no space; None if any status is of the next start.
    from: Option<String>,
    /// What the space it goes to is called.
    name: String,
    /// When the service took the call, or another run of the app made it; None until then.
    since: Option<SystemTime>,
    /// The service has ended.
    ended: bool,
}

impl Away {
    fn is_there(&self, status: &Status) -> bool {
        match &self.going {
            Going::To(id) => status.space_id == *id,
            _ => self.from.as_ref() != Some(&status.space_id),
        }
    }

    fn is_late(&self, now: SystemTime) -> bool {
        // Until it has ended the call may still be on, stopping the space.
        let allowed = if self.ended { BETWEEN_STARTS } else { ACTION_TIMEOUT };
        self.since.is_some_and(|since| lasted(since, now, allowed))
    }
}

enum Service {
    /// Not heard from since the app was opened, or on its way up.
    Looking,
    Answers(Box<Status>),
    Failed(Failure),
}

pub struct Model {
    service: Service,
    /// The app was opened, which starts a service that is down.
    opening: bool,
    starting: bool,
    /// What was clicked and isn't answered, and then without its number what
    /// was refused: the service may have kept it, which its next status says.
    pending: Vec<(Option<u32>, Action)>,
    last_id: u32,
    failure: Option<String>,
    /// An administrator is being asked to allow this user.
    pub asking: bool,
    /// None where a package or a setup brings it.
    pub bundled: Option<Bundled>,
    /// An administrator is being asked to install it, or it is being installed.
    pub installing: Option<Offer>,
    /// When transports were last picked.
    picked: Option<SystemTime>,

    /// A link that was opened and waits for the form.
    pub link: Option<String>,
    join: Option<JoinProgress>,
    join_watched: bool,
    away: Option<Away>,
    refreshing: bool,
    /// The active space of the last status.
    space_id: Option<String>,

    up_since: Option<SystemTime>,
    first_answer_due: bool,
    silent_since: Option<SystemTime>,
    silence_told: bool,
    exposed_since: Option<SystemTime>,
    kill_switch_seen_on: bool,
    /// When the member was last told the kill switch is off.
    pub kill_switch_told: Option<SystemTime>,
}

impl Model {
    pub fn new(kill_switch_told: Option<SystemTime>) -> Model {
        Model {
            service: Service::Looking,
            opening: true,
            starting: false,
            pending: vec![],
            last_id: 0,
            failure: None,
            asking: false,
            bundled: None,
            installing: None,
            picked: None,
            link: None,
            join: None,
            join_watched: false,
            away: None,
            refreshing: false,
            space_id: None,
            up_since: None,
            first_answer_due: false,
            silent_since: None,
            silence_told: false,
            exposed_since: None,
            kill_switch_seen_on: false,
            kill_switch_told,
        }
    }

    pub fn opened(&mut self) {
        self.opening = !matches!(self.service, Service::Answers(_)) && !self.starting;
    }

    /// Takes what the service's stream brings. True: start the service.
    pub fn heard(&mut self, answer: Result<Status, Failure>, now: SystemTime) -> bool {
        // A service that is down can't be told from one that refuses this user.
        let opening = self.opening;
        let refused = answer == Err(Failure::NotInGroup);
        self.opening &= refused;
        if !refused && matches!(self.service, Service::Failed(Failure::NotInGroup)) {
            self.failure = None;
        }
        self.pending.retain(|(id, _)| id.is_some());
        match answer {
            Ok(status) => {
                if let Some(away) = &self.away {
                    let is_there = away.is_there(&status);
                    if !is_there && !away.is_late(now) {
                        return false;
                    }
                    if !is_there && matches!(away.going, Going::To(_)) {
                        self.failure = Some(format!("Couldn’t switch to {}", away.name));
                    }
                    self.away = None;
                }
                let before = self.space_id.replace(status.space_id.clone());
                let moved = before.is_some_and(|before| before != status.space_id);
                if moved {
                    (self.silent_since, self.silence_told, self.exposed_since) = (None, false, None);
                    self.picked = None;
                }
                let was_up = !moved && self.status().is_none_or(|s| s.connection() == ConnectionState::Running);
                if status.connection() != ConnectionState::Running {
                    self.up_since = None;
                } else if !was_up {
                    self.up_since = Some(now);
                }
                self.first_answer_due =
                    [self.picked, self.up_since].iter().flatten().any(|since| !lasted(*since, now, FIRST_ANSWER));
                self.starting = false;
                if in_space(&status) {
                    self.join = None;
                }
                self.service = Service::Answers(Box::new(status));
            }
            Err(Failure::Stopped | Failure::NotAnswering | Failure::Refused(..)) if self.comes_back(now) => {}
            Err(Failure::Stopped) if opening => {
                (self.starting, self.service) = (true, Service::Looking);
                return true;
            }
            // Why it doesn't start says more than that it is down.
            Err(Failure::Stopped)
                if self.starting
                    || matches!(self.service, Service::Failed(Failure::NotInstalled | Failure::NotStarting(_))) => {}
            Err(failure) => (self.away, self.service) = (None, Service::Failed(failure)),
        }
        false
    }

    fn comes_back(&mut self, now: SystemTime) -> bool {
        let joined = |j: &JoinProgress| matches!(j.state(), JoinState::Approved | JoinState::Joined);
        if self.away.is_none() && self.join.as_ref().is_some_and(joined) {
            let away = Away { going: Going::Joining, from: None, name: String::new(), since: Some(now), ended: true };
            self.away = Some(away);
        }
        let Some(away) = &mut self.away else { return false };
        if !away.ended {
            (away.ended, away.since) = (true, Some(now));
        }
        let late = away.is_late(now);
        if late {
            (self.away, self.join) = (None, None);
        }
        !late
    }

    /// The machine is about to go there; false if it can't from where it is. `since` is for
    /// when another run of the app has it go.
    pub fn go(&mut self, going: Going, since: Option<SystemTime>) -> bool {
        let Some(status) = self.status().filter(|_| self.away.is_none()) else { return false };
        let to = match &going {
            Going::To(id) => spaces(status).into_iter().find(|s| s.id == *id && (!s.active || since.is_some())),
            _ => None,
        };
        let can = match &going {
            Going::To(_) => to.is_some(),
            Going::Out(id) => in_space(status) && status.space_id == *id,
            Going::Joining => in_space(status),
        };
        if can {
            let (from, name) = (Some(status.space_id.clone()), to.map(|s| s.name).unwrap_or_default());
            if matches!(going, Going::To(_)) {
                self.link = None;
            }
            self.away = Some(Away { going, from, name, since, ended: false });
            self.failure = None;
            // They were for the space that it leaves.
            self.pending.clear();
        }
        can
    }

    /// The service took the call, and ends.
    pub fn went(&mut self, now: SystemTime) {
        if let Some(away) = &mut self.away {
            (away.since, away.ended) = (Some(now), true);
            if away.going == Going::Joining {
                self.link = None;
            }
        }
    }

    /// On the way to another space or to none.
    pub fn is_away(&self) -> bool {
        self.away.is_some()
    }

    /// The service refused the call.
    pub fn stays(&mut self) {
        self.away = None;
    }

    /// The end of the start that heard asked for.
    pub fn started(&mut self, result: Result<(), Failure>) {
        self.starting = false;
        if let (Err(failure), Service::Looking) = (result, &self.service) {
            self.service = Service::Failed(failure);
        }
    }

    /// False where the window has no links to show, or while they are being asked.
    pub fn refresh(&mut self) -> bool {
        let asks = !self.refreshing && matches!(self.look().in_window().page, Page::Space(_));
        self.refreshing |= asks;
        asks
    }

    pub fn refreshed(&mut self) {
        self.refreshing = false;
    }

    pub fn begin(&mut self, action: Action) -> u32 {
        self.failure = None;
        self.last_id += 1;
        self.pending.push((Some(self.last_id), action));
        self.last_id
    }

    /// False when the machine has gone to another space since, and nobody waits for it.
    pub fn done(&mut self, id: u32, result: Result<Status, Failure>, now: SystemTime) -> bool {
        if self.pending.iter().all(|(pending, _)| *pending != Some(id)) {
            return false;
        }
        for (pending, action) in self.pending.iter_mut().filter(|(pending, _)| *pending == Some(id)) {
            *pending = None;
            if let (Action::Transports { choice, .. }, Ok(_)) = (action, &result)
                && !choice.off
            {
                self.picked = Some(now);
            }
        }
        match result {
            Ok(status) => drop(self.heard(Ok(status), now)),
            Err(failure) => self.failed(&failure),
        }
        true
    }

    pub fn failed(&mut self, failure: &Failure) {
        self.failure = Some(failure_text(failure));
    }

    /// A refusal that another run of the app had, in words already.
    pub fn refused(&mut self, says: String) {
        self.failure = Some(says);
    }

    /// The link and the refusal, for the window where that is another run of the app.
    pub fn for_the_window(&mut self) -> (Option<String>, Option<String>) {
        (self.link.take(), self.failure.take())
    }

    pub fn asked(&mut self, answer: Answer) {
        self.asking = false;
        self.failure = None;
        let what = match self.installing.take() {
            None => "allow this user",
            Some(Offer::Install) => "install",
            Some(Offer::Update) => "update",
        };
        match answer {
            Answer::Allowed => self.service = Service::Looking,
            Answer::Cancelled => {}
            Answer::Failed(why) if why.is_empty() => self.failure = Some(format!("Couldn’t {what}")),
            Answer::Failed(why) => self.failure = Some(shortened(&format!("Couldn’t {what}: {why}"))),
        }
    }

    /// Quitting or leaving didn't work, which begins the same.
    pub fn end_failed(&mut self, what: &str, failure: &Failure) {
        let code = if let Failure::Refused(code, _) = failure { Some(code.as_str()) } else { None };
        let why = match code {
            // As a problem this code says the opposite.
            Some("kill_switch_not_enforced") => "the kill switch is still on".into(),
            Some("host_not_restored") => "disconnected, but not all put back".into(),
            _ => failure_text(failure),
        };
        self.failure = Some(format!("Couldn’t {what}: {why}"));
    }

    /// What was only for the window goes with it.
    pub fn window_closed(&mut self) {
        (self.failure, self.link) = (None, None);
        if self.join.as_ref().is_some_and(|j| is_final(j.state()) && j.state() != JoinState::Joined) {
            self.join = None;
        }
    }

    pub fn link_opened(&mut self, link: String) {
        self.failure = None;
        self.link = Some(link);
    }

    /// The form's request with the opened link, which the form doesn't show.
    pub fn join_request(&self, form: JoinRequest) -> JoinRequest {
        JoinRequest { link: self.link.clone().unwrap_or(form.link), ..form }
    }

    /// The request with what the member chose for the machine, which leaving a space may forget.
    pub fn rejoin_request(&self, request: JoinRequest) -> JoinRequest {
        let Some(status) = self.status() else { return request };
        let chosen = |key: &str, on| status.sources.get(key).filter(|source| *source == "member").map(|_| on);
        JoinRequest {
            connect_on_boot: chosen("connect_on_boot", status.connect_on_boot),
            allow_local_network: chosen("allow_local_network", kill_switch(status).allow_local_network),
            ..request
        }
    }

    /// The service took the link.
    pub fn joining(&mut self, progress: JoinProgress) {
        (self.link, self.failure) = (None, None);
        self.join = Some(progress);
    }

    /// True once each time the joining should be followed.
    pub fn follow_join(&mut self) -> bool {
        let going = self.status().is_some_and(|s| has_problem(s, "joining"))
            || self.status().is_some_and(|s| !in_space(s)) && self.join.as_ref().is_some_and(|j| !is_final(j.state()));
        let follow = going && !self.join_watched;
        self.join_watched |= follow;
        follow
    }

    pub fn join_moved(&mut self, progress: JoinProgress) -> Option<Notice> {
        let was = self.join.as_ref().map(|j| j.state());
        let now = progress.state();
        self.join = Some(progress);
        match now {
            _ if was == Some(now) || was.is_some_and(is_final) => None,
            _ if self.away.is_some() => None,
            JoinState::Joined if was == Some(JoinState::Approved) => None,
            JoinState::Approved | JoinState::Joined => Some(Notice::Approved),
            JoinState::Used => Some(Notice::LinkUsed),
            JoinState::Declined => Some(Notice::Declined),
            JoinState::Ended => Some(Notice::LinkEnded),
            _ => None,
        }
    }

    /// The following of the joining ended. One that neither came to an end
    /// nor goes on was given up elsewhere.
    pub fn join_unfollowed(&mut self) {
        self.join_watched = false;
        let goes_on = self.status().is_none_or(|s| has_problem(s, "joining"));
        if !goes_on && self.join.as_ref().is_some_and(|j| !is_final(j.state())) {
            self.join = None;
        }
    }

    pub fn join_dropped(&mut self) {
        self.join = None;
    }

    /// What to tell the member as of the last answer.
    pub fn notices(&mut self, now: SystemTime) -> Vec<Notice> {
        let Service::Answers(status) = &self.service else { return vec![] };
        if self.away.is_some() {
            return vec![];
        }
        let mut notices = vec![];

        if exposed(status) {
            let since = *self.exposed_since.get_or_insert(now);
            let sure = !kill_switch(status).on || lasted(since, now, NOT_IN_PLACE_FOR);
            let due = self.kill_switch_told.is_none_or(|told| lasted(told, now, DAY));
            if sure && (self.kill_switch_seen_on || due) {
                notices.push(Notice::KillSwitchOff);
                self.kill_switch_seen_on = false;
                self.kill_switch_told = Some(now);
            }
        } else {
            self.exposed_since = None;
            self.kill_switch_seen_on = in_space(status) && !is_lan(status);
        }

        if status.connection() == ConnectionState::Running && no_server(status) {
            let since = *self.silent_since.get_or_insert(now);
            if !self.silence_told && lasted(since, now, NO_SERVER_FOR) {
                notices.push(Notice::NoServer);
                self.silence_told = true;
            }
        } else {
            (self.silent_since, self.silence_told) = (None, false);
        }
        notices
    }

    /// What quitting is asked with; None when it ends nothing worth asking for.
    pub fn quit_question(&self) -> Option<String> {
        let status = self.status()?;
        match (kill_switch(status).on, in_space(status)) {
            (true, true) if is_lan(status) => {
                Some(format!("{THIS_MACHINE} disconnects from the space, and the kill switch turns off."))
            }
            // It holds in no space too.
            (true, _) => {
                Some(format!("The kill switch turns off too, and {} uses the internet directly.", this_machine()))
            }
            (false, true) => Some(format!("{THIS_MACHINE} disconnects from the space.")),
            (false, false) => None,
        }
    }

    /// The space of a join link that was refused because the machine is in it.
    pub fn is_in(&self, refusal: &Failure) -> Option<String> {
        let Failure::Refused(code, details) = refusal else { return None };
        let id = details.get("space").filter(|_| code == "already_in_space")?;
        self.leave_question(id, false).map(|_| id.clone())
    }

    /// What leaving this space, maybe to join it anew, is asked with, and what it does; None if
    /// the machine isn't in it.
    pub fn leave_question(&self, id: &str, rejoins: bool) -> Option<(String, String)> {
        let status = self.status().filter(|_| self.away.is_none())?;
        let active = in_space(status) && status.space_id == id;
        let name = if active { space(status) } else { spaces(status).into_iter().find(|s| s.id == id)?.name };
        // In LAN too, where it isn't applied: the other spaces go without it from then on.
        let and = if active && kill_switch(status).on { ", and the kill switch goes off" } else { "" };
        let does = match rejoins {
            true => format!("{THIS_MACHINE} joins again as a new device{and}."),
            false => format!("{THIS_MACHINE} forgets its keys{and}. Coming back takes a new join link."),
        };
        Some((format!("Leave {name}?"), does))
    }

    /// Whether there is a service that Quit ends.
    pub fn can_quit_service(&self) -> bool {
        // One that doesn't answer is there, and Quit says so.
        self.status().is_some_and(|s| s.isolation.is_empty() && s.mode() != Mode::Unspecified)
            || matches!(self.service, Service::Failed(Failure::NotAnswering))
    }

    pub fn status(&self) -> Option<&Status> {
        match &self.service {
            Service::Answers(status) => Some(status),
            _ => None,
        }
    }

    pub fn look(&self) -> Look {
        let mut look = self.state();
        let Some(bundled) = &self.bundled else { return look };
        let offer = match &self.service {
            _ if self.installing.is_some() || self.away.is_some() => None,
            Service::Failed(Failure::NotInstalled) => Some(Offer::Install),
            Service::Answers(status) if is_newer(&bundled.version, &status.agent_version) => Some(Offer::Update),
            _ => None,
        };
        if bundled.in_applications {
            look.offer = offer;
        } else if offer.is_some() {
            look.lines.push("Quit, then move thinkpol to Applications".into());
        }
        look
    }

    fn state(&self) -> Look {
        let nothing = |eye, says: String| Look {
            eye,
            tint: Tint::Plain,
            title: "thinkpol".into(),
            says,
            failure: self.failure.clone(),
            lines: vec![],
            kill_switch: None,
            spaces: vec![],
            link_waits: false,
            offer: None,
            page: Page::Nothing,
        };
        if let Some(offer) = self.installing {
            return nothing(Eye::Busy, if offer == Offer::Install { "Installing…" } else { "Updating…" }.into());
        }
        if let Some(Away { going, name, ended, .. }) = &self.away {
            match going {
                Going::To(_) => {
                    let tint = if self.status().is_some_and(exposed) { Tint::Orange } else { Tint::Plain };
                    return Look { title: name.clone(), tint, ..nothing(Eye::Busy, "Switching…".into()) };
                }
                Going::Out(_) if *ended => return nothing(Eye::Busy, "Starting…".into()),
                Going::Joining if *ended => return self.outside(&Status::default()),
                _ => {}
            }
        }
        match &self.service {
            Service::Looking => nothing(Eye::Busy, "Starting…".into()),
            Service::Failed(Failure::NotInGroup) => {
                Look { page: Page::NotAllowed, ..nothing(Eye::Shut, failure_text(&Failure::NotInGroup)) }
            }
            Service::Failed(failure) => nothing(Eye::Shut, failure_text(failure)),
            Service::Answers(status) if !status.isolation.is_empty() => {
                let serves = status.connection() == ConnectionState::Serving && !is_down(status);
                nothing(if serves { Eye::Open } else { Eye::Shut }, "Server".into())
            }
            Service::Answers(status) if status.mode() == Mode::Unspecified => {
                nothing(Eye::Shut, "Unknown state".into())
            }
            Service::Answers(status) if !in_space(status) => self.outside(status),
            Service::Answers(status) => self.inside(status),
        }
    }

    fn outside(&self, status: &Status) -> Look {
        let state = match &self.join {
            Some(join) => join.state(),
            None if has_problem(status, "joining") || self.away.is_some() => JoinState::Connecting,
            None => JoinState::Unspecified,
        };
        let (eye, title, says) = match state {
            JoinState::Connecting => (Eye::Wait, "Reaching the space…", ""),
            JoinState::Waiting => (Eye::Wait, "Waiting for approval", ""),
            JoinState::Approved | JoinState::Joined => (Eye::Busy, "Approved", ""),
            JoinState::Used => (Eye::Shut, "In no space", Notice::LinkUsed.text()),
            JoinState::Declined => (Eye::Shut, "In no space", Notice::Declined.text()),
            JoinState::Ended => (Eye::Shut, "In no space", Notice::LinkEnded.text()),
            JoinState::Unspecified => (Eye::Shut, "In no space", ""),
        };
        let kill_switch = kill_switch(status);
        // The service has no problem of its own for it here.
        let open = kill_switch.on && !kill_switch.enforced;
        let not_as_meant = open || kill_switch.error == "remove_failed";
        let join = self.join.clone().unwrap_or_default();
        let page = if self.link.is_some() || eye == Eye::Shut {
            Page::Join { has_link: self.link.is_some() }
        } else {
            let until = join.until.and_then(|until| SystemTime::try_from(until).ok());
            Page::Joining { join_code: join.join_code.clone(), until }
        };
        let failure = match join.failure() {
            _ if matches!(page, Page::Join { .. }) => None,
            JoinFailure::Unreachable => Some("Can’t reach the space"),
            JoinFailure::NoMap => Some("The space’s map doesn’t come"),
            JoinFailure::Unspecified => None,
        };
        let not_as_meant = not_as_meant.then(|| words("kill_switch_not_enforced", &kill_switch.error));
        Look {
            eye,
            tint: if open { Tint::Orange } else { Tint::Plain },
            title: title.into(),
            // Not one joining's digits over another's form.
            says: match page {
                Page::Join { .. } => says.into(),
                _ => join.join_code,
            },
            failure: self.failure.clone(),
            lines: not_as_meant.into_iter().chain(failure.map(Into::into)).collect(),
            kill_switch: kill_switch
                .on
                .then(|| self.pending.iter().all(|(_, action)| *action != Action::KillSwitch(false))),
            spaces: spaces(status),
            link_waits: false,
            offer: None,
            page,
        }
    }

    fn inside(&self, status: &Status) -> Look {
        let lan = is_lan(status);
        let connecting = || (Eye::Busy, "Connecting…".to_owned());
        let asked = self.pending.iter().any(|(_, action)| *action == Action::Connect);
        // Without its split tunnel nothing gets out, which is only degraded to the service.
        let blocked = |code: &&String| is_down(status) || *code == "split_tunnel_unavailable" && !lan;
        let worst = status.health.as_ref().and_then(|h| h.problems.iter().find(blocked));
        let (eye, says) = match status.connection() {
            ConnectionState::Stopped | ConnectionState::Removed if asked => connecting(),
            ConnectionState::Stopped => (Eye::Shut, "Not connected".into()),
            ConnectionState::Removed => (Eye::Shut, "Removed from the space".into()),
            ConnectionState::Starting => connecting(),
            ConnectionState::Retrying => (Eye::Alarm, "Can’t connect".into()),
            ConnectionState::Running if self.first_answer_due && (no_server(status) || worst.is_some()) => connecting(),
            ConnectionState::Running if no_server(status) => (Eye::Alarm, "No answer from the space".into()),
            ConnectionState::Running => match worst {
                Some(problem) => (Eye::Alarm, saying(problem)),
                None if lan => (Eye::Open, "LAN".into()),
                None if status.exit.is_empty() => (Eye::Open, "Connected".into()),
                None => (Eye::Open, format!("Internet through {}", status.exit)),
            },
            ConnectionState::Serving | ConnectionState::Unspecified => (Eye::Shut, "Unknown state".into()),
        };
        let tint = match eye {
            Eye::Alarm => Tint::Red,
            _ if exposed(status) => Tint::Orange,
            _ => Tint::Plain,
        };
        let mut lines = vec![];
        for problem in problems(status) {
            if problem != says && Some(&problem) != self.failure.as_ref() && !lines.contains(&problem) {
                lines.push(problem);
            }
        }
        let title = Some(space_name(status)).filter(|name| !name.is_empty()).unwrap_or("thinkpol".into());
        let mut spaces = spaces(status);
        if spaces.iter().all(|s| s.active) {
            spaces.clear();
        }
        let shows_links = matches!(eye, Eye::Open | Eye::Alarm) && status.connection() == ConnectionState::Running;
        let page = Page::Space(self.controls(status, lan, shows_links));
        let (failure, link_waits) = (self.failure.clone(), self.link.is_some());
        Look { eye, tint, title, says, failure, lines, kill_switch: None, spaces, link_waits, offer: None, page }
    }

    fn controls(&self, status: &Status, lan: bool, shows_links: bool) -> Controls {
        let kill_switch = kill_switch(status);
        let mut controls = Controls {
            space: space(status),
            space_id: status.space_id.clone(),
            refreshing: self.refreshing,
            on: status.connection() != ConnectionState::Stopped,
            lan,
            exits: status.exits.iter().map(|e| e.name.clone()).collect(),
            exit: status.exit.clone(),
            split_tunnel: status.split_tunnel.clone(),
            rules: status.address_rules.clone(),
            entry_nodes: status.entry_nodes.iter().map(|r| entry_node(status, r, shows_links)).collect(),
            devices: if shows_links { devices(status) } else { vec![] },
            kill_switch: kill_switch.on,
            allow_local_network: kill_switch.allow_local_network,
            connect_on_boot: status.connect_on_boot,
        };
        // What was clicked stands until it is answered.
        for (_, action) in &self.pending {
            match action {
                Action::Connect => controls.on = true,
                Action::Disconnect => controls.on = false,
                Action::KillSwitch(on) => controls.kill_switch = *on,
                Action::AllowLocalNetwork(on) => controls.allow_local_network = *on,
                Action::ConnectOnBoot(on) => controls.connect_on_boot = *on,
                Action::SplitTunnel(name) => controls.split_tunnel = (*name).into(),
                Action::Mode(mode) => controls.lan = *mode == Mode::Lan,
                Action::Exit(exit) => controls.exit = exit.clone(),
                Action::Transports { node_id, choice } => {
                    for entry_node in controls.entry_nodes.iter_mut().filter(|r| r.node_id == *node_id) {
                        entry_node.choice = choice.clone();
                    }
                }
                Action::AddressRules(rules) => controls.rules = rules.clone(),
            }
        }
        controls
    }
}

fn entry_node(status: &Status, entry_node: &api::EntryNode, shows_link: bool) -> EntryNode {
    let neighbors = status.data_plane.iter().flat_map(|d| &d.neighbors);
    let choice = entry_node.choice.clone().unwrap_or_default();
    let neighbor = neighbors.into_iter().find(|n| n.node_id == entry_node.node_id);
    let link = match neighbor.map(|n| (n.state(), n)) {
        _ if !shows_link || choice.off => Link::Off,
        Some((NeighborState::Up, neighbor)) => Link::Up(link_says(neighbor)),
        Some((NeighborState::Connecting, _)) => Link::Untold("connecting…"),
        Some((NeighborState::NeverUsed, _)) => Link::Untold("not used yet"),
        Some((NeighborState::Suspended, _)) => Link::Up("at rest".into()),
        _ => Link::Down,
    };
    EntryNode {
        node_id: entry_node.node_id.clone(),
        name: entry_node.name.clone(),
        transports: entry_node.transports.clone(),
        choice,
        link,
    }
}

fn devices(status: &Status) -> Vec<Device> {
    let Some(data_plane) = &status.data_plane else { return vec![] };
    let is_entry_node = |n: &Neighbor| status.entry_nodes.iter().any(|r| r.node_id == n.node_id);
    let open = data_plane.neighbors.iter().filter(|n| n.state() == NeighborState::Up && !is_entry_node(n));
    open.map(|neighbor| {
        let peer = data_plane.peers.iter().find(|p| p.node_id == neighbor.node_id);
        let name = peer.map(|p| &p.name).filter(|name| !name.is_empty()).unwrap_or(&neighbor.node_id);
        Device { name: name.clone(), link: link_says(neighbor) }
    })
    .collect()
}

/// The transport and the delay, as far as they are known.
fn link_says(neighbor: &api::Neighbor) -> String {
    let active = neighbor.links.iter().find(|l| l.active);
    let transport = active.map(|l| l.transport.clone()).filter(|t| !t.is_empty());
    let rtt = neighbor.rtt.and_then(|rtt| Duration::try_from(rtt).ok()).filter(|rtt| !rtt.is_zero());
    let delay = rtt.map(|rtt| format!("{} ms", rtt.as_millis().max(1)));
    [transport, delay].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

fn this_machine() -> String {
    THIS_MACHINE.replace("This", "this")
}

fn lasted(since: SystemTime, now: SystemTime, long: Duration) -> bool {
    // A clock set back would otherwise put it off for as long.
    now.duration_since(since).map_or(true, |for_| for_ >= long)
}

fn is_final(state: JoinState) -> bool {
    matches!(state, JoinState::Joined | JoinState::Used | JoinState::Declined | JoinState::Ended)
}

fn has_problem(status: &Status, code: &str) -> bool {
    status.health.as_ref().is_some_and(|h| h.problems.iter().any(|p| p == code))
}

fn is_down(status: &Status) -> bool {
    status.health.as_ref().is_some_and(|h| h.level() == HealthLevel::Down)
}

fn in_space(status: &Status) -> bool {
    status.isolation.is_empty()
        && status.mode() != Mode::Unspecified
        && !has_problem(status, "no_space")
        && !has_problem(status, "joining")
}

/// The active space's, "" if it has none.
fn space_name(status: &Status) -> String {
    let active = spaces(status).into_iter().find(|s| s.active && status.spaces.len() > 1);
    active.map_or(status.space_name.clone(), |s| s.name)
}

fn space(status: &Status) -> String {
    Some(space_name(status)).filter(|name| !name.is_empty()).unwrap_or("the space".into())
}

fn spaces(status: &Status) -> Vec<Space> {
    // As it will be shown, and with room for what tells it from another of the name.
    let name = |s: &api::Space| clean(&s.name).trim().chars().take(60).collect::<String>();
    let names: Vec<String> = status.spaces.iter().map(name).collect();
    let space = |(s, name): (&api::Space, &String)| {
        let id: String = s.id.chars().take(8).collect();
        Space {
            id: s.id.clone(),
            name: match names.iter().filter(|other| *other == name).count() {
                _ if name.is_empty() => format!("Space {id}"),
                1 => name.clone(),
                _ => format!("{name} ({id})"),
            },
            says: match s.mode() {
                _ if s.unreadable => "Can’t be read",
                Mode::Tunnel => "Tunnel",
                Mode::Lan => "LAN",
                Mode::Unspecified => "",
            },
            active: s.active,
            unreadable: s.unreadable,
        }
    };
    status.spaces.iter().zip(&names).map(space).collect()
}

fn is_lan(status: &Status) -> bool {
    status.mode() == Mode::Lan
}

fn kill_switch(status: &Status) -> api::KillSwitch {
    status.kill_switch.clone().unwrap_or_default()
}

/// The kill switch is off, or on but not in place, where it applies.
fn exposed(status: &Status) -> bool {
    let kill_switch = kill_switch(status);
    in_space(status) && !is_lan(status) && !(kill_switch.on && kill_switch.enforced)
}

fn no_server(status: &Status) -> bool {
    has_problem(status, "no_link_up")
        || status.reach.as_ref().is_some_and(|r| r.entry_nodes > 0 && r.entry_nodes_up == 0)
}

/// The problems worth a line: those the rest of the look doesn't show.
fn problems(status: &Status) -> Vec<String> {
    let kill_switch = kill_switch(status);
    let kill_switch_problem = words("kill_switch_not_enforced", &kill_switch.error);
    let mut lines = vec![];
    // The service doesn't call it a problem before it has tried.
    if exposed(status) && kill_switch.on {
        lines.push(kill_switch_problem.clone());
    }
    let Some(health) = &status.health else { return lines };
    for problem in &health.problems {
        match problem.as_str() {
            "stopped" | "starting" | "retrying" | "removed_from_space" | "no_link_up" | "neighbor_down" => {}
            "dns_not_protected" if !health.dns_causes.is_empty() => lines.extend(health.dns_causes.iter().cloned()),
            "transport_plugin_down" if !health.plugins_down.is_empty() => {
                lines.extend(health.plugins_down.iter().map(|p| format!("{} doesn’t run", p.item)));
            }
            "kill_switch_not_enforced" => lines.push(kill_switch_problem.clone()),
            _ => lines.push(saying(problem)),
        }
    }
    lines
}

fn failure_text(failure: &Failure) -> String {
    match failure {
        Failure::NotInstalled => "Not installed".into(),
        Failure::Stopped => "Not running".into(),
        Failure::NotStarting(why) if why.is_empty() => "Not starting".into(),
        Failure::NotStarting(why) => format!("Not starting: {why}"),
        Failure::NotInGroup => "Not in the thinkpol group".into(),
        Failure::NotAnswering => "Not answering".into(),
        Failure::Refused(code, details) => {
            words(code, &details.values().map(String::as_str).collect::<Vec<_>>().join(", "))
        }
    }
}

/// A problem of the status, which has its detail after a colon.
fn saying(problem: &str) -> String {
    let (name, detail) = problem.split_once(':').unwrap_or((problem, ""));
    words(name, detail)
}

/// A code of the service's in a few words, with its detail if it has one.
fn words(name: &str, detail: &str) -> String {
    let text = match name {
        "already_in_space" => "Already in a space",
        "apply_failed" => "Settings not applied",
        "bad_address_rule" => "Not an address",
        "bad_link" => "Not a whole join link",
        "bad_name" => "Name: small letters, digits and dashes",
        "config_differs" => "config.json doesn’t fit the join link",
        "dns_no_answer" => "Most names don’t resolve",
        "dns_no_upstream" | "dns_upstreams_stale" => "Some names may not resolve",
        "dns_not_protected" => "DNS may go around the tunnel",
        "entries_skipped" => "Some of the space can’t be used",
        "exit_node_no_handshake" => "The exit node doesn’t answer",
        "fallback_only" => "Only for when the others fail",
        "files_elsewhere" => "Started with other files",
        "ipv6_guard_not_enforced" | "ipv6_guard_unsupported" => "IPv6 may go around the tunnel",
        "kill_switch_not_enforced" if detail == "remove_failed" => "Kill switch still in place",
        "kill_switch_not_enforced" => "Kill switch not in place",
        "kill_switch_unsupported" => "Kill switch not possible here",
        "membership_unknown" | "membership_check_failed" => "Group not checked",
        "isolation_mismatch" => return format!("The space has {} as a server", this_machine()),
        "no_exit" => "No exit offered",
        "no_space" => "In no space",
        "not_running" => "Not running",
        "nothing_asked" => "Turn one of the two on",
        "overlay_routes_ahead" => "Another network takes the space’s addresses",
        "policy_rules_ahead" | "route_table_not_enforced" => "Traffic may go around the tunnel",
        "route_records_corrupt" => "Old routes left behind",
        "rule_chain_unavailable" => "A rule’s exit is missing",
        "space_names_not_resolved" => "Names in the space may not resolve",
        "split_tunnel_incomplete" | "split_tunnel_not_enforced" => "Split tunnel not in place",
        "split_tunnel_unavailable" => "The space can’t do this split tunnel",
        "start_failed" => "Can’t connect",
        "transport_not_allowed" => "A transport isn’t in config.json",
        "space_unreadable" => "The space can’t be read",
        "transport_plugin_down" => "A transport plugin doesn’t run",
        "unknown_exit" => "Exit no longer offered",
        "unknown_space" => "No longer in that space",
        _ => {
            let text = name.replace('_', " ");
            let mut chars = text.chars();
            let first = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or(text);
            return if detail.is_empty() { first } else { format!("{first}: {}", detail.trim()) };
        }
    };
    match name {
        // The other details say it again, or are the service's own words.
        "start_failed" if !detail.is_empty() => format!("{text}: {}", detail.replace('_', " ")),
        _ => text.into(),
    }
}

/// A string of the service's or a link's as it may be shown: no control
/// characters, and none that hide or turn others around, which could make a
/// line read as another; short enough for a line.
pub fn clean(text: &str) -> String {
    let hidden = |c| matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    text.chars().filter(|&c| !c.is_control() && !hidden(c)).take(100).collect()
}

/// With its middle left out where it is longer than [clean] shows: the reason is at the end.
fn shortened(text: &str) -> String {
    let all: Vec<char> = text.chars().collect();
    if all.len() <= 100 {
        return text.into();
    }
    all[..45].iter().chain(&['…']).chain(&all[all.len() - 54..]).collect()
}

/// The machine's own name as a space takes one: small letters, digits and
/// dashes, 63 at most.
pub fn machine_name(host: &str) -> String {
    let mut name = String::new();
    for c in host.chars().filter(|c| !matches!(c, '\'' | '’')) {
        if c.is_ascii_alphanumeric() {
            name.push(c.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    name.truncate(63);
    name.trim_end_matches('-').into()
}
