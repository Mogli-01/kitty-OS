//! Validates the optional boot module before staging the boot media.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use kitty_vfs::InitrdFs;

use crate::{LIMINE_CONF, Result};

// Match the kernel module limit documented in docs/INTERFACES.md.
const MAX_INITRD_BYTES: u64 = 128 * 1024 * 1024;
const MAX_STAGING_ATTEMPTS: u8 = 64;

pub(crate) fn load(path: &Path) -> Result<Vec<u8>> {
    let file_error = |e: std::io::Error| format!("reading initrd {}: {e}", path.display());
    if !fs::metadata(path).map_err(file_error)?.is_file() {
        return Err(format!("initrd {} must be a regular file", path.display()));
    }
    let mut file = File::open(path).map_err(file_error)?;
    let metadata = file.metadata().map_err(file_error)?;
    if !metadata.is_file() {
        return Err(format!("initrd {} changed before opening", path.display()));
    }
    if !(1..=MAX_INITRD_BYTES).contains(&metadata.len()) {
        return Err(format!(
            "initrd {} must be between 1 byte and 128 MiB",
            path.display()
        ));
    }
    let length = usize::try_from(metadata.len()).map_err(|_| "initrd length overflows usize")?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| format!("cannot reserve memory for initrd {}", path.display()))?;
    bytes.resize(length, 0);
    file.read_exact(&mut bytes).map_err(file_error)?;
    if file.read(&mut [0]).map_err(file_error)? != 0 {
        return Err(format!("initrd {} grew while reading", path.display()));
    }
    InitrdFs::mount(&bytes)
        .map_err(|error| format!("invalid initrd {}: {error:?}", path.display()))?;
    Ok(bytes)
}

/// Stages an executable for a generated initrd. Publish the destination
/// only after signing succeeds, preserving any previously staged image.
pub(crate) fn stage_executable(source: &Path, destination: &Path) -> Result<()> {
    stage_with(source, destination, crate::signing::sign_file)
}

fn stage_with(
    source: &Path,
    destination: &Path,
    sign: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let source_error = |error| format!("reading {}: {error}", source.display());
    let mut input = File::open(source).map_err(source_error)?;
    let permissions = input.metadata().map_err(source_error)?.permissions();
    let file_error = |error| format!("staging {}: {error}", destination.display());
    let (temporary, mut output) = open_staging_file(destination).map_err(file_error)?;
    let result = (|| {
        std::io::copy(&mut input, &mut output).map_err(file_error)?;
        drop(output);
        sign(&temporary)?;
        fs::set_permissions(&temporary, permissions).map_err(file_error)?;
        fs::rename(&temporary, destination).map_err(file_error)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn staging_path(destination: &Path, attempt: u8) -> PathBuf {
    let mut name = destination.as_os_str().to_os_string();
    name.push(format!(".signed-{}-{attempt}.tmp", std::process::id()));
    name.into()
}

fn open_staging_file(destination: &Path) -> io::Result<(PathBuf, File)> {
    for attempt in 0..MAX_STAGING_ATTEMPTS {
        let path = staging_path(destination, attempt);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no unused temporary executable path",
    ))
}

pub(crate) fn limine_config(with_initrd: bool) -> String {
    let mut config = LIMINE_CONF.to_owned();
    if with_initrd {
        config.push_str(
            "    module_path: boot():/boot/initrd.tar\n    module_string: kitty-initrd\n",
        );
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_module_metadata_only_when_staging_initrd() {
        assert_eq!(limine_config(false), LIMINE_CONF);
        let enabled = limine_config(true);
        assert!(enabled.starts_with(LIMINE_CONF));
        assert!(enabled.ends_with(
            "    module_path: boot():/boot/initrd.tar\n    module_string: kitty-initrd\n"
        ));
    }
    #[test]
    #[cfg_attr(miri, ignore = "exercises filesystem rename and cleanup")]
    fn signs_before_replacing_the_staged_executable() {
        let dir = std::env::temp_dir().join(format!("kitty-stage-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let source = dir.join("program");
        let destination = dir.join("init");
        let stale = staging_path(&destination, 0);
        fs::write(&source, b"source").unwrap();
        fs::write(&destination, b"previous").unwrap();
        fs::write(&stale, b"interrupted staging").unwrap();

        let rejected = stage_with(&source, &destination, |temporary| {
            assert_eq!(fs::read(temporary).unwrap(), b"source");
            assert_eq!(fs::read(&destination).unwrap(), b"previous");
            Err("test signing failure".into())
        });
        assert_eq!(rejected, Err("test signing failure".into()));
        assert_eq!(fs::read(&destination).unwrap(), b"previous");
        stage_with(&source, &destination, |temporary| {
            fs::write(temporary, b"signed").map_err(|error| error.to_string())
        })
        .unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"signed");
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(fs::read(&stale).unwrap(), b"interrupted staging");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        fs::remove_dir_all(dir).unwrap();
    }
}
