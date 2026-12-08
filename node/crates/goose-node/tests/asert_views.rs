//! 04 §2 (issue 29): a node follows an ASERT chain past the window: its views keep the anchor block (242).

use std::path::PathBuf;
use std::sync::Arc;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::testnet::test_values;
use goose_node::Peer;
use goose_rules::bigint::U512;
use goose_rules::codec::{self, Header};
use goose_rules::difficulty::HeaderChain;
use goose_rules::params::Params;
use goose_rules::pow;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";

fn genesis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 200_000
}

fn params(g: u64) -> Arc<Params> {
    let tp = vec![
        format!("START_TARGET={START_TARGET}"),
        format!("POW_LIMIT={START_TARGET}"),
    ];
    let mut v = test_values("goosecoin-3-test", &tp, Some(g as i128)).unwrap();
    v.asert_half_life = 3_600;
    Arc::new(Params::new(v).unwrap())
}

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("goose-asert-views-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `n` headers on top of `full` (a whole HeaderChain, the reference), with uneven times; `step` sets the spacing.
fn grow(p: &Params, full: &mut HeaderChain, n: usize, miner: u8, step: u64) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for k in 0..n {
        let target = full.next_target(p);
        let time = full.tip_time() + step + (7 * k as u64) % 23 - 11;
        let height = full.tip_height() + 1;
        let mut h = Header {
            version: p.version_at(height).unwrap_or(0) as u16,
            height,
            prev: full.tip_id(),
            time,
            target,
            miner: [miner; 32],
            body_root: [0x33; 32],
            state_root: [0x44; 32],
            extranonce: 0,
            nonce: 0,
        };
        while !pow::meets_target(&pow::pow_hash(p, &h.encode()), &target) {
            h.nonce += 1;
        }
        let bytes = h.encode().to_vec();
        full.append(codec::block_id(p, &bytes), time, target);
        out.push(bytes);
    }
    out
}

#[test]
fn a_node_follows_an_asert_chain_and_its_side_branches_past_the_window() {
    let p = params(genesis());
    assert_eq!(p.asert_anchor_height(), Some(242));
    let mut full = HeaderChain::new(&p);
    let hbs = grow(&p, &mut full, 420, 0x22, 30);
    assert_ne!(
        full.targets[242], p.start_target,
        "the average rule moved the target before the anchor"
    );
    // the window view made by extended() gives every target the whole chain gives
    let mut view = HeaderChain::new(&p);
    for h in 1..=420u64 {
        assert_eq!(view.next_target(&p), full.targets[h as usize], "height {h}");
        view = goose_node::tree::extended(
            &p,
            &view,
            full.ids[h as usize],
            full.times[h as usize],
            full.targets[h as usize],
        );
    }
    assert_eq!(view.next_target(&p), full.next_target(&p));

    let d = Dir::new("a");
    let mut core = Core::open(p.clone(), &d.0, None, &[], U512::ZERO, Limits::default()).unwrap();
    let peer: Peer = Some("203.0.113.7".into());
    let now = full.tip_time() + 1000;
    let r = core.offer_headers(&peer, &hbs, now).unwrap();
    assert_eq!(r.status, "accepted");
    assert_eq!(core.next_target(&full.tip_id()).unwrap(), Some(full.next_target(&p)));
    // side branches from above and from below the anchor
    for (fork_at, miner) in [(380u64, 0x55u8), (200, 0x66)] {
        let mut side = full.truncated(fork_at);
        let own = grow(&p, &mut side, (430 - fork_at) as usize, miner, 45);
        let r = core.offer_headers(&peer, &own, side.tip_time() + 1000).unwrap();
        assert_eq!(r.status, "accepted", "fork at {fork_at}");
        assert_eq!(
            core.next_target(&side.tip_id()).unwrap(),
            Some(side.next_target(&p)),
            "fork at {fork_at}"
        );
    }
}
