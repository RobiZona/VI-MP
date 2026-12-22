// loadscreen_test: loadscreen.h (the server's loading screen: the marker, the launcher's folder, when it closes).
// No game, no server.
#include "loadscreen.h"

#include <cstdio>
#include <cstdlib>

static int g_fail = 0;
static void check(bool ok, const char* what) {
    if (!ok) {
        std::printf("FAIL: %s\n", what);
        ++g_fail;
    }
}

static void write(const std::filesystem::path& p, const std::string& body) {
    std::filesystem::create_directories(p.parent_path());
    std::ofstream(p, std::ios::binary) << body;
}

int main() {
    using namespace loadscreen;
    namespace fs = std::filesystem;

    std::string page;
    bool manual = true;
    check(parseMarker("html/index.html", page, manual) && page == "html/index.html" && !manual, "a marker without manual");
    check(parseMarker("./html/index.html\r\nmanual\r\n", page, manual) && page == "html/index.html" && manual, "a manual marker");
    check(!parseMarker("../x.html", page, manual), "a marker out of the resource");
    check(!parseMarker("", page, manual), "an empty marker");

    const fs::path dir = fs::temp_directory_path() / "vimp-loadscreen-test";
    fs::remove_all(dir);
    write(dir / "loadscreen.txt", "vimp-loadscreen\nhtml/index.html\nmanual\n");
    write(dir / "server.json", "{\"type\":\"vimpServer\"}");
    write(dir / "files/html/index.html", "<p>hi</p>");
    write(dir / "files/html/fonts/a.ttf", "font");
    Folder f;
    std::string why;
    check(readFolder(dir, f, why), "a good folder");
    check(f.res == "vimp-loadscreen" && f.page == "html/index.html" && f.manual, "its head");
    check(f.message == "{\"type\":\"vimpServer\"}", "its first message");
    check(f.files.size() == 2 && f.files["html/fonts/a.ttf"] == "font", "its files under their paths");

    write(dir / "loadscreen.txt", "vimp-loadscreen\nhtml/missing.html\nauto\n");
    check(!readFolder(dir, f, why), "a page that is not among its files");
    write(dir / "loadscreen.txt", "bad name!\nhtml/index.html\nauto\n");
    check(!readFolder(dir, f, why), "a bad resource name");
    check(!readFolder(dir / "nothing", f, why), "no folder");
    fs::remove_all(dir);

    check(connectingMessage("Queue: \"3\"\n") == "{\"type\":\"vimpConnecting\",\"eventName\":\"vimpConnecting\",\"message\":\"Queue: \\\"3\\\"\\u000a\"}",
          "a connection step as JSON");
    check(decide(false, false, 0, 5000) == Close::No, "waiting for the player to be in");
    check(decide(false, true, 0, 5000) == Close::Refused, "refused: closes at once");
    check(decide(false, false, 4000, 5000) == Close::In, "in: closes");
    check(decide(true, false, 4000, 5000) == Close::No, "manual: waits for its script");
    check(decide(true, false, 4000, 4000 + kManualMaxMs) == Close::Late, "manual: closes late at the latest");
    check(decide(true, true, 4000, 5000) == Close::Refused, "manual but refused: closes");

    if (g_fail) {
        std::printf("%d failed\n", g_fail);
        return 1;
    }
    std::printf("loadscreen_test: all passed\n");
    return 0;
}
