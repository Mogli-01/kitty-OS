//! SHA-512 (FIPS 180-4 §6.4) — educational, not audited.
//!
//! The hash Ed25519 is built on (RFC 8032). Same structure as SHA-256
//! with 64-bit words, 80 rounds and 128-byte blocks. Streaming:
//! [`Sha512::new`] → [`Sha512::update`] → [`Sha512::finish`]; one-shot:
//! [`sha512`]. Only additions, rotations and bit operations: constant
//! time for any input.
//!
//! The constants were derived exactly as §4.2.3 and §5.3.5 define them
//! (the first 64 bits of the fractional parts of the cube roots of the
//! first 80 primes, and of the square roots of the first 8), with
//! integer roots, and checked against an independent implementation.

const K: [u64; 80] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
];

const H0: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];

/// Size of a digest in bytes.
pub const DIGEST_LEN: usize = 64;
const BLOCK: usize = 128;

/// Incremental SHA-512.
#[derive(Clone)]
pub struct Sha512 {
    state: [u64; 8],
    block: [u8; BLOCK],
    used: usize,
    /// Total length in bytes. The padding stores it in bits in 128 bits;
    /// a `u64` of bytes always fits there.
    total: u64,
}

impl Default for Sha512 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha512 {
    /// A fresh hash.
    pub const fn new() -> Self {
        Self {
            state: H0,
            block: [0; BLOCK],
            used: 0,
            total: 0,
        }
    }

    /// Feeds `data`.
    pub fn update(&mut self, mut data: &[u8]) {
        self.total = self.total.wrapping_add(data.len() as u64);
        while !data.is_empty() {
            let take = (BLOCK - self.used).min(data.len());
            let (head, rest) = data.split_at(take);
            if let Some(dst) = self.block.get_mut(self.used..self.used + take) {
                dst.copy_from_slice(head);
            }
            self.used += take;
            data = rest;
            if self.used == BLOCK {
                compress(&mut self.state, &self.block);
                self.used = 0;
            }
        }
    }

    /// The digest. The hash state and the buffered input are wiped.
    pub fn finish(mut self) -> [u8; DIGEST_LEN] {
        let bits = u128::from(self.total) << 3;
        let mut tail = [0u8; 2 * BLOCK];
        if let Some(dst) = tail.get_mut(..self.used) {
            dst.copy_from_slice(self.block.get(..self.used).unwrap_or(&[]));
        }
        if let Some(b) = tail.get_mut(self.used) {
            *b = 0x80;
        }
        // One block if the length (16 bytes) still fits after the 0x80.
        let len = if self.used < BLOCK - 16 {
            BLOCK
        } else {
            2 * BLOCK
        };
        if let Some(dst) = tail.get_mut(len - 16..len) {
            dst.copy_from_slice(&bits.to_be_bytes());
        }
        for block in tail.get(..len).unwrap_or(&[]).as_chunks::<BLOCK>().0 {
            compress(&mut self.state, block);
        }
        crate::wipe(&mut tail);
        crate::wipe(&mut self.block);
        let mut out = [0u8; DIGEST_LEN];
        for (o, s) in out.as_chunks_mut::<8>().0.iter_mut().zip(self.state) {
            *o = s.to_be_bytes();
        }
        out
    }
}

impl Drop for Sha512 {
    fn drop(&mut self) {
        // The state and the buffered block are derived from the message
        // (in Ed25519, the final state is the expanded secret key): wipe
        // them, also after `finish` (security review of D-082).
        self.state = [0; 8];
        core::hint::black_box(&self.state);
        crate::wipe(&mut self.block);
    }
}

fn compress(state: &mut [u64; 8], block: &[u8; BLOCK]) {
    let mut w = [0u64; 80];
    for (wi, chunk) in w.iter_mut().zip(block.as_chunks::<8>().0) {
        *wi = u64::from_be_bytes(*chunk);
    }
    for t in 16..80 {
        let s0 = w[t - 15].rotate_right(1) ^ w[t - 15].rotate_right(8) ^ (w[t - 15] >> 7);
        let s1 = w[t - 2].rotate_right(19) ^ w[t - 2].rotate_right(61) ^ (w[t - 2] >> 6);
        w[t] = w[t - 16]
            .wrapping_add(s0)
            .wrapping_add(w[t - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (k, wt) in K.iter().zip(w.iter()) {
        let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
        let ch = (e & f) ^ (!e & g);
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(*k)
            .wrapping_add(*wt);
        let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *s = s.wrapping_add(v);
    }
    // The message schedule holds message-derived words: wipe it.
    w = [0; 80];
    core::hint::black_box(&w);
}

/// One-shot SHA-512 of `data`.
pub fn sha512(data: &[u8]) -> [u8; DIGEST_LEN] {
    let mut h = Sha512::new();
    h.update(data);
    h.finish()
}

/// Parses 128 hex digits (test vectors).
const fn hex64(s: &str) -> [u8; DIGEST_LEN] {
    let b = s.as_bytes();
    let mut out = [0u8; DIGEST_LEN];
    let mut i = 0;
    while i < DIGEST_LEN {
        out[i] = (crate::sha256::nibble(b[2 * i]) << 4) | crate::sha256::nibble(b[2 * i + 1]);
        i += 1;
    }
    out
}

/// Known answers from NIST (FIPS 180-4 examples): the empty message,
/// "abc", the 896-bit two-block message, and that message fed byte by
/// byte. Used by the kernel at boot.
pub fn self_test() -> bool {
    const EMPTY: [u8; 64] = hex64(
        "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e",
    );
    const ABC: [u8; 64] = hex64(
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
    );
    const TWO_BLOCKS: [u8; 64] = hex64(
        "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909",
    );
    const MSG: &[u8] = b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";
    let mut streamed = Sha512::new();
    for b in MSG {
        streamed.update(core::slice::from_ref(b));
    }
    sha512(b"") == EMPTY
        && sha512(b"abc") == ABC
        && sha512(MSG) == TWO_BLOCKS
        && streamed.finish() == TWO_BLOCKS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Messages around the padding boundaries (111/112 bytes: whether the
    /// 16-byte length still fits in the last block), from an independent
    /// implementation (Python's hashlib).
    const VECTORS: &[(usize, &str)] = &[
        (
            0,
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e",
        ),
        (
            1,
            "7b54b66836c1fbdd13d2441d9e1434dc62ca677fb68f5fe66a464baadecdbd00576f8d6b5ac3bcc80844b7d50b1cc6603444bbe7cfcf8fc0aa1ee3c636d9e339",
        ),
        (
            111,
            "df79e18538ec82120d0eb59f92ade93fc786e47b5c622121a065503708882f7801fa4b115197504b74feb420ee58fb85718ab98a5bf461bf7f8897472c26be4d",
        ),
        (
            112,
            "d7377bc7047400daa33483946a6e2ec47609bc5f64b8309effd8d38b764b6ef250086511cc4cc9b4e5806613ecdf2a7b86ffcf0b9c88a571b869b32dfeca4b0a",
        ),
        (
            127,
            "82b7fc0e1e5d1bb8e56e25cef83ba1205d3b3b44c9efacb33b11b13ffc47d1502beb4b9cc885239d9a03a255757c582ee9aaa270c742f8bfd959228443704bf5",
        ),
        (
            128,
            "eb5119a4c3e176a3e0cb2bf8a6237bdc1e474f9f501f27c84284d2289b1ade3a5a1913236a2b771e0f435f2a9b17792eb23eb92248a199f991228ff65de55d09",
        ),
        (
            129,
            "06e68bf71185b1fda1d64bc8dc221aeaa9040b40d202d6030f840940ff2e530056550e68bd5d7a68d6fcf910077cd5b6c0befa877a436ddae766dd278592d2b6",
        ),
        (
            239,
            "511f3b02317c383e27eb7064cc6e1d721d2c0ffd7efb5cb70647f0655ea93288052d566892f4a1b14342adf14f96740e7433346b58d521d84fa8bcfae11ca9f8",
        ),
        (
            240,
            "774d6a1206485a1c2342cfddc586d2b0af9e78f4ed95b69ff18bf6fa3ecbe59fd7ae11bdc5afd460f44fd84b5af08016e8986b0474d1515148ef9d8068e8dede",
        ),
        (
            256,
            "ca6e7d0c2e4ae8774b65b1353a44154f9858ff2c6eb8c50c645eb37b39e37ad98184883dddacf1557a791307ad592e31e9d824c2c3e2da33b0f5e5a90d779316",
        ),
        (
            1000,
            "5c9833a6b6d14cabd5256ae50e9217163760d44bafa40d2e0e64ee13a2b74ec3f10d965a04c7381d12383c59ee449c75241303eb3806dcf1d8ca0c566fe1ed6a",
        ),
    ];

    fn message(n: usize) -> [u8; 1000] {
        let mut m = [0u8; 1000];
        for (i, b) in m.iter_mut().enumerate().take(n) {
            *b = ((i * 7 + n) % 256) as u8;
        }
        m
    }

    #[test]
    fn nist_vectors() {
        assert!(self_test());
    }

    #[test]
    fn padding_boundaries() {
        for (n, digest) in VECTORS {
            let m = message(*n);
            assert_eq!(sha512(&m[..*n]), hex64(digest), "length {n}");
        }
    }

    #[test]
    fn any_split_gives_the_same_digest() {
        for (n, digest) in VECTORS {
            let m = message(*n);
            for step in [1, 5, 64, 127, 128, 129] {
                let mut h = Sha512::new();
                for chunk in m[..*n].chunks(step) {
                    h.update(chunk);
                }
                assert_eq!(h.finish(), hex64(digest), "length {n}, step {step}");
            }
        }
    }

    #[test]
    fn million_a() {
        let mut h = Sha512::new();
        let chunk = [b'a'; 1000];
        for _ in 0..1000 {
            h.update(&chunk);
        }
        assert_eq!(
            h.finish(),
            hex64(
                "e718483d0ce769644e2e42c7bc15b4638e1f98b13b2044285632a803afa973ebde0ff244877ea60a4cb0432ce577c31beb009c5c2c49aa2e4eadb217ad8cc09b"
            )
        );
    }
}
