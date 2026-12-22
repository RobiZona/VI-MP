//! The server's information over HTTP, in the shape FXServer gives it: `/info.json`,
//! `/players.json` and `/dynamic.json`, on the TCP port of the same number as the game's UDP port.
//! Server lists, launchers and bots written for FiveM read these.
//!
//! VI:MP's own: `/vimp/files.json`, every client file of the started resources by its SHA-256, and
//! `/vimp/file/<sha256>`, one of them: the launcher downloads them into its cache before the game starts. On a
//! server with a password (sv_password) both need it, in an `X-VIMP-Password` header: 401 without it. A request for
//! `/vimp/file/` that asks for it (HTTP/1.1 and `Connection: keep-alive`) keeps its connection: the launcher sends
//! the next requests on it, several ahead (pipelined), so a far server costs one round trip per connection, not one
//! or two per file. Any other answer closes its connection, as before.
//!
//! `/vimp/loadscreen.json` and `/vimp/loadscreen/<sha256>`: the server's loading screen (a resource with FiveM's
//! `loadscreen`), its page and files as they are, and what the page is told of the server before the player is in.
//! 404 when no started resource is one. They need the password too.
//!
//! `/icon.png` and `/banner.png`: the pictures `load_server_icon` and `load_server_banner` name, for the server
//! lists. info.json says only which ones they are (`"iconVersion"`, `"bannerVersion"`: the start of the file's
//! SHA-256), so a list asks for a picture once and again only when that changes.
//!
//! Std only and polled from the server's one thread, never waiting on a connection: a request is answered
//! and closed as soon as it has all come. A file goes out on a thread of its own (a few at once), so a slow
//! download never holds the game's tick.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::FileIndex;
use vimp_proto::sha256;

/// What the answers are made of, taken from the server when a request comes.
#[derive(Debug, Default, Clone)]
pub struct Info {
    pub version: String,
    /// vimp_min_client_version: the oldest game let in ("minClient"), None when any is. `vimp play` reads it to
    /// say so before it opens the game.
    pub min_client: Option<String>,
    pub max: usize,
    /// The server's name (sv_hostname, `set` or `sets`), for the loading screen.
    pub hostname: String,
    /// (id, name)
    pub players: Vec<(u16, String, i64)>,
    pub resources: Vec<String>,
    /// The convars set with `sets` (public by definition), in order.
    pub vars: Vec<(String, String)>,
    /// The chat commands the server answers (Core::chat_commands): "vimpChat".
    pub chat_commands: Vec<String>,
    pub chat_fallback: bool,
    /// The client files (Core::file_index), for `/vimp/files.json` and `/vimp/file/<sha256>`.
    pub files: Arc<FileIndex>,
    /// The streamed files (Core::stream_index), for `/vimp/stream.json` and `/vimp/stream/<sha256>`.
    pub stream: Arc<crate::stream::StreamIndex>,
    /// sv_password: the client files are given only to a request that says it (`X-VIMP-Password`).
    pub password: Option<String>,
    /// `load_server_icon`: the picture at `/icon.png`, and info.json's "iconVersion".
    pub icon: Option<Arc<Picture>>,
    /// `load_server_banner`: the picture at `/banner.png`, and info.json's "bannerVersion".
    pub banner: Option<Arc<Picture>>,
}

/// A picture a server shows of itself in the lists: a PNG that passed its check.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub png: Arc<Vec<u8>>,
    /// The first 12 hex digits of the file's SHA-256: another file, another version.
    pub version: String,
}

/// The largest icon file taken.
pub const ICON_MAX_BYTES: usize = 64 * 1024;
/// An icon's sides, in pixels: square, as FXServer asks (96 there), from 16 to 256.
pub const ICON_SIDES: std::ops::RangeInclusive<u32> = 16..=256;
/// The largest banner file taken.
pub const BANNER_MAX_BYTES: usize = 512 * 1024;
/// A banner's width and height, in pixels; it is also at least twice as wide as it is high.
pub const BANNER_WIDTH: std::ops::RangeInclusive<u32> = 480..=1920;
pub const BANNER_HEIGHT: std::ops::RangeInclusive<u32> = 120..=600;

/// A PNG's width and height, from its signature and first chunk (its length, "IHDR", width, height).
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || png[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] || &png[12..16] != b"IHDR" {
        return None;
    }
    let side = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
    Some((side(16), side(20)))
}

/// Why these bytes are not a server icon, if they are not: it must be a PNG, square, with sides in `ICON_SIDES`
/// and no larger than `ICON_MAX_BYTES`. The launcher makes the same checks on what it is sent.
pub fn check_icon(png: &[u8]) -> Result<(), String> {
    if png.len() > ICON_MAX_BYTES {
        return Err(format!("{} bytes: the most is {ICON_MAX_BYTES}", png.len()));
    }
    let (w, h) = png_size(png).ok_or("not a PNG image")?;
    if w != h || !ICON_SIDES.contains(&w) {
        return Err(format!("{w}x{h}: it must be square, {} to {} pixels a side (96x96 is the usual)", ICON_SIDES.start(), ICON_SIDES.end()));
    }
    Ok(())
}

/// Why these bytes are not a server banner, if they are not: a PNG no larger than `BANNER_MAX_BYTES`, as wide as
/// `BANNER_WIDTH`, as high as `BANNER_HEIGHT`, and at least twice as wide as high. The launcher checks the same.
pub fn check_banner(png: &[u8]) -> Result<(), String> {
    if png.len() > BANNER_MAX_BYTES {
        return Err(format!("{} bytes: the most is {BANNER_MAX_BYTES}", png.len()));
    }
    let (w, h) = png_size(png).ok_or("not a PNG image")?;
    if !BANNER_WIDTH.contains(&w) || !BANNER_HEIGHT.contains(&h) || w < 2 * h {
        return Err(format!(
            "{w}x{h}: it must be {} to {} pixels wide, {} to {} high, and at least twice as wide as high (1280x400 is a good one)",
            BANNER_WIDTH.start(),
            BANNER_WIDTH.end(),
            BANNER_HEIGHT.start(),
            BANNER_HEIGHT.end()
        ));
    }
    Ok(())
}

impl Picture {
    /// A picture from a file's bytes that pass `check`, or why not.
    pub fn new(png: Vec<u8>, check: fn(&[u8]) -> Result<(), String>) -> Result<Picture, String> {
        check(&png)?;
        let version = sha256::hex(&sha256::sha256(&png))[..12].to_string();
        Ok(Picture { png: Arc::new(png), version })
    }

    /// Reads the file `load_server_icon` or `load_server_banner` names (`max`: the most bytes of its kind).
    pub fn load(path: &std::path::Path, max: usize, check: fn(&[u8]) -> Result<(), String>) -> Result<Picture, String> {
        let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        if len > max as u64 {
            return Err(format!("{len} bytes: the most is {max}"));
        }
        Picture::new(std::fs::read(path).map_err(|e| e.to_string())?, check)
    }
}

/// The value of header `name` in a request (its first line skipped), trimmed.
fn header<'a>(req: &'a str, name: &str) -> Option<&'a str> {
    req.lines().skip(1).find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim()))
}

/// Whether two strings are the same, taking as long whichever byte differs (a password compared byte by byte must not
/// say how much of it was right by how fast it answers).
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// Quote a string for one JSON value.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

impl Info {
    fn var(&self, name: &str) -> Option<&str> {
        self.vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The JSON for a request path, or None (404).
    pub fn respond(&self, path: &str) -> Option<String> {
        let path = path.split('?').next().unwrap_or("");
        match path {
            "/info.json" => {
                let res: Vec<String> = self.resources.iter().map(|r| esc(r)).collect();
                let mut vars: Vec<String> = self.vars.iter().map(|(k, v)| format!("{}:{}", esc(k), esc(v))).collect();
                if self.var("sv_maxClients").is_none() {
                    vars.push(format!("\"sv_maxClients\":{}", esc(&self.max.to_string())));
                }
                let cmds: Vec<String> = self.chat_commands.iter().map(|c| esc(c)).collect();
                // Which picture /icon.png is, not the picture: info.json is asked often and stays small. (FXServer
                // also puts the picture here, in base64; nothing of VI:MP's reads it, so it is left out.)
                let icon = self.banner.as_ref().map(|i| format!("\"bannerVersion\":\"{}\",", i.version)).unwrap_or_default()
                    + &self.icon.as_ref().map(|i| format!("\"iconVersion\":\"{}\",", i.version)).unwrap_or_default();
                let min = self.min_client.as_ref().map(|v| format!("\"minClient\":{},", esc(v))).unwrap_or_default();
                let fallback = if self.chat_fallback { "\"commandFallback\":true," } else { "" };
                // FXServer's fields, then VI:MP's chat: the clients' /help lists these commands and sends them here.
                Some(format!(
                    "{{\"enhancedHostSupport\":false,{icon}{min}\"resources\":[{}],\"server\":{},\"vars\":{{{}}},\"version\":0,\"vimpChat\":{{{fallback}\"commands\":[{}]}}}}",
                    res.join(","),
                    esc(&format!("VI:MP {}", self.version)),
                    vars.join(","),
                    cmds.join(",")
                ))
            }
            // The players' addresses are not given out: FXServer also answers a fixed one.
            "/players.json" => {
                let p: Vec<String> = self
                    .players
                    .iter()
                    .map(|(id, name, ping)| {
                        format!(
                            "{{\"endpoint\":\"127.0.0.1\",\"id\":{id},\"identifiers\":[{}],\"name\":{},\"ping\":{ping}}}",
                            esc(&format!("vimp:{name}")),
                            esc(name)
                        )
                    })
                    .collect();
                Some(format!("[{}]", p.join(",")))
            }
            "/vimp/files.json" => Some(self.files.list.clone()),
            "/vimp/loadscreen.json" => self.files.loadscreen.as_ref().map(|ls| {
                format!(
                    "{{\"resource\":{},\"page\":{},\"manual\":{},\"server\":{{\"hostname\":{},\"desc\":{},\"tags\":{},\"players\":{},\"max\":{}}},\"files\":[{}]}}",
                    esc(&ls.resource),
                    esc(&ls.page),
                    ls.manual,
                    esc(self.var("sv_hostname").or(Some(self.hostname.as_str()).filter(|h| !h.is_empty())).unwrap_or("VI:MP")),
                    esc(self.var("sv_projectDesc").unwrap_or("")),
                    esc(self.var("tags").unwrap_or("")),
                    self.players.len(),
                    self.max,
                    ls.files
                )
            }),
            // 404 while nothing is streamed: the launcher then starts the game with no streamed files.
            "/vimp/stream.json" if self.stream.revision.is_some() => Some(self.stream.list.clone()),
            "/dynamic.json" => Some(format!(
                "{{\"clients\":{},\"gametype\":{},\"hostname\":{},\"iv\":\"0\",\"mapname\":{},\"sv_maxclients\":{}}}",
                self.players.len(),
                esc(self.var("gametype").unwrap_or("")),
                esc(self.var("sv_hostname").unwrap_or("VI:MP")),
                esc(self.var("mapname").unwrap_or("")),
                esc(&self.max.to_string())
            )),
            _ => None,
        }
    }
}

/// How long a connection may take to send its request. The request often comes well after the connection:
/// through a TCP proxy or tunnel, or a filter in front of the server, the bytes follow it by a round trip or more.
const REQUEST_WAIT: Duration = Duration::from_secs(2);
/// The most of a request that is read: the request line and the headers.
const MAX_REQUEST: usize = 1024;
/// Connections waiting for their request at once; past it the oldest is dropped (a flood of idle
/// connections can cost answers, never the game's tick or memory).
const MAX_PENDING: usize = 32;
/// New connections taken per poll.
const ACCEPT_PER_POLL: usize = 4;
/// Files going out at once (`/vimp/file/`), counting each kept connection as one; past it a request is answered 503
/// and the launcher tries again. A launcher downloads over up to 6 connections.
const MAX_SENDING: usize = 24;
/// The most requests answered on one kept connection; the last one says `Connection: close`.
const KEEP_ALIVE_REQUESTS: usize = 4096;
/// How long a kept connection may wait for its next request before it is closed.
const KEEP_ALIVE_IDLE: Duration = Duration::from_secs(5);
/// How long writing one file may wait on a reader that does not read.
const FILE_WRITE_WAIT: Duration = Duration::from_secs(20);
static SENDING: AtomicUsize = AtomicUsize::new(0);

/// A connection whose request has not all come yet.
struct Pending {
    s: TcpStream,
    buf: Vec<u8>,
    at: Instant,
}

/// What a connection has sent so far.
enum Request {
    /// Not all of it yet: wait for more.
    Partial,
    /// All of it (or as much as is read), with the request line.
    Done,
    /// Closed or broken before saying anything useful: drop it.
    Gone,
}

impl Pending {
    /// Reads what has come, without waiting.
    fn read(&mut self) -> Request {
        let mut chunk = [0u8; MAX_REQUEST];
        loop {
            let room = MAX_REQUEST - self.buf.len();
            match self.s.read(&mut chunk[..room]) {
                Ok(0) => return if has_line(&self.buf) { Request::Done } else { Request::Gone },
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                    if headers_end(&self.buf) || self.buf.len() >= MAX_REQUEST {
                        return Request::Done;
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Request::Partial,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return Request::Gone,
            }
        }
    }
}

/// The end of the headers (a blank line) has come.
fn headers_end(b: &[u8]) -> bool {
    b.windows(4).any(|w| w == b"\r\n\r\n") || b.windows(2).any(|w| w == b"\n\n")
}

/// The request line has come.
fn has_line(b: &[u8]) -> bool {
    b.contains(&b'\n')
}

/// Where the first request in `b` ends (after its blank line), if it has all come.
fn request_end(b: &[u8]) -> Option<usize> {
    let crlf = b.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
    let lf = b.windows(2).position(|w| w == b"\n\n").map(|i| i + 2);
    match (crlf, lf) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Whether a request asks to keep its connection: HTTP/1.1 and `Connection: keep-alive`.
fn wants_keep_alive(req: &str) -> bool {
    req.lines().next().is_some_and(|l| l.trim_end().ends_with("HTTP/1.1"))
        && header(req, "connection").is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("keep-alive")))
}

/// The method and path of a request's first line.
fn request_line(b: &[u8]) -> (String, String) {
    let req = String::from_utf8_lossy(b);
    let mut first = req.lines().next().unwrap_or("").split_whitespace();
    (first.next().unwrap_or("").to_string(), first.next().unwrap_or("").to_string())
}

pub struct Http {
    listener: TcpListener,
    pending: Vec<Pending>,
}

impl Http {
    pub fn bind(addr: &str) -> std::io::Result<Http> {
        let listener = TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        Ok(Http { listener, pending: Vec::new() })
    }

    /// Takes the new connections and answers those whose request has all come, without ever waiting on one:
    /// a request still on its way is read again on the next polls, for REQUEST_WAIT at most. `info` is
    /// asked once per poll at most, and only when there is something to answer.
    pub fn poll(&mut self, info: impl Fn() -> Info) {
        self.poll_at(Instant::now(), info);
    }

    fn poll_at(&mut self, now: Instant, info: impl Fn() -> Info) {
        let mut info_now: Option<Info> = None;
        self.poll_requests(now, |p| answer(p, &mut info_now, &info));
    }

    pub(crate) fn local_observer(port: u16) -> std::io::Result<(Self, SocketAddr)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        Ok((Self { listener, pending: Vec::new() }, addr))
    }

    pub(crate) fn poll_observer(&mut self, host: &str, mut snapshot: impl FnMut() -> (&'static str, String)) {
        self.poll_requests(Instant::now(), |Pending { mut s, buf, .. }| {
            let (method, path) = request_line(&buf);
            let req = String::from_utf8_lossy(&buf);
            let headers = req.split_once("\r\n\r\n").or_else(|| req.split_once("\n\n")).map(|(h, _)| h);
            // Host validation prevents DNS rebinding; never trust proxy headers. This separate
            // listener never calls Info, file serving or a resource/console handler.
            let local = s.peer_addr().is_ok_and(|a| a.ip().is_loopback()) && headers.is_some_and(|h| {
                let hosts = h.lines().skip(1).filter_map(|l| l.split_once(':'))
                    .filter(|(key, _)| key.trim().eq_ignore_ascii_case("host"));
                let one_host = hosts.map(|(_, value)| value.trim()).eq(std::iter::once(host));
                one_host && ["origin", "forwarded", "x-forwarded-for", "x-forwarded-host"]
                    .into_iter().all(|name| header(h, name).is_none())
            });
            let (status, body) = if local && method == "GET" && path == "/healthz" {
                snapshot()
            } else {
                ("404 Not Found", r#"{"error":"not found"}"#.into())
            };
            let _ = s.set_nonblocking(false);
            let _ = s.set_write_timeout(Some(Duration::from_millis(30)));
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{body}", body.len());
        });
    }

    fn poll_requests(&mut self, now: Instant, mut complete: impl FnMut(Pending)) {
        for _ in 0..ACCEPT_PER_POLL {
            let Ok((s, _)) = self.listener.accept() else { break };
            // Accepted sockets do not take the listener's non-blocking mode everywhere.
            if s.set_nonblocking(true).is_err() {
                continue;
            }
            if self.pending.len() >= MAX_PENDING {
                self.pending.remove(0);
            }
            self.pending.push(Pending { s, buf: Vec::new(), at: now });
        }
        if self.pending.is_empty() {
            return;
        }
        let mut i = 0;
        while i < self.pending.len() {
            let p = &mut self.pending[i];
            let late = now.duration_since(p.at) >= REQUEST_WAIT;
            match p.read() {
                Request::Partial if !late => i += 1,
                // Out of time: answer what has come if the request line is there, else give up on it.
                Request::Partial if has_line(&p.buf) => complete(self.pending.remove(i)),
                Request::Partial | Request::Gone => drop(self.pending.remove(i)),
                Request::Done => complete(self.pending.remove(i)),
            }
        }
    }
}

/// Answers a request and closes its connection.
fn answer(p: Pending, info_now: &mut Option<Info>, info: &impl Fn() -> Info) {
    let Pending { mut s, buf, .. } = p;
    let (method, path) = request_line(&buf);
    let bare = path.split('?').next().unwrap_or("");
    if method == "GET" && bare.starts_with("/vimp/") {
        let need = info_now.get_or_insert_with(info).password.clone().filter(|p| !p.is_empty());
        if let Some(pw) = need {
            let req = String::from_utf8_lossy(&buf);
            if !header(&req, "x-vimp-password").is_some_and(|got| same(got, &pw)) {
                let body = "{\"error\":\"password\"}";
                let _ = s.set_nonblocking(false);
                let _ = s.set_write_timeout(Some(Duration::from_millis(30)));
                let _ = s.write_all(
                    format!(
                        "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
                return;
            }
        }
    }
    if method == "GET" {
        if let Some(hex) = bare.strip_prefix("/vimp/file/") {
            let i = info_now.get_or_insert_with(info);
            if wants_keep_alive(&String::from_utf8_lossy(&buf)) {
                // What came after this request is the start of the next ones (pipelined).
                let rest = request_end(&buf).map_or_else(Vec::new, |e| buf[e..].to_vec());
                let password = i.password.clone().filter(|p| !p.is_empty());
                return keep_sending(s, bare.to_string(), rest, i.files.clone(), password);
            }
            let file = sha256::from_hex(hex).and_then(|h| i.files.by_hash.get(&h).cloned());
            return send_file(s, file, "application/octet-stream");
        }
        if let Some(hex) = bare.strip_prefix("/vimp/loadscreen/") {
            let i = info_now.get_or_insert_with(info);
            let file = sha256::from_hex(hex).and_then(|h| i.files.loadscreen.as_ref().and_then(|ls| ls.by_hash.get(&h).cloned()));
            return send_file(s, file, "application/octet-stream");
        }
        if let Some(hex) = bare.strip_prefix("/vimp/stream/") {
            let file = sha256::from_hex(hex).and_then(|h| info_now.get_or_insert_with(info).stream.by_hash.get(&h).cloned());
            return send_disk_file(s, file);
        }
        // Its pictures are as public as info.json: a list shows a locked server's too.
        if bare == "/icon.png" || bare == "/banner.png" {
            let i = info_now.get_or_insert_with(info);
            let picture = if bare == "/icon.png" { &i.icon } else { &i.banner };
            return send_file(s, picture.as_ref().map(|p| p.png.clone()), "image/png");
        }
    }
    let body = if method == "GET" { info_now.get_or_insert_with(info).respond(&path) } else { None };
    let (status, body) = match body {
        Some(b) => ("200 OK", b),
        None => ("404 Not Found", "{\"error\":\"not found\"}".to_string()),
    };
    // A short wait to write, as before: an answer is small, and a reader that does not read loses it.
    let _ = s.set_nonblocking(false);
    let _ = s.set_write_timeout(Some(Duration::from_millis(30)));
    let _ = s.write_all(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    );
}

/// Sends one client file (404 if there is no such file, 503 when MAX_SENDING are going out), on a thread of its own.
fn send_file(mut s: TcpStream, file: Option<Arc<Vec<u8>>>, kind: &'static str) {
    let head = |status: &str, len: usize, kind: &str| {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {len}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
        )
    };
    let _ = s.set_nonblocking(false);
    let _ = s.set_write_timeout(Some(Duration::from_millis(30)));
    let Some(bytes) = file else {
        let body = "{\"error\":\"not found\"}";
        let _ = s.write_all(format!("{}{body}", head("404 Not Found", body.len(), "application/json")).as_bytes());
        return;
    };
    if SENDING.fetch_add(1, Ordering::SeqCst) >= MAX_SENDING {
        SENDING.fetch_sub(1, Ordering::SeqCst);
        let _ = s.write_all(head("503 Service Unavailable", 0, "text/plain").as_bytes());
        return;
    }
    let spawned = std::thread::Builder::new().name("http-file".into()).spawn(move || {
        let _ = s.set_write_timeout(Some(FILE_WRITE_WAIT));
        if s.write_all(head("200 OK", bytes.len(), kind).as_bytes()).is_ok() {
            let _ = s.write_all(&bytes);
        }
        SENDING.fetch_sub(1, Ordering::SeqCst);
    });
    if spawned.is_err() {
        SENDING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Answers `/vimp/file/` requests on one kept connection, on a thread of its own: `first` (already let through), then
/// each request that follows (`rest` is what already came of them), until one does not ask to keep the connection
/// (it is answered, then the connection closes), asks for anything else, has not the password, or none comes for KEEP_ALIVE_IDLE. The connection counts as one of
/// MAX_SENDING for as long as it is kept. `files` is the index of when it opened: a file a resource restart dropped
/// since is still given, right by its hash, and the game asks for the new one.
fn keep_sending(mut s: TcpStream, first: String, rest: Vec<u8>, files: Arc<FileIndex>, password: Option<String>) {
    let _ = s.set_nonblocking(false);
    if SENDING.fetch_add(1, Ordering::SeqCst) >= MAX_SENDING {
        SENDING.fetch_sub(1, Ordering::SeqCst);
        let _ = s.set_write_timeout(Some(Duration::from_millis(30)));
        let _ = s.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let spawned = std::thread::Builder::new().name("http-files".into()).spawn(move || {
        let _ = s.set_write_timeout(Some(FILE_WRITE_WAIT));
        let _ = s.set_read_timeout(Some(KEEP_ALIVE_IDLE));
        let mut rest = rest;
        let mut path = first;
        let mut keep = true;
        for n in 1..=KEEP_ALIVE_REQUESTS {
            keep &= n < KEEP_ALIVE_REQUESTS;
            let file = path.strip_prefix("/vimp/file/").and_then(sha256::from_hex).and_then(|h| files.by_hash.get(&h).cloned());
            let conn = if keep { "keep-alive" } else { "close" };
            let sent = match file {
                Some(b) => {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: {conn}\r\n\r\n",
                        b.len()
                    );
                    s.write_all(head.as_bytes()).and_then(|_| s.write_all(&b))
                }
                None => {
                    let body = "{\"error\":\"not found\"}";
                    s.write_all(
                        format!(
                            "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: {conn}\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                }
            };
            if sent.is_err() || !keep {
                break;
            }
            let Some(req) = next_request(&mut s, &mut rest) else { break };
            let req = String::from_utf8_lossy(&req).to_string();
            let (method, p) = request_line(req.as_bytes());
            let p = p.split('?').next().unwrap_or("").to_string();
            let allowed = password.as_ref().is_none_or(|pw| header(&req, "x-vimp-password").is_some_and(|got| same(got, pw)));
            if method != "GET" || !p.starts_with("/vimp/file/") || !allowed {
                // Anything else on a kept connection: 401 without the password, else 404, and the connection closes.
                let (status, body) =
                    if allowed { ("404 Not Found", "{\"error\":\"not found\"}") } else { ("401 Unauthorized", "{\"error\":\"password\"}") };
                let _ = s.write_all(
                    format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                        .as_bytes(),
                );
                break;
            }
            keep = wants_keep_alive(&req);
            path = p;
        }
        SENDING.fetch_sub(1, Ordering::SeqCst);
    });
    if spawned.is_err() {
        SENDING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The next whole request on a kept connection: from `rest` (what already came), else read for it, KEEP_ALIVE_IDLE at
/// most. None when the connection closes, goes quiet, or sends a request longer than MAX_REQUEST.
fn next_request(s: &mut TcpStream, rest: &mut Vec<u8>) -> Option<Vec<u8>> {
    let mut chunk = [0u8; MAX_REQUEST];
    loop {
        if let Some(e) = request_end(rest) {
            let tail = rest.split_off(e);
            return Some(std::mem::replace(rest, tail));
        }
        if rest.len() >= MAX_REQUEST {
            return None;
        }
        match s.read(&mut chunk) {
            Ok(0) => return None,
            Ok(n) => rest.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
}

/// Sends one streamed file, read from disk on the sending thread (they can be large), as `send_file` does; 404 if
/// there is no such file or it changed on disk since it was listed.
fn send_disk_file(mut s: TcpStream, file: Option<(std::path::PathBuf, u64)>) {
    let _ = s.set_nonblocking(false);
    let _ = s.set_write_timeout(Some(Duration::from_millis(30)));
    let not_found = |mut s: TcpStream| {
        let body = "{\"error\":\"not found\"}";
        let _ = s.write_all(
            format!(
                "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        );
    };
    let Some((path, size)) = file else { return not_found(s) };
    if SENDING.fetch_add(1, Ordering::SeqCst) >= MAX_SENDING {
        SENDING.fetch_sub(1, Ordering::SeqCst);
        let _ = s.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    let spawned = std::thread::Builder::new().name("http-stream".into()).spawn(move || {
        match std::fs::read(&path) {
            Ok(bytes) if bytes.len() as u64 == size => {
                let _ = s.set_write_timeout(Some(FILE_WRITE_WAIT));
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                );
                if s.write_all(head.as_bytes()).is_ok() {
                    let _ = s.write_all(&bytes);
                }
            }
            _ => not_found(s),
        }
        SENDING.fetch_sub(1, Ordering::SeqCst);
    });
    if spawned.is_err() {
        SENDING.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_documents() {
        let i = Info {
            version: "0.1.0".into(),
            max: 32,
            players: vec![(1, "Ana".into(), 42), (2, "Eva \"the boss\"".into(), 0)],
            resources: vec!["pma-voice".into(), "hello".into()],
            vars: vec![("sv_hostname".into(), "My server".into()), ("tags".into(), "rp, en".into())],
            chat_commands: vec!["passive".into(), "kick".into(), "car".into()],
            ..Default::default()
        };
        assert_eq!(
            i.respond("/info.json").unwrap(),
            r#"{"enhancedHostSupport":false,"resources":["pma-voice","hello"],"server":"VI:MP 0.1.0","vars":{"sv_hostname":"My server","tags":"rp, en","sv_maxClients":"32"},"version":0,"vimpChat":{"commands":["passive","kick","car"]}}"#
        );
        let fallback = Info { chat_fallback: true, ..i.clone() };
        assert!(fallback.respond("/info.json").unwrap().contains(r#""vimpChat":{"commandFallback":true,"commands":["passive""#));
        let min = Info { min_client: Some("0.4.0".into()), ..i.clone() };
        assert!(min.respond("/info.json").unwrap().contains(r#","minClient":"0.4.0","resources":"#));
        assert_eq!(
            i.respond("/players.json?x=1").unwrap(),
            r#"[{"endpoint":"127.0.0.1","id":1,"identifiers":["vimp:Ana"],"name":"Ana","ping":42},{"endpoint":"127.0.0.1","id":2,"identifiers":["vimp:Eva \"the boss\""],"name":"Eva \"the boss\"","ping":0}]"#
        );
        assert_eq!(
            i.respond("/dynamic.json").unwrap(),
            r#"{"clients":2,"gametype":"","hostname":"My server","iv":"0","mapname":"","sv_maxclients":"32"}"#
        );
        assert!(i.respond("/server.cfg").is_none());
    }

    /// Sends `parts` to a fresh server, `gap` apart, after waiting `first` from the connection, polling it
    /// meanwhile as the server's loop does: the answer.
    #[test]
    fn client_files_by_hash() {
        let cr = crate::ClientResource {
            name: "hud".into(),
            files: vec![("hud".into(), "c.lua".into(), b"print(1)".to_vec().into())],
            scripts: vec!["c.lua".into()],
            cached: vec![(sha256::sha256(b"print(1)"), Arc::new(b"print(1)".to_vec()))],
            ..Default::default()
        };
        let files = Arc::new(FileIndex::of(&[cr]));
        let hex = sha256::hex(&sha256::sha256(b"print(1)"));
        assert_eq!(
            Info { files: files.clone(), ..Default::default() }.respond("/vimp/files.json").unwrap(),
            format!(r#"{{"files":[{{"resource":"hud","path":"c.lua","sha256":"{hex}","size":8}}]}}"#)
        );
        let get = |path: String| {
            let mut h = Http::bind("127.0.0.1:0").unwrap();
            let addr = h.listener.local_addr().unwrap();
            let t = std::thread::spawn(move || {
                let mut s = TcpStream::connect(addr).unwrap();
                s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).unwrap();
                out
            });
            for _ in 0..400 {
                h.poll(|| Info { files: files.clone(), ..Default::default() });
                if t.is_finished() {
                    return t.join().unwrap();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("no answer");
        };
        let ok = get(format!("/vimp/file/{hex}"));
        assert!(
            ok.starts_with("HTTP/1.1 200 OK") && ok.contains("application/octet-stream") && ok.ends_with("\r\n\r\nprint(1)"),
            "{ok}"
        );
        assert!(get(format!("/vimp/file/{}", "0".repeat(64))).starts_with("HTTP/1.1 404"));
        assert!(get("/vimp/file/nothex".into()).starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn a_kept_connection_answers_pipelined_requests_in_order() {
        let mk = |name: &str, body: &[u8]| crate::ClientResource {
            name: name.into(),
            files: vec![(name.into(), "c.lua".into(), body.to_vec().into())],
            scripts: vec!["c.lua".into()],
            cached: vec![(sha256::sha256(body), Arc::new(body.to_vec()))],
            ..Default::default()
        };
        let files = Arc::new(FileIndex::of(&[mk("a", b"print(1)"), mk("b", b"print(22)")]));
        let a = sha256::hex(&sha256::sha256(b"print(1)"));
        let b = sha256::hex(&sha256::sha256(b"print(22)"));
        let none = "0".repeat(64);
        let mut h = Http::bind("127.0.0.1:0").unwrap();
        let addr = h.listener.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            let get = |p: &str, keep: bool| {
                format!("GET /vimp/file/{p} HTTP/1.1\r\nHost: x\r\nConnection: {}\r\n\r\n", if keep { "keep-alive" } else { "close" })
            };
            // Three at once, then one more after the first answers: the connection stays until one says close.
            s.write_all((get(&a, true) + &get(&b, true) + &get(&none, true)).as_bytes()).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            s.write_all(get(&a, false).as_bytes()).unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        });
        let mut out = None;
        for _ in 0..400 {
            h.poll(|| Info { files: files.clone(), ..Default::default() });
            if t.is_finished() {
                out = Some(t.join().unwrap());
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let out = out.expect("no answer");
        let answers: Vec<&str> = out.split("HTTP/1.1 ").skip(1).collect();
        assert_eq!(answers.len(), 4, "{out}");
        assert!(answers[0].starts_with("200") && answers[0].contains("Connection: keep-alive") && answers[0].ends_with("print(1)"));
        assert!(answers[1].starts_with("200") && answers[1].ends_with("print(22)"));
        assert!(answers[2].starts_with("404") && answers[2].contains("keep-alive"));
        // A request that does not ask to keep the connection is answered, and closes it.
        assert!(answers[3].starts_with("200") && answers[3].contains("Connection: close") && answers[3].ends_with("print(1)"));
    }

    #[test]
    fn a_kept_connection_still_needs_the_password() {
        let body = b"print(1)";
        let cr = crate::ClientResource {
            name: "a".into(),
            files: vec![("a".into(), "c.lua".into(), body.to_vec().into())],
            scripts: vec!["c.lua".into()],
            cached: vec![(sha256::sha256(body), Arc::new(body.to_vec()))],
            ..Default::default()
        };
        let files = Arc::new(FileIndex::of(&[cr]));
        let hex = sha256::hex(&sha256::sha256(body));
        let mut h = Http::bind("127.0.0.1:0").unwrap();
        let addr = h.listener.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            let ok = format!("GET /vimp/file/{hex} HTTP/1.1\r\nX-VIMP-Password: pw\r\nConnection: keep-alive\r\n\r\n");
            let bad = format!("GET /vimp/file/{hex} HTTP/1.1\r\nConnection: keep-alive\r\n\r\n");
            s.write_all((ok + &bad).as_bytes()).unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        });
        for _ in 0..400 {
            h.poll(|| Info { files: files.clone(), password: Some("pw".into()), ..Default::default() });
            if t.is_finished() {
                let out = t.join().unwrap();
                let answers: Vec<&str> = out.split("HTTP/1.1 ").skip(1).collect();
                assert_eq!(answers.len(), 2, "{out}");
                assert!(answers[0].starts_with("200") && answers[0].ends_with("print(1)"));
                assert!(answers[1].starts_with("401"));
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no answer");
    }

    #[test]
    fn loadscreen_files_go_as_they_are() {
        let page = b"<p>loading</p>".to_vec();
        let cr = crate::ClientResource {
            name: "ls".into(),
            files: vec![
                ("ls".into(), "c.lua".into(), b"print(1)".to_vec().into()),
                ("ls".into(), "html/index.html".into(), page.clone().into()),
                ("ls".into(), crate::manager::LOADSCREEN_FILE.into(), b"html/index.html\nmanual".to_vec().into()),
            ],
            scripts: vec!["c.lua".into()],
            // Sealed in the cache: the loading screen's own list is of the bytes as they are.
            cached: vec![([1; 32], Arc::new(vec![9])), ([2; 32], Arc::new(vec![9])), ([3; 32], Arc::new(vec![9]))],
            ..Default::default()
        };
        let files = Arc::new(FileIndex::of(&[cr]));
        let hex = sha256::hex(&sha256::sha256(&page));
        let info = Info {
            files: files.clone(),
            max: 32,
            players: vec![(1, "a".into(), 0)],
            vars: vec![("sv_hostname".into(), "My \"server\"".into()), ("tags".into(), "rp".into())],
            ..Default::default()
        };
        assert_eq!(
            info.respond("/vimp/loadscreen.json").unwrap(),
            format!(
                r#"{{"resource":"ls","page":"html/index.html","manual":true,"server":{{"hostname":"My \"server\"","desc":"","tags":"rp","players":1,"max":32}},"files":[{{"path":"html/index.html","sha256":"{hex}","size":14}}]}}"#
            )
        );
        assert!(files.loadscreen.as_ref().unwrap().by_hash.contains_key(&sha256::sha256(&page)));
        // The script is not among them.
        assert!(!files.loadscreen.as_ref().unwrap().by_hash.contains_key(&sha256::sha256(b"print(1)")));
        // No loading screen: 404.
        assert!(Info::default().respond("/vimp/loadscreen.json").is_none());
    }

    #[test]
    fn server_icon() {
        // A PNG's first 24 bytes are all the check reads.
        let png = |w: u32, h: u32| {
            let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
            b.extend(w.to_be_bytes());
            b.extend(h.to_be_bytes());
            b
        };
        assert_eq!(check_icon(&png(96, 96)), Ok(()));
        assert_eq!(check_icon(&png(16, 16)).and(check_icon(&png(256, 256))), Ok(()));
        assert!(check_icon(&png(96, 64)).unwrap_err().contains("square"));
        assert!(check_icon(&png(8, 8)).is_err() && check_icon(&png(512, 512)).is_err());
        assert_eq!(check_icon(b"GIF89a.................."), Err("not a PNG image".into()));
        let mut big = png(96, 96);
        big.resize(ICON_MAX_BYTES + 1, 0);
        assert!(check_icon(&big).is_err() && Picture::new(big, check_icon).is_err());

        // The version is the picture's: the same file the same one, another file another.
        let icon = Arc::new(Picture::new(png(96, 96), check_icon).unwrap());
        assert_eq!(icon.version, sha256::hex(&sha256::sha256(&png(96, 96)))[..12]);
        assert_ne!(icon.version, Picture::new(png(64, 64), check_icon).unwrap().version);

        // info.json says which picture, and stays small; without an icon it says nothing of one.
        let with = Info { version: "0.3.0".into(), max: 8, icon: Some(icon.clone()), ..Default::default() };
        let info = with.respond("/info.json").unwrap();
        assert!(info.starts_with(&format!(r#"{{"enhancedHostSupport":false,"iconVersion":"{}","resources":[]"#, icon.version)), "{info}");
        assert!(info.len() < 300, "{info}");
        assert!(!Info::default().respond("/info.json").unwrap().contains("icon"));

        // /icon.png: the file as it is, also on a server with a password; 404 on a server with no icon.
        let get_path = |path: &'static str, info: Info| {
            let mut h = Http::bind("127.0.0.1:0").unwrap();
            let addr = h.listener.local_addr().unwrap();
            let t = std::thread::spawn(move || {
                let mut s = TcpStream::connect(addr).unwrap();
                s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).unwrap();
                let mut out = Vec::new();
                s.read_to_end(&mut out).unwrap();
                out
            });
            for _ in 0..400 {
                h.poll(|| info.clone());
                if t.is_finished() {
                    return t.join().unwrap();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("no answer");
        };
        let get = |info: Info| get_path("/icon.png", info);
        let ok = get(Info { icon: Some(icon.clone()), password: Some("secreto".into()), ..Default::default() });
        let head = String::from_utf8_lossy(&ok[..ok.len() - icon.png.len()]).to_string();
        assert!(head.starts_with("HTTP/1.1 200 OK") && head.contains("Content-Type: image/png") && head.ends_with("\r\n\r\n"), "{head}");
        assert!(ok.ends_with(&icon.png));
        assert!(get(Info::default()).starts_with(b"HTTP/1.1 404"));

        // The banner: wide, within its sizes; its own version in info.json and its own file.
        assert_eq!(check_banner(&png(1280, 400)), Ok(()));
        assert_eq!(check_banner(&png(480, 120)).and(check_banner(&png(1920, 600))), Ok(()));
        assert!(check_banner(&png(600, 400)).unwrap_err().contains("twice as wide"));
        assert!(check_banner(&png(96, 96)).is_err() && check_banner(&png(4000, 400)).is_err() && check_banner(&png(1280, 80)).is_err());
        assert_eq!(check_banner(b"GIF89a.................."), Err("not a PNG image".into()));
        let mut big = png(1280, 400);
        big.resize(BANNER_MAX_BYTES + 1, 0);
        assert!(check_banner(&big).is_err());
        let banner = Arc::new(Picture::new(png(1280, 400), check_banner).unwrap());
        let both = Info { icon: Some(icon.clone()), banner: Some(banner.clone()), ..Default::default() };
        let info = both.respond("/info.json").unwrap();
        assert!(info.contains(&format!(r#""bannerVersion":"{}""#, banner.version)) && info.contains(&format!(r#""iconVersion":"{}""#, icon.version)), "{info}");
        assert!(get_path("/banner.png", both.clone()).ends_with(&banner.png));
        assert!(get_path("/icon.png", both).ends_with(&icon.png));
        assert!(get_path("/banner.png", Info { icon: Some(icon.clone()), ..Default::default() }).starts_with(b"HTTP/1.1 404"));
    }

    #[test]
    fn a_locked_server_gives_its_files_only_with_the_password() {
        let ask = |path: &'static str, pw: Option<&'static str>| {
            let mut h = Http::bind("127.0.0.1:0").unwrap();
            let addr = h.listener.local_addr().unwrap();
            let t = std::thread::spawn(move || {
                let mut s = TcpStream::connect(addr).unwrap();
                let extra = pw.map(|p| format!("X-VIMP-Password: {p}\r\n")).unwrap_or_default();
                s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n{extra}\r\n").as_bytes()).unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).unwrap();
                out
            });
            for _ in 0..400 {
                h.poll(|| Info { password: Some("secreto".into()), ..Default::default() });
                if t.is_finished() {
                    return t.join().unwrap();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("no answer");
        };
        assert!(ask("/vimp/files.json", None).starts_with("HTTP/1.1 401"));
        assert!(ask("/vimp/files.json", Some("otro")).starts_with("HTTP/1.1 401"));
        assert!(ask(&*Box::leak(format!("/vimp/file/{}", "0".repeat(64)).into_boxed_str()), None).starts_with("HTTP/1.1 401"));
        assert!(ask("/vimp/files.json", Some("secreto")).starts_with("HTTP/1.1 200"));
        // FiveM's documents stay open: the server lists show a locked server too.
        assert!(ask("/info.json", None).starts_with("HTTP/1.1 200"));
    }

    fn ask(first: Duration, gap: Duration, parts: &'static [&'static [u8]]) -> String {
        let mut h = Http::bind("127.0.0.1:0").unwrap();
        let addr = h.listener.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).unwrap();
            std::thread::sleep(first);
            for (k, p) in parts.iter().enumerate() {
                if k > 0 {
                    std::thread::sleep(gap);
                }
                s.write_all(p).unwrap();
            }
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        });
        for _ in 0..400 {
            h.poll(|| Info { max: 8, players: vec![(1, "Ana".into(), 0)], ..Default::default() });
            if t.is_finished() {
                return t.join().unwrap();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no answer");
    }

    #[test]
    fn over_a_socket() {
        let out = ask(Duration::ZERO, Duration::ZERO, &[b"GET /dynamic.json HTTP/1.1\r\nHost: x\r\n\r\n"]);
        assert!(out.starts_with("HTTP/1.1 200 OK"), "{out}");
        assert!(out.ends_with(r#""sv_maxclients":"8"}"#), "{out}");
    }

    /// Through a proxy or a tunnel the request follows the connection by a round trip or more: it used to get
    /// a 404 (one read, 30 ms), so launchers showed the player count and no names.
    #[test]
    fn a_request_that_comes_late() {
        let out = ask(Duration::from_millis(300), Duration::ZERO, &[b"GET /players.json HTTP/1.1\r\nHost: x\r\n\r\n"]);
        assert!(out.starts_with("HTTP/1.1 200 OK"), "{out}");
        assert!(out.ends_with(r#""name":"Ana","ping":0}]"#), "{out}");
    }

    #[test]
    fn a_request_in_pieces() {
        let out = ask(Duration::ZERO, Duration::from_millis(100), &[b"GET /play", b"ers.json HTTP/1.0\r\n", b"Host: x\r\n\r\n"]);
        assert!(out.starts_with("HTTP/1.1 200 OK"), "{out}");
        assert!(out.contains(r#""name":"Ana""#), "{out}");
    }

    #[test]
    fn unknown_paths_and_methods_still_404() {
        let out = ask(Duration::ZERO, Duration::ZERO, &[b"GET /server.cfg HTTP/1.1\r\n\r\n"]);
        assert!(out.starts_with("HTTP/1.1 404 Not Found"), "{out}");
        let out = ask(Duration::ZERO, Duration::ZERO, &[b"POST /players.json HTTP/1.1\r\n\r\n"]);
        assert!(out.starts_with("HTTP/1.1 404 Not Found"), "{out}");
    }

    /// Polls until `n` connections are pending (they reach accept() a moment after connect()).
    fn wait_pending(h: &mut Http, now: Instant, n: usize) {
        for _ in 0..200 {
            h.poll_at(now, || panic!("nothing to answer"));
            if h.pending.len() >= n {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{} pending, not {n}", h.pending.len());
    }

    #[test]
    fn a_silent_connection_is_dropped_in_time() {
        let mut h = Http::bind("127.0.0.1:0").unwrap();
        let addr = h.listener.local_addr().unwrap();
        let mut c = TcpStream::connect(addr).unwrap();
        let t0 = Instant::now();
        wait_pending(&mut h, t0, 1);
        h.poll_at(t0 + REQUEST_WAIT - Duration::from_millis(1), || panic!("nothing to answer"));
        assert_eq!(h.pending.len(), 1);
        h.poll_at(t0 + REQUEST_WAIT, || panic!("nothing to answer"));
        assert_eq!(h.pending.len(), 0);
        // Closed without an answer.
        c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut out = Vec::new();
        let _ = c.read_to_end(&mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn idle_connections_are_capped() {
        let mut h = Http::bind("127.0.0.1:0").unwrap();
        let addr = h.listener.local_addr().unwrap();
        let t0 = Instant::now();
        let _idle: Vec<TcpStream> = (0..MAX_PENDING + 5).map(|_| TcpStream::connect(addr).unwrap()).collect();
        for _ in 0..100 {
            h.poll_at(t0, || panic!("nothing to answer"));
            assert!(h.pending.len() <= MAX_PENDING);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(h.pending.len(), MAX_PENDING);
    }
}
