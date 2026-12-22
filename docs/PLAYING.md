# Playing VI:MP

How to install VI:MP, join a server and keep it up to date. For hosting a server see [HOSTING.md](HOSTING.md); for
what VI:MP does on your PC see [SECURITY.md](SECURITY.md).

- [What you need](#what-you-need)
- [Install](#install)
- [Join a server](#join-a-server)
- [In the game](#in-the-game)
- [How you start: freeroam, base save, your save](#how-you-start-freeroam-base-save-your-save)
- [Updates: Stable and Beta](#updates-stable-and-beta)
- [Play from a terminal with `vimp`](#play-from-a-terminal-with-vimp)
- [Remove VI:MP](#remove-vimp)

## What you need

- Windows 10 or 11, 64-bit, with the Microsoft Edge WebView2 Runtime (already part of Windows 10/11).
- A game layer that already starts GTA VI 1.0.2.1 on your PC: larp (larpcity/larp) or a fork of it (larp-amd,
  GIMZZY's...), VIctory or a fork of it (Raptor...), or Darner. larp is the one VI:MP is tested on; the others
  should work, untested. See [RUNTIMES.md](RUNTIMES.md). VI:MP includes none of them, nor the game.

## Install

Pick one, from [Releases](https://github.com/VI-MP/VI-MP/releases):

- **Installer (easiest):** `VI-MP-Setup-v<version>-windows-x64.exe`. It needs no administrator rights, adds a Start
  menu shortcut and registers `vimp://` links, so a Join button on vimp.app opens the launcher
  ([INSTALLER.md](INSTALLER.md)).
- **Zip:** `VI-MP-v<version>-windows-x64.zip`. Unzip it anywhere, for example `C:\Games\VI-MP`, keep the files
  together and double-click `vimp.exe`.

VI:MP is not code-signed yet, so Windows SmartScreen may say "Windows protected your PC": More info > Run anyway.
[SECURITY.md](SECURITY.md) says why, and how to check that a download is the real one.

## Join a server

1. Open VI:MP. The first time, a quick setup asks which build you play with (larp, VIctory or Darner), its folder,
   the game exe if the build does not know it, and your player name. Later: Settings > Run quick setup.
2. The window puts `ViceHook.dll` and `vimp.asi` into the layer's `mods\` folder (and `vimp.ini` the first time),
   and does it again before each Connect when they are missing or another version. The footer shows their state. If
   it cannot (an open game holds an older copy, for example), it says why before the game starts.
3. Pick a server in the list (public servers, the ones you added, the ones on this PC and on your local network,
   with players and ping), or type `IP:port` in "Direct connect". If it is locked, type its password.
   **Quick join** picks one for you: a public server that answers, has room, runs your version and has no
   password, with players and a ping under 160 ms first, then the most players, then the lowest ping.
4. Press Connect (or Enter, or double click): you land in freeroam.

To bring a friend, select the server and press the link button next to Copy IP: it copies the server's invite
link, `https://vimp.app/join/<address>`, which opens VI:MP on that server (the same page Discord's Join button
opens). An address that only works on your PC or your local network has no invite link.

The client stays in the layer's `mods` after that (install once). Next time you can open the game the way you
always do (VODKA's launcher, AmericasLauncher, larp): VI:MP loads offline, says "Offline · F2 servers" bottom left,
and changes nothing in your game. Once the world is up the F2 menu opens on its Servers page by itself: your saved
servers and the public ones, with players and ping. Press Enter twice on one and the game restarts on that server,
in freeroam, as Connect does (your story save is not played on). If the launcher exits before the switch, the
current game stays open. A server-switch close request is not a crash or proof that the next game reached the
server: see `vimp-switch.log` beside `vimp.asi` for the launcher's next steps. For a direct Connect from the launcher,
use the `vimp-play-<profile>.log` from that attempt instead. Esc closes the menu and you keep playing your story.
A server with a password is joined from the VI:MP window. `vimp remove` (or uninstalling VI:MP) takes the client out.
If another mod's `ViceHook.dll` or another multiplayer's client is in `mods`, VI:MP is there only while its own game
runs, as before, and puts theirs back after.

## In the game

| Key | What it does |
|---|---|
| `Enter` | Text chat (Enter sends, Esc closes). `/help` lists the chat commands: yours and the server's |
| `N` | Hold to talk (or "Open microphone" in F2) |
| `G` | Get in a car as a passenger |
| `F2` | The VI:MP menu: Servers (Enter twice restarts the game on one), Settings (interface, chat, voice; saved at once), Debug. Tab switches pages |
| `F3` | Show or hide the player list |
| `F8` | The console ([CONSOLE.md](CONSOLE.md)) |
| `F11` | Debug panel, once "Debug panel" is on in F2 |

The same settings are in the launcher's Settings, which a running game picks up. They are stored in
`<larp>\mods\vimp.ini`; every option, with its default and what it does, is in
[client/vimp.ini.example](../client/vimp.ini.example). Graphics and controls are the game layer's own (larp's F10
menu): VI:MP does not set them.

## How you start: freeroam, base save, your save

By default you start in online freeroam from a new game with its prologue ended: no story, so no texts, calls or
objectives, the same for everyone, at the server's spawn point (the prologue locks the pause map, though). VI:MP uses
a data folder of its own (`<larp>\vimp\<name>\data`, or `%LOCALAPPDATA%\ViMP\<layer>\<name>\data` for VIctory,
Darner and a layer built from its source), cleared of saves before each start, so your story save is never
touched. Settings > "Start from" > Base save (or `--base-save`) starts from VI:MP's base save instead (`base-save`
beside `vimp.exe`, past the prologue: the map opens, but the story's texts and objectives come with it); `--save`
starts from your own save. In freeroam the story's missions and the side characters' jobs are off the map, the
minimap and the pause map's Story list; shops, races, robberies and the other activities stay.
The world has only players by default; `players_only=0` in `vimp.ini` brings back the game's own people and
traffic.

## Updates: Stable and Beta

| Channel | Built from | GitHub release | Who gets it |
|---|---|---|---|
| Stable (default) | `main` | a normal release, `vX.Y.Z` | everyone |
| Beta | `develop` | a pre-release, `vX.Y.Z-beta.1`, `-beta.2`... | testers who pick Beta |

A release of VI:MP updates itself from this repo's [GitHub releases](https://github.com/VI-MP/VI-MP/releases).
When the window opens it asks for the latest release of its channel; if it is newer, it downloads its
`*-windows-x64.zip` (checking its SHA-256 against GitHub's digest and the release's `SHA256SUMS.txt`), puts the new
files beside `vimp.exe` and restarts. Your `config.ini`, the client's `vimp.ini` and the files already in the
`server` folder (`server.cfg`, resources) are never replaced.

- **Channel:** Settings > Updates > Channel, or `vimp config update_channel beta` (`stable` to go back);
  `vimp update --beta` / `--stable` uses a channel for one run. Changing the channel alone does not downgrade: you
  stay on the beta until a newer stable release is out.
- **Mode:** `vimp config auto_update auto|notify|off` installs on its own, only tells you, or never checks.
  "Check for updates" in the footer asks at any time; `vimp update --check` and `vimp update` do the same from a
  terminal.
- **An older server:** your version can join it: a server lets in its own version or newer, unless its owner changed
  `vimp_min_client_version` ([HOSTING.md](HOSTING.md#7-versions-and-updates)).
- **Version to play:** to play the exact version a server runs, or to leave a beta at once: Settings > Updates >
  Version to play (or press the version in the footer), "Play vX.Y.Z" in a server's details, or
  `vimp update --list` and `vimp update --to stable|staging|X.Y.Z`.
- **A server that wants a newer version:** `vimp play` says so before it opens the game. `vimp play <server>
  --match-version` installs the server's version (stable or beta) and joins with it; other launchers can use it.

A `vimp.exe` built from the repo (`target\release`) does not update itself. It downloads with Windows' own
`curl.exe` (HTTPS, only from this repo's releases) and unzips with `tar.exe`; it checks the SHA-256 itself and
installs nothing that does not match. More in [UPDATES.md](UPDATES.md).

## Play from a terminal with `vimp`

```
vimp config larp C:\larp
vimp config name YourName
vimp servers add Home 192.168.1.10
vimp servers                       (name, players and ping of each)
vimp play Home
vimp play 203.0.113.10:7788 --password P
```

`vimp play` copies the client into `<larp>\mods` when it changed, then starts larp with the
server, your name and freeroam. Graphics and controls are larp's own (its F10 menu and settings.ini): VI:MP does
not set them. Intro movies are always skipped (the game's own `-skipToIIS`). The client stays in `mods`
after (larp or VODKA opened on their own load it offline: F2 lists the servers). Only when another mod's
`ViceHook.dll` or another multiplayer's client (AmericasM's `americasm.asi`, which cannot share a game with VI:MP) is
there, a small `vimp mods-guard` takes VI:MP out again when the game closes and puts theirs back. `vimp.ini`, your
in-game settings, stays. `vimp play --after-pid N` first waits for that process to close (what F2 > Servers uses).
Freeroam ends the prologue and puts you at the server's spawn point. `--save` starts freeroam from your save,
`--story` plays your save as it is. A launcher can call it with `--wait` and its own `LARP_*` variables, which are
kept. If larp has no `game-dir.txt`, tell it where the game is: `vimp config game <game_scarlett_master.exe>`.
`vimp remove` takes the client out of the layer.

`vimp help` lists every command.

## When something goes wrong

The game does not open, Connect stays on "Starting game", or the game closes: open **Settings > Save
diagnostics**. It makes `vimp-diagnostics-<date>.zip` in the `diagnostics` folder beside `config.ini` and shows it
in Explorer: send that file to whoever helps you (Discord, a GitHub issue). It holds:

- `summary.txt`: VI:MP's version, Windows', the build and its folders, `vimp status`, whether the game's process
  and the build's program run now, and which files it found. Its "Start (the prologue)" part says why a player was
  left in the story's prologue: a verdict first (the client did not load, the game was opened without Connect, story
  mode, the game kept running the prologue after it was ended, the world never came up...), then what the last
  Connect started from (a new game, the base save, the player's own save) and the client's `freeroam:` lines,
  among them its `freeroam: start report:`, written 30 s after the world is up.
- `vimp-launcher.log`: what the launcher did, one line each: every Connect, every line `vimp play` said, when the
  game's process was seen and when it closed, every notice. It starts over past 1 MB (the previous one is kept as
  `vimp-launcher.old.log`).
- `mods-guard.log` and `mods-installed.txt`: whether the guard saw the game and when it took the client out.
- The newest `vimp-play-<profile>.log` files from the game folder (what the build printed while starting the game),
  and the newest `.log` files from the build's `mods` folder (`vimp.log`, `vimp-switch.log`...) with `vimp.ini`. No
  `vimp.log` there means the game never loaded the client.
- `config.ini`, with the value of any key that names a password, token or secret replaced by `<removed>`.

Each log is cut to its last 2 MB. It holds your player name and your folders' paths. "Open the logs folder", under
the button, opens the folder beside `config.ini`. If the game is not seen within 2 minutes of Connect, the launcher
says so and points here.

"cannot start ...: The requested operation requires elevation (os error 740)": the build chosen in Settings is a
program that asks for administrator rights. Most often it is `AmericasLauncher.exe` in the game's folder, which is
a launcher, not the build: choose the larp folder AmericasLauncher installed instead (Settings > Build). If it is
the build itself, untick "Run this program as an administrator" in its Properties > Compatibility. VI:MP never
asks for administrator rights.

## Remove VI:MP

- Installed with the Setup: Settings > Apps > VI:MP.
- From a zip: `vimp remove` takes the client out of the game layer; then delete the folder.

Your `config.ini` is in `%APPDATA%\VI:MP`; delete it too for a clean slate.
