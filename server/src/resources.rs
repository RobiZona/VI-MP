//! Resources, as FiveM lays them out: a folder with an `fxmanifest.lua` (or the older
//! `__resource.lua`) that lists its client, server and shared scripts and its files, started from
//! `server.cfg` with `ensure`/`start`, with convars set there by `set`/`setr`/`sets`.
//!
//! The manifest runs as Lua (`run_manifest`). One with an error in it is read as text instead
//! (`parse_manifest`), which understands the forms manifests use (`key 'value'`, `key "value"`,
//! `key { 'a', 'b' }`, nested tables, comments, globs).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mlua::{Lua, LuaOptions, StdLib, Value};

/// One value of a manifest directive.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Str(String),
    List(Vec<Val>),
}

impl Val {
    /// Every string inside, in order (a table's strings, flattened).
    pub fn strings(&self) -> Vec<String> {
        match self {
            Val::Str(s) => vec![s.clone()],
            Val::List(v) => v.iter().flat_map(|x| x.strings()).collect(),
        }
    }
}

/// The directives of a manifest, in order. A directive may repeat (`client_script` twice).
#[derive(Debug, Default, Clone)]
pub struct Manifest {
    pub directives: Vec<(String, Val)>,
    pub extras: Vec<Extra>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Extra {
    pub key: String,
    pub val: Val,
    pub json: String,
}

impl Manifest {
    /// Every string of every directive named one of `keys`, in order.
    pub fn all(&self, keys: &[&str]) -> Vec<String> {
        self.directives.iter().filter(|(k, _)| keys.contains(&k.as_str())).flat_map(|(_, v)| v.strings()).collect()
    }

    pub fn first(&self, key: &str) -> Option<String> {
        self.all(&[key]).into_iter().next()
    }

    pub fn client_scripts(&self) -> Vec<String> {
        self.all(&["client_script", "client_scripts"])
    }
    pub fn server_scripts(&self) -> Vec<String> {
        self.all(&["server_script", "server_scripts"])
    }
    pub fn shared_scripts(&self) -> Vec<String> {
        self.all(&["shared_script", "shared_scripts"])
    }
    pub fn files(&self) -> Vec<String> {
        self.all(&["file", "files"])
    }
    /// `map 'maps/plaza.rmp'`: placement files the client loads as the resource starts (client/mapper.h).
    pub fn maps(&self) -> Vec<String> {
        self.all(&["map", "maps"])
    }
    pub fn dependencies(&self) -> Vec<String> {
        self.all(&["dependency", "dependencies"])
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Open,
    Close,
    Comma,
    /// Anything else (parentheses, `=`, numbers): kept so a directive does not swallow it.
    Other(char),
}

fn long_bracket(b: &[char], i: usize) -> Option<(usize, usize)> {
    // `[[`, `[=[`, ...: returns (level, index after the opening bracket).
    if b.get(i) != Some(&'[') {
        return None;
    }
    let mut j = i + 1;
    while b.get(j) == Some(&'=') {
        j += 1;
    }
    (b.get(j) == Some(&'[')).then_some((j - i - 1, j + 1))
}

fn close_long(b: &[char], from: usize, level: usize) -> (String, usize) {
    let mut i = from;
    while i < b.len() {
        if b[i] == ']' {
            let mut j = i + 1;
            let mut l = 0;
            while b.get(j) == Some(&'=') {
                j += 1;
                l += 1;
            }
            if l == level && b.get(j) == Some(&']') {
                return (b[from..i].iter().collect(), j + 1);
            }
        }
        i += 1;
    }
    (b[from..].iter().collect(), b.len())
}

fn lex(src: &str) -> Vec<Tok> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() || c == ';' {
            i += 1;
        } else if c == '-' && b.get(i + 1) == Some(&'-') {
            i += 2;
            if let Some((level, after)) = long_bracket(&b, i) {
                i = close_long(&b, after, level).1;
            } else {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
            }
        } else if c == '\'' || c == '"' {
            let mut s = String::new();
            i += 1;
            while i < b.len() && b[i] != c {
                if b[i] == '\\' && i + 1 < b.len() {
                    i += 1;
                    s.push(match b[i] {
                        'n' => '\n',
                        't' => '\t',
                        o => o,
                    });
                } else {
                    s.push(b[i]);
                }
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(s));
        } else if let Some((level, after)) = long_bracket(&b, i) {
            let (s, next) = close_long(&b, after, level);
            out.push(Tok::Str(s));
            i = next;
        } else if c.is_alphabetic() || c == '_' {
            let st = i;
            while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            out.push(Tok::Ident(b[st..i].iter().collect()));
        } else {
            out.push(match c {
                '{' => Tok::Open,
                '}' => Tok::Close,
                ',' => Tok::Comma,
                o => Tok::Other(o),
            });
            i += 1;
        }
    }
    out
}

/// A table: strings, nested tables; `key = value` entries keep their value (the key is dropped,
/// as for `convar_category`'s rows).
fn table(t: &[Tok], mut i: usize) -> (Val, usize) {
    let mut v = Vec::new();
    let mut depth_skip = 0;
    while i < t.len() {
        match &t[i] {
            Tok::Close if depth_skip == 0 => return (Val::List(v), i + 1),
            Tok::Open => {
                let (inner, next) = table(t, i + 1);
                v.push(inner);
                i = next;
                continue;
            }
            Tok::Str(s) => v.push(Val::Str(s.clone())),
            Tok::Other('(') => depth_skip += 1,
            Tok::Other(')') => depth_skip = (depth_skip as i32 - 1).max(0) as usize,
            _ => {}
        }
        i += 1;
    }
    (Val::List(v), i)
}

pub fn parse_manifest(src: &str) -> Manifest {
    let t = lex(src);
    let mut m = Manifest::default();
    let mut i = 0;
    while i < t.len() {
        if let Tok::Ident(k) = &t[i] {
            // `key 'v'`, `key { ... }`, also `key('v')` / `key({ ... })`.
            let mut j = i + 1;
            let paren = t.get(j) == Some(&Tok::Other('('));
            if paren {
                j += 1;
            }
            match t.get(j) {
                Some(Tok::Str(s)) => {
                    // `convar_category 'Name' { ... }`: a name, then a table (a curried call).
                    if t.get(j + 1) == Some(&Tok::Open) {
                        let (v, next) = table(&t, j + 2);
                        m.directives.push((k.clone(), Val::List(vec![Val::Str(s.clone()), v])));
                        i = next;
                    } else {
                        m.directives.push((k.clone(), Val::Str(s.clone())));
                        i = j + 1;
                    }
                    continue;
                }
                Some(Tok::Open) => {
                    let (v, next) = table(&t, j + 1);
                    m.directives.push((k.clone(), v));
                    i = next;
                    continue;
                }
                _ => {}
            }
        }
        i += 1;
    }
    m
}

const MAX_INSTRUCTIONS: u32 = 10_000_000;
/// A manifest is a few lists of names: 64 MB keeps `string.rep` from eating the server's memory.
const MAX_MEMORY: usize = 64 * 1024 * 1024;

const MANIFEST_GLOBALS: &str = r#"
local add, extra = ...
dofile, load, loadfile = nil, nil, nil
setmetatable(_G, { __index = function(_, key)
	return function(value)
		local wrong = add(key, value)
		if wrong then error(wrong, 2) end
		return function(more)
			wrong = extra(key, value, more)
			if wrong then error(wrong, 2) end
		end
	end
end })
"#;

fn manifest_value(lua: &Lua, v: &Value, depth: u32) -> Result<Val, String> {
    match v {
        Value::Table(_) if depth > 16 => Err("tables nested too deep".into()),
        Value::Table(t) => {
            let items = t.sequence_values().collect::<mlua::Result<Vec<Value>>>().map_err(|e| reason(&e))?;
            items.iter().map(|x| manifest_value(lua, x, depth + 1)).collect::<Result<_, _>>().map(Val::List)
        }
        Value::Boolean(b) => Ok(Val::Str(b.to_string())),
        _ => match lua.coerce_string(v.clone()) {
            Ok(Some(s)) => Ok(Val::Str(s.to_string_lossy())),
            _ => Err(format!("text or a table expected, got {}", v.type_name())),
        },
    }
}

fn reason(e: &mlua::Error) -> String {
    match e {
        mlua::Error::CallbackError { cause, .. } => reason(cause),
        mlua::Error::SyntaxError { message, .. } | mlua::Error::RuntimeError(message) => message.lines().next().unwrap_or_default().to_string(),
        e => e.to_string(),
    }
}

pub fn run_manifest(file: &str, src: &[u8]) -> Result<Manifest, String> {
    eval_manifest(file, src, false)
}

fn eval_manifest(file: &str, src: &[u8], quiet: bool) -> Result<Manifest, String> {
    let m = Arc::new(Mutex::new(Manifest::default()));
    let run = || -> mlua::Result<()> {
        let lua = Lua::new_with(StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8 | StdLib::COROUTINE, LuaOptions::default())?;
        lua.set_memory_limit(MAX_MEMORY)?;
        crate::luaval::install(&lua)?;
        // A diagnostic command owns stdout/stderr; a manifest may normally print arbitrary text.
        if quiet {
            lua.load("print = function(...) end; warn = print").exec()?;
        }
        let to = m.clone();
        let add = lua.create_function(move |lua, (key, value): (String, Value)| {
            let v = manifest_value(lua, &value, 0);
            Ok(v.map(|v| to.lock().unwrap().directives.push((key.clone(), v))).err().map(|e| format!("{key}: {e}")))
        })?;
        let to = m.clone();
        let extra = lua.create_function(move |lua, (key, value, more): (String, Value, Value)| {
            let mut json = String::new();
            let v = manifest_value(lua, &more, 0)
                .and_then(|v| crate::luaval::json_encode(lua, &more, &mut json, 0).map(|_| v).map_err(|e| reason(&e)));
            let one = if value.is_table() { key.strip_suffix('s').unwrap_or(&key) } else { &key };
            let entry = v.map(|val| Extra { key: format!("{one}_extra"), val, json });
            Ok(entry.map(|e| to.lock().unwrap().extras.push(e)).err().map(|e| format!("{key}: {e}")))
        })?;
        lua.load(MANIFEST_GLOBALS).call::<()>((add, extra))?;
        let name = file.to_string();
        lua.set_global_hook(mlua::HookTriggers::new().every_nth_instruction(MAX_INSTRUCTIONS), move |_, at| {
            Err(mlua::Error::runtime(format!("{name}:{}: the manifest runs for too long", at.current_line().unwrap_or(0))))
        })?;
        lua.load(src.strip_prefix(b"\xef\xbb\xbf").unwrap_or(src)).set_name(format!("@{file}")).set_mode(mlua::chunk::ChunkMode::Text).exec()
    };
    run().map_err(|e| reason(&e))?;
    let m = std::mem::take(&mut *m.lock().unwrap());
    Ok(m)
}

/// Does `path` (with `/`) match `pat`? `*` is any run within one folder, `?` one character,
/// `**` any number of folders.
pub fn glob_match(pat: &str, path: &str) -> bool {
    fn seg(p: &[char], s: &[char]) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some('*') => (0..=s.len()).any(|k| seg(&p[1..], &s[k..])),
            Some('?') => !s.is_empty() && seg(&p[1..], &s[1..]),
            Some(c) => s.first() == Some(c) && seg(&p[1..], &s[1..]),
        }
    }
    fn parts(p: &[&str], s: &[&str]) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some(&"**") => (0..=s.len()).any(|k| parts(&p[1..], &s[k..])),
            Some(x) => {
                !s.is_empty() && seg(&x.chars().collect::<Vec<_>>(), &s[0].chars().collect::<Vec<_>>()) && parts(&p[1..], &s[1..])
            }
        }
    }
    let p: Vec<&str> = pat.split('/').filter(|x| !x.is_empty() && *x != ".").collect();
    let s: Vec<&str> = path.split('/').filter(|x| !x.is_empty()).collect();
    parts(&p, &s)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            walk(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// The files of `dir` the patterns name, in the patterns' order, each once.
/// A pattern starting with `@` points into another resource; it is returned as is.
pub fn expand(dir: &Path, pats: &[String]) -> Vec<String> {
    let mut all = Vec::new();
    walk(dir, dir, &mut all);
    let mut out: Vec<String> = Vec::new();
    for pat in pats {
        let pat = pat.replace('\\', "/");
        if pat.starts_with('@') {
            out.push(pat);
            continue;
        }
        if !pat.contains(['*', '?']) {
            let clean = pat.trim_start_matches("./").to_string();
            if !out.contains(&clean) {
                out.push(clean);
            }
            continue;
        }
        for f in &all {
            if glob_match(&pat, f) && !out.contains(f) {
                out.push(f.clone());
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct Resource {
    pub name: String,
    pub dir: PathBuf,
    pub manifest: Manifest,
}

impl Resource {
    pub fn load(name: &str, dir: &Path) -> Result<Resource, String> {
        Self::read(name, dir, false)
    }

    /// Read only the sandboxed manifest, rejecting the legacy plain-text fallback for autoreload.
    pub(crate) fn load_checked(name: &str, dir: &Path) -> Result<Resource, String> {
        use std::io::Read;
        const MAX_RELOAD_MANIFEST: u64 = 1 << 20;
        let file = ["fxmanifest.lua", "__resource.lua"].into_iter().find(|f| dir.join(f).is_file());
        let Some(file) = file else { return Err(format!("{name}: no fxmanifest.lua in {}", dir.display())) };
        let mut src = Vec::new();
        std::fs::File::open(dir.join(file)).and_then(|f| f.take(MAX_RELOAD_MANIFEST + 1).read_to_end(&mut src))
            .map_err(|e| format!("{name}: {file}: {e}"))?;
        if src.len() as u64 > MAX_RELOAD_MANIFEST {
            return Err(format!("{name}: {file} exceeds 1 MiB"));
        }
        let manifest = eval_manifest(file, &src, true).map_err(|e| format!("{name}: invalid manifest: {e}"))?;
        Ok(Resource { name: name.to_string(), dir: dir.to_path_buf(), manifest })
    }

    fn read(name: &str, dir: &Path, quiet: bool) -> Result<Resource, String> {
        let file = ["fxmanifest.lua", "__resource.lua"].into_iter().find(|f| dir.join(f).is_file());
        let Some(file) = file else { return Err(format!("{name}: no fxmanifest.lua in {}", dir.display())) };
        let src = std::fs::read(dir.join(file)).map_err(|e| format!("{name}: {e}"))?;
        let manifest = eval_manifest(file, &src, quiet).unwrap_or_else(|e| Manifest { problem: Some(e), ..parse_manifest(&String::from_utf8_lossy(&src)) });
        Ok(Resource { name: name.to_string(), dir: dir.to_path_buf(), manifest })
    }

    pub fn manifest_problem(&self) -> Option<String> {
        let e = self.manifest.problem.as_ref()?;
        Some(format!("resource {}: its manifest has an error and was read as plain text: {e}", self.name))
    }

    /// The scripts the server runs: shared first, then server (FiveM's order).
    pub fn server_files(&self) -> Vec<String> {
        let mut p = self.manifest.shared_scripts();
        p.extend(self.manifest.server_scripts());
        expand(&self.dir, &p)
    }

    /// The scripts each client runs: shared first, then client.
    pub fn client_scripts(&self) -> Vec<String> {
        let mut p = self.manifest.shared_scripts();
        p.extend(self.manifest.client_scripts());
        expand(&self.dir, &p)
    }

    /// What goes to each client: its scripts, then `files` (and the `ui_page` and `map` files), each once.
    pub fn client_files(&self) -> Vec<String> {
        let mut v = self.client_scripts();
        let mut extra = self.manifest.files();
        extra.extend(self.manifest.first("ui_page"));
        extra.extend(self.manifest.first("loadscreen"));
        extra.extend(self.manifest.maps());
        for f in expand(&self.dir, &extra) {
            if !v.contains(&f) {
                v.push(f);
            }
        }
        v.retain(|f| !f.starts_with('@'));
        v
    }

    /// The `map` files, expanded (globs) and in order.
    pub fn map_files(&self) -> Vec<String> {
        expand(&self.dir, &self.manifest.maps()).into_iter().filter(|f| !f.starts_with('@')).collect()
    }

    /// The convars this manifest declares with defaults (`convar_category`), as (name, default).
    pub fn declared_convars(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let directives = self.manifest.directives.iter().filter(|(k, _)| k == "convar_category").map(|(_, v)| v);
        let extras = self.manifest.extras.iter().filter(|e| e.key == "convar_category_extra").map(|e| &e.val);
        for v in directives.chain(extras) {
            // convar_category 'Name' { "desc", { { "label", "$name", "CV_TYPE", "default" }, ... } }
            fn rows(v: &Val, out: &mut Vec<(String, String)>) {
                if let Val::List(items) = v {
                    let strs: Vec<&str> = items.iter().filter_map(|x| if let Val::Str(s) = x { Some(s.as_str()) } else { None }).collect();
                    if let Some(i) = strs.iter().position(|s| s.starts_with('$')) {
                        if let Some(def) = strs.get(i + 2) {
                            out.push((strs[i][1..].to_string(), def.to_string()));
                        }
                    }
                    for x in items {
                        rows(x, out);
                    }
                }
            }
            rows(v, &mut out);
        }
        out
    }
}

/// What `server.cfg` says: which resources to start, in order, and the convars.
#[derive(Debug, Default, Clone)]
pub struct ServerCfg {
    pub start: Vec<String>,
    /// name -> (value, replicated to clients)
    pub convars: BTreeMap<String, (String, bool)>,
    /// Lines it did not understand, for the console.
    pub ignored: Vec<String>,
    /// The names set with `sets`: public server information (info.json), in order.
    pub info: Vec<String>,
    /// `endpoint_add_udp` / `endpoint_add_tcp` addresses, in order (FXServer listens on each; we
    /// take the first UDP one, and TCP is always the same port).
    pub endpoints: Vec<String>,
    /// `load_server_icon <file>`: the PNG the server lists show beside the name, relative to the cfg that names it.
    pub icon: Option<PathBuf>,
    /// `load_server_banner <file>`: the wide PNG the server lists show over its details, relative to the cfg.
    pub banner: Option<PathBuf>,
}

impl ServerCfg {
    /// A convar's value, if the cfg set it.
    pub fn var(&self, name: &str) -> Option<&str> {
        self.convars.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.0.as_str())
    }
}

/// Splits a cfg line into words; quotes group words.
pub fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut had = false;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                had = true;
            }
            None if c.is_whitespace() => {
                if had || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    had = false;
                }
            }
            None => cur.push(c),
        }
    }
    if had || !cur.is_empty() {
        out.push(cur);
    }
    out
}

impl ServerCfg {
    pub fn load(path: &Path) -> Result<ServerCfg, String> {
        let mut c = ServerCfg::default();
        c.exec(path, 0)?;
        Ok(c)
    }

    fn exec(&mut self, path: &Path, depth: u32) -> Result<(), String> {
        let src = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let base = path.parent().unwrap_or(Path::new("."));
        for raw in src.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            let w = words(line);
            match (w[0].to_ascii_lowercase().as_str(), w.len()) {
                ("ensure" | "start" | "restart", n) if n >= 2 => {
                    if !self.start.contains(&w[1]) {
                        self.start.push(w[1].clone());
                    }
                }
                ("stop", n) if n >= 2 => self.start.retain(|r| r != &w[1]),
                (k @ ("set" | "sets"), n) if n >= 3 => {
                    self.convars.insert(w[1].clone(), (w[2..].join(" "), false));
                    self.info.retain(|x| x != &w[1]);
                    if k == "sets" {
                        self.info.push(w[1].clone());
                    }
                }
                ("setr", n) if n >= 3 => {
                    self.convars.insert(w[1].clone(), (w[2..].join(" "), true));
                }
                ("exec", n) if n >= 2 && depth < 8 => self.exec(&base.join(&w[1]), depth + 1)?,
                ("load_server_icon", n) if n >= 2 => self.icon = Some(base.join(&w[1])),
                ("load_server_banner", n) if n >= 2 => self.banner = Some(base.join(&w[1])),
                ("endpoint_add_udp" | "endpoint_add_tcp", n) if n >= 2 => {
                    if !self.endpoints.contains(&w[1]) {
                        self.endpoints.push(w[1].clone());
                    }
                }
                // `sv_hostname "Name"`, `sv_maxclients 32`: FXServer's own convars, set without `set`.
                (k, n) if n >= 2 && k.starts_with("sv_") => {
                    self.convars.insert(w[0].clone(), (w[1..].join(" "), false));
                }
                _ => self.ignored.push(line.to_string()),
            }
        }
        Ok(())
    }
}

/// Finds a resource folder by name under `root`: FiveM allows `[category]` folders to group them.
pub fn find_resource(root: &Path, name: &str) -> Option<PathBuf> {
    let direct = root.join(name);
    if direct.join("fxmanifest.lua").is_file() || direct.join("__resource.lua").is_file() {
        return Some(direct);
    }
    let rd = std::fs::read_dir(root).ok()?;
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with('[') && n.ends_with(']') && e.path().is_dir() {
            if let Some(p) = find_resource(&e.path(), name) {
                return Some(p);
            }
        }
    }
    None
}

/// The started resources, in start order (dependencies first), and the convars.
#[derive(Debug, Default)]
pub struct Loaded {
    pub resources: Vec<Resource>,
    pub convars: HashMap<String, (String, bool)>,
    pub log: Vec<String>,
}

/// Convars in `server.cfg` that configure client-side sync and transport behavior.
/// Replicated automatically to every connecting client even when written with `set` instead of `setr`,
/// so server owners only need to edit `server.cfg` (no per-player `vimp.ini` edits required).
pub const CLIENT_SYNC_CONVARS: &[&str] = &[
    // Existing client sync tuning
    "vimp_pose_hz",
    // A late pose's step eased out over this, and how long a person is carried past its newest pose (client/blend.h)
    "vimp_error_blend_ms",
    "vimp_ped_run_on_ms",
    // How far past its newest pose a remote car is drawn, to show it in the present (client vimp.cpp carTime)
    "vimp_car_predict_ms",
    // How many times a second each kind of sync data goes (client/syncrates.h)
    "vimp_sync_hz",
    "vimp_npc_rate",
    "vimp_traffic_hz",
    "vimp_aim_hz",
    "vimp_controls_hz",
    "vimp_motion_hz",
    "vimp_delay_ms",
    "vimp_delay_max_ms",
    "vimp_trim_max_m",
    "vimp_ahead_cap",
    // How a remote player's jump is played (0-25, jump_mode's ways): the jumptest resource's A/B
    "vimp_jump_style",
    "players_only",
    "empty_world",
    // Phase 0 (client-side transport tuning)
    "vimp_max_dgram_bytes",
    // Phase 1 (cheap & visible)
    "vimp_npc_outfit_ref",
    "vimp_player_outfit_ref",
    // Phase 3 (traffic)
    "vimp_traffic_radius",
    // Phase 5 (player & vehicle polish)
    "vimp_melee_guarded",
    "vimp_look_sync",
    "vimp_ladder_sync",
    // The game's full map for everyone: the key that opens it, and the fog lifted (client/mapreveal.h)
    "vimp_big_map_key",
    "vimp_map_reveal",
    // Phase 6 (diagnostics)
    "vimp_sync_scoreboard",
];

/// Whether `name` is a server-driven client sync convar that should always replicate to clients.
pub fn is_client_sync_convar(name: &str) -> bool {
    CLIENT_SYNC_CONVARS.iter().any(|c| c.eq_ignore_ascii_case(name))
}

/// Reads `server.cfg` and every resource it starts from `root`. Problems go to `log`;
/// a resource that cannot be read is left out, not the whole server.
pub fn load(cfg: &ServerCfg, root: &Path) -> Loaded {
    resolve(cfg, root, false, &mut |_, _| {})
}

/// Read manifest metadata without starting resource scripts. The callback is suitable for reports;
/// never print the returned raw logs or convars (Lua/cfg diagnostics can contain private values).
pub fn inspect(cfg: &ServerCfg, root: &Path, issue: &mut dyn FnMut(&str, &'static str)) -> Loaded {
    resolve(cfg, root, true, issue)
}

fn resolve(cfg: &ServerCfg, root: &Path, quiet: bool, issue: &mut dyn FnMut(&str, &'static str)) -> Loaded {
    let mut l = Loaded::default();
    for (k, v) in &cfg.convars {
        if is_client_sync_convar(k) {
            l.convars.insert(k.to_ascii_lowercase(), (v.0.clone(), true));
        } else {
            l.convars.insert(k.clone(), v.clone());
        }
    }
    let mut stack: Vec<String> = Vec::new();
    fn add(name: &str, root: &Path, l: &mut Loaded, stack: &mut Vec<String>, quiet: bool, issue: &mut dyn FnMut(&str, &'static str)) {
        if stack.iter().any(|s| s == name) {
            issue(name, "dependency_cycle");
            return;
        }
        if l.resources.iter().any(|r| r.name == name) {
            return;
        }
        let Some(dir) = find_resource(root, name) else {
            issue(name, "resource_not_found");
            l.log.push(format!("resource {name}: not found in {}", root.display()));
            return;
        };
        match Resource::read(name, &dir, quiet) {
            Ok(r) => {
                if r.manifest.problem.is_some() { issue(name, "invalid_manifest"); }
                l.log.extend(r.manifest_problem());
                stack.push(name.to_string());
                for d in r.manifest.dependencies() {
                    // `/onesync`, `/server:1234`: server features, not resources.
                    if d.starts_with('/') {
                        continue;
                    }
                    add(&d, root, l, stack, quiet, issue);
                }
                stack.pop();
                for (k, def) in r.declared_convars() {
                    l.convars.entry(k).or_insert((def, false));
                }
                for f in r.server_files().iter().chain(r.client_files().iter()) {
                    if !f.starts_with('@') && !r.dir.join(f).is_file() {
                        issue(name, "missing_declared_file");
                        l.log.push(format!("resource {name}: missing file {f}"));
                    }
                }
                l.log.push(format!(
                    "resource {name}: {} server script(s), {} client file(s)",
                    r.server_files().len(),
                    r.client_files().len()
                ));
                l.resources.push(r);
            }
            Err(e) => { issue(name, "unreadable_manifest"); l.log.push(format!("resource {e}")); }
        }
    }
    for name in &cfg.start {
        add(name, root, &mut l, &mut stack, quiet, issue);
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    const PMA_LIKE: &str = r#"
game 'common'
fx_version 'cerulean'
author 'someone'
description 'VOIP built using FiveM\'s built in mumble.'
dependencies {
    '/onesync',
}
lua54 'yes'
shared_script 'shared.lua'
client_scripts {
    'client/utils/*',
    'client/init/proximity.lua',
    'client/init/init.lua',
    'client/module/*.lua',
    'client/*.lua',
}
server_scripts {
    'server/**/*.lua',
    'server/**/*.js'
}
--[[ a long
comment ]]
files {
    'ui/*.ogg',
    'ui/index.html',
}
ui_page 'ui/index.html'
provides { 'mumble-voip', 'tokovoip' }
convar_category 'PMA-Voice' {
    "PMA-Voice Configuration Options",
    {
        { "Use native audio", "$voice_useNativeAudio", "CV_BOOL", "false" },
        { "Radio key", "$voice_defaultRadio", "CV_STRING", "LMENU" },
    }
}
"#;

    #[test]
    fn reads_a_pma_voice_style_manifest() {
        let m = parse_manifest(PMA_LIKE);
        assert_eq!(m.first("fx_version").as_deref(), Some("cerulean"));
        assert_eq!(m.first("description").as_deref(), Some("VOIP built using FiveM's built in mumble."));
        assert_eq!(m.shared_scripts(), vec!["shared.lua"]);
        assert_eq!(m.client_scripts().len(), 5);
        assert_eq!(m.server_scripts(), vec!["server/**/*.lua", "server/**/*.js"]);
        assert_eq!(m.dependencies(), vec!["/onesync"]);
        assert_eq!(m.first("ui_page").as_deref(), Some("ui/index.html"));
        assert_eq!(m.all(&["provides"]), vec!["mumble-voip", "tokovoip"]);
        let r = Resource { name: "x".into(), dir: PathBuf::new(), manifest: m };
        assert_eq!(
            r.declared_convars(),
            vec![("voice_useNativeAudio".into(), "false".into()), ("voice_defaultRadio".into(), "LMENU".into())]
        );
    }

    fn run(src: &str) -> Manifest {
        run_manifest("fxmanifest.lua", src.as_bytes()).unwrap()
    }

    fn wrong(src: &str) -> String {
        run_manifest("fxmanifest.lua", src.as_bytes()).unwrap_err()
    }

    #[test]
    fn a_manifest_gives_the_same_as_lua_and_as_text() {
        let as_resource = |m| Resource { name: "x".into(), dir: PathBuf::new(), manifest: m };
        let (lua, text) = (run(PMA_LIKE), parse_manifest(PMA_LIKE));
        assert_eq!(lua.client_scripts(), text.client_scripts());
        assert_eq!(lua.server_scripts(), text.server_scripts());
        assert_eq!(lua.shared_scripts(), text.shared_scripts());
        assert_eq!(lua.files(), text.files());
        assert_eq!(lua.dependencies(), text.dependencies());
        assert_eq!(lua.first("ui_page"), text.first("ui_page"));
        assert_eq!(lua.first("description"), text.first("description"));
        assert_eq!(lua.all(&["provides"]), text.all(&["provides"]));
        assert_eq!(as_resource(lua).declared_convars(), as_resource(text).declared_convars());
    }

    #[test]
    fn a_manifest_may_use_variables_loops_and_conditions() {
        let m = run(r#"
            local debugging = false
            local parts = { 'doors', 'garage' }
            fx_version 'cerulean'
            version(('%d.%d'):format(2, 1))
            description('Made of ' .. #parts .. ' parts')
            for _, p in ipairs(parts) do
                client_script('client/' .. p .. '.lua')
            end
            if debugging then
                client_script 'client/debug.lua'
            else
                server_script 'server/main.lua'
            end
            local list = { 'a.json' }
            table.insert(list, 'b.json')
            files(list)
            server_port(3000)
            lua54(true)
        "#);
        assert_eq!(m.client_scripts(), vec!["client/doors.lua", "client/garage.lua"]);
        assert_eq!(m.server_scripts(), vec!["server/main.lua"]);
        assert_eq!(m.files(), vec!["a.json", "b.json"]);
        assert_eq!(m.first("version").as_deref(), Some("2.1"));
        assert_eq!(m.first("description").as_deref(), Some("Made of 2 parts"));
        assert_eq!(m.first("server_port").as_deref(), Some("3000"));
        assert_eq!(m.first("lua54").as_deref(), Some("true"));
    }

    #[test]
    fn a_second_value_is_kept_as_json() {
        let m = run("data_file 'AUDIO_WAVEPACK' 'audio/doors'
resource_type 'map' { gameTypes = { ['basic-gamemode'] = true } }
pages { 'a', 'b' } { 1, 2 }
");
        let extras: Vec<(&str, &str)> = m.extras.iter().map(|e| (e.key.as_str(), e.json.as_str())).collect();
        assert_eq!(
            extras,
            vec![
                ("data_file_extra", r#""audio/doors""#),
                ("resource_type_extra", r#"{"gameTypes":{"basic-gamemode":true}}"#),
                ("page_extra", "[1,2]")
            ]
        );
        assert_eq!(m.all(&["data_file", "resource_type"]), vec!["AUDIO_WAVEPACK", "map"]);
    }

    #[test]
    fn a_manifest_error_names_its_line() {
        assert!(wrong("fx_version 'cerulean'
client_scripts {
    'a.lua'
    'b.lua'
}
").starts_with("fxmanifest.lua:4: "));
        assert_eq!(wrong("fx_version 'cerulean'
client_script(nil)
"), "fxmanifest.lua:2: client_script: text or a table expected, got nil");
        assert_eq!(wrong("dependencies { es_extended }"), "fxmanifest.lua:1: dependencies: text or a table expected, got function");
        assert_eq!(wrong("local t = {}
t[1] = t
files(t)"), "fxmanifest.lua:3: files: tables nested too deep");
        assert_eq!(wrong("error('no')"), "fxmanifest.lua:1: no");
        assert_eq!(wrong("fx_version 'cerulean'
while true do end"), "fxmanifest.lua:2: the manifest runs for too long");
        assert!(wrong("local s = string.rep('x', 1 << 30)").contains("not enough memory"));
    }

    #[test]
    fn a_manifest_cannot_reach_files_or_the_system() {
        for lib in ["io", "os", "package", "debug"] {
            assert!(wrong(&format!("local x = {lib}.x")).contains("attempt to index a function value"), "{lib}");
        }
        for f in ["load", "loadfile", "dofile", "require"] {
            let m = run(&format!("{f} 'x.lua'"));
            assert_eq!(m.directives, vec![(f.to_string(), Val::Str("x.lua".into()))]);
        }
    }

    #[test]
    fn a_manifest_with_an_error_is_read_as_text_and_says_so() {
        let root = std::env::temp_dir().join(format!("vimp-manifest-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let load = |src: &[u8]| {
            std::fs::write(root.join("fxmanifest.lua"), src).unwrap();
            Resource::load("pvp", &root).unwrap()
        };
        let r = load(b"fx_version 'cerulean'\nclient_scripts { 'a.lua' 'b.lua' }\nserver_script 'server.lua'\n");
        assert_eq!(r.manifest.client_scripts(), vec!["a.lua", "b.lua"]);
        assert_eq!(r.manifest.server_scripts(), vec!["server.lua"]);
        let problem = r.manifest_problem().unwrap();
        assert!(problem.starts_with("resource pvp: ") && problem.contains("fxmanifest.lua:2: "), "{problem}");
        let r = load(b"\xef\xbb\xbffx_version 'cerulean'\nauthor 'Ren\xe9'\nserver_script 'server.lua'\n");
        assert_eq!(r.manifest_problem(), None);
        assert_eq!(r.manifest.first("author").as_deref(), Some("Ren\u{fffd}"));
        assert_eq!(r.manifest.server_scripts(), vec!["server.lua"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn globs() {
        assert!(glob_match("client/*.lua", "client/main.lua"));
        assert!(!glob_match("client/*.lua", "client/init/main.lua"));
        assert!(glob_match("client/utils/*", "client/utils/a.lua"));
        assert!(glob_match("server/**/*.lua", "server/main.lua"));
        assert!(glob_match("server/**/*.lua", "server/module/a/b.lua"));
        assert!(!glob_match("server/**/*.lua", "server/mute.js"));
        assert!(glob_match("ui/*.ogg", "ui/on.ogg"));
    }

    #[test]
    fn cfg_words_and_commands() {
        assert_eq!(words(r#"set sv_hostname "My VIMP server""#), vec!["set", "sv_hostname", "My VIMP server"]);
        assert_eq!(words("setr voice_useNativeAudio false"), vec!["setr", "voice_useNativeAudio", "false"]);
    }

    #[test]
    fn loads_resources_from_a_folder() {
        let root = std::env::temp_dir().join(format!("vimp-res-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let w = |p: &str, s: &str| {
            let f = root.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        w("resources/[voice]/voice/fxmanifest.lua", "fx_version 'cerulean'\ndependency 'base'\nshared_script 'shared.lua'\nclient_scripts { 'client/*.lua' }\nserver_script 'server/main.lua'\n");
        w("resources/[voice]/voice/shared.lua", "Cfg = {}");
        w("resources/[voice]/voice/client/a.lua", "");
        w("resources/[voice]/voice/client/b.lua", "");
        w("resources/[voice]/voice/server/main.lua", "");
        w("resources/base/fxmanifest.lua", "fx_version 'cerulean'\nserver_script 'missing.lua'\n");
        w("server.cfg", "# comment\nsetr voice_enableUi 0\nset sv_hostname \"VI:MP test\"\nsv_maxclients 12\nendpoint_add_tcp \"0.0.0.0:7790\"\nendpoint_add_udp \"0.0.0.0:7790\"\nensure voice\nexec extra.cfg\nfoo bar\n");
        w("extra.cfg", "ensure nope\n");
        let cfg = ServerCfg::load(&root.join("server.cfg")).unwrap();
        assert_eq!(cfg.start, vec!["voice", "nope"]);
        assert_eq!(cfg.convars["voice_enableUi"], ("0".into(), true));
        assert_eq!(cfg.ignored, vec!["foo bar"]);
        assert_eq!(cfg.var("sv_hostname"), Some("VI:MP test"));
        assert_eq!(cfg.var("SV_MAXCLIENTS"), Some("12"));
        assert_eq!(cfg.endpoints, vec!["0.0.0.0:7790"]);
        let l = load(&cfg, &root.join("resources"));
        let names: Vec<&str> = l.resources.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["base", "voice"]);
        let voice = &l.resources[1];
        assert_eq!(voice.client_files(), vec!["shared.lua", "client/a.lua", "client/b.lua"]);
        assert_eq!(voice.server_files(), vec!["shared.lua", "server/main.lua"]);
        assert!(l.log.iter().any(|s| s.contains("base: missing file missing.lua")));
        assert!(l.log.iter().any(|s| s.contains("nope: not found")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn client_sync_convars_auto_replicate_from_set() {
        let root = std::env::temp_dir().join(format!("vimp-sync-cfg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("server.cfg"),
            "set vimp_traffic_radius 120\nset VIMP_SYNC_SCOREBOARD 1\nset vimp_delay_max_ms 700\nset vimp_big_map_key M\nset vimp_map_reveal 1\nset sv_hostname \"Private\"\n",
        )
        .unwrap();
        let cfg = ServerCfg::load(&root.join("server.cfg")).unwrap();
        let l = load(&cfg, &root.join("resources"));
        assert_eq!(l.convars.get("vimp_traffic_radius"), Some(&("120".to_string(), true)));
        assert_eq!(l.convars.get("vimp_sync_scoreboard"), Some(&("1".to_string(), true)));
        assert_eq!(l.convars.get("vimp_delay_max_ms"), Some(&("700".to_string(), true)));
        assert_eq!(l.convars.get("vimp_big_map_key"), Some(&("M".to_string(), true)));
        assert_eq!(l.convars.get("vimp_map_reveal"), Some(&("1".to_string(), true)));
        assert_eq!(l.convars.get("sv_hostname"), Some(&("Private".to_string(), false)));
        let _ = std::fs::remove_dir_all(&root);
    }
}
