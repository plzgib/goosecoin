//! A stand-in for the BOINC client that comes with the wallet (Unix), shared by the bundle and account tests.
//!
//! - `boinc`: a script that, like the real client, loads its control password from `gui_rpc_auth.cfg` in its
//!   folder when it starts (and makes one of its own if there is none), then runs until asked to quit.
//! - the control port: a thread that answers BOINC's GUI RPC the way the client does, and, like the BOINC on
//!   the test PC that broke the wallet, wants the password on EVERY call. It logs each request it obeyed in
//!   `cmd.log` (never a key or a password) and each login in `auth.log`.
//! - its tasks (`Fake::tasks`), run the way BOINC 8.2.11 runs them: CPU mode "never" holds every task, the GPU's
//!   too (`CLIENT_STATE::check_suspend_processing`); a GPU task runs when neither the CPU mode nor the GPU mode is
//!   "never" and nothing else holds the GPU (`state/hold`, a BOINC reason code). A task that is shown running is
//!   logged as `cpu_ran` or `gpu_ran` in `cmd.log`. With `state/abort_fails` it refuses to end a task, and it refuses
//!   every request named in `state/refuse` (`Fake::refuses`).
//! - its GPU mode, kept the way BOINC keeps it (`MODE` in `client/app_control`): a lasting mode (`state/gpu`) and
//!   a temporary one (`state/gpu_temp` until the second in `state/gpu_until`) that is in force while it has time
//!   left. A mode set with 0 seconds is lasting and ends the temporary one.
#![allow(dead_code)]

use goose_wallet_app::bundle::Bundle;
use goose_wallet_app::science::{md5_hex, tag};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct Fake {
    pub root: PathBuf,
    pub bundle: Bundle,
    stop: Arc<AtomicBool>,
    port: u16,
    /// One stand-in at a time: a script that was just written can still be held open by a child another test's
    /// thread is starting ("Text file busy").
    _one: std::sync::MutexGuard<'static, ()>,
}

static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How the stand-in client behaves.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Answers and leaves when asked, like the real one.
    Good,
    /// Answers but never leaves when asked.
    Stuck,
    /// Runs but never answers on its port (it closes every connection).
    Silent,
    /// Runs, but answers on its port only while the test lets it (`Fake::answers`): a slow start, a client that
    /// stops answering.
    Late,
}

impl Fake {
    pub fn new(tag: &str, kind: Kind, port: u16) -> Fake {
        use std::os::unix::fs::PermissionsExt;
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("goose-fakeboinc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("state")).unwrap();
        // macOS: the temp folder is a link (`/var` is `/private/var`); the client reports its real folder (`$PWD`)
        let root = std::fs::canonicalize(&root).unwrap();
        let r = root.display();
        std::fs::write(root.join("state/gpu"), "according to prefs").unwrap();
        std::fs::write(root.join("state/cpu"), "according to prefs").unwrap();
        let ends = if kind == Kind::Stuck { 0 } else { 1 };
        let client = format!(
            "#!/bin/sh\necho \"$PWD|$*\" >> '{r}/client.log'\nrm -f '{r}/quit' '{r}/up'\necho $$ > '{r}/pid'\n\
             if [ ! -s gui_rpc_auth.cfg ]; then echo made-by-the-client-itself > gui_rpc_auth.cfg; fi\n\
             echo \"[${{NO_PROXY-}}][${{no_proxy-}}]\" > '{r}/noproxy'\n\
             cp gui_rpc_auth.cfg '{r}/state/pw'\ntouch '{r}/up'\n\
             if [ -f '{r}/family' ]; then sleep 600 & echo $! > '{r}/grand'; fi\n\
             while [ ! -f '{r}/quit' ] || [ {ends} = 0 ]; do sleep 0.05; done\n\
             if [ -f '{r}/state/slow_leave' ]; then sleep 2; fi\n\
             if [ \"$(cat '{r}/pid')\" = \"$$\" ]; then rm -f '{r}/up'; fi\n"
        );
        std::fs::write(root.join("boinc"), client).unwrap();
        std::fs::set_permissions(root.join("boinc"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let bundle = Bundle::at(root.join("boinc"), root.join("boinccmd-not-used"), root.join("science"));
        let stop = Arc::new(AtomicBool::new(false));
        let l = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let (root2, stop2) = (root.clone(), stop.clone());
        std::thread::spawn(move || {
            for c in l.incoming() {
                if stop2.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(c) = c else { continue };
                if kind == Kind::Silent || !up(&root2) || (kind == Kind::Late && !root2.join("state/answer").exists()) {
                    continue; // closed at once
                }
                let root3 = root2.clone();
                std::thread::spawn(move || serve(c, &root3));
            }
        });
        Fake { root, bundle, stop, port, _one: one }
    }

    /// The client starts a program of its own, as BOINC starts its science programs: its process number once the
    /// client is up (call before the client starts).
    pub fn with_family(&self) {
        std::fs::write(self.root.join("family"), "").unwrap();
    }

    /// A `Kind::Late` client answers on its port from now on (true) or stops answering (false).
    pub fn answers(&self, yes: bool) {
        if yes {
            std::fs::write(self.root.join("state/answer"), "").unwrap();
        } else {
            let _ = std::fs::remove_file(self.root.join("state/answer"));
        }
    }

    /// The process number of the program the client started.
    pub fn grand_pid(&self) -> Option<u32> {
        std::fs::read_to_string(self.root.join("grand")).ok()?.trim().parse().ok()
    }

    /// Gives the client these tasks: (name, "gpu" or "cpu", BOINC's result state: 1 downloading, 2 ready).
    pub fn tasks(&self, tasks: &[(&str, &str, u32)]) {
        let lines: Vec<String> = tasks.iter().map(|(n, k, st)| format!("{n}|{k}|{st}")).collect();
        std::fs::write(self.root.join("state/tasks"), lines.join("\n")).unwrap();
    }

    /// BOINC holds the GPU for a reason of its own (a BOINC reason code; None: it does not).
    pub fn hold_gpu(&self, code: Option<u32>) {
        match code {
            Some(c) => std::fs::write(self.root.join("state/hold"), c.to_string()).unwrap(),
            None => {
                let _ = std::fs::remove_file(self.root.join("state/hold"));
            }
        }
    }

    /// The client refuses (or again accepts) to end a task.
    pub fn abort_fails(&self, fails: bool) {
        if fails {
            std::fs::write(self.root.join("state/abort_fails"), "").unwrap();
        } else {
            let _ = std::fs::remove_file(self.root.join("state/abort_fails"));
        }
    }

    /// From now on the client answers but refuses these requests ("set_gpu_mode", "set_run_mode"); none: it obeys again.
    pub fn refuses(&self, what: &[&str]) {
        std::fs::write(self.root.join("state/refuse"), what.join("\n")).unwrap();
    }

    /// From now on the stand-in takes 3 seconds to attach an account, so that a sign-in is still running when the
    /// wallet answers it, whatever the machine's speed (without it, a fast client can end the job first).
    pub fn slow_attach(&self) {
        std::fs::write(self.root.join("state/slow_attach"), "").unwrap();
    }

    /// From now on the client takes 2 seconds to leave once it is asked to, and answers on its port meanwhile, as
    /// BOINC does while it ends its tasks and saves its state.
    pub fn slow_leave(&self) {
        std::fs::write(self.root.join("state/slow_leave"), "").unwrap();
    }

    pub fn read(&self, f: &str) -> String {
        std::fs::read_to_string(self.root.join(f)).unwrap_or_default()
    }

    /// The GPU mode in force now (`state/gpu` is the lasting one).
    pub fn gpu_now(&self) -> String {
        gpu_now(&self.root).0
    }

    /// The person uses BOINC Manager's "Snooze GPU" (a temporary "never").
    pub fn snooze_gpu(&self, secs: u64) {
        std::fs::write(self.root.join("state/gpu_temp"), "never").unwrap();
        std::fs::write(self.root.join("state/gpu_until"), (now() + secs).to_string()).unwrap();
    }

    /// When the temporary GPU mode ends (0: there is none).
    pub fn gpu_until(&self) -> u64 {
        self.read("state/gpu_until").trim().parse().unwrap_or(0)
    }

    /// The clock moves on: the temporary GPU mode's time is up.
    pub fn temporary_gpu_mode_runs_out(&self) {
        std::fs::write(self.root.join("state/gpu_until"), "1").unwrap();
    }

    /// The client script is running (it is "up" and its process is alive).
    pub fn up(&self) -> bool {
        up(&self.root)
    }

    /// Every request the stand-in obeyed that starts with `what`, as the word after it ("set_gpu_mode " ->
    /// the modes asked for, in order).
    pub fn calls(&self, what: &str) -> Vec<String> {
        self.read("cmd.log")
            .lines()
            .filter_map(|l| l.strip_prefix(what))
            .map(|m| m.split_whitespace().next().unwrap_or("").to_string())
            .collect()
    }
}

/// A process still running. Linux reads `/proc` (as before). Elsewhere (macOS has no `/proc`) a signal 0 says whether
/// the number is in use, and only then `ps` is asked for its state, so that a zombie (ended, not yet waited for) does
/// not count; `ps` is only started for a process that exists, which keeps the stand-in's port quick to answer.
pub fn pid_running(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
    }
    #[cfg(not(target_os = "linux"))]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        // SAFETY: signal 0 only asks whether the process exists; it is never delivered
        if unsafe { kill(pid as i32, 0) } != 0 {
            return false;
        }
        let out = std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).stderr(std::process::Stdio::null()).output();
        out.is_ok_and(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            o.status.success() && !s.trim().is_empty() && !s.trim().starts_with('Z')
        })
    }
}

fn alive(root: &std::path::Path) -> bool {
    std::fs::read_to_string(root.join("pid")).ok().and_then(|p| p.trim().parse::<u32>().ok()).is_some_and(pid_running)
}

fn up(root: &std::path::Path) -> bool {
    root.join("up").exists() && alive(root)
}

fn log(root: &std::path::Path, file: &str, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(root.join(file)) {
        let _ = writeln!(f, "{line}");
    }
}

fn mode_word(req: &str) -> &'static str {
    if req.contains("<never/>") {
        "never"
    } else if req.contains("<always/>") {
        "always"
    } else {
        "according to prefs"
    }
}

/// The mode as the request names it ("never", "auto", "always").
fn mode_tag(req: &str) -> &'static str {
    ["never", "auto", "always"].into_iter().find(|m| req.contains(&format!("<{m}/>"))).unwrap_or("?")
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

/// The GPU mode in force and the seconds until the lasting one is in force again.
fn gpu_now(root: &std::path::Path) -> (String, u64) {
    let rd = |f: &str| std::fs::read_to_string(root.join(f)).unwrap_or_default();
    let until: u64 = rd("state/gpu_until").trim().parse().unwrap_or(0);
    let temp = rd("state/gpu_temp");
    if until > now() && !temp.is_empty() {
        (temp, until - now())
    } else {
        (rd("state/gpu"), 0)
    }
}

fn mode_num(word: &str) -> u32 {
    match word.trim() {
        "always" => 1,
        "never" => 3,
        _ => 2,
    }
}

/// The task list the way BOINC's `get_results` gives it, with what runs now (see the top of this file).
fn results(root: &std::path::Path) -> String {
    let rd = |f: &str| std::fs::read_to_string(root.join(f)).unwrap_or_default();
    let (cpu, gpu) = (mode_num(&rd("state/cpu")), mode_num(&gpu_now(root).0));
    let held = !rd("state/hold").trim().is_empty();
    let mut gpu_busy = false;
    let mut out = String::from("<results>\n");
    for l in rd("state/tasks").lines() {
        let mut it = l.split('|');
        let (Some(name), Some(kind), Some(state)) = (it.next(), it.next(), it.next()) else { continue };
        let ready = state == "2";
        let runs = ready
            && cpu != 3
            && if kind == "gpu" { gpu != 3 && !held && !std::mem::replace(&mut gpu_busy, true) } else { true };
        if runs {
            log(root, "cmd.log", &format!("{kind}_ran {name}"));
        }
        // a GPU task names its GPU; a CPU task that takes one core has no resources line at all
        let (plan, res) = if kind == "gpu" { ("opencl_nvidia", "<resources>0.2 CPUs + 1 NVIDIA GPU</resources>\n") } else { ("", "") };
        let active = if runs {
            "<active_task>\n<active_task_state>1</active_task_state>\n<fraction_done>0.100000</fraction_done>\n</active_task>\n"
        } else {
            ""
        };
        out.push_str(&format!(
            "<result>\n<name>{name}</name>\n<project_url>https://kesslerathome.org/</project_url>\n<state>{state}</state>\n\
             <plan_class>{plan}</plan_class>\n{res}{active}</result>\n"
        ));
    }
    out.push_str("</results>");
    out
}

/// One connection, the way BOINC's control port answers it.
fn serve(mut c: std::net::TcpStream, root: &std::path::Path) {
    let rd = |f: &str| std::fs::read_to_string(root.join(f)).unwrap_or_default();
    let pw = rd("state/pw").lines().next().unwrap_or("").trim().to_string();
    let nonce = format!("{}.{}", std::process::id(), c.peer_addr().map(|a| a.port()).unwrap_or(0));
    let mut authed = false;
    loop {
        let mut buf = Vec::new();
        let mut b = [0u8; 1];
        loop {
            if c.read(&mut b).unwrap_or(0) == 0 {
                return;
            }
            if b[0] == 3 {
                break;
            }
            buf.push(b[0]);
        }
        let req = String::from_utf8_lossy(&buf).to_string();
        let ans = if req.contains("<auth1/>") {
            format!("<nonce>{nonce}</nonce>")
        } else if req.contains("<auth2>") {
            let h = tag(&req, "nonce_hash").unwrap_or("").to_string();
            authed = !pw.is_empty() && h == md5_hex(format!("{nonce}{pw}").as_bytes());
            log(root, "auth.log", &format!("{nonce} {h} {}", if authed { "ok" } else { "refused" }));
            if authed { "<authorized/>" } else { "<unauthorized/>" }.to_string()
        } else if !authed {
            "<unauthorized/>".to_string()
        } else if req.contains("<get_cc_status/>") {
            let ((now_gpu, left), perm) = (gpu_now(root), mode_num(&rd("state/gpu")));
            let (cpu, gpu) = (mode_num(&rd("state/cpu")), mode_num(&now_gpu));
            // as in BOINC: with the CPU held the GPU is not looked at (its reason stays what it was, 0 here)
            let task_reason = if cpu == 3 { 4 } else { 0 };
            let gpu_reason = if cpu == 3 { 0 } else if gpu == 3 { 4 } else { rd("state/hold").trim().parse().unwrap_or(0) };
            format!(
                "<cc_status>\n<task_suspend_reason>{task_reason}</task_suspend_reason>\n<task_mode>{cpu}</task_mode>\n\
                 <gpu_suspend_reason>{gpu_reason}</gpu_suspend_reason>\n<gpu_mode>{gpu}</gpu_mode>\n\
                 <gpu_mode_perm>{perm}</gpu_mode_perm>\n<gpu_mode_delay>{left}.000000</gpu_mode_delay>\n</cc_status>"
            )
        } else if rd("state/refuse").lines().any(|w| req.contains(&format!("<{w}>"))) {
            "<error>refused</error>".into()
        } else if req.contains("<set_gpu_mode>") {
            let m = mode_word(&req);
            let secs = tag(&req, "duration").and_then(|d| d.trim().parse::<f64>().ok()).unwrap_or(0.0) as u64;
            if secs == 0 {
                let _ = std::fs::write(root.join("state/gpu"), m);
                let _ = std::fs::remove_file(root.join("state/gpu_temp"));
                let _ = std::fs::remove_file(root.join("state/gpu_until"));
            } else {
                let _ = std::fs::write(root.join("state/gpu_temp"), m);
                let _ = std::fs::write(root.join("state/gpu_until"), (now() + secs).to_string());
            }
            log(root, "cmd.log", &format!("set_gpu_mode {} {}", mode_tag(&req), tag(&req, "duration").unwrap_or("")));
            "<success/>".into()
        } else if req.contains("<set_run_mode>") {
            let m = mode_word(&req);
            let _ = std::fs::write(root.join("state/cpu"), m);
            log(root, "cmd.log", &format!("set_run_mode {}", mode_tag(&req)));
            "<success/>".into()
        } else if req.contains("<quit/>") {
            let _ = std::fs::write(root.join("quit"), "");
            log(root, "cmd.log", "quit");
            "<success/>".into()
        } else if req.contains("<get_results>") {
            results(root)
        } else if req.contains("<abort_result>") && root.join("state/abort_fails").exists() {
            "<error>could not abort</error>".into()
        } else if req.contains("<abort_result>") {
            let name = tag(&req, "name").unwrap_or("").to_string();
            let kept: Vec<String> = rd("state/tasks").lines().filter(|l| l.split('|').next() != Some(name.as_str())).map(String::from).collect();
            let _ = std::fs::write(root.join("state/tasks"), kept.join("\n"));
            log(root, "cmd.log", &format!("abort_result {name}"));
            "<success/>".into()
        } else if req.contains("<project_attach>") {
            // a test that must see a sign-in while it runs makes the attach slow (see `Fake::slow_attach`)
            if root.join("state/slow_attach").exists() {
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
            let key = tag(&req, "authenticator").unwrap_or("").to_string();
            let _ = std::fs::write(root.join("state/attached"), "");
            let _ = std::fs::write(
                root.join("science/account_kesslerathome.org.xml"),
                format!("<account><authenticator>{key}</authenticator></account>"),
            );
            log(root, "cmd.log", &format!("project_attach {}", tag(&req, "project_url").unwrap_or("")));
            "<success/>".into()
        } else if req.contains("<get_project_status/>") {
            if root.join("state/attached").exists() {
                "<projects>\n<project>\n<master_url>https://kesslerathome.org/</master_url>\n<user_name>Pilot Goose</user_name>\n\
                 <team_name></team_name>\n</project>\n</projects>"
                    .into()
            } else {
                "<projects>\n</projects>".into()
            }
        } else if req.contains("<project_detach>") {
            let _ = std::fs::remove_file(root.join("state/attached"));
            let _ = std::fs::remove_file(root.join("science/account_kesslerathome.org.xml"));
            log(root, "cmd.log", "project_detach");
            "<success/>".into()
        } else if req.contains("<project_update>") {
            log(root, "cmd.log", "project_update");
            "<success/>".into()
        } else {
            "<error>unrecognized op</error>".into()
        };
        if c.write_all(format!("<boinc_gui_rpc_reply>\n{ans}\n</boinc_gui_rpc_reply>\n\u{3}").as_bytes()).is_err() {
            return;
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::write(self.root.join("quit"), "");
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(("127.0.0.1", self.port)); // wakes the port's thread so it ends
        if let Some(p) = std::fs::read_to_string(self.root.join("grand")).ok().and_then(|p| p.trim().parse::<i32>().ok()) {
            let _ = std::process::Command::new("kill").arg("-9").arg(p.to_string()).output();
        }
        if let Some(p) = std::fs::read_to_string(self.root.join("pid")).ok().and_then(|p| p.trim().parse::<i32>().ok()) {
            let _ = std::process::Command::new("kill").arg(p.to_string()).output();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
