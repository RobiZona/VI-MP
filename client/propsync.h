// W13: props a script made for everyone (CreateObject with isNetwork true): ours are told to the server, the others' are
// made here as frozen props that go where their owner's game has them. Included by vimp.cpp inside its anonymous
// namespace, after the props of scripts (askScriptProp). propshare.h has the messages and the decisions.
// L3: one a script attached to a player, a person or a vehicle (AttachEntityToEntity) is attached to the same one in the
// other games, with the same arguments.
// Log: "props:" when one is shared or shown, and every 60 s when something changed.
#pragma once
#include "propshare.h"

namespace propsync {

using namespace propshare;
constexpr uint64_t kIsAttached = 0x40A63F48119529C5ull;          // IS_ENTITY_ATTACHED(entity)
constexpr uint64_t kGetRotation = 0x3CD34B701F635079ull;         // GET_ENTITY_ROTATION(entity, order)
constexpr uint64_t kCollisionDisabled = 0xF0BA562555D0522Cull;   // GET_ENTITY_COLLISION_DISABLED(entity)
constexpr uint64_t kAttach = 0x54F86920946442C7ull;              // ATTACH_ENTITY_TO_ENTITY
constexpr uint64_t kDetach = 0x4071352C9B321629ull;              // DETACH_ENTITY(entity, bool, bool)
constexpr uint64_t kAttachedTo = 0x6B68FAC1EAB5C3ADull;          // IS_ENTITY_ATTACHED_TO_ENTITY(a, b)
constexpr int kMaking = 4;  // copies asked for at once: the scripts' own props wait in the same queue

struct Mine {
    Own own;
    Object ref{};
    uint8_t born = 0;  // its flags as read when it was made: what differs from them is the script's doing
    Entity holder{};   // what its script last attached it to, and how (net: looked up a few times a second)
    Held how;
    uint64_t holderAt = 0;
};
struct Theirs {
    Prop prop;
    Object obj{};
    int ticket = 0;
    int tries = 0;
    uint8_t shownFlags = 0;
    bool solid = true;  // as it was asked for
    uint64_t askAt = 0, lookAt = 0;
    Glide glide;
    Entity on{};       // what it is attached to here, how, and when that was last checked
    Held shownHeld;
    uint64_t heldAt = 0;
};
struct State {
    bool active = false, broken = false, full = false;
    bool holds = false;       // the server passes on what holds a prop
    bool holdBroken = false;  // attaching or detaching a copy faulted: held ones are not shown
    int max = 0;
    int leftTicket = 0;  // the last prop asked for when we left a server
    uint16_t nextId = 0;
    float budget = 0;
    uint64_t budgetAt = 0, sumAt = 0;
    std::map<uint16_t, Mine> mine;
    std::map<uint32_t, Theirs> theirs;  // owner << 16 | id
    std::vector<int> orphans;           // tickets of copies no longer wanted: deleted when they come
    uint32_t sets = 0, gones = 0, got = 0, made = 0, failed = 0, held = 0, said = 0;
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

// Where people, players and vehicles are known by the same id in every game.
uint16_t netOfHolder(const Entity& e) {
    for (const auto& n : networkedEntities())
        if (n.entity == e) return static_cast<uint16_t>(n.net);
    return 0;
}

// A script attached something (scripts.cpp, after the game did it): kept when it is a prop we share.
void attached(const scripts::Env::Attach& a) {
    for (auto& [id, m] : g.mine) {
        if (!(m.ref == a.what)) continue;
        m.holder = a.to;
        m.how = Held{};
        m.how.bone = a.bone;
        std::memcpy(m.how.off, a.off, sizeof a.off);
        std::memcpy(m.how.rot, a.rot, sizeof a.rot);
        m.how.bits = a.bits;
        m.how.order = static_cast<uint8_t>(a.order);
        m.holderAt = 0;
        return;
    }
}

bool isOn(Object o, Entity to) {
    __try {
        return vh::invoke<BOOL>(kAttachedTo, o, to) != 0;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool putOn(Object o, Entity to, const Held& h) {
    __try {
        ENTITY::FREEZE_ENTITY_POSITION(o, FALSE);
        vh::invoke<void>(kAttach, o, to, static_cast<int>(h.bone), vec(h.off[0], h.off[1], h.off[2]), vec(h.rot[0], h.rot[1], h.rot[2]),
                         h.bits & 1 ? TRUE : FALSE, h.bits & 2 ? TRUE : FALSE, h.bits & 4 ? TRUE : FALSE, h.bits & 8 ? TRUE : FALSE,
                         static_cast<int>(h.order));
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool takeOff(Object o) {
    __try {
        if (ENTITY::DOES_ENTITY_EXIST(o) && vh::invoke<BOOL>(kIsAttached, o)) vh::invoke<void>(kDetach, o, TRUE, TRUE);
        ENTITY::FREEZE_ENTITY_POSITION(o, TRUE);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
void holdFault() {
    g.holdBroken = true;
    logf("props: attaching a prop faulted (guarded): the ones others hold are not shown");
}

void drop(Theirs& t) {
    if (t.ticket) g.orphans.push_back(t.ticket);
    t.ticket = 0;
    if (t.obj.valid()) deleteProp(t.obj);
    t.obj = Object{};
    t.on = Entity{};
}

// The server is gone or new: the others' props go, ours are told anew once it answers.
void reset() {
    for (auto& [key, t] : g.theirs) drop(t);
    g.theirs.clear();
    g.active = g.holds = false;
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
    sendBlob(KIND_HELLO_PROPS, {KNOWS_HELD});
}

bool onBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now) {
    if (kind == KIND_HELLO_PROPS) {
        g.active = true;
        g.max = b.empty() ? 0 : b[0];
        g.holds = b.size() > 1 && b[1] & KNOWS_HELD;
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
        const bool letGo = t.prop.held.net && !p.held.net;
        t.prop = p;
        if (fresh || letGo) t.glide.place(p);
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
            if (r.attached && g.holds && m.holder.valid()) {
                if (now >= m.holderAt) {
                    m.holderAt = now + 250;
                    m.how.net = m.how.finite() && isOn(m.ref, m.holder) ? netOfHolder(m.holder) : 0;
                }
                l.held = m.how;
            }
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

// One that something holds is never solid here: it would push the copy that holds it.
uint8_t flagsHere(const Theirs& t) { return t.prop.held.net ? t.prop.flags | NO_COLLISION : t.prop.flags; }
void dress(Theirs& t) {
    const uint8_t want = flagsHere(t), changed = want ^ t.shownFlags;
    if (changed & HIDDEN) ENTITY::SET_ENTITY_VISIBLE(t.obj, want & HIDDEN ? FALSE : TRUE);
    if (changed & NO_COLLISION) {
        const BOOL on = want & NO_COLLISION ? FALSE : TRUE;
        ENTITY::SET_ENTITY_COLLISION(t.obj, on, on, FALSE);
    }
    t.shownFlags = want;
}

// A copy something holds: attached as in its owner's game, and again when what holds it was made anew here.
// false: that is not in this game now.
bool hold(Theirs& t, const Entity& to, uint64_t now) {
    const Held& h = t.prop.held;
    if (t.on == to && t.shownHeld == h && now < t.heldAt) return true;
    t.heldAt = now + 1000;
    if (t.on == to && t.shownHeld == h && isOn(t.obj, to)) return true;
    const bool again = t.on == to && t.shownHeld == h;
    if (t.on.valid() && !takeOff(t.obj)) return holdFault(), false;
    if (!putOn(t.obj, to, h)) return holdFault(), false;
    t.on = to;
    t.shownHeld = h;
    t.shownFlags &= ~NO_COLLISION;  // attaching may have made it solid
    dress(t);
    ++g.held;
    if (!again) logf("props: #%u of player %u is held by %u (bone %d)", t.prop.id, t.prop.owner, h.net, h.bone);
    return true;
}

void stepTheirs(uint64_t now) {
    std::map<uint16_t, Entity> holders;
    for (auto& [key, t] : g.theirs)
        if (t.prop.held.net) holders[t.prop.held.net] = Entity{};
    if (!holders.empty())
        for (const auto& n : networkedEntities())
            if (auto h = holders.find(static_cast<uint16_t>(n.net)); h != holders.end()) h->second = n.entity;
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
            t.shownFlags = t.solid ? 0 : NO_COLLISION;
            t.lookAt = now + 1000;
            t.glide.place(t.prop);  // it may have moved while it was being made
            logf("props: #%u of player %u (0x%016llX) shown", t.prop.id, t.prop.owner, static_cast<unsigned long long>(t.prop.model));
        }
        const Entity to = t.prop.held.net && !g.holdBroken ? holders[t.prop.held.net] : Entity{};
        if (t.prop.held.net && !to.valid()) {  // what holds it is not here: neither is the prop
            drop(t);
            continue;
        }
        if (!t.obj.valid()) {
            if (t.tries >= 3 || now < t.askAt || making >= kMaking) continue;
            float at[3] = {t.prop.pos[0], t.prop.pos[1], t.prop.pos[2]};
            if (to.valid()) {
                const Vector3 c = ENTITY::GET_ENTITY_COORDS(to, FALSE);
                at[0] = c.x, at[1] = c.y, at[2] = c.z;
            }
            t.solid = !to.valid();
            t.ticket = askSharedProp(t.prop.model, at, t.prop.rot, t.solid);
            if (t.ticket) ++making;
            continue;
        }
        if (now >= t.lookAt) {
            t.lookAt = now + 1000;
            if (!ENTITY::DOES_ENTITY_EXIST(t.obj)) {  // the game took it: made again
                t.obj = Object{};
                t.on = Entity{};
                continue;
            }
        }
        if (t.shownFlags != flagsHere(t)) dress(t);
        if (to.valid()) {
            hold(t, to, now);
            continue;
        }
        if (t.on.valid()) {
            t.on = Entity{};
            if (!takeOff(t.obj)) holdFault();
        }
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
    const uint32_t all = g.sets + g.gones + g.got + g.made + g.failed + g.held;
    if (all == g.said) return;
    g.said = all;
    logf("props: ours %zu (%u told, %u gone), others' %zu (%u told, %u made, %u failed, %u attached)", g.mine.size(), g.sets, g.gones,
         g.theirs.size(), g.got, g.made, g.failed, g.held);
}

}  // namespace propsync
