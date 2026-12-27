"""Drives Mistry on a real MiSTer with a virtual keyboard. Start it with scripts/device-test.sh.

python3 device_test.py pause|size|home|state-snes|state-n64|systems|web|rows|patches|loading    Screens go to /tmp/mistry-test/. Always returns to the menu core.
"""
import fcntl, glob, json, mmap, os, signal, struct, subprocess, sys, time, zipfile, zlib
import urllib.error, urllib.parse, urllib.request

UP, LEFT, RIGHT, DOWN, ENTER, ESC, F12 = 103, 105, 106, 108, 28, 1, 88
PREVIOUS, NEXT, TAB, BACKSPACE = 12, 13, 15, 14  # what L, R, X and Y of a gamepad become
SERVICE = '/media/fat/mistry/mistry'
THEME = '/media/fat/mistry/theme'
FAVOURITES = '/media/fat/mistry/favourites'
OUT = '/tmp/mistry-test'
failures = []


def cmd(line, wait=0.3):
    fd = os.open('/dev/MiSTer_cmd', os.O_WRONLY | os.O_NONBLOCK)
    os.write(fd, line.encode() + b'\n')
    os.close(fd)
    time.sleep(wait)


def core():
    return open('/tmp/CORENAME').read().strip()


def processes(prefix):
    for pid in filter(str.isdigit, os.listdir('/proc')):
        try:
            exe = os.readlink('/proc/%s/exe' % pid)
        except OSError:
            continue
        if exe.startswith(prefix):
            yield int(pid), exe


def main_exe():
    return next((exe for _, exe in processes('/media/fat/') if 'MiSTer' in exe), '')


def service():
    return next((pid for pid, exe in processes(SERVICE) if exe == SERVICE), None)


def read(path):
    for _ in range(40):
        try:
            text = open(path).read().strip()
            if text:
                return text
        except OSError:
            pass
        time.sleep(0.1)
    return 'NOTHING IN ' + path


def state():
    """What the main program thinks."""
    if os.path.exists('/tmp/mistry_state'):
        os.remove('/tmp/mistry_state')
    cmd('mistry_state', 0.1)
    return read('/tmp/mistry_state')


def glance(line, path):
    """Like the others, without waiting for a main program that is starting again."""
    if os.path.exists(path):
        os.remove(path)
    try:
        cmd(line, 0)
    except OSError:
        return ''
    for _ in range(20):
        time.sleep(0.01)
        if os.path.exists(path) and os.path.getsize(path):
            return open(path).read().strip()
    return ''


def settled(*wanted):
    """The state once it is as wanted: the FPGA's own report lags a little."""
    for _ in range(8):
        text = state()
        if all(w in text for w in wanted):
            break
        time.sleep(0.15)
    return text, wanted


def dump(name):
    """What the service thinks, and a picture of it."""
    text = '%s/%s.txt' % (OUT, name)
    if os.path.exists(text):
        os.remove(text)
    cmd('mistry_dump %s/%s.png' % (OUT, name), 0.1)
    return read(text)


def check(name, text, *wanted):
    ok = all(w in text for w in wanted)
    print('%-4s %s | %s' % ('ok' if ok else 'FAIL', name, text), flush=True)
    if not ok:
        failures.append(name)
    return ok


def check_state(name, *wanted):
    text, wanted = settled(*wanted)
    return check(name, text, *wanted)


class Keyboard:
    def __init__(self):
        self.fd = os.open('/dev/uinput', os.O_WRONLY | os.O_NONBLOCK)
        fcntl.ioctl(self.fd, 0x40045564, 1)
        for code in (UP, DOWN, LEFT, RIGHT, ENTER, ESC, F12, PREVIOUS, NEXT, TAB, BACKSPACE):
            fcntl.ioctl(self.fd, 0x40045565, code)
        os.write(self.fd, struct.pack('80sHHHHI', b'Mistry test keyboard', 3, 0x1234, 0x5678, 1, 0) + b'\0' * 1024)
        fcntl.ioctl(self.fd, 0x5501)
        time.sleep(3)

    def send(self, code, value):
        os.write(self.fd, struct.pack('llHHi', 0, 0, 1, code, value) + struct.pack('llHHi', 0, 0, 0, 0, 0))

    def tap(self, *codes, wait=0.25):
        for code in codes:
            self.send(code, 1)
            time.sleep(0.07)
            self.send(code, 0)
            time.sleep(0.07)
        time.sleep(wait)

    def hold(self, code, seconds):
        self.send(code, 1)
        time.sleep(seconds)
        self.send(code, 0)
        time.sleep(0.2)

    def close(self):
        fcntl.ioctl(self.fd, 0x5502)
        os.close(self.fd)


def select_item(kb, label):
    for _ in range(8):
        if 'item=' + label in dump('scratch'):
            return
        kb.tap(DOWN)


def snes_slot():
    """The game's menu index changed from 0 to 1 when the core got save states."""
    dates = [f[-12:-4] for f in glob.glob('/media/fat/_Console/SNES_*.rbf')]
    return 1 if max(dates) >= '20250707' else 0


def game(system, *names):
    """Where a game is in the folder of its system: loose, or in the zip that Mistry made."""
    folder = '/media/fat/games/' + system
    loose = next((name for name in names if os.path.exists(folder + '/' + name)), None)
    if loose:
        return loose
    with zipfile.ZipFile(folder + '/Originals.zip') as made:
        return 'Originals.zip/' + min((n for n in made.namelist() if n.split('/')[-1] in names), key=len)


def start(system, delay, index, path, wait):
    with open('/tmp/mistry_test.mgl', 'w') as f:
        f.write('<mistergamedescription>\n<rbf>_Console/%s</rbf>\n'
                '<file delay="%d" type="f" index="%d" path="%s"/>\n</mistergamedescription>\n'
                % (system, delay, index, path))
    cmd('load_core /tmp/mistry_test.mgl', wait)


def start_snes():
    start('SNES', 2, snes_slot(), game('SNES', 'F-Zero (USA).sfc'), 12)
    return check('SNES runs on the Mistry build', core() + ' ' + main_exe(), 'SNES', 'mistry')


def pause():
    if not start_snes():
        return
    kb = Keyboard()
    try:
        kb.tap(F12, wait=1.5)
        check('pause opens and starts the service', state(), 'main=pause', 'opening=0')
        check('one of the styles is shown', dump('first'), 'view=Pause')
        if 'style=full' in dump('scratch'):
            select_item(kb, 'Menu style')
            kb.tap(ENTER)
        check_state('OSD style', 'osd=1', 'fpga_fb=0', 'keys=1')
        check('OSD picture', dump('osd'), 'style=osd')
        select_item(kb, 'Menu style')
        kb.tap(ENTER, wait=0.5)
        check_state('full style', 'osd=0', 'fpga_fb=1', 'keys=1')
        dump('full')
        state()
        kb.tap(UP, DOWN, UP, DOWN)
        check('cursor moves', state(), 'main=pause')
        select_item(kb, 'Change game')
        kb.tap(ENTER, wait=1.2)
        check('library opens on this game', dump('library'), 'view=Library', 'tab=SNES', 'game=F-Zero')
        state()
        kb.tap(RIGHT, LEFT, RIGHT, LEFT)
        check_state('library cursor moves', 'fpga_fb=1')
        titles = [t.split('\t')[0] for t in subprocess.check_output(
            [SERVICE, 'games', '/media/fat', 'SNES'], universal_newlines=True).splitlines()]
        at = [titles.index(dump('scratch').split(' game=')[1].split(' screen=')[0])]
        kb.hold(RIGHT, 1.0)
        at.append(titles.index(dump('scratch').split(' game=')[1].split(' screen=')[0]))
        check('holding an arrow repeats', '%s from %d to %d' % (at[1] - at[0] >= 5, at[0], at[1]), 'True')
        kb.tap(NEXT, wait=0.6)
        check('tabs change system', dump('n64'), 'tab=Nintendo 64')
        kb.tap(PREVIOUS, ESC, F12)
        check_state('menu key closes', 'main=none', 'fpga_fb=0', 'keys=0')

        kb.tap(F12, wait=0.6)
        check('opens again', state(), 'main=pause', 'opening=0')
        os.kill(service(), signal.SIGKILL)
        time.sleep(0.6)
        check_state('a dead service leaves the classic menu', 'main=none', 'fpga_fb=0', 'keys=1', 'outputs=2')
        kb.tap(F12)
        check('the classic menu closes', state(), 'main=none', 'keys=0')

        kb.tap(F12, wait=1.5)
        check('the service is started again', state(), 'main=pause', 'opening=0')
        os.kill(service(), signal.SIGSTOP)
        kb.tap(DOWN, wait=3.6)
        check_state('a stuck service leaves the classic menu', 'main=none', 'fpga_fb=0', 'keys=1')
        os.kill(service(), signal.SIGCONT)
        kb.tap(F12)

        kb.tap(F12, wait=1)
        select_item(kb, 'Change game')
        kb.tap(ENTER, wait=0.8)
        kb.hold(RIGHT, 1.2)
        kb.tap(BACKSPACE, wait=0.5)
        if 'version=' in dump('versions'):
            kb.tap(BACKSPACE, wait=0.5)
            check('Y closes the versions', dump('versions-closed'), 'focus=Games query=')
        kb.tap(ENTER, wait=11)
        check('launches another game', core() + ' ' + state(), 'SNES', 'main=none')
        dump('launched')
    finally:
        kb.close()


def size():
    """The video mode changes with the menu open, as when a monitor is switched on."""
    if not start_snes():
        return
    kb = Keyboard()
    try:
        kb.tap(F12, wait=1.5)
        if 'style=osd' in dump('scratch'):
            select_item(kb, 'Menu style')
            kb.tap(ENTER, wait=0.5)
        check_state('full style', 'main=pause', 'fpga_fb=1')
        cmd('video_mode 1280,48,112,248,1024,1,3,38,108000', 2)
        check_state('redrawn at 1280x1024', 'main=pause', 'fpga_fb=1', 'size=1280x1024')
        dump('pause54')
        select_item(kb, 'Change game')
        kb.tap(ENTER, wait=1.2)
        check('library at 1280x1024', dump('library54'), 'view=Library')
        state()
        kb.tap(RIGHT, LEFT, RIGHT)
        check_state('cursor moves', 'fpga_fb=1')
        cmd('mistry_monitor', 1)
        check_state('comes back when a monitor is detected', 'main=pause', 'fpga_fb=1')
        kb.tap(F12)
        check_state('closes', 'main=none', 'fpga_fb=0', 'keys=0')
    finally:
        kb.close()


def picture():
    """A coarse sample of the frame the core is drawing, from the scaler's buffer."""
    fd = os.open('/dev/mem', os.O_RDONLY)
    try:
        area = mmap.mmap(fd, 2048 * 1024 * 3, mmap.MAP_SHARED, mmap.PROT_READ, offset=0x20000000)
    finally:
        os.close(fd)
    try:
        start, w, h, line = struct.unpack('>2xH2xHHH', area[:12])
        out = []
        for y in range(4, h - 4, 8):
            at = start + y * line
            row = area[at:at + w * 3]
            out += [row[x * 3 + c] for x in range(4, w - 4, 8) for c in range(3)]
        return out
    finally:
        area.close()


def film(seconds):
    end, frames = time.time() + seconds, []
    while time.time() < end:
        frames.append(picture())
        time.sleep(0.05)
    return frames


def distance(a, b):
    """Mean difference per colour (0 to 255) of the two most alike frames of each film."""
    pairs = [sum(abs(p - q) for p, q in zip(x, y)) / len(x) for x in a for y in b if x and len(x) == len(y)]
    return min(pairs) if pairs else 999.0


def choose(kb, label, slot):
    """Opens the menu and saves to or loads from a slot, answering yes if asked."""
    kb.tap(F12, wait=1)
    select_item(kb, label)
    for _ in range(4):
        if 'slot=%d' % slot in dump('scratch'):
            break
        kb.tap(RIGHT)
    text = dump('slots')
    kb.tap(ENTER, wait=0.4)
    if '?' in dump('asking'):
        kb.tap(ENTER)
    return text


def full_style(kb):
    kb.tap(F12, wait=1.5)
    if 'style=osd' in dump('scratch'):
        select_item(kb, 'Menu style')
        kb.tap(ENTER)
    kb.tap(F12, wait=0.6)


def states(system, delay, index, path, boot, later, slot=2):
    """Saves, lets the game move on, loads. Then loads again after restarting the core.

    `boot` and `later` are seconds into the game when the picture is clearly different.
    """
    pattern = '/media/fat/savestates/%s/*' % system
    name = os.path.splitext(os.path.basename(path))[0]
    mine = '/media/fat/mistry/test-states'
    known = open(mine).read().splitlines() if os.path.exists(mine) else []
    others = [f for f in glob.glob(pattern) if f not in known]
    if others:
        sys.exit('save states that are not from this test, not touching them: %s' % others)
    with open(mine, 'a') as f:
        f.write('/media/fat/savestates/%s/%s_%d.ss\n' % (system, name, slot))
    before = time.time()
    start(system, delay, index, path, boot)
    check('the game runs on the Mistry build', core() + ' ' + main_exe(), system, 'mistry')
    kb = Keyboard()
    try:
        full_style(kb)
        check('saving is offered', choose(kb, 'Save state', slot), 'item=Save state slot=%d' % slot)
        saved = film(2)
        time.sleep(later)
        files = [(os.path.basename(f), os.path.getsize(f)) for f in glob.glob(pattern) if os.path.getmtime(f) >= before - 2]
        check('one file on the SD card', '%d %s' % (len(files), files), '1 [', '_%d.ss' % slot)
        shot = '/media/fat/mistry/states/%s/%s_%d.png' % (system, name, slot)
        check('its picture is kept', '%d s old' % (time.time() - os.path.getmtime(shot)), '')
        moved = distance(saved, film(1))
        check('the game moved on', '%s difference %.1f' % (moved > 6, moved), 'True')
        check('loading is offered', choose(kb, 'Load state', slot), 'item=Load state slot=%d' % slot)
        back = distance(saved, film(2))
        check('loading goes back', '%s difference %.1f' % (back < moved / 3, back), 'True')
        check_state('back in the game', 'main=none', 'fpga_fb=0', 'keys=0')
    finally:
        kb.close()

    start(system, delay, index, path, 9)
    kb = Keyboard()
    try:
        fresh = distance(saved, film(0.5))
        choose(kb, 'Load state', slot)
        back = distance(saved, film(2))
        check('loading works after a restart', '%s difference %.1f, before loading %.1f' % (
            back < moved / 3, back, fresh), 'True')
    finally:
        kb.close()


def state_snes():
    states('SNES', 2, snes_slot(), game('SNES', 'Super Mario World (USA).sfc'), 12, 12)


def state_n64():
    """The core reserves the memory but cannot save (2026-07-26), so nothing is offered."""
    start('N64', 1, 1, game('N64', 'Super Mario 64 (USA).n64', 'Super Mario 64 (USA).v64'), 14)
    check('the game runs on the Mistry build', core() + ' ' + main_exe(), 'N64', 'mistry')
    kb = Keyboard()
    try:
        kb.tap(F12, wait=1.5)
        seen = []
        for _ in range(8):
            seen.append(dump('n64pause').split('item=')[1].split(' slot=')[0])
            kb.tap(DOWN)
        check('no save states', '%s, %s' % ('state' not in str(seen), seen), 'True', 'Exit game')
        kb.tap(F12)
        check_state('closes', 'main=none', 'fpga_fb=0', 'keys=0')
    finally:
        kb.close()


def rows():
    """The rows theme: shown, moved around, and how long each step takes."""
    kept = open(THEME).read() if os.path.exists(THEME) else None
    open(THEME, 'w').write('rows\n')
    cmd('load_core /media/fat/menu.rbf', 9)
    kb = Keyboard()
    try:
        check_state('home opens by itself', 'main=home', 'opening=0', 'fpga_fb=1')
        check('it is the rows theme', dump('rows'), 'theme=Rows', 'focus=Rows')
        state()
        slowest = []
        for key, name in ((RIGHT, 'along a row'), (DOWN, 'to the next row'), (NEXT, 'to the next letter')):
            kb.tap(key, wait=1.5)
            state()
            kb.tap(key, wait=1.5)
            text = state()
            slowest.append(float(text.split('max_ms=')[1].split()[0]))
            check('moves ' + name, text, 'main=home')
            if key == DOWN:
                check('the picture was moved, not drawn again', str(' line=0 ' in text), 'False')
        check('quick enough to follow the hand', '%s %s ms' % (max(slowest) < 60, slowest), 'True')
        dump('rows2')
        kb.hold(DOWN, 5)
        time.sleep(0.5)
        if not check('the last row has the tools', dump('rows3'), 'tab=Search focus=Rows'):
            return
        kb.tap(RIGHT, RIGHT, ENTER, wait=0.6)
        check('the theme is chosen here', dump('rows4'), 'tab=Theme focus=Games')
        kb.tap(ENTER, wait=0.8)
        check('and changes at once', dump('scratch') + ' ' + open(THEME).read(), 'theme=Grid', 'grid')
    finally:
        kb.close()
        if kept is None:
            os.remove(THEME)
        else:
            open(THEME, 'w').write(kept)


def star(ask, kb, cookie):
    """A favourite made on the web page is on the TV at once. Starts and ends in the tab of the web."""
    kept = open(FAVOURITES).read() if os.path.exists(FAVOURITES) else None
    call = '/api/favourite?path=SNES/%s&on=' % urllib.parse.quote(game('SNES', 'F-Zero (USA).sfc'))

    def tab(key, name):
        for _ in range(5):
            if 'tab=' + name in dump('scratch'):
                break
            kb.tap(key, wait=0.4)
        return dump('scratch')

    try:
        begin = time.time()
        check('the page makes a favourite', '%d in %.2f s' % (ask(call + 'true', 'POST', b'', cookie)[0], time.time() - begin), '200')
        check('it is on the TV', tab(NEXT, 'Favourites'), 'tab=Favourites')
        before = int(dump('scratch').split('games=')[1].split()[0])
        ask(call + 'false', 'POST', b'', cookie)
        time.sleep(0.5)
        check('and goes from it too', dump('scratch'), 'tab=Favourites', 'games=%d ' % (before - 1))
        tab(PREVIOUS, 'Web')
    finally:
        favourites_back(kept)


def web():
    """Turns the web manager on from Home, uses it, and turns it off."""
    mark = '/media/fat/mistry/web_enabled'
    if os.path.exists(mark):
        sys.exit('the web manager is on: somebody may be using it')

    def ask(path, method='GET', body=None, cookie=''):
        request = urllib.request.Request('http://127.0.0.1:8779' + path, data=body, method=method,
                                         headers={'X-Mistry': '1', 'Cookie': cookie})
        try:
            with urllib.request.urlopen(request, timeout=10) as answer:
                return answer.status, answer.read(), answer.headers.get('Set-Cookie', '')
        except urllib.error.HTTPError as error:
            return error.code, error.read(), ''
        except OSError as error:
            return 0, str(error).encode(), ''

    cmd('load_core /media/fat/menu.rbf', 9)
    kb = Keyboard()
    try:
        kb.tap(PREVIOUS, wait=0.6)
        for _ in range(4):
            if 'tab=Web' in dump('scratch'):
                break
            kb.tap(PREVIOUS, wait=0.4)
        check('there is a tab for it', dump('scratch'), 'tab=Web')
        check('it is off', str(ask('/')[0]), '0')
        kb.tap(ENTER, wait=0.8)
        dump('web')
        check('it starts', '%d %s' % (ask('/')[0], b'PIN' in ask('/')[1]), '200 True')
        check('the card needs the PIN', str(ask('/api/list?path=')[0]), '401')
        pin = open('/media/fat/mistry/web_pin', 'rb').read().strip()
        cookie = ask('/api/login', 'POST', pin)[2].split(';')[0]
        check('the PIN opens it', cookie[:7], 'mistry=')
        check('the page is there', str(b'id="app"' in ask('/', cookie=cookie)[1]), 'True')
        # The smallest file that is there for sure: a game, or one of the zips that Mistry made.
        name = next(n for n in ('F-Zero (USA).sfc', 'Modern.zip') if os.path.exists('/media/fat/games/SNES/' + n))
        path = '/media/fat/games/SNES/' + name
        check('it lists games', ask('/api/list?path=SNES', cookie=cookie)[1].decode()[:4000], name)
        game = '/api/file?path=SNES/' + name.replace(' ', '%20')
        begin = time.time()
        check('it identifies one', '%s in %.2f s' % (
            ask(game.replace('file', 'crc32'), cookie=cookie)[1].decode(), time.time() - begin),
            '%08X' % zlib.crc32(open(path, 'rb').read()))
        size = os.path.getsize(path)
        # A file of this test, taken away by the test itself.
        mine = '/media/fat/games/SNES/mistry-device-test.bin'
        data = os.urandom(1 << 20)
        if not os.path.exists(mine):
            try:
                begin = time.time()
                status = ask('/api/file?path=SNES/mistry-device-test.bin', 'PUT', data, cookie)[0]
                took = time.time() - begin
                same = os.path.exists(mine) and open(mine, 'rb').read() == data
                check('it adds a file', '%d %s in %.2f s' % (status, same, took), 'True')
            finally:
                if os.path.exists(mine):
                    os.remove(mine)
        check('it does not delete games', str(ask(game, 'DELETE', cookie=cookie)[0]), '403')
        check('it does not replace games', str(ask(game, 'PUT', b'x', cookie)[0]), '409')
        check('the game is as it was', str(os.path.getsize(path) == size), 'True')
        begin = time.time()
        found = json.loads(ask('/api/search?text=fzero', cookie=cookie)[1])
        names = [one['title'] for one in found['games'] if one['system'] == 'SNES']
        check('it finds games in all the systems', '%s in %.2f s' % (names[:1], time.time() - begin), 'F-Zero')
        star(ask, kb, cookie)
        kb.tap(ENTER, wait=0.8)
        check('it stops', '%s %s' % (ask('/')[0], os.path.exists(mark)), '0 False')
    finally:
        kb.close()
        if os.path.exists(mark):
            os.remove(mark)


def systems():
    """Starts a game of every kind the way Home does. Passes when the picture changes by itself."""
    for system, title, name, wait in (
            ('_Arcade', '1942 (Revision B)', '1942', 14),
            ('NEOGEO', 'Metal Slug: Super Vehicle-001', 'NEOGEO', 24),
            ('SMS', 'Alex Kidd in Miracle World (USA, Europe', 'SMS', 10),
            ('MegaDrive', 'Sonic the Hedgehog', 'MegaDrive', 12),
            ('GBA', 'Goodboy Galaxy', 'GBA', 14),
            ('N64', 'Super Mario 64 (USA)', 'N64', 18),
            ('NES', 'Super Mario Bros', 'NES', 40),
            ('GAMEBOY', 'Super Mario Land (World)', 'GAMEBOY', 40)):
        if system == 'NEOGEO' and not os.path.exists('/media/fat/games/NEOGEO/sfix.sfix'):
            print('SKIP NEOGEO: its BIOS files are not in games/NEOGEO, where the core looks for them', flush=True)
            continue
        begin = time.time()
        listing = subprocess.run([SERVICE, 'games', '/media/fat', system], stdout=subprocess.PIPE, universal_newlines=True)
        took = time.time() - begin
        titles = [line.split('\t')[0] for line in listing.stdout.splitlines()]
        title = next((t for t in titles if t.startswith(title)), None)
        if not title:
            print('SKIP %s: its test game is not on this MiSTer' % system, flush=True)
            continue
        run = subprocess.run([SERVICE, 'games', '/media/fat', system, title],
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, universal_newlines=True)
        print('     %s: %d games in %.1f s, %s' % (system, len(titles), took, run.stdout.strip()), flush=True)
        if run.returncode:
            failures.append(system)
            continue
        cmd('load_core ' + run.stdout.strip(), 6)
        # As soon as something moves; `wait` is only the limit.
        moves = light = 0
        while time.time() - begin < took + 6 + wait and not (moves > 0.2 and light > 2 and core().startswith(name)):
            seen = film(1.5)
            moves = max(distance(seen[:1], [f]) for f in seen[1:])
            light = max(sum(f) / max(len(f), 1) for f in seen)
        check(title, '%s %s, moves %.1f, light %.1f' % (moves > 0.2 and light > 2, core(), moves, light), 'True', name)


def loading():
    """Starts a game from Home, and looks at what is on screen until it runs."""
    recents = '/media/fat/mistry/recents'
    kept = open(recents, 'rb').read() if os.path.exists(recents) else None
    cmd('load_core /media/fat/menu.rbf', 9)
    kb = Keyboard()
    try:
        for _ in range(30):
            if 'tab=Mega Drive' in dump('scratch'):
                break
            kb.tap(NEXT, wait=0.3)
        title = dump('scratch').split(' game=')[1].split(' screen=')[0]
        begin = time.time()
        kb.tap(ENTER, wait=0)
        seen, last = set(), ''
        while time.time() - begin < 15 and not (seen and 'main=none' in last):
            last = glance('mistry_state', '/tmp/mistry_state') or last
            if 'main=loading' in last and ' fb=1' in last:
                view = glance('mistry_dump %s/loading.png' % OUT, OUT + '/loading.txt')
                if 'view=Loading' in view and 'of=' + title in view and ' at=' in view:
                    seen.add(view.split(' at=')[1].split(' of=')[0])
        check('the game is shown while its core waits', '%s in %.1f s' % (sorted(seen), time.time() - begin), 'Waiting(')
        check('and something moves', str(len(seen) > 2), 'True')
        check('it goes away when the game was read', last, 'main=none', 'fb=0')
        film_of_it = film(3)
        moves = max(distance(film_of_it[:1], [f]) for f in film_of_it[1:])
        check('the game runs', '%s %s, moves %.1f' % (moves > 0.2, core(), moves), 'True', 'MegaDrive')
        # Nothing was chosen in Mistry this time, so it stays out of the way.
        run = subprocess.run([SERVICE, 'games', '/media/fat', 'MegaDrive', title], stdout=subprocess.PIPE, universal_newlines=True)
        time.sleep(1)
        cmd('load_core ' + run.stdout.strip(), 2.2)
        check('a game that was started in another way has the classic box', state(), 'main=none', 'fb=0')
        time.sleep(5)
        kb.tap(F12, wait=1.5)
        check('pause opens over it', state(), 'main=pause')
        kb.tap(F12, wait=0.5)
    finally:
        kb.close()
        if kept is not None:
            open(recents, 'wb').write(kept)


def patches():
    """Plays a game with a patch made here, the way Home does. The game checks its own sum when it starts."""
    title, name = 'Sonic The Hedgehog (USA, Europe)', 'device test'
    path = game('MegaDrive', title + '.md')
    where = '/media/fat/games/MegaDrive/' + path
    if '.zip/' in path:
        with zipfile.ZipFile(where.split('.zip/')[0] + '.zip') as made:
            rom = made.read(path.split('.zip/')[1])
    else:
        rom = open(where, 'rb').read()
    folder = '/media/fat/mistry/patches/MegaDrive/%08X' % zlib.crc32(rom)
    file = '%s/%s.ips' % (folder, name)
    made = '/tmp/mistry-patched/%s + %s.md' % (title, name)
    saves = {f for kind in ('saves', 'savestates') for f in glob.glob('/media/fat/%s/MegaDrive/*' % kind)}
    before = os.path.getmtime(where.split('.zip/')[0] + '.zip' if '.zip/' in path else where)
    there = [f for f in ('/media/fat/mistry/patches', '/media/fat/mistry/patches/MegaDrive', folder) if not os.path.exists(f)]
    os.makedirs(folder, exist_ok=True)
    kb = None
    try:
        # The last byte, so that the game is another one for its sum, and nothing else changes.
        with open(file, 'wb') as f:
            f.write(b'PATCH' + (len(rom) - 1).to_bytes(3, 'big') + b'\0\1' + bytes([rom[-1] ^ 1]) + b'EOF')
        begin = time.time()
        run = subprocess.run([SERVICE, 'games', '/media/fat', 'MegaDrive', '%s + %s' % (title, name)],
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, universal_newlines=True)
        check('it is made in memory', '%s in %.1f s' % (os.path.exists(made), time.time() - begin), 'True')
        with open(made, 'rb') as f:
            patched = f.read()
        changed = [i for i in range(len(rom)) if patched[i] != rom[i]]
        check('only the byte and the sum change', '%d bytes, %s' % (len(patched), [i for i in changed if i not in (0x18E, 0x18F)]),
              '%d bytes, [%d]' % (len(rom), len(rom) - 1))
        cmd('load_core ' + run.stdout.strip(), 12)
        seen = film(3)
        moves = max(distance(seen[:1], [f]) for f in seen[1:])
        check('it runs', '%s %s, moves %.1f' % (moves > 0.2, core(), moves), 'True', 'MegaDrive')
        kb = Keyboard()
        kb.tap(F12, wait=1.5)
        check('pause opens over it', dump('patched'), 'view=Pause')
        select_item(kb, 'Change game')
        kb.tap(ENTER, wait=1.5)
        check('the library knows which game it is', dump('patched-library'), 'tab=Mega Drive', 'game=Sonic The Hedgehog')
        kb.tap(BACKSPACE, wait=0.5)
        check('Y shows the versions', dump('patched-versions'), 'version=')
        kb.tap(ESC, F12)
        now = os.path.getmtime(where.split('.zip/')[0] + '.zip' if '.zip/' in path else where)
        check('the game on the card is the same', str(now == before), 'True')
        new = {f for kind in ('saves', 'savestates') for f in glob.glob('/media/fat/%s/MegaDrive/*' % kind)} - saves
        check('no save of another name', str([f for f in new if ' + ' + name not in f]), '[]')
        for f in new:
            os.remove(f)
    finally:
        if kb:
            kb.close()
        os.remove(file)
        for f in reversed(there):
            os.rmdir(f)


def home():
    kept = open(FAVOURITES).read() if os.path.exists(FAVOURITES) else None
    cmd('load_core /media/fat/menu.rbf', 9)
    check('the menu runs on the Mistry build', core() + ' ' + main_exe(), 'MENU', 'mistry')
    check_state('home opens by itself', 'main=home', 'opening=0', 'fpga_fb=1')
    cmd('mistry_monitor', 1)
    check_state('home comes back when a monitor is detected', 'main=home', 'fpga_fb=1')
    check('home shows the games', dump('home'), 'view=Library')
    kb = Keyboard()
    try:
        kb.tap(UP, UP, UP, RIGHT, wait=1)
        state()
        kb.tap(DOWN, RIGHT)
        check('home moves', state(), 'main=home')
        dump('home2')
        kb.tap(TAB, wait=0.5)
        # The player may have had this one already, and then it stops being one.
        now = open(FAVOURITES).read() if os.path.exists(FAVOURITES) else ''
        lines, had = set(now.splitlines()), set((kept or '').splitlines())
        check('X changes one favourite', '%d %s' % (len(lines ^ had), sorted(lines ^ had)), '1 [', '\\t')
        kb.tap(PREVIOUS, wait=1.5)
        before = dump('home3')
        kb.tap(PREVIOUS, NEXT, wait=0.6)
        check('L and R change system', dump('scratch'), before.split('tab=')[1].split(' focus')[0])
        for _ in range(12):
            if 'tab=Search' in dump('scratch'):
                break
            kb.tap(PREVIOUS, wait=0.4)
        kb.tap(ENTER, DOWN, DOWN, ENTER, UP, UP, ENTER, wait=4)
        check('search finds games', dump('search'), 'tab=Search focus=Letters query=ama')
        state()
        kb.tap(DOWN, UP, DOWN)
        check('letters move', state(), 'main=home')
        kb.tap(F12, wait=0.6)
        check('menu key gives the classic menu, on every output', state(), 'main=none', 'keys=1', 'outputs=2')
        kb.tap(F12, F12, wait=1.5)
        check('after its settings, home again', state(), 'main=home', 'fpga_fb=1')
        kb.tap(F12, wait=0.6)
        check('and out again', state(), 'main=none', 'keys=1', 'outputs=2')
    finally:
        kb.close()
        favourites_back(kept)


def favourites_back(kept):
    if kept is not None:
        open(FAVOURITES, 'w').write(kept)
    elif os.path.exists(FAVOURITES):
        os.remove(FAVOURITES)
    subprocess.run([SERVICE, 'shortcuts'], check=True)


LISTS = '/media/fat/mistry/lists'


def no_lists():
    if os.path.exists(LISTS) or os.path.exists('/media/fat/_Lists'):
        sys.exit('there are lists already, and this test needs its own')


def lists_back():
    if os.path.exists(LISTS + '/Q'):
        os.remove(LISTS + '/Q')
        os.rmdir(LISTS)
    subprocess.run([SERVICE, 'shortcuts'], check=True)


def lists():
    """Makes a list called Q, by holding X."""
    no_lists()
    kept = open(FAVOURITES).read() if os.path.exists(FAVOURITES) else None
    cmd('load_core /media/fat/menu.rbf', 9)
    check_state('home opens by itself', 'main=home', 'opening=0')
    kb = Keyboard()
    try:
        kb.hold(TAB, 0.9)
        check('holding X opens the lists', dump('lists'), ' list=1 ')
        check('and makes no favourite', str(kept == (open(FAVOURITES).read() if os.path.exists(FAVOURITES) else None)), 'True')
        kb.tap(DOWN, ENTER, DOWN, DOWN, RIGHT, RIGHT, RIGHT, RIGHT, ENTER, wait=0.5)
        check('a name is written', dump('new-list'), ' new-list=Q ')
        kb.tap(DOWN, DOWN, DOWN, DOWN, RIGHT, ENTER, wait=1)
        check('the list is there', '%s %s' % (dump('lists'), open(LISTS + '/Q').read()), ' list=2 ', '\t')
        check('in the classic menu too', str([f for _, _, files in os.walk('/media/fat/_Lists/_Q') for f in files]), '.m')
        kb.tap(ENTER, wait=1)
        check('without games there is none', '%s %s' % (os.path.exists(LISTS), os.path.exists('/media/fat/_Lists')), 'False False')
        kb.tap(ESC, wait=0.5)
        kb.tap(TAB, wait=0.5)
        now = open(FAVOURITES).read() if os.path.exists(FAVOURITES) else None
        check('a short X still makes a favourite', str(now != kept), 'True')
        check('and opens nothing', str(' list=' in dump('lists')), 'False')
    finally:
        kb.close()
        lists_back()
        favourites_back(kept)


def favourites():
    from_classic(('the arcade one', '_Favourites', [1, 1], '1942'), ('the SNES one', '_Favourites', [2, 1], 'SNES'))


def list_classic():
    from_classic(('the one in a list', '_Lists', [1, 1, 1], '1942'))


def from_classic(*games):
    """Starts favourites and games of a list from the classic menu, going to them with the keyboard."""
    kept = open(FAVOURITES).read() if os.path.exists(FAVOURITES) else None
    folder = '/media/fat/_Favourites'
    if kept or os.path.exists(folder):
        sys.exit('there are favourites already, and this test needs its own')
    no_lists()
    listing = subprocess.run([SERVICE, 'games', '/media/fat', '_Arcade'], stdout=subprocess.PIPE, universal_newlines=True)
    arcade = next(line for line in listing.stdout.splitlines() if line.startswith('1942 (Revision B)'))
    try:
        with open(FAVOURITES, 'w') as f:
            f.write('_Arcade\t%s\nSNES\tF-Zero (USA)\t%s\n' % (arcade, game('SNES', 'F-Zero (USA).sfc')))
        os.mkdir(LISTS)
        with open(LISTS + '/Q', 'w') as f:
            f.write('_Arcade\t%s\n' % arcade)
        subprocess.run([SERVICE, 'shortcuts'], check=True)
        check('the shortcuts are there', '%s %s' % (os.listdir(folder + '/_Arcade'), os.listdir(folder + '/_SNES')), '1942.mra', 'F-Zero.mgl')
        # Folders go first and by name; inside, the way back is the first one.
        at = sorted(d for d in os.listdir('/media/fat') if d.startswith('_') and os.path.isdir('/media/fat/' + d))
        for name, top, below, core_name in games:
            cmd('load_core /media/fat/menu.rbf', 9)
            kb = Keyboard()
            try:
                kb.tap(F12, wait=1.5)
                check_state('the classic menu is open', 'main=none')
                kb.tap(*[DOWN] * at.index(top), wait=0.3)
                for steps in below:
                    kb.tap(ENTER, wait=1)
                    kb.tap(*[DOWN] * steps, wait=0.3)
                kb.tap(ENTER, wait=14)
            finally:
                kb.close()
            seen = film(1.5)
            check(name + ' starts from the classic menu', '%s, light %s' % (core(), max(sum(f) / max(len(f), 1) for f in seen) > 2), core_name, 'light True')
    finally:
        cmd('load_core /media/fat/menu.rbf', 9)
        lists_back()
        favourites_back(kept)
        check('nothing is left', '%s %s' % (os.path.exists(folder), os.path.exists('/media/fat/_Lists')), 'False False')


if __name__ == '__main__':
    if core() != 'MENU':
        sys.exit('not in the menu core, somebody may be playing: ' + core())
    os.makedirs(OUT, exist_ok=True)
    try:
        {'pause': pause, 'size': size, 'home': home, 'state-snes': state_snes, 'state-n64': state_n64, 'systems': systems, 'web': web, 'rows': rows, 'lists': lists, 'list-classic': list_classic, 'favourites': favourites, 'patches': patches, 'loading': loading}[sys.argv[1]]()
    except (Exception, SystemExit) as error:  # keep going: the MiSTer must end in the menu
        check('no exception', repr(error), 'none')
    print('FAILED: %s' % failures if failures else 'ALL OK')
    sys.exit(1 if failures else 0)
