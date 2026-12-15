//! The tray icon (issue #132): closing the window leaves the wallet running in the system tray, and the icon's
//! menu (Open, Quit) is the way back. The icon is the wallet's own goose. No sound, no network, no files kept
//! beside the wallet's own folder.
//!
//! The wallet never hides itself with no way back: `Tray::open` says nothing for a PC that cannot show an icon
//! (no appindicator library, no tray host on the desktop), and `shell.rs` then quits on close as it did before.
//!
//! Windows: the notification area of the taskbar, always there. Linux: a StatusNotifierItem through
//! libayatana-appindicator (or libappindicator), loaded when the program runs (the `tray-icon` crate opens it by
//! name), so a PC without it still starts the wallet. The desktop must also run a tray host (KDE, XFCE, MATE and
//! Cinnamon do; GNOME needs the AppIndicator extension; WSLg has none): the session bus is asked whether one is
//! there each time the window closes.

use std::sync::Mutex;

use tao::event_loop::EventLoopProxy;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// The id of the Quit item of the Mac menu bar (Cmd+Q). The menu library keeps one handler for every menu, and the
/// tray's replaces the menu bar's, so each handler set here answers this id too.
pub const APP_QUIT: &str = "app-quit";

/// What the tray asks of the window.
pub enum Pick {
    Open,
    Quit,
}

pub struct Tray {
    _icon: TrayIcon,
}

/// Is the appindicator library on this PC? (`tray-icon` panics when it is not, so it is looked for first.)
#[cfg(target_os = "linux")]
fn library_here() -> bool {
    use std::ffi::{c_char, c_int, c_void, CStr};
    extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
        fn dlclose(h: *mut c_void) -> c_int;
    }
    const RTLD_LAZY: c_int = 1;
    [c"libayatana-appindicator3.so.1", c"libappindicator3.so.1"]
        .iter()
        .any(|n: &&CStr| {
            // SAFETY: opens and closes a system library by name; nothing of it is called
            let h = unsafe { dlopen(n.as_ptr(), RTLD_LAZY) };
            if !h.is_null() {
                unsafe { dlclose(h) };
            }
            !h.is_null()
        })
}

#[cfg(not(target_os = "linux"))]
fn library_here() -> bool {
    true
}

/// Does the desktop run a tray host (the StatusNotifierWatcher on the session bus)? A PC that cannot be asked
/// counts as having none, so that a close never hides the wallet where no icon shows.
#[cfg(target_os = "linux")]
fn host_here() -> bool {
    use std::process::{Command, Stdio};
    // never start a bus: with no session bus to reach, `dbus-send` could autolaunch a `dbus-daemon` (X11) that
    // would outlive the wallet
    let nonempty = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    let socket = nonempty("XDG_RUNTIME_DIR").is_some_and(|d| std::path::Path::new(&d).join("bus").exists());
    if !may_ask_bus(nonempty("DBUS_SESSION_BUS_ADDRESS").is_some(), socket) {
        return false;
    }
    let Some(exe) = ["/usr/bin/dbus-send", "/bin/dbus-send", "/usr/local/bin/dbus-send"]
        .iter()
        .map(std::path::Path::new)
        .find(|p| p.is_file())
    else {
        return false;
    };
    ["org.kde.StatusNotifierWatcher", "org.freedesktop.StatusNotifierWatcher"]
        .iter()
        .any(|name| {
            Command::new(exe)
                .args([
                    "--session",
                    "--reply-timeout=1000",
                    "--print-reply=literal",
                    "--dest=org.freedesktop.DBus",
                    "/org/freedesktop/DBus",
                ])
                .args(["org.freedesktop.DBus.NameHasOwner", &format!("string:{name}")])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("true"))
        })
}

#[cfg(not(target_os = "linux"))]
fn host_here() -> bool {
    true
}

/// May the session bus be asked? Only where it is already there: an address in the environment, or the user's
/// own socket in the runtime folder.
#[cfg(target_os = "linux")]
fn may_ask_bus(address_set: bool, runtime_socket_exists: bool) -> bool {
    address_set || runtime_socket_exists
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::may_ask_bus;

    #[test]
    fn the_bus_is_asked_only_where_it_is_already_there() {
        assert!(may_ask_bus(true, false));
        assert!(may_ask_bus(false, true));
        assert!(may_ask_bus(true, true));
        assert!(!may_ask_bus(false, false), "no bus to reach: nothing is started to ask");
    }
}

impl Tray {
    /// Shows the icon with its menu (Open, Quit); what is picked comes back as `pick(..)` calls, from the thread
    /// that runs the window. None when this PC cannot show an icon.
    pub fn open(
        icon_rgba: &[u8],
        icons_dir: &std::path::Path,
        language: &str,
        pick: impl Fn(Pick) + Send + Sync + 'static,
    ) -> Option<Tray> {
        if !library_here() {
            return None;
        }
        let icon = Icon::from_rgba(icon_rgba.to_vec(), 64, 64).ok()?;
        let (open_w, quit_w) = crate::store::tray_words(language);
        let (open, quit) = (MenuItem::new(open_w, true, None), MenuItem::new(quit_w, true, None));
        let menu = Menu::new();
        menu.append_items(&[&open, &quit]).ok()?;
        let (open_id, quit_id) = (open.id().clone(), quit.id().clone());
        let pick = std::sync::Arc::new(pick);
        let p = pick.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            if *e.id() == open_id {
                p(Pick::Open);
            } else if *e.id() == quit_id || e.id() == APP_QUIT {
                p(Pick::Quit);
            }
        })));
        // left click or double click shows the window (Windows; the Linux hosts open the menu on any click).
        // The library keeps the first handler it is given for good: a later icon uses the same one.
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| match e {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => pick(Pick::Open),
            _ => {}
        }));
        let _ = std::fs::create_dir_all(icons_dir);
        let built = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_icon(icon)
            .with_tooltip("GOOSECOIN WALLET")
            .with_temp_dir_path(icons_dir)
            .build();
        match built {
            Ok(i) => Some(Tray { _icon: i }),
            Err(e) => {
                eprintln!("no tray icon here ({e}): closing the window quits the wallet");
                None
            }
        }
    }

    /// Would an icon show right now? Asked each time the window closes.
    pub fn shows(&self) -> bool {
        host_here()
    }
}

/// macOS: the menu bar every Mac app has (issue 149). Without it Cmd+Q does nothing, and Cmd+C, Cmd+V, Cmd+X, Cmd+A
/// and undo never reach the screens (an address could not be pasted). Its Quit goes the way the tray's Quit goes
/// (science stops, settings are saved); the other items are the system's own. Made once, on the window's thread,
/// when the event loop starts; the menu is kept for as long as the wallet runs.
#[cfg(target_os = "macos")]
pub fn mac_menu_bar(version: &str, pick: impl Fn(Pick) + Send + Sync + 'static) -> Option<Menu> {
    use tray_icon::menu::{AboutMetadata, PredefinedMenuItem as P, Submenu};
    let about = AboutMetadata {
        name: Some("GOOSECOIN WALLET".into()),
        version: Some(version.into()),
        // every Mac build is a test build until Apple signs one (no Mac package on the release log)
        credits: Some("Unsigned test build: not an official release, and it never updates itself.".into()),
        ..Default::default()
    };
    let quit = MenuItem::with_id(APP_QUIT, "Quit GOOSECOIN WALLET", true, "CmdOrCtrl+Q".parse().ok());
    let app = Submenu::with_items(
        "GOOSECOIN WALLET",
        true,
        &[&P::about(None, Some(about)), &P::separator(), &P::hide(None), &P::hide_others(None), &P::show_all(None), &P::separator(), &quit],
    )
    .ok()?;
    let edit = Submenu::with_items(
        "Edit",
        true,
        &[&P::undo(None), &P::redo(None), &P::separator(), &P::cut(None), &P::copy(None), &P::paste(None), &P::select_all(None)],
    )
    .ok()?;
    let window = Submenu::with_items("Window", true, &[&P::minimize(None), &P::close_window(None)]).ok()?;
    let bar = Menu::with_items(&[&app, &edit, &window]).ok()?;
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        if e.id() == APP_QUIT {
            pick(Pick::Quit);
        }
    })));
    bar.init_for_nsapp();
    Some(bar)
}

/// A place for the proxy that the menu handlers need (they are `Fn + Send + Sync`).
pub fn sender<T: Send + 'static>(
    proxy: EventLoopProxy<T>,
    make: fn(Pick) -> T,
) -> impl Fn(Pick) + Send + Sync + 'static {
    let proxy = Mutex::new(proxy);
    move |p| {
        let _ = proxy.lock().unwrap_or_else(|e| e.into_inner()).send_event(make(p));
    }
}
