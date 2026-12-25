#!/bin/bash
# Puts in .build/release the files of a GitHub release, from the last builds of main/ and web/. It publishes nothing.
#
#   scripts/build-release.sh v0.1.0
#   scripts/build-release.sh v0.1.0 test      its downloader_mistry.ini installs this version, also as a pre-release
#   scripts/build-release.sh http://mistry.test     to try it without GitHub
set -euo pipefail
cd "$(dirname "$0")/.."
case "$1" in http*) base=$1 ;; *) base=https://github.com/jgermade/mistry/releases/download/$1 ;; esac
# Without the paths of this computer, which Rust keeps for its error messages.
# --config adds to the flags of .cargo/config.toml; RUSTFLAGS would replace them.
target=armv7-unknown-linux-gnueabihf
(cd service; cargo build -q --release --target $target \
  --config "target.$target.rustflags=['--remap-path-prefix=$HOME=/build']")
if grep -aq "$HOME" .build/MiSTer_mistry service/target/$target/release/mistry; then
  echo "a program contains $HOME"; exit 1
fi
python3 tools/licenses.py > .build/licenses.txt
python3 tools/release.py "$base" .build/release
cp install/downloader_mistry.ini .build/release/
[ "${2:-}" = test ] && printf '[mistry]\ndb_url = %s/db.json.zip\n' "$base" > .build/release/downloader_mistry.ini
ls -l .build/release
