//! The Mini wallet's mining: shares for the goose pool, with no node of its own. It trusts the pool's
//! work (g's pick for the Mini, 12-02: no balance proofs, the pool is trusted and the screens say so),
//! so it checks only the form of what the pool sends. The Full wallet's member (goose-node
//! `mine::member`) checks the work against its own chain instead.
//!
//! One thread: sign in (`/pool/hello` with the wallet's sign-in), take work (`/pool/work`), mine it,
//! send shares (`/pool/share`), new work every 15 seconds or when a share says the work is old.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use goose_node::mine::member::QUIET_GAP;
use goose_node::mine::miner::Miner;
use goose_rules::hash::Hash;
use goose_rules::params::Params;
use goose_wallet::node::NodeClient;

pub const REFRESH: Duration = Duration::from_secs(15);
pub const RETRY: Duration = Duration::from_secs(5);
pub const SHARES_PER_SECOND: u32 = 8; // below the 10 a second that the pool checks

#[derive(Default)]
pub struct Want {
    pub on: bool,
    pub threads: usize,
    pub url: String,
    pub signin: Option<Value>,
}

#[derive(Default, Clone)]
pub struct Seen {
    pub state: &'static str,
    pub shares: u64,
    pub blocks: u64,
    pub error: Option<String>,
    /// Since when the pool has not answered at all (any answer, a refusal too, ends it): the wallet moves to
    /// its built-in backup pool after a long silence.
    pub quiet_since: Option<Instant>,
    last_unanswered: Option<Instant>,
}

impl Seen {
    /// Seconds the pool has not answered at all, counted only while calls keep failing (as the Full wallet's
    /// member does: `goose_node::mine::member::QUIET_GAP`).
    pub fn quiet(&self) -> u64 {
        match (self.quiet_since, self.last_unanswered) {
            (Some(t), Some(l)) if l.elapsed().as_secs() <= QUIET_GAP => t.elapsed().as_secs(),
            _ => 0,
        }
    }

    fn unanswered(&mut self) {
        if self.quiet_since.is_none() || self.last_unanswered.is_none_or(|l| l.elapsed().as_secs() > QUIET_GAP) {
            self.quiet_since = Some(Instant::now());
        }
        self.last_unanswered = Some(Instant::now());
    }
}

pub struct Light {
    pub miner: Arc<Miner>,
    want: Arc<Mutex<Want>>,
    seen: Arc<Mutex<Seen>>,
    stop: Arc<AtomicBool>,
}

fn hex32(v: Option<&Value>) -> Option<Hash> {
    let s = v?.as_str()?;
    if s.len() != 64 {
        return None;
    }
    let b = goose_rules::codec::from_hex(s).ok()?;
    b.try_into().ok()
}

impl Light {
    pub fn start(p: Arc<Params>) -> Light {
        let miner = Arc::new(Miner::new(p.clone()));
        let l = Light {
            miner: miner.clone(),
            want: Arc::new(Mutex::new(Want::default())),
            seen: Arc::new(Mutex::new(Seen {
                state: "stopped",
                ..Default::default()
            })),
            stop: Arc::new(AtomicBool::new(false)),
        };
        let (want, seen, stop) = (l.want.clone(), l.seen.clone(), l.stop.clone());
        let _ = std::thread::Builder::new()
            .name("light-member".into())
            .spawn(move || run(p, miner, want, seen, stop));
        l
    }

    pub fn set(&self, w: Want) {
        let mut cur = self.want.lock().unwrap();
        if cur.url != w.url {
            // another pool: the old one's silence is not this one's
            self.seen.lock().unwrap().quiet_since = None;
        }
        *cur = w;
    }

    pub fn update_signin(&self, s: Value) {
        self.want.lock().unwrap().signin = Some(s);
    }

    pub fn want_on(&self) -> (bool, usize) {
        let w = self.want.lock().unwrap();
        (w.on, w.threads)
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().unwrap().clone()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.miner.stop();
    }
}

fn refused_word(e: &str) -> &str {
    e.strip_prefix("the node refused: ")
        .and_then(|r| r.split(' ').next())
        .unwrap_or("")
}

/// A call the pool answered (a refusal is an answer too), or no answer: a pool always names its refusal, so a
/// refusal without a name came from something in front of it.
fn answered<T>(r: &Result<T, String>) -> bool {
    match r {
        Ok(_) => true,
        Err(e) => e.starts_with("the node refused: ") && refused_word(e) != "?",
    }
}

fn run(p: Arc<Params>, miner: Arc<Miner>, want: Arc<Mutex<Want>>, seen: Arc<Mutex<Seen>>, stop: Arc<AtomicBool>) {
    let set = |state: &'static str, error: Option<String>| {
        let mut s = seen.lock().unwrap();
        s.state = state;
        s.error = error;
    };
    // counted for the pool asked only: a late answer from a pool the wallet has since left says nothing
    let heard = |url: &str, r: &Result<serde_json::Map<String, Value>, String>| {
        let w = want.lock().unwrap();
        if w.url != url {
            return;
        }
        let mut s = seen.lock().unwrap();
        if answered(r) {
            s.quiet_since = None;
        } else {
            s.unanswered();
        }
    };
    let mut session: Option<(String, String)> = None; // (url, session)
    while !stop.load(Ordering::SeqCst) {
        let (on, threads, url, signin) = {
            let w = want.lock().unwrap();
            (w.on, w.threads, w.url.clone(), w.signin.clone())
        };
        let Some(signin) = signin.filter(|_| on && threads > 0) else {
            miner.clear_job();
            miner.set_threads(0); // idle threads would keep the 2 GiB dataset (maybe in huge pages)
            set("stopped", None);
            seen.lock().unwrap().quiet_since = None;
            session = None;
            std::thread::sleep(Duration::from_millis(400));
            continue;
        };
        let client = match NodeClient::new(&url, &p) {
            Ok(c) => c,
            Err(e) => {
                set("pool not answering", Some(e));
                std::thread::sleep(RETRY);
                continue;
            }
        };
        if session.as_ref().is_none_or(|(u, _)| *u != url) {
            let r = client.call("POST", "/pool/hello", Some(&signin));
            heard(&url, &r);
            match r {
                Ok(r) => match r.get("session").and_then(Value::as_str) {
                    // it goes into the request line: letters, digits, - and _ only
                    Some(s)
                        if !s.is_empty()
                            && s.len() <= 64
                            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
                    {
                        session = Some((url.clone(), s.to_string()))
                    }
                    _ => {
                        set("pool not answering", Some("the pool's answer has no session".into()));
                        std::thread::sleep(RETRY);
                        continue;
                    }
                },
                Err(e) => {
                    miner.clear_job();
                    set("pool not answering", Some(e));
                    std::thread::sleep(RETRY);
                    continue;
                }
            }
        }
        let sid = session.as_ref().unwrap().1.clone();
        let work = client.call("GET", &format!("/pool/work?session={sid}"), None);
        heard(&url, &work);
        let work = match work {
            Ok(w) => w,
            Err(e) => {
                if refused_word(&e).contains("session") {
                    session = None;
                }
                set(
                    if refused_word(&e) == "busy" {
                        "waiting for the chain"
                    } else {
                        "pool not answering"
                    },
                    Some(e),
                );
                miner.clear_job();
                std::thread::sleep(RETRY);
                continue;
            }
        };
        let job = work
            .get("job")
            .and_then(Value::as_str)
            .filter(|j| j.len() <= 80)
            .map(str::to_string);
        let header = work
            .get("header")
            .and_then(Value::as_str)
            .and_then(|h| goose_rules::codec::from_hex(h).ok())
            .filter(|h| h.len() == 194);
        let (target, share) = (hex32(work.get("target")), hex32(work.get("share_target")));
        let (Some(job), Some(header), Some(target), Some(share)) = (job, header, target, share) else {
            set(
                "pool not answering",
                Some("the pool's work is not in the form of INTERFACE §4".into()),
            );
            std::thread::sleep(RETRY);
            continue;
        };
        if miner.threads() != threads {
            miner.set_threads(threads);
        }
        miner.set_job(job, &header, target, Some(share));
        set("mining", None);
        let start = Instant::now();
        let (mut sec, mut sent) = (Instant::now(), 0u32);
        'work: while start.elapsed() < REFRESH && !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(250));
            {
                let w = want.lock().unwrap();
                if !w.on || w.url != url || w.threads != threads {
                    break;
                }
            }
            for (j, nonce, _hash, block) in miner.poll() {
                if sec.elapsed() >= Duration::from_secs(1) {
                    (sec, sent) = (Instant::now(), 0);
                }
                if sent >= SHARES_PER_SECOND {
                    continue;
                }
                sent += 1;
                let body = json!({"session": sid, "job": j, "nonce": nonce.to_string()});
                let r = client.call("POST", "/pool/share", Some(&body));
                heard(&url, &r);
                match r {
                    Ok(r) => {
                        let mut s = seen.lock().unwrap();
                        s.shares += 1;
                        if block || r.get("block") == Some(&Value::Bool(true)) {
                            s.blocks += 1;
                            drop(s);
                            break 'work; // a new block: new work at once
                        }
                    }
                    Err(e) => {
                        let w = refused_word(&e);
                        if w.contains("session") {
                            session = None;
                        }
                        if w.contains("session") || w == "stale" || w.contains("job") {
                            break 'work;
                        }
                    }
                }
            }
        }
    }
    miner.stop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_refusal_is_an_answer_and_anything_else_is_silence() {
        assert!(answered::<()>(&Ok(())));
        assert!(answered::<()>(&Err("the node refused: busy".into())), "the pool is there");
        assert!(!answered::<()>(&Err("the node refused: ?".into())), "a page from something in front of the pool");
        assert!(!answered::<()>(&Err("the node did not answer: connection refused".into())));
    }

    #[test]
    fn quiet_counts_only_while_calls_keep_failing() {
        let mut s = Seen::default();
        assert_eq!(s.quiet(), 0);
        s.unanswered();
        assert_eq!(s.quiet(), 0, "just started");
        let long_ago = Instant::now() - Duration::from_secs(QUIET_GAP + 30);
        s.quiet_since = Some(long_ago);
        assert!(s.quiet() >= QUIET_GAP + 30, "failing since then, the last failure just now");
        s.last_unanswered = Some(long_ago);
        assert_eq!(s.quiet(), 0, "no failed call for a long time: not a silence");
        s.unanswered();
        assert!(s.quiet() < 5, "a new failure after the gap starts the count again");
    }
}
