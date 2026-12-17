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
