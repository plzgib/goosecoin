//! Regressions for the waiting list after a chain switch.

use std::path::PathBuf;
use std::sync::Arc;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::codec::{Send, Tx, HEADER_LEN};
use goose_rules::crypto;
use goose_rules::hash::{address_of, Addr, Hash};
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;

struct Wallet {
    sk: crypto::SecretKey,
    pk: Vec<u8>,
    addr: Addr,
}

fn wallet(n: u8) -> Wallet {
    let (pk, sk) = crypto::wallet_keys(&[n; 32]);
    let addr = address_of(&pk);
    Wallet { sk, pk, addr }
}

fn oracle_set() -> Vec<(Vec<u8>, crypto::SecretKey)> {
    let mut keys: Vec<(Vec<u8>, crypto::SecretKey)> = [11u8, 12, 13]
        .into_iter()
        .map(|b| crypto::wallet_keys(&[b; 32]))
        .collect();
    keys.sort_by(|a, b| a.0.cmp(&b.0));
    keys
}

fn params_with_oracles(oracles: &[(Vec<u8>, crypto::SecretKey)]) -> Arc<Params> {
    let tp = vec![
        format!("START_TARGET={START_TARGET}"),
        format!("POW_LIMIT={POW_LIMIT}"),
        "HOLD_BLOCKS=1".to_string(),
    ];
    let mut v = test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap();
    v.oracle_keys = oracles.iter().map(|(pk, _)| pk.clone()).collect();
    v.oracle_k = 2;
    Arc::new(Params::new(v).unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-wait-reorg-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn send(p: &Params, w: &Wallet, to: Addr, amount: u64, fee: u64, nonce: u64) -> (Hash, Vec<u8>) {
    let mut s = Send {
        from: w.addr,
        to,
        amount,
        fee,
        nonce,
        pk: (nonce == 0).then(|| w.pk.clone()),
        sig: Vec::new(),
    };
    let mut msg = p.chain_id().to_vec();
    msg.extend_from_slice(&s.core());
    s.sig = crypto::sign(&w.sk, &msg, &p.ctx_tx, &[5u8; 32]);
    let tx = Tx::Send(s);
    (tx.txid(p), tx.encode())
}

fn mine_with_txs(c: &mut Core, miner: Addr, txs: &[Vec<u8>], now: u64) -> Vec<u8> {
    for tx in txs {
        let r = c.offer_tx(&None, tx, now).unwrap();
        assert!(matches!(r.status, "accepted" | "known"), "offer_tx before mine failed: {r:?}");
    }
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
    blk
}

#[test]
fn reorg_expiry_compaction_does_not_orphan_existing_send_expiry() {
    let oracles = oracle_set();
    let p = params_with_oracles(&oracles);
    let d1 = dir("exp-main");
    let d2 = dir("exp-fork");
    let lim = Limits {
        wait_seconds: 600,
        ..Limits::default()
    };
    let mut c = Core::open(p.clone(), &d1, None, &[], U512::ZERO, lim.clone()).unwrap();
    let mut fork = Core::open(p.clone(), &d2, None, &[], U512::ZERO, lim).unwrap();

    let alice = wallet(1);
    let bob = wallet(2);
    let spammer = wallet(3);

    // Fund alice and spammer and sync base blocks to both cores.
    let mut t = GENESIS;
    for miner in [alice.addr, spammer.addr, alice.addr] {
        t += 30;
        let blk = mine_with_txs(&mut c, miner, &[], t);
        assert_eq!(fork.offer_block(&None, &blk, t).unwrap().status, "accepted");
    }

    // Create 1,000 entries in `c.waiting.expiry` via RBF replacements of spammer nonce 0:
    // +1 from offering Alice's nonce 0 before mining (= 1,001), +1 from Alice's nonce 1 (= 1,002 <= 2*1+1000),
    // then reorg re-adding rolled-back Alice's nonce 0 hits 1,003 > 1,002, triggering expiry compaction at the
    // exact moment Alice's nonce 1 is temporarily removed from `by_seq`!
    for k in 0..1000u64 {
        let (_, raw) = send(&p, &spammer, bob.addr, 100, p.min_fee + k * 100, 0);
        assert_eq!(c.offer_tx(&None, &raw, t).unwrap().status, "accepted");
    }
    // Clear spammer's final tx by mining it on both chains so `by_seq` is empty while `expiry` holds 1,000 stale entries.
    let spam_tx = c.waiting_txs();
    t += 30;
    let blk_clean = mine_with_txs(&mut c, bob.addr, &spam_tx, t);
    assert_eq!(fork.offer_block(&None, &blk_clean, t).unwrap().status, "accepted");
    assert!(c.waiting_ids(10).is_empty());

    // Branch A mines Alice's nonce 0, while Alice's nonce 1 waits in `c.waiting`.
    let (_, a0) = send(&p, &alice, bob.addr, 100, p.min_fee, 0);
    let (id1, a1) = send(&p, &alice, bob.addr, 100, p.min_fee, 1);
    let t_branch = t + 30;
    let _blk_a = mine_with_txs(&mut c, bob.addr, &[a0], t_branch);
    assert_eq!(c.offer_tx(&None, &a1, t_branch).unwrap().status, "accepted");
    assert_eq!(c.waiting_ids(10), vec![id1]);

    // Branch B (2 empty blocks -> heavier) does NOT mine Alice's nonce 0, so reorging to B rolls back
    // Alice's nonce 0 as `extra` into `rejudge_sender` while Alice's nonce 1 is temporarily removed!
    // Inserting rolled-back nonce 0 triggers expiry heap compaction (> 2 * by_seq.len() + 1000).
    let b1 = mine_with_txs(&mut fork, bob.addr, &[], t_branch);
    let b2 = mine_with_txs(&mut fork, bob.addr, &[], t_branch + 30);
    assert_eq!(
        c.offer_headers(
            &None,
            &[b1[..HEADER_LEN].to_vec(), b2[..HEADER_LEN].to_vec()],
            t_branch + 30
        )
        .unwrap()
        .status,
        "accepted"
    );
    assert_eq!(c.offer_block(&None, &b1, t_branch + 30).unwrap().status, "accepted");
    assert_eq!(c.offer_block(&None, &b2, t_branch + 30).unwrap().status, "accepted");
    assert!(c.waiting_ids(10).contains(&id1), "nonce 1 must survive reorg");

    // Advance clock past `t_branch + wait_seconds` (600s): nonce 1 MUST expire!
    c.tick(t_branch + 601).unwrap();
    assert!(
        !c.waiting_ids(10).contains(&id1),
        "nonce 1 must expire after wait_seconds even when reorg compacted expiry heap"
    );

    let _ = std::fs::remove_dir_all(&d1);
    let _ = std::fs::remove_dir_all(&d2);
}
