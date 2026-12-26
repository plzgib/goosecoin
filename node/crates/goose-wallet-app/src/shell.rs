//! The window: one system webview (WebView2 on Windows, WebKitGTK on Linux) showing the screens built
//! into the binary. The page has no network: it is served from the `goose` scheme with a strict
//! content security policy, it may not navigate anywhere else or open windows, and it reaches the
//! wallet only through `window.goose` (UI-CONTRACT.md), which rides the webview's own message
//! channel. Nothing listens on a port for the UI.
//!
//! ```text
//! goosecoin-wallet [--pool URL] [--own-node | --light] [--peer URL]... [--data FOLDER] [--net NET] [--dev-test-net] [--check]
//! ```
//!
//! One app: light mode (no node, the goose pool's node) or its own node, switched in Settings
//! (`own_node`); --own-node and --light set that switch at start.
//!
//! A test node's chain takes the node's --test-param NAME=N and --genesis-time SECONDS too.
//! --check opens the wallet without a window, prints `app.info`, `chain.status` and whether this build
//! updates itself ("updates": "on" only in release builds), and stops.
//! --smoke opens the real window and, once the screens have talked to the wallet, closes it the way the X does
//! (it must hide, the wallet carrying on, as when the tray keeps it), shows it again by the note a second start
//! leaves, and then quits through `app.quit` from the page as the Quit button does: 0 when that closed it, 3 if the
//! screens did not talk within a minute, 4 if app.quit did not close it, 5 if closing did not hide the window,
//! 6 if the note did not bring it back, 7 if another wallet already holds the data folder (nothing was tested). The test that the webview, the screens, the IPC, the tray's close and
//! quitting work here (the tray icon itself needs a desktop with a tray; the smoke test stands in for it).
//!
//! Closing the window keeps the wallet running in the system tray (Settings `keep_in_tray`, on by default; issue
//! #132): mining, science and the node carry on. The icon's Quit (and the Quit button) stops everything. Where no
//! tray can be shown, closing quits. A second start finds the running wallet by the lock file (`instance.rs`) and
//! asks it to show its window instead of starting another.

use std::borrow::Cow;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::http::{header, Request, Response};
use wry::{NewWindowResponse, WebViewBuilder};

use crate::backend::{Backend, Config, Edition};
use crate::tray::{Pick, Tray};

/// On Windows, WebView2 serves the app's own pages under http://goose.<host> (wry's work-around for custom schemes).
/// The host is `localhost`, a name reserved for this machine that can never be a site on the internet (RFC 6761;
/// `.app` is a real top-level domain whose names browsers force to https).
#[cfg(windows)]
const ORIGIN: &str = "http://goose.localhost";
#[cfg(not(windows))]
const ORIGIN: &str = "goose://app";

/// A page of the app itself: the origin exactly, then a path (`http://goose.localhost.example` is not one).
fn own_page(url: &str) -> bool {
    url.strip_prefix(ORIGIN)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
font-src 'self'; connect-src 'none'; media-src 'none'; object-src 'none'; frame-src 'none'; base-uri 'none'; \
form-action 'none'";

/// Runs before the page's own scripts: `window.goose` (UI-CONTRACT.md) and nothing else.
const INIT_JS: &str = r#"(() => {
  const pending = new Map(); const subs = {}; let n = 0;
  const post = (m) => window.ipc.postMessage(m);
  const goose = Object.freeze({
    call(name, args = {}) {
      return new Promise((resolve, reject) => {
        const id = ++n; pending.set(id, [resolve, reject]);
        post(JSON.stringify({ id, name: String(name), args }));
      });
    },
    on(event, fn) { (subs[event] = subs[event] || []).push(fn); },
  });
  const inner = Object.freeze({
    reply(id, a) {
      const p = pending.get(id); if (!p) return; pending.delete(id);
      if (a && a.ok) p[0](a); else { const e = new Error((a && a.error) || 'no answer'); e.code = a && a.code; p[1](e); }
    },
    event(name, data) { (subs[name] || []).forEach((f) => { try { f(data); } catch (e) { console.error(e); } }); },
  });
  Object.defineProperty(window, 'goose', { value: goose, writable: false, configurable: false });
  Object.defineProperty(window, '__goose', { value: inner, writable: false, configurable: false });
})();"#;

enum Ui {
    Js(String),
    /// The window shows again and comes to the front (the tray, or a second start)
    Show,
    /// The window's X, Alt+F4 or the smoke test's stand-in for them
    Close,
    /// After the first close's hint, the window goes to the tray (the number is `shown` at the close: a window
    /// that came back since stays)
    ToTray(u64),
    /// The tray's Quit, or closing where no tray keeps the wallet: quits, but while the key file is gone or damaged (this
    /// wallet then holds the last copy of the key) the window comes up and the screens ask first
    AskQuit,
    /// app.quit was asked: the window goes at once, while mining, science and the node stop behind it
    Hide,
    Quit(i32),
    /// An update is in place and the wallet is idle: quit and start the new program (crate::update)
    Restart,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Start {
    Window,
    Check,
    Smoke,
}

/// What closing the window does.
#[derive(Debug, PartialEq, Eq)]
enum CloseAction {
    /// The window goes to the tray and the wallet runs on
    Hide,
    /// The wallet quits, as Quit does
    Quit,
}

/// Closing hides the window only when the person wants the tray (Settings) and an icon is there to bring it back;
/// without either, closing quits as it always did. The wallet never hides itself with no way back.
fn close_action(keep_in_tray: bool, tray_shows: bool) -> CloseAction {
    if keep_in_tray && tray_shows {
        CloseAction::Hide
    } else {
        CloseAction::Quit
    }
}

/// How long the first close to the tray keeps the window, so that the hint (a toast) can be read.
const HINT_SECONDS: u64 = 5;

fn usage() -> String {
    "usage: goosecoin-wallet [--pool URL] [--own-node | --light] [--peer URL]... [--data FOLDER] [--net NET] [--dev-test-net] [--check | --smoke]\n  \
     a test node's chain: [--test-param NAME=N]... [--genesis-time SECONDS]\n  \
     a test faucet (requires --dev-test-net on goosecoin-3-test): [--faucet-url URL --faucet-address ADDRESS]"
        .to_string()
}

/// The wallet's folder: %APPDATA%\GOOSECOIN\<net> on Windows, else $XDG_DATA_HOME/goosecoin/<net>
/// (~/.local/share/...) for goosecoin-main and its rehearsal network; the goosecoin-3 networks keep
/// GOOSECOIN-3 / goosecoin-3, so a testnet wallet's keys and a mainnet wallet's never share a folder.
/// Its own node keeps its chain in `node/` inside it.
fn default_data(net: &str) -> PathBuf {
    let name = crate::backend::data_folder_name(net);
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(name.to_uppercase()))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
            .map(|d| d.join(name))
    };
    base.unwrap_or_else(|| PathBuf::from(name)).join(net)
}

pub use crate::backend::{LAUNCH_POOL, MAIN_POOL, TEST_NET_GENESIS, TEST_NET_POOL};

/// The network a plain start joins: goosecoin-main once this program has its constants pinned (06 §2, at
/// launch); else goosecoin-3 when that is pinned, the public test network before that.
pub fn default_net() -> &'static str {
    if matches!(goose_rules::pinned::pin_of("goosecoin-main"), Some(goose_rules::pinned::Pinned::Yes(_))) {
        return "goosecoin-main";
    }
    match goose_rules::pinned::pin_of("goosecoin-3") {
        Some(goose_rules::pinned::Pinned::Yes(_)) => "goosecoin-3",
        _ => "goosecoin-3-test",
    }
}

/// A first start has no pool yet; a wallet whose person chose to mine solo keeps no pool. With a settings file that
/// cannot be read nobody knows what was chosen: nothing is filled in here (the wallet shows the default pool and waits
/// for the person, `Settings::unread`), so a file that reads well a moment later keeps its own.
fn no_pool_chosen(data: &std::path::Path) -> bool {
    let s = crate::store::Settings::load(data);
    s.pool_url.is_empty() && !s.solo && s.unread.is_none()
}

/// Fills in the launch network's goose pool (goosecoin-3 or goosecoin-main) for a plain start, unless one was given or chosen before.
fn launch_defaults(cfg: &mut Config) {
    if !matches!(cfg.net.as_str(), "goosecoin-3" | "goosecoin-main") {
        return;
    }
    if cfg.pool_url.is_none() && no_pool_chosen(&cfg.data) {
        cfg.pool_url = crate::backend::default_pool(&cfg.net).map(str::to_string);
    }
}

/// Fills in the public test network for a plain start: its first block time, and its goose pool
/// unless one was given or chosen before (a pool set in Settings is kept).
fn test_net_defaults(cfg: &mut Config) {
    if cfg.net != "goosecoin-3-test" || !cfg.test_params.is_empty() {
        return;
    }
    cfg.genesis_time.get_or_insert(TEST_NET_GENESIS);
    if cfg.pool_url.is_none() && no_pool_chosen(&cfg.data) {
        cfg.pool_url = Some(TEST_NET_POOL.into());
    }
}

fn parse(argv: &[String]) -> Result<(Config, Start, Option<crate::faucet::DevOverride>, Option<String>), String> {
    let mut cfg = Config {
        edition: None,
        data: PathBuf::new(),
        net: default_net().into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: None,
        allow_private_peers: false,
    };
    let (mut data, mut start) = (None, Start::Window);
    let mut run_pool = None;
    let mut dev_test_net = false;
    let mut faucet_url: Option<String> = None;
    let mut faucet_address: Option<String> = None;
    let mut i = 0;
    while i < argv.len() {
        let f = argv[i].as_str();
        let mut val = || -> Result<String, String> {
            i += 1;
            argv.get(i).cloned().ok_or(format!("{f} wants a value"))
        };
        match f {
            "--data" => data = Some(PathBuf::from(val()?)),
            "--net" => cfg.net = val()?,
            "--pool" => run_pool = Some(val()?.trim().trim_end_matches('/').to_string()),
            "--peer" => cfg.peers.push(val()?),
            "--test-param" => cfg.test_params.push(val()?),
            "--genesis-time" => {
                cfg.genesis_time = Some(val()?.parse().map_err(|_| "--genesis-time wants seconds since 1970")?)
            }
            "--faucet-url" => {
                if faucet_url.is_some() {
                    return Err("--faucet-url may be given only once".into());
                }
                faucet_url = Some(val()?);
            }
            "--faucet-address" => {
                if faucet_address.is_some() {
                    return Err("--faucet-address may be given only once".into());
                }
                faucet_address = Some(val()?);
            }
            "--check" => start = Start::Check,
            "--smoke" => start = Start::Smoke,
            "--own-node" => cfg.edition = Some(Edition::Full),
            "--light" => cfg.edition = Some(Edition::Mini),
            "--dev-test-net" => dev_test_net = true,
            "--allow-private-peers" => cfg.allow_private_peers = true,
            "-h" | "--help" => return Err(usage()),
            _ => return Err(format!("unknown flag {f:?}\n{}", usage())),
        }
        i += 1;
    }
    crate::backend::check_net(default_net(), &cfg.net, dev_test_net)?;
    let faucet_override = crate::faucet::validate_dev_override(&cfg.net, dev_test_net, faucet_url, faucet_address)?;
    cfg.data = data.unwrap_or_else(|| default_data(&cfg.net));
    Ok((cfg, start, faucet_override, run_pool))
}

fn restart_args(args: impl IntoIterator<Item = OsString>, keep_pool: bool) -> Vec<OsString> {
    if keep_pool {
        return args.into_iter().collect();
    }
    let mut args = args.into_iter();
    let mut kept = Vec::new();
    while let Some(arg) = args.next() {
        // Match parse's value-taking flags so an option's value is never treated as a flag.
        match arg.to_str() {
            Some("--pool") => {
                args.next();
            }
            Some(
                "--data" | "--net" | "--peer" | "--test-param" | "--genesis-time" | "--faucet-url" | "--faucet-address",
            ) => {
                kept.push(arg);
                kept.extend(args.next());
            }
            _ => kept.push(arg),
        }
    }
    kept
}

fn asset(req: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let r = Response::builder()
        .header(header::CONTENT_SECURITY_POLICY, CSP)
        .header("X-Content-Type-Options", "nosniff")
        .header(header::CACHE_CONTROL, "no-store");
    match (req.method() == "GET", crate::assets::get(path)) {
        (true, Some((bytes, mime))) => r.header(header::CONTENT_TYPE, mime).body(Cow::Borrowed(bytes)),
        _ => r
            .status(404)
            .header(header::CONTENT_TYPE, "text/plain")
            .body(Cow::Borrowed(&b"not found"[..])),
    }
    .unwrap()
}

fn js_call(f: &str, a: &Value, b: &Value) -> String {
    format!("window.__goose && window.__goose.{f}({a}, {b});")
}

/// Says why the wallet cannot start and gives the exit code for it, 2. The data folder is let go first, so a start
/// made while the message waits is a wallet of its own. On Windows a person who opened the wallet gets a message
/// box as well: a window program started from Explorer has no console to print on. Never for --check or --smoke,
/// where nobody is there to click it away.
fn cannot_start(why: &str, person: bool) -> i32 {
    crate::instance::release();
    eprintln!("the wallet cannot start: {why}");
    if person {
        #[cfg(windows)]
        {
            #[link(name = "user32")]
            extern "system" {
                fn MessageBoxW(owner: *mut std::ffi::c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
            }
            let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
            let (text, title) = (wide(&format!("The wallet cannot start: {why}")), wide("GOOSE"));
            // SAFETY: both texts end in 0 and live until the call is back (0x10: the error icon, an OK button)
            unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), 0x10) };
        }
    }
    2
}

pub fn main() -> i32 {
    // WebKitGTK 2.52 and later can draw round shapes in the pictures as diamonds; without multisampling they are round
    // (#159). Set before any thread starts; a person's own choice stays.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_SKIA_MSAA_SAMPLE_COUNT").is_none() {
        std::env::set_var("WEBKIT_SKIA_MSAA_SAMPLE_COUNT", "0");
    }
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let (mut cfg, start, faucet_override, run_pool) = match parse(&argv) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    test_net_defaults(&mut cfg);
    launch_defaults(&mut cfg);
    // one wallet on a data folder: a wallet in the tray is shown instead of a second one being started
    if start != Start::Check {
        // another wallet holding the folder is asked to show its window (a wallet that is just quitting is waited
        // for, longer than a slow quit takes, then this start takes the folder: instance.rs)
        match crate::instance::claim_or_ask(&cfg.data, Duration::from_secs(20)) {
            Ok(crate::instance::Claim::Mine) => {}
            Ok(crate::instance::Claim::Running) => {
                println!("the wallet is already running: its window is being shown");
                // a smoke test that opened no window of its own has tested nothing: not a pass
                return if start == Start::Smoke { 7 } else { 0 };
            }
            Err(e) => return cannot_start(&e, start == Start::Window),
        }
    }
    // --check writes no setting
    let opened = Backend::open_with_run_pool(cfg, start != Start::Check, faucet_override, run_pool);
    let backend = match opened {
        Ok(b) => b,
        Err(e) => return cannot_start(&e, start == Start::Window),
    };
    if start == Start::Check {
        let info = backend.call("app.info", &json!({}));
        let chain = backend.call("chain.status", &json!({}));
        println!(
            "{}",
            json!({"app": info, "chain": chain, "ui_files": crate::assets::FILES.len(),
                   "updates": if crate::update::enabled() { "on" } else { "off" }})
        );
        // a look changes no setting: no science stop, settings.json not written
        backend.stop_engines();
        return 0;
    }
    run(backend, start == Start::Smoke)
}

/// The goose for the title bar and task bar: raw 64x64 RGBA pixels (node/tools/make_icons.py makes them).
const ICON_64: &[u8] = include_bytes!("../icons/icon-64.rgba");

/// The wallet ends: the window goes, the wallet closes (science stops, settings saved), and the program
/// ends at once. The web view is not taken apart piece by piece on the way out: on Linux that teardown
/// once ended in a "double free" message (WSL, 12-02), and nothing in it needs keeping.
///
/// The tray icon goes first, so that it is not left behind (Windows keeps a dead icon until the mouse passes over it).
fn leave(window: &tao::window::Window, backend: &Backend, tray: &mut Option<Tray>, code: i32) -> ! {
    crate::instance::mark_quitting();
    window.set_visible(false);
    drop(tray.take());
    backend.close();
    std::process::exit(code)
}

/// A crash of the window's own thread still stops the science client, as quitting does (a crash of a
/// call or of the tick is caught where it happens and the wallet keeps going). Once the window is up (the flag
/// this gives back, set by `run`) it is no quit: the next start turns nothing on by itself
/// (`Backend::close_after_crash`, #158). Before that it is a start that failed (no display to open a window on),
/// and it ends as the other failed starts do.
fn stop_science_on_crash(backend: &Arc<Backend>) -> Arc<std::sync::atomic::AtomicBool> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (b, up) = (backend.clone(), Arc::new(AtomicBool::new(false)));
    let (done, shown) = (AtomicBool::new(false), up.clone());
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        if std::thread::current().name() == Some("main") && !done.swap(true, Ordering::SeqCst) {
            if shown.load(Ordering::SeqCst) {
                b.close_after_crash();
            } else {
                b.close();
            }
        }
    }));
    up
}

/// A stop signal or a log-off ends the wallet as Quit does: science stops, settings are saved.
fn stop_science_on_signal(backend: &Arc<Backend>) {
    crate::ending::install();
    let b = backend.clone();
    let _ = std::thread::Builder::new().name("ending".into()).spawn(move || loop {
        if crate::ending::asked() {
            b.close();
            crate::ending::end_now(143);
        }
        std::thread::sleep(Duration::from_millis(100));
    });
}

fn run(backend: Arc<Backend>, smoke: bool) -> i32 {
    let window_up = stop_science_on_crash(&backend);
    stop_science_on_signal(&backend);
    let event_loop = EventLoopBuilder::<Ui>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    // the version is in the title bar, so a person sees it without opening Settings
    let title = format!("GOOSE {}", crate::backend::VERSION);
    let window = match WindowBuilder::new()
        .with_title(title)
        .with_inner_size(tao::dpi::LogicalSize::new(1100.0, 720.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(380.0, 560.0))
        .with_window_icon(tao::window::Icon::from_rgba(ICON_64.to_vec(), 64, 64).ok())
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            backend.close();
            return cannot_start(&format!("its window did not open ({e})"), !smoke);
        }
    };
    let b = backend.clone();
    let p = proxy.clone();
    let talked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let t = talked.clone();
    // the web view keeps its own files (Windows: WebView2's cache) in the wallet's data folder, not beside
    // the program, so removing the program leaves nothing behind and two wallets never share one
    let mut web_ctx = wry::WebContext::new(Some(backend.cfg.data.join("webview")));
    let builder = WebViewBuilder::new_with_web_context(&mut web_ctx)
        .with_custom_protocol("goose".into(), |_id, req| asset(req))
        .with_initialization_script(INIT_JS)
        .with_ipc_handler(move |req: Request<String>| {
            // only the app's own page talks to the wallet
            if !own_page(&req.uri().to_string()) {
                return;
            }
            let Ok(m) = serde_json::from_str::<Value>(req.body()) else {
                return;
            };
            let (Some(id), Some(name)) = (
                m.get("id").and_then(Value::as_u64),
                m.get("name").and_then(Value::as_str),
            ) else {
                return;
            };
            t.store(true, std::sync::atomic::Ordering::SeqCst);
            let (name, args) = (name.to_string(), m.get("args").cloned().unwrap_or(json!({})));
            let (b, p) = (b.clone(), p.clone());
            if name == "app.quit" {
                // a start from here on opens a wallet of its own, once this one has ended (instance.rs)
                crate::instance::mark_quitting();
                let _ = p.send_event(Ui::Hide);
            }
            let _ = std::thread::Builder::new().name("call".into()).spawn(move || {
                let a = b.call(&name, &args);
                let _ = p.send_event(Ui::Js(js_call("reply", &json!(id), &a)));
                if name == "app.quit" {
                    let _ = p.send_event(Ui::Quit(0));
                }
            });
        })
        .with_navigation_handler(|url| own_page(&url))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_devtools(cfg!(debug_assertions))
        .with_url(format!("{ORIGIN}/index.html"));
    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("tao makes a box"))
    };
    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(&window);
    let webview = match webview {
        Ok(w) => w,
        Err(e) => {
            window.set_visible(false); // no empty window stays behind the message
            backend.close();
            // Windows 10 can be without its web view (Windows 11 has it built in)
            let needs = if cfg!(windows) {
                ". If this PC has no Microsoft Edge WebView2 Runtime, install it from Microsoft, then open the wallet"
            } else {
                ""
            };
            return cannot_start(&format!("its web view did not open{needs} ({e})"), !smoke);
        }
    };
    window_up.store(true, std::sync::atomic::Ordering::SeqCst);
    // GPU science on a thread of its own, so that a slow tick never holds it
    backend.start_science();
    // a second start leaves a note in the data folder (instance.rs): the window shows again, whether it is in the
    // tray or only behind other windows
    let (p, data) = (proxy.clone(), backend.cfg.data.clone());
    let _ = std::thread::Builder::new().name("show".into()).spawn(move || loop {
        if crate::instance::take_request(&data) && p.send_event(Ui::Show).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    });
    // whether the window is on the screen (the smoke test looks)
    let visible = Arc::new(std::sync::atomic::AtomicBool::new(true));
    // the tick: balance, blocks, sends that landed, mining, as events for the screens
    let (b, p) = (backend.clone(), proxy.clone());
    let _ = std::thread::Builder::new().name("tick".into()).spawn(move || loop {
        b.tick();
        for (name, data) in b.take_events() {
            if p.send_event(Ui::Js(js_call("event", &json!(name), &data))).is_err() {
                return;
            }
            // a move of the science pay that a locked wallet cannot cancel (said once for each): only the person can
            // act, so the unlock screen comes up, also from the tray
            if !smoke && name == "science_move" && data["locked"] == true {
                let _ = p.send_event(Ui::Show);
            }
        }
        // a new version is in place and no send is on its way: restart into it (never in --smoke)
        if !smoke && b.restart_due() {
            let _ = p.send_event(Ui::Restart);
        }
        std::thread::sleep(Duration::from_secs(3));
    });
    if smoke {
        let (p, visible, data) = (proxy.clone(), visible.clone(), backend.cfg.data.clone());
        let _ = std::thread::Builder::new().name("smoke".into()).spawn(move || {
            for _ in 0..600 {
                if talked.load(std::sync::atomic::Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_secs(2)); // the screens finish drawing
                    println!("the window opened and its screens talk to the wallet");
                    // the X: the window goes to the tray and the wallet runs on; the note a second start leaves
                    // brings it back (a smoke test has no tray host to click, so it stands in for one)
                    let on_screen = |want: bool, secs: u64| {
                        (0..secs * 10).any(|_| {
                            std::thread::sleep(Duration::from_millis(100));
                            visible.load(std::sync::atomic::Ordering::SeqCst) == want
                        })
                    };
                    let _ = p.send_event(Ui::Close);
                    if !on_screen(false, HINT_SECONDS + 10) {
                        eprintln!("closing the window did not hide it");
                        let _ = p.send_event(Ui::Quit(5));
                        return;
                    }
                    println!("closing the window hid it and the wallet ran on");
                    let _ = crate::instance::ask_to_show(&data);
                    if !on_screen(true, 10) {
                        eprintln!("the note of a second start did not show the window");
                        let _ = p.send_event(Ui::Quit(6));
                        return;
                    }
                    println!("a second start showed the window again");
                    // quit the way the Quit button does (app.quit through the page): the window must close
                    let _ = p.send_event(Ui::Js("window.goose.call('app.quit')".into()));
                    std::thread::sleep(Duration::from_secs(20));
                    eprintln!("app.quit from the page did not close the wallet within 20 s");
                    let _ = p.send_event(Ui::Quit(4));
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            eprintln!("the window's screens did not talk to the wallet within a minute");
            let _ = p.send_event(Ui::Quit(3));
        });
    }
    // the tray icon shows while the window is in the tray (made at the close, taken away when the window is back)
    let mut tray: Option<Tray> = None;
    let mut shown = 0u64; // counts the window's comings and goings
    // macOS: the menu bar (Quit with Cmd+Q, copy and paste), made when the loop starts and kept while it runs
    #[cfg(target_os = "macos")]
    let mut menu_bar = None;
    event_loop.run(move |event, _, flow| {
        let _ = &web_ctx; // lives as long as the web view
        #[cfg(target_os = "macos")]
        let _ = &menu_bar; // lives as long as the loop
        *flow = ControlFlow::Wait;
        match event {
            #[cfg(target_os = "macos")]
            Event::NewEvents(tao::event::StartCause::Init) => {
                let quit = crate::tray::sender(proxy.clone(), |p| match p {
                    Pick::Open => Ui::Show,
                    Pick::Quit => Ui::AskQuit,
                });
                menu_bar = crate::tray::mac_menu_bar(crate::backend::VERSION, quit);
            }
            // macOS: a click on the Dock icon (or opening the app again) shows the window, wherever it is
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => {
                let _ = proxy.send_event(Ui::Show);
            }
            Event::UserEvent(Ui::Js(js)) => {
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(Ui::Hide) => window.set_visible(false),
            Event::UserEvent(Ui::Show) => {
                shown += 1;
                window.set_visible(true);
                window.set_minimized(false);
                window.set_focus();
                visible.store(true, std::sync::atomic::Ordering::SeqCst);
                drop(tray.take());
            }
            Event::UserEvent(Ui::ToTray(n)) => {
                if n == shown {
                    window.set_visible(false);
                    visible.store(false, std::sync::atomic::Ordering::SeqCst);
                }
            }
            // the update's restart: mining and science noted (restart.json) and stopped as a quit stops them,
            // then the new program starts with the restart arguments and carries on where this one was (its window
            // is shown, as at any start; the folder is let go first so it is not taken for a second wallet)
            Event::UserEvent(Ui::Restart) => {
                // a send that began since the tick looked goes first (a later tick asks again); none begins from here on
                let Some(_no_send) = backend.restart_hold() else { return };
                window.set_visible(false);
                drop(tray.take());
                let program = backend.restart_program();
                let args = restart_args(std::env::args_os().skip(1), backend.keep_run_pool_on_restart());
                backend.close_for_restart();
                crate::instance::release();
                if let Some(p) = program {
                    // an antivirus scanning the fresh file, or a "text file busy", can hold it for a moment: a few
                    // tries; then the old program goes back and starts instead (idea from SidGrip, PR #74)
                    let start = || std::process::Command::new(&p).args(&args).spawn();
                    let mut r = start();
                    for wait in [1, 2, 4] {
                        if r.is_ok() {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_secs(wait));
                        r = start();
                    }
                    if let Err(e) = r {
                        if backend.put_back_after_failed_start() {
                            eprintln!("the new version did not start ({e}): the previous version is back");
                            if let Err(e) = start() {
                                eprintln!("the previous version did not start either ({e}): open the wallet again");
                            }
                        } else {
                            eprintln!("the new version did not start ({e}): open the wallet again");
                        }
                    }
                }
                std::process::exit(0);
            }
            Event::UserEvent(Ui::AskQuit) => {
                if !backend.key_at_risk() {
                    let _ = proxy.send_event(Ui::Quit(0));
                    return;
                }
                let _ = proxy.send_event(Ui::Show);
                let _ = proxy.send_event(Ui::Js(js_call("event", &json!("key_file"), &backend.key_file_quit_event())));
            }
            // app.quit (the wallet is closed already; closing twice is harmless), the tray's Quit or the smoke test
            Event::UserEvent(Ui::Quit(code)) => {
                if smoke {
                    println!("the title bar reads: {}", window.title());
                }
                if code == 0 {
                    backend.quit_ok(); // chosen by the person; the error exits (3 to 6) are not
                }
                *flow = ControlFlow::ExitWithCode(code);
                leave(&window, &backend, &mut tray, code);
            }
            // the X or Alt+F4: the window goes to the tray when the person wants that and an icon is there to bring
            // it back; otherwise the wallet quits as it always did
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            }
            | Event::UserEvent(Ui::Close) => {
                let keep = backend.keep_in_tray();
                if keep && tray.is_none() {
                    let pick = crate::tray::sender(proxy.clone(), |p| match p {
                        Pick::Open => Ui::Show,
                        Pick::Quit => Ui::AskQuit,
                    });
                    tray = Tray::open(ICON_64, &backend.cfg.data.join("tray"), &backend.language(), pick);
                }
                // a smoke test may have no tray host: it stands in for one, to try the window's side
                let shows = tray.as_ref().is_some_and(Tray::shows) || (smoke && keep);
                match close_action(keep, shows) {
                    CloseAction::Hide => {
                        shown += 1;
                        if backend.tray_hint_due() {
                            // the first time: the toast says the wallet is still running and how to quit it, and
                            // the window stays a few seconds to be read
                            let _ = webview.evaluate_script(&js_call("event", &json!("tray"), &json!({"first": true})));
                            let (p, n) = (proxy.clone(), shown);
                            let _ = std::thread::Builder::new().name("to-tray".into()).spawn(move || {
                                std::thread::sleep(Duration::from_secs(HINT_SECONDS));
                                let _ = p.send_event(Ui::ToTray(n));
                            });
                        } else {
                            window.set_visible(false);
                            visible.store(false, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                    CloseAction::Quit if backend.key_at_risk() => {
                        let _ = proxy.send_event(Ui::AskQuit);
                    }
                    CloseAction::Quit => {
                        *flow = ControlFlow::Exit;
                        backend.quit_ok();
                        leave(&window, &backend, &mut tray, 0);
                    }
                }
            }
            // Windows log-off, sign-out, shutdown and restart: a window program gets no console event for
            // them. Windows sends WM_ENDSESSION, tao hands it on as LoopDestroyed and ends the program as soon
            // as this returns, so science is stopped here, on this thread, before that (`Backend::close` is
            // done within a few seconds).
            Event::LoopDestroyed => backend.close(),
            _ => {}
        }
    })
}

#[cfg(test)]
mod close_tests {
    use super::*;

    #[test]
    fn closing_hides_the_window_only_when_the_person_wants_it_and_an_icon_can_bring_it_back() {
        assert_eq!(close_action(true, true), CloseAction::Hide);
        assert_eq!(close_action(false, true), CloseAction::Quit, "Settings says quit");
        assert_eq!(
            close_action(true, false),
            CloseAction::Quit,
            "no tray to show: never hide with no way back"
        );
        assert_eq!(close_action(false, false), CloseAction::Quit);
    }
}

#[cfg(test)]
mod pool_default_tests {
    use super::*;

    #[test]
    fn restart_args_remove_pool_pairs_without_treating_values_as_flags() {
        let args = ["--peer", "--pool", "--pool", "--pool", "--pool", "", "--data", "folder", "--smoke"]
            .map(OsString::from);
        let kept = ["--peer", "--pool", "--data", "folder", "--smoke"].map(OsString::from);
        assert_eq!(restart_args(args.clone(), false), kept);
        assert_eq!(restart_args(args.clone(), true), args);
    }

    #[test]
    fn restart_keeps_the_pool_only_while_the_own_node_uses_the_override() {
        const A: &str = "http://127.0.0.1:9";
        const B: &str = "http://localhost:9";
        const C: &str = "http://127.0.0.2:9";
        for (tag, change, saved_pool) in [
            ("settings", json!({"pool_url": C}), C),
            ("switch", json!({"own_node": false}), B),
        ] {
            let dir = std::env::temp_dir().join(format!("goose-shell-restart-{tag}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let settings = json!({"own_node": true, "pool_url": A});
            std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
            let cfg = |edition| Config {
                edition,
                data: dir.clone(),
                net: "goosecoin-3-test".into(),
                test_params: vec![],
                genesis_time: None,
                peers: vec![A.into()],
                pool_url: None,
                allow_private_peers: false,
            };
            let original = ["--peer", A, "--pool", B].map(OsString::from);
            let b = Backend::open_with_run_pool(cfg(None), true, None, Some(B.into())).unwrap();
            b.set_science_port(9);
            let args = || restart_args(original.clone(), b.keep_run_pool_on_restart());
            assert_eq!(args(), original);
            let changed = b.call("settings.set", &change);
            assert_eq!(changed["ok"], true, "{changed}");
            assert_eq!(args(), ["--peer", A].map(OsString::from));
            b.close();
            assert_eq!(crate::store::Settings::load(&dir).pool_url, saved_pool);

            let light = Backend::open_with_run_pool(cfg(Some(Edition::Mini)), true, None, Some(B.into())).unwrap();
            light.set_science_port(9);
            assert_eq!(restart_args(original, light.keep_run_pool_on_restart()), ["--peer", A].map(OsString::from));
            light.close();
            assert_eq!(crate::store::Settings::load(&dir).pool_url, B);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn the_run_pool_flag_leaves_the_first_starts_default_saved() {
        const RUN: &str = "http://127.0.0.1:9";
        for net in ["goosecoin-3-test", "goosecoin-main"] {
            for with_flag in [false, true] {
                let dir =
                    std::env::temp_dir().join(format!("goose-shell-pool-{net}-{with_flag}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                let args: Vec<String> = ["--net", net, "--dev-test-net", "--own-node", "--peer", RUN, "--data"]
                    .into_iter()
                    .map(str::to_string)
                    .chain([dir.to_str().unwrap().to_string()])
                    .collect();
                let mut first = args.clone();
                if with_flag {
                    first.extend(["--pool".into(), RUN.into()]);
                }
                let default = crate::backend::default_pool(net).unwrap();
                for (argv, expected_pool) in [(first, with_flag.then_some(RUN)), (args, None)] {
                    let (mut cfg, _, faucet, run_pool) = parse(&argv).unwrap();
                    assert_eq!(cfg.pool_url, None);
                    assert_eq!(run_pool.as_deref(), expected_pool);
                    test_net_defaults(&mut cfg);
                    launch_defaults(&mut cfg);
                    let b = Backend::open_with_run_pool(cfg, true, faucet, run_pool).unwrap();
                    b.set_science_port(9);
                    assert_eq!(
                        b.call("settings.get", &json!({}))["pool_url"],
                        expected_pool.unwrap_or(default)
                    );
                    assert_eq!(crate::store::Settings::load(&dir).pool_url, default);
                    b.close();
                }
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn the_default_pool_fills_in_on_a_first_start_but_not_after_mining_solo() {
        let dir = std::env::temp_dir().join(format!("goose-shell-solo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mk = |data: &std::path::Path| Config {
            edition: None,
            data: data.to_path_buf(),
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec![],
            pool_url: None,
            allow_private_peers: false,
        };
        let mut first = mk(&dir);
        test_net_defaults(&mut first);
        assert_eq!(first.pool_url.as_deref(), Some(TEST_NET_POOL));
        let mut s = crate::store::Settings::load(&dir);
        s.solo = true;
        s.save(&dir).unwrap();
        let mut again = mk(&dir);
        test_net_defaults(&mut again);
        assert_eq!(again.pool_url, None);
        // a file that cannot be read says nothing about the choice: no pool is given on its behalf
        std::fs::write(dir.join("settings.json"), "{").unwrap();
        for net in ["goosecoin-3-test", "goosecoin-main"] {
            let mut bad = Config { net: net.into(), ..mk(&dir) };
            test_net_defaults(&mut bad);
            launch_defaults(&mut bad);
            assert_eq!(bad.pool_url, None, "{net}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod origin_tests {
    use super::*;

    #[test]
    fn only_the_apps_own_origin_is_its_page() {
        assert!(own_page(ORIGIN));
        assert!(own_page(&format!("{ORIGIN}/index.html")));
        assert!(!own_page(&format!("{ORIGIN}.example/index.html")));
        assert!(!own_page(&format!("{ORIGIN}:8080/index.html")));
        assert!(!own_page("https://goose.app/index.html"));
        assert!(!own_page("http://goose.app/index.html"));
    }

    #[test]
    fn faucet_cli_override_guards_release_networks_and_malformed_flags() {
        let addr = goose_wallet::addr::encode(&[7u8; 32]);
        let s = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // Mainnet refuses override even with --dev-test-net.
        assert!(parse(&s(&[
            "--net", "goosecoin-main", "--dev-test-net",
            "--faucet-url", "http://127.0.0.1:8787", "--faucet-address", &addr
        ])).is_err());
        // goosecoin-3 refuses override even with --dev-test-net.
        assert!(parse(&s(&[
            "--net", "goosecoin-3", "--dev-test-net",
            "--faucet-url", "http://127.0.0.1:8787", "--faucet-address", &addr
        ])).is_err());
        // Missing pair or missing --dev-test-net is refused.
        assert!(parse(&s(&[
            "--net", "goosecoin-3-test", "--dev-test-net",
            "--faucet-url", "http://127.0.0.1:8787"
        ])).is_err());
        assert!(parse(&s(&[
            "--net", "goosecoin-3-test",
            "--faucet-url", "http://127.0.0.1:8787", "--faucet-address", &addr
        ])).is_err());
        // Duplicate flag is refused.
        assert!(parse(&s(&[
            "--net", "goosecoin-3-test", "--dev-test-net",
            "--faucet-url", "http://127.0.0.1:8787", "--faucet-url", "http://127.0.0.1:8788",
            "--faucet-address", &addr
        ])).is_err());
        // Complete valid test-net override succeeds.
        let (cfg, _, ov, _) = parse(&s(&[
            "--net", "goosecoin-3-test", "--dev-test-net",
            "--faucet-url", "http://127.0.0.1:8787", "--faucet-address", &addr
        ])).unwrap();
        assert_eq!(cfg.net, "goosecoin-3-test");
        assert_eq!(ov.unwrap().address, addr);
    }
}
