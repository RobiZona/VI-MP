// Animation sync: the pure decisions (no game calls), so anim_test.exe can check them without the game.
// vimp.cpp turns them into natives (docs/PROTOCOL.md: NODE_MOTION, NODE_CONTROLS, EVENT_MELEE).
//   - motion   : one exclusive movement state per player, sent beside the pose flags (which stay as they were).
//   - jump     : our own jump, from IS_PED_JUMPING or from how fast we rise on foot (IS_PED_JUMPING is not reliable).
//   - boarding : a remote player getting into or out of a vehicle with the animation (TASK_ENTER_VEHICLE /
//                TASK_LEAVE_VEHICLE), and when to stop waiting for it and seat it at once.
//   - seats    : the first free seat of a vehicle (jack guard).
//   - wire     : the bytes of the new node and event kinds.
#pragma once
#include <cmath>
#include <cstdint>
#include <cstring>
#include <vector>

namespace anim {

// ---- motion -------------------------------------------------------------------------------------
enum Motion : uint8_t {
    M_IDLE = 0, M_WALK = 1, M_RUN = 2, M_SPRINT = 3, M_JUMP = 4, M_FALL = 5, M_SWIM = 6, M_CLIMB = 7,
    M_RAGDOLL = 8, M_COVER = 9, M_VEHICLE = 10, M_DEAD = 11, M_PARACHUTE = 12,
};
constexpr int kMotionCount = 13;

inline const char* motionName(uint8_t m) {
    static const char* n[kMotionCount] = {"idle", "walk", "run", "sprint", "jump", "fall",
                                          "swim", "climb", "ragdoll", "cover", "vehicle", "dead", "parachute"};
    return m < kMotionCount ? n[m] : "?";
}

// What the game says about our ped this frame.
struct MotionIn {
    bool dead = false, inVehicle = false, ragdoll = false, climbing = false, swimming = false, cover = false;
    bool jumping = false;  // the jump detector's flag (IS_PED_JUMPING or rising fast)
    bool falling = false;
    int gait = 0;          // 0 still, 1 walk, 2 run, 3 sprint
};

// One state, the most telling first: dead over everything, then in a vehicle, ragdoll, climb, swim, jump, fall,
// then the gait.
inline uint8_t motionOf(const MotionIn& s) {
    if (s.dead) return M_DEAD;
    if (s.inVehicle) return M_VEHICLE;
    if (s.ragdoll) return M_RAGDOLL;
    if (s.climbing) return M_CLIMB;
    if (s.swimming) return M_SWIM;
    if (s.cover) return M_COVER;
    if (s.jumping) return M_JUMP;
    if (s.falling) return M_FALL;
    return static_cast<uint8_t>(s.gait < 0 ? 0 : s.gait > 3 ? 3 : s.gait);
}

// Persistent tasks belong to the materialized ped. Preserve the remote's desired
// MOTION / ACTIVITY nodes: they tell the next body whether it still needs a task.
inline void forgetPersistentTasks(uint8_t& stance, uint8_t& chute, uint32_t& scenario) {
    if (stance == 4 || stance == 5) stance = 0; // chute / scenario
    chute = 0;
    scenario = 0;
}

// ---- jump detector ----------------------------------------------------------------------------
// A jump is IS_PED_JUMPING, or rising faster than `vz` m/s on foot (not swimming, climbing or in a vehicle). The flag is
// held `holdMs` after the last frame that said so, so the 20 Hz pose carries it; a new jump (the rising edge) only
// `rearmMs` after the last one started.
// Rising fast is not a jump for `settleMs` after the ped was in a vehicle, ragdolling or teleported (unsettle):
// getting out of a seat, getting up from a ragdoll and a teleport move the ped up at once (10.8, 15.5 and 30 m/s in a
// game on 2026-12-18), which the copies then played as a jump nobody made. IS_PED_JUMPING still counts then.
struct JumpDetector {
    float vz = 2.5f;          // jump_vz (0: IS_PED_JUMPING only)
    // jump_vz_air (1.2 by default): rising faster than this (1.2 m/s, as sixm's takeoff.rs) is also a jump, but only while the
    // ped is in the air and not ragdolling: a standing jump has IS_PED_JUMPING false and rises at 1.2-2.5 m/s, while
    // stairs and slopes make a grounded ped rise at about the same speed (so the ground check is what tells them apart).
    float vzAir = 0.0f;
    uint32_t holdMs = 300;
    uint32_t rearmMs = 700;
    uint32_t settleMs = 1000;
    uint64_t lastSeen = 0, lastStart = 0;
    uint64_t unsettledAt = 0;  // the last frame in a vehicle, ragdolling or teleported (0: never)
    bool held = false;
    int byNative = 0, bySpeed = 0;  // jumps started by each signal (the log)
    int settledOut = 0;             // frames of rising fast left out as no jump, by settleMs (the log)

    // The ped is in a vehicle, ragdolling or teleported this frame: rising fast is no jump until settleMs after it.
    void unsettle(uint64_t now) { unsettledAt = now; }
    bool settled(uint64_t now) const { return !unsettledAt || now - unsettledAt >= settleMs; }

    // Whether the caller should read inAir and ragdoll for this vertical speed (they cost a native call each).
    bool needsAirCheck(float verticalSpeed) const { return vzAir > 0 && verticalSpeed > vzAir && (vz <= 0 || verticalSpeed <= vz); }

    // true: a jump starts now (send EVENT_JUMP). `held` says whether the pose's jump flag is up.
    // `inAir` and `ragdoll` are read by the caller only when they matter (see needsAirCheck).
    bool step(uint64_t now, bool nativeJumping, float verticalSpeed, bool onFoot, bool climbing, bool inAir = false, bool ragdoll = false,
              bool swimming = false) {
        if (!onFoot) unsettle(now);
        // Surfacing can exceed either threshold. A swim is not a velocity-inferred jump;
        // a real native jump at the water edge still counts and keeps its normal hold.
        const bool inferFromRise = onFoot && !climbing && !swimming;
        bool fast = vz > 0 && inferFromRise && verticalSpeed > vz;
        if (!fast && vzAir > 0 && inferFromRise && inAir && !ragdoll && verticalSpeed > vzAir) fast = true;
        if (fast && !settled(now)) {
            fast = false;
            if (!held && !(nativeJumping && onFoot)) ++settledOut;
        }
        bool any = (nativeJumping && onFoot) || fast;
        bool start = false;
        if (any) {
            if (!held && (!lastStart || now - lastStart >= rearmMs)) {
                start = true;
                lastStart = now;
                if (nativeJumping) ++byNative;
                else ++bySpeed;
            }
            lastSeen = now;
            held = true;
        } else if (held && now - lastSeen >= holdMs) {
            held = false;
        }
        return start;
    }
};

// ---- boarding: a remote player getting in and out with the animation ---------------------------
enum Phase : uint8_t { P_NONE = 0, P_BOARDING = 1, P_LEAVING = 2 };

struct BoardState {
    Phase phase = P_NONE;
    uint64_t since = 0;
    uint16_t veh = 0;
    int8_t seat = 0;
    uint64_t outAt = 0;      // leaving: when the ped was first seen out of the vehicle
    uint16_t refused = 0;    // a vehicle we gave up animating into (no new boarding into it until the remote stops)
    bool leaveGaveUp = false;  // getting out timed out: the old way until its ped is out
    uint64_t bailAt = 0;       // when it was taken out of a car that goes fast (A_BAIL); 0 once it is out
};

struct BoardIn {
    bool enabled = true;     // enter_anim
    uint16_t seatedNet = 0;  // the VEHICLE node: where the remote sits (0 on foot)
    int8_t seatedSeat = 0;
    bool entering = false;   // the MOTION node: the remote is getting into enterNet, seat enterSeat
    uint16_t enterNet = 0;
    int8_t enterSeat = 0;
    bool vehExists = false;  // a copy of the vehicle it gets into (or sits in) exists here
    float dist = 1e9f;       // from its ped to that vehicle
    bool drivesOff = false;  // that vehicle goes faster than kDrivesOffMps
    bool inTarget = false;   // its ped sits in that vehicle's seat here
    bool inAny = false;      // its ped is in some vehicle here
    bool leaving = false;    // the MOTION node: its player started to get out (MB_LEAVING), still seated there
    bool fast = false;       // the vehicle its ped is in here goes faster than kBailMps
    bool drawnSeated = false;  // the pose it is drawn at is still one in a vehicle (about 0.1 s behind the VEHICLE node)
};

// A copy still at the door while its player sits in the car and it drives off is seated at once: it ran after the car, up
// to enterMs, and in it was nobody.
constexpr float kDrivesOffMps = 2.0f;

enum Act : uint8_t {
    A_NONE = 0,
    A_ENTER,       // TASK_ENTER_VEHICLE into veh/seat
    A_SEAT,        // SET_PED_INTO_VEHICLE now (gave up the animation)
    A_CANCEL,      // CLEAR_PED_TASKS: it changed its mind
    A_LEAVE,       // TASK_LEAVE_VEHICLE
    A_BAIL,        // its player is out of a car that goes fast: taken out now, to its player's pose
    A_LEAVE_FAIL,  // still in after the time: the old way (TASK_LEAVE_ANY_VEHICLE)
    A_DONE,        // the phase ended normally (log only)
};

// A copy whose player is out of a car that still goes faster than kBailMps is taken out of it at once (A_BAIL), not told
// to get out. TASK_LEAVE_VEHICLE waits for the car to slow down whatever its flags: 4160 (GTA V's jump out), 4096, 0, 2,
// 8, 32, 128, 256, 512, 1024, 2048, 8192, 4198464 and 16 (put out at once) were given to a copy in a car at 5 to 10 m/s
// on 2026-12-22, and it sat there until the car had nearly stopped, 13 to 14 m past its player.
// A car shared as parked traffic is sent once a second. The game puts a traffic car's driver in a moment after the
// car, and a person may take a parked car: it then drove off still sent once a second and at 0 m/s, and its copies
// were put back in place every second, 7 to 16 m on (seen on 2026-12-18 in two players' logs). With a driver in it or
// moving, it is driven traffic from then on.
constexpr float kParkedMovesMps = 1.0f;
inline bool parkedCarDriven(bool hasDriver, float speedMps) { return hasDriver || speedMps >= kParkedMovesMps; }

// A copy fighting with the game's fighting AI (TASK_COMBAT_PED) is moved by that AI, not by its pose: in the synctest of
// 2026-12-21 the melee bot stood still 3 m from its target and its copy wandered up to 8 m away (6 m at the 95th
// percentile), the other way. Leashed: past kMeleeLeashM from its pose it walks back to it with the normal following,
// and fights again once within kMeleeBackM. Its player moves itself to whom it fights, so a real fight stays inside.
constexpr float kMeleeLeashM = 1.5f;
constexpr float kMeleeBackM = 0.6f;
inline bool meleeLeashed(bool leashed, float offPoseM) { return leashed ? offPoseM > kMeleeBackM : offPoseM > kMeleeLeashM; }

// A player's own moves on its copy. The fighting AI picks moves of its own, and while it plays one it ignores the move
// it is told (21-12: 40 % of them played). So the AI only fights here to play a move its player made: a player whose
// moves come gets no AI between them. One whose moves never came (an older client) gets the AI after kMeleeAiAfterMs.
constexpr uint64_t kMeleeAiAfterMs = 1500;
constexpr uint64_t kMeleeMoveWaitMs = 900;  // a move that has not started by then is dropped
constexpr float kMeleeMoveLeashM = 3.0f;    // told a move, a copy fights again from this far instead of walking back first
inline bool meleeAiFights(bool movesHeard, bool moveWanted, uint64_t sinceFightMs) {
    return moveWanted || (!movesHeard && sinceFightMs >= kMeleeAiAfterMs);
}

// A copy's blow at us takes real health here (10 of 170, 21-12), given back a frame later (copy_hit_guard); a death
// cannot be. So with this much health or less the copy fighting us only faces us.
constexpr int kMeleeSafeHealth = 60;
inline bool meleeAtUsSafe(int health) { return health > kMeleeSafeHealth; }

constexpr float kBailMps = 4.0f;
constexpr uint64_t kBailTookMs = 200;  // still in this long after A_BAIL: told to get out instead
inline bool carFast(float carSpeedMps) { return carSpeedMps > kBailMps; }

// Going down (its player's ragdoll, 250 ms on): the copy is first put at its player's pose when more than kDownPlaceM off,
// and given its player's speed when more than kDownThrowMps (run over, an explosion, a fall), so it is thrown the same
// way instead of dropping where it stood and being put 2.5 m further a second later.
constexpr float kDownPlaceM = 1.0f, kDownThrowMps = 2.0f;
struct DownStart {
    bool place = false;
    bool thrown = false;
};
inline DownStart downStart(float offM, float speedMps) { return {offM > kDownPlaceM, speedMps > kDownThrowMps}; }

struct BoardOut {
    Act act = A_NONE;
    uint16_t veh = 0;
    int8_t seat = 0;
    bool hold = false;       // no walk order and no placing this frame
    const char* why = "";
};

struct BoardParams {
    float nearM = 10.f;      // start the animation only this near
    float farM = 15.f;       // and give up past this
    uint32_t enterMs = 6000, leaveMs = 4000;
    uint32_t settleMs = 600; // leaving: held this long after it is out, so the walk does not drag it off at once
};

inline BoardOut boardStep(const BoardParams& k, BoardState& s, const BoardIn& in, uint64_t now) {
    BoardOut o;
    if (!in.entering && !in.seatedNet) s.refused = 0;
    if (!in.inAny) {
        s.leaveGaveUp = false;
        s.bailAt = 0;
    }
    // Out of a car that goes fast: no animation gets it out (kBailMps). Not before its player is: the key alone
    // (MB_LEAVING) comes a moment earlier, and it rides on until then. Nor before its drawn pose is out: taken out to
    // the seat's own spot, it came up through the car's roof.
    if (in.enabled && in.inAny && in.fast && !in.entering && s.phase != P_BOARDING && !(s.bailAt && now - s.bailAt >= kBailTookMs)) {
        if (!in.seatedNet) {
            if (in.drawnSeated) {
                o.hold = true;
                return o;
            }
            if (s.bailAt) return o;
            s.phase = P_NONE;
            s.bailAt = now;
            o.act = A_BAIL;
            o.why = "jumped out";
            return o;
        }
        if (s.phase == P_NONE) return o;
    }
    switch (s.phase) {
    case P_NONE:
        if (!in.enabled) return o;
        if (in.entering && in.enterNet && !in.inTarget && !in.inAny && in.vehExists && in.dist < k.nearM &&
            s.refused != in.enterNet) {
            s.phase = P_BOARDING;
            s.since = now;
            s.veh = in.enterNet;
            s.seat = in.enterSeat;
            o.act = A_ENTER;
            o.veh = s.veh;
            o.seat = s.seat;
            o.hold = true;
            o.why = "getting in near the car";
            return o;
        }
        // Out there, or getting out there (MB_LEAVING): the copy starts with its player, not a whole exit later.
        if ((!in.seatedNet || in.leaving) && !in.entering && in.inAny && !s.leaveGaveUp) {
            s.phase = P_LEAVING;
            s.since = now;
            s.outAt = 0;
            o.act = A_LEAVE;
            o.hold = true;
            o.why = in.seatedNet ? "getting out" : "got out";
            return o;
        }
        return o;
    case P_BOARDING: {
        o.veh = s.veh;
        o.seat = s.seat;
        if (in.inTarget || (in.inAny && in.seatedNet == s.veh)) {
            s.phase = P_NONE;
            o.act = A_DONE;
            o.why = "sat down with the animation";
            return o;
        }
        bool stillWants = (in.entering && in.enterNet == s.veh) || in.seatedNet == s.veh;
        if (!stillWants) {
            s.phase = P_NONE;
            o.act = A_CANCEL;
            o.why = in.seatedNet ? "it sits in another vehicle" : "it stopped getting in";
            return o;
        }
        const char* giveUp = !in.vehExists ? "the vehicle is gone" : in.dist > k.farM ? "too far from the vehicle"
                           : in.drivesOff && in.seatedNet == s.veh ? "its car drives off"
                           : now - s.since >= k.enterMs ? "took too long" : nullptr;
        if (giveUp) {
            s.phase = P_NONE;
            s.refused = s.veh;
            o.why = giveUp;
            if (in.seatedNet == s.veh && in.vehExists) {
                o.act = A_SEAT;
                o.seat = in.seatedSeat;
            } else {
                o.act = A_CANCEL;  // not seated yet by its sender: no animation; seated when the VEHICLE node says
            }
            return o;
        }
        // The seat the sender is trying may change while it walks round (the passenger side): follow it.
        if (in.entering && in.enterNet == s.veh && in.enterSeat != s.seat) {
            s.seat = in.enterSeat;
            o.act = A_ENTER;
            o.seat = s.seat;
            o.why = "another seat";
        }
        o.hold = true;
        return o;
    }
    case P_LEAVING: {
        if ((in.seatedNet && !in.leaving) || in.entering) {  // back in (or into another): the usual seating
            s.phase = P_NONE;
            o.act = A_DONE;
            o.why = "got back in";
            return o;
        }
        if (!in.inAny) {
            if (!s.outAt) s.outAt = now;
            // Out before its player is (it started on MB_LEAVING): held until its player's VEHICLE node says so too, or
            // the usual seating would put it back in.
            if (now - s.outAt >= k.settleMs && !in.seatedNet) {
                s.phase = P_NONE;
                o.act = A_DONE;
                o.why = "out with the animation";
                return o;
            }
            o.hold = true;
            return o;
        }
        if (now - s.since >= k.leaveMs) {
            s.phase = P_NONE;
            s.leaveGaveUp = true;
            o.act = A_LEAVE_FAIL;
            o.why = "still in after the time";
            return o;
        }
        o.hold = true;
        return o;
    }
    }
    return o;
}

// ---- getting out, told early --------------------------------------------------------------------
// The leave key (F) pressed while we sit, with the keyboard the game's (not the chat, a menu, the console or a page):
// MB_LEAVING goes on, so the others' copies start getting out with us instead of after our VEHICLE node says we are out
// (in a game on 2026-12-18 the key came 0.7-1.4 s before we were out). E, which larp's controls.ini also gives to
// getting in, is left out: in GTA V it is the horn in a car, and a honk must not get the copies out. The bit stays on
// until we are out, or `holdMs` if we are still sitting then (the leave did not happen): the copies then sit back down.
// 5 s, measured in the game on 2026-12-18 (Montagne, standing still): out 1.4 s after the key with room by the door,
// 3.5 s with the driver's door against a palm tree. With 3 s the copies got out, sat back down at 3 s and got out
// again half a second later.
struct LeaveSignal {
    uint32_t holdMs = 5000;
    uint64_t since = 0;  // when the key went down (0: not leaving)
    bool keyWas = false;
    bool step(uint64_t now, bool seated, bool keyDown, bool keyForGame) {
        const bool edge = keyDown && !keyWas;
        keyWas = keyDown;
        if (!seated) {
            since = 0;
            return false;
        }
        if (edge && keyForGame && !since) since = now;
        if (since && now - since >= holdMs) since = 0;
        return since != 0;
    }
};

// ---- seats ------------------------------------------------------------------------------------
// occupied[i] is seat i - 1 (index 0 the driver, -1): the first free one, from the driver on; -2 when none.
inline int firstFreeSeat(const std::vector<bool>& occupied, int except = -2) {
    for (size_t i = 0; i < occupied.size(); ++i) {
        int seat = static_cast<int>(i) - 1;
        if (seat != except && !occupied[i]) return seat;
    }
    return -2;
}

// ---- wire --------------------------------------------------------------------------------------
// NODE_MOTION (6): u8 motion, u8 bits (0 ducking, 1 getting into a vehicle), u16 that vehicle's net id, i8 its seat;
// then (0.2.8+) u32 t, the shared-clock time of the pose it goes with, so a receiver plays the state when its timeline
// reaches that pose and not up to delay_max_ms before (an older client reads the first 5 bytes and sends 5).
constexpr uint8_t NODE_MOTION = 6;
// NODE_CONTROLS (7), on a vehicle: i8 steering (-127 left .. 127 right as the game reads it), u8 throttle, u8 brake,
// u8 handbrake (0..255).
constexpr uint8_t NODE_CONTROLS = 7;
// EVENT_MELEE (5): u8 phase (1 starts or changes target, 0 ends), u16 target's net id (0: no one, the air), u64
// weapon, f32 x y z where we are; then, only when we start a move, u32 its melee action hash (an older reader reads
// the first 23 bytes).
constexpr uint8_t EVENT_MELEE = 5;

// MB_CHUTE_OPEN (with M_PARACHUTE): the chute is open; without it, free fall. A receiver that does not know it reads
// any parachute motion as free fall.
// MB_LADDER (after 0.3.3-beta.10): on a ladder (_IS_PED_CLIMBING_LADDER). A receiver that does not know it plays the
// motion alone (a climb or a walk).
// MB_UNDER (after 0.3.4, with M_SWIM): wholly under water (IS_PED_SWIMMING_UNDER_WATER). A receiver that does not
// know it plays the swim alone (at the surface).
// MB_LEAVING (after 0.3.5-beta.7, with M_VEHICLE): the player pressed the leave key while seated (LeaveSignal). A
// receiver that knows it starts the copy getting out at once; one that does not waits for the VEHICLE node, as before.
enum : uint8_t {
    MB_DUCK = 1, MB_ENTERING = 2, MB_INJURED = 4, MB_CHUTE_OPEN = 8, MB_LADDER = 16, MB_UNDER = 32, MB_LEAVING = 64
};

struct MotionNode {
    uint8_t motion = 0, bits = 0;
    uint16_t enterNet = 0;
    int8_t enterSeat = 0;
    uint32_t t = 0;      // the shared-clock time it happened at (hasT: the sender said; an older one does not)
    bool hasT = false;
    // The state only: the same state at another time is no change (a sender sends a node only when its state changes).
    bool operator==(const MotionNode& o) const {
        return motion == o.motion && bits == o.bits && enterNet == o.enterNet && enterSeat == o.enterSeat;
    }
    bool operator!=(const MotionNode& o) const { return !(*this == o); }
};

inline std::vector<uint8_t> motionData(const MotionNode& m) {
    std::vector<uint8_t> d{m.motion, m.bits, static_cast<uint8_t>(m.enterNet & 0xFF), static_cast<uint8_t>(m.enterNet >> 8),
                           static_cast<uint8_t>(m.enterSeat)};
    if (m.hasT)
        for (int i = 0; i < 4; ++i) d.push_back(static_cast<uint8_t>(m.t >> (8 * i)));
    return d;
}
inline bool readMotion(const std::vector<uint8_t>& d, MotionNode& m) {
    if (d.size() < 2) return false;
    m = MotionNode{};
    m.motion = d[0];
    m.bits = d[1];
    if (d.size() >= 5) {
        m.enterNet = static_cast<uint16_t>(d[2] | d[3] << 8);
        m.enterSeat = static_cast<int8_t>(d[4]);
    }
    if (d.size() >= 9) {
        m.t = static_cast<uint32_t>(d[5]) | static_cast<uint32_t>(d[6]) << 8 | static_cast<uint32_t>(d[7]) << 16 |
              static_cast<uint32_t>(d[8]) << 24;
        m.hasT = true;
    }
    return true;
}

// motion_timeline: when a MOTION node that came is played. Stances (down, ducking, climbing) act on the state its
// sender had when the receiver's timeline reaches it, at the place the copy is drawn then: applied as it came, a
// stance began up to the whole playback delay (70-400 ms) before the copy got there. Its time: the sender's (`t`),
// or for an older sender the newest pose we had when it came (it is sent in the same frame as a pose). One that waited
// longer than `maxWaitMs` (a clock far off) is played anyway.
struct TimedMotion {
    uint32_t t = 0;
    uint64_t came = 0;
    MotionNode m;
};

inline uint32_t motionTime(const MotionNode& m, bool haveNewest, uint32_t newestPoseT, uint32_t nowShared) {
    return m.hasT ? m.t : (haveNewest ? newestPoseT : nowShared);
}

// Pops what is due into `shown`; true when `shown` changed.
template <typename Q>
inline bool motionDue(Q& queue, uint32_t drawnAt, uint64_t now, MotionNode& shown, uint32_t maxWaitMs = 1500) {
    bool changed = false;
    while (!queue.empty() && (static_cast<int32_t>(drawnAt - queue.front().t) >= 0 || now - queue.front().came > maxWaitMs)) {
        changed = changed || queue.front().m != shown;
        shown = queue.front().m;
        queue.pop_front();
    }
    return changed;
}

struct Controls {
    float steer = 0, throttle = 0, brake = 0, handbrake = 0;  // -1..1, 0..1, 0..1, 0..1
};
inline uint8_t unit8(float v) { return static_cast<uint8_t>(std::lround((v < 0 ? 0 : v > 1 ? 1 : v) * 255.f)); }
inline std::vector<uint8_t> controlsData(const Controls& c) {
    float s = c.steer < -1 ? -1 : c.steer > 1 ? 1 : c.steer;
    return {static_cast<uint8_t>(static_cast<int8_t>(std::lround(s * 127.f))), unit8(c.throttle), unit8(c.brake),
            unit8(c.handbrake)};
}
inline bool readControls(const std::vector<uint8_t>& d, Controls& c) {
    if (d.size() < 4) return false;
    c.steer = static_cast<int8_t>(d[0]) / 127.f;
    c.throttle = d[1] / 255.f;
    c.brake = d[2] / 255.f;
    c.handbrake = d[3] / 255.f;
    return true;
}
// Worth sending again: a change a player would see (or 1 s passed, for a node lost with a late joiner: the server
// keeps the newest anyway).
inline bool controlsChanged(const std::vector<uint8_t>& a, const std::vector<uint8_t>& b) {
    if (a.size() != b.size()) return true;
    if (std::abs(static_cast<int8_t>(a[0]) - static_cast<int8_t>(b[0])) > 3) return true;
    for (size_t i = 1; i < a.size(); ++i)
        if (std::abs(static_cast<int>(a[i]) - static_cast<int>(b[i])) > 8) return true;
    return false;
}

struct Melee {
    uint8_t phase = 0;
    uint16_t target = 0;
    uint64_t weapon = 0;
    float pos[3] = {0, 0, 0};
    uint32_t action = 0;  // the move it starts (melee action hash), 0: none said
};
inline std::vector<uint8_t> meleeData(const Melee& m) {
    std::vector<uint8_t> d(1 + 2 + 8 + 12 + (m.action ? 4 : 0));
    d[0] = m.phase;
    std::memcpy(d.data() + 1, &m.target, 2);
    std::memcpy(d.data() + 3, &m.weapon, 8);
    std::memcpy(d.data() + 11, m.pos, 12);
    if (m.action) std::memcpy(d.data() + 23, &m.action, 4);
    return d;
}
inline bool readMelee(const std::vector<uint8_t>& d, Melee& m) {
    if (d.size() < 3) return false;
    m = Melee{};
    m.phase = d[0];
    std::memcpy(&m.target, d.data() + 1, 2);
    if (d.size() >= 11) std::memcpy(&m.weapon, d.data() + 3, 8);
    if (d.size() >= 23) std::memcpy(m.pos, d.data() + 11, 12);
    if (d.size() >= 27) std::memcpy(&m.action, d.data() + 23, 4);
    return true;
}

}  // namespace anim
