// nui_game_test: in-game resource pages in a program that stands in for the game: a window with a Direct3D 12 swap chain,
// presenting as the game does. nui_surface.cpp and nui_frame.cpp run in it as they do in vimp.dll; the test plays the
// page helper (cli/src/nui_surface.rs): it writes the pictures and reads the input ring. No game, no WebView2.
// It moves the PC's real mouse and presses real keys for a few seconds, on its own windows.
//   nui_game_test
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <d3d12.h>
#include <dxgi1_6.h>

#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <functional>
#include <vector>

#include "nui_surface.h"

using namespace nuisurf;

namespace {
int g_bad = 0;
void expect(bool ok, const char* what) {
    std::printf("%s %s\n", ok ? "ok  " : "FAIL", what);
    std::fflush(stdout);
    if (!ok) ++g_bad;
}
void need(HRESULT hr, const char* what) {
    if (SUCCEEDED(hr)) return;
    std::printf("FAIL %s: 0x%08lX\n", what, static_cast<unsigned long>(hr));
    std::exit(2);
}
template <class T>
T* must(T* p, const char* what) {
    if (!p) std::printf("FAIL %s (error %lu)\n", what, GetLastError()), std::exit(2);
    return p;
}

constexpr uint32_t W = 640, H = 360, kBlue = 0xFF3060C0u, kEvents = 256;

struct Game {
    HWND window = nullptr;
    ID3D12Device* dev = nullptr;
    ID3D12CommandQueue* queue = nullptr;
    IDXGISwapChain3* chain = nullptr;
    ID3D12DescriptorHeap* rtvs = nullptr;
    ID3D12CommandAllocator* alloc = nullptr;
    ID3D12GraphicsCommandList* list = nullptr;
    ID3D12Resource* back = nullptr;
    ID3D12Fence* fence = nullptr;
    UINT64 value = 0;
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT at{};

    void start() {
        WNDCLASSW wc{};
        wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = GetModuleHandleW(nullptr);
        wc.lpszClassName = L"VimpFakeGame";
        RegisterClassW(&wc);
        window = must(CreateWindowExW(0, wc.lpszClassName, L"VI:MP fake game", WS_POPUP | WS_VISIBLE, 100, 100, W, H, nullptr, nullptr, wc.hInstance,
                                      nullptr), "the window");
        need(D3D12CreateDevice(nullptr, D3D_FEATURE_LEVEL_11_0, IID_PPV_ARGS(&dev)), "device");
        D3D12_COMMAND_QUEUE_DESC qd{};
        need(dev->CreateCommandQueue(&qd, IID_PPV_ARGS(&queue)), "queue");
        IDXGIFactory4* factory = nullptr;
        need(CreateDXGIFactory2(0, IID_PPV_ARGS(&factory)), "factory");
        DXGI_SWAP_CHAIN_DESC1 sd{};
        sd.Width = W;
        sd.Height = H;
        sd.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
        sd.SampleDesc.Count = 1;
        sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
        sd.BufferCount = 2;
        sd.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;  // a presented buffer keeps its picture: the test reads it
        IDXGISwapChain1* one = nullptr;
        need(factory->CreateSwapChainForHwnd(queue, window, &sd, nullptr, nullptr, &one), "swap chain");
        need(one->QueryInterface(IID_PPV_ARGS(&chain)), "swap chain 3");
        one->Release();
        factory->Release();
        D3D12_DESCRIPTOR_HEAP_DESC hd{D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, D3D12_DESCRIPTOR_HEAP_FLAG_NONE, 0};
        need(dev->CreateDescriptorHeap(&hd, IID_PPV_ARGS(&rtvs)), "heap");
        need(dev->CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT, IID_PPV_ARGS(&alloc)), "allocator");
        need(dev->CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, alloc, nullptr, IID_PPV_ARGS(&list)), "list");
        need(list->Close(), "close");
        need(dev->CreateFence(0, D3D12_FENCE_FLAG_NONE, IID_PPV_ARGS(&fence)), "fence");
        D3D12_RESOURCE_DESC td{};
        td.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
        td.Width = W;
        td.Height = H;
        td.DepthOrArraySize = td.MipLevels = 1;
        td.Format = sd.Format;
        td.SampleDesc.Count = 1;
        UINT64 bytes = 0;
        dev->GetCopyableFootprints(&td, 0, 1, 0, &at, nullptr, nullptr, &bytes);
        D3D12_RESOURCE_DESC bd{};
        bd.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
        bd.Width = bytes;
        bd.Height = bd.DepthOrArraySize = bd.MipLevels = 1;
        bd.SampleDesc.Count = 1;
        bd.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
        D3D12_HEAP_PROPERTIES hp{};
        hp.Type = D3D12_HEAP_TYPE_READBACK;
        need(dev->CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &bd, D3D12_RESOURCE_STATE_COPY_DEST, nullptr, IID_PPV_ARGS(&back)), "readback");
    }
    void record(const std::function<void()>& what) {
        need(alloc->Reset(), "allocator reset");
        need(list->Reset(alloc, nullptr), "list reset");
        what();
        need(list->Close(), "close");
        ID3D12CommandList* lists[] = {list};
        queue->ExecuteCommandLists(1, lists);
        need(queue->Signal(fence, ++value), "signal");
        for (const uint64_t end = GetTickCount64() + 10000; fence->GetCompletedValue() < value; Sleep(0))
            if (GetTickCount64() > end) need(E_FAIL, "the GPU");
    }
    void move(ID3D12Resource* t, D3D12_RESOURCE_STATES from, D3D12_RESOURCE_STATES to) {
        D3D12_RESOURCE_BARRIER b{};
        b.Transition = {t, 0, from, to};
        list->ResourceBarrier(1, &b);
    }
    // One frame of the game: blue all over, and presented. The pages go in at the Present.
    UINT frame() {
        const UINT i = chain->GetCurrentBackBufferIndex();
        ID3D12Resource* t = nullptr;
        need(chain->GetBuffer(i, IID_PPV_ARGS(&t)), "buffer");
        record([&] {
            move(t, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
            const auto rtv = rtvs->GetCPUDescriptorHandleForHeapStart();
            dev->CreateRenderTargetView(t, nullptr, rtv);
            const float blue[4] = {0x30 / 255.f, 0x60 / 255.f, 0xC0 / 255.f, 1};
            list->ClearRenderTargetView(rtv, blue, 0, nullptr);
            move(t, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
        });
        t->Release();
        need(chain->Present(1, 0), "present");
        for (MSG m; PeekMessageW(&m, nullptr, 0, 0, PM_REMOVE);) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        return i;
    }
    // What the player sees at (x, y) of a frame drawn now: 0xFFRRGGBB.
    uint32_t pixel(uint32_t x, uint32_t y) {
        const UINT i = frame();
        ID3D12Resource* t = nullptr;
        need(chain->GetBuffer(i, IID_PPV_ARGS(&t)), "buffer");
        record([&] {
            move(t, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_COPY_SOURCE);
            D3D12_TEXTURE_COPY_LOCATION to{}, from{};
            to.pResource = back;
            to.Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
            to.PlacedFootprint = at;
            from.pResource = t;
            list->CopyTextureRegion(&to, 0, 0, 0, &from, nullptr);
            move(t, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT);
        });
        t->Release();
        uint8_t* p = nullptr;
        need(back->Map(0, nullptr, reinterpret_cast<void**>(&p)), "map");
        p += y * at.Footprint.RowPitch + x * 4;
        const uint32_t c = 0xFF000000u | p[0] << 16 | p[1] << 8 | p[2];
        back->Unmap(0, nullptr);
        return c;
    }
} g_game;

// The helper's side.
struct Page {
    uint8_t* view = nullptr;
    uint8_t* ring = nullptr;
    uint32_t back = 0, tail = 0;
    HANDLE frameEvent = nullptr;

    static uint8_t* section(const char* name, size_t bytes) {
        HANDLE h = must(CreateFileMappingA(INVALID_HANDLE_VALUE, nullptr, PAGE_READWRITE, 0, static_cast<DWORD>(bytes), name), name);
        return static_cast<uint8_t*>(must(MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, bytes), name));
    }
    static void put(uint8_t* p, size_t at, uint32_t v) { std::memcpy(p + at, &v, 4); }
    void start(const std::string& name) {
        view = section(name.c_str(), surfaceBytes(W, H));
        put(view, kOffMagic, kSurfaceMagic);
        put(view, kOffVersion, kSurfaceVersion);
        put(view, kOffWidth, W);
        put(view, kOffHeight, H);
        put(view, kOffStride, W * 4);
        put(view, kOffMiddle, 1);
        ring = section((name + "-input").c_str(), kInOffEvents + kEvents * kEventBytes);
        put(ring, 0, kInputMagic);
        put(ring, kInOffCapacity, kEvents);
        frameEvent = must(CreateEventA(nullptr, FALSE, FALSE, (name + "-frame").c_str()), "the frame event");
        must(CreateEventA(nullptr, FALSE, FALSE, (name + "-wake").c_str()), "the input event");
    }
    // A picture: clear, with one box of a premultiplied colour.
    void publish(Rect box, uint32_t colour) {
        auto* px = reinterpret_cast<uint32_t*>(view + slotOffset(back, W, H));
        std::fill(px, px + W * H, 0u);
        for (int y = box.top; y < box.bottom; ++y) std::fill(px + y * W + box.left, px + y * W + box.right, colour);
        const Rect whole{0, 0, static_cast<int32_t>(W), static_cast<int32_t>(H)};
        std::memcpy(view + kOffDirty + back * 16, &whole, 16);
        back = reinterpret_cast<std::atomic<uint32_t>*>(view + kOffMiddle)->exchange(back | kFresh) & 3;
        SetEvent(frameEvent);
    }
    std::vector<Event> input() {
        std::vector<Event> got;
        const uint32_t head = reinterpret_cast<std::atomic<uint32_t>*>(ring + kInOffHead)->load();
        for (; tail != head; ++tail) {
            Event e;
            std::memcpy(&e, ring + kInOffEvents + (tail & (kEvents - 1)) * kEventBytes, kEventBytes);
            got.push_back(e);
        }
        reinterpret_cast<std::atomic<uint32_t>*>(ring + kInOffTail)->store(tail);
        return got;
    }
} g_page, g_launcher;

void logLines() {
    takeLog([](const char* s) { std::printf("     %s\n", s); });
}
bool until(const std::function<bool()>& done, unsigned ms = 5000) {
    for (const uint64_t end = GetTickCount64() + ms; GetTickCount64() < end; g_game.frame())
        if (done()) return true;
    return false;
}
bool alike(uint32_t a, uint32_t b) {
    for (int c = 0; c < 24; c += 8)
        if (std::abs(static_cast<int>((a >> c) & 255) - static_cast<int>((b >> c) & 255)) > 2) return false;
    return true;
}
bool shows(uint32_t x, uint32_t y, uint32_t rgb) {
    uint32_t have = 0;
    const bool ok = until([&] { return alike(have = g_game.pixel(x, y), rgb); });
    if (!ok) std::printf("     (%u, %u) is %08X, not %08X\n", x, y, have, rgb);
    return ok;
}

std::vector<Event> g_got;
int count(uint8_t kind, uint32_t a) {
    for (const Event& e : g_page.input()) g_got.push_back(e);
    return static_cast<int>(std::count_if(g_got.begin(), g_got.end(), [&](const Event& e) { return e.kind == kind && (e.a & 0xFF) == a; }));
}
bool comes(uint8_t kind, uint32_t a) { return until([&] { return count(kind, a) > 0; }); }
void settle() {
    until([] { return false; }, 300);
    count(0, 0);
}

void mouseTo(int x, int y) {  // of the game's window
    POINT p{x, y};
    ClientToScreen(g_game.window, &p);
    SetCursorPos(p.x, p.y);
    INPUT in{};
    in.type = INPUT_MOUSE;
    in.mi.dwFlags = MOUSEEVENTF_MOVE;  // a move of nothing: Windows sends WM_MOUSEMOVE
    SendInput(1, &in, sizeof in);
}
void mouseButton(DWORD flag) {
    INPUT in{};
    in.type = INPUT_MOUSE;
    in.mi.dwFlags = flag;
    SendInput(1, &in, sizeof in);
}
void key(WORD vk, bool down) {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
    in.ki.dwFlags = down ? 0 : KEYEVENTF_KEYUP;
    SendInput(1, &in, sizeof in);
}
bool front(HWND w) {
    return until([&] {
        SetForegroundWindow(w);
        return GetForegroundWindow() == w;
    });
}
// A window with a thread and a queue of its own, as another program's has.
HWND otherProgram() {
    static std::atomic<HWND> made{nullptr};
    CreateThread(nullptr, 0, [](void*) -> DWORD {
        made = must(CreateWindowExW(WS_EX_TOOLWINDOW, L"STATIC", L"another program", WS_POPUP | WS_VISIBLE, 900, 100, 80, 80, nullptr, nullptr,
                                    GetModuleHandleW(nullptr), nullptr), "the other window");
        for (MSG m; GetMessageW(&m, nullptr, 0, 0) > 0;) DispatchMessageW(&m);
        return 0;
    }, nullptr, 0, nullptr);
    until([] { return made.load() != nullptr; });
    return made;
}
}  // namespace

int main() {
    wchar_t path[MAX_PATH] = {};
    GetModuleFileNameW(nullptr, path, MAX_PATH);
    std::wstring mark(path);
    mark = mark.substr(0, mark.find_last_of(L"\\/") + 1) + L"vimp-nui-frame-trial.txt";
    DeleteFileW(mark.c_str());  // one left by a run that was stopped

    g_game.start();
    g_page.start("Local\\vimp-nui-gametest");
    expect(shows(100, 100, kBlue), "the game's own frame");
    open("Local\\vimp-nui-gametest", W, H, "Local\\vimp-nui-gametest-frame", "Local\\vimp-nui-gametest-input", "Local\\vimp-nui-gametest-wake");
    setCursorMode(1);  // Windows' cursor: a machine without a mouse shows none, and the page's would start in the middle
    setShown(true);

    // The picture, in the game's frame.
    g_page.publish(Rect{50, 50, 150, 150}, 0xFFE02010u);
    expect(shows(100, 100, 0xFFE02010u), "a page is in the game's frame");
    expect(shows(300, 100, kBlue), "and the game around it");
    g_page.publish(Rect{200, 50, 300, 150}, 0x80800000u);
    expect(shows(250, 100, 0xFF983060u), "half clear, over the game");
    expect(shows(100, 100, kBlue), "what was there before is gone");
    logLines();

    // The input.
    if (!front(g_game.window)) {
        std::printf("FAIL the window cannot come to the front: the input was not tested\n");
        return 1;
    }
    settle();
    g_got.clear();
    key('A', true);
    key('A', false);
    settle();
    expect(count(EV_KEY_DOWN, 'A') == 0, "no page has the keyboard: keys stay the game's");
    setFocus(Focus{true, true, false}, "test");
    mouseTo(100, 100);
    settle();
    g_got.clear();
    key('A', true);
    key('A', false);
    expect(comes(EV_KEY_UP, 'A') && count(EV_KEY_DOWN, 'A') == 1 && count(EV_CHAR, 'a') == 1, "a key: down, its character, up");
    mouseTo(120, 90);
    mouseButton(MOUSEEVENTF_LEFTDOWN);
    mouseButton(MOUSEEVENTF_LEFTUP);
    expect(comes(EV_BUTTON_UP, 0) && count(EV_BUTTON_DOWN, 0) == 1, "a click");
    const auto up = std::find_if(g_got.begin(), g_got.end(), [](const Event& e) { return e.kind == EV_BUTTON_UP; });
    expect(up != g_got.end() && std::abs(up->x - 120) <= 1 && std::abs(up->y - 90) <= 1, "where the mouse is");
    settle();
    expect(count(EV_BUTTON_UP, 0) == 1 && count(EV_KEY_UP, 'A') == 1, "each release once");

    // Dragged out of the window and let go there.
    g_got.clear();
    mouseButton(MOUSEEVENTF_LEFTDOWN);
    expect(comes(EV_BUTTON_DOWN, 0), "a button held");
    mouseTo(static_cast<int>(W) + 60, 90);
    settle();
    expect(count(EV_BUTTON_UP, 0) == 0, "out of the window it is still held");
    mouseButton(MOUSEEVENTF_LEFTUP);
    expect(comes(EV_BUTTON_UP, 0), "let go there, the page gets its release");
    settle();
    expect(count(EV_BUTTON_UP, 0) == 1, "once");

    // Another program comes to the front with a key down (Alt+Tab).
    HWND other = otherProgram();
    front(g_game.window);
    mouseTo(100, 100);
    settle();
    g_got.clear();
    key('W', true);
    expect(comes(EV_KEY_DOWN, 'W'), "a key held");
    expect(count(EV_KEY_UP, 'W') == 0, "the page has it down");
    expect(front(other), "another window in front");
    expect(comes(EV_KEY_UP, 'W'), "the page gets its release");
    key('W', false);
    front(g_game.window);
    settle();
    expect(count(EV_KEY_UP, 'W') == 1, "once");

    // The launcher's page over it (launcherpage.h), while the resource's page keeps asking for everything.
    g_page.publish(Rect{50, 50, 150, 150}, 0xFFE02010u);
    expect(shows(100, 100, 0xFFE02010u), "the resource's page again");
    g_launcher.start("Local\\vimp-nui-gametest-launcher");
    expect(open("Local\\vimp-nui-gametest-launcher", W, H, "Local\\vimp-nui-gametest-launcher-frame", "Local\\vimp-nui-gametest-launcher-input",
                "Local\\vimp-nui-gametest-launcher-wake", Source::Launcher), "the launcher's page is opened");
    g_launcher.publish(Rect{200, 50, 300, 150}, 0xFF20C040u);
    settle();
    expect(!launcherShown() && shows(250, 100, kBlue), "and is not shown before it is asked for");
    front(g_game.window);
    mouseTo(100, 100);
    settle();
    g_got.clear();
    setPageMenuKey(VK_F2);
    key(VK_F2, true);
    key(VK_F2, true);  // auto-repeat
    key(VK_F2, false);
    settle();
    expect(takePageMenuKey() && !takePageMenuKey(), "F2 over a modal page requests the launcher once");
    expect(!count(EV_KEY_DOWN,VK_F2) && !count(EV_KEY_UP,VK_F2), "F2 stays out of the resource");
    key('W', true);
    expect(comes(EV_KEY_DOWN, 'W'), "a key held in the resource's page");
    showLauncher(true, VK_F2);
    expect(shows(250, 100, 0xFF20C040u) && shows(100, 100, kBlue), "the launcher is shown instead of the resource's page");
    expect(comes(EV_KEY_UP, 'W'), "which gets the release of the key it had");
    key('W', false);
    settle();
    g_got.clear();
    std::vector<Event> launcher;
    const auto launcherHas = [&](uint8_t kind, uint32_t a) {
        for (const Event& e : g_launcher.input()) launcher.push_back(e);
        return std::any_of(launcher.begin(), launcher.end(), [&](const Event& e) { return e.kind == kind && (e.a & 0xFF) == a; });
    };
    launcherHas(0, 0);
    launcher.clear();
    setFocus(Focus{true, true, true}, "test");  // what a script does meanwhile
    int cx = 0, cy = 0;
    expect(!cursorPos(cx, cy) && !placeCursor(0.5f, 0.5f), "no script reads or moves the mouse there");
    key('P', true);
    key('P', false);
    mouseTo(220, 90);
    mouseButton(MOUSEEVENTF_LEFTDOWN);
    mouseButton(MOUSEEVENTF_LEFTUP);
    expect(until([&] { return launcherHas(EV_KEY_UP, 'P') && launcherHas(EV_CHAR, 'p') && launcherHas(EV_BUTTON_UP, 0); }), "keys and clicks go to the launcher");
    settle();
    expect(g_got.empty(), "and none of it to the resource's page");
    expect(!takeLauncherKey(), "its key was not pressed");
    key(VK_F2, true);
    key(VK_F2, false);
    expect(until([] { return takeLauncherKey(); }), "F2 asks to close it");
    settle();
    expect(!launcherHas(EV_KEY_DOWN, VK_F2), "without the page's help");
    showLauncher(false);
    expect(shows(100, 100, 0xFFE02010u) && shows(250, 100, kBlue), "closed, the resource's page is back as it was");
    settle();
    g_got.clear();
    launcher.clear();
    key('Q', true);
    key('Q', false);
    expect(comes(EV_KEY_UP, 'Q'), "with the focus it asked for");
    expect(!launcherHas(EV_KEY_DOWN, 'Q'), "and the launcher gets no more");
    showLauncher(true, VK_F2);
    expect(shows(250, 100, 0xFF20C040u), "opened again, its last picture is there at once");
    // Its program ends, and a new picture is announced that is not there: the pages of resources go on.
    open("Local\\vimp-nui-gametest-gone", W, H, "Local\\vimp-nui-gametest-launcher-frame", "Local\\vimp-nui-gametest-launcher-input",
         "Local\\vimp-nui-gametest-launcher-wake", Source::Launcher);
    std::string why;
    expect(until([&] { return launcherLost(why); }), "a launcher without a picture is given up");
    showLauncher(false);
    expect(shows(100, 100, 0xFFE02010u), "alone");
    setFocus(Focus{}, "test");
    settle();
    logLines();
    expect(!failed(why), "nothing failed");
    if (failed(why)) std::printf("     %s\n", why.c_str());
    stop();
    std::printf(g_bad ? "%d FAILED\n" : "all passed\n", g_bad);
    std::fflush(stdout);
    ExitProcess(g_bad ? 1 : 0);
}
