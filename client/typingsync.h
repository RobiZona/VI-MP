// Typing in the chat (I7): typing.h has the rules and the node, typing_test.exe checks them. Ours: whether our chat is
// open to type (ui::g_typing), sent on each change and again every 5 s while it stays open. Theirs: what each player
// last said and when, read by the name tags (ui.h), which show three moving dots. No game call is made here.
#pragma once
#include "typing.h"

namespace typingsync {

struct Theirs {
    bool on = false;
    uint64_t at = 0;
};
std::unordered_map<uint16_t, Theirs> g_theirs;
typing::Sender g_sent;

// Each frame.
void step(uint64_t now) {
    for (auto it = g_theirs.begin(); it != g_theirs.end();) {
        if (g_remotes.find(it->first) == g_remotes.end()) it = g_theirs.erase(it);
        else ++it;
    }
    if (g_myId < 0) return;
    const bool on = ui::g_typing;
    if (!g_sent.due(on, now)) return;
    pushNode(static_cast<uint16_t>(g_myId), typing::NODE_TYPING, typing::write(on));
    g_sent.done(on, now);
}

// A TYPING node from a player. false: not one.
bool onNode(uint16_t from, uint8_t node, const std::vector<uint8_t>& d) {
    if (node != typing::NODE_TYPING) return false;
    bool on = false;
    if (!typing::read(d, on)) return true;
    g_theirs[from] = Theirs{on, nowMs()};
    return true;
}

// Whether that player's name tag shows the dots.
bool typingNow(uint16_t id, uint64_t now) {
    auto it = g_theirs.find(id);
    return it != g_theirs.end() && typing::shown(it->second.on, it->second.at, now);
}

// After WELCOME: what we say starts over with the new server.
void hello() {
    g_sent = typing::Sender{};
    g_theirs.clear();
}

}  // namespace typingsync
