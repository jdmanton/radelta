# Radelta file format

For a standalone lossless implementation, start with the [RDL1 specification](RDL1.md).

Radelta pixel streams store unsigned 16-bit samples using a square-root-domain
predictive transform followed by static entropy coding. TIFF, Python, HDF5 and
OME-Zarr adapters also accept unsigned 8-bit data, widen it for the pixel codec
and record its sample width in application metadata or container configuration.
All integer fields are little-endian. Floating-point fields are little-endian
IEEE-754 `f64`.

Multidimensional datasets use contiguous `T,C,Z,Y,X` order with X fastest. Prediction never crosses channel or time boundaries.

## Lossless transform

For each sample `x`:

```text
q = floor(sqrt(x))
r = x - q*q
```

For `uint16` data:

```text
0 <= q <= 255
0 <= r <= 2*q
```

Reconstruction is exact:

```text
x = q*q + r
```

The integer square root is computed exactly; floating-point rounding is not involved.

## Predicting q

Each XY plane has its own prediction history. Let `A = q_max + 1` for the
whole volume or streaming chunk. Each q model has exactly `3*A` contexts.
For zero-based coordinates, apply these rules in order.

| Position | Context | Range |
| --- | --- | --- |
| First column, including the top left | `3*A - 1` | one context |
| Rest of first row | `2*A - 1 + L` | `2*A - 1` through `3*A - 2` |
| Interior | `L + U` | `0` through `2*A - 2` |

`L` and `U` are the previously decoded q values to the left and above.
Add them in a type wide enough to hold 510. No division or rounding is needed.
The model is shared across planes, but decoding a plane requires no pixels
from any other plane.

## Coding r

The exact within-square remainder is modelled directly as

```text
P(r | q)
```

so each `q` value has its own remainder distribution. For `q=0`, the remainder is
necessarily zero, and its full-frequency rANS symbol leaves the state unchanged.
The encoder skips this operation; the decoder does so after checking that the
model is the zero-remainder identity.

## Probability models and rANS

Radelta learns static q and r histograms in a first pass. Each non-empty histogram is normalized to

```text
M = 1 << 9 = 512
```

Precision is fixed. No precision byte is stored.

Only nonzero frequencies are serialized. The symbols are then coded with byte-rANS using four interleaved states:

```text
LANES  = 4
RANS_L = 1 << 23
```

Each plane is one block with its own states and byte stacks.

### Implementing the rANS streams

The q and r streams each have four independent states and **one byte stack
shared by their four lanes**. RDLQ uses only q. In each block, number the
voxels from zero in Y,X order with X fastest. Voxel `i` uses lane `i % 4`
in both streams. Continue the index across rows. Restart at each plane. Even an identity operation such as r for q=0 occupies its lane position.

Use the frequencies stored in the model. Each nonempty row sums to 512.
A symbol of frequency `f` occupies slots `[c, c + f)`, where `c` is the sum
of frequencies of all smaller symbols in the same context. In RDL1 the r
model has `A` contexts and `2 * q_max + 1` symbols per context.

For encoding, initialize each lane to `RANS_L` and visit voxels in reverse
order. Look up the context using the original q values. For the selected
lane state `s`, apply the following integer operations.

```text
while s >= ((RANS_L >> 9) << 8) * f:
    stack.append(s & 255)
    s = s >> 8
s = (s // f) * 512 + (s % f) + c
```

Use unsigned arithmetic. The threshold reaches 2^31 when f is 512.
Store the four final states in lane order 0 through 3 and each stack in
append order, following the record layout below.

For decoding, load the stored states and visit voxels in forward order.
Decode q before r so the remainder context is available.

```text
slot = s & 511
(symbol, f, c) = lookup(context, slot)
s = f * (s >> 9) + (slot - c)
while s < RANS_L:
    s = (s << 8) | stack.pop()
```

Pop from the **end** of the corresponding stack. Reject missing slots,
stack underflow and unused bytes. A correctly encoded stream returns all
four lanes to `RANS_L`.

The [Python encoder](../scripts/rdl1_vector.py) and
[scalar decoder](../scripts/read_rdl1_vector.py) walk through a
[compressed test vector](../native/tests/fixtures/rdl1_rans_v1.rdlt).
Frequency allocation can differ between encoders. Compare reconstructed
pixels when checking interoperability.

## Lossless single-volume file: RDL1

Magic: `RDL1`

Header:

| Field | Type |
| --- | --- |
| magic | 4 bytes |
| version | `u16` |
| flags | `u16` |
| X, Y, Z | `3 * u32` |
| q maximum | `u8` |
| q-model length | `u32` |
| r-model length | `u32` |
| q model | variable |
| r model | variable |
| header CRC-32 | `u32` |

Exactly Z plane records follow, in increasing zero-based Z order. Reject a record whose plane index differs from its position. Each record stores the following fields.

| Field | Type |
| --- | --- |
| starting Z | `u32` |
| q byte-stack length | `u32` |
| r byte-stack length | `u32` |
| four q rANS states | `4 * u32` |
| four r rANS states | `4 * u32` |
| q byte stack | variable |
| r byte stack | variable |
| block CRC-32 | `u32` |

### Raw block fallback

The encoder compares each complete compressed record (48 bytes of framing plus
its q/r byte stacks) with a raw record (16 bytes of framing plus two bytes per
pixel). Ties use raw. If the selected records plus their shared probability
models are no smaller than an entirely raw volume, all blocks are stored raw
and both model lengths are zero. This includes the model overhead when deciding
whether compression saves space. File, container and metadata framing still
occupy space beyond the pixel payload.

Format version `1` supports both raw and compressed blocks in the same stream.
Compressed records have the layout above. A raw record uses the following layout:

| Field | Type |
| --- | --- |
| starting Z | `u32` |
| raw marker (`0xffffffff`) | `u32` |
| raw byte length (`X * Y * 2`) | `u32` |
| original pixels in YX order | little-endian `uint16` bytes |
| block CRC-32 | `u32` |

There are no rANS states in a raw record. Its marker occupies the q-stack
length field; the raw byte length occupies the r-stack length field. Models
may be absent only when every block is raw. Readers validate the exact raw
length and block geometry before decoding. The CRC covers the entire record,
including the marker and raw pixels.

The C/Python APIs, filter options and outer container layouts are the same for
raw and compressed blocks.

### Checksums

All checksums are CRC-32/ISO-HDLC (as used by zlib and PNG). The header CRC
covers every header byte from the magic to the end of the last model, except
the two `flags` bytes at offsets 6–7. Attaching or removing metadata changes
only that field, so it never requires recomputing pixel checksums; the
metadata block carries its own checksum. Each block CRC covers that block's
complete record, from its starting Z through its last byte-stack byte.

Readers verify the header CRC before deserializing the models, and each block
CRC immediately before decoding that block. Blocks are verified in parallel
with decoding. A mismatch is a decoding error, never a silent substitution.
The checksums guard against storage and transmission damage; they cover the
encoded bytes rather than the reconstructed pixels.

## Calibrated-lossy single-volume file: RDLQ

Magic: `RDLQ`

The lossy transform first converts camera ADU values to electrons:

```text
electrons = max((ADU - offset_adu) * gain_e_per_adu, 0)
z         = 2 * sqrt(electrons)
q         = round(z / noise_step)
```

Only `q` is entropy-coded. Reconstruction is

```text
z         = q * noise_step
electrons = z*z / 4
ADU       = round(offset_adu + electrons / gain_e_per_adu)
```

with the result clamped to `uint16`.

The RDLQ header follows RDL1 through the q maximum at byte offset 20,
with magic `RDLQ`. Then write
offset, gain and noise step as three `f64` values, q-model length as `u32`,
the q model and header CRC-32. Each of the Z compressed plane records stores
the plane index and q-stack length as two `u32` values, four `u32` q states,
the q stack and a CRC-32. Both checksums follow the RDL1 rules above.

RDLQ version `1` also supports raw records. These store the already quantized
`q` values as one byte per pixel, retaining exactly the same calibrated lossy
reconstruction. Their layout is plane index, `0xffffffff`, raw byte
length (`X * Y`), raw q bytes, and CRC-32. Compressed records occupy
28 framing bytes plus the q stack. Raw records occupy 16 framing bytes plus
the q bytes. Selection and model omission rules match RDL1. Readers
reject raw q symbols above the header's q maximum.

## Multidimensional files: RDM2 and RDQ2

`RDM2` is lossless and `RDQ2` is calibrated lossy.

The header stores:

| Field | Type |
| --- | --- |
| magic | 4 bytes |
| version | `u16` |
| flags | `u16` |
| X, Y, Z, C, T | `5 * u32` |
| number of volumes (`T*C`) | `u32` |

Each `(T,C)` volume is then stored as an independent length-prefixed `RDL1` or `RDLQ` stream. The embedded streams carry their own checksums; container fields are cross-checked against them when reading (volume count, lengths and each stream's dimensions).

## Streaming files: RDS3 and RQS3

`RDS3` is lossless and `RQS3` is calibrated lossy. They are intended for large datasets that should not be held entirely in memory.

The header stores:

| Field | Type |
| --- | --- |
| magic | 4 bytes |
| version | `u16` |
| flags | `u16` |
| X, Y, Z, C, T | `5 * u32` |
| nominal chunk Z depth | `u32` |
| total number of chunks | `u64` |

Chunks are written in increasing `T,C,Z` order. Each chunk contains:

| Field | Type |
| --- | --- |
| T coordinate | `u32` |
| C coordinate | `u32` |
| starting Z | `u32` |
| depth | `u32` |
| payload length | `u64` |
| `RDL1` or `RDLQ` payload | variable |

The final chunk of a `(T,C)` volume may be shorter than the nominal chunk depth.

As with RDM2/RDQ2, each payload carries its own checksums. Readers check each
chunk record against the canonical layout and each payload header's dimensions
against the container when opening the file.

## Static model serialization

Both models use the same sequence of little-endian unsigned 16-bit words.
The volume header gives each model length in **bytes**. With `A = q_max + 1`,
the q model has `3*A` contexts and `A` symbols. The r model has `A` contexts
and `2*A - 1` symbols. There is no header inside a model.

For each nonempty context in strictly increasing order, write its absolute
zero-based index as one word. Follow it with run words assigning exactly
512 probability slots in ascending symbol order. Omit zero frequencies.

| Run word bits | Meaning |
| --- | --- |
| 0–8 | Absolute zero-based symbol index |
| 9–15 | Run length minus one, giving 1 through 128 slots |

For a frequency above 128, emit full runs of 128 followed by any remainder.
A repeated symbol is legal only immediately after a full run of that symbol.
The same rule applies to the final symbol. A frequency of 512 uses four
full runs. The next word after 512 slots begins a new context, unless the
model has ended.

For example, context 5 containing frequencies 300 for symbol 1 and 212 for
symbol 9 uses these words in hexadecimal, shown before little-endian storage.

```text
0005  FE01  FE01  5601  FE09  A609
```

The first three runs have lengths 128, 128 and 44. The last two have lengths
128 and 84. Combine the runs of each symbol before building the rANS lookup
table. All 300 slots for symbol 1 use frequency 300 and cumulative start 0.
All 212 slots for symbol 9 use frequency 212 and cumulative start 300.

Reject odd byte lengths, truncated rows, out-of-range indices, unordered or
duplicate contexts, decreasing symbols, noncanonical splits and runs that
exceed the remaining slots. A zero byte length denotes an absent model,
permitted only for raw-only volumes. RDL1 requires both models or neither.
RDLQ has only the q model.

All six container types use format version `1`. Fields are packed without
padding. Both codecs use four lanes per stream. RDL1 derives the maximum
remainder as `2 * q_max`. The RDL1 q-model length and RDLQ camera offset
both start at byte offset 21. Including the CRC and excluding model bytes,
headers occupy 33 bytes for RDL1 and 53 bytes for RDLQ.

Multidimensional and streaming containers embed version 1
volumes. The version number alone cannot distinguish incompatible experimental
files with different model encodings, prediction rules or record layouts.

## Opaque metadata (all containers)

Metadata is an optional byte payload owned by the application. Radelta does not
require XML, JSON, text, or a particular source format. The outer container's
`flags` bit `0x8000` indicates a metadata block after the last pixel payload.
Embedded volume/chunk offsets and pixel coding are unaffected. Metadata belongs
to the dataset; applications may encode per-plane records within that payload.

At the end of the file:

| Field | Type |
| --- | --- |
| metadata codec (`0` = raw, `1` = LZ4 block) | `u8` |
| uncompressed metadata length | `u64` |
| CRC-32/ISO-HDLC of the uncompressed bytes | `u32` |
| raw bytes or one LZ4 block (no size prefix/frame) | variable |
| metadata block length, including its 13-byte header | `u64` |
| footer magic | 8 bytes: `RDMETA01` |

LZ4 is used only when its result is smaller than the raw payload. Metadata has a
configurable uncompressed limit (1024 MiB by default); stored lengths, decoded lengths, and checksums are
validated when reading it. Empty metadata removes the block and clears the flag.
The limit is a process-wide allocation policy, not stored in the file or imposed
by the format. The footer allows readers to locate metadata without scanning or inflating image
payloads. Pixel-only memory decoders skip the block without inflating metadata;
metadata APIs and file readers validate its contents. Attaching metadata does
not change the pixel format version.

### TIFF metadata payload

The TIFF adapter uses the opaque payload for a little-endian record beginning
with `RDTIFF01`, followed by a `u8` layout-valid flag, `u64` logical page count,
and one `u64` canonical TCZ plane index for each original TIFF page. A `u64`
physical IFD count follows, then a tag list per IFD. A contiguous ImageJ stack
may have just one physical IFD for many logical planes.

Each tag list starts with a `u64` count. Each tag stores its `u16` tag number,
`u16` TIFF type, `u64` byte length, value bytes, `u64` child-directory count,
and recursive tag lists for those children. Numeric values are little-endian;
ASCII, undefined, and byte values retain their original bytes. Directory links
are represented by child lists rather than original file offsets. Nesting is
limited to 16 levels. EXIF/GPS and typed IFD links are relocated on output.

`RDTIFF02` has the same prefix and main-image tag lists, followed by a `u64`
parent count equal to the physical IFD count. For each parent, a `u64` SubIFD
count precedes that many image records. Each record contains `u64` X and Y,
a tag list in the format above, a `u64` codec-stream length and its lossless
single-plane `RDL1` bytes, then a `u64` child count and recursive image records.
Nesting is limited to 16 levels. Images with SubIFDs use `RDTIFF02`; images
without SubIFDs use `RDTIFF01`. The outer metadata length limit,
compression and checksum cover the complete pyramid records as well.

Pyramid records contain lossless grayscale level pixels from uint8 or uint16
input, including when the main image is lossy. Pixel-storage tags and SubIFD pointers are rebuilt;
descriptive tags, calibration and the association with each main plane survive
page reordering. The primary pixel container and native indexed-read API expose
the main resolution. SubIFDs with unsupported sample layouts are rejected.

Pixel storage tags (strip/tile offsets, byte counts, compression, etc.) are
regenerated by the TIFF encoder. Other image series, top-level thumbnails, and
external pixel payloads are outside this adapter's main-image conversion.
Unknown private values are preserved as opaque values; proprietary offsets hidden inside those
values cannot be interpreted or relocated.

### ImageJ metadata payload

The Fiji plugin writes an application-owned snapshot beginning with `RDIJ0001`.
This payload uses big-endian 32-bit nonnegative lengths: the original opaque
payload's byte length and bytes, then a field count and length-prefixed UTF-8
key/value pairs. No Java object serialization is used. The outer Radelta
metadata block compresses and checksums the complete snapshot.

Fields store calibration, title, per-plane labels, and supported image properties.
Property values carry a one-character type prefix: `T` string, `I` integer,
`L` long, `D` double, `F` float, `S` short, `B` byte, `Z` Boolean, or `Y`
Base64 bytes. Custom intensity calibration tables use Base64 big-endian floats.
The original payload is retained once, rather than nesting snapshots on each
save; current ImageJ values take precedence when reopening. Unknown source
metadata remains opaque. The CLI preserves an ImageJ snapshot in TIFF tag 65000;
it does not translate the snapshot fields into TIFF tags.
