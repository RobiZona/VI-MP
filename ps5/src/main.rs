//! vimp-ps5-bridge [server[:port]] [--name NAME] [--key FILE] [--password TEXT] [--ps5 IP[:30181]]
//!                 [--listen 0.0.0.0:30180] [--companion 0.0.0.0:30182] [--seconds N] [--args FILE]
//!
//! Joins a VI:MP server for the player of a jailbroken PS5 (docs/PS5.md). Without a server it waits for one to be
//! picked on the companion page (a phone on the same network) or on the TV. With no argument at all it reads them from
//! `args.txt` beside it, one per line (`#` starts a comment).
//!
//! Built for the PS5 itself (`ps5/payload/build.sh`), it works in `/data/vimp-bridge/` (args.txt, ps5.key,
//! bridge.log with the companion page's address) and links to the game on the same console.

#[cfg(target_vendor = "sie")]
use ps5_std_rt as _;

use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use vimp_ps5_bridge::bridge::{Bridge, PS5_QUIET_MS};
use vimp_ps5_bridge::companion::{self, Ask, Companion, View};
use vimp_ps5_bridge::servers::{self, Menu, Pick};
use vimp_ps5_bridge::sxb1::{self, pad};

struct Args {
    server: Option<String>,
    name: String,
    key: PathBuf,
    password: String,
    /// None with `auto`: this machine's own address (the bridge on the PS5 itself).
    ps5: Option<Option<SocketAddr>>,
    listen: String,
    companion: String,
    seconds: Option<u64>,
}

/// Built for the PS5 (a payload), not for a computer beside it.
const ON_PS5: bool = cfg!(target_vendor = "sie");
/// The payload's folder on the PS5.
#[cfg(target_vendor = "sie")]
const PS5_DIR: &str = "/data/vimp-bridge";

const USAGE: &str = "usage: vimp-ps5-bridge [server[:port]] [--name NAME] [--key FILE] [--password TEXT] [--ps5 IP[:30181]]\n                       [--listen 0.0.0.0:30180] [--companion 0.0.0.0:30182] [--seconds N] [--args FILE]";

/// One argument a line, `#` to the end of a line is a comment.
fn read_args_file(path: &str) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(text.lines().map(|l| l.split('#').next().unwrap_or("").trim().to_string()).filter(|l| !l.is_empty()).collect())
}

fn parse(mut list: Vec<String>) -> Result<Args, String> {
    if list.is_empty() && std::path::Path::new("args.txt").exists() {
        list = read_args_file("args.txt")?;
    }
    let mut a = Args {
        server: None,
        name: "PS5".into(),
        key: "ps5.key".into(),
        password: String::new(),
        ps5: None,
        // On the PS5 itself: the game is on this console.
        listen: if ON_PS5 { "auto".into() } else { format!("0.0.0.0:{}", sxb1::BRIDGE_PORT) },
        companion: format!("0.0.0.0:{}", companion::PORT),
        seconds: None,
    };
    let mut it = list.into_iter();
    while let Some(arg) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--name" => a.name = val()?,
            "--key" => a.key = val()?.into(),
            "--password" => a.password = val()?,
            "--listen" => a.listen = val()?,
            "--companion" => a.companion = val()?,
            "--seconds" => a.seconds = Some(val()?.parse().map_err(|_| "--seconds: a number")?),
            "--ps5" => {
                let v = val()?;
                if v == "auto" {
                    a.ps5 = Some(None);
                    continue;
                }
                let v = if v.contains(':') { v } else { format!("{v}:{}", sxb1::KNOCK_PORT) };
                a.ps5 = Some(Some(v.parse().map_err(|_| format!("--ps5: not an address: {v}"))?));
            }
            "--args" => {
                let file = val()?;
                let mut l = read_args_file(&file)?;
                l.extend(it);
                return parse(l);
            }
            "-h" | "--help" => return Err(String::new()),
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            s => a.server = Some(s.to_string()),
        }
    }
    Ok(a)
}

/// The install's key of this PS5 (its `license:` on servers): kept in a file, made on the first run.
fn key(path: &PathBuf) -> String {
    if let Ok(k) = std::fs::read_to_string(path) {
        let k = k.trim();
        if (16..=64).contains(&k.len()) && k.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return k.to_string();
        }
    }
    let k = format!("{}{}", companion::new_token(), companion::new_token());
    match std::fs::write(path, &k) {
        Ok(()) => println!("made a new key in {}", path.display()),
        Err(e) => eprintln!("cannot keep the key in {}: {e} (a new one next time)", path.display()),
    }
    k
}

/// "host" or "host:port" with the default port, resolved.
fn resolve(server: &str) -> Result<(String, SocketAddr), String> {
    let with_port = if server.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) {
        server.to_string()
    } else {
        format!("{server}:{}", vimp_proto::DEFAULT_PORT)
    };
    // IPv4 only: the socket to the server is an IPv4 one.
    let addr = with_port.to_socket_addrs().ok().and_then(|mut i| i.find(SocketAddr::is_ipv4)).ok_or_else(|| format!("cannot find the server {with_port}"))?;
    Ok((with_port, addr))
}

/// This machine's address on the local network (no datagram is sent: a UDP connect only picks a route).
fn lan_ip() -> Option<std::net::IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

/// The server a bridge is on.
struct On {
    name: String,
    addr: SocketAddr,
}

/// The payload has no terminal: what it prints goes to bridge.log in its folder.
#[cfg(target_vendor = "sie")]
fn to_log() {
    extern "C" {
        fn dup2(from: i32, to: i32) -> i32;
    }
    use std::os::fd::IntoRawFd;
    let _ = std::fs::create_dir_all(PS5_DIR);
    let _ = std::env::set_current_dir(PS5_DIR);
    if let Ok(f) = std::fs::File::create("bridge.log") {
        let fd = f.into_raw_fd();
        // SAFETY: dup2 on descriptors this process owns.
        unsafe {
            dup2(fd, 1);
            dup2(fd, 2);
        }
    }
}

fn main() {
    #[cfg(target_vendor = "sie")]
    to_log();
    let a = match parse(std::env::args().skip(1).collect()) {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("{e}");
            }
            eprintln!("{USAGE}");
            std::process::exit(2)
        }
    };
    let to_server = UdpSocket::bind("0.0.0.0:0").expect("a socket for the server");
    to_server.set_nonblocking(true).expect("nonblocking");
    let here = lan_ip();
    let listen = match (a.listen.as_str(), here) {
        ("auto", Some(ip)) => format!("{ip}:{}", sxb1::BRIDGE_PORT),
        ("auto", None) => format!("0.0.0.0:{}", sxb1::BRIDGE_PORT),
        (l, _) => l.to_string(),
    };
    let knock_at: Option<SocketAddr> = match a.ps5 {
        Some(Some(p)) => Some(p),
        Some(None) => here.map(|ip| SocketAddr::new(ip, sxb1::KNOCK_PORT)),
        None => None,
    };
    let link = UdpSocket::bind(&listen).unwrap_or_else(|e| {
        eprintln!("cannot listen for the PS5 on {listen}: {e}");
        std::process::exit(1)
    });
    link.set_nonblocking(true).expect("nonblocking");
    let my_key = key(&a.key);
    let mut page = match Companion::bind(&a.companion) {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!("no companion page: cannot listen on {}: {e}", a.companion);
            None
        }
    };
    let page_url = page.as_ref().map(|p| {
        let host = here.map_or("<this machine>".to_string(), |ip| ip.to_string());
        format!("http://{host}:{}/?t={}", p.port(), p.token)
    });
    if let Some(u) = &page_url {
        println!("companion page (open it on a phone on this network): {u}");
    }

    let new_bridge = |label: String, password: &str| {
        let mut b = Bridge::new(&a.name, Some(my_key.clone()));
        b.label = label;
        b.cl.password = password.to_string();
        b
    };
    let idle_label = page_url.as_deref().map_or("Pick a server".to_string(), |u| format!("Pick a server: {u}"));
    let mut on: Option<On> = None;
    let mut b = new_bridge(idle_label.clone(), "");
    b.idle = true;
    if let Some(s) = &a.server {
        match resolve(s) {
            Ok((name, addr)) => {
                b = new_bridge(format!("VI:MP {name}"), &a.password);
                on = Some(On { name, addr });
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1)
            }
        }
    }
    println!("{} on the PS5's link {listen}{}", b.cl.name, knock_at.map(|p| format!(", knocking on {p}")).unwrap_or_default());
    if let Some(o) = &on {
        println!("joining {} ({})", o.name, o.addr);
    }

    let start = Instant::now();
    let ms = || start.elapsed().as_millis() as u64 + 1;
    let mut ps5: Option<SocketAddr> = None;
    let mut ps5_at = 0u64;
    let mut last_knock = 0u64;
    let mut refused_at: Option<u64> = None;
    // The server list on the TV: shown when the PS5 links with no server, and with L1 + Down.
    let mut menu = Menu::new(servers::LIST_URL);
    let mut buf = [0u8; 2048];
    loop {
        let now = ms();
        if a.seconds.is_some_and(|s| now / 1000 >= s) {
            if let Some(o) = &on {
                for d in b.bye(now) {
                    let _ = to_server.send_to(&d, o.addr);
                }
            }
            println!("done: goodbye sent");
            return;
        }
        while let Ok((n, from)) = to_server.recv_from(&mut buf) {
            if on.as_ref().is_some_and(|o| o.addr == from) {
                b.from_server(&buf[..n], ms());
            }
        }
        while let Ok((n, from)) = link.recv_from(&mut buf) {
            // Only the PS5 named (its address), and once linked only that port until it is quiet for 5 s.
            if knock_at.is_some_and(|p| p.ip() != from.ip()) {
                continue;
            }
            if ps5.is_some_and(|p| p != from) && now.saturating_sub(ps5_at) < PS5_QUIET_MS {
                continue;
            }
            if b.from_ps5(&buf[..n], now) {
                if ps5 != Some(from) {
                    println!("PS5 at {from}");
                    if on.is_none() {
                        menu.show();
                    }
                }
                ps5 = Some(from);
                ps5_at = now;
            }
        }
        if let Some(p) = knock_at {
            if now.saturating_sub(last_knock) >= 1000 {
                last_knock = now;
                let _ = link.send_to(&sxb1::knock(), p);
            }
        }

        // The TV's menu, the companion page, and a server picked on either.
        let mut go: Option<Option<(String, String)>> = None;
        let (pressed, l1) = b.take_presses();
        if menu.open {
            match menu.press(pressed) {
                Some(Pick::Join(addr)) => go = Some(Some((addr, String::new()))),
                Some(Pick::Leave) => go = Some(None),
                None => {}
            }
        } else if l1 && pressed & pad::DOWN != 0 {
            menu.show();
        }
        if let Some(p) = &mut page {
            p.poll(|ask| {
                match ask {
                    Ask::Join { addr, password } => go = Some(Some((addr, password))),
                    Ask::Leave => go = Some(None),
                    Ask::Say(line) => {
                        b.say(&line);
                    }
                    Ask::Page | Ask::State => {}
                }
                View {
                    status: match &go {
                        Some(Some((s, _))) => format!("Joining {s}..."),
                        Some(None) => "Left".into(),
                        None if b.idle => "Pick a server".into(),
                        None => b.status_line(),
                    },
                    server: on.as_ref().map(|o| o.name.clone()),
                    joined: b.cl.id.is_some() && go.is_none(),
                    players: b.players(),
                    chat: b.chat.iter().cloned().collect(),
                }
            });
        }
        if let Some(next) = go {
            // Leave where we are: goodbye to the server, and the PS5 forgets its players.
            if let Some(o) = on.take() {
                for d in b.bye(now) {
                    let _ = to_server.send_to(&d, o.addr);
                }
                println!("left {}", o.name);
            }
            if let Some(p) = ps5 {
                for d in b.forget_all() {
                    let _ = link.send_to(&d, p);
                }
            }
            refused_at = None;
            b = new_bridge(idle_label.clone(), "");
            b.idle = true;
            if let Some((server, password)) = next {
                match resolve(&server) {
                    Ok((name, addr)) => {
                        println!("joining {name} ({addr})");
                        b = new_bridge(format!("VI:MP {name}"), &password);
                        on = Some(On { name, addr });
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        b.label = format!("{e}. {idle_label}");
                    }
                }
            }
            if on.is_some() {
                menu.hide();
            } else if ps5.is_some() {
                menu.show();
            }
            if ps5.is_some() {
                // The new bridge hears the PS5 at once, without waiting for its next datagram.
                b.from_ps5(&sxb1::hello(now as u32), now);
            }
        }

        let out = b.tick(now);
        if let Some(o) = &on {
            for d in out.server {
                let _ = to_server.send_to(&d, o.addr);
            }
        }
        menu.on = on.as_ref().map(|o| o.name.clone());
        let shown = menu.tick(now);
        if let Some(p) = ps5 {
            for d in out.ps5.into_iter().chain(shown) {
                let _ = link.send_to(&d, p);
            }
        }
        for l in b.log.drain(..) {
            println!("{l}");
        }
        // Refused: the PS5 and the page say why; after a few seconds the bridge waits for another pick.
        match (&b.cl.refused, refused_at) {
            (Some(r), None) => {
                eprintln!("refused: {r}");
                refused_at = Some(now);
            }
            (Some(r), Some(t)) if now.saturating_sub(t) >= 5000 => {
                let why = format!("Refused by {}: {r}. {idle_label}", on.as_ref().map_or("", |o| o.name.as_str()));
                on = None;
                refused_at = None;
                b = new_bridge(why, "");
                b.idle = true;
                if ps5.is_some() {
                    b.from_ps5(&sxb1::hello(now as u32), now);
                    menu.show();
                }
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
