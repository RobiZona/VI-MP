// propshare_test: props of scripts for everyone (propshare.h, W13), no game.
#include <cstdio>
#include "propshare.h"

static int g_checks = 0, g_failed = 0;
#define CHECK(c)                                                       \
    do {                                                               \
        ++g_checks;                                                    \
        if (!(c)) {                                                    \
            ++g_failed;                                                \
            std::printf("FAILED line %d: %s\n", __LINE__, #c);         \
        }                                                              \
    } while (0)

using namespace propshare;

static Look at(float x) {
    Look l;
    l.exists = true;
    l.pos[0] = x;
    return l;
}
static Own madeAt(uint64_t t) {
    Own o;
    o.said.id = 7;
    o.said.model = 0xABCD;
    o.madeAt = t;
    return o;
}

int main() {
    const Params k;
    float budget = 1000.f;
    {  // The bytes: those of proto/src/blob.rs (prop_set_bytes there has the same ones).
        Prop p;
        p.id = 0x0102;
        p.flags = NO_COLLISION;
        p.model = 0x1122334455667788ull;
        p.pos[0] = 1.f;
        p.rot[2] = -2.f;
        const std::vector<uint8_t> b = writeSet(p);
        CHECK(b.size() == 35 && b[0] == 2 && b[1] == 1 && b[2] == 2 && b[3] == 0x88 && b[10] == 0x11);
        CHECK(b[13] == 0x80 && b[14] == 0x3F && b[33] == 0x00 && b[34] == 0xC0);
        std::vector<uint8_t> s = {5, 0};
        s.insert(s.end(), b.begin(), b.end());
        Prop q;
        CHECK(readShown(s, q) && q.owner == 5 && q.id == p.id && q.flags == 2 && q.model == p.model && q.pos[0] == 1.f && q.rot[2] == -2.f);
        s.pop_back();
        CHECK(!readShown(s, q));
        s.push_back(0xFF);
        s[s.size() - 2] = 0xFF;  // not a number
        CHECK(!readShown(s, q));
        uint16_t o = 0, i = 0;
        CHECK(readHidden({5, 0, 7, 1}, o, i) && o == 5 && i == 0x0107 && !readHidden({5, 0, 7}, o, i));
        CHECK(writeGone(0x0107) == (std::vector<uint8_t>{7, 1}));
    }
    {  // Told once settled, then only when it moves, ten times a second at most, then gone with its prop.
        Own o = madeAt(1000);
        CHECK(o.step(k, at(0), true, true, budget, 1100) == NOTHING);
        CHECK(o.step(k, at(0), false, true, budget, 1400) == NOTHING);  // the server has not answered (an older one never does)
        CHECK(o.step(k, at(1), true, true, budget, 1400) == SAY_SET && o.said.pos[0] == 1.f);
        CHECK(o.step(k, at(1.01f), true, true, budget, 2000) == NOTHING);
        CHECK(o.step(k, at(2), true, true, budget, 2000) == SAY_SET);
        CHECK(o.step(k, at(3), true, true, budget, 2050) == NOTHING);
        CHECK(o.step(k, at(3), true, true, budget, 2100) == SAY_SET);
        Look l = at(3);
        l.flags = HIDDEN;
        CHECK(o.step(k, l, true, true, budget, 2200) == SAY_SET && o.said.flags == HIDDEN);
        CHECK(o.step(k, Look{}, true, true, budget, 2300) == SAY_GONE_FORGET);
    }
    {  // Attached right after it was made (a phone in the hand): never told. Let go: told where it lies.
        Own o = madeAt(1000);
        Look l = at(0);
        l.attached = true;
        CHECK(o.step(k, l, true, true, budget, 1200) == NOTHING);
        CHECK(o.step(k, l, true, true, budget, 5000) == NOTHING);
        CHECK(o.step(k, at(4), true, true, budget, 6000) == SAY_SET);
        CHECK(o.step(k, l, true, true, budget, 7000) == SAY_GONE && !o.shared);  // picked up again
        CHECK(o.step(k, l, true, true, budget, 7100) == NOTHING);
        CHECK(o.step(k, Look{}, true, true, budget, 7200) == FORGET);
    }
    {  // The bytes of one that something holds, and what is refused (prop_set_bytes in blob.rs has the same ones).
        Prop p;
        p.id = 0x0102;
        p.flags = NO_COLLISION;
        p.model = 0x1122334455667788ull;
        p.held.net = 0x0304;
        p.held.bone = -2;
        p.held.off[0] = 1.f;
        p.held.rot[2] = -2.f;
        p.held.bits = 5;
        p.held.order = 2;
        const std::vector<uint8_t> b = writeSet(p);
        CHECK(b.size() == 67 && b[2] == 6 && b[35] == 4 && b[36] == 3 && b[37] == 0xFE && b[40] == 0xFF);
        CHECK(b[43] == 0x80 && b[44] == 0x3F && b[63] == 0 && b[64] == 0xC0 && b[65] == 5 && b[66] == 2);
        std::vector<uint8_t> s = {5, 0};
        s.insert(s.end(), b.begin(), b.end());
        Prop q;
        CHECK(readShown(s, q) && q.held == p.held && q.flags == NO_COLLISION);
        s[37] = s[38] = 0;
        CHECK(!readShown(s, q));
        s[37] = 4;
        s.pop_back();
        CHECK(!readShown(s, q));
    }
    {  // Held by someone the others have: told once, not as it goes about; again when it is held another way or let go.
        Own o = madeAt(1000);
        Look l = at(0);
        l.attached = true;
        l.held.net = 3;
        CHECK(o.step(k, l, true, true, budget, 1200) == NOTHING);
        CHECK(o.step(k, l, true, true, budget, 1300) == SAY_SET && o.said.held.net == 3);
        l.pos[0] = 50.f;
        CHECK(o.step(k, l, true, true, budget, 2000) == NOTHING);
        l.held.bone = 9;
        CHECK(o.step(k, l, true, true, budget, 2100) == SAY_SET && o.said.held.bone == 9);
        CHECK(o.step(k, at(50), true, true, budget, 2200) == SAY_SET && !o.said.held.net && o.said.pos[0] == 50.f);
        l.held.net = 0;  // held by something only this game has
        CHECK(o.step(k, l, true, true, budget, 2300) == SAY_GONE);
    }
    {  // No room, too far, refused, and no messages left.
        Own o = madeAt(0);
        CHECK(o.step(k, at(0), true, false, budget, 1000) == NOTHING);
        Look far = at(0);
        far.dist = 251.f;
        CHECK(o.step(k, far, true, true, budget, 1000) == NOTHING);
        CHECK(o.step(k, at(0), true, true, budget, 1000) == SAY_SET);
        o.refused(k, 1100);
        CHECK(o.step(k, at(0), true, true, budget, 5000) == NOTHING);
        CHECK(o.step(k, at(0), true, true, budget, 6100) == SAY_SET);
        far.pos[0] = 300.f;
        CHECK(o.step(k, far, true, false, budget, 7000) == SAY_SET);  // told already: its moves go on
        float none = 0.5f;
        CHECK(o.step(k, at(9), true, true, none, 8000) == NOTHING && none == 0.5f);
        none = 1.5f;
        CHECK(o.step(k, at(9), true, true, none, 8000) == SAY_SET && none == 0.5f);
    }
    {  // A copy glides, turns the short way round, and is placed when it went far at once.
        Glide g;
        Prop p;
        p.rot[2] = 3.1f;
        g.place(p);
        float v[6];
        CHECK(g.read(k, 1000, v) && v[0] == 0.f);
        p.pos[0] = 1.f;
        p.rot[2] = -3.1f;
        g.move(k, p, 1000);
        CHECK(!g.read(k, 1060, v) && std::fabs(v[0] - 0.5f) < 1e-3f && std::fabs(v[5] - 3.14159f) < 1e-2f);
        p.pos[0] = 2.f;
        g.move(k, p, 1060);  // moved again on its way: from where it is drawn
        CHECK(!g.read(k, 1060, v) && std::fabs(v[0] - 0.5f) < 1e-3f);
        CHECK(g.read(k, 1180, v) && v[0] == 2.f);
        p.pos[0] = 50.f;
        g.move(k, p, 1200);
        CHECK(g.read(k, 1200, v) && v[0] == 50.f);
    }
    std::printf("propshare_test: %d checks, %d failed\n", g_checks, g_failed);
    return g_failed != 0;
}
