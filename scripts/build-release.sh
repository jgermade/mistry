#!/bin/bash
# Puts in .build/release the files of a GitHub release, from the last builds. It publishes nothing.
#
#   scripts/build-release.sh v0.1.0
#   scripts/build-release.sh http://mistry.test     to try it without GitHub
set -euo pipefail
cd "$(dirname "$0")/.."
case "$1" in http*) base=$1 ;; *) base=https://github.com/jgermade/mistry/releases/download/$1 ;; esac
python3 tools/release.py "$base" .build/release
cp install/downloader_mistry.ini .build/release/
ls -l .build/release
