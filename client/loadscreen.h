// The server's loading screen: a resource with FiveM's `loadscreen` (server/src/manager.rs, LOADSCREEN_FILE). Its page
// covers the game from the first moment of the join, before the server lets the player in and its resources start:
// the launcher downloads it with the other files (cli/src/loadscreen.rs) and hands the folder over as
// VIMP_LOADSCREEN_DIR. A player who comes without it (an older launcher, a server picked in the game) gets the page
// when the resource starts, as a ui_page.
//
// While it shows, VI:MP's own interface (the join screen, the player list, the chat, the badge, what resources draw)
// is not drawn over it and the game gets no keys (vimp.cpp). It closes:
// - once the player is in (VI:MP's join screen would close: every resource started, the world faded in), unless the
//   resource says `loadscreen_manual_shutdown 'yes'`; then its script closes it (ShutdownLoadingScreenNui), or it
//   closes kManualMaxMs after the player is in;
// - at once when the server refuses the player or the connection drops: VI:MP's join screen says why.
// This file is what needs no game: reading the folder and the marker, and when to close (loadscreen_test.cpp).
#pragma once
#include <cstdint>
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <map>
#include <sstream>
#include <string>

#include "script_guard.h"

namespace loadscreen {

// What one server's loading screen may be: as the launcher takes it.
constexpr size_t kMaxFiles = 256;
constexpr uintmax_t kMaxFile = 4u << 20;
constexpr uintmax_t kMaxTotal = 32u << 20;
// A screen its script keeps (manual) closes this long after the player is in, whatever the script does.
constexpr uint64_t kManualMaxMs = 180000;

// The marker file's body: the page's path, then `manual` on a line of its own when only the script closes it.
inline bool parseMarker(const std::string& body, std::string& page, bool& manual) {
    std::istringstream in(body);
    std::string line;
    page.clear();
    manual = false;
    bool first = true;
    while (std::getline(in, line)) {
        while (!line.empty() && (line.back() == '\r' || line.back() == ' ')) line.pop_back();
        if (first) page = script_guard::normalizedPagePath(line);
        else if (line == "manual") manual = true;
        first = false;
    }
    return script_guard::validResourceFile(page);
}

// The folder the launcher made: loadscreen.txt (resource, page, `manual` or `auto`), server.json (the first message
// to the page) and files\ (the page's files under their paths).
struct Folder {
    std::string res, page, message;
    bool manual = false;
    std::map<std::string, std::string> files;
};

inline bool readFile(const std::filesystem::path& p, std::string& out, uintmax_t max) {
    std::error_code ec;
    const uintmax_t n = std::filesystem::file_size(p, ec);
    if (ec || n > max) return false;
    std::ifstream f(p, std::ios::binary);
    if (!f) return false;
    out.assign(static_cast<size_t>(n), '\0');
    if (n && !f.read(out.data(), static_cast<std::streamsize>(n))) return false;
    return true;
}

inline bool readFolder(const std::filesystem::path& dir, Folder& out, std::string& why) {
    namespace fs = std::filesystem;
    out = Folder{};
    std::string head;
    if (!readFile(dir / "loadscreen.txt", head, 4096)) {
        why = "no loadscreen.txt";
        return false;
    }
    std::istringstream in(head);
    std::string mode;
    std::getline(in, out.res);
    std::getline(in, out.page);
    std::getline(in, mode);
    for (std::string* s : {&out.res, &out.page, &mode})
        while (!s->empty() && (s->back() == '\r' || s->back() == ' ')) s->pop_back();
    out.page = script_guard::normalizedPagePath(out.page);
    out.manual = mode == "manual";
    if (!script_guard::validResourceName(out.res) || !script_guard::validResourceFile(out.page)) {
        why = "loadscreen.txt names no good resource or page";
        return false;
    }
    if (!readFile(dir / "server.json", out.message, 64 * 1024)) out.message.clear();
    const fs::path root = dir / "files";
    std::error_code ec;
    uintmax_t total = 0;
    for (fs::recursive_directory_iterator it(root, ec), end; !ec && it != end; it.increment(ec)) {
        if (!it->is_regular_file(ec)) continue;
        std::string rel = it->path().lexically_relative(root).generic_u8string();
        if (!script_guard::validResourceFile(rel) || !script_guard::pathInside(root, it->path())) continue;
        if (out.files.size() >= kMaxFiles) {
            why = "too many files";
            return false;
        }
        std::string body;
        if (!readFile(it->path(), body, kMaxFile) || (total += body.size()) > kMaxTotal) {
            why = "a file could not be read, or they are too big: " + rel;
            return false;
        }
        out.files[rel] = std::move(body);
    }
    if (!out.files.count(out.page)) {
        why = "its page is not among its files";
        return false;
    }
    return true;
}

// A connection step for the page (the server's playerConnecting messages, a queue, a whitelist):
// {"type":"vimpConnecting","eventName":"vimpConnecting","message":"..."}.
inline std::string connectingMessage(const std::string& text) {
    std::string o = "{\"type\":\"vimpConnecting\",\"eventName\":\"vimpConnecting\",\"message\":\"";
    for (unsigned char c : text) {
        if (c == '"' || c == '\\') {
            o += '\\';
            o += static_cast<char>(c);
        } else if (c < 0x20) {
            char u[8];
            std::snprintf(u, sizeof u, "\\u%04x", c);
            o += u;
        } else {
            o += static_cast<char>(c);
        }
    }
    return o + "\"}";
}

// What closes it this frame.
enum class Close { No, Refused, In, Late };

inline const char* closeWhy(Close c) {
    switch (c) {
        case Close::Refused: return "the server refused the player, or the connection dropped";
        case Close::In: return "the player is in";
        case Close::Late: return "its script never closed it";
        default: return "";
    }
}

// `inAt`: when VI:MP's join screen closed (every resource started and the world faded in), 0 until then.
inline Close decide(bool manual, bool refusedOrDropped, uint64_t inAt, uint64_t now) {
    if (refusedOrDropped) return Close::Refused;
    if (!inAt) return Close::No;
    if (!manual) return Close::In;
    return now - inAt >= kManualMaxMs ? Close::Late : Close::No;
}

}  // namespace loadscreen
