//! The eye in the panel and its menu, as desktops take them over D-Bus: a
//! StatusNotifierItem, whose menu is a com.canonical.dbusmenu. Where nothing takes
//! them there is no eye, and the window has all of it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

use super::app;
use crate::eye::{self, Moment};
use crate::menu::{self, Command, Item};
use crate::model::{Look, Tint, clean};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const MENU_PATH: &str = "/StatusNotifierItem/Menu";

const INTERFACES: &str = r#"<node>
<interface name="org.kde.StatusNotifierItem">
  <property name="Category" type="s" access="read"/>
  <property name="Id" type="s" access="read"/>
  <property name="Title" type="s" access="read"/>
  <property name="Status" type="s" access="read"/>
  <property name="IconName" type="s" access="read"/>
  <property name="IconPixmap" type="a(iiay)" access="read"/>
  <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
  <property name="ItemIsMenu" type="b" access="read"/>
  <property name="Menu" type="o" access="read"/>
  <method name="ContextMenu"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
  <method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
  <method name="SecondaryActivate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
  <method name="ProvideXdgActivationToken"><arg type="s" direction="in"/></method>
  <method name="Scroll"><arg type="i" direction="in"/><arg type="s" direction="in"/></method>
  <signal name="NewIcon"/>
  <signal name="NewToolTip"/>
</interface>
<interface name="com.canonical.dbusmenu">
  <property name="Version" type="u" access="read"/>
  <property name="TextDirection" type="s" access="read"/>
  <property name="Status" type="s" access="read"/>
  <property name="IconThemePath" type="as" access="read"/>
  <method name="GetLayout">
    <arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/>
    <arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/>
  </method>
  <method name="GetGroupProperties">
    <arg type="ai" direction="in"/><arg type="as" direction="in"/><arg type="a(ia{sv})" direction="out"/>
  </method>
  <method name="GetProperty">
    <arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/>
  </method>
  <method name="Event">
    <arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/>
    <arg type="u" direction="in"/>
  </method>
  <method name="EventGroup"><arg type="a(isvu)" direction="in"/><arg type="ai" direction="out"/></method>
  <method name="AboutToShow"><arg type="i" direction="in"/><arg type="b" direction="out"/></method>
  <method name="AboutToShowGroup">
    <arg type="ai" direction="in"/><arg type="ai" direction="out"/><arg type="ai" direction="out"/>
  </method>
  <signal name="LayoutUpdated"><arg type="u"/><arg type="i"/></signal>
</interface>
</node>"#;

pub struct Tray {
    look: RefCell<Option<Look>>,
    /// The menu's entries, each at its number; the first is the menu itself.
    entries: RefCell<Vec<Entry>>,
    revision: Cell<u32>,
    bus: RefCell<Option<gio::DBusConnection>>,
    /// Comes with a click here, and lets a window come before the others.
    pub token: RefCell<Option<String>>,
}

#[derive(Default)]
struct Entry {
    properties: HashMap<String, glib::Variant>,
    inside: Vec<usize>,
    command: Option<Command>,
}

impl Tray {
    pub fn new() -> Rc<Tray> {
        Rc::new(Tray {
            look: RefCell::default(),
            entries: RefCell::new(vec![Entry::default()]),
            revision: Cell::new(1),
            bus: RefCell::default(),
            token: RefCell::default(),
        })
    }

    /// Has the desktop show it, now or whenever something there takes it.
    pub fn offer(self: &Rc<Self>, bus: &gio::DBusConnection) {
        // A name for each run, as the protocol has it. GNOME's extension also searches for
        // items: under another name it would show two, and under the last run's none.
        let name = format!("{ITEM}-{}-1", std::process::id());
        gio::bus_own_name_on_connection(bus, &name, gio::BusNameOwnerFlags::NONE, register, |_, _| {});
        let node = gio::DBusNodeInfo::for_xml(INTERFACES).expect("the interfaces are well formed");
        for (path, name) in [(ITEM_PATH, ITEM), (MENU_PATH, MENU)] {
            let interface = node.lookup_interface(name).expect("it is one of the two");
            let (calls, reads) = (self.clone(), self.clone());
            let registered = bus
                .register_object(path, &interface)
                .method_call(move |_, _, _, _, method, arguments, call| {
                    call.return_value(calls.call(method, &arguments).as_ref());
                })
                .property(move |_, _, _, _, name| reads.property(name))
                .build();
            if registered.is_err() {
                return;
            }
        }
        self.bus.replace(Some(bus.clone()));
    }

    pub fn show(&self, look: &Look) {
        let was = self.look.replace(Some(look.clone()));
        if was.is_none_or(|was| menu::items(&was) != menu::items(look)) {
            self.entries.replace(entries(&menu::items(look)));
            self.revision.set(self.revision.get() + 1);
            self.signal(MENU_PATH, MENU, "LayoutUpdated", Some((self.revision.get(), 0i32).to_variant()));
        }
        self.signal(ITEM_PATH, ITEM, "NewIcon", None);
        self.signal(ITEM_PATH, ITEM, "NewToolTip", None);
    }

    fn signal(&self, path: &str, interface: &str, name: &str, with: Option<glib::Variant>) {
        if let Some(bus) = &*self.bus.borrow() {
            let _ = bus.emit_signal(None, path, interface, name, with.as_ref());
        }
    }

    fn property(&self, name: &str) -> glib::Variant {
        let look = self.look.borrow();
        let (title, says) = look.as_ref().map(|l| (clean(&l.title), clean(&l.says))).unwrap_or_default();
        match name {
            "Category" => "SystemServices".to_variant(),
            "Id" | "Title" => "thinkpol".to_variant(),
            "Status" => "Active".to_variant(),
            "IconPixmap" => look.as_ref().map(pictures).unwrap_or_default().to_variant(),
            "ToolTip" => ("", Vec::<Picture>::new(), title, says).to_variant(),
            "ItemIsMenu" => false.to_variant(),
            "Menu" => glib::variant::ObjectPath::try_from(MENU_PATH).expect("it is a path").to_variant(),
            "Version" => 3u32.to_variant(),
            "TextDirection" => "ltr".to_variant(),
            "IconThemePath" => Vec::<String>::new().to_variant(),
            _ => "".to_variant(),
        }
    }

    fn call(&self, method: &str, arguments: &glib::Variant) -> Option<glib::Variant> {
        let entries = self.entries.borrow();
        let at = |id: i32| usize::try_from(id).ok().and_then(|id| entries.get(id));
        match method {
            "ProvideXdgActivationToken" => {
                self.token.replace(Some(arguments.get::<(String,)>()?.0));
                None
            }
            "Activate" | "SecondaryActivate" => {
                glib::idle_add_once(|| app().reopen());
                None
            }
            "GetLayout" => {
                let (id, depth, _) = arguments.get::<(i32, i32, Vec<String>)>()?;
                Some(
                    (self.revision.get(), layout(&entries, usize::try_from(id).unwrap_or_default(), depth))
                        .to_variant(),
                )
            }
            "GetGroupProperties" => {
                let (ids, _) = arguments.get::<(Vec<i32>, Vec<String>)>()?;
                let ids = if ids.is_empty() { (0..entries.len() as i32).collect() } else { ids };
                let found = ids.into_iter().filter_map(|id| at(id).map(|entry| (id, entry.properties.clone())));
                Some((found.collect::<Vec<_>>(),).to_variant())
            }
            "GetProperty" => {
                let (id, name) = arguments.get::<(i32, String)>()?;
                let value = at(id).and_then(|entry| entry.properties.get(&name).cloned());
                Some((value.unwrap_or_else(|| "".to_variant()),).to_variant())
            }
            "Event" => {
                let (id, what, _, _) = arguments.get::<(i32, String, glib::Variant, u32)>()?;
                self.happened(at(id), &what);
                None
            }
            "EventGroup" => {
                for (id, what, _, _) in arguments.get::<(Vec<(i32, String, glib::Variant, u32)>,)>()?.0 {
                    self.happened(at(id), &what);
                }
                Some((Vec::<i32>::new(),).to_variant())
            }
            "AboutToShow" => Some((false,).to_variant()),
            "AboutToShowGroup" => Some((Vec::<i32>::new(), Vec::<i32>::new()).to_variant()),
            _ => None,
        }
    }

    fn happened(&self, entry: Option<&Entry>, what: &str) {
        if let Some(command) = entry.and_then(|entry| entry.command.clone()).filter(|_| what == "clicked") {
            glib::idle_add_local_once(move || app().command(command));
        }
    }
}

fn layout(entries: &[Entry], id: usize, depth: i32) -> (i32, HashMap<String, glib::Variant>, Vec<glib::Variant>) {
    let Some(entry) = entries.get(id) else { return (id as i32, HashMap::new(), vec![]) };
    let inside = if depth == 0 { &[][..] } else { &entry.inside };
    let inside = inside.iter().map(|&id| layout(entries, id, depth - 1).to_variant()).collect();
    (id as i32, entry.properties.clone(), inside)
}

fn register(bus: gio::DBusConnection, name: &str) {
    let name = name.to_owned();
    let register = move |bus: gio::DBusConnection, _: &str, _: &str| {
        let item = Some((&name,).to_variant());
        let flags = gio::DBusCallFlags::NONE;
        let (path, method) = ("/StatusNotifierWatcher", "RegisterStatusNotifierItem");
        let nobody_waits = gio::Cancellable::NONE;
        bus.call(Some(WATCHER), path, WATCHER, method, item.as_ref(), None, flags, -1, nobody_waits, |_| {});
    };
    gio::bus_watch_name_on_connection(&bus, WATCHER, gio::BusNameWatcherFlags::NONE, register, |_, _| {});
}

fn entries(items: &[Item]) -> Vec<Entry> {
    let mut entries = vec![Entry::default()];
    put(items, 0, &mut entries);
    entries
}

fn put(items: &[Item], into: usize, entries: &mut Vec<Entry>) {
    for item in items {
        let mut properties = HashMap::new();
        let mut set = |name: &str, value: glib::Variant| drop(properties.insert(name.to_owned(), value));
        // An _ would underline what comes after it.
        let label = |text: &str| clean(text).replace('_', "__").to_variant();
        let mut command = None;
        match item {
            Item::Separator => set("type", "separator".to_variant()),
            Item::Title(text) | Item::Line(text) | Item::Says { text, .. } => {
                set("label", label(text));
                set("enabled", false.to_variant());
            }
            Item::Pick { label: name, value, on, enabled, command: does } => {
                set("label", label(&if value.is_empty() { name.clone() } else { format!("{name}  –  {value}") }));
                set("enabled", enabled.to_variant());
                if *on {
                    set("toggle-type", "checkmark".to_variant());
                    set("toggle-state", 1i32.to_variant());
                }
                command = Some(does.clone());
            }
            Item::Sub { label: name, .. } => {
                set("label", label(name));
                set("children-display", "submenu".to_variant());
            }
        }
        if into == 0 {
            entries[0].properties.insert("children-display".into(), "submenu".to_variant());
        }
        let id = entries.len();
        entries[into].inside.push(id);
        entries.push(Entry { properties, inside: vec![], command });
        if let Item::Sub { picks, .. } = item {
            put(picks, id, entries);
        }
    }
}

type Picture = (i32, i32, Vec<u8>);

/// The eye in the sizes that panels have, one of them for dense screens.
fn pictures(look: &Look) -> Vec<Picture> {
    // GNOME's panel is dark whatever the windows are; others go with them.
    let gnome = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| desktop.contains("GNOME"));
    let ink = match look.tint {
        Tint::Red => 0xff_6b_76,
        Tint::Orange => 0xff_ae_45,
        Tint::Plain if gnome || adw::StyleManager::default().is_dark() => 0xf2_f2_f2,
        Tint::Plain => 0x23_26_29,
    };
    let picture = |side: usize| {
        let mut pixels = eye::draw(look.eye, side, ink, None, Moment::REST);
        // They are taken with the alpha first.
        pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.reverse());
        (side as i32, side as i32, pixels)
    };
    [16, 22, 32, 44].map(picture).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::Action;

    #[test]
    fn each_entry_has_the_command_that_its_number_brings() {
        let pick =
            |label: &str, command| Item::Pick { label: label.into(), value: "", on: false, enabled: true, command };
        let sub = Item::Sub {
            label: "sub",
            value: "",
            picks: vec![pick("in", Command::Act(Action::Connect)), pick("in too", Command::Window)],
        };
        let entries = entries(&[Item::Title("home".into()), sub, pick("last_one", Command::Quit)]);
        assert_eq!(entries[0].inside, [1, 2, 5]);
        assert_eq!(entries[2].inside, [3, 4]);
        let commands: Vec<_> = entries.iter().map(|entry| entry.command.clone()).collect();
        let act = Some(Command::Act(Action::Connect));
        assert_eq!(commands, [None, None, None, act, Some(Command::Window), Some(Command::Quit)]);
        assert_eq!(entries[5].properties["label"].get::<String>().as_deref(), Some("last__one"));

        let (id, _, inside) = layout(&entries, 0, 1);
        assert_eq!((id, inside.len()), (0, 3));
        assert_eq!(inside[1].type_().as_str(), "(ia{sv}av)");
        assert_eq!(inside[1].child_value(2).n_children(), 0, "deeper than was asked");
    }
}
