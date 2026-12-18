//! Regression test: `wallet.quote` and `wallet.balance` subtract unconfirmed `OnItsWay` sends
//! from spendable balance without double-counting sends whose nonce already landed on chain.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_rules::bigint::U512;
use goose_rules::hash::Addr;
use goose_rules::pow;
use goose_wallet_app::backend::{Backend, Config, Edition};

const NET: &str = "goosecoin-3-test";
const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;

fn test_params() -> Vec<String> {
    vec![
        format!("START_TARGET={START_TARGET}"),
        format!("POW_LIMIT={POW_LIMIT}"),
        "HOLD_BLOCKS=1".into(),
    ]
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-quote-pending-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mine_on(core: &mut Core, miner: Addr, now: u64) {
    let t = core.template(miner, &[], now, 0).unwrap();
    let (h, b) = (t.header.unwrap(), t.body.unwrap());
    let mut hdr = h.clone();
    hdr.extend_from_slice(&[0u8; 8]);
    let mut target = [0u8; 32];
    target.copy_from_slice(&hdr[50..82]);
    let mut nonce = 0u64;
    loop {
        hdr[186..194].copy_from_slice(&nonce.to_le_bytes());
        if pow::meets_target(&pow::pow_hash(&core.params, &hdr), &target) {
            break;
        }
        nonce += 1;
    }
    let mut blk = hdr;
    blk.extend_from_slice(&b);
    assert_eq!(core.offer_block(&None, &blk, now).unwrap().status, "accepted");
}

fn quiet(b: Arc<Backend>) -> Arc<Backend> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

#[test]
fn quote_and_balance_account_for_pending_sends_without_double_counting() {
    let dn = dir("node");
    let dw = dir("wallet");

    // 1. Create wallet first to learn its address
    let b = quiet(
        Backend::open(Config {
            edition: Some(Edition::Mini),
            data: dw.clone(),
            net: NET.into(),
            test_params: test_params(),
            genesis_time: Some(GENESIS as i128),
            peers: vec![],
            pool_url: Some("http://127.0.0.1:9".into()),
            allow_private_peers: true,
        })
        .unwrap(),
    );
    let w = b.call("wallet.create", &json!({"password": null, "passphrase": null}));
    assert_eq!(w["ok"], Value::Bool(true), "{w}");
    let addr_str = w["address"].as_str().unwrap().to_string();
    let addr = goose_wallet::addr::decode(&addr_str).unwrap();
    b.close();
    drop(b);

    // 2. Start a real node with 2 mined blocks paying this wallet (HOLD_BLOCKS=1 -> block 1 spendable!)
    let p = Arc::new(goose_wallet::params_for(NET, &test_params(), Some(GENESIS as i128)).unwrap());
    let mut core = Core::open(p.clone(), &dn, None, &[], U512::ZERO, Limits::default()).unwrap();
    mine_on(&mut core, addr, GENESIS + 30);
    mine_on(&mut core, addr, GENESIS + 60);
    let bal_base = core.tip.state.balance(&addr);
    assert!(bal_base > 0, "wallet must have spendable balance");
    let now_wall = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let node = Node::new(
        core,
        NetLimits::default(),
        Options {
            host: "127.0.0.1".into(),
            port: 0,
            public: true,
            peers: vec![],
            proxies: vec![],
            allow_private: true,
            origins: vec![],
            alone: true,
            discovery: false,
            start_sync: false,
            clock_offset: (GENESIS + 65) as i64 - now_wall,
        },
        Some(&dn),
    )
    .unwrap();
    node.start();
    let node_url = format!("http://127.0.0.1:{}", node.port());

    // 3. Reopen Mini wallet pointing at our node and unlock
    let b = quiet(
        Backend::open(Config {
            edition: Some(Edition::Mini),
            data: dw.clone(),
            net: NET.into(),
            test_params: test_params(),
            genesis_time: Some(GENESIS as i128),
            peers: vec![],
            pool_url: Some(node_url),
            allow_private_peers: true,
        })
        .unwrap(),
    );
    assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], Value::Bool(true));

    let recipient = goose_wallet::keys::Keys::from_secret(&[0x77u8; 32]).address();
    let send_amt = bal_base * 3 / 4;
    let send_str = goose_wallet::send::show_amount(send_amt, p.coin);

    // Send 75% of balance -> stays OnItsWay in mempool (not mined yet)
    let sent = b.call("wallet.send", &json!({"to": recipient, "amount": send_str}));
    assert_eq!(sent["ok"], Value::Bool(true), "{sent}");
    assert_eq!(sent["status"], "on its way");

    // Balance reports exact pending_out_goose (amount + fee) and reduced spendable_goose
    let bal = b.call("wallet.balance", &json!({}));
    assert_eq!(bal["ok"], Value::Bool(true), "{bal}");
    let expected_pending = send_amt + p.min_fee;
    let expected_spendable = bal_base - expected_pending;
    assert_eq!(
        bal["pending_out_goose"].as_str(),
        Some(goose_wallet::send::show_amount(expected_pending, p.coin).as_str()),
        "pending_out_goose must equal amount + fee: {bal}"
    );
    assert_eq!(
        bal["spendable_goose"].as_str(),
        Some(goose_wallet::send::show_amount(expected_spendable, p.coin).as_str()),
        "spendable_goose must equal balance minus pending amount + fee: {bal}"
    );

    // Quoting a second 75% send MUST return enough=false (even though confirmed chain balance still has 100%)
    let q_over = b.call("wallet.quote", &json!({"to": recipient, "amount": send_str}));
    assert_eq!(q_over["ok"], Value::Bool(true), "{q_over}");
    assert_eq!(
        q_over["enough"],
        Value::Bool(false),
        "quote must reject second send exceeding spendable balance minus pending: {q_over}"
    );
    assert!(
        q_over["why"].as_str().unwrap_or("").contains("not enough GOOSE"),
        "expected plain-English insufficient funds message: {q_over}"
    );

    // Quoting a small 10% send that fits in the remaining ~25% MUST still return enough=true!
    let small_str = goose_wallet::send::show_amount(bal_base / 10, p.coin);
    let q_ok = b.call("wallet.quote", &json!({"to": recipient, "amount": small_str}));
    assert_eq!(q_ok["ok"], Value::Bool(true), "{q_ok}");
    assert_eq!(q_ok["enough"], Value::Bool(true), "quote within remaining spendable must succeed: {q_ok}");

    // Confirm the pending send in a block on the node WITHOUT ticking the wallet tracker:
    // acc.nonce advances from 0 to 1 while activity still says OnItsWay for nonce 0.
    // wallet.balance must NOT double-count nonce 0!
    let other_miner = goose_wallet::keys::Keys::from_secret(&[0x99u8; 32]).addr;
    node.run(goose_node::net::jobs::Class::Blocks, move |core| {
        mine_on(core, other_miner, GENESIS + 95);
        Ok(())
    })
    .unwrap();
    let bal_after = b.call("wallet.balance", &json!({}));
    assert_eq!(bal_after["ok"], Value::Bool(true), "{bal_after}");
    assert_eq!(bal_after["nonce"], "1");
    assert_eq!(
        bal_after["pending_out_goose"].as_str(),
        Some("0"),
        "confirmed nonce 0 must not be double-counted as pending: {bal_after}"
    );
    assert_eq!(
        bal_after["spendable_goose"], bal_after["balance_goose"],
        "spendable_goose must equal confirmed balance once nonce 0 landed: {bal_after}"
    );

    b.close();
    node.stop();
    let _ = std::fs::remove_dir_all(&dn);
    let _ = std::fs::remove_dir_all(&dw);
}
