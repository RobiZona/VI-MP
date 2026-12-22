# VI:MP protocol, version 2

UDP. One datagram is one message. Each one starts with the magic `VM` (2 bytes) and a type byte.
Numbers are little-endian; floats are IEEE f32 and must be finite. A string is a length byte (at most 32)
and that many UTF-8 bytes; *data* is a length byte (at most 200) and that many bytes.

- Reference implementation: `proto/src/lib.rs`, with the client side in `proto/src/client.rs`.
- The game client's C++ copy: `client/wire.h`.
- Design: `docs/SYNC-V2.md`.

A v1 client (HELLO with version 1) is answered REFUSE "protocol 1, server speaks 2: update vimp.asi".

## Concepts

- **Entity**: anything the network knows. It has a network id (`net`, u16) and an owner (the player whose
  game drives it). A player's own entity has the player's id as its `net`. A client gets more entities
  (its car, later) with a CLAIM.
- **Shared clock**: the server's milliseconds since it started (u32 on the wire, wrapping). Each client
  estimates it from PING/PONG. Of the last 8 answers it keeps the one with the quickest round trip,
  and assumes the way there took half of it. Every pose and event carries the moment it happened on
  this clock. A receiver plays them all on one timeline, `delay_ms` (120) behind; the game client goes further
  behind for a sender whose poses come later than that (`adaptive_delay`, below).
- **Pose**: 37 bytes. Position x, y, z (f32, game metres); heading (f32, radians, as the game gives it: 0 to 2 pi; vimp-bot up to 0.3.7-beta.1 also sent negative ones); velocity x, y, z
  (f32, m/s); flags (u8); pitch and roll (f32, radians: a vehicle on a slope, 0 for a ped). Flags bits 0-1 are the gait: 0 still, 1 walk, 2 run, 3 sprint. The other
  bits: 2 jumping, 3 falling or ragdoll, 4 ducking, 5 in a vehicle, 6 swimming, 7 climbing.
- **Spin**: 6 bytes, a vehicle's only and not part of the pose's 37: how fast its pitch, roll and heading turn, as
  three i16 in thousandths of a radian a second (at most ±32.767 rad/s). Its owner measures it from its last two
  poses, as it does its velocity. It rides after the epoch of the vehicle's MOVE, and in a SNAPSHOT's tail (below).
  A receiver draws the angles between two poses on a curve with the spins as tangents, turns a car on at its spin past
  its newest pose, and pulls the copy toward its pose's angles. A pose without one (a ped, an
  older client, an older server) is drawn as before.
- **Reliable lane**: REL carries one *item* with a sequence number (from 1, one counter per direction
  and per client). The receiver hands items over once each and in order, and answers ACK. The sender
  sends again until an ACK covers the item: after twice the round trip the ACKs measure plus 30 ms, 60 to 200 ms (200
  before the first measure; it was always 200 ms before 0.2.7-beta.5).
  The number is given when an item first goes out, not when it is queued; the wire format is the same. Two things
  follow for the sender, neither needs the receiver's help: a NODE still waiting to go out is replaced by a newer
  version of the same (entity, node) (newest wins; one already on the wire is never rewritten, only resent as the
  newest version waiting), and the pieces of a big blob (a resource's files, a long event, 2 kB and up) go at
  `vimp_bulk_kbps`, so entities, nodes and events queued meanwhile are numbered ahead of the rest of it. Blobs keep
  their order and their pieces stay together, as the receiver's assembler requires (it starts over on a change of kind).

## Messages

| Type | Name | Body | Direction, when |
|---|---|---|---|
| 1 | HELLO | u16 version (2), string name; then (each optional, in this order) u8 + install key, u8 + password, u64 session number, u8 + client version, u8 + per-server key ([below](#per-server-keys)), u8 + Discord pass ([DISCORD.md](DISCORD.md): 64 hex digits; the per-server key is then written even when empty) | client: every 1 s until WELCOME or REFUSE. The name and the password are UTF-8; one that is not is read as Windows-1252, which is what clients up to 0.3.5-beta.1 sent for a name with an accent (they were dropped unanswered before) |
| 16 | CONNECTING | u64 the HELLO's session number (0: it had none), u16 + text (UTF-8, at most 512 bytes) | server: not let in yet (below); an older client ignores it |
| 2 | MOVE | u16 net, u32 seq, u32 t, pose | client: 20 Hz, for each entity it owns; the server drops a seq not newer than the last |
| 3 | BYE | (none) | client, on leaving |
| 4 | PING | u64 client time (ms) | client: every 1 s (from its own thread: also keeps it alive) |
| 5 | PONG | u64 the PING's time, u64 server ms | server, answer to PING |
| 10 | WELCOME | u16 player id, u16 tick rate, u64 server ms; u64 session number, when the HELLO had one | server, answer to HELLO (again if HELLO repeats) |
| 11 | REFUSE | string reason; then, optionally, u16 + the whole reason (UTF-8, at most 512 bytes) | server: wrong version, server full, banned, kicked |
| 12 | SNAPSHOT | u32 tick, u8 count, count × (u16 net, u32 t, pose); then, when any entry has a spin, a tail: u8 1 (SNAP_SPIN), u8 n, n × (u8 entry index, spin) | server: 20 Hz, the entities in your range, at most 27 per datagram and at most 1,200 bytes (fewer entries when spins ride along). An older client reads the entries and stops before the tail. An entity may come more than once: the poses that arrived since the last tick (at most 3), oldest first, then its newest. Each MOVE also goes on at once to the players who see it, and the tick leaves out a pose that already went: a player is sent such a SNAPSHOT at most once in `vimp_relay_batch_ms` (10), the poses that came meanwhile together; reliable items go as soon as they are queued |
| 25 | GLOBAL_BLIPS | u32 snapshot sequence, u8 part index, u8 part count, u8 player count, count × (u16 player id, f32 x, f32 y, f32 z) | server: once a second, only to clients that sent HELLO_GLOBAL_BLIPS, while the `playerblips` resource runs with `Config.Global = true` in its `config.lua` (it calls `VimpSetGlobalBlips`). Full snapshots are split into at most 8 parts of at most 32 players (255 total); coordinates are finite game metres. Players without a pose newer than 2 s and dead players are omitted. Clients apply only complete, newer snapshots and expire them after 3 s. This deliberately reveals every live player's position server-wide; it does not change proximity replication. |
| 6 | INFO | u64 asker's time | anyone, no HELLO needed: the server list (`vimp servers`) and freeroam |
| 13 | INFO_REPLY | u64 the INFO's time, u16 version, string server name, u8 players, u8 max, u8 has spawn, then if 1: f32 x, y, z, heading | server, answer to INFO |
| 7 | VOICE | u16 seq, u8 flags (1: proximity), f32 range m, u8 n + n i32 channels, u8 m + m u16 players, data (one 20 ms Opus frame) | client, unreliable: see [VOICE.md](VOICE.md) |
| 8 | VOICE_STATE | i32 channel (0: none), u8 n + n i32 listened channels | client, on change and every second |
| 14 | VOICE_FROM | u16 speaker, u16 seq, f32 range, data | server, a VOICE passed on to one listener |
| 15 | VOICE_ACK | u16 seq, u16 heard by (players the frame went to), u8 flags (1: muted by a server script) | server, to the speaker, at most every 250 ms while frames arrive |
| 20 | REL | u32 seq, item | both ways |
| 21 | ACK | u32 upto, u32 mask | both ways: every item ≤ upto arrived; bit i of mask: item upto + 2 + i arrived |

## Items (inside REL)

| Kind | Name | Body | Meaning |
|---|---|---|---|
| 1 | ENTITY | u16 net, u16 owner, u8 kind, u16 local | server: this entity is in your range (kind 1 player, 2 vehicle, 3 ped). `local` echoes the owner's CLAIM, only to the owner |
| 2 | GONE | u16 net | server: it left, or is out of your range. Client: I drop this entity of mine |
| 3 | NODE | u16 net, u8 node, u16 version, data | a state node of the entity (below). The server keeps the newest version of each and gives them all to whoever starts to see the entity |
| 4 | EVENT | u16 net, u32 t, u8 event, data | something that happened at `t`: 1 jump, 2 enter vehicle, 3 leave vehicle, 4 shoot, 5 melee |
| 5 | CLAIM | u16 local, u8 kind | client: give me a network id for an entity of mine |
| 6 | BLOB | u8 kind, u8 more, data | a piece of a blob (below); `more` 1: further pieces follow |
| 7 | PLAYER_BASELINE | u16 net, u32 t, pose (37 bytes, no spin) | server: a player entered your scope, introduced with a usable pose in the same reliable item. The owner equals net. |

`KIND_HELLO_NET` bit 4 (`NET_PLAYER_BASELINE`) opts in to PLAYER_BASELINE for subsequent player introductions.
Otherwise the server still sends the original ENTITY. Cars and NPCs always use ENTITY as before. The baseline
precedes persistent NODE state and live actions on the same reliable channel; it does not imply that a game model
is loaded or replay previous actions. Normal snapshots still carry continuous movement. The receiver ignores
poses strictly older than its initial sample (wrapping comparison); this is not an on-wire scope epoch.
No version bump or transport change is required.

Nodes:

| Node | Name | Data | Sent by |
|---|---|---|---|
| 1 | IDENTITY | the name (UTF-8) | the server, from HELLO (a client cannot change it) |
| 2 | APPEARANCE | u64 model key, u64 outfit (0: unknown) | the owner, when it changes |
| 3 | WEAPON | u64 weapon (0: unarmed), u8 flags (bit 0 aiming); while aiming also f32 x, y, z (where it aims) | the owner, when it changes and the new weapon has lasted 200 ms (a passenger's game can flip it every frame; client/aim.h, OwnWeapon); the weapon is the game's item hash (low 32 bits; client/weaponsync.h maps an info hash back to its item and sends empty hands as 0) |
| 4 | VEHICLE | u16 vehicle net (0: on foot), i8 seat (-1 driver) | the owner, when it changes |
| 5 | HEALTH | i16 health, u8 dead | the owner, when it changes (at most 4 times a second; a death or a respawn at once) |
| 6 | MOTION | u8 motion, u8 bits, u16 vehicle net, i8 seat; then (0.2.8) u32 t | the owner, when it changes (at most 10 times a second) |
| 7 | CONTROLS | i8 steering (-127..127), u8 throttle, u8 brake, u8 handbrake (0..255) | a vehicle's owner while driving it, when they change (at most 10 times a second) and once a second besides; versioned per vehicle; a receiver writes them into the car's copy |
| 8 | VEHSTATE | u8 doors open, u8 doors broken, u8 tyres burst, u8 windows gone (bit = index), u8 body health x 250, u8 engine health x 250, u8 flags (see below), u32 preset (0: not known) | a vehicle's owner, when it changes (`veh_state`) |
| 9, 10, 11 | OUTFIT | u8 format (1 or 2), u8 parts (1 to 3), u8 items in all (at most 64), u8 0 or item byte size (12 for format 2), u32 fold; then items: format 1 — up to 24× (u32 hash, u32 variant); format 2 — up to 15× (hash, variant, u32 MetaPed category) per part | a player, about itself, when what it wears changes (`outfit_sync`); see below |
| 13 | OUTFIT_REF | u8 format (1), u8 n (1 to 6), u16 0, f32 the capture's float, then n × 12-byte outfit asset references | a shared person's owner, when they change (see "The game's own people") |
| 21 | LOADOUT | u8 format (1), u8 n (0 to 48), u16 0, then n × u32 item hash (sorted, no repeats) | a player, about itself, when the weapons it carries change (below) |
| 22 | GADGET | u32 the item in hand, u8 flags (bit 0 flashlight lit), u32 item interaction state (0: none) | a player, about itself, when what it does with a gadget changes (below) |
| 23 | POINT | u8 1 pointing / 0 not; while pointing f32 x, y, z (where) | a player, about itself, at a start and a stop, and while pointing at most 5 times a second when the spot moves 0.5 m (below) |
| 24 | LOOK | u8 1 looking / 0 not; while looking f32 x, y, z (a spot 60 m along its camera) | a player, about itself, on foot and not aiming, while the spot is within 100 degrees of where it faces: at a start and a stop, and at most 5 times a second when the spot moves 2.5 m, and every 3 s (`look_sync`; the copy's head turns to it with `SET_IK_TARGET`, client/look.h). An older client ignores it |
| 25 | GRIME | u8 wet (0 dry to 15 soaked), u8 flags (bit 0 bloody) | a player, about itself, while alive: when either changes, at most twice a second, and every 10 s (client/grime.h). The copy is wetted to match (`SET_PED_WETNESS_HEIGHT` 1.0, `_SET_PED_WETNESS_AMOUNT`) or dried (`CLEAR_PED_WETNESS`); it gets the game's blood damage pack when its player turns bloody and is washed (`CLEAR_PED_BLOOD_DAMAGE`) when its player is. An older client ignores it |
| 26 | PLATE | u8 source (0 owner, 1 server), then 1–8 ASCII bytes, uppercase A–Z, 0–9 or internal spaces | a shared vehicle after HELLO_PLATES, on first observation or change |
| 27 | TYPING | u8 1 typing / 0 not | a player, about itself: when its chat opens or shuts (at most every 250 ms) and every 5 s while it stays open. A receiver shows three dots on that player's name tag, for 12 s after the last 1 it heard. The server passes it on as any node; an older client ignores it |

PLATE has its own wrapping u16 revision per vehicle, starting at 1. Only a negotiated owner in the vehicle's
routing bucket may propose source 0, with exactly the next revision and subject to the existing NODE limits.
A server assignment sets source 1 and prevents subsequent owner writes for the lifetime of the entity. The
server echoes the accepted revision to the owner and sends it to negotiated observers in scope. A stale
revision or pinned plate sends the current value back to the owner. Scope entry, handover and a late
handshake replay the latest plate. No game handles, encoded glyphs or pointers travel over the network.

Event data: JUMP none; ENTER_VEHICLE u16 vehicle net, i8 seat; LEAVE_VEHICLE u16 vehicle net;
SHOOT f32 x, y, z, then, after 0.3.5-beta.2, u8 count (the shots it stands for, this one included: an automatic weapon fires faster than the 8 SHOOT a second a game sends; a receiver that knows it fires the rest as bullets of 0 damage from the copy's muzzle, evenly over the time since that player's previous SHOOT; an older one reads the 12 bytes and plays one) (where the shot went: a standing copy fires its own weapon there, else a bullet of 0 damage, `shot_sync`, and keeps its weapon up at it for a moment, `aim_sync`; damage goes as HIT and HURT, see PvP); MELEE u8 phase (1 fights or changes
target, 0 stops), u16 the target's net id (0: no one), u64 weapon, f32 x, y, z (where the fighter is), then, after
0.3.5-beta.4, only in a MELEE sent when the fighter starts a move, u32 that move (the game's melee action hash, as
IS_PED_PERFORMING_MELEE_ACTION compares it): such a MELEE is phase 1 with the same target, so an older receiver reads
its 23 bytes as the fight said again; a receiver that knows it gives the move to the fighter's copy
(_SET_PED_MELEE_ACTION) and goes on as before when the copy does not play it.

MOTION (animation sync, client/anim.h) is one state, beside the pose flags (which stay as they were): 0 idle,
1 walk, 2 run, 3 sprint, 4 jump, 5 fall, 6 swim, 7 climb, 8 ragdoll, 9 cover (sent after 0.3.4: the game's
cover task, 413, runs; this build has no "in cover" native), 10 in a vehicle, 11 dead. Bits: 0 ducking, 1 getting into vehicle `net` (0: one without an id),
seat `seat`. A copy walks into that vehicle with the animation when it is near (`enter_anim`).
Since 0.2.8 the node ends with `t`, the shared-clock time of the pose it was sent with. A receiver with
`motion_timeline=1` (default) keeps each MOTION until its timeline reaches `t` and only then lets the stances act on it
(down, ducking, climbing), so a copy goes down or ducks where its player did, not where it is drawn when the node comes
(up to the whole playback delay before); getting into a vehicle still acts on the node as it comes. For a node with no
`t` (an older sender) the newest pose's time when it came stands in; one that waited over 1.5 s is played anyway. An
older client reads the first 5 bytes, and the server passes the node on as it is.
Nodes 6-7 and event 5 are new in 0.2.5: the server passes every node and event kind on as it is, and an older
client ignores the kinds it does not know, so 0.2.x servers and clients keep working with them.

VEHSTATE (client/vehsync.h) is a vehicle's look and state, from whoever drives it: the others' copies take it, and
the server keeps the newest one for whoever starts to see the vehicle, as any node. The preset is the game's hash of
a vehicle's variant, paint and fitted parts; a car handed over keeps the one it came with. Its versions count per
vehicle: the next one sent is the last one seen plus 1, so a new owner's is newer than the old one's. Longer data
is read as far as it is known. A 0.2.x client ignores the node and a 0.2.x server passes it on. The server also reads
it for its scripts (`read_vehstate`, proto/src/lib.rs): a vehicle without the node is whole and shut, its lights
count as known only with bit 6 of the flags, and its locks only with bit 4 or bit 6 of flags2.
The owner reads the car it is in, and its own cars within 30 m, four times a second, and sends when something
changes (health only by 8 or more), and again every 15 s while the car is not whole. A copy applies only what
differs from what it last applied; a broken part that is whole again is the game's own repair; its doors are left
alone while someone gets in or out and for 3 s after.

A copy is given the weapon in WEAPON (always, client/weaponsync.h): into its inventory with 120 rounds, drawn once it is
there (or given up after 5 s), and put away for 0 or WEAPON_UNARMED; a weapon the receiver's game does not define is
logged and left alone. When the inventory refuses it or it does not show up, it is given once more
with the inner steps of the game's give-weapon function (the same item hash: joaat of its `WEAPONSPEC_*` name). Nothing changes on the wire: an older client still only calls SET_CURRENT_PED_WEAPON with it.

OUTFIT (client/outfit.h, client/outfitsync.h) is what a player wears: the item and variant pairs of the game's outfit
capture of its ped, read once a second and sent when they change. A node holds 200 bytes, so the list goes in up to
three nodes, each a part with the same header; the fold (FNV-1a of the count and the pairs) ties the parts of one list
together. A receiver takes a list once part 0 and every part it names carry the same fold and add up to the count; a
part of an older, longer list that is still stored (a shorter list sends fewer parts) has another fold and is set
apart. The server keeps each part as any node and gives them to whoever starts to see the player, so a later joiner
gets the list; nothing on the server changed for it, and a 0.2.x server passes and keeps the parts the same way. A
0.2.x client ignores the nodes. A copy is dressed in the list only if its model is its player's (a copy made as
`fallback_model` is not), one copy at a time: an outfit is made, given the copy's own body and filled with the items
that have a slot (`outfit_body`), their bodies added to the game's list of allowed bodies (`outfit_allow`), requested,
applied once
loaded (given up after 10 s, 3 attempts 2 s apart), kept 8 s and released; 1.5 s after the apply what the copy wears
is read back and the copy is dressed again while items are missing and each pass helps (at most 4 passes).

VEHSTATE flags: bit 0 burnout, bit 1 headlights on, bit 2 high beams, bit 3 siren, bits 4 and 5 left and
right indicators (a copy shows them; a client does not send them yet: no reader of a vehicle's indicators is known), bit 6 the sender could read the lights, bit 7 paint items follow (u32 PAINT1 item, u32 PAINT2 item; 0: not said, the copy keeps its own).
Without bit 6 bits 1 and 2 say nothing and a copy's lights are left alone. A copy compares them with its own reading and sets what differs (`veh_lights`).
After all of that (11 bytes, or 19 with paint) one more byte may follow, flags2, sent only when it is not 0 (an
older reader stops before it): bit 0 the vehicle blew up (IS_ENTITY_DEAD in its driver's game, `veh_wreck`). Its
copies are blown up too (EXPLODE_VEHICLE; quietly for a copy made of a wreck) and then left as they are.

What a player carries and does with their hands (client/gear.h, client/gearsync.h; always on). LOADOUT is every weapon the player carries, read from its inventory every 2 s and sent when the set
changes; a copy is given the ones it lacks with the inventory's own add (none put in its hand: that is WEAPON's) and,
with `body_weapons`, the body attach points are shown so carried weapons sit on its back and hips. GADGET says what
the player does with the fishing rod, binoculars or flashlight in hand: the copy's flashlight is lit, and its rod's
item interaction stage set while it runs one. Binoculars at the eyes are not in GADGET: they go as aiming in WEAPON,
so a copy raises them as it raises a gun. POINT is the player pointing (point_key held on foot): the copy plays the
game's own pointing gesture, upper body only, its arm turned to the spot. All three are nodes on the player: the
server keeps and passes them as any node (nothing changed there), and an older client ignores them.

Explosions (0.3.0, `explosion_sync`): EVENT 7 EXPLOSION on the player's own entity, data f32 x, y, z, i32 the game's
explosion type (-1 not known), u8 flags (bit 0 one of the sender's vehicles was there). A game asks each frame
whether an explosion is within 250 m (IS_EXPLOSION_IN_SPHERE), finds where by halving boxes (IS_EXPLOSION_IN_AREA)
down to 2 m, asks its type there, and tells it once (the same spot again within 1.5 s is the same one; one it made
itself for someone else's, or a copy it blew up, is not told). The server takes it from the entity's owner only,
within 400 m of the sender, at most 8 a second (burst 16), and drops one within 4 m of one it told less than 1.5 s
before (two games that both had it). A receiver shows it at once with ADD_EXPLOSION at full
strength (with less damage the game draws less fire, and none at 0), and makes the people and cars within 30 m of it
explosion proof for half a second: it harms nobody there, hits between players already go as HIT/HURT. An older
server passes the event on as any other; an older client ignores it.

The world's clock and weather (0.3.0; on by default: the server's `vimp_world`, the client's `world_sync`). The clock (`vimp_time`) is a time of day that runs at `vimp_time_scale` real ms a game minute (2000,
the game's own; 0 stands still), the real time (`real`: the server's UTC clock plus `vimp_time_utc_offset` hours; sent
as 60000 ms a minute), or none (`off`, flags bit 1). Changing the scale while the clock is `real` or `off` retains that
mode and stores the scale for a later fixed clock. The weather (`vimp_weather`) is one id, a list that changes
every `vimp_weather_cycle` minutes ("am_sunny:30, am_clouds:10, am_rain": id and weight; in order, or at random by
weight and never the same twice with `vimp_weather_random`), or none. Every one of them may change while the server
runs (SetConvar), and the console commands worldtime HH:MM, worldweather <id|none|auto> (a hand pick stops the
cycle; auto starts it again) and worldscale <ms> change them too (not `time` and `weather`: vimp-timeweather
registers those). A client that sends HELLO_WORLD (39) is sent WORLD (40) at once, every 30 s and on each change.
Once a second it sets its clock when it is 2 minutes or more off (or stands still) and says the weather again; a new
weather comes in over `vimp_weather_blend` seconds (SET_CURR_WEATHER_STATE each frame; 0, or a 10-byte WORLD from an
earlier server: at once). A resource that sets the time or weather itself (vimp-timeweather, a trainer:
SetClockTime, PauseClock, SetWeatherType and the like) wins: while one did in the last 10 s the client sets nothing.

Vehicles: the player who drives a vehicle of its own game CLAIMs it, sends its APPEARANCE (model) and
its MOVE while it keeps it (near it), and GONE when it leaves it behind. A passenger of someone
else's vehicle only says so in its VEHICLE node.

Vehicles handed over (the idea comes from SixM's server-side vehicle owner and seats; no code was taken).
A client that sends blob HELLO_VEHICLES (10) after WELCOME, to a server that answers it with the same
blob, takes part; an older client or server ignores the blob and everything stays as above.
- The server decides whose game drives (simulates and reports) each vehicle: whoever sits at the wheel;
  when the driver gets out, the nearest player within 150 m; when the owner leaves, the nearest, else the
  server keeps it still (owner 0) under the parked vehicle limits below. An older client keeps its own vehicles and is
  handed none.
- Each hand-over raises the vehicle's epoch and is told with blob OWNER (11): u16 vehicle, u16 owner (0:
  the server), u16 epoch, u8 reason (1 new driver, 2 nearest after the driver got out, 3 owner left,
  4 the last owner sent no pose, 5 its owner left it parked, 6 a player stayed near it while its owner was far (owner proximity; a client that does not know a reason only logs it), 7 a player pushed it (PUSH, below); 0 the state as it is, when the vehicle comes into range). A client that
  takes part puts the epoch after the pose of its vehicle MOVEs (u16; an older server does not read it),
  then the vehicle's spin (6 bytes, above; a server that does not know it does not read past the epoch),
  and the server drops a MOVE with another epoch. A client still loading its copy waits for it to be
  placed at the network pose before promoting the same handle; a newer OWNER, GONE, or a new session
  cancels the pending grant. This does not request or spawn a second vehicle. A new owner that
  sends no pose of it within 2 s loses
  it to the next nearest, or to the server.
- Seats: SEAT_REQUEST (12, client): u16 vehicle, i8 seat, u8 1 take / 0 leave / 2 jack (take it from the
  player in it). SEAT (13, server): u16
  vehicle, i8 seat, u16 player (0: free), u8 result: 0 the seat's state (to everyone who takes part and
  sees the vehicle), or to the asker alone 1 taken (by player), 2 too far (over 12 m), 3 no such vehicle;
  4 jacked, to the player pulled out alone (player: who took it; their game gets them out).
  A jack is given when the server's `vimp_jacking` is on (default) and the asker is within 12 m; else it is
  refused as a take would be (an older server reads 2 as a take). For 6 s after, the VEHICLE node of the
  player pulled out naming that seat does not take it back.
  A seat asked for is held 10 s for the player's VEHICLE node to say they sit there; the VEHICLE node
  also fills and frees seats. Asking for the wheel of a vehicle with no driver hands it over.
  A VEHICLE node that names a seat the player was not given by a request is believed only within 12 m of the vehicle's
  last pose; the wheel is never handed over from farther than that. A node that comes before the player's poses near the
  vehicle (a script put them into a far one) waits up to 0.6 s for one, and only then counts as on foot.
- A change of routing bucket takes effect immediately for observers of vehicle seats and vehicle/NPC ownership;
  the server does not use the previous scope tick to notify observers in a different bucket. The old and new
  owners still receive the handover itself, and an occupant and vehicle owner still receive their seat update.
- Joining again (a new session, a new id): the game's client asks for each of its vehicles back under its
  old entity (the wheel, when the server keeps it; it is the same car: same model, within 25 m) and claims
  one anew only if that entity does not come back within 4 s (an older server) or is refused. If someone
  else drives it by then, it is theirs: the car in our game becomes their copy and we get out of it.
- Parked cars (0.3.0, `car_park=1`, the default): a car of ours left 30 s behind (150 m away) used to be let go with GONE, so
  it went from every other game while it stayed in ours. To a server that says it takes PARK, the client sends
  PARK (38) instead: the server hands it to the nearest other player within 150 m, else keeps it (owner 0, reason
  5) where it stands, so it stays in everyone's game and anyone can take its wheel. Our car becomes a copy
  (as for any hand-over). A PARK while someone sits at the wheel, or of a vehicle not the sender's, is ignored;
  no OWNER within 5 s and the client sends GONE as before. A vehicle the server keeps goes after
  `vimp_vehicle_keep` minutes (30 by default; 0 until the server stops; before 0.3.0: 5 minutes), and the server
  keeps 256 at most (past that the one kept longest goes).
- Pushing (after 0.3.5-beta.7, V14): the copy of someone else's car is drawn where its owner's game has it, so it does
  not give way when we push it. To a server whose HELLO_VEHICLES answer has bit 1, a client sends PUSH (60) when its
  ped on foot, or the car it drives, touches (`IS_ENTITY_TOUCHING_ENTITY`) the copy of a vehicle that is not its own
  and that no one drives, within 10 m, at most once a second for each vehicle. A resource that calls
  `NetworkRequestControlOfEntity` on such a copy sends the same PUSH, without the touch. The server hands it over
  (reason 7) when no one sits at its wheel, the pusher is within 12 m of its last pose and in its routing bucket (and
  shares traffic, for shared traffic and parked cars), it is not waiting for a new owner's first pose, and it last
  changed hands 3 s ago or more (two players pushing the same car do not pass it back and forth on every touch). Else
  the PUSH is ignored. Our copy becomes our car, simulated by our game, so it moves as we push it. An older server
  never sets bit 1 and is sent no PUSH; an older client never sends one, and pushes the copy as before.
- Crashing into a parked car (after 0.3.6, X2): asked for at the touch, the car came a round trip after the crash, which
  was against a copy that does not give way. To a server whose HELLO_VEHICLES answer has bit 2, a client at the wheel
  sends the same PUSH when its car, as it goes, hits the copy within 0.6 s (at 4 m/s or more, passing less than 2.2 m
  from its middle), at most once a second for each vehicle; the touch is still asked for as above. The server takes a
  PUSH from farther than 12 m when the car the pusher drives and owns closes in on the vehicle: within 12 m and 0.6 s
  of the way it makes towards it, 45 m at most, from the poses it has. The other conditions are the same. So the car is
  ours when we hit it, our game does the crash, and the others see the car thrown. An older server never sets bit 2.

Blobs (`proto/src/blob.rs`) carry resource files, script events and other messages such as vehicle deformation.
The lane is in order, so the receiver appends pieces until one has `more` 0. Strings inside a blob are a
u16 length and UTF-8. A blob over 4 MB is dropped. Kinds:

| Kind | Name | Body | Direction |
|---|---|---|---|
| 1 | HELLO_SCRIPTS | (none) | client: I run scripts. The server waits for this before sending script data. Other features negotiate their own blobs. |
| 2 | EVENT | string name, msgpack arguments | both ways: TriggerServerEvent / TriggerClientEvent, except for the reserved chat request below |
| 3 | FILE | string resource, string path, bytes | server: a client file of a started resource |
| 4 | START | string resource, then its client scripts in run order (strings) | server: every file of it was sent; start it. A START of a resource that already runs replaces it |
| 5 | STOP | resource name, the whole body (no length) | server: stop it and forget its files. A restart is STOP, the new FILEs, START |
| 8 | CHAT | client: the line (UTF-8). Server: u16 sender's player id (0: the server), string name, string line | both ways: text chat (below) |
| 9 | HELLO_CHAT | (none) | client: I show chat. Until then the server sends this client no CHAT |
| 10 | HELLO_VEHICLES | client: (none). Server: (none), or (0.3.0) u8 flags, bit 0 it takes PARK, bit 1 (after 0.3.5-beta.7) it takes PUSH, bit 2 (after 0.3.6) it takes PUSH before a crash | both ways: I take part in vehicles handed over (below) |
| 11 | OWNER | u16 vehicle, u16 owner, u16 epoch, u8 reason | server |
| 12 | SEAT_REQUEST | u16 vehicle, i8 seat, u8 take (0 leave, 1 take, 2 jack) | client |
| 13 | SEAT | u16 vehicle, i8 seat, u16 player, u8 result | server |
| 14 | HELLO_LATENT | (none) | both ways: I put latent events back together (below) |
| 15 | LATENT | u32 transfer number, u32 total, u32 offset, bytes | both ways: a piece of a latent event |
| 16 | HELLO_COMBAT | client: (none). Server: u8 PvP rule (0 off, 1 opt-in, 2 on, 3 teams) | both ways: I report hits and take hurts (PvP, below) |
| 17 | HIT | u16 player hit, u16 damage, u64 weapon | client: our shot or blow took that much health from their copy here |
| 18 | HURT | u16 player who did it, u16 damage, u64 weapon | server: take that much health off your own player |
| 19 | SYNC_REPORT | u8 version (1), u32 own SHOOT events sent, u16 count, then per other player: u16 id, u16 its shots arrived, u16 shown, u16 not shown, u32 the weapon its copy holds, u8 flags (1 copy exists, 2 hand compared, 4 weapon could not be given, 8 its player aims, 16 copy has an aim order, 32 copy was not aiming with an order), u8 aim orders refused | client, every 5 s: counts since its last report. The server compares them with what it relayed and with each player's WEAPON node and writes what does not match to its console as `sync:` lines (a shot lost on the way, a shot that arrived and was not shown, a copy holding another weapon than its player, a copy not aiming while its player does), and a count per shooter once a minute. An older server ignores it; a client that sends none is listed as such |
| 20 | HELLO_DROPS | (none) | both ways: I take part in weapons on the ground (below); the server then sends a DROPPED for each |
| 21 | DROP | u64 weapon, u16 ammo (0: the game's default), f32 x, y, z | client: we dropped this weapon here |
| 22 | DROPPED | u32 drop id, u16 player who dropped it, then a DROP's body | server: a weapon lies here |
| 23 | PICKUP | u32 drop id | client: give us this one |
| 24 | PICKED | u32 drop id, u16 player who got it (0: gone, nobody) | server: it is no longer on the ground |
| 25 | HELLO_LOGS | (none) | both ways: client, I can send my log (`log_upload=1`); server, keep sending it (`vimp_client_logs on`) |
| 26 | LOG | the next whole lines of the client's log, UTF-8, at most 1024 bytes | client: appended to its file on the server (below) |
| 27 | HELLO_NPCS | client: (none). Server: u8 the most people one player may share, u8 flags (1: hits on people are passed, `vimp_npc_damage`) | both ways: I share the game's own people (below). Not sent or answered for now: clients from 0.3.6 never send it and servers from 0.3.6 do not answer it (servers from 0.3.5-beta.1 to 0.3.6-beta.5 answered it always) |
| 28 | NPC_HIT | u16 the person's entity, u16 damage, u64 weapon (as HIT) | client: our shot, blow or car took that much health from the copy of someone's person |
| 29 | NPC_HURT | u16 the person's entity, u16 player who did it, u16 damage, u64 weapon | server, to the person's owner: hurt it |
| 30 | HELLO_PLAYERS | (none) | client: I list every player in the server, not only the ones in my range. The server answers with PLAYERS at once. An older server ignores it |
| 31 | PLAYERS | u16 count, count × (u16 player id, string name) | server, to whoever sent HELLO_PLAYERS: every player that joined (the receiver too), lowest id first; the whole list again whenever someone joins or leaves. The in-game player list shows the ones out of range as far |
| 32 | HELLO_CACHE | empty | client, before HELLO_SCRIPTS: it keeps resource files on disk by their SHA-256. It is then sent FILE_REF in place of FILE. An older server ignores it and sends the files whole. |
| 33 | FILE_REF | string resource, string path, 32-byte SHA-256, u32 size | server, to a client that sent HELLO_CACHE: a resource file by its hash. The client takes it from its cache (`%LOCALAPPDATA%\ViMP\cache\files`, filled by the launcher from `/vimp/files.json` and `/vimp/file/<sha256>` over HTTP) or asks with FILE_WANT; it starts the resource once all its files are there. |
| 34 | FILE_WANT | string resource, string path, 32-byte SHA-256 | client: send me this file whole (a FILE). Only a file it was offered, once each. |
| 35 | FILE_KEY | 32 bytes | server, to a client that sent HELLO_CACHE but not HELLO_SEAL (an older client), before its first FILE_REF: the key the files are sealed with for the cache and `/vimp/file/` (ChaCha20, proto/src/seal.rs; kept in resources.key beside server.cfg). FILE_REF hashes are those of the sealed files; the client opens them in memory, and seals a FILE it asked for before keeping it. |
| 36 | RESMON_ASK | empty | client, from the F8 console's `resmon` once a second while it shows: what do your resources use? An older server ignores it. |
| 37 | RESMON | u8 status (0 ok, 1 denied: no `command.resmon`, 2 no scripts), u16 count, then per resource: string name, f32 ms of the last second, f32 its longest call (ms), u32 KiB of its Lua | server, the answer to RESMON_ASK. |
| 38 | PARK | u16 vehicle | client, to a server whose HELLO_VEHICLES answer has bit 0: I leave this vehicle of mine behind (below) |
| 39 | HELLO_WORLD | (none) | client: I take the server's clock and weather; a server with `vimp_world` on answers with WORLD |
| 40 | WORLD | u8 hour, u8 minute, u8 second, u8 flags (bit 0 the clock stands still, bit 1 no clock: each game keeps its own), u16 real ms a game minute lasts (60000: real time), u32 weather (joaat of its id; 0 each game keeps its own), u16 seconds a change of weather takes | server: on HELLO_WORLD, every 30 s and on each change (below) |
| 52 | HELLO_GLOBAL_BLIPS | (none) | client: I can show server-wide player positions on the map. Servers with `VimpSetGlobalBlips` always echo it (the resource can turn the positions on later); servers before that echoed it only with `vimp_global_blips` on, and older servers ignore it. The client sends no position data. |
| 53 | HELLO_INTEGRITY | client: (none), or u8 caps; server: (none) | client: I can say which program files my game has loaded. Caps bit 0 (LAYER): its place 2 is every folder of the game layer, see "Game files"; the client of 0.3.3 sends no body, and later bytes are for later versions. server, in answer: the same, and it wants the report. A client sends INTEGRITY only to a server that answered; an older server ignores it. |
| 54 | INTEGRITY | u8 format (1), u16 count, count × (u8 place, u8 flags, 32 bytes SHA-256, u8 name length, name) | client, after the server's HELLO_INTEGRITY, at once and again when the list changed: the files of the game process (see "Game files"). At most 512 files; a name is at most 64 bytes of UTF-8, without a folder. |
| 55 | HELLO_STREAM | 32-byte revision, empty, or one byte 0 (the launcher got the files but the game could not load them) | client, after WELCOME: the revision of the server's streamed files the launcher put in place before the game started (empty: none; docs/MAPS.md). A server with files to stream drops a client whose revision is not its own, with a message to join again from the launcher. A server without streamed files takes any; an older server ignores it, and a client that never says it is not checked. |
| 56 | HELLO_STREAM_LIVE | empty | client, after WELCOME: it takes changed streamed files while it plays. Only then does the server send it STREAM_CHANGED; an older client never says it and gets them when it joins again, as before. An older server ignores it. |
| 57 | STREAM_CHANGED | 32-byte revision, or empty (nothing is streamed now) | server, to a client that said HELLO_STREAM_LIVE, when a resource with a `stream/` folder starts or stops. The client downloads the new list and files (`vimp stream-fetch`), gives the game the files of new names, tells the player in the chat which changed files need a new join, and says HELLO_STREAM again with the revision it took. From its second HELLO_STREAM on, the server only logs it: a game already in is never put out for its streamed files. |
| 58 | DEVTOOLS_ASK | empty | client, from the F8 console's `nui_devtools` on a server with `vimp_nui_devtools` off: may I open DevTools on your pages? Only a server that sets `vimp_nui_devtools` is asked, and an older server ignores it. |
| 59 | DEVTOOLS | u8: 1 the access lists allow `vimp.nui_devtools`, 0 not (or no scripts) | server, the answer to DEVTOOLS_ASK. |
| 60 | PUSH | u16 vehicle | client, to a server whose HELLO_VEHICLES answer has bit 1: I push this vehicle no one drives (or, with bit 2, my car is about to hit it); give it to me (above) |
| 61 | HELLO_SEAL | 32-byte X25519 public key (RFC 7748) | client, before HELLO_CACHE: the public half of a key it made for this session. The server answers at once with HELLO_SEAL and the public half of its own fresh key, and both work out the session key: HMAC-SHA256 under `VI:MP session 1` of the shared secret, the client's half and the server's half (proto/src/session.rs, client/sessionseal.h). The server then sends FILE_KEY_SEALED in place of FILE_KEY and FILE_SEALED in place of FILE, so neither the file key nor a file crosses the network in the clear. Both halves are new at every join: each player and each session has its own key. An older server ignores it and sends FILE_KEY; an older client never says it and is sent FILE_KEY, as before. |
| 62 | FILE_KEY_SEALED | 48 bytes: the file key XORed with the ChaCha20 stream of (HMAC(session, `file key stream`), nonce 0, counter 1), then the first 16 bytes of HMAC(HMAC(session, `file key tag`), those 32 bytes) | server, in place of FILE_KEY to a client whose HELLO_SEAL it answered, before its first FILE_REF. A client whose session key does not open it takes no key (and its cached files do not open). |
| 63 | FILE_SEALED | as FILE: string resource, string path, then the file sealed under the file key (proto/src/seal.rs) | server, in place of FILE to a client whose HELLO_SEAL it answered: a file it asked for with FILE_WANT. The bytes are those its FILE_REF hash is of, so the client opens them in memory and keeps them in its cache as they came. |
| 64 | HELLO_PLATES | empty | client after WELCOME, server replies empty before the first PLATE node. Without an answer clients keep plate changes local. Legacy peers receive no plate nodes. |
| 65 | HELLO_DEFORMATION | empty | Client after HELLO_VEHICLES, then server reply. |
| 66 | DEFORMATION | u16 vehicle net, u16 owner epoch, u32 revision, VDF1 bytes | Both ways after HELLO_DEFORMATION. See [Vehicle deformation](#vehicle-deformation). |
| 68 | HELLO_VEH_HITS | empty | Client after HELLO_VEHICLES ("I tell a car's owner what I break on my copy of it, and break on mine what I am told"), then server reply ("I pass VEH_HIT on"). See [Windows and tyres others break](#windows-and-tyres-others-break). |
| 69 | VEH_HIT | u16 vehicle net, u8 windows broken, u8 tyres burst (bit = index 0..5, as in VEHSTATE) | Client to a server that answered HELLO_VEH_HITS: these broke on my copy of this vehicle and its owner's state did not say so. Server to the vehicle's owner, as it came, when that owner said HELLO_VEH_HITS: break them on yours. |
| 70 | HELLO_PLATFORM | u8 platform (1 a PS5 through `vimp-ps5-bridge`), string the program and its release | client after WELCOME, only when its game is not the PC's ([PS5.md](PS5.md)). The server logs it, gives scripts `Player(id).state.platform` ("ps5"), and does not wait for a file report (HELLO_INTEGRITY) that such a game cannot make. No answer; a PC client never says it, and an older server ignores it. |
| 72 | HELLO_PROPS | client: u8 what it knows (bit 0: held props; 0.3.7-beta.2 sends nothing); server: u8 how many props one player may share, u8 what it knows (as the client's; missing in 0.3.7-beta.2) | client after WELCOME, then server reply. See [Props of scripts](#props-of-scripts). |
| 73 | PROP_SET | from the server first u16 owner; u16 id, u8 flags (1 hidden, 2 no collision), u64 model, f32 x, y, z, f32 rotation x, y, z (radians, order 2); with flag 4 (held) also u16 network id of the holder, i32 bone, f32 offset x, y, z, f32 rotation x, y, z, u8 booleans, u8 rotation order | Client: this prop of mine is there, new or moved. Server: this prop of that player's is near you, or moved. |
| 74 | PROP_GONE | from the server first u16 owner; u16 id | Client: this prop of mine is no more, or something the others do not have holds it. Server: take it away; with the receiver as the owner: refused, it may ask again later. |

Chat: the server cleans each line (control characters and new lines become spaces, runs of spaces fold, at most
150 characters), lets a player send at most 5 lines in 5 s (past that it answers that player alone with a server
line), and hands every line to every player that sent HELLO_CHAT, the sender included: that copy is how the
sender sees its line went through. Its own lines (from 0, no name) say who joined, left or lost connection, and
say <text> typed into the server's console sends one.

Latent events (`TriggerLatentClientEvent`, `TriggerLatentServerEvent`; `proto/src/latent.rs`,
`client/latent.h`): a client sends HELLO_LATENT after WELCOME (before HELLO_SCRIPTS) and the server answers
with the same. Between peers that said so, the EVENT body goes in LATENT pieces of at most 1000 bytes, at the
bytes a second the script gave (25 000 when it gave none); the receiver appends them and treats the whole as
an EVENT. No piece is queued while 128 reliable items wait to be acked, so later events and chat are not held
back. A sender works on 8 transfers at once (8 MB between them) and keeps at most 32 MB waiting per peer; one
event is at most 4 MB. A piece that does not follow the one before drops its transfer. A peer that never said
HELLO_LATENT (0.2.x) gets the event as an ordinary EVENT at once, as it did before.

## Vehicle deformation

The vehicle owner sends changed geometry as a complete reliable blob. The server sends the accepted state
back to the owner and to players who see the vehicle in the same routing bucket. Neither side sends
DEFORMATION until it receives HELLO_DEFORMATION. Older peers keep ordinary vehicle sync. This exchange
runs independently of scripts and leaves the existing VEH_DAMAGE node (19) unchanged.

The server checks the current owner, bucket, ownership epoch and APPEARANCE model. It requires both poses
and a distance of at most 150 m between the owner and the vehicle. Each sender has a budget of eight updates
per second with a burst of 16. The owner proposes the next revision, starting at 1 and wrapping from
0xffffffff to 1. Zero is reserved. A conflicting revision gets the last accepted snapshot back when available.

The server queues vehicle IDs per recipient and sends the most recent shape once no bulk transfer is
waiting and fewer than 32 reliable items are outstanding. It checks visibility again before queuing the
whole record on the ordinary reliable lane. Intermediate revisions may therefore be skipped.

The server keeps one accepted shape per vehicle. It replays that shape when a player enters scope, negotiates
the feature late or takes ownership. Reconnecting players receive it when the same vehicle comes into scope
again. The server can retain a damaged car even when the last player leaves. The normal parked vehicle limits
apply (`vimp_vehicle_keep` in minutes, default 30, 0 until shutdown, up to 256 retained vehicles). Removal,
model replacement and server shutdown discard the shape. A [garage resource](CLIENT-API.md#vehicle-deformation)
can store VDF1 separately across restarts.

VDF1 contains the geometry only. The client Lua functions use these same bytes without the eight-byte network
header. All fields are little-endian. The size must be exactly `24 + 2G + 12P` bytes. Zero for both counts
denotes a clean vehicle. A missing snapshot means the shape is unknown.

| Offset | Field | Validation |
|---|---|---|
| 0 | 4 ASCII bytes | `VDF1` |
| 4 | u32 game build stamp | 1794606036 |
| 8 | u64 model key | Nonzero, matches the target vehicle |
| 16 | u32 group count G | 1–256 for a deformed vehicle |
| 20 | u32 point count P | 1–2048 for a deformed vehicle |
| 24 | G × u16 group ID | Strictly increasing, each below 4096 |
| 24 + 2G | P × (f32 x, y, z) | Model space, each coordinate finite and within ±64 |

Before applying the shape, the receiving client checks the target's point groups and their buffer ranges.
The server can check the record structure but cannot verify that an impact occurred.

## Windows and tyres others break

A shot breaks a window or a tyre on the copy of a car in the shooter's game only: the car's owner never knew, so the
owner and everyone else kept seeing it whole (C12 in `docs/SYNC-STATUS.md`). A client that said HELLO_VEH_HITS and was
answered looks at the copies within 150 m for 3 s after each of its shots (every 300 ms). A window or tyre broken on a
copy that it did not put there itself and the owner's VEHSTATE does not have goes to the server in a VEH_HIT, once.
The server passes it on to the vehicle's owner (`on_veh_hit`, server/src/lib.rs) only when:

- the owner is another player (not the sender, not the server holding a parked car);
- the owner said HELLO_VEH_HITS;
- the sender is in the vehicle's routing bucket within `VEH_HIT_REACH` (150 m) of its last pose;
- the sender has sent fewer than `VEH_HITS_PER_S` (8) VEH_HIT in the current second.

The owner's game breaks them on the car itself (`SMASH_VEHICLE_WINDOW`, `SET_VEHICLE_TYRE_BURST`; client/vehsync.h
`takeHits`) and reads and sends that car's VEHSTATE at any distance for the next 3 s, so every copy breaks them as it
breaks a window the owner shot itself. A copy whose window breaks while it is in front of a player (5 s after it was
made) smashes it (`SMASH_VEHICLE_WINDOW`, the glass falls); a window already gone when the copy is made is removed, as
before. When neither side says HELLO_VEH_HITS (an older client or server), nothing is sent and a window shot on a copy
stays broken in the shooter's game only, as before.

## Props of scripts

A prop a client script makes with `CreateObject` and `isNetwork` true is for everyone (W13 in `docs/SYNC-STATUS.md`);
any other stays in its own game. The game that made it owns it (`client/propsync.h`, `client/propshare.h`):

- it tells it 0.3 s after it was made, when the script has turned, hidden or attached it, and only within 250 m of the
  player;
- then again when it moved more than 3 cm, turned more than about 1 degree or changed its flags, at most ten times a
  second for one prop and 20 messages a second for all;
- while a script has it attached to a player, a person or a vehicle the others have too (`AttachEntityToEntity`; L3), it
  is told once with flag 4: the network id of what holds it and the script's own arguments (bone, offset, rotation, the
  four booleans, order). It is not told again as its holder goes about, only when it is attached another way or let go;
- attached to anything else, or on a server that did not say it knows held props, it is not shared (PROP_GONE). Let go,
  it is told anew.

The server (`server/src/props.rs`) keeps up to 64 props of a player and 4096 in all, none farther than 300 m from its
player when told, and takes 40 messages a second from one (burst 400: what waited through an outage comes at once). It
shows each to the players in the routing bucket it was made in, by the same ranges as players, looked at four times a
second, so who comes later sees it where it is. It is taken away when its game says so or its player leaves. One it
refuses is answered with PROP_GONE to its own game, which asks again after 5 s.

A held prop is where its holder is, in its holder's routing bucket, and the 300 m are measured to the holder. Only
clients that said they know held props are sent one: to a 0.3.7-beta.2 client it is gone while it is held.

The others' games attach theirs to their copy of the holder (or to the player themself, if it is them) with the same
arguments, again whenever that copy is made anew, and take it away while the holder is not in their game. It is never
solid there while held, so it does not push who holds it.

The others' games make one that nothing holds as a frozen, solid prop that glides to each new place in 120 ms; one moved more than 5 m at
once is placed. When either side never says HELLO_PROPS (an older client or server) nothing is sent, and the prop is in
its own game only, as before.

## The game's own people (NPCs)

A client that sends blob HELLO_NPCS and is answered shares the people its game made near it (`client/npcsync.h`):
the nearest on foot within `npc_radius`, at most the number in the answer (`vimp_npc_max`, 24 by default; apart from
the 16 vehicles a player may claim). Each is an ENTITY_PED (kind 3) the client CLAIMs (its local numbers start at
0x1000); it sends its APPEARANCE (model key, outfit 0), its MOVE (`npc_rate` a second, no epoch) and a HEALTH node
when it dies, and GONE when its game removes it or it is left behind. The server passes them on as any entity: to
whoever is in range, and away (GONE) when their owner leaves. The others make a copy with that model and drive it as
a player's copy (no name tag, no blip). Before the answer, or from an older server, a CLAIM of kind 3 is not taken
and the client keeps its people to itself, as before.

One game makes the people of a place (`client/npcowner.h`). A player shares people when it owns a shared person
(ENTITY_PED) seen in the last 10 s. Where the keep range (`npc_radius` + 20 m) of another sharing player reaches a
place, and that player has the lower id or our own keep range does not reach the place, a client does not claim its own people there, drops those it shares (GONE) and removes them and its
game's own people from its world, and shows that player's copies instead. Before, each game showed its own people and
the other's copies of theirs: everyone twice. Nothing changed on the wire; a client older than this never yields, and
one from 0.3.5-beta.1 shares nothing.

Damage: with flag 1 in the answer (and `npc_damage=1`) the copies can be hurt. A drop of a copy's health that is ours
(as for a player's copy: `damage_by_me`) is sent as NPC_HIT and the copy's health put back. The server passes it to
the owner as NPC_HURT when the hitter said HELLO_NPCS, sees the person, is within the hit range and within the hit
rate (the same as player hits), and is not its owner; damage over 250 is capped. The owner's game hurts the person
(APPLY_DAMAGE_TO_PED, from the copy of who did it; set if the game did not take it) and sends its HEALTH node (on
each change, at most 4 times a second, a death at once), which every copy follows. The console's `combat:` line
counts them (`on people N dropped M`).

Clothes: the owner sends what a person wears in the OUTFIT nodes (9 to 11) of the person's entity, as a player does
of itself (`npc_outfit`); the server keeps and passes them as any node, and a copy is dressed in them as a player's
copy is.
Its outfit assets (0.3.0+): the owner also sends, in node 13 (OUTFIT_REF) of the person's entity, the outfit assets the
game dressed it from, as the game's capture keeps them beside the items: u8 format (1), u8 n (1 to 6), u16 0, f32 the
capture's float, then n × 12 bytes (each a reference: its third word has 0xFF on top and 4 in its low nibble; others are
not sent). With `npc_outfit_ref=1` a copy is dressed from the first of them the way the game dresses a new ped (streamed,
loaded, applied) and the items are not put on after it (2: they are; 0, for now the default: the items alone, as
before); an asset that does not load in 15 s leaves the copy to the items. ReVIved-MP measured 22 of 23 copies exactly
like their original this way, against about half from the items. Older clients ignore the node; the server passes it
as any node.

## PvP

Damage between players is decided by the shooter (ReVIved-MP's model; `server/src/combat.rs`, `server/src/pvp.rs`,
`client/combat.h`, `client/combatsync.h`). A client sends HELLO_COMBAT after WELCOME; the server answers with its
rule, and from then on takes this client's HITs and sends it HURTs. An older client or server ignores the three
blobs: shots stay shown, nothing is hurt. Health and damage are in the game's own points (a player has about 200).

- The shooter's game sees its bullet or blow take health from another player's copy, puts the copy's health back
  (a copy only dies when its player does) and sends HIT: who, how much, the weapon (as NODE_WEAPON has it). Which
  drops are its own is the shooter's `damage_by_me` (default 1: a drop of 2 or more that the game's damage record puts
  on its ped or car, or that one of its shots passed by; elaaabozak's VI-MP filter; since 0.2.7, with `melee_blame=1`,
  also one on a copy within reach while its ped fights in melee). A blow with bare fists goes with the unarmed hash
  0xA2719263 (not 0), so the victim's game takes it as a blow (`melee_react`: a cry and a small push).
- The server drops a HIT on oneself, on a player that did not say HELLO_COMBAT, with damage 0, between players
  more than 1000 m apart, or past 20 a second (burst 30); damage over 250 is cut to 250. Then the PvP rule: with
  `vimp_pvp off` no hit goes; a passive player can't hurt or be hurt; on a `teams` server teammates can't. With
  resources running, the scripts' `weaponDamageEvent` (source the attacker; arguments the sender and a table with
  `hitGlobalId`, `hitGlobalIds`, `weaponType`, `weaponDamage`, `damageType` 3 and `willKill` false) can cancel
  it with CancelEvent. What is left goes to the victim alone as HURT, and its game takes the health off its player. The shooter's copy of
  the victim wears no armour, so a HURT is the whole damage: the victim's game takes it from its own armour first
  (the torso, then the other body parts that have a piece) and only the rest from its health.
- When a player's HEALTH node says they died, the server tells its scripts (`playerDied`) and the default `chat` resource says so in the chat to everyone: "A killed B" for the last player whose hit reached them within 10 s, "A ran over B" when that hit came with no weapon (a car), else "B died".
- The victim's HEALTH node then tells everyone; a copy whose player is dead is killed and stays down until its
  player is alive again, and is then made again where they are (`death_sync`). A copy that died here of something
  else while its player lives is made again too.
- SHOOT events of a player's own ped are relayed only within 20 a second (burst 30), with a finite target no
  farther than 1500 m from the shooter.

The rule is the convar `vimp_pvp` in server.cfg: `on` (the default: everyone can hurt everyone), `opt-in` (players
start passive), `teams` (as on, and `/team N`, 1 to 8, 0 for none, protects teammates) or `off`. Chat commands
(answered by the server, not relayed): `/passive` (refused for 2 minutes after hurting a player), `/pvp` (back to
PvP after 30 s, passive until then), `/pvp status`, `/team N`. A player's state is kept by its license (its name
when it has none), so leaving and coming back does not clear the 2 minutes.

## Weapons on the ground

Weapons dropped by players (`server/src/drops.rs`, `client/drops.h`). A client sends HELLO_DROPS after WELCOME;
a server with `vimp_weapon_drops on` (the default) answers the same and sends a DROPPED for each weapon on the
ground, so a player who joins late sees them. An older client or server ignores the five blobs.

- A client sends DROP when its player dies with a weapon or lets one go
  (`weapon_drop_key`). The server keeps it (a finite place within 10 m of the player's last pose; 2 a second,
  burst 4; at most 8 per player, the oldest goes; at most 128 in all) and tells everyone who said HELLO_DROPS:
  DROPPED, and PICKED with 0 for one that made room.
- PICKUP: the server gives the weapon to the first who asks within 4 m of it by their last pose (4 a
  second, burst 8), and sends PICKED with their id to everyone; the taker's game adds it. Asking for one that is
  gone gets a PICKED with 0. A weapon nobody takes goes after 5 minutes (PICKED with 0); a player's drops stay
  when they leave.
- The server writes `drops:` lines (each drop and pick-up, and a count once a minute while any lie).

## Client logs

A server's owner can keep its players' logs to find what went wrong in their games (`client/logup.h`,
`Core::take_client_logs` and `ClientLogs` in `server/src/main.rs`). Off by default.

- After WELCOME a client with `log_upload=1` (the default) sends HELLO_LOGS. A server with `vimp_client_logs on`
  answers the same, says in the chat to that player alone that it keeps their log, and writes a `client log:` line.
  The client then sends its log (`vimp.log`, or the file `log=` names) from its first line, and each line written
  after, as LOG pieces of whole lines (a line over 1024 bytes is cut), about 16 KB a second and only while little
  waits on its reliable channel. A server that keeps none never answers, and nothing is sent.
- The server appends them to `<vimp_client_logs_dir>/<UTC date>/<UTC time>-<name>-id<id>.log` (default
  `client-logs` beside `server.cfg`), one file per visit, which starts with a `#` line: the player's name, id,
  `license:` identifier, and the server's name and version. In a name only letters, digits, `-` and `_` stay.
- Limits: 32 KB a second from one player (past that it is dropped, and the file says how much),
  `vimp_client_log_max_mb` a file (50) and `vimp_client_logs_total_mb` for the folder (2000; past that nothing is
  written and the console says so once). Control characters but tab, new line and carriage return become `?`.
- The client's log holds no password or key. Old files are not removed by the server.
- The last session first: at every start a client keeps its last log as `vimp-<name>-anterior.log`. When that
  session did not close cleanly (its `vimp-<name>-sesion.txt` was still there: a crash, a hang ended by hand) and
  `log_upload_previous=1` (the default), a joined server that requests logs may receive the end of a saved log
  only if the old session joined the same configured server address and the saved file matches its local marker.
  Unattributed, offline, legacy or other-server logs stay local: no previous log lines are copied into the
  current log. An eligible excerpt (`log_previous_kb`, 256) goes first, between two `-----` lines, once a game.
  The origin marker stays local. Nothing new on the wire: the excerpt is part of the same LOG stream. With `crash_log=1` and
  `hang_log_ms` (`client/crashwatch.h`) that log ends with the `crash:` or `hang:` lines that say what happened.
- The server's own console: `vimp_server_log on` (off by default) writes it to
  `<vimp_server_log_dir>/<UTC date>_<UTC time>.log` (default `server-logs`), one file per start, the lines before
  the cfg was read included; `vimp_server_log_total_mb` (500) for the folder.

## Limits on a client's events

As FiveM's server (`server/src/ratelimit.rs`): each EVENT takes one token of `netEvent` (50 a second, burst 200);
past it the event is ignored and takes one of `netEventFlood` (75, 300), past which the client is put out with
"Reliable network event overflow.". Then its name and arguments take that many bytes of `netEventSize`
(128 KB a second, burst 384 KB): past it, "Reliable network event size overflow: <name>". A latent event counts
only once it is whole, against `netEvent` and `netEventFlood` ("Unreliable network event overflow.", FiveM's
words). Convars `rateLimiter_<name>_rate` and `_burst` set them.

## Waiting to be let in

A server with resources asks them about every new player (`playerConnecting`, `server/src/deferral.rs`) before it
answers WELCOME. Meanwhile the player is *connecting*: no entity, no slot, a temporary id from 65000. While the
resources defer, the server sends CONNECTING (a line `resource: message` for each one still at work), at once and
again for each repeated HELLO. It ends with WELCOME or with REFUSE and the reason. A connecting player is given
up after 20 s without a HELLO, and refused ("connection timed out") after `vimp_deferral_timeout` seconds (120).
At most 32 connect at once, 4 from one address; past that a HELLO is not answered yet. "server full" is said
only once the resources have let the player in, so that they can keep a queue.

## Putting players out

A player kicked or banned (`kick`, `ban`, DropPlayer, TempBanPlayer) is sent REFUSE and dropped; for 30 s its
PINGs, and a HELLO of the same session, are answered with that REFUSE again, in case the first was lost. A banned
client's HELLO is answered with REFUSE. A client refused sends no more HELLOs. The short reason fits what an
older client reads (32 bytes); the whole one follows it.

A client that sees `vimpChat.commandFallback: true` in `/info.json` can ask about an unknown slash
command with a reliable EVENT named `__vimp_internal:chatFallback`. For this reserved name only, the
body after the string name is the UTF-8 command line (leading slash included, at most 600 bytes), not
msgpack. The request is subject to the normal chat limit and mute, cannot be sent as LATENT, and is
never dispatched as a resource net event or broadcast as chat. A running resource must listen for
`__cfx_internal:commandFallback` before the server advertises support. If no handler consumes the
request, only the originating player gets an ordinary CHAT reply. Existing CHAT packets are unchanged.

A chat line that starts with `/kick`, `/ban`, `/unban`,
`/banlist`, `/license_links`, `/license_link`, `/license_unlink`, `/record` or the name of a command a server script registered (`RegisterCommand`) is a command, not chat: it is
not shown to anyone, and needs ACE `command.<name>` unless the command is not restricted.

The optional chat mute drops ordinary incoming chat for the current connection, using existing messages without
changing their layout or capabilities. Commands, voice and custom resource messages are outside this mute.

## Game files

A server checks which program files its players' games have loaded (`client/integrity.h`, `server/src/integrity.rs`).
It is always on; an older client or server takes no part.

- After WELCOME the client says HELLO_INTEGRITY. The server answers the same, and the client then sends INTEGRITY:
  every `.asi`, `.dll` and `.exe` in the mods folder (where `vimp.asi` is, and one folder down), loaded or not,
  and every module loaded into the game from outside Windows' own folder. It reads the list again every 30 s and
  sends it again only when it changed.
- A file is: its place (1 the mods folder, 2 the game layer's own folders, 3 anywhere else), its flags (bit 0
  Windows finds a valid Authenticode signature in it, bit 1 it could not be read and the hash is zeros, bit 2 it is
  loaded now), its SHA-256 and its name in lower case without the folder. No path, user name or file content is
  sent.
- The layer's own folders are the layer's folder with everything under it (the folder above `bin\` or
  `target\release\` when its program is there: larp's `bin\larp.exe`, VODKA's `vodka.exe` at the top) and its
  cache (`LARP_CACHE_DIR` and the like, or where the layer keeps it by default), where larp and its forks keep the
  game images they prepare and load as unsigned DLLs (`larp-image-<hash>.dll`). A client that places files so says
  LAYER in its HELLO_INTEGRITY. The client of 0.3.3 does not: its place 2 is only the folder of the layer's
  program, so the layer's other files come as place 3, and the server of 0.3.3 put every player out for them.
- The server takes: `vimp.asi`, `ViceHook.dll` and `xinput1_4.dll` whose SHA-256 is the one of the release the
  client's HELLO names (that release's `SHA256SUMS.txt` on GitHub, asked once and kept 30 minutes; or
  `client-hashes/<version>.txt` beside server.cfg; or the `client.sha256` of the release folder the server runs
  from, for its own version); the modules of the layer's own folders; signed modules from elsewhere; and whatever
  `vimp_allowed_files` names (a SHA-256 or a file name). It refuses: any other program in mods, an unsigned module
  from outside the layer's folders (only from a client that said LAYER; from another one it is written to the log
  and not judged), a client file of a version that is no published release, a report without a
  loaded `mods\vimp.asi`, a report it cannot read, and whatever `vimp_blocked_files` names. When the release cannot
  be looked up (no network), the client's own files go unchecked and the rest is still checked.
- **For now nobody is put out** (`PUTS_OUT` in `server/src/integrity.rs`): the server writes
  `integrity: <player> would be refused: ...` to its log, once for each different list, and the player stays. What
  follows is what it does when it puts players out.
- A refused player is put out with REFUSE (see "Putting players out"); the text names the files. A client that
  says this server's version or a newer one and has sent no report 120 s after it joined is put out too. An older
  client, which a server lets in only when `vimp_min_client_version` was lowered, cannot report and is not asked.
- A player whose address is the server's own machine (loopback) is never put out for its files: the log says what
  would have been refused.
- The report is the client's word. It finds a trainer dropped in mods, a changed `vimp.asi` and a DLL injected into
  an unchanged game; a client changed to lie passes. What players may do is decided by the server's own checks.

## Per-server keys

[SERVER-KEYS.md](SERVER-KEYS.md) explains this for server owners. A game with `server_keys` on (the default since 0.3.1-beta.5) ends its HELLO, after
the client version, with `u8 length + server key`: 16 to 64 letters and digits (the game sends the first 40 hex
digits of `HMAC-SHA256(secret, "vimp-server-key:" + address in lower case)`, from a secret that never leaves the PC).
The install key field keeps its place:

- **A server new to that PC:** the install key field holds the server key too, so the install key is never sent there,
  and an older server makes the player's license of the server key.
- **A server that PC played on before** (the launcher's `--known-server`, or `license-servers.txt`): the install key
  field holds the install key, as before.

A server that does not know per-server keys stops reading before the field; nothing else changes for it.

A server that knows them (`vimp_server_keys`, on by default; `server/src/keys.rs`) takes the license as follows:

- A server key it has linked: the license it is linked to.
- The install key with a server key not linked yet: the install key's license, and the two are linked (kept in
  `server-keys.txt`).
- A linked license with no server key, or with another server key: REFUSE, "Server key needed (server_keys)".
- A server key alone: a license of its own.

After WELCOME it sends `HELLO_KEYS` (blob 49, below), and only to a game whose HELLO had a server key. A game that
gets no `HELLO_KEYS` is on an older server or one with `vimp_server_keys 0`. It changes nothing for that game: the
choice of key was made before HELLO.

## Rules

- Distance rates (after 0.3.3-beta.3; always on, vehicles too): the server passes a
  player every pose of what is within 50 m of it, and of what is farther one every 50 ms of the poses' own times to
  150 m, every 100 ms to 300 m and every 200 ms past it (`entities::rate_interval_ms`, `rate_due`: on average, so 30
  a second thinned to 20 sends two of three), and every pose of what it aims at (its WEAPON node aims within 12 m of
  the entity). A pose held back goes at no tick either.
  Nothing changes on the wire: a receiver measures each sender's interval itself (`adaptive_delay`). A game sends its
  pose 30 times a second, near or far, on foot or driving (fixed since 0.3.3; 0.3.3-beta.3 to beta.11 sent 30 near
  another player on foot and `vimp_pose_hz` otherwise).
- Corrections (after 0.3.3-beta.6, client/blend.h): a person's copy is carried past its newest pose for at most
  `vimp_ped_run_on_ms` (150; 250 before). The on-foot player target starts braking halfway through that horizon and
  supplies zero velocity at the end. Between player samples, gait can follow the closer sample but discrete flags stay
  on the older sample until the new sample's time. A step of the point it follows that its own motion does not explain (a late pose, the end of a pause) is eased out over `vimp_error_blend_ms` (200; 0: followed at
  once, as before) instead of followed at once. A step past `teleport_m` (8 m) is not eased. Nothing changes on the
  wire.
- Cars in the present (after 0.3.4, client/vimp.cpp `carTime`, client/interp.h `carryOn`): a remote car is drawn
  where its driver is now on the shared clock, not `delay_ms` behind as people on foot are. Past its newest pose it
  is carried on by its velocity, turning at its spin, for at most `vimp_car_predict_ms` (300; a line slower than that
  shows it that far past its newest pose); once even the time people are shown at passes that, its driver has gone
  quiet and it brakes to a stop in 0.5 s. A new pose that moves the point it follows is eased in over
  `vimp_error_blend_ms` like a person's; a step past `car_snap` (15 m) puts it there. Until then a car aimed 80 ms
  past the time people are shown at, at most 60 ms past its newest pose. Nothing changes on the wire.
- Range: an entity enters your view within 300 m and leaves beyond 350 m (`--range`). A player with
  no pose yet sees every entity that has one. Entering sends ENTITY and then every node; leaving
  sends GONE.
- A player who sends nothing for 20 s is dropped, with all its entities. A client that hears nothing
  from the server for 8 s joins again. A client that gets no pose of an entity for 5 s removes it.
- Session number: a random u64 per start of the client (it starts over when it joins again: its reliable lanes
  begin at 1 again), after the password in HELLO; the key and the password fields then always go, empty when
  there is none (the server takes an empty password as none). The server repeats it in WELCOME. A HELLO from
  a player's address with the same number (a lost WELCOME, a repeated or late HELLO) gets the WELCOME again; with
  another number the old session goes ("reconnecting") and a new one begins. The server remembers the last 4 numbers an
  address replaced: a HELLO with one of them (a late copy from an earlier start) is ignored, with no WELCOME and
  no drop. A client takes no WELCOME that
  repeats another number (one for an earlier start, late). An older client sends none and is answered as
  before; an older server reads the key and the password where they always were and nothing after them (a
  client with no password then hears "wrong password" from an older locked server, not "needs a password").
  A HELLO with the same install key and name from another address drops the old session too.
- Playback (the game client, `client/jitter.h`): it stamps and draws with a millisecond clock from the performance
  counter (GetTickCount64 moves in 15.6 ms steps), and with the shared clock's offset reached a little at a time
  (0.05 ms a ms; past 250 ms off at once), so a new PING/PONG estimate does not make every remote jump. Each sender's
  newest poses are measured as they come (the shared clock then minus their time); a remote is drawn behind by the
  90th percentile of the last 60 of them plus one pose interval (50 ms) and 10 ms, never under `delay_ms` nor over
  `delay_max_ms` (400), moving toward it at 0.15 ms a ms up and 0.03 down. A vehicle goes with its owner's.
  Replicas of one owner reuse the same lateness percentile until another observation arrives, not the final delay.
  The interval in that target is each sender's own (the median gap of its last ~20 pose times, 20..100 ms). With
  `adaptive_delay=0` a sender whose poses come further apart than ours (a person shared at `npc_rate` 10, every
  100 ms) is drawn that much further behind than `delay_ms` (the median of its last 15 gaps, less ours, at most
  200 ms), or its timeline runs past its newest pose between two of them (carried forward, then pulled back: it shook).
- A remote with no pose for 5 s (the network stopped, then came back before the client joined again) loses its copy
  but not its record: the server still counts it in range and sends no ENTITY again, so its next pose makes it again.
  It is forgotten after 60 s without news, or at its GONE.
- The server never simulates anything. It keeps the latest pose and the newest nodes of each entity,
  and forwards events.

## Tests

- `cargo test`: round trips; the reliable lane over a simulated network (10 % and 30 % loss, delay,
  jitter, duplicates); the server with simulated clients. The server tests cover the late joiner, the
  newest node, events in order and on time, range, claimed vehicles, and a real recording replayed
  and measured.
- `wire_test`: the C++ side (`client/wire.h`) against a running server, with datagrams dropped
  both ways. `tools/test-client.sh --server target/release/vimp-server` runs it on Linux, as every pull request does.

## Protocol Extensions (Sync Plan Phases 0–5, backwards-compatible)

All extensions below are negotiated via capability blobs or added as new node/event/blob kinds and optional trailing fields so 0.2.x and 0.3.0 peers continue working unchanged.

### New Message Types (negotiated via `KIND_HELLO_NET`, blob 41)

| Type | Name | Body | Capability bit |
|---|---|---|---|
| 22 | `REL_BATCH` | `u32 ack_upto`, `u32 ack_mask`, `u8 count`, `count × (u32 seq, item)` | `NET_BATCH` (bit 0) |
| 23 | `TOKEN_WRAP` | `u32 session_token`, then inner message type byte + body | `NET_TOKEN` (bit 3) |
| 24 | `SNAPSHOT_QUANT` | `u32 seq`, `u8 count`, `u8 flags` (bit 0: `u32 ack_upto, u32 ack_mask`; bit 1: `u32 base_seq`, delta snapshots only), then `count × (u16 net, u32 t, u8 mask, quantized fields)` | `NET_QUANT` (bit 1) |

**Angles in `SNAPSHOT_QUANT`.** Heading is a u16 in steps of 360/65536 and pitch and roll are i16 hundredths, all of a
radian (the format was drawn up for degrees; the steps are 0.3 and 0.6 degrees). A negative heading is sent as the same
direction from 0 to 2 pi. Pitch and roll are left out only when both would be sent as 0. Up to 0.3.7-beta.1 the server
turned a negative heading round by 360, which faces another way, and left out tilts under 0.05.

**Range of `SNAPSHOT_QUANT` positions.** An absolute position is three `i24` in millimetres, so a coordinate is exact
within +-8,388.607 m and clamped to it beyond (the entity is drawn at the edge). `testdata/rec-larp1.csv`, the one real recording we have, runs from x -2,182 to -2,154 m and
y -5,722 to -5,648 m: 68 % of the range on its largest axis. No map extent is known that comes near +-8.4 km, so the
format stays; if the map turns out to be larger, a capability bit would switch to 2 mm steps (+-16.7 km), which a
client would announce in `HELLO_NET`, with `SNAPSHOT` (full `f32` poses) as the fallback for any entity out of range.

Optional `SNAPSHOT` tail `SNAP_ACK` (`u8 2`, `u32 upto`, `u32 mask`) rides after `SNAP_SPIN` (if any) when `NET_BATCH` is negotiated. 

**Delta snapshots were removed.** `NET_DELTA` (bit 2 of `HELLO_NET`, N4) used to let the server send `SNAPSHOT_QUANT` entries as deltas against a baseline the client confirmed with a trailing `u32 snap_seq` on `ACK`. It measured worse (upload 19 -> 38 kbps, server CPU +65 %, a small download gain), so the server never sets `NET_DELTA` and never sends the `base_seq` form. A client that still asks for `NET_DELTA` or appends `snap_seq` to its `ACK` is served normally: the server ignores both. The bit stays reserved and the client's decoder for the `base_seq` form stays, so old and new sides keep working.

### New Blobs (41–48)

| Kind | Name | Body | Direction |
|---|---|---|---|
| 41 | `HELLO_NET` | `u8 flags` (`NET_BATCH`, `NET_QUANT`, `NET_DELTA` (reserved: never answered), `NET_TOKEN`, `NET_PLAYER_BASELINE`), optional `u32 token` (server -> client) | both ways |
| 42 | `HELLO_OBJECTS` | client: optional `u8 flags` (`OBJECTS_TRUE_BROKEN` = 1: it reports an object as broken only when `HAS_OBJECT_BEEN_BROKEN` says so); server: empty | both ways (S4). A client that sends no flags (before this) read `GET_OBJECT_FRAGMENT_DAMAGE_HEALTH`, which is 0 for every object that does not break, and reported those as broken: the server sends it the broken objects as before but ignores its `OBJ_STATE` |
| 43 | `OBJ_STATE` | `u32 model`, `f32 x, y, z`, `u8 state` (`OBJ_BROKEN`, `OBJ_LOOTED`, `OBJ_FRAG`), `u8 frag_idx`, `u16 flags` | both ways (S4) |
| 44 | `NPC_RELEASE` | `u16 net` | client -> server (`vimp_npc_handover`, S10) |
| 45 | `HELLO_TRAFFIC` | client: empty; server: `u8 max_traffic`, `u8 max_parked`, `u8 flags` (bit 0 handover, bit 1 parked) | both ways (S13–S16). Not sent or answered for now: clients from 0.3.6 never send it and servers from 0.3.6 do not answer it, so the game's own cars are not shared (servers from 0.3.5-beta.1 to 0.3.6-beta.5 answered it always). Where two players meet, one game makes the cars, as for people ("The game's own people"), with `traffic_radius` + 25 m as the keep range; the others drop theirs (GONE) and remove them with the people in them who are not players. A traffic or parked car a player drives is that player's car from then on: the server forgets its traffic kind (handed over and kept like any player's car), clients forget it on its KIND_OWNER, and a game that gets into a car it shares as traffic sends GONE for it before claiming it as its own |
| 46 | `TRAFFIC_RELEASE` | `u16 net` | client -> server (`vimp_traffic_handover`, S16) |
| 47 | `HELLO_CRIME` | empty | both ways (S17–S21) |
| 48 | `CRIME_EVENT` | `u8 kind` (1..6 robbery/register/safe/alarm), `u32 loc_hash`, `f32 x, y, z`, `u8 state`, `u16 actor_net` | both ways (S17–S21) |
| 49 | `HELLO_KEYS` | `u8 state`: 0 a license of its own here, 1 its license from before, linked now, 2 its license, by the server key linked before | server -> client, after WELCOME, to a game whose HELLO ended with a server key ([Per-server keys](#per-server-keys)) |
| 50 | `HELLO_JS` | empty | client -> server, before HELLO_SCRIPTS: it runs JavaScript client scripts (a vimp.asi built with `VIMP_JS`, `js=1` in its vimp.ini; docs/JAVASCRIPT.md). Its START then lists a resource's `.js` client scripts with the `.lua` ones, in the manifest's order. An older server ignores it and lists only the `.lua` ones |
| 51 | `HELLO_CS` | empty | client -> server, before HELLO_SCRIPTS: it runs C# client scripts (a vimp.asi built with `VIMP_CSHARP`, `cs` on in its vimp.ini for this server; docs/CSHARP.md). Its START then lists a resource's `.net.dll` client scripts too, in the manifest's order. An older server ignores it and lists none of them |

`HELLO_NPCS` (27) server flags byte adds bit 1 (`NPCS_HANDOVER = 2`) when `vimp_npc_handover` is enabled.

### New Nodes (14–20) and Events (8–9)

| Node | Name | Data | Feature |
|---|---|---|---|
| 14 | `ACTIVITY` | `u8 kind` (0 none, 1 scenario, 2 phone, 3 converse), `u32 scenario_hash`, `u16 target_net`, `u8 flags` | S5. A player sends kind 1 while its ped is in a scenario, with the hash of the one a resource asked for (`TaskStartScenarioInPlaceHash`, `TaskStartScenarioAtPosition`), else, since #326, the type of one the game started (a bench, a wall to lean on) when its game confirms it, else 0; a receiver plays a non-zero hash on the copy while it lasts and leaves 0 alone. Kind 2 on a player is the held phone on foot: flags = state + 1 (0 calling, 4 in call, 5/14 closing, 9 home, 13 camera). The scenario and target fields are zero for phones. Malformed phone nodes and legacy zero flags are ignored; a later non-phone activity replaces the phone state. Old clients ignore phone rendering; new builds keep it off unless explicitly built with the experiment |
| 15 | `NPC_REACT` | `u8 reaction` (0..5 flinch/knockdown/hands_up/flee/cower), `u16 actor_net`, `u32 t` | S9 |
| 16 | `TRAFFIC` | `u8 kind` (0 player, 1 driven, 2 parked), `u16 driver_npc_net` | S13–S16 (`traffic_sync`, `parked_sync`) |
| 17 | `WANTED` | `u8 stars`, `u32 score`, `f32 x, y, z`, `u8 flags` | S17 |
| 18 | `AIRCRAFT` | `u8 rotor_pct`, `u8 gear_state`, `u8 flags` | S26 |
| 19 | `VEH_DAMAGE` | `u32 detached_mask`, `u8 deform_count`, `deform_count × (i8 x, y, z, u8 mag)` | S27 |
| 20 | `PED_PROPS` | `u32 prop_model`, `u16 bone`, `u8 flags`, `u32 hair_hash` | S28 |

- `VEHSTATE` (`flags2` trailing byte) adds bits 1 `kHorn`, 2 `kEngineOn`, 3 `kSirenAudio`, 4 `kDoorsLocked`, 5 `kRadioKnown` (followed by `u32 radioStation`).
  Bit 1 is set while the driver presses the horn (`_IS_PED_PRESSING_HORN`), and a copy sounds its horn until the bit
  clears. After 0.3.5-beta.1, bit 6 `kBodyKnown`: two more bytes follow, after the radio station when there is one:
  `u8 dirt` (0..15, the vehicle's dirt level 0..1 in 16 steps) and `u8 flags3` (bit 0: the convertible roof is down or
  going down; bit 1: the vehicle is on fire, IS_ENTITY_ON_FIRE). A copy takes its driver's dirt, lowers or raises its
  roof, and is set on fire (START_ENTITY_FIRE) while its driver's burns; a fire lit that way is put out when its
  driver's is. An older reader stops before them; a
  copy whose driver never sets bit 6 keeps its own.
- `MOTION` adds state 12 (`MOTION_PARACHUTE`, S31), bit 2 (`MB_INJURED`, S29) and, after 0.3.3-beta.6, bit 3 (`MB_CHUTE_OPEN`): with state 12, the chute is open; without it, free fall. A receiver that does not know the bit reads state 12 alone.
- `MOTION` adds, after 0.3.3-beta.10, bit 4 (`MB_LADDER`): the player is on a ladder (`_IS_PED_CLIMBING_LADDER`). A
  receiver that knows it (`ladder_sync=1`, the default) puts the copy on the ladder with `TASK_CLIMB_LADDER`; one that does
  not plays the motion alone.
- `MOTION` adds, after 0.3.4, bit 5 (`MB_UNDER`), with state 6 (swimming): the player is wholly under water
  (`IS_PED_SWIMMING_UNDER_WATER`). A receiver that knows it gives the copy the game's diving motion state and puts it
  at its player's depth; one that does not plays the swim alone, at the surface.
- `MOTION` adds, after 0.3.5-beta.7, bit 6 (`MB_LEAVING`), with state 10 (in a vehicle): the player pressed the
  leave key (F) while seated, with the keyboard the game's (not the chat, a menu, the console or a page). It stays
  on until the player is out, or 3 s if they are still seated then. A receiver that knows it starts the copy getting out
  at once (`TASK_LEAVE_VEHICLE`), held out until the VEHICLE node says its player is out too, and seats it back the usual
  way if the bit goes off while its player still sits; one that does not waits for the VEHICLE node, as before.
- `EVENT_RELOAD` (8): `u64 weapon_hash` (S22). New senders use the canonical weapon item hash.
  An observer may map an older weapon-info hash through the copy's inventory. Unknown/empty payloads,
  missing copies, a different held item, or events more than 500 ms behind the observer's playout time
  do not apply a reload. The wire shape is unchanged.
- `EVENT_PROJECTILE` (9): `u32 weapon_hash`, `f32 x, y, z`, `f32 vx, vy, vz` (S30), then, after 0.3.5-beta.2,
  `u64 model` and `f32 fall` (m/s2, 0 or less). A player's game sends it for each projectile it launches (a thrown
  grenade, molotov or sticky bomb, a rocket), found with `_GET_PROJECTILE_LAUNCHED_BY_PED`: where it left, its speed,
  its model and how fast it falls (read again 150 ms later), at the moment it was launched. A receiver that knows the
  two new fields shows a stand-in of that model, with no collision and nothing that can go off, on that curve until it
  rests on the ground, and removes it when an explosion is shown within 6 m of it (the blast comes as
  `EVENT_EXPLOSION`) or after 8 s flying or 15 s at rest. The 28-byte message of older games (any projectile near the
  player, with the player's own position and no speed) is counted and not shown; an older receiver counts both.
- `EVENT_TELEPORT` (10, after 0.3.3-beta.6): `f32 x, y, z`. A player's game sends it
  at the moment of its pose that moved more than 8 m from the one before faster than 60 m/s, or after a pause of a
  second, on foot. A receiver draws no way between the two poses (the one before until that moment, then the one
  after) and places the copy there once its timeline reaches it. A side that does not know it plays it as nothing.
