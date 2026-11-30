//! ChaCha20-Poly1305 AEAD (RFC 8439 §2.8) — educational, not audited.
//!
//! Encrypts and authenticates in place: `seal` turns the plaintext into
//! ciphertext and returns a 16-byte tag over the associated data and the
//! ciphertext; `open` checks the tag **before** decrypting, in constant
//! time, and on a bad tag leaves the buffer as it was (ciphertext): no
//! unauthenticated plaintext ever comes out.
//!
//! The one-time Poly1305 key is ChaCha20 block 0 of (key, nonce); the
//! data uses blocks 1 and up. **Never reuse a nonce with the same key**:
//! it reveals the XOR of two plaintexts and lets an attacker forge tags.

use crate::chacha20::{self, CounterOverflow};
use crate::poly1305::{self, Poly1305};

/// Key size.
pub const KEY_LEN: usize = chacha20::KEY_LEN;
/// Nonce size (96 bits).
pub const NONCE_LEN: usize = chacha20::NONCE_LEN;
/// Tag size.
pub const TAG_LEN: usize = poly1305::TAG_LEN;

/// Why `open` refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The tag does not match: wrong key, nonce or data, or tampering.
    BadTag,
    /// The data is longer than one (key, nonce) can encrypt (~256 GiB).
    TooLong,
}

/// The Poly1305 tag over `aad` and `ciphertext` (RFC 8439 §2.8).
fn tag(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    ciphertext: &[u8],
) -> [u8; TAG_LEN] {
    let mut block0 = chacha20::block(key, 0, nonce);
    let mut otk = [0u8; poly1305::KEY_LEN];
    // No fallback path: a zero one-time key would make the tag forgeable
    // (security review of D-081).
    for (o, b) in otk.iter_mut().zip(block0.iter()) {
        *o = *b;
    }
    crate::wipe(&mut block0);
    let mut mac = Poly1305::new(&otk);
    crate::wipe(&mut otk);
    mac.update(aad);
    mac.pad16();
    mac.update(ciphertext);
    mac.pad16();
    mac.update(&(aad.len() as u64).to_le_bytes());
    mac.update(&(ciphertext.len() as u64).to_le_bytes());
    mac.finish()
}

/// Encrypts `data` in place and returns its tag. Refuses (without
/// touching `data`) if it is too long for one nonce.
pub fn seal(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    data: &mut [u8],
) -> Result<[u8; TAG_LEN], CounterOverflow> {
    chacha20::xor_stream(key, 1, nonce, data)?;
    Ok(tag(key, nonce, aad, data))
}

/// Checks `expected` over `aad` and the ciphertext in `data`, then
/// decrypts `data` in place. On any error `data` is unchanged.
pub fn open(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    data: &mut [u8],
    expected: &[u8; TAG_LEN],
) -> Result<(), OpenError> {
    // Same limit as `seal`, checked first so a long input is refused
    // before any work.
    let blocks = data.len().div_ceil(chacha20::BLOCK_LEN) as u64;
    if blocks > u64::from(u32::MAX) {
        return Err(OpenError::TooLong);
    }
    let mut actual = tag(key, nonce, aad, data);
    let ok = crate::ct_eq(&actual, expected);
    crate::wipe(&mut actual);
    if !ok {
        return Err(OpenError::BadTag);
    }
    chacha20::xor_stream(key, 1, nonce, data).map_err(|_| OpenError::TooLong)
}

/// Known answer from RFC 8439 §2.8.2 (seal, then open, then a tampered
/// byte refused). Used at boot.
pub fn self_test() -> bool {
    let mut key = [0u8; 32];
    for (i, k) in key.iter_mut().enumerate() {
        *k = 0x80 + i as u8;
    }
    let nonce: [u8; 12] = [
        0x07, 0x00, 0x00, 0x00, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47,
    ];
    let aad: [u8; 12] = [
        0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
    ];
    const PLAIN: &[u8; 114] = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
    const CIPHER_START: [u8; 16] = [
        0xd3, 0x1a, 0x8d, 0x34, 0x64, 0x8e, 0x60, 0xdb, 0x7b, 0x86, 0xaf, 0xbc, 0x53, 0xef, 0x7e,
        0xc2,
    ];
    const CIPHER_END: [u8; 2] = [0x61, 0x16];
    const TAG: [u8; 16] = [
        0x1a, 0xe1, 0x0b, 0x59, 0x4f, 0x09, 0xe2, 0x6a, 0x7e, 0x90, 0x2e, 0xcb, 0xd0, 0x60, 0x06,
        0x91,
    ];
    let mut data = *PLAIN;
    let Ok(t) = seal(&key, &nonce, &aad, &mut data) else {
        return false;
    };
    if t != TAG || data[..16] != CIPHER_START || data[data.len() - 2..] != CIPHER_END {
        return false;
    }
    let sealed = data;
    // A flipped ciphertext bit: refused, and the buffer stays sealed.
    data[0] ^= 1;
    let tampered = data;
    if open(&key, &nonce, &aad, &mut data, &TAG) != Err(OpenError::BadTag) || data != tampered {
        return false;
    }
    data = sealed;
    open(&key, &nonce, &aad, &mut data, &TAG).is_ok() && data == *PLAIN
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex<const N: usize>(s: &str) -> [u8; N] {
        let mut out = [0u8; N];
        for (i, o) in out.iter_mut().enumerate() {
            *o = u8::from_str_radix(s.get(2 * i..2 * i + 2).unwrap_or("00"), 16).unwrap_or(0);
        }
        out
    }

    /// The whole RFC 8439 §2.8.2 example, from tests/crypto/vectors.
    const KEY: &str = "808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f";
    const NONCE: &str = "070000004041424344454647";
    const AAD: &str = "50515253c0c1c2c3c4c5c6c7";
    const PLAIN: &str = "4c616469657320616e642047656e746c656d656e206f662074686520636c617373206f66202739393a204966204920636f756c64206f6666657220796f75206f6e6c79206f6e652074697020666f7220746865206675747572652c2073756e73637265656e20776f756c642062652069742e";
    const CIPHER: &str = "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc3ff4def08e4b7a9de576d26586cec64b6116";
    const TAG: &str = "1ae10b594f09e26a7e902ecbd0600691";

    #[test]
    fn rfc8439_vector() {
        assert!(self_test());
        let (key, nonce, aad) = (hex::<32>(KEY), hex::<12>(NONCE), hex::<12>(AAD));
        let mut data = hex::<114>(PLAIN);
        let tag = seal(&key, &nonce, &aad, &mut data);
        assert_eq!(tag, Ok(hex::<16>(TAG)));
        assert_eq!(data, hex::<114>(CIPHER));
        assert_eq!(open(&key, &nonce, &aad, &mut data, &hex::<16>(TAG)), Ok(()));
        assert_eq!(data, hex::<114>(PLAIN));
    }

    #[test]
    fn any_change_is_refused_and_leaves_the_data() {
        let (key, nonce, aad) = (hex::<32>(KEY), hex::<12>(NONCE), hex::<12>(AAD));
        let sealed = hex::<114>(CIPHER);
        let tag = hex::<16>(TAG);
        let mut other_aad = aad;
        other_aad[11] ^= 0x80;
        let mut other_nonce = nonce;
        other_nonce[0] ^= 1;
        let mut other_tag = tag;
        other_tag[15] ^= 1;
        let mut data = sealed;
        assert_eq!(
            open(&key, &nonce, &other_aad, &mut data, &tag),
            Err(OpenError::BadTag)
        );
        assert_eq!(
            open(&key, &other_nonce, &aad, &mut data, &tag),
            Err(OpenError::BadTag)
        );
        assert_eq!(
            open(&key, &nonce, &aad, &mut data, &other_tag),
            Err(OpenError::BadTag)
        );
        assert_eq!(
            open(&key, &nonce, &aad, &mut data[..113], &tag),
            Err(OpenError::BadTag)
        );
        assert_eq!(data, sealed);
    }

    #[test]
    fn empty_message_and_aad() {
        let key = [3u8; 32];
        let nonce = [5u8; 12];
        let mut data = [0u8; 0];
        let tag = seal(&key, &nonce, &[], &mut data);
        assert!(tag.is_ok());
        let tag = tag.unwrap_or([0; 16]);
        assert_eq!(open(&key, &nonce, &[], &mut data, &tag), Ok(()));
        assert_eq!(
            open(&key, &nonce, b"x", &mut data, &tag),
            Err(OpenError::BadTag)
        );
    }
}
