//! 04 §2: next_target, and [`HeaderChain`], the view of one chain's headers that the rules need.
//! Mirrors `chain3/goose3/difficulty.py`.

use crate::bigint::U512;
use crate::hash::Hash;
use crate::params::Params;
use crate::pow::work_of_target;

/// The target the block at height h MUST carry (04 §2). `target_at(i)` and `time_at(i)` give the
/// target and time of the block at height i, for the heights the rule reads. None if one is missing.
pub fn next_target_at(
    p: &Params,
    h: u64,
    target_at: impl Fn(u64) -> Option<U512>,
    time_at: impl Fn(u64) -> Option<u64>,
) -> Option<[u8; 32]> {
    let start = U512::from_be32(&p.start_target);
    let r = h as i128 - p.genesis_height as i128; // the number of the block counted from the first block
    if r <= 2 {
        return Some(start.to_be32().unwrap());
    }
    // 04 §2 (issue 29): after the anchor block, ASERT
    if let Some(a) = p.asert_anchor_height().filter(|&a| h > a) {
        let time_delta = time_at(h - 1)? as i128 - time_at(a)? as i128;
        let height_delta = (h - 1 - a) as i128;
        return Some(
            asert_target(p, &target_at(a)?, time_delta, height_delta)
                .to_be32()
                .unwrap(),
        );
    }
    let n = std::cmp::min(r - 2, p.retarget_window as i128) as u64;
    let mut total = U512::ZERO;
    for i in h - n..h {
        total = total.add(&target_at(i)?);
    }
    let avg = total.divrem_u64(n).0;
    let want = p.block_time as i128 * n as i128;
    let mut span = time_at(h - 1)? as i128 - time_at(h - 1 - n)? as i128;
    span = span.max(want / 2);
    span = span.min(want * 2);
    // span is now between want // 2 and want * 2: positive (want >= 1) and below 2^66
    let x = mul_i128(&avg, span as u128).divrem_u128(want as u128);
    let limit = U512::from_be32(&p.pow_limit);
    let t = if x < limit { x } else { limit };
    let t = if t.is_zero() { U512::from_u64(1) } else { t };
    Some(t.to_be32().unwrap())
}

/// 04 §2 (issue 29): the ASERT rule (aserti3-2d of Bitcoin Cash): the anchor's target times
/// 2^((time_delta - BLOCK_TIME * height_delta) / ASERT_HALF_LIFE), with 2^x for x in [0, 1) by a cubic in 16-bit
/// fixed point. Both deltas run from the anchor block to the parent; floors throughout. Mirrors `asert_target` in
/// `chain3/goose3/difficulty.py`.
pub fn asert_target(p: &Params, anchor_target: &U512, time_delta: i128, height_delta: i128) -> U512 {
    let limit = U512::from_be32(&p.pow_limit);
    // times differ by less than 2^64 and heights by less than 2^64: the product fits in i128
    let exponent = ((time_delta - p.block_time as i128 * height_delta) * 65536).div_euclid(p.asert_half_life as i128);
    let shifts = exponent >> 16; // floor
    let frac = (exponent - (shifts << 16)) as u128; // 0 ..= 65535
    let factor = 65536u128
        + ((195_766_423_245_049u128 * frac
            + 971_821_376u128 * frac * frac
            + 5_127u128 * frac * frac * frac
            + (1u128 << 47))
            >> 48); // 65536 ..= 131071
    if shifts >= 256 {
        return limit; // at least 2^256: past any POW_LIMIT
    }
    let t = mul_i128(anchor_target, factor); // below 2^273
    let t = if shifts >= 16 {
        t.shl((shifts - 16) as u32)
    } else {
        t.shr((16 - shifts).min(512) as u32)
    };
    let t = if t < limit { t } else { limit };
    if t.is_zero() {
        U512::from_u64(1)
    } else {
        t
    }
}

fn mul_i128(a: &U512, m: u128) -> U512 {
    let lo = a.mul_u64(m as u64);
    let hi = a.mul_u64((m >> 64) as u64);
    // hi * 2^64
    let mut shifted = [0u64; 8];
    shifted[1..8].copy_from_slice(&hi.0[0..7]);
    assert!(hi.0[7] == 0, "U512 overflow");
    lo.add(&U512(shifted))
}

trait DivU128 {
    fn divrem_u128(&self, d: u128) -> U512;
}

impl DivU128 for U512 {
    fn divrem_u128(&self, d: u128) -> U512 {
        if d <= u64::MAX as u128 {
            self.divrem_u64(d as u64).0
        } else {
            self.div(&U512([d as u64, (d >> 64) as u64, 0, 0, 0, 0, 0, 0]))
        }
    }
}

/// Heights GENESIS_HEIGHT .. tip of one chain: ids, times and targets, and the chain work.
#[derive(Clone)]
pub struct HeaderChain {
    pub g0: u64,
    pub ids: Vec<Hash>,
    pub times: Vec<u64>,
    pub targets: Vec<[u8; 32]>,
    /// Chain work counts heights GENESIS_HEIGHT + 1 .. tip (04 §4).
    pub work: U512,
    /// A view that holds only the last headers (a node's) keeps the ASERT anchor block here, as
    /// (height, time, target), when it lies below `g0`: 04 §2 reads it for every block after it.
    pub anchor: Option<(u64, u64, [u8; 32])>,
}

impl HeaderChain {
    pub fn new(p: &Params) -> HeaderChain {
        HeaderChain {
            g0: p.genesis_height,
            ids: vec![p.chain_id()],
            times: vec![p.genesis_time],
            targets: vec![p.start_target],
            work: U512::ZERO,
            anchor: None,
        }
    }

    pub fn tip_height(&self) -> u64 {
        self.g0 + self.ids.len() as u64 - 1
    }
    pub fn tip_id(&self) -> Hash {
        *self.ids.last().unwrap()
    }
    pub fn tip_time(&self) -> u64 {
        *self.times.last().unwrap()
    }
    pub fn target_at(&self, h: u64) -> Option<U512> {
        if let Some((_, _, at)) = self.anchor.filter(|a| a.0 == h && h < self.g0) {
            return Some(U512::from_be32(&at));
        }
        h.checked_sub(self.g0)
            .and_then(|i| self.targets.get(i as usize))
            .map(U512::from_be32)
    }
    pub fn time_at(&self, h: u64) -> Option<u64> {
        if let Some((_, at, _)) = self.anchor.filter(|a| a.0 == h && h < self.g0) {
            return Some(at);
        }
        h.checked_sub(self.g0).and_then(|i| self.times.get(i as usize)).copied()
    }
    pub fn id_at(&self, h: u64) -> Option<Hash> {
        h.checked_sub(self.g0).and_then(|i| self.ids.get(i as usize)).copied()
    }

    /// next_target(P) with P the tip (04 §2).
    pub fn next_target(&self, p: &Params) -> [u8; 32] {
        next_target_at(p, self.tip_height() + 1, |i| self.target_at(i), |i| self.time_at(i))
            .expect("a header chain holds every height the rule reads")
    }

    /// Add the block that follows the tip.
    pub fn append(&mut self, block_id: Hash, time: u64, target: [u8; 32]) {
        self.ids.push(block_id);
        self.times.push(time);
        self.targets.push(target);
        self.work = self.work.add(&work_of_target(&U512::from_be32(&target)));
    }

    /// The same chain cut back to the block at `height`.
    pub fn truncated(&self, height: u64) -> HeaderChain {
        let n = (height - self.g0 + 1) as usize;
        let targets = self.targets[..n].to_vec();
        let work = targets[1..]
            .iter()
            .fold(U512::ZERO, |w, t| w.add(&work_of_target(&U512::from_be32(t))));
        HeaderChain {
            g0: self.g0,
            ids: self.ids[..n].to_vec(),
            times: self.times[..n].to_vec(),
            targets,
            work,
            anchor: self.anchor,
        }
    }
}
