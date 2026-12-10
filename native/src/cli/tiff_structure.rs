//! Structural checks on TIFF input before the `tiff` crate decodes any tags.
//!
//! Radelta lifts the `tiff` crate's buffer limits so that large planes can be
//! read (see `tiff_limits`). In tiff 0.11 those same limits are the only bound
//! on tag allocations: `Limits::ifd_value_size` is not enforced, and tags are
//! decoded into 32-byte values. A few corrupted bytes in a tag's count could
//! therefore make the decoder reserve tens of gigabytes and abort the process.
//!
//! [`validate_tiff_structure`] walks every image directory (the main chain and
//! SubIFD trees) and rejects tags that cannot be genuine before anything is
//! decoded:
//!
//! - out-of-line tag data must lie inside the file;
//! - tags that are decoded value by value hold at most [`MAX_DECODED_COUNT`]
//!   values, and strip/tile tables at most the count implied by the image
//!   geometry, matching the decoder's own consistency check;
//! - the image description, which is read directly as text, must fit within
//!   the metadata limit (other tags are read only by the metadata capture,
//!   which checks its budget before allocating).
//!
//! These rules reject only files the decoder or the metadata capture would
//! refuse anyway, but here before anything large is allocated.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// Deepest SubIFD nesting followed, matching the metadata reader's limit.
const MAX_SUBIFD_DEPTH: usize = 16;

/// Largest count accepted for tags decoded value by value. Per-sample tags
/// hold at most 65,535 values (SamplesPerPixel is 16-bit); the rest hold one,
/// or a few hundred bytes for JPEG tables.
const MAX_DECODED_COUNT: u64 = 65_536;

/// Tags that the decoder or Radelta read through the value API, which stores
/// each value as a 32-byte enum. Chunk tables are bounded separately.
const DECODED_TAGS: [u16; 17] = [
    254, // NewSubfileType
    256, // ImageWidth
    257, // ImageLength
    258, // BitsPerSample
    259, // Compression
    262, // PhotometricInterpretation
    277, // SamplesPerPixel
    278, // RowsPerStrip
    284, // PlanarConfiguration
    317, // Predictor
    322, // TileWidth
    323, // TileLength
    330, // SubIFDs
    338, // ExtraSamples
    339, // SampleFormat
    347, // JPEGTables
    530, // YCbCrSubSampling
];

const STRIP_OFFSETS: u16 = 273;
const STRIP_BYTE_COUNTS: u16 = 279;
const TILE_OFFSETS: u16 = 324;
const TILE_BYTE_COUNTS: u16 = 325;
const SUBIFDS: u16 = 330;
/// Read directly as text when inferring layouts. Other tags are read only by
/// the metadata capture, which checks its budget before reading each one.
const IMAGE_DESCRIPTION: u16 = 270;

#[derive(Clone, Copy)]
struct Layout {
    big_endian: bool,
    bigtiff: bool,
    len: u64,
}

impl Layout {
    /// Bytes stored in an entry's value/offset field.
    fn inline_bytes(self) -> u64 {
        if self.bigtiff {
            8
        } else {
            4
        }
    }

    fn uint(self, bytes: &[u8]) -> u64 {
        let mut value = 0u64;
        if self.big_endian {
            for &b in bytes {
                value = value << 8 | u64::from(b);
            }
        } else {
            for &b in bytes.iter().rev() {
                value = value << 8 | u64::from(b);
            }
        }
        value
    }
}

struct Entry {
    tag: u16,
    ty: u16,
    count: u64,
    /// Raw value/offset field, in file byte order.
    field: [u8; 8],
}

impl Entry {
    /// Bytes per value for types the decoder understands; it skips the rest.
    fn width(&self) -> Option<u64> {
        match self.ty {
            1 | 2 | 6 | 7 => Some(1),
            3 | 8 => Some(2),
            4 | 9 | 11 | 13 => Some(4),
            5 | 10 | 12 | 16 | 17 | 18 => Some(8),
            _ => None,
        }
    }

    /// The value of a single unsigned integer stored inline, if this entry is one.
    fn inline_scalar(&self, layout: Layout) -> Option<u64> {
        let width = match self.ty {
            3 => 2,
            4 => 4,
            16 => 8,
            _ => return None,
        };
        (self.count == 1 && width <= layout.inline_bytes())
            .then(|| layout.uint(&self.field[..width as usize]))
    }
}

struct Walker<R> {
    reader: R,
    layout: Layout,
    metadata_limit: u64,
    visited: HashSet<u64>,
}

/// Check the directory structure of a TIFF file before decoding it.
pub(crate) fn validate_tiff_structure(path: &Path) -> Result<(), String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    validate_reader(
        BufReader::new(file),
        len,
        radelta_native::metadata_limit() as u64,
    )
}

fn validate_reader<R: Read + Seek>(
    mut reader: R,
    len: u64,
    metadata_limit: u64,
) -> Result<(), String> {
    let mut header = [0u8; 16];
    let available = len.min(16) as usize;
    reader
        .read_exact(&mut header[..available])
        .map_err(|e| format!("cannot read TIFF header: {e}"))?;
    let big_endian = match &header[..2.min(available)] {
        b"II" => false,
        b"MM" => true,
        // Not a TIFF; let the decoder report the format error.
        _ => return Ok(()),
    };
    let mut layout = Layout {
        big_endian,
        bigtiff: false,
        len,
    };
    let first = match (available >= 8).then(|| layout.uint(&header[2..4])) {
        Some(42) => layout.uint(&header[4..8]),
        Some(43) if available >= 16 => {
            layout.bigtiff = true;
            layout.uint(&header[8..16])
        }
        _ => return Ok(()),
    };
    let mut walker = Walker {
        reader,
        layout,
        metadata_limit,
        visited: HashSet::new(),
    };
    walker.chain(first, 0)
}

impl<R: Read + Seek> Walker<R> {
    /// Check a chain of directories linked by next-IFD pointers.
    fn chain(&mut self, mut offset: u64, depth: usize) -> Result<(), String> {
        while offset != 0 {
            // A repeated directory is a loop; the decoder reports it.
            if !self.visited.insert(offset) {
                return Ok(());
            }
            offset = self.directory(offset, depth)?;
        }
        Ok(())
    }

    fn read(&mut self, bytes: &mut [u8]) -> Result<(), String> {
        self.reader
            .read_exact(bytes)
            .map_err(|e| format!("cannot read TIFF directory: {e}"))
    }

    /// Check one directory and its SubIFDs; return the next directory offset.
    fn directory(&mut self, offset: u64, depth: usize) -> Result<u64, String> {
        let layout = self.layout;
        let (count_bytes, entry_bytes, next_bytes) = if layout.bigtiff {
            (8, 20, 8)
        } else {
            (2, 12, 4)
        };
        let corrupt = |what: &str| format!("corrupt TIFF directory at byte {offset}: {what}");
        if offset
            .checked_add(count_bytes)
            .is_none_or(|end| end > layout.len)
        {
            return Err(corrupt("directory lies beyond the end of the file"));
        }
        self.reader
            .seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        let mut buf = [0u8; 20];
        self.read(&mut buf[..count_bytes as usize])?;
        let entries = layout.uint(&buf[..count_bytes as usize]);
        let table_end = entries
            .checked_mul(entry_bytes)
            .and_then(|n| n.checked_add(offset + count_bytes))
            .and_then(|n| n.checked_add(next_bytes));
        if table_end.is_none_or(|end| end > layout.len) {
            return Err(corrupt(
                "directory entries extend beyond the end of the file",
            ));
        }

        let mut list = Vec::new();
        for _ in 0..entries {
            self.read(&mut buf[..entry_bytes as usize])?;
            let count = if layout.bigtiff {
                layout.uint(&buf[4..12])
            } else {
                layout.uint(&buf[4..8])
            };
            let mut field = [0u8; 8];
            let field_start = if layout.bigtiff { 12 } else { 8 };
            let inline = layout.inline_bytes() as usize;
            field[..inline].copy_from_slice(&buf[field_start..field_start + inline]);
            let entry = Entry {
                tag: layout.uint(&buf[0..2]) as u16,
                ty: layout.uint(&buf[2..4]) as u16,
                count,
                field,
            };
            if entry.width().is_some() {
                list.push(entry);
            }
        }
        self.read(&mut buf[..next_bytes as usize])?;
        let next = layout.uint(&buf[..next_bytes as usize]);

        let expected_chunks = expected_chunks(&list, layout);
        let mut subifds = None;
        for entry in &list {
            let tag = entry.tag;
            let width = entry.width().expect("unknown types are skipped");
            let bytes = entry
                .count
                .checked_mul(width)
                .ok_or_else(|| corrupt(&format!("tag {tag} has an impossible size")))?;
            if bytes > layout.inline_bytes() {
                let data = layout.uint(&entry.field[..layout.inline_bytes() as usize]);
                if data.checked_add(bytes).is_none_or(|end| end > layout.len) {
                    return Err(corrupt(&format!(
                        "tag {tag} claims {bytes} bytes of data beyond the end of the file"
                    )));
                }
            }
            if matches!(
                tag,
                STRIP_OFFSETS | STRIP_BYTE_COUNTS | TILE_OFFSETS | TILE_BYTE_COUNTS
            ) {
                if let Some(expected) = expected_chunks {
                    if entry.count > expected {
                        return Err(corrupt(&format!(
                            "tag {tag} lists {} chunks, but the image has {expected}",
                            entry.count
                        )));
                    }
                }
            } else if DECODED_TAGS.contains(&tag) {
                if entry.count > MAX_DECODED_COUNT {
                    return Err(corrupt(&format!(
                        "tag {tag} has {} values, more than any valid image uses",
                        entry.count
                    )));
                }
            } else if tag == IMAGE_DESCRIPTION && bytes > self.metadata_limit {
                return Err(format!(
                    "TIFF tag {tag} in the directory at byte {offset} holds {bytes} bytes, \
                     more than the metadata limit of {} bytes",
                    self.metadata_limit
                ));
            }
            if tag == SUBIFDS {
                subifds = Some(entry);
            }
        }

        if let Some(entry) = subifds {
            if depth >= MAX_SUBIFD_DEPTH {
                return Err(corrupt("SubIFD nesting is too deep"));
            }
            for child in self.pointers(entry)? {
                self.chain(child, depth + 1)?;
            }
        }
        Ok(next)
    }

    /// Read the directory offsets listed by a SubIFDs entry.
    fn pointers(&mut self, entry: &Entry) -> Result<Vec<u64>, String> {
        let layout = self.layout;
        let width = match entry.ty {
            4 | 13 => 4,
            16 | 18 => 8,
            // Other types are not pointers; the decoder reports them.
            _ => return Ok(Vec::new()),
        };
        // Bounded by MAX_DECODED_COUNT, which was checked above.
        let len = (entry.count * width) as usize;
        let mut bytes = vec![0u8; len];
        if len as u64 <= layout.inline_bytes() {
            bytes.copy_from_slice(&entry.field[..len]);
        } else {
            let data = layout.uint(&entry.field[..layout.inline_bytes() as usize]);
            self.reader
                .seek(SeekFrom::Start(data))
                .map_err(|e| e.to_string())?;
            self.read(&mut bytes)?;
        }
        Ok(bytes
            .chunks_exact(width as usize)
            .map(|b| layout.uint(b))
            .filter(|&offset| offset != 0)
            .collect())
    }
}

/// The number of strips or tiles the decoder will require, if the geometry
/// tags are plain inline values. Mirrors the consistency check in `tiff`.
fn expected_chunks(entries: &[Entry], layout: Layout) -> Option<u64> {
    let scalar = |tag: u16| -> Option<Option<u64>> {
        match entries.iter().find(|e| e.tag == tag) {
            None => Some(None),
            Some(e) => e.inline_scalar(layout).map(Some),
        }
    };
    let width = scalar(256)??;
    let height = scalar(257)??;
    let samples = scalar(277)?.unwrap_or(1);
    let planes = if scalar(284)?.unwrap_or(1) == 2 {
        samples
    } else {
        1
    };
    let tiled = entries.iter().any(|e| e.tag == TILE_OFFSETS);
    let per_plane = if tiled {
        let tile_width = scalar(322)??;
        let tile_length = scalar(323)??;
        if tile_width == 0 || tile_length == 0 {
            return None;
        }
        width
            .div_ceil(tile_width)
            .checked_mul(height.div_ceil(tile_length))?
    } else {
        let rows = scalar(278)?.unwrap_or(height);
        if rows == 0 {
            return None;
        }
        height.saturating_sub(1) / rows + 1
    };
    per_plane.checked_mul(planes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A minimal single-strip image directory written field by field.
    struct Tiff {
        big_endian: bool,
        bigtiff: bool,
        entries: Vec<(u16, u16, u64, u64)>,
        tail: Vec<u8>,
        next: u64,
    }

    impl Tiff {
        fn new(big_endian: bool, bigtiff: bool) -> Self {
            Self {
                big_endian,
                bigtiff,
                // 4 x 2 uint16 pixels in one strip.
                entries: vec![
                    (256, 3, 1, 4),
                    (257, 3, 1, 2),
                    (258, 3, 1, 16),
                    (259, 3, 1, 1),
                    (262, 3, 1, 1),
                    (273, 4, 1, 0), // patched to the pixel offset
                    (277, 3, 1, 1),
                    (278, 3, 1, 2),
                    (279, 4, 1, 16),
                ],
                tail: Vec::new(),
                next: 0,
            }
        }

        fn set(mut self, tag: u16, ty: u16, count: u64, value: u64) -> Self {
            self.entries.retain(|e| e.0 != tag);
            self.entries.push((tag, ty, count, value));
            self.entries.sort();
            self
        }

        fn put(&self, out: &mut Vec<u8>, value: u64, bytes: usize) {
            let le = value.to_le_bytes();
            if self.big_endian {
                out.extend(le[..bytes].iter().rev());
            } else {
                out.extend(&le[..bytes]);
            }
        }

        /// Inline values go in the field's first bytes in file order.
        fn field(&self, out: &mut Vec<u8>, ty: u16, count: u64, value: u64) {
            let inline = if self.bigtiff { 8 } else { 4 };
            let width = match ty {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                _ => 8,
            };
            if count * width <= inline {
                let start = out.len();
                self.put(out, value, width as usize);
                out.resize(start + inline as usize, 0);
            } else {
                self.put(out, value, inline as usize);
            }
        }

        fn bytes(&self) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend(if self.big_endian { b"MM" } else { b"II" });
            let (ifd, entry, count_bytes, next_bytes) = if self.bigtiff {
                self.put(&mut out, 43, 2);
                self.put(&mut out, 8, 2);
                self.put(&mut out, 0, 2);
                self.put(&mut out, 16, 8);
                (16u64, 20u64, 8usize, 8usize)
            } else {
                self.put(&mut out, 42, 2);
                self.put(&mut out, 8, 4);
                (8, 12, 2, 4)
            };
            let pixels =
                ifd + count_bytes as u64 + self.entries.len() as u64 * entry + next_bytes as u64;
            self.put(&mut out, self.entries.len() as u64, count_bytes);
            for &(tag, ty, count, value) in &self.entries {
                let value = if tag == 273 && value == 0 {
                    pixels
                } else {
                    value
                };
                self.put(&mut out, tag.into(), 2);
                self.put(&mut out, ty.into(), 2);
                self.put(&mut out, count, if self.bigtiff { 8 } else { 4 });
                self.field(&mut out, ty, count, value);
            }
            self.put(&mut out, self.next, next_bytes);
            out.extend([0u8; 16]);
            out.extend(&self.tail);
            out
        }
    }

    fn check(bytes: &[u8]) -> Result<(), String> {
        validate_reader(Cursor::new(bytes), bytes.len() as u64, 1 << 20)
    }

    fn variants() -> impl Iterator<Item = (bool, bool)> {
        [(false, false), (true, false), (false, true), (true, true)].into_iter()
    }

    #[test]
    fn accepts_valid_files_and_the_decoder_agrees() {
        for (big_endian, bigtiff) in variants() {
            let bytes = Tiff::new(big_endian, bigtiff).bytes();
            check(&bytes).unwrap();
            let mut dec = tiff::decoder::Decoder::new(Cursor::new(&bytes)).unwrap();
            assert_eq!(dec.dimensions().unwrap(), (4, 2));
            dec.read_image().unwrap();
        }
        check(include_bytes!(
            "../../tests/fixtures/planar_u16_lzw_tiles.tif"
        ))
        .unwrap();
        // Not a TIFF at all: left for the decoder to report.
        check(b"not a tiff").unwrap();
    }

    #[test]
    fn rejects_tag_data_beyond_the_end_of_the_file() {
        for (big_endian, bigtiff) in variants() {
            // ImageDescription claiming far more bytes than the file holds.
            let bytes = Tiff::new(big_endian, bigtiff)
                .set(270, 2, 0x7fff_ffff, 40)
                .bytes();
            let error = check(&bytes).unwrap_err();
            assert!(
                error.contains("tag 270") && error.contains("beyond the end"),
                "{error}"
            );
        }
    }

    #[test]
    fn rejects_huge_counts_on_value_decoded_tags() {
        for (big_endian, bigtiff) in variants() {
            // Data that does lie inside the file, but an absurd count for BitsPerSample.
            let tiff = Tiff::new(big_endian, bigtiff);
            let mut tail_tiff = tiff.set(258, 3, 70_000, 64);
            tail_tiff.tail = vec![0; 140_000];
            let error = check(&tail_tiff.bytes()).unwrap_err();
            assert!(
                error.contains("tag 258") && error.contains("70000 values"),
                "{error}"
            );
        }
    }

    #[test]
    fn rejects_strip_tables_longer_than_the_image() {
        for (big_endian, bigtiff) in variants() {
            let mut tiff = Tiff::new(big_endian, bigtiff).set(279, 4, 5_000, 64);
            tiff.tail = vec![0; 20_000];
            let error = check(&tiff.bytes()).unwrap_err();
            assert!(
                error.contains("tag 279 lists 5000 chunks, but the image has 1"),
                "{error}"
            );
        }
    }

    #[test]
    fn rejects_metadata_tags_over_the_limit() {
        // Ten entries: the 2 MiB description starts right after the IFD and pixels.
        let mut tiff = Tiff::new(false, false).set(270, 2, 2 << 20, 150);
        tiff.tail = vec![b'x'; 2 << 20];
        let error = check(&tiff.bytes()).unwrap_err();
        assert!(error.contains("metadata limit"), "{error}");
    }

    #[test]
    fn rejects_directories_beyond_the_end_of_the_file() {
        let mut tiff = Tiff::new(false, false);
        tiff.next = 1 << 30;
        let error = check(&tiff.bytes()).unwrap_err();
        assert!(error.contains("beyond the end of the file"), "{error}");
    }

    #[test]
    fn follows_subifds_and_tolerates_loops() {
        // The first directory lists itself as its SubIFD and as its next
        // directory: no recursion, no error from the walker.
        let tiff = Tiff::new(false, false).set(330, 13, 1, 8);
        check(&tiff.bytes()).unwrap();

        // A SubIFD pointing at a corrupt directory is checked too.
        let tiff = Tiff::new(true, true).set(330, 18, 1, 1 << 40);
        let error = check(&tiff.bytes()).unwrap_err();
        assert!(error.contains("beyond the end of the file"), "{error}");
    }

    #[test]
    fn expected_chunks_matches_the_decoder() {
        let layout = Layout {
            big_endian: false,
            bigtiff: false,
            len: 0,
        };
        let entry = |tag, value: u64| Entry {
            tag,
            ty: 4,
            count: 1,
            field: value.to_le_bytes(),
        };
        let strips = [entry(256, 7), entry(257, 10), entry(278, 3)];
        assert_eq!(expected_chunks(&strips, layout), Some(4));
        let planar = [entry(256, 7), entry(257, 10), entry(277, 3), entry(284, 2)];
        assert_eq!(expected_chunks(&planar, layout), Some(3));
        let tiles = [
            entry(256, 33),
            entry(257, 17),
            entry(322, 16),
            entry(323, 16),
            entry(324, 0),
        ];
        assert_eq!(expected_chunks(&tiles, layout), Some(6));
        // Missing or non-inline geometry: no bound rather than a guess.
        assert_eq!(expected_chunks(&[entry(256, 7)], layout), None);
    }
}
