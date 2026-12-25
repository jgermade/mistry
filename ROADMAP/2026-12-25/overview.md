# Mistry — plan

Mistry is an optional, complete user experience for MiSTer FPGA: from power-on to playing,
pausing, organizing the library and continuing on another MiSTer.

## Rules

1. **Optional.** The stock UI is always one step away. Every part can be turned off on its own,
   and uninstalling restores the stock setup.
2. **ROMs stay where they are.** Mistry never moves or renames files in `games/`, so the stock UI
   keeps working. Its own data lives in `/media/fat/mistry`.
3. **Everything runs on the MiSTer.** No PC or cloud account is needed.
4. **The stock `/media/fat/MiSTer` binary is never replaced.**

## Scope

| Part | What the player gets |
|---|---|
| Home | Systems, covers, recents, favourites, search, launch with a gamepad |
| Pause | Quick OSD menu over the live game and a full screen framebuffer menu, same options |
| Settings | Wi-Fi, Bluetooth and gamepads, video, per-core options, updates, "classic menu" |
| ROM manager | Web UI served by the MiSTer, based on wasm-gaming/rom-manager: upload, identify, covers, metadata |
| Sync | Between MiSTers on the network, and with an optional external server |
| Install | `downloader.ini` / update_all database, on/off script, uninstaller |

Settings may open the classic menu until Mistry has its own version of each one.

rom-manager's "organize" operation renames ROMs, so it is excluded (rule 2).

## Architecture

| Piece | Language | Role |
|---|---|---|
| Patched main program (`main/`) | C++ | Minimum hooks: pause, frame capture, framebuffer on/off, OSD, key events |
| Mistry service | Rust | Home and pause screens, catalogue, web server, sync, gamepads |
| Web ROM manager | jq79 + TypeScript | rom-manager in a "MiSTer mode"; only prebuilt files are shipped |

- The service is a separate process: if it dies, the main program returns to the classic menu.
  Measured at 720p: 2 ms per move in the pause menu, 6 ms in the cover grid, 88 ms to open.
- anygamepad provides gamepad identification, the mapping wizard and the tester. The result is
  saved as a stock map in `config/inputs`. It never sits between the gamepad and a running game.

## Pause menu, next

- The core's own options (video, region, controllers) drawn by Mistry. The core sends that list as text,
  so the classic menu would only be needed for what Mistry does not understand.

## Themes

The library, in Home and in "change game", has themes. The player picks one in its last tab or row.

- **Grid**: systems along the top and a page of covers.
- **Rows** (owner's request, after the PS4): a row of covers per system, and the details of the chosen
  game between its row and the next one: year, developer, genre, players and save states.

A theme is a view in `service/src/views/` and its keys; games, covers and favourites are shared.

## Nice to have

- **NFC cards, through Zaparoo Core.** Tapping a card with a game running pauses it and shows the new
  cartridge going in, then the game starts. Zaparoo's launch guard fits: with a game running it holds the
  card, announces it (`tokens.staged`) and waits for `confirm`. Mistry would be one more client of its API
  (GPL-3.0, separate program). After the installer, because both use `main=` or start with the MiSTer.

## Sync rules

- Saves: both ways; a conflict keeps both copies; never replace the save of the running game.
- Save states: same, with a warning when core versions differ.
- Covers, favourites, recents: automatic.
- ROMs: on demand. Deletions are never propagated without confirmation.
- `MiSTer.ini`, gamepad maps, resolution and text size stay per device.
- Changes are detected by hash and version, not by clock: many units have no RTC.

## Milestones

Bars show order and dependencies. Their lengths are placeholders, not estimates.

```mermaid
gantt
    title Mistry milestones (order only)
    dateFormat YYYY-MM-DD
    section Screen
    M1 Pause prototype            :done, m1, 2026-12-25, 7d
    M2 Home prototype             :active, m2, after m1, 7d
    M5 Settings                   :m5, after m4, 7d
    section Library
    M3 Catalogue service          :m3, after m2, 7d
    M4 Web ROM manager            :m4, after m3, 7d
    section Delivery
    M6 Installer and uninstaller  :m6, after m5, 7d
    M7 Sync between MiSTers       :m7, after m6, 7d
    M8 External server            :m8, after m7, 7d
```

## Prior art

Console Mode (Retro Remake) and Zaparoo Frontend already offer cover-based launchers. Zaparoo
Frontend's licence is noncommercial and Console Mode's source is partial, so neither is a base for
Mistry. Details in RECORD `2026-12-25.rust-service-and-anygamepad`.

## Risks

- Console Mode, Zaparoo and RetroAchievements also use a patched main program: only one can run per core.
- Home must fall back to the stock menu if Mistry fails to start.
- The patched main program must follow upstream releases.
- Analog/CRT output may not show the framebuffer; the OSD menu is the fallback.
- Redraw cost at 1080p has not been measured.
