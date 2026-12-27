# Game layers ("builds")

VI:MP runs on the game layers of the VIctory family. They all run the same game, the Xbox Series build 1.0.2.1
(`game_scarlett_master.exe`, PE stamp 1794606036), and the client finds the game under each one, so `vimp.dll` is
the same everywhere. Only `vimp.exe` needs to know which layer it starts (`cli/src/runtime.rs`).

| Build | Program | Variables | Where VI:MP puts the client | Tested |
|---|---|---|---|---|
| larp (larpcity/larp, "CNF") and its forks: larp-amd, GIMZZY's... | `bin\larp.exe` | `LARP_*` | `<folder>\mods` (larp loads it); for AmericasLauncher CNF installs, `OneClickCnfConsole` (`--console`) and `<folder>\options.ini` (`frame_rate`, `stream_budget`, `fsr_fg_version`) are forwarded, plus `LARP_FSR_PATH` when `bin\fsr` exists | yes |
| VODKA (skuza's larp fork) | `vodka.exe` (alone in its folder) | `LARP_*` | `mods` beside `vodka.exe`; saves, settings.ini and caches where its launcher puts them (`%APPDATA%\app.skuza.vodka\data` and `cache` by default, read from its `launcher-config.json`), else `%LOCALAPPDATA%\larp`. The output resolution, console, VSync and Allow Tearing chosen in its launcher (`launch.resolution`, `launch.console`, `launch.vsync`, `launch.allowTearing` there) are passed as its launcher does (`LARP_RESOLUTION`, `--console`, `LARP_VSYNC=1`, `LARP_NO_TEARING=1`). Its Built-in MFG-Unlocker (`launch.useMfgUnlocker`, `launch.mfgUnlocker`; DLSS frame generation on RTX 20/30/40) goes in `LARP_MFG_UNLOCKER` (the player's own DLL, else `mfg\MFGUnlocker.dll` beside `vodka.exe`), and the `streamline`, `xess` and `fsr` folders beside it in `LARP_STREAMLINE_DIR`, `LARP_XESS_PATH` and `LARP_FSR_PATH`| yes |
| Vodka Continued | `vodka-continued.exe` | `LARP_*` | `mods` beside the program. AmericasLauncher uses the `vodka-continued` entry for resolution and console. | yes |
| Vodka-RDNA (VGLALALA's VODKA fork) | `vodka.exe` in a folder named `vodka-rdna...` | `LARP_*` | as VODKA, with its files in `%APPDATA%\app.vglalala.vodka-rdna` | no |
| minixs and any other larp fork that renamed its program | `minixs.exe`, or any program that reads `LARP_DATA_DIR` (`bin\`, the folder or `target\release\`) | `LARP_*` | `mods` by the program | no |
| an older larp without its own mods loader | `bin\larp.exe` | `LARP_*` | `<folder>\mods` + VI:MP's loader `bin\xinput1_4.dll` | no |
| VIctory and its forks (VIctory Raptor, VIcious Scarlett...) | `victory.exe` (the folder, `bin\` or `target\release\`) | `VICTORY_*` | `mods` by the program + VI:MP's loader beside it | no |
| [VIctory Suspect](https://github.com/DKSus17/Suspect) (NVIDIA Edition) | `victory-suspect.exe` | `SUSPECT_*` | `mods` next to the engine, using its built-in loader | no |
| Darner | `bin\darner.exe` | `DARNER_*` | `%DARNER_HOME%\mods`, else `%LOCALAPPDATA%\darner\mods` | no |
| [WinMac](https://github.com/sahib453/WinMac) (Apple Silicon Macs, under Wine) | `tools/macos/repro-native.sh`, started by the [macOS launcher](MACOS-LAUNCHER.md#play-with-winmac), not by `vimp.exe` | `WINMAC_*` | a `mods` folder made for each session (`WINMAC_MODS_DIR`) | no |
| anything else | `runtime_command` | - | `runtime_mods` | no |

Every build VI:MP knows by name is one row of `BUILDS` in `cli/src/runtime.rs`: its name, its family, its program
names and the words of its folder name (for ports that kept their family's program, such as larp-amd, GIMZZY or
VIctory Raptor). Adding a port of a family VI:MP already knows is one row there: the family says how it starts,
where its mods and files go and which variables it reads. The row gives it its name in the launcher ("VODKA ·
vodka-win64") and lets the quick setup look for its folder on the PC.

Select `vodka-continued.exe` or its folder for Vodka Continued. VI:MP skips the separate launcher when scanning.
Standalone VODKA and Continued read launch options from `launcher-config.json` in `%APPDATA%\app.skuza.vodka`,
or beside the engine when `vodka-portable.txt` is present. An explicit resolution takes precedence over Ultrawide.

VODKA, Vodka Continued or Vodka-RDNA installed by AmericasLauncher (`.launcher-source` or `.al-release.txt` in the folder)
starts with the console and resolution chosen in AmericasLauncher (`ConsoleMode` and `Resolution` in its `config.json`),
not with those of VODKA's own launcher. A VODKA it built from source uses its data folder (`VodkaRoot`, else
`%LOCALAPPDATA%\larp`).

A program with a name VI:MP does not know is told by what is inside it: one that reads `LARP_DATA_DIR` is larp,
`DARNER_DATA_DIR` Darner, `VICTORY_DATA_DIR` VIctory (larp first, since larp forks may keep VIctory's names). So a
new larp fork plays without a VI:MP release; the names in the table are only the quick way. VI:MP looks at up to 8
programs in each place, skipping the game, `vimp*.exe`, installers and `AmericasLauncher.exe` (it holds
`LARP_DATA_DIR` because it starts LarpCity's larp, but it is the launcher: started by VI:MP, it asked for
administrator rights and Windows refused it, os error 740). The quick setup also offers the larp folders
AmericasLauncher installed (the `Cnf*Folder` paths of `%LOCALAPPDATA%\AmericasLauncher\config.json` and
`%LOCALAPPDATA%\cnf-larp*`).

All three programs start the game the same way: `<program> run <game> --console series-x --execute`.

## VIctory Suspect on Windows

Install the engine in the SUSPECT launcher first. In VI:MP, pick **VIctory Suspect** from the detected builds.
For manual setup, browse to `victory-suspect.exe` in `%LOCALAPPDATA%\VIctorySuspect\versions\<version>`.
The configuration program `VIctory-Suspect-Launcher.exe` is not the engine. From the command line the family
name is `suspect`.

VI:MP reads the game folder and preferred installed version from `launcher\config.json`.
Set `VICTORY_SUSPECT_HOME` to an absolute path for a custom installation. The launcher's
`suspect-install.json` identifies which settings format each engine uses.

- **2.0.0** uses `suspect-cache-2` and passes `data\suspect.toml` with `--config` if present.
  An explicit engine `--config` takes precedence. Run the SUSPECT launcher first to save your settings.
- **1.2.0 and the original 2.0.0-beta** keep their `settings.ini` and `suspect-cache`.
  Both cache generations respect the parent directory chosen in `cache-folder.txt`.

Freeroam still uses separate player data. VI:MP puts its client in the engine's own `mods`
folder. The engine can also load plugins from other folders. Turn off SUSPECT Menu (VISE)
in the launcher and remove story-only mods from the load paths before playing multiplayer.

## Picking one

- The quick setup asks only for the folder: it lists the builds it found on the PC (and fills in the first),
  and says which build the folder is. It never asks which build you play with.
- Settings > Game folder: the layer's folder (Browse: pick its program). Settings > Build: found by itself, or
  pick one when a folder holds more than one.
- From a terminal: `vimp config larp <folder>` (the key keeps its old name) and `vimp config runtime
  auto|larp|victory|bogdy|suspect|darner|custom`, or `--larp` and `--runtime` on `install`, `status`, `remove` and `play`.
- Custom: `vimp config runtime custom`, `vimp config runtime_command "C:\X\x.exe run {game} --execute"` (`{game}`
  is the game exe) and `vimp config runtime_mods C:\X\mods` (where that layer, or VI:MP's loader, loads
  `vimp.dll` from). VI:MP only adds its own `VIMP_*` variables there.

## What differs

- **Intro movies**: always skipped. For larp and its forks (VODKA, minixs...) `vimp play` passes the game's own
  `-skipToIIS` as its first argument (after `--`, which those layers hand to the game), with no option to turn it
  off. A game build that does not know the switch plays them; other layers get nothing.
- **Graphics and controls**: the layer's own. VI:MP sets none of them: the game plays with what the
  layer's menu (larp's F10) and its settings.ini say, as when it starts by itself. In freeroam without a save game,
  each start imports the layer's settings.ini files. For VODKA and Vodka Continued, F10 edits stay in the
  player's copy. VI:MP remembers the last runner settings per title in `data.settings` beside the player's
  data folder. Only keys changed or removed in the runner since then override the player's choices.
  On the first run with an existing profile, the newer file wins for keys present in both files.
  One thing is changed in that copy: VODKA's own
  "Crowd density" and "Traffic density" sliders (`crowd_density`, `traffic_density`) go to 100 %, because the server
  decides how many people and cars there are (`vimp_npc_dense`, `vimp_traffic_dense`) and a slider at 0 % would empty
  it for that player. The layer's own file is not touched, and a start from your own save plays with it as it is. VI:MP only points the layer
  at its own files, as its own launcher does: `<prefix>DLSS_PATH` (its `bin\dlss`), `LARP_FSR_PATH` (its `bin\fsr`), and, for larp, `LARP_CONTROLS_INI`
  (its `controls.ini`). Settings > Console profile (or `vimp config console auto|x|s`) follows the layer's launcher by default and can override it. `vimp play --set KEY=VALUE` still passes any of the layer's variables for one start.
- **Saves**: freeroam without a save game copies the layer's data folder (without the saves) to a folder of VI:MP's
  own: `<larp>\vimp\<name>\data` for larp, `%LOCALAPPDATA%\ViMP\<layer>\<name>\data` for VIctory and Darner, and
  for a larp or VODKA built from its source (a folder with `Cargo.toml` or `.git`, as AmericasLauncher installs
  VODKA): VIctory and newer larp builds refuse game data inside their source tree. A custom layer plays from your
  save.
- **The game exe**: `--game`, `vimp config game`, else the one the layer knows (larp's `game-dir.txt`, Raptor's
  `game-path.txt`), else the one chosen in AmericasLauncher
  (`GameExe`, else `GameFolder`, in its `config.json`: two folders above the build in a portable copy, or in
  `%LOCALAPPDATA%\AmericasLauncher`).
- **VI:MP's loader** (`xinput1_4.dll`): for a layer that loads no mods by itself. The layer's program imports
  `xinput1_4.dll` and Windows takes the copy beside it first; the loader hands XInput on to the system's and loads
  `vimp.dll` from the `mods` folder above the program, else beside it. VI:MP brings it in `loader\` beside
  `vimp.exe` (built from `client/host/loader.cpp`) and never overwrites another mod's `xinput1_4.dll`.
- **Another mod's `ViceHook.dll`** in the same `mods`: larp and its forks leave every `.asi` there to it, and the game
  would have two bases hooking the same places. VI:MP sets it aside while its game runs and puts it back after. The one
  VI:MP itself installed up to 0.3.x is removed on the next Connect: what it did is inside `vimp.dll` now.
- **[The client's files](#the-clients-files)** are the same under every layer.
- **Keys**: larp uses F5-F10, Darner F1; VI:MP uses F2 (menu), F11 (debug) and Enter (chat).
- **Network**: every layer here cuts the game's own connections (loopback only); `vimp.dll` uses the host's Winsock,
  which goes out under all of them.

A game build other than 1.0.2.1 is not supported: the client binds natives by id for that build, and `vimp.dll` reads
a few of its addresses.

## The client's files

`vimp.dll` is the only file VI:MP puts in a layer's `mods` folder. What the client writes (`vimp.ini`, its logs, the
resources' storage) is in `%APPDATA%\ViMP\client`, one folder for every layer, which `client/datadir.h` and
`cli/src/clientdata.rs` work out the same way. `VIMP_DATA_DIR` names another one: for a test, or for two games that must
not share their settings.

- **Coming from 0.4.0-beta.1 or older**, which had `vimp.asi`, `vimp_stream.dll`, `vimp.ini` and the logs in `mods`: the next
  Connect or `vimp install` takes the two programs out and moves the rest to the data folder. With VI:MP in two layers,
  the settings changed last are used, and the others are kept in the data folder's `old`. While a game with the older
  client is open nothing moves.
- **Going back** to such a version from this one (Settings, or `vimp update --to`) copies the settings back to `mods`.
- **`vimp.asi` still works**: a client under that name keeps its files beside itself, as before. VI:MP's macOS app and
  older launchers install the release's `vimp.asi`, which is the same file as `vimp.dll`. With both in one `mods`,
  `vimp.dll` stays off and `vimp.asi` plays.
- **A Windows user name the system's code page cannot write**, on a disk without short names: the client cannot open that
  folder, so both sides use `mods` as before.
