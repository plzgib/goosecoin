//! Signing in to Kessler@Home on the wallet's own BOINC client, making a new account there, signing out, and joining
//! team 79: the jobs behind `science.sign_in`, `science.create_account`, `science.sign_out` and `science.join_team`
//! (UI-CONTRACT.md). One job at a time, each on its own thread, so that the screens never wait on the project or on BOINC.
//!
//! The password is handled by `kessler::passwd_hash` and dropped at once; the account key lives in this
//! file's `Zeroizing` strings for the length of a job and is never stored, logged or shown. See `kessler.rs`.
//!
//! Linking by itself (08 §9, §10.4): after a sign-in, or once for a wallet already signed in, the wallet asks
//! Kessler@Home for the account's user ID and name, puts its `[goose:...]` code in the name, and the backend
//! starts the link request. The code stays in the name (g, 2026-12-04): it shows the person's other wallets
//! that the account is taken, so they never start a move of it. One older code (a Goose3 test wallet's) is
//! replaced only when the person typed the account's user ID. Every step can be done again: a crash at any
//! point is put right by the next try.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use crate::kessler::{self, Web};
use crate::science::{Boinc, Watch};

/// The most the bundled client gets to start and answer: a little more than the watch itself gives a client that
/// has not answered yet (`science::FIRST_WAIT`; BOINC can take minutes to start on a PC with many WSL distros, #85),
/// after an old one that was asked to leave is gone (`science::LEAVE_WAIT`).
const CLIENT_WAIT: Duration =
    Duration::from_secs(crate::science::LEAVE_WAIT.as_secs() + crate::science::FIRST_WAIT.as_secs() + 10);

/// BOINC took the account (the wallet is signed in), but the project's first answer is still missing.
const SLOW: &str = "BOINC took the account but Kessler@Home has not answered yet: wait a minute and look again";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the screens are told (`science.status`: `account`, `team_state`, `setup_note`).
#[derive(Clone, Default)]
pub struct State {
    /// "", "working" or "failed"
    pub phase: &'static str,
    /// Words for what the job is doing, or why it failed.
    pub note: String,
    /// Did the last team join succeed (None: not tried this run)?
    pub team_joined: Option<bool>,
    /// Why the team join did not work (words), while it has not.
    pub team_note: String,
    /// What linking by itself last said (words), or "".
    pub link_note: String,
}

/// The account key in a BOINC account file (`account_kesslerathome.org.xml`), read for one job and kept nowhere.
/// Errs with words for a file that is not there, cannot be read or is not one the wallet understands.
pub fn key_from_account_file(path: &std::path::Path, missing: &str) -> Result<Zeroizing<String>, String> {
    use std::io::Read;
    // a plain file of a sensible size only: never a link (it could lead anywhere), a pipe or a device
    let plain = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file());
    let mut text = Zeroizing::new(String::new());
    if !plain || std::fs::File::open(path).and_then(|f| f.take(64 * 1024).read_to_string(&mut text)).is_err() || text.len() >= 64 * 1024 {
        return Err(missing.to_string());
    }
    let i = text.find("<authenticator>").ok_or(missing)? + "<authenticator>".len();
    let j = text[i..].find("</authenticator>").ok_or("the account file is not one the wallet understands")? + i;
    let key = text[i..j].trim().to_string();
    if kessler::is_key(&key) {
        Ok(Zeroizing::new(key))
    } else {
        Err("the account file is not one the wallet understands".into())
    }
}

/// Puts this wallet's code (`[goose:...]`, brackets included) in the account's Kessler name, or finds it
/// there. Ok: the user ID to link. `want`: the user ID the person typed in this wallet (0: none); a signed-in
/// account that is another user is left alone. One older code in the name (a Goose3 test wallet's) is replaced
/// only when the person typed this account's user ID: the wallet cannot tell an old test code from the code of
/// the person's own linked wallet on another PC, and taking that one would start a move of its science pay.
/// `replaced`: set once an older code was replaced this run; a second replacement is refused, so two wallets on
/// one account never take turns rewriting its name.
pub fn auto_link(web: &dyn Web, key: &str, code: &str, want: u32, replaced: &AtomicBool) -> Result<u32, String> {
    auto_link_while(web, key, code, want, replaced, &|| true)
}

/// A [`Web`] that notes whether a post was sent, and the account's name if it was read after that.
struct Sent<'a> {
    web: &'a dyn Web,
    posted: AtomicBool,
    name_after: Mutex<Option<String>>,
}

impl Web for Sent<'_> {
    fn get(&self, target: &str, cookie: Option<&str>) -> Result<kessler::Page, String> {
        let r = self.web.get(target, cookie);
        if self.posted.load(Ordering::SeqCst) {
            // an error page, or one without the account data, says nothing about the name
            let page = r.as_ref().ok().filter(|p| p.status == 200);
            *lock(&self.name_after) = page.and_then(|p| kessler::parse_info(&p.body).ok()).map(|i| i.name);
        }
        r
    }
    fn post(&self, target: &str, cookie: &str, form: &str) -> Result<kessler::Page, String> {
        self.posted.store(true, Ordering::SeqCst);
        self.web.post(target, cookie, form)
    }
}

/// [`auto_link`], but the name is changed only while `go()` holds (no sign-out came since the linking began, #106).
fn auto_link_while(web: &dyn Web, key: &str, code: &str, want: u32, replaced: &AtomicBool, go: &dyn Fn() -> bool) -> Result<u32, String> {
    let sent = Sent { web, posted: AtomicBool::new(false), name_after: Mutex::new(None) };
    let set_name = |new: &str| if go() { kessler::set_name(&sent, key, new) } else { Err("the wallet signed out of Kessler@Home".into()) };
    let info = kessler::account_info(web, key)?;
    if want != 0 && info.id != want {
        return Err(format!(
            "this PC is signed in to Kessler@Home user {}, not user {want} that this wallet asks for",
            info.id
        ));
    }
    match kessler::naming(&info.name, code) {
        kessler::Naming::Has => {}
        kessler::Naming::Leave(words) => return Err(words),
        kessler::Naming::Add(new) => set_name(&new)?,
        kessler::Naming::Replace(_) if want == 0 => {
            return Err(format!(
                "your Kessler@Home name holds another wallet's code. If it is an old one (a Goose3 test wallet's), \
                 enter your Kessler user ID {} in the link card and this wallet puts {code} in its place. If it is \
                 your wallet on another PC, leave it: that wallet is paid for this account",
                info.id
            ))
        }
        kessler::Naming::Replace(new) => {
            if replaced.swap(true, Ordering::SeqCst) {
                return Err(format!(
                    "another wallet keeps putting its code in your Kessler@Home name: close the wallet you do not \
                     want paid, then put {code} in place of the other code"
                ));
            }
            // a change that surely did not happen (nothing was posted, or the name read back after the post is
            // unchanged) leaves the one replacement for the next try; when the post may have gone through, it stays used
            set_name(&new).inspect_err(|_| {
                let unchanged = lock(&sent.name_after).as_ref() == Some(&info.name);
                if !sent.posted.load(Ordering::SeqCst) || unchanged {
                    replaced.store(false, Ordering::SeqCst);
                }
            })?
        }
    }
    Ok(info.id)
}

pub enum Job {
    /// `link`: this wallet's code, for linking by itself after the sign-in.
    SignIn { email: String, password: Zeroizing<String>, link: Option<String> },
    /// Make a new Kessler@Home account with what the person typed (checked with `kessler::new_account_ok` before the
    /// job starts), then sign in to it as `SignIn` does. `link`: as for `SignIn`.
    Create { name: String, email: String, password: Zeroizing<String>, invite: String, link: Option<String> },
    /// Use the Kessler@Home account that a BOINC installed on this PC already has (`file`: its account file,
    /// from `science::installed_account_file`), after the person said yes. `link`: as for `SignIn`.
    UseInstalled { file: std::path::PathBuf, link: Option<String> },
    /// The person pasted their Kessler@Home account key (checked with `kessler::is_key` before the job starts).
    /// It is used like the key read from an account file: handed to the client, kept nowhere. `link`: as above.
    SignInKey { key: Zeroizing<String>, link: Option<String> },
    SignOut,
    JoinTeam,
}



pub struct Account {
    pub state: Mutex<State>,
    /// The wallet is closing: a job ends at its next step.
    pub cancel: AtomicBool,
    web: Mutex<Arc<dyn Web>>,
    /// A [`LinkJob`] is running.
    linking: AtomicBool,
    /// The user ID that the last linking found, for the backend to take ([`Account::take_found`]).
    found: Mutex<Option<u32>>,
    /// The user ID whose name holds this wallet's code, as linking by itself last saw it (this run).
    linked_as: Mutex<Option<u32>>,
    /// Linking by itself replaced an older code in the name this run ([`auto_link`]).
    replaced: AtomicBool,
    /// A sign-out job runs: a user ID found meanwhile is never handed to the backend (#106).
    signing_out: AtomicBool,
    /// Counts account changes (a sign-out, or a sign-in that replaces the account): a linking that began before
    /// one keeps nothing it finds after it (#106).
    outs: AtomicU64,
}

impl Account {
    pub fn new() -> Arc<Account> {
        Arc::new(Account {
            state: Mutex::new(State::default()),
            cancel: AtomicBool::new(false),
            web: Mutex::new(Arc::new(kessler::Site)),
            linking: AtomicBool::new(false),
            found: Mutex::new(None),
            linked_as: Mutex::new(None),
            replaced: AtomicBool::new(false),
            signing_out: AtomicBool::new(false),
            outs: AtomicU64::new(0),
        })
    }

    /// Another site than kesslerathome.org (tests).
    pub fn set_web(&self, w: Arc<dyn Web>) {
        *lock(&self.web) = w;
    }

    pub fn snapshot(&self) -> State {
        lock(&self.state).clone()
    }

    /// The user ID a linking found since the last call (the backend turns it into the link request).
    pub fn take_found(&self) -> Option<u32> {
        let found = lock(&self.found).take();
        found.filter(|_| !self.signing_out.load(Ordering::SeqCst))
    }

    /// The user ID whose name linking by itself last put this wallet's code in (or found it in), this run.
    pub fn signed_in_as(&self) -> Option<u32> {
        *lock(&self.linked_as)
    }

    fn found_user(&self, id: u32) {
        *lock(&self.found) = Some(id);
        *lock(&self.linked_as) = Some(id);
    }

    /// After a sign-out: no user ID found by linking is waiting, and none is known to hold this wallet's code.
    fn forget_link(&self) {
        *lock(&self.found) = None;
        *lock(&self.linked_as) = None;
        lock(&self.state).link_note.clear();
    }

    pub fn busy(&self) -> bool {
        self.linking.load(Ordering::SeqCst) || lock(&self.state).phase == "working"
    }

    /// Links by itself with the account already signed in on this client (`code`: this wallet's), unless a job
    /// is running. It reads the account key from the client's own account file, talks only to Kessler@Home,
    /// and never starts or holds the science client.
    pub fn begin_link(self: &Arc<Self>, watch: Arc<Mutex<Watch>>, code: String, want: u32) -> bool {
        let outs = {
            let s = lock(&self.state);
            if s.phase == "working" || self.linking.swap(true, Ordering::SeqCst) {
                return false;
            }
            // read under the same lock that a sign-out's start takes: no sign-out can begin unseen in between
            self.outs.load(Ordering::SeqCst)
        };
        let me = self.clone();
        std::thread::spawn(move || {
            // an account change since this began (it may have outwaited the sign-out's wait): the name of the
            // account left is not changed, and nothing found or said about it is kept
            let same = || me.outs.load(Ordering::SeqCst) == outs && !me.signing_out.load(Ordering::SeqCst);
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<u32, String> {
                let key = me.key_of_this_client(&watch)?;
                let web = lock(&me.web).clone();
                auto_link_while(&*web, &key, &code, want, &me.replaced, &same)
            }));
            {
                // checked under the lock that `begin` raises `outs` with, so the result is kept or dropped as a whole
                let mut s = lock(&me.state);
                if same() {
                    s.link_note = match r {
                        Ok(Ok(id)) => {
                            me.found_user(id);
                            String::new()
                        }
                        Ok(Err(e)) => e,
                        Err(_) => "the wallet hit a bug while linking; it tries again later".into(),
                    };
                }
            }
            me.linking.store(false, Ordering::SeqCst);
        });
        true
    }

    fn say(&self, note: &str) {
        let mut s = lock(&self.state);
        s.phase = "working";
        s.note = note.into();
    }

    fn fail(&self, note: &str) {
        let mut s = lock(&self.state);
        s.phase = "failed";
        s.note = note.into();
    }

    /// Starts a job. Errs at once (words) when one is running.
    pub fn begin(self: &Arc<Self>, watch: Arc<Mutex<Watch>>, job: Job) -> Result<(), String> {
        let out = matches!(job, Job::SignOut);
        {
            let mut s = lock(&self.state);
            // a linking job running in the background does not hold this up: the sign-in only ever adds this
            // wallet's code, and only a typed user ID replaces an older one
            if s.phase == "working" {
                return Err("a sign-in or sign-out is running: wait for it to end".into());
            }
            s.phase = "working";
            s.note = "Starting the science client...".into();
            // under the lock a linking reads `outs` with (begin_link): an account change never starts unseen by it
            self.signing_out.store(out, Ordering::SeqCst);
            if !matches!(job, Job::JoinTeam) {
                // a sign-in replaces the account like a sign-out leaves it: a linking of the old one ends unkept,
                // and a user ID or a note it left about that account is not kept
                self.outs.fetch_add(1, Ordering::SeqCst);
                *lock(&self.found) = None;
                *lock(&self.linked_as) = None;
                s.link_note.clear();
            }
        }
        // from now on the client is not asked to leave (not even by a science switch turned off at the same moment)
        lock(&watch).hold_client();
        let me = self.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.run(&watch, job)));
            if out {
                me.forget_link(); // also after a sign-out that failed half way: nothing found before it is linked
                me.signing_out.store(false, Ordering::SeqCst);
            }
            // the hold ends before the phase does: a job that starts right after must not lose its hold to this one
            lock(&watch).release_client();
            match r {
                Ok(Ok(())) => {
                    let mut s = lock(&me.state);
                    s.phase = "";
                    s.note.clear();
                }
                Ok(Err(e)) => me.fail(&e),
                Err(_) => me.fail("the wallet hit a bug while talking to BOINC; nothing was kept"),
            }
        });
        Ok(())
    }

    fn run(&self, watch: &Arc<Mutex<Watch>>, job: Job) -> Result<(), String> {
        match job {
            Job::SignIn { email, password, link } => {
                // the password becomes BOINC's hash and is gone before anything is asked of the network
                let hash = Zeroizing::new(kessler::passwd_hash(&password, &email));
                drop(password);
                self.say("Asking Kessler@Home...");
                let web = lock(&self.web).clone();
                let key = Zeroizing::new(kessler::lookup(&*web, &email, &hash)?);
                drop(hash);
                drop(email);
                self.finish_sign_in(watch, &*web, &key, link)
            }
            Job::Create { name, email, password, invite, link } => {
                // as for a sign-in: BOINC's hash takes the password's place before anything is asked of the network
                let hash = Zeroizing::new(kessler::passwd_hash(&password, &email));
                drop(password);
                // the science client first: an account is made only when the wallet can also sign in to it
                self.say("Starting the science client...");
                self.own_client(watch)?;
                self.say("Making your Kessler@Home account...");
                let web = lock(&self.web).clone();
                let key = Zeroizing::new(kessler::create_account(&*web, &name, &email, &hash, &invite)?);
                drop(hash);
                drop(email);
                // from here on the account exists: a failure says so, and that signing in is what is left
                self.finish_sign_in(watch, &*web, &key, link).map_err(|e| match e.as_str() {
                    SLOW => e, // BOINC has the account: only Kessler@Home's first answer is missing
                    _ => format!("Your Kessler@Home account is made, but this wallet is not signed in to it yet: {e}"),
                })
            }
            Job::UseInstalled { file, link } => {
                self.say("Reading the account from your BOINC...");
                let key = key_from_account_file(&file, "the Kessler@Home account in your BOINC could not be read")?;
                let web = lock(&self.web).clone();
                self.finish_sign_in(watch, &*web, &key, link)
            }
            Job::SignInKey { key, link } => {
                self.say("Asking Kessler@Home...");
                let web = lock(&self.web).clone();
                self.finish_sign_in(watch, &*web, &key, link)
            }
            Job::JoinTeam => {
                self.say("Joining team 79...");
                let rpc = self.client(watch)?;
                let web = lock(&self.web).clone();
                let key = self.key_of_this_client(watch)?;
                self.join(&*web, &key, &rpc);
                Ok(())
            }
            Job::SignOut => {
                // a linking that runs in the background ends first, and what it found is forgotten: a user ID it
                // found must not become a link request after the sign-out (#106)
                self.wait_for(|| !self.linking.load(Ordering::SeqCst), 60);
                self.say("Starting the science client...");
                let rpc = self.client(watch)?;
                self.say("Signing out of Kessler@Home...");
                self.detach_all(&rpc)?;
                lock(watch).kessler = None;
                let mut s = lock(&self.state);
                s.team_joined = None;
                s.team_note.clear();
                Ok(())
            }
        }
    }

    /// The part of a sign-in after the account key is known: the bundled client takes the account, the team is
    /// joined, and this wallet is linked to it (if `link`). The key is kept nowhere.
    fn finish_sign_in(&self, watch: &Arc<Mutex<Watch>>, web: &dyn Web, key: &str, link: Option<String>) -> Result<(), String> {
        self.say("Starting the science client...");
        let rpc = self.own_client(watch)?;
        self.say("Handing the account to BOINC...");
        self.detach_all(&rpc)?;
        rpc.attach(kessler::URL, key)
            .map_err(|_| "BOINC did not take the account".to_string())?;
        self.wait_for(
            || {
                rpc.projects().ok().is_some_and(|p| {
                    p.iter()
                        .any(|p| p.url.contains(kessler::HOST) && !p.user_name.is_empty())
                })
            },
            60,
        )
        .then_some(())
        .ok_or(SLOW)?;
        self.say("Joining team 79...");
        self.join(web, key, &rpc);
        if let Some(code) = link {
            self.say("Linking your Kessler@Home account to this wallet...");
            let r = auto_link(web, key, &code, 0, &self.replaced);
            let mut s = lock(&self.state);
            match r {
                Ok(id) => {
                    self.found_user(id);
                    s.link_note.clear();
                }
                // a failure here does not undo the sign-in: the link card says why, and typing the ID still works
                Err(e) => s.link_note = e,
            }
        }
        Ok(())
    }

    /// The team join, and what it says. A failure here does not undo the sign-in.
    fn join(&self, web: &dyn Web, key: &str, rpc: &Boinc) {
        match kessler::join_team(web, key) {
            Ok(()) => {
                let _ = rpc.project_op(kessler::URL, "update"); // the client learns its team at the next contact
                let mut s = lock(&self.state);
                s.team_joined = Some(true);
                s.team_note.clear();
            }
            Err(e) => {
                let mut s = lock(&self.state);
                s.team_joined = Some(false);
                s.team_note = e;
            }
        }
    }

    /// The account key of the Kessler account on this client, read for one team join (from the client's own
    /// account file in the wallet's own science folder: the wallet keeps no copy).
    fn key_of_this_client(&self, watch: &Arc<Mutex<Watch>>) -> Result<Zeroizing<String>, String> {
        let data = lock(watch)
            .bundle
            .as_ref()
            .map(|b| b.data.clone())
            .ok_or("this wallet has no BOINC of its own on this PC")?;
        key_from_account_file(&data.join(format!("account_{}.xml", kessler::HOST)), "this wallet is not signed in to Kessler@Home")
    }

    /// The bundled client, up and answering (started if needed).
    fn client(&self, watch: &Arc<Mutex<Watch>>) -> Result<Boinc, String> {
        let end = Instant::now() + CLIENT_WAIT;
        loop {
            if self.cancel.load(Ordering::SeqCst) {
                return Err("the wallet is closing".into());
            }
            // the lock is let go before the wait: BOINC can take minutes to answer the first time, and the screens
            // (`science.status`), a sign-out and a quit all need it meanwhile
            let up = lock(watch).ensure_client()?;
            match up {
                Some(rpc) => return Ok(rpc),
                None if Instant::now() >= end => return Err("the science client did not start in time".into()),
                None => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    }

    /// As `client`, and it is the wallet's own: an account key is never handed to another program on its port.
    fn own_client(&self, watch: &Arc<Mutex<Watch>>) -> Result<Boinc, String> {
        let rpc = self.client(watch)?;
        if !lock(watch).owns_client() {
            return Err("the science client's port is used by another program: close it and try again".into());
        }
        Ok(rpc)
    }

    /// Detaches every Kessler@Home account on this client and waits until it has let go.
    fn detach_all(&self, rpc: &Boinc) -> Result<(), String> {
        let unsure = "the science client stopped answering: look again in a minute";
        let has = |rpc: &Boinc| rpc.projects().map(|p| p.iter().any(|p| p.url.contains(kessler::HOST)));
        // an answer is needed: a client that cannot be asked is not a client without the account
        if has(rpc).map_err(|_| unsure.to_string())? {
            rpc.project_op(kessler::URL, "detach")
                .map_err(|_| "BOINC would not let go of the Kessler@Home account".to_string())?;
            if !self.wait_for(|| has(rpc) == Ok(false), 40) {
                return Err("BOINC has not let go of the Kessler@Home account yet: look again in a minute".into());
            }
        }
        Ok(())
    }

    fn wait_for(&self, mut done: impl FnMut() -> bool, secs: u64) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            if done() {
                return true;
            }
            if Instant::now() >= end || self.cancel.load(Ordering::SeqCst) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;
    use crate::bundle::Bundle;
    use crate::kessler::{Page, Web};

    const KEY: &str = "0123456789abcdef0123456789abcdef";
    const CODE: &str = "[goose:abcdefghijklmnop]";

    /// Kessler@Home as far as linking goes: am_get_info, and the edit form that sets the name (or does not).
    struct Kessler {
        id: u32,
        name: Mutex<String>,
        takes: bool,
        posts: Mutex<u32>,
    }

    fn site(name: &str, takes: bool) -> Kessler {
        Kessler { id: 570, name: Mutex::new(name.into()), takes, posts: Mutex::new(0) }
    }

    impl Web for Kessler {
        fn get(&self, target: &str, _cookie: Option<&str>) -> Result<Page, String> {
            let n = lock(&self.name).clone();
            let body = if target.starts_with("/am_get_info.php") {
                format!("<am_get_info_reply><success/><id>{}</id><name>{}</name></am_get_info_reply>", self.id, kessler::urlencode(&n))
            } else {
                format!("<form action=\"edit_user_info_action.php\"><input name=\"user_name\" value=\"{n}\"></form>")
            };
            Ok(Page { status: 200, body, location: None })
        }
        fn post(&self, _target: &str, _cookie: &str, form: &str) -> Result<Page, String> {
            *lock(&self.posts) += 1;
            if self.takes {
                let v = form.strip_prefix("user_name=").unwrap();
                let mut out = Vec::new();
                let b = v.as_bytes();
                let mut i = 0;
                while i < b.len() {
                    if b[i] == b'%' {
                        out.push(u8::from_str_radix(&v[i + 1..i + 3], 16).unwrap());
                        i += 3;
                    } else {
                        out.push(b[i]);
                        i += 1;
                    }
                }
                *lock(&self.name) = String::from_utf8(out).unwrap();
            }
            Ok(Page { status: 302, body: String::new(), location: None })
        }
    }

    #[test]
    fn the_code_goes_in_once_and_stays() {
        let k = site("goosey", true);
        assert_eq!(auto_link(&k, KEY, CODE, 0, &AtomicBool::new(false)).unwrap(), 570);
        assert_eq!(*lock(&k.name), format!("goosey {CODE}"));
        // again (a second start, or a crash after the change): nothing is changed
        assert_eq!(auto_link(&k, KEY, CODE, 0, &AtomicBool::new(false)).unwrap(), 570);
        assert_eq!((*lock(&k.posts), lock(&k.name).clone()), (1, format!("goosey {CODE}")));
    }

    #[test]
    fn an_older_code_is_replaced_once() {
        let k = site("goosey [goose:zzzzzzzzzzzzzzzz]", true);
        let once = AtomicBool::new(false);
        // no user ID typed: it may be the code of the person's linked wallet on another PC, so it is left alone
        assert!(auto_link(&k, KEY, CODE, 0, &once).unwrap_err().contains("enter your Kessler user ID 570"));
        assert_eq!((*lock(&k.posts), lock(&k.name).clone()), (0, "goosey [goose:zzzzzzzzzzzzzzzz]".into()));
        assert!(!once.load(Ordering::SeqCst));
        // the person typed this account's user ID: the older code is replaced, once
        assert_eq!(auto_link(&k, KEY, CODE, 570, &once).unwrap(), 570);
        assert_eq!(*lock(&k.name), format!("goosey {CODE}"));
        assert_eq!(auto_link(&k, KEY, CODE, 570, &once).unwrap(), 570);
        assert_eq!(*lock(&k.posts), 1);
        // another wallet put its code back: not replaced a second time this run (no tug of war)
        *lock(&k.name) = "goosey [goose:yyyyyyyyyyyyyyyy]".into();
        assert!(auto_link(&k, KEY, CODE, 570, &once).unwrap_err().contains("keeps putting"));
        assert_eq!(*lock(&k.posts), 1);
        // a typed user ID that is not the signed-in account: the name is left alone
        let k = site("goosey [goose:zzzzzzzzzzzzzzzz]", true);
        assert!(auto_link(&k, KEY, CODE, 571, &AtomicBool::new(false)).unwrap_err().contains("not user 571"));
        assert_eq!(*lock(&k.posts), 0);
        assert_eq!(auto_link(&k, KEY, CODE, 570, &AtomicBool::new(false)).unwrap(), 570);
        assert_eq!((*lock(&k.posts), lock(&k.name).clone()), (1, format!("goosey {CODE}")));
    }

    #[test]
    fn a_name_the_site_refused_or_another_wallets_code_links_nothing() {
        let k = site("goosey", false);
        assert!(auto_link(&k, KEY, CODE, 0, &AtomicBool::new(false)).is_err());
        let k = site("goosey [goose:zzzzzzzzzzzzzzzz] [goose:yyyyyyyyyyyyyyyy]", true);
        assert!(auto_link(&k, KEY, CODE, 0, &AtomicBool::new(false)).unwrap_err().contains("more than one"));
        // this wallet's code next to another one: two codes confirm nothing (08 §9)
        let k = site(&format!("goosey {CODE} [goose:zzzzzzzzzzzzzzzz]"), true);
        assert!(auto_link(&k, KEY, CODE, 0, &AtomicBool::new(false)).is_err());
        assert_eq!(*lock(&k.posts), 0);
    }

    #[test]
    fn a_refused_name_change_does_not_use_up_the_one_replacement() {
        let once = AtomicBool::new(false);
        // the site refuses the change (a network slip): nothing was replaced, so the next try may replace
        let k = site("goosey [goose:zzzzzzzzzzzzzzzz]", false);
        assert!(auto_link(&k, KEY, CODE, 570, &once).is_err());
        assert!(!once.load(Ordering::SeqCst), "a change that did not happen must not use up the replacement");
        assert_eq!(*lock(&k.posts), 1);
        let k = site("goosey [goose:zzzzzzzzzzzzzzzz]", true);
        assert_eq!(auto_link(&k, KEY, CODE, 570, &once).unwrap(), 570);
        assert_eq!(*lock(&k.name), format!("goosey {CODE}"));
        assert!(once.load(Ordering::SeqCst));
    }

    /// Kessler@Home that holds every look at the account until the test lets go.
    struct Held {
        site: Kessler,
        inside: AtomicBool,
        open: AtomicBool,
    }

    impl Web for Held {
        fn get(&self, target: &str, cookie: Option<&str>) -> Result<Page, String> {
            self.inside.store(true, Ordering::SeqCst);
            while !self.open.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            self.site.get(target, cookie)
        }
        fn post(&self, target: &str, cookie: &str, form: &str) -> Result<Page, String> {
            self.site.post(target, cookie, form)
        }
    }

    fn wait(what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(15);
        while !f() {
            assert!(Instant::now() < end, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_link_still_running_when_another_account_signs_in_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("goose-account-switch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("account_{}.xml", kessler::HOST)),
            format!("<account><authenticator>{KEY}</authenticator></account>"),
        )
        .unwrap();
        let none = dir.join("none");
        let watch = Arc::new(Mutex::new(Watch::with_bundle(Some(Bundle::at(none.clone(), none, dir.clone())))));
        let held = Arc::new(Held { site: site("goosey", true), inside: AtomicBool::new(false), open: AtomicBool::new(false) });
        let a = Account::new();
        a.set_web(held.clone());

        assert!(a.begin_link(watch.clone(), CODE.into(), 0));
        wait("the link to look at the account", || held.inside.load(Ordering::SeqCst));
        // another account signs in (the file given does not exist: the job ends at once, which is enough)
        let job = Job::UseInstalled { file: dir.join("no-such-account.xml"), link: None };
        a.begin(watch.clone(), job).unwrap();
        held.open.store(true, Ordering::SeqCst);
        wait("the link to end", || !a.linking.load(Ordering::SeqCst));
        wait("the sign-in to end", || a.snapshot().phase != "working");

        assert_eq!(a.take_found(), None, "a user ID found for the old account");
        assert_eq!(a.signed_in_as(), None);
        assert_eq!(*lock(&held.site.name), "goosey", "the name of an account that was left was changed");
        assert_eq!(a.snapshot().link_note, "", "a note about the old account");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Kessler@Home whose first look at the account after a post gives `back` (the change itself went through).
    struct OddReadBack {
        site: Kessler,
        posted: AtomicBool,
        back: Mutex<Option<Result<Page, String>>>,
    }

    impl Web for OddReadBack {
        fn get(&self, target: &str, cookie: Option<&str>) -> Result<Page, String> {
            if self.posted.load(Ordering::SeqCst) {
                if let Some(back) = lock(&self.back).take() {
                    return back;
                }
            }
            self.site.get(target, cookie)
        }
        fn post(&self, target: &str, cookie: &str, form: &str) -> Result<Page, String> {
            self.posted.store(true, Ordering::SeqCst);
            self.site.post(target, cookie, form)
        }
    }

    #[test]
    fn a_change_that_may_have_gone_through_keeps_the_one_replacement_used() {
        const OTHER: &str = "goosey [goose:yyyyyyyyyyyyyyyy]";
        let page = |status, body: &str| Ok(Page { status, body: body.into(), location: None });
        let other = format!("<am_get_info_reply><success/><id>570</id><name>{}</name></am_get_info_reply>", kessler::urlencode(OTHER));
        // the change is posted, then the read back does not show the old name: it may have happened
        for (what, back) in [
            ("the connection dropped", Err("the connection dropped".into())),
            ("an error page", page(503, "busy")),
            ("a page without the account", page(200, "<html>back soon</html>")),
            ("another wallet's code", page(200, &other)),
        ] {
            let once = AtomicBool::new(false);
            let k = OddReadBack {
                site: site("goosey [goose:zzzzzzzzzzzzzzzz]", true),
                posted: AtomicBool::new(false),
                back: Mutex::new(Some(back)),
            };
            assert!(auto_link(&k, KEY, CODE, 570, &once).is_err(), "{what}");
            assert!(lock(&k.back).is_none(), "{what}: not read back");
            assert!(once.load(Ordering::SeqCst), "{what}: a change that may have happened must keep the replacement used");
            // another wallet put its code back: not replaced a second time
            *lock(&k.site.name) = OTHER.into();
            assert!(auto_link(&k, KEY, CODE, 570, &once).unwrap_err().contains("keeps putting"), "{what}");
            assert_eq!(*lock(&k.site.posts), 1, "{what}");
        }
    }

    /// A temp folder holding a made-up account file, and a watch on it.
    fn rig(tag: &str) -> (std::path::PathBuf, Arc<Mutex<Watch>>) {
        let dir = std::env::temp_dir().join(format!("goose-account-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("account_{}.xml", kessler::HOST)),
            format!("<account><authenticator>{KEY}</authenticator></account>"),
        )
        .unwrap();
        let none = dir.join("none");
        let watch = Arc::new(Mutex::new(Watch::with_bundle(Some(Bundle::at(none.clone(), none, dir.clone())))));
        (dir, watch)
    }

    #[test]
    fn a_sign_in_drops_a_finished_links_user_id_and_note() {
        let (dir, watch) = rig("finished");
        let a = Account::new();
        // a link that ended: the user ID is found, and not yet taken
        a.set_web(Arc::new(site("goosey", true)));
        assert!(a.begin_link(watch.clone(), CODE.into(), 0));
        wait("the link to end", || !a.linking.load(Ordering::SeqCst));
        assert_eq!(a.signed_in_as(), Some(570));
        // a later link ended with a note about that account
        a.set_web(Arc::new(site("goosey [goose:zzzzzzzzzzzzzzzz]", true)));
        assert!(a.begin_link(watch.clone(), CODE.into(), 0));
        wait("the second link to end", || !a.linking.load(Ordering::SeqCst));
        assert!(a.snapshot().link_note.contains("enter your Kessler user ID 570"));

        // another account signs in (the file given does not exist: the job ends at once, which is enough)
        let job = Job::UseInstalled { file: dir.join("no-such-account.xml"), link: None };
        a.begin(watch.clone(), job).unwrap();
        wait("the sign-in to end", || a.snapshot().phase != "working");

        assert_eq!(a.signed_in_as(), None, "the old account is still shown as linked");
        assert_eq!(a.take_found(), None, "a user ID of the old account waits to be taken");
        assert_eq!(a.snapshot().link_note, "", "a note about the old account");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
