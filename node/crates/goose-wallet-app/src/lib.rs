//! goose-wallet-app: the goosecoin-3 Mini and Full wallets. The backend ([`backend::Backend`])
//! answers the screens' commands (UI-CONTRACT.md); the window ([`shell`], feature `gui`) is the
//! system webview showing the screens built into the binary from `ui/`. The UI has no network port:
//! the page talks to the backend through the webview's own message channel.

pub mod account;
pub mod backend;
pub mod bundle;
pub mod contacts;
pub mod ending;
pub mod explorer;
pub mod faucet;
pub mod full;
pub mod income;
pub mod instance;
pub mod kessler;
pub mod light;
pub mod pool_switch;
pub mod power;
pub mod proxy;
pub mod schedule;
pub mod science;
#[cfg(feature = "gui")]
pub mod shell;
pub mod store;
pub mod throttle;
pub mod tracker;
#[cfg(feature = "gui")]
pub mod tray;
pub mod update;

pub mod assets {
    include!(concat!(env!("OUT_DIR"), "/ui_files.rs"));

    /// A file of the screens by its path ("index.html").
    pub fn get(path: &str) -> Option<(&'static [u8], &'static str)> {
        FILES.iter().find(|(p, ..)| *p == path).map(|(_, b, m)| (*b, *m))
    }
}

/// The person's Documents folder as Windows names it: it follows a move to OneDrive or to another drive.
#[cfg(windows)]
pub fn documents_dir() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    // FOLDERID_Documents {FDD39AD0-238F-46AF-ADB4-6C85480369C7}
    const DOCUMENTS: Guid = Guid(0xFDD3_9AD0, 0x238F, 0x46AF, [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7]);
    #[link(name = "shell32")]
    extern "system" {
        fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: *mut std::ffi::c_void, path: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoTaskMemFree(p: *mut std::ffi::c_void);
    }
    let mut p: *mut u16 = std::ptr::null_mut();
    // SAFETY: on success the call hands over a text that ends in 0; it is copied, then freed (also after a failure,
    // as the call asks; freeing null does nothing)
    unsafe {
        let ok = SHGetKnownFolderPath(&DOCUMENTS, 0, std::ptr::null_mut(), &mut p) == 0 && !p.is_null();
        let dir = ok.then(|| {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, len)).into()
        });
        CoTaskMemFree(p.cast());
        dir
    }
}

/// Elsewhere the home folder's `Documents` is the one.
#[cfg(not(windows))]
pub fn documents_dir() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var_os("HOME")?).join("Documents"))
}

/// Shows a file in the system's file manager: selected on Windows and macOS, its folder opened on Linux.
pub fn show_in_folder(file: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let r = {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        // Explorer reads its own command line: the quotes go around the path only (a Windows path has none in it)
        let mut select = std::ffi::OsString::from("/select,\"");
        select.push(file);
        select.push("\"");
        std::process::Command::new(std::path::Path::new(&root).join("explorer.exe"))
            .raw_arg(select)
            .spawn()
    };
    #[cfg(not(target_os = "windows"))]
    let r = {
        let exe = browser_opener().ok_or("this PC has no program the wallet knows to open folders with")?;
        let mut c = std::process::Command::new(exe);
        if cfg!(target_os = "macos") {
            c.arg("-R").arg(file);
        } else {
            c.arg(file.parent().unwrap_or(file));
        }
        c.spawn()
    };
    r.map(|_| ()).map_err(|e| format!("cannot open the folder: {e}"))
}

/// Opens one of the app's own https links in the person's browser.
pub fn open_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") || url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
        return Err("not a link the wallet opens".into());
    }
    // by full path: a program started by bare name is looked for in the wallet's own folder first on Windows
    let exe = browser_opener().ok_or("this PC has no program the wallet knows to open links with")?;
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new(exe)
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(not(target_os = "windows"))]
    let r = std::process::Command::new(exe).arg(url).spawn();
    r.map(|_| ()).map_err(|e| format!("cannot open the browser: {e}"))
}

/// The system's own program that opens a link in the browser, by its full path (None: not found).
fn browser_opener() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    let c: Vec<std::path::PathBuf> = {
        let root = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "C:\\Windows".into());
        vec![root.join("System32").join("rundll32.exe")]
    };
    #[cfg(target_os = "macos")]
    let c: Vec<std::path::PathBuf> = vec!["/usr/bin/open".into()];
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let c: Vec<std::path::PathBuf> = [
        "/usr/bin/xdg-open",
        "/bin/xdg-open",
        "/usr/local/bin/xdg-open",
        "/run/current-system/sw/bin/xdg-open",
    ]
    .iter()
    .map(std::path::PathBuf::from)
    .collect();
    c.into_iter().find(|p| p.is_file())
}
