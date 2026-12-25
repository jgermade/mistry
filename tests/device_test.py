"""Drives Mistry on a real MiSTer with a virtual keyboard. Start it with scripts/device-test.sh.

python3 device_test.py pause|size|home    Screens go to /tmp/mistry-test/. Always returns to the menu core.
"""
import fcntl, os, re, signal, struct, subprocess, sys, time

UP, LEFT, RIGHT, DOWN, ENTER, ESC, F12 = 103, 105, 106, 108, 28, 1, 88
SERVICE = '/media/fat/mistry/mistry'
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
    for _ in range(20):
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
    cmd('mistry_dump %s/%s.png' % (OUT, name), 0.2)
    return read('%s/%s.txt' % (OUT, name))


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
        for code in (UP, DOWN, LEFT, RIGHT, ENTER, ESC, F12):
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


def start_snes():
    with open('/tmp/mistry_test.mgl', 'w') as f:
        f.write('<mistergamedescription>\n<rbf>_Console/SNES</rbf>\n'
                '<file delay="2" type="f" index="0" path="F-Zero (USA).sfc"/>\n</mistergamedescription>\n')
    cmd('load_core /tmp/mistry_test.mgl', 12)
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
            select_item(kb, 'STYLE')
            kb.tap(ENTER)
        check_state('OSD style', 'osd=1', 'fpga_fb=0', 'keys=1')
        check('OSD picture', dump('osd'), 'style=osd')
        select_item(kb, 'STYLE')
        kb.tap(ENTER, wait=0.5)
        check_state('full style', 'osd=0', 'fpga_fb=1', 'keys=1')
        dump('full')
        state()
        kb.tap(UP, DOWN, UP, DOWN)
        check('cursor moves', state(), 'main=pause')
        select_item(kb, 'CHANGE GAME')
        kb.tap(ENTER, wait=1.2)
        check('library opens on this game', dump('library'), 'view=Library', 'tab=SNES game=F-Zero')
        state()
        kb.tap(RIGHT, LEFT, RIGHT, LEFT)
        check_state('library cursor moves', 'fpga_fb=1')
        kb.hold(RIGHT, 1.0)
        check('holding an arrow repeats', dump('scratch'), 'game=Super Mario World')
        kb.tap(UP, UP, RIGHT, wait=0.6)
        check('tabs change system', dump('n64'), 'tab=N64')
        kb.tap(LEFT, ESC, F12)
        check_state('menu key closes', 'main=none', 'fpga_fb=0', 'keys=0')

        kb.tap(F12, wait=0.6)
        check('opens again', state(), 'main=pause', 'opening=0')
        os.kill(service(), signal.SIGKILL)
        time.sleep(0.6)
        check_state('a dead service leaves the classic menu', 'main=none', 'fpga_fb=0', 'keys=1')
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
        select_item(kb, 'CHANGE GAME')
        kb.tap(ENTER, wait=0.8)
        kb.hold(RIGHT, 1.2)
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
            select_item(kb, 'STYLE')
            kb.tap(ENTER, wait=0.5)
        check_state('full style', 'main=pause', 'fpga_fb=1', 'size=1280x720')
        cmd('video_mode 1280,48,112,248,1024,1,3,38,108000', 2)
        check_state('redrawn at 1280x1024', 'main=pause', 'fpga_fb=1', 'size=1280x1024')
        dump('pause54')
        select_item(kb, 'CHANGE GAME')
        kb.tap(ENTER, wait=1.2)
        check('library at 1280x1024', dump('library54'), 'view=Library')
        state()
        kb.tap(RIGHT, LEFT, RIGHT)
        check_state('cursor moves', 'fpga_fb=1')
        kb.tap(F12)
        check_state('closes', 'main=none', 'fpga_fb=0', 'keys=0')
    finally:
        kb.close()


def home():
    cmd('load_core /media/fat/menu.rbf', 9)
    check('the menu runs on the Mistry build', core() + ' ' + main_exe(), 'MENU', 'mistry')
    check_state('home opens by itself', 'main=home', 'opening=0', 'fpga_fb=1')
    check('home shows the games', dump('home'), 'view=Library')
    kb = Keyboard()
    try:
        kb.tap(UP, UP, UP, RIGHT, wait=1)
        state()
        kb.tap(DOWN, RIGHT)
        check('home moves', state(), 'main=home')
        dump('home2')
        kb.tap(F12, wait=0.6)
        check('menu key gives the classic menu', state(), 'main=none', 'keys=1')
    finally:
        kb.close()


if __name__ == '__main__':
    if core() != 'MENU':
        sys.exit('not in the menu core, somebody may be playing: ' + core())
    os.makedirs(OUT, exist_ok=True)
    try:
        {'pause': pause, 'size': size, 'home': home}[sys.argv[1]]()
    except Exception as error:  # keep going: the MiSTer must end in the menu
        check('no exception', repr(error), 'none')
    print('FAILED: %s' % failures if failures else 'ALL OK')
    sys.exit(1 if failures else 0)
