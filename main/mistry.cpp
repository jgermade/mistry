// Mistry pause overlay for Main_MiSTer. GPL-3.0-or-later.
//
// One menu model, two renderers:
//   OSD  - 1-bit 256x128 image blended by the FPGA over the live game.
//   FULL - framebuffer page: frozen, darkened frame plus a full colour menu.
// The game browser always uses the framebuffer.

#include <ctype.h>
#include <dirent.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/stat.h>
#include <time.h>
#include <algorithm>
#include <string>
#include <vector>

#include "mistry.h"
#include "charrom.h"
#include "file_io.h"
#include "fpga_io.h"
#include "hardware.h"
#include "input.h"
#include "menu.h"
#include "osd.h"
#include "scaler.h"
#include "support.h"
#include "user_io.h"
#include "video.h"
#include "lib/imlib2/Imlib2.h"
#include "miniz.h"

extern char last_filename[1024];

#define MISTRY_DIR "/media/fat/mistry"
#define STYLE_FILE MISTRY_DIR "/pause_style"

enum View { VIEW_CLOSED, VIEW_PAUSE, VIEW_BROWSER };
enum Style { STYLE_OSD, STYLE_FULL };
enum Action { ACT_CONTINUE, ACT_SAVE, ACT_LOAD, ACT_GAMES, ACT_STYLE, ACT_CLASSIC, ACT_EXIT };

struct Item { Action action; const char *label; };
struct Game { std::string title, path; Imlib_Image cover; bool cover_tried; };
struct System { const char *core, *rbf, *exts; int delay, index; };

// Load parameters of the systems the prototype can browse.
static const System systems[] = {
	{ "SNES",      "_Console/SNES",      "sfc,smc",     2, 0 },
	{ "N64",       "_Console/N64",       "n64,z64,v64", 1, 1 },
	{ "GBA",       "_Console/GBA",       "gba",         2, 1 },
	{ "MegaDrive", "_Console/MegaDrive", "md,gen,bin",  1, 1 },
};

static View view = VIEW_CLOSED;
static Style style = STYLE_OSD;
static std::vector<Item> items;
static int item_sel = 0;
static std::vector<Game> games;
static int game_sel = 0;

static int scr_w, scr_h, page = 1;
static std::vector<uint32_t> backdrop, canvas;
static std::vector<uint32_t> shot;
static int shot_w, shot_h;

static double now_ms()
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec * 1000.0 + t.tv_nsec / 1e6;
}

static void log_time(const char *what, double since)
{
	FILE *f = fopen("/tmp/mistry.log", "a");
	if (!f) return;
	fprintf(f, "%-14s %7.1f ms\n", what, now_ms() - since);
	fclose(f);
}

// ---------------------------------------------------------------- OSD renderer

static uint8_t osd[16 * 256];

static void osd_px(int x, int y, bool on)
{
	if (x < 0 || y < 0 || x > 255 || y > 127) return;
	uint8_t &b = osd[(y >> 3) * 256 + x];
	if (on) b |= 1 << (y & 7); else b &= ~(1 << (y & 7));
}

static void osd_rect(int x, int y, int w, int h, bool on)
{
	for (int j = y; j < y + h; j++) for (int i = x; i < x + w; i++) osd_px(i, j, on);
}

static void osd_text(int x, int y, const char *s, int max, bool on = true)
{
	for (; *s && max-- > 0; s++, x += 8)
		for (int i = 0; i < 8; i++) for (int j = 0; j < 8; j++)
			if (charfont[(uint8_t)*s][i] >> j & 1) osd_px(x + i, y + j, on);
}

static std::string game_title()
{
	std::string t = last_filename[0] ? last_filename : user_io_get_core_name();
	size_t slash = t.find_last_of('/');
	if (slash != std::string::npos) t = t.substr(slash + 1);
	return t;
}

static void draw_osd()
{
	memset(osd, 0, sizeof(osd));
	osd_rect(0, 0, 256, 13, true);
	osd_text(6, 3, game_title().c_str(), 22, false);
	osd_text(200, 3, "MISTRY", 6, false);

	const int top = 20, step = 13;
	for (int i = 0; i < (int)items.size(); i++)
	{
		bool sel = i == item_sel;
		int y = top + i * step;
		if (sel)
		{
			osd_rect(6, y - 2, 172, 12, true);
			for (int k = 0; k < 6; k++) osd_rect(178 + k, y - 2 + k, 1, 12 - 2 * k, true);
		}
		osd_text(14, y, items[i].label, 20, !sel);
	}

	// Pause glyph, with a one pixel drop shadow.
	for (int k = 0; k < 2; k++)
	{
		osd_rect(204 + k * 18, 44, 11, 40, true);
		osd_rect(206 + k * 18, 85, 11, 2, true);
		osd_rect(216 + k * 18, 47, 2, 40, true);
	}
	mistry_osd_blit(osd);
}

// -------------------------------------------------------- framebuffer renderer

static void rect(int x, int y, int w, int h, uint32_t c)
{
	int x1 = std::min(x + w, scr_w), y1 = std::min(y + h, scr_h);
	x = std::max(x, 0); y = std::max(y, 0);
	for (int j = y; j < y1; j++) for (int i = x; i < x1; i++) canvas[j * scr_w + i] = c;
}

static void text(int x, int y, const std::string &s, int scale, uint32_t c)
{
	for (unsigned char ch : s)
	{
		for (int i = 0; i < 8; i++) for (int j = 0; j < 8; j++)
			if (charfont[ch][i] >> j & 1) rect(x + i * scale, y + j * scale, scale, scale, c);
		x += 8 * scale;
	}
}

static void text_shadow(int x, int y, const std::string &s, int scale, uint32_t c)
{
	text(x + scale, y + scale, s, scale, 0xFF000000);
	text(x, y, s, scale, c);
}

static std::string clip(const std::string &s, int chars)
{
	if ((int)s.size() <= chars) return s;
	return chars > 2 ? s.substr(0, chars - 2) + ".." : s.substr(0, std::max(chars, 0));
}

static bool capture_frame()
{
	mister_scaler *ms = mister_scaler_init();
	if (!ms) { shot_w = shot_h = 0; return false; }
	shot_w = ms->width;
	shot_h = ms->height;
	shot.assign((size_t)(shot_w + 16) * shot_h, 0xFF000000);
	mister_scaler_read(ms, (unsigned char *)shot.data(), ARGB32);
	mister_scaler_free(ms);
	return shot_w > 0 && shot_h > 0;
}

// Draws the captured frame at 4:3. dim=true darkens it and adds scanlines.
static void draw_shot(uint32_t *dst, int dw, int dh, int x, int y, int w, int h, bool dim)
{
	if (!shot_w || !shot_h || w <= 0 || h <= 0) return;
	std::vector<int> map(w);
	for (int i = 0; i < w; i++) map[i] = i * shot_w / w;
	for (int j = 0; j < h; j++)
	{
		if (y + j < 0 || y + j >= dh) continue;
		const uint32_t *src = &shot[(size_t)(j * shot_h / h) * shot_w];
		uint32_t *out = dst + (size_t)(y + j) * dw;
		bool dark_line = (j / 2) & 1;
		for (int i = 0; i < w; i++)
		{
			if (x + i < 0 || x + i >= dw) continue;
			uint32_t p = src[map[i]];
			if (dim)
			{
				uint32_t q = (p >> 2) & 0x3F3F3F;
				p = 0xFF000000 | (dark_line ? q : q + ((p >> 3) & 0x1F1F1F));
			}
			out[x + i] = p;
		}
	}
}

static void prepare_screen()
{
	mistry_fb_page(1, &scr_w, &scr_h);
	backdrop.assign((size_t)scr_w * scr_h, 0xFF000000);
	int w = std::min(scr_w, scr_h * 4 / 3), h = w * 3 / 4;
	draw_shot(backdrop.data(), scr_w, scr_h, (scr_w - w) / 2, (scr_h - h) / 2, w, h, true);
}

static void present()
{
	double t = now_ms();
	page = page == 1 ? 2 : 1;
	int w, h;
	uint32_t *fb = mistry_fb_page(page, &w, &h);
	if (!fb) return;
	memcpy(fb, canvas.data(), canvas.size() * 4);
	video_fb_enable(1, page);
	log_time("present", t);
}

static const uint32_t WHITE = 0xFFF4F4F0, GREY = 0xFF9AA0A8, ACCENT = 0xFFFFC83D, INK = 0xFF14161C, PANEL = 0xFF20242E;

static void draw_full_pause()
{
	double t = now_ms();
	canvas = backdrop;
	const int s = scr_h >= 1000 ? 3 : 2, m = scr_w / 20, line = 8 * s + 18;
	text_shadow(m, m, clip(game_title(), (scr_w - 2 * m) / (8 * (s + 1))), s + 1, WHITE);
	text_shadow(m, m + 8 * (s + 1) + 10, user_io_get_core_name(), s, ACCENT);

	const int pw = 22 * 8 * s, top = scr_h / 2 - (int)items.size() * line / 2;
	rect(m, top - 14, pw, items.size() * line + 28, PANEL);
	for (int i = 0; i < (int)items.size(); i++)
	{
		int y = top + i * line;
		bool sel = i == item_sel;
		if (sel) rect(m, y, pw, line, ACCENT);
		text(m + 20, y + 9, items[i].label, s, sel ? INK : WHITE);
	}

	int tx = m + pw + m, tw = scr_w - tx - m, th = tw * 3 / 4;
	int ty = scr_h / 2 - th / 2;
	rect(tx - 6, ty - 6, tw + 12, th + 12, WHITE);
	draw_shot(canvas.data(), scr_w, scr_h, tx, ty, tw, th, false);
	text_shadow(m, scr_h - m - 8 * s, "A SELECT   B BACK", s, GREY);
	log_time("compose pause", t);
	present();
}

static const System *current_system()
{
	for (const System &s : systems) if (!strcasecmp(s.core, user_io_get_core_name())) return &s;
	return 0;
}

static bool has_ext(const char *name, const char *exts)
{
	const char *dot = strrchr(name, '.');
	if (!dot || !dot[1]) return false;
	std::string list = std::string(",") + exts + ",", want = std::string(",") + (dot + 1) + ",";
	for (char &c : want) c = tolower(c);
	return list.find(want) != std::string::npos;
}

// A zip holding exactly one ROM is one game; bigger archives are collections.
static std::string single_rom_in_zip(const std::string &zip, const char *exts)
{
	mz_zip_archive z;
	memset(&z, 0, sizeof(z));
	if (!mz_zip_reader_init_file(&z, zip.c_str(), 0)) return "";
	std::string inner;
	mz_zip_archive_file_stat st;
	if (mz_zip_reader_get_num_files(&z) == 1 && mz_zip_reader_file_stat(&z, 0, &st) && has_ext(st.m_filename, exts)) inner = st.m_filename;
	mz_zip_reader_end(&z);
	return inner;
}

static void scan_games(const System &sys)
{
	double t = now_ms();
	games.clear();
	std::string dir = std::string("/media/fat/games/") + sys.core;
	DIR *d = opendir(dir.c_str());
	if (!d) return;
	while (dirent *e = readdir(d))
	{
		std::string name = e->d_name, path = name;
		if (name[0] == '.') continue;
		if (has_ext(e->d_name, "zip"))
		{
			std::string inner = single_rom_in_zip(dir + "/" + name, sys.exts);
			if (inner.empty()) continue;
			path = name + "/" + inner;
		}
		else if (!has_ext(e->d_name, sys.exts)) continue;
		games.push_back({ name.substr(0, name.find_last_of('.')), path, 0, false });
	}
	closedir(d);
	std::sort(games.begin(), games.end(), [](const Game &a, const Game &b) { return strcasecmp(a.title.c_str(), b.title.c_str()) < 0; });
	std::string cur = game_title();
	for (size_t i = 0; i < games.size(); i++) if (games[i].title == cur) game_sel = i;
	log_time("scan games", t);
}

static void free_covers()
{
	for (Game &g : games) if (g.cover) { imlib_context_set_image(g.cover); imlib_free_image_and_decache(); }
	games.clear();
}

static void draw_cover(Game &g, int x, int y, int w, int h, bool sel)
{
	if (!g.cover_tried)
	{
		double t = now_ms();
		g.cover_tried = true;
		std::string file = std::string(MISTRY_DIR "/covers/") + user_io_get_core_name() + "/" + g.title + ".png";
		Imlib_Image src = imlib_load_image_immediately(file.c_str());
		if (src)
		{
			imlib_context_set_image(src);
			int sw = imlib_image_get_width(), sh = imlib_image_get_height();
			int cw = w, ch = sh * w / sw;
			if (ch > h) { ch = h; cw = sw * h / sh; }
			imlib_context_set_anti_alias(1);
			g.cover = imlib_create_cropped_scaled_image(0, 0, sw, sh, cw, ch);
			imlib_free_image_and_decache();
			log_time("load cover", t);
		}
	}

	int cw = w, ch = h;
	if (g.cover)
	{
		imlib_context_set_image(g.cover);
		cw = imlib_image_get_width();
		ch = imlib_image_get_height();
	}
	int cx = x + (w - cw) / 2, cy = y + (h - ch) / 2;
	if (sel) rect(cx - 8, cy - 8, cw + 16, ch + 16, ACCENT);
	if (g.cover)
	{
		const uint32_t *px = imlib_image_get_data_for_reading_only();
		for (int j = 0; j < ch; j++) if (cy + j >= 0 && cy + j < scr_h && cx >= 0 && cx + cw <= scr_w)
			for (int i = 0; i < cw; i++) canvas[(size_t)(cy + j) * scr_w + cx + i] = px[j * cw + i] | 0xFF000000;
		return;
	}

	// Cartridge label for games without a cover.
	rect(cx, cy, cw, ch, PANEL);
	rect(cx, cy, cw, 10, sel ? INK : ACCENT);
	const int per = (cw - 24) / 16;
	std::string rest = g.title;
	for (int l = 0; l < 5 && !rest.empty(); l++)
	{
		size_t cut = rest.size() > (size_t)per ? rest.rfind(' ', per) : rest.size();
		if (cut == std::string::npos || !cut) cut = std::min(rest.size(), (size_t)per);
		text(cx + 12, cy + 24 + l * 22, rest.substr(0, cut), 2, WHITE);
		rest = cut < rest.size() ? rest.substr(rest[cut] == ' ' ? cut + 1 : cut) : "";
	}
}

static int grid_cols() { return scr_w * 10 / scr_h >= 15 ? 5 : 4; }

static void draw_browser()
{
	double t = now_ms();
	canvas = backdrop;
	const int s = scr_h >= 1000 ? 3 : 2, m = scr_w / 24, cols = grid_cols();
	const int head = m + 8 * (s + 1) + 24, foot = m + 16 * s + 24;
	const int cw = (scr_w - 2 * m) / cols, rows = std::max(1, (scr_h - head - foot) / (cw * 3 / 4 + 16));
	const int ch = (scr_h - head - foot) / rows;

	text_shadow(m, m, "CHANGE GAME", s + 1, WHITE);
	std::string sys = user_io_get_core_name();
	text_shadow(scr_w - m - sys.size() * 8 * (s + 1), m, sys, s + 1, ACCENT);

	int first = std::max(0, game_sel / cols - rows + 1) * cols;
	for (int i = first; i < (int)games.size() && i < first + rows * cols; i++)
	{
		int c = (i - first) % cols, r = (i - first) / cols;
		draw_cover(games[i], m + c * cw + 14, head + r * ch + 10, cw - 28, ch - 20, i == game_sel);
	}

	if (games.empty()) text_shadow(m, head + 20, "NO GAMES FOUND", s, WHITE);
	else text_shadow(m, scr_h - foot + 14, clip(games[game_sel].title, (scr_w - 2 * m) / (8 * s)), s, WHITE);
	text_shadow(m, scr_h - m - 8 * s, "A PLAY   B BACK", s, GREY);
	log_time("compose games", t);
	present();
}

// ------------------------------------------------------------------ behaviour

static void load_style()
{
	char b[16] = {};
	FILE *f = fopen(STYLE_FILE, "r");
	if (!f) return;
	if (fgets(b, sizeof(b), f)) style = !strncmp(b, "full", 4) ? STYLE_FULL : STYLE_OSD;
	fclose(f);
}

static void save_style()
{
	FILE *f = fopen(STYLE_FILE, "w");
	if (!f) return;
	fputs(style == STYLE_FULL ? "full\n" : "osd\n", f);
	fclose(f);
}

static void build_items()
{
	items.clear();
	items.push_back({ ACT_CONTINUE, "CONTINUE" });
	if (mistry_has_savestates())
	{
		items.push_back({ ACT_SAVE, "SAVE STATE" });
		items.push_back({ ACT_LOAD, "LOAD STATE" });
	}
	if (current_system()) items.push_back({ ACT_GAMES, "CHANGE GAME" });
	items.push_back({ ACT_STYLE, style == STYLE_OSD ? "STYLE: OSD" : "STYLE: FULL" });
	items.push_back({ ACT_CLASSIC, "CLASSIC MENU" });
	items.push_back({ ACT_EXIT, "EXIT GAME" });
}

// Shows the current view, switching the output between OSD and framebuffer.
static void show()
{
	if (view == VIEW_PAUSE && style == STYLE_OSD)
	{
		if (mistry_fb_active()) video_fb_enable(0);
		OsdSetSize(16);
		draw_osd();
		OsdUpdate();
		OsdEnable(DISABLE_KEYBOARD);
		return;
	}
	mistry_osd_pause(1);
	if (view == VIEW_PAUSE) draw_full_pause(); else draw_browser();
}

static void close_ui()
{
	view = VIEW_CLOSED;
	if (mistry_fb_active()) video_fb_enable(0);
	OsdClear();
	OsdDisable();
	OsdSetSize(8);
	free_covers();
}

static void open_ui()
{
	double t = now_ms();
	load_style();
	item_sel = 0;
	view = VIEW_PAUSE;
	build_items();
	capture_frame();
	log_time("capture", t);
	prepare_screen();
	log_time("backdrop", t);
	show();
	log_time("open total", t);
}

// Savestates are core hotkeys: Alt+F1 saves and F1 loads slot 1. The core must be
// running to serve them, so the keys are typed after the menu closes.
struct KeyStep { uint16_t key; int press; };
static std::vector<KeyStep> typing;
static size_t typing_pos;
static unsigned long typing_timer;

static void type_keys(std::vector<KeyStep> steps)
{
	typing = steps;
	typing_pos = 0;
	typing_timer = GetTimer(150);
}

static void poll_typing()
{
	if (typing_pos >= typing.size() || !CheckTimer(typing_timer)) return;
	user_io_kbd(typing[typing_pos].key, typing[typing_pos].press);
	typing_pos++;
	typing_timer = GetTimer(60);
}

static std::string xml_escape(const std::string &s)
{
	std::string o;
	for (char c : s)
	{
		if (c == '&') o += "&amp;";
		else if (c == '<') o += "&lt;";
		else if (c == '>') o += "&gt;";
		else if (c == '"') o += "&quot;";
		else o += c;
	}
	return o;
}

static void launch(const Game &g)
{
	const System *sys = current_system();
	FILE *f = sys ? fopen("/tmp/mistry.mgl", "w") : 0;
	if (!f) return;
	fprintf(f, "<mistergamedescription>\n<rbf>%s</rbf>\n<file delay=\"%d\" type=\"f\" index=\"%d\" path=\"%s\"/>\n</mistergamedescription>\n",
		sys->rbf, sys->delay, sys->index, xml_escape(g.path).c_str());
	fclose(f);
	close_ui();
	xml_load("/tmp/mistry.mgl");
}

static bool activate(uint32_t &key)
{
	switch (items[item_sel].action)
	{
	case ACT_CONTINUE:
		close_ui();
		break;
	case ACT_SAVE:
		close_ui();
		type_keys({ {KEY_LEFTALT, 1}, {KEY_F1, 1}, {KEY_F1, 0}, {KEY_LEFTALT, 0} });
		break;
	case ACT_LOAD:
		close_ui();
		type_keys({ {KEY_F1, 1}, {KEY_F1, 0} });
		break;
	case ACT_GAMES:
		game_sel = 0;
		free_covers();
		scan_games(*current_system());
		view = VIEW_BROWSER;
		show();
		break;
	case ACT_STYLE:
		style = style == STYLE_OSD ? STYLE_FULL : STYLE_OSD;
		save_style();
		build_items();
		show();
		break;
	case ACT_CLASSIC:
		close_ui();
		key = KEY_F12 | UPSTROKE;
		return false;
	case ACT_EXIT:
		close_ui();
		fpga_load_rbf("menu.rbf");
		break;
	}
	return true;
}

static bool handle_browser(uint32_t key)
{
	const int n = games.size(), cols = grid_cols(), old = game_sel;
	switch (key)
	{
	case KEY_LEFT:  if (game_sel > 0) game_sel--; break;
	case KEY_RIGHT: if (game_sel < n - 1) game_sel++; break;
	case KEY_UP:    if (game_sel >= cols) game_sel -= cols; break;
	case KEY_DOWN:  if (game_sel / cols < (n - 1) / cols) game_sel = std::min(n - 1, game_sel + cols); break;
	case KEY_ENTER:
	case KEY_SPACE:
	case KEY_KPENTER:
		if (n) launch(games[game_sel]);
		return true;
	case KEY_ESC | UPSTROKE:
	case KEY_BACK | UPSTROKE:
	case KEY_BACKSPACE | UPSTROKE:
		view = VIEW_PAUSE;
		show();
		return true;
	}
	if (game_sel != old) show();
	return true;
}

bool mistry_pause_ui(uint32_t &key, bool idle)
{
	poll_typing();

	// Releasing the key that closed the classic menu must not open this one.
	static bool swallow_release = false;
	if (view == VIEW_CLOSED)
	{
		if (key == KEY_F12) swallow_release = !idle;
		if (key != (KEY_F12 | UPSTROKE)) return false;
		if (swallow_release) { swallow_release = false; return false; }
		if (!idle || is_menu() || (get_key_mod() & (LALT | RALT | LGUI | RGUI))) return false;
		open_ui();
		return true;
	}

	if (key == (KEY_F12 | UPSTROKE)) { close_ui(); return true; }
	if (!key) return true;
	if (view == VIEW_BROWSER) return handle_browser(key);

	const int n = items.size();
	switch (key)
	{
	case KEY_UP:   item_sel = (item_sel + n - 1) % n; show(); break;
	case KEY_DOWN: item_sel = (item_sel + 1) % n; show(); break;
	case KEY_LEFT:
	case KEY_RIGHT:
		if (items[item_sel].action == ACT_STYLE) return activate(key);
		break;
	case KEY_ENTER:
	case KEY_SPACE:
	case KEY_KPENTER:
		return activate(key);
	case KEY_ESC | UPSTROKE:
	case KEY_BACK | UPSTROKE:
	case KEY_BACKSPACE | UPSTROKE:
		close_ui();
		break;
	}
	return true;
}

// ------------------------------------------------------------------ test hooks

// Writes what the player should see as a PPM. The framebuffer is read back from
// the page the FPGA scans out. The OSD is a reconstruction of osd.v blending.
static void dump(const char *path)
{
	int w, h;
	uint32_t *fb = mistry_fb_page(page, &w, &h);
	std::vector<uint32_t> out((size_t)w * h, 0xFF000000);
	if (mistry_fb_active() && fb) memcpy(out.data(), fb, out.size() * 4);
	else
	{
		std::vector<uint32_t> keep = shot;
		int kw = shot_w, kh = shot_h;
		capture_frame();
		int gw = std::min(w, h * 4 / 3), gh = gw * 3 / 4;
		draw_shot(out.data(), w, h, (w - gw) / 2, (h - gh) / 2, gw, gh, false);
		shot = keep; shot_w = kw; shot_h = kh;
		if (view == VIEW_PAUSE)
		{
			const int z = std::max(1, w / 512), ox = (w - 256 * z) / 2, oy = (h - 128 * z) / 2;
			for (int y = 0; y < 128 * z; y++) for (int x = 0; x < 256 * z; x++)
			{
				uint32_t &p = out[(size_t)(oy + y) * w + ox + x];
				bool on = osd[(y / z >> 3) * 256 + x / z] >> (y / z & 7) & 1;
				p = 0xFF000000 | ((p >> 3) & 0x1F1F1F) | 0x200000 | (on ? 0xC0C0C0 : 0);
			}
		}
	}
	FILE *f = fopen(path, "wb");
	if (!f) return;
	fprintf(f, "P6\n%d %d\n255\n", w, h);
	std::vector<uint8_t> row(w * 3);
	for (int y = 0; y < h; y++)
	{
		for (int x = 0; x < w; x++)
		{
			uint32_t p = out[(size_t)y * w + x];
			row[x * 3] = p >> 16; row[x * 3 + 1] = p >> 8; row[x * 3 + 2] = p;
		}
		fwrite(row.data(), 1, row.size(), f);
	}
	fclose(f);
}

void mistry_cmd(const char *cmd)
{
	if (!strncmp(cmd, "mistry_dump /tmp/", 17)) dump(cmd + 12);
	else if (!strcmp(cmd, "mistry_state"))
	{
		FILE *f = fopen("/tmp/mistry_state", "w");
		if (!f) return;
		fprintf(f, "view=%d style=%d item=%s game=%s fb=%d fpga_fb=%d osd_keys=%d\n", view, style,
			items.empty() ? "" : items[item_sel].label, games.empty() ? "" : games[game_sel].title.c_str(),
			mistry_fb_active(), (int)current_video_info.fb_en, user_io_osd_is_visible());
		fclose(f);
	}
}
