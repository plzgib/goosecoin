//! Launch simulation 2: emission, the reward split, the goose pool, the science vault (12 h hold, then a 24 h
//! drip) and the payout day, run through the REAL state transition (`compute_next_state`) of goosecoin-main
//! (2,880-block day, 7-day window, 3 accounts minimum, no dev share). Three payout days (8,640 blocks) per run,
//! 3-25 science accounts, 1-30 miners with random splits. After every block the rules' own invariants
//! (03 §5: conservation of supply, tranche bounds) are checked, and the supply is recomputed independently.
//!
//! Run: `cargo test --release -p goose-rules --test sim_payout -- --nocapture`
//! `SIM_RUNS=N` sets the number of runs (default 10; the launch run used 400). Tests only; no rule is changed.

use goose_rules::block::compute_next_state;
use goose_rules::codec::{from_hex, Body, Header};
use goose_rules::hash::{sha3, Addr, BURN, POOL, VAULT};
use goose_rules::invariants::{check_block, check_sci, check_state};
use goose_rules::params::{Params, Values, MAIN_NET};
use goose_rules::state::{Account, Proj, SciState, State, User};

const T0: u64 = 1_797_177_600;
const S: &str = "000000000000000000010538edbfd2d5b809a33dd83f284aeea41c6d0d96968a";

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        ((self.next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn log(&mut self, lo: f64, hi: f64) -> f64 {
        (lo.ln() + (hi.ln() - lo.ln()) * self.unit()).exp()
    }
}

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

fn addr(tag: &str, i: u64) -> Addr {
    sha3(format!("sim|{tag}|{i}").as_bytes())
}

/// Replace project 1's users, keeping every account and the totals.
fn with_users(s: &State, users: Vec<User>) -> State {
    let mut sci: SciState = s.sci.clone();
    let last = sci.projs[&1].last_export;
    sci.projs.insert(1, Proj::new(last, users));
    let accounts: Vec<(Addr, Account)> = s.accounts().map(|(a, acc)| (*a, acc.clone())).collect();
    State::from_accounts(accounts, s.mined, s.admin_nonce, sci)
}

fn user(uid: u32, a: Addr, team: u32, booked: Vec<(u64, u64)>) -> User {
    let elig = booked.last().unwrap().1;
    User::new(uid, a, 0, [0; 32], 0, 1_000, team, 0, elig, booked)
}

struct RunStats {
    accounts: usize,
    paid_pool_day1: u64,
    set_aside_day1: u64,
    dust_day1: u64,
    paying_days: usize,
    expected_paying_days: usize,
}

/// 3 payout days on goosecoin-main's real values. Science users get their credit the way the chain gives it:
/// `elig` rises (as an oracle snapshot would make it) and the user is booked only when their address is a
/// member of a mined block (science.rs `book`). 15% of the users never mine, so they are never booked and never
/// paid, as on the real chain. Every block's credits are checked account by account.
fn run_one(p: &Params, rng: &mut Rng, n_acc: usize, days: u64) -> RunStats {
    let team = p.sci_projects[0].1;
    let cap = p.cap_milli();
    let floor = p.floor_milli;
    let mut elig_total: Vec<u64> = vec![1; n_acc];
    let mut booked_hist: Vec<Vec<(u64, u64)>> = vec![vec![(0, 1)]; n_acc]; // my own record of each user's bookings
    let mining: Vec<bool> = (0..n_acc).map(|_| rng.unit() > 0.15).collect();
    let mut st = {
        let sci = SciState::initial(p.oracle_k, p.oracle_keys.clone(), &p.sci_projects);
        State::from_accounts(vec![], 0, 0, sci)
    };
    let miners: Vec<Addr> = (0..(1 + rng.below(30))).map(|i| addr("miner", i)).collect();
    let sci_addrs: Vec<Addr> = (0..n_acc as u64).map(|i| addr("sci", i)).collect();
    let mut expect_mined: u128 = 0;
    let mut stats = RunStats {
        accounts: n_acc,
        paid_pool_day1: 0,
        set_aside_day1: 0,
        dust_day1: 0,
        paying_days: 0,
        expected_paying_days: 0,
    };
    let last_h = p.day_blocks * days;
    for h in 1..=last_h {
        // the start of each day: new credit arrives (a snapshot). 15% under the floor, 10% over the cap.
        if h % p.day_blocks == 1 {
            if h == 1 {
                let users: Vec<User> = (0..n_acc)
                    .map(|i| user(i as u32 + 1, sci_addrs[i], team, vec![(0, 1)]))
                    .collect();
                st = with_users(&st, users);
            }
            let mut users: Vec<User> = st.sci.proj(1).users().map(|(_, u)| u.clone()).collect();
            for (i, u) in users.iter_mut().enumerate() {
                let roll = rng.unit();
                let add = if roll < 0.15 {
                    1 + rng.below(floor / 2)
                } else if roll < 0.25 {
                    cap + rng.below(cap)
                } else {
                    rng.log(floor as f64, cap as f64) as u64
                };
                elig_total[i] = elig_total[i].saturating_add(add);
                u.elig = elig_total[i];
            }
            st = with_users(&st, users);
        }
        // who mines this block: a plain miner, or (often) one of the science users, with random pool-style splits
        let pick = |rng: &mut Rng| -> Addr {
            if rng.below(2) == 0 {
                let i = rng.below(n_acc as u64) as usize;
                if mining[i] {
                    return sci_addrs[i];
                }
            }
            miners[rng.below(miners.len() as u64) as usize]
        };
        let m = pick(rng);
        let mut split: Vec<(Addr, u32)> = vec![];
        if rng.below(3) == 0 {
            for _ in 0..(1 + rng.below(12)) {
                let a = pick(rng);
                if !split.iter().any(|x| x.0 == a) {
                    split.push((a, 1 + rng.below(1000) as u32));
                }
            }
        }
        split.sort();
        let members: Vec<(Addr, u32)> = if split.is_empty() { vec![(m, 1)] } else { split.clone() };
        let hdr = Header {
            version: 1,
            height: h,
            prev: [0; 32],
            time: T0 + 30 * h,
            target: [0xFF; 32],
            miner: m,
            body_root: [0; 32],
            state_root: [0; 32],
            extranonce: 0,
            nonce: 0,
        };
        let body = Body::new(split, vec![], vec![]);
        let before_mined = st.mined;
        // what the payout day should do, from my own record of who has been booked
        let day_h = h % p.day_blocks == 0;
        let expected_n = if day_h {
            let boundary = (h - 1).saturating_sub(p.window_blocks());
            (0..n_acc)
                .filter(|&i| {
                    let b = &booked_hist[i];
                    let k = b.partition_point(|&(bh, _)| bh <= boundary);
                    let then = if k > 0 { b[k - 1].1 } else { b[0].1 };
                    (b.last().unwrap().1 - then).min(cap) >= floor
                })
                .count()
        } else {
            0
        };
        let (ns, tr) = compute_next_state(p, &st, &hdr, &body, false).unwrap_or_else(|e| panic!("block {h}: {e:?}"));
        // independent supply: reward = (MAX - mined) / K
        let reward = (p.max_supply - before_mined) / p.emission_k;
        assert_eq!(tr.reward, reward, "block {h}: reward");
        expect_mined += reward as u128;
        assert_eq!(ns.mined as u128, expect_mined, "block {h}: mined");
        // the split, account by account: no dev share; miners 20% by weight, pool 30%, vault the rest
        assert_eq!(tr.dev_part, 0, "block {h}: dev share");
        let miners_total = reward / 5;
        let w_total: u128 = members.iter().map(|m| m.1 as u128).sum();
        let mut paid = 0u64;
        for (a, w) in &members {
            let amt = (miners_total as u128 * *w as u128 / w_total) as u64;
            paid += amt;
            // a science user's own balance may also move by drips; plain miners' balances move by this credit alone
            if !sci_addrs.contains(a) {
                assert_eq!(ns.balance(a), st.balance(a) + amt, "block {h}: a miner's credit");
            }
        }
        let pool_part = reward * 3 / 10;
        assert_eq!(tr.miners_total, miners_total, "block {h}: miners part");
        assert_eq!(tr.pool_part, pool_part, "block {h}: pool part");
        assert_eq!(
            ns.balance(&POOL),
            st.balance(&POOL) + pool_part - tr.pool_paid,
            "block {h}: POOL"
        );
        assert_eq!(
            ns.balance(&VAULT),
            st.balance(&VAULT) + (reward - pool_part - paid) - tr.set_aside,
            "block {h}: VAULT"
        );
        assert_eq!(
            ns.balance(&BURN),
            st.balance(&BURN),
            "block {h}: BURN moved with no fees"
        );
        check_state(p, &ns, h, true).unwrap_or_else(|e| panic!("block {h}: {e:?}"));
        check_sci(p, &ns, h, true).unwrap_or_else(|e| panic!("block {h}: {e:?}"));
        check_block(&tr).unwrap_or_else(|e| panic!("block {h}: {e:?}"));
        // my own booking record: a user is booked when a block lists them and their elig is above the last booked
        for (a, _) in &members {
            if let Some(i) = sci_addrs.iter().position(|x| x == a) {
                if elig_total[i] > booked_hist[i].last().unwrap().1 {
                    booked_hist[i].push((h, elig_total[i]));
                }
            }
        }
        if day_h {
            if expected_n >= p.min_accounts as usize {
                stats.expected_paying_days += 1;
                assert!(
                    tr.payout_day && tr.pool_paid > 0,
                    "block {h}: {expected_n} qualifying accounts but nothing was paid"
                );
            } else {
                assert!(
                    tr.pool_paid == 0 && tr.set_aside == 0,
                    "block {h}: only {expected_n} qualifying accounts but a payout ran"
                );
            }
        }
        if tr.payout_day && tr.pool_paid > 0 {
            stats.paying_days += 1;
            if stats.paying_days == 1 {
                stats.paid_pool_day1 = tr.pool_paid;
                stats.set_aside_day1 = tr.set_aside;
                // what the pool and the vault budgets could not hand out because of integer rounding
                stats.dust_day1 = (tr.pool_budget - tr.pool_paid) + (tr.vault_budget - tr.set_aside);
                assert!(
                    stats.dust_day1 < 4 * n_acc as u64 + 4,
                    "block {h}: rounding dust {} for {} accounts",
                    stats.dust_day1,
                    n_acc
                );
            }
        }
        st = ns;
    }
    // supply at the end: balances + vesting + the unpaid part of every vault tranche equals mined
    let mut total: u128 = 0;
    for (_, acc) in st.accounts() {
        total += acc.balance as u128;
        for &(_, left) in &acc.vesting {
            total += left as u128;
        }
        for &(gross, release) in &acc.held {
            let paid = if last_h >= release {
                gross as u128 * std::cmp::min(p.vault_drip_blocks as u128, (last_h - release) as u128 + 1)
                    / p.vault_drip_blocks as u128
            } else {
                0
            };
            total += gross as u128 - paid;
        }
    }
    assert_eq!(total, st.mined as u128, "supply: balances + vesting + held != mined");
    assert!(st.mined <= p.max_supply, "mined above max supply");
    stats
}

fn runs() -> usize {
    std::env::var("SIM_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10)
}

#[test]
fn payout_days_hold_supply_and_split() {
    let p = params();
    let mut rng = Rng(std::env::var("SIM_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20261209));
    let mut below_min = 0;
    let mut paid_runs = 0;
    let mut worst_dust = 0;
    let mut by_n: Vec<(usize, u64, u64)> = vec![];
    let n = runs();
    for k in 0..n {
        // account counts: first runs hit the edges 1, 2, 3, 4, 24, 25, then random 3-25
        let edge = [1usize, 2, 3, 4, 24, 25];
        let n_acc = if k < edge.len() {
            edge[k]
        } else {
            3 + rng.below(23) as usize
        };
        let days = if k % 5 == 4 { 9 } else { 3 }; // every fifth run goes past the 7-day window
        let s = run_one(&p, &mut rng, n_acc, days);
        if s.paying_days == 0 {
            below_min += 1;
            // with fewer than 3 users with a gain above the floor, the pile waits: pool and vault only grow
        } else {
            paid_runs += 1;
        }
        assert_eq!(
            s.paying_days, s.expected_paying_days,
            "run {k}: payout days differ from the independent count"
        );
        worst_dust = worst_dust.max(s.dust_day1);
        by_n.push((s.accounts, s.paid_pool_day1, s.set_aside_day1));
    }
    println!("payout sim: {n} runs (4 in 5 with 3 full 2,880-block days, 1 in 5 with 9 days, past the 7-day window), every invariant held every block");
    println!("  runs with a payout: {paid_runs}, runs where fewer than 3 accounts qualified (pile waits): {below_min}");
    println!("  worst rounding dust on a payout day: {worst_dust} base units (1e-8 GOOSE)");
    let first_paid = by_n.iter().find(|x| x.1 > 0);
    if let Some(x) = first_paid {
        println!(
            "  example day 1: {} accounts, pool paid {} units, vault set aside {} units",
            x.0, x.1, x.2
        );
    }
}
