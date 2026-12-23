#pragma once

// A one-way local mailbox to the launcher. No Discord pipe, files or network in the game.
// Layout shared with cli/src/discord.rs: one lock word, then eleven NUL-terminated UTF-8 fields.
// Only the launcher creates the section. A client started without it has nothing to send to.
#include <windows.h>
#include <array>
#include <cstdint>
#include <cstring>
#include <string>

namespace discord_presence {
constexpr size_t capacity = 8192;
struct Activity {
    // app, details, large image/text, small image/text, two label/URL pairs, optional state.
    std::array<std::string, 11> fields;
    uint64_t revision = 0;
};

class Mailbox {
    HANDLE mapping = nullptr;
    char* view = nullptr;
    bool tried = false;
    void open() {
        tried = true;
        wchar_t name[128];
        DWORD n = GetEnvironmentVariableW(L"VIMP_PRESENCE", name, 128);
        if (!n || n >= 128 || wcsncmp(name, L"Local\\vimp-presence-", 20) != 0) return;
        mapping = OpenFileMappingW(FILE_MAP_WRITE, FALSE, name);
        if (mapping) view = static_cast<char*>(MapViewOfFile(mapping, FILE_MAP_WRITE, 0, 0, capacity));
    }
public:
    ~Mailbox() {
        if (view) UnmapViewOfFile(view);
        if (mapping) CloseHandle(mapping);
    }
    // Never block a game frame. Retry the latest snapshot next frame if the launcher is reading.
    bool publish(const Activity* activity) {
        if (!tried) open();
        if (!view) return true;
        auto lock = reinterpret_cast<volatile LONG*>(view);
        if (InterlockedCompareExchange(lock, 1, 0) != 0) return false;
        char* dst = view + sizeof(LONG);
        std::memset(dst, 0, capacity - sizeof(LONG));
        if (activity) {
            for (const auto& field : activity->fields) {
                if (field.size() >= static_cast<size_t>(view + capacity - dst)) {
                    std::memset(view + sizeof(LONG), 0, capacity - sizeof(LONG));
                    break;
                }
                std::memcpy(dst, field.data(), field.size());
                dst += field.size() + 1;
            }
        }
        InterlockedExchange(lock, 0);
        return true;
    }
};
} // namespace discord_presence
