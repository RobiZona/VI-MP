// W13: props a script made for everyone (CreateObject with isNetwork true): ours are told to the server, the others' are
// made here as frozen props that go where their owner's game has them. Included by vimp.cpp inside its anonymous
// namespace, after the props of scripts (askScriptProp). propshare.h has the messages and the decisions.
// Log: "props:" when one is shared or shown, and every 60 s when something changed.
#pragma once
#include "propshare.h"

namespace propsync {

using namespace propshare;
constexpr uint64_t kIsAttached = 0x40A63F48119529C5ull;          // IS_ENTITY_ATTACHED(entity)
constexpr uint64_t kGetRotation = 0x3CD34B701F635079ull;         // GET_ENTITY_ROTATION(entity, order)
constexpr uint64_t kCollisionDisabled = 0xF0BA562555D0522Cull;   // GET_ENTITY_COLLISION_DISABLED(entity)
constexpr int kMaking = 4;  // copies asked for at once: the scripts' own props wait in the same queue

struct Mine {
    Own own;
    Object ref{};
    uint8_t born = 0;  // its flags as read when it was made: what differs from them is the script's doing
};
struct Theirs {
    Prop prop;
    Object obj{};
    int ticket = 0;
    int tries = 0;
    uint8_t shownFlags = 0;
    uint64_t askAt = 0, lookAt = 0;
    Glide glide;
};
struct State {
    bool active = false, broken = false, full = false;
    int max = 0;
    int leftTicket = 0;  // the last prop asked for when we left a server
    uint16_t nextId = 0;
    float budget = 0;
    uint64_t budgetAt = 0, sumAt = 0;
    std::map<uint16_t, Mine> mine;
    std::map<uint32_t, Theirs> theirs;  // owner << 16 | id
    std::vector<int> orphans;           // tickets of copies no longer wanted: deleted when they come
    uint32_t sets = 0, gones = 0, got = 0, made = 0, failed = 0, said = 0;
} g;
const Params k;

struct Raw {
    bool exists, attached, visible, noCollision;
    Vector3 pos, rot;
};
bool readProp(Object o, Raw& r) {
    __try {
        r.exists = ENTITY::DOES_ENTITY_EXIST(o) != 0;
        if (!r.exists) return true;
        r.attached = vh::invoke<BOOL>(kIsAttached, o) != 0;
        r.visible = ENTITY::IS_ENTITY_VISIBLE(o) != 0;
        r.noCollision = vh::invoke<BOOL>(kCollisionDisabled, o) != 0;
        r.pos = ENTITY::GET_ENTITY_COORDS(o, FALSE);
        r.rot = vh::invoke<Vector3>(kGetRotation, o, 2);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
uint8_t flagsOf(const Raw& r) { return (r.visible ? 0 : HIDDEN) | (r.noCollision ? NO_COLLISION : 0); }

void fault() {
    g.broken = true;
    logf("props: reading a prop faulted (guarded): the props of our scripts stay in this game");
}

// A script's prop was just made, before the script has it (scriptPropStep). One asked for on the server we left
// (its ticket is that old) is not for the next one.
void made(Object o, uint64_t model, int ticket) {
    if (g.broken || ticket <= g.leftTicket) return;
    Raw r{};
    if (!readProp(o, r)) return fault();
    if (!r.exists) return;
    do ++g.nextId; while (g.nextId == 0 || g.mine.count(g.nextId));
    Mine m;
    m.ref = o;
    m.born = flagsOf(r);
    m.own.madeAt = nowMs();
    m.own.said.id = g.nextId;
    m.own.said.model = model;
    g.mine[g.nextId] = m;
}

void drop(Theirs& t) {
    if (t.ticket) g.orphans.push_back(t.ticket);
    t.ticket = 0;
    if (t.obj.valid()) deleteProp(t.obj);
    t.obj = Object{};
}

// The server is gone or new: the others' props go, ours are told anew once it answers.
void reset() {
    for (auto& [key, t] : g.theirs) drop(t);
    g.theirs.clear();
    g.active = false;
    for (auto& [id, m] : g.mine) m.own.shared = false;
}
// We left the server, and its resources stopped: a prop they left behind is not for the next server.
void leave() {
    reset();
    g.mine.clear();
    g.leftTicket = g_scriptPropTicket;
}
void hello() {
    reset();
    sendBlob(KIND_HELLO_PROPS, {});
}

bool onBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now) {
    if (kind == KIND_HELLO_PROPS) {
        g.active = true;
        g.max = b.empty() ? 0 : b[0];
        logf("props: the server shares the props of scripts (up to %d of ours)", g.max);
        return true;
    }
    if (kind == KIND_PROP_SET) {
        Prop p;
        if (!readShown(b, p) || p.owner == g_myId) return true;
        ++g.got;
        const uint32_t key = uint32_t{p.owner} << 16 | p.id;
        auto [it, fresh] = g.theirs.try_emplace(key);
        Theirs& t = it->second;
        if (!fresh && t.prop.model != p.model) {
            drop(t);
            t = Theirs{};
            fresh = true;
        }
        t.prop = p;
        if (fresh) t.glide.place(p);
        else t.glide.move(k, p, now);
        return true;
    }
    if (kind != KIND_PROP_GONE) return false;
    uint16_t owner = 0, id = 0;
    if (!readHidden(b, owner, id)) return true;
    if (owner == g_myId) {
        if (auto m = g.mine.find(id); m != g.mine.end()) m->second.own.refused(k, now);
        return true;
    }
    if (auto it = g.theirs.find(uint32_t{owner} << 16 | id); it != g.theirs.end()) {
        drop(it->second);
        g.theirs.erase(it);
    }
    return true;
}

void stepMine(Ped me, uint64_t now) {
    g.budget = std::min(k.perS, g.budget + k.perS * static_cast<float>(now - g.budgetAt) / 1000.f);
    g.budgetAt = now;
    if (g.mine.empty()) return;
    int shared = 0;
    for (auto& [id, m] : g.mine) shared += m.own.shared;
    const Vector3 at = ENTITY::GET_ENTITY_COORDS(me, FALSE);
    // From the one after the last told, so that a few that always move do not keep the others waiting.
    static uint16_t last = 0;
    std::vector<uint16_t> order;
    for (auto it = g.mine.upper_bound(last); it != g.mine.end(); ++it) order.push_back(it->first);
    for (auto it = g.mine.begin(); it != g.mine.end() && it->first <= last; ++it) order.push_back(it->first);
    for (uint16_t id : order) {
        Mine& m = g.mine[id];
        Raw r{};
        if (!readProp(m.ref, r)) return fault();
        Look l;
        l.exists = r.exists;
        if (r.exists) {
            l.attached = r.attached;
            l.flags = flagsOf(r) & ~m.born;
            const float pos[3] = {r.pos.x, r.pos.y, r.pos.z}, rot[3] = {r.rot.x, r.rot.y, r.rot.z};
            std::memcpy(l.pos, pos, sizeof pos);
            std::memcpy(l.rot, rot, sizeof rot);
            l.dist = std::hypot(r.pos.x - at.x, r.pos.y - at.y, r.pos.z - at.z);
        }
        const bool was = m.own.shared, room = shared < g.max;
        if (!was && l.exists && g.active && !room && !g.full) {
            g.full = true;
            logf("props: this server takes %d props of one player: the others stay in this game", g.max);
        }
        const Act a = m.own.step(k, l, g.active, room, g.budget, now);
        if (a == SAY_SET) {
            sendBlob(KIND_PROP_SET, writeSet(m.own.said));
            ++g.sets;
            last = id;
            if (!was) {
                ++shared;
                logf("props: #%u (0x%016llX) shared", id, static_cast<unsigned long long>(m.own.said.model));
            }
        } else if (a == SAY_GONE || a == SAY_GONE_FORGET) {
            sendBlob(KIND_PROP_GONE, writeGone(id));
            ++g.gones;
            --shared;
        }
        if (a == FORGET || a == SAY_GONE_FORGET) g.mine.erase(id);
    }
}

void dress(Theirs& t) {
    const uint8_t changed = t.prop.flags ^ t.shownFlags;
    if (changed & HIDDEN) ENTITY::SET_ENTITY_VISIBLE(t.obj, t.prop.flags & HIDDEN ? FALSE : TRUE);
    if (changed & NO_COLLISION) {
        const BOOL on = t.prop.flags & NO_COLLISION ? FALSE : TRUE;
        ENTITY::SET_ENTITY_COLLISION(t.obj, on, on, FALSE);
    }
    t.shownFlags = t.prop.flags;
}

void stepTheirs(uint64_t now) {
    for (size_t i = 0; i < g.orphans.size();) {
        Entity e{};
        const int r = scriptPropResult(g.orphans[i], &e);
        if (r == 0) { ++i; continue; }
        if (r > 0) deleteProp(e);
        g.orphans.erase(g.orphans.begin() + i);
    }
    int making = static_cast<int>(g.orphans.size());
    for (auto& [key, t] : g.theirs) making += t.ticket != 0;
    for (auto& [key, t] : g.theirs) {
        if (t.ticket) {
            Entity e{};
            const int r = scriptPropResult(t.ticket, &e);
            if (r == 0) continue;
            t.ticket = 0;
            --making;
            if (r < 0) {
                ++g.failed;
                ++t.tries;
                t.askAt = now + 30000;
                continue;
            }
            ++g.made;
            t.obj = e;
            t.tries = 0;
            t.shownFlags = 0;
            t.lookAt = now + 1000;
            t.glide.place(t.prop);  // it may have moved while it was being made
            logf("props: #%u of player %u (0x%016llX) shown", t.prop.id, t.prop.owner, static_cast<unsigned long long>(t.prop.model));
        }
        if (!t.obj.valid()) {
            if (t.tries >= 3 || now < t.askAt || making >= kMaking) continue;
            t.ticket = askSharedProp(t.prop.model, t.prop.pos, t.prop.rot);
            if (t.ticket) ++making;
            continue;
        }
        if (now >= t.lookAt) {
            t.lookAt = now + 1000;
            if (!ENTITY::DOES_ENTITY_EXIST(t.obj)) {  // the game took it: made again
                t.obj = Object{};
                continue;
            }
        }
        if (t.shownFlags != t.prop.flags) dress(t);
        if (!t.glide.going) continue;
        float p[6];
        t.glide.going = !t.glide.read(k, now, p);
        ENTITY::SET_ENTITY_COORDS_NO_OFFSET(t.obj, vec(p[0], p[1], p[2]), FALSE, FALSE, FALSE, -1.0f);
        ENTITY::SET_ENTITY_ROTATION(t.obj, vec(p[3], p[4], p[5]), 2, TRUE);
    }
}

void step(Ped me, uint64_t now) {
    if (g_myId < 0) return;
    if (!g.broken) stepMine(me, now);
    stepTheirs(now);
    if (now - g.sumAt < 60000) return;
    g.sumAt = now;
    const uint32_t all = g.sets + g.gones + g.got + g.made + g.failed;
    if (all == g.said) return;
    g.said = all;
    logf("props: ours %zu (%u told, %u gone), others' %zu (%u told, %u made, %u failed)", g.mine.size(), g.sets, g.gones,
         g.theirs.size(), g.got, g.made, g.failed);
}

}  // namespace propsync
