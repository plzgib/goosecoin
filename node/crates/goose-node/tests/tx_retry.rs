//! A node that posts its waiting transactions to a peer must not lose them when a post fails: after a
//! busy answer (429 or 503) or a failure that is not the peer saying no (502, a timeout), the payment is
//! sent again on the next poll; one transaction the peer firmly refuses (a 4xx other than 429) is not
//! posted again and does not hold back the rest. A peer whose posts keep failing is still read.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::codec::{Send, Tx};
use goose_rules::crypto;
use goose_rules::hash::{address_of, Addr, Hash};
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;

fn params() -> Arc<Params> {
    let tp = vec![
        format!("START_TARGET={START_TARGET}"),
        format!("POW_LIMIT={POW_LIMIT}"),
        "HOLD_BLOCKS=1".to_string(),
    ];
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-tx-retry-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn open(d: &Path) -> Core {
    Core::open(params(), d, None, &[], U512::ZERO, Limits::default()).unwrap()
}

fn opts(peers: Vec<String>, at: u64) -> Options {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: false,
        peers,
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: false,
        discovery: false,
        start_sync: true,
        clock_offset: at as i64 - now,
    }
}

fn mine_as(c: &mut Core, miner: Addr, now: u64) {
    let t = c.template(miner, &[], now, 0).unwrap();
    let (h, b) = (t.header.unwrap(), t.body.unwrap());
    let mut hdr = h.clone();
    hdr.extend_from_slice(&[0u8; 8]);
    let mut target = [0u8; 32];
    target.copy_from_slice(&hdr[50..82]);
    let mut nonce = 0u64;
    loop {
        hdr[186..194].copy_from_slice(&nonce.to_le_bytes());
        if pow::meets_target(&pow::pow_hash(&c.params, &hdr), &target) {
            break;
        }
        nonce += 1;
    }
    let mut blk = hdr;
    blk.extend_from_slice(&b);
    assert_eq!(c.offer_block(&None, &blk, now).unwrap().status, "accepted");
}

fn read_http(s: &mut std::net::TcpStream) -> (String, String) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end = None;
    let mut content_len = 0usize;
    loop {
        let n = s.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if header_end.is_none() {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
                for line in String::from_utf8_lossy(&buf[..pos]).lines() {
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
            }
        }
        if let Some(end) = header_end {
            if buf.len() >= end + content_len {
                break;
            }
        }
    }
    let end = header_end.unwrap_or(buf.len());
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let body = String::from_utf8_lossy(&buf[end..buf.len().min(end + content_len)]).to_string();
    (head, body)
}

fn reply_http(s: &mut std::net::TcpStream, code: u16, body: &str) {
    let _ = s.write_all(
        format!(
            "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    );
}

/// An error page, as a web proxy in front of a node answers it: not JSON.
const PAGE: &str = "<html>502 Bad Gateway</html>";

/// What the fake peer says to one post: `(http code, status word or PAGE)`, from the transaction's id.
type Policy = Box<dyn Fn(&Hash) -> (u16, &'static str) + std::marker::Send>;

/// What a run saw: the ids of the three waiting transactions, every id the peer was posted (in order,
/// whatever the answer), and how many times the peer was asked for its listed transaction.
struct Seen {
    ids: Vec<Hash>,
    posted: Vec<Hash>,
    fetched: usize,
}

/// A node holding three transactions that a peer is posted, answering by `policy`. With `list_extra`
/// the peer also lists a fourth transaction the node does not hold and serves it when asked. Runs until
/// `done(ids, posted, fetched)` holds or `settle` has passed, and a little longer, so that a post that should
/// not come again has its chance to.
fn run(name: &str, policy: Policy, list_extra: bool, done: impl Fn(&[Hash], &[Hash], usize) -> bool, settle: Duration) -> Seen {
    let d = dir(name);
    let mut c = open(&d);
    let alice = {
        let (pk, sk) = crypto::wallet_keys(&[7u8; 32]);
        (address_of(&pk), pk, sk)
    };
    let bob = address_of(&crypto::wallet_keys(&[8u8; 32]).0);
    for k in 1..=2 {
        mine_as(&mut c, alice.0, GENESIS + 30 * k);
    }
    let p = c.params.clone();
    let mut ids = Vec::new();
    // the fourth transaction is never offered to the node: only the peer knows it
    let mut extra: (Hash, Vec<u8>) = ([0u8; 32], Vec::new());
    for nonce in 0..4u64 {
        let mut s = Send {
            from: alice.0,
            to: bob,
            amount: 1000,
            fee: p.min_fee,
            nonce,
            pk: (nonce == 0).then(|| alice.1.clone()),
            sig: Vec::new(),
        };
        let mut msg = p.chain_id().to_vec();
        msg.extend_from_slice(&s.core());
        s.sig = crypto::sign(&alice.2, &msg, &p.ctx_tx, &[9u8; 32]);
        let tx = Tx::Send(s);
        if nonce == 3 {
            extra = (tx.txid(&p), tx.encode());
            continue;
        }
        let st = c.offer_tx(&None, &tx.encode(), GENESIS + 90).unwrap().status;
        assert!(matches!(st, "accepted" | "waiting"), "tx {nonce}: {st}");
        ids.push(tx.txid(&p));
    }
    assert_eq!(c.waiting_ids(10).len(), 3, "all three wait");

    let chain = goose_node::hex(&p.chain_id());
    let versions = goose_node::hex(&goose_node::net::node::versions_hash(&p));
    let (tip_h, tip_w, tip_id) = (c.tip.height, c.tip.work.to_decimal(), goose_node::hex(&c.tip.id));

    let posted: Arc<Mutex<Vec<Hash>>> = Arc::new(Mutex::new(Vec::new()));
    let posted2 = posted.clone();
    let fetched = Arc::new(AtomicUsize::new(0));
    let fetched2 = fetched.clone();
    let (extra_id, extra_raw) = extra;
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let p2 = p.clone();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let _ = l.set_nonblocking(true);
    let srv = std::thread::spawn(move || {
        while !stop2.load(Ordering::SeqCst) {
            let Ok((mut s, _)) = l.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            let _ = s.set_nonblocking(false);
            let (head, body) = read_http(&mut s);
            if head.starts_with("GET /p2p/info") {
                let b = format!(
                    "{{\"ok\":true,\"proto\":1,\"chain_id\":\"{chain}\",\"versions\":\"{versions}\",\"height\":\"{tip_h}\",\"tip\":\"{tip_id}\",\"work\":\"{tip_w}\",\"time\":\"{}\"}}",
                    GENESIS + 90
                );
                reply_http(&mut s, 200, &b);
            } else if head.starts_with("POST /p2p/tx") {
                let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                let raw = goose_rules::codec::from_hex(v["tx"].as_str().unwrap()).unwrap();
                let id = goose_rules::offer::decode_tx(&p2, tip_h, &raw).unwrap().txid(&p2);
                let mut g = posted2.lock().unwrap();
                g.push(id);
                drop(g);
                let (code, word) = policy(&id);
                let json = format!("{{\"ok\":{},\"status\":\"{word}\"}}", code == 200);
                reply_http(&mut s, code, if word == PAGE { PAGE } else { &json });
            } else if list_extra && head.starts_with("GET /p2p/waiting") {
                let b = format!("{{\"ok\":true,\"txs\":[\"{}\"],\"snapshot\":null}}", goose_node::hex(&extra_id));
                reply_http(&mut s, 200, &b);
            } else if list_extra && head.starts_with("GET /p2p/tx?id=") {
                fetched2.fetch_add(1, Ordering::SeqCst);
                let b = format!("{{\"ok\":true,\"tx\":\"{}\"}}", goose_node::hex(&extra_raw));
                reply_http(&mut s, 200, &b);
            } else {
                reply_http(&mut s, 200, "{\"ok\":true,\"txs\":[],\"snapshot\":null}");
            }
        }
    });

    let url = format!("http://127.0.0.1:{port}");
    let lim = NetLimits { sync_every: 0.05, ..NetLimits::default() };
    let n = Node::new(c, lim, opts(vec![url], GENESIS + 90), None).unwrap();
    n.start();
    let end = Instant::now() + settle;
    while Instant::now() < end && !done(&ids, &posted.lock().unwrap(), fetched.load(Ordering::SeqCst)) {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(600));
    n.stop();
    stop.store(true, Ordering::SeqCst);
    let _ = srv.join();
    let _ = std::fs::remove_dir_all(&d);
    let got = posted.lock().unwrap().clone();
    Seen { ids, posted: got, fetched: fetched.load(Ordering::SeqCst) }
}

fn count(v: &[Hash], id: &Hash) -> usize {
    v.iter().filter(|x| *x == id).count()
}

/// The first post of the first transaction gets `code`; every other post is accepted. The payment that
/// got the busy answer must be sent again (twice in all) and the two behind it once.
fn retried_after(name: &str, code: u16) {
    let first: Arc<Mutex<Option<Hash>>> = Arc::new(Mutex::new(None));
    let first2 = first.clone();
    let failed_once = AtomicBool::new(false);
    let policy: Policy = Box::new(move |id| {
        first2.lock().unwrap().get_or_insert(*id);
        if !failed_once.swap(true, Ordering::SeqCst) {
            (code, "busy")
        } else {
            (200, "accepted")
        }
    });
    let first3 = first.clone();
    let seen = run(
        name,
        policy,
        false,
        move |ids, got, _| {
            let f = *first3.lock().unwrap();
            f.is_some_and(|f| count(got, &f) >= 2) && ids.iter().all(|i| got.contains(i))
        },
        Duration::from_secs(10),
    );
    let f = first.lock().unwrap().expect("something was posted");
    assert_eq!(count(&seen.posted, &f), 2, "the payment that got the {code} answer is sent again");
    for id in seen.ids.iter().filter(|i| **i != f) {
        assert_eq!(count(&seen.posted, id), 1, "the others are posted once, after the {code} answer");
    }
}

#[test]
fn a_busy_answer_does_not_lose_the_transactions_behind_it() {
    retried_after("busy", 503);
}

#[test]
fn a_too_many_answer_is_asked_again() {
    retried_after("many", 429);
}

#[test]
fn a_bad_gateway_answer_is_asked_again() {
    // a reverse proxy in front of a restarting node answers 502, which is not a firm no
    retried_after("gateway", 502);
}

#[test]
fn a_firm_no_is_not_repeated_and_does_not_block_the_rest() {
    // whichever transaction is posted first is refused with a 400, every time
    let bad: Arc<Mutex<Option<Hash>>> = Arc::new(Mutex::new(None));
    let policy: Policy = Box::new(move |id| {
        let mut b = bad.lock().unwrap();
        if *b.get_or_insert(*id) == *id {
            (400, "bad")
        } else {
            (200, "accepted")
        }
    });
    let seen = run(
        "no",
        policy,
        false,
        |ids, got, _| ids.iter().filter(|i| got.contains(i)).count() == 3,
        Duration::from_secs(10),
    );
    for id in &seen.ids {
        assert!(seen.posted.contains(id), "the transactions after the refused one are posted");
        assert_eq!(count(&seen.posted, id), 1, "each is posted once, the refused one too");
    }
}

#[test]
fn a_payment_that_gets_an_error_page_every_time_does_not_hold_back_the_rest() {
    let bad: Arc<Mutex<Option<Hash>>> = Arc::new(Mutex::new(None));
    let policy: Policy = Box::new(move |id| match *bad.lock().unwrap().get_or_insert(*id) == *id {
        true => (502, PAGE),
        false => (200, "accepted"),
    });
    let all = |ids: &[Hash], got: &[Hash], _| ids.iter().all(|i| got.contains(i));
    let seen = run("page", policy, false, all, Duration::from_secs(5));
    for id in &seen.ids {
        assert!(seen.posted.contains(id), "every payment reaches the peer");
    }
}

#[test]
fn a_refusal_in_a_good_answer_is_not_posted_again() {
    let policy: Policy = Box::new(|_| (200, "too_cheap"));
    let seen = run(
        "cheap",
        policy,
        false,
        |ids, got, _| ids.iter().all(|i| got.contains(i)),
        Duration::from_secs(10),
    );
    for id in &seen.ids {
        assert_eq!(count(&seen.posted, id), 1, "a 200 answer with a refusal word settles the transaction");
    }
}

#[test]
fn a_peer_that_keeps_answering_busy_is_still_read() {
    // every post is answered 503, but the peer's own waiting payment is still fetched
    let policy: Policy = Box::new(|_| (503, "busy"));
    let seen = run(
        "still-read",
        policy,
        true,
        |_, got, fetched| !got.is_empty() && fetched > 0,
        Duration::from_secs(10),
    );
    assert!(!seen.posted.is_empty(), "posts were tried");
    assert!(seen.fetched > 0, "the payment the peer lists is fetched although its posts keep failing");
}
