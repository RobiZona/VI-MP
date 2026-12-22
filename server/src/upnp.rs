//! The port in the home router, opened by the server itself (UPnP IGD), so whoever hosts from home does not have to
//! forward it by hand. Only a server that asks to be listed (`sv_master 1`) does it: a private or test one has no
//! need to be reached from outside. It asks the router for the game's UDP port and the TCP port of the same number
//! (info.json, the resources' files), for this PC, keeps the mapping alive while the server runs, and says in the
//! log what came of it: forwarded (with the public address), no router answered, the router refused, or the router's
//! own public address is not public (CGNAT, or a second router), where no port in this router helps.
//!
//! Only the standard library: an SSDP search (UDP multicast), the router's description (HTTP), then SOAP calls to its
//! WANIPConnection or WANPPPConnection service. The parts without a network are tested below.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How long a mapping is asked for, in seconds; it is asked again at half of that. A router that takes only
/// permanent ones (error 725) is asked for one, and asked again each hour in case it lost it (a restart).
pub const LEASE_S: u32 = 3600;
/// After a failure, the next try (the router may come back, UPnP may be turned on).
pub const RETRY: Duration = Duration::from_secs(15 * 60);
const SSDP: &str = "239.255.255.250:1900";
const WAIT: Duration = Duration::from_secs(3);
const DESCRIPTION: &str = "VI:MP server";

/// The SSDP search for an Internet gateway (`version` 1 or 2 of the device; a router answers the ones it is).
pub fn search_request(version: u8) -> String {
    format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\n\
         ST: urn:schemas-upnp-org:device:InternetGatewayDevice:{version}\r\n\r\n"
    )
}

/// A header of an HTTP-like answer (SSDP's too), its name in any case.
pub fn header<'a>(answer: &'a str, name: &str) -> Option<&'a str> {
    answer.lines().skip(1).take_while(|l| !l.trim().is_empty()).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// `http://host:port/path` -> (host, port, "/path"). Only http: a router's description and control URLs.
pub fn split_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.trim().strip_prefix("http://")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (hostport, 80),
    };
    (!host.is_empty()).then(|| (host.to_string(), port, path.to_string()))
}

/// The text of the first `<tag>` in `xml` (namespace prefixes are not used by routers for these).
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let at = xml.find(&open)? + open.len();
    let end = xml[at..].find(&format!("</{name}>"))?;
    Some(xml[at..at + end].trim())
}

/// From the router's description: the WAN connection service's type and its control URL, made whole against the
/// description's own URL (or its URLBase). WANIPConnection is taken before WANPPPConnection.
pub fn control(description: &str, location: &str) -> Option<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut rest = description;
    while let Some(at) = rest.find("<service>") {
        let block_end = rest[at..].find("</service>").map(|e| at + e)?;
        let block = &rest[at..block_end];
        if let (Some(kind), Some(url)) = (tag(block, "serviceType"), tag(block, "controlURL")) {
            if kind.contains(":WANIPConnection:") || kind.contains(":WANPPPConnection:") {
                found.push((kind.to_string(), url.to_string()));
            }
        }
        rest = &rest[block_end..];
    }
    found.sort_by_key(|(k, _)| !k.contains("WANIPConnection"));
    let (kind, url) = found.into_iter().next()?;
    if url.starts_with("http://") {
        return Some((kind, url));
    }
    let base = tag(description, "URLBase").filter(|b| b.starts_with("http://")).unwrap_or(location);
    let (host, port, _) = split_url(base)?;
    let path = if url.starts_with('/') { url } else { format!("/{url}") };
    Some((kind, format!("http://{host}:{port}{path}")))
}

/// The SOAP request of `action` on `service`, with its arguments, to `path` on `host:port`.
pub fn soap_request(host: &str, port: u16, path: &str, service: &str, action: &str, args: &[(&str, String)]) -> String {
    let mut inner = String::new();
    for (k, v) in args {
        inner.push_str(&format!("<{k}>{v}</{k}>"));
    }
    let body = format!(
        "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">{inner}\
         </u:{action}></s:Body></s:Envelope>\r\n"
    );
    format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: text/xml; charset=\"utf-8\"\r\n\
         SOAPAction: \"{service}#{action}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// The AddPortMapping arguments: `port` outside to the same port of `inside`.
pub fn add_args(port: u16, protocol: &str, inside: Ipv4Addr, lease: u32) -> Vec<(&'static str, String)> {
    vec![
        ("NewRemoteHost", String::new()),
        ("NewExternalPort", port.to_string()),
        ("NewProtocol", protocol.to_string()),
        ("NewInternalPort", port.to_string()),
        ("NewInternalClient", inside.to_string()),
        ("NewEnabled", "1".to_string()),
        ("NewPortMappingDescription", DESCRIPTION.to_string()),
        ("NewLeaseDuration", lease.to_string()),
    ]
}

/// A SOAP answer: Ok with its body (status 200), or the UPnP error code and description the router gave.
pub fn soap_answer(answer: &str) -> Result<&str, (u32, String)> {
    let status = answer.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    let body = answer.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    if status == 200 {
        return Ok(body);
    }
    let code = tag(body, "errorCode").and_then(|c| c.parse().ok()).unwrap_or(0);
    let what = tag(body, "errorDescription").unwrap_or("").to_string();
    Err((code, if what.is_empty() { format!("HTTP {status}") } else { what }))
}

/// Where a router's own public address is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outside {
    /// On the internet: players reach this server through the port.
    Public,
    /// 100.64.0.0/10: the internet provider's NAT (CGNAT). The port in this router is not enough.
    Carrier,
    /// A private address: this router sits behind another one, which has its own ports.
    Private,
}

pub fn outside(ip: Ipv4Addr) -> Outside {
    let o = ip.octets();
    if o[0] == 100 && (64..128).contains(&o[1]) {
        Outside::Carrier
    } else if ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
        Outside::Private
    } else {
        Outside::Public
    }
}

/// What a try came to: the line for the log, and when to try again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub line: String,
    pub again: Duration,
}

/// What one try found, as the log says it (`gateway`: the router's address).
pub fn describe(port: u16, inside: Ipv4Addr, gateway: &str, lease: u32, public: Option<Ipv4Addr>) -> Outcome {
    let again = if lease > 0 { Duration::from_secs(u64::from(lease) / 2) } else { Duration::from_secs(3600) };
    let line = match public.map(|ip| (ip, outside(ip))) {
        Some((ip, Outside::Carrier)) => format!(
            "upnp: the router ({gateway}) forwards UDP and TCP {port} to this PC, but its public address {ip} is inside \
             your internet provider's network (CGNAT): players outside still cannot reach this server. Ask the provider \
             for a public IPv4 address, or host it on a machine that has one"
        ),
        Some((ip, Outside::Private)) => format!(
            "upnp: the router ({gateway}) forwards UDP and TCP {port} to this PC, but its own address {ip} is private: it \
             sits behind another router, where UDP and TCP {port} must be forwarded to {ip}"
        ),
        Some((ip, Outside::Public)) => {
            format!("upnp: the router ({gateway}) forwards UDP and TCP {port} to this PC ({inside}); public address {ip}")
        }
        None => format!("upnp: the router ({gateway}) forwards UDP and TCP {port} to this PC ({inside})"),
    };
    Outcome { line, again }
}

// ---- the network ------------------------------------------------------------------------------------------------

fn http(host: &str, port: u16, request: &str) -> Result<String, String> {
    let addr = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
    let mut s = TcpStream::connect_timeout(&addr, WAIT).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(WAIT)).ok();
    s.set_write_timeout(Some(WAIT)).ok();
    s.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    // A router that keeps the connection open after its answer: what came is enough.
    let _ = s.take(256 * 1024).read_to_end(&mut out);
    if out.is_empty() {
        return Err("no answer".into());
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

struct Gateway {
    host: String,
    port: u16,
    path: String,
    service: String,
}

/// The address of this PC on the way to the internet (no packet is sent: a UDP socket only picks its route).
fn route_address() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// `from`: the address to search from. The search goes out of that interface: from 0.0.0.0 Windows may send it out
/// of a virtual adapter (WSL, Hyper-V, a VPN) where no router hears it.
fn discover(from: Option<Ipv4Addr>) -> Result<Gateway, String> {
    let from = from.filter(|ip| !ip.is_unspecified()).or_else(route_address).unwrap_or(Ipv4Addr::UNSPECIFIED);
    let sock = UdpSocket::bind((from, 0)).map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_millis(500))).ok();
    let start = Instant::now();
    let mut seen: Vec<String> = Vec::new();
    let mut buf = [0u8; 2048];
    let mut sent = 0;
    while start.elapsed() < WAIT {
        if sent < 2 && start.elapsed() >= Duration::from_millis(1000 * sent) {
            for version in [1, 2] {
                sock.send_to(search_request(version).as_bytes(), SSDP).map_err(|e| e.to_string())?;
            }
            sent += 1;
        }
        let Ok((n, _)) = sock.recv_from(&mut buf) else { continue };
        let answer = String::from_utf8_lossy(&buf[..n]).into_owned();
        let Some(location) = header(&answer, "location").map(str::to_string) else { continue };
        if seen.contains(&location) {
            continue;
        }
        seen.push(location.clone());
        let Some((host, port, path)) = split_url(&location) else { continue };
        let get = format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n");
        let Ok(description) = http(&host, port, &get) else { continue };
        if let Some((service, url)) = control(&description, &location) {
            if let Some((host, port, path)) = split_url(&url) {
                return Ok(Gateway { host, port, path, service });
            }
        }
    }
    Err(if seen.is_empty() {
        "no router answered (UPnP may be off in it)".into()
    } else {
        "the router that answered has no WAN connection service".into()
    })
}

fn call(g: &Gateway, action: &str, args: &[(&str, String)]) -> Result<String, (u32, String)> {
    let req = soap_request(&g.host, g.port, &g.path, &g.service, action, args);
    let answer = http(&g.host, g.port, &req).map_err(|e| (0, e))?;
    soap_answer(&answer).map(str::to_string)
}

/// This PC's address towards the router.
fn inside_address(g: &Gateway, bind: Option<Ipv4Addr>) -> Result<Ipv4Addr, String> {
    if let Some(ip) = bind.filter(|ip| !ip.is_unspecified()) {
        return Ok(ip);
    }
    let s = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    s.connect((g.host.as_str(), g.port)).map_err(|e| e.to_string())?;
    match s.local_addr().map_err(|e| e.to_string())?.ip() {
        IpAddr::V4(ip) => Ok(ip),
        IpAddr::V6(_) => Err("the router is reached over IPv6".into()),
    }
}

/// Only looks: the router's control URL and its public address, changing nothing (the ignored test below).
pub fn probe() -> Result<String, String> {
    let g = discover(None)?;
    let public = call(&g, "GetExternalIPAddress", &[]).map_err(|(c, e)| format!("GetExternalIPAddress: {e} ({c})"))?;
    let ip = tag(&public, "NewExternalIPAddress").unwrap_or("?").to_string();
    let kind = ip.parse().map(outside).map(|o| format!("{o:?}")).unwrap_or_default();
    Ok(format!("{} at http://{}:{}{}; public address {ip} ({kind})", g.service, g.host, g.port, g.path))
}

/// One try: find the router, ask for both ports, and its public address.
pub fn open(port: u16, bind: Option<Ipv4Addr>) -> Result<Outcome, String> {
    let g = discover(bind)?;
    let inside = inside_address(&g, bind)?;
    map_on(&g, port, inside)
}

/// Both ports on a router already found, then its public address.
fn map_on(g: &Gateway, port: u16, inside: Ipv4Addr) -> Result<Outcome, String> {
    let mut lease = LEASE_S;
    for protocol in ["UDP", "TCP"] {
        match call(g, "AddPortMapping", &add_args(port, protocol, inside, lease)) {
            Ok(_) => {}
            // OnlyPermanentLeasesSupported.
            Err((725, _)) if lease > 0 => {
                lease = 0;
                call(g, "AddPortMapping", &add_args(port, protocol, inside, 0))
                    .map_err(|(c, e)| format!("the router ({}) refused {protocol} {port}: {e} ({c})", g.host))?;
            }
            Err((c, e)) => {
                let hint = if c == 718 { ": another PC already has it" } else { "" };
                return Err(format!("the router ({}) refused {protocol} {port}: {e} ({c}){hint}", g.host));
            }
        }
    }
    let public = call(g, "GetExternalIPAddress", &[]).ok().and_then(|b| tag(&b, "NewExternalIPAddress").and_then(|s| s.parse().ok()));
    Ok(describe(port, inside, &g.host, lease, public))
}

/// Keeps the port open from the main loop, as master::Master keeps the heartbeat: each try on a thread of its own.
pub struct PortMap {
    port: u16,
    bind: Option<Ipv4Addr>,
    next: Instant,
    pending: Option<Receiver<Result<Outcome, String>>>,
    last: Option<String>,
}

impl PortMap {
    /// `bind`: the address the server listens on (0.0.0.0 for any).
    pub fn new(bind: SocketAddr, now: Instant) -> PortMap {
        let ip = match bind.ip() {
            IpAddr::V4(ip) => Some(ip),
            IpAddr::V6(_) => None,
        };
        PortMap { port: bind.port(), bind: ip, next: now, pending: None, last: None }
    }

    /// Call every loop. A line for the log when the outcome differs from the last one (the first always does).
    pub fn poll(&mut self, now: Instant) -> Option<String> {
        if let Some(rx) = &self.pending {
            let r = match rx.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err("the thread stopped".to_string()),
            };
            self.pending = None;
            return self.done(now, r);
        }
        if now < self.next {
            return None;
        }
        let (tx, rx) = channel();
        let (port, bind) = (self.port, self.bind);
        let spawned = std::thread::Builder::new().name("upnp".into()).spawn(move || {
            let _ = tx.send(open(port, bind));
        });
        match spawned {
            Ok(_) => {
                self.pending = Some(rx);
                None
            }
            Err(e) => self.done(now, Err(format!("cannot start a thread: {e}"))),
        }
    }

    fn done(&mut self, now: Instant, r: Result<Outcome, String>) -> Option<String> {
        let (line, again) = match r {
            Ok(o) => (o.line, o.again),
            Err(e) => (format!("upnp: {e}. Forward UDP and TCP {} to this PC by hand (docs/HOSTING.md)", self.port), RETRY),
        };
        self.next = now + again;
        (self.last.as_deref() != Some(line.as_str())).then(|| {
            self.last = Some(line.clone());
            line
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ssdp_answer_gives_its_location() {
        let a = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=120\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:1\r\n\
                 Location: http://192.168.1.1:5000/rootDesc.xml\r\n\r\n";
        assert_eq!(header(a, "LOCATION"), Some("http://192.168.1.1:5000/rootDesc.xml"));
        assert_eq!(header(a, "server"), None);
        assert!(search_request(1).contains("InternetGatewayDevice:1\r\n") && search_request(2).ends_with("InternetGatewayDevice:2\r\n\r\n"));
    }

    #[test]
    fn urls() {
        assert_eq!(split_url("http://192.168.1.1:5000/rootDesc.xml"), Some(("192.168.1.1".into(), 5000, "/rootDesc.xml".into())));
        assert_eq!(split_url("http://router/ctl"), Some(("router".into(), 80, "/ctl".into())));
        assert_eq!(split_url("http://10.0.0.1:49000"), Some(("10.0.0.1".into(), 49000, "/".into())));
        assert_eq!(split_url("https://x/y"), None);
        assert_eq!(split_url("http://:80/y"), None);
    }

    const DESC: &str = r#"<?xml version="1.0"?><root><device><deviceList><device><serviceList>
        <service><serviceType>urn:schemas-upnp-org:service:WANCommonInterfaceConfig:1</serviceType>
        <controlURL>/ctl/CmnIfCfg</controlURL></service>
        <service><serviceType>urn:schemas-upnp-org:service:WANPPPConnection:1</serviceType>
        <controlURL>/ctl/PPP</controlURL></service>
        <service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>
        <controlURL>ctl/IPConn</controlURL></service>
        </serviceList></device></deviceList></device></root>"#;

    #[test]
    fn the_wan_service_is_found_and_its_url_made_whole() {
        assert_eq!(
            control(DESC, "http://192.168.1.1:5000/rootDesc.xml"),
            Some(("urn:schemas-upnp-org:service:WANIPConnection:1".into(), "http://192.168.1.1:5000/ctl/IPConn".into()))
        );
        // URLBase wins over the description's URL; a PPP connection is taken when there is no IP one.
        let ppp = DESC.replace("WANIPConnection", "Other").replace("<root>", "<root><URLBase>http://10.0.0.138:80</URLBase>");
        assert_eq!(
            control(&ppp, "http://192.168.1.1:5000/rootDesc.xml"),
            Some(("urn:schemas-upnp-org:service:WANPPPConnection:1".into(), "http://10.0.0.138:80/ctl/PPP".into()))
        );
        assert_eq!(control("<root/>", "http://x/"), None);
    }

    #[test]
    fn the_soap_request_and_answers() {
        let r = soap_request(
            "192.168.1.1",
            5000,
            "/ctl/IPConn",
            "urn:schemas-upnp-org:service:WANIPConnection:1",
            "AddPortMapping",
            &add_args(7788, "UDP", Ipv4Addr::new(192, 168, 1, 20), 3600),
        );
        assert!(r.starts_with("POST /ctl/IPConn HTTP/1.1\r\nHost: 192.168.1.1:5000\r\n"));
        assert!(r.contains("SOAPAction: \"urn:schemas-upnp-org:service:WANIPConnection:1#AddPortMapping\""));
        assert!(r.contains("<NewExternalPort>7788</NewExternalPort><NewProtocol>UDP</NewProtocol><NewInternalPort>7788</NewInternalPort>"));
        assert!(r.contains("<NewInternalClient>192.168.1.20</NewInternalClient>") && r.contains("<NewLeaseDuration>3600</NewLeaseDuration>"));
        let body = r.split_once("\r\n\r\n").unwrap().1;
        assert!(r.contains(&format!("Content-Length: {}\r\n", body.len())));

        assert_eq!(soap_answer("HTTP/1.1 200 OK\r\n\r\n<ok/>"), Ok("<ok/>"));
        let fault = "HTTP/1.1 500 Internal Server Error\r\n\r\n<s:Fault><detail><UPnPError><errorCode>725</errorCode>\
                     <errorDescription>OnlyPermanentLeasesSupported</errorDescription></UPnPError></detail></s:Fault>";
        assert_eq!(soap_answer(fault), Err((725, "OnlyPermanentLeasesSupported".into())));
        assert_eq!(soap_answer("HTTP/1.1 401 Unauthorized\r\n\r\n"), Err((0, "HTTP 401".into())));
    }

    #[test]
    fn where_the_router_is() {
        assert_eq!(outside(Ipv4Addr::new(201, 188, 198, 177)), Outside::Public);
        assert_eq!(outside(Ipv4Addr::new(100, 71, 3, 9)), Outside::Carrier);
        assert_eq!(outside(Ipv4Addr::new(100, 128, 0, 1)), Outside::Public);
        assert_eq!(outside(Ipv4Addr::new(192, 168, 0, 2)), Outside::Private);
        assert_eq!(outside(Ipv4Addr::new(0, 0, 0, 0)), Outside::Private);
        let inside = Ipv4Addr::new(192, 168, 1, 20);
        let o = describe(7788, inside, "192.168.1.1", 3600, Some(Ipv4Addr::new(201, 188, 198, 177)));
        assert!(o.line.contains("public address 201.188.198.177") && o.again == Duration::from_secs(1800));
        let o = describe(7788, inside, "192.168.1.1", 0, Some(Ipv4Addr::new(100, 71, 3, 9)));
        assert!(o.line.contains("CGNAT") && o.again == Duration::from_secs(3600));
        assert!(describe(7788, inside, "192.168.1.1", 0, Some(Ipv4Addr::new(192, 168, 0, 2))).line.contains("behind another router"));
    }

    /// The router of the PC the tests run on, if it has UPnP: `cargo test -p vimp-server --lib upnp -- --ignored`.
    /// Only looks; no port is asked for.
    #[test]
    #[ignore]
    fn the_router_here() {
        println!("{:?}", probe());
    }

    /// A router on 127.0.0.1 that takes only permanent mappings (725), then says it is behind the provider's NAT.
    #[test]
    fn a_router_that_takes_only_permanent_mappings() {
        use std::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let router = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (n, s) in l.incoming().take(4).enumerate() {
                let mut s = s.unwrap();
                s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                while !String::from_utf8_lossy(&req).contains("</s:Envelope>") {
                    let k = s.read(&mut buf).unwrap();
                    if k == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..k]);
                }
                let req = String::from_utf8_lossy(&req).into_owned();
                asked.push(req.clone());
                let body = match n {
                    0 => "HTTP/1.1 500 Internal Server Error\r\n\r\n<errorCode>725</errorCode><errorDescription>OnlyPermanentLeasesSupported</errorDescription>".to_string(),
                    3 => "HTTP/1.1 200 OK\r\n\r\n<NewExternalIPAddress>100.71.3.9</NewExternalIPAddress>".to_string(),
                    _ => "HTTP/1.1 200 OK\r\n\r\n<u:AddPortMappingResponse/>".to_string(),
                };
                s.write_all(body.as_bytes()).unwrap();
            }
            asked
        });
        let g = Gateway {
            host: "127.0.0.1".into(),
            port,
            path: "/ctl/IPConn".into(),
            service: "urn:schemas-upnp-org:service:WANIPConnection:1".into(),
        };
        let o = map_on(&g, 7788, Ipv4Addr::new(192, 168, 1, 20)).unwrap();
        let asked = router.join().unwrap();
        assert!(asked[0].contains("<NewProtocol>UDP</NewProtocol>") && asked[0].contains("<NewLeaseDuration>3600<"));
        assert!(asked[1].contains("<NewProtocol>UDP</NewProtocol>") && asked[1].contains("<NewLeaseDuration>0<"));
        assert!(asked[2].contains("<NewProtocol>TCP</NewProtocol>") && asked[2].contains("<NewLeaseDuration>0<"));
        assert!(asked[3].contains("#GetExternalIPAddress\""));
        assert!(o.line.contains("CGNAT") && o.line.contains("100.71.3.9"), "{}", o.line);
        assert_eq!(o.again, Duration::from_secs(3600));
    }

    #[test]
    fn the_log_says_only_what_changed() {
        let t = Instant::now();
        let mut m = PortMap::new("0.0.0.0:7788".parse().unwrap(), t);
        let ok = || Ok(describe(7788, Ipv4Addr::new(192, 168, 1, 20), "192.168.1.1", 3600, None));
        assert!(m.done(t, ok()).is_some());
        assert_eq!(m.next, t + Duration::from_secs(1800));
        assert_eq!(m.done(t, ok()), None);
        let failed = m.done(t, Err("no router answered (UPnP may be off in it)".into())).unwrap();
        assert!(failed.contains("Forward UDP and TCP 7788 to this PC by hand") && m.next == t + RETRY);
    }
}
