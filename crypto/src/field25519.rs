//! Arithmetic modulo p = 2²⁵⁵ − 19 (the field of Curve25519/Ed25519) —
//! educational, not audited.
//!
//! An element is five 51-bit limbs (`v = Σ lᵢ · 2^(51·i)`), so a product
//! of two limbs fits in a `u128` and 2²⁵⁵ folds back as 19. Limbs may
//! carry a few extra bits between operations (always < 2⁵⁴ at the inputs
//! of [`Fe::mul`]); [`Fe::to_bytes`] gives the unique canonical value.
//!
//! Verification only handles public data, so [`Fe::pow`] and the
//! comparisons may take data-dependent time. Signing (feature `sign`,
//! host only) handles secrets: it uses only `add`, `sub`, `mul`, the
//! carries (fixed loop counts), `invert` (its exponent p − 2 is public)
//! and [`Fe::select`] instead of a branch.

const MASK51: u64 = (1 << 51) - 1;

/// An element of GF(2²⁵⁵ − 19).
#[derive(Clone, Copy, Debug)]
pub struct Fe([u64; 5]);

impl Fe {
    pub const ZERO: Fe = Fe([0; 5]);
    pub const ONE: Fe = Fe([1, 0, 0, 0, 0]);

    /// A small constant.
    pub const fn from_u64(v: u64) -> Fe {
        Fe([v & MASK51, v >> 51, 0, 0, 0])
    }

    /// Propagates carries so every limb is < 2⁵¹, keeping the value mod p.
    /// Pass 1 can leave a large fold in limb 0, pass 2 at most 19 over
    /// 2⁵¹, and pass 3 then ends with every limb < 2⁵¹ (what `to_bytes`
    /// relies on).
    fn carry(mut l: [u128; 5]) -> Fe {
        let mut out = [0u64; 5];
        for _ in 0..3 {
            let mut c: u128 = 0;
            for limb in l.iter_mut() {
                *limb += c;
                c = *limb >> 51;
                *limb &= u128::from(MASK51);
            }
            l[0] += c * 19;
        }
        for (o, v) in out.iter_mut().zip(l) {
            *o = v as u64;
        }
        Fe(out)
    }

    pub fn add(&self, b: &Fe) -> Fe {
        let mut l = [0u128; 5];
        for (i, v) in l.iter_mut().enumerate() {
            *v = u128::from(self.0[i]) + u128::from(b.0[i]);
        }
        Fe::carry(l)
    }

    /// `self − b`, computed as `self + 2p − b` (2p limb by limb keeps every
    /// limb non-negative for carried inputs).
    pub fn sub(&self, b: &Fe) -> Fe {
        const TWO_P: [u64; 5] = [
            0x000f_ffff_ffff_ffda,
            0x000f_ffff_ffff_fffe,
            0x000f_ffff_ffff_fffe,
            0x000f_ffff_ffff_fffe,
            0x000f_ffff_ffff_fffe,
        ];
        let mut l = [0u128; 5];
        for (i, v) in l.iter_mut().enumerate() {
            *v = u128::from(self.0[i]) + u128::from(TWO_P[i]) - u128::from(b.0[i]);
        }
        Fe::carry(l)
    }

    pub fn neg(&self) -> Fe {
        Fe::ZERO.sub(self)
    }

    pub fn mul(&self, b: &Fe) -> Fe {
        let a = self.0.map(u128::from);
        let b = b.0.map(u128::from);
        let b19 = [b[1] * 19, b[2] * 19, b[3] * 19, b[4] * 19];
        Fe::carry([
            a[0] * b[0] + a[1] * b19[3] + a[2] * b19[2] + a[3] * b19[1] + a[4] * b19[0],
            a[0] * b[1] + a[1] * b[0] + a[2] * b19[3] + a[3] * b19[2] + a[4] * b19[1],
            a[0] * b[2] + a[1] * b[1] + a[2] * b[0] + a[3] * b19[3] + a[4] * b19[2],
            a[0] * b[3] + a[1] * b[2] + a[2] * b[1] + a[3] * b[0] + a[4] * b19[3],
            a[0] * b[4] + a[1] * b[3] + a[2] * b[2] + a[3] * b[1] + a[4] * b[0],
        ])
    }

    pub fn square(&self) -> Fe {
        self.mul(self)
    }

    /// `self^e`, `e` little-endian (variable time: public data only).
    pub fn pow(&self, e: &[u8; 32]) -> Fe {
        let mut r = Fe::ONE;
        for byte in e.iter().rev() {
            for bit in (0..8).rev() {
                r = r.square();
                if (byte >> bit) & 1 == 1 {
                    r = r.mul(self);
                }
            }
        }
        r
    }

    /// `self^(p−2) = 1/self` (0 for 0).
    pub fn invert(&self) -> Fe {
        // p − 2 = 2²⁵⁵ − 21.
        let mut e = [0xffu8; 32];
        e[0] = 0xeb;
        e[31] = 0x7f;
        self.pow(&e)
    }

    /// The canonical 32-byte little-endian encoding (value in [0, p)).
    pub fn to_bytes(self) -> [u8; 32] {
        let mut t = Fe::carry(self.0.map(u128::from)).0;
        // q = 1 if t ≥ p: adding 19 then carries out of 2²⁵⁵.
        let mut q = (t[0] + 19) >> 51;
        for limb in &t[1..] {
            q = (limb + q) >> 51;
        }
        t[0] += 19 * q;
        let mut c = 0;
        for limb in t.iter_mut() {
            *limb += c;
            c = *limb >> 51;
            *limb &= MASK51;
        }
        // (The carry out of limb 4 is the 2²⁵⁵ that was subtracted.)
        let mut out = [0u8; 32];
        let mut acc: u128 = 0;
        let mut bits = 0;
        let mut at = 0;
        for limb in t {
            acc |= u128::from(limb) << bits;
            bits += 51;
            while bits >= 8 && at < 32 {
                out[at] = acc as u8;
                acc >>= 8;
                bits -= 8;
                at += 1;
            }
        }
        if at < 32 {
            out[at] = acc as u8;
        }
        out
    }

    /// Parses 255 bits (the top bit of byte 31 is ignored). `None` if the
    /// value is not < p: only canonical encodings are accepted.
    pub fn from_bytes(b: &[u8; 32]) -> Option<Fe> {
        let mut acc: u128 = 0;
        let mut bits = 0;
        let mut limbs = [0u64; 5];
        let mut i = 0;
        for (at, &byte) in b.iter().enumerate() {
            let byte = if at == 31 { byte & 0x7f } else { byte };
            acc |= u128::from(byte) << bits;
            bits += 8;
            if bits >= 51 && i < 5 {
                limbs[i] = (acc as u64) & MASK51;
                acc >>= 51;
                bits -= 51;
                i += 1;
            }
        }
        if i < 5 {
            limbs[i] = acc as u64;
        }
        let fe = Fe(limbs);
        let mut canonical = *b;
        canonical[31] &= 0x7f;
        (fe.to_bytes() == canonical).then_some(fe)
    }

    pub fn is_zero(&self) -> bool {
        self.to_bytes() == [0; 32]
    }

    /// The low bit of the canonical value ("negative" in RFC 8032).
    pub fn is_odd(&self) -> bool {
        self.to_bytes()[0] & 1 == 1
    }

    pub fn equals(&self, b: &Fe) -> bool {
        self.to_bytes() == b.to_bytes()
    }

    /// `b` if `mask` is all ones, `a` if it is 0, with no branch: the
    /// choice may be secret (one bit of a signing scalar).
    #[cfg(feature = "sign")]
    pub fn select(a: &Fe, b: &Fe, mask: u64) -> Fe {
        let mut out = [0u64; 5];
        for ((o, x), y) in out.iter_mut().zip(a.0).zip(b.0) {
            *o = x ^ (mask & (x ^ y));
        }
        Fe(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_and_encoding() {
        for v in [1u64, 2, 19, 121_666, u64::MAX >> 13] {
            let x = Fe::from_u64(v);
            assert!(x.mul(&x.invert()).equals(&Fe::ONE), "{v}");
        }
        // p − 1 encodes as itself; p (as bytes) is refused.
        let mut p_minus_1 = [0xffu8; 32];
        p_minus_1[0] = 0xec;
        p_minus_1[31] = 0x7f;
        let m1 = Fe::from_bytes(&p_minus_1).map(|f| f.to_bytes());
        assert_eq!(m1, Some(p_minus_1));
        assert!(
            Fe::ONE
                .neg()
                .equals(&Fe::from_bytes(&p_minus_1).unwrap_or(Fe::ZERO))
        );
        let mut p = p_minus_1;
        p[0] = 0xed;
        assert!(Fe::from_bytes(&p).is_none());
        // 0 and p − 1 + 1 wrap to zero.
        assert!(Fe::ONE.neg().add(&Fe::ONE).is_zero());
    }
}
