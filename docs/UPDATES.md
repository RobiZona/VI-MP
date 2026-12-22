# Updates and release channels

`vimp.exe` updates itself from this repo's GitHub releases (`cli/src/update.rs`). There are two channels:

| Channel | Built from | GitHub release | Tag | Who gets it |
|---|---|---|---|---|
| Stable (default) | `main` | a normal release ("Set as the latest release") | `v0.2.3` | everyone |
| Beta | `develop` | a **pre-release** ("Set as a pre-release") | `v0.2.3-beta.1`, `-beta.2`... | testers who pick Beta |

- Stable asks for `/releases/latest`, which GitHub never points at a pre-release or a draft.
- Beta asks for the last 30 releases (`/releases`) and takes the newest version of all, pre-releases
  included. When the stable `v0.2.3` comes out it is newer than every `v0.2.3-beta.N`, so testers land
  on it too.
- Versions compare as semver: `0.2.3-beta.1 < 0.2.3-beta.2 < 0.2.3-rc.1 < 0.2.3 < 0.2.4-beta.1`.
- Updates never go backwards: a tester on `0.2.3-beta.2` who goes back to Stable stays there until a stable
  version newer than that comes out (`0.2.3`). Picking a version (below) is what goes back.

Testers pick the channel in Settings > Updates > Channel, or with `vimp config update_channel beta`
(`stable` to go back). `vimp update --beta` / `--stable` uses a channel for one run.

Settings > Updates shows the last successful release check for the selected channel and, if checks are currently
failing, when the first failure in that series occurred. Any successful check clears that channel's failure streak.
The launcher and `vimp update` share two small local files alongside `config.ini` (`update-health-stable.txt` and
`update-health-beta.txt`), with timestamps only. A successful check means GitHub returned a usable release listing,
not that a download or installation succeeded. The history is not sent anywhere, does not make any additional
network requests, and cannot block Play, updates, or version selection.

## Picking a version (Stable, Staging, or one release)

To play on a server that runs another version, or to leave a beta for Stable at once, a player picks the
version to play: Settings > Updates > Version to play (the version in the footer opens it), "Play vX.Y.Z"
in the details of a server that runs another version, or `vimp update --to stable|staging|X.Y.Z`
(`vimp update --list` shows them). The pick is installed like an update (same SHA-256 checks), older than
this one or not, and VI:MP restarts on it.

- **Stable** / **Staging** (beta): the newest release of that channel. `update_channel` becomes `stable`
  or `beta`, so it keeps following that channel.
- **One version**: `update_pin=X.Y.Z` in config.ini, and nothing updates it away (the window says a newer
  one is out, status `pinned`). Because an older vimp.exe knows no pin, `auto_update=auto` becomes
  `notify` meanwhile (the old mode waits in `update_pin_mode`). The footer then reads "Pinned ·
  vX.Y.Z is out · Resume updates": Resume updates (also in Settings > Updates) takes the pin away, gives
  the mode back and checks again, so with auto the newest of the channel installs. Picking Stable or
  Staging again does the same; so does any other way of leaving that version (a pin that is not the
  running version is dropped when the window or `vimp update` starts, and only then: the window that
  installs the pick still runs as the version it was until it restarts, and must not take the new pin
  away).
- **The server's version**: `vimp play` reads the oldest game a server lets in (`minClient` in its `/info.json`,
  from `vimp_min_client_version`) and stops before the game opens when this one is older. With `--match-version` it
  installs the server's version and joins: by its channel when it is the newest there, else pinned. A server that
  says no `minClient` (`off`, or older than this) is joined as always.
- Releases older than 0.2.2 (`OLDEST_PICK` in `cli/src/update.rs`) cannot be picked: they have no updater,
  so VI:MP could not come back from them.
- The game's client (vimp.asi, ViceHook.dll in the layer's mods) follows on the next Connect, as after any
  update: a file that differs from the one beside vimp.exe is replaced, older or newer.

## Branches

```
feature branches ──> develop ──(beta pre-release v0.2.3-beta.N)──> testers
                        │
                        └──(merge when it is good)──> main ──(release v0.2.3)──> everyone
```

1. Features go into `develop`.
2. To hand testers a build: set `version` in `cli/Cargo.toml` (and `server`, `bot`) to `0.2.3-beta.1` (the
   next stable number with `-beta.N`; it is what the updater compares) and run `cargo update -w` so
   `Cargo.lock` follows, commit and push `develop`.
3. Fixes for testers: `-beta.2`, `-beta.3`... the same way.
4. When it is good: merge `develop` into `main`, set `version` to `0.2.3`, commit and push `main`.
   Stable and Beta both get it.

A push to `main` or `develop` that changes `version` in `cli/Cargo.toml` to one with no tag yet (or that changes
`release.yml` while the version has no tag, to retry one that did not come out, or
pushing a tag `v<version>` by hand) runs `.github/workflows/release.yml` on GitHub: it builds everything on Windows
(`vimp.exe`, `vimp-server.exe`, `vimp-bot.exe`, `vimp.asi`, and ViceHook from `ACDevkit/vicehook` at a
pinned commit with `third_party/vicehook-patches` applied), runs the Rust tests, packs the zip with
`tools/package-release.ps1`, makes the tag `v<version>` on that commit and publishes the release with
the zip attached. A job of its own builds `vimp-server` on Linux (x64 and arm64, on Ubuntu 22.04) and packs it with
`tools/package-server.sh`; the release carries those archives too ([below](#what-a-release-needs)). A tag with a `-` suffix
becomes a pre-release; one without becomes a normal release marked latest. The tag must match
`version` in `cli/Cargo.toml`. Release notes come from `docs/releases/<tag>.md` if that file exists
(write it before tagging), otherwise GitHub writes them from the commits; the SHA-256 list is added
at the end. To change the ViceHook commit, edit `VICEHOOK_COMMIT` in the workflow.

The same zip can be built by hand: `tools\build.cmd <ViceHook folder>`, then
`tools\package-release.ps1 -Version 0.2.3 -ViceHook <ViceHook folder>` (the zip lands in `dist\`).

## What a release needs

- One asset named `*-windows-x64.zip`, with `vimp.exe` at its root or inside one folder (as
  `VI-MP-v0.2.3-windows-x64/`), and `SHA256SUMS.txt` beside it (the workflow uploads both).
- On exact `-beta.N` releases, an experimental `VI-MP-Launcher-v<version>-macos-universal-preview.zip`
  may be added a few minutes after the release, with its SHA-256 in the notes (GitHub may have no Mac free: the beta
  comes out without it, and re-running the failed job adds it). It bundles the own-source NUI helpers, is ad-hoc signed and not notarized.
  Apple silicon gets experimental Play with a separate compatible VODKA and Windows client; Intel is browse-only.
  It never matches the Windows updater suffix and does not replace the Windows asset. Stable is unchanged.
- The installer `VI-MP-Setup-v<version>-windows-x64.exe` (docs/INSTALLER.md) is for new players
  (vimp.app/download hands it out). The updater never takes it: it does not end in `.zip`.
- The server alone, for people who host without the launcher ([HOSTING.md](HOSTING.md#1-start-a-server)):
  `VI-MP-server-v<version>-win64.zip`, `VI-MP-server-v<version>-linux-x64.tar.gz` and
  `VI-MP-server-v<version>-linux-arm64.tar.gz`, each with its line in `SHA256SUMS.txt`. No updater takes them: the
  Windows one does not end in `-windows-x64.zip`, which is the asset the updater looks for first (and the release
  always has it, so its fallback to any `.zip` is never used). Keep it that way when naming a new asset.
- Before installing, `vimp.exe` checks the zip's SHA-256 (worked out in `cli/src/update.rs`, no other program)
  against GitHub's digest of the asset and the zip's line in `SHA256SUMS.txt`. Both must agree when both are
  there; a release with neither is refused, and so is a file that does not match (it is deleted).
- Only HTTPS addresses under `https://github.com/VI-MP/VI-MP/releases/download/` are downloaded (GitHub's
  redirect to its download host must be HTTPS too), except in a test with `VIMP_UPDATE_URL` (below). Versions
  before the move asked `github.com/bcortezf/VI-MP`, the repo's old name, which GitHub redirects to the new one; it
  stays trusted, as does `github.com/VI-MP/vimp/...` (a name it was to take), so no version stops updating. Since
  0.2.9-beta.5 the organization's names are trusted, and since the release after 0.3.0 the updater asks
  `VI-MP/VI-MP` itself.
- Updates replace the files beside `vimp.exe`. Never replaced: `config.ini`, `vimp.ini`, and any file
  already in the `server` folder (`server.cfg`, resources).
- A `vimp.exe` built in the repo (`target\release`) does not update itself.

## Testing an update without GitHub

`VIMP_UPDATE_URL` replaces the API address and `VIMP_FAKE_VERSION` the version vimp.exe believes it is:

```
set VIMP_UPDATE_URL=file:///C:/test/fake-api.json
set VIMP_FAKE_VERSION=0.2.0
vimp update
```

`fake-api.json` is one release object, or a list of them for Beta, with `tag_name`, `prerelease`, and an
asset with `name`, `size`, `digest` (`sha256:...`) and a `browser_download_url` (`file:///...` works, and so does
any host: only while `VIMP_UPDATE_URL` is set). It may also list a `SHA256SUMS.txt` asset. Without a SHA-256 the
update is refused, in a test too.
