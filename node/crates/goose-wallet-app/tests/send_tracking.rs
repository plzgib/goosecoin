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
        skip: Arc::new(AtomicU64::new(0)),
        lose: Arc::new(AtomicU64::new(0)),
        posts: Arc::new(Mutex::new(vec![])),
        post_for: Arc::new(Mutex::new(Default::default())),
        blocks_asked: Arc::new(AtomicU64::new(0)),
        tx_for: Arc::new(Mutex::new(Default::default())),
        asked_ids: Arc::new(Mutex::new(vec![])),
        drips: Arc::new(Mutex::new(Default::default())),
        blocks: Arc::new(Mutex::new(Default::default())),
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
    let blocks = f.blocks.clone();
    let (tx_for, asked_ids) = (f.tx_for.clone(), f.asked_ids.clone());
    let (tip_id, skip, lose, posts, blocks_asked) = (
        f.tip_id.clone(),
        f.skip.clone(),
        f.lose.clone(),
        f.posts.clone(),
        f.blocks_asked.clone(),
    );
    let chain = goose_rules::codec::to_hex(&p.chain_id());
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let post_for = post_for.clone();
            let drips = drips.clone();
            let blocks = blocks.clone();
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
                    answer(
                        s,
                        200,
                        &json!({"ok": true, "chain_id": chain, "height": tip.to_string(), "time": now().to_string(),
                                "tip": format!("{:064x}", tip_id.load(Ordering::SeqCst))}),
                    );
                } else if t.starts_with("/api/account") {
                    let mut a = json!({"ok": true, "balance": balance.load(Ordering::SeqCst).to_string(), "nonce": nonce.load(Ordering::SeqCst).to_string()});
                    a.as_object_mut().unwrap().extend(drips.lock().unwrap().clone());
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
                } else {
                    // /api/block: nothing there, unless the test put a block (an older pool has none)
                    blocks_asked.fetch_add(1, Ordering::SeqCst);
                    let at = t.split(['?', '&']).find_map(|kv| kv.strip_prefix("height=")?.parse::<u64>().ok());
                    if let Some(b) = at.and_then(|h| blocks.lock().unwrap().get(&h).cloned()) {
                        answer(s, 200, &json!({"ok": true, "block": b}));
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
    let tmp = std::env::temp_dir().join(format!("goose-track-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = now() as i128 - 120;
    let p = Arc::new(goose_wallet::params_for(NET, &tp(), Some(genesis)).unwrap());
    let pool = pool(&p);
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
    let r = rig("far");
    // 4,997 blocks back: a block-by-block look-back never gets there
    r.lands(3);
    r.block();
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
    // a new send takes number 0 again
    *r.pool.post.lock().unwrap() = json!({"ok": true, "status": "known"});
    ok(r.w.call("wallet.send", &json!({"to": to, "amount": "0.01"})));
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

/// A block holding these sends to `to`, as `(sender's secret byte, amount)`. The wallet reads who sent what;
/// it does not check the chain's own rules.
fn block_with(p: &Params, height: u64, prev: [u8; 32], to: [u8; 32], sends: &[(u8, u64)]) -> (String, [u8; 32]) {
    use goose_rules::codec::{Body, Header, Send, Tx, PK_LEN, SIG_LEN};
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
    let body = Body::new(vec![], vec![], txs);
    let head = Header {
        version: 1,
        height,
        prev,
        time: now(),
        target: [255; 32],
        miner: [9; 32],
        body_root: goose_rules::codec::body_root(p, &body),
        state_root: [0; 32],
        extranonce: 0,
        nonce: 0,
    };
    let hbytes = head.encode();
    let id = goose_rules::codec::block_id(p, &hbytes);
    let mut b = hbytes.to_vec();
    b.extend_from_slice(&body.encode());
    (goose_rules::codec::to_hex(&b), id)
}

#[test]
fn each_send_received_is_its_own_line_with_its_sender_and_block() {
    let r = rig("receipts");
    let me = r.w.call("app.info", &json!({}))["address"].as_str().unwrap().to_string();
    let me = goose_wallet::addr::decode(&me).unwrap();
    // two wallets send in block 5001, one more in 5002; the wallet looks once, after both
    let (b5001, id5001) = block_with(&r.p, 5001, [0; 32], me, &[(2, 100), (3, 200)]);
    let (b5002, _) = block_with(&r.p, 5002, id5001, me, &[(2, 400)]);
    r.pool.blocks.lock().unwrap().insert(5001, b5001);
    r.pool.blocks.lock().unwrap().insert(5002, b5002);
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
fn a_first_send_the_node_refuses_over_its_number_is_still_not_kept() {
    let r = rig_n("first-nonce", false);
    let to = Keys::from_secret(&[1u8; 32]).address();
    *r.pool.post.lock().unwrap() = json!({"ok": false, "status": "rejected", "code": "E_TX_NONCE"});
    let e = r.w.call("wallet.send", &json!({"to": to, "amount": "0.01"}));
    assert_eq!(e["ok"], Value::Bool(false), "{e}");
    assert!(e.to_string().contains("did not take this send"), "{e}");
    assert!(r.statuses().is_empty(), "nothing is left on its way");
}
