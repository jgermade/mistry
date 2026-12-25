"""Drives the pause overlay on a real MiSTer. Runs on the device, as root, from the menu.

Usage: python3 pause_device_test.py  (needs [SNES] main=mistry/MiSTer_mistry in MiSTer.ini)
Screens are written to /tmp/mistry_*.ppm. Always returns to the menu core.
"""
import fcntl, os, struct, sys, time

UP, DOWN, ENTER, ESC, F12, RIGHT = 103, 108, 28, 1, 88, 106
failures = []


def cmd(line, wait=0.4):
    fd = os.open('/dev/MiSTer_cmd', os.O_WRONLY | os.O_NONBLOCK)
    os.write(fd, line.encode() + b'\n')
    os.close(fd)
    time.sleep(wait)


def core():
    return open('/tmp/CORENAME').read().strip()


def main_exe():
    for pid in filter(str.isdigit, os.listdir('/proc')):
        try:
            exe = os.readlink('/proc/%s/exe' % pid)
        except OSError:
            continue
        if exe.startswith('/media/fat/') and 'MiSTer' in exe:
            return exe
    return ''


def state():
    if os.path.exists('/tmp/mistry_state'):
        os.remove('/tmp/mistry_state')
    cmd('mistry_state')
    try:
        return open('/tmp/mistry_state').read().strip()
    except OSError:
        return 'NO STATE'


def check(name, ok, detail=''):
    print('%-4s %s  %s' % ('ok' if ok else 'FAIL', name, detail), flush=True)
    if not ok:
        failures.append(name)


class Keyboard:
    def __init__(self):
        self.fd = os.open('/dev/uinput', os.O_WRONLY | os.O_NONBLOCK)
        fcntl.ioctl(self.fd, 0x40045564, 1)
        for code in (UP, DOWN, ENTER, ESC, F12, RIGHT, 105, 59, 56):
            fcntl.ioctl(self.fd, 0x40045565, code)
        os.write(self.fd, struct.pack('80sHHHHI', b'Mistry test keyboard', 3, 0x1234, 0x5678, 1, 0) + b'\0' * 1024)
        fcntl.ioctl(self.fd, 0x5501)
        time.sleep(4)

    def tap(self, code, wait=0.5):
        for value in (1, 0):
            os.write(self.fd, struct.pack('llHHi', 0, 0, 1, code, value) + struct.pack('llHHi', 0, 0, 0, 0, 0))
            time.sleep(0.12)
        time.sleep(wait)

    def close(self):
        fcntl.ioctl(self.fd, 0x5502)
        os.close(self.fd)


def dump(name):
    cmd('mistry_dump /tmp/mistry_%s.ppm' % name, 1.2)


def run():
    with open('/tmp/mistry_probe.mgl', 'w') as f:
        f.write('<mistergamedescription>\n<rbf>_Console/SNES</rbf>\n'
                '<file delay="2" type="f" index="0" path="F-Zero (USA).sfc"/>\n</mistergamedescription>\n')
    cmd('load_core /tmp/mistry_probe.mgl', 14)
    check('SNES runs on the Mistry binary', core() == 'SNES' and 'mistry' in main_exe(), core() + ' ' + main_exe())
    if 'mistry' not in main_exe():
        return
    kb = Keyboard()
    try:
        s = state(); check('starts closed', 'view=0' in s, s)
        kb.tap(F12, 1); s = state()
        check('menu key opens OSD pause', 'view=1 style=0' in s and 'fpga_fb=0' in s and 'osd_keys=1' in s, s)
        dump('osd')
        kb.tap(UP); kb.tap(UP); kb.tap(UP)
        s = state(); check('wraps to style item', 'item=STYLE' in s, s)
        kb.tap(ENTER, 1); s = state()
        check('switches to FULL', 'style=1' in s and ' fb=1 fpga_fb=1' in s, s)
        dump('full')
        kb.tap(UP); s = state(); check('selects change game', 'item=CHANGE GAME' in s, s)
        kb.tap(ENTER, 3); s = state(); check('opens browser', 'view=2' in s and 'game=F-Zero' in s, s)
        kb.tap(RIGHT); s = state(); dump('games')
        check('moves in browser', 'game=Goof Troop' in s, s)
        kb.tap(ESC); s = state(); check('back to pause', 'view=1' in s, s)
        kb.tap(DOWN); kb.tap(ENTER, 1); s = state(); check('back to OSD', 'style=0' in s and 'fpga_fb=0' in s, s)
        kb.tap(F12); s = state(); check('menu key closes', 'view=0' in s and 'osd_keys=0' in s, s)
        dump('closed')
        kb.tap(F12, 1)
        while 'item=CHANGE' not in state():
            kb.tap(DOWN, 0.2)
        kb.tap(ENTER, 2)
        for _ in range(12):
            if 'game=Super Mario World' in state():
                break
            kb.tap(RIGHT, 0.2)
        kb.tap(ENTER, 14); s = state()
        check('launches another game', core() == 'SNES' and 'view=0' in s, s)
        dump('launched')
    finally:
        kb.close()


if core() != 'MENU':
    sys.exit('not in the menu core, somebody may be playing: ' + core())
if os.path.exists('/tmp/mistry.log'):
    os.remove('/tmp/mistry.log')
try:
    run()
finally:
    cmd('load_core /media/fat/menu.rbf', 8)
    check('returns to menu on the original binary', core() == 'MENU' and main_exe() == '/media/fat/MiSTer', core() + ' ' + main_exe())
    if os.path.exists('/tmp/mistry.log'):
        print(open('/tmp/mistry.log').read())
sys.exit(1 if failures else 0)
