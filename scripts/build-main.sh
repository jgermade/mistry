#!/bin/bash
# Builds main/ on top of a pinned upstream Main_MiSTer. Output: .build/MiSTer_mistry
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD upstream=https://github.com/MiSTer-devel/Main_MiSTer
commit=$(cat main/UPSTREAM_COMMIT) src=.build/Main_MiSTer

if [ ! -d .toolchain/venv ]; then
  python3 -m venv .toolchain/venv
  .toolchain/venv/bin/pip install -q ziglang==0.17.1
fi
MISTRY_ZIG=$(ls -d "$root"/.toolchain/venv/lib/python*/site-packages/ziglang/zig)
export MISTRY_ZIG PATH="$root/scripts/toolchain:$PATH"

if [ ! -d "$src" ]; then
  git init -q "$src"
  git -C "$src" fetch -q --depth 1 "$upstream" "$commit"
  git -C "$src" checkout -q FETCH_HEAD
  git -C "$src" apply --ignore-whitespace "$root/main/mistry.patch"
fi
cmp -s main/mistry.cpp "$src/mistry.cpp" || cp main/mistry.cpp "$src/"
cmp -s main/mistry.h "$src/mistry.h" || cp main/mistry.h "$src/"
make -C "$src" STRIP=true > .build/make.log 2>&1 || { grep -nE 'error|undefined' .build/make.log; exit 1; }
cp "$src/bin/MiSTer" .build/MiSTer_mistry
ls -l .build/MiSTer_mistry
