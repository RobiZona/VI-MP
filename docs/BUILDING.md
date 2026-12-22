# Building and testing VI:MP

For contributors. The rules for getting a change merged are in [CONTRIBUTING.md](../CONTRIBUTING.md); this page is
how to build, run and test the code.

- [What builds where](#what-builds-where)
- [What you need](#what-you-need)
- [Build and install](#build-and-install)
- [Tests](#tests)
- [Test in the game on one PC](#test-in-the-game-on-one-pc)
- [Package a release by hand](#package-a-release-by-hand)
- [Repository layout](#repository-layout)

## What builds where

| Part | Windows | Linux |
|---|---|---|
| `proto/`, `server/`, `bot/`, `tools/netbench/` (Rust) | yes | yes |
| `cli/` (`vimp.exe`: launcher window, CLI, updater) | yes | no |
| `client/` (`vimp.asi`, C++ with MSVC) | yes | no |

So a server, protocol or bot change can be built and tested on Linux; anything touching the client or the launcher
needs Windows, and anything that changes what players see needs a run in the game.

## What you need

- Rust (cargo) and Visual Studio 2022 Build Tools with CMake (MSVC).
- ViceHook from the `larp-support` branch of [ACDevkit/vicehook](https://github.com/ACDevkit/vicehook) (MIT).
  The pinned [overlay fix](https://github.com/ACDevkit/vicehook/commit/ca2620d665cec897908921f0de695bd77e7951a2) creates the overlay without a window owner, so painting it does not couple its input queue to the game thread. The VI:MP patch for background drawing still applies.
  `tools\fetch-vicehook.ps1` gets it the way a release does (the commit `release.yml` pins, with
  `third_party\vicehook-patches` applied) and builds it in `vicehook` beside this repo (or `-Dest <folder>`).
  Reusing a checkout verifies both the Git revision and patch state. If a patch conflicts with local changes,
  the build stops without resetting or replacing that checkout.
- libopus for the voice chat: `tools\fetch-opus.ps1`.
- The example server, a submodule (`server-data`, from [VI-MP/server-data](https://github.com/VI-MP/server-data)):
  clone with `--recurse-submodules`, or run `git submodule update --init` once. The server's tests and
  `tools\package-release.ps1` read it.
- Only for client JavaScript (`-DVIMP_JS=ON`, as the release builds it): V8, with `tools\fetch-v8.ps1`
  ([JAVASCRIPT.md](JAVASCRIPT.md)).
- Only for C# (`-DVIMP_CSHARP=ON`, as the release builds it): the .NET 10 SDK. `tools\build.cmd` then builds the
  server's C# host into `target\release\cs`, and a client built with C# gets its API in a `cs` folder
  ([CSHARP.md](CSHARP.md)).
- The Linux server archive of a release (`VI-MP-server-v<version>-linux-<arch>.tar.gz`), on Linux:
  `cargo build --release --locked -p vimp-server`, the C# host with
  `dotnet build dotnet/CitizenFX.Core.Server -c Release -o build/cs`, then
  `bash tools/package-server.sh <version> x64 target/release/vimp-server build/cs dist`. The release workflow does
  that on Ubuntu 22.04, so the binary needs glibc 2.35 or newer.
- For a release: Node.js and the .NET runtime, with `tools\fetch-node.ps1` and `tools\fetch-dotnet.ps1`. They and
  V8 go into the release's runtimes zip (`VI-MP-runtimes-v<version>-x64.zip`), apart from the main zip, so updates
  stay small; whoever turns JavaScript or C# on extracts it once into the VI:MP folder.

## Build and install

```
powershell -ExecutionPolicy Bypass -File tools\fetch-vicehook.ps1 -Dest C:\vicehook
powershell -ExecutionPolicy Bypass -File tools\fetch-opus.ps1
tools\build.cmd C:\vicehook
tools\install.cmd C:\larp C:\vicehook
```

```text
  tools\build.cmd <ViceHook folder>
     |
     +-- cargo build --release ........ target\release\vimp.exe, vimp-server.exe, vimp-bot.exe
     +-- cargo test --release
     +-- cmake client\ (x64) .......... build\client\Release\vimp.asi
```

`install.cmd` copies `ViceHook.dll`, `vimp.asi` and `vimp.ini` into `<larp>\mods\`. To take VI:MP out, delete those
three files. A `vimp.exe` built from the repo does the same by itself when its window opens
(`target\release\vimp.exe`: double click, or `vimp window` from a terminal).

## Tests

```
git submodule update --init
cargo test --release
```

- **The submodule comes first.** The server's script tests read the example server in `server-data/`; without it
  they fail with missing files, not with a clear message.
- `bot/tests/lanes_observed.rs` plays every `--synctest` lane against the server in memory and judges what another
  player receives; `vimp-bot --synctest --check` does it over real sockets (docs/SYNC-TEST-CHECKLIST.md).
- On Linux, test the crates that build there: `cargo test --release -p vimp-proto -p vimp-server -p vimp-bot -p vimp-ps5-bridge`.
- The PS5 bridge as a PS5 payload (an ELF), on Linux with the PS5 payload SDK: `ps5/payload/build.sh` ([PS5.md](PS5.md)).
- The wire format exists twice, in `proto/` (Rust) and `client/wire.h` (C++). A change to one needs the other, and
  both have tests (`cargo test -p vimp-proto`, and `wire_test`, below).
- **The client's tests that need no game** (how a copy walks, follows, crouches, aims, takes hits...):
  `tools/test-client.sh` builds every `client/*_test.cpp` that does not need Windows with g++ and runs them, a new
  one too, without adding it anywhere. With `--server target/release/vimp-server` it also runs `wire_test`: the
  client's protocol code against that server, with 30 % of the datagrams lost each way.
- A pull request runs `.github/workflows/test.yml`: the Linux tests above, `tools/test-client.sh` with the server,
  and the launcher's tests on Windows
  (`cargo test -p vimp`, how it finds each layer). The release workflow runs `cargo test` on Windows before it
  publishes. Nothing runs the game: say in the pull request what you tested there. The same tests run on each push to
  `develop`, and only those runs save the CI caches (Rust's built dependencies, the ViceHook SDK): a pull request
  reads them from `develop` but never writes its own.
- For changes to the client or its script runtimes, the Windows CI job builds JavaScript and C# support and runs
  portable client tests. It checks all changes in a push or pull request and builds the client and `scripts_test`
  sequentially, since both build the same C# client project after linking.
- **A game layer (larp, VODKA, VIctory...) is tested in three places**, one row per build in each: how the launcher
  finds it (`cli/src/runtime.rs`, `finds_each_layout` and `names_each_build`), where the client places its files
  (`client/integrity_test.cpp`) and what the server makes of its report (`server/src/integrity.rs`, `BUILDS`). A
  new build gets a row in each.
- **Starting each build** is tested too: `cli/tests/ports.rs` lays out a folder as each build's, with a small
  program in the place of its own, and runs `vimp play` against it: the build is found and named, the client goes
  where it loads mods from, its program runs with the game and the server, and the client comes out afterwards.
  `tools\test-ports.ps1 <folder>...` does the same with the builds installed on a PC, and closes each game as
  soon as the client is loaded in it.
- Launcher translations: `node tools/i18n-check.mjs` ([TRANSLATING.md](TRANSLATING.md)).
- [Game frame capture](CLIENT-API.md#game-frame-capture) on Windows: build the CMake targets `shot_test`,
  `frame_capture_test` and `scripts_test` in Release. Run `shot_test.exe` for pixels and sizing,
  `frame_capture_test.exe` for Direct3D 12 readback and JPEG decoding on WARP (the software adapter), and
  `scripts_test.exe --draw-test` for callback routing and resource restarts. `node client/js_screenshot_test.mjs`
  tests JS references with a simulated host. In the game, compare captures before and after opening a page,
  check a resize and a resource restart during a burst, and watch frame times and memory over repeated shots.
  Software adapter timings do not predict performance on the player's GPU.
- Live game view: `node --test cli/tests/game_view.mjs cli/tests/game_view_rtc.mjs` exercises the browser
  API with fake frames, including callback errors, signalling cancellation and WebRTC recovery.
  On a Windows desktop with Direct3D 12 and WebView2, build `vimp.exe` and run the following from the repo root.
  The integration test draws changing colours into an off-screen swap chain, takes JPEG screenshots before
  opening a page and while the live feed runs, checks the WebGL pixels before
  and after a resize, checks that a slow source delivers more than one picture every two presents, verifies
  the first frame after reopening the view, digital zoom and changing video decoded by a local WebRTC peer,
  checks track shutdown, then opens a raw texture. The CfxLua test exercises the example's real client and
  server handlers with controlled event delivery, including cancellation, viewer changes and relay checks.
  Run from the repository root. These tests need no game or external service.

  ```
  cargo build --release -p vimp
  cmake --build build\client --config Release --target shot_test game_view_calls_test game_view_test
  build\client\Release\shot_test.exe
  build\client\Release\game_view_calls_test.exe
  build\client\Release\game_view_test.exe target\release\vimp.exe
  ```

  See [Live game view](NUI.md#live-game-view-in-a-resource-page) for the in-game check.
- Network changes are measured with `tools/netbench` ([NETBENCH.md](NETBENCH.md)).

## Test in the game on one PC

```
tools\test-bots.cmd
```

starts `vimp-server` on 127.0.0.1:7788 and three bots that wait for you, then walk in circles a few metres from where
you stand. Start the game; the badge in the corner turns green and the player list (F3) shows them once they are
there. `<larp>\mods\vimp.log` says what the client did; the server window prints joins, leaves and traffic.

The client writes a trace of what it does ([TRACE.md](TRACE.md)); [SYNC-TEST-CHECKLIST.md](SYNC-TEST-CHECKLIST.md)
lists what to check in the game for each sync feature.

## Package a release by hand

Releases are built by `.github/workflows/release.yml` when the version changes on `develop` or `main`
([UPDATES.md](UPDATES.md)); contributors never need to do this. The same zip can be built by hand, and lands in
`dist\`:

```
git submodule update --init
powershell -ExecutionPolicy Bypass -File tools\fetch-node.ps1
powershell -ExecutionPolicy Bypass -File tools\fetch-dotnet.ps1
powershell -ExecutionPolicy Bypass -File tools\package-release.ps1 -Version <version> -ViceHook <ViceHook folder>
```

The installer is built from that folder with Inno Setup ([INSTALLER.md](INSTALLER.md)).

## Repository layout

```text
VI-MP/
|-- client/         vimp.asi, the in-game client (C++, a ViceHook plugin), vimp.ini.example
|-- server/         vimp-server, the dedicated server (Rust; Lua resources through mlua)
|-- proto/          the wire protocol both sides share
|-- cli/            vimp.exe: the launcher window and the `vimp` command line
|-- launcher/       the launcher's page (HTML, CSS, JS)
|-- bot/            vimp-bot, test players
|-- ps5/            vimp-ps5-bridge, a jailbroken PS5's player in a server (docs/PS5.md)
|-- packaging/      what the release zip adds: server.cfg.example, README-RELEASE.txt
|-- examples/       other ways to run the server (Pterodactyl)
|-- tools/          build, install, fetch ViceHook, libopus and V8, package a release, test scripts
|-- server-data/    the example server and its default resources (submodule: VI-MP/server-data)
|-- testdata/       test configs and recordings
|-- docs/           hosting, protocol, resources, FiveM compatibility, UI, voice, security, updates, releases
|-- design/         identity sources and screenshots
|-- assets/fonts/   Barlow, Barlow Condensed, Mr Dafoe
`-- third_party/    CfxLua, mlua-sys, ViceHook patches, licences
```

The website, the public server list and the resource hub are separate repositories:
[VI-MP/web](https://github.com/VI-MP/web), [VI-MP/masterlist](https://github.com/VI-MP/masterlist) and
[VI-MP/resources](https://github.com/VI-MP/resources).
