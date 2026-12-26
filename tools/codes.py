"""Makes the list of the codes that Mega Drive games have inside, to know the changed ones by it.

python3 tools/codes.py DATASET DAT... > static/datasets/MegaDrive/codes.json     In rom-manager's folder.

DATASET is its static/datasets/MegaDrive/dataset.json. The DATs are "metadat/no-intro" and "metadat/serial" of
libretro-database (CC BY-SA 4.0). Each code leads to the CRC32 of a release of each game that has it.
"""
import json, re, sys


def key(code):
    """As codeKey in MisterCovers.ts."""
    found = re.match(r'(?:(?:GM|AI|G[A-Z])\s+)?([A-Z]*)[\s-]*(\d{3,8})', code.strip().upper())
    if not found or int(found[2]) == 0:
        return None
    letters = '' if found[1] in ('MK', 'GM') else found[1]
    return '%s%d' % (letters, int(found[2]))


names = {game['crc'].upper(): re.sub(r'\s*\(.*$', '', game['name']) for game in json.load(open(sys.argv[1]))['list']}
codes = {}
for path in sys.argv[2:]:
    for game in open(path, encoding='utf-8').read().split('\ngame (')[1:]:
        for crc in re.findall(r'\bcrc ([0-9A-Fa-f]{8})\b', game):
            crc = crc.upper()
            for code in set(re.findall(r'\bserial "([^"]*)"', game)):
                if key(code) and crc in names:
                    codes.setdefault(key(code), {}).setdefault(names[crc], crc)
# Some were never given one of their own, and say nothing.
lines = ['%s: %s' % (json.dumps(code), json.dumps(list(games.values()))) for code, games in sorted(codes.items()) if len(games) <= 6]
print('{\n%s\n}' % ',\n'.join(lines))
