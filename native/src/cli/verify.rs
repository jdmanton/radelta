//! Verify the complete file before reporting success. No output image is opened.
use crate::tiff_metadata::TiffMetadata;
use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

fn check(path: &Path, decode: bool, json: bool) -> Result<String, String> {
    let start = Instant::now();
    let result = radelta_native::verify_file(path, decode)?;
    let pyramid_blocks = match TiffMetadata::parse(&result.metadata, result.dims)? {
        Some(tiff) => tiff.verify_pyramids(decode)?,
        None => 0,
    };
    let seconds = start.elapsed().as_secs_f64().max(1e-12);
    let bytes = result.info.file_bytes;
    let rate = bytes as f64 / seconds / 1e9;
    let format = std::str::from_utf8(&result.info.magic).map_err(|e| e.to_string())?;
    let volumes = result.dims.volumes().map_err(|e| e.to_string())?;
    let units = result.info.units;
    let blocks = result.blocks + pyramid_blocks;
    let metadata = !result.metadata.is_empty();
    let mode = if decode { "decode" } else { "checksums" };
    if json {
        // Only validated magic strings, fixed labels, booleans and finite numbers.
        Ok(format!(
            "{{\"ok\":true,\"mode\":\"{mode}\",\"format\":\"{format}\",\
             \"volumes\":{volumes},\"units\":{units},\"blocks\":{blocks},\
             \"pyramid_blocks\":{pyramid_blocks},\"metadata_present\":{metadata},\
             \"file_bytes\":{bytes},\"seconds\":{seconds},\"gb_per_s\":{rate}}}"
        ))
    } else {
        let name = path.display();
        let status = if metadata { "OK" } else { "absent" };
        Ok(format!(
            "File:              {name}
Format:            {format}
Mode:              {mode}
Volumes:           {volumes}
Stored units:      {units}
Blocks verified:   {blocks}
Pyramid blocks:    {pyramid_blocks}
Metadata:          {status}
Integrity:         OK
Verification rate: {rate:.3} GB/s"
        ))
    }
}

pub(super) fn run(path: &Path, decode: bool, json: bool) -> Result<(), String> {
    match check(path, decode, json) {
        Ok(text) if json => writeln!(io::stdout().lock(), "{text}").map_err(|e| e.to_string()),
        Ok(text) => {
            report!("{text}");
            Ok(())
        }
        Err(error) => {
            if json {
                // Keep the original diagnostic on stderr even if stdout is closed.
                let _ = writeln!(io::stdout().lock(), "{{\"ok\":false}}");
            }
            Err(error)
        }
    }
}

/// Compare the flushed candidate, while its publication guard still owns it.
/// Both encoder paths use the same independent TIFF readback in canonical order.
pub(super) fn compare(
    input: &Path,
    candidate: &Path,
    source: &super::tiff_input::StreamingDataset,
    metadata: &[u8],
) -> Result<(), String> {
    report!("Verifying lossless pixels against the source TIFF...");
    let start = Instant::now();
    compare_file(input, candidate, source, metadata)
        .map_err(|e| format!("lossless verification failed: {e}"))?;
    let seconds = start.elapsed().as_secs_f64();
    report!("Verified all pixels and saved metadata in {seconds:.3} s.");
    Ok(())
}

fn compare_file(
    input: &Path,
    candidate: &Path,
    source: &super::tiff_input::StreamingDataset,
    metadata: &[u8],
) -> Result<(), String> {
    let file = radelta_native::RadeltaFileHandle::open(candidate)?;
    let d = source.layout.dims;
    if file.lossless_dims() != Some(d) {
        return Err("compression mode or dimensions differ from the source".into());
    }
    if file.metadata() != metadata {
        return Err("stored metadata differs from the captured TIFF metadata".into());
    }
    {
        let saved = TiffMetadata::parse(file.metadata(), d)?.ok_or("missing TIFF metadata")?;
        if usize::from(saved.bits()?) != 8 * source.sample_bytes {
            return Err("TIFF sample width mismatch".into());
        }
        for (canonical, &page) in source.canonical_to_source.iter().enumerate() {
            if saved.mapping.get(page) != Some(&canonical) {
                return Err(format!("TIFF plane mapping mismatch at page {page}"));
            }
        }
    }

    let mut reader = super::tiff_input::PlaneReader::open(input, source)?;
    let plane = d.x * d.y;
    let mut expected = crate::tiff_io::pixel_buffer(plane)?;
    let depth = file.decode_unit_depth()?;
    for t in 0..d.t {
        for c in 0..d.c {
            for z0 in (0..d.z).step_by(depth) {
                let pixels = file
                    .decode_unit(t, c, z0)
                    .map_err(|e| format!("T={t}, C={c}, Z={z0}: {e}"))?;
                if pixels.len() != plane * depth.min(d.z - z0) {
                    return Err(format!("wrong decoded length at T={t}, C={c}, Z={z0}"));
                }
                for (local, actual) in pixels.chunks_exact(plane).enumerate() {
                    let z = z0 + local;
                    let canonical = (t * d.c + c) * d.z + z;
                    let page = source.canonical_to_source[canonical];
                    reader.read_plane_into(page, &mut expected)?;
                    if actual != expected.as_slice() {
                        let i = actual
                            .iter()
                            .zip(&expected)
                            .position(|(a, b)| a != b)
                            .ok_or("inconsistent plane length")?;
                        let (x, y) = (i % d.x, i / d.x);
                        return Err(format!(
                            "pixel mismatch at T={t}, C={c}, Z={z}, Y={y}, X={x}: \
                             TIFF {}, Radelta {}",
                            expected[i], actual[i]
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}
