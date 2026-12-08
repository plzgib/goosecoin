//! A small unsigned integer of 512 bits for the target and chain work rules (04 §2, §4), which need
//! more than 256 bits (`widths.py`: avg * span needs about 300 bits, chain work about 320).
//! Only what those rules use: compare, add, multiply and divide by a u64, divide by another value, shifts,
//! and the conversions. Limbs are little-endian u64.

use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct U512(pub [u64; 8]);

impl U512 {
    pub const ZERO: U512 = U512([0; 8]);

    pub fn from_u64(x: u64) -> U512 {
        let mut l = [0; 8];
        l[0] = x;
        U512(l)
    }

    /// 2^n for n < 512.
    pub fn pow2(n: u32) -> U512 {
        assert!(n < 512);
        let mut l = [0; 8];
        l[(n / 64) as usize] = 1u64 << (n % 64);
        U512(l)
    }

    /// be(bytes) of 32 bytes.
    pub fn from_be32(b: &[u8; 32]) -> U512 {
        let mut l = [0; 8];
        for i in 0..4 {
            let mut w = [0u8; 8];
            w.copy_from_slice(&b[32 - 8 * (i + 1)..32 - 8 * i]);
            l[i] = u64::from_be_bytes(w);
        }
        U512(l)
    }

    /// The 32 big-endian bytes, or None if the value needs more than 256 bits.
    pub fn to_be32(&self) -> Option<[u8; 32]> {
        if self.0[4..].iter().any(|&x| x != 0) {
            return None;
        }
        let mut out = [0u8; 32];
        for i in 0..4 {
            out[32 - 8 * (i + 1)..32 - 8 * i].copy_from_slice(&self.0[i].to_be_bytes());
        }
        Some(out)
    }

    /// Big-endian bytes of any length up to 64 (leading zeros allowed); None if longer.
    pub fn from_be_slice(b: &[u8]) -> Option<U512> {
        let b = &b[b.iter().position(|&x| x != 0).unwrap_or(b.len())..];
        if b.len() > 64 {
            return None;
        }
        let mut full = [0u8; 64];
        full[64 - b.len()..].copy_from_slice(b);
        let mut l = [0; 8];
        for i in 0..8 {
            let mut w = [0u8; 8];
            w.copy_from_slice(&full[64 - 8 * (i + 1)..64 - 8 * i]);
            l[i] = u64::from_be_bytes(w);
        }
        Some(U512(l))
    }

    /// The shortest big-endian bytes (none for zero), as Python's `to_bytes((bit_length + 7) // 8)`.
    pub fn to_be_min(&self) -> Vec<u8> {
        let mut full = Vec::with_capacity(64);
        for i in (0..8).rev() {
            full.extend_from_slice(&self.0[i].to_be_bytes());
        }
        let n = (self.bits() as usize).div_ceil(8);
        full[64 - n..].to_vec()
    }

    pub fn is_zero(&self) -> bool {
        self.0.iter().all(|&x| x == 0)
    }

    pub fn bits(&self) -> u32 {
        for i in (0..8).rev() {
            if self.0[i] != 0 {
                return 64 * i as u32 + 64 - self.0[i].leading_zeros();
            }
        }
        0
    }

    /// Panics on overflow past 512 bits (no rule comes near it).
    pub fn add(&self, o: &U512) -> U512 {
        let mut out = [0u64; 8];
        let mut carry = 0u128;
        for i in 0..8 {
            let s = self.0[i] as u128 + o.0[i] as u128 + carry;
            out[i] = s as u64;
            carry = s >> 64;
        }
        assert!(carry == 0, "U512 overflow");
        U512(out)
    }

    pub fn sub(&self, o: &U512) -> U512 {
        let mut out = [0u64; 8];
        let mut borrow = 0i128;
        for i in 0..8 {
            let mut d = self.0[i] as i128 - o.0[i] as i128 - borrow;
            if d < 0 {
                d += 1i128 << 64;
                borrow = 1;
            } else {
                borrow = 0;
            }
            out[i] = d as u64;
        }
        assert!(borrow == 0, "U512 underflow");
        U512(out)
    }

    pub fn mul_u64(&self, m: u64) -> U512 {
        let mut out = [0u64; 8];
        let mut carry = 0u128;
        for i in 0..8 {
            let p = self.0[i] as u128 * m as u128 + carry;
            out[i] = p as u64;
            carry = p >> 64;
        }
        assert!(carry == 0, "U512 overflow");
        U512(out)
    }

    /// (quotient, remainder) of a division by a u64 that is not 0.
    pub fn divrem_u64(&self, d: u64) -> (U512, u64) {
        assert!(d != 0);
        let mut out = [0u64; 8];
        let mut rem = 0u128;
        for i in (0..8).rev() {
            let cur = (rem << 64) | self.0[i] as u128;
            out[i] = (cur / d as u128) as u64;
            rem = cur % d as u128;
        }
        (U512(out), rem as u64)
    }

    /// self * 2^n, for a value that stays below 2^512 (bits shifted past 2^512 are dropped).
    pub fn shl(&self, n: u32) -> U512 {
        if n >= 512 {
            return U512::ZERO;
        }
        let (w, b) = ((n / 64) as usize, n % 64);
        let mut out = [0u64; 8];
        for i in (w..8).rev() {
            out[i] = self.0[i - w] << b;
            if b > 0 && i > w {
                out[i] |= self.0[i - w - 1] >> (64 - b);
            }
        }
        U512(out)
    }

    /// self // 2^n.
    pub fn shr(&self, n: u32) -> U512 {
        if n >= 512 {
            return U512::ZERO;
        }
        let (w, b) = ((n / 64) as usize, n % 64);
        let mut out = [0u64; 8];
        for i in 0..8 - w {
            out[i] = self.0[i + w] >> b;
            if b > 0 && i + w + 1 < 8 {
                out[i] |= self.0[i + w + 1] << (64 - b);
            }
        }
        U512(out)
    }

    fn shl1(&self) -> U512 {
        let mut out = [0u64; 8];
        let mut carry = 0;
        for i in 0..8 {
            out[i] = (self.0[i] << 1) | carry;
            carry = self.0[i] >> 63;
        }
        U512(out)
    }

    fn bit(&self, n: u32) -> bool {
        self.0[(n / 64) as usize] >> (n % 64) & 1 == 1
    }

    /// Floor division by a value that is not 0 (bit by bit; it runs once per block header).
    pub fn div(&self, d: &U512) -> U512 {
        assert!(!d.is_zero());
        let mut q = U512::ZERO;
        let mut r = U512::ZERO;
        for i in (0..self.bits()).rev() {
            r = r.shl1();
            if self.bit(i) {
                r.0[0] |= 1;
            }
            if r >= *d {
                r = r.sub(d);
                q.0[(i / 64) as usize] |= 1u64 << (i % 64);
            }
        }
        q
    }

    /// The decimal digits.
    pub fn to_decimal(&self) -> String {
        if self.is_zero() {
            return "0".into();
        }
        const TEN19: u64 = 10_000_000_000_000_000_000;
        let mut parts = Vec::new();
        let mut v = *self;
        while !v.is_zero() {
            let (q, r) = v.divrem_u64(TEN19);
            parts.push(r);
            v = q;
        }
        let mut s = parts.pop().unwrap().to_string();
        for p in parts.iter().rev() {
            s.push_str(&format!("{p:019}"));
        }
        s
    }
}

impl PartialOrd for U512 {
    fn partial_cmp(&self, o: &U512) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for U512 {
    fn cmp(&self, o: &U512) -> Ordering {
        for i in (0..8).rev() {
            match self.0[i].cmp(&o.0[i]) {
                Ordering::Equal => continue,
                x => return x,
            }
        }
        Ordering::Equal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_values_match_u128() {
        let vals = [0u128, 1, 2, 7, 1 << 63, (1 << 64) + 5, u128::MAX / 3, u128::MAX];
        for &a in &vals {
            let ua = U512([a as u64, (a >> 64) as u64, 0, 0, 0, 0, 0, 0]);
            for &b in &vals {
                if b == 0 {
                    continue;
                }
                let ub = U512([b as u64, (b >> 64) as u64, 0, 0, 0, 0, 0, 0]);
                let q = ua.div(&ub);
                assert_eq!(q.0[0] as u128 | (q.0[1] as u128) << 64, a / b);
            }
            assert_eq!(ua.to_decimal(), a.to_string());
        }
    }

    #[test]
    fn work_of_target_one() {
        let w = U512::pow2(256).div(&U512::from_u64(2));
        assert_eq!(w, U512::pow2(255));
    }
}
