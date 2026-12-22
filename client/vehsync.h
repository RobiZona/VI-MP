// A vehicle's look and state the same in every game: its preset (variant, paint and fitted parts), its doors, tyres,
// windows and health, whether it burns out and its headlights go from whoever drives it to the others in
// NODE_VEHSTATE (vehstate.h), and their copies apply what differs.
// vimp.ini: veh_state=0 turns the whole node off; veh_look the preset, veh_parts the doors, tyres, windows and
// health, veh_burnout the burnout, veh_lights the headlights and high beams. Included by vimp.cpp inside its
// namespace, after pendingguard.h; log lines start "veh state:", "veh look:", "veh paint:" and
// "veh lights:".
//
// Ported from ReVIved-MP (https://github.com/ReVIvedMP/ReVIved-MP, commit 60ea182), client/src/game/dedicated.rs
// (veh_look_comp, veh_preset, veh_preset_tick, VehNatives and veh_status_tick), GPL-3.0-or-later, Copyright (c) the
// ReVIvedMP contributors.
// Changed: written in C++ for VI:MP's client; preset and state go in one state node of the vehicle entity; a car
// handed over keeps the preset its maker said; a repair is told by a broken part becoming whole (not only by the
// whole car reading as new); doors are left alone on a copy while someone gets in or out; burnout and lights are
// added (the lights' reader is not from there: it was read from the game's dump).
#pragma once

namespace vsync {

// ---- the preset --------------------------------------------------------------------------------
// The game's lookup of a vehicle's appearance component by its id (component 0x1E), as the worker of
// _APPLY_VEHICLE_PRESET_BY_HASH uses it; the preset is the u32 at the component's +0x2E4.
const GameFn kLookComp = {
    0x4E68150, {0x89, 0xC8, 0x25, 0x00, 0x00, 0x3E, 0x00, 0x3D, 0x00, 0x00, 0x04, 0x00, 0x75, 0x3A, 0x81, 0xE1},
    "appearance lookup"};
constexpr uint32_t kPresetAt = 0x2E4;
constexpr uint64_t kApplyPreset = 0x6641A3E95C5A9BCFull;  // _APPLY_VEHICLE_PRESET_BY_HASH(vehicle, preset)

// ---- the lights' reader --------------------------------------------------------------------------
// No native reads a vehicle's lights. SET_VEHICLE_LIGHTS and SET_VEHICLE_FULLBEAM write them as variables of the
// vehicle, looked up by its id, and the game's own code reads them back with the function below (read from the dump).
const GameFn kStateStore = {
    0x4E9DBE0, {0x89, 0xC8, 0x25, 0x00, 0x00, 0x3E, 0x00, 0x3D, 0x00, 0x00, 0x04, 0x00, 0x75, 0x3A, 0x81, 0xE1},
    "vehicle variables lookup"};
const GameFn kStateBool = {
    0x6BD00, {0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE, 0x89, 0xD1, 0xE8, 0xD1, 0x01, 0x00, 0x00, 0x83},
    "vehicle variable read"};
constexpr uint32_t kLightsVar = 0xC6A2C4F2, kHighBeamVar = 0xE3A0BAC9;

constexpr uint64_t kGetPaintSlot = 0x5F92584040AFFA8Bull;  // (vehicle, slot) -> item
constexpr uint64_t kFitModItem = 0xF8D9720AB9633C40ull;    // (vehicle, item, false)
constexpr uint64_t kRemoveModItem = 0xBAF45734DD937C4Eull;  // (vehicle, item)
constexpr uint32_t kPaint1 = 0xFDB508CBu, kPaint2 = 0x96853611u;
constexpr uint32_t kSirenParts[] = {0x4FD248B1u, 0xE98F6CA0u, 0xECEABCD5u, 0x8B99F1D5u};

int g_on = -1, g_look = -1, g_lights = -1, g_paint = -1;  // -1 not checked, 0 off, 1 on
uintptr_t g_base = 0;

// What the server holds of each vehicle, as far as we know: said by its driver, or sent by us.
struct Known {
    vehstate::State st;
    uint16_t version = 0;  // of the node: the next one we send is newer
    bool any = false;
    uint64_t sentAt = 0, saidAt = 0;
    Vehicle read;          // ours: the handle whose first reading was logged
    uint64_t hitAt = 0;    // ours: when others' hits (KIND_VEH_HIT) were last broken on it: read and sent at any range
};
std::map<uint16_t, Known> g_known;
// C12: windows and tyres others broke on their copies of our vehicles (KIND_VEH_HIT), broken on ours at the next step.
struct HitIn { uint16_t net; uint8_t windows, tyres; };
std::vector<HitIn> g_hitsIn;
// Models on which SMASH_VEHICLE_WINDOW left a copy's window in place (seen on a synctest copy, 21-12): their copies
// have windows removed at once, as before, for the rest of the session.
std::set<uint64_t> g_noSmash;
// A copy of someone else's vehicle, and what we did to it.
struct Copy {
    Vehicle v;
    uint64_t since = 0;
    uint32_t preset = 0;  // the preset the tries are for
    int tries = 0;
    uint64_t triedAt = 0;
    bool said = false;  // applied or refused, once
    // The paint: the items the tries are for, as the preset's.
    uint32_t paintPri = 0, paintSec = 0;
    int paintTries = 0;
    uint64_t paintAt = 0;
    bool paintSaid = false;
    // What we last put on it (read from it first).
    vehstate::State have;
    bool haveRead = false, burnout = false;
    bool partsSettled = false;  // its parts compared once since it was made: what breaks after that breaks live
    uint64_t partsAfter = 0;  // not before: it was just made or dressed
    uint64_t lightsAt = 0, lightsSaidAt = 0;
    uint8_t lightsWant = 0;
    int lightsTries = 0;
    bool highHeld = false;  // its high beams took and are kept on (keepHighBeams)
    int highAgain = 0;      // how many times they were put back on since
    // Someone getting in or out: its doors are left alone until then.
    uint64_t busyUntil = 0, saidAt = 0;
    Entity seats[4] = {};
    bool seatsRead = false, weIn = false;
    bool wrecked = false;  // blown up here because its driver's blew up (veh_wreck)
    bool horn = false, engineOn = false, sirenAudio = false, locked = false;  // horn: the copy's is sounding (ours)
    uint64_t sirenAt = 0;     // when the copy's siren was last set (at most every 1.5 s)
    uint64_t roofAt = 0;      // when the copy's roof was last moved (at most every 2 s)
    uint64_t fireAt = 0;      // when we last set the copy on fire (at most every 3 s)
    bool fireLit = false;     // the copy burns because we lit it (only that fire is put out here)
    bool sirenParts = false;  // the police parts fitted (once: they were fitted every frame before)
    uint8_t indicators = 0;
    uint64_t indicatorsAt = 0;  // when the copy's indicators were last set
    uint32_t radio = 0;
    // C12: windows and tyres broken here that we told its owner of (KIND_VEH_HIT), and when we last looked.
    uint8_t toldWindows = 0, toldTyres = 0;
    uint64_t hitScanAt = 0;
    // Windows smashed on it (SMASH_VEHICLE_WINDOW): looked at again at smashCheckAt, and removed if still there.
    uint8_t smashCheck = 0;
    uint64_t smashCheckAt = 0;
};
std::map<uint16_t, Copy> g_copies;
std::map<uint16_t, uint16_t> g_playerCar;  // remote player -> the vehicle its VEHICLE node last named (0: none)
std::map<uint16_t, uint16_t> g_playerLeft;  // and the one it last got out of
uint64_t g_lastStep = 0;

bool on() {
    if (g_on >= 0) return g_on == 1;
    g_on = 0;
    if (!g_cfg.vehState) {
        logf("veh state: off: veh_state=0");
        logf("veh look: off: veh_state=0");
        logf("veh lights: off: veh_state=0");
        g_look = g_lights = 0;
        return false;
    }
    g_on = 1;
    logf("veh state: on (node %u; parts %d, burnout %d)", vehstate::NODE_VEHSTATE, (int)g_cfg.vehParts, (int)g_cfg.vehBurnout);
    g_look = 0;
    g_base = reinterpret_cast<uintptr_t>(getGameBase());
    if (!g_cfg.vehLook) logf("veh look: off: veh_look=0");
    else if (!g_base) logf("veh look: off: no game image");
    else if (!headMatches(g_base, kLookComp) || !headMatches(g_base, kObjectFromRef)) {
        const GameFn& f = !headMatches(g_base, kLookComp) ? kLookComp : kObjectFromRef;
        logf("veh look: off: the %s at +0x%X is not what the dump has (%s)", f.what, f.rva, headText(g_base, f.rva).c_str());
    } else {
        g_look = 1;
        logf("veh look: on (appearance lookup matches the dump)");
    }
    g_paint = 0;
    if (!nativeExists(kGetPaintSlot) || !nativeExists(kFitModItem) || !nativeExists(kRemoveModItem))
        logf("veh paint: off: mod-slot natives not in this game");
    else if (!g_base || !headMatches(g_base, kLookComp) || !headMatches(g_base, kObjectFromRef))
        logf("veh paint: off: the mod component's lookup is not what the dump has");
    else {
        g_paint = 1;
        logf("veh paint: on (mod-slot natives found; Kerosene vehcustom path)");
    }
    g_lights = 0;
    if (!g_cfg.vehLights) logf("veh lights: off: veh_lights=0");
    else if (!g_base) logf("veh lights: off: no game image");
    else {
        const GameFn* wrong = nullptr;
        for (const GameFn* f : {&kStateStore, &kStateBool, &kObjectFromRef})
            if (!wrong && !headMatches(g_base, *f)) wrong = f;
        if (wrong) {
            logf("veh lights: off: the %s at +0x%X is not what the dump has (%s)", wrong->what, wrong->rva,
                 headText(g_base, wrong->rva).c_str());
        } else {
            g_lights = 1;
            logf("veh lights: on (the lights' reader matches the dump)");
        }
    }
    return true;
}

uint64_t lookComp(uint32_t id) {
    __try {
        return reinterpret_cast<uint64_t (*)(uint32_t)>(g_base + kLookComp.rva)(id);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}

// false: not readable (no object, no component).
bool readPreset(Vehicle v, uint32_t& preset) {
    uintptr_t object = 0;
    uint32_t id = 0;
    if (g_look != 1 || !vehicleObject(v, object, id)) return false;
    uint64_t comp = lookComp(id);
    return comp >= 0x10000 && readU32(static_cast<uintptr_t>(comp) + kPresetAt, preset);
}

// 1 read, 0 the vehicle has no variables, -1 the call faulted.
int askLights(uint32_t id, bool& lights, bool& high) {
    __try {
        uint64_t store = reinterpret_cast<uint64_t (*)(uint32_t)>(g_base + kStateStore.rva)(id);
        if (store < 0x10000) return 0;
        auto get = reinterpret_cast<bool (*)(uint64_t, uint32_t)>(g_base + kStateBool.rva);
        lights = get(store, kLightsVar);
        high = get(store, kHighBeamVar);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return -1;
    }
}

bool readLights(Vehicle v, bool& lights, bool& high) {
    uintptr_t object = 0;
    uint32_t id = 0;
    if (g_lights != 1 || !vehicleObject(v, object, id)) return false;
    int got = askLights(id, lights, high);
    if (got < 0) {
        g_lights = 0;
        logf("veh lights: off: reading them failed (guarded)");
    }
    return got == 1;
}

bool putLights(Vehicle v, bool lights, bool high, bool setLights, bool setHigh) {
    __try {
        if (setLights) vh::invoke<void>(0x6AD351829D60F5F1ull, v, lights ? 2 : 1);  // SET_VEHICLE_LIGHTS: on, off
        if (setHigh) vh::invoke<void>(0x9408EC238C9C66B2ull, v, high ? TRUE : FALSE);  // SET_VEHICLE_FULLBEAM
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool applyPreset(Vehicle v, uint32_t preset) {
    __try {
        vh::invoke<void>(kApplyPreset, v, preset);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

uint32_t paintSlot(Vehicle v, uint32_t slot) {
    __try {
        return vehstate::paintItem(vh::invoke<uint32_t>(kGetPaintSlot, v, static_cast<uint64_t>(slot)), slot);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}

// false: neither slot has an item (or the vehicle has no mod component).
bool readPaint(Vehicle v, uint32_t& pri, uint32_t& sec) {
    pri = sec = 0;
    if (g_paint != 1) return false;
    pri = paintSlot(v, kPaint1);
    sec = paintSlot(v, kPaint2);
    return pri || sec;
}

bool fitMod(Vehicle v, uint32_t item) {
    __try {
        vh::invoke<void>(kFitModItem, v, static_cast<uint64_t>(item), uint64_t(0));
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// Whether the vehicle has the mod component its items are in. The fit and remove natives do not check: without it they
// read through a null pointer while they hold the game's script lock (their handlers, game+0x4A7E390 and
// game+0x4A8CF40), and a guarded fault there would leave the lock taken. So nothing is fitted before this says yes.
bool hasModComp(Vehicle v) {
    uintptr_t object = 0;
    uint32_t id = 0;
    return vehicleObject(v, object, id) && lookComp(id) >= 0x10000;
}

// As the mod shop does: the item in the slot off, the new one on. false: a call faulted.
bool putPaint(Vehicle v, uint32_t slot, uint32_t item) {
    __try {
        const uint32_t cur = paintSlot(v, slot);
        if (!item || cur == item) return true;
        if (cur) vh::invoke<void>(kRemoveModItem, v, static_cast<uint64_t>(cur));
        return fitMod(v, item);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

void applySiren(Vehicle v) {
    for (uint32_t part : kSirenParts) fitMod(v, part);
}

// ---- the parts ---------------------------------------------------------------------------------
// The title's own queries and setters (bit = door, wheel or window index). Guarded: one that fails turns them off.
bool g_partsBroken = false, g_burnoutBroken = false;

bool askParts(Vehicle v, uint8_t (&b)[vehstate::kParts]) {
    __try {
        for (int k = 0; k < vehstate::kBody; ++k) b[k] = 0;
        for (int i = 0; i < 6; ++i) {
            uint8_t bit = static_cast<uint8_t>(1 << i);
            if (vh::invoke<BOOL>(0xC3856EF8851E6EEBull, v, i)) b[vehstate::kDoorsOpen] |= bit;    // IS_VEHICLE_DOOR_FULLY_OPEN
            if (vh::invoke<BOOL>(0xFD52CBFD168644A9ull, v, i)) b[vehstate::kDoorsBroken] |= bit;  // IS_VEHICLE_DOOR_BROKEN
            if (vh::invoke<BOOL>(0x0522993D57192214ull, v, i, FALSE)) b[vehstate::kTyres] |= bit;  // IS_VEHICLE_TYRE_BURST
            if (!vh::invoke<BOOL>(0xC1FA4ED3F186EF59ull, v, i)) b[vehstate::kWindows] |= bit;      // IS_VEHICLE_WINDOW_INTACT
        }
        b[vehstate::kBody] = vehstate::health(vh::invoke<float>(0x81CC3E91BDEEC47Aull, v));    // GET_VEHICLE_BODY_HEALTH
        b[vehstate::kEngine] = vehstate::health(vh::invoke<float>(0xBC4DDF7E6F240053ull, v));  // GET_VEHICLE_ENGINE_HEALTH
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool readParts(Vehicle v, uint8_t (&b)[vehstate::kParts]) {
    if (!g_cfg.vehParts || g_partsBroken) return false;
    if (askParts(v, b)) return true;
    g_partsBroken = true;
    logf("veh state: parts off: a vehicle query failed (guarded)");
    return false;
}

// What differs between `have` and `want` is put on `v`. Returns the calls made, -1 when one failed. `made`: the copy was
// just made, so a door it lacks was lost before, elsewhere.
// smash: a window broken now breaks (SMASH_VEHICLE_WINDOW, its glass falls) and is added to `smashed`; else it is
// removed (REMOVE_VEHICLE_WINDOW), as on a copy just made.
int putParts(Vehicle v, const uint8_t (&have0)[vehstate::kParts], const uint8_t (&want)[vehstate::kParts], bool made,
             bool smash, uint8_t& smashed) {
    __try {
        uint8_t have[vehstate::kParts];
        std::memcpy(have, have0, sizeof have);
        int calls = 0;
        if (vehstate::needsRepair(have, want)) {
            vh::invoke<void>(0x562E51A9867EED7Dull, v);  // SET_VEHICLE_FIXED
            ++calls;
            std::memcpy(have, vehstate::State{}.parts, sizeof have);
        }
        if (std::abs(want[vehstate::kBody] - have[vehstate::kBody]) >= 8) {
            vh::invoke<void>(0x0D73985FAA33551Bull, v, want[vehstate::kBody] / 250.f);  // SET_VEHICLE_BODY_HEALTH
            ++calls;
        }
        if (std::abs(want[vehstate::kEngine] - have[vehstate::kEngine]) >= 8) {
            vh::invoke<void>(0x74B9AB107423A466ull, v, want[vehstate::kEngine] / 250.f);  // SET_VEHICLE_ENGINE_HEALTH
            ++calls;
        }
        for (int i = 0; i < 6; ++i) {
            uint8_t bit = static_cast<uint8_t>(1 << i);
            bool broken = (want[vehstate::kDoorsBroken] & bit) != 0;
            if (broken && !(have[vehstate::kDoorsBroken] & bit)) {
                // Its last argument FALSE: the door falls off onto the ground. TRUE deleted it, and the door was seen
                // vanishing from the copy instead of falling (synctest 19-12, detach lane). A copy just made lacks it
                // from the start (TRUE): a fallen door stays on the ground, and one fell each time such a car's copy was
                // made again, as it came near (synctest 21-12, a heap of doors by the detach lane).
                vh::invoke<void>(0x5E39287F699930DFull, v, i, made ? TRUE : FALSE);  // SET_VEHICLE_DOOR_BROKEN
                ++calls;
            } else if (!broken && ((want[vehstate::kDoorsOpen] ^ have[vehstate::kDoorsOpen]) & bit)) {
                if (want[vehstate::kDoorsOpen] & bit) vh::invoke<void>(0x5B98DBEDAAF31C6Dull, v, i, FALSE, FALSE);  // SET_VEHICLE_DOOR_OPEN
                else vh::invoke<void>(0xE02F15F695C3DB46ull, v, i, FALSE);  // SET_VEHICLE_DOOR_SHUT
                ++calls;
            }
            if ((want[vehstate::kTyres] & bit) && !(have[vehstate::kTyres] & bit)) {
                vh::invoke<void>(0x7EBEF0D1E7E88C8Dull, v, i, FALSE, 1000.f);  // SET_VEHICLE_TYRE_BURST
                ++calls;
            }
            if ((want[vehstate::kWindows] & bit) && !(have[vehstate::kWindows] & bit)) {
                if (smash) {
                    // SMASH_VEHICLE_WINDOW (natives batch 1: OpenRage "model-verified"; its handler, rva 0x04A95660,
                    // reads the vehicle and the window index as REMOVE_VEHICLE_WINDOW's does and calls the game's
                    // damage on that window's part).
                    vh::invoke<void>(0x6E20D1C36CF323AEull, v, i);
                    smashed |= bit;
                } else {
                    vh::invoke<void>(0xEA0D220E8BA0EA5Dull, v, i);  // REMOVE_VEHICLE_WINDOW
                }
                ++calls;
            }
        }
        return calls;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return -1;
    }
}

// The windows of `mask` still intact on `v` (IS_VEHICLE_WINDOW_INTACT). False: a query failed.
bool windowsIntact(Vehicle v, uint8_t mask, uint8_t& intact) {
    __try {
        intact = 0;
        for (int i = 0; i < 6; ++i)
            if ((mask & (1 << i)) && vh::invoke<BOOL>(0xC1FA4ED3F186EF59ull, v, i)) intact |= static_cast<uint8_t>(1 << i);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool removeWindows(Vehicle v, uint8_t mask) {
    __try {
        for (int i = 0; i < 6; ++i)
            if (mask & (1 << i)) vh::invoke<void>(0xEA0D220E8BA0EA5Dull, v, i);  // REMOVE_VEHICLE_WINDOW
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// Others' hits on our vehicle `v`: each window still intact is smashed, each tyre not burst is burst. The calls made
// (0: all were broken already), -1 when one failed.
int breakOurs(Vehicle v, uint8_t windows, uint8_t tyres) {
    __try {
        int calls = 0;
        for (int i = 0; i < 6; ++i) {
            if ((windows & (1 << i)) && vh::invoke<BOOL>(0xC1FA4ED3F186EF59ull, v, i)) {  // IS_VEHICLE_WINDOW_INTACT
                vh::invoke<void>(0x6E20D1C36CF323AEull, v, i);  // SMASH_VEHICLE_WINDOW
                ++calls;
            }
            if ((tyres & (1 << i)) && !vh::invoke<BOOL>(0x0522993D57192214ull, v, i, FALSE)) {  // IS_VEHICLE_TYRE_BURST
                vh::invoke<void>(0x7EBEF0D1E7E88C8Dull, v, i, FALSE, 1000.f);  // SET_VEHICLE_TYRE_BURST
                ++calls;
            }
        }
        return calls;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return -1;
    }
}

bool askBurnout(Vehicle v, bool& on) {
    __try {
        on = vh::invoke<BOOL>(0x03F9F3B7C0AFD657ull, v) != 0;  // IS_VEHICLE_IN_BURNOUT
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool putBurnout(Vehicle v, bool on) {
    __try {
        // SET_VEHICLE_BURNOUT, as rage.tools names it: its handler sets bit 1 of the vehicle's word at +0xFC, next to
        // the bit 2 IS_VEHICLE_IN_BURNOUT reads. 0x59D3075D3CDA5945, called here before, sets a flag of the entity's
        // own instead (rage.tools: _SET_VEHICLE_CAN_BE_COMMANDEERED) and never made a burnout.
        vh::invoke<void>(0x7DC679BC88D6D0F1ull, v, on ? TRUE : FALSE);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

void burnoutFailed() {
    g_burnoutBroken = true;
    logf("veh state: burnout off: IS_VEHICLE_IN_BURNOUT or SET_VEHICLE_BURNOUT failed (guarded)");
}

std::string partsText(const vehstate::State& s) {
    char b[200];
    const char* lights = !(s.flags & vehstate::kLightsKnown) ? "not read"
                         : (s.flags & vehstate::kHighBeams)  ? "high beams"
                         : (s.flags & vehstate::kLights)     ? "on"
                                                             : "off";
    std::snprintf(b, sizeof b, "doors open 0x%02X broken 0x%02X, tyres 0x%02X, windows gone 0x%02X, body %u engine %u, lights %s%s",
                  s.parts[0], s.parts[1], s.parts[2], s.parts[3], s.parts[4], s.parts[5], lights,
                  (s.flags & vehstate::kBurnout) ? ", burnout" : "");
    return b;
}

// ---- the node ------------------------------------------------------------------------------------
// A vehicle entity under this id is announced: what we knew of the id was another's (its nodes follow).
void forget(uint16_t net) {
    g_known.erase(net);
    g_copies.erase(net);
}

// Blown up in its driver's game (IS_ENTITY_DEAD on a vehicle: wrecked, burnt out).
bool isWreck(Vehicle v, bool& dead) {
    __try {
        dead = ENTITY::IS_ENTITY_DEAD(v) != FALSE;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// A copy blown up as its driver's was: loud, or quiet for a copy just made of a wreck (it blew up before we came).
bool blowUp(Vehicle v, bool quiet) {
    __try {
        ENTITY::SET_ENTITY_INVINCIBLE(v, FALSE);
        vh::invoke<void>(0x13A896288A231261ull, v, quiet ? FALSE : TRUE, quiet ? TRUE : FALSE, Entity{});  // EXPLODE_VEHICLE
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool g_wreckBroken = false;
bool g_polishBroken = false;
uint64_t g_polishLogAt = 0;
uint32_t g_polishApplied = 0, g_polishErrors = 0;

// The horn, the convertible roof and the dirt (D6, D15, D17). ViceHook's list has these natives unnamed; their names
// are rage.tools' (https://rage.tools, the same Xbox Series 1.0.2.1 build), and each was read in the exe before use:
// - _IS_PED_PRESSING_HORN (ped): the ped's player pressed control 0xC5 in the last 250 ms (game+0x4BE7370).
// - _PLAY_VEHICLE_HORN_FOR_DURATION (vehicle, ms): stops the horn, then sounds it for ms, or until stopped for -1
//   (game+0x4AA58D0: -1 is 1e8 s). _STOP_VEHICLE_HORN (vehicle) is the stop it starts with (game+0x158B360).
// - GET_CONVERTIBLE_ROOF_STATE (vehicle): 0 up; 2 down (what it answers for a roof with no animation running: flag 4
//   of +0x1C0, game+0x4EBF770). 1 and 3, while it moves, are GTA V's lowering and raising: not checked, so a moving
//   roof's state is logged. LOWER_CONVERTIBLE_ROOF and RAISE_CONVERTIBLE_ROOF (vehicle, at once).
// - GET_VEHICLE_DIRT_LEVEL (vehicle) -> 0..1 (+0xA4 of its drawable); SET_VEHICLE_DIRT_LEVEL (vehicle, 0..1) ignores
//   anything outside that (game+0x5E8B700).
constexpr uint64_t kPressingHorn = 0x379EC409C764E2E7ull, kHornFor = 0x73018455AC002583ull, kStopHorn = 0xF11E7CCD193A47CCull;
constexpr uint64_t kRoofState = 0xB0FD0B996326BA85ull, kLowerRoof = 0x2B04D92D74EB602Dull, kRaiseRoof = 0x7B979FB614C5499Eull;
constexpr uint64_t kGetDirt = 0x08DEC77710F86AAAull, kSetDirt = 0x116EA2F58A73CB9Full;
// A burning vehicle (D14). IS_ENTITY_ON_FIRE, START_ENTITY_FIRE and STOP_ENTITY_FIRE are named in ViceHook's list.
// START_ENTITY_FIRE is RDR2's (entity, intensity, bone index, fire flags): its handler fills the game's fire request
// with the entity, the bone at +0x18 (the game's own caller puts -1 there: none), the intensity at +0x24 and the flags
// at +0x34 (game+0x3C231A0). STOP_ENTITY_FIRE (entity, bool, bool) passes both on to the fire's stop (game+0x3C226A0);
// false, false is the plainest.
constexpr uint64_t kOnFireNow = 0x31DA83C1E4283C8Eull, kStartFire = 0x5BB297DD3B238BE7ull, kStopFire = 0x3BF3E1677C6F8AE2ull;
constexpr float kFireIntensity = 1.0f;
bool roofDown(int state) { return state == 1 || state == 2; }
// GET_VEHICLE_DIRT_LEVEL reads the vehicle's drawable without checking it is there: guarded on its own, so a vehicle
// with none costs its dirt and not the rest.
bool readDirt(Vehicle v, float& dirt) {
    __try {
        dirt = vh::invoke<float>(kGetDirt, v);
        return dirt >= 0.f && dirt <= 1.f;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
int g_roofSeen = -1;  // the last roof state read on our vehicle, logged when it changes
uint64_t g_hornSaidAt = 0;
// enter_lock_door (passenger.h) locks a car's driver's door here for a moment while we get in by G; the car's lock
// status reads 11 meanwhile. That lock is ours alone: a car we own is not sent as locked for it (the lock status it
// had before is), or every copy of it was locked with SET_VEHICLE_DOORS_LOCKED 2 and stayed so.
Vehicle g_doorLockHere;
int g_doorLockWas = 1;

// S6/S7/S8 guarded native helpers (hashes verified against ViceHook sdk/inc/natives.h).
bool readPolish(Vehicle v, Ped me, vehstate::State& st) {
    if (g_polishBroken) return false;
    __try {
        if (pedInSeat(v, -1) == me && vh::invoke<BOOL>(kPressingHorn, me)) {
            st.flags2 |= vehstate::kHorn;
            if (nowMs() - g_hornSaidAt >= 5000) logf("veh polish: ours: horn pressed");
            g_hornSaidAt = nowMs();
        }
        float dirt = 0.f;
        if (readDirt(v, dirt)) st.dirt = static_cast<uint8_t>(dirt * vehstate::kDirtSteps + 0.5f);
        int roof = vh::invoke<int>(kRoofState, v);
        if (roof != g_roofSeen) {
            if (g_roofSeen >= 0 || roof) logf("veh polish: ours: convertible roof state %d (was %d)", roof, g_roofSeen);
            g_roofSeen = roof;
        }
        st.flags3 = roofDown(roof) ? vehstate::kRoofDown : 0;
        if (vh::invoke<BOOL>(kOnFireNow, v)) st.flags3 |= vehstate::kOnFire;
        st.flags2 |= vehstate::kBodyKnown;
        if (vh::invoke<BOOL>(0x2BD8340A7E0612F6ull, v)) st.flags |= vehstate::kSiren;        // IS_VEHICLE_SIREN_ON
        if (vh::invoke<BOOL>(0xC32047AEEAF9E21Bull, v)) st.flags2 |= vehstate::kSirenAudio;  // IS_VEHICLE_SIREN_AUDIO_ON
        if (vh::invoke<float>(0xBC4DDF7E6F240053ull, v) > 0.05f && PED::IS_PED_IN_VEHICLE(me, v, FALSE, FALSE, FALSE))
            st.flags2 |= vehstate::kEngineOn;
        int lockSt = v == g_doorLockHere ? g_doorLockWas : vh::invoke<int>(0xB0DB962C379802EBull, v);  // GET_VEHICLE_DOOR_LOCK_STATUS
        if (lockSt >= 2) st.flags2 |= vehstate::kDoorsLocked;
        if (PED::IS_PED_IN_VEHICLE(me, v, FALSE, FALSE, FALSE)) {
            int idx = vh::invoke<int>(0x3F95236C1750883Bull);  // GET_PLAYER_RADIO_STATION_INDEX
            if (idx >= 0 && idx < 255) {
                st.radioStation = static_cast<uint32_t>(idx + 1);
                st.flags2 |= vehstate::kRadioKnown;
            }
        }
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        g_polishBroken = true;
        ++g_polishErrors;
        logf("veh polish: off: readPolish failed (guarded)");
        return false;
    }
}

// The copy's siren. Until now it only got the police parts and SET_SIREN_WITH_NO_DRIVER, which lets a
// siren sound with no driver but turns none on: the others never saw or heard it. Read from the exe (VI's names for
// these are not known, so each is said by what it does):
// - IS_VEHICLE_SIREN_ON is the siren mode in bits 3-5 of the vehicle's byte +0x60 being non-zero (game+0x4AA6E70).
// - _0x23E82748BCEE97B8 (vehicle, mode 0..5, transition 0..2, time) is the one native that sets that mode
//   (game+0x4AA26A0 -> game+0x19B8100, which writes those bits): 0 off, 1 the default siren (the one the game falls back
//   to when a vehicle has not the asked one). Transition 0 and time 0: at once.
// - SET_VEHICLE_HAS_MUTED_SIRENS sets the vehicle's flag 0x23 (game+0x213B6B0), which is what IS_VEHICLE_SIREN_AUDIO_ON
//   reads as no sound (game+0x9ACD90): lights alone.
// Set when the copy's own siren differs from its driver's, at most every 1.5 s (so the game or the copy's driver
// turning it back is mended). Guarded with the rest of applyPolish.
constexpr uint64_t kSetSirenMode = 0x23E82748BCEE97B8ull;
void applySirenState(Copy& c, uint16_t net, const vehstate::State& st, uint64_t now) {
    bool lights = (st.flags & vehstate::kSiren) != 0;
    bool sound = lights && (st.flags2 & vehstate::kSirenAudio) != 0;
    bool on = vh::invoke<BOOL>(0x2BD8340A7E0612F6ull, c.v) != 0;                    // IS_VEHICLE_SIREN_ON
    bool heard = on && vh::invoke<BOOL>(0xC32047AEEAF9E21Bull, c.v) != 0;           // IS_VEHICLE_SIREN_AUDIO_ON
    if ((on == lights && heard == sound) || now - c.sirenAt < 1500) return;
    c.sirenAt = now;
    vh::invoke<void>(0xA8F21F3C1960BF50ull, c.v, lights && !sound ? TRUE : FALSE);  // SET_VEHICLE_HAS_MUTED_SIRENS
    if (on != lights) vh::invoke<void>(kSetSirenMode, c.v, lights ? 1 : 0, 0, 0);
    ++g_polishApplied;
    static int lines = 0;
    if (lines < 40) {
        ++lines;
        logf("veh polish: copy of vehicle %u: siren %s (it had it %s)%s", net, !lights ? "off" : sound ? "on with sound" : "on, lights alone",
             !on ? "off" : heard ? "on with sound" : "on, lights alone", lines == 40 ? " (last siren line)" : "");
    }
}

bool stopHorn(Vehicle v) {
    __try {
        vh::invoke<void>(kStopHorn, v);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// The copy's roof and dirt, as its driver's (sent only by a client that reads them: kBodyKnown).
void applyBody(Copy& c, uint16_t net, const vehstate::State& st, uint64_t now) {
    if (!(st.flags2 & vehstate::kBodyKnown)) return;
    float want = static_cast<float>(st.dirt) / vehstate::kDirtSteps;
    float have = 0.f;
    if (readDirt(c.v, have) && !(have >= want - 0.5f / vehstate::kDirtSteps && have <= want + 0.5f / vehstate::kDirtSteps)) {
        vh::invoke<void>(kSetDirt, c.v, want);
        ++g_polishApplied;
    }
    // On fire as its driver's: lit here when it is not burning, put out when its driver's is out and the fire is ours.
    bool burn = (st.flags3 & vehstate::kOnFire) != 0;
    bool burning = vh::invoke<BOOL>(kOnFireNow, c.v) != FALSE;
    if (burn && !burning && now - c.fireAt >= 3000) {
        c.fireAt = now;
        c.fireLit = true;
        vh::invoke<void>(kStartFire, c.v, kFireIntensity, -1, 0);
        ++g_polishApplied;
        logf("veh polish: copy of vehicle %u: on fire as its driver's", net);
    } else if (!burn && burning && c.fireLit) {
        c.fireLit = false;
        vh::invoke<void>(kStopFire, c.v, FALSE, FALSE);
        ++g_polishApplied;
        logf("veh polish: copy of vehicle %u: fire out as its driver's", net);
    }
    if (!burn && !burning) c.fireLit = false;
    bool down = (st.flags3 & vehstate::kRoofDown) != 0;
    int roof = vh::invoke<int>(kRoofState, c.v);
    if (down == roofDown(roof) || now - c.roofAt < 2000) return;
    c.roofAt = now;
    BOOL atOnce = now - c.since < 5000 ? TRUE : FALSE;  // a copy just made has it as its driver's at once
    vh::invoke<void>(down ? kLowerRoof : kRaiseRoof, c.v, atOnce);
    ++g_polishApplied;
    static int lines = 0;
    if (lines < 20) {
        ++lines;
        logf("veh polish: copy of vehicle %u: roof %s%s (its state was %d)", net, down ? "lowered" : "raised", atOnce ? " at once" : "", roof);
    }
}

constexpr uint64_t kSetIndicator = 0x1561A233A564614Aull;  // SET_VEHICLE_INDICATOR_LIGHTS (vehicle, left side, on)
void applyPolish(Copy& c, uint16_t net, const vehstate::State& st, uint64_t now) {
    if (g_polishBroken || now - c.since < 1500) return;
    __try {
        // The horn sounds on the copy while its driver presses it. SET_HORN_ENABLED, used before, only allows a horn
        // and sounds none (and turning it off left the copy with no horn at all).
        bool wantHorn = (st.flags2 & vehstate::kHorn) != 0;
        if (wantHorn != c.horn) {
            if (wantHorn) vh::invoke<void>(kHornFor, c.v, -1);
            else vh::invoke<void>(kStopHorn, c.v);
            c.horn = wantHorn;
            ++g_polishApplied;
        }
        applyBody(c, net, st, now);
        // SET_VEHICLE_INDICATOR_LIGHTS (vehicle, side, on) sets one side at a time: side TRUE the left, FALSE the right
        // (its handler, game+0x4A938A0 -> game+0x4A9D340, picks one of two light ids by the first bool and sets it to
        // the second; GTA V's order). It was called with (left, right), which lit the left one for the hazards and
        // never put it out. Both sides are set, and set again every 3 s while one is on (the game may cancel them).
        uint8_t wantInd = st.flags & (vehstate::kIndicatorLeft | vehstate::kIndicatorRight);
        if (wantInd != c.indicators || (wantInd && now - c.indicatorsAt >= 3000)) {
            vh::invoke<void>(kSetIndicator, c.v, TRUE, (wantInd & vehstate::kIndicatorLeft) ? TRUE : FALSE);
            vh::invoke<void>(kSetIndicator, c.v, FALSE, (wantInd & vehstate::kIndicatorRight) ? TRUE : FALSE);
            if (wantInd != c.indicators) {
                static int lines = 0;
                if (lines < 40) {
                    ++lines;
                    logf("veh polish: copy of vehicle %u: indicators %s", net,
                         wantInd == (vehstate::kIndicatorLeft | vehstate::kIndicatorRight) ? "both (hazards)"
                         : wantInd == vehstate::kIndicatorLeft ? "left" : wantInd ? "right" : "off");
                }
                ++g_polishApplied;
            }
            c.indicators = wantInd;
            c.indicatorsAt = now;
        }
        bool wantEngine = (st.flags2 & vehstate::kEngineOn) != 0;
        if (wantEngine != c.engineOn) {
            vh::invoke<void>(0x3465D18749B305EBull, c.v, wantEngine ? TRUE : FALSE, TRUE, FALSE);  // SET_VEHICLE_ENGINE_ON
            c.engineOn = wantEngine;
            ++g_polishApplied;
        }
        bool wantAud = (st.flags2 & vehstate::kSirenAudio) != 0;
        if (wantAud != c.sirenAudio) {
            vh::invoke<void>(0x4691430DE010F97Cull, c.v, wantAud ? TRUE : FALSE);  // SET_SIREN_WITH_NO_DRIVER
            c.sirenAudio = wantAud;
            ++g_polishApplied;
        }
        applySirenState(c, net, st, now);
        bool wantLock = (st.flags2 & vehstate::kDoorsLocked) != 0;
        if (wantLock != c.locked) {
            vh::invoke<void>(0xF8A2AA2669087595ull, c.v, wantLock ? 2 : 1);  // SET_VEHICLE_DOORS_LOCKED
            c.locked = wantLock;
            ++g_polishApplied;
        }
        if ((st.flags2 & vehstate::kRadioKnown) && st.radioStation != c.radio) {
            c.radio = st.radioStation;
            ++g_polishApplied;
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        g_polishBroken = true;
        ++g_polishErrors;
        logf("veh polish: off: applyPolish failed (guarded)");
    }
}

// We joined again: other entities.
void reset() {
    g_known.clear();
    g_copies.clear();
    g_hitsIn.clear();
    g_playerCar.clear();
    g_playerLeft.clear();
}

void onNode(uint16_t net, uint16_t version, const std::vector<uint8_t>& d) {
    vehstate::State st;
    if (!vehstate::read(d, st)) return;
    Known& k = g_known[net];
    if (st.preset && (!k.any || st.preset != k.st.preset)) logf("veh look: vehicle %u preset 0x%08X (its driver's)", net, st.preset);
    k.st = st;
    k.version = version;
    k.any = true;
}

void send(uint16_t net, Known& k, const vehstate::State& st) {
    k.st = st;
    k.any = true;
    k.sentAt = nowMs();
    Item it;
    it.kind = ITEM_NODE;
    it.net = net;
    it.node = vehstate::NODE_VEHSTATE;
    // Versions of their own, per vehicle: newer than what its last driver sent, whatever our other counter says.
    it.version = ++k.version;
    it.data = vehstate::data(st);
    g_relSend.push(it);
}

// ---- C12: windows and tyres broken on someone else's vehicle --------------------------------------------------
// A shot breaks a window or a tyre on the copy in our game only: its owner's game never knew, so the owner and everyone
// else kept seeing it whole. Now, with a server that answered HELLO_VEH_HITS, what broke on a copy right after we shot
// goes to its owner (KIND_VEH_HIT, through the server), whose game breaks it on the car itself (SMASH_VEHICLE_WINDOW,
// SET_VEHICLE_TYRE_BURST) and tells everyone in its VEHSTATE, as a window it broke itself.

// A KIND_VEH_HIT for one of our vehicles (from the network, broken at the next step). At most 64 waiting.
void onHit(uint16_t net, uint8_t windows, uint8_t tyres) {
    if (g_hitsIn.size() < 64) g_hitsIn.push_back({net, windows, tyres});
}

void takeHits(uint64_t now) {
    if (g_hitsIn.empty()) return;
    std::vector<HitIn> in;
    in.swap(g_hitsIn);
    for (const HitIn& h : in) {
        const MyVehicle* mine = nullptr;
        for (auto& [l, mv] : g_myVehicles)
            if (mv.net == h.net && ENTITY::DOES_ENTITY_EXIST(mv.veh)) mine = &mv;
        if (!mine) {
            logf("veh hits: vehicle %u: windows 0x%02X tyres 0x%02X broken by another player, but it is not one of ours here",
                 h.net, h.windows, h.tyres);
            continue;
        }
        int calls = breakOurs(mine->veh, h.windows & vehstate::kHitMask, h.tyres & vehstate::kHitMask);
        if (calls < 0) {
            logf("veh hits: vehicle %u: breaking them failed (guarded)", h.net);
            continue;
        }
        g_known[h.net].hitAt = now;
        logf("veh hits: ours (vehicle %u): windows 0x%02X tyres 0x%02X broken by another player (%d calls)", h.net, h.windows,
             h.tyres, calls);
    }
}

// Within 3 s of our last shot, every 300 ms, each copy within 150 m (the server's VEH_HIT_REACH) is read: what broke
// on it that we did not put there and its owner does not say goes to its owner, once.
void reportHits(Ped me, uint16_t net, Copy& c, const vehstate::State& want, uint64_t now) {
    if (!g_srvVehHits || !c.haveRead || !g_lastShotSent || now - g_lastShotSent > 3000 || now - c.hitScanAt < 300) return;
    if (now - c.since < 1500 || now < c.partsAfter) return;
    c.hitScanAt = now;
    Vector3 at = ENTITY::GET_ENTITY_COORDS(me, FALSE), p = ENTITY::GET_ENTITY_COORDS(c.v, FALSE);
    float dx = p.x - at.x, dy = p.y - at.y, dz = p.z - at.z;
    if (dx * dx + dy * dy + dz * dz > 150.f * 150.f) return;
    uint8_t real[vehstate::kParts];
    if (!readParts(c.v, real)) return;
    const uint8_t w = vehstate::brokenHere(real[vehstate::kWindows], c.have.parts[vehstate::kWindows],
                                           want.parts[vehstate::kWindows], c.toldWindows);
    const uint8_t t = vehstate::brokenHere(real[vehstate::kTyres], c.have.parts[vehstate::kTyres], want.parts[vehstate::kTyres],
                                           c.toldTyres);
    if (!w && !t) return;
    c.toldWindows |= w;
    c.toldTyres |= t;
    sendBlob(KIND_VEH_HIT, {static_cast<uint8_t>(net & 0xFF), static_cast<uint8_t>(net >> 8), w, t});
    logf("veh hits: vehicle %u: we broke windows 0x%02X tyres 0x%02X on our copy: its owner is told", net, w, t);
}

// The vehicles whose pose we report: the one we are in, and those of ours within 30 m (the one just left). Sent
// when it changes, and every 15 s while it is not intact.
void ours(Ped me, uint64_t now) {
    takeHits(now);
    Vector3 at = ENTITY::GET_ENTITY_COORDS(me, FALSE);
    for (auto& [local, mv] : g_myVehicles) {
        if (!mv.net || !ENTITY::DOES_ENTITY_EXIST(mv.veh)) continue;
        Vector3 c = ENTITY::GET_ENTITY_COORDS(mv.veh, FALSE);
        float dx = c.x - at.x, dy = c.y - at.y, dz = c.z - at.z;
        auto hk = g_known.find(mv.net);
        bool hit = hk != g_known.end() && hk->second.hitAt && now - hk->second.hitAt < 3000;  // sent wherever we are
        if (dx * dx + dy * dy + dz * dz > 30.f * 30.f && !hit && !PED::IS_PED_IN_VEHICLE(me, mv.veh, FALSE, FALSE, FALSE)) continue;
        Known& k = g_known[mv.net];
        vehstate::State st = k.st;  // what a part that is off or unreadable keeps
        uint32_t preset = 0;
        // A car handed to us keeps the preset it came with: our copy of it may not have taken it.
        if (readPreset(mv.veh, preset) && preset && !(mv.handed && st.preset)) st.preset = preset;
        uint8_t parts[vehstate::kParts];
        if (readParts(mv.veh, parts)) std::memcpy(st.parts, parts, sizeof st.parts);
        bool burning = false;
        if (g_cfg.vehBurnout && !g_burnoutBroken) {
            if (!askBurnout(mv.veh, burning)) burnoutFailed();
        }
        st.flags = burning ? vehstate::kBurnout : 0;
        bool lit = false, high = false;
        if (readLights(mv.veh, lit, high))
            st.flags |= vehstate::kLightsKnown | (lit ? vehstate::kLights : 0) | (high ? vehstate::kHighBeams : 0);
        if (g_paint == 1) {
            uint32_t pri = 0, sec = 0;
            if (readPaint(mv.veh, pri, sec)) {
                st.paintPri = pri;
                st.paintSec = sec;
            }
        }
        st.flags2 = 0;
        st.radioStation = 0;
        bool dead = false;
        if (g_cfg.vehWreck && !g_wreckBroken && isWreck(mv.veh, dead) && dead) st.flags2 |= vehstate::kWrecked;
        readPolish(mv.veh, me, st);
        if (!(k.read == mv.veh)) {
            k.read = mv.veh;
            logf("veh state: ours (vehicle %u) first reading: %s, preset 0x%08X", mv.net, partsText(st).c_str(), st.preset);
        }
        bool changed = vehstate::differs(st, k.st);  // k.st starts intact, with no preset
        bool again = !vehstate::intact(k.st) && k.sentAt && now - k.sentAt >= 15000;
        if (!changed && !again) continue;
        if (st.preset != k.st.preset) logf("veh look: ours (vehicle %u) preset 0x%08X sent", mv.net, st.preset);
        if (changed && now - k.saidAt >= 1000) {
            k.saidAt = now;
            logf("veh state: ours (vehicle %u) sent: %s", mv.net, partsText(st).c_str());
        }
        send(mv.net, k, changed ? st : k.st);
    }
}

// The preset on a copy: from 1.5 s after it was made, at most 3 tries 2 s apart.
void dress(uint16_t net, Copy& c, uint32_t want, uint64_t now) {
    if (!want || now - c.since < 1500) return;
    if (c.preset != want) {
        c.preset = want;
        c.tries = 0;
        c.said = false;
    }
    if (c.said || (c.tries && now - c.triedAt < 2000)) return;
    uint32_t have = 0;
    if (!readPreset(c.v, have)) return;
    if (have == want) {
        if (c.tries) logf("veh look: vehicle %u: preset 0x%08X applied (try %d)", net, want, c.tries);
        c.said = true;
        return;
    }
    if (c.tries >= 3) {
        c.said = true;
        logf("veh look: vehicle %u: preset 0x%08X refused after 3 tries (it has 0x%08X; another model made here?)", net, want, have);
        return;
    }
    ++c.tries;
    c.triedAt = now;
    // A preset may put parts back: they are read and put on again after it.
    c.haveRead = false;
    c.partsAfter = now + 500;
    // And its own paint: the driver's gets its tries again after it.
    c.paintTries = 0;
    c.paintAt = now;
    c.paintSaid = false;
    logf("veh look: vehicle %u has preset 0x%08X: applying 0x%08X (try %d)", net, have, want, c.tries);
    if (!applyPreset(c.v, want)) {
        g_look = 0;
        logf("veh look: off: _APPLY_VEHICLE_PRESET_BY_HASH failed (guarded)");
    } else {
        platesync::afterPreset(net, now);
        deformationsync::invalidate(net, now);
    }
}

// The paint items on a copy: what differs from the copy's own reading, at most 3 tries 2 s apart for the same items (a
// model that refuses one is then left alone, instead of being fitted again four times a second for good).
void paintUp(uint16_t net, Copy& c, uint32_t pri, uint32_t sec, uint64_t now) {
    if (g_paint != 1 || (!pri && !sec) || now - c.since < 1500) return;
    if (c.paintPri != pri || c.paintSec != sec) {
        c.paintPri = pri;
        c.paintSec = sec;
        c.paintTries = 0;
        c.paintAt = 0;
        c.paintSaid = false;
    }
    if (c.paintAt && now - c.paintAt < 2000) return;
    uint32_t havePri = 0, haveSec = 0;
    readPaint(c.v, havePri, haveSec);
    if (!vehstate::paintDiffers(havePri, haveSec, pri, sec)) {
        if (c.paintTries && !c.paintSaid) {
            c.paintSaid = true;
            logf("veh paint: vehicle %u: items 0x%08X 0x%08X applied (try %d)", net, pri, sec, c.paintTries);
        }
        if (c.paintTries && now - c.paintAt >= 10000) {  // it held: a later loss gets its tries
            c.paintTries = 0;
            c.paintSaid = false;
        }
        return;
    }
    if (c.paintTries >= 3) {
        if (!c.paintSaid)
            logf("veh paint: vehicle %u: items 0x%08X 0x%08X refused after 3 tries (it has 0x%08X 0x%08X)", net, pri, sec, havePri, haveSec);
        c.paintSaid = true;
        return;
    }
    if (!hasModComp(c.v)) return;
    ++c.paintTries;
    c.paintAt = now;
    if (!putPaint(c.v, kPaint1, pri) || !putPaint(c.v, kPaint2, sec)) {
        g_paint = 0;
        logf("veh paint: off: fitting a paint item failed (guarded)");
    }
}

// Who gets in or out, for each copy: its doors are the animation's until 3 s after.
void watchBoarding(Ped me, uint64_t now) {
    auto busy = [now](uint16_t net) {
        auto f = g_copies.find(net);
        if (f != g_copies.end()) f->second.busyUntil = now + 3000;
    };
    for (auto& [pid, pr] : g_remotes) {
        if (pr.kind != ENTITY_PLAYER) continue;
        uint16_t& last = g_playerCar[pid];
        if (last != pr.vehNet) {
            if (last) g_playerLeft[pid] = last;
            busy(last);
            busy(pr.vehNet);
            last = pr.vehNet;
        }
        if (pr.board.phase == anim::P_BOARDING) busy(pr.board.veh);
        if (pr.board.phase == anim::P_LEAVING) busy(g_playerLeft[pid]);
        if (pr.haveMotion && now - pr.motionAt < 3000 && (pr.motion.bits & anim::MB_ENTERING)) busy(pr.motion.enterNet);
    }
    Vehicle ourTry;
    int seat = -3;
    if (!guardedEntering(me, ourTry, seat)) ourTry = Vehicle{};
    for (auto& [net, c] : g_copies) {
        if (!ENTITY::DOES_ENTITY_EXIST(c.v)) continue;
        bool weIn = PED::IS_PED_IN_VEHICLE(me, c.v, FALSE, FALSE, FALSE) != FALSE;
        bool moved = c.seatsRead && weIn != c.weIn;
        c.weIn = weIn;
        for (int s = -1; s < 3; ++s) {
            Entity sits = pedInSeat(c.v, s);
            if (c.seatsRead && !(sits == c.seats[s + 1])) moved = true;
            c.seats[s + 1] = sits;
        }
        c.seatsRead = true;
        if (moved || (ourTry.valid() && ourTry == c.v)) c.busyUntil = now + 3000;
    }
}

// The parts and the burnout on a copy: only what differs from what we last put on it.
void repairAndBreak(uint16_t net, Copy& c, const vehstate::State& want, uint64_t now) {
    if (now - c.since < 1500 || now < c.partsAfter) return;
    if (g_cfg.vehParts && !g_partsBroken) {
        if (!c.haveRead) {
            if (!readParts(c.v, c.have.parts)) return;
            c.haveRead = true;
        }
        // C12: what we told its owner of and it now says is broken was broken here already: nothing to put on.
        for (auto [k, told] : {std::pair<int, uint8_t*>{vehstate::kWindows, &c.toldWindows}, {vehstate::kTyres, &c.toldTyres}}) {
            c.have.parts[k] |= *told & want.parts[k];
            *told &= static_cast<uint8_t>(~want.parts[k]);
        }
        // A window we smashed that is still there (SMASH_VEHICLE_WINDOW did nothing on this vehicle): removed.
        if (c.smashCheck && now >= c.smashCheckAt) {
            uint8_t intact = 0;
            if (windowsIntact(c.v, c.smashCheck, intact) && intact) {
                removeWindows(c.v, intact);
                const uint64_t model = modelOf(c.v);
                g_noSmash.insert(model);
                logf("veh state: vehicle %u: windows 0x%02X did not smash: removed (model 0x%016llX: removed at once from now)",
                     net, intact, static_cast<unsigned long long>(model));
            }
            c.smashCheck = 0;
        }
        uint8_t to[vehstate::kParts];
        std::memcpy(to, want.parts, sizeof to);
        bool busy = now < c.busyUntil;
        if (busy) {  // a repair shuts the doors too: it waits as they do
            to[vehstate::kDoorsOpen] = c.have.parts[vehstate::kDoorsOpen];
            if (vehstate::needsRepair(c.have.parts, to)) std::memcpy(to, c.have.parts, sizeof to);
        }
        if (std::memcmp(to, c.have.parts, sizeof to) != 0) {
            const bool repaired = vehstate::needsRepair(c.have.parts, to);
            uint8_t smashed = 0;
            const bool smash = vehstate::smashLive(now - c.since) && !g_noSmash.count(modelOf(c.v));
            int calls = putParts(c.v, c.have.parts, to, !c.partsSettled, smash, smashed);
            if (calls < 0) {
                g_partsBroken = true;
                logf("veh state: parts off: a vehicle setter failed (guarded)");
                return;
            }
            if (smashed) {
                c.smashCheck |= smashed;
                c.smashCheckAt = now + 1000;
            }
            if (repaired) {
                deformationsync::invalidate(net, now);
                c.toldWindows = c.toldTyres = 0;  // whole again
            }
            std::memcpy(c.have.parts, to, sizeof to);
            if (calls && now - c.saidAt >= 1000) {
                c.saidAt = now;
                logf("veh state: vehicle %u applied (%d calls): %s%s%s", net, calls, partsText(want).c_str(),
                     busy ? " (doors left: someone gets in or out)" : "", c.partsSettled ? "" : " (made so)");
            }
        }
        c.partsSettled = true;
    }
    if (g_cfg.vehBurnout && !g_burnoutBroken) {
        // A car no one drives (the server keeps it) burns nothing out, whatever its last driver said.
        auto info = g_vehInfo.find(net);
        bool on = (want.flags & vehstate::kBurnout) && !(info != g_vehInfo.end() && info->second.owner == 0);
        if (on != c.burnout) {
            if (!putBurnout(c.v, on)) return burnoutFailed();
            c.burnout = on;
            logf("veh state: vehicle %u burnout %s", net, on ? "on" : "off");
        }
    }
}

// The headlights and high beams on a copy: what differs from the copy's own reading, at most once a second and 3
// times for the same (if something keeps putting them back, it wins).
void lightUp(uint16_t net, Copy& c, uint8_t flags, uint64_t now) {
    if (!(flags & vehstate::kLightsKnown) || now - c.since < 1500 || now - c.lightsAt < 1000) return;
    bool lit = false, high = false;
    if (!readLights(c.v, lit, high)) return;
    const uint8_t want = flags & (vehstate::kLights | vehstate::kHighBeams);
    const uint8_t have = (lit ? vehstate::kLights : 0) | (high ? vehstate::kHighBeams : 0);
    if (want != c.lightsWant) {
        c.lightsWant = want;
        c.lightsTries = 0;
        if (c.highHeld && !(want & vehstate::kHighBeams))
            logf("veh lights: vehicle %u high beams off again (put back on %d times meanwhile)", net, c.highAgain);
        c.highHeld = false;
    }
    if (want == have) {
        if (now - c.lightsAt >= 10000) c.lightsTries = 0;  // it held: a later change of ours gets its tries
        return;
    }
    if (c.lightsTries > 3) return;
    c.lightsAt = now;
    if (++c.lightsTries > 3) {
        logf("veh lights: vehicle %u keeps lights %d high %d against its driver's %d %d: left as it is", net, (int)lit, (int)high,
             (int)!!(want & vehstate::kLights), (int)!!(want & vehstate::kHighBeams));
        return;
    }
    if (!putLights(c.v, want & vehstate::kLights, want & vehstate::kHighBeams, (want ^ have) & vehstate::kLights,
                   (want ^ have) & vehstate::kHighBeams)) {
        g_lights = 0;
        logf("veh lights: off: SET_VEHICLE_LIGHTS or SET_VEHICLE_FULLBEAM failed (guarded)");
        return;
    }
    // Set and read back at once: they took, and what turns them off later is the game's own dipping.
    bool litNow = false, highNow = false;
    if ((want & vehstate::kHighBeams) && readLights(c.v, litNow, highNow) && highNow) {
        c.highHeld = true;
        c.highAgain = 0;
    }
    if (now - c.lightsSaidAt >= 1000) {
        c.lightsSaidAt = now;
        logf("veh lights: vehicle %u had lights %d high %d: putting %d %d (try %d)", net, (int)lit, (int)high,
             (int)!!(want & vehstate::kLights), (int)!!(want & vehstate::kHighBeams), c.lightsTries);
    }
}

// The game dips the high beams of a car the player does not drive 0.75 to 1.25 s after they come on (its light logic,
// game+0x4EC4230). A copy's were given up on after 3 tries: they are put back on in the frame they go off instead.
void keepHighBeams() {
    if (g_lights != 1) return;
    for (auto& [net, c] : g_copies) {
        if (!c.highHeld) continue;
        auto f = g_remotes.find(net);
        if (f == g_remotes.end() || !f->second.spawned || !(f->second.ped == c.v) || !ENTITY::DOES_ENTITY_EXIST(c.v)) {
            c.highHeld = false;
            continue;
        }
        bool lit = false, high = false;
        if (!readLights(c.v, lit, high) || high) continue;
        ++c.highAgain;
        if (!putLights(c.v, true, true, false, true) || !readLights(c.v, lit, high) || !high) c.highHeld = false;
    }
}

void copies(Ped me, uint64_t now) {
    for (auto& [net, rm] : g_remotes) {
        if (rm.kind != ENTITY_VEHICLE || !rm.spawned || net >= 0xFF00 || !ENTITY::DOES_ENTITY_EXIST(rm.ped)) continue;
        Copy& c = g_copies[net];
        if (!(c.v == rm.ped)) {
            c = Copy{};
            c.v = rm.ped;
            c.since = now;
        }
    }
    // A copy that became ours (handed over) stops burning out with us at its wheel.
    for (auto& [net, c] : g_copies) {
        if (!c.burnout) continue;
        auto f = g_remotes.find(net);
        if (f != g_remotes.end() && f->second.spawned && f->second.ped == c.v) continue;
        if (ENTITY::DOES_ENTITY_EXIST(c.v)) putBurnout(c.v, false);
        c.burnout = false;
        logf("veh state: vehicle %u burnout off (no longer a copy)", net);
    }
    // Nor does it keep the horn its last driver was pressing.
    for (auto& [net, c] : g_copies) {
        if (!c.horn) continue;
        auto f = g_remotes.find(net);
        if (f != g_remotes.end() && f->second.spawned && f->second.ped == c.v) continue;
        if (ENTITY::DOES_ENTITY_EXIST(c.v)) stopHorn(c.v);
        c.horn = false;
    }
    // Nor does it stay locked because its last driver's was. 12-17 test of 0.3.5-beta.3: a player jacked our car, got
    // out, and we could never get back in. His game sent it locked (its driver's door locked for a moment by G, see
    // g_doorLockHere), our copy was locked to match, and the server gave us the wheel back while it was: ours from then
    // on, nobody unlocked it and we sent it locked to everyone. A car that becomes ours is opened here.
    for (auto& [net, c] : g_copies) {
        if (!c.locked) continue;
        auto f = g_remotes.find(net);
        if (f != g_remotes.end() && f->second.spawned && f->second.ped == c.v) continue;
        c.locked = false;
        if (!ENTITY::DOES_ENTITY_EXIST(c.v)) continue;
        vh::invoke<void>(0xF8A2AA2669087595ull, c.v, 1);  // SET_VEHICLE_DOORS_LOCKED, 1: unlocked
        logf("veh polish: vehicle %u is no longer a copy: unlocked (it was locked as its last driver's)", net);
    }
    watchBoarding(me, now);
    for (auto& [net, c] : g_copies) {
        auto f = g_remotes.find(net);
        if (f == g_remotes.end() || !f->second.spawned || !(f->second.ped == c.v) || !ENTITY::DOES_ENTITY_EXIST(c.v)) continue;
        auto k = g_known.find(net);
        if (k == g_known.end() || !k->second.any) continue;
        if (g_look == 1) dress(net, c, k->second.st.preset, now);
        const vehstate::State& st = k->second.st;
        paintUp(net, c, st.paintPri, st.paintSec, now);
        if ((st.flags & vehstate::kSiren) && now - c.since >= 1500 && !c.sirenParts && hasModComp(c.v)) {
            applySiren(c.v);
            c.sirenParts = true;
        }
        bool wreck = (st.flags2 & vehstate::kWrecked) && g_cfg.vehWreck && !g_wreckBroken;
        if (wreck && !c.wrecked && now - c.since >= 1500) {
            c.wrecked = true;
            bool quiet = now - c.since < 3000;  // the copy was made of a wreck
            Vector3 at = ENTITY::GET_ENTITY_COORDS(c.v, FALSE);
            boom::theirs(at.x, at.y, at.z, now);  // its explosion here is not ours to tell
            if (!blowUp(c.v, quiet)) {
                g_wreckBroken = true;
                logf("veh state: wrecks off: EXPLODE_VEHICLE failed (guarded)");
            } else {
                logf("veh state: vehicle %u blew up in its driver's game: blown up here%s", net, quiet ? " (quietly: a wreck when made)" : "");
            }
        }
        if (!wreck) c.wrecked = false;
        if (c.wrecked) continue;  // a wreck is left as it is
        repairAndBreak(net, c, k->second.st, now);
        reportHits(me, net, c, k->second.st, now);
        lightUp(net, c, k->second.st.flags, now);
        applyPolish(c, net, k->second.st, now);
    }
    if (now - g_polishLogAt >= 60000) {
        if (g_polishLogAt && (g_polishApplied || g_polishErrors))
            logf("veh polish: applied %u, err %u", g_polishApplied, g_polishErrors);
        g_polishLogAt = now;
    }
}

// Four times a second.
void step(Ped me, uint64_t now) {
    if (g_myId < 0 || !me.valid() || !on()) return;
    keepHighBeams();
    if (now - g_lastStep < 250) return;
    g_lastStep = now;
    ours(me, now);
    copies(me, now);
}

}  // namespace vsync
