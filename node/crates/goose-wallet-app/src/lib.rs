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
