#!/bin/bash
# Regenerates service/assets/inter.bin. Only needed when the font, its sizes or its characters change.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p .build
"${CC:-cc}" -O2 -o .build/fontgen tools/fontgen/fontgen.c -lm
.build/fontgen tools/fontgen/Inter-Medium.ttf service/assets/inter.bin
ls -l service/assets/inter.bin
