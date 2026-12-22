// VI:MP's client scripts: the client side of FiveM-style resources, run in vimp.asi.
// One Lua 5.4 state per resource, with the FiveM API of server/src/prelude.lua (the same file the
// server runs), natives by FiveM name (natives_fivem.inc), and the network through vimp.cpp.
//
// Everything here runs on the game's script thread (natives need it): vimp.cpp calls in from tick().
#pragma once
#include <array>
#include <cstdint>
#include <string>
#include <vector>

#include "types.h"
#include "bodyshape.h"
#include "bonepreview.h"
#include "concore.h"
#include "resource_draw.h"

namespace scripts {

// What the script host needs from vimp.cpp.
struct Env {
    // The locally configured endpoint, not a name or address supplied by scripts or server replies.
    std::string serverAddress;
    // A blob to the server (proto/src/blob.rs kinds), reliably and in order.
    void (*sendBlob)(uint8_t kind, const std::vector<uint8_t>& body) = nullptr;
    // Reliable items sent to the server and not acked yet (latent events wait while there are many).
    size_t (*pending)() = nullptr;
    void (*log)(const char* line) = nullptr;
    void (*logFile)(const char* line) = nullptr;
    // My server id (-1 before WELCOME).
    int (*myServerId)() = nullptr;
    std::string (*myName)() = nullptr;
    // Numeric address of the active game's remote peer (empty until WELCOME or after disconnect).
    std::string (*serverEndpoint)() = nullptr;
    // The loaded game's PE build stamp, or 0 if unknown.
    uint32_t (*gameBuild)() = nullptr;
    void (*say)(const std::string& line, concore::Level level) = nullptr;
    // The other players as the client knows them: server id, name and ped (none: not in range).
    struct Remote {
        int id;
        std::string name;
        Entity ped;
    };
    std::vector<Remote> (*remotes)() = nullptr;
    struct Npc {
        uint16_t net;
        Entity ped;
    };
    std::vector<Npc> (*sharedNpcs)() = nullptr;
    // Zero hash reads the owner's current outfit. A nonzero hash requests one exact removal.
    const char* (*npcOutfit)(uint16_t net, uint32_t hash, uint32_t variant, uint32_t category,
                             std::vector<std::array<uint32_t, 3>>& rows) = nullptr;
    struct Shared {
        Entity entity;
        uint8_t kind = 0;
        float pos[3] = {};
    };
    std::vector<Shared> (*shared)() = nullptr;
    bool (*keysTaken)() = nullptr;
    // CreateVehicle: asks the game for a vehicle (made over a few frames, off the script's pass); a ticket, 0
    // refused. Its result: 0 still being made, 1 made (in `out`), -1 failed/canceled.
    // The resource owns the request until it consumes the result, including while its plate loads.
    int (*askVehicle)(const std::string& resource, uint64_t model, float x, float y, float z, float heading) = nullptr;
    int (*vehicleResult)(const std::string& resource, int ticket, Entity* out, bool consume) = nullptr;
    const char* (*getDeformation)(Entity vehicle, std::string& out) = nullptr;
    const char* (*setDeformation)(Entity vehicle, const char* data, size_t size) = nullptr;
    void (*vehicleJobsResourceStopped)(const std::string& resource) = nullptr;
    // Empty text reads. A write succeeds only after reading the change back from the game.
    bool (*vehiclePlate)(Entity vehicle, const std::string& text, std::string& actual, bool& pending) = nullptr;
    // SetVehicleSignText / GetVehicleSignText (signtext.h): an empty text reads.
    bool (*vehicleSign)(Entity vehicle, const std::string& text, std::string& actual) = nullptr;
    // CreatePed: the same for a ped (vehicleResult answers its ticket too), which belongs to `resource`: deleted when
    // that stops (pedsResourceStopped, also when the player leaves the server). Heading in radians.
    int (*askPed)(const std::string& resource, uint64_t model, float x, float y, float z, float heading) = nullptr;
    void (*pedsResourceStopped)(const std::string& resource) = nullptr;
    // DeleteEntity of a ped CreatePed made: true when it was one (and is gone), false for any other entity.
    bool (*deletePed)(Entity ped) = nullptr;
    // TaskPlayAnim on such a ped: null when the game was asked to play it, otherwise why not.
    const char* (*playPedAnim)(Entity ped, uint32_t dict, uint32_t clip, int durationMs) = nullptr;
    // Whether a ped may be given a task now. False only for a ped CreatePed made that the game keeps simplified (far
    // away): its task natives would close the game.
    bool (*pedTakesOrders)(Entity ped) = nullptr;
    // CreateObject: the same for a prop (made frozen where it is asked; `dynamic` false keeps it frozen;
    // `shared`: the other players see it too, propsync.h).
    int (*askObject)(uint64_t model, float x, float y, float z, bool dynamic, bool shared) = nullptr;
    int (*objectResult)(int ticket, Entity* out) = nullptr;
    // A script attached one entity to another (AttachEntityToEntity), told once the game did it, with its arguments.
    struct Attach {
        Entity what{}, to{};
        int bone = 0;
        float off[3] = {}, rot[3] = {};
        uint8_t bits = 0;  // the four booleans, the first in bit 0
        int order = 0;
    };
    void (*attached)(const Attach& a) = nullptr;
    // A resource's map file (its `map` entries in fxmanifest.lua, client/mapper.h): its props are placed by distance
    // until the resource stops. False, with `why`, when the file holds nothing to place.
    bool (*mapLoad)(const std::string& res, const std::string& path, const std::string& text, std::string* why) = nullptr;
    void (*mapUnload)(const std::string& res) = nullptr;
    // GetEntityModelNameHash: the joaat of the name of an entity's model (the game keeps it beside the 64-bit key,
    // model info +0x68), e.g. joaat("dinghy"); 0 if the entity does not resolve. Read-only, every read guarded.
    uint32_t (*modelNameHash)(Entity e) = nullptr;
    // GetLoadedVehicleModels: the vehicle models in the game's vehicle pool now, each once: 64-bit key, name joaat
    // and how many vehicles use it. Read-only, every read guarded.
    struct LoadedModel {
        uint64_t key;
        uint32_t nameHash;
        int count;
    };
    std::vector<LoadedModel> (*loadedVehicleModels)() = nullptr;
    // GiveWeaponToPed: puts a weapon item with `ammo` rounds into the inventory of the player's own ped. 1 asked of
    // the game, 0 the game refused, -1 no such weapon in this game, -2 not our ped, or this build's inventory is not the dump's.
    int (*giveWeapon)(Entity ped, uint32_t item, uint32_t ammo) = nullptr;
    // CreateWorldMarker / DeleteWorldMarker: the game's own world marker (the arrow, ring or chevron it draws at a
    // place, as in its races). createMarker returns the game's marker id (>= 0), or -1 when it was not made;
    // removeMarker takes that id back and says whether the game accepted it. Angles are radians, sizes and
    // positions game units; every field was checked by the caller (finite, in range).
    struct WorldMarkerSpec {
        uint32_t type;      // marker type hash (0x0C5B4035: the race chevron)
        uint32_t colour;    // joaat of a game colour name (COLOR_RED, ...)
        float pos[3];
        float rot[3];
        float scale[3];
        float opacity;      // 0..1
    };
    int (*createMarker)(const WorldMarkerSpec& m) = nullptr;
    bool (*removeMarker)(int id) = nullptr;
    // SetPlayerModel: the player's own body becomes that model (made over a few frames, off the script's pass).
    // 1 asked, 0 one is already being made. playerModelState: 0 none asked yet, 1 being made, 2 done, -1 the last
    // one failed (the log says why).
    int (*askPlayerModel)(uint64_t model) = nullptr;
    int (*playerModelState)() = nullptr;
    // SetPlayerOutfit: dresses the player's own ped in these items of the game's item database, the way the copies
    // of other players are dressed (outfit_metaped.h). 1 asked of the game, 0 the game refused, -1 this game has
    // no dressing path. What the ped wears after is read and sent to the others as any change of clothes is.
    int (*setOutfit)(const std::vector<uint32_t>& items, const std::vector<uint32_t>& variants) = nullptr;  // variants: empty, or one per item
    // Null result means the game accepted the request, otherwise a reason.
    const char* (*setOutfitPiece)(uint32_t hash, uint32_t variant, bool remove) = nullptr;
    const char* (*replaceOutfitItem)(uint32_t hash, uint32_t variant) = nullptr;
    // On-demand reads, separate from the network cache. Null on success.
    const char* (*readOutfit)(bool components, std::vector<std::array<uint32_t, 3>>& rows) = nullptr;
    // GetPlayerOutfit: what the player's own ped wears as last read (outfitsync.h, once a second): the item's hash,
    // its variant and its category, each.
    std::vector<std::array<uint32_t, 3>> (*myOutfit)() = nullptr;
    // Opaque local snapshot. A null reason means the snapshot is ready.
    const char* (*captureOutfitRefs)(std::string& token) = nullptr;
    // SetPlayerOutfitRefs: puts a snapshot's outfit on our own ped. Null: loading, otherwise a reason. outfitRefsState:
    // 0 none asked yet, 1 loading, 2 done, -1 the last one failed (the log says why).
    const char* (*wearOutfitRefs)(const std::string& token) = nullptr;
    int (*outfitRefsState)() = nullptr;
    void (*quit)() = nullptr;
    // SetPedBodyShape and the others (bodyshape.h, pedbody.h), on any ped: null when done, otherwise a reason. What a
    // resource holds is put back when it stops (bodyResourceStopped).
    const char* (*setBodyShape)(Entity ped, const std::vector<bodyshape::Control>& offsets, const std::string& resource) = nullptr;
    bool (*bodyShape)(Entity ped, std::vector<bodyshape::Control>& offsets) = nullptr;
    const char* (*bodyControls)(Entity ped, std::vector<bodyshape::Control>& own) = nullptr;
    const char* (*setBodyScale)(Entity ped, float scale, const std::string& resource) = nullptr;
    const char* (*resetBody)(Entity ped) = nullptr;
    unsigned (*scanBones)(const std::string&, bonepreview::Scan&) = nullptr;
    bool (*previewBones)(const std::string&, unsigned, const bonepreview::Batch&, unsigned&) = nullptr;
    void (*clearBones)(const std::string&) = nullptr;
    void (*bodyResourceStopped)(const std::string& resource) = nullptr;
    struct Networked {
        Entity entity;
        int net = 0;
        int owner = 0;
        bool vehicle = false;
    };
    std::vector<Networked> (*networked)() = nullptr;
    std::vector<Entity> (*pool)(int type) = nullptr;
    void (*askControl)(int net) = nullptr;
    // The vimp.exe that shows resource pages (nui.h); empty: none.
    std::string nuiHost;
    // In-game pages: drawn in the game's window (nui_surface.h). On; false only in tests.
    bool nuiIngame = true;
    // The page's cursor: auto 0, windows 1, own 2 (nui_surface.h). vimp.asi uses auto.
    int nuiCursor = 0;
    // Frame (true) or overlay: how in-game pages are drawn first (nui.h); the frame falls back to the overlay itself.
    bool nuiFrame = true;
    bool (*devtoolsOff)() = nullptr;
    // A convar the client itself sets (vimp_client_*, what it does on its own, e.g. player blips); "": not one.
    // GetConvar reads it before the server's.
    std::string (*clientConvar)(const std::string& name) = nullptr;
    // GetVimpServerTime: the server's clock now (ms, as the server counts it), as this game estimates it; false until
    // the first PONG. Null: never known (tests).
    bool (*serverTime)(int64_t& ms) = nullptr;
    // IsPauseMenuActive: the game's pause menu is up (pausekeep.h sees the game ask to pause); null: never.
    bool (*pauseMenu)() = nullptr;
    // PressVimpPhoneButton: the game sees its phone button pressed for a moment (phone.h); false when it cannot.
    bool (*pressPhone)() = nullptr;
    void (*blockPause)() = nullptr;
    void (*openFrontend)(bool settings) = nullptr;
    float (*measureResourceText)(const std::string& text, float size) = nullptr;
    // scripts=0 in vimp.ini: onBlob takes nothing.
    bool enabled = true;
    bool js = false;
    std::string jsDir;
    bool cs = false;
    // Whether this server's C# may run here (`cs` in vimp.ini names it, or is 1). Asked before each resource's C#
    // is loaded, whatever the server announced: a server that sends .net.dll files without HELLO_CS still gets
    // nothing run. None: no C# runs.
    bool (*csAllowed)() = nullptr;
    std::string csDir;
    std::string dotnetDir;
};

void init(const Env& env, const std::string& dataDir);
// Whether we keep the server's files on disk (VIMP_CACHE_DIR): then we say KIND_HELLO_CACHE before HELLO_SCRIPTS,
// and the server sends the files' hashes (KIND_FILE_REF) for us to take from the cache or ask for.
bool caching();
// The body of our KIND_HELLO_SEAL, said before KIND_HELLO_CACHE: the public half of a fresh key for this session
// (sessionseal.h), so the server's file key comes wrapped under the session's key. Empty: no random source, and
// nothing is said (the server sends KIND_FILE_KEY, as to an older client).
std::vector<uint8_t> sealHello();
bool javascript();
bool csharp();
// A whole blob from the server (KIND_FILE, KIND_START, KIND_STOP, KIND_EVENT, KIND_STATE, KIND_CONVAR,
// KIND_HELLO_LATENT, KIND_LATENT).
void onBlob(uint8_t kind, const std::vector<uint8_t>& body);
// Every frame: threads due, key mappings.
void tick();
// SetGameMouseBlocked(true): the first resource that has it set (empty: none), for mouseblock.h.
std::string gameMouseBlockedBy();
void beginDrawFrame();
const std::vector<resource_draw::Command>& drawCommands();
// The server dropped us or we joined again: stop every resource (the server sends them again).
void reset();
// resmon (the F8 console): each running resource, what its Lua took per frame on average over the last whole second,
// its longest call in that second, and the memory its Lua state holds now.
struct Usage {
    std::string name;
    float msPerFrame;
    float peakMs;
    uint32_t memKb;
};
std::vector<Usage> usage();
// The F8 console's `profiler ...` (profiler.h), its words as typed: what to print. profilerSaid: what it has to say
// since (the recording reached its last frame).
std::vector<std::string> profiler(const std::vector<std::string>& words);
std::vector<std::string> profilerSaid();
// A command a client resource registered (RegisterCommand), run as typed in the F8 console: false if none has it.
bool command(const std::string& line);
// The commands the client resources registered (lower case).
std::vector<std::string> commandNames();
// For the debug overlay: how many resources run, and the last error.
size_t running();
std::string lastError();
// A convar the server replicated (setr in its server.cfg), or empty. Read by the sync code (vimp_pose_hz, vimp_delay_ms).
std::string serverConvar(const std::string& name);

// Join / load screen (FiveM-style): files from the server and resources starting.
struct JoinProgress {
    size_t bytes = 0;
    size_t fileCount = 0;
    size_t resourceCount = 0;   // resources that have at least one file
    size_t startedCount = 0;    // resources that got START
    std::string current;        // last "res/path" or "Starting res"
    std::vector<std::string> log;
};
JoinProgress joinProgress();
// Still receiving or starting server resources (after WELCOME).
bool joinBusy();
// The server's loading screen (loadscreen.h): its page shows. vimp.cpp draws none of VI:MP's own interface over it,
// keeps the game's keys from the game, and closes it (loadscreenClose) when loadscreen::decide says.
bool loadscreenUp();
bool loadscreenManual();
// A message to its page (the connection's steps).
void loadscreenMessage(const std::string& json);
void loadscreenClose(const char* why);
// How long ago (ms) a resource script last set the game's clock or weather (SetClockTime, PauseClock,
// SetWeatherType, ...); UINT64_MAX if none did. The server's clock (worldsync.h) waits while one does.
uint64_t worldTouchedAgoMs();
// The last scenario a resource asked a ped for (TaskStartScenarioInPlaceHash, TaskStartScenarioAtPosition): the ped,
// the scenario's hash and a count that grows with every ask (0: none yet). ped_activity_sync sends it for ours.
struct ScenarioAsk {
    Entity ped;
    uint32_t hash = 0;
    uint32_t seq = 0;
};
ScenarioAsk lastScenarioAsk();

}  // namespace scripts
