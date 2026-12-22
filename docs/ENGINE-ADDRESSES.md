# Engine addresses

Some things VI:MP wants from the game have no script native. For those we call the game's own functions and read
its own objects at fixed addresses, the way a native is called by its hash. This file is the list: every address
VI:MP depends on, what it is, how it is checked, and where it came from. Nothing in `client/` may use an address
that is not listed here. (Still to be moved in: the addresses of `client/native_prompts.cpp`, `client/pending.h`
and `client/pendingguard.h`, which carry their own notes today.)

- **Build:** Xbox Series `game_scarlett_master.exe` 1.0.2.1. PE timestamp `0x6AF783D4` (1794606036, the number in
  ViceHook's `natives-1794606036.json`), `SizeOfImage` `0x0B06D000`, preferred base `0x140000000`.
- **RVA:** every address below is relative to the image base of the running game (`GetModuleHandle(nullptr)`).
- **Status column:** *source* = taken from the project named, not yet run by us; *seen* = VI:MP ran it in the game
  (say in which version).

## Vehicle deformation

The source is the 1.0.2.1 image above, traced from native 0x22F74E670A7452D6 (capture) and
0x14E5F2782BB15189 (condition restore). The game gives the caller a temporary record ID.
`client/dentsample.h` reads only its deformation data. Native 0x18E5C2204FFA7A1F releases that
record even if reading fails. No ID or pointer leaves the game. The reader checks the build and
all four 16-byte instruction signatures below on each sample. It does not invoke game code at
any of these addresses.

| RVA | Use and check | Status |
|---|---|---|
| 0x024EF550, 0x024EF562 | Record lookup. The two guarded RIP-relative loads select the count and table below. | seen, 0.3.6-beta.3 with deformation sync |
| 0x0A4B9C2C, 0x0A4B9C30 | Count (u32, capped at 4096) and pointer to record pointers. Match ID at +0x10 and capture mask 0x1000000FC at +0. | seen, 0.3.6-beta.3 with deformation sync |
| 0x01C72D73 | Capture sets flags 0x10 in the block at record +0x68 and calls the point collector. | seen, 0.3.6-beta.3 with deformation sync |
| 0x01C73472 | Collector stores point count. Arrays at block +8 and +0x18 store capacity, count and data for float4 points and u16 group indices respectively. Check ranges and reread the block before returning XYZ. | seen, 0.3.6-beta.3 with deformation sync |

### VDF1 restore

The separate `client/dentrestore.h` path uses the same game image. It follows the geometry portion of
0x14E5F2782BB15189 at 0x057DFFB0, skipping unrelated vehicle condition and detached-part updates. All
function entries and instruction sites below are checked by 16 bytes, alongside the build stamp and
the existing `kObjectFromRef` check. A mismatched signature disables the feature before negotiation.
The current vehicle's model key must match the packet. Its deformation groups must match the same
ordered subset selected by the collector, including the total number of points.

A local test restored a 7-group, 156-point Thrax after a full game restart. The immediate
readback matched at the reported precision. At 250 ms and 2 s, 60 points differed by more than
1 mm. This experiment verifies the geometry path only. It does not show which optional body
refresh branches executed or establish a stable match after simulation resumes.

| RVA | Use and check | Status |
|---|---|---|
| 0x00C51680 | Existing guarded reference lookup. Vehicle ID at object +0x9C, checked by vehicleObject. | seen, pendingguard |
| 0x04E25990 | Look up fragment component by vehicle ID. Require the fragment at +0x18. | seen, 0.3.6-beta.3 with deformation sync |
| 0x057DFFBF, 0x057DFFCD | Fragment virtual calls +0x180 (initialize) and +0x1B0 (controller). Require functions inside the image text range [0x1000, 0x5F40966). | seen, 0.3.6-beta.3 with deformation sync |
| 0x02989CE0, 0x02989E20, 0x047F7130 | Engine topology check, geometry restore and group copy. Controller +0x98 must be active. Check topology at +0x78, its descriptor pointer +0x30 and count +0x38, 22-byte descriptors (bit 2 at +0, length +4, start +6). Check every range against the point buffer at +0x140 with size at +0x13C. | seen, 0.3.6-beta.3 with deformation sync |
| 0x01C734B8 | Rest-point branch of the collector. The descriptor start indexes the packed XYZ triples at topology +0x40. Only the checked groups of a current sample are read. | source |
| 0x04DB7A10, 0x057E005D | Optional body component and RIP-relative reference to the refresh argument 0x0AB440C8. Verify the tagged owner at +8 before refresh. | source |
| 0x015A7A10, 0x05DAF8E0, 0x04E98AF0 | Vehicle refresh, fragment update and its internal lookup. Recheck the component and fragment after the first refresh. | source |

The XYZ expansion in `client/dentpacket.h` follows the rest-point conversion at 0x01C734E3.
The client never calls that instruction site. For a clean VDF1 packet, a clean target is left alone.
If the target has points, the client uses the same checked restore with the model's rest positions.
This keeps body geometry separate from engine, tyre and component repairs.

## References for the game's own entities

`client/clearworld.h` makes the 16-byte reference natives take from an entity pointer of the pools. Only on build 1.0.2.1.

| RVA | Use and check | Status |
|---|---|---|
| 0x002A6520 | `void (entity, Entity* out, int mode)`. Mode 0: the reference the entity has, else none. Mode 2: makes one. Each is resolved back with 0x00C51680 before use. | seen |
| 0x098F84A0 | Global pointer to the table of references, read by the maker at 0x00D3BB32: `+0xC` its size, `+0x10` places used (raised at 0x00D3BB77). Only read. | seen (1850 places) |
| 0x00D3BBEF | The maker's `int3` when no place is left. Never called: `client/refbudget.h` stops making new references before it. | seen (three crashes, 0.3.6-beta.5) |

The position in an entity, read to sort the pools before any reference is made: `+0x70`, `+0x74` x and y (float) from the
cell's origin, `+0x78` z, `+0x7C`, `+0x7E` the cell (int16, 32 m each; -32768: none, the entity is attached). Compared
with `GET_ENTITY_COORDS` in the running game, seconds apart: 1382 of 1497 entities within 0.1 m; the others were mostly
attached, empty or moving. Only read.

## Rules for using an address

1. **Check before the first call.** A function is used only if the bytes at its RVA equal its signature below, and
   the build's PE timestamp is the one above. A global is used only through an object whose vtable is the one
   listed (where there is one), and every pointer read from it is checked for null first.
2. **One failed check turns the feature off**, with one line in `vimp.log` naming the address, and the feature's
   fallback takes over (for name tags: the overlay tags of `client/ui.h`). No scan for "something similar": most
   signatures hold rip-relative offsets, so they only match this build anyway.
3. **A new build** means finding each address again and adding a column, not editing the old one.
4. Calls into the UI hold the lock the game holds for the same work (named per section). VIper makes them from
   a hook in the game's input job; whether our script thread is as safe is the first thing to confirm in the game.

## Scaleform: a movie of our own in the game's UI

Not used by the client any more: the name tags drawn this way (`native_tags`, a test that stayed off) were removed
with their code (`client/gfx.h`). The addresses stay here for whoever tries it again; git history has the code.

Shows an AS3 SWF/GFX that VI:MP carries as one more movie of the game's interface: the game advances and draws it
every frame inside its own picture (so it is in screenshots, recordings and under the game's post effects that
apply to the HUD). We only call into its ActionScript when something changes.

Source: [VIper](https://github.com/viper-community/viper) (GPL-3.0), `crates/viper-layout/src/game.rs` and
`crates/viper-rt/src/ui.rs`, commit 562e79b; used for name tags by
[ReVIved-MP](https://github.com/ReVIvedMP/ReVIved-MP) (GPL-3.0-or-later), `client/src/game/dedicated.rs`, commit
60ea182. VIper's patcher checks every signature against the executable; ReVIved-MP runs this path in the game on
1.0.2.1 under larp. Status of all rows: *source*.

### Functions

| Name | RVA | Signature and notes | First bytes |
|---|---|---|---|
| `GFX_CREATE_MOVIE` | `0x05A99D30` | `MovieDef* (LoaderImpl*, u32 flags, const char* url)`; takes `memory:$<ptr>,<len>,0:<name>` URLs (uncompressed SWF/GFX) | `4D 85 C0 74 1D 41 80 38 00 74 17 48 85 C9 74 12 89 D0 4C 89 C2 0D 01 00` |
| `MEMORY_URL` | `0x014E7EB0` | `char* (char* out, u32 size, const void* data, i32 len, u8 0, const char* name)`; formats that URL | `41 57 41 56 56 57 55 53 48 83 EC 38 4C 8B BC 24 98 00 00 00 40 8A AC 24` |
| `SCALEFORM_STORE_ADD_SLOT` | `0x0198D1D0` | `u32* (store, u32* outSlot, u32 nameHash, u64 0)`; breaks into the debugger if the store is full | `56 57 53 48 83 EC 20 4C 89 CE 48 89 D7 48 89 CB E8 2B 00 00 00 8B 17 48` |
| `SCALEFORM_STORE_ENTRY` | `0x0003B530` | `Entry* (store, u32 slot)`; the MovieDef goes at `entry + 8` | `81 E2 FF FF 3F 00 41 B8 FF FF FF FF 48 8B 41 60 81 FA FF FF 3F 00 44 0F` |
| `HASH32_NS` | `0x04FC1290` | `u32 (u32 namespace, const char*)`; movie names use namespace 1 | `41 57 41 56 41 55 41 54 56 57 55 53 48 83 EC 68 C5 F9 7F 74 24 50 49 89` |
| `GAME_ALLOC` | `0x04F97130` | `void* (usize size)`, 16-aligned | `BA 10 00 00 00 E9 36 50 E0 FF` |
| `GAME_FREE` | `0x04D9C130` | `void (void*)` | `E9 1B 00 00 00 CC` |
| `SF_MOVIE_VIEW_CTOR` | `0x0059D520` | `View* (View* mem, const {MovieRef*, 0}*, const ViewParams*)` | `56 57 53 48 83 EC 20 48 8D 05 D2 B3 FC 05 48 C7 41 08 FF FF FF FF C7 41` |
| `UI_SCENE_CTOR` | `0x01CBFCD0` | `void (Scene* mem, ctx, const u32* id, u8 kind)`; kind 2 = drawn by the layer passes | `41 56 56 57 53 48 83 EC 38 48 8D 05 F0 F8 64 04 48 C7 41 08 FF FF FF FF` |
| `UI_SCENE_SET_VIEW` | `0x0059CAB0` | `void (scene, view)` | `56 57 48 83 EC 28 48 89 91 28 13 00 00 48 85 D2 74 3D 48 8B 41 08 48 83` |
| `UI_SCENE_ADD` | `0x01B17990` | `bool (mgr, scene)`; added scenes are advanced every frame | `41 57 41 56 41 55 41 54 56 57 55 53 48 83 EC 58 C5 F9 7F 74 24 40 48 8D` |
| `UI_SCENE_FIND` | `0x05A35620` | `Scene* (mgr, u32 id)`; `mgr + 168` when there is none | `56 57 48 83 EC 28 48 89 CF 8B 49 08 41 89 D0 48 8B 77 10 48 89 F2 E8 E5` |
| `UI_SCENE_DESTROY` | `0x04042C90` | `void (u32 id)` | `56 48 83 EC 30 48 8B 35 04 7F 95 05 48 85 F6 75 06` |
| `MOVIE_COMPONENT_CTOR` | `0x019C36E0` | `Component* (Component* mem)`; the 208-byte object the game draws | `56 57 48 83 EC 28 48 89 CE E8 E2 00 00 00 48 8D 05 AB 18 7F 04 48 8D 0D` |
| `MOVIE_DRAW_REGISTER` | `0x0102D7C0` | `void (component, u8 0)`; adds it to the draw list (takes the list's lock) | `41 56 56 57 53 48 83 EC 38 48 89 CE 48 8D 0D B5 9E 4C 06 89 D3 E8 66 73` |
| `MOVIE_DRAW_UNREGISTER` | `0x0102D8E0` | `void (component)` | `56 57 48 83 EC 28 48 89 CE 48 8D 0D 98 9D 4C 06 E8 4B 72 FD FE 8B 3D B1` |
| `GFX_VALUE_RELEASE` | `0x00EAEC00` | `void (Value*, u64 data)`; drops the reference of a managed value read back | `56 57 48 83 EC 28 B8 8F 00 00 00 23 41 18 44 8D 40 F8 41 83 F8 03 0F 83` |
| `LOCK_ENTER` | `0x00004B40` | `void (lock)`; recursive lock | `41 57 41 56 56 57 55 53 48 83 EC 28 8B 69 1C 48 8B 19 65 48 8B 04 25 58` |
| `LOCK_LEAVE` | `0x04D9DAB0` | `void (lock)` | `48 8B 01 FF 49 10 75 2A 49 B8 00 00 00 00 FF FF FF FF 44 8D 48 FF 48 89` |
| `MOVIE_MGR_READ` | `0x0059D4A0` | `MovieMgr* ()`; `mov rax, [rip+X]; ret`, X = `MOVIE_MGR` (only for the game's own movies) | `48 8B 05 01 D7 3F 09 C3` |
| `MOVIE_VIEW_REQUEST` | `0x0059D4B0` | `View* (mgr, const ViewParams*)`; a view of one of the game's own movies (not needed for name tags) | `56 57 48 83 EC 38 48 89 D7 48 8D 54 24 28 49 89 F8 E8 7A 08 00 00 B9 00` |

### Globals and classes

| Name | RVA | What |
|---|---|---|
| `SCALEFORM_STORE` | `0x0AB42F70` | The movie store object (not a pointer). Checked: its first qword is `SCALEFORM_STORE_VTABLE`. |
| `SCALEFORM_STORE_VTABLE` | `0x065689A0` | Slot 29 (`+232`): `void ReleaseSlot(store, u32 slot)` = `0x04033A30`. |
| `UI_SCENE_MGR` | `0x0999ABA0` | Pointer to the UI scene manager; null until the game's UI is up. |
| `MOVIE_MGR` | `0x0999ABA8` | Pointer to the manager of the game's own movie views. |
| `AS3_ROOT_VTABLE` | `0x0663E450` | Class of a movie's ActionScript 3 root. Slots: `+392` SetVariable (`0x01BE5200`), `+400` GetVariable (`0x0124A7B0`), `+456` Invoke (`0x045F7ED0`). |
| `MOVIE_VIEW_VTABLE` | `0x06568900` | Class of a movie view. Slot 0: deleting destructor `(view, 1)` = `0x04039580`. |
| `MOVIE_COMPONENT_VTABLE` | `0x061B4FA0` | Class of a movie component (what the draw list holds). |
| `DRAW_LIST` | `0x074F76A8` | `{u32 capacity, u32 count, Component** items}`, sorted by draw order. |
| `DRAW_LIST_LOCK` | `0x074F7688` | Its recursive lock (`LOCK_ENTER` / `LOCK_LEAVE`). |

### Structures (offsets in bytes, decimal unless `0x`)

**Movie store** (`SCALEFORM_STORE`): `+8` u32 module base of its slots; `+0x58` u32 head of the free-slot list,
`0xFFFFFFFE` when full (never add a slot then: the game stops); `+184` loader, with the loader impl at `loader+8`
and its flags (u32) at `loader+24`. A slot id's index is its low 22 bits (`0x3FFFFF`). Store entry: `+8` MovieDef.
The pool has about a hundred slots and the game keeps most of them.

**Movie reference** (ours, 12 bytes, must outlive the view): `{u32 nameHash, u32 request, u32 6}`, with
`request = 0x50000000 | (moduleBase + slotIndex)`, which reads as "loaded" without streaming.

**View request** (52 bytes, 16-byte aligned: the constructor reads it with `vmovaps`): `+0` f32 pos[4] (zero),
`+16` f32 width, height, `+24` f32 width, height again, `+32` u32 name hash, `+36` u32 flags = `6 | 0x80`, `+40` 0,
`+44` 1, `+48` 1. Width and height are the game's UI resolution (below), not the window's.

**Movie view** (4352 bytes, from `GAME_ALLOC`): `+0xA0` f32 width, height asked for; `+0xB0` movie reference
pointer; `+192` movie, whose `+24` is the ActionScript root; `+208` u32 state, 1 once the movie ran its first
frame (ActionScript can only be called then).

**UI scene** (4944 bytes): `+4900` u32 layer (we use 10, the last of the game's overlay layers); `+0x1328` its
movie view. Kind 2 at construction.

**UI scene manager:** `+0x1C` u32 scene count; `+0x20` scene pointer array; `+168` the "no such scene" sentinel
`UI_SCENE_FIND` returns; `+5112` the context `UI_SCENE_CTOR` takes; `+0x1420` its recursive lock, held around every
ActionScript call. **UI resolution:** the largest `view+0xA0` size among the manager's scenes (3840 x 2160 on the
Series X path, whatever the window is).

**Movie component** (208 bytes): `+88` i32 draw order (the game's menus stay below about 1 000 012; ours
`0x40000000`); `+120` view; `+128` controller (0); `+184` char* name (the game's: "hud", "minimap", ...); `+200` u32
mode = 2; `+205..207` three flag bytes, 0.

**GFx value** (48 bytes): `+0` two qwords of all ones; `+16` object interface (0); `+24` u32 type; `+32` u64 data.
Types: 0 undefined, 1 null, 2 bool, 3 int, 4 uint, 5 number (f64 bits), 6 string (`const char*`); bit `0x40` =
holds a reference (release with `GFX_VALUE_RELEASE`; a managed string's data points at a node whose first field is
the text).

### Sequence

1. Wait for `UI_SCENE_MGR` non-null, a UI resolution, `store+0x58 != 0xFFFFFFFE`, a non-null loader, and no scene
   with our id (`UI_SCENE_FIND`). Every check that can refuse comes before a store slot is taken.
2. `MEMORY_URL` → `GFX_CREATE_MOVIE(loaderImpl, loaderFlags, url)` → MovieDef. The bytes stay alive: the game reads
   them in place.
3. `HASH32_NS(1, name)`; `SCALEFORM_STORE_ADD_SLOT`; `SCALEFORM_STORE_ENTRY`; write the MovieDef at `entry+8`.
4. Build the reference and the view request; `GAME_ALLOC(4352)`; `SF_MOVIE_VIEW_CTOR`.
5. `GAME_ALLOC(4944)`; `UI_SCENE_CTOR(scene, mgr+5112 ctx, &id, 2)`; layer 10; `UI_SCENE_SET_VIEW`; `UI_SCENE_ADD`.
6. When the view's state is 1: `GAME_ALLOC(208)`; `MOVIE_COMPONENT_CTOR`; fill view, mode, order;
   `MOVIE_DRAW_REGISTER(component, 0)`. Now it is on screen.
7. Calls: root = `*(*(view+192)+24)`, checked against `AS3_ROOT_VTABLE`; under the manager's lock,
   `Invoke(root, "root.fn", &result, args, n)` through vtable `+456`.
8. Unload, in steps at least a frame apart: unregister the component and `UI_SCENE_SET_VIEW(scene, 0)`; then
   `UI_SCENE_DESTROY(id)` and free the component; then the view's deleting destructor and the store's
   `ReleaseSlot`.

### Known traps (from the two projects)

- The AS3 root is sealed: every function the mod calls must be a declared field of the root class, or the
  movie's `main` throws and nothing is ever callable.
- The movie must be an uncompressed SWF with no `SetBackgroundColor` tag, carrying the GFx exporter tag (1000)
  and the `GFX` signature.
- A refused load must not keep its store slot: retries filled the store and the next load stopped the game.
- Tearing a movie down in one frame tripped the game's main-thread watchdog.
- Coordinates passed to the movie are in UI-resolution pixels.

## Camera: the frame the picture is drawn with

For projecting a world position to the screen from the camera's own axes, with no guess about which angle of
`GET_FINAL_RENDERED_CAM_ROT` is which (the calibration in `client/vimp.cpp`).

Source: ReVIved-MP, `client/src/game/real.rs` and `docs/findings/a66-player-camera.md`, commit 60ea182 (found
with memory snapshots on 1.0.2.1 under larp; checked there against a screenshot). Status: *source*.

| Name | RVA | What |
|---|---|---|
| `CAM_DOMINANT_DIRECTOR` | `0x098C14E8` | Pointer to the camera director that renders the frame. |
| `CAM_GAMEPLAY_DIRECTOR` | `0x099FECE8` | Pointer to the gameplay director (equal to the dominant one outside cutscenes). |

**Director frame:** `+0x20` right, `+0x30` forward, `+0x40` up (f32 x, y, z, stride 16); `+0x50` position, packed:
f32 x, y, z, then i16 sector x, y at `+0x5C`, `+0x5E` (world = local + 32 m x sector); `+0x70` f32 vertical field
of view in degrees (49.55 in gameplay); `+0x74` near, `+0x78` far clip (0.05, 800). A reading is refused unless
1 <= fov <= 170 and 0 < near < far. The game's picture is always 16:9.

## Licence note

The addresses, signatures and layouts of the Scaleform and camera sections were found by the VIper and ReVIved-MP
projects and are taken from their GPL-3.0 sources; VI:MP is GPL-3.0-or-later. Code ported from them is listed in
`THIRD_PARTY.md`, and each file that holds it says so at its top.

## Screen projection (a native, not an address)

`GET_SCREEN_COORD_FROM_WORLD_COORD` (`0x3374F13934AF2850`, handler at game+`0x3C0C570`) answers in build
1794606036: `BOOL (Vector3 world, float* x, float* y)`, the vector in two cells and one float in the low half
of each out cell. Seen in the game on 2026-12-15 through ViceHook's console: a point 5 m in front of the camera
gives `0.49997, 0.49931`; a point behind it gives false and `-1, -1`. `client/screenproj.h` uses it to place the
name tags and keeps the calibrated camera reading as the fallback.

`GET_HUD_SCREEN_POSITION_FROM_WORLD_POSITION` (`0x710EF4BD4C637E9D`, game+`0x44BE7A0`) has the same arguments and
returns an int: 0 on screen, 1 off screen, and off screen it gives the position held to the edge of the picture
(for arrows to players out of view). Not used yet.

## The full map and its fog (`client/mapreveal.h`, #120)

Off by default (`big_map_key=none`, `map_reveal=0` in `vimp.ini`); a server turns them on for everyone with
`set vimp_big_map_key M` and `set vimp_map_reveal 1` in `server.cfg`. The method was shared in the community
(2026-12-15); status *source*, not seen in a game by VI:MP yet. `mapreveal::checkBuild` checks the build and the first
bytes of each function below before any of them is used; a mismatch keeps both parts off with one `map:` line in
`vimp.log`. Every call and read is also inside an SEH guard that turns its part off on a fault.

| Name | RVA | Signature and notes | First bytes |
|---|---|---|---|
| `UI_APP_INIT` | `0x04EC8B40` | `void ()`; makes sure the UI app system is up (a jump stub) | `E9 1B 00 00 00 CC CC CC CC CC CC CC CC CC CC CC` |
| `IS_MAP_ACTIVE` | `0x04EC8A80` | `bool ()`; whether the "map" UI app is open | `48 83 EC 28 E8 B7 00 00 00 E8 C2 00 00 00 0F B7 50 28 48 8B 48 20 41 B8` |
| `UI_APP_PARAMS_INIT` | `0x02309DB0` | `void (params[32], u32)`; fills the launch parameters | `48 89 C8 C5 F8 57 C0 48 C7 41 10 00 00 00 00 C5 F8 11 01 89 51 18 C3` |
| `LAUNCH_UI_APP` | `0x023098C0` | `int (mgr, u32 app, u32 subApp, params*, bool closeExisting, bool direct)`; app `map` = `0x8646B488` | `56 57 53 48 83 EC 70 89 D0 8A 94 24 B0 00 00 00 8A 9C 24 B8 00 00 00 4D` |
| `CLOSE_UI_APP` | `0x02308A30` | `void (mgr, u32 app, bool, bool)` | `56 57 48 83 EC 38 44 89 C8 4C 8D 4C 24 34 48 89 CF 48 8D 4C 24 20 41 89` |
| `UI_APP_MANAGER` | `0x0999ABD8` | global (`.data`): the UIAppManager pointer; apps at `+0x20` (16-byte entries, hash first), count `u16` at `+0x28`. Checked non-null | — |
| `FOW_VOLUMES_CAP` | `0x0AB5D228` | global (`.data`): capacity of the loaded map-volume table, a power of two | — |
| `FOW_VOLUMES` | `0x0AB5D230` | global (`.data`): the table, 16-byte entries, the volume id at `+0` (0: empty); each id goes to native `0xD914996C71387FF6(id, 0x36548962)` after `_SET_MINIMAP_FOW_SHOULD_UPDATE` (`0x0815AC2C9CD55EF4`) | — |

## The story's missions and their icons (`client/freeroam.h`)

In freeroam the story's missions and the side characters' jobs are turned off, and the story's blips hidden.

Source: the blip pool and the blip's layout are VIper's (`viper-layout`, `game.rs`, GPL-3.0-or-later). The table of
places was found by VI:MP in the running game: the lookup was reached from the natives that read it, and its layout
confirmed by turning entries off. Status: *seen* (2026-12-18, 1.0.2.1 under VODKA, a 100 % save: 237 entries off,
the Story list left with "Explora Leónida" only, 12 blips hidden).

| Name | RVA | What |
|---|---|---|
| blip pool | `0x07BC6828` | Global pointer: storage, `+8` blip size (336), `+12` capacity (3300). Only the part in use is committed memory. |
| blip pool read | `0x00C1C166` | `48 8B 0D BB A6 FA 06`, a read of the pool. Checked, never called. |
| places, groups in the table | `0x09E25070` | u32, a power of two (512 seen). |
| places, groups | `0x09E25078` | Pointer. A group is `0xD10` bytes: 16 control bytes (top bit set: free), then 16 entries of `0xD0`. |
| places lookup | `0x02F04FE0` | Finds an entry by its name's hash. Its reads of the two globals are checked, `0x02F04FE9` `8B 15 81 00 F2 06` and `0x02F04FF6` `48 8B 05 7B 00 F2 06`; never called. |

**Entry:** `+0` name hash, `+0x10` category, `+0x18` flags; bit 0 is on. **Category:** `+0` name hash, `+8` parent.
`BD255B9F` holds the story's missions, `86E92294` the side characters' jobs. A blip's `+200` is its entry's hash.

**Check:** the signatures above; a sane size and capacity; reads under `__try`, and the blip storage only as far as
it is committed. A failed check leaves the missions (or the icons) where they are, with one line in `vimp.log`.

**Not known yet:** whether the game keeps a turned off entry in a save it writes while in freeroam.

## Literal names for script blips (`client/native_blip_names.cpp`)

Source: the game's 1.0.2.1 handlers for `SET_BLIP_NAME_TO_PLAYER_NAME` (`0xE43D4BA6F6C22A5C`,
RVA `0x44EF1C0`) and the blip label key native (`0xDDBB343E2839E45E`). The script-text handler
(`0x6D506409F43F5177`) expects a game object. Client Lua builds a temporary label through the
player-name path instead. The caller holds the blip lock across lookup, construction, application
and release. Application copies or queues the name. The temporary is released before unlocking.

| RVA | Use | Signature in 1.0.2.1 |
|---|---|---|
| `0x4B40` | Enter the lock, checked up to the runtime-specific TLS access | `41 57 41 56 56 57 55 53 48 83 EC 28` |
| `0x4D9DAB0` | Leave the lock | `48 8B 01 FF 49 10 75 2A 49 B8` |
| `0xAAD44E0` | Blip lock, identified by the RIP-relative reference at `0x44BC69F` | `48 8D 3D 3A 7E 61 06` |
| `0x15446D0` | Look up a script blip by handle | `56 48 83 EC 20 89 CE E8 64 44 98 03` |
| `0x375E010` | Construct the label from a terminated UTF-8 string | `41 56 56 57 53 48 83 EC 28 48 89 D6` |
| `0xC1B770` | Submit the label to the blip | `56 57 53 48 83 EC 20 8A 81 4B 01 00` |
| `0xC1B950` | Release the temporary label | `56 48 83 EC 20 31 D2 48 89 CE` |

Seen on 0.3.6-beta.1 with a Lua coordinate blip. The map displayed the custom name on selection.
The script thread checks the timestamp, these signatures and the full handle field
at +0x140 (see the check at 0x2A58495 below) at startup. A mismatch leaves
the feature disabled. No hook or recurring work is required.

## Script blip lists and icon sizes

The Lua host tracks the first pointer argument to the removal natives
`0xB8555AB50D3C3625` and `0xC1E34A625065B4E0` only when the game clears it.
ViceHook lists the second native as unnamed. On 1.0.2.1 the first handler
at `0x44C2080` calls `0x5E53300` and the second at `0x44C2030` forwards
to `0x44F1FF0`, which calls the same routine with its first argument.
This was checked statically. The client never invokes those addresses directly.

Build 1.0.2.1, the same timestamp and script thread as the label path above. These checks are
independent of naming. A mismatch disables only the affected extension. No hooks, UI scripts,
network changes or new textures are involved.

### Icon size (`client/blip_scale.h`)

The existing scale native addresses the area provider. For a sprite, the game's icon setter
normalizes the larger of width and height in two lanes. Recompute the same pair from the shared
sprite record, then multiply by the requested factor and store only on this instance. Never
multiply the previous values. The game can defer a sprite change. A short bounded retry after
the script's change avoids undoing the scale when the queue drains.

| RVA | Use | Signature |
|---|---|---|
| `0x44BCE3F` | Lock reference, same enter, leave and lookup checks as names | `48 8D 3D 9A 76 61 06` |
| `0x2A58495` | Full handle at +0x140 | `89 8E 40 01 00 00` |
| `0x2A57230` | Deferred work on a blip | `C6 80 4B 01 00 00 01` |
| `0x420340` | Icon at +0xC0 | `48 8D 81 C0 00 00 00 C3` |
| `0x13017C2` | Sprite record at icon +0x20 | `48 89 46 20 48 85 C0` |
| `0x13017FF` | Two target/cap pairs at 0x999AB38 | `C5 F8 10 0D 31 93 69 08` |
| `0x1301823` | Sprite width and height | `C5 FA 10 40 20 C5 FA 5F 40 24` |
| `0x1301836` | Scale pair at blip +0xE8 and +0xEC | `C5 F0 59 C0 C5 F8 5D C2 C5 F8 13 46 28` |

### Pause map (`client/blip_legend.h`)

The map script asks for eight lists of published handles through `0x85C1827BF34DD7A0`
(handler 0x44BF400, implementation 0x44F5130). These are **not** tab numbers or the style
category at +0x110. The game's component calls add/remove with the full handle. Both helpers
notify the map via event 0xE2040075 on queue 0x7EE5DFB9. Let the title manage ordering,
display text, icons, focus, and recycling. Never create or hold a reference to a UI row.

List 1 accepted multiple independent entries in the Personal tab. Publishing the handle alone
created a selectable row but the corresponding map icon was missing. The Personal filter
(`0x3151BECF`) also needs a matching style key for drawing and hit testing. Append the stock
mailbox key `0xA40B0CC4` to this blip's key vector without applying the full mailbox style.
This keeps the chosen sprite, colour and size. The vector at +0x40 holds capacity, count and
a pointer to 32-bit keys. Reserve through the game's own allocator. The first key is the
base style. Preserve pre-existing keys and entries, and only remove the ones added by VI:MP.

The same map lock, lookup and full handle checks as for names apply here. Acquire the map
lock before the registry lock at +0x10. Validate the registry and list bounds before looking
up a handle. Recheck membership after changes, including on removal and resource stop.

| RVA | Use | Signature |
|---|---|---|
| `0x1B962C0` | Apply, lists at 0x9E24DC0 | `48 8B 05 F9 EA 28 08 44 8B 41 08 8B 92 40 01` |
| `0x16C32B0` | Unapply, same registry | `48 8B 05 09 1B 76 08 44 8B 41 08 8B 92 40 01` |
| `0x1B962E0`, `0x16C3380` | Add/remove a handle in a list | `41 57 41 56 56 57 53 48 83 EC 40 44 89 44 24 24` |
| `0x5741B00` | Find the list by group | `56 57 B8 FF FF FF FF 85 C9 0F 84 83` |
| `0x226C9F5` | List layout in the map getter | `48 69 C9 90 01 00 00 48 01 CF 48 8D 5C C7 18` |
| `0x1B96530` | Map refresh | `56 48 83 EC 40 48 8D 74 24 28 BA 75 00 04 E2` |
| `0xC1CB80` | Reserve space for keys | `41 56 56 57 53 48 83 EC 28 4C 8D 74 24 20` |
| `0x2A56F11` | Read vector at +0x40 and count at +0x44 | `8B 57 44 48 8D 4F 40 85 D2 75 06 89 B7 88` |
| `0x2A56F26` | Grow by four and reserve | `83 C2 04 E8 52 5C 1C FE` |
| `0x2A5D766` | Key count and data | `8B 4E 44 48 8B 56 48 E8 EE FC FF FF` |
| `0x2A72CF7` | Map filter reads the same pair | `48 8B 47 48 8B 4F 44 89 D3 4D 89 C8 48 89 C2 E8 55 A7 FE FF` |

### Pause-map cursor captions (1.0.2.1)

These checks come from the game's cursor update and text setter on 1.0.2.1.
Only the call to the setter is redirected. For each direct call in the tables below,
`client/map_hooks.cpp` checks the full five-byte `E8` instruction against the expected
destination. This identifies the call site without verifying the whole destination.

| RVA | Use | Signature or required target |
|---|---|---|
| `0x2323356` | Load the cursor's current blip and call `0x2325010` at `0x232335D` | `48 89 F1 48 8B 56 60 E8 AE 1C 00 00` |
| `0x232503A` | Load the literal and pass the controller and label key | `48 8B 97 C0 00 00 00 48 89 F1 41 89 D8` |
| `0x2325047` | Submit the caption | Direct call to `0x23259A0` |
| `0x23259A0` | Caption setter, including its call to the text resolver | `56 57 48 83 EC 28 48 89 CE 48 89 D1 44 89 C2 E8 7C 5F 00 00` |
| `0x232B930` | Resolve the literal or localized title | `48 85 C9 74 04 48 89 C8 C3 85 D2 74 09 89 D1` |

After the game's own eligibility check, `client/map_tooltip.cpp` verifies the literal
at blip +0xC0 and the key at +0xC8 against the current selection (cursor +0x60) before
reading the full handle at +0x140. If either field differs, the original caption passes through.
The setter copies the resulting text into the cursor's HoveredName (+0x130). No pointer
to a game string or cursor is retained. The list and the blip itself stay unchanged.
The client adds the line break and, optionally, the game's tooltip cash style
(`BLIP_STYLE_TOOLTIP_CASH_DOLLAR`, `0x21CC972F`). Resource strings cannot contain markup.

### Custom pause-map categories (1.0.2.1)

The Personal list above is independent of the optional category tree. The category
adapter takes a resource snapshot when the native map binding is registered. It
resolves the binding by its game handle on the owning script. A managed object can
move during allocation. The backing list retains the original tab array for the
duration of the open map. Changes are discarded on unregister.

The binding, reference barrier, list and label layouts come from VISE `8a00dc7`
(`core/src/game_ui.cpp` and the map row helpers, credited in [THIRD_PARTY.md](../THIRD_PARTY.md)).
The interpreter, class and filter checks follow the 1.0.2.1 script and map functions.
The signatures, direct call targets and vtable entries in the caption and category
tables were also checked against the local 1.0.2.1 LARP image (timestamp `0x6AF783D4`).
That static check covers the image layout. Live heap contents and widget lifetimes
can only be checked while the map is open.

#### Script ownership and UI bindings

| RVA | Use | Signature or required value |
|---|---|---|
| `0x44CD140`, `0x44CCEE0`, `0x44CE460` | Register a type, register and unregister a data source | `56 48 83 EC 30 83 79 10 00 48 89 CE` |
| `0x3DE204F` | Drain pending work on the map script before interpreter entry | Direct call to `0x3DE2540` |
| `0x4F61F09` | Current script getter at `0x4F61F00`, after the nine-byte thread lookup that LARP rewrites | `48 8B 00 48 8B 90 78 14 00 00 31 C0 48 85 D2` |
| `0x4F61F1D` | Same getter, script ID read and output store | `48 8B 42 08 8B 80 48 03 00 00 89 01 C3` |
| `0x4B40`, `0x4D9DAB0` | Enter and leave the lock at `0xAAD44E0` for registry lookup and filter refresh | `41 57 41 56 56 57 55 53 48 83 EC 28 8B 69 1C` and `48 8B 01 FF 49 10 75 2A 49 B8 00 00 00 00 FF FF` |
| `0x1A1B1D8` | RIP-relative references to registry count `0x9E24948` and storage `0x9E24950` | `8B 05 6A 97 40 08 4C 8B 35 6B 97 40 08` |
| `0x1540FD0` | Resolve the registered handle | `56 48 83 EC 30 85 C9 0F 84 8D 00 00 00 89 CE` |
| `0x9E24C90` | Class pointer for a wrapped script type | Require a non-null value and compare it with the object's class before unwrapping |
| `0x3E09500` | Iterate the map program's class table | `83 7E 2C 00 74 29 31 FF 31 DB 48 8B 4E 30` |
| `0x3E05912` | Locate the program's declared dependencies | `49 8B 55 50 48 8B 82 48 01 00 00 8B 92 44 01 00 00` |

`client/map_heap.cpp` requires a non-null registry with a power-of-two group count
of at most 4,096. It checks the source name, source type and owning script ID, then
requires the handle to resolve to the object being registered. The type comparison
at `0x133BD78` identifies `0x9E24C90` in the image. The client verifies the
reference (`48 3B 05 11 8F AE 08`) and caches only recognized types.

#### Managed lists and garbage collection

| RVA | Use | Signature or required value |
|---|---|---|
| `0x7CD470` | Allocate a managed object | `56 57 53 48 83 EC 30 48 8D 5C 24 28 48 89 CE` |
| `0xAEB590` | Allocate a managed array | `56 48 83 EC 20 85 D2 89 CE 0F 44 D1 4C 89 C1` |
| `0x3DFDBB0` | Assign an array reference | `4C 8B 49 20 48 89 C8 45 8B 51 6C 41 F6 C2 1C` |
| `0x3DFDC18` | Reference barrier in the array setter, including the load from `0xABCE178` | `48 8B 15 59 05 DD 06 4C 8D 8A FF FF 1F 00` |
| `0xABCE178`, `0xABCE1E8`, `0xABCE1F8` | Young heap base, old heap base and card table | Require all three pointers before a field reference write |
| `0x1517F10` | Notify a changed binding field | `56 57 53 48 83 EC 30 48 89 CE E8` |
| `0x44D1310` | Notify an append | `56 57 53 48 83 EC 60 48 8D 54 24 20 48 C7 02` |
| `0x5E526E0` | Notify a removal | `41 56 56 57 53 48 83 EC 68 89 D6 48 8D 54 24` |
| `0x6625680`, `0x66256D0`, `0x6625708` | Three item source vtable slots | Each must point to the image base plus `0x2301960`, `0x23039C0` and `0x1CF33B0` respectively |
| `0x2303B62` | Observe list realization | Direct call to `0xB7B6B0` |
| `0x230E4C0` | Reset the marker list | `41 57 41 56 56 57 55 53 48 83 EC 28 8B A9 20` |
| `0x230E230` | Bind a rendered row | `41 57 41 56 41 54 56 57 55 53 48 81 EC 10 01` |

For a reference from a field in the 16 MiB old heap to an object in the 2 MiB young
heap, the adapter marks the corresponding 512-byte card. The barrier signature covers
the young-base load. The client verifies the RIP-relative loads of the old
base at `0x3DFDC41` (`48 2B 05 A0 05 DD 06`) and the card table at
`0x3DFDC58` (`48 8B 0D 99 05 DD 06`) and checks the pointers for null.

#### Navigation, filters and labels

| RVA | Use | Signature or required target |
|---|---|---|
| `0x547A705` | Observe map queue `0x7EE5DFB9` and translate visible tabs to game indexes | Direct call to `0xB449B0` |
| `0x2B181A0` | Refresh visible markers | `41 57 41 56 41 54 56 57 53 48 83 EC 38` |
| `0x2B18100` | Refresh highlighted markers | `56 57 53 48 83 EC 30` |
| `0x2B1822C`, `0x2B18297`, `0x2B182F5`, `0x2B18173` | Select the custom page's filter tree | Direct calls to `0x22DDED0` |
| `0x22AD500` | Evaluate custom leaves using the full handle at +0x140 | `41 56 56 57 53 48 83 EC 28` |
| `0x1CD5270` | Check label keys before publication | `56 57 53 48 83 EC 30 48 8D 3D` and `89 CE 48 89 F9 E8` at +0x0E |
| `0x37580D0` | Resolve published text keys | `41 57 41 56 41 55 41 54 56 57 55 53 48 83 EC 78` |

The title uses different row classes for section headings (`0x92918902`, template
`0x7A5C560D`) and group navigation (`0x30E31F2D`, template `0xA9317F68`).
The group row (`0xF22A9866`, template `0x994B3E98`) takes the handle of its
representative marker at +0x20. Create custom tabs in spare list slots, announce
removals first and publish the new rows at their final indexes. Only start this
after the original script has processed the first sidebar focus.

The filter item (`0xF8111D1C`) stores a 64-bit picture key at +0x10. Resolve short icon
keys against stock rows before masking. For missing filters, `resolveTabPicture` uses
the full hash of the corresponding filter name. For example, `filter_opportunities`
has key `0x4A67FF81EF408E04` in the 1.0.2.1 UI index. The catalog test checks all
eight short keys and full hashes with `mapper::name64`. On 1.0.2.1 the Story
row with a pink bar had the pair (1, 1) at +0x1C and +0x20, and all seven plain rows
had (0, 0). Only write this pair on freshly allocated custom rows. The game supplies
the colour and the focus background separately.

#### Tab icons and highlight colours

The image constructor and panel test follow VISE's UI checks. The picture-change
and colour paths below come from the 1.0.2.1 native sidebar.

| RVA | Use | Signature or required target |
|---|---|---|
| `0x132B60D` | Image constructor reference to the image vtable at `0x619DBA0` | `48 8D 05 8C 25 E7 04` |
| `0x13B889D` | Read the picture at +0x198 and call `0x13B8950` at `0x13B88A7` | `48 8B 96 98 01 00 00 49 89 D8 E8 A4 00 00 00` |
| `0x593240` | Check whether a widget is a panel | `56 57 48 83 EC 28 48 8D 7C 24 24 48 89 CE 48 89 F9` |
| `0x591A70` | Read colour with modifiers and opacity | `56 57 48 83 EC 38 48 89 D6 48 89 CF` |
| `0x22CA59E` | Prepare the texture update flag before the call at `0x22CA5A6` | `48 89 F1 BA 00 02 00 00` |
| `0x22CA5A6` | Invalidate the picture on rebinding | Direct call to `0x76C100` |
| `0x76C100` | Mark a widget for update | `56 57 53 48 83 EC 20 8B 81 4C 01 00 00 48 89 CE 89 D7` |

The optional tab tint path preserves the original 64-bit picture. The image
binding at `0x13B88A7` resolves the input at +0x198 through `0x13B8950` and
stores the resulting picture at +0x178. Replacing the input with a synthetic
key caused the game to omit the image even when the resolver returned the
real picture. Several rows can share the same picture and use different colours.

The colour callback at `0x591A70` applies element modifiers and opacity after
the lookup of the UI colour key at +0x13C. Inspect only the tab glyph (image
vtable `0x619DBA0`, key `0x067FA8F3`) and stripe (vtable `0x61A0F90`, key
`0x291B1928`). On this build the stripe is child 0 and the image is child 2
of a five-child row. Follow the parent at +0x70 and check panels with
`0x593240` before reading count +0x16C and array +0x170. Verify both back
references, find the row in its parent's custom suffix and check its picture
when available. Compute that suffix after hidden stock tabs have been removed.
An immutable snapshot holds values only. Closing the map clears it. Preserve
native alpha and replace RGB only for a matching override. The palette and
focus background remain unchanged.

On reuse the game can colour the stripe before it binds the icon. At the
`0x22CA5A6` call to `0x76C100`, request a colour update (bit `0x10`) for
the matched icon and stripe along with the native texture update (`0x200`).
Other image updates pass through. Both hooks require the supported build,
verified UI instructions and original targets. Failure disables the optional
colour setters independently of ordinary categories.

The interpreter call is redirected only on the recognized build with the expected
callee. The UI heap adapter verifies signatures and vtable entries in
`client/map_heap.cpp`. See `THIRD_PARTY.md` for the upstream UI research.

## The game's pause menu and settings screen (`client/frontend.h`)

`ActivateFrontendMenu` launches two more UI apps through the same
`UI_APP_INIT`, `UI_APP_PARAMS_INIT` and `LAUNCH_UI_APP` as the map above, after the same build and first-bytes
check (`mapreveal::badSite`), inside an SEH guard that turns it off on a fault:

| App | Hash (joaat) | Opened for |
|---|---|---|
| `pause_menu` | `0x01C46AD2` | any menu but the two below |
| `settings_menu` | `0x72417E17` | `FE_MENU_VERSION_LANDING_MENU`, `FE_MENU_VERSION_LANDING_KEYMAPPING_MENU` |

## Body shape and size (`client/pedbody.h`)

For `SetPedBodyShape` and the functions beside it (`docs/CLIENT-API.md`): the values of a ped's body controls
(numbers of its rig that make a part bigger or smaller) and its size. Nothing in the script natives reads or sets
them.

Source: [Modmee Character Editor](https://github.com/Modmee/modmee-character-editor) (GPL-3.0-or-later),
`source/src/plugin.cpp`, commit a6634d8, which runs this on 1.0.2.1 on the story characters and on people of the
world. The chain to the controls and the setter come from Z-ROX (`bodyshape.rs`): credit **KLVS and Z-ROX**. Status: *checked* against the 1.0.2.1 exe by VI:MP (2026-12-17: the PE timestamp, the three
functions' first bytes and their call targets, the three globals in `.data`); not seen in a game by VI:MP yet.

| Name | RVA | Signature and notes | First bytes |
|---|---|---|---|
| `OBJECT_FROM_REF` | `0x00C51680` | `Entity* (const Entity*)`; the object of a script reference (`resolveEntity`) | `56 48 83 EC 20 E8 46 5C 7E FF 48 85 C0 74 1E 48` |
| `ENTITY_FROM_ID` | `0x04D9FA40` | `void* (u32 id)`; the component object of an entity's id (the u32 at the entity's `+0x9C`) | `48 83 EC 28 E8 17 00 00 00 48 85 C0 74 09 48 8B` |
| `SET_FLOAT_PARAM` | `0x04F95310` | `void (store, u32 control, f32 value)` | `41 57 41 56 41 55 41 54 56 57 55 53 48 83 EC 58` |
| `BODY_TYPE_3` | `0x0ABC3B18` | global u8: the part type that holds the rig's object | - |
| `BODY_TYPE_1` | `0x099A9FE8` | global u8: the part type of that object that holds the stores | - |
| `BODY_TYPE_2` | `0x0A95DF30` | global u8: which store holds the controls | - |

**An object's part of type t:** six u8 slots at `+0x18 + 6t`, the first one that is not `0x1E` counts; the part is the
pointer at `+0xA0 + 8 x slot`. **The store:** part `BODY_TYPE_3` of `ENTITY_FROM_ID(id)`, its `+8` an object; that
object's part `BODY_TYPE_1`, its `+0x18` the stores; their u8 at `+0xC0 + BODY_TYPE_2` is an index (`0xFF`: none) into
the pointers at `+0x10`. **In the store:** `+0x20` the list, `+0x50` u32 its length, `+0x68` the f32 values. A list
entry is 12 bytes: u32 id, u32 type (`0x2DEEFADD` for a body control), u16, u16 place among the values.

**The size** is "size - 1" in the spare slot of the second and of the third row of the ped's matrix (`+0x40`, so
`+0x5C` and `+0x6C`), both the same: 0 for most people, -0.058 for Lucia. The game copies it back from three more
matrices whenever it moves the ped: `+0x160` and `+0x1E0` of the object at the ped's `+0x28`, and `+0x50` of the one at
its `+0x38`.

**Check:** the PE timestamp and the first bytes of the three functions, once; one that fails keeps all of it off
(`unsupported`) with one `body shape:` line in `vimp.log`, and nothing is read or written. On each ped, every frame:
the reference still gives the same object with the same ped id (`id & 0x3E0000 == 0x60000`); part types and the store's
index below 22 (what fits between those tables and the next field); pointers aligned and in user space; the list at
most 50 000 long; the entry written still has its id and type; values finite. A matrix is only written where both
slots hold the same number within 0.3 and it stands within a metre of the ped's own. Reads and calls are inside an SEH
guard; a fault in a call turns it off for the session. When the plugin is unloaded the values go back without a call.

**Not known yet:** whether the game also writes these on the copies of other players when it dresses or moves them in
ways it does not do to the people of its world, and how much a size above about 1.1 bends their knees (the game
keeps the hips at one height whatever the size).

## The move a ped plays in a melee fight (`client/animsync.h`, punches)

There is no native that returns it, only `IS_PED_PERFORMING_MELEE_ACTION(ped, flags, hash)`, which compares it with a
hash it is given. VI:MP reads it the way that native's handler (`0x04BD1300`) and its worker (`0x04BE73C0`) do, and
sends it so the copy can be given the same move (`_SET_PED_MELEE_ACTION`). Source: our disassembly of the dump.
Status: *seen* (2026-12-17, by a test plugin outside VI:MP, on 1.0.2.1: 102 different hashes read during fights, all
in the game's table of 4,362 actions, and the native said yes to each one; between moves the task is gone and the
hash is 0). Not yet run by VI:MP itself.

| Name | RVA | Signature and notes | First bytes |
|---|---|---|---|
| ped tasks part | `0x04DA10F0` | `u64 (u32 pedId)`; the ped's id is the u32 at the ped's `+0x9C`. Also the ped guard's "tasks" lookup | `89 C8 25 00 00 3E 00 3D 00 00 06 00 75 3A 81 E1` |
| melee task finder | `0x052F0240` | `u64 (u64 taskManager)`; a stub: `mov edx, 0x8B; jmp` the task finder, so it returns the task of type `0x8B` (0: none) | `BA 8B 00 00 00 E9 F6 E7 C4 FF CC CC CC CC CC CC` |

Structures: the task manager is the u64 at the tasks part `+0x650`; the melee action is the u64 at the melee task
`+0x128`; its hash is the u32 at the action `+0x10`. The game's table of actions, which `_SET_PED_MELEE_ACTION` looks
a hash up in (not used by VI:MP): `[[0x0ABB6490] + 8]`, entries at `+0xA0`, a u16 count at `+0xA8`, 16 bytes each,
sorted by hash.

## The player's Interface settings (`client/gamehud.h`)

Used by the `vimp_game_*` convars (`docs/RESOURCES.md`, "A server with a HUD of its own"). No script native hides
these displays. The player's own Interface options (Settings > UI) do, so VI:MP sets them while the server asks
and gives the player's own back afterwards. It only changes them in memory, every frame while held, and writes a
byte only when it differs.

Source: the public decompilation [q8j-dev/gta-6-decompile](https://github.com/q8j-dev/gta-6-decompile) of the
1.0.2.1 executable, `frontend_140b83ec0.cpp`: the minimap reads its display mode from `+0x330` and is not drawn
when it is 2. The other offsets were found in the game: VI:MP logged every byte of the settings block that changed
while each Interface option was switched in the game's menu, one at a time, top to bottom. Status: *seen*
(2026-12-15, in the game on 1.0.2.1: every listed option but `+0x3F1` held Off together read Off in the menu
and the displays were gone; a written value applies at once).

| Name | RVA | What |
|---|---|---|
| profile holder | `0x0AAD3CE0` | Global pointer; `+8` is the object that owns the player's settings. |
| settings getter | `0x05073A10` | Slot 9 of that object's vtable; returns `this + 0x848`, the settings block. Checked, never called. |

**Settings:** `gamehud::kSettings` lists each option's offset in the block, its Off value and its pack. The
toggles are bytes, 1 On and 0 Off. Minimap `+0x330`, compass `+0x334`, GPS directions `+0x340`, in-world markers
`+0x348` and doors `+0x3F4` are u32 values from 0 to 2, 0 On; VI:MP writes their low byte. `+0x37C` is the master
switch of the progression notifications: off, the game greys out the options under it.

**Check:** the PE timestamp; the holder and the object not null; slot 9 of the object's vtable equal to
game+`0x05073A10`; every listed byte at most 3. A failed check or a fault turns the feature off for the session,
with one `gamehud:` line in `vimp.log`.

**Not known yet:** whether the game writes the held values into the player's saved profile (for example if they
save their settings while on such a server).

## Local player bone preview

Only build 1.0.2.1 (1794606036). See client/playerbones.h for entry checks. VI Emotes and VISE
skeleton pose research identified the handle resolver 0x0526E340, ped skeleton 0x04E258A0,
tag lookup 0x04BEA240, parent 0x04DA5A50 and pose evaluation 0x04DA5740. After evaluation,
the local preview refreshes the derived pose via 0x04DA4DB0. The state holds a buffer pointer at
zero, bone count at +0x1d4 and slot count N at +0x1d8. Local and object transforms are 12 floats
each (quaternion at 0, translation at 4, scale at 8). Object rows begin at N+1 and the signed
16-bit index map follows 2*N+1 rows. The worker validates mapping and parent before staging
writes and restores the local values after refresh. No pose buffer pointers are retained.

## Vehicle plate text (`client/localplate.h`)

The layout and refresh sequence come from letilav0's [VISE vehicle cosmetics research, section 3.2](https://github.com/letilav0/VISE/blob/1aba18c143e96b9eda6b8170456d1e0fcbd5ec4c/docs/re-deep/vehicle-paints-cosmetics-1.0.2.1.md)
and [VISE's reference implementation](https://github.com/letilav0/VISE/blob/1aba18c143e96b9eda6b8170456d1e0fcbd5ec4c/plugins/vise-menu/src/scarlett_runtime.cpp#L931-L990)
([MIT](../client/third_party/vise_vfs/LICENSE)). The local prototype checked the entry points against build 1.0.2.1.
Status *seen* on 2026-12-19 in that prototype, based on VI:MP `e729e81` under VODKA. A newly spawned Thrax
changed from `DL4  83R` to `SN2026`. The client read `SN2026` back on the same handle about half a second
later and the player confirmed the visible text. That run covered one local vehicle on one client.
On 2026-12-20, two players using the plate changes on VI:MP `74f90cc` also confirmed the rendered
text over the network, after a vehicle left and re-entered streaming range, and on join.

| RVA | Signature in the client | Use |
|---|---|---|
| `0x00C51680` | `kObjectFromRef` in `pendingguard.h` | Resolve a script reference to its object. The vehicle id is at `+0x9C`. |
| `0x04EC8C40` | `kVisual` | Find visual component C16 by id. Its tagged shader owner is at `+8`. |
| `0x04E68150` | `vsync::kLookComp` in `vehsync.h` | Find mod component C1E by id. |
| `0x0037D880` | `kData` | Get plate data from the tagged owner. |
| `0x038A34C0` | `kEncode` | Centre and encode the text into eight glyphs, starting at zero. |
| `0x012941F0` | `kDecode` | Decode the glyphs. Copy eight bytes from the thread's scratch buffer immediately. |
| `0x03D3B2B0` | `kApply` | Refresh the drawable with the tagged owner and plate data. |

On the script thread the client checks the timestamp, the first 16 bytes at each RVA and the availability of
`GET_VEHICLE_PLATE_TYPE` (`0x326D86CE4371B078`, `Hash (Entity)` in ViceHook). The handle must name a live
vehicle and `vehicleObject` must resolve a vehicle id. Plate type 3 has no plate. A missing visual, plate
or font (`data + 0x88`, metadata at `font + 0x10`) can mean the vehicle is still loading.

Before a write, the client saves the glyphs at `data + 0x80`, the eight decoded bytes at `C1E + 0x508` and
the flags at `C1E + 0x510`. It checks the encoding before applying the shader, copies the centred text to C1E,
sets flag bit 0 and checks both copies. On failure it checks the object and components again before restoring
the saved fields. A verification mismatch also refreshes the old plate. A game call fault skips that refresh.
An unsupported build, a fault or a failed restore disables plate access for the session. No vehicle pointer
survives the call.

## Vehicle sign text (`client/signtext.h`)

The item list and the component traits come from letilav0's VISE research (MIT, above: section 2 of the same
document). The text records were found with the game's own data and a read-only look at a running game. Status
*seen* on 2026-12-21, build 1.0.2.1: a `lowline` showed `011`, a `buffalo6` `K-9` and a `stanierg2` `SRT` on the roof,
none of them in the game's list, which has 150 items in the slot `sign_emg_number`.

| RVA | Name in the client | What it is |
|---|---|---|
| `0x0AB83EB8` | `kItems` | Pointer to the item list: `u32` count at `+0x14`, `u32` offsets at `+0x18` |
| `0x0AB83EC0` | `kItemBase` | Pointer the offsets are added to |

An item: metadata at `+0x10` (its slot at `+0x0C`), `u8` valid at `+0x19`, hash at `+0x20`, `u32` components at
`+0x2C`, their array at `+0x30`, their traits at `+0x50`. `+0x70` and `+0x71` say how many entries of each array to
skip. A component's record is at `+0x10`. Trait `0x48` (plain text) has one string at record `+0x10`; trait `0x64` (a
sticker) has strings at `+0x10`, `+0x20` and `+0x30`: a prefix and the text. A string is 16 bytes: up to 15
characters in place, the last byte `0x80 | length`.

A livery with the sign draws the text of the item in the vehicle's sign slot when it is first fitted. After that neither
another item, another livery nor `SET_VEHICLE_FIXED` changes what is drawn, and the slot of the livery cannot be
emptied. While the item is on, the game also writes the text at the start of the plate and keeps it there. The client
writes only strings that hold the item's text, reads each one back, and puts the game's texts back when it leaves a
server.
