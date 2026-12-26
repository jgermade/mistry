"""Makes the list of the games that were sold with other names, for the systems whose games have a code.

python3 tools/regions.py GBA static/datasets/GBA/source.dat > static/datasets/GBA/names.json     In rom-manager's folder.

The code of Game Boy Advance and Nintendo 64 games has three characters for the game and one for the region. The DAT
is "metadat/no-intro" of libretro-database (CC BY-SA 4.0). The first name of each game is the one of its folder.
"""
import json, re, sys

# Not something to play as sold, and it may have the code of another.
ODD = re.compile(r'\((?:[^)]*\b)?(?:Beta|Proto|Demo|Sample|Pirate|Unl|Aftermarket|Kiosk)\b')

# These have the code of another game, or their name is also the one of another.
APART = {
    'GBA': {'GBA Movie Player - 2nd Version', 'GBA AV Adapter', 'GBA Jukebox', 'Music Recorder MP3', 'Disney Princesas', 'Dog Trainer',
            'Gadget Racers', 'Disney Sports - Football', 'Kim Possible'},
    'N64': {'Manic Miner 64', 'Legend of Zelda, The - Ocarina of Time - Master Quest', 'Zelda no Densetsu - Toki no Ocarina GC Ura'},
}

# Names that are not in the DAT, or without a code there.
ALSO = {
    'GBA': [
        ['Advance Wars 2 - Black Hole Rising', 'Advance Wars 2'],
        ['Carrera Power Slide', 'Carrera Power'],
        ['Go! Go! Beckham! - Adventure on Soccer Island', 'Go! Go! Beckham'],
        ['Harry Potter and the Goblet of Fire', 'Harry Potter IV - El Caliz del Fuego'],
        ['Harvest Moon - Friends of Mineral Town', 'Harvest chico-DESCARGA ROMS RETRO.gba'],
        ['High Heat Major League Baseball 2002', 'High Heat Baseball 2002'],
        ['Inspector Gadget - Advance Mission', 'Inspector Gadget'],
        ['Legend of Zelda, The - A Link to the Past & Four Swords', 'Zelda - A Link to the Past'],
        ['Mega Man Zero', 'Rockman Zero', 'Megaman Zero 1'],
        ['Pokemon - Ruby Version', 'Pokemon Rubi'],
        ['Pokemon - Sapphire Version', 'Pok\u0412mon Zafiro'],
    ],
    'N64': [
        ['GoldenEye 007', '007 - GoldenEye'],
        ['Legend of Zelda, The - Ocarina of Time - Master Quest', 'Zelda no Densetsu - Toki no Ocarina GC Ura'],
    ],
}


def rank(regions):
    return next((n for n, one in enumerate(['USA', 'World', 'Europe', 'Australia']) if one in regions), 9)


def games(system, dat):
    named = {}
    for game in dat.split('\ngame (')[1:]:
        name = re.search(r'\bname "([^"]*)"', game)[1]
        title, _, tags = name.partition(' (')
        if ODD.search(name) or title in APART[system]:
            continue
        for code in set(re.findall(r'\bserial "N?([A-Z0-9]{3})[A-Z]"', game)):
            names = named.setdefault(code, {})
            names[title] = min(names.get(title, 9), rank(tags.split(')')[0]))
    found = [sorted(names, key=lambda name: (names[name], name)) for names in named.values() if len(names) > 1]
    for names in ALSO[system]:
        known = next((one for one in found if one[0] == names[0]), None)
        if known:
            known += names[1:]
        else:
            found.append(names)
    every = [name for names in found for name in names]
    twice = {name for name in every if every.count(name) > 1}
    assert not twice, twice
    return sorted(found)


if __name__ == '__main__':
    lines = [json.dumps(names, ensure_ascii=False) for names in games(sys.argv[1], open(sys.argv[2], encoding='utf-8').read())]
    print('[\n  ' + ',\n  '.join(lines) + '\n]')
