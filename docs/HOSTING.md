# Host your own VI:MP server

This guide takes you from nothing to a server other people can join, and optionally to the launcher's **Public**
tab. Every setting the server reads is in [packaging/server.cfg.example](../packaging/server.cfg.example); this page
is the path through them.
The same guide is on [vimp.app/host](https://vimp.app/host).

- [What you need](#what-you-need)
- [1. Start a server](#1-start-a-server)
- [2. Let players in: ports, firewall, router](#2-let-players-in-ports-firewall-router)
- [3. server.cfg](#3-servercfg)
- [4. Password, admins, kick and ban](#4-password-admins-kick-and-ban)
- [5. Show it in the Public tab](#5-show-it-in-the-public-tab)
- [6. Resources and resources.key](#6-resources-and-resourceskey)
- [7. Versions and updates](#7-versions-and-updates)
- [Pterodactyl and Linux](#pterodactyl-and-linux)
- [Backups](#backups)
- [When something goes wrong](#when-something-goes-wrong)

## What you need

- **Windows 10 or 11, 64-bit**, with the VI:MP release (the installer or the zip from
  [GitHub Releases](https://github.com/VI-MP/VI-MP/releases)): it has `vimp-server.exe`. The server does **not**
  need the game: a PC or VPS without GTA VI can host. To play on the same PC you host on, you need the game as usual.
  To host without the launcher, take only the server: `VI-MP-server-v<version>-win64.zip` from the same release
  ([below](#the-server-alone-windows-and-linux)).
- **Or Linux**, x86_64 or arm64 with glibc 2.35 or newer (Ubuntu 22.04 and newer, Debian 12 and newer):
  `VI-MP-server-v<version>-linux-x64.tar.gz` (or `-linux-arm64`) from the release, nothing to build
  ([below](#the-server-alone-windows-and-linux)). Building from source (Rust and `g++`) works too, as the
  [Pterodactyl egg](#pterodactyl-and-linux) does. `curl` must be installed for the Public tab.
- **One port**, 7788 by default, open for **UDP and TCP** (below).
- Very little machine: the running server uses a few MB of RAM and little CPU. Upload bandwidth grows with the
  number of players near each other; a home connection is fine for a group of friends.

## 1. Start a server

### From the launcher (easiest)

Open VI:MP, go to **Host server**, fill in the name, port, who can join, max players, password, spawn and the
resources to start, and press **Save & start**. It writes a FiveM-style `server.cfg` in `%APPDATA%\ViMP\server\`
(with its `resources\` folder and `server.log`) and runs `vimp-server` while the window is open. The tab shows a
green mark while it runs.

Pick **Who can join: Network and internet** for anyone but you to see it. **This PC** listens on `127.0.0.1` only:
good for testing, invisible to everyone else.

### From a terminal (dedicated, always on)

The zip has a ready example in `server\` (a `server.cfg` with the default resources):

```
vimp-server --cfg server\server.cfg --bind 0.0.0.0:7788
```

or `vimp host --cfg <file>` to run the launcher's file without the window (or take [the server alone](#the-server-alone-windows-and-linux)). Flags win over the cfg:

```text
  vimp-server [--bind 127.0.0.1:7788] [--max 32] [--range 300] [--hz 20] [--name VI:MP]
              [--spawn x,y,z[,heading]] [--password P] [--cfg server.cfg] [--resources dir]
```

Without `--bind` (or `endpoint_add_udp` in the cfg) it listens on this PC only. The console prints
`VI:MP server "<name>" ... on 0.0.0.0:7788` once it runs, and takes commands (below). To keep it running after you
log off, run it as a service or a scheduled task, or under a panel such as Pterodactyl.

### Check a deployment without starting it

Before the first start (or with the instance stopped), run the same binary from the same working
directory with the same flags as normal, adding `check` first:

```sh
./vimp-server check --cfg server/server.cfg
./vimp-server check --json --cfg server/server.cfg
```

The JSON form writes **one object** to stdout. Exit **0** means the local checks passed, **1** means
a deployment check failed, and **2** means CLI usage was invalid (usage on stderr, no JSON). As in
startup, a cfg is only read with `--cfg`; `exec` includes and CLI overrides are respected. With no
cfg, `config.status` is `defaults` and no resources are resolved. `resolved_resources` lists manifest
metadata in dependency order, not running scripts. Missing dependencies, invalid manifests, cycles and
missing declared literal files are problems; wildcard expansion follows normal startup.
`config.notices` counts normal config diagnostics (including fallbacks); it is not an error count.
Values from convars, passwords, script/manifest messages and raw config diagnostics are not printed.

`udp.status` and `tcp.status` are independent. Both must be `bindable` to pass; `address_in_use`
can simply mean the server is already running. For the deployment port, do not use port 0: it asks
the OS for arbitrary ephemeral ports. The probes are dropped immediately; check does not open the
database, create keys/logs, run resource scripts or publish the server. A pass does **not** reserve
a port, exercise game clients, validate firewall/NAT or establish public reachability.

### Resource Doctor (opt-in)

Use the same preflight to review a resource pack before starting it:

```sh
./vimp-server check --cfg server/server.cfg --resource-doctor
./vimp-server check --cfg server/server.cfg --resource-doctor --json
```

This adds a `resource_doctor` object to the JSON without changing ordinary preflight output. It checks the
resolved resources only; it does not execute their scripts. It reports the resource, relative file where
available, Lua line and client/server side, not source text, command/export literals, convar values or secrets.

- **Advisory:** possible case-insensitive collisions between literal `RegisterCommand` calls on the same side;
  repeated literal exports inside a resource on the same side; literal calls to unverified exports; server
  `@resource/file` includes without a direct dependency or without a resolved provider; patterns matching no files.
  Exports with the same name in different resources and commands on different sides are not collisions.
- **Error:** ambiguous case in package paths (e.g. two files differing only by case), invalid/outside package
  paths, a missing script in a resolved server-side include, or a client-side `@resource/file` include that
  the current runtime will not package. Errors fail the check; advisories do not.

This is a conservative scan of simple Lua literals and manifest metadata, not a Luacheck replacement or a
compatibility verdict. Dynamic names and expressions remain unknown. Non-Lua, external, oversized
(>512 KiB) and unreadable scripts are not parsed. The scan limits how much source and how many observations
it reads; review the skipped counts and truncation flag before interpreting a clean report.

### The server alone (Windows and Linux)

Each release also has the server without the launcher or the game's files, for a VPS or a PC that only hosts:

| File | For |
|---|---|
| `VI-MP-server-v<version>-win64.zip` | Windows 10 or 11, 64-bit |
| `VI-MP-server-v<version>-linux-x64.tar.gz` | Linux on x86_64 (glibc 2.35 or newer: Ubuntu 22.04+, Debian 12+) |
| `VI-MP-server-v<version>-linux-arm64.tar.gz` | Linux on arm64 (the same distributions; ARM VPS such as Oracle's or Hetzner's) |

Each has `vimp-server`, a start script, an example server (`server/server.cfg` and the default resources) that
listens on port 7788 for everyone, `server.cfg.example`, the C# host and `README-SERVER.txt`. On Linux:

```
curl -LO https://github.com/VI-MP/VI-MP/releases/download/v<version>/VI-MP-server-v<version>-linux-x64.tar.gz
tar xzf VI-MP-server-v<version>-linux-x64.tar.gz
cd VI-MP-server-v<version>-linux-x64
./start.sh
```

On Windows, unzip it and double-click `start.bat`. The port is in `server/server.cfg` (`endpoint_add_udp` and
`endpoint_add_tcp`); edit the rest of that file as [below](#3-servercfg). `README-SERVER.txt` shows how to keep it
running as a systemd service. Check a download against the release's `SHA256SUMS.txt`
([SECURITY.md](SECURITY.md)).

## 2. Let players in: ports, firewall, router

The server uses **one port number for two protocols**:

| Protocol | Port | What for |
|---|---|---|
| UDP | 7788 | The game itself, voice chat, and the launcher's ping and player count |
| TCP | 7788 (the same number) | FiveM-style `info.json`, `players.json` and `dynamic.json`, the resources' client files the launcher downloads before joining (`/vimp/files.json`, `/vimp/file/<sha256>`; up to 6 connections per player, each kept open with several requests in flight, so a far server costs little more than a near one), the streamed files (`/vimp/stream.json`, `/vimp/stream/<sha256>`, docs/MAPS.md), the loading screen (`/vimp/loadscreen.json`, `/vimp/loadscreen/<sha256>`, docs/NUI.md), and the masterlist's check that the server is reachable |

Open **both**. With only UDP, players can still join, but the launcher cannot download the resources ahead (the
game then gets them over the game connection, which is slower) and the server never appears in the Public tab.

1. **Firewall.** The first time `vimp-server.exe` listens on `0.0.0.0`, Windows asks to allow it: allow it on
   private and public networks. If you missed the prompt, add an inbound rule for UDP and TCP 7788 in Windows
   Defender Firewall. On a VPS, open the port in the provider's firewall (security group) too.
2. **Router (home connection).** A server listed in the Public tab (`set sv_master 1`) asks the router to forward
   UDP and TCP 7788 to this PC by itself (UPnP), keeps it while it runs, and says in its window what came of it:
   `upnp: the router (...) forwards UDP and TCP 7788 to this PC (...); public address ...`, or why not. Many home
   routers have UPnP on; if yours does not answer (`upnp: no router answered`), turn UPnP on in the router or
   forward UDP 7788 and TCP 7788 to the LAN address of the PC that hosts by hand. If your provider uses CGNAT (the
   router's public address is not yours; the server says `CGNAT` when the router tells it), no forwarding works:
   use a VPS, or a VPN such as Tailscale, ZeroTier or Radmin VPN and give players its address. A server that is
   not listed opens nothing in the router.
3. **Check it.** From another network, a friend types your public address in **Direct connect** (`IP:7788`, or just
   the IP for 7788). On your own network, the launcher's **Local** tab finds it by itself.

A different port works the same way: `endpoint_add_udp "0.0.0.0:30120"` (and `endpoint_add_tcp` with the same
number), and players add `:30120` to the address.

## 3. server.cfg

Same syntax as FiveM's: `set`/`setr`/`sets`, `ensure`/`start`, `exec`, `sv_hostname`, `sv_maxclients`,
`sv_password`, `endpoint_add_udp`/`endpoint_add_tcp`. A good start:

```
endpoint_add_udp "0.0.0.0:7788"
endpoint_add_tcp "0.0.0.0:7788"

set sv_hostname "My VI:MP server"
set sv_maxclients 32
sets tags "freeroam, english"

set vimp_pvp "opt-in"

ensure sessionmanager
ensure spawnmanager
ensure basic-gamemode
ensure hardcap
ensure chat
ensure playerlist
ensure playernames
ensure playerblips
ensure voice
ensure pvp
ensure admin
```

The settings most servers touch (all of them, with defaults, are in
[server.cfg.example](../packaging/server.cfg.example) and in the
[convar reference](SERVER-API.md#servercfg-convars-reference)):

| Convar | Default | What it does |
|---|---|---|
| `sv_hostname` | `VI:MP` | The name in server lists: up to 64 characters (a launcher from before 0.3.2 shows the first 32 bytes) |
| `sv_maxclients` | `32` | Most players at once (1 to 255) |
| `load_server_icon` | none | The picture server lists show before the name: `load_server_icon icon.png`, a file beside the cfg. A square PNG, 16 to 256 pixels a side (96x96 is the usual), 64 KiB at most; another file is refused with a line in the log. The server gives it at `/icon.png`, and info.json says which one it is (`iconVersion`) |
| `load_server_banner` | none | The wide picture a list shows over the server's details: `load_server_banner banner.png`, a file beside the cfg. A PNG 480 to 1920 pixels wide and 120 to 600 high, at least twice as wide as high (1280x400 is a good one), 512 KiB at most. Given at `/banner.png`; info.json says which one it is (`bannerVersion`), and the launcher asks for it only when a player looks at the server |
| `sets sv_projectDesc` | none | What the server says of itself, under its banner in the launcher: `sets sv_projectDesc "Serious roleplay, English"` (400 characters at most) |
| `sets region` | none | Where the server is, as a two-letter country code: `sets region "UK"` (`UK` and `GB` are the same; `EU` works too). The launcher shows its flag before the name. Without it, the country of `sets locale "en-GB"` is used |
| `sets tags` | none | Shown next to the name in the list. `roleplay` (or `rp`), `racing` or `freeroam` among them sets the mode the launcher shows and filters by |
| `sets gametype` | none | The mode the launcher shows, when it is not one of those three: shown as written (for example `Survival`). A server that says neither is listed as freeroam |
| `sets mapname` | none | Map name for server panels. Server resources can update this and the mode with [browser label natives](RESOURCES.md#server-browser-labels) |
| `vimp_pvp` | `on` | `on`, `opt-in` (`/pvp`), `teams` (`/team N`) or `off` |
| `vimp_world_mode` | `empty` | `empty`: players only; `local`: each game keeps its own people and traffic |
| `vimp_spawn` | the game's start | Where players start: `x,y,z[,heading]` |
| `vimp_big_map_key` | none | The key that opens the game's full map for every player, also in freeroam with no save (`M`). Game 1.0.2.1 only; a key a player set in `vimp.ini` stays theirs |
| `vimp_map_reveal` | not set: each player's own `map_reveal` | `on` lifts the fog over the whole map for every player; `off` keeps it for every player, even one who lifted it in `vimp.ini`. Game 1.0.2.1 only |
| `vimp_range` | `300` | Metres within which players see each other (50 to 1000) |
| `vimp_tick_hz` | `20` | Snapshots a second (10 to 128) |
| `setr vimp_pose_hz` | `20` | Only for clients before 0.3.3: poses a second they send. Newer clients always send 30 |
| `setr vimp_error_blend_ms` | `200` | A late pose's step is eased out over this many ms instead of being followed at once; `0` follows it at once, as before ([sync rates](SERVER-API.md#sync-rates)) |
| `setr vimp_car_predict_ms` | `300` | A remote car is drawn where its driver is now, carried past its newest pose by at most this many ms (`0` to `500`) |
| `setr vimp_ped_run_on_ms` | `150` | How long a person's copy keeps moving past its newest pose (`0` to `250`; `250` as before) |
| `setr vimp_sync_hz` | none | Every send rate at once (poses, people, traffic, aim, car controls, motion), each within its range: [the list](SERVER-API.md#sync-rates) |
| `vimp_min_client_version` | `server` | The oldest game version let in ([below](#7-versions-and-updates)) |
| `vimp_server_log` | `off` | Keep the console in `server-logs/`, one file per start |
| `vimp_db` | `vimp.db` | Where resources keep their data (SQLite; for MariaDB or MySQL see [RESOURCES.md](RESOURCES.md)) |
| `vimp_db_strict` | `1` | Keeps a resource's SQL inside the database: no other files (`ATTACH`, `VACUUM`), no `load_extension`, no `vimp_kvp`. Resources still share all their tables. `0` only for a resource that needs it |
| `vimp_server_keys` | `1` | Players with per-server keys keep their license and cannot be impersonated with a key taken elsewhere ([SERVER-KEYS.md](SERVER-KEYS.md)) |
| `vimp_js` | `0` | `1` runs the resources' server JavaScript, in the Node.js of the `node` folder beside `vimp-server` ([JAVASCRIPT.md](JAVASCRIPT.md)) |
| `vimp_csharp` | `0` | `1` runs the resources' server C#, in the .NET of the `dotnet` folder beside `vimp-server`, with the C# host of its `cs` folder ([CSHARP.md](CSHARP.md)) |

VI:MP itself gives players no commands to make cars or teleport, and the `empty` world has no traffic: a freeroam
server that wants them adds a resource (`CreateVehicle`, `SetEntityCoords`), for example the trainer, `vimp-trainer`.
The default `admin` resource has `/tp` and `/bring`, for admins only.

Your own resources read their own convars: `set` is server-only, `setr` also reaches the players' games, `sets` is
also shown in the server list.

The console takes `start`/`stop`/`restart`/`ensure <resource>`, `refresh`, `say <text>`, `players`, and the kick
and ban commands below.

## 4. Password, admins, kick and ban

**Password.** `set sv_password "secret"` (or the launcher's Password field, or `--password`). Players type it when
they connect, the list shows the server as locked, and the resources' files are only handed out with it. The
password itself is never sent to the masterlist.

**Admins.** Give commands to a group and put players in it by license:

```
add_ace group.admin command allow
add_principal identifier.license:<their license> group.admin
```

To see a license, type `players` in the console while that player is in the game. The default `admin` resource
adds `/players`, `/tp`, `/bring` and `/announce`; each needs `command.<name>`, so you can also give them one by one
(`add_ace group.admin command.kick allow`).

**What resources take.** `resmon` in the server's console lists each resource with the milliseconds its Lua took in
the last second and its memory. Admins see the same in the game: F8, then `resmon` (it needs `command.resmon`, which
`command allow` above covers). To see what makes one slow, type `profiler record 200` in the server's console and then
`profiler view`: it writes a page with the calls of each tick ([profiler](CONSOLE.md#profiler)).

**Kick and ban.** In the console, or in the chat with a slash for players who have the ACE:
`kick <id|uid:n> [reason]`, `ban <id|uid:n|identifier> [minutes] [reason]` (no minutes or 0: for good),
`unban <identifier|#n>`, `banlist`. A ban covers the player's install (`license:`) and network address (`ip:`).
Bans are kept in `bans.json` beside `server.cfg`.

**Player numbers.** A player's id (the `#3` of `kick 3`) changes every time they join. Each player also gets a number
that stays theirs on this server: the first player ever is `uid:1`, the next new one `uid:2`, and so on, kept by their
install's license in `player-ids.txt` beside `server.cfg` (a number is never given twice). A player types `/id` to see
both; `kick` and `ban` take `uid:<n>` too, and `ban uid:<n>` works for someone who is not on (it bans their license).
Scripts read it as the `uid:` identifier. A game that sends no install key has no number. Keep `player-ids.txt` with
the rest when you move or update the server: a new one gives the numbers again from 1.

**Chat moderation.** With the `admin` resource running, `/mute <id|name>` blocks ordinary chat and
`/unmute <id|name>` restores it. Mutes do not affect commands or voice and are cleared on disconnect.
Grant moderators these ACE permissions:

```
add_ace group.admin command.mute allow
add_ace group.admin command.unmute allow
```

**Per-server keys.** Players who use them keep their `license:`, and a key taken from another server cannot be used
to be them on yours. There is nothing to set up. `license_links`, `license_link` and `license_unlink` help a player
who changed PC: see [SERVER-KEYS.md](SERVER-KEYS.md).

**Event limits.** Players' `TriggerServerEvent` calls are rate-limited as in FiveM (`rateLimiter_netEvent_*`,
`rateLimiter_netEventFlood_*`, `rateLimiter_netEventSize_*`). Raise them only if one of your resources really sends
that much: see [SERVER-API.md](SERVER-API.md#networking-transport-rate-limits--logging).

**Modified games.** For now the server puts nobody out for their game files: it writes to its log what it would
refuse (`integrity: <player> would be refused: ...`) and the player stays. The check of 0.3.3 put out players
whose game was clean, so it only watches until every game build is known to pass. What follows is what it checks
and what the lists do to that log line.

The server checks the program files of every player's game: VI:MP's own files must be the
ones of the release the player has, no other `.asi`, `.dll` or `.exe` may be in the game's mods folder, and no
unsigned DLL may be loaded into the game from outside the folders of its game layer (larp, VODKA...). A player who fails is put out with a text that
names the files, and the server's log has an `integrity:` line for every player. There is nothing to turn on. Two
lists tune it:

```
# Files this server takes besides VI:MP's own: SHA-256 hashes (64 hex digits) or file names.
set vimp_allowed_files "mymenu.asi 3f5a...e1"
# Files this server never takes, wherever they are loaded from.
set vimp_blocked_files "trainer.asi"
```

A name is easy to fake by renaming a file; a hash is not. To let in a build of VI:MP of your own (not a published
release), allow its three files: `set vimp_allowed_files "vimp.asi ViceHook.dll xinput1_4.dll"`, or better their
hashes. The server asks GitHub once for each release's `SHA256SUMS.txt`; a server without a way out can have
that file as `client-hashes/<version>.txt` beside server.cfg. Players on the server's own machine are never put
out (the log says what would have been refused).

The client of 0.3.3 cannot tell its layer's own DLLs (larp and VODKA load the game itself as DLLs from their cache)
from one loaded from elsewhere, so the server only writes that client's unsigned DLLs to the log (`not judged`)
instead of putting the player out, as the server of 0.3.3 did. That client only gets in when
`vimp_min_client_version` was lowered.

Keep `vimp_min_client_version` at its default (`server`): a game older than this check cannot report its files and
is let in without it, so a server that lowers the minimum lets players skip the check by joining with an old
version.

This catches players who drop a trainer into the game or run a changed client without more effort. It cannot
catch someone who changes the client to lie about its files, so keep the rules that matter on the server: ACE for
commands, and checks in your resources' server events ([SECURITY.md](SECURITY.md), "Modified clients").

## 5. Show it in the Public tab

Listing is **off by default**, so a private server never shows up by accident. To turn it on, add to `server.cfg`
(in the launcher: a convar `sv_master` with the value `1` under Convars):

```
set sv_master 1
```

The server then sends a small heartbeat to `masterlist.vimp.app` at start and about once a minute: its name, port,
player count, max players, version and whether it has a password. Nothing else. See
[MASTERLIST.md](MASTERLIST.md) for the exact contents.

The masterlist lists a server **only if it can reach it back on the TCP port**. So the server must listen on
`0.0.0.0` and TCP 7788 must be open from the internet, not only UDP. The console says what happened, one line when
it changes:

```
masterlist: listed (verified)
masterlist: heartbeat failed: ...
```

If it is listed but not verified, the TCP port is closed: check the firewall and the router. On Linux the
heartbeat needs `curl` installed (`cannot run curl` in the log means it is missing). The heartbeat goes out over
IPv4, so the address listed is the server's IPv4 one even on a host that also has IPv6. A server drops off the
list about two minutes after its last heartbeat. The list is also on [vimp.app](https://vimp.app/#servidores).

## 6. Resources and resources.key

Resources are FiveM-style folders (an `fxmanifest.lua` and Lua scripts) in `resources\` beside `server.cfg`,
started with `ensure <name>`. The default ones and how to write your own are in [RESOURCES.md](RESOURCES.md). The
launcher's **Resources** tab installs reviewed ones from [resources.vimp.app](https://resources.vimp.app) into your
Host server folder in one click.

**Players download them before the game starts.** When a player presses Connect, the launcher fetches the
resources' client files from your server's TCP port and keeps them in a cache, so the next join only downloads
what changed. That is one more reason the TCP port must be open.

**resources.key.** The files are sealed (encrypted) for that download and for the players' cache with a key the
server makes the first time it runs: `resources.key`, beside `server.cfg`. Only a player who joined gets the key,
so the cache folder and the HTTP port do not give your scripts away.

- **Back it up**, and copy it along when you move the server to another machine.
- **Keep it private**: whoever has it can open the sealed files. Do not put it in a public repository.
- **Losing or replacing it is not fatal**, but every player's cache for your server becomes useless and they
  download everything again.

The loading screen's page (a resource with `loadscreen`, such as the default `vimp-loadscreen`) is the exception: its
files (HTML, CSS, pictures, fonts, not its scripts) go unsealed, because the player sees it before joining. Put
nothing in them you would not show to everyone who connects.

A player who joined can still read the client scripts from the game's memory, as in any game that runs server
scripts: keep secrets in server scripts, which never leave your machine.

### JavaScript and C# resources

Most resources are Lua, which needs nothing. A resource can also have JavaScript or C# (see
[RESOURCES.md](RESOURCES.md#lua-javascript-and-c)); both are off until you turn them on:

1. **Get the runtimes.** Download `VI-MP-runtimes-v<version>-x64.zip` from the same release page as VI:MP and
   extract it into the server's VI:MP folder, so `node`, `dotnet` and `v8` sit beside `vimp-server`. Updates keep
   them; take the zip again only when a release's notes say the runtimes changed. (Or install Node.js 18+ or the
   .NET 10 runtime yourself and point `vimp_js_node` / `vimp_dotnet` at them.)
2. **Turn them on** in `server.cfg`, before the `ensure` lines: `set vimp_js 1` for server JavaScript,
   `set vimp_csharp 1` for server C#. The console then says `[js] Node.js ... runs the resources' server JavaScript`
   (or `[cs] .NET ...`). Without them, a resource's JS or C# is skipped and its Lua still runs.
3. **Tell your players** if your resources have client JavaScript or C#: each player needs the runtimes zip too, and
   `js=1` in `vimp.ini`; client C# also needs your server's address in their `cs=`. A player without them still
   joins, and gets only the Lua part.

Server JavaScript and C# run with the server's rights on your machine (files, network), as a Lua resource with
`io` would: install them only from authors you trust. Client C# is not sandboxed in the players' games, which is why
each player has to name your server before it runs there.

## 7. Versions and updates

**Release channels.** VI:MP has two: **Stable** (normal releases, `v0.2.9`) and **Beta** (pre-releases,
`v0.3.0-beta.2`). A server and its players should be on the same channel. Run the stable `vimp-server` for a public
server; run a beta one only if your players use the Beta channel (Settings > Updates > Channel). See
[UPDATES.md](UPDATES.md).

**Updating the server.** The launcher updates itself (and the `vimp-server.exe` beside it) but never replaces your
`server.cfg`, resources or anything else in the `server` folder. A dedicated server you run from a terminal: stop
it, put the new release's files in place, start it (with [the server alone](#the-server-alone-windows-and-linux): unpack
the new one, copy your `server` folder into it, start the new one). Under Pterodactyl the egg updates by itself.

**Oldest game version let in.** `vimp_min_client_version` decides which players' games may join:

| Value | Who can join |
|---|---|
| `server` (default) | Games of this server's version or newer |
| `off` | Any version |
| a version, such as `0.2.9` | That version or newer |

The server gives this version in `/info.json` (`minClient`, left out with `off`), so `vimp play` tells the player
before it opens the game. A player with an older game is refused with a message to update. The launcher's "Play vX.Y.Z" in a server's
details lets them switch to the server's version.

## Pterodactyl and Linux

[examples/pterodactyl/](../examples/pterodactyl/) has an egg that builds `vimp-server` from source on the node and
follows a branch, the stable releases or the betas, plus a node updater that restarts servers (warning the players
first) when there is something new. One allocation is enough: the game uses its UDP port and the TCP port of the
same number. Give it 1 GB of RAM and 2 GB of disk for the build.

The simplest way on Linux is [the server alone](#the-server-alone-windows-and-linux), from the release page. To build it
by hand instead: install Rust and `g++`, then

```
git clone --recurse-submodules https://github.com/VI-MP/VI-MP.git
cd VI-MP
cargo build --release --locked -p vimp-server
./target/release/vimp-server --cfg /path/to/server.cfg --bind 0.0.0.0:7788
```

Check out a release tag (`git checkout v0.2.9`) for the version your players have.

## Backups

Everything that matters is beside `server.cfg`:

| File | What |
|---|---|
| `server.cfg` | Your settings |
| `resources\` | Your resources |
| `resources.key` | The key your resources are sealed with (private) |
| `bans.json` | Bans |
| `server-keys.txt` | Licenses linked to players' per-server keys ([SERVER-KEYS.md](SERVER-KEYS.md)) |
| `player-ids.txt` | The number each player keeps on this server (`uid:<n>`) |
| `vimp.db` | What resources saved (KVP, database) |

## When something goes wrong

| Symptom | Look at |
|---|---|
| Friends cannot connect | The server listens on `0.0.0.0` (not "This PC"), the firewall rule, the router forward for **UDP**, and the address they type |
| "Downloading resources" is skipped and joining is slow | **TCP** 7788 is closed |
| Not in the Public tab | `sv_master 1`, and the `masterlist:` line in the console: "not verified" means TCP is closed from the internet |
| "Update" message when joining | The player's game is older than `vimp_min_client_version`: they update, or switch to the server's version |
| Everyone downloads all resources again | `resources.key` changed or was lost |
| A resource misbehaves | The console; `set vimp_server_log on` keeps it in files. `set vimp_client_logs on` keeps the players' game logs (they are told) |

Help: the [Discord](https://discord.gg/PAAVfqVw6M).
