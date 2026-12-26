#!/bin/bash
# Builds a release and tries the whole life of an installation on a MiSTer, with its own update script.
# The MiSTer downloads it from this computer: the updater refuses private addresses, so it goes through
# a proxy that only knows http://mistry.test. At the end Mistry is NOT installed; covers and settings stay.
#
#   scripts/install-test.sh HOST      (MISTRY_SSH overrides the ssh command)
set -euo pipefail
cd "$(dirname "$0")/.."
host=$1 port=8790 ssh=${MISTRY_SSH:-ssh}
scripts/build-release.sh "http://mistry.test" > /dev/null
python3 - "$port" > .build/release-server.log 2>&1 <<'PROXY' &
import http.server, sys, urllib.parse
class Proxy(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args):
        super().__init__(*args, directory='.build/release')
    def translate_path(self, path):
        url = urllib.parse.urlsplit(path)
        return super().translate_path(url.path if url.netloc == 'mistry.test' else '/none')
http.server.ThreadingHTTPServer(('127.0.0.1', int(sys.argv[1])), Proxy).serve_forever()
PROXY
server=$!; trap 'kill $server' EXIT
COPYFILE_DISABLE=1 tar -C tests -cf - install_test.py device_test.py | $ssh -R "$port:127.0.0.1:$port" "root@$host" '
  [ "$(cat /tmp/CORENAME)" = MENU ] || { echo "busy: $(cat /tmp/CORENAME)"; exit 9; }
  fat=/media/fat keep=/media/fat/mistry-install-test aside=/media/fat/mistry-of-the-player
  [ -e $aside ] && { echo "$aside exists: put it back as $fat/mistry"; exit 8; }
  [ -e $keep ] && { echo "$keep exists: an earlier test did not finish"; exit 8; }
  grep -qi "^main=mistry" $fat/MiSTer.ini && { echo "Mistry is already enabled"; exit 8; }
  grep -qis "^\[mistry\]" $fat/downloader*.ini && { echo "Mistry is already installed"; exit 8; }
  mkdir $keep && cp -p $fat/MiSTer.ini $fat/downloader.ini $fat/Scripts/.config/downloader/downloader.json $keep/ || exit 1
  rm -rf /tmp/mistry-new /tmp/mistry-test; mkdir /tmp/mistry-new /tmp/mistry-test; tar -C /tmp/mistry-new --no-same-owner -xf -
  HTTP_PROXY=http://127.0.0.1:'"$port"' timeout 400 python3 -u /tmp/mistry-new/install_test.py http://mistry.test; rc=$?
  if [ $rc = 0 ]; then rm -r $keep; else
    # If it is aside, the other one is of the test.
    [ -e $aside ] && { rm -rf $fat/mistry; mv $aside $fat/mistry; }
    cp -p $keep/MiSTer.ini $keep/downloader.ini $fat/; cp -p $keep/downloader.json $fat/Scripts/.config/downloader/
    rm -f $fat/downloader_mistry.ini; rm -r $keep; echo "load_core $fat/menu.rbf" > /dev/MiSTer_cmd; sleep 8
  fi
  echo "after the test: $(cat /tmp/CORENAME), $(ps | grep -o "/media/fat/[^ ]*MiSTer[^ ]* /media/fat/menu.rbf" | head -1)"; exit $rc'
