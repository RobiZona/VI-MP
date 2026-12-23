//! The VI:MP window: `launcher/` in a frameless WebView2 (wry + tao). It lists the saved servers, the ones
//! running on this PC and on the local network, and starts the game on one through `vimp play`.
//! The page talks to us with `window.ipc.postMessage(json)`; we answer with `window.vimp.state(...)`,
//! `window.vimp.notice(...)` (docs/IDENTITY.md).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
use tao::window::{Icon, WindowBuilder};
use wry::http::{header::CONTENT_TYPE, Request, Response};
use wry::{WebContext, WebViewBuilder};

use crate::diag;
use crate::discord;
use crate::hostcfg::{self, HostCfg};
use crate::hub;
use crate::ini::Ini;
use crate::masterlist;
use crate::news;
use crate::rescache;
use crate::update::{self, Release};
use crate::{config_path, exe_dir, game_exe, host_cfg_path, jstr, now_ms, personal_dir, resolve, Ctx};
use vimp_proto::{
    info_request, ServerInfo, DEFAULT_PORT, DEFAULT_RANGE, DEFAULT_TICK_HZ, MAX_RANGE, MAX_TICK_HZ, MIN_RANGE, MIN_TICK_HZ, VERSION,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The community links in the page's footer. The page asks for one by name (`{cmd:'open', link}`); it cannot
/// make us open any other address.
const LINKS: [(&str, &str); 3] = [
    ("discord", "https://discord.gg/PAAVfqVw6M"),
    ("fluxer", "https://fluxer.gg/d1mOVKb1"),
    ("github", "https://github.com/VI-MP/VI-MP"),
];

fn link_url(name: &str) -> Option<&'static str> {
    LINKS.iter().find(|(k, _)| *k == name).map(|(_, url)| *url)
}

/// Ports we look at on this PC: the default one and the ones around it, and the test range.
const LOCAL_PORTS: [std::ops::RangeInclusive<u16>; 2] = [7700..=7999, 17900..=17999];

// ---- the page's files, inside vimp.exe ---------------------------------------------------------

macro_rules! files {
    ($($path:literal),* $(,)?) => { &[$(($path, include_bytes!(concat!("../../", $path)) as &[u8])),*] };
}

static FILES: &[(&str, &[u8])] = files!(
    "launcher/index.html",
    "launcher/launcher.css",
    "launcher/app.js",
    "design/vimp.css",
    "assets/fonts/Barlow-Regular.ttf",
    "assets/fonts/Barlow-Medium.ttf",
    "assets/fonts/Barlow-SemiBold.ttf",
    "assets/fonts/Barlow-Bold.ttf",
    "assets/fonts/BarlowCondensed-Medium.ttf",
    "assets/fonts/BarlowCondensed-SemiBold.ttf",
    "assets/fonts/BarlowCondensed-Bold.ttf",
    "assets/fonts/BarlowCondensed-ExtraBold.ttf",
    "assets/fonts/BarlowCondensed-ExtraBoldItalic.ttf",
    "assets/fonts/BarlowCondensed-Black.ttf",
    "assets/fonts/BarlowCondensed-BlackItalic.ttf",
    "assets/fonts/MrDafoe-Regular.ttf",
);

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "ttf" => "font/ttf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

/// A file of the page. VIMP_UI_DIR (the repo's root) serves them from disk instead, to work on the design.
fn page_file(path: &str) -> Option<Cow<'static, [u8]>> {
    let path = path.trim_start_matches('/');
    if path.contains("..") {
        return None;
    }
    if let Some(dir) = std::env::var_os("VIMP_UI_DIR") {
        return std::fs::read(PathBuf::from(dir).join(path)).ok().map(Cow::Owned);
    }
    FILES.iter().chain(crate::locales::FILES).find(|(p, _)| *p == path).map(|(_, b)| Cow::Borrowed(*b))
}

fn serve(req: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = req.uri().path().to_string();
    // A server's icon or banner, from what the launcher keeps of it (`picture_url` writes these addresses).
    if let Some(pic) = [Pic::Icon, Pic::Banner].into_iter().find(|p| p.route() == path) {
        let found = picture_from_query(pic, req.uri().query().unwrap_or(""));
        return match found {
            // The address names the picture's version: the page may keep it.
            Some(png) => Response::builder().header(CONTENT_TYPE, "image/png").header("Cache-Control", "max-age=86400").body(Cow::Owned(png.to_vec())),
            None => Response::builder().status(404).body(Cow::Borrowed(&b"not found"[..])),
        }
        .unwrap();
    }
    match page_file(&path) {
        // no-store: a newer vimp.exe must not get the page files an older one left in WebView2's cache.
        Some(body) => Response::builder().header(CONTENT_TYPE, mime(&path)).header("Cache-Control", "no-store").body(body),
        None => Response::builder().status(404).body(Cow::Borrowed(&b"not found"[..])),
    }
    .unwrap()
}

// ---- servers ------------------------------------------------------------------------------------

#[derive(Default)]
struct Found {
    info: Option<(ServerInfo, u64)>,
}

/// How long the scan of this PC and the local network is given: they answer in a few milliseconds.
const SCAN_WAIT: Duration = Duration::from_millis(250);

/// Asks the given servers, every port of LOCAL_PORTS on this PC and the local network (broadcast), all at
/// once. The answers that come within `wait`; sooner once every known server has answered (and the scan has
/// had SCAN_WAIT), so a list where all answer is not held for the slowest possible one.
fn probe(known: &[SocketAddr], wait: Duration) -> BTreeMap<SocketAddr, (ServerInfo, u64)> {
    let mut got = BTreeMap::new();
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return got };
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(Duration::from_millis(15)));
    let local: Vec<SocketAddr> =
        LOCAL_PORTS.iter().flat_map(|r| r.clone()).map(|p| SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, p))).collect();
    let lan = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::BROADCAST, DEFAULT_PORT));
    let start = Instant::now();
    let mut sent = 0;
    let mut buf = [0u8; 512];
    while start.elapsed() < wait {
        if start.elapsed() >= SCAN_WAIT.min(wait) && known.iter().all(|a| got.contains_key(a)) {
            break;
        }
        // Twice for the ones we know of (a datagram may be lost), once for the scan.
        let round = start.elapsed().as_millis() as u32 / 250;
        if round >= sent && sent < 2 {
            let req = info_request(now_ms());
            for a in known.iter().filter(|a| !got.contains_key(*a)) {
                let _ = sock.send_to(&req, a);
            }
            if sent == 0 {
                for a in local.iter().chain(std::iter::once(&lan)) {
                    let _ = sock.send_to(&req, a);
                }
            }
            sent += 1;
        }
        // A closed local port answers with an error here (connection reset): just go on.
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            if let Some(info) = ServerInfo::decode(&buf[..n]) {
                let rtt = now_ms().saturating_sub(info.t);
                got.entry(from).or_insert((info, rtt));
            }
        }
    }
    got
}

/// `GET path` of a server's HTTP info (over TCP, on the same port as the game), 400 ms per step at most:
/// the body of a 200 answer, or None.
fn http_get(a: &SocketAddr, path: &str) -> Option<String> {
    http_get_bytes(a, path, 64 * 1024).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// `GET path` as `http_get`, the body as it came: at most `max` bytes of answer (head and body) are read, and an
/// answer that says it is longer than what came (Content-Length) is None, never a part of a file.
fn http_get_bytes(a: &SocketAddr, path: &str, max: usize) -> Option<Vec<u8>> {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect_timeout(a, Duration::from_millis(400)).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(400))).ok()?;
    s.set_write_timeout(Some(Duration::from_millis(400))).ok()?;
    s.write_all(format!("GET {path} HTTP/1.0\r\nHost: vimp\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut buf = Vec::new();
    let _ = s.take(max as u64).read_to_end(&mut buf);
    http_body(&buf)
}

/// The body of a 200 answer, whole: None for another status, and when Content-Length says more than there is.
fn http_body(answer: &[u8]) -> Option<Vec<u8>> {
    let at = answer.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&answer[..at]);
    let body = &answer[at + 4..];
    if head.split_whitespace().nth(1) != Some("200") {
        return None;
    }
    let said = head.lines().skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case("content-length").then(|| v.trim().parse::<usize>().ok()).flatten()
    });
    match said {
        Some(n) if n > body.len() => None,
        Some(n) => Some(body[..n].to_vec()),
        None => Some(body.to_vec()),
    }
}

// ---- servers' pictures -------------------------------------------------------------------------
// A server says which icon and banner it has (info.json's "iconVersion", "bannerVersion") and gives them at
// /icon.png and /banner.png. The launcher asks for a picture once, and again only when its version changes; the
// page shows it from here (`serve`). Icons are asked for with the list; a banner only when its server is looked at.

/// The largest icon taken, and its sides in pixels (square): the server's own limits (server/src/http.rs).
const ICON_MAX_BYTES: usize = 64 * 1024;
const ICON_SIDES: std::ops::RangeInclusive<u32> = 16..=256;
/// The largest banner taken, and its width and height in pixels (at least twice as wide as high): the server's too.
const BANNER_MAX_BYTES: usize = 512 * 1024;
const BANNER_WIDTH: std::ops::RangeInclusive<u32> = 480..=1920;
const BANNER_HEIGHT: std::ops::RangeInclusive<u32> = 120..=600;
/// The most pictures kept (all go when a new one would pass it).
const PICTURES_KEPT: usize = 512;

/// A PNG's width and height, from its signature and first chunk.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || png[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] || &png[12..16] != b"IHDR" {
        return None;
    }
    let side = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
    Some((side(16), side(20)))
}

/// One of the two pictures a server shows of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Pic {
    Icon,
    Banner,
}

impl Pic {
    /// Where the server gives it.
    fn path(self) -> &'static str {
        match self {
            Pic::Icon => "/icon.png",
            Pic::Banner => "/banner.png",
        }
    }
    /// Where the page asks the launcher for it.
    fn route(self) -> &'static str {
        match self {
            Pic::Icon => "/server-icon",
            Pic::Banner => "/server-banner",
        }
    }
    fn max_bytes(self) -> usize {
        match self {
            Pic::Icon => ICON_MAX_BYTES,
            Pic::Banner => BANNER_MAX_BYTES,
        }
    }
    /// Whether these bytes are one: the server's own checks (a PNG of the kind's sizes, no larger than its limit).
    fn ok(self, png: &[u8]) -> bool {
        let Some((w, h)) = png_size(png) else { return false };
        png.len() <= self.max_bytes()
            && match self {
                Pic::Icon => w == h && ICON_SIDES.contains(&w),
                Pic::Banner => BANNER_WIDTH.contains(&w) && BANNER_HEIGHT.contains(&h) && w >= 2 * h,
            }
    }
}

/// A version as a server may say it: 1 to 32 letters and digits (VI:MP's are 12 hex digits), else "".
fn picture_version(said: &str) -> String {
    if (1..=32).contains(&said.len()) && said.bytes().all(|c| c.is_ascii_alphanumeric()) {
        said.to_string()
    } else {
        String::new()
    }
}

/// Each server's pictures: the version asked for, and the picture (None: one that is refused).
type Pictures = std::collections::HashMap<(Pic, SocketAddr), (String, Option<Arc<Vec<u8>>>)>;

fn pictures() -> &'static Mutex<Pictures> {
    static PICTURES: std::sync::OnceLock<Mutex<Pictures>> = std::sync::OnceLock::new();
    PICTURES.get_or_init(Default::default)
}

/// What to keep for a server after asking for a picture: `got` is the server's answer (None: no answer).
/// No answer keeps nothing, so it is asked again; a picture that is refused is kept as none, and not asked for
/// again until the version changes.
fn picture_kept(pic: Pic, version: &str, got: Option<Vec<u8>>) -> Option<(String, Option<Arc<Vec<u8>>>)> {
    let png = got?;
    Some((version.to_string(), pic.ok(&png).then(|| Arc::new(png))))
}

/// Asks a server for a picture if `version` is not the one kept ("": it has none, and what is kept goes).
fn fetch_picture(pic: Pic, a: &SocketAddr, version: &str) {
    let lock = || pictures().lock().unwrap_or_else(|e| e.into_inner());
    if version.is_empty() {
        lock().remove(&(pic, *a));
        return;
    }
    if lock().get(&(pic, *a)).is_some_and(|(v, _)| v == version) {
        return;
    }
    // A head and the largest picture of its kind: more than that is not one.
    let Some(kept) = picture_kept(pic, version, http_get_bytes(a, pic.path(), pic.max_bytes() + 2048)) else { return };
    let mut c = lock();
    if c.len() >= PICTURES_KEPT && !c.contains_key(&(pic, *a)) {
        c.clear();
    }
    c.insert((pic, *a), kept);
}

/// The address the page shows a server's picture from, when the launcher has it:
/// `/server-icon?a=<address>&v=<version>` (`/server-banner` for the banner).
fn picture_url(pic: Pic, a: &SocketAddr) -> Option<String> {
    let c = pictures().lock().unwrap_or_else(|e| e.into_inner());
    let (version, png) = c.get(&(pic, *a))?;
    png.as_ref().map(|_| format!("{}?a={a}&v={version}", pic.route()))
}

/// `picture_url`, only when the picture kept is the version the server says it has now: an old banner is not
/// shown (and so is asked for again) once the server has another one.
fn picture_url_of(pic: Pic, a: &SocketAddr, version: &str) -> Option<String> {
    let c = pictures().lock().unwrap_or_else(|e| e.into_inner());
    let (kept, png) = c.get(&(pic, *a))?;
    (kept == version).then(|| png.as_ref().map(|_| format!("{}?a={a}&v={kept}", pic.route()))).flatten()
}

/// The picture such an address names: the one kept for that server, if it is still that version.
fn picture_from_query(pic: Pic, query: &str) -> Option<Arc<Vec<u8>>> {
    let part = |k: &str| query.split('&').find_map(|p| p.strip_prefix(k)?.strip_prefix('='));
    let a: SocketAddr = part("a")?.parse().ok()?;
    let c = pictures().lock().unwrap_or_else(|e| e.into_inner());
    let (version, png) = c.get(&(pic, a))?;
    (part("v") == Some(version.as_str())).then(|| png.clone()).flatten()
}

/// A server's text for the page: no control characters, `max` characters at most, trimmed.
fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

/// What a server says of itself in its info.json, beyond its UDP answer.
#[derive(Debug, Clone, Default, PartialEq)]
struct HttpInfo {
    /// Its VI:MP version (`"server":"VI:MP 0.2.7"`), "" when it did not say.
    version: String,
    /// The resources it runs.
    resources: Vec<String>,
    /// Where it says it is (`sets region "UK"`, else the country of `sets locale "en-GB"`): an ISO 3166-1 two-letter
    /// code in capitals, "" when it says neither or something else.
    region: String,
    /// Its mode for the list, from its public convars (`sets gametype`, `sets tags`): "rp", "free", "races" or its
    /// own word; "" when it says neither.
    mode: String,
    /// Which icon it has (`"iconVersion"`; the picture is at /icon.png), "" when it has none.
    icon_version: String,
    /// Which banner it has (`"bannerVersion"`; at /banner.png), "" when it has none.
    banner_version: String,
    /// What it says of itself (`sets sv_projectDesc "..."`, as FXServer's lists read it), "" when nothing.
    description: String,
}

/// A region as a server wrote it, as an ISO 3166-1 alpha-2 code in capitals: "gb", "UK" (the usual word for GB)
/// and "en-GB" or "en_GB" (a locale: its country) all give "GB". Anything that is not two letters gives "".
fn region_of(said: &str) -> String {
    let said = said.trim();
    let code = said.rsplit(['-', '_']).next().unwrap_or(said).trim().to_ascii_uppercase();
    if code.len() != 2 || !code.bytes().all(|c| c.is_ascii_uppercase()) {
        return String::new();
    }
    match code.as_str() {
        "UK" => "GB".to_string(),
        _ => code,
    }
}

/// A server's mode from what it says of itself. A known word in `gametype`, else in `tags`, gives one of the
/// list's three modes; another `gametype` is shown as it comes; nothing said is "".
fn mode_of(gametype: &str, tags: &str) -> String {
    let known = |text: &str| {
        text.split(|c: char| !c.is_alphanumeric()).find_map(|w| match w.to_ascii_lowercase().as_str() {
            "rp" | "roleplay" => Some("rp"),
            "race" | "races" | "racing" => Some("races"),
            "free" | "freeroam" => Some("free"),
            _ => None,
        })
    };
    let gametype = clean(gametype, 24);
    match known(&gametype).or_else(|| if gametype.is_empty() { known(tags) } else { None }) {
        Some(m) => m.to_string(),
        None => gametype,
    }
}

fn parse_info(body: &str) -> HttpInfo {
    let Some(j) = update::Json::parse(body.trim()) else { return HttpInfo::default() };
    let version = j.str("server").and_then(|s| s.strip_prefix("VI:MP ")).map(|v| clean(v, 24)).unwrap_or_default();
    let resources = match j.get("resources") {
        Some(update::Json::Arr(a)) => a
            .iter()
            .filter_map(|r| match r {
                update::Json::Str(s) => Some(clean(s, 48)),
                _ => None,
            })
            .filter(|r| !r.is_empty())
            .take(200)
            .collect(),
        _ => Vec::new(),
    };
    let var = |k: &str| j.get("vars").and_then(|v| v.str(k)).unwrap_or("");
    // Its region; a locale counts only for its country ("en-GB"), not alone ("en").
    let region = match region_of(var("region")) {
        r if !r.is_empty() => r,
        _ if var("locale").contains(['-', '_']) => region_of(var("locale")),
        _ => String::new(),
    };
    let mode = mode_of(var("gametype"), var("tags"));
    let icon_version = j.str("iconVersion").map(picture_version).unwrap_or_default();
    let banner_version = j.str("bannerVersion").map(picture_version).unwrap_or_default();
    let description = clean(var("sv_projectDesc"), 400);
    HttpInfo { version, resources, region, mode, icon_version, banner_version, description }
}

/// The info.json of the servers that answered, asked in parallel, and remembered for a minute (15 seconds when it
/// did not say its version). `force` (Refresh) asks all of them again: a server restarted with another region,
/// icon or banner shows them at once.
fn server_infos(addrs: &[SocketAddr], force: bool) -> BTreeMap<SocketAddr, HttpInfo> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static CACHE: OnceLock<Mutex<HashMap<SocketAddr, (Instant, HttpInfo)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let fresh = |at: &Instant, i: &HttpInfo| !force && at.elapsed() < Duration::from_secs(if i.version.is_empty() { 15 } else { 60 });
    let todo: Vec<SocketAddr> = {
        let c = cache.lock().unwrap_or_else(|e| e.into_inner());
        addrs.iter().filter(|a| !c.get(*a).is_some_and(|(at, i)| fresh(at, i))).copied().collect()
    };
    let asked: Vec<(SocketAddr, HttpInfo)> = std::thread::scope(|sc| {
        let hs: Vec<_> =
            todo.iter()
                .map(|a| {
                    sc.spawn(move || {
                        let info = http_get(a, "/info.json").map(|b| parse_info(&b));
                        // Its icon, with the same answer: only asked for when it is not the one kept.
                        if let Some(i) = &info {
                            fetch_picture(Pic::Icon, a, &i.icon_version);
                        }
                        (*a, info.unwrap_or_default())
                    })
                })
                .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    for (a, i) in asked {
        c.insert(a, (Instant::now(), i));
    }
    addrs.iter().filter_map(|a| c.get(a).map(|(_, i)| (*a, i.clone()))).collect()
}

/// Who is playing, for the page: the name, and the ping when the server gives one (VI:MP's says 0: none).
type Who = Vec<(String, Option<u32>)>;

/// players.json into who is playing (None: not a list).
fn parse_players(body: &str) -> Option<Who> {
    let update::Json::Arr(a) = update::Json::parse(body.trim())? else { return None };
    Some(
        a.iter()
            .filter_map(|p| {
                let name = clean(p.str("name")?, 32);
                let ping = p.num("ping").filter(|n| n.is_finite() && *n >= 1.0 && *n < 10_000.0).map(|n| n as u32);
                (!name.is_empty()).then_some((name, ping))
            })
            .take(256)
            .collect(),
    )
}

/// Who is playing on each of these servers (their players.json), asked in parallel. Remembered 3 seconds, so
/// the list stays live without asking on every redraw; 30 seconds when it did not answer (a closed TCP port
/// would otherwise hold every list for the timeout).
fn server_players(addrs: &[SocketAddr]) -> BTreeMap<SocketAddr, Who> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static CACHE: OnceLock<Mutex<HashMap<SocketAddr, (Instant, Option<Who>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let fresh = |at: &Instant, w: &Option<Who>| at.elapsed() < Duration::from_secs(if w.is_some() { 3 } else { 30 });
    let todo: Vec<SocketAddr> = {
        let c = cache.lock().unwrap_or_else(|e| e.into_inner());
        addrs.iter().filter(|a| !c.get(*a).is_some_and(|(at, w)| fresh(at, w))).copied().collect()
    };
    let asked: Vec<(SocketAddr, Option<Who>)> = std::thread::scope(|sc| {
        let hs: Vec<_> = todo.iter().map(|a| sc.spawn(move || (*a, http_get(a, "/players.json").and_then(|b| parse_players(&b))))).collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    for (a, w) in asked {
        c.insert(a, (Instant::now(), w));
    }
    addrs.iter().filter_map(|a| c.get(a).and_then(|(_, w)| w.clone()).map(|w| (*a, w))).collect()
}

fn is_this_pc(a: &SocketAddr) -> bool {
    a.ip().is_loopback()
}

/// config.ini's section of the servers added by hand.
const MANUAL: &str = "manual";
/// config.ini's section of the servers played on (address = when, in ms).
const RECENT: &str = "recent";
/// config.ini's section of the servers played on before per-server keys (docs/SERVER-KEYS.md): `recent` as it was
/// the first time this launcher started a game, never changed after. Those servers already have the install's key,
/// so a game with server_keys=1 may say it there once more, to keep its license (`vimp play --known-server`).
const PLAYED_BEFORE: &str = "played_before";
/// The key that says PLAYED_BEFORE was made (it may hold no server).
const PLAYED_BEFORE_MADE: &str = "_made";

/// Whether `addr` is one of the servers played on before per-server keys; makes that list the first time.
fn played_before(cfg: &mut crate::ini::Ini, addr: &str) -> bool {
    if cfg.get(PLAYED_BEFORE, PLAYED_BEFORE_MADE).is_none() {
        for (k, _) in cfg.pairs(RECENT) {
            cfg.set(PLAYED_BEFORE, &k, "1");
        }
        cfg.set(PLAYED_BEFORE, PLAYED_BEFORE_MADE, "1");
    }
    cfg.pairs(PLAYED_BEFORE).iter().any(|(k, _)| k != PLAYED_BEFORE_MADE && k.eq_ignore_ascii_case(addr))
}

/// resolve(), remembered for 5 minutes: the masterlist's host names would otherwise wait on DNS every few
/// seconds, for each one.
fn resolve_cached(addr: &str) -> Option<SocketAddr> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    if let Ok(sa) = addr.parse::<SocketAddr>() {
        return Some(sa).filter(|s| s.is_ipv4());
    }
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, Option<SocketAddr>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((at, sa)) = cache.lock().ok()?.get(addr) {
        if at.elapsed() < Duration::from_secs(300) {
            return *sa;
        }
    }
    let sa = resolve(addr);
    if let Ok(mut c) = cache.lock() {
        c.insert(addr.to_string(), (Instant::now(), sa));
    }
    sa
}

/// An address typed into Add server: host or IP, and the port (DEFAULT_PORT when there is none).
/// Err, for the page, when it is not one (no spaces, nothing config.ini cannot keep in a key).
fn manual_addr(host: &str, port: &str) -> Result<String, String> {
    let host = host.trim();
    let (host, port) = match (host.rsplit_once(':'), port.trim()) {
        // "1.2.3.4:7790" in the host field wins over the port field.
        (Some((h, p)), _) if !h.contains(':') => (h, p.to_string()),
        (_, "") => (host, DEFAULT_PORT.to_string()),
        (_, p) => (host, p.to_string()),
    };
    if host.is_empty() {
        return Err("Type the server's IP or host name.".into());
    }
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(format!("\"{host}\" is not an IP or host name."));
    }
    match port.parse::<u32>() {
        Ok(p) if (1..=65535).contains(&p) => Ok(format!("{host}:{p}")),
        _ => Err(format!("Port \"{port}\": a whole number from 1 to 65535.")),
    }
}

/// The page's `state`: who we are, whether the game and the client are found, the servers, and the
/// server this window hosts (`hosting`, from Host::hosting_json).
///
/// Each server says where it comes from, for the page's tabs: `public` (on the masterlist), `manual` (added by
/// hand: the address it was added as), `official` (on the masterlist's official list), `local`/`lan` (this PC /
/// the local network), `fav`, `recent`, and `from`, the first of fav, manual, public, scan (found by asking this
/// PC and the network) and recent.
///
/// The masterlist's servers are only listed (and asked) while the Public tab is open (`public_open`); else
/// only how many there were last time is sent, for the tab.
/// One of the client's files (vimp.asi, ViceHook, its loader) in a word, as client_state says it: ready, missing
/// (Connect installs it), other (Connect updates it), changed (not from this release) or absent (not beside
/// vimp.exe either, so Connect cannot install it).
fn client_part(word: &str, fixable: bool) -> &'static str {
    match (word, fixable) {
        ("ready" | "installed", _) => "ready",
        ("other version", _) => "other",
        ("not from this release", _) => "changed",
        ("missing", true) => "missing",
        ("missing", false) => "absent",
        _ => "other",
    }
}

/// What the last round of asking the servers found: the answers (with the ping), their info.json, who plays,
/// and every address that was asked (a server the list shows that is not among them has not been asked yet).
#[derive(Clone, Default)]
struct Measured {
    asked: Vec<SocketAddr>,
    got: BTreeMap<SocketAddr, (ServerInfo, u64)>,
    infos: BTreeMap<SocketAddr, HttpInfo>,
    playing: BTreeMap<SocketAddr, Who>,
}

/// Every server the list has an address for: favourites, added by hand, Recent, and the masterlist's while
/// Servers > Public is open. Host names are resolved once every few minutes, not on every list.
fn known_servers(ctx: &Ctx, public: &masterlist::Public, public_open: bool) -> Vec<SocketAddr> {
    let mut known: Vec<SocketAddr> = ctx.cfg.pairs("servers").iter().filter_map(|(_, v)| resolve_cached(v)).collect();
    known.extend(ctx.cfg.pairs(MANUAL).iter().filter_map(|(a, _)| resolve_cached(a)));
    known.extend(ctx.cfg.pairs(RECENT).iter().filter_map(|(r, _)| resolve_cached(r)));
    known.extend(public.servers.iter().filter(|_| public_open).filter_map(|l| resolve_cached(&l.addr)));
    known.sort();
    known.dedup();
    known
}

/// Asks the servers: the ping over UDP, then over TCP, both at once, info.json (version, resources, region,
/// pictures) of every one that answered and who is playing on the ones that are not empty. `force`: Refresh.
fn measure(known: &[SocketAddr], force: bool) -> Measured {
    let got = probe(known, Duration::from_millis(700));
    let busy: Vec<SocketAddr> = got.iter().filter(|(_, (i, _))| i.players > 0).map(|(a, _)| *a).collect();
    let (infos, playing) = std::thread::scope(|sc| {
        let p = sc.spawn(|| server_players(&busy));
        (server_infos(&got.keys().copied().collect::<Vec<_>>(), force), p.join().unwrap_or_default())
    });
    Measured { asked: known.to_vec(), got, infos, playing }
}

/// The page's state, with the servers as `m` found them. A server `m` did not ask yet (just listed by the
/// masterlist, just added) is `"pending"`: shown at once with what the masterlist says, its ping to come.
fn state_json(ctx: &Ctx, hosting: &str, public: &masterlist::Public, public_open: bool, m: &Measured) -> String {
    let saved = ctx.cfg.pairs("servers");
    // Added by hand (Add server): address = name, the name may be empty.
    let manual = ctx.cfg.pairs(MANUAL);
    let recent: Vec<String> = ctx.cfg.pairs(RECENT).into_iter().map(|(k, _)| k).collect();
    let resolve = |a: &str| resolve_cached(a);
    let listed: Vec<(&masterlist::Listed, Option<SocketAddr>)> =
        public.servers.iter().filter(|_| public_open).map(|l| (l, resolve_cached(&l.addr))).collect();
    let Measured { asked, got, infos, playing } = m;

    struct Row<'a> {
        addr: String,
        label: Option<String>,
        found: Found,
        fav: bool,
        /// The address as it was added by hand, for Remove.
        manual: Option<String>,
        /// The masterlist's entry.
        public: Option<&'a masterlist::Listed>,
        from: &'static str,
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut seen: Vec<SocketAddr> = Vec::new();
    for (label, addr) in &saved {
        let sa = resolve(addr);
        if sa.is_some_and(|s| seen.contains(&s)) {
            continue;
        }
        seen.extend(sa);
        rows.push(Row {
            addr: addr.clone(),
            label: Some(label.clone()),
            found: Found { info: sa.and_then(|s| got.get(&s).cloned()) },
            fav: true,
            manual: None,
            public: None,
            from: "fav",
        });
    }
    for (addr, label) in &manual {
        let sa = resolve(addr);
        // Also a favourite: the same row, marked manual.
        if let Some(r) = rows.iter_mut().find(|r| r.addr == *addr || (sa.is_some() && resolve(&r.addr) == sa)) {
            r.manual = Some(addr.clone());
            continue;
        }
        seen.extend(sa);
        let label = Some(label.clone()).filter(|l| !l.is_empty());
        rows.push(Row {
            addr: addr.clone(),
            label,
            found: Found { info: sa.and_then(|s| got.get(&s).cloned()) },
            fav: false,
            manual: Some(addr.clone()),
            public: None,
            from: "manual",
        });
    }
    for (l, sa) in &listed {
        // Already a favourite or added by hand: the same row, marked public.
        if let Some(r) = rows.iter_mut().find(|r| r.addr.eq_ignore_ascii_case(&l.addr) || (sa.is_some() && resolve_cached(&r.addr) == *sa)) {
            r.public = Some(l);
            continue;
        }
        seen.extend(*sa);
        rows.push(Row {
            addr: l.addr.clone(),
            label: None,
            found: Found { info: sa.and_then(|s| got.get(&s).cloned()) },
            fav: false,
            manual: None,
            public: Some(l),
            from: "public",
        });
    }
    for (sa, r) in got.iter() {
        if seen.contains(sa) {
            continue;
        }
        // A server listening on every address answers on 127.0.0.1 and on the broadcast: keep one.
        if !is_this_pc(sa) && got.iter().any(|(o, x)| is_this_pc(o) && o.port() == sa.port() && x.0.name == r.0.name) {
            continue;
        }
        seen.push(*sa);
        rows.push(Row { addr: sa.to_string(), label: None, found: Found { info: Some(r.clone()) }, fav: false, manual: None, public: None, from: "scan" });
    }
    for addr in &recent {
        let sa = resolve(addr);
        if sa.is_some_and(|s| seen.contains(&s)) || rows.iter().any(|r| r.addr == *addr) {
            continue;
        }
        seen.extend(sa);
        rows.push(Row { addr: addr.clone(), label: None, found: Found::default(), fav: false, manual: None, public: None, from: "recent" });
    }

    let servers: Vec<String> = rows
        .iter()
        .map(|r| {
            let sa = resolve_cached(&r.addr);
            let here = sa.is_some_and(|s| is_this_pc(&s));
            let lan = !here
                && sa.is_some_and(|s| match s.ip() {
                    std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_link_local(),
                    _ => false,
                });
            let place = if here { "this PC" } else if lan { "local network" } else { "internet" };
            let pl = r.public;
            let locked = r.found.info.as_ref().map_or(pl.is_some_and(|l| l.locked), |(i, _)| i.locked);
            let pending = sa.is_some_and(|s| !asked.contains(&s));
            let (name, players, slots, ping, desc) = match &r.found.info {
                Some((i, rtt)) => {
                    let d = if i.version != VERSION {
                        format!("This server speaks protocol version {}, this client {VERSION}: update one of them.", i.version)
                    } else if i.spawn.is_some() {
                        "Freeroam: you start at the server's spawn point, from the same save past the prologue and with no police.".to_string()
                    } else {
                        "Freeroam, from where the game puts you.".to_string()
                    };
                    (i.name.clone(), i.players as u32, i.max as u32, rtt.to_string(), d)
                }
                // Not answering: what the masterlist says of it, if it is there.
                None => match pl {
                    Some(l) => (l.name.clone(), if pending { l.players } else { 0 }, l.max, "null".into(), String::new()),
                    None => (r.label.clone().unwrap_or_else(|| r.addr.clone()), 0, 0, "null".into(), String::new()),
                },
            };
            let http = sa.and_then(|s| infos.get(&s));
            // Its own word (info.json) first, else what it told the masterlist.
            let version = http
                .map(|i| i.version.clone())
                .filter(|v| !v.is_empty())
                .or_else(|| pl.map(|l| l.version.clone()).filter(|v| !v.is_empty()))
                .unwrap_or_default();
            let resources = http.map(|i| i.resources.iter().map(|r| jstr(r)).collect::<Vec<_>>().join(",")).unwrap_or_default();
            // Who is playing: only of a server that answered now and is not empty.
            let who = match (&r.found.info, sa.and_then(|s| playing.get(&s))) {
                (Some((i, _)), Some(w)) if i.players > 0 => w
                    .iter()
                    .map(|(n, p)| format!("{{\"name\":{},\"ping\":{}}}", jstr(n), p.map_or("null".to_string(), |p| p.to_string())))
                    .collect::<Vec<_>>()
                    .join(","),
                _ => String::new(),
            };
            let other_version = !version.is_empty() && version != update::current();
            let region = http.map(|i| i.region.as_str()).unwrap_or("");
            let or_null = |u: Option<String>| u.map(|u| jstr(&u)).unwrap_or_else(|| "null".into());
            // Its pictures: only the ones it says it has now (a server restarted with another one shows it).
            let icon = or_null(sa.and_then(|s| match http {
                Some(i) => picture_url_of(Pic::Icon, &s, &i.icon_version),
                None => picture_url(Pic::Icon, &s),
            }));
            // Its banner: the version it says it has (the page asks for it when the server is looked at: `banner`),
            // and the picture once the launcher has it.
            let banner = or_null(http.map(|i| i.banner_version.clone()).filter(|v| !v.is_empty()));
            let photo = or_null(sa.zip(http).filter(|(_, i)| !i.banner_version.is_empty()).and_then(|(s, i)| picture_url_of(Pic::Banner, &s, &i.banner_version)));
            // Its own words (sets sv_projectDesc) before the launcher's.
            let desc = http.map(|i| i.description.clone()).filter(|d| !d.is_empty()).unwrap_or(desc);
            // Its own word (sets gametype / sets tags); a server that says nothing is freeroam.
            let mode = http.map(|i| i.mode.as_str()).filter(|m| !m.is_empty()).unwrap_or("free");
            let name = match &r.label {
                Some(l) if r.found.info.is_some() && !l.eq_ignore_ascii_case(&name) => format!("{name} ({l})"),
                _ => name,
            };
            format!(
                "{{\"id\":{a},\"addr\":{a},\"name\":{},\"sub\":{},\"mode\":{},\"players\":{players},\"slots\":{slots},\"ping\":{ping},\"pending\":{pending},\
                 \"fav\":{},\"manual\":{},\"recent\":{},\"public\":{},\"official\":{},\"from\":\"{}\",\"local\":{here},\"lan\":{lan},\"locked\":{locked},\
                 \"version\":{},\"otherVersion\":{other_version},\"description\":{},\"region\":\"{region}\",\"icon\":{icon},\"banner\":{banner},\"photo\":{photo},\"resources\":[{resources}],\"who\":[{who}]}}",
                jstr(&name),
                jstr(&format!("{} · {place}", r.addr)),
                jstr(mode),
                r.fav,
                r.manual.as_deref().map(jstr).unwrap_or_else(|| "null".into()),
                recent.iter().any(|x| x == &r.addr),
                pl.is_some(),
                // Also outside the Public tab (a favourite, Recent): from the last list fetched.
                pl.is_some_and(|l| l.official) || public.servers.iter().any(|l| l.official && l.addr.eq_ignore_ascii_case(&r.addr)),
                r.from,
                jstr(&version),
                jstr(&desc),
                a = jstr(&r.addr),
            )
        })
        .collect();
    // How the masterlist went, for the Public tab's empty state.
    let public_json = format!(
        "{{\"open\":{public_open},\"tried\":{},\"count\":{},\"error\":{}}}",
        public.at.is_some(),
        public.servers.len(),
        public.error.as_deref().map(jstr).unwrap_or_else(|| "null".into())
    );

    let profile = profile_name(ctx);
    let rt = ctx.runtime(None, None);
    let game = match &rt {
        Ok(rt) => match game_exe(ctx, rt, None) {
            Ok(_) => Some(rt.label()),
            Err(_) => Some(format!("{} · game exe not found", rt.label())),
        },
        Err(_) => None,
    };
    // The client in the layer's mods, as Connect will find it. clientParts says it in a word per file for the
    // footer's one short line (client_part); client and vicehook keep the long English, for its tooltip.
    let mut parts: Vec<String> = Vec::new();
    let (client, vicehook) = match &rt {
        Ok(rt) => {
            let st = crate::client_state(ctx, rt);
            for (i, label) in ["ViceHook", "vimp.asi", "loader"].iter().enumerate().take(st.len()) {
                let (_, w, fixable) = st[i];
                parts.push(format!("{{\"name\":{},\"state\":{}}}", jstr(label), jstr(client_part(w, fixable))));
            }
            let word = |i: usize| -> String {
                let (_, w, fixable) = st[i];
                match (w, fixable) {
                    ("other version", _) => "other version, updates on Connect".into(),
                    ("not from this release", _) => "changed, not from this release (Update or restore the zip)".into(),
                    ("missing", true) => "missing, installs on Connect".into(),
                    ("missing", false) => "missing: not beside vimp.exe".into(),
                    (w, _) => w.into(),
                }
            };
            // ViceHook's loader, when the layer needs one, is part of ViceHook's line.
            let vh = if st.len() > 2 { format!("{} · loader {}", word(0), word(2)) } else { word(0) };
            (Some(format!("vimp.asi {}", word(1))), Some(vh))
        }
        Err(_) => (None, None),
    };
    let opt = |o: Option<String>| o.map(|s| jstr(&s)).unwrap_or_else(|| "null".into());
    format!(
        "{{\"profile\":{},\"profiles\":[{}],\"settings\":{},\"host\":{},\"hosting\":{hosting},\"game\":{},\"client\":{},\"vicehook\":{},\"clientParts\":[{}],\"publicList\":{public_json},\"clientVersion\":{},\"setup\":{},\"servers\":[{}]}}",
        jstr(&profile),
        profiles(ctx).iter().map(|p| jstr(p)).collect::<Vec<_>>().join(","),
        settings_json(ctx),
        host_json(ctx),
        opt(game),
        opt(client),
        opt(vicehook),
        parts.join(","),
        jstr(&update::current()),
        needs_setup(ctx, rt.is_ok()),
        servers.join(",")
    )
}

// ---- the hosted server's settings ------------------------------------------------------------------

/// resources.vimp.app, or `resources_hub` in config.ini (a test hub).
pub(crate) fn hub_base() -> String {
    hub::base(Ctx::load().get("resources_hub"))
}

/// Where the hub's resources go: the hosted server's resources folder, and `personal` and `hub-backups` beside
/// config.ini.
fn hub_places(ctx: &Ctx) -> hub::Places {
    let dir = config_path().parent().map(Path::to_path_buf).unwrap_or_else(exe_dir);
    hub::Places { resources: host_cfg(ctx).resources_dir(&host_cfg_path()), personal: personal_dir(), backups: dir.join("hub-backups") }
}

/// The Host server screen's settings: server.cfg if there is one, else defaults named after the profile.
fn host_cfg(ctx: &Ctx) -> HostCfg {
    let defaults = HostCfg::new(&format!("{}'s server", profile_name(ctx)));
    match std::fs::read_to_string(host_cfg_path()) {
        Ok(text) => HostCfg::parse(&text, defaults),
        Err(_) => defaults,
    }
}

fn host_json(ctx: &Ctx) -> String {
    let c = host_cfg(ctx);
    let path = host_cfg_path();
    let list = |v: &[String]| v.iter().map(|s| jstr(s)).collect::<Vec<_>>().join(",");
    let resdir = c.resources_dir(&path);
    format!(
        "{{\"name\":{},\"port\":{},\"lan\":{},\"max\":{},\"password\":{},\"spawn\":{},\"defaultSpawn\":{},\"resources\":{},\"ensure\":[{}],\
         \"convars\":[{}],\"path\":{},\"saved\":{},\"resdir\":{},\"available\":[{}],\
         \"tickHz\":{},\"range\":{},\"advanced\":{{\"tickHz\":[{},{},{}],\"range\":[{},{},{}]}}}}",
        jstr(&c.name),
        c.port,
        c.lan,
        c.max,
        jstr(&c.password),
        jstr(&c.spawn),
        jstr(hostcfg::DEFAULT_SPAWN),
        jstr(&c.resources),
        list(&c.ensure),
        c.convars.iter().map(|(k, v)| format!("[{},{}]", jstr(k), jstr(v))).collect::<Vec<_>>().join(","),
        jstr(&path.display().to_string()),
        path.is_file(),
        jstr(&resdir.display().to_string()),
        list(&hostcfg::available(&resdir)),
        c.tick_hz,
        c.range,
        MIN_TICK_HZ,
        DEFAULT_TICK_HZ,
        MAX_TICK_HZ,
        MIN_RANGE,
        DEFAULT_RANGE,
        MAX_RANGE,
    )
}

/// The Host server screen's fields, from the page: ensure and convars come as lines ("name", "key=value").
fn host_cfg_from(msg: &str, base: HostCfg) -> (HostCfg, Vec<String>) {
    let mut bad = Vec::new();
    let mut c = base;
    let f = |k: &str| field(msg, k).unwrap_or_default();
    c.name = f("name").trim().to_string();
    match f("port").trim().parse::<u32>() {
        Ok(p) if (1..=65535).contains(&p) => c.port = p as u16,
        _ => bad.push("Port: 1 to 65535".to_string()),
    }
    match f("max").trim().parse::<u32>() {
        Ok(m) => c.max = m,
        Err(_) => bad.push(format!("Max players: 1 to {}", hostcfg::MAX_PLAYERS)),
    }
    c.lan = f("lan") == "true";
    // Advanced; an older page does not send them.
    if let Some(h) = field(msg, "tickHz") {
        match h.trim().parse::<u16>() {
            Ok(h) => c.tick_hz = h,
            Err(_) => bad.push(format!("Tick rate: {MIN_TICK_HZ} to {MAX_TICK_HZ} Hz")),
        }
    }
    if let Some(r) = field(msg, "range") {
        match r.trim().parse::<u32>() {
            Ok(r) => c.range = r,
            Err(_) => bad.push(format!("Range: {MIN_RANGE} to {MAX_RANGE} m")),
        }
    }
    c.password = f("password");
    c.spawn = f("spawn").trim().to_string();
    c.resources = f("resources").trim().to_string();
    c.ensure = Vec::new();
    for r in f("ensure").lines().map(str::trim).filter(|r| !r.is_empty()) {
        if !c.ensure.iter().any(|x| x == r) {
            c.ensure.push(r.to_string());
        }
    }
    c.convars = f("convars")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| match l.split_once('=') {
            Some((k, v)) => (k.trim().to_string(), v.trim().to_string()),
            None => (l.trim().to_string(), String::new()),
        })
        .collect();
    for e in c.check() {
        if !bad.contains(&e) {
            bad.push(e);
        }
    }
    (c, bad)
}

// ---- settings and profiles ------------------------------------------------------------------------

/// The keys of config.ini the Settings screen edits. Graphics, controls and intro movies are not among them:
/// the game takes those from the layer's own settings (its F10 menu, settings.ini...), as when the layer starts it.
const SETTINGS: [&str; 11] = ["language", "name", "larp", "runtime", "console", "game", "base_save", "auto_update", "update_channel", "news", "discord"];
/// Keys older launchers wrote to config.ini (Settings > Graphics and controls). Nothing reads them now; saving
/// the settings takes them out.
const OLD_SETTINGS: [&str; 6] = ["resolution", "upscaler", "quality", "fg", "controls", "skip_intro"];

fn settings_json(ctx: &Ctx) -> String {
    let mut fields: Vec<String> = SETTINGS.iter().map(|k| format!("{}:{}", jstr(k), jstr(&ctx.get(k).unwrap_or_default()))).collect();
    // The in-game ones, from the client's vimp.ini; null when there is no larp folder yet.
    match game_ini(ctx) {
        Some(path) => {
            let ini = Ini::load(&path);
            let g: Vec<String> = GAME_SETTINGS.iter().map(|(k, d)| format!("{}:{}", jstr(k), jstr(&ini.get("vimp", k).unwrap_or_else(|| d.to_string())))).collect();
            fields.push(format!("\"ingame\":{{{}}}", g.join(",")));
        }
        None => fields.push("\"ingame\":null".into()),
    }
    // The Discord account this PC is linked to (gamelink.rs): its name, "" when it has none to show; null: not linked.
    fields.push(format!("\"discordLink\":{}", crate::gamelink::linked().map(|(_, n)| jstr(&n)).unwrap_or_else(|| "null".into())));
    format!("{{{}}}", fields.join(","))
}

/// The client's settings the in-game menu (F2) has too, with the client's defaults (chat, the player list, name
/// tags and blips are not here: the server's resources decide them). The launcher writes them
/// to larp\mods\vimp.ini, and a running game picks the change up within a second.
const GAME_SETTINGS: [(&str, &str); 35] = [
    ("debug", "0"),
    ("tag_range", "150"),
    ("ui_scale", "1"),
    ("voice", "1"),
    ("voice_mode", "ptt"),
    ("voice_volume", "1"),
    ("mic_gain", "1"),
    ("chat_lines", "7"),
    ("chat_lines_typing", "12"),
    // The game's keys (client/vimp.cpp keyByName reads them; the F2 menu has the same rows).
    ("chat_key", "Enter"),
    ("players_key", "F3"),
    ("voice_key", "N"),
    ("menu_key", "F2"),
    ("console_key", "F8"),
    ("debug_key", "F11"),
    ("scoreboard_key", "F4"),
    ("map_key", "DOWN"),
    ("big_map_key", "none"),
    ("weapon_pickup_key", "E"),
    ("weapon_drop_key", "none"),
    ("passenger_key", "G"),
    ("point_key", "B"),
    ("voice_input_device", ""),
    ("voice_output_device", ""),
    // Advanced: the trace channel (docs/TRACE.md), read when the game starts. "" leaves the client's default.
    ("trace", ""),
    ("trace_level", "info"),
    ("trace_snapshot_hz", ""),
    ("trace_legacy_log", "1"),
    ("trace_csv", ""),
    // Advanced: the most car copies of other players made at once (client/vimp.cpp).
    ("car_copies_max", "96"),
    // Advanced: tuning of how the copies of other players are ordered and told apart (client/vimp.cpp).
    ("stand_heading_deg", "6"),
    ("jump_turn_pause_ms", "300"),
    ("order_budget", "16"),
    ("jump_vz_air", "1.2"),
    // Advanced: how far the head must drop below standing to confirm a crouch (client/crouch.h).
    ("duck_drop_m", "0.28"),
];

/// The client's vimp.ini: in the mods folder of the game layer the launcher plays with.
fn game_ini(ctx: &Ctx) -> Option<std::path::PathBuf> {
    ctx.runtime(None, None).ok().map(|rt| rt.mods.join("vimp.ini"))
}

/// Checks one in-game setting; the value as it goes in vimp.ini.
fn check_game_setting(key: &str, value: &str) -> Result<String, String> {
    let v = value.trim();
    let range = |lo: f32, hi: f32| match v.parse::<f32>() {
        Ok(x) if (lo..=hi).contains(&x) => Ok(v.to_string()),
        _ => Err(format!("{key}: {v} is not a number from {lo} to {hi}")),
    };
    match key {
        "debug" | "voice" if v == "0" || v == "1" => Ok(v.to_string()),
        "debug" | "voice" => Err(format!("{key}: {v} is not 0 or 1")),
        "voice_mode" if matches!(v, "ptt" | "open" | "listen") => Ok(v.to_string()),
        "voice_mode" => Err(format!("voice_mode: {v} is not ptt, open or listen")),
        "trace" | "trace_csv" if v.is_empty() || v == "0" || v == "1" => Ok(v.to_string()),
        "trace_legacy_log" if v == "0" || v == "1" => Ok(v.to_string()),
        "trace" | "trace_csv" | "trace_legacy_log" => Err(format!("{key}: {v} is not 0 or 1")),
        "trace_level" if matches!(v, "error" | "warn" | "info" | "debug") => Ok(v.to_string()),
        "trace_level" => Err(format!("trace_level: {v} is not error, warn, info or debug")),
        "trace_snapshot_hz" if v.is_empty() || matches!(v.parse::<u32>(), Ok(0..=20)) => Ok(v.to_string()),
        "trace_snapshot_hz" => Err(format!("trace_snapshot_hz: {v} is not a number from 0 to 20")),
        "car_copies_max" if matches!(v.parse::<u32>(), Ok(1..=500)) => Ok(v.to_string()),
        "car_copies_max" => Err(format!("car_copies_max: {v} is not a number from 1 to 500")),
        "tag_range" => range(10.0, 2000.0),
        "ui_scale" => range(0.5, 3.0),
        "voice_volume" => range(0.0, 2.0),
        "mic_gain" => range(0.0, 4.0),
        // Windows' endpoint ids ("{0.0.1.00000000}.{guid}"); "" is the default device.
        "voice_input_device" | "voice_output_device" if v.len() <= 300 && !v.chars().any(|c| c.is_control() || c == '[' || c == ']') => Ok(v.to_string()),
        "voice_input_device" | "voice_output_device" => Err(format!("{key}: not a device id")),
        "stand_heading_deg" => range(0.0, 45.0),
        "jump_turn_pause_ms" => range(0.0, 2000.0),
        "order_budget" => range(0.0, 256.0),
        "jump_vz_air" => range(0.5, 10.0),
        // client/vimp.cpp clamps it to 0.10-0.80.
        "duck_drop_m" => range(0.1, 0.8),
        "chat_lines" if matches!(v.parse::<u32>(), Ok(1..=30)) => Ok(v.to_string()),
        "chat_lines" => Err(format!("chat_lines: {v} is not a number from 1 to 30")),
        "chat_lines_typing" if matches!(v.parse::<u32>(), Ok(1..=40)) => Ok(v.to_string()),
        "chat_lines_typing" => Err(format!("chat_lines_typing: {v} is not a number from 1 to 40")),
        k if k.ends_with("_key") && GAME_SETTINGS.iter().any(|(g, _)| *g == k) => {
            // Only these may be none (no key): the others must have one.
            let none_ok = matches!(k, "scoreboard_key" | "map_key" | "big_map_key" | "weapon_pickup_key" | "weapon_drop_key" | "passenger_key" | "point_key");
            key_name(v, none_ok).ok_or_else(|| format!("{key}: {v} is not a key (a letter, a digit, F1-F24, Enter, an arrow, CAPSLOCK or LALT)"))
        }
        _ => Err(format!("unknown setting {key}")),
    }
}

/// A key as the client's keyByName reads it (client/vimp.cpp), written the way it is shown: "Enter", "none", "F3",
/// "T", "DOWN", "CAPSLOCK", "LALT". None if it is not one of the game's settings keys.
fn key_name(v: &str, none_ok: bool) -> Option<String> {
    let k = v.trim().to_ascii_uppercase();
    match k.as_str() {
        "NONE" if none_ok => Some("none".into()),
        "ENTER" | "RETURN" => Some("Enter".into()),
        "UP" | "DOWN" | "LEFT" | "RIGHT" | "CAPSLOCK" | "LALT" => Some(k),
        "ALT" => Some("LALT".into()),
        _ if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => Some(k),
        _ if k.starts_with('F') && matches!(k[1..].parse::<u32>(), Ok(1..=24)) && !k[1..].starts_with('0') => Some(k),
        _ => None,
    }
}

/// The profiles: the names in [profiles], with the one in use first if it is not there.
fn profiles(ctx: &Ctx) -> Vec<String> {
    let mut list: Vec<String> = ctx.cfg.pairs("profiles").into_iter().map(|(k, _)| k).collect();
    let me = profile_name(ctx);
    if !list.iter().any(|p| p == &me) {
        list.insert(0, me);
    }
    list
}

fn clean_name(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() && !"=[];#\"".contains(*c)).collect::<String>().trim().chars().take(24).collect()
}

/// Checks one setting from the page; Ok(None) means "use the default" (the key is removed).
fn check_setting(key: &str, value: &str) -> Result<Option<String>, String> {
    let v = value.trim();
    if v.is_empty() {
        return Ok(None);
    }
    let one_of = |opts: &[&str]| if opts.contains(&v) { Ok(Some(v.to_string())) } else { Err(format!("{key}: {v} is not one of {}", opts.join(", "))) };
    match key {
        // The launcher's language (launcher/locales): empty follows Windows.
        "language" => crate::locales::check(v).map(Some),
        "name" => Ok(Some(clean_name(v)).filter(|n| !n.is_empty())),
        "larp" if crate::is_layer(std::path::Path::new(v)) => Ok(Some(v.to_string())),
        "larp" => Err(format!("{v} is not a game folder VI:MP knows: no larp (or a fork of it), VIctory, VIctory Bogdy, VIctory Suspect or Darner in it")),
        "runtime" => crate::Family::parse(v).map(|f| f.map(|f| f.word().to_string())),
        "console" if v.eq_ignore_ascii_case("auto") => Ok(None),
        "console" => match v.to_ascii_lowercase().as_str() {
            "x" | "series-x" => Ok(Some("x".to_string())),
            "s" | "series-s" => Ok(Some("s".to_string())),
            _ => Err(format!("{key}: {v} is not auto, x or s")),
        },
        "game" if std::path::Path::new(v).is_file() => Ok(Some(v.to_string())),
        "game" => Err(format!("{v} is not a file")),
        // Freeroam from VI:MP's base save instead of a new game (main.rs play): off is the default: no key.
        "base_save" if v == "off" => Ok(None),
        "base_save" => one_of(&["on"]),
        // auto is the default: no key.
        "auto_update" if v == "auto" => Ok(None),
        "auto_update" => one_of(&["notify", "off"]),
        // stable is the default: no key.
        "update_channel" if v == "stable" => Ok(None),
        "update_channel" => one_of(&["beta"]),
        // VI:MP's news (the News tab, news.rs): on is the default: no key.
        "news" if v == "on" => Ok(None),
        "news" => one_of(&["off"]),
        // Discord's presence (discord.rs): on is the default: no key; private hides the server.
        "discord" if v == "on" => Ok(None),
        "discord" => one_of(&["private", "off"]),
        _ => Err(format!("unknown setting {key}")),
    }
}

fn profile_name(ctx: &Ctx) -> String {
    ctx.get("name").or_else(|| std::env::var("USERNAME").ok()).unwrap_or_else(|| "Player".into())
}

// ---- quick setup (the first-run wizard) ----------------------------------------------------------
//
// The page walks a new player through what Connect needs, one step at a time: which build ("port") they play
// with, its folder, the game and their name. Each step is checked here while they go (`setup_check`, nothing is
// saved), and saved at the end with the Settings screen's own `settings` message plus `setup: done`.

/// Whether the window opens the quick setup by itself: it was never finished or skipped, and VI:MP has no game
/// layer to play with yet (a player who set the folder before this screen existed never sees it).
fn needs_setup(ctx: &Ctx, have_layer: bool) -> bool {
    ctx.get("setup").is_none() && !have_layer
}

/// A build family's name for people.
fn family_name(f: crate::runtime::Family) -> &'static str {
    f.name()
}

/// One check for the page: whether it is fine, a line for people, and more fields (each already JSON).
fn check_json(ok: bool, text: &str, more: &[(&str, String)]) -> String {
    let mut s = format!("{{\"ok\":{ok},\"text\":{}", jstr(text));
    for (k, v) in more {
        s.push_str(&format!(",{}:{v}", jstr(k)));
    }
    s.push('}');
    s
}

/// The checks of what the quick setup has so far: `runtime` (the build, empty for "find it"), `larp` (its folder
/// or program), `game` (empty: the one the build knows) and `name`. `seq` comes back, so the page can drop an
/// answer to something it has typed over since.
fn setup_check_json(ctx: &Ctx, msg: &str) -> String {
    use crate::runtime::{detect, Family, Runtime};
    let f = |k: &str| field(msg, k).unwrap_or_default().trim().trim_matches('"').to_string();
    let (larp, game, name) = (f("larp"), f("game"), f("name"));
    let path = Path::new(&larp);
    let layer: Result<Runtime, (String, Option<Family>)> = match Family::parse(&f("runtime")) {
        Err(e) => Err((e, None)),
        Ok(Some(Family::Custom)) => Err(("A custom layer is set in config.ini (runtime_command and runtime_mods), not here.".into(), None)),
        Ok(_) if larp.is_empty() => Err(("No folder yet.".into(), None)),
        Ok(_) if !path.exists() => Err((format!("{larp} does not exist."), None)),
        Ok(want) => Runtime::open(path, want, None, None).map_err(|e| match (want, detect(path, None)) {
            // The folder holds another build: say which, so the page can offer to switch to it.
            (Some(w), Ok((other, _, _))) => (format!("This is a {} folder, not {}.", family_name(other), family_name(w)), Some(other)),
            _ => (e, None),
        }),
    };
    let layer_json = match &layer {
        Ok(rt) => check_json(
            true,
            &format!("{} found: {}", rt.build_name(), rt.exe.display()),
            &[
                ("family", jstr(rt.family.word())),
                ("build", jstr(&rt.build_name())),
                ("label", jstr(&rt.label())),
                ("root", jstr(&rt.root.display().to_string())),
                ("mods", jstr(&rt.mods.display().to_string())),
            ],
        ),
        Err((e, other)) => check_json(false, e, &[("other", other.map(|o| jstr(o.word())).unwrap_or_else(|| "null".into()))]),
    };

    let first = "Pick the game folder first.";
    let game_json = match &layer {
        Err(_) => check_json(false, first, &[]),
        Ok(_) if !game.is_empty() && !Path::new(&game).is_file() => check_json(false, &format!("{game} is not a file."), &[]),
        Ok(_) if !game.is_empty() => {
            let named = Path::new(&game).file_name().is_some_and(|n| n.eq_ignore_ascii_case("game_scarlett_master.exe"));
            let text = if named {
                "game_scarlett_master.exe picked."
            } else {
                "Picked, but it is not game_scarlett_master.exe: VI:MP is made for that one (1.0.2.1)."
            };
            check_json(true, text, &[("path", jstr(&game)), ("auto", "false".into()), ("warn", (!named).to_string())])
        }
        Ok(rt) => match rt.known_game().or_else(|| std::env::var_os("VIMP_GAME").map(PathBuf::from).filter(|p| p.is_file())) {
            Some(p) => check_json(
                true,
                &format!("Found by itself: {}", p.display()),
                &[("path", jstr(&p.display().to_string())), ("auto", "true".into())],
            ),
            None => check_json(false, &format!("{} does not say where the game is: pick game_scarlett_master.exe.", rt.build_name()), &[]),
        },
    };

    let client_json = match &layer {
        Err(_) => check_json(false, first, &[]),
        Ok(rt) => {
            let st = crate::client_state(ctx, rt);
            let names = st.iter().map(|(n, _, _)| *n).collect::<Vec<_>>().join(", ");
            let broken: Vec<String> = st.iter().filter(|(_, _, fix)| !fix).map(|(n, w, _)| format!("{n}: {w}")).collect();
            if !broken.is_empty() {
                check_json(false, &format!("{}. Unzip VI:MP again and keep its files together.", broken.join("; ")), &[])
            } else if st.iter().all(|(_, w, _)| *w == "ready") {
                check_json(true, &format!("{names}: already in {}.", rt.mods.display()), &[])
            } else {
                check_json(true, &format!("{names}: VI:MP puts them in {} when you connect.", rt.mods.display()), &[])
            }
        }
    };

    let clean = clean_name(&name);
    let name_json = if clean.is_empty() {
        check_json(false, "Type a name: up to 24 letters and numbers.", &[])
    } else if clean != name {
        check_json(true, &format!("Saved as {clean}: no = [ ] ; # or quotes, up to 24."), &[("value", jstr(&clean))])
    } else {
        check_json(true, &format!("The others see {clean} over your head and in the player list."), &[("value", jstr(&clean))])
    };

    let seq = field(msg, "seq").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    format!("{{\"seq\":{seq},\"layer\":{layer_json},\"game\":{game_json},\"client\":{client_json},\"name\":{name_json}}}")
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
}

/// Game layers already on this PC, for the quick setup to offer: folders named like one (larp, VODKA, minixs, VIctory,
/// VIctory Bogdy, Raptor, Darner) at the top of each local disk and in its Games folder, and on the desktop, in Downloads and
/// in Documents (plus VIctory Bogdy's launcher folder). Local disks only: a network drive that is gone would hang the look.
fn find_layers() -> Vec<crate::runtime::Runtime> {
    const DRIVE_FIXED: u32 = 3;
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for (i, letter) in (b'A'..=b'Z').enumerate() {
        let root = format!("{}:\\", letter as char);
        let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        if mask & (1 << i) != 0 && unsafe { GetDriveTypeW(wide.as_ptr()) } == DRIVE_FIXED {
            let root = PathBuf::from(root);
            dirs.extend([root.clone(), root.join("Games"), root.join("Juegos")]);
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        dirs.extend(["Desktop", "Downloads", "Documents", "Games"].map(|d| home.join(d)));
    }
    // Asked for by name first, then the places a build installs itself, then the named folders.
    let mut known: Vec<PathBuf> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        let vb = local.join("VIctoryBogdy");
        if let Ok(entries) = std::fs::read_dir(vb.join("versions")) {
            known.extend(entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
        known.insert(0, vb);
    }
    if let Some(home) = crate::runtime::Runtime::suspect_home() {
        known.extend(crate::runtime::Runtime::suspect_versions(&home));
    }
    // LarpCity / CNF builds that AmericasLauncher installed under %LOCALAPPDATA%.
    known.extend(crate::runtime::americas_launcher_layers());
    let first = std::env::var_os("VIMP_LARP").map(PathBuf::from);
    crate::runtime::scan(first.as_deref(), &known, &dirs)
}

// ---- messages from the page ---------------------------------------------------------------------

/// One field of a flat JSON object from the page: a string (unescaped), or a bare value (true, 12...).
fn field(json: &str, key: &str) -> Option<String> {
    let k = format!("\"{key}\"");
    // The key, not the same word as a value ({"runtime":"larp","larp":"C:\\L"}): the first one a colon follows.
    let rest = json.match_indices(&k).find_map(|(at, _)| json[at + k.len()..].trim_start().strip_prefix(':'))?.trim_start();
    if let Some(s) = rest.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some(out),
                '\\' => match chars.next()? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'u' => {
                        let hex: String = chars.by_ref().take(4).collect();
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('?'));
                    }
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
        None
    } else {
        Some(rest.split(|c| c == ',' || c == '}').next()?.trim().to_string())
    }
}

enum UserEvent {
    Eval(String),
    Win(String),
}

/// The vimp-server this window started.
struct Hosted {
    child: Child,
    name: String,
    addr: String,
    log: PathBuf,
    started: Instant,
    /// How it ended, once it has.
    exit: Option<String>,
}

struct Host {
    proxy: EventLoopProxy<UserEvent>,
    refresh: Sender<()>,
    hosted: Mutex<Option<Hosted>>,
    /// The microphone, while Settings tests it.
    mic: Mutex<Option<crate::audio::MicTest>>,
    /// The page's `update` (JSON), sent again when the page (re)loads.
    update: Mutex<String>,
    /// The newer release the last check found.
    release: Mutex<Option<Release>>,
    updating: AtomicBool,
    /// GitHub's releases that can be picked (Settings > Updates > Version to play), and when they came.
    versions: Mutex<Option<(Instant, Vec<Release>)>>,
    /// The masterlist, as last fetched (Servers > Public).
    public: Mutex<masterlist::Public>,
    public_busy: AtomicBool,
    /// The page shows Servers > Public: only then is the masterlist fetched and its servers asked.
    public_open: AtomicBool,
    /// Refresh was pressed: the next round asks every server's info.json again (region, icon, banner).
    refresh_forced: AtomicBool,
    /// Read handles on client files beside vimp.exe (see client_digest::hold_client_files).
    client_hold: Mutex<Option<crate::client_digest::ClientHold>>,
    /// resources.vimp.app's catalog, as last fetched (the Resources tab).
    hub: Mutex<HubCatalog>,
    /// A resource is being installed or taken away: one at a time.
    hub_busy: AtomicBool,
    /// VI:MP's news (the News tab).
    news: Mutex<NewsFeed>,
    /// A server from a vimp:// link, until the page says it has it (`link_seen`).
    link: Mutex<Option<String>>,
    /// The game this window started, while it runs (Discord's presence, discord.rs).
    playing: Mutex<Option<Playing>>,
    /// How far the game Connect started is (STAGE_*), for the page: it tells the player, and Connect waits.
    stage: AtomicU8,
    /// Counts the games started: a newer one takes the page's session line from the watch of an older one.
    session_gen: AtomicU64,
    /// The page's session as last sent (`window.vimp.session`), again when the page loads anew.
    session: Mutex<String>,
}

/// No game of ours, or one we stopped following.
/// What `vimp play` left: whether it ended well, and what it said on stderr (or why it was stopped).
struct PlayOut {
    success: bool,
    stderr: String,
}

/// How long `vimp play` may say nothing before the launcher stops it (its data copy says something every 2 s).
const PLAY_STALL: Duration = Duration::from_secs(240);

const STAGE_NONE: u8 = 0;
/// Connect was pressed: resources, the client, `vimp play`.
const STAGE_LAUNCHING: u8 = 1;
/// `vimp play` returned and the game's process is not seen yet.
const STAGE_STARTING: u8 = 2;
/// The game's process runs (the guard holds the client for it): the page says "in game".
const STAGE_INGAME: u8 = 3;

/// How long to wait for the game's process to first hold the client.
const START_GRACE: Duration = Duration::from_secs(120);

/// What the watch of a started game does next, from what it sees. `running`: the game's process holds the
/// client now. `held`: it was seen doing so (only then does "nothing holds it" mean the game closed).
#[derive(Debug, PartialEq, Clone, Copy)]
enum Watch {
    Stay,
    To(u8),
    Closed,
}

fn watch_step(stage: u8, elapsed: Duration, running: bool, held: bool) -> Watch {
    if !running && (held || elapsed > START_GRACE) {
        return Watch::Closed;
    }
    // The .exe is open: that is enough to stop saying "starting" (the server's player list is not waited for).
    if stage == STAGE_STARTING && running {
        return Watch::To(STAGE_INGAME);
    }
    Watch::Stay
}

/// The played server as it last answered, for the presence: when, its address, players and room, its name.
type Asked = (Instant, String, Option<(u32, u32)>, Option<String>);

/// A game the window started: on which server, and since when.
#[derive(Clone)]
struct Playing {
    mailbox: Option<discord::Mailbox>,
    addr: String,
    /// The server's name as the list showed it.
    name: Option<String>,
    /// Unix seconds.
    since: u64,
    started: Instant,
}

// Drop the closed game's activity immediately, even during START_GRACE. Check the generation
// while holding the same lock used to install a new session's mailbox.
fn finish_playing(playing: &Mutex<Option<Playing>>, generation: &AtomicU64, observed: u64) -> bool {
    let mut current = playing.lock().unwrap_or_else(|e| e.into_inner());
    if generation.load(Ordering::SeqCst) != observed {
        return false;
    }
    *current = None;
    true
}

/// What the window knows of VI:MP's news (news.rs): the last list it got, and how the last try went.
#[derive(Default)]
struct NewsFeed {
    list: Vec<news::Item>,
    /// When the last try ended (None: not tried yet).
    at: Option<Instant>,
    /// Why the last try failed (the list above is then the one before, if any).
    error: Option<String>,
}

/// What the window knows of the hub's catalog: the last list it got, and how the last try went.
#[derive(Default)]
struct HubCatalog {
    list: Vec<hub::Entry>,
    /// When the last try ended (None: not tried yet).
    at: Option<Instant>,
    /// Why the last try failed (the list above is then the one before, if any).
    error: Option<String>,
}

impl Host {
    fn release_client_hold(&self) {
        *self.client_hold.lock().unwrap() = None;
    }

    fn acquire_client_hold(&self) {
        let mut g = self.client_hold.lock().unwrap();
        if g.is_none() {
            *g = Some(crate::client_digest::hold_client_files(&exe_dir()));
        }
    }

    fn eval(&self, js: String) {
        let _ = self.proxy.send_event(UserEvent::Eval(js));
    }

    fn notice(&self, kind: &str, text: &str) {
        diag::log(&format!("notice ({kind}): {text}"));
        self.eval(format!("window.vimp.notice&&window.vimp.notice({{kind:{},text:{}}})", jstr(kind), jstr(text)));
    }

    /// A notice the page words itself: `key` in launcher/locales with `vars` filled in, `text` (English) when the
    /// page does not know the key.
    fn notice_key(&self, kind: &str, key: &str, vars: &[(&str, &str)], text: &str) {
        diag::log(&format!("notice ({kind}, {key}): {text}"));
        let vars = vars.iter().map(|(k, v)| format!("{}:{}", jstr(k), jstr(v))).collect::<Vec<_>>().join(",");
        self.eval(format!(
            "window.vimp.notice&&window.vimp.notice({{kind:{},key:{},vars:{{{vars}}},text:{}}})",
            jstr(kind),
            jstr(key),
            jstr(text)
        ));
    }

    /// Downloads the server's resources into the cache (rescache) before the game starts, with the progress in the
    /// join panel (0.08 to 0.84). A server that does not list its files, or a download that fails, is no stop: the
    /// game gets what is missing from the server, as before.
    fn prefetch(&self, addr: &str, password: Option<&str>, log: &mut Vec<String>) {
        let Some(a) = resolve(addr) else { return };
        self.join_progress("Checking resources", "Asking the server which resources it runs…", 0.08, log);
        let dir = rescache::dir();
        let mut last = Instant::now() - Duration::from_secs(1);
        let mut shown = String::new();
        let r = rescache::fetch(&a, password, &dir, |done, total, file| {
            // An empty file marks the end of the pass, not that every file was available.
            if file.is_empty() {
                return;
            }
            if file != shown {
                shown = file.to_string();
                log.push(format!("Downloading {file}"));
                if log.len() > 40 {
                    log.drain(..log.len() - 40);
                }
            }
            // At most ten updates a second: a page eval per file of a big server would be too many.
            if last.elapsed() < Duration::from_millis(100) {
                return;
            }
            last = Instant::now();
            let part = if total == 0 { 1.0 } else { done as f64 / total as f64 };
            let sub = format!("{file} · {:.1} of {:.1} MB", done as f64 / 1048576.0, total as f64 / 1048576.0);
            self.join_progress("Downloading resources", &sub, 0.10 + 0.74 * part, log);
        });
        let step = match r {
            Ok(d) if d.unsupported => {
                log.push("The server sends its resources in game (an older server)".into());
                "Resources will load in game"
            }
            Ok(d) if d.changed > 0 => {
                log.push(format!(
                    "Downloaded {} files ({:.1} MB); the server's resources changed during download. The game will request the current files.",
                    d.fetched,
                    d.bytes as f64 / 1048576.0
                ));
                "Resources changed"
            }
            Ok(d) if d.fetched == 0 => {
                log.push(format!("Resources up to date ({} files in the cache)", d.files));
                "Resources ready"
            }
            Ok(d) => {
                log.push(format!("Downloaded {} resource files ({:.1} MB)", d.fetched, d.bytes as f64 / 1048576.0));
                "Resources ready"
            }
            Err(e) => {
                log.push(format!("Resources: {e}; the game downloads them instead"));
                "Resources will load in game"
            }
        };
        self.join_progress(step, "Starting the game…", 0.84, log);
    }

    fn join_progress(&self, step: &str, sub: &str, progress: f64, log: &[String]) {
        let lines: String = log.iter().map(|l| jstr(l).to_string()).collect::<Vec<_>>().join(",");
        let log_js = if lines.is_empty() { "[]".into() } else { format!("[{lines}]") };
        self.eval(format!(
            "window.vimp.join&&window.vimp.join({{active:true,step:{},sub:{},progress:{progress:.3},log:{log_js}}})",
            jstr(step),
            jstr(sub),
        ));
    }

    fn on_message(self: &Arc<Self>, msg: &str) {
        let cmd = field(msg, "cmd").unwrap_or_default();
        match cmd.as_str() {
            "ready" => {
                let _ = self.refresh.send(());
                let s = self.session.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if !s.is_empty() {
                    self.eval(format!("window.vimp.session&&window.vimp.session({s})"));
                }
                let u = self.update.lock().unwrap().clone();
                if !u.is_empty() {
                    self.eval(format!("window.vimp.update&&window.vimp.update({u})"));
                }
            }
            "update_check" => {
                let me = self.clone();
                std::thread::spawn(move || me.check_update(true));
            }
            "update_install" => {
                let me = self.clone();
                std::thread::spawn(move || me.install_update());
            }
            "update_resume" => {
                let me = self.clone();
                std::thread::spawn(move || me.resume_updates());
            }
            "update_restart" => {
                let me = self.clone();
                std::thread::spawn(move || me.restart());
            }
            "versions" => {
                let me = self.clone();
                let force = field(msg, "force").as_deref() == Some("true");
                std::thread::spawn(move || me.send_versions(force));
            }
            "version_use" => {
                let Some(to) = field(msg, "to") else { return };
                let me = self.clone();
                std::thread::spawn(move || me.switch_version(&to));
            }
            "play" | "direct" => {
                let Some(addr) = field(msg, if cmd == "play" { "id" } else { "addr" }) else { return };
                let addr = addr.trim().to_string();
                if resolve(&addr).is_none() {
                    return self.notice("bad", &format!("{addr} is not an address (IP or name, and :port)"));
                }
                // One game at a time until it is in (or gone): a second Connect while it starts is not a second game.
                let free = |s| s != STAGE_LAUNCHING && s != STAGE_STARTING;
                if self.stage.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |s| free(s).then_some(STAGE_LAUNCHING)).is_err() {
                    return self.notice("info", "The game is starting already: it takes a minute or two.");
                }
                let addr = if addr.contains(':') { addr } else { format!("{addr}:{DEFAULT_PORT}") };
                let label = field(msg, "serverName").filter(|s| !s.is_empty());
                let language = field(msg, "launcherLanguage").and_then(|s| crate::locales::check(&s).ok());
                self.play(addr, field(msg, "password").filter(|p| !p.is_empty()), label, language);
            }
            "fav" => {
                let (Some(id), on) = (field(msg, "id"), field(msg, "on").as_deref() == Some("true")) else { return };
                let mut ctx = Ctx::load();
                if on {
                    let name: String = field(msg, "name").unwrap_or_else(|| id.clone()).chars().filter(|c| *c != '=' && *c != '[' && *c != ']').collect();
                    ctx.cfg.set("servers", name.trim(), &id);
                } else {
                    for (k, _) in ctx.cfg.pairs("servers").into_iter().filter(|(_, v)| v == &id) {
                        ctx.cfg.remove("servers", &k);
                    }
                }
                if let Err(e) = ctx.save() {
                    self.notice("bad", &e);
                }
                let _ = self.refresh.send(());
            }
            "manual" => {
                let mut ctx = Ctx::load();
                if field(msg, "on").as_deref() == Some("false") {
                    let Some(addr) = field(msg, "addr") else { return };
                    if ctx.cfg.remove(MANUAL, &addr) {
                        self.notice("info", &format!("{addr} removed from the list."));
                    }
                } else {
                    let addr = match manual_addr(&field(msg, "host").unwrap_or_default(), &field(msg, "port").unwrap_or_default()) {
                        Ok(a) => a,
                        Err(e) => return self.notice("bad", &e),
                    };
                    if resolve(&addr).is_none() {
                        return self.notice("bad", &format!("Cannot find {addr}: check the name, or use the IP."));
                    }
                    let name: String =
                        field(msg, "name").unwrap_or_default().chars().filter(|c| !"=[]\r\n".contains(*c)).collect::<String>().trim().to_string();
                    ctx.cfg.set(MANUAL, &addr, &name);
                    self.notice("ok", &format!("{addr} added. It stays in the list until you remove it."));
                }
                if let Err(e) = ctx.save() {
                    self.notice("bad", &e);
                }
                let _ = self.refresh.send(());
            }
            "open" => {
                let Some(url) = field(msg, "link").as_deref().and_then(link_url) else { return };
                if !open_url(url) {
                    self.notice("bad", &format!("Could not open {url}"));
                }
            }
            "diag" => {
                let me = self.clone();
                std::thread::spawn(move || me.save_diagnostics());
            }
            "logs_open" => {
                if !show_in_explorer(&diag::dir(), false) {
                    self.notice("bad", &format!("Could not open {}", diag::dir().display()));
                }
            }
            "copy" => {
                if let Some(t) = field(msg, "text") {
                    if clipboard(&t) {
                        self.notice("ok", &format!("{t} copied"));
                    }
                }
            }
            // The invite link of a server (vimp.app/join/<addr>, the page Discord's Join button opens too): only for an
            // address someone else can reach, the same rule as Discord's (discord::join_url).
            "copy_invite" => {
                if let Some(addr) = field(msg, "addr") {
                    match crate::discord::join_url(&addr) {
                        Some(url) => {
                            if clipboard(&url) {
                                self.notice_key("ok", "toast.invite", &[("link", &url)], &format!("Invite link copied: {url}"));
                            }
                        }
                        None => self.notice_key(
                            "info",
                            "toast.invite.local",
                            &[],
                            "This address only works on your own PC or network, so it has no invite link.",
                        ),
                    }
                }
            }
            "host_save" => {
                let ctx = Ctx::load();
                let (cfg, bad) = host_cfg_from(msg, host_cfg(&ctx));
                if !bad.is_empty() {
                    return self.notice("bad", &format!("Not saved. {}.", bad.join(". ")));
                }
                let path = host_cfg_path();
                let wrote = path
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|_| std::fs::write(&path, cfg.to_cfg()))
                    .map_err(|e| format!("cannot write {}: {e}", path.display()));
                if let Err(e) = wrote {
                    return self.notice("bad", &e);
                }
                if field(msg, "start").as_deref() == Some("true") {
                    let me = self.clone();
                    std::thread::spawn(move || {
                        match me.host_start(&cfg, &path) {
                            Ok(t) => me.notice("ok", &t),
                            Err(e) => me.notice("bad", &e),
                        }
                        let _ = me.refresh.send(());
                    });
                } else {
                    self.notice("ok", &format!("Saved to {}.", path.display()));
                    let _ = self.refresh.send(());
                }
            }
            "audio_devices" => {
                let me = self.clone();
                std::thread::spawn(move || {
                    let list = |input: bool| {
                        crate::audio::devices(input)
                            .iter()
                            .map(|d| format!("{{\"id\":{},\"name\":{},\"default\":{}}}", jstr(&d.id), jstr(&d.name), d.default))
                            .collect::<Vec<_>>()
                            .join(",")
                    };
                    me.eval(format!("window.vimp.audio&&window.vimp.audio({{inputs:[{}],outputs:[{}]}})", list(true), list(false)));
                });
            }
            "mic_test" => {
                // A new one replaces the old one (another device, hearing yourself on or off).
                let mut mic = self.mic.lock().unwrap();
                *mic = None;
                if field(msg, "on").as_deref() != Some("true") {
                    return;
                }
                let me = self.clone();
                if game_ini(&Ctx::load()).and_then(|p| Ini::load(&p).get("vimp", "voice_mode")).as_deref() == Some("listen") {
                    me.eval("window.vimp.level&&window.vimp.level(-1)".to_string());
                    return;
                }
                let last = Mutex::new((Instant::now(), 0f32));
                let level = Box::new(move |rms: f32| {
                    // 25 times a second, the loudest of what came since.
                    let mut l = last.lock().unwrap();
                    l.1 = l.1.max(rms);
                    if l.0.elapsed() >= Duration::from_millis(40) || rms == 0.0 {
                        me.eval(format!("window.vimp.level&&window.vimp.level({:.3})", crate::audio::meter(l.1)));
                        *l = (Instant::now(), 0.0);
                    }
                });
                let gain = field(msg, "gain").and_then(|g| g.parse::<f32>().ok()).filter(|g| (0.0..=4.0).contains(g)).unwrap_or(1.0);
                match crate::audio::MicTest::start(
                    &field(msg, "input").unwrap_or_default(),
                    &field(msg, "output").unwrap_or_default(),
                    field(msg, "monitor").as_deref() == Some("true"),
                    gain,
                    level,
                ) {
                    Ok(t) => *mic = Some(t),
                    Err(e) => {
                        drop(mic);
                        self.notice("bad", &e);
                        self.eval("window.vimp.level&&window.vimp.level(-1)".into());
                    }
                }
            }
            "sound_test" => {
                let me = self.clone();
                let out = field(msg, "output").unwrap_or_default();
                std::thread::spawn(move || {
                    if let Err(e) = crate::audio::play_test(&out) {
                        me.notice("bad", &e);
                    }
                });
            }
            "host_stop" => {
                if self.stop_hosted() {
                    self.notice("info", "The server stopped.");
                }
                let _ = self.refresh.send(());
            }
            "settings" => {
                let mut ctx = Ctx::load();
                let channel_was = update::channel(ctx.get("update_channel"));
                let mut bad = Vec::new();
                for k in SETTINGS {
                    let Some(v) = field(msg, k) else { continue };
                    match check_setting(k, &v) {
                        Ok(Some(v)) => ctx.cfg.set("vimp", k, &v),
                        Ok(None) => {
                            ctx.cfg.remove("vimp", k);
                        }
                        Err(e) => bad.push(e),
                    }
                }
                for k in OLD_SETTINGS {
                    ctx.cfg.remove("vimp", k);
                }
                if let Some(n) = ctx.get("name") {
                    ctx.cfg.set("profiles", &n, "");
                }
                // The in-game settings go to the client's vimp.ini, where a running game reads them.
                let mut game_saved = Ok(());
                if let Some(path) = game_ini(&ctx) {
                    let mut ini = Ini::load(&path);
                    let mut changed = false;
                    for (k, _) in GAME_SETTINGS {
                        let Some(v) = field(msg, k) else { continue };
                        match check_game_setting(k, &v) {
                            // "": the client's own default, so the key goes.
                            Ok(v) if v.is_empty() => changed |= ini.remove("vimp", k),
                            Ok(v) if ini.get("vimp", k).unwrap_or_default() != v => {
                                ini.set("vimp", k, &v);
                                changed = true;
                            }
                            Ok(_) => {}
                            Err(e) => bad.push(e),
                        }
                    }
                    if changed {
                        game_saved = ini.save(&path).map_err(|e| format!("cannot write {}: {e}", path.display()));
                    }
                }
                if let Err(e) = game_saved {
                    bad.push(e);
                }
                // The quick setup's Save: done, unless something in it did not pass.
                let setup = field(msg, "setup").as_deref() == Some("done");
                if setup && bad.is_empty() {
                    ctx.cfg.set("vimp", "setup", "done");
                }
                match ctx.save() {
                    Err(e) => self.notice("bad", &e),
                    Ok(()) if bad.is_empty() && setup => self.notice("ok", "All set. Pick a server and press Connect."),
                    Ok(()) if bad.is_empty() => self.notice("ok", "Settings saved."),
                    Ok(()) => self.notice("bad", &format!("Saved the rest. {}", bad.join(". "))),
                }
                // Another channel: look again there (stable and beta can have different latest releases).
                if update::channel(Ctx::load().get("update_channel")) != channel_was {
                    let me = self.clone();
                    std::thread::spawn(move || me.check_update(true));
                }
                let _ = self.refresh.send(());
            }
            "profile" => {
                let Some(name) = field(msg, "name").map(|n| clean_name(&n)).filter(|n| !n.is_empty()) else { return };
                let mut ctx = Ctx::load();
                if field(msg, "remove").as_deref() == Some("true") {
                    ctx.cfg.remove("profiles", &name);
                } else {
                    ctx.cfg.set("profiles", &name, "");
                    ctx.cfg.set("vimp", "name", &name);
                }
                if let Err(e) = ctx.save() {
                    self.notice("bad", &e);
                }
                let _ = self.refresh.send(());
            }
            // The quick setup: check what it has so far (off this thread: it reads the layer's program and the
            // client's files), look for layers on this PC, or leave it for good (Skip).
            "setup_check" => {
                let (me, msg) = (self.clone(), msg.to_string());
                std::thread::spawn(move || {
                    let json = setup_check_json(&Ctx::load(), &msg);
                    me.eval(format!("window.vimp.setupCheck&&window.vimp.setupCheck({json})"));
                });
            }
            "setup_scan" => {
                let me = self.clone();
                std::thread::spawn(move || {
                    let list: Vec<String> = find_layers()
                        .iter()
                        .map(|rt| {
                            format!(
                                "{{\"family\":{},\"build\":{},\"label\":{},\"root\":{},\"exe\":{}}}",
                                jstr(rt.family.word()),
                                jstr(&rt.build_name()),
                                jstr(&rt.label()),
                                jstr(&rt.root.display().to_string()),
                                jstr(&rt.exe.display().to_string())
                            )
                        })
                        .collect();
                    me.eval(format!("window.vimp.setupFound&&window.vimp.setupFound([{}])", list.join(",")));
                });
            }
            "setup_done" => {
                let mut ctx = Ctx::load();
                ctx.cfg.set("vimp", "setup", "done");
                if let Err(e) = ctx.save() {
                    self.notice("bad", &e);
                }
                let _ = self.refresh.send(());
            }
            "browse" => {
                let what = field(msg, "what").unwrap_or_default();
                // The quick setup says which build it is looking for: only that program in the list.
                let (filter, title) = match field(msg, "runtime").as_deref() {
                    Some("larp") => (
                        "larp or a fork (larp.exe, vodka.exe, minixs.exe...)\0*.exe\0\0",
                        "Pick larp.exe (in larp's bin folder) or your fork's program (vodka.exe, minixs.exe...)",
                    ),
                    Some("victory") => ("VIctory or a fork (victory.exe)\0victory.exe\0\0", "Pick victory.exe (VIctory, or a fork such as Raptor)"),
                    Some("suspect") => ("VIctory Suspect (victory-suspect.exe)\0victory-suspect.exe\0\0", "Pick victory-suspect.exe (VIctory Suspect)"),
                    Some("bogdy") => ("VIctory Bogdy (victory-amd.exe, bogdy.exe)\0victory-amd.exe;bogdy.exe\0All programs\0*.exe\0\0", "Pick victory-amd.exe (VIctory Bogdy)"),
                    Some("darner") => ("Darner (darner.exe)\0darner.exe\0\0", "Pick darner.exe (in Darner's bin folder)"),
                    _ => (
                        "Game layer (larp and its forks, VIctory, VIctory Bogdy, VIctory Suspect, Darner)\0*.exe\0\0",
                        "Pick the game layer's program: larp.exe or a fork's (vodka.exe, minixs.exe...), victory.exe, victory-amd.exe, victory-suspect.exe or darner.exe",
                    ),
                };
                let picked = match what.as_str() {
                    "larp" => pick_file(filter, title)
                    .map(|p| crate::runtime::detect(&p, None).map(|(_, root, _)| root).unwrap_or_else(|_| p.parent().map(std::path::Path::to_path_buf).unwrap_or_default())),
                    "game" => pick_file("GTA VI\0game_scarlett_master.exe\0Programs\0*.exe\0\0", "Pick game_scarlett_master.exe"),
                    "resources" => pick_folder("Pick the resources folder (the one with a folder per resource)"),
                    _ => None,
                };
                if let Some(p) = picked {
                    self.eval(format!("window.vimp.picked&&window.vimp.picked({{what:{},path:{}}})", jstr(&what), jstr(&p.display().to_string())));
                }
            }
            // { on }: the page opened (or left) Servers > Public.
            "hub" => {
                let force = field(msg, "force").as_deref() == Some("true");
                let me = self.clone();
                std::thread::spawn(move || me.hub_list(force));
            }
            // { name }: a resource's window opened in the Resources tab: its README and screenshots, from the hub.
            "hub_info" => {
                let Some(name) = field(msg, "name").filter(|n| hub::valid_name(n)) else { return };
                let me = self.clone();
                std::thread::spawn(move || me.hub_info(&name));
            }
            // { force }: the page opened, opened the News tab, or asks again (Refresh).
            "news" => {
                let force = field(msg, "force").as_deref() == Some("true");
                let me = self.clone();
                std::thread::spawn(move || me.news_list(force));
            }
            // { id }: an item's "Read more". Its link is the one read from the feed, checked there (news::safe_link).
            "news_open" => {
                let Some(id) = field(msg, "id").filter(|i| news::valid_id(i)) else { return };
                let link = self.news.lock().unwrap().list.iter().find(|i| i.id == id).and_then(|i| i.link.clone());
                if let Some(url) = link {
                    if !open_url(&url) {
                        self.notice("bad", &format!("Could not open {url}"));
                    }
                }
            }
            "hub_install" | "hub_remove" => {
                let Some(name) = field(msg, "name").filter(|n| hub::valid_name(n)) else { return };
                if self.hub_busy.swap(true, Ordering::SeqCst) {
                    return self.notice("info", "One resource at a time: wait for the one in progress.");
                }
                let me = self.clone();
                let install = cmd == "hub_install";
                std::thread::spawn(move || {
                    let done = if install { me.hub_install(&name) } else { me.hub_remove(&name) };
                    me.hub_busy.store(false, Ordering::SeqCst);
                    match done {
                        Ok(t) => me.notice("ok", &t),
                        Err(e) => me.notice("bad", &e),
                    }
                    me.hub_job(&name, "", false);
                    me.send_hub();
                    let _ = me.refresh.send(());
                });
            }
            "discord_link" => {
                static BUSY: AtomicBool = AtomicBool::new(false);
                if BUSY.swap(true, Ordering::SeqCst) {
                    return self.notice("info", "Finish linking in the browser first.");
                }
                let me = self.clone();
                std::thread::spawn(move || {
                    match crate::gamelink::link(&hub_base(), open_url) {
                        Ok(name) if name.is_empty() => me.notice("ok", "Linked to Discord."),
                        Ok(name) => me.notice("ok", &format!("Linked to Discord as {name}.")),
                        Err(e) => me.notice("bad", &e),
                    }
                    BUSY.store(false, Ordering::SeqCst);
                    let _ = me.refresh.send(());
                });
            }
            "discord_unlink" => {
                let me = self.clone();
                std::thread::spawn(move || {
                    crate::gamelink::unlink(&hub_base());
                    me.notice("ok", "This PC is no longer linked to Discord.");
                    let _ = me.refresh.send(());
                });
            }
            "hub_open" => {
                let name = field(msg, "name");
                if name.as_deref().is_some_and(|n| !hub::valid_name(n)) {
                    return;
                }
                let Some(url) = hub::page_url(&hub_base(), name.as_deref()) else { return };
                if !open_url(&url) {
                    self.notice("bad", &format!("Could not open {url}"));
                }
            }
            "link_seen" => {
                *self.link.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            "public" => {
                let on = field(msg, "on").as_deref() == Some("true");
                if self.public_open.swap(on, Ordering::SeqCst) != on {
                    if on {
                        self.fetch_public(true);
                    }
                    let _ = self.refresh.send(());
                }
            }
            // The page looks at a server that has a banner the launcher does not have yet: ask for it, then redraw.
            "banner" => {
                let Some(a) = field(msg, "addr").and_then(|a| a.parse::<SocketAddr>().ok()) else { return };
                let me = self.clone();
                std::thread::spawn(move || {
                    let version = server_infos(&[a], false).get(&a).map(|i| i.banner_version.clone()).unwrap_or_default();
                    fetch_picture(Pic::Banner, &a, &version);
                    if picture_url(Pic::Banner, &a).is_some() {
                        let _ = me.refresh.send(());
                    }
                });
            }
            "refresh" => {
                self.refresh_forced.store(true, Ordering::SeqCst);
                self.fetch_public(true);
                let _ = self.refresh.send(());
            }
            // Removes every server added by hand (Servers > Added > Remove all).
            "manual_clear" => {
                let mut ctx = Ctx::load();
                let n = ctx.cfg.clear(MANUAL);
                match ctx.save() {
                    Err(e) => self.notice("bad", &e),
                    Ok(()) if n > 0 => self.notice("ok", &format!("Removed {n} server{} you added.", if n == 1 { "" } else { "s" })),
                    Ok(()) => {}
                }
                let _ = self.refresh.send(());
            }
            // { addr }: takes one server out of Recent; { all: true }: all of them.
            "recent_remove" => {
                let mut ctx = Ctx::load();
                let n = if field(msg, "all").as_deref() == Some("true") {
                    ctx.cfg.clear(RECENT)
                } else {
                    field(msg, "addr").map_or(0, |a| ctx.cfg.remove(RECENT, &a) as usize)
                };
                match ctx.save() {
                    Err(e) => self.notice("bad", &e),
                    Ok(()) if n > 0 => self.notice("info", if n == 1 { "Taken out of Recent." } else { "Recent is empty." }),
                    Ok(()) => {}
                }
                let _ = self.refresh.send(());
            }
            "win" => {
                if let Some(w) = field(msg, "what") {
                    let _ = self.proxy.send_event(UserEvent::Win(w));
                }
            }
            _ => {}
        }
    }

    // ---- VI:MP's news (the News tab) ----

    /// Fetches the news when `force` or when the last list is 15 minutes old, then sends the page what it shows.
    /// `news = off` in config.ini: nothing is asked, and the page hides the tab.
    fn news_list(&self, force: bool) {
        let ctx = Ctx::load();
        if ctx.get("news").as_deref() == Some("off") {
            self.eval("window.vimp.news&&window.vimp.news({\"off\":true,\"tried\":false,\"error\":null,\"items\":[]})".into());
            return;
        }
        let due = match self.news.lock().unwrap().at {
            None => true,
            Some(at) => force || at.elapsed() >= Duration::from_secs(900),
        };
        if due {
            let got = news::fetch(&news::url(ctx.get("news_url")));
            let mut c = self.news.lock().unwrap();
            c.at = Some(Instant::now());
            match got {
                Ok(list) => {
                    c.list = list;
                    c.error = None;
                }
                Err(e) => c.error = Some(e),
            }
        }
        let c = self.news.lock().unwrap();
        let json = format!(
            "{{\"off\":false,\"tried\":{},\"error\":{},\"items\":{}}}",
            c.at.is_some(),
            c.error.as_deref().map(jstr).unwrap_or_else(|| "null".into()),
            news::json(&c.list, jstr),
        );
        drop(c);
        self.eval(format!("window.vimp.news&&window.vimp.news({json})"));
    }

    // ---- resources.vimp.app (the Resources tab) ----

    /// Fetches the catalog when `force` (Refresh, opening the tab) or when the last list is 5 minutes old,
    /// then sends the page what it shows.
    fn hub_list(&self, force: bool) {
        let due = match self.hub.lock().unwrap().at {
            None => true,
            Some(at) => force || at.elapsed() >= Duration::from_secs(300),
        };
        if due {
            let got = hub::fetch(&hub_base());
            let mut c = self.hub.lock().unwrap();
            c.at = Some(Instant::now());
            match got {
                Ok(list) => {
                    c.list = list;
                    c.error = None;
                }
                Err(e) => c.error = Some(e),
            }
        }
        self.send_hub();
    }

    /// window.vimp.hubInfo({ name, error, readme, cover, screenshots, homepage }): one resource's page on the hub.
    /// Pictures are paths on the hub (hub::picture_path), shown from `base`.
    fn hub_info(&self, name: &str) {
        let json = match hub::fetch_info(&hub_base(), name) {
            Ok(i) => format!(
                "{{\"name\":{},\"error\":null,\"readme\":{},\"cover\":{},\"screenshots\":[{}],\"homepage\":{}}}",
                jstr(name),
                jstr(&i.readme),
                jstr(&i.cover),
                i.screenshots.iter().map(|s| jstr(s)).collect::<Vec<_>>().join(","),
                jstr(&i.homepage),
            ),
            Err(e) => format!("{{\"name\":{},\"error\":{}}}", jstr(name), jstr(&e)),
        };
        self.eval(format!("window.vimp.hubInfo&&window.vimp.hubInfo({json})"));
    }

    fn hub_job(&self, name: &str, text: &str, busy: bool) {
        self.eval(format!("window.vimp.hubJob&&window.vimp.hubJob({{name:{},text:{},busy:{busy}}})", jstr(name), jstr(text)));
    }

    /// window.vimp.hub({ base, tried, error, busy, current, resdir, personal, resources: [{ name, title, kind,
    /// personal, summary, official, downloads, tags, version, size, minVimp, dependencies, installed, own, ensured, cover }] })
    /// cover: the resource's main picture, a path on the hub (hub::picture_path), or "".
    /// installed: the version the hub put here (or null); own: a folder of that name that the hub did not put there.
    fn send_hub(&self) {
        let ctx = Ctx::load();
        let places = hub_places(&ctx);
        let cfg = host_cfg(&ctx);
        let present = hostcfg::available(&places.resources);
        let ours = [hub::installed(&places.resources), hub::installed(&places.personal)];
        let list = |v: &[String]| v.iter().map(|s| jstr(s)).collect::<Vec<_>>().join(",");
        let c = self.hub.lock().unwrap();
        let rows: Vec<String> = c
            .list
            .iter()
            .map(|e| {
                let mine = ours[e.personal() as usize].iter().find(|i| i.name == e.name);
                let here = places.dir_for(e).join(&e.name).exists() || (!e.personal() && present.contains(&e.name));
                format!(
                    "{{\"name\":{},\"title\":{},\"kind\":{},\"personal\":{},\"summary\":{},\"official\":{},\"downloads\":{},\"tags\":[{}],\
                     \"version\":{},\"size\":{},\"minVimp\":{},\"dependencies\":[{}],\"installed\":{},\"own\":{},\"ensured\":{},\"cover\":{}}}",
                    jstr(&e.name),
                    jstr(&e.title),
                    jstr(&e.kind),
                    e.personal(),
                    jstr(&e.summary),
                    e.official,
                    e.downloads,
                    list(&e.tags),
                    jstr(&e.version),
                    e.size,
                    jstr(&e.min_vimp),
                    list(&e.dependencies),
                    mine.map(|m| jstr(&m.version)).unwrap_or_else(|| "null".into()),
                    mine.is_none() && here,
                    cfg.ensure.contains(&e.name),
                    jstr(&e.cover),
                )
            })
            .collect();
        let json = format!(
            "{{\"base\":{},\"tried\":{},\"error\":{},\"busy\":{},\"current\":{},\"resdir\":{},\"personal\":{},\"resources\":[{}]}}",
            jstr(&hub_base()),
            c.at.is_some(),
            c.error.as_deref().map(jstr).unwrap_or_else(|| "null".into()),
            self.hub_busy.load(Ordering::SeqCst),
            jstr(&update::current()),
            jstr(&places.resources.display().to_string()),
            jstr(&places.personal.display().to_string()),
            rows.join(","),
        );
        drop(c);
        self.eval(format!("window.vimp.hub&&window.vimp.hub({json})"));
    }

    /// Installs (or updates) `name` and what it needs, then `ensure`s the server ones in server.cfg, what it
    /// needs first. A dependency already in the resources folder (the hub's or the user's own) stays as it is.
    fn hub_install(&self, name: &str) -> Result<String, String> {
        let base = hub_base();
        if self.hub.lock().unwrap().list.is_empty() {
            self.hub_list(true);
        }
        let catalog = self.hub.lock().unwrap().list.clone();
        let order = hub::with_dependencies(&catalog, name);
        let Some(target) = order.last().filter(|e| e.name == name).copied() else {
            return Err(format!("{name} is not in the hub's list: Refresh, then try again"));
        };
        let ctx = Ctx::load();
        let places = hub_places(&ctx);
        let present = hostcfg::available(&places.resources);
        let missing: Vec<&String> =
            target.dependencies.iter().filter(|d| !catalog.iter().any(|e| &e.name == *d) && !present.contains(d)).collect();
        let mut cfg = host_cfg(&ctx);
        let before = cfg.ensure.clone();
        let mut got = Vec::new();
        let mut kept = Vec::new();
        for e in &order {
            let at = places.dir_for(e).join(&e.name);
            let mine = hub::marker(&at);
            let skip = if e.name == name {
                mine.as_ref().is_some_and(|m| m.version == e.version)
            } else {
                mine.is_some() || at.exists() || present.contains(&e.name)
            };
            if !skip {
                self.hub_job(name, &format!("Installing {} {}…", e.title, e.version), true);
                let done = hub::install(&base, e, &places)?;
                got.push(format!("{} {}", e.name, e.version));
                if let Some(b) = done.backup {
                    kept.push(b.display().to_string());
                }
            }
            if !e.personal() && !cfg.ensure.contains(&e.name) {
                // Before `name` if it is already started: what it needs starts first.
                match cfg.ensure.iter().position(|x| x == name) {
                    Some(i) if e.name != name => cfg.ensure.insert(i, e.name.clone()),
                    _ => cfg.ensure.push(e.name.clone()),
                }
            }
        }
        if cfg.ensure != before {
            let path = host_cfg_path();
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| std::fs::write(&path, cfg.to_cfg()))
                .map_err(|e| format!("installed, but cannot write {}: {e}", path.display()))?;
        }
        let mut t = if got.is_empty() { format!("{} {} is already installed.", target.title, target.version) } else { format!("Installed {}.", got.join(", ")) };
        if target.personal() {
            t.push_str(" Only you see it: it is in your personal folder.");
        } else if cfg.ensure != before {
            t.push_str(" Added to your server's start list (Host server).");
            if self.hosted.lock().unwrap().is_some() {
                t.push_str(" Restart the server to start it.");
            }
        }
        if !kept.is_empty() {
            t.push_str(&format!(" The earlier version is kept in {}.", kept.join(", ")));
        }
        if !missing.is_empty() {
            t.push_str(&format!(" It also needs {}, which is not on the hub: add it yourself.", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
        }
        Ok(t)
    }

    /// Takes away a resource the hub installed (to the backups folder), and out of server.cfg's start list.
    fn hub_remove(&self, name: &str) -> Result<String, String> {
        let ctx = Ctx::load();
        let places = hub_places(&ctx);
        let server = places.resources.join(name);
        let personal = places.personal.join(name);
        let dir = if hub::marker(&server).is_some() { server.clone() } else { personal };
        let kept = hub::remove(&dir, &places)?;
        let mut cfg = host_cfg(&ctx);
        if dir == server && cfg.ensure.iter().any(|x| x == name) {
            cfg.ensure.retain(|x| x != name);
            let path = host_cfg_path();
            std::fs::write(&path, cfg.to_cfg()).map_err(|e| format!("taken away, but cannot write {}: {e}", path.display()))?;
        }
        Ok(format!("{name} taken away. It is kept in {}.", kept.display()))
    }

    /// The page's `update`: { status, current, latest, beta, page, notes, progress, error, mode, channel, pin, checkHealth }.
    /// beta: the release found is a pre-release. pin: the version picked to stay on (this one), or null.
    /// status: checking, current, available, pinned (a newer one is out, but this version was picked),
    /// downloading, installing, restarting, error, off (auto_update=off) or dev (a build from the repo, which
    /// does not update itself).
    fn set_update(&self, status: &str, extra: &[(&str, String)]) {
        let ctx = Ctx::load();
        let pin = crate::pinned(&ctx);
        let channel = update::channel(ctx.get("update_channel"));
        let health = crate::update_health::load(&ctx.cfg_path, channel);
        let mut f = vec![
            format!("\"status\":{}", jstr(status)),
            format!("\"current\":{}", jstr(&update::current())),
            format!("\"mode\":{}", jstr(update::mode(ctx.get("auto_update")))),
            format!("\"channel\":{}", jstr(channel)),
            format!("\"pin\":{}", pin.as_deref().map(jstr).unwrap_or_else(|| "null".into())),
            format!("\"checkHealth\":{{\"lastSuccessMs\":{},\"failedSinceMs\":{}}}", health.last_success_ms, health.failed_since_ms),
        ];
        if let Some(r) = self.release.lock().unwrap().as_ref() {
            f.push(format!("\"latest\":{},\"page\":{},\"beta\":{}", jstr(r.tag.trim_start_matches('v')), jstr(&r.page), r.prerelease));
            let notes: String = r.notes.chars().take(1200).collect();
            f.push(format!("\"notes\":{}", jstr(&notes)));
        }
        f.extend(extra.iter().map(|(k, v)| format!("{}:{v}", jstr(k))));
        let json = format!("{{{}}}", f.join(","));
        *self.update.lock().unwrap() = json.clone();
        self.eval(format!("window.vimp.update&&window.vimp.update({json})"));
    }

    /// Asks GitHub for the latest release. On opening (`manual` false) only when auto_update is not off, and
    /// with auto, installs it at once.
    fn check_update(self: &Arc<Self>, manual: bool) {
        if self.updating.load(Ordering::SeqCst) {
            return;
        }
        if update::dev_build(&exe_dir()) {
            self.set_update("dev", &[]);
            if manual {
                self.notice("info", "This vimp.exe was built from the repo, so it does not update itself. Releases do.");
            }
            return;
        }
        // First: a pin left from another version goes, and auto_update gets its mode back. Only here, where
        // nothing is being installed (`updating` is clear): once a pick is installed this process is the old
        // version, and the pin it would see is the new one's.
        let mut ctx = Ctx::load();
        crate::drop_stale_pin(&mut ctx);
        let pin = crate::pinned(&ctx);
        let mode = update::mode(Ctx::load().get("auto_update"));
        if !manual && mode == "off" {
            return self.set_update("off", &[]);
        }
        self.set_update("checking", &[]);
        let cur = update::current();
        match update::latest(update::channel(Ctx::load().get("update_channel"))) {
            Err(e) => {
                self.set_update("error", &[("error", jstr(&e))]);
                if manual {
                    self.notice("bad", &format!("Cannot check for updates: {e}"));
                }
            }
            // A version picked to stay on: it is said, never installed by itself.
            Ok(rel) if update::newer(&rel.tag, &cur) && pin.is_some() => {
                let tag = rel.tag.clone();
                *self.release.lock().unwrap() = Some(rel);
                self.set_update("pinned", &[]);
                if manual {
                    self.notice(
                        "info",
                        &format!("VI:MP {tag} is out. You stay on {cur}, the version you picked: Settings > Updates > Version to play moves on."),
                    );
                }
            }
            Ok(rel) if update::newer(&rel.tag, &cur) => {
                let tag = rel.tag.clone();
                *self.release.lock().unwrap() = Some(rel);
                self.set_update("available", &[]);
                if !manual && mode == "auto" {
                    self.notice("info", &format!("VI:MP {tag} is out: updating..."));
                    self.install_update();
                }
            }
            Ok(rel) => {
                *self.release.lock().unwrap() = None;
                self.set_update("current", &[]);
                if manual {
                    self.notice("ok", &format!("VI:MP {cur} is the latest ({} on GitHub).", rel.tag));
                }
            }
        }
    }

    /// Downloads and installs the release the check found, then opens the new vimp.exe and closes this one.
    /// After an update: opens the new vimp.exe, which waits for this one to be gone (VIMP_WAIT_PID), and
    /// closes this window. When Windows will not start it, the page shows "updated" with a Restart now
    /// button (`update_restart`) instead.
    fn restart(self: &Arc<Self>) {
        self.set_update("restarting", &[]);
        match relaunch(&exe_dir().join("vimp.exe")) {
            Ok(()) => {
                let _ = self.proxy.send_event(UserEvent::Win("close".into()));
            }
            Err(e) => {
                eprintln!("restart after the update: {e}");
                self.set_update("updated", &[("error", jstr(&e))]);
            }
        }
    }

    fn install_update(self: &Arc<Self>) {
        let Some(rel) = self.release.lock().unwrap().clone() else { return self.check_update(true) };
        // Update now on a version picked to stay on: the newest of the channel, so the pin goes.
        self.install(rel, || {
            let mut ctx = Ctx::load();
            if crate::unpin(&mut ctx) {
                let _ = ctx.save();
            }
        });
    }

    /// "Resume updates" on a pinned version: the pin goes, auto_update gets back the mode it had, and the
    /// check runs as on opening, so with auto the newest release of the channel installs at once.
    fn resume_updates(self: &Arc<Self>) {
        if self.updating.load(Ordering::SeqCst) {
            return;
        }
        let mut ctx = Ctx::load();
        if crate::unpin(&mut ctx) {
            if let Err(e) = ctx.save() {
                return self.notice("bad", &e);
            }
        }
        self.notice("ok", &format!("VI:MP {} is no longer pinned: updates are back on.", update::current()));
        self.send_versions(false);
        let _ = self.refresh.send(());
        self.check_update(false);
    }

    /// GitHub's releases that can be picked: the ones fetched less than 5 minutes ago (GitHub allows 60
    /// questions an hour), unless `force`.
    fn release_list(&self, force: bool) -> Result<Vec<Release>, String> {
        if let Some((at, list)) = self.versions.lock().unwrap().as_ref() {
            if !force && at.elapsed() < Duration::from_secs(300) {
                return Ok(list.clone());
            }
        }
        let list = update::releases()?;
        *self.versions.lock().unwrap() = Some((Instant::now(), list.clone()));
        Ok(list)
    }

    /// The page's `versions`: { current, channel, pin, dev, stable, staging, list: [{ v, beta, date, page }],
    /// error }. stable / staging: the version each would install (null when there is none).
    fn send_versions(&self, force: bool) {
        let ctx = Ctx::load();
        let pin = crate::pinned(&ctx);
        let head = format!(
            "\"current\":{},\"channel\":{},\"pin\":{},\"dev\":{}",
            jstr(&update::current()),
            jstr(update::channel(ctx.get("update_channel"))),
            pin.as_deref().map(jstr).unwrap_or_else(|| "null".into()),
            update::dev_build(&exe_dir()),
        );
        let v = |r: &Release| jstr(r.tag.trim_start_matches(['v', 'V']));
        let json = match self.release_list(force) {
            Err(e) => format!("{{{head},\"list\":[],\"error\":{}}}", jstr(&e)),
            Ok(list) => {
                let stable = update::pick(&list, &update::Want::Latest("stable")).ok().map(v);
                let staging = update::pick(&list, &update::Want::Latest("beta")).ok().map(v);
                let items: Vec<String> = list
                    .iter()
                    .map(|r| format!("{{\"v\":{},\"beta\":{},\"date\":{},\"page\":{}}}", v(r), r.prerelease, jstr(&r.date), jstr(&r.page)))
                    .collect();
                format!(
                    "{{{head},\"stable\":{},\"staging\":{},\"list\":[{}]}}",
                    stable.unwrap_or_else(|| "null".into()),
                    staging.unwrap_or_else(|| "null".into()),
                    items.join(",")
                )
            }
        };
        self.eval(format!("window.vimp.versions&&window.vimp.versions({json})"));
    }

    /// Settings > Updates > Version to play, and a server's "Play its version": installs the release `to`
    /// names (stable, staging or a version), older than this one or not, and restarts. The settings follow
    /// (`crate::set_pick`) once its files are in place.
    fn switch_version(self: &Arc<Self>, to: &str) {
        if self.updating.load(Ordering::SeqCst) {
            return;
        }
        if update::dev_build(&exe_dir()) {
            return self.notice("info", "This vimp.exe was built from the repo, so it does not switch versions. Releases do.");
        }
        let want = match update::want(to) {
            Ok(w) => w,
            Err(e) => return self.notice("bad", &e),
        };
        let list = match self.release_list(false) {
            Ok(l) => l,
            Err(e) => return self.notice("bad", &format!("Cannot ask GitHub for its versions: {e}")),
        };
        let rel = match update::pick(&list, &want) {
            Ok(r) => r.clone(),
            Err(e) => return self.notice("bad", &e),
        };
        let tag = rel.tag.trim_start_matches(['v', 'V']).to_string();
        let save = move || {
            let mut ctx = Ctx::load();
            crate::set_pick(&mut ctx, &want, &tag);
            if let Err(e) = ctx.save() {
                eprintln!("version pick: {e}");
            }
        };
        if update::compare(&rel.tag, &update::current()) == std::cmp::Ordering::Equal {
            save();
            self.notice("ok", &format!("You have VI:MP {} already.", update::current()));
            *self.release.lock().unwrap() = None;
            self.send_versions(false);
            let _ = self.refresh.send(());
            // The footer and Settings follow the new channel or pin.
            return self.check_update(false);
        }
        self.notice("info", &format!("Switching to VI:MP {}...", rel.tag.trim_start_matches('v')));
        *self.release.lock().unwrap() = Some(rel.clone());
        self.install(rel, save);
    }

    /// Downloads and installs `rel` over these files; `done` runs once they are in place, then VI:MP restarts.
    fn install(self: &Arc<Self>, rel: Release, after: impl FnOnce()) {
        if self.updating.swap(true, Ordering::SeqCst) {
            return;
        }
        self.release_client_hold();
        let dir = exe_dir();
        let last = Mutex::new(Instant::now());
        let result = update::update(
            &rel,
            &dir,
            |step| {
                if step.starts_with("Installing") {
                    self.set_update("installing", &[]);
                }
            },
            |done, total| {
                let mut l = last.lock().unwrap();
                if l.elapsed() >= Duration::from_millis(200) || done == total {
                    *l = Instant::now();
                    let p = if total > 0 { done as f64 / total as f64 } else { 0.0 };
                    self.set_update("downloading", &[("progress", format!("{p:.3}"))]);
                }
            },
        );
        match result {
            // `updating` stays set: this process is the old version now, and must not check or install again.
            Ok(_) => {
                after();
                self.restart()
            }
            Err(e) => {
                self.updating.store(false, Ordering::SeqCst);
                self.acquire_client_hold();
                if update::newer(&rel.tag, &update::current()) {
                    self.set_update("available", &[("error", jstr(&e))]);
                    self.notice("bad", &format!("The update failed: {e}"));
                } else {
                    // Going back failed: this version stays, as it was.
                    *self.release.lock().unwrap() = None;
                    self.set_update("current", &[]);
                    self.notice("bad", &format!("Could not switch to {}: {e}", rel.tag));
                }
            }
        }
    }

    /// Fetches the masterlist in the background, only while the Public tab is open: when `force` (Refresh or
    /// opening the tab, at most every 5 s) or when the last try is a minute old. The list follows when it comes.
    fn fetch_public(self: &Arc<Self>, force: bool) {
        if !self.public_open.load(Ordering::SeqCst) {
            return;
        }
        let age = self.public.lock().ok().and_then(|p| p.at.map(|t| t.elapsed()));
        let due = match age {
            None => true,
            Some(a) => a >= Duration::from_secs(if force { 5 } else { 60 }),
        };
        if !due || self.public_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let got = masterlist::fetch(&masterlist::url(Ctx::load().get("masterlist")));
            if let Ok(mut p) = me.public.lock() {
                p.at = Some(Instant::now());
                match got {
                    Ok(list) => {
                        p.servers = list;
                        p.error = None;
                    }
                    Err(e) => p.error = Some(e),
                }
            }
            me.public_busy.store(false, Ordering::SeqCst);
            let _ = me.refresh.send(());
        });
    }

    /// On opening: the client is only in the layer's mods while a game VI:MP started runs (`vimp play` puts it
    /// in and its guard takes it out), so nothing is copied here. What a game that is gone left in (vimp.exe
    /// closed early, a crash, a restart) comes out, so a game opened without VI:MP runs without it.
    fn check_client(&self) {
        let lines = crate::mods_cleanup();
        if !lines.is_empty() {
            self.notice("info", &format!("Took out what an earlier game left in the mods: {}.", lines.join("; ")));
        }
    }

    /// `vimp play <addr> --name <profile>`: our own CLI, so the window and the command line start the game
    /// the same way. It returns once the game is on its way.
    fn play(self: &Arc<Self>, addr: String, password: Option<String>, server_label: Option<String>, language: Option<String>) {
        let me = self.clone();
        std::thread::spawn(move || {
            let mut ctx = Ctx::load();
            // Before this server goes into `recent`: a server new to this PC must never be told it was played on.
            let known = played_before(&mut ctx.cfg, &addr);
            ctx.cfg.set(RECENT, &addr, &now_ms().to_string());
            let _ = ctx.save();
            let name = profile_name(&ctx);
            let label = server_label.as_deref().unwrap_or(&addr);
            let my_gen = me.session_gen.fetch_add(1, Ordering::SeqCst) + 1;
            let mut log = vec![format!("Connecting to {addr}"), format!("Profile: {name}")];
            diag::log(&format!("Connect: {label} ({addr}) as {name}"));
            me.join_progress("Preparing client", "Checking client files beside vimp.exe…", 0.06, &log);
            me.prefetch(&addr, password.as_deref(), &mut log);
            me.notice("info", &format!("Starting the game on {addr} as {name}..."));
            log.push("Starting vimp play…".into());
            me.join_progress("Installing mods", &format!("Joining {label}"), 0.86, &log);
            // Inherited by the game via "vimp play". Each launch has its own local section.
            let section = format!(r"Local\vimp-presence-{}-{my_gen}-{}", std::process::id(), now_ms());
            let mailbox = discord::Mailbox::create(&section);
            let child = Command::new(std::env::current_exe().unwrap_or_else(|_| exe_dir().join("vimp.exe")))
                .args(["play", &addr, "--name", &name])
                .env("VIMP_PRESENCE", if mailbox.is_some() { section.as_str() } else { "" })
                .env("VIMP_WINDOW_LANGUAGE", language.unwrap_or_default())
                .args(password.iter().flat_map(|p| ["--password".to_string(), p.clone()]))
                .args(known.then_some("--known-server"))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
            let out = child.map_err(|e| e.to_string()).and_then(|c| me.follow_play(c, label, &mut log));
            match out {
                Ok(o) if o.success => {
                    diag::log("vimp play ended well: waiting for the game's process");
                    log.push("Game process started".into());
                    *me.playing.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(Playing { mailbox, addr: addr.clone(), name: server_label.clone(), since: now_ms() / 1000, started: Instant::now() });
                    me.join_progress("Starting game", "The in-game load screen takes over from here.", 0.96, &log);
                    me.stage.store(STAGE_STARTING, Ordering::SeqCst);
                    me.set_session(STAGE_STARTING, &addr, label);
                    me.notice("ok", "The game is starting: it takes a minute or two to reach the street.");
                    me.eval("window.vimp.join&&window.vimp.join({active:false})".into());
                    let _ = me.refresh.send(());
                    me.watch_game(my_gen, &addr, label);
                    return;
                }
                Ok(o) => {
                    diag::log(&format!("vimp play failed: {}", o.stderr.trim()));
                    let err = o.stderr.trim().trim_start_matches("vimp: ");
                    match err.split_once(crate::NO_GAME_DATA) {
                        // The game was never opened with this build: what to do, in the player's language.
                        Some((build, _)) => me.notice_key("bad", "join.err.nodata", &[("build", build)], err),
                        None => me.notice("bad", if err.is_empty() { "vimp play failed" } else { err }),
                    }
                }
                Err(e) => me.notice("bad", &format!("cannot run vimp play: {e}")),
            }
            me.stage.store(STAGE_NONE, Ordering::SeqCst);
            me.set_session(STAGE_NONE, "", "");
            let _ = me.refresh.send(());
        });
    }

    /// Waits for `vimp play` (the child) to end, showing each line it says in the join panel as it says it: the
    /// first start with a player name copies the game's data folder, which can take minutes, and the panel stood
    /// at 86 % with nothing to say meanwhile. A child that says nothing for `PLAY_STALL` is stopped and the panel
    /// says what it did last. Not to the end of its output: a process it started that kept the pipe would hold it.
    fn follow_play(&self, mut child: Child, label: &str, log: &mut Vec<String>) -> Result<PlayOut, String> {
        use std::io::{BufRead, BufReader, Read};
        let (tx, rx) = channel::<String>();
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines() {
                    let Ok(line) = line else { break };
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        let (etx, erx) = channel::<String>();
        if let Some(mut e) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut buf = String::new();
                let _ = e.read_to_string(&mut buf);
                let _ = etx.send(buf);
            });
        }
        let mut last = Instant::now();
        let mut said = String::new();
        let status = loop {
            if let Ok(line) = rx.recv_timeout(Duration::from_millis(250)) {
                last = Instant::now();
                self.play_line(line, label, &mut said, log);
                continue;
            }
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {}
                Err(e) => return Err(format!("cannot watch vimp play: {e}")),
            }
            if last.elapsed() >= PLAY_STALL {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(PlayOut {
                    success: false,
                    stderr: format!(
                        "vimp play said nothing for {} s and was stopped. Last: {}. Try again; if it stops at the same place, \
                         send the file that Settings > Save diagnostics makes.",
                        PLAY_STALL.as_secs(),
                        if said.is_empty() { "nothing yet" } else { said.as_str() }
                    ),
                });
            }
        };
        // What it said just before it ended.
        while let Ok(line) = rx.recv_timeout(Duration::from_millis(100)) {
            self.play_line(line, label, &mut said, log);
        }
        let stderr = erx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
        Ok(PlayOut { success: status.success(), stderr })
    }

    /// One line `vimp play` said: in the join panel's log, and as what it is doing now.
    fn play_line(&self, line: String, label: &str, said: &mut String, log: &mut Vec<String>) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        *said = line.to_string();
        diag::log(&format!("vimp play: {line}"));
        log.push(line.to_string());
        if log.len() > 40 {
            log.drain(..log.len() - 40);
        }
        self.join_progress("Installing mods", &format!("{label}: {line}"), 0.86, log);
    }

    /// The page's session line: the stage of the game we started, on which server. STAGE_NONE: none.
    fn set_session(&self, stage: u8, addr: &str, name: &str) {
        let word = match stage {
            STAGE_STARTING => "starting",
            STAGE_INGAME => "ingame",
            _ => "",
        };
        let js = if word.is_empty() { "null".to_string() } else { format!("{{stage:{},addr:{},name:{}}}", jstr(word), jstr(addr), jstr(name)) };
        *self.session.lock().unwrap_or_else(|e| e.into_inner()) = js.clone();
        self.eval(format!("window.vimp.session&&window.vimp.session({js})"));
    }

    /// Follows the game `vimp play` just started until it closes, and tells the page how far it is: starting,
    /// then in game as soon as the game's process runs, and nothing again when the game is gone. Ends early
    /// when a newer game takes over (`session_gen`).
    fn watch_game(&self, my_gen: u64, addr: &str, label: &str) {
        let started = Instant::now();
        let (mut stage, mut held) = (STAGE_STARTING, false);
        loop {
            std::thread::sleep(Duration::from_secs(2));
            if self.session_gen.load(Ordering::SeqCst) != my_gen {
                return;
            }
            let running = crate::game_running();
            held |= running;
            match watch_step(stage, started.elapsed(), running, held) {
                Watch::Stay => continue,
                Watch::To(next) => {
                    diag::log(&format!("the game's process is running ({} s after vimp play)", started.elapsed().as_secs()));
                    stage = next;
                    // Not over a newer Connect that is on its way (it waits for nothing of ours).
                    if self.stage.compare_exchange(STAGE_STARTING, next, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                        self.set_session(next, addr, label);
                    }
                }
                Watch::Closed => {
                    if !finish_playing(&self.playing, &self.session_gen, my_gen) {
                        return;
                    }
                    if held {
                        diag::log(&format!("the game closed ({} s after vimp play)", started.elapsed().as_secs()));
                    } else {
                        // Connect comes back with nothing said: say why, and where to look.
                        self.notice(
                            "bad",
                            &format!(
                                "The game did not open within {} s. Settings > Save diagnostics makes a .zip with the logs to send.",
                                START_GRACE.as_secs()
                            ),
                        );
                    }
                    let _ = self.stage.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |s| (s != STAGE_LAUNCHING).then_some(STAGE_NONE));
                    self.set_session(STAGE_NONE, "", "");
                    let _ = self.refresh.send(());
                    return;
                }
            }
        }
    }

    /// Settings > Save diagnostics: VI:MP's logs and a summary of this setup in one .zip beside config.ini
    /// (diag.rs), shown in Explorer, to send to whoever helps.
    fn save_diagnostics(&self) {
        self.notice("info", "Saving diagnostics...");
        let ctx = Ctx::load();
        let dir = diag::dir();
        let mut parts = vec![
            diag::Part::new("vimp-launcher.log", diag::launcher_log()),
            diag::Part::new("vimp-launcher.old.log", dir.join("vimp-launcher.old.log")),
            diag::Part::new("mods-guard.log", dir.join("mods-guard.log")),
            diag::Part::new("mods-installed.txt", dir.join("mods-installed.txt")),
            diag::Part { name: "config.ini".into(), path: ctx.cfg_path.clone(), redact: true },
        ];
        let mut summary = format!(
            "VI:MP diagnostics, {} UTC\nVI:MP {} ({})\nWindows: {}\nconfig.ini: {}\n",
            diag::stamp(now_ms()),
            update::current(),
            std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
            windows_version(),
            ctx.cfg_path.display()
        );
        let stage = match self.stage.load(Ordering::SeqCst) {
            STAGE_STARTING => "starting (vimp play is done, the game's process was not seen yet)",
            STAGE_INGAME => "in game (the game's process runs)",
            STAGE_LAUNCHING => "launching (vimp play runs)",
            _ => "none",
        };
        summary.push_str(&format!("Launcher's game: {stage}; a VI:MP game runs: {}\n", crate::game_running()));
        let mut names = vec!["game_scarlett_master.exe".to_string()];
        match ctx.runtime(None, None) {
            Ok(rt) => {
                summary.push_str(&format!(
                    "Build: {}\nGame folder: {}\nProgram: {}\nMods: {}\nGame: {}\n",
                    rt.label(),
                    rt.root.display(),
                    rt.exe.display(),
                    rt.mods.display(),
                    ctx.get("game").unwrap_or_else(|| "(the build's own)".into())
                ));
                if let Some(n) = rt.exe.file_name() {
                    names.push(n.to_string_lossy().to_string());
                }
                for p in diag::newest(&rt.root, "vimp-play-", ".log", 3) {
                    let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    parts.push(diag::Part::new(n, p));
                }
                for p in diag::newest(&rt.mods, "", ".log", 6) {
                    let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    parts.push(diag::Part::new(format!("mods-{n}"), p));
                }
                parts.push(diag::Part::new("mods-vimp.ini", rt.mods.join("vimp.ini")));
                // The client's log of the last start (vimp.log, or vimp-<name>.log), for why a player saw the prologue.
                let client = diag::newest(&rt.mods, "vimp", ".log", 8)
                    .into_iter()
                    .find(|p| {
                        let n = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                        n == "vimp.log" || (n.starts_with("vimp-") && n != "vimp-switch.log")
                    })
                    .and_then(|p| std::fs::read(p).ok())
                    .map(|b| String::from_utf8_lossy(&b).into_owned());
                let launcher = std::fs::read(diag::launcher_log()).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
                summary.push_str(&format!("\n{}", diag::start_report(client.as_deref(), launcher.as_deref())));
            }
            Err(e) => summary.push_str(&format!("Build: none ({e})\n")),
        }
        summary.push_str(&format!("\nvimp status\n{}\n", own_output(&["status"])));
        summary.push_str(&format!("Running now\n{}\n", running_programs(&names)));
        let out = dir.join("diagnostics").join(format!("vimp-diagnostics-{}", diag::stamp(now_ms()).replace([' ', ':'], "-")));
        if let Err(e) = diag::gather(&out, &summary, &parts) {
            self.notice("bad", &format!("Could not save diagnostics: {e}"));
            return;
        }
        match diag::zip(&out) {
            Ok(zip) => {
                show_in_explorer(&zip, true);
                self.notice("ok", &format!("Diagnostics saved: {}. Send that file to whoever helps you.", zip.display()));
            }
            Err(e) => {
                show_in_explorer(&out, false);
                self.notice("info", &format!("Diagnostics saved in {} (no .zip: {e}). Send that folder.", out.display()));
            }
        }
    }

    /// Starts vimp-server with the Host server screen's server.cfg (stopping the one we started before).
    /// The server stops when the window closes.
    fn host_start(&self, cfg: &HostCfg, path: &std::path::Path) -> Result<String, String> {
        let server = exe_dir().join("vimp-server.exe");
        if !server.is_file() {
            return Err(format!("{} not found", server.display()));
        }
        self.stop_hosted();
        let ip = if cfg.lan { "0.0.0.0" } else { "127.0.0.1" };
        if UdpSocket::bind((ip, cfg.port)).is_err() {
            return Err(format!("Port {} is in use by another program (another server?). Pick another port.", cfg.port));
        }
        let res = cfg.resources_dir(path);
        if cfg.resources.trim().is_empty() {
            let _ = std::fs::create_dir_all(&res);
        }
        let log = path.with_file_name("server.log");
        let out = std::fs::File::create(&log).map_err(|e| format!("cannot write {}: {e}", log.display()))?;
        let mut c = Command::new(&server);
        c.arg("--cfg").arg(path).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
        if let Ok(o2) = out.try_clone() {
            c.stdout(out).stderr(o2);
        }
        let mut child = c.spawn().map_err(|e| format!("cannot start vimp-server: {e}"))?;
        // A server that cannot start says so at once.
        std::thread::sleep(Duration::from_millis(400));
        if let Ok(Some(st)) = child.try_wait() {
            let last = log_tail(&log, 1).pop().unwrap_or_default();
            return Err(format!("vimp-server stopped at once ({st}). {last}"));
        }
        let addr = format!("{}:{}", if cfg.lan { "0.0.0.0" } else { "127.0.0.1" }, cfg.port);
        *self.hosted.lock().unwrap() =
            Some(Hosted { child, name: cfg.name.clone(), addr: addr.clone(), log, started: Instant::now(), exit: None });
        Ok(format!("{} is running on {addr}. It stops when you close VI:MP.", cfg.name))
    }

    /// The page's `hosting`: whether our server runs, where, since when, and the end of its log.
    /// Keeps the player's Discord presence (discord.rs) in step with what they do, every 5 seconds. Discord not
    /// running is no error: it is asked again every 30 seconds. Setting `discord` off closes the pipe, which
    /// takes the presence away.
    fn discord_loop(self: Arc<Self>) {
        let opened = now_ms() / 1000;
        let mut client: Option<discord::Client> = None;
        let mut shown: Option<String> = None;
        let mut connected_app = String::new();
        let mut retry_at = Instant::now();
        // The played server's players and name, asked every 30 seconds.
        let mut asked: Option<Asked> = None;
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let ctx = Ctx::load();
            let mode = discord::Mode::parse(ctx.get("discord").as_deref());
            if mode == discord::Mode::Off {
                client = None;
                shown = None;
                continue;
            }
            let (presence, custom) = self.presence(opened, mode == discord::Mode::Private, &mut asked);
            let default = ctx.get("discord_app").filter(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()));
            let (app, json) = discord::select(&presence, custom.as_ref(), default.as_deref().unwrap_or(discord::APP_ID));
            // The application is negotiated at handshake, not in SET_ACTIVITY.
            if app != connected_app {
                client = None;
                shown = None;
                connected_app = app;
                retry_at = Instant::now();
            }
            if client.is_some() && shown.as_deref() == Some(json.as_str()) {
                continue;
            }
            if client.is_none() {
                if Instant::now() < retry_at {
                    continue;
                }
                match discord::Client::connect(&connected_app) {
                    Ok(c) => client = Some(c),
                    Err(_) => {
                        retry_at = Instant::now() + Duration::from_secs(30);
                        continue;
                    }
                }
            }
            match client.as_mut().map(|c| c.set(Some(&json))) {
                Some(Ok(())) => shown = Some(json),
                _ => {
                    client = None;
                    shown = None;
                    retry_at = Instant::now() + Duration::from_secs(30);
                }
            }
        }
    }

    /// What the presence says now: playing (while the game this window started runs), hosting, or the launcher.
    fn presence(&self, opened: u64, private: bool, asked: &mut Option<Asked>) -> (discord::Presence, Option<discord::ScriptActivity>) {
        let playing = {
            let mut g = self.playing.lock().unwrap_or_else(|e| e.into_inner());
            // The watcher handles observed exits. Keep a fallback when a newer Connect superseded it.
            if g.as_ref().is_some_and(|p| p.started.elapsed() > START_GRACE && !crate::game_running()) {
                *g = None;
            }
            g.clone()
        };
        if let Some(p) = playing {
            if !private && asked.as_ref().is_none_or(|(at, addr, ..)| *addr != p.addr || at.elapsed() > Duration::from_secs(30)) {
                let info = resolve(&p.addr).and_then(|sa| probe(&[sa], Duration::from_millis(700)).remove(&sa)).map(|(i, _)| i);
                *asked = Some((
                    Instant::now(),
                    p.addr.clone(),
                    info.as_ref().map(|i| (u32::from(i.players), u32::from(i.max))),
                    info.map(|i| i.name).filter(|n| !n.trim().is_empty()),
                ));
            }
            let (players, name) = match asked.as_ref().filter(|(_, addr, ..)| *addr == p.addr) {
                Some((_, _, players, name)) => (*players, p.name.clone().or_else(|| name.clone())),
                None => (None, p.name.clone()),
            };
            let custom = if private { None } else { p.mailbox.as_ref().and_then(discord::Mailbox::read) };
            return (discord::Presence::Playing { addr: p.addr, name, players, since: p.since, hide_server: private }, custom);
        }
        *asked = None;
        if let Some(h) = self.hosted.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            if h.exit.is_none() && matches!(h.child.try_wait(), Ok(None)) {
                let since = (now_ms() / 1000).saturating_sub(h.started.elapsed().as_secs());
                return (discord::Presence::Hosting { name: h.name.clone(), since, hide_server: private }, None);
            }
        }
        (discord::Presence::Launcher { since: opened }, None)
    }

    fn hosting_json(&self) -> String {
        let mut g = self.hosted.lock().unwrap();
        let Some(h) = g.as_mut() else { return "null".into() };
        if h.exit.is_none() {
            if let Ok(Some(st)) = h.child.try_wait() {
                h.exit = Some(match st.code() {
                    Some(c) => format!("exited with code {c}"),
                    None => "ended".into(),
                });
            }
        }
        let lines = log_tail(&h.log, 12);
        format!(
            "{{\"running\":{},\"name\":{},\"addr\":{},\"port\":{},\"pid\":{},\"uptime\":{},\"exit\":{},\"logPath\":{},\"log\":[{}]}}",
            h.exit.is_none(),
            jstr(&h.name),
            jstr(&h.addr),
            h.addr.rsplit(':').next().unwrap_or("0"),
            h.child.id(),
            h.started.elapsed().as_secs(),
            h.exit.as_deref().map(jstr).unwrap_or_else(|| "null".into()),
            jstr(&h.log.display().to_string()),
            lines.iter().map(|l| jstr(l)).collect::<Vec<_>>().join(",")
        )
    }
}

/// The last `n` lines of a log.
fn log_tail(path: &std::path::Path, n: usize) -> Vec<String> {
    let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].iter().map(|l| l.to_string()).collect()
}

impl Host {
    /// The server this window started stops with it. True if one was running.
    fn stop_hosted(&self) -> bool {
        let Some(mut h) = self.hosted.lock().unwrap().take() else { return false };
        let running = h.child.try_wait().ok().flatten().is_none();
        let _ = h.child.kill();
        let _ = h.child.wait();
        running
    }
}

// ---- Win32 bits ---------------------------------------------------------------------------------

#[link(name = "kernel32")]
extern "system" {
    fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
    fn FreeConsole() -> i32;
    fn SetStdHandle(which: u32, h: *mut core::ffi::c_void) -> i32;
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut core::ffi::c_void;
    fn GlobalLock(h: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn GlobalUnlock(h: *mut core::ffi::c_void) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
    fn WaitForSingleObject(h: *mut core::ffi::c_void, ms: u32) -> u32;
    fn CloseHandle(h: *mut core::ffi::c_void) -> i32;
}

/// After an update, the old vimp.exe closes as the new one opens: wait (5 s at most) until it is gone, so
/// the two never share the window's WebView2 folder.
/// Starts the vimp.exe an update put in place, detached from this one. Nothing is inherited: a window
/// opened from Explorer has no console to hand on (see drop_own_console). If Windows refuses that, Explorer
/// opens it instead (without VIMP_WAIT_PID: the new one then finds this one still closing, which is fine).
fn relaunch(exe: &Path) -> Result<(), String> {
    let direct = Command::new(exe)
        .env("VIMP_UPDATED_FROM", update::current())
        .env("VIMP_WAIT_PID", std::process::id().to_string())
        .env_remove("VIMP_FAKE_VERSION")
        .current_dir(exe.parent().unwrap_or(Path::new(".")))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let e1 = match direct {
        Ok(_) => return Ok(()),
        Err(e) => e,
    };
    let explorer = std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join("explorer.exe"))
        .unwrap_or_else(|| PathBuf::from("explorer.exe"));
    match Command::new(explorer).arg(exe).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(_) => Ok(()),
        Err(e2) => Err(format!("{e1}; through Explorer: {e2}")),
    }
}

/// Opens a folder in Explorer, or (select) the folder that holds a file, with the file picked.
fn show_in_explorer(path: &Path, select: bool) -> bool {
    let explorer = std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join("explorer.exe"))
        .unwrap_or_else(|| PathBuf::from("explorer.exe"));
    let _ = std::fs::create_dir_all(if select { path.parent().unwrap_or(path) } else { path });
    let mut c = Command::new(explorer);
    // A Windows path has no quote in it: `/select,"C:\a b\c.zip"` as Explorer reads it.
    if select {
        c.raw_arg(format!("/select,\"{}\"", path.display()));
    } else {
        c.raw_arg(format!("\"{}\"", path.display()));
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
}

/// What this vimp.exe says for `args` (vimp status), for the diagnostics.
fn own_output(args: &[&str]) -> String {
    let exe = std::env::current_exe().unwrap_or_else(|_| exe_dir().join("vimp.exe"));
    match Command::new(exe).args(args).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW).output() {
        Ok(o) => format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)).trim_end().to_string(),
        Err(e) => format!("(cannot run: {e})"),
    }
}

/// The lines of `tasklist` for these programs (the game, the build's program, vimp): which of them run now.
fn running_programs(names: &[String]) -> String {
    let mut c = Command::new("tasklist");
    c.args(["/FO", "CSV", "/NH"]).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    let Ok(o) = c.output() else { return "(tasklist did not run)".into() };
    let mut want: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    want.extend(["vimp.exe".into(), "vimp-server.exe".into()]);
    let lines: Vec<String> = String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter(|l| {
            let first = l.split(',').next().unwrap_or("").trim_matches('"').to_ascii_lowercase();
            want.contains(&first)
        })
        .map(str::to_string)
        .collect();
    if lines.is_empty() { format!("(none of {})", want.join(", ")) } else { lines.join("\n") }
}

/// `ver`'s line: Windows' version.
fn windows_version() -> String {
    Command::new("cmd")
        .args(["/C", "ver"])
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn wait_for_old(pid: u32) {
    const SYNCHRONIZE: u32 = 0x0010_0000;
    let h = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if !h.is_null() {
        unsafe {
            WaitForSingleObject(h, 5000);
            CloseHandle(h);
        }
    }
}

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(owner: *mut core::ffi::c_void) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, h: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn CloseClipboard() -> i32;
}

/// Started from Explorer, the console that came with us is ours alone: let it go, so only the window shows.
/// Our standard handles still name that console afterwards; a program started with them inherited fails
/// with "The request is not supported" (os error 50), so they are cleared as well.
fn drop_own_console() {
    let mut ids = [0u32; 4];
    if unsafe { GetConsoleProcessList(ids.as_mut_ptr(), 4) } == 1 {
        unsafe { FreeConsole() };
        // STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE
        for which in [-10i32 as u32, -11i32 as u32, -12i32 as u32] {
            unsafe { SetStdHandle(which, std::ptr::null_mut()) };
        }
    }
}

#[repr(C)]
struct OpenFileName {
    size: u32,
    owner: *mut core::ffi::c_void,
    instance: *mut core::ffi::c_void,
    filter: *const u16,
    custom_filter: *mut u16,
    max_cust_filter: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    file_title: *mut u16,
    max_file_title: u32,
    initial_dir: *const u16,
    title: *const u16,
    flags: u32,
    file_offset: u16,
    file_extension: u16,
    def_ext: *const u16,
    cust_data: isize,
    hook: *mut core::ffi::c_void,
    template_name: *const u16,
    reserved_ptr: *mut core::ffi::c_void,
    reserved: u32,
    flags_ex: u32,
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(ofn: *mut OpenFileName) -> i32;
}

/// Windows' Open dialog. `filter` is "label\0pattern\0...\0\0".
fn pick_file(filter: &str, title: &str) -> Option<PathBuf> {
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let mut file = vec![0u16; 1024];
    let mut ofn = OpenFileName {
        size: std::mem::size_of::<OpenFileName>() as u32,
        owner: std::ptr::null_mut(),
        instance: std::ptr::null_mut(),
        filter: filter.as_ptr(),
        custom_filter: std::ptr::null_mut(),
        max_cust_filter: 0,
        filter_index: 1,
        file: file.as_mut_ptr(),
        max_file: file.len() as u32,
        file_title: std::ptr::null_mut(),
        max_file_title: 0,
        initial_dir: std::ptr::null(),
        title: title.as_ptr(),
        flags: 0x0008_0000 | 0x1000 | 0x0800 | 0x0008, // explorer, file and path must exist, no chdir
        file_offset: 0,
        file_extension: 0,
        def_ext: std::ptr::null(),
        cust_data: 0,
        hook: std::ptr::null_mut(),
        template_name: std::ptr::null(),
        reserved_ptr: std::ptr::null_mut(),
        reserved: 0,
        flags_ex: 0,
    };
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
    Some(PathBuf::from(String::from_utf16_lossy(&file[..end])))
}

#[repr(C)]
struct BrowseInfo {
    owner: *mut core::ffi::c_void,
    root: *const core::ffi::c_void,
    display_name: *mut u16,
    title: *const u16,
    flags: u32,
    callback: *mut core::ffi::c_void,
    lparam: isize,
    image: i32,
}

#[link(name = "shell32")]
extern "system" {
    fn SHBrowseForFolderW(bi: *mut BrowseInfo) -> *mut core::ffi::c_void;
    fn SHGetPathFromIDListW(pidl: *const core::ffi::c_void, path: *mut u16) -> i32;
    fn ShellExecuteW(
        hwnd: *mut core::ffi::c_void,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> *mut core::ffi::c_void;
}

/// Opens a web address in the default browser (or the app that owns its scheme). Also used by `vimp nui`.
pub(crate) fn open_url(url: &str) -> bool {
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (op, file) = (wide("open"), wide(url));
    let null = std::ptr::null();
    // SW_SHOWNORMAL; anything above 32 means it worked
    unsafe { ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), file.as_ptr(), null, null, 1) as isize > 32 }
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(p: *mut core::ffi::c_void);
}

/// Windows' folder picker.
fn pick_folder(title: &str) -> Option<PathBuf> {
    let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let mut name = vec![0u16; 260];
    let mut bi = BrowseInfo {
        owner: std::ptr::null_mut(),
        root: std::ptr::null(),
        display_name: name.as_mut_ptr(),
        title: title.as_ptr(),
        flags: 0x0001 | 0x0040, // only file system folders, the resizable dialog with "Make new folder"
        callback: std::ptr::null_mut(),
        lparam: 0,
        image: 0,
    };
    let pidl = unsafe { SHBrowseForFolderW(&mut bi) };
    if pidl.is_null() {
        return None;
    }
    let mut path = vec![0u16; 1024];
    let ok = unsafe { SHGetPathFromIDListW(pidl, path.as_mut_ptr()) } != 0;
    unsafe { CoTaskMemFree(pidl) };
    let end = path.iter().position(|c| *c == 0).unwrap_or(0);
    (ok && end > 0).then(|| PathBuf::from(String::from_utf16_lossy(&path[..end])))
}

fn clipboard(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let h = GlobalAlloc(0x0002, wide.len() * 2); // GMEM_MOVEABLE
        let ok = !h.is_null() && {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            }
            GlobalUnlock(h);
            !SetClipboardData(13, h).is_null() // CF_UNICODETEXT
        };
        CloseClipboard();
        ok
    }
}

// ---- the window ---------------------------------------------------------------------------------

/// `link`: a server a vimp:// link named (link.rs), shown to the player once the page is up.
pub fn run(from_explorer: bool, link: Option<String>) -> Result<(), String> {
    if from_explorer {
        drop_own_console();
    }
    if let Some(pid) = std::env::var("VIMP_WAIT_PID").ok().and_then(|p| p.parse().ok()) {
        wait_for_old(pid);
    }
    // Set by the vimp.exe that installed this one; not for the programs we start.
    let updated_from = std::env::var("VIMP_UPDATED_FROM").ok();
    std::env::remove_var("VIMP_UPDATED_FROM");
    std::env::remove_var("VIMP_WAIT_PID");
    diag::rotate(&diag::launcher_log());
    diag::log(&format!(
        "VI:MP {} opened: {}",
        update::current(),
        std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
    ));
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("VI:MP")
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(1440.0, 860.0))
        .with_min_inner_size(LogicalSize::new(1100.0, 640.0))
        .with_window_icon(Icon::from_resource(1, None).ok())
        .with_taskbar_icon(Icon::from_resource(1, None).ok())
        .build(&event_loop)
        .map_err(|e| format!("cannot open the window: {e}"))?;

    let (refresh, wake) = channel::<()>();
    let host = Arc::new(Host {
        proxy: proxy.clone(),
        refresh,
        hosted: Mutex::new(None),
        mic: Mutex::new(None),
        update: Mutex::new(String::new()),
        release: Mutex::new(None),
        updating: AtomicBool::new(false),
        versions: Mutex::new(None),
        public: Mutex::new(masterlist::Public::default()),
        public_busy: AtomicBool::new(false),
        public_open: AtomicBool::new(false),
        refresh_forced: AtomicBool::new(false),
        client_hold: Mutex::new(Some(crate::client_digest::hold_client_files(&exe_dir()))),
        hub: Mutex::new(HubCatalog::default()),
        hub_busy: AtomicBool::new(false),
        news: Mutex::new(NewsFeed::default()),
        link: Mutex::new(link),
        playing: Mutex::new(None),
        stage: AtomicU8::new(STAGE_NONE),
        session_gen: AtomicU64::new(0),
        session: Mutex::new(String::new()),
    });

    // vimp:// opens this copy (link.rs); Settings > Apps shows the version an update put in.
    if !update::dev_build(&exe_dir()) {
        std::thread::spawn(|| {
            if let Ok(exe) = std::env::current_exe() {
                crate::link::register(&exe);
            }
            crate::link::note_version(&exe_dir(), &update::current());
        });
    }
    // Links opened while this window is up: another vimp.exe leaves the server here (link::hand_over).
    {
        let host = host.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(250));
            if let Some(server) = crate::link::take() {
                *host.link.lock().unwrap_or_else(|e| e.into_inner()) = Some(server);
                let _ = host.proxy.send_event(UserEvent::Win("front".into()));
                if host.refresh.send(()).is_err() {
                    return;
                }
            }
        });
    }

    // Discord: VI:MP and the server being played on, on the player's profile (discord.rs).
    {
        let host = host.clone();
        std::thread::spawn(move || host.discord_loop());
    }

    // The server list, every few seconds or when something changed.
    {
        let host = host.clone();
        // VIMP_UI_EVAL: a script run once after the first list, to drive the page in tests.
        let mut test = std::env::var("VIMP_UI_EVAL").ok();
        let mut checked = false;
        let mut updated_from = updated_from;
        let mut last = Measured::default();
        std::thread::spawn(move || loop {
            match wake.recv_timeout(Duration::from_secs(4)) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while wake.try_recv().is_ok() {}
            if !checked {
                checked = true;
                host.check_client();
                if let Some(from) = updated_from.take() {
                    host.notice("ok", &format!("Updated: VI:MP {from} to {}.", update::current()));
                }
                let h = host.clone();
                std::thread::spawn(move || h.check_update(false));
            }
            host.fetch_public(false);
            let ctx = Ctx::load();
            let public_open = host.public_open.load(Ordering::SeqCst);
            let public = host.public.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let known = known_servers(&ctx, &public, public_open);
            // Servers not asked yet (the first list, the masterlist just came, one just added): the list first,
            // at once, with what is known of them; their ping and the rest a moment later.
            if known.iter().any(|a| !last.asked.contains(a)) {
                let state = state_json(&ctx, &host.hosting_json(), &public, public_open, &last);
                host.eval(format!("window.vimp&&window.vimp.state({state})"));
            }
            last = measure(&known, host.refresh_forced.swap(false, Ordering::SeqCst));
            let state = state_json(&ctx, &host.hosting_json(), &public, public_open, &last);
            host.eval(format!("window.vimp&&window.vimp.state({state})"));
            // Again with every state until the page has it: the first ones can come before the page is up.
            if let Some(server) = host.link.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                host.eval(format!("window.vimp&&window.vimp.link&&window.vimp.link({{addr:{}}})", jstr(&server)));
            }
            if let Some(js) = test.take() {
                host.eval(js);
            }
        });
    }

    let data = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("ViMP").join("webview"));
    let mut web = WebContext::new(data);
    let ipc_host = host.clone();
    let webview = WebViewBuilder::new_with_web_context(&mut web)
        .with_background_color((11, 9, 20, 255))
        .with_custom_protocol("vimp".into(), |_id, req| serve(req))
        .with_ipc_handler(move |req: Request<String>| ipc_host.on_message(req.body()))
        .with_devtools(std::env::var_os("VIMP_UI_DEVTOOLS").is_some())
        .with_url("http://vimp.localhost/launcher/index.html")
        .build(&window)
        .map_err(|e| format!("cannot start WebView2 (is the WebView2 runtime installed?): {e}"))?;

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Eval(js)) => {
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UserEvent::Win(w)) => match w.as_str() {
                "min" => window.set_minimized(true),
                "front" => {
                    window.set_minimized(false);
                    window.set_focus();
                }
                "max" => window.set_maximized(!window.is_maximized()),
                "drag" => {
                    let _ = window.drag_window();
                }
                "close" => {
                    let _ = host.stop_hosted();
                    *flow = ControlFlow::Exit;
                }
                _ => {}
            },
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                let _ = host.stop_hosted();
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_game_exit_releases_only_its_own_presence() {
        let playing = Mutex::new(Some(Playing {
            mailbox: None, addr: "127.0.0.1:7788".into(), name: None, since: 0, started: Instant::now(),
        }));
        let generation = AtomicU64::new(2);
        assert_eq!(watch_step(STAGE_INGAME, Duration::from_secs(66), false, true), Watch::Closed);
        assert!(!finish_playing(&playing, &generation, 1));
        assert!(playing.lock().unwrap().is_some());
        assert!(finish_playing(&playing, &generation, 2));
        assert!(playing.lock().unwrap().is_none());
    }

    #[test]
    fn a_started_game_is_in_game_once_its_process_runs() {
        let s = Duration::from_secs;
        // Starting until the game's process is seen; then in game, without waiting for the server.
        assert_eq!(watch_step(STAGE_STARTING, s(2), false, false), Watch::Stay);
        assert_eq!(watch_step(STAGE_STARTING, s(4), true, true), Watch::To(STAGE_INGAME));
        assert_eq!(watch_step(STAGE_INGAME, s(900), true, true), Watch::Stay);
        // The game closes: the line goes.
        assert_eq!(watch_step(STAGE_INGAME, s(4000), false, true), Watch::Closed);
        // No guard was ever seen (Windows refused it): two minutes of doubt, then the line goes.
        assert_eq!(watch_step(STAGE_STARTING, s(60), false, false), Watch::Stay);
        assert_eq!(watch_step(STAGE_STARTING, s(121), false, false), Watch::Closed);
    }

    #[test]
    fn fields_of_page_messages() {
        let m = r#"{"cmd":"fav","id":"127.0.0.1:7788","on":true,"name":"Lu\"cia's á"}"#;
        assert_eq!(field(m, "cmd").as_deref(), Some("fav"));
        assert_eq!(field(m, "id").as_deref(), Some("127.0.0.1:7788"));
        assert_eq!(field(m, "on").as_deref(), Some("true"));
        assert_eq!(field(m, "name").as_deref(), Some("Lu\"cia's á"));
        assert_eq!(field(m, "addr"), None);
    }

    #[test]
    fn server_pictures() {
        // A PNG's first 24 bytes are all the check reads.
        let png = |w: u32, h: u32, len: usize| {
            let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
            b.extend(w.to_be_bytes());
            b.extend(h.to_be_bytes());
            b.resize(len.max(24), 0);
            b
        };
        let (icon, banner) = (Pic::Icon, Pic::Banner);
        assert!(icon.ok(&png(96, 96, 24)) && icon.ok(&png(16, 16, 24)) && icon.ok(&png(256, 256, ICON_MAX_BYTES)));
        assert!(!icon.ok(&png(96, 64, 24)) && !icon.ok(&png(8, 8, 24)) && !icon.ok(&png(512, 512, 24)));
        assert!(!icon.ok(&png(96, 96, ICON_MAX_BYTES + 1)) && !icon.ok(b"GIF89a..................") && !icon.ok(b""));
        assert!(banner.ok(&png(1280, 400, 24)) && banner.ok(&png(480, 120, 24)) && banner.ok(&png(1920, 600, BANNER_MAX_BYTES)));
        assert!(!banner.ok(&png(600, 400, 24)) && !banner.ok(&png(96, 96, 24)) && !banner.ok(&png(4000, 400, 24)) && !banner.ok(&png(1280, 80, 24)));
        assert!(!banner.ok(&png(1280, 400, BANNER_MAX_BYTES + 1)) && !banner.ok(b"<html>"));
        // An icon is not a banner, nor a banner an icon.
        assert!(!icon.ok(&png(1280, 400, 24)));

        // An answer: its body whole, or nothing. A file cut short by the read limit is never taken for the file.
        let answer = |status: &str, len: usize, body: &[u8]| [format!("HTTP/1.1 {status}\r\nContent-Type: image/png\r\nContent-Length: {len}\r\n\r\n").as_bytes(), body].concat();
        assert_eq!(http_body(&answer("200 OK", 3, b"abc")), Some(b"abc".to_vec()));
        assert_eq!(http_body(&answer("200 OK", 9, b"abc")), None);
        assert_eq!(http_body(&answer("404 Not Found", 3, b"abc")), None);
        assert_eq!(http_body(b"HTTP/1.0 200 OK\r\n\r\n\x89PNG\r\n\x1a\n"), Some(b"\x89PNG\r\n\x1a\n".to_vec()));
        assert_eq!(http_body(b"junk"), None);
        // The largest picture of each kind passes the read limit of its own request, and none rides in info.json:
        // a server with the largest icon and banner keeps its version, resources and mode in the list.
        for (pic, big) in [(icon, png(256, 256, ICON_MAX_BYTES)), (banner, png(1920, 600, BANNER_MAX_BYTES))] {
            assert!(http_body(&answer("200 OK", big.len(), &big)).is_some_and(|b| pic.ok(&b)));
            assert!(answer("200 OK", big.len(), &big).len() <= pic.max_bytes() + 2048);
        }

        // What is kept: the picture; none for one that is refused (not asked again); nothing when it did not answer.
        assert_eq!(picture_kept(icon, "v1", Some(png(96, 96, 24))), Some(("v1".to_string(), Some(Arc::new(png(96, 96, 24))))));
        assert_eq!(picture_kept(icon, "v1", Some(b"<html>".to_vec())), Some(("v1".to_string(), None)));
        assert_eq!(picture_kept(banner, "v1", Some(png(96, 96, 24))), Some(("v1".to_string(), None)));
        assert_eq!(picture_kept(icon, "v1", None), None);

        // The page's address for it, and the picture that address gives: only the version that is kept.
        let a: SocketAddr = "203.0.113.7:30120".parse().unwrap();
        let none: SocketAddr = "203.0.113.8:30120".parse().unwrap();
        pictures().lock().unwrap().insert((icon, a), picture_kept(icon, "ab12cd34ef56", Some(png(96, 96, 24))).unwrap());
        pictures().lock().unwrap().insert((banner, a), picture_kept(banner, "0123456789ab", Some(png(1280, 400, 24))).unwrap());
        pictures().lock().unwrap().insert((icon, none), picture_kept(icon, "ffff", Some(b"not a png".to_vec())).unwrap());
        assert_eq!(picture_url(icon, &a).as_deref(), Some("/server-icon?a=203.0.113.7:30120&v=ab12cd34ef56"));
        assert_eq!(picture_url(banner, &a).as_deref(), Some("/server-banner?a=203.0.113.7:30120&v=0123456789ab"));
        assert_eq!(picture_url(icon, &none), None);
        assert_eq!(picture_url(banner, &none), None);
        assert_eq!(picture_url(icon, &"203.0.113.9:30120".parse().unwrap()), None);
        assert_eq!(picture_from_query(icon, "a=203.0.113.7:30120&v=ab12cd34ef56").as_deref(), Some(&png(96, 96, 24)));
        assert_eq!(picture_from_query(banner, "a=203.0.113.7:30120&v=0123456789ab").as_deref(), Some(&png(1280, 400, 24)));
        // Each under its own address only, and only its version.
        assert_eq!(picture_from_query(banner, "a=203.0.113.7:30120&v=ab12cd34ef56"), None);
        assert_eq!(picture_from_query(icon, "a=203.0.113.7:30120&v=000000000000"), None);
        assert_eq!(picture_from_query(icon, "a=203.0.113.8:30120&v=ffff"), None);
        assert_eq!(picture_from_query(icon, "a=nonsense&v=ab12cd34ef56"), None);
        assert_eq!(picture_from_query(icon, ""), None);
        // A server that drops its icon: that picture goes, its banner stays.
        fetch_picture(icon, &a, "");
        assert_eq!(picture_url(icon, &a), None);
        assert!(picture_url(banner, &a).is_some());
    }

    #[test]
    fn server_http_documents() {
        let i = parse_info(r#"{"enhancedHostSupport":false,"resources":["vimp-trainer","",7,"he\u0001llo"],"server":"VI:MP 0.2.8-beta.6","vars":{"sv_maxClients":"32"},"version":0}"#);
        assert_eq!(i, HttpInfo { version: "0.2.8-beta.6".into(), resources: vec!["vimp-trainer".into(), "hello".into()], region: String::new(), mode: String::new(), icon_version: String::new(), banner_version: String::new(), description: String::new() });
        // The icon: which one it is, when it says so in a word that can go in an address.
        let icon = |doc: &str| parse_info(doc).icon_version;
        assert_eq!(icon(r#"{"server":"VI:MP 0.3.1","iconVersion":"ab12cd34ef56"}"#), "ab12cd34ef56");
        assert_eq!(icon(r#"{"server":"VI:MP 0.3.1","iconVersion":"a&b=c"}"#), "");
        assert_eq!(icon(r#"{"server":"VI:MP 0.3.1","iconVersion":""}"#), "");
        assert_eq!(icon(&format!(r#"{{"server":"VI:MP 0.3.1","iconVersion":"{}"}}"#, "a".repeat(33))), "");
        // FXServer's is a number, and its picture is not at /icon.png: none.
        assert_eq!(icon(r#"{"server":"FXServer-master","iconVersion":-1183294841,"icon":"iVBORw0KGgo="}"#), "");
        // The banner's version, and the server's own description (sets sv_projectDesc), cleaned and cut.
        let i = parse_info(r#"{"server":"VI:MP 0.3.1","bannerVersion":"00ff00ff00ff","vars":{"sv_projectDesc":" Serious\u0001 roleplay. "}}"#);
        assert_eq!((i.banner_version.as_str(), i.description.as_str()), ("00ff00ff00ff", "Serious roleplay."));
        assert_eq!(parse_info(r#"{"server":"VI:MP 0.3.1","bannerVersion":"../x"}"#).banner_version, "");
        assert_eq!(parse_info(&format!(r#"{{"server":"VI:MP 0.3.1","vars":{{"sv_projectDesc":"{}"}}}}"#, "d".repeat(900))).description.len(), 400);
        // The region: a two-letter code, UK for GB, or a locale's country.
        let region = |vars: &str| parse_info(&format!(r#"{{"server":"VI:MP 0.3.0","vars":{{{vars}}}}}"#)).region;
        assert_eq!(region(r#""region":"UK""#), "GB");
        assert_eq!(region(r#""region":" de ""#), "DE");
        assert_eq!(region(r#""locale":"en-GB""#), "GB");
        assert_eq!(region(r#""locale":"pt_BR""#), "BR");
        assert_eq!(region(r#""locale":"en""#), "");
        assert_eq!(region(r#""region":"FR","locale":"en-US""#), "FR");
        assert_eq!(region(r#""region":"United Kingdom""#), "");
        assert_eq!(region(r#""region":"<b""#), "");
        assert_eq!(region(r#""tags":"rp""#), "");
        // The mode: a known word in gametype, else in tags; another gametype as it comes.
        let mode = |vars: &str| parse_info(&format!(r#"{{"server":"VI:MP 0.3.0","vars":{{{vars}}}}}"#)).mode;
        assert_eq!(mode(r#""tags":"roleplay, english""#), "rp");
        assert_eq!(mode(r#""tags":"RP,en""#), "rp");
        assert_eq!(mode(r#""tags":"english, drift""#), "");
        assert_eq!(mode(r#""gametype":"Racing","tags":"roleplay""#), "races");
        assert_eq!(mode(r#""gametype":"Freeroam""#), "free");
        assert_eq!(mode(r#""gametype":"Survival","tags":"roleplay""#), "Survival");
        assert_eq!(mode(r#""gametype":"Serious Roleplay""#), "rp");
        assert_eq!(mode(r#""sv_maxClients":"32""#), "");
        // FXServer: its resources, no VI:MP version.
        assert_eq!(parse_info(r#"{"resources":["chat"],"server":"FXServer-master"}"#).version, "");
        assert_eq!(parse_info("not json"), HttpInfo::default());

        let w = parse_players(
            r#"[{"endpoint":"127.0.0.1","id":834,"identifiers":["vimp:ItsLenny"],"name":"ItsLenny","ping":0},
               {"id":2,"name":"  Eva \"the boss\"  ","ping":48},{"id":3,"name":""},{"id":4}]"#,
        );
        assert_eq!(w, Some(vec![("ItsLenny".into(), None), ("Eva \"the boss\"".into(), Some(48))]));
        assert_eq!(parse_players("[]"), Some(vec![]));
        assert_eq!(parse_players(r#"{"error":"not found"}"#), None);
    }

    #[test]
    fn server_players_over_http() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 512];
            let n = s.read(&mut buf).unwrap();
            assert!(String::from_utf8_lossy(&buf[..n]).starts_with("GET /players.json "));
            let body = r#"[{"id":1,"name":"Ana","ping":0}]"#;
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        });
        let got = server_players(&[addr]);
        t.join().unwrap();
        assert_eq!(got.get(&addr), Some(&vec![("Ana".to_string(), None)]));
    }

    #[test]
    fn servers_played_on_before_per_server_keys_are_frozen_the_first_time() {
        let mut cfg = crate::ini::Ini::parse("[recent]\nold.example:7788=1\n");
        assert!(played_before(&mut cfg, "old.example:7788"));
        // A new server goes into `recent` once played on, but never into the list made the first time.
        assert!(!played_before(&mut cfg, "new.example:7788"));
        cfg.set(RECENT, "new.example:7788", "2");
        assert!(!played_before(&mut cfg, "new.example:7788"), "a retry must not count as played on before");
        assert!(played_before(&mut cfg, "OLD.example:7788"));
        assert!(!played_before(&mut cfg, PLAYED_BEFORE_MADE));
        // No history at all: nothing was played on before.
        let mut empty = crate::ini::Ini::parse("");
        assert!(!played_before(&mut empty, "a:1"));
        empty.set(RECENT, "a:1", "1");
        assert!(!played_before(&mut empty, "a:1"));
    }

    #[test]
    fn the_footer_says_each_client_file_in_a_word() {
        assert_eq!(client_part("ready", true), "ready");
        assert_eq!(client_part("installed", true), "ready");
        assert_eq!(client_part("other version", true), "other");
        assert_eq!(client_part("not from this release", false), "changed");
        assert_eq!(client_part("missing", true), "missing");
        assert_eq!(client_part("missing", false), "absent");
    }

    #[test]
    fn only_listed_links_open() {
        assert_eq!(link_url("discord"), Some("https://discord.gg/PAAVfqVw6M"));
        assert_eq!(link_url("fluxer"), Some("https://fluxer.gg/d1mOVKb1"));
        assert_eq!(link_url("github"), Some("https://github.com/VI-MP/VI-MP"));
        assert_eq!(link_url("https://example.com"), None);
        assert_eq!(link_url(""), None);
        assert!(LINKS.iter().all(|(_, url)| url.starts_with("https://")));
    }

    #[test]
    fn manual_addresses() {
        assert_eq!(manual_addr("203.0.113.7", ""), Ok("203.0.113.7:7788".into()));
        assert_eq!(manual_addr(" play.example.com ", "7790"), Ok("play.example.com:7790".into()));
        assert_eq!(manual_addr("10.0.0.2:30120", "7788"), Ok("10.0.0.2:30120".into()));
        assert!(manual_addr("", "7788").is_err());
        assert!(manual_addr("a b", "7788").is_err());
        assert!(manual_addr("x=y", "7788").is_err());
        assert!(manual_addr("10.0.0.2", "70000").is_err());
    }

    #[test]
    fn advanced_host_fields() {
        let m = r#"{"cmd":"host_save","name":"A","port":"7788","max":"32","lan":false,"spawn":"1,2,3","tickHz":"30","range":"600"}"#;
        let (c, bad) = host_cfg_from(m, HostCfg::new("x"));
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!((c.tick_hz, c.range), (30, 600));
        let (_, bad) = host_cfg_from(&m.replace("\"30\"", "\"200\""), HostCfg::new("x"));
        assert!(bad.iter().any(|b| b.starts_with("Tick rate")), "{bad:?}");
    }

    #[test]
    fn settings_are_checked() {
        assert_eq!(check_setting("auto_update", ""), Ok(None));
        assert_eq!(check_setting("name", "  Lu[c]ia=  "), Ok(Some("Lucia".into())));
        assert!(check_setting("larp", "C:\\nowhere").is_err());
        // Graphics and intro movies are the layer's now: the Settings screen no longer takes them.
        for k in OLD_SETTINGS {
            assert!(check_setting(k, "off").is_err(), "{k}");
        }
        // News: on by default (no key), off to stop asking.
        assert_eq!(check_setting("news", "on"), Ok(None));
        assert_eq!(check_setting("news", "off"), Ok(Some("off".into())));
        assert!(check_setting("news", "sometimes").is_err());
        assert_eq!(check_setting("discord", "on"), Ok(None));
        assert_eq!(check_setting("discord", "private"), Ok(Some("private".into())));
        assert_eq!(check_setting("discord", "off"), Ok(Some("off".into())));
        assert!(check_setting("discord", "loud").is_err());
        assert_eq!(check_setting("auto_update", "auto"), Ok(None));
        assert_eq!(check_setting("auto_update", "off"), Ok(Some("off".into())));
        assert!(check_setting("auto_update", "sometimes").is_err());
        assert_eq!(check_setting("update_channel", "stable"), Ok(None));
        assert_eq!(check_setting("update_channel", "beta"), Ok(Some("beta".into())));
        assert!(check_setting("update_channel", "nightly").is_err());
        assert_eq!(check_setting("console", "auto"), Ok(None));
        assert_eq!(check_setting("console", "s"), Ok(Some("s".into())));
        assert_eq!(check_setting("console", "series-x"), Ok(Some("x".into())));
        assert!(check_setting("console", "ps5").is_err());
    }

    #[test]
    fn game_settings_are_checked() {
        assert_eq!(check_game_setting("debug", "0"), Ok("0".into()));
        assert!(check_game_setting("debug", "yes").is_err());
        assert_eq!(check_game_setting("ui_scale", " 1.25 "), Ok("1.25".into()));
        assert!(check_game_setting("ui_scale", "9").is_err());
        assert_eq!(check_game_setting("voice_mode", "open"), Ok("open".into()));
        assert_eq!(check_game_setting("voice_mode", "listen"), Ok("listen".into()));
        assert!(check_game_setting("server", "1").is_err());
        let mic = "{0.0.1.00000000}.{8a3f1c52-07b1-4c1e-9d8e-2a4b6c8d0e1f}";
        assert_eq!(check_game_setting("voice_input_device", mic), Ok(mic.into()));
        assert_eq!(check_game_setting("voice_output_device", ""), Ok("".into()));
        assert!(check_game_setting("voice_input_device", "a\nb").is_err());
        assert_eq!(check_game_setting("trace", ""), Ok("".into()));
        assert_eq!(check_game_setting("trace", "1"), Ok("1".into()));
        assert!(check_game_setting("trace_legacy_log", "").is_err());
        assert_eq!(check_game_setting("car_copies_max", "96"), Ok("96".into()));
        assert!(check_game_setting("car_copies_max", "501").is_err());
        assert!(check_game_setting("car_copies_max", "0").is_err());
        assert!(check_game_setting("car_copies_max", "-1").is_err());
        assert_eq!(check_game_setting("trace_level", "debug"), Ok("debug".into()));
        assert!(check_game_setting("trace_level", "all").is_err());
        assert_eq!(check_game_setting("trace_snapshot_hz", "5"), Ok("5".into()));
        assert!(check_game_setting("trace_snapshot_hz", "50").is_err());
        assert!(check_game_setting("stand_heading_deg", "6").is_ok());
        assert!(check_game_setting("stand_heading_deg", "9999").is_err());
        assert!(check_game_setting("jump_turn_pause_ms", "300").is_ok());
        assert!(check_game_setting("jump_turn_pause_ms", "9999").is_err());
        assert!(check_game_setting("order_budget", "16").is_ok());
        assert!(check_game_setting("order_budget", "999").is_err());
        assert!(check_game_setting("jump_vz_air", "1.2").is_ok());
        assert!(check_game_setting("jump_vz_air", "50").is_err());
        assert!(check_game_setting("jump_vz_air", "0.1").is_err());
        assert!(check_game_setting("duck_drop_m", "0.28").is_ok());
        assert!(check_game_setting("duck_drop_m", "0.05").is_err());
        assert!(check_game_setting("duck_drop_m", "1").is_err());
        assert!(GAME_SETTINGS.iter().all(|(k, d)| check_game_setting(k, d).is_ok()));
        assert_eq!(check_game_setting("chat_lines", "7"), Ok("7".into()));
        assert!(check_game_setting("chat_lines", "0").is_err());
        assert!(check_game_setting("chat_lines_typing", "41").is_err());
        assert_eq!(check_game_setting("chat_key", "enter"), Ok("Enter".into()));
        assert_eq!(check_game_setting("chat_key", "t"), Ok("T".into()));
        assert!(check_game_setting("chat_key", "none").is_err(), "the chat must have a key");
        assert_eq!(check_game_setting("players_key", "f12"), Ok("F12".into()));
        assert!(check_game_setting("players_key", "F25").is_err());
        assert!(check_game_setting("players_key", "F0").is_err());
        assert_eq!(check_game_setting("voice_key", "alt"), Ok("LALT".into()));
        assert_eq!(check_game_setting("voice_key", "CapsLock"), Ok("CAPSLOCK".into()));
        assert_eq!(check_game_setting("map_key", "none"), Ok("none".into()));
        assert_eq!(check_game_setting("map_key", "down"), Ok("DOWN".into()));
        assert!(check_game_setting("point_key", "Space").is_err());
        assert!(check_game_setting("phone_key", "T").is_err(), "not a setting the launcher has");
    }

    #[test]
    fn quick_setup_checks_each_step() {
        let ctx = Ctx { cfg: Ini::parse(""), cfg_path: PathBuf::new() };
        assert!(needs_setup(&ctx, false));
        assert!(!needs_setup(&ctx, true), "a folder set before the quick setup existed");
        assert!(!needs_setup(&Ctx { cfg: Ini::parse("[vimp]\nsetup=done\n"), cfg_path: PathBuf::new() }, false));

        let dir = std::env::temp_dir().join(format!("vimp-setup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin").join("larp.exe"), b"..LARP_NO_MODS..").unwrap();
        let ask = |runtime: &str, larp: &str, game: &str, name: &str| {
            setup_check_json(&ctx, &format!(r#"{{"cmd":"setup_check","seq":7,"runtime":{},"larp":{},"game":{},"name":{}}}"#, jstr(runtime), jstr(larp), jstr(game), jstr(name)))
        };
        let larp = dir.display().to_string();

        // Nothing yet: every step waits, the name too.
        let j = ask("", "", "", "");
        assert!(j.starts_with(r#"{"seq":7,"layer":{"ok":false"#), "{j}");
        assert!(j.contains(r#""name":{"ok":false"#), "{j}");

        // larp's folder: found, its mods folder; no game-dir.txt, so the game is not known yet.
        let j = ask("larp", &larp, "", "Lu[c]ia");
        assert!(j.contains(r#""layer":{"ok":true"#) && j.contains(r#""family":"larp""#), "{j}");
        assert!(j.contains(&jstr(&dir.join("mods").display().to_string())), "{j}");
        assert!(j.contains(r#""game":{"ok":false"#), "{j}");
        assert!(j.contains(r#""value":"Lucia""#), "{j}");

        // The same folder picked as Darner: it says which build it is, for the page to offer.
        let j = ask("darner", &larp, "", "Lucia");
        assert!(j.contains(r#""layer":{"ok":false,"text":"This is a larp folder, not Darner.","other":"larp""#), "{j}");

        // larp's game-dir.txt points at the game: found by itself.
        let game_dir = dir.join("game");
        std::fs::create_dir_all(&game_dir).unwrap();
        std::fs::write(game_dir.join("game_scarlett_master.exe"), b"x").unwrap();
        std::fs::write(dir.join("game-dir.txt"), game_dir.display().to_string()).unwrap();
        let j = ask("", &larp, "", "Lucia");
        assert!(j.contains(r#""game":{"ok":true"#) && j.contains(r#""auto":true"#), "{j}");
        assert!(ask("", &larp, &dir.join("nope.exe").display().to_string(), "Lucia").contains(r#""game":{"ok":false"#));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_page_is_inside() {
        assert!(page_file("/launcher/index.html").is_some());
        assert!(page_file("/assets/fonts/Barlow-Regular.ttf").is_some());
        assert!(page_file("/launcher/locales/en.json").is_some());
        assert!(page_file("/launcher/locales/languages.json").is_some());
        assert!(page_file("/../Cargo.toml").is_none());
    }
}
