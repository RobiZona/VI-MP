// signtext.h over a made-up item list laid out as the game's: no game, no ViceHook.
#include <windows.h>

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <memory>
#include <string>
#include <utility>
#include <vector>

namespace {
void check(bool ok, const char* what) {
    if (ok) return;
    std::fprintf(stderr, "FAIL %s\n", what);
    std::exit(1);
}

struct Vehicle {
    int id = 0;
    bool valid() const { return id != 0; }
    bool operator!=(Vehicle o) const { return id != o.id; }
};
std::map<int, std::map<uint32_t, uint32_t>> cars;  // vehicle -> slot -> item
std::map<uint32_t, uint32_t> slotOf;
std::vector<std::string> calls;
unsigned version = 1794606036u;
uintptr_t gameBase = 0;
void* getGameBase() { return reinterpret_cast<void*>(gameBase); }
unsigned getGameVersion() { return version; }
void logf(const char*, ...) {}
bool plausiblePtr(uint64_t v) { return v > 0x10000 && (v & 7) == 0; }
bool readBytes(uintptr_t a, void* out, size_t n) {
    __try {
        std::memcpy(out, reinterpret_cast<const void*>(a), n);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}
bool readU64(uintptr_t a, uint64_t& v) { return readBytes(a, &v, sizeof v); }
struct GameFn { uint32_t rva; };
int noMods = 0;  // a vehicle without the mod component
constexpr GameFn kObjectFromRef{};
namespace vsync {
constexpr GameFn kLookComp{};
uint64_t lookComp(uint32_t id) { return id == static_cast<uint32_t>(noMods) ? 0 : 0x20000; }
}
bool headMatches(uintptr_t, const GameFn&) { return true; }
bool vehicleObject(Vehicle v, uintptr_t&, uint32_t& id) { id = static_cast<uint32_t>(v.id); return true; }
namespace ENTITY {
bool DOES_ENTITY_EXIST(Vehicle v) { return cars.count(v.id) != 0; }
bool IS_ENTITY_A_VEHICLE(Vehicle v) { return v.id != 9; }
}
namespace vh {
template <class R>
R invoke(uint64_t native, Vehicle v, uint64_t arg) {
    const uint32_t a = static_cast<uint32_t>(arg);
    auto& car = cars[v.id];
    if (native == 0x5F92584040AFFA8Bull) {
        if constexpr (!std::is_void_v<R>) return car.count(a) ? static_cast<R>(car[a]) : R{};
    } else {
        const bool on = native == 0xF8D9720AB9633C40ull;
        calls.push_back((on ? "+" : "-") + std::to_string(a));
        if (on) car[slotOf[a]] = a; else car.erase(slotOf[a]);
    }
    if constexpr (!std::is_void_v<R>) return R{};
}
}

#include "signtext.h"

// ---- the made-up list
struct Record { alignas(8) uint8_t b[0x40] = {}; };
struct Part { uint64_t table, flags, record; };
struct Entry { alignas(8) uint8_t b[0x80] = {}; };
struct Meta { alignas(8) uint8_t b[0x20] = {}; };
struct Fake {
    std::vector<std::unique_ptr<Record>> records;
    std::vector<std::unique_ptr<Part>> parts;
    std::vector<std::unique_ptr<Meta>> metas;
    std::vector<std::unique_ptr<uint64_t[]>> lists;
    std::vector<std::unique_ptr<uint32_t[]>> traits;
    std::vector<Entry> entries = std::vector<Entry>(8);
    std::vector<uint32_t> offsets;
    Entry list;
    uint64_t globals[2] = {};

    void add(uint32_t hash, uint32_t slot, const std::vector<std::pair<uint32_t, std::vector<std::string>>>& comps) {
        const uint8_t skip = 1;  // items share arrays: the first entry is another item's
        lists.push_back(std::make_unique<uint64_t[]>(comps.size() + skip));
        traits.push_back(std::make_unique<uint32_t[]>(comps.size() + skip));
        traits.back()[0] = signtext::kTextTrait;
        for (size_t i = 0; i < comps.size(); ++i) {
            records.push_back(std::make_unique<Record>());
            for (size_t s = 0; s < comps[i].second.size(); ++s) {
                const auto v = signtext::Short::of(comps[i].second[s]);
                std::memcpy(records.back()->b + 0x10 + 0x10 * s, v.raw, 16);
            }
            parts.push_back(std::make_unique<Part>(Part{0, 0, reinterpret_cast<uint64_t>(records.back()->b)}));
            lists.back()[i + skip] = reinterpret_cast<uint64_t>(parts.back().get());
            traits.back()[i + skip] = comps[i].first;
        }
        metas.push_back(std::make_unique<Meta>());
        std::memcpy(metas.back()->b + 0x0C, &slot, 4);
        const size_t n = offsets.size() + 1;  // offset 0 is an empty place in the game's list
        uint8_t* e = entries[n].b;
        const uint64_t meta = reinterpret_cast<uint64_t>(metas.back()->b), l = reinterpret_cast<uint64_t>(lists.back().get());
        const uint64_t t = reinterpret_cast<uint64_t>(traits.back().get());
        const uint32_t count = static_cast<uint32_t>(comps.size()) + skip;
        std::memcpy(e + 0x10, &meta, 8);
        e[0x19] = 1;
        std::memcpy(e + 0x20, &hash, 4);
        std::memcpy(e + 0x2C, &count, 4);
        std::memcpy(e + 0x30, &l, 8);
        std::memcpy(e + 0x50, &t, 8);
        e[0x70] = e[0x71] = skip;
        offsets.push_back(static_cast<uint32_t>(n * sizeof(Entry)));
        slotOf[hash] = slot;
    }
    void publish() {
        offsets.push_back(0);
        const uint32_t count = static_cast<uint32_t>(offsets.size());
        const uint64_t at = reinterpret_cast<uint64_t>(offsets.data());
        std::memcpy(list.b + 0x14, &count, 4);
        std::memcpy(list.b + 0x18, &at, 8);
        globals[0] = reinterpret_cast<uint64_t>(list.b);
        globals[1] = reinterpret_cast<uint64_t>(entries.data());
        gameBase = reinterpret_cast<uintptr_t>(globals) - signtext::kItems;
    }
    std::string at(size_t record, size_t string) const {
        signtext::Short s;
        std::memcpy(s.raw, records[record]->b + 0x10 + 0x10 * string, 16);
        return s.text();
    }
};

constexpr uint32_t kNumber = 0x0DE015EA, kLivery = 0x805D8F10;
bool set(int car, const char* text) {
    std::string actual;
    return signtext::script({car}, text, actual);
}
std::string get(int car) {
    std::string actual;
    return signtext::script({car}, {}, actual) ? actual : "nil";
}
}  // namespace

int main() {
    Fake f;
    f.add(1, kNumber, {{0x64, {"", "L", "558"}}, {0x64, {"558"}}, {0x48, {"558", "", "774"}}});
    f.add(2, kNumber, {{0x64, {"", "L", "774"}}, {0x64, {"774"}}, {0x48, {"774", "", "429"}}});
    f.add(4, 0x1234, {{0x48, {"NOT ONE"}}});
    f.add(5, kNumber, {{0x6A, {"555"}}});  // no text in it: not a sign the client can write
    f.publish();
    slotOf[70] = kLivery;
    cars[1] = {{kLivery, 70}, {kNumber, 1}};
    cars[2] = {{kLivery, 70}};
    cars[3] = {};

    check(!set(0, "041") && !set(8, "041") && !set(9, "041"), "no vehicle, not a vehicle");
    check(!set(1, "1234") && !set(1, " 1") && !set(1, "1_2"), "text the number cannot show");
    version = 1;
    check(!set(1, "041") && get(1) == "nil", "another game build");
    version = 1794606036u;
    check(get(1) == "558" && get(2) == "nil", "read what the game put there");

    check(set(1, "a41") && get(1) == "A41" && cars[1][kLivery] == 70 && calls.empty(), "the item the car has is rewritten");
    const uint32_t used = cars[1][kNumber];
    const size_t rec = used == 1 ? 0 : 3;
    check(f.at(rec, 2) == "A41" && f.at(rec + 1, 0) == "A41" && f.at(rec + 2, 0) == "A41", "every copy of the text");
    check(f.at(rec, 1) == "L" && f.at(rec + 2, 2) == (used == 1 ? "774" : "429"), "neither the prefix nor what follows");

    calls.clear();
    check(set(2, "A41") == true, "the same text again");
    check(cars[2][kNumber] == used, "shares the item");
    check(set(2, "007") && set(1, "A41"), "a second text");
    check(get(1) == "A41" && get(2) == "007" && cars[2][kNumber] != used, "takes another item and leaves the first car's");
    cars[4] = {{kLivery, 70}};
    check(!set(4, "008"), "every item is worn");
    cars.erase(2);
    check(set(4, "008"), "a car that is gone gives its item back");
    check(set(4, "A41"), "a newer text wins");
    check(get(4) == "A41" && cars[4][kLivery] == 70, "and the livery is not touched");

    noMods = 4;
    calls.clear();
    check(!set(4, "777") && calls.empty(), "a vehicle without the mod component");
    noMods = 0;
    check(set(4, "777"), "with it");

    signtext::reset();
    check(f.at(1, 0) == "558" && f.at(4, 0) == "774" && f.at(0, 1) == "L", "the game's own texts are back");
    check(signtext::state.worn.empty(), "nothing left to do");
    std::puts("signtext passed");
    return 0;
}
