// Receipt recovery through the wallet API and the saved Activity file.
use super::*;
use goose_rules::codec::{block_id, body_root, from_hex, to_hex, Body, Header};

const NET: &str = "goosecoin-3-test";
const START: u64 = 500_000_000;
const COST: u64 = 11_000_000;
const INCOME: u64 = 4_000_000;
const REFUSED: &str = "refused (E_TX_FUNDS)";

#[derive(Clone, Copy)]
enum Reply {
    Unknown,
    Waiting,
    Mined(u64),
    Drop,
    Http(u16),
}
use Reply::*;

struct Pool {
    height: u64,
    nonce: u64,
    balance: u64,
    reply: Reply,
    other: Reply,
    block: Option<(u64, String, String)>,
    drop_blocks: bool,
    stall_pending: bool,
    queries: usize,
    reads: usize,
}

impl Pool {
    fn answer(&mut self, path: &str, chain: &str, id: &str) -> Option<(u16, Value)> {
        let body = if path.starts_with("/api/status") {
            let tip = self
                .block
                .as_ref()
                .filter(|b| b.0 == self.height)
                .map_or_else(|| format!("{:064x}", self.height), |b| b.1.clone());
            json!({"ok":true,"chain_id":chain,"height":self.height.to_string(),"tip":tip,"time":now().to_string()})
        } else if path.starts_with("/api/account") {
            json!({"ok":true,"balance":self.balance.to_string(),"nonce":self.nonce.to_string()})
        } else if let Some(tx) = path.strip_prefix("/api/tx?id=") {
            let reply = if tx == id {
                self.queries += 1;
                self.reply
            } else {
                self.other
            };
            match reply {
                Unknown => json!({"ok":true,"status":"unknown"}),
                Waiting => json!({"ok":true,"status":"waiting"}),
                Mined(h) => json!({"ok":true,"status":"mined","height":h.to_string(),
                    "confirmations":(self.height + 1 - h).to_string()}),
                Drop => return None,
                Http(code) => {
                    let error = match code {
                        400 => "bad_request",
                        404 => "not_found",
                        _ => "busy",
                    };
                    return Some((code, json!({"ok":false,"error":error})));
                }
            }
        } else if let Some(h) = path.strip_prefix("/api/block?height=") {
            self.reads += 1;
            if self.drop_blocks {
                return None;
            }
            match &self.block {
                Some((at, _, bytes)) if at.to_string() == h => json!({"ok":true,"block":bytes}),
                _ => return Some((404, json!({"ok":false,"error":"not_found"}))),
            }
        } else {
            json!({"ok":false,"code":"not_found"})
        };
        Some((200, body))
    }
}

// Two loopback addresses allow a pool change on reopening the wallet.
struct Fixture {
    wallet: Arc<Backend>,
    pool: Arc<Mutex<Pool>>,
    urls: [String; 2],
    dir: PathBuf,
    genesis: i128,
    keys: Arc<Keys>,
    id: String,
    raw: Vec<u8>,
    stop: Arc<AtomicBool>,
    server: Option<std::thread::JoinHandle<()>>,
}

impl std::ops::Drop for Fixture {
    fn drop(&mut self) {
        self.wallet.stop_engines();
        self.stop.store(true, Ordering::Release);
        self.server.take().unwrap().join().unwrap();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

enum History {
    Single,
    Pending,
    Pair(u64),
    SameNumber,
    DeferredBatch,
    Legacy,
}

impl Fixture {
    fn open(dir: &std::path::Path, url: &str, genesis: i128, keys: &Arc<Keys>) -> Arc<Backend> {
        let wallet = Backend::open(Config {
            edition: Some(Edition::Mini),
            data: dir.into(),
            net: NET.into(),
            test_params: vec![],
            genesis_time: Some(genesis),
            peers: vec![],
            pool_url: Some(url.into()),
            allow_private_peers: true,
        })
        .unwrap();
        assert!(!wallet.take_keys(keys.clone(), Zeroizing::new(String::new()), false));
        wallet
    }

    fn new(history: History) -> Self {
        let genesis = now() as i128 - 120;
        let p = goose_wallet::params_for(NET, &[], Some(genesis)).unwrap();
        let keys = Arc::new(Keys::generate(None).unwrap());
        let first = if let History::Pair(n) = history { n } else { 0 };
        let (tx, raw) = send::build_send(&p, &keys, [88; 32], 10_000_000, 1_000_000, first).unwrap();
        let id = to_hex(&tx);
        let dir = test_dir("recheck");
        let time = now();
        let mut payment = json!({"kind":"sent","amount":"10000000","fee":"1000000","id":id,
            "nonce":first.to_string(),"status":REFUSED,"time":(time-1).to_string(),"offer_tip":"200","raw":to_hex(&raw)});
        let mut rows = vec![];
        let extra = |n: u64, nonce: u64, at: u64, status: &str| {
            json!({"kind":"sent","amount":"100",
            "fee":"1","id":format!("{n:064x}"),"nonce":nonce.to_string(),"status":status,"time":at.to_string()})
        };
        match history {
            History::Single => {}
            History::Pair(n) => {
                payment["status"] = json!("on its way");
                let (tx, raw) = send::build_send(&p, &keys, [88; 32], 10_000_000, 1_000_000, n + 1).unwrap();
                let mut second = payment.clone();
                second["nonce"] = json!((n + 1).to_string());
                second["id"] = json!(to_hex(&tx));
                second["raw"] = json!(to_hex(&raw));
                rows.push(second);
            }
            History::Pending => rows.push(extra(1, 1, time, "on its way")),
            History::SameNumber => {
                // The target is 16th at 200, then 17th when the number moves.
                rows.extend((1..=15).map(|n| extra(n, 0, time - 2, REFUSED)));
                rows.push(extra(16, 0, time, REFUSED));
            }
            History::DeferredBatch => rows.extend((1..=16).map(|n| extra(n, n, time - 2, REFUSED))),
            History::Legacy => {
                payment["refusal_check"] = json!({"until":"320","position":"7","retry":false});
            }
        }
        rows.push(payment);
        std::fs::write(
            dir.join("activity.json"),
            json!({"items":rows,"seen":null,"totals":{}}).to_string(),
        )
        .unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"start_mining":false}"#).unwrap();

        let pool = Arc::new(Mutex::new(Pool {
            height: 200,
            nonce: 0,
            balance: START,
            reply: Unknown,
            other: Unknown,
            block: None,
            drop_blocks: false,
            stall_pending: false,
            queries: 0,
            reads: 0,
        }));
        let listeners = [(); 2].map(|_| TcpListener::bind("127.0.0.1:0").unwrap());
        let urls = listeners.each_ref().map(|l| {
            l.set_nonblocking(true).unwrap();
            format!("http://{}", l.local_addr().unwrap())
        });
        let stop = Arc::new(AtomicBool::new(false));
        let halt = stop.clone();
        let remote = pool.clone();
        let target = id.clone();
        let chain = to_hex(&p.chain_id());
        let server = std::thread::spawn(move || {
            let mut stalled = Vec::new();
            while !halt.load(Ordering::Acquire) {
                let Some((mut s, _)) = listeners.iter().find_map(|l| l.accept().ok()) else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                s.set_nonblocking(false).unwrap();
                let Some((_, path, _)) = read_http(&s) else { continue };
                // EOF is an invalid answer. A timeout cuts the batch short.
                if path.starts_with("/api/tx?id=") && !path.ends_with(&target) && lock(&remote).stall_pending {
                    stalled.push(s);
                    continue;
                }
                let Some((code, body)) = lock(&remote).answer(&path, &chain, &target) else {
                    continue;
                };
                let body = body.to_string();
                let _ = write!(s, "HTTP/1.1 {code} Reply\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let wallet = Self::open(&dir, &urls[0], genesis, &keys);
        Self {
            wallet,
            pool,
            urls,
            dir,
            genesis,
            keys,
            id,
            raw,
            stop,
            server: Some(server),
        }
    }

    fn switch(&mut self) {
        self.wallet.stop_engines();
        self.wallet = Self::open(&self.dir, &self.urls[1], self.genesis, &self.keys);
        assert_eq!(self.wallet.url().unwrap(), self.urls[1]);
    }

    fn reopen(&mut self) {
        self.wallet.stop_engines();
        self.wallet = Self::open(&self.dir, &self.urls[0], self.genesis, &self.keys);
    }

    fn block(&self, height: u64, incoming: bool) {
        let p = goose_wallet::params_for(NET, &[], Some(self.genesis)).unwrap();
        let raw = if incoming {
            let payer = Keys::generate(None).unwrap();
            send::build_send(&p, &payer, self.keys.addr, INCOME, p.min_fee, 0)
                .unwrap()
                .1
        } else {
            self.raw.clone()
        };
        let tx = goose_rules::offer::decode_tx(&p, height - 1, &raw).unwrap();
        let body = Body::new(vec![([3; 32], 1)], vec![], vec![tx]);
        let header = Header {
            version: 1,
            height,
            prev: from_hex(&format!("{:064x}", height - 1)).unwrap().try_into().unwrap(),
            time: 1_790_010_000,
            target: [255; 32],
            miner: [3; 32],
            body_root: body_root(&p, &body),
            state_root: [0; 32],
            extranonce: 0,
            nonce: 0,
        };
        let mut bytes = header.encode().to_vec();
        let hash = to_hex(&block_id(&p, &bytes));
        bytes.extend(body.encode());
        lock(&self.pool).block = Some((height, hash, to_hex(&bytes)));
    }

    fn tick(&self, height: u64, used: bool, gain: u64, reply: Reply) {
        self.account_tick(height, u64::from(used), gain, reply);
    }

    fn account_tick(&self, height: u64, nonce: u64, gain: u64, reply: Reply) {
        {
            let mut pool = lock(&self.pool);
            pool.height = height;
            pool.nonce = nonce;
            pool.balance = START + gain - nonce * COST;
            pool.reply = reply;
        }
        self.wallet.tick_once();
    }

    fn expect(&self, status: &str, income: &[(&str, &str, bool)]) {
        let activity = self.wallet.call("wallet.activity", &json!({}));
        let rows = activity["items"].as_array().unwrap();
        let sent = rows.iter().find(|r| r["id"] == self.id).unwrap()["status"]
            .as_str()
            .unwrap();
        let lines: Vec<_> = rows
            .iter()
            .filter(|r| r["kind"] != "sent")
            .map(|r| {
                (
                    r["kind"].as_str().unwrap(),
                    r["amount_goose"].as_str().unwrap(),
                    r["id"].is_string(),
                )
            })
            .collect();
        let pool = lock(&self.pool);
        println!(
            "{} height={} q={} blocks={} Activity={sent} income={lines:?}",
            std::thread::current().name().unwrap(),
            pool.height,
            pool.queries,
            pool.reads
        );
        assert_eq!((sent, lines.as_slice()), (status, income));
    }

    fn start(history: History) -> Self {
        let f = Self::new(history);
        f.tick(200, false, 0, Unknown);
        f.expect(REFUSED, &[]);
        f
    }

    fn deferred(at: u64) -> Self {
        let f = Self::start(History::Single);
        f.tick(at, false, 0, Mined(at));
        f.expect(REFUSED, &[]);
        f
    }
}

#[test]
fn deadline() {
    let f = Fixture::deferred(320);
    f.tick(320, true, 0, Mined(320));
    f.expect("in block 320", &[]);
    assert_eq!(lock(&f.pool).queries, 3);
}

#[test]
fn deadline_reopen() {
    let mut f = Fixture::deferred(320);
    f.reopen();
    f.tick(320, true, 0, Mined(320));
    f.expect("in block 320", &[]);
    assert_eq!(lock(&f.pool).queries, 3);
}

#[test]
fn jump() {
    let f = Fixture::deferred(319);
    f.tick(321, true, 0, Mined(319));
    f.expect("in block 319", &[]);
}

#[test]
fn waiting() {
    let f = Fixture::start(History::Single);
    f.tick(320, false, 0, Waiting);
    f.expect(REFUSED, &[]);
    f.tick(321, true, 0, Mined(321));
    f.expect("in block 321", &[]);
}

#[test]
fn jump_over_deadline() {
    let f = Fixture::start(History::Single);
    f.tick(319, false, 0, Unknown);
    f.expect(REFUSED, &[]);
    f.tick(321, true, 0, Mined(320));
    f.expect("in block 320", &[]);
}

#[test]
fn jump_drop() {
    let f = Fixture::deferred(319);
    f.tick(321, true, 0, Drop);
    f.expect(REFUSED, &[]);
    f.tick(321, true, 0, Mined(319));
    f.expect("in block 319", &[]);
    assert_eq!(lock(&f.pool).queries, 4);
}

fn failed_lookup(reply: Reply) {
    let f = Fixture::deferred(320);
    f.tick(320, true, 0, reply);
    f.expect(REFUSED, &[]);
    f.tick(320, true, 0, Mined(320));
    f.expect("in block 320", &[]);
}

#[test]
fn invalid_answer() {
    failed_lookup(Mined(180));
}

#[test]
fn busy() {
    failed_lookup(Http(503));
}

#[test]
fn limited() {
    failed_lookup(Http(429));
}

#[test]
fn two_drops() {
    let f = Fixture::start(History::Single);
    for _ in 0..2 {
        f.tick(320, true, 0, Drop);
        f.expect(REFUSED, &[]);
    }
    f.tick(320, true, 0, Mined(320));
    f.expect("in block 320", &[]);
    assert_eq!(lock(&f.pool).queries, 4);
}

#[test]
fn served_block() {
    let f = Fixture::deferred(320);
    f.block(320, false);
    f.tick(320, true, 0, Http(404));
    f.expect("in block 320", &[]);
    assert_eq!(lock(&f.pool).reads, 1);
}

#[test]
fn served_after_switch() {
    let mut f = Fixture::deferred(320);
    f.switch();
    f.block(320, false);
    f.tick(320, true, 0, Http(400));
    f.expect("in block 320", &[]);
}

fn missed_block() -> Fixture {
    let f = Fixture::deferred(320);
    f.tick(320, true, 0, Http(404));
    f.expect(REFUSED, &[]);
    f
}

#[test]
fn empty_scan() {
    let f = missed_block();
    f.tick(321, true, 0, Mined(320));
    f.expect("in block 320", &[]);
}

#[test]
fn invalid_block() {
    let f = Fixture::deferred(320);
    lock(&f.pool).block = Some((320, format!("{:064x}", 320), "00".into()));
    f.tick(320, true, 0, Http(404));
    f.expect(REFUSED, &[]);
    f.tick(321, true, 0, Mined(320));
    f.expect("in block 320", &[]);
}

#[test]
fn unused_number() {
    let f = Fixture::deferred(320);
    f.tick(320, false, 0, Http(404));
    f.expect(REFUSED, &[]);
    f.tick(321, true, 0, Mined(320));
    f.expect("in block 320", &[]);
}

#[test]
fn old_pool() {
    let f = missed_block();
    f.tick(321, true, 0, Http(404));
    f.expect(REFUSED, &[]);
    f.block(320, false);
    f.tick(322, true, 0, Http(404));
    f.expect("in block 320", &[]);
}

#[test]
fn restored_pool() {
    let mut f = missed_block();
    f.switch();
    f.tick(321, true, 0, Mined(320));
    f.expect("in block 320", &[]);
}

#[test]
fn reopen_after_scan() {
    let mut f = missed_block();
    f.reopen();
    f.tick(320, true, 0, Mined(320));
    f.expect("in block 320", &[]);
}

#[test]
fn legacy_closure() {
    let f = Fixture::new(History::Legacy);
    f.tick(321, true, 0, Mined(320));
    f.expect("in block 320", &[]);
}

#[test]
fn queue_turn() {
    let f = Fixture::new(History::DeferredBatch);
    lock(&f.pool).other = Mined(200);
    f.tick(200, false, 0, Unknown);
    f.expect(REFUSED, &[]);
    f.tick(201, true, 0, Mined(201));
    f.expect("in block 201", &[]);
}

#[test]
fn pending_drop() {
    let f = Fixture::start(History::Pending);
    lock(&f.pool).other = Drop;
    for _ in 0..3 {
        f.tick(201, true, 0, Mined(201));
    }
    f.expect("in block 201", &[]);
}

#[test]
fn pending_timeout() {
    let f = Fixture::start(History::Pending);
    lock(&f.pool).stall_pending = true;
    f.tick(201, true, 0, Mined(201));
    f.expect(REFUSED, &[]);
    f.tick(201, true, 0, Mined(201));
    f.expect("in block 201", &[]);
}

const NAMED: &[(&str, &str, bool)] = &[("received", "0.04", true)];
const BALANCE: &[(&str, &str, bool)] = &[("received", "0.04", false)];
const CLOSED: &[(&str, &str, bool)] = &[("closed", "0.04", false)];

#[test]
fn next_batch() {
    let f = Fixture::start(History::SameNumber);
    lock(&f.pool).drop_blocks = true;
    f.tick(201, true, INCOME, Mined(201));
    f.expect(REFUSED, &[]);
    f.tick(201, true, INCOME, Mined(201));
    f.expect("in block 201", BALANCE);
    f.tick(202, true, INCOME, Mined(201));
    f.expect("in block 201", BALANCE);
}

fn outage(reply: Reply, drop_blocks: bool) {
    let f = Fixture::deferred(310);
    f.block(311, true);
    lock(&f.pool).drop_blocks = drop_blocks;
    f.tick(311, true, INCOME, reply);
    f.expect(REFUSED, &[]);
    lock(&f.pool).drop_blocks = false;
    f.tick(311, true, INCOME, Mined(310));
    f.expect("in block 310", NAMED);
    f.tick(312, true, INCOME, Mined(310));
    f.expect("in block 310", NAMED);
}

#[test]
fn dropped_block() {
    outage(Http(404), true);
}

#[test]
fn dropped_lookup() {
    outage(Drop, true);
}

#[test]
fn no_early_income() {
    outage(Drop, false);
}

#[test]
fn mixed_routes() {
    let f = Fixture::start(History::Pending);
    f.tick(310, false, 0, Mined(310));
    f.expect(REFUSED, &[]);
    f.block(311, true);
    f.tick(311, true, INCOME, Http(404));
    f.expect(REFUSED, &[]);
    f.tick(311, true, INCOME, Mined(310));
    f.expect("in block 310", NAMED);
}

fn absorbed() -> Fixture {
    let f = Fixture::start(History::Single);
    f.tick(310, true, 0, Http(404));
    f.expect(REFUSED, &[]);
    f
}

#[test]
fn reopen_after_absorbed() {
    let mut f = absorbed();
    f.reopen();
    f.tick(311, true, INCOME, Mined(310));
    f.expect("in block 310", CLOSED);
}

// A partial look can undo one send or find another without moving the saved account number.
fn reopen_held(f: &mut Fixture, nonce: u64, delta: i128) {
    let state = |f: &Fixture| {
        let i = lock(&f.wallet.inner);
        let seen = i.activity.seen.as_ref().unwrap();
        let send = i.activity.items.iter().find(|x| x.id.as_ref() == Some(&f.id)).unwrap();
        (seen.nonce, seen.pending_balance, send.absorbed)
    };
    let (saved, pending, absorbed) = state(f);
    assert_eq!((saved, pending.nonce_delta, pending.out), (nonce, delta, delta * i128::from(COST)));
    f.reopen();
    let (number, adjustment, restored) = state(f);
    assert_eq!((number, adjustment), (saved, pending));
    println!("saved nonce={saved} {pending:?} absorbed={absorbed} reopened={restored}");
}

fn replaced_with_other(other: Reply, twice: bool) {
    let mut f = Fixture::new(History::Pair(0));
    f.tick(200, false, 0, Unknown);
    f.tick(201, true, 0, Mined(201));
    f.expect("in block 201", &[]);
    lock(&f.pool).other = other;
    f.tick(202, false, 0, Unknown);
    f.expect("on its way", &[]);
    reopen_held(&mut f, 1, -1);
    if twice {
        lock(&f.wallet.inner).activity.save(&f.dir).unwrap();
        reopen_held(&mut f, 1, -1);
    }
    lock(&f.pool).other = Unknown;
    f.tick(204, true, INCOME, Mined(203));
    f.expect("in block 203", CLOSED);
    f.reopen();
    f.tick(207, true, INCOME, Mined(203));
    f.expect("in block 203", CLOSED);
}

#[test]
fn row_i_drop() {
    replaced_with_other(Drop, false);
}

#[test]
fn row_i_busy() {
    replaced_with_other(Http(503), false);
}

#[test]
fn row_i_two_reopens() {
    replaced_with_other(Http(503), true);
}

#[test]
fn row_i_lower_tip() {
    let mut f = Fixture::start(History::Single);
    f.tick(210, true, 0, Mined(210));
    f.tick(212, true, 0, Mined(210));
    f.expect("in block 210", &[]);
    f.tick(211, false, 0, Unknown);
    f.expect("on its way", &[]);
    reopen_held(&mut f, 1, -1);
    f.tick(215, true, INCOME, Mined(212));
    f.expect("in block 212", CLOSED);
}

fn expect_other(f: &Fixture, status: &str) {
    let activity = f.wallet.call("wallet.activity", &json!({}));
    let other = activity["items"].as_array().unwrap().iter()
        .find(|x| x["kind"] == "sent" && x["id"] != f.id).unwrap();
    assert_eq!(other["status"], status);
}

#[test]
fn row_i_only_zero_undone() {
    let mut f = Fixture::new(History::Pair(0));
    f.tick(200, false, 0, Unknown);
    lock(&f.pool).other = Mined(202);
    f.account_tick(202, 2, 0, Mined(201));
    f.expect("in block 201", &[]);
    expect_other(&f, "in block 202");
    // Both blocks replaced, but only payment 0 is known to be out.
    lock(&f.pool).other = Http(503);
    f.tick(202, false, 0, Unknown);
    f.expect("on its way", &[]);
    expect_other(&f, "in block 202");
    reopen_held(&mut f, 2, -1);
    lock(&f.pool).other = Mined(204);
    f.account_tick(205, 2, INCOME, Mined(203));
    expect_other(&f, "in block 204");
    f.expect("in block 203", CLOSED);
}

#[test]
fn row_i_only_two_found() {
    let mut f = Fixture::new(History::Pair(1));
    f.tick(200, true, 0, Unknown);
    // Both sends landed, but only payment 2 is known to be in.
    lock(&f.pool).other = Mined(202);
    f.account_tick(202, 3, 0, Http(503));
    f.expect("on its way", &[]);
    expect_other(&f, "in block 202");
    reopen_held(&mut f, 1, 1);
    f.account_tick(203, 3, INCOME, Mined(201));
    expect_other(&f, "in block 202");
    f.expect("in block 201", CLOSED);
}

fn waiting_for_lookup() -> Fixture {
    let f = Fixture::deferred(310);
    lock(&f.pool).drop_blocks = true;
    f.tick(311, true, INCOME, Drop);
    f.expect(REFUSED, &[]);
    lock(&f.pool).drop_blocks = false;
    f
}

#[test]
fn catch_up() {
    let f = waiting_for_lookup();
    f.tick(309, false, 0, Unknown);
    f.expect(REFUSED, &[]);
    f.tick(311, true, INCOME, Mined(310));
    f.expect("in block 310", BALANCE);
}

#[test]
fn restart_during_wait() {
    let mut f = waiting_for_lookup();
    f.reopen();
    f.tick(311, true, INCOME, Mined(310));
    f.expect("in block 310", CLOSED);
}

#[test]
fn lag_after_absorbed() {
    let f = absorbed();
    f.tick(309, false, 0, Unknown);
    f.expect(REFUSED, &[]);
    f.tick(311, true, INCOME, Mined(310));
    f.expect("in block 310", BALANCE);
}

#[test]
fn paused_batch() {
    let f = Fixture::new(History::DeferredBatch);
    lock(&f.pool).other = Mined(200);
    f.tick(200, false, 0, Unknown);
    lock(&f.pool).other = Http(404);
    for height in 201..=203 {
        f.tick(height, false, 0, Unknown);
        f.expect(REFUSED, &[]);
    }
    for height in 204..=205 {
        f.tick(height, true, 0, Mined(204));
    }
    f.expect("in block 204", &[]);
}

#[test]
fn other_busy() {
    let f = Fixture::start(History::Pending);
    f.tick(310, false, 0, Mined(310));
    f.expect(REFUSED, &[]);
    lock(&f.pool).other = Http(503);
    f.tick(311, true, 0, Mined(310));
    f.expect("in block 310", &[]);
}
