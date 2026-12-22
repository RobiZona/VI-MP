// Typing in the chat (I7): while a player has the chat open to write, their name tag on everyone else's screen shows
// three moving dots. It travels as a node on the player, NODE_TYPING (27: u8 1 typing / 0 not). The server passes it on
// as any node, and an older client ignores it. typingsync.h does the game's side; typing_test.exe checks these rules.
#pragma once
#include <cstdint>
#include <vector>

namespace typing {

constexpr uint8_t NODE_TYPING = 27;
// A change goes out at most every kMinGapMs: a chat opened and shut in a burst is not a burst of nodes, and the state
// it ends in still goes.
constexpr uint64_t kMinGapMs = 250;
// While typing the sender says it again every kRepeatMs, and a receiver stops showing the dots kShowMs after the last
// time it heard it: a game that stops saying it (closed with the chat open) does not leave them on for good.
constexpr uint64_t kRepeatMs = 5000;
constexpr uint64_t kShowMs = 12000;

inline std::vector<uint8_t> write(bool on) { return {static_cast<uint8_t>(on ? 1 : 0)}; }

// false: not a TYPING node (empty). Bytes after the first, from a newer sender, are ignored.
inline bool read(const std::vector<uint8_t>& d, bool& on) {
    if (d.empty()) return false;
    on = d[0] == 1;
    return true;
}

// What we last said about ourselves.
struct Sender {
    bool said = false, any = false;
    uint64_t at = 0;
    // Whether `on` goes now.
    bool due(bool on, uint64_t now) const {
        if (!any) return on;  // nothing said yet: not typing needs no word
        if (on != said) return now - at >= kMinGapMs;
        return on && now - at >= kRepeatMs;
    }
    void done(bool on, uint64_t now) {
        said = on;
        any = true;
        at = now;
    }
};

// Whether a player's dots show: the newest word was "typing", heard within kShowMs.
inline bool shown(bool on, uint64_t heardAt, uint64_t now) { return on && now >= heardAt && now - heardAt < kShowMs; }

}  // namespace typing
