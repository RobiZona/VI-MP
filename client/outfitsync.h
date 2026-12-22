// What a player wears, the same in every game: we read our own ped's clothes (the game's outfit capture) once a
// second and send the list when it changes (NODE_OUTFIT, outfit.h); a copy of another player is dressed in theirs,
// one copy at a time, with the game's outfit commands and its own outfit request, then read back and dressed again
// while items are missing (outfit.h decides). A copy whose model is not its player's is not dressed.
// vimp.ini: outfit_sync=1 (default); 0: nothing read, sent or put on. outfit_body=1 (default): the copy's own body goes
// into the outfit first and only items that have a slot are put in (2: also only those the game says fit the body).
// outfit_allow=1 (default): before a copy is dressed, the body key of each of its items is added to the game's list of
// allowed bodies, which the title fills only for its two lead characters (ReVIved's A115: without it the game drops
// those items, and a copy wore 13 to 17 of its player's 33). Included by vimp.cpp inside its namespace, after
// weaponsync.h; log lines start "outfit:".
//
// Ported from ReVIved-MP (https://github.com/ReVIvedMP/ReVIved-MP, commit 60ea182), client/src/game/dedicated.rs
// (`read_outfit`, `Actor::stream_items`, `Actor::dress`, `release_outfit`, notes A77, A115 and A126),
// GPL-3.0-or-later, Copyright (c) the ReVIvedMP contributors; and from viper (https://github.com/viper-community/viper,
// commit e13baa4), crates/viper-rt/src/engine.rs (`outfit_items`, `outfit_request`) with the addresses, offsets and
// native hashes of crates/viper-layout/src/game.rs, GPL-3.0-or-later, Copyright (c) the viper contributors.
// Changed: written in C++ for VI:MP's client; natives are called by hash through ViceHook, the game's functions only
// after their first bytes match the dump, every call and read guarded; the list is not written into the outfit
// directly and the outfit's asset references are not used (see outfit.h); the copy must pass the ped guard and have
// its clothes part before it is captured or dressed (ReVIved's A126 crash). `outfit_allow` from the same file (A115),
// with longer first bytes checked (they also pin the list the add writes and its count).
// The body step (outfit_body) is ported from vimp (gecko-vimp, https://github.com/Geckomacabre/vimp, commit c4a47fe),
// crates/vimp-asi/src/look.rs (`Dresser`, Step::Create), GPL-3.0-or-later, Copyright (c) the vimp contributors.
// Changed: the fit test that gecko took out (it answers only for items already loaded) is kept as outfit_body=2 and is
// skipped when it would leave nothing.
// outfit_mode (vimp.ini): 0 pool (default), 1 metaped inventory dress (Kerosene), 2 auto — pool then metaped if partial.
// Shared people (npcsync.h, npc_outfit=1): their owner reads what each wears (`wears`) and sends it on the person's
// entity in the same nodes; their copies are dressed here the same way, after every player's copy that needs it.
// Their owner also sends the outfit assets the game dressed each from (`wearsRefs`, NODE_OUTFIT_REF, outfit.h); with
// npc_outfit_ref=1 a copy is dressed from the first of them the way the game dresses a new ped (`stepRefs`: stream the
// reference with the game's OutfitRef_Stream, wait until it is loaded, apply it), and the items are not put on after
// it (2: they are). A copy whose asset does not load in 15 s is dressed from the items. ReVIved-MP's A115 and its mode
// 3 (`preset_stream` and the dressing in dedicated.rs, commit 60ea182, GPL-3.0-or-later, Copyright (c) the ReVIvedMP
// contributors), with OutfitRef_Stream's address and first bytes from viper (crates/viper-layout/src/game.rs, commit
// 0983f67, GPL-3.0-or-later, Copyright (c) the viper contributors). Not done (ReVIved found it crashed the game):
// writing references into an outfit.
// Players (outfit_ref, the server's vimp_player_outfit_ref; 1 by default, 0 turns it off): we send the outfit assets our own ped was
// dressed from in the same node (one empty reference when it has none), and a player's copy is dressed from the first
// of them the same way before any item is put on. For players on people's models (SetPlayerModel), whose copies the
// item dressing leaves short of a third of their list. When that player's item list changes afterwards (they changed
// clothes), the items are put on as before. Compile-checked by reading only: not built, not tried in a game.
#pragma once
#include "outfit_metaped.h"

namespace osync {

// ---- the game's functions (addresses in game_scarlett_master.exe, checked 2026-12-11) ------------------------
// bool Outfit_Request(u32 outfit, i32 owner, Functor32* done, Functor32* failed): streams the outfit's items in. The
// script command wraps it in a script callback (it needs a script task); the game's own apply path passes zeros.
const GameFn kRequest = {
    0x27993D0, {0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0x98, 0x00, 0x00, 0x00, 0x89, 0xCE, 0x48, 0x8D}, "outfit request"};
const GameFn kLockEnter = {
    0x4B40, {0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x69, 0x1C, 0x48}, "lock enter"};
const GameFn kLockLeave = {
    0x4D9DAB0, {0x48, 0x8B, 0x01, 0xFF, 0x49, 0x10, 0x75, 0x2A, 0x49, 0xB8, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF}, "lock leave"};
// OutfitEntry* Outfit_Lookup(u32 outfit), under the outfit pool's lock.
const GameFn kLookup = {
    0x2772490, {0x0F, 0xB7, 0xC1, 0x3B, 0x05, 0x3B, 0x10, 0x13, 0x05, 0x73, 0x21, 0xC1, 0xE0, 0x07, 0x48, 0x8D}, "outfit lookup"};
// u8* OutfitRef_Stream(u8 outReq[12], const u8 ref[12], u8 owner, const u8 z16[16], const u8 done[32], const u8 failed[32]):
// streams the outfit asset behind a 12-byte reference and writes its request (the reference itself when taken).
const GameFn kRefStream = {
    0x7A0E80, {0x56, 0x57, 0x48, 0x83, 0xEC, 0x78, 0x4C, 0x89, 0xC8, 0x4C, 0x8B, 0x8C, 0x24, 0xB8, 0x00, 0x00}, "outfit asset stream"};
// In an outfit pool entry, beside the items: the capture's float, and the asset references (u32 count, pointer to
// count x 12 bytes) of the body entries the ped was dressed from (ReVIved's A115, fn 0x1AD8E10).
constexpr uint32_t kRefScale = 0x5C, kRefCount = 0x6C, kRefs = 0x70;
// `lea rcx, [rip+X]; call Lock_Enter` in an outfit function: X is the outfit pool's lock (+0x7895AB8).
constexpr uint32_t kLockRead = 0x27724C7, kLock = 0x7895AB8;
constexpr uint8_t kLockReadHead[7] = {0x48, 0x8D, 0x0D, 0xEA, 0x35, 0x12, 0x05};
constexpr uint32_t kItemCount = 76, kItems = 80, kMaxItems = 255;
constexpr int32_t kOwnerScript = 6;

// The outfit natives (viper-layout's command table: each handler's hash and the dump's handler head match).
constexpr uint64_t kCreate = 0xF3C87E2F9F2FF6B1ull;     // () -> u32 outfit (low half 0xFFFF: none free)
constexpr uint64_t kRelease = 0x8D7FC24751107432ull;    // (u32 outfit)
constexpr uint64_t kCapture = 0xB50C7619AE6B8700ull;    // (ped, u32 outfit) -> bool: everything the ped wears now
constexpr uint64_t kAddItem = 0x702229C7017811F7ull;    // (u32 outfit, u64 hash | variant << 32) -> bool
constexpr uint64_t kRequestId = 0xAFA09F8BEEEE7FB7ull;  // (u32 outfit) -> 12 bytes in 2 cells
constexpr uint64_t kIsLoaded = 0xFCB8DFE9665755DBull;   // (12-byte request in 2 cells) -> bool
constexpr uint64_t kApply = 0x33E80177B03DA5B6ull;      // (ped, 12-byte request in 2 cells, bool false) -> bool
constexpr int kClothesPart = 5;                         // kPedParts[5] in animsync.h: the ped's clothing component
// The body step (outfit_body; gecko's look.rs, as the game's shower script dresses a ped).
constexpr uint64_t kBody = 0xC4A66B60B1AB2291ull;  // (ped, u32 outfit) -> bool: the ped's own body, no clothes, into it
constexpr uint64_t kSlot = 0xDD880D8F2B9452E2ull;  // (u32 item) -> u32: the item's slot (0: none)
constexpr uint64_t kFits = 0x8822848B713C385Eull;  // (ped, u32 item) -> bool: fits the ped's body (loaded items only)

// outfit_allow (ReVIved's A115). An item with an owner-specific variant has an "owner body" property: the lookup gives
// its entry (the body key at +8), and both the add-item command and the outfit request drop the item unless that key
// is on the game's list (count +0x78A94DC, array +0x78A94E0), which the title fills for its two lead characters only.
// void* ItemBody_Find(u32 hash, u32 variant, u32 0), 17 bytes checked.
constexpr uint32_t kItemBody = 0x3E49960;
constexpr uint8_t kItemBodyHead[17] = {0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x89, 0xD6, 0x89, 0xCA, 0x44, 0x89, 0xC3, 0x44, 0x89, 0xC1};
// void Bodies_Add(u64 key): the title's own add (no duplicates); its first 24 bytes read the array and the count.
constexpr uint32_t kBodiesAdd = 0x2776A40, kBodiesCount = 0x78A94DC;
constexpr uint8_t kBodiesAddHead[24] = {0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48,
                                        0x8B, 0x05, 0x8E, 0x2A, 0x13, 0x05, 0x8B, 0x15, 0x84, 0x2A, 0x13, 0x05};

int g_on = -1;  // -1 not checked, 0 off, 1 on
bool g_allow = false;
std::unordered_set<uint64_t> g_allowSeen;  // items whose body was looked up already
int g_bodiesAdded = 0;
int g_body = 0;  // the body step: 0 off, 1 body and slots, 2 also the fit test
uintptr_t g_base = 0;
wsync::RateLog g_rate;
int g_fallbacks = 0;  // npc_outfit_fallback: copies dressed back in their own clothes

// Ours: what we last read and sent.
outfit::List g_mine;
uint32_t g_mineFold = 0, g_sentFold = 0;
bool g_haveMine = false;
uint64_t g_lastRead = 0;
int g_readFails = 0;
std::vector<uint8_t> g_mineRefsSent;  // outfit_ref: our asset references as last sent (empty: none sent yet)
// For GetPlayerOutfit (scripts.h): our clothes as last read.
const outfit::List& mine() { return g_mine; }

// The pieces an outfit left off (outfit::leftOff), put on one at a time once each is loaded: ours after
// SetPlayerOutfit, a copy's after its dressing, so the others see the same beard, makeup and head. The next outfit
// applied takes them off again, and its own check starts over.
struct Loose {
    struct Piece {
        uint32_t hash = 0;
        alignas(16) uint8_t key[16]{};
        uint64_t retry = 0;
        bool asked = false;
    };
    Ped owner{};
    std::vector<Piece> pieces;
    uint64_t started = 0;
    size_t total = 0, on = 0;
    void clear() {
        pieces.clear();
        total = on = 0;
    }
};

// Each copy: its player's list, and the dressing.
struct Copy {
    outfit::Assembler parts;
    outfit::List list;      // its player's, whole
    uint32_t fold = 0;      // of `list` (0: none yet)
    Ped ped;                // the copy it is for
    uint64_t pedSince = 0;  // when we first saw that ped
    uint32_t dressedFold = 0;  // the list it was last dressed from (done or given up)
    uint64_t modelSaid = 0;    // the copy's model we said is not its player's
    // The dressing under way (only one copy at a time has one).
    bool busy = false;
    outfit::Dress job;
    uint32_t jobFold = 0;
    uint32_t handle = 0;
    bool holding = false;
    uint64_t req[2] = {0, 0};
    int refused = 0;
    std::vector<uint32_t> refusedHashes;
    // npc_outfit_fallback: a person's copy left missing much of its list (12-12 test of 0.2.8-beta.4: 11 of 23 items,
    // seen without clothes) is dressed back in what it wore before we dressed it.
    outfit::List own;
    bool ownRead = false, ownTried = false, useOwn = false;  // for the "differs" line (a person's copy looked unlike it, 12-12)
    outfit::List put;  // the items put into the outfit (all of the list without the body step)
    int left = 0;      // items left off by the body step
    bool metapedPath = false;  // dress through ometa::dressPed instead of the outfit pool
    bool metapedTried = false; // auto mode: already tried metaped after a partial pool dress
    // npc_outfit_ref: a person's copy dressed from its original's outfit asset (`stepRefs`).
    outfit::Refs refs;          // as its owner sent them
    enum RefState : uint8_t { REF_NONE, REF_STREAMING, REF_APPLIED, REF_FAILED } refState = REF_NONE;
    outfit::AssetRef refUsed;   // the reference streamed or applied
    uint64_t refReq[2] = {0, 0};
    uint64_t refSince = 0;
    uint32_t refFold = 0;       // a player's copy: the item list that went with the asset applied (0: none seen yet)
    uint64_t refAppliedAt = 0;  // when the asset was applied
    Loose loose;  // a player's copy: what its outfit left off
};
std::map<uint16_t, Copy> g_copies;
uint16_t g_active = 0;  // the copy being dressed (0: none)
bool g_activeSet = false;
uint16_t g_nextFrom = 0;
int g_dressed = 0, g_partial = 0, g_failed = 0;

bool on() {
    if (g_on >= 0) return g_on == 1;
    g_on = 0;
    if (!g_cfg.outfitSync) {
        logf("outfit: off: outfit_sync=0");
        return false;
    }
    g_base = reinterpret_cast<uintptr_t>(getGameBase());
    if (!g_base) {
        logf("outfit: off: no game image");
        return false;
    }
    for (const GameFn* f : {&kRequest, &kLockEnter, &kLockLeave, &kLookup, &kObjectFromRef, &kPedParts[kClothesPart]})
        if (!headMatches(g_base, *f)) {
            logf("outfit: off: the %s at +0x%X is not what the dump has (%s)", f->what, f->rva, headText(g_base, f->rva).c_str());
            return false;
        }
    uint8_t head[7] = {};
    if (!readBytes(g_base + kLockRead, head, 7) || std::memcmp(head, kLockReadHead, 7) != 0) {
        logf("outfit: off: the read of the outfit lock at +0x%X is not what the dump has (%s)", kLockRead, headText(g_base, kLockRead).c_str());
        return false;
    }
    for (uint64_t n : {kCreate, kRelease, kCapture, kAddItem, kRequestId, kIsLoaded, kApply})
        if (!nativeExists(n)) {
            logf("outfit: off: native 0x%016llX is not in this game", (unsigned long long)n);
            return false;
        }
    g_on = 1;
    logf("outfit: on (node %u; 5 functions match the dump, 7 natives found; ours read once a second, copies dressed one at "
         "a time: up to %d passes, %d attempts, kept %llu s)",
         outfit::NODE_OUTFIT, outfit::Dress::kPasses, outfit::Dress::kAttempts, (unsigned long long)(outfit::Dress::kKeep / 1000));
    g_body = g_cfg.outfitBody;
    for (uint64_t n : {kBody, kSlot, kFits}) {
        if (!g_body || (n == kFits && g_body < 2) || nativeExists(n)) continue;
        logf("outfit: native 0x%016llX is not in this game: %s", (unsigned long long)n,
             n == kFits ? "no fit test (outfit_body=1)" : "body step off, every item put in");
        g_body = n == kFits ? 1 : 0;
    }
    g_allow = false;
    if (!g_cfg.outfitAllow) {
        logf("outfit: allowed bodies off (outfit_allow=0)");
    } else {
        uint8_t a[17] = {}, b[24] = {};
        if (!readBytes(g_base + kItemBody, a, sizeof a) || std::memcmp(a, kItemBodyHead, sizeof a) != 0)
            logf("outfit: allowed bodies off: the item body lookup at +0x%X is not what the dump has (%s)", kItemBody, headText(g_base, kItemBody).c_str());
        else if (!readBytes(g_base + kBodiesAdd, b, sizeof b) || std::memcmp(b, kBodiesAddHead, sizeof b) != 0)
            logf("outfit: allowed bodies off: the body list add at +0x%X is not what the dump has (%s)", kBodiesAdd, headText(g_base, kBodiesAdd).c_str());
        else {
            g_allow = true;
            uint32_t n = 0;
            readU32(g_base + kBodiesCount, n);
            logf("outfit: allowed bodies on (2 functions match the dump; %u bodies in the game's list now)", n);
        }
    }
    if (!g_body) logf("outfit: body step off%s", g_cfg.outfitBody ? "" : " (outfit_body=0)");
    else logf("outfit: body step on: the copy's body first, then only items with a slot%s", g_body == 2 ? " that fit it" : "");
    if (g_cfg.outfitMode == 1 || g_cfg.outfitMode == 2) (void)ometa::ready();
    logf("outfit: mode %s (outfit_mode=%d)", g_cfg.outfitMode == 1 ? "metaped" : g_cfg.outfitMode == 2 ? "auto" : "pool", g_cfg.outfitMode);
    return true;
}

// ---- guarded natives and calls ----------------------------------------------------------------------------
struct Cells { uint64_t a, b; };

bool nCreate(uint32_t& h) {
    __try { h = vh::invoke<uint32_t>(kCreate); } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
    return (h & 0xFFFF) != 0xFFFF;
}
void nRelease(uint32_t h) {
    __try { vh::invoke<void>(kRelease, h); } __except (EXCEPTION_EXECUTE_HANDLER) {}
}
bool nCapture(Ped p, uint32_t h) {
    __try { return vh::invoke<bool>(kCapture, p, h); } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool nAddItem(uint32_t h, uint64_t key) {
    __try { return vh::invoke<bool>(kAddItem, h, key); } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool nRequestId(uint32_t h, uint64_t out[2]) {
    Cells c{};
    __try { c = vh::invoke<Cells>(kRequestId, h); } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
    out[0] = c.a;
    out[1] = c.b & 0xFFFFFFFFull;
    return true;
}
bool nIsLoaded(const uint64_t r[2]) {
    __try { return vh::invoke<bool>(kIsLoaded, r[0], r[1]); } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool nBody(Ped p, uint32_t h) {
    __try { return vh::invoke<bool>(kBody, p, h); } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
uint32_t nSlot(uint32_t item) {
    __try { return vh::invoke<uint32_t>(kSlot, item); } __except (EXCEPTION_EXECUTE_HANDLER) { return 0; }
}
bool nFits(Ped p, uint32_t item) {
    __try { return vh::invoke<bool>(kFits, p, item); } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool nApply(Ped p, const uint64_t r[2]) {
    __try { return vh::invoke<bool>(kApply, p, r[0], r[1], false); } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool request(uint32_t h) {
    alignas(16) uint64_t done[4] = {0, 0, 0, 0}, failed[4] = {0, 0, 0, 0};
    __try {
        using Fn = bool (*)(uint32_t, int32_t, const uint64_t*, const uint64_t*);
        return reinterpret_cast<Fn>(g_base + kRequest.rva)(h, kOwnerScript, done, failed);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}
bool lockCall(uint32_t rva) {
    __try {
        reinterpret_cast<void (*)(uintptr_t)>(g_base + rva)(g_base + kLock);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}
uint64_t lookup(uint32_t h) {
    __try { return reinterpret_cast<uint64_t (*)(uint32_t)>(g_base + kLookup.rva)(h); } __except (EXCEPTION_EXECUTE_HANDLER) { return 0; }
}

// The items of outfit `h` (false: stale handle, or not readable). Read under the outfit pool's lock; every read is
// guarded on its own, so the lock is always left.
bool items(uint32_t h, outfit::List& out) {
    out.clear();
    if (!lockCall(kLockEnter.rva)) return false;
    uint64_t e = lookup(h), p = 0;
    uint32_t n = 0;
    bool ok = e && readU32(static_cast<uintptr_t>(e) + kItemCount, n) && readU64(static_cast<uintptr_t>(e) + kItems, p);
    if (ok && n && plausiblePtr(p)) {
        n = std::min(n, kMaxItems);
        for (uint32_t i = 0; i < n && ok; ++i) {
            outfit::Item it;
            ok = readU32(static_cast<uintptr_t>(p) + 8 * i, it.hash) && readU32(static_cast<uintptr_t>(p) + 8 * i + 4, it.variant);
            if (ok) out.push_back(it);
        }
    }
    lockCall(kLockLeave.rva);
    return ok;
}

// The ped has its clothing component (the capture reads it unchecked: ReVIved's A126).
bool hasClothes(Ped p) {
    uint32_t id = pedId(p);
    return id && (id & 0x3E0000) == 0x60000 && pedPart(g_base, kClothesPart, id) != 0;
}

// What `p` wears now: captured into an outfit of its own, read, released. false: not read.
bool wears(Ped p, outfit::List& out) {
    if (!hasClothes(p)) return false;
    uint32_t h = 0;
    if (!nCreate(h)) return false;
    bool ok = nCapture(p, h) && items(h, out);
    nRelease(h);
    return ok;
}

// The asset references of outfit `h` (false: not readable). Under the outfit pool's lock, every read guarded.
// Resource snapshots require a complete read, unlike the bounded wire baseline.
bool entryRefs(uint32_t h, outfit::Refs& out, bool exact = false) {
    out = {};
    if (!lockCall(kLockEnter.rva)) return false;
    uint64_t e = lookup(h), p = 0;
    uint32_t n = 0, scale = 0;
    bool ok = e && readU32(static_cast<uintptr_t>(e) + kRefCount, n) && readU64(static_cast<uintptr_t>(e) + kRefs, p) &&
              readU32(static_cast<uintptr_t>(e) + kRefScale, scale);
    if (ok) std::memcpy(&out.scale, &scale, 4);
    const bool validPtr = p > 0x10000 && p < 0x7FFFFFFFFFFFull;
    if (exact && (n > static_cast<uint32_t>(outfit::kMaxRefs) || (n && !validPtr))) ok = false;
    if (ok && n && validPtr) {
        n = std::min<uint32_t>(n, outfit::kMaxRefs);
        for (uint32_t i = 0; i < n && ok; ++i) {
            outfit::AssetRef a;
            ok = readU32(static_cast<uintptr_t>(p) + 12 * i, a.w[0]) && readU32(static_cast<uintptr_t>(p) + 12 * i + 4, a.w[1]) &&
                 readU32(static_cast<uintptr_t>(p) + 12 * i + 8, a.w[2]);
            if (ok) out.refs.push_back(a);
        }
    }
    const bool released = lockCall(kLockLeave.rva);
    return ok && (!exact || released);
}

// What `p` wears now and the assets it was dressed from, from one capture. false: not read.
bool wearsRefs(Ped p, outfit::List& out, outfit::Refs& refs) {
    refs = {};
    if (!hasClothes(p)) return false;
    uint32_t h = 0;
    if (!nCreate(h)) return false;
    bool ok = nCapture(p, h) && items(h, out);
    if (ok) entryRefs(h, refs);
    nRelease(h);
    return ok;
}

// Read only the local player's references, without queuing outfit sync or mutating the ped.
bool captureRefs(Ped p, outfit::Refs& refs) {
    uint32_t h = 0;
    if (!nCreate(h)) return false;
    const bool ok = nCapture(p, h) && entryRefs(h, refs, true);
    nRelease(h);
    return ok;
}

// OutfitRef_Stream is what the dump has there (checked once).
int g_refStream = -1;
bool refStreamOk() {
    if (g_refStream < 0) {
        g_refStream = headMatches(g_base, kRefStream) ? 1 : 0;
        if (!g_refStream)
            logf("outfit: assets off: the %s at +0x%X is not what the dump has (%s)", kRefStream.what, kRefStream.rva,
                 headText(g_base, kRefStream.rva).c_str());
    }
    return g_refStream == 1;
}

// Starts streaming the asset behind `r`, as the game's script outfit request does for its own reference (owner 6, the
// scripts'; zero functors). `req`: the request to poll and apply. false: the game did not take it.
bool streamRef(const outfit::AssetRef& r, uint64_t req[2]) {
    if (!refStreamOk()) return false;
    alignas(16) uint8_t out[16] = {}, z16[16] = {};
    alignas(16) uint64_t done[4] = {0, 0, 0, 0}, failed[4] = {0, 0, 0, 0};
    alignas(16) uint8_t ref[16] = {};
    std::memcpy(ref, r.w, 12);
    __try {
        using Fn = uint8_t* (*)(uint8_t*, const uint8_t*, uint8_t, const uint8_t*, const uint64_t*, const uint64_t*);
        reinterpret_cast<Fn>(g_base + kRefStream.rva)(out, ref, static_cast<uint8_t>(kOwnerScript), z16, done, failed);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
    uint32_t w[3];
    std::memcpy(w, out, 12);
    if (!w[0] && !w[1] && !w[2]) return false;
    req[0] = static_cast<uint64_t>(w[0]) | (static_cast<uint64_t>(w[1]) << 32);
    req[1] = w[2];
    return true;
}

std::string text(const outfit::List& l, size_t max = 12) {
    std::string s;
    char b[32];
    for (size_t i = 0; i < l.size() && i < max; ++i) {
        std::snprintf(b, sizeof b, "%s%08X:%u", i ? " " : "", l[i].hash, l[i].variant);
        s += b;
    }
    if (l.size() > max) s += " ...";
    return s;
}

// ---- ours --------------------------------------------------------------------------------------------------
void sendMine() {
    auto parts = outfit::pack(g_mine);
    for (size_t i = 0; i < parts.size(); ++i)
        pushNode(static_cast<uint16_t>(g_myId), static_cast<uint8_t>(outfit::NODE_OUTFIT + i), parts[i]);
    g_sentFold = g_mineFold;
}

void readMine(Ped me, uint64_t now) {
    if (now - g_lastRead < 1000) return;
    g_lastRead = now;
    outfit::List l;
    outfit::Refs refs;
    const bool withRefs = g_cfg.outfitRef != 0;
    if (!(withRefs ? wearsRefs(me, l, refs) : wears(me, l))) {
        if (++g_readFails == 1 || g_readFails % 60 == 0)
            logf("outfit: our own clothes could not be read (%d times so far)", g_readFails);
        return;
    }
    // outfit_ref: the assets our ped was dressed from, when they change. A ped with none (or after a model with some)
    // sends one empty reference, which no game takes for an asset: its copies go back to the items.
    if (withRefs && g_myId >= 0) {
        refs = outfit::keepPlausible(refs);
        const bool none = refs.empty();
        if (none) refs.refs.push_back(outfit::AssetRef{});
        std::vector<uint8_t> d = outfit::packRefs(refs);
        if (d != g_mineRefsSent && !(none && g_mineRefsSent.empty())) {
            pushNode(static_cast<uint16_t>(g_myId), outfit::NODE_OUTFIT_REF, d);
            if (g_rate.ok(now, "outfit:")) {
                if (none) logf("outfit: our ped has no outfit asset now: told the others");
                else logf("outfit: sent our outfit asset %08X.%08X.%08X (%zu in all)", refs.refs[0].w[0], refs.refs[0].w[1], refs.refs[0].w[2], refs.refs.size());
            }
            g_mineRefsSent = std::move(d);
        }
    }
    if (l.size() > static_cast<size_t>(outfit::kMax)) l.resize(outfit::kMax);
    uint32_t f = outfit::fold(l);
    if (!g_haveMine || f != g_mineFold) {
        if (g_rate.ok(now, "outfit:"))
            logf("outfit: we wear %zu items now: %s", l.size(), text(l).c_str());
        g_mine = l;
        g_mineFold = f;
        g_haveMine = true;
    }
    if (g_myId >= 0 && g_sentFold != g_mineFold) {
        sendMine();
        if (g_rate.ok(now, "outfit:")) logf("outfit: sent our %zu items (%zu nodes)", g_mine.size(), outfit::pack(g_mine).size());
    }
}

// ---- copies ------------------------------------------------------------------------------------------------
void onNode(uint16_t net, uint8_t node, const std::vector<uint8_t>& d) {
    if (g_on == 0) return;
    Copy& c = g_copies[net];
    outfit::List l;
    if (!c.parts.feed(node, d, l)) return;
    c.list = l;
    c.fold = outfit::fold(l);
    c.useOwn = c.ownTried = false;  // a new list: tried as it is first
    // A list within 5 s of its asset being applied is that same outfit still settling on its player's ped (items
    // stream in there too), not a change of clothes: the asset stands for it (refsDress).
    if (c.refState == Copy::REF_APPLIED && nowMs() - c.refAppliedAt < 5000) c.refFold = c.fold;
    auto f = g_remotes.find(net);
    bool person = f != g_remotes.end() && f->second.kind == ENTITY_PED;
    if (g_rate.ok(nowMs(), "outfit:"))
        logf("outfit: %s %u (%s) wears %zu items: %s", person ? "person" : "player", net,
             f != g_remotes.end() ? f->second.name.c_str() : "?", l.size(), text(l).c_str());
}

void onRefsNode(uint16_t net, const std::vector<uint8_t>& d) {
    if (g_on == 0) return;
    outfit::Refs r;
    if (!outfit::readRefs(d, r)) return;
    Copy& c = g_copies[net];
    if (r == c.refs) return;
    c.refs = r;
    // Another asset than the one applied or under way: dressed again from it.
    if (c.refState != Copy::REF_NONE && (c.refs.empty() || c.refs.refs[0] != c.refUsed)) {
        c.refState = Copy::REF_NONE;
        c.refFold = 0;
    }
}

int g_refsApplied = 0, g_refsFailed = 0, g_refsStreaming = 0;

// npc_outfit_ref: the copies of shared people whose owner sent an asset reference, a few at a time: stream the first
// reference, wait until it is loaded (15 s at most), apply it. Apart from the item dressing (one copy at a time), as
// streaming takes the game a moment for each.
// Which way a copy of that kind is dressed from its asset: 0 not, 1 the asset alone, 2 the asset then the items.
// Shared people: npc_outfit_ref; players: outfit_ref.
int refMode(uint8_t kind) {
    if (kind == ENTITY_PED) return g_cfg.npcOutfit ? g_cfg.npcOutfitRef : 0;
    if (kind == ENTITY_PLAYER) return g_cfg.outfitRef;
    return 0;
}

void stepRefs(uint64_t now) {
    if (!refMode(ENTITY_PED) && !refMode(ENTITY_PLAYER)) return;
    if (!refStreamOk()) return;
    constexpr int kAtOnce = 4;
    constexpr uint64_t kGiveUp = 15000;
    g_refsStreaming = 0;
    for (auto& [id, c] : g_copies)
        if (c.refState == Copy::REF_STREAMING) ++g_refsStreaming;
    for (auto& [id, c] : g_copies) {
        auto r = g_remotes.find(id);
        if (r == g_remotes.end() || id == kMirrorId || !r->second.spawned || !c.ped.valid()) continue;
        Remote& rm = r->second;
        const int mode = refMode(rm.kind);
        if (!mode) continue;
        const char* who = rm.kind == ENTITY_PED ? "person" : "player";
        if (c.refs.empty() || !c.refs.refs[0].plausible()) continue;
        if (c.refState == Copy::REF_NONE) {
            if (g_refsStreaming >= kAtOnce || now - c.pedSince < 1000 || c.busy) continue;
            if (!rm.model || rm.spawnedModel != rm.model || !pedOrdersOk(rm.ped) || !hasClothes(rm.ped)) continue;
            c.refUsed = c.refs.refs[0];
            c.refSince = now;
            if (streamRef(c.refUsed, c.refReq)) {
                c.refState = Copy::REF_STREAMING;
                ++g_refsStreaming;
            } else {
                c.refState = Copy::REF_FAILED;
                ++g_refsFailed;
                if (g_rate.ok(now, "outfit:")) logf("outfit: %s %u: the game did not take its outfit asset %08X.%08X.%08X: dressed from the items", who, id, c.refUsed.w[0], c.refUsed.w[1], c.refUsed.w[2]);
            }
            continue;
        }
        if (c.refState != Copy::REF_STREAMING) continue;
        if (!pedOrdersOk(rm.ped) || !hasClothes(rm.ped)) continue;
        if (nIsLoaded(c.refReq)) {
            bool ok = nApply(rm.ped, c.refReq);
            c.refState = ok ? Copy::REF_APPLIED : Copy::REF_FAILED;
            --g_refsStreaming;
            ++(ok ? g_refsApplied : g_refsFailed);
            // The asset alone (1): the items are not put on after it (ReVIved: they made 7 of 18 copies exact where the
            // asset alone made 22 of 23). With 2 they are.
            if (ok && mode == 1 && c.fold) c.dressedFold = c.fold;
            if (ok) {
                c.refFold = c.fold;  // a player's copy: the list that goes with this asset (0: not here yet)
                c.refAppliedAt = now;
            }
            if (g_rate.ok(now, "outfit:"))
                logf("outfit: %s %u: %s its outfit asset %08X.%08X.%08X after %llu ms (%d applied, %d not, so far)", who, id,
                     ok ? "dressed from" : "the game refused", c.refUsed.w[0], c.refUsed.w[1], c.refUsed.w[2],
                     (unsigned long long)(now - c.refSince), g_refsApplied, g_refsFailed);
        } else if (now - c.refSince > kGiveUp) {
            c.refState = Copy::REF_FAILED;
            --g_refsStreaming;
            ++g_refsFailed;
            if (g_rate.ok(now, "outfit:")) logf("outfit: %s %u: its outfit asset did not load in %llu s: dressed from the items", who, id, (unsigned long long)(kGiveUp / 1000));
        }
    }
}

// A person's copy that its asset dresses (npc_outfit_ref): no item dressing before the asset is applied or given up
// (it would be undone), nor after it with npc_outfit_ref=1.
// A player's copy (outfit_ref=1): the asset stands for the item list that came with it. A list that changes after
// that is its player changing clothes, which the asset does not know: the items are put on then, as without outfit_ref.
bool refsDress(Copy& c, uint8_t kind) {
    const int mode = refMode(kind);
    if (!mode || g_refStream != 1) return false;
    switch (c.refState) {
    case Copy::REF_NONE: return !c.refs.empty() && c.refs.refs[0].plausible();
    case Copy::REF_STREAMING: return true;
    case Copy::REF_APPLIED:
        if (mode != 1) return false;
        if (kind != ENTITY_PLAYER) return true;
        if (!c.refFold) c.refFold = c.fold;  // the list arrived after the asset was applied: it is that outfit's
        return c.refFold == c.fold;
    default: return false;
    }
}

void releaseJob(Copy& c) {
    if (c.holding) nRelease(c.handle);
    c.holding = false;
    c.handle = 0;
}

void cancel(uint16_t id, Copy& c, const char* why, uint64_t now) {
    if (!c.busy) return;
    releaseJob(c);
    c.busy = false;
    if (g_activeSet && g_active == id) g_activeSet = false;
    if (g_rate.ok(now, "outfit:")) logf("outfit: player %u: dressing stopped (%s)", id, why);
}

void forgetCopy(uint16_t net, uint64_t now) {
    auto it = g_copies.find(net);
    if (it == g_copies.end()) return;
    cancel(net, it->second, "its player left", now);
    g_copies.erase(it);
}

void forgetAll() {
    for (auto& [id, c] : g_copies) releaseJob(c);
    g_copies.clear();
    g_activeSet = false;
}

// A session ends (a new one starts): copies and what the server has of ours start over.
// outfit_mode changed while playing (the settings menu): MetaPed is looked up if the new mode uses it, and every
// copy not being dressed now is dressed again the new way.
void modeChanged() {
    if (g_cfg.outfitMode == 1 || g_cfg.outfitMode == 2) (void)ometa::ready();
    int n = 0;
    for (auto& [id, c] : g_copies)
        if (!c.busy) { c.dressedFold = 0; c.metapedTried = false; ++n; }
    logf("outfit: mode %s (outfit_mode=%d, from the settings menu): %d copies dressed again",
         g_cfg.outfitMode == 1 ? "metaped" : g_cfg.outfitMode == 2 ? "auto" : "pool", g_cfg.outfitMode, n);
}

bool wearLocalPiece(Ped p, const uint8_t* key);  // below

void startLoose(Loose& l, Ped p, outfit::List want, outfit::List worn, uint64_t now) {
    l.clear();
    if (!g_body || !ometa::pieceReady() || !nativeExists(ometa::kWearNative)) return;
    for (outfit::Item& it : want) it.cat = nSlot(it.hash);
    for (outfit::Item& it : worn) it.cat = nSlot(it.hash);
    for (const outfit::Item& it : outfit::leftOff(want, worn)) {
        Loose::Piece piece;
        piece.hash = it.hash;
        if (ometa::anyPieceKey(p, it.hash, outfit::piecePack(it.variant), it.cat != 0, piece.key)) l.pieces.push_back(piece);
    }
    l.owner = p;
    l.started = now;
    l.total = l.pieces.size();
}

void stepLoose(Loose& l, Ped p, const std::string& who, uint64_t now) {
    if (l.pieces.empty()) return;
    if (!p.valid() || p.a != l.owner.a || p.b != l.owner.b || !hasClothes(p)) return l.clear();
    std::string left;
    const bool late = outfit::pieceExpired(l.started, now);
    for (size_t i = l.pieces.size(); i-- > 0;) {
        Loose::Piece& x = l.pieces[i];
        bool drop = late;
        if (!drop && !ometa::pieceResident(x.key)) {
            if (!x.asked) drop = !ometa::pieceRequest(x.key);
            x.asked = true;
            if (!drop) continue;
        } else if (!drop) {
            if (now < x.retry) continue;
            if (wearLocalPiece(p, x.key)) {
                ++l.on;
                l.pieces.erase(l.pieces.begin() + static_cast<ptrdiff_t>(i));
                continue;
            }
            if (!x.retry) {
                x.retry = now + 600;
                continue;
            }
            drop = true;
        }
        char b[12];
        snprintf(b, sizeof b, " %08X", x.hash);
        left += b;
        l.pieces.erase(l.pieces.begin() + static_cast<ptrdiff_t>(i));
    }
    if (!left.empty()) logf("outfit: %s: pieces that would not go on:%s", who.c_str(), left.c_str());
    if (l.pieces.empty()) logf("outfit: %s: %zu of %zu pieces the outfit left off put on one by one", who.c_str(), l.on, l.total);
}

// Only one local edit may be in flight. Never rebuild the player's outfit.
struct LocalPiece {
    Ped owner{};
    alignas(16) uint8_t key[16]{};
    uint64_t started = 0, retry = 0;
    bool active = false;
} g_localPiece;

bool removeLocalPiece(Ped p, uint32_t item) {
    __try {
        vh::invoke<void>(ometa::kTakeOffNative, p, item);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

bool wearLocalPiece(Ped p, const uint8_t* key) {
    uint64_t lo = 0, hi = 0;
    memcpy(&lo, key, 8);
    memcpy(&hi, key + 8, 4);
    __try {
        return vh::invoke<bool>(ometa::kWearNative, p, lo, hi, true);
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

const char* changeLocalPiece(Ped me, uint32_t hash, uint32_t variant, bool remove, uint32_t expectedCategory = 0) {
    if (!on() || !g_body || !me.valid() || !hasClothes(me) || !ometa::pieceReady() ||
        !nativeExists(ometa::kWearNative) || !nativeExists(ometa::kTakeOffNative)) return "not available";
    if (g_localPiece.active) return "busy";
    if (remove) {
        outfit::List worn;
        if (!wears(me, worn)) return "capture failed";
        if (expectedCategory) {
            for (auto& it : worn) it.cat = nSlot(it.hash);
            if (!outfit::exactWornPiece(worn, {hash, variant, expectedCategory})) return "garment changed";
            return removeLocalPiece(me, hash) ? nullptr : "remove failed";
        }
        unsigned matches = 0;
        for (const auto& item : worn) if (item.hash == hash) ++matches;
        if (matches != 1) return "expected one worn item";
        return removeLocalPiece(me, hash) ? nullptr : "remove failed";
    }
    auto& job = g_localPiece;
    job = {};
    job.owner = me;
    // Not by the slot alone: the barber's beards and the makeup have none, and go on wherever the game builds their key.
    if (!ometa::anyPieceKey(me, hash, outfit::piecePack(variant), nSlot(hash) != 0, job.key)) return "unknown item";
    if (!ometa::pieceResident(job.key) && !ometa::pieceRequest(job.key)) return "load failed";
    job.started = GetTickCount64();
    job.active = true;
    return nullptr;
}

void stepLocalPiece(Ped me, uint64_t now) {
    auto& job = g_localPiece;
    if (!job.active) return;
    if (!me.valid() || me.a != job.owner.a || me.b != job.owner.b ||
        outfit::pieceExpired(job.started, now) || !hasClothes(me)) {
        job = {};
        return;
    }
    if (now < job.retry || !ometa::pieceResident(job.key)) return;
    if (!wearLocalPiece(me, job.key)) {
        if (!job.retry) {
            job.retry = now + 600;
            return;
        }
        logf("outfit piece: game declined the item");
    }
    job = {};
}

// SetPlayerOutfitRefs: our own ped dressed again from the asset it wore when the snapshot was taken, the way the copies
// are (stepRefs). One at a time; given up after 15 s, or when the body is another one by then.
struct LocalRefs {
    Ped owner{};
    outfit::AssetRef ref;
    uint64_t req[2] = {0, 0};
    uint64_t started = 0;
    int state = 0;  // 0 none asked yet, 1 loading, 2 done, -1 the last one failed
} g_localRefs;

bool dressingLocal();     // SetPlayerOutfit's dressing, below
void retireLocalDress();
void endLocalDress();

const char* wearLocalRefs(Ped me, const outfit::Refs& refs) {
    if (!on() || !me.valid() || !hasClothes(me) || !nativeExists(kIsLoaded) || !nativeExists(kApply) || !refStreamOk()) return "not available";
    if (refs.empty() || !refs.refs[0].plausible()) return "no outfit refs";
    if (g_localRefs.state == 1 || g_localPiece.active || dressingLocal()) return "busy";
    LocalRefs job;
    job.owner = me;
    job.ref = refs.refs[0];
    job.started = GetTickCount64();
    if (!streamRef(job.ref, job.req)) return "load failed";
    job.state = 1;
    retireLocalDress();
    g_localRefs = job;
    return nullptr;
}

void stepLocalRefs(Ped me, uint64_t now) {
    auto& job = g_localRefs;
    if (job.state != 1) return;
    const auto end = [&](bool ok, const char* what) {
        job.state = ok ? 2 : -1;
        logf("outfit: our own asset %08X.%08X.%08X: %s (%llu ms)", job.ref.w[0], job.ref.w[1], job.ref.w[2], what,
             (unsigned long long)outfit::since(job.started, now));
    };
    if (!me.valid() || me.a != job.owner.a || me.b != job.owner.b || !hasClothes(me)) return end(false, "the body is another one now");
    if (nIsLoaded(job.req)) {
        const bool ok = nApply(me, job.req);
        return end(ok, ok ? "put on" : "the game refused it");
    }
    if (outfit::refsExpired(job.started, now)) end(false, "did not load");
}

void reset() {
    g_localPiece = {};
    g_localRefs = {};
    endLocalDress();
    forgetAll();
    g_allowSeen.clear();  // the game keeps its list; its add skips what it has
    g_sentFold = 0;
    g_mineRefsSent.clear();
}

// The list a copy should wear (the mirror wears ours), or null.
const outfit::List* wanted(uint16_t id, Copy& c, uint32_t& fold) {
    if (id == kMirrorId) {
        if (!g_haveMine) return nullptr;
        fold = g_mineFold;
        return &g_mine;
    }
    if (!c.fold) return nullptr;
    fold = c.fold;
    return c.useOwn ? &c.own : &c.list;
}

uint64_t itemBody(uint32_t hash, uint32_t variant) {
    __try {
        return reinterpret_cast<uint64_t (*)(uint32_t, uint32_t, uint32_t)>(g_base + kItemBody)(hash, variant, 0);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}
bool addBody(uint64_t key) {
    __try {
        reinterpret_cast<void (*)(uint64_t)>(g_base + kBodiesAdd)(key);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// outfit_allow: the body key of each item of `l` not looked up before goes on the game's list, under the outfit
// pool's lock. Logged per player when it looked at new items. who: whose items, for the log ("player 3 (name)").
void allow(const std::string& who, const outfit::List& l, uint64_t now) {
    if (!g_allow) return;
    std::vector<outfit::Item> fresh;
    for (const outfit::Item& it : l)
        if (g_allowSeen.insert(it.key()).second) fresh.push_back(it);
    if (fresh.empty()) return;
    int carry = 0, added = 0, failed = 0;
    uint32_t n = 0;
    if (!lockCall(kLockEnter.rva)) return;
    for (const outfit::Item& it : fresh) {
        uint64_t e = itemBody(it.hash, it.variant), key = 0;
        if (e < 0x10000 || e > 0x7FFFFFFFFFFFull || !readU64(static_cast<uintptr_t>(e) + 8, key) || !key) continue;
        ++carry;
        uint32_t before = 0, after = 0;
        readU32(g_base + kBodiesCount, before);
        if (!addBody(key)) {
            ++failed;
            continue;
        }
        readU32(g_base + kBodiesCount, after);
        if (after != before) ++added;
    }
    readU32(g_base + kBodiesCount, n);
    lockCall(kLockLeave.rva);
    g_bodiesAdded += added;
    if (added || failed || g_rate.ok(now, "outfit:"))
        logf("outfit: %s: %zu new items, %d carry a body: %d bodies added to the game's list%s (%u in it, %d added "
             "so far)", who.c_str(), fresh.size(), carry, added, failed ? (", " + std::to_string(failed) + " adds failed").c_str() : "",
             n, g_bodiesAdded);
}

void allow(uint16_t id, const Remote& rm, const outfit::List& l, uint64_t now) {
    if (g_allow) allow("player " + std::to_string(id) + " (" + rm.name + ")", l, now);
}

// The items of `l` to put into the copy's outfit. Without the body step, all; with it, those that have a slot and, at
// outfit_body=2, fit the body (a fresh copy has none of its items loaded, so the game says none fits: then the fit test
// is skipped, as gecko found applying an empty look strips the ped).
void choose(Ped p, const outfit::List& l, outfit::List& put, int& left) {
    put.clear();
    left = 0;
    if (!g_body) {
        put = l;
        return;
    }
    for (const outfit::Item& it : l) {
        if (nSlot(it.hash)) put.push_back(it);
        else ++left;
    }
    if (g_body < 2) return;
    outfit::List fit;
    for (const outfit::Item& it : put)
        if (nFits(p, it.hash)) fit.push_back(it);
    if (fit.empty()) return;
    left += static_cast<int>(put.size() - fit.size());
    put.swap(fit);
}

// SetPlayerOutfit and SetPlayerOutfitItem: our own ped dressed the way the copies are (work): an outfit of the pool with
// the ped's own body, the items on top, requested and, once loaded, applied. A later pass puts on what had no slot
// before the pass before it loaded. Asked again meanwhile: the newer list is the one that counts.
struct LocalDress {
    Ped owner{};
    outfit::List list, put;
    outfit::Dress job{};
    uint32_t handle = 0;
    uint64_t req[2] = {0, 0};
    int refused = 0, left = 0;
    bool active = false, holding = false;
} g_localDress;
Loose g_localLoose;  // what the outfit that is on left off
std::vector<std::pair<uint32_t, uint64_t>> g_localWorn;  // outfits applied and replaced since: released later, as a copy's

// The dressing under way stops; an outfit that is on is kept for a while, as a copy's.
void retireLocalDress() {
    auto& d = g_localDress;
    g_localLoose.clear();
    if (d.holding) {
        if (d.job.phase == outfit::Dress::APPLIED) g_localWorn.emplace_back(d.handle, d.job.at);
        else nRelease(d.handle);
    }
    d = {};
}

void endLocalDress() {
    if (g_localDress.holding) nRelease(g_localDress.handle);
    for (const auto& w : g_localWorn) nRelease(w.first);
    g_localWorn.clear();
    g_localLoose.clear();
    g_localDress = {};
}

bool dressingLocal() { return g_localDress.active && !g_localDress.job.pass; }

const char* dressLocal(Ped me, const outfit::List& list, uint64_t now) {
    if (!on() || !g_body) return "not available";
    if (!me.valid() || !hasClothes(me)) return "no clothing component";
    if (g_localPiece.active || g_localRefs.state == 1) return "busy";
    retireLocalDress();
    LocalDress d;
    d.owner = me;
    d.list = list;
    for (outfit::Item& it : d.list) it.variant = outfit::poolVariant(it.variant);
    d.job = outfit::Dress(now);
    d.active = true;
    g_localDress = std::move(d);
    return nullptr;
}

void stepLocalDress(Ped me, uint64_t now) {
    for (size_t i = g_localWorn.size(); i-- > 0;)
        if (now - g_localWorn[i].second >= outfit::Dress::kKeep) {
            nRelease(g_localWorn[i].first);
            g_localWorn.erase(g_localWorn.begin() + static_cast<ptrdiff_t>(i));
        }
    auto& d = g_localDress;
    if (!d.active) return;
    const auto release = [&] {
        if (d.holding) nRelease(d.handle);
        d.holding = false;
    };
    if (!me.valid() || me.a != d.owner.a || me.b != d.owner.b || !hasClothes(me)) {
        release();
        d = {};
        logf("outfit: dressing us stopped: the body is another one now");
        return;
    }
    switch (d.job.next(now)) {
    case outfit::NOTHING: break;
    case outfit::BUILD: {
        choose(me, d.list, d.put, d.left);
        outfit::List worn;
        if (d.job.pass > 0 && wears(me, worn) && outfit::nothingToAdd(d.put, worn)) {
            d.job.keep();
            break;
        }
        const char* why = "the outfit could not be made or requested";
        uint32_t h = 0;
        bool ok = nCreate(h);
        if (ok) {
            d.handle = h;
            d.holding = true;
            d.refused = 0;
            if (!nBody(me, h)) {
                ok = false;
                why = "the game could not read our body";
            } else if (d.put.empty() && !d.list.empty()) {
                ok = false;  // applied empty, it would strip us
                why = "none of the items has a slot";
            } else {
                allow("us", d.put, now);
                for (const outfit::Item& it : d.put)
                    if (!nAddItem(h, it.key())) ++d.refused;
                ok = request(h);
            }
            if (!ok) release();
        }
        d.job.built(ok, now, why);
        break;
    }
    case outfit::POLL: d.job.polled(nRequestId(d.handle, d.req) && nIsLoaded(d.req)); break;
    case outfit::APPLY:
        g_localLoose.clear();
        d.job.applied(nApply(me, d.req), now);
        break;
    case outfit::VERIFY: {
        outfit::List worn;
        const bool read = wears(me, worn);
        d.job.verified(read ? outfit::missing(d.list, worn) : -1);
        if (read) startLoose(g_localLoose, me, d.list, worn, now);
        logf("outfit: us: pass %d: %d of %zu items not on (%d refused by the game, %d without a slot), wearing %zu", d.job.pass,
             d.job.last, d.list.size(), d.refused, d.left, worn.size());
        break;
    }
    case outfit::RELEASE:
        release();
        d.job.released(now);
        break;
    case outfit::DONE:
        if (!d.job.pass) logf("outfit: us: not dressed after %d attempts (%s)", d.job.attempts, d.job.why);
        d = {};
        break;
    }
}

// One step of the copy being dressed.
void work(uint16_t id, Remote& rm, Copy& c, uint64_t now) {
    if (!pedOrdersOk(rm.ped) || !hasClothes(rm.ped)) {
        cancel(id, c, "its ped cannot take orders or has no clothes part now", now);
        c.pedSince = now;  // settles again first
        return;
    }
    uint32_t fold = 0;
    const outfit::List* l = wanted(id, c, fold);
    if (!l) return;
    switch (c.job.next(now)) {
    case outfit::NOTHING:
        break;
    case outfit::BUILD: {
        if (rm.kind == ENTITY_PED && g_cfg.npcOutfitFallback && !c.ownRead && !c.useOwn) {
            outfit::List mine;
            if (wears(rm.ped, mine) && !mine.empty()) {
                c.own = mine;
                c.ownRead = true;
            }
        }
        // A later pass that would put on only what the copy wears already is not applied: it strips the copy
        // (outfit.h, nothingToAdd). The figures of the pass before stay for the summary line.
        if (c.job.pass > 0) {
            outfit::List put, worn;
            int left = 0;
            choose(rm.ped, *l, put, left);
            if (wears(rm.ped, worn) && outfit::nothingToAdd(put, worn)) {
                if (g_rate.ok(now, "outfit:"))
                    logf("outfit: player %u (%s): pass %d not applied: the copy wears all %zu items it would put on (%d more have no slot): it "
                         "stays as pass %d left it",
                         id, rm.name.c_str(), c.job.pass + 1, put.size(), left, c.job.pass);
                c.job.keep();
                break;
            }
        }
        c.refused = 0;
        c.refusedHashes.clear();
        c.left = 0;
        c.put.clear();
        const char* why = "the outfit could not be made or requested";
        if (c.metapedPath && ometa::g_on == 1) {
            choose(rm.ped, *l, c.put, c.left);
            if (c.put.empty() && !l->empty()) {
                c.job.built(false, now, "none of its items has a slot");
                break;
            }
            allow(id, rm, c.put, now);
            const char* mwhy = nullptr;
            const bool ok = ometa::dressPed(rm.ped, c.put, &mwhy);
            c.job.built(ok, now, mwhy ? mwhy : why);
            if (ok) {
                c.job.phase = outfit::Dress::APPLIED;
                c.job.at = now;
                c.job.pass = 1;
                c.job.checked = false;
            }
            if (g_rate.ok(now, "outfit:"))
                logf("outfit: player %u (%s): metaped dress from %zu items, pass %d%s", id, rm.name.c_str(), l->size(), c.job.pass + 1,
                     ok ? "" : (mwhy ? std::string(": ") + mwhy : "").c_str());
            break;
        }
        uint32_t h = 0;
        bool ok = nCreate(h);
        if (ok) {
            c.handle = h;
            c.holding = true;
            if (g_body && !nBody(rm.ped, h)) {
                ok = false;  // a copy made a moment ago may not have its body yet (gecko)
                why = "the game could not read the copy's body";
            }
            if (ok) {
                choose(rm.ped, *l, c.put, c.left);
                if (c.put.empty() && !l->empty()) {
                    ok = false;  // applied empty, it would strip the copy (gecko)
                    why = "none of its items has a slot";
                }
            }
            if (ok) {
                allow(id, rm, c.put, now);
                for (const outfit::Item& it : c.put)
                    if (!nAddItem(h, it.key())) {
                        ++c.refused;
                        c.refusedHashes.push_back(it.hash);
                    }
                ok = request(h);
            }
            if (!ok) releaseJob(c);
        }
        c.job.built(ok, now, why);
        if (g_rate.ok(now, "outfit:")) {
            std::string more;
            if (!ok) more = std::string(": ") + why;
            else {
                if (c.refused) more += ", " + std::to_string(c.refused) + " refused by the game";
                if (c.left) more += ", " + std::to_string(c.left) + " left off by the body step";
            }
            logf("outfit: player %u (%s): dressing from %zu items, pass %d attempt %d%s", id, rm.name.c_str(), l->size(), c.job.pass + 1,
                 c.job.attempts + 1, more.c_str());
        }
        break;
    }
    case outfit::POLL: {
        bool loaded = nRequestId(c.handle, c.req) && nIsLoaded(c.req);
        c.job.polled(loaded);
        break;
    }
    case outfit::APPLY: {
        c.loose.clear();
        bool ok = nApply(rm.ped, c.req);
        c.job.applied(ok, now);
        if (!ok && g_rate.ok(now, "outfit:")) logf("outfit: player %u (%s): the game refused to apply the outfit", id, rm.name.c_str());
        break;
    }
    case outfit::VERIFY: {
        outfit::List worn;
        const bool read = wears(rm.ped, worn);
        int miss = read ? outfit::missingStrict(*l, worn) : -1;
        if (read && rm.kind == ENTITY_PLAYER) startLoose(c.loose, rm.ped, *l, worn, now);
        if (miss < 0 && wears(rm.ped, worn)) miss = outfit::missing(c.put, worn);
        c.job.verified(miss);
        rm.sync.outfitWant = static_cast<uint32_t>(l->size());
        rm.sync.outfitHave = miss >= 0 ? static_cast<uint32_t>(l->size() - miss) : 0;
        rm.sync.outfitMiss = miss >= 0 ? static_cast<uint32_t>(miss) : 0;
        if (g_rate.ok(now, "outfit:")) {
            if (miss < 0) logf("outfit: player %u (%s): pass %d applied; what it wears could not be read back", id, rm.name.c_str(), c.job.pass);
            else logf("outfit: player %u (%s): pass %d: it wears %zu of %zu items (%d missing, %zu worn in all)%s", id, rm.name.c_str(),
                      c.job.pass, c.put.size() - miss, c.put.size(), miss, worn.size(), c.job.again ? ": again" : "");
        }
        // 12-12 test of 0.2.8-beta.3: people's copies looked unlike them (other clothes in each game), while these lines
        // said they wore their whole list: a few times a minute, what differs (refused, missing, worn but not sent).
        static wsync::RateLog diffRate;
        if (miss >= 0 && rm.kind == ENTITY_PED && diffRate.ok(now, "outfit differs:")) {
            auto hashes = [](const std::vector<uint32_t>& v) {
                std::string s;
                for (size_t i = 0; i < v.size() && i < 12; ++i) {
                    char b[12];
                    snprintf(b, sizeof b, " %08X", v[i]);
                    s += b;
                }
                return s.empty() ? std::string(" none") : s + (v.size() > 12 ? " ..." : "");
            };
            std::vector<uint32_t> missing, extra;
            for (const outfit::Item& it : *l) {
                bool on = false;
                for (const outfit::Item& w : worn) on = on || w.samePiece(it);
                if (!on) missing.push_back(it.hash);
            }
            for (const outfit::Item& w : worn) {
                bool sent = false;
                for (const outfit::Item& it : *l) sent = sent || w.samePiece(it);
                if (!sent) extra.push_back(w.hash);
            }
            logf("outfit differs: player %u (npc): %zu sent, %zu worn | refused:%s | missing:%s | worn, not sent:%s", id, l->size(),
                 worn.size(), hashes(c.refusedHashes).c_str(), hashes(missing).c_str(), hashes(extra).c_str());
        }
        break;
    }
    case outfit::RELEASE:
        releaseJob(c);
        c.job.released(now);
        break;
    case outfit::DONE: {
        const outfit::Dress& j = c.job;
        const bool autoRetry = j.last > 0 && g_cfg.outfitMode == 2 && !c.metapedTried && ometa::g_on == 1 && !c.metapedPath;
        c.busy = false;
        c.dressedFold = autoRetry ? c.dressedFold : c.jobFold;
        g_activeSet = false;
        if (j.pass == 0) {
            ++g_failed;
            logf("outfit: player %u (%s): not dressed after %d attempts (%s)", id, rm.name.c_str(), j.attempts, j.why);
        } else if (j.last < 0) {
            ++g_dressed;
            logf("outfit: player %u (%s): dressed in %zu items (not read back)", id, rm.name.c_str(), c.put.size());
        } else {
            ++(j.last == 0 ? g_dressed : g_partial);
            logf("outfit: player %u (%s): dressed, %zu of %zu items after %d pass%s (%d refused by the game, %d of %zu left off)", id,
                 rm.name.c_str(), c.put.size() - j.last, c.put.size(), j.pass, j.pass == 1 ? "" : "es", c.refused, c.left, l->size());
        }
        // npc_outfit_fallback: much of a person's list left off: back in what its copy wore (dressed, if not as it is).
        int missed = j.pass > 0 && j.last > 0 ? j.last : 0;
        if (!autoRetry && rm.kind == ENTITY_PED && g_cfg.npcOutfitFallback && c.ownRead && !c.ownTried && !c.useOwn && missed >= 3 &&
            missed * 4 >= static_cast<int>(c.put.size())) {
            c.ownTried = true;
            c.useOwn = true;
            c.busy = true;
            c.job = outfit::Dress(now);
            c.jobFold = c.fold;
            g_active = id;
            g_activeSet = true;
            ++g_fallbacks;
            logf("outfit: player %u (npc): %d of %zu items left off: dressed back in its own %zu (%d so far)", id, missed, c.put.size(),
                 c.own.size(), g_fallbacks);
            work(id, rm, c, now);
            break;
        }
        if (autoRetry) {
            c.metapedTried = true;
            c.metapedPath = true;
            c.busy = true;
            c.job = outfit::Dress(now);
            c.jobFold = c.fold;
            g_active = id;
            g_activeSet = true;
            logf("outfit: player %u (%s): auto mode retry with metaped (%d missing)", id, rm.name.c_str(), j.last);
            work(id, rm, c, now);
        }
        break;
    }
    }
}

void step(Ped me, uint64_t now) {
    stepLocalPiece(me, now);
    stepLocalRefs(me, now);
    stepLocalDress(me, now);
    stepLoose(g_localLoose, me, "us", now);
    if (!on()) return;
    if (me.valid()) readMine(me, now);
    // Copies that are gone, or whose ped is another now.
    for (auto it = g_copies.begin(); it != g_copies.end();) {
        auto r = g_remotes.find(it->first);
        if (r == g_remotes.end()) {
            cancel(it->first, it->second, "its player left", now);
            it = g_copies.erase(it);
            continue;
        }
        Copy& c = it->second;
        Remote& rm = r->second;
        if (!rm.spawned || c.ped != rm.ped) {
            cancel(it->first, c, "its ped is another now", now);
            c.ped = rm.spawned ? rm.ped : Ped{};
            c.pedSince = now;
            c.dressedFold = 0;
            c.modelSaid = 0;
            c.own.clear();
            c.ownRead = c.ownTried = c.useOwn = false;
            c.refState = Copy::REF_NONE;  // a new ped: dressed from its asset again
            c.refFold = 0;
            c.loose.clear();
        }
        if (!c.loose.pieces.empty() && pedOrdersOk(rm.ped)) stepLoose(c.loose, rm.ped, "player " + std::to_string(it->first) + " (" + rm.name + ")", now);
        ++it;
    }
    stepRefs(now);
    if (g_remotes.count(kMirrorId) && !g_copies.count(kMirrorId)) g_copies[kMirrorId];
    // The copy being dressed.
    if (g_activeSet) {
        auto c = g_copies.find(g_active);
        auto r = g_remotes.find(g_active);
        if (c == g_copies.end() || r == g_remotes.end() || !c->second.busy) g_activeSet = false;
        else {
            uint32_t fold = 0;
            const outfit::List* l = wanted(g_active, c->second, fold);
            if (!l || fold != c->second.jobFold) cancel(g_active, c->second, "its player's list changed", now);
            else work(g_active, r->second, c->second, now);
        }
        if (g_activeSet) return;
    }
    // The next copy that needs dressing, after the last one started (so no copy waits on another forever): players'
    // copies first, then shared people's (npc_outfit).
    if (!me.valid()) return;
    for (int pass = 0; pass < (g_cfg.npcOutfit ? 2 : 1); ++pass) {
        uint8_t kind = pass ? ENTITY_PED : ENTITY_PLAYER;
        auto start = g_copies.upper_bound(g_nextFrom);
        for (size_t n = 0, total = g_copies.size(); n < total; ++n) {
            if (start == g_copies.end()) start = g_copies.begin();
            uint16_t id = start->first;
            Copy& c = start->second;
            ++start;
            auto r = g_remotes.find(id);
            if (r == g_remotes.end() || r->second.kind != kind || !r->second.spawned || !c.ped.valid()) continue;
            Remote& rm = r->second;
            uint32_t fold = 0;
            const outfit::List* l = wanted(id, c, fold);
            if (!l || fold == c.dressedFold || now - c.pedSince < 1000) continue;  // nothing new, or the copy just appeared
            // A shared person sent with no items (12-12 test: the game's capture gave none for most people, and their
            // copies were stripped to nothing): left in what its model picked.
            if (kind == ENTITY_PED && l->empty()) continue;
            // Its asset dresses it (npc_outfit_ref): the items wait for it, or are not put on after it.
            if (id != kMirrorId && refsDress(c, kind)) continue;
            if (!rm.model || rm.spawnedModel != rm.model) {
                if (c.modelSaid != rm.spawnedModel + 1) {
                    c.modelSaid = rm.spawnedModel + 1;
                    logf("outfit: player %u (%s): its copy is model 0x%016llX, its player 0x%016llX: not dressed", id, rm.name.c_str(),
                         (unsigned long long)rm.spawnedModel, (unsigned long long)rm.model);
                }
                continue;
            }
            if (!pedOrdersOk(rm.ped) || !hasClothes(rm.ped)) continue;
            c.busy = true;
            c.job = outfit::Dress(now);
            c.jobFold = fold;
            c.metapedPath = g_cfg.outfitMode == 1 && ometa::g_on == 1;
            c.metapedTried = c.metapedPath;
            g_active = id;
            g_activeSet = true;
            g_nextFrom = id;
            work(id, rm, c, now);
            return;
        }
    }
}

}  // namespace osync
