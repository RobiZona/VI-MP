# Sync status

Every situation in which one game changes something the other games must show (the player, their vehicles, the
people and traffic their game made, and the world), and how far VI:MP has got with each. vimp.app/status is built
from this file every day: change a row here, in the same pull request as the code that moves it, and the page
follows once it is in `develop`.

## How to read it

| State | Meaning | % |
|---|---|---|
| Done | Works and is on for everyone | 90–100 |
| Untested | In `develop` and on for everyone, not yet checked in the game | 65–85 |
| Partial | Part of it works; the notes say what is missing | 20–60 |
| Off | Written, but off by default on the server until it is tested | 75 |
| Missing | Nothing yet | 0 |

The % of an area is the average of its rows, and the total is the average of every row: each situation weighs the
same. "Active" counts the Off rows as 0 %: what a player gets today on a server with the defaults.

## On foot

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| F1 | Standing still, turning on the spot | Done | | 100 |
| F2 | Walking, jogging, running, sprinting and the changes between them | Untested | Walking works. A running copy goes at its player's own speed (5.0 m/s for 5.0) instead of at the top pace and moved back, and it brakes when its player lets go of the stick. In local tests on 1.0.2.1 with bots and recorded runs, on flat ground and with one model, it ran 0.2-0.4 m from its place, stopped within 0.1 m (1.9 m past before) and set off up to 1.7 m late, now and then 4 m. A copy out of the camera's view, updated less often by the game, sets off on time in 99 % of the starts (86 % before). A brisk walk (over 1 m/s) sets off and stops with its player: 0.7 m from its place on average (1.4 before). A copy whose player walks off fast, or the other way, no longer walks on at 1 m/s for up to 2 s: 2.6 m behind at most in a session where both versions took turns (3.4 before), once 4.0 m in a later one. A run that slows down to a walk no longer leaves the copy standing for 2.5 s. A run that sets off right after a hard stop no longer keeps the copy walking to the stop spot (the slowest tenth of those starts took 2.3 s, now 1.2). With turns, zigzags and circles a running copy is still about 2 m behind on average. A walk that turns into a run and a sprint every 1.5 s leaves it 1.2 m behind on average and up to about 4 m. Slopes, other models and a second real player still need a game test | 80 |
| F3 | Sudden stops, 180° turns, strafing | Done | The copy stops within about 5 cm of its player and turns without snapping. The bounded target now also stops after a gap in poses (#336); packet-loss behavior needs a game check | 95 |
| F4 | Stairs, slopes, rough ground | Partial | The height is taken as it arrives | 50 |
| F5 | Crouching, stealth | Done | Seen in the game. Since 0.3.5-beta.6 a truck's cab or a punch no longer leaves the copy crouched, and running crouched stays crouched (#252, #263). A crouched walk no longer restarts its stride every 1.5 s (the crouched state is given again only when the copy stood up), and crouch fallbacks are checked separately for each spawned body (#336), not yet checked in the game. A crouched copy now takes the game's own crouched walk (TASK_SET_CROUCH_MOVEMENT) once its head shows it crouches, and no longer runs 6 m ahead at a turn: in the 21-12 synctest its offset fell from 3.8 to 1.05 m (p95) (#510) | 95 |
| F6 | Lying down, crawling (if the game has it) | Missing | | 0 |
| F7 | Jumping (standing, running) | Partial | Standing jumps keep the animation and follow the change in height since takeoff. In 12 local jumps on 1.0.2.1 the copy rose 0.53 m on average for a 0.55 m jump and moved 0.27 m horizontally. A standing copy now jumps 120 ms after its player and is held over its spot until it lands: in 27 jumps of a bot replaying a 0.17 m jump it rose 0.20 m on average and moved 0.17 m at most (before: 0.11 m and 0.76 m), and in 18 of a made-up 0.55 m jump 0.61 m and 0.09 m. Off camera, the game may skip the animation and the copy follows the height instead. A running jump's copy runs on until its player leaves the ground and jumps then: against a jump read from the keyboard (0.25 m, off the ground 0.35 s after the event) its largest height error went from 0.30 m (10 jumps, up 0.3 s early and down before its player was at the top) to 0.06 m (10 jumps), with a bot in view of the camera on 1.0.2.1. Getting out of a car or up from a ragdoll no longer sends a jump (#331) | 80 |
| F8 | Vaulting a fence, climbing a wall, a ladder | Done | Walls and fences seen in the game; ladders not yet checked. A copy in view climbs with the animation each time (13 of 13 up the side of a car; 0 of 14 before). Out of view it is moved with its player, with no animation | 80 |
| F9 | Falling, landing, rolling | Untested | The copy falls on its own with its player's speed and lands with the game's animation; when it has to be put back at its pose (falling 3 m off, landing 1.5 m off) it is drawn in its new pose in the same frame (#317) | 65 |
| F10 | Ragdoll (run over, explosion, tripping) | Partial | The copy falls and gets up with its player; only short ragdolls checked. It now goes down where its player does and is thrown with its player's speed (#318). It gets up as soon as its player does and walks on: before, it lay 1.4 to 3.6 s longer, then often stood without taking a walk order until it was placed, up to 7.9 m behind. In 5 falls of a bot on 1.0.2.1 it got up each time within 0.3 s and walked on, 3.9 m behind at most. It still goes from lying to standing without an animation; a second real player still needs a game test | 70 |
| F11 | Swimming, diving, under water | Untested | The copy dives to its player's depth and floats back up. Rising while the sender is swimming no longer generates a jump from vertical speed alone (detector tested; still needs a two-client swim and water-exit check) | 75 |
| F12 | Free fall, parachute | Untested | Free fall and the open chute on the copy. A replacement body no longer inherits the previous body's chute task receipt; continuity across a model change still needs an in-game check | 85 |
| F13 | Taking cover, moving in cover, blind fire | Untested | The copy takes cover where its player did and fires from it | 50 |
| F14 | Walking hurt (low health) | Partial | The copy limps under 30 % health | 60 |
| F15 | Teleports (scripts, respawn, `/tp`) | Untested | The copy is placed there without drawing the way, with its AI and animation brought up to date in the same frame (`FORCE_PED_AI_AND_ANIMATION_UPDATE`, #315) | 85 |
| F16 | Going in and out of an interior | Missing | | 0 |
| F17 | Walking on something that moves (a train roof, a boat deck, a pickup's bed) | Missing | | 0 |

## Look, gear and small actions

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| L1 | Model (character, an NPC model set by a script) | Done | | 100 |
| L2 | Clothes, changing clothes | Done | A resource's outfit pieces reach every player, in their own styles (#240) | 90 |
| L3 | Hats, glasses, masks, props in the hand, hair | Partial | Hats and glasses travel with the outfit. What a script puts in a hand, on a body or on a car (`CreateObject` with `isNetwork`, then `AttachEntityToEntity`) is attached to the same bone in the other games, goes with its holder and comes off when let go (#566); tested with bots, not yet checked in the game. What the game itself puts in a hand does not travel | 55 |
| L4 | Tattoos, hair colour, face, body shape | Partial | Body shape and height through a resource, on any ped (`SetPedBodyShape`, #299), not yet checked in the game; tattoos, hair colour and face are not shared; a beard of an NPC model put on with `SetPlayerOutfitPiece` travels with the outfit (seen on a mirror copy, not with two players) | 20 |
| L5 | Weapon in the hand, switching weapons | Done | A new weapon is sent once it has lasted 200 ms, so a passenger's game flipping it every frame is not seen | 100 |
| L6 | Weapons carried on the body | Untested | | 90 |
| L7 | Flashlight on, fishing rod, binoculars | Untested | | 90 |
| L8 | Pointing | Untested | | 90 |
| L9 | Emotes and scenarios (sitting on a bench, leaning, smoking) | Partial | Scenarios started by a resource are seen; those the game offers now go with their type (#326). A replacement body can restart the current scenario without a new activity node; model changes during a scenario still need an in-game check | 60 |
| L10 | Phone in the hand, calls, camera | Untested | Experimental build-only on-foot replica; 0 cases visually certified. No phone screen or call audio transmitted. | 0 |
| L11 | Talking on voice chat | Untested | Voice works; the copy of a player who talks gets the game's talking face (`moodtalking`) | 80 |
| L12 | Head and eyes looking at a point | Done | The copy's head follows its player's camera | 90 |
| L13 | Carrying a body or a person | Untested | | 90 |
| L14 | Wet, dirty or bloody clothes | Partial | Wet and bloody clothes reach the copy, not yet checked in the game; dirt does not | 50 |

## Weapons and combat

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| C1 | Aiming (weapon up, where to) | Done | Sent 10 times a second (`vimp_aim_hz`, 5 before #320) and drawn 80 ms ahead along the sweep; a fast sweep is no longer seen in 200 ms steps, not yet checked in the game. A copy walking while it aims now keeps up with its player (it fell 5 m behind and was placed in the 19-12 synctest). Receipt bursts and large angle changes no longer inflate aim prediction (#336) | 80 |
| C2 | Firing (every shot) | Done | A standing copy fires its own weapon (firing animation and muzzle flash), and its ammo no longer runs out in a long fight (#324); not yet checked in the game | 90 |
| C3 | Automatic fire | Partial | A SHOOT goes out at most 8 times a second and now says how many shots it stands for; the copy fires the rest as bullets from its muzzle, at its player's rate, each where its player aims at that moment (#321). Not yet checked in the game | 65 |
| C4 | A shot hits a player | Done | A copy is only hurt by our own player. The shots and blows of the others, shown here with real ones, took health from it too, and a shot at the head left the copy of a living player dead for 1.5 s and made again (22-12 local tests with bots on 1.0.2.1: 7 such deaths over three sessions of fist fights and a drive-by). Our shots, blows, explosions and the car we drive still count as before | 100 |
| C5 | Hit reactions (flinch, stagger, fall) | Untested | The copy flinches and steps back from the hit | 75 |
| C6 | Headshots, death | Done | | 100 |
| C7 | Melee: punch, kick, knife, takedown | Partial | The phases travel, and now each move the player starts (the game's melee action hash); the copy is told it until it plays, with a move the game's fighting AI picked for itself cut first and no AI between its player's moves: in the 21-12 test with bots its copy played 72 of 72 moves, about 0.1 s after they came (24 of 72 told once, as before), and 30 of 30 of the moves of a player at the keyboard, each in a short fight of its own as a player's are (4 of 30 before). Not yet checked between two players. A copy fighting us plays its player's moves too, and only those (21-12, with bots: 30 of 30 of a player's moves; of 118 others 108 were seen). If one grabs us it is let go at once (about 0.07 s) and that move is not played at us again; with 60 health or less the copy only faces us. A copy fighting with fists has its fists in hand (in the 19-12 synctest it drew a pistol and shot). The fighting AI no longer takes the copy away from its player: leashed at 1.5 m, its 95th-percentile distance went from 6.1 to 1.7 m in the 21-12 synctest (#501) | 45 |
| C8 | Reloading | Partial | A standing copy reloads with the animation each time its player does (22-12, bots on 1.0.2.1: a pistol and a rifle; before, 0 of 9): its clip is emptied first, by the weapon's guid, as the game reloads only an empty clip. Its aim orders wait while it reloads (#322). A copy that walks shows no reload | 90 |
| C9 | Throwing a grenade, molotov or sticky bomb | Partial | The explosion is seen with all its fire and hurts nobody who only sees it (checked in the game with a bot's grenades, #545); the thrown object now flies on its curve and rests where it lands, not yet checked in the game; a standing copy throws with the animation, and the object leaves as its hand lets go (22-12, bots on 1.0.2.1: grenades and molotovs). Its own grenade is deleted: before, it went off 3.7 s later and was told to the others. A copy that walks does not play the throw | 30 |
| C10 | Rockets, RPGs, missiles | Partial | As C9: the rocket flies from where it was fired, not yet checked in the game with a player's own. A standing copy fires the launcher, and its own rocket is deleted; one that walks or sits in a car shows only the rocket's flight, no longer a second, real rocket (22-12, a bot with an RPG on foot, 1.0.2.1) | 30 |
| C11 | Drive-by (shooting from a car) | Done | The copy leans out armed; its shots leave its muzzle | 90 |
| C12 | Shooting a vehicle (tyres, windows, engine, tank) | Partial | Windows and tyres a player breaks on someone else's car now reach its owner, whose game breaks them (SMASH_VEHICLE_WINDOW) and shows them to everyone: in the 21-12 synctest the owner's game broke each window and tyre a bot hit and sent them (#518). The engine and the tank: only what the owner sees | 50 |
| C13 | Shooting or hitting a shared NPC | Done | | 100 |
| C14 | Running a player over | Untested | Damage works; the car is now drawn in the present | 70 |
| C15 | Weapons dropped and picked up | Done | | 100 |
| C16 | Body armour, broken armour | Untested | Armour takes another player's hits before health; a broken vest is not shown | 70 |
| C17 | Tasers, weapons that knock down | Missing | | 0 |
| C18 | Friendly fire, passive mode, teams | Done | | 100 |
| C19 | Bullet impacts on the world (marks, glass) | Partial | The copy's harmless bullet makes them | 60 |

## Getting in and driving

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| V1 | Walking to a car and getting in (driver, passenger) | Done | A copy still at the door when its player drives off is put in its seat; it ran after the car for up to 6 s | 100 |
| V2 | Two players race for the same seat | Done | The server ignores a claim on a seat someone else holds (#244) | 100 |
| V3 | Pulling a driver out (jacking) | Done | Since 0.3.5-beta.7 the owner can get back into a jacked car once the thief gets out (#274) | 100 |
| V4 | Getting out, jumping out of a moving car | Partial | Getting out works. A copy whose car still goes faster than 4 m/s is taken out of it at once, to its player's pose, and goes down with its player: the order to jump out (#316) waited for the car to slow down whatever its flags, and the copy got out about 4 s later, 13 to 14 m past its player. Checked in the game with a bot jumping out at about 8 m/s: 3 of 3 times it was out and down within 0.3 m of its player (not yet with a second real player). The copy now starts getting out when its player presses the leave key, not once its player is out (about 1 s earlier, #332): seen in the game with the mirror (it starts the same millisecond as the key, out 1.3-1.4 s later, no jump after); with the driver's door against a palm tree getting out took 3.5 s, so the signal now holds 5 s instead of 3 (#357) | 70 |
| V5 | Driving: straights, bends, drifts, handbrake, burnouts | Untested | The car is drawn in the present, predicted along its bend, with corrections eased in. Since 0.3.5-beta.7 the copy also gets its driver's steering, throttle, brake and handbrake, so its front wheels turn as theirs (#270). A copy put down more than about 30 m away stood still when its driver moved off and jumped once it was 15 m behind; it now leaves with them. In a recorded zigzag drive at about 9 m/s, replayed by a bot, it stayed within 0.5 m from the start; in a made-up drive at up to 22 m/s with a slalom and full braking, within 0.7 m. The server no longer leaves out a tilt under 3 degrees (`SNAPSHOT_QUANT`). Drifts, the handbrake and a second real player still need a game test | 80 |
| V6 | Passing another player fast | Untested | Simulated: from 3.5 m behind to 0.04 m at 120 ms of lag | 75 |
| V7 | Passengers in a player's car | Done | | 100 |
| V8 | A passenger leaning out and shooting | Done | | 85 |
| V9 | The driver gets out and the car rolls on | Done | | 100 |
| V10 | A car left parked | Done | A parked car whose pose is tilted as on its driver's slope now rests on our ground (only its heading is set): it rocked and crept forward in the 19-12 synctest, not yet checked in the game | 95 |
| V11 | The owner leaves the server while driving | Done | | 100 |
| V12 | Two players in a car, the driver with lag | Partial | To be checked | 50 |
| V13 | Towing, hooking and unhooking a trailer | Missing | | 0 |
| V14 | Pushing a stopped car by hand or with another car | Untested | A car no one drives goes to the player whose ped or car pushes it (blob PUSH, after a 3 s hold between hand-overs; #337), so it moves in their game and the others see it pushed. Not yet checked in the game | 65 |

## Vehicle state and damage

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| D1 | Model, paint, parts, liveries, plate text | Done | Two players confirmed matching plates on a Thrax in range, after streaming out and back in, and on join. Plate rendering is verified on game build 1.0.2.1 | 100 |
| D2 | Doors, hood and trunk open or shut | Done | | 100 |
| D3 | Doors locked and unlocked | Untested | | 75 |
| D4 | Headlights, high beams | Done | The game dips a copy's high beams about 1 s after they come on; they are put back on in the same frame (seen with a bot's parked car, 22-12) | 100 |
| D5 | Indicators, hazard lights | Untested | The copy lights the right side since 0.3.5-beta.3 | 75 |
| D6 | Horn | Untested | The copy sounds its horn while its driver presses it | 70 |
| D7 | Siren lights and sound | Untested | The copy's siren as its driver's: off, lights alone, lights and sound | 75 |
| D8 | Engine on and off | Untested | | 75 |
| D9 | Radio station | Untested | | 75 |
| D10 | Body and engine health, smoke, fire under the hood | Done | | 100 |
| D11 | Dents, bumpers and panels falling off | Partial | Two players verified visible dents through streaming, driver changes and reconnects while the server retained the vehicle. Broken doors fall to the ground; a copy made with a door already gone drops none (#500). Loose panels and detached bumpers still need separate state. | 60 |
| D12 | Burst tyres, broken windows | Done | | 100 |
| D13 | The car blows up | Done | | 100 |
| D14 | A car on fire | Untested | The copy burns while its driver's car does | 70 |
| D15 | Convertible roof up or down | Untested | The copy lowers and raises its roof with its driver | 70 |
| D16 | Car alarm | Untested | | 75 |
| D17 | Dirt, a washed car | Untested | The copy takes its driver's dirt, in 16 steps | 75 |
| D18 | Fuel, battery (if the game has them) | Missing | | 0 |

## Kinds of vehicle

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| K1 | Motorbikes and bicycles: lean, wheelies, stoppies, pedalling | Untested | | 75 |
| K2 | Boats: wake, pitching on the waves, running aground | Untested | | 75 |
| K3 | Jet skis, hovercraft, airboats | Untested | | 75 |
| K4 | Helicopters: rotor, landing, hovering | Untested | | 75 |
| K5 | Planes: take-off, landing gear, flaps, landing | Untested | | 75 |
| K6 | Jumping out of a plane, parachute | Untested | | 75 |
| K7 | Trains, trams | Missing | | 0 |
| K8 | Lowriders, hydraulics, special vehicles | Missing | | 0 |

## Collisions between what two games control

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| X1 | Two cars driven by players crash | Partial | Each game hits the other's copy, now drawn in the present | 50 |
| X2 | A car hits another player's parked car | Untested | The car goes to the driver about to hit it 0.6 s before the crash (blob PUSH from farther off; #526), so their game does the crash and the others see it thrown. With bots it came 380 ms before the touch at 200 ms of ping, 220 ms after it before. Not yet checked in the game | 50 |
| X3 | A car hits a player on foot | Partial | Damage works; the point of contact is off | 50 |
| X4 | A car hits a shared NPC | Partial | Damage works; the ragdoll in part | 60 |
| X5 | A player pushes another | Partial | | 40 |
| X6 | A player standing on another player's car | Missing | | 0 |
| X7 | A car pushes a loose object (a cone, a dumpster) | Partial | Only whether it is broken travels | 40 |
| X8 | An explosion throws cars and people | Partial | Explosion damage is off by default | 40 |

## People made by a player's game (NPCs)

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| N1 | Pedestrians walking near a player | Off | Not shared for now (2026-12-20): each game deletes the game's own people, so every player sees players only. The code stays: up to 24 | 75 |
| N2 | Two players on the same street, both games made people | Off | No people are shared for now, and each game deletes its own. When it comes back: one game makes the people where two players meet (the lower id); the other removes its own and shows those copies | 70 |
| N3 | The owner walks away or leaves | Off | | 75 |
| N4 | An NPC in a scenario (sitting, smoking, on the phone) | Off | | 75 |
| N5 | An NPC reacts to a player (flinch, hands up, flee, cower) | Off | | 75 |
| N6 | A player shoots or hits an NPC | Done | | 100 |
| N7 | An NPC's body | Done | | 100 |
| N8 | An NPC in a vehicle (driver, passenger) | Off | | 75 |
| N9 | Armed NPCs, gang fights, NPCs shooting | Off | | 75 |
| N10 | Police on foot chasing or arresting | Off | | 75 |
| N11 | NPCs talking (ambient lines) | Missing | | 0 |
| N12 | Animals (dogs, birds, alligators...) | Partial | Only when they come as people | 30 |
| N13 | Shopkeepers, robbery victims | Off | | 75 |
| N14 | An NPC fights a player hand to hand | Partial | | 40 |
| N15 | An NPC carried or dragged by a player | Off | | 75 |

## Traffic

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| T1 | Moving traffic near a player | Off | Not shared for now (2026-12-20): each game keeps a world of players and their cars, and the game's own cars are deleted wherever they appear. The code stays: up to 12 cars within 150 m, poses with velocity, pitch and roll (#361) | 75 |
| T2 | Parked cars | Off | Not shared for now (2026-12-20), with the moving traffic. The code stays: up to 16, a parked car that gets a driver or moves is driven traffic from then on (#361) | 75 |
| T3 | A player takes a car from the traffic (pulls the NPC driver out) | Partial | Shown once: the car becomes that player's, no longer traffic | 50 |
| T4 | Traffic reacts to a player (horn, swerve, brake, crash) | Partial | Seen through the cars' poses | 50 |
| T5 | Traffic lights | Missing | | 0 |
| T6 | Police, ambulances, fire trucks answering a call | Off | | 75 |
| T7 | The traffic of two games overlaps | Off | No traffic is shared for now, and each game deletes its own. When it comes back: one game makes the cars where two players meet (the lower id); the other removes its own and shows those copies | 70 |

## The world

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| W1 | Explosions (any cause) | Done | | 100 |
| W2 | Spreading fire (molotov, petrol, a burning car) | Missing | | 0 |
| W3 | Particle effects from scripts (smoke, sparks, flares) | Missing | | 0 |
| W4 | Breakable objects (street lights, hydrants, fences, glass) | Untested | Only what the game says is broken; broken again when it streams back in | 75 |
| W5 | Water from a broken hydrant, gas leaks | Untested | | 75 |
| W6 | Loose objects knocked over (dumpsters, cones, boxes) | Missing | Only whether they are broken | 0 |
| W7 | Doors (houses, shops, gates, garages) open, shut or locked | Missing | Not built: per rage.tools, the game's door registry faulted when scanned and the door natives were not run | 0 |
| W8 | Pickups (money, health, ammo, weapons on the map) | Partial | Only dropped weapons | 40 |
| W9 | Time of day and weather | Done | Set by the server | 100 |
| W10 | Blood, bullet holes, tyre marks | Partial | Bullet impacts only | 40 |
| W11 | A player's sounds (whistle, shout, alarm) | Partial | First step: a player's game logs each line its ped says (its speech context, #327), to learn from real play which ones to send | 20 |
| W12 | Shops, ATMs, robbed tills | Untested | | 75 |
| W13 | Entities made by scripts (props, cars, people from resources) | Untested | Cars and people. The props of a resource's map file are placed by every game, from the same file (#176); a prop a script makes with `CreateObject` and `isNetwork` true is now in every game near it, moves with it and goes with it (#563): with bots it was there 0.05 s after at 40 ms of ping and 0.2 s after at 200 ms, and within 0.3 s for who joined later. One attached to a player, a person or a car goes with them (L3, #566). Not yet checked in the game | 70 |

## Wanted level and police

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| P1 | A player gets wanted stars | Untested | | 75 |
| P2 | The police chase a player through another player's area | Off | | 75 |
| P3 | A player commits a crime seen by another game's NPCs | Missing | | 0 |
| P4 | Stars cleared, escaped, arrested | Partial | | 40 |

## Players together

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| I1 | Greeting, high five, handshake (paired animations) | Missing | | 0 |
| I2 | Giving an item or money | Missing | Scripts can | 0 |
| I3 | Getting into the same car | Done | | 100 |
| I4 | Carrying or dragging another player | Partial | Carrying works for bodies | 40 |
| I5 | Spectating a player | Partial | Through scripts | 40 |
| I6 | Proximity voice, in the car, by radio | Done | | 100 |
| I7 | Chat bubbles, names, map blips | Done | A player with the chat open to type shows three moving dots on their name tag (NODE_TYPING), not yet checked in the game | 100 |

## Death, respawn, joining and leaving

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| R1 | A player dies (any cause) | Done | | 100 |
| R2 | Dying in a car, on a bike, in the water, in the air | Partial | | 50 |
| R3 | Respawning somewhere else | Done | | 100 |
| R4 | Kill feed | Done | | 100 |
| R5 | A player joins near me | Done | | 100 |
| R6 | A player comes into range (300 m) or leaves it (350 m) | Done | | 100 |
| R7 | A player leaves or loses the connection | Done | | 90 |
| R8 | A player alt-tabs or pauses | Partial | | 50 |

## Network conditions (everything above, under them)

| ID | Situation | State | Notes | % |
|---|---|---|---|---|
| Q1 | A steady 30–80 ms | Done | | 100 |
| Q2 | 150–300 ms | Partial | | 50 |
| Q3 | Jitter (10–150 ms swings) | Done | The delay adapts to the line | 100 |
| Q4 | 5–30 % packet loss | Done | Tested at 30 % in simulation | 100 |
| Q5 | A spike: 1–3 s with nothing | Untested | A player stops in 150 ms; a car carries on briefly, brakes, then is eased back | 80 |
| Q6 | The sender's frame rate drops (20 fps) | Partial | | 50 |
| Q7 | The receiver's frame rate drops | Done | | 100 |
| Q8 | Two players in a car with very different pings | Partial | | 50 |
| Q9 | Many players (32–64) and NPCs in one place | Untested | Farther players are sent less often | 85 |
| Q10 | An older client or server | Done | Older clients and servers keep working (AGENTS.md) | 100 |
