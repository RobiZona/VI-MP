// Carrying a body (carry_sync=1; 0: off, as before).
//
// In the 12-12 test a player picking a person up from the ground was seen by nobody else: the body stayed where it lay
// in the other games (a dead copy is held where it fell). Now the carrier's game says whom it carries, in a CARRY node
// on its player: u16 the person's net id (0: nothing), then f32 x y z where the person is, seen from the carrier, and
// f32 x y z its rotation less the carrier's (as GET_ENTITY_ROTATION gives them). The other games attach that person
// (their copy of it, or the real one when it is theirs) to the carrier's copy there, at that place, and let it go when
// the node says nothing, where the carrier's copy is then. A person of ours carried that way is still ours: where it
// goes is sent as before, so a game that missed the node still sees it move.
// What is carried is read two ways: the game's "first entity the ped carries" (_GET_FIRST_ENTITY_PED_IS_CARRYING, a
// guessed name, guarded), else a person near us attached to us (IS_ENTITY_ATTACHED_TO_ENTITY). Only people are sent.
// vimp.log: "carry:" lines.
#pragma once

namespace carry {

constexpr uint8_t NODE_CARRY = 12;
constexpr uint64_t kFirstCarried = 0xB0D3D66927F932D5ull;  // _GET_FIRST_ENTITY_PED_IS_CARRYING(ped) -> entity
constexpr uint64_t kAttach = 0x54F86920946442C7ull;        // ATTACH_ENTITY_TO_ENTITY
constexpr uint64_t kDetach = 0x4071352C9B321629ull;        // DETACH_ENTITY(entity, bool, bool)
constexpr uint64_t kAttachedTo = 0x6B68FAC1EAB5C3ADull;    // IS_ENTITY_ATTACHED_TO_ENTITY(a, b)
constexpr uint64_t kRotation = 0x3CD34B701F635079ull;      // GET_ENTITY_ROTATION(entity, order)

struct Node {
    uint16_t net = 0;
    float off[3] = {}, rot[3] = {};
};

inline std::vector<uint8_t> write(const Node& n) {
    std::vector<uint8_t> d(2 + 24);
    std::memcpy(d.data(), &n.net, 2);
    std::memcpy(d.data() + 2, n.off, 12);
    std::memcpy(d.data() + 14, n.rot, 12);
    return d;
}
inline bool read(const std::vector<uint8_t>& d, Node& n) {
    if (d.size() < 2) return false;
    std::memcpy(&n.net, d.data(), 2);
    if (d.size() >= 26) {
        std::memcpy(n.off, d.data() + 2, 12);
        std::memcpy(n.rot, d.data() + 14, 12);
    }
    return true;
}

// ---- ours ----
struct Ours {
    uint64_t lastCheck = 0, since = 0;
    uint16_t seen = 0, sent = 0;  // the person carried now (0: none), and as last sent
    bool firstBroken = false, said = false;
    int sends = 0;
} g;

// ---- theirs: one per carrier ----
struct Held {
    Node n;
    Entity person;  // as attached here
    Entity to;      // the carrier's copy it is attached to
    bool attached = false, missed = false;
    uint64_t triedAt = 0;  // the last attach that did not hold: tried again 1 s later
};
std::map<uint16_t, Held> g_held;
int g_attaches = 0, g_attachFails = 0;

bool guardedFirst(Ped me, Entity& out) {
    __try {
        out = vh::invoke<Entity>(kFirstCarried, me);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// A person's net id here: a copy of another's, or one of ours (0: not a person we share).
uint16_t personNet(Entity e) {
    if (!e.valid()) return 0;
    for (auto& [n, rm] : g_remotes)
        if (rm.kind == ENTITY_PED && rm.spawned && rm.ped == e) return n;
    return npcsync::netOf(e);
}

uint16_t carried(Ped me) {
    if (!g.firstBroken) {
        Entity e{};
        if (!guardedFirst(me, e)) {
            g.firstBroken = true;
            logf("carry: _GET_FIRST_ENTITY_PED_IS_CARRYING faulted (guarded): what we carry is read from what is attached to us");
        } else if (uint16_t n = personNet(e)) {
            return n;
        }
    }
    Vector3 at = ENTITY::GET_ENTITY_COORDS(me, FALSE);
    auto attachedToMe = [&](Entity p) {
        Vector3 c = ENTITY::GET_ENTITY_COORDS(p, FALSE);
        return std::hypot(c.x - at.x, c.y - at.y) < 3.0f && vh::invoke<BOOL>(kAttachedTo, p, me);
    };
    for (auto& [n, rm] : g_remotes)
        if (rm.kind == ENTITY_PED && rm.spawned && ENTITY::DOES_ENTITY_EXIST(rm.ped) && attachedToMe(rm.ped)) return n;
    for (auto& [local, m] : npcsync::g.mine)
        if (m.net && ENTITY::DOES_ENTITY_EXIST(m.ref) && attachedToMe(m.ref)) return m.net;
    return 0;
}

void stepOurs(Ped me, uint64_t now) {
    if (now - g.lastCheck < 100) return;
    g.lastCheck = now;
    uint16_t n = me.valid() && !ENTITY::IS_ENTITY_DEAD(me) && !PED::IS_PED_IN_ANY_VEHICLE(me, FALSE, FALSE, FALSE) ? carried(me) : 0;
    if (n != g.seen) {
        g.seen = n;
        g.since = now;
    }
    // Sent once it has held 0.6 s (the picking up has put the body where it is carried), or at once when it ends.
    if (g.seen == g.sent || (g.seen && now - g.since < 600)) return;
    Node node;
    node.net = g.seen;
    if (g.seen) {
        Entity p = npcsync::personOf(g.seen);
        if (!p.valid()) return;
        Vector3 c = ENTITY::GET_ENTITY_COORDS(p, FALSE);
        Vector3 o = vh::invoke<Vector3>(0xD3651963B68394E5ull, me, c);  // GET_OFFSET_FROM_ENTITY_GIVEN_WORLD_COORDS
        Vector3 rp = vh::invoke<Vector3>(kRotation, p, 2), rm = vh::invoke<Vector3>(kRotation, me, 2);
        node.off[0] = o.x, node.off[1] = o.y, node.off[2] = o.z;
        node.rot[0] = rp.x - rm.x, node.rot[1] = rp.y - rm.y;
        node.rot[2] = std::remainder(rp.z - rm.z, 6.2831853f);
    }
    pushNode(static_cast<uint16_t>(g_myId), NODE_CARRY, write(node));
    ++g.sends;
    if (g.seen)
        logf("carry: we carry person %u (at %.2f %.2f %.2f from us); sent", g.seen, node.off[0], node.off[1], node.off[2]);
    else
        logf("carry: we let person %u go; sent", g.sent);
    g.sent = g.seen;
}

// Clear only the attachment we actually established. A surviving person may already
// be attached to a different carrier by the time the old copy leaves scope.
void releaseCopy(Held& h) {
    if (h.attached && ENTITY::DOES_ENTITY_EXIST(h.person) && ENTITY::DOES_ENTITY_EXIST(h.to) &&
        vh::invoke<BOOL>(kAttachedTo, h.person, h.to))
        vh::invoke<void>(kDetach, h.person, TRUE, TRUE);
    h.attached = false;
    h.person = {};
    h.to = {};
    h.triedAt = 0;
}

void forgetCarrier(uint16_t carrier) {
    auto it = g_held.find(carrier);
    if (it == g_held.end()) return;
    releaseCopy(it->second);
    g_held.erase(it);
}

// A CARRY node from a player. A drop or GONE cancels an unfulfilled pickup.
void onNode(uint16_t carrier, const std::vector<uint8_t>& d) {
    Node n;
    if (!read(d, n)) return;
    const auto copy = g_remotes.find(carrier);
    if (!n.net || copy == g_remotes.end() || copy->second.kind != ENTITY_PLAYER || copy->second.left) {
        forgetCarrier(carrier);
        return;
    }
    Held& h = g_held[carrier];
    bool other = n.net != h.n.net;
    if (other) releaseCopy(h);
    h.n = n;
    h.missed = false;
    if (other) logf("carry: player %u carries person %u", carrier, n.net);
}

void stepTheirs(uint64_t now) {
    for (auto it = g_held.begin(); it != g_held.end();) {
        Held& h = it->second;
        auto c = g_remotes.find(it->first);
        if (c == g_remotes.end() || c->second.kind != ENTITY_PLAYER || c->second.left) {
            releaseCopy(h);
            it = g_held.erase(it);
            continue;
        }
        // The reliable baseline sends CARRY before the local carrier body is ready.
        // Keep its latest intention for this scope; the sender reports changes, not a heartbeat.
        if (c->second.stale || !c->second.spawned || !ENTITY::DOES_ENTITY_EXIST(c->second.ped)) {
            releaseCopy(h);
            ++it;
            continue;
        }
        Entity p = npcsync::personOf(h.n.net);
        Ped to = c->second.ped;
        if (h.attached && p == h.person && to == h.to && ENTITY::DOES_ENTITY_EXIST(p)) {
            ++it;
            continue;
        }
        if (!p.valid() || p == PLAYER::PLAYER_PED_ID()) {
            if (!h.missed) {
                h.missed = true;
                logf("carry: player %u carries person %u, not seen here", it->first, h.n.net);
            }
            h.attached = false;
            ++it;
            continue;
        }
        if (h.triedAt && now - h.triedAt < 1000) {
            ++it;
            continue;
        }
        vh::invoke<void>(kAttach, p, to, 0, vec(h.n.off[0], h.n.off[1], h.n.off[2]), vec(h.n.rot[0], h.n.rot[1], h.n.rot[2]), FALSE,
                         FALSE, FALSE, TRUE, 2);
        h.person = p;
        h.to = to;
        h.attached = vh::invoke<BOOL>(kAttachedTo, p, to) != 0;
        if (h.attached) {
            if (csync::often(++g_attaches)) logf("carry: person %u put on player %u's copy here (%d so far)", h.n.net, it->first, g_attaches);
        } else if (h.triedAt = now, csync::often(++g_attachFails)) {
            logf("carry: person %u could not be put on player %u's copy (%d so far)", h.n.net, it->first, g_attachFails);
        }
        ++it;
    }
}

void step(Ped me, uint64_t now) {
    if (!g_cfg.carrySync || g_myId < 0) return;
    stepOurs(me, now);
    stepTheirs(now);
}

// A person held on a carrier here (or carried by us): not placed at its pose meanwhile.
bool held(Entity p) {
    return g_cfg.carrySync && p.valid() && vh::invoke<BOOL>(0x40A63F48119529C5ull, p) != 0;  // IS_ENTITY_ATTACHED
}

// After WELCOME: nothing is carried in the new session.
void hello() {
    g = Ours{};
    g_held.clear();
}

}  // namespace carry
