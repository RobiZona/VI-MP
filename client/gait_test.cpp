// gait_test: the gait from the buttons and the speed, and a running copy's order horizon (gait.h), no game.
#include "gait.h"

#include <cstdio>

static int g_checks = 0, g_failed = 0;
static void check(bool ok, const char* what) {
    ++g_checks;
    if (!ok) {
        ++g_failed;
        std::printf("FAIL: %s\n", what);
    }
}

int main() {
    using namespace gait;
    check(!standingJumpLifts(0) && !standingJumpLifts(79) && standingJumpLifts(80), "the take-off keeps its own rise");
    check(standingJumpHeld(true, false, 0, 900) && standingJumpHeld(true, false, 0, 1399), "a standing jump is held until it lands");
    check(!standingJumpHeld(true, true, 0, 900) && !standingJumpHeld(false, false, 0, 900), "let go: landed, or it never jumped");
    check(!standingJumpHeld(true, false, 1.5f, 900) && !standingJumpHeld(true, false, 0, 1400), "let go: its player walks, or too long");
    check(!runJumpDue(0, 0) && !runJumpDue(0.02f, 449), "a running copy waits for its player to leave the ground");
    check(runJumpDue(0.021f, 0) && runJumpDue(-0.5f, 450), "it jumps when its player rises, or after 450 ms");
    check(!runJumpStale(500) && runJumpStale(700), "a jump it could not play in time is not played late");
    check(standingJumpGain(0) == 10 && standingJumpGain(3) * 3 == 1.5f, "bounded horizontal jump correction");
    check(standingJumpVz(0.25f, -0.4f) > 0, "late takeoff can still rise as sender starts descending");
    check(standingJumpVz(0.0f, 0.0f) == 0, "no lift at a matched apex");
    check(standingJumpVz(-0.2f, -1.0f) < -1.0f, "high copy catches up on descent");
    check(standingJumpVz(10, 10) == 5 && standingJumpVz(-10, -10) == -8, "bounded vertical corrections");
    check(fromInput(RUN, 5.4f, false, true) == SPRINT, "5.4 m/s said run (the staging log): a sprint");
    check(fromInput(RUN, 3.9f, true, true) == SPRINT, "sprint held at 3.9 m/s: a sprint");
    check(fromInput(RUN, 3.9f, false, true) == RUN, "3.9 m/s without the button: a run");
    check(fromInput(WALK, 1.5f, true, true) == WALK, "sprint held but walking pace: a walk");
    check(fromInput(WALK, 3.0f, false, true) == RUN, "said walk at 3 m/s: a run");
    check(fromInput(SPRINT, 2.0f, false, true) == SPRINT, "never lowered");
    check(fromInput(STILL, 0.2f, true, true) == STILL, "standing: as said");
    check(fromInput(RUN, 5.4f, true, false) == RUN, "input_gait=0: as the game said");
    check(horizon(5.5f, true) == 44.0f, "a sprint looks 44 m ahead");
    check(horizon(0.8f, true) == kMinHorizonM, "a slow walk still looks 8 m ahead");
    check(horizon(5.5f, true) - 2 * 3.0f * 5.5f > 2.0f, "two renewals (every 3 s) come before the end of the first order");
    check(horizon(5.5f, false) == 11.0f, "run_horizon=0: 2 s ahead, as before");
    check(renewWhenLeft(16.5f, true) > 6.5f && renewWhenLeft(16.5f, true) < 6.7f, "renewed with 40 % left");
    check(renewWhenLeft(16.5f, false) == 4.0f, "run_horizon=0: 4 m left, as before");
    {
        // A sprint at 5.5 m/s: how often a new order goes (along the way, from one renewal to the next).
        float h = horizon(5.5f, true), used = h - renewWhenLeft(h, true);
        float s = used / 5.5f;
        check(s > 1.7f, "a sprint renews its order every ~1.8 s, not every ~1.3 s");
        float h0 = horizon(5.5f, false), s0 = (h0 - renewWhenLeft(h0, false)) / 5.5f;
        check(s > s0, "less often than before");
    }
    check(blendFor(5.0f) > 1.85f && blendFor(5.0f) < 1.95f, "a run at 5.0 m/s is held at its own pace, not a sprint's");
    check(blendFor(5.55f) > 1.95f && blendFor(5.55f) < 2.0f, "so is a sprint at 5.55 m/s");
    check(blendFor(7.2f) == 3.0f && blendFor(9.0f) == 3.0f, "the top pace only at the top speed");
    check(blendFor(0.0f) == 0.0f && blendFor(0.2f) == 0.3f && blendFor(NAN) == 0.0f, "standing, crawling, no speed");
    {
        bool rises = true;
        for (float v = 0.6f; v < 7.2f; v += 0.05f) rises = rises && blendFor(v + 0.05f) > blendFor(v);
        check(rises, "a faster player always gets a faster pace");
    }
    check(orderPace(0.5f, WALK, true) == 3.0f && orderPace(0.5f, SPRINT, true) == 3.0f, "a start into a run is ordered at the top pace");
    check(orderPace(1.9f, SPRINT, false) == 1.9f, "an order renewed on the way keeps the pace");
    check(orderPace(0.5f, RUN, false) == kRunOrder, "a run stays a run while its player slows");
    check(startsRunning(0.0f, 0.3f, 0.7f, RUN), "a start into a run is known from the gait, before the speed");
    check(startsRunning(0.0f, 0.8f, 2.4f, WALK), "faster than any walk: a run");
    check(!startsRunning(0.0f, 1.4f, 1.4f, WALK), "a walk is not ordered as a run");
    check(!startsRunning(4.8f, 5.0f, 5.0f, SPRINT), "a copy at speed is not setting off");
    check(catchPace(5.0f, 0.5f) < 5.4f && catchPace(5.0f, 2.0f) > 7.2f, "a small gap is closed gently, 2 m at the top pace");
    check(walkCap(1.4f, 0.3f, 1.25f) < 1.8f && walkCap(1.4f, 1.0f, 1.25f) > 2.0f, "a walk well behind goes half as fast again");
    check(leaves(0.0f, 0.2f, 0.7f) && !leaves(0.0f, 0.4f, 0.2f) && !leaves(1.4f, 0.4f, 0.9f), "a standing copy leaves with the newest pose");
    check(easesInPlace(0.0f, 0.0f) && !easesInPlace(0.0f, 0.4f) && !easesInPlace(0.2f, 0.0f), "eased to its spot only while its player stands");
    check(lettingGo(STILL, 3.8f, 0) && lettingGo(RUN, 4.0f, 6) && !lettingGo(RUN, 5.0f, 0), "a player lets go of the stick: its gait, or it slows down");
    check(!brakeNow(5.0f, 3.0f, true) && brakeNow(5.0f, 2.4f, true) && brakeNow(5.0f, 2.4f, false), "a copy brakes once its own way to stop is all that is left");
    check(!goesOn(4.0f, 3.6f, RUN, 5.0f) && goesOn(4.0f, 3.0f, RUN, 0.0f), "one uneven pose does not end a brake");
    check(goesOn(1.75f, 1.75f, WALK, 0.2f) && !goesOn(2.5f, 2.5f, WALK, 5.0f), "a run that became a walk ends the brake, once its pace is steady");
    check(!goesOn(1.75f, 1.75f, STILL, 0.2f), "a player letting go does not");
    check(brakeNow(1.7f, 0.9f, true) && !brakeNow(0.8f, 0.1f, true), "a walk brakes as soon as its player lets go, a crawl does not");
    check(!brakeNow(2.2f, 0.1f, false), "a run slowing down to a walk is not stopped");
    check(!orderDead(0.0f, 700, true) && orderDead(0.0f, 1400, true), "a copy setting off has time to turn and go");
    check(orderDead(0.0f, 700, false) && !orderDead(1.0f, 5000, false), "an order that no longer moves a copy is given again");
    check(goToRepeats(200, 0.05f) && !goToRepeats(200, 1.0f) && !goToRepeats(1400, 0.05f), "a go-to its spot is not asked again at once");
    check(walkStart(0.35f, 0.0f, 0.5f, 0.8f) == kWalkStart && walkStart(0.7f, 1.3f, 1.4f, 1.4f) == 0.7f, "a walk sets off at a walk's pace, then goes at its own");
    {
        const float back[2] = {0.0f, -1.0f}, with[2] = {0.0f, 1.0f}, still[2] = {0.0f, 0.0f}, north[2] = {0.0f, 3.4f};
        check(ownAlong(back, north) == 0.0f && ownAlong(with, north) == 1.0f, "a copy that walks the other way has not set off");
        check(ownAlong(back, still) == 1.0f, "its player stands: its own speed");
        check(walkStart(0.57f, ownAlong(back, north), 1.1f, 1.3f) == kBriskStart, "it sets off at a walk's pace too");
    }
    check(tooSoonToTell(0.6f, 100, false) && !tooSoonToTell(1.1f, 100, false), "a walk's first order waits for its pace");
    check(!tooSoonToTell(0.6f, 100, true) && !tooSoonToTell(0.6f, 300, false) && !tooSoonToTell(0.0f, 0, false), "not a run's, not a slow walk's for long, none while its player stands");
    check(walkStart(0.3f, 0.0f, 0.1f, 0.1f) == 0.3f, "a copy whose player stands is not sent off");
    check(walkStart(0.35f, 0.0f, 0.5f, 1.2f) == kBriskStart && kBriskStart >= kRunOrder && walkStartBlend(0.8f) == kWalkStart, "a brisk walk sets off with the game's quick start, a slow one does not");
    check(orderTooSlow(0.6f, 1.9f) && !orderTooSlow(1.9f, 3.0f) && !orderTooSlow(-1.0f, 3.0f), "only a walk's order is given again for more pace");
    check(orderPace(0.8f, WALK, false) == 0.8f, "walking keeps its pace");
    check(orderSpeed(0.8f, RUN) == 4.0f && orderSpeed(0.8f, SPRINT) == 6.5f, "look past acceleration");
    check(orderSpeed(7.0f, SPRINT) == 7.0f, "do not shorten a faster sprint");
    std::printf("gait_test: %d checks, %d failed\n", g_checks, g_failed);
    return g_failed ? 1 : 0;
}
