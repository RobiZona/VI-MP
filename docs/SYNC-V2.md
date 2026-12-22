# VI:MP sync v2 (design, hito 3)

## Why not FiveM's way

FiveM (OneSync) does not copy a player with natives. It hooks GTA V's own online code: the game
serialises every networked entity as a *sync tree* of *data nodes* (movement, appearance, task tree,
game state...). FiveM's server stores and forwards those nodes, and the other game builds a *clone*
from them. The clone runs the game's own clone tasks, so animations, clothes and actions come out
right without any work of FiveM's.

GTA VI here is the Xbox build under larp. Its binary (`game_scarlett_master.exe`, 120 MB) has no
class names: `CNetObjPed`, `netSyncTree`, `DataNode`, `rage::` all appear 0 times. Finding the online
code, if it shipped at all, means reverse engineering without symbols. That is months of work, so we
take FiveM's *architecture* and drive it with what we can reach: natives through ViceHook.

## What we take from it

1. **Network entities, each with an owner.** Players first; later the vehicle a player drives (the
   driver owns it) and the NPCs a host chooses to share. Each has a network id, given by the server.
2. **State in nodes, not one pose.** Each node has its own rate and its own reliability:

   | node        | contents                                     | sent                   | channel    |
   |-------------|----------------------------------------------|------------------------|------------|
   | movement    | position, velocity, heading, gait, flags     | 20 Hz                  | unreliable |
   | appearance  | model, outfit/clothes (when found)           | when it changes        | reliable   |
   | weapon      | weapon in hand, aiming                       | when it changes        | reliable   |
   | vehicle     | vehicle net id, seat                         | when it changes        | reliable   |
   | health      | health, armour, dead                         | when it changes, ≤4 Hz | reliable   |
   | events      | jump, enter/leave vehicle, shoot, melee hit  | when they happen       | reliable   |

   *Unreliable* means the newest one wins and a lost one is not resent. *Reliable* means a sequence
   number, the server's ack, and a resend until acked.
3. **The server keeps the last copy of every node.** A player who joins or comes into range gets the
   full state at once. Today, a lost PLAYER_INFO leaves a random ped.
4. **Scoping.** The server sends each player only the entities within range (already 300 m), with
   rates that drop with distance.
5. **Sender time, not arrival time.** Each packet carries the sender's clock, synced through
   PING/PONG. The receiver plays everything (poses and events) on one timeline, a fixed delay behind.
   A jump then happens where it happened, not when the packet arrived.
6. **On the receiver, one applicator per node.** Each is measured on its own in the mirror test.

## How each piece is tested

- **Rust, no game:** encode/decode round trips of every message. A simulated network (loss, jitter,
  reordering, duplication) for the reliable channel and the node store: everything acked arrives once
  and in order, and a late joiner gets the full state.
- **Interpolation and timeline, no game:** the C++ playback code moves to its own file. A small test
  exe feeds it a recorded CSV through the simulated network and checks the position error.
- **In the game, one instance (dev=1 and mirror=1; every test key here needs dev=1 or VIMP_DEV=1):** a copy of you 1.5 s behind, driven through the real
  receiver. Every 10 s the log gives one number per node: position error, gait match, jumps
  reproduced N/M, vehicle and seat match, model and outfit match.
- **Experiments that pick themselves:** where a native's arguments are unknown (TASK_JUMP...), the
  mirror tries each candidate in turn and the log says which works (`jump test:` lines).
- **Record/replay:** the server's `record` command (or `record=1` in a development client, on foot only) writes a
  file and `vimp-bot --replay` plays it as another player, car included, so the same route can be repeated after
  every change ([RECORDING.md](RECORDING.md)).

## Open questions, answered by probes

- **Clothes.** There is no ped-component native in the known list. Jason and Lucia are
  "perschars": the probe calls `_GET_PERSCHAR_INDEX_FROM_PED_INDEX` and `_GET_PERSCHAR_OUTFIT` on
  us, guarded, to find whether the outfit is an id we can send and apply. Answered: the index reads,
  the outfit and character hash read 0. Copies of Jason and Lucia are made with their own model
  (the logs show it, never "can't be made here"); what a player wears goes as the OUTFIT nodes
  (PROTOCOL.md).
- **Jump.** Which TASK_JUMP form works on a non-player ped (jump test).
- **Vehicles.** Creating one is `spawnVehicle`. Putting a ped in a seat is `SET_PED_INTO_VEHICLE`.
  The driving itself is the movement node of the vehicle entity.

## Status

**Stage 1 (done, no game needed):**
- Protocol 2: entities with owners, versioned nodes, the reliable lane, events and the shared clock
  (docs/PROTOCOL.md).
- A server with no socket inside (`server/src/lib.rs`).
- The protocol client in Rust (`proto/src/client.rs`), used by vimp-bot.
- The C++ copy (`client/wire.h`), used by vimp.asi.
- Tests:
  - `cargo test`: 30+ tests.
  - Replaying a real recording through the server with 30 % loss: about 3 cm average error, 15 cm
    at p95, drawn 150 ms behind.
  - `wire_test.exe`: C++ against a real server with 30 % loss, everything passes.
- In the game client:
  - The model goes as the APPEARANCE node, and a model change remakes the ped.
  - A jump is an EVENT, played on the receiver's timeline at the moment it happened.
  - Poses are placed by their shared-clock time, not by arrival.

**Stage 2 (done, no game needed for its tests):**
- Vehicles as entities. The driver CLAIMs its car and sends its pose, with pitch and roll in the
  pose, and its model. The other games create a copy and place it on its timeline (position,
  rotation, velocity).
- Seats: each player's VEHICLE node says which vehicle and seat. The others put its ped in that
  seat, in the copy or in their own car (a passenger of mine). ENTER/LEAVE_VEHICLE are events.
- Weapon: the WEAPON node (weapon in hand, aiming), shown on the name tag. It is also put in the
  ped's hand, guarded (this build has no GIVE_WEAPON_TO_PED, so that may do nothing).
- Shots: SHOOT events with where they went, shown and logged. Nothing is hit.
- Health: the HEALTH node, on the name tag.
- The mirror does all of it: a copy of your car beside you with its copy of you in the same seat.
  The log gives "in the same seat N%" and how far the car copy is.
- Tests:
  - Rust: a ride in someone else's car, a late joiner, only the owner moves a car, weapon, 12 shots
    in order, the newest health (30 % loss).
  - wire_test.exe: a car, its pitch and roll, and the VEHICLE node through the C++ side.

**Network pass (no game needed for its tests):**
- The server forwards every pose that came since its last tick, not only the newest: a game sends when its frames
  come, out of step with the tick, and one pose in five was lost on a perfect network (`cargo test`:
  `every_pose_reaches_the_others_whatever_the_senders_rhythm`).
- The game client's clock is the performance counter: GetTickCount64's 15.6 ms steps put our poses' times up to
  15 ms off, their velocity up to 30 % off, sent poses every 62 ms instead of 50, and remotes drawn in jerks.
- Poses go every 50 ms on average whatever the frame rate.
- Adaptive playback delay and the clock slew (`client/jitter.h`, `jitter_test.exe`): over a simulated internet (25 ms
  each way, 20 of jitter) 57 % of frames were past the newest pose with 120 ms; 0.2 % adaptive (184 ms). On a LAN it
  stays at `delay_ms`.
- A remote with no news for 5 s comes back when its poses do (it was forgotten for good: the server sends no
  ENTITY again for something still in range).

**Outfit sync (shipped 0.2.7+, Kerosene pass 2026-12):** `NODE_OUTFIT` via the outfit pool (`outfitsync.h`); optional
`outfit_mode` 1/2 adds MetaPed inventory dress from [Kerosene](https://github.com/ACDevkit/Kerosene); format 2 sends
MetaPed category per item; see [`docs/notes/KEROSENE-SYNC.md`](notes/KEROSENE-SYNC.md).

**Vehicle paint / siren (Kerosene-inspired):** optional PAINT1/PAINT2 items and the siren flag (always on) in extended `VEHSTATE`
([`docs/notes/VEHICLES-KEROSENE.md`](notes/VEHICLES-KEROSENE.md)).

**Later:** handing a car to a new driver; giving the weapon for real (find the native); emotes (`EVENT_SCENARIO`,
[`docs/notes/EMOTES-SYNC.md`](notes/EMOTES-SYNC.md)); a pass on driving the ped, measured with the mirror.

**World pass 1 (0.3.0, tests without the game; needs checking in game):** what one player sees, the others see.
Every part is on by default since 0.3.0-beta.8 (it was off in beta.7) and can be turned off on its own (client
and server); each logs a line a minute with its counters.
- Parked cars stay: a car left behind is given to the server (blob PARK) instead of going from the others' games; it
  stays where it stands for `vimp_vehicle_keep` minutes (`car_park`; `cargo test`: `a_car_left_parked_stays_in_everyones_game`).
- Explosions: each game finds the explosions near it and tells them once (EVENT_EXPLOSION); the others show them
  (`explosion_sync`; `an_explosion_reaches_the_others_once`). Part of the plan's S30 (projectiles in flight: not yet).
- Wrecks: a car that blew up says so in VEHSTATE (flags2); its copies blow up too (`veh_wreck`; wire_test).
- The clock and weather from the server, the plan's S2 and S3 (`vimp_world`, `world_sync`; world.rs tests and
  `games_are_told_the_servers_clock_and_weather`): a running, real or no clock, one weather or a weighted list that
  cycles in order or at random, a blend between weathers, and every convar live through SetConvar.
- The siren (D7) and the horn (D6) were found in the exe later; the horn's natives with rage.tools' names (vehsync.h).
  Not yet: reading the indicators (no GET_VEHICLE_INDICATOR_LIGHTS in this build's table).

### Player presentation playtest (F2, F3, F5, F7, C1)

Use two game clients on an isolated server. Give each take a run ID and record the sender, server and observer
logs. Keep the build, runner, rate, route and camera fixed across takes; use the observer video to corroborate
the native-task diagnostics. Headless bots exercise delivery and state, not sender capture or rendered animation.

- F2/F3/F7: replay walk, sprint, abrupt stop, 180-degree turn and jump-to-seat transitions first on a clean link,
  then with controlled brief pose gaps. Check the copy stops inside the prediction horizon, recovers smoothly
  on the next pose, and does not adopt a future stance. Record target velocity, overshoot and recovery magnitude.
- F5: crouch still and moving; stand and repeat after a model swap or a streamed-out copy returns. An unreadable
  head measurement is inconclusive. Verify one unknown model does not affect the crouch path of another body.
- C1, follow-up experiment only: make two temporary same-build test binaries for
  `TASK_GO_TO_COORD_WHILE_AIMING_AT_COORD`. Compare the current game call against `raise=1, flags=16` reported
  in [FasterMP's tested catalog](https://github.com/traidy2222/FasterMP/blob/0db947992a6f0abd84cdfda5229a5a9ad0b04049/crates/larp-mod-api/natives/reference/TESTED.md#L125-L135).
  Walk and strafe without firing; compare raised pose, turn tracking and task churn, and verify neither fires.
  Repeat standing, moving and at stop. The argument pair is not a production change or a new player setting.
- For aim timing, compare clean and burst-delivered aim sequences (slow sweep and an abrupt reversal).
  Log capture, arrival, render and visible task application separately. Receipt-based extrapolation now floors the
  sample spacing at the configured aim cadence and rejects more than the current aim retask angle. Evaluate an optional negotiated aim
  sample time on the existing shared-clock timeline before changing the extrapolator; preserve the current
  receipt-based fallback for clients that do not negotiate the capability. Do not order weapon changes by
  untrusted sample time; those still belong to the versioned reliable state.
