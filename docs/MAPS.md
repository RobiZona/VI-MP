# Maps and streamed files

A server can change the world in two ways, and a resource can use either or both:

1. **Map files**: props placed from a file, as a ymap is in FiveM. Each player's game makes the props near them and
   removes them as they move away. The props are the game's own models (or streamed ones, below).
2. **Streamed files**: the resource's `stream/` folder, as in FiveM. New models, textures and archetypes
   (`.zdr`, `.zft`, `.ztd`, `.ztyp`...) that the game loads as if they were in its own archives. They also replace a
   file of the game with the same name.

Both are on for every server and every player: a server that has no `map` entry and no `stream/` folder changes
nothing.

## A GTA6 Mapper export, step by step

GTA6 Mapper's **Export** writes a folder like this:

```
Mapping - Export - custom props/
  manifest.json        what the export holds (game build, each file's SHA-256)
  mapping.rmp          the placements (MAPLOADER_WORLD 3)
  placements.json      the same placements, for other tools
  placements.txt
  stream/
    am_chairs.ztyp     archetypes (here they replace the game's files of the same name)
    am_electronics.ztyp
    addon/
      mapper_ced54e56a43267ec6015c6edf5a3.zdr   models of its own (P lines name them)
```

To put it on a server, make a resource of it:

1. Make a folder in the server's `resources`, for example `resources/my_map`.
2. Copy `mapping.rmp` into `my_map/maps/` and the whole `stream/` folder into `my_map/` (subfolders such as
   `addon/` can stay). `manifest.json`, `placements.json` and `placements.txt` are not needed.
3. Write `my_map/fxmanifest.lua`:

   ```lua
   fx_version 'cerulean'
   game 'gta6'

   map 'maps/mapping.rmp'
   ```

4. Add `ensure my_map` to `server.cfg` and start (or restart) the server. Its log says
   `stream: N files (... MB) from the started resources`.
5. Join from the launcher: it downloads the streamed files before the game opens. In the game the props are made
   as you come near them.

What to look for in the logs:

| Log | Line | Means |
|---|---|---|
| Server | `stream: 4 files (1.5 MB) from the started resources` | the `stream/` folder was found |
| `vimp_stream.log` (in `%LOCALAPPDATA%\ViMP\cache\stream`) | `hooked strPackfileManager::RegisterStreamingFile` | the game took the hook |
| `vimp_stream.log` | `bound ...ztyp` and `intercepted_at_mount` | a file that replaces one of the game's |
| `vimp_stream.log` | `registered add-on` | a new file (a model of its own) |
| `vimp_stream.log` | `sync: X bound, Y added, ... 0 failed` | the summary: nothing failed |
| The client's log (`mods\vimp-<name>.log`) | `maps: my_map/maps/mapping.rmp: 6 props, 0 hides` | the map was read |
| The client's log | `maps: 1 maps, 6 props, 4 made now; ... N refused` | props made; a refused one is asked for again later |

Tested in game (December 2026): an export of 4 props of the game and 2 of its own models. The 4 props of the game
appear and all 4 streamed files load (0 failed). The 2 props of its own models (`P` lines named `mapper_...`) are
still refused by the game: the model loads but the prop is not made yet. That is being worked on.

## Map files

```lua
-- fxmanifest.lua
fx_version 'cerulean'
game 'gta6'

map 'maps/plaza.rmp'
-- or several: maps { 'maps/plaza.rmp', 'maps/road.xml' }
```

The server sends the map files with the resource's other client files. When the resource starts, every client reads
them; when it stops, its props go. Two formats are read (`client/mapper.h`):

- **GTA6 Mapper's export** (`.rmp`, first line `MAPLOADER_WORLD 1` to `3`): `A` and `P` lines add a prop, `H` hides
  one of the game's own objects, `R` hides one and puts another in its place. Vehicles in the file are left out.
- **IMZ Map Editor's XML** (`<IMZMap>`, saved by its in-game editor): `<Item kind="prop" .../>` and `<Hide .../>`.
  Vehicles and people are left out.

Angles in both are degrees. A model is the game's 64-bit key, or a name (turned into its key by the client).

How the client places them:

| | |
|---|---|
| A prop is made | within 150 m, nearest first, 4 a frame at most |
| A prop is removed | past 200 m, or when its resource stops |
| Props at once | 400, every map together; a near prop takes the place of one at least 10 m further away |
| An object of the game is hidden | within 80 m (restored past 130 m), 64 at once |
| A model the game refuses | asked again after 600 frames |

A prop of a map is local to each game: it is not synced, but every player has the same file, so everyone sees the
same props. The client's log says what it loaded (`maps: <resource>/<file>: N props, N hides`) and, once a minute
while props change, how many it has made.

### Check an authored RMP before installing the resource

The offline inspector uses the same placement parser as the VI:MP client. It shows line numbers
for rejected records, retained prop/hide counts, ignored vehicles and XY/Z bounds. This checks a local
**placement text file** and its map budget, not the contents of `stream/`, the resource wrapper,
whether a game model exists, or whether GTA will mount and spawn it.

```sh
# Linux / macOS, from the VI:MP checkout (a C++17 compiler is sufficient).
c++ -std=c++17 tools/map_preview.cpp -o vimp-map-preview
./vimp-map-preview --json my_map/maps/plaza.rmp
./vimp-map-preview --svg my_map/maps/plaza.rmp > plaza.svg
```

On Windows use the Visual Studio Developer Command Prompt: `cl /std:c++17 /EHsc /utf-8
tools\map_preview.cpp /Fe:vimp-map-preview.exe`, or build `map_preview` in the existing client CMake
project. Open the generated SVG in a browser; it is an offline top-down marker plan, with teal props
and amber hide markers, not a 3D render of game assets. The CLI exits 0 for a readable valid RMP, 1 for
a malformed or over-budget map, and 2 for an invalid invocation or a file it could not open/read.
For an invalid map, JSON can still report the parsable part; SVG is refused to avoid previewing an
incomplete placement plan by mistake. Use `vimp-server check --json` separately for the resource
manifest and files, then verify mounting and spawning on a test server.

### Props from scripts

`CreateObject(model, x, y, z, isNetwork, netMissionEntity, dynamic)` and `CreateObjectNoOffset` with the same
arguments, from a client script's thread: they wait while the game makes the prop, as `CreateVehicle` does, and
return its handle (`0` if the game would not make it). `model` is a 64-bit key, or a name such as
`'prop_bench_01a'`; `GetModelKey(name)` gives the key of a name. The prop is frozen unless `dynamic` is true.
`DeleteObject(obj)` removes it.

With `isNetwork` true the other players near it (the server's `vimp_range`) see the prop too, also those who come
later: solid, where it is, and moving when it moves. Make it in one player's game only, as in FiveM: a script that
makes the same shared prop in every game puts as many there as there are players. It goes when it is deleted, or when
that player leaves. Up to 64 a player. Attached with `AttachEntityToEntity` to a player, a person or a vehicle the
others see (a phone in the hand, a box on a pickup), it is attached there in their games too, the same way, but not
solid; attached to anything else only its own game shows it. Without `isNetwork`, or when the server or the other player's game is older, the prop is in this game only.

## Streamed files

Put the files in the resource's `stream/` folder (subfolders are fine; each file's name is what the game sees, so
two resources cannot stream a file of the same name). A file named as extraction tools name it for no platform
(`bench.#dr`, `props.#typ`) goes out under the game's name (`bench.zdr`, `props.ztyp`).

What is taken is every file type GTA VI has a store for, by the extension its own tables give (`proto/src/streamfile.rs`):

| | Extensions |
|---|---|
| Models and their parts | `zdr` drawable, `zft` fragment, `zdd` drawable dictionary, `ztd` texture dictionary, `zbn` collision, `zbdr` `zbdd` `zbft` `zvert` `zcd` `zfid` `ztsl` |
| Archetypes, placements, map data | `ztyp` archetypes, `zmap` placements, `znv` `zcov` `zsp` `zsm` `zhdat` `zmsk` `zpt` `zkit` `zcg` `zcgc` `zcps` |
| Metadata | `zmt` `zdatb` `zldbmt` `zfc` `zlfc` |
| Animation and movement | `zad` `zas` `zasd` `zascd` `zpm` `zpmd` `zmmd` `zrd` `zjd` `zfd` `zsmam` `mrf` |
| Interface movies | `gfx` |

Left out, and said in the server's log: game scripts (`zscript`; a server's scripts are its resources), nested
archives (`.rpf`), the extensions the game names but cannot load (`zpl`, `znd`, `zsc`...), and anything else. Tested in
game so far: a `ztd` (taken as a texture dictionary). The other types go the same way through the game's own
registration, but each still needs a real file tried in game; a streamed `zmap` in particular may need more than
being registered before the game shows it. Loose data files the game reads by path (`handling.meta`, `dlclist.xml`:
FiveM's `data_file`) are not streamed yet.

Nothing turns streaming on: a started resource with a `stream/` folder streams. The limits can be set in `server.cfg`:

```
set vimp_stream_max_file_mb 64      # default
set vimp_stream_max_total_mb 2048   # default
ensure my_map
```

New models are only read while the game starts, so the files go before it opens:

1. The server lists the files of its started resources at `/vimp/stream.json` (TCP, the game's port) and serves
   each by its SHA-256 at `/vimp/stream/<sha256>`. Files that are not models (`.md`, `.txt`, `.ini`) are left out.
2. The launcher downloads what it does not have into `%LOCALAPPDATA%\ViMP\cache\stream`, checks every hash, lays out
   the server's set flat (one folder, each file under its own name), and starts the game with `VIMP_STREAM_DIR` (that set) and `VIMP_STREAM_REV` (its revision).
3. `vimp_stream.dll`, which the launcher puts in the game layer's `mods` folder, hooks the game's streaming file
   registration (game build 1.0.2.1 only; it checks the code before it changes it) and adds the files. Its log is
   `vimp_stream.log` in the cache folder.
4. The game tells the server which revision it has (`HELLO_STREAM`). A game without the server's revision is
   refused with a message to join again from the launcher: its world would be missing the server's models. So is a
   game whose `vimp_stream.dll` could not hook (another game build, or a game layer that loads no DLL from `mods`).

The launcher refuses to join, saying why, when the list holds a file it will not take (a type it does not know, a
name that is not allowed, two files of one name): it never starts a game with part of a server's files.

### Changing them while players are in

Starting, stopping or restarting a resource with a `stream/` folder (`ensure`, `start`, `restart`, after `refresh` for
a new one) changes the revision, and the players already in get it without leaving (`STREAM_CHANGED`, docs/PROTOCOL.md):

1. The server tells every game that can take it the new revision.
2. The game asks its launcher to download what is new (`vimp stream-fetch`, into the same cache as before a join),
   keeping the folders it already reads from.
3. Files of a name the game did not have go in at once, as the ones found late at start do: new models (`zdr`,
   `zft`...) are registered as add-ons and the map's props that use them are made at their next try. A file that
   replaces one of the game's goes in while the game has not loaded that asset yet (an area far away).
4. A file the game already has under the same name with other bytes, and a file the server no longer streams,
   cannot be swapped under the running game: the chat says which, and they are taken at the next join.
5. The game tells the server the revision it took. A game already in is never put out for its streamed files; one
   that joins with an older revision still is, with a message to join from the launcher.

An archetype file (`ztyp`) of a new name is registered the same way, but the game reads most archetypes while it
starts: if its models do not appear, join again. Older games, and games that started without streamed files (no hook
in the game), are told nothing and get the new files at their next join.

The streaming layer is VISE's vise-vfs (MIT, https://github.com/letilav0/VISE), in `client/third_party/vise_vfs`.
OpenVI (https://github.com/TheoBIET/OpenVI) reads the game's RPF9 archives and helps find the names and files to
work from; files exported or made with any tool can go in `stream/`.
