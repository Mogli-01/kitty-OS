//! Signing the programs the kernel runs (Phase 16, D-084).
//!
//! Every ELF that goes into an initrd gets an 80-byte trailer: an Ed25519
//! signature of `"kitty-os signed elf v1\0" ‖ SHA-512(ELF)`, the magic
//! `KITTYSIG`, version 1 and a reserved 0 (docs/INTERFACES.md, "Programas
//! assinados"). The kernel built by the same xtask run embeds the matching
//! public key (`KITTY_SIGNING_PUBKEY`) and refuses anything else.
//!
//! The private key is **local to each machine** (decision of Rodrigo):
//! - by default it is generated on first use in `build/signing/`, which is
//!   outside git (the repository is public and never holds private keys);
//! - `KITTY_SIGNING_KEY=<path>` uses another key file (32 raw bytes, the
//!   Ed25519 seed). It is a **path**, never the key itself, so the key
//!   never shows up in process listings or CI logs;
//! - CI starts from a clean checkout, so every CI run gets a fresh key
//!   that is never cached or uploaded.
//!
//! There is no fallback key and no unsigned mode: without a key the build
//! fails.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use kitty_crypto::{ed25519, sha512};

use crate::{Result, build_dir};

/// Bytes added after the ELF file.
const TRAILER_LEN: usize = 80;
const MAGIC: &[u8; 8] = b"KITTYSIG";
const VERSION: u32 = 1;
const DOMAIN: &[u8] = b"kitty-os signed elf v1\0";
/// The environment variable that names another key file.
const KEY_ENV: &str = "KITTY_SIGNING_KEY";
/// The throwaway key of the kernel's `[sign]` self-test: its seed is
/// public knowledge in effect, so a kernel must never trust it.
const TEST_PUBLIC_KEY: &str = "5b33f761a63c106b5f9548bc0fa3e01bae136e5a1fd81d298bd32c0667279cd8";

/// A loaded signing key. The seed is wiped when it is dropped.
pub(crate) struct SigningKey {
    seed: [u8; 32],
    public: [u8; 32],
}

impl Drop for SigningKey {
    fn drop(&mut self) {
        kitty_crypto::wipe(&mut self.seed);
    }
}

impl SigningKey {
    /// The key named by `KITTY_SIGNING_KEY`, or the machine's key in
    /// `build/signing/` (generated the first time).
    pub(crate) fn load() -> Result<SigningKey> {
        let path = match std::env::var_os(KEY_ENV) {
            Some(path) if !path.is_empty() => PathBuf::from(path),
            Some(_) => return Err(format!("{KEY_ENV} is set but empty")),
            None => default_key()?,
        };
        let mut seed = read_seed(&path)?;
        let key = SigningKey {
            seed,
            public: ed25519::public_key(&seed),
        };
        kitty_crypto::wipe(&mut seed);
        if hex(&key.public) == TEST_PUBLIC_KEY {
            return Err(format!(
                "{} is the kernel self-test's throwaway key; use a key of your own",
                path.display()
            ));
        }
        Ok(key)
    }

    /// The public key in hex, as the kernel build expects it.
    pub(crate) fn public_hex(&self) -> String {
        hex(&self.public)
    }

    /// `elf` followed by its trailer. The signature is checked with the
    /// verifier before it is used, so a signer bug fails the build here
    /// instead of at boot.
    fn sign(&self, elf: &[u8]) -> Result<Vec<u8>> {
        if !elf.starts_with(b"\x7fELF") {
            return Err("not an ELF file".into());
        }
        if elf.len() >= TRAILER_LEN && elf[elf.len() - 16..elf.len() - 8] == MAGIC[..] {
            return Err("already signed".into());
        }
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(&sha512::sha512(elf));
        let signature = ed25519::sign(&self.seed, &message);
        ed25519::verify(&self.public, &message, &signature)
            .map_err(|e| format!("the new signature does not verify ({e:?})"))?;
        let mut image = Vec::with_capacity(elf.len() + TRAILER_LEN);
        image.extend_from_slice(elf);
        image.extend_from_slice(&signature);
        image.extend_from_slice(MAGIC);
        image.extend_from_slice(&VERSION.to_le_bytes());
        image.extend_from_slice(&0u32.to_le_bytes());
        Ok(image)
    }
}

/// Signs the ELF at `path` in place.
pub(crate) fn sign_file(path: &Path) -> Result<()> {
    sign_file_with(&SigningKey::load()?, path)
}

fn sign_file_with(key: &SigningKey, path: &Path) -> Result<()> {
    let elf = fs::read(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let image = key
        .sign(&elf)
        .map_err(|e| format!("signing {}: {e}", path.display()))?;
    fs::write(path, image).map_err(|e| format!("writing {}: {e}", path.display()))
}

/// `cargo xtask sign <elf>...`: signs programs for a hand-made initrd.
pub(crate) fn cli(paths: impl Iterator<Item = String>) -> Result<()> {
    let paths: Vec<String> = paths.collect();
    if paths.is_empty() || paths.iter().any(|p| p.starts_with("--")) {
        return Err("usage: cargo xtask sign <elf>...".into());
    }
    let key = SigningKey::load()?;
    for path in &paths {
        sign_file_with(&key, Path::new(path))?;
        println!("signed {path}");
    }
    println!("public key: {}", key.public_hex());
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `build/signing/ed25519.seed`, created with a fresh random seed if it
/// does not exist yet.
fn default_key() -> Result<PathBuf> {
    let dir = build_dir().join("signing");
    create_private_dir(&dir)?;
    let path = dir.join("ed25519.seed");
    if path.exists() {
        return Ok(path);
    }
    // Written whole to a private temporary file, then published with a
    // hard link, which never replaces an existing key: the key file is
    // either absent or complete, never half written (security review).
    let temp = dir.join(format!("ed25519.seed.{}.tmp", std::process::id()));
    let mut seed = random_seed()?;
    let written = private_file(&temp).and_then(|mut file| {
        file.write_all(&seed)
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("writing {}: {e}", temp.display()))
    });
    kitty_crypto::wipe(&mut seed);
    let published = written.and_then(|()| {
        fs::hard_link(&temp, &path).map_err(|e| format!("publishing {}: {e}", path.display()))
    });
    let _ = fs::remove_file(&temp);
    match published {
        Ok(()) => {
            println!("xtask: generated a new signing key in {}", path.display());
            Ok(path)
        }
        // Another xtask run published its (complete) key first.
        Err(_) if path.exists() => Ok(path),
        Err(e) => Err(e),
    }
}

fn read_seed(path: &Path) -> Result<[u8; 32]> {
    let error = |e: std::io::Error| format!("reading signing key {}: {e}", path.display());
    let mut file = fs::File::open(path).map_err(error)?;
    check_private(path, &file)?;
    let mut seed = [0u8; 32];
    file.read_exact(&mut seed).map_err(error)?;
    if file.read(&mut [0u8; 1]).map_err(error)? != 0 {
        kitty_crypto::wipe(&mut seed);
        return Err(format!(
            "signing key {} must be exactly 32 bytes (an Ed25519 seed)",
            path.display()
        ));
    }
    Ok(seed)
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("creating {}: {e}", dir.display()))
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> Result<()> {
    // On Windows the folder inherits the ACL of the user's checkout.
    fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))
}

#[cfg(unix)]
fn private_file(path: &Path) -> Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("creating {}: {e}", path.display()))
}

/// On Windows the new (still empty) file gets an ACL for the current user
/// only, with inheritance removed, **before** the seed is written: a
/// checkout outside the user profile (e.g. `C:\kitty-OS`) would otherwise
/// let every local user read the key (security review).
#[cfg(windows)]
fn private_file(path: &Path) -> Result<fs::File> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("creating {}: {e}", path.display()))?;
    let user = std::env::var("USERNAME").map_err(|_| "USERNAME is not set".to_string())?;
    let restricted = std::process::Command::new("icacls")
        .arg(path)
        .args(["/inheritance:r", "/grant:r"])
        .arg(format!("{user}:F"))
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !restricted {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(format!(
            "could not restrict {} to the current user (icacls)",
            path.display()
        ));
    }
    Ok(file)
}

#[cfg(not(any(unix, windows)))]
fn private_file(path: &Path) -> Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("creating {}: {e}", path.display()))
}

/// Like ssh: a key that other users can read is refused.
#[cfg(unix)]
fn check_private(path: &Path, file: &fs::File) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = file
        .metadata()
        .map_err(|e| format!("reading {}: {e}", path.display()))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "signing key {} is readable by other users (chmod 600 it)",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_private(_path: &Path, _file: &fs::File) -> Result<()> {
    Ok(())
}

/// 32 bytes from the operating system's random number generator.
#[cfg(unix)]
fn random_seed() -> Result<[u8; 32]> {
    let mut seed = [0u8; 32];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut seed))
        .map_err(|e| format!("reading /dev/urandom: {e}"))?;
    Ok(seed)
}

/// 32 bytes from the Windows CSPRNG, through PowerShell (.NET's
/// `RandomNumberGenerator`): the standard library has no public API for
/// it and the project allows no extra crates or `unsafe` here.
#[cfg(windows)]
fn random_seed() -> Result<[u8; 32]> {
    let output = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$b = New-Object byte[] 32; \
             [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b); \
             ($b | ForEach-Object { $_.ToString('x2') }) -join ''",
        ])
        .output()
        .map_err(|e| format!("running PowerShell for random bytes: {e}"))?;
    let mut text = output.stdout;
    let mut seed = [0u8; 32];
    let parsed = output.status.success() && parse_hex(text.trim_ascii(), &mut seed);
    kitty_crypto::wipe(&mut text);
    if !parsed {
        kitty_crypto::wipe(&mut seed);
        return Err("PowerShell did not return 32 random bytes".into());
    }
    Ok(seed)
}

#[cfg(not(any(unix, windows)))]
fn random_seed() -> Result<[u8; 32]> {
    Err(format!(
        "no random source on this host: create a 32-byte key file and set {KEY_ENV}"
    ))
}

#[cfg(any(windows, test))]
fn parse_hex(text: &[u8], out: &mut [u8; 32]) -> bool {
    if text.len() != 64 {
        return false;
    }
    let nibble = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    for (o, pair) in out.iter_mut().zip(text.as_chunks::<2>().0) {
        match (nibble(pair[0]), nibble(pair[1])) {
            (Some(hi), Some(lo)) => *o = (hi << 4) | lo,
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> SigningKey {
        let seed = [byte; 32];
        SigningKey {
            seed,
            public: ed25519::public_key(&seed),
        }
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "Ed25519 takes minutes under Miri; run natively and in kitty-crypto"
    )]
    fn trailer_layout_matches_the_kernel_format() {
        let k = key(7);
        let elf = b"\x7fELF and some bytes".to_vec();
        let image = k.sign(&elf).expect("sign");
        assert_eq!(image.len(), elf.len() + TRAILER_LEN);
        assert_eq!(&image[..elf.len()], &elf[..]);
        let trailer = &image[elf.len()..];
        assert_eq!(&trailer[64..72], MAGIC);
        assert_eq!(&trailer[72..76], &1u32.to_le_bytes());
        assert_eq!(&trailer[76..80], &[0; 4]);
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(&sha512::sha512(&elf));
        let mut sig = [0u8; 64];
        sig.copy_from_slice(&trailer[..64]);
        assert_eq!(ed25519::verify(&k.public, &message, &sig), Ok(()));
        assert!(ed25519::verify(&key(8).public, &message, &sig).is_err());
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "Ed25519 takes minutes under Miri; run natively and in kitty-crypto"
    )]
    fn refuses_non_elf_and_double_signing() {
        let k = key(9);
        assert!(k.sign(b"#!/bin/sh").is_err());
        let once = k.sign(b"\x7fELF payload").expect("sign");
        assert!(k.sign(&once).is_err());
    }

    #[test]
    fn parses_hex_strictly() {
        let mut out = [0u8; 32];
        assert!(parse_hex(TEST_PUBLIC_KEY.as_bytes(), &mut out));
        assert_eq!(hex(&out), TEST_PUBLIC_KEY);
        assert!(!parse_hex(b"00", &mut out));
        assert!(!parse_hex(&[b'g'; 64], &mut out));
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "Ed25519 takes minutes under Miri; run natively and in kitty-crypto"
    )]
    fn the_self_test_key_is_recognised() {
        let digest = sha512::sha512(b"kitty-os throwaway signed-image test key");
        let mut seed = [0u8; 32];
        seed.copy_from_slice(&digest[..32]);
        assert_eq!(hex(&ed25519::public_key(&seed)), TEST_PUBLIC_KEY);
    }
}
