//! The BOINC client the wallet runs as its own: where it is, what it must be, how it is started and how it
//! ends. See UI-CONTRACT.md ("Science") and node/docs/BOINC.md.
//!
//! - Windows: `boinc.exe` (the client) and `boinccmd.exe` (its own command-line tool) sit in the `boinc` folder
//!   beside the wallet. The wallet runs them only if both are exactly the pinned official BOINC files (SHA-256,
//!   `node/tools/boinc-pins.json`), checked again just before every start.
//! - Linux: the wallet ships no BOINC; it runs the one the distribution installed (`/usr/bin/boinc`, else
//!   `/usr/bin/boinc_client`). Every distribution builds its own, so there is no pin
//!   to compare with. The wallet runs the file only if it is a regular file owned by root that neither its group
//!   nor anyone else can write (checked again just before every start): whoever could swap such a file is
//!   already root. The package is used as a program, never as the service it also sets up.
//! - The client has its own data folder and its own control port. It never touches a BOINC the person
//!   installed (`C:\Program Files\BOINC`, `C:\ProgramData\BOINC`, the Linux service and its `/var/lib/boinc*`).
//! - It is started hidden, with the PC's name and address kept from the project's server, and no contact
//!   with BOINC's reference site. Its settings are written by the wallet into its own folder: the CPU is
//!   never used (the wallet ends every CPU task), GPU science follows the wallet's switch only.
//! - It ends with the wallet, even when the wallet is killed. Windows: the client belongs to a job object
//!   that ends it when the wallet's last handle to the job closes. Linux: the client is started through
//!   util-linux's `setpriv --pdeathsig KILL`, so the kernel kills it when the wallet is gone (see `job`
//!   for why that is correct). Without `setpriv` the wallet has no client of its own on Linux, because it could
//!   not promise that, and `Bundle::find` says "none" (the BOINC already on the PC is then driven as before).
//!
//! - The wallet talks to it over its control port (BOINC's GUI RPC on 127.0.0.1:31428, mainnet 31429, +10 inside WSL) with a password the
//!   wallet makes itself, fresh before every start, and writes into the client's own folder for the client to
//!   load. The wallet never reads a BOINC password file (its own or any other BOINC's): it already holds the
//!   one it wrote, in memory only. So a BOINC installed on the PC, or one left over in `C:\ProgramData\BOINC`
//!   with its own password, cannot get in the way.

use goose_node::net::client::Proxy;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The bundled client's control port on the goosecoin-3 networks (the goosecoin-2 wallet's bundled BOINC uses 31418;
/// BOINC's own is 31416).
pub const PORT: u16 = 31428;
/// The bundled client's control port on goosecoin-main and its rehearsal network: one of its own, so that a testnet
/// wallet's client and a mainnet wallet's client can run on one PC at the same time. The port is given to the client
/// at every start (`--gui_rpc_port`) and saved nowhere, so an existing install simply uses it from its next start.
pub const MAIN_PORT: u16 = 31429;

/// How far a Linux wallet inside WSL moves its client's port (#107). WSL's localhost forwarding puts a port opened
/// in a distro on Windows' 127.0.0.1 too, where a Windows wallet of the same network has its own client on the
/// network's port: the WSL one takes the network's port + 10 (31438, mainnet 31439), so the two never meet. Like the
/// port itself it is given at every start and saved nowhere.
pub const WSL_SHIFT: u16 = 10;

/// The bundled client's control port for a network (the same split as `science_root`).
pub fn port_for(net: &str) -> u16 {
    if net.starts_with("goosecoin-main") {
        MAIN_PORT
    } else {
        PORT
    }
}

/// The port the client gets on this PC: `port_for` the network, moved by `WSL_SHIFT` inside WSL.
pub fn port_here(net: &str, wsl: bool) -> u16 {
    port_for(net) + if wsl { WSL_SHIFT } else { 0 }
}

/// This Linux runs inside WSL: any one of WSL's markers is enough, because each can be missing alone (no
/// `WSL_DISTRO_NAME` under sudo or a service; no interop entry when interop is off): the variable WSL sets in every
/// distro, its interop entry, or a kernel release that names Microsoft (WSL's kernels do, e.g. "6.6.87.2-microsoft-standard-WSL2").
pub fn wsl_markers(distro_var: Option<&str>, interop: bool, osrelease: &str) -> bool {
    distro_var.is_some_and(|v| !v.trim().is_empty()) || interop || osrelease.to_ascii_lowercase().contains("microsoft")
}

#[cfg(target_os = "linux")]
fn in_wsl() -> bool {
    let var = std::env::var("WSL_DISTRO_NAME").ok();
    let interop = ["/proc/sys/fs/binfmt_misc/WSLInterop", "/proc/sys/fs/binfmt_misc/WSLInterop-late"].iter().any(|p| Path::new(p).exists());
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    wsl_markers(var.as_deref(), interop, &release)
}

/// SHA-256 of the pinned official BOINC 8.2.11 files; the same numbers as `node/tools/boinc-pins.json`
/// (a test compares them).
pub const BOINC_EXE_SHA256: &str = "a128537e55b82df661d09d982e74691eba59c306a4e3212a0ffa2eab7aad978d";
pub const BOINCCMD_EXE_SHA256: &str = "fd04449c587817c4fc7240cd88117fe3680ff226f2f928fa86987d24b986b413";

/// The client's global settings, as the wallet wants them (written before every start). Science runs on the
/// GPU only: BOINC may use one CPU core at most (1% rounds down to BOINC's floor of one), which feeds the GPU,
/// and the wallet ends any task that would compute on the CPU (`science.rs`, `Watch::cpu_guard`). The wallet's
/// own switch is the only authority over the GPU, so BOINC's own holds for "computer in use", "on battery" and
/// "CPU busy" (the wallet's own mining keeps the CPU busy) are off; science keeps to 15 GB of disk.
const GLOBAL_PREFS_OVERRIDE: &str = "<global_preferences>\n  <run_if_user_active>1</run_if_user_active>\n  \
    <run_gpu_if_user_active>1</run_gpu_if_user_active>\n  <run_on_batteries>1</run_on_batteries>\n  \
    <max_ncpus_pct>1</max_ncpus_pct>\n  <niu_max_ncpus_pct>1</niu_max_ncpus_pct>\n  \
    <suspend_cpu_usage>0</suspend_cpu_usage>\n  <niu_suspend_cpu_usage>0</niu_suspend_cpu_usage>\n  \
    <work_buf_min_days>0.1</work_buf_min_days>\n  \
    <work_buf_additional_days>0.25</work_buf_additional_days>\n  <disk_max_used_gb>15</disk_max_used_gb>\n  \
    <disk_min_free_gb>5</disk_min_free_gb>\n</global_preferences>\n";

/// The file the client loads its control password from at its start. The wallet only ever WRITES it (its own
/// password, into its own client's folder); nothing in the wallet reads it.
const AUTH_FILE: &str = "gui_rpc_auth.cfg";

/// A fresh control password for one start of the client: 32 hex characters (128 random bits), like BOINC's own.
fn new_password() -> Result<Zeroizing<String>, String> {
    let r = Zeroizing::new(goose_wallet::keys::random32().map_err(|e| format!("cannot make the science client's password: {e}"))?);
    Ok(Zeroizing::new(goose_update::hex(&r[..16])))
}

/// Writes the client's control password into its folder (replacing any earlier one), readable by this
/// account only.
fn write_password(dir: &Path, pw: &str) -> Result<(), String> {
    write_password_with(dir, pw, |p| std::fs::remove_file(p))
}

/// `write_password`, with the remove of the old file given (a test makes it fail the way Windows can).
///
/// A new file is made where it can be, so an old one's permissions are not kept. On Windows the old one cannot
/// always be removed: a program that has it open (a virus scan, the search indexer, a client that is still ending)
/// stops a remove but not a write. A new file then meets the old one ("The file exists", os error 80, or "access
/// denied" while its remove waits), so the old file is written over in place instead (`over_old`).
fn write_password_with(dir: &Path, pw: &str, remove: fn(&Path) -> std::io::Result<()>) -> Result<(), String> {
    use std::io::Write;
    let path = dir.join(AUTH_FILE);
    let gone = remove(&path);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    match o.open(&path) {
        Err(_) if gone.is_err() => over_old(&path),
        f => f,
    }
    .and_then(|mut f| f.write_all(pw.as_bytes()))
    .map_err(|e| format!("cannot write the science client's password: {e}"))
}

/// The old password file, opened to be written over (emptied first): a plain file only, never a link or a folder,
/// its read-only mark taken off (on Unix: made this account's only).
fn over_old(path: &Path) -> std::io::Result<std::fs::File> {
    let m = std::fs::symlink_metadata(path)?;
    if !m.is_file() {
        return Err(std::io::Error::other("its old file is not a plain file"));
    }
    let mut perm = m.permissions();
    #[cfg(unix)]
    std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o600);
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    std::fs::set_permissions(path, perm)?;
    std::fs::OpenOptions::new().write(true).truncate(true).open(path)
}

/// The client's own options, with the wallet's proxy when there is one. BOINC reads this file at its start, before any
/// contact (8.2.11: `read_config_file`, then `proxy_info_startup`), and sends all its requests to that proxy:
///
/// - `socks5_remote_dns`: the SOCKS proxy looks the names up, not this PC (`CURLPROXY_SOCKS5_HOSTNAME`). An HTTP
///   proxy always does.
/// - `no_autodetect`: Windows is not asked for a proxy of its own (that question can look names up on the network).
///
/// A proxy BOINC may read another way than the wallet does is an error, so the client is not started without it.
fn cc_config(proxy: Option<&Proxy>) -> Result<String, String> {
    let proxy = match proxy {
        None => String::new(),
        Some(p) => {
            let (kind, host, port) = match p {
                Proxy::Socks5 { host, port } => ("socks", host, port),
                Proxy::Http { host, port } => ("http", host, port),
            };
            if !host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c)) {
                return Err("science cannot use the proxy in Settings: its address has characters BOINC may not take".into());
            }
            // libcurl takes an IPv6 address in brackets only
            let host = if host.contains(':') { format!("[{host}]") } else { host.clone() };
            let dns = if kind == "socks" { "      <socks5_remote_dns>1</socks5_remote_dns>\n" } else { "" };
            format!(
                "    <proxy_info>\n      <{kind}_server_name>{host}</{kind}_server_name>\n      \
                 <{kind}_server_port>{port}</{kind}_server_port>\n{dns}      <no_autodetect>1</no_autodetect>\n    \
                 </proxy_info>\n"
            )
        }
    };
    Ok(format!(
        "<cc_config>\n  <options>\n    <dont_contact_ref_site>1</dont_contact_ref_site>\n{proxy}  </options>\n</cc_config>\n"
    ))
}

/// The client the wallet runs: its program(s) and its data folder.
#[derive(Clone, Debug)]
pub struct Bundle {
    pub boinc: PathBuf,
    /// BOINC's command-line tool. Windows: shipped and checked with the client. Linux: the distribution's, beside
    /// the client, neither checked nor run. The wallet itself talks to the port.
    pub boinccmd: PathBuf,
    /// The client's data folder.
    pub data: PathBuf,
    /// Whether the program(s) are checked before every start (always, except in tests): Windows against the
    /// pinned hashes, Linux for owner and permissions.
    check: bool,
    /// Linux: the `setpriv` that starts the client so that it ends with the wallet (None: started directly, as
    /// the stand-ins of tests are).
    guard: Option<PathBuf>,
    /// The client's control port (`port_for` the wallet's network; `PORT` for the stand-ins of tests).
    pub port: u16,
}

#[cfg(windows)]
fn sha_hex(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(goose_update::hex(&goose_update::sha256(&bytes)))
}

/// A program the wallet may run from a system folder: a regular file that `owner` (root: 0) owns and that nobody
/// else can write (neither group nor others). Whoever could replace such a file could do anything on the PC
/// already, so running it adds no risk. The owner is a parameter only so that a test can stand in for root.
/// Symbolic links are followed: the file judged, and every folder above it, are the real ones the link leads to.
#[cfg(unix)]
fn trusted_as(path: &Path, owner: u32) -> Result<(), String> {
    trusted_in(path, owner, Path::new("/"))
}

/// `trusted_as`, with the folders above the file checked up to `top` (a test stands in for `/` with its own folder).
/// Whoever can write any folder on the way can swap the file (or a link in the way) between the check and the start.
#[cfg(unix)]
fn trusted_in(path: &Path, owner: u32, top: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let refuse = || {
        format!(
            "{} is not a program this wallet will run (it must be a plain file owned by root that nobody else can change)",
            path.display()
        )
    };
    let real = std::fs::canonicalize(path).map_err(|_| format!("{} cannot be read", path.display()))?;
    let m = std::fs::metadata(&real).map_err(|_| format!("{} cannot be read", path.display()))?;
    if !m.is_file() || m.uid() != owner || m.mode() & 0o022 != 0 {
        return Err(refuse());
    }
    for d in real.ancestors().skip(1).take_while(|d| d.starts_with(top)) {
        match std::fs::metadata(d) {
            Ok(d) if d.uid() == owner && d.mode() & 0o022 == 0 => {}
            _ => return Err(refuse()),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn trusted(path: &Path) -> Result<(), String> {
    trusted_as(path, 0)
}

/// The first of these that is a file.
#[cfg(target_os = "linux")]
fn first_file(names: &[&str]) -> Option<PathBuf> {
    names.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// Like `first_file`, but one that passes `trusted` wins over an earlier one that does not.
#[cfg(target_os = "linux")]
fn first_trusted(names: &[&str]) -> Option<PathBuf> {
    names.iter().map(PathBuf::from).find(|p| trusted(p).is_ok()).or_else(|| first_file(names))
}

/// Where the distribution's BOINC client may be, best first (Debian, Fedora, Arch and openSUSE put it in
/// `/usr/bin`, as `boinc` and sometimes `boinc_client`; `/usr/local/bin` is left out: on Debian it is not root-only).
#[cfg(target_os = "linux")]
const DISTRO_CLIENTS: [&str; 2] = ["/usr/bin/boinc", "/usr/bin/boinc_client"];

/// util-linux's `setpriv` (in `/usr/bin` or `/usr/sbin`, merged `/usr` or not).
#[cfg(target_os = "linux")]
const SETPRIV: [&str; 4] = ["/usr/bin/setpriv", "/usr/sbin/setpriv", "/bin/setpriv", "/sbin/setpriv"];

/// Whether this `setpriv` can set the parent-death signal (util-linux before 2.33 cannot: the client would end at
/// once and the screen would blame its port). Without it the wallet has no client of its own and falls back.
#[cfg(target_os = "linux")]
fn has_pdeathsig(setpriv: &Path) -> bool {
    Command::new(setpriv)
        .arg("--help")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("--pdeathsig"))
}

/// Under WSL the Windows driver's CUDA library lives here. It is in the loader's cache under `libcuda.so.1`, but
/// BOINC looks its GPUs up by opening `libcuda.so`, which the cache does not list: with the folder in the client's
/// library path the PC's NVIDIA GPU is found, without it BOINC says "No usable GPUs found" (tested, WSL2 Fedora).
#[cfg(target_os = "linux")]
const WSL_LIBS: &str = "/usr/lib/wsl/lib";

/// `LD_LIBRARY_PATH` for the client with the WSL folder added at its end, or None when nothing is to change (not
/// WSL: no `libcuda.so` there; or the folder is in it already). Native Linux is not touched.
#[cfg(target_os = "linux")]
fn with_wsl_libs(current: Option<std::ffi::OsString>, wsl: bool) -> Option<std::ffi::OsString> {
    if !wsl {
        return None;
    }
    let mut v = current.unwrap_or_default();
    if v.to_string_lossy().split(':').any(|d| d == WSL_LIBS) {
        return None;
    }
    if !v.is_empty() {
        v.push(":");
    }
    v.push(WSL_LIBS);
    Some(v)
}

impl Bundle {
    /// Whether the client is started through `setpriv` (so that it ends with the wallet).
    pub fn guarded(&self) -> bool {
        self.guard.is_some()
    }

    /// The wallet's own BOINC client, if this PC has one to give it. Windows: the `boinc` folder beside the
    /// program, holding exactly the pinned files. Linux: the distribution's client, if `setpriv` is there to tie
    /// it to the wallet. Anything else is "no bundle" (the BOINC installed on the PC is then driven instead).
    pub fn find(net: &str) -> Option<Bundle> {
        Self::find_here(net)
    }

    #[cfg(windows)]
    fn find_here(net: &str) -> Option<Bundle> {
        let dir = std::env::current_exe().ok()?.parent()?.join("boinc");
        let b = Bundle { boinc: dir.join("boinc.exe"), boinccmd: dir.join("boinccmd.exe"), data: data_dir(net)?, check: true, guard: None, port: port_for(net) };
        // a folder that is there but wrong is still the bundle (its start refuses it with words): the wallet must
        // never fall back to driving a BOINC the person installed
        dir.is_dir().then_some(b)
    }

    #[cfg(target_os = "linux")]
    fn find_here(net: &str) -> Option<Bundle> {
        let guard = first_trusted(&SETPRIV).filter(|g| has_pdeathsig(g))?;
        // a client that is there but not trusted is still the client (its start refuses it with words)
        let boinc = first_trusted(&DISTRO_CLIENTS)?;
        let boinccmd = boinc.with_file_name("boinccmd");
        // run (and check) the real files, not links to them: nothing in between can be swapped after the check
        let real = |p: PathBuf| std::fs::canonicalize(&p).unwrap_or(p);
        let (guard, boinc) = (real(guard), real(boinc));
        Some(Bundle { boinc, boinccmd, data: data_dir(net)?, check: true, guard: Some(guard), port: port_here(net, in_wsl()) })
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn find_here(_net: &str) -> Option<Bundle> {
        None
    }

    /// Stand-ins for the real programs (tests): not checked, and started directly.
    pub fn at(boinc: PathBuf, boinccmd: PathBuf, data: PathBuf) -> Bundle {
        Bundle { boinc, boinccmd, data, check: false, guard: None, port: PORT }
    }

    /// A bundle of these programs that IS checked as a real one is (a test of the check itself).
    pub fn find_checked_for_test(boinc: PathBuf, boinccmd: PathBuf, data: PathBuf) -> Bundle {
        Bundle { boinc, boinccmd, data, check: true, guard: None, port: PORT }
    }

    /// The program(s) are what the wallet will run (always true for a test bundle). Windows: both are the pinned
    /// files. Elsewhere: the client (and `setpriv`) is a root-owned file nobody else can write.
    pub fn verify(&self) -> Result<(), String> {
        if !self.check {
            return Ok(());
        }
        #[cfg(windows)]
        for (p, want) in [(&self.boinc, BOINC_EXE_SHA256), (&self.boinccmd, BOINCCMD_EXE_SHA256)] {
            match sha_hex(p) {
                Some(h) if h == want => {}
                Some(_) => return Err(format!("{} is not the BOINC file this wallet was made for", p.display())),
                None => return Err(format!("{} cannot be read", p.display())),
            }
        }
        #[cfg(unix)]
        for p in std::iter::once(&self.boinc).chain(self.guard.as_ref()) {
            trusted(p)?;
        }
        Ok(())
    }

    /// Writes the wallet's settings for the client into its folder (never anything of the person's: this folder
    /// is the wallet's own), with `pw` as the control password the client loads when it starts, and the wallet's proxy.
    fn prepare(&self, pw: &str, proxy: Option<&Proxy>) -> Result<(), String> {
        let cc_config = cc_config(proxy)?;
        std::fs::create_dir_all(&self.data).map_err(|e| format!("cannot make the science folder: {e}"))?;
        #[cfg(unix)]
        {
            // this account only: the folder holds the client's account key and its password file
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.data, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("cannot protect the science folder: {e}"))?;
        }
        for (name, text) in [("global_prefs_override.xml", GLOBAL_PREFS_OVERRIDE), ("cc_config.xml", &cc_config)] {
            std::fs::write(self.data.join(name), text).map_err(|e| format!("cannot write {name}: {e}"))?;
        }
        write_password(&self.data, pw)
    }

    /// Starts the client, hidden, with its own folder, port, a new control password and the wallet's proxy. It does
    /// not wait for it.
    pub fn start(&self) -> Result<Proc, String> {
        self.verify()?;
        let password = Arc::new(new_password()?);
        let proxy = goose_node::net::client::proxy();
        self.prepare(&password, proxy.as_ref())?;
        // Linux: `setpriv --pdeathsig KILL -- boinc ...` (setpriv sets the signal, then becomes the client, same pid)
        let mut cmd = match &self.guard {
            Some(setpriv) => {
                let mut c = Command::new(setpriv);
                c.args(["--pdeathsig", "KILL", "--"]).arg(&self.boinc);
                c
            }
            None => Command::new(&self.boinc),
        };
        cmd.arg("--dir")
            .arg(&self.data)
            .arg("--gui_rpc_port")
            .arg(self.port.to_string())
            // another BOINC on this PC (its own service) must not stop this one from starting
            .arg("--allow_multiple_clients")
            // this PC's name and local address stay off the project's server; no project list or version fetch
            .arg("--suppress_net_info")
            .arg("--no_info_fetch")
            .arg("--redirectio")
            .current_dir(&self.data)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if proxy.is_some() {
            // libcurl, in BOINC, would go around the proxy it was given for the hosts these name
            cmd.env_remove("NO_PROXY").env_remove("no_proxy");
        }
        #[cfg(target_os = "linux")]
        {
            // its own process group (also a stand-in client's), so that ending it reaches the science apps it
            // started too (see `Proc::kill`, `Proc::end_family`)
            std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        }
        #[cfg(target_os = "linux")]
        if self.guard.is_some() {
            if let Some(v) = with_wsl_libs(std::env::var_os("LD_LIBRARY_PATH"), Path::new(WSL_LIBS).join("libcuda.so").is_file()) {
                cmd.env("LD_LIBRARY_PATH", v);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000 | 0x0000_0200); // no window, own process group
        }
        let tied_by_launch = self.guard.is_some();
        let child = job::spawn(cmd, tied_by_launch).map_err(|e| format!("BOINC would not start: {e}"))?;
        let tied = tied_by_launch || job::tie(&child);
        Ok(Proc { child, started: Instant::now(), tied, quit_asked: None, password, proxy, reaped: false })
    }
}

/// The folder above `science` for a network: the goosecoin-3 networks keep `GOOSECOIN-3`; goosecoin-main and its
/// rehearsal network get `GOOSECOIN-MAIN` (not `GOOSECOIN`: that is the goosecoin-2 wallet's folder), so the two never share a client folder.
pub fn science_root(net: &str) -> &'static str {
    if net.starts_with("goosecoin-main") {
        "GOOSECOIN-MAIN"
    } else {
        "GOOSECOIN-3"
    }
}

/// The client's data folder: `%LOCALAPPDATA%\GOOSECOIN-3\science` (not in the roaming folder: it holds gigabytes
/// that must not follow a person around a domain).
#[cfg(windows)]
fn data_dir(net: &str) -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join(science_root(net)).join("science"))
}

/// The client's data folder: `$XDG_DATA_HOME/GOOSECOIN-3/science`, else `~/.local/share/GOOSECOIN-3/science`.
/// Never BOINC's own `/var/lib/boinc*` or `~/BOINC`.
#[cfg(target_os = "linux")]
fn data_dir(net: &str) -> Option<PathBuf> {
    data_dir_in(net, std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
}

#[cfg(target_os = "linux")]
fn data_dir_in(net: &str, xdg: Option<std::ffi::OsString>, home: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let base = xdg
        .map(PathBuf::from)
        .filter(|p| p.is_absolute()) // the XDG rule: a relative value is ignored
        .or_else(|| home.map(|h| PathBuf::from(h).join(".local").join("share")))?;
    Some(base.join(science_root(net)).join("science"))
}

/// A client this wallet started.
pub struct Proc {
    child: Child,
    pub started: Instant,
    /// Whether the client ends with the wallet whatever happens (Windows: it belongs to the wallet's job
    /// object; Linux: it was started with a parent-death signal).
    pub tied: bool,
    /// When the client was last asked to exit.
    pub quit_asked: Option<Instant>,
    /// The control password this start of the client was given (held in memory only, wiped when dropped).
    password: Arc<Zeroizing<String>>,
    /// The wallet's proxy when this client was started: the one it uses until it ends.
    proxy: Option<Proxy>,
    /// The client has been collected (`try_wait` saw it end): its process number may belong to another process now,
    /// so its group is never signalled again.
    reaped: bool,
}

impl Proc {
    /// The control password this client was started with.
    pub fn password(&self) -> Arc<Zeroizing<String>> {
        self.password.clone()
    }

    /// The wallet's proxy is another one now than the one this client was started with.
    pub fn proxy_changed(&self) -> bool {
        self.proxy != goose_node::net::client::proxy()
    }

    /// The client's process id (the same process that was started, also after `setpriv` has become the client).
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn running(&mut self) -> bool {
        if self.reaped {
            return false;
        }
        match self.child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) => {
                self.reaped = true;
                false
            }
            Err(_) => false,
        }
    }

    /// The client's process number while it runs (the GPU work dial looks only below it).
    pub fn pid(&mut self) -> Option<u32> {
        self.running().then(|| self.child.id())
    }

    /// Ends the client at once. Linux: its whole process group goes with it (its science apps too). Only a `kill -9`
    /// of the wallet, which no code of the wallet's can catch, leaves the apps to find their client gone by
    /// themselves (BOINC's apps stop within about 30 seconds of losing it).
    pub fn kill(&mut self) {
        self.kill_group();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Linux: SIGKILL to the client's process group (its own, made at the start: the group's number is the client's
    /// process number, which no other process can have while the client is not collected or the group has members).
    /// Asked of the system directly: through the `kill` program it did nothing where that program is missing or not
    /// root's (a container or sandbox with its own user numbers), and what the client started went on after the quit.
    #[cfg(target_os = "linux")]
    fn kill_group(&self) {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        const SIGKILL: i32 = 9;
        if self.child.id() > 1 && !self.reaped {
            // SAFETY: `kill` with a valid signal; the group is the client's own (above), and never 0 or 1
            unsafe { kill(-(self.child.id() as i32), SIGKILL) };
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn kill_group(&self) {}

    /// The wallet quits: ends what the client left running below it. Unix: the client's own process group, which
    /// holds all it started. Windows: the wallet's job object, which holds the client and all that it started (it is
    /// not used again, so this is for the end only).
    pub fn end_family(&mut self) {
        self.kill_group();
        #[cfg(windows)]
        if self.tied {
            job::end_all();
        }
    }

    /// The quit: waits up to `t` for the client to end, then ends everything it started, then (if it did not end in
    /// time) the client itself; true if it ended by itself. On Linux the client is not collected before its group
    /// is ended (`gone_uncollected`), so that the group's number cannot belong to another process by then.
    pub fn wait_then_end_family(&mut self, t: Duration) -> bool {
        let end = Instant::now() + t;
        let gone = loop {
            if self.gone_uncollected() {
                break true;
            }
            if Instant::now() >= end {
                break false;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        self.end_family();
        if gone {
            let _ = self.child.wait();
        } else {
            self.kill();
        }
        gone
    }

    /// Has the client ended? Linux: looked at without collecting it (it stays a zombie, which keeps its number
    /// from any other process, until `wait`).
    #[cfg(target_os = "linux")]
    fn gone_uncollected(&mut self) -> bool {
        let state = std::fs::read_to_string(format!("/proc/{}/stat", self.child.id()))
            .ok()
            .and_then(|t| t.rsplit_once(')').and_then(|(_, rest)| rest.trim().chars().next()));
        match state {
            Some('Z') | Some('X') => true,
            // /proc cannot be read: ask the system itself (this may collect the client, which `reaped` records)
            None => !self.running(),
            _ => false,
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn gone_uncollected(&mut self) -> bool {
        !self.running()
    }
}

impl Drop for Proc {
    /// A wallet that lets go of the client (a bug, a panic) does not leave it running.
    fn drop(&mut self) {
        if self.running() {
            self.kill();
        }
    }
}

#[cfg(windows)]
mod job {
    //! One job object for the wallet: a client in it ends when the wallet's process ends, however it ends.
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::sync::OnceLock;

    type Handle = *mut std::ffi::c_void;

    #[repr(C)]
    struct BasicLimits {
        per_process_user_time: i64,
        per_job_user_time: i64,
        limit_flags: u32,
        min_working_set: usize,
        max_working_set: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    struct IoCounters([u64; 6]);

    #[repr(C)]
    struct ExtendedLimits {
        basic: BasicLimits,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory: usize,
        peak_job_memory: usize,
    }

    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(std::mem::size_of::<ExtendedLimits>() == 144);

    extern "system" {
        fn CreateJobObjectW(attributes: *mut std::ffi::c_void, name: *const u16) -> Handle;
        fn SetInformationJobObject(job: Handle, class: i32, info: *mut std::ffi::c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        fn TerminateJobObject(job: Handle, exit_code: u32) -> i32;
    }

    struct Job(Handle);
    // SAFETY: a kernel handle, used only through the calls below
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    static JOB: OnceLock<Option<Job>> = OnceLock::new();

    fn job() -> Option<&'static Job> {
        JOB.get_or_init(|| {
            // SAFETY: plain system calls on a handle made here; the handle is never closed, so the job lives
            // as long as the wallet and ends its processes (KILL_ON_JOB_CLOSE) when the wallet ends
            unsafe {
                let h = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if h.is_null() {
                    return None;
                }
                let mut info: ExtendedLimits = std::mem::zeroed();
                info.basic.limit_flags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                let ok = SetInformationJobObject(
                    h,
                    9, // JobObjectExtendedLimitInformation
                    &mut info as *mut ExtendedLimits as *mut std::ffi::c_void,
                    std::mem::size_of::<ExtendedLimits>() as u32,
                );
                if ok == 0 {
                    return None;
                }
                Some(Job(h))
            }
        })
        .as_ref()
    }

    /// Ends every process of the job at once: the client and all it started. Only when the wallet ends for good
    /// (the job is not used again after it).
    pub fn end_all() {
        if let Some(j) = job() {
            // SAFETY: the handle is the job made above, never closed
            unsafe {
                TerminateJobObject(j.0, 1);
            }
        }
    }

    /// Puts the client into the wallet's job; false if that did not work (the wallet then stops it itself).
    pub fn tie(child: &Child) -> bool {
        let Some(j) = job() else { return false };
        // SAFETY: both handles are valid; the process handle belongs to `child`
        unsafe { AssignProcessToJobObject(j.0, child.as_raw_handle() as Handle) != 0 }
    }

    /// Windows starts the client in this thread; the job does the rest (`tie`).
    pub fn spawn(mut cmd: std::process::Command, _tied_by_launch: bool) -> std::io::Result<Child> {
        cmd.spawn()
    }
}

#[cfg(not(windows))]
mod job {
    //! Linux: the kernel ties the client to the wallet. The client is started as `setpriv --pdeathsig KILL --
    //! boinc ...` by a thread that lives as long as the wallet. Nothing else is needed: no crate, no library call.
    //!
    //! `pdeathsig` is the signal the kernel sends a process when its PARENT THREAD ends, not its parent process.
    //! The wallet starts the client from many threads (the science timer, a Kessler sign-in job, the person's
    //! click), most of which end soon after; a client started from one of those would be killed with it. So every
    //! client is started by one thread of its own, which never ends before the wallet's process does, and the
    //! kernel kills the client exactly when the wallet is gone (a normal exit, a crash, `kill -9`). A client that
    //! is not tied this way (a stand-in in a test) is started in the calling thread.
    use std::io;
    use std::process::{Child, Command};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::{Mutex, OnceLock};

    type Job = (Command, Sender<io::Result<Child>>);

    static SPAWNER: OnceLock<Option<Mutex<Sender<Job>>>> = OnceLock::new();

    pub fn tie(_: &Child) -> bool {
        false
    }

    pub fn spawn(mut cmd: Command, tied_by_launch: bool) -> io::Result<Child> {
        if !tied_by_launch {
            return cmd.spawn();
        }
        let tx = SPAWNER
            .get_or_init(|| {
                let (tx, rx) = channel::<Job>();
                let t = std::thread::Builder::new().name("science-spawner".into()).spawn(move || {
                    // ends only when the wallet's process does (the sender lives in a static)
                    for (mut cmd, reply) in rx {
                        let _ = reply.send(cmd.spawn());
                    }
                });
                t.ok().map(|_| Mutex::new(tx))
            })
            .as_ref()
            .ok_or_else(|| io::Error::other("the wallet could not make the thread that starts the client"))?;
        let (reply, got) = channel();
        tx.lock().unwrap_or_else(|e| e.into_inner()).send((cmd, reply)).map_err(|_| io::Error::other("the thread that starts the client has ended"))?;
        got.recv().map_err(|_| io::Error::other("the thread that starts the client has ended"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What BOINC reads in `cc_config.xml` (its `PROXY_INFO::parse_config`) for each kind of proxy the wallet takes.
    #[test]
    fn the_clients_options_hold_the_wallets_proxy() {
        let of = |t: &str| cc_config(crate::proxy::parse(t).unwrap().as_ref());
        let plain = of("").unwrap();
        assert!(plain.contains("<dont_contact_ref_site>1<") && !plain.contains("proxy_info"), "{plain}");
        let options = |s: &str| {
            let (o, p) = (s.find("<options>").unwrap(), s.find("<proxy_info>").unwrap());
            assert!(o < p && s.find("</proxy_info>").unwrap() < s.find("</options>").unwrap(), "{s}");
        };
        let tor = of("socks5://127.0.0.1:9050").unwrap();
        options(&tor);
        for t in ["<socks_server_name>127.0.0.1<", "<socks_server_port>9050<", "<socks5_remote_dns>1<", "<no_autodetect>1<"] {
            assert!(tor.contains(t), "{t} in {tor}");
        }
        assert!(!tor.contains("<http_"), "{tor}");
        let http = of("http://proxy.example:3128").unwrap();
        options(&http);
        for t in ["<http_server_name>proxy.example<", "<http_server_port>3128<", "<no_autodetect>1<"] {
            assert!(http.contains(t), "{t} in {http}");
        }
        assert!(!http.contains("<socks"), "{http}");
        assert!(of("socks5://[::1]:9050").unwrap().contains("<socks_server_name>[::1]<"));
        // read another way by BOINC, it could leave the client with no proxy at all: refused instead
        for odd in ["socks5://a<b:1", "socks5://a&b:1", "http://a\tb:1", "socks5://pr\u{f6}xy:1"] {
            assert!(of(odd).is_err(), "{odd}");
        }
    }

    /// The hashes in the code are the pinned ones in the tools' file.
    #[test]
    fn the_pinned_hashes_are_the_tools_pins() {
        let pins = include_str!("../../../tools/boinc-pins.json");
        for (name, sha) in [("boinc.exe", BOINC_EXE_SHA256), ("boinccmd.exe", BOINCCMD_EXE_SHA256)] {
            let at = pins.find(&format!("\"{name}\"")).expect(name);
            assert!(pins[at..].find(sha).is_some_and(|i| i < 200), "{name}: {sha} is not its pin");
        }
    }

    #[cfg(unix)]
    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("goose-bundle-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // macOS: the temp folder is a link (`/var` is `/private/var`); the check looks at real paths
        std::fs::canonicalize(&dir).unwrap()
    }

    /// Linux and the like: a client is run only if root owns the file and nobody else can write it. The owner is
    /// a parameter, so the test (which is not root) stands in with its own user.
    #[cfg(unix)]
    #[test]
    fn a_client_is_run_only_if_root_owns_it_and_nobody_else_can_write_it() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = temp("trust");
        let f = dir.join("boinc");
        std::fs::write(&f, b"#!/bin/sh\n").unwrap();
        let me = std::fs::metadata(&f).unwrap().uid();
        let mode = |m: u32| std::fs::set_permissions(&f, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o755);
        assert!(trusted_in(&f, me, &dir).is_ok());
        mode(0o700);
        assert!(trusted_in(&f, me, &dir).is_ok());
        assert!(trusted_in(&f, me + 1, &dir).unwrap_err().contains("owned by root"), "another owner");
        for bad in [0o775, 0o757, 0o777, 0o666, 0o620] {
            mode(bad);
            assert!(trusted_in(&f, me, &dir).is_err(), "mode {bad:o}");
        }
        mode(0o755);
        let link = dir.join("link");
        std::os::unix::fs::symlink(&f, &link).unwrap();
        assert!(trusted_in(&link, me, &dir).is_ok(), "a link is judged by its target");
        mode(0o777);
        assert!(trusted_in(&link, me, &dir).is_err(), "also through a link");
        assert!(trusted_in(&dir, me, &dir).is_err(), "a folder is not a program");
        assert!(trusted_in(&dir.join("none"), me, &dir).unwrap_err().contains("cannot be read"));
        // a link to a file in a folder others can write is refused, though the link's own folder is fine
        mode(0o755);
        let open = dir.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        let inner = open.join("boinc");
        std::fs::write(&inner, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o755)).unwrap();
        let via = dir.join("via");
        std::os::unix::fs::symlink(&inner, &via).unwrap();
        assert!(trusted_in(&inner, me, &dir).is_err(), "a folder others can write");
        assert!(trusted_in(&via, me, &dir).is_err(), "also through a link");
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(trusted_in(&via, me, &dir).is_ok());
        // this test is not root: the real check refuses a file of its own
        mode(0o755);
        assert_eq!(trusted_in(&f, 0, &dir).is_ok(), me == 0);
        assert!(trusted(&f).is_err(), "no file of a test folder is run: a folder above it is writable by others");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A checked client that is not trusted is not started, and nothing is written for it.
    #[cfg(unix)]
    #[test]
    fn a_client_that_anyone_can_change_is_not_started() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("untrusted");
        let f = dir.join("boinc");
        std::fs::write(&f, b"#!/bin/sh\nsleep 30\n").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o777)).unwrap();
        let b = Bundle::find_checked_for_test(f.clone(), dir.join("boinccmd"), dir.join("data"));
        assert!(b.verify().unwrap_err().contains("will run"));
        assert!(b.start().is_err());
        assert!(!dir.join("data").exists(), "nothing is written for a client that will not run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn under_wsl_the_clients_library_path_gets_the_cuda_folder_and_nowhere_else() {
        use std::ffi::OsString;
        assert_eq!(with_wsl_libs(None, false), None, "native Linux is not touched");
        assert_eq!(with_wsl_libs(Some("/x".into()), false), None);
        assert_eq!(with_wsl_libs(None, true), Some(OsString::from("/usr/lib/wsl/lib")));
        assert_eq!(with_wsl_libs(Some("".into()), true), Some(OsString::from("/usr/lib/wsl/lib")));
        assert_eq!(with_wsl_libs(Some("/x:/y".into()), true), Some(OsString::from("/x:/y:/usr/lib/wsl/lib")), "added last");
        assert_eq!(with_wsl_libs(Some("/x:/usr/lib/wsl/lib".into()), true), None, "already there");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_clients_folder_is_the_wallets_own() {
        use std::ffi::OsString;
        let os = |s: &str| Some(OsString::from(s));
        let want = |p: &str| Some(PathBuf::from(p).join("GOOSECOIN-3").join("science"));
        let t = "goosecoin-3-test";
        assert_eq!(data_dir_in(t, os("/x/share"), os("/home/a")), want("/x/share"));
        assert_eq!(data_dir_in(t, None, os("/home/a")), want("/home/a/.local/share"));
        assert_eq!(data_dir_in(t, os(""), os("/home/a")), want("/home/a/.local/share"));
        assert_eq!(data_dir_in(t, os("relative"), os("/home/a")), want("/home/a/.local/share"), "XDG: relative is ignored");
        assert_eq!(data_dir_in(t, None, None), None);
        for net in ["goosecoin-main", "goosecoin-main-rehearsal"] {
            let m = data_dir_in(net, os("/x/share"), None).unwrap();
            assert_eq!(m, PathBuf::from("/x/share/GOOSECOIN-MAIN/science"), "mainnet's client folder is its own");
            assert_ne!(Some(m), data_dir_in(t, os("/x/share"), None));
        }
        for d in ["/var/lib/boinc", "/var/lib/boinc-client"] {
            assert!(!data_dir_in(t, os("/x/share"), os("/home/a")).unwrap().starts_with(d));
        }
    }

    /// The client of a wallet that is killed ends with it, though the wallet started it from a thread that had
    /// ended by then. This test process plays the wallet: run again (`--exact`, with the variable below set) it
    /// starts a long sleep through the same launcher, from a thread that ends at once, and waits.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_client_ends_when_the_wallet_is_killed() {
        let Some(setpriv) = first_file(&SETPRIV) else { return };
        let sleep = first_file(&["/usr/bin/sleep", "/bin/sleep"]).expect("sleep");
        let me = std::env::var_os("GOOSE_TEST_LAUNCH_PIDFILE");
        if let Some(pidfile) = me {
            let mut cmd = Command::new(&setpriv);
            cmd.args(["--pdeathsig", "KILL", "--"]).arg(&sleep).arg("300");
            let mut child = std::thread::spawn(move || job::spawn(cmd, true)).join().unwrap().unwrap();
            std::fs::write(&pidfile, child.id().to_string()).unwrap();
            let _ = child.wait(); // this "wallet" is killed while it waits here
            return;
        }
        let dir = temp("pdeath");
        let pidfile = dir.join("pid");
        // kills and collects the wallet when the test ends in any way, so a failed assertion leaves no `sleep 300`
        struct Reap(std::process::Child);
        impl Drop for Reap {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut wallet = Reap(Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "bundle::tests::a_client_ends_when_the_wallet_is_killed", "--test-threads=1"])
            .env("GOOSE_TEST_LAUNCH_PIDFILE", &pidfile)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap());
        let until = |what: &str, mut f: Box<dyn FnMut() -> bool>| {
            let end = Instant::now() + Duration::from_secs(10);
            while !f() {
                assert!(Instant::now() < end, "timed out: {what}");
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        let pf = pidfile.clone();
        until("the stand-in client is started", Box::new(move || pf.exists() && !std::fs::read_to_string(&pf).unwrap_or_default().is_empty()));
        let pid: u32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        let alive = move || {
            // a zombie (not yet collected by its new parent) is gone too
            std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.rsplit(") ").next().is_some_and(|r| !r.starts_with('Z')))
        };
        assert!(alive(), "the client is up");
        std::thread::sleep(Duration::from_millis(1500));
        assert!(alive(), "the thread that started the client has ended, the client has not");
        wallet.0.kill().unwrap(); // SIGKILL: no handler, no destructor runs
        let _ = wallet.0.wait();
        until("the client ends with the wallet", Box::new(move || !alive()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn only_the_pinned_files_are_run() {
        let dir = std::env::temp_dir().join(format!("goose-bundle-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("boinc.exe"), b"not boinc").unwrap();
        std::fs::write(dir.join("boinccmd.exe"), b"not boinccmd").unwrap();
        let b = Bundle::find_checked_for_test(dir.join("boinc.exe"), dir.join("boinccmd.exe"), dir.join("data"));
        assert!(b.verify().unwrap_err().contains("not the BOINC file"));
        assert!(b.start().is_err());
        assert!(!dir.join("data").exists(), "nothing is written for a client that will not run");
        let missing = Bundle { boinc: dir.join("none.exe"), ..b.clone() };
        assert!(missing.verify().unwrap_err().contains("cannot be read"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mainnet_and_testnet_clients_have_ports_of_their_own() {
        assert_eq!(port_for("goosecoin-3"), PORT);
        assert_eq!(port_for("goosecoin-3-test"), PORT, "testnet wallets keep the port they always had");
        for net in ["goosecoin-main", "goosecoin-main-rehearsal"] {
            assert_eq!(port_for(net), MAIN_PORT);
        }
        assert_ne!(PORT, MAIN_PORT);
        // neither is BOINC's own (31416) nor the goosecoin-2 wallet's (31418)
        for p in [PORT, MAIN_PORT] {
            assert!(p != 31416 && p != 31418);
        }
    }

    #[test]
    fn a_wallet_in_wsl_gives_its_client_a_port_apart_from_the_windows_wallets() {
        for net in ["goosecoin-3", "goosecoin-3-test", "goosecoin-main", "goosecoin-main-rehearsal"] {
            assert_eq!(port_here(net, false), port_for(net), "outside WSL nothing changes");
            assert_eq!(port_here(net, true), port_for(net) + WSL_SHIFT);
        }
        assert_eq!((port_here("goosecoin-3", true), port_here("goosecoin-main", true)), (31438, 31439));
        // the four ports are all different, and none is BOINC's own or the goosecoin-2 wallet's
        let all = [PORT, MAIN_PORT, port_here("goosecoin-3", true), port_here("goosecoin-main", true)];
        for (i, a) in all.iter().enumerate() {
            assert!(*a != 31416 && *a != 31418);
            assert!(all[i + 1..].iter().all(|b| b != a));
        }
        // any one marker is enough; a plain Linux has none
        assert!(wsl_markers(Some("Debian"), false, "6.1.0-28-amd64"));
        assert!(wsl_markers(None, true, "6.1.0-28-amd64"));
        assert!(wsl_markers(None, false, "6.6.87.2-microsoft-standard-WSL2\n"));
        assert!(wsl_markers(None, false, "4.4.0-19041-Microsoft"));
        assert!(!wsl_markers(None, false, "6.1.0-28-amd64"));
        assert!(!wsl_markers(Some(" "), false, "6.8.0-49-generic"));
    }

    #[test]
    fn the_wallets_settings_for_the_client_are_written_into_its_own_folder_only() {
        let dir = std::env::temp_dir().join(format!("goose-bundle-prep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let b = Bundle::at(dir.join("a"), dir.join("b"), dir.join("data"));
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data").join(AUTH_FILE), "AN-OLD-PASSWORD").unwrap();
        let pw = new_password().unwrap();
        assert!(pw.len() == 32 && pw.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(*pw, *new_password().unwrap());
        b.prepare(&pw, None).unwrap();
        // test side only: the stand-in for the client is what loads this file
        assert_eq!(std::fs::read_to_string(dir.join("data").join(AUTH_FILE)).unwrap(), *pw, "the old password is replaced");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("data").join(AUTH_FILE)).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "the password file is this account's only");
        }
        let prefs = std::fs::read_to_string(dir.join("data/global_prefs_override.xml")).unwrap();
        assert!(prefs.contains("<disk_max_used_gb>15</disk_max_used_gb>") && prefs.contains("<run_gpu_if_user_active>1<"));
        assert!(prefs.contains("<max_ncpus_pct>1<") && prefs.contains("<niu_max_ncpus_pct>1<") && prefs.contains("<niu_suspend_cpu_usage>0<"));
        assert!(std::fs::read_to_string(dir.join("data/cc_config.xml")).unwrap().contains("<dont_contact_ref_site>1<"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The bug of wallet 1.4.0 on Windows: the old password file could not be removed (a program had it open), so
    /// a new one met it and the client never started ("The file exists", os error 80). It is written over instead.
    #[test]
    fn an_old_password_file_that_cannot_be_removed_is_written_over() {
        let dir = std::env::temp_dir().join(format!("goose-bundle-pw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(AUTH_FILE);
        // longer than a password, and read-only: what is left of it must not show past the new one
        std::fs::write(&path, "AN-OLD-PASSWORD-THAT-IS-LONGER-THAN-THE-NEW-ONE-0123456789").unwrap();
        let mut ro = std::fs::metadata(&path).unwrap().permissions();
        ro.set_readonly(true);
        std::fs::set_permissions(&path, ro).unwrap();
        let in_use = |_: &Path| Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "in use"));
        let pw = new_password().unwrap();
        write_password_with(&dir, &pw, in_use).unwrap();
        // test side only: no real password is ever here
        assert_eq!(std::fs::read_to_string(&path).unwrap(), *pw);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // the next start, the same again: never an error for a file that is already there
        let pw2 = new_password().unwrap();
        write_password_with(&dir, &pw2, in_use).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), *pw2);
        // and the ordinary way still makes a new file
        let pw3 = new_password().unwrap();
        write_password(&dir, &pw3).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), *pw3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Something in the way that is not a plain file is never written through, and the words say why.
    #[test]
    fn a_password_path_that_is_not_a_plain_file_is_refused_in_words() {
        let dir = std::env::temp_dir().join(format!("goose-bundle-pw-odd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(AUTH_FILE).join("inside")).unwrap();
        let e = write_password(&dir, "0123").unwrap_err();
        assert!(e.contains("not a plain file"), "{e}");
        #[cfg(unix)]
        {
            let d2 = dir.join("linked");
            std::fs::create_dir_all(&d2).unwrap();
            std::fs::write(dir.join("target"), "NOT-THE-WALLETS").unwrap();
            std::os::unix::fs::symlink(dir.join("target"), d2.join(AUTH_FILE)).unwrap();
            let in_use = |_: &Path| Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "in use"));
            let e = write_password_with(&d2, "0123", in_use).unwrap_err();
            assert!(e.contains("not a plain file"), "{e}");
            assert_eq!(std::fs::read_to_string(dir.join("target")).unwrap(), "NOT-THE-WALLETS", "never written through a link");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows, for real: another program holds the old file open the way C's fopen does (others may read and
    /// write, not delete), so it cannot be removed and a new one meets it (os error 80). It is written over.
    #[cfg(windows)]
    #[test]
    fn on_windows_a_password_file_held_open_by_another_program_is_written_over() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("goose-bundle-pw-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(AUTH_FILE);
        std::fs::write(&path, "AN-OLD-PASSWORD-THAT-IS-LONGER-THAN-THE-NEW-ONE-0123456789").unwrap();
        // FILE_SHARE_READ | FILE_SHARE_WRITE, no FILE_SHARE_DELETE
        let held = std::fs::OpenOptions::new().read(true).share_mode(0x1 | 0x2).open(&path).unwrap();
        assert!(std::fs::remove_file(&path).is_err(), "the held file cannot be removed (the bug's start)");
        let pw = new_password().unwrap();
        write_password(&dir, &pw).unwrap();
        drop(held);
        // test side only: no real password is ever here
        assert_eq!(std::fs::read_to_string(&path).unwrap(), *pw);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
