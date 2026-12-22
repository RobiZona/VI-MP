// Explosions between games (explosion_sync=1; docs/PROTOCOL.md, EVENT_EXPLOSION). Included by vimp.cpp, inside its
// anonymous namespace, after pushEvent's declaration.
//
// Ours: each frame the game is asked whether an explosion is within kScanM of us (IS_EXPLOSION_IN_SPHERE, any type);
// when one is, boxes are halved down to kLeafM (IS_EXPLOSION_IN_AREA) to find where, its type is asked at that spot,
// and an EVENT_EXPLOSION goes to the server, which tells the players near once (two games that both had it are one).
// An explosion seen again at the same spot is the same one; one this code (or a wreck of a copy, vehsync.h) made
// for someone else's is not ours to tell.
//
// Theirs: shown where it was with ADD_EXPLOSION: fire, sound, the camera's shake. It harms nobody here, as hits between
// players are already told by the game that had it: people and cars near it are explosion proof meanwhile (boomshield.h).
#pragma once

std::vector<Entity> entitiesNear(Vector3 at, float radius);  // vimp.cpp

namespace boom {

constexpr float kScanM = 250.f, kLeafM = 2.f, kSameM = 4.f, kTheirsM = 8.f;
constexpr uint64_t kSameMs = 1500, kTheirsMs = 3000;
constexpr int kBudget = 256;        // area questions in one frame at most
constexpr int kTypes = 83;          // explosion types asked for its type (EXPLOSION_GRENADE 0 ..)
constexpr uint8_t kVehicleBlew = 1;  // flags bit 0: a vehicle blew up there

struct Seen {
    uint64_t t;
    float p[3];
    bool theirs;
    bool counted = false;  // theirs, and seen here once (g_skipped)
};
std::vector<Seen> g_seen;
int g_broken = 0;  // a native failed (guarded): off until the next start
uint64_t g_told = 0, g_shown = 0, g_saidAt = 0;
uint64_t g_sumAt = 0, g_sumTold = 0, g_sumShown = 0, g_sumSkipped = 0;  // the minute's line
uint64_t g_skipped = 0;  // seen here but made for someone else's (not told)

void summary(uint64_t now) {
    if (now - g_sumAt < 60000) return;
    if (g_sumAt && (g_told != g_sumTold || g_shown != g_sumShown || g_skipped != g_sumSkipped))
        logf("explosions: last minute: %llu told, %llu shown, %llu of others' seen here and not told", (unsigned long long)(g_told - g_sumTold),
             (unsigned long long)(g_shown - g_sumShown), (unsigned long long)(g_skipped - g_sumSkipped));
    g_sumAt = now;
    g_sumTold = g_told;
    g_sumShown = g_shown;
    g_sumSkipped = g_skipped;
}

float dist2(const float a[3], const float b[3]) {
    float dx = a[0] - b[0], dy = a[1] - b[1], dz = a[2] - b[2];
    return dx * dx + dy * dy + dz * dz;
}

void forget(uint64_t now) {
    g_seen.erase(std::remove_if(g_seen.begin(), g_seen.end(),
                                [now](const Seen& s) { return now - s.t > (s.theirs ? kTheirsMs : kSameMs); }),
                 g_seen.end());
}

// An explosion made here for another game's (shown, or a copy blown up): not ours to tell.
void theirs(float x, float y, float z, uint64_t now) {
    g_seen.push_back({now, {x, y, z}, true});
}

bool askSphere(int type, Vector3 at, float r, bool& yes) {
    __try {
        yes = vh::invoke<BOOL>(0x27D3446F29D227B9ull, type, at, r) != FALSE;  // IS_EXPLOSION_IN_SPHERE
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

bool askArea(Vector3 lo, Vector3 hi, bool& yes) {
    __try {
        yes = vh::invoke<BOOL>(0xEC5DA52C7C6E45BCull, -1, lo, hi) != FALSE;  // IS_EXPLOSION_IN_AREA
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

bool addExplosion(Vector3 at, int type) {
    __try {
        vh::invoke<void>(0x6256DACF8290A709ull, at, type, 1.0f, TRUE, FALSE, 1.0f);  // ADD_EXPLOSION
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

boomshield::Shield g_shield;

// The entity's explosion proof, on or off, its others left as they are. `was`: whether it had it.
bool setProof(Entity e, bool on, bool& was) {
    __try {
        const int proofs = vh::invoke<int>(0x05EF7715930F2528ull, e);  // GET_ENTITY_PROOFS
        was = (proofs & boomshield::kExplosionProof) != 0;
        if (was != on) ENTITY::SET_ENTITY_PROOFS(e, proofs ^ boomshield::kExplosionProof, FALSE);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// Everyone near is proof before the blast is made. Whoever a script made proof is left alone, now and afterwards.
bool shield(Vector3 at, uint64_t now) {
    for (const Entity& e : entitiesNear(at, boomshield::kReachM)) {
        if (g_shield.extend(e.a, e.b, now)) continue;
        bool was = false;
        if (!setProof(e, true, was)) return false;
        if (!was) g_shield.add(e.a, e.b, now);
    }
    return true;
}

void unshield(uint64_t now) {
    for (const auto& h : g_shield.over(now)) {
        Entity e{};
        e.a = h.a, e.b = h.b;
        bool was = false;
        if (ENTITY::DOES_ENTITY_EXIST(e)) setProof(e, false, was);
    }
}

// Boxes with an explosion in them, halved down to kLeafM: their middles go to `out`.
bool find(Vector3 lo, Vector3 hi, int& budget, std::vector<Vector3>& out) {
    if (budget <= 0 || out.size() >= 8) return true;
    --budget;
    bool yes = false;
    if (!askArea(lo, hi, yes)) return false;
    if (!yes) return true;
    Vector3 mid = vec((lo.x + hi.x) / 2, (lo.y + hi.y) / 2, (lo.z + hi.z) / 2);
    if (hi.x - lo.x <= kLeafM) {
        out.push_back(mid);
        return true;
    }
    for (int i = 0; i < 8; ++i) {
        Vector3 a = vec(i & 1 ? mid.x : lo.x, i & 2 ? mid.y : lo.y, i & 4 ? mid.z : lo.z);
        Vector3 b = vec(i & 1 ? hi.x : mid.x, i & 2 ? hi.y : mid.y, i & 4 ? hi.z : mid.z);
        if (!find(a, b, budget, out)) return false;
    }
    return true;
}

int typeAt(Vector3 at) {
    for (int t = 0; t < kTypes; ++t) {
        bool yes = false;
        if (!askSphere(t, at, kLeafM * 1.5f, yes)) return -1;
        if (yes) return t;
    }
    return -1;
}

bool vehicleNear(Vector3 at) {
    for (auto& [local, mv] : g_myVehicles) {
        if (!ENTITY::DOES_ENTITY_EXIST(mv.veh)) continue;
        Vector3 c = ENTITY::GET_ENTITY_COORDS(mv.veh, FALSE);
        float p[3] = {c.x, c.y, c.z}, q[3] = {at.x, at.y, at.z};
        if (dist2(p, q) < 6.f * 6.f) return true;
    }
    return false;
}

void broken(const char* what) {
    g_broken = 1;
    logf("explosions: off: %s failed (guarded)", what);
}

// Every frame.
void step(Ped me, uint64_t now) {
    unshield(now);  // also once off the server
    if (!g_cfg.explosionSync || g_broken || g_myId < 0 || !me.valid()) return;
    summary(now);
    forget(now);
    Vector3 c = ENTITY::GET_ENTITY_COORDS(me, FALSE);
    bool any = false;
    if (!askSphere(-1, c, kScanM, any)) return broken("IS_EXPLOSION_IN_SPHERE");
    if (!any) return;
    std::vector<Vector3> found;
    int budget = kBudget;
    if (!find(vec(c.x - kScanM, c.y - kScanM, c.z - kScanM), vec(c.x + kScanM, c.y + kScanM, c.z + kScanM), budget, found))
        return broken("IS_EXPLOSION_IN_AREA");
    for (const Vector3& at : found) {
        float p[3] = {at.x, at.y, at.z};
        Seen* same = nullptr;
        for (Seen& s : g_seen)
            if (dist2(s.p, p) < (s.theirs ? kTheirsM * kTheirsM : kSameM * kSameM)) same = &s;
        if (same) {
            if (!same->theirs) same->t = now;  // the same one, still going
            else if (!same->counted) {
                same->counted = true;
                ++g_skipped;
            }
            continue;
        }
        g_seen.push_back({now, {p[0], p[1], p[2]}, false});
        int type = typeAt(at);
        uint8_t flags = vehicleNear(at) ? kVehicleBlew : 0;
        std::vector<uint8_t> d(17);
        std::memcpy(d.data(), p, 12);
        std::memcpy(d.data() + 12, &type, 4);
        d[16] = flags;
        pushEvent(7, d, now);  // EVENT_EXPLOSION
        ++g_told;
        if (now - g_saidAt >= 2000) {
            g_saidAt = now;
            logf("explosions: ours at %.1f %.1f %.1f (type %d%s) told (%llu told, %llu shown so far)", p[0], p[1], p[2], type,
                 flags ? ", a vehicle" : "", (unsigned long long)g_told, (unsigned long long)g_shown);
        }
    }
}

// Someone else's explosion (EVENT_EXPLOSION from the server): shown here at once.
void play(uint16_t from, const std::vector<uint8_t>& d, uint64_t now) {
    if (!g_cfg.explosionSync || g_broken || d.size() < 17) return;
    float p[3];
    int32_t type;
    std::memcpy(p, d.data(), 12);
    std::memcpy(&type, d.data() + 12, 4);
    if (!std::isfinite(p[0]) || !std::isfinite(p[1]) || !std::isfinite(p[2])) return;
    if (type < 0 || type >= kTypes) type = 2;  // not known: a plain explosion (EXPLOSION_ROCKET)
    theirs(p[0], p[1], p[2], now);
    if (!shield(vec(p[0], p[1], p[2]), now)) return broken("SET_ENTITY_PROOFS");
    if (!addExplosion(vec(p[0], p[1], p[2]), type)) return broken("ADD_EXPLOSION");
    ++g_shown;
    if (now - g_saidAt >= 2000) {
        g_saidAt = now;
        logf("explosions: #%u's at %.1f %.1f %.1f (type %d%s) shown (%llu told, %llu shown so far)", from, p[0], p[1], p[2], type,
             (d[16] & kVehicleBlew) ? ", a vehicle" : "", (unsigned long long)g_told, (unsigned long long)g_shown);
    }
}

}  // namespace boom
