# RDL1 lossless codec specification

This describes a single volume in Radelta 0.14.0, format version 1.
Earlier experimental layouts also used version 1. Use a matching reader for
archives from 0.13.1 and earlier. No Rust library is needed.

A volume contains X × Y × Z unsigned 16-bit samples, X fastest, then Y, then Z.
All dimensions are positive. Each plane decodes independently given the shared
header. All integers on disk are unsigned, little-endian and packed without
padding. Offsets and indices start at zero.

## 1. Split samples and count symbols

For each sample v, take the integer square root `q = floor(sqrt(v))` and
the remainder `r = v - q*q`. Thus `0 <= q <= 255` and `0 <= r <= 2*q`.
For example, 65535 gives q = 255 and r = 510. Let Q be the largest q in
the volume and A = Q + 1.

Build two histograms across the volume, keyed by context and symbol.
Use the original q values when encoding and already decoded q values when
decoding. L and U are the q values immediately left and above in this plane.

| Stream | Position | Context | Symbol |
| --- | --- | --- | --- |
| q | x = 0, including the origin | 3A − 1 | q |
| q | x > 0, y = 0 | 2A − 1 + L | q |
| q | x > 0, y > 0 | L + U | q |
| r | Everywhere | q | r |

Use at least 16 bits for context arithmetic. The q table has 3A rows and
A possible symbols per row. The r table has A rows and 2A − 1 possible
symbols per row. Never use pixels from the preceding plane.

## 2. Make and store the two models

Each nonempty row assigns positive integer frequencies to observed symbols,
zero to absent symbols and exactly 512 slots in total. Encoders may choose
different allocations. One complete method, used by the Python example,
orders the k observed symbols by increasing value. For the j-th symbol
(counting from 1), let C be the cumulative count through that symbol and
N the row total. Its exclusive end is `j + floor((512 - k) * C / N)`.
Subtract the previous end (initially zero) to get its frequency. Use wide
integer arithmetic. Decoders always use the stored frequencies.

Each model is a sequence of u16 words bounded by its byte length. Omit
empty rows. For each remaining row in strictly increasing context order:

1. Write the absolute context index as one word.
2. In increasing symbol order, split each positive frequency into runs
   of 128 slots followed by any nonzero remainder. Write each run as
   `symbol | ((length - 1) << 9)`.
3. Stop the row at exactly 512 slots. The next word, if present, is a
   context index. There is no row count or terminator.

Read the symbol as `word & 511` and length as `1 + (word >> 9)`. A symbol
may repeat only immediately after a run of 128 for that symbol. Merge its
runs into **one** interval [c, c + f), where c is the sum of frequencies
of smaller symbols and f is the full frequency. All slots in the interval
map to the same triple (symbol, f, c). Reject incomplete words or rows,
out-of-range indices, invalid ordering, noncanonical splits and overshoots.

Example row 5 with frequencies 300 for symbol 1 and 212 for symbol 9
uses the hexadecimal words `0005 FE01 FE01 5601 FE09 A609`.
Slot 300 maps to (9, 212, 300).

## 3. Code each plane

Use the same byte-rANS procedure independently for q and r. Each stream
starts each plane with four states set to B = 2^23 and one empty byte stack
shared by those four lanes. Pixel i = yX + x uses lane `i % 4` in both
streams. Continue lane numbering across rows. A frequency of 512 leaves
the state unchanged and still occupies its lane position.

Encode in descending pixel order. For the selected lane state s and the
symbol interval (f, c), use unsigned arithmetic and integer division.
The threshold can reach 2^31.

```text
while s >= f * 2^22:
    stack.append(s & 255)
    s = s >> 8
s = (s // f) * 512 + (s % f) + c
```

Store the four resulting states in lane order 0 through 3 and the stack
in append order. Decode in ascending pixel order, q before r. Load the
stored states, select the lane as above and pop from the **end** of its
stream's stack.

```text
slot = s & 511
(symbol, f, c) = table[context][slot]
s = f * (s >> 9) + (slot - c)
while s < B:
    s = (s << 8) | stack.pop()
```

Reject missing entries, stack underflow and any r greater than 2q.
After each stream, all four states must equal B and its stack must be empty.
Reconstruct each sample exactly as `q*q + r`.

## 4. Write or parse the volume

All CRCs are CRC-32/ISO-HDLC, as in zlib. The check value for ASCII
`123456789` is 0xcbf43926. Store each CRC as a little-endian u32.

| Byte offset | Field |
| --- | --- |
| 0 | Four ASCII bytes `RDL1` |
| 4 | u16 version = 1 |
| 6 | u16 flags = 0 for a standalone volume without metadata |
| 8 | X, Y, Z as three u32 values |
| 20 | Q as u8 |
| 21 | q model byte length m as u32 |
| 25 | r model byte length n as u32 |
| 29 | m bytes of q model followed by n bytes of r model |
| 29 + m + n | CRC of bytes [0, 6) concatenated with [8, 29 + m + n) |

Verify the header CRC before parsing the models. Either both models are
present or both lengths are zero. Absent models require all records to be raw.

Exactly Z records follow, starting at offset 33 + m + n. Each starts with
three u32 values (z, a, b). Require z to equal the record's position.
Each ends with a CRC covering the entire record from z through the last
payload byte, excluding the CRC itself. Verify it before decoding.

| Record | a | b | Payload in storage order |
| --- | --- | --- | --- |
| Raw | 0xffffffff | Exactly 2XY | XY original u16 samples, X fastest |
| Compressed | q stack bytes | r stack bytes | Four q u32 states, four r u32 states, q stack, r stack |

A raw plane needs no state or model lookup. Raw and compressed records can
coexist. When the raw byte count fits u32, choose raw on ties or whenever
`16 + 2*X*Y <= 48 + a + b` for the compressed candidate. If the selected
records plus both models together cost at least as much as all raw records,
write all planes raw and omit both models. Never truncate lengths or use
the raw marker as a compressed q length.

For pixel-only output write flags zero and end immediately after the last
record. To skip optional metadata when flag 0x8000 is set, require the final
eight bytes to be ASCII `RDMETA01`. The preceding u64 gives the metadata
block length D, at least 13. Pixel records must end exactly at file length
minus 16 minus D. Skipping metadata does not verify its contents.

Check all products, lengths and offsets before allocation or indexing.
Reject unsupported magic or version, truncated input, checksum failures,
incorrect record counts and extra bytes in the pixel region.

## 5. Check an implementation

The [compressed fixture](../native/tests/fixtures/rdl1_rans_v1.rdlt) is
469 bytes, with dimensions 17 × 9 × 3, Q = 255, m = 134 and n = 48.
The header CRC is 0x69a98451. The records provide these checkpoints:

| z | Record offset | q stack bytes | r stack bytes |
| --- | --- | --- | --- |
| 0 | 215 | 17 | 20 |
| 1 | 300 | 16 | 20 |
| 2 | 384 | 17 | 20 |

For global sample index i from 0 through 458, the expected pixel is entry
`(5*i + i//7 + i//31) % 8` of `[0, 1, 2, 3, 4, 7, 8, 65535]`.
Compare decoded pixels across encoders. Exact bytes depend on the chosen
frequency allocation.

Run the [encoder](../scripts/rdl1_vector.py) and
[decoder](../scripts/read_rdl1_vector.py) from the repository root with
standard Python 3.8+ and assertions enabled.

```sh
python scripts/rdl1_vector.py
python scripts/read_rdl1_vector.py
```

The decoder also checks raw and mixed planes. Both examples assume trusted
input without metadata. See the [container specification](FORMAT.md) for
metadata contents, calibrated lossy encoding and multidimensional wrappers.
