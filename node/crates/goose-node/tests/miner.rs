//! The miner hashes exactly what the rules check (04 §1): for the test hash and for RandomX, every
//! nonce it reports gives, in the header it was handed, the hash `goose_rules::pow` computes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_node::mine::Miner;
use goose_rules::params::{Params, Values};
use goose_rules::pow;

fn header(height: u64) -> Vec<u8> {
    let mut h = vec![7u8; 194];
    h[2..10].copy_from_slice(&height.to_le_bytes());
    h
}

fn found_match(net: &str, want: usize, secs: u64) {
    let p = Arc::new(Params::new(Values::network(net).unwrap()).unwrap());
    let m = Miner::new(p.clone());
    m.set_threads(2);
    let hdr = header(5);
    let all = [0xffu8; 32];
    m.set_job("j1".into(), &hdr, [0u8; 32], Some(all)); // every hash is a share, none a block
    let end = Instant::now() + Duration::from_secs(secs);
    let mut got = Vec::new();
    while got.len() < want && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
        got.extend(m.poll());
    }
    assert!(got.len() >= want, "{net}: only {} hashes in {secs} s", got.len());
    for (job, nonce, hash, block) in got.iter().take(want) {
        let mut h = hdr.clone();
        h[186..].copy_from_slice(&nonce.to_le_bytes());
        assert_eq!(job, "j1");
        assert!(!block);
        assert_eq!(*hash, pow::pow_hash(&p, &h), "{net}: nonce {nonce}");
    }
    assert!(m.threads() == 2);
    m.clear_job();
    m.set_threads(0);
    m.stop();
}

#[test]
fn test_hash_matches_the_rules() {
    found_match("goosecoin-3-test", 200, 20);
}

#[test]
fn randomx_hash_matches_the_rules() {
    found_match("goosecoin-3-rehearsal", 4, 120);
}

#[test]
fn a_new_job_replaces_the_old_one() {
    let p = Arc::new(Params::new(Values::network("goosecoin-3-test").unwrap()).unwrap());
    let m = Miner::new(p);
    m.set_threads(1);
    m.set_job("a".into(), &header(1), [0u8; 32], Some([0xff; 32]));
    std::thread::sleep(Duration::from_millis(200));
    m.set_job("b".into(), &header(1), [0u8; 32], Some([0xff; 32]));
    std::thread::sleep(Duration::from_millis(50));
    m.poll();
    std::thread::sleep(Duration::from_millis(200));
    let got = m.poll();
    assert!(!got.is_empty() && got.iter().all(|f| f.0 == "b"));
    std::thread::sleep(Duration::from_millis(1200)); // a mark about every half second
    assert!(m.hashrate() > 0.0);
    m.stop();
}

/// Classic mining (as 1.0.0: one hash at a time, no pipelining) reports the same right hashes, and the
/// threads switch over at once while they mine.
#[test]
fn classic_mining_switches_at_once_and_hashes_the_same() {
    use goose_node::mine::rx;
    let p = Arc::new(Params::new(Values::network("goosecoin-3-test").unwrap()).unwrap());
    let m = Miner::new(p.clone());
    m.set_threads(2);
    let hdr = header(5);
    m.set_job("c".into(), &hdr, [0u8; 32], Some([0xff; 32]));
    let check = |m: &Miner, what: &str| {
        let end = Instant::now() + Duration::from_secs(20);
        let mut got = Vec::new();
        while got.len() < 100 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
            got.extend(m.poll());
        }
        assert!(got.len() >= 100, "{what}: only {} hashes", got.len());
        for (_, nonce, hash, _) in &got {
            let mut h = hdr.clone();
            h[186..].copy_from_slice(&nonce.to_le_bytes());
            assert_eq!(*hash, pow::pow_hash(&p, &h), "{what}: nonce {nonce}");
        }
    };
    check(&m, "pipelined");
    rx::set_classic(true);
    m.poll();
    check(&m, "classic");
    rx::set_classic(false);
    m.poll();
    check(&m, "pipelined again");
    assert!(!rx::classic());
    m.stop();
}

/// The speed test's switch (issue 139): pipelining off and on again takes the threads over at once, keeps
/// the right hashes, and every hash is counted in `total_hashes`.
#[test]
fn pipelining_switches_at_once_and_hashes_are_counted() {
    use goose_node::mine::{miner, rx};
    let p = Arc::new(Params::new(Values::network("goosecoin-3-test").unwrap()).unwrap());
    let m = Miner::new(p.clone());
    m.set_threads(2);
    let hdr = header(5);
    m.set_job("t".into(), &hdr, [0u8; 32], Some([0xff; 32]));
    let check = |m: &Miner, what: &str| {
        let before = miner::total_hashes();
        let end = Instant::now() + Duration::from_secs(20);
        let mut got = Vec::new();
        while got.len() < 100 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
            got.extend(m.poll());
        }
        assert!(got.len() >= 100, "{what}: only {} hashes", got.len());
        for (_, nonce, hash, _) in &got {
            let mut h = hdr.clone();
            h[186..].copy_from_slice(&nonce.to_le_bytes());
            assert_eq!(*hash, pow::pow_hash(&p, &h), "{what}: nonce {nonce}");
        }
        // counted in steps of 16 per thread: all but the last part step of each thread is in already
        let counted = miner::total_hashes() - before;
        assert!(
            counted + 2 * 16 >= got.len() as u64,
            "{what}: {counted} counted, {} made",
            got.len()
        );
    };
    check(&m, "pipelined");
    rx::set_pipelining(false);
    assert!(!rx::pipelining());
    m.poll();
    check(&m, "pipelining off");
    rx::set_pipelining(true);
    m.poll();
    check(&m, "pipelined again");
    assert!(rx::pipelining() || rx::classic());
    m.stop();
}
