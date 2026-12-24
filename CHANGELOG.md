# Changelog

## 0.14.0

### Breaking changes

- Store the q maximum in one byte. Derive the lossless remainder bound and
  use four rANS lanes per stream. Remove reserved fields from RDL1 and RDLQ.
  Plane indices, record checksums and prediction rules are unchanged.
- Files from 0.13.1 and earlier require their matching reader, including
  raw-only volumes. The format version remains 1.

## 0.13.1

- Share one packed rANS table layout and decoder between q and r.
  The encoded format and public interfaces are unchanged from 0.13.0.

## 0.13.0

### Breaking changes

- Store probability models as little-endian 16-bit context and run words.
  Derive table dimensions from the volume header. The pixel transform,
  normalization, rANS arithmetic and public interfaces are unchanged.
- The format version remains 1. Compressed records using the 0.12.0
  variable-length models require their matching reader.

## 0.12.0

### Breaking changes

- Use one record per XY plane and a left-plus-up context. Remove block depth
  from the stream, CLI, bindings and HDF5 and Zarr parameters. HDF5 now takes
  eight creation words and stores 14 for uint16 or 15 for uint8.
- Rebuild the native library, callers and plugins together. The lossy options
  structure contains only the three calibration doubles.
- The stream, HDF5 parameter and Zarr configuration versions remain at 1.
  Files written by 0.11.0 and earlier require their matching reader.
  See the [migration notes](README.md#upgrading-to-0140).

### Performance

- Limit private histogram tables according to the number of pixels and
  histogram entries. This reduces the work of merging large tables for
  small planes.

## 0.11.0

### Breaking changes

- Fix rANS precision at 9 bits for both modes. Remove the precision option
  from all encoders and its fields from the volume and model headers.
- Keep format and configuration versions at 1. Files written by 0.10.0
  are incompatible. Rebuild native callers and plugins with the new headers.
  HDF5 uses nine creation words and stores 15 words for uint16 or 16 for uint8.

## 0.10.0

### Breaking changes

- All streams now use the Mean predictor. Remove context options from CLI,
  Rust, C, Python, HDF5 and Zarr calls. Rebuild native callers against the
  new headers because the options structures have changed.
- The new bitstream, HDF5 filter parameters and Zarr codec configuration
  start at version 1. Older layouts that also carry version 1 are incompatible.
  Export existing data with the matching old reader before upgrading, or
  re-encode from the original pixels. See the [migration notes](README.md#upgrading-to-0140).

### Command-line tools

- `radelta info` reports image and compression settings without decoding pixels.
- `radelta verify` checks structure and checksums. Add `--decode` to reconstruct
  all pixels. Both inspection and verification support `--json`.
- `radelta encode --verify` compares lossless output with the input TIFF before
  publishing the file, including during streaming encoding.

## 0.9.4

- Catch internal panics in every C API function and report them as
  `RADELTA_CODEC_ERROR`, instead of aborting host processes such as Fiji or
  Python; file-API calls record the panic as the last error, and a streaming
  writer that panics stays failed and never publishes partial output;
- Check TIFF directories before decoding them, so a corrupted tag count is
  reported as an error naming the tag instead of making the command-line tool
  try to allocate up to hundreds of gigabytes and abort;
- Rebuild the HDF5 filter's codec library when Rust sources in subdirectories
  change, so incremental CMake builds no longer link a stale codec.

## 0.9.3

- Fix padded uint16 LZW TIFF tile import for lossless and calibrated-lossy
  encoding, including streaming reads and stored pyramid levels;
- Cover tiled uint8/uint16 input across byte orders, compression methods and
  horizontal prediction; reject truncated tile payloads while preserving
  existing output files;
- Split the Rust codec, file API and CLI into focused implementation modules,
  with unit tests beside their implementations;
- Consolidate implementation documentation and add architecture, build and
  contribution guides; document uint8/uint16 support across the integrations.

## 0.9.2

- Replace positional-only CLI parsing with command-specific help, version output,
  explicit argument errors and validation before opening files;
- Accept options before or after paths, `--option=value`, `--output`/`-o`,
  native non-UTF-8 paths and `--` for filenames beginning with a hyphen;
- Infer output filenames when omitted, retain input files, and require `--force`
  to replace existing output; publish without replacement atomically by default;
- Add `--threads`/`-j` and `--quiet`/`-q`; honor positive memory allowances
  without silently raising them to 64 MiB;
- Document CLI defaults, exit codes, scripting and calibrated lossy options.

## 0.9.1

- Fix a file-reader deadlock when concurrent single-plane and batched reads
  share a handle: decode outside the file/cache mutex for every container;
- Add bounded concurrency regression coverage with one- and two-worker Rayon
  pools for lossless and lossy reads across all container variants.

## 0.9.0

- Add unsigned 8-bit TIFF support to in-memory and streaming encoding, including
  planar channels, contiguous ImageJ stacks and TIFF pyramid SubIFDs; decoding
  restores the original sample depth and plane mapping;
- Preserve uint8 arrays through the Python array and file APIs, Zarr v2/v3
  codecs, OME-Zarr pyramids and HDF5 datasets; HDF5 byte datasets append a sample
  width parameter while existing uint16 parameters remain unchanged;
- Restore 8-bit stacks in Fiji when opening virtual stacks or loading into RAM,
  including the sample depth of stored pyramid resolutions;
- Saturate lossy 8-bit reconstructions at 255 instead of wrapping highlights;
- Fix padded 8-bit LZW tile reads and report TIFF compression rates and ratios
  using the original input sample width;
- Reuse the existing pixel codec and C ABI, preserving uint16 stream encoding.

## 0.8.9

- ImageJ opens stored TIFF pyramid resolutions as virtual or RAM-loaded
  hyperstacks, including nested SubIFDs, with scaled XY calibration;
- Restore TIFF/OME calibration from pyramid-bearing metadata and report the
  number of preserved pyramid images and selectable resolutions;
- Resaving a reduced-resolution view produces a standalone image with its
  scaled calibration.

## 0.8.8

- Preserve uint16 single-sample SubIFD resolution pyramids, including nested
  levels, when converting TIFF input; each level is stored losslessly and
  restored beneath its parent plane on decode;
- Pyramid levels count towards the metadata limit; unsupported SubIFD layouts
  are rejected rather than silently dropped.

## 0.8.7

- Raise the decoded-data cache budget from 256 MiB to 2 GiB per open file.

## 0.8.6

- Fix TIFF export of ImageJ metadata when its stored byte order differs from
  the exported file's byte order.

## 0.8.5

- Faster TIFF export borrows planes directly from decoded volumes/chunks and
  overlaps decoding with TIFF directory preparation and ordered output;
- ImageJ TIFF directory prefixes up to 8 MiB are buffered to avoid small
  seek-triggered writes, preserving contiguous pixels and valid directories;
- Bounded read-ahead accounts for decoder working space and uses direct cached
  reads when large units or interleaved channel volumes exceed the allowance.

## 0.8.4

- Streaming TIFF/Radelta pipelines overlap reading, compression and ordered
  output, with bounded queues, reusable buffers and joined workers on failures;
- TIFF export uses bounded batch read-ahead and accepts `decode --memory-mib`.

## 0.8.3

- Raise the TIFF decoder buffer allowance for large XY planes.

## 0.8.2

- Faster TIFF and Radelta file I/O, codec paths and interleaved plane reads;
- ImageJ TIFF export keeps pixel planes contiguous and preserves colour maps,
  with valid TIFF directories for other readers;
- Bounded batched plane reads decode independent volumes/chunks in parallel,
  used automatically by ImageJ full-memory loading and Python full-plane reads.

## 0.8.1

- **fix:** TIFF pages with several planar (`PlanarConfiguration=2`) samples
  per pixel were encoded from their first sample only, silently discarding the
  rest. Each sample plane is now read as a channel, in both in-memory and
  streaming encoding; a 10-page, 3-sample file becomes `T=1, C=3, Z=10`.
  tifffile writes such pages for 3- or 4-plane uint16 stacks it treats as
  RGB/RGBA. Decoding writes single-sample pages in the original plane order;
- interleaved multi-sample pages are still rejected, now with a message that
  names the layout; pages with differing `SamplesPerPixel` are rejected;
- planar multi-sample files that also carry OME or ImageJ dimensional metadata
  are rejected rather than guessed at; `--ignore-metadata` reads their samples
  as channels.

## 0.7.6

- `radelta-hdf5 bdv` exports TIFF stacks or HDF5 datasets to tiled,
  multiresolution BigDataViewer XML/HDF5, preserving channels, timepoints and
  supported spatial calibration without loading the whole volume;
- automatic pyramids account for anisotropic voxels; lossy exports quantise
  only the full-resolution level and compress coarser levels losslessly;
- complete XML/HDF5 exports are published atomically through the XML file;
  failed exports preserve existing results;
- headless CI checks exported pixels, calibration and mipmap transforms with
  Fiji's released BigDataViewer loader in both lossless and lossy modes.

## 0.7.5

- dragging a Radelta HDF5 file onto Fiji, or opening it with File > Open, now
  opens it: one dataset with an `axes` attribute opens directly, otherwise a
  dialog chooses the dataset and layout. Other HDF5 files still reach their
  own readers instead of falling through to Bio-Formats;
- the `.rdlt` and HDF5 hooks also work when Fiji's "SciJava I/O" opening
  option is enabled, which resolves paths to locations first;

## 0.7.4

- **Save as Radelta HDF5 (lossless/lossy)** in the ImageJ plugin, plus scriptable
  `RadeltaHdf5.save`/`saveLossy`: datasets follow the `radelta-hdf5` layout
  and attributes, with chosen chunk sizes, `element_size_um` calibration for
  Fiji's importer, nested dataset paths and replace-on-success writes; like
  `.rdlt` exports, saves refuse a virtual stack's source file and its hard
  links, and stop on unreadable planes;
- the bundled embedded filter now also encodes, when a dataset is created
  with all 17 filter parameters; it still makes no HDF5 API calls. Fiji
  identifies it by name and refuses other registered Radelta filters;
- CI writes through the plugin on every JHDF5 platform, checks pixels, chunks,
  filter parameters and attributes through JHDF5 and Fiji, re-reads every file
  with the SDK filter, and cross-checks SDK and embedded encoders natively;

## 0.7.3

- native CLI and streaming writers publish completed exports from sibling
  temporary files; failures and unfinished writers preserve existing outputs;
- CLI conversions and ImageJ virtual-stack exports reject source-file aliases,
  including hard links; failed ImageJ plane reads propagate instead of returning
  black pixels, and prevent export of corrupted images;
- file and in-memory readers validate record counts against available bytes
  before fallible index allocation; file opening also contains unexpected
  panics at the C boundary.

## 0.7.2

- **format change:** RDL1/RDLQ streams, and therefore every container that
  embeds them, carry a CRC-32 of the header and of each block. Corrupted
  payloads are reported as errors instead of decoding to wrong pixels. Blocks
  are verified in parallel with decoding. Files written by earlier versions
  are no longer readable;
- damaged dimension headers no longer abort the host process: file readers
  check every embedded payload header against its container when opening,
  decode into buffers sized from validated dimensions, and in-memory decoders
  report impossible allocations as errors (affects the CLI and ImageJ plugin);

## 0.7.1

- deterministic OME-Zarr concurrency tests for bounded reading and draining
  active writes after an error;
- standalone read-only HDF5 filter for Fiji's existing HDF5_Vibez/JHDF5 reader,
  with separate release downloads and headless importer integration tests;
- HDF5 decoder bundled into the existing ImageJ JAR with automatic startup
  registration, plus a complete Fiji installation ZIP with reader dependencies;

## 0.7.0

- Radelta codecs for Zarr v2 and v3, with checksummed chunk framing;
- OME-Zarr 0.4/0.5 TIFF import/export and multiscale recompression;
- optional XY mean pyramids with physical coordinate transforms;
- lossless label handling, partial access, sharding and native release packaging;
- bounded TIFF page caching and concurrent chunk writes for faster encoding;
- self-contained Python wheels for all five release platforms, with repaired
  dependencies, platform compatibility checks and isolated installation tests;
- corrected ImageJ native-library selection and macOS wheel architecture tags.

## 0.6.0

- optional HDF5 compression filter with lossless and calibrated-lossy uint16
  datasets, canonical multidimensional chunks and both byte orders;
- Python HDF5 dataset API and bounded-memory TIFF import/export and dataset
  recompression tools with progress reporting;
- one-pass allocating C encoder and matching buffer release function;
- HDF5 integration tests, Linux CI and five-platform online builds;
- downloadable HDF5 SDK/plugin packages and automatic release attachments;
- synchronised native, ImageJ and HDF5 package versions and Cargo.lock.

## 0.5.0

Initial public release of Radelta, including:

- lossless and camera-calibrated lossy compression;
- mean-based spatial prediction, with `mean-signs` for finer conditioning;
- packed entropy tables, exact reciprocal encoding, and direct lossless and lossy decoding;
- compact sparse probability models and format version 1 containers;
- lookup tables for calibrated lossy quantization and reconstruction;
- multidimensional and bounded-memory streaming containers;
- TIFF/OME-TIFF/ImageJ command-line support and repeatable codec benchmarks;
- opaque metadata with LZ4 compression, raw fallback, and checksum validation;
- a configurable metadata limit, defaulting to 1024 MiB;
- typed TIFF metadata, calibration, EXIF/GPS directories, and source plane order preservation;
- native C/Rust metadata APIs and an ImageJ/Fiji plugin that preserves metadata and calibration.
