"""Generate and check a small compressed Radelta v1 test vector using only Python.

Run without arguments to compare with the committed fixture. Use --write to
regenerate it. The default fixture codes all three planes. Tests can force
individual planes to raw storage with one bit per plane in raw_mask.
"""
import argparse
from collections import Counter, defaultdict
from math import isqrt
from pathlib import Path
from struct import pack
from zlib import crc32

X, Y, Z = 17, 9, 3
L = 1 << 23
FIXTURE = Path(__file__).resolve().parents[1] / "native/tests/fixtures/rdl1_rans_v1.rdlt"


def context(q, i, alphabet):
    if i % X == 0:
        return 3 * alphabet - 1
    if i < X:
        return 2 * alphabet - 1 + q[i - 1]
    return q[i - 1] + q[i - X]


def model(streams, contexts, alphabet):
    counts = defaultdict(Counter)
    for stream in streams:
        for ctx, symbol in stream:
            counts[ctx][symbol] += 1

    blob = bytearray()
    table = {}
    for ctx, row in sorted(counts.items()):
        assert 0 <= ctx < contexts
        blob += pack("<H", ctx)
        # Reserve one slot per observed symbol. Partition the remaining slots
        # by cumulative count. Other valid allocations can give different bytes.
        spare = 512 - len(row)
        total = sum(row.values())
        cumulative = seen = 0
        for index, (symbol, count) in enumerate(sorted(row.items())):
            seen += count
            end = index + 1 + spare * seen // total
            freq = end - cumulative
            table[ctx, symbol] = cumulative, freq
            assert 0 <= symbol < alphabet
            while freq:
                run = min(freq, 128)
                blob += pack("<H", ((run - 1) << 9) | symbol)
                freq -= run
            cumulative = end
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


def vector(raw_mask=0):
    pixels = [(0, 1, 2, 3, 4, 7, 8, 65535)[(i * 5 + i // 7 + i // 31) % 8]
              for i in range(X * Y * Z)]
    alphabet = isqrt(max(pixels)) + 1
    qs, rs = [], []
    for z in range(Z):
        block = pixels[z * X * Y:(z + 1) * X * Y]
        q = [isqrt(v) for v in block]
        qs.append([(context(q, i, alphabet), s) for i, s in enumerate(q)])
        rs.append([(s, v - s * s) for s, v in zip(q, block)])

    qm, qt = model(qs, 3 * alphabet, alphabet)
    rm, rt = model(rs, alphabet, 2 * alphabet - 1)
    if raw_mask == (1 << Z) - 1:
        qm = rm = b""
    data = bytearray(pack("<4sHHIIIBII", b"RDL1", 1, 0, X, Y, Z,
                          alphabet - 1, len(qm), len(rm)))
    data += qm + rm
    data += pack("<I", crc32(data[:6] + data[8:]))
    for z, (q, r) in enumerate(zip(qs, rs)):
        if raw_mask & (1 << z):
            block = pixels[z * X * Y:(z + 1) * X * Y]
            record = pack("<3I", z, 0xffffffff, 2 * len(block))
            record += pack(f"<{len(block)}H", *block)
        else:
            qstates, qb = encode(q, qt)
            rstates, rb = encode(r, rt)
            assert qb and rb
            record = pack("<3I", z, len(qb), len(rb))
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
