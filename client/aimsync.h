// A copy that aims and fires like its player (aim.h decides): while its player aims, or for a moment after a shot,
// the copy raises its weapon at that point with the game's weapon task (standing) or the walk-while-aiming task
// (walking, in place of the walk order, toward the same goal). Its bullets leave the muzzle of the weapon in its hand.
// vimp.ini: aim_sync=1 (default; 0: the copy is only turned to the aim, as before). A standing copy fires its own
// weapon with the weapon task (the game's firing animation, muzzle flash and recoil) instead of our bullet; while it
// does, our ped cannot be damaged by the copies' group here (animsync.h's melee guard), since its player's game
// reports the real hits. Included by vimp.cpp inside its namespace, after
// outfitsync.h; log lines start "aim:".
//
// Ported from gecko-vimp (https://github.com/Geckomacabre/vimp, commit c4a47fe), crates/vimp-asi/src/game.rs
// (`weapon_task`, `ped_aim`, `muzzle`, `copy_bullet`, `fire_shot`) and crates/vimp-asi/src/shoot.rs, GPL-3.0-or-later,
// Copyright (c) the vimp contributors.
// The movement classes and re-order rules of GotTwoApples (https://github.com/TideOPL/GotTwoApples, GPL-3.0-or-later,
// Based on GotTwoApples by TideOPL and contributors), crates/gottwoapples-game/src/ped/state.rs; see aim.h.
// Changed: written in C++ for VI:MP's client; every call is guarded; a walking copy takes the walk-while-aiming task
// with the walk order's own goal and gait, so follow.h keeps deciding where it goes.
#pragma once

namespace aimsync {

constexpr uint64_t kTaskShootWithWeapon = 0xD675188DF7556A17ull;   // (ped, &block)
constexpr uint64_t kGoToWhileAiming = 0xC7A4753FEECEA54Cull;       // TASK_GO_TO_COORD_WHILE_AIMING_AT_COORD
constexpr uint64_t kWeaponEntity = 0x650F4A03C4C6F56Cull;          // GET_CURRENT_PED_WEAPON_ENTITY_INDEX(ped, 0)
constexpr uint64_t kBoneIndexByName = 0x3893EDB145357016ull;       // GET_ENTITY_BONE_INDEX_BY_NAME(entity, hash)
constexpr uint64_t kBonePosition = 0xCB97E35A7D305AF1ull;          // GET_WORLD_POSITION_OF_ENTITY_BONE(entity, index)
constexpr uint64_t kIsWeaponThrowable = 0xED257DEECF183E94ull;     // _IS_WEAPON_THROWABLE(hash)
constexpr int kGunTask = 0x152;                                    // the gun task's type (GET_IS_TASK_ACTIVE)

int g_on = -1;  // -1 not checked, 0 off, 1 on
bool often(uint32_t n) { return n <= 8 || (n & (n - 1)) == 0; }
bool g_haveWeaponTask = false, g_haveWalkAim = false, g_haveMuzzle = false;
struct Counts { uint32_t stand = 0, walk = 0, ended = 0, fired = 0, failed = 0, muzzleBone = 0, muzzleAhead = 0, muzzleNone = 0, checks = 0, misses = 0, reloads = 0; } g_n;

bool on() {
    if (g_on >= 0) return g_on == 1;
    g_on = 0;
    if (!g_cfg.aimSync) {
        logf("aim: off: aim_sync=0 (an aiming copy is only turned to its player's aim)");
        return false;
    }
    g_haveWeaponTask = nativeExists(kTaskShootWithWeapon) != FALSE;
    g_haveWalkAim = nativeExists(kGoToWhileAiming) != FALSE;
    g_haveMuzzle = nativeExists(kWeaponEntity) != FALSE && nativeExists(kBoneIndexByName) != FALSE && nativeExists(kBonePosition) != FALSE;
    if (!g_haveWeaponTask && !g_haveWalkAim) {
        logf("aim: off: this game has neither the weapon task nor the walk-while-aiming task");
        return false;
    }
    g_on = 1;
    logf("aim: on (aim_sync=1): an aiming copy raises its weapon at its player's aim (weapon task %s, walk-while-aiming "
         "task %s); bullets leave the weapon's muzzle: %s; a standing copy fires its own weapon",
         g_haveWeaponTask ? "found" : "NOT in this game", g_haveWalkAim ? "found" : "NOT in this game",
         g_haveMuzzle ? "yes" : "no (natives not in this game: from the gun hand)");
    return true;
}

// ---- guarded calls ----------------------------------------------------------------------------------------
bool weaponTask(Ped ped, uint32_t mode, const float at[3], int32_t durationMs, uint32_t pattern) {
    if (!g_haveWeaponTask) return false;
    alignas(16) uint8_t block[aim::kBlockSize];
    aim::params(block, mode, at, durationMs, pattern);
    __try {
        vh::invoke<void>(kTaskShootWithWeapon, ped, static_cast<Any>(reinterpret_cast<uintptr_t>(block)));
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool walkAimTask(Ped ped, const float goal[3], const float at[3], float blend) {
    if (!g_haveWalkAim) return false;
    __try {
        // Cells 7 to 10: stop radius 0.5, then 0s (no firing), as ReVIved-MP's runner measured it.
        vh::invoke<void>(kGoToWhileAiming, ped, vec(goal[0], goal[1], goal[2]), vec(at[0], at[1], at[2]), blend, 0.5f, 0, 0,
                         static_cast<Hash>(0), Entity{});
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool clearTasks(Ped ped) {
    __try {
        TASK::CLEAR_PED_TASKS(ped, FALSE, FALSE);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

int gunTaskActive(Ped ped) {
    __try {
        return TASK::GET_IS_TASK_ACTIVE(ped, kGunTask) ? 1 : 0;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return -1;
    }
}

// Whether a copy reloads: IS_PED_RELOADING (0x739BA6AEDB4EFF39, as polishsync.h reads ours). false: faulted.
bool guardedReloading(Ped ped, bool& out) {
    __try {
        out = vh::invoke<BOOL>(0x739BA6AEDB4EFF39ull, ped) != 0;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// 0: no weapon object; 1: `out` is its muzzle bone; 2: `out` is its origin (no muzzle bone). `obj` is the object.
int muzzleRead(Ped ped, float out[3], Entity* obj) {
    __try {
        Entity o = vh::invoke<Entity>(kWeaponEntity, ped, 0);
        if (!o.valid() || !ENTITY::DOES_ENTITY_EXIST(o)) return 0;
        *obj = o;
        int bone = vh::invoke<int>(kBoneIndexByName, o, static_cast<int>(aim::kGunMuzzle));
        if (bone >= 0) {
            Vector3 b = vh::invoke<Vector3>(kBonePosition, o, bone);
            if (std::isfinite(b.x) && std::isfinite(b.y) && std::isfinite(b.z) && (b.x != 0 || b.y != 0 || b.z != 0)) {
                out[0] = b.x; out[1] = b.y; out[2] = b.z;
                return 1;
            }
        }
        Vector3 c = ENTITY::GET_ENTITY_COORDS(o, FALSE);
        out[0] = c.x; out[1] = c.y; out[2] = c.z;
        return 2;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}

// Where a copy's bullet starts: the muzzle of the weapon in its hand (and that weapon, for the bullet to pass).
// false: no weapon object, or it is not near the copy: the caller keeps its own start.
bool muzzle(Ped ped, const float copy[3], const float to[3], float from[3], Entity& obj) {
    if (!on() || !g_haveMuzzle) return false;
    float at[3] = {};
    Entity o{};
    int how = muzzleRead(ped, at, &o);
    if (how == 2) {
        float origin[3] = {at[0], at[1], at[2]};
        aim::aheadOf(origin, to, 0.3f, at);
    }
    bool closeBy = how && std::isfinite(at[0]) && std::isfinite(at[1]) && std::isfinite(at[2]) &&
                std::fabs(at[0] - copy[0]) < 3.0f && std::fabs(at[1] - copy[1]) < 3.0f && std::fabs(at[2] - copy[2]) < 3.0f;
    if (!closeBy) {
        if (often(++g_n.muzzleNone)) logf("aim: a copy's weapon object was not found: its bullet starts at the gun hand (%u so far)", g_n.muzzleNone);
        return false;
    }
    uint32_t& n = how == 1 ? g_n.muzzleBone : g_n.muzzleAhead;
    if (++n == 1)
        logf("aim: a copy's bullet leaves its weapon %s", how == 1 ? "at the muzzle bone (gun_muzzle)" : "0.3 m ahead of the weapon (no muzzle bone)");
    for (int i = 0; i < 3; ++i) from[i] = at[i];
    obj = o;
    return true;
}

bool throwable(uint32_t weapon) {
    __try {
        return weapon && vh::invoke<BOOL>(kIsWeaponThrowable, weapon) != 0;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// Whether the copy is throwing what it holds (throwsync.h).
bool throwing(const Remote& rm, uint64_t now) {
    return rm.throwAt && rm.throwPed == rm.ped && !rm.dead && now - rm.throwAt < throwsync::kThrowMs;
}

// The copy throws the grenade (or the like) in its hand towards `at`: the game plays the throw, and what leaves its hand
// is removed (polishsync.h copiesKeepNoProjectiles). true: it throws, or was already throwing.
bool throwIt(uint16_t id, Remote& rm, const float at[3], uint64_t now) {
    if (!on() || !g_haveWeaponTask) return false;
    if (throwing(rm, now)) return true;
    // A walking copy would lose its walk order, one in cover (stance 9) its cover, one in a car its seat.
    const bool standing = rm.aimState.on ? !rm.aimState.walking : rm.follow.standing;
    if (!standing || rm.dead || rm.stance == 9 || PED::IS_PED_IN_ANY_VEHICLE(rm.ped, FALSE, FALSE, FALSE) || !throwable(arm::normalize(rm.weapon))) return false;
    if (!weaponTask(rm.ped, aim::kModeFire, at, aim::kFireMs, aim::kSingleShot)) return false;
    rm.throwPed = rm.ped;
    rm.throwAt = now;
    static uint32_t n = 0;
    if (often(++n)) logf("throw: player %u (%s): its copy throws (%u so far)", id, rm.name.c_str(), n);
    return true;
}

// A shot of the copy's player: the copy keeps its weapon up at it for a moment. true: a standing copy fired its own
// weapon with the weapon task (the game's animation and muzzle flash), so no bullet of ours is needed. Its bullet is
// the game's: our ped is kept from being damaged by the copies' group until a moment after it (the melee guard), and
// if that guard cannot be set the copy does not fire (our harmless bullet is shown instead).
constexpr uint64_t kShotGuardMs = 700;  // the guard lasts this long after the fire task ends
bool shot(uint16_t id, Remote& rm, const float at[3], uint64_t now) {
    if (!on()) return false;
    for (int i = 0; i < 3; ++i) rm.shotAt[i] = at[i];
    rm.shotAtWhen = now;
    if (throwIt(id, rm, at, now)) return true;
    // Standing, with a weapon in hand: a walking copy would lose its walk order (it gets our bullet).
    bool standing = rm.aimState.on ? !rm.aimState.walking : rm.follow.standing;
    if (!standing || rm.aimPed != rm.ped || arm::normalize(rm.weapon) == 0 || g_meleeGuard.broken) return false;
    uint64_t until = now + aim::kFireMs + kShotGuardMs;
    if (g_meleeGuard.until < until) g_meleeGuard.until = until;
    meleeGuard(PLAYER::PLAYER_PED_ID(), now);
    if (!g_meleeGuard.on) return false;
    if (!weaponTask(rm.ped, aim::kModeFire, at, aim::kFireMs, aim::kSingleShot)) return false;
    rm.aimState.fired = now;
    if (often(++g_n.fired)) logf("aim: player %u (%s): its copy fires its own weapon with the weapon task (%u so far)", id, rm.name.c_str(), g_n.fired);
    return true;
}

// One frame of a copy on foot, after follow.h's step `o` and before its orders are given. true: the copy has an aim
// order, so the walk order and the stand order of this frame must not be given (they would bring the weapon down).
bool frame(uint16_t id, Remote& rm, const follow::Step& o, const float cur[3], const float pose[3], uint64_t now, const float vel[3],
           float mbr) {
    if (!on()) return false;
    if (rm.aimPed != rm.ped) {  // a new ped: it has no order yet
        rm.aimPed = rm.ped;
        rm.aimState = aim::State{};
    }
    // Its player reloads (vimp.cpp plays EVENT_RELOAD): a standing copy's aim orders wait for its reload (aim.h).
    if (rm.throwAt) {
        const bool standing = rm.aimState.on ? !rm.aimState.walking : rm.follow.standing;
        if (throwing(rm, now) && throwsync::throwHolds(now - rm.throwAt, standing)) return true;
        rm.throwAt = 0;
    }
    if (rm.reloadPed != rm.ped || rm.dead) rm.reloadAt = 0;
    if (rm.reloadAt) {
        const uint64_t since = now - rm.reloadAt;
        const bool standing = rm.aimState.on ? !rm.aimState.walking : rm.follow.standing;
        bool reloading = false;
        if (since >= aim::kReloadCheckMs) {
            guardedReloading(rm.ped, reloading);
            if (rm.reloadTook < 0) {
                rm.reloadTook = reloading ? 1 : 0;
                if (often(++g_n.reloads))
                    logf("aim: player %u (%s) reloads: its copy %s 400 ms on (%s; %u so far)", id, rm.name.c_str(),
                         reloading ? "reloads" : "does NOT reload", standing ? "standing, aim orders held" : "walking", g_n.reloads);
            }
        }
        if (aim::reloadHolds(since, standing, reloading)) return rm.aimState.on;
        rm.reloadAt = 0;
    }
    aim::Input in;
    aim::inputFrom(arm::normalize(rm.weapon) != 0, rm.aiming, rm.aimAt, rm.aimAtWhen, rm.shotAt, rm.shotAtWhen, in);
    float at[3] = {};
    bool want = aim::resolvedAt(in, rm.aimPrev, rm.aimPrevWhen, now, g_cfg.aimExtrapMs, g_rates.everyMs(syncrates::kAim), pose, at);
    bool moving = !rm.follow.standing && g_haveWalkAim;
    if (want && !moving && !g_haveWeaponTask) want = false;  // standing needs the weapon task
    if (rm.aimCheckAt && now >= rm.aimCheckAt) {
        // Did the order take? The gun task's type is on while a copy aims (ReVIved-MP's a92-07).
        rm.aimCheckAt = 0;
        if (rm.aimState.on) {
            int active = gunTaskActive(rm.ped);
            if (often(++g_n.checks) || (!active && often(g_n.misses + 1)))
                logf("aim: player %u (%s): gun task on its copy %d (1: it aims; %s order, %u checks so far)", id, rm.name.c_str(),
                     active, rm.aimState.walking ? "walking" : "standing", g_n.checks);
            if (!active) {
                // The order did not take, or something ended it (a fall, another task): given again now.
                ++g_n.misses;
                ++rm.sync.gunMisses;
                rm.sync.gunMiss = true;
                rm.aimState.given = 0;
                bb(id, "aim-miss");
            }
            rm.aimCheckAt = now + 2000;  // looked at again while it aims
        }
    }
    // Walking while it aims: like walk_order=straight, one order far along its player's way (4 m past its pose) at the
    // blend ratio for its player's speed, given again only when its class changes, the way turns 25 degrees, it nears
    // that point or 2.5 s passed (aim.h runOrderDue). Given again with every walk order (5 a second) to a goal 1-5 m ahead at the follow's
    // gait, the copy ran at 156-180 % of a walk and turned away from its aim (jumptest aim-walk 16-12).
    float sp = std::hypot(vel[0], vel[1]);
    bool walkOrder = o.task;
    float wgoal[3] = {};
    bool farGoal = moving && sp > aim::kRunStillMps;
    float aimMbr = mbr;
    uint8_t cls = 0;  // its movement class
    if (farGoal) {
        float dx = vel[0] / sp, dy = vel[1] / sp;
        // The order's blend ratio is its movement class's (aim.h), the wanted one is held every frame, no move rate.
        cls = aim::moveClass(sp);
        aimMbr = aim::classBlend(cls);
        if (rm.aimState.on && rm.aimState.walking) TASK::SET_PED_DESIRED_MOVE_BLEND_RATIO(rm.ped, aim::heldBlend(mbr));
        wgoal[0] = pose[0] + dx * 4.0f;
        wgoal[1] = pose[1] + dy * 4.0f;
        wgoal[2] = pose[2];
        float cosA = dx * rm.aimWalkDir[0] + dy * rm.aimWalkDir[1];
        float left = std::hypot(rm.aimWalkGoal[0] - cur[0], rm.aimWalkGoal[1] - cur[1]);
        // Not again within 300 ms (an order given the frame after another one did not take: the copy stood 2 s), but
        // again when it still stands 300 ms after one (the first one after the standing aim seldom takes).
        uint64_t since = now - rm.aimWalkAt;
        bool stuck = since > 300 && ENTITY::GET_ENTITY_SPEED(rm.ped) < 0.3f;
        walkOrder = !rm.aimWalkAt || stuck || aim::runOrderDue(cls, rm.aimWalkClass, cosA, left < 2.0f, since);
    }
    bool wasOn = rm.aimState.on;
    // A walking aim order is renewed for a 20 degree turn of the aim after 6 frames; a standing one for ~3 degrees after 300 ms.
    const bool runTune = moving;
    switch (aim::decide(rm.aimState, want, at, moving, walkOrder, cur, now, runTune ? aim::kRunAimTurn : aim::kRetaskTurn,
                        runTune ? aim::kRunMinMs : aim::kRetaskMinMs)) {
    case aim::AIM_STAND: {
        rm.aimWalkAt = 0;
        bb(id, "aim-stand", at);
        bool ok = weaponTask(rm.ped, aim::kModeAim, at, -1, 0);
        ++rm.sync.aimOrders;
        if (!ok) {
            ++g_n.failed;
            ++rm.sync.aimFailed;
            ++rm.sync.aimFailedNew;
        }
        if (!wasOn) rm.aimCheckAt = now + 500;
        if (often(++g_n.stand))
            logf("aim: player %u (%s) aims at %.1f %.1f %.1f, standing: weapon task %s (%u so far)", id, rm.name.c_str(), at[0], at[1], at[2],
                 ok ? "given" : "FAILED (guarded)", g_n.stand);
        break;
    }
    case aim::AIM_WALK: {
        // The walk order's own goal and gait (follow.h); between two of them, the last one's.
        // Between walk orders: where its player is drawn (the last walk order's goal could be the previous way's end,
        // and the copy walked back there at the start of the next one: jumptest aim-run 16-12).
        float goal[3] = {o.task ? o.goal[0] : pose[0], o.task ? o.goal[1] : pose[1], o.task ? o.goal[2] : pose[2]};
        float blend = o.task ? o.blend : (rm.follow.lastBlend > 0 ? rm.follow.lastBlend : 1.0f);
        if (farGoal) {
            for (int i = 0; i < 3; ++i) goal[i] = wgoal[i];
            blend = aimMbr;
            rm.aimWalkGoal[0] = wgoal[0];
            rm.aimWalkGoal[1] = wgoal[1];
            rm.aimWalkDir[0] = vel[0] / sp;
            rm.aimWalkDir[1] = vel[1] / sp;
            rm.aimWalkClass = cls;
            rm.aimWalkAt = now;
        } else if (!o.task && !rm.follow.lastIssued) {  // no walk goal yet: the next frame's walk order brings one
            rm.aimState.given = 0;
            break;
        }
        bb(id, "aim-walk", goal, blend);
        bool ok = walkAimTask(rm.ped, goal, at, blend);
        ++rm.sync.aimOrders;
        if (!ok) {
            ++g_n.failed;
            ++rm.sync.aimFailed;
            ++rm.sync.aimFailedNew;
        }
        if (!wasOn) rm.aimCheckAt = now + 500;
        if (often(++g_n.walk))
            logf("aim: player %u (%s) aims at %.1f %.1f %.1f, walking to %.1f %.1f: walk-while-aiming task %s (%u so far)", id,
                 rm.name.c_str(), at[0], at[1], at[2], goal[0], goal[1], ok ? "given" : "FAILED (guarded)", g_n.walk);
        break;
    }
    case aim::END:
        rm.aimWalkAt = 0;
        bb(id, "aim-end");
        ++rm.sync.aimEnds;
        rm.aimCheckAt = 0;
        clearTasks(rm.ped);
        // The walk orders take over again: one now if the copy moves, else the stand order.
        rm.follow.lastIssued = 0;
        rm.follow.lastTask = 0;
        rm.follow.standing = false;
        if (often(++g_n.ended)) logf("aim: player %u (%s) no longer aims: its copy's tasks cleared (%u so far)", id, rm.name.c_str(), g_n.ended);
        return false;
    default:
        break;
    }
    return rm.aimState.on;
}

}  // namespace aimsync
