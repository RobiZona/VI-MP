# Sync Plan In-Game Test Checklist (S35)

Every feature in Phases 0–6 is **on by default**, with no switch: it is tested in game on `develop` and verified via its 60-second `vimp.log` counter line. If it fails, it is fixed or removed. Each `HELLO_*` capability is negotiated with the player's game, so older games are served as before. The convars left below only tune a feature (a radius, a limit, a rate).

## Quick look: everything a player does, side by side

`ensure synctest` on the server, `vimp-bot --synctest --server <ip>:7788`, then `/synctest` in game (on foot).
You are taken to a runway of the airport and fifteen bots line up in front of you, one lane each
(`server-data/resources/synctest/README.md`). Look for copies that slide, lag, snap, float, skip an animation or
stand in the wrong pose. It starts by itself 15 s after a player joins with the bots there
(`Config.autoStartAfter`), for unattended runs.

For an isolated test, use `vimp-bot --synctest --lanes shoot --server 127.0.0.1:7788`. Use the real game as
observer and run `/synctest`. Exactly one `sync-shoot` bot joins and runs the same timed sequence on every start.
`--lanes reload,teleport,turn` selects several lanes; the layout is independent of argument order. Use
`--list-lanes` for names, and leave `--lanes` off for the original fifteen lanes. To run the melee lane,
include its partner (`--lanes melee,shoot`); the same goes for `duel,victim`, `brawl,rival`, `grab,held` and
`gunner,driveby`. `--count` and `--names` do not apply in sync test mode.

### Without a game: PASS or FAIL for each lane

    vimp-server --bind 127.0.0.1:7788 --max 64
    vimp-bot --server 127.0.0.1:7788 --synctest --check

One more client joins, watches every lane (or those of `--lanes`) for a minute as another player's game would, and
says for each whether what arrived is what its bot set out to do: speeds, stances, shots in order and aimed, health
after each hit, seats, lights and so on (`bot/src/judge.rs`). It exits with 1 if any fails. All 49 lanes and the
watcher need 50 places on the server. Run it without the `synctest`
resource, which sends `swim` to the sea, out of the watcher's sight. `cargo test -p vimp-bot --test lanes_observed` does the same in memory in seconds,
also with 30 % loss, outages and a player who joins late; `VIMP_SEEDS=100-160` tries more networks. Both check what the
protocol delivers. What the game draws from it still has to be looked at, with the table below.

For F2, run `--lanes run` and `--lanes sprint` separately. Watch both ends for at least a minute.
Check that the legs keep moving at 4 and 6.5 m/s, that the copy brakes near the marker and that it turns
before starting back. An on-foot bot moved more than 8 m by a new lineup sends `EVENT_TELEPORT` once (a scripted lane, `crouchshoot` to `jumpout`, from 1 m).
Keep that intentional reset separate from mid-leg movement. Check the per-second `placed` counts and
the cumulative `snaps` in the client log as well as the large placements in `tools/synctest_report.py`.
The `trimmed` count includes small corrections during a stride and while braking. Inspect the animation
even when the position error is small.

For F7, run `--lanes jump` alone and keep the bot in view. Check the `jump test:` lines for animation,
rise and horizontal travel on at least 12 jumps. Compare the rise with the bot's 0.55 m arc and check both
feet leave the ground without the copy running forward. Mark idle-camera intervals separately because the
game may stop animating the ped off screen. Use `--lanes runjump` separately for moving takeoffs.

`tools/synctest_report.py <vimp.log>` turns the log of a game that watched the bots into one row per lane: how far
each copy was from its pose, how far behind it was drawn, jumps played, getting out, shots shown, and how still each
parked car stood (`--since`/`--until` pick a time window, `--lanes` some lanes, `--csv` writes the table). Run it
before and after a change to compare. A server with `vimp_client_logs on` keeps every player's log, so the runs of
other players are read the same way. Its last column only says where to look. A bot's seconds in its seat count in
the car columns, not in the on-foot ones (the driver sits a metre from its pose on purpose).

| ID | Lane | What the observer must verify |
| --- | --- | --- |
| F1 | `turn` | The copy changes heading in place without translating or changing gait. |
| F2 | `gait` | The copy walks, runs, sprints and brakes to a stop in order (the bot speeds up and brakes as a player does) without sliding past the endpoints. |
| F3 | `stopturn` | It brakes to a stop at the same point, turns 180° in place, runs back and stops, then steps to the side and back (the strafe), without snapping. |
| F14 | `injured` | Limp appears on the injured leg and is cleared on the healthy leg. |
| F15 | `teleport` | The copy alternates between the ends of the lane, with no intermediate path drawn. |
| C2 | `shoot` | Each scheduled shot in the clip produces one remote firing animation, flash and audible shot. |
| C8 | `reload` | It aims down its lane and fires a few rounds, lowers the pistol and reloads: the reload is visible (a copy with a full clip plays none, so the bot fires first). |
| D2 | `doors` | On a compatible model, each of the six slots opens and closes on its own. Observe a full 48 s loop after seating. |
| D4 | `lights` | The parked copy cycles off → low beams → high beams → off (use a dark test site). |
| D8 | `engine` | The parked copy matches the engine state through on, off and on again. |
| D10 (health/repair only) | `vehhealth` | The copy takes body and engine health separately and returns to full. Smoke/fire is a separate check. |
| D11 (door only) | `detach` | On a compatible model, door slot 0 detaches and is restored by repair. Dents and bumpers are not covered. |
| D12 | `tyrewindow` | On a compatible model, tyre slot 0 bursts, window slot 0 smashes (its glass falls: the copy is older than 5 s; `windows ... did not smash: removed` in `vimp.log` means this model has no such glass), and both return on repair. |
| C12 | `car` with `--hit-cars` | Sit at the wheel of a car of your own within 60 m of the `car` lane's bot: every 6 s it breaks one of your windows (and every other time a tyre) as a player who shot it would. In `vimp.log`, `veh hits: ours (vehicle N): windows 0x.. tyres 0x.. broken by another player` and then `veh state: ours ... sent` with them; others see them broken. Shoot a window of the bot's car: `veh hits: vehicle N: we broke windows ...` and the bot prints `hit: a player broke ...`. |
| X2 | none: `vimp-bot --scenario ram --server <ip:port>` | No game needed: pairs of bots, one drives into the other's parked car at 10, 20 and 35 m/s, with 40 and 200 ms of ping. The `before` rounds must say the car was the driver's before the touch, and it ends with `ram: ok`; the `touch` rounds ask at the touch, to compare. The server logs `... is about to hit it (N m away, closing at N m/s)`. In a game: drive into another player's parked car; `vimp.log` says `push: our car is about to hit vehicle N ...` and the car is thrown in both games. |
| W13 | none: `vimp-bot --scenario props --server <ip:port>` | No game needed: bots that share three props, slide one 10 m, take one in the hand and put it down (L3), delete one, and leave, with 0 to 200 ms of ping; one joins later and one is an older game, which must be sent nothing. It ends with `props: ok`. In a game: a client script's `CreateObject('prop_bench_01a', x, y, z, true)`; the other player sees the bench there, solid; `vimp.log` says `props: #1 (0x..) shared` in one and `props: #1 of player N .. shown` in the other. |
| L3 | none: `vimp-bot --scenario props`, as W13 | In a game: a client script makes a prop with `isNetwork` true and attaches it to its player's hand: `local ped = PlayerPedId()`, then `AttachEntityToEntity(prop, ped, GetPedBoneIndex(ped, bone), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, true, true, false, true, 1)`. The other player sees it in the same place of the hand, walking, driving and after the player respawns; `DetachEntity(prop, true, true)` leaves it on the ground in both. `vimp.log` of the other says `props: #1 of player N is held by N (bone ..)`. |
| D17 | `dirt` | Dirt goes from 0 to 7 to 15 to 0 (of 15), without a model or paint change. |
| V4 | `carride` | Back at the near end, the copy starts getting out about 1.3 s before its bot is out (`MB_LEAVING`), not once it is out, and does not sit back down. |
| V10 | `park` | Its car, parked tilted as on a slight slope (pitch 0.064, roll -0.011 rad) with no one in it for 20 s, stands still on flat ground: no rocking, no creeping off and pulled back. In `vimp.log`, its `car N: off its pose` lines stay under 0.3 m and `rotation written` near 0 %. |
| F2, C1, C2 | `strafeshoot` | Steps from side to side at 1.4 m/s facing down its lane, a shot every half second, without turning to where it steps. |
| F5, C2 | `crouchshoot` | Shoots while crouched and while creeping forward; no shot is drawn standing up, and it stands up at the end. |
| F9 | `fall` | Put 6 m up, it falls and lands: the falling animation, no walking in the air. |
| F10 | `ragdoll` | Goes limp while it runs, slides, lies there, gets up and walks back. |
| F8 | `climb` | Climbs onto the roof of its own car, parked across the lane, walks to the edge and drops off. The bot stands 1.7 m up, the default car's roof: that of another `--car-model` may be higher or lower. |
| F13 | `cover` | Runs to its own car, parked across the lane, takes cover behind it, shoots over it, leaves it. `cover:` lines in `vimp.log` say whether the copy's took. |
| F11 | `swim` | Swims 12 m to and fro. It is in the water at `Config.water`, away from the other lanes: `/synctest water` takes you there. Without the resource, `--center` a place in the water. |
| F12 | `chute` | 60 m up: 2 s of free fall, the parachute opens, 5 m/s down, on foot at the ground. |
| C4, C5, C6 | `duel`, `victim` | Do not judge the victim's clothes after it stands up: the bots say no OUTFIT. Two shots in the body, one in the head. The victim's health goes 164, 134, 104, 0; it lies dead 4 s and stands up again. There is no mark for a headshot in the protocol: it is a hit that takes all the health. |
| C7 | `brawl`, `rival` | Face to face at 1.1 m, blows both ways, then a knife. Only two moves a copy is known to play are sent. |
| C7 | `grab`, `held` | One drags the other 3 m and throws them down. The protocol has no grab: they are two players who move together, so the copies are not expected to hold each other. |
| C9 | `throw` | A grenade every 5 s: it raises its arm and throws, the grenade leaves its hand, and there is one blast (fire, sound) 12 m down the lane 1.5 s after the throw. The fire and smoke of a whole grenade, and nobody near it is hurt, knocked over or thrown. It lasts under a second: `explosions: #N's at ... shown` in `vimp.log` says when. |
| C1 | `swap` | Pistol, rifle, knife, empty hands, 1.5 s each, each in hand in time. |
| V5 | `drift` | Laps of 8 m radius, to the left of the first lane and beyond `driveby`, with the nose 0.5 rad further in than the path, wheels turned against it, 4 s of handbrake. |
| C11, V7, V8 | `driveby`, `gunner` | Laps of 12 m radius, just to the left of the first lane. The driver gets in on the left and the gunner on the right, without walking round the car. Both shoot out of it while it moves, each from its own seat, and stay in it. |
| V4, V9 | `jumpout` | Jumps out at speed and rolls; its car rolls on and stops; it walks there and gets in again. |

For parts tests, use a known four-door fixture with the expected hood, trunk, tyre and glass slots
(`--car-model` takes its existing VI:MP model key). A missing model part is inconclusive, not a failure.
Do not score vehicle damage graphics from health alone; do not score convertible roofs on a fixture without one.
The bots send the documented `VEHSTATE` node, verified against `client/vehstate.h` and its guarded
receiver in `client/vehsync.h`. The [door-open](https://gta6.gg/natives/0x5B98DBEDAAF31C6D/) and
[dirt-level](https://gta6.gg/natives/0x116EA2F58A73CB9F/) catalog entries are corroboration, not
proof of fixture support or of the effect working in the game.

These bots emit replication stimuli, not a game-level verdict. Record the observer clip with game audio and the
same-run client and server logs before marking an in-game result. A stimulus missing from the sender log makes
that interval inconclusive, not a pass.

## Freeroam: a resource's scripted camera

1. Start freeroam from a save with an opening shot. Confirm the first story-script termination releases
   the camera and player normally (look for `freeroam: script cameras off, player tasks cleared` once in `vimp.log`).
2. Then activate a resource camera **once**, not on every tick. Keep it on for 15 seconds while the story
   restarts. Compare against the same save and resource on the previous client. There should be no flicker or
   cut back to gameplay. Stop the resource camera and verify the gameplay camera returns normally.
3. Repeat without a camera resource: the opening shot should not stick or return. Record the save/build,
   clip and client log. If story threads did not restart, the repeated-termination case is inconclusive.

## Chat moderation

With two players, the `admin` and `chat` resources, and ACE rights for a moderator, verify `/mute` blocks the
target's ordinary chat while commands, voice and another player's chat still work. Verify `/unmute` restores chat.
Reconnect the target and verify its chat mute is gone. Repeat with an older compatible client. Custom resource
communication is not covered.

## Phase 0 — Network Transport & Scheduling (N1–N12)

| Id | `server.cfg` convar | Default | How to test | Pass criteria |
| --- | --- | --- | --- | --- |
| N1 | always on (`NET_BATCH`) | on | Join with 2+ players, inspect `net:` / `vimp-netbench` | Multi-item `REL_BATCH` & piggybacked ACKs; zero stalls |
| N2 | always on (retransmit timer, fast retransmit) | on | Test over lossy internet / `vimp-netbench --profile bad` | Lower event p99 and join time; zero stuck items |
| N3 | always on (`NET_QUANT`) | on | 2+ players driving & walking | ~29% lower `down_kbps`, no position jitter |
| N4 | removed (snapshot delta measured worse, see `docs/NETBENCH-PHASE0.md`) | - | - | - |
| N5 | always on; `set vimp_net_budget_kbps 256` tunes it | `512` | 32–64 bots + NPCs | Bandwidth stays near budget; near players stay smooth |
| N9 | `set vimp_delay_max_ms 700` | `400` | High-jitter/loss client | Lower `past_newest_%` and vehicle error |
| N10 | removed (congestion control measured worse, see `docs/NETBENCH-PHASE0.md`) | - | - | - |
| N11 | `set vimp_max_dgram_bytes 1200` | `1200` | Default MTU | No fragmentation |
| N12 | always on (`NET_TOKEN`) | on | Normal play + spoofed UDP packet | `spoof_dropped` increments on forged packet; normal play unaffected |

## Phase 1 — Cheap & Visible (S1–S8)

| Id | `server.cfg` convar | Default | 60 s log prefix | In-game test |
| --- | --- | --- | --- | --- |
| S1 | `set vimp_npc_outfit_ref 1` | `0` | `npcs:` | Already in develop; verify NPC copies match original clothes |
| S1b | `set vimp_player_outfit_ref 1` (off by default: `0`) | `1` | `outfit:` | Two players on NPC models (`SetPlayerModel`): each sees the other fully dressed, `outfit: player N: dressed from its outfit asset`; change clothes and the copy follows |
| S2/S3 | `set vimp_world on` | `on` | `world:` | Already in develop; verify `worldtime` and `worldweather` sync |
| S4 | always on | on | `objects:` | Break a street object; second player joins late and sees it broken. Walking around with nothing broken, the 60 s `objects:` line shows `sent 0` and the other game breaks nothing on its own. Walk 300 m away and back: the object is still broken |
| S5 | always on | on | `activity:` | A resource starts a scenario on the player (`TaskStartScenarioInPlaceHash`); the copy plays it where it stands and stops when the player leaves it. In a local build configured with CMake `-DVIMP_EXPERIMENTAL_HANDHELD_PHONE=ON` on both clients (off by default in release builds), open the phone on foot, change to camera, then close it. Watch from a second client, including re-entering scope with the phone already out, driving or dying while open, and clients without the experiment. Only the remote hand/pose should change, never the observer’s phone screen. The model and pose check cannot distinguish a replacement with both the identical model and identical pose |
| S6 | always on | on | `veh polish:` | Honk, toggle indicators, engine on remote car copy |
| D6 | always on | on | `veh polish:` | The driver honks: a short tap, then a long press. The others hear the copy's horn for as long as it is held (`ours: horn pressed` on the driver's side) |
| D15 | always on | on | `veh polish:` | In a convertible: lower the roof, then raise it. The others see the copy's roof go down and up (`roof lowered`, `roof raised`); a player who comes later sees it as it is. The driver's log says the roof states read (`convertible roof state`): 1 and 3 while it moves are what to confirm |
| D14 | always on | on | `veh polish:` | Set a car on fire (shoot its tank, or a molotov) with its driver in it, then let it burn out or put it out. The others see the copy burn as long as the car does (`on fire as its driver's`, `fire out as its driver's`), and see it blow up with it. Check that the flames look like a car fire, not a small one: the intensity (1.0) is not confirmed |
| D1 (plate text) | HELLO_PLATES | on | `plates:` | A creates a Thrax with a plate and drives it. Compare the rendered text and getter on B. Change it on A, leave range on B, return and take the wheel. C joins late. All three should read the last value. Set another plate from the server, try changing it on B (false), then hand back to A. Check both parked and moving copies after preset application. Repeat with a second car of the same model and with a client without plate support. |
| D17 | always on | on | `veh polish:` | Drive a clean car off-road until it is dirty, then wash it. The others see the copy as dirty and as clean |
| D7 | always on | on | `veh polish:` | In a police car: siren on, then lights alone (sound off), then off. The others see and hear the copy's siren the same (`siren on with sound`, `on, lights alone`, `off`) |
| S7 | always on | on | `veh polish:` | Switch radio station as driver; verify station synced |
| S8 | always on | on | `veh polish:` | Lock/unlock doors, open hood/trunk; verify copy matches |

## Phase 2 — NPC Behavior & Handover (S9–S12)

| Id | `server.cfg` convar | Default | 60 s log prefix | In-game test |
| --- | --- | --- | --- | --- |
| S9 | always on | on | `npcs:` | Knock down or scare a shared NPC; remote copy reacts |
| S10 | `set vimp_npc_handover on` | `off` | `npcs:` | Owner walks away or disconnects; nearby player takes over NPC without respawn |
| S11 | always on | on | `npcs:` | Two players walk into same crowd; verify no double-spawned identical peds |
| N2 | always on | on | `npcs:` | Two players, far apart, each with people around: walk together. The player with the higher id sees their own people go and the other's take their place (`npcs: player N shares people too and has the lower id`); count the people within 50 m on both screens: the same people, not twice as many. Walk apart again: each game fills its own area |
| S12 | always on | on | `npcs:` | NPC seated in shared vehicle appears seated in remote copy |

## Phase 3 — Shared Traffic (S13–S16)

> Handing people and cars over (S10, S12, S16) is not available for now, and its convars are ignored. Traffic and
> parked cars are shared again, with one game making the cars where two players meet (T7).

| Id | `server.cfg` convar | Default | 60 s log prefix | In-game test |
| --- | --- | --- | --- | --- |
| S13 | always on (`set vimp_traffic_max 12`, `set vimp_traffic_radius 150` tune it) | on | `traffic:` | Driven ambient traffic shared up to `vimp_traffic_max` (12); its driver is seated in the copy when the driver is among the people shared (`vimp_npc_max`) |
| S14/S15 | always on (`set vimp_parked_max 16` tunes it) | on | `traffic:` | Parked cars shared up to `vimp_parked_max` (16); entering one matches existing entity |
| T3 | always on | on | `traffic:` | A gets into a parked car near B and drives off: B sees one car leave, none stays behind (`traffic: we got into parked car N we shared`). B gets into a parked car of A's: the server logs `a player's car now, no longer traffic`; B walks off and A, near it, takes it over like any player's car |
| T7 | always on | on | `traffic:` | Two players, far apart, walk together on a street with parked cars and traffic. The higher id sees its own cars go and the other's take their place (`traffic: player N shares cars too and has the lower id`); no two cars on the same parking spot, no car twice on the road. Walk apart again: each game fills its own area |
| S16 | `set vimp_traffic_handover on` | `off` | `traffic:` | Owner drives away; nearby player takes over traffic vehicle |

## Phase 4 — Police & Crime (S17–S21)

| Id | `server.cfg` convar | Default | 60 s log prefix | In-game test |
| --- | --- | --- | --- | --- |
| S17/S20/S21 | always on | on | `crime:` | Gain wanted stars (`NODE_WANTED`), trigger car alarm / robbery / register loot; late joiner sees state, double-loot blocked |
| S18/S19 | always on | on | `npcs:` | Armed/police NPCs show weapon and shots |

## Phase 5 — Player & Vehicle Polish (S22–S31)

| Id | `server.cfg` convar | Default | 60 s log prefix | In-game test |
| --- | --- | --- | --- | --- |
| S22 | always on | on | `polish:` | Reload weapon; remote copy plays reload |
| C16 | always on | on | `armour took` | Put on body armour, then let another player shoot you a few times. Your health does not drop until the armour is spent (`combat: hurt by player N: our armour took X of Y`); without armour every hit reaches your health as before |
| C5 | always on | on | `react:` | With three players: one shoots or punches another while you watch. The victim's copy cries out and is pushed a little away from the shooter (`react: ... cries, pushed away`). Your own hits are not doubled: the copy you hit shows the game's own reaction, and no `react:` line follows |
| C7 | none | on | `melee: player` | Let another player punch you: you see their copy throw the same blows; your health drops only by their real hits; if their copy grabs you it lets go at once (`melee: we are grabbed`); with 60 health or less it only faces you |
| S23 | always on | on | `polish:` | Aim from a car; the copy leans out and aims at the same point (`TASK_DRIVE_BY`), stops when the player does, stays seated. Its shots are seen and heard from the car (`shot: ... fires from its car`) |
| L6–L8 | always on | on | `gear:` | The copy carries the player's weapons on its body; binoculars raised and a lit flashlight show; holding B on foot points |
| L12 | `set vimp_look_sync off` to turn it off | `on` (`look_sync`) | `look:` | Stand still and turn the camera left and right: the copy turns its head that way (not while aiming, in a vehicle, or with the camera behind you) |
| L14 | always on | on | `grime:` | Swim or stand in the rain, then get out: the other player sees your copy soaked, and drying as you do. Get hurt until your clothes show blood: your copy shows blood too (`grime: player N is bloody`); respawn or wash it off and the copy's blood goes. Dirt is not shared yet |
| F15 | always on | on | `teleport:` | Teleport (script, respawn): the copy appears there without sliding the way |
| F16 | always on | on | `slowmo:` | Caps Lock (the special ability), Shift or the weapon wheel never slow the game down in a session; the log says which button the game read (`Caps Lock down: ...`) and the keys down when the world slowed |
| #120 | `set vimp_big_map_key M`, `set vimp_map_reveal 1` | not set (`big_map_key`, `map_reveal`) | `map:` | M opens and closes the full map for every player, with nothing in their `vimp.ini`; the fog is lifted. A `big_map_key` of the player's own still wins |
| V6 | `set vimp_car_predict_ms 300` to tune it (`0`..`500`) | `300` | `car N: drawn` | Two players drive side by side at speed, then one pulls ahead, takes a bend and brakes hard. On each screen the other car is where its driver sees it (side by side is side by side, not a car length behind) and moves smoothly, with no lurch when a pose comes: `car N: drawn ... ms past its newest pose, ... ms behind the present` says about 0 ms behind on a normal line, and its steps eased in stay under a metre or two. Over a bad line (or a lost second) the car brakes to a stop, then is eased to where it is, not thrown there |
| S24–S26 | always on | on | `polish:` | Ride bike, boat, heli/plane with 2 players |
| F10 | always on | on | `stance:` | Get knocked down (a car, a blow, a fall that ragdolls you): the copy falls too and gets up when you do, where you are (`goes down (ragdoll)`, `is down`, `gets up`) |
| F9 | always on | on | `fall:` / `stance:` | Walk or run off a ledge or a roof (one storey, then higher): the copy falls from where you are and lands on its feet or rolls with you, not lying down (`falls: ...`, `its copy falls itself`, `lands (... s falling)`); if you ragdoll, it goes down with you. Your own log says `motion: ours falls` when your game tells the fall |
| S27 / D11 | always on | on | `deformation:` / `polish:` | [Test dents across ownership changes and reconnects](#vehicle-deformation-d11). Check detached parts separately. |
| S28 | always on | on | `polish:` | Held props / hair / overlays synced |
| S29 | always on | on | `polish:` | Drop under 30 % health; the copy walks injured (native unchecked: a fault turns it off and logs it) |
| F17 | `set vimp_ladder_sync off` to turn it off | `on` (`ladder_sync`) | `ladder:` | Climb a ladder up and down: the copy climbs it with the ladder animation, not walking in the air or jumping up it |
| F11 | always on | on | `dive:` / `stance:` | Swim, then dive and swim under water, stop, come up: the copy dives where you are, at your depth, swims or floats still with you (`dives: MotionState_Diving_*`, `its copy is under water, diving`), and treads water when you surface |
| S30 | always on | on | `polish:` / `boom:` | Throw grenade; projectile and explosion seen by both |
| S31 | always on | on | `polish:` / `stance:` | Jump: the copy free falls (`TASK_SKY_DIVE`); open the chute: it opens its own (`TASK_PARACHUTE`); it lands and walks again |
| F13 | always on | on | `cover:` | Take cover behind a wall and a car, move along it, aim and shoot from it, leave it: the copy takes cover where you did. `cover:` says whether your own cover ran task 413 and whether the copy's took |
| L11 | always on | on | `voice: player N talks` | With the `voice` resource, two players face each other and one talks: the other sees the copy's mouth move while the voice is heard, and stop when it ends. Talk again with the copy respawned (die, rejoin). A `facial mood faulted` line means it turned itself off |

### Vehicle deformation (D11)

1. Connect A and B without a damage or garage resource. Drive a car so it has a network ID. Park a second
   car of the same model nearby. Have A dent one corner of the first car. B should see the same corner change
   and the second car stay intact. Leave both still and check that unchanged geometry stops sending.
2. Move B out of streaming range. Have A dent a different corner. Bring B back and check both dents.
   Repeat with B reconnecting and with a late joiner. A player in another routing bucket should receive no update.
3. Give B the wheel. The dents should survive the handover. Have B add another dent and check it on A's screen.
   Let both players disconnect after the update reaches the server. Keep the server running. Rejoin within the
   vehicle retention window and return to the same car. Its shape should return without any script.
4. Delete the vehicle and create a fresh one of the same model. No previous dent should carry over.
   Check that a peer without `HELLO_DEFORMATION` can still drive and see the ordinary vehicle state.
5. Test a garage separately. Save `GetVehicleDeformationData` before shutting down the server. After restarting,
   restore those bytes once with `SetVehicleDeformationData` on a fresh vehicle of the same model and verify the
   result on another client. Try a truncated record, a different model and a vehicle controlled by another player.
   Each rejected write should leave the target unchanged.

## Phase 6 — Stability & Diagnostics (S32–S34)

- **S32**: `cargo test -p vimp-server --test sim soak_one_hour_keeps_counters_bounded` passes (1 simulated hour, bounded queues & tables).
- **S33**: 32- and 64-player runs verified in `docs/NETBENCH-PHASE0.md`.
- **S34**: Set `set vimp_sync_scoreboard on` in `server.cfg` and press **F4** in game (`scoreboard_key` in `vimp.ini`, default `F4`) to log a live `scoreboard(F4):` summary of RTT, remotes, vehicles, NPCs, traffic, objects, and crime state.

## Phase 7 — Global Player Map Blips (S35)

Keep the feature off unless the server intentionally shares every live player's position with every participating
client. With two players and `ensure playerblips`, set `Config.Global = true` in `resources/playerblips/config.lua` and `restart playerblips`; put the players farther apart than
`vimp_range` and verify each sees a coordinate blip for the other. Walk into and back out of range and verify the
marker changes between the coordinate blip and the nearby-copy blip without duplication. Kill/respawn, disconnect,
and stop/restart `playerblips`; verify dead, stale, departed, and disabled-resource markers disappear. Check
`vimp.log` for the 60-second `blips: global summary` counters and zero errors. Repeat with an older client: it must
not receive `GLOBAL_BLIPS` datagrams. This game-level test remains required before enabling the convar by default.
