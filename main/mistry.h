// Mistry hooks for Main_MiSTer. GPL-3.0-or-later.
#ifndef MISTRY_H
#define MISTRY_H

#include <stdint.h>

// Called by HandleUI with the current key event. `idle` is true when no classic
// menu is open. Returns true when Mistry owns the screen and the event. May
// rewrite `key` to hand the event over to the classic menu.
bool mistry_ui(uint32_t &key, bool idle);

// The settings of the menu core are being closed. Returns true to go to Home
// instead of the list of cores, if the player came from there.
bool mistry_home();

// A game is being read. Returns true when Mistry shows it, and nothing else has to.
bool mistry_progress(int current, int max);

// Handles "mistry_*" lines written to /dev/MiSTer_cmd.
void mistry_cmd(const char *cmd);

// Implemented inside the upstream files by main/mistry.patch.
void mistry_fb_size(int *width, int *height);
int  mistry_fb_active();
void mistry_fb_line(int line);                  // which line of the pages 1 and 2 is the top of the screen
bool mistry_fb_taken();                         // the classic background hid the picture since the last call
const char *mistry_state_name();                // under savestates/, no slot; empty without save states
void mistry_osd_blit(const uint8_t *rows);      // 16 rows of 256 column bytes
void mistry_osd_pause(int on);                  // pause the core, HDMI OSD stays hidden

#endif
