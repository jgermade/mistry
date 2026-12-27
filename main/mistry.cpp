// Mistry hooks for Main_MiSTer. GPL-3.0-or-later.
//
// Only what needs this process lives here: pausing the core, taking the input,
// and switching the output between the game, the OSD and the framebuffer. The
// screens are drawn by the Mistry service, over a Unix socket (service/src/link.rs).
// Whenever the service is missing, silent or gone, the classic menu takes over.

#include <errno.h>
#include <fcntl.h>
#include <sched.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#include <string>

#include "mistry.h"
#include "file_io.h"
#include "fpga_io.h"
#include "hardware.h"
#include "input.h"
#include "menu.h"
#include "osd.h"
#include "support.h"
#include "user_io.h"
#include "video.h"
#include "support/arcade/mra_loader.h"

extern char last_filename[1024];

#define SOCKET "/tmp/mistry.sock"
#define SERVICE "/media/fat/mistry/mistry"
#define SERVICE_LOG "/tmp/mistry-service.log"

#define PAUSE_TIMEOUT 1500  // ms to show something before the classic menu opens
#define HOME_TIMEOUT  5000  // the SD card is busy while the MiSTer starts
#define KEY_TIMEOUT   3000  // ms to answer a key
#define REPEAT_FIRST  400
#define REPEAT_NEXT   90
#define BUSY_TIMEOUT  60000 // ms to make a game with a patch
#define HOLD_TIME     500   // ms to press X for the lists
#define LOAD_TIMEOUT  10000 // ms without reading anything of a game that is being loaded
#define LOAD_STEP     60    // ms between two pictures of that screen

enum Screen { SCREEN_NONE, SCREEN_PAUSE, SCREEN_HOME, SCREEN_LOADING };

static Screen screen = SCREEN_NONE;
static bool opening = false;        // asked for, nothing shown yet
static bool requested = false;      // the request was sent
static bool osd_shown = false;
static bool busy = false;           // the service makes a game, and hears nothing meanwhile
static bool home_wanted = true;     // open Home as soon as the menu core is idle
static bool home_left = false;      // the player went from Home to the classic menu
static unsigned long deadline = 0;  // of the answer being waited for
static int sent_w = 0, sent_h = 0;
static int line = 0;                // of video memory at the top of the screen

static int sock = -1;
static bool spawned = false;
static unsigned long retry_timer = 0;
static std::string inbox;

static double key_sent = 0, last_ms = 0, max_ms = 0;

static double now_ms()
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec * 1000.0 + t.tv_nsec / 1e6;
}

// ----------------------------------------------------------------- the service

static void spawn_service()
{
	spawned = true;
	if (access(SERVICE, X_OK)) return;
	pid_t child = fork();
	if (child > 0) { waitpid(child, 0, 0); return; }
	if (child < 0) return;

	setsid();
	if (fork()) _exit(0);
	// This process owns CPU 1 and never sleeps.
	cpu_set_t cpus;
	CPU_ZERO(&cpus);
	CPU_SET(0, &cpus);
	sched_setaffinity(0, sizeof(cpus), &cpus);
	int log = open(SERVICE_LOG, O_WRONLY | O_CREAT | O_APPEND, 0644);
	if (log >= 0) { dup2(log, 1); dup2(log, 2); }
	int null = open("/dev/null", O_RDONLY);
	if (null >= 0) dup2(null, 0);
	for (int fd = 3; fd < 256; fd++) close(fd);
	execl(SERVICE, SERVICE, "serve", NULL);
	_exit(1);
}

static void disconnect()
{
	if (sock >= 0) close(sock);
	sock = -1;
	inbox.clear();
	spawned = false;
}

static bool connected()
{
	if (sock >= 0) return true;
	if (retry_timer && !CheckTimer(retry_timer)) return false;
	retry_timer = GetTimer(50);

	int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);
	if (fd < 0) return false;
	struct sockaddr_un addr = {};
	addr.sun_family = AF_UNIX;
	strcpy(addr.sun_path, SOCKET);
	if (!connect(fd, (struct sockaddr*)&addr, sizeof(addr)))
	{
		sock = fd;
		return true;
	}
	close(fd);
	if (!spawned) spawn_service();
	return false;
}

__attribute__((format(printf, 1, 2)))
static bool say(const char *format, ...)
{
	char frame[4 + 2048];
	va_list args;
	va_start(args, format);
	int len = vsnprintf(frame + 4, sizeof(frame) - 4, format, args);
	va_end(args);
	if (len < 0 || len >= (int)sizeof(frame) - 4 || sock < 0) return false;
	uint32_t size = len;
	memcpy(frame, &size, 4);
	// Messages are tiny: a full socket buffer means the service is stuck.
	if (send(sock, frame, len + 4, MSG_NOSIGNAL) == len + 4) return true;
	disconnect();
	return false;
}

// Next frame from the service, if a whole one has arrived.
static bool hear(std::string &payload)
{
	char chunk[8192];
	while (sock >= 0)
	{
		if (inbox.size() >= 4)
		{
			uint32_t size;
			memcpy(&size, inbox.data(), 4);
			if (size > sizeof(chunk)) { disconnect(); break; }
			if (inbox.size() >= 4 + size)
			{
				payload = inbox.substr(4, size);
				inbox.erase(0, 4 + size);
				return true;
			}
		}
		ssize_t n = recv(sock, chunk, sizeof(chunk), 0);
		if (n > 0) inbox.append(chunk, n);
		else if (n < 0 && errno == EINTR) continue;
		else if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) return false;
		else disconnect();
	}
	return false;
}

// ------------------------------------------------------------------ the screen

static void go_to_line(int to)
{
	line = to;
	mistry_fb_line(line);
}

static void close_screen(bool keep_picture = false)
{
	screen = SCREEN_NONE;
	opening = requested = osd_shown = busy = false;
	deadline = 0;
	if (!keep_picture)
	{
		go_to_line(0);
		if (mistry_fb_active()) video_fb_enable(0);
	}
	mistry_osd_pause(0);
	OsdClear();
	OsdDisable();
	OsdSetSize(8);
}

static void open_screen(Screen what)
{
	screen = what;
	opening = true;
	requested = false;
	deadline = GetTimer(what == SCREEN_HOME ? HOME_TIMEOUT : PAUSE_TIMEOUT);
	mistry_osd_pause(1);
}

static void request_screen()
{
	int w, h;
	mistry_fb_size(&w, &h);
	if (!w || !h || !connected()) return;
	sent_w = w;
	sent_h = h;
	mistry_fb_taken();
	go_to_line(0); // where the service draws a screen that was asked for
	key_sent = now_ms();
	if (screen == SCREEN_HOME) requested = say("home\t%d\t%d", w, h);
	else requested = say("pause\t%s\t%d\t%d\t%s\t%s", user_io_get_core_name(), w, h, mistry_state_name(),
		last_filename[0] ? last_filename : user_io_get_core_name());
}

// Savestates are core hotkeys: Alt+F1 to F4 save and F1 to F4 load. The core must
// be running to serve them, so the keys are typed after the screen closes.
struct KeyStep { uint16_t key; int press; };
static KeyStep steps[5];
static const KeyStep *typing = 0;
static unsigned long typing_timer;

static void type_state_keys(bool save, char slot)
{
	if (slot < '1' || slot > '4') return;
	uint16_t key = KEY_F1 + (slot - '1');
	int n = 0;
	if (save) steps[n++] = { KEY_LEFTALT, 1 };
	steps[n++] = { key, 1 };
	steps[n++] = { key, 0 };
	if (save) steps[n++] = { KEY_LEFTALT, 0 };
	steps[n] = { 0, 0 };
	typing = steps;
	typing_timer = GetTimer(150);
}

static void poll_typing()
{
	if (!typing || !CheckTimer(typing_timer)) return;
	user_io_kbd(typing->key, typing->press);
	typing++;
	typing_timer = GetTimer(60);
	if (!typing->key) typing = 0;
}

static unsigned long load_timeout = 0, load_step = 0;

static void end_loading()
{
	screen = SCREEN_NONE;
	go_to_line(0);
	if (mistry_fb_active()) video_fb_enable(0);
	say("closed");
}

// Returns true when the classic menu must open now.
static bool obey(const std::string &order)
{
	if (order == "done")
	{
		deadline = 0;
		if (key_sent)
		{
			last_ms = now_ms() - key_sent;
			if (last_ms > max_ms) max_ms = last_ms;
			key_sent = 0;
		}
		return false;
	}
	if (screen == SCREEN_NONE) return false; // a late answer

	busy = order == "busy";
	if (busy) deadline = GetTimer(BUSY_TIMEOUT);

	if (order == "screen")
	{
		opening = false;
		// A core that waits for its game must go on.
		if (screen != SCREEN_LOADING && (osd_shown || !mistry_fb_active() || screen == SCREEN_HOME)) mistry_osd_pause(1);
		osd_shown = false;
		video_fb_enable(1, 1);
	}
	else if (!order.compare(0, 5, "line\t")) go_to_line(atoi(order.c_str() + 5));
	else if (order.size() == 4 + 4096 && !order.compare(0, 4, "osd\t"))
	{
		opening = false;
		if (mistry_fb_active()) video_fb_enable(0);
		OsdSetSize(16);
		mistry_osd_blit((const uint8_t*)order.data() + 4);
		OsdUpdate();
		if (!osd_shown) OsdEnable(DISABLE_KEYBOARD);
		osd_shown = true;
	}
	else if (screen == SCREEN_LOADING) end_loading(); // the service has nothing to show
	else if (order == "close") close_screen();
	else if (order == "classic") { home_left = screen == SCREEN_HOME; close_screen(); return true; }
	else if (order == "exit") { close_screen(); fpga_load_rbf("menu.rbf"); }
	else if (!order.compare(0, 5, "save\t")) { close_screen(); type_state_keys(true, order.c_str()[5]); }
	else if (!order.compare(0, 5, "load\t")) { close_screen(); type_state_keys(false, order.c_str()[5]); }
	else if (!order.compare(0, 7, "launch\t")) 
	{
		// The last picture stays until the FPGA is given another core, and only comes back here if it cannot be.
		close_screen(true);
		xml_load(order.c_str() + 7);
		go_to_line(0);
		if (mistry_fb_active()) video_fb_enable(0);
	}
	return false;
}

// ------------------------------------------------------- a game that is starting

// This process starts again with every core. If the core has to be given a game, the
// service may know which one it is, and draws until it was read. Returns true meanwhile.
static bool poll_loading()
{
	static bool asked = false;
	if (mgl_get()->done)
	{
		if (screen == SCREEN_LOADING) end_loading();
		return false;
	}

	int w, h;
	mistry_fb_size(&w, &h);
	if (w && h && (!asked || (screen == SCREEN_LOADING && (w != sent_w || h != sent_h))) && !access(SERVICE, X_OK) && connected())
	{
		asked = true;
		sent_w = w;
		sent_h = h;
		go_to_line(0);
		if (say("loading\t%d\t%d", w, h))
		{
			screen = SCREEN_LOADING;
			load_timeout = GetTimer(LOAD_TIMEOUT);
		}
	}
	if (screen != SCREEN_LOADING) return true;

	std::string order;
	while (hear(order)) obey(order);
	if (sock < 0 || CheckTimer(load_timeout)) end_loading();
	else if (CheckTimer(load_step))
	{
		load_step = GetTimer(LOAD_STEP);
		say("progress\twaiting");
	}
	return true;
}

// Reading a game does not return until the end, so this is called from there.
bool mistry_progress(int current, int max)
{
	if (screen != SCREEN_LOADING || max <= 0) return false;
	std::string order;
	while (hear(order)) obey(order);
	if (sock < 0) end_loading();
	if (screen != SCREEN_LOADING) return false;

	load_timeout = GetTimer(LOAD_TIMEOUT);
	if (CheckTimer(load_step))
	{
		load_step = GetTimer(LOAD_STEP);
		say("progress\t%d", (int)((int64_t)current * 100 / max));
	}
	return true;
}

static const char *key_name(uint32_t key)
{
	switch (key)
	{
	case KEY_UP: return "up";
	case KEY_DOWN: return "down";
	case KEY_LEFT: return "left";
	case KEY_RIGHT: return "right";
	case KEY_ENTER:
	case KEY_SPACE:
	case KEY_KPENTER: return "select";
	case KEY_ESC | UPSTROKE:
	case KEY_BACK | UPSTROKE: return "back";
	case KEY_F12 | UPSTROKE: return "menu";
	// What Y, L, R and X of a gamepad send while a menu is open.
	case KEY_BACKSPACE | UPSTROKE: return "versions";
	case KEY_MINUS: return "previous";
	case KEY_EQUAL: return "next";
	}
	return 0;
}

static void send_key(uint32_t key)
{
	if (busy) return;
	static uint32_t held = 0;
	static unsigned long repeat = 0;
	// X has two meanings, so nothing is sent until it is released or held for long enough.
	static bool marking = false;
	static unsigned long long_enough = 0;
	const char *mark = 0;

	if (key == KEY_TAB)
	{
		if (!marking) long_enough = GetTimer(HOLD_TIME);
		marking = !opening;
	}
	else if (marking && (key || CheckTimer(long_enough)))
	{
		marking = false;
		if (!key) mark = "lists";
		else if (key == (KEY_TAB | UPSTROKE)) mark = "mark";
	}

	if (key)
	{
		bool arrow = key == KEY_UP || key == KEY_DOWN || key == KEY_LEFT || key == KEY_RIGHT;
		held = arrow ? key : 0;
		repeat = GetTimer(REPEAT_FIRST);
	}
	else if (held && CheckTimer(repeat) && !deadline)
	{
		key = held;
		repeat = GetTimer(REPEAT_NEXT);
	}
	const char *name = mark ? mark : key_name(key);
	if (!name || opening) return;
	if (!key_sent) key_sent = now_ms();
	if (say("key\t%s", name) && !deadline) deadline = GetTimer(KEY_TIMEOUT);
}

bool mistry_home()
{
	if (!home_left || access(SERVICE, X_OK)) return false;
	home_left = false;
	return home_wanted = true;
}

bool mistry_ui(uint32_t &key, bool idle)
{
	// Releasing the key that closed the classic menu must not open or close this one.
	static bool swallow_release = false;
	poll_typing();
	if (poll_loading()) return false;

	// The service has the web too, wanted at any time: when it is gone, it is started again.
	static unsigned long watch = 0;
	if (sock < 0 && screen == SCREEN_NONE && (!watch || CheckTimer(watch)))
	{
		watch = GetTimer(5000);
		connected();
	}

	bool classic = false;
	std::string order;
	while (hear(order)) classic |= obey(order);

	if (screen == SCREEN_NONE && !classic)
	{
		if (is_menu() && home_wanted && idle)
		{
			home_wanted = false;
			if (!access(SERVICE, X_OK)) open_screen(SCREEN_HOME);
			return screen != SCREEN_NONE;
		}

		if (key == KEY_F12) swallow_release = !idle;
		if (key != (KEY_F12 | UPSTROKE)) return false;
		if (swallow_release) { swallow_release = false; return false; }
		if (!idle || is_menu() || (get_key_mod() & (LALT | RALT | LGUI | RGUI))) return false;
		open_screen(SCREEN_PAUSE);
		return true;
	}

	if (screen != SCREEN_NONE)
	{
		if (opening && !requested) request_screen();
		bool lost = sock < 0 && !opening;
		if (lost || (deadline && CheckTimer(deadline)))
		{
			printf("Mistry: the service %s, opening the classic menu\n", lost ? "is gone" : "does not answer");
			say("closed");
			close_screen();
			classic = true;
		}
		else
		{
			int w, h;
			mistry_fb_size(&w, &h);
			// The video started again, maybe in another mode: a monitor was switched on, for example.
			static bool redraw = false;
			if (requested && mistry_fb_taken()) redraw = !osd_shown;
			if (requested && !opening && (redraw || w != sent_w || h != sent_h))
			{
				redraw = false;
				request_screen();
			}
			if (key == KEY_F12) swallow_release = false;
			if (key == (KEY_F12 | UPSTROKE) && swallow_release) { swallow_release = false; key = 0; }
			send_key(key);
			return true;
		}
	}

	// Home was drawn over the classic background.
	if (classic && is_menu()) video_menu_bg(-1);
	// The menu core shows its classic menu by itself; in a game it has to be opened.
	key = classic && !is_menu() ? (KEY_F12 | UPSTROKE) : 0;
	return false;
}

// ------------------------------------------------------------------ test hooks

void mistry_cmd(const char *cmd)
{
	if (!strncmp(cmd, "mistry_dump /tmp/", 17))
	{
		if (connected()) say("dump\t%s", cmd + 12);
	}
	else if (!strcmp(cmd, "mistry_monitor")) video_menu_bg(-1); // the last step when a monitor is detected
	else if (!strcmp(cmd, "mistry_state"))
	{
		FILE *f = fopen("/tmp/mistry_state", "w");
		if (!f) return;
		fprintf(f, "main=%s opening=%d osd=%d fb=%d fpga_fb=%d keys=%d outputs=%d size=%dx%d line=%d last_ms=%.1f max_ms=%.1f\n",
			screen == SCREEN_HOME ? "home" : screen == SCREEN_PAUSE ? "pause" : screen == SCREEN_LOADING ? "loading" : "none", opening, osd_shown,
			mistry_fb_active(), (int)current_video_info.fb_en, user_io_osd_is_visible(), OsdTarget() == OSD_ALL ? 2 : 1, sent_w, sent_h, line, last_ms, max_ms);
		fclose(f);
		max_ms = 0;
	}
}
