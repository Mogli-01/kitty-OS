//! Signed program images (Phase 16, D-084).
//!
//! A signed image is the ELF file followed by an 80-byte trailer:
//!
//! | offset from the end | bytes | field |
//! |---|---|---|
//! | −80 | 64 | Ed25519 signature |
//! | −16 | 8 | magic `KITTYSIG` |
//! | −8 | 4 | version, u32 LE = 1 |
//! | −4 | 4 | reserved, 0 |
//!
//! The signature covers `"kitty-os signed elf v1\0" ‖ SHA-512(ELF)`: the
//! domain string keeps a signature made for anything else from ever
//! verifying here, and hashing first means a 16 MiB image never has to
//! be copied next to the string. ELF loaders ignore bytes after the
//! segments, so the ELF part is unchanged.
//!
//! Verification is strict (`kitty_crypto::ed25519`, D-083) and the key is
//! the one built into the kernel: whoever chooses the key chooses what
//! runs, so it never comes from the image or from user space.
//!
//! **Enforced by type:** the loader (`spawn`, `spawn_from_kernel`) only
//! takes a [`VerifiedImage`], and outside this module the only ways to
//! get one are [`Verified::image`] (after [`verify_trusted`]) and
//! [`VerifiedImage::kernel_built`], visible only inside `proc` for the
//! self-tests that build ELFs in the kernel itself.

use alloc::vec::Vec;

use kitty_crypto::ed25519;
use kitty_crypto::sha512::Sha512;

/// Bytes added after the ELF file.
pub const TRAILER_LEN: usize = 80;
const MAGIC: &[u8; 8] = b"KITTYSIG";
const VERSION: u32 = 1;
/// What the signature binds the hash to.
const DOMAIN: &[u8] = b"kitty-os signed elf v1\0";

/// The public key of this build (D-084): `KITTY_SIGNING_PUBKEY`, 64 hex
/// digits, set by `cargo xtask` from the machine's signing key. A kernel
/// built without it (plain `cargo build`, clippy, an IDE) trusts **no**
/// key and refuses every program: there is never a fallback key. A
/// malformed value fails the build.
pub const TRUSTED_KEY: Option<[u8; 32]> = match option_env!("KITTY_SIGNING_PUBKEY") {
    Some(hex) => Some(parse_key(hex)),
    None => None,
};

// The self-test's throwaway key must never be the trusted one.
const _: () = assert!(
    !matches!(TRUSTED_KEY, Some(key) if same_key(&key, &TEST_KEY)),
    "KITTY_SIGNING_PUBKEY is the self-test key"
);

const fn parse_key(hex: &str) -> [u8; 32] {
    const fn nibble(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => panic!("KITTY_SIGNING_PUBKEY must be 64 hex digits"),
        }
    }
    let b = hex.as_bytes();
    assert!(b.len() == 64, "KITTY_SIGNING_PUBKEY must be 64 hex digits");
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        out[i] = (nibble(b[2 * i]) << 4) | nibble(b[2 * i + 1]);
        i += 1;
    }
    out
}

const fn same_key(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut i = 0;
    while i < 32 {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Why an image was refused (all map to `E_BADSIG`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignatureError {
    /// No trailer: too short, or the magic is missing.
    Unsigned,
    /// A trailer of a version or layout this kernel does not know.
    UnknownFormat,
    /// The signature does not verify under the trusted key.
    Invalid,
    /// This kernel was built without a trusted key.
    NoTrustedKey,
}

/// An ELF image the loader may run: its signature was checked against
/// the build's key, or it was built by the kernel itself for a self-test.
/// It holds only the ELF part, never the trailer, so no segment can ever
/// come from unsigned bytes.
#[derive(Clone, Copy)]
pub struct VerifiedImage<'a> {
    elf: &'a [u8],
}

impl<'a> VerifiedImage<'a> {
    /// The ELF bytes.
    pub fn elf(&self) -> &'a [u8] {
        self.elf
    }

    /// An image built **inside the kernel** by a self-test (never read
    /// from a file): there is nothing to verify, and only `proc` can name
    /// this constructor.
    pub(in crate::proc) fn kernel_built(elf: &'a [u8]) -> Self {
        VerifiedImage { elf }
    }
}

/// A whole signed file in a kernel buffer whose signature verified under
/// [`TRUSTED_KEY`]. Only [`verify_trusted`] makes one.
pub struct Verified {
    bytes: Vec<u8>,
    elf_len: usize,
}

impl Verified {
    /// The verified ELF part, for the loader.
    pub fn image(&self) -> VerifiedImage<'_> {
        VerifiedImage {
            elf: self.bytes.get(..self.elf_len).unwrap_or(&[]),
        }
    }
}

/// Checks `bytes` (a whole file, already in a kernel buffer: verified
/// and loaded from the same copy) against the build's key.
pub fn verify_trusted(bytes: Vec<u8>) -> Result<Verified, SignatureError> {
    let key = TRUSTED_KEY.ok_or(SignatureError::NoTrustedKey)?;
    let elf_len = verify(&bytes, &key)?.len();
    Ok(Verified { bytes, elf_len })
}

/// The cheap part of the check, on the last [`TRAILER_LEN`] bytes alone:
/// magic, version and reserved field. Lets a caller refuse an unsigned
/// file before reading (and allocating for) the whole of it.
pub fn check_trailer(trailer: &[u8; TRAILER_LEN]) -> Result<(), SignatureError> {
    let (_, tail) = trailer.split_at(64);
    let (magic, fields) = tail.split_at(8);
    if magic != MAGIC {
        return Err(SignatureError::Unsigned);
    }
    let mut version = [0u8; 4];
    version.copy_from_slice(fields.get(..4).unwrap_or(&[0; 4]));
    let mut reserved = [0u8; 4];
    reserved.copy_from_slice(fields.get(4..8).unwrap_or(&[0xff; 4]));
    if u32::from_le_bytes(version) != VERSION || u32::from_le_bytes(reserved) != 0 {
        return Err(SignatureError::UnknownFormat);
    }
    Ok(())
}

/// Checks `image` against `key` and returns the ELF part (everything
/// before the trailer).
pub fn verify<'a>(image: &'a [u8], key: &[u8; 32]) -> Result<&'a [u8], SignatureError> {
    let split = image
        .len()
        .checked_sub(TRAILER_LEN)
        .ok_or(SignatureError::Unsigned)?;
    let (elf, trailer) = image.split_at(split);
    let mut fixed = [0u8; TRAILER_LEN];
    fixed.copy_from_slice(trailer);
    check_trailer(&fixed)?;
    let mut sig = [0u8; 64];
    sig.copy_from_slice(&fixed[..64]);
    let mut h = Sha512::new();
    h.update(elf);
    let digest = h.finish();
    let mut message = [0u8; DOMAIN.len() + 64];
    let (head, rest) = message.split_at_mut(DOMAIN.len());
    head.copy_from_slice(DOMAIN);
    rest.copy_from_slice(&digest);
    ed25519::verify(key, &message, &sig).map_err(|_| SignatureError::Invalid)?;
    Ok(elf)
}

/// Boot self-test of the format with a throwaway test key (made on the
/// host for this test only; no kernel trusts it): the signed image
/// verifies and gives back its ELF part; a flipped ELF byte, a flipped
/// signature byte, another key, a missing or damaged trailer, and an
/// unknown version are all refused.
pub fn selftest() -> Result<(), &'static str> {
    let elf_len = TEST_IMAGE.len() - TRAILER_LEN;
    match verify(&TEST_IMAGE, &TEST_KEY) {
        Ok(elf) if elf.len() == elf_len && elf.starts_with(b"\x7fELF") => {}
        _ => return Err("a correctly signed image was refused"),
    }
    let refused =
        |image: &[u8], key: &[u8; 32], want: SignatureError| verify(image, key).err() == Some(want);
    let mut image = TEST_IMAGE;
    image[10] ^= 1;
    if !refused(&image, &TEST_KEY, SignatureError::Invalid) {
        return Err("an image changed after signing was accepted");
    }
    // A damaged R, then a damaged S (still < L: the top byte is left).
    for at in [elf_len + 5, elf_len + 32 + 5] {
        let mut image = TEST_IMAGE;
        image[at] ^= 1;
        if !refused(&image, &TEST_KEY, SignatureError::Invalid) {
            return Err("a damaged signature was accepted");
        }
    }
    // Another **valid** key (RFC 8032 TEST 1), so the equation itself
    // runs and fails, not the key decoding (security review of D-084).
    if !refused(&TEST_IMAGE, &OTHER_KEY, SignatureError::Invalid) {
        return Err("an image verified under another key");
    }
    if !refused(&TEST_IMAGE[..elf_len], &TEST_KEY, SignatureError::Unsigned)
        || !refused(&TEST_IMAGE[..40], &TEST_KEY, SignatureError::Unsigned)
    {
        return Err("an unsigned image was not reported as unsigned");
    }
    let mut image = TEST_IMAGE;
    image[TEST_IMAGE.len() - 16] ^= 1;
    if !refused(&image, &TEST_KEY, SignatureError::Unsigned) {
        return Err("a damaged trailer magic was accepted");
    }
    let mut image = TEST_IMAGE;
    image[TEST_IMAGE.len() - 8] = 2;
    if !refused(&image, &TEST_KEY, SignatureError::UnknownFormat) {
        return Err("an unknown trailer version was accepted");
    }
    // The reserved field is not signed: it must be 0 until a version
    // gives it a meaning (and signs it).
    let mut image = TEST_IMAGE;
    image[TEST_IMAGE.len() - 4] = 1;
    if !refused(&image, &TEST_KEY, SignatureError::UnknownFormat) {
        return Err("a non-zero reserved field was accepted");
    }
    Ok(())
}

/// The self-test image (signed with the throwaway key no kernel trusts).
pub(in crate::proc) fn test_image() -> &'static [u8] {
    &TEST_IMAGE
}

/// A valid public key other than the test key (RFC 8032 §7.1 TEST 1).
const OTHER_KEY: [u8; 32] = [
    0xd7, 0x5a, 0x98, 0x01, 0x82, 0xb1, 0x0a, 0xb7, 0xd5, 0x4b, 0xfe, 0xd3, 0xc9, 0x64, 0x07, 0x3a,
    0x0e, 0xe1, 0x72, 0xf3, 0xda, 0xa6, 0x23, 0x25, 0xaf, 0x02, 0x1a, 0x68, 0xf7, 0x07, 0x51, 0x1a,
];

// Generated on the host with a big-integer Ed25519 reference (RFC 8032):
// a 204-byte stand-in ELF and its trailer, under a throwaway test key.
const TEST_KEY: [u8; 32] = [
    0x5b, 0x33, 0xf7, 0x61, 0xa6, 0x3c, 0x10, 0x6b, 0x5f, 0x95, 0x48, 0xbc, 0x0f, 0xa3, 0xe0, 0x1b,
    0xae, 0x13, 0x6e, 0x5a, 0x1f, 0xd8, 0x1d, 0x29, 0x8b, 0xd3, 0x2c, 0x06, 0x67, 0x27, 0x9c, 0xd8,
];
const TEST_IMAGE: [u8; 284] = [
    0x7f, 0x45, 0x4c, 0x46, 0x03, 0x20, 0x3d, 0x5a, 0x77, 0x94, 0xb1, 0xce, 0xeb, 0x08, 0x25, 0x42,
    0x5f, 0x7c, 0x99, 0xb6, 0xd3, 0xf0, 0x0d, 0x2a, 0x47, 0x64, 0x81, 0x9e, 0xbb, 0xd8, 0xf5, 0x12,
    0x2f, 0x4c, 0x69, 0x86, 0xa3, 0xc0, 0xdd, 0xfa, 0x17, 0x34, 0x51, 0x6e, 0x8b, 0xa8, 0xc5, 0xe2,
    0xff, 0x1c, 0x39, 0x56, 0x73, 0x90, 0xad, 0xca, 0xe7, 0x04, 0x21, 0x3e, 0x5b, 0x78, 0x95, 0xb2,
    0xcf, 0xec, 0x09, 0x26, 0x43, 0x60, 0x7d, 0x9a, 0xb7, 0xd4, 0xf1, 0x0e, 0x2b, 0x48, 0x65, 0x82,
    0x9f, 0xbc, 0xd9, 0xf6, 0x13, 0x30, 0x4d, 0x6a, 0x87, 0xa4, 0xc1, 0xde, 0xfb, 0x18, 0x35, 0x52,
    0x6f, 0x8c, 0xa9, 0xc6, 0xe3, 0x00, 0x1d, 0x3a, 0x57, 0x74, 0x91, 0xae, 0xcb, 0xe8, 0x05, 0x22,
    0x3f, 0x5c, 0x79, 0x96, 0xb3, 0xd0, 0xed, 0x0a, 0x27, 0x44, 0x61, 0x7e, 0x9b, 0xb8, 0xd5, 0xf2,
    0x0f, 0x2c, 0x49, 0x66, 0x83, 0xa0, 0xbd, 0xda, 0xf7, 0x14, 0x31, 0x4e, 0x6b, 0x88, 0xa5, 0xc2,
    0xdf, 0xfc, 0x19, 0x36, 0x53, 0x70, 0x8d, 0xaa, 0xc7, 0xe4, 0x01, 0x1e, 0x3b, 0x58, 0x75, 0x92,
    0xaf, 0xcc, 0xe9, 0x06, 0x23, 0x40, 0x5d, 0x7a, 0x97, 0xb4, 0xd1, 0xee, 0x0b, 0x28, 0x45, 0x62,
    0x7f, 0x9c, 0xb9, 0xd6, 0xf3, 0x10, 0x2d, 0x4a, 0x67, 0x84, 0xa1, 0xbe, 0xdb, 0xf8, 0x15, 0x32,
    0x4f, 0x6c, 0x89, 0xa6, 0xc3, 0xe0, 0xfd, 0x1a, 0x37, 0x54, 0x71, 0x8e, 0xb5, 0x85, 0x2a, 0x7e,
    0x20, 0xaa, 0xb9, 0x95, 0xe2, 0x4d, 0x22, 0xd4, 0x07, 0x68, 0xd2, 0x47, 0x9d, 0x34, 0x2f, 0xf6,
    0x25, 0xe7, 0xa0, 0x1e, 0xfb, 0xba, 0xdc, 0x3e, 0x04, 0x7c, 0x6b, 0xca, 0xfe, 0xfa, 0x06, 0x64,
    0xa4, 0x32, 0x85, 0x8a, 0x60, 0xc6, 0x87, 0xf2, 0xdf, 0xd5, 0x69, 0xc8, 0xbb, 0xb6, 0xa4, 0x26,
    0xa6, 0x7a, 0xe7, 0xe9, 0x19, 0x0c, 0xf4, 0x00, 0x23, 0xac, 0xe2, 0x0c, 0x4b, 0x49, 0x54, 0x54,
    0x59, 0x53, 0x49, 0x47, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
