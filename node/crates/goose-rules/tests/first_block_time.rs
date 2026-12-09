//! Launch question: can a block of goosecoin-main carry a time at or before the first time T (GENESIS_TIME)?
//! 02 §2.6: a block's time must be greater than its parent's time, and block 1's parent is the genesis block,
//! whose time is T. So block 1 needs time >= T + 1, and every later block is later still.

use goose_rules::block::{apply_block_ex, ParentIs};
use goose_rules::codec::{body_root, from_hex, Body, Header};
use goose_rules::difficulty::HeaderChain;
use goose_rules::errors::{ApplyError, Code};
use goose_rules::params::{Params, Values, MAIN_NET};
use goose_rules::state::{SciState, State};

const T0: u64 = 1_797_177_600;
const S: &str = "000000000000000000010538edbfd2d5b809a33dd83f284aeea41c6d0d96968a";

fn params() -> Params {
    let mut v = Values::network(MAIN_NET).unwrap();
    if v.genesis_time == 0 {
        v.genesis_time = T0;
    }
    if v.launch_seed.iter().all(|&b| b == 0) {
        v.launch_seed = from_hex(S).unwrap();
    }
    Params::new(v).unwrap()
}

fn block(p: &Params, hc: &HeaderChain, time: u64) -> Vec<u8> {
    let body = Body::new(vec![], vec![], vec![]);
    let h = Header {
        version: 1,
        height: hc.tip_height() + 1,
        prev: hc.tip_id(),
        time,
        target: hc.next_target(p),
        miner: [0xAA; 32],
        body_root: body_root(p, &body),
        state_root: [0; 32],
        extranonce: 0,
        nonce: 0,
    };
    let mut out = h.encode().to_vec();
    out.extend_from_slice(&body.encode());
    out
}

fn code(p: &Params, st: &State, hc: &HeaderChain, time: u64) -> Option<Code> {
    match apply_block_ex(p, st, hc, &block(p, hc, time), ParentIs::Known, true, None) {
        Ok(_) => None,
        Err(ApplyError::Block(e)) => Some(e.code),
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn no_block_can_be_stamped_at_or_before_the_first_time() {
    let p = params();
    let st = State::from_accounts(
        vec![],
        0,
        0,
        SciState::initial(p.oracle_k, p.oracle_keys.clone(), &p.sci_projects),
    );
    let hc = HeaderChain::new(&p);
    // the real first time once pinned (t0 is only the stand-in before the pin)
    let t0 = p.genesis_time;
    assert_eq!(hc.tip_time(), p.genesis_time);
    // before, at: refused with E_TIME. (PoW is not checked here: the time check comes first, 02 §2.6.)
    for t in [0, 1, t0 - 86_400, t0 - 120, t0 - 1, t0] {
        assert_eq!(code(&p, &st, &hc, t), Some(Code::ETime), "time {t}");
    }
    // one second after: not an E_TIME refusal (it goes on to later checks)
    assert_ne!(code(&p, &st, &hc, t0 + 1), Some(Code::ETime));
    // and the same holds for block 2 against block 1
    let mut hc2 = hc.clone();
    hc2.append([7; 32], t0 + 50, hc.next_target(&p));
    for t in [t0 - 1, t0, t0 + 49, t0 + 50] {
        assert_eq!(code(&p, &st, &hc2, t), Some(Code::ETime), "block 2 time {t}");
    }
}
