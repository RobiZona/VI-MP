//! vimp-server: the dedicated VI:MP server (protocol 2).
//!
//! The logic is in lib.rs (no socket, so the tests can drive it over a simulated network);
//! this is the UDP socket, the clock and the console around it.
//!
//! Std only, one thread, no game: runs on the host's PC or on a VPS.

mod preflight;
mod resource_doctor;

use std::collections::HashSet;
use std::net::UdpSocket;
use std::time::{Duration, Instant};

use vimp_proto::{DEFAULT_PORT, MAX_RANGE, MAX_TICK_HZ, MIN_RANGE, MIN_TICK_HZ, VERSION};
use vimp_server::resources::{self, ServerCfg};
use vimp_proto::blob;
use vimp_server::manager::Manager;
use vimp_server::script::{Out, Runtime};
use vimp_server::bans::Bans;
use vimp_server::{admin, entities, features, Config, Core, ScriptIn};

/// The resources' server side: the Lua runtime, and what starts and stops resources in it.
struct Scripts {
    rt: Runtime,
    mgr: Manager,
}

const STATS_EVERY: Duration = Duration::from_secs(10);
/// How long TempBanPlayer bans for.
const TEMP_BAN_MINUTES: u64 = 10;

fn usage() -> ! {
    eprintln!(
        "vimp-server check [--json] [--resource-doctor] [same server flags]: check local configuration, resources and UDP/TCP, then exit.
         vimp-server [--bind 127.0.0.1:{DEFAULT_PORT}] [--max 32] [--range 300] [--hz 20] [--name VI:MP] [--spawn x,y,z[,heading]]
                     [--password P] [--cfg server.cfg] [--resources dir] [--health-port PORT]
         --range: metres within which players see each other ({MIN_RANGE} to {MAX_RANGE}; cfg: vimp_range).
         --hz: snapshots a second ({MIN_TICK_HZ} to {MAX_TICK_HZ}; cfg: vimp_tick_hz). Clients send 30 poses a second (fixed since 0.3.3; older clients follow setr vimp_pose_hz).
         --bind 0.0.0.0:{DEFAULT_PORT} accepts players from other PCs (open the UDP port in the firewall).
         --health-port: optional read-only HTTP health endpoint on 127.0.0.1 only (off by default).
         --name: what the server list shows. --spawn: where freeroam players start.
         --password: players must give it to join (the server list shows the server as locked).
         --cfg: a FiveM-style server.cfg (ensure/start, set/setr/sets, exec, sv_hostname, sv_maxclients,
         sv_password, endpoint_add_udp, and VI:MP's vimp_spawn, vimp_pvp, vimp_jacking, vimp_weapon_drops, vimp_relay_batch_ms, vimp_recv_batch, vimp_min_client_version, vimp_allowed_files, vimp_blocked_files, vimp_client_logs, vimp_server_log, vimp_vehicle_keep, vimp_world, vimp_move_max_speed, vimp_time, vimp_time_scale, vimp_time_utc_offset, vimp_weather, vimp_weather_cycle, vimp_weather_random, vimp_weather_blend, vimp_db, vimp_db_strict, vimp_server_keys, vimp_js, vimp_js_node, vimp_csharp, vimp_dotnet, vimp_csharp_host and vimp_resources); resources come from
         --resources, else vimp_resources, else the resources folder next to it. Flags win over the cfg.
         Public list: off by default; set sv_master 1 in the cfg to send a heartbeat to the masterlist
         (sv_masterUrl changes where to).
         Console: start/stop/restart/ensure <resource>, refresh (set vimp_autoreload 1 in the cfg to
         restart a resource when its files change), say <text>, kick <id> [reason], ban <id|identifier>
         [minutes] [reason], unban <identifier|#n>, banlist (bans.json beside the cfg), record <id> [file] | record stop
         (what a player's game sends into recordings/, for vimp-bot --replay), the ACE commands and
         RegisterCommand's."
    );
    std::process::exit(2)
}

struct Opts {
    json: bool,
    resource_doctor: bool,
    cfg_path: Option<String>,
    cfg: Option<ServerCfg>,
    resources: Option<String>,
    health_port: Option<u16>,
    /// The masterlist's URL, when sv_master 1 publishes the server.
    master: Option<String>,
}

fn parse_spawn(s: &str) -> Option<[f32; 4]> {
    let n: Vec<f32> = s.split(',').map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    if n.len() < 3 || n.len() > 4 || n.iter().any(|v| !v.is_finite()) {
        return None;
    }
    Some([n[0], n[1], n[2], n.get(3).copied().unwrap_or(0.0)])
}

fn movement_config(c: &mut Config, max_speed: Option<&str>, log: &dyn Fn(&str)) {
    if let Some(v) = max_speed.filter(|s| !s.trim().is_empty()) {
        match v.trim().parse::<f32>() {
            Ok(n) if n.is_finite() && n > 0.0 => c.move_max_speed = n,
            _ => log(&format!("server.cfg: vimp_move_max_speed {v} is not a finite number above 0: keeping {}", c.move_max_speed)),
        }
    }
}

fn config(mut a: impl Iterator<Item = String>, check: bool, log: &dyn Fn(&str)) -> (String, Config, Opts) {
    let mut o = Opts { json: false, resource_doctor: false, cfg_path: None, cfg: None, resources: None, health_port: None, master: None };
    let mut bind: Option<String> = None;
    let mut c = Config::default();
    c.min_client = Some(env!("CARGO_PKG_VERSION").to_string());  // vimp_min_client_version server (see below)
    let (mut name, mut max, mut spawn, mut password) = (None, None, None, None);
    let (mut range, mut hz): (Option<f32>, Option<u16>) = (None, None);
    while let Some(k) = a.next() {
        let mut v = || a.next().unwrap_or_else(|| usage());
        match k.as_str() {
            "--json" if check => o.json = true,
            "--resource-doctor" if check => o.resource_doctor = true,
            "--bind" => bind = Some(v()),
            "--cfg" => o.cfg_path = Some(v()),
            "--resources" => o.resources = Some(v()),
            "--health-port" => o.health_port = Some(v().parse::<u16>().ok().filter(|&p| p > 0).unwrap_or_else(|| usage())),
            "--max" => max = Some(v().parse().unwrap_or_else(|_| usage())),
            "--range" => range = Some(v().parse().unwrap_or_else(|_| usage())),
            "--hz" => hz = Some(v().parse().unwrap_or_else(|_| usage())),
            "--name" => name = Some(v()),
            "--password" => password = Some(v()),
            "--spawn" => spawn = Some(parse_spawn(&v()).unwrap_or_else(|| usage())),
            _ => usage(),
        }
    }
    if o.cfg_path.is_none() {
        // Nothing is created: only say where the settings are, so a host does not wonder why they do nothing.
        let found = ["server.cfg"].iter().any(|f| std::path::Path::new(f).is_file());
        if found {
            log("server.cfg found here but not used: start with --cfg server.cfg to load it");
        } else {
            log("no --cfg and no server.cfg: running with defaults. Copy server.cfg.example (next to vimp-server) to server.cfg, edit it and start with --cfg server.cfg");
        }
    }
    // server.cfg first, then the flags over it.
    if let Some(p) = &o.cfg_path {
        match ServerCfg::load(std::path::Path::new(p)) {
            Ok(cfg) => {
                if let Some(n) = cfg.var("sv_hostname").filter(|n| !n.trim().is_empty()) {
                    c.name = n.to_string();
                }
                if let Some(m) = cfg.var("sv_maxclients") {
                    match m.trim().parse::<usize>() {
                        Ok(m) if m > 0 => c.max = m,
                        _ => log(&format!("server.cfg: sv_maxclients {m} is not a number above 0: keeping {}", c.max)),
                    }
                }
                if let Some(pw) = cfg.var("sv_password").filter(|p| !p.is_empty()) {
                    c.password = Some(pw.to_string());
                }
                if let Some(r) = cfg.var("vimp_pvp").filter(|s| !s.trim().is_empty()) {
                    match vimp_server::pvp::Rule::parse(r) {
                        Some(rule) => c.pvp = rule,
                        None => log(&format!("server.cfg: vimp_pvp {r} is not off, opt-in, on or teams: keeping {}", c.pvp.name())),
                    }
                }
                // Poses and events always go on as they come; relaying them with the tick (vimp_relay tick, as before
                // 0.2.7) was the old way and its setting is gone.
                if cfg.var("vimp_relay").is_some_and(|s| !s.trim().is_empty()) {
                    log("server.cfg: vimp_relay is ignored: poses and events always go on as they come");
                }
                if let Some(b) = cfg.var("vimp_relay_batch_ms").filter(|s| !s.trim().is_empty()) {
                    match b.trim().parse::<u64>() {
                        Ok(ms) if ms <= 50 => c.relay_batch_ms = ms,
                        _ => log(&format!("server.cfg: vimp_relay_batch_ms {b} is not 0 to 50: keeping {}", c.relay_batch_ms)),
                    }
                }
                if let Some(j) = cfg.var("vimp_jacking").filter(|s| !s.trim().is_empty()) {
                    match j.trim().to_ascii_lowercase().as_str() {
                        "on" | "1" | "true" | "yes" => c.jacking = true,
                        "off" | "0" | "false" | "no" => c.jacking = false,
                        _ => log(&format!("server.cfg: vimp_jacking {j} is not on or off: keeping {}", if c.jacking { "on" } else { "off" })),
                    }
                }
                if let Some(d) = cfg.var("vimp_client_logs").filter(|s| !s.trim().is_empty()) {
                    match d.trim().to_ascii_lowercase().as_str() {
                        "on" | "1" | "true" | "yes" => c.client_logs = true,
                        "off" | "0" | "false" | "no" => c.client_logs = false,
                        _ => log(&format!("server.cfg: vimp_client_logs {d} is not on or off: keeping {}", if c.client_logs { "on" } else { "off" })),
                    }
                }
                // The game's own people, traffic and parked cars are not shared for now; there is no switch.
                for gone in ["vimp_npc_sync", "vimp_traffic_sync", "vimp_parked_sync"] {
                    if cfg.var(gone).is_some_and(|s| !s.trim().is_empty()) {
                        log(&format!("server.cfg: {gone} is ignored: the game's own people, traffic and parked cars are not shared in this version"));
                    }
                }
                // Handing people and cars over is not available for now. These settings do nothing.
                for gone in ["vimp_npc_handover", "vimp_npc_in_vehicles", "vimp_traffic_handover"] {
                    if cfg.var(gone).is_some_and(|s| !s.trim().is_empty()) {
                        log(&format!("server.cfg: {gone} is ignored: it is not available in this version"));
                    }
                }
                if cfg.var("vimp_global_blips").is_some_and(|s| !s.trim().is_empty()) {
                    log("server.cfg: vimp_global_blips is ignored: it is Config.Global in resources/playerblips/config.lua now");
                }
                if let Some(d) = cfg.var("vimp_npc_damage").filter(|s| !s.trim().is_empty()) {
                    match d.trim().to_ascii_lowercase().as_str() {
                        "on" | "1" | "true" | "yes" => c.npc_damage = true,
                        "off" | "0" | "false" | "no" => c.npc_damage = false,
                        _ => log(&format!("server.cfg: vimp_npc_damage {d} is not on or off: keeping {}", if c.npc_damage { "on" } else { "off" })),
                    }
                }
                if let Some(v) = cfg.var("vimp_vehicle_keep").filter(|s| !s.trim().is_empty()) {
                    match v.trim().parse::<u64>() {
                        Ok(m) if m <= 7 * 24 * 60 => c.vehicle_keep_ms = m * 60_000,
                        _ => log(&format!("server.cfg: vimp_vehicle_keep {v} is not a number of minutes (0: until the server stops): keeping {}", c.vehicle_keep_ms / 60_000)),
                    }
                }
                if let Some(d) = cfg.var("vimp_world").filter(|s| !s.trim().is_empty()) {
                    match d.trim().to_ascii_lowercase().as_str() {
                        "on" | "1" | "true" | "yes" => c.world = true,
                        "off" | "0" | "false" | "no" => c.world = false,
                        _ => log(&format!("server.cfg: vimp_world {d} is not on or off: keeping {}", if c.world { "on" } else { "off" })),
                    }
                }
                movement_config(&mut c, cfg.var("vimp_move_max_speed"), log);
                for name in vimp_server::world::CONVARS {
                    if let Some(v) = cfg.var(name).filter(|s| !s.trim().is_empty()) {
                        c.world_settings.push((name.to_string(), v.trim().to_string()));
                    }
                }
                if let Some(v) = cfg.var("vimp_npc_max").filter(|s| !s.trim().is_empty()) {
                    match v.trim().parse::<usize>() {
                        Ok(n) if (1..=vimp_server::MAX_NPC_CLAIMS).contains(&n) => c.npc_max = n,
                        _ => log(&format!("server.cfg: vimp_npc_max {v} is not 1 to {}: keeping {}", vimp_server::MAX_NPC_CLAIMS, c.npc_max)),
                    }
                }
                for (key, slot) in [
                    ("vimp_stream_max_file_mb", &mut c.stream_limits.max_file),
                    ("vimp_stream_max_total_mb", &mut c.stream_limits.max_total),
                ] {
                    if let Some(v) = cfg.var(key).filter(|s| !s.trim().is_empty()) {
                        match v.trim().parse::<u64>() {
                            Ok(mb) if (1..=65536).contains(&mb) => *slot = mb << 20,
                            _ => log(&format!("server.cfg: {key} {v} is not a size in MB: keeping {}", *slot >> 20)),
                        }
                    }
                }
                for (key, slot) in [
                    ("vimp_flood_move", &mut c.flood.move_rate),
                    ("vimp_flood_move_entity", &mut c.flood.move_entity_rate),
                    ("vimp_flood_node", &mut c.flood.node_rate),
                    ("vimp_flood_node_key", &mut c.flood.node_key_rate),
                    ("vimp_unauth_reply_bps", &mut c.flood.unauth_ip_bps),
                    ("vimp_unauth_reply_total_bps", &mut c.flood.unauth_total_bps),
                ] {
                    if let Some(v) = cfg.var(key).filter(|s| !s.trim().is_empty()) {
                        match v.trim().parse::<f64>() {
                            Ok(n) if n.is_finite() && n >= 0.0 => *slot = n,
                            _ => log(&format!("server.cfg: {key} {v} is not a number (0: no limit): keeping {slot}")),
                        }
                    }
                }
                if let Some(v) = cfg.var("vimp_bulk_kbps").filter(|s| !s.trim().is_empty()) {
                    match v.trim().parse::<u32>() {
                        Ok(n) if n <= 1_000_000 => c.bulk_kbps = n,
                        _ => log(&format!("server.cfg: vimp_bulk_kbps {v} is not a number of kbit/s (0: no pacing): keeping {}", c.bulk_kbps)),
                    }
                }
                if let Some(v) = cfg.var("vimp_bulk_window").filter(|s| !s.trim().is_empty()) {
                    match v.trim().parse::<usize>() {
                        Ok(n) if (8..=65_536).contains(&n) => c.bulk_window = n,
                        _ => log(&format!("server.cfg: vimp_bulk_window {v} is not 8 to 65536 pieces: keeping {}", c.bulk_window)),
                    }
                }
                if let Some(v) = cfg.var("vimp_net_budget_kbps").filter(|s| !s.trim().is_empty()) {
                    if let Ok(n) = v.trim().parse::<u32>() {
                        c.net_budget_kbps = n;
                    }
                }
                if let Some(v) = cfg.var("vimp_max_dgram_bytes").filter(|s| !s.trim().is_empty()) {
                    if let Ok(n) = v.trim().parse::<usize>() {
                        c.max_dgram_bytes = n.clamp(512, vimp_proto::SNAPSHOT_MAX_BYTES);
                    }
                }
                if let Some(v) = cfg.var("vimp_traffic_max").filter(|s| !s.trim().is_empty()) {
                    if let Ok(n) = v.trim().parse::<usize>() {
                        c.traffic_max = n.clamp(1, vimp_server::traffic::MAX_TRAFFIC_CLAIMS);
                    }
                }
                if let Some(v) = cfg.var("vimp_parked_max").filter(|s| !s.trim().is_empty()) {
                    if let Ok(n) = v.trim().parse::<usize>() {
                        c.parked_max = n.clamp(1, vimp_server::traffic::MAX_TRAFFIC_CLAIMS);
                    }
                }
                if let Some(d) = cfg.var("vimp_server_log").filter(|s| !s.trim().is_empty()) {
                    match d.trim().to_ascii_lowercase().as_str() {
                        "on" | "1" | "true" | "yes" => c.server_log = true,
                        "off" | "0" | "false" | "no" => c.server_log = false,
                        _ => log(&format!("server.cfg: vimp_server_log {d} is not on or off: keeping {}", if c.server_log { "on" } else { "off" })),
                    }
                }
                if let Some(d) = cfg.var("vimp_server_log_dir").filter(|s| !s.trim().is_empty()) {
                    c.server_log_dir = d.trim().to_string();
                }
                if let Some(v) = cfg.var("vimp_server_log_total_mb").filter(|s| !s.trim().is_empty()) {
                    match v.trim().parse::<u64>() {
                        Ok(n) if n >= 1 => c.server_log_total_mb = n,
                        _ => log(&format!("server.cfg: vimp_server_log_total_mb {v} is not a number of MB: keeping {}", c.server_log_total_mb)),
                    }
                }
                if let Some(d) = cfg.var("vimp_client_logs_dir").filter(|s| !s.trim().is_empty()) {
                    c.client_logs_dir = d.trim().to_string();
                }
                for (key, slot) in [("vimp_client_log_max_mb", &mut c.client_log_max_mb), ("vimp_client_logs_total_mb", &mut c.client_logs_total_mb)] {
                    if let Some(v) = cfg.var(key).filter(|s| !s.trim().is_empty()) {
                        match v.trim().parse::<u64>() {
                            Ok(n) if n >= 1 => *slot = n,
                            _ => log(&format!("server.cfg: {key} {v} is not a number of MB: keeping {slot}")),
                        }
                    }
                }
                // vimp_allowed_files / vimp_blocked_files: game files by SHA-256 or name (integrity.rs).
                for (key, slot) in [("vimp_allowed_files", &mut c.integrity.allowed), ("vimp_blocked_files", &mut c.integrity.blocked)] {
                    if let Some(v) = cfg.var(key) {
                        let (rules, bad) = vimp_server::integrity::parse_rules(&v);
                        if !bad.is_empty() {
                            log(&format!("server.cfg: {key}: not a SHA-256 or a file name, ignored: {}", bad.join(" ")));
                        }
                        *slot = rules;
                    }
                }
                // vimp_min_client_version: "server" (default, this server's own version), "off", or a version.
                if let Some(v) = cfg.var("vimp_min_client_version").filter(|s| !s.trim().is_empty()) {
                    let v = v.trim();
                    match v.to_ascii_lowercase().as_str() {
                        "off" | "0" | "no" | "false" | "any" => c.min_client = None,
                        "server" | "on" => {}
                        _ if vimp_proto::version_cmp(v, "0.0.0").is_some() => c.min_client = Some(v.trim_start_matches('v').to_string()),
                        _ => log(&format!("server.cfg: vimp_min_client_version {v} is not server, off or a version like 0.2.9-beta.2: keeping server")),
                    }
                }
                // vimp_server_keys: on unless 0/off (keys.rs, docs/SERVER-KEYS.md).
                if let Some(v) = cfg.var("vimp_server_keys").filter(|s| !s.trim().is_empty()) {
                    c.server_keys = !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no");
                    if !c.server_keys {
                        log("server keys: vimp_server_keys off: a license comes in with its install's key alone, even one linked to a server key");
                    }
                }
                if let Some(v) = cfg.var("vimp_recv_batch").filter(|s| !s.trim().is_empty()) {
                    match v.trim().parse::<usize>() {
                        Ok(n) if (1..=1024).contains(&n) => c.recv_batch = n,
                        _ => log(&format!("server.cfg: vimp_recv_batch {v} is not 1 to 1024: keeping {}", c.recv_batch)),
                    }
                }
                if let Some(d) = cfg.var("vimp_weapon_drops").filter(|s| !s.trim().is_empty()) {
                    match d.trim().to_ascii_lowercase().as_str() {
                        "on" | "1" | "true" | "yes" => c.weapon_drops = true,
                        "off" | "0" | "false" | "no" => c.weapon_drops = false,
                        _ => log(&format!(
                            "server.cfg: vimp_weapon_drops {d} is not on or off: keeping {}",
                            if c.weapon_drops { "on" } else { "off" }
                        )),
                    }
                }
                if let Some(s) = cfg.var("vimp_spawn").filter(|s| !s.trim().is_empty()) {
                    match parse_spawn(s) {
                        Some(sp) => c.spawn = Some(sp),
                        None => log(&format!("server.cfg: vimp_spawn {s} is not x,y,z[,heading]")),
                    }
                }
                if let Some(r) = cfg.var("vimp_range").filter(|s| !s.trim().is_empty()) {
                    match r.trim().parse::<f32>() {
                        Ok(r) if range.is_none() => range = Some(r),
                        Ok(_) => {}
                        Err(_) => log(&format!("server.cfg: vimp_range {r} is not a number of metres")),
                    }
                }
                if let Some(h) = cfg.var("vimp_tick_hz").filter(|s| !s.trim().is_empty()) {
                    match h.trim().parse::<u16>() {
                        Ok(h) if hz.is_none() => hz = Some(h),
                        Ok(_) => {}
                        Err(_) => log(&format!("server.cfg: vimp_tick_hz {h} is not a whole number")),
                    }
                }
                if bind.is_none() {
                    // FXServer's endpoint_add_udp "0.0.0.0:30120": the UDP one is ours; TCP is the same port.
                    bind = cfg.endpoints.first().cloned();
                }
                // Off unless the owner asks: a private server must not show up in the Public tab by accident.
                match cfg.var("sv_master").map(str::trim) {
                    Some("1") | Some("true") => {
                        let url = cfg.var("sv_masterUrl").map(str::trim).filter(|u| !u.is_empty());
                        match url {
                            Some(u) if !vimp_server::master::valid_url(u) => {
                                log(&format!("server.cfg: sv_masterUrl {u} is not an http(s) URL: not publishing"))
                            }
                            u => o.master = Some(u.unwrap_or(vimp_server::master::DEFAULT_URL).to_string()),
                        }
                    }
                    None | Some("") | Some("0") | Some("false") => {}
                    Some(v) => log(&format!("server.cfg: sv_master {v} is not 0 or 1: not publishing")),
                }
                if o.resources.is_none() {
                    o.resources = cfg.var("vimp_resources").filter(|r| !r.trim().is_empty()).map(str::to_string);
                }
                o.cfg = Some(cfg);
            }
            Err(e) => log(&format!("server.cfg: {e}")),
        }
    }
    if let Some(n) = name {
        c.name = n;
    }
    if let Some(m) = max {
        c.max = m;
    }
    if let Some(s) = spawn {
        c.spawn = Some(s);
    }
    if let Some(p) = password {
        c.password = Some(p).filter(|p| !p.is_empty());
    }
    if let Some(r) = range {
        if c.set_range(r) != r {
            log(&format!("range {r} m is outside {MIN_RANGE} to {MAX_RANGE}: using {} m", c.range_in));
        }
    }
    if let Some(h) = hz {
        if c.set_tick_hz(h) != h {
            log(&format!("tick rate {h} Hz is outside {MIN_TICK_HZ} to {MAX_TICK_HZ}: using {} Hz", c.tick_hz));
        }
    }
    (bind.unwrap_or_else(|| format!("127.0.0.1:{DEFAULT_PORT}")), c, o)
}

fn resource_root(o: &Opts, cfg_path: &std::path::Path) -> std::path::PathBuf {
    o.resources.as_ref().map(std::path::PathBuf::from).unwrap_or_else(|| {
        cfg_path.parent().unwrap_or(std::path::Path::new(".")).join("resources")
    })
}

/// Reads the resources server.cfg starts, and starts their server scripts; the client side goes to
/// `core`. None: no --cfg.
fn load_resources(o: &Opts, core: &mut Core, public: &mut Vec<(String, String)>, clock: Instant) -> Option<Scripts> {
    let (Some(cfg_path), Some(cfg)) = (&o.cfg_path, &o.cfg) else { return None };
    let cfg_path = std::path::Path::new(cfg_path);
    // The access lists' lines (add_ace, add_principal...) run as console commands once the runtime is up.
    let is_ace = |l: &str| l.split_whitespace().next().is_some_and(vimp_server::ace::Acl::is_command);
    for l in cfg.ignored.iter().filter(|l| !is_ace(l)) {
        log(&format!("server.cfg: ignored: {l}"));
    }
    *public = cfg.info.iter().filter_map(|k| cfg.convars.get(k).map(|v| (k.clone(), v.0.clone()))).collect();
    let root = resource_root(o, cfg_path);
    let mut loaded = resources::load(cfg, &root);
    for l in &loaded.log {
        log(l);
    }
    // rateLimiter_<name>_rate and _burst of server.cfg (FiveM's convars).
    for (name, value) in &loaded.convars {
        core.limits.set_convar(name, &value.0);
    }
    // vimp_deferral_timeout: the seconds playerConnecting has to decide.
    if let Some(s) = loaded.convars.get("vimp_deferral_timeout").and_then(|v| v.0.trim().parse::<u64>().ok()) {
        core.deferral_timeout_ms = s.max(1).saturating_mul(1000);
    }
    // vimp_world_mode: empty (default) or local — drives replicated players_only and empty_world on clients.
    if let Some(mode) = loaded.convars.get("vimp_world_mode") {
        let (po, ew) = entities::world_mode_convars(&mode.0);
        loaded.convars.insert("players_only".into(), (po.into(), true));
        loaded.convars.insert("empty_world".into(), (ew.into(), true));
    }
    // With scripts running, a new player waits for their playerConnecting, and a hit for weaponDamageEvent.
    core.ask_before_joining(true);
    core.script_damage = true;
    core.script_chat = true;
    let mut rt = Runtime::new(loaded.convars.clone());
    rt.share_clock(clock);
    // What the resources keep (server KVP, VimpDbQuery, oxmysql): vimp.db beside server.cfg, or vimp_db's file;
    // "off": in memory, nothing kept past this run.
    let want = loaded.convars.get("vimp_db").map(|c| c.0.trim().to_string()).unwrap_or_default();
    if matches!(want.to_ascii_lowercase().as_str(), "off" | "0" | "memory" | "none") {
        log("database: in memory (vimp_db off): what resources save is gone when the server stops");
    } else {
        let base = cfg_path.parent().unwrap_or(std::path::Path::new("."));
        let file = if want.is_empty() { base.join("vimp.db") } else { base.join(&want) };
        match vimp_server::db::Db::open(Some(&file)) {
            Ok(db) => {
                log(&format!("database: {} (SQLite; server KVP, VimpDbQuery and the oxmysql resource)", file.display()));
                rt.set_db(db);
            }
            Err(e) => {
                // Starting with a database in memory would let players play and lose everything they did.
                log(&format!("database: {e}: stopping. Fix it, or set vimp_db off in server.cfg to keep nothing"));
                std::process::exit(1);
            }
        }
    }
    // What a resource's SQL may not do (ATTACH, VACUUM, load_extension, other resources' KVP): refused
    // unless vimp_db_strict is off (db.rs).
    let strict = loaded.convars.get("vimp_db_strict").map(|c| c.0.trim().to_ascii_lowercase()).unwrap_or_default();
    if matches!(strict.as_str(), "0" | "off" | "false" | "no") {
        rt.set_db_strict(false);
        log("database: vimp_db_strict off: a resource's SQL may ATTACH other files, VACUUM, load extensions and read every resource's KVP (vimp_kvp)");
    }
    let mut s = Scripts { rt, mgr: Manager::new(root, Vec::new()) };
    s.mgr.publish_catalog(&mut s.rt);
    for l in cfg.ignored.iter().filter(|l| is_ace(l)) {
        s.rt.command(l, 0);
    }
    handle_out(&mut s, core);
    for r in loaded.resources {
        let name = r.name.clone();
        match s.mgr.start_configured(&mut s.rt, r) {
            Ok(()) => log(&format!("started {name}")),
            Err(e) => log(&format!("cannot start {e}")),
        }
        handle_out(&mut s, core);
    }
    let mut problems = Vec::new();
    let client = s.mgr.client_resources(&mut problems);
    for l in &problems {
        log(l);
    }
    let bytes: usize = client.iter().flat_map(|c| c.files.iter()).map(|f| f.2.len()).sum();
    log(&format!(
        "{} resource(s), {} convar(s); client files: {:.1} KB",
        client.len(),
        loaded.convars.len(),
        bytes as f64 / 1024.0
    ));
    core.set_client_resources(client);
    sync_features(&mut s, core, true);
    Some(s)
}

/// The optional parts (chat, player list, name tags, player blips) follow the started resources: the core is
/// told, and the players in the replicated convar vimp_features (features.rs). `first`: also when nothing changed.
fn sync_features(s: &mut Scripts, core: &mut Core, first: bool) {
    let f = s.mgr.features();
    if !core.set_features(f) && !first {
        return;
    }
    let value = f.convar();
    log(&format!("features: {value} (chat, playerlist, playernames, playerblips: on while a resource of that name runs)"));
    s.rt.set_replicated(features::CONVAR, &value);
    core.send_blob(-1, blob::KIND_CONVAR, &blob::convar(features::CONVAR, &value));
}

/// What scripts asked for: to the console, to clients; resources to start or stop.
fn handle_out(s: &mut Scripts, core: &mut Core) {
    handle_out_with_dropped(s, core, &HashSet::new());
}

fn handle_out_with_dropped(s: &mut Scripts, core: &mut Core, dropped: &HashSet<u16>) {
    // A resource that restarts another from its onResourceStart could go on forever.
    for _ in 0..16 {
        let mut manage = Vec::new();
        for o in s.rt.take_out() {
            match o {
                Out::Print(t) => log(&t),
                Out::ClientEvent { target, name, args } => core.trigger_client(target, &name, &args),
                Out::LatentClientEvent { target, name, args, rate } => core.trigger_client_latent(target, &name, &args, rate),
                Out::State { bag, key, value } => core.send_state(&bag, &key, &value),
                Out::Convar { name, value } => core.send_blob(-1, blob::KIND_CONVAR, &blob::convar(&name, &value)),
                Out::Connect { id, verdict } => core.connecting(id, verdict),
                Out::Chat { target, line } => match u16::try_from(target) {
                    Ok(id) => core.tell(id, &line),
                    Err(_) => core.say(&line),
                },
                Out::RateLimit { name, value } => {
                    core.limits.set_convar(&name, &value);
                }
                Out::World { name, value } => {
                    core.world_convar(&name, &value);
                }
                Out::ShownName { id, name } => {
                    core.set_shown_name(id, &name);
                }
                Out::Drop { id, reason } => {
                    let shown = if reason.trim().is_empty() { "Kicked by the server." } else { reason.trim() };
                    core.put_out(id, "kicked from the server", shown, &format!("dropped: {reason}"));
                }
                Out::Admin { words, by, src, allowed } => {
                    let lines = match allowed {
                        true => admin::run_from(core, &words, &by, src),
                        false => vec![format!("Access denied for command {}.", words[0].to_ascii_lowercase())],
                    };
                    for line in lines {
                        log(&line);
                        if src != 0 {
                            core.tell(src, &line);
                        }
                    }
                }
                Out::TempBan { id, reason, by } => {
                    if let Some((_, Err(e))) = core.ban_player(id, Some(TEMP_BAN_MINUTES), &reason, &by) {
                        log(&e);
                    }
                }
                Out::VoiceMuted { id, muted } => core.set_voice_muted(id, muted),
                Out::ChatMuted { id, muted, actor } => {
                    if actor.is_some_and(|src| src != 0 && (dropped.contains(&src) || core.player_name(src).is_none())) {
                        log(&format!("chat moderation: actor disconnected before request for player {id}"));
                    } else if dropped.contains(&id) || !core.set_chat_muted(id, muted) {
                        let error = format!("chat moderation: player {id} disconnected before the request was applied");
                        log(&error);
                        if let Some(src) = actor.filter(|src| *src != 0) {
                            core.tell(src, &error);
                        }
                    } else if let Some(src) = actor {
                        let action = if muted { "muted" } else { "unmuted" };
                        log(&format!("chat moderation: actor={src} target={id} action={action}"));
                        if src != 0 {
                            let message = if muted {
                                format!("[admin] muted chat for player {id}")
                            } else {
                                format!("[admin] unmuted chat for player {id}")
                            };
                            core.tell(src, &message);
                        }
                        core.tell(id, if muted {
                            "[admin] your chat was muted by an administrator"
                        } else {
                            "[admin] your chat was unmuted by an administrator"
                        });
                    }
                }
                Out::Pvp { id, line } => core.pvp_command(id, &line),
                Out::GlobalBlips { on } => core.set_global_blips(on),
                Out::PlayerBucket { id, bucket } => {
                    if !core.set_player_routing_bucket(id, bucket) {
                        log(&format!("SetPlayerRoutingBucket: no player {id}"));
                    }
                }
                Out::EntityBucket { net, bucket } => {
                    if !core.set_entity_routing_bucket(net, bucket) {
                        log(&format!("SetEntityRoutingBucket: no entity {net}"));
                    }
                }
                Out::VehiclePlate { net, generation, plate } => {
                    if !core.entity_view(net).is_some_and(|e| e.generation == generation) || !core.set_vehicle_plate(net, plate.text()) {
                        log(&format!("SetVehicleNumberPlateText: vehicle {net} no longer exists"));
                    }
                }
                Out::AllowTeleport { id, ms } => {
                    if dropped.contains(&id) || !core.allow_player_teleport(id, ms) {
                        log(&format!("VimpAllowTeleport: player {id} disconnected before the request was applied"));
                    }
                }
                Out::Resource { verb, name } => manage.push((verb, name)),
            }
        }
        if manage.is_empty() {
            return;
        }
        for (verb, name) in manage {
            for l in s.mgr.run(&mut s.rt, core, &verb, name.as_deref()) {
                log(&l);
            }
        }
        sync_features(s, core, false);
    }
    log("resource commands keep asking for more: the rest is dropped");
    for o in s.rt.take_out() {
        if let Out::Print(t) = o {
            log(&t);
        }
    }
}

/// The console's `resmon`: one line per resource, the busiest first.
fn resmon_lines(rows: &[blob::ResUsage]) -> Vec<String> {
    let mut rows = rows.to_vec();
    rows.sort_by(|a, b| b.ms_per_s.total_cmp(&a.ms_per_s));
    let mut out = vec![format!("{:<28} {:>9} {:>9} {:>10}", "resource", "ms/s", "peak ms", "memory")];
    for r in &rows {
        out.push(format!("{:<28} {:>9.2} {:>9.2} {:>7} KiB", r.name, r.ms_per_s, r.peak_ms, r.mem_kb));
    }
    let (ms, kb): (f32, u64) = rows.iter().fold((0.0, 0), |(m, k), r| (m + r.ms_per_s, k + r.mem_kb as u64));
    out.push(format!("{} resource(s): {ms:.2} ms of every second, {kb} KiB of Lua", rows.len()));
    out
}

/// What players did, to the scripts.
fn handle_in(scripts: Option<&mut Scripts>, core: &mut Core) {
    let ins = core.take_script_in();
    handle_in_batch(scripts, core, ins);
}

fn handle_in_batch(scripts: Option<&mut Scripts>, core: &mut Core, ins: Vec<ScriptIn>) {
    // IDs can be reused within one receive batch. Events carrying a dropped ID cannot safely be
    // attributed to either connection without a generation number.
    let dropped: HashSet<u16> = ins.iter().filter_map(|i| match i {
        ScriptIn::Dropped { id, .. } => Some(*id),
        _ => None,
    }).collect();
    let Some(s) = scripts else {
        for i in ins {
            match i {
                ScriptIn::ScriptsReady { id } => core.send_resources(id),
                // With no scripts there are no access lists: no player may.
                ScriptIn::Command { from, .. } => core.tell(from, "Access denied: this server has no admins."),
                ScriptIn::CommandFallback { from, .. } if !dropped.contains(&from) => core.tell(from, "Unknown command."),
                ScriptIn::Resmon { from } => core.send_blob(from as i32, blob::KIND_RESMON, &blob::resmon(blob::RESMON_NO_SCRIPTS, &[])),
                ScriptIn::Devtools { from } => core.send_blob(from as i32, blob::KIND_DEVTOOLS, &[0]),
                ScriptIn::WeaponDamage { from, target, damage, weapon } => core.deliver_hurt(from, target, damage, weapon),
                ScriptIn::Chat { from, name, line } if !dropped.contains(&from) => core.deliver_chat(from, &name, &line),
                _ => {}
            }
        }
        return;
    };
    for i in ins {
        let rt = &mut s.rt;
        match i {
            ScriptIn::Connecting { id, name, endpoint, license, discord_pass } => {
                rt.player_connecting_with(id, &name, &endpoint, license.as_deref(), discord_pass)
            }
            ScriptIn::ConnectingGone { id } => rt.connecting_gone(id),
            ScriptIn::Joined { id, name, old } => {
                let ep = core.player_addr(id).map(|a| a.to_string()).unwrap_or_default();
                let lic = core.player_license(id).map(str::to_string);
                rt.set_player_uid(id, core.player_uid(id));
                rt.player_joined_from(old, id, &name, &ep, lic.as_deref());
            }
            ScriptIn::Dropped { id, reason } => rt.player_dropped(id, &reason),
            ScriptIn::ScriptsReady { id } => {
                let t = id as i32;
                for (n, v) in rt.replicated_convars() {
                    core.send_blob(t, blob::KIND_CONVAR, &blob::convar(&n, &v));
                }
                for (bag, key, value) in rt.replicated_state() {
                    // An entity's bag comes when the entity comes into range (EntitySeen).
                    if bag.starts_with("entity:") {
                        continue;
                    }
                    core.send_blob(t, blob::KIND_STATE, &blob::state(&bag, &key, &value));
                }
                core.send_resources(id);
            }
            ScriptIn::Event { from, name, args } => rt.net_event(from, &name, &args),
            ScriptIn::State { from, bag, key, value } => rt.client_state(from, &bag, &key, value),
            ScriptIn::Command { from, line } => {
                rt.command(&line, from);
            }
            ScriptIn::Devtools { from } => {
                let may = rt.player_may(from, "vimp.nui_devtools");
                core.send_blob(from as i32, blob::KIND_DEVTOOLS, &[may as u8]);
            }
            ScriptIn::Resmon { from } => {
                let body = if rt.player_may(from, "command.resmon") {
                    blob::resmon(blob::RESMON_OK, &rt.resmon())
                } else {
                    blob::resmon(blob::RESMON_DENIED, &[])
                };
                core.send_blob(from as i32, blob::KIND_RESMON, &body);
            }
            ScriptIn::WeaponDamage { from, target, damage, weapon } => {
                if rt.weapon_damage_event(from, target, damage, weapon) {
                    core.hurt_canceled();
                } else {
                    core.deliver_hurt(from, target, damage, weapon);
                }
            }
            ScriptIn::CommandFallback { from, line } => {
                if !dropped.contains(&from) && !core.reject_muted_chat(from) {
                    // A stale command list can route a known command here. Use the live, ACE-checked registry first.
                    let cmd = line.trim_start_matches('/').trim_start();
                    if !rt.command(cmd, from) && !rt.command_fallback(from, cmd) {
                        core.tell(from, "Unknown command.");
                    }
                }
            }
            ScriptIn::Chat { from, name, line } => {
                if !dropped.contains(&from) && !core.reject_muted_chat(from) && !rt.chat_message_event(from, &name, &line) {
                    core.deliver_chat(from, &name, &line);
                }
            }
            ScriptIn::PlayerScope { for_player, other, entered } => rt.player_scope(for_player, other, entered),
            ScriptIn::WeaponDropped { drop, by, weapon, ammo, pos } => rt.weapon_dropped(drop, by, weapon, ammo, pos),
            ScriptIn::WeaponDropGone { drop, by } => rt.weapon_drop_gone(drop, by),
            ScriptIn::PlayerWeapon { id, weapon } => rt.player_weapon(id, weapon),
            ScriptIn::Model { net, owner, kind, model, was } => rt.entity_model(net, owner, kind, model, was),
            ScriptIn::EntityCreated { net, owner, kind, generation } => {
                if kind == vimp_proto::ENTITY_VEHICLE {
                    if let Some(vehicle) = core.entity_view(net).filter(|e| e.generation == generation) {
                        rt.sync_new_vehicle(vehicle);
                    }
                }
                rt.entity_created(net, owner, kind);
            }
            ScriptIn::EntityRemoved { net } => rt.entity_removed(net),
            ScriptIn::EntitySeen { for_player, net } => {
                for (key, value) in rt.replicated_bag(&format!("entity:{net}")) {
                    core.send_entity_state_snapshot(for_player, net, &key, &value);
                }
            }
            ScriptIn::Life { id, dead, killer, weapon } => rt.player_life(id, dead, killer, weapon),
            ScriptIn::MoveSuspicious { id, speed, from, to } => rt.player_move_suspicious(id, speed, from, to),
        }
        handle_out_with_dropped(s, core, &dropped);
    }
}

/// vimp_client_logs: appends the players' logs to their files, within the size limits.
struct ClientLogs {
    dir: std::path::PathBuf,
    max_file: u64,
    max_total: u64,
    total: u64,
    sizes: std::collections::HashMap<String, u64>,
    full_said: bool,
}

impl ClientLogs {
    fn new(dir: std::path::PathBuf, max_file: u64, max_total: u64) -> Self {
        fn walk(d: &std::path::Path) -> u64 {
            std::fs::read_dir(d)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| match e.file_type() {
                            Ok(t) if t.is_dir() => walk(&e.path()),
                            Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
                            Err(_) => 0,
                        })
                        .sum()
                })
                .unwrap_or(0)
        }
        let total = walk(&dir);
        ClientLogs { dir, max_file, max_total, total, sizes: Default::default(), full_said: false }
    }

    /// Appends `text` to `file`; a console line when something went wrong or a limit was reached (once).
    fn append(&mut self, file: &str, text: &[u8]) -> Option<String> {
        use std::io::Write;
        if self.total + text.len() as u64 > self.max_total {
            if !self.full_said {
                self.full_said = true;
                return Some(format!("client logs: {} holds {} MB, vimp_client_logs_total_mb: no more is written", self.dir.display(), self.total >> 20));
            }
            return None;
        }
        let size = self.sizes.entry(file.to_string()).or_insert(0);
        if *size >= self.max_file {
            return None;
        }
        let path = self.dir.join(file);
        if let Some(d) = path.parent() {
            if let Err(e) = std::fs::create_dir_all(d) {
                return Some(format!("client logs: cannot make {}: {e}", d.display()));
            }
        }
        let mut f = match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            Ok(f) => f,
            Err(e) => return Some(format!("client logs: cannot open {}: {e}", path.display())),
        };
        let mut out = text.to_vec();
        if *size + out.len() as u64 >= self.max_file {
            out.extend_from_slice(b"\n# server: this file reached vimp_client_log_max_mb; the rest of this visit is not kept\n");
        }
        if let Err(e) = f.write_all(&out) {
            return Some(format!("client logs: cannot write {}: {e}", path.display()));
        }
        *size += out.len() as u64;
        self.total += out.len() as u64;
        None
    }
}

fn log(s: &str) {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    let line = format!("[{:02}:{:02}:{:02}] {s}", (t / 3600) % 24, (t / 60) % 60, t % 60);
    println!("{line}");
    let said = CONSOLE.lock().map(|mut c| c.line(&line)).unwrap_or(None);
    if let Some(m) = said {
        println!("[{:02}:{:02}:{:02}] {m}", (t / 3600) % 24, (t / 60) % 60, t % 60);
    }
}

/// vimp_server_log: the console also goes to a file, one per start. Lines logged before the cfg was read wait in
/// `early` (up to EARLY_LINES) and go first, so the file has the whole start.
struct ConsoleFile {
    early: Vec<String>,
    decided: bool,
    file: Option<std::fs::File>,
    /// Bytes that may still be written before the folder holds vimp_server_log_total_mb.
    left: u64,
}

const EARLY_LINES: usize = 500;

static CONSOLE: std::sync::Mutex<ConsoleFile> =
    std::sync::Mutex::new(ConsoleFile { early: Vec::new(), decided: false, file: None, left: 0 });

impl ConsoleFile {
    /// Keeps or writes one console line; a line for the console when the file stops (full, or a write failed).
    fn line(&mut self, line: &str) -> Option<String> {
        use std::io::Write;
        if !self.decided {
            if self.early.len() < EARLY_LINES {
                self.early.push(line.to_string());
            }
            return None;
        }
        let f = self.file.as_mut()?;
        let n = line.len() as u64 + 1;
        if n > self.left {
            self.file = None;
            return Some("server log: the folder reached vimp_server_log_total_mb: the rest of this run is not written".into());
        }
        if let Err(e) = writeln!(f, "{line}") {
            self.file = None;
            return Some(format!("server log: cannot write: {e}: the rest of this run is not written"));
        }
        self.left -= n;
        None
    }

    /// After the cfg: the file of this start (when vimp_server_log is on) with the lines kept so far, or none.
    /// Returns what to say on the console.
    fn open(&mut self, dir: Option<(&std::path::Path, u64, u64)>) -> Option<String> {
        use std::io::Write;
        self.decided = true;
        let early = std::mem::take(&mut self.early);
        let (dir, max_total, unix) = dir?;
        let held = dir_size(dir);
        if held >= max_total {
            return Some(format!(
                "server log: {} holds {} MB, vimp_server_log_total_mb {}: this run is not written",
                dir.display(),
                held >> 20,
                max_total >> 20
            ));
        }
        let (y, mo, d, h, mi, s) = vimp_server::utc(unix);
        let path = dir.join(format!("{y:04}-{mo:02}-{d:02}_{h:02}-{mi:02}-{s:02}.log"));
        let file = std::fs::create_dir_all(dir).and_then(|_| std::fs::OpenOptions::new().create(true).append(true).open(&path));
        match file {
            Ok(mut f) => {
                let mut left = max_total - held;
                for l in &early {
                    let n = l.len() as u64 + 1;
                    if n > left || writeln!(f, "{l}").is_err() {
                        break;
                    }
                    left -= n;
                }
                self.file = Some(f);
                self.left = left;
                Some(format!(
                    "server log: on: this console also goes to {} (UTC name; {} MB there of {}, vimp_server_log_total_mb)",
                    path.display(),
                    held >> 20,
                    max_total >> 20
                ))
            }
            Err(e) => Some(format!("server log: cannot write {}: {e}: the console is not kept", path.display())),
        }
    }
}

/// The bytes of the files in a folder and its folders.
fn dir_size(d: &std::path::Path) -> u64 {
    std::fs::read_dir(d)
        .map(|rd| {
            rd.flatten()
                .map(|e| match e.file_type() {
                    Ok(t) if t.is_dir() => dir_size(&e.path()),
                    Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

/// The key in `path` (64 hex digits), or a new one written there; `true` with a new one.
fn resource_key(path: &std::path::Path) -> Result<([u8; 32], bool), String> {
    if let Ok(t) = std::fs::read_to_string(path) {
        let k = vimp_proto::sha256::from_hex(t.trim()).ok_or_else(|| format!("{} is not a key (64 hex digits)", path.display()))?;
        return Ok((k, false));
    }
    let k = vimp_server::os_random().ok_or("no random source for a key")?;
    std::fs::write(path, vimp_proto::sha256::hex(&k) + "\n").map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok((k, true))
}

/// What the console says about resources.key at `path` (absolute), for each outcome of `resource_key`.
fn resource_key_line(path: &std::path::Path, r: &Result<([u8; 32], bool), String>) -> String {
    match r {
        Ok((_, true)) => format!(
            "resources: made a new key in {}; keep this file (back it up, copy it when you move the server) and keep it \
             private: a new key makes every player download the resources again",
            path.display()
        ),
        Ok((_, false)) => format!("resources: client files sealed with {}", path.display()),
        Err(e) => format!("resources: WARNING: no key from {} ({e}): the cache and the launcher get the files unsealed", path.display()),
    }
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|a| a == "check") {
        args.next();
        // Normal diagnostics can quote arbitrary cfg values. Never mix them with a check report.
        let notices = std::cell::Cell::new(0usize);
        let (bind, cfg, opts) = config(args, true, &|_| notices.set(notices.get() + 1));
        std::process::exit(preflight::run(&bind, &cfg, &opts, notices.get()));
    }
    let (bind, cfg, opts) = config(args, false, &log);
    let sock = UdpSocket::bind(&bind).unwrap_or_else(|e| {
        eprintln!("cannot bind {bind}: {e}");
        std::process::exit(1)
    });
    sock.set_read_timeout(Some(Duration::from_millis(5))).expect("read timeout");
    log(&format!(
        "VI:MP server \"{}\" v{} on {bind} (protocol {VERSION}, {} Hz, range {} m, max {}{})",
        cfg.name,
        env!("CARGO_PKG_VERSION"),
        cfg.tick_hz,
        cfg.range_in,
        cfg.max,
        if cfg.password.is_some() { ", password" } else { "" }
    ));
    log(&format!(
        "pvp: rule {} (vimp_pvp); hits capped at {} damage, {}/s, {} m; /passive, /pvp, /pvp status{}",
        cfg.pvp.name(),
        vimp_server::combat::DAMAGE_CAP,
        vimp_server::combat::HIT_RATE,
        vimp_server::combat::HIT_RANGE_M,
        if cfg.pvp == vimp_server::pvp::Rule::Teams { ", /team N" } else { "" }
    ));
    let start = Instant::now();
    let ms = || start.elapsed().as_millis() as u64;
    let cfg_max = cfg.max;
    let server_name = cfg.name.clone();
    let locked = cfg.password.is_some();
    let port = bind.parse::<std::net::SocketAddr>().map(|a| a.port()).unwrap_or(DEFAULT_PORT);
    let tick_hz = cfg.tick_hz;
    let recv_batch_cfg = cfg.recv_batch;
    log(&match &cfg.min_client {
        Some(v) => format!("clients: VI:MP {v} or newer (vimp_min_client_version; off lets in any)"),
        None => "clients: any version (vimp_min_client_version off)".to_string(),
    });
    // vimp_server_log: this console to a file too, beside server.cfg unless the path is absolute.
    {
        let base = opts.cfg_path.as_ref().and_then(|p| std::path::Path::new(p).parent().map(|d| d.to_path_buf())).unwrap_or_default();
        let dir = base.join(&cfg.server_log_dir);
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        let on = cfg.server_log.then_some((dir.as_path(), cfg.server_log_total_mb << 20, unix));
        let said = CONSOLE.lock().map(|mut c| c.open(on)).unwrap_or(None);
        if let Some(m) = said {
            log(&m);
        }
    }
    // Game files (integrity.rs): the releases clients say they are, looked up beside server.cfg or on GitHub.
    let mut lookups = {
        let base = opts.cfg_path.as_ref().and_then(|p| std::path::Path::new(p).parent().map(|d| d.to_path_buf())).unwrap_or_default();
        vimp_server::integrity::Lookups::new(&base)
    };
    log(&format!(
        "integrity: players' games report their program files; only VI:MP's own in mods, nothing unsigned from outside the game's folder ({} allowed, {} blocked by server.cfg)",
        cfg.integrity.allowed.len(),
        cfg.integrity.blocked.len()
    ));
    // vimp_client_logs: the players' log files, beside server.cfg unless the path is absolute.
    let mut client_logs = cfg.client_logs.then(|| {
        let base = opts.cfg_path.as_ref().and_then(|p| std::path::Path::new(p).parent().map(|d| d.to_path_buf())).unwrap_or_default();
        let w = ClientLogs::new(base.join(&cfg.client_logs_dir), cfg.client_log_max_mb << 20, cfg.client_logs_total_mb << 20);
        log(&format!(
            "client logs: on: players' games send their log to {} ({} MB a file, {} MB in all; {} MB there now)",
            w.dir.display(),
            cfg.client_log_max_mb,
            cfg.client_logs_total_mb,
            w.total >> 20
        ));
        w
    });
    let mut core = Core::new(cfg);
    core.set_unix_time(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs());
    // resources.key beside server.cfg: the key the client files are sealed with for the players' cache and the
    // launcher's download. Made once and kept, so a restart does not make every player download them again.
    {
        let dir = opts.cfg_path.as_deref().and_then(|p| std::path::Path::new(p).parent()).unwrap_or(std::path::Path::new("."));
        let path = dir.join("resources.key");
        let path = std::path::absolute(&path).unwrap_or(path);
        let r = resource_key(&path);
        log(&resource_key_line(&path, &r));
        if let Ok((k, _)) = r {
            core.set_file_key(k);
        }
    }
    // `record` writes into recordings/ beside server.cfg (the working folder without one).
    if let Some(p) = &opts.cfg_path {
        core.set_record_dir(std::path::Path::new(p).parent().unwrap_or(std::path::Path::new(".")).join("recordings"));
    }
    // bans.json beside server.cfg. One that cannot be read stops the server: an empty list written
    // over it would lose every ban.
    if let Some(p) = &opts.cfg_path {
        let path = std::path::Path::new(p).parent().unwrap_or(std::path::Path::new(".")).join("bans.json");
        match Bans::load(&path) {
            Ok(b) => core.set_bans(b),
            Err(e) => {
                log(&format!("bans: {e}"));
                std::process::exit(1)
            }
        }
    }
    // player-ids.txt beside server.cfg (the number each license keeps here, uids.rs). As with bans, one that cannot be
    // read stops the server: numbers given again from 1 would name other players.
    if let Some(p) = &opts.cfg_path {
        let path = std::path::Path::new(p).parent().unwrap_or(std::path::Path::new(".")).join(vimp_server::uids::FILE);
        match vimp_server::uids::Uids::load(&path) {
            Ok(u) => {
                if !u.is_empty() {
                    log(&format!("player ids: {} player(s) have a number here ({})", u.len(), path.display()));
                }
                core.set_uids(u);
            }
            Err(e) => {
                log(&format!("player ids: {e}"));
                std::process::exit(1)
            }
        }
    }
    // server-keys.txt beside server.cfg (per-server keys, keys.rs). As with bans, one that cannot be read stops the
    // server: an empty list written over it would free every linked license.
    if let Some(p) = &opts.cfg_path {
        let path = std::path::Path::new(p).parent().unwrap_or(std::path::Path::new(".")).join(vimp_server::keys::FILE);
        match vimp_server::keys::Links::load(&path) {
            Ok(l) => {
                if !l.is_empty() {
                    log(&format!("server keys: {} license(s) linked to a per-server key ({})", l.len(), path.display()));
                }
                core.set_links(l);
            }
            Err(e) => {
                log(&format!("server keys: {e}"));
                std::process::exit(1)
            }
        }
    }
    let max = cfg_max;
    let mut public: Vec<(String, String)> = Vec::new();
    let mut rt = load_resources(&opts, &mut core, &mut public, start);
    // load_server_icon: the picture the server lists show beside the name.
    // load_server_banner: the wide one a list shows over the server's details.
    let picture = |what: &str, path: Option<&std::path::PathBuf>, max: usize, check: fn(&[u8]) -> Result<(), String>| {
        path.and_then(|p| match vimp_server::http::Picture::load(p, max, check) {
            Ok(pic) => {
                log(&format!("server.cfg: load_server_{what} {}: {} bytes, version {}", p.display(), pic.png.len(), pic.version));
                Some(std::sync::Arc::new(pic))
            }
            Err(e) => {
                log(&format!("server.cfg: load_server_{what} {}: {e}: no {what}", p.display()));
                None
            }
        })
    };
    let cfg = opts.cfg.as_ref();
    let icon = picture("icon", cfg.and_then(|c| c.icon.as_ref()), vimp_server::http::ICON_MAX_BYTES, vimp_server::http::check_icon);
    let banner = picture("banner", cfg.and_then(|c| c.banner.as_ref()), vimp_server::http::BANNER_MAX_BYTES, vimp_server::http::check_banner);
    // FXServer's info.json, players.json and dynamic.json, on the TCP port of the same number.
    let mut http = match vimp_server::http::Http::bind(&bind) {
        Ok(h) => Some(h),
        Err(e) => {
            log(&format!("http: cannot listen on tcp {bind}: {e} (no info.json)"));
            None
        }
    };
    let mut observer = opts.health_port.and_then(|port| match vimp_server::observability::Observer::listen(port, tick_hz) {
        Ok(o) => {
            log(&format!("health: local read-only listener on http://{}/healthz", o.addr()));
            Some(o)
        }
        Err(e) => {
            log(&format!("health: cannot listen on 127.0.0.1:{port}: {e} (disabled)"));
            None
        }
    });
    let mut master = match &opts.master {
        Some(url) => {
            if bind.starts_with("127.") || bind.starts_with("localhost") {
                log(&format!("masterlist: sv_master 1, but the server listens on {bind} only: players elsewhere cannot join (bind 0.0.0.0)"));
            }
            log(&format!("masterlist: publishing to {url} every {} s", vimp_server::master::INTERVAL.as_secs()));
            Some(vimp_server::master::Master::new(url, Instant::now()))
        }
        None => {
            log("masterlist: off (set sv_master 1 in server.cfg to be listed)");
            None
        }
    };
    // A listed server asks the home router for its ports (UPnP, upnp.rs), so it can be reached without forwarding them
    // by hand. Not one that listens on this PC only, and not over IPv6 (no NAT there).
    let mut port_map = match bind.parse::<std::net::SocketAddr>() {
        Ok(a) if opts.master.is_some() && a.is_ipv4() && !a.ip().is_loopback() => {
            Some(vimp_server::upnp::PortMap::new(a, Instant::now()))
        }
        _ => None,
    };
    // The console: lines typed into the server's window run as commands (RegisterCommand, source 0).
    let (con_tx, con_rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut line = String::new();
        while std::io::stdin().read_line(&mut line).map(|n| n > 0).unwrap_or(false) {
            let _ = con_tx.send(std::mem::take(&mut line));
        }
    });
    let period = Duration::from_micros(1_000_000 / tick_hz.max(1) as u64);
    let mut next_tick = Instant::now() + period;
    let mut next_stats = Instant::now() + STATS_EVERY;
    let (mut pkts_in, mut pkts_out, mut bytes_out) = (0u64, 0u64, 0u64);
    let mut buf = [0u8; 1500];
    // vimp_recv_batch (see Config::recv_batch); and for the stats line: the longest pass (its work, not its wait),
    // how late the latest tick ran, the most datagrams read in one pass.
    let recv_batch = recv_batch_cfg.max(1);
    let mut wait_set = Duration::from_millis(5);
    let (mut pass_max, mut tick_late_max, mut batch_max) = (Duration::ZERO, Duration::ZERO, 0usize);
    log(&format!(
        "loop: up to {recv_batch} datagram(s) a pass (vimp_recv_batch){}",
        if recv_batch > 1 { ", waiting no longer than until the next tick" } else { ", 5 ms waits (as before)" }
    ));
    loop {
        if recv_batch > 1 {
            let wait = next_tick.saturating_duration_since(Instant::now()).clamp(Duration::from_millis(1), Duration::from_millis(5));
            if wait.as_millis() != wait_set.as_millis() && sock.set_read_timeout(Some(wait)).is_ok() {
                wait_set = wait;
            }
        }
        match sock.recv_from(&mut buf) {
            Ok((n, from)) => {
                pkts_in += 1;
                core.on_datagram(from, &buf[..n], ms());
                // The ones already waiting, in this pass too.
                let mut got = 1;
                if recv_batch > 1 && sock.set_nonblocking(true).is_ok() {
                    while got < recv_batch {
                        match sock.recv_from(&mut buf) {
                            Ok((n, from)) => {
                                pkts_in += 1;
                                got += 1;
                                core.on_datagram(from, &buf[..n], ms());
                            }
                            Err(_) => break,
                        }
                    }
                    let _ = sock.set_nonblocking(false);
                }
                batch_max = batch_max.max(got);
            }
            // Timeouts, and on Windows the ICMP "port unreachable" of an earlier send
            // (WSAECONNRESET): the peer is gone, the timeout drops it.
            Err(_) => {}
        }
        let pass_start = Instant::now();
        handle_in(rt.as_mut(), &mut core);
        if let Some(s) = rt.as_mut() {
            if s.rt.pump() {
                handle_out(s, &mut core);
            }
        }
        if let Some(h) = &mut http {
            h.poll(|| vimp_server::http::Info {
                version: env!("CARGO_PKG_VERSION").to_string(),
                min_client: core.cfg.min_client.clone(),
                max,
                hostname: core.cfg.name.clone(),
                players: core.player_ids().into_iter().map(|id| (id, core.player_shown_name(id).unwrap_or("").to_string(), core.player_ping(id))).collect(),
                resources: rt.as_ref().map(|s| s.rt.resource_names()).unwrap_or_default(),
                vars: rt.as_ref().map_or_else(|| public.clone(), |s| s.rt.browser_vars(&public)),
                icon: icon.clone(),
                banner: banner.clone(),
                chat_commands: core.chat_commands(),
                chat_fallback: core.features().chat && rt.as_ref().is_some_and(|s| s.rt.has_command_fallback()),
                files: core.file_index(),
                stream: core.stream_index(),
                password: core.password(),
            });
        }
        while let Ok(line) = con_rx.try_recv() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            // "say <text>": a chat line from the server to every player.
            if let Some(text) = line.strip_prefix("say ") {
                core.say(text);
                log(&format!("chat: (server): {}", text.trim()));
                continue;
            }
            let Some(s) = rt.as_mut() else {
                let words = resources::words(line);
                if words.first().is_some_and(|w| admin::COMMANDS.contains(&w.to_ascii_lowercase().as_str())) {
                    for l in admin::run(&mut core, &words, "console") {
                        log(&l);
                    }
                } else {
                    log(&format!("unknown command: {line} (resource commands need --cfg)"));
                }
                continue;
            };
            // "resmon": what each resource's Lua takes (the F8 console shows the same to its admins).
            if line.eq_ignore_ascii_case("resmon") {
                for l in resmon_lines(&s.rt.resmon()) {
                    log(&l);
                }
                continue;
            }
            // "profiler": records what every resource's scripts run (docs/CONSOLE.md).
            let words: Vec<&str> = line.split_whitespace().collect();
            if words[0].eq_ignore_ascii_case("profiler") {
                let base = opts.cfg_path.as_ref().and_then(|p| std::path::Path::new(p).parent()).unwrap_or(std::path::Path::new(""));
                for l in s.rt.profiler_command(&words, &base.join("profiles")) {
                    log(&l);
                }
                continue;
            }
            if !s.rt.command(line, 0) {
                log(&format!("unknown command: {line}"));
            }
            handle_out(s, &mut core);
        }
        let now = Instant::now();
        if let Some(m) = master.as_mut() {
            let line = m.poll(now, || vimp_server::master::Heartbeat {
                name: server_name.clone(),
                port,
                players: core.player_ids().len(),
                max_players: max,
                version: env!("CARGO_PKG_VERSION").to_string(),
                locked,
            });
            if let Some(l) = line {
                log(&l);
            }
        }
        if let Some(l) = port_map.as_mut().and_then(|p| p.poll(now)) {
            log(&l);
        }
        if let Some(s) = rt.as_mut() {
            let lines = s.mgr.poll(&mut s.rt, &mut core, now);
            for l in &lines {
                log(l);
            }
            if !lines.is_empty() {
                handle_out(s, &mut core);
                sync_features(s, &mut core, false);
            }
        }
        if now >= next_tick {
            let lateness = now - next_tick;
            tick_late_max = tick_late_max.max(lateness);
            if let Some(s) = rt.as_mut() {
                for id in core.player_ids() {
                    s.rt.set_player_pos(id, core.player_pos(id));
                    s.rt.set_player_ping(id, core.player_ping(id));
                }
                s.rt.sync_entities(core.entity_views());
                s.rt.tick();
                handle_out(s, &mut core);
                core.set_script_commands(s.rt.command_names());
            }
            core.step(ms());
            if let Some(o) = observer.as_mut() {
                let at = Instant::now();
                o.tick(at, lateness, || vimp_server::observability::Counters {
                    players: core.player_count(),
                    capacity: max,
                    entities: core.entity_count(),
                    scripts: rt.as_ref().map(|s| s.rt.observability_metrics()),
                });
            }
            next_tick += period;
            if next_tick < now {
                next_tick = now + period;
            }
        }
        core.poll(ms());
        for (to, b) in core.take_out() {
            if sock.send_to(&b, to).is_ok() {
                pkts_out += 1;
                bytes_out += b.len() as u64;
            }
        }
        for (version, official) in lookups.poll(core.take_integrity_wants()) {
            core.set_official(&version, official);
        }
        let logs = core.take_client_logs();
        if let Some(w) = client_logs.as_mut() {
            for (file, text) in logs {
                if let Some(l) = w.append(&file, &text) {
                    log(&l);
                }
            }
        }
        for line in core.log.drain(..) {
            log(&line);
        }
        if now >= next_stats {
            let secs = STATS_EVERY.as_secs_f64();
            let names = core.player_names();
            log(&format!(
                "{} player(s) [{}], {} entities | in {:.0} pkt/s | out {:.0} pkt/s, {:.1} KB/s | loop: longest pass {:.1} ms, tick up to {:.1} ms late, up to {} datagram(s) a pass",
                names.len(),
                names.join(", "),
                core.entity_count(),
                pkts_in as f64 / secs,
                pkts_out as f64 / secs,
                bytes_out as f64 / secs / 1024.0,
                pass_max.as_secs_f64() * 1000.0,
                tick_late_max.as_secs_f64() * 1000.0,
                batch_max
            ));
            (pkts_in, pkts_out, bytes_out) = (0, 0, 0);
            (pass_max, tick_late_max, batch_max) = (Duration::ZERO, Duration::ZERO, 0);
            next_stats = now + STATS_EVERY;
        }
        pass_max = pass_max.max(pass_start.elapsed());
    }
}

#[cfg(test)]
mod resource_lifecycle_tests {
    use super::*;
    use std::{fs, path::Path};

    fn resource(root: &Path, name: &str, extra: &str, script: &str) {
        let dir = root.join("resources").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("fxmanifest.lua"), format!("fx_version 'cerulean'\nserver_script 's.lua'\nclient_script 'c.lua'\n{extra}")).unwrap();
        fs::write(dir.join("s.lua"), script).unwrap();
        fs::write(dir.join("c.lua"), "-- client file").unwrap();
    }

    #[test]
    fn resource_starting_veto_covers_cfg_console_dependencies_and_restart() {
        let root = std::env::temp_dir().join(format!("vimp-starting-veto-{}", std::process::id()));
        resource(&root, "guard", "", r#"
            local attempts = 0
            RegisterCommand('policy', function(_, args) SetConvar('deny', args[1]) end, false)
            AddEventHandler('nested', function() end)
            AddEventHandler('onResourceStarting', function(name)
                if name ~= 'target' then return end
                attempts = attempts + 1
                SetConvar('attempts', tostring(attempts))
                if GetConvar('deny', 'yes') == 'yes' then
                    CancelEvent()
                    TriggerEvent('nested') -- its uncanceled result does not undo the outer veto
                end
            end)
            RegisterCommand('probe', function()
                SetConvar('exported', tostring(pcall(function() return exports.target:ready() end)))
            end, false)
            AddEventHandler('onResourceStart', function(name)
                if name == 'target' then SetConvar('post', tostring(attempts)) end
            end)
        "#);
        resource(&root, "target", "", r#"
            SetConvar('ran', 'yes')
            RegisterCommand('targetcmd', function() end, false)
            exports('ready', function() return true end)
        "#);
        resource(&root, "child", "dependency 'target'", "SetConvar('child_ran', 'yes')");
        resource(&root, "other", "", "SetConvar('other_ran', 'yes')");
        let file = root.join("server.cfg");
        fs::write(&file, "set vimp_db off\nensure guard\nensure child\nensure other\n").unwrap();
        let opts = Opts { json: false, resource_doctor: false, cfg: Some(ServerCfg::load(&file).unwrap()), cfg_path: Some(file.to_str().unwrap().into()), resources: None, health_port: None, master: None };
        let mut core = Core::new(Config::default());
        let mut s = load_resources(&opts, &mut core, &mut Vec::new(), Instant::now()).unwrap();
        assert_eq!(s.mgr.started(), ["guard", "other"]);
        assert_eq!(core.client_resource_names(), ["guard", "other"]);
        assert_eq!(s.rt.convar("other_ran").as_deref(), Some("yes"));
        assert_eq!(s.rt.convar("attempts").as_deref(), Some("1"));
        for name in ["ran", "child_ran", "post"] {
            assert_eq!(s.rt.convar(name), None, "{name}");
        }
        assert!(!s.rt.command("targetcmd", 0));
        assert!(s.rt.command("probe", 0));
        assert_eq!(s.rt.convar("exported").as_deref(), Some("false"));

        // An independent, later console command can try again. The veto is per event.
        assert!(s.rt.command("policy no", 0));
        assert!(s.rt.command("ensure child", 0));
        handle_out(&mut s, &mut core);
        assert!(s.rt.command("targetcmd", 0));
        assert!(s.rt.command("probe", 0));
        assert_eq!(s.rt.convar("exported").as_deref(), Some("true"));
        assert_eq!(s.rt.convar("post").as_deref(), Some("2"));
        assert_eq!(s.rt.convar("child_ran").as_deref(), Some("yes"));
        assert_eq!(core.client_resource_names(), ["guard", "other", "target", "child"]);

        // Restart stops the previous versions. A veto leaves both stopped and is not
        // retried while restoring the dependent; an unrelated resource remains available.
        assert!(s.rt.command("policy yes", 0));
        assert!(s.rt.command("restart target", 0));
        handle_out(&mut s, &mut core);
        assert_eq!(s.rt.convar("attempts").as_deref(), Some("3"));
        assert_eq!(s.rt.convar("post").as_deref(), Some("2"));
        assert_eq!(s.mgr.started(), ["guard", "other"]);
        assert_eq!(core.client_resource_names(), ["guard", "other"]);
        assert!(!s.rt.command("targetcmd", 0));
        assert!(s.rt.command("probe", 0));
        assert_eq!(s.rt.convar("exported").as_deref(), Some("false"));
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod vehicle_plate_tests {
    use super::*;
    use vimp_proto::{Item, Msg, ENTITY_VEHICLE};
    use vimp_server::resources::Resource;

    #[test]
    fn vehicle_plate_can_be_pinned_on_creation_but_not_by_a_stale_write() {
        let root = std::env::temp_dir().join(format!("vimp-plate-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let manifest = root.join("fxmanifest.lua");
        let script = root.join("server.lua");
        std::fs::write(&manifest, "fx_version 'cerulean'\nserver_script 'server.lua'\n").unwrap();
        std::fs::write(&script, r#"
            AddEventHandler('entityCreated', function(net, _, kind)
                if kind == 2 then SetVehicleNumberPlateText(net, 'a1') end
            end)
            RegisterCommand('replace', function(_, args)
                SetConvar('test_queued', tostring(SetVehicleNumberPlateText(args[1], 'STALE')))
            end)
        "#).unwrap();
        let resource = Resource::load("plates", &root).unwrap();
        let mut rt = Runtime::new(Default::default());
        rt.start(&resource).unwrap();
        let mut scripts = Scripts { rt, mgr: Manager::new(root.clone(), vec![resource]) };
        let mut core = Core::new(Config::default());
        let addr = "127.0.0.1:10001".parse().unwrap();
        core.on_datagram(addr, &Msg::Hello { version: VERSION, name: "Ana".into() }.encode(), 0);
        core.on_datagram(addr, &Msg::Rel { seq: 1, item: Item::Claim { local: 1, kind: ENTITY_VEHICLE } }.encode(), 1);
        handle_in(Some(&mut scripts), &mut core);
        let mut car = core.entity_views().into_iter().find(|e| e.kind == ENTITY_VEHICLE).unwrap();
        assert_eq!(car.plate, vimp_proto::Plate::pinned("A1"));

        // Simulate the script mirror from an earlier lifetime of this ID with the same model and owner.
        car.generation = car.generation.wrapping_sub(1);
        scripts.rt.sync_entities(vec![car]);
        assert!(scripts.rt.command(&format!("replace {}", car.net), 0));
        assert_eq!(scripts.rt.convar("test_queued").as_deref(), Some("true"));
        handle_out(&mut scripts, &mut core);
        assert_eq!(core.entity_view(car.net).unwrap().plate, car.plate);
        std::fs::remove_file(script).unwrap();
        std::fs::remove_file(manifest).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}

#[cfg(test)]
mod chat_moderation_tests {
    use super::*;
    use vimp_proto::{Item, Msg};
    use vimp_server::resources::Resource;

    #[test]
    fn operator_can_recover_unmute_after_a_later_command_conflict() {
        let root = std::env::temp_dir().join(format!("vimp-chat-command-recovery-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let manifest = root.join("fxmanifest.lua");
        let script = root.join("server.lua");
        std::fs::write(&manifest, "fx_version 'cerulean'\nserver_script 'server.lua'\n").unwrap();
        std::fs::write(&script, "\
            RegisterCommand('unmute', function() SetConvar('test_conflict_seen', '1') end, false)\n"
        ).unwrap();
        let conflict = Resource::load("conflict", &root).unwrap();
        let resources_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../server-data/resources");
        let admin = Resource::load("admin", &resources_root.join("admin")).unwrap();
        let mut rt = Runtime::new(Default::default());
        rt.start(&admin).unwrap();
        let mut core = Core::new(Config::default());
        let addr = "127.0.0.1:10001".parse().unwrap();
        core.on_datagram(addr, &Msg::Hello { version: VERSION, name: "Ana".into() }.encode(), 0);
        let mut scripts = Scripts { rt, mgr: Manager::new(resources_root.clone(), vec![admin.clone()]) };
        handle_in(Some(&mut scripts), &mut core);
        assert!(scripts.rt.command("mute 1", 0));
        handle_out(&mut scripts, &mut core);
        assert!(core.reject_muted_chat(1));

        scripts.rt.start(&conflict).unwrap();
        scripts.mgr = Manager::new(resources_root, vec![admin, conflict]);
        assert!(scripts.rt.command("unmute 1", 0));
        handle_out(&mut scripts, &mut core);
        assert_eq!(scripts.rt.convar("test_conflict_seen").as_deref(), Some("1"));
        assert!(core.reject_muted_chat(1));
        assert!(scripts.rt.command("stop conflict", 0));
        handle_out(&mut scripts, &mut core);
        assert!(!scripts.rt.is_started("conflict"));
        assert!(!scripts.rt.command("unmute 1", 0));
        assert!(core.reject_muted_chat(1));
        assert!(scripts.rt.command("restart admin", 0));
        handle_out(&mut scripts, &mut core);
        assert!(scripts.rt.is_started("admin"));
        assert!(core.reject_muted_chat(1));
        assert!(scripts.rt.command("unmute 1", 0));
        handle_out(&mut scripts, &mut core);
        assert!(!core.reject_muted_chat(1));

        std::fs::remove_file(script).unwrap();
        std::fs::remove_file(manifest).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn unknown_player_commands_fall_back_without_bypassing_chat_or_ace() {
        let root = std::env::temp_dir().join(format!("vimp-command-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let manifest = root.join("fxmanifest.lua");
        let script = root.join("server.lua");
        std::fs::write(&manifest, "fx_version 'cerulean'\nserver_script 'server.lua'\n").unwrap();
        std::fs::write(&script, r#"
            local fallback = RegisterNetEvent('__cfx_internal:commandFallback', function(command)
                SetConvar('test_command_seen', tostring(source) .. ':' .. command)
                if command == 'unknown "two words" á' then CancelEvent() end
            end)
            AddEventHandler('chatMessage', function(_, _, line) SetConvar('test_chat_seen', line) end)
            RegisterCommand('restricted', function() SetConvar('test_restricted_ran', 'yes') end, true)
            RegisterCommand('known', function() SetConvar('test_known_ran', tostring(source)) end, false)
            RegisterCommand('unlisten', function() RemoveEventHandler(fallback) end, true)
        "#).unwrap();
        let spy = Resource::load("spy", &root).unwrap();
        let mut rt = Runtime::new(Default::default());
        rt.start(&spy).unwrap();
        let mut scripts = Scripts { rt, mgr: Manager::new(root.clone(), vec![spy]) };
        let mut core = Core::new(Config::default());
        core.script_chat = true;
        let addr = "127.0.0.1:10001".parse().unwrap();
        let observer = "127.0.0.1:10002".parse().unwrap();
        for (peer, name) in [(addr, "Ana"), (observer, "Bo")] {
            core.on_datagram(peer, &Msg::Hello { version: VERSION, name: name.into() }.encode(), 0);
        }
        handle_in(Some(&mut scripts), &mut core);
        let rel = |seq, kind, data| Msg::Rel { seq, item: Item::Blob { kind, more: false, data } }.encode();
        for peer in [addr, observer] {
            core.on_datagram(peer, &rel(1, blob::KIND_HELLO_CHAT, vec![]), 1);
        }
        assert!(scripts.rt.has_command_fallback());
        // Even with RegisterNetEvent in a resource, a client event cannot raise the internal event directly.
        let forged = blob::event("__cfx_internal:commandFallback", b"\x91\xa4fake");
        core.on_datagram(addr, &rel(2, blob::KIND_EVENT, forged), 1);
        handle_in(Some(&mut scripts), &mut core);
        assert_eq!(scripts.rt.convar("test_command_seen"), None);
        let fallback = |seq, line: &str| rel(seq, blob::KIND_EVENT, blob::event(blob::CHAT_FALLBACK_REQUEST, line.as_bytes()));
        let quoted = r#"/unknown "two words" á"#;
        core.on_datagram(addr, &fallback(3, quoted), 10);
        handle_in(Some(&mut scripts), &mut core);
        let consumed = scripts.rt.convar("test_command_seen");
        assert_eq!(consumed.as_deref(), Some(r#"1:unknown "two words" á"#));
        assert_eq!(scripts.rt.convar("test_chat_seen"), None);

        // No cached commands yet: routing still handles known commands, including an ACE-denied one.
        core.on_datagram(addr, &fallback(4, "/restricted"), 1000);
        core.on_datagram(addr, &fallback(5, "/known"), 2000);
        handle_in(Some(&mut scripts), &mut core);
        assert_eq!(scripts.rt.convar("test_restricted_ran"), None);
        assert_eq!(scripts.rt.convar("test_known_ran").as_deref(), Some("1"));
        assert_eq!(scripts.rt.convar("test_command_seen"), consumed);

        core.on_datagram(addr, &fallback(6, "/private words"), 3000);
        handle_in(Some(&mut scripts), &mut core);
        assert_eq!(scripts.rt.convar("test_command_seen").as_deref(), Some("1:private words"));
        assert_eq!(scripts.rt.convar("test_chat_seen"), None);
        core.step(3050);
        let replies: Vec<_> = core.take_out().into_iter().filter_map(|(to, packet)| {
            let Some(Msg::Rel { item: Item::Blob { kind: blob::KIND_CHAT, data, .. }, .. }) = Msg::decode(&packet) else { return None; };
            blob::read_chat(&data).filter(|(_, _, line)| line == "Unknown command.").map(|_| to)
        }).collect();
        assert_eq!(replies, vec![addr]);

        // Ordinary chat has exactly its previous behavior.
        core.on_datagram(addr, &rel(7, blob::KIND_CHAT, b"/legacy".to_vec()), 4000);
        handle_in(Some(&mut scripts), &mut core);
        assert_eq!(scripts.rt.convar("test_command_seen").as_deref(), Some("1:private words"));
        assert_eq!(scripts.rt.convar("test_chat_seen").as_deref(), Some("/legacy"));

        assert!(core.set_chat_muted(1, true));
        core.on_datagram(addr, &fallback(8, "/muted"), 5000);
        handle_in(Some(&mut scripts), &mut core);
        assert_eq!(scripts.rt.convar("test_command_seen").as_deref(), Some("1:private words"));
        assert!(core.set_chat_muted(1, false));
        assert!(scripts.rt.command("unlisten", 0));
        assert!(!scripts.rt.has_command_fallback());
        // A stale client may still send a private fallback briefly; it must not go to public chat.
        core.on_datagram(addr, &fallback(9, "/stale"), 6000);
        handle_in(Some(&mut scripts), &mut core);
        assert_eq!(scripts.rt.convar("test_command_seen").as_deref(), Some("1:private words"));
        assert_eq!(scripts.rt.convar("test_chat_seen").as_deref(), Some("/legacy"));
        std::fs::remove_file(script).unwrap();
        std::fs::remove_file(manifest).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn queued_chat_is_not_attributed_to_a_replacement_connection() {
        let root = std::env::temp_dir().join(format!("vimp-chat-reused-id-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let manifest = root.join("fxmanifest.lua");
        let script = root.join("server.lua");
        std::fs::write(&manifest, "fx_version 'cerulean'\nserver_script 'server.lua'\n").unwrap();
        std::fs::write(&script, "AddEventHandler('chatMessage', function(_, _, line) SetConvar('test_chat_seen', GetConvar('test_chat_seen', '') .. ',' .. line) end)\n").unwrap();
        let spy = Resource::load("spy", &root).unwrap();
        let mut rt = Runtime::new(Default::default());
        rt.start(&spy).unwrap();
        let mut scripts = Scripts { rt, mgr: Manager::new(root.clone(), vec![spy]) };
        let mut core = Core::new(Config::default());
        core.script_chat = true;
        let addr = "127.0.0.1:10001".parse().unwrap();
        let hello = |name: &str| Msg::Hello { version: VERSION, name: name.into() }.encode();
        let chat = |seq, line: &str| Msg::Rel {
            seq,
            item: Item::Blob { kind: blob::KIND_CHAT, more: false, data: line.as_bytes().to_vec() },
        }.encode();
        core.on_datagram(addr, &hello("Original"), 0);
        handle_in(Some(&mut scripts), &mut core);
        core.on_datagram(addr, &chat(1, "stale"), 1);
        core.drop_player(1, "left");
        let mut batch = core.take_script_in();
        assert!(batch.iter().any(|i| matches!(i, ScriptIn::Chat { from: 1, line, .. } if line == "stale")));
        assert!(batch.iter().any(|i| matches!(i, ScriptIn::Dropped { id: 1, .. })));

        // Force the normal allocator to wrap while retaining the original pending events.
        for id in 2..vimp_server::deferral::TEMP_IDS {
            core.on_datagram(addr, &hello("Transient"), 2);
            assert_eq!(core.player_name(id), Some("Transient"));
            core.drop_player(id, "left");
            core.take_script_in();
            core.take_out();
        }
        core.on_datagram(addr, &hello("Replacement"), 3);
        assert_eq!(core.player_name(1), Some("Replacement"));
        let other = "127.0.0.1:10002".parse().unwrap();
        core.on_datagram(other, &hello("Other"), 3);
        core.on_datagram(other, &chat(1, "unrelated"), 3);
        batch.extend(core.take_script_in());
        handle_in_batch(Some(&mut scripts), &mut core, batch);
        assert_eq!(scripts.rt.convar("test_chat_seen").as_deref(), Some(",unrelated"));

        core.on_datagram(addr, &chat(1, "current"), 4);
        handle_in(Some(&mut scripts), &mut core);
        assert_eq!(scripts.rt.convar("test_chat_seen").as_deref(), Some(",unrelated,current"));
        std::fs::remove_file(script).unwrap();
        std::fs::remove_file(manifest).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn chat_mute_stops_chat_already_queued_behind_the_command() {
        let root = std::env::temp_dir().join(format!("vimp-moderation-race-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let manifest = root.join("fxmanifest.lua");
        let script = root.join("server.lua");
        std::fs::write(&manifest, "fx_version 'cerulean'\nserver_script 'server.lua'\n").unwrap();
        std::fs::write(&script, "AddEventHandler('chatMessage', function() SetConvar('test_chat_seen', '1') end)\n").unwrap();
        let spy = Resource::load("spy", &root).unwrap();
        let admin_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../server-data/resources/admin");
        let admin = Resource::load("admin", &admin_root).unwrap();
        let mut rt = Runtime::new(Default::default());
        rt.start(&spy).unwrap();
        rt.start(&admin).unwrap();
        assert!(rt.command("add_ace player.1 command.mute allow", 0));
        assert!(rt.command("add_ace player.1 command.unmute allow", 0));
        let mut scripts = Scripts { rt, mgr: Manager::new(root.clone(), vec![spy, admin.clone()]) };
        let mut core = Core::new(Config::default());
        core.script_chat = true;
        core.set_script_commands(scripts.rt.command_names());
        let a = "127.0.0.1:10001".parse().unwrap();
        let b = "127.0.0.1:10002".parse().unwrap();
        for (addr, name) in [(a, "Ana"), (b, "Bo")] {
            core.on_datagram(addr, &Msg::Hello { version: VERSION, name: name.into() }.encode(), 0);
        }
        handle_in(Some(&mut scripts), &mut core);
        let hello_chat = Msg::Rel {
            seq: 1,
            item: Item::Blob { kind: blob::KIND_HELLO_CHAT, more: false, data: vec![] },
        }.encode();
        core.on_datagram(a, &hello_chat, 1);
        assert!(scripts.rt.command("mute 2", 1));
        handle_out_with_dropped(&mut scripts, &mut core, &HashSet::from([2]));
        assert!(!core.reject_muted_chat(2));
        let chat = |seq, line: &str| Msg::Rel {
            seq,
            item: Item::Blob { kind: blob::KIND_CHAT, more: false, data: line.as_bytes().to_vec() },
        }.encode();
        core.on_datagram(a, &chat(2, "/mute 2"), 1000);
        core.on_datagram(b, &chat(1, "queued"), 1000);
        handle_in(Some(&mut scripts), &mut core);
        assert_eq!(scripts.rt.convar("test_chat_seen"), None);
        assert!(core.reject_muted_chat(2));
        assert!(scripts.rt.stop("admin"));
        scripts.rt.start(&admin).unwrap();
        assert!(core.reject_muted_chat(2));
        assert!(scripts.rt.command("unmute 2", 1));
        handle_out(&mut scripts, &mut core);
        assert!(!core.reject_muted_chat(2));
        let next = Msg::Rel {
            seq: 2,
            item: Item::Blob { kind: blob::KIND_CHAT, more: false, data: b"allowed".to_vec() },
        }.encode();
        core.on_datagram(b, &next, 2000);
        handle_in(Some(&mut scripts), &mut core);
        assert_eq!(scripts.rt.convar("test_chat_seen").as_deref(), Some("1"));
        assert!(scripts.rt.command("mute 2", 1));
        core.drop_player(2, "left");
        handle_out(&mut scripts, &mut core);
        core.step(4000);
        assert!(core.take_out().iter().any(|(to, bytes)| {
            *to == a && matches!(Msg::decode(bytes),
                Some(Msg::Rel { item: Item::Blob { kind: blob::KIND_CHAT, data, .. }, .. })
                    if blob::read_chat(&data).is_some_and(|(_, _, line)| line.contains("player 2 disconnected before the request was applied")))
        }));
        std::fs::remove_file(script).unwrap();
        std::fs::remove_file(manifest).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}

#[cfg(test)]
mod client_logs_tests {
    use super::ClientLogs;

    #[test]
    fn appends_per_file_and_keeps_to_the_limits() {
        let dir = std::env::temp_dir().join(format!("vimp-client-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut w = ClientLogs::new(dir.clone(), 100, 250);
        assert_eq!(w.total, 0);
        assert!(w.append("2026-12-12/10-00-00-Ana-id1.log", b"# head\n").is_none());
        assert!(w.append("2026-12-12/10-00-00-Ana-id1.log", b"one\n").is_none());
        assert!(w.append("2026-12-12/10-00-05-Bruno-id2.log", b"two\n").is_none());
        let a = std::fs::read_to_string(dir.join("2026-12-12/10-00-00-Ana-id1.log")).unwrap();
        assert_eq!(a, "# head\none\n");
        // A file stops at its size, and says so once.
        assert!(w.append("2026-12-12/10-00-00-Ana-id1.log", &[b'x'; 120]).is_none());
        assert!(w.append("2026-12-12/10-00-00-Ana-id1.log", b"more\n").is_none());
        let a = std::fs::read_to_string(dir.join("2026-12-12/10-00-00-Ana-id1.log")).unwrap();
        assert!(a.ends_with("the rest of this visit is not kept\n") && !a.contains("more"), "{a}");
        // The folder stops at its total, said once on the console; the count was read back on a new start.
        let w2 = ClientLogs::new(dir.clone(), 100, 250);
        assert_eq!(w2.total, w.total);
        let said = w.append("2026-12-12/10-00-05-Bruno-id2.log", &[b'y'; 90]);
        assert!(said.is_some_and(|l| l.contains("vimp_client_logs_total_mb")));
        assert!(w.append("2026-12-12/10-00-05-Bruno-id2.log", &[b'y'; 90]).is_none());
        assert_eq!(std::fs::read_to_string(dir.join("2026-12-12/10-00-05-Bruno-id2.log")).unwrap(), "two\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod server_log_tests {
    use super::ConsoleFile;

    fn fresh() -> ConsoleFile {
        ConsoleFile { early: Vec::new(), decided: false, file: None, left: 0 }
    }

    #[test]
    fn the_start_waits_then_goes_first_and_the_folder_has_a_limit() {
        let dir = std::env::temp_dir().join(format!("vimp-server-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // 2026-12-12 15:30:00 UTC.
        let unix = 1_797_089_400;
        let mut c = fresh();
        assert!(c.line("[15:30:00] server.cfg: something early").is_none());
        assert!(c.line("[15:30:00] VI:MP server up").is_none());
        let said = c.open(Some((dir.as_path(), 200, unix))).unwrap();
        assert!(said.starts_with("server log: on:"), "{said}");
        assert!(c.line("[15:30:01] Ana joined").is_none());
        let path = dir.join("2026-12-12_15-30-00.log");
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, "[15:30:00] server.cfg: something early\n[15:30:00] VI:MP server up\n[15:30:01] Ana joined\n");
        // Past the folder's limit: said once, then nothing more.
        let long = "x".repeat(150);
        let said = c.line(&long);
        assert!(said.is_some_and(|m| m.contains("vimp_server_log_total_mb")));
        assert!(c.line("[15:30:02] after").is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        // A new start with the folder full: not written, and said.
        let mut c2 = fresh();
        let said = c2.open(Some((dir.as_path(), 50, unix + 60))).unwrap();
        assert!(said.contains("this run is not written"), "{said}");
        assert!(c2.line("[15:31:00] nothing").is_none());
        assert!(!dir.join("2026-12-12_15-31-00.log").exists());
        // Off: the early lines are dropped, nothing is written.
        let mut off = fresh();
        assert!(off.line("[15:32:00] early").is_none());
        assert!(off.open(None).is_none());
        assert!(off.early.is_empty() && off.line("[15:32:01] later").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod resource_key_tests {
    use super::{resource_key, resource_key_line};

    #[test]
    fn made_once_then_loaded_and_the_console_says_which() {
        let dir = std::env::temp_dir().join(format!("vimp-resource-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("resources.key");
        let made = resource_key(&path);
        let (k, new) = made.clone().unwrap();
        assert!(new);
        assert!(resource_key_line(&path, &made).contains("made a new key in"));
        let loaded = resource_key(&path);
        assert_eq!(loaded, Ok((k, false)));
        assert!(resource_key_line(&path, &loaded).contains("client files sealed with"));
        std::fs::write(&path, "not a key\n").unwrap();
        let bad = resource_key(&path);
        assert!(bad.is_err());
        let line = resource_key_line(&path, &bad);
        assert!(line.contains("WARNING") && line.contains(&path.display().to_string()), "{line}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(test)]
    mod movement_config_tests {
        use super::super::{movement_config, Config};

        #[test]
        fn movement_speed_threshold_has_a_default_and_rejects_invalid_values() {
            let mut c = Config::default();
            assert_eq!(c.move_max_speed, 150.0);

            movement_config(&mut c, Some("175.5"), &crate::log);
            assert_eq!(c.move_max_speed, 175.5);

            movement_config(&mut c, Some("NaN"), &crate::log);
            assert_eq!(c.move_max_speed, 175.5);

            movement_config(&mut c, Some("0"), &crate::log);
            assert_eq!(c.move_max_speed, 175.5);
        }
    }

}
