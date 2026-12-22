// "clearworld" in the chat (also "clearworld peds", "clearworld cars"): deletes, once, the game's own people and
// cars within 150 m, a few a frame. players_only=1 lowers the densities and CLEAR_AREA, but people and parked cars
// stay (8 to 32 people and 0 to 16 cars within 150 m, 2026-12-10); this is the hand that takes them away.
// clear_world_every=N (seconds, 0 by default: off) runs it again every N seconds.
//
// Included inside vimp.cpp's namespace, after population.h (its pool walk and position reader).
//
// The handles. The pools give the game's own entity pointers, not the 16-byte references natives take. The game
// makes a reference of a pointer with one function, 0x2A6520(entity, Entity* out, int mode), read from the dump
// (build 1.0.2.1): GET_VEHICLE_PED_IS_USING's handler (0x4BF5050) finds the vehicle's pointer and ends in
// `jmp 0x2A6520` with mode 2 (an existing reference if the entity has one: 0x512AEA0; else a new one: 0x445690).
// 434 calls and 69 jumps to it in .text. Any mode but 1 and 2 gives only an existing one. A new one takes a place in
// a table of fixed size (the pointer to it at +0x98F84A0, read by the maker at 0xD3BB32: +0xC its size, +0x10 the
// places used); with none left the maker runs into an int3 and the game closes. refbudget.h leaves the game its part. Every reference made is checked both ways before use: the game's own
// resolver (+0xC51680, what GET_ENTITY_MODEL uses) must give the same pointer back, and DOES_ENTITY_EXIST must say
// yes. Before anything, our own ped: its pointer made into a reference must equal PLAYER_PED_ID(), or nothing is
// touched. GET_PED_NEARBY_PEDS / _VEHICLES write into a script array whose layout with 16-byte references is not
// known (a wrong guess writes past our buffer), _GET_ENTITIES_NEAR_POINT is a guess in the table, and
// GET_CLOSEST_VEHICLE is not used.
//
// Never deleted: our ped and the car it is in, our cars, the remote players' and cars' copies (and the cars
// they sit in), the mirror's, any player, anything a script marked as a mission entity (it belongs to a script),
// and anyone in one of the cars kept. Only the game's own ambient people and cars.
//
// The log: "clearworld: start" and "clearworld: done" (a start with no done: the game went down in between),
// before and after counts within 150 m, one line per entity deleted (model, distance), what was skipped and why,
// and every native that failed.
//
// world_sweep=N (seconds, 2 by default; 0: off), with players_only=1 and empty_world=1: the same job, quietly, every
// N s within world_sweep_radius (300 m), so the game's own people and cars that the densities, the population sphere
// and CLEAR_AREA leave (22 to 39 people within 150 m after every clear on 2026-12-12; the sphere's id was -1) go
// too, and every player sees the same world: players and their cars. People only when freeroam_peds does not set
// them, cars only when freeroam_cars does not. No chat lines and no line per entity: "world sweep:" every 60 s with
// what it deleted (and the first failures). A clearworld typed in the chat takes over from a sweep under way.
#pragma once
#include "refbudget.h"

namespace clearworld {

constexpr float kRadius = 150.0f;
constexpr int kPerFrame = 4;
constexpr size_t kMakeRefRva = 0x2A6520;
constexpr size_t kRefTableRva = 0x98F84A0;

struct Target {
    Entity ref;
    uintptr_t ptr = 0;
    bool vehicle = false;
    uint64_t model = 0;
    float dist = 0;
};

struct Job {
    bool on = false;
    bool quiet = false;  // a world sweep: no chat, no line per entity
    float radius = kRadius;
    bool peds = true, cars = true;
    std::vector<Target> list;
    size_t at = 0;
    int deleted = 0, failed = 0, gone = 0, occupied = 0;
    int skipOwn = 0, skipRemote = 0, skipMission = 0, skipPlayer = 0, skipFar = 0, skipBad = 0, skipShared = 0;
    int beforePeds = 0, beforeVehs = 0;
    uint64_t doneAt = 0;  // the "after" count 1 s later
    bool afterSaid = true;
    const char* why = "";
} g;

uint64_t g_lastAuto = 0;
bool g_refBroken = false;

// world_sweep's totals, said every 60 s.
struct Sweep {
    uint64_t last = 0, saidAt = 0;
    int runs = 0, peds = 0, cars = 0, failed = 0, failSaid = 0;
    bool startSaid = false;
} g_sweep;

// The game's table of references; false: not readable.
bool refTable(uint32_t& capacity, uint32_t& used) {
    capacity = used = 0;
    const uintptr_t base = reinterpret_cast<uintptr_t>(getGameBase());
    uint64_t table = 0;
    return base && readU64(base + kRefTableRva, table) && plausiblePtr(table) && readU32(table + 0xC, capacity) &&
           readU32(table + 0x10, used);
}

// Whether one more reference may be made. Said once each time a limit is reached.
bool refRoom(refbudget::For who) {
    static bool saidOf[2] = {};
    bool& said = saidOf[who == refbudget::For::List];
    uint32_t capacity = 0, used = 0;
    refTable(capacity, used);
    const uint32_t room = refbudget::room(capacity, used, who);
    if (!room && !said) {
        said = true;
        logf("references: %u of %u in use: no new ones for %s until some are free", used, capacity,
             who == refbudget::For::List ? "the objects of GetGamePool" : "the game's own entities");
    } else if (said && room > capacity / 8) {
        said = false;
    }
    return room > 0;
}

// The reference the entity has, else a new one while refRoom allows it.
bool guardedMakeRef(uintptr_t obj, Entity& out, refbudget::For who = refbudget::For::Client) {
    out = Entity{};
    uintptr_t base = reinterpret_cast<uintptr_t>(getGameBase());
    if (!base || !obj) return false;
    using Fn = void (*)(uintptr_t, Entity*, int);
    __try {
        const auto make = reinterpret_cast<Fn>(base + kMakeRefRva);
        make(obj, &out, 0);  // only one it has
        if (out.valid() || !refRoom(who)) return out.valid();
        make(obj, &out, 2);
        return out.valid();
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// A reference for a pool pointer, checked both ways; false: not usable.
bool refOf(uintptr_t obj, Entity& out, refbudget::For who = refbudget::For::Client) {
    if (!guardedMakeRef(obj, out, who)) return false;
    return resolveEntity(&out) == obj && ENTITY::DOES_ENTITY_EXIST(out);
}

bool guardedBool(uint64_t hash, Entity e, bool& out) {
    __try {
        out = vh::invoke<BOOL>(hash, e) != 0;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

void countNear(Ped me, int& peds, int& vehs) {
    if (population::g.posAt == -1) population::findPos(me);
    Vector3 at = ENTITY::GET_ENTITY_COORDS(me, FALSE);
    int all = 0;
    peds = population::nearCount(3, at, kRadius, all);
    vehs = population::nearCount(2, at, kRadius, all);
}

// The pointers never to touch.
std::unordered_set<uintptr_t> keptPointers(Ped me, int& n, std::unordered_set<uintptr_t>& ours) {
    std::unordered_set<uintptr_t> keep;
    bool mineNow = true;
    auto add = [&](Entity e) {
        if (!e.valid()) return;
        if (uintptr_t p = resolveEntity(&e)) {
            keep.insert(p);
            if (mineNow) ours.insert(p);
        }
    };
    auto addWithCar = [&](Ped p) {
        add(p);
        if (p.valid() && PED::IS_PED_IN_ANY_VEHICLE(p, FALSE, FALSE, FALSE))
            add(vh::invoke<Entity>(0xE5D157829F6B52FEull, p, FALSE));  // GET_VEHICLE_PED_IS_USING
    };
    addWithCar(me);
    for (auto& [l, mv] : g_myVehicles) add(mv.veh);
    mineNow = false;
    for (auto& [id, rm] : g_remotes) {
        if (!rm.spawned) continue;
        if (rm.kind == ENTITY_VEHICLE) add(rm.ped);
        else addWithCar(rm.ped);
    }
    n = static_cast<int>(keep.size());
    return keep;
}

bool start(Ped me, bool peds, bool cars, const char* why, float radius = kRadius, bool quiet = false) {
    if (g.on && g.quiet && !quiet) {
        logf("clearworld: a world sweep was under way (%zu of %zu done): this one takes over", g.at, g.list.size());
        g.on = false;
    }
    if (g.on) {
        if (quiet) return false;
        logf("clearworld: already clearing: not started again");
        kit::chatNote("clearworld", "already clearing", kit::kSun);
        return false;
    }
    if (getGameVersion() != 1794606036u) {
        if (quiet) {
            if (!g_sweep.startSaid) logf("world sweep: only build 1.0.2.1 is known (0x2A6520); off");
            g_sweep.startSaid = true;
            return false;
        }
        logf("clearworld: only build 1.0.2.1 is known (0x2A6520); nothing done");
        kit::chatNote("clearworld", "only game build 1.0.2.1 is known: nothing done", kit::kSun);
        return false;
    }
    if (g_refBroken) {
        if (quiet) return false;
        logf("clearworld: off since the reference check failed: nothing done");
        kit::chatNote("clearworld", "off: the reference check failed earlier (see the log)", kit::kSun);
        return false;
    }
    Job j;
    j.peds = peds;
    j.cars = cars;
    j.why = why;
    j.quiet = quiet;
    j.radius = radius;
    if (population::g.posAt == -1) population::findPos(me);  // countNear looks for it, a sweep does not count
    if (!quiet) {
        countNear(me, j.beforePeds, j.beforeVehs);
        logf("clearworld: start (%s, %s%s): %d people, %d vehicles within %.0f m", why, peds ? "people" : "",
             cars ? (peds ? " and cars" : "cars") : "", j.beforePeds, j.beforeVehs, kRadius);
    }
    // Our own ped first: its pointer made into a reference must be PLAYER_PED_ID(), else the function is not what
    // we read and nothing is touched again this run.
    uintptr_t mine = resolveEntity(&me);
    Entity back;
    bool made = guardedMakeRef(mine, back);
    if (!mine || !made || back != me) {
        g_refBroken = true;
        logf("clearworld: our ped's pointer %p made into a reference gave %016llX:%016llX (%s), PLAYER_PED_ID() is "
             "%016llX:%016llX: the reference function is not what we think; nothing deleted, clearworld off",
             reinterpret_cast<void*>(mine), (unsigned long long)back.a, (unsigned long long)back.b, made ? "made" : "failed",
             (unsigned long long)me.a, (unsigned long long)me.b);
        logf("clearworld: done (nothing deleted)");
        if (!quiet) kit::chatNote("clearworld", "the reference check failed: nothing deleted (see the log)", kit::kSun);
        else logf("world sweep: off (the reference check failed)");
        return false;
    }
    int keptN = 0;
    std::unordered_set<uintptr_t> ours;
    auto keep = keptPointers(me, keptN, ours);
    Vector3 at = ENTITY::GET_ENTITY_COORDS(me, FALSE);
    // People before cars: a car's driver goes first, then the car.
    for (int type : {3, 2}) {
        if ((type == 3 && !peds) || (type == 2 && !cars)) continue;
        for (uintptr_t p : poolEntries(type, 8192)) {
            float x = 0, y = 0, z = 0;
            if (population::g.posAt < 0 || !population::entityPos(p, x, y, z)) {
                ++j.skipBad;
                continue;
            }
            float d = std::sqrt((x - at.x) * (x - at.x) + (y - at.y) * (y - at.y) + (z - at.z) * (z - at.z));
            if (d > j.radius) {
                ++j.skipFar;
                continue;
            }
            if (keep.count(p)) {
                ++(ours.count(p) ? j.skipOwn : j.skipRemote);
                continue;
            }
            // Sharing people (npcsync.h) / traffic (trafficsync.h): a world sweep leaves what we share, and
            // ambient candidates while we still have room to claim them.
            bool sharing = quiet && type == 3 && npcsync::active();
            if (sharing && npcsync::shares(p)) {
                ++j.skipOwn;
                continue;
            }
            bool sharingVeh = quiet && type == 2 && trafficsync::active();
            if (sharingVeh && trafficsync::shares(p)) {
                ++j.skipOwn;
                continue;
            }
            Target t;
            t.ptr = p;
            t.vehicle = type == 2;
            t.dist = d;
            if (!refOf(p, t.ref)) {
                ++j.skipBad;
                continue;
            }
            bool mission = false, player = false;
            if (!guardedBool(0xB24B442EEC7E6F09ull, t.ref, mission)) {  // IS_ENTITY_A_MISSION_ENTITY
                if (!quiet) logf("clearworld: IS_ENTITY_A_MISSION_ENTITY failed (guarded) on %p: skipped", reinterpret_cast<void*>(p));
                ++j.skipBad;
                continue;
            }
            if (mission) {
                ++j.skipMission;
                continue;
            }
            if (sharingVeh && (d > trafficsync::radius() || !trafficsync::full()) && !trafficsync::yieldsAt(x, y, z)) {
                ++j.skipShared;
                continue;
            }
            if (type == 3) {
                if (!guardedBool(0x73934974EDACB3CBull, t.ref, player) || player) {  // IS_PED_A_PLAYER
                    ++j.skipPlayer;
                    continue;
                }
                if (sharing && !PED::IS_PED_IN_ANY_VEHICLE(t.ref, FALSE, FALSE, FALSE) &&
                    (d > npcsync::radius() || !npcsync::full()) && !npcsync::yieldsAt(x, y, z)) {
                    ++j.skipShared;
                    continue;
                }
                // In a car we keep (a remote's copy, or shared traffic): stays.
                if (PED::IS_PED_IN_ANY_VEHICLE(t.ref, FALSE, FALSE, FALSE)) {
                    Entity v = vh::invoke<Entity>(0xE5D157829F6B52FEull, t.ref, FALSE);
                    uintptr_t vp = v.valid() ? resolveEntity(&v) : 0;
                    if (vp && (keep.count(vp) || trafficsync::shares(vp))) {
                        ++j.skipRemote;
                        continue;
                    }
                }
            }
            t.model = modelOf(t.ref);
            j.list.push_back(t);
        }
    }
    if (!quiet) logf("clearworld: %zu to delete; skipped %d ours, %d remote players' and cars' (and their cars), %d mission "
         "entities, %d players, %d beyond %.0f m, %d unreadable or not resolving (%d pointers kept)",
         j.list.size(), j.skipOwn, j.skipRemote, j.skipMission, j.skipPlayer, j.skipFar, kRadius, j.skipBad, keptN);
    if (quiet) {
        ++g_sweep.runs;
        if (!g_sweep.startSaid) {
            g_sweep.startSaid = true;
            logf("world sweep: the first: %zu to delete within %.0f m (%s%s); skipped %d ours, %d remote copies, %d mission "
                 "entities, %d players", j.list.size(), radius, peds ? "people" : "", cars ? (peds ? " and cars" : "cars") : "",
                 j.skipOwn, j.skipRemote, j.skipMission, j.skipPlayer);
        }
    }
    j.on = true;
    g = std::move(j);
    if (g.list.empty()) {
        g.on = false;
        if (quiet) return true;
        g.doneAt = nowMs();
        g.afterSaid = false;
        logf("clearworld: done: nothing to delete");
    }
    return true;
}

bool guardedDelete(Entity ref, bool vehicle) {
    __try {
        ENTITY::SET_ENTITY_AS_MISSION_ENTITY(ref, TRUE, TRUE);
        Entity r = ref;  // the DELETE_* natives take the address of a reference and clear it
        if (vehicle) vh::invoke<void>(0x73B58F071DF56F62ull, reinterpret_cast<Any>(&r));  // DELETE_VEHICLE
        else PED::DELETE_PED(reinterpret_cast<Any>(&r));
        if (ENTITY::DOES_ENTITY_EXIST(ref)) {
            r = ref;
            ENTITY::DELETE_ENTITY(reinterpret_cast<Any>(&r));
        }
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// world_sweep_new: a person the game has just made goes at once. Every frame the ped pool is walked (pointers only,
// a few hundred slots); a pointer not there the frame before is new, and if it is the game's own person (not ours,
// not a remote player's copy or a person in one of their cars, not shared, not a mission entity, not a player) it is
// deleted that same frame, wherever it is: no radius, so none is seen walking far off either. Up to kNewPerFrame a
// frame; the rest the next. world_sweep stays for whatever this misses. "world sweep new:" every 60 s in the log.
constexpr int kNewPerFrame = 16;
struct NewPeds {
    std::unordered_set<uintptr_t> seen;
    std::vector<uintptr_t> waiting;   // new ones not looked at yet (over kNewPerFrame)
    uint64_t saidAt = 0;
    int deleted = 0, kept = 0, failed = 0, failSaid = 0;
    bool startSaid = false;
} g_new;

void newPedsStep(Ped me, uint64_t now) {
    if (!g_cfg.playersOnly || !g_cfg.emptyWorld || g_refBroken) return;
    if (freeroam::g.on && freeroam::g.peds >= 0) return;  // freeroam_peds sets the people: they stay
    if (getGameVersion() != 1794606036u) {
        if (!g_new.startSaid) logf("world sweep new: only build 1.0.2.1 is known (0x2A6520); off");
        g_new.startSaid = true;
        return;
    }
    // Our own ped's reference first, as start() checks: else the reference function is not what we read.
    if (!g_new.startSaid) {
        uintptr_t mine = resolveEntity(&me);
        Entity back;
        if (!mine || !guardedMakeRef(mine, back) || back != me) {
            g_refBroken = true;
            logf("world sweep new: our ped's reference did not come back as PLAYER_PED_ID(): off");
            return;
        }
        g_new.startSaid = true;
        g_new.saidAt = now;
        logf("world sweep new: on (a new person of the game's own is deleted the frame it appears, %d a frame at most)", kNewPerFrame);
    }
    std::unordered_set<uintptr_t> now_;
    for (uintptr_t p : poolEntries(3, 8192)) {
        now_.insert(p);
        if (!g_new.seen.count(p)) g_new.waiting.push_back(p);
    }
    g_new.seen = std::move(now_);
    if (!g_new.waiting.empty()) {
        int keptN = 0;
        std::unordered_set<uintptr_t> ours;
        auto keep = keptPointers(me, keptN, ours);
        int done = 0;
        size_t i = 0;
        for (; i < g_new.waiting.size() && done < kNewPerFrame; ++i) {
            uintptr_t p = g_new.waiting[i];
            if (!g_new.seen.count(p)) continue;  // gone already
            ++done;
            if (keep.count(p) || (npcsync::active() && (npcsync::shares(p) || npcsync::keepsNew(p, me)))) {
                ++g_new.kept;
                continue;
            }
            Entity ref;
            if (!refOf(p, ref)) {
                ++g_new.kept;
                continue;
            }
            bool mission = false, player = false;
            if (!guardedBool(0xB24B442EEC7E6F09ull, ref, mission) || mission ||   // IS_ENTITY_A_MISSION_ENTITY
                !guardedBool(0x73934974EDACB3CBull, ref, player) || player) {     // IS_PED_A_PLAYER
                ++g_new.kept;
                continue;
            }
            if (PED::IS_PED_IN_ANY_VEHICLE(ref, FALSE, FALSE, FALSE)) {
                Entity v = vh::invoke<Entity>(0xE5D157829F6B52FEull, ref, FALSE);  // GET_VEHICLE_PED_IS_USING
                uintptr_t vp = v.valid() ? resolveEntity(&v) : 0;
                if (vp && (keep.count(vp) || trafficsync::shares(vp))) {
                    ++g_new.kept;
                    continue;
                }
            }
            if (!guardedDelete(ref, false) || ENTITY::DOES_ENTITY_EXIST(ref)) {
                ++g_new.failed;
                if (g_new.failSaid++ < 5) logf("world sweep new: a new person (model 0x%016llX) could not be deleted", (unsigned long long)modelOf(ref));
                continue;
            }
            ++g_new.deleted;
        }
        g_new.waiting.erase(g_new.waiting.begin(), g_new.waiting.begin() + static_cast<std::ptrdiff_t>(i));
    }
    if (now - g_new.saidAt >= 60000) {
        if (g_new.deleted || g_new.failed)
            logf("world sweep new: %d new people deleted as they appeared in the last %llu s (%d kept: ours, players' or "
                 "shared; %d failed; %zu waiting)", g_new.deleted, (unsigned long long)((now - g_new.saidAt) / 1000), g_new.kept,
                 g_new.failed, g_new.waiting.size());
        g_new.saidAt = now;
        g_new.deleted = g_new.kept = g_new.failed = 0;
    }
}

// world_sweep_new for cars: a car the game makes, anywhere on the map, goes once it has been there kNewCarWaitMs.
// The 2 s world_sweep only reaches world_sweep_radius (300 m), and the police cars, fire engines, ambulances and buses
// the game still sends out with its traffic off were seen driving about further off. Every frame the vehicle pool is
// walked (pointers only); a pointer not there the frame before is new. After kNewCarWaitMs (our own copies and a
// resource's CreateVehicle are made mission entities a few frames after they appear in the pool) it is deleted, with
// the game's own people in it, unless it is ours, a remote player's copy (or the car one sits in), a mission entity,
// or someone in it is a player, one of our copies or a mission entity. Up to kNewPerFrame a frame. Its first pass
// takes every car already in the pool as new, so the ones left from before the world was emptied go too.
// "world sweep cars:" every 60 s in the log, and the model of each car kept as a mission entity (the first 12).
constexpr uint64_t kNewCarWaitMs = 1500;
constexpr int kNewCarsSaid = 12;
struct NewCars {
    std::unordered_set<uintptr_t> seen;
    std::vector<std::pair<uintptr_t, uint64_t>> waiting;  // new ones and when they were first seen
    std::unordered_set<uint64_t> missionSaid;             // models said as kept mission entities
    uint64_t saidAt = 0;
    int deleted = 0, people = 0, kept = 0, mission = 0, failed = 0, failSaid = 0;
    bool startSaid = false;
} g_newCars;

void newCarsStep(Ped me, uint64_t now) {
    if (!g_cfg.playersOnly || !g_cfg.emptyWorld || g_refBroken || trafficsync::active()) return;
    if (freeroam::g.on && freeroam::g.cars >= 0) return;  // freeroam_cars sets the cars: they stay
    if (getGameVersion() != 1794606036u) {
        if (!g_newCars.startSaid) logf("world sweep cars: only build 1.0.2.1 is known (0x2A6520); off");
        g_newCars.startSaid = true;
        return;
    }
    if (!g_newCars.startSaid) {
        uintptr_t mine = resolveEntity(&me);
        Entity back;
        if (!mine || !guardedMakeRef(mine, back) || back != me) {
            g_refBroken = true;
            logf("world sweep cars: our ped's reference did not come back as PLAYER_PED_ID(): off");
            return;
        }
        g_newCars.startSaid = true;
        g_newCars.saidAt = now;
        logf("world sweep cars: on (a car of the game's own is deleted %llu ms after it appears, anywhere, %d a frame at most)",
             (unsigned long long)kNewCarWaitMs, kNewPerFrame);
    }
    std::unordered_set<uintptr_t> now_;
    for (uintptr_t p : poolEntries(2, 8192)) {
        now_.insert(p);
        if (!g_newCars.seen.count(p)) g_newCars.waiting.emplace_back(p, now);
    }
    g_newCars.seen = std::move(now_);
    if (g_newCars.waiting.empty()) return;
    int keptN = 0;
    std::unordered_set<uintptr_t> ours;
    auto keep = keptPointers(me, keptN, ours);
    int done = 0;
    std::vector<std::pair<uintptr_t, uint64_t>> later;
    for (auto& [p, since] : g_newCars.waiting) {
        if (!g_newCars.seen.count(p)) continue;  // gone already
        if (done >= kNewPerFrame || now - since < kNewCarWaitMs) {
            later.emplace_back(p, since);
            continue;
        }
        ++done;
        if (keep.count(p)) {
            ++g_newCars.kept;
            continue;
        }
        Entity ref;
        if (!refOf(p, ref)) {
            ++g_newCars.kept;
            continue;
        }
        bool mission = false;
        if (!guardedBool(0xB24B442EEC7E6F09ull, ref, mission)) {  // IS_ENTITY_A_MISSION_ENTITY
            ++g_newCars.kept;
            continue;
        }
        if (mission) {
            ++g_newCars.mission;
            uint64_t model = modelOf(ref);
            if (g_newCars.missionSaid.size() < kNewCarsSaid && g_newCars.missionSaid.insert(model).second)
                logf("world sweep cars: a car of model 0x%016llX kept: a mission entity (a script's)", (unsigned long long)model);
            continue;
        }
        // Who is in it: a player, one of ours or a mission entity keeps the car; the game's own people go with it.
        std::vector<Entity> riders;
        bool keepCar = false;
        for (int seat = -1; seat <= 15 && !keepCar; ++seat) {
            Entity r = pedInSeat(ref, seat);
            if (!r.valid() || !ENTITY::DOES_ENTITY_EXIST(r)) continue;
            uintptr_t rp = resolveEntity(&r);
            bool rMission = false, rPlayer = false;
            if (!rp || keep.count(rp) || !guardedBool(0xB24B442EEC7E6F09ull, r, rMission) || rMission ||
                !guardedBool(0x73934974EDACB3CBull, r, rPlayer) || rPlayer) {  // IS_ENTITY_A_MISSION_ENTITY, IS_PED_A_PLAYER
                keepCar = true;
                break;
            }
            riders.push_back(r);
        }
        if (keepCar) {
            ++g_newCars.kept;
            continue;
        }
        for (Entity& r : riders)
            if (guardedDelete(r, false) && !ENTITY::DOES_ENTITY_EXIST(r)) ++g_newCars.people;
        uint64_t model = modelOf(ref);
        if (!guardedDelete(ref, true) || ENTITY::DOES_ENTITY_EXIST(ref)) {
            ++g_newCars.failed;
            if (g_newCars.failSaid++ < 5) logf("world sweep cars: a car (model 0x%016llX) could not be deleted", (unsigned long long)model);
            continue;
        }
        ++g_newCars.deleted;
    }
    g_newCars.waiting = std::move(later);
    if (now - g_newCars.saidAt >= 60000) {
        if (g_newCars.deleted || g_newCars.failed || g_newCars.mission)
            logf("world sweep cars: %d cars of the game's own deleted in the last %llu s (with %d people in them; %d kept: ours, "
                 "players' or with a player in them; %d kept as mission entities; %d failed; %zu waiting)",
                 g_newCars.deleted, (unsigned long long)((now - g_newCars.saidAt) / 1000), g_newCars.people, g_newCars.kept,
                 g_newCars.mission, g_newCars.failed, g_newCars.waiting.size());
        g_newCars.saidAt = now;
        g_newCars.deleted = g_newCars.people = g_newCars.kept = g_newCars.mission = g_newCars.failed = 0;
    }
}

// Every frame, from tick().
void step(Ped me, uint64_t now) {
    {
        bool upNew = me.valid() && !DLC::GET_IS_LOADING_SCREEN_ACTIVE() && CAM::IS_SCREEN_FADED_IN();
        if (upNew) newPedsStep(me, now);
        if (upNew) newCarsStep(me, now);
    }
    if (g.on) {
        for (int k = 0; k < kPerFrame && g.at < g.list.size(); ++k, ++g.at) {
            Target& t = g.list[g.at];
            // Still the same entity (a frame or more since the list was made)?
            if (resolveEntity(&t.ref) != t.ptr || !ENTITY::DOES_ENTITY_EXIST(t.ref)) {
                ++g.gone;
                continue;
            }
            // A car with someone still in it (a person we kept, or one whose deletion failed) stays.
            if (t.vehicle) {
                Entity who;
                for (int seat = -1; seat <= 6 && !who.valid(); ++seat) {
                    Entity p = pedInSeat(t.ref, seat);
                    if (p.valid() && ENTITY::DOES_ENTITY_EXIST(p)) who = p;
                }
                if (who.valid()) {
                    ++g.occupied;
                    if (!g.quiet) logf("clearworld: vehicle model 0x%016llX at %.1f m kept: someone is still in it", (unsigned long long)t.model,
                         t.dist);
                    continue;
                }
            }
            if (!guardedDelete(t.ref, t.vehicle)) {
                ++g.failed;
                if (g.quiet && g_sweep.failSaid++ >= 5) continue;
                logf("clearworld: deleting %s model 0x%016llX at %.1f m failed (guarded)", t.vehicle ? "vehicle" : "ped",
                     (unsigned long long)t.model, t.dist);
                continue;
            }
            if (ENTITY::DOES_ENTITY_EXIST(t.ref)) {
                ++g.failed;
                if (g.quiet && g_sweep.failSaid++ >= 5) continue;
                logf("clearworld: %s model 0x%016llX at %.1f m is still there after DELETE", t.vehicle ? "vehicle" : "ped",
                     (unsigned long long)t.model, t.dist);
                continue;
            }
            ++g.deleted;
            if (g.quiet) {
                ++(t.vehicle ? g_sweep.cars : g_sweep.peds);
                continue;
            }
            logf("clearworld: deleted %s model 0x%016llX at %.1f m", t.vehicle ? "vehicle" : "ped", (unsigned long long)t.model,
                 t.dist);
        }
        if (g.at >= g.list.size()) {
            g.on = false;
            if (g.quiet) {
                g_sweep.failed += g.failed;
                return;
            }
            g.doneAt = now;
            g.afterSaid = false;
            logf("clearworld: done: %zu tried, %d deleted, %d failed, %d gone before their turn, %d cars kept with someone "
                 "in them", g.list.size(), g.deleted, g.failed, g.gone, g.occupied);
            char b[96];
            snprintf(b, sizeof b, "deleted %d of %zu (%d failed)", g.deleted, g.list.size(), g.failed);
            kit::chatNote("clearworld", b, kit::kSun);
        }
        return;
    }
    if (!g.afterSaid && now - g.doneAt >= 1000 && me.valid()) {
        g.afterSaid = true;
        int peds = 0, vehs = 0;
        countNear(me, peds, vehs);
        logf("clearworld: 1 s after: %d people, %d vehicles within %.0f m (before: %d, %d)", peds, vehs, kRadius,
             g.beforePeds, g.beforeVehs);
    }
    // world_sweep: the world up, in a game with players only and an empty world.
    bool up = me.valid() && !DLC::GET_IS_LOADING_SCREEN_ACTIVE() && CAM::IS_SCREEN_FADED_IN();
    if (g_cfg.worldSweep > 0 && g_cfg.playersOnly && g_cfg.emptyWorld && up) {
        bool peds = !(freeroam::g.on && freeroam::g.peds >= 0), cars = !(freeroam::g.on && freeroam::g.cars >= 0);
        if (!g_sweep.last) g_sweep.last = g_sweep.saidAt = now;  // the first one N s after the world is up
        if ((peds || cars) && now - g_sweep.last >= static_cast<uint64_t>(g_cfg.worldSweep) * 1000) {
            g_sweep.last = now;
            start(me, peds, cars, "world_sweep", g_cfg.worldSweepRadius, true);
        }
        if (now - g_sweep.saidAt >= 60000) {
            if (g_sweep.peds || g_sweep.cars || g_sweep.failed)
                logf("world sweep: deleted %d people and %d cars within %.0f m in the last %llu s (%d sweeps, %d failed)",
                     g_sweep.peds, g_sweep.cars, g_cfg.worldSweepRadius, (unsigned long long)((now - g_sweep.saidAt) / 1000),
                     g_sweep.runs, g_sweep.failed);
            g_sweep.saidAt = now;
            g_sweep.peds = g_sweep.cars = g_sweep.failed = g_sweep.runs = 0;
        }
    }
    if (g_cfg.clearWorldEvery > 0 && me.valid() && !DLC::GET_IS_LOADING_SCREEN_ACTIVE() && CAM::IS_SCREEN_FADED_IN()) {
        if (!g_lastAuto) g_lastAuto = now;  // the first one N s after the world is up
        if (now - g_lastAuto >= static_cast<uint64_t>(g_cfg.clearWorldEvery) * 1000) {
            g_lastAuto = now;
            start(me, true, true, "clear_world_every");
        }
    }
}

// "clearworld", "clearworld peds", "clearworld cars" (with or without a slash).
bool command(const std::string& line) {
    std::string l = line;
    if (!l.empty() && l[0] == '/') l.erase(0, 1);
    if (l.rfind("clearworld", 0) != 0) return false;
    std::string arg = l.size() > 10 ? l.substr(10) : "";
    while (!arg.empty() && arg[0] == ' ') arg.erase(0, 1);
    bool peds = arg.empty() || arg == "peds" || arg == "people";
    bool cars = arg.empty() || arg == "cars" || arg == "vehicles";
    if (!peds && !cars) {
        kit::chatNote("clearworld", "clearworld, clearworld peds or clearworld cars", kit::kSun);
        return true;
    }
    logf("clearworld: asked in the chat (%s)", line.c_str());
    Ped me = PLAYER::PLAYER_PED_ID();
    if (!me.valid()) {
        logf("clearworld: PLAYER_PED_ID invalid: nothing done");
        kit::chatNote("clearworld", "no ped of ours yet: nothing done", kit::kSun);
        return true;
    }
    if (start(me, peds, cars, "chat")) {
        char b[96];
        snprintf(b, sizeof b, "deleting %zu within %.0f m (log: clearworld)", g.list.size(), kRadius);
        if (!g.list.empty()) kit::chatNote("clearworld", b, kit::kSun);
        else kit::chatNote("clearworld", "nothing to delete", kit::kSun);
    }
    return true;
}

}  // namespace clearworld
