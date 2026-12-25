# STACK

- `main/` — C++ overlay compiled into a patched Main_MiSTer (GPL-3.0-or-later).
- `scripts/build-main.sh` — builds `.build/MiSTer_mistry` with a project-local Zig (macOS or Linux).
- `service/` — the Mistry service, Rust, target `armv7-unknown-linux-gnueabihf`, linked with
  `scripts/toolchain/mister-rust-linker` (glibc 2.31). Draws every screen; the main program only
  pauses, forwards input and switches the output. Protocol: `service/src/link.rs`.
- `tests/device_test.py` — runs on a MiSTer through `scripts/device-test.sh`, from the menu core. Needs
  F-Zero, Goof Troop and Super Mario World in `games/SNES`, and something in `games/N64`.

## Verification commands

1. `scripts/build-main.sh`
2. In `service/`: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`,
   `cargo build --release --target armv7-unknown-linux-gnueabihf`
3. `scripts/device-test.sh HOST pause`, then `size`, then `home` (one at a time: they share the MiSTer)

To look at a screen without a MiSTer: `cargo run -- preview ROOT 1280x1024 out.png home|FRAME.png [KEY...]`,
where `ROOT` is a folder laid out like the SD card.

## Boundaries

- Never move, rename or delete anything in `games/`, `saves/` or `savestates/`.
- Never replace `/media/fat/MiSTer`. Back up `MiSTer.ini` before editing it.
- Never load a core unless the MiSTer is in the menu: somebody may be playing.
