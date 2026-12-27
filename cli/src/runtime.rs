//! The game layers ("builds") VI:MP can start the game with, and what differs between them.
//!
//! Every layer here runs the same game (Xbox Series 1.0.2.1, `game_scarlett_master.exe`), and the client finds
//! it under each one (by its PDB name, or a `<layer>-image-*` module), so vimp.dll is the same everywhere. What
//! differs is the program, the prefix of its variables, where it loads mods from and where it keeps its files:
//!
//! | family  | program (in the folder)        | variables  | mods                                              |
//! |---------|--------------------------------|------------|---------------------------------------------------|
//! | larp    | `bin\larp.exe`                 | `LARP_*`   | `<folder>\mods` (larp loads it; an older larp     |
//! |         |                                |            | without its own loader gets VI:MP's loader)    |
//! | victory | `victory.exe`, `bin\`, `target\release\` | `VICTORY_*` | none of its own: VI:MP's loader beside the program, `mods` by it |
//! | suspect | `victory-suspect.exe` | `SUSPECT_*` | native loader, `mods` beside the engine |
//! | bogdy   | `victory-amd.exe`, `bogdy.exe` | `BOGDY_*`  | `<folder>\mods` (loads its own; else VI:MP's loader) |
//! | darner  | `bin\darner.exe`               | `DARNER_*` | `%DARNER_HOME%\mods`, else `%LOCALAPPDATA%\darner\mods` |
//! | custom  | a command line (`runtime_command`) | -      | `runtime_mods`                                    |
//!
//! larp's forks (larp-amd, GIMZZY's build, ...) are larp: same program name, same variables, same folders.
//! VODKA (skuza's larp fork) is larp too, with its own program name: `vodka.exe` alone in its folder, `mods`
//! beside it, saves, settings.ini and caches where its launcher puts them (`paths.dataDir` / `cacheDir` in
//! `%APPDATA%\app.skuza.vodka\launcher-config.json`, by default that folder's `data` and `cache`), else in
//! `%LOCALAPPDATA%\larp` (`vodka.exe config`). Vodka-RDNA is the same with `%APPDATA%\app.vglalala.vodka-rdna`. For
//! one AmericasLauncher installed, its config.json says the console and resolution (`Runtime::launcher_choices`).
//! VIctory Bogdy (`ByBogdy/victory-bogdy`, `victory-amd.exe` / `bogdy.exe`) has its own `mods` loader
//! (`BOGDY_NO_MODS`), `BOGDY_*` variables, `game-folder.txt` (or `%LOCALAPPDATA%\VIctoryBogdy\launcher\config.json`),
//! and saves/caches under `%LOCALAPPDATA%\VIctoryBogdy\` (`data` and `bogdy-cache`, or `<folder>\data` / `cache`).
//! Other forks that renamed the program (minixs, ...) are found by what is inside it: a program that reads
//! `LARP_DATA_DIR` is larp, `DARNER_DATA_DIR` Darner, `BOGDY_DATA_DIR` VIctory Bogdy, `SUSPECT_DATA_DIR` VIctory Suspect, `VICTORY_DATA_DIR` VIctory
//! (`family_by_signature`), so a new fork plays without a VI:MP release; the names above are only the quick way.
//! All programs start the game the same way: `<exe> run <game> --console series-x --execute`.
//! Their networks only cut the game's own connections; vimp.dll's Winsock is the host's and goes out.
//!
//! config.ini: `larp` is the layer's folder (the key keeps its old name), `runtime` = auto (default) | larp |
//! victory | bogdy | suspect | darner | custom; for custom, `runtime_command` (`{game}` stands for the game exe) and `runtime_mods`.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Family {
    Larp,
    Victory,
    Suspect,
    Bogdy,
    Darner,
    Custom,
}

impl Family {
    pub fn word(self) -> &'static str {
        match self {
            Family::Larp => "larp",
            Family::Victory => "victory",
            Family::Suspect => "suspect",
            Family::Bogdy => "bogdy",
            Family::Darner => "darner",
            Family::Custom => "custom",
        }
    }

    /// A family from config.ini or `--runtime`; None for "auto" (or an empty value).
    pub fn parse(s: &str) -> Result<Option<Family>, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(None),
            "larp" | "larpcity" | "cnf" | "larp-amd" | "gimzzy" => Ok(Some(Family::Larp)),
            "victory" | "raptor" | "victory-nvidia" | "vicious" => Ok(Some(Family::Victory)),
            "bogdy" | "victory-bogdy" | "victory_bogdy" | "victory-amd" | "victory_amd" => Ok(Some(Family::Bogdy)),
            "suspect" | "victory-suspect" => Ok(Some(Family::Suspect)),
            "darner" => Ok(Some(Family::Darner)),
            "custom" => Ok(Some(Family::Custom)),
            o => Err(format!("runtime: {o} is not auto, larp, victory, bogdy, suspect, darner or custom")),
        }
    }

    /// The program's file names: those of every known build of the family ([`BUILDS`]).
    fn exe_names(self) -> Vec<&'static str> {
        BUILDS.iter().filter(|b| b.family == self).flat_map(|b| b.exes.iter().copied()).collect()
    }

    /// The family's name for people.
    pub fn name(self) -> &'static str {
        match self {
            Family::Larp => "larp",
            Family::Victory => "VIctory",
            Family::Suspect => "VIctory Suspect",
            Family::Bogdy => "VIctory Bogdy",
            Family::Darner => "Darner",
            Family::Custom => "a custom layer",
        }
    }

    /// The prefix of the layer's variables (none for custom).
    pub fn prefix(self) -> &'static str {
        match self {
            Family::Larp => "LARP_",
            Family::Victory => "VICTORY_",
            Family::Suspect => "SUSPECT_",
            Family::Bogdy => "BOGDY_",
            Family::Darner => "DARNER_",
            Family::Custom => "",
        }
    }

    /// Whether it takes the folder of NVIDIA's DLSS files in `<prefix>DLSS_PATH` (larp, Darner and VIctory Bogdy;
    /// upstream VIctory forks such as Raptor find theirs themselves).
    pub fn has_dlss_path(self) -> bool {
        matches!(self, Family::Larp | Family::Darner | Family::Bogdy | Family::Suspect)
    }
}

/// A known build ("port"): one row per build in [`BUILDS`]. A new port of a family VI:MP already knows is one row
/// there and nothing else: the family says how it starts, where its mods and files go and which variables it
/// reads. A port that is not in the table still plays when its program reads a family's `<PREFIX>DATA_DIR`
/// ([`family_by_signature`]); the row only gives it its name and lets VI:MP find it by its file name.
pub struct Build {
    /// What people call it: "VODKA", "VIctory Raptor"...
    pub name: &'static str,
    pub family: Family,
    /// Its program's file names, lower case. Empty for a port that kept its family's program name: it is then
    /// told by its folder's name.
    pub exes: &'static [&'static str],
    /// Words in its folder's name (lower case): how a port that kept its family's program name is named, and
    /// which folders the quick setup looks into on this PC.
    pub words: &'static [&'static str],
}

/// Every build VI:MP knows by name. Ports that kept the program name of their family go before the family's own
/// row (their folder name is what tells them apart).
pub const BUILDS: &[Build] = &[
    Build { name: "larp-amd", family: Family::Larp, exes: &[], words: &["larp-amd", "larp_amd"] },
    Build { name: "GIMZZY", family: Family::Larp, exes: &[], words: &["gimzzy"] },
    Build { name: "larp", family: Family::Larp, exes: &["larp.exe"], words: &["larp"] },
    Build { name: "Vodka Continued", family: Family::Larp, exes: &["vodka-continued.exe"], words: &["vodka-continued"] },
    Build { name: "VODKA", family: Family::Larp, exes: &["vodka.exe"], words: &["vodka"] },
    Build { name: "minixs", family: Family::Larp, exes: &["minixs.exe"], words: &["minixs"] },
    Build { name: "VIctory Suspect", family: Family::Suspect, exes: &["victory-suspect.exe"], words: &["suspect"] },
    Build { name: "VIctory Bogdy", family: Family::Bogdy, exes: &["victory-amd.exe", "bogdy.exe"], words: &["bogdy"] },
    Build { name: "VIctory Raptor", family: Family::Victory, exes: &[], words: &["raptor"] },
    Build { name: "VIcious Scarlett", family: Family::Victory, exes: &[], words: &["vicious"] },
    Build { name: "VIctory", family: Family::Victory, exes: &["victory.exe"], words: &["victory"] },
    Build { name: "Darner", family: Family::Darner, exes: &["darner.exe"], words: &["darner"] },
];

/// The known build a program of `family` in `root` is: a port named in the folder's name first (it kept the
/// family's program name), else the one whose program it is.
pub fn build_of(family: Family, exe: &Path, root: &Path) -> Option<&'static Build> {
    let folder = root.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let program = exe.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let mine = || BUILDS.iter().filter(move |b| b.family == family);
    mine()
        .find(|b| b.exes.is_empty() && b.words.iter().any(|w| folder.contains(w)))
        .or_else(|| mine().find(|b| b.exes.contains(&program.as_str())))
}

/// The layer VI:MP plays with.
#[derive(Clone, Debug)]
pub struct Runtime {
    pub family: Family,
    /// The folder picked in Settings (config `larp`): where logs and VI:MP's own data go.
    pub root: PathBuf,
    /// The program (custom: the first word of the command).
    pub exe: PathBuf,
    /// Where vimp.dll and vimp.ini go.
    pub mods: PathBuf,
    /// VI:MP's loader (`xinput1_4.dll`) goes beside the program: the layer has no mods loader of its own.
    pub loader: bool,
    /// For custom: the whole command line, `{game}` for the game exe.
    pub command: Option<String>,
}

/// The places a layer keeps its program: `bin\`, the folder itself, `target\release\`, `target\amd\`.
fn places(dir: &Path) -> [PathBuf; 4] {
    let target = dir.join("target");
    [dir.join("bin"), dir.to_path_buf(), target.join("release"), target.join("amd")]
}

/// The program of `family` in `dir`, or in the usual places under it, by its known names.
fn find_exe(dir: &Path, family: Family) -> Option<PathBuf> {
    let places = places(dir);
    family.exe_names().iter().flat_map(|name| places.iter().map(move |d| d.join(name))).find(|p| p.is_file())
}

/// A program in the usual places under `dir` whose signature is one of `families` (a fork that renamed it),
/// earlier families first. Each program is read once.
fn find_by_signature(dir: &Path, families: &[Family]) -> Option<(Family, PathBuf)> {
    let found: Vec<(Family, PathBuf)> =
        places(dir).iter().flat_map(|d| candidates(d)).filter_map(|p| family_by_signature(&p).map(|f| (f, p))).collect();
    families.iter().find_map(|w| found.iter().find(|(f, _)| f == w).cloned())
}

/// Programs that are surely not a game layer: the game, VI:MP itself, installers, runtimes and the launchers that
/// start a layer. AmericasLauncher holds `LARP_DATA_DIR` too (it starts LarpCity's larp), and players often put it
/// in the game's folder: taken for the layer, VI:MP started the launcher, which asks for administrator rights, and
/// Windows refused it (os error 740).
fn not_a_layer(name: &str) -> bool {
    const SKIP: [&str; 7] =
        ["game_scarlett_master", "vimp", "unins", "vc_redist", "dxsetup", "crashpad", "americaslauncher"];
    SKIP.iter().any(|s| name.starts_with(s)) || matches!(name, "vodka-launcher.exe" | "vodka-continued-launcher.exe")
}

/// The folders AmericasLauncher installed a larp build in (LarpCity, CNF, larp-amd, GIMZZY): the ones its
/// `config.json` names (`CnfFolder`...), then the `cnf-larp*` folders of %LOCALAPPDATA%. For the quick setup, and
/// for the message to a player who chose AmericasLauncher itself.
pub fn americas_launcher_layers() -> Vec<PathBuf> {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return Vec::new() };
    let text = std::fs::read_to_string(local.join("AmericasLauncher").join("config.json")).unwrap_or_default();
    let mut out: Vec<PathBuf> = ["CnfFolder", "CnfCommunityFolder", "CnfAmdFolder", "CnfGimzzyFolder"]
        .iter()
        .filter_map(|k| json_string(&text, k))
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .collect();
    if let Ok(entries) = std::fs::read_dir(&local) {
        out.extend(
            entries
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase().starts_with("cnf-larp"))
                .map(|e| e.path())
                .filter(|p| p.is_dir()),
        );
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.to_string_lossy().to_ascii_lowercase()));
    out
}

/// The .exe files in `dir` that could be a layer's program, by name, at most a few (each one is read whole).
fn candidates(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut exes: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) && p.is_file())
        .filter(|p| !not_a_layer(&p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase()))
        .collect();
    exes.sort();
    exes.truncate(8);
    exes
}

/// Which family a program is by what it reads: the data folder variable of each family (`LARP_DATA_DIR`...).
/// larp first: it comes from VIctory and may still hold VIctory's names. Bogdy before VIctory for the same reason.
pub fn family_by_signature(exe: &Path) -> Option<Family> {
    // The configuration frontend also contains SUSPECT_DATA_DIR. It cannot run the game directly.
    if exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("VIctory-Suspect-Launcher.exe")) {
        return None;
    }
    let Ok(bytes) = std::fs::read(exe) else { return None };
    [Family::Larp, Family::Darner, Family::Suspect, Family::Bogdy, Family::Victory]
        .into_iter()
        .find(|f| bytes_have(&bytes, &format!("{}DATA_DIR", f.prefix())))
}

/// A layer built from its source: `dir` or a folder above it is a Rust workspace or a git checkout (larp, VODKA as
/// AmericasLauncher installs it, `<repo>\target\release\vodka.exe`). Newer larp builds refuse to keep game data
/// anywhere inside that tree, so VI:MP's own data folder cannot be there.
pub fn in_source_tree(dir: &Path) -> bool {
    dir.ancestors().any(|d| d.join("Cargo.toml").is_file() || d.join(".git").exists())
}

/// The folder people mean for a program: the one above `bin` or `target\<profile>`, else its own.
fn root_of(exe: &Path) -> PathBuf {
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let is = |p: &Path, n: &str| p.file_name().is_some_and(|f| f.eq_ignore_ascii_case(n));
    if is(&dir, "bin") {
        return dir.parent().map(Path::to_path_buf).unwrap_or(dir);
    }
    if (is(&dir, "release") || is(&dir, "amd")) && dir.parent().is_some_and(|t| is(t, "target")) {
        return dir.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or(dir);
    }
    dir
}

/// Which family a program is: by its file name, else by its signature.
fn family_of_exe(exe: &Path) -> Option<Family> {
    let n = exe.file_name()?.to_string_lossy().to_ascii_lowercase();
    BUILDS.iter().find(|b| b.exes.contains(&n.as_str())).map(|b| b.family).or_else(|| family_by_signature(exe))
}

/// Finds the layer in `path` (its folder, or its program): the family asked for, else the first that is there
/// (larp, then Darner, then VIctory Suspect, VIctory Bogdy and VIctory).
pub fn detect(path: &Path, want: Option<Family>) -> Result<(Family, PathBuf, PathBuf), String> {
    if path.is_file() {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        if matches!(name.as_str(), "vodka-launcher.exe" | "vodka-continued-launcher.exe") {
            return Err(format!("{} is a launcher. Choose {} instead.", path.display(), name.replace("-launcher.exe", ".exe")));
        }
        if name.starts_with("americaslauncher") {
            let found = americas_launcher_layers();
            return Err(format!(
                "{} is AmericasLauncher, the launcher, not the game layer: choose the larp folder it installed{}",
                path.display(),
                found.first().map(|p| format!(" ({})", p.display())).unwrap_or_default()
            ));
        }
        let f = family_of_exe(path).ok_or_else(|| format!(
                "{} is not a game layer VI:MP knows: not larp (or a fork of it), VIctory, VIctory Bogdy, VIctory Suspect or Darner \
                 (for another layer, `vimp config runtime custom` with runtime_command and runtime_mods)",
                path.display()
            ))?;
        if want.is_some_and(|w| w != f && w != Family::Custom) {
            return Err(format!("{} is {}, not {}", path.display(), f.word(), want.unwrap().word()));
        }
        return Ok((f, root_of(path), path.to_path_buf()));
    }
    let order: Vec<Family> = match want {
        Some(f) => vec![f],
        None => vec![Family::Larp, Family::Darner, Family::Suspect, Family::Bogdy, Family::Victory],
    };
    for &f in &order {
        if let Some(exe) = find_exe(path, f) {
            return Ok((f, path.to_path_buf(), exe));
        }
    }
    if let Some((f, exe)) = find_by_signature(path, &order) {
        return Ok((f, path.to_path_buf(), exe));
    }
    Err(match want {
        Some(f) => format!(
            "{} has no {} nor another {} program (looked in bin\\, the folder and target\\release\\)",
            path.display(),
            f.exe_names().join(" or "),
            f.word()
        ),
        None => format!(
            "{} is not a game folder VI:MP knows: no larp (or a fork of it, such as VODKA or minixs), VIctory, \
             VIctory Bogdy, VIctory Suspect or Darner in it, its bin\\ or target\\release\\ (for another layer, \
             `vimp config runtime custom` with runtime_command and runtime_mods)",
            path.display()
        ),
    })
}

/// The builds on this PC, for the quick setup: `first` (asked for by name) leads, then the newest program. Looked
/// for in `known` (folders a build installs itself in) and in the folders of `dirs` whose name has a known build's
/// word ([`BUILDS`]: a new port there is looked for here too). A named folder that is not a build itself is a
/// wrapper around it (`C:\Vodka\vodka-win64`, or the folder a zip unpacks into): the folders in it are tried too.
/// Six at most.
pub fn scan(first: Option<&Path>, known: &[PathBuf], dirs: &[PathBuf]) -> Vec<Runtime> {
    let words: Vec<&str> = BUILDS.iter().flat_map(|b| b.words.iter().copied()).collect();
    let mut found: Vec<Runtime> = Vec::new();
    let mut add = |p: &Path| match Runtime::open(p, None, None, None) {
        Ok(rt) => {
            if !found.iter().any(|f| f.root == rt.root) {
                found.push(rt);
            }
            true
        }
        Err(_) => false,
    };
    for p in known {
        add(p);
    }
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for e in entries.flatten() {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            let p = e.path();
            if !words.iter().any(|w| n.contains(w)) || !p.is_dir() || add(&p) {
                continue;
            }
            let Ok(inner) = std::fs::read_dir(&p) else { continue };
            for sub in inner.flatten().map(|s| s.path()).filter(|s| s.is_dir()).take(32) {
                add(&sub);
            }
        }
    }
    let written = |rt: &Runtime| std::fs::metadata(&rt.exe).and_then(|m| m.modified()).ok();
    found.sort_by_key(|rt| std::cmp::Reverse(written(rt)));
    if let Some(rt) = first.and_then(|p| Runtime::open(p, None, None, None).ok()) {
        found.retain(|f| f.root != rt.root);
        found.insert(0, rt);
    }
    found.truncate(6);
    found
}

/// Whether `file` holds `needle` (ASCII or UTF-16): how we tell a larp with its own mods loader, and VI:MP's
/// loader from another xinput1_4.dll.
pub fn file_has(file: &Path, needle: &str) -> bool {
    std::fs::read(file).is_ok_and(|bytes| bytes_have(&bytes, needle))
}

/// Whether `bytes` hold `needle`, in ASCII or UTF-16.
fn bytes_have(bytes: &[u8], needle: &str) -> bool {
    let a = needle.as_bytes();
    let w: Vec<u8> = needle.bytes().flat_map(|b| [b, 0]).collect();
    bytes.windows(a.len()).any(|x| x == a) || bytes.windows(w.len()).any(|x| x == w.as_slice())
}

impl Runtime {
    /// The layer in `path` (a folder or a program). `want`: the family from config/`--runtime` (None: auto).
    pub fn open(path: &Path, want: Option<Family>, command: Option<String>, mods: Option<String>) -> Result<Runtime, String> {
        if want == Some(Family::Custom) {
            let command = command.filter(|c| !c.trim().is_empty()).ok_or("runtime custom needs runtime_command (e.g. `C:\\X\\x.exe run {game} --execute`)")?;
            let mods = mods.map(PathBuf::from).ok_or("runtime custom needs runtime_mods: the folder its mods load from")?;
            let exe = PathBuf::from(split_command(&command).first().cloned().unwrap_or_default());
            return Ok(Runtime { family: Family::Custom, root: path.to_path_buf(), exe, mods, loader: false, command: Some(command) });
        }
        let (family, root, exe) = detect(path, want)?;
        let exe_dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
        // A mods folder by the program: the one above bin\ or target\release\ (where larp's loader and VI:MP's
        // look first), else beside it.
        let by_exe = if root != exe_dir { exe_dir.parent().map(|p| p.join("mods")).unwrap_or_else(|| exe_dir.join("mods")) } else { exe_dir.join("mods") };
        let (mods, loader) = match family {
            // larp 1.3 and its forks load <root>\mods themselves (LARP_NO_MODS turns that off); an older one
            // needs VI:MP's loader, which loads the same folder.
            // VODKA loads only the `mods` beside vodka.exe, also where its program is in target\release\ (built
            // from source, as AmericasLauncher's sources\vodka): target\mods was never loaded, so the game played as
            // without VI:MP, a new game with its prologue.
            Family::Larp => {
                let vodka = exe.file_stem().is_some_and(|n| n.eq_ignore_ascii_case("vodka"));
                (if vodka { exe_dir.join("mods") } else { by_exe }, !file_has(&exe, "LARP_NO_MODS"))
            }
            Family::Darner => {
                let home = std::env::var_os("DARNER_HOME").map(PathBuf::from).filter(|p| p.is_dir());
                let local = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("darner"));
                (home.or(local).unwrap_or_else(|| root.clone()).join("mods"), false)
            }
            // The engine checks its own mods folder even under versions/<tag> or bin/.
            Family::Suspect => (exe_dir.join("mods"), false),
            Family::Victory => (by_exe, true),
            // VIctory Bogdy loads <exe_dir>\mods itself (BOGDY_NO_MODS turns it off, and it leaves .asi files to a ViceHook.dll when one is there).
            Family::Bogdy => (by_exe, !file_has(&exe, "BOGDY_NO_MODS")),
            Family::Custom => unreachable!(),
        };
        Ok(Runtime { family, root, exe, mods, loader, command: None })
    }

    /// The program's name without .exe, lower case: "larp", "vodka", "victory", "victory-amd"...
    pub fn variant(&self) -> String {
        self.exe.file_stem().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_else(|| self.family.word().into())
    }

    /// The build's name for people: a known build's ("VODKA", "VIctory Raptor"), else its program's and family's
    /// ("newfork (larp)") for a port VI:MP found by its signature.
    pub fn build_name(&self) -> String {
        match self.family {
            Family::Custom => "custom".into(),
            f => build_of(f, &self.exe, &self.root).map(|b| b.name.to_string()).unwrap_or_else(|| format!("{} ({})", self.variant(), f.name())),
        }
    }

    /// A short name for people: "larp · Larp", "VODKA · vodka-win64", "VIctory Raptor · VIctory-Raptor".
    pub fn label(&self) -> String {
        let folder = self.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| self.root.display().to_string());
        format!("{} · {folder}", self.build_name())
    }

    /// The layer's own name for a setting (`DATA_DIR` -> `LARP_DATA_DIR`); None when it has no such variable.
    pub fn var(&self, name: &str) -> Option<String> {
        match self.family {
            Family::Custom => None,
            Family::Victory if !matches!(name, "DATA_DIR" | "CACHE_DIR") => None,
            Family::Suspect if !matches!(
                name,
                "DATA_DIR" | "CACHE_DIR" | "DLSS_PATH" | "FSR_PATH" | "STREAMLINE_DIR" | "GAME_DIR" | "MNK_BINDINGS"
            ) => None,
            Family::Bogdy if !matches!(
                name,
                "DATA_DIR" | "CACHE_DIR" | "DLSS_PATH" | "FSR_PATH" | "SDL_PATH" | "GAME_DIR"
            ) => None,
            f => Some(format!("{}{name}", f.prefix())),
        }
    }

    /// The folder VODKA's own launcher gives vodka.exe (`paths.<key>` in %APPDATA%\app.skuza.vodka\
    /// launcher-config.json, else `<sub>` beside that file) when it exists: where VODKA players' saves,
    /// settings.ini and shader caches really are.
    fn vodka_launcher_dir(&self, key: &str, sub: &str) -> Option<PathBuf> {
        let home = self.vodka_launcher_home()?;
        let text = std::fs::read_to_string(home.join("launcher-config.json")).unwrap_or_default();
        json_string(&text, key).map(PathBuf::from).filter(|p| p.is_dir()).or_else(|| Some(home.join(sub)).filter(|p| p.is_dir()))
    }

    /// %APPDATA%\app.skuza.vodka, for VODKA only; Vodka-RDNA (VGLALALA's fork, also `vodka.exe`) has its own.
    fn vodka_launcher_home(&self) -> Option<PathBuf> {
        if self.variant() != "vodka" {
            return None;
        }
        let home = if self.is_vodka_rdna() { "app.vglalala.vodka-rdna" } else { "app.skuza.vodka" };
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join(home))
    }

    /// Vodka-RDNA keeps VODKA's program name: its folder's name tells it (`sources\vodka-rdna` in AmericasLauncher).
    fn is_vodka_rdna(&self) -> bool {
        self.variant() == "vodka" && self.root.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("vodka-rdna"))
    }

    // Resolve launch options separately from data and cache paths. Continued uses VODKA's launcher
    // preferences unless portable, but must never pick up the original build's save folder here.
    fn vodka_settings_home(&self) -> Option<PathBuf> {
        if matches!(self.variant().as_str(), "vodka" | "vodka-continued") {
            let bin = self.exe.parent()?;
            if bin.join("vodka-portable.txt").is_file() {
                return Some(bin.to_path_buf());
            }
            if self.variant() == "vodka-continued" {
                return Some(PathBuf::from(std::env::var_os("APPDATA")?).join("app.skuza.vodka"));
            }
        }
        self.vodka_launcher_home()
    }

    /// AmericasLauncher's config.json, when it installed this VODKA build: it leaves a state file in the
    /// folder, wherever that is. The config is two folders up (`<home>\sources\<id>`, also in a portable copy), else
    /// in %LOCALAPPDATA%\AmericasLauncher.
    fn americas_vodka_config(&self) -> Option<String> {
        if !matches!(self.variant().as_str(), "vodka" | "vodka-continued")
            || ![".launcher-source", ".al-release.txt"].iter().any(|f| self.root.join(f).is_file())
        {
            return None;
        }
        let beside = self.root.parent().and_then(Path::parent).map(|h| h.join("config.json"));
        let local = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("AmericasLauncher").join("config.json"));
        [beside, local].into_iter().flatten().find_map(|p| std::fs::read_to_string(p).ok())
    }

    /// Where AmericasLauncher keeps the `data` and `cache` of a VODKA it builds from source: the folder chosen there
    /// (`VodkaRoot`), else %LOCALAPPDATA%\larp. VODKA's own launcher may also be on the PC, with another set.
    fn americas_vodka_dir(&self, sub: &str) -> Option<PathBuf> {
        if self.variant() != "vodka" || self.is_vodka_rdna() {
            return None;
        }
        let root = json_string(&self.americas_vodka_config()?, "VodkaRoot")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("larp")))?;
        Some(root.join(sub)).filter(|d| d.is_dir())
    }

    /// %LOCALAPPDATA%\AmericasLauncher, for LarpCity / CNF builds.
    fn americas_launcher_home(&self) -> Option<PathBuf> {
        if self.family != Family::Larp || self.variant() == "vodka" {
            return None;
        }
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AmericasLauncher"))
    }

    /// Whether `self.root` is a CNF / LarpCity install managed by AmericasLauncher.
    fn is_americas_cnf(&self, cfg_text: &str) -> bool {
        let same_dir = |a: &Path, b: &Path| {
            let norm = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_ascii_lowercase();
            norm(a) == norm(b)
        };
        for key in ["CnfFolder", "CnfCommunityFolder", "CnfAmdFolder", "CnfGimzzyFolder"] {
            if let Some(dir) = json_string(cfg_text, key) {
                if same_dir(&self.root, Path::new(&dir)) {
                    return true;
                }
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local_p = PathBuf::from(local);
            if self.root.parent().is_some_and(|p| same_dir(p, &local_p))
                && self
                    .root
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().starts_with("cnf-larp"))
            {
                return true;
            }
        }
        false
    }

    /// What the player chose in the layer's own launcher or options.ini that its launcher hands to the program
    /// at each start, not through settings.ini: VODKA's launcher keeps output resolution and console profile in
    /// launcher-config.json (`launch.resolution`, `launch.console`) and passes them as `LARP_RESOLUTION` and
    /// `--console`; AmericasLauncher keeps LarpCity's console profile in `AmericasLauncher\config.json`
    /// (`OneClickCnfConsole`), and LarpCity's `launch.ps1` reads `<root>\options.ini` (`frame_rate`,
    /// `stream_budget`, `fsr_fg_version`). Started by VI:MP, the program never sees them and falls back to the
    /// title's saved output size (3840x2160 on Series X), so VI:MP passes them the same way.
    ///
    /// For VODKA, Vodka Continued and Vodka-RDNA installed by AmericasLauncher, its `ConsoleMode` and
    /// `Resolution` count, not those of VODKA's own launcher.
    pub fn launcher_choices(&self) -> LauncherChoices {
        if let Some(text) = self.americas_vodka_config() {
            let variant = self.variant();
            let runner = if self.is_vodka_rdna() { "vodka-rdna" } else { &variant };
            return LauncherChoices::from_americas_vodka(&text, runner);
        }
        if let Some(home) = self.vodka_settings_home() {
            return std::fs::read_to_string(home.join("launcher-config.json"))
                .ok()
                .map(|text| LauncherChoices::from_vodka(&text))
                .unwrap_or_default();
        }
        if self.family != Family::Larp {
            return LauncherChoices::default();
        }
        let mut choices = self
            .americas_launcher_home()
            .and_then(|home| std::fs::read_to_string(home.join("config.json")).ok())
            .filter(|text| self.is_americas_cnf(text))
            .map(|text| LauncherChoices::from_americas_cnf(&text))
            .unwrap_or_default();
        if let Ok(ini) = std::fs::read_to_string(self.root.join("options.ini")) {
            choices.merge_options_ini(&ini);
        }
        choices
    }

    pub fn suspect_home() -> Option<PathBuf> {
        std::env::var_os("VICTORY_SUSPECT_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("VIctorySuspect")))
            .filter(|p| p.is_absolute())
    }

    /// Order only actual installed folders. Never treat a tag from config.json as a path.
    pub fn suspect_versions(home: &Path) -> Vec<PathBuf> {
        let config = std::fs::read_to_string(home.join("launcher/config.json")).unwrap_or_default();
        let selected = json_string(&config, "selected").unwrap_or_default();
        let mut versions: Vec<_> = std::fs::read_dir(home.join("versions"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|dir| dir.join("victory-suspect.exe").is_file())
            .collect();
        versions.sort_by_key(|dir| !dir.file_name().is_some_and(|tag| tag == selected.as_str()));
        versions
    }

    /// The launcher's per-engine note takes priority over the folder name. The first
    /// 2.0.0-beta still used settings.ini, including when both generations are installed.
    fn suspect_toml(&self) -> bool {
        if self.family != Family::Suspect {
            return false;
        }
        let Some(dir) = self.exe.parent() else { return false };
        let note = std::fs::read_to_string(dir.join("suspect-install.json")).unwrap_or_default();
        match json_string(&note, "settings").as_deref() {
            Some("suspect.toml") => return true,
            Some("settings.ini") => return false,
            _ => {}
        }
        let tag = json_string(&note, "version").unwrap_or_else(|| dir.file_name().unwrap_or_default().to_string_lossy().into_owned());
        let version = tag.trim_start_matches('v').split("-local-").next().unwrap_or_default();
        version.starts_with("2.") && version != "2.0.0-beta"
    }

    fn suspect_cache(home: &Path) -> PathBuf {
        std::fs::read_to_string(home.join("cache-folder.txt"))
            .ok()
            .map(|s| PathBuf::from(s.trim()))
            .filter(|p| p.is_absolute() && p.file_name().is_some_and(|n| n == "suspect-cache") && p.parent().is_some_and(Path::is_dir))
            .unwrap_or_else(|| home.join("suspect-cache"))
    }

    /// VIctory Bogdy's base folder under `%LOCALAPPDATA%\VIctoryBogdy`.
    fn bogdy_home() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("VIctoryBogdy"))
    }

    /// Where the layer keeps its saves and settings when nothing says otherwise.
    pub fn default_data(&self) -> Option<PathBuf> {
        let local = || std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        match self.family {
            // larp's folder if it has one (VI:MP's test install), then VODKA's launcher's, else where larp and its
            // forks keep them by default (`vodka.exe config`).
            Family::Larp => Some(self.root.join("data"))
                .filter(|d| d.is_dir())
                .or_else(|| self.americas_vodka_dir("data"))
                .or_else(|| self.vodka_launcher_dir("dataDir", "data"))
                .or_else(|| local().map(|l| l.join("larp").join("data"))),
            Family::Suspect => Self::suspect_home().map(|h| h.join("data")),
            Family::Victory => local().map(|l| l.join("victory").join("data")),
            Family::Bogdy => Some(self.root.join("data"))
                .filter(|d| d.is_dir())
                .or_else(|| Self::bogdy_home().map(|h| h.join("data")).filter(|d| d.is_dir()))
                .or_else(|| local().map(|l| l.join("bogdy").join("data")).filter(|d| d.is_dir()))
                .or_else(|| Self::bogdy_home().map(|h| h.join("data"))),
            Family::Darner => local().map(|l| l.join("darner").join("data")),
            Family::Custom => None,
        }
    }

    pub fn default_cache(&self) -> Option<PathBuf> {
        let local = || std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        match self.family {
            Family::Larp => Some(self.root.join("cache"))
                .filter(|d| d.is_dir())
                .or_else(|| self.americas_vodka_dir("cache"))
                .or_else(|| self.vodka_launcher_dir("cacheDir", "cache"))
                .or_else(|| local().map(|l| l.join("larp").join("cache"))),
            Family::Suspect => Self::suspect_home().map(|h| {
                let cache = Self::suspect_cache(&h);
                if self.suspect_toml() { cache.with_file_name("suspect-cache-2") } else { cache }
            }),
            Family::Victory => local().map(|l| l.join("victory").join("cache")),
            Family::Bogdy => Some(self.root.join("cache"))
                .filter(|d| d.is_dir())
                .or_else(|| {
                    let home = Self::bogdy_home()?;
                    let note = std::fs::read_to_string(home.join("launcher-cache-dir.txt")).ok()?;
                    let chosen = PathBuf::from(note.trim());
                    (chosen.file_name().is_some_and(|n| n == "bogdy-cache") && chosen.is_dir()).then_some(chosen)
                })
                .or_else(|| Self::bogdy_home().map(|h| h.join("bogdy-cache")).filter(|d| d.is_dir()))
                .or_else(|| local().map(|l| l.join("bogdy").join("cache")).filter(|d| d.is_dir()))
                .or_else(|| Self::bogdy_home().map(|h| h.join("bogdy-cache"))),
            Family::Darner => local().map(|l| l.join("darner").join("cache-next")),
            Family::Custom => None,
        }
    }

    /// Freeroam without a save uses VI:MP's own data. A packaged larp keeps its portable layout;
    /// source builds need a profile outside the workspace because newer larp/VODKA rejects data in it.
    pub fn vimp_data(&self, player: &str) -> Result<PathBuf, String> {
        if self.family == Family::Larp && !in_source_tree(&self.root) {
            return Ok(self.root.join("vimp").join(player).join("data"));
        }
        let app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        #[cfg(target_os = "macos")]
        {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            self.macos_vimp_data(player, app_data, home)
        }
        #[cfg(not(target_os = "macos"))]
        {
            Ok(app_data
                .map(|l| l.join("ViMP").join(self.family.word()))
                .unwrap_or_else(|| self.root.join("vimp"))
                .join(player)
                .join("data"))
        }
    }

    #[cfg(target_os = "macos")]
    fn macos_vimp_data(&self, player: &str, app_data: Option<PathBuf>, home: Option<PathBuf>) -> Result<PathBuf, String> {
        let path = |base: PathBuf| base.join("ViMP").join(self.family.word()).join(player).join("data");
        // Honour an absolute override, including one from a launcher with its own data directory.
        if let Some(app_data) = app_data.filter(|p| p.is_absolute()) {
            return Ok(path(app_data));
        }
        let home = home.filter(|p| p.is_absolute()).ok_or("cannot find the macOS home folder; set LOCALAPPDATA to an absolute directory outside the runtime's workspace")?;
        let new = path(home.join("Library").join("Application Support"));
        if new.starts_with(&self.root) {
            return Err("the macOS data folder would be inside the runtime's workspace; set LOCALAPPDATA to an absolute directory outside it".into());
        }
        let old = self.root.join("vimp").join(player).join("data");
        let exists = |p: &Path| p.try_exists().map_err(|e| format!("cannot check {}: {e}", p.display()));
        if !exists(&new)? && (exists(&old)? || exists(&old.with_extension("made"))?) {
            return Err(format!(
                "an older VI:MP profile exists at {}; it has not been moved or changed. For a fresh profile, use another player name. To keep this one, back up and copy the profile folder outside the runtime's workspace, then use --save --data <copied data folder>. The default location for this player is {}.",
                old.display(),
                new.display(),
            ));
        }
        Ok(new)
    }

    /// The game the layer was pointed at: larp's game-dir.txt, Raptor's game-path.txt, VIctory Bogdy's
    /// game-folder.txt (or its launcher's config.json).
    /// larp's configure.cmd writes it with Windows PowerShell's `Set-Content -Encoding utf8`, which starts it with a
    /// byte order mark: not part of the path.
    pub fn known_game(&self) -> Option<PathBuf> {
        let from_entry = |raw: &str| -> Option<PathBuf> {
            let p = PathBuf::from(raw.trim_start_matches('\u{feff}').lines().next().unwrap_or("").trim().trim_matches('"'));
            if p.as_os_str().is_empty() {
                return None;
            }
            let exe = if p.is_dir() { p.join("game_scarlett_master.exe") } else { p };
            exe.is_file().then_some(exe)
        };
        for f in ["game-dir.txt", "game-path.txt", "game-folder.txt"] {
            let line = std::fs::read_to_string(self.root.join(f)).unwrap_or_default();
            if let Some(exe) = from_entry(&line) {
                return Some(exe);
            }
        }
        if matches!(self.family, Family::Bogdy | Family::Suspect) {
            let home = if self.family == Family::Suspect { Self::suspect_home() } else { Self::bogdy_home() };
            if let Some(cfg) = home.map(|h| h.join("launcher").join("config.json")) {
                let text = std::fs::read_to_string(cfg).unwrap_or_default();
                if let Some(dir) = json_string(&text, "game_dir") {
                    if let Some(exe) = from_entry(&dir) {
                        return Some(exe);
                    }
                }
            }
        }
        // Last: the game chosen in AmericasLauncher, which hands it to each build at start and writes no note beside it.
        let beside = self.root.parent().and_then(Path::parent).map(|h| h.join("config.json"));
        let local = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("AmericasLauncher").join("config.json"));
        [beside, local].into_iter().flatten().find_map(|cfg| {
            let text = std::fs::read_to_string(cfg).ok()?;
            ["GameExe", "GameFolder"].iter().find_map(|k| from_entry(&json_string(&text, k)?))
        })
    }

    /// The program and its arguments, as one Windows command line after the program.
    pub fn command_line(&self, game: &Path, console: &str, extra: &[String]) -> (PathBuf, String) {
        let q = |s: &str| if s.contains(' ') || s.is_empty() { format!("\"{s}\"") } else { s.to_string() };
        if let Some(cmd) = &self.command {
            let words = split_command(&cmd.replace("{game}", &format!("\"{}\"", game.display())));
            let mut args: Vec<String> = words.iter().skip(1).map(|w| q(w)).collect();
            args.extend(extra.iter().map(|e| q(e)));
            return (PathBuf::from(words.first().cloned().unwrap_or_default()), args.join(" "));
        }
        let mut args = format!("run \"{}\" --console series-{} --execute", game.display(), if console == "s" { "s" } else { "x" });
        let mut options = extra.iter().take_while(|s| s.as_str() != "--");
        if self.suspect_toml() && !options.any(|s| s == "--config" || s.starts_with("--config=")) {
            if let Some(file) = Self::suspect_home().map(|h| h.join("data/suspect.toml")).filter(|p| p.is_file()) {
                args.push_str(&format!(" --config \"{}\"", file.display()));
            }
        }
        for e in extra {
            args.push(' ');
            args.push_str(&q(e));
        }
        (self.exe.clone(), args)
    }
}

/// Splits a command line into words: spaces separate, double quotes group.
pub fn split_command(s: &str) -> Vec<String> {
    let (mut words, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// The game's own switch that skips the startup logos and intro movies (what larp's `series-x.cmd` and VODKA's
/// launcher pass). The game only looks at its first argument, so it must come right after `--`.
pub const SKIP_INTRO: &str = "-skipToIIS";

/// `extra` (more arguments for the layer's `run`) with `-skipToIIS` as the game's first argument: larp and its
/// forks hand what follows `--` to the game. Kept as it is when it is already there.
pub fn with_skip_intro(mut extra: Vec<String>) -> Vec<String> {
    match extra.iter().position(|a| a == "--") {
        Some(d) if extra.get(d + 1).is_some_and(|a| a == SKIP_INTRO) => {}
        Some(d) => extra.insert(d + 1, SKIP_INTRO.into()),
        None => extra.extend(["--".into(), SKIP_INTRO.into()]),
    }
    extra
}

/// See [`Runtime::launcher_choices`].
#[derive(Default, Debug, PartialEq, Eq)]
pub struct LauncherChoices {
    /// `WIDTHxHEIGHT`, as the layer reads it in `<PREFIX>RESOLUTION`; None for the launcher's "Default".
    pub resolution: Option<String>,
    /// VODKA's ultrawide mode, `<PREFIX>ULTRAWIDE=1` (AmericasLauncher offers it as a resolution).
    pub ultrawide: bool,
    /// "s" or "x".
    pub console: Option<String>,
    /// `launch.vsync`: on is `<PREFIX>VSYNC=1`, as VODKA's launcher passes it.
    pub vsync: Option<bool>,
    /// `launch.allowTearing`: off is `<PREFIX>NO_TEARING=1`.
    pub allow_tearing: Option<bool>,
    /// `options.ini` `frame_rate`, as `<PREFIX>FRAME_RATE`.
    pub frame_rate: Option<String>,
    /// `options.ini` `fsr_fg_version`, as `<PREFIX>FSR_FG_VERSION`.
    pub fsr_fg_version: Option<String>,
    /// `options.ini` `stream_budget` (MB), passed as `--stream-budget <n>`.
    pub stream_budget: Option<String>,
    /// VODKA's `launch.useMfgUnlocker` (Settings > Upscaling > Built-in MFG-Unlocker).
    pub use_mfg_unlocker: Option<bool>,
    /// VODKA's `launch.mfgUnlocker`: the player's own MFGUnlocker.dll; None for the one VODKA installs.
    pub mfg_unlocker: Option<String>,
}

/// `WIDTHxHEIGHT`, digits only.
fn is_size(r: &str) -> bool {
    r.split_once('x').is_some_and(|(w, h)| [w, h].iter().all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

fn parse_console_mode(s: &str) -> Option<String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "series-s" | "s" => Some("s".to_string()),
        "series-x" | "x" => Some("x".to_string()),
        _ => None,
    }
}

impl LauncherChoices {
    fn from_vodka(text: &str) -> Self {
        // Only the "launch" object: "paths" holds no such keys today, but a key of the same name elsewhere must
        // not be taken for it.
        let launch = text.find("\"launch\"").map(|at| &text[at..]).unwrap_or("");
        let resolution = json_string(launch, "resolution").map(|r| r.trim().to_ascii_lowercase()).filter(|r| is_size(r));
        let console = json_string(launch, "console").and_then(|c| parse_console_mode(&c));
        LauncherChoices {
            ultrawide: resolution.is_none() && json_bool(launch, "ultrawide") == Some(true),
            resolution,
            console,
            vsync: json_bool(launch, "vsync"),
            allow_tearing: json_bool(launch, "allowTearing"),
            use_mfg_unlocker: json_bool(launch, "useMfgUnlocker"),
            mfg_unlocker: json_string(launch, "mfgUnlocker").filter(|p| !p.trim().is_empty()),
            ..Default::default()
        }
    }

    /// The MFG-Unlocker DLL VODKA's launcher hands vodka.exe in `LARP_MFG_UNLOCKER` (what lets RTX 20/30/40 cards
    /// use DLSS frame generation): the player's own file, else `mfg\MFGUnlocker.dll` beside vodka.exe, as its
    /// runtime manager installs it. vodka.exe loads it only when that variable names it, so a game started without
    /// it falls back to FSR or no frame generation. None when the player turned it off or the file is not there.
    pub fn mfg_unlocker_dll(&self, exe_dir: &Path) -> Option<PathBuf> {
        if self.use_mfg_unlocker == Some(false) {
            return None;
        }
        let dll = match &self.mfg_unlocker {
            Some(own) => PathBuf::from(own),
            None => exe_dir.join("mfg").join("MFGUnlocker.dll"),
        };
        dll.is_file().then_some(dll)
    }

    /// Reads what AmericasLauncher starts `runner` ("vodka", "vodka-rdna") with: `ConsoleMode` ("s", "x", or "pro",
    /// which is Series X with settings it writes to settings.ini itself) and `Resolution` ("1920x1080", "default", or
    /// "ultrawide", VODKA's own ultrawide mode).
    fn from_americas_vodka(text: &str, runner: &str) -> Self {
        let of = |map: &str| {
            let at = text.find(&format!("\"{map}\""))? + map.len() + 2;
            let object = text[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('{')?;
            json_string(&object[..object.find('}')?], runner)
        };
        let resolution = of("Resolution").map(|r| r.trim().to_ascii_lowercase());
        LauncherChoices {
            console: of("ConsoleMode").and_then(|c| if c == "pro" { Some("x".into()) } else { parse_console_mode(&c) }),
            ultrawide: resolution.as_deref() == Some("ultrawide"),
            resolution: resolution.filter(|r| is_size(r)),
            ..Default::default()
        }
    }

    /// Reads LarpCity's console mode (`OneClickCnfConsole`) from AmericasLauncher's `config.json`.
    fn from_americas_cnf(text: &str) -> Self {
        let console = json_string(text, "OneClickCnfConsole").and_then(|c| parse_console_mode(&c));
        LauncherChoices { console, ..Default::default() }
    }

    /// Merges LarpCity's `options.ini` (`frame_rate`, `stream_budget`, `fsr_fg_version`), matching `bin\launch.ps1`.
    fn merge_options_ini(&mut self, text: &str) {
        for raw in text.lines() {
            let line = raw.split([';', '#']).next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_ascii_lowercase();
            if val.is_empty() || val == "default" {
                continue;
            }
            match key.as_str() {
                "frame_rate" if matches!(val.as_str(), "30" | "40" | "60" | "120" | "240") => {
                    self.frame_rate = Some(val);
                }
                "stream_budget"
                    if (1..=7).contains(&val.len())
                        && val.bytes().all(|b| b.is_ascii_digit())
                        && !val.starts_with('0') =>
                {
                    self.stream_budget = Some(val);
                }
                "fsr_fg_version"
                    if val.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) =>
                {
                    self.fsr_fg_version = Some(val);
                }
                _ => {}
            }
        }
    }

    /// The layer variables (by their common names) these choices become, as its launcher sets them: only the
    /// ones it sets, so the layer's default stays for the rest.
    pub fn vars(&self) -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        if let Some(r) = &self.resolution {
            v.push(("RESOLUTION", r.clone()));
        }
        if self.ultrawide {
            v.push(("ULTRAWIDE", "1".to_string()));
        }
        if self.vsync == Some(true) {
            v.push(("VSYNC", "1".to_string()));
        }
        if self.allow_tearing == Some(false) {
            v.push(("NO_TEARING", "1".to_string()));
        }
        if let Some(fps) = &self.frame_rate {
            v.push(("FRAME_RATE", fps.clone()));
        }
        if let Some(ver) = &self.fsr_fg_version {
            v.push(("FSR_FG_VERSION", ver.clone()));
        }
        v
    }
}

/// The first `"key": true|false` in a JSON text.
fn json_bool(text: &str, key: &str) -> Option<bool> {
    let at = text.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = text[at..].trim_start().strip_prefix(':')?.trim_start();
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

/// The first `"key": "value"` string in a JSON text, unescaped (enough for a path in a launcher's config).
fn json_string(text: &str, key: &str) -> Option<String> {
    let at = text.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = text[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let (mut out, mut chars) = (String::new(), rest.chars());
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out).filter(|s| !s.is_empty()),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                // .NET writes every letter outside ASCII, and ' & +, as \uXXXX.
                'u' => {
                    let mut unit = || u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).ok();
                    let first = unit()?;
                    let mut units = vec![first];
                    if (0xD800..0xDC00).contains(&first) {
                        chars.by_ref().take(2).for_each(drop);
                        units.push(u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).ok()?);
                    }
                    out.push_str(&String::from_utf16_lossy(&units));
                }
                o => out.push(o),
            },
            c => out.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_launcher_path() {
        let t = r#"{ "paths": { "gameDir": "C:\\G", "dataDir" : "C:\\Users\\x\\AppData\\Roaming\\app.skuza.vodka\\data", "bindings": "" } }"#;
        assert_eq!(json_string(t, "dataDir").as_deref(), Some(r"C:\Users\x\AppData\Roaming\app.skuza.vodka\data"));
        assert_eq!(json_string(t, "bindings"), None);
        assert_eq!(json_string(t, "cacheDir"), None);
    }

    #[test]
    fn reads_vodka_launch_choices() {
        let t = r#"{ "paths": { "dataDir": "C:\\d" }, "launch": { "console": "series-s", "resolution": "1920x1080", "skipIntro": true } }"#;
        let c = LauncherChoices::from_vodka(t);
        assert_eq!(c.resolution.as_deref(), Some("1920x1080"));
        assert_eq!(c.console.as_deref(), Some("s"));
        assert_eq!((c.vsync, c.allow_tearing), (None, None));
        assert_eq!(c.vars(), vec![("RESOLUTION", "1920x1080".to_string())]);
        let t = r#"{ "launch": { "console": "series-x", "resolution": "default", "allowTearing": false, "vsync": true } }"#;
        let c = LauncherChoices::from_vodka(t);
        assert_eq!((c.resolution.as_deref(), c.console.as_deref()), (None, Some("x")));
        assert_eq!(c.vars(), vec![("VSYNC", "1".to_string()), ("NO_TEARING", "1".to_string())]);
        let c = LauncherChoices::from_vodka(r#"{ "launch": { "allowTearing": true, "vsync": false } }"#);
        assert_eq!((c.vsync, c.allow_tearing), (Some(false), Some(true)));
        assert!(c.vars().is_empty());
        assert_eq!(LauncherChoices::from_vodka(r#"{ "launch": { "resolution": "" } }"#), LauncherChoices::default());
        assert_eq!(LauncherChoices::from_vodka("not json"), LauncherChoices::default());
    }

    #[test]
    fn finds_vodka_mfg_unlocker() {
        let dir = tmp("vodka-mfg");
        let own = dir.join("own.dll");
        std::fs::write(&own, b"dll").unwrap();
        let on = LauncherChoices::from_vodka(r#"{ "launch": { "useMfgUnlocker": true, "mfgUnlocker": "" } }"#);
        assert_eq!((on.use_mfg_unlocker, on.mfg_unlocker.as_deref()), (Some(true), None));
        // Not installed yet: nothing to pass.
        assert_eq!(on.mfg_unlocker_dll(&dir), None);
        std::fs::create_dir_all(dir.join("mfg")).unwrap();
        std::fs::write(dir.join("mfg").join("MFGUnlocker.dll"), b"dll").unwrap();
        assert_eq!(on.mfg_unlocker_dll(&dir), Some(dir.join("mfg").join("MFGUnlocker.dll")));
        // An older launcher-config.json without the key: VODKA's default is on.
        assert!(LauncherChoices::from_vodka(r#"{ "launch": {} }"#).mfg_unlocker_dll(&dir).is_some());
        let off = LauncherChoices::from_vodka(r#"{ "launch": { "useMfgUnlocker": false } }"#);
        assert_eq!(off.mfg_unlocker_dll(&dir), None);
        let text = format!(r#"{{ "launch": {{ "useMfgUnlocker": true, "mfgUnlocker": "{}" }} }}"#, own.display().to_string().replace('\\', "\\\\"));
        assert_eq!(LauncherChoices::from_vodka(&text).mfg_unlocker_dll(&dir), Some(own));
        // The unlocker is not one of the settings variables: it goes in on its own, with the file's path.
        assert!(on.vars().is_empty());
    }

    #[test]
    fn reads_americas_cnf_and_options_ini() {
        let cfg = r#"{ "CnfSelected": "Community", "OneClickCnfConsole": "s", "CnfCommunityFolder": "" }"#;
        let mut c = LauncherChoices::from_americas_cnf(cfg);
        assert_eq!(c.console.as_deref(), Some("s"));
        c.merge_options_ini("; comment\nframe_rate = 60\nstream_budget = 2000\nfsr_fg_version = 3.1\n");
        assert_eq!(c.stream_budget.as_deref(), Some("2000"));
        assert_eq!(c.vars(), vec![("FRAME_RATE", "60".to_string()), ("FSR_FG_VERSION", "3.1".to_string())]);

        let mut d = LauncherChoices::from_americas_cnf(r#"{ "OneClickCnfConsole": "x" }"#);
        d.merge_options_ini("frame_rate = default\nstream_budget = default\nfsr_fg_version = default\n");
        assert_eq!(d.console.as_deref(), Some("x"));
        assert_eq!(d.stream_budget, None);
        assert!(d.vars().is_empty());
    }

    #[test]
    fn reads_americas_vodka_choices() {
        let cfg = r#"{ "Resolution": { "vodka": "1920x1080", "vodka-rdna": "ultrawide" }, "SeriesS": {},
            "ConsoleMode": { "kovak": "x", "vodka": "s", "vodka-rdna": "pro" }, "vodka": "9x9" }"#;
        let c = LauncherChoices::from_americas_vodka(cfg, "vodka");
        assert_eq!((c.resolution.as_deref(), c.console.as_deref(), c.ultrawide), (Some("1920x1080"), Some("s"), false));
        let c = LauncherChoices::from_americas_vodka(cfg, "vodka-rdna");
        assert_eq!((c.resolution.as_deref(), c.console.as_deref()), (None, Some("x")));
        assert_eq!(c.vars(), vec![("ULTRAWIDE", "1".to_string())]);
        // Nothing chosen for this runner: the layer's own defaults, not another runner's choice.
        let c = LauncherChoices::from_americas_vodka(r#"{ "ConsoleMode": {}, "Resolution": { "vodka": "default" }, "X": { "vodka": "s" } }"#, "vodka");
        assert_eq!(c, LauncherChoices::default());
    }

    #[test]
    fn americas_vodka_uses_its_own_config_and_folders() {
        // A portable AmericasLauncher: config.json two folders above the runner's.
        let home = tmp("americas-vodka");
        let own = home.join("own");
        std::fs::create_dir_all(own.join("data")).unwrap();
        let cfg = format!(r#"{{ "VodkaRoot": "{}", "ConsoleMode": {{ "vodka": "s" }} }}"#, own.display().to_string().replace('\\', "\\\\"));
        std::fs::write(home.join("config.json"), cfg).unwrap();
        for id in ["vodka", "vodka-rdna"] {
            let release = home.join("sources").join(id).join("target").join("release");
            std::fs::create_dir_all(&release).unwrap();
            std::fs::write(release.join("vodka.exe"), b"LARP_NO_MODS").unwrap();
        }
        let open = |id: &str| Runtime::open(&home.join("sources").join(id), None, None, None).unwrap();
        // Not AmericasLauncher's (no state file): its config says nothing about it.
        assert_eq!(open("vodka").americas_vodka_config(), None);
        std::fs::write(home.join("sources").join("vodka").join(".launcher-source"), b"tag=v0.8.1").unwrap();
        let vodka = open("vodka");
        assert_eq!(vodka.launcher_choices().console.as_deref(), Some("s"));
        assert_eq!(vodka.default_data(), Some(own.join("data")));
        // Vodka-RDNA has its own folder in %APPDATA%, and never takes VODKA's.
        let rdna = open("vodka-rdna");
        assert!(rdna.is_vodka_rdna() && !vodka.is_vodka_rdna());
        assert_eq!(rdna.americas_vodka_dir("data"), None);
        if let Some(h) = rdna.vodka_launcher_home() {
            assert!(h.ends_with("app.vglalala.vodka-rdna"));
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn continued_uses_its_own_americas_choices_and_engine() {
        let home = tmp("continued");
        let dir = home.join("sources/vodka-continued");
        std::fs::create_dir_all(&dir).unwrap();
        let launcher = dir.join("vodka-continued-launcher.exe");
        std::fs::write(&launcher, b"LARP_DATA_DIR").unwrap();
        assert!(detect(&dir, None).is_err());
        assert!(detect(&launcher, None).unwrap_err().contains("vodka-continued.exe"));
        let exe = dir.join("vodka-continued.exe");
        std::fs::write(&exe, b"LARP_NO_MODS").unwrap();
        std::fs::write(dir.join(".al-release.txt"), "tag=vodka-continued-1.1.2").unwrap();
        let config = home.join("config.json");
        std::fs::write(&config, r#"{"Resolution":{"vodka":"2560x1440","vodka-continued":"1920x1080"},
            "ConsoleMode":{"vodka":"s","vodka-continued":"pro"}}"#).unwrap();
        for path in [&dir, &exe] {
            let rt = Runtime::open(path, None, None, None).unwrap();
            assert_eq!(rt.exe, exe);
            assert_eq!(rt.build_name(), "Vodka Continued");
            assert_eq!(rt.var("RESOLUTION").as_deref(), Some("LARP_RESOLUTION"));
            let c = rt.launcher_choices();
            assert_eq!(c.console.as_deref(), Some("x"));
            assert_eq!(c.vars(), vec![("RESOLUTION", "1920x1080".into())]);
            assert_eq!(rt.americas_vodka_dir("data"), None);
        }
        let rt = Runtime::open(&dir, None, None, None).unwrap();
        std::fs::write(&config, r#"{"Resolution":{"vodka":"2560x1440"}}"#).unwrap();
        assert_eq!(rt.launcher_choices(), LauncherChoices::default());
        std::fs::write(&config, r#"{"Resolution":{"vodka-continued":"ultrawide"}}"#).unwrap();
        assert_eq!(rt.launcher_choices().vars(), vec![("ULTRAWIDE", "1".into())]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn portable_vodka_launch_settings_stay_beside_each_exe() {
        let home = tmp("portable-vodka");
        for name in ["vodka.exe", "vodka-continued.exe"] {
            let dir = home.join(name.trim_end_matches(".exe"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), b"LARP_NO_MODS").unwrap();
            std::fs::write(dir.join("vodka-portable.txt"), "").unwrap();
            let config = dir.join("launcher-config.json");
            let rt = Runtime::open(&dir, None, None, None).unwrap();
            std::fs::write(&config, r#"{"launch":{"resolution":"3440x1440","ultrawide":true}}"#).unwrap();
            assert_eq!(rt.launcher_choices().vars(), vec![("RESOLUTION", "3440x1440".into())]);
            std::fs::write(&config, r#"{"launch":{"resolution":"auto","ultrawide":true}}"#).unwrap();
            assert_eq!(rt.launcher_choices().vars(), vec![("ULTRAWIDE", "1".into())]);
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vimp-rt-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn suspect_uses_the_engine_and_its_own_paths() {
        let home = tmp("suspect");
        let launcher = home.join("VIctory-Suspect-Launcher.exe");
        std::fs::write(&launcher, b"SUSPECT_DATA_DIR").unwrap();
        assert!(detect(&launcher, None).is_err());
        assert!(detect(&home, None).is_err());
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("victory-suspect.exe");
        std::fs::write(&exe, b"SUSPECT_DATA_DIR BOGDY_DATA_DIR").unwrap();
        assert_eq!(family_by_signature(&exe), Some(Family::Suspect));
        let rt = Runtime::open(&home, None, None, None).unwrap();
        assert_eq!(rt.build_name(), "VIctory Suspect");
        assert_eq!(rt.family, Family::parse("victory-suspect").unwrap().unwrap());
        assert_eq!(rt.var("DATA_DIR").as_deref(), Some("SUSPECT_DATA_DIR"));
        assert_eq!(rt.mods, bin.join("mods"));
        assert!(!rt.loader);
        assert!(rt.family.has_dlss_path());
        let choice = home.join("cache-folder.txt");
        std::fs::write(&choice, "relative/suspect-cache").unwrap();
        assert_eq!(Runtime::suspect_cache(&home), home.join("suspect-cache"));
        let selected = bin.join("suspect-cache");
        std::fs::write(&choice, selected.to_str().unwrap()).unwrap();
        assert_eq!(Runtime::suspect_cache(&home), selected);
        assert!(!rt.suspect_toml());
        let versions = home.join("versions");
        for name in ["v1.2.0", "v2.0.0-beta", "v2.0.0", "v2.0.1"] {
            let folder = versions.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("victory-suspect.exe"), b"stub").unwrap();
            let installed = Runtime::open(&folder, None, None, None).unwrap();
            assert_eq!(installed.suspect_toml(), matches!(name, "v2.0.0" | "v2.0.1"));
        }
        std::fs::create_dir_all(home.join("launcher")).unwrap();
        std::fs::write(home.join("launcher/config.json"), r#"{"selected":"v2.0.0"}"#).unwrap();
        let ordered = Runtime::suspect_versions(&home);
        assert_eq!(ordered.len(), 4);
        assert_eq!(ordered[0], versions.join("v2.0.0"));
        std::fs::write(ordered[0].join("suspect-install.json"), r#"{"settings":"settings.ini"}"#).unwrap();
        assert!(!Runtime::open(&ordered[0], None, None, None).unwrap().suspect_toml());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn vimp_data_stays_out_of_a_source_tree() {
        // An unpacked larp: VI:MP's data in its folder, as before.
        let larp = tmp("larp-zip");
        std::fs::create_dir_all(larp.join("bin")).unwrap();
        std::fs::write(larp.join("bin").join("larp.exe"), b"..L\0A\0R\0P\0_\0N\0O\0_\0M\0O\0D\0S\0..").unwrap();
        let rt = Runtime::open(&larp, None, None, None).unwrap();
        assert!(!in_source_tree(&rt.root));
        assert_eq!(rt.vimp_data("Alex").unwrap(), larp.join("vimp").join("Alex").join("data"));

        // VODKA built from its source (AmericasLauncher): the program in target\release under a Rust workspace.
        // larp refuses game data inside that tree, so VI:MP's goes to %LOCALAPPDATA%\ViMP\larp.
        let repo = tmp("vodka-src");
        std::fs::create_dir_all(repo.join("target").join("release")).unwrap();
        std::fs::write(repo.join("Cargo.toml"), "[workspace]").unwrap();
        std::fs::write(repo.join("target").join("release").join("vodka.exe"), b"..L\0A\0R\0P\0_\0D\0A\0T\0A\0_\0D\0I\0R\0..").unwrap();
        let rt = Runtime::open(&repo, None, None, None).unwrap();
        assert_eq!(rt.family, Family::Larp);
        assert!(in_source_tree(&rt.root));
        let data = rt.vimp_data("Alex").unwrap();
        assert!(!data.starts_with(&repo), "{}", data.display());
        assert!(data.ends_with(Path::new("ViMP").join("larp").join("Alex").join("data")), "{}", data.display());

        // A git checkout without a workspace file at its top counts too.
        let git = tmp("larp-git");
        std::fs::create_dir_all(git.join(".git")).unwrap();
        assert!(in_source_tree(&git.join("bin")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_source_profiles_use_application_support_and_do_not_move_old_data() {
        let repo = tmp("vodka-old-profile");
        std::fs::create_dir_all(repo.join("target/release")).unwrap();
        std::fs::write(repo.join("Cargo.toml"), "[workspace]").unwrap();
        std::fs::write(repo.join("target/release/vodka.exe"), b"..L\0A\0R\0P\0_\0D\0A\0T\0A\0_\0D\0I\0R\0..").unwrap();
        let rt = Runtime::open(&repo, None, None, None).unwrap();
        let home = tmp("vodka-profile-home");
        let new = home.join("Library/Application Support/ViMP/larp/Alex/data");
        let old = repo.join("vimp/Alex/data");
        let explicit = home.join("override");
        assert_eq!(rt.macos_vimp_data("Alex", None, Some(home.clone())).unwrap(), new);
        assert_eq!(rt.macos_vimp_data("Alex", Some(explicit.clone()), None).unwrap(), explicit.join("ViMP/larp/Alex/data"));
        assert!(rt.macos_vimp_data("Alex", None, None).is_err());
        assert!(rt.macos_vimp_data("Alex", None, Some(repo.clone())).is_err());
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("Player~bb"), "previous profile").unwrap();
        std::fs::write(old.with_extension("made"), "previous source").unwrap();
        let err = rt.macos_vimp_data("Alex", None, Some(home.clone())).unwrap_err();
        assert!(err.contains(&*old.to_string_lossy()) && err.contains(&*new.to_string_lossy()) && err.contains("--save --data"));
        assert!(!new.exists());
        assert_eq!(std::fs::read_to_string(old.join("Player~bb")).unwrap(), "previous profile");
        assert_eq!(std::fs::read_to_string(old.with_extension("made")).unwrap(), "previous source");
        // An already selected new profile takes precedence, with the old one untouched.
        std::fs::create_dir_all(&new).unwrap();
        assert_eq!(rt.macos_vimp_data("Alex", None, Some(home)).unwrap(), new);
        assert!(old.join("Player~bb").is_file());
    }

    #[test]
    fn names_each_build() {
        let name = |family, exe: &str, root: &str| build_of(family, Path::new(exe), Path::new(root)).map(|b| b.name);
        assert_eq!(name(Family::Larp, "C:/G/Larp/bin/larp.exe", "C:/G/Larp"), Some("larp"));
        assert_eq!(name(Family::Larp, "C:/G/larp-amd/bin/larp.exe", "C:/G/larp-amd"), Some("larp-amd"));
        assert_eq!(name(Family::Larp, "C:/G/GIMZZY-larp/bin/larp.exe", "C:/G/GIMZZY-larp"), Some("GIMZZY"));
        assert_eq!(name(Family::Larp, "C:/G/vodka-win64/vodka.exe", "C:/G/vodka-win64"), Some("VODKA"));
        assert_eq!(name(Family::Victory, "C:/G/VIctory-Raptor/victory.exe", "C:/G/VIctory-Raptor"), Some("VIctory Raptor"));
        assert_eq!(name(Family::Victory, "C:/G/VIctory/victory.exe", "C:/G/VIctory"), Some("VIctory"));
        assert_eq!(name(Family::Bogdy, "C:/G/VIctory Bogdy/victory-amd.exe", "C:/G/VIctory Bogdy"), Some("VIctory Bogdy"));
        assert_eq!(name(Family::Larp, "C:/G/x/newfork.exe", "C:/G/x"), None);
        // Every program name belongs to one build only, so a program's name alone says its family.
        let mut seen = std::collections::HashSet::new();
        assert!(BUILDS.iter().flat_map(|b| b.exes.iter()).all(|e| seen.insert(*e)));
        assert_eq!(Family::Larp.exe_names(), ["larp.exe", "vodka-continued.exe", "vodka.exe", "minixs.exe"]);
    }

    #[test]
    fn americas_launcher_is_not_the_layer() {
        // AmericasLauncher starts LarpCity's larp, so it holds LARP_DATA_DIR too; in the game's folder it was
        // taken for the layer and Windows refused to start it (os error 740).
        let dir = tmp("americas");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("AmericasLauncher.exe"), b"..LARP_DATA_DIR..").unwrap();
        assert!(detect(&dir, None).is_err());
        let err = detect(&dir.join("AmericasLauncher.exe"), None).unwrap_err();
        assert!(err.contains("not the game layer"), "{err}");
        // A larp beside it is still found.
        std::fs::write(dir.join("larp.exe"), b"..LARP_DATA_DIR..").unwrap();
        assert_eq!(detect(&dir, None).unwrap().2, dir.join("larp.exe"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scans_wrapper_folders_newest_first() {
        let pc = tmp("scan");
        // C:\Vodka\vodka-win64\vodka.exe: the named folder only wraps the build.
        let vodka = pc.join("Vodka").join("vodka-win64");
        std::fs::create_dir_all(&vodka).unwrap();
        std::fs::write(vodka.join("vodka.exe"), b"..LARP_NO_MODS..").unwrap();
        std::fs::create_dir_all(pc.join("Vodka").join("notes")).unwrap();
        let larp = pc.join("Larp");
        std::fs::create_dir_all(larp.join("bin")).unwrap();
        std::fs::write(larp.join("bin").join("larp.exe"), b"old").unwrap();
        // A folder without a build's word in its name is not opened.
        std::fs::create_dir_all(pc.join("Other")).unwrap();
        std::fs::write(pc.join("Other").join("victory.exe"), b"x").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
        std::fs::File::options().write(true).open(larp.join("bin").join("larp.exe")).unwrap().set_modified(old).unwrap();

        let roots = |f: Vec<Runtime>| f.into_iter().map(|rt| rt.root).collect::<Vec<_>>();
        assert_eq!(roots(scan(None, &[], &[pc.clone()])), [vodka.clone(), larp.clone()]);
        // The one asked for by name leads, once.
        assert_eq!(roots(scan(Some(&larp), &[], &[pc.clone()])), [larp.clone(), vodka.clone()]);
        let _ = std::fs::remove_dir_all(&pc);
    }

    #[test]
    fn finds_each_layout() {
        let larp = tmp("larp");
        std::fs::create_dir_all(larp.join("bin")).unwrap();
        std::fs::write(larp.join("bin").join("larp.exe"), b"..L\0A\0R\0P\0_\0N\0O\0_\0M\0O\0D\0S\0..").unwrap();
        let rt = Runtime::open(&larp, None, None, None).unwrap();
        assert_eq!(rt.family, Family::Larp);
        assert_eq!(rt.mods, larp.join("mods"));
        assert!(!rt.loader, "larp with its own loader");
        assert_eq!(rt.var("UPSCALER").as_deref(), Some("LARP_UPSCALER"));

        // An older larp, without the loader: VI:MP's goes in bin\.
        std::fs::write(larp.join("bin").join("larp.exe"), b"old").unwrap();
        assert!(Runtime::open(&larp, None, None, None).unwrap().loader);

        // Picking the program itself gives the same folder.
        let rt = Runtime::open(&larp.join("bin").join("larp.exe"), None, None, None).unwrap();
        assert_eq!(rt.root, larp);

        let vic = tmp("victory");
        std::fs::create_dir_all(vic.join("target").join("release")).unwrap();
        std::fs::write(vic.join("target").join("release").join("victory.exe"), b"x").unwrap();
        let rt = Runtime::open(&vic, None, None, None).unwrap();
        assert_eq!(rt.family, Family::Victory);
        assert!(rt.loader);
        assert_eq!(rt.mods, vic.join("target").join("mods"));
        assert_eq!(rt.var("UPSCALER"), None);
        assert_eq!(rt.var("DATA_DIR").as_deref(), Some("VICTORY_DATA_DIR"));
        assert!(Runtime::open(&vic, Some(Family::Larp), None, None).is_err());

        let flat = tmp("flat");
        std::fs::write(flat.join("victory.exe"), b"x").unwrap();
        let rt = Runtime::open(&flat, None, None, None).unwrap();
        assert_eq!(rt.root, flat);
        assert_eq!(rt.mods, flat.join("mods"));

        // VODKA: vodka.exe alone in its folder, mods beside it.
        let vodka = tmp("vodka");
        std::fs::write(vodka.join("vodka.exe"), b"..LARP_NO_MODS..").unwrap();
        let rt = Runtime::open(&vodka, None, None, None).unwrap();
        assert_eq!(rt.family, Family::Larp);
        assert_eq!(rt.mods, vodka.join("mods"));
        assert!(!rt.loader);
        assert!(rt.label().starts_with("VODKA · "));
        assert_eq!(Runtime::open(&vodka.join("vodka.exe"), None, None, None).unwrap().root, vodka);
        let _ = std::fs::remove_dir_all(&vodka);

        // VODKA built from source (AmericasLauncher's sources\vodka): target\release\vodka.exe loads the mods beside it.
        let src = tmp("vodka-target");
        std::fs::create_dir_all(src.join("target").join("release")).unwrap();
        std::fs::write(src.join("target").join("release").join("vodka.exe"), b"..LARP_NO_MODS..").unwrap();
        let rt = Runtime::open(&src, None, None, None).unwrap();
        assert_eq!(rt.family, Family::Larp);
        assert_eq!(rt.exe, src.join("target").join("release").join("vodka.exe"));
        assert_eq!(rt.mods, src.join("target").join("release").join("mods"));
        let _ = std::fs::remove_dir_all(&src);

        // A larp fork with a name VI:MP does not know: found by its signature, beside the other programs.
        let fork = tmp("fork");
        std::fs::create_dir_all(fork.join("bin")).unwrap();
        std::fs::write(fork.join("bin").join("game_scarlett_master.exe"), b"..LARP_DATA_DIR..").unwrap();
        std::fs::write(fork.join("bin").join("helper.exe"), b"nothing").unwrap();
        std::fs::write(fork.join("bin").join("newfork.exe"), b"..L\0A\0R\0P\0_\0D\0A\0T\0A\0_\0D\0I\0R\0..LARP_NO_MODS..").unwrap();
        let rt = Runtime::open(&fork, None, None, None).unwrap();
        assert_eq!(rt.family, Family::Larp);
        assert_eq!(rt.exe, fork.join("bin").join("newfork.exe"));
        assert_eq!(rt.root, fork);
        assert_eq!(rt.mods, fork.join("mods"));
        assert!(!rt.loader);
        assert_eq!(rt.variant(), "newfork");
        assert!(Runtime::open(&fork, Some(Family::Larp), None, None).is_ok());
        assert!(Runtime::open(&fork, Some(Family::Victory), None, None).is_err());
        // Picking it by hand gives the same.
        let rt = Runtime::open(&fork.join("bin").join("newfork.exe"), None, None, None).unwrap();
        assert_eq!((rt.family, rt.root.clone()), (Family::Larp, fork.clone()));
        // A program that is no layer is refused.
        assert!(Runtime::open(&fork.join("bin").join("helper.exe"), None, None, None).is_err());
        let _ = std::fs::remove_dir_all(&fork);

        // A larp fork that kept VIctory's names inside is still larp; a VIctory Bogdy fork is Bogdy; a VIctory fork is VIctory.
        let both = tmp("both");
        std::fs::write(both.join("x.exe"), b"VICTORY_DATA_DIR LARP_DATA_DIR").unwrap();
        assert_eq!(Runtime::open(&both, None, None, None).unwrap().family, Family::Larp);
        std::fs::write(both.join("x.exe"), b"VICTORY_DATA_DIR BOGDY_DATA_DIR").unwrap();
        assert_eq!(Runtime::open(&both, None, None, None).unwrap().family, Family::Bogdy);
        std::fs::write(both.join("x.exe"), b"VICTORY_DATA_DIR").unwrap();
        assert_eq!(Runtime::open(&both, None, None, None).unwrap().family, Family::Victory);
        let _ = std::fs::remove_dir_all(&both);

        // VIctory Bogdy: victory-amd.exe with its own mods loader (BOGDY_NO_MODS), BOGDY_* vars and game-folder.txt.
        let bogdy = tmp("bogdy");
        std::fs::write(bogdy.join("victory-amd.exe"), b"..BOGDY_DATA_DIR..BOGDY_NO_MODS..").unwrap();
        let game = bogdy.join("game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("game_scarlett_master.exe"), b"x").unwrap();
        std::fs::write(bogdy.join("game-folder.txt"), game.display().to_string()).unwrap();
        let rt = Runtime::open(&bogdy, None, None, None).unwrap();
        assert_eq!(rt.family, Family::Bogdy);
        assert!(!rt.loader);
        assert_eq!(rt.mods, bogdy.join("mods"));
        assert_eq!(rt.var("DATA_DIR").as_deref(), Some("BOGDY_DATA_DIR"));
        assert_eq!(rt.var("CACHE_DIR").as_deref(), Some("BOGDY_CACHE_DIR"));
        assert_eq!(rt.var("FSR_PATH").as_deref(), Some("BOGDY_FSR_PATH"));
        assert_eq!(rt.known_game(), Some(game.join("game_scarlett_master.exe")));
        assert_eq!(Runtime::open(&bogdy.join("victory-amd.exe"), None, None, None).unwrap().root, bogdy);
        let _ = std::fs::remove_dir_all(&bogdy);

        assert!(Runtime::open(&tmp("empty"), None, None, None).is_err());
        for d in [larp, vic, flat] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// AmericasLauncher keeps the game's path in its config.json only: Connect said "game_scarlett_master.exe not found".
    #[test]
    fn known_game_from_americas_launcher() {
        let home = tmp("americas-game");
        let release = home.join("sources").join("vodka");
        let game = home.join("Juegos \u{f1}").join("game");
        std::fs::create_dir_all(&release).unwrap();
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(release.join("vodka.exe"), b"LARP_NO_MODS").unwrap();
        std::fs::write(game.join("game_scarlett_master.exe"), b"x").unwrap();
        // As .NET writes it.
        let json = |p: &Path| p.display().to_string().replace('\\', "\\\\").replace('\u{f1}', "\\u00f1");
        let rt = Runtime::open(&release, None, None, None).unwrap();
        for cfg in [
            format!(r#"{{ "GameFolder": "{}", "GameExe": "{}" }}"#, json(&game), json(&game.join("game_scarlett_master.exe"))),
            format!(r#"{{ "GameFolder": "{}", "GameExe": "" }}"#, json(&game)),
        ] {
            std::fs::write(home.join("config.json"), cfg).unwrap();
            assert_eq!(rt.known_game(), Some(game.join("game_scarlett_master.exe")));
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn known_game_with_a_byte_order_mark() {
        let dir = tmp("bom");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin").join("larp.exe"), b"x").unwrap();
        let game = dir.join("game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("game_scarlett_master.exe"), b"x").unwrap();
        // As larp's configure.ps1 writes it (Windows PowerShell 5.1, Set-Content -Encoding utf8).
        std::fs::write(dir.join("game-dir.txt"), format!("\u{feff}{}\r\n", game.display())).unwrap();
        let rt = Runtime::open(&dir, None, None, None).unwrap();
        assert_eq!(rt.known_game(), Some(game.join("game_scarlett_master.exe")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn command_lines() {
        let rt = Runtime { family: Family::Larp, root: "C:\\L".into(), exe: "C:\\L\\bin\\larp.exe".into(), mods: "C:\\L\\mods".into(), loader: false, command: None };
        let (exe, args) = rt.command_line(Path::new("C:\\G 6\\game_scarlett_master.exe"), "x", &["--stream-budget".into(), "4096".into()]);
        assert_eq!(exe, PathBuf::from("C:\\L\\bin\\larp.exe"));
        assert_eq!(args, "run \"C:\\G 6\\game_scarlett_master.exe\" --console series-x --execute --stream-budget 4096");

        let rt = Runtime::open(Path::new("C:\\X"), Some(Family::Custom), Some("\"C:\\My Layer\\x.exe\" go {game} --fast".into()), Some("C:\\X\\mods".into())).unwrap();
        let (exe, args) = rt.command_line(Path::new("C:\\G\\g.exe"), "x", &[]);
        assert_eq!(exe, PathBuf::from("C:\\My Layer\\x.exe"));
        assert_eq!(args, "go C:\\G\\g.exe --fast");
        assert_eq!(split_command("a \"b c\" \"\" d"), vec!["a", "b c", "", "d"]);
    }

    #[test]
    fn skip_intro_is_the_games_first_argument() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(with_skip_intro(Vec::new()), v(&["--", "-skipToIIS"]));
        assert_eq!(with_skip_intro(v(&["--stream-budget", "4096"])), v(&["--stream-budget", "4096", "--", "-skipToIIS"]));
        assert_eq!(with_skip_intro(v(&["--", "-foo"])), v(&["--", "-skipToIIS", "-foo"]));
        assert_eq!(with_skip_intro(v(&["--", "-skipToIIS"])), v(&["--", "-skipToIIS"]));
    }

    #[test]
    fn parses_families() {
        assert_eq!(Family::parse("auto").unwrap(), None);
        assert_eq!(Family::parse("larp-amd").unwrap(), Some(Family::Larp));
        assert_eq!(Family::parse("Raptor").unwrap(), Some(Family::Victory));
        assert_eq!(Family::parse("victory-bogdy").unwrap(), Some(Family::Bogdy));
        assert_eq!(Family::parse("bogdy").unwrap(), Some(Family::Bogdy));
        assert!(Family::parse("xenia").is_err());
    }
}
