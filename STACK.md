# STACK

- `main/` — C++ overlay compiled into a patched Main_MiSTer (GPL-3.0-or-later).
- `scripts/build-main.sh` — builds `.build/MiSTer_mistry` with a project-local Zig (macOS or Linux).
- Mistry service — Rust, target `armv7-unknown-linux-gnueabihf`, linked with
  `scripts/toolchain/mister-rust-linker` (glibc 2.31). Not written yet.
- `tests/pause_device_test.py` — runs on a MiSTer, from the menu core, with
  `[SNES] main=mistry/MiSTer_mistry` in `MiSTer.ini` and F-Zero, Goof Troop and Super Mario World in `games/SNES`.

## Verification commands

1. `scripts/build-main.sh`
2. The device test above.

## Boundaries

- Never move, rename or delete anything in `games/`, `saves/` or `savestates/`.
- Never replace `/media/fat/MiSTer`. Back up `MiSTer.ini` before editing it.
- Never load a core unless the MiSTer is in the menu: somebody may be playing.
