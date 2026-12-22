// Tests of boomshield.h: how long who is near another game's explosion is kept from it.
// g++ -std=c++17 client/boomshield_test.cpp -o t && ./t
#include <cstdio>

#include "boomshield.h"

int g_failed = 0;
void check(bool ok, const char* what) {
    if (ok) return;
    ++g_failed;
    std::printf("FAIL %s\n", what);
}

int main() {
    using boomshield::Shield;
    {
        Shield s;  // 60 frames a second: the time decides
        s.add(1, 2, 1000);
        uint64_t t = 1000, freed = 0;
        for (int i = 0; i < 100 && !freed; ++i) {
            t += 16;
            for (auto& h : s.over(t)) {
                check(h.a == 1 && h.b == 2, "the one that was held");
                freed = t;
            }
        }
        check(freed >= 1500 && freed < 1520, "held for 500 ms");
        check(s.size() == 0 && s.over(t + 1000).empty(), "let go once");
    }
    {
        Shield s;  // 10 frames a second: the frames decide
        s.add(1, 2, 0);
        int frames = 0;
        for (uint64_t t = 100; s.size() && frames < 1000; t += 100) {
            s.over(t);
            ++frames;
        }
        check(frames == boomshield::kFrames, "held for as many frames in a slow game");
    }
    {
        Shield s;  // a second blast while held
        s.add(1, 2, 0);
        s.add(3, 4, 0);
        check(s.extend(1, 2, 400) && !s.extend(9, 9, 400), "only who is held is held for longer");
        s.add(1, 2, 400);
        check(s.size() == 2, "nobody twice");
        for (int i = 0; i < 40; ++i) s.over(450);
        check(s.size() == 2, "nobody let go early");
        auto o = s.over(600);
        check(o.size() == 1 && o[0].a == 3, "the first blast's time is over for the other one");
        o = s.over(900);
        check(o.size() == 1 && o[0].a == 1, "and later for the one held for longer");
    }
    std::printf(g_failed ? "%d failed\n" : "ok\n", g_failed);
    return g_failed ? 1 : 0;
}
