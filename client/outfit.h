// What a player wears, between games (NODE_OUTFIT, docs/PROTOCOL.md), and the steps of dressing a copy in it.
// No game here (outfit_test.exe checks it; wire_test.exe sends it through a server); the game side is outfitsync.h.
//
// The list (item hash and variant pairs, as the game's outfit holds them, at most 64), the steps of dressing a copy
// (create an outfit, fill it, request it, wait for it to load for up to 10 s, apply it, keep it 8 s, release it) and
// reading the list again after are from ReVIved-MP (https://github.com/ReVIvedMP/ReVIved-MP, commit 60ea182),
// client/src/game/dedicated.rs (`Actor::stream_items`, `Actor::dress`, `release_outfit`, `read_outfit`,
// `OUTFIT_KEEP_S`, notes A77 and A115), GPL-3.0-or-later, Copyright (c) the ReVIvedMP contributors. Checking what
// the copy wears and dressing it again, up to 4 passes while each pass helps, and 3 attempts 2 s apart, are from
// gecko-vimp (https://github.com/Geckomacabre/vimp, commit c4a47fe), crates/vimp-asi/src/look.rs, GPL-3.0-or-later,
// Copyright (c) the vimp contributors.
// Changed: written in C++ as a state machine fed with what the game says; the list goes in three state nodes of the
// player (a node holds 200 bytes); ReVIved's direct writes into the game's outfit are not done.
// The outfit asset references of a shared person (NODE_OUTFIT_REF, `Refs`) are ReVIved's A115 ("RVO1": the outfit
// assets the game dressed that ped from, 12 bytes each, and the float the capture writes beside them), from the same
// file (`outfit_refs`, `outfit_pack`, `outfit_unpack`, `preset_stream`, `outfit_preset_mode` 3). Changed: they go in a
// node of their own instead of after the items, so a client that does not know them never sees them.
#pragma once
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <string>
#include <vector>

namespace outfit {

// The next free nodes (vehstate.h has 8): the list's first 24 items in NODE_OUTFIT, the next ones in the two nodes
// after it. A client or a server that does not know them ignores or passes them on.
constexpr uint8_t NODE_OUTFIT = 9;
constexpr int kParts = 3, kPerPart = 24, kMax = 64;
constexpr uint8_t kFormat = 1, kFormatKeys = 2;
constexpr size_t kHeader = 8;    // format 1: u8 format, u8 parts, u8 items, u8 0, u32 fold
constexpr size_t kHeader2 = 8; // format 2: u8 format, u8 parts, u8 items, u8 itemBytes (12), u32 fold
constexpr int kPerPartKeys = 15;  // (200 - 8) / 12
constexpr size_t kItemBytes1 = 8, kItemBytes2 = 12;

inline bool isNode(uint8_t node) { return node >= NODE_OUTFIT && node < NODE_OUTFIT + kParts; }

// ---- outfit asset references (NODE_OUTFIT_REF) --------------------------------------------------------------------
// A person the game made was dressed from one or more outfit assets (its body and base clothes): the game's capture
// keeps their 12-byte references in the outfit beside the items. A copy dressed from the first of them, the way the
// game dresses a new ped (stream the reference, wait until it is loaded, apply it), wears exactly what its original
// wears: ReVIved measured 22 of 23 copies (737 of 738 items) that way, against about half from the items. The node:
// u8 format (1), u8 n (1..6), u16 0, f32 the capture's float (+0x5C), then n x 12 bytes. Node 12 is NODE_CARRY.
constexpr uint8_t NODE_OUTFIT_REF = 13;
constexpr int kMaxRefs = 6;

struct AssetRef {
    uint32_t w[3] = {0, 0, 0};
    bool operator==(const AssetRef& o) const { return w[0] == o.w[0] && w[1] == o.w[1] && w[2] == o.w[2]; }
    bool operator!=(const AssetRef& o) const { return !(*this == o); }
    // Every reference read from a ped so far has a top byte of 0xFF and kind 4 in the low nibble of its third word
    // (ff070404, ff030404: ReVIved's A115), and a hash in the first.
    bool plausible() const { return w[0] != 0 && (w[2] >> 24) == 0xFF && (w[2] & 0xF) == 4; }
    // The 12-byte request the game's IS_LOADED and APPLY take, as two cells.
    uint64_t lo() const { return static_cast<uint64_t>(w[0]) | (static_cast<uint64_t>(w[1]) << 32); }
    uint64_t hi() const { return w[2]; }
};

struct Refs {
    float scale = 0.f;
    std::vector<AssetRef> refs;
    bool empty() const { return refs.empty(); }
    bool operator==(const Refs& o) const {
        if (refs.size() != o.refs.size() || std::memcmp(&scale, &o.scale, sizeof scale) != 0) return false;
        for (size_t i = 0; i < refs.size(); ++i)
            if (refs[i] != o.refs[i]) return false;
        return true;
    }
};

inline std::vector<uint8_t> packRefs(const Refs& r) {
    size_t n = r.refs.size() < static_cast<size_t>(kMaxRefs) ? r.refs.size() : static_cast<size_t>(kMaxRefs);
    std::vector<uint8_t> d(8 + 12 * n, 0);
    d[0] = 1;
    d[1] = static_cast<uint8_t>(n);
    std::memcpy(&d[4], &r.scale, 4);
    for (size_t i = 0; i < n; ++i) std::memcpy(&d[8 + 12 * i], r.refs[i].w, 12);
    return d;
}

// false: not a refs node this build reads (another format, no references, a size that does not add up).
inline bool readRefs(const std::vector<uint8_t>& d, Refs& out) {
    if (d.size() < 8 || d[0] != 1 || d[1] == 0 || d[1] > kMaxRefs || d.size() != 8 + 12u * d[1]) return false;
    Refs r;
    std::memcpy(&r.scale, &d[4], 4);
    for (int i = 0; i < d[1]; ++i) {
        AssetRef a;
        std::memcpy(a.w, &d[8 + 12 * i], 12);
        r.refs.push_back(a);
    }
    out = std::move(r);
    return true;
}

// The references worth sending: the plausible ones, at most kMaxRefs (none: nothing is sent).
inline Refs keepPlausible(const Refs& in) {
    Refs out;
    out.scale = in.scale;
    for (const AssetRef& a : in.refs)
        if (a.plausible() && out.refs.size() < static_cast<size_t>(kMaxRefs)) out.refs.push_back(a);
    return out;
}

// Opaque resource snapshot, separate from the wire protocol. A complete capture preserves reference
// order, the capture scale, model and build, so a restore (refsFromToken) can reject an incompatible snapshot.
inline std::string refsToken(uint32_t build, uint64_t model, const Refs& refs) {
    if (!build || !model || refs.empty() || refs.refs.size() > static_cast<size_t>(kMaxRefs) ||
        !std::isfinite(refs.scale)) return {};
    for (const auto& ref : refs.refs) if (!ref.plausible()) return {};

    std::string token = "v1:";
    const auto appendHex = [&token](uint64_t value, int digits) {
        constexpr char hex[] = "0123456789abcdef";
        for (int shift = 4 * (digits - 1); shift >= 0; shift -= 4)
            token += hex[(value >> shift) & 0xf];
    };
    appendHex(build, 8);
    token += ':';
    appendHex(model, 16);
    token += ':';
    for (uint8_t byte : packRefs(refs)) appendHex(byte, 2);
    return token;
}

// Reads a refsToken back. Null when `out` holds its references, otherwise why not: only a token refsToken would write
// again, byte for byte, for this build and this model is taken (a reference of another build may name nothing).
inline const char* refsFromToken(const std::string& token, uint32_t build, uint64_t model, Refs& out) {
    constexpr size_t kBuildAt = 3, kModelAt = kBuildAt + 8 + 1, kRefsAt = kModelAt + 16 + 1;
    if (token.size() <= kRefsAt || token.size() > kRefsAt + 2 * (8 + 12 * static_cast<size_t>(kMaxRefs)) ||
        (token.size() - kRefsAt) % 2 || token.compare(0, kBuildAt, "v1:") != 0 || token[kModelAt - 1] != ':' ||
        token[kRefsAt - 1] != ':') return "not a snapshot";
    const auto digit = [](char c) { return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : -1; };
    uint64_t head[2] = {0, 0};
    for (size_t i = kBuildAt; i < kRefsAt - 1; ++i) {
        if (i == kModelAt - 1) continue;
        const int d = digit(token[i]);
        if (d < 0) return "not a snapshot";
        uint64_t& v = head[i >= kModelAt];
        v = (v << 4) | static_cast<uint64_t>(d);
    }
    if (head[0] != build) return "another build's snapshot";
    if (head[1] != model) return "another model's snapshot";
    std::vector<uint8_t> bytes;
    for (size_t i = kRefsAt; i < token.size(); i += 2) {
        const int hi = digit(token[i]), lo = digit(token[i + 1]);
        if (hi < 0 || lo < 0) return "not a snapshot";
        bytes.push_back(static_cast<uint8_t>(hi << 4 | lo));
    }
    Refs refs;
    if (!readRefs(bytes, refs) || refsToken(build, model, refs) != token) return "not a snapshot";
    out = std::move(refs);
    return nullptr;
}

// An item asked for without a style: in an outfit of the game's pool its plain style has a name of its own.
constexpr uint32_t poolVariant(uint32_t variant) {
    return variant ? variant : 0x44E21C90u;
}

// The worn-item default variant is pack zero for the one-piece loader.
constexpr uint32_t piecePack(uint32_t variant) {
    return variant == 0x44E21C90u ? 0u : variant;
}
constexpr bool pieceExpired(uint64_t started, uint64_t now) {
    return now >= started && now - started >= 8000;
}
// The same for an outfit asset. A script asks in the middle of a frame, so `now`, read when the frame began, can be
// before `started`: that is no time at all, not 584 million years.
constexpr uint64_t since(uint64_t started, uint64_t now) { return now > started ? now - started : 0; }
constexpr bool refsExpired(uint64_t started, uint64_t now) { return since(started, now) > 15000; }

// A one-piece key the way the game's builder makes one (item, pack, body, every LOD), for an item the builder does not
// know: it knows the catalog only, not the heads, eyes and beards of people's models (Kerosene, wardrobe.cpp extraKey).
inline void plainPieceKey(uint8_t key[16], uint32_t item, uint32_t pack, uint32_t gender) {
    const uint32_t p = pack ? pack : 0x44E21C90u;
    std::memset(key, 0, 16);
    std::memcpy(key, &item, 4);
    std::memcpy(key + 4, &p, 4);
    key[8] = static_cast<uint8_t>((gender & 1) << 4 | 1);
    key[9] = 0x04;
    key[10] = 0x0F;
    key[11] = 0xFF;
}

struct Item {
    uint32_t hash = 0, variant = 0, cat = 0;  // cat: MetaPed category (format 2); 0 on the wire in format 1
    uint64_t key() const { return hash | static_cast<uint64_t>(variant) << 32; }  // what OUTFIT_ADD_ITEM takes
    bool operator==(const Item& o) const { return hash == o.hash && variant == o.variant && cat == o.cat; }
    bool operator!=(const Item& o) const { return !(*this == o); }
    bool samePiece(const Item& o) const { return hash == o.hash && variant == o.variant; }
};
using List = std::vector<Item>;

// The removal native takes only a hash. Refuse ambiguous hashes and layered categories.
inline bool exactWornPiece(const List& worn, Item expected) {
    if (!expected.hash || !expected.cat) return false;
    bool found = false;
    for (const auto& it : worn) {
        if (it.hash != expected.hash && it.cat != expected.cat) continue;
        if (found || it != expected) return false;
        found = true;
    }
    return found;
}

// Inputs have their categories resolved locally. Preserve worn order and variants,
// adding missing base layers only where the capture has no item in that slot.
inline const char* replaceWornItem(const List& body, List& worn, Item next) {
    if (body.empty() || worn.empty() || !next.hash || !next.cat) return "incomplete outfit";
    if (body.size() > kMax || worn.size() > kMax) return "outfit too large";
    size_t index = worn.size();
    for (size_t i = 0; i < worn.size(); ++i) {
        if (!worn[i].hash || !worn[i].cat) return "unknown worn slot";
        if (worn[i].cat != next.cat) continue;
        if (index != worn.size()) return "ambiguous slot";
        index = i;
    }
    if (index == worn.size()) return "slot not worn";
    List missing;
    for (const Item& base : body) {
        if (!base.hash || !base.cat) return "unknown body slot";
        if (base.cat == next.cat) return "body slot";
        bool present = false;
        for (const Item& item : worn) {
            if (item.cat != base.cat) continue;
            if (!item.samePiece(base)) return "conflicting body layer";
            present = true;
        }
        if (!present) missing.push_back(base);
    }
    if (missing.size() + worn.size() > kMax) return "outfit too large";
    worn[index] = next;
    worn.insert(worn.begin(), missing.begin(), missing.end());
    return nullptr;
}

// FNV-1a of the list (its order counts), never 0: says whether two lists are the same, and ties the parts together.
inline uint32_t fold(const List& l) {
    uint32_t h = 2166136261u;
    auto mix = [&h](uint32_t v) {
        for (int i = 0; i < 4; ++i) {
            h ^= (v >> (8 * i)) & 0xFF;
            h *= 16777619u;
        }
    };
    mix(static_cast<uint32_t>(l.size()));
    for (const Item& it : l) {
        mix(it.hash);
        mix(it.variant);
    }
    return h ? h : 1;
}

inline bool wantsKeyFormat(const List& l) {
    for (const Item& it : l)
        if (it.cat) return true;
    return false;
}

inline int perPartFor(uint8_t fmt) { return fmt == kFormatKeys ? kPerPartKeys : kPerPart; }
inline size_t itemBytesFor(uint8_t fmt) { return fmt == kFormatKeys ? kItemBytes2 : kItemBytes1; }

// The list as node data: one entry per part (node NODE_OUTFIT + index); at least one, even for an empty list.
inline std::vector<std::vector<uint8_t>> pack(List l) {
    if (l.size() > static_cast<size_t>(kMax)) l.resize(kMax);
    uint32_t f = fold(l);
    const uint8_t fmt = wantsKeyFormat(l) ? kFormatKeys : kFormat;
    const int per = perPartFor(fmt);
    const size_t ib = itemBytesFor(fmt);
    int parts = l.empty() ? 1 : static_cast<int>((l.size() + per - 1) / per);
    std::vector<std::vector<uint8_t>> out;
    for (int p = 0; p < parts; ++p) {
        std::vector<uint8_t> d = {fmt, static_cast<uint8_t>(parts), static_cast<uint8_t>(l.size()),
                                  static_cast<uint8_t>(fmt == kFormatKeys ? kItemBytes2 : 0)};
        for (int i = 0; i < 4; ++i) d.push_back(static_cast<uint8_t>(f >> (8 * i)));
        for (size_t i = static_cast<size_t>(p) * per; i < l.size() && i < static_cast<size_t>(p + 1) * per; ++i) {
            uint8_t b[12] = {};
            std::memcpy(b, &l[i].hash, 4);
            std::memcpy(b + 4, &l[i].variant, 4);
            if (fmt == kFormatKeys) std::memcpy(b + 8, &l[i].cat, 4);
            d.insert(d.end(), b, b + ib);
        }
        out.push_back(std::move(d));
    }
    return out;
}

struct Part {
    uint8_t parts = 0, total = 0;
    uint32_t fold = 0;
    List items;
};

// Format 1 and 2; a later format is not read; a part that does not add up is refused.
inline bool readPart(const std::vector<uint8_t>& d, Part& p) {
    if (d.size() < kHeader || d[1] < 1 || d[1] > kParts || d[2] > kMax) return false;
    const uint8_t fmt = d[0];
    if (fmt != kFormat && fmt != kFormatKeys) return false;
    const size_t hdr = kHeader;
    const size_t ib = itemBytesFor(fmt);
    size_t n = (d.size() - hdr) / ib;
    if ((d.size() - hdr) % ib || n > static_cast<size_t>(perPartFor(fmt))) return false;
    if (fmt == kFormatKeys && d[3] != kItemBytes2) return false;
    p.parts = d[1];
    p.total = d[2];
    std::memcpy(&p.fold, d.data() + 4, 4);
    p.items.resize(n);
    for (size_t i = 0; i < n; ++i) {
        const uint8_t* at = d.data() + hdr + ib * i;
        std::memcpy(&p.items[i].hash, at, 4);
        std::memcpy(&p.items[i].variant, at + 4, 4);
        p.items[i].cat = fmt == kFormatKeys ? 0 : 0;
        if (fmt == kFormatKeys) std::memcpy(&p.items[i].cat, at + 8, 4);
    }
    return true;
}

// The parts of one player's list as they arrive (in any order; a part of an older list stays until replaced).
struct Assembler {
    Part got[kParts];
    bool have[kParts] = {false, false, false};
    uint32_t done = 0;  // the fold of the last whole list handed out

    // true: `out` is a whole list, new since the last one.
    bool feed(uint8_t node, const std::vector<uint8_t>& d, List& out) {
        if (!isNode(node)) return false;
        int k = node - NODE_OUTFIT;
        Part p;
        if (!readPart(d, p)) return false;
        got[k] = std::move(p);
        have[k] = true;
        if (!have[0]) return false;
        const Part& first = got[0];
        List l;
        for (int i = 0; i < first.parts; ++i) {
            if (!have[i] || got[i].fold != first.fold || got[i].parts != first.parts || got[i].total != first.total) return false;
            l.insert(l.end(), got[i].items.begin(), got[i].items.end());
        }
        if (l.size() != first.total || fold(l) != first.fold || first.fold == done) return false;
        done = first.fold;
        out = std::move(l);
        return true;
    }
};

// How many items of `want` `worn` lacks (an item with another variant counts as lacking).
inline int missing(const List& want, const List& worn) {
    int n = 0;
    for (const Item& w : want) {
        bool found = false;
        for (const Item& x : worn)
            if (x.samePiece(w)) {
                found = true;
                break;
            }
        if (!found) ++n;
    }
    return n;
}

// What an applied outfit left off and goes on one piece at a time after it. The outfit commands take only items that
// have a slot, and the barber's beards and the makeup have none; and the game refuses some heads and eyes of people's
// models in a list, though the ped they come from wears them. `cat` is each item's slot here, looked up by the caller.
// An item whose slot another item of the list has taken stays off: the game chose between the two.
constexpr size_t kMaxLoose = 24;
inline List leftOff(const List& want, const List& worn) {
    List out;
    for (const Item& w : want) {
        bool skip = !w.hash;
        for (const Item& x : worn) {
            if (x.samePiece(w)) skip = true;
            if (skip) break;
            if (!w.cat || x.cat != w.cat) continue;
            for (const Item& other : want) skip = skip || other.samePiece(x);
        }
        for (const Item& o : out) skip = skip || o.samePiece(w);
        if (!skip && out.size() < kMaxLoose) out.push_back(w);
    }
    return out;
}

// 1:1 check when categories were sent (Kerosene-style); falls back to missing().
inline int missingStrict(const List& want, const List& worn) {
    if (!wantsKeyFormat(want)) return missing(want, worn);
    int n = 0;
    for (const Item& w : want) {
        bool found = false;
        for (const Item& x : worn)
            if (x == w) {
                found = true;
                break;
            }
        if (!found) ++n;
    }
    return n;
}

// A later pass has nothing to add when the copy already wears every item it would put on. Such a pass is not
// applied: the game takes clothes off the copy with it (12-15, three players on people's models: after pass 1 the
// copies wore 20 of 31, 23 of 38 and 17 of 26 items; pass 2 was built from exactly those worn items, the items still
// missing having no slot by then, and left 9, 8 and 8 on: every copy stood undressed).
inline bool nothingToAdd(const List& put, const List& worn) { return !put.empty() && missing(put, worn) == 0; }

// Dressing one copy. The game side asks next(), does that, and tells the result.
enum Do : uint8_t {
    NOTHING,  // wait
    BUILD,    // create an outfit, add the items, request it: built()
    POLL,     // is the request loaded? polled()
    APPLY,    // apply the request to the copy: applied()
    VERIFY,   // read what the copy wears now: verified()
    RELEASE,  // release the outfit: released()
    DONE,     // finished: ok() says how
};

struct Dress {
    static constexpr uint64_t kLoadWait = 10000;   // a request not loaded by then is given up (ReVIved)
    static constexpr uint64_t kKeep = 8000;        // an applied outfit is released only this long after (ReVIved A115)
    static constexpr uint64_t kCheckAfter = 1500;  // what the copy wears is read this long after the apply (gecko)
    static constexpr uint64_t kRetryAfter = 2000;  // a failed attempt is tried again this long after (gecko)
    static constexpr int kAttempts = 3, kPasses = 4;

    enum Phase : uint8_t { START, STREAMING, LOADED, APPLIED, FAILED, FINISHED } phase = START;
    uint64_t at = 0;   // START: not before; STREAMING: since; APPLIED: when it was applied
    int attempts = 0;  // failed ones
    int pass = 0;      // passes applied so far
    int best = -1;     // fewest items missing after a pass (-1: not read yet)
    int last = -1;     // missing after the last pass
    bool checked = false, again = false, succeeded = false;
    const char* why = "";  // why the last attempt failed

    explicit Dress(uint64_t notBefore = 0) : at(notBefore) {}

    Do next(uint64_t now) const {
        switch (phase) {
        case START: return now >= at ? BUILD : NOTHING;
        case STREAMING: return now - at > kLoadWait ? RELEASE : POLL;
        case LOADED: return APPLY;
        case APPLIED:
            if (!checked) return now - at >= kCheckAfter ? VERIFY : NOTHING;
            return now - at >= kKeep ? RELEASE : NOTHING;
        case FAILED: return RELEASE;
        case FINISHED: return DONE;
        }
        return NOTHING;
    }

    void fail(const char* reason, uint64_t now, bool holding) {
        why = reason;
        if (holding) {
            phase = FAILED;  // released first
            return;
        }
        ++attempts;
        if (attempts < kAttempts) {
            phase = START;
            at = now + kRetryAfter;
        } else {
            phase = FINISHED;
        }
    }
    // BUILD: false if no outfit was made or the game refused the request (nothing is held then); `reason` says why.
    void built(bool ok, uint64_t now, const char* reason = "the outfit could not be made or requested") {
        if (ok) {
            phase = STREAMING;
            at = now;
        } else {
            fail(reason, now, false);
        }
    }
    void polled(bool loaded) {
        if (loaded) phase = LOADED;
    }
    void applied(bool ok, uint64_t now) {
        if (!ok) {
            fail("the game refused to apply it", now, true);
            return;
        }
        phase = APPLIED;
        at = now;
        checked = false;
        ++pass;
    }
    // VERIFY: items missing on the copy, -1 if it could not be read (left as it is, no more passes).
    void verified(int missingNow) {
        checked = true;
        last = missingNow;
        again = missingNow > 0 && pass < kPasses && (best < 0 || missingNow < best);
        if (missingNow >= 0 && (best < 0 || missingNow < best)) best = missingNow;
        if (missingNow == 0) succeeded = true;
    }
    void released(uint64_t now) {
        if (phase == FAILED || phase == STREAMING) {  // not loaded in time, or not applied
            if (phase == STREAMING) why = "it did not load in 10 s";
            phase = START;
            fail(why, now, false);
            return;
        }
        if (again) {
            again = false;
            phase = START;
            at = now;
            return;
        }
        if (last <= 0 && pass > 0) succeeded = true;
        phase = FINISHED;
    }
    // BUILD of a later pass that has nothing to add (nothingToAdd): the copy stays as the pass before left it. Nothing
    // is held then.
    void keep() {
        again = false;
        phase = FINISHED;
    }
    // After DONE: whether every item was put on (or, if it could not be read, the outfit was applied).
    bool ok() const { return succeeded; }
};

}  // namespace outfit
