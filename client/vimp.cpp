// vimp.dll: the VI:MP client, on VI:MP's own base in the game (client/host).
//
// Connects to a vimp-server over UDP, sends the local player's pose 20 times a
// second, and shows every other player the server reports as a ped of its own
// in this game (a "remote"): created with the host's spawnPed, made passive,
// and moved towards the interpolated pose. A name tag is drawn over each one,
// and a status line in the corner.
//
// Settings: vimp.ini beside this file (see vimp.ini.example). Log: vimp.log beside it.
// Protocol: docs/PROTOCOL.md (the Rust side is proto/src/lib.rs).
#include <climits>
#include <mutex>
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>

#include "datadir.h"
#include "server_endpoint.h"
#include "vimp_stream.h"
#include "gamehost/active_input.h"
#include "gamehost/camera.h"

#include <array>
#include <cctype>
#include <cmath>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <deque>
#include <limits>
#include <algorithm>
#include <atomic>
#include <map>
#include <optional>
#include <tuple>
#include <set>
#include <string>
#include <thread>
#include <unordered_set>
#include <vector>

#include "host/host.h"
#include "host/natives.h"
#include "gamehost_ped_bridge.h"
#include "gamehost/lifecycle.h"
#include "gamehost/runtime.h"
#include "gamehost/spawn.h"
#include "gamehost/vehicle.h"
#include "gamehost/doors.h"
#include "gamehost/entities.h"
#include "gamehost/effects.h"
#include "gamehost/host.h"
#include "gamehost/renderer.h"
// Keep SDK value types at existing call sites while GameHost owns the backend.
namespace entity_view {
inline vimp::gamehost::EntityRef ref(Entity e) { return {e.a, e.b}; }
inline BOOL exists(Entity e) { return vimp::gamehost::entity_exists(ref(e)); }
inline Vector3 coords(Entity e, BOOL alive) {
    const auto p = vimp::gamehost::entity_coordinates(ref(e), alive);
    return {p.x, p.y, p.z, p.w};
}
inline float heading(Entity e) { return vimp::gamehost::entity_heading(ref(e)); }
inline float speed(Entity e) { return vimp::gamehost::entity_speed(ref(e)); }
} // namespace entity_view

#include "trace.h"
#include "wire.h"
#include "tuning_replica.h"
#include "tuning_pace.h"
#include "globalblips.h"
#include "follow.h"
#include "nocar.h"
#include "interp.h"
#include "sharedspot.h"
#include "smoothride.h"
#include "blend.h"
#include "crouch.h"
#include "throwsync.h"
#include "gait.h"
#include "seatclash.h"
#include "seatkeep.h"
#include "settle.h"
#include "turns.h"
#include "taskgate.h"
#include "tumble.h"
#include "longfall.h"
#include "player_spawn.h"
#include "netlost.h"
#include "boomshield.h"
#include "burst.h"
#include "vehgun.h"
#include "roster.h"
#include "gamehud.h"
#include "screenproj.h"
#include "serverui.h"
#include "serverlist.h"
#include "chatedit.h"
#include "chatcmd.h"
#include "anim.h"
#include "speech.h"
#include "activity_choice.h"
#include "handheld.h"
#include "jitter.h"
#include "standin.h"
#include "gamewindow.h"
#include "ui_kit.h"
#include "perfdraw.h"
#include "concore.h"
#include "native_prompts.h"
#include "traffic_lights.h"
#include "pausemenu.h"
#include "pausemenu_lang.h"
#include "native_blip_names.h"
#include "native_interactions.h"
#include "blip_legend.h"
#include "map_categories.h"
#include "map_tooltip.h"
#include "blip_scale.h"
#include "scripts.h"
#include <MinHook.h>
#include "mapper.h"
#include "scriptpeds.h"
#include "scriptvehiclejobs.h"
#include "nui.h"
#include "nui_surface.h"
#include "perfstats.h"
#include "sysperf.h"
#include "launcherpage.h"
#include "joincard.h"
#include "joincard_html.h"  // kJoinCardHtml: client/joincard.html
#include "loadscreen.h"
#include "nui_frame.h"
#include "mouseblock.h"
#include "syscursor.h"
#include "personal.h"
#include "voice.h"
#include "pending.h"
#include "pads.h"
#include "vehstate.h"
#include "plate.h"
#include "alarm.h"
#include "pushask.h"
#include "arm.h"
#include "gear.h"
#include "outfit.h"
#include "outfit_reader.h"
#include "bodyshape.h"
#include "combat.h"
#include "gameevents.h"
#include "speclists.h"
#include "stun.h"
#include "emote.h"
#include "onecopy.h"
#include "effects.h"
#include "unseen.h"
#include "blast.h"
#include "moved.h"
#include "aim.h"
#include "reloadsync.h"
#include <io.h>
#include "logup.h"
#include "integrity.h"
#include "crashlog.h"
#include "pausecalc.h"
#include "syncrates.h"

#pragma comment(lib, "ws2_32.lib")

bool pedOrdersOk(Ped p, const char** why);  // animsync.h, for seatPed
namespace {

using namespace wire;

// ---- settings and log ---------------------------------------------------------------------------
HMODULE g_self = nullptr;
std::string g_dir;        // where vimp.ini, the logs and the resources' storage are (datadir.h), with a trailing backslash
std::string g_pluginDir;  // this plugin's folder, the same way

struct Settings {
    std::string server = "127.0.0.1:7788";
    std::string password;                    // password (or VIMP_PASSWORD): the server's sv_password, sent in HELLO
    std::string name;
    uint64_t model = 0x32EDCFD0174003E8ull;  // a_m_m_aa_bigshot_beachpop_mixed_high_00
    static constexpr float tagHeight = 1.0f;             // a name tag is this far over the head (m)
    int delayMs = 70;                        // the least interpolation delay (jitter.h draws each sender as far behind as its poses need); server: vimp_delay_ms
    int delayMaxMs = 400;                    // the most it goes to; server: vimp_delay_max_ms
    static constexpr int delayStallMs = 150;             // poses read after a pause of ours this long are not lateness
    static constexpr float teleportM = 8.0f;             // a copy this far off is placed at once
    int errorBlendMs = 200;                  // a late pose's step eased out over this (0: followed at once); server: vimp_error_blend_ms
    int pedRunOnMs = 150;                    // a person past its newest pose is carried on this long; server: vimp_ped_run_on_ms
    bool sendRealModel = true;               // model=auto (default): the others are asked for our own ped's model
    bool probe = false;                      // probe=1: natives probe in the log (tests)
    float autotestAt[4] = {-2283.9f, -5936.5f, 2.9f, 0.0f};  // autotest_at=x,y,z,heading: the route starts here (open ground; "here": where we are)
    bool autotestTeleport = true;
    bool vista = false;                      // vista=1: the top-view test (kVistaParts, fixed camera, track file)
    float topCam = 0;                        // top_cam=<m>: tests only, a camera this high above us and the copy
    bool autotestSweep = false;              // autotest_sweep=1: look for a car around Jason's house (vehicle model key)
    bool sweepNode = true;                   // sweep_node=0: the ring points as they are, no closest road node
    bool autotestTp = false;                 // autotest_tp=1: teleports while walking (placings from far)
    bool autotestWeapon = false;             // autotest_weapon=1: weapon wheel, aim and shoot with larp's keys
    int carRayFlags = 2;                     // car_ray_flags: what the sweeps hit (2 vehicles; -1 all, to check the results come back)
    std::string carTry = "last";             // car_try: last | lastb | pool | ray | model (makes /car's first model), how the car parts get a car
    bool autotestCar = false;                // autotest_car=1: the route gets in a parked car, drives and gets out
    bool autotestBump = false;               // autotest_bump=1: the route runs into the copy over and over
    // Vehicles between players.
    static constexpr float carClear = 4.0f;              // metres of the game's own cars cleared where a remote's copy appears
    // A remote car more than carSnap m off its pose (across) is put back at once; below that it is steered toward it,
    // normally carPull times its gap a second (capped at 12 m/s). Fixed, no vimp.ini key: 15 m covers a car at 200 km/h a
    // quarter of a second late without a jump, yet never leaves one far off for long (6 m and 3 until 0.3.3).
    float carSnap = 15.0f;
    float carPull = 4.0f;
    // vimp_car_predict_ms (server): a remote car is drawn in the present, at most this far past its newest pose (carTime)
    int carPredictMs = 300;
    static constexpr float carSnapLift = 0.3f;           // a car put back at once, standing, is put this far above its pose
    static constexpr float carSnapLiftMoving = 0.05f;    // and moving (over 2 m/s); 0.3 as before lifted it off its wheels
    static constexpr float carLift = 2.0f;               // carPull up and down, for a copy on its wheels (1/s)
    bool autotestEnter = false;              // autotest_enter=1: makes a car and gets into it again and again (F, a task)
    // Voice chat (docs/VOICE.md): the transport only. A server's resource (voice, pma-voice...) decides who hears whom
    // through the Mumble natives; without one the microphone stays closed.
    bool voice = true;                       // voice=0: no microphone, no speakers, no voice (the player's own switch)
    int voiceKey = 'N';                      // voice_key: push to talk (a letter, F1..F12, or a VK number)
    voice::Mode voiceMode = voice::Mode::Ptt;
    float voiceVolume = 1.f, micGain = 1.f;  // voice_volume, mic_gain
    float vadLevel = 0.02f;                  // voice_vad: the loudness that opens the microphone (RMS 0..1)
    std::string voiceIn, voiceOut;           // voice_input_device, voice_output_device: Windows endpoint ids ("": default)
    bool voiceTestTone = false;              // voice_test_tone=1 (dev): a tone instead of the microphone, talking 3 s of 5
    bool js = false;
    bool serverKeys = true;                  // server_keys=0: the install's key to every server, as before 0.3.1-beta.5 (serverkeys.h)
    bool observe =
#ifdef VIMP_TEST_BUILD
        true;  // test build: measure remotes unless observe=0
#else
        false;  // observe=1: measure remote players as the mirror is measured, and go near them
#endif
    bool observeMove = true;                 // observe=1 (dev) also moves us beside the remote player; sync_stats=1 only measures
    bool syncLog = true;                     // sync_log=1: every 10 s a "sync:" line per remote player (poses, gaps, lateness, events)
    bool mirror = false;                     // mirror=1: a copy of us, behind us in time, to measure the sync
    int mirrorDelayMs = 1500;
    float mirrorOffset[2] = {2.0f, 0.0f};
    float mirrorVehOffset[2] = {5.0f, 0.0f};  // the mirror's copy of our car: further aside
    bool record = false;                     // record=1: our state at 20 Hz into vimp-rec-<name>.csv
    // A copy is never slid, only placed when a gap lasts (follow.h), and walks with TASK_GO_STRAIGHT_TO_COORD
    // (rp-beta6 probe 8). aheadMs and leadMs never go past the newest pose (no guessed target).
    static constexpr int aheadMs = 500;                  // the ped follows the pose this much later (400-700 halve the error)
    static constexpr float minRate = 0.8f;               // lead's slowest walk animation while ahead
    static constexpr float rateCap = 1.15f;              // lead's walk animation rate at most this (the game drops a rate above 1.15)
    static constexpr float blendGain = 2.0f;             // lead fits the copy's pace (walk..sprint) to its player's speed
    static constexpr float leadGoalMinM = 5.0f;          // lead's walk order aims at least this far while its player moves
    // A walking copy behind its player may go at most this many times its player's speed (1.4 v + 1 m/s
    // at most before, which made a walking copy break into a run each time it fell behind).
    static constexpr float walkCatchup = 1.25f;
    // A standing copy turns to its player's heading at most this many degrees a second (every frame), instead of being
    // set to it at once (a quarter turn in one frame when its player stopped facing another way). TASK_ACHIEVE_HEADING
    // turned a copy ~70 deg/s, too slow for a player turning before a run.
    static constexpr float standTurnDps = 540.0f;
    // A copy whose player stopped (or that landed from a jump) gets no stand-still task: TASK_STAND_STILL(-1) also
    // blocks TASK_JUMP, so the standing jump played only 3-5 of 10. The go-straight order to the stop
    // spot just finishes and the copy is left with no task (as sixm and GotTwoApples do); the small drift is closed
    // gently (follow::standConverge).
    // standHeadingDeg: a standing copy is turned only when more than this many degrees off, until it is within 1.
    // jumpTurnPauseMs: no turning of a standing copy this long after its jump began (a heading set
    // while it jumps kept the standing jump from playing).
    static constexpr float standHeadingDeg = 6.0f;
    static constexpr int jumpTurnPauseMs = 300;
    // A go-straight order is given again once the way to its target turns this much (20 before: a
    // copy that set off 13-17 degrees wrong kept that way and ended 0.9 m off a 6 m walk).
    static constexpr float straightTurnDeg = 8.0f;
    static constexpr float maxRate = 1.4f;               // lead's fastest walk animation while catching up (1.6 crashed the game while sprinting)
    static constexpr int leadMs = 700;                   // lead aims at the timeline this far ahead
    bool autotest = false;                   // autotest=1 (or VIMP_AUTOTEST=1): walk ourselves through a fixed route, measure
    bool dev =
#ifdef VIMP_TEST_BUILD
        true;  // test build: dev tools allowed unless dev=0
#else
        false;  // dev=1 (or VIMP_DEV=1): the test bench above may run; without it it is off
#endif
    bool debug = false;                      // debug=1: the panel and world marks
    bool promptDebug = false;                // prompt_debug=1: the game prompts' state and labels in vimp.log
    int debugKey = VK_F11;                   // debug_key=F11 shows and hides them (larp has F5-F10)
    // Animation sync (animsync.h, anim.h).
    static constexpr int orderBudget = 16;               // walk and stand orders a frame across all copies
    bool enterLockDoor = true;               // the driver's door is locked while G gets us in past a player (off only in paxtest.h's bench)
    static constexpr int leaveFlags = 1;                 // TASK_LEAVE_VEHICLE's flags for a remote getting out
    static constexpr float jumpVzAir = 1.2f;             // rising faster than this IN THE AIR is also a jump (anim.h)
    static constexpr float jumpVz = 2.5f;                // rising faster than this on foot is a jump
    static constexpr float duckDropM = 0.28f;            // the head this far below standing confirms a crouch (crouch.h)
    static constexpr int respawnMs = 400;                // a respawned player's dead copy is made again this soon
    bool carControlsSend = true;             // ours read and sent (off only if reading them is too slow)
    std::string pad;                         // pad=: which controller this game sees (pads.h); empty: all
    // What a player carries and does with their hands (gear.h, gearsync.h).
    int pointKey = 'B';                      // point_key: the key held to point (none: off)
    // What a player wears, between games (outfitsync.h).
    // vimp_player_outfit_ref (server; outfitsync.h): a player's copy dressed from the outfit asset its player's ped was
    // dressed from, as vimp_npc_outfit_ref does for shared people. 0 (until tried in a game, #112): from the items;
    // 1: the asset alone; 2: the asset, then the items.
    int outfitRef = 0;
    // Copies that aim (aimsync.h).
    static constexpr int aimExtrapMs = 80;               // an aim goes ahead along its last two points
    // The server going quiet (netlost.h).
    static constexpr int connLostAfterMs = 3000;         // silence from the server before the box shows
    static constexpr int connLostSeconds = 15;           // the box counts down this long before we disconnect
    bool logUpload = true;                   // log_upload=0: our log is not offered to servers that keep them
    // A game that crashes or stands still (crashwatch.h), and the last session's log (logsend below).
    static constexpr int hangLogMs = 5000;               // our pass stopped this long is written
    bool logUploadPrevious = true;           // log_upload_previous=0: a last session that did not close is not sent
    static constexpr int logPreviousKb = 256;            // how much of the last session's log's end is sent
    static constexpr int mapLiftCar = 250;               // how far up in a vehicle (1080p px)
    // world_sweep_new (clearworld.h): every frame, a person the game has just
    // made (a pointer new in its ped pool) is deleted at once, wherever it is, before it is seen walking about.
    // The server's vimp_world_sweep_new sets it for everyone.
    // npcsync.h, with a server that says HELLO_NPCS (vimp_worldsync on): the game's own people near us are shared, and
    // the others' shown. No setting: with a server that does not, nobody has any (population.h).
    // vimp_npc_outfit_ref (server; outfitsync.h): a person's copy dressed from the outfit asset its original was dressed from. 0 (for
    // now, until tested in game): from the items, as before; 1: the asset alone; 2: the asset, then the items on top.
    int npcOutfitRef = 0;
    float npcDensity = 0.5f;                 // vimp_npc_dense (server, 0 to 100): this share of the game's usual people
    bool npcOwn = false, trafficOwn = false; // the server said that one and vimp_worldsync off: our game makes its own
    int weaponDropKey = 0;                   // weapon_drop_key: lets the weapon in hand go (none by default)
    int weaponPickupKey = 'E';               // weapon_pickup_key: picks up the weapon at our feet (none: off)
    int mapKey = VK_DOWN;                    // map_key: the game's key for its minimap (none: the badge never moves)
    static constexpr int mapShowMs = 8000;               // how long the minimap stays up after that key
    static constexpr int mapLift = 200;                  // how far the badge and the chat go up meanwhile
    int passengerKey = 'G';                  // passenger_key: into the nearest car's free passenger seat (none: off)
    int carCopiesMax = 256;                  // car_copies_max: the most car copies made at once; the farthest stay uncreated
    bool passengerStay = true;               // the game may not move a passenger to an empty driver's seat (off only in paxtest.h's bench)
    static constexpr int passengerFlag = 184;            // the ped flag set while riding by G
    // The player's own resources from resources.vimp.app (personal.h): pages over the game and a theme.
    std::string personalDir;                 // personal_dir (VIMP_PERSONAL_DIR, set by the launcher): where they are
    bool personalPages = true;               // personal_pages=0: none of our own pages shown (themes still apply)
    std::string theme;                       // theme: a theme's name, none, or empty: the one installed last
    // Phase 1-6 sync plan: every feature is always on (objects, NPCs, traffic, crime, vehicle and player polish), each
    // negotiated with the server in its HELLO_*. Only these tune it.
    // S13-S15 shared ambient traffic and parked cars: with a server that says HELLO_TRAFFIC (vimp_worldsync on), as the
    // people above; no setting.
    float trafficDensity = 0.5f;             // vimp_traffic_dense (server, 0 to 100): this share of the game's usual cars
    float trafficRadius = 150.0f;            // S13: vimp_traffic_radius (server)
    bool syncScoreboard = false;             // S34: sync_scoreboard=1 (F4 test diagnostics)
    int scoreboardKey = VK_F4;               // S34: scoreboard_key=F4
    int maxDgramBytes = 1200;                // the largest datagram we fill; server: vimp_max_dgram_bytes (512..1200)
} g_cfg;
// The game's phone (phone.h): disable_phone=1 keeps phone_key from the game (T: larp's dpad_up) and disables
// control action phone_action (-1: not known yet); disable_phone=2 also puts the phone away when it comes out.
bool g_phoneOff = true;
bool g_phonePutAway = false;
// phone_action: VI's controls are the joaat of V's names (the controls probe saw INPUT_PHONE = 0x4CF871D0 when the
// phone came out, 2026-12-10 19:57); a name, 0x<hash>, a number, or -1 for none.
uint32_t g_phoneAction = 0x4CF871D0u;
bool g_phoneActionOn = true;
std::vector<int> g_phoneKeys = {'T'};
uint32_t joaatName(const std::string& s) {
    uint32_t h = 0;
    for (unsigned char c : s) {
        h += static_cast<uint8_t>(std::tolower(c));
        h += h << 10;
        h ^= h >> 6;
    }
    h += h << 3;
    h ^= h >> 11;
    h += h << 15;
    return h;
}
// One key name of phone_key: a letter or digit, F1-F24, UP DOWN LEFT RIGHT; 0 when not one.
// A key as vimp.ini names it, for every *_key option (the launcher and the F2 menu write these names): a letter or a
// digit, F1-F24, Enter, UP DOWN LEFT RIGHT, CAPSLOCK, LALT (or ALT), or a Windows key code of two or three digits.
// 0: none, or not a key (the caller keeps its default where a key must be there).
int keyByName(std::string k) {
    while (!k.empty() && k.front() == ' ') k.erase(0, 1);
    while (!k.empty() && k.back() == ' ') k.pop_back();
    for (auto& c : k) c = static_cast<char>(std::toupper(static_cast<unsigned char>(c)));
    if (k.size() == 1 && std::isalnum(static_cast<unsigned char>(k[0]))) return k[0];
    if (k == "ENTER" || k == "RETURN") return VK_RETURN;
    if (k == "CAPSLOCK") return VK_CAPITAL;
    if (k == "LALT" || k == "ALT") return VK_LMENU;
    if (k.size() > 1 && k.size() <= 3 && k.find_first_not_of("0123456789") == std::string::npos) {
        int code = std::atoi(k.c_str());  // voice_key=20 (a code) worked before this function read it
        return code > 0 && code < 256 ? code : 0;
    }
    if (k == "UP") return VK_UP;
    if (k == "DOWN") return VK_DOWN;
    if (k == "LEFT") return VK_LEFT;
    if (k == "RIGHT") return VK_RIGHT;
    if (k.size() > 1 && k[0] == 'F' && std::atoi(k.c_str() + 1) >= 1 && std::atoi(k.c_str() + 1) <= 24)
        return VK_F1 + std::atoi(k.c_str() + 1) - 1;
    return 0;
}
// The name keyByName reads back: "Enter", "F3", "T", "CAPSLOCK", "LALT", "DOWN"; "none" for 0; else its code.
std::string keyIniName(int vk) {
    if (!vk) return "none";
    if (vk == VK_RETURN) return "Enter";
    if (vk >= VK_F1 && vk <= VK_F24) return "F" + std::to_string(vk - VK_F1 + 1);
    if ((vk >= '0' && vk <= '9') || (vk >= 'A' && vk <= 'Z')) return std::string(1, static_cast<char>(vk));
    if (vk == VK_CAPITAL) return "CAPSLOCK";
    if (vk == VK_LMENU) return "LALT";
    if (vk == VK_UP) return "UP";
    if (vk == VK_DOWN) return "DOWN";
    if (vk == VK_LEFT) return "LEFT";
    if (vk == VK_RIGHT) return "RIGHT";
    return std::to_string(vk);
}
namespace phone { bool command(const std::string& line); }
namespace console { void onResmon(const std::vector<uint8_t>& body); }  // console.h: KIND_RESMON
namespace console {
constexpr uint8_t KIND_DEVTOOLS_ASK = 58, KIND_DEVTOOLS = 59;
void onDevtools(const std::vector<uint8_t>& body);
}
bool g_devTools = false;  // this server lets us use the test tools (devToolsStep)
bool nuiDevtoolsOff() { return serverui::says(scripts::serverConvar("vimp_nui_devtools")) == 0; }
bool gameInFront();
namespace drops {  // drops.h
void hello();
void reset();
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now);
void step(Ped me, uint64_t now);
}
namespace npcsync {  // below, after clearworld.h
void hello();
bool keepsNew(uintptr_t p, Ped me);
bool yieldsAt(float x, float y, float z);
bool damage();
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b);
bool onEntity(uint16_t net, uint16_t local);
bool active();
bool shares(uintptr_t p);
uint16_t netOf(Entity e);      // one of ours: its net id (0: not ours)
Entity refOf(uint16_t net);    // the one of ours with that net id (invalid: not ours)
void shield(uint16_t net, uint64_t until);
Entity personOf(uint16_t net);
}  // namespace npcsync
namespace passenger {
int reportSeat(Vehicle v, int seat);
void noteLeaving(Ped me, uint64_t now, const char* why);
int otherSeat(Ped me, Vehicle v);
}
namespace carry {
void onNode(uint16_t carrier, const std::vector<uint8_t>& d);
void forgetCarrier(uint16_t carrier);
bool held(Entity p);
void hello();
constexpr uint8_t kNode = 12;  // NODE_CARRY (carry.h)
}  // namespace carry
namespace gearsync {  // gearsync.h, after carry.h
bool onNode(uint16_t from, uint8_t node, const std::vector<uint8_t>& d);
bool binocularsUp(Ped me, uint64_t weapon);
void step(Ped me, uint64_t weapon, uint64_t now);
void hello();
}  // namespace gearsync
struct ArmsUp { bool on = false; int tries = 0; uint64_t next = 0; };  // hands up: the clip on a ped
struct Remote;
namespace unseensync {  // unseensync.h, after emotesync.h; ui.h's name tags and blips.h read hidden
bool hidden(uint16_t id);
bool onNode(uint16_t from, uint8_t node, uint16_t version, const std::vector<uint8_t>& d);
void apply(uint16_t id, Remote& rm);
void forget(uint16_t id);
void hello();
}  // namespace unseensync
namespace emotesync {  // emotesync.h, after gearsync.h
void arms(Ped p, ArmsUp& a, bool up, uint64_t now);
bool onNode(uint16_t from, uint8_t node, const std::vector<uint8_t>& d);
void step(Ped me, uint64_t now);
void forget(uint16_t id);
void hello();
}  // namespace emotesync
namespace effectsync {  // effectsync.h, after emotesync.h
bool onNode(uint16_t from, uint8_t node, const std::vector<uint8_t>& d);
void onEvent(const std::vector<uint8_t>& d, uint64_t now);
void step(uint64_t now);
void forget(uint16_t id);
void hello();
}  // namespace effectsync
namespace lookat {  // lookat.h, after gearsync.h
bool onNode(uint16_t from, uint8_t node, const std::vector<uint8_t>& d);
void hello();
}  // namespace lookat
namespace movedsync {  // movedsync.h, after trafficsync.h
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now);
void reset();
}  // namespace movedsync
namespace doorsync {  // doorsync.h, after movedsync.h
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now);
void reset();
}  // namespace doorsync
namespace grimesync {  // grimesync.h, after lookat.h
bool onNode(uint16_t from, uint8_t node, const std::vector<uint8_t>& d);
void hello();
}  // namespace grimesync
namespace typingsync {  // typingsync.h, after grimesync.h; ui.h's name tags read typingNow
bool onNode(uint16_t from, uint8_t node, const std::vector<uint8_t>& d);
bool typingNow(uint16_t id, uint64_t now);
void step(uint64_t now);
void hello();
}  // namespace typingsync
namespace ridesync {  // ridesync.h, after typingsync.h
bool onNode(uint16_t from, uint8_t node, const std::vector<uint8_t>& d);
bool follow(uint16_t id, Ped ped, bool inVehicle, uint64_t now);
void step(Ped me, uint64_t now);
void hello();
}  // namespace ridesync
struct Remote;
namespace heldbysync {  // heldbysync.h, after ridesync.h
bool onNode(uint16_t from, uint8_t node, const std::vector<uint8_t>& d);
bool follow(uint16_t id, Remote& rm, uint64_t now);
void step(const Ped& me, uint64_t now);
void hello();
}  // namespace heldbysync
namespace indoorsync {  // indoorsync.h, after ridesync.h
bool onNode(uint16_t from, uint8_t node, const std::vector<uint8_t>& d);
void step(Ped me, uint64_t now);
void hello();
}  // namespace indoorsync
namespace towsync {  // towsync.h, after ridesync.h
bool onNode(uint16_t truck, uint8_t node, uint16_t version, const std::vector<uint8_t>& d);
void step(Ped me, uint64_t now);
void hello();
bool hangs(uint16_t net);
}  // namespace towsync
namespace trainsync {  // trainsync.h, after fuelsync.h
bool isTrainAt(uintptr_t p);
bool isTrain(const Entity& e);
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now);
void step(Ped me, uint64_t now);
void hello();
}  // namespace trainsync
namespace fuelsync {  // fuelsync.h, after towsync.h
bool onNode(uint16_t net, uint8_t node, uint16_t version, const std::vector<uint8_t>& d, uint64_t now);
void onEntity(uint16_t net);
void step(uint64_t now);
void hello();
}  // namespace fuelsync
namespace npcsync {
bool keepsMore();
float radius();
bool makes();
bool local();
bool yieldsAround();
void step(Ped me, uint64_t now);
}
namespace trafficsync {
bool active();
bool yieldsAt(float x, float y, float z);
void takenByUs(Vehicle v);
bool makes();
bool local();
bool yieldsAround();
bool keepsAt(float x, float y, float z, float d);
bool drivenActive();
bool parkedActive();
bool removeCar(Vehicle v);
bool shares(uintptr_t p);
bool full();
float radius();
}
namespace logsend {  // below, after drops.h
void hello();
void reset();
bool onBlob(uint8_t kind, uint64_t now);
void step(uint64_t now);
}
namespace clearworld {
bool command(const std::string& line);
void doom(Entity ref, bool vehicle);
std::string peopleHeld(Ped me);
size_t peopleCount();
bool guardedDelete(Entity ref, bool vehicle);
}
namespace population { bool carsTheirs(); }
namespace actionprobe { bool command(const std::string& line); }
namespace newcars {  // pendingguard.h
bool room(const char* what);
void made(Vehicle v);
void beforeDelete(Vehicle v);
int unfinished();
}
namespace platesync {  // platesync.h
void afterPreset(uint16_t net, uint64_t now);
void ready();
void blanksReady();
void onNode(uint16_t net, uint16_t version, const std::vector<uint8_t>& data);
void forget(uint16_t net);
void reset();
}
namespace trafficsync {  // trafficsync.h
void shared(std::vector<std::pair<uint16_t, Vehicle>>& out);
}
namespace vsync {  // vehsync.h
void onNode(uint16_t net, uint16_t version, const std::vector<uint8_t>& d);
void onHit(uint16_t net, uint8_t windows, uint8_t tyres, uint8_t engine, uint8_t tank);
void onDoors(uint16_t net, uint8_t moved, uint8_t open);
bool engineWanted(uint16_t net);
void forget(uint16_t net);
void reset();
}
namespace tuningsync {
void hello();
void reset();
void introduce(uint16_t net, bool vehicle);
void handover(uint16_t net, uint16_t epoch, uint64_t now);
void invalidate(uint16_t net, uint64_t now);
void appearance(uint16_t net, uint64_t model);
void receive(uint8_t kind, const std::vector<uint8_t>& body);
void leaving(uint16_t net, uint64_t now);
bool blocked(uint16_t net, uint64_t now);
bool equipped(uint16_t net);
}
namespace deformationsync {
bool restoring(uint16_t net);
void hello();
void reset();
void introduce(uint16_t net, bool vehicle);
void handover(uint16_t net, uint16_t epoch, uint64_t now);
void invalidate(uint16_t net, uint64_t now);
void appearance(uint16_t net, uint64_t model);
void receive(uint8_t kind, const std::vector<uint8_t>& body);
void leaving(uint16_t net, uint64_t now);
}
namespace osync {  // outfitsync.h
void onNode(uint16_t net, uint8_t node, const std::vector<uint8_t>& d);
void onRefsNode(uint16_t net, const std::vector<uint8_t>& d);
void forgetCopy(uint16_t net, uint64_t now);
void reset();
}
namespace gesync {  // gameeventsync.h
void reset();
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b);
}
namespace csync {  // combatsync.h
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now);
void hello();
void forget(uint16_t id);
}

FILE* g_log = nullptr;
bool g_logJoined = false;     // this log cannot be attributed to a server before WELCOME
const char* g_step = "";   // what tick() is doing now, for the "pause:", "hang:" and "crash:" lines
// vimp.log, or VIMP_LOG / log= (several games of one folder each keep their own, e.g. vimp-Larp 2.log).
std::string g_logName = "vimp.log";

// The server's clock now (ms), shared by every game, to line two games' logs up; false before it is known.
bool logServerTime(uint32_t& ms);

// What the F8 console shows (console.h): every line of the log as it is written.
concore::Log g_conLog;

// The revision of the server's streamed files that the launcher put in place before the game started
// (VIMP_STREAM_REV, 64 hex digits; cli/src/streamcache.rs), as KIND_HELLO_STREAM sends it: 32 bytes, none, or one 0.
// The revision taken while playing (KIND_STREAM_CHANGED, streamTick), which wins over the one the game started with;
// set and read on the game's thread only.
std::vector<uint8_t> g_streamLiveRev;
std::vector<uint8_t> streamRevision() {
    if (!g_streamLiveRev.empty()) return g_streamLiveRev;
    char hex[80] = {};
    DWORD n = GetEnvironmentVariableA("VIMP_STREAM_REV", hex, sizeof hex);
    std::vector<uint8_t> out;
    if (n != 64) return out;
    // Only a game that took them says so: with the hook off (another game build, a client loaded too late), the
    // one byte 0 tells the server why this game does not have its files.
    if (streamfiles::state() != 2) return {0};
    auto nib = [](char c) { return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : -1; };
    for (int i = 0; i < 64; i += 2) {
        int h = nib(hex[i]), l = nib(hex[i + 1]);
        if (h < 0 || l < 0) return {};
        out.push_back(static_cast<uint8_t>(h * 16 + l));
    }
    return out;
}

// KIND_STREAM_CHANGED: the server's streamed files changed while we play (streamTick takes them).
void streamChanged(const std::vector<uint8_t>& body);

void writeLogOriginMarker(FILE* log);

void logToFile(const char* line) {
    trace::onLogLine(line);
    if (trace::skipsLegacyLog()) return;
    if (!g_log) {
        // Read access lets the writer query its file attributes. Only this stream may write.
        g_log = _fsopen((g_dir + g_logName).c_str(), "w+", _SH_DENYWR);
        if (g_log) writeLogOriginMarker(g_log);
    }
    if (g_log) {
        SYSTEMTIME t;
        GetLocalTime(&t);
        uint32_t srv = 0;
        if (logServerTime(srv))
            fprintf(g_log, "[%02d:%02d:%02d.%03d s%u.%03u] %s\n", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds, srv / 1000,
                    srv % 1000, line);
        else
            fprintf(g_log, "[%02d:%02d:%02d.%03d] %s\n", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds, line);
        fflush(g_log);
    }
}

void logf(const char* fmt, ...) {
    char line[1024];
    va_list a;
    va_start(a, fmt);
    vsnprintf(line, sizeof line, fmt, a);
    va_end(a);
    g_conLog.pushClientLog(line);
    logToFile(line);
}
// C2 test only: process-local opt-in, never transmits a record, and stops after one overflow marker.
void synctestAction(const char* stage, uint16_t actor, uint32_t t) {
    static const std::string run = [] {
        char buf[65] = {};
        DWORD n = GetEnvironmentVariableA("VIMP_SYNCTEST_ACTION_RUN", buf, static_cast<DWORD>(sizeof buf));
        if (!n || n >= sizeof buf) return std::string{};
        for (DWORD i = 0; i < n; ++i) {
            char c = buf[i];
            bool alnum = (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9');
            if (!alnum && (i == 0 || (c != '_' && c != '-'))) return std::string{};
        }
        return std::string(buf, n);
    }();
    if (run.empty()) return;
    static std::atomic<unsigned> count{0};
    unsigned n = count.load(std::memory_order_relaxed);
    do {
        if (n > 512) return;
    } while (!count.compare_exchange_weak(n, n + 1, std::memory_order_relaxed));
    if (n == 512) { stage = "overflow"; actor = 0; t = 0; }
    logf("[synctest-action] schema=1 run=%s stage=%s actor=%u wire_ms=%u value=0", run.c_str(), stage,
         static_cast<unsigned>(actor), static_cast<unsigned>(t));
}


std::string iniString(const char* key, const std::string& def) {
    char buf[256];
    // VIMP_<KEY> (VIMP_NAME, VIMP_SERVER...) wins over vimp.ini.
    std::string env = "VIMP_";
    for (const char* c = key; *c; ++c) env += static_cast<char>(*c >= 'a' && *c <= 'z' ? *c - 32 : *c);
    DWORD got = GetEnvironmentVariableA(env.c_str(), buf, sizeof buf);
    if (got > 0 && got < sizeof buf) return buf;
    GetPrivateProfileStringA("vimp", key, def.c_str(), buf, sizeof buf, (g_dir + "vimp.ini").c_str());
    return buf;
}

// Text a player typed (the name, the server's password), in UTF-8 as the wire and the game's text want it. The
// launcher hands it over as VIMP_<KEY>, which the ANSI call above gives in the Windows code page: "Dómasosoy" left
// as Windows-1252 bytes, the server could not read that HELLO and the player waited on FETCHING SERVER for ever.
// vimp.ini, which the launcher writes in UTF-8, comes through the ANSI call unchanged. Paths keep iniString: the
// file calls that open them are the ANSI ones.
std::string iniText(const char* key, const std::string& def) {
    std::wstring env = L"VIMP_";
    for (const char* c = key; *c; ++c) env += static_cast<wchar_t>(*c >= 'a' && *c <= 'z' ? *c - 32 : *c);
    wchar_t buf[256];
    DWORD got = GetEnvironmentVariableW(env.c_str(), buf, 256);
    if (got == 0 || got >= 256) return iniString(key, def);
    int n = WideCharToMultiByte(CP_UTF8, 0, buf, static_cast<int>(got), nullptr, 0, nullptr, nullptr);
    std::string s(static_cast<size_t>(n > 0 ? n : 0), '\0');
    if (n > 0) WideCharToMultiByte(CP_UTF8, 0, buf, static_cast<int>(got), s.data(), n, nullptr, nullptr);
    return s;
}

// The install's key, said in HELLO: the server makes this player's `license:` identifier of it (FiveM
// scripts save and ban by that). Made once and kept in %LOCALAPPDATA%\VIMP\license.key, so that it
// outlives a reinstall of the mod; VIMP_LICENSE_KEY sets another one (tests). Empty: none is sent.
extern "C" BOOLEAN NTAPI SystemFunction036(PVOID buf, ULONG len);  // RtlGenRandom, advapi32
std::string g_installKey;
#include "serverkeys.h"

bool goodKey(const std::string& k) {
    if (k.size() < 16 || k.size() > 64) return false;
    for (char c : k)
        if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z'))) return false;
    return true;
}

void loadInstallKey() {
    char buf[MAX_PATH] = {};
    DWORD got = GetEnvironmentVariableA("VIMP_LICENSE_KEY", buf, sizeof buf);
    if (got > 0 && got < sizeof buf && goodKey(buf)) {
        g_installKey = buf;
        return;
    }
    got = GetEnvironmentVariableA("LOCALAPPDATA", buf, sizeof buf);
    std::string dir = got > 0 && got < sizeof buf ? std::string(buf) + "\\VIMP\\" : g_dir;
    CreateDirectoryA(dir.c_str(), nullptr);
    std::string file = dir + "license.key";
    if (FILE* f = std::fopen(file.c_str(), "rb")) {
        char k[80] = {};
        size_t n = std::fread(k, 1, sizeof k - 1, f);
        std::fclose(f);
        std::string key(k, n);
        while (!key.empty() && (key.back() == '\n' || key.back() == '\r' || key.back() == ' ')) key.pop_back();
        if (goodKey(key)) {
            g_installKey = key;
            return;
        }
    }
    unsigned char rnd[20];
    if (!SystemFunction036(rnd, sizeof rnd)) return;
    std::string key;
    for (unsigned char c : rnd) {
        char h[3];
        std::snprintf(h, sizeof h, "%02x", c);
        key += h;
    }
    if (FILE* f = std::fopen(file.c_str(), "wb")) {
        std::fwrite(key.data(), 1, key.size(), f);
        std::fclose(f);
        g_installKey = key;  // only a key that was kept: one that changes every run identifies nobody
    }
}

// Per-server keys (server_keys, on by default; serverkeys.h, docs/SERVER-KEYS.md): the secret they are made from, beside
// license.key, made once (VIMP_SERVER_KEYS_SECRET sets another one: tests), and the servers the install's key was
// said to. Empty secret: none could be kept, so the install's key is said as before.
std::string g_serverKeySecret;
std::string g_keyDir;

std::string keyDir() {
    if (g_keyDir.empty()) {
        char buf[MAX_PATH] = {};
        DWORD got = GetEnvironmentVariableA("LOCALAPPDATA", buf, sizeof buf);
        g_keyDir = got > 0 && got < sizeof buf ? std::string(buf) + "\\VIMP\\" : g_dir;
        CreateDirectoryA(g_keyDir.c_str(), nullptr);
    }
    return g_keyDir;
}

void loadServerKeySecret() {
    char buf[MAX_PATH] = {};
    DWORD got = GetEnvironmentVariableA("VIMP_SERVER_KEYS_SECRET", buf, sizeof buf);
    if (got >= 32 && got < sizeof buf && goodKey(buf)) {
        g_serverKeySecret = buf;
        return;
    }
    std::string file = keyDir() + "server-keys.key";
    if (FILE* f = std::fopen(file.c_str(), "rb")) {
        char k[80] = {};
        size_t n = std::fread(k, 1, sizeof k - 1, f);
        std::fclose(f);
        std::string key(k, n);
        while (!key.empty() && (key.back() == '\n' || key.back() == '\r' || key.back() == ' ')) key.pop_back();
        if (key.size() >= 32 && goodKey(key)) {
            g_serverKeySecret = key;
            return;
        }
    }
    unsigned char rnd[32];
    if (!SystemFunction036(rnd, sizeof rnd)) return;
    std::string key;
    for (unsigned char c : rnd) {
        char h[3];
        std::snprintf(h, sizeof h, "%02x", c);
        key += h;
    }
    if (FILE* f = std::fopen(file.c_str(), "wb")) {
        bool ok = std::fwrite(key.data(), 1, key.size(), f) == key.size();
        ok = std::fclose(f) == 0 && ok;
        if (ok) g_serverKeySecret = key;  // only a secret that was kept: one that changes every run would change every key
    }
}

std::string runtimeDir(const char* name) {
    char buf[MAX_PATH];
    DWORD got = GetEnvironmentVariableA("VIMP_NUI_HOST", buf, sizeof buf);
    if (got > 0 && got < sizeof buf) {
        std::string host(buf, got);
        std::string dir = host.substr(0, host.find_last_of("\\/") + 1) + name + "\\";
        if (GetFileAttributesA(dir.c_str()) != INVALID_FILE_ATTRIBUTES) return dir;
    }
    return g_pluginDir + name + "\\";
}

// The Discord pass for g_cfg.server (docs/DISCORD.md): the launcher sets VIMP_DISCORD_PASS to "<server>|<64 hex>" when
// this PC is linked to Discord; resources.vimp.app made it for that server's address only, so another server gets
// none. Empty: none.
const std::string& discordPass() {
    static std::string forServer, pass;
    static bool made = false;
    if (made && forServer == g_cfg.server) return pass;
    made = true;
    forServer = g_cfg.server;
    pass.clear();
    char buf[512] = {};
    DWORD got = GetEnvironmentVariableA("VIMP_DISCORD_PASS", buf, sizeof buf);
    if (got == 0 || got >= sizeof buf) return pass;
    std::string v(buf, got);
    size_t bar = v.rfind('|');
    if (bar == std::string::npos || serverkeys::normalize(v.substr(0, bar)) != serverkeys::normalize(g_cfg.server)) return pass;
    std::string p = v.substr(bar + 1);
    bool hex = p.size() == 64;
    for (char c : p) hex = hex && ((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f'));
    if (hex) pass = p;
    logf("discord: %s", hex ? "this PC is linked: HELLO carries the pass for this server" : "the launcher's pass is not right: none sent");
    return pass;
}

// What HELLO says about keys for g_cfg.server, worked out once per server.
const serverkeys::Choice& helloKeys() {
    static std::string forServer;
    static serverkeys::Choice choice;
    static bool made = false;
    if (made && forServer == g_cfg.server) return choice;
    made = true;
    forServer = g_cfg.server;
    if (g_cfg.serverKeys && g_serverKeySecret.empty()) loadServerKeySecret();
    char known[8] = {};
    DWORD got = GetEnvironmentVariableA("VIMP_KNOWN_SERVER", known, sizeof known);
    bool launcherKnows = got > 0 && got < sizeof known && known[0] == '1';
    std::string listFile = keyDir() + "license-servers.txt";
    std::string list;
    if (FILE* f = std::fopen(listFile.c_str(), "rb")) {
        char b[4096];
        size_t n;
        while ((n = std::fread(b, 1, sizeof b, f)) > 0 && list.size() < (1u << 20)) list.append(b, n);
        std::fclose(f);
    }
    bool given = serverkeys::listed(list, g_cfg.server);
    choice = serverkeys::choose(g_cfg.serverKeys, g_installKey, g_serverKeySecret, g_cfg.server, launcherKnows, given);
    if (choice.installKey && !given) {
        if (FILE* f = std::fopen(listFile.c_str(), "ab")) {
            std::string line = serverkeys::normalize(g_cfg.server) + "\n";
            std::fwrite(line.data(), 1, line.size(), f);
            std::fclose(f);
        }
    }
    if (g_cfg.serverKeys && g_serverKeySecret.empty())
        logf("server keys: on, but server-keys.key could not be kept in %s: the install's key is said as before", keyDir().c_str());
    else if (g_cfg.serverKeys)
        logf("server keys: on: %s gets %s", g_cfg.server.c_str(),
             choice.installKey ? "its server key and the install's key it already has (played on before), to keep the license"
                               : "only its server key (new to this PC): it never sees the install's key");
    return choice;
}

// Keep the preceding log locally after rotation. Its marker is separate from the log: the
// endpoint scope is never written into the upload stream, and legacy markers carry no origin.
std::string g_prevLog;         // the kept log's name, beside ours ("" when there was none)
bool g_prevUnclean = false;    // the last session left a marker
std::string g_sessionMark;     // vimp-<name>-sesion.txt, full path
std::string g_prevLogOrigin;
std::string g_prevSwitchIntent;
std::string g_crashLogScope;
bool g_ownLogMarker = false;

std::string logBase(const std::string& name) {
    size_t dot = name.rfind('.');
    return dot == std::string::npos ? name : name.substr(0, dot);
}

crashlog::LogIdentity logIdentity(FILE* log) {
    const intptr_t raw = _get_osfhandle(_fileno(log));
    if (raw == -1) return {};
    const auto handle = reinterpret_cast<HANDLE>(raw);
    FILE_ID_INFO id{};
    FILE_BASIC_INFO basic{};
    // Use the full 128-bit file ID (ReFS doesn't guarantee the older 64-bit index is unique).
    if (!GetFileInformationByHandleEx(handle, FileIdInfo, &id, sizeof id) ||
        !GetFileInformationByHandleEx(handle, FileBasicInfo, &basic, sizeof basic) ||
        basic.CreationTime.QuadPart <= 0) return {};
    crashlog::LogIdentity result;
    result.volume = id.VolumeSerialNumber;
    std::memcpy(result.index.data(), id.FileId.Identifier, result.index.size());
    result.created = static_cast<uint64_t>(basic.CreationTime.QuadPart);
    return result;
}

void writeLogOriginMarker(FILE* log) {
    if (g_sessionMark.empty()) return;
    if (FILE* f = _fsopen(g_sessionMark.c_str(), "wb", _SH_DENYWR)) {
        g_ownLogMarker = true;
        auto line = g_logJoined ? crashlog::originLine(g_crashLogScope, logIdentity(log)) : std::string();
        if (line.empty()) line = "VI:MP is running (no log origin available).\n";
        std::fwrite(line.data(), 1, line.size(), f);
        std::fclose(f);
    }
}

// Only the game that wrote this marker and log may add a switch intent. Do not replace the origin.
void markServerSwitchIntent() {
    if (!g_log || !g_ownLogMarker) return;
    const auto line = crashlog::switchIntentLine(logIdentity(g_log));
    if (line.empty()) return;
    if (FILE* f = _fsopen(g_sessionMark.c_str(), "ab", _SH_DENYWR)) {
        std::fwrite(line.data(), 1, line.size(), f);
        std::fclose(f);
    }
}

std::string readLogTail(FILE* f, size_t limit) {
    if (_fseeki64(f, 0, SEEK_END) != 0) return {};
    const int64_t size = _ftelli64(f);
    const int64_t bytes = std::min(size, static_cast<int64_t>(limit));
    if (bytes <= 0 || _fseeki64(f, size - bytes, SEEK_SET) != 0) return {};
    std::string text(static_cast<size_t>(bytes), '\0');
    if (std::fread(text.data(), 1, text.size(), f) != text.size()) return {};
    return text;
}

bool previousLogEndedWithSwitchRequest() {
    if (!g_prevUnclean || g_prevLog.empty() || g_prevSwitchIntent.empty()) return false;
    FILE* f = _fsopen((g_dir + g_prevLog).c_str(), "rb", _SH_DENYWR);
    if (!f) return false;
    const bool yes = crashlog::switchWasLast(g_prevSwitchIntent, logIdentity(f), [&](size_t limit) {
        return readLogTail(f, limit);
    });
    std::fclose(f);
    return yes;
}

void keepPreviousLog() {
    static bool done = false;  // once a game: the log in use is never moved
    if (done) return;
    done = true;
    const std::string base = logBase(g_logName);
    g_sessionMark = g_dir + base + "-sesion.txt";
    const auto endpoint = serverkeys::normalize(g_cfg.server);
    if (!endpoint.empty()) g_crashLogScope = filecache::hex(filecache::sha256("vimp-crash-origin-v1:" + endpoint));
    g_prevUnclean = GetFileAttributesA(g_sessionMark.c_str()) != INVALID_FILE_ATTRIBUTES;
    if (g_prevUnclean) {
        if (FILE* f = _fsopen(g_sessionMark.c_str(), "rb", _SH_DENYNO)) {
            char line[192];
            if (std::fgets(line, static_cast<int>(sizeof line), f)) g_prevLogOrigin = line;
            if (std::fgets(line, static_cast<int>(sizeof line), f)) g_prevSwitchIntent = line;
            std::fclose(f);
        }
    }
    const std::string from = g_dir + g_logName, to = g_dir + base + "-anterior.log";
    if (GetFileAttributesA(from.c_str()) != INVALID_FILE_ATTRIBUTES && MoveFileExA(from.c_str(), to.c_str(), MOVEFILE_REPLACE_EXISTING))
        g_prevLog = base + "-anterior.log";
    const std::string box = g_dir + base + "-cajanegra.log";
    if (GetFileAttributesA(box.c_str()) != INVALID_FILE_ATTRIBUTES)
        MoveFileExA(box.c_str(), (g_dir + base + "-cajanegra-anterior.log").c_str(), MOVEFILE_REPLACE_EXISTING);
}

void loadSettings() {
    g_pluginDir = datadir::ansi(datadir::folderOf(datadir::modulePath(g_self)));
    g_dir = datadir::ansi(datadir::of(g_self));
    loadInstallKey();

    char pc[64] = "player";
    DWORD n = sizeof pc;
    GetComputerNameA(pc, &n);
    g_cfg.server = iniString("server", g_cfg.server);
    g_cfg.name = iniText("name", pc);
    // Each player's own log unless log= says otherwise: two games of one folder no longer share vimp.log.
    {
        std::string who;
        for (char c : g_cfg.name)
            if (std::isalnum(static_cast<unsigned char>(c)) || c == '-' || c == '_') who += c;
        g_logName = iniString("log", who.empty() ? "vimp.log" : "vimp-" + who + ".log");
    }
    keepPreviousLog();  // before the first line opens the log anew
    g_cfg.password = iniText("password", "");
    // model = auto (our own ped's model, the default) or a key; fallback_model = what to show when a model can't be made.
    std::string model = iniString("model", "auto");
    g_cfg.sendRealModel = model == "auto" || model.empty();
    if (!g_cfg.sendRealModel) g_cfg.model = std::strtoull(model.c_str(), nullptr, 16);
    std::string fallback = iniString("fallback_model", "");
    if (!fallback.empty()) g_cfg.model = std::strtoull(fallback.c_str(), nullptr, 16);
    g_cfg.probe = iniString("probe", "0") == "1";
    g_cfg.mirror = iniString("mirror", "0") == "1";
    g_cfg.mirrorDelayMs = std::atoi(iniString("mirror_delay_ms", "1500").c_str());
    std::sscanf(iniString("mirror_offset", "2,0").c_str(), "%f,%f", &g_cfg.mirrorOffset[0], &g_cfg.mirrorOffset[1]);
    std::sscanf(iniString("mirror_vehicle_offset", "5,0").c_str(), "%f,%f", &g_cfg.mirrorVehOffset[0],
                &g_cfg.mirrorVehOffset[1]);
    g_cfg.record = iniString("record", "0") == "1";
    g_cfg.debug = iniString("debug", "0") == "1";
    {
        std::string dp = iniString("disable_phone", "1");
        g_phoneOff = dp != "0";
        g_phonePutAway = dp == "2";
        std::string pa = iniString("phone_action", "INPUT_PHONE");
        g_phoneActionOn = pa != "-1" && pa != "none" && !pa.empty();
        if (pa.rfind("0x", 0) == 0 || pa.rfind("0X", 0) == 0) g_phoneAction = static_cast<uint32_t>(std::strtoul(pa.c_str(), nullptr, 16));
        else if (!pa.empty() && std::isdigit(static_cast<unsigned char>(pa[0]))) g_phoneAction = static_cast<uint32_t>(std::strtoul(pa.c_str(), nullptr, 10));
        else if (g_phoneActionOn) g_phoneAction = joaatName(pa);
        // phone_key: keys kept from the game, comma separated (T by default; none: no key kept).
        g_phoneKeys.clear();
        std::string keys = iniString("phone_key", "T");
        for (size_t at = 0; at <= keys.size();) {
            size_t comma = keys.find(',', at);
            if (comma == std::string::npos) comma = keys.size();
            if (int vk = keyByName(keys.substr(at, comma - at))) g_phoneKeys.push_back(vk);
            at = comma + 1;
        }
    }
    g_cfg.promptDebug = iniString("prompt_debug", "0") == "1";
    g_cfg.js = iniString("js", "0") == "1";
    g_cfg.serverKeys = iniString("server_keys", "1") != "0";
    g_cfg.voice = iniString("voice", "1") != "0";
    if (int vk = keyByName(iniString("voice_key", "N"))) g_cfg.voiceKey = vk;
    g_cfg.voiceMode = voice::parseMode(iniString("voice_mode", "ptt"));
    g_cfg.voiceVolume = static_cast<float>(atof(iniString("voice_volume", "1").c_str()));
    g_cfg.micGain = static_cast<float>(atof(iniString("mic_gain", "1").c_str()));
    g_cfg.vadLevel = static_cast<float>(atof(iniString("voice_vad", "0.02").c_str()));
    g_cfg.voiceIn = iniString("voice_input_device", "");
    g_cfg.voiceOut = iniString("voice_output_device", "");
    g_cfg.voiceTestTone = iniString("voice_test_tone", "0") == "1";
    g_cfg.autotest = iniString("autotest", "0") == "1";
    g_cfg.observe = iniString("observe",
#ifdef VIMP_TEST_BUILD
                              "1"
#else
                              "0"
#endif
                              ) == "1";
    g_cfg.autotestBump = iniString("autotest_bump", "0") == "1";
    g_cfg.autotestCar = iniString("autotest_car", "0") == "1";
    g_cfg.autotestEnter = iniString("autotest_enter", "0") == "1";
    g_cfg.carTry = iniString("car_try", "last");
    g_cfg.carRayFlags = std::atoi(iniString("car_ray_flags", "2").c_str());
    g_cfg.autotestWeapon = iniString("autotest_weapon", "0") == "1";
    g_cfg.autotestTp = iniString("autotest_tp", "0") == "1";
    g_cfg.autotestSweep = iniString("autotest_sweep", "0") == "1";
    g_cfg.topCam = static_cast<float>(std::atof(iniString("top_cam", "0").c_str()));
    g_cfg.vista = iniString("vista", "0") == "1";
    if (g_cfg.vista && g_cfg.topCam <= 0) g_cfg.topCam = 28.0f;  // about 32 m of ground top to bottom (60 deg)
    g_cfg.sweepNode = iniString("sweep_node", "1") != "0";
    {
        std::string a = iniString("autotest_at", "-2283.9,-5936.5,2.9,0");
        g_cfg.autotestTeleport = a != "here" &&
            std::sscanf(a.c_str(), "%f,%f,%f,%f", &g_cfg.autotestAt[0], &g_cfg.autotestAt[1], &g_cfg.autotestAt[2], &g_cfg.autotestAt[3]) >= 3;
    }
    if (int vk = keyByName(iniString("debug_key", "F11"))) g_cfg.debugKey = vk;
    g_cfg.personalDir = iniText("personal_dir", "");  // UTF-8: see personalPath()
    g_cfg.personalPages = iniString("personal_pages", "1") != "0";
    g_cfg.theme = iniString("theme", "");
    g_cfg.carCopiesMax = std::clamp(std::atoi(iniString("car_copies_max", "256").c_str()), 1, 500);
    // Phase 1-6 sync plan: always on (see Cfg); only the limits below are read.
    g_cfg.syncScoreboard = iniString("sync_scoreboard", "0") == "1";
    g_cfg.scoreboardKey = keyByName(iniString("scoreboard_key", "F4"));
    g_cfg.logUpload = iniString("log_upload", "1") != "0";
    g_cfg.logUploadPrevious = iniString("log_upload_previous", "1") != "0";
    g_cfg.weaponDropKey = keyByName(iniString("weapon_drop_key", "none"));
    g_cfg.weaponPickupKey = keyByName(iniString("weapon_pickup_key", "E"));
    g_cfg.passengerKey = keyByName(iniString("passenger_key", "G"));
    g_cfg.mapKey = keyByName(iniString("map_key", "DOWN"));
    g_cfg.pad = iniString("pad", "");
    g_cfg.pointKey = keyByName(iniString("point_key", "B"));
    // The test bench (the mirror, the probe, the autotest...) only with dev=1 (or VIMP_DEV=1): an old vimp.ini
    // from the tests must not put a copy of us in a normal game.
    g_cfg.dev = iniString("dev",
#ifdef VIMP_TEST_BUILD
                          "1"
#else
                          "0"
#endif
                          ) == "1";
    {
        const bool traceDefault = g_cfg.dev;
        // An empty value (the launcher's "Auto") is the default too.
        const auto orDefault = [](const char* key, const char* def) {
            std::string v = iniString(key, def);
            return v.empty() ? std::string(def) : v;
        };
        const bool traceOn = orDefault("trace", traceDefault ? "1" : "0") == "1";
        trace::Options to;
        to.enabled = traceOn;
        const std::string traceBase = logBase(g_logName);
        std::string tf = iniString("trace_file", "");
        to.file = g_dir + (tf.empty() ? traceBase + ".trace.jsonl" : tf);
        to.legacyLog = iniString("trace_legacy_log", "1") != "0";
        const std::string lvl = iniString("trace_level", "info");
        if (lvl == "error")
            to.minLevel = trace::Level::Error;
        else if (lvl == "warn")
            to.minLevel = trace::Level::Warn;
        else if (lvl == "debug")
            to.minLevel = trace::Level::Debug;
        else
            to.minLevel = trace::Level::Info;
        int snapHz = std::atoi(orDefault("trace_snapshot_hz", g_cfg.debug ? "2" : "0").c_str());
        if (snapHz < 0) snapHz = g_cfg.debug ? 2 : 0;
        to.snapshotHz = snapHz;
        to.csvCompat = orDefault("trace_csv", g_cfg.vista ? "1" : "0") == "1";
        trace::configure(to, traceBase);
        trace::setServerClock(logServerTime);
        if (traceOn)
            logf("trace: %s (legacy_log %d, level %s, snapshot_hz %d, csv %d)", to.file.c_str(), (int)to.legacyLog,
                 lvl.c_str(), snapHz, (int)to.csvCompat);
    }
    if (!g_cfg.dev) {
        std::string off;
        auto drop = [&](bool& on, const char* what) { if (on) { off += std::string(" ") + what; on = false; } };
        drop(g_cfg.mirror, "mirror=1");
        drop(g_cfg.probe, "probe=1");
        drop(g_cfg.record, "record=1");
        drop(g_cfg.autotest, "autotest=1");
        drop(g_cfg.observe, "observe=1");
        drop(g_cfg.vista, "vista=1");
        drop(g_cfg.voiceTestTone, "voice_test_tone=1");
        if (g_cfg.topCam > 0) { off += " top_cam"; g_cfg.topCam = 0; }
        if (!off.empty()) logf("dev tools off: ignoring%s (set dev=1 to use them)", off.c_str());
    }
    // sync_stats=1: observe's measurements of the real players (off, gait, aim, a summary every 30 s) without dev=1 and
    // without moving us beside them: for a normal session with friends whose logs are to be read afterwards.
    if (iniString("sync_stats", "0") == "1" && !g_cfg.observe) {
        g_cfg.observe = true;
        g_cfg.observeMove = false;
    }
    g_cfg.syncLog = iniString("sync_log", "1") != "0";
    logf("sync: sync_log %d, observe %d%s", (int)g_cfg.syncLog, (int)g_cfg.observe,
         g_cfg.observe ? (g_cfg.observeMove ? " (moves us beside the remote player)" : " (sync_stats: measures only)") : "");
    logf("settings: server %s, name '%s', model 0x%016llX, delay %d ms (adaptive, up to %d ms)", g_cfg.server.c_str(),
         g_cfg.name.c_str(), static_cast<unsigned long long>(g_cfg.model), g_cfg.delayMs, g_cfg.delayMaxMs);
    // "build: vimp.asi" word for word: VI:MP's macOS app reads it as the sign that the client is up.
    logf("build: vimp.asi commit %s, built %s %s; log %s%s", VIMP_COMMIT, __DATE__, __TIME__, g_logName.c_str(),
#ifdef VIMP_TEST_BUILD
         "; test build (dev/observe default on, mirror off)"
#else
         ""
#endif
    );
    logf("options: voice %d, debug %d, dev %d", (int)g_cfg.voice, (int)g_cfg.debug, (int)g_cfg.dev);
    logf("gear options: point_key 0x%02X", g_cfg.pointKey);
}

// ---- network ------------------------------------------------------------------------------------
SOCKET g_sock = INVALID_SOCKET;
sockaddr_storage g_server{};
int g_serverLen = 0;

bool openSocket() {
    WSADATA wsa;
    if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0) { logf("WSAStartup failed"); return false; }
    std::string host = g_cfg.server, port = "7788";
    size_t colon = host.rfind(':');
    if (colon != std::string::npos && host.find(':') == colon) {  // host:port (not a bare IPv6 address)
        port = host.substr(colon + 1);
        host = host.substr(0, colon);
    }
    addrinfo hints{}, *res = nullptr;
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_DGRAM;
    if (getaddrinfo(host.c_str(), port.c_str(), &hints, &res) != 0 || !res) {
        logf("cannot resolve %s", g_cfg.server.c_str());
        return false;
    }
    std::memcpy(&g_server, res->ai_addr, res->ai_addrlen);
    g_serverLen = static_cast<int>(res->ai_addrlen);
    g_sock = socket(res->ai_family, SOCK_DGRAM, IPPROTO_UDP);
    freeaddrinfo(res);
    if (g_sock == INVALID_SOCKET) { logf("socket failed: %d", WSAGetLastError()); return false; }
    u_long nb = 1;
    ioctlsocket(g_sock, FIONBIO, &nb);
    // Without this, an ICMP "port unreachable" (server not up yet) fails later receives.
    BOOL off = FALSE;
    DWORD ret = 0;
    WSAIoctl(g_sock, _WSAIOW(IOC_VENDOR, 12) /* SIO_UDP_CONNRESET */, &off, sizeof off, nullptr, 0, &ret, nullptr,
             nullptr);
    logf("socket ready for %s", g_cfg.server.c_str());
    return true;
}

// Per second, for the "net:" line: datagrams and bytes each way.
struct NetCount { uint32_t sent = 0, got = 0; uint64_t sentBytes = 0, gotBytes = 0; } g_net;
// Since the start, for the overlays (perf.h): every datagram, the voice's and the ping thread's too.
struct Traffic {
    std::atomic<uint64_t> in{0}, inN{0}, out{0}, outN{0};
    void sent(size_t n) { out.fetch_add(n, std::memory_order_relaxed); outN.fetch_add(1, std::memory_order_relaxed); }
    void got(size_t n) { in.fetch_add(n, std::memory_order_relaxed); inN.fetch_add(1, std::memory_order_relaxed); }
} g_traffic;
std::mutex g_pingMu;                   // the ping thread sends, the game's thread reads the answers
perfstats::Pings g_pings;              // under g_pingMu
std::atomic<bool> g_morePings{false};  // an overlay shows the network: pings five times a second

// Phase 0 negotiated transport state (N1/N3/N4/N12).
uint8_t g_netWant = 0, g_netCaps = 0;
std::atomic<uint32_t> g_sessionToken{0};
wire::SessionTokens g_tokens;
wire::QuantDecoder g_quantDec;

void sendMsg(const Writer& w) {
    if (g_sock == INVALID_SOCKET) return;
    uint32_t tok = g_sessionToken.load(std::memory_order_relaxed);
    if (tok != 0 && w.b.size() >= 3 && w.b[2] != HELLO && w.b[2] != 6 /* INFO */) {
        std::vector<uint8_t> wrapped = wire::wrapToken(tok, w.b);
        ++g_net.sent;
        g_net.sentBytes += wrapped.size();
        g_traffic.sent(wrapped.size());
        sendto(g_sock, reinterpret_cast<const char*>(wrapped.data()), static_cast<int>(wrapped.size()), 0,
               reinterpret_cast<const sockaddr*>(&g_server), g_serverLen);
        return;
    }
    ++g_net.sent;
    g_net.sentBytes += w.b.size();
    g_traffic.sent(w.b.size());
    sendto(g_sock, reinterpret_cast<const char*>(w.b.data()), static_cast<int>(w.b.size()), 0,
           reinterpret_cast<const sockaddr*>(&g_server), g_serverLen);
}

// ---- state --------------------------------------------------------------------------------------

// Why another player's shot was not shown here (combatsync.h), counted per copy.
enum ShotSkip : uint8_t { SKIP_NO_COPY, SKIP_DEAD, SKIP_BAD, SKIP_TOO_SOON, SKIP_LATE, SKIP_N };
const char* const kShotSkipName[SKIP_N] = {"no copy here", "copy dead", "bad target",
                                           "under 40 ms after the last", "over 2 s late"};

// What became of another player's weapon, aim and shots on its copy here: in all, and since the last report to the
// server (the ...New fields; syncreport.h).
struct SyncCounts {
    uint32_t got = 0, shown = 0, skipped = 0, fromHand = 0;  // its SHOOT events: arrived, shown, not shown, shown from the gun hand
    uint32_t skipWhy[SKIP_N] = {};
    uint32_t gotNew = 0, shownNew = 0, skippedNew = 0;
    uint32_t outfitWant = 0, outfitHave = 0, outfitMiss = 0;  // last outfit verify (Kerosene-style 1:1)
    uint32_t shotT = 0, lastShotT = 0;                        // the shot being played and the last one shown (their player's clock)
    uint32_t aimOrders = 0, aimFailed = 0, aimEnds = 0, gunMisses = 0;
    uint32_t aimFailedNew = 0;
    bool gunMiss = false;
    uint32_t held = 0;                                        // what the copy held at the last report
    bool compared = false;
    uint64_t said = 0;                                        // the summary line last written (a sum of the counts)
};

uint64_t g_playerOccurrences = 0;  // independent of clock granularity and reused network IDs

struct Remote : anim::CopyFight {
    player_spawn::Stamp playerSpawn;
    std::optional<uint32_t> playerBaselineAt;
    SyncCounts sync;
    std::string name;
    uint64_t model = 0;
    float psTarget[2] = {}, psDir[2] = {}, psMbr = -1;  // walk_order=straight: the go-straight order now running (0 at: none)
    uint64_t psAt = 0;
    uint64_t stoodAt = 0;  // when its player's newest pose last stood (gait::tooSoonToTell)
    uint64_t brakeAt = 0;  // since when it brakes to a stop with its player (gait::brakeNow); 0: it does not
    float brakeLow = 0;    // the slowest its player went since
    float brakeTo[2] = {};  // the spot of that order
    bool brakeStood = false;  // it was told to stand instead (gait::brakeTooLate)
    uint64_t runningAt = 0;  // last ordinary running pose
    bool psStopping = false;  // the go-to toward where its player stopped is on
    uint64_t psStopAt = 0;    // since when
    bool standPending = false;
    int turnLogs = 0;  // its player stood while the copy still went to the spot
    int psGiven = 0, psKept = 0, psDead = 0;
    int psWhy[7] = {};    // why a go-straight order was given again: none before / 3 s / turned / near its end / off its line / dead / faster gait
    int psReset[3] = {};  // why the order was forgotten: its player stopped / placed / stand
    uint64_t farLogAt = 0;  // placings from far: when the last log line went, and how many since
    Ped birdOf{};  // the ped `bird` was read from
    bool bird = false, flew = false;
    uint64_t flyAt = 0;  // a bird in the air: its last order to fly on
    int farPlaced = 0;
    uint64_t delayedJumpAt = 0;  // when the jump order goes (a standing copy, or one told again)
    int stopLogs = 0;
    uint64_t turnLogAt = 0;
    uint64_t standTurnAt = 0;    // when a standing copy was last told to turn to its player's heading
    uint64_t standConvAt = 0;    // when a standing copy was last moved toward its player's pose
    settle::Settle settle;       // it walks the last of the way to where its player stands (settle.h)
    int settleLogs = 0;
    bool haveInfo = false;
    uint16_t owner = 0;
    uint8_t kind = ENTITY_PLAYER;
    std::deque<std::pair<uint32_t, Pose>> samples;  // by the time they were taken (shared clock, or ours for the mirror)
    struct Ev { uint32_t t; uint8_t kind; std::vector<uint8_t> data; };
    std::deque<Ev> events;  // played when the timeline reaches their time
    std::deque<uint32_t> teleports;  // EVENT_TELEPORT times not reached yet (teleport_mark): no way drawn across them
    blend::Offset blend;             // what is left of a late pose's step
    bool localClock = false;                          // the mirror: times are our own nowMs()
    uint64_t lastSeen = 0;
    bool left = false;
    Ped ped;
    bool spawned = false;
    uint8_t npcReaction = 0;  // latest NPC_REACT for this continuous scope, even before the copy exists
    handheld::Copy phoneCopy; // scoped to this player replica, never retained by raw handle
    Ped lipsPed{};             // lipsFrame: the copy its mouth was last set on, and whether it was set talking
    bool lipsTalking = false;
    uint64_t nextSpawnTry = 0;
    int spawnFails = 0;
    uint64_t lastTask = 0;
    bool standing = false;
    uint64_t firstSeen = 0;
    uint64_t lastReport = 0;
    int delayMs = -1;          // -1: g_cfg.delayMs (the mirror uses its own)
    uint64_t lastJump = 0;
    uint64_t runJumpAt = 0;    // moving: when its player's jump came, until it is told to jump (0: none waits)
    float runJumpLow = 0;      // ...and its player's lowest newest pose since
    bool jumpJudged = false;   // the last jump is still to be judged (the jump test line)
    float jumpZ = 0;           // the ped's height when told to jump
    float jumpX = 0, jumpY = 0;  // and where it stood
    float jumpToX = 0, jumpToY = 0, jumpToH = 0;  // a standing jump: where its player took off, and their heading
    float jumpTravel = 0;      // the farthest it got from there sideways during the jump (a jump up: ~0; the walking jump: ~0.5 m)
    bool jumpSeen = false;
    bool jumpAnim = false;
    uint64_t spawnedModel = 0;
    // Stage 2. For a vehicle, `ped` is the vehicle.
    uint16_t vehNet = 0;       // the vehicle this player is in (0: on foot), and the seat (-1 driver)
    int8_t seat = 0;
    uint64_t lastSeatTry = 0, leaving = 0;
    seatkeep::Keep keep;       // it stays in that seat (seatPed)
    nocar::Wait noCar;         // the car it sits in is not here yet (seatPed), and the ped told to stand meanwhile
    Ped noCarPed{};
    uint64_t inCarAt = 0;      // it last sat in a car
    bool hiddenNoCar = false;  // in a vehicle we have no copy of: hidden, not walking in the air (seatPed)
    // Going down: since when its player is in a ragdoll, whether the copy went down (-1 not checked), and when it got up
    // (while down: when it was last put at its pose)
    taskgate::UpCut upCut;  // a get-up of the copy's that its player does not make
    longfall::Fall longFall;  // the copy falls: kept at its player's height
    gait::Storey storey;      // its player stands on something, it under it
    gait::RunKick runKick;    // put into the running motion when it does not get going
    bool hurry = false;       // to the spot of its player, who stands (gait.h, spotPace)
    gait::SlowRun slowRun;    // it is told to run and does not go at its player's speed
    gait::WalkPace walkPace;  // more pace for a copy that walks slower than it is told (it limps)
    int walkPaceLogs = 0;
    uint64_t ragdollSince = 0, upAt = 0, bailedAt = 0;  // bailedAt: taken out of a moving car (anim::A_BAIL)
    Vehicle bailedFrom{};    // ...and that car
    tumble::Roll roll;       // while down with a player that still slides
    tumble::Glide glide;
    tumble::Sunk sunk;       // while it lies or gets up: under the ground
    anim::GetUp getUp;       // while upAt, not down any more: its get-up animation
    uint64_t downEndAt = 0;  // told again to lie down: when its time ends (0: not waiting for that)
    uint64_t downAgain = 0;  // while down: when to look whether being put at its pose stood it up
    // Falling (stance 8): -1 not checked yet, 1 the copy falls itself, 0 it is not in the air; when it was last placed
    int8_t fallTook = -1;
    uint64_t fallPlacedAt = 0;
    int8_t downTook = -1;
    uint64_t downToldAt = 0;  // when it was last told to lie down
    uint64_t weapon = 0;
    bool aiming = false;
    float aimAt[3] = {};  // where it aims (the weapon node's 21-byte form), and when that came
    uint64_t aimAtWhen = 0;
    float aimPrev[3] = {};     // the aim point before the last (for aimExtrapMs)
    uint64_t aimPrevWhen = 0;
    uint64_t aimStopAt = 0;  // the last time it was stopped out of a run to aim (turns.h, aimStops)
    float aimWalkGoal[2] = {}, aimWalkDir[2] = {};  // aim_sync: the last walk-while-aiming order
    uint64_t aimWalkAt = 0;
    int aimWalkTries = 0;      // how often it was given again to a copy that did not go yet (aim.h walkAgain)
    uint8_t aimWalkClass = 0;  // the movement class of the last walking aim order
    uint64_t aimSpotAt = 0;    // ...or the last one to the spot its player stands at (0: the last one was not), and where
    float aimSpot[2] = {};
    uint64_t weaponTried = 0;  // the weapon last put in the ped's hand
    arm::State arm;            // weaponsync.h: what its ped was given and holds (weaponsync.h), for ped armPed
    Ped armPed;
    int16_t health = 0;
    bool dead = false, haveHealth = false;
    int maxHealth = 0;  // its game's most for it, 0 not said
    int life = -1;             // which life of its player's that is (combat::Lives; -1: its game does not say)
    uint64_t lastShot = 0;
    Ped throwPed{};            // the copy that was told to throw what it holds
    uint64_t throwAt = 0;      // ... then (throwsync.h throwHolds; 0: none going)
    Ped reloadPed{};          // only the copy that accepted the reload may hold its aim
    uint64_t reloadAt = 0;     // its player's reload was played on it then (aim.h reloadHolds; 0: none going)
    int8_t reloadTook = -1;    // 400 ms on: whether its copy reloads (the log)
    int shotsLogged = 0;
    float shotAt[3] = {};      // where its last shot went and when (aimsync.h: the copy keeps its weapon up at it)
    uint64_t shotAtWhen = 0;
    aim::State aimState;       // aim_sync: the aim order its ped has, for ped aimPed
    Ped aimPed;
    uint64_t aimCheckAt = 0;   // when to look whether the gun task took
    float jumpSpeed = 0;
    float jumpRise = 0;
    int jumpRetries = 0;  // the motion state + the jump given again
    float jumpOwn = 0;    // how fast the copy itself went when it was told, for the log
    bool faceTurning = false;   // facing its aim point is turning the copy now
    bool standTurning = false;  // turning to its player's heading now
    uint64_t jumpForceAt = 0;  // standing: when the walk motion state is forced
    bool jumpLanded = false;  // its standing jump landed and it was stopped there
    uint64_t jumpLandedAt = 0;
    uint64_t jumpAnimAt = 0;          // when its jump animation was first seen
    float jumpSenderZ = 0;            // height at takeoff in the sender's coordinate frame
    bool jumpFollowing = false;  // no jump animation came, so it follows its player's height
    follow::State follow;      // walk orders and standing (follow.h)
    float prevZ = 0;
    uint64_t prevZT = 0;
    float lastErr = 0;         // for the debug panel
    int eventsPlayed = 0;
    // A remote car's copy, measured each second (driveVehicle): off its pose across the ground, its height above
    // the ground here and its pose's, and how many times it was put back at once.
    struct CarStats {
        int n = 0, snaps = 0, wheels = 0, still = 0, rotSet = 0, pushed = 0;  // frames on all wheels, left alone, rotation written, turned by a push
        int carried = 0;  // frames it was put at its pose: it did not move by itself
        double errSum = 0, errMax = 0, aglSum = 0, aglMax = 0, poseAglSum = 0, speedSum = 0;
        int spinN = 0;                        // frames its pose had a spin
        double yawSent = 0, yawShown = 0;     // how far its pose's spin turned it, and how far its copy turned (rad)
        double aheadSum = 0, behindSum = 0;   // ms its shown time was past its newest pose, and behind the present
    } car;
    uint32_t carBlendsSeen = 0;           // blend.blends at the last "car N: drawn" line
    // What the debug tools say about it (ents, the F11 panel, the marks over remote cars), logged when it changes.
    std::string state = "announced";
    uint64_t stateSince = 0, lastData = 0;
    int spawnTries = 0;
    int diagFrames = 0, starved = 0;      // frames measured this second, and those past its newest pose
    // On foot and moving, this second (drive): how far the ped is behind its pose along the motion (+ behind,
    // - ahead) and beside it, how often it was placed part of the way, and the walk animation's rate. Says whether
    // a copy that is "off" lags, runs ahead or cuts corners.
    struct MoveStats {
        int n = 0, places = 0, rateN = 0, caught = 0;
        int orders = 0, held = 0, slowOrders = 0;      // walk orders given, held back, given as it went slow
        int heldBase = -1, slowBase = -1;
        double behindSum = 0, besideSum = 0, rateSum = 0;
        int blendN = 0;
        double blendSum = 0;  // the pace held (1 walk, 2 run, 3 sprint)
    } diagMove;
    bool keptIn = false;                  // seated before its sender, left in (logged once)
    double diagErrSum = 0, diagErrMax = 0;
    float diagPrev[3] = {};               // where its ped or car was a second ago (the speed we show)
    uint64_t diagLast = 0;
    uint64_t carSince = 0, carPrevT = 0;
    float carPrevZ = 0;
    float carRideH = 0.0f;                // observed height above ground when resting on all wheels (driveVehicle)
    bool carLeanHeld = false;           // gave the springs a frame to recover
    float carPrevRoll = 0;                // last roll after correction (radians)
    float carPrevYaw = 0;                 // its copy's heading last frame (the spin's measure)
    uint64_t carContact = 0;              // since the copy settled on its wheels
    smoothride::Turn carTurn;             // its angles follow without a step (smoothride.h)
    smoothride::Body carBody;
    float carYawRate = 0;                 // filtered yaw rate of the copy between updates (rad/s)
    bool carHaveYaw = false;
    std::optional<bool> carBike;          // checked once with carBoat, empty if unknown
    uint64_t carAirSince = 0;             // car_air: off its wheels since (0: on them)
    int carBoat = -1;                     // car_air: its model is a boat (-1 not asked)
    int carAirN = 0;                      // frames its height followed its pose (for the log)
    bool carPlaced = false;
    sharedspot::Wait spotWait;           // a car: its spot is taken
    sharedspot::Passing<Entity> passing;  // what it does not touch: it was made where they are
    bool passesDue = false;              // it is being made there
    // Carried (driveVehicle): where it was last seen moving to, or put, and since when it is there.
    bool carCarried = false;
    float carSpot[2]{};
    uint64_t carSpotAt = 0;
    bool carStill = false;  // at rest at its pose: left to its own physics (driveVehicle; hysteresis)
    // Animation sync (animsync.h).
    anim::MotionNode motion;           // its NODE_MOTION (an older client sends none), as it came: getting in acts on it
    bool haveMotion = false;
    uint64_t motionAt = 0;
    // Its MOTION nodes waiting for their moment, and the one its timeline has reached, which
    // the stances act on.
    std::deque<anim::TimedMotion> motionQ;
    anim::MotionNode motionShown;
    bool haveMotionShown = false;
    // Its poses as they come (pushSample): the sender's interval (jitter.h; a person shared at 10 Hz needs more delay
    // than a player at 20 Hz), and for the "sync:" line what its stream and its events did in the last 10 s.
    jitter::Interval interval;
    struct NetStats {
        int poses = 0, gaps = 0, gapMax = 0;            // new poses; gaps that lost poses, and the longest (ms)
        int events = 0, eventsLate = 0, eventLateMax = 0, eventsDropped = 0;  // events; came after their moment was drawn; >2 s
        double eventLateSum = 0;
        int motions = 0;                                 // MOTION nodes, and how long before their moment they came (ms)
        double motionEarlySum = 0;
        int behindMin = 1 << 30, behindMax = 0;          // how far behind the shared clock it was drawn (ms)
        int frames = 0, starved = 0;                     // frames drawn, and those past its newest pose (carried forward)
    } net;
    // mirrorMeasure: where its ped was and its smoothed speed (static there, they mixed the players' peds together).
    float measXY[2] = {};
    uint64_t measT = 0, measSmoothAt = 0;
    float measSmooth = 0;
    anim::BoardState board;            // getting in and out with the animation
    bool guardBlocked = false;         // ped guard: it cannot take orders now
    int guardBlocks = 0;
    uint8_t stance = 0;                // 0 none, 1 down (knocked out), 2 ducking, 3 climbing, 4 parachute, 5 scenario, 6 ladder, 7 diving, 10 emote, 11 hands up
    uint64_t emoteOutUntil = 0;        // its animation is over, its body still easing out of it (emote.h kOutMs)
    uint32_t diveState = 0;            // stance 7: the diving motion state last given
    uint64_t diveAt = 0, diveCheckAt = 0;
    int8_t ladderTook = -1;            // -1 not checked yet, 1 the copy is on the ladder itself, 0 it is not (followed)
    uint8_t chute = 0;                 // stance 4: 1 free fall, 2 chute open
    anim::ChuteOpen chuteOpening;      // ... and whether the game opened it
    Entity chuteCanopy{};              // ... and what the copy hangs from (0: nothing)
    uint32_t scenario = 0;             // stance 5: the scenario it plays
    activity_choice::HandsUp hands;    // stance 11
    ArmsUp arms;                       // the clip that raises them (emotesync::arms)
    uint64_t stanceAt = 0, fallSince = 0, duckRenew = 0;
    int8_t climbTook = -1;  // -1 not checked yet, 1 the copy plays the climb, 0 it does not (followed)
    anim::ClimbTry climbTry;  // when its TASK_CLIMB goes out, and once more
    anim::TakeOff takeOff;    // where its player was before the climb, and the second try's spot and heading
    float climbBack[3] = {}, climbWay = 0;
    // Cover is stance 9.
    int8_t coverTook = -1;             // stance 9: -1 not checked yet, 1 the copy is in cover (task 413), 0 it is not
    uint64_t coverPutAt = 0;           // stance 9: when the copy was last put into cover
    bool coverPeek = false;            // stance 9: up with its weapon out, its player aims or fires from cover (aimsync.h)
    float duckHeadBefore = 0;  // the copy's head over it just before TASK_DUCK (0: not measured)
    uint64_t duckCheckAt = 0;  // when to see whether TASK_DUCK lowered it (0: done)
    // The crouched motion state given to the copy (0 none, else its hash), when, and the head check
    uint32_t crouchState = 0;
    int crouchBone = -2;
    int crouchWay = 0;
    bool crouchChecked = false;
    // TASK_SET_CROUCH_MOVEMENT, the game's own crouched walk (animsync.h): 0 not yet seen, 1 lowers this body's head,
    // 2 does not (the motion states below then); whether it is on, and when its head is checked.
    int crouchTask = 0;
    bool crouchTaskOn = false;
    int crouchTaskFails = 0;
    uint64_t crouchTaskCheckAt = 0, crouchTaskCheckUntil = 0;
    crouch::Verify crouchVerify;
    crouch::Keep crouchKeep;  // a crouched copy with an aim: its crouch given again and again
    crouch::Hold crouchHold;  // a crouched copy the game stood up is crouched again
    int crouchAgain = 0;      // how many times, for the log
    uint64_t crouchCheckUntil = 0;
    uint64_t crouchAt = 0, crouchCheckAt = 0;
    float crouchHeadBefore = 0;
    uint8_t prevMotion = 0;
    // Its player's fight and what its copy does of it: anim::CopyFight.
    bool meleeFacedSaid = false;       // "faces us" logged for this fight
    anim::WalksOff walksOff;           // its copy reacts to a blow while its player walks away
    anim::GuardLeft guard;             // ... and is let go of its guard afterwards
    uint64_t meleeOverAt = 0;          // its player's last frame in a fight (anim::HandOver::holds)
    anim::HandOver handOver;           // ... and slid on until it walks by itself
    float drawnHeading = 0;            // its player's heading in the pose drawn now (meleeRemote)
    uint64_t meleeHoldUntil = 0;       // this copy only faces us until then (it grabbed us)
    uint32_t meleeLeashes = 0;
    uint32_t strikeMove = 0;           // the last move its copy was told against us, and when
    uint64_t strikeAt = 0;
    uint64_t moveSlidAt = 0;
    anim::Controls controls;           // a vehicle: its driver's controls (NODE_CONTROLS)
    uint64_t controlsAt = 0;
    // Network sync (jitter.h): how far behind the shared clock it is drawn (its adaptive delay), and the news it had.
    jitter::Delay delay;
    bool stale = false;                // no news for 5 s: its copy is gone, its record kept until news comes again
    uint64_t staleSince = 0;
    // blips.h: the map blip on its copy, and the copy it is on.
    int blip = 0;
    Ped blipPed;
};

// AIRCRAFT (docs/PROTOCOL.md; its first two bytes are not read by anyone), and how far away its copies are drawn:
// vimp_aircraft_range's largest and its 50 m more.
constexpr uint8_t NODE_FLIES = 18;
constexpr uint8_t kAircraftFlies = 1;
constexpr int kAircraftDrawM = 2500;

// Our own vehicles: one we drive (or drove) gets a network id from the server and we send its pose.
struct MyVehicle {
    Vehicle veh;
    uint16_t net = 0;
    uint64_t model = 0;
    bool modelSent = false;
    uint64_t lastNear = 0;
    float prev[3] = {0, 0, 0};
    uint64_t prevT = 0, rotSaid = 0;
    uint16_t epoch = 0;   // the server's count of hand-overs (KIND_OWNER): our MOVEs of it carry it
    bool handed = false;  // the server handed it to us (it was someone else's copy)
    float prevAng[3] = {0, 0, 0};  // pitch, roll, heading at prevT: its spin is measured from them
    bool haveAng = false;
    uint64_t parkAsked = 0;  // when we told the server we leave it parked (KIND_PARK); 0: not yet
    bool deleted = false;    // a script of the server's deleted it (GONE for one of ours): goes at the next step
    uint64_t unnamedAt = 0;  // connected and still without an entity since then, or since we last claimed it again
    uint64_t fliesOf = 0;    // the model `flies` was asked of
    bool flies = false;      // a plane or a helicopter
    uint16_t fliesSaid = 0;  // the number the server was told so for (NODE_AIRCRAFT)
};
std::map<uint16_t, MyVehicle> g_myVehicles;  // by our own number for it (the CLAIM's local)
// The mirror's copy of our vehicle `local`.
uint16_t mirrorVehNet(uint16_t local) { return static_cast<uint16_t>(0xFF00 | (local & 0xFF)); }

// The mirror (mirror=1): a remote of our own, fed with our pose `mirror_delay_ms` late and moved
// aside, driven exactly as a remote player is, so the sync can be measured with one game and no server.
constexpr uint16_t kMirrorId = 0xFFFF;
struct MirrorStats {
    uint64_t since = 0;
    int n = 0, gaitMatch = 0, placed = 0;
    double errSum = 0, errMax = 0, headSum = 0;
    int shotsOut = 0, shotsIn = 0, aimFrames = 0, weaponChanges = 0;  // our shots, the mirror's played ones, frames we aimed
    int vehFrames = 0, vehMatch = 0, carN = 0;  // frames we were in a vehicle, and the mirror in its copy's same seat
    double carErrSum = 0, carErrMax = 0;
    double carRiseMax = 0;        // the most a remote's car stood above its pose before we placed it (pushed up)
    int carDriverN = 0, carDriverIn = 0;  // frames a remote car had a driver pose, and its driver sat in it here
    int aimN = 0;           // frames the remote aimed and we had its aim point
    double aimErrSum = 0;   // degrees between the copy's facing and the way to the aim point
    int lagN = 0;
    double lagSum = 0;
    double speedSum = 0, wantSpeedSum = 0;  // moving: the ped's speed against the pose's
    int gm[4][4] = {};                      // frames by the pose's gait (row) and the ped's (column): 0 still, 1 walk, 2 run, 3 sprint
    int gs[4][4] = {};                      // the same with the ped's gait from its speed (IS_PED_RUNNING and co. say "still" for a tasked ped)
    int gaitSpeedMatch = 0;
} g_mstats, g_mtotal;

// "walk: 80% walk 15% run | run: ..." for the rows the run had.
std::string gaitMatrix(const MirrorStats& m, const MirrorStats* base = nullptr, bool bySpeed = false) {
    static const char* nm[4] = {"still", "walk", "run", "sprint"};
    std::string out;
    for (int w = 0; w < 4; ++w) {
        int row[4], tot = 0;
        for (int g = 0; g < 4; ++g) tot += row[g] = bySpeed ? m.gs[w][g] - (base ? base->gs[w][g] : 0) : m.gm[w][g] - (base ? base->gm[w][g] : 0);
        if (tot < 10) continue;
        char b[120];
        snprintf(b, sizeof b, "%s%s %d: %d/%d/%d/%d%%", out.empty() ? "" : " | ", nm[w], tot, row[0] * 100 / tot, row[1] * 100 / tot,
                 row[2] * 100 / tot, row[3] * 100 / tot);
        out += b;
    }
    return out.empty() ? "-" : out;
}  // g_mtotal: never reset (autotest parts)

int g_myId = -1;
globalblips::State g_globalBlipPositions;
bool g_srvGlobalBlips = false;
uint32_t g_globalBlipsSent = 0, g_globalBlipsReceived = 0, g_globalBlipsApplied = 0, g_globalBlipsErrors = 0;
uint64_t g_globalBlipsLogAt = 0;
// When the server last sent us something of the game (a welcome, a snapshot, a player's details).
uint64_t g_lastFromServer = 0;
// The connection-lost box (netlost.h): when the server last sent anything at all (a pong too), whether it ever let us
// in since we started (or since we last left), and the countdown.
uint64_t g_lastHeard = 0;
bool g_everJoined = false;
netlost::Watch g_lost;
bool g_leftByChoice = false;  // the player left the server (the pause menu's Disconnect); g_lost.dropped is set too
uint64_t g_lostAt = 0;  // when we left at the end of the countdown (the box stays a while)
std::atomic<bool> g_keepAlive{true};
std::string g_refused;
std::string g_connecting;  // what the server's scripts show while they decide about us (CONNECTING)
joincard::Card g_card;      // the form they show meanwhile (presentCard; cardStep)
uint32_t g_cardShown = 0;   // the card on the screen, 0 none
bool g_cardAnswered = false;  // its answer is on its way
std::map<uint16_t, Remote> g_remotes;
uint64_t g_lastHello = 0, g_lastPose = 0, g_lastPong = 0;
syncrates::Pace g_posePace;  // when our next pose goes: every g_poseEvery ms or so, a whole number of frames apart
// The server may set both with replicated convars (setr in its server.cfg), so its players need not touch vimp.ini:
//   vimp_sync_hz, vimp_npc_rate, vimp_traffic_hz, vimp_aim_hz, vimp_controls_hz, vimp_motion_hz: how many times a
//                          second each kind goes (syncrates.h, g_rates). Our pose is fixed at 30 a second (33 ms;
//                          since 0.3.3, 20 before): vimp_pose_hz is no longer read.
//   vimp_delay_ms 30..400: the least interpolation delay while on that server.
// Read once a second (applyServerSync); back to 30 a second and our own delay when the server sets none.
int g_poseMs = 33;               // that interval rounded, for the delay (jitter.h)
double g_poseEvery = 1000.0 / 30;  // and exact: 128 Hz is 7.8125 ms, not 8 (125 Hz)
// Our pose goes 30 times a second, near or far, on foot or driving (syncrates.h; the near rate of 0.3.3-beta.3, 30
// a second on foot near another player, is gone: 30 is the rate everywhere, and 60 measured no better for twice the
// upload, docs/NETBENCH.md). The server passes all of them on to whoever is within 50 m and fewer to whoever is
// farther (distance rates, vehicles too), so the far ones cost no more.
// What the server says each kind of sync data goes at (syncrates.h: vimp_sync_hz, vimp_pose_hz, vimp_npc_rate...).
syncrates::Rates g_rates = syncrates::read([](const char*) { return std::string(); });
int g_iniDelayMs = -1;    // our own delay, kept while a server's vimp_delay_ms is in force
uint64_t g_syncReadAt = 0;
// This start's session number, in HELLO and repeated in WELCOME: a new one each time we start over (our reliable
// lanes begin again), so the server opens a new session, and a WELCOME of an earlier start is not taken.
uint64_t g_session = 0;
uint64_t newSession() {
    LARGE_INTEGER c;
    QueryPerformanceCounter(&c);
    uint64_t h = static_cast<uint64_t>(c.QuadPart) ^ (static_cast<uint64_t>(GetCurrentProcessId()) << 32) ^ GetTickCount64();
    h ^= h >> 33;
    h *= 0xFF51AFD7ED558CCDull;
    h ^= h >> 33;
    return h ? h : 1;
}
uint32_t g_seq = 0;
standin::Keeper g_standIn;  // says our last poses while the game stands still (standin.h)
RelSend g_relSend;
RelRecv g_relRecv;
ClockSync g_clock;
uint64_t g_sentModel = 0;   // the model our appearance node last said (0: say it again)
uint64_t g_heldItem = 0;    // what our WEAPON node says we hold (its item hash, 0 none): gearsync.h reads it
NodeVersions g_nodeVersions;
// A vehicle's CONTROLS node has its own count: after a hand-over the new driver's has to be newer than the last
// driver's, and g_nodeVersions counts only our own.
std::map<uint16_t, uint16_t> g_controlsVersion;
int32_t g_sentVeh = -1;            // the VEHICLE node last sent: net << 8 | seat (-1: send again)
uint64_t g_sentWeapon = ~0ull;     // weapon | aiming << 63
aim::OwnAim g_ownAim;              // our aim flag as it is sent
struct OwnShots { uint32_t sent = 0, sentNew = 0, capped = 0; } g_ownShots;  // our SHOOT events (syncreport.h)
int g_myMaxHealth = 0;  // the most our ped can have, as last read (0: not yet)
int32_t g_sentHealth = INT32_MIN;  // health | dead << 16 | life << 17
uint64_t g_lastHealthSent = 0, g_lastShotSent = 0;
uint8_t g_lastLocalFlags = 0;
// Our buttons, read every frame (inputFrame): a crouch tap lasts ~30 ms, shorter than a pose's interval.
int g_duckTaps = 0;           // crouch button taps since the last pose
bool g_sprintHeld = false;    // the sprint button, this frame
bool g_duckOnByInput = false; // the crouch button says crouched (duckWatch)
float g_mySpeed = 0;          // our ped's speed, this frame
// Our last poses sent (time, position), newest last: the velocity is taken over at least VEL_SPAN_MS, not only since
// the last pose. At 128 Hz a pose is 7.8 ms after the last; 1 ms of rounding on the clock was 13 % of the speed.
struct SentAt { uint64_t t; float pos[3]; };
constexpr uint64_t VEL_SPAN_MS = 30;
SentAt g_sentPos[16];
size_t g_sentPosN = 0;

// Milliseconds on GetTickCount64's scale, from the performance counter. GetTickCount64 moves in steps of 15.6 ms:
// our poses were stamped up to 15 ms off, their velocity (metres over those steps) was up to 30 % off at 20 Hz, a
// pose went every 62 ms instead of 50 (the next step past 50), and remotes were drawn at times that stood still one
// frame and jumped two the next (a car at 30 m/s: 0.5 m at once). The counter is exact to a microsecond.
uint64_t nowMs() {
    static const int64_t freq = [] { LARGE_INTEGER f; QueryPerformanceFrequency(&f); return f.QuadPart > 0 ? f.QuadPart : 1; }();
    static const int64_t base = [] { LARGE_INTEGER c; QueryPerformanceCounter(&c); return c.QuadPart; }();
    static const uint64_t tick0 = GetTickCount64();
    LARGE_INTEGER c;
    QueryPerformanceCounter(&c);
    int64_t d = c.QuadPart - base;
    if (d < 0) d = 0;
    return tick0 + static_cast<uint64_t>(d / freq) * 1000 + static_cast<uint64_t>((d % freq) * 1000 / freq);
}
// The shared clock as we draw and stamp with it (jitter.h ClockSlew: g_clock's estimate, reached a little at a time).
jitter::ClockSlew g_shownClock;
uint32_t sharedNow(uint64_t now) { return g_shownClock.have ? g_shownClock.serverNow(now) : g_clock.serverNow(now); }
// How late each sender's newest poses come, by the player whose game drives the entity (its car shares it).
std::map<uint16_t, jitter::Lateness> g_lateness;
// How long after the pass before this one began (ms): poses read after a pause of ours waited for us (delayStallMs).
uint64_t g_passGap = 0;
jitter::Params jitterParams() {
    jitter::Params k;
    k.minMs = g_cfg.delayMs;
    k.maxMs = std::max(g_cfg.delayMs, g_cfg.delayMaxMs);
    k.stallMs = g_cfg.delayStallMs;
    k.intervalMs = g_poseMs;  // ours; delayStep uses each sender's own (senderIntervalMs)
    return k;
}

int convarInt(const char* name, int lo, int hi) {
    std::string v = scripts::serverConvar(name);
    if (v.empty()) return -1;
    char* end = nullptr;
    long n = std::strtol(v.c_str(), &end, 10);
    if (end == v.c_str()) return -1;
    return static_cast<int>(std::max<long>(lo, std::min<long>(hi, n)));
}

// The parts of our own interface this server turned off (serverui.h: setr vimp_builtin_ui / vimp_ui_*), read with
// the values above; nothing off once we leave (the convars go with the server).
serverui::Off g_srvUi;
uint8_t g_gamePacksOff = 0;
void applyServerUi() {
    uint8_t packs = 0;
    for (int p = 0; p < gamehud::kPackCount; ++p)
        if (serverui::says(scripts::serverConvar(gamehud::kPackConvar[p])) == 0) packs |= static_cast<uint8_t>(1u << p);
    g_gamePacksOff = packs;
    serverui::Off o = serverui::read([](const char* name) { return scripts::serverConvar(name); });
    if (o == g_srvUi) return;
    if (o.any()) logf("ui: off on this server: %s (resources it does not run, or its vimp_builtin_ui / vimp_ui_* convars)", o.list().c_str());
    else logf("ui: every part of the interface is back (no server turns one off)");
    g_srvUi = o;
}

// Parses a server.cfg boolean convar (on/1/true/yes -> 1, off/0/false/no -> 0, unset/other -> -1).
int parseConvarBool(const std::string& raw) {
    size_t a = 0, b = raw.size();
    while (a < b && (raw[a] == ' ' || raw[a] == '\t' || raw[a] == '\r' || raw[a] == '\n')) ++a;
    while (b > a && (raw[b - 1] == ' ' || raw[b - 1] == '\t' || raw[b - 1] == '\r' || raw[b - 1] == '\n')) --b;
    if (a == b) return -1;
    std::string s = raw.substr(a, b - a);
    for (char& ch : s)
        if (ch >= 'A' && ch <= 'Z') ch = static_cast<char>(ch - 'A' + 'a');
    if (s == "on" || s == "1" || s == "true" || s == "yes") return 1;
    if (s == "off" || s == "0" || s == "false" || s == "no") return 0;
    return -1;
}

// A yes/no setting the server may hold (replicated convar `name`), else our own (kept in `ini`, -1 while the server's is
// not in force).
bool serverBool(const char* name, bool& value, int& ini) {
    int parsed = parseConvarBool(scripts::serverConvar(name));
    if (parsed >= 0) {
        if (ini < 0) ini = value ? 1 : 0;
        bool want = parsed != 0;
        if (value != want) {
            logf("sync: %s %s (server's; without it %s)", name, want ? "on" : "off", ini ? "on" : "off");
            value = want;
            return true;
        }
    } else if (ini >= 0) {
        bool prev = ini != 0;
        ini = -1;
        if (value != prev) {
            logf("sync: %s back to %s", name, prev ? "on" : "off");
            value = prev;
            return true;
        }
    }
    return false;
}

void serverInt(const char* name, int lo, int hi, int& value, int& ini) {
    int parsed = convarInt(name, lo, hi);
    if (parsed >= lo) {
        if (ini < 0) ini = value;
        if (value != parsed) {
            logf("sync: %s %d (server's; without it %d)", name, parsed, ini);
            value = parsed;
        }
    } else if (ini >= 0) {
        if (value != ini) {
            logf("sync: %s back to %d", name, ini);
            value = ini;
        }
        ini = -1;
    }
}

void serverFloat(const char* name, float lo, float hi, float& value, float& ini) {
    std::string raw = scripts::serverConvar(name);
    if (!raw.empty()) {
        char* end = nullptr;
        float parsed = std::strtof(raw.c_str(), &end);
        if (end != raw.c_str() && std::isfinite(parsed)) {
            parsed = std::max(lo, std::min(hi, parsed));
            if (ini < 0.0f) ini = value;
            if (std::fabs(value - parsed) > 0.01f) {
                logf("sync: %s %.1f (server's; without it %.1f)", name, parsed, ini);
                value = parsed;
            }
            return;
        }
    }
    if (ini >= 0.0f) {
        if (std::fabs(value - ini) > 0.01f) {
            logf("sync: %s back to %.1f", name, ini);
            value = ini;
        }
        ini = -1.0f;
    }
}

// vimp_npc_dense, vimp_traffic_dense: 0 (none) to 100 (the game's usual number). own: the server said it and shares none
// (vimp_worldsync off), so our game makes its own. A server before it says only `old`, 0 to 1, for a shared world.
void serverDense(const char* name, const char* old, float& value, float& ini, bool& own) {
    const std::string raw = scripts::serverConvar(name);
    char* end = nullptr;
    const float parsed = std::strtof(raw.c_str(), &end);
    const bool said = !raw.empty() && end != raw.c_str() && std::isfinite(parsed);
    own = said && scripts::serverConvar("vimp_worldsync") == "off";
    if (!said) {
        serverFloat(old, 0.0f, 1.0f, value, ini);
        return;
    }
    const float share = std::max(0.0f, std::min(100.0f, parsed)) / 100.0f;
    if (ini < 0.0f) ini = value;
    if (value != share) {
        logf("sync: %s %g of 100 (server's)", name, share * 100.0f);
        value = share;
    }
}

// Our own values while a server's replicated sync/net convars are in force (-1: none).
struct ServerSyncIni {
    int delayMaxMs = -1, maxDgramBytes = -1, npcOutfitRef = -1, outfitRef = -1;
    float trafficRadius = -1.0f;
    float npcDensity = -1.0f, trafficDensity = -1.0f;
    int errorBlendMs = -1, pedRunOnMs = -1, carPredictMs = -1;
    int syncScoreboard = -1;
} g_srvIni;

// TASK_GO_STRAIGHT_TO_COORD as the game reads it (rp-beta6 probe 7, from the exe: handler 0x44C5BE0 copies argument
// cells 2-11 byte for byte into an 80-byte C struct and calls 0x44E7260). The struct is packed by 4 bytes:
//   +0x00 target x, y, z, w   +0x10 f32 speed (move blend ratio)   +0x14 i32 timeout ms (-1 none)
//   +0x18 u8 flag             +0x1C f32 slide distance             +0x20 f32 final heading (40000 = none)
//   +0x24 16-byte entity to face (zero: none)                     +0x40 x, y, z, w to face (all zero: use +0x20)
void goStraightCells(Entity ped, float x, float y, float z, float speed, int32_t timeoutMs, float slide, float heading) {
    uint8_t s[80] = {};
    std::memcpy(s + 0x00, &x, 4);
    std::memcpy(s + 0x04, &y, 4);
    std::memcpy(s + 0x08, &z, 4);
    std::memcpy(s + 0x10, &speed, 4);
    std::memcpy(s + 0x14, &timeoutMs, 4);
    std::memcpy(s + 0x1C, &slide, 4);
    std::memcpy(s + 0x20, &heading, 4);
    uint64_t c[10];
    std::memcpy(c, s, sizeof c);
    gta::invoke<void>(0xB0E190742894A84Bull, ped, c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7], c[8], c[9]);
}

void voiceFollowResources();  // below, with the voice
void applyServerSync(uint64_t now) {
    if (now < g_syncReadAt) return;
    g_syncReadAt = now + 1000;
    applyServerUi();
    voiceFollowResources();
    syncrates::Rates rates = syncrates::read([](const char* name) { return scripts::serverConvar(name); });
    if (rates != g_rates) {
        std::string set = syncrates::list(rates);
        logf("sync: rates a second from the server: %s", set.empty() ? "none (the defaults)" : set.c_str());
        g_rates = rates;
    }
    int hz = g_rates.hz[syncrates::kPose];
    double every = g_rates.everyMs(syncrates::kPose);
    if (every != g_poseEvery) {
        logf("sync: poses %d a second, every %.1f ms (%s; at most one a frame)", hz, every,
             g_rates.server[syncrates::kPose] ? "the server's" : "default");
        g_poseEvery = every;
        g_poseMs = std::max(1, static_cast<int>(every + 0.5));
    }
    int d = convarInt("vimp_delay_ms", 30, 400);
    if (d > 0) {
        if (g_iniDelayMs < 0) g_iniDelayMs = g_cfg.delayMs;
        if (g_cfg.delayMs != d) {
            logf("sync: delay %d ms (server's vimp_delay_ms; without it %d)", d, g_iniDelayMs);
            g_cfg.delayMs = d;
            g_cfg.delayMaxMs = std::max(g_cfg.delayMaxMs, d);
        }
    } else if (g_iniDelayMs >= 0) {
        logf("sync: delay back to %d ms", g_iniDelayMs);
        g_cfg.delayMs = g_iniDelayMs;
        g_iniDelayMs = -1;
    }
    // How many of the game's own people and cars, shared or not (population.h).
    serverDense("vimp_npc_dense", "vimp_npc_density", g_cfg.npcDensity, g_srvIni.npcDensity, g_cfg.npcOwn);
    serverDense("vimp_traffic_dense", "vimp_traffic_density", g_cfg.trafficDensity, g_srvIni.trafficDensity, g_cfg.trafficOwn);
    // Phase 0 (client-side transport tuning from server.cfg).
    serverInt("vimp_delay_max_ms", 100, 2000, g_cfg.delayMaxMs, g_srvIni.delayMaxMs);
    g_cfg.delayMaxMs = std::max(g_cfg.delayMaxMs, g_cfg.delayMs);
    serverInt("vimp_max_dgram_bytes", 512, 1200, g_cfg.maxDgramBytes, g_srvIni.maxDgramBytes);
    g_relSend.rtoMode = true;  // N2: always on (adaptive RTO, fast retransmit)
    g_relSend.fastRetransmit = true;
    // Phases 1-6 sync plan: tuning a server may send (the features themselves are always on).
    serverInt("vimp_npc_outfit_ref", 0, 2, g_cfg.npcOutfitRef, g_srvIni.npcOutfitRef);
    serverInt("vimp_player_outfit_ref", 0, 2, g_cfg.outfitRef, g_srvIni.outfitRef);
    serverInt("vimp_error_blend_ms", 0, 1000, g_cfg.errorBlendMs, g_srvIni.errorBlendMs);
    serverInt("vimp_ped_run_on_ms", 0, 250, g_cfg.pedRunOnMs, g_srvIni.pedRunOnMs);
    serverInt("vimp_car_predict_ms", 0, 500, g_cfg.carPredictMs, g_srvIni.carPredictMs);
    serverFloat("vimp_traffic_radius", 40.0f, 300.0f, g_cfg.trafficRadius, g_srvIni.trafficRadius);
    serverBool("vimp_sync_scoreboard", g_cfg.syncScoreboard, g_srvIni.syncScoreboard);
}

bool logServerTime(uint32_t& ms) {
    if (!g_clock.have) return false;
    ms = g_clock.serverNow(nowMs());
    return true;
}

bool badModel(uint64_t m);
void deletePed(Remote& rm);

// VEHICLE, WEAPON and HEALTH nodes (stage 2), for a remote or the mirror. false: not one of these.
uint32_t renderTime(const Remote& rm, uint64_t now);

bool applyNode(Remote& rm, uint8_t node, const std::vector<uint8_t>& d) {
    if (node == NODE_VEHICLE && d.size() >= 3) {
        uint16_t net;
        std::memcpy(&net, d.data(), 2);
        int8_t seat = static_cast<int8_t>(d[2]);
        if (net != rm.vehNet || seat != rm.seat)
            logf("%s: %s", rm.name.c_str(), net ? ("in vehicle " + std::to_string(net) + ", seat " + std::to_string(seat)).c_str() : "on foot");
        rm.vehNet = net;
        rm.seat = seat;
        rm.lastSeatTry = 0;
        return true;
    }
    if (node == NODE_WEAPON && d.size() >= 8) {
        uint64_t weapon;
        std::memcpy(&weapon, d.data(), 8);
        const bool aiming = d.size() > 8 && (d[8] & 1);
        const bool continuing = rm.aiming && aiming && rm.weapon == weapon;
        if (!continuing) rm.aimPrevWhen = 0;
        if (rm.weapon != weapon) rm.aimAtWhen = 0;
        rm.weapon = weapon;
        rm.aiming = aiming;
        if (aiming && d.size() >= 21) {
            if (continuing && rm.aimAtWhen) {
                std::memcpy(rm.aimPrev, rm.aimAt, 12);
                rm.aimPrevWhen = rm.aimAtWhen;
            }
            std::memcpy(rm.aimAt, d.data() + 9, 12);
            rm.aimAtWhen = nowMs();
        }
        return true;
    }
    if (node == anim::NODE_MOTION) {
        anim::MotionNode m;
        if (anim::readMotion(d, m)) {
            bool special = m.motion >= anim::M_JUMP || (rm.haveMotion && rm.motion.motion >= anim::M_JUMP);
            if (!rm.haveMotion || m.bits != rm.motion.bits || m.enterNet != rm.motion.enterNet || (special && m.motion != rm.motion.motion))
                logf("%s: motion %s%s%s%s", rm.name.c_str(), anim::motionName(m.motion), (m.bits & anim::MB_DUCK) ? " ducking" : "",
                     (m.bits & anim::MB_LADDER) ? " on a ladder" : (m.bits & anim::MB_UNDER) ? " under water" : "",
                     (m.bits & anim::MB_ENTERING) ? (" getting into vehicle " + std::to_string(m.enterNet) + " seat " +
                                                     std::to_string(m.enterSeat)).c_str() : "");
            uint64_t came = nowMs();
            rm.motion = m;
            rm.haveMotion = true;
            rm.motionAt = came;
            // The stances play it when the timeline gets to it (motionStep, at the top of drive()).
            uint32_t t = anim::motionTime(m, !rm.samples.empty(), rm.samples.empty() ? 0 : rm.samples.back().first, sharedNow(came));
            rm.motionQ.push_back({t, came, m});
            while (rm.motionQ.size() > 16) {  // not driven (no copy yet): only the newest matter
                rm.motionShown = rm.motionQ.front().m;
                rm.haveMotionShown = true;
                rm.motionQ.pop_front();
            }
            ++rm.net.motions;
            if (!rm.localClock) rm.net.motionEarlySum += tdiff(t, renderTime(rm, came));
        }
        return true;
    }
    if (node == anim::NODE_CONTROLS) {
        if (anim::readControls(d, rm.controls)) rm.controlsAt = nowMs();
        return true;
    }
    if (node == NODE_HEALTH && d.size() >= 3) {
        // A worker born before a respawn must not publish a ped at the old life's position.
        if (rm.kind == ENTITY_PLAYER && rm.haveHealth && rm.dead && d[2] == 0) {
            rm.playerSpawn.revived();
            rm.nextSpawnTry = 0;
        }
        std::memcpy(&rm.health, d.data(), 2);
        rm.dead = d[2] != 0;
        rm.life = combat::lifeSaid(d, combat::kHealthLifeAt);
        rm.maxHealth = combat::maxSaid(d);
        rm.haveHealth = true;
        return true;
    }
    return false;
}

// Adds a pose taken at `t`, in time order whatever order it arrived in (proto/src/timeline.rs).
// true: it was new (not a repeat, not older than all we keep).
bool pushSample(Remote& rm, uint32_t t, const Pose& p, size_t cap) {
    rm.lastData = nowMs();
    auto it = rm.samples.end();
    while (it != rm.samples.begin() && tdiff(std::prev(it)->first, t) > 0) --it;
    if (it != rm.samples.begin() && std::prev(it)->first == t) return false;  // a repeat
    if (it == rm.samples.begin() && rm.samples.size() >= cap) return false;  // older than all we keep
    // A pose newer than all we have: the gap since the one before is the sender's interval (jitter::Interval), or
    // poses lost on the way (the "sync:" line).
    if (it == rm.samples.end() && !rm.samples.empty()) {
        int32_t gap = tdiff(t, rm.samples.back().first);
        if (rm.interval.add(gap)) {
            ++rm.net.gaps;
            if (gap > rm.net.gapMax) rm.net.gapMax = gap;
        }
    }
    ++rm.net.poses;
    rm.samples.insert(it, {t, p});
    while (rm.samples.size() > cap) rm.samples.pop_front();
    return true;
}

// The blob being put together (scripts: resource files, events, state).
std::vector<uint8_t> g_blob;
uint8_t g_blobKind = 0;

// A blob to the server in pieces of at most kMaxData bytes (proto/src/blob.rs, split).
void sendBlob(uint8_t kind, const std::vector<uint8_t>& body) {
    size_t off = 0;
    do {
        size_t n = std::min(kMaxData, body.size() - off);
        Item it;
        it.kind = ITEM_BLOB;
        it.blobKind = kind;
        it.more = off + n < body.size() ? 1 : 0;
        it.data.assign(body.begin() + off, body.begin() + off + n);
        g_relSend.push(it);
        off += n;
    } while (off < body.size());
}
namespace ui {
void onChat(const std::vector<uint8_t>& body);
void onRoster(const std::vector<uint8_t>& body);  // KIND_PLAYERS (roster.h)
void rosterReset();
extern bool g_typing, g_menuOpen, g_consoleOpen;  // who has the keyboard (ui.h); animsync.h reads them
}


// ---- vehicles the server hands over, and seats it checks (proto/src/blob.rs KIND_OWNER, KIND_SEAT) ------------
// With a server that answers HELLO_VEHICLES, the server decides whose game drives each vehicle: whoever sits at the
// wheel, else the nearest player. When it hands one to us, the copy we drew from the network becomes ours to simulate
// and report (its MOVEs carry the epoch); when it hands one of ours to someone else, our car becomes a copy moved by
// the network. Before getting into a vehicle of the network we ask for the seat; a refusal stops us getting in.
bool g_srvVehicles = false;  // the server answered HELLO_VEHICLES
bool g_srvParks = false;     // ... and said it takes KIND_PARK (a car we leave behind stays, kept by it)
bool g_srvPushes = false;    // ... and said it takes KIND_PUSH (a car no one drives is ours while we push it)
bool g_srvRams = false;      // ... also from farther off, when our car is about to hit it (VEHICLES_RAM)
bool g_srvVehDoors = false;  // the server answered HELLO_VEH_DOORS: doors we open or shut on a copy go to its owner
bool g_srvVehHits = false;   // the server answered HELLO_VEH_HITS: windows and tyres we break on a copy go to its owner
struct VehInfo {
    uint16_t owner = 0, epoch = 0;   // owner 0: the server keeps it, still
    std::map<int8_t, uint16_t> seats;  // seat -> player
};
std::map<uint16_t, VehInfo> g_vehInfo;
std::unordered_map<uint16_t, uint16_t> g_netOwner;
struct SeatAsk {
    uint16_t net = 0;
    int8_t seat = 0;
    uint64_t at = 0;
    bool refused = false;      // to act on in the next frame (we need our ped)
    uint64_t refusedAt = 0;
    bool jack = false;         // asked to take it from the player in it
    bool taken = false;        // refused because another player has it
    uint64_t insteadAt = 0;    // ...and we were sent to another seat then
} g_seatAsk;
// We pull another player's copy out of a seat. Until `until` its VEHICLE node may still name that seat
// (its game is getting it out): its copy is not put back in.
struct JackHold { uint16_t net = 0; int8_t seat = 0; uint16_t victim = 0; uint64_t until = 0; } g_jackHold;
// The jack guard's old way (a free seat) for this vehicle and seat until then: the server refused our jack.
struct JackRefused { Vehicle veh; int seat = -3; uint64_t until = 0; } g_jackRefused;
// Another player took our seat (KIND_SEAT, SEAT_JACKED): our ped gets out in the next frame.
struct Jacked { uint16_t net = 0; int8_t seat = 0; uint16_t by = 0; bool due = false; uint64_t at = 0; } g_jacked;
// The last time our own code stopped us getting into a car (seatStep on a refusal, the jack guard): for the line
// "seat: enter cancelled ..." to say who did it.
const char* g_enterStopBy = nullptr;
uint64_t g_enterStopAt = 0;
void noteEnterStop(const char* by) {
    g_enterStopBy = by;
    g_enterStopAt = nowMs();
}
// A car's doors, read and opened, guarded (these natives are untried in this build).
bool guardedLockStatus(Vehicle v, int& out) {
    __try {
        out = gta::invoke<int>(0xB0DB962C379802EBull, v);  // GET_VEHICLE_DOOR_LOCK_STATUS
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
// Beta 4b: getting into a car (our own /car one too, alone in the world) was cancelled 3 times in 4 and the ped hopped
// back; the game's own way when a car's doors are locked. Every car we make or copy is opened for everyone.
bool guardedUnlock(Vehicle v) {
    __try {
        gta::invoke<void>(0xF8A2AA2669087595ull, v, 1);       // SET_VEHICLE_DOORS_LOCKED, 1: unlocked
        gta::invoke<void>(0x56B70723DC7E6882ull, v, FALSE);   // SET_VEHICLE_DOORS_LOCKED_FOR_ALL_PLAYERS
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
void openDoors(Vehicle v, const char* what) {
    int before = -1;
    bool read = guardedLockStatus(v, before);
    if (!guardedUnlock(v)) {
        logf("%s: opening its doors failed (guarded)", what);
        return;
    }
    int after = -1;
    guardedLockStatus(v, after);
    logf("%s: doors lock status %d%s -> %d (1: unlocked)", what, before, read ? "" : " (not read)", after);
}
uint16_t g_nextLocal = 1;
// Our vehicles of the session before (we joined again: a new id). The server may still hold each under its old
// entity (kept, or handed to someone near). We ask for it back before claiming our car anew, or everyone would see
// two: old entity -> our local number, and when we started waiting (after RECLAIM_MS a CLAIM, as before).
uint32_t renderTime(const Remote& rm, uint64_t now);
bool poseAt(const Remote& rm, uint32_t t, Pose& out);

struct Reclaim {
    uint16_t local = 0;
    uint64_t since = 0;
};
std::map<uint16_t, Reclaim> g_reclaim;
constexpr uint64_t RECLAIM_MS = 4000;

void claimAnew(uint16_t local) {
    Item c;
    c.kind = ITEM_CLAIM;
    c.local = local;
    c.entityKind = ENTITY_VEHICLE;
    g_relSend.push(c);
}

void askWheel(uint16_t net) {
    std::vector<uint8_t> body{static_cast<uint8_t>(net & 0xFF), static_cast<uint8_t>(net >> 8), static_cast<uint8_t>(-1), 1};
    sendBlob(12, body);  // KIND_SEAT_REQUEST: the wheel, taking the car
}

// A car of ours the server has given no entity: it refuses a claim past the player's limit without a word, and nobody
// asked again, so its driver rode along the road on nothing for everyone else (a motorbike on Staging, 2026-12-26: over
// a minute). Asked again every 3 s.
void claimAgain(uint16_t local, MyVehicle& mv, uint64_t now) {
    if (mv.net) {
        mv.unnamedAt = 0;
        return;
    }
    for (auto& [net, r] : g_reclaim)
        if (r.local == local) return;  // asked back under its old entity: reclaimStep's
    if (!mv.unnamedAt) mv.unnamedAt = now;
    if (now - mv.unnamedAt < 3000) return;
    mv.unnamedAt = now;
    logf("our vehicle %u: the server gave it no entity in 3 s, the others do not see it: claimed again", local);
    claimAnew(local);
}

// Entities that never came back (an older server, or it was removed): claimed anew.
void reclaimStep(uint64_t now) {
    for (auto it = g_reclaim.begin(); it != g_reclaim.end();) {
        if (now - it->second.since < RECLAIM_MS) {
            ++it;
            continue;
        }
        if (g_myVehicles.count(it->second.local)) {
            logf("our vehicle %u: entity %u did not come back in %llu ms: claimed anew", it->second.local, it->first,
                 (unsigned long long)RECLAIM_MS);
            claimAnew(it->second.local);
        }
        it = g_reclaim.erase(it);
    }
}

const char* ownerReason(uint8_t r) {
    switch (r) {
    case 1: return "its new driver";
    case 2: return "its driver got out: the nearest";
    case 3: return "its owner left";
    case 4: return "the last one sent no pose of it";
    case 5: return "its owner left it parked";
    case 6: return "another player is near it and its owner is far";
    case 7: return "a player pushes it";
    case 8: return "a player aims at it";
    default: return "as it is";
    }
}

std::string vehInfoText(uint16_t net) {
    auto f = g_vehInfo.find(net);
    if (f == g_vehInfo.end()) return g_srvVehicles ? "owner ?" : "owner fixed (older server)";
    std::string t = "owner " + (f->second.owner ? "#" + std::to_string(f->second.owner) : std::string("server")) +
                    " epoch " + std::to_string(f->second.epoch);
    for (auto& [seat, p] : f->second.seats) t += " | seat " + std::to_string(seat) + ": #" + std::to_string(p);
    return t;
}

void setState(uint16_t id, Remote& rm, const std::string& st, uint64_t now);
Vehicle vehicleFor(uint16_t net);

// Only unfulfilled local grants are queued; OWNER/GONE and a new session invalidate them.
std::map<uint16_t, uint16_t> g_deferredVehicleGrants;

bool readyVehicleCopy(const Remote& rm) {
    return rm.kind == ENTITY_VEHICLE && !rm.left && !rm.stale && rm.spawned && rm.carPlaced &&
           entity_view::exists(rm.ped);
}

bool promoteVehicleCopy(uint16_t net, uint16_t epoch, uint64_t now) {
    auto f = g_remotes.find(net);
    if (f == g_remotes.end() || !readyVehicleCopy(f->second)) return false;
    // Our copy is the vehicle now: simulated here, reported by us.
    Remote& rm = f->second;
    // A wrapped local number can still name another owned car. Never replace it.
    uint16_t local = g_nextLocal;
    while (g_myVehicles.count(local)) {
        local = static_cast<uint16_t>(local % 250 + 1);
        if (local == g_nextLocal) return false;
    }
    g_nextLocal = static_cast<uint16_t>(local % 250 + 1);
    MyVehicle& mv = g_myVehicles[local];
    mv.veh = rm.ped;
    mv.net = net;
    mv.model = rm.spawnedModel ? rm.spawnedModel : rm.model;
    mv.modelSent = true;  // the server has its model from its maker
    mv.lastNear = now;
    mv.epoch = epoch;
    mv.handed = true;
    ENTITY::SET_ENTITY_INVINCIBLE(mv.veh, FALSE);
    ENTITY::SET_ENTITY_COLLISION(mv.veh, TRUE, TRUE, FALSE);
    g_remotes.erase(f);  // its copy stays: it is ours now
    logf("owner: vehicle %u: our copy is ours to drive now (our vehicle %u)", net, local);
    return true;
}

// The server says who drives vehicle `net` now.
void onOwner(uint16_t net, uint16_t owner, uint16_t epoch, uint8_t reason, uint64_t now) {
    VehInfo& vi = g_vehInfo[net];
    bool changed = vi.owner != owner || vi.epoch != epoch;
    vi.owner = owner;
    vi.epoch = epoch;
    if (changed || reason)
        logf("owner: vehicle %u -> %s (epoch %u: %s)", net, owner ? ("#" + std::to_string(owner)).c_str() : "the server", epoch,
             ownerReason(reason));
    if (auto rc = g_reclaim.find(net); rc != g_reclaim.end()) {
        uint16_t local = rc->second.local;
        g_reclaim.erase(rc);
        auto mvit = g_myVehicles.find(local);
        if (mvit != g_myVehicles.end() && entity_view::exists(mvit->second.veh)) {
            MyVehicle& mv = mvit->second;
            // The same car: its model, and where the server has it (near ours), when we know them.
            auto f = g_remotes.find(net);
            const char* notOurs = nullptr;
            if (f != g_remotes.end() && f->second.haveInfo && f->second.model && f->second.model != mv.model) notOurs = "another model";
            Pose p;
            if (!notOurs && f != g_remotes.end() && poseAt(f->second, renderTime(f->second, now), p)) {
                Vector3 c = entity_view::coords(mv.veh, FALSE);
                float dx = c.x - p.pos[0], dy = c.y - p.pos[1], dz = c.z - p.pos[2];
                if (dx * dx + dy * dy + dz * dz > 25.f * 25.f) notOurs = "more than 25 m from ours";
            }
            if (notOurs) {
                logf("our vehicle %u: entity %u is not it (%s): claimed anew", local, net, notOurs);
                claimAnew(local);
            } else {
                if (f != g_remotes.end()) {  // its copy, if one was made (spotTaken should have stopped it)
                    if (f->second.spawned && f->second.ped != mv.veh) deletePed(f->second);
                    g_remotes.erase(f);
                }
                mv.net = net;
                mv.modelSent = true;  // the server has its model
                mv.epoch = epoch;
                if (owner == static_cast<uint16_t>(g_myId)) {
                    logf("our vehicle %u is entity %u again (ours, epoch %u)", local, net, epoch);
                } else if (owner == 0) {
                    logf("our vehicle %u is entity %u again: the server keeps it, we ask for the wheel", local, net);
                    askWheel(net);
                    return;  // ours once the server says so (OWNER to us); until then our poses of it are dropped
                } else {
                    // Someone took it while we were away: it is theirs, we do not take it back. Our car becomes
                    // their copy (below) and we get out of it: one car for everyone, the one the server says.
                    logf("our vehicle %u was entity %u, which #%u drives now: it is theirs, we get out", local, net, owner);
                    Ped me = pedread::local_ped();
                    if (pedread::in_vehicle(me, mv.veh)) gta::invoke<void>(0xC090DDB8AFB2AB20ull, me, 0, 0);  // TASK_LEAVE_ANY_VEHICLE
                }
            }
        }
    }
    MyVehicle* mine = nullptr;
    uint16_t mineLocal = 0;
    for (auto& [l, mv] : g_myVehicles)
        if (mv.net == net) mine = &mv, mineLocal = l;
    if (owner == static_cast<uint16_t>(g_myId)) {
        if (mine) {  // ours already (we made it, or had it): the new epoch only
            mine->epoch = epoch;
            return;
        }
        if (!promoteVehicleCopy(net, epoch, now)) {
            // OWNER may precede model streaming or the initial placement of a freshly created copy.
            // Never claim another entity. The server can revoke this grant at any time.
            g_deferredVehicleGrants[net] = epoch;
            logf("owner: waiting for vehicle %u's copy (epoch %u)", net, epoch);
        }
        return;
    }
    if (mine) {
        // Ours goes to someone else: our car becomes a copy moved by the network (their poses come in snapshots).
        Remote& rm = g_remotes[net];
        rm.kind = ENTITY_VEHICLE;
        rm.owner = owner;
        rm.ped = mine->veh;
        rm.spawned = true;
        rm.model = rm.spawnedModel = mine->model;
        rm.haveInfo = true;
        rm.left = false;
        rm.firstSeen = rm.lastSeen = now;
        rm.carPlaced = true;  // it is where it is: steered from here, not put back at once
        rm.carPrevT = 0;
        rm.carBoat = -1;
        rm.carAirSince = 0;
        setState(net, rm, "made (was ours, now #" + std::to_string(owner) + "'s)", now);
        logf("owner: our vehicle %u (entity %u) is driven by %s now: we draw it from the network", mineLocal, net,
             owner ? ("#" + std::to_string(owner)).c_str() : "no one (the server keeps it still)");
        g_myVehicles.erase(mineLocal);
    }
}

// The server says who sits in a seat, or refuses one we asked for.
void onSeat(uint16_t net, int8_t seat, uint16_t player, uint8_t result, uint64_t now) {
    if (result == 4) {  // SEAT_JACKED: `player` took our seat
        g_jacked = Jacked{net, seat, player, true, now};
        logf("seat: player %u took our seat %d of vehicle %u (a jack): we get out", player, seat, net);
        auto it = g_remotes.find(player);
        std::string who = it != g_remotes.end() ? it->second.name : "#" + std::to_string(player);
        kit::chatNote("seat", who + " took your seat", kit::kSun);
        return;
    }
    if (result != 0) {
        const char* why = result == 1 ? "taken" : result == 2 ? "too far from it" : "no such vehicle";
        logf("seat: seat %d of vehicle %u refused: %s%s", seat, net, why,
             player ? (" (by #" + std::to_string(player) + ")").c_str() : "");
        if (net == g_seatAsk.net && seat == g_seatAsk.seat) {
            g_seatAsk.refused = true;
            g_seatAsk.refusedAt = now;
            g_seatAsk.taken = result == 1;
        }
        if (seat == -1)
            for (auto& [l, mv] : g_myVehicles)
                if (mv.net == net && g_vehInfo[net].owner != static_cast<uint16_t>(g_myId)) {
                    // Our car of the session before, which we asked back: refused (too far, or someone sits there).
                    logf("our vehicle %u: entity %u refused us: claimed anew", l, net);
                    mv.net = 0;
                    mv.modelSent = false;
                    claimAnew(l);
                }
        if (result == 1 && player) g_vehInfo[net].seats[seat] = player;
        char b[96];
        snprintf(b, sizeof b, "that seat is %s", why);
        kit::chatNote("seat", b, kit::kSun);
        return;
    }
    VehInfo& vi = g_vehInfo[net];
    if (player) vi.seats[seat] = player;
    else vi.seats.erase(seat);
    logf("seat: vehicle %u seat %d: %s", net, seat, player ? ("#" + std::to_string(player)).c_str() : "free");
}

uint16_t rd16(const std::vector<uint8_t>& b, size_t at) { return static_cast<uint16_t>(b[at] | b[at + 1] << 8); }

// Explosions (boom.h) and the server's clock and weather (worldsync.h), defined further down.
namespace boom { void play(uint16_t from, const std::vector<uint8_t>& d, uint64_t now); }
namespace wsync {
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now);
void hello();
void reset();
}  // namespace wsync
namespace objsync {
void hello();
void reset();
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b);
}  // namespace objsync
namespace emotesync {
emote::Do copy(uint16_t id, Remote& rm, bool ours, bool mayStart, bool mayGoOn, uint64_t now);
bool isUpper(uint16_t id);
void upper(uint16_t id, Remote& rm, bool may, uint64_t now);
}
namespace pedactivity {
void reset();
void forget(uint16_t net);
void onNode(uint16_t net, const std::vector<uint8_t>& d);
void phoneRemote(uint16_t id, Remote& rm, uint64_t now);
void releasePhone(Remote& rm, uint64_t now = 0);
void suspendPhone(uint16_t id, Remote& rm, uint64_t now);
uint32_t scenarioFor(uint16_t net);
bool start(Ped copy, uint32_t hash);
bool handsUp(Ped ped);
bool handsUpFor(uint16_t net);
bool orderHandsUp(Ped copy, bool start);
}  // namespace pedactivity
namespace trafficsync {
void hello();
void reset();
void forget(uint16_t net);
void onNode(uint16_t net, const std::vector<uint8_t>& d);
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b);
bool onEntity(uint16_t net, uint16_t local);
bool onOwner(uint16_t net, uint16_t owner, uint16_t epoch);
uint16_t matchParkedOnEntry(Vehicle v);
}  // namespace trafficsync
namespace crimesync {
void hello();
void reset();
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b);
void onWantedNode(uint16_t net, const std::vector<uint8_t>& d);
void forget(uint16_t net);
int starsOf(uint16_t net);  // a player's wanted stars to show, 0 for none
}  // namespace crimesync
namespace speechsync {  // speechsync.h
void said(uint32_t context, bool ambient, uint64_t now);
void person(uint16_t net, Ped p, speech::Watch& w, uint64_t now);
void play(uint16_t net, Remote& rm, const std::vector<uint8_t>& data, uint32_t lateMs);
void step(uint64_t now);
}  // namespace speechsync
namespace propsync {  // propsync.h
void hello();
void reset();
void leave();
void step(Ped me, uint64_t now);
bool onBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now);
}
namespace polishsync {
constexpr uint8_t EVENT_RELOAD = 8;
bool playReload(uint16_t net, Remote& rm, const std::vector<uint8_t>& data, int late);
void reset();
void forget(uint16_t net);
void onEvent(uint16_t net, uint8_t ev, const std::vector<uint8_t>& d);
void onNode(uint16_t net, uint8_t node, const std::vector<uint8_t>& d);
bool isChuting();
bool chuteOpen();
bool chute(Ped copy, int state);
int chuteState(Ped copy);
bool chutePlace(Ped copy, Entity& canopy, const float pos[3], float heading, const float vel[3]);
void chuteOff(Ped copy);
void forgetInjuredBody(uint16_t net);
void injuredRemote(uint16_t net, Ped copy, bool injured);
void drivebyRemote(uint16_t net, Ped copy, bool aiming, const float at[3], uint64_t now);
bool isInjured();
void onBoom(const std::vector<uint8_t>& d);
}  // namespace polishsync
namespace npcsync {
void onReactNode(uint16_t net, const std::vector<uint8_t>& d);
bool onOwner(uint16_t net, uint16_t owner);
bool adoptAmbient(const Remote& rm, Ped& out);
}  // namespace npcsync

// Run after driving remotes so the first MOVE cannot send the temporary spawn location.
void finishVehicleGrants(uint64_t now) {
    for (auto it = g_deferredVehicleGrants.begin(); it != g_deferredVehicleGrants.end();) {
        auto [net, epoch] = *it;
        const auto vi = g_vehInfo.find(net);
        if (g_myId < 0 || vi == g_vehInfo.end() || vi->second.owner != g_myId || vi->second.epoch != epoch) {
            it = g_deferredVehicleGrants.erase(it);
            continue;
        }
        const auto rm = g_remotes.find(net);
        if (rm != g_remotes.end() && readyVehicleCopy(rm->second) &&
            (trafficsync::onOwner(net, vi->second.owner, epoch) || promoteVehicleCopy(net, epoch, now))) {
            it = g_deferredVehicleGrants.erase(it);
        } else {
            ++it;
        }
    }
}

// KIND_HELLO_VEHICLES (10), KIND_OWNER (11), KIND_SEAT (13); false: not one of these.
bool vehicleBlob(uint8_t kind, const std::vector<uint8_t>& b, uint64_t now) {
    if (kind == KIND_HELLO_PLATES) {
        if (b.empty()) platesync::ready();
        return true;
    }
    if (kind == KIND_HELLO_BLANK_PLATES) {
        if (b.empty()) platesync::blanksReady();
        return true;
    }
    if (kind == 10) {
        bool parks = !b.empty() && (b[0] & 1);  // VEHICLES_PARK; an older server sends nothing
        bool pushes = !b.empty() && (b[0] & 2);  // VEHICLES_PUSH (after 0.3.5-beta.7)
        if (!g_srvVehicles)
            logf("owner: the server hands vehicles over and checks seats%s%s", parks ? ", and keeps cars we leave parked" : "",
                 pushes ? ", and gives a car no one drives to whoever pushes it" : "");
        g_srvVehicles = true;
        g_srvParks = parks;
        g_srvPushes = pushes;
        g_srvRams = pushes && (b[0] & 4);  // VEHICLES_RAM (after 0.3.6)
        return true;
    }
    if (trainsync::onBlob(kind, b, now)) return true;
    if (kind == KIND_HELLO_VEH_HITS) {
        if (b.empty() && !g_srvVehHits) logf("veh hits: the server passes windows and tyres we break on a car to its owner");
        if (b.empty()) g_srvVehHits = true;
        return true;
    }
    if (kind == KIND_HELLO_VEH_DOORS) {
        if (b.empty() && !g_srvVehDoors) logf("veh doors: the server passes doors we open or shut on a car to its owner");
        if (b.empty()) g_srvVehDoors = true;
        return true;
    }
    if (kind == KIND_VEH_DOORS) {
        if (b.size() >= 4) vsync::onDoors(rd16(b, 0), b[2], b[3]);
        return true;
    }
    if (kind == KIND_VEH_HIT) {
        if (b.size() >= 4) vsync::onHit(rd16(b, 0), b[2], b[3], b.size() > 4 ? b[4] : 0, b.size() > 5 ? b[5] : 0);
        return true;
    }
    if (kind == 11) {
        if (b.size() >= 7) {
            uint16_t net = rd16(b, 0), owner = rd16(b, 2), epoch = rd16(b, 4);
            g_deferredVehicleGrants.erase(net);  // reliable OWNER supersedes even if a specialized handler takes it
            g_netOwner[net] = owner;
            tuningsync::handover(net, epoch, now);
            deformationsync::handover(net, epoch, now);
            // S10 / S16: check NPC and shared-traffic ownership handover first.
            if (npcsync::onOwner(net, owner)) return true;
            if (trafficsync::onOwner(net, owner, epoch)) return true;
            onOwner(net, owner, epoch, b[6], now);
        }
        return true;
    }
    if (kind == 13) {
        if (b.size() >= 6) onSeat(rd16(b, 0), static_cast<int8_t>(b[2]), rd16(b, 3), b[5], now);
        return true;
    }
    return false;
}

bool guardedEntering(Ped me, Vehicle& v, int& seat) {
    __try {
        v = gta::invoke<Entity>(0x27C85A0306D96E51ull, me, FALSE);  // GET_VEHICLE_PED_IS_ENTERING
        seat = gta::invoke<int>(0x29BE432D90B37A53ull, me);        // GET_SEAT_PED_IS_TRYING_TO_ENTER
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// Getting in and out, watched for the log (beta 4b: "it gets cancelled, why?"). Getting in: from the frame
// GET_VEHICLE_PED_IS_ENTERING names a car until we sit in it ("seat: got in ...") or it names none while we are still
// on foot ("seat: enter cancelled ..."), with what the server said, whether our code stopped it and what the game
// shows (lock status, trying a locked car, ragdoll, jumping, climbing). Getting out: a door of ours opening while we
// sit, then out ("seat: got out ...") or still in 4 s later ("seat: leave cancelled? ...").
bool guardedPedFlags(Ped me, bool& locked, bool& ragdoll, bool& jumping, bool& climbing) {
    __try {
        locked = gta::invoke<BOOL>(0x201A0973BB2D72A2ull, me) != 0;    // IS_PED_TRYING_TO_ENTER_A_LOCKED_VEHICLE
        ragdoll = gta::invoke<BOOL>(0xA7E3A4AAB81B1688ull, me) != 0;   // IS_PED_RAGDOLL
        jumping = gta::invoke<BOOL>(0xFF5F4068312543A6ull, me) != 0;   // IS_PED_JUMPING
        climbing = gta::invoke<BOOL>(0xB74019DCAC1734B0ull, me) != 0;  // IS_PED_CLIMBING
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool guardedDoorOpen(Vehicle v, int door, bool& open) {
    __try {
        open = gta::invoke<BOOL>(0xC3856EF8851E6EEBull, v, door) != 0;  // IS_VEHICLE_DOOR_FULLY_OPEN
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
namespace freeroam {
std::string intruderText(uint64_t now);
void setKillMs(int ms);
}
uint16_t netOfLocal(Vehicle v) {
    for (auto& [n, rm] : g_remotes)
        if (rm.kind == ENTITY_VEHICLE && rm.spawned && rm.ped == v && n < 0xFF00) return n;
    for (auto& [l, mv] : g_myVehicles)
        if (mv.veh == v) return mv.net;
    return 0;
}
void enterWatch(Ped me, uint64_t now, Vehicle v, int seat, bool inCar) {
    static struct {
        bool on = false;
        Vehicle veh;
        uint16_t net = 0;
        int seat = -3, lock = -1;
        uint64_t since = 0;
        bool locked = false, ragdoll = false, jumping = false, climbing = false;
        bool enterKey = false, moveKey = false;  // F or E, W A S D: seen down while getting in
        uint64_t enterKeyUp = 0;                 // when F and E were both up again
    } w;
    static struct {
        bool on = false;
        Vehicle veh;
        uint64_t since = 0;
    } out;
    static bool flagsBroken = false;
    if (v.valid() && !inCar) {
        if (!w.on || w.veh != v) {
            w = {};
            w.on = true;
            w.veh = v;
            w.net = netOfLocal(v);
            w.seat = seat;
            w.since = now;
            guardedLockStatus(v, w.lock);
            logf("seat: getting into vehicle %u seat %d (doors lock status %d)", w.net, seat, w.lock);
        }
        bool l = false, r = false, j = false, c = false;
        if (!flagsBroken && !guardedPedFlags(me, l, r, j, c)) {
            flagsBroken = true;
            logf("seat: reading the ped's flags failed (guarded); the enter lines go without them");
        }
        // The keys (larp's controls.ini: enter_vehicle = F, E; W A S D move), as Windows has them.
        bool ek = (GetAsyncKeyState('F') & 0x8000) || (GetAsyncKeyState('E') & 0x8000);
        if (ek) w.enterKey = true, w.enterKeyUp = 0;
        else if (w.enterKey && !w.enterKeyUp) w.enterKeyUp = now;
        for (int k : {'W', 'A', 'S', 'D'})
            if (GetAsyncKeyState(k) & 0x8000) w.moveKey = true;
        w.locked |= l;
        w.ragdoll |= r;
        w.jumping |= j;
        w.climbing |= c;
    } else if (w.on) {
        uint64_t took = now - w.since;
        if (inCar) {
            logf("seat: got in vehicle %u seat %d after %llu ms", w.net, w.seat, (unsigned long long)took);
        } else {
            std::string server = "not asked (not a network car, or asked before)";
            if (w.net && g_seatAsk.net == w.net && g_seatAsk.at + 1000 >= w.since)
                server = g_seatAsk.refusedAt >= w.since ? "refused" : "asked; now " + vehInfoText(w.net);
            else if (w.net)
                server = "not asked this time; " + vehInfoText(w.net);
            std::string ours = g_enterStopBy && g_enterStopAt >= w.since ? g_enterStopBy : "nothing";
            int lock = -1;
            if (entity_view::exists(w.veh)) guardedLockStatus(w.veh, lock);
            char keys[96];
            if (!w.enterKey) snprintf(keys, sizeof keys, "F/E not seen down, W A S D %d", w.moveKey);
            else if (w.enterKeyUp) snprintf(keys, sizeof keys, "F/E up after %llu ms, W A S D %d", (unsigned long long)(w.enterKeyUp - w.since), w.moveKey);
            else snprintf(keys, sizeof keys, "F/E still down, W A S D %d", w.moveKey);
            logf("seat: enter cancelled after %llu ms: vehicle %u seat %d | server: %s | our code: %s | game: doors lock "
                 "status %d (then %d), trying a locked car %d, ragdoll %d, jumping %d, climbing %d | keys: %s | story script: %s",
                 (unsigned long long)took, w.net, w.seat, server.c_str(), ours.c_str(), w.lock, lock, w.locked, w.ragdoll,
                 w.jumping, w.climbing, keys, freeroam::intruderText(now).c_str());
        }
        w.on = false;
    }
    // Getting out: a front or back door of ours fully open while we sit.
    if (inCar) {
        Vehicle cur = gta::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE);  // GET_VEHICLE_PED_IS_USING
        // The leave key as Windows has it, so a leave that never starts (no door opens) shows too (12-13).
        static bool exitKey = false;
        bool ek = (GetAsyncKeyState('F') & 0x8000) || (GetAsyncKeyState('E') & 0x8000);
        if (ek && !exitKey) logf("seat: F/E down while we sit in vehicle %u (game window in front %d)", netOfLocal(cur), (int)gameInFront());
        exitKey = ek;
        bool open = false;
        for (int d = 0; d < 4 && cur.valid(); ++d) {
            bool o = false;
            if (guardedDoorOpen(cur, d, o) && o) open = true;
        }
        if (open && !out.on) {
            out.on = true;
            out.veh = cur;
            out.since = now;
            logf("seat: a door of vehicle %u is open while we sit (getting out?)", netOfLocal(cur));
        } else if (out.on && now - out.since > 4000) {
            logf("seat: leave cancelled? still in vehicle %u 4 s after its door opened | our code: %s", netOfLocal(out.veh),
                 g_enterStopBy && g_enterStopAt >= out.since ? g_enterStopBy : "nothing");
            out.on = false;
        }
    } else if (out.on) {
        logf("seat: got out of vehicle %u %llu ms after its door opened", netOfLocal(out.veh), (unsigned long long)(now - out.since));
        out.on = false;
    }
}

// Every frame: getting into a network vehicle (someone's copy, or one of ours with an id), ask for the seat; a
// refusal stops us getting in (or gets us out, if we sat down before the answer came).
void seatStep(Ped me, uint64_t now) {
    if (!g_srvVehicles || g_myId < 0 || !me.valid()) return;
    static bool broken = false;
    if (broken) return;
    // Just out of a car, GET_VEHICLE_PED_IS_ENTERING still gives it for a moment: asking then took the seat back (beta
    // 4: the driver got out, asked again 0.2 s later, was given the wheel and the others saw them get in and out again).
    static uint64_t lastInCar = 0, lastNote = 0;
    bool inCar = pedread::read(me, pedread::State::in_any_vehicle);
    if (inCar) lastInCar = now;
    Vehicle v;
    int seat = -3;
    if (!guardedEntering(me, v, seat)) {
        logf("seat: GET_VEHICLE_PED_IS_ENTERING failed; seats are not asked for");
        broken = true;
        return;
    }
    enterWatch(me, now, v, seat, inCar);
    if (g_jacked.due && !ENTITY::IS_ENTITY_DEAD(me)) {  // dead there: once revived, if still in it
        g_jacked.due = false;
        Vehicle mine = vehicleFor(g_jacked.net);
        if (mine.valid() && pedread::in_vehicle(me, mine)) {
            passenger::noteLeaving(me, now, "seat taken");
            TASK::TASK_LEAVE_VEHICLE(me, mine, 0, Entity{}, 0, 0);
            noteEnterStop("seatStep: another player took our seat");
            logf("seat: getting out of vehicle %u (seat %d taken by #%u)", g_jacked.net, g_jacked.seat, g_jacked.by);
        } else {
            logf("seat: vehicle %u: seat %d taken by #%u, and we are not in it here", g_jacked.net, g_jacked.seat, g_jacked.by);
        }
    }
    if (g_seatAsk.refused && g_seatAsk.jack) {
        // Our jack was refused (jacking off, or an older server): the jack guard sends us to a free seat instead.
        g_seatAsk.refused = false;
        g_jackRefused = JackRefused{vehicleFor(g_seatAsk.net), g_seatAsk.seat, now + 5000};
        g_jackHold = JackHold{};
        logf("seat: our jack of seat %d of vehicle %u was refused: the jack guard's way (a free seat)", g_seatAsk.seat, g_seatAsk.net);
        return;
    }
    if (g_seatAsk.refused) {
        g_seatAsk.refused = false;
        Vehicle asked = vehicleFor(g_seatAsk.net);
        if (asked.valid() && pedread::in_vehicle(me, asked)) {
            passenger::noteLeaving(me, now, "seat refused");
            TASK::TASK_LEAVE_VEHICLE(me, asked, 0, Entity{}, 0, 0);
            noteEnterStop("seatStep: the server refused the seat, we get out");
            logf("seat: refused after we sat down: getting out of vehicle %u", g_seatAsk.net);
        } else if (int to = g_seatAsk.taken && asked.valid() ? passenger::otherSeat(me, asked) : -3; to >= 0) {
            // Another player has it, though it looks free here (their copy is still on its way in). Clearing our tasks did
            // not hold the game back: it went on to seat us (seatclash.h). A new order takes the old one's place.
            TASK::TASK_ENTER_VEHICLE(me, asked, 20000, to, 1.0f, 1);
            g_seatAsk.insteadAt = now;
            noteEnterStop("seatStep: the seat is another player's, a free one instead");
            logf("seat: refused: we get into free seat %d of vehicle %u instead", to, g_seatAsk.net);
        } else {
            TASK::CLEAR_PED_TASKS(me, FALSE, FALSE);
            noteEnterStop("seatStep: the server refused the seat");
            logf("seat: refused: we stop getting into vehicle %u", g_seatAsk.net);
        }
        return;
    }
    if (!v.valid() || seat < -1 || seat > 14) return;
    uint16_t net = 0;
    for (auto& [n, rm] : g_remotes)
        if (rm.kind == ENTITY_VEHICLE && rm.spawned && rm.ped == v && n < 0xFF00) net = n;
    if (!net)
        for (auto& [l, mv] : g_myVehicles)
            if (mv.veh == v) net = mv.net;
    if (!net) return;  // not a network vehicle: it becomes ours when we are in it (a CLAIM)
    if (!inCar && lastInCar && now - lastInCar < 1500) {
        if (now - lastNote > 2000) {
            logf("seat: not asking for seat %d of vehicle %u: we just got out (%llu ms ago)", seat, net,
                 (unsigned long long)(now - lastInCar));
            lastNote = now;
        }
        return;
    }
    // Refused a moment ago: getting in again is stopped again, without asking again for 3 s.
    if (net == g_seatAsk.net && seat == g_seatAsk.seat && g_seatAsk.refusedAt && now - g_seatAsk.refusedAt < 3000) {
        if (g_seatAsk.insteadAt && now - g_seatAsk.insteadAt < 1000) return;  // the order for the other seat takes a moment
        TASK::CLEAR_PED_TASKS(me, FALSE, FALSE);
        noteEnterStop("seatStep: refused a moment ago, not tried again for 3 s");
        return;
    }
    if (net == g_seatAsk.net && seat == g_seatAsk.seat && now - g_seatAsk.at < 5000) return;
    g_seatAsk = SeatAsk{net, static_cast<int8_t>(seat), now, false, 0};
    std::vector<uint8_t> body{static_cast<uint8_t>(net & 0xFF), static_cast<uint8_t>(net >> 8),
                              static_cast<uint8_t>(static_cast<int8_t>(seat)), 1};
    sendBlob(12, body);  // KIND_SEAT_REQUEST
    logf("seat: asking for seat %d of vehicle %u (%s)", seat, net, vehInfoText(net).c_str());
}

void onItem(const Item& it, uint64_t now) {
    switch (it.kind) {
    case ITEM_ENTITY: {
        g_netOwner[it.net] = it.owner;
        tuningsync::introduce(it.net, it.entityKind == ENTITY_VEHICLE);
        deformationsync::introduce(it.net, it.entityKind == ENTITY_VEHICLE);
        vsync::forget(it.net);
        platesync::forget(it.net);
        pedactivity::forget(it.net);
        emotesync::forget(it.net);
        effectsync::forget(it.net);
        unseensync::forget(it.net);
        trafficsync::forget(it.net);
        polishsync::forget(it.net);
        crimesync::forget(it.net);
        g_controlsVersion.erase(it.net);  // its nodes follow
        fuelsync::onEntity(it.net);
        if (it.owner == g_myId && it.local) {
            // By kind, not by number: a person's CLAIM numbers (0x1000 and up) cover a traffic car's (0x5000 and
            // up), and npcsync took every car's answer for a person it had dropped and sent GONE for it, so no
            // traffic or parked car was ever shared (beta 6: "claimed 52", "sharing 0 driven").
            if (it.entityKind == ENTITY_PED) {
                if (npcsync::onEntity(it.net, it.local)) break;  // one of the people we share
            } else if (trafficsync::onEntity(it.net, it.local)) {
                break;  // S13/S14: shared traffic/parked car
            }
            auto mv = g_myVehicles.find(it.local);
            if (mv != g_myVehicles.end()) {
                if (mv->second.net && mv->second.net != it.net) {  // claimed twice (claimAgain): the first answer stands
                    Item gone;
                    gone.kind = ITEM_GONE;
                    gone.net = it.net;
                    g_relSend.push(gone);
                    logf("our vehicle %u is entity %u already: entity %u let go", it.local, mv->second.net, it.net);
                    break;
                }
                mv->second.net = it.net;
                // Its maker drives it until the server says otherwise (it sends OWNER only on a hand-over): without
                // this, a SEAT line first would leave it at "owner server" in ents and the log.
                auto& vi = g_vehInfo[it.net];
                if (!vi.owner && !vi.epoch) vi.owner = static_cast<uint16_t>(g_myId);
                logf("our vehicle %u is entity %u", it.local, it.net);
            }
            break;
        }
        if (it.net == g_myId) break;
        Remote& rm = g_remotes[it.net];
        if (it.entityKind == ENTITY_PLAYER) {
            // GONE and ENTITY may be delivered in the same pass, before the sweep erases rm.
            // Never inherit a deleted body's handle, outfit, health or tasks in that case.
            if (rm.left) {
                deletePed(rm);
                rm = Remote{};
            }
            if (!rm.playerSpawn.occurrence) rm.playerSpawn.begin(++g_playerOccurrences);
        }
        if (rm.left || rm.stale) {
            // Back in range in the frame it left (GONE then ENTITY), or after no news: its old poses are from before
            // (300 m away, or seconds ago); drawn between them and the new ones it would glide across the map.
            rm.samples.clear();
            rm.events.clear();
            rm.teleports.clear();
            blend::reset(rm.blend);
            rm.stale = false;
        }
        rm.owner = it.owner;
        rm.kind = it.entityKind;
        rm.left = false;
        if (!rm.firstSeen) rm.firstSeen = now;
        rm.lastSeen = now;
        if (it.entityKind == ENTITY_PED) {
            if (rm.name.empty()) rm.name = "npc";  // a person someone shares (npcsync.h): no line each
            break;
        }
        logf("entity %u: kind %u, owner %u", it.net, it.entityKind, it.owner);
        break;
    }
    case ITEM_GONE: {
        // On re-entry the server sends occupied seats only; an old occupant may have left while out of scope.
        g_deferredVehicleGrants.erase(it.net);
        if (auto o = g_netOwner.find(it.net); o != g_netOwner.end() && static_cast<int>(o->second) == g_myId)
            for (auto& [local, mv] : g_myVehicles)
                if (mv.net == it.net) mv.deleted = true;
        g_vehInfo.erase(it.net);
        g_netOwner.erase(it.net);
        platesync::forget(it.net);
        tuningsync::introduce(it.net, false);
        deformationsync::introduce(it.net, false);
        carry::forgetCarrier(it.net);  // even when GONE and a new ENTITY arrive in the same frame
        pedactivity::forget(it.net);
        emotesync::forget(it.net);
        effectsync::forget(it.net);
        unseensync::forget(it.net);
        trafficsync::forget(it.net);
        polishsync::forget(it.net);
        crimesync::forget(it.net);
        auto f = g_remotes.find(it.net);
        if (f != g_remotes.end() && !f->second.left) {
            f->second.left = true;
            f->second.npcReaction = 0;  // GONE and ENTITY can arrive before the sweep erases the old copy
            if (f->second.kind == ENTITY_PLAYER) {
                csync::forget(it.net);
                osync::forgetCopy(it.net, now);
            }
            logf("entity %u (%s) gone", it.net, f->second.name.c_str());
        }
        break;
    }
    case ITEM_PLAYER_BASELINE: {
        // The capability reply may itself wait behind bulk data; requesting the feature is enough here.
        if (!(g_netWant & NET_PLAYER_BASELINE) || it.net == g_myId) break;
        Item entity;
        entity.kind = ITEM_ENTITY;
        entity.net = entity.owner = it.net;
        entity.entityKind = ENTITY_PLAYER;
        onItem(entity, now);
        auto f = g_remotes.find(it.net);
        if (f == g_remotes.end() || f->second.left) break;
        f->second.playerBaselineAt = it.t;
        pushSample(f->second, it.t, it.baseline, 64);
        break;
    }
    case ITEM_NODE: {
        if (it.node == NODE_PLATE) {
            platesync::onNode(it.net, it.version, it.data);
            break;
        }
        if (it.node == vehstate::NODE_VEHSTATE) {
            vsync::onNode(it.net, it.version, it.data);
            break;
        }
        if (outfit::isNode(it.node)) {
            osync::onNode(it.net, it.node, it.data);
            break;
        }
        if (it.node == outfit::NODE_OUTFIT_REF) {
            osync::onRefsNode(it.net, it.data);
            break;
        }
        if (it.node == carry::kNode) {
            carry::onNode(it.net, it.data);
            break;
        }
        if (it.node == 14) {  // NODE_ACTIVITY (S5)
            pedactivity::onNode(it.net, it.data);
            break;
        }
        if (it.node == 15) {  // NODE_NPC_REACT (S9)
            npcsync::onReactNode(it.net, it.data);
            break;
        }
        if (it.node == 16) {  // NODE_TRAFFIC (S13-S16)
            trafficsync::onNode(it.net, it.data);
            break;
        }
        if (it.node == 17) {  // NODE_WANTED (S17)
            crimesync::onWantedNode(it.net, it.data);
            break;
        }
        if (it.node == 18 || it.node == 19 || it.node == 20) {  // S26/S27/S28
            polishsync::onNode(it.net, it.node, it.data);
            break;
        }
        if (gearsync::onNode(it.net, it.node, it.data)) break;  // LOADOUT, GADGET, POINT (gear.h)
        if (lookat::onNode(it.net, it.node, it.data)) break;    // LOOK (look.h)
        if (grimesync::onNode(it.net, it.node, it.data)) break; // GRIME (grime.h)
        if (typingsync::onNode(it.net, it.node, it.data)) break; // TYPING (typing.h)
        if (ridesync::onNode(it.net, it.node, it.data)) break;   // RIDE (ride.h)
        if (heldbysync::onNode(it.net, it.node, it.data)) break; // HELD (heldby.h)
        if (emotesync::onNode(it.net, it.node, it.data)) break;  // EMOTE (emote.h)
        if (effectsync::onNode(it.net, it.node, it.data)) break;  // EFFECTS (effects.h)
        if (unseensync::onNode(it.net, it.node, it.version, it.data)) break; // UNSEEN (unseen.h)
        if (indoorsync::onNode(it.net, it.node, it.data)) break; // INDOORS (indoors.h)
        if (towsync::onNode(it.net, it.node, it.version, it.data)) break;    // TOW (tow.h)
        if (fuelsync::onNode(it.net, it.node, it.version, it.data, now)) break;  // FUEL (fuel.h)
        if (it.node == anim::NODE_CONTROLS) g_controlsVersion[it.net] = it.version;
        auto f = g_remotes.find(it.net);
        if (f == g_remotes.end()) break;
        Remote& rm = f->second;
        if (applyNode(rm, it.node, it.data)) {
        } else if (it.node == NODE_IDENTITY) {
            rm.name.assign(it.data.begin(), it.data.end());
        } else if (it.node == NODE_APPEARANCE && it.data.size() >= 8) {
            uint64_t model;
            std::memcpy(&model, it.data.data(), 8);
            if (rm.kind == ENTITY_VEHICLE) {
                tuningsync::appearance(it.net, model);
                deformationsync::appearance(it.net, model);
            }
            logf("entity %u (%s): model 0x%016llX", it.net, rm.name.c_str(), (unsigned long long)model);
            // A new model on a ped already made: make it again.
            if (rm.spawned && model != rm.spawnedModel && !(badModel(model) && rm.spawnedModel == g_cfg.model)) {
                deletePed(rm);
                rm.nextSpawnTry = now;
            }
            if (rm.kind == ENTITY_PLAYER && (!rm.haveInfo || model != rm.model)) {
                rm.playerSpawn.newAppearance();
                rm.nextSpawnTry = now;
                rm.spawnFails = 0;
            }
            rm.model = model;
            rm.haveInfo = true;
        }
        break;
    }
    case ITEM_BLOB: {
        // Pieces of a blob arrive in order: append until one says there are no more.
        if (g_blobKind != it.blobKind) {
            g_blob.clear();
            g_blobKind = it.blobKind;
        }
        // Keep one overflow byte until the final fragment so a suffix cannot become a fresh record.
        if (it.blobKind == KIND_DEFORMATION || it.blobKind == KIND_HELLO_DEFORMATION ||
            it.blobKind == KIND_TUNING || it.blobKind == KIND_HELLO_TUNING || it.blobKind == KIND_TUNING_ASK) {
            const size_t limit = it.blobKind == KIND_DEFORMATION ? kMaxDeformation :
                                 it.blobKind == KIND_TUNING ? kMaxTuning :
                                 it.blobKind == KIND_TUNING_ASK ? kMaxTuningAsk : 0;
            if (g_blob.size() <= limit)
                g_blob.insert(g_blob.end(), it.data.begin(), it.data.begin() + std::min(it.data.size(), limit + 1 - g_blob.size()));
        } else g_blob.insert(g_blob.end(), it.data.begin(), it.data.end());
        if (!it.more) {
            std::vector<uint8_t> body;
            body.swap(g_blob);
            g_blobKind = 0;
            if (it.blobKind == 8) ui::onChat(body);  // KIND_CHAT
            else if (it.blobKind == KIND_HELLO_TUNING || it.blobKind == KIND_TUNING || it.blobKind == KIND_TUNING_ASK)
                tuningsync::receive(it.blobKind, body);
            else if (it.blobKind == KIND_HELLO_DEFORMATION || it.blobKind == KIND_DEFORMATION)
                deformationsync::receive(it.blobKind, body);
            else if (it.blobKind == roster::KIND_PLAYERS) ui::onRoster(body);
            else if (it.blobKind == globalblips::kHello && body.empty()) {
                g_srvGlobalBlips = true;
                g_globalBlipPositions.reset();
                logf("blips: global player positions negotiated");
            }
            else if (it.blobKind == 37) console::onResmon(body);  // KIND_RESMON
            else if (it.blobKind == 57) streamChanged(body);      // KIND_STREAM_CHANGED
            else if (it.blobKind == console::KIND_DEVTOOLS) console::onDevtools(body);
            else if (vehicleBlob(it.blobKind, body, now)) {
            }
            else if (csync::onBlob(it.blobKind, body, now)) {
            }
            else if (drops::onBlob(it.blobKind, body, now)) {
            }
            else if (logsend::onBlob(it.blobKind, now)) {
            }
            else if (it.blobKind == integrity::KIND_HELLO_INTEGRITY) {
                integrity::ask();
                logf("integrity: this server checks its players' game files: the programs in mods and the modules loaded into the game are reported (names and SHA-256, no paths)");
            }
            else if (npcsync::onBlob(it.blobKind, body)) {
            }
            else if (gesync::onBlob(it.blobKind, body)) {
            }
            else if (wsync::onBlob(it.blobKind, body, now)) {
            }
            else if (it.blobKind == 49 /* KIND_HELLO_KEYS */) {
                // How the server knows us by our server key (server/src/keys.rs).
                static const char* what[] = {"a license of its own on this server",
                                             "the license from before, linked to this server's key now",
                                             "the license from before, by this server's key"};
                if (!body.empty() && body[0] < 3) logf("server keys: the server knows us: %s", what[body[0]]);
            }
            else if (it.blobKind == 41 /* KIND_HELLO_NET */) {
                if (!body.empty()) {
                    uint8_t agreed = body[0] & g_netWant;
                    uint32_t tok = 0;
                    if (body.size() >= 5) std::memcpy(&tok, body.data() + 1, 4);
                    g_netCaps = agreed;
                    if ((agreed & NET_TOKEN) && tok != 0) g_sessionToken.store(tok, std::memory_order_relaxed);
                    if (agreed != 0)
                        logf("net: Phase 0 caps negotiated (batch=%d quant=%d delta=%d token=%d player_baseline=%d)",
                             !!(agreed & NET_BATCH), !!(agreed & NET_QUANT), !!(agreed & NET_DELTA), !!(agreed & NET_TOKEN), !!(agreed & NET_PLAYER_BASELINE));
                }
            }
            else if (objsync::onBlob(it.blobKind, body)) {
            }
            else if (movedsync::onBlob(it.blobKind, body, now)) {
            }
            else if (doorsync::onBlob(it.blobKind, body, now)) {
            }
            else if (propsync::onBlob(it.blobKind, body, now)) {
            }
            else if (trafficsync::onBlob(it.blobKind, body)) {
            }
            else if (crimesync::onBlob(it.blobKind, body)) {
            }
            else {
                scripts::onBlob(it.blobKind, body);
                if (it.blobKind == 7 /* KIND_CONVAR */) g_syncReadAt = 0;
            }
        }
        break;
    }
    case ITEM_EVENT: {
        if (it.event == 7) {  // EVENT_EXPLOSION: shown at once, with or without a copy of whoever told it
            boom::play(it.net, it.data, now);
            polishsync::onBoom(it.data);  // a thrown projectile's stand-in near it ends (C9, C10)
            break;
        }
        if (it.event == effects::EVENT_EFFECT) {
            effectsync::onEvent(it.data, now);
            break;
        }
        // EVENT_PROJECTILE (S30) at once. EVENT_RELOAD (S22) goes on its player's timeline like a shot, so its copy
        // reloads after the last shots it is shown firing (played at once, it came before them, and their fire tasks
        // ended it). With no remote entry, do not carry transient reload into a later life.
        if (it.event == 9) {
            polishsync::onEvent(it.net, it.event, it.data);
            break;
        }
        auto f = g_remotes.find(it.net);
        if (it.event == EVENT_SHOOT && (f == g_remotes.end() || f->second.kind == ENTITY_PLAYER)) {
            synctestAction("recv", it.net, it.t);
            if (f == g_remotes.end()) synctestAction("no_replica", it.net, it.t);
        }
        if (f == g_remotes.end()) break;
        // teleport_mark: from now on, no way is drawn across this moment (poseAt), and drive places the copy there.
        if (it.event == EVENT_TELEPORT) {
            f->second.teleports.push_back(it.t);
            while (f->second.teleports.size() > 4) f->second.teleports.pop_front();
        }
        f->second.events.push_back({it.t, it.event, it.data});
        {
            // Came after its moment was already drawn (held back on the way, or a delay too short for it): played late.
            Remote::NetStats& ns = f->second.net;
            ++ns.events;
            int32_t late = f->second.localClock ? 0 : tdiff(renderTime(f->second, now), it.t);
            if (late > 0) {
                ++ns.eventsLate;
                ns.eventLateSum += late;
                if (late > ns.eventLateMax) ns.eventLateMax = late;
            }
        }
        if (it.event == EVENT_SHOOT) {
            ++f->second.sync.got;
            ++f->second.sync.gotNew;
        }
        while (f->second.events.size() > 32) {
            // More than its copy plays (no copy here, or it is not driven): the oldest goes, counted if it is a shot.
            if (f->second.events.front().kind == EVENT_SHOOT) {
                if (f->second.kind == ENTITY_PLAYER) synctestAction("evict", it.net, f->second.events.front().t);
                SyncCounts& sc = f->second.sync;
                ++sc.skipped;
                ++sc.skippedNew;
                ++sc.skipWhy[SKIP_NO_COPY];
            }
            f->second.events.pop_front();
        }
        break;
    }
    default:
        break;
    }
}

namespace freeroam { void onInfo(const uint8_t* b, size_t n); }

// ---- voice chat ---------------------------------------------------------------------------------
voice::Core g_voice;
bool g_voiceOn = false;
uint64_t g_voiceStateAt = 0;
int32_t g_voiceChannelSent = 0;
std::vector<int32_t> g_voiceListensSent;

namespace settings { std::string keyName(int vk); }  // settings.h, included later

void voiceStart() {
    if (!g_cfg.voice || g_voiceOn) return;
    g_voice.send = [](const std::vector<uint8_t>& d) {
        if (g_sock == INVALID_SOCKET || g_myId < 0) return;
        uint32_t tok = g_sessionToken.load(std::memory_order_relaxed);
        if (tok != 0) {
            std::vector<uint8_t> wrapped = wire::wrapToken(tok, d);
            g_traffic.sent(wrapped.size());
            sendto(g_sock, reinterpret_cast<const char*>(wrapped.data()), static_cast<int>(wrapped.size()), 0,
                   reinterpret_cast<const sockaddr*>(&g_server), g_serverLen);
            return;
        }
        g_traffic.sent(d.size());
        sendto(g_sock, reinterpret_cast<const char*>(d.data()), static_cast<int>(d.size()), 0,
               reinterpret_cast<const sockaddr*>(&g_server), g_serverLen);
    };
    g_voice.openMic = g_cfg.voiceMode == voice::Mode::Open;
    g_voice.setListenOnly(g_cfg.voiceMode == voice::Mode::Listen);
    g_voice.vadLevel = g_cfg.vadLevel;
    g_voice.volume = g_cfg.voiceVolume;
    g_voice.micGain = g_cfg.micGain;
    g_voice.fakeMic = g_cfg.voiceTestTone;
    g_voice.setDevices(g_cfg.voiceIn, g_cfg.voiceOut);
    voice::talkingFn = [](int id) {
        uint64_t now = nowMs();
        if (id == g_myId) return g_voice.selfTalking(now);
        return id >= 0 && g_voice.talking(static_cast<uint16_t>(id), now);
    };
    voice::stateFn = [](voice::State& s) {
        uint64_t now = nowMs();
        const voice::Scripted& sc = voice::scripted();
        voice::Core::Ack a = g_voice.ack();
        s.on = g_voiceOn;
        s.talking = g_voiceOn && !g_voice.muted.load() && (g_voice.selfTalking(now) || g_voice.transmitting(now));
        s.mode = g_cfg.voiceMode;
        s.key = settings::keyName(g_cfg.voiceKey);
        s.level = g_voice.micLevel.load();
        s.monitor = g_voice.monitor.load();
        s.muted = sc.muted;
        s.ackAt = a.at;
        s.heardBy = a.heardBy;
        s.serverMuted = a.muted;
        s.now = now;
    };
    g_voiceOn = voice::startDevices(g_voice, [](const char* line) { logf("%s", line); });
    logf("voice: on for a resource of this server (%s, key 0x%02X)",
         voice::modeName(g_cfg.voiceMode), g_cfg.voiceKey);
}

// The microphone and the speakers off: no resource uses voice, or the player turned it off.
void voiceStop() {
    if (!g_voiceOn) return;
    voice::stopDevices();
    g_voiceOn = false;
    logf("voice: off (microphone and speakers closed)");
}

// Once a second: voice runs only while we are in a server and one of its client resources drives it through the
// Mumble natives (voice::scripted().active: the voice resource, pma-voice...), and the player has it on. VI:MP has
// no voice chat of its own: no resource, no microphone.
bool g_voiceUsedSaid = false;
void voiceFollowResources() {
    bool used = g_myId >= 0 && voice::scripted().active;
    if (used != g_voiceUsedSaid)
        logf("voice: %s", used ? "a resource of this server uses voice chat" : "no resource uses voice chat now");
    g_voiceUsedSaid = used;
    bool want = g_cfg.voice && used;
    if (want && !g_voiceOn) voiceStart();
    else if (!want && g_voiceOn) voiceStop();
}

float camYawRad();

// Once a frame: talk or not, who our voice is for, what we listen to, and where each speaker is.
void voiceFrame(Ped me, uint64_t now, bool focused) {
    if (!g_voiceOn) return;
    voice::Scripted& sc = voice::scripted();
    bool keyDown = focused && g_cfg.voice && (GetAsyncKeyState(g_cfg.voiceKey) & 0x8000);
    if (keyDown || (g_cfg.voice && now < sc.pttUntil)) g_voice.transmitFor(now, keyDown ? 120 : 60);
    if (g_cfg.voiceTestTone && g_cfg.voice && now % 5000 < 3000) g_voice.transmitFor(now, 60);  // tests: talk 3 s of 5
    // The settings menu changes these while playing; voice=0 there mutes both ways.
    g_voice.muted = (sc.active && sc.muted) || !g_cfg.voice;
    g_voice.openMic = g_cfg.voiceMode == voice::Mode::Open;
    g_voice.volume = g_cfg.voice ? g_cfg.voiceVolume : 0.f;
    g_voice.micGain = g_cfg.micGain;

    // The resource says who hears us: a voice target (channels, players), or everyone within its talker proximity.
    voice::Route r;
    if (sc.hasTarget) {
        r.flags = 0;  // the script says who: channels (pma-voice puts nearby players in) and players
        r.range = sc.proximity;
        r.channels = sc.targetChannels;
        r.players = sc.targetPlayers;
    } else {
        r.flags = voice::kProximity;
        r.range = sc.proximity > 0 ? sc.proximity : 0.f;
    }
    g_voice.setRoute(r);

    // Our channel and what we listen to: when it changes, and every second (the line may drop it).
    if (g_myId >= 0 && (sc.channel != g_voiceChannelSent || sc.listens != g_voiceListensSent || now - g_voiceStateAt > 1000)) {
        Writer w(voice::kVoiceState);
        w.put<int32_t>(sc.channel);
        size_t n = std::min(sc.listens.size(), voice::kMaxTargets);
        w.put<uint8_t>(static_cast<uint8_t>(n));
        for (size_t i = 0; i < n; ++i) w.put<int32_t>(sc.listens[i]);
        sendMsg(w);
        g_voiceChannelSent = sc.channel;
        g_voiceListensSent = sc.listens;
        g_voiceStateAt = now;
    }

    static uint64_t lastLog = 0;
    if (now - lastLog >= 10000) {
        lastLog = now;
        std::string who;
        for (auto& [id, range] : g_voice.speakers()) who += " " + std::to_string(id) + (g_voice.talking(id, now) ? "(talking)" : "");
        logf("voice: mic %.4f, sent %u, played %u, made up %u, %s, speakers:%s", g_voice.micLevel.load(), g_voice.framesSent.load(),
             g_voice.framesPlayed.load(), g_voice.framesLost.load(), sc.active && sc.hasTarget ? "script route" : "proximity",
             who.empty() ? " none" : who.c_str());
    }

    // Speakers: a script's volume (a radio or a call) plays flat; else by distance and side.
    Vector3 mine = entity_view::coords(me, FALSE);
    float yaw = camYawRad();
    float right[2] = {std::cos(yaw), std::sin(yaw)};
    for (auto& [id, range] : g_voice.speakers()) {
        voice::Placement p;
        p.radio = sc.radio.count(id) > 0;
        auto ov = sc.overrides.find(id);
        if (ov != sc.overrides.end()) {
            p.gain = ov->second;
        } else {
            auto f = g_remotes.find(id);
            if (f != g_remotes.end() && f->second.spawned) {
                Vector3 at = entity_view::coords(f->second.ped, FALSE);
                float d[3] = {at.x - mine.x, at.y - mine.y, at.z - mine.z};
                float dist = std::sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
                float rr = range > 1.f ? range : 1.f;
                p.gain = std::max(0.25f, std::min(1.f, 1.f - 0.6f * dist / rr));
                float h = std::sqrt(d[0] * d[0] + d[1] * d[1]);
                if (h > 0.5f) p.pan = 0.8f * (d[0] * right[0] + d[1] * right[1]) / h;
            }
        }
        g_voice.place(id, p);
    }
}

// A remote player's mouth moves while they talk in voice chat: their copy gets the game's facial mood "moodtalking",
// and "moodnormal" when they stop. Read from the exe (rage.tools names):
// - _SET_PLAYER_FACIAL_MOOD (ped, mood hash, priority 0..6; game+0x4BDB120) checks the ped's model has that mood in
//   its facial clip set and does nothing if not (game+0x398F520), and refuses a priority lower than the mood on now.
//   The priority index maps to 2, 6, 10, 15, 33, 47, 50 (game+0x66E54B8).
// - The mood hashes are the joaat of their names, and both are in the game's table of facial moods (game+0x6339970),
//   in the column the setter compares against: moodtalking 0x686AB158, moodnormal 0xD4C40235.
// - _CLEAR_PLAYER_FACIAL_MOOD (ped; game+0x4BC8770) only lets go of the mood (its owner thread, game+0x4F2EF0): it
//   does not put the face back, so stopping sets moodnormal first, then lets go, and the game's own moods return.
// Only on a change (starts or stops talking, or a new copy), never each frame: setting the mood again restarts it.
constexpr uint64_t kSetFacialMood = 0x59791CA11BEAE9E6ull;    // _SET_PLAYER_FACIAL_MOOD
constexpr uint64_t kClearFacialMood = 0xCFD4D778F92C407Cull;  // _CLEAR_PLAYER_FACIAL_MOOD
constexpr int kMoodTalking = 0x686AB158, kMoodNormal = static_cast<int>(0xD4C40235u);
constexpr int kLipsPriority = 2;  // 10 of 50: above an idle face, below what a mission script would set
bool g_lipsBroken = false;

bool setLips(Ped p, bool talking) {
    __try {
        if (talking) {
            gta::invoke<void>(kSetFacialMood, p, kMoodTalking, kLipsPriority);
        } else {
            gta::invoke<void>(kSetFacialMood, p, kMoodNormal, kLipsPriority);
            gta::invoke<void>(kClearFacialMood, p);
        }
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// Once a frame: each remote copy's mouth follows whether its player's voice arrives now.
void lipsFrame(uint64_t now) {
    if (g_lipsBroken) return;
    static int lines = 0;
    for (auto& [id, r] : g_remotes) {
        if (!r.spawned) {
            r.lipsTalking = false;
            continue;
        }
        if (r.ped != r.lipsPed) {  // a new copy starts with the game's own face
            r.lipsPed = r.ped;
            r.lipsTalking = false;
        }
        bool want = g_voiceOn && g_voice.talking(id, now);
        if (want == r.lipsTalking) continue;
        if (!setLips(r.ped, want)) {
            g_lipsBroken = true;
            logf("voice: setting a copy's facial mood faulted: mouths of players who talk stay still from now on");
            return;
        }
        r.lipsTalking = want;
        if (lines < 20) {
            ++lines;
            logf("voice: player %u %s: their copy's mouth %s%s", id, want ? "talks" : "stopped", want ? "moves" : "rests",
                 lines == 20 ? " (last mouth line)" : "");
        }
    }
}

void applySnapshotEntries(const std::vector<wire::QuantEntry>& entries, uint64_t now) {
    // The remotes whose newest pose this snapshot brought (a server may send several poses of one, oldest first).
    static jitter::Newest newer;
    newer.clear();
    for (const wire::QuantEntry& e : entries) {
        uint16_t net = e.net;
        uint32_t t = e.t;
        const Pose& p = e.pose;
        if (net == g_myId) continue;
        auto f = g_remotes.find(net);
        if (f == g_remotes.end() || f->second.left) continue;  // not told about it yet
        Remote& rm = f->second;
        if (rm.playerBaselineAt && tdiff(t, *rm.playerBaselineAt) < 0) continue;
        if (rm.stale) {
            logf("player %u (%s): news again after %llu s: shown again", net, rm.name.c_str(),
                 (unsigned long long)((now - rm.staleSince) / 1000));
            rm.stale = false;
            rm.samples.clear();
            rm.events.clear();
            rm.teleports.clear();
            blend::reset(rm.blend);
            rm.nextSpawnTry = now;
        }
        bool fresh = pushSample(rm, t, p, 64);
        rm.lastSeen = now;
        if (fresh && rm.samples.back().first == t) newer.add(net);
    }
    if (g_clock.have && !jitter::ownStall(g_passGap, jitterParams())) {
        uint32_t sn = sharedNow(now);
        jitter::Params k = jitterParams();
        for (uint16_t net : newer.ids) {
            auto f = g_remotes.find(net);
            if (f == g_remotes.end() || f->second.localClock || f->second.samples.empty()) continue;
            g_lateness[f->second.owner].add(tdiff(sn, f->second.samples.back().first), now, k.window);
        }
    }
}

void onDatagram(const uint8_t* b, size_t n, uint64_t now) {
    if (n < 3 || b[0] != 'V' || b[1] != 'M') return;
    // We left, or were put out: the server is well and what it sent before still comes. Nothing of it is ours.
    if (g_leftByChoice || g_lost.out) return;
    std::vector<uint8_t> unwrapped;
    if (b[2] == TOKEN_WRAP) {
        uint32_t tok = 0;
        if (!wire::unwrapToken(b, n, tok, unwrapped)) return;
        if (!g_tokens.takes(tok, g_sessionToken.load(std::memory_order_relaxed), now)) return;
        b = unwrapped.data();
        n = unwrapped.size();
        if (n < 3) return;
    }
    g_lastHeard = now;
    if (b[2] == 13 /* INFO_REPLY */) return freeroam::onInfo(b, n);
    if (b[2] == voice::kVoiceFrom) {
        Reader v{b + 3, n - 3};
        uint16_t from = v.get<uint16_t>(), seq = v.get<uint16_t>();
        float range = v.get<float>();
        std::vector<uint8_t> data = v.bytes();
        if (v.ok) g_voice.onFrom(from, seq, range, data.data(), data.size(), now);
        return;
    }
    if (b[2] == voice::kVoiceAck) {
        Reader v{b + 3, n - 3};
        uint16_t seq = v.get<uint16_t>(), heardBy = v.get<uint16_t>();
        uint8_t flags = v.get<uint8_t>();
        if (v.ok) g_voice.onAck(seq, heardBy, flags, now);
        return;
    }
    Reader r{b + 3, n - 3};
    switch (b[2]) {
    case GLOBAL_BLIPS: {
        ++g_globalBlipsReceived;
        if (!g_srvGlobalBlips) break;
        globalblips::Packet packet;
        if (!globalblips::parse(b, n, packet)) {
            ++g_globalBlipsErrors;
            break;
        }
        switch (g_globalBlipPositions.accept(packet, now)) {
        case globalblips::ApplyResult::Applied: ++g_globalBlipsApplied; break;
        case globalblips::ApplyResult::Invalid: ++g_globalBlipsErrors; break;
        case globalblips::ApplyResult::Ignored:
        case globalblips::ApplyResult::Pending: break;
        }
        break;
    }
    case WELCOME: {
        uint16_t id = r.get<uint16_t>();
        r.get<uint16_t>();  // tick rate
        uint64_t serverMs = r.get<uint64_t>();
        if (!r.ok) break;
        if (r.n >= 8) {  // the session number of the HELLO it answers (an older server sends none)
            uint64_t session = r.get<uint64_t>();
            if (session != g_session) {
                logf("welcome: for an earlier start of ours (id %u): not taken", id);
                break;
            }
        }
        g_lastFromServer = now;
        g_everJoined = true;
        g_connecting.clear();
        if (g_myId != id) {
            g_myId = id;
            g_logJoined = true;
            if (g_log) writeLogOriginMarker(g_log);
            g_srvGlobalBlips = false;
            g_globalBlipPositions.reset();
            g_globalBlipsSent = g_globalBlipsReceived = g_globalBlipsApplied = g_globalBlipsErrors = 0;
            g_globalBlipsLogAt = now;
            // A new session: the server sends the resources again once we say we run scripts.
            scripts::reset();
            g_blob.clear();
            g_blobKind = 0;
            // Phase 0 (N1/N2/N3/N4/N12): reset transport caps and negotiate enabled switches via KIND_HELLO_NET (41).
            g_netCaps = 0;
            g_sessionToken.store(0, std::memory_order_relaxed);
            g_tokens.welcomed = now;
            g_quantDec.reset();
            g_relSend.rtoMode = true;
            g_relSend.fastRetransmit = true;
            g_netWant = NET_PLAYER_BASELINE | NET_BATCH | NET_QUANT | NET_PACKED | NET_TOKEN;
            sendBlob(41, {g_netWant});
            platesync::reset();
            sendBlob(KIND_HELLO_BLANK_PLATES, {});  // answered together with the next one
            sendBlob(KIND_HELLO_PLATES, {});     // before resource downloads
            sendBlob(55, streamRevision());      // KIND_HELLO_STREAM: the streamed files the launcher got (none: empty)
            sendBlob(56, {});                    // KIND_HELLO_STREAM_LIVE: tell us when they change (STREAM_CHANGED)
            sendBlob(14, {});                        // KIND_HELLO_LATENT: before the scripts, so none is sent whole
            if (scripts::caching()) {
                // KIND_HELLO_SEAL: a key of this session, so the file key does not come in the clear
                auto seal = scripts::sealHello();
                if (!seal.empty()) sendBlob(61, seal);
                sendBlob(32, {});                    // KIND_HELLO_CACHE: the files' hashes, not the files
            }
            if (scripts::javascript()) sendBlob(50, {});
            if (scripts::csharp()) sendBlob(51, {});
            sendBlob(1, {});                         // KIND_HELLO_SCRIPTS
            sendBlob(9, {});                     // KIND_HELLO_CHAT: send us chat lines
            ui::rosterReset();                   // until this server sends its list:
            sendBlob(roster::KIND_HELLO_PLAYERS, {});  // every player, for the player list
            sendBlob(globalblips::kHello, {});  // global map positions, if this server enables them
            ++g_globalBlipsSent;
            g_srvVehicles = false;               // until this server answers:
            g_srvParks = false;
            g_srvPushes = false;
            g_srvRams = false;
            g_srvVehHits = false;
            g_srvVehDoors = false;
            g_deferredVehicleGrants.clear();
            g_vehInfo.clear();
            g_netOwner.clear();
            sendBlob(10, {});                    // KIND_HELLO_VEHICLES: we take vehicles handed over
            sendBlob(KIND_HELLO_VEH_HITS, {});   // we tell a car's owner what we break on it, and break what we are told
            sendBlob(KIND_HELLO_VEH_DOORS, {});  // and the doors we open or shut on it
            tuningsync::hello();
            deformationsync::hello();
            csync::hello();                      // KIND_HELLO_COMBAT: we report hits and take hurts
            gesync::reset();                    // KIND_HELLO_DAMAGE goes once a script listens
            drops::hello();                      // KIND_HELLO_DROPS: weapons on the ground
            logsend::hello();                    // KIND_HELLO_LOGS: we can send our log
            integrity::stop();                   // until this server asks:
            sendBlob(integrity::KIND_HELLO_INTEGRITY, {integrity::kCapLayer});  // we can say which program files the game has
            npcsync::hello();                    // KIND_HELLO_NPCS: we share the people near us
            wsync::reset();
            wsync::hello();                      // KIND_HELLO_WORLD: the server's clock and weather
            objsync::hello();                    // KIND_HELLO_OBJECTS (S4)
            movedsync::reset();                  // ... which says OBJ_MOVED too (W6)
            doorsync::reset();                   // ... and DOOR (W7)
            propsync::hello();                   // KIND_HELLO_PROPS: props of scripts, for everyone (W13)
            pedactivity::reset();                // S5
            trafficsync::hello();                // KIND_HELLO_TRAFFIC (S13-S16)
            crimesync::hello();                  // KIND_HELLO_CRIME (S17-S21)
            polishsync::reset();                 // S22-S31
            carry::hello();
            gearsync::hello();
            lookat::hello();
            grimesync::hello();
            typingsync::hello();
            ridesync::hello();
            heldbysync::hello();
            emotesync::hello();
            effectsync::hello();
            unseensync::hello();
            indoorsync::hello();
            towsync::hello();
            fuelsync::hello();
            trainsync::hello();                  // KIND_HELLO_TRAINS (K7)
            if (!g_clock.have) {
                g_clock.offset = static_cast<int64_t>(serverMs) - static_cast<int64_t>(now);
                g_clock.have = true;
                char clockData[160];
                std::snprintf(clockData, sizeof clockData,
                              "{\"offset_ms\":%lld,\"server_ms\":%u,\"rtt_ms\":%d}", static_cast<long long>(g_clock.offset),
                              serverMs, g_clock.rttMs);
                trace::emit(trace::Level::Info, "net", "clock.sync", "server clock synced", clockData);
            }
            g_sentModel = 0;  // tell this server our model
            g_sentVeh = -1;
            g_sentWeapon = ~0ull;
            g_sentHealth = INT32_MIN;
            osync::reset();  // our clothes to this server, and copies anew
            g_reclaim.clear();
            for (auto& [local, mv] : g_myVehicles) {  // and our vehicles: back under their old entity, else anew
                uint16_t was = mv.net;
                mv.net = 0;
                mv.modelSent = false;
                if (was && was < 0xFF00) {
                    g_reclaim[was] = Reclaim{local, now};
                    logf("our vehicle %u was entity %u: asking for it back before claiming it anew", local, was);
                    continue;
                }
                claimAnew(local);
            }
            logf("welcome: we are player %u", id);
        }
        break;
    }
    case REFUSE: {
        std::string why = r.str();
        if (r.ok && r.n >= 2) {  // then the whole reason (an older server sends none)
            const size_t len = r.get<uint16_t>();
            if (len && len <= r.n && len <= 512) why.assign(reinterpret_cast<const char*>(r.p), len);
        }
        if (!r.ok) break;
        if (why.empty()) why = "The server gave no reason.";  // empty would mean not refused, and we would join again
        if (g_refused != why) logf("refused: %s", why.c_str());
        g_refused = why;
        g_connecting.clear();
        break;
    }
    case CONNECTING: {  // not let in yet (playerConnecting): the session of our HELLO, then a text
        const uint64_t session = r.get<uint64_t>();
        const size_t len = r.get<uint16_t>();
        if (!r.ok || session != g_session || g_myId >= 0 || !g_refused.empty() || len > r.n || len > 512) break;
        std::string text(reinterpret_cast<const char*>(r.p), len);
        if (g_connecting != text) {
            logf("connecting: %s", text.c_str());
            scripts::loadscreenMessage(loadscreen::connectingMessage(text));  // the server's loading screen says it
        }
        g_connecting = std::move(text);
        break;
    }
    case CARD:
        if (g_myId < 0 && g_refused.empty()) g_card.on(b + 3, n - 3, g_session);
        break;
    case PONG: {
        uint64_t t = r.get<uint64_t>(), serverMs = r.get<uint64_t>();
        bool forClock = true;
        if (r.ok) {
            std::lock_guard<std::mutex> l(g_pingMu);
            forClock = g_pings.answered(t, now);
        }
        if (r.ok && forClock) g_clock.onPong(t, serverMs, now);
        g_lastPong = now;
        break;
    }
    case SNAPSHOT: {
        g_lastFromServer = now;
        r.get<uint32_t>();  // server tick
        uint8_t count = r.get<uint8_t>();
        static std::vector<wire::QuantEntry> entries;
        entries.clear();
        for (int i = 0; i < count && r.ok; ++i) {
            wire::QuantEntry e;
            e.net = r.get<uint16_t>();
            e.t = r.get<uint32_t>();
            e.pose = r.pose();
            if (r.ok) entries.push_back(e);
        }
        if (r.ok && r.n >= 2 && r.p[0] == SNAP_SPIN) {
            r.get<uint8_t>();
            uint8_t spins = r.get<uint8_t>();
            for (int i = 0; i < spins && r.ok; ++i) {
                uint8_t at = r.get<uint8_t>();
                float sp[3];
                r.spin(sp);
                if (!r.ok || at >= entries.size()) continue;
                entries[at].pose.hasSpin = true;
                std::memcpy(entries[at].pose.spin, sp, sizeof sp);
            }
        }
        // N1: optional piggybacked ACK tail (SNAP_ACK).
        if (r.ok && r.n >= 9 && r.p[0] == SNAP_ACK) {
            r.get<uint8_t>();
            uint32_t upto = r.get<uint32_t>(), mask = r.get<uint32_t>();
            if (r.ok) g_relSend.onAck(upto, mask, now);
        }
        applySnapshotEntries(entries, now);
        break;
    }
    case SNAPSHOT_PACKED:
    case SNAPSHOT_QUANT: {
        g_lastFromServer = now;
        static std::vector<wire::QuantEntry> qentries;
        uint32_t qtick = 0, qUpto = 0, qMask = 0;
        bool hasAck = false;
        if (g_quantDec.decode(b, n, qtick, hasAck, qUpto, qMask, qentries)) {
            if (hasAck) g_relSend.onAck(qUpto, qMask, now);
            applySnapshotEntries(qentries, now);
        }
        break;
    }
    case REL: {
        g_lastFromServer = now;
        uint32_t seq = r.get<uint32_t>();
        Item it = r.item();
        if (!r.ok) break;
        for (const Item& got : g_relRecv.onRel(seq, std::move(it), now)) onItem(got, now);
        break;
    }
    case REL_BATCH: {
        g_lastFromServer = now;
        uint32_t ackUpto = r.get<uint32_t>(), ackMask = r.get<uint32_t>();
        uint8_t count = r.get<uint8_t>();
        if (!r.ok) break;
        g_relSend.onAck(ackUpto, ackMask, now);
        for (uint8_t i = 0; i < count && r.ok; ++i) {
            uint32_t seq = r.get<uint32_t>();
            Item it = r.item();
            if (!r.ok) break;
            for (const Item& got : g_relRecv.onRel(seq, std::move(it), now)) onItem(got, now);
        }
        break;
    }
    case ACK: {
        uint32_t upto = r.get<uint32_t>(), mask = r.get<uint32_t>();
        if (r.ok) g_relSend.onAck(upto, mask, now);
        break;
    }
    default:
        break;
    }
}

void receiveAll(uint64_t now) {
    uint8_t buf[1500];
    for (int i = 0; i < 256; ++i) {
        int n = recv(g_sock, reinterpret_cast<char*>(buf), sizeof buf, 0);
        if (n <= 0) break;
        ++g_net.got;
        g_net.gotBytes += static_cast<uint64_t>(n);
        g_traffic.got(static_cast<size_t>(n));
        onDatagram(buf, static_cast<size_t>(n), now);
    }
}

// ---- interpolation ------------------------------------------------------------------------------
// Angles are radians in this build (headings, and the rotations GET_ENTITY_ROTATION gives). This used to wrap in
// degrees: a slightly negative pitch (-0.02) came out as 359.98, which SET_ENTITY_ROTATION took as 359.98 rad =
// 1.84 rad (105 degrees): a remote car stood on its tail whenever its pitch was below zero (2026-12-10, 19:58).
float angleLerp(float a, float b, float t) {
    float d = std::remainder(b - a, 6.2831853f);  // the short way round, in (-pi, pi]
    return a + d * t;
}

// Where the remote is drawn now on its timeline: its delay behind the shared clock
// (the mirror: `mirror_delay_ms` behind our own clock).
// That is its own delay (jitter.h), never under vimp_delay_ms.
// Until it has one, a sender whose poses come further apart than ours (a person shared at npc_rate 10) is
// drawn that much further behind (jitter::Interval), so its timeline does not run past its newest pose between two
// of them; the adaptive delay already counts each sender's own interval (senderIntervalMs).
uint32_t renderTime(const Remote& rm, uint64_t now) {
    if (rm.localClock) return static_cast<uint32_t>(now - static_cast<uint64_t>(g_cfg.mirrorDelayMs));
    int d = rm.delay.ms >= 0 ? static_cast<int>(std::lround(rm.delay.ms))
                                                    : g_cfg.delayMs + rm.interval.extraMs(jitterParams());
    return sharedNow(now) - static_cast<uint32_t>(d);
}

// This remote's sender's own pose rate (jitter::senderInterval), from the times on the poses we keep of it.
int senderIntervalMs(const Remote& rm) {
    uint32_t times[24];
    size_t n = 0;
    for (size_t i = rm.samples.size() - std::min<size_t>(rm.samples.size(), 24); i < rm.samples.size(); ++i) times[n++] = rm.samples[i].first;
    return jitter::senderInterval(times, n);
}

// walk_order=straight: a new go-straight order only when it changes something (each order restarts the stride): the
// way turned past 20 deg, the copy is past half way to the last target, it is 1.5 m off the ordered line, 3 s passed,
// or the order no longer moves the copy (a stop, a placing, a jump or a stance cleared
// it): 0.6 s after it (1.3 s when setting off), the copy under 0.3 m/s while it should walk. Not
// GET_SCRIPT_TASK_STATUS: the probe logs never showed what a running go-straight order answers (only 7, from copies
// that stood). True: keep the order running.
bool keepStraight(Remote& rm, const float cur[3], float tx, float ty, float mbr, bool starting, uint64_t now) {
    float dx = tx - cur[0], dy = ty - cur[1], dl = std::sqrt(dx * dx + dy * dy);
    if (dl < 0.1f) return true;
    float nx = dx / dl, ny = dy / dl;
    // The blend ratio is held every frame (drive), so a new one needs no new order.
    bool renew = !rm.psAt || now - rm.psAt > 3000;
    int why = !rm.psAt ? 0 : 1;
    if (!renew) {
        float cosA = nx * rm.psDir[0] + ny * rm.psDir[1];
        float ox = rm.psTarget[0] - cur[0], oy = rm.psTarget[1] - cur[1];
        float along = ox * rm.psDir[0] + oy * rm.psDir[1];
        float lateral = std::fabs(ox * rm.psDir[1] - oy * rm.psDir[0]);
        // 20 deg; less than renewWhenLeft of the horizon left (40 % of it)
        float sp = entity_view::speed(rm.ped);
        // (not one that has only just been told to go and has not left yet: gait.h, leaveToSetOff)
        bool turned = cosA < std::cos(g_cfg.straightTurnDeg * 0.01745329252f) && !gait::leaveToSetOff(sp, now - rm.psAt, cosA), nearEnd = along < gait::renewWhenLeft(gait::horizon(sp));
        renew = turned || nearEnd || lateral > 1.5f;
        why = turned ? 2 : (nearEnd ? 3 : 4);
    }
    // An order given at a walk while its player sets off (the first one goes at the first poses, 0.7 m/s) is not
    // sped up by the blend ratio held every frame: the copy walked on at 0.6-1.7 m/s for 2 s while its player ran
    // 4 m/s, fell 4.5 m behind and was placed (synctest 19-12, run and sprint lanes, at the start of every leg). A new
    // order once the pace it needs is half a gait over a walk's order (a run's takes any pace held).
    if (!renew && gait::orderTooSlow(rm.psMbr, mbr)) {
        renew = true;
        why = 6;
    }
    if (!renew && mbr > 0.2f && gait::orderDead(entity_view::speed(rm.ped), now - rm.psAt, starting)) {
        renew = true;
        ++rm.psDead;
        why = 5;
    }
    if (!renew) { ++rm.psKept; return true; }
    ++rm.psWhy[why];
    rm.psTarget[0] = tx; rm.psTarget[1] = ty; rm.psDir[0] = nx; rm.psDir[1] = ny; rm.psMbr = mbr; rm.psAt = now;
    ++rm.psGiven;
    return false;
}

// How far past the render time a target may look without going past the newest pose (no guess).
uint32_t aheadRoom(const Remote& rm, uint64_t now, uint32_t wanted) {
    if (rm.samples.empty()) return wanted;
    int32_t room = tdiff(rm.samples.back().first, renderTime(rm, now));
    if (room <= 0) return 0;
    return std::min(wanted, static_cast<uint32_t>(room));
}

// Once a frame, for every remote: its delay toward what its sender's poses need.
void delayStep(Remote& rm, uint64_t now) {
    if (rm.localClock) return;
    jitter::Params k = jitterParams();
    k.intervalMs = senderIntervalMs(rm);  // its own rate, not ours (mixed clients on one server)
    auto f = g_lateness.find(rm.owner);
    float target = static_cast<float>(f != g_lateness.end() ? f->second.target(k) : k.minMs);
    rm.delay.step(target, now, k);
}

// The MOTION nodes the timeline has reached become the state the stances act on (anim.h).
void motionStep(Remote& rm, uint64_t now) {
    size_t waiting = rm.motionQ.size();
    anim::motionDue(rm.motionQ, renderTime(rm, now), now, rm.motionShown);
    if (rm.motionQ.size() != waiting) rm.haveMotionShown = true;
}

// The pose at timeline time `t`: between the samples around it (on a Hermite curve, interp.h), or
// the last one carried forward to a bounded point. See the generic replay model in proto/src/timeline.rs.
bool poseAt(const Remote& rm, uint32_t t, Pose& out) {
    if (rm.samples.empty()) return false;
    const auto& last = rm.samples.back();
    if (tdiff(t, last.first) >= 0) {
        int32_t ms = tdiff(t, last.first);
        out = last.second;
        if (rm.kind == ENTITY_VEHICLE) {
            // A car (drawn in the present, carTime): carried on with its velocity turning at its spin up to
            // car_predict_ms past its newest pose, then braking to a stop (interp::carryOn). Its heading turns on with it
            // (its spin); its pitch and roll, which rock on its springs, are held. interp_test, the recorded drive: a
            // heading guessed one pose ahead was 0.054 rad off held, 0.011 run on.
            float rate = last.second.hasSpin ? last.second.spin[2] : 0.0f;
            if (!std::isfinite(rate) || std::fabs(rate) > interp::kMaxTurnRate) rate = 0.0f;
            float dt = static_cast<float>(ms) / 1000.0f, h = static_cast<float>(g_cfg.carPredictMs) / 1000.0f;
            // Its driver's speeding up or braking over its last 100 ms of poses goes on for a moment too.
            float accel = 0.0f;
            for (size_t i = rm.samples.size() - 1; i-- > 0;) {
                const float back = static_cast<float>(tdiff(last.first, rm.samples[i].first)) / 1000.0f;
                if (back < 0.09f) continue;
                accel = interp::forwardAccel(rm.samples[i].second.vel, last.second.vel, back);
                break;
            }
            // Its place, velocity and turn from its last poses, not from the newest alone (interp::steady).
            float from[3], going[3];
            std::memcpy(from, last.second.pos, sizeof from);
            std::memcpy(going, last.second.vel, sizeof going);
            interp::Fix fixes[24];
            size_t n = 0;
            // Well tilted, its heading says little of how it turns: its Z angle does (interp::yawOf).
            const bool leans = interp::tilted(last.second.rot);
            const auto turnedTo = [&](const Pose& q) { return leans ? interp::yawOf(q.heading, q.rot[0], q.rot[1], q.vel) : q.heading; };
            if (leans) {
                out.yaw = turnedTo(last.second);
                out.hasYaw = true;
                rate = 0.0f;
                for (size_t i = rm.samples.size() - 1; i-- > 0;) {
                    const float back = static_cast<float>(tdiff(last.first, rm.samples[i].first)) / 1000.0f;
                    if (back < 0.09f) continue;
                    if (back < 0.5f) rate = std::remainder(out.yaw - turnedTo(rm.samples[i].second), interp::kTwoPi) / back;
                    break;
                }
                if (!(std::fabs(rate) <= interp::kMaxTurnRate)) rate = 0.0f;
            }
            for (size_t i = rm.samples.size(); i-- > 0 && n < 24;) {
                const float ago = static_cast<float>(tdiff(last.first, rm.samples[i].first)) / 1000.0f;
                if (ago > interp::kSteadyS) break;
                if (!rm.teleports.empty() && tdiff(rm.samples[i].first, rm.teleports.back()) < 0) break;
                interp::Fix& f = fixes[n++];
                f.ago = ago;
                f.heading = turnedTo(rm.samples[i].second);
                std::memcpy(f.pos, rm.samples[i].second.pos, sizeof f.pos);
                std::memcpy(f.vel, rm.samples[i].second.vel, sizeof f.vel);
            }
            interp::steady(fixes, n, from, going, rate);
            interp::carryOn(from, going, rate, dt, h, out.pos, out.vel, accel);
            float turned = rate * std::min(dt, h);
            if (std::fabs(turned) > interp::kMaxTurn) turned = turned > 0.0f ? interp::kMaxTurn : -interp::kMaxTurn;
            out.heading += turned;
            if (leans) {
                out.yaw += turned;
                out.heading = interp::headingOf(out.yaw, out.rot[0], out.rot[1]);
            }
            return true;
        }
        // NPC and other timelines keep their existing prediction. The player
        // follower must receive the derivative of its bounded target.
        const int32_t cap = g_cfg.pedRunOnMs;
        if (rm.kind == ENTITY_PLAYER && ms > 0) {
            interp::pedCarry(last.second.pos, last.second.vel, ms / 1000.0f, cap / 1000.0f, out.pos, out.vel);
            if (ms >= cap) out.flags &= static_cast<uint8_t>(~3u);  // no stale locomotion gait
        } else {
            const float dt = static_cast<float>(ms > cap ? cap : ms) / 1000.0f;
            for (int k = 0; k < 3; ++k) out.pos[k] += last.second.vel[k] * dt;
        }
        return true;
    }
    if (tdiff(t, rm.samples.front().first) <= 0) {
        out = rm.samples.front().second;
        return true;
    }
    for (size_t i = rm.samples.size() - 1; i > 0; --i) {
        const auto& a = rm.samples[i - 1];
        const auto& b = rm.samples[i];
        if (tdiff(t, a.first) >= 0) {
            // teleport_mark: a teleport between the two poses: the one before until that moment, then the one after.
            bool jumped = false;
            for (uint32_t tp : rm.teleports)
                if (blend::inSpan(a.first, b.first, tp)) {
                    out = tdiff(t, tp) >= 0 ? b.second : a.second;
                    jumped = true;
                    break;
                }
            if (jumped) return true;
            int32_t span = tdiff(b.first, a.first);
            float f = static_cast<float>(tdiff(t, a.first)) / static_cast<float>(span > 0 ? span : 1);
            out = b.second;
            // A curve through both poses with their velocities (interp.h); a span it does not trust, straight.
            if (!interp::hermite(a.second.pos, a.second.vel, b.second.pos, b.second.vel,
                                                         static_cast<float>(span) / 1000.0f, f, out.pos, out.vel))
                for (int k = 0; k < 3; ++k) {
                    out.pos[k] = a.second.pos[k] + (b.second.pos[k] - a.second.pos[k]) * f;
                    out.vel[k] = a.second.vel[k] + (b.second.vel[k] - a.second.vel[k]) * f;
                }
            // Both poses with their spin: the angles on the same kind of curve, the spins as tangents.
            bool spun = a.second.hasSpin && b.second.hasSpin;
            if (spun) {
                const Pose &pa = a.second, &pb = b.second;
                float spanS = static_cast<float>(span) / 1000.0f;
                out.rot[0] = interp::hermiteAngle(pa.rot[0], pa.spin[0], pb.rot[0], pb.spin[0], spanS, f, &out.spin[0]);
                out.rot[1] = interp::hermiteAngle(pa.rot[1], pa.spin[1], pb.rot[1], pb.spin[1], spanS, f, &out.spin[1]);
                out.heading = interp::hermiteAngle(pa.heading, pa.spin[2], pb.heading, pb.spin[2], spanS, f, &out.spin[2]);
            } else {
                out.heading = angleLerp(a.second.heading, b.second.heading, f);
                out.rot[0] = angleLerp(a.second.rot[0], b.second.rot[0], f);
                out.rot[1] = angleLerp(a.second.rot[1], b.second.rot[1], f);
                for (int k = 0; k < 3 && spun; ++k) out.spin[k] = a.second.spin[k] + (b.second.spin[k] - a.second.spin[k]) * f;
            }
            if (rm.kind == ENTITY_VEHICLE && (interp::tilted(a.second.rot) || interp::tilted(b.second.rot))) {
                const Pose &pa = a.second, &pb = b.second;
                out.yaw = angleLerp(interp::yawOf(pa.heading, pa.rot[0], pa.rot[1], pa.vel),
                                    interp::yawOf(pb.heading, pb.rot[0], pb.rot[1], pb.vel), f);
                out.hasYaw = true;
                out.heading = interp::headingOf(out.yaw, out.rot[0], out.rot[1]);
            }
            out.hasSpin = spun;
            out.flags = rm.kind == ENTITY_PLAYER
                ? interp::playerFlags(a.second.flags, b.second.flags, f, t, b.first)
                : (f < 0.5f ? a.second.flags : b.second.flags);
            return true;
        }
    }
    out = rm.samples.front().second;
    return true;
}

Vector3 vec(float x, float y, float z) {
    Vector3 v;
    v.x = x;
    v.y = y;
    v.z = z;
    return v;
}

// ---- our own state ------------------------------------------------------------------------------
// Pose flags (protocol v1 left them 0, so an old client simply ignores them):
// bits 0-1 gait (0 still, 1 walk, 2 run, 3 sprint), 2 jumping, 3 falling or ragdoll, 4 ducking,
// 5 in a vehicle, 6 swimming, 7 climbing.
enum : uint8_t {
    GAIT_MASK = 3, F_JUMP = 1 << 2, F_FALL = 1 << 3, F_DUCK = 1 << 4, F_VEHICLE = 1 << 5, F_SWIM = 1 << 6,
    F_CLIMB = 1 << 7,
};

// GET_ENTITY_MODEL: natives.h types it as a 32-bit Hash, but GTA VI's model keys are 64-bit.
uint64_t modelOf(Entity e) {
    // Unlike the Lua wrapper, this core query has always submitted even an
    // empty reference; retain that ordering instead of introducing a new gate.
    const auto natives = vimp::gamehost::game_natives();
    return natives.read_model ? natives.read_model({e.a, e.b}) : 0;
}

// Adapt the existing SDK value types at the call boundary, preserving both
// entity cells and the fourth vector lane without aliasing either structure.
BOOL spawnGameEntity(vimp::gamehost::SpawnKind kind, uint64_t model, Vector3 pos, float heading, Entity* out) {
    const auto result = vimp::gamehost::spawn_entity({kind, model, {pos.x, pos.y, pos.z, pos._w}, heading},
                                                     {out->a, out->b});
    *out = Entity{result.entity.first, result.entity.second};
    return result.status;
}

uint8_t stateFlags(Ped me) {
    uint8_t f = 0;
    if (TASK::IS_PED_SPRINTING(me)) f |= 3;
    else if (TASK::IS_PED_RUNNING(me)) f |= 2;
    else if (TASK::IS_PED_WALKING(me)) f |= 1;
    if (pedread::read(me, pedread::State::jumping)) f |= F_JUMP;
    if (pedread::read(me, pedread::State::falling) || pedread::read(me, pedread::State::ragdoll)) f |= F_FALL;
    // F_DUCK is set by duckWatch. The host's IS_PED_DUCKING (0x4A3A181499F79EF6) is _IS_PED_EFFECT_ACTIVE in
    // rage.tools, not a crouch, so it is not read here.
    if (pedread::read(me, pedread::State::in_any_vehicle)) f |= F_VEHICLE;
    if (pedread::read(me, pedread::State::swimming)) f |= F_SWIM;
    if (pedread::read(me, pedread::State::climbing)) f |= F_CLIMB;
    if (pedread::read(me, pedread::State::vaulting)) f |= F_CLIMB;  // a wall jumped over: the copy climbs it too
    return f;
}

std::string flagText(uint8_t f) {
    static const char* gait[] = {"still", "walk", "run", "sprint"};
    std::string s = gait[f & GAIT_MASK];
    if (f & F_JUMP) s += "+jump";
    if (f & F_FALL) s += "+fall";
    if (f & F_DUCK) s += "+crouch";
    if (f & F_VEHICLE) s += "+vehicle";
    if (f & F_SWIM) s += "+swim";
    if (f & F_CLIMB) s += "+climb";
    return s;
}

// ---- crouching: how we tell it in this build -------------------------------------------------------------------
// Neither native the table names for it tells it (crouch.h says what their handlers really do): IS_PED_DUCKING never
// said we crouched in a game (rage.tools: _IS_PED_EFFECT_ACTIVE), and GET_PED_CROUCH_MOVEMENT is an index of the ped
// in a group (rage.tools: _GET_PED_CURRENT_FORMATION_INDEX). So the crouch button tells it, and the head bone's drop
// checks it (duckWatch, crouch.h).
// The head bone's height over the ped's own position (crouch.h): false if this build or ped gives no head bone.
// The head bone. 0.3.3-beta.8 logs: GET_PED_BONE_INDEX(ped, 31086) (V's SKEL_Head tag) and
// GET_ENTITY_BONE_INDEX_BY_NAME(ped, "SKEL_Head") gave none (the table takes an int there, not a string). Tried in
// turn: the tags 31086 and 21030 (RDR2's SKEL_Head), the name's joaat, and else every bone index 0-199, keeping the
// highest one 0.4-1.0 m over the ped's position (the head, standing). Found once, standing still on foot.
bool guardedBoneOffset(Ped p, int bone, float& out) {
    __try {
        Vector3 b = ENTITY::GET_WORLD_POSITION_OF_ENTITY_BONE(p, bone);
        Vector3 at = entity_view::coords(p, FALSE);
        if ((b.x == 0 && b.y == 0 && b.z == 0) || !std::isfinite(b.z)) return false;
        if (std::hypot(b.x - at.x, b.y - at.y) > 0.6f) return false;
        out = b.z - at.z;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool guardedBoneIndex(Ped p, int how, int nameHash, int& out) {
    __try {
        if (how == 0) out = PED::GET_PED_BONE_INDEX(p, 31086);
        else if (how == 1) out = PED::GET_PED_BONE_INDEX(p, 21030);
        else out = ENTITY::GET_ENTITY_BONE_INDEX_BY_NAME(p, nameHash);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool findHeadBone(Ped p, int& bone, bool allowScan) {
    static const char* kHow[] = {"GET_PED_BONE_INDEX 31086", "GET_PED_BONE_INDEX 21030", "bone name joaat SKEL_Head",
                                 "bone name joaat skel_head"};
    for (int how = 0; how < 4; ++how) {
        int b = -1;
        float off = 0;
        int name = static_cast<int>(joaatName(how == 2 ? "SKEL_Head" : "skel_head"));
        if (guardedBoneIndex(p, how, name, b) && b >= 0 && guardedBoneOffset(p, b, off) && off > 0.4f && off < 1.0f) {
            bone = b;
            logf("crouch: head bone %d (%s), %.2f m over the ped standing", b, kHow[how], off);
            return true;
        }
    }
    if (!allowScan) { bone = -1; return false; }
    int best = -1, found = 0;
    float bestOff = 0;
    for (int b = 0; b < 200; ++b) {
        float off = 0;
        if (!guardedBoneOffset(p, b, off)) continue;
        ++found;
        if (off > 0.4f && off < 1.0f && off > bestOff) { best = b; bestOff = off; }
    }
    bone = best;
    if (best >= 0) logf("crouch: head bone %d (highest of %d bone indices read), %.2f m over the ped standing", best, found, bestOff);
    else logf("crouch: no head bone (%d bone indices read, none 0.4-1.0 m over the ped): the crouch button alone tells it", found);
    return best >= 0;
}
bool guardedHeadOffset(Ped p, int bone, float& out) {
    return bone >= 0 && guardedBoneOffset(p, bone, out);
}
bool guardedConfigFlag(Ped p, int i, bool& out) {
    __try {
        out = gta::invoke<BOOL>(0x376D4AEC811ACEE7ull, p, i) != 0;  // GET_PED_CONFIG_FLAG
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool guardedGettingIntoVehicle(Ped p, bool& out) {
    __try {
        out = pedread::read(p, pedread::State::entering_vehicle) != 0;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// The ped config flags (0..511, a part each frame) that change while on foot go to the
// log with the head's drop, so one crouch in a game shows whether the game keeps a flag for it ("crouch probe:").
// 120 lines at most; nothing is changed.
void crouchProbe(Ped me, bool onFoot, float drop, uint64_t now) {
    static bool broken = false;
    static uint8_t seen[512] = {};  // 0 unknown, 1 off, 2 on
    static int next = 0, lines = 0;
    static uint64_t started = 0;
    if (broken || lines >= 120) return;
    if (!started) started = now;
    for (int k = 0; k < 64; ++k, next = (next + 1) % 512) {
        bool v = false;
        if (!guardedConfigFlag(me, next, v)) {
            broken = true;
            logf("crouch probe: GET_PED_CONFIG_FLAG failed (guarded): off");
            return;
        }
        uint8_t now2 = v ? 2 : 1;
        if (seen[next] && seen[next] != now2 && onFoot && now - started > 5000 && lines < 120) {
            ++lines;
            logf("crouch probe: config flag %d %d -> %d, head %.2f m below standing%s", next, seen[next] - 1, now2 - 1, drop,
                 lines == 120 ? " (last probe line)" : "");
        }
        seen[next] = now2;
    }
}

// How we tell we crouch: the crouch button's taps turn it on and off, and the head's drop below standing (duckDropM)
// checks it (crouch.h). Without a head bone the button alone tells it. Every change of the head's drop past 0.15 m
// and of the result goes to the log ("crouch: ...").
uint8_t duckWatch(Ped me, uint8_t f, uint64_t now) {
    static crouch::Head head;
    static crouch::Toggle toggle;
    static int headBone = -2;
    static Ped headPed{};
    static uint64_t headModel = 0;
    static bool headSaid = false, enterBroken = false;
    const uint64_t model = modelOf(me);
    if (me != headPed || model != headModel) {
        if (headPed.valid()) g_duckTaps = 0;
        headPed = me;
        headModel = model;
        headBone = -2;
        head.reset();
        toggle = {};
        headSaid = false;
        g_duckOnByInput = false;
    }
    static int lastDuck = -1, lines = 0;
    static float lastDrop = -1;
    static uint64_t lastLine = 0;
    bool onFoot = !(f & (F_VEHICLE | F_JUMP | F_FALL | F_CLIMB | F_SWIM));
    bool gettingIn = false;
    if (onFoot && !enterBroken && !guardedGettingIntoVehicle(me, gettingIn)) {
        enterBroken = true;
        logf("crouch: IS_PED_GETTING_INTO_A_VEHICLE failed (guarded): getting in counts as on foot");
    }
    if (gettingIn) onFoot = false;
    float off = 0;
    // The head bone is looked for once, standing still on foot (its highest bone is the head then).
    if (headBone == -2 && onFoot && (f & GAIT_MASK) == 0 && !g_duckOnByInput) findHeadBone(me, headBone, true);
    bool haveHead = guardedHeadOffset(me, headBone, off);
    if (!haveHead && !headSaid && headBone != -2) {
        headSaid = true;
        logf("crouch: no head to read: the crouch button alone tells it");
    }
    bool headDuck = haveHead && head.step(off, onFoot, now, g_cfg.duckDropM);
    float drop = haveHead && head.have ? head.stand - off : 0;
    crouchProbe(me, onFoot, drop, now);
    {
        // The crouch button's taps (inputFrame reads them every frame), the head checking.
        int taps = g_duckTaps;
        g_duckTaps = 0;
        bool by = false;
        for (int i = 0; i < (taps ? taps : 1); ++i)
            by = toggle.step(i < taps, onFoot, g_sprintHeld, g_mySpeed, now, haveHead && head.have && (head.upright || headDuck), headDuck);
        g_duckOnByInput = by;
        if (onFoot && by) f |= F_DUCK;
        static int droppedSaid = 0;
        if (toggle.dropped != droppedSaid) {
            droppedSaid = toggle.dropped;
            logf("crouch: the crouch button said crouched but the head stayed up %d ms: taken as up (%d so far)",
                 static_cast<int>(crouch::kHeadCheckMs), toggle.dropped);
        }
    }
    bool duck = (f & F_DUCK) != 0;
    bool changed = static_cast<int>(duck) != lastDuck || (onFoot && std::fabs(drop - lastDrop) > 0.15f);
    if (changed && lines < 80 && now - lastLine >= 200) {
        ++lines;
        lastLine = now;
        logf("crouch: %s, head %.2f m over the ped (%.2f m below standing %.2f), %s%s", duck ? "CROUCHED" : "up", off, drop,
             head.stand, flagText(f).c_str(), lines == 80 ? " (last crouch line)" : "");
        lastDuck = duck;
        lastDrop = drop;
    }
    return f;
}

// The buttons that tell how we move (gait.h): INPUT_SPRINT, INPUT_JUMP and INPUT_DUCK (the joaat of V's names, as
// INPUT_VEH_EXIT already answers in this build). Their changes go to the log ("input: ..."), 120 lines at most, so a
// game shows whether this build answers them; the sprint button and the speed raise the gait we send.
bool guardedControl(Hash action, bool& out) {
    __try {
        out = PAD::IS_CONTROL_PRESSED(0, action) != 0;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
uint8_t inputGait(uint8_t f, float speed, uint64_t now) {
    static const Hash kSprint = static_cast<Hash>(joaatName("INPUT_SPRINT")), kJump = static_cast<Hash>(joaatName("INPUT_JUMP")),
                      kDuck = static_cast<Hash>(joaatName("INPUT_DUCK"));
    static bool broken = false;
    static int lines = 0, last = -1;
    bool sprint = false, jump = false, duck = false;
    if (!broken && !(guardedControl(kSprint, sprint) && guardedControl(kJump, jump) && guardedControl(kDuck, duck))) {
        broken = true;
        logf("input: IS_CONTROL_PRESSED failed (guarded): the buttons are not read");
    }
    int bits = (sprint ? 1 : 0) | (jump ? 2 : 0) | (duck ? 4 : 0);
    if (bits != last && lines < 120) {
        ++lines;
        logf("input: sprint %d jump %d duck %d, at %.1f m/s, the game says %s%s", (int)sprint, (int)jump, (int)duck, speed,
             flagText(f).c_str(), lines == 120 ? " (last input line)" : "");
    }
    last = bits;
    (void)now;
    if (f & (F_VEHICLE | F_SWIM | F_CLIMB | F_FALL)) return f;
    uint8_t g = gait::fromInput(f & GAIT_MASK, speed, sprint);
    return static_cast<uint8_t>((f & ~GAIT_MASK) | g);
}

// Models the game would not make this session: spawnPed holds the script up to 300 frames
// each time, so a model is tried once and then the fallback is used.
std::vector<uint64_t> g_badModels;
bool badModel(uint64_t m) { return std::find(g_badModels.begin(), g_badModels.end(), m) != g_badModels.end(); }

// The persistent-character natives (Jason and Lucia are "perschars" in this game: their outfit may be
// one of these). Their arguments are guessed, so each call is guarded: a crash here only loses the probe.
uint64_t guarded(uint64_t id, Entity a, bool withArg, bool& ok) {
    __try {
        ok = true;
        return withArg ? gta::invoke<uint64_t>(id, a) : 0;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        ok = false;
        return 0;
    }
}

void probePerschar(Ped me) {
    bool ok1 = false, ok2 = false, ok3 = false, ok4 = false;
    uint64_t pc = guarded(0xC2AFEF69CD5E1C47ull, me, true, ok1);  // _GET_PERSCHAR_INDEX_FROM_PED_INDEX(ped)
    uint64_t charHash = guarded(0xE14D40F7F7B2B95Dull, me, true, ok2);  // VI_GET_PERSCHAR_CHARACTER_HASH(ped)
    Entity pcE{};
    std::memcpy(&pcE, &pc, sizeof pc);
    uint64_t outfit = guarded(0x8213FCAC2369AA2Bull, pcE, true, ok3);  // _GET_PERSCHAR_OUTFIT(perschar)
    uint64_t name = guarded(0x39FE8C2E5FF208F9ull, pcE, true, ok4);    // _GET_PERSCHAR_MODEL_NAME(perschar)
    logf("probe: perschar index 0x%llX (%s), character hash 0x%llX (%s), outfit 0x%llX (%s), model name 0x%llX (%s)",
         (unsigned long long)pc, ok1 ? "ok" : "crashed", (unsigned long long)charHash, ok2 ? "ok" : "crashed",
         (unsigned long long)outfit, ok3 ? "ok" : "crashed", (unsigned long long)name, ok4 ? "ok" : "crashed");
    // The same, with the character hash in place of the index (the natives may take either).
    Entity chE{};
    std::memcpy(&chE, &charHash, sizeof charHash);
    uint64_t outfit2 = guarded(0x8213FCAC2369AA2Bull, chE, true, ok3);
    logf("probe: outfit by character hash 0x%llX (%s)", (unsigned long long)outfit2, ok3 ? "ok" : "crashed");
}

// ---- natives probe (hito 2) ----------------------------------------------------------------------
// For the first 20 s in the world, twice a second, what each state native answers about us: shows
// which of them this build implements and what they mean, before the sync relies on them.
void probe(Ped me, uint64_t now) {
    static uint64_t start = 0, last = 0;
    static bool done = false;
    if (done || !g_cfg.probe) return;
    if (!start) {
        start = now;
        struct { const char* name; uint64_t id; } ids[] = {
            {"GET_ENTITY_MODEL", 0x6DEF2C9A2589560Cull}, {"IS_PED_WALKING", 0xD464F8E521B3E7B4ull},
            {"IS_PED_RUNNING", 0xE890D75D3AD79003ull}, {"IS_PED_SPRINTING", 0xD3F03E97A81BA832ull},
            {"IS_PED_JUMPING", 0xFF5F4068312543A6ull}, {"IS_PED_CLIMBING", 0xB74019DCAC1734B0ull},
            {"IS_PED_FALLING", 0x0E3B205C046D5EFDull}, {"IS_PED_RAGDOLL", 0xA7E3A4AAB81B1688ull},
            {"_IS_PED_EFFECT_ACTIVE", 0x4A3A181499F79EF6ull}, {"IS_PED_SWIMMING", 0xED6A4B3D621CD89Cull},
            {"IS_PED_IN_ANY_VEHICLE", 0xE2DA35F466854298ull}, {"IS_PED_SHOOTING", 0x32F80E5ECB9E97D7ull},
            {"IS_PED_IN_MELEE_COMBAT", 0xE152AEA6B1DF64D3ull}, {"GET_ENTITY_HEALTH", 0x158C3F087DC97878ull},
            {"GET_ENTITY_SPEED", 0x5ACC207E04945AEFull}, {"VI_GET_SECONDARY_PLAYER_PED", 0xDA47D31E9BE29968ull},
            {"GET_VEHICLE_PED_IS_USING", 0xE5D157829F6B52FEull}, {"TASK_JUMP", 0xFB1F984EF51BF79Eull},
            {"SET_PED_DESIRED_MOVE_BLEND_RATIO", 0x8E96ED3AE167D537ull},
        };
        std::string have, missing;
        for (auto& n : ids) (vimp::gamehost::has_native({n.id}) ? have : missing) += std::string(" ") + n.name;
        logf("probe: natives found:%s", have.c_str());
        if (!missing.empty()) logf("probe: natives NOT in this build:%s", missing.c_str());
        Entity second = gta::invoke<Entity>(0xDA47D31E9BE29968ull);
        probePerschar(me);
        logf("probe: our model 0x%016llX; the other protagonist %s, model 0x%016llX", (unsigned long long)modelOf(me),
             second.valid() ? "exists" : "absent", second.valid() ? (unsigned long long)modelOf(second) : 0ull);
    }
    if (now - start > 20000) {
        done = true;
        logf("probe: done (walk, run, jump, duck and get in a car during those 20 s to see every flag)");
        return;
    }
    if (now - last < 500) return;
    last = now;
    Entity veh = gta::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE);
    logf("probe: speed %.2f health %d flags %s | walk %d run %d sprint %d jump %d climb %d fall %d ragdoll %d effect %d swim %d veh %d (model 0x%016llX) shoot %d melee %d",
         entity_view::speed(me), ENTITY::GET_ENTITY_HEALTH(me), flagText(stateFlags(me)).c_str(),
         (int)TASK::IS_PED_WALKING(me), (int)TASK::IS_PED_RUNNING(me), (int)TASK::IS_PED_SPRINTING(me),
         (int)pedread::read(me, pedread::State::jumping), (int)pedread::read(me, pedread::State::climbing), (int)pedread::read(me, pedread::State::falling),
         (int)pedread::read(me, pedread::State::ragdoll), (int)pedread::read(me, pedread::State::ducking), (int)pedread::read(me, pedread::State::swimming),
         (int)pedread::read(me, pedread::State::in_any_vehicle),
         veh.valid() ? (unsigned long long)modelOf(veh) : 0ull, (int)pedread::read(me, pedread::State::shooting),
         (int)pedread::read(me, pedread::State::in_melee));
}

// ---- recording (hito 2) --------------------------------------------------------------------------
FILE* g_rec = nullptr;
void recordPose(uint64_t now, const Pose& p, uint64_t model) {
    if (!g_cfg.record && !trace::enabled()) return;
    if (trace::enabled()) {
        uint32_t srv = 0;
        const bool haveSrv = logServerTime(srv);
        char data[384];
        std::snprintf(data, sizeof data,
                      "{\"t_wall_ms\":%llu,\"t_srv_ms\":%u,\"have_srv\":%s,\"x\":%.3f,\"y\":%.3f,\"z\":%.3f,\"heading\":%.2f,"
                      "\"vx\":%.3f,\"vy\":%.3f,\"vz\":%.3f,\"flags\":%u,\"model\":\"0x%016llX\"}",
                      (unsigned long long)now, haveSrv ? srv : 0u, haveSrv ? "true" : "false", p.pos[0], p.pos[1], p.pos[2],
                      p.heading, p.vel[0], p.vel[1], p.vel[2], p.flags, (unsigned long long)model);
        trace::samplePose(now, srv, haveSrv, data);
    }
    if (!g_cfg.record) return;
    if (!g_rec) {
        std::string safe;
        for (char c : g_cfg.name) safe += (isalnum(static_cast<unsigned char>(c)) || c == '-' || c == '_') ? c : '_';
        const bool csv = trace::csvCompat();
        if (csv) {
            g_rec = _fsopen((g_dir + "vimp-rec-" + safe + ".csv").c_str(), "w", _SH_DENYNO);
            if (!g_rec) return;
            fprintf(g_rec, "t_ms,x,y,z,heading,vx,vy,vz,flags,model\n");
        }
        logf("record: %s vimp-rec-%s.csv", csv ? "writing" : "samples in trace only (trace_csv=1 for csv)", safe.c_str());
    }
    if (!g_rec) return;
    fprintf(g_rec, "%llu,%.3f,%.3f,%.3f,%.2f,%.3f,%.3f,%.3f,%u,0x%016llX\n", (unsigned long long)now, p.pos[0],
            p.pos[1], p.pos[2], p.heading, p.vel[0], p.vel[1], p.vel[2], p.flags, (unsigned long long)model);
    static uint64_t lastFlush = 0;
    if (now - lastFlush > 1000) { fflush(g_rec); lastFlush = now; }
}

void feedMirror(uint64_t now, Pose p, uint64_t model) {
    if (!g_cfg.mirror) return;
    Remote& rm = g_remotes[kMirrorId];
    if (rm.firstSeen == 0) {
        rm.firstSeen = now;
        rm.name = "espejo";
        rm.playerSpawn.begin(++g_playerOccurrences);
        rm.model = model;
        rm.haveInfo = true;
        rm.localClock = true;
        logf("mirror: on, %d ms behind, %.1f %.1f m aside, model 0x%016llX", g_cfg.mirrorDelayMs, g_cfg.mirrorOffset[0],
             g_cfg.mirrorOffset[1], (unsigned long long)model);
    }
    p.pos[0] += g_cfg.mirrorOffset[0];
    p.pos[1] += g_cfg.mirrorOffset[1];
    pushSample(rm, static_cast<uint32_t>(now), p, 200);  // 10 s at 20 Hz: room for the delay
    rm.lastSeen = now;
}

// ---- remote peds --------------------------------------------------------------------------------
// REMOVE_BLIP takes the address of the variable that holds the blip, and clears it (a cell of our own).
bool guardedRemoveBlip(int blip) {
    alignas(16) int64_t cell[8] = {blip};
    __try {
        gta::invoke<void>(0xB8555AB50D3C3625ull, reinterpret_cast<Any>(cell));  // REMOVE_BLIP
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// The map blip on a copy (blips.h), taken off before the copy goes.
void dropBlip(Remote& rm) {
    if (rm.blip) guardedRemoveBlip(rm.blip);
    rm.blip = 0;
    rm.blipPed = Ped{};
}

void forgetBodyPlayback(Remote& rm) {
    anim::forgetPersistentTasks(rm.stance, rm.chute, rm.scenario);
    rm.chuteOpening = {};
    rm.chuteCanopy = Entity{};
    // These observations belong to the materialized body's skeleton, not the
    // player ID. In particular a fallback must not survive a model swap.
    rm.crouchBone = -2;
    rm.crouchWay = 0;
    rm.crouchChecked = false;
    rm.crouchTask = 0;
    rm.crouchTaskOn = false;
    rm.crouchTaskFails = 0;
    rm.crouchTaskCheckAt = rm.crouchTaskCheckUntil = 0;
    rm.crouchVerify = {};
    rm.crouchHold = {};
    rm.crouchAgain = 0;
    rm.crouchState = 0;
    rm.crouchAt = rm.crouchCheckAt = rm.crouchCheckUntil = 0;
    rm.crouchHeadBefore = rm.duckHeadBefore = 0;
    rm.duckCheckAt = rm.duckRenew = 0;
    if (rm.stance == 2) rm.stance = 0;
    rm.newBody();
    rm.guard.at = 0;
}

void deletePed(Remote& rm) {
    dropBlip(rm);
    if (!rm.spawned) return;
    if (entity_view::exists(rm.ped)) {
        pedactivity::releasePhone(rm);
        ENTITY::SET_ENTITY_AS_MISSION_ENTITY(rm.ped, TRUE, TRUE);
        Entity ref = rm.ped;  // the DELETE_* natives take the address of a reference and clear it
        if (rm.kind == ENTITY_VEHICLE) {
            newcars::beforeDelete(rm.ped);
            gta::invoke<void>(0x73B58F071DF56F62ull, reinterpret_cast<Any>(&ref));  // DELETE_VEHICLE
        }
        else PED::DELETE_PED(reinterpret_cast<Any>(&ref));
        if (entity_view::exists(rm.ped)) {
            ref = rm.ped;
            ENTITY::DELETE_ENTITY(reinterpret_cast<Any>(&ref));
        }
        // Asked again if it stays: not by a bare saved handle, the engine can reuse it (doomStep checks it is the same).
        if (rm.kind != ENTITY_PLAYER) clearworld::doom(rm.ped, rm.kind == ENTITY_VEHICLE);
        if (rm.kind == ENTITY_PLAYER && entity_view::exists(rm.ped))
            logf("player copy: disappearance not confirmed (scope=%llu)", (unsigned long long)rm.playerSpawn.occurrence);
    }
    rm.phoneCopy = {};
    rm.spawned = false;
    rm.ped = Ped{};
    forgetBodyPlayback(rm);
}

// ---- stage 2: vehicles, weapons, health (remote side) ---------------------------------------
Entity pedInSeat(Vehicle v, int seat) { return gta::invoke<Entity>(0x8F49AC9944BF22DDull, v, seat); }  // GET_PED_IN_VEHICLE_SEAT

// This game's handle of vehicle `net`: a remote's copy we made, or one of our own.
Vehicle vehicleFor(uint16_t net) {
    if (!net) return Vehicle{};
    auto f = g_remotes.find(net);
    if (f != g_remotes.end() && f->second.kind == ENTITY_VEHICLE && f->second.spawned) return f->second.ped;
    for (auto& [local, mv] : g_myVehicles)
        if (mv.net == net) return mv.veh;
    return Vehicle{};
}

bool guardedSpeedVec(Vehicle v, Vector3& out);

pushask::In pushRead(uint16_t net, const Remote& rm, const Vector3& at) {
    pushask::In in;
    in.serverTakes = g_srvPushes;
    in.serverRams = g_srvRams;
    const Vector3 c = entity_view::coords(rm.ped, FALSE);
    in.dist = std::sqrt((c.x - at.x) * (c.x - at.x) + (c.y - at.y) * (c.y - at.y) + (c.z - at.z) * (c.z - at.z));
    auto vi = g_vehInfo.find(net);
    if (vi != g_vehInfo.end()) {
        in.ours = vi->second.owner == static_cast<uint16_t>(g_myId);
        in.driven = vi->second.seats.count(-1) != 0;
    }
    return in;
}

// V14: our ped, or the car we drive, pushes the copy of a vehicle no one drives that is someone else's (or the
// server's): we ask the server for it, so our game moves it (pushask.h). Ten times a second.
void pushStep(Ped me, uint64_t now) {
    static const pushask::Params k;
    static pushask::Asker asker;
    static uint64_t last = 0;
    if (!g_srvPushes || g_myId < 0 || now - last < 100) return;
    last = now;
    asker.forget(now);
    Entity pusher = me;
    bool weSit = false;
    if (pedread::read(me, pedread::State::in_any_vehicle)) {
        Vehicle cur = gta::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE);  // GET_VEHICLE_PED_IS_USING
        if (cur.valid() && pedInSeat(cur, -1) == me) pusher = cur;
        else weSit = true;
    }
    const Vector3 at = entity_view::coords(me, FALSE);
    Vector3 speed{};
    const bool weDrive = g_srvRams && !(pusher == me) && guardedSpeedVec(pusher, speed);
    for (auto& [net, rm] : g_remotes) {
        if (rm.kind != ENTITY_VEHICLE || !rm.spawned || net >= 0xFF00 || !entity_view::exists(rm.ped)) continue;
        pushask::In in = pushRead(net, rm, at);
        in.weSit = weSit;
        if (weDrive && in.dist <= 60.f) {
            const Vector3 c = entity_view::coords(rm.ped, FALSE), p = entity_view::coords(pusher, FALSE);
            in.weDrive = true;
            in.to[0] = c.x - p.x, in.to[1] = c.y - p.y, in.to[2] = c.z - p.z;
            in.vel[0] = speed.x, in.vel[1] = speed.y, in.vel[2] = speed.z;
            if (pushask::aboutToHit(k, in) && !pedInSeat(rm.ped, -1).valid() && asker.ram(k, net, in, now)) {
                sendBlob(60, {static_cast<uint8_t>(net & 0xFF), static_cast<uint8_t>(net >> 8)});  // KIND_PUSH
                if (asker.asks <= 30)
                    logf("push: our car is about to hit vehicle %u (%s), %.0f m away, no one at its wheel: asked the server for it (%d so far)",
                         net, vehInfoText(net).c_str(), in.dist, asker.asks);
            }
        }
        if (!pushask::worthTouch(k, in)) continue;
        if (pedInSeat(rm.ped, -1).valid()) continue;  // someone at its wheel here
        in.touching = gta::invoke<BOOL>(0xB3C37BDC65DCFB59ull, pusher, rm.ped) != 0;  // IS_ENTITY_TOUCHING_ENTITY
        if (!asker.step(k, net, in, now)) continue;
        sendBlob(60, {static_cast<uint8_t>(net & 0xFF), static_cast<uint8_t>(net >> 8)});  // KIND_PUSH
        if (asker.asks <= 30)
            logf("push: %s touches vehicle %u (%s), no one at its wheel: asked the server for it (%d so far)",
                 pusher == me ? "our ped" : "our car", net, vehInfoText(net).c_str(), asker.asks);
    }
}

void askControl(int net) {
    static const pushask::Params k;
    static pushask::Asker asker;
    const uint64_t now = nowMs();
    asker.forget(now);
    auto f = g_remotes.find(static_cast<uint16_t>(net));
    if (!g_srvPushes || g_myId < 0 || net <= 0 || net >= 0xFF00 || f == g_remotes.end()) return;
    const Remote& rm = f->second;
    if (rm.kind != ENTITY_VEHICLE || !rm.spawned || !entity_view::exists(rm.ped)) return;
    pushask::In in = pushRead(f->first, rm, entity_view::coords(pedread::local_ped(), FALSE));
    in.touching = true;
    if (!pushask::worthTouch(k, in) || pedInSeat(rm.ped, -1).valid() || !asker.step(k, f->first, in, now)) return;
    sendBlob(60, {static_cast<uint8_t>(net & 0xFF), static_cast<uint8_t>(net >> 8)});
    if (asker.asks <= 30) logf("push: a script asked for vehicle %d (%s): asked the server for it (%d so far)", net, vehInfoText(f->first).c_str(), asker.asks);
}

// CLEAR_AREA (VI: position, radius, flags), guarded: the flags are a guess.
bool clearArea(const float at[3], float radius) {
    __try {
        gta::invoke<void>(0x15882A4EC477D569ull, vec(at[0], at[1], at[2]), radius, 0);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// Where a remote's copy appears, the game may have its own car: the same parked car exists in every game, and
// the one the remote took is still parked here. Two cars in one place push each other apart (seen as the
// remote flying with its car), so that spot is cleared first. Mission entities (copies, our own cars, remote
// peds) are not the game's to clear; we skip it when we stand there ourselves.
void clearForCopy(uint16_t id, const float at[3]) {
    Ped me = pedread::local_ped();
    Vector3 m = entity_view::coords(me, FALSE);
    float dx = m.x - at[0], dy = m.y - at[1], dz = m.z - at[2];
    if (std::sqrt(dx * dx + dy * dy + dz * dz) < g_cfg.carClear + 3.0f) {
        logf("vehicle %u: not clearing its spot, we are %.1f m from it", id, std::sqrt(dx * dx + dy * dy + dz * dz));
        return;
    }
    // Every copy we make is a mission entity, which CLEAR_AREA should leave be; in case this game's does not,
    // no clearing with another remote player or car there. The one getting into this car (it stands at the
    // spot) does not count: it is why the spot is cleared.
    for (auto& [oid, o] : g_remotes) {
        if (oid == id || !o.spawned || !entity_view::exists(o.ped)) continue;
        if (o.kind == ENTITY_PLAYER && o.vehNet == id) continue;
        Vector3 c = entity_view::coords(o.ped, FALSE);
        float ox = c.x - at[0], oy = c.y - at[1], oz = c.z - at[2];
        if (std::sqrt(ox * ox + oy * oy + oz * oz) < g_cfg.carClear + 3.0f) {
            logf("vehicle %u: not clearing its spot, %s %u is there", id, o.kind == ENTITY_VEHICLE ? "remote car" : "player", oid);
            return;
        }
    }
    bool ok = clearArea(at, g_cfg.carClear);
    logf("vehicle %u: cleared %.1f m around its spot%s", id, g_cfg.carClear, ok ? "" : " (CLEAR_AREA failed, guarded)");
}

void setState(uint16_t id, Remote& rm, const std::string& st, uint64_t now) {
    if (rm.state == st) return;
    logf("entity %u (%s): %s -> %s", id, rm.kind == ENTITY_VEHICLE ? "car" : rm.name.c_str(), rm.state.c_str(), st.c_str());
    rm.state = st;
    rm.stateSince = now;
}

// Someone where a remote car's copy would appear: the game's create task then waits for the spot and never ends
// (two tries of 12 s each, 15:07 on 2026-12-10, with us 0.9 m away; the host gives up after 300 ticks and our
// script stands still meanwhile). Its own riders do not count.
const char* spotTaken(uint16_t id, const float at[3]) {
    auto near3 = [&](const Vector3& c) {
        float dx = c.x - at[0], dy = c.y - at[1], dz = c.z - at[2];
        return dx * dx + dy * dy + dz * dz < 3.0f * 3.0f;
    };
    if (near3(entity_view::coords(pedread::local_ped(), FALSE))) return "we stand there";
    // One of our own cars: after we joined again (a new session), the server may still hold our car under its old
    // id (kept, or handed to someone near) while we claim it anew; a copy of the old one would be made inside it.
    for (auto& [l, mv] : g_myVehicles)
        if (entity_view::exists(mv.veh) && near3(entity_view::coords(mv.veh, FALSE))) return "our own car is there";
    for (auto& [oid, o] : g_remotes) {
        if (oid == id || !o.spawned || !entity_view::exists(o.ped)) continue;
        if (o.kind != ENTITY_VEHICLE && o.vehNet == id) continue;  // its riders, shared people too
        if (near3(entity_view::coords(o.ped, FALSE))) return o.kind == ENTITY_VEHICLE ? "another car is there" : "a player stands there";
    }
    return nullptr;
}

// the host's spawnVehicle and spawnPed give up after 300 frames (10 s at 30 fps) and the model may still be streaming
// in then (ronda 2, 2026-12-10: larp refused tens of millions of streaming requests a minute with --stream-budget 1536,
// and /car failed while a car whose model was already in made in 140 ms). So the model is asked for first
// (REQUEST_MODEL) and the create waits until HAS_MODEL_LOADED, up to 60 s, a log line a second. On the worker's fiber.
bool guardedHasModel(uint64_t model, bool& out) {
    __try {
        out = gta::invoke<BOOL>(0x622A2E49ED7C4747ull, model) != 0;  // HAS_MODEL_LOADED
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool guardedRequestModel(uint64_t model) {
    __try {
        gta::invoke<void>(0x9DB903CF05D701C5ull, model, FALSE);  // REQUEST_MODEL
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool g_modelNativesBroken = false;
constexpr uint64_t kModelWaitMs = 60000;

// True when the model is in (or the natives failed: then spawnVehicle's own wait is all there is).
bool waitModel(uint64_t model, const char* what, const std::function<bool()>& cancelled = nullptr, bool* timedOut = nullptr) {
    if (cancelled && cancelled()) return false;
    if (g_modelNativesBroken) return true;
    bool in = false;
    if (!guardedHasModel(model, in)) {
        g_modelNativesBroken = true;
        logf("%s: HAS_MODEL_LOADED failed; creating without waiting for the model from now on", what);
        return true;
    }
    if (in) return true;
    uint64_t t0 = nowMs(), said = t0;
    if (!guardedRequestModel(model)) {
        g_modelNativesBroken = true;
        logf("%s: REQUEST_MODEL failed; creating without waiting for the model from now on", what);
        return true;
    }
    logf("%s: model 0x%016llX not loaded yet: asked for it", what, (unsigned long long)model);
    while (true) {
        vimp::gamehost::yield_script(0);
        if (cancelled && cancelled()) return false;
        uint64_t now = nowMs();
        if (!guardedHasModel(model, in)) {
            g_modelNativesBroken = true;
            return true;
        }
        if (in) {
            logf("%s: model 0x%016llX loaded after %llu ms", what, (unsigned long long)model, (unsigned long long)(now - t0));
            return true;
        }
        if (now - t0 >= kModelWaitMs) {
            if (timedOut) *timedOut = true;
            logf("%s: model 0x%016llX still not loaded after %llu s: given up", what, (unsigned long long)model,
                 (unsigned long long)((now - t0) / 1000));
            return false;
        }
        if (now - said >= 1000) {
            said = now;
            guardedRequestModel(model);
            logf("%s: model 0x%016llX loading, %llu s", what, (unsigned long long)model, (unsigned long long)((now - t0) / 1000));
        }
    }
}

// Remote copies are made on script fibers of their own (spawnFiber): spawnVehicle and spawnPed wait frames (up to 300),
// and our pass (poses, the interface, notices) must go on meanwhile. player_spawn::kSlots at a time, a fiber each: one
// took 0.1 to 0.3 s in the logs with its model already in, so one at a time the 50 people and cars of a street took
// about 8 s, over 200 m at 100 km/h, and a model still streaming held up all the others. trySpawn* asks for the model,
// and once it is in for the copy (state "creating"); the fiber makes it, and the next trySpawn* for that remote takes
// the result. A player's result must still match its scope, desired appearance and life; a vehicle's or a person's,
// its firstSeen.
struct SpawnJob {
    int state = 0;            // 0 free, 1 asked, 2 being made, 3 made or refused
    uint16_t id = 0;
    uint64_t firstSeen = 0;   // the remote it is for
    bool vehicle = false;
    bool player = false;
    bool modelTimedOut = false;
    player_spawn::Stamp playerStamp;
    uint64_t model = 0;
    Vector3 pos{};
    float heading = 0;
    BOOL ok = FALSE;
    Entity out{};
    uint64_t asked = 0, done = 0;
};
SpawnJob g_jobs[player_spawn::kSlots];

int freeJobs() {
    int n = 0;
    for (const SpawnJob& j : g_jobs) n += j.state == 0;
    return n;
}
// Copies being made now, or made and not taken yet: vehicles, or people someone shares.
int jobsOf(bool vehicle) {
    int n = 0;
    for (const SpawnJob& j : g_jobs) n += j.state && !j.player && j.vehicle == vehicle;
    return n;
}

// Only with a free one (freeJobs).
void askSpawn(uint16_t id, const Remote& rm, bool vehicle, uint64_t model, const float pos[3], float heading,
              uint64_t now) {
    SpawnJob* slot = nullptr;
    for (SpawnJob& j : g_jobs)
        if (!j.state) slot = &j;
    if (!slot) return;
    SpawnJob& job = *slot;
    job = SpawnJob{};
    job.state = 1;
    job.id = id;
    job.firstSeen = rm.firstSeen;
    job.vehicle = vehicle;
    job.player = rm.kind == ENTITY_PLAYER;
    job.playerStamp = rm.playerSpawn;
    job.model = model;
    job.pos = vec(pos[0], pos[1], pos[2]);
    job.heading = heading;
    job.asked = now;
}

bool playerJobCurrent(const SpawnJob& job, const Remote& rm) {
    return player_spawn::complete(job.playerStamp, rm.playerSpawn,
                                   rm.kind == ENTITY_PLAYER && !rm.left && !rm.stale && !rm.spawned,
                                   true) == player_spawn::Outcome::adopt;
}

// Whether another copy is being made within 3 m of where a car goes (spotTaken: the game's create would wait for the
// spot and never end). Not its own riders.
bool makingAt(uint16_t car, const float at[3]) {
    for (const SpawnJob& j : g_jobs) {
        if (!j.state || j.id == car) continue;
        auto f = g_remotes.find(j.id);
        if (f != g_remotes.end() && !j.vehicle && f->second.vehNet == car) continue;
        const float dx = j.pos.x - at[0], dy = j.pos.y - at[1], dz = j.pos.z - at[2];
        if (dx * dx + dy * dy + dz * dz < 3.0f * 3.0f) return true;
    }
    return false;
}

// Whether a job is this remote's as it is now.
bool jobIsFor(const SpawnJob& j, uint16_t id, const Remote& rm) {
    return j.state && j.id == id && (j.player ? playerJobCurrent(j, rm) : j.firstSeen == rm.firstSeen);
}
bool beingMade(uint16_t id, const Remote& rm) {
    for (const SpawnJob& j : g_jobs)
        if (jobIsFor(j, id, rm)) return true;
    return false;
}

// The job's result for this remote: true and the job freed when it is there (ok, out, asked, done copied out).
bool spawnResult(uint16_t id, const Remote& rm, SpawnJob& got) {
    for (SpawnJob& j : g_jobs) {
        if (j.state != 3 || !jobIsFor(j, id, rm)) continue;
        got = j;
        j = SpawnJob{};
        return true;
    }
    return false;
}

player_spawn::Models<4> g_playerModels;
player_spawn::Models<24> g_worldModels;  // vehicles' and shared people's: apart, so a street's never hold up a player's

template <std::size_t N>
player_spawn::Load prepareModel(player_spawn::Models<N>& models, uint64_t model, uint64_t now) {
    bool loaded = false;
    if (g_modelNativesBroken || !model) return player_spawn::Load::ready;  // existing engine-side fallback
    if (!guardedHasModel(model, loaded)) {
        g_modelNativesBroken = true;
        logf("models: HAS_MODEL_LOADED failed; the creation fibers wait instead");
        return player_spawn::Load::ready;
    }
    auto load = models.poll(model, loaded, now, [](uint64_t m) {
        if (!guardedRequestModel(m)) g_modelNativesBroken = true;
    });
    return g_modelNativesBroken ? player_spawn::Load::ready : load;
}

// Called by each fiber, for its own slot.
void spawnJobStep(SpawnJob& job) {
    if (job.state != 1) return;
    job.state = 2;
    Entity e{};
    char what[48];
    snprintf(what, sizeof what, "%s %u", job.vehicle ? "vehicle" : "player", job.id);
    auto cancelled = [&job] {
        auto f = g_remotes.find(job.id);
        return f == g_remotes.end() || !jobIsFor(job, job.id, f->second);
    };
    if (!waitModel(job.model, what, cancelled, &job.modelTimedOut)) job.ok = FALSE;
    else
        job.ok = job.vehicle ? spawnGameEntity(vimp::gamehost::SpawnKind::vehicle, job.model, job.pos, job.heading, &e)
                             : spawnGameEntity(vimp::gamehost::SpawnKind::ped, job.model, job.pos, job.heading, &e);
    job.out = e;
    job.done = nowMs();
    job.state = 3;
}

// A made copy nobody is waiting for any more (its remote left): deleted, and the job freed.
void spawnOrphan(SpawnJob& job) {
    if (job.state != 3) return;
    auto f = g_remotes.find(job.id);
    // A remote with no news (stale) takes no copy until its news comes again: its job would hold a slot.
    if (f != g_remotes.end() &&
        (job.player ? playerJobCurrent(job, f->second)
                      : f->second.firstSeen == job.firstSeen && !f->second.spawned && !f->second.stale)) return;
    if (job.player)
        logf("player %u: discarded obsolete spawn (scope=%llu appearance=%llu life=%llu)", job.id,
             (unsigned long long)job.playerStamp.occurrence, (unsigned long long)job.playerStamp.appearance,
             (unsigned long long)job.playerStamp.life);
    if ((job.ok || job.player) && job.out.valid() && entity_view::exists(job.out)) {
        Remote gone;
        gone.playerSpawn = job.playerStamp;
        gone.kind = job.vehicle ? ENTITY_VEHICLE : ENTITY_PLAYER;
        gone.ped = job.out;
        gone.spawned = true;
        deletePed(gone);
        logf("%s %u: its copy was made after it left; deleted", job.vehicle ? "vehicle" : "player", job.id);
    }
    job = SpawnJob{};
}
void spawnOrphans() {
    for (SpawnJob& j : g_jobs) spawnOrphan(j);
}

template <int I>
void spawnFiber() {
    while (true) {
        spawnJobStep(g_jobs[I]);
        vimp::gamehost::yield_script(0);
    }
}

// The remote's own model, never another one; never given up: every 3 s, then every 10 s after four failures and
// every 30 s after eight. Not while someone stands where it goes.
// While the game refuses cars (it stopped at some 85 copies on 24 Dec 2026) each asked for holds a fiber for 300 frames,
// 7 s, and seven at once left none for the people: then one car at a time, until one is made again.
bool g_carsRefused = false;
// The same for people: at some 150 in the game, seven tries of 7 s each left no slot for the cars (36 of 100 made, 25 Dec 2026).
bool g_peopleRefused = false;
namespace npcsync { std::vector<Entity> minePeople(); }
uint64_t g_peopleHoldUntil = 0;  // no person of the street is made until then: the room is a player's (freePeople)
int freePeople(Ped me, int want, const char* what);
constexpr int kPeopleFreed = 6;
bool g_carRoom = false;       // a far copy just went for a nearer car (carGivesWay): that one may be asked for beside a try under way
uint64_t g_nextGiveWay = 0;

std::vector<uintptr_t> poolEntries(int type, int maxSlots);  // below
// What the game holds when it refuses a car: what sets the number it stops at is not known.
void logCarsAtRefusal(uint16_t id, const Vector3& at) {
    static uint64_t last = 0;
    const uint64_t now = nowMs();
    if (last && now - last < 5000) return;
    last = now;
    int copies = 0;
    std::unordered_set<uint64_t> models;
    for (const auto& [_, rm] : g_remotes)
        if (rm.kind == ENTITY_VEHICLE && rm.spawned) ++copies, models.insert(rm.model);
    const Vector3 me = entity_view::coords(pedread::local_ped(), FALSE);
    const float dx = at.x - me.x, dy = at.y - me.y, dz = at.z - me.z;
    logf("cars at the refusal of %u: %d copies of %zu models, %zu of our own, %zu in the game's pool, %d unfinished; asked at %.1f %.1f %.1f, "
         "%.0f m from us", id, copies, models.size(), g_myVehicles.size(), poolEntries(2, 8192).size(), newcars::unfinished(), at.x, at.y,
         at.z, std::sqrt(dx * dx + dy * dy + dz * dz));
}

bool trySpawnVehicle(uint16_t id, Remote& rm, uint64_t now) {
    SpawnJob got;
    if (!spawnResult(id, rm, got)) {
        if (beingMade(id, rm)) return false;
        if (!rm.haveInfo) return false;  // its model first
        if (g_carsRefused && jobsOf(true) > (g_carRoom ? 1 : 0)) return false;
        // Asked for while the slots are taken too, so it is in when its turn comes.
        const player_spawn::Load load = prepareModel(g_worldModels, rm.model, now);
        if (load == player_spawn::Load::retry) {
            rm.nextSpawnTry = now + 3000;
            logf("vehicle %u: model 0x%016llX still streaming after 15 s; asked for again in 3 s", id, (unsigned long long)rm.model);
        }
        if (load == player_spawn::Load::queued) rm.nextSpawnTry = now + 100;
        if (load != player_spawn::Load::ready || !player_spawn::mayTakeSlot(freeJobs(), false)) return false;
        Pose p;
        if (!poseAt(rm, renderTime(rm, now), p)) return false;
        float at[3] = {p.pos[0], p.pos[1], p.pos[2]};
        if (makingAt(id, at)) {
            rm.nextSpawnTry = now + 100;
            return false;
        }
        if (const char* why = spotTaken(id, p.pos)) {
            // Beta 4b: a car whose owner stood beside it waited 84 s for a player joining late ("a player stands
            // there": its owner's copy) and only came when its owner got in. A remote player's copy at the spot: the
            // car is made 4 m above it (out of the spot) and put at its pose on its first frame, where its body
            // pushes the copy aside. Our own ped, or a car, at the spot: waited for, but only a moment when somebody sits in
            // this one, who is not seen until it is here (sharedspot.h).
            const bool person = std::strcmp(why, "a player stands there") == 0;
            bool satIn = false;
            for (auto& [pid, pr] : g_remotes) satIn = satIn || (pr.kind == ENTITY_PLAYER && pr.vehNet == id);
            if (!person && !rm.spotWait.over(satIn, now)) {
                setState(id, rm, std::string("waiting: ") + why, now);
                rm.nextSpawnTry = now + (satIn ? sharedspot::kLookMs : 1000);
                return true;
            }
            // Higher up when 4 m is taken too: with 40 people and 40 cars at once a car waited 13 to 20 s for it.
            int up = 0;
            for (int m = 4; m <= 16 && !up; m += 4) {
                const float above[3] = {p.pos[0], p.pos[1], p.pos[2] + m};
                if (!spotTaken(id, above) && !makingAt(id, above)) up = m;
            }
            at[2] += static_cast<float>(up);
            if (!up) {
                setState(id, rm, std::string("waiting: ") + why, now);
                rm.nextSpawnTry = now + 1000;
                return true;
            }
            rm.passesDue = !person;
            if (person) logf("vehicle %u: a player's copy stands where it goes: made %d m above, then put in place", id, up);
            else logf("vehicle %u: %s and a player sits in it: made %d m above, then put in place without touching", id, why, up);
        } else {
            rm.spotWait = {};
            rm.passesDue = false;
        }
        uint64_t model = rm.model;
        if (!newcars::room("a player's car copy")) {
            rm.nextSpawnTry = now + 500;
            return false;
        }
        if (rm.spawnFails == 0) clearForCopy(id, p.pos);
        ++rm.spawnTries;
        char st[48];
        snprintf(st, sizeof st, "creating (try %d)", rm.spawnTries);
        setState(id, rm, st, now);
        askSpawn(id, rm, true, model, at, p.heading, now);
        g_carRoom = false;
        return true;
    }
    now = got.asked;
    uint64_t model = got.model;
    char st[48];
    Vehicle v = got.out;
    BOOL ok = got.ok;
    uint64_t after = got.done;
    if (!ok || !v.valid()) {
        ++rm.spawnFails;
        g_carsRefused = true;
        logCarsAtRefusal(id, got.pos);
        // The waits grow: the same model is not worth asking for every 3 s.
        rm.nextSpawnTry = after + (rm.spawnFails >= 8 ? 30000 : rm.spawnFails >= 4 ? 10000 : 3000);
        logf("vehicle %u: spawnVehicle 0x%016llX failed after %llu ms (try %d); trying again in %d s, its driver hidden meanwhile",
             id, (unsigned long long)model, (unsigned long long)(after - now), rm.spawnTries,
             rm.spawnFails >= 8 ? 30 : rm.spawnFails >= 4 ? 10 : 3);
        snprintf(st, sizeof st, "failed %d times (%llu ms)", rm.spawnFails, (unsigned long long)(after - now));
        setState(id, rm, st, after);
        return true;
    }
    rm.ped = v;
    rm.spawned = true;
    rm.spawnedModel = model;
    // Shown from farther than a car (vimp_aircraft_range): the game has to draw it there too.
    if (vimp::gamehost::vehicle_model_flies(model)) vimp::gamehost::set_vehicle_draw_distance({v.a, v.b}, kAircraftDrawM);
    {
        char what[32];
        snprintf(what, sizeof what, "vehicle %u", id);
        openDoors(v, what);
    }
    rm.carPlaced = false;  // put at its pose at once on the first frame (driveVehicle)
    rm.carPrevT = 0;
    rm.carCarried = false;
    rm.carSpotAt = 0;
    blend::reset(rm.blend);
    rm.carBoat = -1;
    rm.carAirSince = 0;
    rm.spawnFails = 0;
    g_carsRefused = false;
    newcars::made(v);
    setState(id, rm, "made", after);
    ENTITY::SET_ENTITY_AS_MISSION_ENTITY(v, TRUE, TRUE);
    ENTITY::SET_ENTITY_INVINCIBLE(v, TRUE);
    gta::invoke<void>(0x3465D18749B305EBull, v, vsync::engineWanted(id) ? TRUE : FALSE, TRUE, FALSE);  // SET_VEHICLE_ENGINE_ON
    logf("vehicle %u (owner %u): 0x%016llX created in %llu ms", id, rm.owner, (unsigned long long)model,
         (unsigned long long)(after - now));
    return true;
}

// While we ride in another player's car as a passenger, all of them are drawn a moment in the past instead, where their
// poses are known (smoothride.h): all, so that they are where they were for the driver we sit next to.
struct Riding {
    smoothride::Ease ease;
    uint16_t car = 0;  // the copy we ride in; 0: none
    uint64_t at = 0;
    // For the log, a second at a time.
    int frames = 0, pushed = 0, written = 0;
    int seen = 0;  // frames in a row
    float lastYaw = 0, lastRate = 0, worst = 0, off = 0;
} g_riding;

void ridingStep(Ped me, uint64_t now) {
    uint16_t car = 0;
    if (me.valid() && pedread::read(me, pedread::State::in_any_vehicle)) {
        const Vehicle v = PED::GET_VEHICLE_PED_IS_USING(me, FALSE);
        if (v.valid() && pedInSeat(v, -1) != me)
            for (const auto& [net, rm] : g_remotes)
                if (rm.kind == ENTITY_VEHICLE && rm.spawned && !rm.localClock && rm.ped == v) car = net;
    }
    if (car != g_riding.car) {
        const smoothride::Ease ease = g_riding.ease;
        g_riding = {};
        g_riding.ease = ease;
        g_riding.car = car;
        if (car) logf("car %u: we ride in it: drawn where its poses are known", car);
    } else if (g_riding.at) {
        g_riding.ease.step(car != 0, static_cast<float>(now - g_riding.at) / 1000.0f);
    }
    g_riding.at = now;
}

// The place, velocity and heading at `t` from the poses on both sides of it (smoothride::around). false: `p` as it was.
bool smoothPose(const Remote& rm, uint32_t t, Pose& p) {
    smoothride::Fix fixes[24];
    size_t n = 0;
    const std::pair<uint32_t, Pose>* last = nullptr;
    const auto beside = static_cast<int32_t>(smoothride::kHalfS * 1000.0f);
    for (const auto& s : rm.samples) {
        const int32_t d = tdiff(s.first, t);
        if (d < -beside) continue;
        if (d > beside || n == 24) break;
        if (last) {  // put somewhere else between the two: no way between them
            const float span = static_cast<float>(tdiff(s.first, last->first)) / 1000.0f;
            if (!interp::stepOk(last->second.pos, last->second.vel, s.second.pos, s.second.vel, span)) return false;
            for (uint32_t tp : rm.teleports)
                if (blend::inSpan(last->first, s.first, tp)) return false;
        }
        last = &s;
        smoothride::Fix& f = fixes[n++];
        f.dt = static_cast<float>(d) / 1000.0f;
        std::memcpy(f.pos, s.second.pos, sizeof f.pos);
        f.heading = s.second.heading;
    }
    smoothride::Out o;
    if (!smoothride::around(fixes, n, o)) return false;
    std::memcpy(p.pos, o.pos, sizeof o.pos);
    std::memcpy(p.vel, o.vel, sizeof o.vel);
    if (!p.hasYaw) {  // well tilted: its heading is not how it turns (poseAt)
        p.heading = o.heading;
        p.spin[2] = o.rate;
        p.hasSpin = true;
    }
    return true;
}

// A remote vehicle: placed on its timeline every frame (position, pitch, roll, heading), with its
// velocity so it moves between placings.
// A car is drawn in the present, as GTA V's network blender does: where its driver is now on the shared clock, not
// behind as people on foot are. Races side by side, a car passing a player and two cars touching happen
// where they do for its driver. A car is steered by its velocity and its physics smooths its way, so it needs no pose
// on both sides of its moment: past its newest pose it is carried on, turning at its spin (poseAt, interp::carryOn),
// at most car_predict_ms (vimp_car_predict_ms, 300; a line slower than that has its cars drawn that far past their
// newest pose); once even the time the others are shown at passes that (its driver went quiet) it brakes to a stop. A
// new pose that moves the point it follows is eased in (errorBlendMs, driveVehicle). At 30 m/s each 10 ms is 30 cm.
// Until 0.3.4 it aimed 80 ms past the time the others are shown at, at most 60 ms past its newest pose
// (car_lead_ms, car_lead_past_ms). The mirror keeps its own delay.
uint32_t carTime(const Remote& rm, uint64_t now) {
    uint32_t rt = renderTime(rm, now);
    if (rm.localClock || rm.samples.empty()) return rt;
    uint32_t t = sharedNow(now);
    uint32_t cap = rm.samples.back().first + static_cast<uint32_t>(g_cfg.carPredictMs);
    if (tdiff(t, cap) > 0) t = cap;
    if (tdiff(t, rt) < 0) t = rt;
    return g_riding.ease.at(t, rt - smoothride::kBehindMs);
}

bool guardedSpeedVec(Vehicle v, Vector3& out) {
    static int state = 0;  // 0: untried, 1: ok, -1: faulted
    if (state < 0) return false;
    __try {
        out = gta::invoke<Vector3>(0x95BE623A0D24F67Eull, v, FALSE);  // GET_ENTITY_SPEED_VECTOR (world space)
        if (state == 0) {
            state = 1;
            logf("vehicle: GET_ENTITY_SPEED_VECTOR ok (using physics velocity)");
        }
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (state == 0) {
            state = -1;
            logf("vehicle: GET_ENTITY_SPEED_VECTOR faulted: falling back");
        }
        return false;
    }
}

// A person's own velocity (GET_ENTITY_SPEED_VECTOR, world space), guarded apart from the vehicles'.
bool guardedPedVelocity(Ped ped, Vector3& out) {
    static bool faulted = false;
    if (faulted) return false;
    __try {
        out = gta::invoke<Vector3>(0x95BE623A0D24F67Eull, ped, FALSE);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        faulted = true;
        logf("jump: GET_ENTITY_SPEED_VECTOR faulted on a ped");
        return false;
    }
}

bool guardedGroundZ(float x, float y, float z, float& gz) {
    static int state = 0;  // 0: untried, 1: ok, -1: faulted
    if (state < 0) return false;
    __try {
        alignas(16) Vector3 normal{};  // written with an aligned store: off by 4, 8 or 12 bytes it faults
        BOOL ok = gta::invoke<BOOL>(0x9CE61954D5D63565ull, vec(x, y, z), &gz, &normal);  // GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD
        if (state == 0) {
            state = 1;
            logf("vehicle: GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD ok");
        }
        return ok != 0;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (state == 0) {
            state = -1;
            logf("vehicle: GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD faulted: falling back");
        }
        return false;
    }
}

static bool applyTurnImpulse(Vehicle car, float amount);

// Bikes and bicycles lean into a turn. IS_THIS_MODEL_A_BIKE covers both with the full model key.
static std::optional<bool> bikeModel(uint64_t model) {
    constexpr uint64_t bike = 0xDEDA33888CCE42E0ull;
    constexpr vimp::gamehost::NativeId bikeId{bike};
    if (!model || !vimp::gamehost::has_native(bikeId)) return std::nullopt;
    __try {
        return gta::invoke<BOOL>(bike, model) != FALSE;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return std::nullopt;
    }
}

static bool remoteDriver(uint16_t id) {
    const auto it = g_vehInfo.find(id);
    if (it == g_vehInfo.end() || g_myId < 0) return false;
    const auto& car = it->second;
    const auto driver = car.seats.find(-1);
    return car.owner && car.owner != g_myId && driver != car.seats.end() && driver->second == car.owner;
}

// A car made where our ped or other cars were (sharedspot.h): they and it do not touch until they are apart.
void passOthers(uint16_t id, Remote& rm, const Pose& p, uint64_t now) {
    static const bool can = vimp::gamehost::has_native({0x7DDC3C721FC840F9ull});  // SET_ENTITY_NO_COLLISION_ENTITY
    const auto off = [&](const Entity& e) {
        if (!entity_view::exists(e)) return -1.0f;
        const Vector3 c = entity_view::coords(e, FALSE);
        return std::hypot(std::hypot(c.x - p.pos[0], c.y - p.pos[1]), c.z - p.pos[2]);
    };
    if (rm.passesDue && !rm.carPlaced) {
        rm.passesDue = false;
        rm.spotWait = {};
        rm.passing = {};
        const auto add = [&](const Entity& e, float apart) {
            if (const float d = off(e); can && d >= 0) rm.passing.add(e, d, apart);
        };
        add(pedread::local_ped(), sharedspot::kPedM);
        for (auto& [l, mv] : g_myVehicles) add(mv.veh, sharedspot::kCarM);
        for (auto& [oid, o] : g_remotes)
            if (oid != id && o.kind == ENTITY_VEHICLE && o.spawned) add(o.ped, sharedspot::kCarM);
        rm.passing.from = now;
        logf("vehicle %u: does not touch the %u that were there first", id, static_cast<unsigned>(rm.passing.n));
    }
    if (rm.passing.step(off, [&](const Entity& e) {
            ENTITY::SET_ENTITY_NO_COLLISION_ENTITY(rm.ped, e, TRUE);
            ENTITY::SET_ENTITY_NO_COLLISION_ENTITY(e, rm.ped, TRUE);
        }))
        logf("vehicle %u: apart from the others after %.1f s: solid again", id, static_cast<double>(now - rm.passing.from) / 1000.0);
}

void driveVehicle(uint16_t id, Remote& rm, uint64_t now, const Vector3& observer) {
    if (!entity_view::exists(rm.ped)) {
        logf("vehicle %u: the game removed our copy; creating it again", id);
        rm.spawned = false;
        rm.ped = Vehicle{};
        rm.nextSpawnTry = now + 1000;
        return;
    }
    Pose p;
    uint32_t shownAt = carTime(rm, now);
    if (!poseAt(rm, shownAt, p)) return;
    if (g_riding.ease.w > 0.0f && tdiff(shownAt, rm.samples.back().first) < 0 && !rm.localClock) smoothPose(rm, shownAt, p);
    // A new pose that moves the point it follows (it was drawn ahead of its newest pose, and that guess
    // was off) is eased in over errorBlendMs, not followed at once: the pull below would throw the car at it, a lurch
    // each time a pose came. A step past car_snap is not eased: the car is put there, as before (blend.h).
    if (g_cfg.errorBlendMs > 0 && !rm.localClock) {
        float eased[3];
        blend::step(rm.blend, p.pos, p.vel, now, static_cast<uint32_t>(g_cfg.errorBlendMs), g_cfg.carSnap, eased);
        std::memcpy(p.pos, eased, sizeof eased);
    }
    if (rm.passesDue || rm.passing.n) passOthers(id, rm, p, now);
    int age = tdiff(shownAt, rm.samples.back().first);
    rm.car.aheadSum += age;
    if (g_riding.ease.w > 0.0f) age = std::max(age, 0);  // drawn between its poses: as good as its newest
    rm.car.behindSum += tdiff(sharedNow(now), shownAt);
    Vector3 cur = entity_view::coords(rm.ped, FALSE);
    float dx = p.pos[0] - cur.x, dy = p.pos[1] - cur.y, dz = p.pos[2] - cur.z;
    float err = std::sqrt(dx * dx + dy * dy + dz * dz), errH = std::sqrt(dx * dx + dy * dy);
    if (rm.localClock || g_cfg.observe) {
        // A real remote's driver: the player whose vehicle node names this car, seat -1.
        int driver = -1;
        for (auto& [pid, pr] : g_remotes)
            if (pr.kind == ENTITY_PLAYER && pr.vehNet == id && pr.seat < 0) driver = pr.spawned && pedInSeat(rm.ped, -1) == pr.ped ? 1 : 0;
        for (MirrorStats* m : {&g_mstats, &g_mtotal}) {
            ++m->carN;
            m->carErrSum += err;
            if (err > m->carErrMax) m->carErrMax = err;
            if (-dz > m->carRiseMax) m->carRiseMax = -dz;
            if (driver >= 0) { ++m->carDriverN; m->carDriverIn += driver; }
        }
    }
    // Driven like a car, not put there every frame. SET_ENTITY_COORDS every frame (the old way) lifted the car by
    // the game's placing offset (0.81 m in the mirror test of 11:21) and fought its physics: a car in the air,
    // jumping. Now: put at its pose once (and again only when far off), with SET_ENTITY_COORDS_NO_OFFSET, then
    // steered there by its velocity, the pose's plus a pull toward where it should be; up and down left to its
    // own physics (gravity, its wheels on our ground) unless far off. Pitch, roll and heading follow the pose.
    // Beta 4b: standing, the copy was left alone (no velocity written) and still sat 0.21 m below its driver's car
    // (0.57 m above our ground against 0.79 m, 70 measures) and IS_VEHICLE_ON_ALL_WHEELS was false in all 98: on its
    // body, not its wheels, put each time exactly at the driver's car's height (its wheels start in the road) and
    // its pitch, roll and heading written every frame against its springs: the thud. Now it is put 0.3 m above its
    // pose and drops onto its wheels, and its rotation is written only when it is off by more than 2 degrees.
    bool wheels = gta::invoke<BOOL>(0xD69AB11FF2A2EE6Aull, rm.ped) != 0;  // IS_VEHICLE_ON_ALL_WHEELS
    float curAgl = ENTITY::GET_ENTITY_HEIGHT_ABOVE_GROUND(rm.ped, FALSE);
    if (wheels && curAgl >= 0.20f && curAgl <= 1.5f) {
        rm.carRideH = rm.carRideH > 0.0f ? rm.carRideH * 0.9f + curAgl * 0.1f : curAgl;
    }
    if (rm.carBoat < 0) {
        // IS_THIS_MODEL_A_BOAT, by the model's whole 64-bit key: cut to 32 bits it found no model, and no boat was one.
        rm.carBoat = gta::invoke<BOOL>(0xA48BC4EA86630383ull, modelOf(rm.ped)) ? 1 : 0;
        rm.carBike = rm.carBoat ? std::nullopt : bikeModel(rm.spawnedModel);
    }
    bool isBoat = rm.carBoat == 1;
    // On a tow truck's hook (V13): nose up, also at a standstill. Held at its pose, nothing left to its wheels.
    const bool hangs = towsync::hangs(id);
    // Near ground and not rising/falling steeply: keep wheels on our terrain rather than snapping into it or
    // driving suspension downward into bump-stops.
    bool nearGround = curAgl >= 0.0f && curAgl < 1.35f;
    bool grounded = !isBoat && !hangs && (wheels || (nearGround && p.vel[2] > -2.5f && p.vel[2] < 2.5f && dz < 1.0f));
    float poseHoriz = std::hypot(p.vel[0], p.vel[1]);
    float poseSpeed = std::sqrt(p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1] + p.vel[2] * p.vel[2]);

    // Carried through the air it is put at its pose every frame already: one that climbs or dives 3 m between two frames
    // was put back instead, taken for one that moves again, and had to be found standing once more.
    const bool carriedInAir = rm.carCarried && !grounded;
    bool snap = !rm.carPlaced || (!carriedInAir && (errH > g_cfg.carSnap || std::fabs(dz) > 3.0f));
    if (snap) {
        // carSnapLift (standing) and carSnapLiftMoving: keep above local ground without lifting low cars
        // to 0.78 m or hovering standing cars 0.30 m above elevated props.
        bool moving = poseHoriz > 2.0f;
        float wantLift = moving ? g_cfg.carSnapLiftMoving : std::min(g_cfg.carSnapLift, 0.05f);
        float placeZ = p.pos[2] + wantLift;
        if (!isBoat && !hangs) {
            float gz = 0.0f;
            if (guardedGroundZ(p.pos[0], p.pos[1], p.pos[2] + 2.0f, gz) && std::fabs(p.pos[2] - gz) < 2.0f) {
                float rideMin = rm.carRideH > 0.0f ? rm.carRideH : 0.22f;
                placeZ = std::max(placeZ, gz + rideMin + (moving ? 0.02f : 0.04f));
            }
        }
        ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(p.pos[0], p.pos[1], placeZ), FALSE, FALSE, FALSE, -1.0f);
        cur.z = placeZ;
        dz = p.pos[2] - cur.z;
        err = std::sqrt(dx * dx + dy * dy + dz * dz);
        if (rm.carPlaced) ++rm.car.snaps;
        rm.carPlaced = true;
        rm.carStill = false;
    }
    const bool flat = grounded && !snap && std::fabs(p.rot[0]) < 0.04f && std::fabs(p.rot[1]) < 0.04f;
    const float rotScale = 1.0f;  // SET_ENTITY_ROTATION takes radians in this build
    const Vector3 rRot = gta::invoke<Vector3>(0x3CD34B701F635079ull, rm.ped, 2);  // GET_ENTITY_ROTATION
    // At rest on its wheels (it stood still last frame and stands now): its pitch and roll are our ground's, only its
    // heading is its driver's car's. A parked car's pose tilted as on its driver's slope (the park lane: 0.064 / -0.011
    // rad) was written every frame against its springs on our flatter ground: it rocked and crept forward, never
    // still (synctest 19-12, park lane).
    const bool resting = !snap && rm.carStill && grounded && wheels && poseSpeed < 0.3f;

    const float ox = cur.x - observer.x, oy = cur.y - observer.y;
    const float distance2 = ox * ox + oy * oy;
    const uint64_t frame = rm.carPrevT && now > rm.carPrevT ? now - rm.carPrevT : 0;
    const float moved = std::hypot(cur.x - rm.carSpot[0], cur.y - rm.carSpot[1]);
    const bool bike = rm.carBike.value_or(false);
    const bool fresh = age >= 0 && age < g_cfg.carPredictMs;
    const bool atLimit = bike && wheels && errH < 2.4f && g_cfg.carPredictMs > 0 &&
                         age >= std::min(g_cfg.carPredictMs, 300);
    // Losing the next pose must not turn a bounded wake into a jump across the remaining gap.
    const bool keepWaking = bike && rm.carCarried && grounded && g_cfg.carPredictMs > 0 && age >= g_cfg.carPredictMs;
    const bool driver = rm.carBike.has_value() && !snap && !rm.localClock && p.hasSpin &&
                        (fresh || atLimit || keepWaking) && remoteDriver(id);
    const bool freshDriver = fresh && driver;
    const bool driven = grounded && freshDriver;
    const bool nearby = !bike && driven && !rm.carCarried && frame && frame <= 100 && distance2 < 60.0f * 60.0f;
    const bool smallGap = errH < 1.0f && std::fabs(dz) < 0.4f;
    const bool level = nearby && std::fabs(p.vel[2]) < 0.8f &&
                       std::fabs(p.rot[0]) < 0.12f && std::fabs(p.rot[1]) < 0.13f &&
                       std::fabs(rRot.x) < 0.16f && std::fabs(rRot.y) < 0.16f;

    // A heading write under braking can briefly break wheel contact. Keep the
    // suspension free to settle if the body is still at its usual ride height.
    const bool braking = rm.controlsAt && now - rm.controlsAt <= 2000 &&
                         (rm.controls.brake > 0.05f || rm.controls.handbrake > 0.05f);
    const bool atRideHeight = braking && rm.carContact && frame <= 55 && rm.carRideH > 0.0f &&
                              std::fabs(curAgl - rm.carRideH) < 0.08f;
    const bool settling = level && smallGap && (wheels || atRideHeight) && poseSpeed < (braking ? 5.0f : 2.0f);

    // Measure yaw during the first 200 ms on the wheels, before applying any impulse.
    const bool stuck = moved <= 0.02f && now - rm.carSpotAt >= interp::standsMs(poseHoriz);
    const bool onRoad = nearby && wheels && !stuck;
    const float step = poseHoriz * (static_cast<float>(frame) / 1000.0f);
    // At speed a distant bike can fall several metres behind in the normal
    // 100 ms wait. Only shorten it when an entire travel step is missing.
    const bool missedStep = bike && driven && distance2 > 60.f * 60.f && frame <= 70 && step > 0.2f &&
                            errH > 0.2f && moved < 0.01f && std::fabs(dz) < 0.4f;
    // A bike's suspension and rider bank it into the turn. Writing the driver's
    // tilt against them on each update interrupts the lean and wheel contact.
    const float assist = bike ? interp::bikeAssist(age, g_cfg.carPredictMs, errH, wheels) : 0.f;
    // When prediction runs out on the road, do not suddenly force the
    // last received bank against the springs.
    const bool stable = bike && grounded && driver && !rm.carCarried && !stuck && frame && frame <= 100 &&
                        poseHoriz > 0.6f && std::fabs(dz) < 0.55f &&
                        std::fabs(p.vel[2]) < 3.5f && std::fabs(p.rot[0]) < 0.65f && std::fabs(rRot.x) < 0.65f &&
                        std::fabs(p.rot[1]) < 1.0f && std::fabs(rRot.y) < 1.05f;
    const bool riding = stable && assist > 0.f;
    const bool coast = stable && atLimit;
    // The car predictor advances heading, but holds pitch and roll. Match
    // the rider's changing bank and pitch over the most recent pose gap.
    if (riding) {
        p.rot[0] = interp::bikeTilt(p.rot[0], p.spin[0], age);
        p.rot[1] = interp::bikeTilt(p.rot[1], p.spin[1], age);
    }
    const bool tilt = riding && std::fabs(p.rot[0]) > 0.07f && std::fabs(p.rot[0] - rRot.x) > 0.06f;
    const bool steerBike = riding && !missedStep && wheels && smallGap && distance2 < 150.0f * 150.0f;
    // Compare the heading at the copy's current tilt while its lean catches up.
    const bool localTilt = flat || resting || riding || coast;
    float yaw = bike ? interp::bikeYaw(p.heading, localTilt ? rRot.x : p.rot[0], localTilt ? rRot.y : p.rot[1])
                     : localTilt ? interp::yawOf(p.heading, rRot.x, rRot.y, nullptr)
                     : p.hasYaw  ? p.yaw
                                 : interp::yawOf(p.heading, p.rot[0], p.rot[1], p.vel);
    const int writtenBefore = rm.car.rotSet;
    const auto setRotation = [&](float pitch, float roll, float z) {
        gta::invoke<void>(0x0121BBE16337CEB2ull, rm.ped, vec(pitch, roll, z), 2, TRUE);  // SET_ENTITY_ROTATION
        ++rm.car.rotSet;
    };
    // The car we ride in: its angles follow without a step (smoothride.h).
    const bool aboard = g_riding.car == id && !bike && !snap && !hangs && !resting && frame && frame <= 100 &&
                        (poseSpeed > 0.5f || !wheels);
    // A car near us, on its wheels on an even road, the same: its heading was written each time it was 2 degrees off.
    const bool follows = aboard || (onRoad && level && rm.carHaveYaw && rm.carContact && now - rm.carContact >= 200 &&
                                    poseHoriz > 0.6f && !rm.localClock);
    Vector3 before{};
    const bool haveBefore = follows && guardedSpeedVec(rm.ped, before);  // a rotation write can clear it
    bool followed = false;  // its angles are done this frame
    if (follows) {
        const float dt = static_cast<float>(frame) / 1000.0f;
        const float shown[3] = {rRot.x, rRot.y, rRot.z};
        const float onTilt = interp::yawOf(p.heading, rRot.x, rRot.y, nullptr);
        // Seen from outside only its heading is put right: its springs keep their tilt.
        const float want[3] = {aboard ? p.rot[0] : rRot.x, aboard ? p.rot[1] : rRot.y,
                               !aboard     ? onTilt
                               : p.hasYaw ? p.yaw
                                          : interp::yawOf(p.heading, p.rot[0], p.rot[1], p.vel)};
        // On its wheels its springs hold it, as its driver's do; far from its driver's tilt it is on another ground.
        const bool sits = wheels && std::fabs(std::remainder(p.rot[0] - rRot.x, interp::kTwoPi)) < 0.07f &&
                          std::fabs(std::remainder(p.rot[1] - rRot.y, interp::kTwoPi)) < 0.12f;
        const float rate = rm.carHaveYaw ? std::remainder(rRot.z - rm.carPrevYaw, interp::kTwoPi) / dt : 0.0f;
        float amount = 0.0f;
        const bool can = smoothride::push(rRot.z, rm.carHaveYaw ? rm.carPrevYaw : rRot.z, onTilt, p.hasSpin ? p.spin[2] : 0.0f, dt,
                                          rm.carBody, amount, aboard ? smoothride::kSoftImpulseErr : smoothride::kSoftNearErr);
        if (rm.carTurn.on && sits && can && rm.carTurn.over(rm.carBody, p.hasSpin ? p.spin[2] : 0.0f)) rm.carTurn.on = false;
        const bool pushed = !rm.carTurn.on && sits && can && applyTurnImpulse(rm.ped, amount);
        if (pushed) {
            ++rm.car.pushed;
            followed = true;
        } else if (aboard || (sits && (rm.carTurn.on || !can))) {  // else as every other car, below
            if (!rm.carTurn.on) rm.carTurn.start(shown, want, rate - (p.hasSpin ? p.spin[2] : 0.0f));
            float to[3];
            rm.carTurn.step(want, dt, to);
            setRotation(to[0], to[1], to[2]);
            followed = true;
        } else {
            rm.carTurn = {};
        }
        if (g_riding.car == id) {
            g_riding.pushed += pushed;
            g_riding.written += !pushed;
            // As we see it: from the start of a frame to the next one's, what was written in between with it.
            const float seen = std::remainder(rRot.z - g_riding.lastYaw, interp::kTwoPi) / dt;
            if (g_riding.seen > 1) g_riding.worst = std::max(g_riding.worst, std::fabs(seen - g_riding.lastRate));
            g_riding.lastRate = seen;
            g_riding.lastYaw = rRot.z;
            g_riding.seen = std::min(g_riding.seen + 1, 2);
            g_riding.off = std::max(g_riding.off, std::fabs(std::remainder(onTilt - rRot.z, interp::kTwoPi)));
            ++g_riding.frames;
        }
    } else {
        rm.carTurn = {};
        rm.carBody = {};
        if (g_riding.car == id) g_riding.seen = 0;
    }
    std::optional<float> impulse;
    if ((onRoad || steerBike) && rm.carHaveYaw && !aboard) {
        if (!rm.carContact) rm.carContact = now;
        float rate = p.spin[2];
        if (steerBike && interp::inBend(rate)) {
            // The driver sends heading rate. Measure the same interval in Euler Z.
            constexpr float dt = 0.03f;
            float prior = interp::bikeYaw(p.heading - rate * dt, p.rot[0] - p.spin[0] * dt, p.rot[1] - p.spin[1] * dt);
            const float current = interp::bikeYaw(p.heading, p.rot[0], p.rot[1]);
            rate = std::remainder(current - prior, interp::kTwoPi) / dt;
        }
        impulse = interp::turnImpulse(rRot.z, rm.carPrevYaw, yaw, rate, frame, rm.carYawRate, steerBike);
        if (steerBike && impulse && assist < 1.f) {
            // A zero impulse still suppresses the ordinary heading correction.
            // Reduce the allowed error from eight degrees to two with the assist.
            const float slack = (2.f / 57.29578f) * (1.f + 3.f * assist);
            if (std::fabs(std::remainder(yaw - rRot.z, interp::kTwoPi)) > slack)
                impulse.reset();
            else
                *impulse *= assist;
        }
    } else {
        rm.carContact = 0;
        rm.carYawRate = 0.0f;
    }
    // A car pitches back as it pulls away. Allow more pitch travel at low speed.
    const bool turning = level && rm.carContact && now - rm.carContact >= 200 &&
                         poseHoriz > 0.6f && interp::inBend(p.spin[2]) && errH < 0.8f && std::fabs(dz) < 0.12f &&
                         std::fabs(p.rot[0] - rRot.x) < (poseHoriz < 5.0f ? 0.07f : 0.035f) &&
                         std::fabs(p.rot[1] - rRot.y) < 0.12f;
    const bool keepTilt = resting || settling || turning || riding || coast;
    // A rotation write can clear the velocity. Keep gravity working while the
    // bike is above the road, even if a large gap rules out steering.
    Vector3 curVel{};
    const bool offWheels = !wheels && (stable || (bike && freshDriver && !grounded));
    bool haveVel = offWheels && guardedSpeedVec(rm.ped, curVel);
    // A kerb can launch only the copy. Clear the excess upward speed
    // before restoring the bounded velocity below.
    const bool aboveRoad = offWheels && dz < -0.06f &&
                           (p.vel[2] < 0.6f || (haveVel && interp::bikeExtraRise(curVel.z, p.vel[2])));
    const bool bounce = aboveRoad && haveVel && curVel.z > 1.5f && curAgl > rm.carRideH && rm.carRideH > 0.0f;
    // With no assist left, the step is zero. Keep the last bank only
    // while it is still between the local lean and the rider's lean.
    const float rate = rm.carLeanHeld ? interp::bikeTiltRate(p.spin[1]) : 0.0035f;
    const bool compressed = (riding || coast) && wheels && interp::bikeCompressed(dz, rRot.y - p.rot[1], rRot.z - yaw);
    const float bank = riding || coast ? interp::bikeBank(rRot.y, rm.carPrevRoll, p.rot[1], frame, assist, rate, compressed)
                                       : rRot.y;
    bool rotOff = true;
    const bool correctLean = std::fabs(bank - rRot.y) > 0.015f;
    if (followed) {
        rotOff = false;  // done above
    } else if (!tilt && !correctLean && (turning || steerBike) && impulse && applyTurnImpulse(rm.ped, *impulse)) {
        rotOff = false;
    } else if (riding || coast) {
        // Even with wheel contact, repeated rotation writes can keep the
        // tires in the road. Let the springs recover under a small error,
        // but hold the bank (bikeBank): the game stands the copy up at once.
        rotOff = bounce || tilt || correctLean || (interp::carAngleOff(rRot.z, yaw) && !compressed);
    } else if (keepTilt || flat) {
        // Compare headings so local suspension roll does not skew the Euler yaw.
        rotOff = interp::carAngleOff(entity_view::heading(rm.ped), p.heading);
    } else if (!snap) {
        rotOff = interp::carAngleOff(rRot.x, p.rot[0]) || interp::carAngleOff(rRot.y, p.rot[1]) ||
                 interp::carAngleOff(rRot.z, yaw);
    }
    // Ease back into the lean on the first frame after a compressed suspension.
    rm.carLeanHeld = riding && compressed;
    // On wake the game can reuse the previous placement's speed
    // instead of the velocity we set. A rotation write clears it.
    if (!rotOff && bike && driven && rm.carCarried && moved < 0.01f && poseHoriz > 2.0f &&
        guardedSpeedVec(rm.ped, curVel) &&
        interp::bikeOverspeed(curVel.x * p.vel[0] + curVel.y * p.vel[1], poseHoriz))
        rotOff = true;
    auto setHeadingRad = [&](float hRad) {
        float h = std::fmod(hRad, 6.2831853f);
        if (h < 0.0f) h += 6.2831853f;
        ENTITY::SET_ENTITY_HEADING(rm.ped, h);
    };
    if (rotOff) {
        rm.carYawRate = 0.0f;
        bool localTilted = std::fabs(rRot.x) >= 0.04f || std::fabs(rRot.y) >= 0.04f;
        if (flat && !keepTilt && !localTilted) {
            setHeadingRad(p.heading);
            ++rm.car.rotSet;
        } else {
            // Preserve local suspension tilt on bumps when pose is flat; apply pose ramp/stunt pitch & roll otherwise.
            float setPitch = (keepTilt || flat) ? rRot.x : p.rot[0] * rotScale;
            if (riding) {
                const float pitch = interp::bikePitch(rRot.x, p.rot[0], p.spin[0], frame);
                setPitch = interp::bikeBlend(rRot.x, pitch, assist);
            }
            float setRoll = (keepTilt || flat) ? bank : p.rot[1] * rotScale;
            // Preserve heading at the pitch and roll we actually write this frame.
            if ((riding || coast) && (setPitch != rRot.x || setRoll != rRot.y))
                yaw = interp::bikeYaw(p.heading, setPitch, setRoll);
            setRotation(setPitch, setRoll, yaw * rotScale);
        }
    }
    // At rest: in under 0.3 m/s and 0.3 m across (and settled near wheels or pose height), out over 0.6 m/s or 0.6 m.
    float rideMax = (rm.carRideH > 0.0f ? rm.carRideH : 0.82f) + 0.14f;
    bool settled = isBoat || wheels || std::fabs(dz) < 0.15f || (nearGround && curAgl <= rideMax);
    bool stillBoundIn = grounded ? (settled && errH < 0.3f && std::fabs(dz) < 1.2f) : (err < 0.3f);
    bool stillBoundOut = grounded ? (errH < 0.6f && std::fabs(dz) < 1.5f) : (err < 0.6f);
    if (snap || hangs) rm.carStill = false;
    else if (rm.carStill) rm.carStill = poseSpeed < 0.6f && stillBoundOut;
    else rm.carStill = poseSpeed < 0.3f && stillBoundIn;
    bool still = rm.carStill;
    bool arrestDrift = false;
    float vx = p.vel[0], vy = p.vel[1], vz = p.vel[2];
    if (!snap) {
        // On a bend the usual half-second response leaves a small gap for too long.
        // Close it through horizontal velocity without writing more rotations against the springs.
        float pull = g_cfg.carPull;
        if (((onRoad && level) || steerBike) && poseHoriz > 2.0f)
            pull = interp::bendPull(pull, errH, p.spin[2], frame, age, braking, steerBike ? 150 : g_cfg.carPredictMs);  // (a bike: as measured before)
        float cx = dx * pull, cy = dy * pull, c = std::sqrt(cx * cx + cy * cy);
        if (c > 12.f) { cx *= 12.f / c; cy *= 12.f / c; }
        vx += cx;
        vy += cy;
        if (haveBefore) haveVel = true, curVel = before;
        else if (!offWheels) haveVel = guardedSpeedVec(rm.ped, curVel);
        float dtReal = frame ? std::clamp(static_cast<float>(frame) / 1000.f, 0.004f, 0.1f) : 0.033f;
        float ownZ = haveVel ? curVel.z : (frame ? (cur.z - rm.carPrevZ) / dtReal : 0.f);
        if (grounded) {
            rm.carAirSince = 0;
            // Let suspension & gravity handle vertical motion naturally so tires stay planted without hopping or sinking.
            vz = ownZ;
            if (offWheels) {
                vz = interp::bikeFall(vz, cur.z - rm.carPrevZ, dtReal);
                // Stop a local bounce carrying the bike further above the rider.
                if (aboveRoad) vz = std::min(vz, std::max(p.vel[2], 0.0f));
            }
            // Safety: if somehow pushed well below resting clearance while pose is higher, gently lift out only.
            float tooLow = rm.carRideH > 0.0f ? rm.carRideH * 0.6f : 0.18f;
            if (curAgl >= 0.0f && curAgl < tooLow && dz > 0.15f) vz = std::max(vz, std::min(dz * 2.0f, 1.5f));
            // carLift, upward only: its wheels are on ground below a higher pose
            // (never drive vz downward into pavement).
            if (wheels && dz > 0.15f && dz <= 1.0f) vz += std::clamp(dz * g_cfg.carLift, 0.0f, 1.0f);
            // Its angles were written in this frame: what that takes from its springs (interp::unsink).
            if (wheels && !bike && rm.car.rotSet != writtenBefore) vz = interp::unsink(vz, dz);
            // A rotation write can erase the climb as the front wheel lifts.
            // Keep the rider's upward motion while the copy is still lower.
            if (riding && age < 100)
                vz = interp::bikeRise(vz, p.rot[0], dz, p.vel[2]);
        } else {
            if (!rm.carAirSince) rm.carAirSince = now;
            if (isBoat || hangs || (rm.carAirSince && now - rm.carAirSince > 500)) {
                vz = p.vel[2] + std::clamp(dz * pull, -6.0f, 6.0f);
                ++rm.carAirN;
            } else {
                vz = haveVel ? curVel.z : ownZ - 9.8f * dtReal;
            }
        }
        // Residual throttle can start the copy rolling after the driver stops.
        // Match only the small horizontal drift, leaving vertical motion to the springs.
        if (still && settling && haveVel && age < 125) {
            const float speed2 = curVel.x * curVel.x + curVel.y * curVel.y;
            const float limit = std::max(0.3f, poseHoriz + 0.05f);
            arrestDrift = speed2 > limit * limit && speed2 < 4.0f * 4.0f;
            vx = p.vel[0];
            vy = p.vel[1];
            vz = curVel.z;
        }
    }
    // A copy put down more than about 30 m from us does not move: the game takes the velocity written and leaves it
    // there (it stood until it was 15 m off, car_snap, and jumped: a recorded drive seen from 33 m, 2026-12-21).
    // ACTIVATE_PHYSICS, SET_ENTITY_DYNAMIC, a push or putting it down again at the same place do not free it; putting it
    // at its pose, a little further on, did within a few frames. So such a copy is carried a step each frame,
    // until it moves on from there by itself.
    // Never within 20 m of us: there it moves, and one that does not is held by something, our own car maybe.
    // The correction itself can exceed 0.3 m/s while the driver is stopping.
    // Give the copy time to settle before treating it as stuck.
    const bool stopping = driven && wheels && smallGap && poseSpeed < 0.6f;
    if (still || snap || moved > (rm.carCarried ? std::max(0.03f, 0.5f * step) : 0.02f)) {
        if (rm.carCarried) logf("car %u: carried no more (%s)", id, still ? "it stands" : snap ? "put back" : "it moves by itself");
        rm.carCarried = false;
        // Put back, it moves or stands from there: from where it was, being put there was taken for a move of its own.
        rm.carSpot[0] = snap ? p.pos[0] : cur.x;
        rm.carSpot[1] = snap ? p.pos[1] : cur.y;
        rm.carSpotAt = now;
    } else if (!rm.carCarried && (stuck || missedStep) && interp::farToCarry(ox, oy, cur.z - observer.z) && std::hypot(vx, vy) > 0.3f &&
               (!stopping || now - rm.carSpotAt >= 500)) {
        rm.carCarried = true;
        logf("car %u: does not move by itself: carried (%.2f m off)", id, errH);
    }
    if (rm.carCarried) {
        // Waking a distant vehicle can take several frames. Advance by its motion and
        // a bounded catch-up each frame instead of jumping to the end of the gap.
        const bool limitStep = driven || (keepWaking && driver);
        const float part = limitStep && std::fabs(dz) < 0.4f ? interp::wakeFraction(errH, poseHoriz, frame, bike) : 1.0f;
        const Vector3 next = part < 1.0f ? vec(cur.x + part * dx, cur.y + part * dy, cur.z + part * dz)
                                          : vec(p.pos[0], p.pos[1], p.pos[2]);
        ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, next, FALSE, FALSE, FALSE, -1.0f);
        rm.carSpot[0] = next.x;
        rm.carSpot[1] = next.y;
        vx = p.vel[0];
        vy = p.vel[1];
        vz = p.vel[2];
        ++rm.car.carried;
    }
    // V5: a copy left alone falls asleep, and the game runs no wheels on a car that sleeps: it burnt nothing out with its
    // driver's pedals in it. ACTIVATE_PHYSICS does not wake it; the pull to its place, written every frame, does.
    const bool burning = grounded && rm.controlsAt && now - rm.controlsAt <= 2000 && anim::burnoutPedals(rm.controls);
    // The tyres smoke only while they slide over the ground: on a car held perfectly still they gave one puff and no more
    // (seen in the game, the same car on the same spot). So one that burns out where it stands rocks by 5 mm.
    if (burning && poseHoriz < 0.5f) vx += 0.15f * static_cast<float>(std::sin(static_cast<double>(now) * 0.03));
    if (!still || arrestDrift || burning)
        gta::invoke<void>(0x91692E90E3664484ull, rm.ped, vec(vx, vy, vz));  // SET_ENTITY_VELOCITY
    // Its owner's spin shapes its angles between poses and past the newest (above); its angular velocity is never
    // written (in 0.2.9-beta.4 two players could not get out of their cars while it was written on the other's copy
    // near them, and the host has SET_ENTITY_ANGULAR_VELOCITY as inferred, not checked).
    {
        Vector3 rn = gta::invoke<Vector3>(0x3CD34B701F635079ull, rm.ped, 2);  // GET_ENTITY_ROTATION
        float yawNow = rn.z / rotScale;
        // The measure: how far its pose's spin turned it this second, and how far its copy turned.
        if (p.hasSpin) {
            ++rm.car.spinN;
            rm.car.yawSent += p.spin[2] * static_cast<float>(frame) / 1000.0f;
        }
        if (rm.carHaveYaw && p.hasSpin) rm.car.yawShown += std::remainder(yawNow - rm.carPrevYaw, 6.2831853f);
        rm.carPrevRoll = rn.y;
        rm.carPrevYaw = yawNow;
        rm.carHaveYaw = true;
    }
    rm.carPrevZ = cur.z;
    rm.carPrevT = now;
    rm.lastErr = err;
    // The measure, once a second per car: "car N: off its pose ... above the ground ...".
    float agl = curAgl;
    auto& cs = rm.car;
    ++cs.n;
    cs.errSum += errH;
    if (errH > cs.errMax) cs.errMax = errH;
    cs.aglSum += agl;
    if (agl > cs.aglMax) cs.aglMax = agl;
    cs.poseAglSum += agl + dz;  // the pose's height above our ground here (near enough over a metre or two)
    cs.speedSum += std::sqrt(p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1]);
    cs.wheels += wheels ? 1 : 0;
    cs.still += still ? 1 : 0;
    if (!rm.carSince) rm.carSince = now;
    if (now - rm.carSince >= 1000 && cs.n) {
        {
            Vector3 r = gta::invoke<Vector3>(0x3CD34B701F635079ull, rm.ped, 2);  // GET_ENTITY_ROTATION
            logf("car %u: rot sent p/r/y %.3f/%.3f/%.3f vs shown %.3f/%.3f/%.3f (heading %.3f)", id, p.rot[0],
                 p.rot[1], p.heading, r.x, r.y, r.z, entity_view::heading(rm.ped));
        }
        double speed = cs.speedSum / cs.n;
        // Every second, moving or standing (standing too: is it at its driver's height, does it bounce?).
        logf("car %u: off its pose %.2f m (max %.2f) across, %.2f m above our ground (max %.2f), its pose %.2f m; "
             "%d put back at once; %.1f m/s; on all wheels %d%%, left alone (still) %d%%, rotation written %d%%, turned by a push %d%%",
             id, cs.errSum / cs.n, cs.errMax, cs.aglSum / cs.n, cs.aglMax, cs.poseAglSum / cs.n, cs.snaps, speed,
             cs.wheels * 100 / cs.n, cs.still * 100 / cs.n, cs.rotSet * 100 / cs.n, cs.pushed * 100 / cs.n);
        if (cs.carried) logf("car %u: carried %d%% of frames", id, cs.carried * 100 / cs.n);
        if (rm.carAirN)
            logf("car %u: height as its pose's %d frames (car_air=pose: %s)", id, rm.carAirN, rm.carBoat == 1 ? "a boat" : "off its wheels");
        // Turning with its spin: the copy should turn as far as its pose's spin did, with the rotation
        // written above (2 degrees off) less often than before. An older driver's client sends no spin: no line.
        if (cs.spinN)
            logf("car %u: spin: its copy turned %.3f rad, its pose's spin %.3f rad", id, cs.yawShown, cs.yawSent);
        // Drawn in the present (carTime): how far past its newest pose and behind the present it was drawn, and the
        // steps eased in this second.
        if (!rm.localClock)
            logf("car %u: drawn %.0f ms past its newest pose, %.0f ms behind the present (car_predict_ms %d); %u steps "
                 "eased in, largest %.1f m (over %d ms)",
                 id, cs.aheadSum / cs.n, cs.behindSum / cs.n, g_cfg.carPredictMs, rm.blend.blends - rm.carBlendsSeen,
                 rm.blend.largest, g_cfg.errorBlendMs);
        if (g_riding.car == id && g_riding.frames) {
            logf("car %u: we ride in it: turned by pushes in %d%% of frames, written in %d%%; its turning changed by at most %.0f deg/s "
                 "between two frames; its heading at most %.1f deg off",
                 id, g_riding.pushed * 100 / g_riding.frames, g_riding.written * 100 / g_riding.frames, g_riding.worst * 57.29578f,
                 g_riding.off * 57.29578f);
            g_riding.frames = g_riding.pushed = g_riding.written = 0;
            g_riding.worst = g_riding.off = 0.0f;
        }
        rm.carBlendsSeen = rm.blend.blends;
        rm.blend.largest = 0.0f;
        rm.carAirN = 0;
        cs = {};
        rm.carSince = now;
    }
}

// Its copy stands where it is until the car its player sits in is made (nocar.h). Without collision, as the hidden one: the
// game's create may wait for a taken spot, and this is the spot. Held, or it would fall through the road.
void standForCar(uint16_t id, Remote& rm, uint64_t now) {
    if (rm.noCarPed == rm.ped) return;
    rm.noCarPed = rm.ped;
    ENTITY::SET_ENTITY_COLLISION(rm.ped, FALSE, FALSE, FALSE);
    ENTITY::FREEZE_ENTITY_POSITION(rm.ped, TRUE);
    if (pedOrdersOk(rm.ped, nullptr)) TASK::CLEAR_PED_TASKS(rm.ped, FALSE, FALSE);
    logf("player %u (%s): in vehicle %u, which we have no copy of: stands here until it exists", id, rm.name.c_str(), rm.vehNet);
    setState(id, rm, "stands: no copy of car " + std::to_string(rm.vehNet), now);
}
void standsNoMore(uint16_t id, Remote& rm) {
    if (rm.noCarPed.valid() && rm.noCarPed == rm.ped) {
        ENTITY::FREEZE_ENTITY_POSITION(rm.ped, FALSE);
        ENTITY::SET_ENTITY_COLLISION(rm.ped, TRUE, TRUE, FALSE);
        setState(id, rm, "made", nowMs());
    }
    rm.noCarPed = Ped{};
}

void showAgain(uint16_t id, Remote& rm) {
    rm.noCar.over();
    standsNoMore(id, rm);
    if (!rm.hiddenNoCar) return;
    rm.hiddenNoCar = false;
    ENTITY::SET_ENTITY_VISIBLE(rm.ped, TRUE);
    ENTITY::SET_ENTITY_COLLISION(rm.ped, TRUE, TRUE, FALSE);
    logf("player %u (%s): shown again", id, rm.name.c_str());
    setState(id, rm, "made", nowMs());
}

namespace csync { bool holdDead(uint16_t id, Remote& rm); }  // combatsync.h
// The copy of a dead player still sits where the server says player `id` sits now: it took the seat from the body. The
// game pulls it out when the copy gets in with the animation; one put straight in its seat never could, and stood where
// it was while its car drove off. The body goes until its player lives again (applyNode, NODE_HEALTH).
void clearBody(Entity in, uint16_t id, const Remote& rm) {
    for (auto& [n, body] : g_remotes) {
        if (n == id || body.kind != ENTITY_PLAYER || !body.spawned || !(body.ped == in) || !csync::holdDead(n, body)) continue;
        logf("player %u (%s): seat %d of vehicle %u is theirs now: the body of player %u (%s) is taken out", id, rm.name.c_str(), rm.seat,
             rm.vehNet, n, body.name.c_str());
        deletePed(body);
        body.nextSpawnTry = UINT64_MAX;
        return;
    }
}

// Whether somebody is getting into the seat of player `id`: its copy getting out is their doing.
bool pulledOut(uint16_t id, const Remote& rm, uint64_t now) {
    if (g_jackHold.victim == id && now < g_jackHold.until) return true;
    for (const auto& [n, o] : g_remotes)
        if (n != id && o.kind == ENTITY_PLAYER &&
            (o.board.phase == anim::P_BOARDING ? o.board.veh == rm.vehNet
                                               : o.haveMotion && (o.motion.bits & anim::MB_ENTERING) && o.motion.enterNet == rm.vehNet))
            return true;
    return false;
}

// A remote player in a vehicle (its VEHICLE node): put in its seat, once the vehicle exists here.
// true: it is in a vehicle, nothing else moves it. Out of one: it gets out, then walks.
bool seatPed(uint16_t id, Remote& rm, uint64_t now) {
    bool inAny = pedread::read(rm.ped, pedread::State::in_any_vehicle);
    if (inAny) rm.inCarAt = now;
    if (!rm.vehNet) {
        showAgain(id, rm);
        if (!inAny) {
            rm.leaving = 0;
            rm.keptIn = false;
            return false;
        }
        // Its copy sat down (getting in with the animation) before its sender did: its VEHICLE node is
        // still to come. Pulled out here, it was told to get in again (twice in a row, the car leaving meanwhile).
        // Left in while its MOTION node says it is getting in (6 s at most, as long as the animation is given).
        bool gettingIn = rm.haveMotion && (rm.motion.bits & anim::MB_ENTERING) && rm.motion.enterNet && now - rm.motionAt < 6000;
        if (gettingIn && !rm.leaving) {
            if (!rm.keptIn) {
                rm.keptIn = true;
                logf("enter anim: player %u (%s) sat down before its sender: left in until its VEHICLE node comes", id, rm.name.c_str());
            }
            return true;
        }
        rm.keptIn = false;
        if (!rm.leaving) {
            gta::invoke<void>(0xC090DDB8AFB2AB20ull, rm.ped, 0, 0);  // TASK_LEAVE_ANY_VEHICLE
            rm.leaving = now;
        }
        return now - rm.leaving < 2500;
    }
    rm.leaving = 0;
    Vehicle v = vehicleFor(rm.vehNet);
    if (!v.valid()) {
        // No copy of its vehicle (not made yet, or it would not load): walking to the pose looks like flying at
        // seat height beside a car that is not there. Hidden and without collision instead, kept at its pose
        // so it shows up in place once the car exists. One that stood on foot by a car that stands stays seen (nocar.h).
        Pose p;
        const bool have = poseAt(rm, renderTime(rm, now), p);
        if (have && rm.kind == ENTITY_PLAYER && !rm.hiddenNoCar) {
            const Vector3 c = entity_view::coords(rm.ped, FALSE);
            const float away = std::hypot(std::hypot(p.pos[0] - c.x, p.pos[1] - c.y), p.pos[2] - c.z);
            const float speed = std::hypot(std::hypot(p.vel[0], p.vel[1]), p.vel[2]);
            if (rm.noCar.step(rm.vehNet, rm.inCarAt, speed, away, now) == nocar::STANDS) {
                standForCar(id, rm, now);
                return true;
            }
            standsNoMore(id, rm);
        }
        if (!rm.hiddenNoCar) {
            rm.hiddenNoCar = true;
            ENTITY::SET_ENTITY_VISIBLE(rm.ped, FALSE);
            ENTITY::SET_ENTITY_COLLISION(rm.ped, FALSE, FALSE, FALSE);
            logf("player %u (%s): in vehicle %u, which we have no copy of: hidden until it exists", id, rm.name.c_str(), rm.vehNet);
            setState(id, rm, "hidden: no copy of car " + std::to_string(rm.vehNet), now);
        }
        if (have) ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(p.pos[0], p.pos[1], p.pos[2]), FALSE, FALSE, FALSE, -1.0f);
        return true;
    }
    showAgain(id, rm);
    Entity in = pedInSeat(v, rm.seat);
    // We are pulling it out of that seat: its VEHICLE node is late, it is not put back in.
    if (g_jackHold.victim == id && g_jackHold.net == rm.vehNet && g_jackHold.seat == rm.seat && now < g_jackHold.until && in != rm.ped)
        return true;
    static const seatkeep::Params kKeep;
    rm.keep.at(rm.vehNet, rm.seat);
    if (in == rm.ped && rm.keep.sits(kKeep, now, pedread::getting_out(rm.ped, v) && !pulledOut(id, rm, now)) && pedOrdersOk(rm.ped, nullptr)) {
        rm.lastSeatTry = now;
        gta::invoke<void>(0x61E3F9C208A4F29Dull, rm.ped, v, static_cast<int>(rm.seat));  // SET_PED_INTO_VEHICLE
        logf("seat keep: player %u (%s): its copy gets out of vehicle %u by itself: put back in seat %d", id, rm.name.c_str(), rm.vehNet, rm.seat);
    }
    const bool soon = in != rm.ped && !in.valid() && rm.keep.off(kKeep, now, rm.lastSeatTry);
    if (in != rm.ped && (now - rm.lastSeatTry > 1000 || soon)) {
        if (soon) {
            logf("seat keep: player %u (%s): its copy came off vehicle %u at %.1f m/s (%d so far)%s", id, rm.name.c_str(), rm.vehNet,
                 entity_view::speed(v), rm.keep.cameOff, rm.keep.hard() ? ": what it does is cleared" : "");
            if (rm.keep.hard() && pedOrdersOk(rm.ped, nullptr)) TASK::CLEAR_PED_TASKS_IMMEDIATELY(rm.ped, FALSE, FALSE);
        }
        bool first = rm.lastSeatTry == 0;
        rm.lastSeatTry = now;
        if (in.valid()) {
            if (first) logf("player %u (%s): seat %d of vehicle %u is taken", id, rm.name.c_str(), rm.seat, rm.vehNet);
            else if (rm.kind == ENTITY_PLAYER) clearBody(in, id, rm);
        } else {
            gta::invoke<void>(0x61E3F9C208A4F29Dull, rm.ped, v, static_cast<int>(rm.seat));  // SET_PED_INTO_VEHICLE
            logf("player %u (%s): put in vehicle %u, seat %d", id, rm.name.c_str(), rm.vehNet, rm.seat);
        }
    }
    // driveby_sync: seated and aiming (its WEAPON node said so in the last 1.5 s), it leans out and aims there.
    if (in == rm.ped && rm.kind == ENTITY_PLAYER)
        polishsync::drivebyRemote(id, rm.ped, rm.aiming && rm.weapon && rm.aimAtWhen && now - rm.aimAtWhen < 1500, rm.aimAt, now);
    return true;
}

// The weapon a remote holds: this build has no GIVE_WEAPON_TO_PED native, so where weaponsync.h cannot give it it is
// only put in hand (works if the ped has it; weaponsync.h gives it first); guarded, as the arguments are a guess.
bool guardedSetWeapon(Ped ped, uint64_t weapon) {
    __try {
        gta::invoke<void>(0xAB6883F352096D4Dull, ped, weapon, TRUE, 0, FALSE, FALSE, 0);  // SET_CURRENT_PED_WEAPON
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// The game's entity pools (layout from RAGEngineer/GTAVI-Classes, checked against this build: the ped and
// vehicle create handlers sit at the RVAs it gives). fwEntityPoolTable at +0xABBE7C0 holds a pool per entity
// type (2 vehicle, 3 ped, 4 object); an entity's +0x20 is its dynamic data, whose +0x60 is the model info, whose
// +0x60 is the 64-bit model key and +0x68 the name's joaat. Every read is guarded.
struct KeyPath { int depth = 0, a = 0, b = 0, c = 0; };
KeyPath g_keyPath;  // the first path scanForKey found (depth 0: none)
bool plausiblePtr(uint64_t v) { return v > 0x10000 && v < 0x7FFFFFFFFFFFull && (v & 7) == 0; }
// The model info from a model index: the game's own lookup (+0x4E929D0, reads two tables, no side effects), as
// GET_ENTITY_MODEL does it in this build (disassembled 2026-12-10): entity +0x20 -> dynamic data, its +0x5C (u32)
// -> model index -> this lookup -> model info, whose +0x60 is the 64-bit key.
uint64_t modelInfoOf(uint32_t index) {
    uintptr_t base = reinterpret_cast<uintptr_t>(vimp::host::gameBase());
    if (!base) return 0;
    using Fn = uint64_t (*)(uint32_t);
    __try { return reinterpret_cast<Fn>(base + 0x4E929D0)(index); } __except (EXCEPTION_EXECUTE_HANDLER) { return 0; }
}
struct PoolModel { uint64_t key; uint32_t nameHash; int count; };
bool readU64(uintptr_t a, uint64_t& v) {
    __try { v = *reinterpret_cast<const uint64_t*>(a); return true; } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool readU32(uintptr_t a, uint32_t& v) {
    __try { v = *reinterpret_cast<const uint32_t*>(a); return true; } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
std::vector<PoolModel> poolModels(int type, int maxSlots, int& used, int& valid) {
    std::vector<PoolModel> out;
    used = valid = 0;
    uintptr_t base = reinterpret_cast<uintptr_t>(vimp::host::gameBase());
    uint64_t pool = 0, entries = 0, flagsPtr = 0;
    uint32_t item = 0, usedCount = 0, mask = 0;
    if (!base || !readU64(base + 0xABBE7C0 + 8 * (type & 0x1F), pool) || !pool) return out;
    if (!readU64(pool, entries) || !readU32(pool + 8, item) || !readU32(pool + 0x10, usedCount) || !readU64(pool + 0x28, flagsPtr) ||
        !readU32(pool + 0x30, mask) || !entries || !item || !flagsPtr)
        return out;
    used = static_cast<int>(usedCount);
    for (int i = 0; i < maxSlots && valid < used; ++i) {
        uint32_t fl = 0;
        if (!readU32(flagsPtr + 4ull * i, fl)) break;
        if (!mask || (fl & mask) != mask) continue;
        uintptr_t e = entries + static_cast<uintptr_t>(i) * item;
        uint32_t et = 0;
        uint64_t dyn = 0, mi = 0, key = 0;
        uint32_t nh = 0;
        if (!readU32(e + 0x30, et) || (et & 0xFF) != static_cast<uint32_t>(type)) continue;
        ++valid;
        uint32_t idx = 0;
        if (readU64(e + 0x20, dyn) && dyn && readU32(dyn + 0x5C, idx)) mi = modelInfoOf(idx);
        if (!mi || !readU64(mi + 0x60, key) || !readU32(mi + 0x68, nh) || !key) {
            // Else the path found on our own ped (scanForKey), if any.
            uint64_t p1 = 0, p2 = 0;
            key = 0;
            bool ok = g_keyPath.depth == 1 ? readU64(e + g_keyPath.a, key)
                    : g_keyPath.depth == 2 ? readU64(e + g_keyPath.a, p1) && plausiblePtr(p1) && readU64(p1 + g_keyPath.b, key)
                    : g_keyPath.depth == 3 ? readU64(e + g_keyPath.a, p1) && plausiblePtr(p1) && readU64(p1 + g_keyPath.b, p2) &&
                                                 plausiblePtr(p2) && readU64(p2 + g_keyPath.c, key)
                                           : false;
            if (!ok || !key) continue;
        }
        bool seen = false;
        for (auto& m : out)
            if (m.key == key) { ++m.count; seen = true; }
        if (!seen) out.push_back({key, nh, 1});
    }
    return out;
}

// The entities in a pool (2 vehicles, 3 peds), as the game's own pointers (population.h counts the ones near us).
std::vector<uintptr_t> poolEntries(int type, int maxSlots) {
    std::vector<uintptr_t> out;
    uintptr_t base = reinterpret_cast<uintptr_t>(vimp::host::gameBase());
    uint64_t pool = 0, entries = 0, flagsPtr = 0;
    uint32_t item = 0, usedCount = 0, mask = 0;
    if (!base || !readU64(base + 0xABBE7C0 + 8 * (type & 0x1F), pool) || !pool) return out;
    if (!readU64(pool, entries) || !readU32(pool + 8, item) || !readU32(pool + 0x10, usedCount) || !readU64(pool + 0x28, flagsPtr) ||
        !readU32(pool + 0x30, mask) || !entries || !item || !flagsPtr)
        return out;
    for (int i = 0; i < maxSlots && out.size() < usedCount; ++i) {
        uint32_t fl = 0, et = 0;
        if (!readU32(flagsPtr + 4ull * i, fl)) break;
        if (!mask || (fl & mask) != mask) continue;
        uintptr_t e = entries + static_cast<uintptr_t>(i) * item;
        if (!readU32(e + 0x30, et) || (et & 0xFF) != static_cast<uint32_t>(type)) continue;
        out.push_back(e);
    }
    return out;
}

bool readF32(uintptr_t a, float& v) {
    __try { v = *reinterpret_cast<const float*>(a); return true; } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// Where the model key sits: resolve our own ped (fwEntity* from its 16-byte handle: +0xC51680, what GET_ENTITY_MODEL uses)
// and look for a known key up to three pointer steps away. Logs every path found (tests only).
uintptr_t resolveEntity(const void* handle) {
    uintptr_t base = reinterpret_cast<uintptr_t>(vimp::host::gameBase());
    if (!base) return 0;
    using Fn = uintptr_t (*)(const void*);
    __try { return reinterpret_cast<Fn>(base + 0xC51680)(handle); } __except (EXCEPTION_EXECUTE_HANDLER) { return 0; }
}
// The 64-bit model key of any entity, read the way GET_ENTITY_MODEL does it in this build (checked in game on
// 2026-12-10: 482 vehicles, 109 models, our ped's key found). 0 if the entity does not resolve.
uint64_t modelKeyOf(Entity ent) {
    uintptr_t e = resolveEntity(&ent);
    uint64_t dyn = 0, mi = 0, key = 0;
    uint32_t idx = 0;
    if (!e || !readU64(e + 0x20, dyn) || !dyn || !readU32(dyn + 0x5C, idx)) return 0;
    mi = modelInfoOf(idx);
    if (!mi || !readU64(mi + 0x60, key)) return 0;
    return key;
}

// The joaat of the name of an entity's model: the model info's +0x68, beside the key at +0x60 (the same path as
// modelKeyOf). 0 if the entity does not resolve or the read fails.
uint32_t modelNameHashOf(Entity ent) {
    uintptr_t e = resolveEntity(&ent);
    uint64_t dyn = 0, mi = 0;
    uint32_t idx = 0, nh = 0;
    if (!e || !readU64(e + 0x20, dyn) || !dyn || !readU32(dyn + 0x5C, idx)) return 0;
    mi = modelInfoOf(idx);
    if (!mi || !readU32(mi + 0x68, nh)) return 0;
    return nh;
}

// The model of a car we are in, to send: GET_ENTITY_MODEL, checked with IS_MODEL_A_VEHICLE; if that gives no
// vehicle model, the key read from the entity itself.
uint64_t vehicleModelOf(Vehicle veh, bool reportFallback = true) {
    uint64_t byNative = modelOf(veh);
    if (byNative && gta::invoke<BOOL>(0xD21824F5CAB09D98ull, byNative)) return byNative;  // IS_MODEL_A_VEHICLE
    uint64_t byReader = modelKeyOf(veh);
    if (reportFallback)
        logf("vehicle model: GET_ENTITY_MODEL gave 0x%016llX (not a vehicle model), the entity reader 0x%016llX",
             (unsigned long long)byNative, (unsigned long long)byReader);
    return byReader ? byReader : byNative;
}

void scanForKey(uintptr_t e, uint64_t key, const char* what) {
    int found = 0;
    logf("keyscan %s: entity at %p", what, reinterpret_cast<void*>(e));
    for (int o = 0; o < 0x60; o += 8) {
        uint64_t v = 0;
        readU64(e + o, v);
        logf("keyscan %s:   +0x%02X = 0x%016llX", what, o, (unsigned long long)v);
    }
    for (int a = 0; a < 0x400 && found < 24; a += 8) {
        uint64_t v1 = 0;
        if (!readU64(e + a, v1)) break;
        if (v1 == key) { logf("keyscan %s: key at +0x%X", what, a); if (!found++) g_keyPath = {1, a, 0, 0}; }
        if (!plausiblePtr(v1)) continue;
        for (int b = 0; b < 0x400 && found < 24; b += 8) {
            uint64_t v2 = 0;
            if (!readU64(v1 + b, v2)) break;
            if (v2 == key) { logf("keyscan %s: key at [+0x%X]+0x%X", what, a, b); if (!found++) g_keyPath = {2, a, b, 0}; }
            if (!plausiblePtr(v2) || a >= 0x200) continue;
            for (int c = 0; c < 0x200 && found < 24; c += 8) {
                uint64_t v3 = 0;
                if (!readU64(v2 + c, v3)) break;
                if (v3 == key) { logf("keyscan %s: key at [[+0x%X]+0x%X]+0x%X", what, a, b, c); if (!found++) g_keyPath = {3, a, b, c}; }
            }
        }
    }
    logf("keyscan %s: %d paths", what, found);
}

// Black box: every order, placing and clearing on a remote ped, one line each, flushed (vimp-cajanegra.log
// beside vimp.log): if the game closes, the last lines say what was done to which ped just before.
void bb(uint16_t id, const char* what, const float* at = nullptr, float extra = 0) {
    static FILE* f = nullptr;
    static bool tried = false;
    if (!tried) {
        tried = true;
        std::string name = g_logName;  // vimp-xxx.log -> vimp-xxx-cajanegra.log
        size_t dot = name.rfind('.');
        name = (dot == std::string::npos ? name : name.substr(0, dot)) + "-cajanegra.log";
        f = _fsopen((g_dir + name).c_str(), "w", _SH_DENYNO);
    }
    if (!f) return;
    uint64_t t = nowMs();
    if (at) std::fprintf(f, "%llu %u %s %.2f %.2f %.2f %.2f\n", (unsigned long long)t, id, what, at[0], at[1], at[2], extra);
    else std::fprintf(f, "%llu %u %s %.2f\n", (unsigned long long)t, id, what, extra);
    std::fflush(f);
}

namespace wsync { bool apply(uint16_t id, Remote& rm, uint64_t now); }  // weaponsync.h

void applyWeapon(uint16_t id, Remote& rm) {
    if (wsync::apply(id, rm, nowMs())) return;  // weaponsync.h: given, drawn and put away there
    if (rm.weapon == rm.weaponTried) return;
    rm.weaponTried = rm.weapon;
    bool ok = guardedSetWeapon(rm.ped, rm.weapon);
    logf("player %u (%s): weapon 0x%016llX%s, put in hand: %s", id, rm.name.c_str(), (unsigned long long)rm.weapon,
         rm.aiming ? " (aiming)" : "", ok ? "asked" : "crashed (guarded)");
}

// At most one creation per frame: spawnPed waits a few frames itself.
namespace csync { void tame(uint16_t id, Remote& rm); }  // combatsync.h

namespace npcsync {  // npcsync.h
void applyReact(Remote& rm);
bool mayMake(const Remote& rm, int making);
bool holdDead(Remote& rm);
}

// While the game refuses cars the nearest are the ones to have: the farthest copy nobody sits in goes for the nearest car
// still to be made, one a second. Both lists: how far (leadDist2), and the entity; `wanting` nearest first.
void carGivesWay(const std::vector<std::pair<float, uint16_t>>& wanting, const std::vector<std::pair<float, uint16_t>>& made, Ped me,
                 uint64_t now) {
    if (!g_carsRefused || g_carRoom || now < g_nextGiveWay) return;
    const std::pair<float, uint16_t>* want = nullptr;
    for (const auto& w : wanting) {
        const Remote& rm = g_remotes[w.second];
        if (rm.kind != ENTITY_VEHICLE || !rm.haveInfo || beingMade(w.second, rm)) continue;
        want = &w;
        break;
    }
    if (!want) return;
    std::unordered_set<uint16_t> taken;  // someone sits in it, in anybody's game
    for (const auto& [_, rm] : g_remotes)
        if (rm.kind != ENTITY_VEHICLE && rm.vehNet) taken.insert(rm.vehNet);
    const std::pair<float, uint16_t>* last = nullptr;
    for (const auto& m : made) {
        if (taken.count(m.second) || (last && m.first <= last->first)) continue;
        if (pedread::in_vehicle(me, g_remotes[m.second].ped)) continue;
        last = &m;
    }
    if (!last || !player_spawn::givesWay(last->first, want->first)) return;
    Remote& gone = g_remotes[last->second];
    deletePed(gone);
    gone.nextSpawnTry = now + 10000;
    setState(last->second, gone, "gave way to a nearer car", now);
    g_remotes[want->second].nextSpawnTry = now;
    g_carRoom = true;
    g_nextGiveWay = now + 1000;
}

bool trySpawn(uint16_t id, Remote& rm, uint64_t now) {
    if (rm.spawned) return false;
    if (rm.kind == ENTITY_VEHICLE) return now >= rm.nextSpawnTry || beingMade(id, rm) ? trySpawnVehicle(id, rm, now) : false;
    if (rm.kind == ENTITY_PED) {
        // A person someone shares: its own model only (no fallback: a crowd of our model).
        const bool making = beingMade(id, rm);
        if (!making && rm.kind == ENTITY_PED && now < g_peopleHoldUntil) return false;
        if (!making && (!npcsync::mayMake(rm, jobsOf(false)) || (g_peopleRefused && jobsOf(false)))) return false;
        // S11: adopt a matching local ambient ped within 2.5 m instead of double-spawning.
        Ped adopted;
        if (!making && npcsync::adoptAmbient(rm, adopted)) {
            polishsync::forgetInjuredBody(id);
            rm.ped = adopted;
            rm.spawned = true;
            rm.spawnedModel = rm.model;
            rm.follow.standing = false;
            rm.follow.lastTask = 0;
            ENTITY::SET_ENTITY_INVINCIBLE(adopted, TRUE);
            PED::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS(adopted, TRUE);
            csync::tame(id, rm);
            npcsync::applyReact(rm);
            setState(id, rm, "adopted", now);
            return true;
        }
    } else if (rm.kind != ENTITY_PLAYER) return false;
    SpawnJob got;
    if (!spawnResult(id, rm, got)) {
        if (now < rm.nextSpawnTry || beingMade(id, rm)) return false;
        // Wait up to 2 s for the name and model; then go with ours.
        if (!rm.haveInfo && now - rm.firstSeen < 2000) return false;
        Pose p;
        if (!poseAt(rm, renderTime(rm, now), p)) return false;
        // Their own model (Jason, Lucia, a skin...) unless it already failed this session; then ours. A person of the
        // street: always its own, asked for again until it comes (below).
        uint64_t model = rm.kind == ENTITY_PED ? rm.model : (rm.model && !badModel(rm.model) && !rm.playerSpawn.useFallback()) ? rm.model : g_cfg.model;
        if (rm.kind == ENTITY_PLAYER) {
            switch (prepareModel(g_playerModels, model, now)) {
            case player_spawn::Load::queued:
                rm.nextSpawnTry = now + 100;
                return false;
            case player_spawn::Load::retry:
                if (model != g_cfg.model) rm.playerSpawn.timeout();
                rm.nextSpawnTry = now + 3000;
                logf("player %u: model 0x%016llX still streaming; %s in 3 s", id, (unsigned long long)model,
                     rm.playerSpawn.useFallback() && model != g_cfg.model ? "try fallback" : "retry");
                return false;
            case player_spawn::Load::ready:
                break;
            }
        } else {
            const player_spawn::Load load = prepareModel(g_worldModels, model, now);
            if (load != player_spawn::Load::ready) {
                rm.nextSpawnTry = now + (load == player_spawn::Load::retry ? 3000 : 100);
                return false;
            }
        }
        if (!player_spawn::mayTakeSlot(freeJobs(), rm.kind == ENTITY_PLAYER)) return false;
        setState(id, rm, "creating", now);
        askSpawn(id, rm, false, model, p.pos, p.heading, now);
        return true;
    }
    now = got.asked;
    uint64_t model = got.model;
    Ped ped = got.out;
    BOOL ok = got.ok;
    uint64_t after = got.done;
    float asked[3] = {got.pos.x, got.pos.y, got.pos.z};
    if (!ok || !ped.valid()) {
        ++rm.spawnFails;
        // A streaming timeout does not establish that the model is unsupported.
        if (got.player && got.modelTimedOut) {
            if (model != g_cfg.model) rm.playerSpawn.timeout();
            rm.nextSpawnTry = after + (rm.spawnFails >= 4 ? 30000 : 3000);
            return true;
        }
        // A person someone shares: a refusal is a busy moment of the game (300 frames, 7 s, with a full street coming in
        // at once: 24 Dec 2026), not a bad model. Marked as one, everybody with it was missing until a restart.
        if (rm.kind == ENTITY_PED) {
            g_peopleRefused = true;
            rm.nextSpawnTry = after + (rm.spawnFails >= 8 ? 30000 : rm.spawnFails >= 4 ? 10000 : 3000);
            static uint64_t heldSaidAt = 0;
            if (!heldSaidAt || after - heldSaidAt >= 5000) {
                heldSaidAt = after;
                logf("person %u refused: %s", id, clearworld::peopleHeld(pedread::local_ped()).c_str());
            }
            if (rm.spawnFails == 1 || rm.spawnFails % 4 == 0)
                logf("person %u: spawnPed 0x%016llX refused after %llu ms (try %d), again in %llu s", id, (unsigned long long)model,
                     (unsigned long long)(after - now), rm.spawnFails, (unsigned long long)((rm.nextSpawnTry - after) / 1000));
            return true;
        }
        // Refused in a full street, the model is not to blame: with it marked bad, that player was somebody else for the rest
        // of the session. Room is made, and it is asked for again.
        if (rm.kind == ENTITY_PLAYER && rm.spawnFails <= 5 && freePeople(pedread::local_ped(), kPeopleFreed, "a player's copy")) {
            rm.nextSpawnTry = after + 500;
            return true;
        }
        if (model != g_cfg.model && !badModel(model)) {
            g_badModels.push_back(model);
            logf("model 0x%016llX can't be made here (%llu ms): players with it show as 0x%016llX", (unsigned long long)model,
                 (unsigned long long)(after - now), (unsigned long long)g_cfg.model);
            return true;  // the fallback model on the next frame
        }
        rm.nextSpawnTry = after + 3000;
        logf("player %u (%s): spawnPed 0x%016llX refused (try %d), again in 3 s", id, rm.name.c_str(),
             (unsigned long long)model, rm.spawnFails);
        return true;
    }
    if (rm.kind == ENTITY_PED) g_peopleRefused = false;
    polishsync::forgetInjuredBody(id);
    rm.ped = ped;
    rm.spawned = true;
    rm.spawnedModel = model;
    rm.follow.standing = false;
    rm.follow.lastTask = 0;
    ENTITY::SET_ENTITY_AS_MISSION_ENTITY(ped, TRUE, TRUE);
    ENTITY::SET_ENTITY_INVINCIBLE(ped, TRUE);
    PED::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS(ped, TRUE);
    // Running into the copy with the keyboard crashed the game (0xc0000005, 8 of 11 runs with it 2 m away,
    // 0 of 2 without it near): no ragdoll for remote peds.
    PED::SET_PED_CAN_RAGDOLL(ped, FALSE);
    PED::SET_PED_CAN_RAGDOLL_FROM_PLAYER_IMPACT(ped, FALSE);
    pedread::stay_seated(ped);
    // A created ped is not always drawn: gta6-coop had to make it visible and opaque itself.
    ENTITY::SET_ENTITY_VISIBLE(ped, TRUE);
    ENTITY::SET_ENTITY_ALPHA(ped, 255, FALSE);
    csync::tame(id, rm);  // can be aimed at, and hurt while the server's PvP is on
    // Made 1 m above the spot asked for, it hung there until it was first moved, up to 10 s for a player who stands. It
    // came down during its first blow: a lunge then went on 2 m through its rival (2026-12-23).
    ENTITY::SET_ENTITY_COORDS_NO_OFFSET(ped, vec(asked[0], asked[1], asked[2]), FALSE, FALSE, FALSE, -1.0f);
    Vector3 at = entity_view::coords(ped, FALSE);
    logf("player %u (%s): ped 0x%016llX created in %llu ms at %.1f %.1f %.1f (asked %.1f %.1f %.1f), visible %d", id,
         rm.name.c_str(), (unsigned long long)model, (unsigned long long)(after - now), at.x, at.y, at.z, asked[0], asked[1], asked[2],
         (int)ENTITY::IS_ENTITY_VISIBLE(ped));
    if (got.player)
        logf("player %u: accepted spawn (scope=%llu appearance=%llu life=%llu)", id,
             (unsigned long long)got.playerStamp.occurrence, (unsigned long long)got.playerStamp.appearance,
             (unsigned long long)got.playerStamp.life);
    if (rm.kind == ENTITY_PED) npcsync::applyReact(rm);
    setState(id, rm, "made", after);
    return true;
}

// How the copies' jumps went (the "jump test" line). A moving copy is given TASK_JUMP and keeps its run; a standing one is
// put in the walk motion state and given _TASK_JUMP_TO_COORD to its take-off spot the next frame. With no jump animation
// in 400 ms it follows its player's height.
struct JumpStats { int tried = 0, jumped = 0, anim = 0; } g_jumps;
int g_jumpRetries = 0;  // a copy told to jump again (drive)

std::string jumpSummary() {
    char b[64];
    snprintf(b, sizeof b, " anim %d rose %d of %d", g_jumps.anim, g_jumps.jumped, g_jumps.tried);
    return b;
}

// How far the mirror's ped is from where it should be, its heading and gait against ours (as they
// were `mirror_delay_ms` ago); every 10 s a line in the log. This is the number to improve.
void mirrorMeasure(Remote& rm, const Pose& want, float err, uint64_t now) {
    float h = entity_view::heading(rm.ped);
    float dh = std::fabs(std::fmod((h - want.heading) * 57.29578f + 540.0f, 360.0f) - 180.0f);  // radians in this build
    int gotGait = stateFlags(rm.ped) & GAIT_MASK, wantGait = want.flags & GAIT_MASK;
    bool gaitOk = gotGait == wantGait;
    float sp = std::sqrt(want.vel[0] * want.vel[0] + want.vel[1] * want.vel[1]);
    double lag = 0;
    // The ped's speed from its own positions (no GET_ENTITY_SPEED on it: one suspect of a crash). Kept per copy: as
    // statics here, with two players (or the mirror and one) each frame measured one ped against the other.
    float* lastXY = rm.measXY;
    uint64_t& lastT = rm.measT;
    Vector3 here = entity_view::coords(rm.ped, FALSE);
    float pedSpeed = 0.f;
    if (lastT && now > lastT && now - lastT < 500)
        pedSpeed = std::hypot(here.x - lastXY[0], here.y - lastXY[1]) / ((now - lastT) / 1000.0f);
    lastXY[0] = here.x;
    lastXY[1] = here.y;
    lastT = now;
    // The ped's gait from its speed, smoothed over ~0.3 s (one frame's step is noisy).
    float& smooth = rm.measSmooth;
    uint64_t& smoothAt = rm.measSmoothAt;
    int speedGait = -1;
    if (lastT == now && smoothAt && now - smoothAt < 500) {
        float a = std::fmin((now - smoothAt) / 300.0f, 1.0f);
        smooth += (pedSpeed - smooth) * a;
        speedGait = smooth < 0.4f ? 0 : (smooth < 2.4f ? 1 : (smooth < 4.4f ? 2 : 3));
    }
    smoothAt = now;
    if (sp > 1.0f) {
        Vector3 c = entity_view::coords(rm.ped, FALSE);
        lag = ((c.x - want.pos[0]) * want.vel[0] + (c.y - want.pos[1]) * want.vel[1]) / sp;
    }
    for (MirrorStats* m : {&g_mstats, &g_mtotal}) {
        if (!m->since) m->since = now;
        ++m->n;
        m->errSum += err;
        if (err > m->errMax) m->errMax = err;
        m->headSum += dh;
        if (gaitOk) ++m->gaitMatch;
        ++m->gm[wantGait][gotGait];
        if (speedGait >= 0) {
            // Rows by the pose's own speed (same bins): the sender's flags are no measure, its speed under
            // "run" is 27 % walk, 22 % run and 47 % sprint by these bins (turns, the gait's own range).
            int wantSpeedGait = sp < 0.4f ? 0 : (sp < 2.4f ? 1 : (sp < 4.4f ? 2 : 3));
            ++m->gs[wantSpeedGait][speedGait];
            if (std::abs(speedGait - wantSpeedGait) <= (wantSpeedGait >= 2 ? 1 : 0)) ++m->gaitSpeedMatch;
        }
        if (sp > 1.0f) {
            m->lagSum += lag;
            ++m->lagN;
            m->speedSum += pedSpeed;
            m->wantSpeedSum += sp;
        }
    }
}

// Every 10 s, the mirror's numbers: on foot, and in a vehicle.
std::string g_mirrorLine = "mirror: waiting for 10 s of data";

void mirrorReport(uint64_t now) {
    MirrorStats& m = g_mstats;
    if (!g_cfg.mirror && !g_cfg.observe) return;
    if (!m.since) m.since = now;
    if (now - m.since < 10000) return;
    char line[200];
    snprintf(line, sizeof line, "mirror (10 s): off avg %.2f m max %.2f m | gait %d%% | car same seat %d%%, car off %.2f m",
             m.n ? m.errSum / m.n : 0.0, m.errMax, m.n ? m.gaitMatch * 100 / m.n : 0,
             m.vehFrames ? m.vehMatch * 100 / m.vehFrames : 0, m.carN ? m.carErrSum / m.carN : 0.0);
    g_mirrorLine = line;
    if (m.n)
        logf("mirror: %d frames | position off avg %.2f m, max %.2f m | heading off avg %.0f deg | gait matches %d%% | placed %d times | jumps%s",
             m.n, m.errSum / m.n, m.errMax, m.headSum / m.n, m.gaitMatch * 100 / m.n, m.placed, jumpSummary().c_str());
    if (m.vehFrames || m.carN)
        logf("mirror: in a vehicle %d ticks, mirror in its copy's same seat %d%% | its car off avg %.2f m, max %.2f m (%d frames)",
             m.vehFrames, m.vehFrames ? m.vehMatch * 100 / m.vehFrames : 0, m.carN ? m.carErrSum / m.carN : 0.0,
             m.carErrMax, m.carN);
    m = MirrorStats{};
    m.since = now;
}


bool readCurrentWeapon(Ped me, uint32_t& hash);
uint64_t currentWeapon(Ped me);
void pushNode(uint16_t net, uint8_t node, const std::vector<uint8_t>& data);
void pushControls(uint16_t net, const std::vector<uint8_t>& data);
void pushEvent(uint8_t event, const std::vector<uint8_t>& data, uint64_t now);
// A copy in cover whose player aims or fires over it (aimsync.h, included after animsync.h, which asks it). Down: it
// stays in cover; Up: it is up with its weapon out; Back: that is over, it goes into cover again.
namespace aimsync {
enum class CoverStep { Down, Up, Back };
CoverStep coverFrame(uint16_t id, Remote& rm, const float pose[3], uint64_t now);
}  // namespace aimsync
}  // namespace
#include "animsync.h"
namespace {

#include "pendingguard.h"
#include "pedbody.h"
#include "playerbones.h"
#include "boom.h"
#include "worldsync.h"
#include "vehsync.h"
#include "localplate.h"
#include "signtext.h"
#include "dentsample.h"
#include "drivetrainread.h"
#include "weaponsync.h"
#include "car_tools.h"
#include "outfitsync.h"
#include "aimsync.h"
#include "combatsync.h"
#include "blips.h"
#include "syncreport.h"

// Apply equal and opposite impulses on either side of the centre to turn without
// a net push. Use the same APPLY_FORCE_TO_ENTITY flags as csync::guardedPush.
static bool applyTurnImpulse(Vehicle car, float amount) {
    static int available = -1;
    constexpr vimp::gamehost::NativeId applyForce{csync::kApplyForce};
    if (available < 0) available = vimp::gamehost::has_native(applyForce) ? 1 : 0;
    if (!available) return false;
    if (amount == 0.0f) return true;
    __try {
        gta::invoke<void>(csync::kApplyForce, car, 1, vec(-amount, 0, 0), vec(0, 1.4f, 0), 0, FALSE, TRUE, TRUE, FALSE, TRUE);
        gta::invoke<void>(csync::kApplyForce, car, 1, vec(amount, 0, 0), vec(0, -1.4f, 0), 0, FALSE, TRUE, TRUE, FALSE, TRUE);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        available = 0;
        logf("car: APPLY_FORCE_TO_ENTITY faulted (guarded), turning by rotation alone");
        return false;
    }
}

// task_gate: one condition of a remote ped, from the game (guarded: an unreadable one blocks, see taskgate.h).
// Cache the availability in a separate function to keep aggregate construction
// out of the MSVC SEH function. The first probe still precedes the guarded call.
bool haveGettingUpNative() {
    static const bool available = vimp::gamehost::has_native({0x0D0FF113D58B1E2Aull});  // IS_PED_GETTING_UP
    return available;
}
int taskGateAsk(Ped ped, taskgate::Cond c) {
    const bool haveGettingUp = haveGettingUpNative();
    __try {
        switch (c) {
        case taskgate::DEAD: return ENTITY::IS_ENTITY_DEAD(ped) ? taskgate::kYes : taskgate::kNo;
        case taskgate::RAGDOLL: return pedread::read(ped, pedread::State::ragdoll) ? taskgate::kYes : taskgate::kNo;
        case taskgate::FALLING: return pedread::read(ped, pedread::State::falling) ? taskgate::kYes : taskgate::kNo;
        default:
            if (!haveGettingUp) return taskgate::kNo;
            return gta::invoke<BOOL>(0x0D0FF113D58B1E2Aull, ped) ? taskgate::kYes : taskgate::kNo;
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return taskgate::kUnreadable;
    }
}

follow::OrderBudget g_orderBudget;  // reset every frame before the copies are driven

// A copy that falls, alone or in a ragdoll, kept at its player's height (longfall.h).
void fallFollow(uint16_t id, Remote& rm, const Pose& p, const Vector3& cur, uint64_t now) {
    const float off[3] = {cur.x - p.pos[0], cur.y - p.pos[1], cur.z - p.pos[2]};
    float vel[3] = {};
    const bool was = rm.longFall.on;
    const longfall::Do d = rm.longFall.step(off, p.vel, now, vel);
    if (rm.longFall.on && !was) {
        static uint32_t said = 0;
        if (++said <= 8 || (said & (said - 1)) == 0)
            logf("fall: player %u (%s): its copy falls %.1f m %s its player, %.1f m beside: kept with them (%u so far)", id, rm.name.c_str(),
                 std::fabs(off[2]), off[2] < 0 ? "under" : "over", std::hypot(off[0], off[1]), said);
    }
    if (d == longfall::Do::LEAVE) return;
    if (d == longfall::Do::PLACE) {
        bb(id, "fall-place", p.pos);
        ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(p.pos[0], p.pos[1], p.pos[2]), FALSE, FALSE, FALSE, -1.0f);
        ENTITY::SET_ENTITY_HEADING(rm.ped, p.heading);
    }
    ENTITY::SET_ENTITY_VELOCITY(rm.ped, vec(vel[0], vel[1], vel[2]));
}

// A copy into the running motion at once, at its player's speed (gait::RunKick). FORCE_PED_MOTION_STATE takes MotionState_Run
// and _Sprint without a condition (game+0x3C93080), as it does the walk it gives before a jump; the order it has stays.
void startRunning(uint16_t id, Remote& rm, const Pose& p, float own, float behindM, bool placed, uint64_t now) {
    const float mps = std::hypot(p.vel[0], p.vel[1]);
    bb(id, "run-kick", p.pos, mps);
    vimp::gamehost::ped::set_running({rm.ped.a, rm.ped.b}, mps > gait::kSprintMps);
    ENTITY::SET_ENTITY_VELOCITY(rm.ped, vec(p.vel[0], p.vel[1], 0.0f));
    rm.runKick.given(now);
    static int lines = 0;
    if (lines < 40)
        logf("run start: player %u (%s) runs at %.1f m/s, its copy %.1f m behind at %.1f%s: set running%s", id, rm.name.c_str(), mps, behindM, own,
             placed ? rm.runKick.keptAt == now ? ", just put there with its run kept" : ", just put there" : "", ++lines == 40 ? " (last such line)" : "");
}

// How rested a copy is and the most it can be, and, asked to, all of it given back. False: the game did not take it.
bool guardedRest(Ped ped, bool give, float& had, float& most) {
    __try {
        had = vimp::gamehost::ped::stamina({ped.a, ped.b});
        most = vimp::gamehost::ped::most_stamina({ped.a, ped.b});
        if (give) vimp::gamehost::ped::rest({ped.a, ped.b});
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// A SHOOT event the timeline has reached: a bullet of 0 damage from the copy (csync::shotPlay).
void playShot(uint16_t id, Remote& rm, const Remote::Ev& ev, uint64_t now) {
    rm.lastShot = now;
    const bool traceShot = id != kMirrorId && rm.kind == ENTITY_PLAYER;
    const uint32_t traceShownBefore = rm.sync.shown;
    if (ev.data.size() >= 12) {
        float at[3];
        std::memcpy(at, ev.data.data(), 12);
        uint32_t prevT = rm.sync.shotT;
        rm.sync.shotT = ev.t;
        uint32_t shownBefore = rm.sync.shown;
        const vehgun::Shot gun = vehgun::take(ev.data);
        csync::shotPlay(id, rm, at, gun, now);
        // C3 (burst.h): the shots this SHOOT stands for besides its own, spread over the time its player took. Only
        // after a shot that was shown (not one skipped: its copy dead, or missing).
        int count = ev.data.size() >= 13 ? ev.data[12] : 1;
        if (count > 1 && rm.sync.shown != shownBefore) {
            uint32_t gap = prevT && tdiff(ev.t, prevT) > 0 ? static_cast<uint32_t>(tdiff(ev.t, prevT)) : 0;
            csync::burstStart(id, rm, count, gap, at, gun, now);
        }
    } else if (id != kMirrorId && rm.kind == ENTITY_PLAYER) {
        csync::shotSkipped(id, rm, SKIP_BAD);
    }
    if (traceShot) {
        // "submit" is the playback path's increment, not independent proof of animation, sound or particles.
        const char* stage = ev.data.size() < 12 ? "unsupported"
                            : rm.sync.shown != traceShownBefore ? "submit" : "skip";
        synctestAction(stage, id, ev.t);
    }
    if (id == kMirrorId || (g_cfg.observe && rm.kind == ENTITY_PLAYER)) ++g_mtotal.shotsIn;
    if (rm.shotsLogged++ < 20 && ev.data.size() >= 12) {
        float at[3];
        std::memcpy(at, ev.data.data(), 12);
        logf("player %u (%s) shoots at %.1f %.1f %.1f", id, rm.name.c_str(), at[0], at[1], at[2]);
    }
}

// A seated copy (seatPed) returns before drive() plays its events, so its player's shots from a car waited there
// and were dropped 2 s late once it got out (12-16 test on 0.3.3-beta.12: 22 of a passenger's shots "waiting", none
// seen or heard). Its shots are played here when the timeline reaches them, and whom it fights is kept; the rest (a jump,
// a blow) mean nothing to a seated copy and go, as drive() would drop them 2 s late.
void playSeatedEvents(uint16_t id, Remote& rm, uint64_t now) {
    uint32_t rt = renderTime(rm, now);
    while (!rm.events.empty() && tdiff(rt, rm.events.front().t) >= 0) {
        auto ev = rm.events.front();
        rm.events.pop_front();
        if (!anim::eventCounts(ev.kind, static_cast<uint32_t>(tdiff(rt, ev.t)))) {
            if (ev.kind == EVENT_SHOOT) {
                if (id != kMirrorId && rm.kind == ENTITY_PLAYER) synctestAction("expire", id, ev.t);
                csync::shotSkipped(id, rm, SKIP_LATE);
            }
            ++rm.net.eventsDropped;
            continue;
        }
        ++rm.eventsPlayed;
        if (ev.kind == anim::EVENT_MELEE) {  // whom it fights, or that it is over; its copy plays no blow from there
            rm.meleeTasked = 0;
            meleeEvent(id, rm, ev.data, now, anim::kEventLateMs);
        }
        if (ev.kind == EVENT_SHOOT) playShot(id, rm, ev, now);
        if (ev.kind == polishsync::EVENT_RELOAD)
            polishsync::playReload(id, rm, ev.data, tdiff(rt, ev.t));
        if (ev.kind == speech::EVENT_SPEECH) speechsync::play(id, rm, ev.data, static_cast<uint32_t>(tdiff(rt, ev.t)));
        if (ev.kind == EVENT_ENTER_VEHICLE || ev.kind == EVENT_LEAVE_VEHICLE)
            logf("player %u (%s) %s a vehicle", id, rm.name.c_str(), ev.kind == EVENT_ENTER_VEHICLE ? "gets into" : "gets out of");
    }
}

constexpr float kBirdFarM = 40.0f, kBirdLeadS = 1.0f;  // a bird's copy: placed when further off its way; how far ahead it is sent
constexpr uint64_t kBirdOrderMs = 400;

void drive(uint16_t id, Remote& rm, uint64_t now, const Vector3& observer) {
    if (rm.kind == ENTITY_VEHICLE) {
        carControlsRemote(id, rm, now);
        driveVehicle(id, rm, now, observer);
        return;
    }
    motionStep(rm, now);  // every frame, whatever returns early below
    if (!entity_view::exists(rm.ped)) {
        logf("player %u (%s): the game removed our ped; creating it again", id, rm.name.c_str());
        rm.phoneCopy = {};
        rm.spawned = false;
        rm.ped = Ped{};
        forgetBodyPlayback(rm);
        rm.nextSpawnTry = now + 1000;
        return;
    }
    if (csync::holdDead(id, rm)) {  // death_sync: a dead player's copy lies where it fell
        pedactivity::suspendPhone(id, rm, now);
        return;
    }
    if (rm.kind == ENTITY_PED && carry::held(rm.ped)) return;     // carried (carry.h): its carrier takes it along
    if (rm.kind == ENTITY_PED && npcsync::holdDead(rm)) return;  // a person that died in its owner's game
    // death_sync: a copy dead here while its player lives is made again soon (respawnMs); a dead ped is not moved by
    // placing it, and was "placed" every frame meanwhile (41 lines at 300 m off, 12-12 11:34).
    if (id != kMirrorId && rm.kind == ENTITY_PLAYER && ENTITY::IS_ENTITY_DEAD(rm.ped)) {
        pedactivity::suspendPhone(id, rm, now);
        return;
    }
    Pose p;
    if (!poseAt(rm, renderTime(rm, now), p)) return;
    // teleport_mark: its player was put somewhere else at a moment the timeline has now reached. Once a pose from
    // after it has come, the poses before go, and the copy is placed at the new one (no walk, no slide, no ease).
    if (!rm.teleports.empty() && rm.ped.valid() && !rm.samples.empty() && tdiff(renderTime(rm, now), rm.teleports.front()) >= 0 &&
        tdiff(rm.samples.back().first, rm.teleports.front()) >= 0) {
        uint32_t tp = rm.teleports.front();
        rm.teleports.pop_front();
        while (rm.samples.size() > 1 && tdiff(rm.samples.front().first, tp) < 0) rm.samples.pop_front();
        if (poseAt(rm, renderTime(rm, now), p) && !pedread::read(rm.ped, pedread::State::in_any_vehicle)) {
            Vector3 was = entity_view::coords(rm.ped, FALSE);
            bb(id, "teleport", p.pos);
            ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(p.pos[0], p.pos[1], p.pos[2]), FALSE, FALSE, FALSE, -1.0f);
            ENTITY::SET_ENTITY_HEADING(rm.ped, p.heading);
            rm.follow.lastIssued = 0;
            rm.follow.lastTask = 0;
            rm.follow.standing = false;
            rm.psAt = 0;
            logf("player %u (%s): teleported %.0f m (EVENT_TELEPORT): placed at %.1f %.1f %.1f", id, rm.name.c_str(),
                 std::sqrt((p.pos[0] - was.x) * (p.pos[0] - was.x) + (p.pos[1] - was.y) * (p.pos[1] - was.y)), p.pos[0], p.pos[1], p.pos[2]);
        }
        blend::reset(rm.blend);
    }
    // A late pose's step is eased out instead of followed at once (blend.h).
    if (g_cfg.errorBlendMs > 0 && id != kMirrorId) {
        float eased[3];
        blend::step(rm.blend, p.pos, p.vel, now, static_cast<uint32_t>(g_cfg.errorBlendMs), g_cfg.teleportM, eased);
        std::memcpy(p.pos, eased, sizeof eased);
    }
    if (!remoteOrdersOk(id, rm, now)) {
        // The ped guard: it would close the game with an order. Only put at its pose when far off (no part is read).
        Vector3 c = entity_view::coords(rm.ped, FALSE);
        if (std::hypot(p.pos[0] - c.x, p.pos[1] - c.y) > g_cfg.teleportM && !pedread::read(rm.ped, pedread::State::in_any_vehicle)) {
            bb(id, "guard-place", p.pos);
            ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(p.pos[0], p.pos[1], p.pos[2]), FALSE, FALSE, FALSE, -1.0f);
        }
        return;
    }
    pedactivity::phoneRemote(id, rm, now);
    applyWeapon(id, rm);
    if (rm.haveMotionShown) polishsync::injuredRemote(id, rm.ped, (rm.motionShown.bits & anim::MB_INJURED) != 0);
    // Attached by a script to someone or something: its copy too (heldby.h).
    if (rm.kind == ENTITY_PLAYER && heldbysync::follow(id, rm, now)) {
        playSeatedEvents(id, rm, now);
        return;
    }
    // On a car's roof or a pickup's bed: what it stands on takes it along (ride.h).
    if (rm.kind == ENTITY_PLAYER && ridesync::follow(id, rm.ped, rm.vehNet != 0, now)) {
        playSeatedEvents(id, rm, now);
        return;
    }
    if (rm.noCarPed.valid() && vehicleFor(rm.vehNet).valid()) showAgain(id, rm);  // its car is here: no longer held
    if (boardRemote(id, rm, now)) return;  // getting in or out with the animation: left alone
    if (seatPed(id, rm, now)) {  // in a vehicle: the vehicle carries it
        // For the log: in a seat it is where its car is. Its last gap on foot stayed in the log for the whole ride (3.5 m).
        const Vector3 at = entity_view::coords(rm.ped, FALSE);
        rm.lastErr = pedread::read(rm.ped, pedread::State::in_any_vehicle) ? 0.0f : std::hypot(p.pos[0] - at.x, p.pos[1] - at.y, p.pos[2] - at.z);
        playSeatedEvents(id, rm, now);
        return;
    }
    Vector3 cur = entity_view::coords(rm.ped, FALSE);
    if (now - rm.lastReport >= 5000) {
        rm.lastReport = now;
        Vector3 mine = entity_view::coords(pedread::local_ped(), FALSE);
        float mx = cur.x - mine.x, my = cur.y - mine.y, mz = cur.z - mine.z;
        BOOL vis = ENTITY::IS_ENTITY_VISIBLE(rm.ped);
        logf("player %u (%s): ped at %.1f %.1f %.1f, %.1f m from us (dz %.1f), pose %.1f %.1f %.1f, visible %d", id,
             rm.name.c_str(), cur.x, cur.y, cur.z, std::sqrt(mx * mx + my * my + mz * mz), mz, p.pos[0], p.pos[1],
             p.pos[2], (int)vis);
        if (!vis && !unseensync::hidden(id)) {
            ENTITY::SET_ENTITY_VISIBLE(rm.ped, TRUE);
            ENTITY::SET_ENTITY_ALPHA(rm.ped, 255, FALSE);
        }
    }
    float dx = p.pos[0] - cur.x, dy = p.pos[1] - cur.y, dz = p.pos[2] - cur.z;
    float err = std::sqrt(dx * dx + dy * dy + dz * dz);
    float speed = std::sqrt(p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1]);
    Vector3 target = vec(p.pos[0], p.pos[1], p.pos[2]);
    if (id == kMirrorId || (g_cfg.observe && rm.kind == ENTITY_PLAYER)) mirrorMeasure(rm, p, err, now);
    rm.lastErr = err;
    if (speed > 0.5f) {
        // For the log: the error along the motion (+ the ped is behind) and across it.
        ++rm.diagMove.n;
        rm.diagMove.behindSum += (dx * p.vel[0] + dy * p.vel[1]) / speed;
        rm.diagMove.besideSum += std::fabs(dx * p.vel[1] - dy * p.vel[0]) / speed;
    }
    const Pose drawn = p;  // where it is now, before the lead a walking copy is given
    if (speed > 1.0f) {
        // aheadMs: follow the pose this much later (the ped runs ~0.4 s behind what it is given); measured
        // above against the real one. For a player past its newest pose this is poseAt's extrapolation.
        Pose pf;
        uint32_t ahead = static_cast<uint32_t>(g_cfg.aheadMs);
        ahead = aheadRoom(rm, now, ahead);  // no further than the newest pose
        if (poseAt(rm, renderTime(rm, now) + ahead, pf) &&
            std::hypot(pf.pos[0] - p.pos[0], pf.pos[1] - p.pos[1]) < 8.0f) {
            p.pos[0] = pf.pos[0];
            p.pos[1] = pf.pos[1];
            p.vel[0] = pf.vel[0];
            p.vel[1] = pf.vel[1];
        }
    }

    // A bird in the air: it is told to fly where its way goes. Told to walk, its copy fell and was put back 8 m up some 60
    // times a minute (26-12, two players: 10 birds had nearly all the placings of 114 people). Placed each frame it goes
    // evenly but stands with its wings shut: a placing ends its flight, and so does a speed
    // given. It flies some metres off its way instead; only one left far behind is placed.
    if (id != kMirrorId && !rm.dead && !(p.flags & F_VEHICLE)) {
        if (!(rm.birdOf == rm.ped)) {
            rm.birdOf = rm.ped;
            rm.bird = ENTITY::_GET_IS_BIRD(rm.ped) != 0;
        }
        // By its height: IS_ENTITY_IN_AIR says no of a bird in the air. Off the ground by its way too, as it takes off.
        if (rm.bird && !ENTITY::IS_ENTITY_DEAD(rm.ped) &&
            (ENTITY::GET_ENTITY_HEIGHT_ABOVE_GROUND(rm.ped, FALSE) > 1.5f || drawn.pos[2] - cur.z > 0.7f)) {
            if (err > kBirdFarM) {
                ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(drawn.pos[0], drawn.pos[1], drawn.pos[2]), FALSE, FALSE, FALSE, -1.0f);
                ENTITY::SET_ENTITY_HEADING(rm.ped, drawn.heading);
                rm.flyAt = 0;
            }
            if ((!rm.flyAt || now - rm.flyAt >= kBirdOrderMs) && pedOrdersOk(rm.ped)) {
                rm.flyAt = now;
                const float s = kBirdLeadS;
                TASK::TASK_FLY_TO_COORD(rm.ped, 2.0f, vec(drawn.pos[0] + drawn.vel[0] * s, drawn.pos[1] + drawn.vel[1] * s, drawn.pos[2] + drawn.vel[2] * s), FALSE, FALSE);
            }
            rm.events.clear();
            rm.follow.orderLost();  // its orders are worked out again once it lands
            rm.psAt = 0;
            rm.psStopping = false;
            rm.standPending = false;
            if (!rm.flew) logf("player %u (%s): a bird in the air, told to fly", id, rm.name.c_str());
            rm.flew = true;
            return;
        }
        rm.flyAt = 0;
    }

    // A jump: on the flag's rising edge (the sender's IS_PED_JUMPING), once a second at most.
    // Did the last jump order make the ped jump? (IS_PED_JUMPING, or it rose 30 cm) Judged within 1 s.
    if (rm.jumpJudged) {
        if ((pedread::read(rm.ped, pedread::State::jumping) || pedread::read(rm.ped, pedread::State::climbing)) && !rm.jumpAnim) {
            rm.jumpAnim = true;
            rm.jumpAnimAt = now;
        }
        if (cur.z - rm.jumpZ > 0.3f) rm.jumpSeen = true;
        rm.jumpRise = std::max(rm.jumpRise, cur.z - rm.jumpZ);
        rm.jumpTravel = std::max(rm.jumpTravel, std::hypot(cur.x - rm.jumpX, cur.y - rm.jumpY));
        if (now - rm.lastJump > 1000) {
            ++g_jumps.tried;
            if (rm.jumpSeen) ++g_jumps.jumped;
            if (rm.jumpAnim) ++g_jumps.anim;
            logf("jump test: player %u (%s) %s at %.1f m/s: %s, rose %.2f m, moved %.2f m, retries %d, its copy at %.1f m/s, animation after %d ms | so far:%s", id,
                 rm.name.c_str(),
                 rm.jumpSpeed < 0.5f ? "standing" : (rm.jumpSpeed < 2.5f ? "walking" : "running"), rm.jumpSpeed,
                 rm.jumpAnim ? (rm.jumpSeen ? "JUMPED with the jump animation" : "jump animation, no height")
                             : (rm.jumpSeen ? "rose (no jump animation)" : "did not jump"),
                 rm.jumpRise, rm.jumpTravel, rm.jumpRetries, rm.jumpOwn, rm.jumpAnim ? static_cast<int>(rm.jumpAnimAt - rm.lastJump) : -1,
                 jumpSummary().c_str());
            logf("jump: player %u (%s) %s", id, rm.name.c_str(),
                 rm.jumpFollowing ? "followed the height (no jump animation in time)" : "played TASK_JUMP");
            rm.jumpJudged = false;
        }
    }
    // task_gate (taskgate.h): no new task for a copy that is dead, ragdolling, falling or getting up; its orders are
    // worked out again once it can take them. A fall is let through while a jump plays (the jump code owns it). Far off
    // its pose it is still put there.
    if (id != kMirrorId) {
        const char* why = taskgate::block([&](taskgate::Cond c) { return taskGateAsk(rm.ped, c); }, now - rm.lastJump < 1500);
        // A copy knocked down by its player's ragdoll is down because of an order of ours (stanceRemote), which only another
        // order ends: held back with the rest, it lay there until the game let go of it, seconds after its player got up.
        if (why && (rm.stance == 1 || rm.upAt) && !ENTITY::IS_ENTITY_DEAD(rm.ped) && stanceRemote(id, rm, p, now)) return;
        if (why && taskGateAsk(rm.ped, taskgate::GETTING_UP) == taskgate::kYes && taskGateAsk(rm.ped, taskgate::RAGDOLL) == taskgate::kNo &&
            taskGateAsk(rm.ped, taskgate::DEAD) == taskgate::kNo) {
            const bool upright = rm.stance == 0 && !rm.upAt && rm.motionShown.motion != anim::M_RAGDOLL && rm.motionShown.motion != anim::M_FALL;
            const bool blowDue = rm.meleeOn && !rm.events.empty() && rm.events.front().kind == anim::EVENT_MELEE && !rm.events.front().data.empty() &&
                                 rm.events.front().data[0] == 1 && tdiff(renderTime(rm, now), rm.events.front().t) >= 0;
            if (rm.upCut.due(upright, std::hypot(p.vel[0], p.vel[1]), blowDue, now,
                             rm.meleeOn ? 0.0f : std::hypot(p.pos[0] - cur.x, p.pos[1] - cur.y)) && pedOrdersOk(rm.ped)) {
                logf("task gate: player %u (%s) was getting up for %llu ms with its player on its feet (%s): stood up at once", id, rm.name.c_str(),
                     static_cast<unsigned long long>(now - rm.upCut.since), blowDue ? "a blow is due" : std::hypot(p.vel[0], p.vel[1]) >= taskgate::UpCut::kGoesMps ? "they go" : "they are elsewhere");
                bb(id, "up-cut", p.pos);
                TASK::CLEAR_PED_TASKS_IMMEDIATELY(rm.ped, FALSE, FALSE);
                rm.handOver.begin(now);  // slid on until it walks
            }
        }
        if (why) {
            static uint32_t gated = 0;
            if (++gated <= 8 || (gated & (gated - 1)) == 0)
                logf("task gate: player %u (%s) is %s: no order for it (%u so far)", id, rm.name.c_str(), why, gated);
            rm.follow.orderLost();  // its orders are worked out again when it can take them
            rm.psAt = 0;
            rm.psStopping = false;
            rm.standPending = false;
            if (pedread::read(rm.ped, pedread::State::in_any_vehicle)) return;
            if (taskGateAsk(rm.ped, taskgate::DEAD) == taskgate::kNo && taskGateAsk(rm.ped, taskgate::FALLING) == taskgate::kYes) {
                fallFollow(id, rm, p, cur, now);
                return;
            }
            if (putBackUp(id, rm, p, now)) return;
            // Up and down too: one that lay 100 m under its player was never put back.
            if (std::hypot(p.pos[0] - cur.x, p.pos[1] - cur.y, p.pos[2] - cur.z) > g_cfg.teleportM) {
                bb(id, "gate-place", p.pos);
                ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(p.pos[0], p.pos[1], p.pos[2]), FALSE, FALSE, FALSE, -1.0f);
            }
            return;
        }
    }
    rm.longFall.over();
    // Events, when the timeline reaches the moment they happened (one too late by 2 s is dropped).
    uint32_t rt = renderTime(rm, now);
    bool jumpNow = false;
    while (!rm.events.empty() && tdiff(rt, rm.events.front().t) >= 0) {
        auto ev = rm.events.front();
        rm.events.pop_front();
        const uint32_t late = static_cast<uint32_t>(tdiff(rt, ev.t));
        if (!anim::eventCounts(ev.kind, late)) {
            if (ev.kind == EVENT_SHOOT) {
                if (id != kMirrorId && rm.kind == ENTITY_PLAYER) synctestAction("expire", id, ev.t);
                csync::shotSkipped(id, rm, SKIP_LATE);
            }
            ++rm.net.eventsDropped;
            continue;
        }
        ++rm.eventsPlayed;
        if (ev.kind == EVENT_JUMP) jumpNow = true;
        if (ev.kind == anim::EVENT_MELEE) meleeEvent(id, rm, ev.data, now, late);
        if (ev.kind == EVENT_SHOOT) playShot(id, rm, ev, now);
        if (ev.kind == polishsync::EVENT_RELOAD && polishsync::playReload(id, rm, ev.data, tdiff(rt, ev.t))) {
            rm.reloadPed = rm.ped;
            rm.reloadAt = now;
            rm.reloadTook = -1;
        }
        if (ev.kind == speech::EVENT_SPEECH) speechsync::play(id, rm, ev.data, late);
        if (ev.kind == EVENT_ENTER_VEHICLE || ev.kind == EVENT_LEAVE_VEHICLE)
            logf("player %u (%s) %s a vehicle", id, rm.name.c_str(), ev.kind == EVENT_ENTER_VEHICLE ? "gets into" : "gets out of");
    }
    // A moving copy waits for its player to leave the ground (gait::runJumpDue), running on meanwhile.
    if ((p.flags & F_VEHICLE) || (rm.runJumpAt && gait::runJumpStale(now - rm.runJumpAt))) rm.runJumpAt = 0;
    const float newestZ = rm.samples.empty() ? p.pos[2] : rm.samples.back().second.pos[2];
    if (jumpNow && !rm.runJumpAt && speed >= 0.5f && now - rm.lastJump > 500) {
        rm.runJumpAt = now;
        rm.runJumpLow = newestZ;
    }
    if (rm.runJumpAt) {
        rm.runJumpLow = std::fmin(rm.runJumpLow, newestZ);
        jumpNow = gait::runJumpDue(newestZ - rm.runJumpLow, now - rm.runJumpAt);
        if (jumpNow) rm.runJumpAt = 0;
    }
    if (jumpNow && now - rm.lastJump > 500 && !(p.flags & F_VEHICLE)) {
        bb(id, "jump", p.pos);
        if (speed < 0.5f) {
            // A standing copy is put where its player took off, facing their way (sixm, takeoff.rs), only when it is off by
            // more than 10 cm, and at its own height (its player's pose is ~0.2 m lower than the copy's coordinates: a
            // height snap at every take-off, jumptest 16-12).
            if (std::hypot(p.pos[0] - cur.x, p.pos[1] - cur.y) > 0.1f)
                ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(p.pos[0], p.pos[1], cur.z), FALSE, FALSE, FALSE, -1.0f);
            ENTITY::SET_ENTITY_HEADING(rm.ped, p.heading);
            rm.follow.lastIssued = 0;
            // TASK_JUMP on a standing ped starts only its outer task (GET_IS_TASK_ACTIVE 439) and never the jump (437), on
            // a copy or on our own ped; with the ped put in the walk motion state a frame before, the jump plays from where
            // it stands (jt_probe 16-12: 0.36 m, jump animation from the first frame). Placed in the frame of the order, it
            // would not start: it waits a little for its player's own rise (gait.h), which covers the placing too.
            rm.jumpForceAt = now + gait::kStandingJumpDelayMs;
        } else {
            rm.jumpForceAt = rm.delayedJumpAt = 0;
            jumpMoving(id, rm);
        }
        rm.jumpJudged = true;
        rm.jumpZ = cur.z;
        rm.jumpX = cur.x;
        rm.jumpY = cur.y;
        rm.jumpToX = p.pos[0];
        rm.jumpToY = p.pos[1];
        rm.jumpToH = p.heading;
        rm.jumpTravel = 0;
        rm.jumpRise = 0;
        rm.jumpSenderZ = p.pos[2];
        rm.jumpAnimAt = 0;
        rm.jumpFollowing = false;
        rm.jumpLanded = false;
        rm.jumpRetries = 0;
        rm.jumpSpeed = speed;
        {
            Vector3 own{};
            rm.jumpOwn = guardedPedVelocity(rm.ped, own) ? std::hypot(own.x, own.y) : -1.0f;
        }
        rm.jumpSeen = false;
        rm.jumpAnim = false;
        rm.lastJump = now;
        rm.follow.lastTask = now;
        rm.follow.standing = false;
    }
    // A copy some 9 m or more away gets its AI and animation worked out only every few frames: the walk motion state and
    // the order a frame later were one and the same to it, and the jump never played (25 of 27, 26-12). Every frame for it
    // while it takes off and jumps.
    // (A moving one: until its jump starts.)
    if (rm.jumpJudged && (rm.jumpSpeed < 0.5f || !rm.jumpAnim) && !rm.jumpLanded && !rm.jumpFollowing && pedOrdersOk(rm.ped)) forcePedUpdate(rm.ped);
    if (rm.jumpForceAt && now >= rm.jumpForceAt) {
        rm.jumpForceAt = 0;
        gta::invoke<BOOL>(0xB0A8F2350D769A2Full, rm.ped, 0xD827C3DBu, FALSE, 0, FALSE);  // FORCE_PED_MOTION_STATE walk
        rm.delayedJumpAt = now + 1;
    } else if (rm.delayedJumpAt && now >= rm.delayedJumpAt) {
        rm.delayedJumpAt = 0;
        bb(id, "jump-order", p.pos);
        if (rm.jumpSpeed >= 0.5f) {
            // A moving one told again, unless the order before was only late, or it could take none for a while.
            if (!rm.jumpAnim && !rm.jumpFollowing && now - rm.lastJump < kJumpHoldMs) jumpMoving(id, rm);
        } else if (pedOrdersOk(rm.ped)) {
            // Standing: the jump aimed at its player's take-off spot. TASK_JUMP builds the jump-or-climb task (439)
            // with no target, and that task then aims the jump at a point ahead of the ped, as far as its motion carries
            // it (game+0x40E3740: position + forward x game+0x40DE9F0): in the walk motion state this needs, 1.6-3.0 m
            // ahead (jump test, 0.3.5-beta.2, 17-12). _TASK_JUMP_TO_COORD (rage.tools; _TASK_JUMP_2 here) builds the same
            // task with a target (+0x10C set, the point at +0x110), and the task aims at it when it is within 12 m
            // (game+0x140754C -> game+0x40E38A0). A point 5 cm ahead, not on the spot: the aim is taken from the way to it.
            float h = rm.jumpToH * 0.017453292f;
            Vector3 to = vec(rm.jumpToX - std::sin(h) * 0.05f, rm.jumpToY + std::cos(h) * 0.05f, rm.jumpZ);
            PED::SET_PED_MOVE_RATE_OVERRIDE(rm.ped, 1.0f);
            TASK::_TASK_JUMP_2(rm.ped, to, Entity{});
        } else {
            logf("jump: player %u (%s) cannot take orders now: no jump", id, rm.name.c_str());
        }
    }
    // Standing, landed: the ~0.3 m the jump carried it forward is taken back, sliding up to 0.9 m/s over 300 ms,
    // before it is left to stand (else the next jump's take-off placing snaps it back: jumptest 16-12, 38 m/s2).
    float back23 = std::hypot(p.pos[0] - cur.x, p.pos[1] - cur.y);
    if (rm.jumpLanded && rm.jumpSpeed < 0.5f && speed < 0.5f && back23 > 0.03f && now - rm.lastJump < 2300) {
        float ramp = std::min(1.0f, static_cast<float>(now - rm.jumpLandedAt) / 300.0f);
        float k = std::min(1.0f, 0.015f * ramp / back23);
        ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(cur.x + (p.pos[0] - cur.x) * k, cur.y + (p.pos[1] - cur.y) * k, cur.z),
                                            FALSE, FALSE, FALSE, -1.0f);
        return;
    }
    // A moving copy's jump landed (it played the animation and is no longer jumping): the hold ends there and a new
    // walk order goes at once. Held the whole kJumpHoldMs it stood after landing and ended a run up to 1.8 m short
    // (jumptest runjump 16-12).
    if (rm.jumpSpeed >= 0.5f && rm.jumpAnim && !rm.jumpLanded &&
        now - rm.lastJump < kJumpHoldMs && !pedread::read(rm.ped, pedread::State::jumping) &&
        !pedread::read(rm.ped, pedread::State::climbing)) {
        rm.jumpLanded = true;
        rm.jumpLandedAt = now;
        rm.psAt = 0;
        rm.follow.lastIssued = 0;
    }
    bool movingLanded = rm.jumpLanded && rm.jumpSpeed >= 0.5f;
    const bool airHeld = rm.jumpSpeed < 0.5f && !rm.jumpFollowing &&
                         gait::standingJumpHeld(rm.jumpAnim, rm.jumpLanded, speed, now - rm.lastJump);
    const bool lateHeld = rm.jumpSpeed >= 0.5f && !rm.jumpFollowing &&
                          gait::runJumpHeld(rm.jumpRetries, rm.jumpAnim, rm.jumpLanded, now - rm.lastJump, kJumpHoldMs);
    if (airHeld || lateHeld || (!movingLanded && now - rm.lastJump < kJumpHoldMs)) {  // let the jump play
        // With no jump animation 400 ms on, it is put on its player's arc.
        bool followsArc = !rm.jumpAnim && now - rm.lastJump >= 400u &&
                        !pedread::read(rm.ped, pedread::State::jumping) && !pedread::read(rm.ped, pedread::State::climbing);
        if (followsArc && !rm.jumpFollowing) {
            rm.jumpFollowing = true;
            bb(id, "jump-follow", p.pos);
        }
        // Standing: the jump forced from the walk motion state carries the copy ~3.5 m forward (jumptest 16-12):
        // it is held on its player's arc, where it jumped, while the jump plays.
        // Placing it ends the jump (no animation, jumptest 16-12): its sideways speed is taken away instead, every frame.
        // Standing, no jump yet 120 ms after the order (after walks it took 3-5 of 10, jumptest 16-12): the walk motion
        // state and TASK_JUMP again, twice at most, 120 ms apart, before it follows the height at 400 ms.
        if (rm.jumpSpeed < 0.5f && !rm.jumpAnim && !rm.jumpFollowing && rm.jumpRetries < 2 &&
            !rm.jumpForceAt && !rm.delayedJumpAt &&
            now - rm.lastJump >= 120u * (rm.jumpRetries + 1u) + gait::kStandingJumpDelayMs) {
            ++rm.jumpRetries;
            ++g_jumpRetries;
            TASK::CLEAR_PED_TASKS(rm.ped, FALSE, FALSE);
            gta::invoke<BOOL>(0xB0A8F2350D769A2Full, rm.ped, 0xD827C3DBu, FALSE, 0, FALSE);  // FORCE_PED_MOTION_STATE walk
            rm.delayedJumpAt = now + 1;
        }
        // Moving, no jump yet: the motion state of its player's pace and the jump again a frame later, its task left alone so
        // that it keeps its run. Not for a climb: that one is not a jump, and its height is followed.
        if (rm.jumpSpeed >= 0.5f && !rm.jumpAnim && !rm.jumpFollowing && !rm.delayedJumpAt && !(p.flags & F_CLIMB) &&
            gait::runJumpAgain(rm.jumpRetries, now - rm.lastJump) && pedOrdersOk(rm.ped)) {
            ++rm.jumpRetries;
            ++g_jumpRetries;
            bb(id, "jump-again", p.pos);
            if (rm.jumpSpeed > gait::kRunMps) vimp::gamehost::ped::set_running({rm.ped.a, rm.ped.b}, rm.jumpSpeed > gait::kSprintMps);
            else vimp::gamehost::ped::set_walking({rm.ped.a, rm.ped.b});
            rm.delayedJumpAt = now + 1;
        }
        if (rm.jumpSpeed < 0.5f && !rm.jumpFollowing && rm.jumpAnim) {
            // Landed, it would walk on in the walk motion state: stopped where it is, back to standing still.
            if (rm.jumpAnim && !rm.jumpLanded && !pedread::read(rm.ped, pedread::State::jumping)) {
                rm.jumpLanded = true;
                rm.jumpLandedAt = now;
                TASK::CLEAR_PED_TASKS(rm.ped, FALSE, FALSE);
                gta::invoke<BOOL>(0xB0A8F2350D769A2Full, rm.ped, 0x9072A713u, FALSE, 0, FALSE);  // FORCE_PED_MOTION_STATE idle
                // Left with no task: TASK_STAND_STILL would block the next TASK_JUMP.
                // It stands now: no second stand order (CLEAR_PED_TASKS + TASK_STAND_STILL) once the hold ends. Given
                // under 0.7 s before the next jump, that jump played no animation (jumptest 16-12, 3 of 5 after walks).
                rm.follow.standing = true;
            }
            // The animation winds up later than the network jump. Matching only the lower
            // vertical speed cut the push short as soon as the sender reached the apex.
            // Keep the task alive and track relative height, not absolute ground coordinates.
            // The way forward is held from its first frame (the walk motion state carried it 0.3 m in those 80 ms), with
            // the rise the take-off gives it left alone until the height is matched.
            const bool lifts = gait::standingJumpLifts(now - rm.jumpAnimAt);
            Vector3 own{};
            if (!rm.jumpLanded && (lifts || guardedPedVelocity(rm.ped, own))) {
                float gap = (p.pos[2] - rm.jumpSenderZ) - (cur.z - rm.jumpZ);
                float vz = lifts ? gait::standingJumpVz(gap, p.vel[2]) : own.z;
                // A jump started from walk still carries the ped forward. Ease it back
                // towards takeoff in the air instead of snapping it back on landing.
                float dx = rm.jumpToX - cur.x, dy = rm.jumpToY - cur.y;
                float gain = gait::standingJumpGain(std::hypot(dx, dy));
                gta::invoke<void>(0x91692E90E3664484ull, rm.ped, vec(dx * gain, dy * gain, vz));  // SET_ENTITY_VELOCITY
            }
        }
        // Moving: the game's running jump rises 0.11 or 0.18 m, by the foot it leaves from, whatever its player's did.
        // The copy takes its player's height over its own take-off, as the standing one; the way forward stays the game's.
        if (rm.jumpSpeed >= 0.5f && rm.jumpAnim && !rm.jumpLanded && !rm.jumpFollowing &&
            !pedread::read(rm.ped, pedread::State::climbing)) {
            Vector3 own{};
            const float gap = (p.pos[2] - rm.runJumpLow) - (cur.z - rm.jumpZ);
            if (guardedPedVelocity(rm.ped, own))
                gta::invoke<void>(0x91692E90E3664484ull, rm.ped, vec(own.x, own.y, gait::standingJumpVz(gap, p.vel[2])));  // SET_ENTITY_VELOCITY
        }
        if (followsArc) {
            ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, target, FALSE, FALSE, FALSE, -1.0f);  // no ~1 m lift over the arc
            ENTITY::SET_ENTITY_HEADING(rm.ped, p.heading);
        }
        return;
    }

    // Stances (down, ducking, climbing) and punches: while one plays, no walk order and no placing.
    const bool stanced = stanceRemote(id, rm, p, now);
    emotesync::upper(id, rm, !stanced && !rm.dead && pedOrdersOk(rm.ped), now);
    if (stanced) return;
    if (meleeRemote(id, rm, p, now)) return;

    // Its player stands on a parked car, and it on the ground under them (gait.h, Storey).
    if (rm.kind == ENTITY_PLAYER && !rm.meleeOn && !(p.flags & (F_SWIM | F_CLIMB | F_FALL | F_JUMP | F_VEHICLE)) && now - rm.lastJump > 1500) {
        const float off[3] = {p.pos[0] - cur.x, p.pos[1] - cur.y, p.pos[2] - cur.z};
        if (pedOrdersOk(rm.ped) && rm.storey.step(p.pos, off, p.vel[2], now)) {
            bb(id, "storey", p.pos);
            ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(p.pos[0], p.pos[1], p.pos[2]), FALSE, FALSE, FALSE, -1.0f);
            ENTITY::SET_ENTITY_VELOCITY(rm.ped, vec(0.0f, 0.0f, 0.0f));
            forcePedUpdate(rm.ped);
            rm.psAt = 0;
            rm.prevZT = 0;
            static int lines = 0;
            if (lines < 60)
                logf("height: player %u (%s) stands %.1f m %s its copy: put there (try %d)%s", id, rm.name.c_str(), std::fabs(off[2]),
                     off[2] > 0 ? "over" : "under", rm.storey.tries, ++lines == 60 ? " (last such line)" : "");
            return;
        }
    } else {
        rm.storey.since = 0;
    }

    // Where it is and how fast it falls (for blend: the vertical speed stays the game's).
    float zVel = 0;
    if (rm.prevZT && now > rm.prevZT) zVel = (cur.z - rm.prevZ) / (static_cast<float>(now - rm.prevZT) / 1000.0f);
    rm.prevZ = cur.z;
    rm.prevZT = now;
    follow::Params fk;
    fk.teleportM = g_cfg.teleportM;
    fk.maxRate = g_cfg.maxRate;
    fk.minRate = g_cfg.minRate;
    // The go-straight order holds orders back itself (keepStraight, which also sees an order that died): follow.h's hold
    // would keep a stopped or placed copy standing up to retask_max (1.2 s).
    fk.retaskTurnDeg = 0.0f;
    fk.snap = true;  // never slid: placed only when a gap lasts (rp-sync-v2; the slides were seen gliding without legs)
    fk.rateCap = g_cfg.rateCap;
    fk.leadGoalMinM = g_cfg.leadGoalMinM;
    fk.blendGain = g_cfg.blendGain;
    follow::Target tg{};
    for (int i = 0; i < 3; ++i) {
        tg.pos[i] = p.pos[i];
        tg.vel[i] = p.vel[i];
    }
    tg.heading = p.heading;
    tg.gait = p.flags & GAIT_MASK;
    {
        Pose pa;  // the path 0.7 s later, from the timeline (the mirror has 1.5 s of it; a player 0.12 s, then a guess)
        if (poseAt(rm, renderTime(rm, now) + aheadRoom(rm, now, static_cast<uint32_t>(g_cfg.leadMs)), pa) &&
            std::isfinite(pa.pos[0]) && std::isfinite(pa.pos[1]) && std::hypot(pa.pos[0] - p.pos[0], pa.pos[1] - p.pos[1]) < 15.0f) {
            tg.haveAhead = true;
            for (int i = 0; i < 3; ++i) tg.ahead[i] = pa.pos[i];
        }
    }
    float curA[3] = {cur.x, cur.y, cur.z}, curV[3] = {0.0f, 0.0f, zVel};
    const bool onFoot = rm.kind == ENTITY_PLAYER && !rm.aiming &&
                        !(p.flags & (F_DUCK | F_SWIM | F_CLIMB | F_FALL | F_JUMP | F_VEHICLE));
    if (onFoot && rm.psAt && !rm.samples.empty() && turns::leavesOrder(rm.psDir, rm.samples.back().second.vel, now - rm.psAt))
        rm.follow.lastTask = 0;  // its player turned: its order is weighed now
    const follow::State followBefore = rm.follow;
    follow::Step o = follow::step(follow::LEAD, fk, rm.follow, tg, curA, curV, now);
    // Over the frame's budget (it counts walk and stand orders of all copies), this one waits for the next
    // frame: the follow state is as it was and the order is worked out again then. Not when it comes with a placing.
    if ((o.task || o.stand) && !o.place && !g_orderBudget.take()) {
        rm.follow = followBefore;
        o.task = false;
        o.stand = false;
        static uint32_t logged = 0;
        if (++logged <= 4 || (logged & (logged - 1)) == 0)
            logf("order budget: %d orders a frame used up: player %u (%s) waits for the next frame (%u deferred so far)", g_cfg.orderBudget, id,
                 rm.name.c_str(), g_orderBudget.deferred);
    }
    {
        Remote::MoveStats& ms = rm.diagMove;
        if (ms.heldBase < 0) ms.heldBase = rm.follow.skipped, ms.slowBase = rm.follow.slowRetasks;
        ms.held = rm.follow.skipped - ms.heldBase;
        ms.slowOrders = rm.follow.slowRetasks - ms.slowBase;
        if (o.task) ++ms.orders;
    }
    const bool runner = onFoot && tg.gait >= gait::RUN;
    if (runner && o.place && !o.caught && !rm.samples.empty()) {  // gait.h, placesAtNewest
        const Pose& last = rm.samples.back().second;
        const float apart = std::hypot(last.pos[0] - p.pos[0], last.pos[1] - p.pos[1]);
        if (!(last.flags & (F_DUCK | F_SWIM | F_CLIMB | F_FALL | F_JUMP | F_VEHICLE)) &&
            gait::placesAtNewest(std::hypot(p.vel[0], p.vel[1]), std::hypot(last.vel[0], last.vel[1]), apart))
            for (int i = 0; i < 3; ++i) o.placePos[i] = last.pos[i];
    }
    if (!onFoot || o.place) rm.runningAt = 0;
    else if (runner) rm.runningAt = now;
    // A running copy is not moved along its way: its pace closes the gap (straightMbr). Each move cost the frame after
    // it, and one frame in three stood still.
    // It brakes when its player lets go of the stick: one order to where its player will stand, which the game stops at. Before, it waited until
    // its player stood and was then held at the spot a few cm each frame: a ped moved each frame does not get on with its
    // stop, so it ran on in place at 3-4 m/s for 1.4 s, went 1.9 m past (2.7 at most) and walked back.
    bool mayStop = false;  // it slows down, not yet known to be a stop (gait.h, easedPace)
    if (onFoot && !rm.samples.empty()) {
        const Pose& last = rm.samples.back().second;
        const float lastSp = std::hypot(last.vel[0], last.vel[1]), own = entity_view::speed(rm.ped);
        gait::Peaks peaks;
        for (size_t i = rm.samples.size(); i-- > 0;) {
            const int32_t back = tdiff(rm.samples.back().first, rm.samples[i].first);
            if (back > gait::kBeforeMs) break;
            peaks.add(back, std::hypot(rm.samples[i].second.vel[0], rm.samples[i].second.vel[1]));
        }
        float slows = 0.0f;  // m/s2, over the last 0.1 s of its poses
        for (size_t i = rm.samples.size(); i-- > 0;) {
            const int32_t back = tdiff(rm.samples.back().first, rm.samples[i].first);
            if (back < 100) continue;
            if (back < 400) slows = (std::hypot(rm.samples[i].second.vel[0], rm.samples[i].second.vel[1]) - lastSp) * 1000.0f / static_cast<float>(back);
            break;
        }
        const bool letsGo = gait::lettingGo(last.flags & GAIT_MASK, lastSp, slows, gait::slowsDown(peaks, lastSp));
        const float hx = last.pos[0] - curA[0], hy = last.pos[1] - curA[1];
        const float left = lastSp > 0.3f ? (hx * last.vel[0] + hy * last.vel[1]) / lastSp : std::hypot(hx, hy);
        const float way = left + gait::brakePath(lastSp);
        mayStop = !rm.brakeAt && rm.psAt && !letsGo && slows > 3.0f && gait::brakeNow(own, way, false);
        if (!rm.brakeAt && rm.psAt && letsGo && gait::brakeNow(own, way, (last.flags & GAIT_MASK) == gait::STILL)) {
            rm.brakeAt = now;
            rm.brakeLow = lastSp;
            rm.psStopping = false;
            const float on = lastSp > 0.3f ? gait::brakePath(lastSp) / lastSp : 0.0f;
            const float to[3] = {last.pos[0] + last.vel[0] * on, last.pos[1] + last.vel[1] * on, last.pos[2]};
            bb(id, "brake", to, own);
            goStraightCells(rm.ped, to[0], to[1], to[2], gait::blendFor(own), -1, 0.0f, 40000.0f);
            rm.brakeTo[0] = to[0], rm.brakeTo[1] = to[1];
            rm.brakeStood = false;
        } else if (rm.brakeAt && (gait::goesOn(lastSp, rm.brakeLow, last.flags & GAIT_MASK, slows) || (own < 0.3f && lastSp < 0.3f) || now - rm.brakeAt > 2500)) {
            rm.psAt = rm.brakeAt = 0;
        }
        if (rm.brakeAt) rm.brakeLow = std::min(rm.brakeLow, lastSp);
        // In a fight, where a copy is kept right by its player and has no way left to stop in: once per brake.
        if (rm.brakeAt && rm.meleeOn && !rm.brakeStood &&
            gait::brakeTooLate(own, (rm.brakeTo[0] - curA[0]) * rm.psDir[0] + (rm.brakeTo[1] - curA[1]) * rm.psDir[1])) {
            rm.brakeStood = true;
            bb(id, "brake-stand", rm.brakeTo, own);
            TASK::TASK_STAND_STILL(rm.ped, 600);
        }
    } else {
        rm.brakeAt = 0;
    }
    const bool brakes = rm.brakeAt != 0;
    if (o.place && o.caught) {  // catch-up: a few cm, no black-box line (every frame while it lasts)
        ++rm.diagMove.caught;
        ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(o.placePos[0], o.placePos[1], o.placePos[2]), FALSE, FALSE, FALSE, -1.0f);
    } else if (o.place) {
        ++rm.diagMove.places;
        bool fromFar = o.err > fk.teleportM;
        const BOOL keeps = rm.runKick.keeps(runner && !rm.meleeOn, now) ? TRUE : FALSE;  // a running copy keeps its run (gait.h)
        bb(id, fromFar ? "place-far" : "place", o.placePos, o.err);
        // SET_ENTITY_COORDS_NO_OFFSET, at the pose's height. SET_ENTITY_COORDS lifts a ped by the game's placing
        // offset (~0.9 m: a friend running 3 m behind was placed half way three times in a second and stood
        // 1.75-1.89 m above the ground against 0.94, 21:22:33): it flew, then fell.
        ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(o.placePos[0], o.placePos[1], o.placePos[2]), keeps, keeps, FALSE, -1.0f);
        if (o.err > fk.teleportM) {
            // Placed from far: no speed kept from before (13-12: a copy placed by its player's car, which was still
            // going 13 m/s, flew 10 m off again each frame).
            const float newest = rm.samples.empty() ? 0.0f : std::hypot(rm.samples.back().second.vel[0], rm.samples.back().second.vel[1]);
            if (runner && !rm.meleeOn && gait::RunKick::runs(std::hypot(p.vel[0], p.vel[1]), newest))
                startRunning(id, rm, p, entity_view::speed(rm.ped), o.err, true, now);  // it runs on from there
            else
                ENTITY::SET_ENTITY_VELOCITY(rm.ped, vec(0.0f, 0.0f, 0.0f));
            if (id == kMirrorId || g_cfg.observe) { ++g_mstats.placed; ++g_mtotal.placed; }
            // One line per run of placings (349 lines in 20 s on 13-12): the first, then how many every 2 s.
            ++rm.farPlaced;
            if (!rm.farLogAt || now - rm.farLogAt >= 2000) {
                if (rm.farPlaced > 1)
                    logf("player %u (%s): %.1f m off, placed (%d times since the last line)", id, rm.name.c_str(), o.err, rm.farPlaced);
                else
                    logf("player %u (%s): %.1f m off, placed", id, rm.name.c_str(), o.err);
                rm.farLogAt = now;
                rm.farPlaced = 0;
            }
        } else if (runner && !rm.meleeOn && pedOrdersOk(rm.ped) &&
                   gait::RunKick::runs(std::hypot(p.vel[0], p.vel[1]), rm.samples.empty() ? 0.0f : std::hypot(rm.samples.back().second.vel[0], rm.samples.back().second.vel[1]))) {
            startRunning(id, rm, p, entity_view::speed(rm.ped), o.err, true, now);  // a short one: it runs on from there too
        }
    }
    if (o.heading && !o.stand) ENTITY::SET_ENTITY_HEADING(rm.ped, p.heading);  // a stand's heading: with the stand, below
    // A copy put somewhere at once (a gap that lasted, or from far: not a catch-up's few cm) has its AI and
    // animation brought up to date in this frame (forcePedUpdate, animsync.h), so it is not drawn a frame at the new spot
    // in the pose and stride it had where it was.
    // Not one that runs: the update ended its run, and it set off again from 0 m/s, 2 to 3 m behind (25-12).
    if (o.place && !o.caught && !runner) forcePedUpdate(rm.ped);
    // A standing copy is not turned while its jump begins.
    const bool jumpTurnPause = rm.lastJump && now - rm.lastJump < static_cast<uint64_t>(g_cfg.jumpTurnPauseMs);
    {
        // Same target as aim_sync (wants + aimExtrapMs): body faces it while standing; the weapon task aims too.
        aim::Input ain;
        aim::inputFrom(arm::normalize(rm.weapon) != 0, rm.aiming, rm.aimAt, rm.aimAtWhen, rm.shotAt, rm.shotAtWhen, ain);
        float faceAt[3];
        if (aim::resolvedAt(ain, rm.aimPrev, rm.aimPrevWhen, now, g_cfg.aimExtrapMs, g_rates.everyMs(syncrates::kAim), p.pos, faceAt)) {
            Vector3 c = entity_view::coords(rm.ped, FALSE);
            float want = std::atan2(-(faceAt[0] - c.x), faceAt[1] - c.y);
            float speedNow = std::sqrt(p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1]);
            if (speedNow < 0.5f && !jumpTurnPause && !rm.settle.on &&
                follow::headingGate(want - entity_view::heading(rm.ped), g_cfg.standHeadingDeg, rm.faceTurning))
                ENTITY::SET_ENTITY_HEADING(rm.ped, want < 0 ? want + 6.2831853f : want);
            if (id == kMirrorId || (g_cfg.observe && rm.kind == ENTITY_PLAYER)) {
                float d = std::fmod(std::fabs(entity_view::heading(rm.ped) - want) * 57.29578f + 720.0f, 360.0f);
                if (d > 180.0f) d = 360.0f - d;
                for (MirrorStats* m : {&g_mstats, &g_mtotal}) {
                    ++m->aimN;
                    m->aimErrSum += d;
                }
            }
        }
    }
    // The blend ratio for the speed the copy must make, a little more while behind (v + 0.6 x the
    // gap along the way, at most 1.4 v + 1), worked out every frame: given with each order and held between them.
    float spNow = std::sqrt(p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1]);
    float catchCap = 1.4f * spNow + 1.0f;
    if (spNow < 2.4f) catchCap = std::fmin(catchCap, gait::walkCap(spNow, o.behind, g_cfg.walkCatchup));  // a walk stays a walk
    // ...and less while it is ahead (down to 0.6 v): a copy past its pose kept its player's pace, and a runner that had
    // caught up ran on 2-4 m ahead at 5.5-6 m/s against 4, so it was 4-8 m past the end of the lane when its player
    // stopped, and was placed back 8 m (synctest 19-12, run, sprint and runjump lanes).
    float paceFor = o.behind >= 0.0f ? gait::catchPace(spNow, o.behind) : std::fmax(spNow + 0.6f * o.behind, 0.6f * spNow);
    if (mayStop) paceFor = gait::easedPace(paceFor, spNow, std::hypot(rm.samples.back().second.vel[0], rm.samples.back().second.vel[1]));
    float straightMbr = gait::blendFor(std::fmin(paceFor, catchCap));
    // Round a turn (turns.h): it goes by the newest pose once that one's way is another than the drawn one's, and closes
    // a gap to the side as well as one behind.
    const Pose& lead = !rm.samples.empty() && turns::newestLeads(p.vel, rm.samples.back().second.vel) ? rm.samples.back().second : p;
    const float leadOff[2] = {lead.pos[0] - curA[0], lead.pos[1] - curA[1]}, leadSp = std::hypot(lead.vel[0], lead.vel[1]);
    const turns::Way way = onFoot && !mayStop ? turns::wayTo(leadOff, lead.vel) : turns::Way{};
    if (way.mps > 0.0f) straightMbr = gait::blendFor(way.mps);
    bool startsRun = false;  // a copy that stands (or nearly) while its player sets off into a run
    float newestSp = 0.0f, ownWay = 0.0f;  // ownWay: how fast the copy goes its player's way
    if (!rm.samples.empty()) {
        const Pose& last = rm.samples.back().second;
        newestSp = std::hypot(last.vel[0], last.vel[1]);
        ownWay = entity_view::speed(rm.ped);
        Vector3 v{};
        if (ownWay > 0.3f && guardedPedVelocity(rm.ped, v)) {
            const float own[2] = {v.x, v.y};
            ownWay = gait::ownAlong(own, last.vel);
        }
        if (newestSp <= gait::kStoodMps) rm.stoodAt = now;
        startsRun = gait::startsRunning(ownWay, spNow, newestSp, last.flags & GAIT_MASK);
    }
    // Held at the top pace too until it runs: held at the pace of its player's first poses (1.1-1.3) some set off at a
    // walk for 1-2 s under a run's order, 5-8 m behind a sprint.
    if (onFoot) straightMbr = startsRun ? 3.0f : gait::walkStart(straightMbr, ownWay, spNow, newestSp);
    float ownVel[3] = {};
    bool ownVelRead = false, toCorner = false;
    if (onFoot && !rm.samples.empty()) {
        const Pose& last = rm.samples.back().second;
        Vector3 v{};
        ownVelRead = guardedPedVelocity(rm.ped, v);
        ownVel[0] = v.x, ownVel[1] = v.y, ownVel[2] = v.z;
        const float off[2] = {last.pos[0] - curA[0], last.pos[1] - curA[1]};
        toCorner = rm.psAt && turns::shortOfCorner(rm.psDir, off, last.vel, std::hypot(v.x, v.y));
        if (toCorner) straightMbr = gait::blendFor(newestSp);
    }
    // It limps, or walks up a slope: more pace, until it goes as fast as it is told (gait.h, WalkPace).
    {
        const bool walks = onFoot && !runner && !startsRun && !toCorner && !mayStop && rm.psAt && !rm.psStopping && !rm.brakeAt && !rm.meleeOn &&
                           spNow > 0.5f && std::fmax(spNow, newestSp) < gait::kRunMps;
        const float told = way.mps > 0.0f ? way.mps : std::fmin(paceFor, catchCap), had = rm.walkPace.add;
        straightMbr = rm.walkPace.step(walks, straightMbr, told, ownWay, o.behind, now);
        if (had < 0.15f && rm.walkPace.add >= 0.15f && rm.kind == ENTITY_PLAYER && rm.walkPaceLogs++ < 12)
            logf("pace: player %u (%s) walks at %.1f m/s, its copy at %.1f when told %.1f, %.1f m behind%s: given more", id, rm.name.c_str(), spNow, ownWay,
                 told, o.behind, rm.motionShown.bits & anim::MB_INJURED ? ", limping" : "");
    }
    // aim_sync: an aiming copy keeps its weapon up; its walk and stand orders become aim orders.
    // The blend ratio held while it walks aiming is the one with the gap in it (straightMbr: more while behind, less while
    // ahead). With its player's speed alone the copy walked aiming at 1.0-1.1 m/s against 1.4, fell 5 m behind in a
    // 25 m walk and was placed (synctest 19-12, aim lane, 30 placings). The orders themselves keep their class's blend.
    bool aimHolds = aimsync::frame(id, rm, o, curA, p.pos, now, p.vel, straightMbr);
    if (aimHolds && rm.kind == ENTITY_PLAYER && !rm.samples.empty() && !(p.flags & (F_DUCK | F_SWIM | F_CLIMB | F_FALL | F_JUMP | F_VEHICLE))) {
        // It raised its weapon out of a run: stopped as its player was (turns.h, aimStops). The aim order goes again.
        const Pose& last = rm.samples.back().second;
        Vector3 v{};
        if (guardedPedVelocity(rm.ped, v)) {
            const float own[2] = {v.x, v.y}, off[2] = {last.pos[0] - curA[0], last.pos[1] - curA[1]};
            if (now - rm.aimStopAt > turns::kAimStopRestMs && turns::aimStops(own, last.vel, off) && pedOrdersOk(rm.ped)) {
                rm.aimStopAt = now;
                bb(id, "aim-stop", last.pos, std::hypot(own[0], own[1]));
                TASK::CLEAR_PED_TASKS_IMMEDIATELY(rm.ped, FALSE, FALSE);
                rm.aimState.given = 0;
                rm.aimWalkAt = 0;
            }
        }
    }
    // Its player's newest pose has stopped (drawn ~0.1 s later here): one go-straight order to that spot,
    // which the copy slows down for, and no other walk order until it stands or its player moves again.
    bool stopping = false;
    if (!aimHolds && !brakes && !rm.samples.empty()) {
        const Pose& last = rm.samples.back().second;
        float lastSp = std::hypot(last.vel[0], last.vel[1]);
        float d = std::hypot(last.pos[0] - curA[0], last.pos[1] - curA[1]);
        // Also when the drawn pose stops in the same frame as the newest (a short delay): the copy under a go-straight
        // order still moving (else the go-to took it to the spot and it ran 1.5 m past and walked back, jumptest 16-12).
        bool stillGoing = rm.psAt && entity_view::speed(rm.ped) > 1.0f;
        // Up to the placing distance (was 4 m): a copy that ran past the spot is told to go back to it at once, where
        // before it ran on under its go-straight order to the far end of it, 8 m past, and was placed (synctest 19-12).
        if (lastSp < 0.3f && (spNow > 0.5f || rm.psStopping || stillGoing) && d < g_cfg.teleportM) {
            if (!rm.psStopping) {
                rm.psStopping = true;
                rm.psStopAt = now;
                bb(id, "stop-ahead", last.pos, d);
                // At the pace it goes now (its player's pose is already slowing down: from that it crawled to the spot).
                float own = entity_view::speed(rm.ped);
                const bool stands = rm.runningAt && now - rm.runningAt < 350 && d < 1.5f;
                rm.hurry = !stands && onFoot && !rm.meleeOn && gait::hurries(d, own);
                const float stopMbr = stands ? 0.0f : std::fmax(gait::blendFor(rm.hurry ? gait::spotPace(d) : own), 0.5f);
                if (stopMbr == 0.0f)
                    TASK::TASK_STAND_STILL(rm.ped, 600);
                else
                    goStraightCells(rm.ped, last.pos[0], last.pos[1], last.pos[2], stopMbr, -1, 0.0f, 40000.0f);
                // Kept as the order keepStraight weighs: with the run's pace and way left from before, the walk to the
                // spot was taken for a run order and kept when its player ran off again. The copy walked on at 1 m/s
                // for 1.5-2 s, 6 m behind, and was placed (turns test 21-12, a run after a hard stop).
                rm.psAt = now;
                rm.psMbr = stopMbr;
                rm.psTarget[0] = last.pos[0];
                rm.psTarget[1] = last.pos[1];
                if (d > 0.01f) {
                    rm.psDir[0] = (last.pos[0] - curA[0]) / d;
                    rm.psDir[1] = (last.pos[1] - curA[1]) / d;
                }
            }
            stopping = d > 0.25f && now - rm.psStopAt < 2500;
        } else if (lastSp >= 0.3f) {
            rm.psStopping = false;
        }
    }
    // The first poses of a run, under 0.5 m/s, would get a go-to at a walk that the run's order then interrupts: none, and
    // the turn to give orders is not used up, so the run's goes as soon as its way is known.
    const bool tooSoon = onFoot && !rm.psAt && gait::tooSoonToTell(newestSp, now - rm.stoodAt, startsRun);
    bool leaves = false;  // its player's newest pose moves off: one order at once, and none from the drawn pose until it moves
    if (onFoot && !aimHolds && !stopping && !brakes && !o.place && !rm.samples.empty() && now - rm.lastJump > 1500) {
        const Pose& last = rm.samples.back().second;
        const float lastSp = std::hypot(last.vel[0], last.vel[1]);
        leaves = gait::leaves(entity_view::speed(rm.ped), spNow, lastSp);
        if (leaves && !tooSoon) {
            const float way = gait::horizon(gait::orderSpeed(lastSp, startsRun ? gait::RUN : gait::STILL));
            const float to[3] = {last.pos[0] + last.vel[0] / lastSp * way, last.pos[1] + last.vel[1] / lastSp * way, last.pos[2]};
            const float mbr = startsRun ? 3.0f : std::fmax(gait::blendFor(lastSp), gait::walkStartBlend(lastSp));
            if (!keepStraight(rm, curA, to[0], to[1], mbr, true, now)) {
                bb(id, "leave", to, mbr);
                goStraightCells(rm.ped, to[0], to[1], to[2], mbr, -1, 0.0f, 40000.0f);
            }
        }
    }
    const bool holdStart = leaves || tooSoon || (onFoot && !rm.psAt && startsRun && spNow <= 0.5f);
    if (o.task && holdStart) rm.follow.lastTask = 0, rm.follow.lastIssued = 0;
    // Within 0.25 m of the spot the stop order is no longer waited for, but it still runs: the drawn pose, still slowing
    // down, would get one far ahead over it, and the copy walked 0.9 m past and stood there.
    const bool stopRuns = rm.psStopping && rm.psAt && now - rm.psStopAt < 2500;
    if (o.task && !aimHolds && !stopping && !stopRuns && !holdStart && !brakes && !toCorner) {
        // The walk order's speed argument is the gait: 1 walk, 2 run, 3 sprint as in GTA V.
        float b = o.blend;
        float sp = std::sqrt(p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1]);
        if (sp > 0.5f) {
            // Go straight (rp-beta6 probe 8): far along the way, so the copy never sees its end coming (>= 8 m,
            // 2 s of the speed), at a blend ratio from the speed it must make, a little more while behind (v + 0.6 x the
            // gap along the way, at most 1.4 v + 1). A new order only when it changes something (keepStraight).
            const uint8_t orderGait = runner ? tg.gait : gait::STILL;
            float horizon = gait::horizon(gait::orderSpeed(sp, orderGait));
            float tx = o.goal[0], ty = o.goal[1];
            if (runner) {
                tx = p.pos[0] + p.vel[0] / sp * horizon;
                ty = p.pos[1] + p.vel[1] / sp * horizon;
            } else {
                // The point its player's path reaches a horizon on (not the way from the copy to a goal 1-5 m
                // ahead, which put a copy a little off the path on a slant: 0.5 m off by the end of a 6 m walk).
                tx = o.goal[0] + p.vel[0] / sp * horizon;
                ty = o.goal[1] + p.vel[1] / sp * horizon;
            }
            if (way.mps > 0.0f && (way.bends || &lead != &p)) {
                tx = curA[0] + way.dir[0] * horizon;
                ty = curA[1] + way.dir[1] * horizon;
            }
            float mbr = gait::orderPace(straightMbr, orderGait, startsRun);
            if (!keepStraight(rm, curA, tx, ty, mbr, startsRun || ownWay < gait::kStartShare * sp, now)) {
                float to[3] = {tx, ty, o.goal[2]};
                bb(id, "straight", to, mbr);
                goStraightCells(rm.ped, tx, ty, o.goal[2], mbr, -1, 0.0f, 40000.0f);
            }
        } else {
            // Its player stopped: to the very spot, where the go-to arrives and stops.
            if (rm.psAt && !rm.samples.empty() && rm.stopLogs++ < 12) {
                const Pose& last = rm.samples.back().second;
                logf("stop: player %u (%s) go-to the spot: newest pose %.2f m/s, %.2f m from the copy; drawn %.2f m/s; the stop order %s",
                     id, rm.name.c_str(), std::hypot(last.vel[0], last.vel[1]),
                     std::hypot(last.pos[0] - curA[0], last.pos[1] - curA[1]), sp, rm.psStopping ? "on" : "off");
            }
            if (rm.psAt) ++rm.psReset[0];
            const bool sameGoTo = !rm.psAt && rm.follow.goToAt && gait::goToRepeats(now - rm.follow.goToAt, std::hypot(o.goal[0] - rm.follow.goToPos[0], o.goal[1] - rm.follow.goToPos[1]));
            rm.psAt = 0;
            if (!sameGoTo) {
                rm.follow.goToAt = now;
                rm.follow.goToPos[0] = o.goal[0]; rm.follow.goToPos[1] = o.goal[1];
                bb(id, "goto", o.goal, b);
                const float left = std::hypot(o.goal[0] - curA[0], o.goal[1] - curA[1]);
                rm.hurry = onFoot && !rm.meleeOn && gait::hurries(left, entity_view::speed(rm.ped));
                // Near: straight there. The path-finding go-to does not move a copy for 1.2 s when the spot is 1-2 m off, and
                // a run ordered within 0.3 s of one did not start (3 of 17 starts, 7 m behind).
                if (rm.hurry)
                    goStraightCells(rm.ped, o.goal[0], o.goal[1], o.goal[2], gait::blendFor(gait::spotPace(left)), -1, 0.0f, 40000.0f);
                else if (left < 3.0f)
                    goStraightCells(rm.ped, o.goal[0], o.goal[1], o.goal[2], std::fmin(b, 1.0f), -1, 0.0f, 40000.0f);
                else
                    TASK::TASK_GO_TO_COORD_ANY_MEANS(rm.ped, vec(o.goal[0], o.goal[1], o.goal[2]), b, Entity{}, FALSE, 0, 0.0f);
            }
        }
    }
    if (o.place && !o.caught) {  // a placing may end the order: the next one goes at once
        if (rm.psAt) ++rm.psReset[1];
        rm.psAt = 0;
        rm.follow.goToAt = 0;
        rm.follow.lastTask = 0;  // (this frame's was weighed against the order that ends)
    }
    // A copy whose player stopped holds no TASK_STAND_STILL and is not cleared: a standing copy that does did not take
    // TASK_JUMP 2 of 3 times (12-15).
    if (o.stand && (aimHolds || stopping || brakes)) rm.standPending = !aimHolds;  // not before it got there
    if (!rm.follow.standing) rm.standPending = false;
    bool standNow = !aimHolds && !stopping && !brakes && (o.stand || rm.standPending);
    if (standNow) {
        // The order that brought it here still runs: it is let there, and not turned before (settle.h).
        if (rm.follow.goToAt || rm.psAt) rm.settle.begin(std::hypot(p.pos[0] - curA[0], p.pos[1] - curA[1]), now);
        rm.follow.goToAt = 0;
        // A go-straight order still running without the stop order above having ended it: one short order to the stop spot
        // (it arrives and ends), else the copy would walk on to the far end of the order with nothing to stop it.
        const bool orderRuns = rm.psAt && !rm.psStopping;
        rm.standPending = false;
        rm.psStopping = false;
        if (rm.psAt) ++rm.psReset[2];
        rm.psAt = 0;
        bb(id, "stand");
        if (orderRuns) {
            float own = entity_view::speed(rm.ped);
            goStraightCells(rm.ped, p.pos[0], p.pos[1], p.pos[2], std::fmax(gait::blendFor(own), 0.5f), -1, 0.0f, 40000.0f);
        }
    }
    if (!rm.follow.standing || aimHolds || stopping || brakes || rm.jumpAnim || now - rm.lastJump < 1500) rm.settle.end();
    if (const float off = std::hypot(p.pos[0] - curA[0], p.pos[1] - curA[1]), own = rm.settle.on ? entity_view::speed(rm.ped) : 0.0f;
        rm.settle.stops(off, own, now)) {
        bb(id, "settle", p.pos, off);
        TASK::TASK_STAND_STILL(rm.ped, 100);  // over at once: a longer one keeps the copy from a jump
        if (rm.kind == ENTITY_PLAYER && rm.settleLogs++ < 12)
            logf("settle: player %u (%s) stands: its copy, %.2f m from there at %.1f m/s, stops and turns as they do", id, rm.name.c_str(), off, own);
    }
    // With no stand-still task the copy drifts a little: closed gently while it stands and does not
    // jump (a ped placed every frame plays no animation, so never within 1.5 s of a jump or while its order ends).
    const float newestMps = rm.samples.empty() ? spNow : std::hypot(rm.samples.back().second.vel[0], rm.samples.back().second.vel[1]);
    if (gait::easesInPlace(spNow, newestMps) && rm.follow.standing && !aimHolds && !stopping && !rm.psAt && now - rm.lastJump > 1500 && !rm.jumpAnim &&
        entity_view::speed(rm.ped) < 0.3f) {
        float dt = std::min(0.1f, static_cast<float>(now - rm.standConvAt) / 1000.0f);
        float to[3];
        if (rm.standConvAt && follow::standConverge(curA, p.pos, dt, to))
            ENTITY::SET_ENTITY_COORDS_NO_OFFSET(rm.ped, vec(to[0], to[1], curA[2]), FALSE, FALSE, FALSE, -1.0f);
        rm.standConvAt = now;
    } else {
        rm.standConvAt = 0;
    }
    // While it stands: its player turned on the spot (as one does before setting off): it turns too. A
    // standing copy kept its heading, so it turned only once the run had begun: a stall and a 40 m/s2 jerk 1 s into
    // the run, and up to 5 m behind (jumptest run 16-12).
    if (rm.follow.standing && !aimHolds && !stopping && !jumpTurnPause && !rm.settle.on) {
        float h = entity_view::heading(rm.ped);
        float diff = std::remainder(p.heading - h, 6.2831853f);
        float dt = std::min(0.1f, static_cast<float>(now - rm.standTurnAt) / 1000.0f);
        float most = g_cfg.standTurnDps * 0.01745329252f * dt;
        // From 6 degrees off until within 0.5: a ped whose heading is set every frame no longer takes the standing jump
        // (5 of 10 after this turned every frame for any tiny difference, jumptest 16-12).
        if (std::fabs(diff) > g_cfg.standHeadingDeg * 0.01745329252f) rm.standTurning = true;
        if (std::fabs(diff) < 0.01f) rm.standTurning = false;
        if (rm.standTurning) {
            if (std::fabs(diff) > 0.35f && now - rm.turnLogAt > 2000 && rm.turnLogs++ < 20 && (rm.turnLogAt = now))
                logf("stand: player %u (%s) turns %.0f deg on the spot", id, rm.name.c_str(), std::fabs(diff) * 57.29578f);
            ENTITY::SET_ENTITY_HEADING(rm.ped, h + std::max(-most, std::min(most, diff)));
        }
        rm.standTurnAt = now;
    }
    // Under a running go-straight order, its blend ratio held every frame (as VI-MP by elaaabozak
    // does): a copy that falls behind a runner speeds up at once, with no new order and no restarted stride. 13-12 logs
    // without it: copies ran at 71-73 % of their player and sprinted at 42-81 %, and were placed 8 m.
    if (!brakes && rm.psAt && spNow > 0.5f && !aimHolds && !rm.psStopping) {
        PED::SET_PED_MAX_MOVE_BLEND_RATIO(rm.ped, 3.0f);
        TASK::SET_PED_DESIRED_MOVE_BLEND_RATIO(rm.ped, straightMbr);
        ++rm.diagMove.blendN;
        rm.diagMove.blendSum += straightMbr;
    }
    // Hurrying to the spot of its player, who stands: slower as it comes near.
    rm.hurry = rm.hurry && !aimHolds && !brakes && !rm.meleeOn && !rm.follow.standing && newestSp < 0.3f && !rm.samples.empty() &&
               (rm.psStopping || (rm.follow.goToAt && !rm.psAt));
    if (rm.hurry) {
        const Pose& last = rm.samples.back().second;
        const float left = std::hypot(last.pos[0] - curA[0], last.pos[1] - curA[1]);
        PED::SET_PED_MAX_MOVE_BLEND_RATIO(rm.ped, 3.0f);
        TASK::SET_PED_DESIRED_MOVE_BLEND_RATIO(rm.ped, std::fmax(gait::blendFor(gait::spotPace(left)), 0.5f));
    }
    // The pace fitted to its player's speed, held every frame (no new order, no restarted stride). Not under
    // a go-straight order, which holds its own (above).
    if (o.moveBlend > 0 && !aimHolds && !rm.psAt) {
        PED::SET_PED_MAX_MOVE_BLEND_RATIO(rm.ped, 3.0f);
        TASK::SET_PED_DESIRED_MOVE_BLEND_RATIO(rm.ped, o.moveBlend);
        ++rm.diagMove.blendN;
        rm.diagMove.blendSum += o.moveBlend;
    }
    if (o.moveRate > 0 && !aimHolds) {  // aimsync.h owns the rate (and the gait) of an aiming copy
        ++rm.diagMove.rateN;
        rm.diagMove.rateSum += o.moveRate;
        PED::SET_PED_MOVE_RATE_OVERRIDE(rm.ped, o.moveRate);
    }
    // A walking copy that goes faster than it is to, out of a pivot or a quick start, is slowed (turns.h).
    if (ownVelRead && spNow > 0.5f && newestSp < gait::kRunMps && leadSp > 0.5f && o.err < 4.0f) {
        const Pose& last = rm.samples.back().second;
        const float own = std::hypot(ownVel[0], ownVel[1]);
        const bool back = ownVel[0] * last.vel[0] + ownVel[1] * last.vel[1] < -0.17f * own * newestSp;
        const float k = turns::slowTo(own, turns::walkLimit(leadSp, (leadOff[0] * lead.vel[0] + leadOff[1] * lead.vel[1]) / leadSp), back);
        if (k < 1.0f) ENTITY::SET_ENTITY_VELOCITY(rm.ped, vec(ownVel[0] * k, ownVel[1] * k, ownVel[2]));
    }
    if (o.setVel) ENTITY::SET_ENTITY_VELOCITY(rm.ped, vec(o.vel[0], o.vel[1], o.vel[2]));
    // Its player runs and it does not get going (gait.h, RunKick). A fight's moves are its own.
    {
        const float own = entity_view::speed(rm.ped);
        const bool told = runner && rm.psAt && !brakes && !aimHolds && !rm.psStopping && !rm.meleeOn && now - rm.lastJump > 1500;
        if (rm.runKick.due(told, own, spNow, newestSp, o.behind, now) && pedOrdersOk(rm.ped)) startRunning(id, rm, p, own, o.behind, false, now);
        else if (rm.runKick.looks(now)) {
            static int lines = 0;
            if (lines < 40)
                logf("run start: player %u (%s): %llu ms on its copy goes %.1f m/s, its player %.1f, %.1f m behind%s", id, rm.name.c_str(),
                     static_cast<unsigned long long>(gait::RunKick::kCheckMs), own, spNow, o.behind, ++lines == 40 ? " (last such line)" : "");
        }
    }
    // It runs, told to go as fast as it can, and stays far slower than its player (gait.h, SlowRun).
    if (rm.kind == ENTITY_PLAYER && id != kMirrorId) {
        const bool told = runner && rm.psAt && !brakes && !aimHolds && !rm.psStopping && o.behind > 0.3f && std::fmin(spNow, newestSp) > gait::SlowRun::kPlayerMps;
        const gait::SlowRun::Do slow = rm.slowRun.step(told, entity_view::speed(rm.ped), spNow, now);
        if (slow != gait::SlowRun::NONE && pedOrdersOk(rm.ped)) {
            float had = -1.0f, most = -1.0f;
            const bool rest = slow == gait::SlowRun::REST;
            guardedRest(rm.ped, rest, had, most);
            logf("slow run: player %u (%s) runs at %.1f m/s, its copy at %.1f for %.0f s (pace %.2f, its player's health %d, stamina %.0f of %.0f, injured %d): %s", id,
                 rm.name.c_str(), rm.slowRun.playerMps, rm.slowRun.ownMps, gait::SlowRun::kWatchMs / 1000.0f, straightMbr, rm.haveHealth ? rm.health : -1,
                 had, most, (rm.motionShown.bits & anim::MB_INJURED) ? 1 : 0,
                 rest ? "rested" : "made again");
            if (!rest) {
                deletePed(rm);
                rm.nextSpawnTry = now;
            }
        }
    }
}

// Name tags. The game's GET_SCREEN_COORD_FROM_WORLD_COORD answers in this build (screenproj.h) and is what
// places the tags (nativeScreen, below). What follows is our own projection from the rendered camera: it stays
// as the fallback when the native does not answer, and for the weapons on the ground (drops.h). Which component of GET_FINAL_RENDERED_CAM_ROT is
// the yaw and which the pitch, and in what unit, is not known for this build (the first guess put the tags
// anywhere), so 24 readings are tried on our own head: the one that keeps it near the middle of the screen in
// third person wins (calibration; the log says which). Until then, the GTA V reading.
struct ProjCand {
    int yawI, pitchI;
    bool rad;
    float yawSign;
    int score = 0;
};
std::vector<ProjCand> g_cands;
int g_proj = -1, g_calFrames = 0;
bool g_calDone = false;


float comp(const Vector3& v, int i) { return i == 0 ? v.x : (i == 1 ? v.y : v.z); }

// The camera's heading in radians, as the name tags read it (calibrated, else GTA V's reading).
float camYawRad() {
    Vector3 rot = CAM::GET_FINAL_RENDERED_CAM_ROT(2);
    if (g_proj >= 0 && g_proj < static_cast<int>(g_cands.size())) {
        const ProjCand& c = g_cands[g_proj];
        return comp(rot, c.yawI) * (c.rad ? 1.0f : 0.01745329252f) * c.yawSign;
    }
    return rot.z;  // radians (what calibration found in Larp 1, as worldToScreen assumes)
}

bool projectWith(const ProjCand& c, Vector3 w, Vector3 cam, Vector3 rot, float fov, float& sx, float& sy) {
    const float k = c.rad ? 1.0f : 0.01745329252f;
    float yaw = comp(rot, c.yawI) * k * c.yawSign, pitch = comp(rot, c.pitchI) * k;
    float fwd[3] = {-std::sin(yaw) * std::cos(pitch), std::cos(yaw) * std::cos(pitch), std::sin(pitch)};
    float right[3] = {std::cos(yaw), std::sin(yaw), 0.f};
    float up[3] = {right[1] * fwd[2] - right[2] * fwd[1], right[2] * fwd[0] - right[0] * fwd[2],
                   right[0] * fwd[1] - right[1] * fwd[0]};
    float d[3] = {w.x - cam.x, w.y - cam.y, w.z - cam.z};
    float zf = d[0] * fwd[0] + d[1] * fwd[1] + d[2] * fwd[2];
    if (zf < 0.2f) return false;
    float th = std::tan(fov * 0.5f * 0.01745329252f);
    float aspect = 16.f / 9.f;
    float nx = (d[0] * right[0] + d[1] * right[1] + d[2] * right[2]) / (zf * th * aspect);
    float ny = (d[0] * up[0] + d[1] * up[1] + d[2] * up[2]) / (zf * th);
    sx = 0.5f + nx * 0.5f;
    sy = 0.5f - ny * 0.5f;
    return sx >= 0.f && sx <= 1.f && sy >= 0.f && sy <= 1.f;
}

void camNow(Vector3& cam, Vector3& rot, float& fov) {
    cam = CAM::GET_FINAL_RENDERED_CAM_COORD();
    rot = CAM::GET_FINAL_RENDERED_CAM_ROT(2);
    fov = CAM::GET_FINAL_RENDERED_CAM_FOV();
    if (fov > 0.2f && fov < 3.2f) fov *= 57.2957795f;  // radians
    if (!(fov > 1.f && fov < 170.f)) fov = 50.f;
}

// One frame of calibration: our head should be near the middle (third person, on foot).
void calibrate(Ped me, uint64_t now) {
    if (g_calDone) return;
    if (g_cands.empty()) {
        for (int y = 0; y < 3; ++y)
            for (int p = 0; p < 3; ++p)
                if (p != y)
                    for (int r = 0; r < 2; ++r)
                        for (int sgn = 0; sgn < 2; ++sgn) g_cands.push_back({y, p, r == 1, sgn ? -1.f : 1.f});
    }
    Vector3 head = entity_view::coords(me, FALSE);
    head.z += 0.6f;
    Vector3 cam, rot;
    float fov;
    camNow(cam, rot, fov);
    float dx = head.x - cam.x, dy = head.y - cam.y;
    if (dx * dx + dy * dy < 1.0f) return;  // first person or a cutscene: no use
    ++g_calFrames;
    for (auto& c : g_cands) {
        float sx, sy;
        if (projectWith(c, head, cam, rot, fov, sx, sy) && std::fabs(sx - 0.5f) < 0.15f && sy > 0.15f && sy < 0.85f) ++c.score;
    }
    static uint64_t lastLog = 0;
    if (now - lastLog > 5000) {
        lastLog = now;
        logf("tags: cam rot %.2f %.2f %.2f fov %.1f, cam %.1f %.1f %.1f, head %.1f %.1f %.1f", rot.x, rot.y, rot.z, fov,
             cam.x, cam.y, cam.z, head.x, head.y, head.z);
    }
    if (g_calFrames < 300) return;
    int best = 0;
    for (int i = 1; i < static_cast<int>(g_cands.size()); ++i)
        if (g_cands[i].score > g_cands[best].score) best = i;
    const ProjCand& b = g_cands[best];
    if (b.score < g_calFrames / 2) {
        logf("tags: no reading keeps our head in the middle (best %d of %d frames); trying again", b.score, g_calFrames);
        for (auto& c : g_cands) c.score = 0;
        g_calFrames = 0;
        return;
    }
    g_proj = best;
    g_calDone = true;
    logf("tags: calibrated: yaw = rot.%c%s, pitch = rot.%c, %s (%d of %d frames)", "xyz"[b.yawI], b.yawSign < 0 ? " (negated)" : "",
         "xyz"[b.pitchI], b.rad ? "radians" : "degrees", b.score, g_calFrames);
}

// The game's own projection of a point, for this frame's picture (no lead). `ownOn`, sx, sy: what our own
// projection says of the same point; they are replaced when the native is trusted (screenproj::judge), and
// the answer is then the native's "on screen". Only on the build it was seen answering in.
screenproj::Health g_nativeProj;

// False: the call raised an exception.
bool guardedScreenCoord(Vector3 w, uint64_t& cx, uint64_t& cy, bool& on) {
    __try {
        on = gta::invoke<BOOL>(screenproj::kScreenCoord, w, reinterpret_cast<Any>(&cx), reinterpret_cast<Any>(&cy)) != 0;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

bool nativeScreen(Vector3 w, bool ownOn, float& sx, float& sy) {
    if (g_nativeProj.state == screenproj::kOff) return ownOn;
    if (::vimp::gamehost::runtime_info().game_build_stamp() != screenproj::kBuild) {
        g_nativeProj.state = screenproj::kOff;
        logf("tags: another game build: the game's screen projection is left alone, ours is used");
        return ownOn;
    }
    uint64_t cx = 0, cy = 0;  // a float each, in the low half of its cell
    bool on = false;
    if (!guardedScreenCoord(w, cx, cy, on)) {
        g_nativeProj.state = screenproj::kOff;
        logf("tags: the game's screen projection raised an exception: ours is used from now on");
        return ownOn;
    }
    float nx, ny;
    memcpy(&nx, &cx, 4);
    memcpy(&ny, &cy, 4);
    const int before = g_nativeProj.state;
    const bool use = screenproj::judge(g_nativeProj, on, nx, ny, screenproj::wellInside(ownOn, sx, sy));
    if (g_nativeProj.state != before) {
        if (g_nativeProj.state == screenproj::kAnswers) logf("tags: placed by the game's screen projection (first answer %.3f %.3f)", nx, ny);
        else logf("tags: the game's screen projection did not answer in %d frames: ours is used", screenproj::kMissLimit);
    }
    if (!use) return ownOn;
    if (!on) return false;
    sx = nx;
    sy = ny;
    return true;
}

bool worldToScreen(Vector3 w, float& sx, float& sy) {
    Vector3 cam, rot;
    float fov;
    camNow(cam, rot, fov);
    static const ProjCand found{2, 0, true, 1.f};  // what calibration found in Larp 1: yaw rot.z, pitch rot.x, radians
    const bool own = projectWith(g_proj >= 0 ? g_cands[g_proj] : found, w, cam, rot, fov, sx, sy);
    return nativeScreen(w, own, sx, sy);
}

// ---- debug panel (debug_key, F11) --------------------------------------------------------------------------
bool g_debugShown = true;

void traceSyncSnapshot(Ped me, uint64_t now) {
    if (!trace::snapshotDue(now)) return;
    trace::markSnapshot(now);
    uint32_t srv = 0;
    const bool haveSrv = logServerTime(srv);
    char data[12288];
    int n = std::snprintf(data, sizeof data,
                          "{\"my_id\":%d,\"name\":\"", g_myId);
    if (n < 0 || n >= static_cast<int>(sizeof data)) return;
    for (char c : g_cfg.name) {
        if (n + 2 >= static_cast<int>(sizeof data)) break;
        if (c == '"' || c == '\\') data[n++] = '\\';
        data[n++] = c;
    }
    n += std::snprintf(data + n, sizeof data - static_cast<size_t>(n),
                       "\",\"server\":\"%s\",\"ping_ms\":%d,\"clock_synced\":%s,\"t_srv_ms\":%u,\"rtt_ms\":%d,"
                       "\"reliable_pending\":%zu,\"reliable_recv\":%u,\"last_from_server_ms\":%llu,"
                       "\"weapon\":%llu,\"health\":%d,\"my_vehicles\":%zu,\"remotes\":[",
                       g_cfg.server.c_str(), g_clock.rttMs, g_clock.have ? "true" : "false", haveSrv ? srv : 0u, g_clock.rttMs,
                       g_relSend.pending.size(), g_relRecv.next - 1,
                       g_lastFromServer ? (unsigned long long)(now - g_lastFromServer) : 0ull,
                       (unsigned long long)(g_sentWeapon & ~(1ull << 63)), g_sentHealth == INT32_MIN ? -1 : static_cast<int16_t>(g_sentHealth & 0xFFFF),
                       g_myVehicles.size());
    int count = 0;
    for (auto& [id, rm] : g_remotes) {
        if (rm.kind == ENTITY_PED) continue;
        if (count++) data[n++] = ',';
        Pose p;
        const bool have = poseAt(rm, renderTime(rm, now), p);
        const int32_t age =
            rm.samples.empty() ? -1 : tdiff(rm.localClock ? static_cast<uint32_t>(now) : sharedNow(now), rm.samples.back().first);
        n += std::snprintf(data + n, sizeof data - static_cast<size_t>(n),
                           "{\"id\":%u,\"kind\":%u,\"spawned\":%s,\"name\":\"%s\",\"last_err\":%.2f,\"poses\":%zu,\"pose_age_ms\":%d,"
                           "\"model\":\"0x%llX\",\"veh_net\":%u,\"seat\":%d}",
                           id, static_cast<unsigned>(rm.kind), rm.spawned ? "true" : "false", rm.name.c_str(), rm.lastErr,
                           rm.samples.size(), age, (unsigned long long)rm.model, rm.vehNet, rm.seat);
        if (n >= static_cast<int>(sizeof data) - 64) break;
        (void)have;
        (void)me;
    }
    if (n < static_cast<int>(sizeof data) - 4) {
        data[n++] = ']';
        data[n++] = '}';
        data[n] = 0;
        trace::emit(trace::Level::Debug, "sync", "sync.snapshot", "network and remote sync snapshot", data);
    }
}

void line(float& y, const char* text, uint32_t rgba = 0xFFFFFFE6u) {
    ::vimp::gamehost::GameRenderer::text(text, 0.012f, y, 0.017f, rgba, 0);
    y += 0.021f;
}

void drawDebug(Ped me, uint64_t now) {
    if (GetAsyncKeyState(g_cfg.debugKey) & 1) g_debugShown = !g_debugShown;
    if (!g_cfg.debug || !g_debugShown) return;
    int rows = 10 + (g_devTools ? static_cast<int>(g_remotes.size()) * 2 : 0);
    ::vimp::gamehost::GameRenderer::rect(0.005f, 0.04f, 0.50f, 0.021f * rows + 0.01f, 0x000000A8u);
    float y = 0.045f;
    char b[320];
    snprintf(b, sizeof b, "VI:MP debug  | %s #%d on %s | ping %d ms | clock %s | move: %s", g_cfg.name.c_str(), g_myId,
             g_cfg.server.c_str(), g_clock.rttMs, g_clock.have ? "ok" : "not synced", "lead");
    line(y, b, 0x80FFFFFFu);
    snprintf(b, sizeof b, "reliable lane: %zu unacked, %u received | last data from the server %llu ms ago",
             g_relSend.pending.size(), g_relRecv.next - 1,
             g_lastFromServer ? (unsigned long long)(now - g_lastFromServer) : 0ull);
    line(y, b, g_relSend.pending.size() > 20 ? 0xFF8080FFu : 0xFFFFFFE6u);
    snprintf(b, sizeof b, "me: %s | weapon 0x%llX%s | health %d | my cars %zu", flagText(g_lastLocalFlags).c_str(),
             (unsigned long long)(g_sentWeapon & ~(1ull << 63)), (g_sentWeapon >> 63) ? " aiming" : "",
             g_sentHealth == INT32_MIN ? -1 : static_cast<int16_t>(g_sentHealth & 0xFFFF), g_myVehicles.size());
    line(y, b);
    snprintf(b, sizeof b, "etiquetas: %s", g_calDone ? "calibradas" : ("calibrando " + std::to_string(g_calFrames) + "/300 (camina en 3a persona)").c_str());
    line(y, b);
    snprintf(b, sizeof b, "jumps:%s", jumpSummary().c_str());
    line(y, b);
    {
        std::string who;
        for (auto& [id, range] : g_voice.speakers())
            if (g_voice.talking(id, now)) {
                auto f = g_remotes.find(id);
                who += " " + (f != g_remotes.end() ? f->second.name : "#" + std::to_string(id));
            }
        const voice::Scripted& sc = voice::scripted();
        snprintf(b, sizeof b, "voice: %s | mic %.3f | sent %u, played %u, made up %u | %s | talking:%s",
                 !g_voiceOn ? "off" : (g_voice.selfTalking(now) ? "TALKING" : "quiet"), g_voice.micLevel.load(),
                 g_voice.framesSent.load(), g_voice.framesPlayed.load(), g_voice.framesLost.load(),
                 sc.active && sc.hasTarget ? "script route" : "proximity", who.empty() ? " -" : who.c_str());
        line(y, b, g_voice.selfTalking(now) ? 0x80FF80FFu : 0xFFFFFFE6u);
    }
    line(y, g_mirrorLine.c_str(), 0xA0FFA0FFu);
    for (auto& [id, rm] : g_remotes) {
        if (!g_devTools) break;               // who is near and where: only where the server allows it
        if (rm.kind == ENTITY_PED) continue;  // shared people: too many for the panel
        Pose p;
        bool have = poseAt(rm, renderTime(rm, now), p);
        int32_t age = rm.samples.empty() ? -1 : tdiff(rm.localClock ? static_cast<uint32_t>(now) : sharedNow(now), rm.samples.back().first);
        snprintf(b, sizeof b, "%u %s %s | %s | modelo 0x%llX | poses %zu (ultima hace %d ms) | error %.2f m", id,
                 rm.kind == ENTITY_VEHICLE ? "car" : "player", rm.name.c_str(), rm.state.c_str(),
                 (unsigned long long)rm.model, rm.samples.size(), age, rm.lastErr);
        line(y, b, rm.spawned ? 0xFFFFFFE6u : 0xFF8080FFu);
        snprintf(b, sizeof b, "     %s | vehicle %u seat %d | weapon 0x%llX | health %s | events %d queued, %d played",
                 have ? flagText(p.flags).c_str() : "-", rm.vehNet, rm.seat, (unsigned long long)rm.weapon,
                 rm.haveHealth ? std::to_string(rm.health).c_str() : "-", static_cast<int>(rm.events.size()), rm.eventsPlayed);
        line(y, b, 0xC0C0C0FFu);
        // In the world: where the pose says it should be (yellow +), and the ped's tag (white).
        float sx, sy;
        if (have && worldToScreen(vec(p.pos[0], p.pos[1], p.pos[2] + 0.2f), sx, sy)) ::vimp::gamehost::GameRenderer::text("+", sx, sy, 0.03f, 0xFFFF40FFu, 1);
    }
    // A tag over us: if it is not over our head, the projection is wrong.
    Vector3 head = entity_view::coords(me, FALSE);
    head.z += g_cfg.tagHeight;
    float sx, sy;
    if (worldToScreen(head, sx, sy)) ::vimp::gamehost::GameRenderer::text("YO", sx, sy, 0.022f, 0x40FFFFFFu, 1);
}

#include "ui.h"
#include "drops.h"

// Our log to a server that keeps its players' logs (logup.h).
namespace logsend {
logup::Sender g_up;
FILE* g_read = nullptr;  // our own log, read from where it was sent up to
// The end of the last session's log when it did not close cleanly (keepPreviousLog), sent before ours once: fed
// ahead of our log, so the file's place is the sender's readTo less what was fed of it (g_fedAhead).
uint64_t g_fedAhead = 0;
bool g_prevChecked = false;

// Prepare only a bounded tail of a previous crash from this server, on its request after joining.
// Check the opened handle, not a name that might now name another file.
std::string previous() {
    if (g_prevLog.empty() ||
        !crashlog::mayOpenPrevious(g_myId >= 0, g_prevUnclean, g_cfg.logUpload, g_cfg.logUploadPrevious,
                                  g_prevLogOrigin, g_crashLogScope))
        return {};
    FILE* f = _fsopen((g_dir + g_prevLog).c_str(), "rb", _SH_DENYWR);
    if (!f) return {};
    const size_t cap = static_cast<size_t>(g_cfg.logPreviousKb) * 1024;
    auto cut = crashlog::readAttributedTail(g_prevLogOrigin, g_crashLogScope, logIdentity(f), cap, [&](size_t limit) {
        // One lookback byte lets previousExcerpt tell whether the first line is cut.
        return readLogTail(f, limit + 1);
    });
    std::fclose(f);
    if (cut.empty()) return {};
    char head[256], tail[160];
    snprintf(head, sizeof head, "----- the last session of this game (%s), which did not close cleanly: its last %zu KB -----\r\n",
             g_prevLog.c_str(), cut.size() / 1024);
    snprintf(tail, sizeof tail, "----- end of the last session; this session's log from here -----\r\n");
    return head + cut + tail;
}

void hello() {
    g_up = logup::Sender{};
    if (g_cfg.logUpload) sendBlob(logup::KIND_HELLO_LOGS, {});
}

void reset() {
    g_up = logup::Sender{};
    if (g_read) fclose(g_read);
    g_read = nullptr;
}

bool onBlob(uint8_t kind, uint64_t now) {
    if (kind != logup::KIND_HELLO_LOGS) return false;
    if (g_myId < 0 || !g_cfg.logUpload || g_up.asked) return true;
    reset();
    g_read = _fsopen((g_dir + g_logName).c_str(), "rb", _SH_DENYNO);
    if (!g_read) {
        logf("log: this server keeps its players' logs, but %s cannot be read: none sent", g_logName.c_str());
        return true;
    }
    g_up.start(now);
    g_fedAhead = 0;
    if (!g_prevChecked) {  // check the previous archive only once per game, when log upload is first requested
        g_prevChecked = true;
        const auto excerpt = previous();
        if (!excerpt.empty()) {
            g_up.feed(excerpt.data(), excerpt.size());
            g_fedAhead = excerpt.size();
            logf("log: the end of the last session's log from this server (%zu KB) goes first (log_upload_previous=0: not)",
                 excerpt.size() / 1024);
        }
    }
    logf("log: this server keeps its players' logs: %s is sent to it from its first line (log_upload=0: not)",
         g_logName.c_str());
    return true;
}

void step(uint64_t now) {
    if (!g_up.asked || !g_read) return;
    if (g_up.wantsMore()) {
        char buf[logup::kReadAhead];
        _fseeki64(g_read, static_cast<int64_t>(g_up.readTo - g_fedAhead), SEEK_SET);
        size_t n = fread(buf, 1, sizeof buf, g_read);
        if (n) g_up.feed(buf, n);
        clearerr(g_read);  // at its end now; more is written later
    }
    // The game's own items first: pieces go only while little waits on the reliable channel.
    size_t room = g_relSend.pending.size() < 32 ? 4 : 0;
    g_up.pump(now, room, [](const std::string& piece) {
        sendBlob(logup::KIND_LOG, std::vector<uint8_t>(piece.begin(), piece.end()));
    });
}
}  // namespace logsend
#include "crashwatch.h"
#include "lobby.h"
#include "settings.h"

// The game closes because the player said so (the pause menu's Quit): TerminateProcess runs no DllMain, so what that
// does for the others goes first: the BYE (else they see us stand until the server times us out) and the session
// marker (else the next start takes this one for a crash). From any thread.
void closeGame(const char* who) {
    static std::atomic<bool> once{false};
    if (once.exchange(true)) return;
    logf("%s: the game closes", who);
    if (!lobby::g_on && !g_lost.dropped) sendMsg(Writer(BYE));
    if (g_ownLogMarker) DeleteFileA(g_sessionMark.c_str());
    TerminateProcess(GetCurrentProcess(), 0);
}
#include "pausemenu_rows.h"

// A car in front of us, with us at the wheel: only for the autotest (autotest_enter). The chat's /car is gone
// (0.3.0): a server that wants players to make cars gives them a resource for it (vimp-trainer, or its own).
// The four are models seen in the game's own vehicle pool (2026-12-10); the first one made in 263 ms in game.
const uint64_t kCarModels[] = {0xAB8A9425D879B1C4ull, 0xC90B5928E300DA7Full, 0x6CA96923A869BA29ull, 0xC6046E50D9AAB079ull};
uint64_t g_carAsk = 0;

// spawnVehicle waits frames (2.8 and 5.5 s in game, 2026-12-10): it runs on a script fiber of its own
// so our pass (poses, the interface) goes on meanwhile (spawnWorker). tick() only says which ped asked.
Ped g_carMe;

void carStep(Ped me) {
    if (!g_carAsk || !newcars::room("test car")) return;
    uint64_t model = g_carAsk;
    g_carAsk = 0;
    if (!gta::invoke<BOOL>(0xD21824F5CAB09D98ull, model)) {  // IS_MODEL_A_VEHICLE
        ui::notice("test car", "that is no vehicle model", kit::kDanger);
        return;
    }
    if (pedread::read(me, pedread::State::in_any_vehicle)) {
        ui::notice("test car", "get out of this one first", kit::kDanger);
        return;
    }
    Vector3 at = entity_view::coords(me, FALSE);
    float h = entity_view::heading(me);  // radians in this build
    Vector3 pos = vec(at.x - std::sin(h) * 4.0f, at.y + std::cos(h) * 4.0f, at.z);
    Vehicle v;
    uint64_t t0 = nowMs();
    if (!waitModel(model, "car command")) {
        ui::notice("test car", "its model did not load in 60 s", kit::kDanger);
        return;
    }
    // Where we stand now (we may have walked while it loaded).
    at = entity_view::coords(me, FALSE);
    h = entity_view::heading(me);
    pos = vec(at.x - std::sin(h) * 4.0f, at.y + std::cos(h) * 4.0f, at.z);
    BOOL ok = spawnGameEntity(vimp::gamehost::SpawnKind::vehicle, model, pos, h, &v);
    if (!ok || !v.valid()) {
        logf("car command: spawnVehicle 0x%016llX refused", (unsigned long long)model);
        ui::notice("test car", "the game would not make it", kit::kDanger);
        return;
    }
    newcars::made(v);
    ENTITY::SET_ENTITY_AS_MISSION_ENTITY(v, TRUE, TRUE);
    openDoors(v, "car command");
    gta::invoke<void>(0x61E3F9C208A4F29Dull, me, v, -1);  // SET_PED_INTO_VEHICLE, driver
    logf("car command: 0x%016llX made in %llu ms, we drive it", (unsigned long long)model, (unsigned long long)(nowMs() - t0));
}

// CreateVehicle from a resource is made on the spawn worker's fiber. A resource
// owns its pending ticket and any ready result it hasn't taken yet. Delivered
// cars are unchanged: once a player sits in one it can be shared normally.
struct ScriptCar {
    int ticket = 0;
    uint64_t model = 0;
    Vector3 pos{};
    float heading = 0;
    int state = 0;  // CreatePed only: 1 made, -1 refused.
    Vehicle out{};
    bool ped = false;
};
std::deque<ScriptCar> g_scriptCars;
std::map<int, ScriptCar> g_scriptPedsDone;
scriptvehiclejobs::Registry<Vehicle> g_scriptVehicleJobs;
scriptpeds::Registry<Entity> g_scriptPeds;
int g_scriptCarTicket = 0;
int g_scriptCarMaking = 0;

int queueScriptCar(const std::string& res, uint64_t model, float x, float y, float z, float heading, bool ped) {
    if (g_scriptCars.size() > 8 || g_scriptCarTicket == INT_MAX) return 0;
    ScriptCar c;
    c.ticket = ++g_scriptCarTicket;
    c.model = model;
    c.pos = vec(x, y, z);
    c.heading = heading;
    c.ped = ped;
    if (!ped && !g_scriptVehicleJobs.ask(c.ticket, res)) return 0;
    g_scriptCars.push_back(c);
    return c.ticket;
}

int askScriptCar(const std::string& res, uint64_t model, float x, float y, float z, float heading) {
    return queueScriptCar(res, model, x, y, z, heading, false);
}

int scriptCarResult(const std::string& res, int ticket, Entity* out, bool consume) {
    switch (g_scriptVehicleJobs.poll(ticket, res, *out, consume)) {
    case scriptvehiclejobs::Poll::Pending: return 0;
    case scriptvehiclejobs::Poll::Ready: return 1;
    case scriptvehiclejobs::Poll::OtherResource: return -1;
    case scriptvehiclejobs::Poll::Missing: break;
    }
    // Peds use the same worker but retain their existing resource-owned lifetime.
    auto f = g_scriptPedsDone.find(ticket);
    if (f != g_scriptPedsDone.end()) {
        *out = f->second.out;
        int state = f->second.state;
        g_scriptPedsDone.erase(f);
        return state;
    }
    if (!g_scriptPeds.wanted(ticket)) return -1;
    if (ticket == g_scriptCarMaking) return 0;
    for (const auto& c : g_scriptCars)
        if (c.ped && c.ticket == ticket) return 0;
    return -1;
}

void deleteBody(Ped p);

int askScriptPed(const std::string& res, uint64_t model, float x, float y, float z, float heading) {
    g_scriptPeds.prune([](const Entity& e) { return entity_view::exists(e) != 0; });
    if (const char* why = g_scriptPeds.refused(res)) {
        logf("script ped: %s gets no more: %s", res.c_str(), why);
        return 0;
    }
    int t = queueScriptCar(res, model, x, y, z, scriptpeds::heading(heading), true);
    if (t <= 0) return 0;
    g_scriptPeds.ask(t, res);
    return t;
}

bool guardedPedModel(uint64_t model, bool& out) {
    __try {
        out = gta::invoke<BOOL>(0xF848F103C6D37271ull, model) != 0 &&  // IS_MODEL_VALID
              gta::invoke<BOOL>(0x292E82253C0F6216ull, model) != 0;    // IS_MODEL_A_PED
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool guardedSpawnPed(uint64_t model, Vector3 pos, float heading, Ped* out) {
    __try {
        return spawnGameEntity(vimp::gamehost::SpawnKind::ped, model, pos, heading, out) && out->valid();
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

void scriptPedMake(ScriptCar& c) {
    c.state = -1;
    if (!g_scriptPeds.wanted(c.ticket)) return;  // its resource stopped
    const uint64_t t0 = nowMs();
    bool pedModel = false;
    Ped p{};
    if (!guardedPedModel(c.model, pedModel) || !pedModel)
        logf("script ped %d: 0x%016llX is no ped model", c.ticket, (unsigned long long)c.model);
    else if (waitModel(c.model, "script ped", [] { return !g_scriptPeds.wanted(g_scriptCarMaking); })) {
        if (guardedSpawnPed(c.model, c.pos, c.heading, &p)) {
            ENTITY::SET_ENTITY_AS_MISSION_ENTITY(p, TRUE, TRUE);
            if (!g_scriptPeds.made(c.ticket, p)) {
                deleteBody(p);
                logf("script ped %d: made after its resource stopped; deleted", c.ticket);
                return;
            }
            ENTITY::SET_ENTITY_VISIBLE(p, TRUE);  // the game makes it unseen
            c.out = p;
            c.state = 1;
            logf("script ped %d: 0x%016llX made in %llu ms", c.ticket, (unsigned long long)c.model, (unsigned long long)(nowMs() - t0));
            return;
        }
        logf("script ped %d: spawnPed 0x%016llX refused", c.ticket, (unsigned long long)c.model);
    }
    g_scriptPeds.failed(c.ticket);
}

bool deleteScriptPed(Entity ped) {
    if (g_scriptPeds.slotOf(ped) < 0) return false;
    deleteBody(ped);
    return true;
}

void scriptPedsStopped(const std::string& res) {
    const std::vector<Entity> peds = g_scriptPeds.stop(res);
    for (const Entity& p : peds) deleteBody(p);
    if (!peds.empty()) logf("script peds: %zu of %s deleted with it", peds.size(), res.c_str());
}

// A ped far away is kept without some of its parts, and a task then closes the game (the ped guard, animsync.h).
bool scriptPedTakesOrders(Entity ped) {
    if (g_scriptPeds.slotOf(ped) < 0) return true;
    const char* why = "";
    if (pedOrdersOk(ped, &why)) return true;
    static int said = 0;
    if (said++ < 8) logf("script ped: a task for it left out (no %s part: simplified, far?)", why);
    return false;
}

// SetEntityHealth of a resource: on an animal nothing has hurt yet the game hangs for good (csync::healthSettable).
bool scriptTakesHealth(Entity e) {
    const uint32_t id = pedId(e);
    if (!id || (id & 0x3E0000) != 0x60000 || !csync::lookupsOk() || csync::healthSettable(e)) return true;
    static int said = 0;
    if (said++ < 8) logf("scripts: SetEntityHealth left out for an animal nothing has hurt yet: it would hang the game");
    return false;
}

// Only an exact unclaimed spawn result reaches here. Keep a car if a
// player took it in the meantime, or if its occupancy cannot be confirmed.
bool abandonedVehicleEmpty(Vehicle v) {
    __try {
        int passengers = gta::invoke<int>(0xEA19D1F9563AA0E3ull, v);  // GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS
        if (passengers < 0 || passengers > 32) return false;
        for (int seat = -1; seat < passengers; ++seat)
            if (pedInSeat(v, seat).valid()) return false;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

void deleteCar(Vehicle v);

void deleteAbandonedScriptVehicle(Vehicle v) {
    if (!v.valid() || !entity_view::exists(v)) return;
    for (const auto& [_, mv] : g_myVehicles)
        if (mv.veh == v) return;
    if (!abandonedVehicleEmpty(v)) return;
    deleteCar(v);
}

void deleteCar(Vehicle v) {
    ENTITY::SET_ENTITY_AS_MISSION_ENTITY(v, TRUE, TRUE);
    newcars::beforeDelete(v);
    Entity ref = v;
    gta::invoke<void>(0x73B58F071DF56F62ull, reinterpret_cast<Any>(&ref));  // DELETE_VEHICLE
    if (entity_view::exists(v)) {
        ref = v;
        ENTITY::DELETE_ENTITY(reinterpret_cast<Any>(&ref));
    }
}

void scriptVehicleJobsStopped(const std::string& res) {
    for (const auto& v : g_scriptVehicleJobs.stop(res)) deleteAbandonedScriptVehicle(v);
    g_scriptCars.erase(std::remove_if(g_scriptCars.begin(), g_scriptCars.end(), [](const ScriptCar& c) {
        return !c.ped && !g_scriptVehicleJobs.wanted(c.ticket);
    }), g_scriptCars.end());
}

void scriptCarStep() {
    for (const auto& v : g_scriptVehicleJobs.expireReady(nowMs())) deleteAbandonedScriptVehicle(v);
    if (g_scriptCars.empty() || (!g_scriptCars.front().ped && !newcars::room("a resource's car"))) return;
    ScriptCar c = g_scriptCars.front();
    g_scriptCars.pop_front();
    g_scriptCarMaking = c.ticket;
    uint64_t t0 = nowMs();
    if (c.ped) {
        scriptPedMake(c);
        g_scriptPedsDone[c.ticket] = c;
        while (g_scriptPedsDone.size() > 32) g_scriptPedsDone.erase(g_scriptPedsDone.begin());
    } else if (g_scriptVehicleJobs.wanted(c.ticket)) {
        if (!gta::invoke<BOOL>(0xD21824F5CAB09D98ull, c.model)) {  // IS_MODEL_A_VEHICLE
            logf("script car %d: 0x%016llX is no vehicle model", c.ticket, (unsigned long long)c.model);
            g_scriptVehicleJobs.failed(c.ticket);
        } else if (spawnGameEntity(vimp::gamehost::SpawnKind::vehicle, c.model, c.pos, c.heading, &c.out) && c.out.valid()) {
            newcars::made(c.out);
            if (g_scriptVehicleJobs.complete(c.ticket, c.out, nowMs())) {
                ENTITY::SET_ENTITY_AS_MISSION_ENTITY(c.out, TRUE, TRUE);
                logf("script car %d: 0x%016llX made in %llu ms", c.ticket, (unsigned long long)c.model, (unsigned long long)(nowMs() - t0));
            } else {
                // The game yielded while making it; a stop or reconnect took its ticket away.
                deleteAbandonedScriptVehicle(c.out);
                logf("script car %d: result discarded after its resource stopped", c.ticket);
            }
        } else {
            logf("script car %d: spawnVehicle 0x%016llX refused", c.ticket, (unsigned long long)c.model);
            g_scriptVehicleJobs.failed(c.ticket);
        }
    }
    g_scriptCarMaking = 0;
}

// ---- props: CreateObject from resources, and the map files of resources (mapper.h) -----------------------------
// spawnObject waits frames, as spawnVehicle does, so props are made on fibers of their own: a resource's
// CreateObject on spawnWorker's (in the order asked, the script waiting for its ticket), a map's on mapWorker's.
// Angles are radians for SET_ENTITY_ROTATION in this build (order 2), as IMZ Map Editor found; map files keep degrees.
constexpr uint64_t kCreateModelHideExcludingScriptObjects = 0x65554E822EC9F6F5ull;  // (pos, radius, model, bool)
constexpr uint64_t kRemoveModelHide = 0x8909DEC5C0C7567Aull;                         // (pos, radius, model, bool)

bool guardedModelValid(uint64_t model, bool& out) {
    __try {
        out = gta::invoke<BOOL>(0xF848F103C6D37271ull, model) != 0;  // IS_MODEL_VALID
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool guardedSpawnObject(uint64_t model, Vector3 pos, Object* out) {
    __try {
        return spawnGameEntity(vimp::gamehost::SpawnKind::object, model, pos, 0.0f, out) && out->valid();
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool guardedModelHide(uint64_t native, Vector3 pos, float radius, uint64_t model) {
    __try {
        if (native == kCreateModelHideExcludingScriptObjects) gta::invoke<void>(native, pos, radius, model, TRUE);
        else gta::invoke<void>(native, pos, radius, model, FALSE);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}

// How a prop is left once made: where it should be, turned, frozen or not, and kept until we delete it.
void settleProp(Object o, const mapper::Item& it) {
    constexpr float kRad = 3.14159265f / 180.0f;
    ENTITY::SET_ENTITY_AS_MISSION_ENTITY(o, TRUE, TRUE);
    ENTITY::SET_ENTITY_ROTATION(o, vec(it.rot[0] * kRad, it.rot[1] * kRad, it.rot[2] * kRad), 2, TRUE);
    // Object creation can lift the model by the depth of its bounds below its pivot.
    // Restore the exported origin before freezing adjoining pieces in place.
    if (it.exactPivot) ENTITY::SET_ENTITY_COORDS_NO_OFFSET(o, vec(it.pos[0], it.pos[1], it.pos[2]), FALSE, FALSE, FALSE, -1.0f);
    ENTITY::FREEZE_ENTITY_POSITION(o, it.frozen ? TRUE : FALSE);
    ENTITY::SET_ENTITY_COLLISION(o, it.collision ? TRUE : FALSE, it.collision ? TRUE : FALSE, FALSE);
    if (it.collision) ENTITY::SET_ENTITY_LOAD_COLLISION_FLAG(o, TRUE);
    ENTITY::SET_ENTITY_INVINCIBLE(o, it.invincible ? TRUE : FALSE);
    ENTITY::SET_ENTITY_CAN_BE_DAMAGED(o, it.invincible ? FALSE : TRUE);
    if (!it.visible) ENTITY::SET_ENTITY_VISIBLE(o, FALSE);
    if (it.lod > 0) ENTITY::SET_ENTITY_LOD_DIST(o, it.lod);
}

void deleteProp(Object o) {
    if (!o.valid() || !entity_view::exists(o)) return;
    ENTITY::SET_ENTITY_AS_MISSION_ENTITY(o, TRUE, TRUE);
    Entity ref = o;
    OBJECT::DELETE_OBJECT(reinterpret_cast<Any>(&ref));
    if (entity_view::exists(o)) {
        ref = o;
        ENTITY::DELETE_ENTITY(reinterpret_cast<Any>(&ref));
    }
}

// A model asked for and not in yet: 1 in, 0 still loading (asked again), -1 no such model or the natives failed.
int propModelState(uint64_t model) {
    bool valid = false, in = false;
    if (!guardedModelValid(model, valid)) return -1;
    if (!valid) return -1;
    if (!guardedHasModel(model, in)) return -1;
    if (in) return 1;
    guardedRequestModel(model);
    return 0;
}

struct ScriptProp {
    int ticket = 0;
    mapper::Item item;
    bool shared = false;  // the other players see it too (propsync.h)
    int state = 0;  // 0 asked, 1 made, -1 refused
    Object out{};
    uint64_t since = 0;
};
std::deque<ScriptProp> g_scriptProps;
std::map<int, ScriptProp> g_scriptPropsDone;
int g_scriptPropTicket = 0, g_scriptPropMaking = 0;

int askScriptProp(uint64_t model, float x, float y, float z, bool dynamic, bool shared) {
    if (g_scriptProps.size() > 32 || !model) return 0;
    ScriptProp p;
    p.ticket = ++g_scriptPropTicket;
    p.item.model = model;
    p.item.pos[0] = x;
    p.item.pos[1] = y;
    p.item.pos[2] = z;
    p.item.frozen = !dynamic;
    p.shared = shared;
    p.item.invincible = false;
    g_scriptProps.push_back(p);
    return p.ticket;
}

// A thrown projectile's stand-in (polishsync.h, C9 and C10): made as a script prop with no collision, frozen (it is
// put on its curve every frame) and invincible.
int askStandIn(uint64_t model, const float pos[3]) {
    if (g_scriptProps.size() > 32 || !model) return 0;
    ScriptProp p;
    p.ticket = ++g_scriptPropTicket;
    p.item.model = model;
    p.item.pos[0] = pos[0];
    p.item.pos[1] = pos[1];
    p.item.pos[2] = pos[2];
    p.item.frozen = true;
    p.item.collision = false;
    p.item.invincible = true;
    g_scriptProps.push_back(p);
    return p.ticket;
}

// The copy of a prop another player's script made (propsync.h, W13): frozen where its owner's game has it (rotation in
// radians), solid (not one that something holds: it is made where its holder stands), and nothing here breaks it.
std::vector<scripts::Env::Networked> networkedEntities();
int askSharedProp(uint64_t model, const float pos[3], const float rot[3], bool solid) {
    if (g_scriptProps.size() > 32 || !model) return 0;
    ScriptProp p;
    p.ticket = ++g_scriptPropTicket;
    p.item.model = model;
    for (int i = 0; i < 3; ++i) {
        p.item.pos[i] = pos[i];
        p.item.rot[i] = rot[i] * 180.0f / 3.14159265f;
    }
    p.item.frozen = true;
    p.item.collision = solid;
    p.item.invincible = true;
    g_scriptProps.push_back(p);
    return p.ticket;
}

int scriptPropResult(int ticket, Entity* out) {
    auto f = g_scriptPropsDone.find(ticket);
    if (f == g_scriptPropsDone.end()) {
        if (ticket == g_scriptPropMaking) return 0;
        for (auto& p : g_scriptProps)
            if (p.ticket == ticket) return 0;
        return -1;
    }
    *out = f->second.out;
    int st = f->second.state;
    g_scriptPropsDone.erase(f);
    return st;
}

#include "propsync.h"

void scriptPropStep() {
    if (g_scriptProps.empty()) return;
    ScriptProp p = g_scriptProps.front();
    g_scriptProps.pop_front();
    g_scriptPropMaking = p.ticket;
    const uint64_t t0 = nowMs();
    int m = propModelState(p.item.model);
    while (m == 0 && nowMs() - t0 < 10000) {
        vimp::gamehost::yield_script(0);
        m = propModelState(p.item.model);
    }
    if (m <= 0) {
        logf("script prop %d: model 0x%016llX %s", p.ticket, (unsigned long long)p.item.model, m < 0 ? "is no model" : "did not load in 10 s");
        p.state = -1;
    } else if (guardedSpawnObject(p.item.model, vec(p.item.pos[0], p.item.pos[1], p.item.pos[2]), &p.out)) {
        settleProp(p.out, p.item);
        p.state = 1;
        if (p.shared) propsync::made(p.out, p.item.model, p.ticket);
        logf("script prop %d: 0x%016llX made in %llu ms", p.ticket, (unsigned long long)p.item.model, (unsigned long long)(nowMs() - t0));
    } else {
        logf("script prop %d: spawnObject 0x%016llX refused", p.ticket, (unsigned long long)p.item.model);
        p.state = -1;
    }
    g_scriptPropsDone[p.ticket] = p;
    g_scriptPropMaking = 0;
    while (g_scriptPropsDone.size() > 64) g_scriptPropsDone.erase(g_scriptPropsDone.begin());
}

// The maps of resources: loaded when a resource starts (scripts.cpp), placed by distance on mapWorker's fiber.
mapper::Runtime g_maps;

struct MapGame {
    int create(const mapper::Item& it, mapper::Handle& h) {
        int m = propModelState(it.model);
        if (m <= 0) return m;
        Object o{};
        if (!guardedSpawnObject(it.model, vec(it.pos[0], it.pos[1], it.pos[2]), &o)) return -1;
        settleProp(o, it);
        h.a = o.a;
        h.b = o.b;
        return 1;
    }
    void remove(mapper::Handle& h) {
        Object o;
        o.a = h.a;
        o.b = h.b;
        deleteProp(o);
        h = {};
    }
    bool exists(const mapper::Handle& h) {
        Object o;
        o.a = h.a;
        o.b = h.b;
        return entity_view::exists(o) != 0;
    }
    void hide(const mapper::Hide& x) {
        guardedModelHide(kCreateModelHideExcludingScriptObjects, vec(x.pos[0], x.pos[1], x.pos[2]), x.radius, x.model);
    }
    void restore(const mapper::Hide& x) { guardedModelHide(kRemoveModelHide, vec(x.pos[0], x.pos[1], x.pos[2]), x.radius, x.model); }
};

bool loadMap(const std::string& res, const std::string& path, const std::string& text, std::string* why) {
    if (text.size() > mapper::kMaxFileBytes) {
        if (why) *why = "over " + std::to_string(mapper::kMaxFileBytes >> 20) + " MB";
        return false;
    }
    mapper::Map m = mapper::parse(path, text);
    const size_t items = m.items.size(), hides = m.hides.size(), vehicles = m.vehicles;
    const std::string err = m.error;
    if (!g_maps.load(res, path, std::move(m), why)) return false;
    logf("maps: %s/%s: %zu props, %zu hides%s%s%s", res.c_str(), path.c_str(), items, hides,
         vehicles ? (", " + std::to_string(vehicles) + " vehicles or people left out").c_str() : "", err.empty() ? "" : "; ",
         err.c_str());
    return true;
}

void mapWorker() {
    MapGame game;
    uint64_t said = 0;
    mapper::Counters last{};
    while (true) {
        if (g_maps.maps() || g_maps.live() || g_maps.waiting()) {
            Ped me = pedread::local_ped();
            if (me.valid()) {
                Vector3 at = entity_view::coords(me, FALSE);
                const float pos[3] = {at.x, at.y, at.z};
                g_maps.tick(game, pos);
            }
            const uint64_t now = nowMs();
            const auto& c = g_maps.count;
            if (now - said >= 60000 && (c.made != last.made || c.removed != last.removed || c.failed != last.failed)) {
                said = now;
                last = c;
                logf("maps: %zu maps, %zu props, %zu made now; %llu made, %llu removed, %llu refused, %llu displaced",
                     g_maps.maps(), g_maps.items(), g_maps.live(), (unsigned long long)c.made,
                     (unsigned long long)c.removed, (unsigned long long)c.failed, (unsigned long long)c.displaced);
            }
        }
        vimp::gamehost::yield_script(0);
    }
}

// ---- SetPlayerModel (scripts): the player's own body becomes another model -------------------------------
// GTA VI's SET_PLAYER_MODEL only queues a request that nothing in free roam applies, so the body cannot change
// model in place. What works, as Kerosene's model changer found and documents (ACDevkit/Kerosene, src/game.cpp,
// MIT; worked out in game 2026-12-02 on 1.0.2.1): make a ped of the model where the player stands, show it (a ped
// of the game's async create comes out invisible), move the player's control and camera into it with the unnamed
// native 0x0AB768C90340657C (int player, ped, bool fresh, bool, bool) -> bool, put it where the player was, and
// hide the body the player had. The story character's ped is never deleted: it is kept invisible, frozen, without
// collision and a mission entity (so the world sweep leaves it), under the player. A ped an earlier change made
// is deleted. On foot only: a player in a vehicle is refused.
constexpr uint64_t kChangePlayerPed = 0x0AB768C90340657Cull;
struct ModelAsk {
    int state = 0;        // 0 none, 1 asked, 2 being made
    uint64_t model = 0;
} g_modelAsk;
int g_modelLast = 0;      // 0 none asked yet, 2 the last one done, -1 the last one failed
Ped g_storyPed{};         // the body the game gave the player, hidden while they are in another
Ped g_modelPed{};         // the ped the last change made (the player's body now)
bool g_myModelStale = false;  // our appearance node: read the body's model again now, not at the next 5 s mark

int askPlayerModel(uint64_t model) {
    if (!model || g_modelAsk.state) return 0;
    g_modelAsk.model = model;
    g_modelAsk.state = 1;
    return 1;
}
int playerModelState() { return g_modelAsk.state ? 1 : g_modelLast; }

bool guardedChangePlayerPed(int player, Ped* ped) {
    __try {
        gta::invoke<uint64_t>(kChangePlayerPed, player, *ped, TRUE, FALSE, FALSE);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
void hideBody(Ped p, bool hide) {
    ENTITY::SET_ENTITY_VISIBLE(p, hide ? FALSE : TRUE);
    ENTITY::SET_ENTITY_COLLISION(p, hide ? FALSE : TRUE, hide ? FALSE : TRUE, FALSE);
    ENTITY::FREEZE_ENTITY_POSITION(p, hide ? TRUE : FALSE);
    ENTITY::SET_ENTITY_INVINCIBLE(p, hide ? TRUE : FALSE);
    PED::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS(p, hide ? TRUE : FALSE);  // no errand of its own while nobody is in it
}
// The first body after we came back to it: its own errand can start up to a second later than the clear (2026-12-26: one
// return of two walked 22 m by itself). Until then, a body that walks with nobody pushing the stick is told to stop.
uint64_t g_homeUntil = 0;
int g_homeStops = 0;
void homeStep(Ped me, uint64_t now) {
    if (!g_homeUntil) return;
    static uint64_t next = 0;
    if (now >= g_homeUntil) {
        if (g_homeStops) logf("player model: the first body set off by itself %d times: stopped", g_homeStops);
        g_homeUntil = 0;
        return;
    }
    if (now < next || !me.valid() || ENTITY::IS_ENTITY_DEAD(me)) return;
    next = now + 100;
    const float x = PAD::GET_CONTROL_NORMAL(0, static_cast<Hash>(joaatName("INPUT_MOVE_LR")));
    const float y = PAD::GET_CONTROL_NORMAL(0, static_cast<Hash>(joaatName("INPUT_MOVE_UD")));
    if (std::fabs(x) > 0.1f || std::fabs(y) > 0.1f) {
        g_homeUntil = now;  // its player walks it: no more of this
        return;
    }
    if (vimp::gamehost::entity_speed({me.a, me.b}) < 0.3f || pedread::read(me, pedread::State::in_any_vehicle)) return;
    ++g_homeStops;
    TASK::CLEAR_PED_TASKS_IMMEDIATELY(me, FALSE, FALSE);
    if (g_homeStops > 2) TASK::TASK_STAND_STILL(me, 500);  // it goes on after the clear alone
    next = now + 400;
}
void deleteBody(Ped p) {
    if (!p.valid() || !entity_view::exists(p)) return;
    ENTITY::SET_ENTITY_AS_MISSION_ENTITY(p, TRUE, TRUE);
    Entity ref = p;
    PED::DELETE_PED(reinterpret_cast<Any>(&ref));
    if (entity_view::exists(p)) {
        ref = p;
        ENTITY::DELETE_ENTITY(reinterpret_cast<Any>(&ref));
    }
}

// The game makes no person past some 150 of them, and a full street is there all the time: a player who changed their look
// was refused (Staging, 2026-12-26: 156 people). A player goes before the people of the street: the farthest `want` of
// those on foot go, others' and ours, and none is made for a while. 0: the street is not full, or nobody can go.
constexpr size_t kFullStreet = 130;
constexpr float kFreeFromM = 25.0f;
int freePeople(Ped me, int want, const char* what) {
    const size_t before = clearworld::peopleCount();
    if (before < kFullStreet || !me.valid()) return 0;
    const Vector3 at = entity_view::coords(me, FALSE);
    struct Far { float d; Remote* copy; Entity ref; };
    std::vector<Far> all;
    const auto add = [&](Entity ref, Remote* copy) {
        if (!ref.valid() || !entity_view::exists(ref) || pedread::read(ref, pedread::State::in_any_vehicle)) return;
        const Vector3 p = entity_view::coords(ref, FALSE);
        const float d = std::hypot(p.x - at.x, p.y - at.y);
        if (d >= kFreeFromM) all.push_back({d, copy, ref});
    };
    for (auto& [id, rm] : g_remotes)
        if (rm.kind == ENTITY_PED && rm.spawned) add(rm.ped, &rm);
    for (const Entity& ref : npcsync::minePeople()) add(ref, nullptr);
    std::sort(all.begin(), all.end(), [](const Far& a, const Far& b) { return a.d > b.d; });
    if (all.size() > static_cast<size_t>(want)) all.resize(want);
    const uint64_t now = nowMs();
    int others = 0;
    for (const Far& f : all) {
        if (f.copy) {
            ++others;
            deletePed(*f.copy);
            f.copy->nextSpawnTry = now + 10000;
        } else {
            clearworld::guardedDelete(f.ref, false);
        }
    }
    if (!all.empty()) g_peopleHoldUntil = now + 4000;
    logf("people: %zu in the game, no room for %s: the %zu farthest go (%d others', %zu ours; %.0f m and more away)", before, what,
         all.size(), others, all.size() - others, all.empty() ? 0.0f : all.back().d);
    return static_cast<int>(all.size());
}

// Called by the worker, on its fiber (it waits frames).
void playerModelStep() {
    if (g_modelAsk.state != 1) return;
    g_modelAsk.state = 2;
    const uint64_t k = g_modelAsk.model;
    auto end = [&](bool ok, const char* why) {
        logf("player model 0x%016llX: %s", (unsigned long long)k, why);
        g_modelLast = ok ? 2 : -1;
        g_modelAsk = ModelAsk{};
    };
    Ped cur = pedread::local_ped();
    if (!cur.valid() || !entity_view::exists(cur)) return end(false, "no body yet");
    if (modelOf(cur) == k) return end(true, "the body is that model already");
    if (pedread::read(cur, pedread::State::in_any_vehicle)) return end(false, "refused in a vehicle (on foot only)");
    if (ENTITY::IS_ENTITY_DEAD(cur)) return end(false, "refused while dead");
    // Back to the body the game gave: no new ped, control moves home and the copy goes.
    if (g_storyPed.valid() && entity_view::exists(g_storyPed) && !(cur == g_storyPed) && modelOf(g_storyPed) == k) {
        const Vector3 at = entity_view::coords(cur, FALSE);
        const float hd = entity_view::heading(cur);
        Ped home = g_storyPed;
        hideBody(home, false);
        ENTITY::SET_ENTITY_COORDS_NO_OFFSET(home, vec(at.x, at.y, at.z + 0.5f), FALSE, FALSE, FALSE, -1.0f);
        if (!guardedChangePlayerPed(::vimp::gamehost::ped::local_player_index(), &home)) {
            hideBody(home, true);
            return end(false, "the control native failed (guarded)");
        }
        bool back = false;
        for (int i = 0; i < 30 && !back; ++i) {
            back = pedread::local_ped() == home;
            if (!back) vimp::gamehost::yield_script(50);
        }
        if (!back) {
            hideBody(home, true);
            return end(false, "control did not move back to the first body");
        }
        deleteBody(cur);
        g_modelPed = Ped{};
        g_storyPed = Ped{};
        // While hidden it was one more ped of the game's, with an errand of its own: it walked 25 m off with us in it.
        TASK::CLEAR_PED_TASKS_IMMEDIATELY(home, FALSE, FALSE);
        ENTITY::SET_ENTITY_COORDS_NO_OFFSET(home, at, FALSE, FALSE, FALSE, -1.0f);
        ENTITY::SET_ENTITY_HEADING(home, hd);
        g_homeStops = 0;
        g_homeUntil = nowMs() + 15000;
        g_myModelStale = true;
        return end(true, "back in the first body");
    }
    if (!waitModel(k, "player model")) return end(false, "the model did not load");
    const Vector3 pos = entity_view::coords(cur, FALSE);
    const float heading = entity_view::heading(cur);
    const int hp = ENTITY::GET_ENTITY_HEALTH(cur);
    Ped np{};
    // A little above, so it is not made inside our capsule; placed exactly once control has moved.
    BOOL made = spawnGameEntity(vimp::gamehost::SpawnKind::ped, k, vec(pos.x, pos.y, pos.z + 0.5f), heading, &np);
    for (int i = 0; i < 4 && (!made || !np.valid() || !entity_view::exists(np)); ++i) {
        if (!freePeople(pedread::local_ped(), kPeopleFreed, "our new body")) break;
        for (int w = 0; w < 5; ++w) vimp::gamehost::yield_script(100);
        np = Ped{};
        made = spawnGameEntity(vimp::gamehost::SpawnKind::ped, k, vec(pos.x, pos.y, pos.z + 0.5f), heading, &np);
    }
    if (!made || !np.valid() || !entity_view::exists(np)) return end(false, "the game would not make a ped of it");
    ENTITY::SET_ENTITY_VISIBLE(np, TRUE);
    ENTITY::SET_ENTITY_AS_MISSION_ENTITY(np, TRUE, TRUE);
    if (!guardedChangePlayerPed(::vimp::gamehost::ped::local_player_index(), &np)) {
        deleteBody(np);
        return end(false, "the control native failed (guarded): this game build may not have it at that number");
    }
    bool moved = false;
    for (int i = 0; i < 30 && !moved; ++i) {
        moved = pedread::local_ped() == np;
        if (!moved) vimp::gamehost::yield_script(50);
    }
    if (!moved) {
        deleteBody(np);
        return end(false, "control did not move to the new ped");
    }
    // The body we left: a copy an earlier change made goes; the game's own is kept, hidden.
    if (g_modelPed.valid() && cur == g_modelPed) {
        deleteBody(cur);
    } else {
        if (!g_storyPed.valid() || !entity_view::exists(g_storyPed)) g_storyPed = cur;
        ENTITY::SET_ENTITY_AS_MISSION_ENTITY(cur, TRUE, TRUE);
        hideBody(cur, true);
    }
    g_modelPed = np;
    ENTITY::SET_ENTITY_COORDS_NO_OFFSET(np, pos, FALSE, FALSE, FALSE, -1.0f);
    ENTITY::SET_ENTITY_HEADING(np, heading);
    ENTITY::SET_ENTITY_VISIBLE(np, TRUE);
    if (hp > 0) {
        const int full = ENTITY::GET_ENTITY_MAX_HEALTH(np, FALSE);
        ENTITY::SET_ENTITY_HEALTH(np, hp > full ? hp : full, Entity{}, FALSE, FALSE);
    }
    g_myModelStale = true;
    end(true, "done: control is in the new ped, the first body is kept hidden");
}

// Every pass: the hidden first body stays under the player (so the game never parks it somewhere of its own), and
// is shown again if control came back to it some other way (a respawn, the game's own switch).
void playerModelKeep(Ped me, uint64_t now) {
    homeStep(me, now);
    static uint64_t next = 0;
    if (!g_storyPed.valid() || g_modelAsk.state == 2) return;
    if (me == g_storyPed) {
        hideBody(g_storyPed, false);
        logf("player model: control is back in the first body (not by SetPlayerModel): shown again");
        if (g_modelPed.valid() && !(g_modelPed == me)) deleteBody(g_modelPed);
        g_modelPed = Ped{};
        g_storyPed = Ped{};
        g_myModelStale = true;
        return;
    }
    if (now < next) return;
    next = now + 2000;
    if (!entity_view::exists(g_storyPed)) {
        logf("player model: the hidden first body is gone (the game dropped it)");
        g_storyPed = Ped{};
        return;
    }
    const Vector3 c = entity_view::coords(me, FALSE);
    ENTITY::SET_ENTITY_COORDS_NO_OFFSET(g_storyPed, vec(c.x, c.y, c.z - 25.f), TRUE, TRUE, FALSE, -1.0f);
    if (ENTITY::IS_ENTITY_VISIBLE(g_storyPed)) hideBody(g_storyPed, true);
}

// The script fiber that waits frames for the game: the autotest's car, the scripts' cars and peds, and the player's own
// model (playerModelStep). The remotes' copies have their own (spawnFiber).
void spawnWorker() {
    while (true) {
        if (g_carAsk && g_carMe.valid()) carStep(g_carMe);
        scriptCarStep();
        scriptPropStep();
        playerModelStep();
        vimp::gamehost::yield_script(0);
    }
}

// ---- ents: what this game makes of the others' entities ---------------------------------------------------
// "ents" (or "/ents") in the chat: one line per remote player and car in the chat and the log, and marks in the
// world over each (its id, kind and state, where its pose says it is, drawn even when the game draws nothing
// there); "ents" again hides the marks. The F11 panel (debug=1) shows the same state per row.
bool g_entsShown = false;
uint64_t g_entsAsk = 0;

bool entsCommand(const std::string& line) {
    if (line != "ents" && line != "/ents") return false;
    g_entsAsk = 1;
    return true;
}

std::string entityLine(uint16_t id, Remote& rm, const Vector3& mine, uint64_t now) {
    Pose p;
    bool have = poseAt(rm, renderTime(rm, now), p);
    char b[256];
    float dist = -1, agl = -100;
    if (have) dist = std::sqrt((p.pos[0] - mine.x) * (p.pos[0] - mine.x) + (p.pos[1] - mine.y) * (p.pos[1] - mine.y) +
                               (p.pos[2] - mine.z) * (p.pos[2] - mine.z));
    if (rm.spawned && entity_view::exists(rm.ped)) agl = ENTITY::GET_ENTITY_HEIGHT_ABOVE_GROUND(rm.ped, FALSE);
    long long age = rm.lastData ? static_cast<long long>(now - rm.lastData) : -1;
    if (rm.kind == ENTITY_VEHICLE)
        snprintf(b, sizeof b, "#%u car of #%u, model %llX: %s | %.0f m | off %.1f m | %s | data %lld ms ago | %s", id, rm.owner,
                 (unsigned long long)rm.model, rm.state.c_str(), dist, rm.lastErr,
                 agl > -50 ? (std::to_string(static_cast<int>(agl * 100)) + " cm above ground").c_str() : "-", age,
                 vehInfoText(id).c_str());
    else
        snprintf(b, sizeof b, "#%u %s: %s%s | %.0f m | off %.1f m | data %lld ms ago", id, rm.name.c_str(), rm.state.c_str(),
                 rm.vehNet ? (" | in car #" + std::to_string(rm.vehNet) + " seat " + std::to_string(rm.seat)).c_str() : "", dist,
                 rm.lastErr, age);
    return b;
}

std::string announceLine(Ped me) {
    if (!pedread::read(me, pedread::State::in_any_vehicle)) return "me #" + std::to_string(g_myId) + ": on foot";
    Vehicle v = gta::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE);  // GET_VEHICLE_PED_IS_USING
    for (auto& [local, mv] : g_myVehicles)
        if (mv.veh == v) {
            char b[320];
            snprintf(b, sizeof b, "me #%d: in my car %s, model %llX%s | %s", g_myId,
                     mv.net ? ("#" + std::to_string(mv.net) + " (announced)").c_str() : "(no id from the server yet)",
                     (unsigned long long)mv.model, mv.handed ? ", handed to us" : "", mv.net ? vehInfoText(mv.net).c_str() : "-");
            return b;
        }
    return "me #" + std::to_string(g_myId) + ": in a car not announced (not ours yet)";
}

void entsStep(Ped me, uint64_t now) {
    if (!me.valid()) return;
    Vector3 mine = entity_view::coords(me, FALSE);
    if (g_entsAsk) {
        g_entsAsk = 0;
        g_entsShown = !g_entsShown;
        std::vector<std::string> lines{announceLine(me)};
        for (auto& [local, mv] : g_myVehicles)
            if (mv.net)
                lines.push_back("my car #" + std::to_string(mv.net) + (mv.handed ? " (handed to us)" : "") + ": " +
                                vehInfoText(mv.net) + (g_srvVehicles ? "" : " | this server keeps owners fixed"));
        for (auto& [id, rm] : g_remotes)
            if (id != kMirrorId) lines.push_back(entityLine(id, rm, mine, now));
        if (lines.size() == 1) lines.push_back("no remote players or cars");
        for (auto& l : lines) {
            logf("ents: %s", l.c_str());
            kit::chatNote("ents", l, kit::kSun);
        }
        kit::chatNote("ents", g_entsShown ? "marks over remote players and cars on (ents again: off)" : "marks off", kit::kSun);
    }
    if (!g_entsShown) return;
    for (auto& [id, rm] : g_remotes) {
        if (id == kMirrorId) continue;
        Pose p;
        if (!poseAt(rm, renderTime(rm, now), p)) continue;
        float sx, sy;
        bool car = rm.kind == ENTITY_VEHICLE;
        char b[96];
        snprintf(b, sizeof b, "%s #%u: %s", car ? "CAR" : rm.name.c_str(), id, rm.state.c_str());
        uint32_t col = rm.state == "made" ? 0x80FF80FFu : rm.state.rfind("hidden", 0) == 0 || rm.state.rfind("failed", 0) == 0 ? 0xFF8080FFu : 0xFFFF40FFu;
        if (worldToScreen(vec(p.pos[0], p.pos[1], p.pos[2] + (car ? 1.6f : 1.2f)), sx, sy)) ::vimp::gamehost::GameRenderer::text(b, sx, sy, 0.02f, col, 1);
        if (worldToScreen(vec(p.pos[0], p.pos[1], p.pos[2]), sx, sy)) ::vimp::gamehost::GameRenderer::text("+", sx, sy, 0.03f, col, 1);
    }
}

// ---- the log, once a second: us, each remote, the network; and pauses of our own thread ---------------------
// "me:" what we send (where, how fast, gait, car and seat); "ent N:" each remote player (cars: "car N:" in
// driveVehicle): off its pose, height above our ground, the speed it was sent at and the one we show, its gait,
// frames past its newest pose (the buffer ran dry), how old its newest data is; "net:" datagrams each way, the
// reliable lane, ping and clock. Quiet ones (still, near, nothing missing) every 10 s instead.
uint64_t g_diagLast = 0, g_meLast = 0;
float g_mePrev[3] = {};

// "moving: 1.20 m behind, 0.30 m beside, placed 2, rate 1.35": where a moving copy is against its pose this second.
std::string moveText(const Remote& rm) {
    const Remote::MoveStats& m = rm.diagMove;
    if (!m.n) return "";
    char b[640];
    // rp-sync-v2: straight = go-straight orders given / kept running / given again because the last one stopped moving
    // the copy (since the start); snaps = placings because a gap lasted.
    std::snprintf(b, sizeof b, " | moving: %.2f m behind, %.2f m beside, placed %d, caught up %d frames, rate %.2f, orders %d (%d held back, %d as it went slow), pace %.2f"
                  " | straight %d given %d kept %d dead, snaps %d | renew first/3s/turn/near/off/dead/gait %d/%d/%d/%d/%d/%d/%d, forgot stop/place/stand %d/%d/%d",
                  m.behindSum / m.n, m.besideSum / m.n, m.places, m.caught, m.rateN ? m.rateSum / m.rateN : 0.0, m.orders, m.held, m.slowOrders,
                  m.blendN ? m.blendSum / m.blendN : 0.0,
                  rm.psGiven, rm.psKept, rm.psDead, rm.follow.snaps, rm.psWhy[0], rm.psWhy[1], rm.psWhy[2], rm.psWhy[3], rm.psWhy[4],
                  rm.psWhy[5], rm.psWhy[6], rm.psReset[0], rm.psReset[1], rm.psReset[2]);
    return b;
}

// sync_log: every 10 s, per remote player, what its stream did and how it was drawn: poses a second and the sender's
// interval, gaps that lost poses, how late its newest poses came (the adaptive delay's input) and how far behind it
// was drawn, frames past its newest pose, events that came after their moment was drawn (held back on the reliable
// lane, or a delay too short for them) and MOTION nodes (how long before their moment they came). The people someone
// shares (npc_sync) in one line. A copy that shakes, lags or plays a jump late says here whether it is the network.
void syncLine(uint64_t now) {
    static uint64_t last = 0;
    if (!last) last = now;
    if (!g_cfg.syncLog || now - last < 10000) return;
    double secs = (now - last) / 1000.0;
    last = now;
    struct Agg { int n = 0, poses = 0, gaps = 0, gapMax = 0, frames = 0, starved = 0, interval = 0; } people;
    for (auto& [id, rm] : g_remotes) {
        if (id == kMirrorId || rm.localClock || rm.kind == ENTITY_VEHICLE || rm.stale) continue;
        Remote::NetStats& s = rm.net;
        if (rm.kind == ENTITY_PED) {
            ++people.n;
            people.poses += s.poses;
            people.gaps += s.gaps;
            people.gapMax = std::max(people.gapMax, s.gapMax);
            people.frames += s.frames;
            people.starved += s.starved;
            people.interval += rm.interval.ms;
            s = Remote::NetStats{};
            continue;
        }
        auto f = g_lateness.find(rm.owner);
        int32_t p50 = f != g_lateness.end() ? f->second.pct(0.5f) : INT32_MIN;
        int32_t p90 = f != g_lateness.end() ? f->second.pct(0.9f) : INT32_MIN;
        char late[48] = "late -";
        int intervalUsed = senderIntervalMs(rm);
        if (p50 != INT32_MIN) std::snprintf(late, sizeof late, "late p50 %d p90 %d ms", p50, p90);
        logf("sync: player %u (%s): %.1f poses/s every %d ms, %d gaps lost poses (longest %d ms) | %s, drawn %d-%d ms "
             "behind (its interval taken as %d ms), %d%% of frames past its newest pose | events %d, %d came after their moment "
             "(avg %.0f, max %d ms), %d dropped | motion %d, came %.0f ms before their moment",
             id, rm.name.c_str(), s.poses / secs, rm.interval.ms, s.gaps, s.gapMax, late, s.frames ? s.behindMin : 0,
             s.behindMax, intervalUsed, s.frames ? s.starved * 100 / s.frames : 0, s.events, s.eventsLate,
             s.eventsLate ? s.eventLateSum / s.eventsLate : 0.0, s.eventLateMax, s.eventsDropped, s.motions,
             s.motions ? s.motionEarlySum / s.motions : 0.0);
        s = Remote::NetStats{};
    }
    if (people.n)
        logf("sync: %d shared people: %.1f poses/s each, every %d ms on average, %d gaps lost poses (longest %d ms), %d%% of "
             "frames past their newest pose", people.n, people.poses / secs / people.n, people.interval / people.n, people.gaps,
             people.gapMax, people.frames ? people.starved * 100 / people.frames : 0);
}

void diagFrame(Ped me, uint64_t now) {
    for (auto& [id, rm] : g_remotes) {
        if (id == kMirrorId || !rm.spawned || rm.samples.empty()) continue;
        ++rm.diagFrames;
        rm.diagErrSum += rm.lastErr;
        if (rm.lastErr > rm.diagErrMax) rm.diagErrMax = rm.lastErr;
        bool past = tdiff(renderTime(rm, now), rm.samples.back().first) > 0;
        if (past) ++rm.starved;
        if (!rm.localClock) {
            Remote::NetStats& ns = rm.net;
            ++ns.frames;
            if (past) ++ns.starved;
            int behind = tdiff(sharedNow(now), renderTime(rm, now));
            if (behind < ns.behindMin) ns.behindMin = behind;
            if (behind > ns.behindMax) ns.behindMax = behind;
        }
    }
    syncLine(now);
    if (now - g_diagLast < 1000) return;
    float dt = g_diagLast ? (now - g_diagLast) / 1000.f : 1.f;
    g_diagLast = now;
    bool tenth = now - g_meLast >= 10000;
    if (me.valid()) {
        Vector3 at = entity_view::coords(me, FALSE);
        float vx = (at.x - g_mePrev[0]) / dt, vy = (at.y - g_mePrev[1]) / dt, sp = std::sqrt(vx * vx + vy * vy);
        bool inCar = pedread::read(me, pedread::State::in_any_vehicle);
        if (sp > 0.3f || inCar || tenth)
            logf("me: at %.1f %.1f %.1f, %.1f m/s, %s | %s", at.x, at.y, at.z, sp > 200 ? 0.f : sp, flagText(g_lastLocalFlags).c_str(),
                 announceLine(me).c_str());
        g_mePrev[0] = at.x, g_mePrev[1] = at.y, g_mePrev[2] = at.z;
    }
    for (auto& [id, rm] : g_remotes) {
        if (id == kMirrorId || rm.kind == ENTITY_VEHICLE || rm.kind == ENTITY_PED) continue;  // people: "npcs:" each minute
        Pose p;
        bool have = poseAt(rm, renderTime(rm, now), p);
        float shown = -1, agl = -1;
        if (rm.spawned && entity_view::exists(rm.ped)) {
            Vector3 c = entity_view::coords(rm.ped, FALSE);
            if (rm.diagLast) shown = std::sqrt((c.x - rm.diagPrev[0]) * (c.x - rm.diagPrev[0]) + (c.y - rm.diagPrev[1]) * (c.y - rm.diagPrev[1])) / dt;
            rm.diagPrev[0] = c.x, rm.diagPrev[1] = c.y, rm.diagPrev[2] = c.z;
            rm.diagLast = now;
            agl = ENTITY::GET_ENTITY_HEIGHT_ABOVE_GROUND(rm.ped, FALSE);
        }
        float sent = have ? std::sqrt(p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1]) : 0;
        bool busy = sent > 0.3f || rm.diagErrMax > 0.5 || rm.starved || !rm.spawned || rm.vehNet;
        if (busy || tenth)
            logf("ent %u (%s): %s | off %.2f m (max %.2f), %.2f m above our ground | sent %.1f m/s %s, shown %.1f m/s | "
                 "%d of %d frames past its newest pose | newest data %lld ms old, drawn %d ms behind%s%s",
                 id, rm.name.c_str(), rm.state.c_str(), rm.diagFrames ? rm.diagErrSum / rm.diagFrames : 0.0, rm.diagErrMax, agl, sent,
                 have ? flagText(p.flags).c_str() : "-", shown > 200 ? 0.f : shown, rm.starved, rm.diagFrames,
                 rm.lastData ? (long long)(now - rm.lastData) : -1LL,
                 rm.localClock ? g_cfg.mirrorDelayMs : static_cast<int>(tdiff(sharedNow(now), renderTime(rm, now))),
                 rm.vehNet ? (", in car #" + std::to_string(rm.vehNet) + " seat " + std::to_string(rm.seat)).c_str() : "",
                 moveText(rm).c_str());
        rm.diagMove = Remote::MoveStats{};
        rm.diagFrames = rm.starved = 0;
        rm.diagErrSum = rm.diagErrMax = 0;
    }
    if (g_myId >= 0) {
        const uint32_t resent = g_relSend.resentSince();
        if (g_net.got || g_net.sent)
            logf("net: sent %u (%llu B), got %u (%llu B) | reliable: %zu waiting, %u sent again, resend after %llu ms; in: held back "
                 "%u times (avg %llu, max %llu ms)%s | ping %d ms | clock %s %lld ms",
                 g_net.sent, (unsigned long long)g_net.sentBytes, g_net.got, (unsigned long long)g_net.gotBytes,
                 g_relSend.pending.size(), resent, (unsigned long long)g_relSend.resendAfter(), g_relRecv.stalls,
                 (unsigned long long)(g_relRecv.stalls ? g_relRecv.stallMsSum / g_relRecv.stalls : 0),
                 (unsigned long long)g_relRecv.stallMsMax, g_relRecv.heldSince ? ", one waiting now" : "", g_clock.rttMs,
                 g_clock.have ? "offset" : "not synced", (long long)g_clock.offset);
        g_net = {};
        g_relRecv.stalls = 0;
        g_relRecv.stallMsSum = g_relRecv.stallMsMax = 0;
    }
    if (tenth) g_meLast = now;
}

// "mark <text>" in the chat: a line in the log with the time and where we are, for "the car floats" said at the
// moment it is seen.
std::string g_markAsk;
bool markCommand(const std::string& line) {
    if (line.rfind("mark", 0) != 0 && line.rfind("/mark", 0) != 0) return false;
    size_t at = line[0] == '/' ? 5 : 4;
    if (line.size() > at && line[at] != ' ') return false;
    g_markAsk = line.size() > at + 1 ? line.substr(at + 1) : "(no text)";
    return true;
}
void markStep(Ped me) {
    if (g_markAsk.empty()) return;
    Vector3 at = me.valid() ? entity_view::coords(me, FALSE) : vec(0, 0, 0);
    logf("MARK: %s | at %.1f %.1f %.1f | %zu remotes", g_markAsk.c_str(), at.x, at.y, at.z, g_remotes.size());
    kit::chatNote("mark", "noted in " + g_logName + ": " + g_markAsk, kit::kSun);
    g_markAsk.clear();
}

#include "gamescripts.h"

// ---- the chat's commands (chatcmd.h says which and how; here they act, on the script thread) -----------------------
// /help, /clear, /players, /id, /pos, /time, /kill, /ping, /fps run here. A server command (its info.json lists
// them) goes to the server, even with the name of one of ours; with a server that lists none (an older one) every
// other /command goes to it, as before.
namespace chatcmds {

void note(const std::string& tag, const std::string& s, uint32_t c = kit::kAqua) {
    logf("chat: [%s] %s", tag.c_str(), s.c_str());
    kit::chatNote(tag, s, c);
}

std::string joinNames(const std::vector<std::string>& v) {
    std::string s;
    for (const std::string& n : v) s += (s.empty() ? "/" : "  /") + n;
    return s;
}

void help(const std::string& line, const chatcmd::ServerChat& srv) {
    std::vector<std::string> a = chatcmd::args(line);
    if (!a.empty()) {
        std::string w = chatcmd::lower(a[0]);
        if (!w.empty() && w[0] == '/') w.erase(0, 1);
        const chatcmd::Spec* s = chatcmd::find(w);
        bool server = chatcmd::has(srv.commands, w);
        if (!s && !server) { note("help", "no command /" + w + " here: /help lists them", kit::kWarn); return; }
        std::string use = "/" + w + (s && s->args[0] ? std::string(" ") + s->args : "");
        note("help", use + " · " + (s ? s->what : "a command of the server") + (server ? " (the server's)" : ""));
        return;
    }
    std::vector<std::string> ours, tests, theirs;
    for (const chatcmd::Spec& s : chatcmd::specs()) {
        if (s.where == chatcmd::LOCAL && !chatcmd::has(srv.commands, s.name)) ours.push_back(s.name);
        if (s.where == chatcmd::DEBUG) tests.push_back(s.name);
    }
    note("help", "Yours: " + joinNames(ours));
    if (srv.listed) note("help", srv.commands.empty() ? "This server has no commands of its own." : "Server: " + joinNames(srv.commands), kit::kSunset);
    else note("help", "This server does not list its commands (an older one): /passive /pvp /team if it has them.", kit::kSunset);
    note("help", "F8: the console (debug, resmon, the test commands" + std::string(tests.empty() ? "" : ": " + joinNames(tests)) + ")", kit::kMist);
    note("help", "/help <command>: how to use it. Tab completes, Up/Down: lines sent, Shift selects, Ctrl+C/X/V/A, "
                 "PgUp/PgDn scroll, Ctrl+Up/Down pick a line to copy.");
    ui::g_srvChatAt = nowMs();
    ui::askServerVersion(false);  // the server's commands again, for the next /help (a resource may have added one)
}

// Every player we know: the server's list, and the ones in range (with an older server, those only).
std::map<uint16_t, std::string> players() {
    std::map<uint16_t, std::string> all = ui::g_roster;
    for (auto& [id, rm] : g_remotes)
        if (rm.kind == ENTITY_PLAYER && id != kMirrorId && !rm.name.empty()) all[id] = rm.name;
    if (g_myId >= 0) all[static_cast<uint16_t>(g_myId)] = g_cfg.name;
    return all;
}

// Where a player is, if we know (in range: its copy, else its last pose).
bool playerPos(uint16_t id, Vector3& at, uint64_t now) {
    auto it = g_remotes.find(id);
    if (it == g_remotes.end()) return false;
    Remote& rm = it->second;
    if (rm.spawned && entity_view::exists(rm.ped)) { at = entity_view::coords(rm.ped, FALSE); return true; }
    Pose p;
    if (!poseAt(rm, renderTime(rm, now), p)) return false;
    at = vec(p.pos[0], p.pos[1], p.pos[2]);
    return true;
}

float distTo(Ped me, const Vector3& at) {
    Vector3 m = entity_view::coords(me, FALSE);
    float dx = at.x - m.x, dy = at.y - m.y, dz = at.z - m.z;
    return std::sqrt(dx * dx + dy * dy + dz * dz);
}

void playersList(Ped me, uint64_t now) {
    std::map<uint16_t, std::string> all = players();
    std::vector<std::string> parts;
    for (auto& [id, name] : all) {
        std::string s = "#" + std::to_string(id) + " " + name;
        Vector3 at;
        if (static_cast<int>(id) == g_myId) s += " (you)";
        else if (me.valid() && playerPos(id, at, now)) s += " " + kit::metres(distTo(me, at));
        else s += " (far)";
        parts.push_back(s);
    }
    note("players", std::to_string(all.size()) + (all.size() == 1 ? " player" : " players") + " in the server" +
                        (ui::g_rosterOn ? "" : " (in range: this server does not send its list)"));
    for (size_t i = 0; i < parts.size(); i += 6) {
        std::string l;
        for (size_t j = i; j < parts.size() && j < i + 6; ++j) l += (l.empty() ? "" : " · ") + parts[j];
        note("players", l, kit::kMist);
    }
}

// /time: set, then checked a moment later (the game, or a script of its own, may keep its clock).
struct TimeAsk { bool on = false; int h = 0, m = 0; uint64_t at = 0; } g_time;

void timeCmd(const std::string& line, uint64_t now) {
    int h = CLOCK::GET_CLOCK_HOURS(), m = CLOCK::GET_CLOCK_MINUTES();
    std::vector<std::string> a = chatcmd::args(line);
    char b[96];
    if (a.empty()) {
        snprintf(b, sizeof b, "%02d:%02d in your game%s", h, m,
                 wsync::timeIsServers() ? " (the server's time)" : " (/time 14:30, day or night sets it, only for you)");
        note("time", b);
        return;
    }
    int nh, nm;
    if (!chatcmd::clock(a[0], nh, nm)) { note("time", "/time <hh[:mm]> or day, night, dawn, dusk", kit::kWarn); return; }
    if (wsync::timeIsServers()) { note("time", "this server sets the time for everyone", kit::kWarn); return; }
    CLOCK::SET_CLOCK_TIME(nh, nm, 0, FALSE);
    g_time = {true, nh, nm, now + 500};
    snprintf(b, sizeof b, "%02d:%02d -> %02d:%02d, only in your game", h, m, nh, nm);
    note("time", b);
}

void timeStep(uint64_t now) {
    if (!g_time.on || now < g_time.at) return;
    g_time.on = false;
    int h = CLOCK::GET_CLOCK_HOURS(), m = CLOCK::GET_CLOCK_MINUTES();
    int diff = std::abs((h * 60 + m) - (g_time.h * 60 + g_time.m));
    logf("time: asked %02d:%02d, the clock says %02d:%02d", g_time.h, g_time.m, h, m);
    if (diff > 30 && diff < 24 * 60 - 30) note("time", "the game kept its own clock (" + std::to_string(h) + ":" + (m < 10 ? "0" : "") + std::to_string(m) + ")", kit::kWarn);
}

// Runs one of ours; false: not ours (it goes to the server).
bool run(const std::string& w, const std::string& line, const chatcmd::ServerChat& srv, uint64_t now) {
    Ped me = pedread::local_ped();
    char b[160];
    if (w == "help") help(line, srv);
    else if (w == "clear") kit::g_chat.clear();
    else if (w == "players") playersList(me, now);
    else if (w == "id") note("id", "you are #" + std::to_string(g_myId) + " " + g_cfg.name + " on " + g_cfg.server);
    else if (w == "pos") {
        if (!me.valid()) { note("pos", "no character of yours yet", kit::kWarn); return true; }
        Vector3 at = entity_view::coords(me, FALSE);
        float deg = entity_view::heading(me) * 57.29578f;  // radians in this build
        deg = std::fmod(std::fmod(deg, 360.0f) + 360.0f, 360.0f);
        char xyz[64];
        snprintf(xyz, sizeof xyz, "%.1f %.1f %.1f", at.x, at.y, at.z);
        bool copied = ui::setClipboard(xyz);
        snprintf(b, sizeof b, "%s · heading %.0f%s", xyz, deg, copied ? " (copied)" : "");
        note("pos", b);
    } else if (w == "time") timeCmd(line, now);
    else if (w == "kill") {
        if (!me.valid() || ENTITY::IS_ENTITY_DEAD(me)) { note("kill", "nothing to do", kit::kWarn); return true; }
        ENTITY::SET_ENTITY_HEALTH(me, 0, Entity{}, TRUE, TRUE);
        note("kill", "down", kit::kDanger);
    } else if (w == "ping") {
        snprintf(b, sizeof b, "%d ms to %s%s", g_clock.rttMs, g_cfg.server.c_str(), g_clock.have ? "" : " (not measured yet)");
        note("ping", b, kit::pingColour(g_clock.rttMs));
    } else if (w == "fps") {
        ui::g_fpsShown = !ui::g_fpsShown;
        snprintf(b, sizeof b, "%d frames a second (%.1f ms each) · counter %s", ui::g_fps, ui::g_fps ? 1000.0 / ui::g_fps : 0.0,
                 ui::g_fpsShown ? "on, top centre (/fps again: off)" : "off");
        note("fps", b);
    } else return false;
    return true;
}

// A line that starts with "/": true when it was dealt with here (run, or held back as unknown).
bool line(const std::string& l, uint64_t now) {
    std::string w = chatcmd::word(l);
    if (w.empty()) return false;
    chatcmd::ServerChat srv = ui::serverChat();
    if (w == "me" && chatcmd::meAction(l).empty()) { note("me", "/me <what you do>: * " + g_cfg.name + " waves", kit::kWarn); return true; }
    // The test commands moved to the F8 console: say so, rather than "no such command".
    if (const chatcmd::Spec* t = chatcmd::find(w); t && t->where == chatcmd::DEBUG && !chatcmd::has(srv.commands, w)) {
        note("chat", "/" + w + " is in the F8 console now (with debug on: debug 1 there)", kit::kWarn);
        return true;
    }
    if (w == "help") {  // ours always; the server's too when it has one
        help(l, srv);
        return !chatcmd::has(srv.commands, "help");
    }
    const chatcmd::Route r = chatcmd::route(w, srv);
    // A command a client script registered (RegisterCommand): run here, as FiveM's chat does, before the server's.
    if (r != chatcmd::RUN_HERE && scripts::command(l)) return true;
    switch (r) {
    case chatcmd::RUN_HERE: return run(w, l, srv, now);
    case chatcmd::TO_SERVER: return false;
    case chatcmd::TO_FALLBACK:
        sendBlob(2, chatcmd::fallbackRequest(l)); // KIND_EVENT, never ordinary chat.
        return true;
    case chatcmd::UNKNOWN:
        note("chat", "no command /" + w + " here or on this server: /help lists them", kit::kWarn);
        return true;
    }
    return false;
}

void step(Ped me, uint64_t now) {
    timeStep(now);
}

}  // namespace chatcmds

// A line we typed. The chat's key handler runs outside the game's script thread, where natives (PLAYER_PED_ID and
// the rest) do not work: clearworld and tasks did nothing in beta 4 for that. So the line is only queued here, and
// chatQueueStep runs it from the tick.
std::mutex g_chatQMu;
std::vector<std::string> g_chatQ;
void runChatLine(const std::string& line);
void ui::sendChat(const std::string& line) {
    std::lock_guard<std::mutex> lk(g_chatQMu);
    if (g_chatQ.size() < 32) g_chatQ.push_back(line);
}
void chatQueueStep() {
    std::vector<std::string> q;
    {
        std::lock_guard<std::mutex> lk(g_chatQMu);
        q.swap(g_chatQ);
    }
    for (auto& l : q) runChatLine(l);
}

// A chat line, on the script thread: one of our commands, else to the server (KIND_CHAT); it comes back to us with
// everyone else's copy.
void runChatLine(const std::string& line) {
    // The test commands (ents, mark, controls, clearworld, tasks, scripts) are the F8 console's since 2026-12-14.
    if (chatcmds::line(line, nowMs())) return;  // /help, /players and the rest of ours
    sendBlob(8,std::vector<uint8_t>(line.begin(), line.end()));
    logf("chat: sent %zu bytes", line.size());
}

// ---- stage 2: vehicles, weapons, health (our side) ------------------------------------------
// The weapon in our hand. This build's GET_CURRENT_PED_WEAPON takes (ped, out, int, BOOL): the
// out is a guess, so the call is guarded and the buffer roomy.
bool readCurrentWeapon(Ped me, uint32_t& hash) {
    if (!me.valid()) return false;
    alignas(16) uint64_t out[4] = {0, 0, 0, 0};
    __try {
        if (!gta::invoke<BOOL>(0x465FE2ABC5781BB4ull, me, reinterpret_cast<Any>(out), 0, TRUE)) return false;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
    hash = static_cast<uint32_t>(out[0]);
    return true;
}

uint64_t currentWeapon(Ped me) {
    uint32_t hash = 0;
    readCurrentWeapon(me, hash);
    return hash;
}

// Where we aim: 60 m along the camera.
void aimPoint(float out[3]) {
    Vector3 cam = CAM::GET_FINAL_RENDERED_CAM_COORD();
    Vector3 rot = CAM::GET_FINAL_RENDERED_CAM_ROT(2);
    float yaw = rot.z, pitch = rot.x;  // radians in this build (the tag calibration found it)
    out[0] = cam.x - std::sin(yaw) * std::cos(pitch) * 60.f;
    out[1] = cam.y + std::cos(yaw) * std::cos(pitch) * 60.f;
    out[2] = cam.z + std::sin(pitch) * 60.f;
}

void pushNode(uint16_t net, uint8_t node, const std::vector<uint8_t>& data) {
    Item it;
    it.kind = ITEM_NODE;
    it.net = net;
    it.node = node;
    it.version = g_nodeVersions.next(net, node);
    it.data = data;
    g_relSend.push(it);
}

void pushControls(uint16_t net, const std::vector<uint8_t>& data) {
    Item it;
    it.kind = ITEM_NODE;
    it.net = net;
    it.node = anim::NODE_CONTROLS;
    it.version = ++g_controlsVersion[net];
    it.data = data;
    g_relSend.push(it);
}

void pushEvent(uint8_t event, const std::vector<uint8_t>& data, uint64_t now) {
    Item it;
    it.kind = ITEM_EVENT;
    it.net = static_cast<uint16_t>(g_myId);
    it.t = sharedNow(now);
    it.event = event;
    it.data = data;
    g_relSend.push(it);
}

std::vector<uint8_t> vehicleData(uint16_t net, int seat) {
    return {static_cast<uint8_t>(net & 0xFF), static_cast<uint8_t>(net >> 8), static_cast<uint8_t>(static_cast<int8_t>(seat))};
}

void feedMirrorVehicle(uint16_t local, uint64_t model, Pose p, uint64_t now) {
    Remote& rm = g_remotes[mirrorVehNet(local)];
    if (!rm.firstSeen) {
        rm.firstSeen = now;
        rm.name = "mirror (car)";
        rm.kind = ENTITY_VEHICLE;
        rm.model = model;
        rm.haveInfo = true;
        rm.localClock = true;
        logf("mirror: a copy of our vehicle %u, %.1f %.1f m aside", local, g_cfg.mirrorVehOffset[0], g_cfg.mirrorVehOffset[1]);
    }
    p.pos[0] += g_cfg.mirrorVehOffset[0];
    p.pos[1] += g_cfg.mirrorVehOffset[1];
    pushSample(rm, static_cast<uint32_t>(now), p, 200);
    rm.lastSeen = now;
}

// `veh` is ours from now on, shared with everyone: the car we got into, or the trailer it tows (towsync.h). Its local number.
uint16_t shareVehicle(Vehicle veh, uint64_t now, bool connected) {
    trafficsync::takenByUs(veh);  // one we shared as traffic: that share goes, or it shows twice
    const uint16_t local = g_nextLocal;
    g_nextLocal = static_cast<uint16_t>(g_nextLocal % 250 + 1);  // the mirror uses the low 8 bits
    MyVehicle& mv = g_myVehicles[local];
    mv.veh = veh;
    mv.model = vehicleModelOf(veh);
    mv.lastNear = now;
    // Ours now: CLEAR_AREA (a remote's copy appearing beside it, population.h) leaves mission entities be.
    ENTITY::SET_ENTITY_AS_MISSION_ENTITY(veh, TRUE, TRUE);
    if (connected) claimAnew(local);
    return local;
}

// 20 times a second: which vehicle we are in and our vehicles' poses, our weapon and aim, shots,
// health. Nodes go when they change; events when they happen. The mirror gets the same.
void sendStage2(Ped me, uint64_t now) {
    bool connected = g_myId >= 0;
    auto mirrorIt = g_remotes.find(kMirrorId);
    Remote* mirror = (g_cfg.mirror && mirrorIt != g_remotes.end()) ? &mirrorIt->second : nullptr;

    // Which vehicle, which seat.
    uint16_t vnet = 0, mnet = 0;
    int seat = 0;
    bool inVeh = false;
    if (pedread::read(me, pedread::State::in_any_vehicle)) {
        Vehicle veh = gta::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE);  // GET_VEHICLE_PED_IS_USING
        if (veh.valid() && !trainsync::isTrain(veh)) {  // a train is no one's car (trainsync.h)
            inVeh = true;
            seat = -2;
            for (int s = -1; s < 15 && seat == -2; ++s)
                if (pedInSeat(veh, s) == me) seat = s;
            if (seat == -2) seat = -1;
            seat = passenger::reportSeat(veh, seat);  // riding by G: not the wheel another player holds
            bool theirs = false;
            for (auto& [net, rm] : g_remotes)
                if (rm.kind == ENTITY_VEHICLE && rm.spawned && rm.ped == veh) {
                    theirs = true;
                    mnet = net;
                    if (net < 0xFF00) vnet = net;  // a mirror's car is no network vehicle
                    break;
                }
            bool ours = false;
            for (auto& [l, mv] : g_myVehicles)
                if (mv.veh == veh) ours = true;
            if (!theirs && !ours) {
                // S15: if we entered a local parked car matching an already-shared parked entity, take over that entity.
                uint16_t matched = trafficsync::matchParkedOnEntry(veh);
                if (matched) {
                    theirs = true;
                    vnet = matched;
                    mnet = matched;
                    if (g_srvVehicles &&
                        !(matched == g_seatAsk.net && seat == g_seatAsk.seat && now - g_seatAsk.at < 5000)) {
                        g_seatAsk = SeatAsk{matched, static_cast<int8_t>(seat), now, false, 0};
                        std::vector<uint8_t> body{static_cast<uint8_t>(matched & 0xFF), static_cast<uint8_t>(matched >> 8),
                                                  static_cast<uint8_t>(static_cast<int8_t>(seat)), 1};
                        sendBlob(12, body);  // KIND_SEAT_REQUEST
                        logf("traffic: matched local parked car to entity %u, asking for seat %d", matched, seat);
                    }
                }
            }
            if (!theirs) {
                uint16_t local = 0;
                for (auto& [l, mv] : g_myVehicles)
                    if (mv.veh == veh) local = l;
                if (!local) {
                    local = shareVehicle(veh, now, connected);
                    logf("our vehicle %u: model 0x%016llX, seat %d", local, (unsigned long long)g_myVehicles[local].model, seat);
                }
                vnet = g_myVehicles[local].net;
                mnet = mirrorVehNet(local);
            }
        }
    }
    int32_t packed = vnet ? (static_cast<int32_t>(vnet) << 8 | static_cast<uint8_t>(static_cast<int8_t>(seat))) : 0;
    if (connected && packed != g_sentVeh) {
        int32_t old = g_sentVeh;
        if (old > 0 && (old >> 8) != vnet) {
            const auto net = static_cast<uint16_t>(old >> 8);
            tuningsync::leaving(net, now);
            deformationsync::leaving(net, now);
        }
        pushNode(static_cast<uint16_t>(g_myId), NODE_VEHICLE, vehicleData(vnet, seat));
        if (old > 0 && (packed == 0 || (old >> 8) != vnet)) {
            uint16_t was = static_cast<uint16_t>(old >> 8);
            pushEvent(EVENT_LEAVE_VEHICLE, {static_cast<uint8_t>(was & 0xFF), static_cast<uint8_t>(was >> 8)}, now);
        }
        if (packed > 0 && (old <= 0 || (old >> 8) != vnet)) pushEvent(EVENT_ENTER_VEHICLE, vehicleData(vnet, seat), now);
        g_sentVeh = packed;
    }
    if (mirror) {
        std::vector<uint8_t> d = vehicleData(inVeh ? mnet : 0, seat);
        applyNode(*mirror, NODE_VEHICLE, d);
        if (inVeh) {
            Vehicle copy = vehicleFor(mnet);
            bool same = copy.valid() && mirror->spawned && pedInSeat(copy, seat) == mirror->ped;
            for (MirrorStats* m : {&g_mstats, &g_mtotal}) {
                ++m->vehFrames;
                if (same) ++m->vehMatch;
            }
        }
    }

    reclaimStep(now);
    // Our vehicles: their pose while near us; forgotten when gone or left 30 s behind.
    Vector3 mine = entity_view::coords(me, FALSE);
    for (auto it = g_myVehicles.begin(); it != g_myVehicles.end();) {
        uint16_t local = it->first;
        MyVehicle& mv = it->second;
        bool exists = entity_view::exists(mv.veh);
        if (mv.deleted) {  // the server and the others have let it go already
            logf("our vehicle %u (entity %u): deleted by the server", local, mv.net);
            if (exists) deleteCar(mv.veh);
            if (auto mr = g_remotes.find(mirrorVehNet(local)); mr != g_remotes.end()) mr->second.left = true;
            it = g_myVehicles.erase(it);
            continue;
        }
        Vector3 at = exists ? entity_view::coords(mv.veh, FALSE) : Vector3{};
        float ddx = at.x - mine.x, ddy = at.y - mine.y;
        if (exists && ddx * ddx + ddy * ddy < 150.f * 150.f) mv.lastNear = now;
        if (exists && now - mv.lastNear > 30000 && connected && mv.net && g_srvParks) {
            // Left behind, still in our game: the server keeps it where it stands for everyone (or the nearest
            // player drives it). Its OWNER makes our car a copy (onOwner). No answer in 5 s: released as before.
            if (!mv.parkAsked) {
                mv.parkAsked = now;
                logf("our vehicle %u (entity %u): left behind, parked: the server keeps it for everyone", local, mv.net);
                sendBlob(38, {static_cast<uint8_t>(mv.net & 0xFF), static_cast<uint8_t>(mv.net >> 8)});  // KIND_PARK
            }
            if (now - mv.parkAsked < 5000) {
                ++it;
                continue;
            }
            logf("our vehicle %u: the server did not take it parked in 5 s", local);
        }
        if (!exists || now - mv.lastNear > 30000) {
            logf("our vehicle %u: %s, released", local, exists ? "left behind" : "gone");
            if (connected && mv.net) {
                Item g;
                g.kind = ITEM_GONE;
                g.net = mv.net;
                g_relSend.push(g);
            }
            auto mr = g_remotes.find(mirrorVehNet(local));
            if (mr != g_remotes.end()) mr->second.left = true;
            it = g_myVehicles.erase(it);
            continue;
        }
        if (connected) claimAgain(local, mv, now);
        if (mv.fliesOf != mv.model) {
            mv.fliesOf = mv.model;
            mv.flies = mv.model && vimp::gamehost::vehicle_model_flies(mv.model);
        }
        Pose vp;
        vp.pos[0] = at.x;
        vp.pos[1] = at.y;
        vp.pos[2] = at.z;
        vp.heading = entity_view::heading(mv.veh);
        Vector3 r = gta::invoke<Vector3>(0x3CD34B701F635079ull, mv.veh, 2);  // GET_ENTITY_ROTATION
        vp.rot[0] = r.x;
        vp.rot[1] = r.y;
        if (now - mv.rotSaid >= 1000 && mv.net) {
            mv.rotSaid = now;
            // On all wheels here too: is IS_VEHICLE_ON_ALL_WHEELS true for a car on its wheels in this build?
            logf("our car %u: rot sent p/r/y %.3f/%.3f/%.3f (GET_ENTITY_ROTATION z %.3f), %.2f m above the ground, on all wheels %d",
                 mv.net, r.x, r.y, vp.heading, r.z, ENTITY::GET_ENTITY_HEIGHT_ABOVE_GROUND(mv.veh, FALSE),
                 gta::invoke<BOOL>(0xD69AB11FF2A2EE6Aull, mv.veh) != 0);
        }
        float ang[3] = {vp.rot[0], vp.rot[1], vp.heading};
        if (mv.prevT && now > mv.prevT) {
            float dt = static_cast<float>(now - mv.prevT) / 1000.0f;
            for (int k = 0; k < 3; ++k) vp.vel[k] = (vp.pos[k] - mv.prev[k]) / dt;
            // Put somewhere else. A jet flies at 190 m/s, and one frame's velocity reads up to a third more.
            const float most = mv.flies ? 320.f : 200.f;
            if (vp.vel[0] * vp.vel[0] + vp.vel[1] * vp.vel[1] > most * most) vp.vel[0] = vp.vel[1] = vp.vel[2] = 0;
            // Its spin: how fast pitch, roll and heading turned since the last pass (rad/s), the short way round, as
            // its velocity is measured. A turn of over 15 rad/s (2.4 a second) is the car being put somewhere, not a
            // spin: none is sent then.
            if (mv.haveAng) {
                vp.hasSpin = true;
                for (int k = 0; k < 3; ++k) {
                    vp.spin[k] = std::remainder(ang[k] - mv.prevAng[k], 6.2831853f) / dt;
                    if (!(std::fabs(vp.spin[k]) <= 15.0f)) vp.hasSpin = false;
                }
                if (!vp.hasSpin) vp.spin[0] = vp.spin[1] = vp.spin[2] = 0;
            }
        }
        std::memcpy(mv.prev, vp.pos, sizeof mv.prev);
        std::memcpy(mv.prevAng, ang, sizeof mv.prevAng);
        mv.haveAng = true;
        mv.prevT = now;
        if (inVeh && mv.veh == gta::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE)) vp.flags = F_VEHICLE;
        if (connected && mv.net) {
            if (!mv.modelSent) {
                std::vector<uint8_t> d(16, 0);
                std::memcpy(d.data(), &mv.model, 8);
                pushNode(mv.net, NODE_APPEARANCE, d);
                mv.modelSent = true;
            }
            if (mv.flies && mv.fliesSaid != mv.net) {  // the server shows it from farther away
                mv.fliesSaid = mv.net;
                pushNode(mv.net, NODE_FLIES, {0, 0, kAircraftFlies});
                logf("our vehicle %u: entity %u flies: said to the server", local, mv.net);
            }
            Writer w(MOVE);
            w.put<uint16_t>(mv.net);
            w.put<uint32_t>(++g_seq);
            const uint32_t sentT = sharedNow(now);
            w.put<uint32_t>(sentT);
            w.pose(vp);
            if (g_srvVehicles) {
                w.put<uint16_t>(mv.epoch);  // an older server does not read past the pose
                if (vp.hasSpin) w.spin(vp.spin);  // nor past the epoch: its spin goes after it
            }
            sendMsg(w);
            g_standIn.sent(mv.net, {vp, sentT, now, g_srvVehicles, mv.epoch});
        }
        if (g_cfg.mirror) feedMirrorVehicle(local, mv.model, vp, now);
        ++it;
    }

    // Weapon in hand, aiming.
    // Its item hash (weaponsync.h), 0 for none, once the game has said it for 200 ms (aim.h, OwnWeapon).
    static aim::OwnWeapon ownWeapon;
    static Ped weaponPed{};
    static uint64_t lastWeaponSample = 0;
    static int weaponOwner = -1;
    const bool weaponAlive = !ENTITY::IS_ENTITY_DEAD(me);
    if (!weaponAlive || weaponPed != me || weaponOwner != g_myId) {
        weaponPed = me;
        weaponOwner = g_myId;
        ownWeapon = aim::OwnWeapon{};
        lastWeaponSample = 0;
        g_sentWeapon = aim::kNoSentWeapon;
        g_ownAim.drop();
    }
    bool weaponConfirmed = false;
    uint32_t observedWeapon = 0;
    if (weaponAlive && readCurrentWeapon(me, observedWeapon)) {
        const uint64_t candidate = wsync::sendable(me, observedWeapon);
        ownWeapon.step(candidate, now);
        if (ownWeapon.out == candidate) {
            weaponConfirmed = true;
            lastWeaponSample = now;
        }
    } else {
        ownWeapon.unknown();
    }
    const uint64_t weapon = ownWeapon.out;
    const bool weaponRecent = lastWeaponSample && now - lastWeaponSample <= aim::kWeaponAimGraceMs;
    static uint64_t flipsLogAt = 0;
    static uint32_t flipsLogged = 0;
    if (now - flipsLogAt >= 60000) {
        if (ownWeapon.flips != flipsLogged)
            logf("our weapon: %u changes of the game's weapon that did not last 200 ms were not sent (held 0x%08llX)",
                 ownWeapon.flips - flipsLogged, (unsigned long long)weapon);
        flipsLogged = ownWeapon.flips;
        flipsLogAt = now;
    }
    g_heldItem = weapon;
    int player = gta::invoke<int>(0x26A8372BB81C7A4Full);                   // GET_PLAYER_INDEX
    // IS_PLAYER_FREE_AIMING, held through its drops of a frame or two (aim.h, OwnAim). Binoculars at the eyes count
    // as aiming too (gadget_sync, gearsync.h), so the copy raises them.
    bool aiming = false;
    if (weapon)
        aiming = g_ownAim.step(gta::invoke<BOOL>(0xB41E31626C906982ull, player) != 0 || gearsync::binocularsUp(me, weapon), now);
    else g_ownAim.drop();
    // While aiming, the aim point goes too (21 bytes), 10 times a second (vimp_aim_hz; 5 before #320, when a
    // fast sweep was seen in steps of 200 ms): the copy turns to face it.
    static double nextAim = 0;
    float aimP[3] = {};
    if (aiming) aimPoint(aimP);
    bool aimDue = aiming && syncrates::due(nextAim, now, g_rates.everyMs(syncrates::kAim));
    const auto update = aim::weaponUpdate(weaponConfirmed, weaponRecent, weapon, aiming, aimDue, g_sentWeapon);
    if (connected && update.send) {
        const uint64_t advertisedWeapon = update.packed & ~aim::kWeaponAimBit;
        const bool advertisedAim = (update.packed & aim::kWeaponAimBit) != 0;
        std::vector<uint8_t> d(advertisedAim ? 21 : 9, 0);
        std::memcpy(d.data(), &advertisedWeapon, 8);
        d[8] = advertisedAim ? 1 : 0;
        if (advertisedAim) std::memcpy(d.data() + 9, aimP, 12);
        pushNode(static_cast<uint16_t>(g_myId), NODE_WEAPON, d);
        static int logged = 0;
        if (logged++ < 20) logf("our weapon 0x%016llX%s", (unsigned long long)advertisedWeapon, advertisedAim ? " (aiming)" : "");
        g_sentWeapon = update.packed;
    }
    if (mirror) {
        if (mirror->weapon != weapon) {
            ++g_mtotal.weaponChanges;
            logf("autotest: weapon now 0x%016llX", (unsigned long long)weapon);
        }
        if (aiming) ++g_mtotal.aimFrames;
        const bool continuing = mirror->aiming && aiming && mirror->weapon == weapon;
        if (!continuing) mirror->aimPrevWhen = 0;
        if (mirror->weapon != weapon) mirror->aimAtWhen = 0;
        mirror->weapon = weapon;
        mirror->aiming = aiming;
        if (aiming) {
            if (continuing && mirror->aimAtWhen) {
                std::memcpy(mirror->aimPrev, mirror->aimAt, 12);
                mirror->aimPrevWhen = mirror->aimAtWhen;
            }
            std::memcpy(mirror->aimAt, aimP, 12);
            mirror->aimAtWhen = now;
        }
    }

    // Shots: where they went, at most 8 a second, each saying how many shots it stands for (C3, burst.h: an
    // automatic weapon fires faster). Nothing is hit: the others show them.
    static burst::Count shotCount;
    static Ped shotPed{};
    static bool shotWasConnected = false;
    const bool shooting = pedread::read(me, pedread::State::shooting) != 0;
    if (shotPed != me || shotWasConnected != connected) {
        shotPed = me;
        shotWasConnected = connected;
        shotCount = burst::Count{};
        shotCount.wasShooting = shooting;  // a true first sample is not evidence of an edge
    }
    // This flag is a sampled engine signal, not an ammo oracle. Never infer a new shot from a
    // held true flag alone. Consecutive engine pulses without a false sample still need live validation.
    const bool edge = shotCount.sample(shooting);
    if (edge && now - g_lastShotSent < burst::kSendEveryMs && connected) ++g_ownShots.capped;
    if (shotCount.ready(now - g_lastShotSent)) {
        float at[3];
        aimPoint(at);
        boom::g_causes.add(at, moved::kShotM, moved::kShotMs, true, now);
        std::vector<uint8_t> d(13);
        std::memcpy(d.data(), at, 12);
        d[12] = shotCount.take();
        csync::addVehicleGun(me, d);
        if (connected) pushEvent(EVENT_SHOOT, d, now);
        if (connected) {
            ++g_ownShots.sent;
            ++g_ownShots.sentNew;
        }
        static uint32_t sent = 0;
        if (connected && (++sent <= 8 || (sent & (sent - 1)) == 0))
            logf("shot: ours sent, at %.1f %.1f %.1f, %u shot%s (%u so far)", at[0], at[1], at[2], d[12], d[12] == 1 ? "" : "s", sent);
        if (mirror) mirror->events.push_back({static_cast<uint32_t>(now), EVENT_SHOOT, d});
        g_lastShotSent = now;
        ++g_mtotal.shotsOut;
    }

    syncrep::frame(now, connected);  // what we sent and drew, to the server every 5 s and to the log

    // Health, at most 4 times a second (a death or a respawn at once).
    int hp = ENTITY::GET_ENTITY_HEALTH(me);
    bool dead = ENTITY::IS_ENTITY_DEAD(me);
    const uint8_t life = csync::g_lives.look(dead);
    int32_t packedH = (hp & 0xFFFF) | (dead ? 1 << 16 : 0) | (life << 17);
    // Dying or coming back goes at once (it waited up to 250 ms with the rest): the others' copy falls when we do.
    bool deathChanged = (packedH >> 16) != (g_sentHealth >> 16);
    if (connected && packedH != g_sentHealth && (now - g_lastHealthSent >= 250 || deathChanged)) {
        int16_t h16 = static_cast<int16_t>(hp);
        std::vector<uint8_t> d(3);
        std::memcpy(d.data(), &h16, 2);
        d[2] = dead ? 1 : 0;
        combat::sayLife(d, life);
        g_myMaxHealth = ENTITY::GET_ENTITY_MAX_HEALTH(me, FALSE);
        combat::sayMax(d, g_myMaxHealth);
        pushNode(static_cast<uint16_t>(g_myId), NODE_HEALTH, d);
        g_sentHealth = packedH;
        g_lastHealthSent = now;
    }
    if (mirror) {
        mirror->health = static_cast<int16_t>(hp);
        mirror->dead = dead;
        mirror->haveHealth = true;
    }
}

// ---- autotest: we walk ourselves along a fixed route and the mirror is measured on each part ----
// autotest=1 (VIMP_AUTOTEST=1). Our ped gets walk orders like a remote's; jumps are the space key
// while the game's window is in front (else TASK_JUMP on us). Each part logs "autotest: part ..."
// with the mirror's numbers; at the end "autotest: done" .
struct AtPart {
    const char* name;
    uint32_t ms;
    int gait;     // 0 stand, 1 walk, 2 run, 3 sprint
    int route;    // 0 stay, 1 square, 2 zigzag, 3 out and back
    int jumps;    // spread over the part
    int keys = 0; // 1: we walk with the keyboard (W held, the camera's way), 2: W and sprint (space) held,
                  // 3: the weapon wheel (TAB held, the mouse to one side), 4: aim (Z held) and shoot (X every 0.5 s)
};
const AtPart kParts[] = {
    {"still", 6000, 0, 0, 0},          {"standing jumps", 14000, 0, 0, 4}, {"walk (square)", 22000, 1, 1, 0},
    {"run zigzag", 26000, 2, 2, 0},  {"keyboard: run and jump", 10000, 0, 0, 3, 1},
    {"sprint ida y vuelta", 22000, 3, 3, 0}, {"teclado: sprint y saltar", 8000, 0, 0, 2, 2},
    {"walk (square) again", 16000, 1, 1, 0}, {"final stand", 6000, 0, 0, 0},
};
// autotest_car=1: a parked car near the start: get in, drive 35 s, get out (route 5 get in, 6 drive, 7 get out).
const AtPart kCarParts[] = {
    {"still", 6000, 0, 0, 0}, {"enter the car", 15000, 0, 5, 0}, {"drive", 35000, 0, 6, 0},
    {"leave the car", 10000, 0, 7, 0}, {"final stand", 6000, 0, 0, 0},
};
// autotest_weapon=1: the weapon wheel to each side, then aim and shoot at the sea (larp keys: TAB, Z aim, X shoot).
const AtPart kWeaponParts[] = {
    {"still", 6000, 0, 0, 0},      {"weapon wheel", 4000, 0, 0, 0, 3}, {"aim and shoot", 8000, 0, 0, 0, 4},
    {"weapon wheel 2", 4000, 0, 0, 0, 3}, {"aim and shoot 2", 8000, 0, 0, 0, 4},
    {"weapon wheel 3", 4000, 0, 0, 0, 3}, {"aim and shoot 3", 8000, 0, 0, 0, 4}, {"final stand", 6000, 0, 0, 0},
};
// autotest_tp=1: we walk and run, and every 6 s jump 20 m ahead (START_PLAYER_TELEPORT): the copy is placed from far
// while it walks (keys 5: the teleports).
const AtPart kTpParts[] = {
    {"still", 6000, 0, 0, 0}, {"walk and jump 20 m", 40000, 1, 1, 0, 5}, {"run and jump 20 m", 40000, 2, 2, 0, 5},
    {"sprint and jump 20 m", 30000, 3, 3, 0, 5}, {"final stand", 6000, 0, 0, 0},
};
// vista=1: every part in a 40 x 40 m box north of the start, under the top camera (top_cam), north up.
// keys 6: stop and go (1.5 s standing every 4 s).
const AtPart kVistaParts[] = {
    {"still", 4000, 0, 0, 0},
    {"walk (8 m square)", 20000, 1, 1, 0},
    {"run (7 m circle)", 20000, 2, 8, 0},
    {"zigzag corriendo", 16000, 2, 9, 0},
    {"sprint ida y vuelta 18 m", 16000, 3, 10, 0},
    {"parar y partir", 20000, 2, 10, 0, 6},
    {"giros cerrados (sprint, 4 m)", 16000, 3, 11, 0},
    {"standing jumps", 12000, 0, 0, 4},
    {"running jumps (circle)", 20000, 2, 8, 4},
    {"final stand", 4000, 0, 0, 0},
};
// autotest_bump=1: we walk and run into the copy again and again (do bumps crash the game?).
const AtPart kBumpParts[] = {
    {"still", 6000, 0, 0, 0}, {"bump walking", 40000, 1, 4, 0}, {"bump running", 40000, 2, 4, 0},
    {"chocar sprint", 40000, 3, 4, 0}, {"saltar caminando", 30000, 1, 1, 8}, {"saltar corriendo", 30000, 2, 2, 8},
    {"bump and jump", 30000, 2, 4, 8}, {"final stand", 6000, 0, 0, 0},
};
const AtPart* atParts(int& n) {
    if (g_cfg.vista) {
        n = static_cast<int>(sizeof kVistaParts / sizeof kVistaParts[0]);
        return kVistaParts;
    }
    if (g_cfg.autotestTp) {
        n = static_cast<int>(sizeof kTpParts / sizeof kTpParts[0]);
        return kTpParts;
    }
    if (g_cfg.autotestWeapon) {
        n = static_cast<int>(sizeof kWeaponParts / sizeof kWeaponParts[0]);
        return kWeaponParts;
    }
    if (g_cfg.autotestCar) {
        n = static_cast<int>(sizeof kCarParts / sizeof kCarParts[0]);
        return kCarParts;
    }
    if (g_cfg.autotestBump) {
        n = static_cast<int>(sizeof kBumpParts / sizeof kBumpParts[0]);
        return kBumpParts;
    }
    n = static_cast<int>(sizeof kParts / sizeof kParts[0]);
    return kParts;
}
struct Autotest {
    int part = -1;  // -1 waiting for the world and the mirror
    uint64_t partStart = 0, lastOrder = 0, readySince = 0;
    float start[3] = {}, fwd[2] = {0, 1}, right[2] = {1, 0}, origin[3] = {};
    int wp = 0, jumpsDone = 0, localJumps = 0;
    uint64_t jumpKeyAt = 0;  // standing jump: the key goes down 1 s after the orders are cleared
    float moved = 0, last[3] = {};
    bool keyDown = false;
    WORD keyVk = 'B';  // the key keyDown lets go of
    int held = 0, wheelTurn = 0;
    uint64_t keyUpAt = 0;
    uint64_t settleUntil = 0;
    int issued0 = 0, skipped0 = 0;
    Vehicle car;            // the car of the car parts
    bool carOrdered = false;
    int rayDir = 8, rayHandle = 0, tpDone = 0;
    bool rayLogged = false;  // after a part with walk orders: we stand still this long before the next one
    MirrorStats base;
    bool done = false;
} g_at;

void atKey(bool down, WORD vk = 'B') {  // B: jump in larp's controls.ini (space is sprint)
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = static_cast<WORD>(MapVirtualKeyA(vk, MAPVK_VK_TO_VSC));
    in.ki.dwFlags = KEYEVENTF_SCANCODE | (down ? 0 : KEYEVENTF_KEYUP);
    SendInput(1, &in, sizeof in);
}

void atMouse(int dx, int dy) {
    INPUT in{};
    in.type = INPUT_MOUSE;
    in.mi.dx = dx;
    in.mi.dy = dy;
    in.mi.dwFlags = MOUSEEVENTF_MOVE;
    SendInput(1, &in, sizeof in);
}

bool gameInFront() {
    DWORD pid = 0;
    GetWindowThreadProcessId(GetForegroundWindow(), &pid);
    return pid == GetCurrentProcessId();
}

Vector3 atPoint(int route, int wp) {
    float f = 0, rt = 0;
    if (route == 1) {  // a 8 m square
        static const float sq[4][2] = {{8, 0}, {8, 8}, {0, 8}, {0, 0}};
        f = sq[wp % 4][0];
        rt = sq[wp % 4][1];
    } else if (route == 2) {  // zigzag: 6 m on, 4 m to a side, back the same way
        int k = wp % 12, leg = k < 6 ? k + 1 : 12 - k;
        f = 6.0f * leg;
        rt = (wp % 2 ? 4.0f : -4.0f);
    } else if (route == 3) {  // 30 m out, then back
        f = wp % 2 ? 0.0f : 30.0f;
    } else if (route == 8) {  // a circle of 7 m around (0, 8), 12 points
        float a = (wp % 12) * 0.5235988f;
        f = 8.0f + 7.0f * std::cos(a);
        rt = 7.0f * std::sin(a);
    } else if (route == 9) {  // short zigzag: 4 m on, 3 m to a side, 5 legs, back
        int k = wp % 10, leg = k < 5 ? k + 1 : 10 - k;
        f = 4.0f * leg;
        rt = (wp % 2 ? 3.0f : -3.0f);
    } else if (route == 10) {  // 18 m out and back
        f = wp % 2 ? 0.0f : 18.0f;
    } else if (route == 11) {  // tight turns: a 4 m square
        static const float sq[4][2] = {{4, 0}, {4, 4}, {0, 4}, {0, 0}};
        f = 6.0f + sq[wp % 4][0];
        rt = sq[wp % 4][1] - 2.0f;
    }
    return vec(g_at.start[0] + g_at.fwd[0] * f + g_at.right[0] * rt, g_at.start[1] + g_at.fwd[1] * f + g_at.right[1] * rt,
               g_at.start[2]);
}

void atPartReport(const AtPart& pt, uint64_t now) {
    const MirrorStats &m = g_mtotal, &b = g_at.base;
    const follow::State& mf = g_remotes[kMirrorId].follow;
    int n = m.n - b.n, lagN = m.lagN - b.lagN;
    double ws = m.wantSpeedSum - b.wantSpeedSum, ps = m.speedSum - b.speedSum;
    double err = n ? (m.errSum - b.errSum) / n : 0, lag = lagN ? (m.lagSum - b.lagSum) / lagN : 0;
    logf("autotest: part '%s' (%s, %.0f s): we moved %.0f m, jumped %d of %d | mirror off avg %.2f m (max %.2f in the run so far), "
         "along the motion %+.2f m, speed %.0f%% of ours (%.1f m/s), gait matches %d%% (by speed %d%%), placed %d | gaits by speed (asked: still/walk/run/sprint) %s | orders %d given %d held | car: our frames in it %d, mirror in the same seat %d%%, car copy off avg %.2f m | weapon: changes %d, aimed %d frames, shots ours %d mirror %d, aim facing off %.0f deg (%d frames) | jumps:%s",
         pt.name, "lead", (now - g_at.partStart) / 1000.0, g_at.moved, g_at.localJumps, pt.jumps, err, m.errMax,
         lag, ws > 0 ? ps * 100 / ws : 0.0, lagN ? ws / lagN : 0.0, n ? (m.gaitMatch - b.gaitMatch) * 100 / n : 0, n ? (m.gaitSpeedMatch - b.gaitSpeedMatch) * 100 / n : 0, m.placed - b.placed,
         gaitMatrix(m, &b, true).c_str(), mf.issued - g_at.issued0, mf.skipped - g_at.skipped0,
         m.vehFrames - b.vehFrames, m.vehFrames > b.vehFrames ? (m.vehMatch - b.vehMatch) * 100 / (m.vehFrames - b.vehFrames) : 0,
         m.carN > b.carN ? (m.carErrSum - b.carErrSum) / (m.carN - b.carN) : 0.0, m.weaponChanges - b.weaponChanges,
         m.aimFrames - b.aimFrames, m.shotsOut - b.shotsOut, m.shotsIn - b.shotsIn,
         m.aimN > b.aimN ? (m.aimErrSum - b.aimErrSum) / (m.aimN - b.aimN) : 0.0, m.aimN - b.aimN, jumpSummary().c_str());
    g_at.issued0 = mf.issued;
    g_at.skipped0 = mf.skipped;
}

// autotest_sweep=1: look for a car to learn a vehicle model key. Points on rings of 100/200/300 m every 45 deg
// around Jason's house (-2350, -5523), each moved to the closest road node; at each, 36 sweeps of 80 m at 1 m
// height that hit vehicles only. At a hit: go beside it, press F (enter vehicle) and read the model once in.
// Each native is logged before its call. The key goes to vimp.log and vimp-car-model.txt.
struct Sweep {
    int point = -1, phase = 0, dir = 0, handle = 0, enterTries = 0;
    uint64_t until = 0;
    float hit[3] = {};
    bool nodeLogged = false, resultLogged = false;
} g_sw;

void sweepDone(const char* why) {
    logf("autotest: sweep: %s", why);
    logf("autotest: done | whole run: mirror off avg 0.00 m, max 0.00 m, along the motion +0.00 m, placed 0 | jumps:");
    g_at.done = true;
}

void sweepStep(Ped me, uint64_t now) {
    if (now < g_sw.until) return;
    Vector3 at = entity_view::coords(me, FALSE);
    if (g_sw.point < 0) {
        g_sw.point = 0;
        g_sw.phase = 0;
        logf("autotest: sweep: starting (24 points around Jason's house)");
    }
    if (g_sw.phase == 0) {  // go to the next point
        if (g_sw.point >= 24) return sweepDone("no car found at 24 points");
        float rr = 100.0f * (1 + g_sw.point / 8), a = (g_sw.point % 8) * 0.785398f;
        Vector3 want = vec(-2350.0f + std::cos(a) * rr, -5523.0f + std::sin(a) * rr, 10.0f);
        if (g_cfg.sweepNode) {
            alignas(16) float node[8] = {};
            float hdg = 0;
            if (!g_sw.nodeLogged) logf("autotest: sweep: calling GET_CLOSEST_VEHICLE_NODE_WITH_HEADING");
            BOOL ok = PATHFIND::GET_CLOSEST_VEHICLE_NODE_WITH_HEADING(want, (Any)(uintptr_t)node, (Any)(uintptr_t)&hdg, 1, 3.0f, FALSE);
            if (!g_sw.nodeLogged) logf("autotest: sweep: it returned %d, node %.1f %.1f %.1f", ok, node[0], node[1], node[2]);
            g_sw.nodeLogged = true;
            if (ok && std::isfinite(node[0]) && std::hypot(node[0] - want.x, node[1] - want.y) < 150.0f && (node[0] != 0 || node[1] != 0))
                want = vec(node[0], node[1], node[2] + 1.0f);
        }
        logf("autotest: sweep: point %d at %.1f %.1f %.1f", g_sw.point, want.x, want.y, want.z);
        PLAYER::START_PLAYER_TELEPORT(::vimp::gamehost::ped::local_player_index(), want, 0.0f, TRUE, TRUE, TRUE, FALSE, FALSE, FALSE);
        g_sw.phase = 1;
        g_sw.dir = 0;
        g_sw.handle = 0;
        g_sw.until = now + 6000;  // the world loads around us
        return;
    }
    if (g_sw.phase == 1) {  // 36 sweeps, one at a time
        if (g_sw.dir >= 36) {
            ++g_sw.point;
            g_sw.phase = 0;
            return;
        }
        if (!g_sw.handle) {
            float a = g_sw.dir * 0.174533f;
            Vector3 from = vec(at.x, at.y, at.z + 0.2f), to = vec(at.x + std::cos(a) * 80.0f, at.y + std::sin(a) * 80.0f, at.z + 0.2f);
            g_sw.handle = SHAPETEST::START_SHAPE_TEST_CAPSULE(from, to, 1.0f, 2, me, 7);
            if (!g_sw.handle) ++g_sw.dir;
            return;
        }
        alignas(16) uint8_t hit[32] = {}, end[32] = {}, normal[32] = {}, ent[32] = {};
        int st = static_cast<int>(gta::invoke<uint64_t>(0xAEF704E212175383ull, g_sw.handle, (uint64_t)(uintptr_t)hit,
                                                       (uint64_t)(uintptr_t)end, (uint64_t)(uintptr_t)normal, (uint64_t)(uintptr_t)ent, 0ull));
        if (st == 1) return;
        g_sw.handle = 0;
        if (hit[0]) {
            std::memcpy(g_sw.hit, end, 12);
            logf("autotest: sweep: point %d direction %d: a vehicle at %.1f %.1f %.1f (%.0f m)", g_sw.point, g_sw.dir, g_sw.hit[0],
                 g_sw.hit[1], g_sw.hit[2], std::hypot(g_sw.hit[0] - at.x, g_sw.hit[1] - at.y));
            // Beside it, 2 m short on our side, facing it; then F.
            float dx = g_sw.hit[0] - at.x, dy = g_sw.hit[1] - at.y, d = std::hypot(dx, dy);
            Vector3 to = vec(g_sw.hit[0] - dx / d * 2.0f, g_sw.hit[1] - dy / d * 2.0f, at.z + 0.5f);
            PLAYER::START_PLAYER_TELEPORT(::vimp::gamehost::ped::local_player_index(), to, std::atan2(-dx, dy), TRUE, TRUE, TRUE, FALSE, FALSE, FALSE);
            g_sw.phase = 2;
            g_sw.enterTries = 0;
            g_sw.until = now + 2500;
            return;
        }
        ++g_sw.dir;
        return;
    }
    if (g_sw.phase == 2) {  // press F (larp: enter_vehicle = F, E), wait, see whether we are in
        if (pedread::read(me, pedread::State::in_any_vehicle)) {
            Vehicle veh = gta::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE);  // GET_VEHICLE_PED_IS_USING
            uint64_t model = veh.valid() ? modelOf(veh) : 0;
            logf("autotest: sweep: in a vehicle, model 0x%016llX, at %.1f %.1f %.1f", (unsigned long long)model, at.x, at.y, at.z);
            if (FILE* f = _fsopen((g_dir + "vimp-car-model.txt").c_str(), "a", _SH_DENYNO)) {
                std::fprintf(f, "0x%016llX %.1f %.1f %.1f\n", (unsigned long long)model, at.x, at.y, at.z);
                std::fclose(f);
            }
            if (model) {
                TASK::TASK_LEAVE_ANY_VEHICLE(me, 0, 0);
                g_sw.phase = 3;
                g_sw.until = now + 4000;
                return;
            }
        }
        if (g_sw.enterTries++ < 3) {
            if (gameInFront()) {
                atKey(true, 'F');
                g_at.keyVk = 'F';
                g_at.keyDown = true;
                g_at.keyUpAt = now + 200;
            }
            logf("autotest: sweep: pressing F (try %d)", g_sw.enterTries);
            g_sw.until = now + 4000;
            return;
        }
        logf("autotest: sweep: did not get in; next directions");
        g_sw.phase = 1;
        ++g_sw.dir;
        return;
    }
    if (g_sw.phase == 3) return sweepDone("found a car model");
}

// autotest_enter=1: /car's first model is made (we sit in it), we get out, and then get in again and again, each way
// a few times: by a task (no key) and with F (larp: enter_vehicle = F, E), the game's phone blocked or not, the
// story's script looked for once a second (as before 0.2.7) or every frame. "entertest: ..." says how each try ended;
// "seat: enter cancelled ..." has the rest. The game's window must be in front for the keys.
struct EnterWay {
    const char* name;
    int tries;
    bool key, phoneOff;
    int killMs;
    int holdMs;
};
const EnterWay kEnterWays[] = {
    {"task, story script every 1000 ms", 4, false, true, 1000, 0},
    {"F 120 ms, phone blocked, story script every 1000 ms", 6, true, true, 1000, 120},
    {"F 120 ms, phone free, story script every 1000 ms", 6, true, false, 1000, 120},
    {"F 120 ms, phone blocked, story script every frame", 6, true, true, 0, 120},
    {"task, story script every frame", 4, false, true, 0, 0},
    {"F 120 ms, phone free, story script every frame", 4, true, false, 0, 120},
    {"F held 1500 ms, phone blocked, story script every frame", 4, true, true, 0, 1500},
};
constexpr int kEnterWayCount = sizeof kEnterWays / sizeof kEnterWays[0];
struct EnterTest {
    int phase = 0, way = 0, tryN = 0;
    uint64_t until = 0, since = 0, tryAt = 0;
    int ok[kEnterWayCount] = {}, n[kEnterWayCount] = {};
    bool phoneWas = true;
} g_et;

void enterTestStep(Ped me, uint64_t now) {
    if (!g_et.since) {
        g_et.since = now;
        g_et.phoneWas = g_phoneOff;
    }
    if (now < g_et.until) return;
    bool inCar = pedread::read(me, pedread::State::in_any_vehicle);
    switch (g_et.phase) {
    case 0:  // once the world has loaded: a car
        if (now - g_et.since < 25000) return;
        logf("entertest: starting (game window in front: %d): making a car", gameInFront() ? 1 : 0);
        g_carAsk = kCarModels[0];
        g_et.phase = 1;
        g_et.until = now + 1000;
        g_et.tryAt = now;
        return;
    case 1:  // in it (carStep puts us there): out
        if (!inCar) {
            if (now - g_et.tryAt > 90000) {
                logf("entertest: no car in 90 s; stopped");
                logf("autotest: done | whole run: mirror off avg 0.00 m, max 0.00 m, along the motion +0.00 m, placed 0 | jumps:");
                g_at.done = true;
            }
            return;
        }
        g_at.car = gta::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE);  // GET_VEHICLE_PED_IS_USING
        logf("entertest: in the car; getting out in 3 s");
        g_et.phase = 2;
        g_et.until = now + 3000;
        return;
    case 2:  // get out, then stand beside it
        if (inCar) {
            TASK::TASK_LEAVE_ANY_VEHICLE(me, 0, 0);
            g_et.until = now + 4000;
            return;
        }
        g_et.phase = 3;
        g_et.until = now + 4000;  // past seatStep's 1.5 s after getting out, and standing
        return;
    case 3: {  // the next try
        while (g_et.way < kEnterWayCount && g_et.tryN >= kEnterWays[g_et.way].tries) {
            logf("entertest: way '%s': got in %d of %d", kEnterWays[g_et.way].name, g_et.ok[g_et.way], g_et.n[g_et.way]);
            ++g_et.way;
            g_et.tryN = 0;
        }
        if (g_et.way >= kEnterWayCount) {
            g_phoneOff = g_et.phoneWas;
            std::string all;
            for (int k = 0; k < kEnterWayCount; ++k) all += " | " + std::string(kEnterWays[k].name) + ": " + std::to_string(g_et.ok[k]) + "/" + std::to_string(g_et.n[k]);
            logf("entertest: done%s", all.c_str());
            logf("autotest: done | whole run: mirror off avg 0.00 m, max 0.00 m, along the motion +0.00 m, placed 0 | jumps:");
            g_at.done = true;
            return;
        }
        if (!g_at.car.valid() || !entity_view::exists(g_at.car)) {
            logf("entertest: the car is gone; stopped");
            g_at.done = true;
            return;
        }
        const EnterWay& w = kEnterWays[g_et.way];
        g_phoneOff = w.phoneOff;
        freeroam::setKillMs(w.killMs);
        Vector3 at = entity_view::coords(me, FALSE), c = entity_view::coords(g_at.car, FALSE);
        ++g_et.tryN;
        ++g_et.n[g_et.way];
        g_et.tryAt = now;
        logf("entertest: way '%s' try %d: %.1f m from the car, window in front %d", w.name, g_et.tryN,
             std::hypot(at.x - c.x, at.y - c.y), gameInFront() ? 1 : 0);
        if (!w.key) {
            TASK::TASK_ENTER_VEHICLE(me, g_at.car, 12000, -1, 1.0f, 1);
        } else if (gameInFront()) {
            atKey(true, 'F');
            g_at.keyVk = 'F';
            g_at.keyDown = true;
            g_at.keyUpAt = now + w.holdMs;
        }
        g_et.phase = 4;
        return;
    }
    case 4: {  // in, or 8 s gone
        uint64_t took = now - g_et.tryAt;
        if (!inCar && took < 8000) return;
        if (inCar) ++g_et.ok[g_et.way];
        logf("entertest: way '%s' try %d: %s after %llu ms", kEnterWays[g_et.way].name, g_et.tryN, inCar ? "IN" : "NOT in",
             (unsigned long long)took);
        if (!inCar && !kEnterWays[g_et.way].key) TASK::CLEAR_PED_TASKS(me, FALSE, FALSE);
        g_et.phase = 2;
        g_et.until = now + (inCar ? 2500 : 1000);
        return;
    }
    }
}

// top_cam=<height m>: a script camera straight above us and the copy (their midpoint), looking down, so the
// screenshots show both moving (tests only; 0 off). The camera follows each frame; its height grows with
// their distance so both stay in view.
void topCamStep(Ped me, uint64_t now) {
    static int cam = 0;
    static bool tried = false;
    static uint64_t since = 0;
    if (!since) since = now;
    if (now - since < 15000) return;  // once the world is up
    // Ways to get the script camera on screen, tried in turn until the rendered camera is the one we placed
    // (GET_FINAL_RENDERED_CAM_COORD high above us): 0 with params, as in GTA V; 1 the same and RENDER_SCRIPT_CAMS
    // again every frame; 2 CREATE_CAMERA and place it; 3 like 2 with the rotation in degrees.
    static int way = 1;  // 1 worked (00:43): 0 showed 7 s and lost the screen
    static uint64_t wayAt = 0, lastCheck = 0;
    static bool rendering = false;
    if (!cam) {
        if (tried || way > 3) return;
        tried = true;
        Vector3 at = entity_view::coords(me, FALSE);
        if (way <= 1) {
            logf("top_cam: way %d: calling CREATE_CAMERA_WITH_PARAMS (DEFAULT_SCRIPTED_CAMERA)", way);
            cam = CAM::CREATE_CAMERA_WITH_PARAMS(0x019286A9u, vec(at.x, at.y, at.z + g_cfg.topCam), vec(-1.5708f, 0, 0), 60.0f, FALSE, 2);
        } else {
            logf("top_cam: way %d: calling CREATE_CAMERA (DEFAULT_SCRIPTED_CAMERA, active)", way);
            cam = CAM::CREATE_CAMERA(0x019286A9u, TRUE);
        }
        logf("top_cam: camera %d; calling SET_CAM_ACTIVE and RENDER_SCRIPT_CAMS", cam);
        if (!cam) return;
        CAM::SET_CAM_ACTIVE(cam, TRUE);
        vimp::gamehost::GameCamera::render_script_cameras_now(true);
        logf("top_cam: on, %.0f m up", g_cfg.topCam);
        wayAt = now;
    }
    if (now - lastCheck > 1000 && !g_at.done) {
        lastCheck = now;
        Vector3 me3 = entity_view::coords(me, FALSE);
        Vector3 fc = gta::invoke<Vector3>(0x13D4BE90ACAD1FDAull);  // GET_FINAL_RENDERED_CAM_COORD
        BOOL act = CAM::IS_CAM_ACTIVE(cam), ren = CAM::IS_CAM_RENDERING(cam);
        bool now_r = fc.z - me3.z > g_cfg.topCam * 0.6f;
        if (now_r != rendering || now - wayAt < 3500)
            logf("top_cam: way %d: active %d rendering %d, final camera at %.1f %.1f %.1f (%.1f m over us)", way, act, ren, fc.x, fc.y,
                 fc.z, fc.z - me3.z);
        rendering = now_r;
        if (!rendering && now - wayAt > 3000 && way < 3) {
            logf("top_cam: way %d did not take the screen; next way", way);
            vimp::gamehost::GameCamera::render_script_cameras_now(false);
            CAM::DESTROY_CAM(cam, FALSE);
            cam = 0;
            tried = false;
            ++way;
            return;
        }
    }
    if (way == 1 && !g_at.done) vimp::gamehost::GameCamera::render_script_cameras_now(true);
    Vector3 a = entity_view::coords(me, FALSE), mid = a;
    float spread = 0;
    auto mr = g_remotes.find(kMirrorId);
    if (mr != g_remotes.end() && mr->second.spawned) {
        Vector3 b = entity_view::coords(mr->second.ped, FALSE);
        mid = vec((a.x + b.x) / 2, (a.y + b.y) / 2, (a.z + b.z) / 2);
        spread = std::hypot(a.x - b.x, a.y - b.y);
    }
    float h = g_cfg.topCam + spread * 1.5f;
    if (g_cfg.vista && g_at.part >= 0) {
        // Fixed over the test box, north up: the track drawing maps world to picture with these numbers.
        mid = vec(g_at.origin[0], g_at.origin[1] + 8.0f, g_at.origin[2]);
        h = g_cfg.topCam;
        static bool said = false;
        if (!said) {
            said = true;
            logf("top_cam: fixed at %.2f %.2f, %.1f m over %.2f, looking straight down, fov 60", mid.x, mid.y, h, mid.z);
        }
    }
    if (g_at.done) {
        logf("top_cam: off (the game's camera again)");
        vimp::gamehost::GameCamera::render_script_cameras_now(false);
        CAM::SET_CAM_ACTIVE(cam, FALSE);
        CAM::DESTROY_CAM(cam, FALSE);
        cam = 0;  // tried stays true: not made again
        return;
    }
    CAM::SET_CAM_COORD(cam, vec(mid.x, mid.y, mid.z + h), FALSE);
    CAM::SET_CAM_ROT(cam, way == 3 ? vec(-90.0f, 0, 0) : vec(-1.5708f, 0, 0), 2, FALSE);
    CAM::SET_CAM_FOV(cam, 60.0f);

    // vista: the track, 10 times a second (us, the copy and where the copy should be), and the part's name
    // for the frames' captions.
    if (!g_cfg.vista || g_at.part < 0) return;
    static FILE* track = nullptr;
    static uint64_t lastRow = 0;
    if (now - lastRow < 100) return;
    lastRow = now;
    const bool csvSidecar = trace::csvCompat() || !trace::enabled();
    if (!track && csvSidecar) {
        std::string name = g_logName;
        size_t dot = name.rfind('.');
        name = (dot == std::string::npos ? name : name.substr(0, dot)) + "-pista.csv";
        track = _fsopen((g_dir + name).c_str(), "w", _SH_DENYNO);
        if (track) std::fprintf(track, "t_ms,part,me_x,me_y,copy_x,copy_y,want_x,want_y,cam_x,cam_y,cam_h\n");
    }
    int partCount = 0;
    const AtPart* parts = atParts(partCount);
    const char* partName = g_at.part < partCount ? parts[g_at.part].name : "fin";
    if (trace::enabled()) trace::autotestTramo(g_at.part, partName, now);
    if (FILE* f = _fsopen((g_dir + "vimp-tramo.txt").c_str(), "w", _SH_DENYNO)) {
        std::fprintf(f, "%d %s @%llu\n", g_at.part, partName, (unsigned long long)now);
        std::fclose(f);
    }
    float cx = 0, cy = 0, wx = 0, wy = 0;
    if (mr != g_remotes.end() && mr->second.spawned) {
        Vector3 b = entity_view::coords(mr->second.ped, FALSE);
        cx = b.x;
        cy = b.y;
        Pose p;
        if (poseAt(mr->second, renderTime(mr->second, now), p)) {
            wx = p.pos[0];
            wy = p.pos[1];
        }
    }
    char vistaData[512];
    std::snprintf(vistaData, sizeof vistaData,
                  "{\"t_wall_ms\":%llu,\"part\":%d,\"me_x\":%.2f,\"me_y\":%.2f,\"copy_x\":%.2f,\"copy_y\":%.2f,\"want_x\":%.2f,"
                  "\"want_y\":%.2f,\"cam_x\":%.2f,\"cam_y\":%.2f,\"cam_h\":%.1f}",
                  (unsigned long long)now, g_at.part, a.x, a.y, cx, cy, wx, wy, mid.x, mid.y, h);
    trace::sampleVista(now, vistaData);
    if (track)
        std::fprintf(track, "%llu,%d,%.2f,%.2f,%.2f,%.2f,%.2f,%.2f,%.2f,%.2f,%.1f\n", (unsigned long long)now, g_at.part, a.x, a.y, cx, cy,
                     wx, wy, mid.x, mid.y, h);
    if (track) std::fflush(track);
}

void autotestStep(Ped me, uint64_t now) {
    if (g_at.done) return;
    if (g_at.keyDown && now >= g_at.keyUpAt) {
        atKey(false, g_at.keyVk);
        g_at.keyDown = false;
    }
    if (g_cfg.autotestEnter) return enterTestStep(me, now);
    if (g_cfg.autotestSweep) {
        static uint64_t since = 0;
        if (!since) since = now;
        if (now - since > 20000) sweepStep(me, now);  // after the world has loaded
        return;
    }
    Vector3 at = entity_view::coords(me, FALSE);
    if (g_at.part < 0) {
        auto mr = g_remotes.find(kMirrorId);
        // mirror=0: no copy to wait for (to try the route on its own: is a crash ours or the game's?)
        bool ready = (!g_cfg.mirror || (mr != g_remotes.end() && mr->second.spawned)) && !pedread::read(me, pedread::State::in_any_vehicle);
        if (!ready) {
            g_at.readySince = 0;
            return;
        }
        if (!g_at.readySince) {
            g_at.readySince = now;

            logf("autotest: ready (mirror %d); starting in 10 s (game window in front: %d)", g_cfg.mirror ? 1 : 0, gameInFront() ? 1 : 0);
        }
        if (g_cfg.autotestTeleport) {
            // The same open ground every run (the game saves where the last one ended). Tried each second
            // while we wait: one SET_ENTITY_COORDS right away did not take.
            static uint64_t lastTry = 0;
            static int tries = 0;
            float dx = at.x - g_cfg.autotestAt[0], dy = at.y - g_cfg.autotestAt[1];
            bool there = dx * dx + dy * dy < 3.0f * 3.0f;
            if (!there && now - lastTry >= 1000 && tries < 8) {
                lastTry = now;
                Vector3 to = vec(g_cfg.autotestAt[0], g_cfg.autotestAt[1], g_cfg.autotestAt[2]);
                if (tries % 2 == 0) {
                    ENTITY::SET_ENTITY_COORDS_NO_OFFSET(me, to, FALSE, FALSE, FALSE, -1.0f);
                    ENTITY::SET_ENTITY_HEADING(me, g_cfg.autotestAt[3]);
                } else {
                    PLAYER::START_PLAYER_TELEPORT(::vimp::gamehost::ped::local_player_index(), to, g_cfg.autotestAt[3], TRUE, TRUE, TRUE, FALSE, FALSE, FALSE);
                }
                logf("autotest: moving to %.1f %.1f %.1f (try %d, %s), we are %.0f m away", to.x, to.y, to.z, tries + 1,
                     tries % 2 == 0 ? "SET_ENTITY_COORDS_NO_OFFSET" : "START_PLAYER_TELEPORT", std::sqrt(dx * dx + dy * dy));
                ++tries;
                g_at.readySince = now;  // the 10 s count again from here
                return;
            }
            if (there && now - lastTry < 3000) return;  // let the ground load
        }
        if (now - g_at.readySince < 10000) return;
        g_at.start[0] = at.x;
        g_at.start[1] = at.y;
        g_at.start[2] = at.z;
        float h = g_cfg.vista ? 0.0f : entity_view::heading(me);  // radians in this build; vista: north
        g_at.fwd[0] = -std::sin(h);
        g_at.fwd[1] = std::cos(h);
        g_at.right[0] = std::cos(h);
        g_at.right[1] = std::sin(h);
        std::memcpy(g_at.origin, g_at.start, sizeof g_at.origin);
        g_at.part = 0;
        g_at.partStart = now;
        g_mtotal = MirrorStats{};  // the teleport is not part of the run
        g_at.base = g_mtotal;
        std::memcpy(g_at.last, g_at.start, sizeof g_at.last);
        logf("autotest: start at %.1f %.1f %.1f, move=%s", at.x, at.y, at.z, "lead");
        return;
    }
    if (g_at.settleUntil) {
        // Clearing our tasks while running, then holding keys, crashed the game (0xc0000005, always at the
        // start of a keyboard part): we stop first, then clear, then the next part begins.
        if (now < g_at.settleUntil) return;
        g_at.settleUntil = 0;
        TASK::CLEAR_PED_TASKS(me, FALSE, FALSE);
        g_at.partStart = now;
        g_at.base = g_mtotal;
        g_at.last[0] = at.x;
        g_at.last[1] = at.y;
        return;
    }
    int nParts = 0;
    const AtPart* parts = atParts(nParts);
    const AtPart& pt = parts[g_at.part];
    float mx = at.x - g_at.last[0], my = at.y - g_at.last[1];
    g_at.moved += std::sqrt(mx * mx + my * my);
    g_at.last[0] = at.x;
    g_at.last[1] = at.y;
    if (g_lastLocalFlags & F_JUMP) {
        static uint64_t lastSeen = 0;
        if (now - lastSeen > 900) ++g_at.localJumps;
        lastSeen = now;
    }
    uint64_t in = now - g_at.partStart;
    // The car parts.
    if (pt.route >= 5) {
        bool inCar = pedread::read(me, pedread::State::in_any_vehicle);
        if (pt.route == 5 && !g_at.carOrdered) {
            // car_try: which native finds a car (logged before the call, so a crash names it).
            // GET_CLOSEST_VEHICLE crashed the game (21:51, write to 0x0).
            if (g_cfg.carTry == "pool") {
                // The vehicle pool: every loaded vehicle's model key. Check with the ped pool (Jason's key).
                int used = 0, valid = 0;
                {
                    Ped mePed = pedread::local_ped();
                    logf("autotest: car: resolving our ped to its entity (+0xC51680)");
                    uintptr_t e = resolveEntity(&mePed);
                    logf("autotest: car: our ped entity %p", reinterpret_cast<void*>(e));
                    if (e) scanForKey(e, modelOf(mePed), "our ped");
                }
                logf("autotest: car: reading the ped pool");
                auto peds = poolModels(3, 4096, used, valid);
                logf("autotest: car: ped pool: %d used, %d read, %zu models", used, valid, peds.size());
                for (size_t i = 0; i < peds.size() && i < 6; ++i)
                    logf("autotest: car:   ped model 0x%016llX name joaat 0x%08X x%d", (unsigned long long)peds[i].key, peds[i].nameHash, peds[i].count);
                logf("autotest: car: reading the vehicle pool");
                auto vehs = poolModels(2, 8192, used, valid);
                logf("autotest: car: vehicle pool: %d used, %d read, %zu models", used, valid, vehs.size());
                FILE* f = _fsopen((g_dir + "vimp-car-model.txt").c_str(), "a", _SH_DENYNO);
                for (auto& v : vehs) {
                    logf("autotest: car:   vehicle model 0x%016llX name joaat 0x%08X x%d", (unsigned long long)v.key, v.nameHash, v.count);
                    if (f) std::fprintf(f, "0x%016llX joaat 0x%08X x%d (pool)\n", (unsigned long long)v.key, v.nameHash, v.count);
                }
                if (f) std::fclose(f);
                g_at.car = Vehicle{};
                for (auto& v : vehs) {
                    logf("autotest: car: calling IS_MODEL_A_VEHICLE 0x%016llX", (unsigned long long)v.key);
                    BOOL isVeh = gta::invoke<BOOL>(0xD21824F5CAB09D98ull, v.key);
                    logf("autotest: car: it returned %d; calling spawnVehicle", isVeh);
                    if (!isVeh) continue;
                    Vector3 pos = vec(at.x + g_at.fwd[0] * 6.0f, at.y + g_at.fwd[1] * 6.0f, at.z + 0.5f);
                    Vehicle made;
                    BOOL ok = spawnGameEntity(vimp::gamehost::SpawnKind::vehicle, v.key, pos, 0.0f, &made);
                    logf("autotest: car: spawnVehicle 0x%016llX: %d", (unsigned long long)v.key, ok);
                    if (ok && made.valid()) {
                        ENTITY::SET_ENTITY_AS_MISSION_ENTITY(made, TRUE, TRUE);
                        g_at.car = made;
                        break;
                    }
                }
            } else if (g_cfg.carTry == "model") {
                // A known model made 6 m ahead (players_only leaves no parked cars to take): /car's first one.
                Vector3 pos = vec(at.x + g_at.fwd[0] * 6.0f, at.y + g_at.fwd[1] * 6.0f, at.z + 0.5f);
                Vehicle made;
                BOOL ok = spawnGameEntity(vimp::gamehost::SpawnKind::vehicle, kCarModels[0], pos, 0.0f, &made);
                logf("autotest: car: spawnVehicle 0x%016llX: %d", (unsigned long long)kCarModels[0], ok);
                g_at.car = ok ? made : Vehicle{};
                if (g_at.car.valid()) ENTITY::SET_ENTITY_AS_MISSION_ENTITY(g_at.car, TRUE, TRUE);
            } else if (g_cfg.carTry == "ray") {
                // Capsule sweeps (3 m wide, 60 m long) in 8 directions, vehicles only (flag 2), one per frame below.
                g_at.rayDir = 0;
                g_at.rayHandle = 0;
                g_at.car = Vehicle{};
            } else if (g_cfg.carTry == "lastb") {
                logf("autotest: car: calling VI_GET_PLAYERS_LAST_VEHICLE_B");
                g_at.car = PLAYER::VI_GET_PLAYERS_LAST_VEHICLE_B();
            } else {
                logf("autotest: car: calling GET_PLAYERS_LAST_VEHICLE");
                g_at.car = PLAYER::GET_PLAYERS_LAST_VEHICLE();
            }
            logf("autotest: car: got %s", g_at.car.valid() ? "a vehicle" : "nothing");
            if (g_at.car.valid() && !entity_view::exists(g_at.car)) g_at.car = Vehicle{};
            if (g_at.car.valid()) {
                Vector3 c = entity_view::coords(g_at.car, FALSE);
                float away = std::hypot(c.x - at.x, c.y - at.y);
                logf("autotest: car 0x%016llX at %.1f %.1f %.1f (%.0f m away), getting in",
                     (unsigned long long)gta::invoke<uint64_t>(0x6DEF2C9A2589560Cull, g_at.car), c.x, c.y, c.z, away);
                if (away > 15.0f) {
                    PLAYER::START_PLAYER_TELEPORT(::vimp::gamehost::ped::local_player_index(), vec(c.x + 3.0f, c.y, c.z + 0.5f), 0.0f, TRUE, TRUE, TRUE, FALSE, FALSE, FALSE);
                    logf("autotest: car: teleporting beside it");
                }
                logf("autotest: car: unlocking and TASK_ENTER_VEHICLE");
                vimp::gamehost::unlock_vehicle_doors({g_at.car.a, g_at.car.b});
                TASK::TASK_ENTER_VEHICLE(me, g_at.car, 12000, -1, 2.0f, 1);
            } else {
                logf("autotest: no car within 60 m");
            }
            g_at.carOrdered = true;
        }
        if (pt.route == 5 && g_cfg.carTry == "ray" && !g_at.car.valid() && g_at.rayDir < 8) {
            if (!g_at.rayHandle) {
                float a = g_at.rayDir * 0.785398f;
                Vector3 from = vec(at.x, at.y, at.z + 0.5f), to = vec(at.x + std::cos(a) * 60.0f, at.y + std::sin(a) * 60.0f, at.z + 0.5f);
                logf("autotest: car: calling START_SHAPE_TEST_CAPSULE, direction %d", g_at.rayDir);
                g_at.rayHandle = SHAPETEST::START_SHAPE_TEST_CAPSULE(from, to, 3.0f, g_cfg.carRayFlags, me, 7);
                logf("autotest: car: shape test handle %d", g_at.rayHandle);
                if (!g_at.rayHandle) g_at.rayDir = 8;
            } else {
                alignas(16) uint8_t hit[32] = {}, end[32] = {}, normal[32] = {}, ent[32] = {};
                if (g_at.rayDir == 0 && !g_at.rayLogged) logf("autotest: car: calling GET_SHAPE_TEST_RESULT");
                g_at.rayLogged = true;
                int st = static_cast<int>(gta::invoke<uint64_t>(0xAEF704E212175383ull, g_at.rayHandle, (uint64_t)(uintptr_t)hit,
                                                               (uint64_t)(uintptr_t)end, (uint64_t)(uintptr_t)normal, (uint64_t)(uintptr_t)ent, 0ull));
                Vehicle hv;
                std::memcpy(&hv, ent, sizeof hv);
                uint64_t e = hv.a | hv.b;
                float ep[3];
                std::memcpy(ep, end, 12);
                logf("autotest: car: direction %d: status %d, hit %d, entity 0x%llX, at %.1f %.1f %.1f", g_at.rayDir, st, hit[0],
                     (unsigned long long)e, ep[0], ep[1], ep[2]);
                if (st != 1) {  // 1: not done yet (GTA V); 2 done; 0 bad handle
                    if (hit[0] && e) {
                        Vehicle v = hv;
                        if (entity_view::exists(v) && ENTITY::IS_ENTITY_A_VEHICLE(v)) {
                            g_at.car = v;
                            g_at.carOrdered = false;  // the block above gets in it next frame
                            g_cfg.carTry = "found";
                        }
                    }
                    ++g_at.rayDir;
                    g_at.rayHandle = 0;
                }
            }
        }
        static bool putIn = false;
        if (pt.route == 5 && g_at.car.valid() && !inCar && in > pt.ms - 1500 && !putIn) {
            PED::SET_PED_INTO_VEHICLE(me, g_at.car, -1);  // did not get in by itself: put in
            logf("autotest: put in the car (the enter task did not finish)");
            putIn = true;
        }
        if (pt.route == 6 && !g_at.carOrdered && inCar && g_at.car.valid()) {
            Vector3 to = vec(at.x + g_at.fwd[0] * 150.0f, at.y + g_at.fwd[1] * 150.0f, at.z);
            TASK::TASK_VEHICLE_DRIVE_TO_COORD(me, g_at.car, to, 14.0f, 0, 0, 786603, 4.0f, -1.0f);
            logf("autotest: driving to %.1f %.1f", to.x, to.y);
            g_at.carOrdered = true;
        }
        if (pt.route == 7 && !g_at.carOrdered && inCar) {
            TASK::TASK_LEAVE_ANY_VEHICLE(me, 0, 0);
            g_at.carOrdered = true;
        }
    }
    if (pt.keys == 6 && in % 4000 < 1500) {  // stop and go: stand 1.5 s of every 4
        if (now >= g_at.lastOrder + 250) {
            TASK::TASK_STAND_STILL(me, 300);
            g_at.lastOrder = now;
        }
        return;
    }
    // Walk orders, like a remote's: to the next point of the route.
    if (pt.gait && now >= g_at.lastOrder + 250) {
        Vector3 to = atPoint(pt.route, g_at.wp);
        if (pt.route == 4) {
            auto mr = g_remotes.find(kMirrorId);
            if (mr != g_remotes.end() && mr->second.spawned) {
                Vector3 c = entity_view::coords(mr->second.ped, FALSE);
                float ex = c.x - at.x, ey = c.y - at.y, el = std::sqrt(ex * ex + ey * ey);
                if (el > 0.1f) to = vec(c.x + ex / el * 4.0f, c.y + ey / el * 4.0f, c.z);  // through it
                static uint64_t lastNear = 0;
                if (el < 1.0f && now - lastNear > 1000) {
                    lastNear = now;
                    logf("autotest: bump: %.2f m from the copy", el);
                }
            }
        }
        float dx = to.x - at.x, dy = to.y - at.y;
        if (pt.route != 4 && dx * dx + dy * dy < 1.5f * 1.5f) to = atPoint(pt.route, ++g_at.wp);
        TASK::TASK_GO_TO_COORD_ANY_MEANS(me, to, static_cast<float>(pt.gait), Entity{}, FALSE, 0, 0.0f);
        g_at.lastOrder = now;
    }
    // Jumps, spread over the part.
    if (g_at.jumpKeyAt && now >= g_at.jumpKeyAt) {
        g_at.jumpKeyAt = 0;
        std::string on;
        for (int i = 0; i < 600; ++i)
            if (TASK::GET_IS_TASK_ACTIVE(me, i)) on += " " + std::to_string(i);
        logf("autotest: standing jump: front %d, tasks on:%s; pressing B", gameInFront() ? 1 : 0, on.c_str());
        atKey(true);
        g_at.keyVk = 'B';
        g_at.keyDown = true;
        g_at.keyUpAt = now + 120;
    }
    if (pt.jumps && g_at.jumpsDone < pt.jumps && in > static_cast<uint64_t>(g_at.jumpsDone + 1) * pt.ms / (pt.jumps + 1)) {
        ++g_at.jumpsDone;
        if (!pt.gait && gameInFront()) {
            // Standing: no orders at all for a second, then the key.
            TASK::CLEAR_PED_TASKS(me, FALSE, FALSE);
            g_at.jumpKeyAt = now + 1000;
        } else if (gameInFront()) {
            // Any order still on us (a walk order, or the last part's when this one stands) swallows the key:
            // let go of it for the jump.
            TASK::CLEAR_PED_TASKS(me, FALSE, FALSE);
            if (pt.gait) g_at.lastOrder = now + 700;
            atKey(true);
            g_at.keyVk = 'B';
            g_at.keyDown = true;
            g_at.keyUpAt = now + 120;
        } else {
            TASK::TASK_JUMP(me, FALSE);
        }
    }
    if (pt.keys && pt.keys <= 2 && !g_at.held && gameInFront()) {
        atKey(true, 'W');
        if (pt.keys == 2) atKey(true, VK_SPACE);
        g_at.held = pt.keys;
    }
    if (pt.keys == 5 && in > static_cast<uint64_t>(g_at.tpDone + 1) * 6000) {
        ++g_at.tpDone;
        float h = entity_view::heading(me) / 57.29578f;
        Vector3 to = vec(at.x - std::sin(h) * 20.0f, at.y + std::cos(h) * 20.0f, at.z + 0.5f);
        PLAYER::START_PLAYER_TELEPORT(::vimp::gamehost::ped::local_player_index(), to, entity_view::heading(me), TRUE, TRUE, TRUE, FALSE, FALSE, FALSE);
        logf("autotest: teleport %d, 20 m ahead", g_at.tpDone);
        g_at.lastOrder = now + 1500;  // a new walk order after the teleport lands
    }
    if (pt.keys == 3 && gameInFront()) {
        // Weapon wheel: TAB held 0.4-2.4 s with the mouse pushed one way (each wheel part another way), let go.
        static const int kDir[][2] = {{1, 0}, {0, 1}, {-1, 0}, {0, -1}};
        if (!g_at.held && in > 400) {
            atKey(true, VK_TAB);
            g_at.held = 3;
            ++g_at.wheelTurn;
        }
        if (g_at.held == 3 && in < 2400 && now >= g_at.lastOrder + 50) {
            const int* d = kDir[g_at.wheelTurn % 4];
            atMouse(d[0] * 40, d[1] * 40);
            g_at.lastOrder = now;
        }
        if (g_at.held == 3 && in >= 2400) {
            atKey(false, VK_TAB);
            g_at.held = -1;  // done for this part
        }
    }
    if (pt.keys == 4 && gameInFront()) {
        if (!g_at.held && in < 600) {
            // First look up (the sky over the sea), so no shot goes near people: mouse up in small steps.
            if (now >= g_at.lastOrder + 30) {
                atMouse(0, 60);  // larp: mouse down looks up (-60 aimed at the ground, 21:40)
                g_at.lastOrder = now;
            }
        } else if (!g_at.held) {
            atKey(true, 'Z');
            g_at.held = 4;
            g_at.lastOrder = now;
        }
        if (g_at.held == 4 && in > 1000 && in < pt.ms - 500 && now >= g_at.lastOrder + 500) {
            atKey(true, 'X');
            g_at.keyDown = true;  // let go of X in 120 ms (keyUpAt below)
            g_at.keyVk = 'X';
            g_at.keyUpAt = now + 120;
            g_at.lastOrder = now;
        }
    }
    if (in < pt.ms) return;
    if (g_at.held == 1 || g_at.held == 2) {
        atKey(false, 'W');
        if (g_at.held == 2) atKey(false, VK_SPACE);
    }
    if (g_at.held == 3) atKey(false, VK_TAB);
    if (g_at.held == 4) atKey(false, 'Z');
    g_at.held = 0;
    atPartReport(pt, now);
    if (pt.gait) {
        TASK::TASK_STAND_STILL(me, 1500);
        g_at.settleUntil = now + 1600;
    } else {
        TASK::CLEAR_PED_TASKS(me, FALSE, FALSE);
    }
    if (++g_at.part >= nParts) {
        const MirrorStats& m = g_mtotal;
        logf("autotest: done | whole run: mirror off avg %.2f m, max %.2f m, along the motion %+.2f m, placed %d | jumps:%s",
             m.n ? m.errSum / m.n : 0.0, m.errMax, m.lagN ? m.lagSum / m.lagN : 0.0, m.placed, jumpSummary().c_str());
        g_at.done = true;
        return;
    }
    g_at.partStart = now;
    g_at.base = g_mtotal;
    g_at.wp = 0;
    g_at.carOrdered = false;
    g_at.tpDone = 0;
    g_at.jumpsDone = 0;
    g_at.localJumps = 0;
    g_at.moved = 0;
    // Each part from where the last one ended (vista: all from the same origin, under the camera).
    if (!g_cfg.vista) {
        g_at.start[0] = at.x;
        g_at.start[1] = at.y;
    }
}

// ---- observe: a second game measures a remote player (the real path: network, 120 ms delay) ----
// observe=1 (VIMP_OBSERVE=1): we go 6 m beside the first remote player and stay near it; its numbers
// go in the log like the mirror's ("mirror:" lines every 10 s) and "observe: summary" every 30 s.
void observeStep(Ped me, uint64_t now) {
    static uint64_t lastMove = 0, lastSum = 0;
    for (auto& [id, rm] : g_remotes) {
        if (id == kMirrorId || rm.kind != ENTITY_PLAYER || !rm.spawned) continue;
        Vector3 them = entity_view::coords(rm.ped, FALSE), mine = entity_view::coords(me, FALSE);
        float dx = them.x - mine.x, dy = them.y - mine.y;
        if (g_cfg.observeMove && g_devTools && dx * dx + dy * dy > 40.f * 40.f && now - lastMove > 3000) {
            ENTITY::SET_ENTITY_COORDS(me, vec(them.x + 6.f, them.y + 6.f, them.z), FALSE, FALSE, FALSE, TRUE, -1.0f);
            logf("observe: moved beside player %u (%s) at %.1f %.1f %.1f", id, rm.name.c_str(), them.x, them.y, them.z);
            lastMove = now;
        }
        break;
    }
    if (now - lastSum >= 30000) {
        lastSum = now;
        const MirrorStats& m = g_mtotal;
        if (m.n)
            logf("observe: summary | remote off avg %.2f m, max %.2f m, along the motion %+.2f m, speed %.0f%%, gait matches %d%% (by speed %d%%), placed %d | gaits by speed (asked: still/walk/run/sprint) %s | shots seen %d, aim facing off %.0f deg (%d frames) | jumps:%s",
                 m.errSum / m.n, m.errMax, m.lagN ? m.lagSum / m.lagN : 0.0, m.wantSpeedSum > 0 ? m.speedSum * 100 / m.wantSpeedSum : 0.0,
                 m.gaitMatch * 100 / m.n, m.gaitSpeedMatch * 100 / m.n, m.placed, gaitMatrix(m, nullptr, true).c_str(), m.shotsIn,
                 m.aimN ? m.aimErrSum / m.aimN : 0.0, m.aimN, jumpSummary().c_str());
        if (m.carN)
            logf("observe: remote car | %d frames, off its pose before placing avg %.2f m, max %.2f m, rose above it up to %.2f m | "
                 "driver in its seat %d%% (%d frames)",
                 m.carN, m.carErrSum / m.carN, m.carErrMax, m.carRiseMax, m.carDriverN ? m.carDriverIn * 100 / m.carDriverN : 0,
                 m.carDriverN);
    }
}

// ---- the script ---------------------------------------------------------------------------------
#include "freeroam.h"
#include "population.h"
#include "clearworld.h"
#include "mapreveal.h"
#include "frontend.h"
#include "pausekeep.h"

gamehud::Hold g_gameHud;
gamehud::Own g_gameHudOwn;     // the player's own values, as in vimp-gamehud.txt
std::string g_gameHudOwnText;  // what the file holds
bool g_gameHudOwnRead = false, g_gameHudOwnGiven = false;
size_t g_gameHudOwnBack = 0;
bool g_gameHudFault = false;
uint8_t g_gameHudShown = 0;
uintptr_t g_gameHudGetter = 0;

int guardedGameHud(const gamehud::Want& want) {
    __try {
        uintptr_t base = reinterpret_cast<uintptr_t>(vimp::host::gameBase());
        uintptr_t holder = *reinterpret_cast<uintptr_t*>(base + gamehud::kProfileHolder);
        if (!holder) return 0;
        uintptr_t settings = *reinterpret_cast<uintptr_t*>(holder + 8);
        if (!settings) return 0;
        uintptr_t vt = *reinterpret_cast<uintptr_t*>(settings);
        if (!vt) return -1;
        g_gameHudGetter = *reinterpret_cast<uintptr_t*>(vt + gamehud::kGetterSlot * sizeof(uintptr_t)) - base;
        if (g_gameHudGetter != gamehud::kSettingsGetter) return -1;
        uint8_t* block = reinterpret_cast<uint8_t*>(settings + gamehud::kSettingsAt);
        if (!g_gameHudOwnGiven) {
            g_gameHudOwnGiven = true;
            g_gameHudOwnBack = g_gameHudOwn.giveBack(block);
        }
        if (!g_gameHud.apply(block, want)) return -1;
        g_gameHudOwn.follow(block, g_gameHud);
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return -1; }
}

std::string gameHudOwnPath() { return g_dir + "vimp-gamehud.txt"; }

void gameHudOwnRead() {
    g_gameHudOwnRead = true;
    FILE* f = _fsopen(gameHudOwnPath().c_str(), "rb", _SH_DENYNO);
    if (!f) return;
    char buf[1024];
    const size_t n = std::fread(buf, 1, sizeof buf, f);
    std::fclose(f);
    g_gameHudOwnText.assign(buf, n);
    g_gameHudOwn.read(g_gameHudOwnText);
}

void gameHudOwnWrite() {
    const std::string text = g_gameHudOwn.text();
    if (text == g_gameHudOwnText) return;
    g_gameHudOwnText = text;
    const std::string path = gameHudOwnPath();
    if (text.empty()) {
        DeleteFileA(path.c_str());
        return;
    }
    const std::string fresh = path + ".new";
    FILE* f = _fsopen(fresh.c_str(), "wb", _SH_DENYWR);
    bool ok = f != nullptr;
    if (f) {
        ok = std::fwrite(text.data(), 1, text.size(), f) == text.size();
        ok = std::fclose(f) == 0 && ok;
    }
    if (!ok || !MoveFileExA(fresh.c_str(), path.c_str(), MOVEFILE_REPLACE_EXISTING))
        logf("gamehud: %s could not be written: a setting may stay off after the game closes on this server", path.c_str());
}

void gameHudStep() {
    const uint8_t off = g_gamePacksOff;
    if (g_gameHudFault) return;
    if (!g_gameHudOwnRead) gameHudOwnRead();
    const gamehud::Want want(off, &scripts::interfaceAsks());
    if (!want.any() && !g_gameHud.any() && !g_gameHudShown && !g_gameHudOwn.any()) return;
    if (::vimp::gamehost::runtime_info().game_build_stamp() != gamehud::kBuild) {
        g_gameHudFault = true;
        logf("gamehud: vimp_game_* and SetGameInterfaceOption: only game build 1.0.2.1 is known, the game's own displays stay");
        return;
    }
    const int r = guardedGameHud(want);
    if (r < 0) {
        g_gameHudFault = true;
        logf("gamehud: vimp_game_* and SetGameInterfaceOption: the game's settings are not where build 1.0.2.1 has them (getter +0x%llX), the game's own displays stay",
             static_cast<unsigned long long>(g_gameHudGetter));
        return;
    }
    if (r == 0) return;
    if (g_gameHudOwnBack) logf("gamehud: %zu interface settings the game had saved as a server had them are the player's own again", g_gameHudOwnBack);
    g_gameHudOwnBack = 0;
    gameHudOwnWrite();
    if (off == g_gameHudShown) return;
    g_gameHudShown = off;
    if (!off) {
        logf("gamehud: the player's own interface settings are back");
        return;
    }
    std::string names;
    for (int p = 0; p < gamehud::kPackCount; ++p)
        if (off & (1u << p)) names += std::string(names.empty() ? "" : ", ") + gamehud::kPackConvar[p];
    logf("gamehud: off on this server: %s (%zu of the player's interface settings)", names.c_str(), gamehud::countOff(off));
}

void gameHudRestore() {
    if (g_gameHud.any() && !g_gameHudFault) guardedGameHud(gamehud::Want());
}
// The entity of a vehicle of this game that the others see too (ours, shared traffic, a remote's copy). shared: it
// is one of those; 0 with shared: its CLAIM has no answer yet. Defined after trafficsync.h.
uint16_t sharedVehicleNet(Vehicle v, bool& shared);
#include "npcsync.h"
#include "moved.h"
#include "doors.h"
#include "objsync.h"
#include "pedactivity.h"
#include "speechsync.h"
#include "speechlog.h"
#include "trafficsync.h"
#include "movedsync.h"
#include "doorsync.h"
uint16_t sharedVehicleNet(Vehicle v, bool& shared) {
    shared = false;
    if (!v.valid()) return 0;
    for (auto& [local, mv] : g_myVehicles)
        if (mv.veh == v) {
            shared = true;
            return mv.net;
        }
    for (auto& [local, sv] : trafficsync::g.mine)
        if (sv.ref == v) {
            shared = true;
            return sv.net;
        }
    for (auto& [net, rm] : g_remotes)
        if (rm.kind == ENTITY_VEHICLE && rm.spawned && !rm.left && rm.ped == v && net < 0xFF00) {
            shared = true;
            return net;
        }
    return 0;
}
#include "platesync.h"
#include "dentrestore.h"
#include "deformationsync.h"
#include "vehicle_shop.h"
#include "tuningsync.h"
std::vector<scripts::Env::Networked> networkedEntities() {
    std::vector<scripts::Env::Networked> out;
    if (g_myId < 0) return out;
    const auto add = [&](Entity e, uint16_t net, uint8_t kind) {
        if (!net || net >= 0xFF00 || !e.valid() || !entity_view::exists(e)) return;
        auto owner = g_netOwner.find(net);
        out.push_back({e, net, kind == ENTITY_PLAYER ? net : owner == g_netOwner.end() ? 0 : owner->second, kind == ENTITY_VEHICLE});
    };
    add(pedread::local_ped(), static_cast<uint16_t>(g_myId), ENTITY_PLAYER);
    for (auto& [net, rm] : g_remotes)
        if (rm.spawned && !rm.left) add(rm.ped, net, rm.kind);
    for (auto& [local, mv] : g_myVehicles) add(mv.veh, mv.net, ENTITY_VEHICLE);
    for (auto& [local, car] : trafficsync::g.mine) add(car.ref, car.net, ENTITY_VEHICLE);
    for (auto& [local, person] : npcsync::g.mine) add(person.ref, person.net, ENTITY_PED);
    return out;
}

// Where an entity is, without a reference: x and y from the origin of a 32 m cell, z, then the cell (docs/
// ENGINE-ADDRESSES.md). false: not readable, or no cell (attached to another entity). Only on build 1.0.2.1.
bool cellPos(uintptr_t e, float& x, float& y, float& z) {
    uint32_t cell = 0;
    if (!readF32(e + 0x70, x) || !readF32(e + 0x74, y) || !readF32(e + 0x78, z) || !readU32(e + 0x7C, cell)) return false;
    const auto cx = static_cast<int16_t>(cell & 0xFFFF), cy = static_cast<int16_t>(cell >> 16);
    if (cx == INT16_MIN || cy == INT16_MIN) return false;
    x += cx * 32.0f, y += cy * 32.0f;
    return true;
}

// The people and cars within `radius` m of `at`, us and the ones between games always among them.
std::vector<Entity> entitiesNear(Vector3 at, float radius) {
    std::vector<Entity> out;
    const auto add = [&](Entity e) {
        for (const Entity& o : out)
            if (o.a == e.a && o.b == e.b) return;
        out.push_back(e);
    };
    const auto within = [&](float x, float y, float z) {
        x -= at.x, y -= at.y, z -= at.z;
        return x * x + y * y + z * z <= radius * radius;
    };
    for (const auto& n : networkedEntities()) {
        const Vector3 c = entity_view::coords(n.entity, FALSE);
        if (within(c.x, c.y, c.z)) add(n.entity);
    }
    if (::vimp::gamehost::runtime_info().game_build_stamp() != 1794606036u || clearworld::g_refBroken) return out;
    for (int type : {2, 3})
        for (uintptr_t p : poolEntries(type, 8192)) {
            float x = 0, y = 0, z = 0;
            Entity e;
            if (cellPos(p, x, y, z) && within(x, y, z) && clearworld::refOf(p, e)) add(e);
        }
    return out;
}

// A vehicle our game moves for everyone: one of ours, or shared traffic of ours.
bool ourVehicle(const Entity& e) {
    for (const auto& [local, mv] : g_myVehicles)
        if (mv.net && mv.veh.a == e.a && mv.veh.b == e.b) return true;
    return trafficsync::ours(e);
}

std::vector<Entity> entityPool(int type) {
    std::vector<Entity> out;
    if (::vimp::gamehost::runtime_info().game_build_stamp() != 1794606036u || clearworld::g_refBroken) {
        for (const auto& n : networkedEntities())
            if (type == (n.vehicle ? 2 : 3)) out.push_back(n.entity);
        return out;
    }
    auto entries = poolEntries(type, 8192);
    // The nearest first: they are the ones listed when the table of references has no room for all (refbudget.h).
    const Ped me = pedread::local_ped();
    if (me.valid() && entity_view::exists(me)) {
        const Vector3 at = entity_view::coords(me, FALSE);
        std::vector<std::pair<float, uintptr_t>> byDistance;
        byDistance.reserve(entries.size());
        for (uintptr_t p : entries) {
            float x = 0, y = 0, z = 0, d = 1e30f;
            if (cellPos(p, x, y, z)) {
                x -= at.x, y -= at.y, z -= at.z;
                d = x * x + y * y + z * z;
            }
            byDistance.emplace_back(d < 1e30f ? d : 1e30f, p);  // also when it is not a number
        }
        std::sort(byDistance.begin(), byDistance.end());
        for (size_t i = 0; i < byDistance.size(); ++i) entries[i] = byDistance[i].second;
    }
    const auto who = type == 2 || type == 3 ? refbudget::For::Client : refbudget::For::List;
    for (uintptr_t p : entries) {
        Entity e;
        if (clearworld::refOf(p, e, who)) out.push_back(e);
    }
    return out;
}

#include "crimesync.h"
#include "playerorders.h"
#include "gameeventsync.h"
#include "polishsync.h"
#include "passenger.h"
#include "paxtest.h"
#include "carry.h"
#include "gearsync.h"
#include "emotesync.h"
#include "effectsync.h"
#include "unseensync.h"

// TaskPlayAnim on our own ped (the others see it, emotesync.h) or one CreatePed made (scripts.h playPedAnim), the dictionary loaded by the script first. The game
// reads the parameters while the clip plays, so each ped's stay in a place of its own.
const char* scriptPedAnim(Entity ped, const scriptpeds::Anim& a) {
    alignas(16) static uint8_t blocks[scriptpeds::kInAll][scriptpeds::kAnimBlock];
    if (Ped me = pedread::local_ped(); me.valid() && ped == me) return emotesync::play(me, a);
    const int slot = g_scriptPeds.slotOf(ped);
    if (slot < 0) return "not your own ped, nor one CreatePed made";
    if (!entity_view::exists(ped)) return "the ped is gone";
    if (ENTITY::IS_ENTITY_DEAD(ped)) return "the ped is dead";
    if (!scriptPedTakesOrders(ped)) return "the ped is too far away";
    if (!gearsync::dictLoaded(a.dict)) return "the dictionary is not loaded";
    scriptpeds::animParams(blocks[slot], a);
    return gearsync::playScripted(ped, blocks[slot]) ? nullptr : "the game failed";
}

#include "lookat.h"
#include "grimesync.h"
#include "typingsync.h"
#include "ridesync.h"
#include "heldbysync.h"
#include "indoorsync.h"
#include "towsync.h"
#include "fuelsync.h"
#include "trainsync.h"
#include "slowmo.h"
#include "actionprobe.h"
#include "phone.h"
#include "perf.h"
#include "console.h"

// conn_lost: the countdown ran out. A BYE (the server would drop us anyway), the other players' copies taken away, our
// lanes reset; no more HELLOs (g_lost.dropped).
// Also the pause menu's Disconnect (g_leftByChoice), and the server putting us out (g_lost.out: it has dropped us
// already, so no BYE).
void netDisconnect(uint64_t now) {
    if (g_leftByChoice)
        logf("net: disconnected: the player left the server");
    else if (g_lost.out)
        logf("net: disconnected: the server put us out (%s)", g_refused.c_str());
    else
        logf("net: the server sent nothing for %llu s: disconnected%s", (unsigned long long)((now - g_lastHeard) / 1000),
             " (join again from the launcher)");
    if (!g_lost.out) sendMsg(Writer(BYE));
    for (auto it = g_remotes.begin(); it != g_remotes.end();) {
        if (it->first == kMirrorId) { ++it; continue; }
        deletePed(it->second);
        it = g_remotes.erase(it);
    }
    g_myId = -1;
    g_standIn.clear();
    g_srvGlobalBlips = false;
    pblips::clearGlobal();
    g_lastFromServer = 0;
    g_everJoined = false;
    g_lateness.clear();
    g_relSend = RelSend{};
    g_relRecv = RelRecv{};
    g_netCaps = 0;
    g_sessionToken.store(0, std::memory_order_relaxed);
    g_tokens.rejoin();
    g_quantDec.reset();
    vsync::reset();
    platesync::reset();
    signtext::reset();
    objsync::reset();
    movedsync::reset();
    effectsync::hello();
    doorsync::reset();
    pedactivity::reset();
    trafficsync::reset();
    crimesync::reset();
    playerorders::reset(pedread::local_ped());
    polishsync::reset();
    tuningsync::reset();
    deformationsync::reset();
    wsync::reset();  // a clock the server stopped runs again
    g_controlsVersion.clear();
    scripts::reset();
    gesync::reset();
    propsync::leave();
    drops::reset();
    logsend::reset();
    integrity::stop();
    ui::rosterReset();
    g_lostAt = now;
}

// ---- the server's form while we wait to be let in (presentCard; joincard.h, joincard.html) -------------------------
// The page window says our BYE when this process ends without a word (closed, killed, crashed): it is told what to say as
// we join, when the server gives us our token, and when we leave.
void goodbyeStep() {
    static int said = -1;
    static uint32_t saidToken = 0;
    const uint32_t tok = g_sessionToken.load(std::memory_order_relaxed);
    if (g_myId == said && tok == saidToken) return;
    said = g_myId;
    saidToken = tok;
    sockaddr_storage ours{};
    int len = sizeof ours;
    if (g_myId < 0 || getsockname(g_sock, reinterpret_cast<sockaddr*>(&ours), &len) != 0) {
        nui::goodbye("", 0, "");
        return;
    }
    const uint16_t port = ntohs(ours.ss_family == AF_INET6 ? reinterpret_cast<const sockaddr_in6&>(ours).sin6_port
                                                           : reinterpret_cast<const sockaddr_in&>(ours).sin_port);
    const std::vector<uint8_t> bye = tok ? wire::wrapToken(tok, Writer(BYE).b) : Writer(BYE).b;
    nui::goodbye(server_endpoint::numeric(g_server, g_serverLen), port, std::string(bye.begin(), bye.end()));
}

// The page's buttons.
void cardCall(const std::string& name, const std::string& body) {
    if (!g_cardShown || g_myId >= 0) return;
    if (name == "submit") {
        uint32_t id = 0;
        std::string answer;
        // What the player wrote is not logged: it may be a password.
        if (joincard::readSubmit(body, id, answer) && id == g_card.id() && g_card.answer(answer)) {
            g_cardAnswered = true;
            logf("card: the player answered (%zu bytes)", answer.size());
        }
    } else if (name == "leave") {
        logf("card: the player leaves the server");
        g_leftByChoice = true;
        g_lost.dropped = true;
        g_lost.lostSince = 0;
        netDisconnect(GetTickCount64());
    }
}

// Every frame: asks for the card's pieces, sends the answer, and shows or takes away the page.
void cardStep(uint64_t now) {
    const std::string& page = joincard::kPage;
    if (g_myId >= 0 || !g_refused.empty() || g_lost.dropped || !nui::usable()) {
        g_card = joincard::Card();
        g_cardShown = 0;
        g_cardAnswered = false;
        if (nui::hasPage(page)) nui::drop(page);
        return;
    }
    for (const auto& w : g_card.due(now, g_session)) sendMsg(w);
    if (const std::string* json = g_card.json()) {
        if (g_cardShown != g_card.id()) {
            if (!nui::hasPage(page)) nui::page(page, "index.html", {{"index.html", kJoinCardHtml}});
            if (!nui::hasPage(page)) return;  // no page window: the card's text stays on the join screen
            nui::message(page, joincard::pageMessage(g_card.id(), *json, g_cfg.server, scripts::loadscreenUp()));
            nui::focus(page, true, true);
            g_cardShown = g_card.id();
            g_cardAnswered = false;
            logf("card: the server shows a form (%zu bytes)", json->size());
        } else if (g_cardAnswered && !g_card.answering()) {
            g_cardAnswered = false;
            nui::message(page, "{\"type\":\"sent\"}");
        }
    } else if (g_cardShown) {
        // Gone, or another one is on its way: the page stays for it, empty.
        g_cardShown = 0;
        g_cardAnswered = false;
        nui::message(page, "{\"type\":\"hide\"}");
        nui::focus(page, false, false);
    }
}

// ---- the player's own pages and theme (personal.h) -----------------------------------------------------------
// The player's own resources folder (personal_dir) as a path, never throwing. It is read as UTF-8 (iniText) and
// converted without std::filesystem::u8path: read as ANSI, a Windows user with a non-Latin name (a Cyrillic one)
// gave code-page bytes, u8path threw on them, and the exception ended our script right after the options were logged:
// no connection, the game went on in story mode and vimp.log stopped there.
std::filesystem::path personalPath() {
    const std::string& s = g_cfg.personalDir;
    if (s.empty()) return {};
    int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (n <= 0) return {};
    std::wstring w(static_cast<size_t>(n), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), w.data(), n);
    return std::filesystem::path(w);
}

// The theme: once, before anything is drawn. Only colours; what it holds otherwise is left for later versions.
void loadTheme() {
    if (g_cfg.personalDir.empty()) return;
    personal::Found f = personal::scan(personalPath(), false);
    int k = personal::pickTheme(f.themes, g_cfg.theme);
    if (k < 0) {
        if (!g_cfg.theme.empty() && g_cfg.theme != "none" && g_cfg.theme != "off" && g_cfg.theme != "0")
            logf("theme: %s is not installed in %s: VI:MP's own colours", g_cfg.theme.c_str(), g_cfg.personalDir.c_str());
        return;
    }
    const personal::Theme& t = f.themes[static_cast<size_t>(k)];
    std::vector<std::string> problems;
    auto colours = personal::themeColours(t.json, problems);
    for (auto& [name, rgb] : colours) kit::setColour(name, rgb);
    logf("theme: %s %s, %zu colour(s)%s", t.meta.name.c_str(), t.meta.version.c_str(), colours.size(),
         g_cfg.theme.empty() ? " (the one installed last; theme= in vimp.ini picks another, or none)" : "");
    for (auto& p : problems) logf("theme: %s: %s (left as it was)", t.meta.name.c_str(), p.c_str());
}

// The pages: shown once we are in a server and its files are in (its convars with them), unless it says
// `setr vimp_personal 0` or vimp.ini personal_pages=0; gone when we leave or it says 0. Ten times a second each
// gets the feed (personal::State): only what this player already sees.
struct PersonalPages {
    bool shown = false, said = false;
    std::vector<std::string> names;
    uint64_t joinedAt = 0, nextFeed = 0;
} g_personal;

void personalStep(Ped me, uint64_t now) {
    if (g_cfg.personalDir.empty() || !g_cfg.personalPages || !nui::usable()) return;
    if (g_myId < 0) g_personal.joinedAt = 0;
    else if (!g_personal.joinedAt) g_personal.joinedAt = now;
    std::string srv = scripts::serverConvar("vimp_personal");
    bool serverSaysNo = serverui::says(srv) == 0;
    bool want = g_myId >= 0 && now - g_personal.joinedAt > 3000 && !scripts::joinBusy() && !serverSaysNo;
    if (!want && g_personal.shown) {
        for (auto& n : g_personal.names) nui::personalDrop(n);
        logf("personal: %zu page(s) put away (%s)", g_personal.names.size(), g_myId < 0 ? "left the server" : "this server says vimp_personal 0");
        g_personal.names.clear();
        g_personal.shown = false;
    }
    if (serverSaysNo && g_myId >= 0 && !g_personal.said) {
        g_personal.said = true;
        logf("personal: this server turns personal pages off (vimp_personal 0)");
    }
    if (g_myId < 0) g_personal.said = false;
    if (want && !g_personal.shown) {
        g_personal.shown = true;
        personal::Found f = personal::scan(personalPath(), true);
        for (auto& why : f.skipped) logf("personal: left out %s", why.c_str());
        for (auto& p : f.pages) {
            nui::personalPage(p.meta.name, p.meta.page, p.files);
            g_personal.names.push_back(p.meta.name);
            logf("personal: page %s %s (%zu files, %zu KB)", p.meta.name.c_str(), p.meta.version.c_str(), p.files.size(), p.bytes / 1024);
        }
    }
    if (!g_personal.shown || g_personal.names.empty() || now < g_personal.nextFeed) return;
    g_personal.nextFeed = now + 100;
    personal::State st;
    if (me.valid()) {
        st.alive = !ENTITY::IS_ENTITY_DEAD(me);
        st.health = ENTITY::GET_ENTITY_HEALTH(me);
        st.maxHealth = ENTITY::GET_ENTITY_MAX_HEALTH(me, FALSE);
        Vector3 at = entity_view::coords(me, FALSE);
        st.x = at.x, st.y = at.y, st.z = at.z;
        st.heading = personal::headingDegrees(entity_view::heading(me));  // radians in this build
        st.camHeading = personal::headingDegrees(camYawRad());
        Vehicle v = gta::invoke<Entity>(0xE5D157829F6B52FEull, me, FALSE);  // GET_VEHICLE_PED_IS_USING
        st.inVehicle = v.valid() && pedread::read(me, pedread::State::in_any_vehicle);
        if (st.inVehicle) {
            Entity d = pedInSeat(v, -1);
            st.driver = d.a == me.a && d.b == me.b;
            st.speed = entity_view::speed(v);
            st.engine = vimp::gamehost::vehicle_engine_health({v.a, v.b});
            st.body = vimp::gamehost::vehicle_body_health({v.a, v.b});
        } else {
            st.speed = entity_view::speed(me);
        }
    }
    st.hour = CLOCK::GET_CLOCK_HOURS();
    st.minute = CLOCK::GET_CLOCK_MINUTES();
    st.weatherHash = MISC::GET_PREV_WEATHER_TYPE_HASH_NAME();
    st.voiceOn = g_voiceOn;
    st.talking = g_voiceOn && voice::talkingFn && voice::talkingFn(g_myId);
    st.voiceMode = voice::modeName(g_cfg.voiceMode);
    st.voiceRange = voice::scripted().proximity;
    st.paused = pausekeep::menuUp();
    std::string json = personal::stateJson(st);
    for (auto& n : g_personal.names) nui::personalMessage(n, json);
}

void tickBody();
// A pass of ours over 500 ms: the game stood still for it (a copy being made waits up to 300 ticks).
// vimp_stream.dll (the server's streamed files, vimp_stream.cpp), when the launcher put it in the mods folder: what
// loads after the game started is bound on the game's thread, from here. Its state goes to our log when it changes.
// The server's streamed files changed while we play (KIND_STREAM_CHANGED: the new revision, or empty for none). The
// launcher's own code downloads them (`vimp stream-fetch`, the vimp.exe that started the game: VIMP_NUI_HOST) on a
// thread of ours; vimp_stream.dll then takes the files of new names (vimp_stream_add) and binds them on the game's
// thread (vimp_stream_sync). Files the game already has under another content, and files gone, wait for the next
// join: the player is told so. Then KIND_HELLO_STREAM again with the revision taken.
namespace streamlive {
std::mutex lock;
bool running = false, again = false;
struct Result {
    bool ready = false;
    std::string text;       // for the notice
    bool ok = false;        // the files were taken: say the revision
    std::vector<uint8_t> rev;
};
std::vector<Result> done;
bool watching = false;  // a live change was given to streamfiles: its next sync summary goes to the chat

std::string runFetch() {
    char host[MAX_PATH];
    DWORD got = GetEnvironmentVariableA("VIMP_NUI_HOST", host, sizeof host);
    if (!got || got >= sizeof host) return "error\tno vimp.exe to download them with (VIMP_NUI_HOST)";
    SECURITY_ATTRIBUTES sa{sizeof sa, nullptr, TRUE};
    HANDLE rd = nullptr, wr = nullptr;
    if (!CreatePipe(&rd, &wr, &sa, 0)) return "error\tcannot make a pipe";
    SetHandleInformation(rd, HANDLE_FLAG_INHERIT, 0);
    std::string cmd = std::string("\"") + host + "\" stream-fetch";
    STARTUPINFOA si{};
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = wr;
    si.hStdError = wr;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    PROCESS_INFORMATION pi{};
    if (!CreateProcessA(nullptr, cmd.data(), nullptr, nullptr, TRUE, CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) {
        CloseHandle(rd);
        CloseHandle(wr);
        return "error\tcannot start " + std::string(host);
    }
    CloseHandle(wr);
    std::string out;
    char buf[4096];
    DWORD n = 0;
    while (ReadFile(rd, buf, sizeof buf, &n, nullptr) && n) out.append(buf, n);
    CloseHandle(rd);
    WaitForSingleObject(pi.hProcess, 10 * 60 * 1000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    // The answer is its last line (the rest, if any, is what it printed on the way).
    while (!out.empty() && (out.back() == '\n' || out.back() == '\r')) out.pop_back();
    const size_t nl = out.find_last_of('\n');
    return nl == std::string::npos ? out : out.substr(nl + 1);
}

std::vector<std::string> split(const std::string& s) {
    std::vector<std::string> v;
    size_t at = 0;
    for (;;) {
        size_t t = s.find('\t', at);
        v.push_back(s.substr(at, t == std::string::npos ? std::string::npos : t - at));
        if (t == std::string::npos) return v;
        at = t + 1;
    }
}

std::vector<uint8_t> unhex(const std::string& h) {
    std::vector<uint8_t> out;
    auto nib = [](char c) { return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : -1; };
    if (h.size() != 64) return out;
    for (size_t i = 0; i < 64; i += 2) {
        int a = nib(h[i]), b = nib(h[i + 1]);
        if (a < 0 || b < 0) return {};
        out.push_back(static_cast<uint8_t>(a * 16 + b));
    }
    return out;
}

void work() {
    for (;;) {
        Result r;
        r.ready = true;
        const std::string line = runFetch();
        const auto f = split(line);
        if (f.size() >= 3 && f[0] == "ready") {
            char res[1024] = {};
            const int n = streamfiles::add(f[1].c_str(), res, sizeof res);
            const auto parts = split(res);
            const std::string rejoin = parts.size() >= 5 ? parts[4] : "";
            if (n < 0) {
                r.text = "this server's custom models changed: join again from the VI:MP launcher to get them";
            } else {
                r.ok = true;
                r.rev = unhex(f[2]);
                r.text = (n ? std::to_string(n) + " new file(s) received" + (parts.size() >= 4 && !parts[3].empty() ? " (" + parts[3] + ")" : "")
                            : std::string("no new files to load")) +
                         (rejoin.empty() ? "" : "; join again to get the changed ones (" + rejoin + ")");
            }
        } else if (f.size() >= 1 && f[0] == "none") {
            r.text = "the server streams nothing now; what was loaded stays until you join again";
        } else {
            r.text = "could not download the changed files: " + (f.size() >= 2 ? f[1] : line);
        }
        std::lock_guard<std::mutex> l(lock);
        done.push_back(r);
        if (!again) {
            running = false;
            return;
        }
        again = false;
    }
}
}  // namespace streamlive

void streamChanged(const std::vector<uint8_t>& body) {
    logf("stream: the server's streamed files changed (%s): getting them", body.empty() ? "none now" : "new revision");
    std::lock_guard<std::mutex> l(streamlive::lock);
    if (streamlive::running) {
        streamlive::again = true;
        return;
    }
    streamlive::running = true;
    std::thread(streamlive::work).detach();
}

void streamLiveTick() {
    std::vector<streamlive::Result> got;
    {
        std::lock_guard<std::mutex> l(streamlive::lock);
        got.swap(streamlive::done);
    }
    for (auto& r : got) {
        kit::chatNote("custom models", r.text, r.ok ? kit::kSun : kit::kDanger);
        logf("stream: live change: %s", r.text.c_str());
        if (r.ok) streamlive::watching = true;
        if (r.ok && r.rev.size() == 32) {
            g_streamLiveRev = r.rev;
            sendBlob(55, g_streamLiveRev);  // KIND_HELLO_STREAM again: the revision we took
        }
    }
}

void streamTick() {
    streamLiveTick();
    static int last = 0;
    const int s = streamfiles::sync();
    // After a live change, what the game did with the files (the sync summary of vimp_stream.log), in words.
    static std::string lastStatus;
    const std::string st = streamfiles::status();
    if (st != lastStatus) {
        lastStatus = st;
        unsigned bound = 0, added = 0, late = 0, kept = 0, failed = 0;
        if (streamlive::watching &&
            sscanf(st.c_str(), "stream: sync: %u bound, %u added, %u replaced late, %u already loaded (kept the game's), %u failed", &bound,
                   &added, &late, &kept, &failed) == 5) {
            streamlive::watching = false;
            std::string t = std::to_string(added + late) + " in use now";
            if (kept) t += "; " + std::to_string(kept) + " already shown by the game, taken when it unloads them (go far away and back) or when you join again";
            if (failed) t += "; " + std::to_string(failed) + " failed (vimp_stream.log)";
            kit::chatNote("custom models", t, failed ? kit::kDanger : kit::kSun);
            logf("stream: live change: %s", t.c_str());
        }
    }
    if (s != last) {
        last = s;
        logf("stream: %s (%s)", s == 2 ? "on" : s == 1 ? "waiting for the game" : s < 0 ? "off" : "no streamed files",
             streamfiles::status().c_str());
    }
}

// Every frame: the crouch button's taps (IS_CONTROL_JUST_PRESSED, INPUT_DUCK) and the sprint button, for duckWatch.
// The first crouch tap, the first climb and the first cover press (or start of the cover task) of the session also
// start the task probe for 20 s ("tasks:" in the log, actionprobe.h), so a game shows which of the
// game's tasks a crouch, a climb and cover are.
// The cover button: INPUT_COVER, the joaat of V's name as the others here; whether this build answers to it is not known
// yet: "cover:" lines say when it was read and whether the cover task (413) ran 600 ms later.
bool guardedJustPressed(Hash action, bool& out) {
    __try {
        out = PAD::IS_CONTROL_JUST_PRESSED(0, action) != 0;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
void inputFrame(Ped me, uint64_t now) {
    static const Hash kDuck = static_cast<Hash>(joaatName("INPUT_DUCK")), kSprint = static_cast<Hash>(joaatName("INPUT_SPRINT"));
    static const Hash kCover = static_cast<Hash>(joaatName("INPUT_COVER"));
    static bool broken = false, probedDuck = false, probedClimb = false, probedCover = false;
    static uint64_t coverPressAt = 0;
    static int coverLines = 0;
    if (broken || !entity_view::exists(me)) return;
    bool tap = false, sprint = false;
    if (!guardedJustPressed(kDuck, tap) || !guardedControl(kSprint, sprint)) {
        broken = true;
        logf("input: the buttons could not be read every frame (guarded): the crouch button is not used");
        return;
    }
    g_sprintHeld = sprint;
    g_mySpeed = entity_view::speed(me);
    if (tap) ++g_duckTaps;
    bool coverTap = false;
    guardedJustPressed(kCover, coverTap);
    if (coverTap && coverLines < 20) coverPressAt = now;
    if (coverPressAt && now - coverPressAt >= 600) {
        coverPressAt = 0;
        bool in = false;
        bool ok = guardedInCover(me, in);
        ++coverLines;
        logf("cover: the cover button (INPUT_COVER) was pressed; 600 ms on, our cover task (413) %s%s", !ok ? "could not be read" : in ? "runs" : "does not run",
             coverLines == 20 ? " (last such line)" : "");
    }
    if (actionprobe::g.until) return;
    if ((coverTap || g_ourCover) && !probedCover) {
        probedCover = true;
        actionprobe::start(20, coverTap ? "the first cover press" : "the cover task starting", false);
        return;
    }
    if (tap && !probedDuck) {
        probedDuck = true;
        actionprobe::start(20, "the first crouch tap", false);
    } else if ((g_lastLocalFlags & F_CLIMB) && !probedClimb) {
        probedClimb = true;
        actionprobe::start(20, "the first climb", false);
    }
    (void)now;
}

void tick() {
    streamTick();
    uint64_t t0 = nowMs();
    static uint64_t lastStart = 0;
    g_passGap = lastStart ? t0 - lastStart : 0;
    lastStart = t0;
    g_step = "";
    crashwatch::beat(t0);  // the hang watch (crashwatch.h)
    tickBody();
    uint64_t took = nowMs() - t0;
    if (took > 500) logf("pause: our pass took %llu ms (%s)", (unsigned long long)took, *g_step ? g_step : "-");
}


// The tools that call the game for whoever sits at it (the native console and vimp-natives.run, the F8 console's test
// commands, the marks over other players, dev=1's bench) work only where the server says so (vimp_dev_tools).
void devToolsStep() {
    const bool open = server_endpoint::devToolsOpen(scripts::serverConvar("vimp_dev_tools"), g_myId >= 0,
                                                    server_endpoint::loopback(g_server, g_serverLen));
    vimp::host::allowConsole(open, ui::g_typing || ui::g_consoleOpen || ui::g_menuOpen || nui::keyboardTaken());
    if (open == g_devTools) return;
    g_devTools = open;
    if (!open) g_entsShown = false;
    logf("dev tools: %s", open ? "on: this server allows them (vimp_dev_tools)" : "off");
}

void tickBody() {
    uint64_t now = nowMs();
    devToolsStep();
    if (standin::Stood s = g_standIn.pass(now, g_myId); s.sent)
        logf("still: our game stood for %llu ms: our last poses were said %d times meanwhile, so the others keep seeing us",
             static_cast<unsigned long long>(s.ms), s.sent);
    ui::prepareFrame(now);
    scripts::beginDrawFrame();
    Ped me = pedread::local_ped();
    // Offline (lobby.h): the menu, the console and the badge, and nothing that touches the world.
    lobby::step(ui::worldReady(me, me.valid()), now);
    if (lobby::g_on) {
        g_step = "lobby";
        console::step(now);
        mouseblock::step(nui::cursorTaken(), scripts::gameMouseBlockedBy(), now);  // under the launcher's page
        syscursor::step(now);
        lobby::draw(pausekeep::menuUp() || nuisurf::launcherShown());
        pausemenu_rows::step(pausekeep::menuUp());
        pausemenu_rows::frame(now);
        settings::frame(now);
        console::frame(now);
        return;
    }
    g_step = "pause";
    pausekeep::step(me, now);
    g_step = "receive";
    receiveAll(now);
    devToolsStep();  // the server may just have said it
    if (g_clock.have) g_shownClock.step(g_clock.offset, now);
    g_step = "chat";
    chatQueueStep();  // lines typed since the last tick (natives only work here)
    g_step = "console";
    console::step(now);  // and in the F8 console
    g_step = "freeroam";
    freeroam::step(me, now);
    gameHudStep();
    phone::step(me, now);
    g_step = "mouse";
    const bool consoleMouse = console::ownsMouse();
    const std::string mouseBlockedBy = consoleMouse ? "F8 console" : scripts::gameMouseBlockedBy();
    mouseblock::step(nui::cursorTaken(), mouseBlockedBy, now);
    syscursor::step(now);  // Windows cursor for the active input surface
    playerModelKeep(me, now);
    population::step(me, now);
    clearworld::step(me, now);
    mapreveal::step(me, now);
    frontend::step();
    npcsync::step(me, now);
    carry::step(me, now);
    gearsync::step(me, g_heldItem, now);
    lookat::step(me, now);
    grimesync::step(me, now);
    typingsync::step(now);
    ridesync::step(me, now);
    heldbysync::step(me, now);
    emotesync::step(me, now);
    effectsync::step(now);
    unseensync::step(me);
    indoorsync::step(me, now);
    towsync::step(me, now);
    fuelsync::step(now);
    trainsync::step(me, now);
    slowmo::step(me, now);
    if (g_clock.have) traffic_lights::setClock(sharedNow(now));
    inputFrame(me, now);
    actionprobe::step(me, now);
    gamescripts::step(me, now);
    g_carMe = me;  // spawnWorker makes the car
    g_step = "scripts";
    scripts::tick();
    playerbones::tick();
    pedbody::g_peds.step(now);
    native_prompts::tick();
    g_step = "voice";
    voiceFrame(me, now, nui::ingame() || nuisurf::launcherShown() ? gameInFront() && !nui::keyboardTaken()
                                      : gameInFront() || (nui::focused() && nui::keepingInput() && nui::helperFocused()));
    g_step = "lips";
    lipsFrame(now);
    g_step = "personal";
    personalStep(me, now);
    goodbyeStep();

    // The server put us out while we play: leave now. The join screen says why (g_refused), and no HELLO goes out.
    if (g_lost.putOut(g_myId >= 0, !g_refused.empty())) netDisconnect(now);
    // The server dropped us (a long stall: a ped being made waits up to 300 frames) or restarted: join again.
    if (g_myId >= 0 && g_lastFromServer && now - g_lastFromServer > 8000) {
        logf("the server has sent nothing for %llu s: joining again", (unsigned long long)((now - g_lastFromServer) / 1000));
        for (auto it = g_remotes.begin(); it != g_remotes.end();) {
            if (it->first == kMirrorId) { ++it; continue; }
            deletePed(it->second);
            it = g_remotes.erase(it);
        }
        g_myId = -1;
        g_standIn.clear();
        g_srvGlobalBlips = false;
        pblips::clearGlobal();
        g_lastFromServer = 0;
        g_lateness.clear();        // the ids start over too
        g_session = newSession();  // our lanes start over: a new session on the server too
        g_relSend = RelSend{};
        g_relRecv = RelRecv{};
        g_netCaps = 0;
        g_sessionToken.store(0, std::memory_order_relaxed);
        g_tokens.rejoin();
        g_quantDec.reset();
        vsync::reset();
        platesync::reset();
        signtext::reset();
        objsync::reset();
        movedsync::reset();
        doorsync::reset();
        propsync::reset();
        pedactivity::reset();
        trafficsync::reset();
        crimesync::reset();
        playerorders::reset(pedread::local_ped());
        polishsync::reset();
        tuningsync::reset();
        deformationsync::reset();
        g_controlsVersion.clear();
    }
    // The server going quiet: the box, its countdown, and leaving at 0 (netlost.h).
    switch (g_lost.step(now, g_lastHeard, g_everJoined, static_cast<uint64_t>(g_cfg.connLostAfterMs),
                        static_cast<uint64_t>(g_cfg.connLostSeconds) * 1000)) {
    case netlost::SHOW:
        if (g_lost.lostSince == now)
            logf("net: nothing from the server for %d s: the connection-lost box counts down %d s", g_cfg.connLostAfterMs / 1000,
                 g_cfg.connLostSeconds);
        break;
    case netlost::BACK:
        logf("net: the server answers again: the connection-lost box goes");
        break;
    case netlost::DISCONNECT:
        netDisconnect(now);
        break;
    default:
        break;
    }
    // Also F8's `disconnect`, which works before the server lets us in too.
    if (pausemenu_rows::takeLeave() && !g_lost.dropped) {
        g_leftByChoice = true;
        g_lost.dropped = true;  // and stay out, as at the end of the countdown
        g_lost.lostSince = 0;
        netDisconnect(now);
    }
    if (g_myId < 0 && g_refused.empty() && !g_lost.dropped && now - g_lastHello >= 1000) {
        Writer w(HELLO);
        w.put<uint16_t>(kVersion);
        w.str(g_cfg.name);
        // After the name, always: the install's key (may be empty), the server's password (sv_password, may be
        // empty), then this start's session number. An older server reads the key and the password where they
        // always were, and nothing after them.
        // (server_keys, on by default: a server new to this PC gets its server key here instead: serverkeys.h.)
        const serverkeys::Choice& keys = helloKeys();
        w.put<uint8_t>(static_cast<uint8_t>(keys.key.size()));
        for (char c : keys.key) w.put<uint8_t>(static_cast<uint8_t>(c));
        size_t n = g_cfg.password.size() < 64 ? g_cfg.password.size() : 64;
        w.put<uint8_t>(static_cast<uint8_t>(n));
        for (size_t i = 0; i < n; i++) w.put<uint8_t>(static_cast<uint8_t>(g_cfg.password[i]));
        if (!g_session) g_session = newSession();
        w.put<uint64_t>(g_session);
        // Then our own version: a server may let in only its version or newer (vimp_min_client_version); an older
        // server reads nothing past the session number.
        {
            const char* ver = VIMP_VERSION_STR;
            size_t vn = std::strlen(ver) < 32 ? std::strlen(ver) : 32;
            w.put<uint8_t>(static_cast<uint8_t>(vn));
            for (size_t i = 0; i < vn; i++) w.put<uint8_t>(static_cast<uint8_t>(ver[i]));
        }
        // Then, with server_keys on (the default), this server's own key (docs/SERVER-KEYS.md); an older server reads nothing past
        // the version.
        // Then the Discord pass the launcher got for this server (docs/DISCORD.md), after the server key (an empty one
        // when there is none, so the pass is where a server looks for it). An older server reads nothing so far.
        const std::string& pass = discordPass();
        if (!keys.serverKey.empty() || !pass.empty()) {
            w.put<uint8_t>(static_cast<uint8_t>(keys.serverKey.size()));
            for (char c : keys.serverKey) w.put<uint8_t>(static_cast<uint8_t>(c));
        }
        if (!pass.empty()) {
            w.put<uint8_t>(static_cast<uint8_t>(pass.size()));
            for (char c : pass) w.put<uint8_t>(static_cast<uint8_t>(c));
        }
        sendMsg(w);
        // While its scripts decide about us: we can draw the forms they show (joincard.h).
        if (!g_connecting.empty() && nui::usable()) sendMsg(joincard::hello(g_session));
        g_lastHello = now;
    }
    g_step = "our pose";
    applyServerSync(now);
    if (g_posePace.due(now, g_poseEvery) && me.valid()) {
        Vector3 at = entity_view::coords(me, FALSE);
        Pose p;
        p.pos[0] = at.x;
        p.pos[1] = at.y;
        p.pos[2] = at.z;
        p.heading = entity_view::heading(me);
        // From the newest pose sent at least VEL_SPAN_MS ago (at 20 Hz the last one, 50 ms, as before), else the oldest.
        const SentAt* from = nullptr;
        for (size_t i = g_sentPosN; i-- > 0;) {
            if (g_sentPos[i].t >= now) continue;
            from = &g_sentPos[i];
            if (now - g_sentPos[i].t >= VEL_SPAN_MS) break;
        }
        if (from && now - from->t > 1000) from = nullptr;  // a pause: no speed from that far back
        if (from) {
            float dt = static_cast<float>(now - from->t) / 1000.0f;
            for (int k = 0; k < 3; ++k) p.vel[k] = (p.pos[k] - from->pos[k]) / dt;
            float s2 = p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1];
            if (s2 > 100.0f * 100.0f) p.vel[0] = p.vel[1] = p.vel[2] = 0;  // a teleport, not a speed
        }
        if (g_sentPosN == sizeof g_sentPos / sizeof g_sentPos[0]) {
            std::memmove(g_sentPos, g_sentPos + 1, sizeof g_sentPos - sizeof g_sentPos[0]);
            g_sentPosN--;
        }
        g_sentPos[g_sentPosN].t = now;
        std::memcpy(g_sentPos[g_sentPosN].pos, p.pos, sizeof p.pos);
        g_sentPosN++;
        p.flags = duckWatch(me, stateFlags(me), now);
        p.flags = inputGait(p.flags, std::hypot(p.vel[0], p.vel[1]), now);
        // The jump: IS_PED_JUMPING or rising fast on foot (jumpVz); the motion node goes from here too.
        bool jumped = false;
        p.flags = ourMotion(me, p.flags, p.vel[2], now, jumped);
        g_lastLocalFlags = p.flags;
        // teleport_mark: put somewhere else (a script, a respawn, a loading screen) on foot: said at this pose's moment,
        // so the others place our copy there instead of drawing the way (blend.h). In a vehicle, the vehicle's poses.
        {
            static float lastPos[3] = {};
            static uint64_t lastT = 0;
            if (lastT && !(p.flags & F_VEHICLE) && g_myId >= 0 &&
                blend::isTeleport(lastPos, p.pos, static_cast<float>(now - lastT) / 1000.0f)) {
                Item it;
                it.kind = ITEM_EVENT;
                it.net = static_cast<uint16_t>(g_myId);
                it.t = sharedNow(now);
                it.event = EVENT_TELEPORT;
                it.data.resize(12);
                std::memcpy(it.data.data(), p.pos, 12);
                g_relSend.push(it);
                float dx = p.pos[0] - lastPos[0], dy = p.pos[1] - lastPos[1];
                logf("teleport: ours, %.0f m in %llu ms: said (EVENT_TELEPORT)", std::sqrt(dx * dx + dy * dy),
                     static_cast<unsigned long long>(now - lastT));
                // The next frames rise as fast as the teleport went up (30 m/s in a game): not a jump (anim.h settleMs).
                g_jump.unsettle(now);
            }
            std::memcpy(lastPos, p.pos, sizeof lastPos);
            lastT = now;
        }
        if (g_myId >= 0) {
            Writer w(MOVE);
            w.put<uint16_t>(static_cast<uint16_t>(g_myId));
            w.put<uint32_t>(++g_seq);
            const uint32_t sentT = sharedNow(now);
            w.put<uint32_t>(sentT);
            w.pose(p);
            sendMsg(w);
            g_standIn.sent(static_cast<uint16_t>(g_myId), {p, sentT, now, false, 0});
        }
        g_lastPose = now;
        static uint64_t myModel = 0;
        if (!myModel || g_myModelStale || now % 5000 < 50) myModel = modelOf(me);
        g_myModelStale = false;
        // Our model (Jason, Lucia...), as a node: sent when it changes, and to each server we join.
        uint64_t model = g_cfg.sendRealModel && myModel ? myModel : g_cfg.model;
        if (g_myId >= 0 && model != g_sentModel) {
            Item it;
            it.kind = ITEM_NODE;
            it.net = static_cast<uint16_t>(g_myId);
            it.node = NODE_APPEARANCE;
            it.version = g_nodeVersions.next(it.net, it.node);
            it.data.resize(16, 0);
            std::memcpy(it.data.data(), &model, 8);
            g_relSend.push(it);
            g_sentModel = model;
        }
        // A jump is an event: the others play it at the moment it happened, on their timeline.
        if (jumped) {
            if (g_myId >= 0) {
                Item it;
                it.kind = ITEM_EVENT;
                it.net = static_cast<uint16_t>(g_myId);
                it.t = sharedNow(now);
                it.event = EVENT_JUMP;
                g_relSend.push(it);
            }
            auto mirror = g_remotes.find(kMirrorId);
            if (mirror != g_remotes.end()) mirror->second.events.push_back({static_cast<uint32_t>(now), EVENT_JUMP, {}});
        }
        sendStage2(me, now);
        recordPose(now, p, myModel);
        feedMirror(now, p, myModel);
    }
    if (me.valid()) {
        probe(me, now);
        pedGuardInit(me);
        meleeOurs(me, now);
        meleeGuard(me, now);
        meleeWatch(me, now);
        carControlsOurs(me, now);
    }
    // The reliable lane: items due (new, or not acked in time), and our ack of what came in.
    if (g_myId >= 0) {
        if (g_netCaps & NET_BATCH) {
            uint32_t u = 0, m = 0;
            g_relRecv.ackPair(u, m);
            if (g_relSend.dueBatches(now, 32, static_cast<size_t>(g_cfg.maxDgramBytes), u, m, [](const Writer& w) { sendMsg(w); }) > 0)
                g_relRecv.ackDue = false;
        } else {
            g_relSend.due(now, 32, [](const Writer& w) { sendMsg(w); });
        }
    }
    if (g_relRecv.ackDue) {
        if ((g_netCaps & NET_DELTA) && g_quantDec.hasSnapTick) {
            sendMsg(g_relRecv.ackWithSnap(g_quantDec.lastSnapTick));
            g_quantDec.hasSnapTick = false;
        } else {
            sendMsg(g_relRecv.ack());
        }
        g_relRecv.ackDue = false;
    } else if ((g_netCaps & NET_DELTA) && g_quantDec.hasSnapTick) {
        sendMsg(g_relRecv.ackWithSnap(g_quantDec.lastSnapTick));
        g_quantDec.hasSnapTick = false;
    }

    // Players who left, or the server stopped sending (out of range, or gone).
    // No news for 5 s while the server still counts it in our range (it sent no GONE): a lost stretch of the network
    // that came back before we joined again (8 s). Its copy goes, but its record (name, model, seat...) stays: the
    // server sends no ENTITY again for it, so when its poses come again it is made again from that. Forgotten for
    // good after 60 s of no news.
    for (auto it = g_remotes.begin(); it != g_remotes.end();) {
        Remote& rm = it->second;
        bool stale = it->first != kMirrorId && rm.lastSeen && now - rm.lastSeen > 5000;
        if (stale && !rm.left && !rm.stale) {
            logf("player %u (%s): no news for 5 s, removed (kept 60 s in case its news comes again)", it->first, rm.name.c_str());
            pedactivity::suspendPhone(it->first, rm, now);
            deletePed(rm);
            rm.stale = true;
            if (rm.kind == ENTITY_PLAYER) {
                // Preserve the server's cached nodes, but invalidate every pending create.
                rm.playerSpawn.begin(++g_playerOccurrences);
                csync::forget(it->first);
            }
            rm.staleSince = now;
            rm.samples.clear();
            rm.events.clear();
            rm.teleports.clear();
            blend::reset(rm.blend);
        }
        if (rm.left || (rm.stale && now - rm.staleSince > 60000)) {
            deletePed(rm);
            it = g_remotes.erase(it);
        } else {
            ++it;
        }
    }

    g_step = "remotes";
    spawnOrphans();
    if (me.valid()) {
        // Copies are asked for one a frame, first the ones nearest to where we will be in a moment (leadDist2; not in
        // net-id order: a crowd of far cars made before the one beside us). car_copies_max leaves the farthest car copies uncreated once that many are
        // made; those near us come first, so it is the far ones that wait.
        Vector3 mine = entity_view::coords(me, FALSE);
        std::vector<std::pair<float, uint16_t>> pending, made;  // made: the car copies, while the game refuses more
        int carsMade = jobsOf(true);
        const float myPos[3] = {mine.x, mine.y, mine.z};
        static float lastPos[3] = {}, myVel[3] = {};  // our own way over the last quarter of a second or more
        static uint64_t lastPosAt = 0;
        if (now - lastPosAt >= 250) {
            const float dt = (now - lastPosAt) / 1000.0f;
            float v2 = 0;
            for (int k = 0; k < 3; ++k) {
                myVel[k] = (myPos[k] - lastPos[k]) / dt;
                lastPos[k] = myPos[k];
                v2 += myVel[k] * myVel[k];
            }
            if (dt > 2.0f || v2 > 200.0f * 200.0f) myVel[0] = myVel[1] = myVel[2] = 0;  // the first time, or a teleport
            lastPosAt = now;
        }
        g_orderBudget.reset(g_cfg.orderBudget);
        ridingStep(me, now);
        for (auto& [id, rm] : g_remotes) {
            delayStep(rm, now);
            if (rm.stale) continue;  // its news first
            if (!rm.spawned) {
                float d = 0.0f;
                if (!rm.samples.empty()) {
                    const Pose& at = rm.samples.back().second;
                    d = player_spawn::leadDist2(myPos, myVel, at.pos, at.vel);
                }
                pending.emplace_back(d, id);
                continue;
            }
            if (rm.kind == ENTITY_VEHICLE) {
                ++carsMade;
                if (g_carsRefused && !rm.samples.empty()) {
                    const Pose& at = rm.samples.back().second;
                    made.emplace_back(player_spawn::leadDist2(myPos, myVel, at.pos, at.vel), id);
                }
            }
            drive(id, rm, nowMs(), mine);
            unseensync::apply(id, rm);
        }
        std::sort(pending.begin(), pending.end());
        carGivesWay(pending, made, me, now);
        for (auto& [d, id] : pending) {
            Remote& rm = g_remotes[id];
            if (rm.kind == ENTITY_VEHICLE && carsMade >= g_cfg.carCopiesMax) continue;
            if (trySpawn(id, rm, now)) break;
        }
    }

    finishVehicleGrants(now);

    g_step = "blips";
    pblips::step(now);
    g_step = "newcars";
    newcars::step(now);
    g_step = "tuningsync";
    tuningsync::step(now);
    g_step = "deformationsync";
    deformationsync::step(now);
    g_step = "vsync";
    vsync::step(me, now);
    g_step = "platesync";
    platesync::step(now);
    g_step = "boom";
    boom::step(me, now);
    g_step = "wsync";
    wsync::step(now);
    g_step = "objsync";
    objsync::step(me, now);
    g_step = "moved";
    movedsync::step(me, now);
    g_step = "doors";
    doorsync::step(me, now);
    g_step = "props";
    propsync::step(me, now);
    g_step = "pedactivity";
    pedactivity::step(me, now);
    emotesync::ownArms(me, pedactivity::g.handsUp, now);
    g_step = "speechlog";
    speechlog::step(me, now);
    speechsync::step(now);
    g_step = "trafficsync";
    trafficsync::step(me, now);
    g_step = "crimesync";
    crimesync::step(me, now);
    g_step = "playerorders";
    playerorders::step(me, now);
    g_step = "polishsync";
    polishsync::step(me, now);
    // S34: F4 test scoreboard summary (logs a compact live snapshot of all sync subsystems when pressed).
    if (g_cfg.syncScoreboard && g_cfg.scoreboardKey) {
        static bool f4Down = false;
        bool down = (GetAsyncKeyState(g_cfg.scoreboardKey) & 0x8000) != 0;
        if (down && !f4Down) {
            int rPl = 0, rVeh = 0, rPed = 0;
            for (auto& [rid, r] : g_remotes) {
                if (r.left) continue;
                if (r.kind == ENTITY_PLAYER) ++rPl;
                else if (r.kind == ENTITY_VEHICLE) ++rVeh;
                else if (r.kind == ENTITY_PED) ++rPed;
            }
            logf("scoreboard(F4): id=%d rtt=%.0fms remotes(pl=%d veh=%d ped=%d) mine(veh=%zu npc=%zu traffic=%zu) obj=%zu crime=%zu",
                 g_myId, std::max(0.0, g_relSend.roundTrip()), rPl, rVeh, rPed,
                 g_myVehicles.size(), npcsync::g.mine.size(), trafficsync::g.mine.size(),
                 objsync::g.remote.size(), crimesync::g.crimeStates.size());
        }
        f4Down = down;
    }
    osync::step(me, now);
    csync::step(me, now);
    gesync::step(me, now);
    drops::step(me, now);
    logsend::step(now);
    {
        std::vector<uint8_t> report;
        size_t files = 0;
        if (integrity::take(report, files)) {
            sendBlob(integrity::KIND_INTEGRITY, report);
            logf("integrity: reported %zu file(s) to the server (%zu bytes)", files, report.size());
        }
    }
    // pad=: a minute in, whether the game asks XInput at all (if it reads pads another way, the filter does nothing).
    static uint64_t padsSince = 0;
    static bool padsSaid = false;
    if (pads::g_get.slot && !padsSaid) {
        if (!padsSince) padsSince = now;
        else if (now - padsSince >= 60000) {
            padsSaid = true;
            logf("pads: the game made %u XInput calls through the filter in the last minute%s", pads::calls(),
                 pads::calls() ? "" : ": it is not reading controllers this way");
        }
    }

    // Diagnostics (hito 1): every 5 s, what the game says about us, the camera and each remote ped.
    static uint64_t lastDiag = 0;
    if (me.valid() && now - lastDiag >= 5000) {
        lastDiag = now;
        Vector3 mp = entity_view::coords(me, FALSE);
        Vector3 cam = CAM::GET_FINAL_RENDERED_CAM_COORD();
        logf("diag: me %.1f %.1f %.1f visible %d onscreen %d alpha %d | cam %.1f %.1f %.1f", mp.x, mp.y, mp.z,
             (int)ENTITY::IS_ENTITY_VISIBLE(me), (int)ENTITY::IS_ENTITY_ON_SCREEN(me), ENTITY::GET_ENTITY_ALPHA(me),
             cam.x, cam.y, cam.z);
        for (auto& [id, rm] : g_remotes) {
            if (!rm.spawned || rm.kind == ENTITY_PED) continue;  // shared people: "npcs:" each minute
            Vector3 pp = entity_view::coords(rm.ped, FALSE);
            float dx = pp.x - mp.x, dy = pp.y - mp.y, dz = pp.z - mp.z;
            float sx = -1, sy = -1;
            Vector3 head = pp;
            head.z += g_cfg.tagHeight;
            bool tag = worldToScreen(head, sx, sy);
            logf("diag: player %u (%s) ped %.1f %.1f %.1f, %.1f m from me, exists %d visible %d onscreen %d alpha %d dead %d, tag %d at %.2f %.2f",
                 id, rm.name.c_str(), pp.x, pp.y, pp.z, std::sqrt(dx * dx + dy * dy + dz * dz),
                 (int)entity_view::exists(rm.ped), (int)ENTITY::IS_ENTITY_VISIBLE(rm.ped),
                 (int)ENTITY::IS_ENTITY_ON_SCREEN(rm.ped), ENTITY::GET_ENTITY_ALPHA(rm.ped),
                 (int)ENTITY::IS_ENTITY_DEAD(rm.ped), (int)tag, sx, sy);
        }
    }

    mirrorReport(now);
    if (g_cfg.autotest && g_devTools && me.valid()) autotestStep(me, now);
    if (g_cfg.topCam > 0 && g_devTools && me.valid()) topCamStep(me, now);
    if (g_cfg.observe && me.valid()) observeStep(me, now);
    if (me.valid()) {
        if (!pedread::read(me, pedread::State::in_any_vehicle)) calibrate(me, now);
        traceSyncSnapshot(me, now);
        drawDebug(me, now);
    }
    g_step = "entities";
    entsStep(me, now);
    passenger::step(me, now);  // before the seat is asked for: it starts the getting in
    paxtest::step(me, now);    // dev=1: the passenger bench (tools\test-passenger.ps1)
    if (!jackGuard(me, now)) seatStep(me, now);
    passenger::yieldSeat(me, now);
    pushStep(me, now);
    markStep(me);
    chatcmds::step(me, now);  // /time's check
    diagFrame(me, now);

    // Name tags, the player list and the connection badge (ui.h).
    g_step = "ui";
    ui::g_pauseHud = pausekeep::menuUp() || nuisurf::launcherShown();  // drawn over the pages: not on the launcher's
    cardStep(now);
    // The server's loading screen (loadscreen.h): it closes once we are in (VI:MP's join screen would close), or at
    // once when we are refused or the connection drops, so our join screen says why. While it shows nothing of ours is
    // drawn over it and the game gets no keys (the player would walk off behind it).
    if (scripts::loadscreenUp()) {
        static uint64_t inAt = 0;
        if (ui::g_joinScreenDone && !inAt) inAt = now;
        const bool out = !g_refused.empty() || g_lost.dropped || !nui::usable();
        const loadscreen::Close c = loadscreen::decide(scripts::loadscreenManual(), out, inAt, now);
        if (c != loadscreen::Close::No) scripts::loadscreenClose(loadscreen::closeWhy(c));
    }
    ui::g_loadscreen = scripts::loadscreenUp() || g_cardShown;  // a card covers the screen as well
    if (ui::g_loadscreen) {
        ui::g_pauseHud = true;
        vimp::gamehost::input::Active::blockForFrame(vimp::gamehost::input::FrameBlock::keyboard);
    }
    ui::draw(me, me.valid(), now);
    if (!ui::g_pauseHud) {
        for (const auto& c : scripts::drawCommands()) {
            const float x = kit::u(c.x), y = kit::u(c.y);
            if (c.kind == resource_draw::Command::Rect) {
                kit::rect(x, y, kit::u(c.width), kit::u(c.height), c.colour, c.alpha);
            } else if (c.kind == resource_draw::Command::Plate) {
                kit::plate(x, y, kit::u(c.width), kit::u(c.height), c.colour, c.alpha);
            } else if (c.kind == resource_draw::Command::Text) {
                const float size = kit::u(c.size);
                const float width = kit::plainMeasure(c.text, size);
                const float left = c.align == 1 ? x - width / 2 : (c.align == 2 ? x - width : x);
                kit::plain(c.text, left, y, size, c.colour, c.alpha);
            }
        }
    }
    // The settings menu (menu_key, F2) on top, and vimp.ini changes while playing (settings.h).
    g_step = "settings";
    pausemenu_rows::step(pausekeep::menuUp());
    pausemenu_rows::frame(now);  // the VI:MP entry of the game's pause menu (pausemenu_rows.h)
    settings::frame(now);
    // The F8 console and resmon on top of everything (console.h).
    g_step = "console";
    console::frame(now);
    // The pass ends here: a hang from now on is the game not giving us the next one (12-22: 50 of 61 hangs on a full
    // server said "our step console", which looked like the console's fault).
    g_step = "none: our pass had ended";
}

// ---- world markers (CreateWorldMarker / DeleteWorldMarker) ---------------------------------------------------------
// The game's marker object: _CREATE_MARKER (0x3EE3A8EDB00C611A) takes a pointer to it and returns an id, _REMOVE_MARKER
// (0xAD5DE3C4D6CD6A2C) takes the id back. Layout from another mod's comment ("checked in game on 1.0.2.1"), not yet
// confirmed by us: a type record pointer, the marker type hash, a position, a colour name hash, rotation (radians),
// scale and opacity; the object sits at 8 mod 16. The vectors are 16 bytes, the fourth float 0.
namespace worldmarker {
struct TypeRecord { uint64_t pad0; uint64_t pad8; uint64_t hash; };
static_assert(offsetof(TypeRecord, hash) == 0x10);
struct Obj {
    const TypeRecord* type;  // 0x00
    uint32_t markerType;     // 0x08
    uint32_t pad0C[3];       // 0x0C
    float pos[4];            // 0x18
    uint32_t colour;         // 0x28
    uint32_t pad2C[3];       // 0x2C
    float rot[4];            // 0x38
    float scale[4];          // 0x48
    float opacity;           // 0x58
    uint32_t pad5C;          // 0x5C
};
static_assert(offsetof(Obj, markerType) == 0x08);
static_assert(offsetof(Obj, pos) == 0x18);
static_assert(offsetof(Obj, colour) == 0x28);
static_assert(offsetof(Obj, rot) == 0x38);
static_assert(offsetof(Obj, scale) == 0x48);
static_assert(offsetof(Obj, opacity) == 0x58);
static_assert(sizeof(Obj) == 0x60);
// The object is the last 0x60 bytes of a 16-aligned block, 8 bytes in: it sits at 8 mod 16.
#pragma warning(suppress : 4324)  // the padding is the point
struct alignas(16) Block { uint8_t head[8]; Obj obj; };
static_assert(offsetof(Block, obj) == 8);
const TypeRecord kType{0, 0, 0x5BEAAD65474B79D6ull};
constexpr uint64_t kCreate = 0x3EE3A8EDB00C611Aull, kRemove = 0xAD5DE3C4D6CD6A2Cull;
// Guarded game calls: POD only (no destructors in a function with __try).
bool guardedCreate(Obj* o, int& id) {
    __try {
        id = gta::invoke<int>(kCreate, static_cast<void*>(o));
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool guardedRemove(int id, int& out) {
    __try {
        out = gta::invoke<int>(kRemove, id);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
bool guardedReady() {
    __try {
        return pedread::local_ped().valid();
    } __except (EXCEPTION_EXECUTE_HANDLER) { return false; }
}
int g_made = 0, g_failed = 0, g_removed = 0;
// -1 refused or failed (a fault in the game call is caught), -2 the game is not ready, else the game's marker id.
int make(const scripts::Env::WorldMarkerSpec& m) {
    if (!guardedReady()) return -2;
    Block b{};
    b.obj.type = &kType;
    b.obj.markerType = m.type;
    for (int k = 0; k < 3; k++) {
        b.obj.pos[k] = m.pos[k];
        b.obj.rot[k] = m.rot[k];
        b.obj.scale[k] = m.scale[k];
    }
    b.obj.colour = m.colour;
    b.obj.opacity = m.opacity;
    int id = -1;
    if (!guardedCreate(&b.obj, id)) {
        g_failed++;
        logf("marker: the game faulted making type 0x%08X (caught); nothing was made", m.type);
        return -1;
    }
    if (g_made + g_failed < 12 || id < 0)
        logf("marker: type 0x%08X colour 0x%08X at %.1f %.1f %.1f scale %.2f %.2f %.2f alpha %.2f -> id %d", m.type, m.colour,
             m.pos[0], m.pos[1], m.pos[2], m.scale[0], m.scale[1], m.scale[2], m.opacity, id);
    if (id < 0) { g_failed++; return -1; }
    g_made++;
    return id;
}
bool remove(int id) {
    int out = 0;
    if (!guardedRemove(id, out)) {
        logf("marker: the game faulted removing id %d (caught)", id);
        return false;
    }
    g_removed++;
    if (g_removed <= 12) logf("marker: removed id %d -> %d (%d made, %d refused, %d removed)", id, out, g_made, g_failed, g_removed);
    return true;
}
}  // namespace worldmarker

void scriptMain() {
    loadSettings();
    loadTheme();
    {
        int choice = pads::kAll;
        if (!pads::parse(g_cfg.pad, choice))
            logf("pads: off: pad=%s is not all, none or 1 to 4: every controller, nothing changed", g_cfg.pad.c_str());
        else
            logf("pads: %s", pads::install(choice, reinterpret_cast<const uint8_t*>(GetModuleHandleW(nullptr))).c_str());
    }
    mouseblock::init([](const char* line) { logf("%s", line); });
    syscursor::init([](const char* line) { logf("%s", line); });
    {
        scripts::Env env;
        env.sendBlob = [](uint8_t kind, const std::vector<uint8_t>& body) { sendBlob(kind, body); };
        env.pending = []() { return g_relSend.pending.size(); };
        env.log = [](const char* line) { logf("%s", line); };
        env.logFile = [](const char* line) { logToFile(std::string(line).substr(0, 1023).c_str()); };
        env.myServerId = []() { return g_myId; };
        env.say = [](const std::string& line, concore::Level level) {
            g_conLog.push(concore::cutTo(line, 16384), level);
            logToFile(concore::cutTo(line, 4096).c_str());
        };
        env.myName = []() { return g_cfg.name; };
        env.serverEndpoint = []() -> std::string {
            if (g_myId < 0 || g_sock == INVALID_SOCKET) return {};
            return server_endpoint::numeric(g_server, g_serverLen);
        };
        env.gameBuild = []() -> uint32_t { return ::vimp::gamehost::runtime_info().game_build_stamp(); };
        env.remotes = []() {
            std::vector<scripts::Env::Remote> v;
            for (auto& [net, rm] : g_remotes)
                if (net != kMirrorId && rm.kind == ENTITY_PLAYER && !rm.left)
                    v.push_back({net, rm.name, rm.spawned ? rm.ped : Ped{}});
            return v;
        };
        env.shared = []() {
            std::vector<scripts::Env::Shared> v;
            const auto add = [&](Entity e, uint8_t kind) {
                if (!e.valid() || !entity_view::exists(e)) return;
                const Vector3 at = entity_view::coords(e, FALSE);
                v.push_back({e, kind, {at.x, at.y, at.z}});
            };
            add(pedread::local_ped(), ENTITY_PLAYER);
            for (auto& [net, rm] : g_remotes)
                if (net < 0xFF00 && rm.spawned && !rm.left) add(rm.ped, rm.kind);
            for (auto& [local, mv] : g_myVehicles) add(mv.veh, ENTITY_VEHICLE);
            for (auto& [local, car] : trafficsync::g.mine) add(car.ref, ENTITY_VEHICLE);
            for (auto& [local, person] : npcsync::g.mine) add(person.ref, ENTITY_PED);
            return v;
        };
        env.askVehicle = askScriptCar;
        env.vehicleJobsResourceStopped = scriptVehicleJobsStopped;
        env.askPed = askScriptPed;
        env.pedsResourceStopped = scriptPedsStopped;
        env.deletePed = deleteScriptPed;
        env.pedTakesOrders = scriptPedTakesOrders;
        env.takesHealth = scriptTakesHealth;
        env.playerOrder = playerorders::onEvent;
        env.playPedAnim = scriptPedAnim;
        env.startEffect = effectsync::script;
        env.effectsResourceStopped = effectsync::resourceStopped;
        env.vehicleResult = scriptCarResult;
        env.vehiclePlate = platesync::script;
        env.vehicleSign = signtext::script;
        env.getDeformation = deformationgeo::capture;
        env.setDeformation = deformationsync::set;
        env.setIdleCamEnabled = slowmo::setIdleCamEnabled;
        env.isIdleCamEnabled = slowmo::isIdleCamEnabled;
        env.idleCamResourceStopped = slowmo::resourceStopped;
        env.getDrivetrain = drivetrainread::get;
        env.setClutch = drivetrainread::setClutch;
        env.getTuning = vehicle_shop::get;
        env.restoreTuning = vehicle_shop::restore;
        env.getTuningSlot = vehicle_shop::getSlot;
        env.getTuningKit = vehicle_shop::getKit;
        env.setTuningPart = vehicle_shop::setPart;
        env.tuningPartSlot = vehicle_shop::slotOf;
        env.askObject = askScriptProp;
        env.objectResult = scriptPropResult;
        env.attached = [](const scripts::Env::Attach& a) {
            propsync::attached(a);
            heldbysync::attached(a);
        };
        env.seated = passenger::noteSeated;
        env.looked = unseensync::looked;
        env.alarmSet = crimesync::alarmSet;
        env.mapLoad = loadMap;
        env.mapUnload = [](const std::string& res) { g_maps.unload(res); };
        env.modelNameHash = [](Entity e) { return modelNameHashOf(e); };
        env.networked = networkedEntities;
        env.pool = entityPool;
        env.askControl = askControl;
        env.loadedVehicleModels = []() {
            int used = 0, valid = 0;
            std::vector<scripts::Env::LoadedModel> v;
            for (auto& m : poolModels(2, 8192, used, valid)) v.push_back({m.key, m.nameHash, m.count});
            return v;
        };
        // GiveWeaponToPed: our own ped only, with the function that arms the copies (weaponsync.h).
        env.askPlayerModel = [](uint64_t model) { return askPlayerModel(model); };
        env.playerModelState = []() { return playerModelState(); };
        env.giveWeapon = [](Entity ped, uint32_t item, uint32_t ammo) {
            Ped me = pedread::local_ped();
            if (!me.valid() || ped.a != me.a || ped.b != me.b || !wsync::on()) return -2;
            if (cartools::isTool(item)) return cartools::give(me, item);  // inventory items, no weapons
            if (!wsync::weaponExists(item)) return -1;
            uint64_t inv = wsync::inventoryOf(pedId(me));
            const int took = inv ? wsync::giveOwn(inv, item, ammo) : -1;
            logf("weapon: a resource gave us 0x%08X with %u rounds: %s", item, ammo,
                 took == 0 ? "asked" : took == 1 ? "asked with no ammo" : took == 2 ? "asked with 0 rounds" : inv ? "refused" : "no inventory");
            return took >= 0 ? 1 : 0;
        };
        // DrawPedWeapon: our own ped only, by the inventory item itself (weaponsync.h).
        env.drawWeapon = [](Entity ped, uint32_t item) {
            Ped me = pedread::local_ped();
            if (!me.valid() || ped.a != me.a || ped.b != me.b || !wsync::on()) return -2;
            return wsync::drawOwn(me, item);
        };
        // RemoveWeaponFromPed / RemoveAllPedWeapons: our own ped only, by the item's GUID (weaponsync.h).
        env.removeWeapon = [](Entity ped, uint32_t item) {
            Ped me = pedread::local_ped();
            if (!me.valid() || ped.a != me.a || ped.b != me.b || !wsync::on()) return -2;
            uint64_t inv = wsync::inventoryOf(pedId(me));
            int n = inv ? wsync::removeWeaponItems(me, inv, item) : -1;
            if (item) logf("weapon: a resource took 0x%08X from us: %s (%d items)", item, n > 0 ? "asked" : n == 0 ? "not carried" : "refused", n > 0 ? n : 0);
            else logf("weapon: a resource took all our weapons: %s (%d items)", n >= 0 ? "asked" : "refused", n > 0 ? n : 0);
            return n;
        };
        env.createMarker = [](const scripts::Env::WorldMarkerSpec& m) -> int { return worldmarker::make(m); };
        env.removeMarker = [](int id) -> bool { return worldmarker::remove(id); };
        // SetPlayerOutfit: our own ped, dressed the way the copies are (osync::dressLocal; without the outfit pool with
        // outfit_metaped.h, which the game takes and then leaves our clothes as they were, 2026-12-20). What we
        // wear after is read within a second and sent to the others (osync::readMine), as any change of clothes.
        // The bodies those items are made for go on the game's list first, as for a copy (osync::allow): the game leaves
        // out every item whose body is not on it, and it lists only those of its two lead characters by itself.
        env.setOutfit = [](const std::vector<uint32_t>& items, const std::vector<uint32_t>& variants) {
            Ped me = pedread::local_ped();
            if (!me.valid()) return -1;
            outfit::List l;
            for (size_t i = 0; i < items.size(); ++i) {
                outfit::Item it;
                it.hash = items[i];
                if (i < variants.size()) it.variant = variants[i];
                l.push_back(it);
            }
            const char* why = osync::dressLocal(me, l, GetTickCount64());
            if (why && !strcmp(why, "not available") && ometa::ready()) {
                osync::allow("us", l, GetTickCount64());
                if (ometa::dressPed(me, l, &why, !variants.empty())) why = nullptr;
            }
            const bool ok = !why;
            logf("outfit: a resource dressed us in %zu items%s: %s", l.size(), variants.empty() ? "" : ", each in its style", ok ? "asked" : why);
            return ok ? 1 : 0;
        };
        env.scanBones = playerbones::scan;
        env.previewBones = playerbones::preview;
        env.clearBones = playerbones::clear;
        env.setBodyShape = [](Entity ped, const std::vector<bodyshape::Control>& offsets, const std::string& resource) {
            return pedbody::g_peds.setShape(ped.a, ped.b, offsets, resource, nowMs());
        };
        env.bodyShape = [](Entity ped, std::vector<bodyshape::Control>& offsets) { return pedbody::g_peds.shape(ped.a, ped.b, offsets); };
        env.bodyControls = [](Entity ped, std::vector<bodyshape::Control>& own) { return pedbody::g_peds.controls(ped.a, ped.b, own); };
        env.setBodyScale = [](Entity ped, float scale, const std::string& resource) {
            return pedbody::g_peds.setScale(ped.a, ped.b, scale, resource);
        };
        env.resetBody = [](Entity ped) { return pedbody::g_peds.reset(ped.a, ped.b); };
        env.bodyResourceStopped = [](const std::string& resource) { pedbody::g_peds.resourceStopped(resource); };
        env.captureOutfitRefs = [](std::string& token) -> const char* {
            const uint32_t build = ::vimp::gamehost::runtime_info().game_build_stamp();
            if (build != 1794606036u || !osync::on()) return "unsupported build";
            if (playerModelState() == 1 || osync::g_localPiece.active || osync::g_localRefs.state == 1) return "busy";
            static uint64_t nextCapture = 0;  // shared across all resources
            const uint64_t now = GetTickCount64();
            if (now < nextCapture) return "busy";
            nextCapture = now + 100;
            const Ped me = pedread::local_ped();
            if (!me.valid() || !osync::hasClothes(me)) return "no clothing component";
            const uint64_t model = modelKeyOf(me);
            if (!model) return "model not ready";
            outfit::Refs refs;
            if (!osync::captureRefs(me, refs)) return "capture failed";
            if (refs.empty()) return "no outfit refs";
            token = outfit::refsToken(build, model, refs);
            return token.empty() ? "invalid outfit refs" : nullptr;
        };
        env.wearOutfitRefs = [](const std::string& token) -> const char* {
            const uint32_t build = ::vimp::gamehost::runtime_info().game_build_stamp();
            if (build != 1794606036u || !osync::on()) return "unsupported build";
            if (playerModelState() == 1) return "busy";
            const Ped me = pedread::local_ped();
            if (!me.valid() || !osync::hasClothes(me)) return "no clothing component";
            const uint64_t model = modelKeyOf(me);
            if (!model) return "model not ready";
            outfit::Refs refs;
            if (const char* why = outfit::refsFromToken(token, build, model, refs)) return why;
            return osync::wearLocalRefs(me, refs);
        };
        env.outfitRefsState = [] { return osync::g_localRefs.state; };
        env.setOutfitPiece = [](uint32_t hash, uint32_t variant, bool remove) -> const char* {
            if (!remove) osync::allow("us", {{hash, variant, 0}}, GetTickCount64());  // as SetPlayerOutfit
            return osync::changeLocalPiece(pedread::local_ped(), hash, variant, remove);
        };
        env.rebuildOutfit = []() -> const char* {
            static uint64_t nextBuild = 0;  // shared across all resources
            const auto now = GetTickCount64();
            if (now < nextBuild) return "busy";
            const char* why = osync::rebuildLocal(pedread::local_ped());
            if (!why) nextBuild = now + 1000;
            else if (strcmp(why, "busy") != 0) logf("outfit: our look not built again: %s", why);
            return why;
        };
        env.replaceOutfitItem = [](uint32_t hash, uint32_t variant) -> const char* {
            if (!osync::on() || !osync::g_body || !ometa::ready()) return "not available";
            static uint64_t nextEdit = 0;
            const auto now = GetTickCount64();
            if (now < nextEdit) return "busy";
            Ped me = pedread::local_ped();
            if (!me.valid() || !osync::hasClothes(me)) return "no clothing component";
            const uint32_t slot = osync::nSlot(hash);
            if (!slot) return "unknown item";
            outfit::List body, worn;
            uint32_t h = 0;
            if (!osync::nCreate(h)) return "no outfit handle";
            const bool captured = osync::nBody(me, h) && osync::items(h, body);
            osync::nRelease(h);
            if (!captured || !osync::wears(me, worn)) return "capture failed";
            for (auto& item : body) item.cat = osync::nSlot(item.hash);
            for (auto& item : worn) item.cat = osync::nSlot(item.hash);
            if (const char* error = outfit::replaceWornItem(body, worn, {hash, variant, slot})) return error;
            const char* why = "";
            nextEdit = now + 1500;
            why = osync::dressLocal(me, worn, now);
            if (!why || strcmp(why, "not available")) return why;
            return ometa::dressPed(me, worn, &why, true) ? nullptr : why;
        };
        env.readOutfit = [](bool components, outfit::Snapshot& rows) -> const char* {
            // Bound work across resources on the script thread, independently for each reader.
            static uint64_t next[2] = {};
            const auto now = GetTickCount64();
            auto& due = next[components ? 1 : 0];
            if (now < due) return "busy";
            due = now + 100;
            const Ped me = pedread::local_ped();
            if (g_modelAsk.state || !me.valid() || !osync::on() || !osync::hasClothes(me)) return "unavailable";
            if (components) {
                const auto meta = ometa::componentOwner(me);
                return outfit::components(meta, rows, readU32, readU64) ? nullptr : "unavailable";
            }
            outfit::List worn;
            if (!osync::wears(me, worn)) return "capture failed";
            for (const auto& item : worn) rows.push_back({item.hash, item.variant, osync::g_body ? osync::nSlot(item.hash) : 0u});
            return nullptr;
        };
        env.myOutfit = []() {
            std::vector<std::array<uint32_t, 3>> v;
            for (const outfit::Item& it : osync::mine()) v.push_back({it.hash, it.variant, it.cat});
            return v;
        };
        env.sharedNpcs = []() {
            std::vector<scripts::Env::Npc> peds;
            if (!npcsync::active()) return peds;
            for (auto& [local, m] : npcsync::g.mine)
                if (m.net && entity_view::exists(m.ref) && resolveEntity(&m.ref) == m.ptr)
                    peds.push_back({m.net, m.ref});
            for (auto& [id, r] : g_remotes)
                if (r.kind == ENTITY_PED && r.spawned && !r.left && entity_view::exists(r.ped))
                    peds.push_back({id, r.ped});
            return peds;
        };
        env.npcOutfit = [](uint16_t net, uint32_t hash, uint32_t variant, uint32_t category,
                           std::vector<std::array<uint32_t, 3>>& rows) -> const char* {
            if (!npcsync::active() || !osync::on() || !osync::g_body) return "not available";
            // Re-resolve the claim on every call. A network ID can outlive the local copy.
            for (auto& [local, m] : npcsync::g.mine) {
                if (m.net != net) continue;
                if (!m.ptr || !entity_view::exists(m.ref) || resolveEntity(&m.ref) != m.ptr ||
                    modelOf(m.ref) != m.model || m.ref == pedread::local_ped()) return "stale NPC";
                bool mission = false, player = false;
                if (!npcsync::guardedMission(m.ref, mission, player) || player) return "not an NPC";
                // Bound synchronous captures across all resources, with a separate budget for edits.
                static uint64_t next[2] = {};
                auto& due = next[hash != 0];
                const auto now = GetTickCount64();
                if (now < due) return "busy";
                due = now + 100;
                if (hash) {
                    if (auto why = osync::changeLocalPiece(m.ref, hash, variant, true, category)) return why;
                    m.outfitFails = 0;
                    m.outfitAt = now + 450;  // Give the game time to apply it before the normal sync pass.
                    return nullptr;
                }
                outfit::List worn;
                if (!osync::wears(m.ref, worn) || worn.empty()) return "capture failed";
                for (const auto& it : worn) rows.push_back({it.hash, it.variant, osync::nSlot(it.hash)});
                return nullptr;
            }
            return "not owner";
        };
        env.quit = []() {
            closeGame("scripts: quit (ExecuteCommand)");
        };
        // Resource pages (nui.h): the vimp.exe that started the game says where it is (VIMP_NUI_HOST).
        env.nuiHost = iniString("nui_host", "");
        // In-game pages, always on (no vimp.ini switch): drawn into the game's own frame (a Present hook, nui_frame.h),
        // the game keeps the foreground (nui_surface.h). It falls back by itself, frame -> overlay -> window, and
        // vimp.log says why. Keep the same relative cursor even if the game briefly shows Windows' pointer.
        env.nuiIngame = true;
        env.nuiCursor = nuisurf::kPageCursorMode;
        env.nuiFrame = true;
        env.devtoolsOff = nuiDevtoolsOff;
        env.pauseMenu = []() { return pausekeep::menuUp(); };
        // The shared clock as we stamp and draw with it (g_shownClock: the quickest of the last 8 pongs, reached a
        // little at a time, so a script never sees it jump back), in the server's own 64-bit ms.
        env.serverTime = [](int64_t& ms) {
            if (!g_clock.have) return false;
            const double off = g_shownClock.have ? g_shownClock.offset : static_cast<double>(g_clock.offset);
            ms = static_cast<int64_t>(nowMs()) + static_cast<int64_t>(std::llround(off));
            return true;
        };
        env.pressPhone = []() { return keyfilter::press(VK_UP, keyfilter::kPressMs); };
        env.pressKey = [](int vk) { return keyfilter::press(vk, keyfilter::kPressMs); };
        env.phonePose = [](int state) { return pedactivity::localPhone(state); };
        env.blockPause = []() {
            if (pausekeep::menuUp()) return;
            keyfilter::g_escHideUntil.store(GetTickCount64() + 150, std::memory_order_relaxed);
        };
        env.openFrontend = [](bool settings) {
            frontend::open(settings);
        };
        env.measureResourceText = [](const std::string& text, float size) {
            return kit::plainMeasure(text, kit::u(size)) / kit::U;
        };
        env.resourceDrawSize = [](float& width, float& height) {
            width = static_cast<float>(kit::W) / kit::U;
            height = static_cast<float>(kit::H) / kit::U;
        };
        // Convars the client sets for its resources (vimp_client_*): what it already does itself.
        env.clientConvar = [](const std::string& name) -> std::string {
            (void)name;  // none now (vimp_client_player_blips went with the playerblips script)
            return std::string();
        };
        env.keysTaken = []() { return ui::g_typing || ui::g_chatClosingKey != 0 || ui::g_menuOpen || ui::g_consoleOpen; };
        env.js = g_cfg.js;
        env.jsDir = runtimeDir("v8");
        env.cs = true;
        env.csDir = runtimeDir("cs");
        env.dotnetDir = runtimeDir("dotnet");
        env.serverAddress = g_cfg.server;
        scripts::init(env, g_dir);
        scripts::onOwnPage(joincard::kPage, cardCall);
        nuisurf::start();  // the interface goes into the game's frame from now on, with or without pages
    }
    // Voice starts when a resource uses it (voiceFollowResources).
    crashwatch::start(g_cfg.hangLogMs);
    if (previousLogEndedWithSwitchRequest()) {
        logf("log: the last recorded action was a server-switch close request; see vimp-switch.log for the next launch");
    } else if (!g_prevLog.empty()) {
        logf("log: the last session's log is kept locally as %s; it %s", g_prevLog.c_str(),
             g_prevUnclean ? "did not close cleanly" : "closed cleanly");
    } else if (g_prevUnclean) {
        logf("log: the last session did not close cleanly, and its log was not found");
    }
    if (onecopy::laterCame(GetCurrentProcessId()))
        logf("a second VI:MP was loaded into this game, from another folder: it does nothing");
    logf("VI:MP client up (game build stamp %u)", ::vimp::gamehost::runtime_info().game_build_stamp());
    const auto& host = vimp::gamehost::host_info();
    logf("gamehost: API %u.%u backend=%s compiled capabilities=0x%llX",
         static_cast<unsigned>(host.api_major), static_cast<unsigned>(host.api_minor),
         host.backend_name, static_cast<unsigned long long>(host.capabilities));
    if (::vimp::gamehost::runtime_info().game_build_stamp() != 1794606036u) logf("warning: this is not game build 1.0.2.1; natives may not match");
    const auto image = reinterpret_cast<uintptr_t>(vimp::host::gameBase());
    if (const char* reason = traffic_lights::init(image, ::vimp::gamehost::runtime_info().game_build_stamp()))
        logf("traffic lights: %s: each player has their own", reason);
    native_prompts::init(image, ::vimp::gamehost::runtime_info().game_build_stamp(), [](const char* line) { logf("%s", line); },
                         g_cfg.promptDebug);
    // Escape > VI:MP: servers and settings in the game's own pause menu (pausemenu.h).
    pausemenu_rows::start();
    if (const char* reason = native_blip_names::init(reinterpret_cast<uintptr_t>(vimp::host::gameBase()), ::vimp::gamehost::runtime_info().game_build_stamp()))
        logf("blips: custom labels unavailable, check %s", reason);
    else
        logf("blips: custom labels ready");
    if (const char* reason = native_interactions::init(reinterpret_cast<uintptr_t>(vimp::host::gameBase()), ::vimp::gamehost::runtime_info().game_build_stamp()))
        logf("interactions: 3d menu bridge unavailable, check %s", reason);
    else
        logf("interactions: 3d menu bridge ready");
    if (const char* reason = blip_legend::init(reinterpret_cast<uintptr_t>(vimp::host::gameBase()), ::vimp::gamehost::runtime_info().game_build_stamp()))
        logf("blips: map legend unavailable, check %s", reason);
    if (const char* reason = blip_scale::init(reinterpret_cast<uintptr_t>(vimp::host::gameBase()), ::vimp::gamehost::runtime_info().game_build_stamp()))
        logf("blips: icon scale unavailable, check %s", reason);
    if (const char* reason = map_tooltip::init(reinterpret_cast<uintptr_t>(vimp::host::gameBase()), ::vimp::gamehost::runtime_info().game_build_stamp(),
                                              [](const char* line) { logf("[map-caption] %s", line); }))
        logf("[map-caption] disabled: %s", reason);
    if (const char* reason = map_categories::init(reinterpret_cast<uintptr_t>(vimp::host::gameBase()), ::vimp::gamehost::runtime_info().game_build_stamp(),
                                                 [](const char* line) { logf("[map-tabs] %s", line); }))
        logf("[map-tabs] disabled: %s", reason);
    // A game opened from the layer's own launcher, not by `vimp play`: offline until a server is picked (lobby.h).
    lobby::g_on = GetEnvironmentVariableA("VIMP_SERVER", nullptr, 0) == 0;
    if (lobby::g_on) {
        logf("lobby: no server given (the game was not started by vimp play): offline, %s lists the servers",
             iniString("menu_key", "F2").c_str());
        while (true) {
            tick();
            vimp::gamehost::yield_script(0);
        }
    }
    if (!openSocket()) {
        while (true) {
            ::vimp::gamehost::GameRenderer::text("VI:MP: could not open the network (see vimp.log)", 0.01f, 0.965f, 0.02f, 0xFF6060FFu, 0);
            vimp::gamehost::yield_script(0);
        }
    }
    // Pings from a thread of our own: a frame that stalls the script (spawnPed waits up to 300 frames)
    // must not make the server drop us. A ping from a player it does not know only gets a pong.
    std::thread([] {
        for (int n = 0; g_keepAlive; ++n) {
            Sleep(200);
            const bool extra = n % 5 != 4;  // the usual one each second; the others only for the overlays (perf.h)
            if (extra && !(g_morePings && g_myId >= 0)) continue;
            const uint64_t at = nowMs();
            {
                std::lock_guard<std::mutex> l(g_pingMu);
                if (g_myId < 0) g_pings.reset();
                else g_pings.sent(at, extra);
            }
            Writer w(PING);
            w.put<uint64_t>(at);
            sendMsg(w);
            // And our last poses when the game itself stands (standin.h). g_seq is the pass's, which cannot run now.
            g_standIn.step(nowMs(), [](uint16_t net, const standin::Kept& k) {
                Writer m(MOVE);
                m.put<uint16_t>(net);
                m.put<uint32_t>(++g_seq);
                m.put<uint32_t>(k.t);
                m.pose(k.pose);
                if (k.hasEpoch) {
                    m.put<uint16_t>(k.epoch);
                    if (k.pose.hasSpin) m.spin(k.pose.spin);
                }
                sendMsg(m);
            });
        }
    }).detach();
    integrity::start(g_self, &g_keepAlive);  // scans only once a server asks (HELLO_INTEGRITY)
    vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), g_self, spawnWorker);  // the test car and the scripts' cars, on a fiber of their own
    static_assert(player_spawn::kSlots == 8, "a fiber for each slot");
    vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), g_self, spawnFiber<0>);  // the remotes' copies, one each
    vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), g_self, spawnFiber<1>);
    vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), g_self, spawnFiber<2>);
    vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), g_self, spawnFiber<3>);
    vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), g_self, spawnFiber<4>);
    vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), g_self, spawnFiber<5>);
    vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), g_self, spawnFiber<6>);
    vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), g_self, spawnFiber<7>);
    vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), g_self, mapWorker);    // the props of resources' map files (mapper.h)
    while (true) {
        tick();
        vimp::gamehost::yield_script(0);
    }
}

HANDLE g_oneCopy = nullptr, g_laterCopy = nullptr;  // open until the game ends (onecopy.h)

}  // namespace

bool g_plays = false;  // this copy is the game's client (host::start)

BOOL APIENTRY DllMain(HMODULE module, DWORD reason, LPVOID reserved) {
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(module);
        // vimp.dll leaves the game to a vimp.asi beside it (datadir.h), so it does not take the mark either.
        if (datadir::olderClientBeside(module)) return TRUE;
        // Another copy of VI:MP has this game (onecopy.h): this one hooks nothing, reads nothing and joins nothing.
        if (!onecopy::take(onecopy::markName(GetCurrentProcessId()), g_oneCopy)) {
            onecopy::take(onecopy::laterName(GetCurrentProcessId()), g_laterCopy);
            return TRUE;
        }
        g_self = module;
        g_plays = vimp::host::start(module);  // finds the game on a thread of its own, then runs scriptMain in it
        if (!g_plays) return TRUE;
        vimp::gamehost::register_script(vimp::gamehost::script_lifecycle(), module, scriptMain);
        streamfiles::start();
    } else if (reason == DLL_PROCESS_DETACH && g_plays) {
        g_keepAlive = false;
        // The BYE goes first, from fixed bytes: at process exit the other threads are gone, perhaps holding the lock
        // scriptUnregister takes, or the heap's, and then nothing after that point runs.
        if (g_sock != INVALID_SOCKET) {
            uint32_t tok = g_sessionToken.load(std::memory_order_relaxed);
            if (tok != 0) {
                char bye[8] = {'V', 'M', static_cast<char>(TOKEN_WRAP), 0, 0, 0, 0, static_cast<char>(BYE)};
                std::memcpy(bye + 3, &tok, 4);
                sendto(g_sock, bye, sizeof bye, 0, reinterpret_cast<const sockaddr*>(&g_server), g_serverLen);
            } else {
                static const char bye[] = {'V', 'M', static_cast<char>(BYE)};  // Writer(BYE), without allocating
                sendto(g_sock, bye, sizeof bye, 0, reinterpret_cast<const sockaddr*>(&g_server), g_serverLen);
            }
        }
        nuisurf::ending();
        vimp::gamehost::unregister_scripts(vimp::gamehost::script_lifecycle(), module);
        if (g_sock != INVALID_SOCKET) closesocket(g_sock);
        if (!reserved) integrity::unwatchDlls();  // Windows calls it for every DLL
        if (!reserved) gameHudRestore();
        if (!reserved) slowmo::restoreCinematics();  // else the game keeps pointers into this module
        if (!reserved) playerbones::shutdown(), drivetrainread::shutdown();
        if (!reserved) pedbody::leave();  // the peds' own body values go back
        if (!reserved) pads::restore();  // unloaded while the game goes on: its imports point back at XInput
        if (!reserved) keyfilter::restore();  // and GetAsyncKeyState's at user32 (phone_key)
        if (!reserved) mouseblock::restore();  // and GetRawInputData's and GetRawInputBuffer's
        if (!reserved) sysperf::stop();
        if (!reserved) pausemenu::stop();  // the pause menu's two functions back
        if (!reserved) launcherpage::shutdown();  // the launcher's page goes
        if (!reserved) nui::shutdown();  // and the page window
        if (!reserved) syscursor::restore();  // after the pages: the cursor's functions at user32
        // Delete only this writer's marker, while it still owns the log file.
        if (g_ownLogMarker) DeleteFileA(g_sessionMark.c_str());
        if (g_log) fclose(g_log);
    }
    return TRUE;
}
