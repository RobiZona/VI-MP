//! The server's loading screen (a resource with FiveM's `loadscreen`): downloaded by `vimp play` before the game
//! starts, so the game shows it from the first moment of the join, before the server lets the player in and its
//! resources start (client/loadscreen.h).
//!
//! The server lists it at `/vimp/loadscreen.json` (resource, page, `manual`, what the page is told of the server, and
//! the files with their SHA-256) and sends each file at `/vimp/loadscreen/<sha256>`, as it is (server/src/http.rs).
//! The launcher lays them out in `%LOCALAPPDATA%\ViMP\cache\loadscreen\<server key>\`:
//!
//! - `files\<path>`: the page's files under their own paths;
//! - `loadscreen.txt`: the resource, the page and `manual` or `auto`, one a line;
//! - `server.json`: the first message the page gets (`{"type":"vimpServer", hostname, desc, tags, players, max}`);
//!
//! and hands the folder to the game (VIMP_LOADSCREEN_DIR). A server without one (or an older server) answers 404:
//! its folder is removed and the game starts without; VI:MP's own join screen shows the join as before.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use vimp_proto::sha256;

use crate::rescache;
use crate::update::Json;

const MAX_FILE: u64 = 4 << 20;
const MAX_TOTAL: u64 = 32 << 20;
const MAX_FILES: usize = 256;
const TRIES: u32 = 3;

/// `%LOCALAPPDATA%\ViMP\cache\loadscreen` (VIMP_LOADSCREEN_CACHE overrides it).
pub fn base() -> PathBuf {
    if let Some(d) = std::env::var_os("VIMP_LOADSCREEN_CACHE").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    local.join("ViMP").join("cache").join("loadscreen")
}

/// A server's folder: a short key of its address.
pub fn dir_for(base: &Path, server: &str) -> PathBuf {
    let h = sha256::sha256(server.trim().to_ascii_lowercase().as_bytes());
    base.join(&sha256::hex(&h)[..16])
}

/// One file of the page.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub path: String,
    pub sha: [u8; 32],
    pub size: u64,
}

/// What `/vimp/loadscreen.json` says.
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    pub resource: String,
    pub page: String,
    pub manual: bool,
    /// The first message the page gets, JSON.
    pub message: String,
    pub files: Vec<File>,
}

/// A resource's name as the game takes it (client/script_guard.h, validResourceName).
fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// A path inside the folder: relative, of plain parts, no `..`.
fn path_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 200
        && !p.starts_with(['/', '\\'])
        && !p.contains(':')
        && p.split(['/', '\\']).all(|part| !part.is_empty() && part != "." && part != ".." && !part.starts_with("__vimp_"))
        && p.bytes().all(|b| b >= 0x20 && !b"<>\"|?*".contains(&b))
}

/// A JSON string.
fn json_str(s: &str) -> String {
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

/// `/vimp/loadscreen.json` into its list. Err when it is not one, or names a file this launcher will not take.
pub fn parse_list(body: &str, server: &str) -> Result<List, String> {
    let j = Json::parse(body.trim()).ok_or("the loading screen's list is not readable")?;
    let resource = j.str("resource").filter(|r| name_ok(r)).ok_or("the loading screen has no good resource name")?;
    let page = j.str("page").map(|p| p.trim_start_matches("./").replace('\\', "/")).filter(|p| path_ok(p)).ok_or("the loading screen has no good page")?;
    let manual = j.truthy("manual");
    let Some(Json::Arr(a)) = j.get("files") else { return Err("the loading screen lists no files".into()) };
    if a.len() > MAX_FILES {
        return Err(format!("the loading screen has over {MAX_FILES} files"));
    }
    let mut files = Vec::new();
    let mut total = 0u64;
    for f in a {
        let (Some(path), Some(sha), Some(size)) = (f.str("path"), f.str("sha256").and_then(sha256::from_hex), f.num("size")) else {
            return Err("the loading screen lists a file it does not say whole".into());
        };
        let path = path.replace('\\', "/");
        if !path_ok(&path) || !(0.0..=MAX_FILE as f64).contains(&size) {
            return Err(format!("the loading screen lists a file it may not: {path}"));
        }
        total += size as u64;
        files.push(File { path, sha, size: size as u64 });
    }
    if total > MAX_TOTAL {
        return Err(format!("the loading screen is over {} MB", MAX_TOTAL >> 20));
    }
    if !files.iter().any(|f| f.path == page) {
        return Err("the loading screen's page is not among its files".into());
    }
    let s = j.get("server");
    let text = |k: &str| json_str(s.and_then(|s| s.str(k)).unwrap_or(""));
    let num = |k: &str| s.and_then(|s| s.num(k)).filter(|n| n.is_finite() && *n >= 0.0).unwrap_or(0.0) as u64;
    let message = format!(
        "{{\"type\":\"vimpServer\",\"eventName\":\"vimpServer\",\"hostname\":{},\"desc\":{},\"tags\":{},\"players\":{},\"max\":{},\"address\":{}}}",
        text("hostname"),
        text("desc"),
        text("tags"),
        num("players"),
        num("max"),
        json_str(server.trim())
    );
    Ok(List { resource: resource.to_string(), page, manual, message, files })
}

/// Downloads the server's loading screen into its folder (`dir_for`), taking files the resource cache or the last
/// visit already has: Some(the folder) when it is ready, None when the server has none (its folder is removed).
pub fn fetch(a: &SocketAddr, server: &str, password: Option<&str>, base: &Path) -> Result<Option<PathBuf>, String> {
    let dir = dir_for(base, server);
    let (status, body) = rescache::get(a, "/vimp/loadscreen.json", password, 1 << 20)?;
    if status == 404 {
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(None);
    }
    if status != 200 {
        return Err(format!("{a}: the loading screen answered {status}"));
    }
    let list = parse_list(&String::from_utf8_lossy(&body), server)?;
    // Made beside the old one and put in its place at the end: the game never sees half of it.
    let new = dir.with_extension(format!("new{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&new);
    let made = (|| -> Result<(), String> {
        for f in &list.files {
            let old = dir.join("files").join(&f.path);
            let bytes = match std::fs::read(&old).ok().filter(|b| sha256::sha256(b) == f.sha) {
                Some(b) => b,
                None => {
                    let url = format!("/vimp/loadscreen/{}", sha256::hex(&f.sha));
                    let mut last = String::new();
                    let mut got = None;
                    for k in 0..TRIES {
                        if k > 0 {
                            std::thread::sleep(std::time::Duration::from_millis(300 * k as u64));
                        }
                        match rescache::get(a, &url, password, MAX_FILE) {
                            Ok((200, b)) if sha256::sha256(&b) == f.sha => {
                                got = Some(b);
                                break;
                            }
                            Ok((200, _)) => last = format!("{}: the server sent other bytes than it listed", f.path),
                            Ok((s, _)) => last = format!("{}: the server answered {s}", f.path),
                            Err(e) => last = e,
                        }
                    }
                    got.ok_or(last)?
                }
            };
            let to = new.join("files").join(&f.path);
            std::fs::create_dir_all(to.parent().unwrap_or(&new)).map_err(|e| e.to_string())?;
            std::fs::write(&to, bytes).map_err(|e| e.to_string())?;
        }
        let head = format!("{}\n{}\n{}\n", list.resource, list.page, if list.manual { "manual" } else { "auto" });
        std::fs::write(new.join("loadscreen.txt"), head).map_err(|e| e.to_string())?;
        std::fs::write(new.join("server.json"), &list.message).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = made {
        let _ = std::fs::remove_dir_all(&new);
        return Err(format!("cannot keep the loading screen: {e}"));
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&new, &dir).map_err(|e| {
        let _ = std::fs::remove_dir_all(&new);
        format!("cannot keep the loading screen ({}): {e}", dir.display())
    })?;
    Ok(Some(dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vimp-loadscreen-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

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

    fn list_of(files: &[(&str, &[u8])], page: &str) -> String {
        let items: Vec<String> = files
            .iter()
            .map(|(p, b)| format!(r#"{{"path":"{p}","sha256":"{}","size":{}}}"#, sha256::hex(&sha256::sha256(b)), b.len()))
            .collect();
        format!(
            r#"{{"resource":"vimp-loadscreen","page":"{page}","manual":true,"server":{{"hostname":"My \"server\"","desc":"d","tags":"rp","players":3,"max":32}},"files":[{}]}}"#,
            items.join(",")
        )
    }

    #[test]
    fn takes_a_good_list_and_refuses_bad_paths() {
        let l = parse_list(&list_of(&[("html/index.html", b"<p>"), ("html/a.js", b"1")], "html/index.html"), "1.2.3.4:30120").unwrap();
        assert_eq!((l.resource.as_str(), l.page.as_str(), l.manual, l.files.len()), ("vimp-loadscreen", "html/index.html", true, 2));
        assert_eq!(
            l.message,
            r#"{"type":"vimpServer","eventName":"vimpServer","hostname":"My \"server\"","desc":"d","tags":"rp","players":3,"max":32,"address":"1.2.3.4:30120"}"#
        );
        for bad in ["../x.html", "/abs.html", "C:/x.html", "a/../../b", "__vimp_ui_page"] {
            assert!(parse_list(&list_of(&[(bad, b"x"), ("i.html", b"<p>")], "i.html"), "s").is_err(), "{bad}");
        }
        // The page must be one of its files.
        assert!(parse_list(&list_of(&[("i.html", b"<p>")], "other.html"), "s").is_err());
    }

    #[test]
    fn downloads_it_then_takes_it_from_the_folder() {
        let base = tmp("fetch");
        let files: Vec<(&str, &[u8])> = vec![("html/index.html", b"<p>hi</p>"), ("html/fonts/a.ttf", b"font")];
        let list = list_of(&files, "html/index.html");
        let answer = move |p: &str| {
            if p == "/vimp/loadscreen.json" {
                return (200, list.clone().into_bytes());
            }
            for b in [&b"<p>hi</p>"[..], &b"font"[..]] {
                if p == format!("/vimp/loadscreen/{}", sha256::hex(&sha256::sha256(b))) {
                    return (200, b.to_vec());
                }
            }
            (404, vec![])
        };
        let a = serve(3, answer.clone());
        let dir = fetch(&a, "srv", None, &base).unwrap().expect("a folder");
        assert_eq!(std::fs::read(dir.join("files/html/fonts/a.ttf")).unwrap(), b"font");
        assert_eq!(std::fs::read_to_string(dir.join("loadscreen.txt")).unwrap(), "vimp-loadscreen\nhtml/index.html\nmanual\n");
        assert!(std::fs::read_to_string(dir.join("server.json")).unwrap().contains("\"players\":3"));
        // Again: only the list is asked for.
        let a = serve(1, answer);
        assert_eq!(fetch(&a, "srv", None, &base).unwrap(), Some(dir.clone()));
        // The server has none now: the folder goes.
        let a = serve(1, |_| (404, vec![]));
        assert_eq!(fetch(&a, "srv", None, &base).unwrap(), None);
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
