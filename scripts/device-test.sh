#!/bin/bash
# Installs the current build on a MiSTer and runs tests/device_test.py there.
# MiSTer.ini is changed only during the test; the device restores it by itself.
#
#   scripts/device-test.sh HOST pause|size|home|state-snes|state-n64|systems|web|rows     (MISTRY_SSH overrides the ssh command)
set -euo pipefail
cd "$(dirname "$0")/.."
host=$1 part=$2 ssh=${MISTRY_SSH:-ssh}
bin=service/target/armv7-unknown-linux-gnueabihf/release/mistry
stage=$(mktemp -d); trap 'rm -rf "$stage"' EXIT
cp .build/MiSTer_mistry "$bin" tests/device_test.py "$stage/"
cat > "$stage/run.sh" <<'RUN'
#!/bin/bash
ini=/media/fat/MiSTer.ini keep=/media/fat/mistry/MiSTer.ini.before-test new=$(dirname "$0")
[ "$(cat /tmp/CORENAME)" = MENU ] || { echo "busy: $(cat /tmp/CORENAME)"; exit 9; }
[ -e "$keep" ] && { echo "$keep exists: an earlier test did not finish"; exit 8; }
grep -q '^main=mistry' "$ini" && { echo "Mistry is already enabled in MiSTer.ini"; exit 8; }
stop_service() { for p in /proc/[0-9]*; do [ "$(readlink $p/exe)" = /media/fat/mistry/mistry ] && kill -9 ${p#/proc/}; done; }
restore() {
  cp -p "$keep" "$ini" && cmp "$keep" "$ini" && rm "$keep"
  echo "load_core /media/fat/menu.rbf" > /dev/MiSTer_cmd; sleep 8; stop_service; rm -f /tmp/mistry-trace
  echo "after the test: $(cat /tmp/CORENAME), $(ps | grep -o '/media/fat/[^ ]*MiSTer[^ ]* /media/fat/menu.rbf' | head -1)"
}
stop_service; sleep 0.3
mkdir -p /media/fat/mistry && cp "$new/mistry" "$new/MiSTer_mistry" /media/fat/mistry/ || { echo "busy: the programs could not be copied"; exit 1; }
cp -p "$ini" "$keep" || exit 1
trap restore EXIT
sections=SNES; case "$1" in home|web|rows) sections="SNES MENU" ;; esac; [ "$1" = state-n64 ] && sections=N64
[ "$1" = systems ] && sections=
for s in $sections; do printf '[%s]\r\nmain=mistry/MiSTer_mistry\r\n' $s >> "$ini"; done
rm -rf /tmp/mistry-test /tmp/mistry-service.log
touch /tmp/mistry-trace
timeout 180 python3 -u "$new/device_test.py" "$1"; echo "rc=$?"
RUN
COPYFILE_DISABLE=1 tar -C "$stage" -cf - . | $ssh "root@$host" "rm -rf /tmp/mistry-new; mkdir /tmp/mistry-new; tar -C /tmp/mistry-new --no-same-owner -xf -
  setsid bash /tmp/mistry-new/run.sh $part > /tmp/mistry-test.log 2>&1 < /dev/null &"
for _ in $(seq 100); do
  sleep 2
  log=$($ssh "root@$host" 'cat /tmp/mistry-test.log' < /dev/null || true)
  case "$log" in *"after the test"*|busy*|*exists:*|*already\ enabled*) break ;; esac
done
echo "$log"
$ssh "root@$host" 'cat /tmp/mistry-service.log' < /dev/null || true
mkdir -p .build/device-test
$ssh "root@$host" 'tar -C /tmp/mistry-test -cf - .' < /dev/null | tar -C .build/device-test -xf -
