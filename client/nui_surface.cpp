// nui_surface.cpp: in-game resource pages (nui_surface.h), the window and thread side.
//
// The pages are drawn into the game's own frame by nui_frame.cpp (a Present hook); this file's thread then only
// watches that drawing (nui_frame.h: Fallback) and keeps the game window, the input hook and the cursor up to date.
// When the frame drawing cannot work (it fails), the same thread shows the pages as before:
//
// One thread of our own (made with CreateThread, so nothing of ours runs after it returns: see stop()) shows the
// newest picture of the helper's section in a layered window on the game's client area: WS_EX_LAYERED |
// WS_EX_TRANSPARENT | WS_EX_NOACTIVATE, so it never takes the foreground nor a click (the game window keeps both),
// unowned (an owner window on another thread ties the two threads' input, issue #83) and kept right above the
// game in the window order, as the host's overlay keeps itself. UpdateLayeredWindowIndirect gets the slot's own
// bitmap (a DIB section made on the shared section: no copy on our side) and only the rectangle that changed.
//
// The input: a WH_GETMESSAGE hook on the game window's thread sees each message the game takes out of its queue.
// While a page has the keyboard, key messages go to the ring (the hook runs TranslateMessage itself so the page
// gets WM_CHAR with the keyboard layout's dead keys and IME), and the game's window does not get them; while a page
// has the cursor, mouse messages do the same. The hook can be removed at any time (unlike a window subclass).
//
// A page with the cursor gets Windows' own, also in a game that hides and pins it (syscursor.h). Where it stays hidden all
// the same, an arrow of ours is drawn, moved by raw mouse steps (WM_INPUT) or, where the game's window gets none, by a
// low-level mouse hook on our own thread (nui_surface.h: StepSource), set only for that time.
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <shellscalingapi.h>  // GetDpiForMonitor

#include "nui_surface.h"
#include "datadir.h"

#include "gamewindow.h"
#include "mouseblock.h"
#include "nui_frame.h"
#include "page_texture.h"
#include "syscursor.h"

#include <climits>
#include <string>
#include <vector>

namespace nuisurf {
namespace {

// ---- shared between the script thread, our thread and the game window's thread --------------------------------
std::atomic<bool> g_kb{false}, g_cursorFocus{false}, g_keep{false}, g_shown{false};
std::atomic<bool> g_stop{false}, g_threadDone{false}, g_relative{false}, g_failed{false};
std::atomic<bool> g_drawInFrame{true};  // setDrawInFrame
std::atomic<bool> g_want{false};       // a page is open and the game's window is there (the pages' thread says)
std::atomic<bool> g_drawCursor{false}; // our cursor is to be drawn (a page holds the cursor, the game hides Windows')
std::atomic<int> g_cursorMode{kPageCursorMode};  // also before the first resource starts
std::atomic<int> g_pageMenuKey{0};
std::atomic<bool> g_pageMenuPressed{false};
std::atomic<int> g_consoleKey{0};  // setConsoleKeys
std::atomic<bool> g_consoleOpen{false};
std::atomic<int> g_inHook{0};
// The input ring of each Source, mapped once for each helper and kept until stop() (the hook may be writing).
std::atomic<uint8_t*> g_ring[2]{};
std::atomic<HANDLE> g_ringEvent[2]{};
std::atomic<int> g_active{0};  // the Source shown, which is to get the input
int g_sendTo = 0;              // the one send() writes to: follows g_active on the game window's thread. Under g_sendLock
std::atomic<int> g_closeKey{0};
std::atomic<bool> g_closePressed{false};
std::atomic<HWND> g_game{nullptr};
HANDLE g_thread = nullptr;

SRWLOCK g_lock = SRWLOCK_INIT;  // guards what follows
keyheld::Movement g_movement;
struct Pending {
    std::string section, frameEvent;
    uint32_t w = 0, h = 0;
    uint32_t gen = 0;
} g_pending;  // the shown source's
struct SourceState {
    Pending picture;
    uint32_t front = 2;  // the triple buffer's reader slot (noteFront): kept here while the other source is shown, and
    bool taken = false;  // handed from the frame drawing to the overlay
    std::string input;   // its input ring's name
} g_source[2];
uint32_t g_lastGen = 0;  // both sources': a generation names one section of one source
Focus g_pagesFocus;      // as the resources asked last (setFocus), and for which page
std::string g_pagesPage;
bool g_pagesShown = false;
bool g_launcherLost = false;
std::string g_launcherWhy;
CursorMode g_mode;
PageCursor g_pageCursor, g_parkedCursor;  // the shown source's, and the other's
WindowMotion g_windowMotion;
bool g_resuming = false;
std::atomic<bool> g_useWindowMotion{false};
Cursor g_cur;  // in real pixels of the game's client area (what the page and the picture are sized in)
struct Logical {
    int w = 0, h = 0;  // the game's client area in its own pixels (its mouse messages'); 0: not known yet
} g_logical;
float g_monitorScale = 1.0f;  // the display scaling of the monitor the game is on
StepSource g_steps;
// Aggregate diagnostics only. No positions, buttons or keys are logged.
std::vector<std::string> g_logLines;
std::string g_failWhy;

struct Locked {
    Locked() { AcquireSRWLockExclusive(&g_lock); }
    ~Locked() { ReleaseSRWLockExclusive(&g_lock); }
};

// The calling thread's DPI awareness for a while (window coordinates are given and taken in it).
struct DpiScope {
    DPI_AWARENESS_CONTEXT old = nullptr;
    explicit DpiScope(DPI_AWARENESS_CONTEXT ctx) { old = ctx ? SetThreadDpiAwarenessContext(ctx) : nullptr; }
    ~DpiScope() {
        if (old) SetThreadDpiAwarenessContext(old);
    }
    DpiScope(const DpiScope&) = delete;
    DpiScope& operator=(const DpiScope&) = delete;
};

// The display scaling of the monitor `w` is on (1 at 100%, 1.5 at 150%), whatever the game says of its DPI.
float monitorScale(HWND w) {
    UINT x = 96, y = 96;
    if (GetDpiForMonitor(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &x, &y) != S_OK || x < 48) return 1.0f;
    return static_cast<float>(x) / 96.0f;
}

void say(const std::string& s) {
    Locked l;
    if (g_logLines.size() < 64) g_logLines.push_back("nui: " + s);
}

// The in-game mode cannot go on (failed()): the first reason is kept; the thread ends at its next turn.
void fail(const std::string& why) {
    {
        Locked l;
        if (g_failWhy.empty()) g_failWhy = why;
    }
    g_failed.store(true, std::memory_order_release);
}

// ---- the hook (the game window's thread) ---------------------------------------------------------------
HHOOK g_hook = nullptr;
DWORD g_hookThread = 0;
bool g_heldKey[256] = {};    // keys that went down to the page (their up follows them)
bool g_heldButton[5] = {};   // the same for mouse buttons
std::atomic<bool> g_anyHeld{false};  // one of them, for our thread
ConsoleKeys g_consoleKeys;

// `state`: GetKeyState on the game window's thread (the keys as of the message), GetAsyncKeyState on ours, whose
// queue gets no input.
uint16_t modsNow(SHORT(WINAPI* state)(int) = GetKeyState) {
    uint16_t m = 0;
    if (state(VK_MENU) & 0x8000) m |= MODS_ALT;
    if (state(VK_CONTROL) & 0x8000) m |= MODS_CTRL;
    if ((state(VK_LWIN) | state(VK_RWIN)) & 0x8000) m |= MODS_META;
    if (state(VK_SHIFT) & 0x8000) m |= MODS_SHIFT;
    if (state(VK_LBUTTON) & 0x8000) m |= 1 << 8;
    if (state(VK_RBUTTON) & 0x8000) m |= 2 << 8;
    if (state(VK_MBUTTON) & 0x8000) m |= 4 << 8;
    if (state(VK_XBUTTON1) & 0x8000) m |= 8 << 8;
    if (state(VK_XBUTTON2) & 0x8000) m |= 16 << 8;
    return m;
}

// The character the key makes with the layout and Shift/AltGr now, for KeyboardEvent.key ('a' for Ctrl+A, as
// Chromium says). Flag 4: the keyboard's dead-key state is left alone (TranslateMessage makes the real text).
uint16_t keyChar(UINT vk, UINT scan) {
    BYTE st[256];
    if (!GetKeyboardState(st)) return 0;
    if (!(st[VK_MENU] & 0x80)) st[VK_CONTROL] = st[VK_LCONTROL] = st[VK_RCONTROL] = 0;
    wchar_t buf[4] = {};
    const int n = ToUnicodeEx(vk, scan, st, buf, 4, 4, GetKeyboardLayout(0));
    return n == 1 && buf[0] >= 0x20 ? static_cast<uint16_t>(buf[0]) : 0;
}

SRWLOCK g_sendLock = SRWLOCK_INIT;  // the ring takes one writer at a time: the game window's thread and ours

void send(const Event& e) {
    AcquireSRWLockExclusive(&g_sendLock);
    const int to = g_sendTo;
    uint8_t* ring = g_ring[to].load(std::memory_order_acquire);
    if (ring) push(ring, e);
    ReleaseSRWLockExclusive(&g_sendLock);
    if (!ring) return;
    if (HANDLE ev = g_ringEvent[to].load(std::memory_order_acquire)) SetEvent(ev);
}

// A mouse message's point, in the game window's client pixels.
POINT clientPoint(const MSG& m, HWND game) {
    POINT p{static_cast<short>(LOWORD(m.lParam)), static_cast<short>(HIWORD(m.lParam))};
    if (m.message == WM_MOUSEWHEEL || m.message == WM_MOUSEHWHEEL) ScreenToClient(game, &p);  // these are in screen pixels
    else if (m.hwnd && m.hwnd != game) MapWindowPoints(m.hwnd, game, &p, 1);
    return p;
}

void onRawInput(MSG& m, const Focus& f) {
    RAWINPUTHEADER hdr{};
    UINT size = sizeof hdr;
    if (GetRawInputData(reinterpret_cast<HRAWINPUT>(m.lParam), RID_HEADER, &hdr, &size, sizeof(RAWINPUTHEADER)) == static_cast<UINT>(-1))
        return;
    const bool mouse = hdr.dwType == RIM_TYPEMOUSE;
    if (mouse && f.cursor && GetForegroundWindow() == g_game.load(std::memory_order_relaxed)) {
        RAWINPUT ri{};
        size = sizeof ri;
        if (GetRawInputData(reinterpret_cast<HRAWINPUT>(m.lParam), RID_INPUT, &ri, &size, sizeof(RAWINPUTHEADER)) != static_cast<UINT>(-1) &&
            !(ri.data.mouse.usFlags & MOUSE_MOVE_ABSOLUTE)) {
            Event e;
            bool moved;
            {
                Locked l;
                g_mode.raw(g_cur, GetTickCount64(), ri.data.mouse.lLastX, ri.data.mouse.lLastY);
                moved = g_cur.step(ri.data.mouse.lLastX, ri.data.mouse.lLastY);
                if (moved) g_steps.raw(GetTickCount64());
                e.x = g_cur.x;
                e.y = g_cur.y;
            }
            if (moved) {
                e.kind = EV_MOVE;
                e.mods = modsNow();
                send(e);
            }
        }
    }
    const bool consume = consumeRaw(mouse, f, mouse && mouseblock::filteringMouse());
    if (consume) {
        DefWindowProcW(m.hwnd, WM_INPUT, m.wParam, m.lParam);  // the cleanup the window would have asked for
        m.message = WM_NULL;
    }
}

// Whether the calling thread is in Windows' own loop for the window's frame or a menu (see FrameLoop).
bool inModalLoop() {
    GUITHREADINFO gi{sizeof gi};
    return GetGUIThreadInfo(GetCurrentThreadId(), &gi) &&
           (gi.flags & (GUI_INMOVESIZE | GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE));
}

FrameLoop g_frameLoop;  // the game window's thread only

// Whether the mouse is over the game's window (one of ours over it lets the mouse through).
bool mouseOver(HWND game) {
    POINT p{};
    if (!GetCursorPos(&p)) return true;
    HWND at = WindowFromPoint(p);
    return at && GetAncestor(at, GA_ROOT) == GetAncestor(game, GA_ROOT);
}

// The releases the page would never get (nui_surface.h: keyLost, buttonLost). On the game window's thread.
// `all`: every one of them, for the page that is no longer the one shown.
void releaseLost(bool all = false) {
    if (!g_anyHeld.load(std::memory_order_relaxed)) return;
    HWND game = g_game.load(std::memory_order_relaxed);
    if (!game && !all) return;
    const bool front = !all && GetForegroundWindow() == game;
    const bool over = front && mouseOver(game);
    if (front && over) return;
    Event e;
    e.mods = modsNow(GetAsyncKeyState);
    for (UINT vk = 0; vk < 256; ++vk) {
        if (!keyLost(g_heldKey[vk], front)) continue;
        const UINT scan = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX);
        e.kind = EV_KEY_UP;
        e.a = keyBits(vk, static_cast<LPARAM>((scan & 0xFF) << 16 | (scan & 0xFF00 ? 1u << 24 : 0u)));
        send(e);
        g_heldKey[vk] = false;
    }
    // GetAsyncKeyState has the mouse's own buttons, the messages the ones they stand for.
    const bool swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
    const int vks[5] = {swapped ? VK_RBUTTON : VK_LBUTTON, swapped ? VK_LBUTTON : VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2};
    for (uint8_t b = 0; b < 5; ++b) {
        if (!(all && g_heldButton[b]) && !buttonLost(g_heldButton[b], front, (GetAsyncKeyState(vks[b]) & 0x8000) != 0, over)) continue;
        e.kind = EV_BUTTON_UP;
        e.a = b;
        {
            Locked l;
            e.x = g_cur.x;
            e.y = g_cur.y;
        }
        send(e);
        g_heldButton[b] = false;
    }
}

void noteHeld() {
    bool any = false;
    for (bool h : g_heldKey) any = any || h;
    for (bool h : g_heldButton) any = any || h;
    g_anyHeld.store(any, std::memory_order_relaxed);
}

// The input goes to the source shown now. On the game window's thread, before each message is looked at: what the
// last source has down comes up there first.
void followActive() {
    const int to = g_active.load(std::memory_order_acquire);
    if (to == g_sendTo) return;  // only this thread writes it
    releaseLost(true);
    AcquireSRWLockExclusive(&g_sendLock);
    g_sendTo = to;
    ReleaseSRWLockExclusive(&g_sendLock);
}

void onMessage(MSG& m) {
    // The focus and whose it is, of the same moment: showLauncher() changes the source between the old focus and the new
    // one, so a source that is still the same after the focus was read is that focus's. A key typed in the launcher never
    // goes to a page of a resource.
    Focus f;
    do {
        followActive();
        f = Focus{g_kb.load(std::memory_order_acquire), g_cursorFocus.load(std::memory_order_acquire),
                  g_keep.load(std::memory_order_acquire)};
    } while (g_active.load(std::memory_order_acquire) != g_sendTo);
    if (f.kb && isKeyMsg(m.message) && g_sendTo == static_cast<int>(Source::Launcher) &&
        static_cast<int>(m.wParam) == g_closeKey.load(std::memory_order_relaxed)) {
        // Never the page's: it closes also when the page hangs. Held down since it opened the page, it does nothing.
        const bool down = m.message == WM_KEYDOWN || m.message == WM_SYSKEYDOWN;
        if (down && !(m.lParam & (1LL << 30))) g_closePressed.store(true, std::memory_order_release);
        m.message = WM_NULL;
        return;
    }
    const bool input = isMouseMsg(m.message) || isKeyMsg(m.message) || isCharMsg(m.message);
    if (g_frameLoop.owns(m.message, m.wParam, input && inModalLoop())) {
        // A button or key the page saw go down still comes up there; the message itself stays Windows'.
        const bool pageUp = (isButtonUp(m.message) && g_heldButton[buttonOf(m.message, m.wParam)]) ||
                            ((m.message == WM_KEYUP || m.message == WM_SYSKEYUP) && g_heldKey[m.wParam & 0xFF]);
        if (!pageUp) return;
        if (isKeyMsg(m.message)) {
            Event e;
            e.kind = EV_KEY_UP;
            e.mods = modsNow();
            e.a = keyBits(m.wParam, m.lParam);
            send(e);
            g_heldKey[m.wParam & 0xFF] = false;
        } else {
            Event e;
            e.kind = EV_BUTTON_UP;
            e.mods = modsNow();
            e.a = buttonOf(m.message, m.wParam);
            {
                Locked l;
                e.x = g_cur.x;
                e.y = g_cur.y;
            }
            send(e);
            g_heldButton[e.a] = false;
        }
        return;
    }
    if (m.message == WM_INPUT) {
        if (f.kb || f.cursor) onRawInput(m, f);
        return;
    }
    if (isKeyMsg(m.message)) {
        const UINT vk = static_cast<UINT>(m.wParam) & 0xFF;
        if (g_sendTo == static_cast<int>(Source::Pages) && (m.message == WM_KEYDOWN || m.message == WM_KEYUP) &&
            pageMenuKey(f, vk, g_pageMenuKey.load(std::memory_order_relaxed)) && !g_heldKey[vk] &&
            m.hwnd && m.hwnd == g_game.load(std::memory_order_relaxed) && m.hwnd == GetForegroundWindow()) {
            if (m.message == WM_KEYDOWN && !(m.lParam & (1LL << 30)))
                g_pageMenuPressed.store(true, std::memory_order_release);
            m.message = WM_NULL;
            return;
        }
        const Route r = route(m.message, m.wParam, f, g_heldKey[vk]);
        const bool down = m.message == WM_KEYDOWN || m.message == WM_SYSKEYDOWN;
        if (r == Route::Pass) {
            // Only the foreground game's own messages. Never consume a game key
            // or count one that was routed to a page (including its release).
            if (!f.kb && m.hwnd && m.hwnd == g_game.load(std::memory_order_relaxed) &&
                m.hwnd == GetForegroundWindow() && keyheld::movementIndex(vk) >= 0) {
                Locked l;
                g_movement.event(vk, down, down && (m.lParam & (1LL << 30)), m.time);
            }
            const int consoleKey = g_consoleKey.load(std::memory_order_relaxed);
            if (g_consoleKeys.take(m.message, m.wParam, m.lParam, static_cast<UINT>(consoleKey),
                                   g_consoleOpen.load(std::memory_order_relaxed))) {
                static bool said = false;
                if (!said && static_cast<int>(vk) == consoleKey) {
                    said = true;
                    say("the console's key is kept from the game window's messages");
                }
                m.message = WM_NULL;
            }
            return;
        }
        Event e;
        e.kind = down ? EV_KEY_DOWN : EV_KEY_UP;
        e.mods = modsNow();
        e.a = keyBits(m.wParam, m.lParam);
        e.x = keyChar(vk, (e.a >> 8) & 0xFF);
        send(e);
        g_heldKey[vk] = down;
        if (r == Route::Take) {
            // Its WM_CHAR comes through here next (the character branch below sends it to the page): TranslateMessage posts it,
            // with the keyboard layout's dead keys and AltGr. No character is made up here: that sent each one twice.
            if (down && m.message == WM_KEYDOWN) TranslateMessage(&m);
            m.message = WM_NULL;
        }
        return;
    }
    if (isCharMsg(m.message)) {
        const Route r = route(m.message, m.wParam, f, false);
        if (r == Route::Take) {
            Event e;
            e.kind = EV_CHAR;
            e.mods = modsNow();
            e.a = static_cast<uint32_t>(m.wParam) & 0xFFFF;
            send(e);
        }
        if (r != Route::Pass) m.message = WM_NULL;
        return;
    }
    if (!isMouseMsg(m.message)) return;
    const bool up = isButtonUp(m.message);
    const uint8_t button = (isButtonDown(m.message) || up) ? buttonOf(m.message, m.wParam) : 0;
    const bool heldUp = up && g_heldButton[button];
    if (!f.cursor && !heldUp) return;
    HWND game = g_game.load(std::memory_order_relaxed);
    if (!game || (!heldUp && GetForegroundWindow() != game)) return;
    Event e;
    e.mods = modsNow();
    // A click can precede the surface thread's next visibility sample.
    CURSORINFO ci{sizeof ci};
    const bool visibleClick = f.cursor && m.message != WM_MOUSEMOVE && GetForegroundWindow() == game &&
        GetCursorInfo(&ci) && (ci.flags & CURSOR_SHOWING) && ci.hCursor;
    bool windowMoved = false;
    {
        Locked l;
        if (visibleClick && g_cursorMode.load(std::memory_order_relaxed) == 0) {
            const POINT p = scalePoint(clientPoint(m, game), g_logical.w, g_logical.h, g_cur.w, g_cur.h);
            g_mode.observePointer(g_cur, p.x, p.y);
            if (!g_mode.update(g_cur, 0, true, false)) {
                g_relative.store(false, std::memory_order_relaxed);
                g_drawCursor.store(false, std::memory_order_relaxed);
            }
        }
        if (m.message == WM_MOUSEMOVE || !g_relative.load(std::memory_order_relaxed)) {
            // The message's pixels are the game window's own: carried to real ones (Windows' display scaling).
            const POINT p = scalePoint(clientPoint(m, game), g_logical.w, g_logical.h, g_cur.w, g_cur.h);
            g_cur.absolute(p.x, p.y);
            if (m.message == WM_MOUSEMOVE)
                windowMoved = g_windowMotion.move(g_cur, p.x, p.y,
                    g_useWindowMotion.load(std::memory_order_relaxed) && g_steps.hookCounts(GetTickCount64()));
        }
        e.x = g_cur.x;
        e.y = g_cur.y;
    }
    if (m.message == WM_MOUSEMOVE) {
        if (!windowMoved && g_relative.load(std::memory_order_relaxed)) {
            if (f.cursor) m.message = WM_NULL;
            return;  // the raw steps move it
        }
        e.kind = EV_MOVE;
    } else if (m.message == WM_MOUSEWHEEL || m.message == WM_MOUSEHWHEEL) {
        e.kind = EV_WHEEL;
        e.flags = m.message == WM_MOUSEHWHEEL ? 1 : 0;
        e.a = static_cast<uint32_t>(static_cast<int32_t>(GET_WHEEL_DELTA_WPARAM(m.wParam)));
    } else {
        e.kind = up ? EV_BUTTON_UP : EV_BUTTON_DOWN;
        e.a = button;
        g_heldButton[button] = !up;
    }
    send(e);
    if (f.cursor) m.message = WM_NULL;
}

// Whether Windows' cursor is to be the page's now.
bool wantSystemCursor(HWND game) {
    return !g_stop.load(std::memory_order_relaxed) && !g_failed.load(std::memory_order_relaxed) && game &&
           g_cursorFocus.load(std::memory_order_relaxed) && g_want.load(std::memory_order_relaxed) &&
           g_cursorMode.load(std::memory_order_relaxed) == 0 && GetForegroundWindow() == game;
}

// On the game window's thread, the only one that can show or hide its cursor.
void syncSystemCursor(const MSG& m) {
    HWND game = g_game.load(std::memory_order_relaxed);
    const bool want = wantSystemCursor(game);
    if (want != syscursor::held()) {
        int x, y;
        {
            Locked l;
            x = g_cur.x;
            y = g_cur.y;
        }
        syscursor::sync(want, game, x, y);
    } else if (want && m.message == WM_MOUSEMOVE) {
        syscursor::refresh();
    }
}

LRESULT CALLBACK getMessageHook(int code, WPARAM wp, LPARAM lp) {
    g_inHook.fetch_add(1, std::memory_order_acq_rel);
    if (code == HC_ACTION && wp == PM_REMOVE) syncSystemCursor(*reinterpret_cast<const MSG*>(lp));
    if (code == HC_ACTION && wp == PM_REMOVE && !g_stop.load(std::memory_order_relaxed)) {
        MSG& m = *reinterpret_cast<MSG*>(lp);
        const bool may = isKeyMsg(m.message) || isMouseMsg(m.message) || g_anyHeld.load(std::memory_order_relaxed);
        releaseLost();
        onMessage(m);
        if (may) noteHeld();
    }
    const LRESULT r = CallNextHookEx(nullptr, code, wp, lp);
    g_inHook.fetch_sub(1, std::memory_order_acq_rel);
    return r;
}

// ---- the mouse steps where the game's window gets no WM_INPUT (our thread) -------------------------------------
HHOOK g_mouseHook = nullptr;  // our thread only

// Called on our thread, before Windows moves its cursor: `pt` is where the mouse wants to go, unclipped, and
// GetCursorPos is still where it was, so their difference is the step whether the game pins the cursor or not.
LRESULT CALLBACK mouseHook(int code, WPARAM wp, LPARAM lp) {
    if (code == HC_ACTION && wp == WM_MOUSEMOVE && g_relative.load(std::memory_order_relaxed) &&
        g_cursorFocus.load(std::memory_order_relaxed)) {
        const POINT to = reinterpret_cast<const MSLLHOOKSTRUCT*>(lp)->pt;
        // pt is in real pixels whatever the process says of its DPI: the cursor is asked for in the same.
        const DPI_AWARENESS_CONTEXT dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        POINT from{};
        const bool known = GetCursorPos(&from) != 0;
        if (dpi) SetThreadDpiAwarenessContext(dpi);
        DWORD pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &pid);
        if (known && pid == GetCurrentProcessId()) {
            Event e;
            bool moved = false, first = false;
            {
                Locked l;
                if (g_steps.hookCounts(GetTickCount64())) moved = g_cur.step(to.x - from.x, to.y - from.y);
                if (moved) g_mode.usedFallback = true;
                e.x = g_cur.x;
                e.y = g_cur.y;
            }
            static bool said = false;
            if (moved && !said) said = first = true;
            if (moved) {
                e.kind = EV_MOVE;
                e.mods = modsNow(GetAsyncKeyState);
                send(e);
            }
            if (first) say("in-game pages: the game's window gets no raw mouse: the page's cursor follows a mouse hook");
        }
    }
    return CallNextHookEx(nullptr, code, wp, lp);
}

// The hook is there only while our cursor is the page's: every mouse move of the PC waits for it.
void setMouseHook(bool on) {
    static uint64_t retryAt = 0;
    if (!on) {
        g_useWindowMotion.store(false, std::memory_order_relaxed);
        retryAt = 0;
    }
    if (on == (g_mouseHook != nullptr)) return;
    if (on && GetTickCount64() < retryAt) return;
    if (!on) {
        UnhookWindowsHookEx(g_mouseHook);
        g_mouseHook = nullptr;
        return;
    }
    // The exe's module, not ours: Windows would hold a reference to ours (see hookGame). A low-level hook is called
    // on the thread that set it, so the module is never loaded anywhere.
    g_mouseHook = SetWindowsHookExW(WH_MOUSE_LL, mouseHook, GetModuleHandleW(nullptr), 0);
    const DWORD error = g_mouseHook ? 0 : GetLastError();
    const bool failedBefore = g_useWindowMotion.exchange(!g_mouseHook);
    if (!g_mouseHook) {
        retryAt = GetTickCount64() + 2000;
        if (!failedBefore)
            say("in-game pages: no mouse hook (error " + std::to_string(error) +
                "), using window movement. USER objects=" + std::to_string(GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS)));
    } else if (failedBefore) {
        say("in-game pages: mouse hook recovered");
    }
}

HMODULE selfModule() {
    HMODULE m = nullptr;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                       reinterpret_cast<LPCWSTR>(&getMessageHook), &m);
    return m;
}

void unhook() {
    if (!g_hook) return;
    // The game's cursor back first, on its own thread. One that takes no messages now gets it from syscursor::restore().
    if (syscursor::held()) {
        g_want.store(false, std::memory_order_relaxed);
        PostThreadMessageW(g_hookThread, WM_NULL, 0, 0);
        for (int i = 0; i < 100 && syscursor::held(); ++i) Sleep(1);
    }
    UnhookWindowsHookEx(g_hook);
    g_hook = nullptr;
    g_hookThread = 0;
    for (int i = 0; i < 200 && g_inHook.load(std::memory_order_acquire) > 0; ++i) Sleep(1);
}

// Hooks the thread of the game's window (again when the game makes a new window on another thread).
void hookGame(HWND game) {
    const DWORD tid = GetWindowThreadProcessId(game, nullptr);
    if (!tid || tid == g_hookThread) return;
    unhook();
    // No module: the thread is this process's and so is the hook procedure. Naming our module would make Windows
    // hold a reference to it, so when the host reloads its plugins the old client never unloads (no
    // DLL_PROCESS_DETACH): two copies would stay connected to the server and keep taking turns.
    g_hook = SetWindowsHookExW(WH_GETMESSAGE, getMessageHook, nullptr, tid);
    if (g_hook) {
        g_hookThread = tid;
        say("in-game pages: the game window's input goes to the page while it has the focus");
    } else {
        fail("cannot hook the game window's input (error " + std::to_string(GetLastError()) + ")");
    }
}

// ---- the picture (our thread) -------------------------------------------------------------------------------
const wchar_t* const kClass = L"VimpNuiSurface";
const wchar_t* const kCursorClass = L"VimpNuiCursor";
constexpr int kCursorSize = 32;
constexpr uint64_t kHandOverMs = 150;

LRESULT CALLBACK wndProc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NCHITTEST) return HTTRANSPARENT;
    if (msg == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    return DefWindowProcW(h, msg, wp, lp);
}

struct Shown {
    HANDLE map = nullptr, frameEvent = nullptr;
    uint8_t* header = nullptr;
    HDC dc[3] = {};
    HBITMAP bmp[3] = {};
    HGDIOBJ old[3] = {};
    uint32_t w = 0, h = 0, gen = 0, front = 2;
    bool needFull = true;
    MissingSurface missing;
    // The page without the rectangle shown in a texture of the game (page_texture.h): a copy, as the slots are the
    // helper's. Made when it is first needed.
    HDC cutDc = nullptr;
    HBITMAP cutBmp = nullptr;
    HGDIOBJ cutOld = nullptr;
    uint8_t* cutBits = nullptr;
    uint32_t holeEpoch = 0;

    const uint8_t* bits(uint32_t slot) const {
        DIBSECTION d{};
        return slot < 3 && bmp[slot] && GetObjectW(bmp[slot], sizeof d, &d) ? static_cast<const uint8_t*>(d.dsBm.bmBits) : nullptr;
    }
    // The picture of `slot` with the `n` holes cleared, its rectangle `d` made new. Null: no memory for it.
    HDC cut(uint32_t slot, const Rect& d, const Rect* holes, int count) {
        if (!cutDc) {
            BITMAPINFO bi{};
            bi.bmiHeader.biSize = sizeof bi.bmiHeader;
            bi.bmiHeader.biWidth = static_cast<LONG>(w);
            bi.bmiHeader.biHeight = -static_cast<LONG>(h);
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            void* p = nullptr;
            cutDc = CreateCompatibleDC(nullptr);
            cutBmp = CreateDIBSection(cutDc, &bi, DIB_RGB_COLORS, &p, nullptr, 0);
            cutBits = static_cast<uint8_t*>(p);
            if (cutBmp) cutOld = SelectObject(cutDc, cutBmp);
        }
        const uint8_t* from = bits(slot);
        if (!cutBits || !from) return nullptr;
        GdiFlush();
        const size_t stride = static_cast<size_t>(w) * 4, at = static_cast<size_t>(d.left) * 4, n = static_cast<size_t>(d.right - d.left) * 4;
        for (int32_t y = d.top; y < d.bottom; ++y) std::memcpy(cutBits + static_cast<size_t>(y) * stride + at, from + static_cast<size_t>(y) * stride + at, n);
        for (int i = 0; i < count; ++i) pagetex::punch(cutBits + static_cast<size_t>(d.top) * stride + at, stride, d, holes[i]);
        return cutDc;
    }
    void closeCut() {
        if (cutDc) {
            if (cutOld) SelectObject(cutDc, cutOld);
            DeleteDC(cutDc);
        }
        if (cutBmp) DeleteObject(cutBmp);
        cutDc = nullptr;
        cutBmp = nullptr;
        cutOld = nullptr;
        cutBits = nullptr;
    }

    void close() {
        closeCut();
        for (int i = 0; i < 3; ++i) {
            if (dc[i]) {
                SelectObject(dc[i], old[i]);
                DeleteDC(dc[i]);
            }
            if (bmp[i]) DeleteObject(bmp[i]);
            dc[i] = nullptr;
            bmp[i] = nullptr;
        }
        if (header) UnmapViewOfFile(header);
        if (map) CloseHandle(map);
        if (frameEvent) CloseHandle(frameEvent);
        header = nullptr;
        map = frameEvent = nullptr;
        w = h = 0;
    }

    // The picture cannot be shown: the launcher's page alone goes, or the in-game mode with the resources' pages.
    static void give(const Pending& p, const std::string& why) {
        if (!dropLauncher(p.gen, why)) fail(why);
    }

    bool open(const Pending& p, uint64_t now) {
        std::wstring name(p.section.begin(), p.section.end()), ev(p.frameEvent.begin(), p.frameEvent.end());
        const HANDLE fresh = OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, name.c_str());
        if (!fresh) {
            const DWORD error = GetLastError();
            if (!missing.retry(error == ERROR_FILE_NOT_FOUND, now)) {
                missing.mapped();
                give(p, "cannot open " + p.section + " (error " + std::to_string(error) + ")");
            }
            return false;
        }
        close();
        map = fresh;
        header = static_cast<uint8_t*>(MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, kHeaderBytes));
        uint32_t magic = 0, ww = 0, hh = 0;
        if (header) {
            std::memcpy(&magic, header + kOffMagic, 4);
            std::memcpy(&ww, header + kOffWidth, 4);
            std::memcpy(&hh, header + kOffHeight, 4);
        }
        if (!header || magic != kSurfaceMagic || ww != p.w || hh != p.h || !ww || !hh) {
            give(p, p.section + " is not a page picture of the size announced");
            close();
            return false;
        }
        w = ww;
        h = hh;
        frameEvent = OpenEventW(SYNCHRONIZE, FALSE, ev.c_str());
        BITMAPINFO bi{};
        bi.bmiHeader.biSize = sizeof bi.bmiHeader;
        bi.bmiHeader.biWidth = static_cast<LONG>(w);
        bi.bmiHeader.biHeight = -static_cast<LONG>(h);  // top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        for (uint32_t i = 0; i < 3; ++i) {
            void* bits = nullptr;
            bmp[i] = CreateDIBSection(nullptr, &bi, DIB_RGB_COLORS, &bits, map, static_cast<DWORD>(slotOffset(i, w, h)));
            dc[i] = CreateCompatibleDC(nullptr);
            if (!bmp[i] || !dc[i]) {
                give(p, "cannot make the picture's bitmaps (" + std::to_string(w) + "x" + std::to_string(h) + ")");
                close();
                return false;
            }
            old[i] = SelectObject(dc[i], bmp[i]);
        }
        front = 2;
        needFull = true;
        holeEpoch = pagetex::epoch() - 1;  // the whole picture, also to the textures of the game that show a piece of it
        gen = p.gen;
        missing.mapped();
        return true;
    }

    std::atomic<uint32_t>& middle() { return *reinterpret_cast<std::atomic<uint32_t>*>(header + kOffMiddle); }
    Rect dirty(uint32_t slot) const {
        Rect r;
        std::memcpy(&r, header + kOffDirty + slot * 16, 16);
        return r;
    }
};

// Right above the game in the window order (above everything when the game itself is topmost), without
// activating anything. A program in front of the game stays in front of the pages too.
void stack(HWND me, HWND game) {
    const UINT f = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if (GetWindowLongW(game, GWL_EXSTYLE) & WS_EX_TOPMOST) {
        SetWindowPos(me, HWND_TOPMOST, 0, 0, 0, 0, f);
        return;
    }
    if (GetWindowLongW(me, GWL_EXSTYLE) & WS_EX_TOPMOST) SetWindowPos(me, HWND_NOTOPMOST, 0, 0, 0, 0, f);
    HWND above = GetWindow(game, GW_HWNDPREV);
    if (above == me) return;
    if (above && (GetWindowLongW(above, GWL_EXSTYLE) & WS_EX_TOPMOST)) above = nullptr;  // the game tops its band
    SetWindowPos(me, above ? above : HWND_TOP, 0, 0, 0, 0, f);
}

HWND makeWindow(const wchar_t* cls, HINSTANCE inst) {
    return CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, cls, L"VI:MP pages",
                           WS_POPUP, 0, 0, 1, 1, nullptr, nullptr, inst, nullptr);
}

// The file a session leaves in the client's data folder (datadir.h) while drawing in the game's frame is new to this PC: deleted once it is
// confirmed (kConfirmDraws frames) or given up cleanly. Still there at the next start: that session crashed, froze or
// was killed during the trial. The next one tries again; after nuiframe::kFailedTrials in a row the pages go to the
// overlay window until the file is deleted.
std::wstring trialMark() {
    return datadir::of(selfModule()) + L"vimp-nui-frame-trial.txt";
}
// This run of the game: its process and when it started (process numbers come back).
std::string markId() {
    FILETIME made{}, ended{}, kernel{}, user{};
    GetProcessTimes(GetCurrentProcess(), &made, &ended, &kernel, &user);
    return "Session " + std::to_string(GetCurrentProcessId()) + "-" + std::to_string(made.dwHighDateTime) + "-" + std::to_string(made.dwLowDateTime) + ".";
}
std::string narrow(const std::wstring& w) {
    std::string s;
    for (wchar_t c : w) s += c < 128 ? static_cast<char>(c) : '?';
    return s;
}
// The trials in a row that ended without an answer, by the mark at `path`: 0 without one. A mark of this same game
// (ViceHook loaded vimp.asi again while the trial went on) does not count its own trial.
uint32_t failedTrials(const std::wstring& path) {
    HANDLE f = CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING, 0, nullptr);
    if (f == INVALID_HANDLE_VALUE) return GetFileAttributesW(path.c_str()) == INVALID_FILE_ATTRIBUTES ? 0 : nuiframe::kFailedTrials;
    char b[1024] = {};
    DWORD got = 0;
    ReadFile(f, b, sizeof b - 1, &got, nullptr);
    CloseHandle(f);
    const uint32_t n = nuiframe::trialsIn(b);
    return std::strstr(b, markId().c_str()) ? n - 1 : n;
}
wchar_t g_markPath[MAX_PATH] = {};  // the mark this session wrote, for ending(), which must not allocate
void writeMark(const std::wstring& path, uint32_t trials) {
    wcsncpy_s(g_markPath, path.c_str(), _TRUNCATE);
    HANDLE f = CreateFileW(path.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (f == INVALID_HANDLE_VALUE) return;
    const std::string text = "VI:MP was trying to draw resource pages in the game's frame. If this file is still here\r\n"
                        "when the game starts, that session ended during the trial. After " + std::to_string(nuiframe::kFailedTrials) + " such sessions in a row, pages are\r\n"
                        "shown in a window over the game instead. Delete it to try the frame drawing again.\r\n" +
                        nuiframe::kTrialsLine + std::to_string(trials) + "\r\n" + markId() + "\r\n";
    DWORD wrote = 0;
    WriteFile(f, text.data(), static_cast<DWORD>(text.size()), &wrote, nullptr);
    CloseHandle(f);
}

DWORD WINAPI surfaceMain(void*) {
    // Real pixels on this thread, whatever the game says of its DPI: the game's client area and its place on the
    // screen are asked for in them (Windows scales them for a game that is not per-monitor aware), the overlay's
    // windows are made per-monitor aware and placed in them, as the page and its picture are sized in them.
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    HINSTANCE inst = selfModule();
    WNDCLASSEXW wc{sizeof wc};
    wc.lpfnWndProc = wndProc;
    wc.hInstance = inst;
    wc.lpszClassName = kClass;
    RegisterClassExW(&wc);
    wc.lpszClassName = kCursorClass;
    RegisterClassExW(&wc);
    // The overlay's windows are made in both modes (hidden): the overlay is the frame drawing's fallback.
    HWND me = makeWindow(kClass, inst);
    HWND cur = makeWindow(kCursorClass, inst);
    const bool overlayBroken = !me || !cur;
    const std::string overlayWhy = "cannot make the pages' window (error " + std::to_string(GetLastError()) + ")";

    // Where the pages are drawn (nui_frame.h: Fallback).
    nuiframe::Fallback fb;
    const std::wstring mark = trialMark();
    {
        std::string why;
        const bool wantFrame = g_drawInFrame.load(std::memory_order_relaxed);
        const uint32_t failed = failedTrials(mark);
        fb.mode = nuiframe::initialMode(wantFrame, failed, why);
        if (fb.mode == nuiframe::Draw::Overlay && wantFrame)
            say("in-game pages: " + why + " (" + narrow(mark) + " is there: delete it to try again); the pages are shown in a window over the game");
        if (fb.mode == nuiframe::Draw::Frame) {
            if (failed)
                say("in-game pages: the last session ended while it tried drawing in the game's frame (" + std::to_string(failed) +
                    " in a row): trying again");
            writeMark(mark, failed + 1);
            if (nuiframe::install(why)) {
                say("in-game pages: the game's Present is hooked; pages are drawn into the game's frame");
                say(nuiframe::takeOverlay() ? "in-game pages: so is the interface (F8, the HUD, the chat)"
                                            : "in-game pages: this ViceHook.dll keeps the interface in its own window: recordings of the game do not have it");
            } else {
                DeleteFileW(mark.c_str());
                say("in-game pages: cannot draw in the game's frame (" + why + "); the pages are shown in a window over the game");
                fb.mode = nuiframe::Draw::Overlay;
            }
        }
        // A capture may have installed the hooks before the first page. If the pages have to use the
        // overlay, retire those hooks before publishing a visible surface to the renderer.
        if (fb.mode == nuiframe::Draw::Overlay && (nuiframe::active() || nuiframe::failed(why))) {
            uint32_t gen = 0, front = 0;
            nuiframe::disable(gen, front);
        }
    }
    if (fb.mode == nuiframe::Draw::Overlay && overlayBroken) fail(overlayWhy);
    bool confirmed = false;

    // The cursor's picture, drawn once.
    BITMAPINFO bi{};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = kCursorSize;
    bi.bmiHeader.biHeight = -kCursorSize;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    void* curBits = nullptr;
    HBITMAP curBmp = CreateDIBSection(nullptr, &bi, DIB_RGB_COLORS, &curBits, nullptr, 0);
    HDC curDc = CreateCompatibleDC(nullptr);
    HGDIOBJ curOld = curBmp && curDc ? SelectObject(curDc, curBmp) : nullptr;
    if (curBits) drawArrow(static_cast<uint32_t*>(curBits), kCursorSize, kCursorSize);

    Shown s;
    bool visible = false, curVisible = false;
    POINT lastPos{INT_MIN, INT_MIN}, lastCur{INT_MIN, INT_MIN};
    uint64_t nextLook = 0, nextStack = 0, nextMode = 0;
    bool wasCursor = false, wasActive = false;
    uint64_t cursorSince = 0, nextWake = 0, nextHeld = 0;  // the page may have the cursor since then; the next message to the game
    int unseen = 0;                          // looks in a row that found Windows' cursor hidden
    BLENDFUNCTION blend{AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};

    while (!g_stop.load(std::memory_order_acquire) && !g_failed.load(std::memory_order_acquire)) {
        const uint64_t now = GetTickCount64();
        const bool frameMode = fb.mode == nuiframe::Draw::Frame;
        // The game's window (it can make a new one), and the hook on its thread.
        HWND game = g_game.load(std::memory_order_relaxed);
        if (now >= nextLook || !game || !IsWindow(game)) {
            nextLook = now + 1000;
            HWND found = gamewindow::find();
            if (found) {
                game = found;
                g_game.store(found, std::memory_order_relaxed);
                hookGame(found);
            }
        }
        // A new picture section (the overlay opens its own view; the frame drawing opens one on the render thread).
        Pending p;
        uint32_t announced = 0;
        const bool launcher = launcherShown();
        {
            Locked l;
            announced = g_pending.gen;
            if (!frameMode && g_pending.gen != s.gen) p = g_pending;
        }
        if (p.gen && p.gen != s.gen) {
            if (s.open(p, now)) {
                {
                    Locked l;
                    for (const SourceState& src : g_source)
                        if (src.picture.gen == p.gen) s.front = src.front;  // carry on from the slot it was left with
                }
                say("in-game pages: showing " + p.section + " (" + std::to_string(p.w) + "x" + std::to_string(p.h) + ") in a window over the game");
            }
        }
        RECT cr{};
        const bool gameThere = game && IsWindowVisible(game) && !IsIconic(game) && GetClientRect(game, &cr);
        const bool want = g_shown.load(std::memory_order_relaxed) && announced && gameThere;
        g_want.store(want, std::memory_order_relaxed);
        POINT pos{0, 0};
        if (gameThere) {
            ClientToScreen(game, &pos);
            // The same area in the game window's own pixels, those of its mouse messages.
            RECT lr{};
            bool haveLogical = false;
            {
                DpiScope own(GetWindowDpiAwarenessContext(game));
                haveLogical = GetClientRect(game, &lr) != 0;
            }
            Locked l;
            g_cur.size(cr.right - cr.left, cr.bottom - cr.top);
            g_logical.w = haveLogical ? lr.right - lr.left : 0;
            g_logical.h = haveLogical ? lr.bottom - lr.top : 0;
            g_monitorScale = monitorScale(game);
        }
        // The page's cursor: Windows' own when the game shows it, else ours, moved by the raw mouse.
        const bool cursorFocus = g_cursorFocus.load(std::memory_order_relaxed);
        const bool front = want && cursorFocus && GetForegroundWindow() == game;
        if (!front) cursorSince = 0;
        else if (!cursorSince) cursorSince = now;
        // The game's thread hands Windows' cursor over at its next message: one is sent for that. Until it does, and for
        // no longer than kHandOverMs, no arrow of ours shows up in between.
        if (game && wantSystemCursor(game) != syscursor::held() && now >= nextWake) {
            nextWake = now + 100;
            PostMessageW(game, WM_NULL, 0, 0);
        }
        // The same for a key or button of the page let go where the game does not see it (releaseLost).
        if (game && g_anyHeld.load(std::memory_order_relaxed) && now >= nextHeld && !(GetForegroundWindow() == game && mouseOver(game))) {
            nextHeld = now + 50;
            PostMessageW(game, WM_NULL, 0, 0);
        }
        const bool handingOver = front && g_cursorMode.load(std::memory_order_relaxed) == 0 && !syscursor::held() &&
                                 now - cursorSince < kHandOverMs;
        const bool active = front && !handingOver;
        if (!active && wasActive) {
            Locked l;
            g_windowMotion = {};
            g_mode.background();
            g_steps = {};
        }
        if (active && (!wasActive || now >= nextMode)) {
            nextMode = now + 16;
            CURSORINFO ci{sizeof ci};
            const bool seen = GetCursorInfo(&ci) && (ci.flags & CURSOR_SHOWING) && ci.hCursor;
            unseen = seen ? 0 : unseen + 1;
            const bool osShown = seen || (syscursor::held() && unseen < 4);  // the game may hide it for a moment
            POINT pt = ci.ptScreenPos;
            const bool havePoint = seen && ScreenToClient(game, &pt);
            bool rel, pinned, fallback;
            const bool previous = g_relative.load(std::memory_order_relaxed);
            {
                Locked l;
                if (havePoint) g_mode.observePointer(g_cur, pt.x, pt.y);
                rel = g_mode.update(g_cur, g_cursorMode.load(std::memory_order_relaxed), osShown, !wasCursor && !g_resuming);
                if (!rel && havePoint && (previous || !wasActive)) g_cur.absolute(pt.x, pt.y);
                g_resuming = false;
                pinned = g_mode.pinned;
                fallback = g_mode.usedFallback;
                g_relative.store(rel, std::memory_order_relaxed);
            }
            if (rel != previous || !wasActive) {
                if (rel && fallback) say("in-game pages: resumed page cursor with mouse fallback");
                else if (rel && pinned) say("in-game pages: cursor pinned at centre, using raw mouse");
                else say(rel ? "in-game pages: the game hides the mouse: the page's cursor follows the raw mouse"
                             : "in-game pages: the page follows Windows' cursor");
            }
        }
        if (!handingOver) wasCursor = cursorFocus;
        wasActive = active;
        const bool ours = active && g_relative.load(std::memory_order_relaxed);
        g_drawCursor.store(ours, std::memory_order_relaxed);
        setMouseHook(ours);

        if (frameMode) {
            // The game's renderer draws the pages; this thread only watches it.
            nuiframe::Fallback::In in;
            in.now = now;
            in.want = want;
            in.lastReady = nuiframe::lastReady();
            std::string why;
            in.frameFailed = nuiframe::failed(why);
            in.overlayFailed = overlayBroken;
            if (fb.step(in, why)) {
                uint32_t gen = 0, front = 0;
                nuiframe::disable(gen, front);
                if (gen) noteFront(gen, front);
                DeleteFileW(mark.c_str());  // given up cleanly: not a crash
                say("in-game pages: drawing in the game's frame stopped (" + why + "); the pages are shown in a window over the game");
                s.gen = 0;  // the overlay opens the section now
                if (overlayBroken) fail(overlayWhy);
            } else if (!confirmed && nuiframe::draws() >= nuiframe::kConfirmDraws) {
                confirmed = true;
                DeleteFileW(mark.c_str());
                say("in-game pages: drawing in the game's frame works (" + std::to_string(nuiframe::kConfirmDraws) + " frames with a page)");
            }
        } else if (!want || !s.header || !currentSurface(announced, s.gen)) {
            if (visible) ShowWindow(me, SW_HIDE), visible = false, s.needFull = true;
            if (curVisible) ShowWindow(cur, SW_HIDE), curVisible = false;
        } else {
            int slot = take(s.middle(), s.front);
            if (slot >= 0) noteFront(s.gen, s.front);
            if (const uint32_t e = pagetex::epoch(); e != s.holeEpoch) {
                s.holeEpoch = e;
                s.needFull = true;
                s.closeCut();
            }
            if (slot < 0 && (s.needFull || pos.x != lastPos.x || pos.y != lastPos.y)) slot = static_cast<int>(s.front);
            if (slot >= 0) {
                Rect d = s.needFull || pos.x != lastPos.x || pos.y != lastPos.y ? Rect{0, 0, static_cast<int32_t>(s.w), static_cast<int32_t>(s.h)}
                                                                                 : clampDirty(s.dirty(static_cast<uint32_t>(slot)), s.w, s.h);
                RECT dirty{d.left, d.top, d.right, d.bottom};
                SIZE size{static_cast<LONG>(s.w), static_cast<LONG>(s.h)};
                POINT src{0, 0};
                UPDATELAYEREDWINDOWINFO info{sizeof info};
                info.pptDst = &pos;
                info.psize = &size;
                info.hdcSrc = s.dc[slot];
                Rect holes[pagetex::kSlots];
                if (const int n = launcher ? 0 : pagetex::holes(s.w, s.h, holes); n > 0) {
                    if (const uint8_t* bits = s.bits(static_cast<uint32_t>(slot))) pagetex::picture(bits, s.w, s.h, d);
                    if (HDC cut = s.cut(static_cast<uint32_t>(slot), d, holes, n)) info.hdcSrc = cut;
                }
                info.pptSrc = &src;
                info.pblend = &blend;
                info.dwFlags = ULW_ALPHA;
                info.prcDirty = &dirty;
                if (UpdateLayeredWindowIndirect(me, &info)) {
                    s.needFull = false;
                    lastPos = pos;
                } else {
                    s.needFull = true;
                }
            }
            if (!visible) {
                ShowWindow(me, SW_SHOWNOACTIVATE);
                visible = true;
                nextStack = 0;
            }
            if (now >= nextStack) {
                nextStack = now + 100;
                stack(me, game);
            }
            // Ours is topmost: only while the game is in front (not over another program after Alt+Tab).
            DWORD fgPid = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &fgPid);
            if (g_drawCursor.load(std::memory_order_relaxed) && curBits && fgPid == GetCurrentProcessId()) {
                POINT at;
                {
                    Locked l;
                    at = POINT{pos.x + g_cur.x, pos.y + g_cur.y};
                }
                if (at.x != lastCur.x || at.y != lastCur.y || !curVisible) {
                    SIZE size{kCursorSize, kCursorSize};
                    POINT src{0, 0};
                    UpdateLayeredWindow(cur, nullptr, &at, &size, curDc, &src, 0, &blend, ULW_ALPHA);
                    lastCur = at;
                    if (!curVisible) {
                        ShowWindow(cur, SW_SHOWNOACTIVATE);
                        SetWindowPos(cur, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                        curVisible = true;
                    }
                }
            } else if (curVisible) {
                ShowWindow(cur, SW_HIDE);
                curVisible = false;
            }
        }
        // Wait for a new picture (or 8 ms: the window follows the game, the cursor moves), handling our windows'
        // messages meanwhile.
        HANDLE ev = s.frameEvent;
        MsgWaitForMultipleObjects(ev ? 1 : 0, ev ? &ev : nullptr, FALSE, 8, QS_ALLINPUT);
        MSG m;
        while (PeekMessageW(&m, nullptr, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
    }

    if (fb.mode == nuiframe::Draw::Frame && !g_stop.load(std::memory_order_acquire)) {
        // Ended in the frame mode because the input hook failed: the drawing stops with it (nui.cpp goes to the
        // window mode). When unloading, stop() has already put the vtables back, and nothing is released then.
        uint32_t gen = 0, front = 0;
        nuiframe::disable(gen, front);
        DeleteFileW(mark.c_str());
    }
    setMouseHook(false);
    unhook();
    if (curDc) {
        SelectObject(curDc, curOld);
        DeleteDC(curDc);
    }
    if (curBmp) DeleteObject(curBmp);
    if (cur) DestroyWindow(cur);
    if (me) DestroyWindow(me);
    UnregisterClassW(kClass, inst);
    UnregisterClassW(kCursorClass, inst);
    s.close();
    g_threadDone.store(true, std::memory_order_release);
    return 0;  // into kernel32: nothing of this module runs after this
}

}  // namespace

// Tests and the bench (nui_bench.cpp): an event as if the game window had it, without Windows' mouse.
void injectForTest(const Event& e) { send(e); }

bool ensureFrame(std::string& why) {
    if (g_stop.load(std::memory_order_acquire)) return why = "the game is closing", false;
    if (failed(why) || nuiframe::failed(why)) return false;
    // Both open() and this function run on the script thread. Once open() starts the surface
    // thread, only that thread can install the hooks or choose the overlay for the session.
    if (g_thread) return nuiframe::active() || (why = "the game's frame is not drawn on by the page renderer", false);

    // Until the first page opens there is no surface thread to track a replacement game window.
    // Do the lookup only on demand, at most once a second during a burst of requests.
    static uint64_t nextLook = 0;
    const uint64_t now = GetTickCount64();
    if (now >= nextLook) {
        g_game.store(gamewindow::find(), std::memory_order_relaxed);
        nextLook = now + 1000;
    }
    HWND game = g_game.load(std::memory_order_relaxed);
    if (!game || !IsWindow(game)) return why = "the game's frame is not drawn yet (no game window)", false;
    if (nuiframe::active()) return true;

    // Respect a previous failed trial. Only a page can confirm a new trial, so surfaceMain still
    // owns the marker. It reuses this installation when the first page opens.
    static std::string unavailable;
    if (!unavailable.empty()) return why = unavailable, false;
    // A resource may start while the renderer is still loading. Let a later request try again.
    if (!GetModuleHandleW(L"d3d12.dll") || !GetModuleHandleW(L"dxgi.dll"))
        return why = "the game's frame is not drawn yet (Direct3D 12 is not ready)", false;
    if (nuiframe::initialMode(g_drawInFrame.load(std::memory_order_relaxed),
                              failedTrials(trialMark()), why) != nuiframe::Draw::Frame ||
        !nuiframe::install(why)) {
        unavailable = why;  // avoid probing Direct3D on every request after a failure
        return false;
    }
    return true;
}

namespace {
// Maps a helper's input ring for `to`. The one it had, of a helper that is gone, stays mapped: the hook may be in it.
bool openRing(int to, const char* section, const char* event, std::string& why) {
    const std::wstring in(section, section + std::strlen(section)), ev(event, event + std::strlen(event));
    const HANDLE map = OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, in.c_str());
    if (!map) return why = std::string("cannot open ") + section + " (error " + std::to_string(GetLastError()) + ")", false;
    auto* view = static_cast<uint8_t*>(MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, 0));
    CloseHandle(map);  // the view keeps the section
    uint32_t magic = 0;
    if (view) std::memcpy(&magic, view, 4);
    if (magic != kInputMagic) {
        if (view) UnmapViewOfFile(view);
        return why = std::string(section) + " is not an input ring", false;
    }
    g_ringEvent[to].store(OpenEventW(EVENT_MODIFY_STATE, FALSE, ev.c_str()), std::memory_order_release);
    g_ring[to].store(view, std::memory_order_release);
    return true;
}
}  // namespace

bool open(const char* section, uint32_t w, uint32_t h, const char* frameEvent, const char* inputSection, const char* inputEvent, Source source) {
    const int at = static_cast<int>(source);
    std::string had;
    {
        Locked l;
        had = g_source[at].input;
    }
    // The pages' ring is mapped once: their helper lives as long as the game. The launcher's can be started again.
    if (!g_ring[at].load(std::memory_order_acquire) || (source == Source::Launcher && had != inputSection)) {
        std::string why;
        if (!openRing(at, inputSection, inputEvent, why)) {
            if (source == Source::Launcher) return say("launcher in the game: " + why), false;
            fail(why);  // failed(): nui.cpp goes back to the window mode
        }
    }
    {
        Locked l;
        SourceState& s = g_source[at];
        s.input = inputSection;
        s.picture = Pending{section, frameEvent, w, h, ++g_lastGen};
        s.front = 2;
        s.taken = false;
        if (g_active.load(std::memory_order_relaxed) == at) g_pending = s.picture;
    }
    if (!g_ring[at].load(std::memory_order_acquire)) return false;
    start();
    return true;
}

void start() {
    if (!g_thread && !g_failed.load(std::memory_order_acquire)) {
        g_thread = CreateThread(nullptr, 0, surfaceMain, nullptr, 0, nullptr);
        if (!g_thread) fail("cannot start the pages' thread (error " + std::to_string(GetLastError()) + ")");
    }
}

keyheld::MotionFrame sampleMovement(unsigned bindings) {
    Locked l;
    return g_movement.sample(bindings, GetTickCount());
}

namespace {
void applyFocus(const Focus& f, const std::string& page) {
    const bool previousKeyboard = g_kb.exchange(f.kb, std::memory_order_acq_rel);
    g_keep.store(f.keep, std::memory_order_release);
    // The game's thread takes or gives Windows' cursor at its next message (after the lock below is let go).
    struct Wake {
        ~Wake() {
            if (HWND game = g_game.load(std::memory_order_relaxed)) PostMessageW(game, WM_NULL, 0, 0);
        }
    } wake;
    Locked l;
    if (previousKeyboard != f.kb) g_movement.clear(GetTickCount());
    const bool held = g_cursorFocus.load(std::memory_order_relaxed);
    if (held && !f.cursor) g_pageCursor.release(g_cur, g_mode, syscursor::held());
    if (f.cursor && (!held || page != g_pageCursor.owner)) {
        g_resuming = g_pageCursor.acquire(page, g_cur, g_mode);
        if (!g_resuming && !syscursor::held()) g_cur.center();  // where a hidden cursor starts
    }
    if (!f.cursor || !held) {
        g_windowMotion = {};
        g_steps = {};
    }
    g_cursorFocus.store(f.cursor, std::memory_order_release);
}
}  // namespace

void setFocus(const Focus& f, const std::string& page) {
    g_pagesFocus = f;
    g_pagesPage = page;
    if (!launcherShown()) applyFocus(f, page);
}

bool launcherShown() { return g_active.load(std::memory_order_acquire) == static_cast<int>(Source::Launcher); }

void showLauncher(bool on, int closeKey) {
    g_closeKey.store(closeKey, std::memory_order_relaxed);
    if (on == launcherShown()) return;
    const int to = static_cast<int>(on ? Source::Launcher : Source::Pages);
    // In this order: see onMessage.
    applyFocus(Focus{}, {});
    {
        Locked l;
        g_pending = g_source[to].picture;
        std::swap(g_pageCursor, g_parkedCursor);  // each finds its cursor where it left it
        g_active.store(to, std::memory_order_release);
    }
    g_shown.store(on || g_pagesShown, std::memory_order_relaxed);
    g_closePressed.store(false, std::memory_order_relaxed);
    if (on) applyFocus(Focus{true, true, false}, "launcher");
    else applyFocus(g_pagesFocus, g_pagesPage);
}

bool takeLauncherKey() { return g_closePressed.exchange(false, std::memory_order_acq_rel); }

bool dropLauncher(uint32_t gen, const std::string& why) {
    Locked l;
    SourceState& s = g_source[static_cast<int>(Source::Launcher)];
    if (!gen || s.picture.gen != gen) return false;
    s.picture = {};
    if (launcherShown()) g_pending = {};
    g_launcherLost = true;
    g_launcherWhy = why;
    return true;
}

bool launcherLost(std::string& why) {
    Locked l;
    if (!g_launcherLost) return false;
    g_launcherLost = false;
    why = g_launcherWhy;
    return true;
}

void setPageMenuKey(int key) { g_pageMenuKey.store(key, std::memory_order_relaxed); }
bool takePageMenuKey() { return g_pageMenuPressed.exchange(false, std::memory_order_acq_rel); }

void setCursorMode(int mode) {
    g_cursorMode.store(mode, std::memory_order_relaxed);
    if (mode == 2) say("in-game pages: relative cursor for resources and launcher");
}

void setConsoleKeys(int key, bool open) {
    g_consoleKey.store(key, std::memory_order_relaxed);
    g_consoleOpen.store(open, std::memory_order_relaxed);
}

void setDrawInFrame(bool frame) { g_drawInFrame.store(frame, std::memory_order_relaxed); }

void frameView(FrameView& v) {
    Locked l;
    v.shown = g_want.load(std::memory_order_relaxed);
    v.launcher = launcherShown();
    const SourceState& src = g_source[g_active.load(std::memory_order_relaxed)];
    v.front = src.front;
    v.taken = src.taken;
    if (v.gen != g_pending.gen) {
        v.section = g_pending.section;
        v.w = g_pending.w;
        v.h = g_pending.h;
        v.gen = g_pending.gen;
    }
    v.game = g_game.load(std::memory_order_relaxed);
    v.cursor = g_drawCursor.load(std::memory_order_relaxed);
    v.cx = g_cur.x;
    v.cy = g_cur.y;
    v.cw = g_cur.w;
    v.ch = g_cur.h;
    v.cursorScale = g_monitorScale;
}

void noteFront(uint32_t gen, uint32_t front) {
    Locked l;
    for (SourceState& s : g_source) {
        if (!gen || s.picture.gen != gen) continue;
        s.front = front;
        s.taken = true;
    }
}

void note(const std::string& line) { say(line.rfind("nui: ", 0) == 0 ? line.substr(5) : line); }

void setShown(bool any) {
    g_pagesShown = any;
    g_shown.store(any || launcherShown(), std::memory_order_relaxed);
}

bool cursorPos(int& x, int& y) {
    if (!g_thread || launcherShown()) return false;  // no resource follows the mouse on the launcher
    Locked l;
    // In the game window's own pixels, as the window mode (GetCursorPos + ScreenToClient) gives them.
    const POINT p = scalePoint(POINT{g_cur.x, g_cur.y}, g_cur.w, g_cur.h, g_logical.w, g_logical.h);
    x = p.x;
    y = p.y;
    return true;
}

bool placeCursor(float fx, float fy) {
    if (!g_thread || launcherShown()) return false;  // ... nor moves it there
    HWND game = g_game.load(std::memory_order_relaxed);
    POINT p{};
    {
        Locked l;
        // In absolute mode Windows' cursor is the page's: it moves too (the next WM_MOUSEMOVE says where).
        const bool rel = g_relative.load(std::memory_order_relaxed);
        g_cur.relative = false;
        g_cur.place(fx, fy);
        g_cur.relative = rel;
        p = POINT{g_cur.x, g_cur.y};
    }
    if (!g_relative.load(std::memory_order_relaxed) && game) {
        DpiScope real(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);  // p is in real pixels, like g_cur
        ClientToScreen(game, &p);
        SetCursorPos(p.x, p.y);
    }
    return true;
}

void takeLog(void (*log)(const char*)) {
    std::vector<std::string> lines;
    {
        Locked l;
        lines.swap(g_logLines);
    }
    if (log)
        for (auto& s : lines) log(s.c_str());
}

bool failed(std::string& why) {
    if (!g_failed.load(std::memory_order_acquire)) return false;
    Locked l;
    why = g_failWhy;
    return true;
}

void ending() {
    if (g_markPath[0]) DeleteFileW(g_markPath);
}

void stop() {
    g_stop.store(true, std::memory_order_release);
    // The vtables first: the game calls them from its own threads. Both hook the queue, in either order.
    pagetex::stop();
    nuiframe::stop();
    pagetex::stop();
    if (!g_thread) return;
    // The thread unhooks, destroys its windows and returns (into kernel32); it takes no loader lock before that,
    // so waiting for it here, in DllMain, cannot deadlock. Then a little more for its last instructions.
    for (int i = 0; i < 1000 && !g_threadDone.load(std::memory_order_acquire); ++i) Sleep(1);
    Sleep(10);
}

}  // namespace nuisurf
