"""Generate and check a small compressed Radelta v1 test vector using only Python.

Run without arguments to compare with the committed fixture. Use --write to
regenerate it. This example assumes trusted input and always codes both blocks.
"""
import argparse
from collections import Counter, defaultdict
from math import isqrt
from pathlib import Path
from struct import pack
from zlib import crc32

X, Y, Z, DEPTH = 17, 9, 3, 2
L = 1 << 23
FIXTURE = Path(__file__).resolve().parents[1] / "native/tests/fixtures/rdl1_rans_v1.rdlt"


def varint(n):
    result = bytearray()
    while n >= 128:
        result.append(128 | (n & 127))
        n >>= 7
    result.append(n)
    return result


def context(q, i, alphabet):
    if i % X == 0:
        return 4 * alphabet
    left = q[i - 1]
    if (i // X) % Y == 0:
        return 3 * alphabet + left
    up = q[i - X]
    previous = q[i - X * Y] if i >= X * Y else (left + up) // 2
    return left + up + previous


def model(streams, contexts, alphabet):
    counts = defaultdict(Counter)
    for stream in streams:
        for ctx, symbol in stream:
            counts[ctx][symbol] += 1

    blob = bytearray(pack("<IHB", contexts, alphabet, 0))
    blob += varint(len(counts))
    table = {}
    last_ctx = 0
    for ctx, row in sorted(counts.items()):
        blob += varint(ctx - last_ctx) + varint(len(row))
        last_ctx = ctx
        # Reserve one slot per observed symbol. Partition the remaining slots
        # by cumulative count. Other valid allocations can give different bytes.
        spare = 512 - len(row)
        total = sum(row.values())
        last_symbol = cumulative = seen = 0
        for index, (symbol, count) in enumerate(sorted(row.items())):
            seen += count
            end = index + 1 + spare * seen // total
            freq = end - cumulative
            table[ctx, symbol] = cumulative, freq
            blob += varint(symbol - last_symbol)
            if index + 1 < len(row):
                blob += varint(freq)
            last_symbol, cumulative = symbol, end
    return blob, table


def encode(stream, table):
    states = [L] * 4
    stack = bytearray()
    for i in reversed(range(len(stream))):
        start, freq = table[stream[i]]
        state = states[i % 4]
        while state >= ((L >> 9) << 8) * freq:
            stack.append(state & 255)
            state >>= 8
        states[i % 4] = (state // freq) * 512 + state % freq + start
    return pack("<4I", *states), stack


def vector():
    pixels = [(0, 1, 2, 3, 4, 7, 8, 65535)[(i * 5 + i // 7 + i // 31) % 8]
              for i in range(X * Y * Z)]
    alphabet = isqrt(max(pixels)) + 1
    qs, rs = [], []
    for z in range(0, Z, DEPTH):
        block = pixels[z * X * Y:(z + DEPTH) * X * Y]
        q = [isqrt(v) for v in block]
        qs.append([(context(q, i, alphabet), s) for i, s in enumerate(q)])
        rs.append([(s, v - s * s) for s, v in zip(q, block)])

    qm, qt = model(qs, 4 * alphabet + 1, alphabet)
    rm, rt = model(rs, alphabet, 2 * alphabet - 1)
    data = bytearray(pack("<4sHHIIIIHHBBIII", b"RDL1", 1, 0, X, Y, Z, DEPTH,
                          alphabet - 1, 2 * (alphabet - 1), 4, 0, len(qm), len(rm), len(qs)))
    data += qm + rm
    data += pack("<I", crc32(data[:6] + data[8:]))
    for j, (q, r) in enumerate(zip(qs, rs)):
        qstates, qb = encode(q, qt)
        rstates, rb = encode(r, rt)
        assert qb and rb
        z = j * DEPTH
        record = pack("<4I", z, min(DEPTH, Z - z), len(qb), len(rb))
        record += qstates + rstates + qb + rb
        data += record + pack("<I", crc32(record))
    return data


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true")
    data = vector()
    if parser.parse_args().write:
        FIXTURE.write_bytes(data)
    if FIXTURE.read_bytes() != data:
        raise SystemExit("RDL1 fixture differs from the reference encoder")
    print(f"{FIXTURE.name} matches ({len(data)} bytes)")
