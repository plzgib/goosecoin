//! The send tracker against a stand-in pool whose answers the test sets: a send is "in block N" when the node
//! says so, however far back; "not found" never makes it refused; a block that leaves the best chain puts the
//! send back on its way (its signed bytes are kept until it is deep); a lost request writes no false "received"
//! line; a height at the top of the range does no harm. Fast, no mining.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use goose_rules::params::Params;
use goose_wallet::keys::Keys;
use goose_wallet_app::backend::{Backend, Config, Edition};
use goose_wallet_app::tracker::DEEP;
use serde_json::{json, Value};

const NET: &str = "goosecoin-3-test";
const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";

fn tp() -> Vec<String> {
    vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")]
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], Value::Bool(true), "{v}");
    v
}

/// What the stand-in answers to `GET /api/tx?id=`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tx {
    /// In the block at this height (the tip is `Pool::height`).
    Mined(u64),
    Waiting,
    Unknown,
    /// An older pool: no such call (404).
    NoCall,
    /// 503, once.
    LostOnce,
}

/// What a test has the stand-in do between making an `/api/account` answer and sending it.
type Meanwhile = Box<dyn FnOnce() + Send>;

struct Pool {
    url: String,
    height: Arc<AtomicU64>,
    nonce: Arc<AtomicU64>,
    balance: Arc<AtomicU64>,
    tx: Arc<Mutex<Tx>>,
    /// What `POST /api/tx` says (the whole answer).
    post: Arc<Mutex<Value>>,
    asked: Arc<AtomicU64>,
    /// Another chain's block at the same height: the tip's id changes.
    tip_id: Arc<AtomicU64>,
    /// The tip's block id when the test links blocks itself.
    tip_text: Arc<Mutex<Option<String>>>,
    /// How old the tip is, in seconds (a node that is syncing has an old one).
    tip_age: Arc<AtomicU64>,
    /// The next lookups: the first `skip` are answered, then `lose` are lost (503).
    skip: Arc<AtomicU64>,
    lose: Arc<AtomicU64>,
    /// The `tx` of every `POST /api/tx` the pool took (hex).
    posts: Arc<Mutex<Vec<String>>>,
    /// What `POST /api/tx` says to one send (by its signed bytes, hex) instead of `post`.
    post_for: Arc<Mutex<std::collections::HashMap<String, Value>>>,
    /// `GET /api/block` requests (an older pool is looked through block by block).
    blocks_asked: Arc<AtomicU64>,
    /// What `GET /api/tx?id=` says to one send (by its id, hex) instead of `tx`.
    tx_for: Arc<Mutex<std::collections::HashMap<String, Tx>>>,
    /// The id of every `GET /api/tx?id=` the pool took.
    asked_ids: Arc<Mutex<Vec<String>>>,
    /// More fields of the `/api/account` answer (`vesting`, `held`).
    drips: Arc<Mutex<serde_json::Map<String, Value>>>,
    /// What `GET /api/block?height=` answers (hex); a height not here is not found.
    blocks: Arc<Mutex<std::collections::HashMap<u64, String>>>,
    /// The heights that `GET /api/history` lists, newest first; None: a pool without the call.
    history: Arc<Mutex<Option<Vec<u64>>>>,
    /// Run once, after the next `/api/account` answer is made and before it goes out.
    meanwhile: Arc<Mutex<Option<Meanwhile>>>,
}

fn read_request(s: &TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut r = BufReader::new(s.try_clone().ok()?);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let mut it = line.split(' ');
    let (m, t) = (it.next()?.to_string(), it.next()?.to_string());
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        r.read_line(&mut h).ok()?;
        if h.trim().is_empty() {
            break;
        }
        if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
            len = v.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    Some((m, t, body))
}

fn answer(mut s: TcpStream, status: u16, v: &Value) {
    let b = v.to_string();
    let _ = write!(
        s,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
        b.len()
    );
}

fn pool(p: &Params) -> Pool {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let f = Pool {
        url: format!("http://127.0.0.1:{}", l.local_addr().unwrap().port()),
        height: Arc::new(AtomicU64::new(5000)),
        nonce: Arc::new(AtomicU64::new(0)),
        balance: Arc::new(AtomicU64::new(10 * p.coin)),
        tx: Arc::new(Mutex::new(Tx::Unknown)),
        post: Arc::new(Mutex::new(json!({"ok": true, "status": "known"}))),
        asked: Arc::new(AtomicU64::new(0)),
        tip_id: Arc::new(AtomicU64::new(1)),
        tip_text: Arc::new(Mutex::new(None)),
        tip_age: Arc::new(AtomicU64::new(0)),
        skip: Arc::new(AtomicU64::new(0)),
        lose: Arc::new(AtomicU64::new(0)),
        posts: Arc::new(Mutex::new(vec![])),
        post_for: Arc::new(Mutex::new(Default::default())),
        blocks_asked: Arc::new(AtomicU64::new(0)),
        tx_for: Arc::new(Mutex::new(Default::default())),
        asked_ids: Arc::new(Mutex::new(vec![])),
        drips: Arc::new(Mutex::new(Default::default())),
        blocks: Arc::new(Mutex::new(Default::default())),
        history: Arc::new(Mutex::new(None)),
        meanwhile: Arc::new(Mutex::new(None)),
    };
    let (height, nonce, balance, tx, post, asked) = (
        f.height.clone(),
        f.nonce.clone(),
        f.balance.clone(),
        f.tx.clone(),
        f.post.clone(),
        f.asked.clone(),
    );
    let post_for = f.post_for.clone();
    let drips = f.drips.clone();
    let (blocks, history) = (f.blocks.clone(), f.history.clone());
    let meanwhile = f.meanwhile.clone();
    let tip_age = f.tip_age.clone();
    let tip_text = f.tip_text.clone();
    let (tx_for, asked_ids) = (f.tx_for.clone(), f.asked_ids.clone());
    let (tip_id, skip, lose, posts, blocks_asked) = (
        f.tip_id.clone(),
        f.skip.clone(),
        f.lose.clone(),
        f.posts.clone(),
        f.blocks_asked.clone(),
    );
    let chain = goose_rules::codec::to_hex(&p.chain_id());
    let params = p.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let post_for = post_for.clone();
            let drips = drips.clone();
            let (blocks, history) = (blocks.clone(), history.clone());
            let meanwhile = meanwhile.clone();
            let tip_age = tip_age.clone();
            let tip_text = tip_text.clone();
            let params = params.clone();
            let (tx_for, asked_ids) = (tx_for.clone(), asked_ids.clone());
            let (tip_id, skip, lose, posts, blocks_asked) = (
                tip_id.clone(),
                skip.clone(),
                lose.clone(),
                posts.clone(),
                blocks_asked.clone(),
            );
            let (height, nonce, balance, tx, post, asked, chain) = (
                height.clone(),
                nonce.clone(),
                balance.clone(),
                tx.clone(),
                post.clone(),
                asked.clone(),
                chain.clone(),
            );
            std::thread::spawn(move || {
                let Some((m, t, body)) = read_request(&s) else { return };
                let tip = height.load(Ordering::SeqCst);
                if t.starts_with("/api/status") {
                    let id = tip_text.lock().unwrap().clone().unwrap_or_else(|| format!("{:064x}", tip_id.load(Ordering::SeqCst)));
                    answer(
                        s,
                        200,
                        &json!({"ok": true, "chain_id": chain, "height": tip.to_string(),
                                "time": (now() - tip_age.load(Ordering::SeqCst)).to_string(),
                                "tip": id}),
                    );
                } else if t.starts_with("/api/account") {
                    let mut a = json!({"ok": true, "balance": balance.load(Ordering::SeqCst).to_string(), "nonce": nonce.load(Ordering::SeqCst).to_string()});
                    a.as_object_mut().unwrap().extend(drips.lock().unwrap().clone());
                    let run = meanwhile.lock().unwrap().take();
                    if let Some(run) = run {
                        run();
                    }
                    answer(s, 200, &a);
                } else if t.starts_with("/api/quote") {
                    answer(s, 200, &json!({"ok": true, "enough": true}));
                } else if t.starts_with("/api/tx") && m == "POST" {
                    let tx = serde_json::from_slice::<Value>(&body)
                        .ok()
                        .and_then(|b| b["tx"].as_str().map(String::from))
                        .unwrap_or_default();
                    posts.lock().unwrap().push(tx.clone());
                    let own = post_for.lock().unwrap().get(&tx).cloned();
                    answer(s, 200, &own.unwrap_or_else(|| post.lock().unwrap().clone()));
                } else if t.starts_with("/api/tx?") {
                    asked.fetch_add(1, Ordering::SeqCst);
                    let want = t
                        .split(['?', '&'])
                        .find_map(|kv| kv.strip_prefix("id="))
                        .unwrap_or_default()
                        .to_string();
                    asked_ids.lock().unwrap().push(want.clone());
                    let take = |n: &AtomicU64| {
                        n.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| v.checked_sub(1))
                            .is_ok()
                    };
                    if !take(&skip) && take(&lose) {
                        answer(s, 503, &json!({"ok": false, "error": "busy", "detail": "try again"}));
                        return;
                    }
                    let mut g = tx.lock().unwrap();
                    let mode = tx_for.lock().unwrap().get(&want).copied().unwrap_or(*g);
                    match mode {
                        Tx::Mined(h) => answer(
                            s,
                            200,
                            &json!({"ok": true, "status": "mined", "height": h.to_string(), "confirmations": (tip + 1).saturating_sub(h).to_string()}),
                        ),
                        Tx::Waiting => answer(s, 200, &json!({"ok": true, "status": "waiting"})),
                        Tx::Unknown => answer(s, 200, &json!({"ok": true, "status": "unknown"})),
                        Tx::NoCall => answer(
                            s,
                            404,
                            &json!({"ok": false, "error": "not_found", "detail": "no such call"}),
                        ),
                        Tx::LostOnce => {
                            *g = Tx::Unknown;
                            answer(s, 503, &json!({"ok": false, "error": "busy", "detail": "try again"}));
                        }
                    }
                } else if let (true, Some(hs)) = (t.starts_with("/api/history"), &*history.lock().unwrap()) {
                    let before = t.split('&').find_map(|kv| kv.strip_prefix("before=")?.parse().ok()).unwrap_or(u64::MAX);
                    let hs: Vec<String> = hs.iter().filter(|h| **h < before).take(50).map(u64::to_string).collect();
                    answer(s, 200, &json!({"ok": true, "height": tip.to_string(), "heights": hs}));
                } else {
                    // /api/block: nothing there, unless the test put a block (an older pool has none)
                    blocks_asked.fetch_add(1, Ordering::SeqCst);
                    let at = t.split(['?', '&']).find_map(|kv| kv.strip_prefix("height=")?.parse::<u64>().ok());
                    if let Some(b) = at.and_then(|h| blocks.lock().unwrap().get(&h).cloned()) {
                        let head = goose_rules::codec::from_hex(&b).unwrap();
                        let id = goose_rules::codec::to_hex(&goose_rules::codec::block_id(
                            &params,
                            &head[..goose_rules::codec::HEADER_LEN],
                        ));
                        answer(s, 200, &json!({"ok": true, "block": b, "id": id}));
                        return;
                    }
                    answer(
                        s,
                        404,
                        &json!({"ok": false, "error": "not_found", "detail": "no such block on the chain"}),
                    );
                }
            });
        }
    });
    f
}

fn open(dir: &Path, genesis: i128, url: &str) -> Arc<Backend> {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("settings.json"), json!({"start_mining": false}).to_string()).unwrap();
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.to_path_buf(),
        net: NET.into(),
        test_params: tp(),
        genesis_time: Some(genesis),
        peers: vec![],
        pool_url: Some(url.into()),
        allow_private_peers: true,
    })
    .unwrap();
    b.set_science_port(1);
    b
}

struct Rig {
    tmp: std::path::PathBuf,
    p: Arc<Params>,
    pool: Pool,
    w: Arc<Backend>,
    id: String,
    genesis: i128,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.w.stop_engines();
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

/// A wallet that has made one send (nonce 0, 0.5 GOOSE, on its way) against the stand-in pool.
fn rig(name: &str) -> Rig {
    rig_n(name, true)
}

/// The same, with or without that first send.
fn rig_n(name: &str, first_send: bool) -> Rig {
    rig_at(name, first_send, 5000)
}

fn rig_at(name: &str, first_send: bool, height: u64) -> Rig {
    let tmp = std::env::temp_dir().join(format!("goose-track-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = now() as i128 - 120;
    let p = Arc::new(goose_wallet::params_for(NET, &tp(), Some(genesis)).unwrap());
    let pool = pool(&p);
    pool.height.store(height, Ordering::SeqCst);
    let w = open(&tmp.join("w"), genesis, &pool.url);
    ok(w.call("wallet.create", &json!({"password": null, "passphrase": null})));
    w.tick(); // the balance it measures changes from
    let mut id = String::new();
    if first_send {
        let to = Keys::from_secret(&[1u8; 32]).address();
        let s = ok(w.call("wallet.send", &json!({"to": to, "amount": "0.5"})));
        id = s["id"].as_str().unwrap().to_string();
    }
    w.take_events();
    Rig {
        tmp,
        p,
        pool,
        w,
        id,
        genesis,
    }
}

impl Rig {
    fn status(&self) -> String {
        let a = self.w.call("wallet.activity", &json!({}));
        a["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == self.id.as_str())
            .map(|x| x["status"].as_str().unwrap().to_string())
            .unwrap_or_default()
    }

    /// The send's signed bytes as the activity file keeps them.
    fn raw_kept(&self) -> bool {
        let v: Value = serde_json::from_slice(&std::fs::read(self.tmp.join("w/activity.json")).unwrap()).unwrap();
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["id"] == self.id.as_str() && x["raw"].is_string())
    }

    /// The status of every send, oldest first.
    fn statuses(&self) -> Vec<String> {
        let a = self.w.call("wallet.activity", &json!({}));
        a["items"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .filter(|x| x["kind"] == "sent")
            .map(|x| x["status"].as_str().unwrap().to_string())
            .collect()
    }

    /// The first send's signed bytes (hex) as the activity file keeps them.
    fn raw_text(&self) -> String {
        let v: Value = serde_json::from_slice(&std::fs::read(self.tmp.join("w/activity.json")).unwrap()).unwrap();
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == self.id.as_str())
            .and_then(|x| x["raw"].as_str().map(String::from))
            .unwrap()
    }

    /// The signed bytes (hex) of the send with this number.
    fn raw_of(&self, nonce: u64) -> String {
        let v: Value = serde_json::from_slice(&std::fs::read(self.tmp.join("w/activity.json")).unwrap()).unwrap();
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["nonce"].as_str() == Some(nonce.to_string().as_str()))
            .and_then(|x| x["raw"].as_str().map(String::from))
            .unwrap()
    }

    /// The reorganisation that takes the first send's block away: its number is free again and the balance is back.
    fn unlands(&self) {
        self.pool.nonce.store(0, Ordering::SeqCst);
        self.pool
            .balance
            .fetch_add(self.p.coin / 2 + self.p.min_fee, Ordering::SeqCst);
        *self.pool.tx.lock().unwrap() = Tx::Unknown;
    }

    fn events(&self) -> Vec<String> {
        self.w.take_events().into_iter().map(|(n, _)| n).collect()
    }

    fn received_lines(&self) -> usize {
        let a = self.w.call("wallet.activity", &json!({}));
        a["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["kind"] == "received")
            .count()
    }

    /// The send lands: the account's number moves on and the balance pays for it.
    fn lands(&self, at: u64) {
        self.pool.nonce.store(1, Ordering::SeqCst);
        self.pool
            .balance
            .fetch_sub(self.p.coin / 2 + self.p.min_fee, Ordering::SeqCst);
        *self.pool.tx.lock().unwrap() = Tx::Mined(at);
    }

    fn block(&self) {
        self.pool.height.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn a_send_far_back_is_found_by_its_id() {
    let r = rig_at("far", true, 2);
    // 4,997 blocks back: a block-by-block look-back never gets there
    r.lands(3);
    r.pool.height.store(5000, Ordering::SeqCst);
    r.w.tick();
    assert_eq!(r.status(), "in block 3");
    let ev = r.events();
    assert!(
        ev.contains(&"landed".to_string()) && !ev.contains(&"refused".to_string()),
        "{ev:?}"
    );
    assert_eq!(r.received_lines(), 0, "the balance change is the send's own");
}

#[test]
fn not_found_never_means_refused() {
    for (name, tx) in [
        ("unknown", Tx::Unknown),
        ("waiting", Tx::Waiting),
        ("older", Tx::NoCall),
    ] {
        let r = rig(name);
        r.pool.nonce.store(1, Ordering::SeqCst); // the account's number moved on, and the node cannot say where the send is
        *r.pool.tx.lock().unwrap() = tx;
        for _ in 0..3 {
            r.block();
            r.w.tick();
            r.w.offer_sends_again_now();
        }
        r.w.tick();
        assert_eq!(r.status(), "on its way", "{name}");
        assert!(!r.events().contains(&"refused".to_string()), "{name}");
        assert!(
            r.raw_kept(),
            "{name}: the signed send is kept so that it is offered again"
        );
    }
}

#[test]
fn only_the_nodes_own_word_refuses_a_send() {
    // the node has the lookup and finds the send nowhere, and when offered again says the number is used
    let r = rig("positive");
    r.pool.nonce.store(1, Ordering::SeqCst);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "on its way", "not found alone is not enough");
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.status(), "refused (nonce_used_elsewhere)");
    assert!(r.events().contains(&"refused".to_string()));

    // an older pool says the same to the offer but cannot say where the send is: never refused
    let r = rig("positive-older");
    r.pool.nonce.store(1, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::NoCall;
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    for _ in 0..3 {
        r.block();
        r.w.offer_sends_again_now();
        r.w.tick();
    }
    assert_eq!(r.status(), "on its way");
}

#[test]
fn a_block_that_leaves_the_best_chain_puts_the_send_back_and_it_is_offered_again() {
    let r = rig("reorg");
    r.lands(5000);
    r.w.tick();
    assert_eq!(r.status(), "in block 5000");
    assert!(r.raw_kept(), "kept while the block is shallow");
    // a reorganisation: the block is gone, the number is free again, the balance is back
    r.pool.nonce.store(0, Ordering::SeqCst);
    r.pool.balance.fetch_add(r.p.coin / 2 + r.p.min_fee, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::Unknown;
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "on its way");
    assert!(r.raw_kept());
    assert_eq!(r.received_lines(), 0, "the balance coming back is not a receipt");
    // it is taken back in a new block
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(r.p.coin / 2 + r.p.min_fee, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::Mined(5002);
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "in block 5002");
    assert_eq!(r.received_lines(), 0);
    // deep enough (the most a node reorganises): the signed bytes are let go, and it is looked for no more
    r.pool.height.store(5002 + DEEP, Ordering::SeqCst);
    r.w.tick();
    assert_eq!(r.status(), "in block 5002");
    assert!(!r.raw_kept(), "no longer needed");
    let asked = r.pool.asked.load(Ordering::SeqCst);
    r.block();
    r.w.tick();
    assert_eq!(
        r.pool.asked.load(Ordering::SeqCst),
        asked,
        "a settled send is not asked about"
    );
}

#[test]
fn one_lost_request_writes_no_received_line() {
    let r = rig("lost");
    // the number is used and the balance paid; the look for the send is lost once
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(r.p.coin / 2 + r.p.min_fee, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::LostOnce;
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "on its way");
    // the next tick finds it
    *r.pool.tx.lock().unwrap() = Tx::Mined(5001);
    r.w.tick();
    assert_eq!(r.status(), "in block 5001");
    assert_eq!(r.received_lines(), 0, "nothing came in");
}

#[test]
fn a_height_at_the_top_of_the_range_is_not_believed_and_does_not_panic() {
    let r = rig("height");
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.height.store(u64::MAX, Ordering::SeqCst);
    // a panic in the tick is caught, so it shows only as what does not happen after it: the balance event
    r.pool.balance.fetch_add(1, Ordering::SeqCst);
    r.w.tick();
    r.w.tick();
    assert_eq!(
        r.status(),
        "on its way",
        "nothing is decided by a height that is not believable"
    );
    let ev = r.events();
    assert!(!ev.contains(&"block".to_string()), "the height is not shown: {ev:?}");
    assert!(ev.contains(&"balance".to_string()), "the tick ran to its end: {ev:?}");
}

#[test]
fn a_node_that_is_behind_neither_undoes_nor_refuses_a_send_that_landed() {
    // the person turned on "Run my own node" just after the send landed, or the pool resynced: the node
    // has a low tip, the account's old number, and does not know the send
    let r = rig("behind");
    r.lands(5000);
    r.w.tick();
    assert_eq!(r.status(), "in block 5000");
    r.unlands();
    r.pool.height.store(4000, Ordering::SeqCst);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    for _ in 0..3 {
        r.w.offer_sends_again_now();
        r.w.tick();
        r.block();
    }
    assert_eq!(r.status(), "in block 5000");
    assert!(r.raw_kept(), "its signed bytes are still kept");
    assert!(!r.events().contains(&"refused".to_string()));
    assert_eq!(r.received_lines(), 0);
    // the node catches up and has the send again
    r.lands(5000);
    r.pool.height.store(5003, Ordering::SeqCst);
    r.w.tick();
    assert_eq!(r.status(), "in block 5000");
    assert_eq!(r.received_lines(), 0);
}

#[test]
fn a_number_error_is_no_refusal_for_a_number_the_account_has_not_reached() {
    let r = rig("ahead");
    let to = Keys::from_secret(&[1u8; 32]).address();
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.5"}))); // number 1, with number 0 still waiting
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    for _ in 0..3 {
        r.block();
        r.w.offer_sends_again_now();
        r.w.tick();
    }
    assert_eq!(r.statuses(), ["on its way", "on its way"]);
    assert!(!r.events().contains(&"refused".to_string()));
}

#[test]
fn a_look_that_is_only_partly_answered_changes_nothing_and_writes_no_received_line() {
    let r = rig("partial");
    let to = Keys::from_secret(&[1u8; 32]).address();
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.5"})));
    r.lands(5000); // the first send is in a block
    r.w.tick();
    assert_eq!(r.statuses()[0], "in block 5000");
    // its block is replaced; the look for the two sends gets the first answer and loses the second
    r.unlands();
    r.pool.skip.store(1, Ordering::SeqCst);
    r.pool.lose.store(1, Ordering::SeqCst);
    r.block();
    r.w.tick();
    assert_eq!(
        r.statuses()[0],
        "in block 5000",
        "a look that did not finish changes nothing"
    );
    assert_eq!(r.received_lines(), 0);
    r.w.tick();
    assert_eq!(r.statuses(), ["on its way", "on its way"]);
    assert_eq!(
        r.received_lines(),
        0,
        "the balance coming back is the send's, not a receipt"
    );
}

#[test]
fn a_block_of_another_chain_at_the_same_height_is_looked_at_again() {
    let r = rig("same-height");
    r.lands(5000);
    r.w.tick();
    assert_eq!(r.status(), "in block 5000");
    // the tip is replaced by another block of the same height that does not hold the send
    r.unlands();
    r.pool.tip_id.fetch_add(1, Ordering::SeqCst);
    r.w.tick();
    assert_eq!(r.status(), "on its way");
    assert_eq!(
        r.received_lines(),
        0,
        "the balance coming back is the send's, not a receipt"
    );
}

#[test]
fn a_send_that_is_offered_again_is_offered_byte_for_byte() {
    let r = rig("again");
    let raw = r.raw_text();
    assert_eq!(r.pool.posts.lock().unwrap().last(), Some(&raw), "as first sent");
    r.w.offer_sends_again_now();
    r.w.tick();
    let posts = r.pool.posts.lock().unwrap().clone();
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[1], raw);
    // and again after a block that held it left the chain
    r.lands(5000);
    r.w.tick();
    r.unlands();
    r.block();
    r.w.tick();
    r.w.offer_sends_again_now();
    r.w.tick();
    let posts = r.pool.posts.lock().unwrap().clone();
    assert_eq!(posts.len(), 3);
    assert_eq!(posts[2], raw);
}

#[test]
fn an_older_pool_is_looked_through_only_a_few_times_for_a_send() {
    let r = rig("scan-cap");
    r.pool.nonce.store(1, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::NoCall;
    let mut asked = vec![];
    for _ in 0..8 {
        r.block();
        r.w.tick();
        asked.push(r.pool.blocks_asked.load(Ordering::SeqCst));
    }
    assert!(asked[0] > 0);
    assert_eq!(
        asked[2], asked[7],
        "no more block requests after the third look: {asked:?}"
    );
    assert_eq!(r.status(), "on its way");
    assert!(r.raw_kept());
}

#[test]
fn a_send_an_earlier_version_called_refused_is_corrected_when_it_is_in_a_block() {
    let r = rig("repair");
    r.pool.nonce.store(1, Ordering::SeqCst);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    r.block();
    r.w.tick();
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.status(), "refused (nonce_used_elsewhere)");
    // the wallet starts again; the node now says where the send is
    r.w.stop_engines();
    // Earlier versions did not record the height at which the send was offered.
    edit_activity(&r, |items| {
        let send = items.iter_mut().find(|x| x["id"] == r.id).unwrap();
        send.as_object_mut().unwrap().remove("offer_tip");
    });
    *r.pool.tx.lock().unwrap() = Tx::Mined(3);
    let w = open(&r.tmp.join("w"), r.genesis, &r.pool.url);
    ok(w.call("wallet.unlock", &json!({"password": null})));
    w.tick();
    let a = w.call("wallet.activity", &json!({}));
    let item = a["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == r.id.as_str())
        .unwrap()
        .clone();
    assert_eq!(item["status"], "in block 3");
    w.stop_engines();
}

#[test]
fn a_send_whose_number_another_copy_of_the_wallet_took_is_freed_and_then_refused() {
    let r = rig("other-copy");
    r.lands(5000);
    r.w.tick();
    assert_eq!(r.status(), "in block 5000");
    // the block is replaced by one that holds another send with the same number (from another copy of the
    // wallet): the node has reached the height, the number is used, our send is nowhere
    r.pool.tip_id.fetch_add(1, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::Unknown;
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "on its way");
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.status(), "refused (nonce_used_elsewhere)");
    assert_eq!(r.received_lines(), 0);
    // the refusal is asked about at each block for a while (one request), and a real receipt is still written
    let asked = r.pool.asked.load(Ordering::SeqCst);
    r.pool.balance.fetch_add(7, Ordering::SeqCst);
    r.block();
    r.w.tick();
    assert!(r.pool.asked.load(Ordering::SeqCst) <= asked + 1);
    assert_eq!(r.received_lines(), 1, "a real receipt is written");
}

#[test]
fn many_sends_in_blocks_cost_few_requests_for_each_block() {
    let r = rig("busy");
    let to = Keys::from_secret(&[1u8; 32]).address();
    for _ in 1..12 {
        ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.01"})));
    }
    r.pool.nonce.store(12, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::Mined(5000);
    r.w.tick();
    assert!(r.statuses().iter().all(|s| s == "in block 5000"));
    let before = r.pool.asked.load(Ordering::SeqCst);
    for _ in 0..8 {
        r.block();
        // the wallet ticks every few seconds and a block comes about every 30: most ticks see no new block
        for _ in 0..3 {
            r.w.tick();
        }
    }
    let calls = r.pool.asked.load(Ordering::SeqCst) - before;
    // asked again at 2, 4 and 8 blocks down, not at every block
    assert!(calls <= 12 * 3, "{calls} requests in 8 blocks for 12 sends");
    assert!(r.statuses().iter().all(|s| s == "in block 5000"));
}

#[test]
fn an_older_pool_is_not_looked_through_for_a_send_whose_number_is_still_free() {
    let r = rig("scan-free");
    *r.pool.tx.lock().unwrap() = Tx::NoCall;
    for _ in 0..6 {
        r.block();
        r.w.tick();
    }
    assert_eq!(r.pool.blocks_asked.load(Ordering::SeqCst), 0, "it cannot have landed");
    r.pool.nonce.store(1, Ordering::SeqCst);
    for _ in 0..6 {
        r.block();
        r.w.tick();
    }
    assert!(r.pool.blocks_asked.load(Ordering::SeqCst) > 0, "it can have, now");
}

#[test]
fn a_gap_that_nothing_of_the_wallet_fills_refuses_the_sends_behind_it() {
    let r = rig("gap");
    let to = Keys::from_secret(&[1u8; 32]).address();
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.01"}))); // number 1, behind number 0
                                                                       // the node refuses number 0 for another reason, and says "number" to number 1
    r.pool.post_for.lock().unwrap().insert(
        r.raw_of(0),
        json!({"ok": false, "status": "rejected", "code": "E_TX_AMOUNT"}),
    );
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    r.block();
    r.w.tick();
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(
        r.statuses(),
        ["refused (E_TX_AMOUNT)", "on its way"],
        "number 0 is still open for number 1's offer"
    );
    r.block();
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (E_TX_AMOUNT)", "refused (E_TX_NONCE)"]);
    // a new send takes number 0 again: the old number 1 could land behind it, so the person is asked first
    *r.pool.post.lock().unwrap() = json!({"ok": true, "status": "known"});
    let e = r.w.call("wallet.send", &json!({"to": to, "amount": "0.01"}));
    assert!(e.to_string().contains("may still arrive"), "{e}");
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.01", "again_ok": true})));
}

#[test]
fn a_send_refused_for_lack_of_funds_that_lands_later_is_followed_and_counted_once() {
    let r = rig("funds-lands");
    r.pool.post_for.lock().unwrap().insert(
        r.raw_of(0),
        json!({"ok": false, "status": "rejected", "code": "E_TX_FUNDS"}),
    );
    r.block();
    r.w.tick();
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (E_TX_FUNDS)"]);
    // it lands after all: the number moves past it and the balance pays its cost
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(r.p.coin / 2 + r.p.min_fee, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::Mined(5003);
    r.block();
    r.w.tick();
    r.block();
    r.w.tick();
    assert_eq!(r.statuses(), ["in block 5003"]);
    assert_eq!(r.received_lines(), 0, "its cost is no receipt");
    r.block();
    r.w.tick();
    assert_eq!(r.statuses(), ["in block 5003"]);
    assert_eq!(r.received_lines(), 0);
}

#[test]
fn a_send_found_late_by_an_exact_node_does_not_write_a_receipt() {
    let r = rig("late");
    // an older pool: the number passes the send and nothing finds it
    *r.pool.tx.lock().unwrap() = Tx::NoCall;
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(r.p.coin / 2 + r.p.min_fee, Ordering::SeqCst);
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "on its way");
    // the pool is replaced by one that knows where the send is
    *r.pool.tx.lock().unwrap() = Tx::Mined(5000);
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "in block 5000");
    assert_eq!(r.received_lines(), 0, "its cost was already in the balance");
}

#[test]
fn a_send_taken_as_paid_whose_block_is_replaced_does_not_write_a_receipt() {
    let r = rig("absorbed-reorg");
    // an older pool: the number passes the send and nothing finds it; its cost is in the balance
    *r.pool.tx.lock().unwrap() = Tx::NoCall;
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(r.p.coin / 2 + r.p.min_fee, Ordering::SeqCst);
    r.block();
    r.w.tick();
    // the block is replaced: the number is free again and the balance is back
    r.unlands();
    *r.pool.tx.lock().unwrap() = Tx::NoCall;
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "on its way");
    assert_eq!(r.received_lines(), 0, "the balance coming back is the send's");
    // it lands again, now by a node that says where it is
    r.lands(5003);
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "in block 5003");
    assert_eq!(r.received_lines(), 0);
}

#[test]
fn a_send_refused_over_its_number_that_lands_later_is_corrected() {
    let r = rig("refused-lands");
    r.pool.nonce.store(1, Ordering::SeqCst);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    r.block();
    r.w.tick();
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.status(), "refused (nonce_used_elsewhere)");
    // some blocks pass; the node does not have it
    for _ in 0..5 {
        r.block();
        r.w.tick();
    }
    assert_eq!(r.status(), "refused (nonce_used_elsewhere)");
    // then it lands after all (a block that held it comes back)
    *r.pool.tx.lock().unwrap() = Tx::Mined(5004);
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "in block 5004");
    // far on, a refusal is not asked about any more
    let r = rig("refused-late");
    r.pool.nonce.store(1, Ordering::SeqCst);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    r.block();
    r.w.tick();
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.status(), "refused (nonce_used_elsewhere)");
    r.block();
    r.w.tick(); // the refusal is first seen as such here
    r.pool.height.fetch_add(500, Ordering::SeqCst);
    r.w.tick();
    let asked = r.pool.asked.load(Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::Mined(5004);
    r.block();
    r.w.tick();
    assert_eq!(r.pool.asked.load(Ordering::SeqCst), asked, "no more looks for it");
    assert_eq!(r.status(), "refused (nonce_used_elsewhere)");
}

#[test]
fn a_deep_send_that_the_node_does_not_have_stays_in_its_block() {
    for answer in [Tx::Unknown, Tx::Waiting] {
        let r = rig("deep-unknown");
        r.lands(5000);
        r.w.tick();
        assert_eq!(r.status(), "in block 5000");
        assert!(r.raw_kept());
        // the chain is far on, and the node asked about the send has no word of it
        r.pool.height.fetch_add(DEEP + 5, Ordering::SeqCst);
        *r.pool.tx.lock().unwrap() = answer;
        *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
        let posted = r.pool.posts.lock().unwrap().len();
        for _ in 0..3 {
            r.w.tick();
            r.w.offer_sends_again_now();
            r.w.tick();
            r.block();
        }
        assert_eq!(r.status(), "in block 5000", "{answer:?}");
        assert!(!r.raw_kept(), "only its bytes are let go");
        assert_eq!(r.pool.posts.lock().unwrap().len(), posted, "it is not offered again");
        assert!(!r.events().contains(&"refused".to_string()));
        assert_eq!(r.received_lines(), 0);
    }
}

#[test]
fn a_send_whose_block_was_replaced_while_the_wallet_was_closed_for_long_is_offered_again() {
    for answer in [Tx::Unknown, Tx::Waiting] {
        let mut r = rig("deep-replaced");
        r.lands(5000);
        r.w.tick();
        assert_eq!(r.status(), "in block 5000");
        let raw = r.raw_text();
        // while the wallet is closed the block is replaced and the chain goes far on: the number is free again
        r.w.stop_engines();
        r.unlands();
        *r.pool.tx.lock().unwrap() = answer;
        r.pool.height.fetch_add(DEEP + 50, Ordering::SeqCst);
        r.pool.posts.lock().unwrap().clear();
        reopen(&mut r);
        r.w.tick();
        assert_eq!(r.status(), "on its way", "{answer:?}");
        r.w.offer_sends_again_now();
        r.w.tick();
        let posts = r.pool.posts.lock().unwrap().clone();
        assert!(!posts.is_empty() && posts.iter().all(|t| *t == raw), "the same signed bytes");
        // it lands in a new block
        let at = r.pool.height.load(Ordering::SeqCst);
        r.lands(at);
        r.block();
        r.w.tick();
        assert_eq!(r.status(), format!("in block {at}"));
    }
}

/// The wallet with a second send (number 1) that the node refuses over a gap: number 0 is refused for another
/// reason, so nothing of the wallet fills the gap.
fn gap_rig(name: &str) -> Rig {
    let r = rig(name);
    let to = Keys::from_secret(&[1u8; 32]).address();
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.01"})));
    r.pool.post_for.lock().unwrap().insert(
        r.raw_of(0),
        json!({"ok": false, "status": "rejected", "code": "E_TX_AMOUNT"}),
    );
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    r.block();
    r.w.tick();
    r.w.offer_sends_again_now();
    r.w.tick();
    r.block();
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (E_TX_AMOUNT)", "refused (E_TX_NONCE)"]);
    r
}

#[test]
fn a_send_refused_over_a_gap_that_lands_costs_what_it_cost_and_no_more() {
    let r = gap_rig("gap-lands");
    let cost = r.p.coin / 100 + r.p.min_fee;
    // it lands after all (the number moves past it, the balance pays) in a block that also brings 3 GOOSE
    let received = 3 * r.p.coin;
    r.pool.nonce.store(2, Ordering::SeqCst);
    r.pool.balance.fetch_sub(cost, Ordering::SeqCst);
    r.pool.balance.fetch_add(received, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::Mined(5003);
    r.block();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (E_TX_AMOUNT)", "in block 5003"]);
    let a = r.w.call("wallet.activity", &json!({}));
    let lines: Vec<&Value> = a["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "received")
        .collect();
    assert_eq!(lines.len(), 1, "one line for what came in");
    assert_eq!(
        lines[0]["amount_goose"],
        goose_wallet::send::show_amount(received, r.p.coin),
        "and it is what came in, less nothing"
    );
}

#[test]
fn a_send_refused_over_a_gap_that_lands_alone_writes_no_received_line() {
    let r = gap_rig("gap-lands-alone");
    let cost = r.p.coin / 100 + r.p.min_fee;
    r.pool.nonce.store(2, Ordering::SeqCst);
    r.pool.balance.fetch_sub(cost, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::Mined(5003);
    r.block();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (E_TX_AMOUNT)", "in block 5003"]);
    assert_eq!(r.received_lines(), 0);
    // and the number moving past a refused send that no look has found yet is no receipt either
    let r = gap_rig("gap-passed");
    r.pool.nonce.store(2, Ordering::SeqCst);
    r.pool.balance.fetch_sub(cost, Ordering::SeqCst);
    r.block();
    r.w.tick();
    *r.pool.tx.lock().unwrap() = Tx::Mined(5003);
    r.block();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (E_TX_AMOUNT)", "in block 5003"]);
    assert_eq!(r.received_lines(), 0);
}

/// A wallet whose first send (number 0) was refused over its number, and whose second send (number 1) is in
/// a block, the highest it has seen for itself; returns the first send's id. The node answers "unknown" for
/// the first.
fn refused_behind_a_send_in_a_block(name: &str) -> (Rig, String) {
    let r = rig(name);
    let to = Keys::from_secret(&[1u8; 32]).address();
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.01"})));
    let id0 = r.id.clone();
    r.pool.tx_for.lock().unwrap().insert(id0.clone(), Tx::Unknown);
    // number 1 lands (number 0 went to another copy of the wallet)
    r.lands(5000);
    r.pool.nonce.store(2, Ordering::SeqCst);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    r.block();
    r.w.tick();
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (nonce_used_elsewhere)", "in block 5000"]);
    (r, id0)
}

fn asks_for(r: &Rig, id: &str) -> usize {
    r.pool.asked_ids.lock().unwrap().iter().filter(|a| *a == id).count()
}

#[test]
fn a_node_that_is_still_syncing_does_not_use_up_the_time_a_refused_send_is_asked_about() {
    let (r, id1) = refused_behind_a_send_in_a_block("syncing");
    let real = r.pool.height.load(Ordering::SeqCst);
    // the wallet now talks to a node that is syncing: its tip is far below the block it has seen
    r.pool.height.store(real - 300, Ordering::SeqCst);
    let asked = asks_for(&r, &id1);
    for _ in 0..(RECHECK_BLOCKS_FOR_TEST + 20) {
        r.block();
        r.w.tick();
    }
    assert_eq!(asks_for(&r, &id1), asked, "nothing is asked of a node that is behind");
    // it catches up; the node does not have the send, for the whole window
    r.pool.height.store(real, Ordering::SeqCst);
    for _ in 0..(RECHECK_BLOCKS_FOR_TEST + 20) {
        r.block();
        r.w.tick();
    }
    assert!(asks_for(&r, &id1) > asked, "asked once it has caught up");
    assert_eq!(r.statuses()[0], "refused (nonce_used_elsewhere)");
    // the window is over: a later find is not looked for
    let asked = asks_for(&r, &id1);
    r.pool.tx_for.lock().unwrap().insert(id1.clone(), Tx::Mined(real + 5));
    r.block();
    r.w.tick();
    assert_eq!(asks_for(&r, &id1), asked);
    assert_eq!(r.statuses()[0], "refused (nonce_used_elsewhere)");
}

#[test]
fn a_refused_send_is_corrected_when_the_node_that_was_syncing_has_caught_up() {
    let (r, id1) = refused_behind_a_send_in_a_block("syncing-found");
    let real = r.pool.height.load(Ordering::SeqCst);
    r.pool.height.store(real - 300, Ordering::SeqCst);
    for _ in 0..(RECHECK_BLOCKS_FOR_TEST + 20) {
        r.block();
        r.w.tick();
    }
    r.pool.height.store(real + 1, Ordering::SeqCst);
    r.pool.tx_for.lock().unwrap().insert(id1, Tx::Mined(real));
    r.w.tick();
    assert_eq!(r.statuses()[0], format!("in block {real}"));
}

/// `tracker::RECHECK_BLOCKS` (not public): the test only needs a window it can run past.
const RECHECK_BLOCKS_FOR_TEST: u64 = 120;

#[test]
fn a_send_refused_over_its_number_counts_its_cost_when_the_number_was_free_again_before_it_landed() {
    let r = rig("refused-free-again");
    let cost = r.p.coin / 2 + r.p.min_fee;
    // another send took number 0 (the balance paid for it, as the account's number moving shows), and
    // nothing finds ours: it is taken as paid, then refused over its number
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(cost, Ordering::SeqCst);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    r.block();
    r.w.tick();
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.status(), "refused (nonce_used_elsewhere)");
    // the block that held the other send is replaced: the number is free again
    r.pool.nonce.store(0, Ordering::SeqCst);
    r.block();
    r.w.tick();
    assert_eq!(r.received_lines(), 0);
    // our send lands after all, in a block that also brings 3 GOOSE
    let received = 3 * r.p.coin;
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(cost, Ordering::SeqCst);
    r.pool.balance.fetch_add(received, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::Mined(5003);
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "in block 5003");
    let a = r.w.call("wallet.activity", &json!({}));
    let lines: Vec<&Value> = a["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "received")
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines[0]["amount_goose"],
        goose_wallet::send::show_amount(received, r.p.coin),
        "what came in, whole"
    );
}

/// The activity file, to set up what an earlier run (or an earlier chain) left in it.
fn edit_activity(r: &Rig, f: impl FnOnce(&mut Vec<Value>)) {
    let path = r.tmp.join("w/activity.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    f(v["items"].as_array_mut().unwrap());
    std::fs::write(&path, v.to_string()).unwrap();
}

/// The wallet starts again on the same folder.
fn reopen(r: &mut Rig) {
    r.w.stop_engines();
    r.w = open(&r.tmp.join("w"), r.genesis, &r.pool.url);
    ok(r.w.call("wallet.unlock", &json!({"password": null})));
}

#[test]
fn a_stored_send_whose_id_is_not_an_id_does_not_stop_the_others_from_being_looked_for() {
    let mut r = rig("bad-id");
    r.w.stop_engines();
    edit_activity(&r, |items| {
        let mut bad = items.iter().find(|x| x["kind"] == "sent").unwrap().clone();
        bad["id"] = json!("not an id");
        bad["nonce"] = Value::Null;
        bad["raw"] = Value::Null;
        items.insert(0, bad);
    });
    reopen(&mut r);
    r.lands(5000);
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "in block 5000");
}

#[test]
fn a_send_in_a_block_of_a_chain_from_before_this_one_does_not_hold_the_wallet_behind() {
    // the test network started again: the activity still has a send in block 9000 of the old chain, made
    // before this chain began, and this chain's tip is far below it
    let mut r = rig("old-chain");
    r.w.stop_engines();
    let old = (r.genesis as u64 - 1000).to_string();
    edit_activity(&r, |items| {
        let x = items.iter_mut().find(|x| x["kind"] == "sent").unwrap();
        x["status"] = json!("in block 9000");
        x["height"] = json!("9000");
        x["time"] = json!(old);
    });
    reopen(&mut r);
    r.w.tick();
    // money comes in: a wallet held "behind" by the old block would write no line for it
    r.pool.balance.fetch_add(7 * r.p.coin, Ordering::SeqCst);
    r.block();
    r.w.tick();
    assert_eq!(r.received_lines(), 1);
    assert_eq!(r.status(), "in block 9000", "the line stays as it was");
    assert!(!r.raw_kept(), "its signed bytes are let go");
    let asked = r.pool.asked.load(Ordering::SeqCst);
    r.block();
    r.w.tick();
    assert_eq!(
        r.pool.asked.load(Ordering::SeqCst),
        asked,
        "and it is no longer asked about"
    );
}

#[test]
fn what_the_drips_pay_is_labelled_pool_and_vault() {
    let r = rig("drips");
    // a tranche of VAULT_DRIP_BLOCKS base units drips 1 a block
    let gross = r.p.vault_drip_blocks.to_string();
    let set = |left: u64| {
        let v = json!({"vesting": [{"orig": "1000", "left": left.to_string()}],
                       "held": [{"gross": gross, "release": "5002"}]});
        *r.pool.drips.lock().unwrap() = v.as_object().unwrap().clone();
    };
    set(1000);
    r.block(); // 5001
    r.w.tick(); // the vault tranche is still waiting
    // block 5002: the pool drips 7, the vault its first part (1 of VAULT_DRIP_BLOCKS), and 5 come from elsewhere
    set(993);
    r.pool.balance.fetch_add(7 + 1 + 5, Ordering::SeqCst);
    r.block();
    r.w.tick();
    let a = r.w.call("wallet.activity", &json!({}));
    let lines: Vec<(&str, &str)> = a["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] != "sent")
        .map(|x| (x["kind"].as_str().unwrap(), x["amount_goose"].as_str().unwrap()))
        .collect();
    assert_eq!(lines, [("received", "0.00000005"), ("vault", "0.00000001"), ("pool", "0.00000007")], "{a}");
}

/// A block holding these sends to `to`, as `(sender's secret byte, amount)`. The wallet reads who sent what and
/// checks that the sends are the ones the header names; it does not check the chain's own rules.
fn block_with(p: &Params, height: u64, to: [u8; 32], sends: &[(u8, u64)]) -> String {
    use goose_rules::codec::{Body, Send, Tx, PK_LEN, SIG_LEN};
    let txs = sends
        .iter()
        .map(|&(who, amount)| {
            Tx::Send(Send {
                from: Keys::from_secret(&[who; 32]).addr,
                to,
                amount,
                fee: p.min_fee,
                nonce: 0,
                pk: Some(vec![0; PK_LEN]),
                sig: vec![0; SIG_LEN],
            })
        })
        .collect();
    block_of(p, height, [0; 32], [9; 32], Body::new(vec![], vec![], txs))
}

/// A block at `height` holding this body, its header naming `miner` and that body.
fn block_of(p: &Params, height: u64, prev: [u8; 32], miner: [u8; 32], body: goose_rules::codec::Body) -> String {
    use goose_rules::codec::Header;
    let head = Header {
        version: 1,
        height,
        prev,
        time: now(),
        target: [255; 32],
        miner,
        body_root: goose_rules::codec::body_root(p, &body),
        state_root: [0; 32],
        extranonce: 0,
        nonce: 0,
    };
    let mut b = head.encode().to_vec();
    b.extend_from_slice(&body.encode());
    goose_rules::codec::to_hex(&b)
}

/// The header of one block with the body of another: a block the node's word is not enough for.
fn spliced(p: &Params, header_of: &str, body_of: &str) -> String {
    let n = p.header_len() * 2;
    format!("{}{}", &header_of[..n], &body_of[n..])
}

#[test]
fn each_send_received_is_its_own_line_with_its_sender_and_block() {
    let r = rig("receipts");
    let me = r.w.call("app.info", &json!({}))["address"].as_str().unwrap().to_string();
    let me = goose_wallet::addr::decode(&me).unwrap();
    // two wallets send in block 5001, one more in 5002; the wallet looks once, after both
    r.pool.blocks.lock().unwrap().insert(5001, block_with(&r.p, 5001, me, &[(2, 100), (3, 200)]));
    r.pool.blocks.lock().unwrap().insert(5002, block_with(&r.p, 5002, me, &[(2, 400)]));
    r.pool.balance.fetch_add(700 + 50, Ordering::SeqCst); // and 50 more from elsewhere (mining)
    r.block();
    r.block();
    r.w.tick();
    r.w.tick();
    let a = r.w.call("wallet.activity", &json!({}));
    let got: Vec<&Value> = a["items"].as_array().unwrap().iter().filter(|x| x["kind"] == "received").collect();
    let line = |x: &Value| (x["amount_goose"].as_str().unwrap().to_string(), x["height"].as_u64(), x["other"].is_string());
    assert_eq!(
        got.iter().map(|x| line(x)).collect::<Vec<_>>(),
        [
            ("0.0000005".to_string(), Some(5002), false),
            ("0.000004".to_string(), Some(5002), true),
            ("0.000002".to_string(), Some(5001), true),
            ("0.000001".to_string(), Some(5001), true),
        ],
        "{a}"
    );
    assert_eq!(got[3]["other"], Keys::from_secret(&[2; 32]).address());
    assert!(got[3]["id"].as_str().is_some_and(|i| i.len() == 64));
}

#[test]
fn a_send_whose_block_is_replaced_while_the_blocks_are_read_counts_once() {
    let r = rig_n("receipts-reorg", false);
    let me = r.w.call("app.info", &json!({}))["address"].as_str().unwrap().to_string();
    let me = goose_wallet::addr::decode(&me).unwrap();
    // block 5001 is read, then replaced: the same send is in block 5002 of the new chain
    for h in [5001, 5002] {
        r.pool.blocks.lock().unwrap().insert(h, block_with(&r.p, h, me, &[(2, 100)]));
        r.block();
    }
    r.pool.balance.fetch_add(100 + 50, Ordering::SeqCst); // and 50 more from elsewhere (a goose pool)
    r.w.tick();
    let a = r.w.call("wallet.activity", &json!({}));
    let line = |x: &Value| (x["amount_goose"].as_str().unwrap().to_string(), x["height"].as_u64(), x["other"].is_string());
    let got: Vec<_> = a["items"].as_array().unwrap().iter().map(line).collect();
    assert_eq!(got, [("0.0000005".to_string(), Some(5002), false), ("0.000001".to_string(), Some(5002), true)], "{a}");
}

#[test]
fn a_block_whose_sends_are_not_the_ones_its_header_names_gives_no_sender() {
    let r = rig("receipts-spliced");
    let me = r.w.call("app.info", &json!({}))["address"].as_str().unwrap().to_string();
    let me = goose_wallet::addr::decode(&me).unwrap();
    // the header is block 5001's; the sends in it were made up by whoever answered (sender 3, not sender 2)
    let made_up = block_with(&r.p, 5001, me, &[(3, 100)]);
    let honest = block_with(&r.p, 5001, me, &[(2, 100)]);
    r.pool.blocks.lock().unwrap().insert(5001, spliced(&r.p, &honest, &made_up));
    r.pool.balance.fetch_add(100, Ordering::SeqCst);
    r.block();
    r.w.tick();
    r.w.tick();
    let a = r.w.call("wallet.activity", &json!({}));
    let got: Vec<&Value> = a["items"].as_array().unwrap().iter().filter(|x| x["kind"] == "received").collect();
    assert_eq!(got.len(), 1, "what came in is still shown once: {a}");
    assert!(!got[0]["other"].is_string(), "no sender is named for a block that does not check out: {a}");
}

#[test]
fn income_from_unlinked_blocks_is_received_with_a_sender_for_the_send() {
    use goose_rules::codec::Body;
    let r = rig_n("mined-alone", false);
    let me = r.w.call("app.info", &json!({}))["address"].as_str().unwrap().to_string();
    let me = goose_wallet::addr::decode(&me).unwrap();
    let sent = goose_rules::codec::from_hex(&block_with(&r.p, 5001, me, &[(2, 100)])).unwrap();
    let txs = goose_rules::block::decode_block(&r.p, &sent).unwrap().1.txs;
    let look = |height: u64, body: Body, pays: u64| {
        r.pool.blocks.lock().unwrap().insert(height, block_of(&r.p, height, [0; 32], me, body));
        r.pool.balance.fetch_add(pays, Ordering::SeqCst);
        r.block();
        r.w.tick();
    };
    look(5001, Body::new(vec![], vec![], txs), 100 + 50);
    look(5002, Body::new(vec![(me, 1)], vec![], vec![]), 70); // what a goose pool's block pays
    let a = r.w.call("wallet.activity", &json!({}));
    let line = |x: &Value| {
        let text = |k: &str| x[k].as_str().unwrap().to_string();
        (text("kind"), text("amount_goose"), x["other"].is_string())
    };
    let got: Vec<_> = a["items"].as_array().unwrap().iter().map(line).collect();
    let want = [("received", "0.0000007", false), ("received", "0.0000005", false), ("received", "0.000001", true)];
    assert_eq!(got, want.map(|(k, v, o)| (k.to_string(), v.to_string(), o)), "{a}");
}

#[test]
fn a_pool_block_after_a_replaced_tip_does_not_explain_the_balance_change() {
    use goose_rules::codec::{self, Body};
    let r = rig_at("payout-replaced-tip", false, 101);
    let a = ok(r.w.call("app.info", &json!({})));
    let me = goose_wallet::addr::decode(a["address"].as_str().unwrap()).unwrap();
    let id = |b: &str| {
        let raw = codec::from_hex(b).unwrap();
        codec::block_id(&r.p, &raw[..r.p.header_len()])
    };
    // The balance the wallet starts from already includes the old block's 50.
    let old = block_with(&r.p, 101, me, &[(2, 50)]);
    *r.pool.tip_text.lock().unwrap() = Some(codec::to_hex(&id(&old)));
    r.pool.blocks.lock().unwrap().insert(101, old);
    r.w.tick(); // the account is the same, but the tip is remembered all the same

    let replaced = block_with(&r.p, 101, me, &[(2, 70)]);
    let next = block_of(&r.p, 102, id(&replaced), [9; 32], Body::new(vec![(me, 1)], vec![], vec![]));
    *r.pool.tip_text.lock().unwrap() = Some(codec::to_hex(&id(&next)));
    r.pool.blocks.lock().unwrap().extend([(101, replaced), (102, next)]);
    r.pool.balance.fetch_add(70 + 50 - 50, Ordering::SeqCst);
    r.block();
    r.w.tick();

    let a = ok(r.w.call("wallet.activity", &json!({})));
    let lines = a["items"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "{a}");
    assert_eq!(lines[0]["kind"], "received", "{a}");
    assert_eq!(lines[0]["amount_goose"], "0.0000007", "{a}");
    assert!(lines[0]["other"].is_null(), "{a}");
}

#[test]
fn a_linked_payout_is_listed_after_the_drips_when_they_fit() {
    use goose_rules::block::{miners_part, step_a};
    use goose_rules::codec::{self, Body};
    let r = rig_at("payout-and-drips", false, 101);
    let a = ok(r.w.call("app.info", &json!({})));
    let me = goose_wallet::addr::decode(a["address"].as_str().unwrap()).unwrap();
    let mut other = me;
    other[0] ^= 1; // The split requires two distinct addresses.
    let split = || {
        let mut entries = vec![(me, 1), (other, 3)];
        entries.sort();
        Body::new(entries, vec![], vec![])
    };
    let set_tip = |height, prev, body| {
        let block = block_of(&r.p, height, prev, [9; 32], body);
        let raw = codec::from_hex(&block).unwrap();
        let id = codec::block_id(&r.p, &raw[..r.p.header_len()]);
        r.pool.blocks.lock().unwrap().insert(height, block);
        *r.pool.tip_text.lock().unwrap() = Some(codec::to_hex(&id));
        id
    };
    let gross = r.p.vault_drip_blocks.to_string();
    let set_drips = |left: u64| {
        let v = json!({"vesting": [{"orig": "1000", "left": left.to_string()}],
                       "held": [{"gross": gross, "release": "102"}]});
        *r.pool.drips.lock().unwrap() = v.as_object().unwrap().clone();
    };
    let prev = set_tip(101, [0; 32], Body::new(vec![], vec![], vec![]));
    set_drips(1000);
    r.w.tick();

    let mut state = r.p.genesis_state().unwrap();
    for h in r.p.genesis_height + 1..102 {
        state.mined += step_a(&r.p, &state, h).reward;
    }
    let payout = miners_part(step_a(&r.p, &state, 102).reward, r.p.dev_share) / 4;
    let prev = set_tip(102, prev, split());
    set_drips(993);
    r.pool.balance.fetch_add(7 + 1 + payout, Ordering::SeqCst);
    r.block();
    r.w.tick();
    let a = ok(r.w.call("wallet.activity", &json!({})));
    let before = a["items"].as_array().unwrap();
    let amount = goose_wallet::send::show_amount(payout, r.p.coin);
    assert_eq!(before.len(), 3, "{a}");
    for (kind, amount) in [("pool", "0.00000007"), ("vault", "0.00000001"), ("payout", amount.as_str())] {
        assert!(before.iter().any(|x| x["kind"] == kind && x["amount_goose"] == amount), "{a}");
    }

    // The pool and vault drip another 8 between them, but the balance rises by only 7.
    set_tip(103, prev, split());
    set_drips(986);
    r.pool.balance.fetch_add(7, Ordering::SeqCst);
    r.block();
    r.w.tick();
    let a = ok(r.w.call("wallet.activity", &json!({})));
    let lines = a["items"].as_array().unwrap();
    assert_eq!(lines.len(), 4, "{a}");
    assert_eq!(lines[0]["kind"], "received", "{a}");
    assert_eq!(lines[0]["amount_goose"], "0.00000007", "{a}");
    assert_eq!(&lines[1..], before.as_slice(), "{a}");
}

/// The wallet's first send, as the body of a block would hold it.
fn first_send_body(r: &Rig) -> goose_rules::codec::Body {
    let raw = goose_rules::codec::from_hex(&r.raw_text()).unwrap();
    let tx = goose_rules::offer::decode_tx(&r.p, r.pool.height.load(Ordering::SeqCst), &raw).unwrap();
    goose_rules::codec::Body::new(vec![], vec![], vec![tx])
}

#[test]
fn an_older_pools_block_with_other_sends_than_its_header_names_does_not_show_a_send_as_mined() {
    let r = rig("scan-spliced");
    // an older pool: the number passes the send and nothing finds it by id
    *r.pool.tx.lock().unwrap() = Tx::NoCall;
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(r.p.coin / 2 + r.p.min_fee, Ordering::SeqCst);
    r.block();
    let tip = r.pool.height.load(Ordering::SeqCst);
    // the tip block holds the wallet's send, but its header names an empty body
    let empty = block_with(&r.p, tip, [7; 32], &[]);
    let honest = block_of(&r.p, tip, [0; 32], [9; 32], first_send_body(&r));
    r.pool.blocks.lock().unwrap().insert(tip, spliced(&r.p, &empty, &honest));
    for _ in 0..6 {
        r.w.tick();
    }
    assert_eq!(r.status(), "on its way", "a send in a block that does not check out is not taken as mined");
    assert!(
        r.pool.blocks_asked.load(Ordering::SeqCst) <= 6,
        "the look stops at the bad block: {} block requests",
        r.pool.blocks_asked.load(Ordering::SeqCst)
    );
    // those looks spent none of the send's tries: the real block is found at the next block
    r.pool.blocks.lock().unwrap().insert(tip, honest);
    r.block();
    r.w.tick();
    assert_eq!(r.status(), format!("in block {tip}"));
}

#[test]
fn the_explorer_refuses_a_block_whose_sends_are_not_the_ones_its_header_names() {
    let r = rig("explorer-spliced");
    let me = Keys::from_secret(&[1u8; 32]).addr;
    let honest = block_with(&r.p, 5001, me, &[(2, 100)]);
    let made_up = block_with(&r.p, 5001, me, &[(3, 100)]);
    r.pool.blocks.lock().unwrap().insert(5001, honest.clone());
    let b = ok(r.w.call("chain.block", &json!({"height": 5001})));
    assert_eq!(b["height"], 5001);
    r.pool.blocks.lock().unwrap().insert(5001, spliced(&r.p, &honest, &made_up));
    let e = r.w.call("chain.block", &json!({"height": 5001}));
    assert_ne!(e["ok"], Value::Bool(true), "{e}");
    assert!(e["error"].as_str().is_some_and(|m| m.contains("other sends")), "{e}");
    // a good block, but of another height: the text that the language packs have
    let other = block_with(&r.p, 5002, me, &[(2, 100)]);
    r.pool.blocks.lock().unwrap().insert(5001, other);
    let e = r.w.call("chain.block", &json!({"height": 5001}));
    assert_ne!(e["ok"], Value::Bool(true), "{e}");
    assert!(e["error"].as_str().is_some_and(|m| m.contains("not the one asked for")), "{e}");
}

/// A block at `height` with these sends `(from, to, amount)`, each side the address of that secret.
fn block_sends(p: &Params, height: u64, sends: &[(u8, u8, u64)]) -> String {
    use goose_rules::codec::{Body, Send, Tx, SIG_LEN};
    let at = |who: u8| Keys::from_secret(&[who; 32]).addr;
    let send = |&(from, to, amount): &(u8, u8, u64)| {
        Tx::Send(Send { from: at(from), to: at(to), amount, fee: p.min_fee, nonce: 1, pk: None, sig: vec![0; SIG_LEN] })
    };
    block_of(p, height, [0; 32], [9; 32], Body::new(vec![], vec![], sends.iter().map(send).collect()))
}

#[test]
fn an_address_page_shows_what_it_holds_and_its_own_sends_newest_first() {
    let r = rig_n("address", false);
    let me = Keys::from_secret(&[2; 32]).address();
    let c = r.p.coin;
    r.pool.nonce.store(7, Ordering::SeqCst);
    // a pool payout that still drips, and a vault tranche that is not released yet
    *r.pool.drips.lock().unwrap() = json!({"vesting": [{"orig": (3 * c).to_string(), "left": (2 * c).to_string()}],
        "held": [{"gross": c.to_string(), "release": "900000"}]}).as_object().unwrap().clone();
    r.pool.blocks.lock().unwrap().insert(4000, block_sends(&r.p, 4000, &[(3, 2, c), (3, 4, 9 * c), (2, 4, 2 * c)]));
    r.pool.blocks.lock().unwrap().insert(4500, block_sends(&r.p, 4500, &[(2, 3, 5 * c)]));
    *r.pool.history.lock().unwrap() = Some(vec![4500, 4000]);
    let a = ok(r.w.call("chain.address", &json!({"addr": me})));
    assert_eq!((&a["address"], &a["name"], &a["history"], &a["next_before"]), (&json!(me), &Value::Null, &json!(true), &Value::Null));
    assert_eq!((&a["balance_goose"], &a["locked_goose"], &a["sends_made"], &a["height"]), (&json!("10"), &json!("3"), &json!(7), &json!(5000)));
    let got: Vec<_> = a["sends"].as_array().unwrap().iter().map(|t| (t["height"].as_u64().unwrap(), t["amount_goose"].as_str().unwrap())).collect();
    assert_eq!(got, [(4500, "5"), (4000, "2"), (4000, "1")], "the send between two others is not listed: {a}");
    assert!(a["sends"][2]["to"] == json!(me) && a["sends"][2]["time"].is_u64());
    // a pool from before the call: the balance still shows, and the answer says that there is no history
    *r.pool.history.lock().unwrap() = None;
    let a = ok(r.w.call("chain.address", &json!({"addr": me})));
    assert_eq!((&a["balance_goose"], &a["history"], &a["sends"]), (&json!("10"), &json!(false), &json!([])));
    // an address no one has used; the chain's own
    *r.pool.history.lock().unwrap() = Some(vec![]);
    *r.pool.drips.lock().unwrap() = Default::default();
    r.pool.balance.store(0, Ordering::SeqCst);
    r.pool.nonce.store(0, Ordering::SeqCst);
    let a = ok(r.w.call("chain.address", &json!({"addr": me.to_uppercase()})));
    assert_eq!((&a["balance_goose"], &a["locked_goose"], &a["sends_made"], &a["sends"]), (&json!("0"), &json!("0"), &json!(0), &json!([])));
    for (last, name) in [(0, "burn"), (1, "pool"), (2, "vault")] {
        let mut own = [0; 32];
        own[31] = last;
        let own = goose_wallet::addr::encode(&own);
        assert_eq!(ok(r.w.call("chain.address", &json!({"addr": own})))["name"], name);
    }
}

#[test]
fn an_address_page_refuses_blocks_and_lists_that_do_not_check_out() {
    let r = rig_n("address-lies", false);
    let (me, c) = (Keys::from_secret(&[2; 32]).address(), r.p.coin);
    let says = |a: Value, words: &str| {
        let e = r.w.call("chain.address", &a);
        assert!(e["ok"] != json!(true) && e["error"].as_str().is_some_and(|m| m.contains(words)), "{a}: {e}");
    };
    let honest = block_sends(&r.p, 4000, &[(3, 2, c)]);
    *r.pool.history.lock().unwrap() = Some(vec![4000]);
    r.pool.blocks.lock().unwrap().insert(4000, spliced(&r.p, &honest, &block_sends(&r.p, 4000, &[(3, 2, 100 * c)])));
    says(json!({"addr": me}), "other sends");
    r.pool.blocks.lock().unwrap().insert(4000, block_sends(&r.p, 4001, &[(3, 2, c)]));
    says(json!({"addr": me}), "not the one asked for");
    for bad in [vec![4000, 4000], vec![3000, 4000], vec![4000, 0]] {
        *r.pool.history.lock().unwrap() = Some(bad);
        says(json!({"addr": me}), "history does not read");
    }
    let typo = format!("{}{}", &me[..63], if me.ends_with('q') { 'p' } else { 'q' });
    says(json!({"addr": typo}), "typo");
    says(json!({"addr": goose_rules::codec::to_hex(&[2; 32])}), "starts with goose1");
    says(json!({"addr": me, "before": 0}), "above 0");
    says(json!({}), "addr is missing");
}

#[test]
fn an_address_page_ends_after_25_blocks_or_with_the_block_that_fills_it() {
    let r = rig_n("address-pages", false);
    let me = Keys::from_secret(&[2; 32]).address();
    let page = |before: Option<u64>| ok(r.w.call("chain.address", &json!({"addr": me, "before": before})));
    let n = |a: &Value| a["sends"].as_array().unwrap().len();
    for h in 1..=60 {
        r.pool.blocks.lock().unwrap().insert(h, block_sends(&r.p, h, &[(3, 2, 1)]));
    }
    *r.pool.history.lock().unwrap() = Some((1..=60).rev().collect());
    let a = page(None);
    assert_eq!((n(&a), &a["next_before"]), (25, &json!(36)));
    let b = page(Some(36));
    assert_eq!((n(&b), &b["sends"][0]["height"], &b["next_before"]), (25, &json!(35), &json!(11)));
    let c = page(Some(11));
    assert_eq!((n(&c), &c["next_before"]), (10, &Value::Null));
    // before the first block there is nothing, and no block is read for it: how a page asks for the balance alone
    let asked = r.pool.blocks_asked.load(Ordering::SeqCst);
    assert_eq!((n(&page(Some(1))), r.pool.blocks_asked.load(Ordering::SeqCst)), (0, asked));
    // 20 sends in each block: the second one fills the page
    for h in 1..=60 {
        r.pool.blocks.lock().unwrap().insert(h, block_sends(&r.p, h, &[(3, 2, 1); 20]));
    }
    let a = page(None);
    assert_eq!((n(&a), &a["next_before"], r.pool.blocks_asked.load(Ordering::SeqCst)), (40, &json!(59), asked + 2));
}

impl Rig {
    fn lines_of(&self, kind: &str) -> Vec<Value> {
        let a = self.w.call("wallet.activity", &json!({}));
        a["items"].as_array().unwrap().iter().filter(|x| x["kind"] == kind).cloned().collect()
    }
}

/// The wallet is closed and opened again against the same data folder.
fn reopened(r: &mut Rig) {
    r.w.stop_engines();
    r.w = open(&r.tmp.join("w"), r.genesis, &r.pool.url);
    ok(r.w.call("wallet.unlock", &json!({"password": null})));
    r.w.take_events();
}

impl Rig {
    fn income_tip(&self, height: u64, balance: u64, kind: &str, payment: u64) {
        use goose_rules::codec::{self, Body};
        let a = ok(self.w.call("app.info", &json!({})));
        let me = goose_wallet::addr::decode(a["address"].as_str().unwrap()).unwrap();
        let tip = self.pool.tip_text.lock().unwrap().clone();
        let prev = tip.unwrap_or_else(|| format!("{:064x}", self.pool.tip_id.load(Ordering::SeqCst)));
        let prev = if kind == "fork" { [0; 32] } else { codec::from_hex(&prev).unwrap().try_into().unwrap() };
        let mut split = if kind == "payout" { vec![(me, 1), ([9; 32], 1)] } else { vec![] };
        split.sort();
        let txs = if payment == 0 { vec![] } else {
            let raw = codec::from_hex(&block_with(&self.p, height, me, &[(2, payment)])).unwrap();
            goose_rules::block::decode_block(&self.p, &raw).unwrap().1.txs
        };
        let miner = if kind == "mined" { me } else { [9; 32] };
        let block = block_of(&self.p, height, prev, miner, Body::new(split, vec![], txs));
        let raw = codec::from_hex(&block).unwrap();
        *self.pool.tip_text.lock().unwrap() = Some(codec::to_hex(&codec::block_id(&self.p, &raw[..self.p.header_len()])));
        self.pool.blocks.lock().unwrap().insert(height, block);
        self.pool.height.store(height, Ordering::SeqCst);
        self.pool.balance.store(10 * self.p.coin - 1000 + balance, Ordering::SeqCst);
    }

    fn income_at(&self, height: u64, balance: u64, kind: &str, payment: u64) {
        self.income_tip(height, balance, kind, payment);
        self.w.tick();
    }

    fn vesting(&self, left: Option<u64>) {
        let tranches: Vec<_> = left.into_iter().map(|n| json!({"orig": "1000", "left": n.to_string()})).collect();
        self.pool.drips.lock().unwrap().insert("vesting".into(), json!(tranches));
    }

    fn income_is(&self, expected: &[(&str, u64)]) {
        let a = ok(self.w.call("wallet.activity", &json!({})));
        let got: Vec<_> = a["items"].as_array().unwrap().iter().rev().filter(|x| x["kind"] != "sent")
            .map(|x| (x["kind"].as_str().unwrap(), x["amount_goose"].as_str().unwrap().to_owned())).collect();
        let want: Vec<_> = expected.iter().map(|&(k, n)| (k, goose_wallet::send::show_amount(n, self.p.coin))).collect();
        assert_eq!(got, want, "{a}");
    }

    fn seen(&self) -> Value {
        let v: Value = serde_json::from_slice(&std::fs::read(self.tmp.join("w/activity.json")).unwrap()).unwrap();
        v["seen"].clone()
    }
}

#[test]
fn mining_that_returns_is_listed_once_even_when_the_wallet_was_closed_or_locked() {
    for mode in ["open", "restarted", "unlocked"] {
        let mut r = rig_at(mode, false, 100);
        r.income_at(101, 1050, "mined", 0);
        r.income_tip(101, 1000, "fork", 0);
        if mode == "restarted" {
            reopen(&mut r);
        } else if mode == "unlocked" {
            ok(r.w.call("wallet.lock", &json!({})));
            ok(r.w.call("wallet.unlock", &json!({"password": null})));
        }
        r.w.tick();
        let seen = r.seen();
        assert_eq!((&seen["owed"], &seen["owed_at"], &seen["owed_mined"], &seen["doubt"]), (&json!("50"), &json!("101"), &json!("50"), &json!("0")));
        r.w.tick();
        assert_eq!(r.seen(), seen);
        r.income_at(102, 1050, "payout", 0);
        r.income_is(&[("mined", 50)]);
        assert_eq!(r.seen()["owed_mined"], "0");
    }
}

#[test]
fn a_drip_is_listed_even_when_mining_is_lost_or_pays_back_listed_money() {
    for (dip_height, dip_balance, dip_left, after, owed) in [(101, 1000, 1000, 1070, "10"), (102, 1030, 970, 1080, "0")] {
        let r = rig_at(&format!("dip-drip-{dip_height}"), false, 100);
        r.vesting(Some(1000));
        r.income_at(101, 1050, "mined", 0);
        r.vesting(Some(dip_left));
        r.income_at(dip_height, dip_balance, "fork", 0);
        r.vesting(Some(970));
        r.income_at(dip_height + 1, after, "payout", 0);
        r.income_is(&[("mined", 50), ("pool", 30)]);
        assert_eq!(r.lines_of("pool")[0]["height"].as_u64(), Some(102));
        assert_eq!(r.seen()["owed"], owed);
    }
}

#[test]
fn a_payment_that_lands_again_beside_a_payout_keeps_its_one_named_line() {
    for saw_dip in [false, true] {
        let r = rig_at(&format!("payment-again-{saw_dip}"), false, 100);
        r.income_at(101, 1050, "plain", 50);
        if saw_dip {
            r.income_at(101, 1000, "fork", 0);
        } else {
            r.income_tip(101, 1000, "fork", 0);
        }
        r.income_at(102, 1100, "payout", 50);
        r.income_is(&[("received", 50), (if saw_dip { "payout" } else { "received" }, 50)]);
        assert_eq!(r.lines_of("received").iter().filter(|x| x["id"].is_string()).count(), 1);
    }
}

#[test]
fn another_wallets_send_casts_doubt_only_when_the_blocks_do_not_link() {
    for (watched, restart, linked) in [(false, false, false), (true, false, false), (false, true, false), (true, true, false), (false, false, true)] {
        let mut r = rig_at(&format!("other-send-{watched}-{restart}-{linked}"), watched, 100);
        r.income_at(101, 1050, "mined", 0);
        r.pool.nonce.store(1, Ordering::SeqCst);
        let (h, b, kind) = if linked { (102, 1040, "plain") } else { (101, 990, "fork") };
        r.income_tip(h, b, kind, 0);
        if restart {
            reopen(&mut r);
        }
        r.w.tick();
        assert_eq!(r.seen()["owed"], "0");
        assert_eq!(r.seen()["doubt"], if linked { "0" } else { "50" });
        r.income_at(h + 1, b + 50, "payout", 0);
        r.income_at(h + 2, b + 100, "payout", 0);
        r.income_is(&[("mined", 50), (if linked { "payout" } else { "received" }, 50), ("payout", 50)]);
    }
}

#[test]
fn income_while_closed_leaves_the_owed_amount_for_later_mining() {
    let mut r = rig_at("closed-while-owed", false, 100);
    r.income_at(101, 1050, "mined", 0);
    r.income_at(101, 1000, "fork", 0);
    r.income_tip(102, 1050, "plain", 0);
    reopen(&mut r);
    r.w.tick();
    assert_eq!(r.seen()["owed"], "50");
    r.income_at(103, 1100, "payout", 0);
    r.income_is(&[("mined", 50), ("closed", 50)]);
}

#[test]
fn linked_payouts_keep_their_own_line_after_a_restart_or_lag() {
    use goose_rules::block::{miners_part, step_a};
    for (lag, payment, long) in [(false, 0, false), (false, 70, false), (true, 0, false), (true, 70, false), (false, 70, true)] {
        let mut r = rig_at(&format!("payout-gap-{lag}-{payment}-{long}"), false, 101);
        let mut state = r.p.genesis_state().unwrap();
        let mut payout = 0;
        for h in r.p.genesis_height + 1..=103 {
            let reward = step_a(&r.p, &state, h).reward;
            state.mined += reward;
            if h >= 102 {
                payout += miners_part(reward, r.p.dev_share) / 2;
                r.income_tip(h, 1000 + payout + payment, "payout", if h == 102 { payment } else { 0 });
            }
        }
        if long {
            r.income_tip(142, 1000 + payout + payment, "plain", 0);
        }
        if lag {
            let tip = r.pool.tip_text.lock().unwrap().take();
            r.pool.height.store(100, Ordering::SeqCst);
            r.w.tick();
            assert_eq!(r.seen()["height"], "101");
            r.pool.height.store(103, Ordering::SeqCst);
            *r.pool.tip_text.lock().unwrap() = tip;
        } else {
            reopen(&mut r);
        }
        let before = r.pool.blocks_asked.load(Ordering::SeqCst);
        r.w.tick();
        let kind = if lag { "received" } else { "closed" };
        if long {
            r.income_is(&[(kind, payout + payment)]);
        } else if payment > 0 {
            r.income_is(&[("payout", payout), (kind, payment)]);
        } else {
            r.income_is(&[("payout", payout)]);
        }
        assert_eq!(r.pool.blocks_asked.load(Ordering::SeqCst) - before, if long { 0 } else { 2 });
    }
}

#[test]
fn a_payment_hiding_a_mining_loss_is_found_even_across_a_gap() {
    for restart in [true, false] {
        let mut r = rig_at(&format!("hidden-gap-{restart}"), false, 100);
        r.income_at(101, 1050, "mined", 0);
        r.income_tip(101, 1000, "fork", 0);
        let h = if restart { 102 } else { 142 };
        r.income_tip(h, 1070, "plain", 70);
        if restart {
            reopen(&mut r);
        }
        r.w.tick();
        assert_eq!(r.seen()["doubt"], "50");
        r.income_at(h + 1, 1120, "payout", 0);
        r.income_at(h + 2, 1170, "payout", 0);
        r.income_is(&[("mined", 50), (if restart { "closed" } else { "received" }, 20), ("received", 50), ("payout", 50)]);
    }
}

#[test]
fn an_equal_balance_fork_is_checked_at_the_next_change() {
    for replacement in ["payment", "mining"] {
        let r = rig_at(replacement, false, 100);
        r.income_at(101, 1050, "mined", 0);
        assert_eq!(r.seen()["trail"][1]["mining"], "50");
        let before = r.pool.blocks_asked.load(Ordering::SeqCst);
        let (kind, payment) = if replacement == "payment" { ("fork", 50) } else { ("mined", 0) };
        *r.pool.tip_text.lock().unwrap() = Some("00".repeat(32));
        r.income_at(101, 1050, kind, payment);
        assert_eq!(r.pool.blocks_asked.load(Ordering::SeqCst), before);
        assert_eq!(r.seen()["doubt"], "0");
        r.income_is(&[("mined", 50)]);
        r.income_at(102, 1100, "payout", 0);
        r.income_at(103, 1150, "payout", 0);
        r.income_is(&[("mined", 50), ("received", 50), ("payout", 50)]);
    }
}

#[test]
fn mining_that_paid_back_a_visible_fall_is_tracked_after_a_restart() {
    let mut r = rig_at("lost-repayment", false, 100);
    r.income_at(101, 1050, "mined", 0);
    r.income_at(101, 1000, "fork", 0);
    assert_eq!((r.seen()["owed"].clone(), r.seen()["doubt"].clone()), (json!("50"), json!("0")));
    r.income_tip(102, 1050, "payout", 0);
    reopen(&mut r);
    r.w.tick();
    assert_eq!(r.seen()["owed"], "0");
    r.income_is(&[("mined", 50)]);
    r.income_at(102, 1070, "fork", 70);
    assert_eq!(r.seen()["doubt"], "50");
}

#[test]
fn the_fork_walk_checks_the_old_marks_and_then_the_tip() {
    use goose_rules::codec::{self, Body};
    use goose_wallet_app::income::{fork, Fork, Look};
    use goose_wallet_app::store::{Mark, TRAIL};
    let p = goose_wallet::params_for(NET, &tp(), Some(1_700_000_000)).unwrap();
    let block = |h, parent| codec::from_hex(&block_of(&p, h, [parent; 32], [9; 32], Body::new(vec![], vec![], vec![]))).unwrap();
    let id = |b: &[u8]| codec::to_hex(&codec::block_id(&p, &b[..p.header_len()]));
    let end = TRAIL as u64 + 1;
    let old: Vec<_> = (1..=end).map(|h| block(h, 0)).collect();
    let new: Vec<_> = (1..=end).map(|h| block(h, 1)).collect();
    let trail: Vec<_> = old.iter().take(TRAIL).enumerate().map(|(i, b)| Mark { height: i as u64 + 1, id: id(b), mining: 50 }).collect();
    let tip = id(&new[TRAIL]);
    let last = trail.last().unwrap().id.as_str();
    let no_read = |_: u64| -> Option<Vec<u8>> { panic!("the tips already answer this") };
    assert_eq!(fork(no_read, &p, &[], None, &Look::default(), end, Some(&tip)), Fork::Unknown);
    assert_eq!(fork(no_read, &p, &trail, Some(last), &Look::default(), end, None), Fork::Unknown);
    assert_eq!(fork(no_read, &p, &trail, None, &Look::default(), end - 1, Some(last)), Fork::At(TRAIL));
    let linked = Look { linked: true, ..Look::default() };
    assert_eq!(fork(no_read, &p, &trail, Some(last), &linked, end, Some(&tip)), Fork::At(TRAIL));
    // Requests that fail are counted from one, across the marks and the final tip.
    for (keep, apart, fails, wrong_tip, expected, reads) in [
        (0, false, &[][..], false, Fork::Deeper, 5),
        (2, false, &[1][..], false, Fork::At(2), 5),
        (0, false, &[1, 2][..], false, Fork::Unknown, 2),
        (0, false, &[1, 3][..], false, Fork::Unknown, 3),
        (0, false, &[][..], true, Fork::Unknown, 5),
        (4, true, &[][..], false, Fork::Unknown, 1),
        (0, false, &[1, 6][..], false, Fork::Deeper, 7),
    ] {
        let mut asked = 0;
        let read = |h| {
            asked += 1;
            let blocks = if h <= keep || h == end && wrong_tip { &old } else { &new };
            (!fails.contains(&asked)).then(|| blocks[h as usize - 1].clone())
        };
        assert_eq!(fork(read, &p, &trail, Some(last), &Look { apart, ..Look::default() }, end, Some(&tip)), expected);
        assert_eq!(asked, reads);
    }
}

#[test]
fn a_payment_that_lands_again_cannot_pay_back_mining_debt() {
    let r = rig_at("mining-and-payment-debt", false, 100);
    r.income_at(101, 1120, "mined", 70);
    r.income_at(101, 1050, "fork", 50);
    assert_eq!(r.seen()["owed"], "70");
    r.income_at(102, 1120, "plain", 70);
    assert_eq!(r.seen()["owed"], "50");
    r.income_at(103, 1170, "payout", 0);
    r.income_is(&[("received", 70), ("mined", 50)]);
    assert_eq!(r.seen()["owed"], "0");
}

#[test]
fn a_fork_accounts_for_the_hidden_and_visible_parts_of_the_loss() {
    use goose_wallet_app::income::{account_for_fork, Fork, Look};
    use goose_wallet_app::store::{Mark, Seen};
    for (fork, fall, owed_mined, doubt, kept) in [
        (Fork::At(1), 20, 20, 37, 1),
        (Fork::At(2), 20, 0, 7, 2),
        (Fork::Deeper, 20, 20, 80, 0),
        (Fork::Unknown, 20, 20, 77, 2),
        (Fork::Unknown, 200, 100, 7, 2),
    ] {
        let mut seen = Seen { doubt: 7, ..Seen::default() };
        seen.trail = (1..=2).map(|height| Mark { height, id: format!("{height:064x}"), mining: if height == 1 { 40 } else { 50 } }).collect();
        account_for_fork(&mut seen, fork, fall, 3, |n| if n == DEEP { 100 } else { 75 });
        assert_eq!((seen.owed, seen.owed_mined, seen.doubt, seen.trail.len()), (fall, owed_mined, doubt, kept));
        if fork == Fork::Unknown {
            assert!(seen.trail.iter().all(|m| m.mining == 0));
        }
    }
    let mut seen = Seen { owed: 70, owed_mined: 50, ..Seen::default() };
    let look = Look { payout: 30, linked: true, ..Look::default() };
    assert_eq!(look.after_drips(70, 40, &mut seen), (0, 0, 0));
    assert_eq!((seen.owed, seen.owed_mined), (20, 20));
}

#[test]
fn the_newest_four_distinct_marks_are_kept() {
    use goose_wallet_app::store::{Seen, TRAIL};
    let mut seen = Seen::default();
    let h = TRAIL as u64 + 1;
    for height in 1..=h {
        seen.mark(height, Some(&format!("{height:064x}")), 50);
    }
    seen.mark(h, Some(&format!("{h:064x}")), 20);
    assert_eq!((seen.trail.len(), seen.trail[0].height, seen.trail.last().unwrap().mining), (TRAIL, 2, 70));
    seen.mark(h, None, 0);
    assert!(seen.trail.is_empty());
}

#[test]
fn a_wallet_without_mining_lines_does_not_walk_the_trail() {
    let r = rig_at("no-mining-to-lose", false, 100);
    r.income_at(101, 1050, "plain", 50);
    let before = r.pool.blocks_asked.load(Ordering::SeqCst);
    r.income_at(102, 1070, "fork", 0);
    assert_eq!(r.pool.blocks_asked.load(Ordering::SeqCst), before + 1);
}

#[test]
fn expired_debt_casts_doubt_only_for_the_mining_it_remembered() {
    for mode in ["mined", "older-mined", "dropped", "payment"] {
        let mut r = rig_at(&format!("owed-expired-{mode}"), false, 100);
        if mode == "payment" {
            r.income_at(101, 2000, "plain", 1000);
        } else {
            r.income_at(101, 1050, "mined", 0);
        }
        let fall = if mode == "older-mined" {
            r.income_at(250, 1050, "plain", 0);
            r.income_tip(101, 1050, "fork", 0);
            251
        } else {
            101
        };
        r.income_at(fall, 1000, "fork", 0);
        if mode == "dropped" {
            edit_activity(&r, |items| items.retain(|x| x["kind"] != "mined"));
            reopen(&mut r);
            r.w.tick();
        }
        r.income_at(fall + 100, 1000, "plain", 0);
        r.income_at(fall + 101, 1050, "mined", 0);
        r.income_at(fall + 102, 1100, "mined", 0);
        match mode {
            "payment" => r.income_is(&[("received", 1000), ("mined", 50), ("mined", 50)]),
            "dropped" => r.income_is(&[("received", 50), ("mined", 50)]),
            _ => r.income_is(&[("mined", 50), ("received", 50), ("mined", 50)]),
        }
    }
}

#[test]
fn a_vanished_tranche_in_unlinked_blocks_is_not_a_drip_or_a_debt() {
    for balance in [1040, 1100] {
        let r = rig_at(&format!("tranche-gone-{balance}"), false, 100);
        r.vesting(Some(1000));
        r.income_at(101, 1050, "mined", 0);
        r.vesting(None);
        r.income_at(102, balance, "fork", 0);
        let expected = [("mined", 50), ("received", 50)];
        r.income_is(&expected[..if balance < 1050 { 1 } else { 2 }]);
        assert_eq!(r.seen()["owed"], "0");
        assert_eq!(r.seen()["doubt"], "50");
    }
}

#[test]
fn coins_that_came_in_while_the_wallet_was_closed_get_one_line_and_none_when_nothing_came() {
    let mut r = rig("closed");
    r.lands(5001);
    r.block();
    r.w.tick(); // the send is in a block; the wallet has seen the balance and number after it
    assert_eq!(r.status(), "in block 5001");
    // closed and opened again with nothing changed: no line
    reopened(&mut r);
    r.w.tick();
    assert!(r.lines_of("closed").is_empty(), "an unchanged balance writes no line");
    // closed; 12.5 GOOSE arrive meanwhile; opened again
    r.w.stop_engines();
    r.pool.balance.fetch_add(r.p.coin * 25 / 2, Ordering::SeqCst);
    reopened(&mut r);
    r.w.tick();
    let lines = r.lines_of("closed");
    assert_eq!(lines.len(), 1, "one summary line for what came in");
    assert_eq!(lines[0]["amount_goose"], "12.5");
    // the line stays across another restart, and is not written twice
    reopened(&mut r);
    r.w.tick();
    assert_eq!(r.lines_of("closed").len(), 1);
    assert_eq!(r.received_lines(), 0);
}

/// The wallet reads the chain from another node from now on: what it measured changes from is let go, as the
/// switch between light mode and its own node does.
fn moved(r: &Rig) {
    ok(r.w.call("wallet.lock", &json!({})));
    ok(r.w.call("wallet.unlock", &json!({"password": null})));
}

#[test]
fn income_is_not_listed_again_while_another_node_that_is_behind_catches_up() {
    income_behind("behind-income", true);
}

#[test]
fn income_is_not_listed_again_while_a_pool_that_fell_behind_catches_up() {
    // the pool started again from an older copy, or mining left the backup pool for a main pool that lags
    income_behind("behind-pool", false);
}

fn income_behind(name: &str, moves: bool) {
    let r = rig_n(name, false);
    let set = |height: u64, balance: u64, left: u64| {
        r.pool.height.store(height, Ordering::SeqCst);
        r.pool.balance.store(balance, Ordering::SeqCst);
        let v = json!({"vesting": [{"orig": "1000", "left": left.to_string()}]});
        *r.pool.drips.lock().unwrap() = v.as_object().unwrap().clone();
        r.w.tick();
    };
    let lines = || -> Vec<(String, String)> {
        let a = r.w.call("wallet.activity", &json!({}));
        let text = |x: &Value, k: &str| x[k].as_str().unwrap().to_string();
        a["items"].as_array().unwrap().iter().map(|x| (text(x, "kind"), text(x, "amount_goose"))).collect()
    };
    // two payouts are listed, up to block 5002
    let start = 10 * r.p.coin;
    set(5000, start, 1000);
    set(5001, start + 300, 700);
    set(5002, start + 400, 600);
    let listed = lines();
    assert_eq!(listed, [("pool", "0.000001"), ("pool", "0.000003")].map(|(k, a)| (k.to_string(), a.to_string())));
    // the node read from now on starts far below and passes the same payouts
    if moves {
        moved(&r);
    }
    set(3000, 0, 1000);
    set(3500, start, 1000);
    set(5001, start + 300, 700);
    assert_eq!(lines(), listed, "what was listed before is not listed again");
    assert_eq!(r.w.call("wallet.balance", &json!({}))["balance_base"], (start + 300).to_string());
    // it passes the block of the last look: what came in since then is one line, and later payouts are listed as ever
    set(5004, start + 450, 550);
    assert_eq!(lines()[0], ("received".to_string(), "0.0000005".to_string()));
    set(5005, start + 470, 530);
    assert_eq!(lines()[0], ("pool".to_string(), "0.0000002".to_string()));
    assert_eq!(lines().len(), 4);
}

#[test]
fn a_wallet_opened_on_a_node_that_is_behind_waits_for_it_with_the_line_for_what_came_in_while_closed() {
    let mut r = rig_n("behind-closed", false);
    let start = 10 * r.p.coin;
    r.w.stop_engines();
    r.pool.height.store(4000, Ordering::SeqCst);
    r.pool.balance.store(0, Ordering::SeqCst);
    reopened(&mut r);
    r.w.tick();
    r.pool.height.store(4990, Ordering::SeqCst);
    r.pool.balance.store(start, Ordering::SeqCst);
    r.w.tick();
    assert_eq!((r.received_lines(), r.lines_of("closed").len()), (0, 0), "the balance it had is no income");
    r.pool.height.store(5010, Ordering::SeqCst);
    r.pool.balance.store(start + 100, Ordering::SeqCst);
    r.w.tick();
    r.w.tick();
    assert_eq!(r.received_lines(), 0);
    let closed = r.lines_of("closed");
    assert_eq!(closed.len(), 1, "{closed:?}");
    assert_eq!(closed[0]["amount_goose"], "0.000001");
}

#[test]
fn a_second_send_behind_one_the_node_does_not_hold_is_kept_and_goes_out_behind_it() {
    let r = rig("second-behind");
    let to = Keys::from_secret(&[1u8; 32]).address();
    // the node does not hold number 0 (its answer was lost or rate limited), so it says "number" to number 1
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    let s = ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.01"})));
    let warn = s["warnings"].to_string();
    assert!(warn.contains("earlier send has not reached the node"), "told in plain words: {warn}");
    assert_eq!(r.statuses(), ["on its way", "on its way"], "the second send is kept, not dropped");
    // the node takes the sends again: both are offered, the first before the second, and neither is refused
    *r.pool.post.lock().unwrap() = json!({"ok": true});
    r.pool.posts.lock().unwrap().clear();
    r.block();
    r.w.offer_sends_again_now();
    r.w.tick();
    let posted = r.pool.posts.lock().unwrap().clone();
    assert_eq!(posted.first(), Some(&r.raw_of(0)), "the earlier send goes first");
    assert!(posted.contains(&r.raw_of(1)));
    assert_eq!(r.statuses(), ["on its way", "on its way"]);
    // both land
    r.pool.nonce.store(2, Ordering::SeqCst);
    *r.pool.tx.lock().unwrap() = Tx::Mined(5001);
    r.block();
    r.w.tick();
    assert_eq!(r.statuses(), ["in block 5001", "in block 5001"]);
}

#[test]
fn a_first_send_the_node_refuses_over_its_number_is_refused() {
    let r = rig_n("first-nonce", false);
    let to = Keys::from_secret(&[1u8; 32]).address();
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    let e = r.w.call("wallet.send", &json!({"to": to, "amount": "0.01"}));
    assert_eq!(e["ok"], Value::Bool(false), "{e}");
    assert!(e.to_string().contains("did not take this send"), "{e}");
    assert_eq!(r.statuses(), ["refused (E_TX_NONCE)"], "nothing is left on its way");
}

/// The numbers of the sends the pool was given (01 §7.1: the type, the sender, the recipient, the amount, the fee,
/// the number).
fn numbers_posted(r: &Rig) -> Vec<u64> {
    let of = |t: &String| goose_rules::codec::from_hex(&t[162..178]).unwrap().try_into().unwrap();
    r.pool.posts.lock().unwrap().iter().map(|t| u64::from_le_bytes(of(t))).collect()
}

#[test]
fn a_send_a_pool_refused_and_kept_is_not_paid_twice() {
    let r = rig_n("refused-kept", false);
    let to = Keys::from_secret(&[1u8; 32]).address();
    let pay = json!({"to": to, "amount": "0.5"});
    let sure = json!({"to": to, "amount": "0.5", "again_ok": true});
    let may = |w: &Backend| ok(w.call("wallet.quote", &pay))["maybe_paid"].is_string();
    let refuse = |code: &str| *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": code});
    // refused, and made again: the same number, so only one of them can land, and nothing is asked
    refuse("E_TX_FEE");
    for _ in 0..2 {
        assert!(!may(&r.w));
        let e = r.w.call("wallet.send", &pay);
        assert!(e.to_string().contains("did not take this send"), "{e}");
        assert_eq!(r.statuses(), ["refused (E_TX_FEE)"]);
    }
    assert_eq!(numbers_posted(&r), [0, 0]);
    // the pool put it in a block all the same: the next send would be a second one, so the person is asked first
    r.pool.nonce.store(1, Ordering::SeqCst);
    *r.pool.post.lock().unwrap() = json!({"ok": true, "status": "known"});
    // after a restart too, beside a refused send with the same number of another wallet used in the folder
    let path = r.tmp.join("w/activity.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["items"].as_array_mut().unwrap().push(json!({"kind": "sent", "amount": "5", "fee": "1", "other": to, "id": "ab",
        "nonce": "0", "time": "9", "status": "refused (E_TX_FEE)", "raw": "f".repeat(200)}));
    std::fs::write(&path, v.to_string()).unwrap();
    let w = open(&r.tmp.join("w"), r.genesis, &r.pool.url);
    ok(w.call("wallet.unlock", &json!({"password": null})));
    for w in [&r.w, &w] {
        assert!(may(w));
        let e = w.call("wallet.send", &pay);
        assert!(e.to_string().contains("may have arrived after all"), "{e}");
    }
    assert_eq!(numbers_posted(&r).len(), 2, "nothing was signed for it");
    // the yes is for this wallet's send: the other wallet's line is not asked about here, and stays for that wallet
    ok(w.call("wallet.send", &sure));
    assert!(!may(&w));
    let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let raws: Vec<bool> = v["items"].as_array().unwrap().iter().map(|i| i["raw"].is_string()).collect();
    assert_eq!(raws, [false, true, true]);
    w.stop_engines();
    // a send on its way that is refused later is the same
    ok(r.w.call("wallet.send", &sure));
    assert!(!may(&r.w), "asked about once");
    refuse("E_TX_FUNDS");
    r.w.offer_sends_again_now();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (E_TX_FEE)", "refused (E_TX_FUNDS)"]);
    assert!(!may(&r.w), "its number is still free: made again it takes the same one");
    r.pool.nonce.store(2, Ordering::SeqCst);
    assert!(may(&r.w));
    let posted = numbers_posted(&r).len();
    assert_eq!(r.w.call("wallet.send", &pay)["ok"], Value::Bool(false));
    assert_eq!(numbers_posted(&r).len(), posted);
}

#[test]
fn a_refused_send_is_asked_about_until_the_same_person_is_paid_past_its_number() {
    let r = rig_n("refused-asked", false);
    let pay = |to: u8| json!({"to": Keys::from_secret(&[to; 32]).address(), "amount": "0.5"});
    let may = || ok(r.w.call("wallet.quote", &pay(1)))["maybe_paid"].is_string();
    let say = |v: Value| *r.pool.post.lock().unwrap() = v;
    say(json!({"ok": false, "status": "rejected", "code": "E_TX_FEE"}));
    assert_eq!(r.w.call("wallet.send", &pay(1))["ok"], Value::Bool(false));
    assert!(!may(), "made again now it takes the same number");
    // another send takes that number: the refused one may land in its place, beside one made again
    say(json!({"ok": true}));
    ok(r.w.call("wallet.send", &pay(2)));
    assert!(may());
    assert_eq!(r.w.call("wallet.send", &pay(1))["ok"], Value::Bool(false));
    // the other send is in a block, but it paid somebody else, and a reorganisation can take it back: still asked
    r.lands(5001);
    r.block();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (E_TX_FEE)", "in block 5001"]);
    assert!(may());
    // the reorganisation comes; a yes is enough
    r.unlands();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (E_TX_FEE)", "on its way"]);
    assert!(may());
    let mut sure = pay(1);
    sure["again_ok"] = true.into();
    ok(r.w.call("wallet.send", &sure));
    assert_eq!(numbers_posted(&r)[..], [0, 0, 1]);
    assert!(!may(), "asked once: the send made on that yes has a higher number");
}

#[test]
fn a_refused_send_is_asked_about_also_when_its_number_paid_the_same_person() {
    let r = rig_n("refused-same", false);
    let pay = |amount: &str| json!({"to": Keys::from_secret(&[1; 32]).address(), "amount": amount});
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_FEE"});
    assert_eq!(r.w.call("wallet.send", &pay("0.5"))["ok"], Value::Bool(false));
    *r.pool.post.lock().unwrap() = json!({"ok": true});
    ok(r.w.call("wallet.send", &pay("0.6")));
    r.lands(5001);
    r.block();
    r.w.tick();
    assert_eq!(r.statuses(), ["refused (E_TX_FEE)", "in block 5001"]);
    // a reorganisation can put the refused one in that one's place, beside the new one
    assert!(ok(r.w.call("wallet.quote", &pay("0.5")))["maybe_paid"].is_string());
}

#[test]
fn a_quote_and_the_spendable_figure_count_a_send_on_its_way() {
    // 10 GOOSE, and 0.5 and its fee on their way. The stand-in, like a node, quotes from the balance alone
    let r = rig("quote-counts");
    let to = Keys::from_secret(&[1u8; 32]).address();
    let show = |units: u64| goose_wallet::send::show_amount(units, r.p.coin);
    let left = 10 * r.p.coin - r.p.coin / 2 - r.p.min_fee;
    // all that is left, to the last unit, can be sent
    let most = left - r.p.min_fee;
    let q = ok(r.w.call("wallet.quote", &json!({"to": to, "amount": show(most)})));
    assert_eq!(q["enough"], Value::Bool(true), "{q}");
    assert_eq!(q["why"], Value::Null, "{q}");
    // one unit more cannot, and the screen hears it before the send
    let over = json!({"to": to, "amount": show(most + 1)});
    let q = ok(r.w.call("wallet.quote", &over));
    assert_eq!(q["enough"], Value::Bool(false), "{q}");
    assert_eq!(q["why"], "not enough GOOSE for the amount and the fee", "{q}");
    let posted = r.pool.posts.lock().unwrap().len();
    let e = r.w.call("wallet.send", &over);
    assert_eq!(e["error"], "not enough GOOSE for the amount and the fee", "{e}");
    assert_eq!(r.pool.posts.lock().unwrap().len(), posted, "nothing went out");
    assert_eq!(r.statuses(), ["on its way"]);
    // "You can spend" says the same
    let b = ok(r.w.call("wallet.balance", &json!({})));
    assert_eq!(b["spendable_goose"], show(left).as_str(), "{b}");
    assert_eq!(b["balance_goose"], "10", "the balance itself is as the node says it");
}

#[test]
fn a_send_the_balance_has_paid_for_is_not_taken_off_twice() {
    let r = rig("quote-once");
    let to = Keys::from_secret(&[1u8; 32]).address();
    let show = |units: u64| goose_wallet::send::show_amount(units, r.p.coin);
    let left = 10 * r.p.coin - r.p.coin / 2 - r.p.min_fee;
    let all = json!({"to": to, "amount": show(left - r.p.min_fee)});
    let check = |when: &str| {
        assert_eq!(r.statuses(), ["on its way"], "{when}");
        let b = ok(r.w.call("wallet.balance", &json!({})));
        assert_eq!(b["balance_goose"], show(left).as_str(), "{when}: {b}");
        assert_eq!(b["spendable_goose"], b["balance_goose"], "{when}: {b}");
        let q = ok(r.w.call("wallet.quote", &all));
        assert_eq!(q["enough"], Value::Bool(true), "{when}: {q}");
    };
    // the send landed, and the wallet has not looked yet
    r.lands(5001);
    *r.pool.tx.lock().unwrap() = Tx::Unknown;
    check("before the look");
    // it looked, and the node does not say where the send is: the line stays "on its way"
    r.block();
    r.w.tick();
    check("after the look");
}

#[test]
fn a_send_that_lands_while_the_balance_is_read_is_still_counted() {
    // the node gives the balance from before the block, and the wallet marks the send "in block N" before it has it
    for what in ["wallet.quote", "wallet.balance"] {
        let r = rig("quote-meanwhile");
        let to = Keys::from_secret(&[1u8; 32]).address();
        let left = 10 * r.p.coin - r.p.coin / 2 - r.p.min_fee;
        let (w, height, nonce, tx) = (r.w.clone(), r.pool.height.clone(), r.pool.nonce.clone(), r.pool.tx.clone());
        *r.pool.meanwhile.lock().unwrap() = Some(Box::new(move || {
            height.store(5001, Ordering::SeqCst);
            nonce.store(1, Ordering::SeqCst);
            *tx.lock().unwrap() = Tx::Mined(5001);
            w.tick();
        }));
        let a = ok(r.w.call(what, &json!({"to": to, "amount": "9.5"})));
        assert_eq!(r.statuses(), ["in block 5001"], "{what}: it landed meanwhile");
        if what == "wallet.quote" {
            assert_eq!(a["enough"], Value::Bool(false), "{a}");
        } else {
            assert_eq!(a["balance_goose"], "10", "{a}");
            assert_eq!(a["spendable_goose"], goose_wallet::send::show_amount(left, r.p.coin).as_str(), "{a}");
        }
    }
}

#[test]
fn a_send_in_a_block_counts_while_the_node_is_behind_that_block() {
    // it landed, and then the wallet talks to a pool that is still below its block: the old balance and number
    let r = rig("quote-behind");
    let to = Keys::from_secret(&[1u8; 32]).address();
    let show = |units: u64| goose_wallet::send::show_amount(units, r.p.coin);
    let left = 10 * r.p.coin - r.p.coin / 2 - r.p.min_fee;
    r.lands(5000);
    r.w.tick();
    assert_eq!(r.status(), "in block 5000");
    r.unlands();
    r.pool.height.store(4000, Ordering::SeqCst);
    let b = ok(r.w.call("wallet.balance", &json!({})));
    assert_eq!(b["spendable_goose"], show(left).as_str(), "{b}");
    let over = json!({"to": to, "amount": show(left - r.p.min_fee + 1)});
    let q = ok(r.w.call("wallet.quote", &over));
    assert_eq!(q["enough"], Value::Bool(false), "{q}");
    // the next send takes the next number, not the one already used
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.25"})));
    assert_eq!(r.statuses(), ["in block 5000", "on its way"]);
    assert_eq!(last_number(&r), "1");
}

#[test]
fn a_send_in_a_block_without_its_bytes_holds_no_number() {
    // it cannot be offered again: if its block is gone, a send numbered after it would wait for ever
    let mut r = rig("quote-no-bytes");
    let to = Keys::from_secret(&[1u8; 32]).address();
    r.lands(5000);
    r.w.tick();
    r.w.stop_engines();
    edit_activity(&r, |v| v[0]["raw"] = Value::Null);
    reopen(&mut r);
    r.unlands();
    let b = ok(r.w.call("wallet.balance", &json!({})));
    assert_eq!(b["spendable_goose"], "10", "{b}");
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.25"})));
    assert_eq!(r.statuses(), ["in block 5000", "on its way"]);
    assert_eq!(last_number(&r), "0");
}

#[test]
fn a_send_an_older_pool_lost_holds_its_number_for_2880_blocks_at_most() {
    // an older pool (no look by id) never says that the send's block was replaced: the line and its bytes stay
    let r = rig("quote-older-pool");
    let to = Keys::from_secret(&[1u8; 32]).address();
    let spendable = || ok(r.w.call("wallet.balance", &json!({})))["spendable_goose"].as_str().unwrap().to_string();
    r.lands(5000);
    r.w.tick();
    r.unlands();
    *r.pool.tx.lock().unwrap() = Tx::NoCall;
    r.pool.height.store(5000 + DEEP - 1, Ordering::SeqCst);
    r.w.tick();
    let left = 10 * r.p.coin - r.p.coin / 2 - r.p.min_fee;
    assert_eq!(spendable(), goose_wallet::send::show_amount(left, r.p.coin), "its block may only be out of sight");
    r.block();
    r.w.tick();
    assert!(r.raw_kept(), "nothing told the wallet to let its bytes go");
    assert_eq!(spendable(), "10");
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.25"})));
    assert_eq!(r.statuses(), ["in block 5000", "on its way"]);
    assert_eq!(last_number(&r), "0");
}

#[test]
fn another_wallets_sends_in_the_same_folder_take_nothing_from_the_open_wallet() {
    // the first wallet's send is in a block, or still on its way; then its key file is moved aside by hand and
    // another wallet is made in the same folder, beside the same activity.json
    for was in ["in block 5000", "on its way"] {
        let mut r = rig("quote-other-wallet");
        let show = |units: u64| goose_wallet::send::show_amount(units, r.p.coin);
        let to = Keys::from_secret(&[1u8; 32]).address();
        let most = show(10 * r.p.coin - r.p.min_fee);
        let left = show(10 * r.p.coin - r.p.coin / 4 - r.p.min_fee);
        if was != "on its way" {
            r.lands(5000);
            r.w.tick();
            r.unlands(); // the other wallet's account: 10 GOOSE, and no number used
        }
        assert_eq!(r.statuses(), [was]);
        assert!(r.raw_kept(), "{was}");
        r.w.stop_engines();
        std::fs::rename(r.tmp.join("w/wallet.key"), r.tmp.join("first.key")).unwrap();
        r.w = open(&r.tmp.join("w"), r.genesis, &r.pool.url);
        ok(r.w.call("wallet.create", &json!({"password": null, "passphrase": null})));
        assert_eq!(r.statuses(), [was], "the list is still the folder's");
        let b = ok(r.w.call("wallet.balance", &json!({})));
        assert_eq!(b["spendable_goose"], b["balance_goose"], "{was}: {b}");
        let q = ok(r.w.call("wallet.quote", &json!({"to": to, "amount": most})));
        assert_eq!(q["enough"], Value::Bool(true), "{was}: {q}");
        ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.25"})));
        assert_eq!(last_number(&r), "0", "{was}: its first send");
        // its own send counts
        let b = ok(r.w.call("wallet.balance", &json!({})));
        assert_eq!(b["spendable_goose"], left.as_str(), "{was}: {b}");
        ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.25"})));
        assert_eq!(last_number(&r), "1", "{was}: its second send");
    }
}

/// The number of the newest line in the activity file.
fn last_number(r: &Rig) -> String {
    let v: Value = serde_json::from_slice(&std::fs::read(r.tmp.join("w/activity.json")).unwrap()).unwrap();
    v["items"].as_array().unwrap().last().unwrap()["nonce"].as_str().unwrap().to_string()
}

#[test]
fn a_block_that_does_not_check_out_does_not_cost_a_received_line() {
    let r = rig("scan-spliced-receipts");
    let start = r.pool.height.load(Ordering::SeqCst);
    let empty = |h: u64| block_with(&r.p, h, [7; 32], &[]);
    {
        let mut b = r.pool.blocks.lock().unwrap();
        for h in start.saturating_sub(110)..=start + 45 {
            b.insert(h, empty(h));
        }
        // one block of an older pool holds other sends than its header names
        let other = block_with(&r.p, start + 1, [7; 32], &[(3, 100)]);
        b.insert(start + 1, spliced(&r.p, &empty(start + 1), &other));
    }
    *r.pool.tx.lock().unwrap() = Tx::NoCall;
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(r.p.coin / 2 + r.p.min_fee, Ordering::SeqCst);
    for k in 1..=40 {
        r.block();
        if k == 3 || k == 25 {
            r.pool.balance.fetch_add(100, Ordering::SeqCst);
        }
        r.w.tick();
    }
    assert_eq!(r.received_lines(), 2);
}

#[test]
fn an_older_pools_look_ends_at_the_first_block_of_a_short_chain() {
    let r = rig("scan-genesis");
    *r.pool.tx.lock().unwrap() = Tx::NoCall;
    {
        let mut b = r.pool.blocks.lock().unwrap();
        for h in 1..=8 {
            b.insert(h, block_with(&r.p, h, [7; 32], &[]));
        }
        // a node answers the genesis as a header with no body behind it
        let first = block_with(&r.p, 0, [7; 32], &[]);
        b.insert(0, first[..r.p.header_len() * 2].to_string());
    }
    r.pool.height.store(2, Ordering::SeqCst);
    r.w.tick();
    // another copy of the wallet used the send's number: the send is in no block
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(r.p.coin / 2 + r.p.min_fee, Ordering::SeqCst);
    let mut asked = vec![];
    for k in 1..=6 {
        r.block();
        if k == 2 {
            r.pool.balance.fetch_add(100, Ordering::SeqCst);
        }
        r.w.tick();
        asked.push(r.pool.blocks_asked.load(Ordering::SeqCst));
    }
    assert_eq!(r.received_lines(), 1, "what came in has its line");
    assert!(asked[0] > 0);
    assert_eq!(asked[2], asked[5], "no more block requests after the third look: {asked:?}");
}

/// The wallet reads the chain from a node that is still syncing (its own, just turned on, or a pool that started
/// again): the tip is at `h` and as old as that, and the account has nothing there yet.
fn syncing(r: &Rig, h: u64) {
    r.pool.height.store(h, Ordering::SeqCst);
    r.pool.tip_age.store((5000 - h) * r.p.block_time, Ordering::SeqCst);
    r.pool.balance.store(0, Ordering::SeqCst);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_FUNDS"});
}

/// It has caught up to `tip`, where the account held `balance` before the send landed in block `at`.
fn caught_up(r: &Rig, balance: u64, tip: u64, at: u64) {
    r.pool.balance.store(balance, Ordering::SeqCst);
    r.lands(at);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    r.pool.tip_age.store(0, Ordering::SeqCst);
    r.pool.height.store(tip, Ordering::SeqCst);
}

/// One tick in which the sends on their way are offered again.
fn offered(r: &Rig) {
    r.w.offer_sends_again_now();
    r.w.tick();
}

#[test]
fn a_node_below_the_last_look_refuses_nothing_and_the_send_lands() {
    // a first send: the wallet has no block of its own sends to go by. In one run, and closed and opened mid-sync
    for (name, again) in [("below-look", false), ("below-look-again", true)] {
        let mut r = rig(name);
        let balance = r.pool.balance.load(Ordering::SeqCst);
        syncing(&r, 0);
        offered(&r);
        assert_eq!(r.status(), "on its way", "{name}");
        if again {
            reopen(&mut r);
        }
        for h in [10, 2000, 4999] {
            syncing(&r, h);
            offered(&r);
            assert_eq!(r.status(), "on its way", "{name}: at {h}");
        }
        assert!(r.raw_kept(), "{name}: its signed bytes are kept");
        assert!(!r.events().contains(&"refused".to_string()), "{name}");
        // the send landed at the pool meanwhile; the node gets there far past its block
        caught_up(&r, balance, 5200, 5001);
        offered(&r);
        assert_eq!(r.status(), "in block 5001", "{name}");
        assert_eq!(r.received_lines(), 0, "{name}");
    }
}

#[test]
fn a_node_between_the_last_send_that_landed_and_the_last_look_refuses_nothing() {
    // number 0 landed in block 5001; another copy of the wallet used number 1 and money came in, both by block
    // 5021; number 2 is on its way
    let r = rig("between");
    r.lands(5001);
    r.block();
    r.w.tick();
    assert_eq!(r.status(), "in block 5001");
    r.pool.height.store(5021, Ordering::SeqCst);
    r.pool.nonce.store(2, Ordering::SeqCst);
    r.pool.balance.fetch_add(50 * r.p.coin, Ordering::SeqCst);
    r.w.tick();
    r.pool.tx_for.lock().unwrap().insert(r.id.clone(), Tx::Mined(5001));
    *r.pool.tx.lock().unwrap() = Tx::Unknown;
    let to = Keys::from_secret(&[3u8; 32]).address();
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "40"})));
    assert!(!r.raw_of(2).is_empty());
    // a node past the first send's block that has neither the other copy's send nor the money
    r.pool.height.store(5005, Ordering::SeqCst);
    r.pool.nonce.store(1, Ordering::SeqCst);
    r.pool.balance.fetch_sub(50 * r.p.coin, Ordering::SeqCst);
    for code in ["E_TX_FUNDS", "E_TX_NONCE"] {
        *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": code});
        offered(&r);
        assert_eq!(r.statuses(), ["in block 5001", "on its way"], "{code}");
    }
    assert!(!r.events().contains(&"refused".to_string()));
}

#[test]
fn a_node_that_has_come_as_far_as_the_last_look_refuses_a_send() {
    for (name, again) in [("level", false), ("level-again", true)] {
        let mut r = rig(name);
        syncing(&r, 4000);
        offered(&r);
        assert_eq!(r.status(), "on its way", "{name}");
        if again {
            reopen(&mut r);
        }
        syncing(&r, 5000); // the block of the last look, and the money is not there
        offered(&r);
        assert_eq!(r.status(), "refused (E_TX_FUNDS)", "{name}");
        assert!(r.events().contains(&"refused".to_string()), "{name}");
        // its number is free for the next send, once there is money again
        *r.pool.post.lock().unwrap() = json!({"ok": true});
        let to = Keys::from_secret(&[3u8; 32]).address();
        r.pool.balance.store(10 * r.p.coin, Ordering::SeqCst);
        ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.1"})));
        assert_eq!(last_number(&r), "0", "{name}");
    }
}

#[test]
fn a_last_look_that_the_chain_cannot_reach_does_not_keep_a_send_from_being_refused() {
    // a wrong height from a pool, kept in the file: a node at the tip still refuses the send
    let mut r = rig("unreached-look");
    r.w.stop_engines();
    let path = r.tmp.join("w/activity.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["seen"]["height"] = json!("900000");
    std::fs::write(&path, v.to_string()).unwrap();
    reopen(&mut r);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_FUNDS"});
    r.block();
    offered(&r);
    assert_eq!(r.status(), "refused (E_TX_FUNDS)");
}

#[test]
fn a_refused_first_send_is_not_asked_about_at_a_node_below_the_last_look() {
    // refused by a node that had come far enough; the wallet is opened again on one that is syncing
    let mut r = rig("recheck-below");
    let balance = r.pool.balance.load(Ordering::SeqCst);
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_FUNDS"});
    offered(&r);
    assert_eq!(r.status(), "refused (E_TX_FUNDS)");
    reopen(&mut r);
    let asked = asks_for(&r, &r.id);
    for h in [1000, 1100, 1200, 1300, 4999] {
        syncing(&r, h);
        r.w.tick();
    }
    assert_eq!(asks_for(&r, &r.id), asked, "nothing is asked of a node that is behind");
    // the time in which it is asked about starts once the node is there: it landed after all
    caught_up(&r, balance, 5200, 5001);
    r.w.tick();
    assert_eq!(r.status(), "in block 5001");
}

#[test]
fn a_switch_to_the_own_node_in_the_middle_of_a_look_refuses_nothing() {
    let r = rig("switch-mid");
    // the account is read, then the send lands and the person turns on "Run my own node", which starts empty: the
    // look goes on with the pool alone, and does not ask the new node where the send is
    let (nonce, tx, height, w) = (r.pool.nonce.clone(), r.pool.tx.clone(), r.pool.height.clone(), r.w.clone());
    *r.pool.meanwhile.lock().unwrap() = Some(Box::new(move || {
        nonce.store(1, Ordering::SeqCst);
        height.store(5001, Ordering::SeqCst);
        *tx.lock().unwrap() = Tx::Mined(5000);
        ok(w.call("settings.set", &json!({"own_node": true})));
    }));
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    offered(&r);
    assert!(r.pool.meanwhile.lock().unwrap().is_none(), "the switch came in the middle of the tick");
    assert_eq!(r.w.call("settings.get", &json!({}))["own_node"], Value::Bool(true));
    assert_eq!(r.status(), "on its way");
    assert!(!r.events().contains(&"refused".to_string()));
}

#[test]
fn a_node_that_does_not_have_the_last_sends_yet_gets_no_send_with_a_used_number() {
    let mut r = rig("used-number");
    let to = Keys::from_secret(&[3u8; 32]).address();
    // number 0 landed long ago: its signed bytes are let go, so it holds no number by itself
    r.lands(5000);
    r.w.tick();
    r.pool.height.store(5000 + DEEP, Ordering::SeqCst);
    r.w.tick();
    assert!(!r.raw_kept());
    let posted = r.pool.posts.lock().unwrap().len();
    // a node with an older copy of the chain, before that send, and with GOOSE enough: before the first look at it
    // (the wallet was opened on it) and after
    r.unlands();
    r.pool.height.store(4000, Ordering::SeqCst);
    r.pool.tip_age.store((1000 + DEEP) * r.p.block_time, Ordering::SeqCst);
    reopen(&mut r);
    for looked in [false, true] {
        if looked {
            r.w.tick();
        }
        let e = r.w.call("wallet.send", &json!({"to": to, "amount": "0.7"}));
        assert_eq!(e["ok"], Value::Bool(false), "looked {looked}: {e}");
        assert!(e.to_string().contains("still catching up"), "looked {looked}: {e}");
    }
    assert_eq!(r.statuses(), ["in block 5000"], "nothing is written down");
    assert_eq!(r.pool.posts.lock().unwrap().len(), posted, "and nothing goes out");
    // it is still behind, but has the wallet's last send: a send goes out with the next number
    r.lands(5000);
    r.pool.height.store(5010, Ordering::SeqCst);
    r.pool.tip_age.store((DEEP - 10) * r.p.block_time, Ordering::SeqCst);
    r.w.tick();
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.7"})));
    assert_eq!(last_number(&r), "1");
}

#[test]
fn a_node_that_catches_up_while_a_send_is_made_gets_no_send_with_a_used_number() {
    let mut r = rig("used-number-race");
    r.lands(5000);
    r.w.tick();
    r.pool.height.store(5000 + DEEP, Ordering::SeqCst);
    r.w.tick(); // the send's signed bytes are let go: it holds no number by itself
    r.unlands();
    r.pool.height.store(4000, Ordering::SeqCst);
    r.pool.tip_age.store((1000 + DEEP) * r.p.block_time, Ordering::SeqCst);
    reopen(&mut r);
    // the node has caught up right after it gave the account from before that send
    let (nonce, height, age) = (r.pool.nonce.clone(), r.pool.height.clone(), r.pool.tip_age.clone());
    *r.pool.meanwhile.lock().unwrap() = Some(Box::new(move || {
        nonce.store(1, Ordering::SeqCst);
        height.store(5001 + DEEP, Ordering::SeqCst);
        age.store(0, Ordering::SeqCst);
    }));
    let to = Keys::from_secret(&[3u8; 32]).address();
    let e = r.w.call("wallet.send", &json!({"to": to, "amount": "0.7"}));
    assert!(e.to_string().contains("still catching up"), "{e}");
    assert_eq!(r.statuses(), ["in block 5000"], "nothing is written down");
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.7"})));
    assert_eq!(last_number(&r), "1");
}

#[test]
fn a_number_that_is_free_again_at_the_tip_is_used_again() {
    // the block of the last send was replaced, and the wallet was closed until its bytes were let go: a node at the
    // tip says the number is free, and that is no node that is behind
    let r = rig("free-number");
    r.lands(5000);
    r.w.tick();
    r.pool.height.store(5000 + DEEP, Ordering::SeqCst);
    r.w.tick();
    r.unlands();
    r.block();
    r.w.tick();
    let to = Keys::from_secret(&[3u8; 32]).address();
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.7"})));
    assert_eq!(last_number(&r), "0");
}

// ---- saved mining totals ----

impl Rig {
    /// `all.mining` and `week.mining` of wallet.activity are both this many base units.
    fn mined_is(&self, n: u64) {
        let a = ok(self.w.call("wallet.activity", &json!({})));
        let want = goose_wallet::send::show_amount(n, self.p.coin);
        assert_eq!((&a["totals"]["all"]["mining"], &a["totals"]["week"]["mining"]), (&json!(want), &json!(want)), "{a}");
    }
}

#[test]
fn a_replaced_block_is_not_in_the_totals_and_returns_once() {
    let mut r = rig_at("totals-replaced", false, 100);
    r.mined_is(0);
    r.income_at(101, 1050, "mined", 0);
    r.mined_is(50);
    r.income_at(101, 1000, "fork", 0);
    r.mined_is(0);
    reopen(&mut r);
    r.w.tick();
    r.mined_is(0);
    r.income_at(102, 1050, "payout", 0); // the money is back: no new line
    r.income_is(&[("mined", 50)]);
    r.mined_is(50);
}

#[test]
fn mining_after_a_debt_has_lapsed_counts_once() {
    let r = rig_at("totals-lapsed", false, 100);
    r.income_at(101, 1050, "mined", 0);
    r.income_at(101, 1000, "fork", 0);
    r.income_at(201, 1000, "plain", 0);
    r.income_at(202, 1050, "mined", 0); // "received": it stands for the old line
    r.income_is(&[("mined", 50), ("received", 50)]);
    r.mined_is(50);
    r.income_at(203, 1100, "mined", 0);
    r.mined_is(100);
}

/// A node that still syncs shows old mining as new: its lines are written, but they are not in the totals.
#[test]
fn mining_seen_at_an_old_tip_is_not_in_the_totals() {
    let r = rig_at("totals-old-tip", false, 100);
    r.pool.tip_age.store(90_000, Ordering::SeqCst);
    r.income_at(101, 1050, "mined", 0);
    r.mined_is(0);
    r.pool.tip_age.store(0, Ordering::SeqCst);
    r.income_at(102, 1100, "mined", 0); // from the old tip on: still not known how old
    r.mined_is(0);
    r.income_at(103, 1150, "mined", 0);
    r.mined_is(50);
    // a tip of two hours ago may be yesterday's: what comes after it is not today's
    r.pool.tip_age.store(7_200, Ordering::SeqCst);
    r.income_at(104, 1200, "mined", 0);
    r.income_at(105, 1250, "mined", 0);
    r.income_is(&[("mined", 50); 5]);
    r.mined_is(150);
    let a = ok(r.w.call("wallet.activity", &json!({})));
    assert_ne!(a["totals"]["today"]["mining"], a["totals"]["all"]["mining"]);
}

#[test]
fn a_drip_is_in_the_totals_beside_mining() {
    let r = rig_at("totals-drip", false, 100);
    r.vesting(Some(1000));
    r.income_at(101, 1050, "mined", 0);
    r.vesting(Some(970));
    r.income_at(102, 1080, "plain", 0);
    r.income_is(&[("mined", 50), ("pool", 30)]);
    r.mined_is(50);
    let a = ok(r.w.call("wallet.activity", &json!({})));
    assert_eq!(a["totals"]["all"]["pool"], json!(goose_wallet::send::show_amount(30, r.p.coin)));
}

#[test]
fn a_payout_of_a_restart_is_in_the_totals() {
    let mut r = rig_at("totals-closed", false, 100);
    r.income_at(101, 1050, "mined", 0);
    r.income_tip(102, 1100, "payout", 0);
    reopen(&mut r);
    r.w.tick();
    r.income_is(&[("mined", 50), ("payout", 50)]);
    r.mined_is(100);
}
