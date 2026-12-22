// Pushing a vehicle no one drives (V14): our ped, or the car we drive, touches the copy of a vehicle that is someone
// else's (or the server's) and that no one drives. Its copy is drawn where its owner's game has it, so it does not
// give way. We ask the server for it (blob KIND_PUSH, only to a server whose HELLO_VEHICLES answer has VEHICLES_PUSH):
// once it is ours, our game moves it, and the others see it pushed. The decisions that need no game are here;
// vimp.cpp reads the game. pushask_test.exe checks them.
//
// X2, a crash into a parked car: asked for at the touch, the car is ours only after the crash, which was against a copy
// that does not give way. So when the car we drive is about to hit it, we ask `ramLeadS` before the touch (only a server
// whose answer has VEHICLES_RAM takes a PUSH from that far): it is ours when we hit it, and the game does the crash.
#pragma once
#include <cmath>
#include <cstdint>
#include <map>

namespace pushask {

struct Params {
    uint32_t againMs = 1000;  // at most one ask for a vehicle a second, while it is touched
    float nearM = 10.f;       // the touch is read only this close (a bus is 12 m long: its middle is within 10 m)
    float ramLeadS = 0.6f;    // asked for this long before the crash: a slow round trip and our ten looks a second
    float ramMinMps = 4.f;    // slower than this, the touch is soon enough
    float ramGapM = 4.5f;     // from middle to middle when two cars touch, end to end
    float ramSideM = 2.2f;    // passing by with more than this to the side is no crash
    float ramUpM = 3.f;       // on another floor
};

struct In {
    bool serverTakes = false;  // the server's HELLO_VEHICLES answer had VEHICLES_PUSH
    bool ours = false;         // the server says it is ours already
    bool driven = false;       // someone sits at its wheel (the server's seats, or our game's)
    bool weSit = false;        // we sit in some vehicle and do not drive it (a passenger pushes nothing)
    float dist = 1e9f;         // from our ped to it, in metres
    bool touching = false;     // IS_ENTITY_TOUCHING_ENTITY, read only when worthTouch says so
    bool serverRams = false;   // the server's HELLO_VEHICLES answer had VEHICLES_RAM
    bool weDrive = false;      // we are at the wheel; then, from our car to it, and our car's speed vector:
    float to[3] = {0, 0, 0};   // metres
    float vel[3] = {0, 0, 0};  // metres a second
};

// Whether the touch is worth reading at all: the cheap checks first.
inline bool worthTouch(const Params& k, const In& in) {
    return in.serverTakes && !in.ours && !in.driven && !in.weSit && in.dist <= k.nearM;
}

// The car we drive hits it within ramLeadS if nothing changes (it stands still: no one drives it).
inline bool aboutToHit(const Params& k, const In& in) {
    if (!in.serverTakes || !in.serverRams || in.ours || in.driven || !in.weDrive) return false;
    const float speed = std::sqrt(in.vel[0] * in.vel[0] + in.vel[1] * in.vel[1]);
    if (!(speed >= k.ramMinMps) || !(std::fabs(in.to[2]) <= k.ramUpM)) return false;
    const float ahead = (in.to[0] * in.vel[0] + in.to[1] * in.vel[1]) / speed;
    const float side = std::fabs(in.to[0] * in.vel[1] - in.to[1] * in.vel[0]) / speed;
    return ahead > 0.f && side <= k.ramSideM && ahead <= k.ramGapM + speed * k.ramLeadS;
}

struct Asker {
    std::map<uint16_t, uint64_t> lastAsk;  // vehicle -> when we last asked for it, touching it
    std::map<uint16_t, uint64_t> lastRam;  // ... about to hit it: its own clock, so the touch is still asked for
    int asks = 0;                          // for the log

    // True: send KIND_PUSH for `net` now, before the crash.
    bool ram(const Params& k, uint16_t net, const In& in, uint64_t now) {
        if (!net || !aboutToHit(k, in)) return false;
        auto f = lastRam.find(net);
        if (f != lastRam.end() && now - f->second < k.againMs) return false;
        lastRam[net] = now;
        ++asks;
        return true;
    }

    // True: send KIND_PUSH for `net` now.
    bool step(const Params& k, uint16_t net, const In& in, uint64_t now) {
        if (!net || !worthTouch(k, in) || !in.touching) return false;
        auto f = lastAsk.find(net);
        if (f != lastAsk.end() && now - f->second < k.againMs) return false;
        lastAsk[net] = now;
        ++asks;
        return true;
    }

    // Vehicles not asked for in a while are forgotten, so the map stays small.
    void forget(uint64_t now, uint64_t afterMs = 10000) {
        for (auto* m : {&lastAsk, &lastRam})
            for (auto it = m->begin(); it != m->end();) it = now - it->second >= afterMs ? m->erase(it) : ++it;
    }
};

}  // namespace pushask
