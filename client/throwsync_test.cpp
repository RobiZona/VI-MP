// throwsync_test: a thrown or fired projectile seen flying (throwsync.h), no game.
#include "throwsync.h"

#include <cstdio>

static int g_checks = 0, g_failed = 0;
static void check(bool ok, const char* what) {
    ++g_checks;
    if (!ok) {
        ++g_failed;
        std::printf("FAIL: %s\n", what);
    }
}

static bool near(float a, float b, float eps = 0.01f) { return std::fabs(a - b) <= eps; }

int main() {
    using namespace throwsync;
    {
        Launch l;
        l.weapon = 0x12345678u;
        l.pos[0] = 10;
        l.pos[1] = -20;
        l.pos[2] = 5;
        l.vel[0] = 8;
        l.vel[1] = 2;
        l.vel[2] = 6;
        l.model = 0x1122334455667788ull;
        l.az = -9.8f;
        auto d = encode(l);
        check(d.size() == kSize, "40 bytes");
        Launch r;
        check(decode(d, r), "read back");
        check(r.weapon == l.weapon && r.model == l.model && near(r.az, -9.8f) && near(r.vel[2], 6) && near(r.pos[1], -20), "the same values");
        std::vector<uint8_t> old(d.begin(), d.begin() + kOldSize);
        check(!decode(old, r), "an older game's 28-byte message is not shown");
        Launch bad = l;
        bad.model = 0;
        check(!decode(encode(bad), r), "no model: not shown");
        bad = l;
        bad.vel[0] = 1000;
        check(!decode(encode(bad), r), "too fast: not shown");
        bad = l;
        bad.az = 5;
        check(!decode(encode(bad), r), "a fall upwards: not shown");
        bad = l;
        bad.pos[2] = std::nanf("");
        check(!decode(encode(bad), r), "not a number: not shown");
    }
    {
        check(near(gravityFrom(6.0f, 4.53f, 150), -9.8f, 0.05f), "a thrown grenade's fall");
        check(gravityFrom(30.0f, 30.0f, 150) == 0, "a rocket does not fall");
        check(gravityFrom(-2.0f, 4.0f, 150) == 0, "a bounce up is no fall");
        check(gravityFrom(6.0f, -20.0f, 150) == kGravityMin, "a fall too fast is capped");
        check(gravityFrom(1, 0, 0) == 0, "no time between the reads: no fall");
    }
    {
        Measure m;
        Launch l;
        l.vel[2] = 6;
        l.model = 1;
        m.start(l, 1000);
        check(!m.due(1100) && m.due(1150), "measured again after 150 ms");
        Launch out = m.finish(true, 4.53f, 1150);
        check(!m.on && near(out.az, -9.8f, 0.05f), "the fall measured");
        m.start(l, 2000);
        out = m.finish(false, 0, 2150);
        check(out.az == 0, "gone by then (a rocket that hit): no fall");
    }
    {
        Flight f;
        f.l.pos[2] = 10;
        f.l.vel[0] = 10;
        f.l.vel[2] = 5;
        f.l.az = -10;
        f.start = 1000;
        float p[3];
        f.where(2000, p);
        check(near(p[0], 10) && near(p[2], 10), "one second in: 10 m along, back at its height");
        f.where(1500, p);
        check(near(p[2], 11.25f), "half a second in: at the top of its curve");
        f.land(1500, true, 0);
        check(!f.resting, "rising: not landed");
        f.land(3000, true, 0);  // t=2: z = 10 + 10 - 20 = 0
        check(f.resting && near(f.rest[2], kRestAbove) && near(f.rest[0], 20), "falling to the ground: rests on it");
        f.where(5000, p);
        check(near(p[0], 20), "at rest it stays");
        check(!f.expired(3000 + kRestMaxMs - 1) && f.expired(3000 + kRestMaxMs), "at rest: removed after kRestMaxMs");
        float boom[3] = {22, 0, 0};
        check(f.nearBoom(boom, 5000), "an explosion 2 m away ends it");
        boom[0] = 40;
        check(!f.nearBoom(boom, 5000), "one 20 m away does not");
    }
    {
        Flight f;
        f.l.vel[1] = 40;
        f.start = 0;
        f.land(100, false, 0);
        check(!f.resting, "no ground read: flies on");
        check(!f.expired(kFlyMaxMs - 1) && f.expired(kFlyMaxMs), "flying: removed after kFlyMaxMs");
        float pitch = 1, heading = 1;
        float v[3] = {0, 40, 0};
        facing(v, pitch, heading);
        check(near(pitch, 0) && near(heading, 0), "flying along +y: heading 0");
        float v2[3] = {-10, 0, 10};
        facing(v2, pitch, heading);
        check(near(heading, 1.5708f) && near(pitch, 0.7854f), "to -x and up: heading 90 degrees left, pitch 45");
    }
    {
        Flight f;
        f.l.vel[0] = 10;
        f.start = 1000;
        f.wait = 900;
        float p[3];
        f.where(1500, p);
        check(f.hidden(1500) && near(p[0], 0), "its copy still holds it: not seen, not flying");
        f.release(1600);
        check(f.wait == 600 && !f.hidden(1600), "the copy's hand lets go: seen");
        f.where(1600, p);
        check(near(p[0], 0), "it starts at the hand");
        f.where(1900, p);
        check(near(p[0], 6), "0.3 s on: twice as fast");
        f.where(2200, p);
        check(near(p[0], 12), "caught up as long after as it waited");
        f.where(2500, p);
        check(near(p[0], 15), "then as its player's");
        f.release(3000);
        check(f.wait == 600, "let go once");
        Flight none;
        none.start = 1000;
        check(!none.hidden(1000), "a copy that does not throw: seen at once");
    }
    {
        check(throwHolds(500, false) && throwHolds(1300, true), "a copy keeps to its throw");
        check(!throwHolds(1000, false), "its player walks off: it follows once its hand let go");
        check(!throwHolds(kThrowMs, true), "the throw is over");
    }
    std::printf("throwsync_test: %d checks, %d failed\n", g_checks, g_failed);
    return g_failed ? 1 : 0;
}
