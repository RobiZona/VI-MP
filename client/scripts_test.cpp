// scripts_test: the client scripts (scripts.cpp) against a real vimp-server, with no game.
//
//   vimp-server --bind 127.0.0.1:7799 --cfg <server.cfg>
//   scripts_test [127.0.0.1:7799] [seconds 12]
//
// One client: joins, says HELLO_SCRIPTS, gets the resources and runs their client scripts here,
// with natives answered by stubs (zeros; PlayerPedId a ped, GetEntityCoords a fixed place).
// Prints what the scripts log. Exit code 0 when resources started and no script error happened.
// VIMP_TEST_REMOTE=1: there is also another player, whose copy is made again after 4 s and who leaves after 8 s,
// and the blips the scripts add and remove on it are counted.
#include <filesystem>
#include <fstream>
#include <iterator>
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>

#include <cstdio>
#include <cstring>

#include "host/host.h"
#include "native_prompts.h"
#include "nui.h"
#include "blip_legend.h"
#include "blip_scale.h"
#include "gameevents.h"
#include "kvp_namespace.h"
#include "map_text.h"
#include "scripts.h"
#include "scriptvehiclejobs.h"
#include "voice.h"
#include "wire.h"

#pragma comment(lib, "ws2_32.lib")

using namespace wire;

// ---- native stubs (what the host gives in the game) ----
namespace {
uint64_t g_nativeId = 0;
uint64_t g_cells[16];
int g_nativeCalls = 0;
uint64_t g_pushed[16];
int g_pushedN = 0;
int g_blipsAdded = 0, g_blipsRemoved = 0;
int g_failedRemoval = 0;
uint64_t g_lastRemoved = 0;
int g_healthSets = 0;                 // SET_ENTITY_HEALTH calls
int g_tasks = 0, g_deletes = 0;       // TASK_HANDS_UP and DELETE_ENTITY calls
uint64_t g_taskPed[2] = {};           // whom the last TASK_HANDS_UP was for
float g_fuelLevel = 15.0f;
int g_fuelWrites = 0;
uint64_t g_goneEntity = 0;            // DOES_ENTITY_EXIST says no to this one (its first half)
std::vector<uint64_t> g_modelArgs;    // IS_MODEL_A_VEHICLE sees one hash cell per call
}  // namespace

void vimp::host::beginNative(uint64_t id) {
    g_nativeId = id;
    g_pushedN = 0;
    ++g_nativeCalls;
}
void vimp::host::pushCell(uint64_t v) {
    if (g_pushedN < 16) g_pushed[g_pushedN++] = v;
}
uint64_t* vimp::host::runNative() {
    memset(g_cells, 0, sizeof g_cells);
    if (g_nativeId == 0x6471F11FF69D8A77ull) {  // PLAYER_PED_ID
        g_cells[0] = 0x1111;
        g_cells[1] = 0x2222;
    } else if (g_nativeId == 0xA5AE6BE6FB06821Bull) {  // _UI_PROMPT_REGISTER_BEGIN: a prompt id
        g_cells[0] = 7;
    } else if (g_nativeId == 0x6C660BB25792A0F9ull) {  // GET_ENTITY_COORDS
        float v[4] = {-2349.1f, -5531.3f, 7.0f, 0};
        memcpy(g_cells, v, sizeof v);
    } else if (g_nativeId == 0x95BE623A0D24F67Eull || g_nativeId == 0x9749C5EA51F1FB46ull) {
        // Only the two cells returned by PLAYER_PED_ID identify the ped. Echo the speed vector's flag.
        const bool speed = g_nativeId == 0x95BE623A0D24F67Eull;
        if (g_pushedN == (speed ? 3 : 2) && g_pushed[0] == 0x1111 && g_pushed[1] == 0x2222) {
            float v[4] = {1, -2, speed ? static_cast<float>(g_pushed[2]) : 3.0f, 0};
            memcpy(g_cells, v, sizeof v);
        }
    } else if (g_nativeId == 0xD1F0E9882BD42914ull) {  // DOES_ENTITY_EXIST
        g_cells[0] = !g_goneEntity || g_pushed[0] != g_goneEntity;
    } else if (g_nativeId == 0xD21824F5CAB09D98ull && g_pushedN == 1) {  // IS_MODEL_A_VEHICLE
        g_modelArgs.push_back(g_pushed[0]);
    } else if (g_nativeId == 0x6DEF2C9A2589560Cull && g_pushedN == 2) {  // GET_ENTITY_MODEL
        g_cells[0] = 0xFFFFFFFF12345678ull;
    } else if (g_nativeId == 0xA03313B33C26950Bull) {  // IS_ENTITY_A_VEHICLE
        g_cells[0] = g_pushedN == 2 && g_pushed[0] >= 0x30 && g_pushed[0] <= 0x70;
    } else if (g_nativeId == 0x9D3825FF88C2ACF0ull && g_pushedN == 4 && g_pushed[2] && g_pushed[3]) {
        if (g_pushed[0] != 0x70) {  // An unavailable tank leaves the caller's out parameters untouched.
            const float capacity = 60.0f;
            memcpy(reinterpret_cast<void*>(g_pushed[2]), &capacity, sizeof capacity);
            memcpy(reinterpret_cast<void*>(g_pushed[3]), &g_fuelLevel, sizeof g_fuelLevel);
        }
    } else if (g_nativeId == 0x27AF2B2CB362AC7Bull && g_pushedN == 3) {
        ++g_fuelWrites;
        float fraction;
        memcpy(&fraction, &g_pushed[2], sizeof fraction);
        g_fuelLevel = 60.0f * fraction;
    } else if (g_nativeId == 0x2FAB58182347222Aull && g_pushedN == 3 && g_pushed[1] && g_pushed[2]) {
        const float low[4] = {-1.0f, -2.0f, -0.5f, 0}, high[4] = {1.0f, 2.0f, 1.5f, 0};
        memcpy(reinterpret_cast<void*>(g_pushed[1]), low, sizeof low);
        memcpy(reinterpret_cast<void*>(g_pushed[2]), high, sizeof high);
    } else if (g_nativeId == 0xD77EC09603574DC0ull && g_pushedN) {  // GET_WATER_HEIGHT: writes, whatever it was given
        const float height = 1.5f;
        memcpy(reinterpret_cast<void*>(g_pushed[g_pushedN - 1]), &height, sizeof height);
        g_cells[0] = 1;
    } else if (g_nativeId == 0x9CE61954D5D63565ull && g_pushedN >= 2 && !(g_pushed[g_pushedN - 1] & 15)) {
        // GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD: the game faults on a normal that is not 16-byte aligned; no ground here.
        const float height = 5.5f;
        memcpy(reinterpret_cast<void*>(g_pushed[g_pushedN - 2]), &height, sizeof height);
        g_cells[0] = 1;
    } else if (g_nativeId == 0x465FE2ABC5781BB4ull) {  // GET_CURRENT_PED_WEAPON(ped, out, int, bool): writes, whatever it was given
        const uint32_t pistol = 0x362C337E;
        memcpy(reinterpret_cast<void*>(g_pushed[2]), &pistol, sizeof pistol);
        g_cells[0] = g_pushedN == 5 && g_pushed[0] == 0x1111 && g_pushed[1] == 0x2222 && g_pushed[3] == 0 && g_pushed[4] == 1;
    } else if (g_nativeId == 0x9CD285459F2C40F9ull) {  // GET_VEHICLE_COLOURS(vehicle, out, out)
        const int one = 11, two = 22;
        memcpy(reinterpret_cast<void*>(g_pushed[2]), &one, sizeof one);
        memcpy(reinterpret_cast<void*>(g_pushed[3]), &two, sizeof two);
    } else if (g_nativeId == 0x865806EF0D154CE6ull) {  // TASK_HANDS_UP
        ++g_tasks;
        memcpy(g_taskPed, g_pushed, sizeof g_taskPed);
    } else if (g_nativeId == 0x742054EA53D89812ull) {  // SET_ENTITY_HEALTH
        ++g_healthSets;
    } else if (g_nativeId == 0x42E65B68B32C7387ull) {  // DELETE_ENTITY
        ++g_deletes;
    } else if (g_nativeId == 0xF47CF152597E83EEull && g_pushedN == 2 && g_pushed[1]) {  // GET_ENTITY_PLAYER_IS_FREE_AIMING_AT
        Entity aimed;
        aimed.a = 0x5001;  // the first ped of pedTest
        aimed.b = 7;
        memcpy(reinterpret_cast<void*>(g_pushed[1]), &aimed, sizeof aimed);
        g_cells[0] = 1;
    } else if (g_nativeId == 0x2591839EDC08B3D0ull || g_nativeId == 0x09692FFDAAB262ACull) {
        g_cells[0] = 100 + static_cast<uint64_t>(++g_blipsAdded);
    } else if ((g_nativeId == 0xB8555AB50D3C3625ull || g_nativeId == 0xC1E34A625065B4E0ull) && g_pushedN) {
        uint64_t* at = reinterpret_cast<uint64_t*>(g_pushed[0]);
        if (!at || *at == static_cast<uint64_t>(g_failedRemoval)) return g_cells;
        g_lastRemoved = *at;
        *at = 0;
        ++g_blipsRemoved;
    }
    return g_cells;
}
BOOL vimp::host::hasNative(uint64_t) { return TRUE; }
// SetGameKeyboardBlocked asks the host to block the game's keys each frame; nothing to block here.
void vimp::host::blockInput(uint32_t) {}
BOOL vimp::host::readPads(PadState*) { return FALSE; }

namespace {

SOCKET g_s = INVALID_SOCKET;
sockaddr_in g_server{};
int g_id = -1;
RelSend g_tx;
RelRecv g_rx;
std::vector<uint8_t> g_blob;
uint8_t g_blobKind = 0;
int g_errors = 0;
int g_shotBusy = 0;
int g_shotAnswers = 0;  // TakeVimpScreenshot answers seen by the drawing test
int g_blobs[32] = {};
int g_rels = 0;
int g_prompts = 0;  // prompts the scripts registered (native_prompts saw them)

void send(const Writer& w) {
    sendto(g_s, reinterpret_cast<const char*>(w.b.data()), static_cast<int>(w.b.size()), 0,
           reinterpret_cast<const sockaddr*>(&g_server), sizeof g_server);
}

void sendBlob(uint8_t kind, const std::vector<uint8_t>& body) {
    size_t off = 0;
    do {
        size_t n = std::min(kMaxData, body.size() - off);
        Item it;
        it.kind = ITEM_BLOB;
        it.blobKind = kind;
        it.more = off + n < body.size() ? 1 : 0;
        it.data.assign(body.begin() + off, body.begin() + off + n);
        g_tx.push(it);
        off += n;
    } while (off < body.size());
}

void receive() {
    uint8_t buf[1500];
    for (;;) {
        int n = recv(g_s, reinterpret_cast<char*>(buf), sizeof buf, 0);
        if (n < 3) break;
        Reader r{buf + 3, static_cast<size_t>(n - 3)};
        switch (buf[2]) {
        case WELCOME: {
            uint16_t got = r.get<uint16_t>();
            if (r.ok && g_id < 0) {
                g_id = got;
                printf("welcome, id %d\n", g_id);
                sendBlob(14, {});  // HELLO_LATENT
                if (scripts::javascript()) sendBlob(50, {});
                if (scripts::csharp()) sendBlob(51, {});
                sendBlob(1, {});   // HELLO_SCRIPTS
            }
            break;
        }
        case REFUSE:
            printf("refused: %s\n", r.str().c_str());
            exit(2);
        case REL: {
            uint32_t sq = r.get<uint32_t>();
            Item it = r.item();
            ++g_rels;
            if (!r.ok) { printf("bad REL item kind %u\n", it.kind); break; }
            for (const Item& got : g_rx.onRel(sq, std::move(it))) {
                if (got.kind != ITEM_BLOB) continue;
                if (g_blobKind != got.blobKind) {
                    g_blob.clear();
                    g_blobKind = got.blobKind;
                }
                g_blob.insert(g_blob.end(), got.data.begin(), got.data.end());
                if (!got.more) {
                    std::vector<uint8_t> body;
                    body.swap(g_blob);
                    g_blobKind = 0;
                    if (got.blobKind < 32) ++g_blobs[got.blobKind];
                    scripts::onBlob(got.blobKind, body);
                }
            }
            break;
        }
        case ACK: {
            uint32_t upto = r.get<uint32_t>(), mask = r.get<uint32_t>();
            if (r.ok) g_tx.onAck(upto, mask);
            break;
        }
        default: break;
        }
    }
}

void putTestString(std::vector<uint8_t>& out, const std::string& s) {
    out.push_back(static_cast<uint8_t>(s.size()));
    out.push_back(static_cast<uint8_t>(s.size() >> 8));
    out.insert(out.end(), s.begin(), s.end());
}

void startTestResource(const std::string& name, const std::string& code) {
    std::vector<uint8_t> file;
    putTestString(file, name);
    putTestString(file, "client.lua");
    file.insert(file.end(), code.begin(), code.end());
    scripts::onBlob(3, file);
    std::vector<uint8_t> start;
    putTestString(start, name);
    putTestString(start, "client.lua");
    scripts::onBlob(4, start);
}

int rawNuiTest(const char* helper) {
    WSADATA wsa{};
    if (WSAStartup(MAKEWORD(2, 2), &wsa)) return 1;
    static bool passed = false;
    scripts::Env env;
    env.nuiHost = helper;
    env.nuiIngame = false;
    env.log = [](const char* line) {
        std::puts(line);
        if (std::strstr(line, "script error")) ++g_errors;
        if (std::strstr(line, "raw NUI integration passed")) passed = true;
    };
    env.say = [](const std::string& line, concore::Level) {
        std::printf("%s\n", line.c_str());
        if (line.find("raw NUI integration passed") != std::string::npos) passed = true;
    };
    scripts::init(env, ".");
    auto file = [](const std::string& name, const std::string& data) {
        std::vector<uint8_t> blob;
        putTestString(blob, "rawtest");
        putTestString(blob, name);
        blob.insert(blob.end(), data.begin(), data.end());
        scripts::onBlob(3, blob);
    };
    file("__vimp_ui_page", "index.html");
    file("static.txt", "static file");
    file("api/item", "route file");
    file("index.html", R"html(<!doctype html><html><head></head><body><script>
(async () => {
 try {
  const put=await fetch('https://rawtest/api/item?q=1',{method:'PUT',headers:{'X-Test':'yes'},body:new Uint8Array([0,255,128,65])});
  const a=[...new Uint8Array(await put.arrayBuffer())].join(',');
  const get=await fetch('https://cfx-nui-rawtest/api/item?q=2');
  const b=await get.text(), staticFile=await (await fetch('/static.txt')).text();
  await new Promise((ok,fail)=>{const s=document.createElement('script');s.src='/api/script.js?q=3';s.onload=ok;s.onerror=fail;document.head.appendChild(s)});
  await fetch('https://rawtest/prepare',{method:'POST'});
  const normal=await (await fetch('/api/item?normal')).json();
  await fetch('https://rawtest/unregister',{method:'POST'});
  const restored=await (await fetch('/api/item')).text();
  const good=put.status===201&&put.headers.get('x-reply')==='yes'&&a==='0,255,128,65'&&get.status===202&&b==='get body'&&staticFile==='static file'&&window.rawScriptLoaded===true&&normal.ok===true&&restored==='route file';
  await fetch('https://rawtest/done',{method:'POST',body:JSON.stringify({good})});
 } catch(e) { console.error('raw test: '+e.stack); }
})();
</script></body></html>)html");
    startTestResource("rawtest", R"lua(
        local count = 0
        RegisterRawNuiCallback('removed', function() error('removed route was called') end)
        UnregisterRawNuiCallback('removed')
        RegisterRawNuiCallback('api', function(req, cb)
            assert(req.resource == 'rawtest')
            if req.method == 'PUT' then
                assert(req.path == '/item?q=1' and req.headers['x-test'] == 'yes')
                assert(req.body == string.char(0, 255, 128, 65))
                cb({status=201, headers={['x-reply']='yes'}, body=req.body})
            elseif req.path == '/item?q=2' then
                assert(req.method == 'GET' and req.body == '')
                cb({status=202, headers={}, body='get body'})
            elseif req.path == '/script.js?q=3' then
                cb({status=200, headers={['content-type']='text/javascript'}, body='window.rawScriptLoaded=true'})
            else error('unexpected raw request: ' .. tostring(req.path)) end
        end)
        RegisterRawNuiCallback('api', function() count = count + 1 end)
        RegisterNUICallback('prepare', function(_, cb)
            RegisterNUICallback('api/item', function(_, answer) answer({ok=true}) end)
            cb({})
        end)
        RegisterNUICallback('unregister', function(_, cb)
            UnregisterRawNuiCallback('api')
            cb({})
        end)
        RegisterNUICallback('done', function(data, cb)
            assert(data.good and count == 3)
            cb({})
            print('raw NUI integration passed')
        end)
    )lua");
    const std::string queued = nui::pendingFramesForTest();
    size_t at = 0;
    bool pageQueued = false;
    std::vector<std::string> routes;
    auto u32 = [&](size_t& pos, size_t end, uint32_t& result) {
        if (pos > end || end - pos < 4) return false;
        std::memcpy(&result, queued.data() + pos, 4);
        pos += 4;
        return true;
    };
    auto field = [&](size_t& pos, size_t end, std::string& result) {
        uint32_t length = 0;
        if (!u32(pos, end, length) || length > end - pos) return false;
        result.assign(queued.data() + pos, length);
        pos += length;
        return true;
    };
    while (at < queued.size()) {
        uint32_t length = 0;
        if (!u32(at, queued.size(), length) || !length || length > queued.size() - at) {
            std::puts("FAIL: invalid queued NUI frame");
            return 1;
        }
        const size_t end = at + length;
        const uint8_t kind = static_cast<uint8_t>(queued[at++]);
        if (kind == 2) pageQueued = true;
        if (kind == 20) {
            std::string resource, name, enabled;
            if (pageQueued || !field(at, end, resource) || !field(at, end, name) ||
                !field(at, end, enabled) || at != end || resource != "rawtest") {
                std::puts("FAIL: raw route was not queued before its page");
                return 1;
            }
            routes.push_back(name + ":" + enabled);
        }
        at = end;
    }
    if (!pageQueued || routes != std::vector<std::string>{"removed:1", "removed:0", "api:1", "api:1"}) {
        std::puts("FAIL: startup raw route announcements differ");
        return 1;
    }
    const uint64_t deadline = GetTickCount64() + 30000;
    while (!passed && !g_errors && GetTickCount64() < deadline) {
        scripts::tick();
        Sleep(10);
    }
    // A page that goes away with the focus gives it back: the game gets its keys again.
    nui::focus("rawtest", true, true);
    const bool held = nui::focused();
    scripts::reset();
    const bool released = !nui::focused();
    nui::shutdown();
    WSACleanup();
    if (!passed) std::puts("FAIL: raw NUI integration did not finish");
    if (!held || !released) std::puts("FAIL: a dropped page kept the focus");
    return passed && held && released && !g_errors ? 0 : 1;
}

int npcOutfitTest() {
    scripts::Env env;
    static bool passed = false;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
        if (std::strstr(line, "outfit assertions passed")) passed = true;
    };
    using Rows = std::vector<std::array<uint32_t, 3>>;
    env.sharedNpcs = []() { return std::vector<scripts::Env::Npc>{{72, Entity{1, 2}}}; };
    env.npcOutfit = [](uint16_t net, uint32_t hash, uint32_t variant, uint32_t slot, Rows& rows) -> const char* {
        if (net != 72) return "not owner";
        if (!hash) rows = {{0xAAAAFFFF, 0xDEADBEEF, 0x1B3E549C}};
        else if (hash != 0xAAAAFFFF || variant != 0xDEADBEEF || slot != 0x1B3E549C) return "changed";
        return nullptr;
    };
    scripts::init(env, ".");
    startTestResource("wardrobe", R"lua(
        assert(GetSharedNpcs()[72] > 0)
        local item = GetSharedNpcOutfit(72)[1]
        assert(item.hash == 0xAAAAFFFF and item.variant == 0xDEADBEEF and item.category == 0x1B3E549C)
        local missing, why = GetSharedNpcOutfit(73)
        assert(missing == nil and why == 'not owner')
        local remove = RemoveSharedNpcOutfitPiece
        assert(not pcall(GetSharedNpcOutfit, 65536))
        assert(not pcall(remove, 0, 1, 0, 1))
        assert(not pcall(remove, 72, 0, 0, 1))
        assert(not pcall(remove, 72, 1, -1, 1))
        assert(not pcall(remove, 72, 1, 0, 0x100000000))
        assert(not pcall(remove, 72, 1, 0, 0))
        assert(not remove(73, item.hash, item.variant, item.category))
        assert(not remove(72, item.hash, 0, item.category))
        assert(remove(72, item.hash, item.variant, item.category))
        print('outfit assertions passed')
    )lua");
    scripts::reset();
    return passed && !g_errors ? 0 : 1;
}

int languageTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    scripts::init(env, ".");
    SetEnvironmentVariableA("VIMP_LAUNCHER_LANGUAGE", nullptr);
    startTestResource("automatic", "assert(GetPlayerLanguage() == nil)");
    SetEnvironmentVariableA("VIMP_LAUNCHER_LANGUAGE", "pt-BR");
    startTestResource("explicit", "assert(GetPlayerLanguage() == 'pt-BR')");
    SetEnvironmentVariableA("VIMP_LAUNCHER_LANGUAGE", "invalid/value");
    startTestResource("invalid", "assert(GetPlayerLanguage() == nil)");
    return g_errors ? 1 : 0;
}

bool blipFilterTest() {
    using namespace blip_legend::detail;
    uint32_t values[4] = {0x50E51B78};
    Keys keys{4, 1, values};
    blip_legend::Membership m;
    if (filter(keys, true, m) || !m.tagged || filter(keys, true, m)
        || keys.count != 2 || values[1] != kPersonalKey) return false;
    values[keys.count++] = 123;
    if (filter(keys, false, m) || m.tagged || filter(keys, false, m)
        || keys.count != 2 || values[0] != 0x50E51B78 || values[1] != 123) return false;
    // A pre-existing key belongs to the game. Neither toggle can remove it.
    values[keys.count++] = kPersonalKey;
    if (filter(keys, true, m) || m.tagged || filter(keys, false, m) || keys.count != 3) return false;
    keys.count = keys.capacity + 1;
    return filter(keys, true, m) != nullptr;
}

int blipNameTest() {
    if (!blipFilterTest()) return 1;
    const float limits[4] = {64, 1, 128, 1};
    float icon[2] = {};
    for (float scale : {1.5f, 1.5f, 1.0f}) {
        if (!blip_scale::compute(96, 64, limits, scale, icon)
            || std::abs(icon[0] - scale * 2 / 3) > 0.00001f || icon[1] != scale) return 1;
    }
    if (blip_scale::compute(0, 0, limits, 1, icon) || blip_scale::valid(0) || blip_scale::valid(4.01f)) return 1;
    static bool completed = false;
    static bool recycled = false;
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
        if (std::strstr(line, "blip name checks passed")) completed = true;
        if (std::strstr(line, "blip ownership checks passed")) recycled = true;
    };
    scripts::init(env, ".");
    // No loaded game. Valid arguments reach the build guard, malformed ones never reach game code.
    g_failedRemoval = 103;
    startTestResource("blip_names", R"lua(
        local pin = BlipAddForCoords(123, 1, 2, 3)
        assert(pin == 101)
        local function mapError(expected, ok, reason)
            assert(ok == false and reason == expected, tostring(reason))
        end
        mapError("invalid_icon", CreateMapCategory("shops", "Shops", {}))
        mapError("invalid_icon", SetMapCategoryIcon("shops", nil))
        for _, key in ipairs({false, 0.5, "", "123", "0x", "0xZZ", "0xABCXYZ", "0x10000000000000000",
                               "bad\0name", "a/b", string.rep("a", 129)}) do
            mapError("invalid_icon", SetMapCategoryIcon("shops", key))
            mapError("invalid_icon", CreateMapCategory("shops", "Shops", key))
        end
        for _, key in ipairs({0, -1, 0x100000000, 0x9F9F2856EB95939E, "0xEF408E04", "0X9F9F2856EB95939E",
                               "app_icon_police_scanner"}) do
            mapError("map_unavailable", SetMapCategoryIcon("shops", key))
            mapError("map_unavailable", CreateMapCategory("shops", "Shops", key))
        end
        mapError("picture_missing", SetMapCategoryIcon("shops", "none.png"))
        mapError("picture_missing", CreateMapCategory("shops", "Shops", "html/none.PNG"))
        mapError("invalid_highlight", SetMapCategoryHighlighted("shops", 1))
        mapError("map_unavailable", SetMapCategoryHighlighted("shops", true))
        mapError("map_unavailable", SetMapCategoryIcon("shops", 0xEF408E04))
        assert(SetMapCategoryIconColor and SetMapCategoryHighlightColor)
        for _, setColor in ipairs({SetMapCategoryIconColor, SetMapCategoryHighlightColor}) do
            mapError("invalid_color", setColor("shops"))
            for _, value in ipairs({-1, 0x1000000, 0xFFFFFFFF, 0.5, "123", false}) do
                mapError("invalid_color", setColor("shops", value))
            end
            mapError("map_unavailable", setColor("shops", 0))
            mapError("map_unavailable", setColor("shops", 0xFFFFFF))
            mapError("map_unavailable", setColor("shops", nil))
        end
        mapError("invalid_visibility", SetMapCategoryVisible("story", 1))
        mapError("invalid_parent", SetBlipMapGroup(pin, false))
        mapError("not_owned", SetBlipMapGroup(102, "shops"))
        mapError("map_unavailable", CreateMapCategory("shops", "Shops"))
        mapError("map_unavailable", CreateMapGroup("shops", "food", "Food"))
        mapError("map_unavailable", AddMapHeading("shops", "Food"))
        mapError("map_unavailable", SetBlipMapGroup(pin, nil))
        mapError("map_unavailable", RemoveMapCategory("shops"))
        mapError("unknown_element", SetMapElementVisible("clock", false))
        mapError("invalid_visibility", SetMapElementVisible("cash", 1))
        assert(SetMapElementVisible("cash", false) == true and SetMapElementVisible("cash", true) == true)
        mapError("invalid_handle", SetBlipDescription(0, "Opening hours"))
        mapError("not_owned", SetBlipDescription(102, "Opening hours"))
        mapError("invalid_text", SetBlipDescription(pin, false))
        mapError("invalid_text", SetBlipDescription(pin, "~n~"))
        mapError("invalid_icon", SetBlipDescription(pin, "Open", "other"))
        mapError("unsupported", SetBlipDescription(pin, "Open", "cash"))
        mapError("unsupported", SetBlipDescription(pin, ""))
        local function fails(id, text, expected)
            local ok, why = SetBlipCustomName(id, text)
            assert(ok == false and why == expected, tostring(why))
        end
        for _,id in ipairs({0, -1, 1.5, 0x100000001, false, "42"}) do
            fails(id, "Bank", "invalid_handle")
        end
        for _,text in ipairs({false, 42, {}, "", "  ", "~red~", '"', "a\0b", "\n",
                              "\xC0\x80", "\xED\xA0\x80", "\u{2028}", "\u{2029}", string.rep("Ä", 33)}) do
            fails(pin, text, "invalid_text")
        end
        fails(pin, "Café", "unsupported")
        fails(pin, string.rep("Ä", 32), "unsupported")
        local function rejects(fn, id, value, reason)
            local ok, why = fn(id, value)
            assert(ok == false and why == reason, tostring(why))
        end
        for _,id in ipairs({0, -1, 1.5, 0x100000001, false, "42"}) do
            rejects(SetBlipIconScale, id, 1, "invalid_handle")
            rejects(SetBlipInLegend, id, true, "invalid_handle")
        end
        for _,scale in ipairs({false, 0/0, math.huge, -1, 0, 0.09, 4.1, "2"}) do
            rejects(SetBlipIconScale, pin, scale, "invalid_scale")
        end
        for _,value in ipairs({1, 0, "true", {}}) do
            rejects(SetBlipInLegend, pin, value, "invalid_visibility")
        end
        rejects(SetBlipInLegend, pin, nil, "invalid_visibility")
        rejects(SetBlipInLegend, pin, true, "unsupported")
        rejects(SetBlipInLegend, pin, false, "unsupported")
        rejects(SetBlipIconScale, pin, 0.1, "unsupported")
        rejects(SetBlipIconScale, pin, 4, "unsupported")
        RemoveBlip(Citizen.PointerValueIntInitialized(pin))
        fails(pin, "Bank", "not_owned")
        rejects(SetBlipInLegend, pin, true, "not_owned")
        rejects(SetBlipIconScale, pin, 1, "not_owned")
        local second = Citizen.InvokeNative(0x09692FFDAAB262AC, 123, 1, 2, 3)
        assert(second == 102)
        rejects(SetBlipInLegend, second, true, "unsupported")
        Citizen.InvokeNative(0xC1E34A625065B4E0, Citizen.PointerValueIntInitialized(second), nil)
        rejects(SetBlipInLegend, second, true, "not_owned")
        local retained = BlipAddForCoords(123, 1, 2, 3)
        RemoveBlip(Citizen.PointerValueIntInitialized(retained))
        rejects(SetBlipIconScale, retained, 1, "unsupported")
        AddEventHandler("test:recycled", function()
            rejects(SetBlipInLegend, retained, true, "not_owned")
            print("blip ownership checks passed")
        end)
        print("blip name checks passed")
    )lua");
    g_failedRemoval = 0;
    g_blipsAdded = 2;  // simulate reuse of the exact same handle
    startTestResource("other_resource", R"lua(
        local ok, why = SetBlipIconScale(103, 1)
        assert(not ok and why == "not_owned")
        ok, why = SetBlipCustomName(103, "Bank")
        assert(not ok and why == "not_owned")
        ok, why = SetBlipInLegend(103, true)
        assert(not ok and why == "not_owned")
        assert(BlipAddForCoords(123, 1, 2, 3) == 103)
        ok, why = SetBlipInLegend(103, true)
        assert(not ok and why == "unsupported")
        TriggerEvent("test:recycled")
    )lua");
    scripts::reset();
    return completed && recycled && !g_errors ? 0 : 1;
}

int presenceTest() {
    const auto name = L"Local\\vimp-presence-test-" + std::to_wstring(GetCurrentProcessId());
    HANDLE mapping = CreateFileMappingW(INVALID_HANDLE_VALUE, nullptr, PAGE_READWRITE, 0, 8192, name.c_str());
    if (!mapping) return 1;
    char* data = static_cast<char*>(MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, 8192));
    if (!data || !SetEnvironmentVariableW(L"VIMP_PRESENCE", name.c_str())) return 1;
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    scripts::init(env, ".");
    startTestResource("first", R"lua(
        SetDiscordAppId("123456")
        SetRichPresence("Race", "Lap 2/3")
        SetDiscordRichPresenceAsset("race")
        SetDiscordRichPresenceAssetText("Big")
        SetDiscordRichPresenceAssetSmall("car")
        SetDiscordRichPresenceAssetSmallText("Small")
        SetDiscordRichPresenceAction(0, "First", "https://example.com/a")
        SetDiscordRichPresenceAction(1, "Second", "https://example.org")
        SetDiscordRichPresenceAction(2, "Third", "https://example.org")
        SetRichPresence("ignored\0injected")
        SetRichPresence("ignored", "invalid\0state")
    )lua");
    scripts::tick();
    const char expected[] = "123456\0Race\0race\0Big\0car\0Small\0First\0https://example.com/a\0Second\0https://example.org\0Lap 2/3";
    if (std::memcmp(data+4, expected, sizeof(expected))) ++g_errors;
    startTestResource("second", "SetRichPresence('Race', 'Lap 1/2'); SetRichPresence('Solo')");
    scripts::tick();
    if (data[4] || std::strcmp(data+5,"Solo") || data[10] || data[18]) ++g_errors;
    const std::string second = "second";
    scripts::onBlob(5, std::vector<uint8_t>(second.begin(),second.end()));
    if (std::memcmp(data+4, expected, sizeof(expected))) ++g_errors;
    scripts::reset();
    if (data[4] || data[11]) ++g_errors;
    UnmapViewOfFile(data);
    CloseHandle(mapping);
    std::printf(g_errors ? "presence test failed: %d\n" : "presence test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

int sessionTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    scripts::init(env, ".");
    startTestResource("session_no_provider", R"lua(
        assert(GetCurrentServerEndpoint() == nil)
        assert(GetGameBuildNumber() == 0)
    )lua");
    scripts::reset();

    static std::string peer;
    env.serverEndpoint = []() { return peer; };
    env.gameBuild = []() -> uint32_t { return 1794606036u; };
    scripts::init(env, ".");
    startTestResource("session_test", R"lua(
        assert(GetCurrentServerEndpoint() == nil)
        assert(GetGameBuildNumber() == 1794606036)
        -- With a pointer, without one (the game would write to address 0), and with a number in its place.
        local at = vector3(1.0, 2.0, 3.0)
        for _, given in ipairs({{at, Citizen.PointerValueFloat()}, {at}, {1.0, 2.0, 3.0}, {at, 0}, {at, 5.0}}) do
            local found, height = GetWaterHeight(table.unpack(given))
            assert(found == true and height == 1.5)
        end
        local found, height = Citizen.InvokeNative(0xD77EC09603574DC0, at)
        assert(found == true and height == 1.5)
        local ground, z = GetGroundZFor_3dCoord(1.0, 2.0, 30.0)
        assert(ground == true and z == 5.5)
        -- FiveM's call, VI's with a pointer, and VI's with something else in the pointer's place.
        local me = PlayerPedId()
        for _, given in ipairs({{me, true}, {me, Citizen.PointerValueInt(), 0, true}, {me, 0, 0, true}, {me, 5, 0, true}}) do
            local armed, weapon = GetCurrentPedWeapon(table.unpack(given))
            assert(armed == true and weapon == 0x362C337E)
        end
        local armed, weapon = Citizen.InvokeNative(0x465FE2ABC5781BB4, me, true)
        assert(armed == true and weapon == 0x362C337E)
        assert(GetCurrentPedWeapon(me) == false)  -- the bool as it was given: none is false
        for _, given in ipairs({{1}, {1, Citizen.PointerValueVector(), Citizen.PointerValueVector()}}) do
            local low, high = GetModelDimensions(table.unpack(given))
            assert(low.y == -2.0 and high.z == 1.5)
        end
        -- A native that needs pointers and got none: it must not write to 0, 1 or 7 (this would close the test).
        local one, two = GetVehicleColours(me, Citizen.PointerValueInt(), Citizen.PointerValueInt())
        assert(one == 11 and two == 22)
        assert(GetVehicleColours(me) == nil and GetVehicleColours(me, true, 7) == nil and GetVehicleColours(me, 1.5) == nil)
        RegisterCommand('checkpeer', function(_, args)
            assert(GetCurrentServerEndpoint() == args[1])
            assert(GetGameBuildNumber() == 1794606036)
        end, false)
    )lua");
    peer = "127.0.0.1:7788";
    if (!scripts::command("checkpeer 127.0.0.1:7788")) ++g_errors;
    peer.clear();
    if (!scripts::command("checkpeer")) ++g_errors;
    peer = "[::1]:7790";
    if (!scripts::command("checkpeer [::1]:7790")) ++g_errors;
    scripts::reset();
    std::printf(g_errors ? "session API test failed: %d\n" : "session API test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

int voiceApiTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.myServerId = []() { return 42; };
    scripts::init(env, ".");
    startTestResource("voice_api", R"lua(
        MumbleSetVoiceChannel(12)
        MumbleSetVoiceTarget(1)
        MumbleAddVoiceTargetPlayer(1, PlayerId())
        MumbleAddVoiceTargetPlayer(1, 1007)
        MumbleAddVoiceTargetPlayer(1, 1008)
        MumbleAddVoiceTargetChannel(1, 9)
        assert(MumbleDoesChannelExist(12) and MumbleDoesChannelExist(0) and not MumbleDoesChannelExist(-1))
        assert(not MumbleDoesChannelExist('x') and MumbleCreateChannel(5) == nil)
        -- The raw keys answer booleans, and false for a key out of range (the test's keyboard is not read for them).
        assert(GetRawMouseWheelDelta() == 0 and GetRawMouseWheelDelta() == 0)
        assert(type(IsRawKeyDown(0x45)) == 'boolean' and type(IsDisabledRawKeyUp(0x45)) == 'boolean')
        -- The test host has no pad or foreground game window.
        assert(type(GetGamepadAxes) == 'function' and GetGamepadAxes() == nil and GetGamepadButtons() == nil)
        assert(not IsRawKeyDown(0) and not IsRawKeyUp(256) and not DisableRawKeyThisFrame(999) and not IsRawKeyPressed('E'))
        RegisterCommand('removevoice', function()
            MumbleClearVoiceChannel()
            MumbleRemoveVoiceTargetPlayer(1, 1007)
        end, false)
    )lua");
    scripts::tick();
    const auto& s = voice::scripted();
    auto has = [](const auto& values, int n) {
        for (auto v : values) if (v == n) return true;
        return false;
    };
    if (!s.active || s.channel != 12 || !s.hasTarget || !has(s.targetPlayers, 42) ||
        !has(s.targetPlayers, 7) || !has(s.targetPlayers, 8) || !has(s.targetChannels, 9)) ++g_errors;
    if (!scripts::command("removevoice")) ++g_errors;
    scripts::tick();
    if (s.channel != 0 || !s.hasTarget || !has(s.targetPlayers, 42) ||
        has(s.targetPlayers, 7) || !has(s.targetPlayers, 8) || !has(s.targetChannels, 9)) ++g_errors;
    scripts::reset();
    std::printf(g_errors ? "voice API test failed: %d\n" : "voice API test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

int g_quits = 0;

int boneTest() {
    scripts::Env env;
    static int applied = 0, cleared = 0;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.scanBones = [](const std::string& name, bonepreview::Scan& scan) -> unsigned {
        if (name != "bones" || scan.tagCount != 1 || scan.tags[0] != 42) return 0;
        scan.indices[0] = 1;
        scan.count = 2;
        scan.bones[0].slot = -1;
        scan.bones[1] = {3, 0, {1, 2, 3}, {0, 0, 0, 1}};
        return 9;
    };
    env.previewBones = [](const std::string& name, unsigned token, const bonepreview::Batch& b, unsigned& passes) {
        if (name != "bones" || token != 9 || b.count != 1 || b.rows[0].bone != 1 ||
            b.rows[0].delta[1] != .05f || b.rows[0].scale[2] != 2 || b.rows[0].rotation[3] != 1) return false;
        ++applied;
        passes = 12;
        return true;
    };
    env.clearBones = [](const std::string& name) { if (name == "bones") ++cleared; };
    scripts::init(env, ".");
    startTestResource("bones", R"lua(
        local token, rig, ids = GetPlayerBoneRig({42})
        assert(token == 9 and ids[1] == 1 and not rig[0])
        assert(rig[1][2] == 3 and rig[1][5] == 3 and rig[1][9] == 1)
        assert(not PreviewPlayerBones(token, {{1, 2}}))
        assert(PreviewPlayerBones(token, {{1, 0,.05,0, 1,1,2, 0,0,0,1}}) == 12)
        ClearPlayerBonePreview()
    )lua");
    scripts::reset();
    std::printf("bone test: applied %d, cleared %d, errors %d\n", applied, cleared, g_errors);
    return g_errors || applied != 1 || cleared < 2 ? 1 : 0;
}

int quitTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.quit = []() { ++g_quits; };
    scripts::init(env, ".");
    startTestResource("quitter", "ExecuteCommand('quit')");
    if (g_quits != 1) ++g_errors;
    startTestResource("own_quit", R"lua(
        RegisterCommand('quit', function() print('own quit ran') end, false)
        ExecuteCommand('quit')
    )lua");
    if (g_quits != 1) ++g_errors;
    scripts::reset();
    std::printf(g_errors ? "quit test failed: %d (quit %d times)\n" : "quit test passed\n", g_errors, g_quits);
    return g_errors ? 1 : 0;
}

int outfitReadTest() {
    scripts::Env env;
    static bool passed = false;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
        if (std::strstr(line, "outfit assertions passed")) passed = true;
    };
    using Rows = std::vector<std::array<uint32_t, 3>>;
    env.myOutfit = []() -> Rows { return {{1, 2, 3}}; };
    env.readOutfit = [](bool components, Rows& rows) -> const char* {
        static int captures = 0;
        if (components) rows = {{0xFFFFFFFFu, 0, 9}, {5, 0, 9}};
        else if (++captures == 1) rows = {{4, 5, 6}};
        else if (captures == 2) return "busy";
        return nullptr;
    };
    scripts::init(env, ".");
    startTestResource("wardrobe", R"lua(
        local live = GetPlayerOutfitNow()
        assert(#live == 1 and live[1].hash == 4 and live[1].variant == 5 and live[1].category == 6)
        local parts = GetPlayerOutfitComponents()
        assert(#parts == 2 and parts[1].hash == 0xFFFFFFFF and parts[1].variant == nil)
        assert(parts[1].category == 9 and parts[2].category == 9)
        local missing, why = GetPlayerOutfitNow()
        assert(missing == nil and why == 'busy')
        assert(#GetPlayerOutfitNow() == 0)
        assert(GetPlayerOutfit()[1].hash == 1)
        print('outfit assertions passed')
    )lua");
    scripts::reset();
    return passed && !g_errors ? 0 : 1;
}

int outfitRefsTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    scripts::init(env, ".");
    startTestResource("outfit_refs_no_provider", R"lua(
        local value, err = GetPlayerOutfitRefs()
        assert(value == nil and err == "not available")
        local ok, why = SetPlayerOutfitRefs("v1:sample")
        assert(ok == false and why == "not available")
        assert(GetPlayerOutfitRefsState() == 0)
    )lua");
    scripts::reset();

    static int readings = 0;
    env.captureOutfitRefs = [](std::string& token) -> const char* {
        ++readings;
        if (readings == 1) { token = "v1:sample"; return nullptr; }
        if (readings == 2) return "busy";
        return nullptr;  // an invalid provider response is not a successful capture
    };
    static int state = 0;
    env.wearOutfitRefs = [](const std::string& token) -> const char* {
        if (token != "v1:sample") return "not a snapshot";
        state = 1;
        return nullptr;
    };
    env.outfitRefsState = [] { return state; };
    scripts::init(env, ".");
    startTestResource("outfit_refs", R"lua(
        local value, err = GetPlayerOutfitRefs()
        assert(value == "v1:sample" and err == nil)
        value, err = GetPlayerOutfitRefs()
        assert(value == nil and err == "busy")
        value, err = GetPlayerOutfitRefs()
        assert(value == nil and err == "capture failed")
        local ok, why = SetPlayerOutfitRefs(12)
        assert(ok == false and why == "not a snapshot")
        ok, why = SetPlayerOutfitRefs("other")
        assert(ok == false and why == "not a snapshot" and GetPlayerOutfitRefsState() == 0)
        ok, why = SetPlayerOutfitRefs("v1:sample")
        assert(ok == true and why == nil and GetPlayerOutfitRefsState() == 1)
        assert(#GetPlayerOutfit() == 0)
    )lua");
    scripts::reset();
    std::printf(g_errors ? "outfit refs API test failed: %d\n" : "outfit refs API test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

int settingTest() {
    char temp[MAX_PATH], dir[MAX_PATH];
    if (!GetTempPathA(MAX_PATH, temp) || !GetTempFileNameA(temp, "vis", 0, dir) ||
        !DeleteFileA(dir) || !CreateDirectoryA(dir, nullptr)) {
        std::printf("cannot create isolated test directory\n");
        return 1;
    }
    scripts::Env env;
    env.nuiIngame = false;
    env.serverAddress = "127.0.0.1:7788";  // storage is kept per server (kvp_namespace.h)
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    scripts::init(env, dir);
    const std::string first = R"lua(
        assert(not pcall(RegisterVimpSetting, "", "Label", "boolean", false))
        assert(not pcall(RegisterVimpSetting, "bad/name", "Label", "boolean", false))
        assert(not pcall(RegisterVimpSetting, "a", "bad\0label", "boolean", false))
        assert(not pcall(RegisterVimpSetting, "a", "\255", "boolean", false))
        assert(not pcall(RegisterVimpSetting, "a", "\194\133", "boolean", false))
        assert(not pcall(RegisterVimpSetting, "a", "\226\128\174", "boolean", false))
        assert(not pcall(RegisterVimpSetting, "a", "Label", "number", false))
        assert(not pcall(RegisterVimpSetting, "a", "Label", "boolean", 1))
        assert(not pcall(GetVimpSetting, "missing"))
        -- kept from resources: the call does nothing and the script goes on
        assert(StatIdSetInt(1, 2) == false and QueueSavegameOperation(0) == false and ViCrashNowInt(1) == nil)
        assert(Citizen.InvokeNative(0x25B9A814D864F969, 0) == false)
        assert(not pcall(SetResourceKvp, "__vimp_setting:show", "1"))
        assert(not pcall(GetResourceKvpString, "__vimp_setting:show"))
        RegisterVimpSetting("show", "Show panel", "boolean", false)
        assert(not GetVimpSetting("show"))
        assert(not pcall(RegisterVimpSetting, "show", "Duplicate", "boolean", false))
        local changes = 0
        AddEventHandler("onVimpSettingChanged", function(name, value)
            assert(name == "show" and value == GetVimpSetting(name))
            changes = changes + 1
        end)
        RegisterCommand("checksetting", function()
            assert(changes == 1 and GetVimpSetting("show"))
        end)
    )lua";
    startTestResource("setting_a", first);
    startTestResource("setting_b", R"lua(
        RegisterVimpSetting("show", "Other setting", "boolean", false)
        AddEventHandler("onVimpSettingChanged", function() error("event escaped resource") end)
    )lua");
    auto rows = scripts::settingRows();
    if (rows.size() != 2 || rows[0].value || rows[1].value || !scripts::toggleSetting(rows[0].id)) ++g_errors;
    scripts::tick();
    if (!scripts::command("checksetting")) ++g_errors;
    rows = scripts::settingRows();
    if (rows.size() != 2 || !rows[0].value || rows[1].value) ++g_errors;
    const uint64_t stale = rows[0].id;
    if (!scripts::toggleSetting(stale)) ++g_errors;
    scripts::onBlob(5, std::vector<uint8_t>{'s','e','t','t','i','n','g','_','a'});
    if (scripts::toggleSetting(stale) || scripts::settingRows().size() != 1) ++g_errors;
    startTestResource("setting_a", R"lua(
        RegisterVimpSetting("show", "Show panel", "boolean", false)
        assert(GetVimpSetting("show"))
        AddEventHandler("onVimpSettingChanged", function() error("stale event") end)
    )lua");
    scripts::tick();
    rows = scripts::settingRows();
    if (rows.size() != 2 || rows[0].value || !rows[1].value) ++g_errors;
    scripts::reset();
    if (!scripts::settingRows().empty()) ++g_errors;
    startTestResource("limit", R"lua(
        for i = 1, 16 do RegisterVimpSetting("s" .. i, "Label", "boolean", false) end
        assert(not pcall(RegisterVimpSetting, "overflow", "Label", "boolean", false))
    )lua");
    if (scripts::settingRows().size() != 16) ++g_errors;
    scripts::reset();
    for (int i = 0; i < 8; ++i) {
        startTestResource("cap" + std::to_string(i), R"lua(
            for i = 1, 16 do RegisterVimpSetting("s" .. i, "Label", "boolean", false) end
        )lua");
    }
    startTestResource("overflow", R"lua(
        assert(not pcall(RegisterVimpSetting, "s", "Label", "boolean", false))
    )lua");
    if (scripts::settingRows().size() != 128) ++g_errors;
    scripts::reset();
    startTestResource("Case", R"lua(RegisterVimpSetting("show", "Upper", "boolean", false))lua");
    startTestResource("case", R"lua(RegisterVimpSetting("show", "Lower", "boolean", true))lua");
    rows = scripts::settingRows();
    if (rows.size() != 2 || !scripts::toggleSetting(rows[0].id) || !scripts::toggleSetting(rows[1].id)) ++g_errors;
    scripts::tick();
    scripts::reset();
    startTestResource("Case", R"lua(
        RegisterVimpSetting("show", "Upper", "boolean", false)
        assert(GetVimpSetting("show"))
    )lua");
    startTestResource("case", R"lua(
        RegisterVimpSetting("show", "Lower", "boolean", true)
        assert(not GetVimpSetting("show"))
    )lua");
    scripts::reset();
    bool cleaned = true;
    for (const char* name : {"setting_a", "Case", "case"})
        cleaned = DeleteFileA(kvp_namespace::file(dir, env.serverAddress, name).string().c_str()) && cleaned;
    if (!cleaned || !RemoveDirectoryA(dir)) {
        std::printf("cannot clean isolated test directory %s\n", dir);
        ++g_errors;
    }
    std::printf(g_errors ? "setting test failed: %d\n" : "setting test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

int drawingTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
        // TakeVimpScreenshot with no game frame drawn on: answered through its callback, with no picture.
        if (std::strstr(line, "shot busy")) ++g_shotBusy;
        if (std::strstr(line, "shot answer: nil not drawn")) ++g_shotAnswers;
    };
    env.measureResourceText = [](const std::string& text, float size) { return static_cast<float>(text.size()) * size; };
    env.resourceDrawSize = [](float& width, float& height) { width = 2560; height = 1440; };  // 16:9 at ui_scale 0.75
    scripts::init(env, ".");
    scripts::beginDrawFrame();
    startTestResource("first", R"lua(
        assert(MeasureVimpText("abc", 10, "plain") == 30)
        local drawW, drawH = GetVimpDrawSize()
        assert(drawW == 2560 and drawH == 1440)
        assert(PressVimpPhoneButton() == false)  -- no game: nothing to press
        assert(not pcall(MeasureVimpText, "x", 10, "plain\0bad"))
        assert(not pcall(MeasureVimpText, string.rep("a", 257), 10, "plain"))
        assert(not pcall(DrawVimpText, "a\0b", 0, 0, 10, "plain", 0, 1, 0))
        assert(not pcall(DrawVimpRect, 0/0, 0, 1, 1, 0, 1))
        assert(not pcall(DrawVimpRect, 0, 0, -1, 1, 0, 1))
        assert(not pcall(DrawVimpRect, 0, 0, 1, 1, 0, 2))
        assert(not pcall(DrawVimpRect, 0, 0, 1, 1, 0x1000000, 1))
        assert(not pcall(DrawVimpText, "a", 0, 0, 10, "plain", -1, 1, 0))
        assert(not pcall(DrawVimpPlate, 0/0, 0, 1, 1, 0, 1))
        assert(not pcall(DrawVimpPlate, 0, 0, -1, 1, 0, 1))
        assert(not pcall(DrawVimpPlate, 0, 0, 1, 1, 0x1000000, 1))
        assert(not pcall(DrawVimpPlate, 0, 0, 1, 1, 0, 2))
        assert(not pcall(DrawVimpText, "a", 0, 0, 10, "plain", 0, 1, 3))
        DrawVimpRect(1, 2, 30, 40, 0xabcdef, 0.5)
        DrawVimpText("hello", 3, 4, 12, "plain", 0xffffff, 1, 2)
        DrawVimpPlate(-2, 4, 30, 40, 0x123456, 0.5)
        AddEventHandler("onResourceStop", function() DrawVimpPlate(0, 0, 1, 1, 0, 1) end)
    )lua");
    startTestResource("second", "DrawVimpRect(5, 6, 7, 8, 0, 1)");
    const auto& cmds = scripts::drawCommands();
    if (cmds.size() != 4 || cmds[0].resource != "first" || cmds[0].kind != resource_draw::Command::Rect ||
        cmds[0].width != 30 || cmds[1].text != "hello" || cmds[1].align != 2 ||
        cmds[2].kind != resource_draw::Command::Plate || cmds[2].resource != "first" ||
        cmds[2].x != -2 || cmds[2].y != 4 || cmds[2].width != 30 || cmds[2].height != 40 ||
        cmds[2].colour != 0x123456 || cmds[2].alpha != 0.5f || cmds[3].resource != "second") ++g_errors;
    scripts::onBlob(5, std::vector<uint8_t>{'f','i','r','s','t'});
    if (cmds.size() != 1 || cmds[0].resource != "second") ++g_errors;
    scripts::beginDrawFrame();
    if (!cmds.empty()) ++g_errors;
    startTestResource("limit", R"lua(
        for i = 1, 256 do MeasureVimpText("x", 10, "plain") end
        assert(not pcall(DrawVimpPlate, 0, 0, 1, 1, 0, 1))
    )lua");
    if (!cmds.empty()) ++g_errors;
    scripts::reset();
    startTestResource("reset_limit", "assert(not pcall(DrawVimpRect, 0, 0, 1, 1, 0, 1))");
    scripts::beginDrawFrame();
    startTestResource("again", R"lua(
        for i = 1, 128 do
            DrawVimpPlate(0, 0, 1, 1, 0, 1)
            DrawVimpRect(0, 0, 1, 1, 0, 1)
        end
        assert(not pcall(MeasureVimpText, "x", 10, "plain"))
    )lua");
    if (cmds.size() != 256) ++g_errors;
    scripts::reset();
    if (!cmds.empty()) ++g_errors;

    // Stopping a resource must release all slots immediately, even before a tick.
    startTestResource("camera", R"lua(
        for i = 1, 8 do
            assert(TakeVimpScreenshot(function() error("stale capture") end) > 0)
        end
        assert(TakeVimpScreenshot() == 0)
    )lua");
    scripts::onBlob(5, std::vector<uint8_t>{'c','a','m','e','r','a'});

    // Screenshots: no game here, so each one is answered with an error, once, to the resource that asked.
    startTestResource("camera", R"lua(
        local function answer(data, err)
            print("shot answer: " .. tostring(data) .. " " .. ((err or ""):find("not drawn") and "not drawn" or tostring(err)))
        end
        assert(TakeVimpScreenshot({ width = 640, quality = 0.8 }, answer) > 0)
        assert(TakeVimpScreenshot(answer) > 0)
        for i = 1, 6 do assert(TakeVimpScreenshot({ width = 0/0 }) > 0) end
        local returned = false
        assert(TakeVimpScreenshot(function(data, err)
            assert(returned and data == nil and err:find("too many"))
            print("shot busy")
        end) == 0)
        returned = true
    )lua");
    scripts::tick();
    scripts::tick();
    if (g_shotAnswers != 2 || g_shotBusy != 1) {
        std::printf("screenshots: %d answers, 2 expected\n", g_shotAnswers);
        ++g_errors;
    }
    scripts::reset();
    std::printf(g_errors ? "drawing test failed: %d\n" : "drawing test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

int g_blocked = 0, g_settings = 0, g_pauses = 0;

int pauseTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.blockPause = []() { ++g_blocked; };
    env.openFrontend = [](bool settings) { ++(settings ? g_settings : g_pauses); };
    scripts::init(env, ".");
    startTestResource("pause", R"lua(
        DisableControlAction(0, 200, true)
        DisableControlAction(0, 199, true)
        DisableControlAction(0, 200, false)
        DisableControlAction(0, 21, true)
        ActivateFrontendMenu(GetHashKey('FE_MENU_VERSION_LANDING_KEYMAPPING_MENU'), false, -1)
        ActivateFrontendMenu(GetHashKey('FE_MENU_VERSION_LANDING_MENU'), false, -1)
        ActivateFrontendMenu(GetHashKey('FE_MENU_VERSION_MP_PAUSE'), false, -1)
        assert(SetGameInterfaceOption('compass', 'off'))
        assert(SetGameInterfaceOption('hit_markers', false))
        assert(SetGameInterfaceOption('minimap_size', 1))
        assert(SetGameInterfaceOption('ammo', 'off') and SetGameInterfaceOption('ammo', nil))
        local ok, why = SetGameInterfaceOption('radar', 'off')
        assert(not ok and why == 'unknown option')
        ok, why = SetGameInterfaceOption('minimap_size', 'off')
        assert(not ok and why == 'invalid value')
    )lua");
    if (scripts::interfaceAsks().all.size() != 3) ++g_errors;
    if (g_blocked != 2 || g_settings != 2 || g_pauses != 1) ++g_errors;
    scripts::reset();
    if (!scripts::interfaceAsks().all.empty()) ++g_errors;  // they went with the resource
    std::printf(g_errors ? "pause test failed: %d (blocked %d, settings %d, pause %d)\n" : "pause test passed\n", g_errors,
                g_blocked, g_settings, g_pauses);
    return g_errors ? 1 : 0;
}

// Exercise the actual Lua CreateVehicle bridge and stop notification without
// the game. The worker finishes one car before stop and another after it.
int vehicleJobsTest() {
    static scriptvehiclejobs::Registry<Entity> requests;
    static int ticket = 0, delivered = 0, plateAttempts = 0;
    static std::vector<std::pair<std::string, Entity>> abandoned;
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
        if (std::strstr(line, "viewer received")) ++delivered;
    };
    env.askVehicle = [](const std::string& res, uint64_t model, float x, float y, float z, float h) {
        if (model != 0x10B562DEC1E138AAull || x != 1 || y != 2 || z != 3 || h != 4) ++g_errors;
        return requests.ask(++ticket, res) ? ticket : 0;
    };
    env.vehicleResult = [](const std::string& res, int id, Entity* out, bool consume) {
        switch (requests.poll(id, res, *out, consume)) {
        case scriptvehiclejobs::Poll::Pending: return 0;
        case scriptvehiclejobs::Poll::Ready: return 1;
        default: return -1;
        }
    };
    env.vehicleJobsResourceStopped = [](const std::string& res) {
        for (const auto& ref : requests.stop(res)) abandoned.emplace_back(res, ref);
    };
    env.vehiclePlate = [](Entity, const std::string&, std::string&, bool& pending) {
        ++plateAttempts;
        pending = true;
        return false;
    };
    scripts::init(env, ".");
    startTestResource("invalid", R"lua(
        local function attempt()
            return CreateVehicle('0x10B562DEC1E138AA', 1, 2, 3, 4)
        end
        -- A resource's top-level chunk is managed and may yield; the intervening
        -- C callback here intentionally cannot.
        local ok, err = pcall(table.sort, {2, 1}, function() return attempt() end)
        assert(not ok and err:find('outside a thread'))
        CreateThread(function()
            -- A plain Lua coroutine is yieldable but is not owned by the VI:MP scheduler.
            local nested, why = coroutine.resume(coroutine.create(attempt))
            assert(not nested and why:find('outside a thread'))
        end)
    )lua");
    scripts::tick();
    if (ticket != 0) ++g_errors;
    startTestResource("garage", R"lua(
        local function request()
            CreateVehicle('0x10B562DEC1E138AA', 1, 2, 3, 4)
            error('stopped garage continued')
        end
        CreateThread(request)
        CreateThread(request)
    )lua");
    scripts::tick();
    if (ticket != 2) ++g_errors;
    startTestResource("viewer", R"lua(
        -- The managed top-level resource itself remains allowed to wait.
        assert(CreateVehicle('0x10B562DEC1E138AA', 1, 2, 3, 4) > 0)
        print('viewer received')
    )lua");
    scripts::tick();
    if (ticket != 3) ++g_errors;
    Entity justReady{}, late{}, someoneElses{};
    justReady.a = 0x510; justReady.b = 3;
    late.a = 0x510; late.b = 4;
    someoneElses.a = 0x550; someoneElses.b = 1;
    if (!requests.complete(1, justReady, 1)) ++g_errors;
    scripts::onBlob(5, std::vector<uint8_t>{'g', 'a', 'r', 'a', 'g', 'e'});
    if (abandoned.size() != 1 || abandoned.front().first != "garage" || !(abandoned.front().second == justReady)) ++g_errors;
    if (requests.complete(2, late, 2) || !requests.complete(3, someoneElses, 2)) ++g_errors;
    for (int i = 0; i < 5; ++i) scripts::tick();
    startTestResource("dealer", R"lua(
        CreateVehicle('0x10B562DEC1E138AA', 1, 2, 3, 4, 'TEST')
        error('stopped dealer continued')
    )lua");
    scripts::tick();
    if (ticket != 4 || !requests.complete(4, late, 3)) ++g_errors;
    scripts::tick();
    if (plateAttempts != 1) ++g_errors;
    scripts::onBlob(5, std::vector<uint8_t>{'d', 'e', 'a', 'l', 'e', 'r'});
    if (abandoned.size() != 2 || abandoned.back().first != "dealer" || !(abandoned.back().second == late)) ++g_errors;
    scripts::reset();
    if (abandoned.size() != 2 || delivered != 1) ++g_errors;
    std::printf(g_errors ? "vehicle jobs test failed: %d\n" : "vehicle jobs test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

int g_pedAsks = 0, g_pedAnims = 0, g_pedDeletes = 0, g_pedTicks = 0;
bool g_pedFar = false;
std::string g_pedStops, g_effectStops;
std::vector<scripts::Env::EffectAsk> g_effects;

// CreatePed and what a shop's clerk needs, the game answered by stubs: ticket n is made as ped 0x5000 + n on the third
// look, and ticket 3 is refused.
int pedTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.askPed = [](const std::string& res, uint64_t model, float x, float y, float z, float heading) {
        if (res != "shop" || x != 1.0f || y != 2.0f || z != 3.0f || heading != 1.5f) ++g_errors;
        // The story character's name and key are the same model (gear.h, kJason).
        if (model != 0xFBF1DAE41545B75Dull) ++g_errors;
        g_pedTicks = 0;
        return ++g_pedAsks;
    };
    env.vehicleResult = [](const std::string& res, int ticket, Entity* out, bool) {
        if (res != "shop") ++g_errors;
        if (++g_pedTicks < 3) return 0;
        if (ticket == 3) return -1;
        out->a = 0x5000 + static_cast<uint64_t>(ticket);
        out->b = 7;
        return 1;
    };
    env.pedsResourceStopped = [](const std::string& res) { g_pedStops += res + ";"; };
    env.deletePed = [](Entity e) {
        if (e.b != 7) return false;
        ++g_pedDeletes;
        g_goneEntity = e.a;
        return true;
    };
    env.pedTakesOrders = [](Entity e) { return e.b != 7 || !g_pedFar; };
    env.takesHealth = env.pedTakesOrders;
    static std::vector<std::array<int, 2>> looks;
    env.looked = [](Entity e, int visible, int alpha) {
        if (!e.valid()) ++g_errors;
        looks.push_back({visible, alpha});
    };
    static int alarmsOn = 0, alarmsOff = 0;
    env.alarmSet = [](Entity e, bool has) { !e.valid() ? ++g_errors : has ? ++alarmsOn : ++alarmsOff; };
    env.playPedAnim = [](Entity e, const scriptpeds::Anim& a) -> const char* {
        if (e.b != 7) return "not a ped CreatePed made";
        if (!a.dict || !a.clip || a.ms != (g_pedAnims ? 1500 : -1)) ++g_errors;
        ++g_pedAnims;
        return nullptr;
    };
    env.startEffect = [](const std::string&, const scripts::Env::EffectAsk& a, const char** why) -> int {
        g_effects.push_back(a);
        *why = a.attached && a.on.b != 7 ? "the entity is gone" : nullptr;
        return *why ? 0 : a.looped ? 4321 : 1;
    };
    env.effectsResourceStopped = [](const std::string& res) { g_effectStops += res + ";"; };
    scripts::init(env, ".");
    startTestResource("no_thread", R"lua(
        local function isVehicle(key) return Citizen.InvokeNative(0xD21824F5CAB09D98, key) end
        local ped = PlayerPedId()
        local model = Citizen.InvokeNative(0x6DEF2C9A2589560C, ped)
        assert(math.type(model) == 'integer' and model == 0xffffffff12345678)
        assert(GetEntityModel(ped) == model)
        IsModelAVehicle(model)       -- return-to-argument round-trip, not just a literal
        SetEntityVisible(ped, false, false)
        SetEntityAlpha(ped, 120, false)
        ResetEntityAlpha(ped)
        SetEntityVisible(ped, true, 0)
        SetVehicleAlarm(ped, true)
        SetVehicleAlarm(ped, false)
        isVehicle(0xffffffff7fffffff) -- just below signed int32
        isVehicle(-2147483648)       -- legacy signed JOAAT
        isVehicle(-1)                -- legacy signed JOAAT
        isVehicle(0xffffffff)        -- legacy unsigned JOAAT
        isVehicle(0x100000000)       -- just above unsigned int32
        isVehicle(0x8000000000000000)
        isVehicle('0xffffffff80000000') -- explicit 64-bit key in the ambiguous range
        isVehicle('0xffffffffffffffff') -- explicit 64-bit key, not signed JOAAT -1
        local relative = GetEntitySpeedVector(ped, true)
        local world = Citizen.InvokeNative(0x95BE623A0D24F67E, ped, false)
        local rotation = GetEntityRotationVelocity(ped)
        local rawRotation = Citizen.InvokeNative(0x9749C5EA51F1FB46, ped)
        assert(relative == vector3(1, -2, 1) and world == vector3(1, -2, 0), 'speed vector arguments')
        assert(rotation == vector3(1, -2, 3) and rawRotation == rotation, 'rotation velocity arguments')
        -- A coroutine of the script's own is no thread: an error, and no ped asked for that nobody would get.
        local ok, err = pcall(coroutine.wrap(function() CreatePed(4, 'player_story000_01', 1, 2, 3, 1.5) end))
        assert(not ok and err:find('outside a thread'))
    )lua");
    if (g_pedAsks) ++g_errors;
    if (alarmsOn != 1 || alarmsOff != 1) {
        printf("SetVehicleAlarm: both tell the client, once each (%d, %d)\n", alarmsOn, alarmsOff);
        ++g_errors;
    }
    if (looks != std::vector<std::array<int, 2>>{{0, -1}, {-1, 120}, {-1, 255}, {1, -1}}) {
        std::printf("FAIL: hiding or fading an entity was not told\n");
        ++g_errors;
    }
    if (g_modelArgs != std::vector<uint64_t>{0xFFFFFFFF12345678ull, 0xFFFFFFFF7FFFFFFFull, 0x80000000ull,
            0xFFFFFFFFull, 0xFFFFFFFFull, 0x100000000ull, 0x8000000000000000ull, 0xFFFFFFFF80000000ull,
            0xFFFFFFFFFFFFFFFFull}) {
        std::printf("FAIL: named or raw model native lost hash bits\n");
        ++g_errors;
    }
    startTestResource("shop", R"lua(
        CreateThread(function()
            clerk = CreatePed(4, 'player_story000_01', 1, 2, 3, 1.5, false, true)
            assert(clerk > 0 and DoesEntityExist(clerk))
            local other = CreatePed(4, '0xFBF1DAE41545B75D', vector3(1.0, 2.0, 3.0), 1.5)
            assert(other > 0 and other ~= clerk)
            assert(CreatePed(4, 0xFBF1DAE41545B75D, 1.0, 2.0, 3.0, 1.5) == 0)  -- the game refused it

            local aiming, at = GetEntityPlayerIsFreeAimingAt(PlayerId())
            assert(aiming == true and at == clerk)
            aiming, at = GetEntityPlayerIsFreeAimingAt(PlayerId(), Citizen.PointerValueEntity())
            assert(aiming == true and at == clerk)

            SetBlockingOfNonTemporaryEvents(clerk, true)
            TaskHandsUp(clerk, 5000, PlayerPedId(), -1, true)
            TaskCower(clerk, 5000)
            assert(TaskPlayAnim(clerk, 'dict', 'clip', 8.0, -8.0, -1, 1, 0, false, false, false) == true)
            assert(TaskPlayAnim(clerk, 'dict', 'clip', 8.0, -8.0, 1500.0, 1) == true)
            local ok, why = TaskPlayAnim(PlayerPedId(), 'dict', 'clip', 8.0, -8.0, -1, 1)
            assert(ok == false and why == 'not a ped CreatePed made')
            assert(TaskPlayAnim(clerk, nil, 'clip') == false)
            local none, no = StartParticleFxLoopedAtCoord('smoke', 1.0, 2.0, 3.0, 0.0, 0.0, 180.0, 2.0, false, true, false, false)
            assert(none == 0 and no:find('UseParticleFxAsset'))
            UseParticleFxAsset('core')
            assert(StartParticleFxLoopedAtCoord('smoke', 1.0, 2.0, 3.0, 0.0, 0.0, 180.0, 2.0, false, true, false, false) == 4321)
            assert(StartParticleFxNonLoopedAtCoord('smoke', vector3(1.0, 2.0, 3.0), vector3(0.0, 0.0, 0.0), 1.0) == false)
            UseParticleFxAsset('core')
            assert(StartNetworkedParticleFxNonLoopedOnEntityBone('smoke', clerk, vector3(1.0, 2.0, 3.0), 0.0, 90.0, 0.0, 12, 1.5, true) == true)
            UseParticleFxAssetNextCall('core')
            ok, why = StartNetworkedParticleFxLoopedOnEntity('smoke', PlayerPedId(), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, false, false, false)
            assert(ok == 0 and why == 'the entity is gone')
            ClearPedTasks(clerk)
            DeletePed(other)
            DeletePed(other)  -- gone already: nothing
            assert(not DoesEntityExist(other))
            DeleteEntity(GetVehiclePedIsUsing(0))  -- no entity: nothing
            print('shop done')
        end)
        RegisterCommand('far', function() TaskHandsUp(clerk, 5000, 0, -1, false) end, false)
        RegisterCommand('health', function() SetEntityHealth(clerk, 50, 0, false, false) end, false)
    )lua");
    for (int i = 0; i < 30; ++i) scripts::tick();
    auto expect = [](bool ok, const char* what) {
        if (ok) return;
        std::printf("FAIL: %s\n", what);
        ++g_errors;
    };
    expect(g_pedAsks == 3, "three peds asked for");
    expect(g_tasks == 1 && g_taskPed[0] == 0x5001 && g_taskPed[1] == 7, "hands up went to the clerk");
    expect(g_pedAnims == 2, "two animations played");
    expect(g_effects.size() == 3, "an effect needs its asset named, each time");
    if (g_effects.size() == 3) {
        const auto &world = g_effects[0], &bone = g_effects[1], &own = g_effects[2];
        expect(world.asset && world.name && world.asset != world.name && own.name == world.name && world.looped && !world.shared && !world.attached, "a looped effect of this game only");
        expect(world.at[2] == 3 && std::fabs(world.turn[2] - 3.14159265f) < 1e-5f && world.scale == 2 && world.axes == 2, "where, its turn in radians, its scale and axes");
        expect(bone.shared && !bone.looped && bone.attached && bone.on.b == 7 && bone.bone == 12, "one that plays once on a bone, for everyone");
        expect(bone.at[0] == 1 && std::fabs(bone.turn[1] - 1.5707963f) < 1e-5f && bone.scale == 1.5f && bone.axes == 1, "its offset and turn");
        expect(own.shared && own.looped && own.attached && own.bone == -1, "a looped one on an entity, for everyone");
    }
    expect(g_pedDeletes == 1 && g_deletes == 0, "a ped is deleted once, as a ped");
    g_pedFar = true;
    scripts::command("far");
    expect(g_tasks == 1, "no task for a ped that cannot take one");
    scripts::command("health");
    expect(g_healthSets == 0, "no health set for a ped that would hang the game");
    g_pedFar = false;
    scripts::command("health");
    expect(g_healthSets == 1, "and set once it can be");
    scripts::command("far");
    expect(g_tasks == 2, "and again once it can");
    scripts::onBlob(5, std::vector<uint8_t>{'s', 'h', 'o', 'p'});
    expect(g_pedStops == "shop;", "its peds go when the resource stops");
    expect(g_effectStops == g_pedStops, "and its effects");
    scripts::reset();
    expect(g_pedStops == "shop;no_thread;", "and when the player leaves");
    std::printf(g_errors ? "ped test failed: %d\n" : "ped test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

// CreateWorldMarker / DeleteWorldMarker: the arguments are checked before the game is asked, a handle is only
// this resource's, and what a resource made is taken back when it stops.
std::vector<int> g_madeMarkers, g_removedMarkers;

int markerTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.createMarker = [](const scripts::Env::WorldMarkerSpec& m) -> int {
        if (m.type == 0x0BADBADu) return -1;  // the game refuses
        g_madeMarkers.push_back(100 + static_cast<int>(g_madeMarkers.size()));
        return g_madeMarkers.back();
    };
    env.removeMarker = [](int id) -> bool { g_removedMarkers.push_back(id); return true; };
    scripts::init(env, ".");
    startTestResource("markers", R"lua(
        local a = CreateWorldMarker(0x0C5B4035, 1.0, 2.0, 3.0, 0, 0, 90, 1, 1, 2, 'COLOR_RED', 200)
        local b = CreateWorldMarker('some_type', 1, 2, 3)
        assert(a == 1 and b == 2, 'handles ' .. tostring(a) .. ' ' .. tostring(b))
        local r, why = CreateWorldMarker(0x0C5B4035, 0/0, 0, 0); assert(r == false and why == 'bad argument')
        r, why = CreateWorldMarker(0x0C5B4035, 1e9, 0, 0); assert(r == false and why == 'bad argument')
        r, why = CreateWorldMarker(0x0C5B4035, 'x', 0, 0); assert(r == false and why == 'bad argument')
        r, why = CreateWorldMarker(0x0C5B4035, 0, 0, 0, 0, 0, 0, 0, 0, 0); assert(r == false and why == 'bad argument')
        r, why = CreateWorldMarker(0x0C5B4035, 0, 0, 0, 0, 0, 0, 1, 1, 1, 'COLOR_RED', 300); assert(r == false and why == 'bad argument')
        r, why = CreateWorldMarker(0, 0, 0, 0); assert(r == false and why == 'bad argument')
        r, why = CreateWorldMarker({}, 0, 0, 0); assert(r == false and why == 'bad argument')
        r, why = CreateWorldMarker(nil); assert(r == false and why == 'bad argument')
        r, why = CreateWorldMarker(0x0BADBAD, 0, 0, 0); assert(r == false and why == 'refused')
        assert(DeleteWorldMarker(99) == false and DeleteWorldMarker('x') == false and DeleteWorldMarker(nil) == false)
        assert(DeleteWorldMarker(a) == true and DeleteWorldMarker(a) == false)
        for i = 1, 40 do CreateWorldMarker(0x0C5B4035, i, 0, 0) end
        r, why = CreateWorldMarker(0x0C5B4035, 0, 0, 0); assert(r == false and why == 'too many', tostring(why))
    )lua");
    // 1 + 1 made before the first delete; then 31 more fill the 32 of this resource: 33 made in all, 1 removed.
    if (g_madeMarkers.size() != 33 || g_removedMarkers.size() != 1) {
        std::printf("marker test: made %zu removed %zu\n", g_madeMarkers.size(), g_removedMarkers.size());
        ++g_errors;
    }
    scripts::reset();  // the resource stops: its 32 live markers go
    if (g_removedMarkers.size() != 33) {
        std::printf("marker test: after stop removed %zu\n", g_removedMarkers.size());
        ++g_errors;
    }
    std::printf(g_errors ? "marker test failed: %d\n" : "marker test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

std::vector<std::string> g_shownLines, g_fileLines;

int countLines(const std::vector<std::string>& lines, const char* text) {
    int n = 0;
    for (const auto& l : lines) n += l.find(text) != std::string::npos;
    return n;
}

void expectLines(const std::vector<std::string>& lines, const char* text, int n) {
    const int got = countLines(lines, text);
    if (got == n) return;
    std::printf("expected %d of \"%s\", got %d\n", n, text, got);
    ++g_errors;
}

// Requests and replies use the same event format in both directions. Feed the client's outgoing
// blobs back as server events so both halves run through the real serializer and script scheduler.
int callbackTest() {
    using Blob = std::vector<uint8_t>;
    static std::vector<Blob> sent;
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        g_shownLines.push_back(line);
    };
    env.sendBlob = [](uint8_t kind, const Blob& body) {
        if (kind == 2) sent.push_back(body);
    };
    auto deliver = [](const char* name, size_t count) {
        std::vector<Blob> batch;
        batch.swap(sent);
        if (batch.size() != count) {
            std::printf("expected %zu %s events, got %zu\n", count, name, batch.size());
            ++g_errors;
        }
        Blob prefix;
        putTestString(prefix, name);
        for (const auto& body : batch) {
            if (body.size() <= prefix.size() || std::memcmp(body.data(), prefix.data(), prefix.size())) ++g_errors;
            scripts::onBlob(2, body);
        }
        scripts::tick();
        return batch;
    };
    scripts::init(env, ".");
    startTestResource("other", "RegisterClientCallback('echo', function() error('wrong resource') end)");
    startTestResource("cb", R"lua(
        RegisterClientCallback('echo', function(...) Wait(0) return ... end)
        local options = { name = 'echo', timeout = 1500, cooldown = 300 }
        TriggerServerCallback(options, function(...)
            local r = table.pack(...)
            assert(r.n == 4 and r[1] == false and r[2] == nil and r[3] == 'ok' and r[4] == nil)
            print('async result')
        end, false, nil, 'ok', nil)
        TriggerServerCallback(options, function(value, why)
            assert(value == nil and why == 'cooldown')
            print('async cooldown')
        end)
        local value, why = TriggerServerCallbackAwait(options)
        assert(value == nil and why == 'cooldown')
        print('await cooldown')
        TriggerServerCallback('missing', function(value, why)
            assert(value == nil and why == 'not_found')
            print('missing method')
        end)
        local r = table.pack(TriggerServerCallbackAwait('echo', 42, nil, true, nil))
        assert(r.n == 4 and r[1] == 42 and r[2] == nil and r[3] == true and r[4] == nil)
        print('await result')
    )lua");
    expectLines(g_shownLines, "cooldown", 0);
    scripts::tick();
    expectLines(g_shownLines, "async cooldown", 1);
    expectLines(g_shownLines, "await cooldown", 1);
    deliver("__vimp_cb:req:cb", 3);  // 'missing' replies first, the echo handlers yield.
    const auto replies = deliver("__vimp_cb:res:cb", 3);
    for (const auto& body : replies) scripts::onBlob(2, body);
    scripts::tick();
    expectLines(g_shownLines, "async result", 1);
    expectLines(g_shownLines, "missing method", 1);
    expectLines(g_shownLines, "await result", 1);

    scripts::onBlob(5, Blob{'c', 'b'});
    startTestResource("cb", R"lua(
        RegisterClientCallback('echo', function(v) return v end)
        assert(TriggerServerCallbackAwait('echo', 'fresh') == 'fresh')
        print('after restart')
        local value, why = TriggerServerCallbackAwait({ name = 'echo', timeout = 1 })
        assert(value == nil and why == 'timeout')
        print('custom timeout')
    )lua");
    scripts::tick();
    for (const auto& body : replies) scripts::onBlob(2, body);
    scripts::tick();
    expectLines(g_shownLines, "after restart", 0);
    deliver("__vimp_cb:req:cb", 1);
    deliver("__vimp_cb:res:cb", 1);
    expectLines(g_shownLines, "after restart", 1);
    Sleep(32);  // Past the short deadline even with a coarse tick clock.
    scripts::tick();
    expectLines(g_shownLines, "custom timeout", 1);
    deliver("__vimp_cb:req:cb", 1);
    deliver("__vimp_cb:res:cb", 1);
    expectLines(g_shownLines, "script error", 0);
    scripts::reset();
    return g_errors ? 1 : 0;
}

std::vector<scripts::Env::Shared> g_around;

Entity fakeEntity(uint64_t n) {
    Entity e;
    e.a = n;
    e.b = 1;
    return e;
}

void nextColshapeCheck() {
    g_shownLines.clear();
    Sleep(70);
    scripts::tick();
}

int colshapeTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        g_shownLines.push_back(line);
    };
    env.shared = []() { return g_around; };
    env.modelNameHash = [](Entity e) { return e.a == 0x22 ? 0x7777u : 0x5555u; };
    scripts::init(env, ".");
    g_around = {{fakeEntity(0x11), 1, {1, 2, 3}}, {fakeEntity(0x22), 2, {100, 0, 0}}, {fakeEntity(0x33), 3, {1, 2, 4}}};
    startTestResource("zones", R"lua(
        shop = CreateColshapeSphere(vector3(1.0, 2.0, 3.0), 5.0)
        cars = CreateColshapeCircle(1.0, 2.0, 5.0, 'extra')
        for t = 1, 13 do SetColshapeEntityType(cars, t, false) end
        yard = CreateColshapePolygon(0.0, 10.0, { 0, 0, 10, 0, 10, 10 })
        assert(shop == 1 and cars == 2 and yard == 3)
        assert(IsColshapeSphere(shop) and not IsColshapeCircle(shop) and DoesColshapeExist(yard))
        local ok, x, y, z, r = GetColshapeSphereData(shop)
        assert(ok == true and x == 1.0 and y == 2.0 and z == 3.0 and r == 5.0)
        assert(GetColshapeSphereData(cars) == false and select('#', GetColshapePolygonData(yard)) == 3)
        assert(IsPointInsideColshape(yard, 8.0, 2.0, 5.0) and not IsPointInsideColshape(yard, vector3(2.0, 8.0, 5.0)))
        assert(not IsColshapeEntityTypeSet(cars, 11) and IsColshapeEntityTypeSet(cars, 0))
        for _, v in ipairs({ 70000, -1, 1.5, 1e300, -1 / 0, 0 / 0, 'abc', {}, math.mininteger, true }) do
            DeleteColshape(v)
            SetColshapeEntityType(v, v, v)
            assert(not DoesColshapeExist(v) and not IsColshapeCircle(v) and not GetColshapeCircleData(v))
            assert(not IsPointInsideColshape(v, 1.0, 2.0, 3.0) and not IsPointInsideColshape(yard, v, 9.0, 5.0) and not IsColshapeEntityTypeSet(v, v))
            assert(#GetEntitiesInRadius(v, v, v, v, v, v, v) == 0 and CreateColshapePolygon(v, v, v) == -1)
        end
        assert(CreateColshapeCuboid() == -1 and CreateColshapeSphere(1.0, 2.0, 3.0, 0.0 / 0.0) == -1 and CreateColshapeCircle(1.0, 2.0, -1.0) == -1)
        AddEventHandler('onColshapeEnter', function(entity, shape) print(('enter %d %d'):format(entity, shape)) end)
        AddEventHandler('onColshapeExit', function(entity, shape) print(('exit %d %d'):format(entity, shape)) end)
        RegisterCommand('near', function()
            local people, cars = GetEntitiesInRadius(1.0, 2.0, 3.0, 5.0, 1, true), GetEntitiesInRadius(1.0, 2.0, 3.0, 500.0, 2, true)
            print(('near %s | %s | %d %d'):format(table.concat(people, ','), table.concat(cars, ','),
                #GetEntitiesInRadius(1.0, 2.0, 3.0, 500.0, 2, true, { 0x7777 }), #GetEntitiesInRadius(1.0, 2.0, 3.0, 500.0, 2, true, { 0x1234 })))
        end, false)
        RegisterCommand('close', function() DeleteColshape(shop) end, false)
    )lua");
    startTestResource("other", "assert(CreateColshapeSphere(1.0, 2.0, 3.0, 2.0) == 4 and DoesColshapeExist(1))");
    nextColshapeCheck();
    expectLines(g_shownLines, "enter 1 1", 1);
    expectLines(g_shownLines, "enter 1 4", 1);
    expectLines(g_shownLines, "enter 3 1", 1);
    expectLines(g_shownLines, "enter", 4);
    nextColshapeCheck();
    expectLines(g_shownLines, "[zones]", 0);
    scripts::command("near");
    expectLines(g_shownLines, "near 1,3 | 2 | 1 0", 1);
    g_around[0].pos[0] = 50;
    g_around[1].pos[0] = 1;
    g_around.pop_back();
    nextColshapeCheck();
    expectLines(g_shownLines, "exit 1 1", 1);
    expectLines(g_shownLines, "exit 1 4", 1);
    expectLines(g_shownLines, "enter 2 1", 1);
    expectLines(g_shownLines, "enter 2 2", 1);
    expectLines(g_shownLines, "enter 2 3", 1);
    expectLines(g_shownLines, "exit 3 1", 1);
    scripts::onBlob(5, std::vector<uint8_t>{'o', 't', 'h', 'e', 'r'});
    scripts::command("close");
    g_around.clear();
    nextColshapeCheck();
    expectLines(g_shownLines, "exit 2 2", 1);
    expectLines(g_shownLines, "exit", 2);
    scripts::reset();
    g_shownLines.clear();
    startTestResource("again", "assert(not DoesColshapeExist(1) and not DoesColshapeExist(3))");
    expectLines(g_shownLines, "script error", 0);
    scripts::reset();
    std::printf(g_errors ? "colshape test failed: %d\n" : "colshape test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

int errorTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        g_shownLines.push_back(line);
    };
    env.logFile = [](const char* line) { g_fileLines.push_back(line); };
    scripts::init(env, ".");
    startTestResource("quiet", "error('before anyone listens')");
    expectLines(g_shownLines, "script error: [quiet] quiet/client.lua:1: before anyone listens", 1);
    startTestResource("listener", R"lua(
        AddEventHandler('onClientScriptError', function(e)
            print(('heard %s|%s|%s|%s|%s|%d|%s'):format(e.resource, e.runtime, e.message, e.file, e.line, e.count, GetInvokingResource()))
            assert(e.stack:find(e.message, 1, true))
            if e.message:find('hide') then CancelEvent() end
            if e.message:find('trap') then error('inside the handler') end
        end)
        AddEventHandler('plain', function() end)
        TriggerEvent('plain')
        assert(not WasEventCanceled())
        AddEventHandler('stopme', function() TriggerEvent('plain') CancelEvent() end)
        TriggerEvent('stopme')
        assert(WasEventCanceled())
    )lua");
    startTestResource("broken", R"lua(
        AddEventHandler('broken:show', function() error('show me') end)
        AddEventHandler('broken:hide', function() error('hide me') end)
        AddEventHandler('broken:trap', function() error('a trap') end)
        AddEventHandler('broken:table', function() local t = nil; print(t.x) end)
        AddEventHandler('broken:bare', function() error('no place', 0) end)
        CreateThread(function() while true do Wait(0) error('in a thread') end end)
    )lua");
    startTestResource("syntax", "local = 4");
    startTestResource("trigger", R"lua(
        for i = 1, 50 do TriggerEvent('broken:show') TriggerEvent('broken:hide') end
        TriggerEvent('broken:trap')
        TriggerEvent('broken:table')
        TriggerEvent('broken:bare')
    )lua");
    for (int i = 0; i < 5; ++i) scripts::tick();
    expectLines(g_shownLines, "heard broken|lua|show me|broken/client.lua|2|1|broken", 1);
    expectLines(g_shownLines, "script error: [broken] broken/client.lua:2: show me", 50);
    expectLines(g_shownLines, "heard broken|lua|hide me|broken/client.lua|3|1|broken", 1);
    expectLines(g_shownLines, "script error: [broken] broken/client.lua:3: hide me", 0);
    expectLines(g_fileLines, "script error: [broken] broken/client.lua:3: hide me", 50);
    expectLines(g_shownLines, "heard broken|lua|a trap|broken/client.lua|4|1|broken", 1);
    expectLines(g_shownLines, "inside the handler", 1);
    expectLines(g_shownLines, "heard listener", 0);
    expectLines(g_shownLines, "a nil value (local 't')|broken/client.lua|5|1|broken", 1);
    expectLines(g_shownLines, "heard broken|lua|no place|broken/client.lua|6|1|broken", 1);
    expectLines(g_shownLines, "heard broken|lua|in a thread|broken/client.lua|7|1|broken", 1);
    expectLines(g_shownLines, "heard syntax|lua|<name> expected near '='|syntax/client.lua|1|1|syntax", 1);
    scripts::reset();
    std::printf(g_errors ? "error test failed: %d\n" : "error test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

// The F8 console's `profiler` on real resources: what it records, and the file it saves (in a folder of the test's).
int profilerTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        g_shownLines.push_back(line);
    };
    scripts::init(env, ".");
    const auto dir = std::filesystem::temp_directory_path() / ("vimp-prof-" + std::to_string(GetCurrentProcessId()));
    SetEnvironmentVariableW(L"LOCALAPPDATA", dir.c_str());
    auto say = [](std::vector<std::string> words) {
        for (const auto& l : scripts::profiler(words)) {
            std::printf("%s\n", l.c_str());
            g_shownLines.push_back(l);
        }
    };
    say({"profiler", "record", "5"});
    expectLines(g_shownLines, "no resources running", 1);
    startTestResource("bank", "exports('pay', function(n)\n return n + 1 end)");
    say({"profiler", "save", "early"});
    expectLines(g_shownLines, "nothing recorded yet", 1);
    say({"profiler", "record", "3"});
    say({"profiler", "record", "3"});
    expectLines(g_shownLines, "A recording is already taking place", 1);
    scripts::tick();
    startTestResource("shop", R"lua(CreateThread(function()
            while true do ProfilerEnterScope('stock') Wait(0) ProfilerExitScope() end
        end)
        AddEventHandler('buy', function()
            ProfilerEnterScope('price') exports.bank:pay(1) ProfilerExitScope()
            print('recording: ' .. tostring(ProfilerIsRecording()))
        end)
        SetTimeout(0, function() TriggerEvent('buy') end)
    )lua");
    say({"profiler", "save", "half"});
    expectLines(g_shownLines, "it is still recording", 1);
    for (int i = 0; i < 4; ++i) {
        scripts::tick();
        Sleep(2);
    }
    expectLines(g_shownLines, "recording: true", 1);
    for (const auto& l : scripts::profilerSaid()) g_shownLines.push_back(l);
    expectLines(g_shownLines, "Stopped the recording after 3 frames", 1);
    say({"profiler", "status"});
    expectLines(g_shownLines, "Recording: No", 1);
    say({"profiler", "save", "shop"});
    expectLines(g_shownLines, "Saved: ", 1);
    std::ifstream f(dir / "ViMP" / "profiles" / "shop.json", std::ios::binary);
    const std::string j((std::istreambuf_iterator<char>(f)), {});
    f.close();
    for (const char* name : {"load [client.lua] (shop)", "tick (shop)", "tick (bank)", "shop/client.lua:1", "stock", "shop/client.lua:8",
                             "event [buy] (shop)", "shop/client.lua:4", "price", "export [pay] from shop (bank)", "bank/client.lua:1", "frame 3"})
        if (j.find(std::string("{\"name\":\"") + name + "\"") == std::string::npos) {
            std::printf("FAIL: no %s in the recording\n", name);
            ++g_errors;
        }
    if (j.find("vimp/") != std::string::npos) std::printf("FAIL: our own wrappers are named\n"), ++g_errors;
    if (g_errors) std::printf("%s\n", j.c_str());
    scripts::reset();
    std::filesystem::remove_all(dir);
    std::printf(g_errors ? "profiler test failed: %d\n" : "profiler test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

std::vector<scripts::Env::Networked> g_net;
std::vector<Entity> g_pools[5];
std::vector<int> g_asked;
int g_netReads = 0, g_poolReads = 0;

// Simulate a kit and a delayed write. Exercise the same validation as the
// game adapter through the real Lua bindings, including hashes above INT32_MAX.
struct TestShop {
    bool busy = false;
    int restores = 0;
    tuning::Hashes removed, added;
    const char* waiting(bool& value) const { value = busy; return nullptr; }
    const char* apply(const tuning::Snapshot&, const tuning::Hashes& remove,
                      const tuning::Hashes& add) {
        ++restores;
        removed = remove;
        added = add;
        return nullptr;
    }
    bool owner = true, changed = false;
    bool block = false, haveMetadata = true;
    size_t otherSlots = 0;
    bool links(tuning::Hashes& out) const {
        if (!haveMetadata) return false;
        out = {block ? UINT32_MAX : 99u};
        return true;
    }
    uint32_t fitted = 0x80000000u, pending = 0;
    int calls = 0;
    bool writable() const { return owner; }
    const char* identity(tuning::Snapshot& out) {
        out.model = 0xFEDCBA9876543210ull;
        out.kit = 0xFFFFFFFFu;
        out.preset = 1;
        return nullptr;
    }
    const char* installed(tuning::Hashes& out) {
        out = {fitted, 123};
        return nullptr;
    }
    const char* unchanged(const tuning::Snapshot&) { return changed ? "changed" : nullptr; }
    const char* list(uint32_t slot, tuning::Hashes& out) {
        if (!slot) {
            out = {0xFFFFFFFFu, 42};
            for (size_t i = 0; i < otherSlots; ++i) out.push_back(static_cast<uint32_t>(i + 100));
        }
        else if (slot != 42) out = {0x80000000u, 0xFFFFFFFFu};
        return nullptr;
    }
    const char* read(uint32_t slot, uint32_t& item) {
        item = slot == 42 ? 0 : fitted;
        return nullptr;
    }
    const char* replace(uint32_t old, uint32_t item) {
        ++calls;
        if (old != fitted) return "wrong item removed";
        pending = item;
        return nullptr;
    }
};

// The scripts' own texts for the game's labels: replaced, shared, taken back, and refused when they are not text.
bool textEntriesWork() {
    using namespace map_text;
    if (given(0x1234) || !put(0x1234, "one") || std::string(given(0x1234)) != "one") return false;
    const char* one = given(0x1234);
    if (!put(0x1234, "two") || std::string(one) != "one" || std::string(given(0x1234)) != "two") return false;
    if (!put(0x2234, "one") || given(0x2234) != one || std::string(given(0x1234)) != "two") return false;  // same place, next free one
    drop(0x1234);
    drop(0x9999);
    if (given(0x1234) || given(0x2234) != one || !put(0x1234, "") || *given(0x1234)) return false;
    if (put(0, "x") || put(0x564D0001, "x") || put(0x3234, "\xFF") || put(0x3234, std::string(5000, 'x')) || given(0x3234)) return false;
    drop(0x1234);
    drop(0x2234);
    uint32_t n = 3;
    while (n < 5000 && put(n * 7919, "many")) ++n;
    return n == 2048 + 1;  // 2048 labels at most, two of them taken above
}

int tuningTest() {
    // The streets' table is looked up by halves: every end of it is found, and a code between two is not.
    if (native_prompts::streetLabel(0x00352E82) != 0x3ABE1031 || native_prompts::streetLabel(0x3F0915AD) == 0 ||
        native_prompts::streetLabel(0xFFE5560C) != 0x02DD0428 || native_prompts::streetLabel(0x00352E83) != 0 || native_prompts::streetLabel(0) != 0)
        return fprintf(stderr, "street labels\n"), 1;
    if (!textEntriesWork()) return fprintf(stderr, "text entries\n"), 1;
    static TestShop shop;
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        g_shownLines.push_back(line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.askVehicle = [](const std::string&, uint64_t, float, float, float, float) { return 1; };
    env.vehicleResult = [](const std::string&, int, Entity* out, bool) { out->a = 1; out->b = 1; return 1; };
    env.getDrivetrain = [](Entity v, drivetrain::Readings& out) -> const char* {
        if (!v.valid()) return "invalid vehicle";
        out.gear = -1, out.next = 1, out.hasReverse = true, out.ratios = {3.5f, 2.f}, out.temperature = 90.f, out.maxRpm = 6500.f;
        out.rpm = 3250.f, out.clutch = 1.f, out.watched = true, out.wheelRpm = 1500.f;
        return nullptr;
    };
    env.setClutch = [](Entity v, float value) -> const char* {
        return !v.valid() ? "invalid vehicle" : value == 0.25f ? nullptr : "the clutch goes from 0 to 1";
    };
    env.getTuning = [](Entity, tuning::Snapshot& out) { return tuning::snapshot(shop, out); };
    env.restoreTuning = [](Entity, const tuning::Equipment& saved) {
        if (saved.installed != tuning::Hashes{0x80000000u, 123}) return "modified snapshot";
        return tuning::restore(shop, saved);
    };
    env.getTuningSlot = [](Entity, uint32_t slot, uint32_t& item) {
        const char* error = tuning::current(shop, slot, item);
        if (shop.calls) shop.fitted = shop.pending;
        return error;
    };
    env.getTuningKit = [](Entity, uint32_t& kit, uint32_t& preset) -> const char* {
        kit = 0x80000001u, preset = 7;
        return nullptr;
    };
    env.tuningPartSlot = [](uint32_t item) { return item == 7 ? UINT32_MAX - 1 : 0u; };
    env.setTuningPart = [](Entity, uint32_t slot, uint32_t item) { return tuning::change(shop, slot, item); };
    scripts::init(env, ".");
    startTestResource("tuning", R"lua(
        CreateThread(function()
            local nothing, reason = GetVehicleDrivetrain(0)
            assert(nothing == nil and reason == 'invalid vehicle')
            local empty, err = GetVehicleTuning(0)
            assert(empty == nil and err == 'invalid vehicle')
            assert(AddTextEntry('MY_LABEL', 'text') == false and AddTextEntryByHash(7, 'text') == false) -- no game here
            local key = GetModelKey('thrax')
            assert(GetLabelText('NO_GAME_HERE') == 'NULL' and GetLabelText(7) == 'NULL' and GetStreetNameFromHashKey(0x3F0915AD) == '')
            assert(key == 0x98616824B640027A)
            local car = CreateVehicle(key, 0, 0, 0, 0)
            local max = 0xFFFFFFFF
            local kit, preset = GetVehicleTuningKit(car)
            assert(kit == 0x80000001 and preset == 7)
            kit, err = GetVehicleTuningKit(0)
            assert(kit == nil and err == 'invalid vehicle')
            local d = assert(GetVehicleDrivetrain(car))
            assert(d.gear == -1 and d.nextGear == 1 and d.gears == 2 and #d.ratios == 2 and d.ratios[1] == 3.5 and d.turbo == nil)
            assert(d.hasReverse and not d.electric and d.temperature == 90 and d.maxRpm == 6500 and math.type(d.gear) == 'integer')
            assert(GetVehicleCurrentGear(car) == 0 and GetVehicleNextGear(car) == 1 and GetVehicleHighGear(car) == 2)
            assert(GetVehicleCurrentRpm(car) == 0.5 and GetVehicleClutch(car) == 1 and GetVehicleEngineTemperature(car) == 90)
            assert(GetVehicleGearRatio(car, 1) == 3.5 and GetVehicleGearRatio(car, 0) == 0 and GetVehicleGearRatio(car, 3) == 0)
            for _, bad in ipairs({ 0, 'x', 1.5, {} }) do
                assert(GetVehicleCurrentGear(bad) == 0 and GetVehicleCurrentRpm(bad) == 0 and GetVehicleGearRatio(bad, 1) == 0)
            end
            assert(SetVehicleClutch(car, 0.25) == true)
            local set, whyNot = SetVehicleClutch(car, 2)
            assert(set == false and whyNot == 'the clutch goes from 0 to 1')
            assert(select(2, SetVehicleClutch(0, 0.25)) == 'invalid vehicle')
            assert(not pcall(SetVehicleClutch, car, 'x') and not pcall(SetVehicleClutch, car))
            assert(d.wheelRpm == 1500 and d.slipping == false)
            local t = assert(GetVehicleTuning(car))
            assert(t.linkedOnly[1] == 99)
            assert(t.model == '0xFEDCBA9876543210' and t.kit == max and t.preset == 1)
            assert(#t.slots == 2 and t.slots[1].hash == max and t.slots[1].item == 0x80000000)
            assert(t.slots[1].options[2] == max and #t.slots[2].options == 0)
            assert(t.installed[2] == 123 and GetVehicleTuningSlot(car, 42) == 0)
            local token, captured = CaptureVehicleTuning(car)
            assert(math.type(token) == "integer" and captured.pending == false)
            assert(captured.installed[2] == 123 and captured.slots[1].item == 0x80000000)
            captured.model, captured.installed[1] = 'forged', 23
            assert(RestoreVehicleTuning(car, token))
            assert(not RestoreVehicleTuning(car, captured))
            assert(not RestoreVehicleTuning(car, tostring(token)))
            assert(not RestoreVehicleTuning(car, -1))
            assert(not RestoreVehicleTuning(0, token))
            assert(not ReleaseVehicleTuning(tostring(token)))
            local ids = {}
            for i = 1, 7 do ids[i] = assert(CaptureVehicleTuning(car)) end
            local over, reason = CaptureVehicleTuning(car)
            assert(over == nil and reason == "tuning capture limit")
            for _, id in ipairs(ids) do assert(ReleaseVehicleTuning(id)) end
            local copy = json.decode(json.encode(t))
            assert(copy.model == t.model and copy.slots[1].options[2] == max and copy.kit == max)
            for _, bad in ipairs({-1, 0x100000000, 1.5, '42', {}, false}) do
                assert(not GetVehicleTuningSlot(car, bad))
                assert(not SetVehicleTuningPart(car, max, bad))
            end
            assert(not SetVehicleTuningPart(car, max))
            assert(GetTuningPartSlot(7) == max - 1 and GetTuningPartSlot(8) == nil)
            assert(GetTuningPartSlot(0) == nil and GetTuningPartSlot(-1) == nil and GetTuningPartSlot() == nil)
            assert(not SetVehicleTuningPart(car, 0, 0))
            assert(not SetVehicleTuningPart(car, 99, 0))
            assert(not SetVehicleTuningPart(car, 42, max))
            assert(SetVehicleTuningPart(car, max, t.installed[1]))
            assert(SetVehicleTuningPart(car, max, max))
            assert(GetVehicleTuningSlot(car, max) == 0x80000000)
            assert(GetVehicleTuningSlot(car, max) == max)
            assert(RestoreVehicleTuning(car, token))
            assert(ReleaseVehicleTuning(token) and not ReleaseVehicleTuning(token))
            assert(not RestoreVehicleTuning(car, token))
            assert(SetVehicleTuningPart(car, max, 0))
            assert(GetVehicleTuningSlot(car, max) == max)
            assert(GetVehicleTuningSlot(car, max) == 0)
            print('tuning ok')
        end)
    )lua");
    for (int i = 0; i < 10; ++i) { scripts::tick(); Sleep(10); }
    expectLines(g_shownLines, "tuning ok", 1);
    if (shop.restores != 1 || shop.added != tuning::Hashes{0x80000000u} ||
        shop.removed != tuning::Hashes{UINT32_MAX}) ++g_errors;
    TestShop copy;
    tuning::Snapshot saved;
    if (tuning::snapshot(copy, saved)) ++g_errors;
    std::reverse(saved.installed.begin(), saved.installed.end());
    if (tuning::restore(copy, saved) || copy.restores) ++g_errors;
    auto reject = [&](tuning::Equipment invalid) {
        if (!tuning::restore(copy, invalid) || copy.restores) ++g_errors;
    };
    saved.installed = {99, 123, 17, 47};
    auto bad = saved;
    bad.model ^= 1; reject(bad);
    bad = saved; bad.kit ^= 1; reject(bad);
    bad = saved; bad.preset ^= 1; reject(bad);
    bad = saved; bad.installed.push_back(99); reject(bad);
    bad = saved; bad.installed.push_back(0); reject(bad);
    bad = saved; bad.installed.clear(); reject(bad);
    copy.owner = false; reject(saved); copy.owner = true;
    copy.busy = true; reject(saved); copy.busy = false;
    if (tuning::restore(copy, saved) || copy.restores != 1 ||
        copy.removed != tuning::Hashes{0x80000000u} || copy.added != tuning::Hashes{99, 17, 47}) ++g_errors;
    shop.owner = false;
    if (!tuning::change(shop, UINT32_MAX, UINT32_MAX) || shop.calls != 2) ++g_errors;
    shop.owner = true;
    shop.block = true;
    if (!tuning::change(shop, UINT32_MAX, UINT32_MAX) || shop.calls != 2) ++g_errors;
    shop.haveMetadata = false;
    shop.otherSlots = 624;
    tuning::Snapshot large;
    if (tuning::snapshot(shop, large) || large.slots.size() != 626 || large.linksKnown) ++g_errors;
    shop.otherSlots = tuning::kMaxSlots;
    tuning::Snapshot oversized;
    if (!tuning::snapshot(shop, oversized)) ++g_errors;
    shop.otherSlots = 0;
    shop.changed = true;
    tuning::Snapshot unstable;
    if (!tuning::snapshot(shop, unstable)) ++g_errors;
    scripts::reset();
    return g_errors ? 1 : 0;
}

int plateTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        g_shownLines.push_back(line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    static int spawns = 0, changes = 0;
    static std::string have;
    env.askVehicle = [](const std::string&, uint64_t, float, float, float, float) { return ++spawns; };
    env.vehicleResult = [](const std::string&, int ticket, Entity* out, bool) { out->a = ticket; out->b = 1; return 1; };
    env.vehiclePlate = [](Entity v, const std::string& text, std::string& actual, bool& pending) {
        if (!v.valid()) return false;
        if (!text.empty()) {
            if (++changes == 1) { pending = true; return false; }
            have = text;
        }
        actual = have;
        return true;
    };
    static std::string sign;
    env.vehicleSign = [](Entity v, const std::string& text, std::string& actual) {
        if (!v.valid()) return false;
        if (!text.empty()) sign = text;
        actual = sign;
        return !sign.empty();
    };
    scripts::init(env, ".");
    startTestResource("plates", R"lua(
        CreateThread(function()
            assert(GetVehicleNumberPlateText(0) == nil and not SetVehicleNumberPlateText(0, 'BAD'))
            local car = CreateVehicle(1, 0, 0, 0, 0, 'sn2026')
            assert(car ~= 0 and GetVehicleNumberPlateText(car) == 'SN2026')
            assert(SetVehicleNumberPlateText(car, 'ab  1234') and GetVehicleNumberPlateText(car) == 'AB  1234')
            for _, bad in ipairs({' ', ' A', 'A ', '012345678', 'SN-1', 'A' .. string.char(0) .. 'B', 123, {}}) do
                assert(not SetVehicleNumberPlateText(car, bad))
                assert(CreateVehicle(1, 0, 0, 0, 0, bad) == 0)
            end
            assert(GetVehicleNumberPlateText(car) == 'AB  1234')
            assert(SetVehicleNumberPlateText(car, '') and GetVehicleNumberPlateText(car) == '')
            assert(GetVehicleSignText(car) == nil and not SetVehicleSignText(0, '041'))
            for _, bad in ipairs({'', {}, true}) do assert(SetVehicleSignText(car, bad) == false) end
            assert(SetVehicleSignText(car, '041') == true and GetVehicleSignText(car) == '041')
            assert(SetVehicleSignText(car, 7) == true and GetVehicleSignText(car) == '7')
            local second = CreateVehicle(1, vector3(0, 1, 2), 90, 'test')
            assert(second ~= 0 and GetVehicleNumberPlateText(second) == 'TEST')
            assert(CreateVehicle(1, 1, 2, 3, 0, true, true) ~= 0 and CreateVehicle(1, 1, 2, 3) ~= 0)
            local blank = CreateVehicle(1, 1, 2, 3, 0, '')
            assert(blank ~= 0 and GetVehicleNumberPlateText(blank) == '')
            print('plates ok')
        end)
    )lua");
    for (int i = 0; i < 10; ++i) { scripts::tick(); Sleep(10); }
    expectLines(g_shownLines, "plates ok", 1);
    if (spawns != 5 || changes != 6) ++g_errors;
    scripts::reset();
    return g_errors ? 1 : 0;
}

// SetIdleCamEnabled / IsIdleCamEnabled: the client learns which resource asked, and when that one stops.
int idleCamTest() {
    static std::string owner, stopped;
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.setIdleCamEnabled = [](const std::string& resource, bool enabled) { owner = enabled ? resource : ""; };
    env.isIdleCamEnabled = [] { return !owner.empty(); };
    env.idleCamResourceStopped = [](const std::string& resource) { stopped += resource + ";"; };
    scripts::init(env, ".");
    startTestResource("idlecam", R"lua(
        assert(IsIdleCamEnabled() == false)
        SetIdleCamEnabled(true)
        assert(IsIdleCamEnabled() == true)
        SetIdleCamEnabled(false)
        assert(IsIdleCamEnabled() == false)
        SetIdleCamEnabled(true)
    )lua");
    if (owner != "idlecam") ++g_errors;
    scripts::reset();
    if (stopped != "idlecam;") ++g_errors;
    std::printf(g_errors ? "idle camera test failed: %d\n" : "idle camera test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

// RemoveWeaponFromPed / RemoveAllPedWeapons: the names and hashes reach the client, and each answer becomes true or
// false and why.
int weaponRemoveTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        g_shownLines.push_back(line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.askVehicle = [](const std::string&, uint64_t, float, float, float, float) { return 1; };
    env.vehicleResult = [](const std::string&, int ticket, Entity* out, bool) { out->a = ticket; out->b = 1; return 1; };
    static std::vector<uint32_t> asked;
    env.removeWeapon = [](Entity ped, uint32_t item) {
        if (!ped.valid()) return -2;
        asked.push_back(item);
        if (item == 0xA0F6D6A7u) return 1;  // joaat("WEAPONSPEC_PISTOL_CIVILIAN_DEFAULT"): carried
        if (item == 0x29E48687u) return 0;  // not carried
        if (item == 0) return 0;            // RemoveAllPedWeapons with nothing to take
        return -1;
    };
    env.drawWeapon = [](Entity ped, uint32_t item) {
        if (!ped.valid()) return -2;
        return item == 0xCCCA787Du ? 1 : item == 0xA0F6D6A7u ? 2 : item == 0x29E48687u ? 0 : -1;  // the fishing rod, ...
    };
    scripts::init(env, ".");
    startTestResource("weapons", R"lua(
        CreateThread(function()
            local me = CreateVehicle(1, 0, 0, 0, 0)  -- any valid entity: the client checks it is our ped
            assert(me ~= 0)
            assert(RemoveWeaponFromPed(me, 'WEAPONSPEC_PISTOL_CIVILIAN_DEFAULT') == true)
            local ok, why = RemoveWeaponFromPed(me, 0x29E48687)
            assert(ok == false and why == 'not carried')
            ok, why = RemoveWeaponFromPed(me, 0x1234)
            assert(ok == false and why == 'refused')
            ok, why = RemoveWeaponFromPed(me, 0)
            assert(ok == false and why == 'not allowed')
            assert(RemoveAllPedWeapons(me, true) == true)
            assert(DrawPedWeapon(me, 'WEAPONSPEC_SPORTS_FISHINGROD_DEFAULT') == true)
            assert(DrawPedWeapon(me, 'WEAPONSPEC_PISTOL_CIVILIAN_DEFAULT') == true)
            ok, why = DrawPedWeapon(me, 0x29E48687)
            assert(ok == false and why == 'not carried')
            ok, why = DrawPedWeapon(me, 0x1234)
            assert(ok == false and why == 'refused')
            ok, why = DrawPedWeapon(me, 0)
            assert(ok == false and why == 'not allowed')
            print('weapon removal ok')
        end)
    )lua");
    for (int i = 0; i < 10; ++i) { scripts::tick(); Sleep(10); }
    expectLines(g_shownLines, "weapon removal ok", 1);
    if (asked != std::vector<uint32_t>{0xA0F6D6A7u, 0x29E48687u, 0x1234u, 0u}) ++g_errors;
    scripts::reset();
    return g_errors ? 1 : 0;
}

int networkTest() {
    const auto thing = [](uint64_t n) {
        Entity e;
        e.a = n;
        e.b = 1;
        return e;
    };
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        g_shownLines.push_back(line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.myServerId = []() { return 5; };
    env.myName = []() { return std::string("me"); };
    env.remotes = []() { return std::vector<scripts::Env::Remote>{{9, "Other", Entity{}}}; };
    env.networked = []() { ++g_netReads; return g_net; };
    env.pool = [](int type) { ++g_poolReads; return g_pools[type]; };
    env.askControl = [](int net) { g_asked.push_back(net); };
    scripts::init(env, ".");
    // The third reference gets local handle 3, which is the network ID of a different vehicle.
    g_net = {{thing(0x10), 5, 5, false}, {thing(0x20), 9, 9, false}, {thing(0x30), 300, 5, true}, {thing(0x40), 301, 9, true},
             {thing(0x50), 302, 0, true}, {thing(0x70), 303, 77, true}, {thing(0x80), 3, 9, true}};
    g_pools[2] = {thing(0x30), thing(0x40), thing(0x50), thing(0x60)};
    g_pools[3] = {thing(0x10), thing(0x20)};
    startTestResource("net", R"lua(
        local missing = GetPlayerFromServerId(777)
        assert(missing == -1 and not NetworkIsPlayerActive(missing) and not NetworkIsPlayerConnected(missing))
        assert(NetworkIsPlayerActive(PlayerId()) and NetworkIsPlayerConnected(GetPlayerFromServerId(9)))
        assert(not NetworkIsPlayerActive(1005) and not NetworkIsPlayerActive(0.5) and not NetworkIsPlayerActive(nil))
        assert(GetPlayerServerId(-1) == 5) -- legacy self alias on getters is unchanged
        local mine, theirs, kept = NetToVeh(300), NetworkGetEntityFromNetworkId(301), NetworkGetEntityFromNetworkId('302')
        local cars = GetGamePool('CVehicle')
        local alone = cars[4]
        local other = NetToVeh(3)
        assert(mine == 3 and other ~= mine)
        assert(GetEntityFromStateBagName('entity:3') == 3) -- legacy parser is still a network ID
        assert(GetEntityHandleFromStateBagName('entity:3') == other)
        assert(GetEntityHandleFromStateBagName('entity:300') == mine)
        Entity(3).state:set('location', 'other', false)
        Entity(300).state:set('location', 'mine', false)
        assert(Entity(mine).state.location == 'other') -- documented network-ID semantics
        assert(GetEntityStateBagNameFromHandle(mine) == 'entity:300')
        assert(GetStateBagValue(GetEntityStateBagNameFromHandle(mine), 'location') == 'mine')
        do -- the middle of the screen is where the camera looks; its right edge half a picture to the right; roll turns both
            local rot = vector3(0.0, 0.0, 0.0)
            GetFinalRenderedCamCoord = function() return vector3(1.0, 2.0, 3.0) end
            GetFinalRenderedCamRot = function() return rot end
            GetFinalRenderedCamFov = function() return 90.0 end
            GetFinalRenderedCamNearClip = function() return 0.5 end
            GetAspectRatio = function() return 2.0 end
            local function at(x, y, wx, wy, wz)
                local world, dir = GetWorldCoordFromScreenCoord(x, y)
                assert(#(world - vector3(wx, wy, wz)) < 0.001 and math.abs(#dir - 1.0) < 0.001, tostring(world))
                assert(#(dir - (world - vector3(1.0, 2.0, 3.0)) / #(world - vector3(1.0, 2.0, 3.0))) < 0.001)
            end
            at(0.5, 0.5, 1.0, 2.5, 3.0)
            at(1.0, 0.5, 2.0, 2.5, 3.0)
            at(0.5, 0.0, 1.0, 2.5, 3.5)
            rot = vector3(0.0, 0.0, math.pi / 2)
            at(1.0, 0.0, 0.5, 3.0, 3.5)
            rot = vector3(-math.pi / 2, 0.0, 0.0)
            at(0.5, 0.0, 1.0, 2.5, 2.5)
            rot = vector3(0.0, math.pi / 2, 0.0)
            at(1.0, 0.5, 1.0, 2.5, 2.0)
        end
        Entity(300).state:set('anchor', true, false)
        assert(table.concat(GetStateBagKeys('entity:300'), ' ') == 'anchor location' and #GetStateBagKeys('entity:999') == 0)
        RegisterCommand('netb', function() end, false)
        RegisterCommand('neta', function() end, false)
        local own = GetResourceCommands('net')
        assert(#own == 2 and own[1].name == 'neta' and own[2].name == 'netb' and own[1].resource == 'net' and own[1].arity == -1)
        assert(#GetRegisteredCommands() == 2 and #GetResourceCommands('nobody') == 0)
        assert(GetEntityStateBagNameFromHandle(other) == 'entity:3')
        assert(GetEntityStateBagNameFromHandle(alone) == nil)
        assert(GetEntityStateBagNameFromHandle(tostring(mine)) == nil)
        for _, bad in ipairs({false, {}, 3, '', 'global', 'player:3', 'entity:03', 'entity:0', 'entity:3.0',
            'entity:+3', 'entity:3\n', 'entity:3\0', 'entity:65539', 'entity:65535', 'entity:9999999999999999999'}) do
            assert(GetEntityHandleFromStateBagName(bad) == 0)
        end
        assert(GetEntityHandleFromStateBagName(nil) == 0)
        CreateThread(function()
            while NetworkDoesNetworkIdExist(3) do Wait(0) end
            assert(GetEntityFromStateBagName('entity:3') == 3)
            assert(GetEntityHandleFromStateBagName('entity:3') == 0)
            assert(GetEntityStateBagNameFromHandle(other) == nil)
            assert(GetEntityStateBagNameFromHandle(mine) == 'entity:300')
            print('bag stream-out')
            repeat Wait(0) until NetworkDoesNetworkIdExist(3)
            local replacement = GetEntityHandleFromStateBagName('entity:3')
            assert(replacement ~= 0 and replacement ~= mine and replacement ~= other)
            assert(GetEntityStateBagNameFromHandle(other) == nil)
            assert(GetEntityStateBagNameFromHandle(replacement) == 'entity:3')
            assert(GetEntityStateBagNameFromHandle(mine) == 'entity:300')
            print('bag ID reused')
        end)
        local fuel = GetVehicleFuelState(mine)
        assert(fuel.capacity == 60 and fuel.level == 15 and fuel.fraction == 0.25)
        assert(GetVehicleFuelState(NetToPed(5)) == nil and GetVehicleFuelLevel(NetToVeh(303)) == nil)
        assert(SetVehicleFuelLevel(mine, 0) and GetVehicleFuelLevel(mine) == 0)
        assert(SetVehicleFuelFraction(alone, 1) and GetVehicleFuelLevel(alone) == 60)
        assert(not SetVehicleFuelLevel(theirs, 10) and not SetVehicleFuelLevel(kept, 10))
        assert(not SetVehicleFuelFraction(mine, 0 / 0) and not SetVehicleFuelLevel(mine, -1))
        assert(not SetVehicleFuelFraction(mine, 1.1) and not SetVehicleFuelLevel(mine, 61))
        print('ids', VehToNet(mine), NetworkGetNetworkIdFromEntity(theirs), PedToNet(NetToPed(5)), PedToNet(NetToPed(9)), VehToNet(alone))
        print('exist', NetworkDoesNetworkIdExist(300), NetworkDoesEntityExistWithNetworkId(400), NetworkGetEntityIsNetworked(kept),
            NetworkGetEntityIsNetworked(alone))
        print('owners', GetPlayerServerId(NetworkGetEntityOwner(mine)), GetPlayerServerId(NetworkGetEntityOwner(theirs)), NetworkGetEntityOwner(kept),
            GetPlayerServerId(NetworkGetEntityOwner(alone)), NetworkGetEntityOwner(0), GetPlayerServerId(NetworkGetEntityOwner(NetToVeh(303))))
        print('control', NetworkHasControlOfEntity(mine), NetworkHasControlOfEntity(theirs), NetworkHasControlOfEntity(kept),
            NetworkHasControlOfEntity(alone), NetworkHasControlOfNetworkId(300), NetworkHasControlOfNetworkId(301), NetworkHasControlOfNetworkId(400))
        print('request', NetworkRequestControlOfEntity(mine), NetworkRequestControlOfEntity(theirs), NetworkRequestControlOfNetworkId(302),
            NetworkRequestControlOfEntity(alone), NetworkRequestControlOfNetworkId(400))
        print('pools', #cars, #GetGamePool('CPed'), #GetGamePool('CObject'), #GetGamePool('CPickup'), #GetGamePool('nothing'), #GetGamePool())
        for _, bad in ipairs({ 0, -1, 1.5, 70000, 2 ^ 40, 0 / 0, 'x', {}, false }) do
            assert(NetworkGetEntityFromNetworkId(bad) == 0 and NetworkGetNetworkIdFromEntity(bad) == 0)
            assert(not NetworkDoesNetworkIdExist(bad) and not FindNextPed(bad))
            EndFindPed(bad)
        end
        assert(NetworkGetEntityFromNetworkId() == 0 and VehToNet() == 0 and not NetworkHasControlOfEntity())
        local seen = {}
        local find, car = FindFirstVehicle()
        repeat
            seen[#seen + 1] = car == cars[#seen + 1]
            local more
            more, car = FindNextVehicle(find)
        until not more
        EndFindVehicle(find)
        print('find', table.concat({ tostring(seen[1]), tostring(seen[4]), #seen }, ' '), FindNextVehicle(find))
        local none, object = FindFirstObject()
        print('empty', object, FindNextObject(none))
        for i = 1, 40 do FindFirstPed() end
        print('old find', (FindNextObject(none)))
        CreateThread(function()
            while true do
                Wait(0)
                if NetworkHasControlOfEntity(theirs) and #GetGamePool('CVehicle') == 1 then return print('handed over', VehToNet(theirs)) end
            end
        end)
    )lua");
    expectLines(g_shownLines, "ids 300 301 5 9 0", 1);
    expectLines(g_shownLines, "exist true false true false", 1);
    expectLines(g_shownLines, "owners 5 9 -1 5 -1 77", 1);
    expectLines(g_shownLines, "control true false false true true false false", 1);
    expectLines(g_shownLines, "request true false false true false", 1);
    expectLines(g_shownLines, "pools 4 2 0 0 0 0", 1);
    expectLines(g_shownLines, "find true true 4 false 0", 1);
    expectLines(g_shownLines, "empty 0 false 0", 1);
    expectLines(g_shownLines, "old find false", 1);
    if (g_fuelWrites != 2) std::printf("expected 2 fuel writes, got %d\n", g_fuelWrites), ++g_errors;
    if (g_asked != std::vector<int>{301, 302} || g_netReads != 1 || g_poolReads != 3) {
        std::printf("asked %zu, read the ids %d times and the pools %d times\n", g_asked.size(), g_netReads, g_poolReads);
        ++g_errors;
    }
    scripts::tick();
    expectLines(g_shownLines, "handed over", 0);
    g_net[3].owner = 5;
    g_net.pop_back();
    g_pools[2].resize(1);
    Sleep(2);
    scripts::tick();
    expectLines(g_shownLines, "handed over 301", 1);
    expectLines(g_shownLines, "bag stream-out", 1);
    g_net.push_back({thing(0x90), 3, 9, true});
    Sleep(2);
    scripts::tick();
    expectLines(g_shownLines, "bag ID reused", 1);
    scripts::reset();
    std::printf(g_errors ? "network test failed: %d\n" : "network test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

}  // namespace

// gameEventTriggered: wanted only while a resource listens, and its arguments as FiveM's scripts read them.
int gameEventTest() {
    scripts::Env env;
    int seen = 0;
    static int* count = &seen;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
        if (std::strstr(line, "damage seen")) ++*count;
    };
    scripts::init(env, ".");
    if (scripts::gameEventsWanted()) ++g_errors;
    startTestResource("deaths", R"lua(
        local h
        h = AddEventHandler('gameEventTriggered', function(name, args)
            assert(name == 'CEventNetworkEntityDamage' and #args == 14)
            assert(args[1] > 0 and args[2] == -1 and args[6] == 1 and args[7] == GetHashKey('weapon_unarmed') and args[12] == 1)
            assert(args[3] == 0 and args[14] == 25)
            print('damage seen')
            RemoveEventHandler(h)
        end)
    )lua");
    if (!scripts::gameEventsWanted()) ++g_errors;
    Entity ped{};
    ped.a = 0x5000, ped.b = 7;
    const auto args = gevents::damageArgs(scripts::handle(ped), 0, {0, 0xA2719263u, 25, true}, true);
    scripts::gameEvent("CEventNetworkEntityDamage", args);
    if (scripts::gameEventsWanted()) ++g_errors;
    scripts::gameEvent("CEventNetworkEntityDamage", args);
    if (seen != 1) ++g_errors;
    scripts::reset();
    std::printf(g_errors ? "game event test failed: %d\n" : "game event test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

// CreateObject: which props the other players see too (isNetwork, propsync.h), in both ways of giving the place.
std::vector<std::pair<bool, bool>> g_propAsks;  // dynamic, shared
std::vector<scripts::Env::Attach> g_propAttaches;
std::vector<std::pair<std::pair<uint64_t, uint64_t>, int>> g_scriptSeats;  // ped, vehicle, seat
int propTest() {
    scripts::Env env;
    env.log = [](const char* line) {
        std::printf("%s\n", line);
        if (std::strstr(line, "script error")) ++g_errors;
    };
    env.askObject = [](uint64_t model, float x, float y, float z, bool dynamic, bool shared) {
        if (model != 0x10B562DEC1E138AAull || x != 1.0f || y != 2.0f || z != 3.0f) ++g_errors;
        g_propAsks.push_back({dynamic, shared});
        return static_cast<int>(g_propAsks.size());
    };
    env.objectResult = [](int ticket, Entity* out) {
        out->a = 0x6000 + static_cast<uint64_t>(ticket);
        out->b = 7;
        return 1;
    };
    env.attached = [](const scripts::Env::Attach& a) { g_propAttaches.push_back(a); };
    env.seated = [](Entity ped, Entity vehicle, int seat) { g_scriptSeats.push_back({{ped.a, vehicle.a}, seat}); };
    scripts::init(env, ".");
    startTestResource("props", R"lua(
        CreateThread(function()
            local m = '0x10B562DEC1E138AA'
            assert(CreateObject(m, 1, 2, 3) > 0)
            assert(CreateObject(m, 1, 2, 3, true, true, false) > 0)
            assert(CreateObject(m, 1, 2, 3, false, true, true) > 0)
            assert(CreateObjectNoOffset(m, vector3(1.0, 2.0, 3.0), true, false, true) > 0)
            assert(CreateObject(m, 1, 2, 3, 1) > 0)
            local box = CreateObject(m, 1, 2, 3, 0)  -- 0 is false here, as in FiveM's native
            assert(box > 0)
            -- In both ways of giving places; IsEntityAttached is not an attach.
            local other = CreateObject(m, 1, 2, 3)
            AttachEntityToEntity(box, other, 57, 0.1, 0.2, 0.3, 4.0, 5.0, 6.0, true, false, true, false, 2)
            AttachEntityToEntity(box, other, -1, vector3(0.1, 0.2, 0.3), vector3(4.0, 5.0, 6.0), false, true, false, true, 1)
            IsEntityAttached(box)
            -- Both ways of putting a ped in a seat; reading a seat is neither.
            SetPedIntoVehicle(box, other, -1)
            TaskWarpPedIntoVehicle(box, other, 2)
            GetPedInVehicleSeat(other, -1)
        end)
    )lua");
    for (int i = 0; i < 20; ++i) scripts::tick();
    if (g_propAsks != std::vector<std::pair<bool, bool>>{{false, false}, {false, true}, {true, false}, {true, true}, {false, true}, {false, false}, {false, false}}) {
        std::printf("FAIL: %zu props asked for, or not with the right flags\n", g_propAsks.size());
        ++g_errors;
    }
    // What the script attached, with the arguments the game got (propsync.h tells the other players).
    auto same = [](const scripts::Env::Attach& a, int bone, uint8_t bits, int order) {
        return a.what.a == 0x6006 && a.to.a == 0x6007 && a.bone == bone && a.bits == bits && a.order == order && a.off[0] == 0.1f &&
               a.off[2] == 0.3f && a.rot[0] == 4.0f && a.rot[2] == 6.0f;
    };
    if (g_scriptSeats.size() != 2 || g_scriptSeats[0].second != -1 || g_scriptSeats[1].second != 2 ||
        g_scriptSeats[0].first != std::pair<uint64_t, uint64_t>{0x6006, 0x6007} || g_scriptSeats[1].first != g_scriptSeats[0].first) {
        std::printf("FAIL: %zu peds seated by a script, or not with its arguments\n", g_scriptSeats.size());
        ++g_errors;
    }
    if (g_propAttaches.size() != 2 || !same(g_propAttaches[0], 57, 5, 2) || !same(g_propAttaches[1], -1, 10, 1)) {
        std::printf("FAIL: %zu attached, or not with the script's arguments\n", g_propAttaches.size());
        ++g_errors;
    }
    scripts::reset();
    std::printf(g_errors ? "prop test failed: %d\n" : "prop test passed\n", g_errors);
    return g_errors ? 1 : 0;
}

int main(int argc, char** argv) {
    if (argc == 3 && std::strcmp(argv[1], "--nui-raw-test") == 0) return rawNuiTest(argv[2]);
    if (argc > 1 && std::strcmp(argv[1], "--prop-test") == 0) return propTest();
    if (argc > 1 && std::strcmp(argv[1], "--bone-test") == 0) return boneTest();
    setvbuf(stdout, nullptr, _IONBF, 0);
    if (argc > 1 && std::strcmp(argv[1], "--npc-outfit-test") == 0) return npcOutfitTest();
    if (argc > 1 && std::strcmp(argv[1], "--presence-test") == 0) return presenceTest();
    if (argc > 1 && std::strcmp(argv[1], "--session-test") == 0) return sessionTest();
    if (argc > 1 && std::strcmp(argv[1], "--blip-name-test") == 0) return blipNameTest();
    if (argc > 1 && std::strcmp(argv[1], "--voice-api-test") == 0) return voiceApiTest();
    if (argc > 1 && std::strcmp(argv[1], "--profiler-test") == 0) return profilerTest();
    if (argc > 1 && std::strcmp(argv[1], "--language-test") == 0) return languageTest();
    if (argc > 1 && std::strcmp(argv[1], "--quit-test") == 0) return quitTest();
    if (argc > 1 && std::strcmp(argv[1], "--network-test") == 0) return networkTest();
    if (argc > 1 && std::strcmp(argv[1], "--callback-test") == 0) return callbackTest();
    if (argc > 1 && std::strcmp(argv[1], "--draw-test") == 0) return drawingTest();
    if (argc > 1 && std::strcmp(argv[1], "--setting-test") == 0) return settingTest();
    if (argc > 1 && std::strcmp(argv[1], "--outfit-refs-test") == 0) return outfitRefsTest();
    if (argc > 1 && std::strcmp(argv[1], "--colshape-test") == 0) return colshapeTest();
    if (argc > 1 && std::strcmp(argv[1], "--pause-test") == 0) return pauseTest();
    if (argc > 1 && std::strcmp(argv[1], "--outfit-test") == 0) return outfitReadTest();
    if (argc > 1 && std::strcmp(argv[1], "--error-test") == 0) return errorTest();
    if (argc > 1 && std::strcmp(argv[1], "--marker-test") == 0) return markerTest();
    if (argc > 1 && std::strcmp(argv[1], "--tuning-test") == 0) return tuningTest();
    if (argc > 1 && std::strcmp(argv[1], "--plate-test") == 0) return plateTest();
    if (argc > 1 && std::strcmp(argv[1], "--ped-test") == 0) return pedTest();
    if (argc > 1 && std::strcmp(argv[1], "--vehicle-jobs-test") == 0) return vehicleJobsTest();
    if (argc > 1 && std::strcmp(argv[1], "--weapon-remove-test") == 0) return weaponRemoveTest();
    if (argc > 1 && std::strcmp(argv[1], "--idle-cam-test") == 0) return idleCamTest();
    if (argc > 1 && std::strcmp(argv[1], "--game-event-test") == 0) return gameEventTest();
    std::string addr = argc > 1 ? argv[1] : "127.0.0.1:7799";
    int seconds = argc > 2 ? atoi(argv[2]) : 12;
    WSADATA wsa;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    g_s = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    u_long nb = 1;
    ioctlsocket(g_s, FIONBIO, &nb);
    g_server.sin_family = AF_INET;
    size_t colon = addr.find(':');
    g_server.sin_port = htons(static_cast<u_short>(atoi(addr.c_str() + colon + 1)));
    inet_pton(AF_INET, addr.substr(0, colon).c_str(), &g_server.sin_addr);

    scripts::Env env;
    env.sendBlob = [](uint8_t kind, const std::vector<uint8_t>& body) { sendBlob(kind, body); };
    env.pending = []() { return g_tx.pending.size(); };
    env.log = [](const char* line) {
        printf("%s\n", line);
        if (strstr(line, "script error")) ++g_errors;
    };
    // No game here: native_prompts stays off, but with debug it says which prompts the scripts registered.
    native_prompts::init(0, 0, [](const char* line) {
        printf("%s\n", line);
        if (strstr(line, " registered by ")) ++g_prompts;
    }, true);
    env.myServerId = []() { return g_id; };
    env.myName = []() { return std::string("scripts_test"); };
    static bool fakeRemote = getenv("VIMP_TEST_REMOTE") != nullptr;
    static uint64_t began = GetTickCount64();
    env.remotes = []() {
        std::vector<scripts::Env::Remote> out;
        uint64_t t = GetTickCount64() - began;
        if (fakeRemote && g_id >= 0 && t < 8000) {
            Entity ped;
            ped.a = t < 4000 ? 0x3333u : 0x4444u;  // the copy is made again: another ped
            ped.b = 1;
            out.push_back({g_id + 1, "Other", ped});
        }
        return out;
    };
    static Entity ownPed;
    ownPed.a = 0x1111;
    ownPed.b = 0x2222;
    env.networked = []() {
        std::vector<scripts::Env::Networked> out;
        if (g_id >= 0) out.push_back({ownPed, g_id, g_id, false});
        return out;
    };
    env.pool = [](int type) { return type == 3 ? std::vector<Entity>{ownPed} : std::vector<Entity>{}; };
    char tmp[MAX_PATH];
    GetTempPathA(MAX_PATH, tmp);
    if (getenv("VIMP_TEST_JS")) {
        char exe[MAX_PATH];
        GetModuleFileNameA(nullptr, exe, MAX_PATH);
        std::string dir = exe;
        env.js = true;
        env.jsDir = dir.substr(0, dir.find_last_of("\\/") + 1) + "v8\\";
    }
    if (getenv("VIMP_TEST_CS")) {
        char exe[MAX_PATH];
        GetModuleFileNameA(nullptr, exe, MAX_PATH);
        std::string dir = exe;
        env.cs = true;
        env.csDir = dir.substr(0, dir.find_last_of("\\/") + 1) + "cs\\";
        if (const char* root = getenv("VIMP_TEST_DOTNET")) {
            // hostfxr is loaded by full path: a relative one (third_party\dotnet, as CSHARP.md says) is made whole here.
            char full[MAX_PATH];
            const DWORD got = GetFullPathNameA(root, MAX_PATH, full, nullptr);
            env.dotnetDir = got > 0 && got < MAX_PATH ? full : root;
        }
    }
    if (const char* host = getenv("VIMP_TEST_NUI")) env.nuiHost = host;
    env.serverAddress = addr;
    scripts::init(env, tmp);

    uint64_t start = GetTickCount64(), lastHello = 0, lastPing = 0;
    while (GetTickCount64() - start < static_cast<uint64_t>(seconds) * 1000) {
        uint64_t now = GetTickCount64();
        receive();
        if (g_id < 0 && now - lastHello >= 300) {
            Writer w(HELLO);
            w.put<uint16_t>(kVersion);
            w.str("scripts_test");
            // As vimp.dll sends it: an empty install key, an empty password, a session number, then our version.
            // A server with vimp_min_client_version (its own version by default) turns a HELLO without one away.
            w.put<uint8_t>(0);
            w.put<uint8_t>(0);
            w.put<uint64_t>(1);
            const char* ver = VIMP_VERSION_STR;
            w.put<uint8_t>(static_cast<uint8_t>(std::strlen(ver)));
            for (const char* p = ver; *p; ++p) w.put<uint8_t>(static_cast<uint8_t>(*p));
            send(w);
            lastHello = now;
        }
        if (now - lastPing >= 1000) {
            Writer w(PING);
            w.put<uint64_t>(now);
            send(w);
            lastPing = now;
        }
        scripts::tick();
        if (g_id >= 0) g_tx.due(now, 32, [](const Writer& w) { send(w); });
        if (g_rx.ackDue) {
            send(g_rx.ack());
            g_rx.ackDue = false;
        }
        static uint64_t lastStat = 0;
        if (now - lastStat >= 1000) {
            lastStat = now;
            printf("t=%llus rel=%d blobs: event %d file %d start %d state %d convar %d latent %d\n", (unsigned long long)((now - start) / 1000),
                   g_rels, g_blobs[2], g_blobs[3], g_blobs[4], g_blobs[6], g_blobs[7], g_blobs[15]);
        }
        Sleep(16);
    }
    {
        const voice::Scripted& v = voice::scripted();
        printf("voice from scripts: %s, channel %d, %zu listened, target %s (%zu channels, %zu players), heard at %.1f m\n",
               v.active ? "set" : "not set", v.channel, v.listens.size(), v.hasTarget ? "set" : "none",
               v.targetChannels.size(), v.targetPlayers.size(), v.proximity);
    }
    send(Writer(BYE));
    printf("resources running: %zu, natives called: %d, script errors: %d, prompts registered: %d\n", scripts::running(), g_nativeCalls,
           g_errors, g_prompts);
    if (fakeRemote)
        printf("blips: %d added, %d removed, last removed %llu\n", g_blipsAdded, g_blipsRemoved, (unsigned long long)g_lastRemoved);
    return scripts::running() > 0 && g_errors == 0 ? 0 : 1;
}
