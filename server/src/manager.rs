//! Starting, stopping and restarting resources while the server runs: FXServer's console commands
//! `start`, `stop`, `restart`, `ensure` and `refresh`, and, with `vimp_autoreload 1`, a restart of
//! a started resource when one of its files changes.
//!
//! Starting reads the resource's folder and manifest from disk, so a restart picks up every change:
//! its server scripts run in a new Lua state, and every player that runs scripts gets a STOP, then
//! the new files and a START. Players who join later get the new version.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use crate::resources::{self, Resource};
use crate::script::{LuaPreflight, Runtime, StagedScript};
use crate::{ClientResource, Core};

/// The convar that turns on restarting resources whose files change ("1", "true", "on" or "yes").
pub const AUTORELOAD_CONVAR: &str = "vimp_autoreload";
/// How often the started resources' folders are looked at when autoreload is on.
const POLL_EVERY: Duration = Duration::from_millis(150);
/// How long a resource's files must stay unchanged before it restarts (one save often writes
/// several files, or one file twice).
pub const SETTLE: Duration = Duration::from_millis(300);

// Work and data staged for one restart (including dependencies and dependents) are bounded.
const MAX_RELOAD_BYTES: u64 = 64 << 20;
const MAX_RELOAD_FILES: usize = 4_096;
const MAX_RELOAD_RESOURCES: usize = 128;

struct StagedResource {
    resource: Resource,
    server: Vec<StagedScript>,
    client: ClientResource,
}

struct ReloadPlan {
    order: Vec<StagedResource>,
    // Directories available to imports at this point in the proposed start order.
    available: BTreeMap<String, PathBuf>,
    active: HashSet<String>,
    stack: Vec<String>,
    files: usize,
    bytes_left: u64,
    lua: LuaPreflight,
}

impl ReloadPlan {
    fn read(&mut self, base: &Path, file: &str) -> Result<(PathBuf, Vec<u8>), String> {
        if self.files >= MAX_RELOAD_FILES {
            return Err(format!("more than {MAX_RELOAD_FILES} files in this restart"));
        }
        let p = Path::new(file);
        if file.is_empty() || file.contains([':', '\\']) || p.components().any(|p| !matches!(p, Component::Normal(_) | Component::CurDir)) {
            return Err("invalid resource file path".into());
        }
        let path = base.join(p);
        let base = base.canonicalize().map_err(|e| e.to_string())?;
        let p = path.canonicalize().map_err(|e| e.to_string())?;
        if !p.starts_with(&base) || !p.is_file() {
            return Err("expected a file inside the resource folder".into());
        }
        let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
        let limit = || format!("staged files exceed {} MiB", MAX_RELOAD_BYTES >> 20);
        if f.metadata().map_err(|e| e.to_string())?.len() > self.bytes_left {
            return Err(limit());
        }
        let mut data = Vec::new();
        f.take(self.bytes_left + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
        let n = data.len() as u64;
        if n > self.bytes_left {
            return Err(limit());
        }
        self.files += 1;
        self.bytes_left -= n;
        Ok((path, data))
    }

    fn script(&mut self, r: &Resource, f: &str, lua: bool) -> Result<StagedScript, String> {
        let (base, file) = if let Some(ext) = f.strip_prefix('@') {
            let Some((name, file)) = ext.split_once('/') else { return Err(format!("{}: invalid import {f}", r.name)) };
            if name.is_empty() || name == "." || name == ".." || name.contains([':', '\\']) {
                return Err(format!("{}: invalid import {f}", r.name));
            }
            let dir = self.available.get(name).cloned().or_else(|| r.dir.parent().map(|p| p.join(name)).filter(|p| p.is_dir()));
            let Some(dir) = dir else { return Err(format!("{}: {f}: no resource {name}", r.name)) };
            (dir, file)
        } else {
            (r.dir.clone(), f)
        };
        let (path, data) = self.read(&base, file).map_err(|e| format!("{}: {f}: {e}", r.name))?;
        if lua {
            self.check_lua(r, f, &data)?;
        }
        Ok(StagedScript { name: f.to_string(), path, data })
    }

    fn check_lua(&self, r: &Resource, f: &str, data: &[u8]) -> Result<(), String> {
        self.lua.check(&format!("{}/{f}", r.name), data).map_err(|e| format!("{}: {f}: {e}", r.name))
    }

    fn add(&mut self, m: &mut Manager, name: &str) -> Result<(), String> {
        if self.active.contains(name) { return Ok(()) }
        if self.stack.iter().any(|n| n == name) {
            return Err(format!("circular dependency ({} -> {name})", self.stack.join(" -> ")));
        }
        if self.stack.len() + self.order.len() >= MAX_RELOAD_RESOURCES {
            return Err(format!("more than {MAX_RELOAD_RESOURCES} resources in this restart"));
        }
        let dir = m.find(name).ok_or_else(|| format!("resource {name} not found (missing manifest or folder)"))?;
        let fp = fingerprint(&dir);
        let r = Resource::load_checked(name, &dir)?;
        self.stack.push(name.to_string());
        for d in r.manifest.dependencies() {
            if !d.starts_with('/') {
                self.add(m, &d)?;
            }
        }
        self.stack.pop();
        self.available.insert(name.to_string(), dir.clone());

        let client_scripts = r.client_scripts();
        // The client loads START entries only from the receiving resource's file table.
        // Never treat a readable @provider file on the server as proof it was sent to this client.
        // Automatically copying it could publish a server-only file the provider never exposed.
        if let Some(f) = client_scripts.iter().find(|f| f.starts_with('@')) {
            return Err(format!("{}: {f}: external client scripts are not delivered by VI:MP", r.name));
        }
        let server = r.server_files().iter().map(|f| self.script(&r, f, !f.ends_with(".js") && !is_net_dll(f))).collect::<Result<Vec<_>, _>>()?;
        let mut files = Vec::new();
        for f in r.client_files() {
            let (_, data) = self.read(&dir, &f).map_err(|e| format!("{}: {f}: {e}", r.name))?;
            if f.ends_with(".lua") && client_scripts.contains(&f) {
                self.check_lua(&r, &f, &data)?;
            }
            files.push((r.name.clone(), f, data.into()));
        }
        let client = client_resource_with_files(&r, files, client_scripts);
        if fingerprint(&dir) != fp {
            return Err(format!("{name}: files changed while staging; save the complete edit again"));
        }
        self.active.insert(name.to_string());
        self.order.push(StagedResource { resource: r, server, client });
        Ok(())
    }
}

pub struct Manager {
    root: PathBuf,
    /// The started resources, in start order (dependencies first).
    started: Vec<Resource>,
    /// Resource folders under `root` by name, as the last scan found them.
    known: BTreeMap<String, PathBuf>,
    watch: Watch,
}

#[derive(Default)]
struct Watch {
    on: bool,
    next_poll: Option<Instant>,
    /// resource -> (fingerprint of its files, when they last changed if it has not restarted since)
    seen: HashMap<String, (u64, Option<Instant>)>,
}

/// The name of the file that says a resource's `ui_page` to the client (client/nui.cpp).
pub const UI_PAGE_FILE: &str = "__vimp_ui_page";
/// The name of the file that says a resource is the server's loading screen (FiveM's `loadscreen`): its page's path,
/// and a second line `manual` with `loadscreen_manual_shutdown 'yes'` (client/loadscreen.h).
pub const LOADSCREEN_FILE: &str = "__vimp_loadscreen";
/// The name of the file that lists a resource's `map` files to the client, one path a line (client/mapper.h).
pub const MAPS_FILE: &str = "__vimp_maps";

pub fn is_net_dll(path: &str) -> bool {
    path.len() > 8 && path.as_bytes()[path.len() - 8..].eq_ignore_ascii_case(b".net.dll")
}

/// The client side of a resource, read from disk: its files, and which of them are Lua scripts.
/// Files that cannot be read go to `log` and are left out.
pub fn client_resource(r: &Resource, log: &mut Vec<String>) -> ClientResource {
    let mut files = Vec::new();
    for f in r.client_files() {
        match std::fs::read(r.dir.join(&f)) {
            Ok(b) => files.push((r.name.clone(), f, b.into())),
            Err(e) => log.push(format!("resource {}: {f}: {e}", r.name)),
        }
    }

    client_resource_with_files(r, files, r.client_scripts())
}

fn client_resource_with_files(r: &Resource, mut files: Vec<crate::ClientFile>, scripts: Vec<String>) -> ClientResource {
    // The client does not get the manifest: its `ui_page` (the resource's NUI page) goes as a file of its own,
    // UI_PAGE_FILE, holding the page's path. An older client keeps it as a file no script asks for.
    if let Some(page) = r.manifest.first("ui_page") {
        files.push((r.name.clone(), UI_PAGE_FILE.to_string(), page.into_bytes().into()));
    }
    // Its `loadscreen` page: the client shows it from the start of the join (the launcher brings its files ahead,
    // `/vimp/loadscreen.json`) until the game is in, or the resource's script closes it. An older client keeps the
    // file unread and never shows a page that only a loading screen's functions would close.
    if let Some(page) = r.manifest.first("loadscreen") {
        let manual = r.manifest.first("loadscreen_manual_shutdown").is_some_and(|v| v.eq_ignore_ascii_case("yes"));
        let body = if manual { format!("{page}\nmanual") } else { page };
        files.push((r.name.clone(), LOADSCREEN_FILE.to_string(), body.into_bytes().into()));
    }
    // Its `map` files go as files; this one says which they are. An older client keeps it as a file nobody reads.
    let maps = r.map_files();
    if !maps.is_empty() {
        files.push((r.name.clone(), MAPS_FILE.to_string(), maps.join("\n").into_bytes().into()));
    }
    let scripts = scripts.into_iter().filter(|s| s.ends_with(".lua") || s.ends_with(".js") || is_net_dll(s)).collect();
    ClientResource { name: r.name.clone(), files, scripts, dir: r.dir.clone(), cached: Vec::new() }
}

/// Every resource folder under `root` (a folder with a manifest), by name; `[category]` folders
/// are looked into, as FiveM does.
pub fn scan(root: &Path) -> BTreeMap<String, PathBuf> {
    fn walk(dir: &Path, out: &mut BTreeMap<String, PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().filter(|e| e.path().is_dir()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            let p = e.path();
            if name.starts_with('[') && name.ends_with(']') {
                walk(&p, out);
            } else if p.join("fxmanifest.lua").is_file() || p.join("__resource.lua").is_file() {
                out.entry(name).or_insert(p);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, &mut out);
    out
}

/// A number that changes when any file under `dir` is added, removed, resized or written.
/// Folders whose name starts with a dot (.git) and node_modules are left out.
pub fn fingerprint(dir: &Path) -> u64 {
    fn walk(root: &Path, dir: &Path, h: &mut std::collections::hash_map::DefaultHasher) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name();
            let n = name.to_string_lossy();
            let p = e.path();
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                if !n.starts_with('.') && n != "node_modules" {
                    walk(root, &p, h);
                }
                continue;
            }
            p.strip_prefix(root).unwrap_or(&p).hash(h);
            md.len().hash(h);
            if let Ok(t) = md.modified() {
                t.hash(h);
            }
        }
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    walk(dir, dir, &mut h);
    h.finish()
}

fn depends_on(r: &Resource, name: &str) -> bool {
    r.manifest.dependencies().iter().any(|d| d == name)
}

impl Manager {
    /// `started`: what server.cfg started (already running in the runtime and sent to clients).
    pub fn new(root: PathBuf, started: Vec<Resource>) -> Manager {
        let known = scan(&root);
        Manager { root, started, known, watch: Watch::default() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn is_started(&self, name: &str) -> bool {
        self.started.iter().any(|r| r.name == name)
    }

    /// The started resources' names, in start order.
    pub fn started(&self) -> Vec<String> {
        self.started.iter().map(|r| r.name.clone()).collect()
    }

    /// Config resources have already been read in dependency order. Only publish files for
    /// resources that actually started and were not stopped by a later startup handler.
    pub fn start_configured(&mut self, rt: &mut Runtime, r: Resource) -> Result<(), String> {
        if self.is_started(&r.name) {
            return Ok(());
        }
        for dep in r.manifest.dependencies().into_iter().filter(|d| !d.starts_with('/')) {
            if !self.is_started(&dep) {
                return Err(format!("{}: its dependency {dep} did not start", r.name));
            }
        }
        rt.start(&r)?;
        self.started.push(r);
        Ok(())
    }

    pub fn client_resources(&self, problems: &mut Vec<String>) -> Vec<ClientResource> {
        self.started.iter().map(|r| client_resource(r, problems)).collect()
    }

    /// The optional parts the started resources turn on: by a resource's name or its manifest's `provide`.
    pub fn features(&self) -> crate::features::Features {
        let provided: Vec<String> = self.started.iter().flat_map(|r| r.manifest.all(&["provide", "provides"])).collect();
        crate::features::Features::from_names(self.started.iter().map(|r| r.name.as_str()).chain(provided.iter().map(String::as_str)))
    }

    /// Runs `start`, `stop`, `restart`, `ensure` or `refresh` (what `Out::Resource` asks for).
    /// The lines for the console. What the scripts asked for meanwhile stays in `rt` for the caller.
    pub fn run(&mut self, rt: &mut Runtime, core: &mut Core, verb: &str, name: Option<&str>) -> Vec<String> {
        let mut log = Vec::new();
        match (verb, name) {
            ("refresh", _) => self.refresh(rt, &mut log),
            ("start", Some(n)) if self.is_started(n) => log.push(format!("{n} is already started")),
            ("start", Some(n)) => {
                self.start(rt, core, n, &mut Vec::new(), &mut HashSet::new(), &mut log);
            }
            ("stop", Some(n)) => {
                if self.stop(rt, core, n, &mut log).is_empty() {
                    log.push(format!("{n} is not started"));
                }
            }
            ("restart", Some(n)) if !self.is_started(n) => log.push(format!("{n} is not started: use start or ensure")),
            ("restart" | "ensure", Some(n)) if self.is_started(n) => self.restart(rt, core, n, &mut log),
            ("ensure", Some(n)) => {
                self.start(rt, core, n, &mut Vec::new(), &mut HashSet::new(), &mut log);
            }
            _ => log.push(format!("usage: {verb} <resource>")),
        }
        log
    }

    fn find(&mut self, name: &str) -> Option<PathBuf> {
        if let Some(d) = self.known.get(name).filter(|d| d.join("fxmanifest.lua").is_file() || d.join("__resource.lua").is_file()) {
            return Some(d.clone());
        }
        let d = resources::find_resource(&self.root, name)?;
        self.known.insert(name.to_string(), d.clone());
        Some(d)
    }

    /// Starts `name` and, first, the dependencies that are not started. True if it runs.
    fn start(&mut self, rt: &mut Runtime, core: &mut Core, name: &str, stack: &mut Vec<String>, failed: &mut HashSet<String>, log: &mut Vec<String>) -> bool {
        if self.is_started(name) {
            return true;
        }
        if failed.contains(name) {
            return false;
        }
        if stack.iter().any(|s| s == name) {
            log.push(format!("resource {name}: circular dependency ({} -> {name})", stack.join(" -> ")));
            return false;
        }
        let Some(dir) = self.find(name) else {
            log.push(format!("resource {name}: not found in {}", self.root.display()));
            return false;
        };
        rt.resource_discovered(name, &dir);
        let r = match Resource::load(name, &dir) {
            Ok(r) => r,
            Err(e) => {
                log.push(format!("resource {e}"));
                return false;
            }
        };
        log.extend(r.manifest_problem());
        stack.push(name.to_string());
        for d in r.manifest.dependencies() {
            // `/onesync`, `/server:1234`: server features, not resources.
            if d.starts_with('/') {
                continue;
            }
            if !self.start(rt, core, &d, stack, failed, log) {
                log.push(format!("cannot start {name}: its dependency {d} did not start"));
                stack.pop();
                return false;
            }
        }
        stack.pop();
        for f in r.server_files().iter().chain(r.client_files().iter()) {
            if !f.starts_with('@') && !r.dir.join(f).is_file() {
                log.push(format!("resource {name}: missing file {f}"));
            }
        }
        if let Err(e) = rt.start(&r) {
            failed.insert(name.to_string());
            log.push(format!("cannot start {e}"));
            return false;
        }
        let cr = client_resource(&r, log);
        let bytes: usize = cr.files.iter().map(|f| f.2.len()).sum();
        core.start_client_resource(cr);
        log.push(format!(
            "started {name} ({} server script(s), {} client file(s), {:.1} KB)",
            r.server_files().len(),
            r.client_files().len(),
            bytes as f64 / 1024.0
        ));
        self.started.push(r);
        true
    }

    /// Stops `name` and, first, the started resources that depend on it (latest first). The
    /// names stopped, in order; empty if it was not started.
    fn stop(&mut self, rt: &mut Runtime, core: &mut Core, name: &str, log: &mut Vec<String>) -> Vec<String> {
        if !self.is_started(name) {
            return Vec::new();
        }
        let mut stopped = Vec::new();
        let dependents: Vec<String> =
            self.started.iter().rev().filter(|r| r.name != name && depends_on(r, name)).map(|r| r.name.clone()).collect();
        for d in dependents {
            stopped.extend(self.stop(rt, core, &d, log));
        }
        rt.stop(name);
        core.stop_client_resource(name);
        self.started.retain(|r| r.name != name);
        self.watch.seen.remove(name);
        log.push(format!("stopped {name}"));
        stopped.push(name.to_string());
        stopped
    }

    /// Stops `name` (and what depends on it), reads it from disk again and starts it, then starts
    /// again the dependents that stopped with it.
    fn restart(&mut self, rt: &mut Runtime, core: &mut Core, name: &str, log: &mut Vec<String>) {
        let stopped = self.stop(rt, core, name, log);
        // A dependent must not retry a vetoed start in this same restart operation.
        let mut failed = HashSet::new();
        for n in stopped.iter().rev() {
            self.start(rt, core, n, &mut Vec::new(), &mut failed, log);
        }
    }


    fn autorestart(&mut self, rt: &mut Runtime, core: &mut Core, name: &str, log: &mut Vec<String>) {
        // Use the *old* graph to decide who would be stopped; check the proposed graph before stopping any of them.
        let mut affected = HashSet::from([name.to_string()]);
        loop {
            let n = affected.len();
            for r in &self.started {
                if r.manifest.dependencies().iter().any(|d| affected.contains(d)) {
                    affected.insert(r.name.clone());
                }
            }
            if affected.len() == n { break }
        }
        let plan: Result<_, String> = (|| {
            let mut plan = ReloadPlan {
                order: Vec::new(),
                available: self.started.iter().filter(|r| !affected.contains(&r.name)).map(|r| (r.name.clone(), r.dir.clone())).collect(),
                active: self.started.iter().filter(|r| !affected.contains(&r.name)).map(|r| r.name.clone()).collect(),
                stack: Vec::new(),
                files: 0,
                bytes_left: MAX_RELOAD_BYTES,
                lua: LuaPreflight::new(MAX_RELOAD_BYTES as usize).map_err(|e| e.to_string())?,
            };
            let pending: Vec<String> = self.started.iter().filter(|r| affected.contains(&r.name)).map(|r| r.name.clone()).collect();
            for n in pending {
                plan.add(self, &n)?;
            }
            Ok(plan.order)
        })();
        let plan = match plan {
            Ok(order) => order,
            Err(e) => {
                log.push(format!("autoreload: {name}: kept running: {e}"));
                return;
            }
        };

        log.push(format!("autoreload: {name} changed, restarting"));
        self.stop(rt, core, name, log);
        for StagedResource { resource: r, server, client } in plan {
            if let Some(missing) = r.manifest.dependencies().iter().find(|d| !d.starts_with('/') && !self.is_started(d)) {
                log.push(format!("cannot start {}: its dependency {missing} did not start", r.name));
                continue;
            }
            rt.resource_discovered(&r.name, &r.dir);
            if let Err(e) = rt.start_staged(&r, &server) {
                log.push(format!("cannot start {e}"));
                continue;
            }
            let bytes: usize = client.files.iter().map(|f| f.2.len()).sum();
            log.push(format!("started {} ({} server script(s), {} client file(s), {:.1} KB)",
                r.name, server.len(), client.files.iter().filter(|(_, f, _)| f != UI_PAGE_FILE && f != MAPS_FILE).count(),
                bytes as f64 / 1024.0));
            core.start_client_resource(client);
            self.started.push(r);
        }
    }

    /// Make installed resources visible to scripts, even before any of them starts.
    pub fn publish_catalog(&self, rt: &mut Runtime) {
        rt.set_resource_catalog(self.known.clone());
    }

    fn refresh(&mut self, rt: &mut Runtime, log: &mut Vec<String>) {
        let found = scan(&self.root);
        let new: Vec<&String> = found.keys().filter(|k| !self.known.contains_key(*k)).collect();
        log.push(format!(
            "refresh: {} resource(s) in {}{}",
            found.len(),
            self.root.display(),
            if new.is_empty() { String::new() } else { format!("; new: {}", new.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")) }
        ));
        self.known = found;
        self.publish_catalog(rt);
        rt.resource_list_refreshed();
    }

    /// With `vimp_autoreload` on: restarts each started resource whose files changed and then
    /// stayed unchanged for `SETTLE`. Call it often (every loop); it looks at the disk at most
    /// every `POLL_EVERY`. The lines for the console.
    pub fn poll(&mut self, rt: &mut Runtime, core: &mut Core, now: Instant) -> Vec<String> {
        let mut log = Vec::new();
        let on = rt.convar(AUTORELOAD_CONVAR).is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"));
        if on != self.watch.on {
            self.watch.on = on;
            self.watch.seen.clear();
            self.watch.next_poll = None;
            log.push(if on {
                "autoreload on: a started resource restarts when its files change".to_string()
            } else {
                "autoreload off".to_string()
            });
        }
        if !on || self.watch.next_poll.is_some_and(|t| now < t) {
            return log;
        }
        self.watch.next_poll = Some(now + POLL_EVERY);
        let mut due = Vec::new();
        for r in &self.started {
            let fp = fingerprint(&r.dir);
            match self.watch.seen.get_mut(&r.name) {
                None => {
                    self.watch.seen.insert(r.name.clone(), (fp, None));
                }
                Some(e) if e.0 != fp => *e = (fp, Some(now)),
                Some(e) => {
                    if e.1.is_some_and(|t| now.duration_since(t) >= SETTLE) {
                        e.1 = None;
                        due.push(r.name.clone());
                    }
                }
            }
        }
        for n in due {
            // An earlier restart in this loop may have restarted it already (a dependent).
            if self.is_started(&n) && self.watch.seen.contains_key(&n) {
                self.autorestart(rt, core, &n, &mut log);
            }
        }
        log
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::Out;
    use crate::Config;
    use std::collections::HashMap;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vimp-manager-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn write(root: &Path, p: &str, s: &str) {
        let f = root.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, s).unwrap();
    }

    #[test]
    fn ui_page_goes_to_the_client_as_a_file() {
        let d = tmp("uipage");
        write(&d, "menu/fxmanifest.lua", "fx_version 'cerulean'\nclient_script 'cl.lua'\nui_page 'html/index.html'\nfiles { 'html/index.html' }\n");
        write(&d, "menu/cl.lua", "print('hi')");
        write(&d, "menu/html/index.html", "<p>menu</p>");
        let r = crate::resources::Resource::load("menu", &d.join("menu")).unwrap();
        let mut log = Vec::new();
        let cr = client_resource(&r, &mut log);
        assert!(log.is_empty(), "{log:?}");
        let page = cr.files.iter().find(|(_, p, _)| p == UI_PAGE_FILE).expect("the ui_page file");
        assert_eq!(page.2.as_slice(), b"html/index.html");
        assert!(cr.files.iter().any(|(_, p, _)| p == "html/index.html"));
        assert_eq!(cr.scripts, vec!["cl.lua"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn loadscreen_goes_to_the_client_as_a_file() {
        let d = tmp("loadscreen");
        write(
            &d,
            "ls/fxmanifest.lua",
            "fx_version 'cerulean'\nclient_script 'cl.lua'\nloadscreen 'html/index.html'\nloadscreen_manual_shutdown 'yes'\nfiles { 'html/app.js' }\n",
        );
        write(&d, "ls/cl.lua", "print('hi')");
        write(&d, "ls/html/index.html", "<p>loading</p>");
        write(&d, "ls/html/app.js", "1");
        write(&d, "auto/fxmanifest.lua", "fx_version 'cerulean'\nloadscreen 'index.html'\n");
        write(&d, "auto/index.html", "<p>auto</p>");
        let mut log = Vec::new();
        let cr = client_resource(&crate::resources::Resource::load("ls", &d.join("ls")).unwrap(), &mut log);
        assert!(log.is_empty(), "{log:?}");
        let ls = cr.files.iter().find(|(_, p, _)| p == LOADSCREEN_FILE).expect("the loadscreen file");
        assert_eq!(ls.2.as_slice(), b"html/index.html\nmanual");
        // The page goes even though `files` does not name it; it is no ui_page (an older client must not open it).
        assert!(cr.files.iter().any(|(_, p, _)| p == "html/index.html"));
        assert!(!cr.files.iter().any(|(_, p, _)| p == UI_PAGE_FILE));
        let cr = client_resource(&crate::resources::Resource::load("auto", &d.join("auto")).unwrap(), &mut log);
        let ls = cr.files.iter().find(|(_, p, _)| p == LOADSCREEN_FILE).expect("the loadscreen file");
        assert_eq!(ls.2.as_slice(), b"index.html");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn prints(rt: &mut Runtime) -> Vec<String> {
        rt.take_out().into_iter().filter_map(|o| if let Out::Print(s) = o { Some(s) } else { None }).collect()
    }

    /// Runs what scripts asked of the manager (ExecuteCommand('restart x')), as main.rs does.
    fn pump(m: &mut Manager, rt: &mut Runtime, core: &mut Core) -> (Vec<String>, Vec<String>) {
        let (mut p, mut log) = (Vec::new(), Vec::new());
        for o in rt.take_out() {
            match o {
                Out::Print(s) => p.push(s),
                Out::Resource { verb, name } => log.extend(m.run(rt, core, &verb, name.as_deref())),
                _ => {}
            }
        }
        p.extend(prints(rt));
        (p, log)
    }

    fn setup(root: &Path) -> (Manager, Runtime, Core) {
        write(root, "base/fxmanifest.lua", "fx_version 'cerulean'\nserver_script 's.lua'\nclient_script 'c.lua'\n");
        write(root, "base/s.lua", "print('base v1')\nAddEventHandler('onResourceStop', function(r) print('base saw stop of ' .. r) end)\n");
        write(root, "base/c.lua", "-- client v1");
        write(root, "[game]/user/fxmanifest.lua", "fx_version 'cerulean'\ndependency 'base'\nserver_script 's.lua'\n");
        write(root, "[game]/user/s.lua", "print('user up')\n");
        let mut rt = Runtime::new(HashMap::new());
        let mut core = Core::new(Config::default());
        let mut m = Manager::new(root.to_path_buf(), Vec::new());
        let log = m.run(&mut rt, &mut core, "ensure", Some("user"));
        assert!(log.iter().any(|l| l.starts_with("started base")) && log.iter().any(|l| l.starts_with("started user")), "{log:#?}");
        (m, rt, core)
    }

    #[test]
    fn restart_reads_the_disk_again_and_restarts_dependents() {
        let root = tmp("restart");
        let (mut m, mut rt, mut core) = setup(&root);
        assert_eq!(m.started(), vec!["base", "user"]);
        assert_eq!(core.client_resource_names(), vec!["base", "user"]);
        let p = prints(&mut rt);
        assert!(p.iter().any(|s| s == "[base] base v1"), "{p:#?}");
        write(&root, "base/s.lua", "print('base v2')\n");
        write(&root, "base/fxmanifest.lua", "fx_version 'cerulean'\nserver_script 's.lua'\nclient_scripts { 'c.lua', 'c2.lua' }\n");
        write(&root, "base/c2.lua", "-- new client file");
        let log = m.run(&mut rt, &mut core, "restart", Some("base"));
        assert_eq!(
            log.iter().map(|l| l.split(' ').take(2).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>(),
            vec!["stopped user", "stopped base", "started base", "started user"]
        );
        let p = prints(&mut rt);
        assert!(p.iter().any(|s| s == "[base] base saw stop of user"), "{p:#?}");
        assert!(p.iter().any(|s| s == "[base] base saw stop of base"), "{p:#?}");
        assert!(p.iter().any(|s| s == "[base] base v2") && p.iter().any(|s| s == "[user] user up"), "{p:#?}");
        // The new version is what clients get.
        assert_eq!(m.started(), vec!["base", "user"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn start_stop_ensure_refresh_and_errors() {
        let root = tmp("verbs");
        let (mut m, mut rt, mut core) = setup(&root);
        prints(&mut rt);
        assert_eq!(m.run(&mut rt, &mut core, "start", Some("base")), vec!["base is already started"]);
        assert_eq!(m.run(&mut rt, &mut core, "stop", Some("user")), vec!["stopped user"]);
        assert!(!rt.is_started("user") && rt.is_started("base"));
        assert_eq!(core.client_resource_names(), vec!["base"]);
        assert_eq!(m.run(&mut rt, &mut core, "stop", Some("user")), vec!["user is not started"]);
        assert_eq!(m.run(&mut rt, &mut core, "restart", Some("user")), vec!["user is not started: use start or ensure"]);
        assert!(m.run(&mut rt, &mut core, "start", Some("nope"))[0].contains("nope: not found"));
        // A resource added after the server started: refresh lists it, start runs it.
        write(&root, "[new]/late/fxmanifest.lua", "fx_version 'cerulean'\nserver_script 's.lua'\n");
        write(&root, "[new]/late/s.lua", "print('late here')\n");
        let log = m.run(&mut rt, &mut core, "refresh", None);
        assert!(log[0].contains("3 resource(s)") && log[0].ends_with("new: late"), "{log:#?}");
        assert!(m.run(&mut rt, &mut core, "ensure", Some("late"))[0].starts_with("started late"));
        assert!(m.run(&mut rt, &mut core, "ensure", Some("late")).iter().any(|l| l == "stopped late"));
        assert_eq!(prints(&mut rt).iter().filter(|s| *s == "[late] late here").count(), 2);
        // A script error is the script's problem: the resource still starts.
        write(&root, "broken/fxmanifest.lua", "fx_version 'cerulean'\nserver_script 's.lua'\n");
        write(&root, "broken/s.lua", "this is not lua");
        assert!(m.run(&mut rt, &mut core, "start", Some("broken")).iter().any(|l| l.starts_with("started broken")));
        assert!(prints(&mut rt).iter().any(|s| s.starts_with("[broken] s.lua:")));
        write(&root, "broken/fxmanifest.lua", "fx_version 'cerulean'\nversion 1.0.2\nserver_script 's.lua'\n");
        write(&root, "broken/s.lua", "print('still here')");
        let log = m.run(&mut rt, &mut core, "restart", Some("broken"));
        assert!(log.iter().any(|l| l.contains("read as plain text: fxmanifest.lua:2: ")), "{log:#?}");
        assert!(prints(&mut rt).iter().any(|s| s == "[broken] still here"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refresh_notifies_running_scripts_with_the_new_catalog() {
        let root = tmp("refresh-event");
        write(&root, "watch/fxmanifest.lua", "fx_version 'cerulean'\nserver_script 'server.lua'\n");
        write(&root, "watch/server.lua", r#"
            SetConvar('initial_state', GetResourceState('dormant'))
            AddEventHandler('onResourceListRefresh', function(...)
                assert(select('#', ...) == 0)
                local names = {}
                for i = 0, GetNumResources() - 1 do
                    names[#names + 1] = GetResourceByFindIndex(i)
                end
                SetConvar('refresh_count', tostring(GetConvarInt('refresh_count', 0) + 1))
                SetConvar('seen_resources', table.concat(names, ','))
                SetConvar('late_state', GetResourceState('late'))
                SetConvar('late_path_known', tostring(GetResourcePath('late') ~= nil))
                SetConvar('dormant_state', GetResourceState('dormant'))
                if GetResourceState('late') == 'stopped' then ExecuteCommand('start late') end
            end)
        "#);
        write(&root, "dormant/fxmanifest.lua", "fx_version 'cerulean'");
        let mut rt = Runtime::new(HashMap::new());
        let mut core = Core::new(Config::default());
        let mut m = Manager::new(root.clone(), Vec::new());
        m.publish_catalog(&mut rt);
        m.run(&mut rt, &mut core, "start", Some("watch"));
        assert_eq!(rt.convar("initial_state").as_deref(), Some("stopped"));
        assert_eq!(rt.convar("refresh_count"), None, "boot and start are not explicit refreshes");

        write(&root, "[extra]/late/fxmanifest.lua", "fx_version 'cerulean'\ndependency 'watch'");
        std::fs::remove_file(root.join("dormant/fxmanifest.lua")).unwrap();
        m.run(&mut rt, &mut core, "refresh", None);
        assert_eq!(rt.convar("refresh_count").as_deref(), Some("1"));
        assert_eq!(rt.convar("seen_resources").as_deref(), Some("late,watch"));
        assert_eq!(rt.convar("late_state").as_deref(), Some("stopped"));
        assert_eq!(rt.convar("late_path_known").as_deref(), Some("true"));
        assert_eq!(rt.convar("dormant_state").as_deref(), Some("missing"));
        let (p, _) = pump(&mut m, &mut rt, &mut core);
        assert!(p.contains(&"Access denied for command start.".to_string()), "{p:?}");
        assert!(!m.is_started("late"));

        assert!(rt.command("add_ace resource.watch command.start allow", 0));
        m.run(&mut rt, &mut core, "refresh", None);
        assert_eq!(rt.convar("refresh_count").as_deref(), Some("2"), "unchanged scans also complete");
        assert!(!m.is_started("late"), "dispatch does not execute the queued start reentrantly");
        let (_, log) = pump(&mut m, &mut rt, &mut core);
        assert!(log.iter().any(|l| l.starts_with("started late")), "{log:?}");
        assert!(m.is_started("late"));

        // Removing a running resource's manifest does not stop the already running VM.
        std::fs::remove_file(root.join("[extra]/late/fxmanifest.lua")).unwrap();
        m.run(&mut rt, &mut core, "refresh", None);
        assert_eq!(rt.convar("refresh_count").as_deref(), Some("3"));
        assert_eq!(rt.convar("late_state").as_deref(), Some("started"));
        assert_eq!(rt.convar("seen_resources").as_deref(), Some("late,watch"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_resource_may_restart_itself_and_needs_the_right_to() {
        let root = tmp("self");
        write(&root, "me/fxmanifest.lua", "fx_version 'cerulean'\nserver_script 's.lua'\n");
        write(
            &root,
            "me/s.lua",
            "print('me up')\nRegisterCommand('again', function() ExecuteCommand('restart me') end, false)\n",
        );
        let mut rt = Runtime::new(HashMap::new());
        let mut core = Core::new(Config::default());
        let mut m = Manager::new(root.clone(), Vec::new());
        m.run(&mut rt, &mut core, "start", Some("me"));
        prints(&mut rt);
        // Without `add_ace resource.me command.restart allow` it may not.
        assert!(rt.command("again", 0));
        let (p, log) = pump(&mut m, &mut rt, &mut core);
        assert!(p.iter().any(|s| s == "Access denied for command restart."), "{p:#?}");
        assert!(log.is_empty());
        assert!(rt.command("add_ace resource.me command.restart allow", 0));
        assert!(rt.command("again", 0));
        let (p, log) = pump(&mut m, &mut rt, &mut core);
        assert!(log.iter().any(|l| l == "stopped me") && p.iter().any(|s| s == "[me] me up"), "{p:#?} {log:#?}");
        // From the console it is always allowed.
        assert!(rt.command("restart me", 0));
        let (_, log) = pump(&mut m, &mut rt, &mut core);
        assert!(log.iter().any(|l| l.starts_with("started me")), "{log:#?}");
        let _ = std::fs::remove_dir_all(&root);
    }


    // Exercise Manager::poll with real Lua resources and their exported startup/stop behavior.
    #[test]
    fn autoreload_rejects_bad_candidates_without_stopping_working_resources() {
        let root = tmp("auto-preflight");
        let (mut m, mut rt, mut core) = setup(&root);
        write(&root, "provider/lib.lua", "print('valid server import')");
        let good = "fx_version 'cerulean'
server_script 's.lua'
client_script 'c.lua'
";
        rt.default_convar(AUTORELOAD_CONVAR, "1");
        let mut now = Instant::now();
        m.poll(&mut rt, &mut core, now);
        prints(&mut rt);
        for (manifest, script, reason) in [
            ("fx_version 'cerulean'
server_script (", "print('candidate ran')", "manifest"),
            ("fx_version 'cerulean'
dependency 'missing'
server_script 's.lua'", "print('candidate ran')", "missing"),
            ("fx_version 'cerulean'
dependency 'user'
server_script 's.lua'", "print('candidate ran')", "circular"),
            ("fx_version 'cerulean'
server_script 'absent.lua'", "print('candidate ran')", "absent.lua"),
            ("fx_version 'cerulean'\nclient_script '@provider/lib.lua'", "print('candidate ran')", "external client scripts"),
            ("fx_version 'cerulean'\nshared_script '@provider/lib.lua'", "print('candidate ran')", "external client scripts"),
            (good, "SetConvar('bad_candidate', 'ran')
local =", "s.lua"),
        ] {
            write(&root, "base/fxmanifest.lua", manifest);
            write(&root, "base/s.lua", script);
            now += POLL_EVERY;
            assert!(m.poll(&mut rt, &mut core, now).is_empty());
            now += SETTLE;
            let log = m.poll(&mut rt, &mut core, now);
            assert!(log.iter().any(|l| l.contains("kept running") && l.contains(reason)), "{log:?}");
            assert!(log.iter().all(|l| !l.starts_with("stopped ")), "{log:?}");
            assert!(rt.is_started("base") && rt.is_started("user"), "{log:?}");
            assert_eq!(core.client_resource_names(), vec!["base", "user"]);
            assert_eq!(rt.convar("bad_candidate"), None);
            assert!(prints(&mut rt).is_empty());
            now += POLL_EVERY;
            assert!(m.poll(&mut rt, &mut core, now).is_empty(), "do not log the same rejected revision twice");
        }
        // If a dependent is broken, keep *both* working versions. Check client syntax as well.
        write(&root, "base/fxmanifest.lua", good);
        write(&root, "base/s.lua", "print('candidate must not run')");
        write(&root, "[game]/user/s.lua", "local =");
        now += POLL_EVERY;
        m.poll(&mut rt, &mut core, now);
        now += SETTLE;
        let log = m.poll(&mut rt, &mut core, now);
        assert!(log.iter().any(|l| l.contains("base: kept running: user: s.lua")), "{log:?}");
        assert!(!log.iter().any(|l| l.starts_with("stopped ")), "{log:?}");
        assert!(prints(&mut rt).is_empty());
        write(&root, "[game]/user/s.lua", "print('user up')");
        write(&root, "base/c.lua", "local =");
        now += POLL_EVERY;
        m.poll(&mut rt, &mut core, now);
        now += SETTLE;
        let log = m.poll(&mut rt, &mut core, now);
        assert!(log.iter().any(|l| l.contains("base: kept running: base: c.lua")), "{log:?}");
        assert!(rt.is_started("base") && rt.is_started("user"));
        assert_eq!(core.client_resource_names(), vec!["base", "user"]);
        assert_eq!(core.client_resources[0].files[0].2.as_slice(), b"-- client v1");
        prints(&mut rt); // User's fixed edit may have independently restarted it.
        write(&root, "base/c.lua", "-- fixed client");

        // Backtick literals compile using VI:MP's loader. A server-only import still works.
        write(&root, "base/fxmanifest.lua", &format!("{good}server_script '@provider/lib.lua'\n"));
        write(&root, "base/s.lua", "assert(`weapon_pistol` == GetHashKey('weapon_pistol'))
print('new base')");
        now += POLL_EVERY;
        assert!(m.poll(&mut rt, &mut core, now).is_empty());
        now += SETTLE;
        let log = m.poll(&mut rt, &mut core, now);
        assert_eq!(log.iter().filter(|l| l.starts_with("stopped ") || l.starts_with("started "))
            .map(|l| l.split_whitespace().take(2).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>(),
            ["stopped user", "stopped base", "started base", "started user"]);
        let p = prints(&mut rt);
        assert_eq!(p.iter().filter(|s| s.as_str() == "[base] new base").count(), 1, "{p:?}");
        assert_eq!(p.iter().filter(|s| s.as_str() == "[base] valid server import").count(), 1, "{p:?}");
        std::fs::remove_dir_all(root).unwrap();
    }


    #[test]
    fn autoreload_uses_staged_bytes_after_old_stop_callback() {
        let root = tmp("auto-staged-bytes");
        write(&root, "live/fxmanifest.lua", "fx_version 'cerulean'
server_script 'main.lua'
client_script 'client.lua'");
        write(&root, "live/main.lua", r#"
            AddEventHandler('onResourceStop', function(name)
                if name ~= 'live' then return end
                assert(SaveResourceFile(name, 'main.lua', 'print("wrong server bytes")', -1))
                assert(SaveResourceFile(name, 'client.lua', '-- wrong client bytes', -1))
            end)
        "#);
        write(&root, "live/client.lua", "-- live client bytes");
        let mut rt = Runtime::new(HashMap::from([(AUTORELOAD_CONVAR.to_string(), ("1".to_string(), false))]));
        let mut core = Core::new(Config::default());
        let mut m = Manager::new(root.clone(), Vec::new());
        assert!(m.run(&mut rt, &mut core, "start", Some("live"))[0].starts_with("started live"));
        let t0 = Instant::now();
        m.poll(&mut rt, &mut core, t0);
        write(&root, "live/main.lua", "print('right server bytes')");
        write(&root, "live/client.lua", "-- right client bytes");
        m.poll(&mut rt, &mut core, t0 + POLL_EVERY);
        let log = m.poll(&mut rt, &mut core, t0 + POLL_EVERY + SETTLE);
        assert!(log.iter().any(|l| l.starts_with("started live")), "{log:?}");
        let p = prints(&mut rt);
        assert_eq!(p, ["[live] right server bytes"], "{p:?}");
        assert_eq!(std::fs::read_to_string(root.join("live/client.lua")).unwrap(), "-- wrong client bytes");
        assert_eq!(core.client_resources[0].files[0].2.as_slice(), b"-- right client bytes");
        std::fs::remove_dir_all(root).unwrap();
    }


    #[test]
    fn autoreload_bounds_files_and_rejects_paths_outside_the_resource() {
        let root = tmp("auto-bounds");
        write(&root, "live/local.lua", "fine");
        write(&root, "outside.lua", "not a resource entry point");
        let mut plan = ReloadPlan {
            order: Vec::new(),
            available: BTreeMap::new(),
            active: HashSet::new(),
            stack: Vec::new(),
            files: MAX_RELOAD_FILES - 1,
            bytes_left: 4,
            lua: LuaPreflight::new(MAX_RELOAD_BYTES as usize).unwrap(),
        };
        let base = root.join("live");
        assert!(plan.read(&base, "../outside.lua").unwrap_err().contains("invalid resource file path"));
        assert!(plan.read(&base, root.join("outside.lua").to_str().unwrap()).unwrap_err().contains("invalid resource file path"));
        assert_eq!(plan.read(&base, "local.lua").unwrap().1, b"fine");
        assert!(plan.read(&base, "local.lua").unwrap_err().contains("files in this restart"));
        plan.files = 0;
        assert!(plan.read(&base, "local.lua").unwrap_err().contains("staged files exceed"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn autoreload_restarts_a_changed_resource_once_it_settles() {
        let root = tmp("auto");
        let (mut m, mut rt, mut core) = setup(&root);
        prints(&mut rt);
        let t0 = Instant::now();
        // Off by default.
        assert!(m.poll(&mut rt, &mut core, t0).is_empty());
        let mut cv = HashMap::new();
        cv.insert(AUTORELOAD_CONVAR.to_string(), ("1".to_string(), false));
        let mut rt2 = Runtime::new(cv);
        // A runtime with the convar set, and the same resources running in it.
        let mut core2 = Core::new(Config::default());
        let mut m2 = Manager::new(root.clone(), Vec::new());
        m2.run(&mut rt2, &mut core2, "ensure", Some("user"));
        prints(&mut rt2);
        assert_eq!(m2.poll(&mut rt2, &mut core2, t0), vec!["autoreload on: a started resource restarts when its files change"]);
        assert!(m2.poll(&mut rt2, &mut core2, t0 + Duration::from_millis(200)).is_empty());
        write(&root, "[game]/user/s.lua", "print('user v2, a longer file')\n");
        // Seen changed, then waits for it to settle.
        assert!(m2.poll(&mut rt2, &mut core2, t0 + Duration::from_millis(400)).is_empty());
        assert!(m2.poll(&mut rt2, &mut core2, t0 + Duration::from_millis(600)).is_empty());
        let log = m2.poll(&mut rt2, &mut core2, t0 + Duration::from_millis(800));
        assert_eq!(log.first().map(String::as_str), Some("autoreload: user changed, restarting"), "{log:#?}");
        assert!(prints(&mut rt2).iter().any(|s| s == "[user] user v2, a longer file"));
        // Only user: base did not change.
        assert!(!log.iter().any(|l| l.contains("base")), "{log:#?}");
        assert!(m2.poll(&mut rt2, &mut core2, t0 + Duration::from_millis(1600)).is_empty());
        let _ = (&mut m, &mut core);
        let _ = std::fs::remove_dir_all(&root);
    }
}
