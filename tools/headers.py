"""Makes the list of the headers that NES games need, which say what their cartridge has. Files often have a wrong one.

python3 tools/headers.py DATASET > static/datasets/NES/headers.json     In rom-manager's folder.

DATASET is its static/datasets/NES/dataset.json, which has the checksums of each game with its header (.nes) and without
it (.unh), but not the header. As a CRC32 adds up bit by bit, both tell what the CRC32 of the header is, and very few of
the ones that a game may have give it. A game is left out when there is none, or more than one.

The result has, for each header, from its fifth byte on, the CRC32 of the games without it.
"""
import collections, itertools, json, sys, zlib

MAGIC = b'NES\x1a'
# The RAM of the cartridge: for work, and in the upper half the one with a battery. Then the one for pictures.
RAM = [0, 7, 5, 8, 9, 4, 3, 0x70, 0x77, 0x40, 0x50, 0x80, 0x90, 0x97, 0x30, 0x60]
PICTURES = [7, 8, 9, 0x70, 0x77, 10, 11]


def crc(data, before=0):
    return zlib.crc32(data, before) & 0xFFFFFFFF


BASE = crc(MAGIC + bytes(12))
# What each value of each byte of the header changes in its CRC32.
CHANGE = [[crc(bytes(i) + bytes([value]) + bytes(15 - i)) ^ crc(bytes(16)) for value in range(256)] for i in range(16)]


def solver(length):
    """From a change in the CRC32 of a game with its header to the change in the one of the header."""
    zeros = bytes(length)
    rows = {}
    for bit in range(32):
        change, by = crc(zeros, 1 << bit) ^ crc(zeros), 1 << bit
        for top in sorted(rows, reverse=True):
            if change >> top & 1:
                change, by = change ^ rows[top][0], by ^ rows[top][1]
        rows[change.bit_length() - 1] = change, by
    rows = sorted(rows.items(), reverse=True)

    def solve(change):
        found = 0
        for top, (row, by) in rows:
            if change >> top & 1:
                change, found = change ^ row, found ^ by
        return found
    return solve, crc(zeros, BASE) ^ crc(zeros)


def splits(size):
    """How much is program and how much pictures. Each is a power of two, as chips are."""
    chips = [0] + [1 << i for i in range(8)]
    return [(p, c) for p in chips[1:] for c in chips if p * 16384 + c * 8192 == size]


def boards():
    """By battery: the ways to wire a cartridge, by what they change."""
    found = {}, {}
    for battery, wiring, mapper, kind in itertools.product((0, 2), (0, 1, 8, 9), range(256), range(6)):
        low, high, more = battery | wiring | (mapper & 15) << 4, (mapper & 0xF0) | 8, kind << 4
        found[battery > 0].setdefault(CHANGE[6][low] ^ CHANGE[7][high] ^ CHANGE[8][more], []).append((low, high, more))
    return found


def headers(need, size, boards, plugged):
    """The ones that change it in what is needed."""
    found = []
    for p, c in splits(size):
        sized = need ^ CHANGE[4][p] ^ CHANGE[5][c]
        for ram, pictures, tv, plug in itertools.product(RAM, [0] if c else PICTURES, range(4), plugged):
            rest = CHANGE[10][ram] ^ CHANGE[11][pictures] ^ CHANGE[12][tv] ^ CHANGE[15][plug]
            for low, high, more in boards[ram > 15].get(sized ^ rest, ()):
                found.append(bytes([p, c, low, high, more, 0, ram, pictures, tv, 0, 0, plug]))
    return found


def main():
    games = json.load(open(sys.argv[1]))['list']
    bare = {game['fileName'][:-4]: game for game in games if game['fileName'].endswith('.unh')}
    wirings, solvers = boards(), {}
    known, several, none = collections.defaultdict(set), 0, 0
    for game in games:
        body = bare.get(game['fileName'][:-4])
        if not game['fileName'].endswith('.nes') or not body or game['size'] != body['size'] + 16:
            continue
        size = body['size']
        if size not in solvers:
            solvers[size] = solver(size)
        solve, start = solvers[size]
        need = solve(int(game['crc'], 16) ^ start ^ int(body['crc'], 16))
        # Nearly all of them are for the usual controller.
        found = headers(need, size, wirings, [1]) or headers(need, size, wirings, [0, *range(2, 0x40)])
        if len(found) == 1:
            known[found[0].hex()].add(body['crc'].upper())
        several, none = several + (len(found) > 1), none + (not found)
    print('%d games, %d with several headers, %d with none' % (sum(map(len, known.values())), several, none), file=sys.stderr)
    print('{\n%s\n}' % ',\n'.join('"%s": %s' % (header, json.dumps(sorted(crcs))) for header, crcs in sorted(known.items())))


if __name__ == '__main__':
    main()
