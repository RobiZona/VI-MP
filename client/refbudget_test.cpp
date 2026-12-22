#include "refbudget.h"
#undef NDEBUG
#include <cassert>
#include <cstdio>

int main() {
    using refbudget::room;
    assert(room(0, 0) == 0);          // not read
    assert(room(1000, 1001) == 0);    // no table's numbers
    assert(room(1000, 0) == 750);
    assert(room(1000, 749) == 1);
    assert(room(1000, 750) == 0);     // the game's part starts
    assert(room(1000, 1000) == 0);
    assert(room(0xFFFFFFFFu, 0xFFFFFFFFu) == 0);

    // The lists for resources stop at half, the client's own work goes on.
    assert(room(1000, 499, refbudget::For::List) == 1);
    assert(room(1000, 500, refbudget::For::List) == 0);
    assert(room(1000, 500) == 250);

    // Asking for everything, over and over, never takes the game's part.
    uint32_t used = 300;
    for (int i = 0; i < 5000; ++i)
        if (room(1000, used)) ++used;
    assert(used == 750);
    used -= 10;  // some were deleted: their places can be used again
    assert(room(1000, used) == 10);
    std::puts("refbudget: ok");
}
