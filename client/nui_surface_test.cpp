// nui_surface_test: in-game pages without the game or the helper (nui_surface.h): the picture's triple buffer and
// changed rectangles, the input ring, which messages a page with the focus takes, and the page's cursor; and the
// drawing into the game's frame without Direct3D (nui_frame.h): the changed rectangle's upload, premultiplied
// blending, where the quads go, the back buffer formats, finding the game's queue, falling back.
#include "nui_surface.h"
#include "nui_frame.h"
#include "mouseblock.h"

#include <cmath>

#include <cstdio>
#include <vector>

static int g_failed = 0, g_checks = 0;
static void check(bool ok, const char* what) {
    ++g_checks;
    if (!ok) {
        ++g_failed;
        std::printf("FAILED: %s\n", what);
    }
}

using namespace nuisurf;

// The helper's side of the triple buffer (cli/src/nui_surface.rs, Publisher), to drive take() with.
struct Writer {
    uint32_t back = 0;
    Rect carried;
    static Rect unite(Rect a, Rect b) {
        if (a.empty()) return b;
        if (b.empty()) return a;
        return Rect{std::min(a.left, b.left), std::min(a.top, b.top), std::max(a.right, b.right), std::max(a.bottom, b.bottom)};
    }
    void publish(std::atomic<uint32_t>& middle, Rect changed, Rect* dirty) {
        const bool pending = (middle.load() & kFresh) != 0;
        const Rect r = pending ? unite(carried, changed) : changed;
        dirty[back] = r;
        const uint32_t prev = middle.exchange(back | kFresh);
        carried = r;
        back = prev & 3;
    }
};

int main() {
    {
        // The section's layout is the helper's.
        check(surfaceBytes(1920, 1080) == 4096 + 3ull * 1920 * 1080 * 4, "three slots after a 4 KB header");
        check(slotOffset(2, 1280, 720) == 4096 + 2ull * 1280 * 720 * 4, "slot 2's offset");
        check(slotOffset(1, 7, 3) % 4 == 0, "a slot starts on a DWORD (CreateDIBSection's offset)");
    }
    {
        std::atomic<uint32_t> middle{1};
        uint32_t front = 2;
        Writer w;
        Rect dirty[3];
        check(take(middle, front) == -1, "nothing published: nothing to show");
        w.publish(middle, Rect{0, 0, 10, 10}, dirty);
        const int s1 = take(middle, front);
        check(s1 == 0, "the first picture is in slot 0");
        check(take(middle, front) == -1, "taken once: nothing new");
        // Two pictures before the reader looks: it gets the newest, with both changes.
        w.publish(middle, Rect{100, 100, 110, 110}, dirty);
        w.publish(middle, Rect{200, 5, 201, 6}, dirty);
        const int s2 = take(middle, front);
        check(s2 >= 0 && s2 != static_cast<int>(w.back), "never the slot being written");
        check(s2 >= 0 && dirty[s2].left == 100 && dirty[s2].top == 5 && dirty[s2].right == 201 && dirty[s2].bottom == 110,
              "a skipped picture's change is in the next one's rectangle");
        // Many rounds: the three slots stay three.
        bool ok = true;
        for (int i = 0; i < 100; ++i) {
            w.publish(middle, Rect{i, i, i + 1, i + 1}, dirty);
            if (i % 3) {
                const int s = take(middle, front);
                const uint32_t m = middle.load() & 3;
                ok &= s >= 0 && static_cast<uint32_t>(s) != w.back && m != w.back && static_cast<uint32_t>(s) != m;
            }
        }
        check(ok, "reader, writer and middle always hold three different slots");
    }
    {
        Rect r = clampDirty(Rect{-5, 10, 5000, 20}, 1920, 1080);
        check(r.left == 0 && r.right == 1920 && r.top == 10 && r.bottom == 20, "a rectangle is cut to the picture");
        r = clampDirty(Rect{50, 50, 10, 10}, 640, 480);
        check(r.left == 0 && r.right == 640 && r.bottom == 480, "a broken rectangle means the whole picture");
    }
    {
        // The ring: 4 events, wrapping, full.
        std::vector<uint8_t> ring(kInOffEvents + 4 * kEventBytes);
        const uint32_t cap = 4;
        std::memcpy(ring.data() + kInOffCapacity, &cap, 4);
        const uint32_t start = 0xFFFFFFFEu;  // about to wrap
        std::memcpy(ring.data() + kInOffHead, &start, 4);
        std::memcpy(ring.data() + kInOffTail, &start, 4);
        Event e;
        e.kind = EV_CHAR;
        bool all = true;
        for (uint32_t i = 0; i < 4; ++i) e.a = 'a' + i, all &= push(ring.data(), e);
        check(all, "four events fit");
        e.a = 'z';
        check(!push(ring.data(), e), "the fifth does not");
        uint32_t dropped = 0, head = 0;
        std::memcpy(&dropped, ring.data() + kInOffDropped, 4);
        std::memcpy(&head, ring.data() + kInOffHead, 4);
        check(dropped == 1 && head == 2, "dropped counted; the head wrapped");
        Event got;
        std::memcpy(&got, ring.data() + kInOffEvents + (0xFFFFFFFFu & 3) * kEventBytes, kEventBytes);
        check(got.a == 'b', "the second event sits at slot (start + 1) & 3");
        // The event's bytes are the helper's: u8 kind, u8 flags, u16 mods, u32 a, i32 x, i32 y.
        Event k;
        k.kind = EV_WHEEL;
        k.flags = 1;
        k.mods = 0x0102;
        k.a = static_cast<uint32_t>(-240);
        k.x = -5;
        k.y = 1080;
        uint8_t b[16];
        std::memcpy(b, &k, 16);
        const uint8_t want[16] = {7, 1, 0x02, 0x01, 0x10, 0xFF, 0xFF, 0xFF, 0xFB, 0xFF, 0xFF, 0xFF, 0x38, 0x04, 0, 0};
        check(std::memcmp(b, want, 16) == 0, "event bytes as cli/src/nui_surface.rs reads them");
        // A ring with a broken capacity takes nothing.
        std::vector<uint8_t> bad(kInOffEvents + 64);
        const uint32_t three = 3;
        std::memcpy(bad.data() + kInOffCapacity, &three, 4);
        check(!push(bad.data(), e), "a capacity that is not a power of two: nothing written");
    }
    {
        const Focus none{}, kb{true, false, false}, kbKeep{true, false, true}, cursor{false, true, false}, both{true, true, false};
        check(route(WM_KEYDOWN, 'A', none, false) == Route::Pass, "no focus: keys are the game's");
        check(route(WM_KEYDOWN, 'A', kb, false) == Route::Take, "keyboard focus: the page takes keys");
        check(route(WM_KEYDOWN, 'A', kbKeep, false) == Route::Take, "keepInput: still the page's (the game reads its own)");
        check(route(WM_SYSKEYDOWN, VK_F4, kb, false) == Route::Pass, "Alt+F4 still reaches the game's window");
        check(route(WM_KEYUP, 'A', none, true) == Route::Forward, "a key the page saw go down: its up goes there too");
        check(route(WM_KEYUP, 'A', none, false) == Route::Pass, "an up of a key the page never saw: the game's");
        check(route(WM_CHAR, 'a', kb, false) == Route::Take, "characters go to the page");
        check(route(WM_DEADCHAR, '^', kb, false) == Route::Drop, "a dead key's half goes nowhere");
        check(route(WM_SYSCHAR, 'f', kb, false) == Route::Drop, "Alt+key's character is not text");
        check(route(WM_CHAR, 'a', cursor, false) == Route::Pass, "cursor-only focus: characters stay the game's");
        check(route(WM_MOUSEMOVE, 0, kb, false) == Route::Pass, "keyboard-only focus: the mouse stays the game's");
        check(route(WM_LBUTTONDOWN, 0, cursor, false) == Route::Take, "cursor focus: the page takes clicks");
        check(route(WM_MOUSEWHEEL, 0, both, false) == Route::Take, "and the wheel");
        check(route(WM_XBUTTONUP, 0, cursor, false) == Route::Take, "and the side buttons");
        check(route(WM_TIMER, 0, both, false) == Route::Pass, "other messages are never touched");
        FrameLoop fl;
        check(!fl.owns(WM_LBUTTONDOWN, MK_LBUTTON, false) && !fl.owns(WM_LBUTTONUP, 0, false), "a click inside is the page's");
        check(fl.owns(WM_NCLBUTTONDOWN, HTCAPTION, false) && fl.owns(WM_MOUSEMOVE, MK_LBUTTON, false) &&
                  fl.owns(WM_LBUTTONUP, 0, false),
              "title bar: the drag and its release stay Windows'");
        check(!fl.owns(WM_LBUTTONUP, 0, false) && !fl.owns(WM_MOUSEMOVE, 0, false), "after it the mouse is the page's again");
        check(fl.owns(WM_LBUTTONUP, 0, true) && fl.owns(WM_KEYDOWN, VK_ESCAPE, true), "in Windows' loop nothing is taken");
        fl.owns(WM_NCLBUTTONDOWN, HTCAPTION, false);
        check(!fl.owns(WM_MOUSEMOVE, 0, false) && !fl.owns(WM_LBUTTONUP, 0, false), "a release that never came is forgotten");
        fl.owns(WM_NCLBUTTONDOWN, HTCAPTION, false);
        check(!fl.owns(WM_LBUTTONDOWN, MK_LBUTTON, false), "the next press inside is the page's");
        check(takeRaw(true, cursor) && !takeRaw(true, Focus{false, true, true}), "raw mouse: held back unless keepInput");
        check(takeRaw(false, kb) && !takeRaw(false, kbKeep) && !takeRaw(false, cursor), "raw keyboard: only with the keyboard");
    }
    {
        const LPARAM first = 1, again = 1 | (1 << 30);
        ConsoleKeys k;
        check(k.take(WM_KEYDOWN, VK_F8, first, VK_F8, false) && k.take(WM_KEYDOWN, VK_F8, again, VK_F8, true) &&
                  k.take(WM_KEYUP, VK_F8, first, VK_F8, true) && !k.take(WM_KEYUP, VK_F8, first, VK_F8, true),
              "the console's key: its down, repeats and up are kept from the game, closed or open");
        check(!k.take(WM_KEYDOWN, VK_F5, first, VK_F8, false) && !k.take(WM_KEYUP, VK_F5, first, VK_F8, false),
              "console closed: other keys are the game's");
        check(!k.take(WM_KEYDOWN, VK_F8, first, 0, false), "no console key: F8 is the game's");
        check(k.take(WM_KEYDOWN, VK_OEM_4, first, VK_F8, true) && k.take(WM_KEYUP, VK_OEM_4, first, VK_F8, false),
              "typed in the console: kept, and its up after the console closed");
        check(!k.take(WM_KEYDOWN, 'W', first, VK_F8, false) && k.take(WM_KEYDOWN, 'W', again, VK_F8, true) &&
                  !k.take(WM_KEYUP, 'W', first, VK_F8, true),
              "held since before the console opened: the game gets its up");
        check(k.take(WM_SYSKEYDOWN, VK_F10, first, VK_F10, false), "F10 as the console's key comes as a system key");
        check(!k.take(WM_SYSKEYDOWN, VK_F4, first, VK_F4, true) && !k.take(WM_SYSKEYDOWN, VK_TAB, first, VK_F8, true),
              "Alt+F4 and other system keys stay the window's");
        check(!k.take(WM_CHAR, 'a', first, VK_F8, true), "only key messages");
    }
    {
        // WM_KEYDOWN's lParam: repeat count 1, scan 0x1E, extended, previous state down.
        const LPARAM lp = 1 | (0x1E << 16) | (1 << 24) | (1 << 30);
        check(keyBits('A', lp) == (0x41u | 0x1Eu << 8 | 1u << 16 | 1u << 17), "vk, scan, extended and repeat");
        check(!keyLost(true, true) && keyLost(true, false) && !keyLost(false, false), "a key held for the page is let go when the game is left");
        check(!buttonLost(true, true, false, true), "a button released over the game: its message comes");
        check(buttonLost(true, true, false, false) && !buttonLost(true, true, true, false), "a drag out of the window ends with the release");
        check(buttonLost(true, false, false, true) && !buttonLost(true, false, true, true) && !buttonLost(false, false, false, false),
              "a button released in another program");
        check(buttonOf(WM_RBUTTONDBLCLK, 0) == 1 && buttonOf(WM_MBUTTONUP, 0) == 2, "right and middle");
        check(buttonOf(WM_XBUTTONDOWN, MAKEWPARAM(0, XBUTTON2)) == 4 && buttonOf(WM_XBUTTONDOWN, MAKEWPARAM(0, XBUTTON1)) == 3,
              "back and forward");
        check(isButtonDown(WM_LBUTTONDBLCLK) && isButtonUp(WM_XBUTTONUP) && !isButtonDown(WM_MOUSEWHEEL), "down, up");
    }
    {
        // Windows' display scaling: a game that is not per-monitor aware at 150% gets 1280x720 of a 1920x1080 area.
        const POINT a = scalePoint(POINT{640, 360}, 1280, 720, 1920, 1080);
        check(a.x == 960 && a.y == 540, "150%: the game's pixels to real ones");
        const POINT b = scalePoint(POINT{1279, 719}, 1280, 720, 1920, 1080);
        check(b.x == 1919 && b.y == 1079, "150%: the far corner");
        const POINT c = scalePoint(POINT{1000, 500}, 1536, 864, 1920, 1080);
        check(c.x == 1250 && c.y == 625, "125%");
        const POINT d = scalePoint(POINT{1920, 1080}, 3840, 2160, 1920, 1080);
        check(d.x == 960 && d.y == 540, "200%: real pixels back to the game's");
        const POINT e = scalePoint(POINT{-3, 7}, 1280, 720, 1920, 1080);
        check(e.x == -5 && e.y == 11, "outside the area: rounded away from zero");
        const POINT f = scalePoint(POINT{123, 45}, 1920, 1080, 1920, 1080);
        check(f.x == 123 && f.y == 45, "100%: unchanged");
        const POINT g = scalePoint(POINT{123, 45}, 0, 0, 1920, 1080);
        check(g.x == 123 && g.y == 45, "the game's size not known yet: unchanged");
    }
    {
        Cursor c;
        c.size(1920, 1080);
        c.absolute(100, 200);
        check(c.x == 100 && c.y == 200, "absolute: Windows' cursor");
        check(!c.step(10, 10) && c.x == 100, "absolute: raw steps do not move it");
        c.absolute(5000, -3);
        check(c.x == 1919 && c.y == 0, "kept inside the client area");
        c.relative = true;
        c.center();
        check(c.x == 960 && c.y == 540, "relative starts in the middle");
        c.absolute(0, 0);
        check(c.x == 960, "relative: a pinned Windows cursor is ignored");
        check(c.step(-1000, 25) && c.x == 0 && c.y == 565, "relative: raw steps, clamped");
        c.place(0.5f, 1.0f);
        check(c.x == 960 && c.y == 1079, "SetCursorLocation's 0..1");
        c.size(800, 600);
        check(c.x == 799 && c.y == 599, "a smaller window pulls it in");
    }
    {
        StepSource s;
        check(s.hookCounts(1000), "no raw mouse ever (SDL 3 reads it elsewhere): the mouse hook moves the cursor");
        s.raw(1000);
        check(!s.hookCounts(1000) && !s.hookCounts(1499), "raw steps come: the hook does not count them twice");
        check(s.hookCounts(1500), "they stopped coming: the hook again");
    }
    {
        std::vector<uint32_t> px(32 * 32);
        drawArrow(px.data(), 32, 32);
        check(px[0] == 0xFF000000u && px[2 * 32 + 1] == 0xFFFFFFFFu && px[31] == 0 && px[31 * 32 + 31] == 0,
              "the arrow: black edge, white fill, clear around");
    }

    // ---- nui_frame.h ---------------------------------------------------------------------------------------
    {
        using namespace nuiframe;
        // A changed rectangle of a 1920-wide picture: rows padded to 256 bytes in the upload buffer.
        const Upload u = uploadFor(Rect{10, 20, 110, 25}, 1920 * 4);
        check(u.x == 10 && u.y == 20 && u.w == 100 && u.h == 5, "upload: the rectangle");
        check(u.rowBytes == 400 && u.pitch == 512, "upload: 400 bytes a row, pitch 512 (256-aligned)");
        check(u.bytes == 512ull * 4 + 400, "upload: the last row unpadded");
        check(u.srcOffset == 20ull * 1920 * 4 + 10 * 4, "upload: where it starts in the slot");
        const Upload whole = uploadFor(Rect{0, 0, 1920, 1080}, 1920 * 4);
        check(whole.pitch == 7680 && whole.bytes == 7680ull * 1080, "upload: a whole 1080p picture, no padding (7680 = 30 x 256)");
        const Upload odd = uploadFor(Rect{0, 0, 1366, 1}, 1366 * 4);
        check(odd.pitch == 5632 && odd.bytes == 5464, "upload: 1366 wide pads to 5632");
        check(uploadFor(Rect{5, 5, 5, 9}, 64).empty() && uploadFor(Rect{}, 64).empty(), "upload: nothing for an empty rectangle");
        check(alignUp(0, 512) == 0 && alignUp(1, 512) == 512 && alignUp(512, 512) == 512 && alignUp(513, 512) == 1024, "alignUp");

        // Waiting for the GPU: the event may still be signalled for an older wait that ran out.
        {
            uint64_t clock = 1000, finished = 1008;
            int waits = 0;
            bool stale = true;
            const auto done = [&] { return clock >= finished; };
            const auto now = [&] { return clock; };
            const auto wait = [&](uint32_t left) {
                ++waits;
                if (stale) stale = false;  // returns at once
                else clock = std::min(clock + left, finished);
            };
            check(waitDone(100, done, wait, now) && waits == 2, "a stale signal does not end the wait");
            check(waitDone(100, done, wait, now) && waits == 2, "no wait when it is done already");
            finished = 5000;
            check(!waitDone(100, done, wait, now) && clock == 1108, "a wait that runs out takes its whole time, once");
            check(!waitDone(0, done, wait, now) && waits == 3, "no time: only a look");
        }

        // copyRows: only the rectangle, at the pitch.
        const uint32_t W = 70, H = 9, stride = W * 4;
        std::vector<uint8_t> slot(stride * H);
        for (size_t i = 0; i < slot.size(); ++i) slot[i] = static_cast<uint8_t>(i * 7 + 3);
        const Upload c = uploadFor(clampDirty(Rect{3, 2, 68, 7}, W, H), stride);
        std::vector<uint8_t> up(c.bytes, 0xEE);
        copyRows(slot.data(), stride, up.data(), c);
        bool same = true;
        for (uint32_t y = 0; y < c.h; ++y)
            same = same && std::memcmp(&up[y * c.pitch], &slot[(2 + y) * stride + 3 * 4], c.rowBytes) == 0;
        check(same, "copyRows: each row of the rectangle lands at its pitch");
        check(c.pitch == 512 && up[c.rowBytes] == 0xEE, "copyRows: the padding is left alone");
        // A broken rectangle from the section becomes the whole picture (clampDirty), never a copy outside it.
        const Upload b = uploadFor(clampDirty(Rect{-50, 3, 9999, 2}, W, H), stride);
        check(b.x == 0 && b.y == 0 && b.w == W && b.h == H, "a broken rectangle uploads the whole picture");
        const Upload b2 = uploadFor(clampDirty(Rect{60, 0, 9999, 9999}, W, H), stride);
        check(b2.x == 60 && b2.w == 10 && b2.h == H && b2.srcOffset + (b2.h - 1ull) * stride + b2.rowBytes <= slot.size(),
              "a rectangle past the edge is cut to the picture");

        // Premultiplied colour: the blend ONE / INV_SRC_ALPHA.
        check(premultiply(0x80FF0000u) == 0x80800000u, "premultiply: half-alpha red");
        check(premultiply(0xFF123456u) == 0xFF123456u && premultiply(0x00FFFFFFu) == 0, "premultiply: opaque unchanged, clear to 0");
        check(premultipliedOk(0x80800000u) && !premultipliedOk(0x80FF0000u), "a premultiplied pixel has no colour above alpha");
        check(over(0xFF00FF00u, 0x00000000u) == 0xFF00FF00u, "over: a clear page leaves the game as it is");
        check(over(0xFF00FF00u, 0xFFFF0000u) == 0xFFFF0000u, "over: an opaque page covers it");
        const uint32_t mixed = over(0xFF0000FFu, premultiply(0x80FF0000u));
        check(((mixed >> 16) & 0xFF) == 0x80 && (mixed & 0xFF) == 0x7F && (mixed >> 24) == 0xFF, "over: half red on blue");
        bool arrowOk = true;
        std::vector<uint32_t> ar(32 * 32);
        drawArrow(ar.data(), 32, 32);
        for (uint32_t v : ar) arrowOk = arrowOk && premultipliedOk(v);
        check(arrowOk, "the cursor's arrow is premultiplied");

        // Quads in clip space.
        const Quad f = full();
        check(f.x0 == -1 && f.y0 == 1 && f.x1 == 1 && f.y1 == -1, "the page covers the back buffer");
        const Quad q = clip(0, 0, 960, 540, 1920, 1080);
        check(q.x0 == -1 && q.y0 == 1 && q.x1 == 0 && q.y1 == 0, "clip: the top-left quarter");
        const Quad cq = cursorQuad(960, 540, 1920, 1080, 3840, 2160, 32);
        check(std::fabs(cq.x0 - 0) < 1e-6 && std::fabs(cq.y0 - 0) < 1e-6 && std::fabs(cq.x1 - 64.0f / 3840 * 2) < 1e-6,
              "the cursor: client pixels scaled to a bigger back buffer");
        const Quad cz = cursorQuad(0, 0, 0, 0, 0, 0, 32);
        check(std::isfinite(cz.x0) && std::isfinite(cz.y1), "the cursor: no division by zero on an empty size");

        // Back buffer formats.
        check(targetOf(FMT_B8G8R8A8_UNORM, CS_UNKNOWN) == Target::Sdr && targetOf(FMT_R8G8B8A8_UNORM, CS_SRGB) == Target::Sdr, "8-bit: as it is");
        check(targetOf(FMT_R10G10B10A2_UNORM, CS_UNKNOWN) == Target::Sdr, "10-bit, colour space not seen: SDR");
        check(targetOf(FMT_R10G10B10A2_UNORM, CS_HDR10) == Target::Hdr10, "10-bit HDR10: not drawn");
        check(targetOf(FMT_R16G16B16A16_FLOAT, CS_SCRGB) == Target::Linear, "FP16: linearised");
        check(targetOf(2 /* R32G32B32A32_FLOAT */, CS_UNKNOWN) == Target::Unsupported && targetOf(91 /* B8G8R8A8_SRGB */, 0) == Target::Unsupported,
              "anything else: not drawn");

        // Finding the game's queue.
        const uintptr_t devA = 0xA000, devB = 0xB000;
        Candidate cs[3] = {{0x1000, devA, 8000}, {0x2000, devA, 9900}, {0x3000, devB, 9950}};
        uintptr_t words[4] = {0x55, 0x2008, 0x77, 0};
        uintptr_t got = 0;
        check(pickQueue(cs, 3, devA, words, 4, Candidate{}, 10000, got) == Found::InSwapChain && got == 0x2000,
              "queue: the one the swap chain holds (another interface of it, 8 bytes on)");
        uintptr_t words2[2] = {0x3000, 0};
        check(pickQueue(cs, 3, devA, words2, 2, Candidate{}, 10000, got) == Found::OnlyOne && got == 0x2000,
              "queue: one of another device in the chain does not count; the only recent one of ours does");
        check(pickQueue(cs, 3, devA, words2, 2, Candidate{0x1000, devA, 9990}, 10000, got) == Found::ThisThread && got == 0x1000,
              "queue: the presenting thread's last one");
        check(pickQueue(cs, 3, devA, words2, 2, Candidate{0x1000, devA, 5000}, 10000, got) == Found::OnlyOne && got == 0x2000,
              "queue: the thread's last one, but stale: the only recent one");
        Candidate two[2] = {{0x1000, devA, 9900}, {0x2000, devA, 9900}};
        check(pickQueue(two, 2, devA, nullptr, 0, Candidate{}, 10000, got) == Found::None && got == 0, "queue: two recent ones and no other sign: none");
        check(pickQueue(cs, 0, devA, nullptr, 0, Candidate{}, 10000, got) == Found::None, "queue: nothing seen yet");

        // Falling back.
        std::string why;
        check(initialMode(true, 0, why) == Draw::Frame && why.empty(), "start: in the frame");
        check(initialMode(false, 0, why) == Draw::Overlay, "start: overlay asked for");
        check(initialMode(true, 1, why) == Draw::Frame && initialMode(true, kFailedTrials - 1, why) == Draw::Frame && why.empty(),
              "start: a session that died during its trial: tried again");
        check(initialMode(true, kFailedTrials, why) == Draw::Overlay && !why.empty(), "start: too many in a row: overlay");
        check(trialsIn("an older client's text. Session 1-2-3.") == 1, "trial file: of an older client");
        check(trialsIn(std::string("text\r\n") + kTrialsLine + "2\r\nSession 1-2-3.\r\n") == 2, "trial file: counted");
        check(trialsIn(std::string(kTrialsLine) + "x") == 1, "trial file: not a number");

        Fallback fb;
        Fallback::In in;
        in.now = 1000;
        check(!fb.step(in, why) && fb.mode == Draw::Frame, "nothing shown: stays");
        in.now = 100000;
        check(!fb.step(in, why) && fb.mode == Draw::Frame, "a long time with nothing shown does not count");
        in.want = true;
        in.now = 200000;
        check(!fb.step(in, why), "a page wants showing: the clock starts");
        in.now = 200000 + kNotReadyMs;
        check(!fb.step(in, why), "5 s exactly: still waiting");
        in.lastReady = 204000;
        in.now = 208000;
        check(!fb.step(in, why) && fb.mode == Draw::Frame, "ready lately: fine");
        in.now = 204000 + kNotReadyMs + 1;
        check(fb.step(in, why) && fb.mode == Draw::Overlay && why.find("stopped") != std::string::npos, "ready, then no frame for over 5 s: overlay");

        Fallback never;
        Fallback::In n2;
        n2.want = true;
        n2.now = 50;
        never.step(n2, why);
        n2.now = 50 + kNotReadyMs + 1;
        check(never.step(n2, why) && never.mode == Draw::Overlay && why.find("no frame") != std::string::npos, "never ready in 5 s: overlay");

        Fallback broke;
        Fallback::In n3;
        n3.frameFailed = true;
        why = "the game's swap chain is not Direct3D 12";
        check(broke.step(n3, why) && broke.mode == Draw::Overlay && why == "the game's swap chain is not Direct3D 12",
              "the drawing failed: overlay, with its own reason");
        n3.frameFailed = false;
        check(!broke.step(n3, why) && broke.mode == Draw::Overlay, "the overlay stays while it works");
        n3.overlayFailed = true;
        check(broke.step(n3, why) && broke.mode == Draw::Window, "the overlay failed too: the window mode");
        n3.overlayFailed = false;
        n3.frameFailed = true;
        check(!broke.step(n3, why) && broke.mode == Draw::Window, "never back up from the window mode");
    }
    {
        Cursor c;
        c.size(1920, 1080);
        CursorMode mode;
        check(mode.update(c, 0, false, true) && c.x == 960 && c.y == 540, "first relative focus");
        c.step(250, -50);
        bool kept = true;
        for (int i = 0; i < 100; ++i) {
            mode = {};
            mode.update(c, 0, true, false);
            mode.update(c, 0, false, false);
            kept &= c.x == 1210 && c.y == 490;
        }
        check(kept, "100 cursor visibility changes preserve position on return");
        mode.update(c, 0, true, false);
        for (int i = 0; i < 20; ++i) {
            c.absolute(950+i, 540);
            mode.raw(c, i * 10, 1, 0);
        }
        check(!mode.update(c, 0, true, false), "ordinary mouse crosses centre");
        c.absolute(960, 540);
        for (int i = 0; i < 30; ++i) mode.raw(c, 200+i*16, 0, 0);
        check(!mode.pinned, "stationary pointer and clicks");
        for (int i = 0; i < 10; ++i) mode.raw(c, 800+i*16, 6, -3);
        check(mode.update(c, 0, true, false), "raw motion with visible pinned cursor");
        check(c.step(3, -4) && c.x == 963 && c.y == 536, "raw motion resumes");
        mode.observePointer(c, 960, 540);
        check(mode.update(c, 0, true, false), "Windows remains pinned at centre");
        mode.observePointer(c, 1010, 580);
        check(!mode.update(c, 0, true, false), "moving Windows cursor releases pin");
        check(!mode.update(c, 1, true, false), "explicit absolute mode");
        mode = {};
        check(!mode.update(c, 0, true, false), "release pin on focus loss");
        check(mode.update(c, 2, true, false), "explicit raw mode");
        c.place(.75f, .25f);
        mode.usedFallback = true;
        mode.background();
        check(mode.update(c, 0, false, false) && c.x == 1440 && c.y == 270, "click back from another app keeps fallback");
        check(c.step(-8, 3) && c.x == 1432 && c.y == 273, "first fallback move on return");
        mode = {};
        check(!mode.update(c, 0, true, true), "another page can use Windows again");
    }
    {
        Cursor c;
        c.size(1920,1080);
        CursorMode mode;
        PageCursor page;
        WindowMotion move;
        check(!page.acquire("admin", c, mode), "first open");
        mode.update(c, 0, false, true);
        c.step(118,37);
        mode.usedFallback = true;
        bool good = true;
        for (int i=0; i<100; ++i) {
            page.release(c,mode);
            c.center();
            const bool resume = page.acquire("admin", c, mode);
            good &= resume && mode.update(c,0,false,!resume) && c.x==1078 && c.y==577;
        }
        check(good, "100 admin close/reopen transitions");
        page.release(c,mode);
        check(page.acquire("admin",c,mode) && !mode.update(c,0,true,false), "visible cursor wins on reopen");
        bool aligned = true;
        for (int i=0; i<1000; ++i) {
            aligned &= mode.update(c,0,false,false);
            c.step(-8, 3);
            aligned &= !mode.update(c,0,true,false);
            c.absolute(1078,577);
            aligned &= c.x==1078 && c.y==577;
        }
        check(aligned, "1000 fallback to Windows click transitions");
        mode.update(c,0,false,false);
        check(!move.move(c,960,540,true), "initial window sample");
        check(move.move(c,970,535,true) && c.x==1088 && c.y==572, "window fallback after failed hook");
        check(!move.move(c,960,540,true) && c.x==1088, "ignore forced recentre");
        check(!move.move(c,971,535,false), "raw input takes priority");
        check(!move.move(c,980,535,true), "no accumulated motion across focus loss");
        page.release(c, mode);
        check(!page.acquire("creator",c,mode) && !mode.usedFallback, "different menu starts fresh");
    }
    {
        const Focus modal{true,true,false};
        check(pageMenuKey(modal, VK_F2, VK_F2) && pageMenuKey(modal, VK_F12, VK_F12),
              "a focused resource can yield its function key to the launcher");
        check(!pageMenuKey(modal, VK_F2, VK_F12) && !pageMenuKey(modal, 'T', 'T') &&
              !pageMenuKey({true,false,false}, VK_F2, VK_F2) && !pageMenuKey({true,true,true}, VK_F2, VK_F2) &&
              !pageMenuKey({false,true,false}, VK_F2, VK_F2), "leave other bindings, typing and gameplay alone");
        check(route(WM_MOUSEWHEEL, 0, modal, false) == Route::Take &&
              route(WM_MOUSEHWHEEL, 0, modal, false) == Route::Take, "both wheel axes reach the focused page");

        Cursor c;
        c.size(2560,1440);
        CursorMode mode;
        PageCursor active, parked;
        active.acquire("resource", c, mode);
        mode.update(c, kPageCursorMode, false, true);
        c.step(1051,-8);
        bool stable = true;
        for (int i=0; i<100; ++i) {
            mode.observePointer(c,1280,720);
            mode.update(c,kPageCursorMode,true,false);
            c.absolute(1280,720);  // the game warps the visible Windows pointer before a click
            stable &= c.x==2331 && c.y==712;
            active.release(c, mode);
            std::swap(active, parked);
            const bool resumed = active.acquire("launcher", c, mode);
            mode.update(c,kPageCursorMode,false,!resumed);
            if (!i) c.step(-922,-66);
            stable &= c.x==358 && c.y==654;
            active.release(c, mode);
            std::swap(active, parked);
            const bool back = active.acquire("resource", c, mode);
            mode.update(c,kPageCursorMode,true,!back);
            stable &= back && c.x==2331 && c.y==712;
        }
        check(stable, "100 pointer warps and launcher round trips preserve both cursors");
    }
    {
        const Focus menu{true,true,false}, keep{true,true,true}, gameplay{};
        check(!consumeRaw(true,menu,true), "pass filtered WM_INPUT to the window");
        check(consumeRaw(true,menu,false), "unfiltered game mouse remains blocked");
        check(consumeRaw(false,menu,true), "keyboard routing unchanged");
        check(!consumeRaw(true,keep,true) && !consumeRaw(true,gameplay,false), "keep and gameplay");
        bool ok=true;
        mouseblock::Held held;
        unsigned dispatched=0;
        for (unsigned round=0; round<100; ++round) {
            for (unsigned i=0; i<1000; ++i) {
                RAWINPUT in{};
                in.header.dwType=RIM_TYPEMOUSE;
                in.header.dwSize=sizeof in;
                in.data.mouse.lLastX=8;
                in.data.mouse.lLastY=-9;
                in.data.mouse.usButtonFlags=i%2 ? RI_MOUSE_LEFT_BUTTON_UP : RI_MOUSE_LEFT_BUTTON_DOWN;
                if (!consumeRaw(true,menu,true)) ++dispatched;
                ok &= mouseblock::scrubData(&in,sizeof in,held);
                ok &= !in.data.mouse.lLastX && !in.data.mouse.lLastY && !in.data.mouse.ulButtons;
            }
            ok &= !consumeRaw(true,gameplay,false);
        }
        check(ok && dispatched==100000, "100k mixed motion and button reports routed, game input suppressed only during UI");
    }
    {
        // The interface's picture: only the bands that changed are uploaded (nui_frame.h).
        const int w = 200, h = 150;
        std::vector<uint8_t> a(w * h * 4), b(w * h * 4);
        nuiframe::Bands bands;
        std::vector<nuisurf::Rect> out;
        bands.reset(w, h, true);
        bands.take(out);
        check(out.size() == 1 && out[0].left == 0 && out[0].top == 0 && out[0].right == w && out[0].bottom == h, "a new picture is one rectangle");
        bands.take(out);
        check(out.empty(), "taken once");
        const nuisurf::Rect all{0, 0, w, h};
        nuiframe::copyChanged(a.data(), b.data(), all, bands);
        bands.take(out);
        check(out.empty(), "nothing differs: nothing to upload");
        b[(10 * w + 5) * 4] = 9;       // top left
        b[(140 * w + 199) * 4] = 7;    // bottom right
        nuiframe::copyChanged(a.data(), b.data(), all, bands);
        bands.take(out);
        check(out.size() == 2 && out[0].left == 0 && out[0].right == 64 && out[0].top == 0 && out[0].bottom == 64 && out[1].left == 192 &&
                  out[1].right == w && out[1].top == 128 && out[1].bottom == h, "two far corners are two small rectangles");
        check(a == b, "and the copy has them");
        b[(70 * w + 100) * 4] = 1;
        b[(20 * w + 100) * 4] = 1;
        nuiframe::copyChanged(a.data(), b.data(), nuisurf::Rect{90, 60, 110, 80}, bands);
        bands.take(out);
        check(out.size() == 1 && out[0].top == 64 && a[(20 * w + 100) * 4] == 0, "only inside the part said to have changed");
    }
    std::printf("%d checks, %d failed\n", g_checks, g_failed);
    return g_failed ? 1 : 0;
}
