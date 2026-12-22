//! `vimp`: everything around the game for VI:MP, from a terminal or from a launcher.
//!
//! - `vimp servers`: the saved servers, each asked who it is (INFO), with players and ping.
//! - `vimp install` / `remove` / `status`: the client (ViceHook.dll, vimp.asi, vimp.ini) in the game layer's mods
//!   folder. The layer is larp (or a fork of it), VIctory (Raptor...) or Darner, found in the folder config `larp`
//!   names, or a custom command (runtime.rs).
//! - `vimp play [server]`: installs (for good, or only while the game runs when another mod is in the way:
//!   modguard.rs), then starts the layer with the server,
//!   name and mode (freeroam by default) for the client. Graphics and controls stay the layer's own (its menu and
//!   settings.ini; a launcher's LARP_* variables are kept); intro movies are always skipped (-skipToIIS); `vimp` adds
//!   only the multiplayer part.
//! - `vimp host` / `bots`: vimp-server and vimp-bot, beside vimp.exe.
//! - `vimp update`: the latest release from GitHub, put beside vimp.exe (update.rs). The window checks on
//!   opening (config `auto_update`: auto, notify or off; `update_channel`: stable or beta).
//!
//! Settings are in config.ini (`vimp config` says where). Std only.

#[cfg(windows)]
mod audio;
mod client_digest;
#[cfg_attr(not(windows), allow(dead_code))]
mod diag;
#[cfg_attr(not(windows), allow(dead_code))]
mod discord;
mod gamelink;
mod hostcfg;
#[cfg_attr(not(windows), allow(dead_code))]
mod hub;
mod ini;
mod link;
mod loadscreen;
mod locales;
mod masterlist;
mod modguard;
mod news;
mod rescache;
mod streamcache;
mod runtime;
mod update;
mod update_health;
#[cfg(windows)]
mod nui;
#[cfg(windows)]
mod nui_surface;
#[cfg(windows)]
mod window;

use std::collections::BTreeMap;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use ini::Ini;
use runtime::{Family, Runtime};
use vimp_proto::{info_request, ServerInfo, DEFAULT_PORT, VERSION};

const USAGE: &str = "\
vimp: VI:MP for larp, its forks, VIctory and Darner (GTA VI multiplayer)

  vimp                                   the window: servers on this PC, the network and saved ones
  vimp vimp://connect/<host[:port]>      the window, on that server (how a vimp:// link opens VI:MP)
  vimp servers [--json] [--timeout ms]   saved servers, with name, players and ping
  vimp servers [--public] --tsv          the same (and the public list) as the in-game list (F2) reads it
  vimp servers add <name> <host[:port]>
  vimp servers remove <name>
  vimp info <host[:port]> [--json]       ask one server
  vimp install [--larp DIR]              copy ViceHook.dll, vimp.asi (and vimp.ini once) into the layer's mods,
                                         where they stay until `vimp remove`: the game opened from the layer's
                                         own launcher loads VI:MP offline, and F2 picks a server
  vimp remove  [--larp DIR]              take them out (and put back what `vimp play` set aside)
  vimp status  [--larp DIR] [--json]     is VI:MP installed there, and up to date?
  (--larp DIR: the game layer's folder or program: larp, a larp fork, VIctory or Darner; --runtime
   auto|larp|victory|darner|custom picks one: `vimp config runtime ...`; custom also needs runtime_command,
   with {game} for the game exe, and runtime_mods)
  vimp play [server] [options]           install, then start the game connected. The client stays in the
                                         layer's mods after (offline until F2 picks a server), unless another
                                         mod's files had to be set aside for it: then it comes out again
  vimp host [--lan] [--port 7788] [--name N] [--spawn x,y,z[,h]] [--max 32] [--password P] [--cfg FILE]
                                         run vimp-server here (--cfg: a server.cfg, e.g. the window's Host server one)
  vimp bots [vimp-bot options]           run vimp-bot here (test players)
  vimp config [key [value]]              show or change config.ini ([vimp] section)
  vimp update [--check] [--force] [--beta|--stable]
                                         install the latest release from GitHub over this one (--check: only
                                         say if there is one; --beta: pre-releases too, for this run). The
                                         window checks when it opens: `vimp config auto_update auto|notify|off`
                                         (default auto), `vimp config update_channel stable|beta` (default stable)
  vimp update --to stable|staging|VERSION [--check]
                                         play another version, older ones too (to join a server that runs it):
                                         stable or staging (beta) is the newest of that channel and follows it
                                         from then on; a VERSION (e.g. 0.2.7) stays until you pick stable or
                                         staging again (no automatic updates meanwhile)
  vimp update --list                     the versions that can be picked

play options:
  server               a saved name, host or host:port (default: config server, else 127.0.0.1:7788)
  --larp DIR           the layer's folder (bin\\larp.exe, victory.exe...)  --game EXE   game_scarlett_master.exe
  --runtime F          auto (default), larp, victory, darner or custom
  --name NAME          your name over your head (default: config name, else this PC's name)
  --password P         the server's password, for a locked server
  --match-version      if the server does not let this version in, install the server's (stable or beta) and
                       play with it, as `vimp update --to` does. Without it, play says so and starts nothing
  --after-pid N        wait for that process (the game that asked for this start) to close first
  --known-server       this PC played on the server before per-server keys (the launcher knows): a game with
                       server_keys=1 says its install's key there too, to keep its license (docs/SERVER-KEYS.md)
  --freeroam | --story freeroam (default): the client turns the story off and starts you where the
                       server says; story: your save as it is
  --console x|s        --data DIR --cache DIR   the layer's save and cache folders
  --save               freeroam starting from your save (default in freeroam: a new game, its prologue
                       ended, in a data folder of VI:MP's own, <larp>\\vimp\\<name>\\data or, for VIctory,
                       Darner and a layer built from its source, %LOCALAPPDATA%\\ViMP\\<layer>\\<name>\\data,
                       made once from the layer's data. On native macOS the default outside the runtime is
                       ~/Library/Application Support/ViMP/<layer>/<name>/data unless LOCALAPPDATA is set.
                       Old profiles inside a source workspace are not moved; choose another name or copy
                       the old profile out and use --save --data <copied data folder>.
                       Fresh data starts without saves; settings and profile kept, its saves are cleared on
                       every start; your story is never touched)
  --base-save          freeroam from VI:MP's base save instead of a new game (base-save beside vimp.exe,
                       past the prologue: the pause map opens, but the story's texts, calls and
                       objectives come too). Config `base_save on` (launcher: Settings) does the same
  --new-game           a new game even with config `base_save on` (the default)
  --set KEY=VALUE      any variable for the game (LARP_PERF_OVERLAY=1...)
  --vimp key=value     any client setting of vimp.ini for this start (debug=0, ui_scale=1.25...)
  --log FILE           the layer's output (default: <folder>\\vimp-play-<name>.log; -2, -3... if in use)
  --wait               stay until the game ends (a launcher can then stop it by stopping vimp)
  --no-install         start without copying the client (nor taking it out after)
  --dry-run            print what would start, start nothing
  -- ARGS              more arguments for the layer's `run` (e.g. --stream-budget 4096); a second `--`
                       starts the game's own
Graphics and controls are the layer's own: set them in its menu (larp's F10) or its settings.ini, as when
it starts by itself. VI:MP passes none of its own; what VODKA's launcher or AmericasLauncher / options.ini hands
the game at each start (output resolution, console, frame rate, stream budget, FSR FG version, vsync, tearing) is
passed as it would. --set passes a layer variable. Intro movies are always skipped: larp and its forks get the
game's own -skipToIIS as its first argument (a game that ignores it plays them).
";

fn fail(msg: impl AsRef<str>) -> ExitCode {
    eprintln!("vimp: {}", msg.as_ref());
    ExitCode::from(1)
}

// ---- where things are ---------------------------------------------------------------------------

fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| PathBuf::from("."))
}

/// config.ini: VIMP_CONFIG, else beside vimp.exe if one is there (a portable copy), else %APPDATA%\VI:MP.
fn config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("VIMP_CONFIG") {
        return PathBuf::from(p);
    }
    let beside = exe_dir().join("config.ini");
    if beside.exists() {
        return beside;
    }
    match std::env::var_os("APPDATA") {
        Some(a) => PathBuf::from(a).join("ViMP").join("config.ini"),
        None => beside,
    }
}

/// The player's own resources from resources.vimp.app (kinds page and theme): a `personal` folder beside config.ini.
/// The window's Resources tab installs them here; vimp.asi shows them (VIMP_PERSONAL_DIR).
fn personal_dir() -> PathBuf {
    config_path().parent().map(Path::to_path_buf).unwrap_or_else(exe_dir).join("personal")
}

/// The server the window hosts: server.cfg (and its resources folder) in a `server` folder beside config.ini.
fn host_cfg_path() -> PathBuf {
    config_path().parent().map(Path::to_path_buf).unwrap_or_else(exe_dir).join("server").join("server.cfg")
}

struct Ctx {
    cfg: Ini,
    cfg_path: PathBuf,
}

impl Ctx {
    fn load() -> Ctx {
        let cfg_path = config_path();
        Ctx { cfg: Ini::load(&cfg_path), cfg_path }
    }

    fn get(&self, key: &str) -> Option<String> {
        self.cfg.get("vimp", key)
    }

    fn save(&self) -> Result<(), String> {
        self.cfg.save(&self.cfg_path).map_err(|e| format!("cannot write {}: {e}", self.cfg_path.display()))
    }

    /// The first file that exists: the config's key, then each candidate.
    fn find(&self, key: &str, candidates: &[PathBuf]) -> Option<PathBuf> {
        if let Some(p) = self.get(key) {
            let p = PathBuf::from(p);
            return p.exists().then_some(p);
        }
        candidates.iter().find(|p| p.exists()).cloned()
    }

    /// vimp.asi: beside vimp.exe (a release), or the repo's build (vimp.exe in target\release).
    fn asi(&self) -> Option<PathBuf> {
        let d = exe_dir();
        self.find("asi", &[d.join("vimp.asi"), d.join("mods").join("vimp.asi"), d.join(r"..\..\build\client\Release\vimp.asi")])
    }

    /// vimp_stream.dll (a server's streamed files, client/vimp_stream.cpp): beside vimp.exe, or the repo's build.
    fn stream_dll(&self) -> Option<PathBuf> {
        let d = exe_dir();
        self.find("stream_dll", &[d.join("vimp_stream.dll"), d.join(r"..\..\build\client\Release\vimp_stream.dll")])
    }

    fn vicehook(&self) -> Option<PathBuf> {
        let d = exe_dir();
        self.find(
            "vicehook",
            &[d.join("ViceHook.dll"), d.join("mods").join("ViceHook.dll"), d.join(r"..\..\..\vicehook\build\Release\ViceHook.dll")],
        )
    }

    fn ini_example(&self) -> Option<PathBuf> {
        let d = exe_dir();
        [d.join("vimp.ini.example"), d.join(r"..\..\client\vimp.ini.example")].into_iter().find(|p| p.exists())
    }

    /// ViceHook's loader (xinput1_4.dll), for a layer with no mods loader of its own: in `loader\` beside
    /// vimp.exe (a release), or ViceHook's build.
    fn loader(&self) -> Option<PathBuf> {
        let d = exe_dir();
        self.find(
            "loader",
            &[
                d.join("loader").join("xinput1_4.dll"),
                d.join(r"..\..\..\vicehook\build\Release\xinput1_4.dll"),
                d.join(r"..\..\..\vicehook\build\loader\Release\xinput1_4.dll"),
            ],
        )
    }

    /// The game layer: --larp (a folder or a program), the config's `larp`, else VIMP_LARP; its family from
    /// --runtime, the config's `runtime`, else found in the folder.
    fn runtime(&self, given: Option<String>, family: Option<String>) -> Result<Runtime, String> {
        let want = Family::parse(&family.or_else(|| self.get("runtime")).unwrap_or_default())?;
        let p = given
            .or_else(|| self.get("larp"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("VIMP_LARP").map(PathBuf::from).filter(|p| p.exists()));
        let p = match (p, want) {
            (Some(p), _) => p,
            (None, Some(Family::Custom)) => exe_dir(),
            (None, _) => return Err("no game folder: pass --larp DIR or run `vimp config larp DIR` (larp, VIctory or Darner)".into()),
        };
        Runtime::open(&p, want, self.get("runtime_command"), self.get("runtime_mods"))
    }
}

/// Whether `p` is a game layer's folder or program VI:MP knows (any family).
fn is_layer(p: &Path) -> bool {
    runtime::detect(p, None).is_ok()
}

// ---- install ------------------------------------------------------------------------------------

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

#[derive(PartialEq, Debug)]
enum Copied {
    Same,
    Copied,
    /// It differs, but a running game holds the old one: that one stays.
    InUse,
}

fn copy_if_changed(from: &Path, to: &Path) -> Result<Copied, String> {
    if to.exists() && same_file(from, to) {
        return Ok(Copied::Same);
    }
    match std::fs::copy(from, to) {
        Ok(_) => Ok(Copied::Copied),
        Err(e) if to.exists() && (e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32)) => {
            Ok(Copied::InUse)
        }
        Err(e) => Err(format!("cannot copy {} to {}: {e}", from.display(), to.display())),
    }
}

/// One file of the client and what install() did with it.
#[derive(PartialEq, Debug)]
enum Part {
    /// The one in larp\mods is the same as ours.
    Same,
    /// It was missing or another version: ours is there now.
    Copied,
    /// It is another version, but a running game holds it: the old one stays.
    InUse,
    /// We have none to copy; the one already in larp\mods stays.
    Kept,
}

/// The client files: ViceHook.dll first (vimp.asi needs it), then vimp.asi.
fn client_files(ctx: &Ctx) -> [(&'static str, Option<PathBuf>); 2] {
    [("ViceHook.dll", ctx.vicehook()), ("vimp.asi", ctx.asi())]
}

/// The name of ViceHook's loader, beside the layer's program.
const LOADER: &str = "xinput1_4.dll";

/// Where the loader goes: beside the layer's program (Windows takes that copy of xinput1_4.dll first).
fn loader_path(rt: &Runtime) -> PathBuf {
    rt.exe.parent().map(Path::to_path_buf).unwrap_or_default().join(LOADER)
}

/// Whether `p` is ViceHook's loader (and not some other xinput1_4.dll, such as a layer's own proxy).
/// The loader keeps its strings as UTF-16 (wide Windows paths), so both encodings are checked.
fn is_our_loader(p: &Path) -> bool {
    runtime::file_has(p, "ViceHookLoader") || runtime::file_has(p, "ViceHook.dll")
}

/// The files of the client for this layer: ViceHook.dll and vimp.asi in its mods folder, and ViceHook's loader
/// beside its program when it has no mods loader of its own.
fn client_targets(ctx: &Ctx, rt: &Runtime) -> Vec<(&'static str, Option<PathBuf>, PathBuf)> {
    let mut v: Vec<(&'static str, Option<PathBuf>, PathBuf)> =
        client_files(ctx).into_iter().map(|(name, src)| (name, src, rt.mods.join(name))).collect();
    if rt.loader {
        v.push((LOADER, ctx.loader(), loader_path(rt)));
    } else if let Some(src) = ctx.stream_dll() {
        // A layer whose mods folder loads DLLs as the game starts (larp and its forks): servers' streamed files.
        // Only when there is one to copy: a build without it plays as before, without streamed files.
        v.push((STREAM_DLL, Some(src), rt.mods.join(STREAM_DLL)));
    }
    v
}

/// The DLL that gives the game a server's streamed files (client/vimp_stream.cpp), in the layer's mods.
const STREAM_DLL: &str = "vimp_stream.dll";

/// What the client in the layer's mods looks like, without changing anything: one word per file for people
/// (`ready`, `missing`, `other version`, `not from this release`, `installed`), and whether Connect can fix.
fn client_state(ctx: &Ctx, rt: &Runtime) -> Vec<(&'static str, &'static str, bool)> {
    let release = exe_dir();
    client_targets(ctx, rt)
        .into_iter()
        .map(|(name, src, dst)| {
            let bad_source = |s: &Path| {
                client_digest::tracked_key(name).is_some_and(|key| !client_digest::matches(&release, key, s))
            };
            match (src, dst.is_file()) {
                (Some(s), true) if bad_source(&s) => (name, "not from this release", false),
                (Some(s), true) if same_file(&s, &dst) => (name, "ready", true),
                (Some(_), true) => (name, "other version", true),
                (Some(s), false) if bad_source(&s) => (name, "not from this release", false),
                (Some(_), false) => (name, "missing", true),
                (None, true) => (name, "installed", true),
                (None, false) => (name, "missing", false),
            }
        })
        .collect()
}

fn missing_source(name: &str) -> String {
    match name {
        "ViceHook.dll" => "ViceHook.dll is missing: VI:MP brings it beside vimp.exe (it is in the zip). Put it back \
                           there, or point `vimp config vicehook <file>` at one"
            .into(),
        LOADER => "xinput1_4.dll (ViceHook's loader) is missing: this game layer loads no mods by itself, and VI:MP \
                   brings the loader in loader\\ beside vimp.exe. Put it back there, or point `vimp config loader <file>` \
                   at one (ViceHook's ViceHookLoader target)"
            .into(),
        _ => "vimp.asi is missing: VI:MP brings it beside vimp.exe (it is in the zip). Put it back there, or point \
              `vimp config asi <file>` at one"
            .into(),
    }
}

/// Puts ViceHook.dll and vimp.asi into the layer's mods when they are missing or another version (and vimp.ini
/// once), and ViceHook's loader beside its program if it needs one. With `strict` (before starting the game), a
/// running game that holds an old copy is an error: the new game would load the old one.
fn install_parts(ctx: &Ctx, rt: &Runtime, strict: bool) -> Result<Vec<(&'static str, Part)>, String> {
    // Refuse a foreign loader before copying anything, so a refused install leaves the layer as it was.
    let lp = loader_path(rt);
    if rt.loader && lp.is_file() && !is_our_loader(&lp) {
        return Err(format!(
            "{} is not ViceHook's loader (another mod's?): VI:MP needs its own there to load ViceHook. Move that \
             one away, then connect again",
            lp.display()
        ));
    }
    let mods = rt.mods.clone();
    let release = exe_dir();
    std::fs::create_dir_all(&mods).map_err(|e| format!("cannot make {}: {e}", mods.display()))?;
    let mut parts = Vec::new();
    for (name, src, dst) in client_targets(ctx, rt) {
        let part = match src {
            Some(src) => {
                if let Some(key) = client_digest::tracked_key(name) {
                    client_digest::verify_source(&release, key, &src)?;
                }
                match copy_if_changed(&src, &dst) {
                Ok(Copied::Same) => Part::Same,
                Ok(Copied::Copied) => Part::Copied,
                Ok(Copied::InUse) => Part::InUse,
                Err(_) if !dst.exists() || std::fs::metadata(&dst).is_ok_and(|m| m.permissions().readonly()) => {
                    return Err(format!(
                        "cannot put {name} in {}: Windows refused (a read-only file or a protected folder?). Copy it \
                         there yourself from {}",
                        dst.parent().unwrap_or(&mods).display(),
                        src.display()
                    ))
                }
                Err(e) => return Err(e),
                }
            }
            None if dst.is_file() => Part::Kept,
            None => return Err(missing_source(name)),
        };
        if strict && part == Part::InUse {
            return Err(format!(
                "a game that is still open holds an older {name} in {}: close it, then connect again",
                mods.display()
            ));
        }
        parts.push((name, part));
    }
    let ini = mods.join("vimp.ini");
    if !ini.exists() {
        if let Some(ex) = ctx.ini_example() {
            std::fs::copy(&ex, &ini).map_err(|e| format!("cannot copy vimp.ini: {e}"))?;
        }
    }
    Ok(parts)
}

/// install_parts() as lines for people.
fn install(ctx: &Ctx, rt: &Runtime, strict: bool) -> Result<Vec<String>, String> {
    Ok(install_parts(ctx, rt, strict)?
        .into_iter()
        .map(|(name, part)| match part {
            Part::Same => format!("{name}: up to date"),
            Part::Copied => format!("{name}: installed"),
            Part::InUse => format!("{name}: a running game holds it; the installed one stays"),
            Part::Kept => format!("{name}: none beside vimp.exe; the one in mods stays"),
        })
        .collect())
}

/// Writes where this vimp.exe is into the layer's vimp.ini (`nui_host`): a game opened from the layer's own launcher,
/// not through `vimp play`, finds it there to list servers (F2) and to show resource pages.
fn note_host(rt: &Runtime) {
    let Ok(me) = std::env::current_exe() else { return };
    let path = rt.mods.join("vimp.ini");
    let mut ini = Ini::load(&path);
    let me = me.display().to_string();
    if ini.get("vimp", "nui_host").as_deref() != Some(me.as_str()) {
        ini.set("vimp", "nui_host", &me);
        if let Err(e) = ini.save(&path) {
            println!("  cannot write nui_host to {}: {e}", path.display());
        }
    }
}

// ---- the client only while VI:MP plays (modguard.rs) ----------------------------------------------

/// The manifest of what `vimp play` put in a layer's mods: beside config.ini.
fn mods_guard() -> modguard::Guard {
    modguard::Guard::new(config_path().parent().map(Path::to_path_buf).unwrap_or_else(exe_dir).join("mods-installed.txt"))
}

/// The files `vimp play` puts in for this layer, each with whether what is there now under its name is ours.
/// vimp.asi is always ours; ViceHook's loader is ours when it is ViceHook's (a foreign one is refused before
/// anything); ViceHook.dll is ours when it came with a vimp.asi of an install the manifest does not list (an
/// older VI:MP, or `vimp install`), else it is another mod's and is kept aside until the game ends. Another
/// multiplayer client in the same mods (`modguard::OTHER_CLIENTS`) is kept aside too.
fn client_wants(ctx: &Ctx, rt: &Runtime, guard: &modguard::Guard) -> Vec<modguard::Want> {
    let asi = rt.mods.join("vimp.asi");
    let old_install = asi.is_file() && !guard.records(&asi);
    client_targets(ctx, rt)
        .into_iter()
        .map(|(name, _, dst)| {
            let existing_is_ours = match name {
                "vimp.asi" | STREAM_DLL => true,
                LOADER => is_our_loader(&dst),
                _ => old_install,
            };
            modguard::Want { dst, existing_is_ours }
        })
        // Another multiplayer client in the same mods (AmericasM's americasm.asi): aside until the game ends.
        .chain(modguard::aside_wants(&rt.mods))
        .collect()
}

/// Waits (60 s at most) for the game that asked for this start to close, then for the guard of a game started the old
/// way to take its files out (20 s at most), so the new game neither runs beside it nor loses the files it is given.
fn wait_for_exit(pid: u32) {
    let s = modguard::Session::of(pid);
    let start = Instant::now();
    if modguard::alive(&s) {
        println!("  waiting for the game that asked for this (pid {pid}) to close");
    }
    while modguard::alive(&s) && start.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(250));
    }
    // Its exit is seen before Windows has let go of its files.
    std::thread::sleep(Duration::from_secs(2));
    let start = Instant::now();
    while game_running() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Whether the client stays in the layer's mods after the game (install once): a game opened later from the layer's
/// own launcher then loads VI:MP too, offline until the player picks a server (F2). Not when something of someone
/// else's would have to be set aside for it (another mod's ViceHook.dll, another multiplayer client), nor while a
/// game started the old way still holds the files: then the guard takes them out after the game, as before.
fn stays_installed(ctx: &Ctx, rt: &Runtime, guard: &modguard::Guard) -> bool {
    !guard.in_use(&modguard::alive) && client_wants(ctx, rt, guard).iter().all(|w| w.existing_is_ours || !w.dst.exists())
}

/// Takes out what a VI:MP game that is gone left in (vimp.exe closed early, crashed, the PC restarted...).
fn mods_cleanup() -> Vec<String> {
    match mods_guard().cleanup(&modguard::alive) {
        Ok(r) => r.lines(),
        Err(e) => vec![e],
    }
}

/// Whether a game VI:MP started still runs: someone alive (the guard, or a `vimp play` starting) holds the client.
#[cfg_attr(not(windows), allow(dead_code))]
fn game_running() -> bool {
    mods_guard().in_use(&modguard::alive)
}

/// Ctrl+C or a closed console while `vimp play` holds the client and the guard does not yet: take it out.
#[cfg(windows)]
mod ctrl {
    use super::modguard::{self, Session};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;

    static OWNER: OnceLock<(std::path::PathBuf, Session)> = OnceLock::new();
    static ARMED: AtomicBool = AtomicBool::new(false);

    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }

    unsafe extern "system" fn on_ctrl(_: u32) -> i32 {
        if ARMED.swap(false, Ordering::SeqCst) {
            if let Some((manifest, me)) = OWNER.get() {
                let _ = modguard::Guard::new(manifest.clone()).release(*me, &modguard::alive);
            }
        }
        0 // then Windows' own handling: the process ends
    }

    pub fn arm(manifest: std::path::PathBuf, me: Session) {
        let _ = OWNER.set((manifest, me));
        ARMED.store(true, Ordering::SeqCst);
        // SAFETY: registers a handler that only reads statics set above.
        unsafe {
            SetConsoleCtrlHandler(Some(on_ctrl), 1);
        }
    }

    pub fn disarm() {
        ARMED.store(false, Ordering::SeqCst);
    }
}

/// `vimp mods-guard <pid> <created> <since> [game exe name]`: started detached by `vimp play`. Waits until the
/// layer's process and what it started are gone, then takes the client out unless another VI:MP game still
/// plays. Writes what it did to mods-guard.log beside the manifest.
fn cmd_mods_guard(a: &mut Args) -> ExitCode {
    let num = |s: Option<String>| s.and_then(|v| v.parse::<u64>().ok());
    let (Some(pid), Some(created), Some(since)) = (num(a.next()), num(a.next()), num(a.next())) else {
        return fail("mods-guard: <pid> <created> <since> [game]");
    };
    let game = a.next();
    let guard = mods_guard();
    let me = modguard::Session::this_process();
    let log = |line: String| {
        use std::io::Write;
        let path = guard.manifest.with_file_name("mods-guard.log");
        // Kept short: a new file once it passes 64 KB.
        let fresh = std::fs::metadata(&path).is_ok_and(|m| m.len() > 64 * 1024);
        let f = std::fs::OpenOptions::new().create(true).append(!fresh).write(true).truncate(fresh).open(&path);
        if let Ok(mut f) = f {
            let _ = writeln!(f, "{} [{}] {line}", now_ms() / 1000, me.pid);
        }
    };
    log(format!("following pid {pid}{}", game.as_deref().map(|g| format!(" and {g}")).unwrap_or_default()));
    modguard::wait_for_tree(modguard::Session { pid: pid as u32, created }, game.as_deref(), since);
    log("the game is gone".into());
    // A game that just closed may hold its files for a moment: a few tries.
    let mut r = guard.release(me, &modguard::alive);
    for _ in 0..10 {
        match &r {
            Ok(x) if !x.held.is_empty() => {
                std::thread::sleep(Duration::from_secs(1));
                r = guard.cleanup(&modguard::alive);
            }
            _ => break,
        }
    }
    match r {
        Ok(x) if x.is_empty() => log("nothing to take out (another VI:MP game still plays?)".into()),
        Ok(x) => x.lines().into_iter().for_each(log),
        Err(e) => log(e),
    }
    ExitCode::SUCCESS
}

/// Starts the guard for the game `game` (the layer's process), detached so it outlives this vimp.exe, its
/// console and a launcher that waits on it. Returns its session.
#[cfg(windows)]
fn start_mods_guard(game: modguard::Session, since: u64, game_name: Option<&str>) -> Result<modguard::Session, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = Command::new(me);
    c.arg("mods-guard").arg(game.pid.to_string()).arg(game.created.to_string()).arg(since.to_string());
    if let Some(g) = game_name {
        c.arg(g);
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).current_dir(exe_dir());
    let flags = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
    c.creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB);
    let child = c.spawn().or_else(|_| {
        c.creation_flags(flags);
        c.spawn()
    });
    child.map(|ch| modguard::Session::of(ch.id())).map_err(|e| e.to_string())
}

fn cmd_install(ctx: &Ctx, a: &mut Args) -> ExitCode {
    let rt = match ctx.runtime(a.opt("--larp"), a.opt("--runtime")) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    a.done();
    match install(ctx, &rt, false) {
        Ok(notes) => {
            note_host(&rt);
            println!("VI:MP in {} ({})", rt.mods.display(), rt.label());
            notes.iter().for_each(|n| println!("  {n}"));
            println!("  it stays there: start the game from {}'s own launcher and press F2 to pick a server", rt.label());
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}

fn cmd_remove(ctx: &Ctx, a: &mut Args) -> ExitCode {
    let rt = match ctx.runtime(a.opt("--larp"), a.opt("--runtime")) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    a.done();
    // What `vimp play` put in comes out first, and what it set aside goes back (that one stays).
    let restored = match mods_guard().take_out_all() {
        Ok(r) => {
            r.lines().iter().for_each(|l| println!("{l}"));
            if !r.held.is_empty() {
                return fail("a game that is still open holds the client: close it, then remove again");
            }
            r.restored
        }
        Err(e) => return fail(e),
    };
    let mut files: Vec<PathBuf> = ["ViceHook.dll", "vimp.asi", "vimp.ini", STREAM_DLL].iter().map(|f| rt.mods.join(f)).collect();
    files.retain(|f| !restored.contains(f));
    // The loader only if it is ours (another mod may have put an xinput1_4.dll there).
    if is_our_loader(&loader_path(&rt)) {
        files.push(loader_path(&rt));
    }
    for p in files {
        if p.exists() {
            if let Err(e) = std::fs::remove_file(&p) {
                return fail(format!("cannot remove {}: {e} (is the game running?)", p.display()));
            }
            println!("removed {}", p.display());
        }
    }
    ExitCode::SUCCESS
}

fn cmd_status(ctx: &Ctx, a: &mut Args) -> ExitCode {
    let json = a.flag("--json");
    let rt = match ctx.runtime(a.opt("--larp"), a.opt("--runtime")) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    a.done();
    let mods = rt.mods.clone();
    let state = |src: Option<PathBuf>, name: &str| -> &'static str {
        let dst = mods.join(name);
        match (src, dst.exists()) {
            (_, false) => "missing",
            (Some(s), true) if same_file(&s, &dst) => "current",
            (Some(_), true) => "old",
            (None, true) => "installed",
        }
    };
    let (asi, vh) = (state(ctx.asi(), "vimp.asi"), state(ctx.vicehook(), "ViceHook.dll"));
    let loader = if !rt.loader {
        "not needed"
    } else {
        let lp = loader_path(&rt);
        match (ctx.loader(), lp.exists()) {
            (_, false) => "missing",
            (_, true) if !is_our_loader(&lp) => "foreign",
            (Some(s), true) if same_file(&s, &lp) => "current",
            (Some(_), true) => "old",
            (None, true) => "installed",
        }
    };
    let installed = asi != "missing" && vh != "missing" && (loader == "not needed" || loader != "missing" && loader != "foreign");
    if json {
        println!(
            "{{\"version\":{},\"channel\":\"{}\",\"pinned\":{},\"larp\":{},\"runtime\":\"{}\",\"mods\":{},\"installed\":{installed},\"vimp_asi\":\"{asi}\",\"vicehook\":\"{vh}\",\"loader\":\"{loader}\",\"ini\":{}}}",
            jstr(&update::current()),
            update::channel(ctx.get("update_channel")),
            pinned(ctx).is_some(),
            jstr(&rt.root.display().to_string()),
            rt.family.word(),
            jstr(&mods.display().to_string()),
            mods.join("vimp.ini").exists()
        );
    } else {
        println!("{} ({}): vimp.asi {asi}, ViceHook.dll {vh}", mods.display(), rt.label());
        if rt.loader {
            println!("{}: ViceHook's loader {loader}", loader_path(&rt).display());
        }
    }
    if installed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

// ---- servers ------------------------------------------------------------------------------------

/// `vimp stream-fetch`: the server's streamed files changed while the game runs (KIND_STREAM_CHANGED). Downloads
/// the new list into the stream cache as `vimp play` does, keeping the folders the game reads from, and says on
/// stdout, one line: `ready<TAB>folder<TAB>revision`, `none`, or `error<TAB>why`. The server and its password are
/// the game's own (VIMP_SERVER, VIMP_PASSWORD: the game started this and passes its environment on).
fn cmd_stream_fetch() -> ExitCode {
    let server = std::env::var("VIMP_SERVER").unwrap_or_default();
    let password = std::env::var("VIMP_PASSWORD").ok().filter(|p| !p.is_empty());
    let Some(addr) = resolve(&server) else {
        println!("error\tcannot resolve the server ({server})");
        return ExitCode::from(1);
    };
    match streamcache::fetch_live(&addr, &server, password.as_deref(), &streamcache::base()) {
        Ok(d) => match (d.unreachable, d.ready) {
            (Some(why), _) => {
                println!("error\tthe server did not answer ({why})");
                ExitCode::from(1)
            }
            (None, Some((dir, rev))) => {
                println!("ready\t{}\t{}", dir.display(), vimp_proto::sha256::hex(&rev));
                ExitCode::SUCCESS
            }
            (None, None) => {
                println!("none");
                ExitCode::SUCCESS
            }
        },
        Err(e) => {
            println!("error\t{e}");
            ExitCode::from(1)
        }
    }
}

fn resolve(addr: &str) -> Option<SocketAddr> {
    let a = if addr.contains(':') { addr.to_string() } else { format!("{addr}:{DEFAULT_PORT}") };
    a.to_socket_addrs().ok()?.find(|s| s.is_ipv4())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Asks every address at once; the answers that come within `timeout`, with their round trip.
fn ask(addrs: &[SocketAddr], timeout: Duration) -> BTreeMap<SocketAddr, (ServerInfo, u64)> {
    let mut got = BTreeMap::new();
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return got };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(20)));
    let start = Instant::now();
    let mut next_send = start;
    let mut buf = [0u8; 512];
    while start.elapsed() < timeout && got.len() < addrs.len() {
        // Ask again every 300 ms, in case a datagram was lost.
        if Instant::now() >= next_send {
            for a in addrs.iter().filter(|a| !got.contains_key(*a)) {
                let _ = sock.send_to(&info_request(now_ms()), a);
            }
            next_send += Duration::from_millis(300);
        }
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            if let Some(info) = ServerInfo::decode(&buf[..n]) {
                let rtt = now_ms().saturating_sub(info.t);
                got.entry(from).or_insert((info, rtt));
            }
        }
    }
    got
}

fn jstr(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn info_json(label: &str, addr: &str, r: Option<&(ServerInfo, u64)>) -> String {
    match r {
        Some((i, rtt)) => format!(
            "{{\"label\":{},\"address\":{},\"online\":true,\"name\":{},\"players\":{},\"max\":{},\"ping_ms\":{rtt},\"compatible\":{}}}",
            jstr(label),
            jstr(addr),
            jstr(&i.name),
            i.players,
            i.max,
            i.version == VERSION
        ),
        None => format!("{{\"label\":{},\"address\":{},\"online\":false}}", jstr(label), jstr(addr)),
    }
}

fn info_line(label: &str, addr: &str, r: Option<&(ServerInfo, u64)>) -> String {
    match r {
        Some((i, rtt)) => format!(
            "{label:<16} {addr:<22} {:<20} {:>2}/{:<3} {rtt:>4} ms{}",
            i.name,
            i.players,
            i.max,
            if i.version == VERSION { "" } else { "  (other protocol version)" }
        ),
        None => format!("{label:<16} {addr:<22} (no answer)"),
    }
}

fn saved_servers(ctx: &Ctx) -> Vec<(String, String)> {
    let mut list = ctx.cfg.pairs("servers");
    if list.is_empty() {
        list.push(("Local".into(), format!("127.0.0.1:{DEFAULT_PORT}")));
    }
    list
}

fn cmd_servers(ctx: &mut Ctx, a: &mut Args) -> ExitCode {
    match a.peek().as_deref() {
        Some("add") => {
            a.next();
            let (Some(name), Some(addr)) = (a.next(), a.next()) else { return fail("usage: vimp servers add <name> <host[:port]>") };
            a.done();
            let addr = if addr.contains(':') { addr } else { format!("{addr}:{DEFAULT_PORT}") };
            ctx.cfg.set("servers", &name, &addr);
            if let Err(e) = ctx.save() {
                return fail(e);
            }
            println!("saved {name} = {addr}");
            return ExitCode::SUCCESS;
        }
        Some("remove") => {
            a.next();
            let Some(name) = a.next() else { return fail("usage: vimp servers remove <name>") };
            a.done();
            if !ctx.cfg.remove("servers", &name) {
                return fail(format!("no saved server {name}"));
            }
            if let Err(e) = ctx.save() {
                return fail(e);
            }
            println!("removed {name}");
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let json = a.flag("--json");
    let tsv = a.flag("--tsv");
    let public = a.flag("--public");
    let timeout = Duration::from_millis(a.opt("--timeout").and_then(|t| t.parse().ok()).unwrap_or(1200));
    a.done();
    if tsv {
        return servers_for_game(ctx, public, timeout);
    }
    let list = saved_servers(ctx);
    let addrs: Vec<Option<SocketAddr>> = list.iter().map(|(_, v)| resolve(v)).collect();
    let got = ask(&addrs.iter().flatten().copied().collect::<Vec<_>>(), timeout);
    let rows: Vec<String> = list
        .iter()
        .zip(&addrs)
        .map(|((label, addr), sa)| {
            let r = sa.and_then(|s| got.get(&s));
            if json {
                info_json(label, addr, r)
            } else {
                info_line(label, addr, r)
            }
        })
        .collect();
    if json {
        println!("[{}]", rows.join(","));
    } else {
        rows.iter().for_each(|r| println!("{r}"));
    }
    ExitCode::SUCCESS
}

/// `vimp servers [--public] --tsv`: what the in-game server list (F2 > Servers, client/lobby.h) shows, one server per
/// line, fields split by tabs: group (`saved` or `public`), label, address, online (1/0), name, players, max players,
/// ping in ms, same protocol (1/0), password (1/0), official (1/0). Tabs and line breaks in names become spaces.
fn servers_for_game(ctx: &Ctx, public: bool, timeout: Duration) -> ExitCode {
    let mut rows: Vec<(&str, String, String, bool, bool)> =
        ctx.cfg.pairs("servers").into_iter().map(|(label, addr)| ("saved", label, addr, false, false)).collect();
    if public {
        match masterlist::fetch(&masterlist::url(ctx.get("masterlist"))) {
            Ok(list) => {
                for l in list {
                    if !rows.iter().any(|r| r.2.eq_ignore_ascii_case(&l.addr)) {
                        rows.push(("public", l.name.clone(), l.addr.clone(), l.locked, l.official));
                    }
                }
            }
            Err(e) => eprintln!("vimp: the public list: {e}"),
        }
    }
    let addrs: Vec<Option<SocketAddr>> = rows.iter().map(|r| resolve(&r.2)).collect();
    let got = ask(&addrs.iter().flatten().copied().collect::<Vec<_>>(), timeout);
    let clean = |t: &str| t.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string();
    for ((group, label, addr, locked, official), sa) in rows.iter().zip(&addrs) {
        let r = sa.and_then(|s| got.get(&s));
        let (online, name, players, max, ping, same) = match r {
            Some((i, rtt)) => (1, clean(&i.name), i.players, i.max, *rtt, i.version == VERSION),
            None => (0, String::new(), 0, 0, 0, false),
        };
        println!(
            "{group}\t{}\t{}\t{online}\t{name}\t{players}\t{max}\t{ping}\t{}\t{}\t{}",
            clean(label),
            clean(addr),
            same as u8,
            *locked as u8,
            *official as u8
        );
    }
    ExitCode::SUCCESS
}

fn cmd_info(a: &mut Args) -> ExitCode {
    let json = a.flag("--json");
    let Some(addr) = a.next() else { return fail("usage: vimp info <host[:port]>") };
    a.done();
    let Some(sa) = resolve(&addr) else { return fail(format!("cannot resolve {addr}")) };
    let got = ask(&[sa], Duration::from_millis(1500));
    let r = got.get(&sa);
    if json {
        println!("{}", info_json(&addr, &addr, r));
    } else {
        println!("{}", info_line(&addr, &addr, r));
        if let Some((ServerInfo { spawn: Some(s), .. }, _)) = r {
            println!("freeroam spawn: {:.1}, {:.1}, {:.1} (heading {:.0})", s[0], s[1], s[2], s[3]);
        }
    }
    if r.is_some() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(4)
    }
}

// ---- play ---------------------------------------------------------------------------------------

/// The server's address from a saved name, host or host:port.
fn server_address(ctx: &Ctx, given: Option<String>) -> String {
    let s = given.or_else(|| ctx.get("server")).unwrap_or_else(|| format!("127.0.0.1:{DEFAULT_PORT}"));
    if let Some((_, v)) = ctx.cfg.pairs("servers").into_iter().find(|(k, _)| k.eq_ignore_ascii_case(&s)) {
        return v;
    }
    if s.contains(':') {
        s
    } else {
        format!("{s}:{DEFAULT_PORT}")
    }
}

/// The game exe: --game, the config's, the one the layer knows (larp's game-dir.txt, Raptor's game-path.txt).
fn game_exe(ctx: &Ctx, rt: &Runtime, given: Option<String>) -> Result<PathBuf, String> {
    if let Some(g) = given {
        let p = PathBuf::from(g);
        return if p.is_file() { Ok(p) } else { Err(format!("{} not found", p.display())) };
    }
    // The config's, unless it is gone (the game moved): then the one the layer knows, as if none were set.
    if let Some(g) = ctx.get("game") {
        let p = PathBuf::from(&g);
        if p.is_file() {
            return Ok(p);
        }
        match rt.known_game().or_else(|| std::env::var_os("VIMP_GAME").map(PathBuf::from).filter(|p| p.is_file())) {
            Some(found) => {
                println!("  the game set in config ({g}) is not there any more: {} instead", found.display());
                return Ok(found);
            }
            None => return Err(format!("{} not found", p.display())),
        }
    }
    if let Some(p) = rt.known_game() {
        Ok(p)
    } else if let Some(g) = std::env::var_os("VIMP_GAME").map(PathBuf::from).filter(|p| p.is_file()) {
        Ok(g)
    } else {
        Err("game_scarlett_master.exe not found: pass --game EXE or `vimp config game EXE`".into())
    }
}

// Last guesses come from the environment: VIMP_LARP (the larp folder), VIMP_GAME (the game executable) and
// VIMP_STREAMLINE (the folder of NVIDIA Streamline's 64-bit binaries, for DLSS).

fn quote(s: &str) -> String {
    format!("\"{s}\"")
}

/// `vimp play` flags older launchers and scripts passed for graphics, controls and intro movies. The game takes
/// those from the layer's own settings now: they are taken and left out, so an old shortcut still starts.
const OLD_PLAY_OPTIONS: [&str; 7] = ["--resolution", "--fps", "--upscaler", "--quality", "--fg", "--fg-gen", "--controls"];

/// The version of a server that does not let this VI:MP in (it is older than its vimp_min_client_version), as
/// (its version, the oldest it lets in). None: it lets it in, does not answer over HTTP, or says no least version
/// (it takes any, or it is older than this check, and so not newer than this VI:MP).
fn too_old_for(info: &str, cur: &str) -> Option<(String, String)> {
    let j = update::Json::parse(info.trim())?;
    let min = j.str("minClient")?;
    let version = j.str("server").and_then(|s| s.strip_prefix("VI:MP ")).unwrap_or(min);
    // Both go in a message and one is installed: only what reads as a version counts.
    vimp_proto::version_cmp(version, "0.0.0")?;
    (vimp_proto::version_cmp(cur, min)? == std::cmp::Ordering::Less).then(|| (version.to_string(), min.to_string()))
}

/// `vimp play --match-version`: installs the server's version over this one, then runs the same command with it.
fn play_with(version: &str) -> ExitCode {
    if update::dev_build(&exe_dir()) {
        return fail(format!("the server wants VI:MP {version}, and this vimp.exe was built from the repo, so it does not switch versions"));
    }
    println!("The server runs VI:MP {version}: switching to it.");
    let done = cmd_pick(&mut Ctx::load(), Some(version.to_string()), false, false, true);
    if done != ExitCode::SUCCESS {
        return done;
    }
    // The new vimp.exe is in this one's place. Without the flag: it switches once at most.
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    if let Some(i) = args[..end].iter().position(|a| a == "--match-version") {
        args.remove(i);
    }
    let exe = exe_dir().join(if cfg!(windows) { "vimp.exe" } else { "vimp" });
    match Command::new(exe).args(args).status() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(e) => fail(format!("VI:MP {version} is installed, but it does not start: {e}")),
    }
}

fn cmd_play(ctx: &Ctx, a: &mut Args) -> ExitCode {
    // The flags, by the layers' common names (DATA_DIR...); each becomes the layer's own variable below.
    let mut flags: Vec<(String, String)> = Vec::new();
    let mut put = |k: &str, v: String| flags.push((k.to_string(), v));
    let mut set: Vec<(String, String)> = Vec::new();
    let rt = match ctx.runtime(a.opt("--larp"), a.opt("--runtime")) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    let game = a.opt("--game");
    let name = a.opt("--name").or_else(|| ctx.get("name")).or_else(|| std::env::var("COMPUTERNAME").ok());
    let story = a.flag("--story");
    let freeroam = a.flag("--freeroam") || !story;
    // What the layer's own launcher would pass (VODKA: its resolution and console profile; AmericasLauncher:
    // LarpCity's OneClickCnfConsole and <root>\options.ini, see Runtime::launcher_choices): the game must start
    // as when the player opens it from there unless VI:MP's own `--console` or config `console` overrides it.
    let chosen = rt.launcher_choices();
    let console = a
        .opt("--console")
        .or_else(|| ctx.get("console").filter(|c| !c.eq_ignore_ascii_case("auto")))
        .or_else(|| chosen.console.clone())
        .unwrap_or_else(|| "x".into());
    // One log per player: a second game on this PC must not fight the first one for it.
    let log = a.opt("--log").map(PathBuf::from).unwrap_or_else(|| rt.root.join(format!("vimp-play-{}.log", file_word(name.as_deref()))));
    let wait = a.flag("--wait");
    let dry = a.flag("--dry-run");
    let no_install = a.flag("--no-install");
    let keep_save = a.flag("--save");
    let fresh = a.flag("--fresh") || (freeroam && !keep_save);
    // A new game by default: no story, so no texts, calls or objectives (but the prologue locks the pause map).
    // The base save is opt-in, by flag or by the launcher's setting.
    let new_game = a.flag("--new-game") || !(a.flag("--base-save") || ctx.get("base_save").as_deref() == Some("on"));
    let mut base_save = false;
    // Fresh asked, but the layer's data folder is not known: the game plays from the player's own save.
    let mut own_save = false;
    let old: Vec<&str> = OLD_PLAY_OPTIONS.iter().copied().filter(|f| a.opt(f).is_some()).collect();
    if !old.is_empty() {
        println!("  {}: left out, the game takes these from {}'s own settings", old.join(", "), rt.label());
    }
    if a.flag("--no-skip-intro") {
        println!("  --no-skip-intro: left out, intro movies are always skipped");
    }
    if let Some(v) = a.opt("--data") {
        put("DATA_DIR", v);
    }
    if let Some(v) = a.opt("--cache") {
        put("CACHE_DIR", v);
    }
    let mut vimp: Vec<(String, String)> = Vec::new();
    while let Some(kv) = a.opt("--set") {
        match kv.split_once('=') {
            Some((k, v)) => set.push((k.trim().to_string(), v.trim().to_string())),
            None => return fail(format!("--set {kv}: KEY=VALUE")),
        }
    }
    while let Some(kv) = a.opt("--vimp") {
        match kv.split_once('=') {
            Some((k, v)) => vimp.push((format!("VIMP_{}", k.trim().to_uppercase()), v.trim().to_string())),
            None => return fail(format!("--vimp {kv}: key=value")),
        }
    }
    // `--after-pid N`: the game that asked for this start (F2 > Servers, client/lobby.h) closes itself first.
    let after_pid = a.opt("--after-pid").and_then(|p| p.parse::<u32>().ok());
    let password = a.opt("--password");
    if let Some(p) = &password {
        vimp.push(("VIMP_PASSWORD".into(), p.clone()));
    }
    let known_server = a.flag("--known-server");
    let match_version = a.flag("--match-version");
    // The game's own -skipToIIS, always: VI:MP players go straight to the multiplayer, never through the logos and
    // intro movies. larp and its forks (VODKA too) hand what follows `--` to the game; a game build that does not
    // know the switch just plays them. No option turns it off (--no-skip-intro is an old flag, taken and left out).
    let mut extra = a.rest_after_dashes();
    if rt.family == Family::Larp {
        if let Some(budget) = &chosen.stream_budget {
            let split = extra.iter().position(|x| x == "--").unwrap_or(extra.len());
            if !extra[..split].iter().any(|x| x == "--stream-budget" || x.starts_with("--stream-budget=")) {
                extra.splice(split..split, ["--stream-budget".into(), budget.clone()]);
            }
        }
    }
    if matches!(rt.family, Family::Larp | Family::Bogdy) {
        extra = runtime::with_skip_intro(extra);
    }
    if rt.family == Family::Bogdy && std::env::var("VICTORY_SKIP_INTRO").ok().filter(|v| !v.is_empty()).is_none() {
        set.push(("VICTORY_SKIP_INTRO".into(), "1".into()));
    }
    let server = server_address(ctx, a.next());
    a.done();

    let game = match game_exe(ctx, &rt, game) {
        Ok(g) => g,
        Err(e) => return fail(e),
    };

    // A server that would refuse this version: said now, not after minutes of loading. Asked twice: a lost answer
    // must not open the game for nothing. A game that already closed for this start (--after-pid) goes on, and the
    // server's own refusal is shown in it: a message here would have nowhere to be seen.
    let info = resolve(&server).and_then(|sa| (0..2).find_map(|_| rescache::get(&sa, "/info.json", None, 64 * 1024).ok()));
    let too_old = info.filter(|(status, _)| *status == 200).and_then(|(_, body)| too_old_for(&String::from_utf8_lossy(&body), &update::current()));
    if let Some((version, min)) = too_old {
        if dry {
            println!("  the server lets in VI:MP {min} or newer (this is {})", update::current());
        } else if match_version {
            return play_with(&version);
        } else if after_pid.is_none() {
            return fail(format!(
                "This server needs VI:MP {min} or newer and you have {}. Install VI:MP {version} to join.",
                update::current()
            ));
        }
    }

    // The environment: what we were given (a launcher's LARP_*), then the flags, then VI:MP's. The common names
    // (DATA_DIR...) become the layer's (LARP_DATA_DIR, DARNER_DATA_DIR, VICTORY_DATA_DIR); a flag the layer has
    // no variable for is said and left out.
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    let inherited = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    // Only where the layer keeps its data, and what its own launcher hands it at each start (VODKA's output
    // resolution, vsync and tearing): graphics, controls and the rest are its own settings (its F10 menu, settings.ini), never a
    // default of VI:MP's.
    let mut defaults: Vec<(&str, String)> = Vec::new();
    if let Some(d) = rt.default_data() {
        defaults.insert(0, ("DATA_DIR", d.display().to_string()));
    }
    if let Some(c) = rt.default_cache() {
        defaults.push(("CACHE_DIR", c.display().to_string()));
    }
    // What VODKA's launcher sets at each start: output resolution, vsync and tearing.
    defaults.extend(chosen.vars());
    for (k, v) in defaults {
        if let Some(var) = rt.var(k) {
            if inherited(&var).is_none() {
                env.insert(var, v);
            }
        }
    }
    env.insert("NO_COLOR".into(), "1".into());
    let mut ignored = Vec::new();
    for (k, v) in flags {
        match rt.var(&k) {
            Some(var) => {
                env.insert(var, v);
            }
            None => ignored.push(k.to_ascii_lowercase()),
        }
    }
    if !ignored.is_empty() {
        println!(
            "  {} has no switch for {}: left out (pass the layer's own with --set)",
            rt.label(),
            ignored.join(", ")
        );
    }
    for (k, v) in set {
        env.insert(k, v);
    }
    // Before anything the closing game may still hold: its data folder, copied just below, and the client in mods.
    if let Some(pid) = after_pid.filter(|_| !dry) {
        wait_for_exit(pid);
    }
    if fresh {
        let data_var = rt.var("DATA_DIR");
        let from = data_var.as_ref().and_then(|v| env.get(v).cloned().or_else(|| inherited(v))).unwrap_or_default();
        match data_var {
            Some(var) if !from.is_empty() => {
                let to = match rt.vimp_data(&file_word(name.as_deref())) {
                    Ok(to) => to,
                    Err(e) => return fail(e),
                };
                if !dry {
                    if let Err(e) = fresh_data(Path::new(&from), &to, &rt.build_name()) {
                        return fail(e);
                    }
                }
                // A new game is the prologue, and the prologue locks the pause map. With the base save on,
                // everyone starts from the same save past it instead (base-save beside vimp.exe), put back on
                // every start; its story comes with it (texts, calls, objectives).
                if !new_game {
                    let base = exe_dir().join(BASE_SAVE);
                    match if dry { Ok(base.is_dir().then_some(0)) } else { put_base_save(&base, &to) } {
                        Ok(Some(n)) => {
                            base_save = true;
                            if n > 0 {
                                println!("  base save: {n} slot(s) from {}", base.display());
                            }
                        }
                        Ok(None) => println!("  no {} beside vimp.exe: the game starts a new game (the prologue)", BASE_SAVE),
                        Err(e) => return fail(e),
                    }
                }
                env.insert(var, to.display().to_string());
            }
            // A custom layer: we do not know where it keeps its saves, so it plays from them.
            _ => {
                own_save = true;
                println!("  {}: no data folder VI:MP knows, so freeroam starts from your save", rt.label())
            }
        }
    }
    let get = |k: &str, env: &BTreeMap<String, String>| env.get(k).cloned().or_else(|| inherited(k)).unwrap_or_default();
    let var = |k: &str| rt.var(k).unwrap_or_default();
    // Where the layer's own files are, as its own launcher says (larp's .bat files): its DLSS folder and its key
    // bindings. Whether DLSS or the keyboard are used stays its settings' choice.
    if rt.family.has_dlss_path() && get(&var("DLSS_PATH"), &env).is_empty() {
        let own = rt.exe.parent().map(|b| b.join("dlss")).unwrap_or_default();
        if own.is_dir() && std::fs::read_dir(&own).map(|mut d| d.next().is_some()).unwrap_or(false) {
            env.insert(var("DLSS_PATH"), own.display().to_string());
        } else if let Some(sl) = std::env::var("VIMP_STREAMLINE").ok().filter(|p| Path::new(p).is_dir()) {
            env.insert(var("DLSS_PATH"), sl);
        }
    }
    if rt.family == Family::Bogdy {
        let bin = rt.exe.parent().map(Path::to_path_buf).unwrap_or_default();
        if get("BOGDY_FSR_PATH", &env).is_empty() {
            let fsr = bin.join("fsr");
            if fsr.is_dir() {
                env.insert("BOGDY_FSR_PATH".into(), fsr.display().to_string());
            }
        }
        if get("BOGDY_GAME_DIR", &env).is_empty() {
            if let Some(dir) = game.parent().filter(|d| d.is_dir()) {
                env.insert("BOGDY_GAME_DIR".into(), dir.display().to_string());
            }
        }
    }
    if rt.family == Family::Larp {
        if get("LARP_CONTROLS_INI", &env).is_empty() && rt.root.join("controls.ini").is_file() {
            env.insert("LARP_CONTROLS_INI".into(), rt.root.join("controls.ini").display().to_string());
        }
        let bin = rt.exe.parent().map(Path::to_path_buf).unwrap_or_default();
        // The other runtime folders VODKA's launcher passes (Streamline for DLSS frame generation and Reflex, Intel
        // XeSS), when they are beside the program as its runtime manager installs them.
        for (key, sub) in [("LARP_FSR_PATH", "fsr"), ("LARP_STREAMLINE_DIR", "streamline"), ("LARP_XESS_PATH", "xess")] {
            if get(key, &env).is_empty() && bin.join(sub).is_dir() {
                env.insert(key.into(), bin.join(sub).display().to_string());
            }
        }
        // VODKA's built-in MFG-Unlocker (DLSS frame generation on RTX 20/30/40): vodka.exe loads it only from
        // LARP_MFG_UNLOCKER, which its launcher sets while Settings > Upscaling keeps it on.
        if rt.variant() == "vodka" && get("LARP_MFG_UNLOCKER", &env).is_empty() {
            if let Some(dll) = chosen.mfg_unlocker_dll(&bin) {
                println!("  MFG-Unlocker: {}", dll.display());
                env.insert("LARP_MFG_UNLOCKER".into(), dll.display().to_string());
            }
        }
    }
    // The window resolves Automatic. A direct CLI launch only knows an explicit config choice.
    let language = locales::launch_language(std::env::var("VIMP_WINDOW_LANGUAGE").ok(), ctx.get("language"));
    env.insert("VIMP_LAUNCHER_LANGUAGE".into(), language);
    env.insert("VIMP_SERVER".into(), server.clone());
    // Per-server keys (docs/SERVER-KEYS.md): whether this server already has the install's key.
    env.insert("VIMP_KNOWN_SERVER".into(), if known_server { "1" } else { "0" }.into());
    // A Discord pass for this server, when this PC is linked (gamelink.rs, docs/DISCORD.md).
    match gamelink::pass_for(&hub::base(ctx.get("resources_hub")), &server) {
        Some(p) => {
            env.insert("VIMP_DISCORD_PASS".into(), p);
        }
        None => {
            env.remove("VIMP_DISCORD_PASS");
        }
    }
    if let Some(n) = &name {
        env.insert("VIMP_NAME".into(), n.clone());
    }
    env.insert("VIMP_FREEROAM".into(), if freeroam { "1" } else { "0" }.into());
    // vimp.asi starts this vimp.exe (`vimp nui`) to show resource pages.
    if let Ok(me) = std::env::current_exe() {
        env.insert("VIMP_NUI_HOST".into(), me.display().to_string());
    }
    // And shows the player's own pages and theme from here (client/personal.h).
    env.insert("VIMP_PERSONAL_DIR".into(), personal_dir().display().to_string());
    // The resources the launcher downloaded (rescache): the game takes them from here and asks the server only for
    // the ones it does not find.
    env.insert("VIMP_CACHE_DIR".into(), rescache::dir().display().to_string());
    // The server's streamed files (its resources' stream/ folders): the game takes new models only as it starts, so
    // they are downloaded now (streamcache.rs).
    if !dry {
        if let Some(addr) = resolve(&server) {
            let can_stream = !rt.loader && ctx.stream_dll().is_some();
            let mut shown = String::new();
            let r = streamcache::fetch(&addr, &server, password.as_deref(), &streamcache::base(), can_stream, |done, total, file| {
                if !file.is_empty() && file != shown {
                    shown = file.to_string();
                    println!("  streamed files: {file} ({:.1} of {:.1} MB)", done as f64 / 1048576.0, total as f64 / 1048576.0);
                }
            });
            match r {
                Ok(d) => {
                    if let Some(why) = &d.unreachable {
                        println!("  streamed files: none, the server did not answer ({why})");
                    }
                    if let Some((dir, rev)) = d.ready {
                        println!("  streamed files: {} ready ({} downloaded now)", d.files, d.fetched);
                        env.insert("VIMP_STREAM_DIR".into(), dir.display().to_string());
                        env.insert("VIMP_STREAM_REV".into(), vimp_proto::sha256::hex(&rev));
                    }
                }
                Err(e) => return fail(format!("streamed files: {e}")),
            }
            // The server's loading screen: the game shows it from the start of the join (loadscreen.rs). Without it
            // the game shows VI:MP's own join screen, so a server that does not answer only loses that.
            env.remove("VIMP_LOADSCREEN_DIR");
            match loadscreen::fetch(&addr, &server, password.as_deref(), &loadscreen::base()) {
                Ok(Some(dir)) => {
                    println!("  loading screen: ready");
                    env.insert("VIMP_LOADSCREEN_DIR".into(), dir.display().to_string());
                }
                Ok(None) => {}
                Err(e) => println!("  loading screen: none ({e})"),
            }
        }
    }
    for (k, v) in vimp {
        env.insert(k, v);
    }

    let (larp_exe, args) = rt.command_line(&game, &console, &extra);
    let what = rt.family.word();

    println!(
        "server {server} as {} ({})",
        name.as_deref().unwrap_or("?"),
        if !freeroam {
            "story"
        } else if base_save {
            "freeroam, VI:MP's base save"
        } else if fresh && !own_save {
            "freeroam, new game (the client cuts its prologue)"
        } else {
            "freeroam from your save"
        }
    );
    if dry {
        for (k, v) in &env {
            // The password, and the Discord pass (good for a day at that server), stay out of what may be pasted
            // into a bug report: the pass shows only which server it is for.
            let shown = match k.as_str() {
                "VIMP_PASSWORD" if !v.is_empty() => "***".to_string(),
                "VIMP_DISCORD_PASS" => format!("{}|***", v.rsplit_once('|').map_or("", |(s, _)| s)),
                _ => v.clone(),
            };
            println!("  {k}={shown}");
        }
        println!("{} {args} > {}", quote(&larp_exe.display().to_string()), quote(&log.display().to_string()));
        return ExitCode::SUCCESS;
    }
    // The client stays in the mods (install once, stays_installed), or, when something of someone else's is in the
    // way, goes in for this game only: listed (and what another mod had under its names set aside) before it is
    // copied, taken out by the guard once the game closes, or below if it does not start.
    let guard = mods_guard();
    let me = modguard::Session::this_process();
    let kept = !no_install && stays_installed(ctx, &rt, &guard);
    let owned = !no_install && !kept;
    let give_back = |why: &str| {
        if owned {
            #[cfg(windows)]
            ctrl::disarm();
            match guard.release(me, &modguard::alive) {
                Ok(r) => r.lines().iter().for_each(|l| println!("  {l}")),
                Err(e) => println!("  {why}, and the client stays in the mods: {e}"),
            }
        }
    };
    if owned {
        println!("  putting the client in {}", rt.mods.display());
        match guard.prepare(&client_wants(ctx, &rt, &guard), me, &modguard::alive) {
            Ok(r) => r.lines().iter().for_each(|l| println!("  left by an earlier game: {l}")),
            Err(e) => return fail(e),
        }
        #[cfg(windows)]
        ctrl::arm(guard.manifest.clone(), me);
        match install(ctx, &rt, true) {
            Ok(notes) => notes.iter().for_each(|n| println!("  {n}")),
            Err(e) => {
                give_back("not started");
                return fail(e);
            }
        }
    } else {
        mods_cleanup().iter().for_each(|l| println!("  left by an earlier game: {l}"));
        if kept {
            match install(ctx, &rt, true) {
                Ok(notes) => notes.iter().for_each(|n| println!("  {n}")),
                Err(e) => return fail(e),
            }
            note_host(&rt);
            println!("  the client stays in {}: the game started from its own launcher loads it too (F2 for servers)", rt.mods.display());
        }
    }
    if let Some(sa) = resolve(&server) {
        match ask(&[sa], Duration::from_millis(800)).get(&sa) {
            Some((i, rtt)) => println!("  {}: {}/{} players, {rtt} ms", i.name, i.players, i.max),
            None => println!("  {server} does not answer yet; the game keeps trying"),
        }
    }

    // larp's output: the log, opened here so that one another game holds gives way to the next free name.
    let (out, log) = match open_log(&log) {
        Ok(o) => o,
        Err(e) => {
            give_back("not started");
            return fail(e);
        }
    };
    let err = match out.try_clone() {
        Ok(e) => e,
        Err(e) => {
            give_back("not started");
            return fail(format!("cannot use {}: {e}", log.display()));
        }
    };
    // Our own stdout/stderr may be a pipe a caller reads to the end: the game must not inherit it, or the
    // caller waits until the game closes.
    no_inherit_std();
    // The layer itself, not through cmd.exe: the pid is its own, and we can see it start.
    println!("  starting {}", rt.label());
    let mut c = Command::new(&larp_exe);
    c.current_dir(larp_exe.parent().filter(|d| d.is_dir()).unwrap_or(&rt.root)).stdin(Stdio::null()).stdout(out).stderr(err);
    for (k, v) in &env {
        if v.is_empty() {
            c.env_remove(k);
        } else {
            c.env(k, v);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.raw_arg(&args);
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        // Detached: the game outlives this terminal, unless --wait (then stopping vimp stops it).
        let flags = CREATE_NO_WINDOW | if wait { 0 } else { CREATE_NEW_PROCESS_GROUP };
        c.creation_flags(flags | if wait { 0 } else { CREATE_BREAKAWAY_FROM_JOB });
        let child = c.spawn().or_else(|_| {
            c.creation_flags(flags);
            c.spawn()
        });
        let mut child = match child {
            Ok(ch) => ch,
            Err(e) => {
                give_back("not started");
                // ERROR_ELEVATION_REQUIRED: the program asks for administrator rights (its manifest, or "Run this
                // program as an administrator" in its Properties). VI:MP does not elevate (docs/SECURITY.md).
                if e.raw_os_error() == Some(740) {
                    return fail(format!(
                        "cannot start {}: it asks for administrator rights (os error 740). VI:MP starts the game layer \
                         (larp, VODKA...), not a launcher: if this is a launcher, choose the layer's folder in Settings; \
                         if it is the layer, untick \"Run this program as an administrator\" in its Properties > \
                         Compatibility",
                        larp_exe.display()
                    ));
                }
                return fail(format!("cannot start {}: {e}", larp_exe.display()));
            }
        };
        // From here the guard follows the layer (and the game it starts) and takes the client out after.
        let game_name = game.file_name().map(|n| n.to_string_lossy().to_string());
        let layer = modguard::Session::of(child.id());
        let mut guarded = !owned;
        if owned {
            match start_mods_guard(layer, me.created, game_name.as_deref()) {
                Ok(g) => match guard.hand_over(me, g) {
                    Ok(()) => {
                        ctrl::disarm();
                        guarded = true;
                        // It runs with no window: say what it is and where it writes, so it is not a mystery
                        // in Task Manager (docs/SECURITY.md).
                        println!(
                            "  vimp mods-guard (pid {}) takes the client out of the mods when the game closes, then exits; log: {}",
                            g.pid,
                            guard.manifest.with_file_name("mods-guard.log").display()
                        );
                    }
                    Err(e) => println!("  {e}"),
                },
                Err(e) => println!("  cannot start the guard that takes the client out after the game: {e}"),
            }
        }
        // Without a guard (Windows refused it), this vimp.exe does its work: with --wait below, else it says so.
        let fallback = |code: ExitCode| {
            if !guarded {
                if wait {
                    modguard::wait_for_tree(layer, game_name.as_deref(), me.created);
                    give_back("the game ended");
                } else {
                    println!("  the client stays in {} until the next `vimp play` or `vimp remove`", rt.mods.display());
                }
            }
            code
        };
        // larp stays while the game runs: one that fails within STARTUP did not start it.
        let start = Instant::now();
        while start.elapsed() < STARTUP {
            match child.try_wait() {
                // Ended well: it handed the game on (larp normally stays while the game runs; not a failure).
                Ok(Some(st)) if st.success() => {
                    println!("{what} handed the game on and ended, log {}", log.display());
                    return fallback(ExitCode::SUCCESS);
                }
                Ok(Some(st)) => {
                    let tail = log_tail(&log, 6);
                    // Nothing runs, so the guard ends at once and takes the client out (or we do).
                    return fallback(fail(format!(
                        "{what} stopped at once ({st}): the game did not start. Its log: {}{}",
                        log.display(),
                        if tail.is_empty() { String::new() } else { format!("\n  {}", tail.join("\n  ")) }
                    )));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(e) => return fallback(fail(format!("cannot watch {what}: {e}"))),
            }
        }
        println!("started {} (pid {}), log {}", rt.label(), child.id(), log.display());
        if wait {
            let code = match child.wait() {
                Ok(s) => ExitCode::from(s.code().unwrap_or(1).clamp(0, 255) as u8),
                Err(e) => fail(e.to_string()),
            };
            return fallback(code);
        }
        fallback(ExitCode::SUCCESS)
    }
    #[cfg(not(windows))]
    {
        let _ = (c, wait, args, what, give_back);
        fail("vimp play runs on Windows only")
    }
}

/// How long a larp that started the game has run at least (it stays until the game closes).
const STARTUP: Duration = Duration::from_secs(3);

/// A player's name as a file or folder name: letters, digits, - and _ ("player" if nothing is left).
fn file_word(name: Option<&str>) -> String {
    let w: String = name.unwrap_or("").chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect();
    if w.is_empty() { "player".into() } else { w }
}

/// Opens `path` for writing, for this process alone (others may read it); if another process has it,
/// the same name with -2, -3... before the extension.
fn open_log(path: &Path) -> Result<(std::fs::File, PathBuf), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "vimp-play".into());
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut first_err = None;
    for n in 1..=9 {
        let p = if n == 1 { path.to_path_buf() } else { path.with_file_name(format!("{stem}-{n}{ext}")) };
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            o.share_mode(1); // FILE_SHARE_READ
        }
        match o.open(&p) {
            Ok(f) => return Ok((f, p)),
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    Err(format!("cannot write {} (nor -2 to -9): {}", path.display(), first_err.map(|e| e.to_string()).unwrap_or_default()))
}

/// The last `n` non-empty lines of a file.
fn log_tail(path: &Path, n: usize) -> Vec<String> {
    let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    let lines: Vec<String> = text.lines().map(str::trim_end).filter(|l| !l.is_empty()).map(str::to_string).collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

/// VI:MP's base save, beside vimp.exe: the game's save slot folders (`SARC*~*`), as they are in a data folder.
const BASE_SAVE: &str = "base-save";

/// Where a data folder keeps the save slots: `7952987A\saves\<user>\<config>` (the game's title id, larp's one
/// user, the one config). The first one there is used; a data folder the game has not run in yet gets the usual one.
fn save_slots_dir(data: &Path) -> PathBuf {
    let saves = data.join("7952987A").join("saves");
    let first_dir = |d: &Path| -> Option<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        v.sort();
        v.into_iter().next()
    };
    first_dir(&saves)
        .and_then(|user| first_dir(&user))
        .unwrap_or_else(|| saves.join("0009000000000001").join("00000000-0000-0000-0000-00007952987a"))
}

/// Copies the base save's slots (`base`'s `SARC*` folders) into the data folder `data`, over what is there.
/// None: there is no base save. Some(n): n slots copied.
fn put_base_save(base: &Path, data: &Path) -> Result<Option<usize>, String> {
    if !base.is_dir() {
        return Ok(None);
    }
    fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            if e.file_type()?.is_dir() {
                copy(&e.path(), &to.join(e.file_name()))?;
            } else {
                std::fs::copy(e.path(), to.join(e.file_name()))?;
            }
        }
        Ok(())
    }
    let slots = save_slots_dir(data);
    let mut n = 0;
    let entries = std::fs::read_dir(base).map_err(|e| format!("cannot read {}: {e}", base.display()))?;
    for e in entries.flatten() {
        let name = e.file_name();
        if !name.to_string_lossy().starts_with("SARC") || !e.path().is_dir() {
            continue;
        }
        let to = slots.join(&name);
        let _ = std::fs::remove_dir_all(&to);
        copy(&e.path(), &to).map_err(|err| format!("cannot copy the base save to {}: {err}", to.display()))?;
        n += 1;
    }
    Ok(Some(n))
}

/// A data folder with no save game: a copy of `from` without the save slots (SARC*) and temp files, made once.
/// The profile (and the legal screens it accepted) and the settings stay, so the game goes straight to a new game.
/// The game autosaves into this folder while it runs (a SARC* slot in the middle of the prologue), and the next
/// start would load that save instead of a new game: every start clears the save slots again.
/// `build` names the layer for people ("larp", "VODKA") in the message for a data folder that is not there yet.
fn fresh_data(from: &Path, to: &Path, build: &str) -> Result<(), String> {
    let mark = to.with_extension("made");
    if mark.exists() {
        let n = clear_saves(to).map_err(|e| format!("cannot clear the saves in {}: {e}", to.display()))?;
        if n > 0 {
            println!("  cleared {n} autosave(s) from {}", to.display());
        }
        // The layer's settings are the ones that count: what was changed in its menu since, comes over.
        if from.is_dir() {
            let n = copy_settings(from, to).map_err(|e| format!("cannot copy the settings from {}: {e}", from.display()))?;
            if n > 0 {
                println!("  took {n} settings file(s) from {}", from.display());
            }
        }
        return Ok(());
    }
    if !from.is_dir() {
        return Err(no_game_data(build, from));
    }
    // Once per player name, and it can take minutes (a big data folder, or one in OneDrive that is downloaded file by
    // file): said before and every 2 s while it goes, so the launcher shows it is working (cli/src/window.rs play).
    println!("  copying the game's data for this player (once per name) from {}", from.display());
    struct Progress {
        files: u64,
        bytes: u64,
        said: Instant,
    }
    fn copy(from: &Path, to: &Path, p: &mut Progress) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("SARC") || name.eq_ignore_ascii_case("temp") || name.ends_with(".inuse") {
                continue;
            }
            if e.file_type()?.is_dir() {
                copy(&e.path(), &to.join(&name), p)?;
            } else {
                p.bytes += std::fs::copy(e.path(), to.join(&name))?;
                p.files += 1;
                if p.said.elapsed() >= Duration::from_secs(2) {
                    p.said = Instant::now();
                    println!("  copying the game's data: {} files, {} MB", p.files, p.bytes / (1024 * 1024));
                }
            }
        }
        Ok(())
    }
    let mut p = Progress { files: 0, bytes: 0, said: Instant::now() };
    copy(from, to, &mut p).map_err(|e| format!("cannot copy {} to {}: {e}", from.display(), to.display()))?;
    println!("  copied the game's data: {} files, {} MB", p.files, p.bytes / (1024 * 1024));
    std::fs::write(&mark, from.display().to_string()).map_err(|e| e.to_string())?;
    println!("  made {} (no save game) from {}", to.display(), from.display());
    Ok(())
}

/// What `fresh_data` says when the layer's data folder is not there: the layer makes it the first time the game is
/// opened with it, so a new player who went straight to VI:MP has none. Said for people who do not know what a data
/// folder is; the launcher finds it by `NO_GAME_DATA` and shows it in the player's language (cli/src/window.rs).
pub(crate) const NO_GAME_DATA: &str = " has never been opened on this PC";

fn no_game_data(build: &str, from: &Path) -> String {
    format!(
        "{build}{NO_GAME_DATA}, so there is no game data to start from yet. Open the game once with {build} by itself \
         (its own launcher or shortcut), wait for the main menu, close it, then try again. (Looked in {})",
        from.display()
    )
}

/// Copies the layer's settings files (settings.ini, wherever they are under `from`: larp keeps one per title) over
/// VI:MP's copy of its data folder when they differ, so the game plays with the layer's current settings (its F10
/// menu, its own launcher). Returns how many it copied.
fn copy_settings(from: &Path, to: &Path) -> std::io::Result<usize> {
    let mut n = 0;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if e.file_type()?.is_dir() {
            if !(name.starts_with("SARC") || name.eq_ignore_ascii_case("temp")) {
                n += copy_settings(&e.path(), &to.join(&name))?;
            }
        } else if name.eq_ignore_ascii_case("settings.ini") {
            let new = std::fs::read(e.path())?;
            if std::fs::read(to.join(&name)).ok().as_deref() != Some(new.as_slice()) {
                std::fs::create_dir_all(to)?;
                std::fs::write(to.join(&name), new)?;
                n += 1;
            }
        }
    }
    Ok(n)
}

/// Removes the save slots (SARC*) and lock files (*.inuse) under `dir`, VI:MP's own data folder; returns how
/// many save slots went.
fn clear_saves(dir: &Path) -> std::io::Result<usize> {
    let mut n = 0;
    if !dir.is_dir() {
        return Ok(0);
    }
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        let is_dir = e.file_type()?.is_dir();
        if name.starts_with("SARC") {
            if is_dir {
                std::fs::remove_dir_all(e.path())?;
            } else {
                std::fs::remove_file(e.path())?;
            }
            n += 1;
        } else if !is_dir && name.ends_with(".inuse") {
            std::fs::remove_file(e.path())?;
        } else if is_dir {
            n += clear_saves(&e.path())?;
        }
    }
    Ok(n)
}

#[cfg(windows)]
fn no_inherit_std() {
    extern "system" {
        fn GetStdHandle(n: u32) -> isize;
        fn SetHandleInformation(h: isize, mask: u32, flags: u32) -> i32;
    }
    const HANDLE_FLAG_INHERIT: u32 = 1;
    for n in [-10i32 as u32, -11i32 as u32, -12i32 as u32] {
        // SAFETY: plain Win32 calls on this process's own standard handles.
        unsafe {
            let h = GetStdHandle(n);
            if h != 0 && h != -1 {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

#[cfg(not(windows))]
fn no_inherit_std() {}

// ---- host and bots ------------------------------------------------------------------------------

fn run_beside(exe: &str, args: &[String]) -> ExitCode {
    let path = exe_dir().join(exe);
    if !path.is_file() {
        return fail(format!("{} not found beside vimp.exe", path.display()));
    }
    match Command::new(&path).args(args).status() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(e) => fail(format!("cannot start {exe}: {e}")),
    }
}

fn cmd_host(a: &mut Args) -> ExitCode {
    let lan = a.flag("--lan");
    let port = a.opt("--port");
    let bind = a.opt("--bind");
    let has_cfg = a.0.iter().any(|x| x == "--cfg" || x.starts_with("--cfg="));
    let mut args = Vec::new();
    // With a server.cfg its endpoint_add_udp says where, unless asked here.
    if !has_cfg || lan || port.is_some() || bind.is_some() {
        let port = port.unwrap_or_else(|| DEFAULT_PORT.to_string());
        args.push("--bind".to_string());
        args.push(bind.unwrap_or_else(|| format!("{}:{port}", if lan { "0.0.0.0" } else { "127.0.0.1" })));
    }
    for k in ["--name", "--spawn", "--max", "--range", "--password", "--cfg", "--resources"] {
        if let Some(v) = a.opt(k) {
            args.push(k.into());
            args.push(v);
        }
    }
    a.done();
    run_beside("vimp-server.exe", &args)
}

// ---- update -------------------------------------------------------------------------------------

/// After a pick (`vimp update --to`, the window's Version to play): Stable or Staging is that channel from
/// now on; one version of its own is pinned (`update_pin`), so nothing updates it away. A pin also turns
/// auto_update=auto into notify, because the older vimp.exe it installs may know no pin and would update
/// itself straight back; the mode it had waits in update_pin_mode and comes back with `unpin`.
fn set_pick(ctx: &mut Ctx, want: &update::Want, tag: &str) {
    match want {
        update::Want::Latest(channel) => {
            unpin(ctx);
            if *channel == "beta" {
                ctx.cfg.set("vimp", "update_channel", "beta");
            } else {
                ctx.cfg.remove("vimp", "update_channel");
            }
        }
        update::Want::Exact(_) => {
            if ctx.get("update_pin").is_none() && update::mode(ctx.get("auto_update")) == "auto" {
                ctx.cfg.set("vimp", "update_pin_mode", "auto");
                ctx.cfg.set("vimp", "auto_update", "notify");
            }
            ctx.cfg.set("vimp", "update_pin", tag.trim_start_matches(['v', 'V']));
        }
    }
}

/// Takes the pin away, and gives auto_update back the mode it had before it (unless it was changed since).
/// Whether there was one.
fn unpin(ctx: &mut Ctx) -> bool {
    let had = ctx.cfg.remove("vimp", "update_pin");
    if ctx.get("update_pin_mode").is_some() {
        ctx.cfg.remove("vimp", "update_pin_mode");
        if update::mode(ctx.get("auto_update")) == "notify" {
            ctx.cfg.remove("vimp", "auto_update");
        }
    }
    had
}

/// The version this vimp.exe is pinned to, if it is this one. It only reads: a pin to another version is
/// `drop_stale_pin`'s to take away, when VI:MP starts. A window that has just installed the version picked
/// still runs as the version it was, so a pin it reads then is the new one's, not a stale one.
fn pinned(ctx: &Ctx) -> Option<String> {
    pinned_at(ctx, &update::current())
}

fn pinned_at(ctx: &Ctx, cur: &str) -> Option<String> {
    let pin = ctx.get("update_pin")?;
    (update::compare(&pin, cur) == std::cmp::Ordering::Equal).then_some(pin)
}

/// When VI:MP starts (the window's first check, `vimp update`): a pin to another version than this one is
/// left from before (an older vimp.exe updated meanwhile, or the version was installed by hand), so it goes,
/// and auto_update gets its mode back. Saved. Never call it after installing another version in the same
/// process: the pin just written is that version's.
fn drop_stale_pin(ctx: &mut Ctx) {
    if drop_stale_pin_at(ctx, &update::current()) {
        let _ = ctx.save();
    }
}

fn drop_stale_pin_at(ctx: &mut Ctx, cur: &str) -> bool {
    match ctx.get("update_pin") {
        Some(pin) if update::compare(&pin, cur) != std::cmp::Ordering::Equal => unpin(ctx),
        _ => false,
    }
}

/// `vimp update --to` and `--list`. `for_server`: `to` is a server's version, picked by its channel when it is the
/// newest there (update::pick_for).
fn cmd_pick(ctx: &mut Ctx, to: Option<String>, check: bool, force: bool, for_server: bool) -> ExitCode {
    let cur = update::current();
    println!("VI:MP {cur}: asking GitHub ({}) for its releases...", update::REPO);
    let list = match update::releases() {
        Ok(l) => l,
        Err(e) => return fail(e),
    };
    let Some(to) = to else {
        let stable = list.iter().find(|r| !r.prerelease).map(|r| r.tag.clone());
        let staging = list.first().map(|r| r.tag.clone());
        drop_stale_pin(ctx);
        let pin = pinned(ctx);
        for r in &list {
            let mut notes = Vec::new();
            if Some(&r.tag) == stable.as_ref() {
                notes.push("vimp update --to stable");
            }
            if Some(&r.tag) == staging.as_ref() {
                notes.push("vimp update --to staging");
            }
            if update::compare(&r.tag, &cur) == std::cmp::Ordering::Equal {
                notes.push(if pin.is_some() { "you have it (pinned)" } else { "you have it" });
            }
            let kind = if r.prerelease { "staging" } else { "stable" };
            println!("  {:<16} {kind:<8} {:<10}  {}", r.tag, r.date, notes.join(", "));
        }
        println!("Older than {} cannot be picked (no updater).", update::OLDEST_PICK);
        return ExitCode::SUCCESS;
    };
    let want = match update::want(&to) {
        Ok(_) if for_server => update::pick_for(&list, &to),
        Ok(w) => w,
        Err(e) => return fail(e),
    };
    let rel = match update::pick(&list, &want) {
        Ok(r) => r.clone(),
        Err(e) => return fail(e),
    };
    let same = update::compare(&rel.tag, &cur) == std::cmp::Ordering::Equal;
    if check {
        println!("--to {to}: {}{}", rel.tag, if same { ", the one you have" } else { "" });
        return ExitCode::SUCCESS;
    }
    let after = |ctx: &mut Ctx| {
        set_pick(ctx, &want, &rel.tag);
        if let Err(e) = ctx.save() {
            eprintln!("vimp: {e}");
        }
        match &want {
            update::Want::Latest("beta") => println!("Update channel: staging (beta)."),
            update::Want::Latest(_) => println!("Update channel: stable."),
            update::Want::Exact(_) => {
                println!("Pinned to {}: no updates until `vimp update --to stable` (or staging).", rel.tag)
            }
        }
    };
    if same && !force {
        println!("You have {} already.", rel.tag);
        after(ctx);
        return ExitCode::SUCCESS;
    }
    let mut shown = 0;
    let done = update::update(&rel, &exe_dir(), |s| println!("{s}"), |d, t| {
        let pct = if t > 0 { d * 100 / t } else { 0 };
        if pct >= shown + 10 || d == t {
            shown = pct;
            println!("  {pct}%  {:.1} of {:.1} MB", d as f64 / 1e6, t as f64 / 1e6);
        }
    });
    match done {
        Ok(done) => {
            println!("Now on {} (was {cur}): {} replaced, {} new.", rel.tag, done.replaced.len(), done.added.len());
            after(ctx);
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}

fn cmd_update(ctx: &mut Ctx, a: &mut Args) -> ExitCode {
    let check = a.flag("--check");
    let force = a.flag("--force");
    let list = a.flag("--list");
    let to = a.opt("--to");
    if list || to.is_some() {
        a.done();
        if update::dev_build(&exe_dir()) && !force && to.is_some() && !check {
            return fail(format!(
                "this vimp.exe was built from the repo ({}), so it does not switch versions (--force installs the release over it)",
                exe_dir().display()
            ));
        }
        return cmd_pick(ctx, to, check, force, false);
    }
    drop_stale_pin(ctx);
    if !force {
        if let Some(pin) = pinned(ctx) {
            if check {
                println!("VI:MP {pin} is the version you picked: it stays until you pick Stable, Staging or another one.");
                return ExitCode::SUCCESS;
            }
            println!(
                "Pinned to {pin} (picked with --to or in the window): `vimp update --to stable` or `--to staging` moves on."
            );
            return ExitCode::SUCCESS;
        }
    }
    let channel = if a.flag("--beta") {
        "beta"
    } else if a.flag("--stable") {
        "stable"
    } else {
        update::channel(a.opt("--channel").or_else(|| ctx.get("update_channel")))
    };
    a.done();
    let dir = exe_dir();
    let cur = update::current();
    if update::dev_build(&dir) && !force {
        return fail(format!(
            "this vimp.exe was built from the repo ({}), so it does not update itself (--force installs the release over it)",
            dir.display()
        ));
    }
    // --check says only its answer: other launchers show it as it is.
    if !check {
        println!("VI:MP {cur}: asking GitHub ({}) for the latest {channel} release...", update::REPO);
    }
    let rel = match update::latest(channel) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    if !update::newer(&rel.tag, &cur) && !force {
        println!("VI:MP {cur} is up to date (latest {channel} release: {}).", rel.tag);
        return ExitCode::SUCCESS;
    }
    if check {
        println!("VI:MP {} is out{} (you have {cur}): {}", rel.tag, if rel.prerelease { ", a beta" } else { "" }, rel.page);
        return ExitCode::SUCCESS;
    }
    let mut shown = 0;
    let done = update::update(&rel, &dir, |s| println!("{s}"), |d, t| {
        let pct = if t > 0 { d * 100 / t } else { 0 };
        if pct >= shown + 10 || d == t {
            shown = pct;
            println!("  {pct}%  {:.1} of {:.1} MB", d as f64 / 1e6, t as f64 / 1e6);
        }
    });
    match done {
        Ok(done) => {
            println!("Updated to {} in {}: {} replaced, {} new.", rel.tag, dir.display(), done.replaced.len(), done.added.len());
            if !done.kept.is_empty() {
                println!("Yours, kept as they are: {}", done.kept.join(", "));
            }
            // The new client goes into the layer's mods with the next `vimp play` (it is only there while
            // VI:MP plays), not now.
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}

// ---- config -------------------------------------------------------------------------------------

fn cmd_config(ctx: &mut Ctx, a: &mut Args) -> ExitCode {
    let (key, value) = (a.next(), a.next());
    a.done();
    match (key, value) {
        (None, _) => {
            println!("{}", ctx.cfg_path.display());
            for (k, v) in ctx.cfg.pairs("vimp") {
                println!("  {k}={v}");
            }
            for (k, v) in ctx.cfg.pairs("servers") {
                println!("  server {k}={v}");
            }
            println!("found: vimp.asi {:?}, ViceHook.dll {:?}", ctx.asi(), ctx.vicehook());
            ExitCode::SUCCESS
        }
        (Some(k), None) => {
            println!("{}", ctx.get(&k).unwrap_or_default());
            ExitCode::SUCCESS
        }
        (Some(k), Some(v)) => {
            if v.is_empty() {
                ctx.cfg.remove("vimp", &k);
            } else {
                ctx.cfg.set("vimp", &k, &v);
            }
            match ctx.save() {
                Ok(()) => {
                    println!("{k}={v}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
    }
}

// ---- arguments ----------------------------------------------------------------------------------

struct Args(Vec<String>);

impl Args {
    fn flag(&mut self, f: &str) -> bool {
        match self.0.iter().position(|a| a == f) {
            Some(i) if !self.after_dashes(i) => {
                self.0.remove(i);
                true
            }
            _ => false,
        }
    }

    fn after_dashes(&self, i: usize) -> bool {
        self.0.iter().position(|a| a == "--").is_some_and(|d| d < i)
    }

    /// `--key value` or `--key=value`; the first one, taken out.
    fn opt(&mut self, k: &str) -> Option<String> {
        let eq = format!("{k}=");
        let i = self.0.iter().position(|a| a == k || a.starts_with(&eq))?;
        if self.after_dashes(i) {
            return None;
        }
        let a = self.0.remove(i);
        if let Some(v) = a.strip_prefix(&eq) {
            return Some(v.to_string());
        }
        (i < self.0.len()).then(|| self.0.remove(i))
    }

    fn rest_after_dashes(&mut self) -> Vec<String> {
        match self.0.iter().position(|a| a == "--") {
            Some(d) => {
                let rest = self.0.split_off(d + 1);
                self.0.pop();
                rest
            }
            None => Vec::new(),
        }
    }

    fn peek(&self) -> Option<String> {
        self.0.first().cloned()
    }

    /// The next positional argument.
    fn next(&mut self) -> Option<String> {
        let i = self.0.iter().position(|a| !a.starts_with("--"))?;
        Some(self.0.remove(i))
    }

    /// Anything left is a mistake.
    fn done(&self) {
        if let Some(a) = self.0.first() {
            eprintln!("vimp: unknown argument {a}\n\n{USAGE}");
            std::process::exit(2);
        }
    }
}

#[cfg(windows)]
fn open_window(from_explorer: bool) -> ExitCode {
    link::first_window();
    match window::run(from_explorer, None) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

/// `vimp vimp://connect/<host>:<port>` (how Windows opens a link, link.rs): the window, on that server. When a
/// window is open already, that one gets the server and this vimp.exe quits.
#[cfg(windows)]
fn open_link(url: &str) -> ExitCode {
    let server = link::server(url);
    if server.is_none() {
        eprintln!("vimp: {url} is not a server link (vimp://connect/<host>:<port>)");
    }
    let first = link::first_window();
    if let Some(s) = &server {
        if !first && link::hand_over(s) {
            return ExitCode::SUCCESS;
        }
    }
    match window::run(true, server) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

#[cfg(not(windows))]
fn open_link(_: &str) -> ExitCode {
    print!("{USAGE}");
    ExitCode::from(2)
}

#[cfg(not(windows))]
fn open_window(_: bool) -> ExitCode {
    print!("{USAGE}");
    ExitCode::from(2)
}

/// Once per part that moved from the core into a resource (hostcfg::MOVED_TO_RESOURCES): the server\server.cfg
/// that the installer or an older release put there gets its `ensure` line, so hosting keeps that part after the
/// update. config.ini's `server_cfg_moved` lists the ones done; a part whose resource folder is not there yet is
/// tried again next time. The user's own edits stay: a cfg that names it (even `#ensure voice`, including in a
/// nested `exec` file) is left alone. If an included cfg cannot be checked, defer without marking it done.
fn migrate_server_cfg() {
    let mut ctx = Ctx::load();
    let done: Vec<String> = ctx.get("server_cfg_moved").unwrap_or_default().split(',').map(|s| s.trim().to_string()).collect();
    let path = host_cfg_path();
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let res = hostcfg::HostCfg::parse(&text, hostcfg::HostCfg::new("x")).resources_dir(&path);
    let present = hostcfg::available(&res);
    let todo: Vec<_> = hostcfg::MOVED_TO_RESOURCES
        .iter()
        .filter(|(name, _, _)| !done.iter().any(|d| d == name) && present.iter().any(|p| p == name))
        .copied()
        .collect();
    if todo.is_empty() {
        return;
    }
    let Ok(migration) = hostcfg::add_moved(&path, &text, &todo) else { return };
    if let Some(new) = migration {
        if std::fs::write(&path, new).is_err() {
            return;
        }
    }
    let mut all: Vec<String> = done.into_iter().filter(|d| !d.is_empty()).collect();
    all.extend(todo.iter().map(|(n, _, _)| n.to_string()));
    ctx.cfg.set("vimp", "server_cfg_moved", &all.join(","));
    let _ = ctx.save();
}

fn main() -> ExitCode {
    // What a past update moved aside (vimp.exe.old...) can go now that it is not running.
    if !update::dev_build(&exe_dir()) {
        update::clean_old(&exe_dir());
    }
    migrate_server_cfg();
    let mut a = Args(std::env::args().skip(1).collect());
    let Some(cmd) = (!a.0.is_empty()).then(|| a.0.remove(0)) else {
        // No command: the window (a double click in Explorer lands here).
        return open_window(true);
    };
    if cmd.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("vimp:")) {
        // A vimp:// link (link.rs): Windows passes it as the only argument.
        return open_link(&cmd);
    }
    let mut ctx = Ctx::load();
    match cmd.as_str() {
        "servers" | "list" => cmd_servers(&mut ctx, &mut a),
        "info" => cmd_info(&mut a),
        "install" => cmd_install(&ctx, &mut a),
        "remove" | "uninstall" => cmd_remove(&ctx, &mut a),
        "status" => cmd_status(&ctx, &mut a),
        "play" | "connect" => cmd_play(&ctx, &mut a),
        // Started by `vimp play` to take the client out after the game; not for people.
        "mods-guard" => cmd_mods_guard(&mut a),
        // Started by vimp.asi when the server's streamed files change while the game runs; not for people.
        "stream-fetch" => cmd_stream_fetch(),
        "host" => cmd_host(&mut a),
        "bots" => run_beside("vimp-bot.exe", &a.0.clone()),
        "config" => cmd_config(&mut ctx, &mut a),
        "update" | "upgrade" => cmd_update(&mut ctx, &mut a),
        // Started by vimp.asi for resource pages (cli/src/nui.rs); not for people.
        #[cfg(windows)]
        "nui" => match nui::run(&a.0) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(e),
        },
        "window" | "ui" => {
            a.done();
            open_window(false)
        }
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprint!("vimp: unknown command {cmd}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(text: &str) -> Ctx {
        Ctx { cfg: Ini::parse(text), cfg_path: PathBuf::new() }
    }

    #[test]
    fn a_server_that_wants_a_newer_version_is_known_before_the_game() {
        let info = |min: &str| format!(r#"{{"minClient":"{min}","resources":[],"server":"VI:MP 0.3.7-beta.2","version":0}}"#);
        let too = |i: &str, cur: &str| too_old_for(i, cur);
        assert_eq!(too(&info("0.3.7-beta.2"), "0.3.6"), Some(("0.3.7-beta.2".into(), "0.3.7-beta.2".into())));
        // A lower floor: the server's own version is the one to install, the floor the one that counts.
        assert_eq!(too(&info("0.3.6"), "0.3.5"), Some(("0.3.7-beta.2".into(), "0.3.6".into())));
        assert_eq!(too(&info("0.3.6"), "0.3.6"), None);
        assert_eq!(too(&info("0.3.6"), "0.4.0"), None);
        // No floor (off, or an older server), nonsense, or no JSON: play as before.
        assert_eq!(too(r#"{"server":"VI:MP 9.0.0"}"#, "0.3.6"), None);
        assert_eq!(too(&info("newest"), "0.3.6"), None);
        assert_eq!(too(r#"{"minClient":"9.0.0","server":"VI:MP --list"}"#, "0.3.6"), None);
        assert_eq!(too("<html>", "0.3.6"), None);
    }

    // The bug: 0.3.0 installs 0.2.8 (picked, so pinned), then still runs as 0.3.0 until it restarts. Whatever it
    // shows meanwhile reads the pin; reading must not take it away, or 0.2.8 opens with auto_update=auto and
    // no pin, and updates itself straight back to 0.3.0.
    #[test]
    fn a_pick_stays_pinned_while_the_old_version_restarts() {
        let mut ctx = cfg("[vimp]\nname=Alex\n");
        set_pick(&mut ctx, &update::Want::Exact("0.2.8".into()), "v0.2.8");
        assert_eq!(ctx.get("update_pin").as_deref(), Some("0.2.8"));
        assert_eq!(ctx.get("auto_update").as_deref(), Some("notify"));
        assert_eq!(ctx.get("update_pin_mode").as_deref(), Some("auto"));
        // The old window, after installing: not its pin, so not pinned, and nothing changes.
        assert_eq!(pinned_at(&ctx, "0.3.0"), None);
        assert_eq!(ctx.get("update_pin").as_deref(), Some("0.2.8"));
        assert_eq!(ctx.get("auto_update").as_deref(), Some("notify"));
        // 0.2.8, once it starts: pinned, and the stale-pin cleanup leaves it.
        assert!(!drop_stale_pin_at(&mut ctx, "0.2.8"));
        assert_eq!(pinned_at(&ctx, "0.2.8").as_deref(), Some("0.2.8"));
        assert_eq!(ctx.get("auto_update").as_deref(), Some("notify"));
    }

    #[test]
    fn a_pin_from_another_version_goes_when_vimp_starts() {
        // Pinned on 0.2.8, then updated by hand (or by an older vimp.exe that knows no pin) to 0.3.0.
        let mut ctx = cfg("[vimp]\nupdate_pin=0.2.8\nupdate_pin_mode=auto\nauto_update=notify\n");
        assert!(drop_stale_pin_at(&mut ctx, "0.3.0"));
        assert_eq!(ctx.get("update_pin"), None);
        assert_eq!(ctx.get("update_pin_mode"), None);
        assert_eq!(update::mode(ctx.get("auto_update")), "auto");
        // Nothing to drop a second time, and no pin is nothing to drop.
        assert!(!drop_stale_pin_at(&mut ctx, "0.3.0"));
    }

    #[test]
    fn resuming_updates_gives_the_mode_back() {
        let mut ctx = cfg("[vimp]\nupdate_pin=0.2.8\nupdate_pin_mode=auto\nauto_update=notify\n");
        assert!(unpin(&mut ctx));
        assert_eq!(ctx.get("update_pin"), None);
        assert_eq!(update::mode(ctx.get("auto_update")), "auto");
        // A player who had "Tell me first" before the pick keeps it.
        let mut ctx = cfg("[vimp]\nauto_update=notify\n");
        set_pick(&mut ctx, &update::Want::Exact("0.2.8".into()), "0.2.8");
        assert_eq!(ctx.get("update_pin_mode"), None);
        assert!(unpin(&mut ctx));
        assert_eq!(ctx.get("auto_update").as_deref(), Some("notify"));
        // "Off" set while pinned stays off.
        let mut ctx = cfg("[vimp]\nupdate_pin=0.2.8\nupdate_pin_mode=auto\nauto_update=off\n");
        assert!(unpin(&mut ctx));
        assert_eq!(ctx.get("auto_update").as_deref(), Some("off"));
    }

    #[test]
    fn picking_a_channel_takes_the_pin_away() {
        let mut ctx = cfg("[vimp]\nupdate_pin=0.2.8\nupdate_pin_mode=auto\nauto_update=notify\n");
        set_pick(&mut ctx, &update::Want::Latest("stable"), "v0.3.0");
        assert_eq!(ctx.get("update_pin"), None);
        assert_eq!(update::mode(ctx.get("auto_update")), "auto");
        assert_eq!(update::channel(ctx.get("update_channel")), "stable");
    }

    #[test]
    fn tells_our_loader_by_its_wide_strings() {
        let dir = std::env::temp_dir().join(format!("vimp-loader-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ours = dir.join("ours.dll");
        let wide: Vec<u8> = "\\ViceHook.dll".encode_utf16().flat_map(u16::to_le_bytes).collect();
        std::fs::write(&ours, [b"MZ\0\0".as_slice(), &wide].concat()).unwrap();
        assert!(is_our_loader(&ours));
        let other = dir.join("other.dll");
        std::fs::write(&other, b"MZ some other xinput proxy").unwrap();
        assert!(!is_our_loader(&other));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn play_logs_are_per_player_and_skip_one_in_use() {
        assert_eq!(file_word(Some("Lucía R. [x]")), "LucíaRx");
        assert_eq!(file_word(Some("..\\")), "player");
        assert_eq!(file_word(None), "player");
        let dir = std::env::temp_dir().join(format!("vimp-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let base = dir.join("vimp-play-Ana.log");
        let (held, p1) = open_log(&base).unwrap();
        assert_eq!(p1, base);
        let (_f2, p2) = open_log(&base).unwrap();
        assert_eq!(p2, dir.join("vimp-play-Ana-2.log"), "the first is in use");
        drop(held);
        let (_f3, p3) = open_log(&base).unwrap();
        assert_eq!(p3, base, "free again");
        std::fs::write(dir.join("t.log"), "a\n\nb\nc\n").unwrap();
        assert_eq!(log_tail(&dir.join("t.log"), 2), vec!["b", "c"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_puts_vicehook_in_when_missing_or_different() {
        let root = std::env::temp_dir().join(format!("vimp-install-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (src, larp) = (root.join("src"), root.join("larp"));
        std::fs::create_dir_all(larp.join("bin")).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(larp.join("bin").join("larp.exe"), b"LARP_NO_MODS").unwrap();
        std::fs::write(src.join("ViceHook.dll"), b"vicehook 2").unwrap();
        std::fs::write(src.join("vimp.asi"), b"vimp").unwrap();
        let cfg = format!("[vimp]\nvicehook={}\nasi={}\n", src.join("ViceHook.dll").display(), src.join("vimp.asi").display());
        let ctx = Ctx { cfg: Ini::parse(&cfg), cfg_path: PathBuf::new() };
        let mods = larp.join("mods");
        let larp = Runtime::open(&larp, None, None, None).unwrap();
        assert!(!larp.loader);

        assert_eq!(client_state(&ctx, &larp)[0], ("ViceHook.dll", "missing", true));
        let parts = install_parts(&ctx, &larp, true).unwrap();
        assert_eq!(parts, vec![("ViceHook.dll", Part::Copied), ("vimp.asi", Part::Copied)]);
        assert_eq!(std::fs::read(mods.join("ViceHook.dll")).unwrap(), b"vicehook 2");
        assert_eq!(install_parts(&ctx, &larp, true).unwrap()[0], ("ViceHook.dll", Part::Same));

        // Another version in mods: replaced.
        std::fs::write(mods.join("ViceHook.dll"), b"vicehook 1").unwrap();
        assert_eq!(client_state(&ctx, &larp)[0], ("ViceHook.dll", "other version", true));
        assert_eq!(install_parts(&ctx, &larp, true).unwrap()[0], ("ViceHook.dll", Part::Copied));
        assert_eq!(client_state(&ctx, &larp)[0], ("ViceHook.dll", "ready", true));

        // None beside vimp.exe: the installed one stays; with none at all, a clear error.
        std::fs::remove_file(src.join("ViceHook.dll")).unwrap();
        assert_eq!(install_parts(&ctx, &larp, true).unwrap()[0], ("ViceHook.dll", Part::Kept));
        std::fs::remove_file(mods.join("ViceHook.dll")).unwrap();
        assert_eq!(client_state(&ctx, &larp)[0], ("ViceHook.dll", "missing", false));
        assert!(install_parts(&ctx, &larp, true).unwrap_err().starts_with("ViceHook.dll is missing"));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn args(s: &str) -> Args {
        Args(s.split_whitespace().map(str::to_string).collect())
    }

    #[test]
    fn options_flags_and_passthrough() {
        let mut a = args("Home --name=Alex --fg 2x --wait -- --stream-budget 4096 --wait");
        assert_eq!(a.rest_after_dashes(), vec!["--stream-budget", "4096", "--wait"]);
        assert!(a.flag("--wait"));
        assert_eq!(a.opt("--name").as_deref(), Some("Alex"));
        assert_eq!(a.opt("--fg").as_deref(), Some("2x"));
        assert_eq!(a.next().as_deref(), Some("Home"));
        assert!(a.0.is_empty());
    }

    #[test]
    fn server_names_resolve_from_the_list() {
        let ctx = Ctx { cfg: Ini::parse("[vimp]\nserver=Home\n[servers]\nHome=10.0.0.5:7788\n"), cfg_path: PathBuf::new() };
        assert_eq!(server_address(&ctx, None), "10.0.0.5:7788");
        assert_eq!(server_address(&ctx, Some("home".into())), "10.0.0.5:7788");
        assert_eq!(server_address(&ctx, Some("1.2.3.4".into())), "1.2.3.4:7788");
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(jstr("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn a_missing_data_folder_says_what_to_do() {
        let root = std::env::temp_dir().join(format!("vimp-nodata-{}-{}", std::process::id(), now_ms()));
        let e = fresh_data(&root.join("never-opened"), &root.join("to"), "larp").unwrap_err();
        assert!(e.starts_with(&format!("larp{NO_GAME_DATA}")), "{e}");
        assert!(e.contains("main menu") && e.contains("never-opened"), "{e}");
    }

    #[test]
    fn fresh_data_drops_the_autosaves_on_every_start() {
        let root = std::env::temp_dir().join(format!("vimp-fresh-{}-{}", std::process::id(), now_ms()));
        let (from, to) = (root.join("larp-data"), root.join("vimp").join("p").join("data"));
        let slots = |d: &Path| d.join("ID").join("saves").join("0009").join("user");
        std::fs::create_dir_all(slots(&from).join("SARC0001~aa")).unwrap();
        std::fs::write(slots(&from).join("Player~bb"), "profile").unwrap();
        std::fs::write(from.join("settings.ini"), "s").unwrap();

        fresh_data(&from, &to, "larp").unwrap();
        assert!(slots(&to).join("Player~bb").is_file());
        assert!(!slots(&to).join("SARC0001~aa").exists());

        // The game autosaves while it runs; the next start must not load that.
        std::fs::create_dir_all(slots(&to).join("SARC0015~cc")).unwrap();
        std::fs::write(slots(&to).join("SARC0015~cc").join("x"), "save").unwrap();
        std::fs::write(slots(&to).join("SARC0016~dd"), "save").unwrap();
        std::fs::write(to.join("data.inuse"), "1").unwrap();
        fresh_data(&from, &to, "larp").unwrap();
        assert!(!slots(&to).join("SARC0015~cc").exists());
        assert!(!slots(&to).join("SARC0016~dd").exists());
        assert!(!to.join("data.inuse").exists());
        assert!(slots(&to).join("Player~bb").is_file());
        assert!(to.join("settings.ini").is_file());
        // The layer's settings changed (its F10 menu): the next start takes them; its other files stay VI:MP's.
        std::fs::create_dir_all(from.join("ID")).unwrap();
        std::fs::write(from.join("ID").join("settings.ini"), "resolution = 1080p").unwrap();
        std::fs::write(from.join("settings.ini"), "s2").unwrap();
        std::fs::write(slots(&from).join("Player~bb"), "profile2").unwrap();
        fresh_data(&from, &to, "larp").unwrap();
        assert_eq!(std::fs::read_to_string(to.join("ID").join("settings.ini")).unwrap(), "resolution = 1080p");
        assert_eq!(std::fs::read_to_string(to.join("settings.ini")).unwrap(), "s2");
        assert_eq!(std::fs::read_to_string(slots(&to).join("Player~bb")).unwrap(), "profile");
        assert_eq!(copy_settings(&from, &to).unwrap(), 0);
        // larp's own data keeps its saves.
        assert!(slots(&from).join("SARC0001~aa").is_dir());
        assert_eq!(clear_saves(&to).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_base_save_goes_where_the_slots_are() {
        let root = std::env::temp_dir().join(format!("vimp-base-{}-{}", std::process::id(), now_ms()));
        let (base, data) = (root.join("base-save"), root.join("data"));
        let slot = base.join("SARC0000~ab").join("v1");
        std::fs::create_dir_all(&slot).unwrap();
        std::fs::write(slot.join("0"), "base").unwrap();
        std::fs::write(base.join("readme.txt"), "not a slot").unwrap();
        assert_eq!(put_base_save(&root.join("none"), &data).unwrap(), None);

        // A data folder the game never ran in: the usual place.
        assert_eq!(put_base_save(&base, &data).unwrap(), Some(1));
        let usual = data.join("7952987A").join("saves").join("0009000000000001").join("00000000-0000-0000-0000-00007952987a");
        assert_eq!(std::fs::read_to_string(usual.join("SARC0000~ab").join("v1").join("0")).unwrap(), "base");
        assert!(!usual.join("readme.txt").exists());

        // An autosave over it is cleared and the base save put back as it was.
        std::fs::write(usual.join("SARC0000~ab").join("v1").join("0"), "played").unwrap();
        std::fs::create_dir_all(usual.join("SARC0000~ab").join("v2")).unwrap();
        clear_saves(&data).unwrap();
        assert_eq!(put_base_save(&base, &data).unwrap(), Some(1));
        assert_eq!(std::fs::read_to_string(usual.join("SARC0000~ab").join("v1").join("0")).unwrap(), "base");
        assert!(!usual.join("SARC0000~ab").join("v2").exists());

        // Another user folder already there: the slots go beside its profile.
        let other = root.join("data2").join("7952987A").join("saves").join("0009000000000002").join("cfg");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("Player~bb"), "profile").unwrap();
        assert_eq!(put_base_save(&base, &root.join("data2")).unwrap(), Some(1));
        assert!(other.join("SARC0000~ab").join("v1").join("0").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
