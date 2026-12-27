// nui_surface.h: in-game resource pages (always on), the parts with no window or thread in them.
//
// In the window mode (the default) `vimp nui` shows the pages in a window of its own over the game, which must
// take the foreground for a page to get the keyboard: the game leaves the foreground on every open and close
// (a hitch), and the game's keys reach the page only through that switch. In-game mode keeps the game in front:
//
// - `vimp nui --surface` (cli/src/nui_surface.rs) keeps its WebView2 window off every monitor, captures its
//   picture (Windows.Graphics.Capture) into a shared section of three slots and announces it with FROM_SURFACE.
//   vimp.dll draws the newest slot INTO the game's own frame (nui_frame.h / nui_frame.cpp: a Present hook on the
//   game's Direct3D 12 swap chain, uploading only the rectangle that changed), so exclusive fullscreen and Game
//   Capture see it. If that cannot work (any failure), nui_surface.cpp shows the slot
//   in a layered, never-activated, click-through window placed on the game's client area instead, as before.
// - A message hook on the game window's thread (WH_GETMESSAGE) takes the keys, characters and mouse messages a
//   page with the focus should get out of the game's queue (the game does not see them) and puts them in a second
//   shared section, a ring the helper reads and gives to the page (DevTools protocol). Every message counts: no
//   polling, no tap lost between two script passes.
//
// The layouts must match cli/src/nui_surface.rs.
#pragma once
#include <windows.h>

#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstring>
#include <string>

#include "nui_surface_generation.h"
#include "keyheld.h"

namespace nuisurf {

// ---- the picture's section ----------------------------------------------------------------------------------
constexpr uint32_t kSurfaceMagic = 0x49554E56u;  // "VNUI"
constexpr uint32_t kSurfaceVersion = 1;
constexpr size_t kHeaderBytes = 4096;
constexpr uint32_t kFresh = 4;
constexpr size_t kOffMagic = 0, kOffVersion = 4, kOffWidth = 8, kOffHeight = 12, kOffStride = 16, kOffMiddle = 20,
                 kOffPublished = 24, kOffDirty = 32;
// Unused in older helpers; metadata belongs to each owned slot (published with its pixels).
constexpr size_t kOffFrameMeta = 80, kFrameMetaBytes = 12;
// CEF's pictures as shared textures (cli/src/nui_surface.rs has the whole layout): the offer, the helper's adapter,
// what the game takes (1 textures, 2 pixels; written here), and per slot the ready and release fence values and kind.
constexpr size_t kOffGpuOffer = 128, kOffGpuLuid = 136, kOffGpuState = 144, kOffGpuReady = 160, kOffGpuRelease = 192,
                 kOffGpuKind = 224;

inline size_t surfaceBytes(uint32_t w, uint32_t h) { return kHeaderBytes + 3ull * w * 4 * h; }
inline size_t slotOffset(uint32_t slot, uint32_t w, uint32_t h) { return kHeaderBytes + static_cast<size_t>(slot) * w * 4 * h; }

// The reader's side of the triple buffer: swaps its own slot with the middle one when the writer has put a newer
// picture there. Returns the slot to show, or -1 when there is nothing new. `front` starts at 2.
inline int take(std::atomic<uint32_t>& middle, uint32_t& front) {
    if ((middle.load(std::memory_order_acquire) & kFresh) == 0) return -1;
    front = middle.exchange(front, std::memory_order_acq_rel) & 3;
    return static_cast<int>(front);
}

struct Rect {
    int32_t left = 0, top = 0, right = 0, bottom = 0;
    bool empty() const { return right <= left || bottom <= top; }
};

// A slot's changed rectangle, made safe to hand to Windows (inside the picture; the whole picture if broken).
inline Rect clampDirty(Rect r, uint32_t w, uint32_t h) {
    const int32_t W = static_cast<int32_t>(w), H = static_cast<int32_t>(h);
    r.left = std::clamp(r.left, 0, W);
    r.right = std::clamp(r.right, 0, W);
    r.top = std::clamp(r.top, 0, H);
    r.bottom = std::clamp(r.bottom, 0, H);
    if (r.empty()) r = Rect{0, 0, W, H};
    return r;
}

// ---- the input ring ---------------------------------------------------------------------------------------
constexpr uint32_t kInputMagic = 0x4E494E56u;  // "VNIN"
constexpr size_t kInOffCapacity = 8, kInOffHead = 64, kInOffTail = 128, kInOffDropped = 132, kInOffEvents = 256;
constexpr size_t kEventBytes = 16;

enum Kind : uint8_t { EV_KEY_DOWN = 1, EV_KEY_UP = 2, EV_CHAR = 3, EV_MOVE = 4, EV_BUTTON_DOWN = 5, EV_BUTTON_UP = 6, EV_WHEEL = 7 };
// mods: bits 0-3 the DevTools protocol's modifiers, bits 8-12 its mouse buttons.
enum : uint16_t { MODS_ALT = 1, MODS_CTRL = 2, MODS_META = 4, MODS_SHIFT = 8 };

#pragma pack(push, 1)
struct Event {
    uint8_t kind = 0, flags = 0;
    uint16_t mods = 0;
    uint32_t a = 0;
    int32_t x = 0, y = 0;
};
#pragma pack(pop)
static_assert(sizeof(Event) == kEventBytes, "input event");

// One writer at a time (nui_surface.cpp's send() holds a lock). False when the ring is full (the event is dropped and counted).
inline bool push(uint8_t* ring, const Event& e) {
    auto* head = reinterpret_cast<std::atomic<uint32_t>*>(ring + kInOffHead);
    auto* tail = reinterpret_cast<std::atomic<uint32_t>*>(ring + kInOffTail);
    auto* dropped = reinterpret_cast<std::atomic<uint32_t>*>(ring + kInOffDropped);
    uint32_t cap;
    std::memcpy(&cap, ring + kInOffCapacity, 4);
    if (cap == 0 || (cap & (cap - 1)) != 0) return false;
    const uint32_t h = head->load(std::memory_order_relaxed);
    if (h - tail->load(std::memory_order_acquire) >= cap) {
        dropped->fetch_add(1, std::memory_order_relaxed);
        return false;
    }
    std::memcpy(ring + kInOffEvents + (h & (cap - 1)) * kEventBytes, &e, kEventBytes);
    head->store(h + 1, std::memory_order_release);
    return true;
}

// ---- what a message does while a page has the focus ------------------------------------------------------------
struct Focus {
    bool kb = false, cursor = false, keep = false;  // SetNuiFocus(kb, cursor), SetNuiFocusKeepInput(keep)
};

// The page already receives its own scroll events. Only count vertical wheel
// messages addressed to the game while the page cursor is off.
struct MouseWheel {
    double pending = 0;
    void message(UINT msg, WPARAM wp, const Focus& f, bool game) {
        if (game && msg == WM_MOUSEWHEEL && !f.cursor && (!f.kb || f.keep))
            pending += static_cast<double>(GET_WHEEL_DELTA_WPARAM(wp)) / WHEEL_DELTA;
    }
    double sample(bool focused) {
        const double delta = focused ? pending : 0;
        pending = 0;
        return delta;
    }
};

enum class Route {
    Pass,      // the game gets it, the page does not
    Forward,   // the page gets it, and the game too
    Take,      // the page gets it, the game does not
    Drop,      // nobody (a dead key's half: the character that follows carries it)
};

inline bool isKeyMsg(UINT m) { return m == WM_KEYDOWN || m == WM_KEYUP || m == WM_SYSKEYDOWN || m == WM_SYSKEYUP; }
inline bool isCharMsg(UINT m) { return m == WM_CHAR || m == WM_SYSCHAR || m == WM_DEADCHAR || m == WM_SYSDEADCHAR; }
inline bool isMouseMsg(UINT m) {
    return (m >= WM_MOUSEMOVE && m <= WM_MBUTTONDBLCLK) || m == WM_MOUSEWHEEL || m == WM_MOUSEHWHEEL ||
           (m >= WM_XBUTTONDOWN && m <= WM_XBUTTONDBLCLK);
}

// The window's own frame. A press on the title bar, a border or a frame button makes Windows run a message loop of its
// own on the window's thread (move, size, menu) that ends with the button's release. A message hook sees that release
// too: taken for a page, the loop never ends and the game stands still until its window loses the focus.
struct FrameLoop {
    bool pressed = false;  // a button went down on the frame and has not come up yet

    // Whether this message is Windows' and no page may take it. `modal`: the thread is in such a loop now.
    bool owns(UINT m, WPARAM wp, bool modal) {
        if (m == WM_NCLBUTTONDOWN || m == WM_NCLBUTTONDBLCLK || m == WM_NCRBUTTONDOWN) {
            pressed = true;
            return true;
        }
        if (isKeyMsg(m) || isCharMsg(m)) return modal;
        if (!isMouseMsg(m)) return false;
        const bool mine = pressed || modal;
        if (m == WM_LBUTTONUP || m == WM_RBUTTONUP) {
            pressed = false;
            return mine;
        }
        // The release never came here (the focus went away meanwhile): the next move without a button says so.
        const bool down = m == WM_LBUTTONDOWN || m == WM_RBUTTONDOWN;
        if (down || (m == WM_MOUSEMOVE && !(wp & (MK_LBUTTON | MK_RBUTTON)))) pressed = false;
        return pressed || modal;
    }
};

// The routing of one message. `held`: the key (vk) went to the page down and has not come up yet, so its up goes
// to the page too, whatever the focus is now. The game reads its keyboard with GetAsyncKeyState, not with these
// messages (phone.h), so taking them only keeps them from the host's key handlers (chat, console, F-keys), as in
// the window mode where the game's window got no key while a page had the keyboard; blockGameInput keeps the keys
// from the game itself (scripts.cpp). keepInput changes that block, not this.
inline Route route(UINT msg, WPARAM wp, const Focus& f, bool held) {
    if (isKeyMsg(msg)) {
        const bool up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        if (!f.kb) return up && held ? Route::Forward : Route::Pass;
        if (msg == WM_SYSKEYDOWN && wp == VK_F4) return Route::Pass;  // Alt+F4 still closes the game
        return Route::Take;
    }
    if (isCharMsg(msg)) {
        if (!f.kb) return Route::Pass;
        // A dead key's half (the character after it carries the accent), and Alt+key's character (an accelerator,
        // not text: Chromium types nothing for it either).
        if (msg != WM_CHAR) return Route::Drop;
        return Route::Take;
    }
    if (isMouseMsg(msg)) return f.cursor ? Route::Take : Route::Pass;
    return Route::Pass;
}

// The key messages the F8 console keeps from the game's window, with no page involved. VODKA takes its hotkeys from
// WM_KEYDOWN there (larp-hle, gameinput/mnk.rs: F5, F6, F8, [ and ]), which the filter on GetAsyncKeyState (phone.h)
// does not reach: F8 opened the console and also changed the vehicle camera. The host reads the keyboard by itself, so
// the console still gets every key.
struct ConsoleKeys {
    bool held[256] = {};  // went down and was kept: its up is kept too

    // `key`: the console's own, never the game's (0: none). `open`: the console is open, and what is typed is its own.
    bool take(UINT msg, WPARAM wp, LPARAM lp, UINT key, bool open) {
        if (!isKeyMsg(msg)) return false;
        const UINT vk = static_cast<UINT>(wp) & 0xFF;
        if (msg == WM_KEYUP || msg == WM_SYSKEYUP) {
            const bool was = held[vk];
            held[vk] = false;
            return was;
        }
        if (msg == WM_SYSKEYDOWN && vk == VK_F4) return false;  // Alt+F4 still closes the game
        if (!(key && vk == key) && !(open && msg == WM_KEYDOWN)) return false;
        // A repeat of a key the game saw go down before the console opened: the game still gets its up.
        if (!(lp & (1LL << 30))) held[vk] = true;
        return true;
    }
};

// Raw input (WM_INPUT): whether the game must not see it. Its mouse while a page holds the cursor (else the camera
// turns under the menu), its keyboard while a page holds the keyboard; keepInput leaves both to the game, as the
// window mode did (there the game stayed in front and kept its raw input with keepInput).
inline bool takeRaw(bool mouse, const Focus& f) { return mouse ? (f.cursor && !f.keep) : (f.kb && !f.keep); }

// When motion is filtered at the reader, let the window process the
// original WM_INPUT message and finish its normal raw handle lifecycle.
inline bool consumeRaw(bool mouse, const Focus& f, bool filtered) {
    return takeRaw(mouse, f) && !(mouse && filtered);
}

inline uint8_t buttonOf(UINT msg, WPARAM wp) {
    switch (msg) {
        case WM_LBUTTONDOWN: case WM_LBUTTONUP: case WM_LBUTTONDBLCLK: return 0;
        case WM_RBUTTONDOWN: case WM_RBUTTONUP: case WM_RBUTTONDBLCLK: return 1;
        case WM_MBUTTONDOWN: case WM_MBUTTONUP: case WM_MBUTTONDBLCLK: return 2;
        default: return HIWORD(wp) == XBUTTON2 ? 4 : 3;
    }
}
inline bool isButtonDown(UINT m) {
    return m == WM_LBUTTONDOWN || m == WM_RBUTTONDOWN || m == WM_MBUTTONDOWN || m == WM_XBUTTONDOWN ||
           m == WM_LBUTTONDBLCLK || m == WM_RBUTTONDBLCLK || m == WM_MBUTTONDBLCLK || m == WM_XBUTTONDBLCLK;
}
inline bool isButtonUp(UINT m) { return m == WM_LBUTTONUP || m == WM_RBUTTONUP || m == WM_MBUTTONUP || m == WM_XBUTTONUP; }

// A key or button that went down to the page, and whose release will not come through the game's queue: Windows gives it
// to the program in front after an Alt+Tab, or to the window under the mouse when an item is dragged out of a windowed
// game. The page would go on as if it were still down. `front`: the game is the program in use. `down`: it is down on
// the mouse itself. `over`: the mouse is over the game's window. A release still on its way there is not doubled.
inline bool keyLost(bool held, bool front) { return held && !front; }
inline bool buttonLost(bool held, bool front, bool down, bool over) { return held && !down && !(front && over); }

// The key part of a key event: vk | scan << 8 | extended << 16 | repeat << 17 (from WM_KEYDOWN's lParam).
inline uint32_t keyBits(WPARAM wp, LPARAM lp) {
    const uint32_t scan = (static_cast<uint32_t>(lp) >> 16) & 0xFF;
    const uint32_t ext = (static_cast<uint32_t>(lp) >> 24) & 1;
    const uint32_t repeat = (static_cast<uint32_t>(lp) >> 30) & 1;
    return (static_cast<uint32_t>(wp) & 0xFF) | scan << 8 | ext << 16 | repeat << 17;
}

// ---- the page's cursor ----------------------------------------------------------------------------------------
// Where the page's mouse is, in pixels of the game's client area. Two ways: the game shows Windows' cursor (menus,
// windowed play): its position (WM_MOUSEMOVE) is the page's, and no cursor of ours is drawn. The game hides it and
// steers the camera with raw input (and may pin the cursor in the middle): the page's cursor moves by the raw
// mouse's steps instead, and is drawn by nui_surface.cpp.
struct Cursor {
    int x = 0, y = 0, w = 1, h = 1;
    bool relative = false;
    void size(int cw, int ch) {
        w = std::max(1, cw);
        h = std::max(1, ch);
        x = std::clamp(x, 0, w - 1);
        y = std::clamp(y, 0, h - 1);
    }
    void center() { x = w / 2, y = h / 2; }
    void absolute(int ax, int ay) {
        if (relative) return;
        x = std::clamp(ax, 0, w - 1);
        y = std::clamp(ay, 0, h - 1);
    }
    // Raw steps (mickeys) move it only in relative mode; one mickey is about one pixel at Windows' default speed.
    bool step(int dx, int dy) {
        if (!relative || (dx == 0 && dy == 0)) return false;
        x = std::clamp(x + dx, 0, w - 1);
        y = std::clamp(y + dy, 0, h - 1);
        return true;
    }
    // A position given by a resource (SetCursorLocation), 0..1 of the client area.
    void place(float fx, float fy) {
        x = std::clamp(static_cast<int>(std::clamp(fx, 0.0f, 1.0f) * static_cast<float>(w)), 0, w - 1);
        y = std::clamp(static_cast<int>(std::clamp(fy, 0.0f, 1.0f) * static_cast<float>(h)), 0, h - 1);
    }
};

// Some windowed games show the Windows cursor after Alt+Tab but warp it to
// the centre. Switch only on sustained raw motion with no absolute progress.
// All access is under the same lock as Cursor. Never sample another app.
struct CursorMode {
    // Fallback history is diagnostic only. Windows may show a live pointer
    // later in the same session or when the page reopens.
    bool usedFallback = false;
    bool pinned = false;
    void background() {
        samples = 0;
        pinned = false;
    }
    int samples = 0;
    uint64_t first = 0;
    void raw(const Cursor& c, uint64_t now, int dx, int dy) {
        if (pinned || c.relative || (!dx && !dy)) return;
        if (c.w < 64 || c.h < 64 || c.x < c.w / 2 - 2 || c.x > c.w / 2 + 2 ||
            c.y < c.h / 2 - 2 || c.y > c.h / 2 + 2) {
            samples = 0;
            return;
        }
        if (!samples || now - first > 500) {
            first = now;
            samples = 0;
        }
        if (++samples >= 5 && now - first >= 100) pinned = true;
    }
    void observePointer(const Cursor& c, int x, int y) {
        if (x < c.w/2-2 || x > c.w/2+2 || y < c.h/2-2 || y > c.h/2+2)
            background();
    }
    bool update(Cursor& c, int mode, bool visible, bool firstFocus) {
        const bool relative = mode == 2 || (mode == 0 && (!visible || pinned));
        if (firstFocus && relative) c.center();
        c.relative = relative;
        return relative;
    }
};

// Use the existing window message stream if Windows refuses the fallback
// hook. Relative input takes priority; do not count a warp back to centre.
struct WindowMotion {
    bool have = false;
    int x = 0, y = 0;
    bool move(Cursor& c, int px, int py, bool enabled) {
        if (!enabled || !c.relative) {
            have = false;
            return false;
        }
        const bool previous = have;
        const int dx = px - x, dy = py - y;
        x = px;
        y = py;
        have = true;
        if (!previous || (px == c.w / 2 && py == c.h / 2)) return false;
        return c.step(dx, dy);
    }
};

struct PageCursor {
    std::string owner;
    bool saved = false, fallback = false;
    int x = 0, y = 0;
    // `handed`: Windows' cursor was the page's because the game hides it (syscursor.h): its place is kept as well.
    void release(const Cursor& c, const CursorMode& mode, bool handed = false) {
        saved = !owner.empty() && (c.relative || handed);
        x = c.x;
        y = c.y;
        fallback = mode.usedFallback;
    }
    bool acquire(const std::string& page, Cursor& c, CursorMode& mode) {
        const bool resume = saved && page == owner;
        owner = page;
        saved = false;
        mode = {};
        if (resume) {
            c.x = std::clamp(x, 0, c.w - 1);
            c.y = std::clamp(y, 0, c.h - 1);
            mode.usedFallback = fallback;
        }
        return resume;
    }
};

// The game window's own pixels and real pixels can differ: a game that is not per-monitor DPI aware on a monitor
// scaled 125/150/200% in Windows gets its mouse messages and its client area in logical pixels (the real ones over
// the scale), while the page (vimp.exe) and the picture are sized in real pixels. A point from one is carried to the
// other by the two sizes of the client area. Either size unknown (0) or equal: the point as it is.
inline POINT scalePoint(POINT p, int fromW, int fromH, int toW, int toH) {
    if (fromW <= 0 || fromH <= 0 || toW <= 0 || toH <= 0 || (fromW == toW && fromH == toH)) return p;
    const auto one = [](LONG v, int from, int to) {
        const double r = static_cast<double>(v) * to / from;
        return static_cast<LONG>(r < 0 ? r - 0.5 : r + 0.5);
    };
    return POINT{one(p.x, fromW, toW), one(p.y, fromH, toH)};
}

// Who moves the page's cursor in relative mode. The game window's WM_INPUT when it gets any; but a game that reads
// the mouse on a thread of its own (SDL 3, which larp loads, registers raw input to a window of its own) leaves the
// game's window without it, and the cursor stood still in the middle. Then the steps come from a low-level mouse
// hook: how far the mouse wants to go from where Windows' cursor is, also while the game pins or clips that cursor.
// Never both at once: the hook counts only while no raw step came for kRawFreshMs.
struct StepSource {
    static constexpr uint64_t kRawFreshMs = 500;
    uint64_t rawAt = 0;
    void raw(uint64_t now) { rawAt = now; }
    bool hookCounts(uint64_t now) const { return rawAt == 0 || now - rawAt >= kRawFreshMs; }
};

// The arrow drawn for the page's cursor in relative mode: 12 x 19, '#' black edge, '.' white fill.
constexpr int kArrowW = 12, kArrowH = 19;
constexpr const char* kArrow[kArrowH] = {
    "#           ", "##          ", "#.#         ", "#..#        ", "#...#       ", "#....#      ", "#.....#     ",
    "#......#    ", "#.......#   ", "#........#  ", "#.........# ", "#......#####", "#...#..#    ", "#..# #..#   ",
    "#.#  #..#   ", "##    #..#  ", "#     #..#  ", "       ##   ", "            "};

// Fills a w x h premultiplied BGRA picture (top-down) with the arrow at its top left.
inline void drawArrow(uint32_t* px, int w, int h) {
    for (int y = 0; y < h; ++y)
        for (int x = 0; x < w; ++x) {
            const char c = (y < kArrowH && x < kArrowW) ? kArrow[y][x] : ' ';
            px[y * w + x] = c == '#' ? 0xFF000000u : c == '.' ? 0xFFFFFFFFu : 0u;
        }
}

// ---- the running part (nui_surface.cpp) -------------------------------------------------------------------
// Called on the script thread, except stop() (DllMain) and the three for nui_frame.cpp below.

// true (frame, the default) draws the pages into the game's frame, false (overlay) in the layered
// window. Before the first open().
void setDrawInFrame(bool frame);

// On the script thread, when a resource asks for a game frame. The same Present hook can run before
// the first page opens, without starting a browser, a surface thread or an input hook.
bool ensureFrame(std::string& why);
// An input event straight into the page ring (tests: no real mouse or keyboard).
void injectForTest(const Event& e);

// Whose picture is shown and who gets the input: the resources' pages (`vimp nui`), or the launcher's page over them
// (launcherpage.h). One at a time and never mixed: while the launcher is shown the pages get no key, no click and no
// focus, and what a resource asks for them meanwhile is kept and applied once the launcher is gone.
enum class Source { Pages, Launcher };

// FROM_SURFACE: the helper made a picture section (a new one for each size). The first call starts the thread
// that shows it and the hook that takes the game's input. False: the launcher's input could not be opened (the
// resources' pages say it with failed()).
bool open(const char* section, uint32_t w, uint32_t h, const char* frameEvent, const char* inputSection,
          const char* inputEvent, Source source = Source::Pages);
// The same thread without a page yet: the interface is drawn in the game's frame by it too (nui_frame.h). Once.
void start();
// Shows the launcher's page (once it was open()ed), with the keyboard and the mouse, or gives both back to the
// resources' pages and the game. `closeKey`: the key that asks to close it, kept from the page and the game.
void showLauncher(bool on, int closeKey = 0);
bool launcherShown();
// closeKey was pressed since the last call.
bool takeLauncherKey();
// The launcher's picture is gone (its program ended): showLauncher(false) is due. Once for each time.
bool launcherLost(std::string& why);
void setFocus(const Focus& f, const std::string& page = {});
double sampleWheel(bool focused);
keyheld::MotionFrame sampleMovement(unsigned bindings);
// The cursor: 0 auto (Windows' cursor while the game shows it, else ours on the raw mouse), 1 always
// Windows' cursor, 2 always ours.
void setCursorMode(int mode);
// The F8 console's key and whether it is open (ConsoleKeys), every frame.
void setConsoleKeys(int key, bool open);
// Whether any page is open (nothing is shown otherwise).
void setShown(bool any);
// The page's cursor, in pixels of the game's client area (GetNuiCursorPosition); false before open().
bool cursorPos(int& x, int& y);
// SetCursorLocation: 0..1 of the client area.
bool placeCursor(float fx, float fy);
// Lines for vimp.log from the thread (handed out on the script thread by nui::poll).
void takeLog(void (*log)(const char*));
// Something the in-game mode needs failed (a section, the window, the bitmaps, the hook, the thread): the thread
// has ended (hook removed, windows gone) and `why` says what. nui.cpp then goes back to the window mode.
bool failed(std::string& why);
// The game ends or vimp.dll is unloaded (DllMain), cleanly: a trial of the frame drawing going on was no crash.
void ending();
// vimp.dll is being unloaded (DllMain): the hook goes and the thread ends. No lock, no allocation.
void stop();

// ---- for nui_frame.cpp (the game's render thread) ------------------------------------------------------------
// What to draw this frame. `section` is copied only when the generation is not the one `v` already has.
struct FrameView {
    bool shown = false;                  // a page is open and the game's window is there
    std::string section;                 // the picture's section
    uint32_t w = 0, h = 0, gen = 0;      // its size and generation (0: none yet)
    uint32_t front = 2;                  // the reader's slot this section was left with (noteFront)
    bool taken = false;                  // ... and whether that slot has a picture
    bool launcher = false;               // it is the launcher's page: no resource sees its pixels (page_texture.h)
    HWND game = nullptr;                 // the game's window
    bool cursor = false;                 // draw the page's cursor (a page holds the cursor, the game hides Windows')
    int cx = 0, cy = 0, cw = 1, ch = 1;  // where, in pixels of the client area (cw x ch)
    float cursorScale = 1.0f;            // the game's monitor's display scaling (1.5 at 150%): the cursor's size
};
void frameView(FrameView& v);
// The triple buffer's reader slot (take()) now held for picture generation `gen`, so the overlay can carry on
// from it if the frame drawing gives up.
void noteFront(uint32_t gen, uint32_t front);
// The section of generation `gen` cannot be opened. True: it was the launcher's, which alone is given up.
bool dropLauncher(uint32_t gen, const std::string& why);
// A line for vimp.log (any thread).
void note(const std::string& line);

}  // namespace nuisurf
