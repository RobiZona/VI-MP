// The number on a police car: on its roof, its sides and its plate. Included by vimp.cpp after localplate.h, on the
// script thread.
//
// The game has no text per vehicle for it: the signs show the text of the mod item fitted in their slot, one of a fixed
// list of 150. So each text a script asks for borrows one item of the list, its text is written in the game's item data,
// and the vehicle gets the item. Vehicles with the same text share one. reset() puts every borrowed text back.
// The game draws the sign once, when the vehicle first gets a livery that has it: the text has to be there before, and a
// drawn sign keeps its text for as long as the vehicle lives.
// Layout and checks: docs/ENGINE-ADDRESSES.md, "Vehicle sign text".
#pragma once

namespace signtext {

constexpr uint32_t kSlot = 0x0DE015EA;  // sign_emg_number
constexpr size_t kLongest = 3;           // what fits on a roof
constexpr uint32_t kItems = 0x0AB83EB8, kItemBase = 0x0AB83EC0;
constexpr uint32_t kTextTrait = 0x48, kStickerTrait = 0x64;  // components whose record starts with short strings
constexpr uint64_t kItemInSlot = 0x5F92584040AFFA8Bull, kFit = 0xF8D9720AB9633C40ull, kTakeOff = 0xBAF45734DD937C4Eull;

// A short string in the game's data: up to 15 characters in place, the last byte 0x80 | length.
struct Short {
    char raw[16] = {};
    bool operator==(const Short& o) const { return std::memcmp(raw, o.raw, sizeof raw) == 0; }
    bool inlined() const { return (static_cast<uint8_t>(raw[15]) & 0xF0) == 0x80 && (raw[15] & 0x0F) != 0; }
    std::string text() const { return inlined() ? std::string(raw, raw[15] & 0x0F) : std::string{}; }
    static Short of(const std::string& s) {
        Short v;
        std::memcpy(v.raw, s.data(), s.size());
        v.raw[15] = static_cast<char>(0x80 | s.size());
        return v;
    }
};

// The font of these signs has capitals, digits and little else.
bool normalize(std::string& text) {
    if (text.empty() || text.size() > kLongest) return false;
    for (char& c : text) {
        if (c >= 'a' && c <= 'z') c = static_cast<char>(c - 'a' + 'A');
        if (!(c >= 'A' && c <= 'Z') && !(c >= '0' && c <= '9') && c != '-') return false;
    }
    return true;
}

struct Item {
    uint32_t hash = 0;
    Short own;                       // what the game had
    std::string text;                // what it holds now
    std::vector<uintptr_t> strings;  // every copy of it in the item's records
    uint64_t used = 0;
};

struct State {
    bool looked = false;
    std::vector<Item> items;
    std::vector<std::pair<Vehicle, uint32_t>> worn;  // the vehicles given a borrowed item
};
State state;

bool readU32(uintptr_t at, uint32_t& v) { return readBytes(at, &v, sizeof v); }

bool writeShort(uintptr_t at, const Short& v) {
    __try {
        std::memcpy(reinterpret_cast<void*>(at), v.raw, sizeof v.raw);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// The item's text and where each copy of it is. False for an item that is no text sign.
bool readItem(uintptr_t at, Item& item) {
    uint64_t components = 0, traits = 0;
    uint32_t count = 0;
    uint8_t flags[2] = {}, valid = 0;
    if (!readBytes(at + 0x19, &valid, 1) || valid != 1 || !readU32(at + 0x20, item.hash) || !readU32(at + 0x2C, count)
        || !readU64(at + 0x30, components) || !readU64(at + 0x50, traits) || !readBytes(at + 0x70, flags, 2)
        || count > 64 || count <= flags[0] || !plausiblePtr(components) || traits < 0x10000) return false;
    std::vector<std::pair<uintptr_t, Short>> found;
    for (uint32_t i = 0; i + flags[0] < count; ++i) {
        uint32_t trait = 0;
        uint64_t component = 0, record = 0;
        if (!readU32(traits + 4ull * (flags[1] + i), trait) || (trait != kTextTrait && trait != kStickerTrait)) continue;
        if (!readU64(components + 8ull * (flags[0] + i), component) || !plausiblePtr(component)
            || !readU64(component + 0x10, record) || !plausiblePtr(record)) return false;
        // A sticker holds a prefix and its text; the plain text component starts with the text and ends after it.
        for (uint32_t off = 0x10; off <= (trait == kTextTrait ? 0x10u : 0x30u); off += 0x10) {
            Short s;
            if (!readBytes(record + off, s.raw, sizeof s.raw)) return false;
            if (s.inlined()) found.push_back({record + off, s});
        }
    }
    if (found.empty()) return false;
    // The text itself is the longest string of the item: "L" beside "558".
    const Short* text = &found[0].second;
    for (const auto& f : found) if (f.second.text().size() > text->text().size()) text = &f.second;
    item.own = *text;
    item.text = text->text();
    for (const auto& f : found) if (f.second == item.own) item.strings.push_back(f.first);
    return true;
}

// The game's list, read once: its items never move while it runs.
bool look(uintptr_t base) {
    if (state.looked) return !state.items.empty();
    uint64_t list = 0, heap = 0, offsets = 0;
    uint32_t count = 0;
    if (!readU64(base + kItems, list) || !readU64(base + kItemBase, heap) || !plausiblePtr(list) || !heap
        || !readU32(list + 0x14, count) || !readU64(list + 0x18, offsets) || !count || count > 200000) return false;
    std::vector<uint32_t> at(count);
    if (!readBytes(offsets, at.data(), 4ull * count)) return false;
    state.looked = true;
    for (uint32_t off : at) {
        uint64_t meta = 0;
        uint32_t slot = 0;
        if (!off || !readU64(heap + off + 0x10, meta) || !plausiblePtr(meta) || !readU32(meta + 0x0C, slot)) continue;
        Item item;
        if (slot == kSlot && readItem(heap + off, item)) state.items.push_back(std::move(item));
    }
    logf("signs: %zu numbers in the game's list", state.items.size());
    return !state.items.empty();
}

bool setText(Item& item, const Short& value) {
    for (uintptr_t at : item.strings) {
        Short now;
        if (!writeShort(at, value) || !readBytes(at, now.raw, sizeof now.raw) || !(now == value)) return false;
    }
    item.text = value.text();
    return true;
}

// The fit and remove natives read through the vehicle's mod component without checking it, holding the game's script
// lock: a fault there, even a guarded one, would leave the lock taken.
bool hasMods(uintptr_t base, Vehicle v) {
    uintptr_t object = 0;
    uint32_t id = 0;
    if (!headMatches(base, vsync::kLookComp) || !headMatches(base, kObjectFromRef) || !vehicleObject(v, object, id)) return false;
    return vsync::lookComp(id) >= 0x10000;
}

uint32_t inSlot(Vehicle v) {
    const uint32_t item = vh::invoke<uint32_t>(kItemInSlot, v, static_cast<uint64_t>(kSlot));
    return item == kSlot || item == 0xFFFFFFFF ? 0 : item;  // neither is an item: the vehicle could not be resolved
}

void fit(Vehicle v, uint32_t item) { vh::invoke<void>(kFit, v, static_cast<uint64_t>(item)); }
void takeOff(Vehicle v, uint32_t item) { vh::invoke<void>(kTakeOff, v, static_cast<uint64_t>(item)); }

// An item that shows `text`: one that already does, else the one unused for longest.
Item* borrow(const std::string& text, uint64_t now) {
    Item* best = nullptr;
    for (Item& item : state.items) {
        if (item.text == text) {
            item.used = now;
            return &item;
        }
        const bool worn = std::any_of(state.worn.begin(), state.worn.end(), [&](const auto& w) { return w.second == item.hash; });
        if (!worn && (!best || item.used < best->used)) best = &item;
    }
    if (!best || !setText(*best, Short::of(text))) return nullptr;
    best->used = now;
    return best;
}

template <class Gone>
void dropWorn(Gone gone) {
    state.worn.erase(std::remove_if(state.worn.begin(), state.worn.end(), gone), state.worn.end());
}

// For scripts. An empty `text` reads. false: no vehicle, no number on it, a text it cannot show, or every item is worn.
bool script(Vehicle v, const std::string& text, std::string& actual) {
    const uintptr_t base = reinterpret_cast<uintptr_t>(getGameBase());
    if (!base || getGameVersion() != 1794606036u || !v.valid() || !ENTITY::DOES_ENTITY_EXIST(v)
        || !ENTITY::IS_ENTITY_A_VEHICLE(v) || !hasMods(base, v) || !look(base)) return false;
    const uint32_t fitted = inSlot(v);
    if (text.empty()) {
        for (const Item& item : state.items) if (fitted && item.hash == fitted) actual = item.text;
        return !actual.empty();
    }
    std::string wanted = text;
    if (!normalize(wanted)) return false;
    dropWorn([](const auto& w) { return !ENTITY::DOES_ENTITY_EXIST(w.first); });
    Item* item = borrow(wanted, GetTickCount64());
    if (!item) return false;
    dropWorn([&](const auto& w) { return !(w.first != v); });
    state.worn.push_back({v, item->hash});
    if (fitted && fitted != item->hash) takeOff(v, fitted);
    if (fitted != item->hash) fit(v, item->hash);
    actual = wanted;
    return true;
}

// Leaving a server: the game's own numbers again.
void reset() {
    unsigned back = 0;
    for (Item& item : state.items)
        if (item.text != item.own.text() && setText(item, item.own)) { item.used = 0; ++back; }
    if (back) logf("signs: %u texts put back", back);
    state.worn.clear();
}
}  // namespace signtext
