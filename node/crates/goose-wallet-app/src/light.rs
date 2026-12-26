//! The Mini wallet's mining: shares for the goose pool, with no node of its own. It trusts the pool's
//! work (the maintainer's pick for the Mini, 12-02: no balance proofs, the pool is trusted and the screens say so),
//! so it checks only the form of what the pool sends. The Full wallet's member (goose-node
//! `mine::member`) checks the work against its own chain instead.
//!
//! One thread: sign in (`/pool/hello` with the wallet's sign-in), take work (`/pool/work`), mine it,
//! send shares (`/pool/share`), new work every 15 seconds or when a share says the work is old.
//!
//! That thread may wait a long time for the pool, so [`Light::set`] itself stops the miner, turns the thread dial
//! and drops the job of a pool the wallet leaves; and a thread that panics is started again with nothing to mine.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use goose_node::mine::member::{BLOCK_TRIES, QUIET_GAP};
use goose_node::mine::miner::Miner;
use goose_node::net::guard::log;
use goose_rules::hash::Hash;
use goose_rules::params::Params;
use goose_wallet::node::NodeClient;

pub const REFRESH: Duration = Duration::from_secs(15);
pub const RETRY: Duration = Duration::from_secs(5);
pub const SHARES_PER_SECOND: u32 = 8; // below the 10 a second that the pool checks
/// Winning blocks still handed in from a batch after a stop or a pool change: an honest pool's batch rarely holds
/// more than one, and each may wait long for its answer.
pub const LAST_WINS: usize = 3;

#[derive(Default)]
pub struct Want {
    pub on: bool,
    pub threads: usize,
    pub url: String,
    pub signin: Option<Value>,
}

impl Want {
    fn mines(&self) -> bool {
        self.on && self.threads > 0 && self.signin.is_some()
    }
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
    /// Mining was set off or sent to another pool (which takes the miner's job away) and `run` has not seen it
    /// yet. Written under the `want` lock.
    cut: Arc<AtomicBool>,
}

/// A lock that a panicked thread left behind is still usable: a stop, and so the wallet's lock, must always get
/// through (each guarded value is whole after every step that writes it).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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
            cut: Arc::new(AtomicBool::new(false)),
        };
        let (want, seen, stop, cut) = (l.want.clone(), l.seen.clone(), l.stop.clone(), l.cut.clone());
        let _ = std::thread::Builder::new()
            .name("light-member".into())
            .spawn(move || keep_running(&miner, &seen, &stop, || run(&p, &miner, &want, &seen, &stop, &cut)));
        l
    }

    /// What the person wants holds at once, for the miner too: `run` may be waiting for the pool's answer.
    pub fn set(&self, w: Want) {
        let mut cur = lock(&self.want);
        let moved = cur.url != w.url;
        *cur = w;
        if moved || !cur.mines() {
            self.miner.clear_job();
            self.cut.store(true, Ordering::SeqCst); // `run` takes new work, also when mining is on again by then
        }
        if !cur.mines() {
            self.miner.set_threads(0);
        } else if self.miner.threads() > 0 {
            self.miner.set_threads(cur.threads); // `run` starts the threads of a miner that has none
        }
        if moved {
            // another pool: the old one's silence is not this one's
            lock(&self.seen).quiet_since = None;
        }
    }

    pub fn update_signin(&self, s: Value) {
        lock(&self.want).signin = Some(s);
    }

    pub fn want_on(&self) -> (bool, usize) {
        let w = lock(&self.want);
        (w.on, w.threads)
    }

    pub fn seen(&self) -> Seen {
        lock(&self.seen).clone()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.miner.stop();
    }

    /// For tests: the sign-in the miner holds.
    #[cfg(test)]
    pub fn signin(&self) -> Option<Value> {
        lock(&self.want).signin.clone()
    }

    /// For tests: a thread dies while it holds `want`.
    #[cfg(test)]
    pub fn break_set(&self) {
        let want = self.want.clone();
        let _ = std::thread::spawn(move || {
            let _held = want.lock();
            panic!("on purpose");
        })
        .join();
    }
}

fn refused_word(e: &str) -> &str {
    e.strip_prefix("the node refused: ")
        .and_then(|r| r.split(' ').next())
        .unwrap_or("")
}

/// A call the pool answered (a refusal is an answer too), or no answer: a pool always names its refusal, so a
/// refusal without a name came from something in front of it.
pub(crate) fn answered<T>(r: &Result<T, String>) -> bool {
    match r {
        Ok(_) => true,
        Err(e) => e.starts_with("the node refused: ") && refused_word(e) != "?",
    }
}

/// Runs `body` until it ends. One that panics starts over after a while; until then nothing is mined, for nobody
/// would send the shares.
fn keep_running(miner: &Miner, seen: &Mutex<Seen>, stop: &AtomicBool, body: impl Fn()) {
    while catch_unwind(AssertUnwindSafe(&body)).is_err() && !stop.load(Ordering::SeqCst) {
        miner.clear_job();
        miner.set_threads(0);
        log::error("the light mining thread failed; it starts again");
        lock(seen).state = "pool not answering";
        std::thread::sleep(RETRY);
    }
}

fn run(
    p: &Arc<Params>,
    miner: &Miner,
    want: &Mutex<Want>,
    seen: &Mutex<Seen>,
    stop: &AtomicBool,
    cut: &AtomicBool,
) {
    let set = |state: &'static str, error: Option<String>| {
        let mut s = lock(seen);
        s.state = state;
        s.error = error;
    };
    // counted for the pool asked only: a late answer from a pool the wallet has since left says nothing
    let heard = |url: &str, r: &Result<serde_json::Map<String, Value>, String>| {
        let w = lock(want);
        if w.url != url {
            return;
        }
        let mut s = lock(seen);
        if answered(r) {
            s.quiet_since = None;
        } else {
            s.unanswered();
        }
    };
    // a stop, or another pool or thread count than the ones the work was asked with (`w`: the locked `want`)
    let changed = |w: &Want, url: &str, threads: usize| {
        stop.load(Ordering::SeqCst) || cut.load(Ordering::SeqCst) || w.url != url || w.threads != threads
    };
    let mut session: Option<(String, String)> = None; // (url, session)
    let (mut sec, mut sent) = (Instant::now(), 0u32);
    // winning blocks the pool has not judged yet: (job, nonce, times handed in, when last)
    let mut again: Vec<(String, u64, u8, Instant)> = Vec::new();
    while !stop.load(Ordering::SeqCst) {
        let (threads, url, signin) = {
            let w = lock(want);
            cut.store(false, Ordering::SeqCst);
            (w.threads, w.url.clone(), w.signin.clone().filter(|_| w.mines()))
        };
        let Some(signin) = signin else {
            miner.clear_job();
            miner.set_threads(0); // idle threads would keep the 2 GiB dataset (maybe in huge pages)
            set("stopped", None);
            lock(seen).quiet_since = None;
            session = None;
            std::thread::sleep(Duration::from_millis(400));
            continue;
        };
        let client = match NodeClient::new(&url, p) {
            Ok(c) => c,
            Err(e) => {
                miner.clear_job();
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
                        session = Some((url.clone(), s.to_string()));
                        again.clear(); // a job belongs to its session
                    }
                    _ => {
                        miner.clear_job();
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
                    if matches!(refused_word(&e), "busy" | "not_ready") {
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
            .filter(|h| h.len() == 194)
            // the miner builds the key of the next epoch too, so there must be one
            .filter(|h| u64::from_le_bytes(h[2..10].try_into().unwrap()).checked_add(p.epoch_blocks).is_some());
        let (target, share) = (hex32(work.get("target")), hex32(work.get("share_target")));
        let (Some(job), Some(header), Some(target), Some(share)) = (job, header, target, share) else {
            miner.clear_job();
            set(
                "pool not answering",
                Some("the pool's work is not in the form of INTERFACE §4".into()),
            );
            std::thread::sleep(RETRY);
            continue;
        };
        {
            // the pool may have answered late: a stop since then holds (`Light::set` waits for this lock)
            let w = lock(want);
            if changed(&w, &url, threads) {
                continue;
            }
            if miner.threads() != threads {
                miner.set_threads(threads);
            }
            miner.set_job(job.clone(), &header, target, Some(share));
        }
        set("mining", None);
        let start = Instant::now();
        'work: while start.elapsed() < REFRESH && !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(250));
            if changed(&lock(want), &url, threads) {
                break;
            }
            // the pool counts a second at a time, so a winning block is handed in again after one
            let (due, wait): (Vec<_>, _) = again.into_iter().partition(|w| w.3.elapsed() >= Duration::from_secs(1));
            again = wait;
            let mut found: Vec<_> = due.into_iter().map(|(j, nonce, tries, _)| (j, nonce, true, tries)).collect();
            found.extend(miner.poll().into_iter().map(|(j, nonce, _hash, block)| (j, nonce, block, 0)));
            found.sort_by_key(|f| !f.2); // a winning block first, and never held back by the cap
            let mut last_wins = 0;
            for (j, nonce, block, tries) in found {
                if sec.elapsed() >= Duration::from_secs(1) {
                    (sec, sent) = (Instant::now(), 0);
                }
                // the batch may be long and each answer slow, so a stop ends it here too (`cut`: a stop or a pool
                // change; the thread dial has no need to)
                if stop.load(Ordering::SeqCst) || cut.load(Ordering::SeqCst) {
                    if !block || last_wins == LAST_WINS {
                        break;
                    }
                    last_wins += 1;
                }
                if !block && sent >= SHARES_PER_SECOND {
                    continue;
                }
                sent += 1;
                let body = json!({"session": sid, "job": j, "nonce": nonce.to_string()});
                let r = client.call("POST", "/pool/share", Some(&body));
                heard(&url, &r);
                let reached = answered(&r);
                match r {
                    Ok(r) => {
                        // counted only when the pool says its node took the block: a winning hash alone is no block
                        let taken = r.get("block") == Some(&Value::Bool(true));
                        let mut s = lock(seen);
                        s.shares += 1;
                        s.blocks += u64::from(taken);
                        drop(s);
                        if block || taken {
                            break 'work; // a winning hash: new work at once
                        }
                    }
                    Err(e) => {
                        let w = refused_word(&e);
                        if w.contains("session") {
                            session = None;
                        }
                        // an old job ends the round only when it is the one being mined
                        if w.contains("session") || ((w == "stale" || w.contains("job")) && j == job) {
                            break 'work;
                        }
                        let judged = reached && w != "too_many" && w != "busy";
                        if block && !judged && tries + 1 < BLOCK_TRIES {
                            again.push((j, nonce, tries + 1, Instant::now()));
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
    use std::io::{Read, Write};
    use std::sync::mpsc::{channel, Receiver, Sender};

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

    /// The first state the wallet shows after a pool that takes the sign-in refused its call for work with `word`.
    fn state_when_work_is_refused(word: &'static str) -> Seen {
        use std::io::{BufRead, BufReader, Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut r = BufReader::new(c.unwrap());
                let (mut first, mut len) = (String::new(), 0);
                r.read_line(&mut first).unwrap();
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if let Some(n) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                    if h.trim().is_empty() {
                        break;
                    }
                }
                r.read_exact(&mut vec![0; len]).unwrap();
                let (status, body) = if first.starts_with("POST /pool/hello") {
                    ("200 OK", json!({"ok": true, "session": "s"}))
                } else {
                    ("503 Service Unavailable", json!({"ok": false, "error": word, "detail": ""}))
                };
                let body = body.to_string();
                let head = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}", body.len());
                write!(r.get_mut(), "{head}\r\nConnection: close\r\n\r\n{body}").unwrap();
            }
        });
        let v = goose_node::testnet::test_values("goosecoin-3-test", &[], Some(1_790_000_000)).unwrap();
        let light = Light::start(Arc::new(Params::new(v).unwrap()));
        light.set(Want { on: true, threads: 1, url, signin: Some(json!({})) });
        let until = Instant::now() + Duration::from_secs(60);
        while light.seen().error.is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        light.stop();
        light.seen()
    }

    #[test]
    fn a_pool_that_waits_for_its_chain_is_not_shown_as_silent() {
        for (word, state) in [
            ("not_ready", "waiting for the chain"),
            ("busy", "waiting for the chain"),
            ("no_session", "pool not answering"),
        ] {
            let s = state_when_work_is_refused(word);
            assert_eq!(s.error, Some(format!("the node refused: {word}")));
            assert_eq!(s.state, state, "{word}");
            assert_eq!(s.quiet(), 0, "a refusal is an answer: no move to the backup pool");
        }
    }
    const ALL: Hash = [0xff; 32]; // every hash is a share
    const NONE: Hash = [0; 32]; // no hash is a block

    /// A fake pool on this computer: `answer` gets the path (no query) and the body of each call.
    fn fake_pool(answer: impl Fn(&str, Value) -> (u16, Value) + Send + Sync + 'static) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let (mut req, mut buf) = (Vec::new(), [0u8; 4096]);
                let (path, body) = loop {
                    let text = String::from_utf8_lossy(&req).to_string();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let len = head
                            .lines()
                            .filter_map(|l| l.split_once(':'))
                            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                            .map_or(0, |(_, v)| v.trim().parse().unwrap());
                        if body.len() >= len {
                            let path = head.split_whitespace().nth(1).unwrap_or("/");
                            break (
                                path.split('?').next().unwrap().to_string(),
                                serde_json::from_str(body).unwrap_or(Value::Null),
                            );
                        }
                    }
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break (String::new(), Value::Null),
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                };
                let (st, v) = answer(&path, body);
                let v = v.to_string();
                let _ = write!(s, "HTTP/1.1 {st} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{v}", v.len());
            }
        });
        url
    }

    fn work(block: &Hash) -> Value {
        let hex = goose_rules::codec::to_hex;
        json!({"job": "j", "header": hex(&[0; 194]), "target": hex(block), "share_target": hex(&ALL)})
    }

    fn refuse(word: &str) -> (u16, Value) {
        (409, json!({"error": word}))
    }

    /// Light mining with the test proof of work.
    fn mine(url: &str) -> (Light, Arc<Params>) {
        let p = Arc::new(goose_wallet::params_for("goosecoin-3-test", &[], Some(1_700_000_000)).unwrap());
        let l = Light::start(p.clone());
        l.set(want(true, url));
        (l, p)
    }

    fn want(on: bool, url: &str) -> Want {
        Want { on, threads: 1, url: url.into(), signin: on.then(|| json!({})) }
    }

    fn wait_for(l: &Light, state: &str) {
        let end = Instant::now() + Duration::from_secs(30);
        while l.seen().state != state {
            assert!(Instant::now() < end, "never {state:?}: {:?}", l.seen().state);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Every hash is a share here, so a miner that still has a job finds something at once.
    fn hashing(l: &Light) -> bool {
        finds(&l.miner)
    }

    fn finds(m: &Miner) -> bool {
        std::thread::sleep(Duration::from_millis(50)); // the hash begun last is finished
        m.poll();
        std::thread::sleep(Duration::from_millis(100));
        !m.poll().is_empty()
    }

    // On a busy computer a mining thread may wait for its turn, to begin or to end its last hash: both of these
    // look for up to 3 seconds, less than a call waits for the pool.
    fn finds_soon(m: &Miner) -> bool {
        (0..20).any(|_| finds(m))
    }

    fn goes_on(m: &Miner) -> bool {
        (0..20).all(|_| finds(m))
    }

    #[test]
    fn winning_blocks_go_first_and_past_the_share_cap() {
        const WINS: usize = 40; // under the cap of 8 a second these would take about 4 seconds
        let mut target = ALL; // 1 hash in 16 is a block: some in every batch, and plain shares around them
        target[0] = 0x0f;
        let (tx, shares): (Sender<(u64, Instant)>, _) = channel();
        let (tx, n) = (Mutex::new(tx), std::sync::atomic::AtomicUsize::new(0));
        let url = fake_pool(move |path, body| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            "/pool/work" => (200, work(&target)),
            _ => {
                let nonce = body["nonce"].as_str().unwrap().parse().unwrap();
                let _ = tx.lock().unwrap().send((nonce, Instant::now()));
                // "low_share" keeps the job, so the batch goes on; "stale" ends it when enough was seen
                refuse(if n.fetch_add(1, Ordering::SeqCst) + 1 < WINS { "low_share" } else { "stale" })
            }
        });
        let (l, p) = mine(&url);
        let got: Vec<(u64, Instant)> =
            (0..WINS).map(|_| shares.recv_timeout(Duration::from_secs(30)).expect("a share")).collect();
        l.stop();
        for (i, (nonce, _)) in got.iter().enumerate() {
            let mut header = [0; 194];
            header[186..].copy_from_slice(&nonce.to_le_bytes());
            assert!(goose_rules::pow::pow_hash(&p, &header) <= target, "share {i} was a plain one, sent before a win");
        }
        let took = got[WINS - 1].1 - got[0].1;
        assert!(took < Duration::from_secs(3), "the share cap held winning blocks back: {took:?}");
    }

    #[test]
    fn a_winning_block_the_pool_did_not_judge_is_handed_in_again() {
        let mut target = ALL; // 1 hash in 65536 is a block
        (target[0], target[1]) = (0, 0);
        let (tx, shares) = channel();
        let tx = Mutex::new(tx);
        let url = fake_pool(move |path, body| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            "/pool/work" => (200, work(&target)),
            _ => {
                let nonce: u64 = body["nonce"].as_str().unwrap().parse().unwrap();
                let _ = tx.lock().unwrap().send((nonce, Instant::now()));
                match nonce % 4 {
                    0 => refuse("too_many"),
                    1 => refuse("busy"),
                    2 => (502, json!({})), // not the pool's own answer
                    _ => refuse("low_share"),
                }
            }
        });
        let (l, p) = mine(&url);
        let mut tries: std::collections::HashMap<u64, Vec<Instant>> = Default::default();
        let end = Instant::now() + Duration::from_secs(60);
        while !(0..3).all(|k| tries.iter().any(|(n, t)| n % 4 == k && t.len() == BLOCK_TRIES as usize)) {
            assert!(Instant::now() < end, "a winning block was not handed in {BLOCK_TRIES} times for each answer");
            let (nonce, at) = shares.recv_timeout(Duration::from_secs(30)).expect("a share");
            tries.entry(nonce).or_default().push(at);
        }
        std::thread::sleep(Duration::from_millis(1500)); // time for one try too many
        l.stop();
        for (nonce, at) in shares.try_iter() {
            tries.entry(nonce).or_default().push(at);
        }
        for (nonce, t) in tries.iter().filter(|(_, t)| t.len() > 1) {
            assert!(t.len() <= BLOCK_TRIES as usize, "handed in {} times", t.len());
            assert!(nonce % 4 != 3, "the pool had judged it");
            assert!(t.windows(2).all(|w| w[1] - w[0] >= Duration::from_millis(900)), "not from the next second on");
            let mut header = [0; 194];
            header[186..].copy_from_slice(&nonce.to_le_bytes());
            assert!(goose_rules::pow::pow_hash(&p, &header) <= target, "a plain share was handed in again");
        }
    }

    #[test]
    fn a_share_for_the_job_before_does_not_end_the_round() {
        let (tx, current) = channel();
        let (tx, works) = (Mutex::new(tx), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
        let asked = works.clone();
        let url = fake_pool(move |path, body| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            "/pool/work" => {
                let n = asked.fetch_add(1, Ordering::SeqCst) + 1;
                if n == 2 {
                    std::thread::sleep(Duration::from_millis(100)); // shares for j1 are found meanwhile
                }
                let mut w = work(&NONE);
                w["job"] = json!(format!("j{n}"));
                w["share_target"] = json!(format!("00{}", "ff".repeat(31))); // few enough that the miner keeps them all
                (200, w)
            }
            _ if body["job"] == json!("j1") => refuse("old_job"), // ends the first round, and says nothing about j2
            _ => {
                let _ = tx.lock().unwrap().send(body["job"].clone());
                refuse("low_share")
            }
        });
        let (l, _) = mine(&url);
        let first = current.recv_timeout(Duration::from_secs(30)).expect("a share for the current job");
        assert_eq!(first, json!("j2"));
        assert_eq!(works.load(Ordering::SeqCst), 2, "a share for j1 ended the round of j2");
        l.stop();
    }

    /// Every hash wins here and the pool answers `answer` to each: what was counted once three were answered.
    fn after_winning_hashes(answer: Value) -> Seen {
        let works = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let asked = works.clone();
        let url = fake_pool(move |path, _| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            "/pool/work" => {
                asked.fetch_add(1, Ordering::SeqCst);
                (200, work(&ALL))
            }
            _ => (200, answer.clone()),
        });
        let (l, _) = mine(&url);
        let end = Instant::now() + Duration::from_secs(30);
        while l.seen().shares == 0 {
            assert!(Instant::now() < end, "no share was answered");
            std::thread::sleep(Duration::from_millis(20));
        }
        // a winning hash ends the round, counted or not: three rounds come well inside one of 15 seconds
        let end = Instant::now() + Duration::from_secs(10);
        while l.seen().shares < 3 || works.load(Ordering::SeqCst) < 3 {
            assert!(Instant::now() < end, "a winning hash did not end the round");
            std::thread::sleep(Duration::from_millis(20));
        }
        l.stop();
        l.seen()
    }

    #[test]
    fn only_a_block_the_pool_says_it_took_is_counted() {
        // not taken, not said, and not the word the interface gives
        for answer in [
            json!({"ok": true, "block": false}),
            json!({"ok": true}),
            json!({"ok": true, "block": "true"}),
        ] {
            let s = after_winning_hashes(answer.clone());
            assert_eq!(s.blocks, 0, "{answer}");
        }
        let s = after_winning_hashes(json!({"ok": true, "block": true}));
        assert_eq!(s.blocks, s.shares);
    }

    #[test]
    fn a_start_right_after_a_stop_mines_again_at_once() {
        let url = fake_pool(|path, _| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            "/pool/work" => (200, work(&NONE)),
            _ => (200, json!({"ok": true})),
        });
        let (l, _) = mine(&url);
        wait_for(&l, "mining");
        let start = Instant::now();
        l.set(want(false, &url));
        l.set(want(true, &url));
        while !hashing(&l) {
            assert!(start.elapsed() < Duration::from_secs(8), "idle until the next work is due");
        }
        l.stop();
    }

    #[test]
    fn a_stop_ends_hashing_at_once_while_the_pool_hangs_and_after_it_answers() {
        let (asked, hangs) = channel();
        let (go, goes): (Sender<()>, Receiver<()>) = channel();
        let (asked, goes) = (Mutex::new((asked, 0)), Mutex::new(goes));
        let url = fake_pool(move |path, _| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            "/pool/work" => {
                let mut a = asked.lock().unwrap();
                a.1 += 1;
                if a.1 == 2 {
                    let _ = a.0.send(());
                    let _ = goes.lock().unwrap().recv(); // no answer until the test says so
                }
                (200, work(&NONE))
            }
            _ => refuse("stale"), // new work at once
        });
        let (l, _) = mine(&url);
        hangs.recv_timeout(Duration::from_secs(30)).expect("asked for work again");
        assert!(finds_soon(&l.miner), "the old job goes on while new work is asked for");
        l.set(want(false, &url));
        assert!(!goes_on(&l.miner), "still hashing after the stop");
        go.send(()).unwrap();
        wait_for(&l, "stopped");
        assert!(l.miner.poll().is_empty(), "the late work was mined after the stop");
        l.stop();
    }

    #[test]
    fn an_old_job_is_dropped_when_the_pool_gives_nothing_to_mine() {
        // the pool's second sign-in has no session, or its second work is not work
        for broken in ["/pool/hello", "/pool/work"] {
            let asked = Mutex::new(0);
            let url = fake_pool(move |path, _| {
                if path == broken {
                    let mut a = asked.lock().unwrap();
                    *a += 1;
                    if *a > 1 {
                        return (200, json!({}));
                    }
                }
                match path {
                    "/pool/hello" => (200, json!({"session": "s"})),
                    "/pool/work" => (200, work(&NONE)),
                    _ => refuse("no_session"), // sign in and take work again
                }
            });
            let (l, _) = mine(&url);
            wait_for(&l, "pool not answering");
            assert!(!goes_on(&l.miner), "{broken}: still hashing the old job");
            l.stop();
        }
        // the wallet is sent to something that is not an address
        let url = fake_pool(|path, _| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            "/pool/work" => (200, work(&NONE)),
            _ => (200, json!({"ok": true})),
        });
        let (l, _) = mine(&url);
        wait_for(&l, "mining");
        l.set(want(true, "not an address"));
        wait_for(&l, "pool not answering");
        assert!(!goes_on(&l.miner), "the address: still hashing the old job");
        l.stop();
    }

    #[test]
    fn a_stop_holds_after_a_panic_under_the_locks() {
        let url = fake_pool(|path, _| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            "/pool/work" => (200, work(&NONE)),
            _ => (200, json!({"ok": true})),
        });
        let (l, _) = mine(&url);
        wait_for(&l, "mining");
        let (want_lock, seen_lock) = (l.want.clone(), l.seen.clone());
        let r = std::thread::spawn(move || {
            let _held = (want_lock.lock(), seen_lock.lock());
            panic!("on purpose, with both locks held");
        });
        assert!(r.join().is_err() && l.want.is_poisoned() && l.seen.is_poisoned());
        l.update_signin(json!({}));
        l.set(want(false, "http://127.0.0.1:1")); // another address: `seen` is taken too
        assert!(!l.want_on().0);
        assert!(!goes_on(&l.miner), "still hashing after the stop");
        wait_for(&l, "stopped");
        l.stop();
    }

    #[test]
    fn work_with_a_height_that_does_not_fit_is_refused_and_a_stop_still_works() {
        // the last heights have no next epoch, so the miner cannot build the key after theirs
        let url = fake_pool(|path, _| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            _ => {
                let mut header = [0; 194];
                header[2..10].copy_from_slice(&u64::MAX.to_le_bytes());
                let mut w = work(&NONE);
                w["header"] = json!(goose_rules::codec::to_hex(&header));
                (200, w)
            }
        });
        // RandomX: the test proof of work has no epoch keys
        let v = goose_rules::params::Values::network("goosecoin-3-rehearsal").unwrap();
        let l = Light::start(Arc::new(Params::new(v).unwrap()));
        l.set(want(true, &url));
        wait_for(&l, "pool not answering");
        l.set(want(false, &url));
        assert!(!l.want_on().0);
        wait_for(&l, "stopped");
        l.stop();
    }

    #[test]
    fn a_stop_ends_the_batch_of_plain_shares() {
        let (asked, hangs) = channel();
        let (go, goes): (Sender<()>, Receiver<()>) = channel();
        let (asked, goes) = (Mutex::new(asked), Mutex::new(goes));
        let shares = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = shares.clone();
        let url = fake_pool(move |path, _| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            "/pool/work" => (200, work(&NONE)),
            _ => {
                if n.fetch_add(1, Ordering::SeqCst) == 0 {
                    let _ = asked.lock().unwrap().send(());
                    let _ = goes.lock().unwrap().recv(); // no answer until the test says so
                }
                (200, json!({"ok": true}))
            }
        });
        let (l, _) = mine(&url);
        hangs.recv_timeout(Duration::from_secs(30)).expect("a share");
        l.set(want(false, &url));
        go.send(()).unwrap();
        wait_for(&l, "stopped");
        assert_eq!(shares.load(Ordering::SeqCst), 1, "the rest of the batch was sent after the stop");
        l.stop();
    }

    /// A pool that takes the sign-in and gives `target` as the block target. It answers the first share only when
    /// the test says so, and every share with `low_share`. Gives (its address, the shares it got, "it holds the
    /// first share", "answer it").
    fn slow_pool(target: Hash) -> (String, Arc<std::sync::atomic::AtomicUsize>, Receiver<()>, Sender<()>) {
        let ((asked, hangs), (go, goes)) = (channel(), channel::<()>());
        let (asked, goes) = (Mutex::new(asked), Mutex::new(goes));
        let shares = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = shares.clone();
        let url = fake_pool(move |path, _| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            "/pool/work" => (200, work(&target)),
            _ => {
                if n.fetch_add(1, Ordering::SeqCst) == 0 {
                    let _ = asked.lock().unwrap().send(());
                    let _ = goes.lock().unwrap().recv();
                }
                refuse("low_share")
            }
        });
        (url, shares, hangs, go)
    }

    #[test]
    fn a_stop_the_dial_and_a_pool_change_do_not_wait_for_the_pool() {
        let (url, shares, hangs, go) = slow_pool(NONE);
        let (l, _) = mine(&url);
        hangs.recv_timeout(Duration::from_secs(30)).expect("a share");
        // from here the light thread waits for the pool's answer
        for threads in [3, 1] {
            l.set(Want { threads, ..want(true, &url) });
            assert_eq!(l.miner.threads(), threads, "the dial waits for the pool");
        }
        assert!(finds_soon(&l.miner), "the dial took the job away");
        let (other, other_shares, _hangs, _go) = slow_pool(NONE);
        l.set(want(true, &other));
        assert!(!goes_on(&l.miner), "still hashing for the pool the wallet left");
        l.set(want(false, &other));
        assert_eq!(l.miner.threads(), 0, "the threads of a stopped miner wait for the pool");
        l.set(want(true, &other));
        go.send(()).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while other_shares.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < end, "never mined for the other pool");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(shares.load(Ordering::SeqCst), 1, "the rest of the batch went to the pool the wallet left");
        l.stop();
    }

    #[test]
    fn a_stop_ends_a_batch_of_winning_blocks_after_a_few() {
        let (url, shares, hangs, go) = slow_pool(ALL); // every hash is a block, says this pool
        let (l, _) = mine(&url);
        hangs.recv_timeout(Duration::from_secs(30)).expect("a share");
        std::thread::sleep(Duration::from_millis(300));
        l.set(want(false, &url));
        go.send(()).unwrap();
        wait_for(&l, "stopped");
        let n = shares.load(Ordering::SeqCst);
        assert!((2..=1 + LAST_WINS).contains(&n), "{n} winning blocks were handed in");
        l.stop();
    }

    #[test]
    fn a_light_thread_that_panics_leaves_no_miner_running() {
        // a miner that no other thread touches
        let miner = Miner::new(Arc::new(
            goose_wallet::params_for("goosecoin-3-test", &[], Some(1_700_000_000)).unwrap(),
        ));
        let runs = Mutex::new(Vec::new()); // what each run finds at its start: (threads, hashing)
        let start = Instant::now();
        keep_running(&miner, &Mutex::new(Seen::default()), &AtomicBool::new(false), || {
            let mut runs = lock(&runs);
            runs.push((miner.threads(), finds(&miner)));
            if runs.len() == 1 {
                miner.set_threads(1);
                miner.set_job("j".into(), &[0; 194], NONE, Some(ALL));
                runs.push((miner.threads(), finds_soon(&miner)));
                panic!("on purpose, with the miner at work");
            }
        });
        let took = start.elapsed();
        miner.stop();
        assert_eq!(*lock(&runs), [(0, false), (1, true), (0, false)], "the miner went on alone");
        assert!(took >= RETRY, "not in a tight loop");
    }

    #[test]
    fn a_light_thread_that_panics_starts_over_and_takes_a_stop() {
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = asked.clone();
        let url = fake_pool(move |path, _| match path {
            "/pool/hello" => (200, json!({"session": "s"})),
            _ => {
                n.fetch_add(1, Ordering::SeqCst);
                (200, work(&NONE))
            }
        });
        let v = goose_rules::params::Values::network("goosecoin-3-rehearsal").unwrap();
        let mut p = Params::new(v).unwrap();
        p.epoch_blocks = 0; // no network has this: each work divides by it, so the thread panics
        let l = Light::start(Arc::new(p));
        l.set(want(true, &url));
        let end = Instant::now() + Duration::from_secs(30);
        while asked.load(Ordering::SeqCst) < 2 {
            assert!(Instant::now() < end, "the light thread never started over");
            std::thread::sleep(Duration::from_millis(20));
        }
        l.set(want(false, &url));
        wait_for(&l, "stopped");
        assert_eq!(l.miner.threads(), 0);
        l.stop();
    }
}
