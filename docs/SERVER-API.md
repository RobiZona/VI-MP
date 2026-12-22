# Server Reference (API, Events, Commands & Configuration)

Complete reference for developing and operating VI:MP servers (`vimp-server`).

VI:MP stays neutral as a multiplayer platform: the server provides networking, synchronization, isolation (routing buckets & distance culling), ACE permissions, a CfxLua 5.4 scripting host, SQLite storage, and diagnostics (`resmon`). Gameplay rules, economies, jobs, menus, and custom chat belong in server resources. Built-in defaults (such as built-in HUD elements or `/pvp` commands) can be disabled from `server.cfg` so your resources own the full experience.

Interactive searchable reference for all API functions and GTA VI natives: **[vimp.app/natives](https://vimp.app/natives)**.
For client-side scripting, NUI, voice, game natives, and F8 console tools, see [CLIENT-API.md](CLIENT-API.md) and [NATIVES.md](NATIVES.md).

## Contents

- [Scripting runtime & `fxmanifest.lua`](#scripting-runtime--fxmanifestlua)
- [Server & shared Lua API](#server--shared-lua-api)
- [Server events](#server-events)
- [Server console & chat commands](#server-console--chat-commands)
- [ACE permissions](#ace-permissions)
- [`server.cfg` convars reference](#servercfg-convars-reference)
- [Optional default resources](#optional-default-resources)

---

## Scripting runtime & `fxmanifest.lua`

Every resource runs in its own isolated **CfxLua (Lua 5.4 + LuaGLM)** state:

- **Extra FiveM syntax:** compound assignments (`+=`, `-=`, `..=`), safe navigation (`a?.b`), `/* */` block comments, backtick compile-time JOAAT hashes (`` `INPUT_ENTER` ``), and `in` table unpacking.
- **Native vectors:** `vector2(x, y)`, `vector3(x, y, z)`, `vector4(x, y, z, w)`, and `quat(w, x, y, z)` are first-class Lua types (`type(v) == 'vector3'`, `#v` magnitude in meters, `v.xy` swizzling) serialized natively across `msgpack`, `json`, events, exports, and state bags.
- **Serialization:** global `msgpack` (`pack`, `unpack`, `pack_args`, `unpack_args`) and `json` (`encode`, `decode`).
- **JavaScript:** server scripts run in Node.js with FiveM's server JS API when `set vimp_js 1` is in `server.cfg` (off by default; [JAVASCRIPT.md](JAVASCRIPT.md)). Otherwise `.js` scripts are skipped with a warning.
- **C#:** server assemblies (`.net.dll`) run in .NET 10 with FiveM's server C# API when `set vimp_csharp 1` is in `server.cfg` (off by default; [CSHARP.md](CSHARP.md)). Otherwise they are skipped with a warning.

### Resource layout (`fxmanifest.lua`)

Place resources inside `resources/` (or nested `[category]/` folders). Both `fxmanifest.lua` and legacy `__resource.lua` are parsed. Globs (`*`, `?`, `**`) are supported in script and file lists:

```lua
fx_version 'cerulean'
game 'gta5'

name 'my-gamemode'
author 'Your Name'
version '1.0.0'

dependencies {
    'oxmysql',
}

shared_scripts {
    'shared/*.lua',
}

server_scripts {
    '@oxmysql/lib/MySQL.lua',
    'server/**/*.lua',
}

client_scripts {
    'client/*.lua',
}

ui_page 'web/index.html'

files {
    'web/**/*',
    'config.json',
}

server_export 'getPlayerProfile'
export 'openMenu'
```

- Cross-resource `@resource/path.lua` includes are supported when a script loads **on the server**. Client scripts
  must be packaged in their own resource; a cross-resource entry in `shared_scripts` only works on the server.
  [Resource Doctor](HOSTING.md#resource-doctor-opt-in) flags these client entries before startup.
- `server_export 'fn'` and `export 'fn'` automatically register the matching global function as an export.

---

## Server & shared Lua API

### Scheduler & promises (shared)

| Function | Arguments & units | Returns | Notes |
|---|---|---|---|
| `CreateThread(fn)` / `Citizen.CreateThread(fn)` | `fn: function` | — | Runs coroutine immediately until its first `Wait` or return. |
| `CreateThreadNow(fn)` / `Citizen.CreateThreadNow(fn)` | `fn: function` | — | Runs immediately (alias of `CreateThread`). |
| `Wait(ms)` / `Citizen.Wait(ms)` | `ms: number` (**ms**) | — | Yields coroutine for at least `ms` milliseconds (`0` = next tick). Must be called inside a thread. |
| `SetTimeout(ms, fn)` / `Citizen.SetTimeout(ms, fn)` | `ms: number` (**ms**), `fn: function` | `timerId: integer` | Schedules one-shot callback in a new coroutine. |
| `ClearTimeout(timerId)` / `Citizen.ClearTimeout(timerId)` | `timerId: integer` | — | Cancels a pending timeout. |
| `promise.new()` | — | `promise` | Methods: `p:resolve(v)`, `p:reject(err)`, `p:next(fn)`. |
| `Citizen.Await(p)` | `p: promise` | `any` | Yields thread until `p` resolves; raises on reject. |
| `Citizen.Trace(text)` / `RconPrint(text)` | `text: string` | — | Prints directly to server console/log. |

### Events & network events

| Function | Side | Arguments & units | Returns | Notes |
|---|---|---|---|---|
| `AddEventHandler(name, fn)` | Shared | `name: string`, `fn: function` | `cookie: table` | Runs `fn` in its own coroutine. |
| `RemoveEventHandler(cookie)` | Shared | `cookie: table` | — | Unregisters handler. |
| `RegisterNetEvent(name [, fn])` | Shared | `name: string`, `fn?: function` | `cookie \| nil` | Required before a client may trigger `name` with `TriggerServerEvent`. Aliases: `RegisterServerEvent`, `AddNetEventHandler`. |
| `TriggerEvent(name, ...)` | Shared | `name: string`, `...: any` | — | Dispatches locally to all server resources (msgpack-copied). |
| `TriggerEventInternal(name, payload)` | Shared | `name: string`, `payload: string` | — | Pre-packed msgpack local event. |
| `CancelEvent()` | Server | — | — | Cancels current cancelable event (`chatMessage`, `weaponDamageEvent`, `playerConnecting`, or local `TriggerEvent`). |
| `WasEventCanceled()` | Server | — | `boolean` | True if a handler canceled the last `TriggerEvent`. |
| `GetInvokingResource()` | Shared | — | `string \| nil` | Calling resource name, or `nil` for same resource / host. |
| `TriggerClientEvent(name, target, ...)` | Server | `name: string`, `target: integer` (`-1` = all), `...: any` | — | Reliable network event to one or all clients. `'chat:addMessage'` also prints in VI:MP's built-in chat (truncated at 150 chars). |
| `TriggerClientEventInternal(name, target, payload, len)` | Server | `name`, `target`, `payload: string`, `len: integer` (**bytes**) | — | Pre-packed reliable client event. |
| `TriggerLatentClientEvent(name, target, bps, ...)` | Server | `name`, `target`, `bps: integer` (**bytes/sec**, `0` = 25,000), `...: any` | — | Streams large payloads in chunks without stalling poses or normal events. |
| `TriggerLatentClientEventInternal(name, target, payload, len, bps)` | Server | `name`, `target`, `payload`, `len` (**bytes**), `bps` (**bytes/sec**) | — | Pre-packed latent client event. |

### Exports (shared)

- **Declare:** `exports('getBalance', function(playerId) return 500 end)` (or `server_export 'getBalance'` in `fxmanifest.lua`).
- **Invoke:** `exports.economy:getBalance(source)` or `exports['economy']:getBalance(source)`.
- **Bridge compatibility:** `exports()` automatically registers `__cfx_export_<resource>_<name>` so bridge resources posing as another framework work unchanged.
- Exported functions may call `Wait()`, and Lua functions/callbacks can be passed across resource boundaries as function references.
- An export or a passed function that waits still gives its results to the caller: a caller in a thread waits for them, a JavaScript or C# caller gets a promise or task. As in FiveM, a caller outside a thread (such as the top of a script file) cannot wait and gets the `__cfx_async_retval` table instead.

### State bags

| API | Side | Arguments & units | Returns | Notes |
|---|---|---|---|---|
| `GlobalState.<key>` / `GlobalState:set(k, v, replicated)` | Shared | `k: string`, `v: any`, `replicated?: boolean` | — | On server, `GlobalState.k = v` replicates automatically to all clients. |
| `Player(id).state` | Shared | `id: integer` | state bag | Bag name `player:<id>`. Removed automatically after `playerDropped`. The server sets `platform` to `"ps5"` for a player on a PS5 ([PS5.md](PS5.md)); nil on PC. |
| `Entity(id).state` | Shared | `id: integer` (network ID) | state bag | Bag name `entity:<id>`. A client must not pass a local gameplay handle. |
| `GetStateBagValue(bag, key)` | Shared | `bag: string`, `key: string` | `any \| nil` | Reads and unpacks a bag key. |
| `SetStateBagValue(bag, key, payload, len, replicated)` | Shared | `bag`, `key`, `payload`, `len` (**bytes**), `replicated: boolean` | — | Low-level pre-packed setter. |
| `StateBagHasKey(bag, key)` | Shared | `bag: string`, `key: string` | `boolean` | Checks key presence without unpacking. |
| `GetStateBagKeys(bag)` | Server | `bag: string` | `string[]` | Lists all keys in the bag. |
| `AddStateBagChangeHandler(keyFilter, bagFilter, fn)` | Shared | `keyFilter: string \| nil`, `bagFilter: string \| nil`, `fn(bag, key, val, reserved, replicated)` | `cookie: integer` | `nil` or `''` matches any key/bag. |
| `RemoveStateBagChangeHandler(cookie)` | Shared | `cookie: integer` | — | Removes state bag listener. |
| `GetPlayerFromStateBagName(bag)` | Shared | `bag: string` | `integer` | Extracts `id` from `'player:<id>'`, or `0`. |
| `GetEntityFromStateBagName(bag)` | Shared | `bag: string` | `integer` | Extracts the **network ID** from `'entity:<id>'`, or `0`; does not check if the entity still exists. |
| `GetEntityHandleFromStateBagName(bag)` | Shared | `bag: string` | `integer` | Resolves a canonical `'entity:<id>'` to a currently tracked entity: its local gameplay handle on the client, its network ID on the server. Returns `0` for an invalid bag, a removed entity, or a client replica that is not present yet or is out of scope. |
| `GetEntityStateBagNameFromHandle(entity)` | Shared | `entity: integer` (gameplay handle on client; network ID on server) | `string \| nil` | Resolves the current entity's canonical bag name, or `nil` when the entity does not exist or is not shared. Does not create a bag. |

On the server these helpers use the script-side entity snapshot. A new entity may first resolve on the next
server tick. Bag names contain a network ID, not a generation: resolve at the point of use rather than keeping
a name as proof that an entity still has the same identity.

Both explicit resolvers are available in Lua, JavaScript and C#. They resolve the current mapping, not an entity's history.
Resolve again after yielding; do not cache handles across a stream-out or a reused network ID.

### Players, entities & isolation (routing buckets)

| Function | Arguments & units | Returns | Notes |
|---|---|---|---|
| `GetPlayers()` | — | `string[]` | Connected player server IDs as strings (`{'1', '2'}`). |
| `GetNumPlayerIndices()` | — | `integer` | Connected player count. |
| `GetPlayerFromIndex(index)` | `index: integer` (0-based) | `string \| nil` | Player server ID at index. |
| `DoesPlayerExist(id)` | `id: integer \| string` | `boolean` | True if player is connected. |
| `GetPlayerName(id)` | `id: integer \| string` | `string \| nil` | Player display name. |
| `GetPlayerIdentifiers(id)` | `id: integer \| string` | `string[]` | Ordered list: `license:<key>`, `license2:<key>`, `vimp:<name>`, `discord:<id>` (only a linked player's, checked: [DISCORD.md](DISCORD.md)), `ip:<addr>`, `uid:<n>` (the number the player keeps on this server, [HOSTING.md](HOSTING.md#kick-and-ban); from `playerJoining` on, not while connecting). Works inside `playerConnecting`. |
| `GetPlayerIdentifier(id, index)` | `id`, `index: integer` (0-based) | `string \| nil` | Single identifier (`0` is `license:<key>`). |
| `GetNumPlayerIdentifiers(id)` | `id` | `integer` | Identifier count. |
| `GetPlayerIdentifierByType(id, kind)` | `id`, `kind: 'license' \| 'license2' \| 'vimp' \| 'discord' \| 'ip' \| 'uid'` | `string \| nil` | Preferred way to fetch `license:...`. |
| `GetPlayerEndpoint(id)` / `GetPlayerEP(id)` | `id` | `string \| nil` | Remote UDP address (`ip:port`). |
| `GetPlayerPed(id)` | `id` | `integer` | On server, equals the player's entity/server ID. |
| `DoesEntityExist(ent)` | `ent: integer` | `boolean` | True for connected players or tracked vehicles/NPCs. |
| `GetEntityCoords(ent)` | `ent: integer` | `vector3` (**meters**) | Last reported world position, or `vector3(0, 0, 0)`. |
| `GetEntityType(ent)` | `ent: integer` | `integer` | `1` a person (a player or an NPC), `2` a vehicle, `0` nothing. |
| `IsPedAPlayer(ped)` | `ped: integer` | `boolean` | True for a player, false for an NPC. |
| `GetEntityHeading(ent)` | `ent: integer` | `number` (**radians**) | As the game gives it to a client script; `math.deg(h) % 360` for degrees. |
| `GetEntityModel(ent)` | `ent: integer` | `integer` (**64-bit key**) | As the client's `GetEntityModel`; `('0x%016X'):format(...)` is the form `playerModelChanged` gives. `0` until its game said it. A `BigInt` in JavaScript when it passes 2^53; C#'s `API.GetEntityModel` keeps the low 32 bits, `Function.Call<ulong>(Hash.GET_ENTITY_MODEL, ent)` gives the whole key. |
| `GetEntityHealth(ent)` | `ent: integer` | `integer` | A person's health, `0` when dead. `0` for a vehicle. |
| `GetSelectedPedWeapon(ped)` | `ped: integer` | `integer` (hash) | The weapon in hand, to compare with `GetHashKey('WEAPON_...')`; `WEAPON_UNARMED` with empty hands, `0` when not known. |
| `GetVehiclePedIsIn(ped [, last])` | `ped: integer`, `last?: boolean` | `integer` (`0` if none) | The vehicle it sits in; with `last`, the one it was in before that. A seat the server refused (taken, or too far from the player) does not count. |
| `GetVehicleNumberPlateText(veh)` | vehicle network id | `string` or `nil` | The current plate, or nil if unknown. An owner's report is untrusted. Never use a plate as proof of ownership or a persistent vehicle id. |
| `SetVehicleNumberPlateText(veh, text)` | vehicle network id, 1–8 ASCII letters, digits or internal spaces | `boolean` | Accepts a server assignment even in `entityCreated`. Letters become uppercase. The value survives handover and re-entry until the vehicle is removed or another server assignment replaces it. A true result means queued for this vehicle, with immediate script readback. It does not confirm rendering. A recycled id cannot inherit the queued write. |
| `GetPedInVehicleSeat(veh, seat)` | `veh: integer`, `seat: integer` (`-1` the driver) | `integer` (`0` if free) | Who sits there. |
| `NetworkGetEntityOwner(ent)` | `ent: integer` | `integer` | The player whose game drives the entity; `-1` when the server keeps it, `0` when there is no such entity. |
| `GetEntityRotation(ent)` | `ent: integer` | `vector3` (**radians**) | Pitch, roll and heading, as the client's `GetEntityRotation(ent, 2)`. A person only has a heading. |
| `GetEntityVelocity(ent)` | `ent: integer` | `vector3` (**m/s**) | Along the world's axes. Zero for a vehicle the server keeps (its owner left), and for anything whose game has sent no position for 2 s. |
| `GetEntitySpeed(ent)` | `ent: integer` | `number` (**m/s**) | As its game says it: `* 3.6` for km/h, `* 2.236936` for mph. `playerMoveSuspicious` is the server's own check, made from positions. |
| `IsPedInAnyVehicle(ped)` | `ped: integer` | `boolean` | True when `GetVehiclePedIsIn(ped)` gives a vehicle. |
| `IsPedRagdoll(ped)` | `ped: integer` | `boolean` | False for a player who is dead or sits in a vehicle: its game says that instead. |
| `GetPedSourceOfDeath(ped)` | `ped: integer` | `integer` | While a player is dead, the player credited with it (as `playerDied` says it); `0` for nobody, or an NPC. |
| `GetPedCauseOfDeath(ped)` | `ped: integer` | `integer` (hash) | The weapon of that kill, to compare with `GetHashKey('WEAPON_...')`; `0` for a vehicle, or when nobody is credited. |
| `GetVehicleEngineHealth(veh)` / `GetVehicleBodyHealth(veh)` | `veh: integer` | `number` (`0.0` to `1.0`) | `1.0` is whole, as the client's, and what a vehicle has until its game says otherwise. `0.0` when there is no such vehicle. |
| `GetVehicleDoorStatus(veh, door)` | `veh: integer`, `door: integer` (`0` to `5`) | `integer` | `7` fully open, else `0`: games do not say that a door is half open. |
| `GetVehicleDoorLockStatus(veh)` | `veh: integer` | `integer` | `2` locked, `1` not locked, `0` not known. |
| `IsVehicleTyreBurst(veh, wheel)` | `veh: integer`, `wheel: integer` (`0` to `5`) | `boolean` | A third argument (`completely`) is ignored: games only say that a tyre is burst. |
| `IsVehicleSirenOn(veh)` | `veh: integer` | `boolean` | |
| `GetVehicleLightsState(veh)` | `veh: integer` | `boolean, integer, integer` | Whether the lights are known, then `1` or `0` for the lights and for the high beams. An array in JavaScript, two `ref bool` in C#. |
| `GetAllVehicles()` | — | `integer[]` | Network IDs of all synced vehicles (`kind == 2`). |
| `GetAllPeds()` | — | `integer[]` | Network IDs of all player and NPC peds in the current server entity snapshot. For connected players only, use `GetPlayers()`. |
| `GetGamePool(poolName)` | `string` | `integer[]` | `CPed` and `CVehicle` return fresh lists equivalent to `GetAllPeds()` and `GetAllVehicles()`. Other names return an empty list; the server does not track pickup or ambient prop handles. |
| `NetworkDoesNetworkIdExist(netId)` | `netId: integer` | `boolean` | True if tracked by the server entity registry. |
| `NetworkGetEntityFromNetworkId(netId)` / `NetworkGetNetworkIdFromEntity(ent)` | `id: integer` | `integer` | Identity mapping on server. |
| `SetPlayerRoutingBucket(id, bucket)` | `id`, `bucket: integer` (default `0`) | — | Isolates player into dimension `bucket`. Proximity voice stays in it too; voice channels and targeted players do not (`docs/VOICE.md`). |
| `GetPlayerRoutingBucket(id)` | `id` | `integer` | Current routing bucket. |
| `SetEntityRoutingBucket(netId, bucket)` | `netId: integer`, `bucket: integer` | — | Isolates synced entity into `bucket`. |
| `GetEntityRoutingBucket(netId)` | `netId: integer` | `integer` | Entity's current routing bucket. |
| `DropPlayer(id, reason)` | `id`, `reason: string` | — | Kicks player immediately. |
| `SetPlayerDisplayName(id, name)` | `id`, `name: string` (at most 32 bytes; `''` resets) | — | The name the others see on that player: name tag, player list, `players.json` (a roleplay character's name). `GetPlayerName`, identifiers, the log and bans keep the name the player connected with. |
| `TempBanPlayer(id, reason)` | `id`, `reason: string` | — | Bans player for **10 minutes** (saved to `bans.json`). |
| `MumbleSetPlayerMuted(id, muted)` | `id`, `muted: boolean` | — | Server-mutes player's Opus voice routing. |
| `MumbleIsPlayerMuted(id)` | `id` | `boolean` | Reads the shared server voice mute for the current connection, including changes from other resources. False if disconnected; reusing the player ID does not carry the mute over. |
| `SetPlayerChatMuted(id, muted)` | `id: integer`, `muted: boolean` | `boolean, error?` | VI:MP: queues a mute of ordinary chat until unmuted or disconnect. Returns false and an error for an invalid or disconnected player or invalid boolean. A queued request may later fail if the player leaves; the server logs that failure. Does not affect voice or custom resource communication. |
| `VimpModeratePlayerChat(actor, id, muted)` | `actor: integer`, `id: integer`, `muted: boolean` | `boolean, error?` | VI:MP: queues the same operation with admin feedback and logging when it is applied; actor 0 is the console. The bundled admin resource uses this. |
| `VimpAllowTeleport(playerId, ms)` | `playerId: integer`, `ms: integer` (1–60000) | `boolean, error?` | VI:MP: queues a grace period for movement reports and resets the player's sample. Call before requesting a resource-initiated teleport. A queued request may later fail if the player leaves; the server logs that failure. |

When a removal reaches the script runtime, the entity and its current and historical seat references
are retired before the next snapshot. If the server reuses the network ID, the next entity does not
inherit that seat history.

### Zones: colshapes (shared)

A colshape is a zone that tells when something enters or leaves it, so a resource needs no loop that measures distances. The same functions and events are on the server and in the game, in Lua, JavaScript and C#. On the server:

```lua
local garage = CreateColshapeCylinder(215.0, -810.0, 30.0, 6.0, 4.0)
AddEventHandler('onColshapeEnter', function(entity, shape)
    if shape == garage and IsPedAPlayer(entity) then print(GetPlayerName(entity) .. ' is at the garage') end
end)
```

| Function | Arguments & units | Returns | Notes |
|---|---|---|---|
| `CreateColshapeCircle(x, y, radius)` | **meters** | `integer` | Flat: any height is inside. |
| `CreateColshapeSphere(x, y, z, radius)` | **meters** | `integer` | |
| `CreateColshapeCylinder(x, y, z, radius, height)` | **meters**, `z` the middle | `integer` | |
| `CreateColshapeCuboid(x, y, z, width, depth, height)` | **meters**, the middle and whole sizes | `integer` | `width` along x, `depth` along y. Not turned. |
| `CreateColshapeRectangle(x, y, z, width, depth, heading)` | **meters**, `heading` in **radians** | `integer` | Turned as `GetEntityHeading`: `depth` runs the way an entity with that heading looks. Flat: any height is inside, `z` is only kept. |
| `CreateColshapePolygon(minZ, maxZ, points)` | **meters**, `points: number[]` (`{ x1, y1, x2, y2, x3, y3, ... }`, 3 points or more) | `integer` | |
| `DeleteColshape(shape)` | `shape: integer` | — | No `onColshapeExit` for what was inside. |
| `DoesColshapeExist(shape)` | `shape: integer` | `boolean` | |
| `IsColshapeCircle(shape)`, `...Sphere`, `...Cylinder`, `...Cuboid`, `...Rectangle`, `...Polygon` | `shape: integer` | `boolean` | Which kind it is. |
| `GetColshapeCircleData(shape)`, `...SphereData`, `...CylinderData`, `...CuboidData`, `...RectangleData` | `shape: integer` | `true`, then the numbers it was made with, in that order | `false` alone when there is none of that kind. |
| `GetColshapePolygonData(shape)` | `shape: integer` | `true, minZ, maxZ` | `false` alone when it is no polygon. |
| `IsPointInsideColshape(shape, x, y, z)` | `shape: integer`, **meters** or a `vector3` | `boolean` | Answers at once, whatever the entity types. |
| `SetColshapeEntityType(shape, type, on)` | `type: integer`, `on: boolean` | — | A new colshape sees every type; `false` leaves one out. VI:MP knows three: `11` a player, `6` an NPC, `0` a vehicle of any class. The other numbers up to `13` are kept and match nothing. |
| `IsColshapeEntityTypeSet(shape, type)` | `type: integer` | `boolean` | |
| `GetEntitiesInRadius(x, y, z, radius, type, sort, models)` | **meters**, `type: 1` people, `2` vehicles; `models?: integer[]` as `GetEntityModel` gives them | `integer[]` | No colshape needed. Always the nearest first, whatever `sort` says. Objects (`3`) are not known: an empty list. In the game, a model's `GetHashKey('dinghy')` works too. |

| Event | Arguments | When |
|---|---|---|
| `onColshapeEnter` | `(entity, shape)` | An entity is inside and was not at the last check. Also what was already there when the colshape was made. |
| `onColshapeExit` | `(entity, shape)` | It was inside and is not any more: it moved out, it is gone (its player left, the vehicle was deleted), or its type was turned off. |

- A create function returns `-1` when the zone cannot be: a size of zero or less, a number missing, not a number or infinite. An id that cannot be one is no colshape, never an error.
- Every resource gets the events of every colshape: compare `shape` with yours. A colshape goes with the resource that made it. The server's and each game's are apart, with their own ids.
- **The server** checks at each tick, on the last positions the games sent: a player that crosses a small zone between two positions is not seen in it. Routing buckets do not count: compare `GetEntityRoutingBucket(entity)` when it matters.
- **A game** checks 20 times a second, and knows its own player, the other players, and the vehicles and NPCs that VI:MP shares around it. When it makes a player's copy again, the copy has a new handle: the old one exits and the new one enters.
- A position is what a player's game says, and a modified one can lie. Before a zone gives money or items, check on the server what the player did to earn it; `playerMoveSuspicious` reports impossible speeds.

### Commands, ACE & convars

| Function | Side | Arguments & units | Returns | Notes |
|---|---|---|---|---|
| `RegisterCommand(name, fn [, restricted])` | Shared | `name: string`, `fn(src, args, raw)`, `restricted?: boolean` | — | If `restricted`, requires ACE `command.<name>`. Published in `/info.json` for client Tab completion. |
| `ExecuteCommand(line)` | Shared | `line: string` | — | Runs as `resource.<name>` (requires ACE) after current script yields/returns. |
| `ExecutePlayerCommand(playerId, line)` | Server | `playerId: integer`, `line: string` | `boolean` | **VI:MP extension:** runs a command as `playerId` with their ACE permissions (for custom chat resources). |
| `GetRegisteredCommands()` | Server | — | `{name, resource, arity}[]` | All resource-registered commands. |
| `GetResourceCommands(res)` | Server | `res: string` | `{name, resource, arity}[]` | Commands registered by `res`. |
| `IsPrincipalAceAllowed(principal, object)` | Server | `principal: string`, `object: string` | `boolean` | Evaluates ACE rules for a principal. |
| `IsPlayerAceAllowed(playerId, object)` | Server | `playerId: integer`, `object: string` | `boolean` | Evaluates ACE rules for a player. |
| `IsAceAllowed(object)` | Server | `object: string` | `boolean` | Checks active `source` player (`> 0`) or `resource.<name>`. |
| `GetConvar(name, def)` / `GetConvarInt` / `GetConvarFloat` / `GetConvarBool` | Shared | `name: string`, `def` | typed value | `GetConvarBool` is true only for `'true'` or `'1'`. |
| `SetConvar(name, value)` | Server | `name: string`, `value: any` | — | Live server convar (`vimp_autoreload`, `vimp_time`, `vimp_weather`, `rateLimiter_*`, etc.). |
| `SetConvarReplicated(name, value)` / `SetConvarServerInfo` | Server | `name: string`, `value: any` | — | Updates and replicates convar to every client. |
| `AddConvarChangeListener(filter, fn)` | Shared | `filter: string \| nil` (`*` wildcards), `fn(name)` | `cookie: integer` | Fires when matching convar changes. |
| `RemoveConvarChangeListener(cookie)` | Shared | `cookie: integer` | — | Removes convar listener. |

### Storage: KVP, files & SQLite (`VimpDbQuery` / `oxmysql`)

All server KVP and SQL calls share one local SQLite file (`vimp.db` beside `server.cfg`; change with `set vimp_db "data/game.db"` or `set vimp_db off` for in-memory):

| Function | Arguments & units | Returns | Notes |
|---|---|---|---|
| `SetResourceKvp(k, v)` / `SetResourceKvpInt` / `SetResourceKvpFloat` | `k: string`, `v` | — | Scoped per resource; committed immediately (`*NoSync` aliases and `FlushResourceKvp` supported). |
| `GetResourceKvpString(k)` / `GetResourceKvpInt` / `GetResourceKvpFloat` | `k: string` | `string\|nil` / `int` / `float` | Reads KVP for current resource. |
| `DeleteResourceKvp(k)` | `k: string` | — | Deletes key (`DeleteResourceKvpNoSync` alias). |
| `StartFindKvp(prefix)` / `FindKvp(h)` / `EndFindKvp(h)` | `prefix: string` / `h: integer` | `handle` / `key\|nil` | Prefix iteration over server KVP keys. |
| `LoadResourceFile(res, path)` | `res: string`, `path: string` | `string \| nil` | Reads relative file inside resource folder. |
| `SaveResourceFile(res, path, data, len)` | `res`, `path`, `data: string`, `len: integer` (**bytes**, `-1` = all) | `boolean` | Writes inside started resource folder (no `..`). Avoid saving into your own folder with `vimp_autoreload 1`. |
| `VimpDbQuery(sql [, params])` | `sql: string`, `params?: table` (`?` list or `@name`/`:name` map) | `rows, cols` or `{affectedRows, insertId, changedRows}` | **VI:MP extension:** synchronous SQLite with automatic translation of common MySQL DDL/DML (`AUTO_INCREMENT`, `INSERT IGNORE`, `ON DUPLICATE KEY UPDATE`, `NOW()`, etc.). Raises on error. |
| `VimpDbTransaction(queries [, sharedParams])` | `queries: table`, `sharedParams?: table` | `ok: boolean, err?: string` | **VI:MP extension:** atomic multi-statement SQLite transaction. |

For FiveM resources expecting `oxmysql` / `mysql-async`, ensure the bundled `oxmysql` resource before dependent resources and include `'@oxmysql/lib/MySQL.lua'` in `server_scripts`.

**One database for every resource.** All resources share `vimp.db`, as they would share one MySQL database: a resource can read and change another resource's tables. A query may hold several statements, so a resource's install `.sql` runs whole (`DROP TABLE IF EXISTS ...; CREATE TABLE ...; INSERT ...`, comments included); several statements take no parameters, and the answer is the last one's. MySQL lines with no meaning here are skipped (`SET NAMES`, `SET SQL_MODE`, `USE`, `CREATE DATABASE`, `LOCK TABLES`), `SET FOREIGN_KEY_CHECKS` becomes `PRAGMA foreign_keys`, and `START TRANSACTION` becomes `BEGIN`. PRAGMAs work. A trigger in SQLite's form (`CREATE TRIGGER ... BEGIN ...; END`) is one statement, `;` inside included; MySQL's `DELIMITER` is not supported.

MySQL's `\0` escape in a quoted string becomes an embedded NUL in the SQLite text value, not SQL `NULL` or the characters `\0`. This works in queries and in `CREATE TABLE` defaults. SQLite does not allow an expression default in `ALTER TABLE ... ADD COLUMN` on an existing populated table; add the column and backfill it separately if you need this value.

Which resources run, and what their SQL does, is the server owner's call. A resource that pastes a player's text into its SQL is open to SQL injection, as on FiveM: pass a player's text as a parameter (`?` or `@name`), never pasted into the SQL.

**What a resource's SQL may not do** (`vimp_db_strict`, on by default) is only what reaches past the database's tables:

- **No `ATTACH`, `DETACH` or `VACUUM`**: they open or write other files on the machine (`VACUUM INTO` writes a copy anywhere).
- **No `load_extension`**: it runs code from a file.
- **No `vimp_kvp`**: that table holds every resource's KVP. Each resource reads its own through the KVP natives. A trigger on it (TEMP included) is refused; a view or trigger that reaches it fails when it runs. `PRAGMA writable_schema`, which would get around this, is refused too.

A refused query raises an error that names `vimp_db_strict`. `set vimp_db_strict 0` in `server.cfg` allows all of it again, for a resource that needs it.

### HTTP requests (server)

| Function | Arguments | Returns | Notes |
|---|---|---|---|
| `PerformHttpRequest(url, cb, method, data, headers, options)` | `url: string` (`http://` or `https://`), `cb: function`, `method?: string` (`'GET'`), `data?: string` (`''`), `headers?: table`, `options?: { followLocation = true }` | — | As on FiveM. `cb(status, body, headers, errorData)` runs later, in a thread of its own (it may `Wait`). |
| `PerformHttpRequestAwait(url, method, data, headers, options)` | the same, without `cb` | `status, body, headers, errorData` | Inside a thread (`CreateThread`), as on FiveM. |

- An answer from 200 to 399: `status, body, headers` (`errorData` nil). From 400 up: `status`, `body` nil, `headers`, and `errorData` the answer's body (`HTTP <status>` when it has none). No answer (no such host, refused, timed out): `0, nil, {}` and why.
- A request that cannot go (not `http(s)://`, a method that is not a word, 256 already waiting) calls back at once with `0, nil, {}, 'Failure handling HTTP request'`, as FiveM does.
- The server never waits for it: the system's `curl` sends it (Windows' own, in System32; on Linux, `curl` must be installed), 8 at a time, 30 s at most, an answer of 16 MiB at most. A header with a line break in it is left out.
- Any resource may call any address, as on FiveM: which resources run is the server owner's call.

### Resources & utilities (shared)

`GetCurrentResourceName()`, `GetResourceState(res)`, `GetResourcePath(res)`, `GetNumResources()`, `GetResourceByFindIndex(i)`, `GetNumResourceMetadata(res, key)` *(server)*, `GetResourceMetadata(res, key, i)` *(server)*, `IsDuplicityVersion()`, `IsVimp()` *(VI:MP extension — returns `true`)*, `GetGameName()` *(returns `'fivem'` by default)*, `GetGameTimer()` *(uptime in **ms**)*, `GetHashKey(s)` / `joaat(s)` *(32-bit JOAAT hash)*.

`GetVimpServerTime()` *(VI:MP extension)* gives the **shared clock** in ms: the server's own clock, which every
connected client also follows. `GetGameTimer()` is each side's own uptime, so a time sent from the server means
nothing to a client's `GetGameTimer()`; a `GetVimpServerTime()` value means the same moment on both sides.

| Side | Value | Accuracy |
|---|---|---|
| Server | ms since `vimp-server` started (the clock in `PONG`, `WELCOME` and pose times, [PROTOCOL.md](PROTOCOL.md)) | exact |
| Client | the same clock, estimated from the pings; `nil` until the first answer | see [Shared server clock](CLIENT-API.md#shared-server-clock) |

```lua
-- server: everyone starts at the same moment, 3 s from now
TriggerClientEvent('race:start', -1, GetVimpServerTime() + 3000)
```

It works the same from JavaScript (`GetVimpServerTime()`, a number, `null` when unknown) and C#
(`API.GetVimpServerTime()`, a `long?`). Not defined on older servers and clients: guard with
`if GetVimpServerTime then ... end`.

On the server, the resource list includes both running resources and installed resources from the last discovery
scan, sorted by name with zero-based indexes. `GetResourceState` returns `started`, `stopped`, or `missing` and
`GetResourcePath` also resolves installed stopped resources. Starting an installed resource can discover it before
the next refresh. Client-side resource discovery is unchanged.

---

## Server events

| Event | `source` | Cancelable | Arguments & units | Description |
|---|---|---|---|---|
| `playerConnecting` | temp ID | Yes | `(name, setKickReason, deferrals)` | Connection gate before join. `deferrals`: `.defer()`, `.update(msg)`, `.presentCard(card)` *(plain `fallbackText` or TextBlocks, no actions)*, `.done(rejectReason?)`, `.handover()`. |
| `playerJoining` | player ID | No | `(oldTempId: string)` | Player entered the session. |
| `playerDropped` | player ID | No | `(reason: string)` | Player disconnected; state bag still readable during handler. |
| `chatMessage` | player ID | Yes | `(playerId, playerName, message)` | Non-command chat line. `CancelEvent()` suppresses global broadcast. |
| `weaponDamageEvent` | attacker ID | Yes | `(senderId, data)` | Validated player-on-player hit. `data = { hitGlobalId, hitGlobalIds, weaponType, weaponDamage, willKill }`. `CancelEvent()` blocks hit delivery. |
| `playerEnteredScope` | `nil` | No | `(playerId, forPlayerId)` | `playerId` entered `forPlayerId`'s scope (`vimp_range`, same bucket). |
| `playerLeftScope` | `nil` | No | `(playerId, forPlayerId)` | `playerId` left `forPlayerId`'s scope or bucket. |
| `onColshapeEnter`, `onColshapeExit` | — | No | `(entity, shape)`: see [Zones](#zones-colshapes-shared). |
| `entityCreated` | owner ID | No | `(entityNetId, ownerId, kind)` | Synced entity claimed (`kind`: `2` = vehicle, `3` = NPC ped). |
| `playerModelChanged` | player ID | No | `(playerId, modelHex, prevModelHex)` | **VI:MP:** 64-bit hex model keys (`"0x..."`, prev is all zeros initially). |
| `entityModelChanged` | owner ID | No | `(entityNetId, ownerId, kind, modelHex, prevModelHex)` | **VI:MP:** non-player entity model reported/changed. |
| `playerWeaponChanged` | player ID | No | `(playerId, weaponHex)` | **VI:MP:** player's held weapon changed (`"0x0000000000000000"` = unarmed). |
| `playerDied` | player ID | No | `(playerId, killerId, weaponHash)` | **VI:MP:** player died (`killerId` = credited player within 10 s, or `0`; `weaponHash` 0 = a vehicle). |
| `playerRevived` | player ID | No | `(playerId)` | **VI:MP:** player respawned/revived. |
| `weaponDropped` | player ID | No | `(dropId, playerId, weaponHex, ammo, x, y, z)` | **VI:MP:** ground weapon drop created (`x, y, z` in **meters**). |
| `weaponPickedUp` | player ID | No | `(dropId, playerId)` | **VI:MP:** player picked up drop `dropId`. |
| `weaponDropGone` | `nil` | No | `(dropId)` | **VI:MP:** drop expired or evicted without pickup. |
| `onResourceStarting` | `nil` | Yes | `(resourceName: string)` | Before starting the resource. An already running server resource may call `CancelEvent()` synchronously to keep it stopped. |
| `onResourceListRefresh` | `nil` | No | `()` | Fired once after each `refresh` updates the known server resource list. Does not start or stop anything. |
| `onServerResourceStart` / `onResourceStart` | `nil` | No | `(resourceName: string)` | Resource started. |
| `onServerResourceStop` / `onResourceStop` | `nil` | No | `(resourceName: string)` | Resource stopping (before Lua state closes). |

---

## Server console & chat commands

### Server console commands (stdin / terminal)

Commands typed in the `vimp-server` window run with `source = 0` and full permissions:

| Command | Arguments | What it does |
|---|---|---|
| `start <resource>` | resource name | Starts resource (and missing dependencies first). |
| `stop <resource>` | resource name | Stops resource (and dependents first), closes Lua state on server & clients. |
| `restart <resource>` | resource name | Hot-reloads files and `fxmanifest.lua` from disk without disconnecting players. |
| `ensure <resource>` | resource name | Starts if stopped, restarts if running. |
| `refresh` | — | Re-scans `resources/` for newly added folders. |
| `profiler` | `record <frames>` \| `record start` \| `record stop` \| `view` \| `save <name>` | Records what each resource's scripts run, tick by tick ([profiler](CONSOLE.md#profiler)). |
| `resmon` | — | Prints CPU time (**ms/s**, peak **ms**) and Lua memory (**KB/MB**) per resource. |
| `say <text>` | chat message | Broadcasts a `(server)` chat line to all players. |
| `kick <id> [reason]` | player ID or `uid:<n>` | Disconnects player. Also usable from chat with ACE `command.kick`. |
| `ban <id\|identifier> [minutes] [reason]` | ID, `uid:<n>` (also of a player who is not on) or `license:...`, `0` = permanent | Bans player/identifier and writes `bans.json`. ACE `command.ban`. |
| `unban <identifier\|#n>` | identifier or `#id` | Lifts ban(s). ACE `command.unban`. |
| `banlist` | — | Lists active bans. ACE `command.banlist`. |
| `record <id> [file]` \| `record stop [id]` \| `record list` | player ID, file name | Records what that player's game sends (and their car) into `recordings/<file>.vrec`, for `vimp-bot --replay` ([RECORDING.md](RECORDING.md)). From chat, `/record` records yourself. ACE `command.record`. |
| `license_links` | — | Lists licenses linked to a per-server key ([SERVER-KEYS.md](SERVER-KEYS.md)). ACE `command.license_links`. |
| `license_link <now> <old>` | two licenses | The player who has license `now` comes in as `old` from their next join. ACE `command.license_link`. |
| `license_unlink <license>` | license | Frees a linked license (a player who changed PC links again). ACE `command.license_unlink`. |
| `worldtime <HH:MM>` | 24-hour time | Sets synced world clock across all clients. ACE `command.worldtime`. |
| `worldweather <id\|none\|auto>` | weather ID (e.g. `am_sunny`, `am_rain`) | Overrides synced weather (`auto` resumes cycle). ACE `command.worldweather`. |
| `worldscale <ms>` | **ms** per game minute (`2000` default, `0` frozen) | Sets clock speed across all clients. ACE `command.worldscale`. |

### Built-in player chat commands

| Command | Active when | What it does |
|---|---|---|
| `/passive [status]` | the `pvp` resource runs | Toggles passive mode (no player damage given or received). |
| `/pvp [status]` | the `pvp` resource runs | Leaves passive mode / shows PvP status. |
| `/team <1-8 \| 0>` | `vimp_pvp teams` & the `pvp` resource | Joins team `1..8` (friendly fire off) or `0` (no team). |

These three are registered by the default `pvp` resource (`VimpPvpCommand(playerId, line)`); remove it from `server.cfg` to reclaim the names for your own resources. Any server resource registering a command with the same name as a built-in admin command (`kick`, `ban`, etc.) takes precedence.

`VimpSetGlobalBlips(on)` (server Lua): every player on everyone's map, not only those in `vimp_range` (`true`), or
back to range only (`false`). The default `playerblips` resource calls it with `Config.Global` from its `config.lua`;
it only has an effect while `playerblips` runs, and stopping that resource turns it off.

---

## ACE permissions

Configure permissions in `server.cfg` using standard FiveM ACE directives:

```cfg
# Grant a group access to all commands (including kick, ban, restart, resmon)
add_ace group.admin command allow

# Or grant individual commands
add_ace group.mod command.kick allow
add_ace group.mod command.ban allow
add_ace group.mod command.resmon allow

# Grant a resource permission to call ExecuteCommand('restart ...')
add_ace resource.myadmin command.restart allow

# Assign a player by their persistent VI:MP license identifier
add_principal identifier.license:0123456789abcdef group.admin
```

Directives supported: `add_ace <principal> <object> allow|deny`, `remove_ace`, `add_principal <child> <parent>`, `remove_principal`.

A player is checked against all their principals, including `player.<id>` and their identifiers. A matching
deny on any principal or inherited group overrides all matching allows, including allows on a parent object.

---

## `server.cfg` convars reference

Directives: `ensure <res>`, `start <res>`, `stop <res>`, `set <k> <v>` (server only), `setr <k> <v>` (replicated to clients), `sets <k> <v>` (public server list metadata), `exec <file.cfg>`, `endpoint_add_udp "0.0.0.0:7788"`.

### General, identity & masterlist

| Convar | Default | Units / values | Description |
|---|---|---|---|
| `sv_hostname` | `"VI:MP"` | string | Server name shown in launcher and masterlist. |
| `sv_maxclients` | `32` | players (`>= 1`) | Maximum concurrent players. |
| `sv_password` | *(empty)* | string | Require password on join. |
| `sv_master` | `0` | `0` \| `1` | `1` publishes heartbeats to the public masterlist. |
| `sv_masterUrl` | `https://masterlist.vimp.app/heartbeat` | URL | Custom masterlist heartbeat endpoint. |
| `vimp_resources` | `./resources` | path | Override resources directory (CLI `--resources` wins). |
| `vimp_db` | `vimp.db` | path \| `off` | SQLite database file beside `server.cfg` (`off` = in-memory). |
| `vimp_server_keys` | `1` | `1` \| `0` | Per-server keys ([SERVER-KEYS.md](SERVER-KEYS.md)): `0` ignores the key at the end of HELLO, as an older server does. Read at start. |
| `vimp_db_strict` | `1` | `1` \| `0` | `0` lets a resource's SQL ATTACH, DETACH and VACUUM files, call `load_extension`, set `PRAGMA writable_schema` and reach `vimp_kvp` ([Storage](#storage-kvp-files--sqlite-vimpdbquery--oxmysql)). Read at start. |
| `vimp_autoreload` | `0` | `0` \| `1` | Watches started resources and hot-restarts 300 ms after file edits. |
| `vimp_js` | `0` | `0` \| `1` | `1` runs the resources' server JavaScript in Node.js ([JAVASCRIPT.md](JAVASCRIPT.md)). Read when each resource starts. |
| `vimp_js_node` | `node\node.exe` beside `vimp-server`, else `node` | path | Another Node.js program (18 or newer). |
| `vimp_csharp` | `0` | `0` \| `1` | `1` runs the resources' server C# in .NET ([CSHARP.md](CSHARP.md)). Read when each resource starts. |
| `vimp_dotnet` | `dotnet\dotnet.exe` beside `vimp-server`, else `dotnet` | path | Another .NET program (10 or newer). |
| `vimp_csharp_host` | `cs\CitizenFX.Core.Server.dll` | path | The C# host, when it is not in a `cs` folder beside `vimp-server`. |
| `vimp_min_client_version` | `server` | `server` \| `off` \| `x.y.z` | Minimum allowed client version (`server` = require this server's version). |

### Scope, world, clock & weather

| Convar | Default | Units / values | Description |
|---|---|---|---|
| `vimp_range` | `300` | **meters** (`50..1000`) | Interest culling radius within which players see each other. |
| `vimp_stream_max_file_mb` | `64` | MB | Largest single file a resource's `stream/` folder may publish (docs/MAPS.md). |
| `vimp_stream_max_total_mb` | `2048` | MB | Largest total of streamed files the server publishes. |
| `vimp_spawn` | *(game default)* | `x,y,z[,heading]` (**m**, **deg**) | Freeroam initial spawn coordinates. |
| `vimp_world_mode` | `empty` | `empty` \| `local` | Replicated (`players_only`): `empty` clears ambient game NPCs/traffic; `local` keeps each client's local world. |
| `vimp_world` | `on` | `on` \| `off` | Enables server-synced clock, weather, and explosion broadcast. |
| `vimp_time` | `12:00` | `HH:MM` \| `real` \| `off` | Initial clock time, real UTC+offset clock, or per-client clock. |
| `vimp_time_scale` | `2000` | Integer **ms** per game minute (`0..65535`; `0` = frozen) | Fixed clock speed; see day-length examples below. |
| `vimp_time_utc_offset` | `0` | **hours** | UTC offset when `vimp_time` is `real`. |
| `vimp_weather` | `am_sunny` | weather ID, weighted list (`id:weight,...`), or `none` | Synced weather or weather cycle (e.g. `am_sunny:30, am_clouds:10, am_rain:2`). |
| `vimp_weather_cycle` | `30` | **minutes** | Interval between weather changes in a list. |
| `vimp_weather_random` | `on` | `on` \| `off` | Weighted random vs sequential cycle order. |
| `vimp_weather_blend` | `30` | **seconds** (`0` = instant) | Weather transition blend duration on clients. |
| `vimp_big_map_key` | *(none)* | key name (`M`) | Opens and closes the game's full map on every client (game 1.0.2.1 only); a player's own `big_map_key` in `vimp.ini` wins. |
| `vimp_map_reveal` | *(not set: each player's `map_reveal`)* | `on` \| `off` | Lifts (`on`) or keeps (`off`) the fog over the whole map on every client (game 1.0.2.1 only); once set, it overrides the player's `map_reveal`. |

For a fixed `vimp_time`, one game day lasts `vimp_time_scale * 24 / 1000` real minutes:
`2000` gives 48 minutes (the default), `4000` gives 96, and `6000` gives 144. To choose another
length, multiply the desired real minutes by 125/3 and round to an integer from 1 to 65535; `0`
instead freezes the clock. For example, `set vimp_time_scale 4000` in `server.cfg` selects a
96-minute day. Changes through `SetConvar` or `worldscale 4000` take effect while running; a
scale change keeps the current hour and minute but resets the seconds. `vimp_time real` uses
real time regardless of this scale; `off` leaves each game to its own clock. Changing the scale
in either mode preserves that mode and saves the scale for the next fixed clock. Participating
clients receive the server's clock and scale via WORLD, though actual in-game convergence also
depends on the client and any resource controlling time.

### Gameplay rules & disabling built-in UI (platform neutrality)

Servers building their own UI or combat systems can turn off VI:MP's built-in elements individually or all at once:

| Convar | Type | Default | Values | Description |
|---|---|---|---|---|
| `vimp_pvp` | `set` | `on` | `on` \| `opt-in` \| `teams` \| `off` | Built-in player damage rule. |
| `vimp_jacking` | `set` | `on` | `on` \| `off` | Allow pulling another player out of a vehicle seat. |
| `vimp_weapon_drops` | `set` | `on` | `on` \| `off` | Synced ground weapon drops on death/drop. |
| `vimp_features` | (automatic) | from the resources | names with commas, or `none` | Replicated by the server itself: which of `chat`, `playerlist`, `playernames`, `playerblips` are on for every client (a started resource of that name, or `provide`). Not for `server.cfg`. |
| `vimp_builtin_ui` | `setr` | `on` | `on` \| `off` | Turn **all** built-in VI:MP HUD elements off on clients. |
| `vimp_ui_tags` | `setr` | `on` | `on` \| `off` | Built-in overhead player name tags. |
| `vimp_ui_players` | `setr` | `on` | `on` \| `off` | Built-in player list (F3). |
| `vimp_ui_notices` | `setr` | `on` | `on` \| `off` | Built-in corner notices. |
| `vimp_ui_chat` | `setr` | `on` | `on` \| `off` | Built-in chat box. |
| `vimp_ui_badge` | `setr` | `on` | `on` \| `off` | Built-in connection badge. |
| `vimp_ui_drops` | `setr` | `on` | `on` \| `off` | Built-in ground weapon drop labels. |
| `vimp_game_hud` | `setr` | `on` | `on` \| `off` | `off`: GTA's own player vitals, wanted stars, alerts, money, vehicle, weapon, ammo, threat and damage displays are hidden. The player's Interface settings read Off on this server and come back when they leave. Game build 1.0.2.1 only. |
| `vimp_game_navigation` | `setr` | `on` | `on` \| `off` | `off`: GTA's minimap, compass, GPS directions, in-world markers, door and interaction indicators are hidden (same way). |
| `vimp_game_notifications` | `setr` | `on` | `on` \| `off` | `off`: GTA's HUD notifications are hidden: area and street names, news feed, criminal profile, relationship, help, tips, objective, missions, phone (same way). |
| `vimp_game_progress` | `setr` | `on` | `on` \| `off` | `off`: GTA's progression notifications and the activities' scoreboard, center messages and timer are hidden (same way). |
| `vimp_game_controls` | `setr` | `on` | `on` \| `off` | `off`: GTA's on-screen control prompts are hidden: in-game, mini-game, bottom-right and persistent (same way). |
| `vimp_personal` | `setr` | `1` | `1` \| `0` | Allow or disallow players' personal HUD pages (`resources.vimp.app`). |
| `vimp_nui_devtools` | `setr` | `on` | `on` \| `off` | `off`: the F8 console's `nui_devtools` opens DevTools on the server's pages only for a player its access lists allow `vimp.nui_devtools` (`add_ace group.admin vimp.nui_devtools allow`), and the page window starts without `VIMP_NUI_DEVTOOLS` and `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` (one already running from an earlier server keeps them until the game restarts). A player's game can always be changed: this stops casual copying of the pages. |

### Entity synchronization

The game's own people on foot are shared between players, always: where two players' areas meet, the game of the
player with the lower id makes the people and the other game removes its own and shows those copies, so nobody sees
them twice (`docs/PROTOCOL.md`, "The game's own people"). Traffic and parked cars follow the same rule, with
`traffic_radius` (150 m) + 25 m as each game's keep range: the same parked car is not shown twice on the same spot.
`vimp_npc_sync`, `vimp_traffic_sync` and `vimp_parked_sync` are ignored. Handing people or cars over to another player
is not available for now: `vimp_npc_handover`, `vimp_npc_in_vehicles` and `vimp_traffic_handover` are ignored (the
server logs a line if one is set). Players, their vehicles and what scripts create are shared as before.

| Convar | Default | Units / values | Description |
|---|---|---|---|
| `vimp_npc_max` | `24` | peds (`1..64`) | Max NPCs one player may claim at once. |
| `vimp_npc_damage` | `on` | `on` \| `off` | Route hits on remote NPC copies to their owner. |
| `vimp_vehicle_keep` | `30` | **minutes** (`0` = until stop) | How long unoccupied synced vehicles persist (up to 256). |

Broken world objects and police and crime sync are always on, each negotiated with the player's game. The limits
below are kept for when shared traffic and parked cars come back:

| Convar | Default | Units / values | Description |
|---|---|---|---|
| `vimp_traffic_max` | `16` | vehicles | Max active traffic vehicles claimed per player. |
| `vimp_parked_max` | `16` | vehicles | Max parked vehicles claimed per player. |

### Sync rates

How many times a second each kind of sync data goes out. The server decides and its players follow, whatever
their `vimp.ini` says (client/syncrates.h). All are replicated (`setr`; the server replicates them even with `set`).
A kind's own convar wins over `vimp_sync_hz`.

| Convar | Default | Range | What goes at that rate |
|---|---|---|---|
| `vimp_sync_hz` | none | | All of the below that have no convar of their own, each kept within its range |
| `vimp_pose_hz` | `20` | `10..128` | Clients before 0.3.3 only: the player's pose, and the car they drive with it. Since 0.3.3 it is fixed at 30 and not part of `vimp_sync_hz` |
| `vimp_npc_rate` | `vimp.ini`'s `npc_rate` (10) | `1..60` | Each person (NPC) the player shares |
| `vimp_traffic_hz` | `10` | `1..60` | Each moving traffic car the player shares (parked ones: once a second) |
| `vimp_aim_hz` | `10` | `1..60` | The aim point while aiming (5 before #320) |
| `vimp_controls_hz` | `10` | `1..60` | The steering, throttle and brake of the car the player drives |
| `vimp_motion_hz` | `10` | `1..60` | At most this many changes of motion (jump, climb, getting in) |
| `vimp_error_blend_ms` | `200` | `0..1000` | A late pose's step eased out over this (0: followed at once); not part of `vimp_sync_hz` |
| `vimp_car_predict_ms` | `300` | `0..500` | A remote car is drawn in the present: carried past its newest pose by at most this (80 ms past the shown time before); not part of `vimp_sync_hz` |
| `vimp_ped_run_on_ms` | `150` | `0..250` | How long a person's copy keeps moving past its newest pose (250 before); not part of `vimp_sync_hz` |

Distance rates (after 0.3.3-beta.3; always on, no convar, vehicles too since 0.3.3): a player is sent
every pose of what is within 50 m of it, and fewer of what is farther: 20 a second to 150 m, 10 to 300 m, 5 past
it, but every pose of what it aims at (within 12 m of its aim point). So a game sends 30 a second and
only the players near it get them all. Once a minute the console says how many poses were held back (`rates:`).

`vimp_jump_style <0..25>` (replicated, for tests): how each player's game plays the others' jumps, one of the
client's jump ways (`jump test:` lines in `vimp.log` name them; 19 and 20 also change how a standing copy is held). Empty (the default) leaves each player's own setting.
The `jumptest` resource (`server-data/resources/jumptest`) goes through several and measures each.

- Never more than one of each a frame: a game at 60 fps sends 60 even when the server asks 128.
- Poses are sent once (a lost one is not sent again); aim, controls and motion are nodes, sent reliably, so they stop
  at 60.
- Clients before 0.3.1 read only `vimp_pose_hz`, up to 60; the rest stay at their defaults there. Since 0.3.3 a
  client sends its pose 30 times a second whatever the server says (20 vs 30 vs 60 measured: 30 the least error, 60 no
  better for twice the upload).
- What it costs, per player (with its IP and UDP headers, ~80 bytes a pose): 128 poses a second are ~80 kbit/s up;
  each player near you adds as much down, so 32 players at 128 Hz are ~1.4 Mbit/s down each and ~44 Mbit/s out of
  the server. 24 shared people at 60 Hz are ~900 kbit/s up per player. `tools/netbench` (`--pose-hz`) measures it.
- Above 60, lower `vimp_delay_ms` too (60, say), or the others are still drawn as late as at 20 Hz.
  `vimp_tick_hz` need not follow: poses go on as they come.

### Networking, transport, rate limits & logging

| Convar | Default | Units / values | Description |
|---|---|---|---|
| `vimp_tick_hz` | `20` | **Hz** (`10..128`) | Server snapshot tick rate. |
| `vimp_relay_batch_ms` | `10` | **ms** (`0..50`) | Relay coalescing window (`0` = no batching). |
| `vimp_recv_batch` | `64` | datagrams (`1..1024`) | Max UDP datagrams drained per server loop pass. |
| `vimp_net_budget_kbps` | `512` | **kbit/s** (`0` = uncapped) | Per-client outbound bandwidth cap for entity poses (the priority scheduler). |
| `vimp_max_dgram_bytes` | `1200` | **bytes** (`512..1400`) | Max UDP payload size per datagram. |
| `vimp_move_max_speed` | `150` | **m/s** (`>0`) | Always-on, detection-only player movement report threshold. Accepted poses are sampled using server time over windows of at least one second; exceeding the threshold logs and emits `playerMoveSuspicious` without changing the relay. |
| `vimp_flood_move` | `1000` | **MOVE/s** per player (`0` = no limit) | Anti-flood: all the poses one player sends (its own, its vehicle, the people it shares), burst 0.5 s. Excess is dropped; one log line per player every 10 s. A client sends at most 128 a second per entity. |
| `vimp_flood_move_entity` | `150` | **MOVE/s** per entity (`0` = no limit) | Anti-flood: poses for one entity (burst 0.25 s). |
| `vimp_flood_node` | `600` | **NODE/s** per player (`0` = no limit) | Anti-flood: node changes one player sends (burst 0.5 s). |
| `vimp_flood_node_key` | `30` | **NODE/s** per (entity, node) (`0` = no limit) | Anti-flood: one node of one entity (burst 1 s). |
| `vimp_unauth_reply_bps` | `4096` | **bytes/s** per address (`0` = no limit) | PING / INFO from an address that is not a player is answered only within this budget when the reply is bigger than the request (reflection amplification). |
| `vimp_unauth_reply_total_bps` | `262144` | **bytes/s** (`0` = no limit) | The same budget for all such addresses together. |
| `vimp_bulk_kbps` | `8192` | **kbit/s** per player (`0` = no pacing) | Pace of big blobs on the reliable lane (resource files, long script events, 2 kB and up): they go after what else is queued, so entities, nodes and events do not wait for a download. A blob already half sent keeps the lane: other blobs wait for its last piece, other items do not. |
| `vimp_bulk_window` | `256` | **pieces** (`8..65536`) | How many 200-byte pieces of big blobs may be on the wire unacked per player. |
| `rateLimiter_netEvent_rate` / `_burst` | `50` / `200` | **events/s** / burst | Per-client `TriggerServerEvent` soft limit (excess dropped). |
| `rateLimiter_netEventFlood_rate` / `_burst` | `75` / `300` | **events/s** / burst | Flood threshold (client kicked when exceeded). |
| `rateLimiter_netEventSize_rate` / `_burst` | `131072` / `393216` | **bytes/s** / **bytes** | Event payload bandwidth limit (128 KB/s, 384 KB burst). |
| `vimp_server_log` | `off` | `on` \| `off` | Mirror server console to `server-logs/` (`vimp_server_log_dir`, `vimp_server_log_total_mb` default `500` MB). |
| `vimp_client_logs` | `off` | `on` \| `off` | Collect players' `vimp.log` to `client-logs/` (`vimp_client_logs_dir`, `vimp_client_log_max_mb` `50` MB, `vimp_client_logs_total_mb` `2000` MB). |

---

## Optional default resources

The example server ships optional resources in `resources/`. None of them are built into the engine — remove any `ensure` line in `server.cfg` to replace or omit them:

| Resource | Purpose |
|---|---|
| `oxmysql` / `mysql-async` | Exposes FiveM's `MySQL.*` and `exports.oxmysql` on top of VI:MP's `VimpDbQuery` (SQLite). |
| `hardcap` | Enforces `sv_maxclients` during `playerConnecting`. |
| `admin` | Example ACE-restricted admin chat commands (`/players`, `/tp`, `/bring`, `/announce`). |
| `chat` | The text chat for everyone while it runs; says who joins, leaves and dies (Lua). |
| `playerlist`, `playernames`, `playerblips` | Manifest only: the client's native player list, name tags and player blips are on for everyone while each runs. |
| `voice` | Voice chat for everyone: proximity voice (`voice_range`, 15 m) and its HUD, in client.lua through the Mumble natives. VI:MP only carries voice: without a voice resource (this one, pma-voice...) no microphone opens. |
| `pvp` | `/passive`, `/pvp`, `/team`. |
| `sessionmanager` | Example session state (`exports.sessionmanager:getSession()`, `GlobalState.sessionPlayers`). |
| `spawnmanager` | FiveM-compatible `addSpawnPoint` / `spawnPlayer` / `setAutoSpawn` exports. |
| `vimp-speedometer` | Example NUI speedometer resource for drivers. |
