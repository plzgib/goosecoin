//! GPU science (Kessler@Home, team 79) as the person set it. The wallet drives one BOINC client:
//!
//! - the client the wallet runs as its own (`bundle.rs`; "bundled" in the code and in `science.status`): on
//!   Windows the one that comes with the wallet, on Linux the one the distribution installed
//!   (`/usr/bin/boinc`), used as a program in a folder of its own and never as the service. The wallet starts it
//!   only while science is on or paused (or the person signs in or out),
//!   and stops it when science is turned off and when the wallet quits; if the wallet dies it ends too. The
//!   wallet talks to it directly on its own control port (BOINC's GUI RPC, 127.0.0.1:31428, mainnet 31429, +10 inside WSL) with the password it
//!   gave this start of the client (held in memory, never read from a file). A client the wallet cannot talk to,
//!   or that keeps refusing a stop, is ended: science the wallet cannot pause must not run;
//! - else (Linux without a distribution client, or without `setpriv` to tie it to the wallet; a build without
//!   the bundle) the BOINC already on this PC (127.0.0.1:31416), which it never installs, starts, attaches or
//!   stops, through BOINC's own command-line tool `boinccmd` (which finds that BOINC's password by itself).
//!
//! Either way it never starts science behind the person's back:
//!
//! - "off", "paused", on battery (when that setting is on), or the GPU above its temperature limit:
//!   the wallet asks BOINC for GPU "never", and asks again whenever BOINC shows the GPU allowed. Off and
//!   paused are a lasting "never", sent whenever BOINC's lasting mode is not "never" (a timed hold in force
//!   is not a stop). Battery and heat are a 90-second hold, renewed at every look, and never sent over a
//!   stop of the person's own that lasts longer (BOINC keeps one temporary mode: a hold would replace a
//!   "Snooze GPU" with 90 seconds).
//! - The look runs on a thread and timer of its own (`Backend::start_science`), apart from the network.
//! - "on" and nothing holds it: the wallet gives BOINC back GPU "auto" only where the wallet itself
//!   stopped it (or the person just turned science on in the wallet). A stop made in BOINC Manager,
//!   or BOINC's own setting found at the first start, is left alone.
//! - Quitting the wallet asks BOINC for GPU "never" until changed: science stops when the wallet stops and
//!   stays stopped, and the next start reads "off" until the person turns science on. This holds for a BOINC
//!   the person installed too, even if they never used science in the wallet (g's choice, 12-03): BOINC's GPU
//!   mode is the same for every project, so its GPU work stops until they turn science on in the wallet or
//!   change it in BOINC Manager.
//! - A wallet that ended without a quit (a crash, a kill, a power cut) could not send that "never". The next
//!   start finds the mark of a running wallet in the settings and reads "off" all the same (#158,
//!   `Backend::open`; a pause in force reads "paused" and is left to run out): a BOINC that ran on is stopped
//!   at the first look, and the wallet's own client, which ended with the wallet, is not started (for a pause
//!   in force it is, with its GPU held, as at any start).
//!
//! Science runs on the GPU only. On the wallet's own client the CPU mode is NOT "never": in BOINC (8.2.11
//! `CLIENT_STATE::check_suspend_processing`) CPU "never" suspends every task, the GPU's too, and BOINC looks at
//! the GPU mode only when the CPU is free. So the CPU mode is "auto", BOINC may use one CPU core (to feed the
//! GPU; `bundle.rs`), and every task that would compute on the CPU is ended (`Watch::cpu_guard`): at a start of
//! the client before the CPU mode leaves "never" (set first, and also left when it quits), later at the next
//! look. Each one ended counts at Kessler as a failed task; if Kessler keeps sending them the screen asks the
//! person to turn the CPU off in their Kessler account. A BOINC the person installed is never changed this way:
//! its tasks are its own.
//!
//! The wallet never reads a BOINC password file, its own client's or any other BOINC's. All it sees is what
//! BOINC answers, and it passes none of BOINC's own words on (its errors are fixed words). No network, no
//! other program.

use crate::bundle::{self, Bundle, Proc};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub const PORT: u16 = 31416;
/// How often the wallet looks at BOINC and the GPU's temperature (off or paused: no temperature is read; off, a BOINC the person installed is looked at only until it took the stop).
pub const EVERY: Duration = Duration::from_secs(10);
/// Back under the limit by this much before science may run again (no flapping at the line).
pub const COOL_C: u64 = 5;
const REPLY_MAX: usize = 4 << 20;
/// What `boinccmd` is made to say when nothing answers on BOINC's control port.
const NOT_RUNNING: &str = "BOINC is not running";
/// The most time one call to BOINC may take in all, however slowly it answers: the screen, the tick and
/// quitting never wait longer. `boinccmd` is stopped when this is up.
const CALL_BUDGET: Duration = Duration::from_secs(8);
/// The most one call may take while the wallet quits. Quitting stops science first and must be done within the
/// few seconds Windows gives a program at log-off and shutdown: three calls at most (`Watch::stop`).
const STOP_BUDGET: Duration = Duration::from_millis(1100);
/// How long the wallet waits for its own client to leave at quit before it ends it.
const STOP_WAIT: Duration = Duration::from_millis(500);
/// A hold for battery or heat lasts this long in BOINC and is renewed at every look. If the wallet is
/// killed, BOINC lets go of the hold by itself; the person's own stops (off, pause, quit) are "until changed".
const HOLD_SECONDS: u64 = 90;
/// How long the bundled client may stay silent before the wallet ends it, once it has answered (it stopped
/// answering), and at any time while science is paused or held: science the wallet cannot pause must not run.
pub const START_WAIT: Duration = Duration::from_secs(60);
/// How long a client just started may take to answer for the first time while science is on (or a sign-in needs
/// it), as long as its process runs (#85). BOINC 8.2.11 looks into every WSL distro before it answers: 65 seconds
/// were measured with 7 distros, and a 60-second limit ended such a client again and again.
pub const FIRST_WAIT: Duration = Duration::from_secs(300);
/// How long the wallet's own client may take to leave once it is asked to, before it is ended.
pub(crate) const LEAVE_WAIT: Duration = Duration::from_secs(30);
/// After the wallet had to end its client (it never answered, or closed at once), it is not started again by
/// itself for this long; the person turning science on (or a sign-in) tries again at once.
const RETRY_AFTER: Duration = Duration::from_secs(300);
/// The end of one message on BOINC's control port.
const END: u8 = 3;

// ------------------------------------------------------------------ MD5 (BOINC's RPC login uses it)

/// MD5 (RFC 1321), only for BOINC's local RPC login (md5(nonce + password)); nothing else uses it.
pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
        14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15,
        21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64).map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32).collect();
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut m = Zeroizing::new(data.to_vec());
    let bits = (data.len() as u64).wrapping_mul(8);
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&bits.to_le_bytes());
    for chunk in m.chunks(64) {
        let w: Vec<u32> = chunk.chunks(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(w[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    [a0, b0, c0, d0].iter().flat_map(|x| x.to_le_bytes()).map(|b| format!("{b:02x}")).collect()
}

// ------------------------------------------------------------------ BOINC's control port, as XML

/// The text of `<name>…</name>`, the first one in `xml`.
pub fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let i = xml.find(&open)? + open.len();
    let j = xml[i..].find(&format!("</{name}>"))? + i;
    Some(xml[i..j].trim())
}

/// Every `<name>…</name>` block in `xml`.
pub fn blocks<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    let mut out = vec![];
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let body = &rest[i + open.len()..];
        let Some(j) = body.find(&close) else { break };
        out.push(&body[..j]);
        rest = &body[j + close.len()..];
    }
    out
}

/// Text made safe to put between XML tags.
fn esc(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// XML text back to plain text (the five named entities).
fn unesc(t: &str) -> String {
    t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// BOINC's own words for a run mode in its control requests.
fn mode_tag(mode: &str) -> Result<&'static str, String> {
    match mode {
        "always" => Ok("always"),
        "auto" => Ok("auto"),
        "never" => Ok("never"),
        _ => Err("not a BOINC run mode".into()),
    }
}

// ------------------------------------------------------------------ BOINC

/// BOINC's data folders (where `boinccmd` finds its own login when started there).
fn boinc_dirs() -> Vec<PathBuf> {
    let mut d = vec![];
    if cfg!(windows) {
        let pd = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        d.push(pd.join("BOINC"));
    } else {
        d.push(PathBuf::from("/var/lib/boinc-client"));
        d.push(PathBuf::from("/var/lib/boinc"));
        if let Some(h) = std::env::var_os("HOME") {
            d.push(PathBuf::from(h).join("BOINC"));
        }
    }
    d
}

/// The first data folder that BOINC has set up (it holds `client_state.xml`), if any. Only the folder's
/// name is used: nothing in it is opened.
fn boinc_dir(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().find(|d| d.join("client_state.xml").exists()).cloned()
}

/// The Kessler@Home account file of a BOINC installed on this PC, if one is there and this account may open it
/// (the file is only opened, not read: its key is read later, and only after the person said yes). A BOINC
/// service on Linux usually keeps it where only its own account can read it: then there is none here.
pub fn installed_account_file(other_dirs: Option<&[PathBuf]>) -> Option<PathBuf> {
    match other_dirs {
        Some(d) => installed_account_file_in(d),
        None => installed_account_file_in(&boinc_dirs()),
    }
}

fn installed_account_file_in(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        .map(|d| d.join(format!("account_{}.xml", crate::kessler::HOST)))
        // a plain file only (never a link, a pipe or a device: opening one of those could wait for ever), then
        // one this account may open
        .find(|f| std::fs::symlink_metadata(f).is_ok_and(|m| m.file_type().is_file()) && std::fs::File::open(f).is_ok())
}

/// `boinccmd` by its full path only (a bare name would also find a program of that name in the wallet's
/// folder).
fn boinccmd_exe() -> Option<PathBuf> {
    let c: Vec<PathBuf> = if cfg!(windows) {
        let pf = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        vec![pf.join("BOINC").join("boinccmd.exe"), PathBuf::from(r"C:\Program Files\BOINC\boinccmd.exe")]
    } else {
        vec![PathBuf::from("/usr/bin/boinccmd"), PathBuf::from("/usr/local/bin/boinccmd")]
    };
    c.into_iter().find(|e| e.is_file())
}

/// How the wallet reaches a BOINC client.
enum Via {
    /// BOINC's own `boinccmd` (a BOINC the person installed), started in BOINC's data folder.
    Cmd { exe: PathBuf, dir: Option<PathBuf> },
    /// The control port, spoken directly, with the password the wallet gave its own client.
    Port { addr: SocketAddr, password: Arc<Zeroizing<String>> },
}

/// A BOINC client the wallet talks to.
pub struct Boinc {
    via: Via,
    port: u16,
    /// The most one call may take in all.
    budget: Duration,
    /// Set when the wallet quits: a call in progress gives up at once, and no new one is made (`Watch::abort`).
    abort: Option<Arc<AtomicBool>>,
}

impl Boinc {
    /// The BOINC installed on this PC, through its `boinccmd`. `exe`: another `boinccmd` than the one
    /// installed (tests).
    pub fn new(port: u16, exe: Option<&Path>) -> Result<Boinc, String> {
        Self::open(port, exe, &boinc_dirs())
    }

    fn open(port: u16, exe: Option<&Path>, dirs: &[PathBuf]) -> Result<Boinc, String> {
        let exe = match exe {
            Some(e) => e.to_path_buf(),
            None => boinccmd_exe().ok_or("BOINC's own tool (boinccmd) was not found on this PC")?,
        };
        Ok(Boinc { via: Via::Cmd { exe, dir: boinc_dir(dirs) }, port, budget: CALL_BUDGET, abort: None })
    }

    /// The wallet's own client, on its control port, with the password this start of it was given.
    pub fn bundled(port: u16, password: Arc<Zeroizing<String>>) -> Boinc {
        Boinc { via: Via::Port { addr: SocketAddr::from(([127, 0, 0, 1], port)), password }, port, budget: CALL_BUDGET, abort: None }
    }

    /// Gives up as soon as `abort` is set (a look in progress when the wallet quits).
    fn watched(mut self, abort: &Arc<AtomicBool>) -> Boinc {
        self.abort = Some(abort.clone());
        self
    }

    /// For the calls of the quit itself: short, and not given up on.
    fn for_stop(mut self) -> Boinc {
        self.budget = self.budget.min(STOP_BUDGET);
        self.abort = None;
        self
    }

    fn aborted(&self) -> bool {
        self.abort.as_ref().is_some_and(|a| a.load(Ordering::SeqCst))
    }

    /// One `boinccmd` call; what it printed. Errs with plain words.
    fn cmd(&self, args: &[&str]) -> Result<String, String> {
        let Via::Cmd { exe, dir } = &self.via else {
            return Err("not a boinccmd client".into());
        };
        if self.aborted() {
            return Err("the wallet is closing".into());
        }
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--host").arg(format!("127.0.0.1:{}", self.port)).args(args);
        if let Some(d) = dir {
            cmd.current_dir(d);
        }
        let mut child = quiet(&mut cmd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|_| "BOINC's own tool (boinccmd) would not start".to_string())?;
        let drain = |mut r: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut out = Vec::new();
                let _ = (&mut r).take(REPLY_MAX as u64).read_to_end(&mut out);
                String::from_utf8_lossy(&out).into_owned()
            })
        };
        let out = child.stdout.take().map(|r| drain(Box::new(r)));
        let err = child.stderr.take().map(|r| drain(Box::new(r)));
        let end = Instant::now() + self.budget;
        let ok = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st.success(),
                Err(_) => return Err("BOINC did not answer".into()),
                Ok(None) if Instant::now() >= end || self.aborted() => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(if self.aborted() { "the wallet is closing" } else { "BOINC did not answer in time" }.into());
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let out = out.and_then(|t| t.join().ok()).unwrap_or_default();
        let err = err.and_then(|t| t.join().ok()).unwrap_or_default();
        if ok {
            return Ok(out);
        }
        // fixed words only: nothing boinccmd printed is passed on
        let all = format!("{out}\n{err}").to_ascii_lowercase();
        Err(if all.contains("authentication error") || all.contains("unauthorized") {
            "BOINC would not let this account control it (on Linux: add yourself to the boinc group)".into()
        } else if all.contains("can't connect") || all.contains("cannot connect") {
            NOT_RUNNING.into()
        } else {
            "BOINC did not answer".into()
        })
    }

    /// One message on the control port and its answer (without the end mark), within `deadline`.
    fn exchange(&self, s: &mut TcpStream, body: &str, deadline: Instant) -> Result<String, String> {
        let req = format!("<boinc_gui_rpc_request>\n{body}\n</boinc_gui_rpc_request>\n\u{3}");
        s.write_all(req.as_bytes()).map_err(|_| "the science client closed its control port")?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 16384];
        while buf.last() != Some(&END) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("the science client did not answer in time".into());
            }
            if self.aborted() {
                return Err("the wallet is closing".into());
            }
            // short reads, so that a quit is seen at once
            let _ = s.set_read_timeout(Some(left.min(Duration::from_millis(100))));
            let n = match s.read(&mut chunk) {
                Ok(n) => n,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                Err(_) => return Err("the science client did not answer".into()),
            };
            if n == 0 {
                return Err("the science client did not answer".into());
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() > REPLY_MAX {
                return Err("the science client's answer is too long".into());
            }
        }
        buf.pop();
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    /// One request on the control port, after the login with the wallet's password; the answer's XML. Errs with
    /// fixed words (nothing the client said is passed on).
    fn rpc(&self, body: &str) -> Result<String, String> {
        let Via::Port { addr, password } = &self.via else {
            return Err("not the wallet's own client".into());
        };
        if self.aborted() {
            return Err("the wallet is closing".into());
        }
        let deadline = Instant::now() + self.budget;
        // a program that listens here takes the connection at once; Windows takes 2 seconds to say that none does,
        // and the caller holds the science lock
        let mut s = TcpStream::connect_timeout(addr, self.budget.min(Duration::from_secs(1)))
            .map_err(|_| "the science client is not running".to_string())?;
        let _ = s.set_write_timeout(Some(self.budget));
        let r = self.exchange(&mut s, "<auth1/>", deadline)?;
        let nonce = tag(&r, "nonce").ok_or("the science client did not answer")?.to_string();
        let mut proof = Zeroizing::new(nonce.into_bytes());
        proof.extend_from_slice(password.as_bytes());
        let h = md5_hex(&proof);
        let r = self.exchange(&mut s, &format!("<auth2>\n<nonce_hash>{h}</nonce_hash>\n</auth2>"), deadline)?;
        if !r.contains("<authorized") {
            return Err("the program on the science port refused the wallet's password".into());
        }
        let r = self.exchange(&mut s, body, deadline)?;
        if r.contains("<unauthorized") {
            return Err("the program on the science port refused the wallet's password".into());
        }
        if r.contains("<error") {
            return Err("the science client refused the request".into());
        }
        Ok(r)
    }

    /// GPU mode: "always", "auto" or "never", for `seconds` (0: until changed).
    pub fn set_gpu_mode(&self, mode: &str, seconds: u64) -> Result<(), String> {
        match self.via {
            Via::Cmd { .. } => self.cmd(&["--set_gpu_mode", mode, &seconds.to_string()]),
            Via::Port { .. } => self.rpc(&format!(
                "<set_gpu_mode>\n<{}/>\n<duration>{seconds}</duration>\n</set_gpu_mode>",
                mode_tag(mode)?
            )),
        }
        .map(|_| ())
    }

    /// CPU mode: "always", "auto" or "never", for `seconds` (0: until changed). In BOINC "never" holds every task,
    /// the GPU's too, so the wallet sets it only on its own client: "auto" after the CPU guard, "never" as it quits.
    pub fn set_cpu_mode(&self, mode: &str, seconds: u64) -> Result<(), String> {
        match self.via {
            Via::Cmd { .. } => self.cmd(&["--set_run_mode", mode, &seconds.to_string()]),
            Via::Port { .. } => self.rpc(&format!(
                "<set_run_mode>\n<{}/>\n<duration>{seconds}</duration>\n</set_run_mode>",
                mode_tag(mode)?
            )),
        }
        .map(|_| ())
    }

    /// The projects the client has.
    pub fn projects(&self) -> Result<Vec<Project>, String> {
        match self.via {
            Via::Cmd { .. } => Ok(parse_projects(&self.cmd(&["--get_project_status"])?)),
            Via::Port { .. } => Ok(rpc_projects(&self.rpc("<get_project_status/>")?)),
        }
    }

    /// Attaches the client to a project with an account key. On the wallet's own client the key goes over the
    /// control port only; through `boinccmd` it is a command-line argument for the moment the call lasts. It is
    /// not printed or kept by the wallet.
    pub fn attach(&self, url: &str, key: &str) -> Result<(), String> {
        match self.via {
            Via::Cmd { .. } => self.cmd(&["--project_attach", url, key]).map(|_| ()),
            Via::Port { .. } => {
                let body = Zeroizing::new(format!(
                    "<project_attach>\n<project_url>{}</project_url>\n<authenticator>{}</authenticator>\n\
                     <project_name></project_name>\n</project_attach>",
                    esc(url),
                    esc(key)
                ));
                self.rpc(&body).map(|_| ())
            }
        }
    }

    /// A project operation: "detach", "update", "nomorework", ...
    pub fn project_op(&self, url: &str, op: &str) -> Result<(), String> {
        match self.via {
            Via::Cmd { .. } => self.cmd(&["--project", url, op]).map(|_| ()),
            Via::Port { .. } => {
                let op = match op {
                    "detach" | "update" | "reset" | "suspend" | "resume" | "nomorework" | "allowmorework" => op,
                    _ => return Err("not a BOINC project operation".into()),
                };
                self.rpc(&format!("<project_{op}>\n<project_url>{}</project_url>\n</project_{op}>", esc(url))).map(|_| ())
            }
        }
    }

    /// Asks the client to exit.
    pub fn quit(&self) -> Result<(), String> {
        match self.via {
            Via::Cmd { .. } => self.cmd(&["--quit"]),
            Via::Port { .. } => self.rpc("<quit/>"),
        }
        .map(|_| ())
    }

    /// (GPU mode as BOINC has it: 1 always, 2 auto, 3 never; BOINC holds the GPU now for a reason of
    /// its own, such as the computer being in use).
    pub fn gpu_state(&self) -> Result<(u32, bool), String> {
        self.cc().map(|c| (c.gpu_mode, c.hold.is_some()))
    }

    /// BOINC's control state: its GPU mode, and why it holds the GPU's tasks now, if it does.
    pub fn cc(&self) -> Result<Cc, String> {
        match self.via {
            Via::Cmd { .. } => Ok(parse_cc(&self.cmd(&["--get_cc_status"])?)),
            Via::Port { .. } => Ok(rpc_cc(&self.rpc("<get_cc_status/>")?)),
        }
    }

    /// The science task running on the GPU now: None when there is none, else its progress (0 to 1) if known.
    pub fn gpu_task(&self) -> Result<Option<Option<f64>>, String> {
        self.tasks().map(|t| t.gpu_running)
    }

    /// The client's task list, read in one call.
    pub fn tasks(&self) -> Result<Tasks, String> {
        match self.via {
            Via::Cmd { .. } => Ok(cmd_tasks(&self.cmd(&["--get_tasks"])?)),
            Via::Port { .. } => Ok(rpc_tasks(&self.rpc("<get_results>\n<active_only>0</active_only>\n</get_results>")?)),
        }
    }

    /// Ends one task (BOINC's "abort"). The wallet asks it only of its own client, for a task that would
    /// compute on the CPU (`Watch::cpu_guard`).
    pub fn abort_task(&self, url: &str, name: &str) -> Result<(), String> {
        match self.via {
            Via::Cmd { .. } => Err("the wallet ends tasks only on its own science client".into()),
            Via::Port { .. } => self
                .rpc(&format!(
                    "<abort_result>\n<project_url>{}</project_url>\n<name>{}</name>\n</abort_result>",
                    esc(url),
                    esc(name)
                ))
                .map(|_| ()),
        }
    }
}

/// BOINC's control state (`get_cc_status`).
///
/// BOINC keeps two GPU modes (`MODE` in its `client/app_control`): a lasting one, set "until changed", and a
/// temporary one, set for some seconds (the wallet's 90-second holds, BOINC Manager's "Snooze GPU"). While the
/// temporary one has time left it is the one in force. Setting a lasting mode ends the temporary one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cc {
    /// The GPU mode in force now: 1 always, 2 auto, 3 never.
    pub gpu_mode: u32,
    /// The lasting GPU mode (the one BOINC goes back to when a temporary mode runs out).
    pub gpu_perm: u32,
    /// Seconds until the lasting mode is in force again (0: it is in force now).
    pub gpu_left: u64,
    /// Why BOINC holds the GPU's tasks now, in the wallet's words (None: it does not). A hold of the CPU counts:
    /// BOINC then holds every task, the GPU's too.
    pub hold: Option<&'static str>,
}

impl Cc {
    /// The GPU is stopped "until changed": nothing runs on it when any temporary mode runs out.
    pub fn stopped_for_good(&self) -> bool {
        self.gpu_mode == 3 && self.gpu_perm == 3
    }

    /// The GPU is stopped now, and stays stopped for longer than `secs` without the wallet (a stop made in BOINC
    /// Manager, lasting or a snooze): a shorter hold of the wallet's own would cut it short.
    pub fn stopped_longer_than(&self, secs: u64) -> bool {
        self.gpu_mode == 3 && (self.gpu_perm == 3 || self.gpu_left > secs)
    }
}

/// A GPU mode as BOINC numbers it: 1 always, 2 auto (BOINC's "according to prefs"), 3 never.
fn mode_num(t: &str) -> Option<u32> {
    match t.trim() {
        "always" => Some(1),
        "never" => Some(3),
        "according to prefs" | "auto" => Some(2),
        n => n.parse().ok().filter(|m| (1..=3).contains(m)),
    }
}

/// Seconds as BOINC prints them ("85.500000", "86"), rounded up; None for anything else.
fn secs_up(t: &str) -> Option<u64> {
    let x: f64 = t.trim().parse().ok()?;
    (x.is_finite() && x >= 0.0).then(|| x.ceil().min(u64::MAX as f64) as u64)
}

/// BOINC's reason for holding tasks (`SUSPEND_REASON_*` in BOINC's `common_defs.h`), in the wallet's words.
fn hold_words(code: u64) -> &'static str {
    match code {
        1 => "the PC runs on battery",
        2 => "the PC is in use",
        4 => "BOINC was told to stop",
        8 => "BOINC's time-of-day setting",
        16 => "BOINC is measuring the CPU",
        32 => "BOINC's disk limit is reached",
        128 => "no recent mouse or keyboard use",
        256 => "BOINC waits a moment after its start",
        512 => "another program asked BOINC to wait",
        1024 => "the CPU is busy",
        4096 => "the system asked it to",
        _ => "a setting of BOINC's",
    }
}

/// `get_cc_status` from the control port. The CPU's reason comes first: while the CPU is held BOINC does not
/// look at the GPU, and its GPU reason is out of date.
/// A BOINC that does not say its lasting mode is read as if the mode in force were the lasting one.
fn rpc_cc(xml: &str) -> Cc {
    let gpu_mode = tag(xml, "gpu_mode").and_then(|t| t.trim().parse().ok()).filter(|m| (1..=3).contains(m)).unwrap_or(2);
    let gpu_perm = tag(xml, "gpu_mode_perm").and_then(|t| t.trim().parse().ok()).filter(|m| (1..=3).contains(m)).unwrap_or(gpu_mode);
    let gpu_left = tag(xml, "gpu_mode_delay").and_then(secs_up).unwrap_or(0);
    let code = |name: &str| tag(xml, name).and_then(|t| t.trim().parse::<u64>().ok()).filter(|x| *x != 0);
    let hold = code("task_suspend_reason").or_else(|| code("gpu_suspend_reason")).map(hold_words);
    Cc { gpu_mode, gpu_perm, gpu_left, hold }
}

/// `boinccmd --get_cc_status`: the CPU block's hold first (it holds the GPU too), then the GPU block's.
fn parse_cc(out: &str) -> Cc {
    let (gpu_mode, gpu_held) = parse_cc_status(out);
    let cpu = out.split("CPU status").nth(1).and_then(|t| t.split("GPU status").next()).unwrap_or("");
    let cpu_hold = cpu.lines().find_map(|l| l.trim().strip_prefix("suspended:")).map(|why| {
        // boinccmd prints BOINC's own words for the reason; the wallet shows its own
        match why.trim() {
            "on batteries" => hold_words(1),
            "computer is in use" => hold_words(2),
            "user request" => hold_words(4),
            "time of day" => hold_words(8),
            "CPU benchmarks in progress" => hold_words(16),
            "initial delay" => hold_words(256),
            "an exclusive app is running" => hold_words(512),
            "CPU is busy" => hold_words(1024),
            _ => hold_words(0),
        }
    });
    let gpu = out.split("GPU status").nth(1).and_then(|t| t.split("Network status").next()).unwrap_or("");
    let gpu_perm = gpu.lines().find_map(|l| l.trim().strip_prefix("perm mode:")).and_then(mode_num).unwrap_or(gpu_mode);
    let gpu_left = gpu
        .lines()
        .find_map(|l| l.trim().strip_prefix("perm becomes current in"))
        .and_then(|t| secs_up(t.trim().trim_end_matches("sec")))
        .unwrap_or(0);
    Cc { gpu_mode, gpu_perm, gpu_left, hold: cpu_hold.or(gpu_held.then(|| hold_words(0))) }
}

/// What a client has in its task list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tasks {
    /// The task running on the GPU now: None when there is none, else how far it is (0 to 1) when BOINC says.
    pub gpu_running: Option<Option<f64>>,
    /// GPU tasks that are here and ready, but not running.
    pub gpu_ready: usize,
    /// GPU tasks still downloading.
    pub gpu_downloading: usize,
    /// Tasks that would compute on the CPU and have not run to their end: (project URL, task name). Only read
    /// from the wallet's own client (empty for a BOINC the person installed).
    pub cpu: Vec<(String, String)>,
    /// GPU tasks that computed to their end without an error (BOINC's "uploading" or "uploaded"): the name, and
    /// when BOINC says it finished (seconds since 1970), if it does. Read-only: only counted.
    pub done: Vec<(String, Option<u64>)>,
}

/// A task uses a GPU: BOINC names one in its resources ("0.2 CPUs + 1 NVIDIA GPU", also "... GPU (missing)"),
/// or its plan class is a GPU one. Anything else computes on the CPU. The one test for "on the GPU" everywhere
/// (what runs, what waits, what the CPU guard ends).
fn uses_gpu(resources: Option<&str>, plan_class: Option<&str>) -> bool {
    let low = |x: Option<&str>| x.map(str::to_ascii_lowercase).unwrap_or_default();
    let (r, p) = (low(resources), low(plan_class));
    // BOINC's own names for GPUs all end in "GPU" ("NVIDIA GPU", "AMD/ATI GPU", "Intel GPU", "Apple GPU")
    r.contains("gpu")
        || ["gpu", "cuda", "opencl", "nvidia", "metal", "hip", "vulkan"].iter().any(|w| p.contains(w))
        || p.starts_with("ati")
        || p.contains("_ati")
}

/// The task list in a `get_results` answer. BOINC's result states: 0 new, 1 downloading, 2 ready (downloaded),
/// 3 and up computed, failed or aborted (done with, for the wallet).
fn rpc_tasks(xml: &str) -> Tasks {
    let mut t = Tasks { gpu_running: rpc_gpu_task(xml), ..Tasks::default() };
    let mut running_seen = false;
    for r in blocks(xml, "result") {
        let state = tag(r, "state").and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0);
        if state >= 3 {
            // computed without an error (4 uploading, 5 uploaded) on the GPU: counted, never touched
            if (state == 4 || state == 5) && uses_gpu(tag(r, "resources"), tag(r, "plan_class")) {
                if let Some(name) = tag(r, "name") {
                    let when = tag(r, "completed_time").and_then(|c| c.trim().parse::<f64>().ok()).filter(|c| *c > 1.0e9).map(|c| c as u64);
                    t.done.push((unesc(name), when));
                }
            }
            continue;
        }
        if uses_gpu(tag(r, "resources"), tag(r, "plan_class")) {
            let executing = tag(r, "active_task_state").map(str::trim) == Some("1");
            if executing && !running_seen {
                running_seen = true;
            } else if state == 2 {
                t.gpu_ready += 1;
            } else {
                t.gpu_downloading += 1;
            }
        } else if let (Some(url), Some(name)) = (tag(r, "project_url"), tag(r, "name")) {
            t.cpu.push((unesc(url), unesc(name)));
        }
    }
    t
}

/// `boinccmd --get_tasks` (a BOINC the person installed): what runs on the GPU and what waits for it. Its CPU
/// tasks are the person's own and are not listed.
fn cmd_tasks(out: &str) -> Tasks {
    let mut t = Tasks { gpu_running: running_gpu_task(out), ..Tasks::default() };
    let mut running_seen = false;
    for b in out.split("-----------").skip(1) {
        let field = |name: &str| b.lines().find_map(|l| l.trim().strip_prefix(name).map(|v| v.trim().to_ascii_lowercase()));
        if !uses_gpu(field("resources:").as_deref(), field("plan class:").as_deref()) {
            continue;
        }
        let executing = field("active_task_state:").as_deref() == Some("executing");
        match field("state:").as_deref() {
            Some("uploading") | Some("uploaded") => {
                if let Some(name) = b.lines().find_map(|l| l.trim().strip_prefix("name:").map(|v| unesc(v.trim()))) {
                    t.done.push((name, None));
                }
            }
            _ if executing && !running_seen => running_seen = true,
            Some("downloaded") => t.gpu_ready += 1,
            Some("new") | Some("downloading") => t.gpu_downloading += 1,
            _ => {}
        }
    }
    t
}

/// The projects in a `get_project_status` answer.
fn rpc_projects(xml: &str) -> Vec<Project> {
    blocks(xml, "project")
        .into_iter()
        .filter_map(|p| {
            Some(Project {
                url: unesc(tag(p, "master_url")?),
                user_name: tag(p, "user_name").map(unesc).unwrap_or_default(),
                team_name: tag(p, "team_name").map(unesc).unwrap_or_default(),
            })
        })
        .collect()
}

/// The task executing on a GPU in a `get_results` answer: None when there is none, else how far it is (0 to 1)
/// when BOINC says.
fn rpc_gpu_task(xml: &str) -> Option<Option<f64>> {
    blocks(xml, "result").into_iter().find_map(|t| {
        if uses_gpu(tag(t, "resources"), tag(t, "plan_class")) && tag(t, "active_task_state").map(str::trim) == Some("1") {
            Some(tag(t, "fraction_done").and_then(|f| f.parse::<f64>().ok()).filter(|f| (0.0..=1.0).contains(f)))
        } else {
            None
        }
    })
}

/// A project the client works for, from `boinccmd --get_project_status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub url: String,
    pub user_name: String,
    pub team_name: String,
}

/// The projects in `boinccmd --get_project_status` (one block per project: `master URL:`, `user_name:`, `team_name:`).
fn parse_projects(out: &str) -> Vec<Project> {
    out.split("-----------")
        .skip(1)
        .filter_map(|b| {
            let f = |name: &str| {
                b.lines()
                    .find_map(|l| l.trim().strip_prefix(name).map(|v| v.trim().to_string()))
            };
            Some(Project {
                url: f("master URL:")?,
                user_name: f("user_name:").unwrap_or_default(),
                team_name: f("team_name:").unwrap_or_default(),
            })
        })
        .collect()
}

/// The GPU's (mode, held) from `boinccmd --get_cc_status`: only the "GPU status" block counts (the CPU
/// and network blocks have modes too).
fn parse_cc_status(out: &str) -> (u32, bool) {
    let gpu = out.split("GPU status").nth(1).and_then(|t| t.split("Network status").next()).unwrap_or("");
    let mode = gpu
        .lines()
        .find_map(|l| l.trim().strip_prefix("current mode:"))
        .map(|m| mode_num(m).unwrap_or(2))
        .unwrap_or(2);
    let held = gpu.lines().any(|l| l.trim().starts_with("suspended"));
    (mode, held)
}

/// The task that executes on a GPU now in `boinccmd --get_tasks`: None when there is none, else how far it is
/// (0 to 1) when BOINC says (`fraction done`).
fn running_gpu_task(out: &str) -> Option<Option<f64>> {
    out.split("-----------").skip(1).find_map(|t| {
        let field = |name: &str| t.lines().find_map(|l| l.trim().strip_prefix(name).map(|v| v.trim().to_ascii_lowercase()));
        let on_gpu = uses_gpu(field("resources:").as_deref(), field("plan class:").as_deref());
        if on_gpu && field("active_task_state:").as_deref() == Some("executing") {
            Some(field("fraction done:").and_then(|f| f.parse::<f64>().ok()).filter(|f| (0.0..=1.0).contains(f)))
        } else {
            None
        }
    })
}

// ------------------------------------------------------------------ the GPU's temperature

fn quiet(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashes up
    }
    cmd
}

/// A program's output, or None if it fails or takes more than 3 seconds (then it is stopped).
fn run_for(exe: &std::path::Path, args: &[&str]) -> Option<String> {
    let mut child = quiet(std::process::Command::new(exe).args(args))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if Instant::now() >= end => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let mut out = String::new();
    child.stdout.take()?.take(64 * 1024).read_to_string(&mut out).ok()?;
    Some(out)
}

/// The hottest GPU's temperature in °C, or None when it cannot be read.
pub fn gpu_temp_c() -> Option<u64> {
    // full paths only: a bare name would also find a program of that name in the wallet's folder
    let smi: Vec<PathBuf> = if cfg!(windows) {
        let sys = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        vec![
            sys.join("System32").join("nvidia-smi.exe"),
            PathBuf::from(r"C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe"),
        ]
    } else {
        vec![PathBuf::from("/usr/bin/nvidia-smi"), PathBuf::from("/usr/lib/wsl/lib/nvidia-smi")]
    };
    for exe in smi.iter().filter(|e| e.is_file()) {
        if let Some(t) = run_for(exe, &["--query-gpu=temperature.gpu", "--format=csv,noheader,nounits"])
            .and_then(|out| out.lines().filter_map(|l| l.trim().parse::<u64>().ok()).max())
        {
            return Some(t);
        }
    }
    // Linux, any GPU with a kernel driver (AMD, Intel): millidegrees in hwmon
    #[cfg(target_os = "linux")]
    {
        let mut best: Option<u64> = None;
        if let Ok(cards) = std::fs::read_dir("/sys/class/drm") {
            for c in cards.flatten() {
                let n = c.file_name().to_string_lossy().to_string();
                if !n.starts_with("card") || n.contains('-') {
                    continue;
                }
                if let Ok(hw) = std::fs::read_dir(c.path().join("device").join("hwmon")) {
                    for h in hw.flatten() {
                        if let Ok(t) = std::fs::read_to_string(h.path().join("temp1_input")) {
                            if let Ok(m) = t.trim().parse::<u64>() {
                                best = Some(best.unwrap_or(0).max(m / 1000));
                            }
                        }
                    }
                }
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

// ------------------------------------------------------------------ the rule

/// What the person's settings and the PC's state say about GPU science now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// Science may run: BOINC's GPU "auto".
    Run,
    /// The person turned it off.
    Off,
    /// Paused by the person until a time.
    Paused,
    /// On battery, with "pause on battery" on.
    Battery,
    /// The GPU is over the person's limit.
    Hot,
    /// The person's weekly schedule says Rest now (issue 81): held as for the battery, until the next change.
    Rest,
}

impl Want {
    pub fn words(self) -> &'static str {
        match self {
            Want::Run => "",
            Want::Off => "GPU science is off. It stays off until you turn it on.",
            Want::Paused => "GPU science is paused.",
            Want::Battery => "Paused while the PC runs on battery.",
            Want::Hot => "Paused: the GPU is at or above your temperature limit.",
            Want::Rest => "Resting until the next change in your schedule.",
        }
    }
}

#[allow(clippy::too_many_arguments)]
/// The rule, with no side effects (tested on its own). `was_hot` keeps a pause for heat until a reading
/// shows the GPU COOL_C under the limit; a reading that fails does not end it.
pub fn want(
    gpu_on: bool,
    paused_until: u64,
    now: u64,
    pause_on_battery: bool,
    on_battery: Option<bool>,
    temp_c: Option<u64>,
    limit_c: u64,
    was_hot: bool,
) -> Want {
    if !gpu_on {
        return Want::Off;
    }
    if paused_until > now {
        return Want::Paused;
    }
    if pause_on_battery && on_battery == Some(true) {
        return Want::Battery;
    }
    match temp_c {
        Some(t) if t >= limit_c || (was_hot && t + COOL_C > limit_c) => return Want::Hot,
        // a heat pause ends only on a reading that shows the GPU cooled: a failed reading keeps it
        None if was_hot => return Want::Hot,
        _ => {}
    }
    Want::Run
}

/// Whether a look reads the GPU's temperature: only while science is on and not paused by the person. Off or
/// paused, `want` decides without it, so the temperature helper is not started (#187).
fn reads_temp(gpu_on: bool, paused_until: u64, now: u64) -> bool {
    gpu_on && paused_until <= now
}

/// What is on the client's port answered but refused the wallet's password (`Boinc::rpc`'s words).
fn refused(err: &str) -> bool {
    err.contains("refused the wallet's password")
}

/// The screen's words when the wallet ends its own client for not answering (or not taking a stop).
fn silent_words(err: &str) -> String {
    if refused(err) {
        "the science client refused the wallet's password, so the wallet stopped it".into()
    } else {
        "the science client did not answer, so the wallet stopped it".into()
    }
}

/// How long the wallet's own client may stay silent before it is ended. A client that has not answered once since
/// it started (`fresh`; its process still runs, or it would have been given up on already) gets `first` while
/// science is meant to run (`wanted`: science is on, or a sign-in or sign-out needs the client), unless what is on
/// its port refused the wallet's password (that is an answer, not a slow start). Every other silence gets `start`:
/// a client that answered before and went quiet, and any client while science is paused or held, because science
/// the wallet cannot pause must not run.
///
/// A sign-in or sign-out with science off gets `first` too (else it could never finish on a PC whose client takes
/// over a minute to start). That is safe: BOINC opens its control port at the end of its own start
/// (`CLIENT_STATE::init`, after the WSL look), before it runs any task, so a client that has not answered yet
/// computes nothing; the first answer gets CPU and GPU "never" at once (`first_answer`).
fn silent_limit(fresh: bool, wanted: bool, err: &str, start: Duration, first: Duration) -> Duration {
    if fresh && wanted && !refused(err) {
        first.max(start)
    } else {
        start
    }
}

/// What the wallet last saw and did.
#[derive(Default)]
pub struct Watch {
    /// BOINC's control port; None is its own (`PORT`, or the bundle's `port` for the bundled client). Tests point
    /// it at a port nothing answers on, so that a test run never changes the GPU mode of a real BOINC on the
    /// PC that runs it.
    pub port: Option<u16>,
    /// Another `boinccmd` than the installed one. For tests only (a stand-in).
    pub boinccmd: Option<PathBuf>,
    /// Other data folders than BOINC's own, to look for an installed BOINC's Kessler account file in. For tests only.
    pub installed_dirs: Option<Vec<PathBuf>>,
    /// The client that comes with the wallet, when this build has one (`Bundle::find`, or a stand-in in tests).
    pub bundle: Option<Bundle>,
    /// How long the bundled client may stay silent before it is ended (None: `START_WAIT`; tests set less).
    pub start_wait: Option<Duration>,
    /// How long a client just started may take to answer for the first time (None: `FIRST_WAIT`; tests set less).
    pub first_wait: Option<Duration>,
    /// How often the wallet looks (None: `EVERY`; tests set less).
    pub every: Option<Duration>,
    /// Another temperature reader than `gpu_temp_c`: a stand-in that counts its reads (this file's tests).
    #[cfg(test)]
    temp_reader: Option<fn() -> Option<u64>>,
    /// The weekly schedule says Rest now: science that would run is held instead (`Want::Rest`). Only ever a
    /// hold: off and paused come first, and nothing here turns science on.
    pub rest: bool,
    /// The bundled client this wallet started, while it runs.
    proc: Option<Proc>,
    /// The client was started a moment ago and has not taken its first settings yet.
    fresh: bool,
    /// Since when the running bundled client answers but does not take a stop it must take (cleared once it does).
    /// Meanwhile its CPU mode is not set to "auto".
    refusing_since: Option<Instant>,
    /// This start of the wallet's own client has had its CPU mode set to "auto", after the CPU guard's first
    /// pass (until then it keeps the "never" it was left at when it last quit).
    cpu_given: bool,
    /// Since when the running bundled client has not answered (set at its start; cleared at every answer).
    silent_since: Option<Instant>,
    /// When the wallet last had to give up on its client (it never answered, or it closed at once): it is not
    /// started again by itself for `RETRY_AFTER`, unless the person turns science on.
    gave_up: Option<Instant>,
    /// A sign-in or sign-out needs the client up, whatever the science switch says (the job that runs it).
    setup_hold: bool,
    /// The wallet is closing: no client is started from now on.
    closing: bool,
    /// Set by the wallet as it quits, before it waits for this watch: a look in progress gives up its BOINC call at
    /// once, so the quit (which stops science) is not kept waiting behind it.
    abort: Arc<AtomicBool>,
    /// What the client could not be started for, until it starts.
    start_err: Option<String>,
    /// The rule's last answer (what the person's settings said at the last look).
    last_want: Option<Want>,
    /// Science is off (not paused) and the BOINC installed on this PC has nothing left for the wallet to do: it
    /// took the wallet's lasting stop at the last look, or it took it earlier and is not running now. It is not looked at again (no `boinccmd` is
    /// started) until the settings change or science is turned on (#187). A BOINC that runs but did not take the
    /// stop is looked at every time, as before: the screen says it may still be working.
    off_quiet: bool,
    /// Kessler@Home as the running client shows it (None: not attached, or the client is not up).
    pub kessler: Option<Project>,
    /// The person turned science on (or resumed it) while the client was still starting: BOINC's GPU is given
    /// back as soon as it answers, and not otherwise.
    resume_pending: bool,
    pub last: Option<Instant>,
    pub boinc: String, // "connected", "not running", or why it cannot be reached
    /// Which BOINC the wallet drives: "bundled" (the wallet's own copy), "installed" (one already on this
    /// PC) or "none" (nothing found). Read by `science.status` as `client`.
    pub client: &'static str,
    pub running: bool,
    /// How far the running GPU task is (0 to 1), when BOINC says.
    pub progress: Option<f64>,
    /// GPU tasks the client has that are ready but not running, and ones still downloading (at the last look).
    pub ready: usize,
    pub downloading: usize,
    /// Why BOINC holds the GPU's tasks, in the wallet's words (None: it does not), at the last look.
    pub hold: Option<&'static str>,
    /// Tasks that would have computed on the CPU, ended by the wallet on its own client since the wallet started.
    pub cpu_ended: u64,
    /// A task that would compute on the CPU could not be ended at the last look (it is tried again at every look).
    pub cpu_stuck: bool,
    pub temp_c: Option<u64>,
    pub hot: bool,
    /// GPU tasks that finished while the wallet watched (seconds since 1970), the last day's only.
    finished: Vec<u64>,
    /// Names of finished tasks already looked at, so none is counted twice. Ones with no finish time of BOINC's
    /// that were already finished at the first look are not counted; ones with a finish time are counted by it.
    done_seen: std::collections::HashSet<String>,
    /// The task list has been read at least once.
    counted: bool,
}

impl Watch {
    /// The GPU's temperature now (starts the temperature helper where there is one).
    fn read_temp(&self) -> Option<u64> {
        #[cfg(test)]
        if let Some(r) = self.temp_reader {
            return r();
        }
        gpu_temp_c()
    }

    /// Counts the GPU tasks that finished since the last look. Read-only: it only reads the task list.
    pub fn note_done(&mut self, t: &Tasks, now: u64) {
        let first = !self.counted;
        for (name, when) in &t.done {
            if self.done_seen.insert(name.clone()) {
                // BOINC's own finish time when it gives one; else now, except for what was already finished at the first look
                match when {
                    Some(w) => self.finished.push(*w),
                    None if !first => self.finished.push(now),
                    None => {}
                }
            }
        }
        self.counted = true;
        self.finished.retain(|w| now.saturating_sub(*w) <= 86_400);
    }

    /// Tasks finished in the last `secs` seconds, or None before the task list was ever read.
    pub fn finished_within(&self, secs: u64, now: u64) -> Option<usize> {
        self.counted.then(|| self.finished.iter().filter(|w| now.saturating_sub(**w) <= secs).count())
    }

    /// With the wallet's own BOINC, if this build has one.
    pub fn with_bundle(bundle: Option<Bundle>) -> Watch {
        Watch { bundle, ..Watch::default() }
    }

    /// The person turned science on and the bundled client has not answered yet, so BOINC's GPU has not been
    /// given back: the wallet's own stop is not left standing, it is being undone.
    pub fn resume_pending(&self) -> bool {
        self.resume_pending
    }

    /// How long the wallet's own client may stay silent before it is ended (`silent_limit`).
    fn silent_limit(&self, w: Want, err: &str) -> Duration {
        silent_limit(
            self.fresh && self.refusing_since.is_none(), // one that refused a stop has answered
            w == Want::Run || self.setup_hold,
            err,
            self.start_wait.unwrap_or(START_WAIT),
            self.first_wait.unwrap_or(FIRST_WAIT),
        )
    }

    /// The wallet's own client answered but did not take a stop: that counts as silence, and it is ended (true)
    /// when it lasts as long as a client that answered before may stay silent.
    fn refused_too_long(&mut self, err: &str) -> bool {
        let since = *self.refusing_since.get_or_insert_with(Instant::now);
        let end = since.elapsed() >= self.start_wait.unwrap_or(START_WAIT);
        if end {
            self.give_up(silent_words(err));
        }
        end
    }

    /// The bundled client this wallet started, on its port with its password (None when it is not running).
    fn own_rpc(&self) -> Option<Boinc> {
        let p = self.proc.as_ref()?;
        Some(Boinc::bundled(self.bundled_port(), p.password()).watched(&self.abort))
    }

    /// The bundled client's control port (a test's `port`, else the bundle's own).
    fn bundled_port(&self) -> u16 {
        self.port.or(self.bundle.as_ref().map(|b| b.port)).unwrap_or(bundle::PORT)
    }

    /// What the wallet sets as it quits, before it waits for this watch (see `abort`).
    pub fn abort_handle(&self) -> Arc<AtomicBool> {
        self.abort.clone()
    }

    /// Ends the bundled client at once (it cannot be talked to), and says why.
    fn give_up(&mut self, why: String) {
        if let Some(mut p) = self.proc.take() {
            p.kill();
        }
        self.fresh = false;
        self.silent_since = None;
        self.gave_up = Some(Instant::now());
        self.start_err = Some(why.clone());
        self.boinc = why;
        self.running = false;
        self.progress = None;
        self.ready = 0;
        self.downloading = 0;
    }

    /// After this many CPU tasks ended, the screen asks the person to turn the CPU off in their Kessler@Home
    /// account (each one ended counts at Kessler as a task that failed, and BOINC asks for more).
    pub const CPU_ENDED_NOTE: u64 = 3;

    /// Words for the screen about the CPU guard, while science is on and the client answers: a task that would
    /// use the CPU could not be ended, or Kessler keeps sending them. None otherwise.
    /// The wallet's own client's process number while it runs; None for an installed BOINC, which is never
    /// slowed by the GPU work dial.
    pub fn own_pid(&mut self) -> Option<u32> {
        self.proc.as_mut().and_then(|p| p.pid())
    }

    pub fn cpu_note(&self) -> Option<String> {
        if self.boinc != "connected" {
            return None;
        }
        if self.cpu_stuck {
            return Some("A Kessler task that would use the CPU could not be ended. The wallet tries again at every look, \
                         and science waits until it is gone."
                .into());
        }
        (self.cpu_ended >= Self::CPU_ENDED_NOTE).then(|| {
            format!(
                "Kessler keeps sending tasks for the CPU, and the wallet has ended {} (science here runs on the GPU only; \
                 each one counts at Kessler as a task that failed). To stop them, turn off \"Use CPU\" in your \
                 Kessler@Home project preferences.",
                self.cpu_ended
            )
        })
    }

    /// Words for the screen while science is on and the client answers but no task runs on the GPU and some are
    /// here: they are not "on their way from Kessler", BOINC holds them or is about to start one. None otherwise.
    pub fn waiting_note(&self) -> Option<String> {
        if self.running || self.boinc != "connected" {
            return None;
        }
        let (n, held) = match (self.ready, self.downloading) {
            (0, 0) => return None,
            (0, d) => {
                return Some(if d == 1 {
                    "1 Kessler task is downloading.".into()
                } else {
                    format!("{d} Kessler tasks are downloading.")
                })
            }
            (r, _) => (r, self.hold),
        };
        let (here, them) = if n == 1 { ("1 Kessler task is".to_string(), "it") } else { (format!("{n} Kessler tasks are"), "them") };
        Some(match held {
            Some(why) => format!("{here} here, but BOINC holds {them}: {why}."),
            None => format!("{here} here. BOINC starts one on the GPU in a moment."),
        })
    }

    /// The wallet's own client computes on the GPU only (see the top of this file): every task that would compute
    /// on the CPU is ended, and only once that has been done for this start, and the client took every stop asked of
    /// it, is the CPU mode set to "auto" (until then it is "never", see `first_answer`: that holds the GPU's tasks
    /// too, so it stays while a stop of the GPU is refused, and `step` sets it again when a client at work refuses
    /// one). A CPU task that arrives later is ended at the next look; it may have started by then, on the one core
    /// BOINC may use. Never asked of a BOINC the person installed.
    fn cpu_guard(&mut self, rpc: &Boinc, tasks: Option<&Tasks>) {
        if self.proc.is_none() {
            return;
        }
        let Some(t) = tasks else { return }; // the list could not be read: the CPU mode stays as it is
        let mut all = true;
        for (url, name) in &t.cpu {
            if rpc.abort_task(url, name).is_ok() {
                self.cpu_ended += 1;
            } else {
                all = false;
            }
        }
        self.cpu_stuck = !all;
        if all && self.refusing_since.is_none() && !self.cpu_given && rpc.set_cpu_mode("auto", 0).is_ok() {
            self.cpu_given = true;
        }
    }

    /// The first answer of a client this wallet has just started, before anything else: the CPU mode "never" (a
    /// crash or a kill may have left "auto" saved, and nothing may compute on the CPU before the CPU guard has
    /// looked), and the GPU stopped unless science may run (a crash may have left "auto" saved there too): until
    /// changed for off and a pause (the lasting mode counts: a stop in force now may be a hold that ends by
    /// itself), as the timed hold for battery and heat unless a longer stop of the person's is in force. `cc` is
    /// brought up to date with what was set. Err when a stop was not taken: the client stays `fresh`, so all of it is
    /// asked again at the next look.
    fn first_answer(&mut self, rpc: &Boinc, cc: &mut Cc, w: Want) -> Result<(), String> {
        let cpu = rpc.set_cpu_mode("never", 0); // the GPU's stop is asked for even when this one is refused
        match w {
            Want::Run => {}
            Want::Off | Want::Paused => {
                if !cc.stopped_for_good() {
                    rpc.set_gpu_mode("never", 0)?;
                    (cc.gpu_mode, cc.gpu_perm, cc.gpu_left) = (3, 3, 0);
                }
            }
            Want::Battery | Want::Hot | Want::Rest => {
                if !cc.stopped_longer_than(HOLD_SECONDS) {
                    rpc.set_gpu_mode("never", HOLD_SECONDS)?;
                    (cc.gpu_mode, cc.gpu_left) = (3, HOLD_SECONDS);
                }
            }
        }
        cpu?;
        self.fresh = false;
        Ok(())
    }

    /// Science that would run is held while the schedule says Rest; every other answer stands.
    fn rested(&self, w: Want) -> Want {
        if self.rest && w == Want::Run {
            Want::Rest
        } else {
            w
        }
    }

    /// One look: read the PC, apply the rule to BOINC. `force` skips the 10-second spacing (a change
    /// of the settings). `held` (kept in the settings) is true while BOINC's GPU is stopped by the
    /// wallet's own stop is in force. `resume` is true only when the person just turned science on or
    /// resumed it in the wallet: only then is BOINC's GPU given back.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        held: &mut bool,
        force: bool,
        resume: bool,
        gpu_on: bool,
        paused_until: u64,
        now: u64,
        pause_on_battery: bool,
        on_battery: Option<bool>,
        limit_c: u64,
    ) -> Want {
        if resume {
            // kept even when this look is skipped below: the next look that reaches BOINC gives the GPU back
            self.resume_pending = true;
            self.gave_up = None; // the person asks for science now: the client is tried again at once
        }
        if !force && self.last.is_some_and(|t| t.elapsed() < self.every.unwrap_or(EVERY)) {
            return self.rested(want(gpu_on, paused_until, now, pause_on_battery, on_battery, self.temp_c, limit_c, self.hot));
        }
        self.last = Some(Instant::now());
        // The temperature only counts while science may run: off or paused by the person, `want` never looks at it,
        // so no temperature helper (nvidia-smi) is started then (#187).
        self.temp_c = if reads_temp(gpu_on, paused_until, now) { self.read_temp() } else { None };
        let w = self.rested(want(gpu_on, paused_until, now, pause_on_battery, on_battery, self.temp_c, limit_c, self.hot));
        // a battery spell (or a Rest) does not end a heat pause: only a reading that shows the card cooled does
        self.hot = w == Want::Hot || (self.hot && matches!(w, Want::Battery | Want::Rest));
        self.last_want = Some(w);
        if w == Want::Off {
            self.resume_pending = false; // turned off again before BOINC answered
        }
        // Science off and the installed BOINC already settled (`off_quiet`): nothing is started to look at it.
        // A change of the settings (`force`) looks once more.
        let installed = self.bundle.is_none();
        if w != Want::Off || force || !installed {
            self.off_quiet = false;
        }
        if self.off_quiet && !self.setup_hold {
            // `boinc` keeps the words of the last look; what BOINC holds is not known now
            (self.running, self.progress, self.ready, self.downloading, self.hold) = (false, None, 0, 0, None);
            return w;
        }
        let rpc = match self.rpc(w) {
            Ok(Some(b)) => b,
            Ok(None) => {
                self.progress = None;
                return w; // the bundled client is stopped (science is off) or still starting
            }
            Err(e) => {
                self.client = "none";
                self.boinc = e;
                self.running = false;
                self.progress = None;
                // no BOINC installed: looked for again next time (finding its boinccmd starts no process), so one
                // installed later is noticed
                return w;
            }
        };
        let cc = match rpc.cc() {
            Err(e) => {
                self.running = false;
                self.progress = None;
                if self.proc.is_none() {
                    // the BOINC on this PC: one that is not running after it took the lasting stop (`held`) keeps
                    // that "never" saved in it; one that never took it, or runs but does not answer, is looked at again
                    self.off_quiet = w == Want::Off && installed && *held && e == NOT_RUNNING;
                    self.boinc = e;
                    return w;
                }
                // The wallet's own client does not answer. Science the wallet cannot stop must not run: with
                // science off it is ended now, otherwise after `silent_limit` of silence (a client just started
                // may take minutes before it first answers, #85).
                if w == Want::Off && !self.setup_hold {
                    self.end_client(&rpc);
                    self.boinc = "stopped: science is off".into();
                    return w;
                }
                let silent = *self.silent_since.get_or_insert_with(Instant::now);
                if silent.elapsed() >= self.silent_limit(w, &e) {
                    self.give_up(silent_words(&e));
                } else {
                    self.boinc = if self.fresh { "starting".into() } else { e };
                }
                return w;
            }
            Ok(cc) => {
                self.hold = cc.hold;
                cc
            }
        };
        self.silent_since = None;
        self.boinc = "connected".into();
        let resume = self.resume_pending;
        // A client this wallet has just started: CPU (and GPU unless science is on) "never" first; then the GPU
        // follows the rule and the CPU the guard, below.
        let mut cc = cc;
        let first = if self.fresh { self.first_answer(&rpc, &mut cc, w) } else { Ok(()) };
        let first_refused = first.is_err();
        let r = match w {
            _ if first_refused => first,
            // Only the person's own "turn on" or "resume" gives the GPU back. Nothing else
            // sends "auto": a stop made in BOINC Manager is left alone, and the wallet's own
            // holds for battery and heat were timed and have ended by themselves.
            Want::Run => {
                if resume {
                    let given = if cc.gpu_mode == 3 || cc.gpu_perm == 3 { rpc.set_gpu_mode("auto", 0) } else { Ok(()) };
                    if given.is_ok() {
                        // not before: a turn-on that BOINC did not take is tried again at the next look
                        *held = false;
                        self.resume_pending = false;
                    }
                    given
                } else {
                    Ok(())
                }
            }
            // battery, heat and Rest: a hold that BOINC lets go of by itself when it is not renewed. A stop that lasts
            // longer (the person's own lasting stop or "Snooze GPU" in BOINC Manager) is left as it is: BOINC
            // keeps one temporary mode, so a hold would replace the person's snooze with 90 seconds.
            Want::Battery | Want::Hot | Want::Rest => {
                if cc.stopped_longer_than(HOLD_SECONDS) {
                    Ok(())
                } else {
                    rpc.set_gpu_mode("never", HOLD_SECONDS)
                }
            }
            // off and paused: BOINC's GPU stays at "never" until the person turns it on. The lasting mode is
            // what counts: "never" in force now can be a hold that ends by itself.
            Want::Off | Want::Paused => {
                if cc.stopped_for_good() {
                    *held = true;
                    Ok(())
                } else {
                    rpc.set_gpu_mode("never", 0).map(|_| *held = true)
                }
            }
        };
        // the installed BOINC took the lasting stop at this look (it had it, or the set worked; `held` alone can be
        // left over from an earlier start): no more looks while science stays off
        self.off_quiet = w == Want::Off && installed && r.is_ok();
        // the wallet's own client did not take a stop (with science on only the first "never" of the CPU is one)
        let stop_refused = self.proc.is_some() && r.is_err() && (w != Want::Run || first_refused);
        if !stop_refused {
            self.refusing_since = None;
        }
        if let Err(e) = r {
            if stop_refused && self.refused_too_long(&e) {
                return w;
            }
            if stop_refused && !first_refused {
                // a client at work: the CPU mode "never" holds the GPU's tasks too, until the stop is taken and the
                // guard gives "auto" back (`first_answer` has already asked a client just started)
                self.cpu_given = false;
                let _ = rpc.set_cpu_mode("never", 0);
            }
            self.boinc = e;
        }
        let tasks = rpc.tasks().ok();
        self.cpu_guard(&rpc, tasks.as_ref());
        if let Some(t) = tasks.as_ref() {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            self.note_done(t, now);
        }
        let t = tasks.unwrap_or_default();
        self.running = t.gpu_running.is_some();
        self.progress = t.gpu_running.flatten();
        self.ready = t.gpu_ready;
        self.downloading = t.gpu_downloading;
        if self.bundle.is_some() {
            self.kessler = rpc
                .projects()
                .ok()
                .and_then(|p| p.into_iter().find(|p| p.url.contains(crate::kessler::HOST)));
        }
        if w == Want::Off && self.bundle.is_some() && !self.setup_hold {
            self.end_client(&rpc);
        }
        w
    }

    /// The BOINC to talk to, and with the bundled client the care that goes with it: Ok(None) when there is
    /// nothing to talk to (yet), and `self.boinc` says why. The bundled client talked to is always the one this
    /// wallet started (only it knows the wallet's password); nothing else on its port is ever driven.
    fn rpc(&mut self, w: Want) -> Result<Option<Boinc>, String> {
        let port = self.port;
        let Some(b) = self.bundle.clone() else {
            self.client = "installed";
            return Boinc::new(port.unwrap_or(PORT), self.boinccmd.as_deref()).map(|b| Some(b.watched(&self.abort)));
        };
        self.client = "bundled";
        // The proxy in Settings changed: the client that uses the old one (or none) leaves, and the next one is started
        // with the new one (`Bundle::start`). BOINC can be told of a proxy while it runs, but not that there is none
        // any more (its `select_proxy_info` keeps the last one), so it is started again for every change.
        if self.proc.as_mut().is_some_and(|p| p.quit_asked.is_none() && p.proxy_changed() && p.running()) {
            if let Some(rpc) = self.own_rpc() {
                self.end_client(&rpc);
            }
        }
        if self.proc.as_mut().is_some_and(|p| p.running()) {
            // One that was asked to leave can be gone at any moment. Wanted again (a sign-in or sign-out, science on), it
            // is not talked to any more: a new one is started once it is gone, or once it has had its time.
            let leaving = self.proc.as_ref().and_then(|p| p.quit_asked).filter(|_| w != Want::Off || self.setup_hold);
            match leaving {
                None => return Ok(self.own_rpc()),
                Some(t) if t.elapsed() <= LEAVE_WAIT => {
                    self.boinc = "starting".into();
                    self.running = false;
                    return Ok(None);
                }
                Some(_) => {
                    if let Some(p) = self.proc.as_mut() {
                        p.kill();
                    }
                }
            }
        }
        if let Some(p) = self.proc.take() {
            // it ended without being asked to: right after its start (its port taken, a crash) is given up on
            if p.quit_asked.is_none() && self.fresh {
                let port = self.bundled_port();
                let why = if self.bundle.as_ref().is_some_and(|b| b.guarded()) {
                    format!("the science client or its guard (setpriv --pdeathsig) ended right after it started (is its port {port} in use?)")
                } else {
                    format!("the science client closed right after it started (is its port {port} in use?)")
                };
                self.give_up(why);
            }
            self.fresh = false;
            self.silent_since = None;
        }
        self.running = false;
        self.progress = None;
        if w == Want::Off && !self.setup_hold {
            self.boinc = "stopped: science is off".into();
            return Ok(None);
        }
        if self.closing {
            self.boinc = "the wallet is closing".into();
            return Ok(None);
        }
        // `boinc` and `start_err` still say why; the person turning science on (or a sign-in) tries again. While
        // science is paused or held nothing is tried again by itself: no science would run, and on a PC where the
        // client is slow to start every try would only look into every WSL distro again (#85).
        if self.gave_up.is_some_and(|t| t.elapsed() < RETRY_AFTER || (w != Want::Run && !self.setup_hold)) {
            return Ok(None);
        }
        match b.start() {
            Ok(p) => {
                self.proc = Some(p);
                self.fresh = true;
                self.refusing_since = None;
                self.cpu_given = false;
                self.silent_since = Some(Instant::now());
                self.gave_up = None;
                self.start_err = None;
                self.boinc = "starting".into();
            }
            Err(e) => {
                self.start_err = Some(e.clone());
                self.boinc = e;
            }
        }
        Ok(None)
    }

    /// For a sign-in or sign-out: the bundled client is wanted up whatever the science switch says. Ok(Some) once it
    /// answers, with its first settings given (CPU and GPU "never" first, the GPU staying so unless science is on and
    /// running; then the CPU guard, after which the CPU mode is "auto"); Ok(None) while it starts or has not taken
    /// them; Err when it cannot start or had to be ended.
    pub fn ensure_client(&mut self) -> Result<Option<Boinc>, String> {
        if self.bundle.is_none() {
            return Err("this wallet has no BOINC of its own on this PC".into());
        }
        if self.closing {
            return Err("the wallet is closing".into());
        }
        self.setup_hold = true;
        // a client that was asked to leave (the last job is just over) may still answer for a moment: an account handed
        // to it now would be lost with it, so it goes first (ended after 30 seconds, as in `end_client`)
        if let Some(p) = self.proc.as_mut() {
            if let Some(t) = p.quit_asked.filter(|_| p.running()) {
                if t.elapsed() <= Duration::from_secs(30) {
                    return Ok(None);
                }
                p.kill();
                self.proc = None;
                self.fresh = false;
                self.silent_since = None;
            }
        }
        let Some(rpc) = self.rpc(Want::Run)? else {
            return match self.start_err.clone() {
                Some(e) => Err(e),
                None => Ok(None),
            };
        };
        let mut cc = match rpc.cc() {
            Ok(cc) => cc,
            Err(e) => {
                let silent = *self.silent_since.get_or_insert_with(Instant::now);
                if silent.elapsed() >= self.silent_limit(Want::Run, &e) {
                    self.give_up(silent_words(&e));
                    return Err(self.boinc.clone());
                }
                return Ok(None);
            }
        };
        self.silent_since = None;
        if self.fresh {
            // the GPU stays stopped while the switch is not on (the next look keeps it so), and is stopped BEFORE
            // the CPU guard lets the CPU mode go to "auto"
            let first = self.first_answer(&rpc, &mut cc, self.last_want.unwrap_or(Want::Off));
            match &first {
                Ok(()) => self.refusing_since = None,
                Err(e) if self.refused_too_long(e) => return Err(self.boinc.clone()),
                Err(_) => {}
            }
            let tasks = rpc.tasks().ok();
            self.cpu_guard(&rpc, tasks.as_ref());
            if first.is_err() {
                return Ok(None);
            }
        }
        Ok(Some(rpc))
    }

    /// The client that answers is the one this wallet started and still runs: only that one is ever given an
    /// account key (it is the only one that knows the wallet's password).
    pub fn owns_client(&mut self) -> bool {
        self.proc.as_mut().is_some_and(|p| p.running())
    }

    /// A sign-in or sign-out job is about to start: the client is not asked to leave until it is over. The person
    /// asked for it, so a client the wallet gave up on is tried again.
    pub fn hold_client(&mut self) {
        self.setup_hold = true;
        self.gave_up = None;
    }

    /// The sign-in or sign-out is over: the client runs only if science is on.
    pub fn release_client(&mut self) {
        self.setup_hold = false;
        self.last = None; // the next look is at once
    }

    /// Science was turned off (or the proxy changed): the client has been told "never" and is asked to exit. A
    /// client that cannot be asked is ended at once; one that does not end by itself within `LEAVE_WAIT` is ended.
    fn end_client(&mut self, rpc: &Boinc) {
        let Some(p) = self.proc.as_mut() else {
            return;
        };
        match p.quit_asked {
            None => {
                // left at CPU "never", so that on its next start nothing runs before the CPU guard has looked
                let _ = rpc.set_cpu_mode("never", 0);
                if rpc.quit().is_ok() {
                    p.quit_asked = Some(Instant::now());
                } else {
                    p.kill();
                    self.proc = None;
                    self.fresh = false;
                    self.silent_since = None;
                }
            }
            Some(t) if t.elapsed() > LEAVE_WAIT => {
                p.kill();
                self.proc = None;
            }
            Some(_) => {}
        }
    }

    /// The wallet quits: science stops with it (and `held` says the wallet stopped it). Bounded: each call here
    /// may take `STOP_BUDGET` at most, three at most, so that it is done within the few seconds Windows gives a
    /// program at log-off and shutdown. The bundled client is told "never" for good and asked to exit; it is ended
    /// if it cannot be asked or has not gone after `STOP_WAIT`.
    ///
    /// Whether a restart into an update may give the GPU back (#213): with the wallet's own client always (only
    /// the wallet sets its modes); with the BOINC on this PC only when this stop took its GPU from a mode that
    /// let it run to "never". A stop already in force there (BOINC Manager's "GPU never" or "Snooze GPU", a
    /// hold) or a BOINC that did not answer gives false: the person's stop is never undone.
    pub fn stop(&mut self, held: &mut bool) -> bool {
        self.closing = true;
        self.abort.store(true, Ordering::SeqCst);
        if self.bundle.is_some() {
            if let Some(mut p) = self.proc.take() {
                let rpc = Boinc::bundled(self.bundled_port(), p.password()).for_stop();
                // The client is ended below whatever it answers, so the stop is always ours: the next start
                // reads "off" and tells the new client "never" (a client too slow to answer here would
                // otherwise come back on its saved "auto").
                *held = true;
                // the lasting stop, whatever the mode in force (a hold in force is not a stop)
                let asked = match rpc.set_gpu_mode("never", 0) {
                    Ok(()) => {
                        let _ = rpc.set_cpu_mode("never", 0); // as in `end_client`
                        rpc.quit().is_ok()
                    }
                    Err(_) => false,
                };
                // the client's own exit is waited for; then everything it started goes too (before the client is
                // collected, so that the group's number cannot have been given to another process); the client
                // itself is ended if it could not be asked or has not gone
                if asked {
                    p.wait_then_end_family(STOP_WAIT);
                } else {
                    p.wait_then_end_family(Duration::ZERO);
                }
            }
            return true;
        }
        let mut stopped_it = false;
        if let Ok(rpc) = Boinc::new(self.port.unwrap_or(PORT), self.boinccmd.as_deref()).map(Boinc::for_stop) {
            // the lasting mode counts: "never" in force now can be a hold that ends by itself
            match rpc.cc() {
                Ok(cc) => {
                    if !cc.stopped_for_good() && rpc.set_gpu_mode("never", 0).is_ok() {
                        *held = true;
                        stopped_it = cc.gpu_mode != 3;
                    }
                }
                // The status call failed or ran out of time (a cold `boinccmd` start, a busy PC). "Never" over
                // an existing "never" does no harm, so it is sent anyway. Whether it changed anything is not
                // known, so an update restart does not give the GPU back (`stopped_it` stays false).
                Err(_) => {
                    if rpc.set_gpu_mode("never", 0).is_ok() {
                        *held = true;
                    }
                }
            }
        }
        stopped_it
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #187: off, or paused by the person, a look starts no temperature helper; on, it reads the temperature.
    #[test]
    fn science_off_or_paused_reads_no_temperature() {
        static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        fn stub() -> Option<u64> {
            READS.fetch_add(1, Ordering::SeqCst);
            Some(50)
        }
        let mut w = Watch {
            temp_reader: Some(stub),
            port: Some(1),
            boinccmd: Some(PathBuf::from("/nonexistent/boinccmd")),
            every: Some(Duration::ZERO),
            ..Default::default()
        };
        let mut held = false;
        assert_eq!(w.step(&mut held, true, false, false, 0, 1000, false, None, 80), Want::Off);
        assert_eq!(w.step(&mut held, false, false, false, 0, 1000, false, None, 80), Want::Off);
        assert_eq!(w.step(&mut held, true, false, true, 2000, 1000, false, None, 80), Want::Paused);
        assert_eq!((READS.load(Ordering::SeqCst), w.temp_c), (0, None));
        assert_eq!(w.step(&mut held, true, true, true, 0, 1000, false, None, 80), Want::Run);
        assert_eq!((READS.load(Ordering::SeqCst), w.temp_c), (1, Some(50)));
        // and a pause that has run out reads it again
        assert_eq!(w.step(&mut held, true, false, true, 900, 1000, false, None, 80), Want::Run);
        assert_eq!(READS.load(Ordering::SeqCst), 2);
        assert!(!reads_temp(false, 0, 1000) && !reads_temp(true, 1001, 1000) && reads_temp(true, 1000, 1000));
    }

    #[test]
    fn the_rule() {
        let w = |on, until, bat, batt, t, hot| want(on, until, 100, bat, batt, t, 80, hot);
        assert_eq!(w(false, 0, false, None, None, false), Want::Off);
        assert_eq!(w(true, 200, false, None, None, false), Want::Paused);
        assert_eq!(w(true, 50, false, None, None, false), Want::Run);
        assert_eq!(w(true, 0, true, Some(true), None, false), Want::Battery);
        assert_eq!(w(true, 0, false, Some(true), None, false), Want::Run);
        assert_eq!(w(true, 0, true, None, Some(80), false), Want::Hot);
        assert_eq!(w(true, 0, true, None, Some(79), false), Want::Run);
        assert_eq!(w(true, 0, true, None, Some(77), true), Want::Hot); // not cool enough yet
        assert_eq!(w(true, 0, true, None, Some(75), true), Want::Run);
        assert_eq!(w(true, 0, true, None, None, false), Want::Run); // no reading: no heat pause starts
        assert_eq!(w(true, 0, true, None, None, true), Want::Hot); // a failed reading does not end one
        assert_eq!(w(false, 0, true, None, None, true), Want::Off);
    }

    // What BOINC 7.24's own `boinccmd --get_cc_status` printed on a real client (captured 2026-12-02).
    const CC_STATUS: &str = "network connection status: don't need connection\nCPU status\n    not suspended\n    \
        current mode: according to prefs\n    perm mode: according to prefs\n    perm becomes current in 0 sec\n\
        GPU status\n    not suspended\n    current mode: MODE\n    perm mode: MODE\n    \
        perm becomes current in 0 sec\nNetwork status\n    not suspended\n    current mode: always\n";

    #[test]
    fn what_boinccmd_prints_is_read_right() {
        let st = |mode: &str| CC_STATUS.replace("MODE", mode);
        assert_eq!(parse_cc_status(&st("according to prefs")), (2, false));
        assert_eq!(parse_cc_status(&st("never")), (3, false)); // the network block says "always": not used
        assert_eq!(parse_cc_status(&st("always")), (1, false));
        let held = st("never").replacen("GPU status\n    not suspended", "GPU status\n    suspended: computer is in use", 1);
        assert_eq!(parse_cc_status(&held), (3, true));
        assert_eq!(parse_cc_status(""), (2, false));
        let tasks = "\n======== Tasks ========\n1) -----------\n   name: a_0\n   resources: 0.9 CPU + 1 NVIDIA GPU\n   \
            active_task_state: EXECUTING\n2) -----------\n   name: b_0\n   resources: 1 CPU\n   \
            active_task_state: EXECUTING\n";
        assert_eq!(running_gpu_task(tasks), Some(None));
        let with = tasks.replace("active_task_state: EXECUTING\n2)", "active_task_state: EXECUTING\n   fraction done: 0.425000\n2)");
        assert_eq!(running_gpu_task(&with), Some(Some(0.425)));
        assert_eq!(running_gpu_task(&with.replace("0.425000", "7")), Some(None)); // not a fraction: not shown
        assert_eq!(running_gpu_task(&tasks.replace("EXECUTING", "SUSPENDED")), None);
        assert_eq!(running_gpu_task(&tasks.replace("1 NVIDIA GPU", "1 CPU")), None);
        assert_eq!(running_gpu_task("\n======== Tasks ========\n"), None);
    }

    /// No BOINC password file is ever read: the wallet's code names the file once, in `bundle.rs`, where its
    /// own client's password is WRITTEN; no other code names it, and no password goes on a command line.
    #[test]
    fn the_wallet_never_reads_a_boinc_password_file() {
        let code = |t: &'static str| t.split("#[cfg(test)]").next().unwrap();
        let sources = [
            ("science.rs", code(include_str!("science.rs"))),
            ("bundle.rs", code(include_str!("bundle.rs"))),
            ("account.rs", code(include_str!("account.rs"))),
            ("kessler.rs", code(include_str!("kessler.rs"))),
            ("backend.rs", code(include_str!("backend.rs"))),
        ];
        for (name, c) in sources {
            assert!(!c.contains("--passwd"), "{name}: a password is passed to boinccmd");
            let named = c.matches("gui_rpc_auth").count();
            assert_eq!(named, usize::from(name == "bundle.rs"), "{name} names BOINC's password file {named} times");
        }
        let b = code(include_str!("bundle.rs"));
        let uses: Vec<&str> = b.lines().filter(|l| l.contains("AUTH_FILE") && !l.contains("const AUTH_FILE")).collect();
        assert!(!uses.is_empty());
        for l in uses {
            assert!(!l.contains("read") && !l.contains("File::open"), "the password file is read: {l}");
        }
    }

    #[test]
    fn the_wallet_talks_to_its_own_client_on_the_bundles_port() {
        let b = |port| {
            let mut b = Bundle::at(PathBuf::from("/x/boinc"), PathBuf::from("/x/boinccmd"), PathBuf::from("/x/data"));
            b.port = port;
            b
        };
        assert_eq!(Watch::with_bundle(Some(b(bundle::MAIN_PORT))).bundled_port(), bundle::MAIN_PORT);
        assert_eq!(Watch::with_bundle(Some(b(bundle::PORT))).bundled_port(), bundle::PORT);
        let mut w = Watch::with_bundle(Some(b(bundle::MAIN_PORT)));
        w.port = Some(31999);
        assert_eq!(w.bundled_port(), 31999, "a test's port comes first");
    }

    #[test]
    fn a_client_just_started_gets_minutes_to_answer_only_while_science_is_wanted() {
        let (start, first) = (START_WAIT, FIRST_WAIT);
        // #85: a client that answers only after 2 minutes is kept
        assert!(FIRST_WAIT >= Duration::from_secs(120) && START_WAIT == Duration::from_secs(60));
        assert_eq!(silent_limit(true, true, "the science client did not answer", start, first), first);
        assert_eq!(silent_limit(true, true, "the science client is not running", start, first), first);
        // it answered before and went quiet
        assert_eq!(silent_limit(false, true, "the science client did not answer", start, first), start);
        // paused, on battery, hot or resting: science the wallet cannot pause must not run
        assert_eq!(silent_limit(true, false, "the science client did not answer", start, first), start);
        // something on its port refused the wallet's password: that is an answer, not a slow start
        let refused = "the program on the science port refused the wallet's password";
        assert_eq!(silent_limit(true, true, refused, start, first), start);
        // a test's shorter first wait never goes under the short one
        assert_eq!(silent_limit(true, true, "x", start, Duration::from_secs(5)), start);
    }

    #[test]
    fn md5_vectors() {
        // RFC 1321 A.5
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(md5_hex(b"message digest"), "f96b697d7cb7938d525a2f31aaf161d0");
        assert_eq!(
            md5_hex(b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn what_the_control_port_answers_is_read_right() {
        let x = "<results><result><resources>1 CPU + 1 NVIDIA GPU</resources><active_task>\
                 <active_task_state>1</active_task_state><fraction_done>0.250000</fraction_done></active_task></result>\
                 <result><resources>1 CPU</resources><active_task><active_task_state>1</active_task_state></active_task>\
                 </result></results>";
        assert_eq!(rpc_gpu_task(x), Some(Some(0.25)));
        assert_eq!(rpc_gpu_task(&x.replace("<active_task_state>1</active_task_state><fraction", "<active_task_state>9</active_task_state><fraction")), None);
        assert_eq!(rpc_gpu_task("<results></results>"), None);
        let p = "<projects><project><master_url>https://kesslerathome.org/</master_url><user_name>Pilot &amp; Goose</user_name>\
                 <team_name></team_name></project><project><user_name>no url</user_name></project></projects>";
        assert_eq!(
            rpc_projects(p),
            vec![Project { url: "https://kesslerathome.org/".into(), user_name: "Pilot & Goose".into(), team_name: String::new() }]
        );
        assert_eq!(esc("a<b>&c"), "a&lt;b&gt;&amp;c");
    }

    /// BOINC 8.2.11 holds every task, the GPU's too, while its CPU mode is "never" (`task_suspend_reason` 4); its
    /// GPU reason is then out of date. That hold is what the screen names, not the stale GPU reason.
    #[test]
    fn what_boinc_holds_and_which_tasks_use_the_cpu_are_read_right() {
        let cc = |task: u32, gpu: u32| {
            format!("<cc_status><task_suspend_reason>{task}</task_suspend_reason><task_mode>3</task_mode>\
                     <gpu_suspend_reason>{gpu}</gpu_suspend_reason><gpu_mode>2</gpu_mode></cc_status>")
        };
        assert_eq!(rpc_cc(&cc(4, 0)), Cc { gpu_mode: 2, gpu_perm: 2, gpu_left: 0, hold: Some("BOINC was told to stop") });
        assert_eq!(rpc_cc(&cc(4, 512)).hold, Some("BOINC was told to stop"));
        assert_eq!(rpc_cc(&cc(0, 512)).hold, Some("another program asked BOINC to wait"));
        assert_eq!(rpc_cc(&cc(0, 0)).hold, None);
        assert_eq!(rpc_cc(&cc(0, 77)).hold, Some("a setting of BOINC's"));
        let cmd = CC_STATUS.replace("MODE", "according to prefs").replacen("CPU status\n    not suspended", "CPU status\n    suspended: user request", 1);
        assert_eq!(parse_cc(&cmd), Cc { gpu_mode: 2, gpu_perm: 2, gpu_left: 0, hold: Some("BOINC was told to stop") });
        assert_eq!(parse_cc(&CC_STATUS.replace("MODE", "never")), Cc { gpu_mode: 3, gpu_perm: 3, gpu_left: 0, hold: None });

        // a GPU task names its GPU (or has a GPU plan class); a CPU task that takes one core has no resources line
        assert!(uses_gpu(Some("0.2 CPUs + 1 NVIDIA GPU"), None) && uses_gpu(Some("1 CPU + 1 AMD/ATI GPU"), None));
        assert!(uses_gpu(Some("0.5 CPUs + 1 Intel GPU (missing)"), None) && uses_gpu(None, Some("opencl_nvidia_101")));
        assert!(uses_gpu(None, Some("cuda_fermi")) && uses_gpu(None, Some("ati14")) && uses_gpu(None, Some("opencl_intel_gpu")));
        assert!(!uses_gpu(None, None) && !uses_gpu(Some("0.5 CPUs"), Some("")) && !uses_gpu(None, Some("native_mt")) && !uses_gpu(None, Some("avx2")));
        assert!(!uses_gpu(None, Some("amd64")) && !uses_gpu(None, Some("x86_64_amd")) && uses_gpu(None, Some("opencl_amd")));
        let r = |name: &str, state: u32, extra: &str| {
            format!("<result><name>{name}</name><project_url>https://kesslerathome.org/</project_url><state>{state}</state>{extra}</result>")
        };
        let gpu = "<plan_class>opencl_nvidia</plan_class><resources>0.2 CPUs + 1 NVIDIA GPU</resources>";
        let run = "<active_task><active_task_state>1</active_task_state><fraction_done>0.5</fraction_done></active_task>";
        let held = "<active_task><active_task_state>9</active_task_state></active_task>";
        let xml = [
            r("g_run", 2, &format!("{gpu}{run}")),
            r("g_held", 2, &format!("{gpu}{held}")),
            r("g_ready", 2, gpu),
            r("g_dl", 1, gpu),
            r("g_done", 5, gpu),
            r("c_ready", 2, "<plan_class></plan_class>"),
            r("c_new &amp; odd", 0, ""),
            r("c_done", 3, ""),
            r("c_aborted", 6, ""),
        ]
        .concat();
        let t = rpc_tasks(&format!("<results>{xml}</results>"));
        assert_eq!(t.gpu_running, Some(Some(0.5)));
        assert_eq!((t.gpu_ready, t.gpu_downloading), (2, 1));
        let url = "https://kesslerathome.org/".to_string();
        assert_eq!(t.cpu, vec![(url.clone(), "c_ready".to_string()), (url, "c_new & odd".to_string())]);
        assert_eq!(rpc_tasks("<results></results>"), Tasks::default());
        // boinccmd's list (a BOINC the person installed): its CPU tasks are its own, never listed to be ended
        let out = "\n======== Tasks ========\n1) -----------\n   name: a\n   state: downloaded\n   resources: 1 CPU + 1 NVIDIA GPU\n\
                   2) -----------\n   name: b\n   state: downloading\n   resources: 1 CPU + 1 NVIDIA GPU\n\
                   3) -----------\n   name: c\n   state: downloaded\n   active_task_state: EXECUTING\n";
        let t = cmd_tasks(out);
        assert_eq!((t.gpu_running, t.gpu_ready, t.gpu_downloading, t.cpu.len()), (None, 1, 1, 0));
    }

    #[test]
    fn finished_gpu_tasks_are_counted_once_and_only_good_ones() {
        let r = |name: &str, state: u32, extra: &str| {
            format!("<result><name>{name}</name><state>{state}</state><plan_class>opencl_nvidia</plan_class><resources>1 NVIDIA GPU</resources>{extra}</result>")
        };
        let xml = [
            r("up", 4, ""),
            r("done", 5, "<completed_time>1800000000</completed_time>"),
            r("err", 3, ""),
            r("abort", 6, ""),
            "<result><name>cpu_done</name><state>5</state></result>".to_string(),
        ]
        .concat();
        let t = rpc_tasks(&format!("<results>{xml}</results>"));
        assert_eq!(t.done, vec![("up".to_string(), None), ("done".to_string(), Some(1_800_000_000))]);
        let c = cmd_tasks("1) -----------\n   name: x\n   state: uploaded\n   resources: 1 NVIDIA GPU\n2) -----------\n   name: y\n   state: compute error\n   resources: 1 NVIDIA GPU\n");
        assert_eq!(c.done, vec![("x".to_string(), None)]);
        let mut w = Watch::default();
        assert_eq!(w.finished_within(3600, 1000), None); // never looked
        let one = |n: &str, when| Tasks { done: vec![(n.to_string(), when)], ..Tasks::default() };
        w.note_done(&one("old", None), 1000); // finished before the first look: not counted
        assert_eq!(w.finished_within(3600, 1000), Some(0));
        w.note_done(&one("old", None), 1100);
        w.note_done(&one("new", None), 1200);
        w.note_done(&one("new", None), 1300); // the same task again: once
        assert_eq!((w.finished_within(3600, 1300), w.finished_within(3600, 1200 + 3601), w.finished_within(86_400, 1200 + 3601)), (Some(1), Some(0), Some(1)));
        w.note_done(&Tasks::default(), 1200 + 86_401);
        assert_eq!(w.finished_within(86_400, 1200 + 86_401), Some(0));
    }

    #[test]
    fn the_lasting_gpu_mode_and_a_temporary_one_are_told_apart() {
        // boinccmd: a 90-second hold over a lasting "auto" (the GPU block only; the CPU block has modes too)
        let hold = CC_STATUS
            .replace("current mode: MODE", "current mode: never")
            .replace("perm mode: MODE\n    perm becomes current in 0 sec", "perm mode: according to prefs\n    perm becomes current in 85 sec");
        let c = parse_cc(&hold);
        assert_eq!((c.gpu_mode, c.gpu_perm, c.gpu_left), (3, 2, 85));
        assert!(!c.stopped_for_good() && !c.stopped_longer_than(HOLD_SECONDS) && c.stopped_longer_than(60));
        // the person's "Snooze GPU" for an hour
        let snooze = hold.replace("in 85 sec", "in 3599 sec");
        assert!(parse_cc(&snooze).stopped_longer_than(HOLD_SECONDS));
        // a lasting stop
        let never = CC_STATUS.replace("MODE", "never");
        assert!(parse_cc(&never).stopped_for_good() && parse_cc(&never).stopped_longer_than(HOLD_SECONDS));
        // the control port says the same in numbers (BOINC prints the delay with decimals)
        let x = "<cc_status><gpu_suspend_reason>4</gpu_suspend_reason><gpu_mode>3</gpu_mode><gpu_mode_perm>2</gpu_mode_perm>\
                 <gpu_mode_delay>84.250000</gpu_mode_delay></cc_status>";
        let c = rpc_cc(x);
        assert_eq!((c.gpu_mode, c.gpu_perm, c.gpu_left), (3, 2, 85));
        assert!(!c.stopped_for_good());
        // a BOINC that does not say its lasting mode: the mode in force is taken as the lasting one
        let c = rpc_cc("<cc_status><gpu_mode>3</gpu_mode></cc_status>");
        assert_eq!((c.gpu_mode, c.gpu_perm, c.gpu_left), (3, 3, 0));
        assert_eq!(rpc_cc("<cc_status><gpu_mode>2</gpu_mode><gpu_mode_delay>-1</gpu_mode_delay></cc_status>").gpu_left, 0);
    }

    #[test]
    fn the_screen_says_why_tasks_that_are_here_do_not_run() {
        let mut w = Watch { boinc: "connected".into(), ..Watch::default() };
        assert_eq!(w.waiting_note(), None); // none here: Kessler sends work when it has some
        w.downloading = 2;
        assert_eq!(w.waiting_note().as_deref(), Some("2 Kessler tasks are downloading."));
        w.ready = 26;
        assert_eq!(w.waiting_note().as_deref(), Some("26 Kessler tasks are here. BOINC starts one on the GPU in a moment."));
        w.hold = Some(hold_words(4));
        assert_eq!(w.waiting_note().as_deref(), Some("26 Kessler tasks are here, but BOINC holds them: BOINC was told to stop."));
        w.ready = 1;
        assert_eq!(w.waiting_note().as_deref(), Some("1 Kessler task is here, but BOINC holds it: BOINC was told to stop."));
        w.running = true;
        assert_eq!(w.waiting_note(), None);
        w.running = false;
        // what the CPU guard has to say
        assert_eq!(w.cpu_note(), None);
        w.cpu_ended = Watch::CPU_ENDED_NOTE;
        assert!(w.cpu_note().unwrap().contains("has ended 3"));
        w.cpu_stuck = true;
        assert!(w.cpu_note().unwrap().starts_with("A Kessler task that would use the CPU could not be ended."));
        w.boinc = "starting".into();
        assert_eq!((w.waiting_note(), w.cpu_note()), (None, None));
    }

    /// The wallet never ends a task on a BOINC the person installed.
    #[test]
    fn tasks_are_ended_only_on_the_wallets_own_client() {
        let b = Boinc::new(31416, Some(Path::new("/nonexistent/boinccmd"))).unwrap();
        assert!(b.abort_task("https://kesslerathome.org/", "x").is_err());
        let mut w = Watch::default(); // no client of its own
        w.cpu_guard(&b, Some(&Tasks { cpu: vec![("u".into(), "x".into())], ..Tasks::default() }));
        assert_eq!((w.cpu_ended, w.cpu_given), (0, false));
    }

    /// A stand-in client on the control port that only obeys its own password (and asks for it on every call,
    /// as the BOINC on the test PC did).
    fn strict_port(password: &'static str) -> (u16, Arc<std::sync::Mutex<Vec<String>>>) {
        use std::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                let mut authed = false;
                loop {
                    let mut buf = Vec::new();
                    let mut b = [0u8; 1];
                    while b[0] != END {
                        if c.read(&mut b).unwrap_or(0) == 0 {
                            break;
                        }
                        buf.push(b[0]);
                    }
                    if buf.is_empty() {
                        break;
                    }
                    let req = String::from_utf8_lossy(&buf).to_string();
                    s2.lock().unwrap().push(req.clone());
                    let ans = if req.contains("<auth1/>") {
                        "<nonce>1700.5</nonce>".to_string()
                    } else if req.contains("<auth2>") {
                        authed = tag(&req, "nonce_hash") == Some(md5_hex(format!("1700.5{password}").as_bytes()).as_str());
                        if authed { "<authorized/>" } else { "<unauthorized/>" }.to_string()
                    } else if !authed {
                        "<unauthorized/>".to_string()
                    } else if req.contains("<get_cc_status/>") {
                        "<cc_status><gpu_mode>3</gpu_mode><gpu_suspend_reason>4</gpu_suspend_reason></cc_status>".to_string()
                    } else if req.contains("<project_attach>") {
                        "<error>no such project: CLIENT-SECRET-WORDS</error>".to_string()
                    } else {
                        "<success/>".to_string()
                    };
                    let _ = c.write_all(format!("<boinc_gui_rpc_reply>\n{ans}\n</boinc_gui_rpc_reply>\n\u{3}").as_bytes());
                }
            }
        });
        (port, seen)
    }

    #[test]
    fn the_wallet_talks_to_its_own_client_with_its_own_password() {
        let (port, seen) = strict_port("the-wallets-own");
        let own = Boinc::bundled(port, Arc::new(Zeroizing::new("the-wallets-own".to_string())));
        assert_eq!(own.gpu_state().unwrap(), (3, true));
        own.set_gpu_mode("never", 90).unwrap();
        own.set_cpu_mode("never", 0).unwrap();
        own.project_op("https://kesslerathome.org/", "update").unwrap();
        own.quit().unwrap();
        assert!(own.set_gpu_mode("sideways", 0).is_err() && own.project_op("https://x/", "rm -rf").is_err());
        // what the client said in an error is not passed on
        assert_eq!(own.attach("https://kesslerathome.org/", "k<ey").unwrap_err(), "the science client refused the request");
        let all = seen.lock().unwrap().join("\n");
        assert!(all.contains("<set_gpu_mode>\n<never/>\n<duration>90</duration>\n</set_gpu_mode>"), "{all}");
        assert!(all.contains("<set_run_mode>\n<never/>"), "{all}");
        assert!(all.contains("<project_update>\n<project_url>https://kesslerathome.org/</project_url>"), "{all}");
        assert!(all.contains("<authenticator>k&lt;ey</authenticator>"), "{all}");
        assert!(!all.contains("the-wallets-own"), "the password itself went over the port: {all}");
        // any other password (BOINC's on this PC, one left over from an earlier BOINC) is refused, in fixed words
        let other = Boinc::bundled(port, Arc::new(Zeroizing::new("LEFTOVER-BOINC-PASSWORD".to_string())));
        assert_eq!(other.gpu_state().unwrap_err(), "the program on the science port refused the wallet's password");
        // nothing listening: plain words
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let free = l.local_addr().unwrap().port();
        drop(l);
        let none = Boinc::bundled(free, Arc::new(Zeroizing::new("x".to_string())));
        assert_eq!(none.gpu_state().unwrap_err(), "the science client is not running");
    }

    #[test]
    fn a_program_on_the_port_that_answers_one_byte_at_a_time_cannot_hold_a_call_for_long() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut c, _)) = l.accept() {
                let mut b = [0u8; 256];
                let _ = c.read(&mut b);
                for _ in 0..200 {
                    if c.write_all(b"x").is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        });
        let mut rpc = Boinc::bundled(port, Arc::new(Zeroizing::new("x".to_string())));
        rpc.budget = Duration::from_millis(900);
        let t = Instant::now();
        assert!(rpc.gpu_state().is_err());
        assert!(t.elapsed() < Duration::from_secs(3), "the call took {:?}", t.elapsed());
    }

    #[cfg(unix)]
    mod stand_in {
        use super::super::*;
        use std::os::unix::fs::PermissionsExt;

        pub struct Fake {
            pub dir: PathBuf,
            pub exe: PathBuf,
            pub data: PathBuf,
            pub log: PathBuf,
            _one: std::sync::MutexGuard<'static, ()>,
        }
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

        /// A stand-in `boinccmd` for BOINC's real one: it answers the way 7.24 does, only controls (like the
        /// real one) when it is started in a folder that has a login file, and logs where it ran and with what.
        pub fn fake(tag: &str, tasks: &str) -> Fake {
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            let dir = std::env::temp_dir().join(format!("goose-fake-boinc-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let data = dir.join("data");
            std::fs::create_dir_all(&data).unwrap();
            // macOS: the temp folder is a link; the stand-in logs its real folder (`$PWD`)
            let (dir, data) = (std::fs::canonicalize(&dir).unwrap(), std::fs::canonicalize(&data).unwrap());
            std::fs::write(data.join("client_state.xml"), "<client_state/>").unwrap();
            std::fs::write(data.join("gui_rpc_auth.cfg"), "CANARY-PASSWORD-NOT-FOR-THE-WALLET\n").unwrap();
            let (log, mode) = (dir.join("log.txt"), dir.join("mode.txt"));
            std::fs::write(&mode, "according to prefs").unwrap();
            let exe = dir.join("boinccmd");
            let script = format!(
                "#!/bin/sh\necho \"$PWD|$*\" >> '{log}'\n\
                 case \"$*\" in\n\
                 *--get_cc_status*) printf '%s\\n' \"{cc}\" | sed \"s/MODE/$(cat '{mode}')/g\" ;;\n\
                 *--set_gpu_mode*) if [ ! -f gui_rpc_auth.cfg ]; then echo 'Operation failed: authentication error'; exit 101; fi\n\
                   case \"$*\" in *never*) printf never > '{mode}';; *always*) printf always > '{mode}';; *) printf 'according to prefs' > '{mode}';; esac ;;\n\
                 *--get_tasks*) printf '%s\\n' \"{tasks}\" ;;\n\
                 *--sleep*) sleep 30 ;;\n\
                 esac\n",
                log = log.display(),
                mode = mode.display(),
                cc = super::CC_STATUS.replace('"', "\\\""),
                tasks = tasks,
            );
            // `cp` makes the program's file, not this process: a program that another test starts while this process has
            // the file open to write it would get a copy of that open file, and until it is gone Linux refuses to
            // start the stand-in ("Text file busy")
            let text = dir.join("boinccmd.txt");
            std::fs::write(&text, script).unwrap();
            assert!(std::process::Command::new("cp").arg(&text).arg(&exe).status().unwrap().success());
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
            Fake { dir, exe, data, log, _one }
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_wallet_drives_boinc_through_boinccmd_and_never_opens_the_password() {
        let tasks = "1) -----------\n   resources: 0.9 CPU + 1 NVIDIA GPU\n   active_task_state: EXECUTING";
        let f = stand_in::fake("drive", tasks);
        let b = Boinc::open(31416, Some(&f.exe), &[PathBuf::from("/nonexistent"), f.data.clone()]).unwrap();
        assert_eq!(b.gpu_state().unwrap(), (2, false));
        assert!(b.gpu_task().unwrap().is_some());
        b.set_gpu_mode("never", 0).unwrap();
        assert_eq!(b.gpu_state().unwrap().0, 3);
        b.set_gpu_mode("auto", 0).unwrap();
        assert_eq!(b.gpu_state().unwrap().0, 2);
        b.set_gpu_mode("always", 0).unwrap();
        assert_eq!(b.gpu_state().unwrap().0, 1);
        let log = std::fs::read_to_string(&f.log).unwrap();
        // started in BOINC's data folder, on the right port, and no password in any argument
        assert!(log.lines().all(|l| l.starts_with(&format!("{}|", f.data.display()))), "{log}");
        assert!(log.contains("--host 127.0.0.1:31416 --set_gpu_mode never 0"), "{log}");
        assert!(!log.contains("CANARY") && !log.contains("passwd"), "{log}");
        let _ = std::fs::remove_dir_all(&f.dir);
    }

    #[cfg(unix)]
    #[test]
    fn boinccmd_refusing_the_login_gets_plain_words_and_none_of_its_text() {
        let f = stand_in::fake("noauth", "");
        std::fs::remove_file(f.data.join("gui_rpc_auth.cfg")).unwrap();
        let b = Boinc::open(31416, Some(&f.exe), std::slice::from_ref(&f.data)).unwrap();
        assert!(b.gpu_state().is_ok()); // looking needs no login
        let e = b.set_gpu_mode("never", 0).unwrap_err();
        assert_eq!(e, "BOINC would not let this account control it (on Linux: add yourself to the boinc group)");
        assert!(Boinc::new(31416, Some(Path::new("/nonexistent/boinccmd"))).unwrap().gpu_state().is_err());
        let _ = std::fs::remove_dir_all(&f.dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_boinccmd_that_hangs_cannot_hold_a_call_for_long() {
        let f = stand_in::fake("hang", "");
        let mut b = Boinc::open(31416, Some(&f.exe), std::slice::from_ref(&f.data)).unwrap();
        b.budget = Duration::from_millis(600);
        let t = Instant::now();
        assert_eq!(b.cmd(&["--sleep"]).unwrap_err(), "BOINC did not answer in time");
        assert!(t.elapsed() < Duration::from_secs(3), "the call took {:?}", t.elapsed());
        let _ = std::fs::remove_dir_all(&f.dir);
    }
}
