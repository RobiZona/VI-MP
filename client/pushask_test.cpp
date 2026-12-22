// pushask_test: when pushing a vehicle no one drives asks the server for it (pushask.h), no game.
#include <cstdio>
#include "pushask.h"

static int g_checks = 0, g_failed = 0;
#define CHECK(c)                                                       \
    do {                                                               \
        ++g_checks;                                                    \
        if (!(c)) {                                                    \
            ++g_failed;                                                \
            std::printf("FAILED line %d: %s\n", __LINE__, #c);         \
        }                                                              \
    } while (0)

using namespace pushask;

static In touching(float dist = 2.f) {
    In in;
    in.serverTakes = true;
    in.dist = dist;
    in.touching = true;
    return in;
}

int main() {
    Params k;
    {  // Touched, no one drives it, someone else's: asked for, then not again within a second.
        Asker a;
        CHECK(a.step(k, 7, touching(), 1000));
        CHECK(!a.step(k, 7, touching(), 1500));
        CHECK(a.step(k, 7, touching(), 2000));
        CHECK(a.step(k, 8, touching(), 2000));  // another vehicle: its own clock
        CHECK(a.asks == 3);
    }
    {  // What stops an ask.
        Asker a;
        In in = touching();
        in.serverTakes = false;  // an older server
        CHECK(!a.step(k, 7, in, 1000));
        in = touching();
        in.ours = true;
        CHECK(!a.step(k, 7, in, 1000));
        in = touching();
        in.driven = true;
        CHECK(!a.step(k, 7, in, 1000));
        in = touching();
        in.weSit = true;
        CHECK(!a.step(k, 7, in, 1000));
        in = touching(10.5f);  // too far to be read
        CHECK(!a.step(k, 7, in, 1000));
        CHECK(!worthTouch(k, in));
        in = touching();
        in.touching = false;
        CHECK(!a.step(k, 7, in, 1000));
        CHECK(worthTouch(k, in));  // near enough: the touch is read
        CHECK(!a.step(k, 0, touching(), 1000));  // a vehicle without an id
        CHECK(a.asks == 0 && a.lastAsk.empty());
    }
    {  // Old entries go.
        Asker a;
        a.step(k, 7, touching(), 1000);
        a.step(k, 8, touching(), 9000);
        a.forget(11000);
        CHECK(a.lastAsk.size() == 1 && a.lastAsk.count(8));
    }
    {  // X2: our car about to hit it is asked for before the touch.
        auto driving = [](float ahead, float side, float mps) {
            In in;
            in.serverTakes = in.serverRams = in.weDrive = true;
            in.dist = ahead;
            in.to[0] = side;
            in.to[1] = ahead;
            in.vel[1] = mps;
            return in;
        };
        Asker a;
        CHECK(!a.ram(k, 7, driving(20.f, 0.f, 20.f), 1000));  // 0.78 s away: not yet
        CHECK(a.ram(k, 7, driving(16.f, 0.f, 20.f), 1200));   // 0.58 s
        CHECK(!a.ram(k, 7, driving(14.f, 0.f, 20.f), 1300));  // asked already
        In t = driving(5.f, 0.f, 20.f);
        t.touching = true;
        CHECK(a.step(k, 7, t, 1500));                          // the touch is asked for all the same
        CHECK(aboutToHit(k, driving(16.f, 2.f, 20.f)));        // clips its corner
        CHECK(!aboutToHit(k, driving(16.f, 3.f, 20.f)));       // passes by in the next lane
        CHECK(!aboutToHit(k, driving(-6.f, 0.f, 20.f)));       // behind us
        CHECK(!aboutToHit(k, driving(5.f, 0.f, 3.f)));         // parking: the touch is soon enough
        CHECK(aboutToHit(k, driving(28.f, 0.f, 40.f)));
        In in = driving(16.f, 0.f, 20.f);
        in.to[2] = 4.f;  // the floor above
        CHECK(!aboutToHit(k, in));
        in = driving(16.f, 0.f, 20.f);
        in.serverRams = false;  // an older server
        CHECK(!aboutToHit(k, in));
        in = driving(16.f, 0.f, 20.f);
        in.driven = true;
        CHECK(!aboutToHit(k, in));
        in = driving(16.f, 0.f, 20.f);
        in.ours = true;
        CHECK(!aboutToHit(k, in));
        in = driving(16.f, 0.f, 20.f);
        in.weDrive = false;  // a passenger, or on foot
        CHECK(!aboutToHit(k, in));
        a.forget(20000);
        CHECK(a.lastRam.empty() && a.lastAsk.empty());
    }
    std::printf("pushask_test: %d checks, %d failed\n", g_checks, g_failed);
    return g_failed ? 1 : 0;
}
