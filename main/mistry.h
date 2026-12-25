// Mistry pause overlay for Main_MiSTer. GPL-3.0-or-later.
#ifndef MISTRY_H
#define MISTRY_H

#include <stdint.h>

// Called by HandleUI with the current key event. `idle` is true when a game is
// running and no classic menu is open. Returns true when the event was consumed.
// May rewrite `key` to hand the event over to the classic menu.
bool mistry_pause_ui(uint32_t &key, bool idle);

// Handles "mistry_*" lines written to /dev/MiSTer_cmd.
void mistry_cmd(const char *cmd);

// Hooks implemented inside the upstream files by main/mistry.patch.
uint32_t *mistry_fb_page(int page, int *width, int *height);
int  mistry_fb_active();
int  mistry_has_savestates();
void mistry_osd_blit(const uint8_t *rows);      // 16 rows of 256 column bytes
void mistry_osd_pause(int on);                  // pause the core, HDMI OSD stays hidden

#endif
