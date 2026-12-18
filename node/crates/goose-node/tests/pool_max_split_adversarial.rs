//! Live Pool > MAX_SPLIT and > MAX_NEW_MEMBERS multi-block payout promotion + cross-peer session hijack stress.
//! Independently exercises:
//!   - PP-2 (oldest-first newcomer admission up to MAX_NEW_MEMBERS per block),
//!   - PP-3 (highest-share truncation + first-seen tie-break once known + new > MAX_SPLIT),
//!   - Exact payout weights on every block member,
//!   - True chain defaults (MAX_SPLIT=1024, MAX_NEW_MEMBERS=16) with full 40-miner identity & weight checks,
//!   - Cross-peer session hijack refusal mid-stress.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::mine::pool::{signin_context, signin_message, Pool, Work};
use goose_node::mine::PoolLimits;
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::block::decode_block;
use goose_rules::crypto;
use goose_rules::hash::{address_of, Addr};
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;
const T0: u64 = GENESIS + 60;
const NAME: &str = "pool.maxsplit.stress";
const OPERATOR: Addr = [0x55; 32];

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("goose-pool-maxsplit-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn make_params(extra: &[(&str, u64)]) -> Arc<Params> {
    let mut tp = vec![
        format!("START_TARGET={START_TARGET}"),
        format!("POW_LIMIT={POW_LIMIT}"),
    ];
    for (k, v) in extra {
        tp.push(format!("{k}={v}"));
    }
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn sign_hello(p: &Params, idx: u32, expiry: u64) -> (Addr, Vec<u8>, Vec<u8>) {
    let mut seed = [0u8; 32];
    seed[..4].copy_from_slice(&idx.to_le_bytes());
    seed[4] = 0xA5;
    let (pk, sk) = crypto::wallet_keys(&seed);
    let addr = address_of(&pk);
    let sig = crypto::sign(&sk, &signin_message(p, NAME, expiry), &signin_context(p), &[7u8; 32]);
    (addr, pk, sig)
}

fn find_nonce(p: &Params, w: &Work, want_block: bool, start: u64) -> u64 {
    let mut hdr = w.header.clone();
    for nonce in start..start + 500_000 {
        hdr[186..194].copy_from_slice(&nonce.to_le_bytes());
        let h = pow::pow_hash(p, &hdr);
        let is_share = h[..] <= w.share_target[..];
        let is_block = h[..] <= w.target[..];
        if is_share && (want_block == is_block) {
            return nonce;
        }
    }
    panic!("no matching nonce found (want_block={want_block})");
}

#[test]
fn pool_handles_over_max_split_miners_multi_block_promotion_and_hijack() {
    let tmp = TempDir::new("80-over-32");
    let max_split = 32u64;
    let max_new = 8u64;
    let n_miners = 80u32;
    let p = make_params(&[("MAX_SPLIT", max_split), ("MAX_NEW_MEMBERS", max_new)]);
    {
        let mut core = Core::open(p.clone(), &tmp.path().join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
        let lim = PoolLimits {
            bad_shares: 3,
            ..PoolLimits::default()
        };
        let mut pool = Pool::open(p.clone(), OPERATOR, &tmp.path().join("pool"), NAME, lim, Some(1000)).unwrap();

        // Sign in 80 distinct miners from distinct IPs (2.5x MAX_SPLIT, 10x MAX_NEW_MEMBERS).
        let mut miners: Vec<(Addr, String, String)> = Vec::with_capacity(n_miners as usize);
        for i in 1..=n_miners {
            let ip = format!("10.20.{}.{}", i / 250, (i % 250) + 1);
            let (addr, pk, sig) = sign_hello(&p, i, T0 + 7200);
            let sid = pool
                .hello(&mut core, addr, &pk, T0 + 7200, &sig, &ip, T0, true)
                .unwrap()
                .unwrap()
                .session;
            miners.push((addr, ip, sid));
        }

        // Deliberately separate arrival order from share count so PP-2 and PP-3 are tested independently:
        //   - Early arrivers [0..32]:   1 share each (enter blocks 1..4 via PP-2 oldest-newcomer rule)
        //   - Mid arrivers   [32..40]:  3 shares each (enter block 5 via PP-3 and evict 1-share known miners)
        //   - Late arrivers  [40..80]:  2 shares each (enter blocks 6..8 via PP-3, evicting remaining 1-share miners)
        let mut t = T0;
        for (idx, (_addr, ip, sid)) in miners.iter().enumerate() {
            let w = pool.work_for_peer(&mut core, sid, ip, t, true).unwrap().unwrap();
            let shares = if idx < 32 {
                1
            } else if idx < 40 {
                3
            } else {
                2
            };
            let mut cursor = 0u64;
            for _ in 0..shares {
                let n = find_nonce(&p, &w, false, cursor);
                cursor = n + 1;
                let pending = pool.share_begin_for_peer(&mut core, sid, ip, &w.job, n, t, true).unwrap().unwrap();
                let mut hdr = w.header.clone();
                hdr[186..194].copy_from_slice(&n.to_le_bytes());
                let h = pow::pow_hash(&p, &hdr);
                assert!(!pool.share_end(&mut core, pending, h, t).unwrap().unwrap());
            }
        }

        // Mid-stress cross-peer session hijack: attacker from 10.99.99.99 tries miner 0's session.
        let (m0_addr, ref m0_ip, ref m0_sid) = miners[0];
        match pool.work_for_peer(&mut core, m0_sid, "10.99.99.99", t, true).unwrap() {
            Err(e) => assert_eq!(e.word, "no_session"),
            Ok(_) => panic!("hijack must fail"),
        }
        assert!(pool.work_for_peer(&mut core, m0_sid, m0_ip, t, true).unwrap().is_ok());

        // Mine 8 consecutive winning blocks via miner 0 so share counts across every cohort stay deterministic:
        //   miner 0 has (1 + blk_i) shares when block (blk_i + 1)'s template is built;
        //   miners [1..32] have 1 share, [32..40] have 3 shares, [40..80] have 2 shares.
        let mut known_seen: HashSet<Addr> = HashSet::new();
        let mut split_sizes: Vec<usize> = Vec::new();
        let mut new_per_block: Vec<usize> = Vec::new();
        let mut block_splits: Vec<HashMap<Addr, u32>> = Vec::new();

        for blk_i in 0..8u64 {
            t += 60;
            let w = pool.work_for_peer(&mut core, m0_sid, m0_ip, t, true).unwrap().unwrap();
            let win = find_nonce(&p, &w, true, 0);
            let pending = pool.share_begin_for_peer(&mut core, m0_sid, m0_ip, &w.job, win, t, true).unwrap().unwrap();
            let mut hdr = w.header.clone();
            hdr[186..194].copy_from_slice(&win.to_le_bytes());
            let h = pow::pow_hash(&p, &hdr);
            let won = pool.share_end(&mut core, pending, h, t).unwrap().unwrap();
            assert!(won, "winning block {blk_i} must be accepted by core");
            assert_eq!(core.tip.height, blk_i + 1);

            let bid = core.id_at(blk_i + 1).unwrap().unwrap();
            let raw = core.block(&bid).unwrap().unwrap();
            let (_hdr, body) = decode_block(&p, &raw).unwrap();
            assert!(
                body.split.len() <= max_split as usize,
                "block {} split len {} exceeded MAX_SPLIT={}",
                blk_i + 1,
                body.split.len(),
                max_split
            );
            let mut added = 0usize;
            let mut seen_in_blk = HashMap::new();
            for (a, wt) in &body.split {
                assert!(*wt >= 1, "split weight must be >= 1");
                assert!(seen_in_blk.insert(*a, *wt).is_none(), "duplicate split member in block");
                if known_seen.insert(*a) {
                    added += 1;
                }
            }
            assert!(
                added <= max_new as usize,
                "block {} added {added} newcomers > MAX_NEW_MEMBERS={max_new}",
                blk_i + 1
            );
            split_sizes.push(body.split.len());
            new_per_block.push(added);
            block_splits.push(seen_in_blk);
        }

        // Exact block-by-block sizes and newcomer admissions:
        //   Blocks 1..4: earliest 32 1-share arrivers enter 8/block (PP-2 overrides higher-share later arrivers).
        //   Block 5: 3-share cohort [32..40] (8) enters and evicts 8 1-share known miners (PP-3).
        //   Blocks 6..7: 2-share cohort [40..56] (8/block) enters and evicts 16 more 1-share known miners.
        //   Block 8: 7 of [56..64] enter (1 + 8 + 23 = 32 fills MAX_SPLIT; miner 63 loses first-seen tie-break).
        assert_eq!(split_sizes, [8, 16, 24, 32, 32, 32, 32, 32], "exact split length schedule");
        assert_eq!(new_per_block, [8, 8, 8, 8, 8, 8, 8, 7], "exact newcomer admission schedule");

        // Verify exact member sets and exact payout weights on EVERY block 1..8:
        //   Blocks 1..4 (blk_i 0..4): PP-2 admits earliest arrivers [0..8*(blk_i+1)] (miner 0 weight = blk_i+1, others 1).
        for blk_i in 0..4usize {
            let mut expected = HashMap::new();
            expected.insert(m0_addr, (blk_i + 1) as u32);
            for i in 1..(8 * (blk_i + 1)) {
                expected.insert(miners[i].0, 1u32);
            }
            assert_eq!(
                block_splits[blk_i], expected,
                "block {} must match exact PP-2 oldest-newcomer set and weights",
                blk_i + 1
            );
        }
        //   Block 5 (blk_i 4): PP-3 promotes [32..40] (w=3), retains miner 0 (w=5) + [1..24] (w=1), evicts [24..32].
        //   Block 6 (blk_i 5): PP-3 promotes [40..48] (w=2), retains miner 0 (w=6) + [32..40] (w=3) + [1..16] (w=1).
        //   Block 7 (blk_i 6): PP-3 promotes [48..56] (w=2), retains miner 0 (w=7) + [32..40] (w=3) + [40..56] (w=2) + [1..8] (w=1).
        //   Block 8 (blk_i 7): PP-3 promotes [56..63] (w=2), retains miner 0 (w=8) + [32..40] (w=3) + [40..63] (w=2); all 1-share evicted and miner 63 loses tie-break.
        for blk_i in 4..8usize {
            let mut expected = HashMap::new();
            expected.insert(m0_addr, (blk_i + 1) as u32);
            for i in 32..40usize {
                expected.insert(miners[i].0, 3u32);
            }
            let two_share_end = (40 + 8 * (blk_i - 4)).min(63);
            for i in 40..two_share_end {
                expected.insert(miners[i].0, 2u32);
            }
            let one_share_keep = 32usize.saturating_sub(1 + 8 + (two_share_end - 40));
            for i in 1..(1 + one_share_keep) {
                expected.insert(miners[i].0, 1u32);
            }
            assert_eq!(
                block_splits[blk_i], expected,
                "block {} must match exact PP-3 share-ranked eviction set and weights",
                blk_i + 1
            );
        }

        // Drop pool and core explicitly before TempDir drops so SQLite handles close cleanly on Windows.
        drop(pool);
        drop(core);
    }
}

#[test]
fn pool_default_max_split_1024_promotes_40_newcomers_cleanly() {
    let tmp = TempDir::new("40-default");
    // Do NOT override MAX_SPLIT or MAX_NEW_MEMBERS: test the actual chain defaults directly.
    let p = make_params(&[]);
    assert_eq!(p.max_split, 1024, "expected default MAX_SPLIT=1024");
    assert_eq!(p.max_new_members, 16, "expected default MAX_NEW_MEMBERS=16");
    {
        let mut core = Core::open(p.clone(), &tmp.path().join("node"), None, &[], U512::ZERO, Limits::default()).unwrap();
        let mut pool = Pool::open(p.clone(), OPERATOR, &tmp.path().join("pool"), NAME, PoolLimits::default(), Some(1000)).unwrap();

        let mut miners = Vec::new();
        for i in 1..=40u32 {
            let ip = format!("10.30.0.{}", i);
            let (addr, pk, sig) = sign_hello(&p, 1000 + i, T0 + 7200);
            let sid = pool.hello(&mut core, addr, &pk, T0 + 7200, &sig, &ip, T0, true).unwrap().unwrap().session;
            let w = pool.work_for_peer(&mut core, &sid, &ip, T0, true).unwrap().unwrap();
            let n = find_nonce(&p, &w, false, 0);
            let pending = pool.share_begin_for_peer(&mut core, &sid, &ip, &w.job, n, T0, true).unwrap().unwrap();
            let mut hdr = w.header.clone();
            hdr[186..194].copy_from_slice(&n.to_le_bytes());
            let h = pow::pow_hash(&p, &hdr);
            assert!(!pool.share_end(&mut core, pending, h, T0).unwrap().unwrap());
            miners.push((addr, ip, sid));
        }

        // Mine 4 blocks via miner 0 and verify exact member identities & weights on EVERY block 1..4.
        let (m0_addr, ref m0_ip, ref m0_sid) = miners[0];
        let mut t = T0;
        let mut split_sizes = Vec::new();
        for blk_i in 0..4u64 {
            t += 60;
            let w = pool.work_for_peer(&mut core, m0_sid, m0_ip, t, true).unwrap().unwrap();
            let win = find_nonce(&p, &w, true, 0);
            let pending = pool.share_begin_for_peer(&mut core, m0_sid, m0_ip, &w.job, win, t, true).unwrap().unwrap();
            let mut hdr = w.header.clone();
            hdr[186..194].copy_from_slice(&win.to_le_bytes());
            let h = pow::pow_hash(&p, &hdr);
            assert!(pool.share_end(&mut core, pending, h, t).unwrap().unwrap());
            let bid = core.id_at(blk_i + 1).unwrap().unwrap();
            let (_, body) = decode_block(&p, &core.block(&bid).unwrap().unwrap()).unwrap();
            split_sizes.push(body.split.len());
            let got: HashMap<Addr, u32> = body.split.into_iter().collect();
            let want_n = ((blk_i as usize + 1) * 16).min(40);
            let mut expected = HashMap::new();
            expected.insert(m0_addr, (blk_i + 1) as u32);
            for i in 1..want_n {
                expected.insert(miners[i].0, 1u32);
            }
            assert_eq!(got, expected, "block {} exact default member set & weights", blk_i + 1);
        }
        // 16 + 16 + 8 = all 40 newcomers admitted across 3 blocks cleanly under default params.
        assert_eq!(split_sizes, [16, 32, 40, 40], "exact default promotion schedule");
        drop(pool);
        drop(core);
    }
}
