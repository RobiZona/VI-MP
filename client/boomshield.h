// Who is kept from an explosion shown for another game's, and until when (boom.h). No game here (boomshield_test.cpp).
//
// The game draws the fire of ADD_EXPLOSION only as strongly as its damage: at 0 there is a faint smudge, at 1 the whole
// blast. So it is made at 1 and whoever is near is explosion proof meanwhile: the harm of a blast is told by the game
// that had it. Measured in the game on 2026-12-22, build 1.0.2.1, at about 56 frames a second: the harm comes 140 to
// 220 ms after the call, a proof of 200 ms is too short and one of 300 ms is enough.
#pragma once

#include <cstddef>
#include <cstdint>
#include <vector>

namespace boomshield {

constexpr int kExplosionProof = 4;  // SET_ENTITY_PROOFS: the one bit of eight that stopped it, for people and cars
constexpr float kReachM = 30.f;     // around the blast
constexpr uint64_t kMs = 500;
constexpr int kFrames = 28;  // as many as kMs had when it was measured: a game that runs slowly needs longer

struct Held {
    uint64_t a, b;  // the entity's reference
    uint64_t until;
    int frames;
};

class Shield {
public:
    // Held already: only for longer, from now.
    bool extend(uint64_t a, uint64_t b, uint64_t now) {
        for (Held& h : held_)
            if (h.a == a && h.b == b) {
                h.until = now + kMs;
                h.frames = kFrames;
                return true;
            }
        return false;
    }
    void add(uint64_t a, uint64_t b, uint64_t now) {
        if (!extend(a, b, now)) held_.push_back({a, b, now + kMs, kFrames});
    }
    // Every frame: the ones whose time is over, no longer held.
    std::vector<Held> over(uint64_t now) {
        std::vector<Held> out;
        for (size_t i = 0; i < held_.size();) {
            Held& h = held_[i];
            if (h.frames > 0) --h.frames;
            if (h.frames > 0 || now < h.until) {
                ++i;
                continue;
            }
            out.push_back(h);
            h = held_.back();
            held_.pop_back();
        }
        return out;
    }
    size_t size() const { return held_.size(); }

private:
    std::vector<Held> held_;
};

}  // namespace boomshield
