// typing_test: the typing dots' node and timing (typing.h), no game.
#include "typing.h"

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
    using namespace typing;
    bool on = false;
    check(read(write(true), on) && on, "write/read typing");
    check(read(write(false), on) && !on, "write/read not typing");
    check(!read(std::vector<uint8_t>{}, on), "empty: refused");
    check(read(std::vector<uint8_t>{1, 9, 9}, on) && on, "a newer sender's extra bytes are ignored");
    check(read(std::vector<uint8_t>{2}, on) && !on, "only 1 means typing");

    Sender s;
    check(!s.due(false, 1000), "never typed: nothing to say");
    check(s.due(true, 1000), "the chat opens: said at once");
    s.done(true, 1000);
    check(!s.due(true, 1100), "still typing: not again so soon");
    check(!s.due(false, 1100), "shut within 250 ms: waits");
    check(s.due(false, 1250), "shut: said after 250 ms");
    check(s.due(true, 1000 + kRepeatMs), "still typing: said again every 5 s");
    s.done(false, 1300);
    check(!s.due(false, 99999), "not typing: said once, not repeated");
    check(!s.due(true, 1400), "opened again within 250 ms: waits");
    check(s.due(true, 1550), "opened again: said");

    check(shown(true, 5000, 5000), "just heard: shown");
    check(shown(true, 5000, 5000 + kShowMs - 1), "heard 12 s ago: still shown");
    check(!shown(true, 5000, 5000 + kShowMs), "not heard for 12 s: hidden");
    check(!shown(false, 5000, 5001), "not typing: hidden");
    check(!shown(true, 6000, 5000), "heard in the future (clock changed): hidden");
    check(kRepeatMs * 2 < kShowMs, "a repeat can be lost once without the dots going out");

    std::printf("typing_test: %d checks, %d failed\n", g_checks, g_failed);
    return g_failed ? 1 : 0;
}
