"""Prints the licences of everything that is in a release. Needs the builds: it reads their dependencies."""
import glob, json, os, subprocess

TARGET = 'armv7-unknown-linux-gnueabihf'
NODE = '.build/rom-manager/node_modules/'
main = open('main/UPSTREAM_COMMIT').read().strip()
rom_manager = open('web/ROM_MANAGER_COMMIT').read().strip()


def cargo(*args):
    return subprocess.run(['cargo', *args], cwd='service', check=True, stdout=subprocess.PIPE, text=True).stdout


def text(folder):
    """The MIT text when there is a choice."""
    files = sorted(glob.glob(folder + '/LICENSE*'), key=lambda f: ('MIT' not in f, f))
    return open(files[0]).read().strip() if files else None


def show(name, body):
    print('\n%s\n%s\n\n%s' % ('=' * 78, name, body))


print('''Mistry is free software under the GNU General Public License, version 3 or later: see LICENSE.txt.
Source code: https://github.com/jgermade/mistry

MiSTer_mistry is Main_MiSTer (GPL-3.0) with the changes in main/ of that repository.
    https://github.com/MiSTer-devel/Main_MiSTer/tree/%s
web/ is ROM Manager (MIT) with web/rom-manager.patch of that repository.
    https://github.com/wasm-gaming/rom-manager/tree/%s
web/datasets/ is made from libretro-database, under CC BY-SA 4.0, and stays under that licence.
    https://github.com/libretro/libretro-database  https://creativecommons.org/licenses/by-sa/4.0/

The lettering of the systems is from Wikimedia Commons, where it is in the public domain or under CC0: it is too simple
for copyright. The one of the Mega Drive was drawn for Mistry. The names and logos are trademarks of their owners, who have nothing to do with Mistry, and are only
used to say which system is which. tools/logos/README.md of that repository has where each one comes from.

These parts have their own licences:''' % (main, rom_manager))

used = {tuple(line.split()[:2]) for line in cargo('tree', '-e', 'normal', '--target', TARGET, '--prefix', 'none').splitlines() if line}
for package in json.loads(cargo('metadata', '--format-version', '1', '--filter-platform', TARGET))['packages']:
    if package['source'] and (package['name'], 'v' + package['version']) in used:
        body = text(os.path.dirname(package['manifest_path']))
        assert body, package['name']
        show('%s %s (mistry)' % (package['name'], package['version']), body)

show('ROM Manager (web)', text(NODE + '..'))
for name in json.load(open(NODE + '../package.json'))['dependencies']:
    package = json.load(open(NODE + name + '/package.json'))
    show('%s %s (web)' % (name, package['version']), text(NODE + name) or '%s licence, %s' % (package['license'], package.get('homepage') or 'https://www.npmjs.com/package/' + name))

show('Inter (font in mistry)', open('tools/fontgen/Inter-LICENSE.txt').read().strip())
