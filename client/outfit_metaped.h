// MetaPed inventory dress for remote copies (Kerosene metaped.cpp, MIT, ACDevkit/Kerosene — adapted for VI:MP).
// Used when outfit_mode=metaped or auto after a partial pool dress. Not a network module.
#pragma once

namespace ometa {

constexpr uint64_t kResolveRva = 0x0526E340, kMetaRva = 0x00FE83B0;
constexpr uint64_t kNewInvRva = 0x01AD8D40, kAttachRva = 0x01AD8A60, kFillRva = 0x02772770, kBuildRva = 0x027993D0,
                   kBuiltRva = 0x0384FD20, kCopy20Rva = 0x02FA9450, kFailedRva = 0x02799220, kCopy4Rva = 0x013B41F0,
                   kNopRva = 0x00004380, kPedPoolRva = 0x0ABB6918;

// headMatches() compares all 16 bytes, so every head below lists all 16 (a short list is zero-padded and never matches).
const GameFn kResolveFn = {0x0526E340, {0x56, 0x48, 0x83, 0xEC, 0x20, 0xE8, 0x86, 0x8F, 0x1C, 0xFB, 0x48, 0x85, 0xC0, 0x74, 0x1E, 0x48}, "metaped resolve"};
const GameFn kNewInvFn = {0x01AD8D40, {0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE, 0x48, 0x8D, 0x0D, 0x67, 0xCD, 0xDB}, "metaped new inv"};
const GameFn kAttachFn = {0x01AD8A60, {0x41, 0xB0, 0x02, 0xE9, 0xA8, 0x03, 0x00, 0x00, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC}, "metaped attach"};
const GameFn kFillFn = {0x02772770, {0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xA8},
                          "metaped fill"};
const GameFn kBuildFn = {0x027993D0, {0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0x98, 0x00, 0x00, 0x00, 0x89, 0xCE, 0x48, 0x8D},
                         "metaped build"};
const GameFn kBuiltFn = {0x0384FD20,
                         {0x56, 0x57, 0x48, 0x83, 0xEC, 0x78, 0x44, 0x8B, 0x01, 0x49, 0x81, 0xF8, 0xFF, 0xFF, 0x01, 0x00},
                         "metaped built"};
const GameFn kCopy20Fn = {0x02FA9450, {0x48, 0x85, 0xC9, 0x74, 0x0E, 0x8B, 0x02, 0x89, 0x01, 0xC5, 0xF8, 0x10, 0x42, 0x04, 0xC5, 0xF8}, "metaped copy20"};
const GameFn kFailedFn = {0x02799220, {0x8B, 0x09, 0xE9, 0x99, 0x92, 0xFD, 0xFF, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC}, "metaped failed"};
const GameFn kCopy4Fn = {0x013B41F0, {0x48, 0x85, 0xC9, 0x74, 0x04, 0x8B, 0x02, 0x89, 0x01, 0xC3, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC}, "metaped copy4"};

constexpr uint32_t kEcsOff = 0x9C;

struct Delegate {
    const void* ctx;
    uint64_t invoke, copy, destroy;
};
#pragma pack(push, 4)
struct BuiltCtx {
    uint32_t pedHandle, inv;
    uint8_t flag, pad[3];
    uint32_t ref[2];
};
#pragma pack(pop)

int g_on = -1;
uintptr_t g_base = 0;

using ResolveFn = uint64_t(__fastcall*)(const void*);
using MetaFn = uint64_t(__fastcall*)(uint32_t);
using NewInvFn = uint64_t(__fastcall*)(uint32_t*, uint8_t*, uint8_t);
using AttachFn = uint8_t(__fastcall*)(uint64_t, uint32_t);
using FillFn = uint64_t(__fastcall*)(uint32_t, uint64_t, const uint32_t*, uint64_t, uint64_t, uint32_t);
using BuildFn = uint8_t(__fastcall*)(uint32_t, uint8_t, const Delegate*, const Delegate*);

bool ready() {
    if (g_on >= 0) return g_on == 1;
    g_on = 0;
    g_base = reinterpret_cast<uintptr_t>(getGameBase());
    if (!g_base) {
        logf("outfit metaped: off: no game image");
        return false;
    }
    for (const GameFn* f : {&kResolveFn, &kNewInvFn, &kAttachFn, &kFillFn, &kBuildFn, &kBuiltFn, &kCopy20Fn, &kFailedFn, &kCopy4Fn})
        if (!headMatches(g_base, *f)) {
            logf("outfit metaped: off: the %s at +0x%X is not what the dump has", f->what, f->rva);
            return false;
    }
    g_on = 1;
    logf("outfit metaped: on (the game's look-inventory dress path matches the dump)");
    return true;
}

// One piece onto a ped (Kerosene 0.10.0 metaped.cpp, MIT, ACDevkit/Kerosene; checked against the 1.0.2.1 executable): the game's
// item key, the resident test, the loader request; then the script command _0x33E80177B03DA5B6 (ped, key, TRUE) puts it on and
// _0xD91AA37E72B91618 (ped, item) takes an item off. Neither rebuilds the whole look from a list.
constexpr uint64_t kKeyRva = 0x01A67930, kResidentRva = 0x019E4DD0, kRequestRva = 0x007A0E80;
constexpr uint32_t kModelInfoOff = 0x20, kGenderOff = 0x264, kGenderOther = 0xF6A70676u;
constexpr uint64_t kWearNative = 0x33E80177B03DA5B6ull, kTakeOffNative = 0xD91AA37E72B91618ull;
const GameFn kKeyFn = {0x01A67930, {0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x44, 0x89, 0xC0, 0x44, 0x89, 0xC5, 0x89, 0x11}, "piece key"};
const GameFn kResidentFn = {0x019E4DD0, {0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCE, 0x48, 0x8D, 0x7C, 0x24, 0x20, 0x48, 0x89}, "piece resident"};
const GameFn kRequestFn = {0x007A0E80, {0x56, 0x57, 0x48, 0x83, 0xEC, 0x78, 0x4C, 0x89, 0xC8, 0x4C, 0x8B, 0x8C, 0x24, 0xB8, 0x00, 0x00}, "piece request"};
using KeyFn = uint8_t* (__fastcall*)(uint8_t*, uint32_t, uint32_t, uint32_t);
using ResidentFn = uint8_t(__fastcall*)(const uint8_t*);
using RequestFn = void* (__fastcall*)(uint8_t*, const uint8_t*, uint32_t, const float*, const Delegate*, const Delegate*);

uint64_t resolvePed(Ped p);

// The routines of the one-piece path match the dump (once).
bool pieceReady() {
    static int on = -1;
    if (on >= 0) return on == 1;
    on = 0;
    if (!ready()) return false;
    for (const GameFn* f : {&kKeyFn, &kResidentFn, &kRequestFn})
        if (!headMatches(g_base, *f)) {
            logf("outfit piece: off: the %s at +0x%X is not what the dump has", f->what, f->rva);
            return false;
        }
    on = 1;
    logf("outfit piece: on (item key, resident test and loader match the dump)");
    return true;
}
// Which of the two bodies a ped's model has, as the key builder takes it.
bool pieceGender(Ped p, uint32_t& gender) {
    const uint64_t ped = resolvePed(p);
    if (!ped) return false;
    __try {
        const uint64_t mi = *reinterpret_cast<const uint64_t*>(ped + kModelInfoOff);
        if (!mi) return false;
        const uint32_t h = *reinterpret_cast<const uint32_t*>(mi + kGenderOff);
        gender = h != 0 && h != kGenderOther ? 1u : 0u;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}
// The 12-byte key of `item` in `pack` (0: its default) for this ped's body; false if the game has no such piece.
bool pieceKey(Ped p, uint32_t item, uint32_t pack, uint8_t key[16]) {
    uint32_t gender = 0;
    if (!pieceReady() || !pieceGender(p, gender)) return false;
    __try {
        memset(key, 0, 16);
        reinterpret_cast<KeyFn>(g_base + kKeyRva)(key, item, gender, pack);
        key[10] = 0x0F;  // every LOD
        uint32_t got = 0;
        memcpy(&got, key, 4);
        return got == item;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}
// The same, and for an item that has a slot but is not in the catalog the key builder knows (the head, the eyes or the
// beard of a person's model), the key made by hand.
bool anyPieceKey(Ped p, uint32_t item, uint32_t pack, bool hasSlot, uint8_t key[16]) {
    if (pieceKey(p, item, pack, key)) return true;
    uint32_t gender = 0;
    if (!hasSlot || !pieceReady() || !pieceGender(p, gender)) return false;
    outfit::plainPieceKey(key, item, pack, gender);
    return true;
}
bool pieceResident(const uint8_t* key) {
    __try {
        return reinterpret_cast<ResidentFn>(g_base + kResidentRva)(key) != 0;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}
// True when the game took the load request.
bool pieceRequest(const uint8_t* key) {
    alignas(16) uint8_t out[16] = {};
    alignas(16) float pos[4] = {};
    alignas(16) Delegate none[2] = {};
    __try {
        reinterpret_cast<RequestFn>(g_base + kRequestRva)(out, key, 0, pos, &none[0], &none[1]);
        return memcmp(out, key, 12) == 0;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

uint64_t resolvePed(Ped p) {
    alignas(16) uint64_t ref[2] = {p.a, p.b};
    __try {
        return reinterpret_cast<ResolveFn>(g_base + kResolveRva)(ref);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}

// Local read only. Guard the MetaPed lookup separately from the dress functions.
uintptr_t componentOwner(Ped me) {
    if (getGameVersion() != 1794606036u || !ready()) return 0;
    const auto ped = resolvePed(me);
    uint32_t ecs = 0;
    if (!ped || !readU32(ped + kEcsOff, ecs)) return 0;
    __try {
        const auto fn = g_base + kMetaRva;
        if (std::memcmp(reinterpret_cast<const void*>(fn), "\x89\xc8\x25\x00\x00\x3e\x00\x3d\x00\x00\x06\x00", 12))
            return 0;
        return reinterpret_cast<MetaFn>(fn)(ecs);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}

int dressAt(uint64_t ped, const uint32_t* refs, uint32_t count, int* step) {
    __try {
        *step = 0;
        const uint64_t pool = *reinterpret_cast<const uint64_t*>(g_base + kPedPoolRva);
        if (!pool) return 0;
        const uint64_t base = *reinterpret_cast<const uint64_t*>(pool);
        const uint32_t size = *reinterpret_cast<const uint32_t*>(pool + 8);
        const uint64_t flags = *reinterpret_cast<const uint64_t*>(pool + 0x28);
        if (!base || !size || !flags || ped < base) return 0;
        const uint32_t idx = uint32_t((ped - base) / size) & 0x1FFFF;
        const uint32_t handle = (*reinterpret_cast<const uint32_t*>(flags + uint64_t(idx) * 4) & 0xFFFE0000u) | idx;
        *step = 1;
        uint32_t inv = 0xFFFFFFFFu;
        uint8_t created = 0;
        reinterpret_cast<NewInvFn>(g_base + kNewInvRva)(&inv, &created, 2);
        if ((inv & 0xFFFF) == 0xFFFF) return 0;
        *step = 2;
        if (!reinterpret_cast<AttachFn>(g_base + kAttachRva)(ped, inv)) return 0;
        *step = 3;
        if (!count)
            reinterpret_cast<FillFn>(g_base + kFillRva)(inv, ped, nullptr, 0, 0, 0);
        for (uint32_t i = 0; i < count; ++i) reinterpret_cast<FillFn>(g_base + kFillRva)(inv, ped, refs + 2 * i, 0, 0, 0);
        *step = 4;
        BuiltCtx built{handle, inv, 0, {0, 0, 0}, {0u, 0u}};
        const uint32_t failedCtx = inv;
        const Delegate onBuilt{&built, g_base + kBuiltRva, g_base + kCopy20Rva, g_base + kNopRva};
        const Delegate onFailed{&failedCtx, g_base + kFailedRva, g_base + kCopy4Rva, g_base + kNopRva};
        if (!reinterpret_cast<BuildFn>(g_base + kBuildRva)(inv, 1, &onBuilt, &onFailed)) return 0;
        *step = 5;
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return -1;
    }
}

// Keep the existing style-zero behaviour unless the caller supplies captured variants.
bool dressPed(Ped p, const outfit::List& items, const char** why, bool variants = false) {
    static const char* kStep[] = {"no ped slot", "no look inventory", "inventory not tied to ped", "fill", "build not started", "started"};
    if (!ready()) {
        if (why) *why = "metaped path off";
        return false;
    }
    if (!p.valid()) {
        if (why) *why = "no ped";
        return false;
    }
    const uint64_t ped = resolvePed(p);
    if (!ped) {
        if (why) *why = "could not resolve ped";
        return false;
    }
    std::vector<uint32_t> refs;
    for (const outfit::Item& it : items) {
        refs.push_back(it.hash);
        refs.push_back(variants ? it.variant : 0u);
    }
    int step = 0;
    const int r = dressAt(ped, refs.empty() ? nullptr : refs.data(), uint32_t(items.size()), &step);
    if (r < 0) {
        if (why) *why = "dress faulted";
        logf("outfit metaped: dress fault at step %d", step);
        g_on = 0;
        return false;
    }
    if (r == 0) {
        if (why) *why = kStep[step < 6 ? step : 5];
        return false;
    }
    return true;
}

}  // namespace ometa
