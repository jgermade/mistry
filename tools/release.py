"""Makes the files of a release and the database that the MiSTer update script reads.

python3 tools/release.py BASE_URL OUT     The files are downloaded from BASE_URL/NAME.
"""
import hashlib, json, os, shutil, sys, time, zipfile

base, out = sys.argv[1].rstrip('/'), sys.argv[2]
WEB = '.build/web'
FILES = {
    'mistry/MiSTer_mistry': '.build/MiSTer_mistry',
    'mistry/mistry': 'service/target/armv7-unknown-linux-gnueabihf/release/mistry',
    'mistry/LICENSE.txt': 'LICENSE',
    'mistry/licenses.txt': '.build/licenses.txt',
    'Scripts/mistry.sh': 'install/mistry.sh',
}
EPOCH = (2026, 1, 1, 0, 0, 0)  # the same files always give the same zip


def describe(path):
    with open(path, 'rb') as f:
        data = f.read()
    return {'hash': hashlib.md5(data).hexdigest(), 'size': len(data)}


def add(archive, path, name):
    with open(path, 'rb') as f:
        archive.writestr(zipfile.ZipInfo(name, EPOCH), f.read(), zipfile.ZIP_DEFLATED, 9)


shutil.rmtree(out, ignore_errors=True)
os.makedirs(out)

files = {}
for path, source in FILES.items():
    name = os.path.basename(path)
    shutil.copy(source, os.path.join(out, name))
    files[path] = dict(describe(source), url='%s/%s' % (base, name))
# The program that is running keeps the old one until the MiSTer restarts.
for path in ('mistry/MiSTer_mistry', 'mistry/mistry'):
    files[path]['reboot'] = True

inside, folders = {}, {'mistry/web': {'arc_id': 'mistry_web'}}
with zipfile.ZipFile(os.path.join(out, 'web.zip'), 'w') as archive:
    for folder, names, found in os.walk(WEB):
        names.sort()
        for name in sorted(found):
            path = os.path.join(folder, name)
            at = os.path.relpath(path, WEB)
            add(archive, path, at)
            inside['mistry/web/' + at] = dict(describe(path), arc_id='mistry_web', arc_at=at)
        for name in names:
            folders['mistry/web/' + os.path.relpath(os.path.join(folder, name), WEB)] = {'arc_id': 'mistry_web'}

db = {
    'v': 1,
    'db_id': 'mistry',
    'timestamp': int(time.time()),
    'files': files,
    'folders': {'mistry': {}, 'Scripts': {}},
    'archives': {'mistry_web': {
        'format': 'zip',
        'extract': 'all',
        'description': 'Installing the Mistry web page',
        'target_folder': 'mistry/web/',
        'archive_file': dict(describe(os.path.join(out, 'web.zip')), url=base + '/web.zip'),
        'summary_inline': {'files': inside, 'folders': folders},
    }},
}
with zipfile.ZipFile(os.path.join(out, 'db.json.zip'), 'w') as archive:
    archive.writestr(zipfile.ZipInfo('db.json', EPOCH), json.dumps(db), zipfile.ZIP_DEFLATED, 9)
