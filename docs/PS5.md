# Playing from a PS5

A player on a jailbroken PS5 can join a VI:MP server and play with the PC players. Two programs make it work:

| Part | Where it runs | What it does |
|---|---|---|
| **The game side** (Leonida Duo M15b or newer, from the community's PS5 port) | Inside GTA VI on the PS5 | Reads your player in the game, shows the other players, opens the PS5 keyboard. It speaks SXB1 on the local network. VI:MP does not ship it. |
| **The bridge** (`vimp-ps5-bridge`, in `ps5/` of this repository) | On the PS5 itself (a payload), or on a computer on the same network | Joins the VI:MP server as a client for you, and moves the states between the server and the PS5. It also shows the server list on the TV and serves a page for your phone. |

The server needs nothing new: any VI:MP server takes a PS5 player. A server of this version or newer also knows it is
one (below).

## What crosses, and what does not yet

Crosses both ways:

- where you are, your heading and gait (still, walk, run, sprint), jumps, falls, crouching and climbing;
- your character's model, health and death, the weapon in hand, aiming, and your shots (shown, as a PC player's are);
- the car you drive: it becomes a car of yours on the server, with its model, place, pitch and roll, and goes when you
  get out. Sitting as a passenger takes the seat of the nearest PC player's car (within 6 m);
- the chat: lines from the server show as notices in the game's feed; **L1 + Right** opens the PS5 keyboard, and
  what you type goes to the chat.

Not yet:

- **The server's scripts do not run for a PS5 player.** Nothing a resource does on the client side (spawn points,
  menus, NUI pages, markers, a script's teleport) reaches the PS5. What the server's scripts do on the server side
  still happens to you (you are a player like any other there).
- Outfits (only the model crosses), hits and damage between PS5 and PC players, voice, NPCs and traffic, a car's
  doors, lights and damage.
- A password typed on the TV: a locked server is joined from the phone page.

None of this has been tried on a real PS5 yet: the bridge is tested against the server with a fake PS5 (below), and
the payload is only known to build.

## Setting it up

What you need:

- a jailbroken PS5 with an ELF loader (port 9021) and ps5debug-NG loaded;
- GTA VI at **PPSA38500 01.002.001** exactly: the game side's addresses are for that version only;
- the game side, Leonida Duo M15b or newer (`LeonidaLoader.elf`), from the community's PS5 port;
- the bridge: the payload `vimp-ps5-bridge` (the ELF, below) for the PS5, or the program for a computer on the same
  network (Windows, Linux or macOS).

### The bridge on the PS5

1. On the PS5, start the game and load into the world.
2. Send `LeonidaLoader.elf` to the PS5's ELF loader (port 9021). It writes the game side into the game.
3. Send the bridge's ELF, `vimp-ps5-bridge`, to the ELF loader too.
4. The bridge works in `/data/vimp-bridge/` on the PS5. It writes `bridge.log` there, with a line like

   ```
   companion page (open it on a phone on this network): http://192.168.1.50:30182/?t=3f2a...
   ```

   The address changes at each start (the `t=` part is a new token each time, so nobody else on the network can use
   the page). Read the file with an FTP or file manager payload, or just pick a server on the TV.
5. The server list opens on the TV once the game side links (below). Pick a server, or open the phone page.

Arguments go in `/data/vimp-bridge/args.txt`, one a line (the options below); with none, the bridge waits for a pick.
The player's key is `/data/vimp-bridge/ps5.key`: keep it, it is who you are on every server.

### Picking a server

- **On the TV:** the list of public servers (the launcher's, from masterlist.vimp.app) opens by itself when no server
  is picked, and again with **L1 + Down**. Up and Down move, Left and Right a page, **X** joins, **Triangle** reads the
  list again, **Circle** closes it. While on a server, its last row is "Leave this server". The pad stays with the
  list while it is open. A server with a password is joined from the phone.
- **On a phone** (or any browser on the same network): open the companion page from `bridge.log` (or from what the
  bridge prints on a computer). It lists the same servers with a Join button (it asks for the password of a locked
  one), takes a server's address by hand, shows who is on, and has the chat and Leave.

### The bridge on a computer

Start it with the PS5's address, and with a server's address or without one (then pick it on the TV or the phone):

   ```
   vimp-ps5-bridge 203.0.113.5:7788 --name "Your name" --ps5 192.168.1.50
   ```

   The bridge knocks on the PS5 once a second (UDP 30181); the PS5 answers to it (UDP 30180 on the computer). Allow
   both in the computer's firewall for the local network, and TCP 30182 for the phone page. The status line on the TV
   says when you are in.

Options:

| Option | Default | What it does |
|---|---|---|
| `<server[:port]>` | none | The VI:MP server. Without a port, 7788. Without a server, one is picked on the TV or the phone. |
| `--name NAME` | `PS5` | Your name on the server. ` [PS5]` is always put after it, so server owners and players can tell. |
| `--key FILE` | `ps5.key` | Your identity on servers (your `license:`), made on the first run. Keep the file: a new one is a new player to every server. Do not run two bridges with one key. |
| `--password TEXT` | none | The server's password, if it has one. |
| `--ps5 IP[:PORT]` | none; `auto` on the PS5 | The PS5's address, to knock on (port 30181); `auto` is this machine's own. Without it the bridge waits for the PS5 to speak first, and takes the first PS5 that does. |
| `--listen ADDR` | `0.0.0.0:30180`; `auto` on the PS5 | Where the bridge listens for the PS5; `auto` is this machine's own address, port 30180. |
| `--companion ADDR` | `0.0.0.0:30182` | Where the phone page is served. |
| `--seconds N` | none | Leave the server after this many seconds. |
| `--args FILE` | `args.txt` | Read the arguments from a file, one a line (`#` starts a comment). With no argument at all, `args.txt` beside the bridge (on the PS5, in `/data/vimp-bridge/`) is read if it is there. |

### Building it

- For a computer: `cargo build --release -p vimp-ps5-bridge` (Windows, Linux and macOS).
- For the PS5, on Linux: `PS5_PAYLOAD_SDK=/path/to/ps5-payload-sdk ps5/payload/build.sh`. It needs the
  [ps5-payload-sdk](https://github.com/ps5-payload-dev/sdk) v0.50, LLVM 18 and the Rust nightly the script names, with
  `rust-src`. Rust's FreeBSD std is built for the PS5, and `ps5/payload/ps5-std-rt` fills what the PS5's FreeBSD 11
  lacks ([THIRD_PARTY.md](../THIRD_PARTY.md)). The ELF is `target/x86_64-sie-ps5-std/release/vimp-ps5-bridge`. Each
  pull request builds it too (`PS5 bridge payload` in the tests), and keeps it as an artifact of the run for 14 days.

## For server owners

A PS5 player joins as any player does, with ` [PS5]` after its name. A server of this version or newer is also told
by the bridge (`HELLO_PLATFORM`, [PROTOCOL.md](PROTOCOL.md)):

- the log says `platform: <name> (id N) plays on ps5 (vimp-ps5-bridge <version>)`;
- scripts read it as `Player(source).state.platform` (`"ps5"`; nil for a PC player);
- a PS5 cannot report its game files, so the server does not wait for that report (see "Game files" in
  [SECURITY.md](SECURITY.md)).

The PS5 player is only as trustworthy as any client: what it can do on your server is decided by the server's own
checks, as for a PC player.

## How it works

The bridge is a VI:MP client (`vimp_proto::client::Client`, the one `vimp-bot` uses) that speaks for the PS5. Each
state the PS5 sends becomes the player's MOVE and its nodes (model, health, weapon, motion); the car it drives is an
entity it claims. The other players are played on the shared clock 120 ms behind, as on PC, and sent to the PS5 as
PEER states about 30 times a second. Headings are radians on the PC's side and degrees on the PS5's; the bridge turns
one into the other.

SXB1, the part the bridge uses (UDP, little-endian; every datagram starts with `SXB1` and a type byte):

| Type | Way | Body |
|---|---|---|
| 1 HELLO | PS5 to bridge | u32 the PS5's milliseconds, once a second |
| 2 STATE | PS5 to bridge | the player's state (below) |
| 3 STATUS | bridge to PS5 | u8 joined, u32 my id, u32 server round trip (µs), u16 players, u8 length, the status line (at most 120 bytes) |
| 4 PEER | bridge to PS5 | u32 id, u32 age (ms), u8 length, name (at most 32 bytes), the player's state |
| 5 LEFT | bridge to PS5 | u32 id |
| 6 KNOCK | bridge to the PS5's port 30181 | none: the PS5 answers to where it came from |
| 7 PANEL | bridge to PS5 | a text panel on the TV: u8 surface (0 the box on the left), u16 serial, u8 part, u8 parts (0 hides it), u8 columns, u8 first row, u8 rows here, then each row: u8 band (0 plain, 1 title, 2 selected, 3 rule, 4 header), u8 spans, each span u8 column, u8 tone (0 text, 1 heading, 2 dim, 3 value, 4 good, 5 warning, 6 accent), u8 length, text. A long panel is split in parts of about 1100 bytes with one serial; sent again every 2 s while shown |
| 8 NOTIFY | bridge to PS5 | u16 ms shown, u8 length, text |
| 9 CMD 4 CAPTURE | bridge to PS5 | u8 on, u8 typing, then with typing u8 length and the keyboard's title. Again each second while open |
| 10 PAD | PS5 to bridge | u32 buttons held (up 0x10, right 0x20, down 0x40, left 0x80, L1 0x400, R1 0x800, triangle 0x1000, circle 0x2000, cross 0x4000, square 0x8000) |
| 12 TEXT | PS5 to bridge | u8 flags (1 typed and sent, 2 cancelled), u8 length, UTF-8: the keyboard closed |

The state is 96 bytes: u32 seq, u32 time (ms), f32 position x, y, z, f32 heading (degrees), f32 speed, f32 velocity
x, y, z, i16 health, u16 flags, u64 weapon, u64 vehicle model, u64 ped model, u32 0, f32 pitch, f32 roll (degrees), i8
seat (-1 the driver, 0 and up a passenger, -128 on foot), u8 doors, u16 0, f32 aim x, y, z. In a car the position,
heading and velocity are the car's. Flags: 1 walking, 2 running, 4 sprinting, 8 in a vehicle, 16 driver, 32 jumping,
64 crouching, 128 dead, 256 ragdoll, 512 aiming, 1024 shooting, 2048 reloading, 4096 engine, 8192 climbing, 16384
vaulting, 32768 in the air. The game side sends other types too (outfits, cars around it and more); the bridge drops
what it does not use.

Tests: `cargo test --release -p vimp-ps5-bridge` runs the bridge against the real server in memory, with a fake PS5
and a PC client: both see each other walk, the PS5's car is a car on the PC, the chat goes both ways through the
keyboard, a player who leaves is gone on the PS5, and the server does not wait for a PS5's file report. Unit tests
cover the TV list (reading the masterlist, the pad, the panel's parts) and the phone page (its token, its asks).
