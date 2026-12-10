//! Corrupted TIFF tag counts must produce an ordinary error, not an attempt to
//! allocate gigabytes that aborts the process (found by mutation fuzzing).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tiff::encoder::{colortype, TiffEncoder};
use tiff::tags::Tag;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "radelta-corrupt-tags-{name}-{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A valid three-page little-endian TIFF with a description on the first page.
fn source(path: &Path) -> Vec<u8> {
    {
        let mut tiff = TiffEncoder::new(fs::File::create(path).unwrap()).unwrap();
        for z in 0..3u16 {
            let mut image = tiff.new_image::<colortype::Gray16>(6, 4).unwrap();
            if z == 0 {
                image
                    .encoder()
                    .write_tag(Tag::ImageDescription, "a valid description")
                    .unwrap();
            }
            image.rows_per_strip(2).unwrap();
            image
                .write_data(&(0..24).map(|i| i * 10 + z).collect::<Vec<u16>>())
                .unwrap();
        }
    }
    fs::read(path).unwrap()
}

/// Overwrite the count of `tag` in the given page's directory.
fn set_count(bytes: &mut [u8], page: usize, tag: u16, count: u32) {
    assert_eq!(&bytes[..4], b"II*\0");
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    let mut ifd = u32_at(bytes, 4) as usize;
    for _ in 0..page {
        let entries = u16_at(bytes, ifd) as usize;
        ifd = u32_at(bytes, ifd + 2 + entries * 12) as usize;
    }
    let entries = u16_at(bytes, ifd) as usize;
    let entry = (0..entries)
        .map(|i| ifd + 2 + i * 12)
        .find(|&e| u16_at(bytes, e) == tag)
        .unwrap_or_else(|| panic!("page {page} has no tag {tag}"));
    bytes[entry + 4..entry + 8].copy_from_slice(&count.to_le_bytes());
}

#[test]
fn corrupt_tag_counts_are_reported_without_crashing() {
    let dir = temp_dir("cli");
    let valid = source(&dir.join("valid.tif"));
    // (page, tag, count): a scalar tag on a later page, decoded value by value
    // while scanning pages; a description read as text; a strip table.
    let cases = [
        (1, 256, 0x2000_0001),
        (0, 270, 0xffff_ff00),
        (2, 279, 0x4000_0000),
    ];
    let commands: [&[&str]; 4] = [
        &["encode"],
        &["encode", "--stream"],
        &["encode-lossy", "--offset-adu", "0", "--gain-e-per-adu", "1"],
        &["benchmark", "--repeats", "1"],
    ];
    for (page, tag, count) in cases {
        let mut bytes = valid.clone();
        set_count(&mut bytes, page, tag, count);
        let input = dir.join(format!("page{page}-tag{tag}.tif"));
        fs::write(&input, &bytes).unwrap();
        for args in commands {
            let output_path = dir.join("out.rdlt");
            let mut command = Command::new(env!("CARGO_BIN_EXE_radelta"));
            command.arg("--quiet").args(&args[..1]).arg(&input);
            if args[0] != "benchmark" {
                command.arg(&output_path);
            }
            let result = command.args(&args[1..]).output().unwrap();
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert_eq!(
                result.status.code(),
                Some(1),
                "{args:?} on tag {tag}: {stderr}"
            );
            assert!(
                stderr.contains("corrupt TIFF directory") && stderr.contains(&format!("tag {tag}")),
                "{args:?} on tag {tag}: {stderr}"
            );
            assert!(!output_path.exists());
        }
    }

    // The uncorrupted file still converts.
    let input = dir.join("valid.tif");
    let result = Command::new(env!("CARGO_BIN_EXE_radelta"))
        .args(["--quiet", "encode"])
        .arg(&input)
        .arg(dir.join("valid.rdlt"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    fs::remove_dir_all(dir).unwrap();
}
