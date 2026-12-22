# Client Reference (API, Natives, NUI, Voice, Console & `vimp.ini`)

Complete reference for client-side Lua scripting, GTA VI natives, NUI web pages, voice chat, the F8 developer console, and `vimp.ini` settings in `vimp.asi`.

Interactive searchable reference for all client APIs and 6,829 GTA VI game natives: **[vimp.app/natives](https://vimp.app/natives)**.
For server-side scripting, events, console commands, and `server.cfg`, see [SERVER-API.md](SERVER-API.md) and [NATIVES.md](NATIVES.md).

## Contents

- [Client scripting runtime & security sandbox](#client-scripting-runtime--security-sandbox)
- [Calling GTA VI game natives](#calling-gta-vi-game-natives)
- [Client Lua API](#client-lua-api)
- [Game frame capture](#game-frame-capture)
- [Native UI prompts (`UiPrompt*`)](#native-ui-prompts-uiprompt)
- [NUI resource web pages (WebView2)](#nui-resource-web-pages-webview2)
- [Voice chat (Mumble-compatible Opus)](#voice-chat-mumble-compatible-opus)
- [Input, key mappings & reserved keys](#input-key-mappings--reserved-keys)
- [Client events](#client-events)
- [Developer tools: F8 console, `resmon` & chat commands](#developer-tools-f8-console-resmon--chat-commands)
- [Client settings (`vimp.ini`)](#client-settings-vimpini)

---

## Client scripting runtime & security sandbox

Client scripts are downloaded from whichever server a player joins, so `vimp.asi` runs each resource in an isolated, sandboxed **CfxLua (Lua 5.4 + LuaGLM)** state:

- **Allowed standard libraries:** base, `coroutine`, `table`, `string`, `math`, `utf8`; `os` (`clock`, `date`, `time`, `difftime` only); `debug` (`traceback` only).
- **Blocked:** `io`, `package`, `require`, `dofile`, `loadfile`, `string.dump`, FFI, and binary Lua bytecode chunks (`load` enforces text mode `'t'`).
- **Path & name guards:** resource names must be 1–64 chars of `A-Z a-z 0-9 _ -` (no Windows device names); resource file paths must be relative `/`-separated with no `..`, `\`, or `:`.
- **Client KVP isolation:** `SetResourceKvp*` writes strictly inside the client data folder, separately for each server address and resource.
- **Opt-out switch:** setting `scripts=0` in `vimp.ini` disables downloading and running all server scripts.
- **Native call safety:** `Citizen.InvokeNative` only allows native IDs present in `client/natives_fivem.inc`; untyped (`any`) numeric arguments are truncated to 32 bits and rejected if they address committed process memory; strings are copied into a guarded 4 MB arena. A few natives whose parameters in the table are wrong and hang the game are refused with a Lua error, by name and through `InvokeNative` alike: `SetAmmoInClip` (`client/scripts.cpp`, `kRefusedNatives`).

All shared APIs from [SERVER-API.md](SERVER-API.md) (`CreateThread`, `Wait`, `SetTimeout`, `ClearTimeout`, `promise.new`, `Citizen.Await`, `AddEventHandler`, `RemoveEventHandler`, `RegisterNetEvent`, `TriggerEvent`, `exports`, `GlobalState`, `Player`, `Entity`, `AddStateBagChangeHandler`, `GetConvar*`, `AddConvarChangeListener`, `RegisterCommand`, `ExecuteCommand`, `LoadResourceFile`, `GetCurrentResourceName`, `IsDuplicityVersion`, `IsVimp`, `GetGameName`, `GetGameTimer`, `GetVimpServerTime`, `GetHashKey`/`joaat`, `vector2/3/4`/`quat`, `msgpack`, `json`) are also available on the client.

### Shared server clock

`GetVimpServerTime()` returns the server's clock in ms (see [SERVER-API.md](SERVER-API.md#resources--utilities-shared)),
or `nil` until the game has heard from the server. It is the clock `vimp.asi` stamps and draws every pose with, so a
script that schedules with it lines up with what the player sees of the others.

- **How it is estimated:** the game pings the server once a second. Of the last 8 answers it takes the one with the
  shortest round trip and assumes half of it was the way back. The error is at most half that round trip (the share
  of it the two directions do not split evenly), usually a few ms; it is re-estimated every second, so the two PCs'
  clocks drifting apart never builds up.
- **How it moves:** smoothly. A new estimate is reached at no more than 5 % faster or slower than real time, so the
  value never goes back; only an estimate more than 250 ms away (the first ones, a long pause) is taken at once.
- **Units:** an integer, ms since `vimp-server` started, the same number the server's `GetVimpServerTime()` gives.

```lua
RegisterNetEvent('race:start', function(at)  -- `at`: a GetVimpServerTime() of the server's
    while (GetVimpServerTime() or at) < at do Wait(0) end
    print('go!')
end)
```

---

## Calling GTA VI game natives

`vimp.asi` exposes **6,829** GTA VI natives (Xbox Series build `1.0.2.1`) via ViceHook:

```lua
local ped = PlayerPedId()
local pos = GetEntityCoords(ped, true, false) -- vector3 in meters
local heading = GetEntityHeading(ped)         -- radians, math.deg(heading) % 360 for degrees
print(('pos=(%.2f, %.2f, %.2f) h=%.2f'):format(pos.x, pos.y, pos.z, heading))
```

- **Exact GTA VI signatures:** Named natives are exposed in FiveM PascalCase (`GET_ENTITY_COORDS` → `GetEntityCoords`), unnamed natives as `N_0x<16-hex-id>(...)`. GTA VI argument counts and semantics are kept as-is (no fake GTA V aliases).
- **Entity handles:** GTA VI's 128-bit entity GUIDs are translated transparently to integer handles (`0` = invalid).
- **Vectors:** Pass either a `vector3(x, y, z)`, `{x, y, z}`, or three floats `x, y, z`.
- **64-bit model & item keys:** Pass `'0x'` + 16 hex digits (e.g. `'0x32EDCFD0174003E8'`) or a 64-bit integer.
  The generic hash parameter still treats integers from `-2147483648` to `4294967295` as legacy 32-bit hashes.
  Use the full hex string when the 64-bit key has the same Lua integer value as a signed 32-bit hash: `-1` sends
  `0x00000000ffffffff`, while `'0xffffffffffffffff'` sends all 64 bits.
- **Direct invocation & pointers:**
  - `Citizen.InvokeNative(hash, ...)`
  - Output pointer markers (up to 8 per call; written values are returned as extra Lua results):
    `Citizen.PointerValueInt()`, `Citizen.PointerValueIntInitialized(v)`, `Citizen.PointerValueFloat()`, `Citizen.PointerValueFloatInitialized(v)`, `Citizen.PointerValueVector()`, `Citizen.PointerValueEntity()`.
  - `Citizen.PointerValueEntity()` is for a native that writes an entity through a pointer (GTA VI writes a 16-byte reference there, which `PointerValueInt()` would cut to 4 bytes): the result is the entity's handle, `0` for none. Example: `local found, ped = GetEntityPlayerIsFreeAimingAt(PlayerId(), Citizen.PointerValueEntity())`.
  - Untyped return markers: `Citizen.ResultAsString()`, `Citizen.ResultAsInteger()`, `Citizen.ResultAsFloat()`, `Citizen.ResultAsVector()`, `Citizen.ResultAsLong()`, `Citizen.ReturnResultAnyway()`.

See [NATIVES.md](NATIVES.md) or browse all 6,829 entries interactively at **[vimp.app/natives](https://vimp.app/natives)**.

---

## Client Lua API

### Network events (client -> server)

| Function | Arguments & units | Notes |
|---|---|---|
| `TriggerServerEvent(name, ...)` | `name: string`, `...: any` | Reliable network event to server (must be registered with `RegisterNetEvent` on server). |
| `TriggerServerEventInternal(name, payload, len)` | `name`, `payload: string`, `len: integer` (**bytes**) | Pre-packed msgpack payload. |
| `TriggerLatentServerEvent(name, bps, ...)` | `name`, `bps: integer` (**bytes/sec**, `0` = 25,000), `...: any` | Rate-limited chunked upload for large payloads. |
| `TriggerLatentServerEventInternal(name, payload, len, bps)` | `name`, `payload`, `len` (**bytes**), `bps` (**bytes/sec**) | Pre-packed latent upload. |

### Players & state

| Function | Arguments & units | Returns | Notes |
|---|---|---|---|
| `PlayerId()` | — | `integer` | Local player index (`GET_PLAYER_INDEX`). Remote players use `1000 + serverId`. |
| `PlayerPedId()` | — | `entity` | Local player's ped handle. |
| `LocalPlayer.state` | — | state bag | Shorthand for `Player(-1).state`. `LocalPlayer.state:set(k, v, true)` replicates to server (only your own `player:<id>` bag is accepted; a key over 128 bytes, a value over 4096 bytes packed, or more than 10 writes a second (burst 20) is dropped by the server). |
| `GetActivePlayers()` | — | `integer[]` | Local player index + all remote players currently in scope (`vimp_range`, default 300 m). |
| `GetPlayerServerId(playerIdx)` | `playerIdx: integer` (`-1` or `PlayerId()` for self) | `integer` | Server ID of that player, or `0`. |
| `GetPlayerFromServerId(serverId)` | `serverId: integer` | `integer` | Client player index, or `-1` if unknown/out of scope. |
| `GetPlayerPed(playerIdx)` | `playerIdx: integer` | `entity` | Ped handle (`0` if remote player is out of scope). |
| `GetPlayerLanguage()` | — | `string \| nil` | Local launcher language at launch, including the language resolved by Automatic (e.g. `es` or `pt-BR`). A CLI launch without an explicit setting or an older launcher returns `nil`. Independent of the game's `GetCurrentLanguage()`. Older clients lack this function, so check it before calling. No remote lookup or network message. |
| `GetPlayerName(playerIdx)` | `playerIdx: integer` | `string \| nil` | Display name. |
| `NetworkIsPlayerActive(playerIdx)` / `NetworkIsPlayerConnected` | `playerIdx: integer` | `boolean` | True for `PlayerId()` or an active remote index. An unresolved lookup (`-1`) returns false; use `PlayerId()` to test yourself. |
| `NetworkIsSessionStarted()` | — | `boolean` | Always `true` once client scripts start. |
| `IsPlayerDead(playerIdx)` | `playerIdx: integer` | `boolean` | Checks local player death (`IsEntityDead(GetPlayerPed(p))` for remote peds). |
| `IsPauseMenuActive()` | — | `boolean` | **VI:MP wrapper:** detects Escape pause menu (GTA VI has no native for this). |
| `PressVimpPhoneButton()` | — | `boolean` | **VI:MP extension:** the game sees its phone button (the arrow up) pressed for 150 ms, so the player takes out the game's own phone (or puts it away: it toggles, as the button does). `false` when the client cannot (no module of the game reads the keyboard through VI:MP's filter). `SET_CONTROL_VALUE_NEXT_FRAME` with `INPUT_PHONE` does not do it. Check `IsPedRunningMobilePhoneTask` before and after. |
| `DisableControlAction(pad, control, disable)` | `control: 199 \| 200` | — | **VI:MP wrapper:** keeps Escape (and the pad's pause) from the game for this frame, so a resource's own pause menu opens instead. Other controls: nothing. |
| `ActivateFrontendMenu(menu, pause, component)` | `menu: hash` | — | **VI:MP wrapper:** opens GTA's settings screen for `FE_MENU_VERSION_LANDING_MENU` / `FE_MENU_VERSION_LANDING_KEYMAPPING_MENU`, and GTA's pause menu for any other menu. Game build 1.0.2.1 only. |

### VI:MP game helpers (GTA VI wrappers & extensions)

| Function | Arguments & units | Returns | Notes |
|---|---|---|---|
| `CreateVehicle(model, x, y, z [, heading [, plate]])` | `model: int\|string` (**64-bit model key**), coords (**meters**, or `vector3`), `heading` (**degrees**, default `0`) | `entity` (`0` on fail) | **Must be called inside a thread** — yields until GTA VI finishes async vehicle creation. An optional plate string goes after the heading, including in the vector form. The FiveM networking boolean is still ignored. Invalid text returns 0 before creation. If the plate visual is late, waits up to about three more seconds. A model without a usable plate still returns its handle. Check with the getter. Stopping the resource cancels requests that have not returned a handle. Abandoned ready results expire after 30 s. A returned vehicle is managed by the caller as before. |
| `GetVehicleNumberPlateText(vehicle)` | local vehicle handle | `string` or `nil` | Reads the rendered vehicle's text without padding. Unavailable for invalid handles, a missing plate or unsupported builds. |
| `SetVehicleNumberPlateText(vehicle, text)` | local vehicle handle, 1–8 ASCII letters, digits or internal spaces | `boolean` | Uppercases letters. True after local readback. For a shared vehicle only its network owner can propose a change, and a server assignment takes priority. |
| `GetVehicleSignText(vehicle)` | local vehicle handle | `string` or `nil` | The number on a police car, the game's own cars included. `nil` without one, or on an unsupported build. |
| `SetVehicleSignText(vehicle, text)` | local vehicle handle, 1–3 letters, digits or `-` | `boolean` | Puts it on the roof, the sides and the plate (the plate starts with it and keeps its own ending). The game draws it once, with the first livery that shows it: call this first, then fit the livery (such as `0x7D06B144` on `lowline`) at least 400 ms later. Another text shows on a new vehicle. Works on any vehicle, another player's too, and only in this game: send the text to each client with an event. Up to 150 texts at once. |
| `CreatePed(pedType, model, x, y, z [, heading, isNetwork, scriptHost])` | `model: int\|string` (**64-bit model key**, or a name such as `'player_story000_01'`), coords (**meters**, or `vector3`), `heading` (**radians**, default `0`) | `entity` (`0` on fail) | **Must be called inside a thread**, as `CreateVehicle`. Local to this game: the other players do not see the ped (`isNetwork`, `scriptHost` and `pedType` are ignored). At most **32** a resource and 64 in all. Deleted when the resource stops or the player leaves. See [Peds](#peds). |
| `TaskPlayAnim(ped, dict, name, blendIn, blendOut, duration, ...)` | a ped `CreatePed` made, `dict`, `name: string\|hash`, `duration` (**ms**, `-1`: until stopped) | `ok: bool, reason?: string` | Whole body, with the game's `PLAY_ENTITY_SCRIPTED_ANIM`. Load the dictionary first (`RequestAnimDict`, `HasAnimDictLoaded`). Blends, flag, rate and locks are not used. See [Peds](#peds). |
| `GetEntityPlayerIsFreeAimingAt(player)` | `player: PlayerId()` | `aiming: bool, entity` | Who or what the player aims at, as FiveM gives it: the same handle `CreatePed` returned. The pointer (`Citizen.PointerValueEntity()`) may still be passed as the second argument. |
| `CreateObject(model, x, y, z [, isNetwork, netMissionEntity, dynamic])`, `CreateObjectNoOffset` | `model: int\|string` (**64-bit model key**, or a name such as `'prop_bench_01a'`), coords (**meters**, or `vector3`), `dynamic` (default `false`: frozen) | `entity` (`0` on fail) | **Must be called inside a thread**, as `CreateVehicle`. With `isNetwork` `true` the other players see it too, solid and where it is as it moves, until it is deleted or this player leaves; without it, it is in this game only. Attached to a player, a person or a vehicle (`AttachEntityToEntity`), it is attached there in the other games too. At most 64 shared a player. `GetModelKey(name)` gives a name's key. Map files: docs/MAPS.md. |
| `GiveWeaponToPed(ped, weapon [, ammo])` | `ped` (must be `PlayerPedId()`), `weapon` (`'WEAPONSPEC_...'` name or joaat hash), `ammo` (default `120`) | `ok: bool, reason?: string` | Adds a GTA VI inventory weapon item. |
| `CreateWorldMarker(type, x, y, z [, rotx, roty, rotz, scalex, scaley, scalez, colour, alpha])` | `type: int\|string` (marker type hash or name; `0x0C5B4035` is the race chevron), coords (meters), rotations (**degrees**, default `0`), scales (`0.01..500`, default `1`), `colour: string\|int` (game colour name such as `'COLOR_RED'`, or its hash; default `COLOR_RED`), `alpha` (`0..255`, default `255`) | `handle: integer \| false, reason?: string` | **VI:MP extension:** the game's own world marker, drawn until `DeleteWorldMarker` or the resource stops (also on rejoin and disconnect). Reasons: `unsupported`, `not ready`, `bad argument`, `too many` (32 per resource, 48 in all; the game allows 64 shared with its races), `refused`. A marker cannot be moved: delete it and make a new one. Wraps unnamed native `0x3EE3A8EDB00C611A`; the object layout is from another mod's comment and not yet confirmed. |
| `DeleteWorldMarker(handle)` | `handle` from `CreateWorldMarker` | `boolean` | **VI:MP extension:** removes one of this resource's markers (`0xAD5DE3C4D6CD6A2C`). |
| `SetPlayerModel(player, model)` | `player`, `model` (**64-bit hex key** `'0x...'` or int) | `started: boolean` | **On foot only.** Spawns target ped and transfers control over several frames. Poll with `GetPlayerModelChangeState()`. |
| `GetPlayerModelChangeState()` | — | `integer` | **VI:MP extension:** `0` idle, `1` in progress, `2` done, `-1` failed (check `vimp.log`). |
| `SetPlayerOutfitPiece(hash, variant?, remove?)` | nonzero uint32 item, uint32 variant (default 0), boolean remove (default false) | `ok, reason?` | Local player only. Loads one piece and puts it on; the rest of the outfit is left alone. On by default; a player turns it off with `outfit_edit=0` or `outfit_piece=0` in vimp.ini (it also needs `outfit_sync` and `outfit_body`, on by default): then `disabled`. True means accepted. Check GetPlayerOutfit after streaming. A second request can return busy. Removal requires one worn match by hash. Also takes the pieces of a person's model the game's catalog does not list (the beards, heads and eyes NPCs wear), and catalog items with no slot of their own (the barber's beards, the makeup) on a body whose catalog has them. `unknown item` means the game has no such piece for this body: the catalog's beards and makeup have none on an NPC model's body. |
| `SetPlayerOutfitItem(hash, variant?)` | unsigned 32-bit integers, variant defaults to zero | `ok: bool, reason?: string` | On by default with outfit sync and body support; `outfit_edit=0` in the client's vimp.ini turns it off. Replaces one occupied non-body slot inferred from the item. Captures the current body and keeps unrelated item variants. True means the game accepted a build request. Check the appearance after streaming. Wait at least 1.5 seconds between requests. |
| `SetPlayerOutfit(items, variants?)` | `items: (int\|string)[]` (max **64** MetaPed item hashes), `variants: int[]` (the style of each item, at the same place) | `ok: bool, reason?: string` | **VI:MP extension:** dresses local ped in GTA VI MetaPed items (unlisted items come off; without `variants` each in its plain style) and syncs to others within 1–2 s. Items the outfit leaves off (beards, heads and eyes outside the catalog; catalog beards and makeup, which have no slot) go on one by one about 2 s later, on the player and on the copies the others see, when the game has the piece for that body. |
| `GetPlayerOutfit()` | — | `{hash, variant, category}[]` | **VI:MP extension:** last read MetaPed items worn by local ped (updated 1 Hz). |
| `GetSharedNpcs()` | — | table keyed by network ID | Lua. Local ped handles for shared NPCs in scope, including remote copies. Iterate with `pairs`. Handles can change. |
| `GetSharedNpcOutfit(netId)` | nonzero uint16 | `{hash, variant, category}[]` or `nil, reason` | Lua. Reads the current outfit on the client that owns the NPC. Other clients get `not owner`. An empty or unreadable capture returns `capture failed`. |
| `RemoveSharedNpcOutfitPiece(netId, hash, variant, category)` | nonzero uint16 ID, three uint32 values from the read (only variant can be zero) | `ok, reason?` | Lua. On the owning client, requests removal only if the hash and category are unique and the variant still matches. A changed or ambiguous item returns `garment changed`. Success means the request was issued. Read again after streaming to confirm. |
| `SetPedBodyShape(ped, controls)` | any ped, `{ ['334633c1'] = 0.4, ... }` or `{ neck_fat = 0.4 }` (ids as 1 to 8 hex digits, or numbers, or names; at most **256**) | `ok: bool, reason?: string` | **VI:MP extension**, see [Body shape](#body-shape). |
| `GetPedBodyShape(ped)` | any ped | `{ [id] = offset }` or `nil` | The offsets on the ped now; not those of controls it lacks or the game took back. |
| `GetPedBodyControls(ped)` | any ped | `{ { id, value }, ... }` or `nil, reason` | The body controls this ped has, with its **own** values (without our offsets). |
| `SetPedBodyScale(ped, scale)` | any ped, `1.0` = its own size | `ok: bool, reason?: string` | **VI:MP extension**, see [Body shape](#body-shape). |
| `ResetPedBody(ped)` | any ped | `ok: bool, reason?: string` | Shape and size back to the ped's own. |
| `DeleteEntity(e)` / `DeleteVehicle` / `DeletePed` / `DeleteObject` | `e: entity` | — | Marks entity as mission entity and deletes it by value. An entity that is gone already: nothing. |
| `GetEntityModel(e)` | `e: entity` | `integer` (**64-bit key**) | Returns full 64-bit GTA VI model key (also preserved by `Citizen.InvokeNative`). |
| `GetEntityModelNameHash(e)` | `e: entity` | `integer` (joaat, 32 bits) or `nil` | The joaat of the model's **name**, which the game keeps beside the 64-bit key (e.g. `GetHashKey('dinghy')`). Lets a script match a 64-bit key with a model name list. Read-only. |
| `GetLoadedVehicleModels()` | — | `{ { key, nameHash, count }, ... }` | Every vehicle model in the game's vehicle pool now, once each: 64-bit `key`, name joaat `nameHash`, `count` vehicles using it. Read-only. |
| `GetGroundZFor_3dCoord(x, y, z)` / `GetGroundZFor3dCoord` | `x, y, z` (**meters**, or `vector3`; `z` default `1000.0`) | `found: bool, groundZ: number` (**meters**) | Probes ground elevation below `(x, y, z)`. |
| `GetVehiclePedIsIn(ped [, last])` | `ped: entity`, `last?: boolean` | `entity` (`0` if none) | Current vehicle or local player's last vehicle. |
| `GetVehicleDeformationData(vehicle)` | Vehicle handle | Binary Lua string or `nil, reason` | Capture the current body shape in [VDF1](PROTOCOL.md#vehicle-deformation). |
| `SetVehicleDeformationData(vehicle, data)` | Vehicle handle, binary string from the getter | `true` or `false, reason` | Restore the shape on a local vehicle or one this client controls. See [Vehicle deformation](#vehicle-deformation). |
| `VimpBuildingDoor(entity [, mode [, expectedDoorId [, ratio]]])` | `entity: entity`, `mode?: 'read' \| 'unlock' \| 'lock' \| 'clear' \| 'move'` (default `'read'`), `expectedDoorId?: integer` (64-bit door ID filter, `0` = any), `ratio?: number` (target open ratio for `'move'`, default `0.0`) | `doorId: integer, locked: boolean, openRatio: number` (or nothing if entity is not a building door) | **VI:MP extension:** inspects or controls a GTA VI building door purely via game natives (`GetDoorFromEntity`, `RequestSetDoorFlags`, `ClearDoorFlagsRequest`, `IsLockedDoor`, `GetDoorOpenRatio`, `SetDoorOpenRatio`, `CloseDoor`). Local to this client. |
| `TakeVimpScreenshot([options,] cb)` | Maximum width, JPEG quality and callback | Integer request ID | [Game frame capture](#game-frame-capture) in Lua, JavaScript and C#. |

### Game frame capture

Use `TakeVimpScreenshot` in a **client resource** for a phone camera, an ID photo or a vehicle listing.
It reads the game's Direct3D 12 back buffer before VI:MP draws resource pages and their cursor.
It works without a `ui_page`, WebView2 or a browser extension. The game HUD and anything already rendered
into the buffer can appear in the picture. The client never falls back to copying the desktop.

| Runtime | Call | Immediate return |
|---|---|---|
| Lua | `TakeVimpScreenshot([options,] callback)` | `integer` |
| [Client JavaScript](JAVASCRIPT.md#client-javascript-v8-in-the-game) | `TakeVimpScreenshot([options,] callback)` | `number` |
| [Client C#](CSHARP.md#client-c) | `CitizenFX.Core.Native.API.TakeVimpScreenshot(Action<string, string> callback, int width = 1280, double quality = 0.92)` | `uint` |

Use a Lua table or a JS object for `options`. Pass the callback alone to use both defaults.
C# accepts the callback first and requires a non-null delegate. These calls belong in the resource's client
scripts. They are unavailable in browser pages and server scripts.

| Parameter | Meaning |
|---|---|
| `width` | Maximum width in pixels, default `1280`. Use a positive integer. The client limits the requested width to 64–3840, preserves aspect ratio and never enlarges the frame. Zero or negative values use the default. |
| `quality` | JPEG quality, a number greater than 0 and at most 1. The default and fallback for out-of-range values is `0.92`. |
| `callback(data, error)` | Called once on the resource's script thread while it is running. On success, `data` is a string starting with `data:image/jpeg;base64,` and `error` is empty (`nil` in Lua, `null` in JS and C#). On failure, `data` is `nil` or `null` and `error` is a descriptive string. |

The return value identifies the request. A positive ID means a result is pending, including possible errors.
Zero means rejection and the callback still receives an error. The client accepts up to eight outstanding
requests across all resources and processes one image at a time. Ask for the next shot from the callback
when taking several. Stopping or restarting the resource discards outstanding callbacks and their images.

**Lua** — take a photo on the client's `photo` command.

```lua
RegisterCommand('photo', function()
    local id = TakeVimpScreenshot({ width = 960, quality = 0.85 }, function(data, err)
        if not data then print(err) return end
        print(('Photo ready (%d characters)'):format(#data))
    end)
    print('Photo request ' .. id)
end, false)
```

**JavaScript** — use the same command in a V8 client script.

```js
RegisterCommand('photo', () => {
    const id = TakeVimpScreenshot({ width: 960, quality: 0.85 }, (data, error) => {
        if (error) return console.log(error);
        console.log(`Photo ready (${data.length} characters)`);
    });
    console.log(`Photo request ${id}`);
}, false);
```

**C#** — compile against the updated client assembly and enable C# only for a trusted server.

```csharp
using CitizenFX.Core;
using CitizenFX.Core.Native;

public class CameraResource : BaseScript
{
    [Command("photo")]
    private void Photo()
    {
        uint id = API.TakeVimpScreenshot((data, error) =>
        {
            if (error != null) { Debug.WriteLine(error); return; }
            Debug.WriteLine($"Photo ready ({data.Length} characters)");
        }, width: 960, quality: 0.85);
        Debug.WriteLine($"Photo request {id}");
    }
}
```

The first request can initialize the shared graphics hooks. At a subsequent Present the client submits a
GPU copy. A worker waits for the fence, reads and scales the pixels and encodes the JPEG. The callback
runs on a script tick. A request still unfinished after five seconds gets a timeout on the next tick.
Other errors include a full queue, unavailable hooks (including overlay fallback), unsupported formats,
detected HDR10, a readback over 256 MiB or an encoding failure. A color space selected before the hooks
were installed may go undetected. Check colors on the target display.

The API keeps the image local. A resource controls what happens to it next. Tell players before sharing
photos and avoid logging the data URI. For more details see [Security](SECURITY.md#mod-loading-into-the-game).

### Vehicle deformation

VI:MP synchronizes dents on shared vehicles automatically. No resource needs to poll the getter or relay
updates. While the server retains the vehicle, a returning player gets its latest accepted shape when
the vehicle comes into scope. The usual [vehicle retention rules](PROTOCOL.md#vehicle-deformation) apply.

Use the two client functions above when a garage must keep the shape across a server restart or vehicle
deletion. Capture it before removing the vehicle, store the bytes under the garage's persistent vehicle ID
and apply them once to the replacement vehicle after it loads. A vehicle created locally can receive its
shape before it gets a network ID. For a shared vehicle check `NetworkHasControlOfEntity` first. A successful
setter reports local application. Network delivery happens separately.

The string can contain zero bytes. Keep it intact or encode it reversibly for text-only storage. Check the
player's authority over the stored vehicle on the server. Use the same game build and 64-bit model key
when restoring. The client also checks that the target has matching point groups. The shape only describes
body geometry. Save health, broken parts and other vehicle state separately. The game can move individual
points as physics settles, so a later capture may differ from the original.

A successful capture with no deformation points is a 24-byte VDF1 record. Applying that record restores
the model's rest geometry. A failed capture returns `nil`. Keep the previous save when that happens.

### Peds

`CreatePed` makes a person who stands where they are put: a shop's clerk. The ped is on this client only, so every player
near the shop has a clerk of their own, and what it does has to come from the server if all should see the same.

```lua
CreateThread(function()
    local clerk = CreatePed(4, '0x...', 25.7, -1347.3, 29.5, math.rad(270.0))  -- the key of a ped model
    if clerk == 0 then return end
    SetBlockingOfNonTemporaryEvents(clerk, true)  -- does not run from what happens around it
    SetEntityInvincible(clerk, true)

    local scared = false
    while DoesEntityExist(clerk) do
        local aiming, at = GetEntityPlayerIsFreeAimingAt(PlayerId())
        local threatened = aiming and at == clerk
        if threatened and not scared then TaskHandsUp(clerk, -1, PlayerPedId(), -1, 0)
        elseif scared and not threatened then ClearPedTasks(clerk) end
        scared = threatened
        Wait(200)
    end
end)
```

- Deleted with `DeletePed`, and by itself when the resource stops or the player leaves. Make it when the player is near
  and delete it when they are far: a place the resource has taken counts until the ped is deleted, dead or not.
- The game's own natives work on it under their names: `SetEntityCoords`, `FreezeEntityPosition`, `SetEntityInvincible`,
  `TaskHandsUp`, `TaskCower(ped, ms)`, `ClearPedTasks`, `IsPlayerFreeAimingAtEntity(player, ped)`. A task for a ped the
  game keeps simplified (far away) is left out, since it would close the game; give it again when the player is near.
- `TaskPlayAnim` with `-1` lasts until `ClearPedTasks` or `StopAnimTask(ped, dict, name, blend)`: a clip made to loop
  goes on, another one holds its last frame. FiveM's flags (loop, upper body, hold) have no known counterpart here.

### Zones (colshapes)

`CreateColshapeSphere` and the other `...Colshape...` functions, `GetEntitiesInRadius`, and the events
`onColshapeEnter` and `onColshapeExit` are the server's, with the entities this game knows: see
[Zones in SERVER-API.md](SERVER-API.md#zones-colshapes-shared).

### Body shape

`SetPedBodyShape` and `SetPedBodyScale` change the body of any ped this client has: the player's own or another
player's copy. Only this client sees it, so a server sends each player's values to the others, and every client sets them.

```lua
local function wear(ped, shape, scale)
    if not SetPedBodyShape then return end -- a client older than these functions
    SetPedBodyShape(ped, shape)            -- { ['334633c1'] = 0.4 }: the neck 0.4 above this ped's own value
    SetPedBodyScale(ped, scale)            -- 1.04: 4 % taller than it is
end
```

- A control is named by its id (`'334633c1'`, or the number) or by a name: `SetPedBodyShape(ped, { neck_fat = 0.4, biceps = -0.2 })`.
  Most names stand for two controls the game keeps on either side of the ped's own value: a positive value goes to
  the "more" one and a negative one to the "less" one. `GetPedBodyControls` gives `name` (and `less = true` for the
  "less" side) for the controls that have one. Names: `chest_fat`, `chest_muscle`, `breast_size`, `breast_height`, `breast_spacing`, `breast_round`, `cleavage`, `chest_height`, `belly_fat`, `belly_muscle`, `belly_round`, `love_handles`, `love_handles_muscle`, `hip_fat`, `hip_muscle`, `hip_width`, `hip_height`, `butt_fat`, `butt_muscle`, `butt_size`, `thigh_fat`, `thigh_muscle`, `calf_fat`, `calf_muscle`, `shoulder_fat`, `shoulder_muscle`, `upper_arm_fat`, `upper_arm_muscle`, `biceps`, `triceps`, `forearm_fat`, `forearm_muscle`, `back_fat`, `back_muscle`, `neck_fat`, `neck_muscle`.
- A value is an **offset on the ped's own value**; the result stays within -0.5 and 1.5. Which controls exist depends
  on the model: ask `GetPedBodyControls`. One the ped lacks is skipped, and gets its offset if it comes later.
- `SetPedBodyShape` replaces the whole set held on the ped; what is no longer in it goes back. `{}` gives everything back.
- The size stays between 0.942 and 1.15 of a full-sized body. 0.942 is Lucia's own, so she cannot be made smaller.
- The values are held each frame. A control the game's animation keeps moving (more than 45 times in 3 s) is left to the
  game until another value is asked for.
- They are let go when the ped is gone, and go back when the resource that set them last stops or the player leaves
  the server. A new ped (`SetPlayerModel`, a player who comes back into range) needs them again.
- The size of the head and the game's age control are not offered: they are missing from `GetPedBodyControls` and skipped.
- Reasons: `no ped`, `not ready` (the ped's body is not there yet: try again), `none of the controls is on this ped`,
  `bad value`, `bad control id`, `too many controls`, `too many peds` (128 held at once), `unsupported` (not the game
  build VI:MP knows: nothing is read or written).

### Map blips (client Lua)

Start with a handle from `BlipAddForCoords`, `BlipAddForEntity` or `BlipAddForStyle` in this
resource. Set the sprite and modifiers first. These extensions are local to the current client.
Check for each function if the resource also runs on earlier clients.

- `SetBlipCustomName(handle, text)` supplies a literal UTF-8 name for map selection and the legend.
  The game decides whether a given style can be selected. A name alone does not insert a row.
- `SetBlipDescription(handle, text[, icon])` adds a detail line to the pause-map cursor caption.
  Supply a selectable blip with a display name. The optional icon is `"none"` (default) or `"cash"`.
  The description follows the name's text limits. An empty string clears it. The list still uses
  the original single-line name. Removing the blip or stopping its resource releases the detail.
- `SetBlipIconScale(handle, factor)` scales the sprite on this blip. `1.0` restores its native size.
  Repeating a value does not compound it. This is separate from the game's area scale.
- `SetBlipInLegend(handle, visible)` requests an entry in the pause map's Personal list when
  enabled and adds the key needed to draw and select the marker there. Pass `false` to undo this resource's
  registration without deleting the blip. Existing game entries and the original style remain.
  The game decides the order and can still show the blip under other filters.

Each call returns `true` when accepted, or `false, reason`. The game can defer changes.
Call once after setup. The client reapplies scale and legend options for up to six ticks after
a change to allow for deferred sprites. Remove your blips as usual when stopping the resource.

| Reason | Meaning |
|---|---|
| `invalid_handle` | Expected a positive integer in the signed 32-bit range. |
| `invalid_text` | Use 1–64 bytes of UTF-8. Empty or space-only text, control characters, line and paragraph separators, double quotes and tildes are rejected. |
| `unsupported` | The build or function checks failed, or a previous game call faulted. |
| `blip_missing` | No script blip was found for this handle. |
| `not_owned` | The handle was not created by this Lua resource. |
| `invalid_scale` | Expected a finite number from 0.1 to 4.0 inclusive. |
| `invalid_sprite` | The game's sprite has no usable dimensions. |
| `invalid_visibility` | Expected a boolean. |
| `invalid_highlight` | Pass a boolean for the tab highlight. |
| `invalid_icon` | Expected a tab picture key or native UI asset name, or a supported description icon for a blip. |
| `not_tab` | Only custom top-level categories have a sidebar icon and highlight. |
| `map_unavailable` | The map registry is not ready. |
| `invalid_styles` | The game's style list is unavailable. |
| `registration_failed`, `removal_failed` | The requested list change could not be verified. |
| `game_fault` | A game call faulted. Further requests are disabled for the session. |

### Pause-map categories (client Lua)

Each call returns `true` when the local registry accepts the change, or `false, reason`. The map takes a snapshot when it opens. Close and reopen
it to see edits. Register the layout once per resource, then assign blips as you create them.

- `CreateMapCategory(id, label[, icon])` appends a tab. Omit the icon for the default book.
- `SetMapCategoryIcon(id, icon)` replaces the sidebar icon on a custom tab. Use zero to restore the
  default book. Both functions accept a short stock picture key, a full 64-bit UI picture key
  (Lua integer or hexadecimal string prefixed with `0x`), or a native UI asset name such as
  `filter_opportunities` (up to 128 ASCII letters, digits and underscores, no leading digit).
  Signed 32-bit integers are short keys. Use a full hex string to disambiguate them.
  On game build 1.0.2.1, the sidebar also displays `app_icon_police_scanner`
  (`0x9F9F2856EB95939E`), a UI image outside the stock filters.
  The game must have the image available. Unknown names, world sprites and incompatible images
  may leave the icon blank even when the call succeeds.
- `SetMapCategoryHighlighted(id, boolean)` requests the native highlighted or plain tab appearance.
  This is independent of focus and does not change the icon or the visibility of Story.
- `SetMapCategoryIconColor(id, rgbOrNil)` sets the icon tint for a tab created by this resource.
- `SetMapCategoryHighlightColor(id, rgbOrNil)` sets the highlight tint for that tab. Enable the highlight
  separately with `SetMapCategoryHighlighted`. Both color setters accept an integer `0xRRGGBB` (including
  `0x000000` for black) or an explicit `nil` to restore the respective game default. Invalid values return
  `false, "invalid_color"`. Built-in tabs and groups do not accept color overrides.
  If the optional native color integration could not start, these setters return
  `false, "color_unavailable"`. Reopen the map to apply the changes. Two tabs
  may share an icon and use different tints. The game still supplies opacity
  and the selection background.
- `CreateMapGroup(tabId, id, label)` adds a selectable group to a custom tab. The tab includes its visible
  groups' blips. Focusing a group previews its blips. Groups cannot contain other groups.
- `AddMapHeading(parentId, label)` inserts a section heading in a custom tab or group. Rows follow insertion
  order. Empty tabs, groups and sections are skipped.
- `SetBlipMapGroup(handle, parentId)` moves a blip to one custom tab or group. Pass `nil` explicitly to
  unassign it. Each blip can have one custom parent. The Personal list and minimap are independent.
- `SetMapCategoryVisible(id, boolean)` shows or hides a custom tab or group. For the built-in IDs
  `personal`, `story`, `robberies`, `activities`, `vehicles`, `weapons`, `clothing` and `food`, `true` clears
  only your resource's hide request. Keep at least one populated tab visible.
- `RemoveMapCategory(id)` removes a custom tab or group and its contents. The blips themselves remain.
  Stopping the resource releases its categories and hide requests.

Custom IDs are case-sensitive and unique within the resource. Use 1–48 ASCII letters, digits, dots,
underscores or hyphens. Built-in IDs are reserved. Labels follow the blip text rules above. Across all
resources, up to 128 custom categories can exist, of which at most 7 can be tabs. Each tab or group holds
up to 128 rows, including headings. The client reserves up to 1,024 distinct category and heading labels per session.

| Reason | Meaning |
|---|---|
| `invalid_id`, `duplicate_id` | The ID is reserved, malformed or already in use in this resource. |
| `unknown_parent`, `unknown_category` | The requested parent or category does not exist in this resource. |
| `invalid_parent` | The assignment needs a nonempty ID or an explicit nil. |
| `invalid_label` | The label is invalid or the client could not allocate a text key. |
| `group_depth` | Only a tab can contain a group. |
| `category_limit`, `tab_limit`, `row_limit` | The category, tab or row budget is full. |
| `map_storage` | The client could not store the change. |

The client resolves these 32-bit keys even when freeroam or story progress omits the corresponding GTA tab.
Hiding a tab also leaves its icon available for custom tabs.

| Tab | Picture key | Tab | Picture key |
|---|---|---|---|
| Personal | `0xA273BAB9` | Vehicles | `0x429DEDB6` |
| Story | `0x0968CE4A` | Weapons | `0xBBC532C0` |
| Robberies | `0xEF408E04` | Clothing | `0xEC66FD5B` |
| Activities | `0xD8EFC63C` | Food | `0xBA160184` |

### Network ids and entity lists

An entity's handle is this game's own number: another player's game has another one for the same car. Its **network id** is
the same in every game and on the server, so that is what goes in an event. In Lua, JavaScript and C#:

```lua
-- client
TriggerServerEvent('garage:lock', NetworkGetNetworkIdFromEntity(car))

-- server
RegisterNetEvent('garage:lock', function(net)
    local car = NetworkGetEntityFromNetworkId(net)
    if GetEntityType(car) ~= 2 then return end
    print(GetPlayerName(source) .. ' locks vehicle ' .. car)
end)
```

| Function | Arguments & units | Returns | Notes |
|---|---|---|---|
| `NetworkGetNetworkIdFromEntity(entity)`, `VehToNet`, `PedToNet`, `ObjToNet` | `entity` | `integer` | `0` when VI:MP does not share the entity. A player's ped has its player's server id. |
| `NetworkGetEntityFromNetworkId(net)`, `NetToVeh`, `NetToPed`, `NetToObj`, `NetToEnt` | `net: integer` | `entity` | `0` when this game does not have it: out of range, not made yet, or no such id. |
| `NetworkDoesNetworkIdExist(net)`, `NetworkDoesEntityExistWithNetworkId(net)` | `net: integer` | `boolean` | Whether this game has the entity now. |
| `NetworkGetEntityIsNetworked(entity)` | `entity` | `boolean` | Whether it has a network id. |
| `NetworkGetEntityOwner(entity)` | `entity` | `integer` (player index) | Whose game moves it: give it to `GetPlayerServerId`. This player for what is only in this game, `-1` when the server keeps it or there is no such entity. |
| `NetworkHasControlOfEntity(entity)`, `NetworkHasControlOfNetworkId(net)` | `entity` or `net` | `boolean` | Whether this game moves it. Also `true` for what is only in this game. |
| `NetworkRequestControlOfEntity(entity)`, `NetworkRequestControlOfNetworkId(net)` | `entity` or `net` | `boolean` | `true` when it is ours already. Else `false`, and for a vehicle no one drives within 10 m the server is asked for it (once a second at most): look at `NetworkHasControlOfEntity` in the next frames. The server may say no, and players and NPCs are never handed over this way, so give up after a while. |
| `GetGamePool(name)` | `'CPed'`, `'CVehicle'` or `'CObject'` | `entity[]` | Everything of that kind in this game now, shared or not: people (players and this player too), vehicles, objects. `'CPickup'`, `'CNetObject'` and any other name give an empty list. |
| `FindFirstPed()`, `FindFirstVehicle()`, `FindFirstObject()`, `FindFirstPickup()` | — | `find, entity` | The same lists, one entity at a time. `entity` is `0` when the list is empty. |
| `FindNextPed(find)`, `...Vehicle`, `...Object`, `...Pickup` | `find: integer` | `found: boolean, entity` | |
| `EndFindPed(find)`, `...Vehicle`, `...Object`, `...Pickup` | `find: integer` | — | A resource has 32 open at most: the oldest one ends. |

- Shared entities are the players, the vehicles someone drives or drove, and the traffic, parked cars and NPCs that VI:MP
  shares. A vehicle from `CreateVehicle` has no id until someone drives it. Objects never have one.
- Plates use the same network id as the car. When the vehicle is first shared, the owner reports its current plate,
  including a plate set before driving. A local write does not confirm server acceptance. An older server keeps the
  change local. The visual adapter currently checks game build 1.0.2.1 and the engine entry points before use.
  See [server assignments](SERVER-API.md) and [engine checks](ENGINE-ADDRESSES.md).
- The lists are read once for each frame and kept for every resource. Reading one is cheap, going through it 60 times a
  second is not: ask when it is needed, or a few times a second.
- The nearest come first (those attached to another entity last). The game has a fixed number of references for entities
  and closes when they run out, so a part is left to it: in a crowded place `GetGamePool('CObject')` leaves out the
  farthest objects. To look for one model, `DoesObjectOfTypeExistAtCoords` needs no reference.
- On a game build other than 1.0.2.1 `GetGamePool` gives only the shared entities.
- An id in an event is what that player's game says. On the server, check it before acting: that it is a vehicle, and that
  the player is near it.
- `Entity(id).state` takes the network id on both sides, not the handle. Use
  `GetEntityStateBagNameFromHandle(entity)` to get the bag name for a local shared entity, or
  `GetEntityHandleFromStateBagName(bagName)` to go from a state bag callback to the live local entity:

```lua
AddStateBagChangeHandler('garage:locked', nil, function(bagName, _, locked)
    local vehicle = GetEntityHandleFromStateBagName(bagName)
    if vehicle == 0 or not IsEntityAVehicle(vehicle) then return end
    -- Use vehicle with gameplay natives; use bagName with GetStateBagValue.
    TriggerEvent('garage:showLockChanged', vehicle, locked)
end)
```

Only replicas present in this client's shared-entity registry resolve. A state callback can arrive before the
copy has streamed in; 0 means not available yet. Resolve again after waiting rather than caching handles across
stream-out, replacements or reconnects. A bare bag name does not identify an entity generation.

### Resource drawing

Client Lua can draw text and rectangles over the game (the `voice` resource's HUD uses it). Always on; it does
not run with `scripts=0`.

| Function | Arguments | Returns |
|---|---|---|
| `DrawVimpText(text, x, y, size, font, colour, alpha, align)` | UTF-8 text, position, size, `"plain"`, RGB, opacity, alignment | — |
| `MeasureVimpText(text, size, font)` | Same text, size and font as above | Width in design pixels |
| `DrawVimpRect(x, y, width, height, colour, alpha)` | Top-left position, dimensions, RGB, opacity | — |

Coordinates and dimensions are 1080p design pixels from the top left; the core applies the current `ui_scale`
and window height. Positions may be -8192 to 8192; dimensions 0 to 8192; text size 6 to 200. Colour is an
integer `0xRRGGBB`, alpha is 0–1, and text alignment is 0 (left), 1 (centred), or 2 (right). Text is at most
256 bytes and cannot contain NUL; `"plain"` is the only supported font. Text uses the same Segoe UI path as
chat, not a texture per string; measurement is an approximation of its width.

All three calls share a limit of 256 per frame across resources; exceeding it or passing invalid arguments raises
a Lua error. Draws are submitted in call order after the built-in HUD and voice UI, before settings and the F8
console. They are hidden with the HUD when `pause_hide_hud` applies. Draw again each frame: queued draws are
discarded when the resource stops, the session resets, or the next frame begins.

```lua
CreateThread(function()
    while true do
        DrawVimpRect(24, 24, 260, 42, 0x1C1730, 0.9)
        DrawVimpText("Hello, VI:MP", 36, 31, 20, "plain", 0xFFF3E4, 1, 0)
        Wait(0)
    end
end)
```

### Client KVP storage

`SetResourceKvp(k, v)` (`SetResourceKvpNoSync`), `SetResourceKvpInt(k, v)`, `SetResourceKvpFloat(k, v)`, `GetResourceKvpString(k)`, `GetResourceKvpInt(k)`, `GetResourceKvpFloat(k)`, `DeleteResourceKvp(k)`. Stored locally per configured server address (including port) and resource as `vimp-kvp-v2-<scope>.txt`. Address case and surrounding whitespace are normalized; alternate hostnames are separate. Previous `vimp-kvp-<resource>.txt` files are left in place but no longer read: they do not identify which server owns their data. A resource starts with empty local storage unless it has already written to that server-specific scope.

---

## Native UI prompts (`UiPrompt*`)

GTA VI renders bottom-right interaction prompts only if their group is added to the prompt manager every frame. `vimp.asi` automatically places every prompt registered by a client script into VI:MP's group, draws it each frame, and deletes a resource's prompts when that resource stops:

```lua
local prompt = UiPromptRegisterBegin()
UiPromptSetControlAction(prompt, `INPUT_ENTER`) -- returns slot 0..3 (4 = refused)
UiPromptSetText(prompt, 'Open the shop')        -- VI:MP extension: plain string or game label hash
UiPromptSetStandardMode(prompt, 1)
UiPromptRegisterEnd(prompt)

CreateThread(function()
    while true do
        Wait(0)
        if UiPromptIsJustPressed(prompt) then
            TriggerServerEvent('shop:open')
        end
    end
end)

AddEventHandler('onResourceStop', function(res)
    if res == GetCurrentResourceName() then UiPromptDelete(prompt) end
end)
```

Set `prompt_debug=1` in `vimp.ini` (or type `prompt_debug 1` in the F8 console) to log prompt draw states and nearby game label hashes to `vimp.log`.

---

## NUI resource web pages (WebView2)

Declare `ui_page 'web/index.html'` and `files { 'web/**/*' }` in `fxmanifest.lua`. Each resource renders inside its own isolated cross-origin iframe at **`https://cfx-nui-<resource>/<file>`** (`nui://<resource>/<file>` URLs are rewritten automatically in HTML, CSS, and runtime calls). Works in windowed and borderless modes (not exclusive fullscreen).

### Lua NUI functions

| Function | Arguments & units | Returns | Notes |
|---|---|---|---|
| `SendNUIMessage(tbl)` / `SendNuiMessage(strOrTbl)` | Lua table (JSON-encoded) or raw JSON string | — | Delivered as `window.addEventListener('message', e => ...)` (queued until page loads). |
| `RegisterNUICallback(name, fn)` / `RegisterNuiCallback` | `name: string`, `fn(data, cb)` | — | Handles `fetch('https://<resource>/<name>', ...)` or `https://cfx-nui-<resource>/<name>` (non-GET). Always call `cb(responseTable)`. |
| `RegisterNuiCallbackType(name)` | `name: string` | — | Dispatches local event `__cfx_nui:<name>(data, cb)`. |
| `SetNuiFocus(keyboard, cursor)` | `keyboard: boolean`, `cursor: boolean` | — | Gives keyboard and/or mouse input to the NUI overlay. |
| `SetNuiFocusKeepInput(keep)` | `keep: boolean` | — | Cursor-only (`SetNuiFocus(false, true)`) keeps full raw game keyboard movement; keyboard focus keeps `RegisterKeyMapping` and voice PTT active. |
| `IsNuiFocused()` | — | `boolean` | True if any NUI page holds focus. |
| `IsNuiFocusKeepingInput()` | — | `boolean` | True if keep-input is active. |
| `GetNuiCursorPosition()` | — | `x: int, y: int` (**px**) | Cursor position in game client-area pixels. |
| `SetCursorLocation(x, y)` | `x, y: number` (**normalized `0.0..1.0`**) | `boolean` | Moves cursor while game or NUI is foreground. |

### The server's loading screen

A resource with `loadscreen 'html/index.html'` in its `fxmanifest.lua` (and `loadscreen_manual_shutdown 'yes'` when
only its script closes it) is shown from the first moment of the join until the player is in ([NUI.md](NUI.md#the-servers-loading-screen)).

| Function | Arguments & units | Returns | Notes |
|---|---|---|---|
| `SendLoadingScreenMessage(msg)` | Lua table (JSON-encoded) or raw JSON string | `boolean` | To the loading screen's page, as a `message` event. |
| `ShutdownLoadingScreenNui()` | — | — | Closes the loading screen. |
| `VimpIsLoadingScreenShown()` | — | `boolean` | Whether it still shows. |

### JavaScript globals injected into every NUI page

- `GetParentResourceName()` → current resource name string.
- `window.invokeNative('openUrl', url)` / `window.open(url)` → opens `https:`, `http:`, or `discord:` links in Windows (rate-limited to 1/s, max 2048 chars).
- Runtime JS errors are forwarded (rate-limited) to `vimp.log` and the F8 console. The uncaught ones also trigger [`onClientScriptError`](#script-errors).
- Type `nui_devtools` in the **F8 console** to inspect your live NUI DOM, network callbacks, and console in WebView2 DevTools.
- The page's `console.log`, `console.warn`, `console.error` and the like also go to `vimp.log` and the F8 console, as `nui: [resource] ...` (rate-limited).

---

## Voice chat (Mumble-compatible Opus)

VI:MP carries 48 kHz Opus voice over UDP; the voice chat itself is a resource that drives it through the Mumble API (the default `voice` resource, or FiveM ones such as **pma-voice**). The microphone opens only once a client script calls one of these natives ([VOICE.md](VOICE.md)). `GetVimpVoiceState()` returns the player's voice state for a HUD (`nil` while off):

| Functions | Arguments & units | Behavior |
|---|---|---|
| `MumbleIsConnected()` | — | Returns `true` (`mumbleConnected` fires 500 ms after resource start). |
| `MumbleSetVoiceChannel(ch)` / `NetworkSetVoiceChannel(ch)` / `MumbleClearVoiceChannel()` / `NetworkClearVoiceChannel()` | `ch: integer` (`0` = none) | Sets or clears the active voice channel. |
| `MumbleGetVoiceChannelFromServerId(id)` | `id: integer` | Local channel or `Player(id).state.assignedChannel`. |
| `MumbleAddVoiceChannelListen(ch)` / `MumbleRemoveVoiceChannelListen(ch)` | `ch: integer` | Listen to audio sent to channel `ch`. |
| `MumbleSetVoiceTarget(t)` / `MumbleClearVoiceTarget(t)` | `t: integer` (`0` = plain proximity) | Selects outgoing voice target (overrides plain proximity once set). |
| `MumbleAddVoiceTargetChannel(t, ch)` / `MumbleRemoveVoiceTargetChannel(t, ch)` / `MumbleClearVoiceTargetChannels(t)` | `t`, `ch` | Manages target channel list. |
| `MumbleAddVoiceTargetPlayerByServerId(t, id)` / `MumbleRemoveVoiceTargetPlayerByServerId(t, id)` / `MumbleAddVoiceTargetPlayer(t, idx)` / `MumbleRemoveVoiceTargetPlayer(t, idx)` / `MumbleClearVoiceTargetPlayers(t)` | `t`, `id`/`idx` | Manages target player list; `idx` is a client player index, not a server ID. |
| `MumbleSetTalkerProximity(dist)` / `MumbleGetTalkerProximity()` / `NetworkSetTalkerProximity` / `NetworkGetTalkerProximity` | `dist: number` (**meters**, server cap **100 m**) | Proximity talk radius and distance attenuation. |
| `MumbleIsPlayerTalking(idx)` / `NetworkIsPlayerTalking(idx)` | `idx: integer` | True while transmitting or voice arrived in the last **250 ms**. |
| `MumbleSetVolumeOverrideByServerId(id, vol)` / `MumbleSetVolumeOverride(idx, vol)` | `vol: number` (`0.0..1.0`, `-1` resets) | Flat volume playback (no 3D falloff). |
| `CreateAudioSubmix(name)` & `MumbleSetSubmixForServerId(id, submix)` | `submix: integer` (`-1` clears) | Applies band-limited radio voice filter to speaker. |
| `MumbleSetActive(active)` / `NetworkSetVoiceActive(active)` | `active: boolean` | Allows/mutes outgoing voice at the next voice resource tick. |
| `MumbleIsActive()` | — | Returns the current script-controlled voice gate (default `true`). It does not report the player's voice setting, microphone state, or connection. |
| `SetControlNormal(0, 249, 1.0)` | control `249` (`INPUT_PUSH_TO_TALK`) | Triggers push-to-talk for the current frame (used by pma-voice radio). |

---

## Input, key mappings & reserved keys

- **`RegisterKeyMapping(cmd, desc, 'keyboard', key)`:** binds a keyboard key to a `RegisterCommand` command. Prefix `+` (e.g. `'+radio'`) runs `+radio` on press and `-radio` on release.
- **While VI:MP's chat, its F8 console, its settings menu or a resource page (`SetNuiFocus(true, ...)` without `SetNuiFocusKeepInput`) has the keyboard**, key mappings (`RegisterKeyMapping`, `RegisterRawKeymap`) wait, as on FiveM: typing "merci" in the chat does not run the command bound to `M`, and the Enter or Escape that closes the chat or the page is not taken as a press. A key that was already down then (or while the game was not in front) counts again only once it has been released.
- **`RegisterRawKeymap(name, onDown, onUp, vkCode)`:** binds direct press/release callbacks on a Windows virtual-key code (e.g. `0x4B` for `K`).
- **`SetGameKeyboardBlocked(on)`** (VI:MP): while `true` the game reads no keyboard (and not the pad's d-pad, A and B), every frame until `false` or the resource stops; keys bound with `RegisterKeyMapping` / `RegisterRawKeymap` still work. For a page that takes only the cursor (`SetNuiFocusKeepInput(true)` + `SetNuiFocus(false, true)`, so the game window stays in front and nothing hitches) but must not let the player walk or shoot while it is up. It blocks the keyboard only: for the mouse, add `SetGameMouseBlocked(true)`.
- **`GetGamepadButtons()`** (VI:MP): the controller's buttons as XInput's `wButtons` bits (`XINPUT_GAMEPAD_*`: d-pad up `0x1`, down `0x2`, left `0x4`, right `0x8`, Start `0x10`, Back `0x20`, LB `0x100`, RB `0x200`, A `0x1000`, B `0x2000`, X `0x4000`, Y `0x8000`), or `nil` when no controller is connected or the game is not in front. Every pad ViceHook reads, merged (XInput pads, and under larp the SDL ones, PlayStation pads included), never blocked: it works while a page holds the keyboard, when the game's d-pad, A and B are blocked and `IsControlPressed` sees nothing. Poll it each frame to drive a menu with the pad. `pad=` in `vimp.ini` does not apply to it.
- **`SetGameMouseBlocked(on)`** (VI:MP): while `true` the game reads no mouse: the camera does not turn, and clicks and the wheel do not reach it, from the next frame until `false` or the resource stops. The page's own cursor keeps moving. A page that holds the cursor *without* `SetNuiFocusKeepInput` gets this without asking; call it for a page that keeps the game's input (`SetNuiFocusKeepInput(true)` + `SetNuiFocus(false, true)`, with `SetGameKeyboardBlocked(true)` for the keys) or for a resource that drags or aims with the mouse itself. VI:MP filters what the game reads: its raw mouse (`GetRawInputData`, `GetRawInputBuffer`) and its button polls (`GetAsyncKeyState`), in the game's and the layer's modules; `vimp.log` says which of these the game used and what was held back ([NUI.md](NUI.md#in-game-mode-always-on), point 4). Guard the call (`if SetGameMouseBlocked then ... end`) for older clients.

### Keys reserved by ViceHook / game layers (avoid binding these in resources)

| Key | Used by |
|---|---|
| `F4` | ViceHook menu |
| `F5` – `F10` | Game layer (larp / VODKA modes, cursor lock, camera, performance panel, settings) |
| `` ` `` (`OEM_3`) | ViceHook's native console (`reload` there reloads the plugins; Insert no longer does) |
| `F2`, `F3`, `F8`, `F11`, `T`, `N` | Default VI:MP keys (configurable in `vimp.ini`; `F8` is hidden from the game layer) |

---

## Client events

| Event | Arguments | When it fires |
|---|---|---|
| `onClientResourceStart` / `onResourceStart` | `(resourceName: string)` | Right after a client resource finishes loading its scripts. |
| `onClientResourceStop` / `onResourceStop` | `(resourceName: string)` | Right before a client resource is torn down (also clears its commands, key mappings, NUI page, and prompts). |
| `mumbleConnected` | `('vimp', false)` | 500 ms after each client resource starts. |
| `__cfx_nui:<name>` | `(data: table, cb: function)` | When a resource's NUI page POSTs to a callback registered via `RegisterNuiCallbackType(name)`. |
| `chat:addMessage` | `(msg: string \| table)` | Triggered from server via `TriggerClientEvent('chat:addMessage', target, msg)` to display a line in built-in chat. |
| `onClientScriptError` | `(error: table)` | A client script or a NUI page of any resource failed and nothing caught it. See [Script errors](#script-errors). |

`CancelEvent()` inside a handler cancels the event, and `WasEventCanceled()` after a `TriggerEvent` says whether a handler did.

### Script errors

`onClientScriptError` runs in every resource that listens to it, for the uncaught errors of all resources: Lua, JavaScript and C# scripts (files that do not load, event handlers, threads, ticks, timers, unhandled promise rejections) and the NUI pages. It is local: the server cannot trigger it unless a script registers it as a net event, and nothing is sent anywhere unless a script does it.

| Field | Type | What it holds |
|---|---|---|
| `resource` | string | The resource that failed. |
| `runtime` | string | `lua`, `js`, `cs`, or `nui` for a page. |
| `message` | string | The first line of the error (at most 1,024 bytes). |
| `file`, `line` | string, integer | Where it happened, e.g. `shop/client/main.lua` and `42`. Both are missing when the error does not say. A C# script needs its `.pdb`, and gives the path it was built from. Lua shortens the start of a path longer than 59 characters to `...`. |
| `stack` | string | The whole text with its stack trace (at most 4,096 bytes). |
| `count` | integer | How many times the same error happened since the last time the event said so (`1` the first time). |

- `CancelEvent()` keeps the error out of the F8 console. It is still written to `vimp.log`.
- The same error triggers the event at most once every 10 seconds, and all errors together at most 10 times every 2 seconds, so one that happens every frame stays cheap. The errors in between are written to the log as usual, or hidden too if the last one was canceled.
- An error inside a handler of this event is logged and does not trigger it again.
- A listener only hears what fails after it started: `ensure` the resource that listens before the others.
- `console.error` in a page is not an uncaught error: it goes to the F8 console and the log only.

To gather the errors of all players on the server:

```lua
-- client.lua
AddEventHandler('onClientScriptError', function(e)
    TriggerServerEvent('errors:report', e)
    CancelEvent()
end)

-- server.lua: a player's game can send anything, so check it and keep it short
RegisterNetEvent('errors:report', function(e)
    if type(e) ~= 'table' then return end
    local function text(v) return tostring(v):sub(1, 300):gsub('%c', ' ') end
    print(('%s: [%s] %s (%s:%s) x%s'):format(GetPlayerName(source), text(e.resource), text(e.message), text(e.file), text(e.line), text(e.count)))
end)
```

---

## Developer tools: F8 console, `resmon` & chat commands

Press **F8** (configurable via `console_key` in `vimp.ini`) to open the live log & command console (`Tab` completes commands, `Up`/`Down` recalls history, `PgUp`/`PgDn` scrolls, `Ctrl+F` filters, `Ctrl+E` keeps the errors, `Ctrl+Up`/`Ctrl+Down` picks a line, `Enter` opens its object and `Ctrl+C` copies it, `Ctrl+L` clears, `F8`/`Esc` closes).

### F8 console built-in commands

| Command | Arguments | What it does |
|---|---|---|
| `help [command]` | optional command | Lists all console commands or shows detailed usage for one. |
| `clear` | — | Clears the console log view. |
| `filter [errors \| warnings] [text]` | optional level and words | Shows only the lines with these words; alone, every line. |
| `profiler` | `record <frames>` \| `record start` \| `record stop` \| `view` \| `save <name>` | Records what each client resource's scripts run, frame by frame ([profiler](CONSOLE.md#profiler)). |
| `resmon [0 \| 1]` | optional toggle | Toggles the live resource profiler overlay (**ms/frame**, peak **ms**, memory for client resources; **ms/s** & memory for server resources if you hold ACE `command.resmon`). |
| `nui_devtools` | — | Opens WebView2 DevTools for active NUI pages. |
| `settings` | — | Lists all live-tunable client settings and their current values. |
| `cmdlist` | — | Lists console, chat, client resource, and server commands. |
| `say <text>` | text or `/cmd` | Sends a chat message or `/command` to the server. |
| `quit` | — | Closes the game cleanly. A client script can run it as on FiveM, `ExecuteCommand('quit')` (a custom pause menu's Quit button), unless a resource registered a `quit` command of its own. |

### Live settings in F8 console (last until game exit; persist in `vimp.ini`)

| Setting | Units / range | Description |
|---|---|---|
| `debug [0\|1]` | bool | Toggles F11 debug panel, world pose markers, and debug test commands. |
| `prompt_debug [0\|1]` | bool | Logs prompt draw state and nearby game label hashes to `vimp.log`. |
| `fps [0\|1]` | bool | Shows/hides the FPS counter. |
| `tag_range <m>` | **meters** (`10..2000`) | Max distance to render overhead name tags. |
| `ui_scale <n>` | scale (`0.5..3.0`) | Scales VI:MP's built-in overlay UI. |

### Debug test commands (require `debug 1`)

`ents` (dump remote players/vehicles + draw markers), `mark <text>` (timestamped + world-coords marker in `vimp.log`), `clearworld [peds | cars]` (remove local ambient peds/cars within 150 m), `tasks` (log local ped tasks), `scripts [kill <name>]` (list or terminate running game script threads), `controls` (log active control IDs for 15 s).

### In-game chat commands (`T` to open chat)

| Command | What it does |
|---|---|
| `/help [command]` | Lists local and server commands (from `/info.json`). |
| `/clear` | Clears your local chat window. |
| `/me <action>` | Sends a roleplay action line (`* Name <action>`). |
| `/players` | Lists players with IDs and distances in meters. |
| `/id` | Prints your current server ID and name. |
| `/pos` | Prints your coordinates & heading and copies them to the clipboard. |
| `/time [HH[:MM] \| day \| night \| dawn \| dusk]` | Prints or sets your local clock. |
| `/kill` | Kills your character to respawn. |
| `/ping` | Shows your round-trip latency (**ms**) to the server. |
| `/fps` | Prints FPS; run again to toggle the on-screen FPS counter. |

*(Any server command with the same name takes priority over a built-in local chat command.)*

---

## Client settings (`vimp.ini`)

Located in `<game-layer>\mods\vimp.ini` beside `vimp.asi` (see `client/vimp.ini.example` for the full annotated list). Most settings can also be changed live in-game via **F2** or the launcher's Settings tab:

### Connection, scripts & UI

| Key | Default | Units / values | Description |
|---|---|---|---|
| `server` | `127.0.0.1:7788` | `host:port` | Target `vimp-server` address. |
| `name` | *(PC name)* | string | Player display name. |
| `scripts` | `1` | `0` \| `1` | `0` refuses all server-sent client Lua scripts and NUI pages. |
| `js` | `0` | `0` \| `1` | `1` runs the resources' client JavaScript, in V8, from the release's runtimes zip ([JAVASCRIPT.md](JAVASCRIPT.md#the-runtimes-zip)). |
| `cs` | `0` | `0` \| `1` \| servers | The servers whose client C# runs here: `1` every server's, or their addresses, comma separated. Runs in .NET 10, from the release's runtimes zip ([JAVASCRIPT.md](JAVASCRIPT.md#the-runtimes-zip)). C# is not sandboxed: only for servers you trust ([CSHARP.md](CSHARP.md)). |
| `personal_pages` | `1` | `0` \| `1` | Enable/disable personal HUD pages from `resources.vimp.app`. |
| `theme` | *(last installed)* | name \| `none` | Active personal UI color theme. |
| `console` / `console_key` | `1` / `F8` | bool / key | Enable/key for the F8 developer console. |
| `menu_key` | `F2` | key | In-game VI:MP settings menu key. |
| `players_key` | `F3` | key | Player list key (the list is on while the server runs `playerlist`). |
| `debug` / `debug_key` | `0` / `F11` | bool / key | Debug panel & test commands toggle/key. |
| `prompt_debug` | `0` | `0` \| `1` | Log native prompt diagnostics and label hashes. |
| `tags` / `tag_range` / `tag_height` | `1` / `150` / `1.0` | bool / **m** / **m** | Overhead name tag visibility, range, and height offset. |
| `ui_scale` | `1` | `0.5..3.0` | Built-in and resource drawing UI scale factor. |
| `notices` | `1` | `0` \| `1` | Top-left connection/drop notices. |
| `conn_lost_after` / `conn_lost_countdown` | `3` / `15` | **s** / **s** | Disconnect banner timing (at 0 the client disconnects and stays in the game). |

### Voice chat

| Key | Default | Units / values | Description |
|---|---|---|---|
| `voice` | `1` | `0` \| `1` | The player's own voice switch. Voice runs only on a server with the `voice` resource (docs/VOICE.md). |
| `voice_key` | `N` | key / VK code | Push-to-talk key. |
| `voice_mode` | `ptt` | `ptt` \| `open` \| `listen` | Push-to-talk, voice-activity detection, or playback without a microphone. |
| `voice_vad` | `0.02` | RMS (`0..1`) | Activation threshold in `open` mode. |
| `voice_volume` / `mic_gain` | `1` / `1` | multiplier | Playback and microphone gain. |

### Sync, world & gameplay toggles

| Key | Default | Units / values | Description |
|---|---|---|---|
| `delay_ms` / `delay_max_ms` / `adaptive_delay` | `70` / `400` / `1` | **ms** / **ms** / bool | Remote player interpolation buffer bounds. |
| `teleport_m` | `8` | **meters** | Distance threshold to snap a lagging remote ped. |
| `players_only` / `empty_world` | `1` / `1` | bool | Suppress local single-player ambient peds/traffic/generators. |
| `world_sweep` / `world_sweep_radius` | `2` / `300` | **s** / **meters** | Periodic cleanup of stray local entities when `players_only=1`. |
| `pause_block` / `pause_keep_running` / `pause_world_runs` | `1` / `1` / `1` | bool | Keep multiplayer world & sync running while Escape pause menu is open. |
| `world_sync` | `1` | `0` \| `1` | Accept server-synced clock and weather (`vimp_world`). |
| `sync_log` / `sync_stats` | `1` / `0` | bool | Periodic sync telemetry lines in `vimp.log`. |

## Local player bone preview (Lua)

Use this for a temporary fitting or character editor. It affects only the local human player, with no network
messages or persistence. Check that GetPlayerBoneRig exists on older clients. On an unsupported game build,
a conflicting pose hook or a busy rig the scan returns no values. Only one resource holds a scan at a time.

    local token, bones, ids = GetPlayerBoneRig({0x34c53e77}) -- skel_head
    if token and bones[ids[1]] then
        local frames = PreviewPlayerBones(token, {{ids[1], 0,0,0, 1.02,1.02,1.02, 0,0,0,1}})
        -- Pass an empty array to clear the preview while keeping the scan.
        -- Call ClearPlayerBonePreview() on close.
    end

GetPlayerBoneRig takes up to 128 numeric tag hashes. The second result is a sparse table keyed by bone
index, including zero where present. Each row holds parent index, slot, object-space x/y/z in metres and
object-space quaternion x/y/z/w. The third result maps input positions to indices (-1 for missing).
Rescan after a model change. Bone indices and animation slots vary between skeletons.

PreviewPlayerBones replaces the previous set. Each of up to 64 distinct slots takes a row with the bone
index, three parent-space offsets (each within +/-0.12 metres), three local scale factors (0.2 to 3.2),
and a unit local delta quaternion x/y/z/w, post-multiplied. Root and invalid slots are rejected.
The return is the number of pose passes processed so far for this scan, or no value on failure.
Renew within 3.5 seconds to hold a preview. An idle scan expires after 60 seconds. Resource stop,
ClearPlayerBonePreview(), or losing the local rig invalidates the token. The game supplies the next pose.
