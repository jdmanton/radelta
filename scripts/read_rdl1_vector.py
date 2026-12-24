"""Scalar decoder for trusted RDL1 examples, without native code.

This is a walkthrough for implementers. It omits metadata,
resource limits and validation needed for untrusted files.
"""
from io import BytesIO
from pathlib import Path
from struct import calcsize, unpack
from zlib import crc32

FIXTURE = Path(__file__).resolve().parents[1] / "native/tests/fixtures/rdl1_rans_v1.rdlt"


def read(source, fmt):
    return unpack("<" + fmt, source.read(calcsize("<" + fmt)))


def model(blob, contexts, alphabet):
    assert blob and len(blob) % 2 == 0
    source = BytesIO(blob)
    tables = {}
    next_context = 0
    while source.tell() < len(blob):
        ctx, = read(source, "H")
        assert next_context <= ctx < contexts
        next_context = ctx + 1
        remaining = 512
        minimum = 0
        frequencies = {}
        while remaining:
            word, = read(source, "H")
            symbol = word & 511
            run = (word >> 9) + 1
            assert minimum <= symbol < alphabet and run <= remaining
            frequencies[symbol] = frequencies.get(symbol, 0) + run
            minimum = symbol + (run < 128)
            remaining -= run
        # Build a single rANS interval for all runs of each symbol.
        row = []
        for symbol, freq in frequencies.items():
            row.extend([(symbol, freq, len(row))] * freq)
        tables[ctx] = row
    return tables


def decode(states, stack, tables, contexts):
    states = list(states)
    stack = bytearray(stack)
    for i, ctx in enumerate(contexts):
        lane = i & 3
        state = states[lane]
        slot = state & 511
        symbol, freq, start = tables[ctx][slot]
        state = freq * (state >> 9) + slot - start
        while state < 1 << 23:
            state = (state << 8) | stack.pop()
        states[lane] = state
        yield symbol
    assert not stack and states == [1 << 23] * 4


def neighbours(q, width, height, alphabet):
    # The caller appends each decoded q before requesting the next context.
    for y in range(height):
        for x in range(width):
            if x == 0:
                yield 3 * alphabet - 1
            elif y == 0:
                yield 2 * alphabet - 1 + q[-1]
            else:
                yield q[-1] + q[-width]


def volume(data):
    source = BytesIO(data)
    header = read(source, "4sHH")
    assert header == (b"RDL1", 1, 0)
    width, height, planes = read(source, "3I")
    qmax, = read(source, "B")
    qsize, rsize = read(source, "2I")
    assert width and height and planes
    assert bool(qsize) == bool(rsize)
    qm, rm = source.read(qsize), source.read(rsize)
    end = source.tell()
    checksum, = read(source, "I")
    assert checksum == crc32(data[:6] + data[8:end])
    alphabet = qmax + 1
    if qsize:
        qt = model(qm, 3 * alphabet, alphabet)
        rt = model(rm, alphabet, 2 * qmax + 1)
    pixels = []
    for j in range(planes):
        start = source.tell()
        z, nq, nr = read(source, "3I")
        assert z == j
        raw = nq == 0xffffffff
        if raw:
            assert nr == 2 * width * height
            payload = source.read(nr)
        else:
            assert qsize, "compressed plane requires both models"
            qs, rs = read(source, "4I"), read(source, "4I")
            qb, rb = source.read(nq), source.read(nr)
        end = source.tell()
        checksum, = read(source, "I")
        assert checksum == crc32(data[start:end])
        if raw:
            pixels.extend(unpack(f"<{width * height}H", payload))
            continue
        q = []
        for symbol in decode(qs, qb, qt, neighbours(q, width, height, alphabet)):
            q.append(symbol)
        for i, remainder in enumerate(decode(rs, rb, rt, q)):
            assert remainder <= 2 * q[i]
            pixels.append(q[i] ** 2 + remainder)
    assert len(pixels) == width * height * planes and source.tell() == len(data)
    return pixels


if __name__ == "__main__":
    pixels = volume(FIXTURE.read_bytes())
    values = [0, 1, 2, 3, 4, 7, 8, 65535]
    assert pixels == [values[(5 * i + i // 7 + i // 31) % 8] for i in range(459)]
    print(f"Verified checksums, stacks, lane states and {len(pixels)} pixels")

    raw = FIXTURE.with_name("rdl1_reference_v1.rdlt")
    assert volume(raw.read_bytes()) == [
        x * 17 + y * 31 + z * 101 + x * y * 3
        for z in range(3) for y in range(5) for x in range(7)
    ]

    # Exercise every combination, including a raw plane between coded ones.
    from rdl1_vector import vector
    for mask in range(8):
        assert volume(vector(raw_mask=mask)) == pixels
    print("Verified the raw fixture and all eight three-plane storage patterns")
