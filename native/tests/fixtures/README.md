# Test fixtures

Small Radelta and TIFF files used by the Rust test suite to check decoding,
multidimensional handling and image input.

The two `*_reference_v1.rdlt` fixtures use format version 1 with header and plane CRC-32s
and raw plane records. These fixtures contain no probability tables.
Pixel values are defined by `golden_rdl1_expected` and `golden_rdm2_expected`
in `src/codec/test_support.rs`.
`manifest.json` records their dimensions, options and SHA-256 hashes.

`rdl1_rans_v1.rdlt` contains a 17 × 9 × 3 volume in three entropy-coded
plane records. Its models use little-endian 16-bit words, including
repeated symbols for frequencies above 128. All three planes use nonempty q and r stacks. The odd
row width exercises lane continuity, and 65535 gives q=255 and r=510.
For zero-based linear pixel index i, select entry `(5*i + i//7 + i//31) % 8`
from `[0, 1, 2, 3, 4, 7, 8, 65535]`.

From the repository root, run these checks with standard Python 3.8+ and
assertions enabled.

```sh
python scripts/rdl1_vector.py
python scripts/read_rdl1_vector.py
```

The first command checks the fixture byte for byte. The second parses it
independently and checks all pixels. The Rust test `python_rans_vector_decodes`
checks the native decoder against the same pixel formula.

`planar_u16_lzw_tiles.tif` is a little-endian, unsigned 16-bit TIFF with two
pages, three planar samples per page, 19 × 17 pixels per sample and 16 × 16 LZW
tiles. Its right and bottom tiles contain padding. Pixel values are generated
independently of Radelta; `tests/tiled_lzw.rs` computes the expected values in
Rust and checks both encoding modes, streaming, TIFF export and truncated input.
The fixture can be generated with NumPy, tifffile and imagecodecs:

```python
import numpy as np
import tifffile

data = ((np.arange(2 * 3 * 17 * 19, dtype="u2") * 37) % 127).reshape(2, 3, 17, 19)
tifffile.imwrite("planar_u16_lzw_tiles.tif", data, planarconfig="separate",
                 tile=(16, 16), compression="lzw", photometric="minisblack",
                 byteorder="<", metadata=None)
```

The scalar reader also checks the raw RDL1 fixture and all eight ways to
store three planes as raw or compressed. The example encoder forces these
patterns in memory to test the reader. Production encoders choose based on
size. The examples assume trusted input without metadata.
