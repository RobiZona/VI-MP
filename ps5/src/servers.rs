//! The public server list (masterlist.vimp.app, the one the launcher reads) and the menu that shows it on the TV:
//! a text panel moved with the D-pad, X to join, Triangle to read the list again, Circle to close it.

use std::sync::mpsc::{channel, Receiver};

use crate::sxb1::{self, band, pad, tone, Row, Span};

pub const LIST_URL: &str = "https://masterlist.vimp.app/servers";
/// The most servers kept from the list.
pub const MAX: usize = 200;
/// Rows of servers on the TV at once.
pub const PAGE: usize = 10;
/// While shown, the panel is sent again this often (a datagram can be lost).
pub const RESEND_MS: u64 = 2000;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Listed {
    pub addr: String,
    pub name: String,
    pub players: u32,
    pub max: u32,
    pub locked: bool,
    pub official: bool,
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

/// `{"servers":[{ip, port, name, players, max_players, locked, official}...]}` into the servers it lists, official
/// ones first, then by players.
pub fn parse(text: &str) -> Result<Vec<Listed>, String> {
    let json: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| "the list is not JSON")?;
    let list = json.get("servers").and_then(|s| s.as_array()).or(json.as_array()).ok_or("the list has no servers")?;
    let mut out: Vec<Listed> = Vec::new();
    for e in list {
        let Some(ip) = e.get("ip").and_then(|v| v.as_str()).and_then(|v| v.trim().parse::<std::net::Ipv4Addr>().ok()) else { continue };
        let Some(port) = e.get("port").and_then(|v| v.as_u64()).filter(|p| (1..=65535).contains(p)) else { continue };
        let addr = format!("{ip}:{port}");
        if out.len() >= MAX || out.iter().any(|o| o.addr == addr) {
            continue;
        }
        let num = |k: &str| e.get(k).and_then(|v| v.as_u64()).unwrap_or(0).min(1000) as u32;
        let name = clean(e.get("name").and_then(|v| v.as_str()).unwrap_or(""), 48);
        out.push(Listed {
            name: if name.is_empty() { addr.clone() } else { name },
            players: num("players"),
            max: num("max_players"),
            locked: e.get("locked").and_then(|v| v.as_bool()).unwrap_or(false),
            official: e.get("official").and_then(|v| v.as_bool()).unwrap_or(false),
            addr,
        });
    }
    out.sort_by(|a, b| b.official.cmp(&a.official).then(b.players.cmp(&a.players)));
    Ok(out)
}

/// Reads the list on a thread of its own (a slow network does not stop the bridge).
pub fn fetch(url: &str) -> Receiver<Result<Vec<Listed>, String>> {
    let (tx, rx) = channel();
    let url = url.to_string();
    std::thread::spawn(move || {
        // rustls over ring (the only provider built in); a second install is refused, which is fine.
        #[allow(deprecated)] // ring has no post-quantum key exchange; the server list is public data.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let got = (|| {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(std::time::Duration::from_secs(15)))
                .user_agent(concat!("vimp-ps5-bridge/", env!("CARGO_PKG_VERSION")))
                .build()
                .into();
            let mut r = agent.get(&url).call().map_err(|e| format!("cannot read the server list ({e})"))?;
            let text = r.body_mut().with_config().limit(1 << 20).read_to_string().map_err(|e| format!("cannot read the server list ({e})"))?;
            parse(&text)
        })();
        let _ = tx.send(got);
    });
    rx
}

/// What a press in the menu asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    Join(String),
    Leave,
}

/// The server list on the TV.
pub struct Menu {
    pub open: bool,
    pub servers: Vec<Listed>,
    /// Why there is no list, or "Reading the server list...".
    pub note: Option<String>,
    pub sel: usize,
    /// The server the bridge is on.
    pub on: Option<String>,
    serial: u16,
    sent_at: u64,
    dirty: bool,
    /// The PS5 shows the panel (it was sent and not hidden since).
    shown: bool,
    pending: Option<Receiver<Result<Vec<Listed>, String>>>,
    url: String,
}

impl Menu {
    pub fn new(url: &str) -> Menu {
        Menu { open: false, servers: Vec::new(), note: None, sel: 0, on: None, serial: 0, sent_at: 0, dirty: false, shown: false, pending: None, url: url.to_string() }
    }

    pub fn show(&mut self) {
        if !self.open {
            self.open = true;
            self.dirty = true;
            if self.pending.is_none() {
                self.refresh();
            }
        }
    }

    pub fn hide(&mut self) {
        if self.open {
            self.open = false;
            self.dirty = true;
        }
    }

    pub fn refresh(&mut self) {
        self.note = Some("Reading the server list...".into());
        self.pending = Some(fetch(&self.url));
        self.dirty = true;
    }

    /// The list, when it arrives (for a test: without the network).
    pub fn got(&mut self, r: Result<Vec<Listed>, String>) {
        self.pending = None;
        match r {
            Ok(l) => {
                self.note = l.is_empty().then(|| "No server is listed right now".into());
                self.sel = self.sel.min(l.len().saturating_sub(1));
                self.servers = l;
            }
            Err(e) => self.note = Some(e),
        }
        self.dirty = true;
    }

    /// Buttons just pressed (not held) while the menu is open.
    pub fn press(&mut self, pressed: u32) -> Option<Pick> {
        let n = self.servers.len() + self.on.is_some() as usize;
        if pressed & pad::CIRCLE != 0 {
            self.hide();
            return None;
        }
        if pressed & pad::TRIANGLE != 0 {
            self.refresh();
            return None;
        }
        if n == 0 {
            return None;
        }
        let before = self.sel;
        if pressed & pad::DOWN != 0 {
            self.sel = (self.sel + 1) % n;
        }
        if pressed & pad::UP != 0 {
            self.sel = (self.sel + n - 1) % n;
        }
        if pressed & pad::RIGHT != 0 {
            self.sel = (self.sel + PAGE).min(n - 1);
        }
        if pressed & pad::LEFT != 0 {
            self.sel = self.sel.saturating_sub(PAGE);
        }
        if self.sel != before {
            self.dirty = true;
        }
        if pressed & pad::CROSS == 0 {
            return None;
        }
        // The last row, while on a server, is "Leave".
        if self.on.is_some() && self.sel == self.servers.len() {
            return Some(Pick::Leave);
        }
        let s = &self.servers[self.sel];
        if s.locked {
            self.note = Some(format!("{} needs a password: join it from the phone page", s.name));
            self.dirty = true;
            return None;
        }
        Some(Pick::Join(s.addr.clone()))
    }

    pub fn rows(&self) -> Vec<Row> {
        let sp = |column: u8, tone: u8, text: &str| Span { column, tone, text: text.to_string() };
        let mut rows = vec![Row { band: band::TITLE, spans: vec![sp(0, tone::HEADING, "VI:MP servers"), sp(2, tone::DIM, &format!("{}", self.servers.len()))] }];
        if let Some(o) = &self.on {
            rows.push(Row { band: band::PLAIN, spans: vec![sp(0, tone::DIM, "Playing on"), sp(1, tone::GOOD, o)] });
        }
        rows.push(Row { band: band::HEAD, spans: vec![sp(0, tone::DIM, "Server"), sp(1, tone::DIM, "Players"), sp(2, tone::DIM, "")] });
        let n = self.servers.len() + self.on.is_some() as usize;
        let start = (self.sel / PAGE) * PAGE;
        for i in start..(start + PAGE).min(n) {
            let band = if i == self.sel { band::SELECTED } else { band::PLAIN };
            if i == self.servers.len() {
                rows.push(Row { band, spans: vec![sp(0, tone::WARN, "Leave this server")] });
                continue;
            }
            let s = &self.servers[i];
            let name_tone = if s.official { tone::ACCENT } else { tone::TEXT };
            let players = if s.max > 0 { format!("{}/{}", s.players, s.max) } else { s.players.to_string() };
            rows.push(Row { band, spans: vec![sp(0, name_tone, &s.name), sp(1, tone::VALUE, &players), sp(2, tone::DIM, if s.locked { "password" } else { "" })] });
        }
        if let Some(note) = &self.note {
            rows.push(Row { band: band::PLAIN, spans: vec![sp(0, tone::WARN, note)] });
        }
        if n > PAGE {
            rows.push(Row { band: band::PLAIN, spans: vec![sp(0, tone::DIM, &format!("Page {} of {}", start / PAGE + 1, n.div_ceil(PAGE)))] });
        }
        rows.push(Row { band: band::RULE, spans: vec![] });
        rows.push(Row { band: band::PLAIN, spans: vec![sp(0, tone::DIM, "X join   Triangle refresh   Circle close   L1+Down open")] });
        rows
    }

    /// The datagrams for the PS5 now: the panel when it changed or is due again, its hiding when it closed. Also
    /// takes the list when it has arrived.
    pub fn tick(&mut self, now: u64) -> Vec<Vec<u8>> {
        if let Some(r) = self.pending.as_ref().and_then(|p| p.try_recv().ok()) {
            self.got(r);
        }
        let due = self.open && now.saturating_sub(self.sent_at) >= RESEND_MS;
        if !self.dirty && !due {
            return Vec::new();
        }
        self.sent_at = now;
        let changed = std::mem::take(&mut self.dirty);
        if changed {
            self.serial = self.serial.wrapping_add(1);
        }
        let mut out = Vec::new();
        if self.open {
            out.extend(sxb1::panel(sxb1::SURFACE_BOX, self.serial, 3, &self.rows()));
            // The pad stays with the menu while it is open.
            out.push(sxb1::capture(true, None));
            self.shown = true;
        } else if changed && self.shown {
            self.shown = false;
            out.extend(sxb1::panel(sxb1::SURFACE_BOX, self.serial, 3, &[]));
            out.push(sxb1::capture(false, None));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"{"servers":[
        {"name":"Small","ip":"203.0.113.5","port":7788,"players":2,"max_players":32,"locked":false,"official":false},
        {"name":"Big\u0007","ip":"203.0.113.6","port":7789,"players":20,"max_players":64,"locked":true,"official":false},
        {"name":"Official","ip":"203.0.113.7","port":7790,"players":0,"max_players":48,"official":true},
        {"name":"Twice","ip":"203.0.113.5","port":7788,"players":9},
        {"name":"No port","ip":"203.0.113.8"},
        {"name":"Not IPv4","ip":"example.com","port":7788}
    ]}"#;

    #[test]
    fn reads_the_list_official_first_then_by_players() {
        let l = parse(LIST).unwrap();
        let names: Vec<&str> = l.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Official", "Big", "Small"]);
        assert!(l[1].locked && l[0].official);
        assert_eq!((l[2].addr.as_str(), l[2].players, l[2].max), ("203.0.113.5:7788", 2, 32));
        assert!(parse("<html>").is_err());
    }

    #[test]
    fn the_pad_moves_and_joins() {
        let mut m = Menu::new("http://127.0.0.1:9/");
        m.open = true;
        m.got(parse(LIST));
        assert_eq!(m.press(pad::CROSS), Some(Pick::Join("203.0.113.7:7790".into())));
        m.press(pad::DOWN);
        // Locked: a note, no join.
        assert_eq!(m.press(pad::CROSS), None);
        assert!(m.note.as_deref().unwrap().contains("password"));
        m.press(pad::UP);
        m.press(pad::UP); // wraps to the last
        assert_eq!(m.sel, 2);
        m.on = Some("Small".into());
        m.press(pad::DOWN);
        assert_eq!(m.press(pad::CROSS), Some(Pick::Leave));
        m.press(pad::CIRCLE);
        assert!(!m.open);
    }

    #[test]
    fn the_panel_is_sent_and_hidden() {
        let mut m = Menu::new("http://127.0.0.1:9/");
        m.got(parse(LIST));
        assert!(m.tick(10).is_empty());
        m.open = true;
        m.dirty = true;
        let out = m.tick(20);
        let (t, body) = sxb1::split(&out[0]).unwrap();
        assert_eq!(t, sxb1::T_PANEL);
        assert_eq!((body[0], body[3], body[4], body[5]), (sxb1::SURFACE_BOX, 0, 1, 3));
        assert!(String::from_utf8_lossy(body).contains("Official"));
        assert!(m.tick(30).is_empty());
        assert!(!m.tick(20 + RESEND_MS).is_empty());
        m.hide();
        let out = m.tick(20 + RESEND_MS + 1);
        let (_, body) = sxb1::split(&out[0]).unwrap();
        assert_eq!(body[4], 0);
    }
}
