// PvP in the game: copies of other players that can be aimed at and hurt (copy_target), our hits on them sent and
// the others' hits on us taken (damage_sync). The decisions that need no game are in combat.h (combat_test.exe).
// Included by vimp.cpp inside its namespace, after outfitsync.h. Log lines start "pvp:" and "combat:".
//
// - After WELCOME we send blob HELLO_COMBAT; a server that takes hits answers with its PvP rule. Until then (an
//   older server) copies stay as they were made: invincible, and nothing is sent.
// - copy_target=1: every player copy joins the civilians' relationship group (a story character's model comes up as
//   our ally, and the game will not let us aim at it), and can be hurt while the server's rule is not off.
// - damage_sync=1: a copy's health that drops to our shot, blow or car goes to the server as HIT (combat.h decides
//   whose drop it is; damage_by_me=1, the default: only drops of 2 or more that the game's damage record puts on us, or
//   on our shot's line; 2: the record only; 0: as before) and is put back; a copy's health follows its player's (NODE_HEALTH). A HURT from the server is
//   given to our own ped with APPLY_DAMAGE_TO_PED, and set (SET_ENTITY_HEALTH) if it did not take (hurt_apply=0: set
//   at once, as ReVIved does).
// - Before reading a copy's damage record or setting its health, the ped's damage or health part is looked up with
//   the game's own lookup (its first 16 bytes checked against the dump): a far ped without it would take the game
//   down (ReVIved-MP's A112).
//
// Ported from gecko-vimp (https://github.com/Geckomacabre/vimp, commit c4a47fe), crates/vimp-asi/src/game.rs (`tame`,
// `set_health`, `apply_damage`, `damaged_by`) and crates/vimp-asi/src/pedguard.rs (the health part lookup at RVA
// 0x5049640), GPL-3.0-or-later, Copyright (c) the vimp contributors; and from ReVIved-MP
// (https://github.com/ReVIvedMP/ReVIved-MP, commit 60ea182), client/src/game/dedicated.rs (notes A79 and A112, a hit
// on us set on our health), GPL-3.0-or-later, Copyright (c) the ReVIvedMP contributors.
// Changed: written in C++ for VI:MP's client; hits go through the server as blobs (docs/PROTOCOL.md, PvP) with its
// rule; only player copies are tracked.
// A blow taken is felt (`blowFelt`, melee_react): the cry and the push are taken from Cookie Trainer
// (https://github.com/sn7d/Cookie-Trainer, commit 4dc049c, src/animals.cpp, `hit`: PLAY_PAIN and APPLY_FORCE_TO_ENTITY
// with its arguments), MIT, Copyright (c) 2026 Cookiecodes (third_party/licenses/Cookie-Trainer-LICENSE.txt).
// Changed: on our own ped when another player's blow comes as a HURT, away from their copy, with a smaller force.
#pragma once

void aimPoint(float out[3]);

namespace csync {

constexpr uint8_t KIND_HELLO_COMBAT = 16, KIND_HIT = 17, KIND_HURT = 18;
constexpr uint8_t PVP_OFF = 0, PVP_OPT_IN = 1, PVP_ON = 2, PVP_TEAMS = 3;
constexpr uint64_t kCivilians = 0xFFFFFFFFE884F9B9ull;  // joaat "CIV", as the game's scripts pass it
constexpr Hash kNoWeapon = 0x4C9EF866;                  // what APPLY_DAMAGE_TO_PED is given for none (gecko-vimp)

// The health part lookup (gecko-vimp's pedguard.rs; the dump has these bytes, checked 2026-12-11).
const GameFn kHealthPart = {
    0x5049640, {0xB8, 0x11, 0x05, 0x00, 0x00, 0x48, 0x8D, 0x15, 0x64, 0x5D, 0xB7, 0x05, 0xC4, 0xE2, 0x78, 0xF7}, "health part"};
constexpr int kDamagePart = 4;  // kPedParts[4] in animsync.h: what HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY reads

bool g_srv = false;      // the server answered HELLO_COMBAT
uint8_t g_rule = PVP_OFF;
bool g_said = false;     // the start line
int g_lookups = -1;      // -1 not checked, 0 the lookups are not the dump's (nothing on copies), 1 checked
uintptr_t g_base = 0;

struct Track {
    Ped ped;             // the copy these are about (made again: all starts over)
    combat::HealthTrack health;
    int tamed = -1;      // -1 not yet, 0 invincible, 1 can be hurt, 2 made mortal to die with its player
    uint64_t lastShot = 0;
    Ped killedPed;       // the copy last killed for its player's death (logged once)
    bool noPartSaid = false;  // a shared person's copy without a health part: counted once
    float shotAt[3] = {0, 0, 0};  // where its player's last shot went (lastShot): who a hit came from (C5)
    combat::HitReact react;
};
std::map<uint16_t, Track> g_tracks;

Track& track(uint16_t id, Ped ped) {
    Track& t = g_tracks[id];
    if (t.ped != ped) t = Track{ped, {}, -1, 0, {}, false, {0, 0, 0}, {}};
    return t;
}
combat::Blame g_blame;
combat::HurtCheck g_hurt;
// Damage the server's HURTs gave us since copyHitGuard last looked (APPLY_DAMAGE_TO_PED names the copy as the
// attacker: that loss is real and stays).
int g_hurtSinceGuard = 0;
struct Counts { uint32_t hits = 0, damage = 0, hurts = 0, hurtSet = 0, noPart = 0, unheld = 0, tamed = 0, killed = 0, respawned = 0, underMin = 0, unconfirmed = 0,
                copyHitsUndone = 0, npcHits = 0, npcDamage = 0, npcNoPart = 0, reacts = 0; } g_n;
std::map<uint16_t, uint64_t> g_npcHitAt;  // a shared person's copy we hit last, and when (npcsync.h: it reacted here already)
constexpr uint64_t kRespawnMs = 1500;  // a copy dead here while its player lives is made again after this (gecko-vimp)
bool g_deathSaid = false;

bool pvpOn() { return g_srv && g_rule != PVP_OFF; }

const char* ruleName(uint8_t r) {
    switch (r) {
    case PVP_OFF: return "off";
    case PVP_OPT_IN: return "opt-in";
    case PVP_ON: return "on";
    case PVP_TEAMS: return "teams";
    default: return "?";
    }
}

// Log the first few of a kind, then every power of two.
bool often(uint32_t n) { return n <= 8 || (n & (n - 1)) == 0; }

bool lookupsOk() {
    if (g_lookups >= 0) return g_lookups == 1;
    g_base = reinterpret_cast<uintptr_t>(getGameBase());
    if (!g_base) { g_lookups = 0; logf("combat: no game image: copies' damage and health are left alone"); return false; }
    for (const GameFn* f : {&kHealthPart, &kPedParts[kDamagePart]})
        if (!headMatches(g_base, *f)) {
            g_lookups = 0;
            logf("combat: the %s lookup at +0x%X is not what the dump has (%s): copies' damage and health are left alone",
                 f->what, f->rva, headText(g_base, f->rva).c_str());
            return false;
        }
    g_lookups = 1;
    return true;
}

// The ped has the part (looked up as the game does, by its id); false when it is not a ped or not this build.
bool hasPart(Ped p, const GameFn& f) {
    if (!lookupsOk()) return false;
    uint32_t id = pedId(p);
    if (!id || (id & 0x3E0000) != 0x60000) return false;
    using Fn = uint64_t (*)(uint32_t);
    __try { return reinterpret_cast<Fn>(g_base + f.rva)(id) != 0; } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool hasHealth(Ped p) { return hasPart(p, kHealthPart); }
bool hasDamage(Ped p) { return hasPart(p, kPedParts[kDamagePart]); }

// Our own ped's health, given or set.
void setHealth(Ped p, int h, Entity killer) { ENTITY::SET_ENTITY_HEALTH(p, std::max(0, h), killer, TRUE, TRUE); }

constexpr uint64_t kOnlyDamagedByPlayer = 0xCF6A2BCFB8CA6797ull;  // SET_ENTITY_ONLY_DAMAGED_BY_PLAYER(entity, bool)

// ---- D1: copies that can be aimed at and hurt --------------------------------------------------------------------
// copy_target=1. As the copy is made (trySpawn), and again for every copy when the server tells its rule.
// A shared person's copy (npcsync.h) too: it can be hurt while the server passes hits on people (npc_damage), and
// keeps its own group.
void tame(uint16_t id, Remote& rm) {
    bool npc = rm.kind == ENTITY_PED;
    if (!g_cfg.copyTarget || id == kMirrorId || (rm.kind != ENTITY_PLAYER && !npc) || !rm.spawned) return;
    if (!ENTITY::DOES_ENTITY_EXIST(rm.ped)) return;
    int want = (npc ? npcsync::damage() : pvpOn()) ? 1 : 0;
    Track& t = track(id, rm.ped);
    if (t.tamed == want) return;
    if (t.tamed < 0 && !npc) PED::SET_PED_RELATIONSHIP_GROUP_HASH(rm.ped, static_cast<Hash>(kCivilians));
    if (want) {
        ENTITY::SET_ENTITY_INVINCIBLE(rm.ped, FALSE);
        ENTITY::SET_ENTITY_CAN_BE_DAMAGED(rm.ped, TRUE);
        ENTITY::SET_ENTITY_PROOFS(rm.ped, 0, FALSE);
        // Only what our own player does hurts it (shots, blows, explosions and the car it drives: each still counts,
        // 22-12). The others' shots and blows are shown here with real ones: a "0 damage" bullet took the weapon's own
        // damage and, at the head, the life of a copy whose player was alive. That player's health comes in the stream.
        if (!npc) vh::invoke<void>(kOnlyDamagedByPlayer, rm.ped, TRUE);
    } else {
        ENTITY::SET_ENTITY_INVINCIBLE(rm.ped, TRUE);
    }
    t.tamed = want;
    if (npc) return;  // people: "npcs:" says it once for all
    if (often(++g_n.tamed))
        logf("pvp: player %u (%s): copy in the civilians' group, %s (%u so far)", id, rm.name.c_str(),
             want ? "can be hurt" : "invincible (the server's PvP is off or not known)", g_n.tamed);
}

// ---- the server ---------------------------------------------------------------------------------------------------
void resetBursts();

// After WELCOME: say we report hits and take hurts.
void hello() {
    g_srv = false;
    g_rule = PVP_OFF;
    g_tracks.clear();
    resetBursts();
    g_hurt = combat::HurtCheck{};
    if (!g_said) {
        g_said = true;
        logf("pvp: copy_target %d, damage_sync %d, damage_by_me %d (%s), hurt_apply %d (copies stay invincible until the server says its rule)",
             (int)g_cfg.copyTarget, (int)g_cfg.damageSync, g_cfg.damageByMe,
             g_cfg.damageByMe == 2 ? "only drops of 2+ the game's damage record puts on us"
             : g_cfg.damageByMe == 1 ? "drops of 2+ the damage record puts on us, or on our shot's line"
                                     : "the record, our shot's line, a punch in reach or a car we drove past",
             g_cfg.hurtApply);
    }
    if (g_cfg.copyTarget || g_cfg.damageSync) sendBlob(KIND_HELLO_COMBAT, {});
}

// melee_react=1: a blow taken (fists or a melee weapon) is felt: a cry of pain and a small push away from who hit us, as
// Cookie Trainer lands an animal's bite (PLAY_PAIN, APPLY_FORCE_TO_ENTITY). Both looked up first and guarded.
constexpr uint64_t kPlayPain = 0xFC75A31343651E99ull, kApplyForce = 0xCCC0F63B0EA170A2ull;
bool guardedPain(Ped me) {
    __try {
        vh::invoke<void>(kPlayPain, me, 1, 0.0f, FALSE, FALSE);  // PLAY_PAIN
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool guardedPush(Ped me, Vector3 force) {
    __try {
        vh::invoke<void>(kApplyForce, me, 1, force, Vector3{}, 0, FALSE, TRUE, TRUE, FALSE, TRUE);  // APPLY_FORCE_TO_ENTITY
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
void blowFelt(Ped me, Entity by, int dmg) {
    static int pain = -1, push = -1;  // -1 not looked up, 0 off, 1 on
    if (g_cfg.meleeReact <= 0) return;
    if (pain < 0) pain = nativeExists(kPlayPain) ? 1 : 0;
    if (push < 0) push = nativeExists(kApplyForce) ? 1 : 0;
    if (pain == 1 && !guardedPain(me)) {
        pain = 0;
        logf("combat: PLAY_PAIN faulted (guarded): no cry on a blow from now on");
    }
    if (push != 1 || !by.valid() || PED::IS_PED_IN_ANY_VEHICLE(me, FALSE, FALSE, FALSE)) return;
    Vector3 a = ENTITY::GET_ENTITY_COORDS(by, FALSE), b = ENTITY::GET_ENTITY_COORDS(me, FALSE);
    float dx = b.x - a.x, dy = b.y - a.y, l = std::max(0.1f, std::sqrt(dx * dx + dy * dy));
    float f = dmg >= 40 ? 8.0f : 4.0f;  // a hard blow pushes harder
    Vector3 force{};
    force.x = dx / l * f, force.y = dy / l * f, force.z = f * 0.25f;
    if (!guardedPush(me, force)) {
        push = 0;
        logf("combat: APPLY_FORCE_TO_ENTITY faulted (guarded): no push on a blow from now on");
    }
}

// The armour on each body part of our ped, and setting a part back. ViceHook's list calls the first VI_GET_PED_VITAL
// and has the second unnamed; rage.tools' names (_GET_PED_ARMOUR_ON_BODY_PART, _FORCE_SET_PED_ARMOUR_ON_BODY_PART)
// fit the exe: the getter reads part `part` of the ped's armour records and answers -1.0 when no piece is on it
// (game+0x4BEA900); the setter, with its last argument false, stores the value (game+0x4BE2490) and does nothing on a
// part with no piece. Guarded: a fault turns armour off and a hurt goes to health as before.
constexpr uint64_t kArmourOnPart = 0x8A0D044446E8FB87ull, kSetArmourOnPart = 0xD4074D363491668Full;
bool g_armourBroken = false;
bool readArmour(Ped me, float (&parts)[combat::kArmourParts]) {
    if (g_armourBroken) return false;
    __try {
        for (int i = 0; i < combat::kArmourParts; ++i) parts[i] = vh::invoke<float>(kArmourOnPart, me, i);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        g_armourBroken = true;
        return false;
    }
}
bool writeArmour(Ped me, const float (&parts)[combat::kArmourParts], const float (&was)[combat::kArmourParts]) {
    __try {
        for (int i = 0; i < combat::kArmourParts; ++i)
            if (parts[i] != was[i]) vh::invoke<void>(kSetArmourOnPart, me, parts[i], i, FALSE);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        g_armourBroken = true;
        return false;
    }
}
// What of a HURT our armour takes (combat::absorb); the damage left for our health.
int armourTakes(Ped me, int dmg, uint16_t from) {
    float parts[combat::kArmourParts], was[combat::kArmourParts];
    if (!readArmour(me, parts)) return dmg;
    std::memcpy(was, parts, sizeof was);
    int left = combat::absorb(parts, dmg);
    if (left == dmg) return dmg;
    if (!writeArmour(me, parts, was)) {
        logf("combat: armour off: setting it faulted (guarded)");
        return dmg;
    }
    static uint32_t said = 0;
    if (often(++said))
        logf("combat: hurt by player %u: our armour took %d of %d (torso now %.0f; %u so far)", from, dmg - left, dmg, parts[1], said);
    return left;
}

void onHurt(const std::vector<uint8_t>& b, uint64_t now) {
    if (b.size() < 12) return;
    uint16_t from, dmg;
    uint64_t weapon;
    std::memcpy(&from, b.data(), 2);
    std::memcpy(&dmg, b.data() + 2, 2);
    std::memcpy(&weapon, b.data() + 4, 8);
    ++g_n.hurts;
    Ped me = PLAYER::PLAYER_PED_ID();
    if (!g_cfg.damageSync || !me.valid() || ENTITY::IS_ENTITY_DEAD(me)) {
        if (often(g_n.hurts)) logf("combat: hurt by player %u (%u damage) not taken: %s", from, dmg, g_cfg.damageSync ? "we are dead" : "damage_sync=0");
        return;
    }
    Entity by{};
    auto f = g_remotes.find(from);
    if (f != g_remotes.end() && f->second.spawned && ENTITY::DOES_ENTITY_EXIST(f->second.ped)) by = f->second.ped;
    int before = ENTITY::GET_ENTITY_HEALTH(me);
    int left = armourTakes(me, dmg, from);  // the armour first (C16); 0: it took it all
    if (left > 0 && g_cfg.hurtApply) {
        Hash w = static_cast<Hash>(weapon & 0xFFFFFFFFull);
        PED::APPLY_DAMAGE_TO_PED(me, left, -1, by, TRUE, w ? w : kNoWeapon);
        g_hurt.given(before, left, now);
    } else if (left > 0) {
        setHealth(me, before - left, by);
    }
    g_hurtSinceGuard += std::max(0, left);
    uint32_t w32 = static_cast<uint32_t>(weapon & 0xFFFFFFFFull);
    bool blow = w32 && combat::isMelee(arm::normalize(w32));
    if (blow) blowFelt(me, by, dmg);
    if (often(g_n.hurts))
        logf("combat: hurt by player %u (%s): %u damage, weapon 0x%llX%s, health %d before (%u so far)", from,
             f != g_remotes.end() ? f->second.name.c_str() : "?", dmg, (unsigned long long)weapon,
             blow ? (g_cfg.meleeReact ? " (a blow: felt)" : " (a blow)") : "", before, g_n.hurts);
}

// Blobs 16 and 18; false: not one of these.
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now) {
    if (kind == KIND_HELLO_COMBAT) {
        g_srv = true;
        g_rule = b.empty() ? PVP_ON : b[0];
        logf("pvp: the server takes hits; its rule is %s: copies %s", ruleName(g_rule),
             !g_cfg.copyTarget ? "are left as made (copy_target=0)" : pvpOn() ? "can be hurt" : "stay invincible");
        for (auto& [id, rm] : g_remotes) tame(id, rm);
        return true;
    }
    if (kind == KIND_HURT) {
        onHurt(b, now);
        return true;
    }
    return false;
}

struct PendingBurst { Ped ped{}; burst::Pending shots; };
std::map<uint16_t, PendingBurst> g_bursts;
struct BurstCounts { uint32_t submitted = 0, expired = 0, overflow = 0, invalidated = 0; } g_burstCounts;

void burstDrops(uint16_t id, unsigned dropped, uint32_t& total, const char* reason) {
    if (!dropped) return;
    const uint32_t before = total;
    total += dropped;
    // Report early examples and each power-of-two boundary, even when multiple slots drop together.
    if (before < 8 || (total ^ before) > before)
        logf("burst: player %u: %u extra shots skipped (%s; %u total)", id, dropped, reason, total);
}

void resetBursts() {
    for (const auto& item : g_bursts)
        burstDrops(item.first, item.second.shots.size(), g_burstCounts.invalidated, "session reset");
    g_bursts.clear();
}

void forget(uint16_t id) {
    g_tracks.erase(id);
    auto it = g_bursts.find(id);
    if (it != g_bursts.end()) {
        burstDrops(id, it->second.shots.size(), g_burstCounts.invalidated, "copy removed");
        g_bursts.erase(it);
    }
}

// ---- C5: a copy feels its player's hits ---------------------------------------------------------------------------
// Its player's health dropping (not by us) plays on the copy what melee_react plays on our own ped: PLAY_PAIN, and a
// push away from where the hit came from, when that is known: another player's copy whose last shot (within
// kReactShotMs) went within kReactShotM of it, or one within kReactReachM (a blow). A seated, climbing, swimming or
// fallen copy only cries. Both natives looked up and guarded as blowFelt does.
constexpr uint64_t kReactShotMs = 800;
constexpr float kReactShotM = 2.5f, kReactReachM = 2.2f;

// Who a hit on `victim` (at `v`) came from: another copy (its position in `from`), or false when not known.
bool hitFrom(uint16_t victim, const Vector3& v, uint64_t now, Vector3& from) {
    float best = 1e9f;
    bool found = false;
    for (auto& [id, rm] : g_remotes) {
        if (id == victim || id == kMirrorId || rm.kind != ENTITY_PLAYER || !rm.spawned || !ENTITY::DOES_ENTITY_EXIST(rm.ped)) continue;
        Vector3 c = ENTITY::GET_ENTITY_COORDS(rm.ped, FALSE);
        float dist = std::hypot(c.x - v.x, c.y - v.y);
        auto t = g_tracks.find(id);
        bool shot = t != g_tracks.end() && t->second.lastShot && now - t->second.lastShot < kReactShotMs &&
                    std::hypot(t->second.shotAt[0] - v.x, t->second.shotAt[1] - v.y) < kReactShotM &&
                    std::fabs(t->second.shotAt[2] - v.z) < kReactShotM;
        float score = shot ? 0.0f : (dist < kReactReachM ? dist : 1e9f);  // a shot that went there first, then the nearest
        if (score < best) {
            best = score;
            from = c;
            found = true;
        }
    }
    return found;
}

void hitReact(uint16_t id, Remote& rm, Track& t, uint64_t now) {
    static int pain = -1, push = -1;  // -1 not looked up, 0 off, 1 on
    int owner = rm.haveHealth ? rm.health : 0;
    int drop = t.react.update(owner, rm.haveHealth && rm.dead, t.health.oursAt, now);
    if (!drop || ENTITY::IS_ENTITY_DEAD(rm.ped)) return;
    if (pain < 0) pain = nativeExists(kPlayPain) ? 1 : 0;
    if (push < 0) push = nativeExists(kApplyForce) ? 1 : 0;
    bool cried = false, pushed = false;
    if (pain == 1) {
        cried = guardedPain(rm.ped);
        if (!cried) {
            pain = 0;
            logf("react: PLAY_PAIN faulted on a copy (guarded): no cry on a copy's hit from now on");
        }
    }
    Vector3 v = ENTITY::GET_ENTITY_COORDS(rm.ped, FALSE), from{};
    bool known = hitFrom(id, v, now, from);
    bool still = PED::IS_PED_IN_ANY_VEHICLE(rm.ped, FALSE, FALSE, FALSE) || PED::IS_PED_RAGDOLL(rm.ped) ||
                 PED::IS_PED_CLIMBING(rm.ped) || PED::IS_PED_SWIMMING(rm.ped) || rm.stance != 0;
    if (push == 1 && known && !still) {
        float dx = v.x - from.x, dy = v.y - from.y, l = std::max(0.1f, std::sqrt(dx * dx + dy * dy));
        float f = drop >= 40 ? 5.0f : 3.0f;  // softer than melee_react's: the copy is also being led to its player's pose
        Vector3 force{};
        force.x = dx / l * f, force.y = dy / l * f, force.z = f * 0.25f;
        pushed = guardedPush(rm.ped, force);
        if (!pushed) {
            push = 0;
            logf("react: APPLY_FORCE_TO_ENTITY faulted on a copy (guarded): no push on a copy's hit from now on");
        }
    }
    if (often(++g_n.reacts))
        logf("react: player %u (%s) lost %d health (not by us): its copy %s%s (%u so far)", id, rm.name.c_str(), drop,
             cried ? "cries" : "does not cry", pushed ? ", pushed away from where the hit came from"
                                                     : (known ? (still ? ", not pushed (seated, down, climbing or swimming)" : "") : ", not pushed (where from is not known)"),
             g_n.reacts);
}

void reactStep(uint64_t now) {
    static bool said = false;
    if (!said) {
        said = true;
        logf("react: on: a player's health dropping by %d or more, not by us, makes its copy cry and step back from the hit",
             combat::kReactMinDrop);
    }
    for (auto& [id, rm] : g_remotes) {
        if (id == kMirrorId || rm.kind != ENTITY_PLAYER || !rm.spawned || !ENTITY::DOES_ENTITY_EXIST(rm.ped)) continue;
        hitReact(id, rm, track(id, rm.ped), now);
    }
}

// ---- D2: our hits on copies ---------------------------------------------------------------------------------------
// One copy as combat.h asks about it; its damage record and health only through its parts.
struct GameCopy : combat::CopyView {
    Ped ped, me;
    Vehicle car;
    bool dmg = false, hp = false;
    bool quiet = false;  // a shared person's copy with no health part: no set, nothing said
    bool health(int& h) override { h = ENTITY::GET_ENTITY_HEALTH(ped); return true; }
    bool dead() override { return ENTITY::IS_ENTITY_DEAD(ped) != 0; }
    bool damagedByMe() override { return dmg && me.valid() && ENTITY::HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY(ped, me, TRUE, TRUE); }
    bool damagedByMyCar() override { return dmg && car.valid() && ENTITY::HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY(ped, car, TRUE, TRUE); }
    void clearDamage() override { if (dmg) ENTITY::CLEAR_ENTITY_LAST_DAMAGE_ENTITY(ped); }
    void setHealth(int h) override {
        if (!hp) {
            if (quiet) return;
            if (often(++g_n.noPart)) logf("combat: a copy has no health part now: not set (%u so far)", g_n.noPart);
            return;
        }
        csync::setHealth(ped, h, Entity{});
    }
    bool pos(float out[3]) override {
        Vector3 c = ENTITY::GET_ENTITY_COORDS(ped, FALSE);
        out[0] = c.x, out[1] = c.y, out[2] = c.z;
        return true;
    }
};

// What we did this frame, for the blame.
void noteMe(Ped me, uint64_t now) {
    combat::Me m;
    m.ped = me.valid() && !ENTITY::IS_ENTITY_DEAD(me);
    if (m.ped) {
        Vector3 c = ENTITY::GET_ENTITY_COORDS(me, FALSE);
        m.pos[0] = c.x, m.pos[1] = c.y, m.pos[2] = c.z;
        m.weapon = arm::normalize(currentWeapon(me));
        m.inVehicle = PED::IS_PED_IN_ANY_VEHICLE(me, FALSE, FALSE, FALSE) != 0;
        m.melee = g_melee.on;  // animsync.h: IS_PED_IN_MELEE_COMBAT, checked 10 times a second
        if (PED::IS_PED_SHOOTING(me)) {
            m.shot = true;
            aimPoint(m.to);
            combat::muzzle(m.pos, m.to, m.from);
        }
        if (m.inVehicle) {
            Vehicle v = vh::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE) /* GET_VEHICLE_PED_IS_USING */;
            if (v.valid() && pedInSeat(v, -1) == me) {
                Vector3 vc = ENTITY::GET_ENTITY_COORDS(v, FALSE);
                m.driving = true;
                m.carPos[0] = vc.x, m.carPos[1] = vc.y, m.carPos[2] = vc.z;
                m.carSpeed = ENTITY::GET_ENTITY_SPEED(v);
            }
        }
    }
    g_blame.note(now, m);
}

// copy_hit_guard: what a copy's own blows or car take from us here is given back. Their player's game reports its
// real hits (HIT, then the server's HURT); a fighting copy's TASK_COMBAT_PED and a copy's car also hit our ped here, which
// took it twice.
void copyHitGuard(Ped me, uint64_t now) {
    static int lastHp = -1;
    static Ped lastMe{};
    if (!g_cfg.copyHitGuard || !me.valid()) {
        lastHp = -1;
        return;
    }
    if (me != lastMe) {  // a new ped of ours (respawned): its health is its own
        lastMe = me;
        lastHp = -1;
    }
    int hp = ENTITY::GET_ENTITY_HEALTH(me);
    bool dead = ENTITY::IS_ENTITY_DEAD(me) != 0;
    int real = g_hurtSinceGuard;  // the server's hurts: real, kept
    g_hurtSinceGuard = 0;
    if (lastHp > 0 && hp < lastHp - real && !dead) {
        for (auto& [id, rm] : g_remotes) {
            if (id == kMirrorId || !rm.spawned || !ENTITY::DOES_ENTITY_EXIST(rm.ped)) continue;
            if (!ENTITY::HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY(me, rm.ped, TRUE, TRUE)) continue;
            int keep = lastHp - real;
            setHealth(me, keep, Entity{});
            ENTITY::CLEAR_ENTITY_LAST_DAMAGE_ENTITY(me);
            if (often(++g_n.copyHitsUndone))
                logf("combat: %s %u (%s) took %d health from us here: given back (its player's game reports its real hits; "
                     "%u so far)", rm.kind == ENTITY_VEHICLE ? "the copy of car" : "the copy of player", id, rm.name.c_str(),
                     keep - hp, g_n.copyHitsUndone);
            hp = keep;
            break;
        }
    }
    // A server's HURT names the copy as the attacker (APPLY_DAMAGE_TO_PED): that record is cleared, or any later loss
    // (a fall, the police) would read as the copy's and be given back.
    if (real > 0) ENTITY::CLEAR_ENTITY_LAST_DAMAGE_ENTITY(me);
    lastHp = dead ? -1 : hp;
    (void)now;
}

// Once a frame.
void burstStep(uint64_t now);

void step(Ped me, uint64_t now) {
    burstStep(now);
    copyHitGuard(me, now);
    // A HURT the game's damage did not take: set.
    if (me.valid()) {
        int want = g_hurt.due(ENTITY::GET_ENTITY_HEALTH(me), ENTITY::IS_ENTITY_DEAD(me) != 0, now);
        if (want >= 0) {
            setHealth(me, want, Entity{});
            if (often(++g_n.hurtSet)) logf("combat: the game did not take a hurt: our health set to %d (%u so far)", want, g_n.hurtSet);
        }
    }
    if (g_myId) reactStep(now);
    bool report = g_cfg.damageSync && pvpOn();
    bool npcReport = g_cfg.damageSync && npcsync::damage();  // hits on shared people's copies (npcsync.h)
    if ((!report && !npcReport && !g_cfg.deathSync) || !g_myId) return;
    if (g_cfg.deathSync && !g_deathSaid) {
        g_deathSaid = true;
        logf("death: on (death_sync=1): a dead player's copy falls and stays down; a copy dead here while its player lives "
             "is made again after %u ms, after its player's respawn %d ms (respawn_ms); a living player's copy is kept at "
             "%d health at least (copy_health_floor)", static_cast<unsigned>(kRespawnMs), g_cfg.respawnMs, g_cfg.copyHealthFloor);
    }
    uint64_t weapon = 0;
    Vehicle car{};
    if (report || npcReport) {
        noteMe(me, now);
        weapon = wsync::sendable(me, currentWeapon(me));
        if (PED::IS_PED_IN_ANY_VEHICLE(me, FALSE, FALSE, FALSE)) car = vh::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE);  // GET_VEHICLE_PED_IS_USING
    }
    combat::Config cfg;
    cfg.report = cfg.mirror = report;
    cfg.death = g_cfg.deathSync;
    cfg.respawnMs = kRespawnMs;
    cfg.respawnAfterDeathMs = static_cast<uint64_t>(g_cfg.respawnMs);
    cfg.floor = g_cfg.copyHealthFloor;
    cfg.byMe = g_cfg.damageByMe;
    cfg.meleeBlame = g_cfg.meleeBlame;
    for (auto& [id, rm] : g_remotes) {
        bool npc = rm.kind == ENTITY_PED;
        if (id == kMirrorId || (rm.kind != ENTITY_PLAYER && !(npc && npcReport)) || !rm.spawned || !ENTITY::DOES_ENTITY_EXIST(rm.ped)) continue;
        cfg.report = cfg.mirror = npc ? npcReport : report;
        Track& t = track(id, rm.ped);
        bool ownerDead = rm.haveHealth && rm.dead;
        // About to be killed for its player's death: no longer invincible (it is made again, and tamed, when its player
        // lives again).
        if (ownerDead && g_cfg.deathSync && !ENTITY::IS_ENTITY_DEAD(rm.ped) && t.tamed != 1) {
            ENTITY::SET_ENTITY_INVINCIBLE(rm.ped, FALSE);
            t.tamed = 2;
        }
        if (!ownerDead && t.tamed == 2) {  // its player lives and it did not die: as it was
            t.tamed = -1;
            if (g_cfg.copyTarget) tame(id, rm);
            else ENTITY::SET_ENTITY_INVINCIBLE(rm.ped, TRUE);
        }
        GameCopy g;
        g.ped = rm.ped;
        g.me = me;
        g.car = car;
        g.dmg = hasDamage(rm.ped);
        g.hp = hasHealth(rm.ped);
        if (npc && !g.hp) {
            // A shared person's copy the game gave no health part (12-12 test of 0.2.8-beta.1: most of them; the owner's
            // health was tried on them every pass, 1024 times in 45 s, and never held). Its owner's health is not put
            // on it, quietly; its own health still reads, so our hits on it still go to the owner (0.2.8-beta.2 left
            // these copies out altogether, hits included).
            if (!t.noPartSaid) {
                t.noPartSaid = true;
                if (often(++g_n.npcNoPart))
                    logf("npcs: person %u's copy has no health part: its owner's health is not put on it; our hits on it still count (%u copies so far)",
                         id, g_n.npcNoPart);
            }
            cfg.mirror = false;
            g.quiet = true;
        }
        int owner = rm.haveHealth ? rm.health : 0;
        combat::Outcome o = t.health.update(g, cfg, g_blame, owner, ownerDead, now);
        if (o.killed && t.killedPed != rm.ped) {
            t.killedPed = rm.ped;
            if (often(++g_n.killed)) logf("death: player %u (%s) is dead: its copy falls and stays down (%u so far)", id, rm.name.c_str(), g_n.killed);
        }
        if (o.respawn) {
            if (often(++g_n.respawned))
                logf("death: player %u (%s) is alive but its copy is dead here: made again (%u so far)", id, rm.name.c_str(), g_n.respawned);
            deletePed(rm);
            rm.nextSpawnTry = now;
            g_tracks.erase(id);
            continue;
        }
        // Drops the rule from before would have sent, left out by damage_by_me (elaaabozak's VI-MP filter).
        if (o.underMin > 0 && often(++g_n.underMin))
            logf("combat: player %u (%s): its copy lost %d here, near us: NOT counted as our hit (under 2; damage_by_me=%d; %u so far)", id,
                 rm.name.c_str(), o.underMin, g_cfg.damageByMe, g_n.underMin);
        if (o.unconfirmed > 0 && often(++g_n.unconfirmed))
            logf("combat: player %u (%s): its copy lost %d here, near us: NOT counted as our hit (the game's damage record did not name "
                 "us%s; damage_by_me=%d; %u so far)", id, rm.name.c_str(), o.unconfirmed, g_cfg.damageByMe == 1 ? " and no shot of ours passed by" : "",
                 g_cfg.damageByMe, g_n.unconfirmed);
        if (o.unheld && often(++g_n.unheld))
            logf("combat: player %u (%s): its health %d did not hold on the copy (%u so far)", id, rm.name.c_str(), owner, g_n.unheld);
        if (o.damage > 0 && npc) {
            // A shared person: to its owner through the server (NPC_HIT, the body of a HIT).
            std::vector<uint8_t> body(12);
            uint16_t target = id, dmg = static_cast<uint16_t>(o.damage);
            uint64_t w = o.byCar ? 0 : weapon;
            if (!w && o.melee) w = arm::kUnarmed;
            std::memcpy(body.data(), &target, 2);
            std::memcpy(body.data() + 2, &dmg, 2);
            std::memcpy(body.data() + 4, &w, 8);
            sendBlob(28, body);  // KIND_NPC_HIT
            g_npcHitAt[id] = now;
            ++g_n.npcHits;
            g_n.npcDamage += dmg;
            if (often(g_n.npcHits))
                logf("npcs: hit person %u: %d damage by %s (%u hits, %u damage so far)", id, o.damage,
                     o.byCar ? "our car" : o.melee ? "our blow" : "our weapon", g_n.npcHits, g_n.npcDamage);
        } else if (o.damage > 0) {
            std::vector<uint8_t> body(12);
            uint16_t target = id, dmg = static_cast<uint16_t>(o.damage);
            uint64_t w = o.byCar ? 0 : weapon;
            if (!w && o.melee) w = arm::kUnarmed;  // fists: the victim's game takes it as a blow (APPLY_DAMAGE_TO_PED, the flinch)
            std::memcpy(body.data(), &target, 2);
            std::memcpy(body.data() + 2, &dmg, 2);
            std::memcpy(body.data() + 4, &w, 8);
            sendBlob(KIND_HIT, body);
            ++g_n.hits;
            g_n.damage += dmg;
            if (often(g_n.hits))
                logf("combat: hit player %u (%s): %d damage by %s (damage record named us: %s; %u hits, %u damage so far)", id,
                     rm.name.c_str(), o.damage, o.byCar ? "our car" : o.melee ? "our blow" : "our weapon", o.recorded ? "yes" : "no", g_n.hits, g_n.damage);
        }
    }
}

// ---- D3: the others' shots, seen -----------------------------------------------------------------------------------
// shot_sync=1. A SHOOT event of a copy's player (where its shot went) fires a real bullet here, as ReVIved does (A78:
// the game ignores SET_PED_SHOOTS_AT_COORD for copies): from the copy's gun hand (0.5 m ahead, 0.2 m to the right,
// chest high) to that point, with no owner (a78-06: the game drops a bullet whose owner or ignored entity is a copy)
// and damage 0: muzzle flash, sound, tracer and impacts show here, and the hit is the shooter's to report (HIT/HURT).
// The copy turns to the shot. Not in a vehicle (the bullet would hit it).
constexpr Hash kDefaultGun = 0x2F824957;  // gecko-vimp's default when the copy's weapon is not known
struct ShotCounts { uint32_t played = 0, skipped = 0; } g_shots;

// A shot that is not shown: counted per copy with its reason (rm.sync), said in the summary and to the server.
void shotSkipped(uint16_t id, Remote& rm, ShotSkip why) {
    ++rm.sync.skipped;
    ++rm.sync.skippedNew;
    ++rm.sync.skipWhy[why];
    if (often(++g_shots.skipped))
        logf("shot: player %u (%s): a shot NOT shown: %s (%u not shown so far)", id, rm.name.c_str(), kShotSkipName[why], g_shots.skipped);
}

// Whether a shot with this weapon may be shown as a bullet of ours. Not a launcher's: "a bullet" of an RPG is a real
// rocket, which went off here and was told to the others as ours (1.0.2.1, 2026-12-22); its flight and its blast come
// on their own (EVENT_PROJECTILE, EVENT_EXPLOSION). IS_WEAPON_A_GUN is true for every firearm, and not for launchers,
// what is thrown, or blades. No weapon known: the default gun.
bool bulletWeapon(Hash w) {
    if (!w) return true;
    __try {
        return vh::invoke<BOOL>(0x114246A28FA41D68ull, w) != 0;  // IS_WEAPON_A_GUN
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return true;
    }
}

void shotPlay(uint16_t id, Remote& rm, const float at[3], uint64_t now) {
    if (id == kMirrorId || rm.kind != ENTITY_PLAYER) return;
    if (!g_cfg.shotSync) return shotSkipped(id, rm, SKIP_OFF);
    if (!rm.spawned) return shotSkipped(id, rm, SKIP_NO_COPY);
    static bool said = false;
    if (!said) {
        said = true;
        logf("shot: on (shot_sync=1): the others' shots fire a bullet of 0 damage from their copy");
    }
    Track& t = track(id, rm.ped);
    // A shot under 40 ms after the last is a flood (a client sends at most 8 a second); two shots that fall due in
    // the same slow frame are 120 ms apart on their player's clock and both shown.
    if (!ENTITY::DOES_ENTITY_EXIST(rm.ped)) return shotSkipped(id, rm, SKIP_NO_COPY);
    if (ENTITY::IS_ENTITY_DEAD(rm.ped)) return shotSkipped(id, rm, SKIP_DEAD);
    // shot_vehicle=1: a shot from a car (a drive-by) is shown too, passing through the copy's own car; 0: skipped,
    // as before 0.2.7-beta.5 (its player's game sent it all along).
    bool inCar = PED::IS_PED_IN_ANY_VEHICLE(rm.ped, FALSE, FALSE, FALSE) != 0;
    if (inCar && !g_cfg.shotVehicle) return shotSkipped(id, rm, SKIP_VEHICLE);
    if (!std::isfinite(at[0]) || !std::isfinite(at[1]) || !std::isfinite(at[2])) return shotSkipped(id, rm, SKIP_BAD);
    if (rm.sync.lastShotT && tdiff(rm.sync.shotT, rm.sync.lastShotT) < 40) return shotSkipped(id, rm, SKIP_TOO_SOON);
    rm.sync.lastShotT = rm.sync.shotT ? rm.sync.shotT : 1;
    t.lastShot = now;
    std::memcpy(t.shotAt, at, sizeof t.shotAt);
    ++rm.sync.shown;
    ++rm.sync.shownNew;
    Vector3 c = ENTITY::GET_ENTITY_COORDS(rm.ped, FALSE);
    float copy[3] = {c.x, c.y, c.z}, hand[3], h = 0;
    combat::gunHand(copy, at, hand, h);
    // aim_sync: the copy keeps its weapon up at the shot; a standing copy fires its own weapon (aimsync::shot).
    bool wasAiming = rm.aimState.on && rm.aimPed == rm.ped;
    Hash w = static_cast<Hash>(rm.weapon & 0xFFFFFFFFull);
    const bool bullet = bulletWeapon(w);
    if (inCar) {
        if (!bullet) return;
        // No turning a seated ped, no aim order: from its hand (or its weapon's muzzle), its car left out of the way.
        Entity car = vh::invoke<Entity>(0xE5D157829F6B52FEull, rm.ped, FALSE);  // GET_VEHICLE_PED_IS_USING
        Entity gun{};
        bool fromMuzzle = aimsync::muzzle(rm.ped, copy, at, hand, gun);
        if (!fromMuzzle) ++rm.sync.fromHand;
        MISC::SHOOT_SINGLE_BULLET_BETWEEN_COORDS_IGNORE_ENTITY(vec(hand[0], hand[1], hand[2]), vec(at[0], at[1], at[2]), 0, TRUE,
                                                              w ? w : kDefaultGun, Entity{}, TRUE, -1.0f, FALSE, car, Entity{});
        if (often(++g_shots.played))
            logf("shot: player %u (%s) fires from its car at %.1f %.1f %.1f, weapon 0x%08X (%u shown so far)", id, rm.name.c_str(), at[0],
                 at[1], at[2], w ? w : kDefaultGun, g_shots.played);
        return;
    }
    // In cover (stance 9): no weapon task and no turning, either would take the copy out of its cover task.
    bool covered = rm.stance == 9;
    if (!covered && aimsync::shot(id, rm, at, now)) {
        if (often(++g_shots.played))
            logf("shot: player %u (%s) fires at %.1f %.1f %.1f with its own weapon (%u shown so far)", id, rm.name.c_str(), at[0], at[1], at[2], g_shots.played);
        return;
    }
    if (!wasAiming && !covered) ENTITY::SET_ENTITY_HEADING(rm.ped, h);  // an aiming copy is turned by its aim order
    if (!bullet) return;
    // From the muzzle of the weapon in its hand, passing that weapon (gecko-vimp's copy_bullet); else the gun hand.
    Entity gun{};
    bool fromMuzzle = aimsync::muzzle(rm.ped, copy, at, hand, gun);
    if (!fromMuzzle) ++rm.sync.fromHand;
    Vector3 from = vec(hand[0], hand[1], hand[2]);
    MISC::SHOOT_SINGLE_BULLET_BETWEEN_COORDS_IGNORE_ENTITY(from, vec(at[0], at[1], at[2]), 0, TRUE, w ? w : kDefaultGun, Entity{}, TRUE,
                                                          -1.0f, FALSE, gun, Entity{});
    if (often(++g_shots.played))
        logf("shot: player %u (%s) fires at %.1f %.1f %.1f, weapon 0x%08X, from %s %.1f %.1f %.1f (%u shown so far)", id, rm.name.c_str(),
             at[0], at[1], at[2], w ? w : kDefaultGun, fromMuzzle ? "the muzzle" : "the gun hand", hand[0], hand[1], hand[2], g_shots.played);
}

// C3 (burst.h): the shots a SHOOT stands for besides its own, fired as bullets of 0 damage from the copy's muzzle (or
// its gun hand), as shotPlay does, evenly over the time its player took for them, each where its player aims then
// (burst::shotTarget). One extra shot a frame at most.
void burstStart(uint16_t id, Remote& rm, int count, uint32_t gapMs, const float at[3], uint64_t now) {
    if (id == kMirrorId || rm.kind != ENTITY_PLAYER || !g_cfg.shotSync) return;
    auto& pending = g_bursts[id];
    if (pending.ped != rm.ped) {
        burstDrops(id, pending.shots.size(), g_burstCounts.invalidated, "copy replaced");
        pending = PendingBurst{};
        pending.ped = rm.ped;
    }
    burstDrops(id, pending.shots.push(count, gapMs, at, now), g_burstCounts.overflow, "queue full");
}

void burstShot(uint16_t id, Remote& rm, const float shootAt[3], uint64_t now) {
    if (!bulletWeapon(static_cast<Hash>(rm.weapon & 0xFFFFFFFFull))) return;
    // Where its player aims now, as the copy's aim and facing have it (aim_extrap_ms ahead), else the SHOOT's point.
    aim::Input ain;
    aim::inputFrom(arm::normalize(rm.weapon) != 0, rm.aiming, rm.aimAt, rm.aimAtWhen, rm.shotAt, rm.shotAtWhen, ain);
    const Vector3 c = ENTITY::GET_ENTITY_COORDS(rm.ped, FALSE);
    const float copy[3] = {c.x, c.y, c.z};
    float live[3] = {}, at[3];
    const bool haveLive = rm.aiming && aim::resolvedAt(ain, rm.aimPrev, rm.aimPrevWhen, now, g_cfg.aimExtrapMs,
                                                       g_rates.everyMs(syncrates::kAim), copy, live);
    burst::shotTarget(shootAt, haveLive, live, at);
    bool inCar = PED::IS_PED_IN_ANY_VEHICLE(rm.ped, FALSE, FALSE, FALSE) != 0;
    float hand[3], h = 0;
    combat::gunHand(copy, at, hand, h);
    Entity gun{};
    aimsync::muzzle(rm.ped, copy, at, hand, gun);
    Entity ignore = inCar ? vh::invoke<Entity>(0xE5D157829F6B52FEull, rm.ped, FALSE) : gun;  // GET_VEHICLE_PED_IS_USING
    Hash w = static_cast<Hash>(rm.weapon & 0xFFFFFFFFull);
    MISC::SHOOT_SINGLE_BULLET_BETWEEN_COORDS_IGNORE_ENTITY(vec(hand[0], hand[1], hand[2]), vec(at[0], at[1], at[2]), 0, TRUE,
                                                          w ? w : kDefaultGun, Entity{}, TRUE, -1.0f, FALSE, ignore, Entity{});
    Track& t = track(id, rm.ped);
    t.lastShot = now;
    std::memcpy(t.shotAt, at, sizeof t.shotAt);
    if (often(++g_burstCounts.submitted))
        logf("shot: player %u (%s): one more shot of its burst at %.1f %.1f %.1f (%s; %u such shots so far)", id, rm.name.c_str(),
             at[0], at[1], at[2], haveLive ? "where it aims now" : "the SHOOT's point", g_burstCounts.submitted);
}

void burstStep(uint64_t now) {
    for (auto it = g_bursts.begin(); it != g_bursts.end();) {
        auto r = g_remotes.find(it->first);
        const bool live = g_cfg.shotSync && r != g_remotes.end() && r->second.spawned &&
                          r->second.ped == it->second.ped && ENTITY::DOES_ENTITY_EXIST(r->second.ped) &&
                          !ENTITY::IS_ENTITY_DEAD(r->second.ped);
        if (!live) {
            burstDrops(it->first, it->second.shots.size(), g_burstCounts.invalidated, "copy or sync no longer active");
            it = g_bursts.erase(it);
            continue;
        }
        const auto next = it->second.shots.step(now);
        burstDrops(it->first, next.expired, g_burstCounts.expired, "playback deadline");
        if (next.fire) {
            if (!g_cfg.shotVehicle && PED::IS_PED_IN_ANY_VEHICLE(r->second.ped, FALSE, FALSE, FALSE))
                burstDrops(it->first, 1, g_burstCounts.invalidated, "vehicle shots disabled");
            else
                burstShot(it->first, r->second, next.at, now);
        }
        if (!it->second.shots.size()) it = g_bursts.erase(it);
        else ++it;
    }
}

// ---- D4: a dead player's copy stays down --------------------------------------------------------------------------
// death_sync=1. drive() asks first: the copy of a dead player that is dead here gets no orders and is not put at its
// player's poses (it lies where it fell); the game's own death is left as it is.
bool holdDead(uint16_t id, Remote& rm) {
    return g_cfg.deathSync && id != kMirrorId && rm.kind == ENTITY_PLAYER && rm.spawned && rm.haveHealth && rm.dead &&
           ENTITY::IS_ENTITY_DEAD(rm.ped);
}

}  // namespace csync
