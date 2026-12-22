// outfit_test: what a player wears as it goes between games, and the steps of dressing a copy (outfit.h), no game.
// See outfit.h for where they come from.
#include <cstdio>
#include <string>

#include <limits>

#include "outfit.h"
#include "outfit_reader.h"
#include <map>

namespace {

int fails = 0;
void check(bool ok, const char* what) {
    printf("%s %s\n", ok ? "  ok  " : "  FAIL", what);
    if (!ok) ++fails;
}

outfit::List list(int n, uint32_t seed = 0) {
    outfit::List l;
    for (int i = 0; i < n; ++i) l.push_back({0x10000000u + seed * 1000 + i, static_cast<uint32_t>(i % 3)});
    return l;
}

bool roundTrip(const outfit::List& l, size_t parts, const char* what) {
    auto p = outfit::pack(l);
    bool ok = p.size() == parts;
    for (auto& d : p) ok = ok && d.size() <= 200;
    outfit::Assembler a;
    outfit::List got;
    bool whole = false;
    for (size_t i = 0; i < p.size(); ++i) whole = a.feed(static_cast<uint8_t>(outfit::NODE_OUTFIT + i), p[i], got);
    outfit::List want = l;
    if (want.size() > 64) want.resize(64);
    check(ok && whole && got == want, what);
    return ok;
}

}  // namespace

int main() {
    {
        const outfit::Item piece{1, 2, 3};
        check(outfit::exactWornPiece({{4, 5, 6}, piece}, piece), "unique NPC garment");
        check(!outfit::exactWornPiece({}, piece), "missing garment");
        check(!outfit::exactWornPiece({piece}, {1, 9, 3}), "changed variant");
        check(!outfit::exactWornPiece({piece}, {1, 2, 9}), "changed category");
        check(!outfit::exactWornPiece({piece, {4, 5, 3}}, piece), "layered category");
        check(!outfit::exactWornPiece({piece, {1, 2, 6}}, piece), "ambiguous hash");
        check(!outfit::exactWornPiece({piece, piece}, piece), "duplicate item");
    }
    {
        // Synthetic addresses. Four rows spanning two blocks with a repeated category.
        std::map<uintptr_t, uint64_t> words = {{0x1160, 4}, {0x1168, 0x2000}, {0x1170, 0x3000},
            {0x2000, 0x4000}, {0x2028, 0x4100}, {0x2050, 0x4200}, {0x3000, 0x4300}};
        for (unsigned i = 0; i < 4; ++i) {
            words[0x4050 + i * 256] = 0x80000000u + i;
            words[0x4054 + i * 256] = 7;
        }
        auto read32 = [&](uintptr_t at, uint32_t& value) {
            if (!words.count(at)) return false;
            value = static_cast<uint32_t>(words.at(at));
            return true;
        };
        auto read64 = [&](uintptr_t at, uint64_t& value) {
            if (!words.count(at)) return false;
            value = words.at(at);
            return true;
        };
        outfit::Snapshot rows;
        check(outfit::components(0x1000, rows, read32, read64) && rows.size() == 4 &&
                  rows.front()[2] == 7 && rows.back()[2] == 7 && rows.back()[0] == 0x80000003u,
              "preserve repeated categories and component block order");
        words.erase(0x1170);
        check(!outfit::components(0x1000, rows, read32, read64) && rows.empty(), "discard partial component reads");
        words[0x1160] = 0;
        check(outfit::components(0x1000, rows, read32, read64) && rows.empty(), "valid empty component list");
        words[0x1160] = 513;
        check(!outfit::components(0x1000, rows, read32, read64), "reject excessive component count");
        check(!outfit::components(0, rows, read32, read64), "reject missing MetaPed");
    }
    check(outfit::piecePack(0x44E21C90u) == 0 && outfit::piecePack(0) == 0, "piece default pack");
    check(outfit::poolVariant(0) == 0x44E21C90u && outfit::poolVariant(0xCF0F312Fu) == 0xCF0F312Fu, "pool default variant");
    check(outfit::piecePack(0xCF0F312Fu) == 0xCF0F312Fu, "piece preserves explicit pack");
    check(!outfit::pieceExpired(100, 99) && !outfit::pieceExpired(100, 8099) &&
          outfit::pieceExpired(100, 8100), "piece timeout and earlier frame timestamp");
    using namespace outfit;
    {
        const List body{{1, 11, 101}, {2, 22, 102}};
        const List before{{2, 22, 102}, {3, 0xC6AAD2B1u, 103}, {4, 0xFF123456u, 104}};
        const Item shirt{5, 0xFEDCBA98u, 103};
        List worn = before;
        check(!replaceWornItem(body, worn, shirt) &&
              worn == List{body[0], body[1], shirt, before[2]}, "replace just the shirt and restore missing body layer");
        worn = before;
        check(replaceWornItem(body, worn, {6, 0, 102}) && worn == before, "refuse to edit a body layer");
        check(replaceWornItem(body, worn, {6, 0, 105}) && worn == before, "refuse an absent slot");
        check(replaceWornItem({}, worn, shirt) && worn == before, "refuse a missing body capture");
        check(replaceWornItem({{2, 23, 102}}, worn, shirt) && worn == before, "refuse conflicting variants");
        worn.push_back({7, 1, 103});
        check(replaceWornItem(body, worn, shirt) != nullptr, "refuse ambiguous shirt slot");
        worn = before;
        worn.resize(kMax, {9, 1, 109});
        check(replaceWornItem(body, worn, shirt) && worn.size() == kMax, "never truncate the combined outfit");
    }
    check(isNode(9) && isNode(11) && !isNode(8) && !isNode(12), "nodes 9, 10 and 11 are the outfit's");
    check(fold(list(3)) != fold(list(3, 1)) && fold(list(3)) == fold(list(3)) && fold({}) != 0, "the fold tells lists apart");
    {
        List a = list(2), b = a;
        std::swap(b[0], b[1]);
        check(fold(a) != fold(b), "and their order");
    }
    roundTrip({}, 1, "an empty list is one part, and comes back empty");
    roundTrip(list(1), 1, "one item");
    roundTrip(list(24), 1, "24 items fit one node (200 bytes)");
    roundTrip(list(25), 2, "25 take two");
    roundTrip(list(64), 3, "64 take three");
    roundTrip(list(70), 3, "more than 64: the first 64");
    {
        auto p = pack(list(40));
        Assembler a;
        List got;
        check(!a.feed(10, p[1], got), "the second part alone is not a list");
        check(a.feed(9, p[0], got) && got == list(40), "with the first, in any order, it is");
        check(!a.feed(9, p[0], got) && !a.feed(10, p[1], got), "the same list again is not new");
        auto q = pack(list(5, 7));
        check(a.feed(9, q[0], got) && got == list(5, 7), "a shorter list in one part: the stale second part is ignored");
        auto r = pack(list(30, 9));
        check(!a.feed(9, r[0], got), "a new two-part list waits for its second part (the stored one is another list's)");
        check(a.feed(10, r[1], got) && got == list(30, 9), "and is whole with it");
    }
    {
        Part p;
        auto d = pack(list(3))[0];
        check(readPart(d, p) && p.items.size() == 3 && p.total == 3, "a part reads back");
        auto bad = d;
        bad[0] = 99;
        check(!readPart(bad, p), "a later format is not read");
    }
    {
        List l = list(3);
        for (size_t i = 0; i < l.size(); ++i) l[i].cat = 0x1B3E549Cu;
        roundTrip(l, static_cast<size_t>((l.size() + outfit::kPerPartKeys - 1) / outfit::kPerPartKeys), "format 2 with categories");
        Part p;
        auto packed = pack(l)[0];
        check(packed[0] == outfit::kFormatKeys, "format 2 header");
        check(readPart(packed, p) && p.items.size() == l.size() && p.items[0].cat == l[0].cat, "format 2 reads category");
    }
    {
        Part p;
        auto d = pack(list(3))[0];
        auto bad = d;
        bad.pop_back();
        check(!readPart(bad, p), "a part cut short is refused");
        bad = d;
        bad[2] = 4;
        Assembler a;
        List got;
        check(!a.feed(9, bad, got), "a part whose count does not add up is not a list");
        check(!a.feed(8, d, got), "another node is not a part");
    }
    {
        List want = list(5), worn = list(5);
        check(missing(want, worn) == 0, "nothing missing");
        worn.erase(worn.begin() + 1);
        worn[0].variant = 9;
        check(missing(want, worn) == 2, "a missing item and one of another variant");
    }

    // Dressing: the happy path.
    {
        Dress d(1000);
        check(d.next(500) == NOTHING && d.next(1000) == BUILD, "not before the copy has settled");
        d.built(true, 1000);
        check(d.next(1016) == POLL, "then it is polled");
        d.polled(false);
        check(d.next(5000) == POLL, "while it loads");
        d.polled(true);
        check(d.next(5016) == APPLY, "and applied once loaded");
        d.applied(true, 5016);
        check(d.next(6000) == NOTHING && d.next(6516) == VERIFY, "read back 1.5 s after");
        d.verified(0);
        check(d.next(7000) == NOTHING && d.next(13016) == RELEASE, "kept 8 s, then released");
        d.released(13016);
        check(d.next(13016) == DONE && d.ok() && d.pass == 1, "one pass, everything on");
    }
    // Not loaded in 10 s: released and tried again 2 s later, three attempts in all.
    {
        Dress d;
        for (int i = 0; i < 3; ++i) {
            uint64_t t = d.at;
            check(d.next(t) == BUILD, i == 0 ? "first attempt" : i == 1 ? "second attempt, 2 s after" : "third attempt");
            d.built(true, t);
            check(d.next(t + 10001) == RELEASE, "not loaded in 10 s: released");
            d.released(t + 10001);
        }
        check(d.next(999999) == DONE && !d.ok() && d.attempts == 3, "given up after three");
    }
    // Refused at once (no outfit, or the request refused): nothing to release.
    {
        Dress d;
        d.built(false, 0);
        check(d.phase == Dress::START && d.at == 2000 && d.attempts == 1, "a failed build is tried again 2 s later");
        d.built(false, 2000, "the body could not be read");
        check(d.attempts == 2 && std::string(d.why) == "the body could not be read", "a build can say why it failed");
    }
    // The apply refused: released, then tried again.
    {
        Dress d;
        d.built(true, 0);
        d.polled(true);
        d.applied(false, 100);
        check(d.next(100) == RELEASE, "an apply refused releases the outfit");
        d.released(100);
        check(d.phase == Dress::START && d.attempts == 1, "and tries again");
    }
    // Items missing: passes again while each one helps, at most 4.
    {
        Dress d;
        uint64_t t = 0;
        int missingAfter[] = {6, 3, 3};
        for (int i = 0; i < 3; ++i) {
            check(d.next(t) == BUILD, i == 0 ? "pass 1" : i == 1 ? "pass 2: 6 were missing" : "pass 3: it helped (3 missing)");
            d.built(true, t);
            d.polled(true);
            d.applied(true, t + 100);
            d.verified(missingAfter[i]);
            t += 100 + Dress::kKeep;
            check(d.next(t) == RELEASE, "released after the keep");
            d.released(t);
        }
        check(d.next(t) == DONE && !d.ok() && d.pass == 3 && d.last == 3, "pass 3 did not help: done, 3 missing");
    }
    {
        Dress d;
        uint64_t t = 0;
        for (int i = 0; i < 4; ++i) {
            d.built(true, t);
            d.polled(true);
            d.applied(true, t);
            d.verified(4 - i);  // 4, 3, 2, 1 missing
            t += Dress::kKeep;
            d.released(t);
        }
        check(d.next(t) == DONE && d.pass == 4 && d.last == 1, "never more than 4 passes");
    }
    {
        Dress d;
        d.built(true, 0);
        d.polled(true);
        d.applied(true, 0);
        d.verified(-1);
        d.released(Dress::kKeep);
        check(d.next(Dress::kKeep) == DONE && d.ok() && d.pass == 1, "a copy that cannot be read back: applied once, left so");
    }
    {
        // Outfit asset references (NODE_OUTFIT_REF).
        Refs r;
        r.scale = 1.0f;
        r.refs.push_back({{0x1234ABCDu, 0x00000007u, 0xFF070404u}});
        r.refs.push_back({{0x0BADF00Du, 0x00000003u, 0xFF030404u}});
        auto d = packRefs(r);
        Refs got;
        check(d.size() == 8 + 24 && readRefs(d, got) && got == r, "asset references: packed and read back");
        check(got.refs[0].lo() == 0x000000071234ABCDull && got.refs[0].hi() == 0xFF070404ull, "a reference as the two cells IS_LOADED takes");
        std::vector<uint8_t> bad = d;
        bad.pop_back();
        check(!readRefs(bad, got), "a refs node of the wrong size is not read");
        bad = d;
        bad[0] = 2;
        check(!readRefs(bad, got), "another format is not read");
        bad = d;
        bad[1] = 0;
        bad.resize(8);
        check(!readRefs(bad, got), "a refs node with no reference is not read");
        check(!isNode(NODE_OUTFIT_REF) && NODE_OUTFIT_REF == 13, "node 13 is not one of the outfit list's");
        Refs mixed;
        mixed.refs.push_back({{0, 1, 0xFF070404u}});           // no hash
        mixed.refs.push_back({{5, 1, 0x00070404u}});           // not 0xFF on top
        mixed.refs.push_back({{5, 1, 0xFF070405u}});           // another kind
        mixed.refs.push_back(r.refs[0]);
        Refs kept = keepPlausible(mixed);
        check(kept.refs.size() == 1 && kept.refs[0] == r.refs[0], "only plausible references are kept");
        Refs many;
        for (int i = 0; i < 9; ++i) many.refs.push_back({{static_cast<uint32_t>(i + 1), 0, 0xFF070404u}});
        check(keepPlausible(many).refs.size() == static_cast<size_t>(kMaxRefs) && packRefs(many).size() == 8 + 12 * kMaxRefs,
              "at most 6 references");
    }
    {
        Refs r;
        r.scale = 1.0f;
        r.refs = {{{0x1234ABCDu, 7u, 0xFF070404u}}, {{0x0BADF00Du, 3u, 0xFF030404u}}};
        constexpr uint32_t build = 0xffffffffu;
        constexpr uint64_t model = 0x0123456789abcdefull;
        const auto token = refsToken(build, model, r);
        check(token == "v1:ffffffff:0123456789abcdef:010200000000803fcdab341207000000040407ff0df0ad0b03000000040403ff",
              "resource token preserves model, build, float and ordered references");
        check(refsToken(build, model, r) == token, "same outfit snapshot is deterministic");
        {
            Refs back;
            check(!refsFromToken(token, build, model, back) && back == r && back.scale == r.scale, "a snapshot reads back as it was taken");
            Refs kept = back;
            check(refsFromToken(token, build - 1, model, kept) && refsFromToken(token, build, model + 1, kept), "another build's or model's snapshot is refused");
            check(refsFromToken("", build, model, kept) && refsFromToken("v1:", build, model, kept) &&
                  refsFromToken(token.substr(0, token.size() - 1), build, model, kept) &&
                  refsFromToken(token.substr(0, token.size() - 24), build, model, kept) &&
                  refsFromToken(token + "00", build, model, kept) && refsFromToken(token + std::string(400, '0'), build, model, kept),
                  "a cut or padded snapshot is refused");
            std::string bad = token;
            bad[2] = '-';
            check(refsFromToken(bad, build, model, kept), "another format is refused");
            bad = token;
            bad[bad.size() - 1] = 'x';
            check(refsFromToken(bad, build, model, kept), "a snapshot that is not hex is refused");
            bad = token;
            bad[bad.size() - 1] = '0';  // the last reference's top byte: not one the game gives
            check(refsFromToken(bad, build, model, kept), "an implausible reference is refused");
            check(kept == r, "a refused snapshot leaves the output alone");
        }
        check(refsToken(build - 1, model, r) != token && refsToken(build, model + 1, r) != token, "token is bound to build and model");
        std::swap(r.refs[0], r.refs[1]);
        check(refsToken(build, model, r) != token, "order is meaningful");
        r.refs[1].w[2] = 0;
        check(refsToken(build, model, r).empty(), "invalid refs are refused rather than dropping parts of the look");
        r.refs.resize(1);
        r.scale = std::numeric_limits<float>::quiet_NaN();
        check(refsToken(build, model, r).empty(), "nonfinite scale is refused");
        r.scale = 1.0f;
        r.refs.resize(kMaxRefs + 1, r.refs[0]);
        check(refsToken(build, model, r).empty(), "oversize capture is refused rather than truncated");
        check(refsToken(build, model, {}).empty(), "empty capture is not a snapshot");
    }
    // A later pass with nothing to add is not applied: the copy stays as the pass before left it.
    {
        outfit::List want = list(31), worn = list(20), put = list(20);
        check(outfit::nothingToAdd(put, worn), "a pass of only worn items has nothing to add");
        check(!outfit::nothingToAdd(want, worn), "a pass with items the copy lacks has something to add");
        check(!outfit::nothingToAdd(outfit::List{}, worn), "an empty pass is not kept by this rule");
        outfit::Dress d(0);
        check(d.next(0) == outfit::BUILD, "pass 1 builds");
        d.built(true, 0);
        d.polled(true);
        d.applied(true, 100);
        d.verified(11);
        check(d.again, "11 missing after pass 1: another pass is due");
        d.released(100 + outfit::Dress::kKeep);
        check(d.next(100 + outfit::Dress::kKeep) == outfit::BUILD, "pass 2 would build");
        d.keep();
        check(d.next(100 + outfit::Dress::kKeep) == outfit::DONE && d.pass == 1 && d.last == 11 && !d.ok(),
              "kept: done after 1 pass, 11 missing, not counted as whole");
    }
    // What an outfit left off and goes on one piece at a time: a beard with no slot, a head the game refused.
    {
        const outfit::Item shirt{10, 1, 100}, beard{20, 1, 0}, head{30, 1, 300}, hatA{40, 1, 400}, hatB{41, 1, 400};
        const outfit::Item otherHead{31, 1, 300};
        outfit::List left = outfit::leftOff({shirt, beard, head}, {shirt});
        check(left.size() == 2 && left[0] == beard && left[1] == head, "the slotless beard and the refused head are left off");
        check(outfit::leftOff({shirt, beard}, {shirt, beard}).empty(), "nothing left off");
        left = outfit::leftOff({hatA, hatB}, {hatA});
        check(left.empty(), "the game chose one of two items for a slot: the other stays off");
        left = outfit::leftOff({head}, {otherHead});
        check(left.size() == 1 && left[0] == head, "a head that is not on the list does not keep the listed one off");
        check(outfit::leftOff({beard, beard, {0, 0, 0}}, {}).size() == 1, "once each, and never item 0");
        check(outfit::leftOff(list(60), {}).size() == outfit::kMaxLoose, "bounded");
    }
    // An asset asked for in the middle of a frame starts after the frame's own time.
    check(outfit::since(108, 100) == 0 && outfit::since(100, 163) == 63, "time since a start ahead of the frame is none");
    check(!outfit::refsExpired(108, 100) && !outfit::refsExpired(100, 15100) && outfit::refsExpired(100, 15101), "asset timeout");
    {
        uint8_t key[16];
        outfit::plainPieceKey(key, 0x378AD10Cu, 0, 1);
        const uint8_t want[16] = {0x0C, 0xD1, 0x8A, 0x37, 0x90, 0x1C, 0xE2, 0x44, 0x11, 0x04, 0x0F, 0xFF};
        check(std::memcmp(key, want, 16) == 0, "hand-made key: default pack, first body, every LOD");
        outfit::plainPieceKey(key, 1, 7, 0);
        check(key[0] == 1 && key[4] == 7 && key[8] == 1, "hand-made key: its own pack, second body");
    }
    printf("%s\n", fails ? "outfit_test: FAILED" : "outfit_test: all passed");
    return fails ? 1 : 0;
}
