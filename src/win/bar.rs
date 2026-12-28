//! The icon in the taskbar, its menu and the notifications.

use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::eye::{self, Moment};
use super::mailbox::{self, ICON};
use super::{shown, taskbar_is_light, wide};
use crate::app::{App, Desktop};
use crate::menu::{self, Command, Item};
use crate::model::{Eye, Look, Motion, Notice, Tint};

/// The one timer, for what moves in the icon.
const MOVES: usize = 1;
/// The icon was picked with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const FRAME: Duration = Duration::from_millis(40);
/// All of the icon that is drawn.
const ALL: NOTIFY_ICON_DATA_FLAGS = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;

pub struct Bar {
    /// None before the first look.
    shown: RefCell<Option<Shown>>,
    icon: Cell<HICON>,
    /// Says that the taskbar is a new one, without our icon.
    new_taskbar: u32,
    /// A question or the menu is open.
    pub asking: Cell<bool>,
}

struct Shown {
    look: Look,
    motion: Option<Motion>,
    since: Instant,
}

impl Bar {
    pub fn new() -> Bar {
        dark_menus();
        let new_taskbar = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
        Bar { shown: RefCell::default(), icon: Cell::new(null_mut()), new_taskbar, asking: Cell::default() }
    }

    pub fn show(&self, look: &Look, motion: Option<Motion>) {
        // What moves goes on over a change that is only in the words.
        let goes_on = motion.is_none() && self.shown.borrow().as_ref().is_some_and(|s| s.look.eye == look.eye);
        let (motion, since) = match &*self.shown.borrow() {
            Some(shown) if goes_on => (shown.motion, shown.since),
            _ => (motion, Instant::now()),
        };
        self.shown.replace(Some(Shown { look: look.clone(), motion, since }));
        self.draw(ALL);
    }

    /// Draws the eye as it is now, and again in a moment while it moves.
    fn draw(&self, what: u32) {
        let now = self.shown.borrow();
        let Some(Shown { look, motion, since }) = now.as_ref() else { return };
        let moment = if moves() { Moment::after(look.eye, *motion, since.elapsed()) } else { None };
        let ink = match look.tint {
            Tint::Red => 0xe5_48_4d,
            Tint::Orange => 0xf0_8c_1e,
            Tint::Plain if taskbar_is_light() => 0x1b_1b_1b,
            Tint::Plain => 0xff_ff_ff,
        };
        let new = icon(look.eye, side(), ink, moment.unwrap_or(Moment::REST));
        let name =
            if look.says.is_empty() { look.title.clone() } else { format!("{}\u{a0}– {}", look.title, look.says) };
        let fill = |data: &mut NOTIFYICONDATAW| {
            data.hIcon = new;
            put(&mut data.szTip, &shown(&name));
        };
        // It isn't there at first, nor in a new taskbar or one that was too busy for it.
        if !self.notify(NIM_MODIFY, what, fill) {
            self.notify(NIM_ADD, ALL, fill);
            self.notify(NIM_SETVERSION, 0, |data| data.Anonymous.uVersion = NOTIFYICON_VERSION_4);
        }
        let old = self.icon.replace(new);
        unsafe {
            DestroyIcon(old);
            match moment {
                Some(_) => drop(SetTimer(mailbox::window(), MOVES, FRAME.as_millis() as u32, None)),
                None => drop(KillTimer(mailbox::window(), MOVES)),
            }
        }
    }

    pub fn tell(&self, notice: Notice) {
        self.notify(NIM_MODIFY, NIF_INFO, |data| {
            put(&mut data.szInfo, &wide(notice.text()));
            data.dwInfoFlags = NIIF_NONE;
        });
    }

    pub fn remove(&self) {
        self.notify(NIM_DELETE, 0, |_| {});
    }

    fn notify(&self, what: NOTIFY_ICON_MESSAGE, flags: u32, fill: impl FnOnce(&mut NOTIFYICONDATAW)) -> bool {
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = mailbox::window();
        data.uID = 1;
        data.uFlags = flags;
        data.uCallbackMessage = ICON;
        fill(&mut data);
        unsafe { Shell_NotifyIconW(what, &data) != 0 }
    }

    /// True for a message that is the icon's.
    pub fn message<D: Desktop>(&self, app: &App<D>, message: u32, w: WPARAM, l: LPARAM) -> bool {
        match message {
            ICON => match l as u32 & 0xffff {
                NIN_SELECT | NIN_KEYSELECT => app.reopen(),
                NIN_BALLOONUSERCLICK => app.open_window(),
                WM_CONTEXTMENU => self.menu(app, POINT { x: w as i16 as i32, y: (w >> 16) as i16 as i32 }),
                _ => {}
            },
            WM_TIMER if w == MOVES => self.draw(NIF_ICON),
            // The theme may be another, or the scale.
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE => {
                dark_menus();
                self.draw(NIF_ICON);
                return false;
            }
            _ if message == self.new_taskbar => self.draw(ALL),
            _ => return false,
        }
        true
    }

    fn menu<D: Desktop>(&self, app: &App<D>, at: POINT) {
        if self.asking.replace(true) {
            return;
        }
        let mut commands = vec![];
        let items = app.with_look(menu::items);
        // SAFETY: destroying the menu does so with the menus in it.
        let picked = unsafe {
            let menu = popup(&items, &mut commands);
            // Without this a click elsewhere doesn't close it.
            SetForegroundWindow(mailbox::window());
            let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
            let picked = TrackPopupMenuEx(menu, flags, at.x, at.y, mailbox::window(), null());
            DestroyMenu(menu);
            picked
        };
        self.asking.set(false);
        if let Some(command) = usize::try_from(picked - 1).ok().and_then(|i| commands.get(i)) {
            app.command(command.clone());
        }
    }
}

/// The items' numbers are the commands' places, from 1.
unsafe fn popup(items: &[Item], commands: &mut Vec<Command>) -> HMENU {
    unsafe {
        let menu = CreatePopupMenu();
        for item in items {
            let flags = |flag: u32| MF_STRING | flag;
            match item {
                Item::Title(text) => {
                    AppendMenuW(menu, flags(MF_DISABLED), 0, label(text).as_ptr());
                    // The one way to a bold item.
                    SetMenuDefaultItem(menu, 0, 1);
                }
                Item::Says { text, .. } | Item::Line(text) => {
                    AppendMenuW(menu, flags(MF_DISABLED), 0, label(text).as_ptr());
                }
                Item::Separator => drop(AppendMenuW(menu, MF_SEPARATOR, 0, null())),
                Item::Pick { label: name, value, on, enabled, command } => {
                    commands.push(command.clone());
                    let tick = if *on { MF_CHECKED } else { MF_UNCHECKED };
                    let grey = if *enabled { MF_ENABLED } else { MF_GRAYED };
                    let mut name = label(name);
                    if !value.is_empty() {
                        name.pop();
                        name.extend(wide(&format!("\t{value}")));
                    }
                    AppendMenuW(menu, flags(tick | grey), commands.len(), name.as_ptr());
                }
                Item::Sub { label: name, value, picks } => {
                    let sub = popup(picks, commands);
                    let name = wide(&format!("{name}\t{value}"));
                    AppendMenuW(menu, flags(MF_POPUP), sub as usize, name.as_ptr());
                }
            }
        }
        menu
    }
}

/// An & would underline what comes after it.
fn label(text: &str) -> Vec<u16> {
    wide(&crate::model::clean(text).replace('&', "&&"))
}

/// As much of it as fits, with the 0 at its end.
fn put(to: &mut [u16], text: &[u16]) {
    let n = (text.len() - 1).min(to.len() - 1);
    to[..n].copy_from_slice(&text[..n]);
    to[n] = 0;
}

/// Whether the member lets things move.
pub fn moves() -> bool {
    let mut on = 1;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    on != 0
}

/// The icon's, where the taskbar is.
fn side() -> usize {
    let side = unsafe {
        let taskbar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(taskbar).max(96))
    };
    side.max(16) as usize
}

fn icon(eye: Eye, side: usize, ink: u32, moment: Moment) -> HICON {
    let pixels = eye::draw(eye, side, ink, None, moment);
    let mask = vec![0u8; side.div_ceil(16) * 2 * side];
    let n = side as i32;
    // SAFETY: the bitmaps are as large as they say, and the icon has its own copies.
    unsafe {
        let color = CreateBitmap(n, n, 1, 32, pixels.as_ptr().cast());
        let mask = CreateBitmap(n, n, 1, 1, mask.as_ptr().cast());
        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}

/// Has the menu as dark as the apps are now. Windows has no documented calls for
/// it, only these by their numbers; without them the menu is light.
fn dark_menus() {
    type Found = unsafe extern "system" fn() -> isize;
    type SetMode = unsafe extern "system" fn(i32) -> i32;
    type Do = unsafe extern "system" fn();
    const ALLOW_DARK: i32 = 1;
    unsafe {
        let library = LoadLibraryExW(wide("uxtheme.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        let call = |number: usize| if library.is_null() { None } else { GetProcAddress(library, number as *const u8) };
        if let (Some(look_again), Some(set_mode), Some(flush)) = (call(104), call(135), call(136)) {
            std::mem::transmute::<Found, Do>(look_again)();
            std::mem::transmute::<Found, SetMode>(set_mode)(ALLOW_DARK);
            std::mem::transmute::<Found, Do>(flush)();
        }
    }
}
