#!/bin/bash
# Mistry: turns the new UI on or off, or uninstalls it. GPL-3.0-or-later.
#
#   mistry.sh                          asks what to do
#   mistry.sh on|off|status
#   mistry.sh pin                      the address and PIN of the web page
#   mistry.sh uninstall [--all]        --all also deletes covers, favourites, lists, patches and settings
#
# Games, saves and save states are never touched.
set -u
FAT=/media/fat DIR=/media/fat/mistry TITLE="Mistry"

playing() { [ "$(cat /tmp/CORENAME 2>/dev/null)" != MENU ]; }

# The programs that run from a path, also when the file is no longer there.
running() {
  local p exe
  for p in /proc/[0-9]*; do
    exe=$(readlink "$p/exe") || continue
    [ "${exe% (deleted)}" = "$1" ] && echo "${p#/proc/}"
  done
}

stop_service() {
  local pid
  for pid in $(running $DIR/mistry); do kill "$pid" 2>/dev/null; done
  rm -f /tmp/mistry.sock
}

# Never while somebody plays: the change then applies when the next game starts.
reload() {
  playing && { echo "It applies when you leave the game."; return; }
  echo "load_core $FAT/menu.rbf" > /dev/MiSTer_cmd
}

turn() {
  "$DIR/mistry" "$1" || return 1
  echo "Mistry is $1."
  reload
  # The web page must not stay open with Mistry off. In a game it is left for the pause menu to use.
  if [ "$1" = off ] && ! playing; then sleep 3; stop_service; fi
}

uninstall() {
  playing && { echo "Leave the game first."; return 1; }
  if [ -x $DIR/mistry ]; then "$DIR/mistry" off || return 1; fi
  if grep -qis '^main=mistry/' $FAT/MiSTer.ini; then echo "MiSTer.ini still uses Mistry."; return 1; fi

  if [ "${1:-}" = --all ] && [ -x $DIR/mistry ]; then
    # Without favourites and lists, their shortcuts of the classic menu go too.
    rm -f $DIR/favourites
    rm -rf $DIR/lists
    "$DIR/mistry" shortcuts
  fi

  # The updater forgets Mistry and deletes what it installed. Without it, or if it was copied by hand:
  if grep -qis '^\[mistry\]' $FAT/downloader.ini $FAT/downloader_*.ini $FAT/downloader/*.ini; then
    $FAT/Scripts/update.sh --uninstall mistry || echo "The updater could not do it; deleting the files here."
  fi
  rm -f $DIR/MiSTer_mistry $DIR/mistry $DIR/LICENSE.txt $DIR/licenses.txt $FAT/downloader_mistry.ini
  rm -rf $DIR/web
  if [ "${1:-}" = --all ]; then
    rm -rf $DIR/lists $DIR/patches $DIR/library $DIR/covers $DIR/zips $DIR/index $DIR/states
    rm -f $DIR/{favourites,shortcuts,recents,pause_style,theme,web_enabled,web_pin,web_domain,web_key,web_key.pub,MiSTer.ini}
  fi
  rmdir $DIR 2>/dev/null
  rm -f $FAT/Scripts/mistry.sh
  sync
  if grep -qis '^\[mistry\]' $FAT/downloader.ini; then echo "Delete the [mistry] section of downloader.ini, or it will be installed again."; fi
  echo "load_core $FAT/menu.rbf" > /dev/MiSTer_cmd
  sleep 3
  stop_service
  echo "Mistry is uninstalled."
}

ask() { dialog --clear --title "$TITLE" "$@" 3>&1 1>&2 2>&3; }

menu() {
  local now other choice all=
  now=$("$DIR/mistry" status) || { echo "Mistry is not complete: run the update script."; return 1; }
  if [ "$now" = on ]; then other=off; else other=on; fi
  choice=$(ask --menu "Mistry is $now.\n\nThe classic menu, your games and your saves stay as they are." 15 60 4 \
    "$other" "Turn Mistry $other" pin "Address and PIN of the web page" uninstall "Uninstall Mistry" exit "Leave it as it is") || return 0
  case "$choice" in
    on|off) turn "$choice" ;;
    pin) ask --msgbox "$("$DIR/mistry" pin)" 8 60 ;;
    uninstall)
      ask --defaultno --yesno "Uninstall Mistry?\n\nGames, saves and save states are not touched." 9 60 || return 0
      ask --defaultno --yesno "Also delete covers, favourites, lists, patches and settings?\n\nChoose No to keep them for another time." 9 60 && all=--all
      clear
      uninstall $all ;;
  esac
}

main() {
  case "${1:-}" in
    "") menu ;;
    on|off) turn "$1" ;;
    status|pin) "$DIR/mistry" "$1" ;;
    uninstall) uninstall "${2:-}" ;;
    *) echo "usage: mistry.sh [on|off|status|pin|uninstall [--all]]"; return 2 ;;
  esac
}

# On one line, because uninstalling deletes this file while it runs.
main "$@"; exit $?
