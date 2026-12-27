"""Installs, turns on, updates, turns off and uninstalls Mistry with the MiSTer's own update script.

Start it with scripts/install-test.sh, which serves the release. It leaves Mistry uninstalled.
Then it installs it once more to uninstall it with all its data, with the folder of the player put aside.
"""
import hashlib, json, os, shutil, subprocess, sys, time

from device_test import cmd, core, dump, failures, game, main_exe, processes, SERVICE

FAT = '/media/fat/'
INI, DROP_IN, STORE = FAT + 'MiSTer.ini', FAT + 'downloader_mistry.ini', FAT + 'Scripts/.config/downloader/downloader.json'
SCRIPT, MAIN = FAT + 'Scripts/mistry.sh', FAT + 'mistry/MiSTer_mistry'
# Next to the folder, so that a single rename takes it there and back. install-test.sh knows the name.
HOME, ASIDE = FAT + 'mistry', FAT + 'mistry-of-the-player'
ENV = dict(os.environ, ALLOW_REBOOT='0', UPDATE_LINUX='false', ROTATE_LOGS='false', LOGFILE='/tmp/mistry-downloader.log')


def check(name, ok, detail=''):
    print('%-4s %s | %s' % ('ok' if ok else 'FAIL', name, detail), flush=True)
    if not ok:
        failures.append(name)


def run(*command):
    started = time.time()
    done = subprocess.run(command, env=ENV, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)
    return done.returncode, done.stdout.strip(), '%.1f s' % (time.time() - started)


def md5(path):
    return hashlib.md5(open(path, 'rb').read()).hexdigest()


def others():
    """What the updater knows, without Mistry."""
    store = json.load(open(STORE))
    return {k: v for k, v in store['dbs'].items() if k != 'mistry'}, 'mistry' in store['dbs']


def kept():
    """Everything of the player's: names and sizes."""
    found = {}
    for top in ('games', 'saves', 'savestates', 'config', 'mistry/library', 'mistry/covers'):
        for folder, _, names in os.walk(FAT + top):
            for name in names:
                path = os.path.join(folder, name)
                found[path] = os.path.getsize(path)
    return found


def shortcuts():
    return sorted(os.path.join(folder, name) for top in ('_Favourites', '_Lists')
                  for folder, folders, names in os.walk(FAT + top) for name in folders + names)


def with_everything():
    """Uninstalls with --all an installation that has some of each kind of data."""
    with open(DROP_IN, 'w') as f:
        f.write('[mistry]\ndb_url = %s/db.json.zip\n' % sys.argv[1])
    code, _, took = run(FAT + 'Scripts/update.sh', '--run-only', 'mistry')
    check('it installs again, with nothing of before', code == 0 and os.path.exists(SERVICE), took)
    run(SCRIPT, 'on')
    check('it runs', runs(MAIN), main_exe())
    before = shortcuts()
    line = 'SNES\tF-Zero test\t%s\n' % game('SNES', 'F-Zero (USA).sfc')
    os.makedirs(HOME + '/lists', exist_ok=True)
    for name in ('favourites', 'lists/Test list'):
        with open(HOME + '/' + name, 'w') as f:
            f.write(line)
    run(SERVICE, 'shortcuts')
    made = [path for path in shortcuts() if path not in before and path.endswith('.mgl')]
    check('a favourite and a list are in the classic menu', len(made) == 2, made)
    run(SCRIPT, 'off')
    check('off', runs(stock), main_exe())
    # The rest of what it may keep. With it off, as it would try to use the address and the key.
    for name in ('library/.meta/SNES/a.png', 'patches/SNES/0/a.ips', 'covers/a', 'zips/a', 'index/a', 'states/a', 'recents', 'pause_style', 'theme',
                 'web_enabled', 'web_pin', 'web_domain', 'web_key', 'web_key.pub'):
        os.makedirs(os.path.dirname(HOME + '/' + name), exist_ok=True)
        open(HOME + '/' + name, 'a').close()
    code, text, took = run(SCRIPT, 'uninstall', '--all')
    check('it uninstalls with all its data', code == 0 and 'uninstalled' in text, took)
    left = [os.path.join(folder, name) for folder, _, names in os.walk(HOME) for name in names]
    check('nothing is left', not os.path.exists(HOME) and not os.path.exists(SCRIPT), left)
    check('nor in the classic menu', shortcuts() == before, [path for path in shortcuts() if path not in before])
    check('nothing of it runs', not list(processes(SERVICE)))
    check('the stock program runs', runs(stock), main_exe())
    check('MiSTer.ini and downloader.ini are as they were', (md5(INI), md5(FAT + 'downloader.ini')) == (ini, downloader_ini))
    check('the updater forgot it, and only it', others() == (known, False))


def until(what, seconds=12):
    end = time.time() + seconds
    while time.time() < end:
        if what():
            return True
        time.sleep(0.3)
    return False


def runs(exe):
    return until(lambda: main_exe() == exe and core() == 'MENU') and not time.sleep(1.5)


ini, downloader_ini, stock = md5(INI), md5(FAT + 'downloader.ini'), FAT + 'MiSTer'
player, (known, _), boot = kept(), others(), open('/proc/stat').read().split('btime ')[1].split()[0]

with open(DROP_IN, 'w') as f:
    f.write('[mistry]\ndb_url = %s/db.json.zip\n' % sys.argv[1])
code, text, took = run(FAT + 'Scripts/update.sh', '--run-only', 'mistry')
problems = [line for line in text.splitlines() if 'ERROR' in line]
check('the updater installs it', code == 0 and not problems and others()[1] and os.path.exists(SCRIPT), took)
if failures:
    sys.exit(text)
check('the programs can run', all(os.access(p, os.X_OK) for p in (SCRIPT, MAIN, SERVICE)))
check('it is off after installing', run(SCRIPT, 'status')[1] == 'off' and md5(INI) == ini)

print(run(SCRIPT, 'on')[1])
check('on: Mistry runs', runs(MAIN), main_exe())
check('on: Home opens', until(lambda: 'view=Library' in dump('home')), dump('home')[:60])

shutil.copy(MAIN, MAIN + '.new')
os.replace(MAIN + '.new', MAIN)
check('an update replaces the running program', main_exe().endswith('(deleted)'), main_exe())
cmd('load_core /media/fat/menu.rbf')
check('and the next start uses the new one', runs(MAIN), main_exe())

print(run(SCRIPT, 'off')[1])
check('off: the stock program runs', runs(stock), main_exe())
check('off: MiSTer.ini is as it was', md5(INI) == ini)
check('off: the service stopped', not list(processes(SERVICE)))

run(SCRIPT, 'on')
check('on again', runs(MAIN), main_exe())
code, text, took = run(SCRIPT, 'uninstall')
check('it uninstalls', code == 0 and 'uninstalled' in text, took)
if code:
    print(text)
check('the stock program runs', runs(stock), main_exe())
check('its files are gone', not any(os.path.exists(p) for p in (SCRIPT, MAIN, SERVICE, DROP_IN, FAT + 'mistry/web')))
check('nothing of it runs', not list(processes(SERVICE)))
check('MiSTer.ini is as it was', md5(INI) == ini)
check('downloader.ini is as it was', md5(FAT + 'downloader.ini') == downloader_ini)
check('the updater forgot it, and only it', others() == (known, False))
now = kept()
check('games, saves and covers are the same', now == player, '%d files' % len(now))
if not failures:
    if os.path.exists(HOME):
        os.rename(HOME, ASIDE)
    try:
        with_everything()
    finally:
        if os.path.exists(ASIDE):
            shutil.rmtree(HOME, ignore_errors=True)
            os.rename(ASIDE, HOME)
    now = kept()
    check('games, saves and covers are still the same', now == player, '%d files' % len(now))
check('it did not restart the MiSTer', abs(int(open('/proc/stat').read().split('btime ')[1].split()[0]) - int(boot)) < 5)
print('ALL OK' if not failures else 'FAILED: %s' % failures)
sys.exit(bool(failures))
