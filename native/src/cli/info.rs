//! Read-only inspection. All strings sent to JSON come from fixed ASCII labels.
use crate::tiff_metadata::TiffMetadata;
use radelta_native::{inspect_file, Dims5};
use std::io::{self, Write};
use std::path::Path;

fn imagej_bits(mut data: &[u8]) -> Result<u16, String> {
    fn word(data: &mut &[u8]) -> Result<usize, String> {
        let (head, tail) = data.split_at_checked(4).ok_or("short ImageJ length")?;
        *data = tail;
        Ok(u32::from_be_bytes(head.try_into().unwrap()) as usize)
    }

    fn field<'a>(data: &mut &'a [u8]) -> Result<&'a [u8], String> {
        let n = word(data)?;
        let (head, tail) = data.split_at_checked(n).ok_or("short ImageJ field")?;
        *data = tail;
        Ok(head)
    }

    field(&mut data)?; // Original metadata, before the ImageJ snapshot.
    let n = word(&mut data)?;
    for _ in 0..n {
        let key = field(&mut data)?;
        let value = field(&mut data)?;
        if key == b"bitDepth" {
            return match value {
                b"8" => Ok(8),
                b"16" => Ok(16),
                _ => Err("invalid ImageJ bit depth".into()),
            };
        }
    }
    Ok(16)
}

fn source(data: &[u8], dims: Dims5) -> Result<(&'static str, u16), String> {
    if let Some(tiff) = TiffMetadata::parse(data, dims)? {
        return Ok((tiff.kind(), tiff.bits()?));
    }
    if let Some(snapshot) = data.strip_prefix(b"RDIJ0001") {
        return Ok(("ImageJ", imagej_bits(snapshot)?));
    }
    if let Some(layout) = data.strip_prefix(b"radelta-python:1\n") {
        // Match the canonical dtype suffix written by pack_layout. Do not
        // search the user-controlled binary payload following the newline.
        let end = layout
            .iter()
            .position(|&b| b == b'\n')
            .ok_or("short Python layout")?;
        let header = &layout[..end];
        if header.ends_with(br#","dtype":"|u1"}"#) {
            return Ok(("Python", 8));
        }
        if header.ends_with(br#","dtype":"<u2"}"#) || header.ends_with(br#","dtype":">u2"}"#) {
            return Ok(("Python", 16));
        }
        return Err("unsupported Python array layout".into());
    }
    // Native streams reconstruct uint16 in the absence of adapter metadata.
    Ok((if data.is_empty() { "none" } else { "opaque" }, 16))
}

fn size(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
        if n < 1024.0 {
            return format!("{n:.2} {unit}");
        }
        n /= 1024.0;
    }
    format!("{n:.2} EiB")
}

fn number<T: ToString>(value: Option<T>, missing: &str) -> String {
    value.map_or_else(|| missing.to_owned(), |v| v.to_string())
}

pub(super) fn show(path: &Path, json: bool) -> Result<(), String> {
    let (info, dims, data) = inspect_file(path)?;
    let (kind, bits) = source(&data, dims)?;
    let pixels = dims.voxels().map_err(|e| e.to_string())? as u64;
    let raw = pixels
        .checked_mul(u64::from(bits / 8))
        .ok_or("image size overflow")?;
    let stored = info.file_bytes;
    let ratio = raw as f64 / stored as f64;
    let bpp = 8.0 * stored as f64 / pixels as f64;
    let magic = std::str::from_utf8(&info.magic).map_err(|e| e.to_string())?;
    let lossy = matches!(magic, "RDLQ" | "RDQ2" | "RQS3");
    let mode = if lossy { "lossy" } else { "lossless" };
    let version = info.version;
    let units = info.units;
    let metadata_bytes = data.len();
    let Dims5 { x, y, z, c, t } = dims;
    let missing = if json { "null" } else { "mixed" };
    let depth = number(info.block_depth, missing);
    let scale = number(info.scale_bits, missing);
    let text = if json {
        let camera = match info.calibration {
            Some([o, g, s]) => {
                format!(r#"{{"offset_adu":{o},"gain_e_per_adu":{g},"noise_step":{s}}}"#)
            }
            None => "null".into(),
        };
        let mixed = lossy && info.calibration.is_none();
        format!(
            "{{\"format\":\"{magic}\",\"version\":{version},\"compression\":\"{mode}\",\
             \"pixel_type\":\"uint{bits}\",\"dimensions\":{{\"x\":{x},\"y\":{y},\"z\":{z},\"c\":{c},\"t\":{t}}},\
             \"units\":{units},\"block_depth\":{depth},\"scale_bits\":{scale},\
             \"uncompressed_bytes\":{raw},\"file_bytes\":{stored},\"compression_ratio\":{ratio},\
             \"bits_per_pixel\":{bpp},\"metadata\":\"{kind}\",\"metadata_bytes\":{metadata_bytes},\
             \"calibration\":{camera},\"mixed_calibration\":{mixed}}}"
        )
    } else {
        let camera = match info.calibration {
            Some([o, g, s]) => format!(
                "\nCamera offset:      {o} ADU\nCamera gain:        {g} electrons/ADU\nNoise step:         {s}"
            ),
            None if lossy => "\nCalibration:        mixed".into(),
            None => String::new(),
        };
        let raw_size = size(raw);
        let file_size = size(stored);
        format!(
            "Format:             {magic}
Format version:     {version}
Compression:        {mode}
Pixel type:         uint{bits}
Dimensions (XYZCT): {x} × {y} × {z} × {c} × {t}
Stored units:       {units}
Block depth:        {depth}
Scale bits:         {scale}
Uncompressed size:  {raw_size}
File size:          {file_size}
Compression ratio:  {ratio:.2}:1
Bits per pixel:     {bpp:.3}
Metadata:           {kind} ({metadata_bytes} bytes){camera}"
        )
    };
    writeln!(io::stdout().lock(), "{text}").map_err(|e| e.to_string())
}
