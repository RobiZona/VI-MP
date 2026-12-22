// W13: props a script made for everyone (CreateObject with isNetwork true). The messages, when our game says something
// about a prop of ours, and how a copy glides to where it was moved. No game here: propsync.h reads and makes the
// props, propshare_test.exe checks this. docs/PROTOCOL.md, "Props of scripts".
#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <vector>

namespace propshare {

constexpr uint8_t KIND_HELLO_PROPS = 72, KIND_PROP_SET = 73, KIND_PROP_GONE = 74;
constexpr uint8_t HIDDEN = 1, NO_COLLISION = 2;
constexpr uint8_t kHeldBit = 4;    // in the message only: a Held follows
constexpr uint8_t KNOWS_HELD = 1;  // in HELLO_PROPS (ours in its first byte, the server's in its second)
constexpr size_t kBody = 35;  // a PROP_SET of ours; one from the server has its owner before it
constexpr size_t kHeldBody = kBody + 32;

// What holds a prop (L3): the arguments its script gave to ATTACH_ENTITY_TO_ENTITY, as they were, for the others' games
// to attach theirs the same way.
struct Held {
    uint16_t net = 0;  // the network id of the player, person or vehicle; 0: nothing does
    int32_t bone = 0;
    float off[3] = {};
    float rot[3] = {};
    uint8_t bits = 0;  // the four booleans, the first in bit 0
    uint8_t order = 0;

    bool operator==(const Held& o) const {
        return net == o.net && (!net || (bone == o.bone && bits == o.bits && order == o.order &&
                                         std::memcmp(off, o.off, sizeof off) == 0 && std::memcmp(rot, o.rot, sizeof rot) == 0));
    }
    bool finite() const {
        for (int i = 0; i < 3; ++i)
            if (!std::isfinite(off[i]) || !std::isfinite(rot[i])) return false;
        return true;
    }
};

struct Prop {
    uint16_t owner = 0;
    uint16_t id = 0;
    uint8_t flags = 0;
    uint64_t model = 0;
    float pos[3] = {};
    float rot[3] = {};  // radians, order 2
    Held held;          // when something holds it, `pos` and `rot` are where it was when told
};

inline std::vector<uint8_t> writeSet(const Prop& p) {
    std::vector<uint8_t> b(p.held.net ? kHeldBody : kBody);
    std::memcpy(b.data(), &p.id, 2);
    b[2] = static_cast<uint8_t>(p.held.net ? p.flags | kHeldBit : p.flags & ~kHeldBit);
    std::memcpy(b.data() + 3, &p.model, 8);
    std::memcpy(b.data() + 11, p.pos, 12);
    std::memcpy(b.data() + 23, p.rot, 12);
    if (p.held.net) {
        std::memcpy(b.data() + 35, &p.held.net, 2);
        std::memcpy(b.data() + 37, &p.held.bone, 4);
        std::memcpy(b.data() + 41, p.held.off, 12);
        std::memcpy(b.data() + 53, p.held.rot, 12);
        b[65] = p.held.bits;
        b[66] = p.held.order;
    }
    return b;
}
inline std::vector<uint8_t> writeGone(uint16_t id) { return {static_cast<uint8_t>(id), static_cast<uint8_t>(id >> 8)}; }

inline bool readShown(const std::vector<uint8_t>& b, Prop& p) {
    if (b.size() < 2 + kBody) return false;
    std::memcpy(&p.owner, b.data(), 2);
    std::memcpy(&p.id, b.data() + 2, 2);
    p.flags = static_cast<uint8_t>(b[4] & ~kHeldBit);
    std::memcpy(&p.model, b.data() + 5, 8);
    std::memcpy(p.pos, b.data() + 13, 12);
    std::memcpy(p.rot, b.data() + 25, 12);
    p.held = Held{};
    if (b[4] & kHeldBit) {
        if (b.size() < 2 + kHeldBody) return false;
        std::memcpy(&p.held.net, b.data() + 37, 2);
        std::memcpy(&p.held.bone, b.data() + 39, 4);
        std::memcpy(p.held.off, b.data() + 43, 12);
        std::memcpy(p.held.rot, b.data() + 55, 12);
        p.held.bits = b[67];
        p.held.order = b[68];
        if (!p.held.net || !p.held.finite()) return false;
    }
    for (int i = 0; i < 3; ++i)
        if (!std::isfinite(p.pos[i]) || !std::isfinite(p.rot[i])) return false;
    return p.model != 0;
}
inline bool readHidden(const std::vector<uint8_t>& b, uint16_t& owner, uint16_t& id) {
    if (b.size() < 4) return false;
    std::memcpy(&owner, b.data(), 2);
    std::memcpy(&id, b.data() + 2, 2);
    return true;
}

struct Params {
    uint32_t settleMs = 300;  // a script turns, hides or attaches a prop right after making it: told only then
    uint32_t moveMs = 100;    // one that moves: ten times a second
    uint32_t againMs = 5000;  // one the server refused is asked for again
    float moveM = 0.03f;
    float turnRad = 0.02f;
    float reachM = 250.f;     // farther from us than this it is not told yet (the server takes 300 m)
    float perS = 20.f;        // messages a second for all our props (the server takes 40)
    float glideMs = 120.f;
    float jumpM = 5.f;        // moved farther than this at once: placed, no glide
};

// How far apart two angles are, the short way round (signed, radians).
inline float turn(float from, float to) { return std::remainder(to - from, 6.28318530718f); }

// What our game says of a prop of ours now.
struct Look {
    bool exists = false;
    bool attached = false;  // held by something: where it is belongs to that, not to the prop
    Held held;              // by what and how, when that is someone or something the others have too (net 0: not known)
    uint8_t flags = 0;
    float pos[3] = {};
    float rot[3] = {};
    float dist = 0;         // from us
};

enum Act { NOTHING, SAY_SET, SAY_GONE, FORGET, SAY_GONE_FORGET };

struct Own {
    Prop said;              // id and model are its own; the rest as last told
    bool shared = false;
    uint64_t madeAt = 0, saidAt = 0, notBefore = 0;

    static bool moved(const Params& k, const Prop& a, const Look& l) {
        if (a.flags != l.flags || !(a.held == l.held)) return true;
        if (l.held.net) return false;  // it goes where its holder goes
        for (int i = 0; i < 3; ++i)
            if (std::fabs(a.pos[i] - l.pos[i]) > k.moveM || std::fabs(turn(a.rot[i], l.rot[i])) > k.turnRad) return true;
        return false;
    }

    // `active`: the server answered HELLO_PROPS. `room`: it takes one more prop of ours. `budget`: messages we may
    // still send now; one is taken for each SAY_SET.
    Act step(const Params& k, const Look& l, bool active, bool room, float& budget, uint64_t now) {
        if (!l.exists) return shared ? SAY_GONE_FORGET : FORGET;
        if (!active) return NOTHING;
        if (l.attached && !l.held.net) {
            if (!shared) return NOTHING;
            shared = false;
            return SAY_GONE;
        }
        if (now < madeAt + k.settleMs || budget < 1.f) return NOTHING;
        if (shared ? (now < saidAt + k.moveMs || !moved(k, said, l)) : (now < notBefore || !room || l.dist > k.reachM))
            return NOTHING;
        budget -= 1.f;
        shared = true;
        saidAt = now;
        said.flags = l.flags;
        said.held = l.held;
        std::memcpy(said.pos, l.pos, sizeof said.pos);
        std::memcpy(said.rot, l.rot, sizeof said.rot);
        return SAY_SET;
    }

    // The server would not have it.
    void refused(const Params& k, uint64_t now) {
        shared = false;
        notBefore = now + k.againMs;
    }
};

// Where a copy is drawn: from where it was to where it was put.
struct Glide {
    float from[6] = {}, to[6] = {};
    uint64_t at = 0;
    bool going = false;

    void place(const Prop& p) {
        std::memcpy(to, p.pos, 12);
        std::memcpy(to + 3, p.rot, 12);
        std::memcpy(from, to, sizeof to);
        going = true;  // drawn there once
        at = 0;
    }
    void move(const Params& k, const Prop& p, uint64_t now) {
        float cur[6];
        read(k, now, cur);
        const float d = std::hypot(p.pos[0] - cur[0], p.pos[1] - cur[1], p.pos[2] - cur[2]);
        if (!(d <= k.jumpM)) return place(p);
        std::memcpy(from, cur, sizeof cur);
        std::memcpy(to, p.pos, 12);
        for (int i = 0; i < 3; ++i) to[3 + i] = from[3 + i] + turn(from[3 + i], p.rot[i]);
        at = now;
        going = true;
    }
    // True once it has arrived.
    bool read(const Params& k, uint64_t now, float out[6]) const {
        const float t = at && now < at + static_cast<uint64_t>(k.glideMs) ? static_cast<float>(now - at) / k.glideMs : 1.f;
        for (int i = 0; i < 6; ++i) out[i] = t >= 1.f ? to[i] : from[i] + (to[i] - from[i]) * t;
        return t >= 1.f;
    }
};

}  // namespace propshare
