# Client Reference (API, Natives, NUI, Voice, Console & `vimp.ini`)

Complete reference for client-side Lua scripting, GTA VI natives, NUI web pages, voice chat, the F8 developer console, and `vimp.ini` settings in `vimp.dll`.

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

Client scripts are downloaded from whichever server a player joins, so `vimp.dll` runs each resource in an isolated, sandboxed **CfxLua (Lua 5.4 + LuaGLM)** state:

- **Allowed standard libraries:** base, `coroutine`, `table`, `string`, `math`, `utf8`; `os` (`clock`, `date`, `time`, `difftime` only); `debug` (`traceback` only).
- **Blocked:** `io`, `package`, `require`, `dofile`, `loadfile`, `string.dump`, FFI, and binary Lua bytecode chunks (`load` enforces text mode `'t'`).
- **Path & name guards:** resource names must be 1–64 chars of `A-Z a-z 0-9 _ -` (no Windows device names); resource file paths must be relative `/`-separated with no `..`, `\`, or `:`.
- **Client KVP isolation:** `SetResourceKvp*` writes strictly inside the client data folder, separately for each server address and resource.
- **Time and memory:** a call into a script that uses the processor for more than 10 seconds, such as an endless loop, is
  stopped with an error (`stopped: it ran for more than 10 seconds`), and the resource goes on. `Wait` ends the call, so
  a thread that waits runs for ever. The Lua of all resources together holds at most 1 GB.
- **Native call safety:** `Citizen.InvokeNative` only allows native IDs present in `client/natives_fivem.inc`; untyped (`any`) numeric arguments are truncated to 32 bits and rejected if they address committed process memory; strings are copied into a guarded 4 MB arena. A few natives whose parameters in the table are wrong and hang the game are refused with a Lua error, by name and through `InvokeNative` alike: `SetAmmoInClip` (`client/scripts.cpp`, `kRefusedNatives`). `SetEntityHealth` does nothing on an animal that nothing has hurt yet: the game would hang. `ApplyDamageToPed(ped, damage, -1, 0, true, 0)` works on most of them.

All shared APIs from [SERVER-API.md](SERVER-API.md) (`CreateThread`, `Wait`, `SetTimeout`, `ClearTimeout`, `promise.new`, `Citizen.Await`, `AddEventHandler`, `RemoveEventHandler`, `RegisterNetEvent`, `TriggerEvent`, `exports`, `GlobalState`, `Player`, `Entity`, `AddStateBagChangeHandler`, `GetConvar*`, `AddConvarChangeListener`, `RegisterCommand`, `ExecuteCommand`, `LoadResourceFile`, `GetCurrentResourceName`, `IsDuplicityVersion`, `IsVimp`, `GetGameName`, `GetGameTimer`, `GetVimpServerTime`, `GetHashKey`/`joaat`, `vector2/3/4`/`quat`, `msgpack`, `json`) are also available on the client.

### Shared server clock

`GetVimpServerTime()` returns the server's clock in ms (see [SERVER-API.md](SERVER-API.md#resources--utilities-shared)),
or `nil` until the game has heard from the server. It is the clock `vimp.dll` stamps and draws every pose with, so a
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

`vimp.dll` exposes **6,829** GTA VI natives (Xbox Series build `1.0.2.1`):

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
  - `GetCurrentPedWeapon(ped, true)` and `GetModelDimensions(model)` need no pointer, as in FiveM: `local armed, weapon = GetCurrentPedWeapon(PlayerPedId(), true)`, `local min, max = GetModelDimensions(model)`. Other natives with output pointers do (`local one, two = GetVehicleColours(vehicle, Citizen.PointerValueInt(), Citizen.PointerValueInt())`): without them the call is safe, but its values are lost and the log names the native.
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

### Network callbacks (Lua)

Use the [server example and failure codes](SERVER-API.md#network-callbacks-lua) with this client script in
the same resource. A handler can yield and return multiple values. The completion function receives those
values or `nil, reason` on failure.

```lua
-- client.lua
RegisterClientCallback('displayMode', function()
    return 'compact'
end)

TriggerServerCallback('myName', function(name, reason)
    print(name or reason)
end)

CreateThread(function()
    local name, reason = TriggerServerCallbackAwait({ name = 'myName', timeout = 1500, cooldown = 300 })
    print(name or reason)
end)
```

`TriggerServerCallback(name, fn, ...)` returns without waiting. `TriggerServerCallbackAwait(name, ...)`
yields the current script thread, resuming on a script tick. Use it where `Wait` is allowed.
Both accept a name or an options table as the first argument. The example waits up to 1,500 ms for
a reply. During the first 300 ms, repeating the same call with a positive cooldown returns
`nil, 'cooldown'` without sending another request. Omitting `cooldown` skips this check.
The default timeout is 5,000 ms unless the server replicates `vimp_callback_timeout_ms`.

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
| `PressVimpGameKey(vk)` | `vk: integer` (Windows key code: letter, digit, arrow, Enter) | `boolean` | **VI:MP extension:** the game sees the key held for a moment, for a game screen that waits for it while a resource page holds the keyboard (R leaves the game's ATM). Escape and the mouse are not allowed. `false` when the client cannot. |
| `SetVimpPhonePose(state)` | `state: integer` (`-1` puts it away) | `ok, error` | **VI:MP extension:** the game's own phone in the local player's hand, in one of the game's phone states: `0` takes it out, `9` holds it up in front of the camera (as the arrow up does in single player). `'loading'` while the phone model loads: ask again. Made in the client: the game's phone takes a 64-bit model key that Lua arguments would cut. |
| `SetVimpPageTexture(x, y, w, h, texWidth, texHeight, perSecond, slot)` | fractions of the screen; texture size in pixels; `perSecond` default 30; `slot` 1 to 4, default 1 | `ok, error` | **VI:MP extension:** a rectangle of the resource pages shown inside every game texture of `texWidth` x `texHeight` (a render target the script allocated and put on an entity, such as the phone's screen) instead of over the screen. Copied when the game renders the texture and, while the game only reads it, at the start of the game's command lists (at most `perSecond` times a second). No arguments: over the screen again. Cleared when the resource stops. Up to 4 slots at once, each its own rectangle and a texture size no other slot has (a television each); `ClearVimpPageTexture(slot)` clears one. |
| `SetVimpEntityScreen(entity, nameHash, height, width)` | the object; its screen target (`_GET_RENDERTARGET_HASH_OF_ENTITY(entity, 0)`); pixels, height first | `boolean` | **VI:MP extension:** gives one object a screen texture of its own (`_SET_ENTITY_RENDER_TARGETS`, read in the game's code), rendered every frame. Script render targets are one texture for every object of a script; with `SetVimpPageTexture` slots of these sizes, each television shows its own page. Clear the slot before deleting the object: the game frees the texture with it. |
| `PauseVimpPageTexture(paused, slot)` | `paused: boolean`, `slot` optional (all when not given) | — | **VI:MP extension:** pauses `SetVimpPageTexture` without forgetting the texture: the rectangle is drawn over the screen again and the texture keeps its last picture. For a screen that is always on (a television) while another page of the resource is in front. |
| `GetVimpPageTextureCopies()` / `GetVimpPageTextureInfo()` | — | `integer` / `string` | **VI:MP extension:** pictures copied into game textures, and a line of counters for debugging. |
| `DisableControlAction(pad, control, disable)` | `control`: a GTA VI action (`'INPUT_...'` name or its joaat hash), or `199` / `200` | — | **VI:MP wrapper:** an action is off for this frame, and so is the game's prompt for it (`INPUT_TALK`, `INPUT_PICKUP`): call it every frame. `199` and `200` keep Escape (and the pad's pause) from the game, so a resource's own pause menu opens instead. FiveM's other numbers: nothing. |
| `ActivateFrontendMenu(menu, pause, component)` | `menu: hash` | — | **VI:MP wrapper:** opens GTA's settings screen for `FE_MENU_VERSION_LANDING_MENU` / `FE_MENU_VERSION_LANDING_KEYMAPPING_MENU`, and GTA's pause menu for any other menu. Game build 1.0.2.1 only. |

### VI:MP game helpers (GTA VI wrappers & extensions)

| Function | Arguments & units | Returns | Notes |
|---|---|---|---|
| `CreateVehicle(model, x, y, z [, heading [, plate]])` | `model: int\|string` (**64-bit model key**), coords (**meters**, or `vector3`), `heading` (**degrees**, default `0`) | `entity` (`0` on fail) | **Must be called inside a thread** — yields until GTA VI finishes async vehicle creation. An optional plate string goes after the heading, including in the vector form. The FiveM networking boolean is still ignored. Invalid text returns 0 before creation. If the plate visual is late, waits up to about three more seconds. A model without a usable plate still returns its handle. Check with the getter. Stopping the resource cancels requests that have not returned a handle. Abandoned ready results expire after 30 s. A returned vehicle is managed by the caller as before. |
| `GetVehicleNumberPlateText(vehicle)` | local vehicle handle | `string` or `nil` | Reads the rendered vehicle's text without padding, `""` for a plate a script blanked. Unavailable for invalid handles, a missing plate or unsupported builds. |
| `SetVehicleNumberPlateText(vehicle, text)` | local vehicle handle, 1–8 ASCII letters, digits or internal spaces, or `""` | `boolean` | Uppercases letters. `""` leaves the plate on the car without characters; for a shared vehicle that needs a server that knows blank plates. True after local readback. For a shared vehicle only its network owner can propose a change, and a server assignment takes priority. |
| `GetVehicleSignText(vehicle)` | local vehicle handle | `string` or `nil` | The number on a police car, the game's own cars included. `nil` without one, or on an unsupported build. |
| `SetVehicleSignText(vehicle, text)` | local vehicle handle, 1–3 letters, digits or `-` | `boolean` | Puts it on the roof, the sides and the plate (the plate starts with it and keeps its own ending). The game draws it once, with the first livery that shows it: call this first, then fit the livery (such as `0x7D06B144` on `lowline`) at least 400 ms later. Another text shows on a new vehicle. Works on any vehicle, another player's too, and only in this game: send the text to each client with an event. Up to 150 texts at once. |
| `CreatePed(pedType, model, x, y, z [, heading, isNetwork, scriptHost])` | `model: int\|string` (**64-bit model key**, or a name such as `'player_story000_01'`), coords (**meters**, or `vector3`), `heading` (**radians**, default `0`) | `entity` (`0` on fail) | **Must be called inside a thread**, as `CreateVehicle`. Local to this game: the other players do not see the ped (`isNetwork`, `scriptHost` and `pedType` are ignored). At most **32** a resource and 64 in all. Deleted when the resource stops or the player leaves. See [Peds](#peds). |
| `TaskPlayAnim(ped, dict, name, blendIn, blendOut, duration, flag, ...)` | `ped`: `PlayerPedId()` or one `CreatePed` made, `dict`, `name: string\|hash`, `blendIn`, `blendOut`: FiveM's speeds (`8.0`: an eighth of a second), `duration` (**ms**, `-1`: until stopped), `flag`: `1` repeat, `2` keep the last frame, `16` upper body only, added together; `0` once; default `1` | `ok: bool, reason?: string` | With the game's `PLAY_ENTITY_SCRIPTED_ANIM`. Load the dictionary first (`RequestAnimDict`, `HasAnimDictLoaded`). On `PlayerPedId()`, on foot, the other players see it too. Other flags, rate and locks are not used. See [Emotes](#emotes) and [Peds](#peds). |
| `GetEntityPlayerIsFreeAimingAt(player)` | `player: PlayerId()` | `aiming: bool, entity` | Who or what the player aims at, as FiveM gives it: the same handle `CreatePed` returned. The pointer (`Citizen.PointerValueEntity()`) may still be passed as the second argument. |
| `CreateObject(model, x, y, z [, isNetwork, netMissionEntity, dynamic])`, `CreateObjectNoOffset` | `model: int\|string` (**64-bit model key**, or a name such as `'prop_bench_01a'`), coords (**meters**, or `vector3`), `dynamic` (default `false`: frozen) | `entity` (`0` on fail) | **Must be called inside a thread**, as `CreateVehicle`. With `isNetwork` `true` the other players see it too, solid and where it is as it moves, until it is deleted or this player leaves; without it, it is in this game only. Attached to a player, a person or a vehicle (`AttachEntityToEntity`), it is attached there in the other games too. At most 64 shared a player. `GetModelKey(name)` gives a name's key. Map files: docs/MAPS.md. |
| `GiveWeaponToPed(ped, weapon [, ammo])` | `ped` (must be `PlayerPedId()`), `weapon` (`'WEAPONSPEC_...'` name or joaat hash), `ammo` (default `120`) | `ok: bool, reason?: string` | Adds a GTA VI inventory weapon item. When the inventory refuses it with `ammo` rounds, it is asked again with no ammo, for an item that has none (a flashlight, binoculars, a fishing rod). It also gives the game's car tools, one per call: `'tool_slim_jim'` (the game then offers to open a locked car door with it) and `'tool_key_cloner'` (it offers to copy the key of a keyless car), each with the game's own minigame; game build 1.0.2.1 only. Reasons: `unknown weapon`, `refused`, `not allowed`. |
| `RemoveWeaponFromPed(ped, weapon)` | `ped` (must be `PlayerPedId()`), `weapon` (as `GiveWeaponToPed`) | `ok: bool, reason?: string` | Takes every item of that weapon out of the inventory: it leaves the weapon wheel and the hand, and can be given again later. Weapons a resource gave go; the game keeps the ones that came with the save, so check with `HasPedGotWeapon`. `true` means the game was asked. Reasons: `not carried`, `refused`, `not allowed`. |
| `RemoveAllPedWeapons(ped)` | `ped` (must be `PlayerPedId()`); FiveM's second argument is not used | `ok: bool, reason?: string` | Takes every weapon item but the hands out of the inventory, as `RemoveWeaponFromPed` (the save's own weapons stay). `true` also when there was none. Reasons: `refused`, `not allowed`. |
| `DrawPedWeapon(ped, weapon)` | `ped` (must be `PlayerPedId()`), `weapon` (as `GiveWeaponToPed`) | `ok: bool, reason?: string` | **VI:MP extension:** puts a weapon the player carries in the hand, by the inventory item itself, when `SetCurrentPedWeapon` does nothing for it. `true` means the game was asked. Reasons: `not carried`, `refused`, `not allowed`. See [Weapons in the inventory and on the body](#weapons-in-the-inventory-and-on-the-body). |
| `CreateWorldMarker(type, x, y, z [, rotx, roty, rotz, scalex, scaley, scalez, colour, alpha])` | `type: int\|string` (marker type hash or name: `'markertype_arrow'`, `'markertype_cylinder'` or `'markertype_ring'`, the three the game has), coords (meters), rotations (**degrees**, default `0`), scales (`0.01..500`, default `1`), `colour: string\|int` (game colour name such as `'COLOR_RED'`, or its hash; default `COLOR_RED`), `alpha` (`0..255`, default `255`) | `handle: integer \| false, reason?: string` | **VI:MP extension:** the game's own world marker, drawn until `DeleteWorldMarker` or the resource stops (also on rejoin and disconnect). Reasons: `unsupported`, `not ready`, `bad argument`, `too many` (32 per resource, 48 in all; the game allows 64 shared with its races), `refused`. A marker cannot be moved: delete it and make a new one. Wraps unnamed native `0x3EE3A8EDB00C611A`. See [World markers](#world-markers). |
| `DeleteWorldMarker(handle)` | `handle` from `CreateWorldMarker` | `boolean` | **VI:MP extension:** removes one of this resource's markers (`0xAD5DE3C4D6CD6A2C`). |
| `SetIdleCamEnabled(enabled)`, `IsIdleCamEnabled()` | `enabled: boolean` | — / `boolean` | **VI:MP extension:** the camera that circles an idle player. Off unless a resource turns it on, and off again when that resource stops. The slow-motion crash and kill cameras stay off either way. |
| `SetPlayerModel(player, model)` | `player`, `model` (**64-bit hex key** `'0x...'` or int) | `started: boolean` | **On foot only.** Spawns target ped and transfers control over several frames. Poll with `GetPlayerModelChangeState()`. |
| `GetPlayerModelChangeState()` | — | `integer` | **VI:MP extension:** `0` idle, `1` in progress, `2` done, `-1` failed (check `vimp.log`). |
| `SetPlayerOutfitPiece(hash, variant?, remove?)` | nonzero uint32 item, uint32 variant (default 0), boolean remove (default false) | `ok, reason?` | Local player only. Loads one piece and puts it on; the rest of the outfit is left alone. True means accepted. Check GetPlayerOutfit after streaming. A second request can return busy. Removal requires one worn match by hash. Also takes the pieces of a person's model the game's catalog does not list (the beards, heads and eyes NPCs wear), and catalog items with no slot of their own (the barber's beards, the makeup) on a body whose catalog has them. `unknown item` means the game has no such piece for this body: the catalog's beards and makeup have none on an NPC model's body. |
| `RebuildPlayerOutfit()` | none | `ok, reason?` | Local player only, once a second at most. Builds what the ped wears again as a whole, after pieces put on one by one with `SetPlayerOutfitPiece`. True means the build started. Check `GetPlayerOutfit` after it. |
| `SetPlayerOutfitItem(hash, variant?)` | unsigned 32-bit integers, variant defaults to zero | `ok: bool, reason?: string` | Replaces one occupied non-body slot inferred from the item. Captures the current body and keeps unrelated item variants. True means the game accepted a build request. Check the appearance after streaming. Wait at least 1.5 seconds between requests. |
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
| `GetWorldCoordFromScreenCoord(x, y)` | `x, y: number`, `0` to `1` from the top left of the screen | `world: vector3, normal: vector3` | What lies under a point of the screen: its place on the camera's near plane, and the direction from the camera through it. Add the direction times a distance, or cast a ray along it. |
| `GetLabelText(label)` | `label: string` (a label's name) or `integer` (its hash) | `string` | One of the game's own texts, in the game's language, such as the name behind `GetEntityLabelHash`. `'NULL'` when the game has none, as in FiveM. |
| `GetStreetNameFromHashKey(code)` | `code: integer`, from `GetStreetNameAtCoord` | `string` | The street's name, or `''` for a code that is no street. |
| `AddTextEntry(label, text)` / `AddTextEntryByHash(hash, text)` | `label: string` (hashed, as in FiveM) or `hash: integer`, `text: string` (UTF-8, up to 4,095 bytes) | `boolean` | Gives a label of the game a text: a label of your own, or one of the game's, whose text it replaces wherever the game asks for it from then on. Undone when the resource stops. The game keeps 2,048 such labels and 4 MB of different texts until it closes; `false` when there is no room, the text is not UTF-8 or the game build is not known. |
| `GetVehiclePedIsIn(ped [, last])` | `ped: entity`, `last?: boolean` | `entity` (`0` if none) | Current vehicle or local player's last vehicle. |
| `GetVehicleTuning(vehicle)` | Vehicle handle | Table or `nil, reason` | Read [the current kit, fitted items and available parts](#vehicle-tuning). |
| `GetVehicleTuningSlot(vehicle, slot)` | Handle, nonzero slot hash | Item hash, `0` for empty or `nil, reason` | Read one slot without enumerating all its alternatives. |
| `GetVehicleTuningKit(vehicle)` | Vehicle handle | `kit, preset` (hashes) or `nil, reason` | Only the kit and the preset, without reading any part: for a check over many vehicles, such as which ones are police cars. |
| `SetVehicleTuningPart(vehicle, slot, item)` | Handle, slot hash, item hash or `0` to remove | `true` or `nil, reason` | Queue a local change. Read the slot back after the game has processed it. |
| `GetTuningPartSlot(item)` | Item hash | Slot hash or `nil` | Find the slot an item fits in, without a vehicle. |
| `CaptureVehicleTuning(vehicle)` | Vehicle handle | Integer token and snapshot, or `nil, reason` | Capture settled parts in this resource for a later refit. |
| `RestoreVehicleTuning(vehicle, token)` | Target vehicle, capture token | `true` or `nil, reason` | Submit an equipment difference for the same model, kit and preset. |
| `ReleaseVehicleTuning(token)` | Capture token | Boolean | Discard a capture. Returns false for an unknown token. |
| `GetVehicleDrivetrain(vehicle)` | Vehicle handle | Table or `nil, reason` | Read [the engine and the gearbox](#vehicle-drivetrain): gear, ratios, maximum rpm, load, temperature. Read-only. |
| `SetVehicleClutch(vehicle, clutch)` | Vehicle handle, `0.0` open to `1.0` engaged | `true` or `false, reason` | Holds [the clutch](#vehicle-drivetrain) there for 250 ms: call it every frame to keep it. `1.0` gives it back to the game, which closes it by itself. One vehicle at a time. |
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

### Vehicle drivetrain

`GetVehicleDrivetrain` reads what the game keeps for a vehicle's engine and gearbox. It changes nothing. It
returns `nil` and a reason for a vehicle too far away to be simulated in full, one with no engine or gearbox, or another
game build.

| Field | Type | Meaning |
|---|---|---|
| `gear`, `nextGear` | integer | The gear engaged and the one asked for: `1` is first, `-1` reverse. Neutral is not a gear: see `clutch` |
| `gears`, `hasReverse` | integer, boolean | Forward gears, and whether there is a reverse |
| `ratios`, `finalDrive` | array of numbers, number | Ratio of each forward gear, and the final drive |
| `clutch` | number | `1` engaged, `0` open |
| `slipping` | boolean | The clutch slips: the engine and the wheels turn at different speeds |
| `wheelRpm` | number or `nil` | The engine speed the wheels ask for in the current gear, equal to `rpm` once the clutch holds. Only for the last vehicle given to `SetVehicleClutch` |
| `rpm`, `idleRpm`, `maxRpm` | number | Engine speed now, at idle, and its maximum |
| `load` | number | Engine load as the game keeps it, about -0.9 at idle and 1 at full throttle; the sum when there is more than one engine |
| `temperature` | number | Engine temperature in Celsius; the mean when there is more than one engine |
| `turbo` | number or `nil` | Level of the turbo's **sound**, 0 to 1 in what we saw: not a pressure, and no proof of a turbo. `nil`: no such sound now, which includes a stopped engine |
| `electric` | boolean | No combustion engine |

The same data under FiveM's names, `0` when the vehicle cannot be read:

| Function | Returns |
|---|---|
| `GetVehicleCurrentGear(vehicle)`, `GetVehicleNextGear(vehicle)` | The gear; `0` is reverse |
| `GetVehicleHighGear(vehicle)` | How many forward gears |
| `GetVehicleCurrentRpm(vehicle)` | `rpm / maxRpm`, `0.0` to `1.0`. Idle depends on the vehicle (0.11 to 0.14 in the four cars we read), not GTA V's fixed 0.2 |
| `GetVehicleClutch(vehicle)` | `clutch` |
| `GetVehicleEngineTemperature(vehicle)` | `temperature` |
| `GetVehicleGearRatio(vehicle, gear)` | Ratio of a forward gear, without the final drive; `0.0` for any other |

`GetVehicleTurboPressure` is not offered: the game keeps the level of the turbo's sound, not a pressure.

`SetVehicleClutch(vehicle, clutch)` holds the clutch of one vehicle, for a clutch pedal in a manual gearbox. With it open
the engine revs freely and the car gets no drive. Let go (`1.0`, or 250 ms without a call) and the game closes it in about
0.1 to 0.2 s. A call for another vehicle lets go of the one before. It returns `false` and a reason for a vehicle
that cannot be read or has no clutch, a value outside 0 to 1, or another game build. It is local: nothing is sent to other players.

```lua
-- Hold the mouse's back button to open the clutch.
CreateThread(function()
    while true do
        Wait(0)
        local vehicle = GetVehiclePedIsIn(PlayerPedId(), false)
        if vehicle ~= 0 and IsRawKeyDown(0x05) then SetVehicleClutch(vehicle, 0.0) end
    end
end)
```

### Vehicle tuning

These client Lua functions run on the game script thread. They use the current vehicle's own mod shop.
Query on demand when opening a shop or verifying a change.
A full read enumerates every available slot and its alternatives, so avoid running it every frame.

On a server that acknowledges HELLO_TUNING the client also synchronizes fitted equipment for
shared vehicles automatically. The owner publishes changes after they settle. This includes
changes made outside Lua. A resource does not have to send any events. See [the vehicle
tuning protocol](PROTOCOL.md#vehicle-tuning) for scope, retention and compatibility.

`GetVehicleTuning` returns the following fields. All hashes except the model are unsigned 32-bit Lua
integers. Use hashes as identifiers. The order and contents of the arrays may change between calls.

| Field | Meaning |
| --- | --- |
| `model` | The 64-bit model key as a fixed-width hexadecimal string including `0x`, safe to pass through JSON. |
| `kit`, `preset` | The active mod kit and preset hashes. These identify the base configuration. |
| `installed` | An array of item hashes read independently from the fitted item definitions. May include equipment outside the shop. |
| `pending` | True while the vehicle has pending part removals or additions, or a script's change still waits its turn. A momentary read is not proof of completion. |
| `linkedOnly` | Optional array of catalogue item hashes that require a preset. Absent when the catalogue cannot be cross-checked. A missing entry does not prove that a combination will fit. |
| `slots` | An array of tables. Each has a slot `hash`, the current `item` (0 when empty), and an `options` array of hashes offered by this vehicle. An empty array is valid. |

Only a local vehicle or one with confirmed local ownership can be changed. A write validates the
requested part against a fresh slot list and rejects known preset-only records. A replacement submits
the new item directly. Only an explicit zero requests removal. The current item can be absent
from the offered alternatives. Record the original state before editing since some original equipment
cannot be reinstalled through the shop. The API does not force parts from other kits.

The client fits the changes of one vehicle together and at least 350 ms apart, because changing parts every
few frames closes the game. Of several changes of one slot in between only the last is made, so a menu can
call the setter on every step of a list. A change that the vehicle stops accepting is tried for 3 seconds
and then written to the log. A restore replaces the changes that were waiting, and returns
`nil, "tuning pending"` within 350 ms of the last one.

A successful setter means the change was accepted into that queue. Fitting is
asynchronous and can affect other slots. A preset can install several items without leaving its own
hash in the target slot. Compare the complete `installed` array as a set as well. After several game
ticks check the slot again, use a bounded timeout, and compare a new full snapshot even after errors.
If the kit changed during a read, retry on a subsequent tick. An invalid vehicle, unavailable component,
unsupported build or engine fault returns `nil` and an explanatory string. A guarded engine fault
disables the tuning interface until the game restarts.

Capture stores a private copy of the model, kit, preset and installed hashes. Each resource can
hold eight tokens. Release unused tokens or stop the resource to free them. Tokens remain local
to the client and the current resource instance. Changing the returned Lua table cannot change
the refit. Capture and restore reject empty or ambiguous equipment and return `nil, "tuning pending"`
if either queue is busy. Wait before retrying a fresh spawn until it is initialized and locally owned.

Restore removes extra definitions in target order and requests missing definitions in capture order,
including individual layers of a preset. It leaves matching parts alone. This is asynchronous and
can partially apply. Read back the full `installed` set and all slot values after both queues settle.
Compare two consecutive measurements before reporting a match. This covers fitted equipment only.
It does not copy plates, extra switches outside the equipment list, damage, or physical state.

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
- `TaskPlayAnim` with `-1` and flag `1` or `2` lasts until `ClearPedTasks` or `StopAnimTask(ped, dict, name, blend)`;
  with flag `0` it ends with the clip. Flag `16` leaves the legs to whatever the ped does, so it can walk meanwhile.

- `TaskHandsUp` on `PlayerPedId()` is seen by the other players, until it ends. The game makes `-1` 20 s; for longer, call
  `UpdateTaskHandsUpDuration(ped, 0)` once the hands are up: they stay up until `ClearPedTasks`.

### Hiding the player

`SetEntityVisible(PlayerPedId(), false)` hides the player from everyone: the other games hide their copy, its weapons, name
tag and map blip until `SetEntityVisible(PlayerPedId(), true)`. `SetEntityAlpha` and `ResetEntityAlpha` on `PlayerPedId()` are
seen by all too. A new body (`SetPlayerModel`) starts in view. On a vehicle
they are seen by all when the game that calls them runs it (its driver's, or the one that made it); who sits in it is hidden
apart. On other entities they stay in the game that calls them.

### Emotes

`AttachEntityToEntity(PlayerPedId(), other, ...)` on a player, a person or a vehicle the others see too (carried on a
shoulder, led along, hidden in a trunk) is shown in every game, until `DetachEntity(PlayerPedId(), true, true)`. Each
player's script attaches its own player: attaching another player's copy changes this game only.

`TaskPlayAnim` on `PlayerPedId()` plays an animation on the player, and the other players see it: their copy plays the
same clip, with the same flags and blends, and stops when the player's does. It begins the clip when it hears of it
(about the ping later); who comes near in the middle of it sees it from where the player has it.

```lua
RegisterCommand('emote', function(_, args)  -- /emote <dictionary> <clip> [ms]
    local dict, clip = args[1], args[2]
    if not DoesAnimDictExist(dict) then return print('no such dictionary') end
    RequestAnimDict(dict)
    while not HasAnimDictLoaded(dict) do Wait(0) end
    local ok, why = TaskPlayAnim(PlayerPedId(), dict, clip, 8.0, -8.0, tonumber(args[3]) or -1, 1)
    if not ok then print(why) end
end, false)
RegisterCommand('stopemote', function() ClearPedTasks(PlayerPedId()) end, false)
```

- With `-1` and flag `1` it lasts until `ClearPedTasks` or `StopAnimTask`, or until the player falls, dies or gets in a vehicle.
- On the whole body it is for a player who stands: a copy whose player walks off stops playing it. With flag `17` (repeat,
  upper body) the player can walk and the copy walks too. In a vehicle it returns `false`.
- For two players together (a handshake) have the server tell both clients to start: each one plays its own half.

### Particle effects

FiveM's functions, for smoke, sparks, flares and the like. The asset and the effect are GTA VI's own (GTA V's names are not
in this game): load the asset with `RequestNamedPtfxAsset`, wait for `HasNamedPtfxAssetLoaded`, and name it with
`UseParticleFxAsset(asset)` (or `UseParticleFxAssetNextCall`) before **each** start.

| Function | Returns |
|---|---|
| `StartParticleFxLoopedAtCoord(effect, x, y, z, rotX, rotY, rotZ, scale, flipX, flipY, flipZ)` | its handle, or `0, reason` |
| `StartParticleFxLoopedOnEntity(effect, entity, offX, offY, offZ, rotX, rotY, rotZ, scale, flipX, flipY, flipZ)` | the same |
| `StartParticleFxLoopedOnEntityBone(effect, entity, offX, offY, offZ, rotX, rotY, rotZ, boneIndex, scale, flipX, flipY, flipZ)` | the same |
| `StartParticleFxNonLoopedAtCoord`, `...OnEntity`, `...OnEntityBone` | the same arguments; it plays once. `true`, or `false, reason` |
| `StartNetworkedParticleFx...`, each of the six | the same, and the other players see it |

- Places are meters or a `vector3`, turns are **degrees**, `scale` is above 0 and at most 100.
- A looped one goes on until `StopParticleFxLooped(handle, false)` or `RemoveParticleFx(handle, false)`, or until the
  resource stops. `SetParticleFxLoopedColour`, `...Alpha`, `...Scale` and `...Evolution` take its handle, and change it in
  this game only.
- The networked ones are seen by the players near **this player**. On an entity they need one the others have too: a player,
  a shared car or person; otherwise only this game shows them. At most 8 looped ones a player at once and 20 a second of
  the others (40 in a burst): what is past that is seen in this game only.

```lua
RegisterCommand('smoke', function(_, args)  -- /smoke <asset> <effect>
    local asset, effect = args[1], args[2]
    RequestNamedPtfxAsset(asset)
    local giveUp = GetGameTimer() + 5000
    while not HasNamedPtfxAssetLoaded(asset) do
        if GetGameTimer() > giveUp then return print('no such asset') end
        Wait(0)
    end
    UseParticleFxAsset(asset)
    local fx, why = StartNetworkedParticleFxLoopedOnEntity(effect, PlayerPedId(), 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0)
    if fx == 0 then return print(why) end
    Wait(10000)
    StopParticleFxLooped(fx, false)
end, false)
```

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

### Weapons in the inventory and on the body

In GTA VI a weapon is an inventory item, and it is also carried somewhere: in the hand or at a place on the body. The two
can come apart: an item can stay in the inventory while it is on no place of the body. It is then not in the weapon wheel,
and `SetCurrentPedWeapon` does nothing for it. Seen with a fishing rod after `N_0xea2bb98924c11e6c`
(`_REMOVE_PED_WEAPONS_OF_TYPE`) took it off the player.

`DrawPedWeapon(ped, weapon)` puts such an item in the hand, with the equip request the client already uses for the copies
of the other players. This is for resources that take an item off the player and hand it back: job tools, duty weapons,
rented gear, a holster or an inventory of the server's own.

```lua
local function inHand(weapon, ms)
    local stop = GetGameTimer() + ms
    repeat
        Wait(50)
        local _, held = GetCurrentPedWeapon(PlayerPedId(), Citizen.PointerValueInt(), 0, true)
        if held and held & 0xFFFFFFFF == weapon then return true end
    until GetGameTimer() > stop
    return false
end

-- In a thread; `weapon` is the item's hash (0..0xFFFFFFFF). The usual way first, then by the item.
local function draw(weapon)
    SetCurrentPedWeapon(PlayerPedId(), weapon, true, 0, false, false)
    if inHand(weapon, 600) then return true end
    if type(DrawPedWeapon) ~= 'function' then return false, 'unsupported' end  -- an older client
    local ok, why = DrawPedWeapon(PlayerPedId(), weapon)
    if not ok then return false, why end
    return inHand(weapon, 1000)
end
```

- `true` means that the game was asked, not that the weapon is in the hand: read `GetCurrentPedWeapon` a moment later.
- When the player carries several items of that weapon, each call starts at the next one, so asking again is worth it.
- It gives nothing: a weapon the player does not carry answers `not carried`. Give it first with `GiveWeaponToPed`.

### World markers

`CreateWorldMarker` draws the game's own marker in the world: a shape on the ground or in the air that stays where it is
while the camera moves, with nothing to redraw each frame. Game build 1.0.2.1 has three types for it:

| Type | Hash | Shape | Rotation to use |
|---|---|---|---|
| `markertype_arrow` | `0x0C5B4035` | The race chevron | `0, 0, 0` stands; `rotx = 180` points down, to float above a place; `rotx = 90` lies flat |
| `markertype_cylinder` | `0x94FDAE17` | A tube, open at the top, that fades out upwards | `0, 0, 0`, standing on the ground |
| `markertype_ring` | `0xEC032ADD` | A flat ring with a hole in the middle | `0, 0, 0` lies flat on the ground; `rotx = 90` stands it up, half buried at ground height |

```lua
local TUBE, RING = 0x94FDAE17, 0xEC032ADD

-- A blue tube, 1.2 m wide and 0.5 high, on the ground under `at` (a vector3).
local function tubeAt(at)
    local found, ground = GetGroundZFor_3dCoord(at.x, at.y, at.z + 0.35)
    local z = (found and ground or at.z - 0.85) + 0.05
    return CreateWorldMarker(TUBE, at.x, at.y, z, 0.0, 0.0, 0.0, 1.2, 1.2, 0.5, 'COLOR_BLUE', 220)
end

RegisterCommand('markertest', function()
    local id, reason = tubeAt(GetEntityCoords(PlayerPedId(), true))
    if not id then return print('no marker: ' .. reason) end
    SetTimeout(10000, function() DeleteWorldMarker(id) end)
end, false)
```

- **Size:** `scalex` and `scaley` are the width, `scalez` the height. On a tube, a `scalez` of `0.05` leaves a thin circle
  on the ground, `0.2` a circle with a low glow, `0.5` to `1` a tube. A ring takes the same number for all three; `0.5`
  to `3` was tried.
- **Colour:** a name of the game's, not an RGB value. Seen in the game: `COLOR_RED`, `COLOR_GREEN`, `COLOR_BLUE`,
  `COLOR_YELLOW`, `COLOR_ORANGE`, `COLOR_PURPLE`, `COLOR_PINK`, `COLOR_WHITE`, `COLOR_OBJECTIVE` (a pinkish red) and
  `COLOR_GREYLIGHT`.
- **Height:** a marker does not drop to the ground by itself. Far away the ground may not be loaded yet, and
  `GetGroundZFor_3dCoord` finds nothing: draw it at a guessed height and measure again when the player is closer. A marker
  stays level, so on a slope one side goes into the ground.
- **A type the game does not have gives a handle too, and draws nothing.** The game answers id `0` for it, and VI:MP only
  takes a negative id as refused. A handle does not prove that a type exists; `vimp.log` shows the id
  (`marker: type 0x... -> id 0`) for the first markers of a session.
- **Limits:** 32 markers a resource and 48 in all. One marker a place, only for the places near the player, is enough for
  shops, garages and job points.
- To move or recolour one, delete it and make another.

The other marker structures the game has, and the type names that do not exist in it, are in
[notes/WORLD-MARKERS.md](notes/WORLD-MARKERS.md).

### 3D interaction prompts and list menus (client Lua)

The natives make the prompts and menus (`AddInteractionOption`, `OpenListMenuAtCoords`...). These add what they lack:
plain text, the key, and hiding the game's own prompts.

- `SetPlayerActionLabelText(action, text)` sets a literal UTF-8 label on a prompt.
- `GetPlayerActionInput(action)` returns its two input ids, or `nil`. `SetPlayerActionInput(action, input[, input2])`
  changes them. On game build 1.0.2.1: 109 is E, 155 is Q, 205 is F, 268 is R and 416 is G.
- `SetPlayerActionsByNameHidden(nameHash[, hidden])` hides the game's own prompts of that name (`false` shows them) and
  returns how many there are now, or -1 when unsupported. Call it again for prompts the game makes later.
- `InsertListMenuItemText(text[, visible[, enabled[, selectable[, index]]]])` adds an item to the list menu that is open.
  The three booleans are `true` by default, and `index` -1 (the default) is the end.

The setters and `InsertListMenuItemText` return `true`, or `false, reason`: `invalid_handle` and `invalid_text` as for
map blips, `not_found` (no such action now), `no_list_mgr` (the game has no list menu yet), `unsupported` (another game
build, or a call faulted earlier) and `game_fault`. When a resource stops, the inputs it changed and the prompts it hid
go back to what the game had.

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
- Both functions also accept a PNG of your resource, by its path: `CreateMapCategory("bank", "Bank", "icons/bank.png")`.
  List the file in `files {}` of the manifest. Up to 1024 pixels a side and 1 MiB. It is fitted into the space of the
  game's own icons, keeping its proportions. Draw it white on a clear background: the game tints it like its own
  icons, also when the tab is selected. For a picture in colour, add `SetMapCategoryIconColor(id, 0xFFFFFF)`.
  At most 64 different pictures fit in one session. Reasons: `picture_missing` (no such file in the resource),
  `invalid_picture` (not a PNG, or too large), `picture_limit`, `picture_refused` (the game made no texture) and
  `picture_unavailable` (this build of the game is not supported, or a call faulted earlier). An older client answers
  `invalid_icon`.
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
  groups' blips. Focusing a group previews its blips, and opening it lists them under the group's name. Groups cannot
  contain other groups.
- `AddMapHeading(parentId, label)` inserts a section heading in a custom tab or group. Rows follow insertion
  order. Empty tabs, groups and sections are skipped.
- `SetBlipMapGroup(handle, parentId)` moves a blip to one custom tab or group. Pass `nil` explicitly to
  unassign it. Each blip can have one custom parent. The Personal list and minimap are independent.
- `SetMapCategoryVisible(id, boolean)` shows or hides a custom tab or group. For the built-in IDs
  `personal`, `story`, `robberies`, `activities`, `vehicles`, `weapons`, `clothing` and `food`, `true` clears
  only your resource's hide request. Keep at least one populated tab visible.
- `RemoveMapCategory(id)` removes a custom tab or group and its contents. The blips themselves remain.
  Stopping the resource releases its categories and hide requests.

- `SetMapElementVisible(element, boolean)` hides or shows a part of the map's own screen that a server may not use:
  `"brief"` (the Brief page), `"progress"` (the Progress page) or `"cash"` (the money at the top right). With both
  pages hidden, the buttons that switch pages go too. `true` clears only your resource's request, and so does stopping
  it. It applies from the next time the map opens.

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
| `unknown_element` | `SetMapElementVisible` has no element by that name. |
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

Client Lua can draw text, rectangles and slanted plates over the game (the `voice` resource's HUD uses it). Always on.

| Function | Arguments | Returns |
|---|---|---|
| `DrawVimpText(text, x, y, size, font, colour, alpha, align)` | UTF-8 text, position, size, `"plain"`, RGB, opacity, alignment | — |
| `MeasureVimpText(text, size, font)` | Same text, size and font as above | Width in design pixels |
| `DrawVimpRect(x, y, width, height, colour, alpha)` | Top-left position, dimensions, RGB, opacity | — |
| `DrawVimpPlate(x, y, width, height, colour, alpha)` | Top-left position, dimensions including the slanted right end, RGB, opacity | — |
| `GetVimpDrawSize()` | none | Width and height of the game window in design pixels |

Coordinates and dimensions are 1080p design pixels from the top left; the core applies the current `ui_scale`
and window height. Positions may be -8192 to 8192; dimensions 0 to 8192; text size 6 to 200. Colour is an
integer `0xRRGGBB`, alpha is 0–1, and text alignment is 0 (left), 1 (centred), or 2 (right). Text is at most
256 bytes and cannot contain NUL; `"plain"` is the only supported font. Text uses the same Segoe UI path as
chat, not a texture per string; measurement is an approximation of its width.

Plates too narrow for their slanted end are drawn as rectangles; zero width or height draws nothing. On older
clients, check `if DrawVimpPlate then ... end` before calling it.

The window is 1920 by 1080 design pixels only at 16:9 with `ui_scale` 1: at 0.75 it is 2560 by 1440, and an
ultrawide one is wider. Measure from `GetVimpDrawSize()` to stay at the right or bottom edge. Older clients do not
have it: `local w, h = 1920, 1080; if GetVimpDrawSize then w, h = GetVimpDrawSize() end`.

The three draws and the measurement share a limit of 256 per frame across resources; exceeding it or passing
invalid arguments raises a Lua error. Draws are submitted in call order after the built-in HUD and voice UI, before settings and the F8
console. They are hidden with the HUD while the pause menu is up. Draw again each frame: queued draws are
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

### Resource settings in F2

Client Lua can add personal preferences to the in-game settings menu (Shift + F2):

```lua
local showPanel = true
if RegisterVimpSetting and GetVimpSetting then
    RegisterVimpSetting("show_panel", "Show panel", "boolean", showPanel)
    showPanel = GetVimpSetting("show_panel")
    AddEventHandler("onVimpSettingChanged", function(name, value)
        if name == "show_panel" then showPanel = value end
    end)
end
```

`RegisterVimpSetting(name, label, kind, default)` registers a row owned by the calling resource. Currently
`kind` must be `"boolean"` and `default` a Lua boolean. Names are 1–48 ASCII letters, digits, `_` or `-`;
labels are 1–64 bytes of valid UTF-8 without control characters. Duplicate names in one resource, invalid
arguments, and more than 16 settings per resource or 128 overall raise a Lua error. The same name in different
resources is independent. `GetVimpSetting(name)` returns a boolean and raises an error if not registered.

The saved value, if present, takes precedence over the default. The `onVimpSettingChanged(name, value)` local
event is delivered only to the owning resource on the script tick after a player changes the row; it is not
sent on registration. Resources can also read the current value at any time with `GetVimpSetting`. Changes use
the resource's local KVP storage, not `vimp.ini`, and are saved on the regular KVP flush or resource stop.
Keys beginning `__vimp_setting:` are reserved for these settings and cannot be accessed through the KVP API.
Resources already using that prefix must migrate their keys to another prefix before updating clients.
Guard the functions as in the example when supporting older clients that do not provide this API.
Rows and pending changes disappear when a resource stops or the client disconnects; restarting the resource
registers its rows again and restores the saved values. They do not appear in the launcher. Settings are preferences, not an authorization or trust boundary.

---

## Native UI prompts (`UiPrompt*`)

GTA VI renders bottom-right interaction prompts only if their group is added to the prompt manager every frame. `vimp.dll` automatically places every prompt registered by a client script into VI:MP's group, draws it each frame, and deletes a resource's prompts when that resource stops:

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
| `RegisterRawNuiCallback(name, fn)` | `name: string`, `fn(request, cb)` | — | Handles raw NUI requests. `request` has `method`, `path` (including query), `headers`, `rawHeaders`, `body` (bytes), and optional `resource`. Reply with `cb({status=200, headers={}, body=''})`; fields are optional. Requires an updated page helper. |
| `UnregisterRawNuiCallback(name)` | `name: string` | — | Removes all callbacks registered for that type, including normal callbacks and callback types. |
| `SetNuiFocus(keyboard, cursor)` | `keyboard: boolean`, `cursor: boolean` | — | Gives keyboard and/or mouse input to the NUI overlay. |
| `SetNuiZindex(index)` | `index: signed 32-bit integer` | — | Sets the calling resource's page layer independently of input focus; guard the call on older clients. See [NUI layering](NUI.md#resource-page-layering). |
| `SetNuiFocusKeepInput(keep)` | `keep: boolean` | — | Cursor-only (`SetNuiFocus(false, true)`) keeps full raw game keyboard movement; keyboard focus keeps `RegisterKeyMapping` and voice PTT active. |
| `IsNuiFocused()` | — | `boolean` | True if any NUI page holds focus. |
| `IsNuiFocusKeepingInput()` | — | `boolean` | True if keep-input is active. |
| `GetNuiCursorPosition()` | — | `x: int, y: int` (**px**) | Cursor position in game client-area pixels. |
| `SetCursorLocation(x, y)` | `x, y: number` (**normalized `0.0..1.0`**) | `boolean` | Moves cursor while game or NUI is foreground. |

### Pages in the world (DUI)

`CreateDui`, `DestroyDui`, `IsDuiAvailable`, `GetDuiHandle`, `SetDuiUrl`, `SendDuiMessage`, `SendDuiMouseMove`,
`SendDuiMouseDown`, `SendDuiMouseUp` and `SendDuiMouseWheel` are FiveM's. In place of its runtime textures,
`SetVimpDuiOnEntity(dui, entity)` shows the page on an object's screen, and `SetVimpDuiTexture(dui, width, height)` in
a render target of the script. An example, the limits and what of FiveM's cannot be offered:
[NUI.md](NUI.md#pages-in-the-world-dui).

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
- `navigator.mediaDevices.getUserMedia(...)` → the microphone or the webcam, once the player allows it for this server and resource ([NUI.md](NUI.md#microphone-and-webcam)). `getDisplayMedia` is always refused.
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
| `MumbleDoesChannelExist(ch)` / `MumbleCreateChannel(ch)` | `ch: integer` | Channels are numbers that need no making: every one from `0` up exists, and creating one does nothing. |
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
- **`GetRawMouseWheelDelta()`:** VI:MP client extension. Returns vertical wheel notches this tick (up positive, down negative, possibly fractional). Reads do not consume input. Returns zero when the game lacks focus, the keyboard is taken or a NUI cursor is active. Requires in-game input routing. With a visible menu, use the page's `wheel` event.
- **`RegisterRawKeymap(name, onDown, onUp, vkCode)`:** binds direct press/release callbacks on a Windows virtual-key code (e.g. `0x4B` for `K`).
- **`IsRawKeyDown(vk)`, `IsRawKeyPressed(vk)`, `IsRawKeyReleased(vk)`, `IsRawKeyUp(vk)`:** a virtual key's state, read once a frame from the first call on, by the same rule as above (pressed and released are true for one frame). **`DisableRawKeyThisFrame(vk)`** hides a key from those four until the next frame and says whether it is down; the game still gets it. **`IsDisabledRawKeyDown(vk)`** and the other three `IsDisabledRawKey*` still see it. A key outside 1 to 255 gives `false`.
- **`local held, tapMs = GetVimpMovementInput(vkCode)`** (client Lua): reads this tick's state of a movement key registered by this resource with `RegisterRawKeymap`. Supported keys are W, A, S, D, Q, E, Space, Ctrl, Shift and Alt (use the generic modifier codes). While the in-game page system is running, a press and release between two polls returns its duration in milliseconds, summed up to 100 ms per tick. Use this duration **instead of** the frame duration for a tap. A held key returns `true, 0`. Read after `Wait(0)` in a frame loop. Repeated reads there see the same sample. Inside a raw key callback other keys may still have their previous values. Other keys and blocked input return `false, 0`. On clients without the in-game window message path, only held keys work. Check that the function exists on older builds. Raw callbacks are unchanged.
- **`SetGameKeyboardBlocked(on)`** (VI:MP): while `true` the game reads no keyboard (and not the pad's d-pad, A and B), every frame until `false` or the resource stops; keys bound with `RegisterKeyMapping` / `RegisterRawKeymap` still work. For a page that takes only the cursor (`SetNuiFocusKeepInput(true)` + `SetNuiFocus(false, true)`, so the game window stays in front and nothing hitches) but must not let the player walk or shoot while it is up. It blocks the keyboard only: for the mouse, add `SetGameMouseBlocked(true)`.
- **`local lx, ly, rx, ry = GetGamepadAxes()`** (client Lua) reads the left and right sticks from the same merged controller as `GetGamepadButtons()`. Each axis ranges from -1 to 1 with positive X to the right and positive Y up. Apply a dead zone in your resource. A focused page can read the sticks even when game actions are disabled. An unfocused game or a disconnected controller returns `nil`. Check for the function on older clients.
- **`GetGamepadButtons()`** (VI:MP): the controller's buttons as XInput's `wButtons` bits (`XINPUT_GAMEPAD_*`: d-pad up `0x1`, down `0x2`, left `0x4`, right `0x8`, Start `0x10`, Back `0x20`, LB `0x100`, RB `0x200`, A `0x1000`, B `0x2000`, X `0x4000`, Y `0x8000`), or `nil` when no controller is connected or the game is not in front. Every pad the client reads, merged (XInput pads, and under larp the SDL ones, PlayStation pads included), never blocked: it works while a page holds the keyboard, when the game's d-pad, A and B are blocked and `IsControlPressed` sees nothing. Poll it each frame to drive a menu with the pad. `pad=` in `vimp.ini` does not apply to it.
- **`SetGameMouseBlocked(on)`** (VI:MP): while `true` the game reads no mouse: the camera does not turn, and clicks and the wheel do not reach it, from the next frame until `false` or the resource stops. The page's own cursor keeps moving. A page that holds the cursor *without* `SetNuiFocusKeepInput` gets this without asking; call it for a page that keeps the game's input (`SetNuiFocusKeepInput(true)` + `SetNuiFocus(false, true)`, with `SetGameKeyboardBlocked(true)` for the keys) or for a resource that drags or aims with the mouse itself. VI:MP filters what the game reads: its raw mouse (`GetRawInputData`, `GetRawInputBuffer`) and its button polls (`GetAsyncKeyState`), in the game's and the layer's modules; `vimp.log` says which of these the game used and what was held back ([NUI.md](NUI.md#in-game-mode-always-on), point 4). Guard the call (`if SetGameMouseBlocked then ... end`) for older clients.
- **`SetGameInterfaceOption(option, value)`** (VI:MP): holds one option of the player's own Interface settings (Settings > UI) while the resource runs. The player cannot change it meanwhile, and their own choice comes back with `nil`, when the resource stops or when they leave. Returns `true`, or `false` and `unknown option`, `invalid value` or `not available` (an older client). `true` means it was asked: only game build 1.0.2.1 is changed. When two resources hold the same option, the latest to ask wins; both come before the server's `vimp_game_*` packs.

  ```lua
  -- the game's compass only for who carries one
  SetGameInterfaceOption('compass', hasCompass and 'on' or 'off')
  ```

  | Values | Options |
  |---|---|
  | `'on'`, `'off'` (or `true`, `false`) | `vitals`, `wanted_stars`, `alerts`, `money`, `vehicle_info`, `weapon_preview`, `ammo`, `threats`, `damage_zones`, `interaction_markers`, `gps_route`, `altimeter`, `center_dot`, `hit_markers`, `aim_messages`, `area_discovery`, `area_name`, `street_names`, `news_feed`, `criminal_profile`, `relationship`, `help_messages`, `tips`, `objective`, `mission_updates`, `phone_notifications`, `progress`, `activity_scoreboard`, `activity_messages`, `activity_timer`, `controls`, `minigame_interface`, `corner_interactions`, `persistent_controls` |
  | the same, or `0` to `2` as the game numbers them (`0` is always on; for the compass `1` is dynamic, `2` off) | `minimap`, `compass`, `gps_next_turn`, `world_markers`, `door_markers` |
  | `0` default, `1` large | `minimap_size`, `reticle_size` |
  | `0` to `3` (the place in the menu's list, from 0) | `reticle_shape`, `trajectory` (`'off'` is its last one, always off) |

  The options that help to read the screen (language, text size, colours, subtitles) are left out on purpose.

### Keys reserved by VI:MP / game layers (avoid binding these in resources)

| Key | Used by |
|---|---|
| `F5` – `F10` | Game layer (larp / VODKA modes, cursor lock, camera, performance panel, settings) |
| The key left of 1 (`` ` ``, `OEM_3`, on a US keyboard; `º` or `\|`, `OEM_5`, on a Spanish one) | The native console, where the server allows it ([`vimp_dev_tools`](SERVER-API.md)); elsewhere the key is free |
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
| `gameEventTriggered` | `(name: string, args: table)` | Damage, deaths and getting into a vehicle, as FiveM scripts expect them. See [Game events](#game-events). |

`CancelEvent()` inside a handler cancels the event, and `WasEventCanceled()` after a `TriggerEvent` says whether a handler did.

### Game events

`gameEventTriggered` has FiveM's name and arguments, but not its source: GTA V raises it from its own network events, and VI:MP makes it from the damage it knows of. Two events exist, and the same code works in Lua, JavaScript (where `args` starts at 0) and C#.

**`CEventNetworkEntityDamage`**: a player or a person was hurt or died. The places are those of FiveM since GTA V's build 2189:

| `args` (Lua) | What it holds |
|---|---|
| `[1]` | The victim's ped. |
| `[2]` | Who did it: a ped, or a vehicle if the game says so of a death. `-1`: nobody, or not known. |
| `[6]` | `1` if the victim died, else `0`. |
| `[7]` | The weapon's hash, signed as `GetHashKey` gives it. `0`: a vehicle, or not known. Hashes are GTA VI's, not GTA V's. |
| `[12]` | `1` for fists or a melee weapon. |
| `[14]` | **VI:MP only:** the damage in health points (`0` in the death of another player, or of a person of another player's game). |
| `[3]` `[4]` `[5]` `[8]` to `[11]` `[13]` | Always `0`: GTA VI gives nothing for them. |

**`CEventNetworkPlayerEnteredVehicle`**: `args[1]` is the player (an index, for `GetPlayerServerId`) and `args[2]` the vehicle. It fires when the player starts using the vehicle, for you and for the players near you.

```lua
AddEventHandler('gameEventTriggered', function(name, args)
    if name ~= 'CEventNetworkEntityDamage' then return end
    local victim, attacker, died, weapon = args[1], args[2], args[6] == 1, args[7]
    if died and victim == PlayerPedId() then
        print(('killed by %s with 0x%08X'):format(attacker, weapon & 0xFFFFFFFF))
    end
end)
```

What differs from FiveM:

- **Vehicles and objects raise nothing** when they are damaged, and there is no `CEventNetworkVehicleUndrivable` nor any other `CEvent...`. On the server, `vehicleDamageEvent` tells of windows and tyres.
- For another player the death is an event of its own, after the one of the hit that caused it. The killer is whoever hit them last in the 10 seconds before, as in the server's `playerDied`.
- Another player's losses with nobody behind them (a fall, a person's shot) raise an event only when they die.
- When a person or the police hurt you, the attacker is `-1` and the weapon `0` until the hit that kills you. The same goes for people hurt by other people.
- A person your game runs is put on you only when the game's own record says you hurt them. That record stays: once you have hurt someone, another loss of 2 or more just after a shot, blow or car of yours near them counts as yours too. When they die, the attacker is whoever the game says killed them.
- Another player's game tells the server of its hits. A person it kills in its own game is told here with attacker `-1`.
- Hits a server script refused in `weaponDamageEvent` raise nothing.
- Other players' damage needs a server that knows `HELLO_DAMAGE`. With an older one you get your own losses, those of the people your game runs, and the vehicles.
- It comes from the players' games: do not pay out or punish on it alone.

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
| `cl_drawperf`, `perfgraph`, `netgraph` | optional `0 \| 1` | Performance strip, performance graphs and network graphs ([CONSOLE.md](CONSOLE.md#performance-and-network-overlays)). |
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

Only on your own PC's server or one that allows them ([`vimp_dev_tools`](SERVER-API.md)).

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
| `/time [HH[:MM] \| day \| night \| dawn \| dusk]` | Prints or sets your local clock. Where the server (`vimp_world`) or a resource sets the time, it only prints it. |
| `/kill` | Kills your character to respawn. |
| `/ping` | Shows your round-trip latency (**ms**) to the server. |
| `/fps` | Prints FPS; run again to toggle the on-screen FPS counter. |

*(Any server command with the same name takes priority over a built-in local chat command.)*

---

## Client settings (`vimp.ini`)

Located in `%APPDATA%\ViMP\client\vimp.ini`, one for every game layer (see `client/vimp.ini.example` for the full annotated list). Most settings can also be changed live in-game via **F2** or the launcher's Settings tab:

### Connection, scripts & UI

| Key | Default | Units / values | Description |
|---|---|---|---|
| `server` | `127.0.0.1:7788` | `host:port` | Target `vimp-server` address. |
| `name` | *(PC name)* | string | Player display name. |
| `scripts` | `1` | `0` \| `1` | `0` refuses all server-sent client Lua scripts and NUI pages. |
| `js` | `0` | `0` \| `1` | `1` runs the resources' client JavaScript, in V8, from the release's runtimes zip ([JAVASCRIPT.md](JAVASCRIPT.md#the-runtimes-zip)). |
| `personal_pages` | `1` | `0` \| `1` | Enable/disable personal HUD pages from `resources.vimp.app`. |
| `theme` | *(last installed)* | name \| `none` | Active personal UI color theme. |
| `console` / `console_key` | `1` / `F8` | bool / key | Enable/key for the F8 developer console. |
| `menu_key` | `F2` | key | Opens the launcher in the game; with Shift, the settings menu. |
| `players_key` | `F3` | key | Player list key (the list is on while the server runs `playerlist`). |
| `debug` / `debug_key` | `0` / `F11` | bool / key | Debug panel & test commands toggle/key. |
| `prompt_debug` | `0` | `0` \| `1` | Log native prompt diagnostics and label hashes. |
| `tag_range` | `150` | **m** | How far overhead name tags are seen. |
| `ui_scale` | `1` | `0.5..3.0` | Built-in and resource drawing UI scale factor. |
| `notices` | `1` | `0` \| `1` | Top-left connection/drop notices. |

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
| `sync_log` / `sync_stats` | `1` / `0` | bool | Periodic sync telemetry lines in `vimp.log`. |

What a player does to the others, and what the others do to them (hits, shots, deaths, explosions, vehicles, clothes,
the time and the weather), is not a setting of the player's: it is always on, or the server's to say. So is the world
going on under the pause menu.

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
