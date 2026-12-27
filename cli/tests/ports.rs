//! Every game build ("port") VI:MP knows, started for real by `vimp play`: a folder laid out as that build's,
//! with a small program in the place of its own, and a connect to a server. The program writes down that it ran,
//! with which arguments and variables, and what was in its mods folder at that moment; then it ends, as a build
//! that handed the game on.
//!
//! What this shows for each build: VI:MP finds it in its folder and names it, puts the client where that build
//! loads mods from (and VI:MP's loader beside a program that has no mods loader of its own), starts its program
//! with the game and the server, and takes the client out again when it is gone. What it does not show: the real
//! build, the game or the client in it (`tools/test-ports.ps1` starts the builds installed on a PC).
//!
//! A new build is one row in `PORTS`. Windows only, as `vimp play` is.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// A build as it is on a player's PC.
struct Port {
    /// What `vimp play` must call it ("starting <name> · <folder>").
    name: &'static str,
    /// Its folder's name.
    folder: &'static str,
    /// Its program, from its folder.
    exe: &'static str,
    /// What its program holds that VI:MP reads: the variables it knows (how a renamed fork is told), and
    /// `<PREFIX>NO_MODS` when it loads its mods folder itself.
    holds: &'static str,
    /// Its mods folder, from its folder.
    mods: &'static str,
    /// VI:MP's loader goes beside its program.
    loader: bool,
    /// The prefix of its variables.
    prefix: &'static str,
}

const PORTS: &[Port] = &[
    // larpCity's larp: bin\larp.exe, mods beside bin.
    Port { name: "larp", folder: "Larp", exe: r"bin\larp.exe", holds: "LARP_DATA_DIR LARP_NO_MODS", mods: "mods", loader: false, prefix: "LARP_" },
    // An older larp without its own mods loader.
    Port { name: "larp", folder: "larp-old", exe: r"bin\larp.exe", holds: "LARP_DATA_DIR", mods: "mods", loader: true, prefix: "LARP_" },
    // Forks that kept larp's program name: told by their folder.
    Port { name: "larp-amd", folder: "larp-amd-1.3", exe: r"bin\larp.exe", holds: "LARP_DATA_DIR LARP_NO_MODS", mods: "mods", loader: false, prefix: "LARP_" },
    Port { name: "GIMZZY", folder: "GIMZZY build", exe: r"bin\larp.exe", holds: "LARP_DATA_DIR LARP_NO_MODS", mods: "mods", loader: false, prefix: "LARP_" },
    // VODKA: vodka.exe alone in its folder.
    Port { name: "VODKA", folder: "vodka-win64", exe: "vodka.exe", holds: "LARP_DATA_DIR LARP_NO_MODS", mods: "mods", loader: false, prefix: "LARP_" },
    Port { name: "Vodka Continued", folder: "vodka-continued", exe: "vodka-continued.exe", holds: "LARP_DATA_DIR LARP_NO_MODS", mods: "mods", loader: false, prefix: "LARP_" },
    Port { name: "minixs", folder: "minixs", exe: "minixs.exe", holds: "LARP_DATA_DIR LARP_NO_MODS", mods: "mods", loader: false, prefix: "LARP_" },
    // A larp fork VI:MP has no row for: found by what its program reads.
    Port { name: "newfork (larp)", folder: "somefork", exe: r"bin\newfork.exe", holds: "LARP_DATA_DIR LARP_NO_MODS", mods: "mods", loader: false, prefix: "LARP_" },
    // VIctory and its forks: no mods loader of their own.
    Port { name: "VIctory", folder: "VIctory", exe: "victory.exe", holds: "VICTORY_DATA_DIR", mods: "mods", loader: true, prefix: "VICTORY_" },
    Port { name: "VIctory Raptor", folder: "VIctory-Raptor", exe: "victory.exe", holds: "VICTORY_DATA_DIR", mods: "mods", loader: true, prefix: "VICTORY_" },
    Port { name: "VIctory Suspect", folder: "VIctory Suspect", exe: "victory-suspect.exe", holds: "SUSPECT_DATA_DIR SUSPECT_NO_MODS", mods: "mods", loader: false, prefix: "SUSPECT_" },
    Port { name: "VIctory Bogdy", folder: "VIctory Bogdy", exe: "victory-amd.exe", holds: "BOGDY_DATA_DIR BOGDY_NO_MODS", mods: "mods", loader: false, prefix: "BOGDY_" },
];

/// The program in the place of a build's own. It writes `started.txt` beside itself: its arguments, the
/// variables of VI:MP and of the layers, and the files of the mods folder the test names (PORTS_TEST_MODS) and of
/// its own folder, as they are while "the game" runs.
const STUB: &str = r#"
use std::io::Write;
fn main() {
    let me = std::env::current_exe().unwrap();
    let dir = me.parent().unwrap().to_path_buf();
    let mut out = String::new();
    out.push_str(&format!("holds={}\n", HOLDS));
    for a in std::env::args().skip(1) {
        out.push_str(&format!("arg={a}\n"));
    }
    for (k, v) in std::env::vars() {
        if ["VIMP_", "LARP_", "VICTORY_", "BOGDY_", "SUSPECT_", "DARNER_"].iter().any(|p| k.starts_with(p)) {
            out.push_str(&format!("env={k}={v}\n"));
        }
    }
    let list = |what: &str, d: &std::path::Path, out: &mut String| {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                out.push_str(&format!("{what}={}\n", e.file_name().to_string_lossy().to_lowercase()));
            }
        }
    };
    if let Some(m) = std::env::var_os("PORTS_TEST_MODS") {
        list("mods", std::path::Path::new(&m), &mut out);
    }
    list("beside", &dir, &mut out);
    std::fs::File::create(dir.join("started.txt")).unwrap().write_all(out.as_bytes()).unwrap();
}
"#;

fn tmp() -> PathBuf {
    let d = std::env::temp_dir().join(format!("vimp-ports-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// What the player has in the same mods folder: other multiplayers, a trainer, its settings.
const OTHER_MODS: &[&str] = &["americasm.asi", "sixm.dll", "sixm_host.dll", "trainer.asi", "trainer.ini", "ViceHook.dll"];

/// Builds the stub once for each thing a program can hold.
fn stub(work: &Path, holds: &str) -> PathBuf {
    let tag: String = holds.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let exe = work.join(format!("stub-{tag}.exe"));
    if exe.is_file() {
        return exe;
    }
    let src = work.join(format!("stub-{tag}.rs"));
    std::fs::write(&src, format!("const HOLDS: &str = {holds:?};\n{STUB}")).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out = Command::new(rustc).arg("--edition=2021").arg("-o").arg(&exe).arg(&src).output().expect("rustc builds the stand-in program");
    assert!(out.status.success(), "rustc: {}", String::from_utf8_lossy(&out.stderr));
    exe
}

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(30), "{what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn every_port_is_found_and_started_on_connect() {
    let work = tmp();
    // The client's files and the game: stand-ins, named in a config.ini of this test's own.
    let client = work.join("client");
    std::fs::create_dir_all(&client).unwrap();
    std::fs::write(client.join("vimp.dll"), b"vimp.dll").unwrap();
    std::fs::write(client.join("xinput1_4.dll"), b"VimpLoader").unwrap();
    let game = work.join("game").join("game_scarlett_master.exe");
    std::fs::create_dir_all(game.parent().unwrap()).unwrap();
    std::fs::write(&game, b"game").unwrap();
    // Where a layer keeps its saves and settings: the start copies it for the player.
    let data = work.join("layer-data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("settings.ini"), "resolution = 1080p\n").unwrap();
    let config = work.join("config").join("config.ini");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(
        &config,
        format!(
            "[vimp]\nasi={}\nloader={}\n",
            client.join("vimp.dll").display(),
            client.join("xinput1_4.dll").display()
        ),
    )
    .unwrap();

    let mut failures = Vec::new();
    for p in PORTS {
        let root = work.join("ports").join(p.folder);
        let exe = root.join(p.exe);
        let mods = root.join(p.mods);
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::copy(stub(&work, p.holds), &exe).unwrap();
        if p.name == "Vodka Continued" {
            // Both programs carry LARP_DATA_DIR. Only the engine should receive the game's command.
            std::fs::write(root.join("vodka-continued-launcher.exe"), b"LARP_DATA_DIR").unwrap();
            std::fs::write(root.join(".al-release.txt"), "").unwrap();
            std::fs::write(work.join("config.json"), br#"{"Resolution":{"vodka":"2560x1440","vodka-continued":"1920x1080"}}"#).unwrap();
        }
        let suspect_home = work.join("Suspect Home");
        if p.prefix == "SUSPECT_" {
            std::fs::create_dir_all(suspect_home.join("data")).unwrap();
            std::fs::write(suspect_home.join("data/suspect.toml"), b"[graphics]").unwrap();
            std::fs::write(root.join("suspect-install.json"), br#"{"settings":"suspect.toml","version":"2.0.0"}"#).unwrap();
            for d in ["dlss", "streamline", "fsr"] {
                std::fs::create_dir_all(root.join(d)).unwrap();
                std::fs::write(root.join(d).join("stand-in.txt"), b"x").unwrap();
            }
        }
        // The player's other mods, one of them a folder: out of the way while VI:MP plays.
        std::fs::create_dir_all(&mods).unwrap();
        for other in OTHER_MODS {
            std::fs::write(mods.join(other), other).unwrap();
        }
        std::fs::create_dir_all(mods.join("menu")).unwrap();
        std::fs::write(mods.join("menu").join("menu.dll"), b"menu").unwrap();
        // What a VI:MP up to 0.4.0-beta.1 left there: its files go, the player's settings move to the data folder.
        std::fs::write(mods.join("vimp_stream.dll"), b"of an older one").unwrap();
        std::fs::write(mods.join("vimp.ini"), b"[vimp]\r\nchat_key=T\r\n").unwrap();

        let out = Command::new(env!("CARGO_BIN_EXE_vimp"))
            .args(["play", "127.0.0.1:7788", "--name", "Ana", "--wait"])
            .arg("--larp")
            .arg(&root)
            .arg("--game")
            .arg(&game)
            .arg("--data")
            .arg(&data)
            .arg("--cache")
            .arg(work.join("layer-cache"))
            .env("VIMP_CONFIG", &config)
            .env("LOCALAPPDATA", work.join("local"))
            .env("APPDATA", work.join("roaming"))
            .env("PORTS_TEST_MODS", &mods)
            .env("VICTORY_SUSPECT_HOME", &suspect_home)
            .env_remove("LARP_RESOLUTION")
            .env_remove("VIMP_LARP")
            .env_remove("VIMP_GAME")
            .output()
            .expect("vimp.exe runs");
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let started = std::fs::read_to_string(exe.parent().unwrap().join("started.txt")).unwrap_or_default();
        let has = |line: &str| started.lines().any(|l| l.eq_ignore_ascii_case(line));
        let env_is = |key: &str| started.lines().find_map(|l| l.strip_prefix(&format!("env={key}=")).map(str::to_string));
        let mut wrong: Vec<String> = Vec::new();
        let mut check = |ok: bool, what: &str| {
            if !ok {
                wrong.push(what.to_string());
            }
        };

        check(out.status.success(), "vimp play ends well");
        check(said.contains(&format!("starting {} · {}", p.name, p.folder)), "it is found and named");
        check(!started.is_empty(), "its program ran");
        if p.name == "Vodka Continued" {
            check(env_is("LARP_RESOLUTION").as_deref() == Some("1920x1080"), "the engine receives Continued's own resolution");
        }
        // `<exe> run <game> --console series-x --execute`
        let args: Vec<&str> = started.lines().filter_map(|l| l.strip_prefix("arg=")).collect();
        check(args.first() == Some(&"run"), "its first argument is run");
        check(args.get(1).is_some_and(|g| Path::new(g) == game), "then the game");
        check(args.iter().any(|a| *a == "--execute") && args.windows(2).any(|w| w == ["--console", "series-x"]), "then the console and --execute");
        check(env_is("VIMP_SERVER").as_deref() == Some("127.0.0.1:7788"), "the server to connect to");
        check(env_is("VIMP_NAME").as_deref() == Some("Ana"), "the player's name");
        check(env_is("VIMP_FREEROAM").as_deref() == Some("1"), "freeroam");
        check(env_is(&format!("{}DATA_DIR", p.prefix)).is_some_and(|d| Path::new(&d).join("settings.ini").is_file()), "a data folder of its own, with the layer's settings");
        check(env_is(&format!("{}CACHE_DIR", p.prefix)).is_some(), "the layer's cache, which the client's file report reads");
        if p.prefix == "SUSPECT_" {
            check(args.windows(2).any(|w| w[0] == "--config" && Path::new(w[1]) == suspect_home.join("data/suspect.toml")), "SUSPECT 2 launcher settings");
            for (key, path) in [
                ("SUSPECT_GAME_DIR", game.parent().unwrap().to_path_buf()),
                ("SUSPECT_MODS_DIR", mods.clone()),
                ("SUSPECT_DLSS_PATH", root.join("dlss")),
                ("SUSPECT_STREAMLINE_DIR", root.join("streamline")),
                ("SUSPECT_FSR_PATH", root.join("fsr")),
            ] {
                check(env_is(key).is_some_and(|v| Path::new(&v) == path), key);
            }
        }
        // The client where this build loads it from, while the game runs.
        check(has("mods=vimp.dll"), "the client is in its mods folder");
        check(!has("mods=vimp_stream.dll") && !has("mods=vimp.ini"), "and it is its only file there");
        let own = work.join("roaming").join("ViMP").join("client");
        check(env_is("VIMP_DATA_DIR").map(std::path::PathBuf::from).as_ref() == Some(&own), "its data folder");
        check(std::fs::read_to_string(own.join("vimp.ini")).is_ok_and(|t| t.contains("chat_key=T")), "with the player's settings");
        let strangers: Vec<&str> = started.lines().filter_map(|l| l.strip_prefix("mods=")).filter(|n| !n.to_ascii_lowercase().starts_with("vimp")).collect();
        check(strangers.is_empty(), &format!("only VI:MP is in the mods, not {strangers:?}"));
        check(has("beside=xinput1_4.dll") == p.loader, "VI:MP's loader beside its program only when it needs one");
        if !wrong.is_empty() {
            failures.push(format!("{} ({}): {}\n--- vimp play said:\n{said}--- its program saw:\n{started}", p.name, p.folder, wrong.join("; ")));
            continue;
        }
        // The game is gone: the client comes out and what was set aside goes back (the mods guard does it).
        let start = Instant::now();
        let clean = || !mods.join("vimp.dll").exists() && OTHER_MODS.iter().all(|o| mods.join(o).is_file()) && mods.join("menu").join("menu.dll").is_file() && !mods.with_file_name("mods.vimp-saved").exists() && !exe.with_file_name("xinput1_4.dll").exists();
        while !clean() && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(100));
        }
        if !clean() {
            let left: Vec<String> = std::fs::read_dir(&mods).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
            failures.push(format!("{} ({}): the client is not taken out after the game; mods holds {left:?}\n--- vimp play said:\n{said}", p.name, p.folder));
        }
    }
    assert!(failures.is_empty(), "{} of {} ports:\n\n{}", failures.len(), PORTS.len(), failures.join("\n\n"));
    // No guard is left running on these folders.
    wait_until("the manifest of installed files is gone", || !config.with_file_name("mods-installed.txt").exists());
    let _ = std::fs::remove_dir_all(&work);
}

/// A folder with no build in it is said so, and nothing starts.
#[test]
fn a_folder_without_a_port_is_refused() {
    let work = std::env::temp_dir().join(format!("vimp-ports-none-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(work.join("empty")).unwrap();
    std::fs::write(work.join("empty").join("helper.exe"), b"nothing").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_vimp"))
        .args(["play", "127.0.0.1:7788", "--dry-run", "--larp"])
        .arg(work.join("empty"))
        .env("VIMP_CONFIG", work.join("config.ini"))
        .output()
        .expect("vimp.exe runs");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("is not a game folder VI:MP knows"), "{}", String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&work);
}
