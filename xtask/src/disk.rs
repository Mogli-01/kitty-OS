//! Attach an explicitly selected raw image without enabling host writes.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::Result;

pub(super) fn validate(path: &Path) -> Result<PathBuf> {
    let path = path
        .canonicalize()
        .map_err(|error| format!("opening disk image: {error}"))?;
    let metadata = path
        .metadata()
        .map_err(|error| format!("checking disk image: {error}"))?;
    validate_geometry(metadata.is_file(), metadata.len())?;
    if path.to_str().is_none() {
        return Err("--disk requires a UTF-8 image path".into());
    }
    Ok(path)
}

fn validate_geometry(regular: bool, bytes: u64) -> Result<()> {
    if !regular || bytes == 0 || !bytes.is_multiple_of(512) {
        return Err(
            "--disk requires a non-empty regular raw image with whole 512-byte sectors".into(),
        );
    }
    Ok(())
}

fn quoted(value: &str) -> String {
    let mut output = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            c if c < ' ' => output.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => output.push(c),
        }
    }
    output.push('"');
    output
}

pub(super) fn attach(command: &mut Command, image: &Path) -> Result<()> {
    let image = validate(image)?;
    let filename = quoted(image.to_str().ok_or("disk path is not UTF-8")?);
    // JSON blockdev arguments keep commas, quotes and backslashes in the
    // filename separate from QEMU options. Never use a shell or auto-detect
    // the image format. Both file and raw nodes explicitly refuse writes.
    command.arg("-blockdev").arg(format!(
        "{{\"driver\":\"file\",\"node-name\":\"kitty-disk-file\",\"filename\":{filename},\"read-only\":true}}"
    ));
    command.args([
        "-blockdev",
        "{\"driver\":\"raw\",\"node-name\":\"kitty-disk\",\"file\":\"kitty-disk-file\",\"read-only\":true}",
        "-device",
        "virtio-blk-pci,drive=kitty-disk,disable-legacy=on",
    ]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames_cannot_add_json_fields_or_qemu_options() {
        assert_eq!(
            quoted("a,readonly=off\"\\b\n\t"),
            "\"a,readonly=off\\\"\\\\b\\u000a\\u0009\""
        );
        assert_eq!(quoted("disco do gato 🐈.img"), "\"disco do gato 🐈.img\"");
    }

    #[test]
    fn only_nonempty_regular_images_with_whole_sectors_are_accepted() {
        for (regular, bytes) in [
            (false, 512),
            (true, 0),
            (true, 1),
            (true, 511),
            (true, 513),
            (true, u64::MAX),
        ] {
            assert!(validate_geometry(regular, bytes).is_err());
        }
        for bytes in [512, 1024, 4096, u64::MAX - 511] {
            assert_eq!(validate_geometry(true, bytes), Ok(()));
        }
    }
}
