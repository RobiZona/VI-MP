# VI:MP: FiveM compatibility specification

Version 1, 2026-12-10.

The goal of VI:MP is that a resource written for FiveM can be copied into `resources\` and work: the same client
and server functions, the same events, exports, state bags, convars and permissions. This document says, area by
area, what exists today, what can be done, what cannot and why, and what still needs research. The numbers come
from [FIVEM-NATIVES.md](FIVEM-NATIVES.md), which `tools/compat_report.py` generates.

## Summary

| Area | Today | Verdict |
|---|---|---|
| Lua (server and client) | CfxLua, FiveM's own Lua: its syntax and native vectors. Runs pma-voice unchanged | Done. Matrices and the `glm` library are left out |
| JavaScript | Server JS in Node.js, behind `vimp_js`; client JS in V8, in a `vimp.asi` built with `VIMP_JS` and `js=1` in `vimp.ini`. Both off by default: [JAVASCRIPT.md](JAVASCRIPT.md) | Done, to be tried with real resources (and the client in the game) |
| C# | In .NET 10, with FiveM's C# API: the server's behind `vimp_csharp`, the game's behind `VIMP_CSHARP` and `cs` in `vimp.ini` (all off by default): [CSHARP.md](CSHARP.md) | Done on both sides, to be tried with real resources and in game |
| Events | The basics, `playerConnecting` with deferrals | Fully possible. Missing: resource and game events |
| Exports | Done between Lua resources | Fully possible, including the `__cfx_export_` scheme bridges use |
| Game natives | 1501 by name | Partial forever: GTA VI shares only 26 % of GTA V's names |
| FiveM's own functions | [Counts by side](FIVEM-NATIVES.md) | Entity functions depend on which data is synced |
| State bags | Player, global, entity | Fully possible |
| Resources | `fxmanifest` (run as Lua), `server.cfg`, hot `restart`/`ensure`/`start`/`stop`/`refresh` | Possible. Missing: cached download |
| NUI | WebView2 window over the game: `ui_page`, `loadscreen`, messages, callbacks, focus | Done for menus, HUDs and loading screens. No DUI, no exclusive fullscreen |
| Voice | Functions that only keep state | Possible with our own voice. It will not be real Mumble |
| Entities and OneSync | Players synced by hand | Partial. There is no game netcode: each thing is synced separately |
| ACE permissions | Done | Complete |
| txAdmin | None | Not for now. It needs JavaScript, NUI and FXServer's process interface |
| Cfx.re services | Do not apply | Not possible: licences, server list, `license:`/`steam:` identifiers, Tebex |

## 0. What shapes everything

**The game is not GTA V.** GTA VI has 6829 known natives, and only 2053 have a name (1501 reviewed, 552 unreviewed
guide names). FiveM names 3629 GTA V natives and only 978 exist in GTA VI under the same name. A resource that
calls a native the game does not have cannot work, unless VI:MP emulates it with others.

**Handles are different.** In GTA V an entity is an integer. In GTA VI it is a 128-bit GUID. `vimp.asi` already
translates them to integers for scripts.

**GTA VI here is a single-player game.** There is no online session and no netcode we can use. FiveM leans on GTA
Online's code to sync entities. VI:MP syncs on its own, through natives (see `SYNC-V2.md`). Everything FiveM gets
for free from the networked game has to be done by hand.

**FiveM's licence.** The repository has two licences. `code/components/citizen-*`, `code/client/shared`,
`citicore`, `vfs-core` and `code/tools` are LGPL 2. Everything else, including `data/` (the `scheduler.lua` and the
native loaders) and `ext/`, is under Rockstar's platform agreement, which does not allow reuse. The rule for VI:MP:
names, signatures and behaviour are used as an API reference, and everything is written from scratch. No file is
copied.

## 1. Scripting

### Lua

**Exists.** CfxLua (FiveM's Lua 5.4) on the server (mlua) and in `vimp.asi`, one state per resource, with the same prelude
(`server/src/prelude.lua`). Threads (`CreateThread`, `Wait`, `SetTimeout`), basic promises, `Citizen.Await`,
`Citizen.InvokeNative` with its result markers and pointer values, `msgpack`, `json`, vectors as tables,
`` `hash` `` literals and `debug.traceback`.

**Possible and clear.**

- `Citizen.CreateThreadNow` with a name, full `promise` (chained `next`, `promise.all`), `Citizen.Trace` without
  the extra newline, `os.time`/`os.clock`/`os.date` and nothing else from `os` or `io` (as in FiveM).
- `source` as in FiveM: a number in network events, an empty string in local ones.
- Errors shaped `SCRIPT ERROR: ...` with a traceback, which is what people look for in the console.

**Done: VI:MP's Lua is CfxLua.** FiveM does not use standard Lua but CfxLua, a variant with extra syntax: compound
operators (`+=`, `-=`, `..=`), safe navigation (`a?.b`), unpacking with `in`, `/* */` comments, hashes between
backticks, and vectors and quaternions as native types. Modern resources with `lua54 'yes'` (ox_lib, ox_inventory)
use that syntax. Decided 2026-12-10; this is how it was done:

- `third_party/cfxlua`: branch `luaglm-548` of `citizenfx/lua`, commit 4b086dc, the one FiveM pins as a submodule.
  MIT (Lua, LuaGLM and GLM). Built with the same options FiveM uses (`code/vendor/lua.lua`), minus the `glm` library
  and the serialization ones.
- Server: `third_party/mlua-sys` is mlua-sys 0.14.0 with two changes: it builds CfxLua instead of the Lua of
  `lua-src`, and the type numbers are CfxLua's (the vector is type 4 and the others shift).
- Client: `vimp.asi` links the same CfxLua (`client/CMakeLists.txt`).

**Native vectors: done.** `vector2`, `vector3`, `vector4` and `quat` are CfxLua's own type, as in FiveM:
`type(v) == 'vector3'`, `#v`, `v.xy`, arithmetic. They travel through events, state bags and exports (msgpack
extensions 20 to 23), `json.encode` writes them as an `{x, y, z}` object, and the client's natives take and return
them. mlua does not know the type, so the server asks the prelude for the numbers (`__vimp_vecparts`). Matrices and
the `glm` library are left out.

### What client scripts can reach

Client scripts come from the server a player joins, so `vimp.asi` treats them, and everything the server sends
for them, as untrusted.

- **Libraries** (`client/script_sandbox.cpp`): base, `coroutine`, `table`, `string`, `math`, `utf8`; `os` with
  only `clock`, `date`, `time` and `difftime`; `debug` with only `traceback`. No `io`, `package`, `require`,
  `dofile`, `loadfile`, `string.dump` or FFI. `load` reads text only: a binary chunk is refused whatever mode is
  asked for.
- **Names and paths** (`client/script_guard.h`): a resource name is 1 to 64 of `A-Z a-z 0-9 _ -` and not a
  Windows device name (`CON`, `NUL`, `COM1`...); a blob with any other name is dropped (and said once in
  `vimp.log`). The path of a file in a resource is relative, `/`-separated, with no empty, `.` or `..` part, no
  `\`, `:`, control characters or device names; such a file is left out, and so is a `ui_page` that is not such a
  path. The client writes `SetResourceKvp` data separately per server and resource (`vimp-kvp-v2-<scope>.txt`).
  The resolved file path must stay in the data folder. `vimp nui` checks names and paths again.
- **`scripts=0`** in `vimp.ini`: the client does not ask for scripts, and any script blob the server sends anyway
  (files, start, stop, events, state, convars) is ignored, both in `vimp.cpp` and in the script host.
- **Natives.** `Citizen.InvokeNative` calls only natives in the client's table (`natives_fivem.inc`), with the
  table's argument types; an unknown id is an error. The table types an argument as int, hash, float, bool,
  entity, vector3 or *any*, and *any* may be a value, a string or a pointer: the table cannot say which. So for
  *any*, a pointer is only one the client made itself: a string (copied into a buffer of its own first, with spare
  room) or `Citizen.PointerValueInt()`, `PointerValueIntInitialized(v)`, `PointerValueFloat()`,
  `PointerValueFloatInitialized(v)`, `PointerValueVector()` or `PointerValueEntity()`, whose values after the call
  come back as extra results, as in FiveM. `PointerValueEntity()` is VI:MP's own: an entity written through a
  pointer is a 16-byte reference in GTA VI, and comes back as a handle (`PointerValueInt()` would give 4 bytes
  of it). `GetWaterHeight`, `GetWaterHeightNoWaves` and `TestVerticalProbeAgainstAllWater` need no pointer: the height
  comes back as the second result either way. A plain integer is a value, cut to its low 32 bits, as the game's script values are. A string result
  (`Citizen.ResultAsString()` on an *any* result) is read only from committed, readable memory, at most 4 KB.

  **Limits.** Cutting integers to 32 bits keeps a script from naming addresses above 4 GB (where the game's image is
  loaded), but an address below 4 GB can still be passed to a native that takes a pointer typed
  *any*, and a native's *any* result is still given to the script as a number (which can be an address). A
  native that writes through a pointer more than a string's spare room (64 bytes) can still write past it. Which
  natives take pointers is not in the table; typing them there would close this.

### JavaScript

**Server: exists, off by default.** With `set vimp_js 1` (Node.js is in the release's runtimes zip), a resource's server
JS runs in one Node process, with FiveM's server JS API and Node's modules, next to its Lua (option 1 below). The API
is the resource's Lua state underneath, so JS and Lua share events, exports, commands and state bags. A call into the
server costs about 40 µs. [JAVASCRIPT.md](JAVASCRIPT.md) has the details and limits. Without `vimp_js`, `.js` scripts
are skipped with a warning that says how to turn it on.

**Client: exists, off by default.** As in FiveM, the client runs V8 without Node (option 2). VI:MP's `vimp.asi` has
it, and V8 is in the release's runtimes zip; it runs when the player sets `js=1` in `vimp.ini`. It has FiveM's
client JS API, shared with the server's, and the client's natives by their FiveM names, through the resource's Lua. A
native call costs about 2 µs. The server sends `.js` client scripts only to games that run them (`HELLO_JS`); any other
game gets only the Lua, as before.

FiveM uses V8 with Node on the server and V8 without Node on the client. The server JS resources that matter (oxmysql,
Discord bridges, txAdmin) use Node modules, so a JS engine without Node is not enough. The options were:

1. One Node process per server (Node installed separately), holding the JS resources, with a bridge to the VI:MP
   server. FiveM's functions are synchronous, so the bridge has to block. This unlocks the most resources.
2. Embed V8 (`rusty_v8`/`deno_core`). Good for simple JS and for the client. It does not give Node.
3. Skip JS and cover what matters natively: an internal resource that **provides** `oxmysql` with its same exports
   (`query`, `single`, `scalar`, `insert`, `update`, `prepare`, `transaction`), written in Rust. ESX, QBCore and ox
   depend on it, and it is the first thing a real server needs.

Option 3 came first (VI:MP's own `oxmysql`); option 1 is what `vimp_js` is.

### C#

**Server: exists, off by default.** With `set vimp_csharp 1` (.NET 10 is in the release's runtimes zip), a resource's
`.net.dll` assemblies run in one .NET process, with FiveM's server C# API (`CitizenFX.Core`: `BaseScript`, events,
exports, ticks, commands, `API.*`). Each resource has its own load context, as each FiveM resource has its own
AppDomain. As for JavaScript, the API is the resource's Lua state underneath, so C#, Lua and JS share events, exports,
commands and state bags. A native call costs about 36 µs. [CSHARP.md](CSHARP.md) has the details and limits.

**Client: exists, off by default.** VI:MP's `vimp.asi` starts the .NET 10 runtime of the release's runtimes zip (through hostfxr, on a thread of its own that hands every native back to the script fiber), and runs a
resource's `.net.dll` client scripts with FiveM's client C# API: every native of the game by its FiveM name
(generated from `client/natives_fivem.inc`), `Game`, `World.CreateVehicle`, `Player`, `Entity`, `Ped`, `Vehicle`.
Unlike Lua and JS it has no sandbox, so a player turns it on per server (`cs` in `vimp.ini`), and the server sends the
C# only to games that said `HELLO_CS`. A native call costs about 2 µs. Tested with `scripts_test` and in game.

## 2. Events

**Exists.** `AddEventHandler`, `RemoveEventHandler`, `RegisterNetEvent`, `TriggerEvent`, `TriggerClientEvent` (to
one, or to all with -1), `TriggerServerEvent`, network event protection, `source`, `GetInvokingResource`,
`CancelEvent`, `WasEventCanceled`, latent events (`TriggerLatentClientEvent`, `TriggerLatentServerEvent`: in
pieces at a rate, `docs/PROTOCOL.md`), the limits on events from clients (`netEvent`, `netEventFlood`,
`netEventSize`, with their convars), and the events `playerJoining`, `playerDropped`, cancelable server `onResourceStarting`, server `onResourceListRefresh` after a catalog refresh, `onResourceStart` and
`onServerResourceStart`. VI:MP adds `onClientScriptError`, the uncaught errors of client scripts and pages
([CLIENT-API.md](CLIENT-API.md#script-errors)). The server also emits `playerEnteredScope` and `playerLeftScope`
with `(playerId, forPlayerId)` when visibility changes. See [SERVER-API.md](SERVER-API.md#server-events) for the event
arguments and scope conditions.

For unknown player chat commands, `__cfx_internal:commandFallback` is server-origin only and can consume the
line (see [Resources](RESOURCES.md#unknown-slash-commands)). For a line typed in the server's console that no
command takes, the server raises `rconCommand(name, args)`; there is no RCON service, so only the console raises it.
`RegisterConsoleListener` and `GetConsoleBuffer` give resources the console, with secret convar values hidden.

**Possible and clear.**

| Missing | Note |
|---|---|
| `presentCard` in `playerConnecting` | VI:MP shows plain-text `fallbackText` (or the card's TextBlocks), not forms, and never calls its callback |

**Depends on sync.** `entityCreating`, `onPlayerBucketChange` and `onEntityBucketChange` need the server's entity
registry (section 9). `entityCreated` runs when a player claims a vehicle or a shared person, with the owner and the
kind after the entity; `entityRemoved` when one goes, with the last owner, the kind and why
([RESOURCES.md](RESOURCES.md)).

**Needs research.** `gameEventTriggered` and the `CEventNetwork...` events (damage, death, entering a vehicle) come
from GTA V's network event system. In GTA VI the equivalent has to be found, or emulated by comparing state every
frame. The `baseevents` resource (`baseevents:onPlayerDied`, `enteredVehicle`) is pure Lua over natives and will
work as soon as those natives exist.

## 3. Exports

**Exists.** `exports('name', fn)`, `exports.resource:name(...)`, `exports['resource']:name(...)`, functions as
arguments between resources, and exports and passed functions that wait (`Wait` inside), whose results reach a
caller in a thread (FiveM's `__cfx_async_retval`).

- FiveM implements exports as events: asking for `exports.a:b` triggers `__cfx_export_a_b` with a function that
  receives the export. "Bridge" resources (the ones that pose as `es_extended` or `qb-core`) listen to that event
  directly to offer exports under another resource's name. VI:MP does the same: `exports()` also registers that
  event, and an export that is not found is looked up through it.
- Exports declared in the manifest (`export 'fn'`, `server_export 'fn'`): the global function with that name is
  exported.

**Possible and clear.**

- `provide`: a resource that says `provide 'mysql-async'` answers `exports['mysql-async']`.

**Done.** Exports between Lua and JS, on the server and in the game, both ways, with FiveM's `__cfx_async_retval` for
a JS export that returns a promise.

Exports with C#, on the server and in the game, both ways, with async ones too: done.

## 4. Natives

### The game's

**Exists.** `vimp.asi` exposes, under their FiveM names, the 1501 GTA VI natives with a reviewed name
(`GET_ENTITY_COORDS` as `GetEntityCoords`), with types, vectors and handle translation. `Citizen.InvokeNative`
accepts the GTA VI identifier.

**As in the game.** The game's natives are exposed as GTA VI has them, nothing converted: GTA VI's names in
FiveM's CamelCase (`UI_PROMPT_SET_VISIBLE` is `UiPromptSetVisible`), GTA VI's arguments, GTA VI's results. There
are no aliases with GTA V's or RedM's names (no `PromptSetText`, no `CreateVarString`). What the community
documents about GTA VI's natives works in VI:MP as written, and nobody takes a GTA V native for one that behaves
the same. Natives the NativeDB leaves unnamed are `N_0x<hash>`, as in FiveM; when VI:MP works one out from the
game's code, it gets its name in `tools/natives_vimp_names.json` (with how it was found) and
`tools/gen_fivem_natives.py` puts it in the table. A name the NativeDB has wrong is corrected in the same file
(`corrections`, with the evidence): `SetVehicleBurnout` was a native that never makes a burnout, and
`GetEntityVelocity` was listed as `ViGetEntityBonePositionPacked`. What is not a native stays FiveM's: events, exports, state bags,
`fxmanifest.lua`. That is the framework, not a conversion.

When the engine needs more than the natives to make something work, `vimp.asi` does it underneath, and the script
calls the natives as one of the game's scripts would. The case so far is the game's prompts, below.

**The game's prompts (`UiPrompt*`).** A script makes one as the game's scripts do:

```lua
local p = UiPromptRegisterBegin()
UiPromptSetControlAction(p, GetHashKey('INPUT_ENTER'))  -- 0-3: the control's slot; 4: refused
UiPromptSetText(p, 0x6C6FF39C)                          -- a game label's hash ("Omitir")
UiPromptSetStandardMode(p, 1)
UiPromptRegisterEnd(p)
-- every frame: UiPromptIsJustPressed(p), UiPromptIsPressed(p), UiPromptHasHoldModeCompleted(p)...
```

- In GTA VI a prompt is drawn only if its group was added to the prompt manager that frame, and no native adds a
  group: only the game's own systems do. So `vimp.asi` puts every prompt a script registered
  (`UiPromptRegisterEnd`) into VI:MP's group and adds that group, every frame. `UiPromptDelete` takes it out, and a
  resource that stops has its prompts deleted. This is checked against the game's bytes when `vimp.asi` starts; on
  another game build, or if a check fails, it stays off and says so in `vimp.log` (the prompts are made, not shown).
- `UiPromptSetText` is `0x62CFE87AB90C8339`, unnamed in the NativeDB; VI:MP named it from the game's code (see
  `tools/natives_vimp_names.json`). The native takes a game label's hash. **VI:MP extension:** a string instead
  of the hash is the text itself (`UiPromptSetText(p, 'Open the shop')`), since the game has no native to add a
  label of its own.
- `prompt_debug=1` in `vimp.ini` writes to `vimp.log` the state of the scripts' prompts (`ui=0` is drawn, any other
  number is why not) and the label (hash and text) of every game prompt you come near, to find label hashes.
- The game draws its prompts in the bottom right corner; the `voice` resource's HUD sits above them.
- Test resource: `vimp-server --cfg testdata\prompts\server.cfg` (resource `native-prompt`).

[FIVEM-NATIVES.md](FIVEM-NATIVES.md) lists the names common resources use on the client and distinguishes
Lua functions from game natives. The overlap by group gives a first indication of the work needed.

| Group | Same name in VI | Reading |
|---|---|---|
| ENTITY 73 %, CLOCK 86 %, FIRE 80 %, DECORATOR 83 % | High | They work almost directly |
| TASK/BRAIN 53 %, STREAMING 44 %, PED 40 %, CAM 36 %, VEHICLE 33 %, WEAPON 33 % | Medium | The basics are there. Many are missing |
| PLAYER 23 %, GRAPHICS 17 %, AUDIO 17 %, MISC 17 % | Low | They have to be emulated |
| HUD 4 %, NETWORK 5 % | Almost nothing | GTA VI's interface and network are different |
| STATS, NETWORKCASH, NETSHOP, SOCIALCLUB, MOBILE, APP, DATAFILE, CUTSCENE | 0 % | They belong to GTA Online. They do not exist |

**Possible and clear: emulate with other natives or with VI:MP's own data.**

- Network (done, docs/CLIENT-API.md): `NetworkGetNetworkIdFromEntity`, `NetworkGetEntityFromNetworkId`,
  `NetworkDoesNetworkIdExist`, `NetworkHasControlOfEntity`, `NetworkRequestControlOfEntity`, `NetworkGetEntityOwner`,
  `NetworkIsSessionStarted`. They come from VI:MP's entity registry, not from the game.
- Entity lists (done, docs/CLIENT-API.md): `GetGamePool` and `FindFirstPed`, `FindFirstVehicle` and `FindFirstObject`, from
  the game's own pools. Pickups are not read yet.
- Maths: `GetDistanceBetweenCoords`, and `GetEntityVelocity` if there is another way to read it.
- The "disabled" variants of the controls (`IsDisabledControlPressed`): the game has the normal ones.
- Creation: GTA VI creates asynchronously (`VI_CREATE_PED_ASYNC`, `VI_CREATE_VEHICLE_ASYNC`,
  `VI_CREATE_OBJECT_ASYNC`). `CreateVehicle`, `CreateObject` and `CreatePed` are offered with FiveM's signature by waiting
  inside the script's thread (docs/CLIENT-API.md). A ped is on that client only, its heading is in radians and it goes
  with its resource. `map` files and `stream/` folders: docs/MAPS.md.

**Needs research, one by one.**

- On-screen text and drawing (`DrawText`, `SetTextFont`, `BeginTextCommand...`, `DrawMarker`, `DrawLine`): GTA VI
  does not have GTA V's. There are `DRAW_RECT_RT` and `DRAW_SPRITE` (DRAW group). The realistic route is for VI:MP
  to draw with its own overlay and offer these functions on top. 3D markers need projecting to the screen.
- Blips: GTA VI has `BLIP_ADD_FOR_COORDS`, `BLIP_ADD_FOR_ENTITY`, `BLIP_ADD_FOR_RADIUS`, `SET_BLIP_SPRITE`,
  `SET_BLIP_SCALE`. `AddBlipForCoord` and friends can be offered on top. Icon and colour numbers will not be GTA
  V's.
- Clothing: there is no `SetPedComponentVariation`. There are `_GET_PERSCHAR_OUTFIT` and `_SET_PERSCHAR_OUTFIT` and
  an inventory system (ITEMDATABASE, INVENTORY). FiveM clothing resources will not work as they are: the component
  numbers belong to GTA Online's models.
- Weapons (`GiveWeaponToPed`, `RemoveWeaponFromPed`, `RemoveAllPedWeapons`, ammo), animations (`TaskPlayAnim` plays on the player's own ped, seen by the others, and on
  peds made by `CreatePed`, whole body, through `PLAY_ENTITY_SCRIPTED_ANIM`; the flags are missing), vehicle mods, plate styles, fuel, weather,
  sounds, screen fades (`DoScreenFadeOut`), notifications and on-screen help.
- The 552 natives with a guide name (they start with `_`) are not exposed to scripts. They can be, with an
  "unreviewed" warning.

**Not possible.**

- Calling natives by their GTA V identifier (`Citizen.InvokeNative(0x...)` with GTA V numbers): those numbers do
  not exist in GTA VI. The identifier can be translated to a name for the 978 that match, with a table. The rest
  fail.
- All of GTA Online: money, stats, shop, Social Club, phone.
- GTA V data: names of GTA V models, animations, weapons, zones, icons and controls. A resource that asks for the
  model `adder` or the animation `missheist...` will not find them even if the native exists. This is not fixed in
  VI:MP: it is fixed in the resource.

### FiveM's own

See [FIVEM-NATIVES.md](FIVEM-NATIVES.md) for the current counts. They measure which names a script
can find on each side. Some are stubs. For example, the server's `GetPlayerToken` always returns `nil`.

| Group | Verdict |
|---|---|
| ACE, resource metadata, raw state bags, convars with change listeners, registered commands | Done |
| Players | `GetPlayerIdentifierByType`, `DoesPlayerExist`, `GetPlayerPing`, `GetPlayerLastMsg` and `TempBanPlayer` work on the server. `SetPlayerName` and `GetPlayerTimeOnline` are not exposed. |
| Resources | `SaveResourceFile`, `StartResource` and `StopResource` work on the server; the last two act once the calling handler has returned. `ScheduleResourceTick` is a no-op. |
| HTTP (`PerformHttpRequest`, `SetHttpHandler`) | Done. `PerformHttpRequest` and `PerformHttpRequestAwait` use the system's `curl`, off the server's loop. `SetHttpHandler` answers `/<resource>/...` on the server's TCP port ([SERVER-API.md](SERVER-API.md)) |
| Entities on the server | `GetEntityHealth`, `GetVehiclePedIsIn` and `GetAllVehicles` already work with the server's synchronized entities. Other functions depend on which data VI:MP syncs. |
| Buckets and culling | Server scripts can get and set a player or entity's routing bucket. Server Lua has `SetPlayerCullingRadius` and `SetEntityDistanceCullingRadius` for synced players, vehicles and NPCs. |
| Colshapes | Done, on the server and in the game: players, NPCs and vehicles, not objects |
| Raw keys (`IsRawKeyDown`...) | Possible in `vimp.asi` |
| Client session (`GetCurrentServerEndpoint`, `GetGameBuildNumber`) | Implemented. `IsNuiFocused` also works on the client. |
| NUI and DUI | Section 7 |
| Mumble | Section 8 |
| Timecycles, runtime textures, fonts, handling, doors (the `gta5` ones) | Research. They touch game memory |
| Discord Rich Presence | Seven client Lua setters. The launcher owns the connection and applies the player's Discord setting. |
| Commerce (`DoesPlayerOwnSku`...), `GetPlayerGuid` | Do not apply. They can stay as functions that answer "no" |

When the launcher starts the game, `SetDiscordAppId` and `SetRichPresence` select the resource's application
and text. Pass the public ID as a string. Use `SetRichPresence("Freeroam | 1/8", "Southside")` to set Discord's
details and state separately. The second argument is optional. Omitting it clears the previous state.
Discord controls the layout and may hide the state in compact views. Each field supports up to 128 characters.
`SetDiscordRichPresenceAsset` and `SetDiscordRichPresenceAssetSmall`
take uploaded asset keys, with hover text from `SetDiscordRichPresenceAssetText` and
`SetDiscordRichPresenceAssetSmallText`. `SetDiscordRichPresenceAction(index, label, url)` sets slot 0 or 1
(HTTPS only). The game sends a complete activity for the last resource to write, never a mix of two resources.
An empty presence text or stopping the resource releases it. Disconnecting releases all overrides.
The launcher checks for updates every five seconds. Private and Off ignore all overrides. A client without a
matching launcher can run these calls but will not change Discord. See [SECURITY.md](SECURITY.md#discord-presence).

`GetCurrentServerEndpoint()` is client-only. It returns the connected game server's numeric UDP address and
port (`127.0.0.1:7788` or `[::1]:7788`), or `nil` if the session is not active. It does not do DNS lookups
or return the player's local address. The value can be a private address; avoid forwarding it to telemetry.

Client `GetGameBuildNumber()` returns the loaded GTA VI executable's unsigned PE build stamp (e.g.
`1794606036` for the 1.0.2.1 build), not a GTA V build number or a semantic version. Unknown builds
without a stamp return `0`; the server still returns `0` because it does not load the game executable.

## 5. State bags

**Exists.** `Player(id).state`, `LocalPlayer.state`, `Entity(id).state`, `GlobalState`, `:set(k, v, replicated)`,
`AddStateBagChangeHandler`, replication to clients, and the client can write its own player bag.

- As in FiveM, `LocalPlayer.state.x = v` on the client is **not** replicated: only `:set(k, v, true)` reaches the
  server.
- `GetStateBagValue`, `SetStateBagValue`, `StateBagHasKey`, `GetStateBagKeys`, `EnsureEntityStateBag`.
- `Player()` and `Entity()` accept an already created object, as in FiveM.

**Possible and clear.**

- The client can only write bags of entities it controls. Today, only its own player bag.
- Read-only `GlobalState` on the client.
- Entity bags by network identifier (`entity:<netId>`) and local ones (`localEntity:<handle>`).
- Sending entity bags only to those who have the entity in range.
- Rate and size limits.
- Deleting the bag when the entity goes away.

## 6. Resources

**Exists.** `fxmanifest.lua` and `__resource.lua`, run as Lua (`docs/RESOURCES.md`, "The manifest"), globs,
`dependency`, `server.cfg` with `ensure`, `start`,
`stop`, `exec`, `set`, `setr`, `sets`, `[category]` folders, sending client scripts, `LoadResourceFile`,
`GetResourceState`, `GetResourcePath`, `GetResourceMetadata`, `GetNumResourceMetadata`; on the server, KVP kept on
disk, `SaveResourceFile` and SQL through oxmysql's calls on SQLite (`docs/RESOURCES.md`, "Saving data"). While the server runs:
the console commands `restart`, `ensure`, `start`, `stop` and `refresh` (also through `ExecuteCommand` with the
`command.<name>` right), `onResourceStop`, cancelable server `onResourceStarting`, `onResourceListRefresh`, and `vimp_autoreload` (`docs/RESOURCES.md`).

**Possible and clear.**

| Missing | Note |
|---|---|
| `provide` | A resource alias |
| `dependency` constraints (`/server:5000`, `/onesync`, `/gameBuild:...`) | Accept them and answer yes where it makes sense |
| `server_only`, `lua54`, `game`, `fx_version`, `this_is_a_map` | Accept without complaining. `game 'gta5'` must not prevent loading |
| `@resource/file.lua` in `shared_script` | This is how ox_lib is loaded. The server runs it (from 0.2.9-beta.2; before, it was not found); it is dropped on the client side today: it has to be sent |
| Cached, verified download | Pending |

**Needs research.**

- `data_file` and the `stream/` folder: in FiveM they load models, maps, `handling.meta` and `vehicles.meta`. In
  GTA VI the formats are different and there are no tools. Added cars and maps stay out until that base exists.
- `loadscreen`: depends on NUI.
- FiveM's system resources (`sessionmanager`, `spawnmanager`, `mapmanager`, `chat`, `hardcap`, `baseevents`) come
  from `cfx-server-data`. Their licence has to be checked. Several resources require them as a dependency
  (`spawnmanager` above all), so VI:MP needs its own versions. VI:MP now ships `sessionmanager`, `spawnmanager`
  and `hardcap`, adapted from vimp (gecko-vimp), GPL-3.0-or-later (`docs/RESOURCES.md`); `chat` is a resource too, as in FiveM (the
  window is drawn by the client, natively, only while the resource runs), with `playerlist`, `playernames`,
  `playerblips` and `pvp`: the server decides them for every player (`docs/RESOURCES.md`, "The server decides").
  `mapmanager` and `baseevents` are missing.

**Decided (2026-12-10).** `GetGameName()` answers `fivem`, as in FiveM, so that resources that check it run
unchanged. `IsVimp()` answers `true` for those who want to tell the difference.

## 7. NUI

**Exists** (option 1 below, `docs/NUI.md`). A resource's `ui_page` shows in a transparent WebView2 window that
`vimp.exe nui` keeps over the game's window, isolated under `https://cfx-nui-<resource>/` with `nui://` URL
rewriting and HTTP Range requests (`206`). `SendNUIMessage` (table), `SendNuiMessage` (raw JSON string),
`RegisterNUICallback`, `RegisterNuiCallback`, `RegisterNuiCallbackType` (`__cfx_nui:<name>`), `SetNuiFocus`,
`SetNuiFocusKeepInput` (`WS_EX_NOACTIVATE` for cursor-only focus; key mappings and voice PTT active when keeping
input), `IsNuiFocused`, `IsNuiFocusKeepingInput`, `GetNuiCursorPosition`, `SetCursorLocation`,
`GetParentResourceName()`, and `invokeNative('openUrl', url)` work. Missing: DUI and `SendLoadingScreenMessage`.
With no page, callbacks that look like "ready" are still called once. In place of the `screenshot-basic` resource,
`TakeVimpScreenshot(options, cb)` gives a JPEG data URI of the game's frame without the pages on it
even before a page opens. See [Game frame capture](CLIENT-API.md#game-frame-capture) for the Lua, JS and C# calls.

**How it is in FiveM.** A Chromium (CEF) inside the game draws the pages of every resource over the picture.
`ui_page` declares the page, `SendNUIMessage` sends it a message, the page answers with
`fetch('https://resource/callback')`, and `SetNuiFocus` gives it the mouse and keyboard. DUI draws a page onto a
texture in the world.

**Possible. One has to be chosen.**

1. **WebView2** (the Edge browser, already installed on Windows 11) in a transparent window over the game. The
   fastest to build, and it does not add 200 MB. It does not work in exclusive fullscreen and cannot draw inside
   the world.
2. **Off-screen CEF** in a separate process, with the image composited by the `vimp.asi` overlay. The same as
   FiveM: it always works and allows DUI. About 200 MB and considerably more work.

The recommendation is option 1, to have HUDs, menus and inventories soon, with the internal interface designed so
it can switch to option 2. Either way these have to be provided: `nui://resource/file` and
`https://cfx-nui-resource/`, `GetParentResourceName()` in the page, callbacks through `fetch`, `SetNuiFocus`,
`SetNuiFocusKeepInput`, `IsNuiFocused` and `SendLoadingScreenMessage`.

**Not for now.** DUI and runtime textures.

## 8. Voice

**Exists.** The `Mumble*` functions keep what the script asks for (channel, targets, proximity) but there is no
audio. The pma-voice client and server run without errors on top of that.

**How it is in FiveM.** A Mumble client and server inside FiveM, the Opus codec, 3D audio through the game's sound
engine, and effects through "submixes" (radio, phone).

**Possible.** Our own voice with Opus over UDP behind the same functions is the right plan: resources only see the
functions, not the protocol. What it has to honour for pma-voice, saltychat or mumble-voip to work:

- Channels (`MumbleSetVoiceChannel`, `MumbleGetVoiceChannelFromServerId`, `MumbleDoesChannelExist`,
  `MumbleCreateChannel` on the server) and listens (`MumbleAddVoiceChannelListen`).
- Whisper targets (`MumbleSetVoiceTarget` 1 to 30, with players and channels).
- Proximity by distance (`MumbleSetTalkerProximity`, `MumbleSetAudioInputDistance`,
  `MumbleSetAudioOutputDistance`) and per-player volume.
- `MumbleIsPlayerTalking`, `NetworkIsPlayerTalking`, `MumbleIsConnected`, `MumbleSetActive`.
- Muting from the server (`MumbleSetPlayerMuted`).
- The `mumbleConnected` and `mumbleDisconnected` events.
- The convars `voice_useNativeAudio`, `voice_use3dAudio`, `voice_useSendingRangeOnly`.

**Needs research.** Submixes (`CreateAudioSubmix`, `SetAudioSubmixEffectRadioFx`): they are audio filters that have
to be written. Our own 3D audio, outside the game's engine.

**Not possible.** Connecting to an external Mumble server (`voice_externalAddress`), unless the real Mumble
protocol is implemented.

## 9. Entities and OneSync

**How it is in FiveM.** The game serialises each networked entity into nodes. With OneSync the server reads them,
knows where each entity is and whose it is, decides who sees what (a 424 m radius and "routing buckets"), and can
create and delete entities. All traffic and pedestrians are synced too, because they are the game's network
entities.

**Exists in VI:MP.** Players with position, gait, weapon, aiming and jumping, with a network identifier given by
the server and a distance filter. Cars are in progress.

**Possible and clear.**

- An entity registry on the server (players, cars, and whatever scripts create), each with a network identifier,
  owner, model, position and bucket. From it come: `entity:<id>` for state bags, the `Network*` identifier and
  owner functions, `GetAllPeds`, `GetAllVehicles`, `GetEntityCoords`/`Heading`/`Model`/`Type` on the server,
  `DoesEntityExist`, `DeleteEntity`, and the `entityCreated` and `entityRemoved` events.
  Done, with `GetEntityHealth`, `GetSelectedPedWeapon`, `GetVehiclePedIsIn` and `GetPedInVehicleSeat`. So are the reads of what the sync already shares: rotation, velocity and speed, ragdoll, cause and
  source of death, and a vehicle's engine and body health, doors, locks, tyres, siren and lights. Not offered, because
  no game sends them: armour, maximum health, livery, and colours as FiveM numbers them.
  Both sides support `GetVehicleNumberPlateText` and `SetVehicleNumberPlateText`. The client uses a local handle,
  the server uses the vehicle network id. A server assignment takes priority over owner changes.
  Vehicle mods (`SetVehicleMod`, `ToggleVehicleMod`...) are numbered per type and model in GTA V. GTA VI has items in
  slots instead, by hash: `GetVehicleTuning` and `SetVehicleTuningPart` and, on the server, `SetVehicleTuningParts`.
  `GetIsVehicleEngineRunning` neither: `kEngineOn` only says that the owner sits in a vehicle whose engine is not
  wrecked.
  Server resources can also enumerate the same ped and vehicle snapshots with
  `GetGamePool('CPed')` and `GetGamePool('CVehicle')`. This does not enumerate local game entities
  or provide client-side pool access.
- Routing buckets: separate worlds on the same server. One number per player and per entity, and one more filter
  where distance is filtered today.
- Creating entities from the server (server-side `CreateVehicle`, `CreatePed`, `CreateObject`): the server asks a
  nearby client to create it and registers it.
- Ownership change (`NetworkRequestControlOfEntity`).

**Partial forever, unless the game's netcode turns up.**

- Every synced fact is manual work: health, damage, ragdoll, animations, doors, lights, wheels, mods. FiveM
  receives it ready-made. VI:MP will have a subset that grows.
- **Traffic and pedestrians.** Each player has their own single-player world with its own population. They will
  not see the same cars or pedestrians. Options: turn the population off (an empty world except for players), or
  have one "host" player per area share theirs. The second is a large project.
- Entity lockdown mode and server population control depend on the above.

**Needs research.** The GTA VI executable ships without class names, but GTAVI-Classes publishes `netObject`,
`CNetGamePlayer`, `CNetworkPlayerMgr` and a pool of "synced entity wrappers" with their addresses. A short probe is
worth it, to see whether the game's netcode is alive. If it were, the ceiling of all this changes.

## 10. ACE permissions

**Done** (`server/src/ace.rs`), with the same rules as FiveM:

- `add_ace <principal> <object> allow|deny`, `remove_ace`, `add_principal <child> <parent>`, `remove_principal`,
  `test_ace`, `list_aces`, `list_principals`, in `server.cfg` and in the console.
- A permission on `a.b` covers `a.b.c`. A deny always wins. Everyone inherits from `builtin.everyone`.
- A player is `player.<id>` and `identifier.<each identifier>`. The console is `system.console` and can do
  everything under `command`. A resource is `resource.<name>`.
- `RegisterCommand(name, fn, restricted)`: if not restricted, `builtin.everyone` receives `command.<name>`. If it
  is, the player needs that permission.
- `IsPlayerAceAllowed`, `IsPrincipalAceAllowed`, `IsAceAllowed`, and `ExecuteCommand` from a resource runs as
  `resource.<name>`.

**Missing.** Real identifiers. Today a player is `vimp:<name>`, which anyone can type, so an
`add_principal identifier.vimp:Alex group.admin` protects nothing. See section 12.

## 11. txAdmin

**Does not exist. Not for now.**

txAdmin is two things: a Node program that launches and watches FXServer (reads its console, sends it commands,
queries `/info.json` and `/players.json`), and the `monitor` resource, with Lua and JS scripts and an in-game NUI
menu. To run it unchanged, VI:MP would have to imitate FXServer's command line, console and HTTP ports, and have
JavaScript, NUI, ACE and `playerConnecting`. It is the sum of nearly this whole document.

**Proposed path.** First, a small administration of our own on what already exists: console commands (`status`,
`clientkick`, `say`), RCON, and `/info.json`, `/players.json` and `/dynamic.json` in FiveM's format, which also
serve server lists and bots. Real txAdmin is evaluated once JavaScript and NUI exist.

## 12. What does not apply: Cfx.re services

- **Identifiers.** `license:`, `license2:`, `steam:`, `discord:`, `fivem:`, `xbl:` and `live:` are certified by the
  Cfx.re platform. VI:MP does not have them. ESX and QBCore store everything by `license:`. **Done:** `vimp.asi` makes a key
  per install and the server gives `license:<hash of the key>` (see "What is implemented"). It does not stop
  someone from making another identity, but it is stable and makes the frameworks work. `discord:` is done and
  checked by resources.vimp.app for players who link their account ([DISCORD.md](DISCORD.md)).
- The server licence key, the public server list, `cfx.re/join`, Tebex and the commerce functions.
- Game builds (`sv_enforceGameBuild`) and GTA V's DLCs.

## What is implemented

- `server/src/ace.rs`: full ACE, with its commands and functions. `add_ace` and `add_principal` lines in
  `server.cfg` are honoured.
- `server/src/prelude_compat.lua`: a second layer of the prelude, loaded on the server and in `vimp.asi`. It brings
  `CancelEvent`/`WasEventCanceled`, exports through the `__cfx_export_` event, manifest exports, resource metadata,
  raw state bags, `AddConvarChangeListener`, `GetRegisteredCommands`, `ClearTimeout`, identifiers by type, and the
  FiveM functions that do not apply (commerce, tokens) answering their neutral value.
- `tools/compat_report.py` and `docs/FIVEM-NATIVES.md`: the coverage count.
- `server/src/ident.rs`, `proto` and `client/vimp.cpp`: a per-install `license:` identifier. The key goes at the end
  of HELLO, so an older server or client keeps working.
- `third_party/cfxlua` and `third_party/mlua-sys`: the server's and the client's Lua is CfxLua, with native vectors.
- `server/src/http.rs`: `/info.json`, `/players.json` and `/dynamic.json` in FXServer's format, on the TCP port
  with the same number as the game's UDP port. It only publishes variables set with `sets`; those from `set` are
  left out, because they may hold secrets. It does not reveal player addresses.

Tested with `cargo test`, the pma-voice server with a bot joining radio 5, and the pma-voice client in
`scripts_test` with 0 script errors.

## Proposed order

1. `@resource/file` on the client (manifest as real Lua and hot stop of resources: done).
2. `playerConnecting` with deferrals: done (`docs/RESOURCES.md`).
3. The server's entity registry, network identifiers and routing buckets.
4. CfxLua with native vectors: done.
5. Native `oxmysql` and `PerformHttpRequest`.
6. NUI with WebView2: done (`docs/NUI.md`).
7. Emulated natives in batches: entity creation, blips, text and markers, controls.
8. JavaScript: done behind switches ([JAVASCRIPT.md](JAVASCRIPT.md)), server in Node (`vimp_js`) and client in V8
   (`VIMP_JS`). C#: done behind switches ([CSHARP.md](CSHARP.md)), server (`vimp_csharp`) and client (`VIMP_CSHARP`,
   `cs`), in .NET 10. Then txAdmin.

## Decisions taken

2026-12-10:

1. **NUI: WebView2 for now.** Technical debt noted: move to CEF as FiveM does, for resources that depend on CEF's
   details.
2. **Identity: a per-install `license:`.** Done. `vimp.asi` makes a key once (`%LOCALAPPDATA%\VIMP\license.key`)
   and says it in HELLO; the server publishes only its SHA-256 cut to 40 hex digits, as `license:` and `license2:`,
   and uses it in ACE (`identifier.license:<hash>`). It tells installs apart; it does not prove who somebody is.
3. **Population: a world with players only.** No shared traffic or pedestrians.
4. **JavaScript: a native `oxmysql`.** The plan is an `oxmysql` resource of our own, written in Rust, with the same
   exports (`query`, `single`, `scalar`, `insert`, `update`, `prepare`, `transaction` and their `_async` variants,
   plus `MySQL.*`). Done, on SQLite. Full Node, for server resources in JavaScript, came after: `vimp_js`.
5. **`GetGameName()` answers `fivem`.** Done, with `IsVimp()`.
6. **Lua: CfxLua.** Done, with native vectors; see section 1.

2026-12-11:

7. **The game's natives as they are.** GTA VI's names in CamelCase and GTA VI's arguments, with no GTA V or RedM
   aliases, at least for now; see "As in the game" in section 4. What the engine needs on top is done by
   `vimp.asi` underneath. The GTA V-named functions proposed above (`AddBlipForCoord`...) wait.

## Resource API parity checks (2026-12-19)

These are comparisons with the FiveM server and NUI implementation at
`7ed0acb05ce13a581b6b244ccddee724dfe4a9ea`, not claims that the GTA V game natives carry over.

| Resource scenario | FiveM reference and VI:MP finding | Acceptance check |
|---|---|---|
| A server resource lists replicated NPCs for its bot monitor. | [FiveM server pools and ped enumeration](https://github.com/citizenfx/fivem/blob/7ed0acb05ce13a581b6b244ccddee724dfe4a9ea/code/components/citizen-server-impl/src/state/ServerGameState_Scripting.cpp#L1151-L1235). VI:MP previously enumerated connections for peds. Server `GetAllPeds()` and `GetGamePool('CPed')` now read the same snapshot; neither sees ambient-only NPCs. | Load a resource, enumerate two players, an NPC and two cars, drop the NPC and a car, verify fresh results and no stale handles. Covered by `lua_resource_enumerates_live_server_game_pools`. |
| A delayed state-bag callback sees an entity that already left. | [FiveM server resolver](https://github.com/citizenfx/fivem/blob/7ed0acb05ce13a581b6b244ccddee724dfe4a9ea/code/components/citizen-server-impl/src/state/ServerGameState_Scripting.cpp#L2428-L2491) consults live registries. VI:MP's legacy `GetEntityFromStateBagName` and `GetPlayerFromStateBagName` still only parse the numeric suffix. Use VI:MP's explicit `GetEntityHandleFromStateBagName` for a live gameplay handle on the client, or the tracked network ID on the server; use `GetEntityStateBagNameFromHandle` for the reverse conversion. Neither changes `Entity(id).state`'s network-ID contract. | Check a live, removed and never-seen ID and wrong bag type on the server. On the client, verify an overlapping handle and network ID resolve to different objects, and an out-of-scope bag resolves to 0. |
| A garage UI needs an explicit layer relative to passive HUD resources. | [FiveM SetNuiZindex](https://github.com/citizenfx/fivem/blob/7ed0acb05ce13a581b6b244ccddee724dfe4a9ea/code/components/nui-resources/src/ResourceUIScripting.cpp#L445-L473) changes the invoking resource's frame ordering. VI:MP's Windows root page (`cli/src/nui.rs`) assigns its own layers; the shared Lua NUI API has no setter. **Separate client work:** keep drawing order distinct from keyboard focus. | Open two overlapping pages in both orders. Change the visual layer without stealing input, then close/restart the top resource. Repeat on each renderer that implements the feature. |
