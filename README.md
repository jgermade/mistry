# Mistry

An optional, complete user experience for MiSTer FPGA: home screen with covers, in-game pause
menu, web ROM manager and sync between MiSTers. The stock UI always stays available, and ROMs are
never moved or renamed.

Early prototype: pause menu with save states, and a Home screen with covers, favourites,
search and two themes, and a web page to add games and covers, and to put them in order: it identifies them and
makes zips with each game and its versions, leaving the files they come from as they are. Not affiliated with the MiSTer project.

## Install

There is only a [test version](https://github.com/jgermade/mistry/releases/tag/v0.1.7) for now.

1. Copy the `downloader_mistry.ini` of that page to the root of the SD card, next to `downloader.ini`.
2. Run `update_all` or `update` from the Scripts menu. Nothing changes yet: Mistry is installed, but off.
3. Run `mistry` from the Scripts menu to turn it on. The same script turns it off again or uninstalls it.

The menu button goes from Home to the classic menu, then to its settings, and then back to Home.

X in Home makes a game a favourite. Held for half a second, it opens the lists of the game, where you can make your own.
A list goes away with its last game.

Putting a system in order makes `Originals.zip`, with the games as they came out, `Modern.zip`, with the ones made after
the console was gone, and `Mods.zip`, with hacks, translations and altered copies, in a folder for each game.

The web page finds games by their name, in all the systems or in one. A heart makes a game a favourite, also on the TV.
"Select" picks games of any system, to copy a list of where they are. The address says what is on screen, as `#/SNES`,
so Back works and pages can be saved as bookmarks. EU, US and JP choose the covers of a region, where there are any.

Favourites and lists are in the classic menu too, by system, in `Favourites` and `Lists`. They are launch files in `_Favourites` and
`_Lists`, on the SD card, and work with Mistry off as well. Mistry only changes and deletes the ones that it wrote.

A patch (IPS, BPS, UPS or xdelta) goes with a game: add it on the game's page, for the version that is open. On the TV, A still starts the game as
it is, and Y offers the patches with the versions. Mistry makes the patched game in memory each time, so the one on
the card never changes, and its saves have a name of their own. IPS patches do not say which version they are for.
Some for Super Nintendo were made for a file with the header of a copier: Mistry notices most of them, and there is a box to
tick for the rest. Discs, arcade and Neo Geo games cannot be patched.

While a game is read, the TV shows its cover, its name and how much is left.

Turning it on adds one line to `MiSTer.ini`, `main=mistry/MiSTer_mistry`; turning it off takes it away. The stock
program is never replaced, and starts by itself if Mistry's files are missing. Only `MiSTer.ini` is changed: the
alternative ones (`MiSTer_alt.ini`...) keep the classic UI.

Game details come from [libretro-database](https://github.com/libretro/libretro-database) (CC BY-SA 4.0) and
covers from [libretro-thumbnails](https://github.com/libretro-thumbnails), downloaded by the player's browser.

The lettering of the systems comes from [Wikimedia Commons](tools/logos/README.md). Names and logos are trademarks of their owners.

- [Plan](ROADMAP/2026-12-25/overview.md) · [Stack and commands](STACK.md) · [Agent rules](AGENTS.md)

## Licence

[GPL-3.0-or-later](LICENSE). The web page is [ROM Manager](https://github.com/wasm-gaming/rom-manager) (MIT). A release
lists the licences of all its parts in `licenses.txt`, made by `tools/licenses.py`.
