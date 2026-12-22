// ui_kit.h: how VI:MP's in-game interface looks (the identity in docs/IDENTITY.md, design/brand.html).
//
// ViceHook's overlay draws rectangles, Segoe UI text and PNG images, nothing else. The identity needs its own
// typeface (Barlow Condensed) and slanted shapes, so this file renders each string and each shape once with
// GDI+ into a small PNG in %TEMP%\vimp-ui and hands it to ViceHook as a texture (createTexture / drawImage).
// A string is rendered the first time it is drawn; until its texture exists (a few per frame at most) it is
// drawn with ViceHook's own text. The fonts are inside the module (ui_fonts.rc), nothing to install.
//
// It knows nothing about the game: ui.h turns players into the plain *View structs below, and
// ui_preview.cpp draws the same structs on a picture, without the game.
//
// Include at file scope, after the declarations of drawRect, drawText, drawImage and createTexture.
// Everything is in pixels of the game window; `U` is one pixel of the 1080p design.
#pragma once
#include <objidl.h>
namespace Gdiplus { using std::max; using std::min; }
#pragma warning(push)
#pragma warning(disable : 4458)
#include <gdiplus.h>
#pragma warning(pop)
#pragma comment(lib, "gdiplus.lib")

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cwchar>
#include <deque>
#include <map>
#include <string>
#include <vector>

namespace kit {

// ---- the palette (design/vimp.css), 0xRRGGBB ---------------------------------------------------------
// The player's theme (a `theme` from resources.vimp.app, personal.h) may change them once, before anything is drawn
// (setColour); without one they are these.
inline uint32_t kNight0 = 0x0B0914, kNight2 = 0x1C1730, kFlamingo = 0xFF4F8B, kSunset = 0xFF9A4D,
                kAqua = 0x27D3C3, kSun = 0xFFD166, kSand = 0xFFF3E4, kMist = 0xA99FC2, kMist2 = 0x6F668C,
                kOk = 0x3EE0A1, kWarn = 0xFFC247, kDanger = 0xFF5A3C;

// One colour of the palette by its theme.json name (personal::colourNames); false for an unknown name.
inline bool setColour(const std::string& name, uint32_t rgb) {
    struct N { const char* name; uint32_t* at; };
    static const N kAll[] = {{"night0", &kNight0}, {"night2", &kNight2}, {"flamingo", &kFlamingo}, {"sunset", &kSunset},
                             {"aqua", &kAqua},     {"sun", &kSun},       {"sand", &kSand},         {"mist", &kMist},
                             {"mist2", &kMist2},   {"ok", &kOk},         {"warn", &kWarn},         {"danger", &kDanger}};
    for (const N& n : kAll)
        if (name == n.name) return *n.at = rgb & 0xFFFFFF, true;
    return false;
}

inline uint32_t rgba(uint32_t rgb, float a) {
    return (rgb << 8) | static_cast<uint32_t>(std::clamp(a, 0.0f, 1.0f) * 255.0f + 0.5f);
}
inline uint32_t healthColour(float f) { return f > 0.6f ? kOk : (f > 0.3f ? kWarn : kDanger); }
inline uint32_t pingColour(int ms) { return ms < 80 ? kOk : (ms < 160 ? kWarn : kDanger); }

enum Font { SEMI, BOLD, XBOLD, BLACK_IT, kFonts };

// ---- the frame --------------------------------------------------------------------------------------
inline int W = 1920, H = 1080;
inline float U = 1.0f;       // one design pixel (1080p) in window pixels, times ui_scale
inline int g_made = 0;       // textures rendered this frame
inline uint64_t g_now = 0;
constexpr int kPerFrame = 24, kMaxTextures = 6000;

inline float u(float v) { return std::round(v * U); }

inline void rect(float x, float y, float w, float h, uint32_t rgb, float a = 1.0f) {
    if (w <= 0 || h <= 0 || a <= 0.003f) return;
    drawRect(x / W, y / H, w / W, h / H, rgba(rgb, a));
}

// ---- GDI+ and the fonts -------------------------------------------------------------------------------
inline bool g_ready = false, g_failed = false;
inline Gdiplus::PrivateFontCollection* g_fonts = nullptr;
inline Gdiplus::FontFamily* g_family[kFonts] = {};
inline int g_style[kFonts] = {};
inline Gdiplus::Bitmap* g_scratch = nullptr;
inline Gdiplus::Graphics* g_measure = nullptr;
inline std::wstring g_tmp;
inline CLSID g_png{};
inline int g_textures = 0;
inline void (*g_log)(const char*) = nullptr;  // optional: one line per problem

inline void say(const std::string& s) { if (g_log) g_log(s.c_str()); }

inline std::wstring wide(const std::string& s) {
    int n = MultiByteToWideChar(CP_UTF8, 0, s.c_str(), static_cast<int>(s.size()), nullptr, 0);
    std::wstring w(n, L'\0');
    if (n) MultiByteToWideChar(CP_UTF8, 0, s.c_str(), static_cast<int>(s.size()), w.data(), n);
    return w;
}
inline std::string narrow(const std::wstring& w) {
    int n = WideCharToMultiByte(CP_UTF8, 0, w.c_str(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
    std::string s(n, '\0');
    if (n) WideCharToMultiByte(CP_UTF8, 0, w.c_str(), static_cast<int>(w.size()), s.data(), n, nullptr, nullptr);
    return s;
}
inline std::string upper(const std::string& s) {
    std::wstring w = wide(s);
    if (!w.empty()) CharUpperBuffW(w.data(), static_cast<DWORD>(w.size()));
    return narrow(w);
}

// The fonts are RCDATA 101.. in this module (ui_fonts.rc), in this order.
inline bool init() {
    if (g_ready || g_failed) return g_ready;
    g_failed = true;
    Gdiplus::GdiplusStartupInput in;
    ULONG_PTR token = 0;
    if (Gdiplus::GdiplusStartup(&token, &in, nullptr) != Gdiplus::Ok) { say("ui: GDI+ did not start"); return false; }
    HMODULE self = nullptr;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                       reinterpret_cast<LPCWSTR>(&init), &self);
    g_fonts = new Gdiplus::PrivateFontCollection();
    for (int id = 101; id <= 104; ++id) {
        HRSRC r = FindResourceW(self, MAKEINTRESOURCEW(id), MAKEINTRESOURCEW(10) /* RT_RCDATA */);
        HGLOBAL g = r ? LoadResource(self, r) : nullptr;
        if (!g) { say("ui: font resource missing"); return false; }
        g_fonts->AddMemoryFont(LockResource(g), static_cast<INT>(SizeofResource(self, r)));
    }
    // GDI+ names a family by the font's own family name: each weight is a family, except Bold and Italic.
    struct Want { const wchar_t* family; int style; } want[kFonts] = {
        {L"Barlow Condensed SemiBold", Gdiplus::FontStyleRegular},
        {L"Barlow Condensed", Gdiplus::FontStyleBold},
        {L"Barlow Condensed ExtraBold", Gdiplus::FontStyleRegular},
        {L"Barlow Condensed Black", Gdiplus::FontStyleItalic},
    };
    for (int i = 0; i < kFonts; ++i) {
        auto* f = new Gdiplus::FontFamily(want[i].family, g_fonts);
        if (f->GetLastStatus() != Gdiplus::Ok || !f->IsStyleAvailable(want[i].style)) {
            say("ui: font family not found: " + narrow(want[i].family));
            return false;
        }
        g_family[i] = f;
        g_style[i] = want[i].style;
    }
    UINT n = 0, bytes = 0;
    Gdiplus::GetImageEncodersSize(&n, &bytes);
    std::vector<BYTE> buf(bytes);
    auto* enc = reinterpret_cast<Gdiplus::ImageCodecInfo*>(buf.data());
    Gdiplus::GetImageEncoders(n, bytes, enc);
    for (UINT i = 0; i < n; ++i)
        if (wcscmp(enc[i].MimeType, L"image/png") == 0) g_png = enc[i].Clsid;
    // A folder of our own for the textures, one per load of the plugin: ViceHook keeps a texture id (and its
    // decoded picture) per path for the whole game, so after its reload (`reload` in its console, or the move to the
    // game's script thread a minute in) the same path would show what the earlier load drew there (12-16, beta.7:
    // the badge's wordmark came out as an empty sand block). What an earlier game left goes away; another game still
    // running (two instances) keeps its folders.
    wchar_t tmp[MAX_PATH] = {};
    GetTempPathW(MAX_PATH, tmp);
    g_tmp = std::wstring(tmp) + L"vimp-ui";
    CreateDirectoryW(g_tmp.c_str(), nullptr);
    const DWORD pid = GetCurrentProcessId();
    g_tmp += L"\\" + std::to_wstring(pid) + L"-" + std::to_wstring(GetTickCount64());
    WIN32_FIND_DATAW fd;
    std::wstring root = std::wstring(tmp) + L"vimp-ui\\";
    HANDLE h = FindFirstFileW((root + L"*").c_str(), &fd);
    if (h != INVALID_HANDLE_VALUE) {
        do {
            if (!(fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) || fd.cFileName[0] == L'.') continue;
            const DWORD owner = static_cast<DWORD>(wcstoul(fd.cFileName, nullptr, 10));
            if (owner && owner != pid) {
                HANDLE p = OpenProcess(SYNCHRONIZE, FALSE, owner);
                const bool alive = p && WaitForSingleObject(p, 0) == WAIT_TIMEOUT;
                if (p) CloseHandle(p);
                if (alive) continue;
            }
            std::wstring dir = root + fd.cFileName;
            WIN32_FIND_DATAW f2;
            HANDLE h2 = FindFirstFileW((dir + L"\\*.png").c_str(), &f2);
            if (h2 != INVALID_HANDLE_VALUE) {
                do DeleteFileW((dir + L"\\" + f2.cFileName).c_str()); while (FindNextFileW(h2, &f2));
                FindClose(h2);
            }
            RemoveDirectoryW(dir.c_str());
        } while (FindNextFileW(h, &fd));
        FindClose(h);
    }
    CreateDirectoryW(g_tmp.c_str(), nullptr);
    g_scratch = new Gdiplus::Bitmap(8, 8, PixelFormat32bppPARGB);
    g_measure = new Gdiplus::Graphics(g_scratch);
    g_failed = false;
    g_ready = true;
    return true;
}

struct Tex { int id = -1, w = 0, h = 0, pad = 0; float adv = 0; };

// Saves `bmp` and makes it a ViceHook texture.
inline int publish(Gdiplus::Bitmap& bmp) {
    std::wstring path = g_tmp + L"\\" + std::to_wstring(g_textures) + L".png";
    if (bmp.Save(path.c_str(), &g_png, nullptr) != Gdiplus::Ok) return -1;
    ++g_textures;
    ++g_made;
    return createTexture(narrow(path).c_str());
}

inline bool mayRender() { return g_made < kPerFrame && g_textures < kMaxTextures; }

// ---- text ---------------------------------------------------------------------------------------------
// The advance of each character (with `track`, extra space after each, in thousandths of the size).
inline float layout(const std::wstring& w, Font f, int px, int track, std::vector<float>* xs) {
    Gdiplus::Font font(g_family[f], static_cast<Gdiplus::REAL>(px), g_style[f], Gdiplus::UnitPixel);
    Gdiplus::StringFormat fmt(Gdiplus::StringFormat::GenericTypographic());
    fmt.SetFormatFlags(fmt.GetFormatFlags() | Gdiplus::StringFormatFlagsMeasureTrailingSpaces);
    Gdiplus::RectF box;
    if (!track) {
        g_measure->MeasureString(w.c_str(), static_cast<INT>(w.size()), &font, Gdiplus::PointF(0, 0), &fmt, &box);
        return box.Width;
    }
    float x = 0, extra = px * track / 1000.0f;
    for (wchar_t c : w) {
        if (xs) xs->push_back(x);
        g_measure->MeasureString(&c, 1, &font, Gdiplus::PointF(0, 0), &fmt, &box);
        x += box.Width + extra;
    }
    return w.empty() ? 0 : x - extra;
}

inline std::map<std::string, float> g_adv;
inline std::map<std::string, Tex> g_tex;

inline std::string key(const std::string& s, Font f, int px, int track) {
    return s + '\x1f' + std::to_string(f) + '.' + std::to_string(px) + '.' + std::to_string(track);
}

// The width of `s` at `size` pixels.
inline float measure(const std::string& s, float size, Font f, int track = 0) {
    int px = std::max(6, static_cast<int>(size + 0.5f));
    if (s.empty()) return 0;
    if (!init()) return 0.46f * px * static_cast<float>(wide(s).size());
    std::string k = key(s, f, px, track);
    auto it = g_adv.find(k);
    if (it != g_adv.end()) return it->second;
    if (g_adv.size() > 20000) g_adv.clear();
    float a = std::ceil(layout(wide(s), f, px, track, nullptr));
    g_adv[k] = a;
    return a;
}

inline const Tex* textTex(const std::string& s, Font f, int px, int track, uint32_t rgb, bool shadow) {
    std::string k = key(s, f, px, track) + '.' + std::to_string(rgb) + (shadow ? 's' : 'n');
    auto it = g_tex.find(k);
    if (it != g_tex.end()) return &it->second;
    if (!mayRender()) return nullptr;
    std::wstring w = wide(s);
    std::vector<float> xs;
    Tex t;
    t.adv = std::ceil(layout(w, f, px, track, &xs));
    t.pad = px / 4 + 2;
    t.w = static_cast<int>(t.adv) + 2 * t.pad;
    t.h = static_cast<int>(std::ceil(px * 1.2f)) + t.pad;
    Gdiplus::Bitmap bmp(t.w, t.h, PixelFormat32bppARGB);
    Gdiplus::Graphics g(&bmp);
    g.SetSmoothingMode(Gdiplus::SmoothingModeAntiAlias);
    g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHalf);
    Gdiplus::StringFormat fmt(Gdiplus::StringFormat::GenericTypographic());
    Gdiplus::GraphicsPath path;
    auto em = static_cast<Gdiplus::REAL>(px);
    if (!track) {
        path.AddString(w.c_str(), static_cast<INT>(w.size()), g_family[f], g_style[f], em,
                       Gdiplus::PointF(static_cast<Gdiplus::REAL>(t.pad), 0), &fmt);
    } else {
        for (size_t i = 0; i < w.size(); ++i)
            path.AddString(&w[i], 1, g_family[f], g_style[f], em, Gdiplus::PointF(t.pad + xs[i], 0), &fmt);
    }
    if (shadow) {
        // A hard edge one step down and a soft halo, as in the design's text-shadow.
        float o = std::max(1.0f, px / 18.0f);
        Gdiplus::Pen halo(Gdiplus::Color(70, 0, 0, 0), o * 3.0f);
        halo.SetLineJoin(Gdiplus::LineJoinRound);
        g.DrawPath(&halo, &path);
        Gdiplus::Matrix m;
        m.Translate(0, o);
        Gdiplus::GraphicsPath* low = path.Clone();
        low->Transform(&m);
        Gdiplus::SolidBrush dark(Gdiplus::Color(190, 0, 0, 0));
        g.FillPath(&dark, low);
        delete low;
    }
    Gdiplus::SolidBrush ink(Gdiplus::Color(255, (rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF));
    g.FillPath(&ink, &path);
    t.id = publish(bmp);
    return &(g_tex[k] = t);
}

// Draws `s` with its line box's top left at (x, y) (align 1: centred on x; 2: ending at x). Returns its width.
inline float text(const std::string& s, float x, float y, float size, Font f, uint32_t rgb, float a = 1.0f, int align = 0,
                  bool shadow = true, int track = 0) {
    if (s.empty()) return 0;
    int px = std::max(6, static_cast<int>(size + 0.5f));
    float adv = measure(s, static_cast<float>(px), f, track);
    float left = align == 1 ? x - adv / 2 : (align == 2 ? x - adv : x);
    left = std::round(left);
    y = std::round(y);
    const Tex* t = g_ready ? textTex(s, f, px, track, rgb, shadow) : nullptr;
    if (t && t->id >= 0) {
        drawImage(t->id, (left - t->pad) / W, y / H, static_cast<float>(t->w) / W, static_cast<float>(t->h) / H, a);
    } else {
        // Not rendered yet (or GDI+ is missing): ViceHook's own text, about the same size.
        drawText(s.c_str(), left / W, (y + px * 0.08f) / H, px * 0.82f / H, rgba(rgb, a), 0);
    }
    return adv;
}

// ---- shapes ---------------------------------------------------------------------------------------------
// Every slanted edge leans 12 degrees, like the italic of the wordmark.
inline float lean(float h) { return std::round(h * 0.2126f); }

inline std::map<uint64_t, int> g_shapes;

// kind 0: a parallelogram w x h. kind 1: the slanted right end of a plate (a triangle lean(h) wide).
inline int shapeTex(int kind, int w, int h, uint32_t rgb) {
    uint64_t k = (static_cast<uint64_t>(kind) << 60) | (static_cast<uint64_t>(w & 0xFFFF) << 40) |
                 (static_cast<uint64_t>(h & 0xFFFF) << 24) | rgb;
    auto it = g_shapes.find(k);
    if (it != g_shapes.end()) return it->second;
    if (!init() || !mayRender() || w <= 0 || h <= 0) return -1;
    Gdiplus::Bitmap bmp(w, h, PixelFormat32bppARGB);
    Gdiplus::Graphics g(&bmp);
    g.SetSmoothingMode(Gdiplus::SmoothingModeAntiAlias);
    g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHalf);
    Gdiplus::SolidBrush ink(Gdiplus::Color(255, (rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF));
    auto l = static_cast<Gdiplus::REAL>(lean(static_cast<float>(h)));
    auto fw = static_cast<Gdiplus::REAL>(w), fh = static_cast<Gdiplus::REAL>(h);
    if (kind == 0) {
        Gdiplus::PointF p[4] = {{l, 0}, {fw, 0}, {fw - l, fh}, {0, fh}};
        g.FillPolygon(&ink, p, 4);
    } else {
        Gdiplus::PointF p[3] = {{0, 0}, {fw, 0}, {0, fh}};
        g.FillPolygon(&ink, p, 3);
    }
    return g_shapes[k] = publish(bmp);
}

// A parallelogram whose box is (x, y, w, h).
inline void slant(float x, float y, float w, float h, uint32_t rgb, float a = 1.0f) {
    int iw = static_cast<int>(std::round(w)), ih = static_cast<int>(std::round(h));
    int id = shapeTex(0, iw, ih, rgb);
    x = std::round(x); y = std::round(y);
    if (id >= 0) drawImage(id, x / W, y / H, static_cast<float>(iw) / W, static_cast<float>(ih) / H, a);
    else rect(x, y, static_cast<float>(iw), static_cast<float>(ih), rgb, a);
}

// A dark plate whose right end is slanted; `w` includes the slant.
inline void plate(float x, float y, float w, float h, uint32_t rgb, float a) {
    x = std::round(x); y = std::round(y); w = std::round(w); h = std::round(h);
    float l = lean(h);
    int id = shapeTex(1, static_cast<int>(l), static_cast<int>(h), rgb);
    if (id < 0) { rect(x, y, w, h, rgb, a); return; }
    rect(x, y, w - l, h, rgb, a);
    drawImage(id, (x + w - l) / W, y / H, l / W, h / H, a);
}

// The brand's stripe: three slanted bands, flamingo, sunset and aqua (5 : 2 : 1).
inline void stripe(float x, float y, float w, float h, float a = 1.0f) {
    float gap = u(3), unit = (w - 2 * gap) / 8.0f;
    float w1 = std::round(unit * 5), w2 = std::round(unit * 2), w3 = w - w1 - w2 - 2 * gap;
    slant(x, y, w1, h, kFlamingo, a);
    slant(x + w1 + gap, y, w2, h, kSunset, a);
    slant(x + w1 + w2 + 2 * gap, y, w3, h, kAqua, a);
}

// A small slanted square: the dot of a state.
inline void dot(float cx, float cy, float d, uint32_t rgb, float a = 1.0f) {
    slant(cx - d / 2 - lean(d) / 2, cy - d / 2, d + lean(d), d, rgb, a);
}

// ---- the wordmark: VI:MP ----------------------------------------------------------------------------------
inline std::map<uint64_t, Tex> g_logos;

// `size` is the type size; returns the width drawn. The colon is flamingo over aqua unless `mono`.
inline float logo(float x, float y, float size, uint32_t rgb, bool mono, float a = 1.0f) {
    int px = std::max(8, static_cast<int>(size + 0.5f));
    if (!init()) return text("VI:MP", x, y, size, BLACK_IT, rgb, a, 0, false);
    uint64_t k = (static_cast<uint64_t>(px) << 32) | (rgb << 1) | (mono ? 1 : 0);
    auto it = g_logos.find(k);
    if (it == g_logos.end()) {
        if (!mayRender()) return px * 1.9f;
        float vi = layout(L"VI", BLACK_IT, px, 0, nullptr), mp = layout(L"MP", BLACK_IT, px, 0, nullptr);
        float d = std::round(px * 0.17f), gapL = px * 0.07f, gapR = px * 0.09f, sk = lean(d);
        Tex t;
        t.pad = px / 4 + 2;
        t.adv = std::ceil(vi + gapL + d + sk + gapR + mp);
        t.w = static_cast<int>(t.adv) + 2 * t.pad;
        t.h = static_cast<int>(std::ceil(px * 1.2f)) + 2;
        Gdiplus::Bitmap bmp(t.w, t.h, PixelFormat32bppARGB);
        Gdiplus::Graphics g(&bmp);
        g.SetSmoothingMode(Gdiplus::SmoothingModeAntiAlias);
        g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHalf);
        Gdiplus::StringFormat fmt(Gdiplus::StringFormat::GenericTypographic());
        Gdiplus::GraphicsPath path;
        auto em = static_cast<Gdiplus::REAL>(px);
        float ox = static_cast<float>(t.pad);
        path.AddString(L"VI", 2, g_family[BLACK_IT], g_style[BLACK_IT], em, Gdiplus::PointF(ox, 0), &fmt);
        float dx = ox + vi + gapL;
        path.AddString(L"MP", 2, g_family[BLACK_IT], g_style[BLACK_IT], em, Gdiplus::PointF(dx + d + sk + gapR, 0), &fmt);
        auto col = [](uint32_t c) { return Gdiplus::Color(255, (c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF); };
        Gdiplus::SolidBrush ink(col(rgb)), top(col(mono ? rgb : kFlamingo)), low(col(mono ? rgb : kAqua));
        g.FillPath(&ink, &path);
        // The capitals sit between about 0.26 and 0.96 of the size; the two squares are centred there.
        float mid = px * 0.61f, gap = px * 0.15f;
        float y1 = std::round(mid - gap / 2 - d), y2 = std::round(mid + gap / 2);
        Gdiplus::PointF a1[4] = {{dx + sk + sk * 0.6f, y1}, {dx + sk + sk * 0.6f + d, y1}, {dx + sk * 0.6f + d, y1 + d}, {dx + sk * 0.6f, y1 + d}};
        Gdiplus::PointF a2[4] = {{dx + sk, y2}, {dx + sk + d, y2}, {dx + d, y2 + d}, {dx, y2 + d}};
        g.FillPolygon(&top, a1, 4);
        g.FillPolygon(&low, a2, 4);
        t.id = publish(bmp);
        it = g_logos.emplace(k, t).first;
    }
    const Tex& t = it->second;
    if (t.id >= 0) drawImage(t.id, (std::round(x) - t.pad) / W, std::round(y) / H, static_cast<float>(t.w) / W, static_cast<float>(t.h) / H, a);
    return t.adv;
}

inline float logoWidth(float size) {
    int px = std::max(8, static_cast<int>(size + 0.5f));
    if (!init()) return measure("VI:MP", size, BLACK_IT);
    return std::ceil(measure("VI", static_cast<float>(px), BLACK_IT) + measure("MP", static_cast<float>(px), BLACK_IT) + px * 0.37f);
}

// ---- what the interface shows -------------------------------------------------------------------------------
constexpr float kPlateA = 0.78f;

inline void begin(int w, int h, float scale, uint64_t now) {
    W = std::max(320, w);
    H = std::max(200, h);
    U = static_cast<float>(H) / 1080.0f * scale;
    g_made = 0;
    g_now = now;
}

inline std::string metres(float m) {
    char b[32];
    if (m < 1000) snprintf(b, sizeof b, "%.0f m", m);
    else snprintf(b, sizeof b, "%.1f km", m / 1000);
    return b;
}

// A name tag: the plate's bottom centre goes at (sx, sy).
struct TagView {
    std::string name, state;     // state: "" or a word ("armed")
    uint32_t accent = kSand;    // the slanted edge and the state's colour
    bool down = false;           // without life: the name in red
    float health = -1;           // 0..1, or -1 unknown
    float dist = 0;
    float sx = 0, sy = 0;
    float k = 1, fade = 1;       // size (near 1, far 0.75) and opacity
    bool talking = false;        // their voice is coming in: an aqua edge and moving bars
    bool typing = false;         // they have the chat open to write: three dots over the plate's right end
};

// Three dots that rise in turn, in a small dark bubble whose bottom right corner is at (right, bottom); `h` tall.
inline void typingDots(float right, float bottom, float h, float a) {
    float d = std::max(2.0f, std::round(h * 0.22f)), gap = std::max(2.0f, std::round(d * 0.8f)), pad = std::round(h * 0.34f);
    float w = 3 * d + 2 * gap + 2 * pad, x = std::round(right - w), y = std::round(bottom - h);
    rect(x, y, w, h, kNight0, kPlateA * a);
    rect(x, y + h - std::max(1.0f, std::round(h * 0.08f)), w, std::max(1.0f, std::round(h * 0.08f)), kSand, a);
    for (int i = 0; i < 3; ++i) {
        float ph = static_cast<float>((g_now + i * 180) % 900) / 900.0f;
        float lift = ph < 0.35f ? std::round(std::sin(ph / 0.35f * 3.1415927f) * d * 0.7f) : 0;
        rect(x + pad + i * (d + gap), std::round(y + (h - d) / 2 - lift), d, d, kSand, a * (lift > 0 ? 1.0f : 0.6f));
    }
}

// Three bars that move while someone talks, `h` tall with their middle at cy, from x. Returns the width.
inline float voiceBars(float x, float cy, float h, uint32_t rgb, float a, uint32_t seed) {
    float bw = std::max(2.0f, std::round(h * 0.2f)), gap = std::max(1.0f, std::round(h * 0.13f));
    for (int i = 0; i < 3; ++i) {
        float ph = static_cast<float>((g_now + seed * 97 + i * 211) % 700) / 700.0f * 6.2831853f;
        float bh = std::round(h * (0.35f + 0.65f * std::fabs(std::sin(ph + i))));
        rect(x + i * (bw + gap), std::round(cy - bh / 2), bw, bh, rgb, a);
    }
    return 3 * bw + 2 * gap;
}

inline void tag(const TagView& v) {
    float k = v.k, a = v.fade;
    // Sizes go in steps of two pixels, so a player walking away does not need a texture per pixel.
    auto step = [](float s) { return std::max(8.0f, std::round(s / 2.0f) * 2.0f); };
    float nameSize = step(25 * U * k), subSize = step(15 * U * k);
    float ph = std::round(nameSize * 1.36f), padX = std::round(nameSize * 0.56f), edge = std::max(3.0f, std::round(nameSize * 0.24f));
    float nameW = measure(v.name, nameSize, BOLD);
    float pw = nameW + 2 * padX + lean(ph);
    float barH = v.health >= 0 ? std::max(2.0f, std::round(4 * U * k)) : 0, gap = std::max(1.0f, std::round(2 * U * k));
    std::string st = upper(v.state), d = metres(v.dist);
    int track = 110;
    float stW = st.empty() ? 0 : measure(st, subSize, BOLD, track), sepW = st.empty() ? 0 : measure(" · ", subSize, BOLD);
    float dW = measure(d, subSize, BOLD, 40);
    float subPad = std::round(subSize * 0.5f), subH = std::round(subSize * 1.3f), subW = stW + sepW + dW + 2 * subPad;
    float total = ph + (barH > 0 ? gap + barH : 0) + gap + subH;
    float x = std::round(v.sx - pw / 2), y = std::round(v.sy - total);

    plate(x + edge * 0.5f, y, pw - edge * 0.5f, ph, kNight0, kPlateA * a);
    slant(x - lean(ph) * 0.5f, y, edge + lean(ph), ph, v.talking ? kAqua : v.accent, a);
    if (v.talking) {
        // Bars before the plate, as a speaker would show them.
        float bh = std::round(ph * 0.62f), bw = 3 * std::max(2.0f, std::round(bh * 0.2f)) + 2 * std::max(1.0f, std::round(bh * 0.13f));
        voiceBars(x - lean(ph) * 0.5f - u(8) * k - bw, y + ph / 2, bh, kAqua, a, static_cast<uint32_t>(v.name.size()));
    }
    text(v.name, x + edge + padX, y + (ph - nameSize * 1.2f) / 2, nameSize, BOLD, v.down ? kDanger : kSand, a, 0, true);
    if (v.typing) typingDots(x + pw - lean(ph) * 0.5f, y - std::max(2.0f, std::round(3 * U * k)), std::round(ph * 0.62f), a);
    float yy = y + ph;
    if (barH > 0) {
        yy += gap;
        float bw = pw - lean(ph);
        rect(x, yy, bw, barH, 0xFFFFFF, 0.24f * a);
        rect(x, yy, std::round(bw * std::clamp(v.health, 0.0f, 1.0f)), barH, healthColour(v.health), a);
        yy += barH;
    }
    yy += gap;
    float sx0 = std::round(v.sx - subW / 2);
    rect(sx0, yy, subW, subH, kNight0, 0.62f * a);
    float tx = sx0 + subPad, ty = yy + (subH - subSize * 1.2f) / 2;
    if (!st.empty()) {
        tx += text(st, tx, ty, subSize, BOLD, v.accent == kSand ? kSand : v.accent, a, 0, false, track);
        tx += text(" · ", tx, ty, subSize, BOLD, kMist, a, 0, false);
    }
    text(d, tx, ty, subSize, BOLD, kSand, a, 0, false, 40);
}

// The player list, top right.
struct RowView {
    std::string name, state;
    uint32_t colour = kOk;       // the dot; the state takes it too unless it is the plain one
    bool down = false, me = false;
    float health = -1, dist = -1;
    bool talking = false;        // moving bars instead of the dot
    bool away = false;           // in the server, out of range: the name fainter
};

inline void playerList(const std::vector<RowView>& rows, size_t more, const std::string& title, const std::string& summary,
                       const std::string& keyName) {
    float w = u(430), pad = u(14), rowH = u(31), x = W - u(24) - w, y = u(40);
    float band = u(4), headH = u(46);
    float footH = more ? u(30) : u(8);
    float h = band + headH + (rows.empty() ? rowH : rows.size() * rowH) + footH;
    rect(x, y, w, h, kNight0, kPlateA);
    stripe(x, y, w, band);
    float ty = y + band;
    text(title, x + pad, ty + u(7), u(26), BLACK_IT, kSand, 1, 0, false);
    // The key, as a small chip at the right end, and the count before it.
    float right = x + w - pad;
    if (!keyName.empty()) {
        float kw = measure(keyName, u(15), BOLD, 60) + u(10);
        rect(right - kw, ty + u(14), kw, u(19), kMist, 1);
        text(keyName, right - kw / 2, ty + u(14), u(15), BOLD, kNight0, 1, 1, false, 60);
        right -= kw + u(8);
    }
    text(upper(summary), right, ty + u(13), u(16), SEMI, kMist, 1, 2, false, 80);
    float ry = ty + headH;
    if (rows.empty()) {
        text("Nobody near yet", x + pad, ry + u(4), u(18), SEMI, kMist, 1, 0, false);
    }
    for (size_t i = 0; i < rows.size(); ++i) {
        const RowView& r = rows[i];
        if (i % 2 == 1) rect(x, ry, w, rowH, 0xFFFFFF, 0.04f);
        float cy = ry + rowH / 2;
        if (r.talking) voiceBars(x + pad - u(1), cy, u(14), kAqua, 1, static_cast<uint32_t>(i));
        else dot(x + pad + u(4), cy, u(8), r.colour);
        float colDist = u(58), colBar = u(62), g = u(10);
        float rx = x + w - pad;
        if (r.dist >= 0) text(metres(r.dist), rx, cy - u(17) * 0.62f, u(17), SEMI, kMist, 1, 2, false, 20);
        rx -= colDist;
        if (r.health >= 0) {
            rect(rx - colBar, cy - u(2), colBar, u(4), 0xFFFFFF, 0.18f);
            rect(rx - colBar, cy - u(2), std::round(colBar * std::clamp(r.health, 0.0f, 1.0f)), u(4), healthColour(r.health), 1);
        }
        rx -= colBar + g;
        float stW = 0;
        if (!r.state.empty()) {
            std::string st = upper(r.state);
            uint32_t c = (r.colour == kOk || r.colour == kSun) ? kMist : r.colour;
            stW = text(st, rx, cy - u(14) * 0.62f, u(14), BOLD, c, 1, 2, false, 100) + g;
        }
        // The name, cut to what is left.
        float nx = x + pad + u(24), maxW = rx - stW - nx;
        std::wstring name = wide(r.name);
        bool cut = false;
        while (name.size() > 2 && measure(narrow(name) + (cut ? "…" : ""), u(20), SEMI) > maxW) { name.pop_back(); cut = true; }
        text(narrow(name) + (cut ? "…" : ""), nx, cy - u(20) * 0.62f, u(20), SEMI, r.down ? kDanger : (r.me ? kSun : (r.away ? kMist : kSand)), 1, 0, false);
        ry += rowH;
    }
    if (more) {
        char b[48];
        snprintf(b, sizeof b, "AND %zu MORE", more);
        text(b, x + pad, ry + u(5), u(15), SEMI, kMist2, 1, 0, false, 80);
    }
}

// A text cut into lines no wider than `max` (at its newlines, else between words, else anywhere), at most
// `most` of them: what does not fit ends the last one with "...".
inline std::vector<std::string> wrap(const std::string& s, float size, Font f, float max, size_t most) {
    std::vector<std::string> out;
    std::string line;
    size_t i = 0;
    auto fits = [&](const std::string& t) { return measure(t, size, f, 20) <= max; };
    while (i < s.size() && out.size() <= most) {
        if (s[i] == '\n') {
            out.push_back(line);
            line.clear();
            ++i;
            continue;
        }
        size_t end = s.find_first_of(" \n", i + 1);
        if (end == std::string::npos) end = s.size();
        std::string word = s.substr(i, end - i);
        if (fits(line + word)) {
            line += word;
            i = end;
        } else if (!line.empty()) {
            out.push_back(line);
            line.clear();
            if (s[i] == ' ') ++i;
        } else {  // one word wider than a line: its first characters, whole (UTF-8)
            size_t n = 0;
            while (n < word.size()) {
                size_t next = n + 1;
                while (next < word.size() && (static_cast<unsigned char>(word[next]) & 0xC0) == 0x80) ++next;
                if (n && !fits(word.substr(0, next))) break;
                n = next;
            }
            out.push_back(word.substr(0, n));
            i += n;
        }
    }
    if (!line.empty()) out.push_back(line);
    if (out.size() > most) {
        out.resize(most);
        out.back() += "...";
    }
    return out;
}

// Join / load flow: same panels as menu and the player list (stripe, plates, caps labels).
struct JoinScreenView {
    int phase = 0;  // 0 connecting, 1 deferral, 2 downloading, 3 starting, 4 spawning, 5 refused
    std::string server;
    std::string player;
    std::string headline;
    std::string detail;
    float progress = 0.f;
    size_t resourceCount = 0;
    std::vector<std::string> log;
};

inline std::string shortJoinPath(const std::string& s, size_t max = 72) {
    if (s.size() <= max) return s;
    return "..." + s.substr(s.size() - max + 3);
}

inline void joinScreen(const JoinScreenView& v) {
    rect(0, 0, W, H, kNight0, 0.86f);
    const float w = std::min(u(780), W - u(48));
    const float pad = u(22);
    const float band = u(5);
    const float headH = u(118);
    const bool refused = v.phase == 5;
    const float inner = w - 2 * pad;
    const float inset = u(16);
    const float font = refused ? u(22) : u(19);
    const float lineH = font + u(5);
    const std::string detail = v.detail.empty() ? (refused ? "The server refused the connection." : "Waiting…") : v.detail;
    const auto lines = wrap(detail, font, SEMI, inner - 2 * inset, 5);
    const float statusH = u(46) + lineH * static_cast<float>(lines.size());
    constexpr size_t logLines = 7;
    const size_t rows = refused ? std::min(logLines, v.log.size()) : logLines;
    const float logH = rows ? u(52) + static_cast<float>(rows) * u(24) : 0;
    const float h = band + headH + (refused ? 0 : u(98)) + statusH + logH + pad;
    const float x = std::round((W - w) / 2);
    const float y = std::round((H - h) / 2);
    const uint32_t accent = v.phase == 5 ? kDanger : kFlamingo;
    const uint32_t detailCol = v.phase == 5 ? kDanger : kAqua;

    rect(x, y, w, h, kNight0, 0.94f);
    stripe(x, y, w, band);
    float ty = y + band;
    logo(x + w - pad - logoWidth(u(20)), ty + u(14), u(20), kMist2, true);

    const std::string mode =
        v.phase == 5 ? "REFUSED" : (v.phase >= 4 ? "SPAWN" : (v.phase >= 2 ? "RESOURCES" : (v.phase == 1 ? "QUEUE" : "NETWORK")));
    text(upper(mode), x + pad, ty + u(16), u(14), BOLD, detailCol, 1, 0, false, 120);
    const std::string title = v.headline.empty() ? "CONNECTING" : upper(v.headline);
    text(title, x + pad, ty + u(36), u(34), BLACK_IT, kSand, 1, 0, false, 18);
    if (!v.server.empty())
        text(v.server, x + pad, ty + u(78), u(18), SEMI, kMist, 1, 0, false, 20);
    if (!v.player.empty())
        text(v.player, x + pad + measure(v.server, u(18), SEMI, 20) + u(14), ty + u(78), u(16), SEMI, kMist2, 1, 0, false, 20);

    ty += headH;
    // A full progress bar on a refusal looks like a successful join.
    if (!refused) {
        rect(x + pad, ty, inner, 1, kNight2, 1);
        const float progress = std::clamp(v.progress, 0.f, 1.f);
        const std::string pct = std::to_string(static_cast<int>(std::round(progress * 100))) + "%";
        const std::string count = std::to_string(v.resourceCount);
        text("PROGRESS", x + pad, ty + u(14), u(12), BOLD, kMist2, 1, 0, false, 80);
        text(pct, x + pad, ty + u(30), u(28), BOLD, kSand, 1, 0, false, 10);
        const float right = x + w - pad;
        text("RESOURCES", right - measure("RESOURCES", u(12), BOLD, 80), ty + u(14), u(12), BOLD, kMist2, 1, 0, false, 80);
        text(count, right - measure(count, u(28), BOLD, 10), ty + u(30), u(28), BOLD, kSand, 1, 0, false, 10);
        const float barY = ty + u(74);
        rect(x + pad, barY, inner, u(5), kMist2, 0.45f);
        rect(x + pad, barY, inner * std::max(progress, 0.02f), u(5), accent, 1);
        float pulse = 0.55f + 0.45f * std::fabs(std::sin(static_cast<float>(g_now % 1400) / 1400.f * 3.14159f));
        dot(x + pad - u(16), barY + u(2.5f), u(8), accent, pulse);
        ty += u(98);
    }

    rect(x + pad, ty, inner, statusH, detailCol, 0.08f);
    rect(x + pad, ty, u(4), statusH, detailCol, 1);
    text(refused ? "REASON" : "STATUS", x + pad + inset, ty + u(12), u(13), BOLD, detailCol, 1, 0, false, 100);
    float dy = ty + u(32);
    for (const auto& line : lines) {
        text(line, x + pad + inset, dy, font, SEMI, kSand, 1, 0, false, 12);
        dy += lineH;
    }
    if (!rows) return;
    ty += statusH + u(16);
    rect(x + pad, ty, inner, 1, kNight2, 1);
    ty += u(12);
    text("SESSION LOG", x + pad, ty, u(12), BOLD, kMist2, 1, 0, false, 140);
    ty += u(22);
    const size_t n = v.log.size();
    const size_t start = n > logLines ? n - logLines : 0;
    if (n == 0)
        text("Waiting for the server…", x + pad, ty, u(16), SEMI, kMist2, 1, 0, false, 12);
    for (size_t i = start; i < n; ++i) {
        const bool cur = i + 1 == n;
        text(shortJoinPath(v.log[i], 86), x + pad, ty, u(16), SEMI, cur ? kSand : kMist, 1, 0, false, 12);
        ty += u(24);
    }
}

// The connection badge, bottom left: the wordmark on a light block, then the server.
struct BadgeView {
    int link = 1;                // 0 joining, 1 connected, 2 no answer, 3 refused, 4 left (the server stopped answering),
                                 // 5 offline (lobby.h: no server picked; `reason` is the key that opens the list)
    std::string server, name, reason;
    int ping = 0;
    std::string ver;             // "v0.2.7": this client's, plus the server's when it differs
    bool verWarn = false;        // the server runs another version
};

// How far the badge and the chat above it are lifted (pixels): the game's minimap, shown for a while with the down
// arrow, sits bottom left under them (ui.h, map_lift).
inline float g_bottomLift = 0;

inline void badge(const BadgeView& v) {
    float h = u(40), x = u(24), y = H - u(24) - h - g_bottomLift, size = u(19);
    float lw = logoWidth(u(26));
    float logoBox = u(11) + lw + u(10) + lean(h);
    uint32_t c = v.link == 1 ? kOk : (v.link == 0 ? kWarn : (v.link == 5 ? kMist : kDanger));
    float pulse = v.link == 1 || v.link == 5 ? 1.0f : 0.5f + 0.5f * std::fabs(std::sin(static_cast<float>(g_now % 1600) / 1600.f * 3.14159f));
    std::string main, extra, ping;
    switch (v.link) {
        case 0: main = "Connecting to " + v.server; break;
        case 2: main = "No answer from " + v.server; break;
        case 3: main = "Refused: " + v.reason; break;
        case 4: main = "Disconnected from " + v.server; break;
        case 5: main = "Offline · " + v.reason + " servers"; extra = v.name; break;
        default: main = v.server; extra = v.name; ping = std::to_string(v.ping) + " ms";
    }
    // What the server says while it decides (link 0), and a refusal too long for the badge, go above it.
    const float room = std::min(u(760), W - 2 * x - u(28));
    std::vector<std::string> said;
    if (v.link == 0 && !v.reason.empty()) said = wrap(v.reason, u(19), SEMI, room, 8);
    if (v.link == 3 && (v.reason.find('\n') != std::string::npos || measure(main, size, SEMI, 20) > room)) {
        main = "Refused by " + v.server;
        said = wrap(v.reason, u(19), SEMI, room, 8);
    }
    if (!said.empty()) {
        const float lineH = u(27), pad = u(14);
        float wide = 0;
        for (const auto& l : said) wide = std::max(wide, measure(l, u(19), SEMI, 20));
        const float tall = said.size() * lineH + u(12), top = y - u(6) - tall;
        plate(x, top, wide + 2 * pad, tall, kNight0, 0.86f);
        float ly = top + u(6) + (lineH - u(19) * 1.2f) / 2;
        for (const auto& l : said) {
            text(l, x + pad, ly, u(19), SEMI, kSand, 1, 0, false, 20);
            ly += lineH;
        }
    }
    float g = u(14), dotD = u(9);
    float wMain = measure(main, size, SEMI, 20), wExtra = extra.empty() ? 0 : measure(extra, size, SEMI, 20) + g;
    float wPing = ping.empty() ? 0 : measure(ping, size, BOLD, 20) + g;
    float wVer = v.ver.empty() ? 0 : measure(v.ver, u(15), SEMI, 20) + g;
    float datW = lean(h) + u(12) + dotD + g + wMain + wExtra + wPing + wVer + u(16);
    rect(x + logoBox - lean(h), y, datW, h, kNight0, 0.86f);
    plate(x, y, logoBox, h, kSand, 1);
    logo(x + u(11), y + (h - u(26) * 1.2f) / 2, u(26), kNight0, true);
    float tx = x + logoBox + u(12), ty = y + (h - size * 1.2f) / 2;
    dot(tx + dotD / 2, y + h / 2, dotD, c, pulse);
    tx += dotD + g;
    tx += text(main, tx, ty, size, SEMI, kSand, 1, 0, false, 20);
    if (!extra.empty()) tx += g + text(extra, tx + g, ty, size, SEMI, kMist, 1, 0, false, 20);
    if (!ping.empty()) tx += g + text(ping, tx + g, ty, size, BOLD, pingColour(v.ping), 1, 0, false, 20);
    if (!v.ver.empty()) text(v.ver, tx + g, ty + u(2), u(15), SEMI, v.verWarn ? kWarn : kMist, 1, 0, false, 20);
}

// The connection-lost box, centred in the upper third (netlost.h): the server stopped answering, and we leave in
// `left` seconds unless it answers again; `dropped`: we left. A bar under the text runs down with the time.
struct LostView {
    std::string server;
    int left = 0;            // whole seconds to go
    float frac = 1.0f;       // the time left, 1 to 0 (the bar)
    bool dropped = false;    // the countdown ran out: disconnected
};

inline void lostBox(const LostView& v) {
    const std::string title = v.dropped ? "DISCONNECTED" : "CONNECTION LOST";
    const std::string line = v.dropped
        ? v.server + " stopped answering. Join again from the launcher."
        : "No answer from " + v.server + ". " + std::string("Disconnecting") + " in " +
              std::to_string(v.left) + " s unless it comes back.";
    const float tSize = u(30), lSize = u(21), pad = u(26), edge = u(8);
    const float wide = std::max(measure(title, tSize, XBOLD, 40), measure(line, lSize, SEMI, 15)) + 2 * pad + edge;
    const float h = u(132), x = std::round((W - wide) / 2), y = std::round(H * 0.22f);
    // The plate leans as its red edge does, both ends: at this height a straight left side left a dark corner
    // above the edge and the edge out of the plate below it.
    slant(x - lean(h) * 0.5f, y, wide + lean(h), h, kNight0, 0.9f);
    slant(x - lean(h) * 0.5f, y, edge + lean(h), h, kDanger, 1);
    float tx = x + edge + pad;
    text(title, tx, y + u(20), tSize, XBOLD, kSand, 1, 0, false, 40);
    text(line, tx, y + u(66), lSize, SEMI, kSand, 1, 0, false, 15);
    if (!v.dropped) {
        const float bw = wide - edge - 2 * pad - lean(h), by = y + h - u(22);
        rect(tx, by, bw, u(5), kMist2, 0.6f);
        rect(tx, by, std::round(bw * std::clamp(v.frac, 0.0f, 1.0f)), u(5), kDanger, 1);
    }
}

// Notices, top left: a slanted coloured edge and a dark plate. `strong` (a name) goes first, heavier.
struct Notice { std::string strong, rest; uint32_t colour; uint64_t born; };
inline std::deque<Notice> g_notices;
constexpr uint64_t kNoticeMs = 5000, kNoticeFade = 400;

inline void notify(const std::string& strong, const std::string& rest, uint32_t colour) {
    if (g_notices.size() >= 5) g_notices.pop_front();
    g_notices.push_back({strong, rest, colour, g_now});
}

inline void notices() {
    while (!g_notices.empty() && g_now - g_notices.front().born > kNoticeMs) g_notices.pop_front();
    float x = u(24), y = u(40), h = u(38), size = u(21), edge = u(7);
    for (auto it = g_notices.rbegin(); it != g_notices.rend(); ++it) {  // the newest on top
        uint64_t age = g_now - it->born;
        float a = age < 150 ? age / 150.0f : (age > kNoticeMs - kNoticeFade ? (kNoticeMs - age) / static_cast<float>(kNoticeFade) : 1.0f);
        if (it != g_notices.rbegin()) a *= 0.8f;
        float wS = it->strong.empty() ? 0 : measure(it->strong, size, XBOLD, 15) + measure(" ", size, SEMI);
        float wR = measure(it->rest, size, SEMI, 15);
        float w = edge + u(13) + wS + wR + u(16) + lean(h);
        plate(x + edge * 0.5f, y, w - edge * 0.5f, h, kNight0, 0.84f * a);
        slant(x - lean(h) * 0.5f, y, edge + lean(h), h, it->colour, a);
        float tx = x + edge + u(13), ty = y + (h - size * 1.2f) / 2;
        if (!it->strong.empty()) { text(it->strong, tx, ty, size, XBOLD, kSand, a, 0, false, 15); tx += wS; }
        text(it->rest, tx, ty, size, SEMI, kSand, a, 0, false, 15);
        y += h + u(6);
    }
}

// The chat's lines, kept to draw (chatBox, bottom left above the badge) and to scroll back through.
// kind: what it is (chatBox draws each kind its own way).
enum ChatKind { CHAT_PLAYER, CHAT_SYSTEM, CHAT_NOTE, CHAT_ME };
struct ChatLine {
    std::string name, body;  // name "": a system line
    uint32_t colour;
    uint64_t born;
    int kind = CHAT_PLAYER;
    std::string stamp;       // "14:05", the local time it came
    // chatBox's rows for this line, kept until the width or the size changes.
    std::vector<std::string> rows;
    float rowsW = -1, rowsSize = -1;
};
inline std::deque<ChatLine> g_chat;
constexpr uint64_t kChatMs = 14000;
constexpr size_t kChatKept = 200;  // lines kept to scroll back through (40 before)

inline uint32_t nameColour(uint32_t id) {
    const uint32_t c[] = {kAqua, kSunset, kFlamingo, kSun};  // not static: a theme may change them (setColour)
    return c[id % 4];
}

inline std::string clockStamp() {
    SYSTEMTIME t;
    GetLocalTime(&t);
    char b[8];
    snprintf(b, sizeof b, "%02d:%02d", t.wHour, t.wMinute);
    return b;
}

inline void chatPush(ChatLine l) {
    while (g_chat.size() >= kChatKept) g_chat.pop_front();
    l.stamp = clockStamp();
    g_chat.push_back(std::move(l));
}

inline void chatLine(const std::string& name, const std::string& body, uint32_t colour) {
    ChatLine l{name, body, colour, g_now};
    l.kind = name.empty() ? CHAT_SYSTEM : CHAT_PLAYER;
    // "/me waves" from a player: drawn as "* Name waves" (the classic look shows the line as it came).
    if (!name.empty() && body.size() > 4 && (body[0] == '/') && (body[1] == 'm' || body[1] == 'M') &&
        (body[2] == 'e' || body[2] == 'E') && body[3] == ' ' && body.find_first_not_of(' ', 4) != std::string::npos)
        l.kind = CHAT_ME;
    chatPush(std::move(l));
}

// An answer of ours (a command's), only in this game: a small tag ("HELP", "TP") and the text.
inline void chatNote(const std::string& tag, const std::string& body, uint32_t colour = kAqua) {
    ChatLine l{tag, body, colour, g_now};
    l.kind = CHAT_NOTE;
    chatPush(std::move(l));
}

// Text in ViceHook's own face (Segoe UI SemiBold), for what players type: every new string drawn with `text`
// costs a texture that is never freed, and a chat or its entry line makes new strings all the time.
inline std::map<std::string, float> g_plainAdv;
inline Gdiplus::FontFamily* g_segoe = nullptr;

inline float plainMeasure(const std::string& s, float size) {
    if (s.empty()) return 0;
    int px = std::max(6, static_cast<int>(size + 0.5f));
    std::string k = s + '\x1f' + std::to_string(px);
    auto it = g_plainAdv.find(k);
    if (it != g_plainAdv.end()) return it->second;
    float a = 0.5f * px * static_cast<float>(wide(s).size());
    if (init()) {
        if (!g_segoe) g_segoe = new Gdiplus::FontFamily(L"Segoe UI Semibold");
        if (g_segoe->IsAvailable()) {
            Gdiplus::Font font(g_segoe, static_cast<Gdiplus::REAL>(px), Gdiplus::FontStyleRegular, Gdiplus::UnitPixel);
            Gdiplus::StringFormat fmt(Gdiplus::StringFormat::GenericTypographic());
            fmt.SetFormatFlags(fmt.GetFormatFlags() | Gdiplus::StringFormatFlagsMeasureTrailingSpaces);
            Gdiplus::RectF box;
            std::wstring w = wide(s);
            g_measure->MeasureString(w.c_str(), static_cast<INT>(w.size()), &font, Gdiplus::PointF(0, 0), &fmt, &box);
            a = std::ceil(box.Width);
        }
    }
    if (g_plainAdv.size() > 4000) g_plainAdv.clear();
    g_plainAdv[k] = a;
    return a;
}

// plainWarm (ui.h, once we are in a server): the players' chat face loaded before anyone writes, not in the
// frame that draws the first line (the beta.8 test: our pass took 549 ms the frame inuckles's "ç" came). Measures
// and draws, all but invisible, a line with the accents a chat has, at the chat's size. Returns the ms it took here
// (the drawing itself is ViceHook's, later in the frame).
inline uint64_t plainWarm() {
    uint64_t t0 = GetTickCount64();
    float px = std::max(6.0f, std::round(std::round(u(21)) * 0.86f));
    static const char* kSample = "Hola \xC3\xA1\xC3\xA9\xC3\xAD\xC3\xB3\xC3\xBA \xC3\xB1 \xC3\xA7 \xC2\xBF? \xC2\xA1! \xE2\x82\xAC";
    plainMeasure(kSample, px);
    drawText(kSample, 0.0f, 0.0f, px / H, rgba(0x000000, 1.0f / 255.0f), 0);
    return GetTickCount64() - t0;
}

// Draws `s` with its line box's top left at (x, y), with a dark edge one pixel down. Returns its width.
inline float plain(const std::string& s, float x, float y, float size, uint32_t rgb, float a = 1.0f) {
    if (s.empty()) return 0;
    float px = std::max(6.0f, std::round(size));
    drawText(s.c_str(), (x + 1) / W, (y + 1) / H, px / H, rgba(0x000000, 0.75f * a), 0);
    drawText(s.c_str(), x / W, y / H, px / H, rgba(rgb, a), 0);
    return plainMeasure(s, px);
}

// ---- the chat ---------------------------------------------------------------------------------------------------
// The lines on dark plates with a slanted edge in the sender's colour, long ones in several rows; the entry bar with
// a SAY / CMD chip, the brand's stripe under it, a cursor that moves, the selection, and the commands that fit what
// is typed. While typing: more lines, their times, scrolling back (PgUp/PgDn) and one picked to copy (Ctrl+Up/Down).
struct ChatHint { std::string name, args, what; bool server = false; };

struct ChatView {
    bool typing = false;
    std::string entry;            // UTF-8
    size_t cur = 0, selLo = 0, selHi = 0;  // byte offsets; selLo == selHi: nothing selected
    size_t maxChars = 150;
    uint64_t lastEdit = 0;        // the caret stays lit a moment after a key
    int lines = 7, linesTyping = 12;
    int scroll = 0;               // lines back from the newest
    int pick = -1;                // the picked line, counted back from the newest (-1: none)
    std::vector<ChatHint> hints;  // the commands that fit the first word (or the one being given its arguments)
    int hintSel = 0;
    bool hintUsage = false;       // the hint is the usage of the command typed, not a list to pick from
    std::string flash;            // "COPIED", "PASTED 12": in the bar for a moment
    uint64_t flashAt = 0;
    float width = 660;            // design pixels
};

// `s` cut into rows (between words, else anywhere) at most `first` wide for the first and `rest` for the others, in
// the players' face (plainMeasure).
inline std::vector<std::string> plainWrap(const std::string& s, float size, float first, float rest) {
    std::vector<std::string> out;
    if (plainMeasure(s, size) <= first) { out.push_back(s); return out; }
    std::string line;
    size_t i = 0;
    auto max = [&] { return out.empty() ? first : rest; };
    while (i < s.size() && out.size() < 12) {
        size_t end = s.find(' ', i + 1);
        if (end == std::string::npos) end = s.size();
        std::string word = s.substr(i, end - i);
        if (plainMeasure(line + word, size) <= max()) {
            line += word;
            i = end;
        } else if (!line.empty()) {
            out.push_back(line);
            line.clear();
            if (s[i] == ' ') ++i;
        } else {  // one word wider than a row: as much of it as fits, whole characters
            size_t n = 0;
            while (n < word.size()) {
                size_t next = n + 1;
                while (next < word.size() && (static_cast<unsigned char>(word[next]) & 0xC0) == 0x80) ++next;
                if (n && plainMeasure(word.substr(0, next), size) > max()) break;
                n = next;
            }
            out.push_back(word.substr(0, n));
            i += n;
        }
    }
    if (!line.empty()) out.push_back(line);
    return out;
}

// The entry line's text from byte `from` that fits in `room`, as [from, to).
inline size_t fitTo(const std::string& s, size_t from, float room, float size) {
    size_t to = from;
    while (to < s.size()) {
        size_t next = to + 1;
        while (next < s.size() && (static_cast<unsigned char>(s[next]) & 0xC0) == 0x80) ++next;
        if (plainMeasure(s.substr(from, next - from), size) > room) break;
        to = next;
    }
    return to;
}

inline size_t g_entryFrom = 0;  // the first byte of the entry line shown (a long line scrolls with the cursor)

inline void chatBox(const ChatView& v) {
    const float x = u(24), w = u(v.width), size = u(21), body = std::round(size * 0.86f), rowH = u(27);
    float bottom = H - u(24) - u(40) - u(20) - g_bottomLift;
    const bool cmd = !v.entry.empty() && v.entry[0] == '/';
    if (v.typing) {
        // ---- the entry bar ----
        const float h = u(42), y = bottom - h;
        plate(x, y, w, h, kNight0, 0.9f);
        stripe(x, y + h, w * 0.42f, u(3), 1);
        const std::string chipText = cmd ? "CMD" : "SAY";
        const uint32_t chipCol = cmd ? kAqua : kFlamingo;
        const float chipW = measure(chipText, u(15), XBOLD, 100) + u(22) + lean(h - u(12));
        slant(x + u(8), y + u(6), chipW, h - u(12), chipCol, 1);
        text(chipText, x + u(8) + chipW / 2, y + (h - u(15) * 1.2f) / 2 + u(1), u(15), XBOLD, kNight0, 1, 1, false, 100);
        float tx = x + u(8) + chipW + u(12);
        // On the right: how much is typed (near the limit, amber), or what the keys do.
        float right = x + w - lean(h) - u(10);
        size_t n = 0;
        for (unsigned char c : v.entry) n += (c & 0xC0) != 0x80;
        const bool flashing = !v.flash.empty() && g_now - v.flashAt < 1400;
        if (flashing) {
            right -= text(v.flash, right, y + (h - u(14) * 1.2f) / 2 + u(1), u(14), XBOLD, kOk, 1, 2, false, 100) + u(12);
        } else if (v.entry.empty()) {
            text("/HELP COMMANDS · ESC CLOSE", right, y + (h - u(14) * 1.2f) / 2 + u(1), u(14), SEMI, kMist2, 1, 2, false, 100);
        } else {
            char b[24];
            snprintf(b, sizeof b, "%zu/%zu", n, v.maxChars);
            float cw = plainMeasure(b, std::round(u(15)));
            plain(b, right - cw, y + (h - u(15) * 1.25f) / 2, std::round(u(15)), n + 10 >= v.maxChars ? kWarn : kMist2, 1);
            right -= cw + u(12);
        }
        // The text, scrolled so that the cursor shows.
        const float room = std::max(u(60), right - tx - u(12));
        const std::string& e = v.entry;
        if (g_entryFrom > e.size() || plainMeasure(e, body) <= room) g_entryFrom = 0;
        if (v.cur < g_entryFrom) g_entryFrom = v.cur;
        while (g_entryFrom < v.cur && plainMeasure(e.substr(g_entryFrom, v.cur - g_entryFrom), body) > room) {
            ++g_entryFrom;
            while (g_entryFrom < e.size() && (static_cast<unsigned char>(e[g_entryFrom]) & 0xC0) == 0x80) ++g_entryFrom;
        }
        const size_t from = g_entryFrom, to = fitTo(e, from, room, body);
        const float ty = y + (h - body * 1.25f) / 2;
        auto at = [&](size_t i) { i = std::clamp(i, from, to); return tx + plainMeasure(e.substr(from, i - from), body); };
        if (v.selHi > v.selLo && v.selHi > from && v.selLo < to) {
            float a0 = at(v.selLo), a1 = at(v.selHi);
            rect(a0, y + u(8), a1 - a0, h - u(16), kAqua, 0.42f);
        }
        plain(e.substr(from, to - from), tx, ty, body, kSand, 1);
        if (from > 0) rect(tx - u(7), y + u(12), u(2), h - u(24), kMist2, 1);   // more to the left
        if (to < e.size()) rect(tx + room + u(5), y + u(12), u(2), h - u(24), kMist2, 1);  // and to the right
        bool lit = g_now - v.lastEdit < 600 || (g_now / 530) % 2 == 0;
        if (lit) rect(std::round(at(v.cur)), y + u(9), u(2), h - u(18), cmd ? kAqua : kFlamingo, 1);
        bottom = y - u(10);

        // ---- the commands that fit ----
        if (!v.hints.empty()) {
            const float hh = u(30), pad = u(12);
            const size_t most = std::min<size_t>(v.hints.size(), 6);
            float colW = 0;
            for (size_t i = 0; i < most; ++i) colW = std::max(colW, measure("/" + v.hints[i].name, u(19), XBOLD, 15));
            const float panelH = most * hh + u(10) + (v.hints.size() > most ? hh * 0.8f : 0);
            const float py = bottom - panelH;
            rect(x, py, w * 0.86f, panelH, kNight0, 0.88f);
            rect(x, py, u(3), panelH, kAqua, 1);
            float ry = py + u(5);
            for (size_t i = 0; i < most; ++i) {
                const ChatHint& hn = v.hints[i];
                const bool sel = !v.hintUsage && static_cast<int>(i) == v.hintSel;
                if (sel) {
                    rect(x + u(3), ry, w * 0.86f - u(3), hh, kNight2, 1);
                    rect(x, ry, u(3), hh, kFlamingo, 1);
                }
                float hx = x + pad, hy = ry + (hh - u(19) * 1.2f) / 2;
                text("/" + hn.name, hx, hy, u(19), XBOLD, hn.server ? kSunset : kAqua, 1, 0, false, 15);
                hx += colW + u(12);
                if (!hn.args.empty()) hx += text(hn.args, hx, hy + u(1), u(17), SEMI, kSand, 1, 0, false, 15) + u(12);
                text(hn.what, hx, hy + u(1), u(17), SEMI, kMist, 1, 0, false, 15);
                if (hn.server) text("SERVER", x + w * 0.86f - pad, hy + u(3), u(13), BOLD, kMist2, 1, 2, false, 100);
                ry += hh;
            }
            if (v.hints.size() > most) {
                char b[40];
                snprintf(b, sizeof b, "+%zu MORE · TAB", v.hints.size() - most);
                text(b, x + pad, ry + u(2), u(14), SEMI, kMist2, 1, 0, false, 100);
            }
            bottom = py - u(8);
        }
    }

    // ---- the lines, newest at the bottom ----
    const float maxW = w - u(20), indent = u(14);
    const int most = v.typing ? v.linesTyping : v.lines;
    int skip = v.typing ? std::max(0, v.scroll) : 0, shown = 0, index = 0;
    float y = bottom;
    if (v.typing && skip > 0) {
        char b[48];
        snprintf(b, sizeof b, "%d NEWER BELOW · PGDN", skip);
        float bw = measure(b, u(14), BOLD, 100) + u(24);
        y -= u(24);
        slant(x, y, bw, u(22), kSun, 1);
        text(b, x + bw / 2, y + (u(22) - u(14) * 1.2f) / 2 + u(1), u(14), BOLD, kNight0, 1, 1, false, 100);
        y -= u(6);
    }
    for (auto it = g_chat.rbegin(); it != g_chat.rend() && shown < most; ++it, ++index) {
        if (index < skip) continue;
        const uint64_t age = g_now - it->born;
        if (!v.typing && age > kChatMs) break;
        const float a = v.typing || age < kChatMs - 1000 ? 1.0f : (kChatMs - age) / 1000.0f;
        ChatLine& l = const_cast<ChatLine&>(*it);
        // What goes before the text on the first row: the time (typing), the name, a tag or "*".
        const float stampW = v.typing ? plainMeasure("00:00", std::round(u(15))) + u(10) : 0;
        float headW = 0;
        std::string head = l.name;
        if (l.kind == CHAT_PLAYER) headW = measure(head, size, XBOLD, 15) + u(8);
        else if (l.kind == CHAT_ME) head = "* " + l.name, headW = measure(head, size, XBOLD, 15) + u(8);
        else if (l.kind == CHAT_NOTE) head = upper(l.name), headW = measure(head, u(14), XBOLD, 100) + u(16) + lean(u(18)) + u(8);
        const std::string& said = l.kind == CHAT_ME ? l.body.substr(std::min(l.body.size(), l.body.find_first_not_of(' ', 4))) : l.body;
        if (l.rowsW != maxW || l.rowsSize != body || l.rows.empty()) {
            l.rows = plainWrap(said, body, std::max(u(80), maxW - stampW - headW - u(16)), maxW - indent - u(16));
            if (l.rows.empty()) l.rows.push_back("");
            l.rowsW = maxW;
            l.rowsSize = body;
        }
        const bool picked = v.typing && v.pick == index;
        // Bottom row first.
        for (size_t r = l.rows.size(); r-- > 0;) {
            y -= rowH;
            const bool first = r == 0;
            const float lead = first ? stampW + headW : indent;
            const float rw = lead + plainMeasure(l.rows[r], body) + u(26);
            const uint32_t edge = l.kind == CHAT_SYSTEM ? kMist2 : l.colour;
            rect(x, y, picked ? w : std::min(rw, w), rowH - u(2), picked ? kNight2 : kNight0, (picked ? 0.95f : 0.58f) * a);
            rect(x, y, u(picked ? 4.0f : 3.0f), rowH - u(2), picked ? kFlamingo : edge, a);
            float tx = x + u(12), ty = y + (rowH - u(2) - size * 1.2f) / 2;
            if (first) {
                if (v.typing) {
                    plain(l.stamp, tx, ty + u(4), std::round(u(15)), kMist2, a);
                    tx += stampW;
                }
                if (l.kind == CHAT_PLAYER || l.kind == CHAT_ME) {
                    text(head, tx, ty, size, XBOLD, l.colour, a, 0, true, 15);
                    tx += headW;
                } else if (l.kind == CHAT_NOTE) {
                    float cw = headW - u(8), ch = u(18);
                    slant(tx, y + (rowH - u(2) - ch) / 2, cw, ch, l.colour, a);
                    text(head, tx + cw / 2, y + (rowH - u(2) - u(14) * 1.2f) / 2 + u(1), u(14), XBOLD, kNight0, a, 1, false, 100);
                    tx += headW;
                }
            } else {
                tx = x + u(12) + indent;
            }
            const uint32_t ink = l.kind == CHAT_SYSTEM ? kMist : l.kind == CHAT_ME ? kSun : kSand;
            plain(l.rows[r], tx, ty + u(1), body, ink, a);
            if (picked && first) text("CTRL+C COPY", x + w - u(10), ty + u(4), u(13), BOLD, kFlamingo, 1, 2, false, 100);
        }
        y -= u(2);
        ++shown;
    }
    if (v.typing && index < static_cast<int>(g_chat.size()) && shown >= most)
        text("PGUP OLDER", x + u(4), y - u(20), u(13), BOLD, kMist2, 1, 0, false, 100);
}

// /fps's counter, top centre: frames a second, its colour how smooth.
inline void fpsBadge(int fps) {
    char b[24];
    snprintf(b, sizeof b, "%d", fps);
    const float h = u(30), size = std::round(u(19));
    const float nw = plainMeasure(b, size), lw = measure("FPS", u(13), XBOLD, 100);
    const float w = nw + lw + u(34) + lean(h), x = std::round((W - w) / 2), y = u(14);
    plate(x, y, w, h, kNight0, 0.85f);
    rect(x, y, u(3), h, fps >= 50 ? kOk : fps >= 30 ? kWarn : kDanger, 1);
    plain(b, x + u(14), y + (h - size * 1.25f) / 2, size, kSand, 1);
    text("FPS", x + u(14) + nw + u(8), y + (h - u(13) * 1.2f) / 2 + u(1), u(13), XBOLD, kMist, 1, 0, false, 100);
}

// A level meter, segments lit from the left: green, then amber, then red; `mark` is a tick (-1: none).
inline void meterBar(float x, float y, float w, float h, float level, float mark = -1, float a = 1) {
    int n = std::max(6, static_cast<int>(w / std::max(1.0f, u(9))));
    float gap = std::max(1.0f, u(2)), sw = (w - gap * (n - 1)) / n;
    int lit = static_cast<int>(std::round(std::clamp(level, 0.0f, 1.0f) * n));
    for (int i = 0; i < n; ++i) {
        float f = static_cast<float>(i) / n;
        uint32_t c = f < 0.65f ? kOk : (f < 0.85f ? kWarn : kDanger);
        float sx = x + i * (sw + gap);
        if (i < lit) rect(sx, y, sw, h, c, a);
        else rect(sx, y, sw, h, 0xFFFFFF, 0.14f * a);
    }
    if (mark >= 0) rect(std::round(x + w * std::clamp(mark, 0.0f, 1.0f)) - u(1), y - u(4), u(2), h + u(8), kSand, a);
}

// The microphone's loudness (RMS 0..1) as a meter's 0..1: -54 dB (nothing) to -6 dB (shouting).
inline float micMeter(float rms) {
    if (rms <= 0.0f) return 0;
    return std::clamp((20.0f * std::log10(rms) + 54.0f) / 48.0f, 0.0f, 1.0f);
}

// A small microphone: its body centred on (cx, cy), `s` tall.
inline void micIcon(float cx, float cy, float s, uint32_t rgb, float a = 1) {
    float bw = std::round(s * 0.36f), bh = std::round(s * 0.56f), t = std::max(1.0f, std::round(s * 0.09f));
    float top = std::round(cy - s / 2);
    rect(std::round(cx - bw / 2), top, bw, bh, rgb, a);
    float cw = std::round(s * 0.62f), cl = std::round(cx - cw / 2), cTop = top + std::round(bh * 0.55f), cBot = top + std::round(s * 0.74f);
    rect(cl, cTop, t, cBot - cTop, rgb, a);
    rect(cl + cw - t, cTop, t, cBot - cTop, rgb, a);
    rect(cl, cBot - t, cw, t, rgb, a);
    rect(std::round(cx - t / 2), cBot, t, std::round(s * 0.16f), rgb, a);
    rect(std::round(cx - bw / 2), top + std::round(s * 0.9f), bw, t, rgb, a);
}

// Voice chat, on the right above the bottom corner: whether we talk and whether the server passes our voice on,
// and above it who else is talking. The bottom right corner itself is the game's: its prompts ("Examinar  E",
// doors, ATMs, and the ones resources make with UiPrompt*) stack up from there.
struct VoiceView {
    int mic = 1;                     // 1 open, -1 no microphone, 0 not yet
    bool talking = false;            // our voice is going out now
    float level = 0;                 // our microphone, RMS 0..1
    std::string idle;                // what the chip says while we are quiet ("PUSH N TO TALK")
    std::string status;              // under it, while talking ("HEARD BY 2")
    uint32_t statusColour = kOk;
    std::string warn;                // a problem, in amber ("THE MICROPHONE HEARS NOTHING")
    std::vector<std::string> talkers;  // the others talking now
};

inline void voiceHud(const VoiceView& v) {
    float right = W - u(24), bottom = H - u(24) - u(140);  // room for three of the game's prompts under it
    // Ourselves.
    bool problem = v.mic < 0;
    float h = v.talking ? u(58) : u(36), edge = u(6);
    float y = bottom - h;
    std::string head = problem ? "NO MICROPHONE" : (v.talking ? "TALKING" : v.idle);
    uint32_t c = problem ? kDanger : (v.talking ? kAqua : kMist);
    float headSize = v.talking ? u(22) : u(16);
    float wHead = measure(head, headSize, v.talking ? XBOLD : BOLD, v.talking ? 60 : 100);
    float meterW = u(120);
    float wStatus = v.talking && !v.status.empty() ? measure(v.status, u(14), BOLD, 100) : 0;
    float wWarn = !v.warn.empty() ? measure(v.warn, u(14), BOLD, 100) : 0;
    float inner = v.talking ? std::max(wHead + u(14) + meterW, std::max(wStatus, wWarn)) : std::max(wHead, wWarn);
    float w = edge + u(12) + u(22) + u(10) + inner + u(16);
    if (!v.warn.empty()) h += u(20), y -= u(20);
    float x = right - w;
    rect(x, y, w, h, kNight0, v.talking || problem ? 0.86f : 0.6f);
    slant(x - lean(h) * 0.5f, y, edge + lean(h), h, c, v.talking || problem ? 1 : 0.7f);
    float ix = x + edge + u(12);
    float rowY = y + (v.talking ? u(19) : h / 2);
    if (!v.warn.empty() && !v.talking) rowY = y + u(18);
    micIcon(ix + u(11), rowY, u(22), c, problem ? 1 : (v.talking ? 1 : 0.8f));
    float tx = ix + u(32);
    text(head, tx, rowY - headSize * 0.62f, headSize, v.talking ? XBOLD : BOLD, v.talking ? kSand : c, 1, 0, false, v.talking ? 60 : 100);
    if (v.talking) {
        meterBar(tx + wHead + u(14), rowY - u(6), meterW, u(12), micMeter(v.level));
        if (!v.status.empty()) text(v.status, tx, y + u(34), u(14), BOLD, v.statusColour, 1, 0, false, 100);
    }
    if (!v.warn.empty()) text(v.warn, tx, y + h - u(22), u(14), BOLD, kWarn, 1, 0, false, 100);

    // The others, newest at the bottom, just above.
    float ry = y - u(8);
    size_t n = std::min<size_t>(v.talkers.size(), 6);
    for (size_t i = 0; i < n; ++i) {
        const std::string& name = v.talkers[i];
        float rh = u(30), size = u(19);
        float wn = measure(name, size, BOLD, 15);
        float rw = edge + u(10) + u(20) + u(8) + wn + u(14);
        ry -= rh;
        float rx = right - rw;
        rect(rx, ry, rw, rh, kNight0, 0.78f);
        slant(rx - lean(rh) * 0.5f, ry, edge + lean(rh), rh, kAqua, 1);
        voiceBars(rx + edge + u(10), ry + rh / 2, u(16), kAqua, 1, static_cast<uint32_t>(i * 7 + name.size()));
        text(name, rx + edge + u(38), ry + (rh - size * 1.2f) / 2, size, BOLD, kSand, 1, 0, false, 15);
        ry -= u(4);
    }
}

// A loudspeaker `s` tall centred on (cx, cy): its box, the cone in steps, and with `waves` > 0 three bars beside it
// that rise with the voice (0..1).
inline void speakerIcon(float cx, float cy, float s, uint32_t rgb, float a, float waves) {
    float boxW = std::round(s * 0.2f), boxH = std::round(s * 0.34f), left = std::round(cx - s * 0.42f);
    rect(left, std::round(cy - boxH / 2), boxW, boxH, rgb, a);
    const int steps = 5;
    float stepW = std::max(1.0f, std::round(s * 0.07f));
    for (int i = 0; i < steps; ++i) {
        float h = std::round(boxH + (s * 0.86f - boxH) * (i + 1) / steps);
        rect(left + boxW + i * stepW, std::round(cy - h / 2), stepW, h, rgb, a);
    }
    float wx = left + boxW + steps * stepW + std::round(s * 0.1f);
    float bw = std::max(2.0f, std::round(s * 0.08f)), gap = std::max(2.0f, std::round(s * 0.07f));
    for (int i = 0; i < 3; ++i) {
        // Each bar a little taller than the one before, and taller with the voice.
        float base = s * (0.22f + 0.16f * i);
        float h = std::round(waves > 0 ? base * (0.45f + 0.75f * std::min(1.0f, waves)) : base);
        rect(wx + i * (bw + gap), std::round(cy - h / 2), bw, h, rgb, waves > 0 ? a : a * 0.35f);
    }
}

// voice_hud_style=icon (the default since 0.2.9-beta.4): voice chat as one loudspeaker in the bottom right corner,
// dim while we are quiet and lit while we talk (its edge says what the server did with our voice: green heard,
// amber nobody in range, red muted); the others talking as small chips to its left on the same line, and a problem
// in amber before them. Low enough to pass under a speedometer or the game's prompts above it.
inline void voiceCorner(const VoiceView& v) {
    const float s = u(44), x = W - u(16) - s, y = H - u(16) - s;
    bool problem = v.mic < 0;
    uint32_t edgeC = problem ? kDanger : (v.talking ? (v.status.empty() ? kAqua : v.statusColour) : kMist);
    rect(x, y, s, s, kNight0, v.talking || problem ? 0.86f : 0.55f);
    rect(x, y, u(4), s, edgeC, v.talking || problem ? 1.0f : 0.6f);
    float level = v.talking ? std::max(0.15f, micMeter(v.level)) : 0.0f;
    speakerIcon(x + s / 2 + u(2), y + s / 2, u(26), problem ? kDanger : (v.talking ? kSand : kMist), v.talking || problem ? 1.0f : 0.75f, level);
    // To the left, on the bottom line: the others talking, then a problem.
    float right = x - u(8);
    const float rh = u(26), ry = H - u(16) - rh, size = u(16);
    size_t n = std::min<size_t>(v.talkers.size(), 4);
    for (size_t i = 0; i < n + (v.talkers.size() > n ? 1 : 0); ++i) {
        std::string name = i < n ? v.talkers[i] : "+" + std::to_string(v.talkers.size() - n);
        float wn = measure(name, size, BOLD, 15);
        float rw = u(5) + u(8) + u(14) + u(6) + wn + u(10);
        float rx = right - rw;
        rect(rx, ry, rw, rh, kNight0, 0.78f);
        rect(rx, ry, u(4), rh, kAqua, 1);
        voiceBars(rx + u(13), ry + rh / 2, u(13), kAqua, 1, static_cast<uint32_t>(i * 7 + name.size()));
        text(name, rx + u(33), ry + (rh - size * 1.2f) / 2, size, BOLD, kSand, 1, 0, false, 15);
        right = rx - u(6);
    }
    std::string warn = problem ? "NO MICROPHONE" : v.warn;
    if (!warn.empty()) {
        float ww = measure(warn, u(14), BOLD, 100) + u(16);
        rect(right - ww, ry, ww, rh, kNight0, 0.78f);
        text(warn, right - ww + u(8), ry + (rh - u(14) * 1.2f) / 2, u(14), BOLD, problem ? kDanger : kWarn, 1, 0, false, 100);
    }
}

// The settings menu, in the middle of the screen: groups of rows, each a label and its value; the chosen
// row has a flamingo edge and arrows around its value. Every string here is one of a few, so `text` is fine.
struct MenuRow {
    std::string group;           // a heading before this row when it differs from the row above's
    std::string label, value, hint;
    int toggle = -1;             // -1: a choice; 0 off, 1 on: drawn as a switch
    float level = -1;            // 0..1: a bar under the value (sizes, volumes)
    float meter = -1;            // 0..1: a live meter instead of the value (the microphone)
    float mark = -1;             // 0..1: a tick on the meter (where the open microphone starts talking)
    bool button = false;         // the value is a button ("Play"): Enter presses it
};
struct MenuView {
    std::string title = "SETTINGS", keyName, status;
    std::string pages;           // "" or the other pages' keys and names, in the footer ("TAB DEBUG · TESTS")
    std::vector<MenuRow> rows;
    int sel = 0;
};

inline void menu(const MenuView& v) {
    rect(0, 0, static_cast<float>(W), static_cast<float>(H), 0x000000, 0.35f);
    float w = u(620), pad = u(22), rowH = u(42), groupH = u(36), band = u(5), headH = u(62), footH = u(54);
    // Rows first..end are shown: all when they fit the screen, else a window around the chosen row (scrolling).
    const int n = static_cast<int>(v.rows.size());
    const float room = static_cast<float>(H) - u(60) - (band + headH + footH + u(6));
    auto span = [&](int a, int b) {  // the height of rows a..b-1, a group heading before a and at each change
        float t = 0;
        for (int i = a; i < b; ++i) t += rowH + ((i == a || v.rows[i].group != v.rows[i - 1].group) ? groupH : 0);
        return t;
    };
    int first = 0, end = n;
    if (span(0, n) > room) {
        int sel = std::clamp(v.sel, 0, std::max(0, n - 1));
        first = sel;
        end = sel + 1;
        while (true) {  // grow the window both ways, the row before the chosen one first
            bool grew = false;
            if (first > 0 && span(first - 1, end) <= room) { --first; grew = true; }
            if (end < n && span(first, end + 1) <= room) { ++end; grew = true; }
            if (!grew) break;
        }
    }
    float h = band + headH + footH + u(6) + span(first, end);
    std::string last;
    float x = std::round((W - w) / 2), y = std::round((H - h) / 2);
    rect(x, y, w, h, kNight0, 0.92f);
    stripe(x, y, w, band);
    float ty = y + band;
    text(v.title, x + pad, ty + u(12), u(34), BLACK_IT, kSand, 1, 0, false);
    float right = x + w - pad;
    if (!v.keyName.empty()) {
        float kw = measure(v.keyName, u(15), BOLD, 60) + u(10);
        rect(right - kw, ty + u(22), kw, u(19), kMist, 1);
        text(v.keyName, right - kw / 2, ty + u(22), u(15), BOLD, kNight0, 1, 1, false, 60);
        right -= kw + u(8);
    }
    logo(right - logoWidth(u(20)), ty + u(20), u(20), kMist2, true);
    float ry = ty + headH;
    last.clear();
    if (first > 0) text("↑ MORE", x + w / 2, ty + headH - u(18), u(14), BOLD, kMist, 1, 1, false);
    for (int i = first; i < end; ++i) {
        const MenuRow& r = v.rows[i];
        if (i == first || r.group != last) {
            last = r.group;
            text(upper(r.group), x + pad, ry + u(12), u(15), BOLD, kMist, 1, 0, false, 140);
            rect(x + pad, ry + groupH - u(5), w - 2 * pad, u(1), kMist2, 0.5f);
            ry += groupH;
        }
        bool on = i == v.sel;
        float cy = ry + rowH / 2;
        if (on) {
            plate(x + u(8), ry + u(2), w - u(16), rowH - u(4), 0xFFFFFF, 0.08f);
            slant(x + u(8) - lean(rowH - u(4)) * 0.5f, ry + u(2), u(6) + lean(rowH - u(4)), rowH - u(4), kFlamingo, 1);
        }
        text(r.label, x + pad + u(8), cy - u(21) * 0.62f, u(21), SEMI, on ? kSand : 0xD9D2E9, 1, 0, false);
        float vx = x + w - pad - u(8);
        if (r.meter >= 0) {
            meterBar(vx - u(240), cy - u(7), u(240), u(14), r.meter, r.mark);
        } else if (r.button) {
            float bw = measure(r.value, u(16), BOLD, 80) + u(28);
            slant(vx - bw, cy - u(14), bw, u(28), on ? kFlamingo : kMist2, on ? 1 : 0.7f);
            text(upper(r.value), vx - bw / 2, cy - u(16) * 0.62f, u(16), BOLD, kSand, 1, 1, false, 80);
        } else if (r.toggle >= 0) {
            // A switch: a track with the knob at the left (off) or right (on), and the word before it.
            float tw = u(44), th = u(20), tx0 = vx - tw;
            rect(tx0, cy - th / 2, tw, th, r.toggle ? kOk : kMist2, r.toggle ? 0.9f : 0.6f);
            float kn = th - u(6);
            rect(r.toggle ? tx0 + tw - u(3) - kn : tx0 + u(3), cy - kn / 2, kn, kn, r.toggle ? kNight0 : kSand, 1);
            text(r.toggle ? "ON" : "OFF", tx0 - u(10), cy - u(15) * 0.62f, u(15), BOLD, r.toggle ? kOk : kMist, 1, 2, false, 100);
        } else {
            float vw = measure(r.value, u(20), BOLD, 20);
            if (on) {
                text("›", vx, cy - u(22) * 0.66f, u(22), BOLD, kFlamingo, 1, 2, false);
                vx -= u(18);
            }
            text(r.value, vx, cy - u(20) * 0.62f - (r.level >= 0 ? u(4) : 0), u(20), BOLD, on ? kSun : kSand, 1, 2, false, 20);
            if (r.level >= 0) {
                float bw = std::max(vw, u(90));
                rect(vx - bw, cy + u(10), bw, u(3), 0xFFFFFF, 0.18f);
                rect(vx - bw, cy + u(10), std::round(bw * std::clamp(r.level, 0.0f, 1.0f)), u(3), on ? kSun : kMist, 1);
            }
            if (on) text("‹", vx - std::max(vw, r.level >= 0 ? u(90) : 0.0f) - u(8), cy - u(22) * 0.66f, u(22), BOLD, kFlamingo, 1, 2, false);
        }
        ry += rowH;
    }
    // The chosen row's hint, then the keys and the status.
    float fy = ry + u(8);
    if (end < n) text("↓ MORE", x + w / 2, ry - u(15), u(14), BOLD, kMist, 1, 1, false);
    rect(x, fy - u(2), w, u(1), kMist2, 0.5f);
    if (v.sel >= 0 && v.sel < static_cast<int>(v.rows.size()) && !v.rows[v.sel].hint.empty())
        text(v.rows[v.sel].hint, x + pad, fy + u(6), u(17), SEMI, kMist, 1, 0, false);
    text("↑↓ CHOOSE · ←→ CHANGE · ESC CLOSE" + (v.pages.empty() ? std::string() : " · " + v.pages), x + pad, fy + u(30),
         u(14), SEMI, kMist2, 1, 0, false, 100);
    if (!v.status.empty()) text(upper(v.status), x + w - pad, fy + u(30), u(14), BOLD, kOk, 1, 2, false, 100);
}

}  // namespace kit
