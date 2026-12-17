"""Scalar decoder for the trusted compressed RDL1 example, without native code.

This is a walkthrough for implementers. It omits raw records, metadata,
resource limits and validation needed for untrusted files.
"""
from io import BytesIO
from pathlib import Path
from struct import calcsize, unpack
from zlib import crc32

FIXTURE = Path(__file__).resolve().parents[1] / "native/tests/fixtures/rdl1_rans_v1.rdlt"


def read(source, fmt):
    return unpack("<" + fmt, source.read(calcsize("<" + fmt)))


def number(source):
    value = 0
    for shift in range(0, 35, 7):
        byte, = read(source, "B")
        value |= (byte & 127) << shift
        if byte < 128:
            return value
    raise ValueError("invalid varint")


def model(blob, expected_contexts, expected_alphabet):
    source = BytesIO(blob)
    header = read(source, "IHB")
    assert header == (expected_contexts, expected_alphabet, 0)
    tables = {}
    ctx = 0
    for _ in range(number(source)):
        ctx += number(source)
        row = []
        symbol = 0
        count = number(source)
        for index in range(count):
            symbol += number(source)
            freq = number(source) if index + 1 < count else 512 - len(row)
            row.extend([(symbol, freq, len(row))] * freq)
        assert len(row) == 512
        tables[ctx] = row
    assert source.tell() == len(blob)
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


def neighbours(q, width, height, depth, alphabet):
    # The caller appends each decoded q before requesting the next context.
    for z in range(depth):
        for y in range(height):
            for x in range(width):
                if x == 0:
                    yield 4 * alphabet
                elif y == 0:
                    yield 3 * alphabet + q[-1]
                else:
                    pair = q[-1] + q[-width]
                    yield pair + (q[-width * height] if z else pair // 2)


def volume(data):
    source = BytesIO(data)
    header = read(source, "4sHH")
    assert header == (b"RDL1", 1, 0)
    width, height, planes, step = read(source, "4I")
    qmax, rmax, lanes, reserved = read(source, "HHBB")
    assert (rmax, lanes, reserved) == (2 * qmax, 4, 0)
    qsize, rsize, blocks = read(source, "3I")
    alphabet = qmax + 1
    qt = model(source.read(qsize), 4 * alphabet + 1, alphabet)
    rt = model(source.read(rsize), alphabet, rmax + 1)
    end = source.tell()
    checksum, = read(source, "I")
    assert checksum == crc32(data[:6] + data[8:end])
    pixels = []
    for j in range(blocks):
        start = source.tell()
        z, depth, nq, nr = read(source, "4I")
        assert z == j * step and depth == min(step, planes - z)
        assert nq != 0xffffffff
        qs, rs = read(source, "4I"), read(source, "4I")
        qb, rb = source.read(nq), source.read(nr)
        end = source.tell()
        checksum, = read(source, "I")
        assert checksum == crc32(data[start:end])
        q = []
        for symbol in decode(qs, qb, qt, neighbours(q, width, height, depth, alphabet)):
            q.append(symbol)
        for i, remainder in enumerate(decode(rs, rb, rt, q)):
            pixels.append(q[i] ** 2 + remainder)
    assert len(pixels) == width * height * planes and source.tell() == len(data)
    return pixels


if __name__ == "__main__":
    pixels = volume(FIXTURE.read_bytes())
    values = [0, 1, 2, 3, 4, 7, 8, 65535]
    assert pixels == [values[(5 * i + i // 7 + i // 31) % 8] for i in range(459)]
    print(f"Verified checksums, stacks, lane states and {len(pixels)} pixels")
