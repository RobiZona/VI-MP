# vimp-netbench: measuring the network

`tools/netbench` runs the real server (`vimp_server::Core`, no socket) and N protocol clients
(`vimp_proto::client::Client`) over a simulated network, and measures what players would see. Every option for the
network (transport, reliability, pose format, rates, playback) is decided with it: a change goes in behind a flag,
the bench runs it against today's behaviour on the same seeds, and the numbers decide.

```text
cargo run --release -p vimp-netbench -- --profile all --players 16 --secs 60
  --profile lan|good|normal|bad|awful|all   the network (below)
  --players N                               2..250
  --secs S                                  measured seconds (after everyone is in and 5 s to settle)
  --seed K                                  the same seed gives the same run
  --delay adaptive|<ms>                     playback delay: client/jitter.h's adaptive one, or fixed
  --tick HZ                                 the server's tick (vimp_tick_hz)
  --pose-hz HZ                              poses a second each client sends (setr vimp_pose_hz, 10..128)
  --fps LO-HI                               the games' frame rates (default 45-90)
  --relay instant|tick                      how poses go on: as they come (the server's only way), or the old tick relay
  --csv                                     CSV instead of a Markdown table
  --phase0                                  what the server and a current game run (docs/NETBENCH-PHASE0.md); without it the simulated clients are old ones
  --npcs N --traffic N --parked N           shared people, driven cars and parked cars in all, dealt out to the players
  --npc-hz HZ                               their poses a second (10; parked ones once a second)
  --churn                                   CONTROLS (10 Hz) and MOTION nodes that change as in play
  --no-grid                                 the server scans every entity for every player (no spatial grid)
```

The benchmark runs the always-on server movement detector at its default 150 m/s threshold. `server_ms_s` is the
primary cost measure. A comparison to an earlier build with the detector disabled is a historical build-to-build
comparison, not an on/off option in the current benchmark; keep profile, player count, duration and seed identical.

On Windows, `--profile normal --players 64 --secs 15 --seed 145` measured 52.1 `server_ms_s` in one earlier run
with detection disabled on the older `develop` base `a82164a`. The detector-always-on build on the later `develop`
base `45bdd8b` measured 62.4, 53.0, 55.5 and 53.6 `server_ms_s`. The baseline has only one sample and the base also
changed, so this comparison does not isolate detector overhead or establish a performance improvement.

## What it simulates

- **Players.** A quarter replay `testdata/rec-larp1.csv` (a real recording, mostly on foot), forward then back so it
  never jumps; a quarter run a 25 m circle at 6 m/s; a quarter drive a figure of eight in town (up to ~33 m/s); a
  quarter a wide one at highway speed (up to ~55 m/s). Each starts at its own point of its path, 5-65 m from the
  others' centre, so some leave and enter each other's 300 m range.
- **Games.** Each client runs frames at its own 45-90 fps with a little jitter, sends its pose every 50 ms on
  average (`--pose-hz`), at most one a frame (as `vimp.asi` does), sets its name, look, three 200-byte outfit parts, weapon and health
  nodes on joining, changes its weapon now and then, and a quarter of them send an event (a 12-byte JUMP) on 15 % of
  their poses.
- **Drawing.** Every client draws every remote it knows on each of its frames, through `vimp_proto::Timeline` played
  behind the shared clock with client/jitter.h's adaptive delay (lateness p90 of the last 60 poses + the sender's
  interval + 10 ms, 120..400 ms, moved at 0.15 ms/ms up and 0.03 down), or a fixed delay. A copy's first 500 ms are
  not measured (it is being made).
- **The network.** One link each way per client:

| Profile | One way | Jitter | Loss | Bursts (all lost) | Other |
| --- | --- | --- | --- | --- | --- |
| lan | 1 ms | 0 | 0 % | | |
| good | 30 ms | 0-5 ms | 0.5 % | | |
| normal | 60 ms | 0-20 ms | 2 % | | |
| bad | 120 ms | 0-50 ms | 5 % | 300 ms, every 20 s on average | |
| awful | 200 ms | 0-80 ms | 15 % | 500 ms, every 10 s on average | 1 % duplicates, 1 Mbit/s up, 4 Mbit/s down (a queue; over 500 ms waiting is dropped) |

Jitter reorders datagrams. Bandwidth counts 28 bytes of IP and UDP headers per datagram.

With `--npcs/--traffic/--parked` the players claim and move them (around the middle, 10-150 m, so they are in range of
everyone): 24 people at most for each (`vimp_npc_max`). Parked cars are stationary with `NODE_TRAFFIC` kind 2. `--churn`
makes every player and every moving entity change its CONTROLS node at 10 Hz and its MOTION node as they do in play, so
the reliable lane carries what it does with a world to sync.

Example (32 players, 96 people, 32 cars, 128 parked, `normal`, 20 s, seed 1, 4 cores shared with other work):

| options | down_kbps | up_kbps | server_ms_s |
| --- | --- | --- | --- |
| `--phase0` | 556 | 51 | 76.5 |
| `--phase0 --no-grid` | 556 | 51 | 73.9 |

Delta snapshots were removed (`--pose delta`, `vimp_net_delta`): they saved 10 % of the download (556 -> 502 kbps) for
40 % more CPU (73.9 -> 106.9 ms/s) and more upload (51 -> 56 kbps). The 512 kbps budget
(`vimp_net_budget_kbps`) holds the download at about 550 kbps with headers. The spatial grid does not show at 320
entities: the cost is elsewhere (snapshot priority and encoding, the relay), and the grid is for thousands.

## What it measures

| Column | Meaning |
| --- | --- |
| err_p50_m, err_p95_m, err_max_m | Distance between where a copy is drawn and where that player really was at the moment drawn (the path's fidelity) |
| foot_p95_m, car_p95_m | err p95 for players on foot and in cars |
| lag_p50_m | Distance between the drawn copy and where the player is now (what the delay costs) |
| delay_ms | Mean playback delay |
| past_newest_% | Frames drawn past the newest pose held (carried forward by velocity, then pulled back) |
| jumps_min | Visible jumps per copy per minute: a frame where the copy moved 0.5 m more or less than the player did |
| event_p50_ms, event_p99_ms | Reliable event, sent to delivered |
| join_ms | A late joiner, until it holds the name, look and three outfit parts of everyone within 250 m |
| up_kbps, down_kbps, down_kbps_max | Per client, with headers; max = the busiest client |
| up_dgram_s, down_dgram_s | Datagrams per second per client |
| server_ms_s | Server CPU (datagrams, poll, ticks) per simulated second |

## Baseline (develop at 0.3.0-beta.6, 2026-12-14)

16 players, 60 s, seed 1, adaptive delay, tick 20 Hz, relay instant (seeds 2 and 3 agree within ~25 %):

| profile | err_p95_m | car_p95_m | err_max_m | delay_ms | past_newest_% | jumps_min | event_p50_ms | event_p99_ms | join_ms | down_kbps | down_dgram_s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| lan | 0.007 | 0.008 | 0.04 | 120 | 0.0 | 0.00 | 9 | 20 | 45 | 137 | 133 |
| good | 0.048 | 0.065 | 0.14 | 152 | 0.5 | 0.00 | 72 | 241 | 109 | 137 | 133 |
| normal | 0.191 | 0.252 | 0.56 | 232 | 1.9 | 0.00 | 148 | 363 | 393 | 138 | 133 |
| bad | 0.504 | 0.754 | 23.23 | 390 | 6.7 | 5.20 | 306 | 701 | 2320 | 148 | 148 |
| awful | 1.944 | 6.196 | 73.62 | 394 | 100.0 | 125.18 | 651 | 1484 | 2570 | 152 | 161 |

Scale, `normal`, 30 s:

| players | down_kbps | down_dgram_s | up_kbps | join_ms | server_ms_s |
| --- | --- | --- | --- | --- | --- |
| 4 | 42 | 75 | 13 | 167 | 0.1 |
| 8 | 79 | 113 | 13 | 350 | 0.4 |
| 16 | 138 | 133 | 15 | 393 | 2.1 |
| 32 | 249 | 149 | 18 | 398 | 9.4 |
| 64 | 466 | 178 | 23 | 760 | 73.3 |

What the baseline says:
- **The adaptive delay is right.** A fixed 120 ms is as good only on a LAN: on `normal` every frame is past the
  newest pose, on `bad` 137 jumps a minute instead of 5.
- **A lost reliable item costs too much.** At 0.5 % loss (`good`) events take 72 ms at p50 but 241 at p99: the
  resend waits for its timer. Options N1 (items and acks in every datagram) and N2 (resend on a gap in the acks).
- **Bursts of loss show as jumps** (`bad`: 7 % of frames past the newest pose, err max 23 m, joining takes 2.3 s).
  Options N7 and N8.
- **400 ms is not enough on a 400 ms round trip** (`awful`: the delay sits at its 400 ms ceiling, every frame is
  past the newest pose, 125 jumps a minute). Option N9 (the ceiling and how the delay follows).
- **Instant relay buys ~70 ms for 4x the datagrams** (`--relay tick`: 35 datagrams a second down instead of 133,
  delay 224 instead of 152 on `good`, and 4x the jumps on `bad`). Option N1/N6: keep the latency, batch the
  datagrams.
- **The server's cost grows with the square of the players in range**: 73 ms of CPU a second at 64 players all in
  range of each other (7 % of a core). Fine today; to watch once people and traffic are shared.
- **Bandwidth is not the limit for players** (138 kbps down for 16, 466 for 64). It will be once people and traffic
  are shared (S13, S14): option N5 (rates by distance under a budget) is measured with them.

## Pose rate: 20, 30 or 60 a second (0.3.3)

`--phase0 --players 32 --secs 15 --seed 1`, normal profile, per client:

| pose_hz | err_p95_m | car_p95_m | jumps_min | up_kbps | down_kbps |
| --- | --- | --- | --- | --- | --- |
| 20 | 0.204 | 0.277 | 0.08 | 23 | 155 |
| 30 | 0.143 | 0.192 | 0.04 | 32 | 167 |
| 60 | 0.164 | 0.258 | 0.06 | 56 | 211 |

30 is the best of the three for a little more traffic; 60 is no better and costs 75% more upload. Since 0.3.3 the
client's pose rate is fixed at 30, near or far, and the near rate (60 near another player) is gone.

## Regression fixtures: snapshot bytes and first-pose scope

Run these before changing snapshot scheduling or a new observer's visibility. They exercise the real server core
and protocol clients on a seeded, lossless simulated link, not GTA or a live socket:

```sh
git submodule update --init
cargo test --release --locked -p vimp-server --test sim snapshot_budget -- --nocapture --test-threads 1
```

- **Wire matrix:** 32 players, fixed 20 Hz server tick, nearest neighbour 2 m away. Each sender supplies one or four
  poses per tick (20 or 80 poses/s); batching and baseline support stay fixed. The eight rows cross offered load,
  negotiated full/quantized pose format and instant/legacy tick relay. Each reports **one observer's download**
  during two measured seconds after warm-up: datagram count, actual encoded payload bytes, modeled IPv4+UDP bytes
  (payload + 28 per datagram), snapshot count and snapshot payload bytes. The datagrams in an instant row include
  regular tick traffic; the tick row is a separate reference, not an additive estimate. The nearest-pose age is the
  observer's synchronized clock minus its newest usable timestamp, sampled each simulated millisecond (nearest-rank
  p95); times before clock sync or without an available, non-future pose cannot count as zero. A missing sample on
  this warmed lossless fixture fails the test. This is **not** render delay, host CPU, WAN throughput, or a packet
  capture. No session-token or link-layer overhead is modeled.
- **First-pose scope:** place 64 players beyond range and two nearby in one bucket. Join a new observer and withhold
  its first valid pose for one second. Report distinct near/far IDs introduced and removed, datagrams and bytes both
  before and after enqueueing that pose. Current speculative introductions are measurements, **not a required
  baseline**: the test expects eventual near-only visibility but permits a future change to eliminate all initial
  far-player churn. It does not exercise NPCs, other buckets or explicitly global items.

Example on the same base (`687eba4`, x86_64 release simulation): the observer negotiated quantization and the instant
relay sent 35,534 modeled IPv4+UDP bytes at one sample/tick versus 114,974 at four, with respective nearest-pose
p95 ages of 50 and 20 ms. The delayed observer received 64 far introductions before its first pose and 64 removals
afterwards. These illustrate this synthetic workload, not a reason by themselves to change the production tick.

## SyncTest bot suites

Use the same lane state machines in a local server or a seeded network simulation.
Neither command changes the original `--synctest` lineup or `--lanes` selection.

```text
cargo build --release --locked -p vimp-bot -p vimp-netbench
target/release/vimp-bot --server 127.0.0.1:7788 --synctest --suite mixed --count 64 --seconds 60
target/release/vimp-netbench --synctest mixed --players 64 --phase0 --pose-hz 20 --profile normal --seed 1 --secs 10 --csv
```

The first command after the build needs a local server with enough free slots. Use
`ensure synctest` and the usual `/synctest` command, or supply `--center x,y,z` on an
empty test map without the resource. Allow for admission and lineup time. The resource
can move the bots again as new players join. New suites take 2–200 bots on loopback only.
Pick a large, level site; these are scripted paths, not collision avoidance or navigation.

| Suite | Motion |
| --- | --- |
| mixed | Repeat 29 actions in order (all but the scripted lanes, so results stay comparable), then truncate to the requested count. |
| crowd | Compact rows of eight repeating foot actions. Try 64, 128 and 200 players. |
| traffic | Repeated driving, boarding, steering, lights, doors and parking lanes. |
| chase | Pairs drive the same straight route with a 12 m head start, then reverse. No pursuit AI. |
| interaction | Repeat paired and nearby actions in groups of four. |
| dynamic | Sprint inward from a 78 m ring to 18 m and back. Measure at least 30 seconds. |

The second command runs in process, with no game or socket. It starts the group together,
allows five seconds for joining and warming up, then emits one CSV row per profile.
Keep the same profile, pose rate, seed and duration when comparing builds. Do not combine
with extra NPC, traffic, parked or churn options. A missing client, missing car claim
or zero playback frames fails the run. Cars counts clients with an assigned vehicle.

Up/down are offered kbps per client including modeled headers, not captured bytes.
Delay is the playback buffer (mean and p95), not ping. Past newest is the percentage of
player playback frames beyond the last available sample. It is not packet loss.
Loop ms/s times the bench's arrival handling (including clients), server polling and
ticks per simulated second, not CPU utilization. Drops are server flood counters from
startup. No recorded ground truth exists for these actions, so the report omits position
error. This does not verify the visual result, vehicle rendering or game physics.
