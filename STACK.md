# STACK

- `main/` — C++ overlay compiled into a patched Main_MiSTer (GPL-3.0-or-later).
- `scripts/build-main.sh` — builds `.build/MiSTer_mistry` with a project-local Zig (macOS or Linux).
- `service/` — the Mistry service, Rust, target `armv7-unknown-linux-gnueabihf`, linked with
  `scripts/toolchain/mister-rust-linker` (glibc 2.31). Draws every screen; the main program only
  pauses, forwards input and switches the output. Protocol: `service/src/link.rs`.
- `tools/fontgen/` — makes `service/assets/inter.bin` with `scripts/build-font.sh`, only when the font changes.
- `tools/logos/` — the lettering of the systems. `node tools/logos.mjs` makes `service/assets/logos.png` with it, only when it
  changes. Needs Chrome. A system without one is written in the font of the rest.
- `web/` — the web ROM manager: `wasm-gaming/rom-manager` at `ROM_MANAGER_COMMIT` plus
  `rom-manager.patch` (its "MiSTer mode"). `scripts/build-web.sh` builds `.build/web`, which goes to
  `/media/fat/mistry/web`. The server is `service/src/web.rs`.
- `install/` — `mistry.sh` (on, off, uninstall; goes to `Scripts/`) and the entry for the update script.
  `scripts/build-release.sh TAG` puts a release and its Downloader database (`tools/release.py`) in
  `.build/release`; publishing it is manual. `MiSTer.ini` is edited by `service/src/install.rs`.
- `tests/device_test.py` — runs on a MiSTer through `scripts/device-test.sh`, from the menu core. Needs
  F-Zero, Goof Troop and Super Mario World in `games/SNES` (loose or in Mistry's `Originals.zip`), Super Mario 64 in `games/N64`, and for `systems`
  the games it names.

## Verification commands

1. `scripts/build-main.sh`
2. In `service/`: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`,
   `cargo build --release --target armv7-unknown-linux-gnueabihf`
3. `scripts/build-web.sh`, when `web/` changes
4. `scripts/device-test.sh HOST pause`, then `size`, `home`, `state-snes`,
   `state-n64`, `systems`, `web`, `rows`, `lists`, `list-classic`, `favourites`, `patches` and `loading` (one at a time: they share the MiSTer)
5. `scripts/install-test.sh HOST`, after the builds: installs, updates and uninstalls with the MiSTer's own
   update script. It leaves Mistry uninstalled.

To look at a screen without a MiSTer: `cargo run -- preview ROOT 1280x1024 out.png home|FRAME.png [KEY...]`,
where `ROOT` is a folder laid out like the SD card.

## Boundaries

- Never move, rename or delete anything in `games/`, `saves/` or `savestates/`.
- The web server is off until the player turns it on, needs a PIN, and can only add files to `games/`. Putting a system
  in order (`service/src/arrange.rs`) makes new zips and leaves the files they are made of. The only zips it replaces
  or deletes are its own (their comment says so), once every game in them is in the new ones.
- Never replace `/media/fat/MiSTer`. Back up `MiSTer.ini` before editing it.
- Never load a core unless the MiSTer is in the menu: somebody may be playing.
