#!/bin/bash
# Builds wasm-gaming/rom-manager, pinned and with web/rom-manager.patch, into .build/web.
# That folder goes to /media/fat/mistry/web on the MiSTer. Node is kept inside the project.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD src=.build/rom-manager node=v26.15.1
commit=$(cat web/ROM_MANAGER_COMMIT)

if [ ! -x .toolchain/node/bin/node ]; then
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) os=darwin-arm64 ;; Darwin-x86_64) os=darwin-x64 ;;
    Linux-aarch64) os=linux-arm64 ;; *) os=linux-x64 ;;
  esac
  file=node-$node-$os.tar.xz
  mkdir -p .toolchain
  (cd .toolchain
    curl -fsSO "https://nodejs.org/dist/$node/$file"
    curl -fsS "https://nodejs.org/dist/$node/SHASUMS256.txt" | grep " $file\$" | shasum -a 256 -c -
    tar xf "$file" && rm "$file" && mv "node-$node-$os" node)
fi
export PATH="$root/.toolchain/node/bin:$PATH"

if [ ! -d "$src" ]; then
  git init -q "$src"
  git -C "$src" fetch -q --depth 1 https://github.com/wasm-gaming/rom-manager "$commit"
  git -C "$src" checkout -q FETCH_HEAD
fi
cd "$src"
# Always from the pinned source, so that a change in the patch is picked up.
git reset -q --hard "$commit"
git clean -fdq
git apply "$root/web/rom-manager.patch"
[ -d node_modules ] || npm ci --ignore-scripts --no-audit --no-fund
npx tsc --noEmit
npx vitest run --reporter=dot
VITE_HOST=mistry npx vite build --logLevel warn --outDir "$root/.build/web" --emptyOutDir
du -sh "$root/.build/web"
