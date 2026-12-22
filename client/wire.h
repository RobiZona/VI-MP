// The VI:MP wire protocol, version 2, in C++ (the reference is proto/src/lib.rs; docs/PROTOCOL.md).
// No game and no socket here: vimp.cpp uses it in the game, wire_test.cpp against a real server.
#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <deque>
#include <map>
#include <string>
#include <utility>
#include <vector>

namespace wire {

// ---- protocol (same as proto/src/lib.rs) -------------------------------------------------------
constexpr uint16_t kVersion = 2;
constexpr uint8_t KIND_HELLO_PLATES = 64;
constexpr uint8_t NODE_PLATE = 26;
enum : uint8_t {
    HELLO = 1, MOVE = 2, BYE = 3, PING = 4, PONG = 5,
    WELCOME = 10, REFUSE = 11, SNAPSHOT = 12, CONNECTING = 16, REL = 20, ACK = 21,
    REL_BATCH = 22, TOKEN_WRAP = 23, SNAPSHOT_QUANT = 24, GLOBAL_BLIPS = 25,
};
enum : uint8_t { SNAP_SPIN = 1, SNAP_ACK = 2 };
enum : uint8_t {
    Q_POS = 1 << 0, Q_POS_DELTA = 1 << 1, Q_HEADING = 1 << 2, Q_VEL = 1 << 3,
    Q_FLAGS = 1 << 4, Q_ROT = 1 << 5, Q_SPIN = 1 << 6,
};
enum : uint8_t {
    NET_BATCH = 1 << 0, NET_QUANT = 1 << 1, NET_DELTA = 1 << 2, NET_TOKEN = 1 << 3,
    NET_PLAYER_BASELINE = 1 << 4,
};
enum : uint8_t { ITEM_ENTITY = 1, ITEM_GONE = 2, ITEM_NODE = 3, ITEM_EVENT = 4, ITEM_CLAIM = 5, ITEM_BLOB = 6, ITEM_PLAYER_BASELINE = 7 };
enum : uint8_t { ENTITY_PLAYER = 1, ENTITY_VEHICLE = 2, ENTITY_PED = 3 };
// Reliable blobs, not the small legacy NODE_VEH_DAMAGE. See proto/src/blob.rs.
constexpr uint8_t KIND_HELLO_DEFORMATION = 65, KIND_DEFORMATION = 66;
// C12: windows and tyres broken on a copy go to the car's owner (proto/src/blob.rs).
constexpr uint8_t KIND_HELLO_VEH_HITS = 68, KIND_VEH_HIT = 69;
constexpr size_t kMaxDeformation = 8 + 24 + 256 * 2 + 2048 * 12;

inline std::vector<uint8_t> deformation(uint16_t net, uint16_t epoch, uint32_t revision, const std::string& shape) {
    std::vector<uint8_t> data(8 + shape.size());
    std::memcpy(data.data(), &net, 2);
    std::memcpy(data.data() + 2, &epoch, 2);
    std::memcpy(data.data() + 4, &revision, 4);
    std::memcpy(data.data() + 8, shape.data(), shape.size());
    return data;
}
enum : uint8_t { NODE_IDENTITY = 1, NODE_APPEARANCE = 2, NODE_WEAPON = 3, NODE_VEHICLE = 4, NODE_HEALTH = 5 };
enum : uint8_t { EVENT_JUMP = 1, EVENT_ENTER_VEHICLE = 2, EVENT_LEAVE_VEHICLE = 3, EVENT_SHOOT = 4 };
// EVENT_TELEPORT (10): f32 x, y, z, where its player was put (blend.h; teleport_mark).
constexpr uint8_t EVENT_TELEPORT = 10;
constexpr size_t kMaxData = 200;
constexpr float kSpinMax = 32.767f;

// N12: wrap / unwrap a datagram with a 4-byte session token (TOKEN_WRAP).
inline std::vector<uint8_t> wrapToken(uint32_t token, const std::vector<uint8_t>& dgram) {
    if (dgram.size() < 3 || dgram[0] != 'V' || dgram[1] != 'M') return dgram;
    std::vector<uint8_t> out;
    out.reserve(dgram.size() + 5);
    out.push_back('V');
    out.push_back('M');
    out.push_back(TOKEN_WRAP);
    uint8_t raw[4];
    std::memcpy(raw, &token, 4);
    out.insert(out.end(), raw, raw + 4);
    out.insert(out.end(), dgram.begin() + 2, dgram.end());
    return out;
}

inline bool unwrapToken(const uint8_t* b, size_t n, uint32_t& token, std::vector<uint8_t>& inner) {
    if (n < 8 || b[0] != 'V' || b[1] != 'M' || b[2] != TOKEN_WRAP) return false;
    std::memcpy(&token, b + 3, 4);
    inner.clear();
    inner.reserve(n - 5);
    inner.push_back('V');
    inner.push_back('M');
    inner.insert(inner.end(), b + 7, b + n);
    return true;
}

// `a - b` for shared-clock times (wrapping u32 milliseconds).
int32_t tdiff(uint32_t a, uint32_t b) { return static_cast<int32_t>(a - b); }

struct Pose {
    float pos[3] = {0, 0, 0};
    float heading = 0;
    float vel[3] = {0, 0, 0};
    uint8_t flags = 0;
    float rot[2] = {0, 0};  // pitch, roll (radians, as the game gives them): a vehicle on a slope
    // How fast pitch, roll and heading turn (rad/s), as the vehicle's owner measured them. Not in the 37 bytes of
    // pose(): spin() writes it after a vehicle MOVE's epoch, and a snapshot carries it in its tail. hasSpin false: a
    // ped, or from an older client.
    bool hasSpin = false;
    float spin[3] = {0, 0, 0};
};

// What a reliable message carries (proto/src/lib.rs, Item). Only the fields of its kind are used.
struct Item {
    uint8_t kind = 0;
    uint16_t net = 0, owner = 0, local = 0;
    uint8_t entityKind = 0, node = 0, event = 0;
    uint8_t blobKind = 0, more = 0;  // ITEM_BLOB: a piece of a blob (proto/src/blob.rs)
    uint16_t version = 0;
    uint32_t t = 0;
    std::vector<uint8_t> data;
    Pose baseline;
};

struct Writer {
    std::vector<uint8_t> b;
    explicit Writer(uint8_t type) { b = {'V', 'M', type}; }
    template <typename T> void put(T v) {
        uint8_t raw[sizeof(T)];
        std::memcpy(raw, &v, sizeof(T));
        b.insert(b.end(), raw, raw + sizeof(T));
    }
    void str(const std::string& s) {
        size_t n = s.size() > 32 ? 32 : s.size();
        put<uint8_t>(static_cast<uint8_t>(n));
        b.insert(b.end(), s.begin(), s.begin() + n);
    }
    void pose(const Pose& p) {
        for (float v : p.pos) put(v);
        put(p.heading);
        for (float v : p.vel) put(v);
        put(p.flags);
        put(p.rot[0]);
        put(p.rot[1]);
    }
    void spin(const float s[3]) {
        for (int k = 0; k < 3; ++k) {
            float v = std::isfinite(s[k]) ? std::max(-kSpinMax, std::min(s[k], kSpinMax)) : 0.0f;
            put<int16_t>(static_cast<int16_t>(std::lround(v * 1000.0f)));
        }
    }
    void bytes(const std::vector<uint8_t>& d) {
        size_t n = d.size() > kMaxData ? kMaxData : d.size();
        put<uint8_t>(static_cast<uint8_t>(n));
        b.insert(b.end(), d.begin(), d.begin() + n);
    }
    void item(const Item& it) {
        put(it.kind);
        switch (it.kind) {
        case ITEM_ENTITY: put(it.net); put(it.owner); put(it.entityKind); put(it.local); break;
        case ITEM_PLAYER_BASELINE: put(it.net); put(it.t); pose(it.baseline); break;
        case ITEM_GONE: put(it.net); break;
        case ITEM_NODE: put(it.net); put(it.node); put(it.version); bytes(it.data); break;
        case ITEM_EVENT: put(it.net); put(it.t); put(it.event); bytes(it.data); break;
        case ITEM_CLAIM: put(it.local); put(it.entityKind); break;
        case ITEM_BLOB: put(it.blobKind); put(it.more); bytes(it.data); break;
        }
    }
};

struct Reader {
    const uint8_t* p;
    size_t n;
    bool ok = true;
    template <typename T> T get() {
        T v{};
        if (n < sizeof(T)) { ok = false; return v; }
        std::memcpy(&v, p, sizeof(T));
        p += sizeof(T);
        n -= sizeof(T);
        return v;
    }
    float f() {
        float v = get<float>();
        if (!std::isfinite(v)) ok = false;
        return v;
    }
    std::string str() {
        uint8_t len = get<uint8_t>();
        if (!ok || len > 32 || n < len) { ok = false; return {}; }
        std::string s(reinterpret_cast<const char*>(p), len);
        p += len;
        n -= len;
        return s;
    }
    Pose pose() {
        Pose q;
        for (float& v : q.pos) v = f();
        q.heading = f();
        for (float& v : q.vel) v = f();
        q.flags = get<uint8_t>();
        q.rot[0] = f();
        q.rot[1] = f();
        return q;
    }
    void spin(float out[3]) {
        for (int k = 0; k < 3; ++k) out[k] = static_cast<float>(get<int16_t>()) / 1000.0f;
    }
    std::vector<uint8_t> bytes() {
        uint8_t len = get<uint8_t>();
        if (!ok || len > kMaxData || n < len) { ok = false; return {}; }
        std::vector<uint8_t> d(p, p + len);
        p += len;
        n -= len;
        return d;
    }
    Item item() {
        Item it;
        it.kind = get<uint8_t>();
        switch (it.kind) {
        case ITEM_ENTITY: it.net = get<uint16_t>(); it.owner = get<uint16_t>(); it.entityKind = get<uint8_t>(); it.local = get<uint16_t>(); break;
        case ITEM_PLAYER_BASELINE: it.net = get<uint16_t>(); it.t = get<uint32_t>(); it.baseline = pose(); break;
        case ITEM_GONE: it.net = get<uint16_t>(); break;
        case ITEM_NODE: it.net = get<uint16_t>(); it.node = get<uint8_t>(); it.version = get<uint16_t>(); it.data = bytes(); break;
        case ITEM_EVENT: it.net = get<uint16_t>(); it.t = get<uint32_t>(); it.event = get<uint8_t>(); it.data = bytes(); break;
        case ITEM_CLAIM: it.local = get<uint16_t>(); it.entityKind = get<uint8_t>(); break;
        case ITEM_BLOB: it.blobKind = get<uint8_t>(); it.more = get<uint8_t>(); it.data = bytes(); break;
        default: ok = false;
        }
        return it;
    }
};

inline size_t itemWireSize(const Item& it) {
    switch (it.kind) {
    case ITEM_ENTITY: return 1 + 2 + 2 + 1 + 2;
    case ITEM_GONE: return 1 + 2;
    case ITEM_PLAYER_BASELINE: return 1 + 2 + 4 + 37;
    case ITEM_NODE: return 1 + 2 + 1 + 2 + 1 + std::min(it.data.size(), kMaxData);
    case ITEM_EVENT: return 1 + 2 + 4 + 1 + 1 + std::min(it.data.size(), kMaxData);
    case ITEM_CLAIM: return 1 + 2 + 1;
    case ITEM_BLOB: return 1 + 1 + 1 + 1 + std::min(it.data.size(), kMaxData);
    default: return 1;
    }
}

// N3/N4: SNAPSHOT_QUANT decoder matching proto/src/lib.rs (`decode_snapshot_quant`) and proto/src/client.rs.
struct QuantEntry {
    uint16_t net = 0;
    uint32_t t = 0;
    Pose pose;
};

struct QuantDecoder {
    std::deque<std::pair<uint32_t, std::map<uint16_t, Pose>>> history;
    uint32_t lastSnapTick = 0;
    bool hasSnapTick = false;

    void reset() {
        history.clear();
        lastSnapTick = 0;
        hasSnapTick = false;
    }

    bool lookup(uint32_t baseTick, uint16_t net, Pose& out) const {
        for (auto it = history.rbegin(); it != history.rend(); ++it) {
            if (it->first == baseTick) {
                auto f = it->second.find(net);
                if (f != it->second.end()) {
                    out = f->second;
                    return true;
                }
                return false;
            }
        }
        return false;
    }

    bool decode(const uint8_t* b, size_t n, uint32_t& tickOut, bool& hasAck, uint32_t& ackUpto, uint32_t& ackMask,
                std::vector<QuantEntry>& out) {
        out.clear();
        hasAck = false;
        ackUpto = ackMask = 0;
        if (n < 9 || b[0] != 'V' || b[1] != 'M' || b[2] != SNAPSHOT_QUANT) return false;
        Reader r{b + 3, n - 3};
        tickOut = r.get<uint32_t>();
        uint8_t count = r.get<uint8_t>();
        uint8_t flags = r.get<uint8_t>();
        if (flags & 1) {
            hasAck = true;
            ackUpto = r.get<uint32_t>();
            ackMask = r.get<uint32_t>();
        }
        uint32_t baseTick = (flags & 2) ? r.get<uint32_t>() : 0;
        if (!r.ok) return false;
        auto readI24 = [&]() -> int32_t {
            if (r.n < 3) {
                r.ok = false;
                return 0;
            }
            int32_t v = static_cast<int32_t>(r.p[0]) | (static_cast<int32_t>(r.p[1]) << 8) | (static_cast<int32_t>(r.p[2]) << 16);
            if (v & 0x800000) v |= ~0xFFFFFF;
            r.p += 3;
            r.n -= 3;
            return v;
        };
        std::map<uint16_t, Pose> snapMap;
        if (baseTick != 0) {
            for (auto it = history.rbegin(); it != history.rend(); ++it) {
                if (it->first == baseTick) {
                    snapMap = it->second;
                    break;
                }
            }
        }
        out.reserve(count);
        for (uint8_t i = 0; i < count && r.ok; ++i) {
            uint16_t net = r.get<uint16_t>();
            uint32_t t = r.get<uint32_t>();
            uint8_t mask = r.get<uint8_t>();
            Pose p{};
            if (baseTick != 0) lookup(baseTick, net, p);
            if (mask & Q_POS) {
                p.pos[0] = static_cast<float>(readI24()) / 1000.0f;
                p.pos[1] = static_cast<float>(readI24()) / 1000.0f;
                p.pos[2] = static_cast<float>(readI24()) / 1000.0f;
            } else if (mask & Q_POS_DELTA) {
                p.pos[0] += static_cast<float>(r.get<int16_t>()) / 1000.0f;
                p.pos[1] += static_cast<float>(r.get<int16_t>()) / 1000.0f;
                p.pos[2] += static_cast<float>(r.get<int16_t>()) / 1000.0f;
            }
            if (mask & Q_HEADING) p.heading = static_cast<float>(r.get<uint16_t>()) * (360.0f / 65536.0f);
            if (mask & Q_VEL) {
                p.vel[0] = static_cast<float>(r.get<int16_t>()) / 100.0f;
                p.vel[1] = static_cast<float>(r.get<int16_t>()) / 100.0f;
                p.vel[2] = static_cast<float>(r.get<int16_t>()) / 100.0f;
            }
            if (mask & Q_FLAGS) p.flags = r.get<uint8_t>();
            if (mask & Q_ROT) {
                p.rot[0] = static_cast<float>(r.get<int16_t>()) / 100.0f;
                p.rot[1] = static_cast<float>(r.get<int16_t>()) / 100.0f;
            }
            if (mask & Q_SPIN) {
                p.hasSpin = true;
                r.spin(p.spin);
            }
            if (!r.ok) return false;
            snapMap[net] = p;
            out.push_back(QuantEntry{net, t, p});
        }
        if (!r.ok) return false;
        lastSnapTick = tickOut;
        hasSnapTick = true;
        if (!history.empty() && history.back().first == tickOut) {
            for (const auto& e : out) history.back().second[e.net] = e.pose;
        } else {
            history.push_back({tickOut, std::move(snapMap)});
            while (history.size() > 128) history.pop_front();
        }
        return true;
    }
};

// The reliable channel (proto/src/lib.rs, RelSend and RelRecv): items numbered from 1, sent
// again until an ACK covers them; the receiver hands them over once, in order. The wait before an item goes again
// follows the round trip measured from acks (twice it plus 30 ms, 60 to 200 ms; adaptive=false: 200 ms): a lost
// item holds back every item after it, and on a 40 ms round trip that was 200 ms, now 110.
struct RelSend {
    uint32_t next = 1;
    uint32_t resent = 0;  // items sent again (no ack in time), for the client's "net:" line
    std::map<uint32_t, std::pair<Item, uint64_t>> pending;  // seq -> item, when last sent (0: never)
    std::map<uint32_t, uint64_t> firstSent;                  // items sent only once: when (they measure the round trip)
    double srtt = -1;                                        // smoothed round trip, ms (-1: none yet)
    double rttvar = -1;                                      // N2: RFC 6298 RTT variance
    bool adaptive = true;
    bool rtoMode = false;                                    // N2: srtt + 4*rttvar
    bool fastRetransmit = false;                             // N2: resend immediately on ACK mask hole
    uint32_t fastResents = 0;
    std::map<uint32_t, uint64_t> fastDue;
    uint64_t resendMs = 200, minResendMs = 60;
    uint32_t push(const Item& it) {
        pending[next] = {it, 0};
        return next++;
    }
    uint64_t resendAfter() const {
        if (rtoMode && srtt >= 0) {
            double rto = rttvar >= 0 ? srtt + 4.0 * rttvar : srtt * 2.0;
            uint64_t w = static_cast<uint64_t>(std::lround(rto));
            return w < 40 ? 40 : w > 500 ? 500 : w;
        }
        if (!adaptive || srtt < 0) return resendMs;
        uint64_t w = static_cast<uint64_t>(srtt * 2.0) + 30;
        return w < minResendMs ? minResendMs : w > resendMs ? resendMs : w;
    }
    template <typename F> void due(uint64_t now, size_t max, F send) {
        size_t n = 0;
        uint64_t wait = resendAfter();
        uint64_t fastCool = srtt >= 0 ? static_cast<uint64_t>(std::max(25.0, std::min(150.0, srtt * 0.6))) : 40;
        for (auto& [seq, e] : pending) {
            if (n >= max) break;
            if (e.second) {
                auto fi = fastDue.find(seq);
                bool isFast = fastRetransmit && fi != fastDue.end() && now >= fi->second && (now - e.second) >= fastCool;
                if (!isFast && now - e.second < wait) continue;
                ++resent;
                if (isFast) {
                    ++fastResents;
                    fastDue.erase(fi);
                }
                firstSent.erase(seq);
            } else {
                firstSent[seq] = now;
            }
            e.second = now ? now : 1;
            Writer w(REL);
            w.put<uint32_t>(seq);
            w.item(e.first);
            send(w);
            ++n;
        }
    }
    // N1: Packs due items into REL_BATCH datagrams up to maxBytes with piggybacked ACK (ackUpto, ackMask).
    // Returns number of batch datagrams emitted.
    template <typename F>
    size_t dueBatches(uint64_t now, size_t maxItems, size_t maxBytes, uint32_t ackUpto, uint32_t ackMask, F send) {
        std::vector<std::pair<uint32_t, const Item*>> picked;
        uint64_t wait = resendAfter();
        uint64_t fastCool = srtt >= 0 ? static_cast<uint64_t>(std::max(25.0, std::min(150.0, srtt * 0.6))) : 40;
        for (auto& [seq, e] : pending) {
            if (picked.size() >= maxItems) break;
            if (e.second) {
                auto fi = fastDue.find(seq);
                bool isFast = fastRetransmit && fi != fastDue.end() && now >= fi->second && (now - e.second) >= fastCool;
                if (!isFast && now - e.second < wait) continue;
                ++resent;
                if (isFast) {
                    ++fastResents;
                    fastDue.erase(fi);
                }
                firstSent.erase(seq);
            } else {
                firstSent[seq] = now;
            }
            e.second = now ? now : 1;
            picked.push_back({seq, &e.first});
        }
        if (picked.empty()) return 0;
        if (maxBytes < 256) maxBytes = 256;
        size_t sentBatches = 0;
        size_t idx = 0;
        while (idx < picked.size()) {
            Writer w(REL_BATCH);
            w.put<uint32_t>(ackUpto);
            w.put<uint32_t>(ackMask);
            size_t countAt = w.b.size();
            w.put<uint8_t>(0);
            uint8_t count = 0;
            while (idx < picked.size() && count < 255) {
                size_t need = 4 + itemWireSize(*picked[idx].second);
                if (count > 0 && w.b.size() + need > maxBytes) break;
                w.put<uint32_t>(picked[idx].first);
                w.item(*picked[idx].second);
                ++count;
                ++idx;
            }
            w.b[countAt] = count;
            send(w);
            ++sentBatches;
        }
        return sentBatches;
    }
    void ackOne(uint32_t seq, uint64_t now) {
        fastDue.erase(seq);
        if (!pending.erase(seq)) return;
        auto f = firstSent.find(seq);
        if (f == firstSent.end()) return;
        if (now) {
            double rtt = static_cast<double>(now - f->second);
            if (srtt < 0) {
                srtt = rtt;
                rttvar = rtt * 0.5;
            } else {
                rttvar = rttvar < 0 ? std::fabs(srtt - rtt) : rttvar * 0.75 + std::fabs(srtt - rtt) * 0.25;
                srtt = srtt * 0.875 + rtt * 0.125;
            }
        }
        firstSent.erase(f);
    }
    // now 0: no round trip sample (an older caller).
    void onAck(uint32_t upto, uint32_t mask, uint64_t now = 0) {
        std::vector<uint32_t> acked;
        uint32_t highest = upto;
        for (auto it = pending.begin(); it != pending.end() && it->first <= upto; ++it) acked.push_back(it->first);
        for (uint32_t i = 0; i < 32; ++i)
            if (mask & (1u << i)) {
                uint32_t s = upto + 2 + i;
                acked.push_back(s);
                highest = s;
            }
        for (uint32_t s : acked) ackOne(s, now);
        if (fastRetransmit && mask != 0) {
            for (auto& [seq, e] : pending) {
                if (e.second && static_cast<int32_t>(highest - seq) > 0) fastDue.emplace(seq, now);
            }
        }
    }
};

struct RelRecv {
    uint32_t next = 1;
    std::map<uint32_t, Item> early;
    bool ackDue = false;
    // Held back: items that came but wait for a lost one before them (the lane is in order, so a shot, a jump or a
    // node waits behind a lost chat line or log piece). For the client's "net:" line; `now` 0: not measured.
    uint64_t heldSince = 0;              // when the first of them came (0: none waits)
    uint32_t stalls = 0;                 // times the lane was held back
    uint64_t stallMsSum = 0, stallMsMax = 0;
    std::vector<Item> onRel(uint32_t seq, Item it, uint64_t now = 0) {
        ackDue = true;
        std::vector<Item> out;
        uint32_t ahead = seq - next;
        if (ahead >= 4096) return out;  // already delivered
        if (ahead > 0) {
            early[seq] = std::move(it);
            if (now && !heldSince) heldSince = now;
            return out;
        }
        out.push_back(std::move(it));
        ++next;
        for (auto f = early.find(next); f != early.end(); f = early.find(next)) {
            out.push_back(std::move(f->second));
            early.erase(f);
            ++next;
        }
        if (heldSince && early.empty()) {
            uint64_t held = now > heldSince ? now - heldSince : 0;
            ++stalls;
            stallMsSum += held;
            if (held > stallMsMax) stallMsMax = held;
            heldSince = 0;
        }
        return out;
    }
    void ackPair(uint32_t& upto, uint32_t& mask) const {
        upto = next - 1;
        mask = 0;
        for (uint32_t i = 0; i < 32; ++i)
            if (early.count(upto + 2 + i)) mask |= 1u << i;
    }
    Writer ack() const {
        Writer w(ACK);
        uint32_t upto = 0, mask = 0;
        ackPair(upto, mask);
        w.put<uint32_t>(upto);
        w.put<uint32_t>(mask);
        return w;
    }
    Writer ackWithSnap(uint32_t snapTick) const {
        Writer w = ack();
        w.put<uint32_t>(snapTick);
        return w;
    }
};

// The server's clock (proto/src/lib.rs, ClockSync): of the last 8 PONGs, the quickest round trip.
struct ClockSync {
    std::deque<std::pair<uint64_t, int64_t>> samples;  // (rtt, offset)
    bool have = false;
    int64_t offset = 0;
    int rttMs = -1;
    void onPong(uint64_t sent, uint64_t serverMs, uint64_t now) {
        if (sent > now) return;
        uint64_t rtt = now - sent;
        samples.push_back({rtt, static_cast<int64_t>(serverMs) + static_cast<int64_t>(rtt / 2) - static_cast<int64_t>(now)});
        if (samples.size() > 8) samples.pop_front();
        auto best = std::min_element(samples.begin(), samples.end());
        offset = best->second;
        rttMs = static_cast<int>(best->first);
        have = true;
    }
    uint32_t serverNow(uint64_t now) const { return static_cast<uint32_t>(static_cast<int64_t>(now) + offset); }
};

}  // namespace wire
