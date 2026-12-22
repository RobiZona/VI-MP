---
name: vimp-build-test
description: >-
  Build and run Rust workspace tests, compile the C++ client (vimp.asi), and run C++ unit tests
  for VI:MP on Windows. Use when verifying changes across proto, server, bot, cli, netbench, or client.
---

# VI:MP Build & Test

## Rust Workspace

First make sure the `server-data` submodule is there (the server's script tests read it): `git submodule update --init`.

Run the fast core suite (proto, server unit + integration/soak, netbench, bot):

```powershell
cargo test -p vimp-proto -p vimp-server -p vimp-netbench -p vimp-bot
```

Run the full workspace in release mode (as CI / `AGENTS.md` recommends):

```powershell
cargo test --release --workspace
```

## Client tests without Windows

`tools/test-client.sh` builds and runs every `client/*_test.cpp` that needs neither Windows nor the game, a few at a
time (give it names to run only those). `--server target/release/vimp-server` adds `wire_test`, the client's protocol
against a live server. A pull request runs both.

## C++ Client (`vimp.asi`) and Unit Tests

The CMake build tree lives at `build\client` (configured against `C:\Projects\vicehook` and Opus).

Compile `vimp.asi` and key C++ tests:

```powershell
cmake --build build\client --config Release --target vimp wire_test interp_test jitter_test
```

Run standalone C++ unit tests:

```powershell
.\build\client\Release\interp_test.exe
.\build\client\Release\jitter_test.exe
```

Note: `wire_test.exe` runs local unit checks (latent, vehstate, spin) and then attempts to connect to a live `vimp-server` on `127.0.0.1:7799`. Start `vimp-server` on port `7799` if testing the live socket checks.

## Verification Checklist

1. Zero Rust test failures across `vimp-proto`, `vimp-server`, `vimp-netbench`, and `vimp-bot`.
2. `build\client\Release\vimp.asi` builds and links cleanly with zero errors.
3. `interp_test.exe` and `jitter_test.exe` exit with code `0`.
