# VI:MP documentation

Start with the row that describes you. Every document is listed once, under the reader it is mainly written for.

| I want to... | Start here |
|---|---|
| Play on a server | [PLAYING.md](PLAYING.md) |
| Host a server | [HOSTING.md](HOSTING.md) |
| Write a resource (scripts) for a server | [RESOURCES.md](RESOURCES.md) |
| Change VI:MP itself | [../CONTRIBUTING.md](../CONTRIBUTING.md), then [BUILDING.md](BUILDING.md) |
| See what changed in a version | [releases/](releases/) |

## Players

| Document | About |
|---|---|
| [PLAYING.md](PLAYING.md) | Install, join a server, keys, Stable and Beta, the `vimp` command line |
| [MACOS-INSTALL.md](MACOS-INSTALL.md) | Install and verify a staged macOS development preview |
| [RUNTIMES.md](RUNTIMES.md) | The game layers ("builds") VI:MP runs under: larp, VIctory, Darner and their forks |
| [SECURITY.md](SECURITY.md) | What VI:MP does on your PC, antivirus warnings, checking a download, reporting a vulnerability |
| [VOICE.md](VOICE.md) | Voice chat |
| [CONSOLE.md](CONSOLE.md) | The in-game F8 console |
| [PS5.md](PS5.md) | Playing from a jailbroken PS5: the game side, the bridge (`vimp-ps5-bridge`) and what crosses |

## Server owners

| Document | About |
|---|---|
| [HOSTING.md](HOSTING.md) | From the first start to the Public tab: ports, `server.cfg`, admins, bans, resources, backups |
| [../packaging/server.cfg.example](../packaging/server.cfg.example) | Every setting the server reads, with its default |
| [SERVER-KEYS.md](SERVER-KEYS.md) | Per-server keys: how players' licenses are protected and what to back up |
| [DISCORD.md](DISCORD.md) | Players' Discord accounts on servers: the checked `discord:` identifier, for roles and permissions |
| [MASTERLIST.md](MASTERLIST.md) | Showing a server in the launcher's Public tab |
| [../examples/](../examples/) | Running the server elsewhere: a Pterodactyl egg and a node updater |

## Resource developers

| Document | About |
|---|---|
| [RESOURCES.md](RESOURCES.md) | Resources and scripts: `fxmanifest.lua`, events, exports, the default resources |
| [SERVER-API.md](SERVER-API.md) | Server functions, events, commands, ACE and `server.cfg` convars |
| [CLIENT-API.md](CLIENT-API.md) | Client functions, game helpers and client settings |
| [NATIVES.md](NATIVES.md) | GTA VI natives and the VI:MP API. Searchable at [vimp.app/natives](https://vimp.app/natives) |
| [NUI.md](NUI.md) | Resource pages (HTML menus and HUDs) |
| [LUA-SDK.md](LUA-SDK.md) | LuaLS autocomplete and side-aware checks for Lua resources |
| [MAPS.md](MAPS.md) | Custom maps: map files (`map` in `fxmanifest.lua`), `CreateObject`, and streamed game files (`stream/`) |
| [JAVASCRIPT.md](JAVASCRIPT.md), [CSHARP.md](CSHARP.md) | JavaScript and C# resources (both off by default) |
| [FIVEM-COMPAT.md](FIVEM-COMPAT.md), [FIVEM-NATIVES.md](FIVEM-NATIVES.md) | What of FiveM works today, counted from the code |

## Contributors to VI:MP

Rules first: [../CONTRIBUTING.md](../CONTRIBUTING.md) for people, [../AGENTS.md](../AGENTS.md) for AI agents.

| Document | About |
|---|---|
| [BUILDING.md](BUILDING.md) | Build, install, test, package; the repository layout |
| [MACOS-LAUNCHER.md](MACOS-LAUNCHER.md) | Build and verify the macOS launcher, native NUI helpers and preview artifacts |
| [PROTOCOL.md](PROTOCOL.md) | Every message on the wire. Read it before touching `proto/` or any networking |
| [SYNC-V2.md](SYNC-V2.md) | The design of the sync: why VI:MP copies players through natives |
| [SYNC-TEST-CHECKLIST.md](SYNC-TEST-CHECKLIST.md) | What to check in the game for each sync feature, and its switch |
| [STATUS-SUITE.md](STATUS-SUITE.md) | Bot lane selection, evidence captures, and coverage by public sync ID |
| [RECORDING.md](RECORDING.md) | `record` on the server and `vimp-bot --replay`: a bot that drives (or walks) the way you did |
| [RELOAD-SYNC-VALIDATION.md](RELOAD-SYNC-VALIDATION.md) | Reload and held item identity, expected skips, and two-client test steps |
| [ROADMAP.md](ROADMAP.md) | What the team plans next (Now, Next, Later); shown in the Discord's #roadmap |
| [SYNC-STATUS.md](SYNC-STATUS.md) | How far the sync has got, situation by situation; published as vimp.app/status |
| [ENGINE-ADDRESSES.md](ENGINE-ADDRESSES.md) | Every fixed game address the client depends on, and how each is checked |
| [NATIVE-HUNT.md](NATIVE-HUNT.md) | Finding what an unnamed native does: ViceHook's tracer and `tools/native_hunt.py` |
| [TRACE.md](TRACE.md) | The client's trace channel (logs and sync snapshots as JSONL) |
| [NETBENCH.md](NETBENCH.md), [NETBENCH-PHASE0.md](NETBENCH-PHASE0.md) | The network benchmark and its first report |
| [UI.md](UI.md), [IDENTITY.md](IDENTITY.md) | The in-game interface and the visual identity (logo, palette, typefaces) |
| [TRANSLATING.md](TRANSLATING.md) | Adding or fixing a launcher language |
| [UPDATES.md](UPDATES.md) | The updater, the Stable and Beta channels, how a release is made |
| [INSTALLER.md](INSTALLER.md) | The Windows installer and `vimp://` links |
| [NEWS.md](NEWS.md) | The launcher's News tab and where its items come from |
| [notes/](notes/README.md) | Design notes and research. Dated, not kept up to date |

## Keeping this folder tidy

- **One topic, one file, listed here.** A new document gets a row in the right table above in the same change.
- **Files keep their names.** Code comments, release notes, vimp.app and links people have shared point at
  `docs/<NAME>.md`. Do not rename or move a reference document; add to it or replace its content.
- **Generated files are not edited by hand:** `NATIVES.md`, `natives-named.json` and `natives-unnamed.json` come
  from `tools/gen_docs_catalog.py`, and `FIVEM-NATIVES.md` from `tools/compat_report.py`.
- **`releases/` is history.** One file per version, read by the release workflow as the release's notes. Never
  edit the notes of a version that is already out.
- **Notes that explain a past decision** go to [notes/](notes/README.md), not here. A note nobody needs any more
  is deleted: git keeps it.
- Everything is in English.
