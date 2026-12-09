//! Launch simulation: drives the REAL difficulty rule (`HeaderChain::next_target`, 04 §2, with ASERT) of
//! goosecoin-main through many randomised scenarios on a simulated clock. No RandomX and no real waiting:
//! a block's real arrival gap is drawn from the exponential law for (hash rate, target), so a month of chain
//! runs in milliseconds. Tests only; no rule is changed.
//!
//! Run: `cargo test --release -p goose-rules --test sim_difficulty -- --nocapture`
//! `SIM_RUNS=N` sets the runs per group (default 20 per group so CI stays quick; the launch run used 400, seven groups). `SIM_SEED=S` changes the seed.

use goose_rules::bigint::U512;
use goose_rules::codec::from_hex;
use goose_rules::difficulty::HeaderChain;
use goose_rules::params::{Params, Values, MAIN_NET};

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
    fn exp(&mut self) -> f64 {
        -self.unit().ln()
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    /// log-uniform in [lo, hi]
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

fn to_f64(x: &U512) -> f64 {
    let b = x.bits();
    if b <= 64 {
        return x.0[0] as f64;
    }
    x.shr(b - 64).0[0] as f64 * 2f64.powi((b - 64) as i32)
}

#[derive(Clone, Copy, Debug)]
enum Stamp {
    /// max(real clock, parent + 1): what the node's template does
    Honest,
    /// parent + 1 s every block (stamps as early as the rule allows)
    Early,
    /// real clock + 120 s (the furthest ahead a node accepts, 07 §1)
    Late,
    /// random between parent + 1 and clock + 120
    Random,
    /// alternate Late and Early
    Zigzag,
}

struct Cfg {
    /// hash rate as a multiple of the start hash rate (2,000 H/s), as a function of real seconds since T0
    rate: Box<dyn Fn(f64) -> f64>,
    stamp: Stamp,
    /// share of the blocks that use `stamp` (the rest are honest)
    share: f64,
    blocks: usize,
    /// stop when the real clock passes this many seconds (or after `blocks`)
    horizon: f64,
}

struct Out {
    real_end: f64,
    max_gap_real: f64,
    /// mean real gap over the last 500 blocks
    tail_mean: f64,
    /// most blocks inside any 3,600 real seconds
    burst_1h: usize,
    /// blocks that followed their parent in under 5 real seconds, and the real seconds they took in all
    fast_blocks: usize,
    reals: Vec<f64>,
}

fn run(p: &Params, c: &Cfg, rng: &mut Rng) -> Out {
    let mut hc = HeaderChain::new(p);
    let start = to_f64(&U512::from_be32(&p.start_target));
    let limit = U512::from_be32(&p.pow_limit);
    let mut real = 0.0f64; // real seconds since T0
    let mut gaps: Vec<f64> = Vec::with_capacity(c.blocks);
    let mut reals: Vec<f64> = Vec::with_capacity(c.blocks);
    let mut max_gap_real = 0.0f64;
    for i in 0..c.blocks {
        let tgt = hc.next_target(p);
        let t = U512::from_be32(&tgt);
        assert!(!t.is_zero(), "difficulty target 0 at block {i}");
        assert!(t <= limit, "target above POW_LIMIT at block {i}");
        // mean real gap: 30 s * (start / target) / rate
        let gap = draw_gap(&*c.rate, real, 30.0 * start / to_f64(&t) * rng.exp());
        real += gap;
        // 07 §1: nodes hold a block stamped more than 120 s ahead of their clock, so a block can only be
        // accepted once the clock is within 120 s of its (parent + 1) stamp
        let floor = hc.tip_time() as f64 + 1.0 - 120.0 - T0 as f64;
        let gap = if real < floor {
            let g2 = gap + (floor - real);
            real = floor;
            g2
        } else {
            gap
        };
        gaps.push(gap);
        reals.push(real);
        max_gap_real = max_gap_real.max(gap);
        let clock = T0 as f64 + real;
        let parent = hc.tip_time();
        let mode = if rng.unit() < c.share { c.stamp } else { Stamp::Honest };
        let want = match mode {
            Stamp::Honest => clock as u64,
            Stamp::Early => 0,
            Stamp::Late => clock as u64 + 120,
            Stamp::Random => rng.range(0.0, clock - parent as f64 + 120.0).max(0.0) as u64 + parent,
            Stamp::Zigzag => {
                if i % 2 == 0 {
                    clock as u64 + 120
                } else {
                    0
                }
            }
        };
        let time = want.max(parent + 1);
        let mut id = [0u8; 32];
        id[..8].copy_from_slice(&(i as u64 + 1).to_le_bytes());
        hc.append(id, time, tgt);
        if real > c.horizon {
            break;
        }
    }
    let mut burst_1h = 0;
    let mut lo = 0;
    for hi in 0..reals.len() {
        while reals[hi] - reals[lo] > 3600.0 {
            lo += 1;
        }
        burst_1h = burst_1h.max(hi - lo + 1);
    }
    let tail: f64 = gaps.iter().rev().take(500).sum::<f64>() / 500f64.min(gaps.len() as f64);
    Out {
        real_end: real,
        max_gap_real,
        tail_mean: tail,
        burst_1h,
        fast_blocks: gaps.iter().filter(|&&g| g < 5.0).count(),
        reals,
    }
}

/// Real seconds until a block is found when the work needed is `w` seconds at rate 1 and the rate follows
/// `rate(real)`, checked every 60 s (the rate may change while a block is being looked for).
fn draw_gap(rate: &dyn Fn(f64) -> f64, real: f64, mut w: f64) -> f64 {
    let mut t = real;
    loop {
        let r = rate(t).max(1e-9);
        if w <= r * 60.0 {
            return t + w / r - real;
        }
        w -= r * 60.0;
        t += 60.0;
    }
}

fn runs() -> usize {
    std::env::var("SIM_RUNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20)
}
fn seed() -> u64 {
    std::env::var("SIM_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20261209)
}

struct Group {
    name: &'static str,
    n: usize,
    fails: Vec<String>,
    worst: String,
    worst_val: f64,
}
impl Group {
    fn new(name: &'static str) -> Group {
        Group {
            name,
            n: 0,
            fails: vec![],
            worst: String::new(),
            worst_val: -1.0,
        }
    }
    fn note(&mut self, val: f64, what: String) {
        if val > self.worst_val {
            self.worst_val = val;
            self.worst = what;
        }
    }
    fn report(&self) {
        println!(
            "GROUP {:<34} runs {:>4}  fail {:>3}  worst: {}",
            self.name,
            self.n,
            self.fails.len(),
            self.worst
        );
        for f in self.fails.iter().take(5) {
            println!("    FAIL {f}");
        }
    }
}

const DAY: f64 = 86_400.0;

/// First real time at or after `from` where 30 blocks in a row average 45 s or less; returns the delay.
fn recovery(o: &Out, from: f64) -> Option<f64> {
    let n = o.reals.len();
    let mut j = o.reals.iter().position(|&r| r >= from)?;
    while j + 30 < n {
        if (o.reals[j + 30] - o.reals[j]) / 30.0 <= 45.0 {
            return Some(o.reals[j + 30] - from);
        }
        j += 1;
    }
    None
}

/// Group 1: Launch rush: constant hash rate from 0.1x to 1000x of the start rate, two simulated weeks.
fn group_rush(p: &Params, rng: &mut Rng) -> Group {
    let mut g = Group::new("1 launch rush (0.1x-1000x)");
    for k in 0..runs() {
        let h = rng.log(0.1, 1000.0);
        let c = Cfg {
            rate: Box::new(move |_| h),
            stamp: Stamp::Honest,
            share: 0.0,
            blocks: 400_000,
            horizon: 14.0 * DAY,
        };
        let o = run(p, &c, rng);
        g.n += 1;
        let day1 = o.reals.iter().filter(|&&r| r < DAY).count();
        let day2 = o.reals.iter().filter(|&&r| (DAY..2.0 * DAY).contains(&r)).count();
        let ok = (26.0..=34.0).contains(&o.tail_mean)
            && (2_000..=3_800).contains(&day2)
            && day1 <= 3_400
            && o.max_gap_real < 3.0 * 3600.0;
        // worst = most blocks in the first 24 h beyond the 2,880 of a perfect day
        g.note(
            day1 as f64,
            format!(
                "most blocks in first 24 h: {day1} (rate {h:.0}x); best hour {} blocks; day 2 gave {day2}",
                o.burst_1h
            ),
        );
        if !ok {
            g.fails.push(format!(
                "run {k}: rate {h:.2}x tail {:.1}s day1 {day1} day2 {day2} maxgap {:.0}s",
                o.tail_mean, o.max_gap_real
            ));
        }
    }
    g
}

/// Group 2: Miners leave suddenly: rate falls to 0.2%..50% at a random real time; run a week past that.
fn group_leave(p: &Params, rng: &mut Rng) -> Group {
    let mut g = Group::new("2 miners leave suddenly");
    for k in 0..runs() {
        let h0 = rng.log(0.3, 300.0);
        let f = rng.log((0.01 / h0).max(0.002), 0.5); // never below 0.01x (20 H/s): POW_LIMIT floor, see notes
        let at = rng.range(600.0, 200_000.0);
        let c = Cfg {
            rate: Box::new(move |t| if t < at { h0 } else { h0 * f }),
            stamp: Stamp::Honest,
            share: 0.0,
            blocks: 600_000,
            horizon: at + 10.0 * DAY,
        };
        let o = run(p, &c, rng);
        g.n += 1;
        let rec = recovery(&o, at);
        // expected wait for the first block after the drop at the old difficulty is 30/f seconds; allow 10x that
        let intrinsic = 30.0 / f;
        let ok = (26.0..=34.0).contains(&o.tail_mean)
            && rec.is_some_and(|r| r < 4.0 * DAY)
            && o.max_gap_real < 10.0 * intrinsic.max(600.0);
        g.note(
            rec.unwrap_or(1e9),
            format!(
                "slowest back to 30 s blocks: {:.1} h (rate {h0:.1}x -> {:.4}x), longest stall {:.1} h",
                rec.unwrap_or(1e9) / 3600.0,
                h0 * f,
                o.max_gap_real / 3600.0
            ),
        );
        if !ok {
            g.fails.push(format!(
                "run {k}: {h0:.1}x -> x{f:.4} tail {:.1}s recovery {rec:?} maxgap {:.0}s",
                o.tail_mean, o.max_gap_real
            ));
        }
    }
    g
}

/// Group 3: Random spikes and drops, every 50-20,000 real seconds, factors up to 30x either way, floor 0.05x, cap 2000x.
/// Finishes with 3 days at a steady rate so the chain must come back to 30 s.
fn group_spikes(p: &Params, rng: &mut Rng) -> Group {
    let mut g = Group::new("3 hash-rate spikes and drops");
    for k in 0..runs() {
        let mut t = 0.0;
        let mut h = rng.log(0.2, 100.0);
        let mut steps = vec![(0.0, h)];
        let mut worst_drop = 1.0f64;
        while t < 20.0 * DAY {
            t += rng.log(50.0, 20_000.0);
            let nh = (h * rng.log(1.0 / 30.0, 30.0)).clamp(0.05, 2000.0);
            worst_drop = worst_drop.max(h / nh);
            h = nh;
            steps.push((t, h));
        }
        let end = t;
        // the biggest fall over any stretch of steps within 20,000 s: a stall that long is physics, not a fault
        let mut worst_cum = 1.0f64;
        for i in 0..steps.len() {
            for j in i + 1..steps.len() {
                if steps[j].0 - steps[i].0 > 20_000.0 {
                    break;
                }
                worst_cum = worst_cum.max(steps[i..=j].iter().map(|x| x.1).fold(0.0, f64::max) / steps[j].1);
            }
        }
        let hfinal = rng.log(0.5, 50.0);
        let drop_final = h / hfinal;
        steps.push((end, hfinal));
        let steps2 = steps.clone();
        let c = Cfg {
            rate: Box::new(move |t| steps2.iter().rev().find(|s| s.0 <= t).map_or(1.0, |s| s.1)),
            stamp: Stamp::Honest,
            share: 0.0,
            blocks: 800_000,
            horizon: end + 3.0 * DAY + 10.0 * 30.0 * drop_final.max(1.0),
        };
        let o = run(p, &c, rng);
        g.n += 1;
        let rec = recovery(&o, end);
        let ok = rec.is_some_and(|r| r < 3.0 * DAY + 6.0 * 30.0 * drop_final.max(1.0))
            && o.tail_mean < 40.0
            && o.max_gap_real < 10.0 * 30.0 * worst_cum.max(drop_final) + 3600.0;
        g.note(
            o.max_gap_real,
            format!(
                "longest stall {:.1} h (a {worst_cum:.0}x fall inside 20,000 s; single step {worst_drop:.0}x)",
                o.max_gap_real / 3600.0
            ),
        );
        if !ok {
            g.fails
                .push(format!("run {k}: recovery {rec:?} tail {:.1}s", o.tail_mean));
        }
    }
    g
}

/// Group 4: Timestamp games: a miner with 5%..100% of the hash power stamps early / late / random / zigzag.
/// Metric: real blocks per day over the last 3 days of 8 simulated against the honest 2,880.
fn group_time(p: &Params, rng: &mut Rng) -> Group {
    let mut g = Group::new("4 timestamp games (minority <=45%)");
    let mut maj = Group::new("4b timestamp games (majority >50%)");
    for k in 0..runs() {
        let stamp = [Stamp::Early, Stamp::Late, Stamp::Random, Stamp::Zigzag][k % 4];
        let majority = k % 2 == 1;
        let share = if majority {
            rng.range(0.55, 1.0)
        } else {
            rng.range(0.05, 0.45)
        };
        let h = rng.log(0.5, 200.0);
        let c = Cfg {
            rate: Box::new(move |_| h),
            stamp,
            share,
            blocks: 600_000,
            horizon: 8.0 * DAY,
        };
        let o = run(p, &c, rng);
        let n = o.reals.len();
        // blocks per day in the last 3 days
        let last = *o.reals.last().unwrap();
        let cnt = o.reals.iter().filter(|&&r| r > last - 3.0 * DAY).count();
        let per_day = cnt as f64 / 3.0;
        let gain = per_day / 2880.0 - 1.0;
        let dead = o.max_gap_real > 2.0 * DAY;
        let _ = n;
        let line = format!(
            "{:?} share {share:.2}: {:+.1}% blocks/day vs 2,880 (rate {h:.1}x), longest gap {:.1} h",
            stamp,
            gain * 100.0,
            o.max_gap_real / 3600.0
        );
        if majority {
            maj.n += 1;
            maj.note(gain.abs() + if dead { 100.0 } else { 0.0 }, line);
        } else {
            g.n += 1;
            // pass: within +/-10% of 2,880 blocks a day and no gap over 3 h
            let ok = gain.abs() < 0.10 && o.max_gap_real < 3.0 * 3600.0;
            g.note(gain.abs(), line.clone());
            if !ok {
                g.fails.push(format!("run {k}: {line}"));
            }
        }
    }
    // the majority group is information only (spec 04 section 5: a majority miner can bend time)
    println!("INFO  {:<34} runs {:>4}  worst: {}", maj.name, maj.n, maj.worst);
    g.n += maj.n;
    g
}

/// Group 5: Long stalls: the whole network goes (rate x 1/100 .. 1/20,000), stays away 1 h-10 days, then comes back
/// at the old rate. After the comeback the chain must be back to 30 s blocks and the catch-up burst measured.
fn group_stall(p: &Params, rng: &mut Rng) -> Group {
    let mut g = Group::new("5 long stalls and comebacks");
    for k in 0..runs() {
        let h0 = rng.log(1.0, 100.0);
        let f = rng.log(1.0 / 20_000.0, 1.0 / 100.0);
        let at = rng.range(DAY, 400_000.0);
        let back = at + rng.range(3_600.0, 10.0 * DAY);
        let c = Cfg {
            rate: Box::new(move |t| if t < at || t >= back { h0 } else { h0 * f }),
            stamp: Stamp::Honest,
            share: 0.0,
            blocks: 900_000,
            horizon: back + 10.0 * DAY,
        };
        let o = run(p, &c, rng);
        g.n += 1;
        let ok = (26.0..=34.0).contains(&o.tail_mean) && o.burst_1h <= 3_730;
        g.note(o.fast_blocks as f64, format!("busiest hour after a comeback: {} blocks (cap ~3,600 by the 120 s future rule), {} blocks under 5 s apart; away {:.1} d at x{f:.5}", o.burst_1h, o.fast_blocks, (back - at) / DAY));
        if !ok {
            g.fails.push(format!(
                "run {k}: tail {:.1}s burst {} (x{f:.5}, {:.0}s away)",
                o.tail_mean,
                o.burst_1h,
                back - at
            ));
        }
    }
    g
}

/// Group 6: Block 242 handover: rate changes at 0.5-11 real hours (around block 242 at most start rates), rush and drop
/// both. Checks the jump of the target across blocks 242/243 and that the chain settles.
fn group_handover(p: &Params, rng: &mut Rng) -> Group {
    let mut g = Group::new("6 block-242 handover");
    let a = p.asert_anchor_height().unwrap() as usize;
    for k in 0..runs() {
        let h0 = rng.log(0.2, 400.0);
        let h1 = (h0 * rng.log(1.0 / 50.0, 50.0)).clamp(0.05, 2000.0);
        let at = rng.range(1_800.0, 40_000.0);
        let c = Cfg {
            rate: Box::new(move |t| if t < at { h0 } else { h1 }),
            stamp: Stamp::Honest,
            share: 0.0,
            blocks: 400_000,
            horizon: at + 6.0 * DAY,
        };
        let mut hc = HeaderChain::new(p);
        let start = to_f64(&U512::from_be32(&p.start_target));
        let mut real = 0.0f64;
        let (mut before, mut after) = (0.0, 0.0);
        for i in 0..(a + 3) {
            let tgt = hc.next_target(p);
            let t = to_f64(&U512::from_be32(&tgt));
            if i + 1 == a {
                before = t;
            }
            if i == a {
                after = t;
            }
            real += draw_gap(&*c.rate, real, 30.0 * start / t * rng.exp());
            let floor = hc.tip_time() as f64 + 1.0 - 120.0 - T0 as f64;
            real = real.max(floor);
            let time = ((T0 as f64 + real) as u64).max(hc.tip_time() + 1);
            let mut id = [0u8; 32];
            id[..8].copy_from_slice(&(i as u64 + 1).to_le_bytes());
            hc.append(id, time, tgt);
        }
        g.n += 1;
        let jump = (after / before).max(before / after);
        let o = run(p, &c, rng);
        let ok = jump < 4.0 && jump.is_finite() && (26.0..=34.0).contains(&o.tail_mean);
        g.note(
            jump,
            format!(
                "largest target jump across block 242: x{jump:.2}; slowest tail {:.1} s (rate {h0:.1}x -> {h1:.1}x)",
                o.tail_mean
            ),
        );
        if !ok {
            g.fails.push(format!(
                "run {k}: jump x{jump:.2} tail {:.1}s ({h0:.1}x -> {h1:.1}x)",
                o.tail_mean
            ));
        }
        // same chain, constant rate 0.2x-50x: the 60 blocks after the handover run at the steady pace (factor 2)
        let hc_rate = rng.log(0.2, 50.0);
        let c2 = Cfg {
            rate: Box::new(move |_| hc_rate),
            stamp: Stamp::Honest,
            share: 0.0,
            blocks: 3_000,
            horizon: 6.0 * DAY,
        };
        let o2 = run(p, &c2, rng);
        let after: f64 = (o2.reals[a + 60] - o2.reals[a]) / 60.0;
        let tail = o2.tail_mean;
        let ratio = after / tail;
        g.n += 1;
        g.note(
            (ratio.max(1.0 / ratio)).max(0.0),
            format!(
                "worst pace after block 242 vs steady: x{:.2} ({hc_rate:.1}x rate)",
                ratio.max(1.0 / ratio)
            ),
        );
        if !(0.5..=2.0).contains(&ratio) {
            g.fails.push(format!(
                "run {k}: pace after 242 {after:.1}s vs steady {tail:.1}s ({hc_rate:.1}x)"
            ));
        }
    }
    g
}

/// Group 7: Below the floor: POW_LIMIT is 234x easier than START_TARGET, so under 0.0043x (about 8.5 H/s in all) the chain cannot
/// hold 30 s. Hash rate of 0.001x-0.01x for 1-5 days at the start, then 1x-50x: the chain must come back to 30 s.
fn group_floor(p: &Params, rng: &mut Rng) -> Group {
    let mut g = Group::new("7 below the POW_LIMIT floor, then normal");
    for k in 0..runs() {
        let lo = rng.log(0.001, 0.01);
        let days = rng.range(1.0, 5.0) * DAY;
        let hi = rng.log(1.0, 50.0);
        let c = Cfg {
            rate: Box::new(move |t| if t < days { lo } else { hi }),
            stamp: Stamp::Honest,
            share: 0.0,
            blocks: 900_000,
            horizon: days + 8.0 * DAY,
        };
        let o = run(p, &c, rng);
        g.n += 1;
        let rec = recovery(&o, days);
        let ok = (26.0..=34.0).contains(&o.tail_mean) && rec.is_some_and(|r| r < 3.0 * DAY);
        g.note(
            rec.unwrap_or(1e9),
            format!(
                "slowest back to 30 s blocks after the floor: {:.1} h ({lo:.4}x for {:.1} d, then {hi:.1}x)",
                rec.unwrap_or(1e9) / 3600.0,
                days / DAY
            ),
        );
        if !ok {
            g.fails.push(format!(
                "run {k}: {lo:.4}x then {hi:.1}x tail {:.1}s recovery {rec:?}",
                o.tail_mean
            ));
        }
    }
    g
}

#[test]
fn launch_simulations() {
    let p = params();
    let mut rng = Rng(seed());
    let groups = vec![
        group_rush(&p, &mut rng),
        group_leave(&p, &mut rng),
        group_spikes(&p, &mut rng),
        group_time(&p, &mut rng),
        group_stall(&p, &mut rng),
        group_handover(&p, &mut rng),
        group_floor(&p, &mut rng),
    ];
    let total: usize = groups.iter().map(|g| g.n).sum();
    let bad: usize = groups.iter().map(|g| g.fails.len()).sum();
    println!("TOTAL {total} runs, {bad} failed (seed {})", seed());
    for g in &groups {
        g.report();
    }
    assert_eq!(bad, 0);
}

/// Garbage in: random targets and times (any u64 gaps, targets up to POW_LIMIT, any heights past the anchor)
/// must never panic, never give 0 or above POW_LIMIT.
#[test]
fn rule_never_panics_or_leaves_range() {
    let p = params();
    let limit = U512::from_be32(&p.pow_limit);
    let mut rng = Rng(seed() ^ 0xABCD);
    let n = runs() * 50;
    for _ in 0..n {
        let h = 250 + (rng.next() % 5_000);
        let big = rng.next() % 4;
        let t0 = rng.next() >> 2;
        let mut times = vec![];
        let mut cur = t0;
        for _ in 0..=h {
            let step = match big {
                0 => 1 + rng.next() % 60,
                1 => 1 + rng.next() % 1_000_000,
                2 => 1 + rng.next() % (1u64 << 40),
                _ => 1 + rng.next() % (1u64 << 61),
            };
            cur = cur.saturating_add(step);
            times.push(cur);
        }
        let tg: Vec<U512> = (0..=h)
            .map(|_| {
                let bits = 1 + (rng.next() % (limit.bits() as u64)) as u32;
                let mut x = U512::pow2(bits - 1);
                x = x.add(&U512::from_u64(rng.next() % 1000));
                if x > limit {
                    limit
                } else {
                    x
                }
            })
            .collect();
        let r = goose_rules::difficulty::next_target_at(
            &p,
            h,
            |i| tg.get(i as usize).copied(),
            |i| times.get(i as usize).copied(),
        );
        let t = U512::from_be32(&r.unwrap());
        assert!(!t.is_zero() && t <= limit);
    }
    println!("fuzz: {n} random-input calls, no panic, target always in [1, POW_LIMIT]");
}

/// Probe one scenario and print it: `SIM_PROBE=h0,f,at cargo test ... probe -- --ignored --nocapture`
#[test]
#[ignore]
fn probe() {
    let p = params();
    let s = std::env::var("SIM_PROBE").unwrap_or("0.4,0.002,5000".into());
    let v: Vec<f64> = s.split(',').map(|x| x.parse().unwrap()).collect();
    let (h0, f, at) = (v[0], v[1], v[2]);
    let c = Cfg {
        rate: Box::new(move |t| if t < at { h0 } else { h0 * f }),
        stamp: Stamp::Honest,
        share: 0.0,
        blocks: 600_000,
        horizon: at + 10.0 * DAY,
    };
    let mut rng = Rng(7);
    let o = run(&p, &c, &mut rng);
    let n = o.reals.len();
    println!(
        "blocks {n}, end {:.1} d, tail {:.1}s, maxgap {:.1} h",
        o.real_end / DAY,
        o.tail_mean,
        o.max_gap_real / 3600.0
    );
    for i in (0..n).step_by((n / 25).max(1)) {
        println!("  block {i:>6}  real {:>8.1} h", o.reals[i] / 3600.0);
    }
}
