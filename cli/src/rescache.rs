//! The resource cache: a server's client files, downloaded by the launcher before the game starts, so the player
//! enters with them in place instead of waiting on the in-game load screen.
//!
//! A VI:MP server lists its client files with their SHA-256 at `/vimp/files.json` and sends each at
//! `/vimp/file/<sha256>`, over HTTP on the game's port (server/src/http.rs). Files are kept by their hash in
//! `%LOCALAPPDATA%\ViMP\cache\files\<first two hex digits>\<sha256>`: the same file of two servers is kept once, and
//! a file is taken only when its bytes give its name back. The game (vimp.asi, client/filecache.h) reads the same
//! folder: the server sends it the hashes (blob::KIND_FILE_REF) and it asks only for the files it does not find.
//!
//! The files come over up to CONNECTIONS connections at once. A server that keeps its connections
//! (`Connection: keep-alive`, server/src/http.rs) gets up to AHEAD requests ahead on each (pipelined), so a far server
//! costs about one round trip per connection instead of one or two per file; an older one closes each connection after
//! one file and gets them over fresh connections, still several at once.
//!
//! An older server answers 404 to `/vimp/files.json`: nothing is downloaded and the game gets the files as before.
//! A server with a password answers 401 unless the request says it (`X-VIMP-Password`), as the game's HELLO does.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

use vimp_proto::sha256;

use crate::update::Json;

/// The largest file the game takes (proto blob::MAX_BLOB) and the most it keeps of one server (script_guard.h).
const MAX_FILE: u64 = 4 << 20;
const MAX_TOTAL: u64 = 256 << 20;
/// The most files of one server.
const MAX_FILES: usize = 64 * 1024;
/// Past this the cache drops the files used longest ago (`trim`).
const KEEP_BYTES: u64 = 2 << 30;

const CONNECT_WAIT: Duration = Duration::from_secs(3);
const READ_WAIT: Duration = Duration::from_secs(20);
/// Tries for a file the server cuts off or answers wrong.
const TRIES: u32 = 4;
/// Tries for a file the server answers 503 (busy sending to other players), a second apart at most.
const BUSY_TRIES: u32 = 40;
/// Connections at once (the server sends on 24 at most, 8 for a server before 0.3.6).
const CONNECTIONS: usize = 6;
/// Requests sent ahead on a connection the server keeps.
const AHEAD: usize = 8;

/// One client file a server lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub resource: String,
    pub path: String,
    pub sha: [u8; 32],
    pub size: u64,
}

/// What a download did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Done {
    /// Entries the server lists, including any aliases that share the same bytes.
    pub files: usize,
    /// Unique cache files downloaded on this pass.
    pub fetched: usize,
    /// Unique cache files the server no longer offers, normally because a resource restarted.
    pub changed: usize,
    pub bytes: u64,
    /// The server lists no files (`/vimp/files.json` answered 404: an older server).
    pub unsupported: bool,
}

/// The cache folder: VIMP_CACHE_DIR, else `%LOCALAPPDATA%\ViMP\cache\files` (beside the temp folder elsewhere).
pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("VIMP_CACHE_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("ViMP").join("cache").join("files")
}

/// Where a file of hash `sha` is kept.
pub fn path_of(dir: &Path, sha: &[u8; 32]) -> PathBuf {
    let hex = sha256::hex(sha);
    dir.join(&hex[..2]).join(hex)
}

/// Whether the cache has this file, whole and right. A wrong one (cut short, changed) is removed.
fn have(dir: &Path, f: &Listed) -> bool {
    let p = path_of(dir, &f.sha);
    match std::fs::metadata(&p) {
        Ok(m) if m.len() == f.size => {}
        Ok(_) => {
            let _ = std::fs::remove_file(&p);
            return false;
        }
        Err(_) => return false,
    }
    match std::fs::read(&p) {
        Ok(b) if sha256::sha256(&b) == f.sha => {
            touch(&p);
            true
        }
        _ => {
            let _ = std::fs::remove_file(&p);
            false
        }
    }
}

/// Marks a file as just used (its modified time), for `trim`.
fn touch(p: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().append(true).open(p) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// Writes a file into the cache: to a temporary name first, so a half-written file is never taken.
pub fn put(dir: &Path, sha: &[u8; 32], bytes: &[u8]) -> std::io::Result<()> {
    let p = path_of(dir, sha);
    std::fs::create_dir_all(p.parent().unwrap_or(dir))?;
    let tmp = p.with_extension(format!("part{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, &p).or_else(|e| {
        let _ = std::fs::remove_file(&tmp);
        if p.is_file() { Ok(()) } else { Err(e) }
    })
}

/// `/vimp/files.json` into its files; None when it is not such a list.
pub fn parse_list(body: &str) -> Option<Vec<Listed>> {
    let j = Json::parse(body.trim())?;
    let Some(Json::Arr(a)) = j.get("files") else { return None };
    let mut out = Vec::new();
    for f in a.iter().take(MAX_FILES) {
        let (Some(resource), Some(path), Some(sha), Some(size)) =
            (f.str("resource"), f.str("path"), f.str("sha256").and_then(sha256::from_hex), f.num("size"))
        else {
            continue;
        };
        if !(0.0..=MAX_FILE as f64).contains(&size) {
            continue;
        }
        out.push(Listed { resource: resource.to_string(), path: path.to_string(), sha, size: size as u64 });
    }
    Some(out)
}

/// An HTTP GET: the status and, for a 200, the body (at most `max` bytes).
pub(crate) fn get(a: &SocketAddr, path: &str, password: Option<&str>, max: u64) -> Result<(u16, Vec<u8>), String> {
    // A password on more than one line would end the headers: it cannot be right anyway.
    let pw = match password.filter(|p| !p.is_empty()) {
        Some(p) if p.contains(['\r', '\n']) => return Ok((401, Vec::new())),
        Some(p) => format!("X-VIMP-Password: {p}\r\n"),
        None => String::new(),
    };
    let mut s = TcpStream::connect_timeout(a, CONNECT_WAIT).map_err(|e| format!("cannot reach {a}: {e}"))?;
    let _ = s.set_read_timeout(Some(READ_WAIT));
    let _ = s.set_write_timeout(Some(CONNECT_WAIT));
    s.write_all(format!("GET {path} HTTP/1.0\r\nHost: vimp\r\n{pw}Connection: close\r\n\r\n").as_bytes())
        .map_err(|e| format!("{a}: {e}"))?;
    let mut buf = Vec::new();
    s.take(max + 4096).read_to_end(&mut buf).map_err(|e| format!("{a}{path}: {e}"))?;
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| format!("{a}{path}: no answer"))?;
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let status: u16 = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let body = buf.split_off(end + 4);
    if status == 200 {
        let len = head
            .lines()
            .find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length")))
            .and_then(|(_, v)| v.trim().parse::<usize>().ok());
        if len.is_some_and(|n| n != body.len()) {
            return Err(format!("{a}{path}: cut off ({} of {} bytes)", body.len(), len.unwrap_or(0)));
        }
    }
    Ok((status, body))
}

/// Downloads the server's client files that the cache does not have. `progress` is told, as each file is asked for and
/// at the end, the bytes done of the bytes to fetch and the file (resource/path); it is called on this thread.
pub fn fetch(
    a: &SocketAddr,
    password: Option<&str>,
    dir: &Path,
    mut progress: impl FnMut(u64, u64, &str),
) -> Result<Done, String> {
    let (status, body) = get(a, "/vimp/files.json", password, 16 << 20)?;
    if status == 404 {
        return Ok(Done { unsupported: true, ..Default::default() });
    }
    if status == 401 {
        return Err("the server's password is not right".into());
    }
    if status != 200 {
        return Err(format!("{a}: the file list answered {status}"));
    }
    let list = parse_list(&String::from_utf8_lossy(&body)).ok_or_else(|| format!("{a}: the file list is not readable"))?;
    let mut done = Done { files: list.len(), ..Default::default() };
    // The same file twice (two resources share it) is fetched once.
    let mut todo: Vec<&Listed> = Vec::new();
    for f in &list {
        if !todo.iter().any(|t| t.sha == f.sha) && !have(dir, f) {
            todo.push(f);
        }
    }
    let total: u64 = todo.iter().map(|f| f.size).sum();
    if total > MAX_TOTAL {
        return Err(format!("{a}: its files are over {} MB", MAX_TOTAL >> 20));
    }
    let shared = Shared {
        queue: Mutex::new(todo.iter().map(|&f| Job { f, tries: 0, busy: 0, last: String::new() }).collect()),
        stop: AtomicBool::new(false),
        keeps: AtomicBool::new(false),
    };
    let mut failed: Option<String> = None;
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        for _ in 0..CONNECTIONS.min(todo.len()) {
            let (tx, shared) = (tx.clone(), &shared);
            scope.spawn(move || download(a, password, dir, shared, tx));
        }
        drop(tx);
        for ev in rx {
            match ev {
                Ev::Asked(f) => progress(done.bytes, total, &format!("{}/{}", f.resource, f.path)),
                Ev::Got(n) => {
                    done.fetched += 1;
                    done.bytes += n;
                }
                Ev::Changed => done.changed += 1,
                Ev::Failed(e) => {
                    failed.get_or_insert(e);
                }
            }
        }
    });
    if let Some(e) = failed {
        return Err(e);
    }
    progress(done.bytes, total, "");
    trim(dir, KEEP_BYTES);
    Ok(done)
}

/// A file to download, and how its tries went.
struct Job<'a> {
    f: &'a Listed,
    tries: u32,
    busy: u32,
    last: String,
}

/// What the download threads share: the files left, whether to stop (one failed), and whether the server keeps its
/// connections (learnt from its first answer that says so).
struct Shared<'a> {
    queue: Mutex<VecDeque<Job<'a>>>,
    stop: AtomicBool,
    keeps: AtomicBool,
}

impl<'a> Shared<'a> {
    fn take(&self) -> Option<Job<'a>> {
        if self.stop.load(Ordering::SeqCst) {
            return None;
        }
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
    }

    /// Puts jobs back at the front, in order, for the next connection.
    fn give_back(&self, jobs: impl DoubleEndedIterator<Item = Job<'a>>) {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        for j in jobs.rev() {
            q.push_front(j);
        }
    }
}

/// What a download thread tells `fetch`.
enum Ev<'a> {
    Asked(&'a Listed),
    Got(u64),
    Changed,
    Failed(String),
}

/// One download thread: takes files off the queue and fetches them over its connection, opening another when the
/// server closes it or it breaks. A file that failed is put back with one more try; past its tries the whole download
/// stops with its error.
fn download<'a>(a: &SocketAddr, password: Option<&str>, dir: &Path, sh: &Shared<'a>, tx: mpsc::Sender<Ev<'a>>) {
    // A failed try: back in the queue, or the end of the download.
    let retry = |mut j: Job<'a>, why: String| {
        j.tries += 1;
        j.last = why;
        if j.tries >= TRIES {
            sh.stop.store(true, Ordering::SeqCst);
            let _ = tx.send(Ev::Failed(j.last));
        } else {
            std::thread::sleep(Duration::from_millis(300 * j.tries as u64));
            sh.give_back(std::iter::once(j));
        }
    };
    while let Some(first) = sh.take() {
        let mut c = match Conn::open(a) {
            Ok(c) => c,
            Err(e) => {
                retry(first, e);
                continue;
            }
        };
        let mut out: VecDeque<Job<'a>> = VecDeque::new();
        let mut next = Some(first);
        loop {
            let ahead = if sh.keeps.load(Ordering::SeqCst) { AHEAD } else { 1 };
            while out.len() < ahead {
                let Some(j) = next.take().or_else(|| sh.take()) else { break };
                let _ = tx.send(Ev::Asked(j.f));
                // A request that cannot be written shows as a broken answer below.
                let _ = c.ask(&format!("/vimp/file/{}", sha256::hex(&j.f.sha)), password);
                out.push_back(j);
            }
            let Some(mut j) = out.pop_front() else { return };
            let name = format!("{}/{}", j.f.resource, j.f.path);
            let (status, keep, body) = match c.answer(MAX_FILE) {
                Ok(r) => r,
                Err(e) => {
                    sh.give_back(out.drain(..));
                    retry(j, e);
                    break;
                }
            };
            if keep {
                sh.keeps.store(true, Ordering::SeqCst);
            }
            match status {
                200 if sha256::sha256(&body) == j.f.sha => {
                    if let Err(e) = put(dir, &j.f.sha, &body) {
                        sh.stop.store(true, Ordering::SeqCst);
                        let _ = tx.send(Ev::Failed(format!("cannot write the cache ({}): {e}", dir.display())));
                        return;
                    }
                    let _ = tx.send(Ev::Got(body.len() as u64));
                }
                200 => {
                    sh.give_back(out.drain(..));
                    retry(j, format!("{name}: the server sent other bytes than it listed"));
                    break;
                }
                // Gone since the list (the resource restarted): the game gets the new one.
                404 => {
                    let _ = tx.send(Ev::Changed);
                }
                // Busy sending to others: wait and ask again, more patiently than for a broken answer.
                503 => {
                    j.busy += 1;
                    if j.busy >= BUSY_TRIES {
                        sh.stop.store(true, Ordering::SeqCst);
                        let _ = tx.send(Ev::Failed(format!("{name}: the server answered 503")));
                        return;
                    }
                    sh.give_back(out.drain(..));
                    std::thread::sleep(Duration::from_millis((250 * j.busy as u64).min(1000)));
                    sh.give_back(std::iter::once(j));
                    break;
                }
                s => {
                    sh.give_back(out.drain(..));
                    retry(j, format!("{name}: the server answered {s}"));
                    break;
                }
            }
            if !keep {
                // The server closed this connection: what was asked ahead goes to the next one.
                sh.give_back(out.drain(..));
                break;
            }
        }
    }
}

/// A connection for client files, kept open when the server agrees.
struct Conn {
    s: TcpStream,
    /// What has come and is not read yet.
    buf: Vec<u8>,
}

impl Conn {
    fn open(a: &SocketAddr) -> Result<Conn, String> {
        let s = TcpStream::connect_timeout(a, CONNECT_WAIT).map_err(|e| format!("cannot reach {a}: {e}"))?;
        let _ = s.set_read_timeout(Some(READ_WAIT));
        let _ = s.set_write_timeout(Some(READ_WAIT));
        let _ = s.set_nodelay(true);
        Ok(Conn { s, buf: Vec::new() })
    }

    /// Sends a GET that asks to keep the connection.
    fn ask(&mut self, path: &str, password: Option<&str>) -> std::io::Result<()> {
        let pw = match password.filter(|p| !p.is_empty() && !p.contains(['\r', '\n'])) {
            Some(p) => format!("X-VIMP-Password: {p}\r\n"),
            None => String::new(),
        };
        self.s.write_all(format!("GET {path} HTTP/1.1\r\nHost: vimp\r\n{pw}Connection: keep-alive\r\n\r\n").as_bytes())
    }

    /// The next answer: its status, whether the server keeps the connection after it, and its body (at most `max`).
    /// A kept connection needs a Content-Length; without one the body runs to the end of the connection.
    fn answer(&mut self, max: u64) -> Result<(u16, bool, Vec<u8>), String> {
        let mut chunk = [0u8; 64 * 1024];
        let end = loop {
            if let Some(i) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            if self.buf.len() > 16 * 1024 {
                return Err("an answer with no end to its headers".into());
            }
            match self.s.read(&mut chunk) {
                Ok(0) => return Err("the server closed the connection".into()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("no answer: {e}")),
            }
        };
        let head = String::from_utf8_lossy(&self.buf[..end]).to_string();
        self.buf.drain(..end + 4);
        let status: u16 = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        let field = |name: &str| {
            head.lines().skip(1).find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()))
        };
        let len = field("content-length").and_then(|v| v.parse::<u64>().ok());
        let keep = len.is_some() && field("connection").is_some_and(|v| v.eq_ignore_ascii_case("keep-alive"));
        match len {
            Some(n) if n > max => Err(format!("an answer of {n} bytes, over {max}")),
            Some(n) => {
                let n = n as usize;
                while self.buf.len() < n {
                    match self.s.read(&mut chunk) {
                        Ok(0) => return Err(format!("cut off ({} of {n} bytes)", self.buf.len())),
                        Ok(k) => self.buf.extend_from_slice(&chunk[..k]),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => return Err(format!("cut off: {e}")),
                    }
                }
                let rest = self.buf.split_off(n);
                Ok((status, keep, std::mem::replace(&mut self.buf, rest)))
            }
            None => {
                let mut body = std::mem::take(&mut self.buf);
                let room = (max + 1).saturating_sub(body.len() as u64);
                (&mut self.s).take(room).read_to_end(&mut body).map_err(|e| format!("cut off: {e}"))?;
                Ok((status, false, body))
            }
        }
    }
}

/// Keeps the cache under `keep` bytes, dropping the files used longest ago.
pub fn trim(dir: &Path, keep: u64) {
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    let Ok(subs) = std::fs::read_dir(dir) else { return };
    for sub in subs.flatten() {
        let Ok(rd) = std::fs::read_dir(sub.path()) else { continue };
        for e in rd.flatten() {
            if let Ok(m) = e.metadata() {
                if m.is_file() {
                    files.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()));
                }
            }
        }
    }
    let mut sum: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, p) in files {
        if sum <= keep {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            sum -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vimp-rescache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// A tiny server: answers each request with `answer(path)` as (status, body), `n` requests.
    fn serve(n: usize, answer: impl Fn(&str) -> (u16, Vec<u8>) + Send + 'static) -> SocketAddr {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for s in l.incoming().take(n) {
                let mut s = s.unwrap();
                let mut buf = [0u8; 1024];
                let k = s.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..k]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                let (st, body) = answer(&path);
                let _ = s.write_all(format!("HTTP/1.1 {st} X\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes());
                let _ = s.write_all(&body);
            }
        });
        a
    }

    fn list_of(files: &[(&str, &[u8])]) -> String {
        let items: Vec<String> = files
            .iter()
            .map(|(p, b)| {
                format!(r#"{{"resource":"hud","path":"{p}","sha256":"{}","size":{}}}"#, sha256::hex(&sha256::sha256(b)), b.len())
            })
            .collect();
        format!(r#"{{"files":[{}]}}"#, items.join(","))
    }

    #[test]
    fn downloads_what_is_missing_then_nothing() {
        let d = tmp("fetch");
        let files: Vec<(&str, &[u8])> = vec![("a.lua", b"A = 1"), ("b.lua", b"B = 2"), ("same.lua", b"A = 1")];
        let list = list_of(&files);
        let answer = move |p: &str| {
            if p == "/vimp/files.json" {
                return (200, list.clone().into_bytes());
            }
            for (_, b) in [("a", b"A = 1"), ("b", b"B = 2")] {
                if p == format!("/vimp/file/{}", sha256::hex(&sha256::sha256(b))) {
                    return (200, b.to_vec());
                }
            }
            (404, vec![])
        };
        let a = serve(3, answer.clone());
        let mut seen = Vec::new();
        let done = fetch(&a, None, &d, |x, t, n| seen.push((x, t, n.to_string()))).unwrap();
        assert_eq!(done, Done { files: 3, fetched: 2, changed: 0, bytes: 10, unsupported: false });
        // Asked for in any order (several connections), then the end.
        let mut names: Vec<String> = seen.iter().map(|(_, _, n)| n.clone()).collect();
        names.sort();
        assert_eq!(names, vec![String::new(), "hud/a.lua".to_string(), "hud/b.lua".to_string()]);
        assert_eq!(seen.last().unwrap(), &(10, 10, String::new()));
        assert_eq!(std::fs::read(path_of(&d, &sha256::sha256(b"B = 2"))).unwrap(), b"B = 2");
        // Again: all of it is in the cache, only the list is asked for.
        let a = serve(1, answer);
        assert_eq!(fetch(&a, None, &d, |_, _, _| {}).unwrap().fetched, 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_server_that_keeps_its_connections_gets_requests_ahead() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let d = tmp("keep");
        let bodies: Vec<Vec<u8>> = (0..40).map(|i| format!("file {i}").into_bytes()).collect();
        let names: Vec<String> = (0..40).map(|i| format!("f{i}.lua")).collect();
        let list = list_of(&names.iter().zip(&bodies).map(|(n, b)| (n.as_str(), b.as_slice())).collect::<Vec<_>>());
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        let conns = Arc::new(AtomicUsize::new(0));
        let counted = conns.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { break };
                counted.fetch_add(1, Ordering::SeqCst);
                let (list, bodies) = (list.clone(), bodies.clone());
                std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        let Some(e) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                            match s.read(&mut chunk) {
                                Ok(0) | Err(_) => return,
                                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                            }
                            continue;
                        };
                        let req = String::from_utf8_lossy(&buf[..e]).to_string();
                        buf.drain(..e + 4);
                        let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                        let body = if path == "/vimp/files.json" {
                            list.clone().into_bytes()
                        } else {
                            bodies.iter().find(|b| path.ends_with(&sha256::hex(&sha256::sha256(b)))).cloned().unwrap_or_default()
                        };
                        let keep = req.contains("Connection: keep-alive");
                        let conn = if keep { "keep-alive" } else { "close" };
                        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: {conn}\r\n\r\n", body.len()).as_bytes());
                        let _ = s.write_all(&body);
                        if !keep {
                            return;
                        }
                    }
                });
            }
        });
        let done = fetch(&a, None, &d, |_, _, _| {}).unwrap();
        assert_eq!((done.fetched, done.changed), (40, 0));
        // The list's own connection, then at most one per download thread.
        assert!(conns.load(Ordering::SeqCst) <= 1 + CONNECTIONS, "{} connections", conns.load(Ordering::SeqCst));
        assert_eq!(std::fs::read(path_of(&d, &sha256::sha256(b"file 7"))).unwrap(), b"file 7");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn reload_during_prefetch_does_not_report_a_complete_cache() {
        let d = tmp("reload");
        let old = sha256::sha256(b"retired file");
        let keep = sha256::sha256(b"still available");
        let path = format!("/vimp/file/{}", sha256::hex(&old));
        let list = list_of(&[("old", b"retired file"), ("keep", b"still available"), ("alias", b"retired file")]);
        let a = serve(3, move |what| {
            if what == "/vimp/files.json" {
                (200, list.as_bytes().to_vec())
            } else if what == path {
                (404, Vec::new())
            } else {
                (200, b"still available".to_vec())
            }
        });
        let result = fetch(&a, None, &d, |_, _, _| {}).unwrap();
        assert_eq!((result.fetched, result.changed, result.bytes), (1, 1, 15));
        assert!(!result.unsupported);
        assert!(!path_of(&d, &old).exists());
        assert_eq!(std::fs::read(path_of(&d, &keep)).unwrap(), b"still available");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn restart_after_a_retry_still_defers_the_missing_file() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let d = tmp("reload-retry");
        let list = list_of(&[("old", b"retired file")]);
        let tries = AtomicUsize::new(0);
        let a = serve(3, move |what| {
            if what == "/vimp/files.json" {
                (200, list.as_bytes().to_vec())
            } else if tries.fetch_add(1, Ordering::Relaxed) == 0 {
                (503, Vec::new())
            } else {
                (404, Vec::new())
            }
        });
        let done = fetch(&a, None, &d, |_, _, _| {}).unwrap();
        assert_eq!((done.fetched, done.changed, done.bytes), (0, 1, 0));
        assert!(!path_of(&d, &sha256::sha256(b"retired file")).exists());
    }

    #[test]
    fn a_wrong_file_is_not_kept_and_an_older_server_is_left_alone() {
        let d = tmp("wrong");
        let list = list_of(&[("a.lua", b"A = 1")]);
        let a = serve(1 + TRIES as usize, move |p| {
            if p == "/vimp/files.json" { (200, list.clone().into_bytes()) } else { (200, b"evil".to_vec()) }
        });
        assert!(fetch(&a, None, &d, |_, _, _| {}).unwrap_err().contains("other bytes"));
        assert!(!path_of(&d, &sha256::sha256(b"A = 1")).exists());
        let a = serve(1, |_| (404, vec![]));
        assert!(fetch(&a, None, &d, |_, _, _| {}).unwrap().unsupported);
        let a = serve(1, |_| (401, vec![]));
        assert!(fetch(&a, Some("wrong"), &d, |_, _, _| {}).unwrap_err().contains("password"));
        // A cached file that went bad is dropped and not taken.
        let f = Listed { resource: "hud".into(), path: "a.lua".into(), sha: sha256::sha256(b"A = 1"), size: 5 };
        put(&d, &f.sha, b"A = 2").unwrap();
        assert!(!have(&d, &f));
        assert!(!path_of(&d, &f.sha).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_list_skips_what_it_cannot_take() {
        let ok = sha256::hex(&sha256::sha256(b"x"));
        let body = format!(
            r#"{{"files":[{{"resource":"r","path":"p","sha256":"{ok}","size":1}},{{"resource":"r","path":"q","sha256":"zz","size":1}},{{"resource":"r","path":"big","sha256":"{ok}","size":99999999}}]}}"#
        );
        let l = parse_list(&body).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].path, "p");
        assert!(parse_list("[]").is_none());
    }

    #[test]
    fn trim_drops_the_oldest() {
        let d = tmp("trim");
        let old = sha256::sha256(b"old");
        put(&d, &old, &[0u8; 100]).unwrap();
        let p = path_of(&d, &old);
        let f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000)).unwrap();
        put(&d, &sha256::sha256(b"new"), &[0u8; 100]).unwrap();
        trim(&d, 150);
        assert!(!p.exists());
        assert!(path_of(&d, &sha256::sha256(b"new")).exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
