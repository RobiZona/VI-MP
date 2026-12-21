//! The companion page: `http://<bridge>:30182/?t=<token>`, opened on a phone or a computer on the same network. It
//! lists the public VI:MP servers (the page asks the masterlist itself) and joins one with a tap, shows the status,
//! the players and the chat, and sends chat lines. Every request needs the token, made anew at each start.
//!
//! A small HTTP/1.1 server on std alone: one request a connection, at most `MAX_REQUEST` bytes, answered at once.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

pub const PORT: u16 = 30182;
pub const MAX_REQUEST: usize = 8192;

/// What a request asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Page,
    State,
    Join { addr: String, password: String },
    Leave,
    Say(String),
}

/// What the page is told by `/state`.
#[derive(Debug, Clone, Default)]
pub struct View {
    pub status: String,
    pub server: Option<String>,
    pub joined: bool,
    pub players: Vec<String>,
    pub chat: Vec<String>,
}

pub struct Companion {
    listener: TcpListener,
    pub token: String,
}

/// 16 random bytes, in hex.
pub fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    (0..2)
        .map(|i| {
            // std's RandomState is seeded from the system's randomness each time it is made.
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(i);
            format!("{:016x}", h.finish())
        })
        .collect()
}

/// Whether two strings are the same, in a time that does not depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == key).then(|| unescape(v))
    })
}

/// A request's line read into what it asks; None: not found, or not allowed (no or a wrong token).
pub fn parse(request_line: &str, token: &str) -> Option<Ask> {
    let mut parts = request_line.split(' ');
    let (method, target) = (parts.next()?, parts.next()?);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if !same(&param(query, "t").unwrap_or_default(), token) {
        return None;
    }
    match (method, path) {
        ("GET", "/") => Some(Ask::Page),
        ("GET", "/state") => Some(Ask::State),
        ("POST", "/join") => {
            let addr = param(query, "addr")?.trim().to_string();
            (!addr.is_empty() && addr.len() <= 255).then(|| Ask::Join { addr, password: param(query, "pw").unwrap_or_default() })
        }
        ("POST", "/leave") => Some(Ask::Leave),
        ("POST", "/say") => Some(Ask::Say(param(query, "text")?.chars().take(150).collect())),
        _ => None,
    }
}

fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '<' => o.push_str("\\u003c"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

pub fn view_json(v: &View) -> String {
    let list = |l: &[String]| l.iter().map(|s| json_str(s)).collect::<Vec<_>>().join(",");
    format!(
        "{{\"status\":{},\"server\":{},\"joined\":{},\"players\":[{}],\"chat\":[{}]}}",
        json_str(&v.status),
        v.server.as_deref().map_or("null".into(), json_str),
        v.joined,
        list(&v.players),
        list(&v.chat)
    )
}

impl Companion {
    pub fn bind(addr: &str) -> std::io::Result<Companion> {
        let listener = TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        Ok(Companion { listener, token: new_token() })
    }

    pub fn port(&self) -> u16 {
        self.listener.local_addr().map(|a| a.port()).unwrap_or(PORT)
    }

    /// Answers the requests waiting; `on` does what each asks and gives the view after it.
    pub fn poll(&mut self, mut on: impl FnMut(Ask) -> View) {
        while let Ok((conn, _)) = self.listener.accept() {
            let _ = self.serve(conn, &mut on);
        }
    }

    fn serve(&self, mut conn: TcpStream, on: &mut impl FnMut(Ask) -> View) -> std::io::Result<()> {
        conn.set_nonblocking(false)?;
        conn.set_read_timeout(Some(Duration::from_millis(300)))?;
        conn.set_write_timeout(Some(Duration::from_millis(300)))?;
        let mut buf = Vec::with_capacity(1024);
        let mut chunk = [0u8; 1024];
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < MAX_REQUEST {
            let n = conn.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        let text = String::from_utf8_lossy(&buf);
        let line = text.lines().next().unwrap_or("");
        let (code, kind, body) = match parse(line, &self.token) {
            None => ("404 Not Found", "text/plain", "not found".to_string()),
            Some(Ask::Page) => ("200 OK", "text/html; charset=utf-8", PAGE.to_string()),
            Some(ask) => ("200 OK", "application/json", view_json(&on(ask))),
        };
        write!(
            conn,
            "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }
}

const PAGE: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>VI:MP · PS5</title>
<style>
body{margin:0;background:#101014;color:#e8e6e3;font:15px/1.4 system-ui,sans-serif}
main{max-width:720px;margin:0 auto;padding:14px}
h2{font-size:13px;letter-spacing:.08em;text-transform:uppercase;color:#f0a6c8;margin:22px 0 8px}
#status{padding:10px 12px;background:#1b1b22;border-radius:8px}
#status.ok{border-left:3px solid #6fd39b}
form{display:flex;gap:6px}
input{flex:1;min-width:0;background:#1b1b22;color:inherit;border:1px solid #33333d;border-radius:6px;padding:9px}
button{background:#2a2a35;color:inherit;border:1px solid #3a3a46;border-radius:6px;padding:9px 12px}
button.join{background:#f0a6c8;color:#101014;border:0;font-weight:600}
ul{list-style:none;margin:0;padding:0}
#servers li{padding:10px 0;border-bottom:1px solid #22222a;display:flex;gap:10px;align-items:center}
#servers li div{flex:1;min-width:0}
.dim{color:#8d8b93;font-size:13px}
#chat{font:13px/1.5 ui-monospace,monospace;background:#16161c;border-radius:8px;padding:8px 10px;max-height:240px;overflow:auto}
</style></head><body><main>
<div id="status">…</div>
<h2>Chat</h2>
<form id="say"><input id="line" maxlength="150" placeholder="Say something, or /command"><button>Send</button></form>
<ul id="chat"></ul>
<h2>Players</h2><ul id="players" class="dim"></ul>
<h2>Servers <button id="refresh" type="button">Refresh</button> <button id="leave" type="button">Leave</button></h2>
<form id="direct"><input id="addr" placeholder="Address, like 203.0.113.5:7788"><button class="join">Join</button></form>
<ul id="servers"></ul>
</main><script>
const T = new URLSearchParams(location.search).get('t') || '';
const q = (p, a) => p + '?t=' + encodeURIComponent(T) + (a ? '&' + a : '');
const $ = (id) => document.getElementById(id);
function li(text, cls) { const e = document.createElement('li'); e.textContent = text; if (cls) e.className = cls; return e; }
async function post(path, args) { const r = await fetch(q(path, args), {method: 'POST'}); if (r.ok) show(await r.json()); }
function show(s) {
  const st = $('status'); st.textContent = s.status + (s.server ? ' · ' + s.server : ''); st.className = s.joined ? 'ok' : '';
  $('players').replaceChildren(...(s.players.length ? s.players.map((p) => li(p)) : [li('Nobody else yet')]));
  const c = $('chat'), atEnd = c.scrollTop + c.clientHeight >= c.scrollHeight - 4;
  c.replaceChildren(...s.chat.map((l) => li(l)));
  if (atEnd) c.scrollTop = c.scrollHeight;
}
async function tick() { try { const r = await fetch(q('/state')); if (r.ok) show(await r.json()); else $('status').textContent = 'Bridge not answering'; } catch (e) { $('status').textContent = 'Bridge not answering'; } }
function join(addr) { const pw = ''; post('/join', 'addr=' + encodeURIComponent(addr) + '&pw=' + encodeURIComponent(pw)); }
async function servers() {
  const ul = $('servers'); ul.replaceChildren(li('Loading the server list…', 'dim'));
  try {
    const r = await fetch('https://masterlist.vimp.app/servers'); const j = await r.json();
    ul.replaceChildren(...j.servers.map((s) => {
      s.addr = s.ip + ':' + s.port;
      const e = document.createElement('li'), d = document.createElement('div'), n = document.createElement('div'), m = document.createElement('div');
      n.textContent = s.name || s.addr; m.className = 'dim'; m.textContent = (s.players || 0) + '/' + (s.max_players || 0) + ' · ' + s.addr + (s.locked ? ' · password' : '');
      d.append(n, m);
      const b = document.createElement('button'); b.className = 'join'; b.textContent = 'Join';
      b.addEventListener('click', () => { const pw = s.locked ? (prompt('Password') || '') : ''; post('/join', 'addr=' + encodeURIComponent(s.addr) + '&pw=' + encodeURIComponent(pw)); });
      e.append(d, b); return e;
    }));
    if (!j.servers.length) ul.replaceChildren(li('No public servers right now.', 'dim'));
  } catch (e) { ul.replaceChildren(li('Could not load the list. Type an address above.', 'dim')); }
}
$('say').addEventListener('submit', (e) => { e.preventDefault(); const v = $('line').value.trim(); if (v) { post('/say', 'text=' + encodeURIComponent(v)); $('line').value = ''; } });
$('direct').addEventListener('submit', (e) => { e.preventDefault(); const v = $('addr').value.trim(); if (v) join(v); });
$('refresh').addEventListener('click', servers);
$('leave').addEventListener('click', () => post('/leave'));
tick(); setInterval(tick, 1000); servers();
</script></body></html>
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_request_needs_the_token() {
        let t = "00112233445566778899aabbccddeeff";
        assert_eq!(parse(&format!("GET /?t={t} HTTP/1.1"), t), Some(Ask::Page));
        assert_eq!(parse("GET / HTTP/1.1", t), None);
        assert_eq!(parse("GET /?t=00112233445566778899aabbccddeefe HTTP/1.1", t), None);
        assert_eq!(parse(&format!("GET /state?t={t}&x=1 HTTP/1.1"), t), Some(Ask::State));
        assert_eq!(parse(&format!("GET /secret?t={t} HTTP/1.1"), t), None);
    }

    #[test]
    fn join_and_say_read_their_arguments() {
        let t = "abc";
        assert_eq!(
            parse("POST /join?t=abc&addr=203.0.113.5%3A7788&pw=a+b%26c HTTP/1.1", t),
            Some(Ask::Join { addr: "203.0.113.5:7788".into(), password: "a b&c".into() })
        );
        assert_eq!(parse("POST /join?t=abc&addr= HTTP/1.1", t), None);
        assert_eq!(parse("POST /say?t=abc&text=hola%20%C3%B1 HTTP/1.1", t), Some(Ask::Say("hola ñ".into())));
        assert_eq!(parse("GET /say?t=abc&text=x HTTP/1.1", t), None);
        assert_eq!(unescape("100%"), "100%");
    }

    #[test]
    fn the_view_is_json_that_cannot_close_a_script() {
        let v = View { status: "in \"x\"".into(), server: None, joined: true, players: vec!["</script>".into()], chat: vec!["a\nb".into()] };
        assert_eq!(view_json(&v), r#"{"status":"in \"x\"","server":null,"joined":true,"players":["\u003c/script>"],"chat":["a\u000ab"]}"#);
        let a = new_token();
        assert_eq!(a.len(), 32);
        assert_ne!(a, new_token());
    }
}
