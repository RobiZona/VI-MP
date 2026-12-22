//! The server and protocol clients over a simulated network (loss, delay, reordering,
//! duplicates), with no game: what sync v2 promises, checked.

use std::net::SocketAddr;

use vimp_proto::client::Client;
use vimp_proto::sim::{Conditions, SimNet};
use vimp_proto::{rec, read_appearance, appearance, Msg, Pose, ENTITY_VEHICLE, EVENT_JUMP, NODE_APPEARANCE, NODE_IDENTITY, NODE_OUTFIT, NODE_VEHSTATE};
use vimp_server::{Config, Core, ScriptIn};

#[path = "scenarios/actions.rs"]
mod actions;
#[path = "scenarios/props.rs"]
mod props;
#[path = "scenarios/snapshot_budget.rs"]
mod snapshot_budget;

const SERVER: usize = 0;

fn addr(node: usize) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 10_000 + node as u16))
}

/// A server (node 0) and clients (node i + 1), each client with its own clock.
struct World {
    core: Core,
    net: SimNet,
    cl: Vec<Client>,
    skew: Vec<u64>,
    /// A client that has quit: it neither sends nor hears.
    dead: Vec<bool>,
    now: u64,
    /// Datagrams the server sent to the clients.
    to_clients: u64,
    /// How far one frame goes (10 ms; 1 to see waits under 10 ms).
    step_ms: u64,
}

impl World {
    fn new(cond: Conditions, seed: u64) -> World {
        World::with(Config::default(), cond, seed)
    }

    fn with(cfg: Config, cond: Conditions, seed: u64) -> World {
        World { core: Core::new(cfg), net: SimNet::new(cond, seed), cl: Vec::new(), skew: Vec::new(), dead: Vec::new(), now: 0, to_clients: 0, step_ms: 10 }
    }

    fn begin_join(&mut self, name: &str) -> usize {
        self.cl.push(Client::new(name));
        self.skew.push(1_000_000 * self.cl.len() as u64 + 37);
        self.dead.push(false);
        self.cl.len() - 1
    }

    fn add(&mut self, name: &str) -> usize {
        let i = self.begin_join(name);
        // Until welcomed (HELLO is repeated every second: with 30 % loss it may take a few).
        for _ in 0..3000 {
            if self.cl[i].id.is_some() {
                break;
            }
            self.frame();
        }
        assert!(self.cl[i].id.is_some(), "{name} was never welcomed");
        i
    }

    /// A client that says its install's key in HELLO (the server makes its `license:` of it).
    fn add_keyed(&mut self, name: &str, key: &str) -> usize {
        let mut c = Client::new(name);
        c.key = Some(key.to_string());
        self.cl.push(c);
        self.skew.push(1_000_000 * self.cl.len() as u64 + 37);
        self.dead.push(false);
        let i = self.cl.len() - 1;
        for _ in 0..3000 {
            if self.cl[i].id.is_some() {
                break;
            }
            self.frame();
        }
        assert!(self.cl[i].id.is_some(), "{name} was never welcomed");
        i
    }

    fn local(&self, i: usize) -> u64 {
        self.now + self.skew[i]
    }

    fn id(&self, i: usize) -> u16 {
        self.cl[i].id.expect("welcomed")
    }

    /// 10 ms of everything: arrivals, the server's tick every 50 ms, the clients' frames.
    fn frame(&mut self) {
        self.frame_observed(|_, _| {});
    }

    fn frame_observed(&mut self, mut outgoing: impl FnMut(SocketAddr, &[u8])) {
        let now = self.now;
        for (from, to, b) in self.net.deliver(now) {
            if to == SERVER {
                self.core.on_datagram(addr(from), &b, now);
            } else if !self.dead[to - 1] {
                let l = self.local(to - 1);
                self.cl[to - 1].on_datagram(&b, l);
            }
        }
        self.core.poll(now);
        if now % 50 == 0 {
            self.core.step(now);
        }
        for (a, b) in self.core.take_out() {
            outgoing(a, &b);
            self.to_clients += 1;
            self.net.send(now, SERVER, (a.port() - 10_000) as usize, b);
        }
        for i in 0..self.cl.len() {
            if self.dead[i] {
                continue;
            }
            let l = self.local(i);
            for b in self.cl[i].tick(l) {
                self.net.send(now, i + 1, SERVER, b);
            }
        }
        self.now += self.step_ms;
    }

    /// `ms` of frames; `f` runs before each one.
    fn run(&mut self, ms: u64, mut f: impl FnMut(&mut World)) {
        let end = self.now + ms;
        while self.now < end {
            f(self);
            self.frame();
        }
    }

    /// Client `i` sends its player's pose at 20 Hz.
    fn walk(&mut self, i: usize, pose: Pose) {
        if self.now % 50 == 0 && self.cl[i].id.is_some() {
            let (id, l) = (self.id(i), self.local(i));
            self.cl[i].send_move(id, pose, l);
        }
    }
}

fn at(x: f32) -> Pose {
    Pose { pos: [x, 0.0, 0.0], ..Pose::default() }
}

#[test]
fn an_old_client_is_told_to_update() {
    let mut core = Core::new(Config::default());
    // A v1 HELLO: version 1, name, u64 model.
    let v1 = [b'V', b'M', 1, 1, 0, 1, b'a', 0, 0, 0, 0, 0, 0, 0, 0];
    core.on_datagram(addr(1), &v1, 0);
    let out = core.take_out();
    match Msg::decode(&out[0].1) {
        Some(Msg::Refuse { reason }) => assert!(reason.contains("protocol 1"), "{reason}"),
        m => panic!("{m:?}"),
    }
    assert!(core.player_names().is_empty());
}

#[test]
fn movement_check_uses_accepted_poses_and_server_time() {
    let mut core = Core::new(Config::default());
    core.on_datagram(addr(1), &Msg::Hello { version: vimp_proto::VERSION, name: "Ana".into() }.encode(), 0);
    let id = core.player_ids()[0];
    core.take_script_in();

    let send = |core: &mut Core, seq, client_time, server_time, x| {
        core.on_datagram(
            addr(1),
            &Msg::Move { net: id, seq, t: client_time, pose: at(x) }.encode(),
            server_time,
        );
    };
    send(&mut core, 1, 90_000, 100, 0.0);
    send(&mut core, 2, 1, 600, 1000.0);
    assert!(!core.take_script_in().iter().any(|e| matches!(e, ScriptIn::MoveSuspicious { .. })));

    send(&mut core, 3, 2, 1100, 1000.0);
    let events = core.take_script_in();
    let [ScriptIn::MoveSuspicious { id: event_id, speed, from, to }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(*event_id, id);
    assert!((*speed - 1000.0).abs() < 0.01, "{speed}");
    assert_eq!(*from, [0.0, 0.0, 0.0]);
    assert_eq!(*to, [1000.0, 0.0, 0.0]);
    assert_eq!(core.player_pos(id), Some([1000.0, 0.0, 0.0]));
    assert_eq!(core.log.iter().filter(|line| line.starts_with("suspicious movement:")).count(), 1);

    send(&mut core, 4, u32::MAX, 2100, 1001.0);
    assert!(!core.take_script_in().iter().any(|e| matches!(e, ScriptIn::MoveSuspicious { .. })));
    assert_eq!(core.log.iter().filter(|line| line.starts_with("suspicious movement:")).count(), 1);
}

#[test]
fn movement_check_ignores_stale_and_nonfinite_poses_for_sampling() {
    let mut core = Core::new(Config::default());
    core.on_datagram(addr(1), &Msg::Hello { version: vimp_proto::VERSION, name: "Ana".into() }.encode(), 0);
    let id = core.player_ids()[0];
    core.take_script_in();
    let send = |core: &mut Core, seq, now, x| {
        core.on_datagram(addr(1), &Msg::Move { net: id, seq, t: 0, pose: at(x) }.encode(), now);
    };
    send(&mut core, 1, 0, 0.0);
    send(&mut core, 1, 1000, 10_000.0);
    send(&mut core, 2, 1100, f32::NAN);
    assert!(!core.take_script_in().iter().any(|e| matches!(e, ScriptIn::MoveSuspicious { .. })));
    send(&mut core, 3, 1200, 1200.0);
    let events = core.take_script_in();
    assert!(matches!(events.as_slice(), [ScriptIn::MoveSuspicious { speed, from, to, .. }]
        if (*speed - 1000.0).abs() < 0.01 && *from == [0.0; 3] && *to == [1200.0, 0.0, 0.0]));
}

#[test]
fn movement_check_teleport_allowance_resets_the_sample() {
    let mut core = Core::new(Config::default());
    core.on_datagram(addr(1), &Msg::Hello { version: vimp_proto::VERSION, name: "Ana".into() }.encode(), 0);
    let id = core.player_ids()[0];
    core.take_script_in();
    core.on_datagram(addr(1), &Msg::Move { net: id, seq: 1, t: 0, pose: at(0.0) }.encode(), 0);
    assert!(core.allow_player_teleport(id, 1000));
    assert!(!core.allow_player_teleport(id, 0));
    assert!(!core.allow_player_teleport(id, vimp_server::MAX_MOVE_GRACE_MS + 1));
    assert!(!core.allow_player_teleport(id + 100, 1000));

    core.on_datagram(addr(1), &Msg::Move { net: id, seq: 2, t: 1, pose: at(5000.0) }.encode(), 500);
    core.on_datagram(addr(1), &Msg::Move { net: id, seq: 3, t: 2, pose: at(5000.0) }.encode(), 900);
    core.on_datagram(addr(1), &Msg::Move { net: id, seq: 4, t: 3, pose: at(5000.0) }.encode(), 1900);
    assert!(!core.take_script_in().iter().any(|e| matches!(e, ScriptIn::MoveSuspicious { .. })));
    core.on_datagram(addr(1), &Msg::Move { net: id, seq: 5, t: 4, pose: at(6000.0) }.encode(), 2900);
    assert!(core.take_script_in().iter().any(|e| matches!(e, ScriptIn::MoveSuspicious { .. })));
}

#[test]
fn movement_check_grants_grace_after_a_revive() {
    let mut core = Core::new(Config::default());
    core.on_datagram(addr(1), &Msg::Hello { version: vimp_proto::VERSION, name: "Ana".into() }.encode(), 0);
    let id = core.player_ids()[0];
    core.take_script_in();
    core.on_datagram(addr(1), &Msg::Move { net: id, seq: 1, t: 0, pose: at(0.0) }.encode(), 100);

    let health = |seq, hp, dead| Msg::Rel {
        seq,
        item: vimp_proto::Item::Node {
            net: id,
            node: vimp_proto::NODE_HEALTH,
            version: seq as u16,
            data: vimp_proto::health(hp, dead),
        },
    }
    .encode();
    core.on_datagram(addr(1), &health(1, 0, true), 200);
    core.on_datagram(addr(1), &health(2, 100, false), 201);
    core.take_script_in();

    core.on_datagram(addr(1), &Msg::Move { net: id, seq: 2, t: 1, pose: at(10_000.0) }.encode(), 5000);
    core.on_datagram(addr(1), &Msg::Move { net: id, seq: 3, t: 2, pose: at(10_000.0) }.encode(), 6200);
    assert!(!core.take_script_in().iter().any(|e| matches!(e, ScriptIn::MoveSuspicious { .. })));
    core.on_datagram(addr(1), &Msg::Move { net: id, seq: 4, t: 3, pose: at(11_000.0) }.encode(), 7200);
    assert!(core.take_script_in().iter().any(|e| matches!(e, ScriptIn::MoveSuspicious { .. })));
}

#[test]
fn a_password_server_lets_in_only_who_knows_it() {
    let mut core = Core::new(Config { password: Some("hunter2".into()), ..Config::default() });
    let refused = |core: &mut Core, b: &[u8], from: usize| {
        core.on_datagram(addr(from), b, 0);
        match core.take_out().first().and_then(|o| Msg::decode(&o.1)) {
            Some(Msg::Refuse { reason }) => reason,
            m => panic!("{m:?}"),
        }
    };
    let plain = Msg::Hello { version: vimp_proto::VERSION, name: "Ana".into() }.encode();
    assert!(refused(&mut core, &plain, 1).contains("needs a password"));
    assert!(refused(&mut core, &Msg::hello_with_password("Ana", "", "nope"), 1).contains("wrong password"));
    assert!(core.player_names().is_empty());
    // The server list sees the lock.
    core.on_datagram(addr(2), &vimp_proto::info_request(1), 0);
    let info = vimp_proto::ServerInfo::decode(&core.take_out()[0].1).unwrap();
    assert!(info.locked);
    core.on_datagram(addr(1), &Msg::hello_with_password("Ana", "0123456789abcdef0123", "hunter2"), 0);
    assert!(matches!(Msg::decode(&core.take_out()[0].1), Some(Msg::Welcome { .. })));
    assert_eq!(core.player_names().len(), 1);
}

#[test]
fn per_server_keys_keep_the_license_and_stop_a_stolen_key() {
    use vimp_server::ident::license;
    const INSTALL: &str = "0123456789abcdef0123456789abcdef01234567";
    const HERE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const ELSEWHERE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let welcome = |core: &mut Core| match core.take_out().iter().find_map(|o| Msg::decode(&o.1)) {
        Some(Msg::Welcome { id, .. }) => id,
        m => panic!("{m:?}"),
    };
    let mut core = Core::new(Config::default());
    // An older game: the license of its install's key, as before.
    core.on_datagram(addr(1), &Msg::hello_with_version("Ana", INSTALL, "", 1, "0.3.1"), 0);
    let id = welcome(&mut core);
    assert_eq!(core.player_license(id), Some(license(INSTALL).as_str()));
    // The same player with server_keys=1 (this server is in its history): the same license, now linked.
    core.on_datagram(addr(2), &Msg::hello_with_server_key("Ana", INSTALL, "", 2, "0.3.2", HERE), 1_000);
    let id = welcome(&mut core);
    assert_eq!(core.player_license(id), Some(license(INSTALL).as_str()));
    assert!(core.log.iter().any(|l| l.contains("now linked to its server key")), "{:?}", core.log);
    assert_eq!(core.links().len(), 1);
    // Someone who took the install's key from another server: refused, and told why.
    core.on_datagram(addr(3), &Msg::hello_with_version("Ana", INSTALL, "", 3, "0.3.1"), 2_000);
    match core.take_out().iter().find_map(|o| Msg::decode(&o.1)) {
        Some(Msg::Refuse { reason }) => assert!(reason.contains("server_keys"), "{reason}"),
        m => panic!("{m:?}"),
    }
    core.on_datagram(addr(4), &Msg::hello_with_server_key("Ana", INSTALL, "", 4, "0.3.2", ELSEWHERE), 2_000);
    assert!(matches!(core.take_out().iter().find_map(|o| Msg::decode(&o.1)), Some(Msg::Refuse { .. })));
    // A game new to this server says only its server key: a license of its own.
    core.on_datagram(addr(5), &Msg::hello_with_server_key("Bo", ELSEWHERE, "", 5, "0.3.2", ELSEWHERE), 3_000);
    let id = welcome(&mut core);
    assert_eq!(core.player_license(id), Some(license(ELSEWHERE).as_str()));
    assert_eq!(core.links().len(), 1, "nothing to link");
    // vimp_server_keys 0: the key at the end is not read, nothing is linked or refused.
    let mut off = Core::new(Config { server_keys: false, ..Config::default() });
    off.on_datagram(addr(1), &Msg::hello_with_server_key("Ana", INSTALL, "", 1, "0.3.2", HERE), 0);
    let id = welcome(&mut off);
    assert_eq!(off.player_license(id), Some(license(INSTALL).as_str()));
    assert!(off.links().is_empty());
}

#[test]
fn a_server_lets_in_only_its_version_or_newer() {
    let mut core = Core::new(Config { min_client: Some("0.2.9-beta.2".into()), ..Config::default() });
    let answer = |core: &mut Core, b: &[u8], from: usize| {
        core.on_datagram(addr(from), b, 0);
        Msg::decode(&core.take_out()[0].1)
    };
    // No version in its HELLO: a client before 0.2.9-beta.2.
    match answer(&mut core, &Msg::hello_with_session("Old", "", "", 1), 1) {
        Some(Msg::Refuse { reason }) => assert!(reason.contains("0.2.9-beta.2"), "{reason}"),
        m => panic!("{m:?}"),
    }
    match answer(&mut core, &Msg::hello_with_version("Beta1", "", "", 2, "0.2.9-beta.1"), 2) {
        Some(Msg::Refuse { reason }) => assert!(reason.contains("0.2.9-beta.2"), "{reason}"),
        m => panic!("{m:?}"),
    }
    match answer(&mut core, &Msg::hello_with_version("Stable", "", "", 3, "0.2.8"), 3) {
        Some(Msg::Refuse { .. }) => {}
        m => panic!("{m:?}"),
    }
    assert!(core.player_names().is_empty());
    assert!(matches!(answer(&mut core, &Msg::hello_with_version("Same", "", "", 4, "0.2.9-beta.2"), 4), Some(Msg::Welcome { .. })));
    assert!(matches!(answer(&mut core, &Msg::hello_with_version("Newer", "", "", 5, "0.3.0"), 5), Some(Msg::Welcome { .. })));
    assert_eq!(core.player_names().len(), 2);
    // Off: anyone, as before.
    let mut open = Core::new(Config::default());
    assert!(matches!(answer(&mut open, &Msg::hello_with_session("Old", "", "", 1), 1), Some(Msg::Welcome { .. })));
}

#[test]
fn tick_rate_and_range_stay_within_limits_and_welcome_says_the_rate() {
    let mut c = Config::default();
    assert_eq!((c.tick_hz, c.range_in, c.range_out), (20, 300.0, 350.0));
    assert_eq!(c.set_tick_hz(5), vimp_proto::MIN_TICK_HZ);
    assert_eq!(c.set_tick_hz(200), vimp_proto::MAX_TICK_HZ);
    assert_eq!(c.set_tick_hz(128), 128);
    assert_eq!(c.set_range(20.0), vimp_proto::MIN_RANGE);
    assert_eq!(c.set_range(600.0), 600.0);
    assert_eq!(c.range_out, 650.0);
    c.set_tick_hz(30);
    let mut core = Core::new(c);
    core.on_datagram(addr(1), &Msg::Hello { version: vimp_proto::VERSION, name: "Ana".into() }.encode(), 0);
    match Msg::decode(&core.take_out()[0].1) {
        Some(Msg::Welcome { tick_hz, .. }) => assert_eq!(tick_hz, 30),
        m => panic!("{m:?}"),
    }
}

#[test]
fn the_shared_clock_is_known_within_a_few_ms() {
    let mut w = World::new(Conditions::bad(0.10), 3);
    let a = w.add("Ana");
    w.run(3000, |_| {});
    let est = w.cl[a].server_now(w.local(a)).unwrap();
    let err = (est as i64 - w.now as i64).abs();
    // Delay 40 ms plus up to 80 ms of jitter each way: the quickest exchange is nearly symmetric.
    assert!(err <= 45, "clock off by {err} ms");
}

#[test]
fn a_late_joiner_gets_the_name_and_model_with_30_percent_loss() {
    for seed in 1..=5 {
        let mut w = World::new(Conditions::bad(0.30), seed);
        let a = w.add("Ana");
        w.run(2000, |w| w.walk(a, at(1.0)));
        let ida = w.id(a);
        w.cl[a].set_node(ida, NODE_APPEARANCE, appearance(0xFBF1_DAE4_1545_B75D, 42));
        w.run(5000, |w| w.walk(a, at(1.0)));
        let b = w.add("Beto");
        w.run(5000, |w| w.walk(a, at(1.0)));
        let r = w.cl[b].remotes.get(&ida).unwrap_or_else(|| panic!("seed {seed}: B does not know A"));
        assert_eq!(r.nodes[&NODE_IDENTITY].1, b"Ana".to_vec());
        assert_eq!(read_appearance(&r.nodes[&NODE_APPEARANCE].1), Some((0xFBF1_DAE4_1545_B75D, 42)));
        assert!(!r.timeline.is_empty());
    }
}

#[test]
fn a_display_name_reaches_who_sees_the_player_and_who_joins_later() {
    let mut w = World::new(Conditions::bad(0.10), 3);
    let a = w.add("Ana");
    let b = w.add("Beto");
    w.run(3000, |w| { w.walk(a, at(1.0)); w.walk(b, at(2.0)); });
    let ida = w.id(a);
    assert_eq!(w.cl[b].remotes[&ida].nodes[&NODE_IDENTITY].1, b"Ana".to_vec());
    // A script names her: control characters go, the name is cut to 32 bytes.
    assert!(w.core.set_shown_name(ida, "  Maria\u{7} Delgado  "));
    assert!(!w.core.set_shown_name(9999, "Nobody"));
    w.run(3000, |w| { w.walk(a, at(1.0)); w.walk(b, at(2.0)); });
    assert_eq!(w.cl[b].remotes[&ida].nodes[&NODE_IDENTITY].1, b"Maria Delgado".to_vec());
    assert_eq!(w.core.player_shown_name(ida), Some("Maria Delgado"));
    // Her own name is what the server still goes by.
    assert_eq!(w.core.player_name(ida), Some("Ana"));
    // Who joins later gets the shown name with the rest.
    let c = w.add("Caro");
    w.run(4000, |w| { w.walk(a, at(1.0)); w.walk(c, at(3.0)); });
    assert_eq!(w.cl[c].remotes[&ida].nodes[&NODE_IDENTITY].1, b"Maria Delgado".to_vec());
    // The player cannot change it itself: the name is the server's.
    w.cl[a].set_node(ida, NODE_IDENTITY, b"Hacker".to_vec());
    w.run(2000, |w| { w.walk(a, at(1.0)); w.walk(b, at(2.0)); });
    assert_eq!(w.cl[b].remotes[&ida].nodes[&NODE_IDENTITY].1, b"Maria Delgado".to_vec());
    // An empty name gives her own back; a long one is cut.
    assert!(w.core.set_shown_name(ida, ""));
    assert_eq!(w.core.player_shown_name(ida), Some("Ana"));
    assert!(w.core.set_shown_name(ida, &"x".repeat(80)));
    assert_eq!(w.core.player_shown_name(ida).map(str::len), Some(32));
    w.run(3000, |w| { w.walk(a, at(1.0)); w.walk(b, at(2.0)); });
    assert_eq!(w.cl[b].remotes[&ida].nodes[&NODE_IDENTITY].1.len(), 32);
}

#[test]
fn a_vehicles_state_node_reaches_whoever_joins_later() {
    let mut w = World::new(Conditions::bad(0.10), 7);
    let a = w.add("A");
    w.cl[a].claim(1, ENTITY_VEHICLE);
    w.run(2000, |w| w.walk(a, at(0.0)));
    let car = w.cl[a].mine[&1];
    let first = vec![0u8, 0, 0, 0, 250, 250, 0, 1, 0, 0, 0];
    let newest = vec![1u8, 0, 2, 0, 200, 250, 1, 0x34, 0x12, 0xFE, 0xCA];
    w.cl[a].set_node(car, NODE_VEHSTATE, first);
    w.run(500, |w| w.walk(a, at(0.0)));
    w.cl[a].set_node(car, NODE_VEHSTATE, newest.clone());
    let t = w.local(a);
    w.cl[a].send_vehicle_move(car, at(1.0), t);
    w.run(1000, |w| w.walk(a, at(0.0)));
    let b = w.add("B");
    w.run(3000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    assert_eq!(w.cl[b].remotes[&car].nodes[&NODE_VEHSTATE].1, newest);
}

#[test]
fn plates_follow_individual_vehicles_across_late_negotiation_and_range() {
    use vimp_proto::{blob::KIND_HELLO_PLATES, NODE_PLATE};
    let mut w = World::new(Conditions::bad(0.10), 7);
    let owner = w.add("Owner");
    let old = w.add("Legacy");
    w.cl[owner].send_blob(KIND_HELLO_PLATES, &[]);
    for local in [1, 2] {
        w.cl[owner].claim(local, ENTITY_VEHICLE);
    }
    w.run(2000, |w| w.walk(owner, at(0.0)));
    assert!(w.cl[owner].blobs.contains(&(KIND_HELLO_PLATES, vec![])));
    let (a, b) = (w.cl[owner].mine[&1], w.cl[owner].mine[&2]);
    w.cl[owner].set_node(a, NODE_PLATE, b"\0A  0123Z".to_vec());
    assert!(w.core.set_vehicle_plate(b, "unit 2"));
    let drive = |w: &mut World| {
        if w.now % 50 == 0 {
            let t = w.local(owner);
            w.cl[owner].send_vehicle_move(a, at(1.0), t);
            w.cl[owner].send_vehicle_move(b, at(2.0), t);
        }
    };
    w.run(1500, drive);
    let late = w.add("Late");
    w.run(1500, drive);
    for car in [a, b] {
        assert!(!w.cl[late].remotes[&car].nodes.contains_key(&NODE_PLATE));
    }
    w.cl[late].send_blob(KIND_HELLO_PLATES, &[]);
    w.run(1500, drive);
    for who in [owner, late] {
        assert_eq!(w.cl[who].remotes[&a].nodes[&NODE_PLATE], (1, b"\0A  0123Z".to_vec()));
        assert_eq!(w.cl[who].remotes[&b].nodes[&NODE_PLATE], (1, b"\x01UNIT 2".to_vec()));
    }
    w.run(1500, |w| {
        drive(w);
        w.walk(late, at(500.0));
    });
    assert!(!w.cl[late].remotes.contains_key(&a));
    assert!(w.core.set_vehicle_plate(a, "renamed"));
    w.run(1000, drive);
    assert!(!w.cl[late].remotes.contains_key(&a));
    w.run(2000, |w| {
        drive(w);
        w.walk(late, at(1.0));
    });
    assert_eq!(w.cl[late].remotes[&a].nodes[&NODE_PLATE], (2, b"\x01RENAMED".to_vec()));
    assert_eq!(w.cl[late].remotes[&b].nodes[&NODE_PLATE], (1, b"\x01UNIT 2".to_vec()));
    assert!(w.cl[old].blobs.iter().all(|(k, _)| *k != KIND_HELLO_PLATES));
    for car in [a, b] {
        assert!(!w.cl[old].remotes[&car].nodes.contains_key(&NODE_PLATE));
    }
}

#[test]
fn a_players_outfit_parts_reach_whoever_joins_later() {
    // A list of 30 items goes in two parts (nodes 9 and 10); a later one of 5 in one part, whose fold tells the
    // receiver the stored second part is stale. Every part is kept as any node.
    let part = |parts: u8, total: u8, fold: u32, items: std::ops::Range<u32>| {
        let mut d = vec![1u8, parts, total, 0];
        d.extend_from_slice(&fold.to_le_bytes());
        for i in items {
            d.extend_from_slice(&(0x1000_0000 + i).to_le_bytes());
            d.extend_from_slice(&(i % 3).to_le_bytes());
        }
        d
    };
    let mut w = World::new(Conditions::bad(0.10), 11);
    let a = w.add("A");
    w.run(2000, |w| w.walk(a, at(0.0)));
    let ida = w.id(a);
    let (p0, p1) = (part(2, 30, 0xAAAA_0001, 0..24), part(2, 30, 0xAAAA_0001, 24..30));
    assert!(p0.len() <= 200 && p1.len() == 8 + 6 * 8);
    w.cl[a].set_node(ida, NODE_OUTFIT, p0.clone());
    w.cl[a].set_node(ida, NODE_OUTFIT + 1, p1.clone());
    let b = w.add("B");
    w.run(3000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    assert_eq!(w.cl[b].remotes[&ida].nodes[&NODE_OUTFIT].1, p0);
    assert_eq!(w.cl[b].remotes[&ida].nodes[&(NODE_OUTFIT + 1)].1, p1);
    let newer = part(1, 5, 0xBBBB_0002, 0..5);
    w.cl[a].set_node(ida, NODE_OUTFIT, newer.clone());
    w.run(1000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    assert_eq!(w.cl[b].remotes[&ida].nodes[&NODE_OUTFIT].1, newer, "B is told the change");
    let c = w.add("C");
    w.run(3000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
        w.walk(c, at(-5.0));
    });
    assert_eq!(w.cl[c].remotes[&ida].nodes[&NODE_OUTFIT].1, newer, "C, who joined later, gets the newest first part");
    assert_eq!(w.cl[c].remotes[&ida].nodes[&(NODE_OUTFIT + 1)].1, p1, "and the stale second part, which its fold sets apart");
}

#[test]
fn the_newest_node_wins_whatever_is_lost_or_reordered() {
    for seed in 1..=5 {
        let mut w = World::new(Conditions::bad(0.30), seed);
        let (a, b) = (w.add("Ana"), w.add("Beto"));
        w.run(2000, |w| w.walk(a, at(0.0)));
        let ida = w.id(a);
        let mut n = 0u64;
        w.run(3000, |w| {
            w.walk(a, at(0.0));
            if w.now % 120 == 0 && n < 20 {
                n += 1;
                w.cl[a].set_node(ida, NODE_APPEARANCE, appearance(n, 0));
            }
        });
        w.run(5000, |w| w.walk(a, at(0.0)));
        let got = read_appearance(&w.cl[b].remotes[&ida].nodes[&NODE_APPEARANCE].1);
        assert_eq!(got, Some((20, 0)), "seed {seed}");
    }
}

#[test]
fn events_arrive_once_in_order_and_on_time_with_30_percent_loss() {
    for seed in 1..=5 {
        let mut w = World::new(Conditions::bad(0.30), seed);
        let (a, b) = (w.add("Ana"), w.add("Beto"));
        w.run(3000, |w| w.walk(a, at(0.0)));
        let ida = w.id(a);
        let mut sent = Vec::new();
        w.run(5000, |w| {
            w.walk(a, at(0.0));
            if w.now % 100 == 0 && sent.len() < 50 {
                let i = sent.len() as u8 + 1;
                let l = w.local(a);
                w.cl[a].event(ida, EVENT_JUMP, vec![i], l);
                sent.push((i, w.now));
            }
        });
        w.run(8000, |w| w.walk(a, at(0.0)));
        let got: Vec<(u8, u32)> = w.cl[b].events.iter().map(|e| (e.3[0], e.1)).collect();
        assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), (1..=50).collect::<Vec<u8>>(), "seed {seed}");
        // Each event carries when it happened on the shared clock, however late it arrived.
        for ((_, t), (_, real)) in got.iter().zip(&sent) {
            assert!((*t as i64 - *real as i64).abs() <= 45, "seed {seed}: event at {t}, happened at {real}");
        }
    }
}

#[test]
fn range_decides_who_is_known() {
    let mut w = World::new(Conditions::bad(0.10), 9);
    let (a, b) = (w.add("Ana"), w.add("Beto"));
    let walk_both = |xa: f32| move |w: &mut World| {
        w.walk(a, at(xa));
        w.walk(b, at(1000.0));
    };
    w.run(3000, walk_both(0.0));
    let ida = w.id(a);
    assert!(!w.cl[b].remotes.contains_key(&ida), "1000 m apart");
    w.run(3000, walk_both(900.0));
    assert!(w.cl[b].remotes.contains_key(&ida), "100 m apart");
    assert_eq!(w.cl[b].remotes[&ida].nodes[&NODE_IDENTITY].1, b"Ana".to_vec());
    w.run(3000, walk_both(5000.0));
    assert!(!w.cl[b].remotes.contains_key(&ida), "4 km apart");
}

#[test]
fn a_claimed_vehicle_is_shared_and_goes_with_its_owner() {
    let mut w = World::new(Conditions::bad(0.30), 5);
    let (a, b) = (w.add("Ana"), w.add("Beto"));
    w.run(2000, |w| w.walk(a, at(0.0)));
    w.cl[a].claim(7, ENTITY_VEHICLE);
    w.run(3000, |w| w.walk(a, at(0.0)));
    let car = *w.cl[a].mine.get(&7).expect("A got a network id for its car");
    w.run(3000, |w| {
        w.walk(a, at(0.0));
        if w.now % 50 == 0 {
            let l = w.local(a);
            w.cl[a].send_move(car, at(3.0), l);
        }
    });
    let ida = w.id(a);
    let r = &w.cl[b].remotes[&car];
    assert_eq!((r.owner, r.kind), (ida, ENTITY_VEHICLE));
    // A leaves: both A and the car go. (BYE is not resent: with 30 % loss, 3 of them all went missing 1 time in 37,
    // and which ones depends on every datagram before; 8 make that about 1 in 15,000.)
    for _ in 0..8 {
        let bye = w.cl[a].bye();
        w.net.send(w.now, a + 1, SERVER, bye);
    }
    w.dead[a] = true;
    w.run(5000, |_| {});
    assert!(w.cl[b].remotes.is_empty(), "{:?}", w.cl[b].remotes.keys().collect::<Vec<_>>());
}

/// A car's spin (how fast its heading, pitch and roll turn) goes from its owner to whoever sees it, over a lossy
/// network, and a pose without one (a ped, an older client) arrives without one.
#[test]
fn a_cars_spin_reaches_the_others_with_its_pose() {
    let mut w = World::new(Conditions::bad(0.30), 17);
    let (a, b) = (w.add("Ana"), w.add("Beto"));
    w.run(2000, |w| w.walk(a, at(0.0)));
    w.cl[a].claim(7, ENTITY_VEHICLE);
    w.run(3000, |w| w.walk(a, at(0.0)));
    let car = *w.cl[a].mine.get(&7).expect("A got a network id for its car");
    let spin = Some([0.125, -0.25, 1.5]);
    w.run(3000, |w| {
        w.walk(a, at(0.0));
        if w.now % 50 == 0 {
            let l = w.local(a);
            w.cl[a].send_vehicle_move(car, Pose { spin, ..at(3.0) }, l);
        }
    });
    let tl = &w.cl[b].remotes[&car].timeline;
    assert!(tl.len() > 10);
    for i in 0..tl.len() {
        assert_eq!(tl.nth(i).unwrap().1.spin, spin, "pose {i} of the car");
    }
    let ida = w.id(a);
    let me = &w.cl[b].remotes[&ida].timeline;
    assert!(me.len() > 10 && (0..me.len()).all(|i| me.nth(i).unwrap().1.spin.is_none()), "Ana walks: no spin");
}

/// The in-game player list (KIND_HELLO_PLAYERS): the whole server, a player out of range too, and again at every
/// join and leave. Before (2026-12-12) the list knew only the players in range, so one 300 m away was gone from it.
#[test]
fn the_player_list_has_everyone_far_or_near_and_follows_joins_and_leaves() {
    use vimp_proto::blob;
    let mut w = World::new(Conditions::bad(0.30), 41);
    let (a, b) = (w.add("Ana"), w.add("Beto"));
    let last = |c: &Client| -> Option<Vec<(u16, String)>> {
        c.blobs.iter().rev().find(|(k, _)| *k == blob::KIND_PLAYERS).and_then(|(_, body)| blob::read_players(body))
    };
    // Only who asked is sent the list.
    w.cl[a].send_blob(blob::KIND_HELLO_PLAYERS, &[]);
    let walk = |w: &mut World| {
        w.walk(a, at(0.0));
        w.walk(b, at(4000.0));
    };
    w.run(3000, walk);
    let (ida, idb) = (w.id(a), w.id(b));
    assert!(!w.cl[a].remotes.contains_key(&idb), "4 km apart: out of range");
    assert_eq!(last(&w.cl[a]), Some(vec![(ida, "Ana".into()), (idb, "Beto".into())]), "Beto is listed, far as he is");
    assert_eq!(last(&w.cl[b]), None, "Beto never asked");
    // Someone joins: the list again.
    let c = w.add("Carla");
    w.run(2000, walk);
    let idc = w.id(c);
    assert_eq!(last(&w.cl[a]), Some(vec![(ida, "Ana".into()), (idb, "Beto".into()), (idc, "Carla".into())]));
    // Someone leaves: the list again, without them.
    for _ in 0..8 {
        let bye = w.cl[b].bye();
        w.net.send(w.now, b + 1, SERVER, bye);
    }
    w.dead[b] = true;
    w.run(3000, |w| w.walk(a, at(0.0)));
    assert_eq!(last(&w.cl[a]), Some(vec![(ida, "Ana".into()), (idc, "Carla".into())]));
}

/// Global map blips are an opt-in stream: the playerblips resource's Config.Global, the resource running and the
/// client capability all matter.
#[test]
fn global_blips_are_gated_and_follow_far_players_life_and_disconnects() {
    use vimp_proto::blob;
    let mut w = World::new(Conditions::PERFECT, 47);
    w.core.set_global_blips(true);
    let (a, b) = (w.add("Ana"), w.add("Beto"));
    w.cl[a].send_blob(blob::KIND_HELLO_GLOBAL_BLIPS, &[]);
    let walk = |w: &mut World| {
        w.walk(a, at(0.0));
        w.walk(b, at(4000.0));
    };
    w.run(3000, walk);
    let (ida, idb) = (w.id(a), w.id(b));
    assert!(w.cl[a].global_blips, "the capable peer negotiated the feature");
    assert!(w.cl[b].global_blip_packets.is_empty(), "a peer that did not ask receives no position messages");
    assert!(!w.cl[a].remotes.contains_key(&idb), "Beto is outside proximity replication");
    let latest = |c: &Client| {
        c.global_blip_packets.iter().rev().find_map(|m| match m {
            Msg::GlobalBlips { players, .. } => Some(players.clone()),
            _ => None,
        })
    };
    assert!(latest(&w.cl[a]).is_some_and(|players| players.iter().any(|(id, _)| *id == idb)),
        "the far player's position is present");

    w.cl[b].set_node(idb, NODE_HEALTH, health(0, true));
    w.run(1100, walk);
    assert!(latest(&w.cl[a]).is_some_and(|players| players.iter().all(|(id, _)| *id != idb)),
        "death removes the player's position from the complete snapshot");

    w.cl[b].set_node(idb, NODE_HEALTH, health(100, false));
    w.run(1100, walk);
    assert!(latest(&w.cl[a]).is_some_and(|players| players.iter().any(|(id, _)| *id == idb)),
        "respawn returns the fresh position");

    let bye = w.cl[b].bye();
    w.net.send(w.now, b + 1, SERVER, bye);
    w.dead[b] = true;
    w.run(1100, |w| w.walk(a, at(0.0)));
    assert!(latest(&w.cl[a]).is_some_and(|players| players.iter().all(|(id, _)| *id != idb)),
        "disconnect removes the player from the next full snapshot");
    assert_ne!(ida, idb);
}

#[test]
fn global_blips_send_no_positions_when_disabled_or_resource_is_absent() {
    use vimp_proto::blob;

    let mut disabled = World::new(Conditions::PERFECT, 49);
    let (a, b) = (disabled.add("Ana"), disabled.add("Beto"));
    disabled.cl[a].send_blob(blob::KIND_HELLO_GLOBAL_BLIPS, &[]);
    disabled.run(1500, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(4000.0));
    });
    assert!(disabled.cl[a].global_blips, "the capability is acknowledged: the resource may turn it on later");
    assert!(disabled.cl[a].global_blip_packets.is_empty(), "off until playerblips' Config.Global turns it on");

    let mut no_resource = World::new(Conditions::PERFECT, 51);
    no_resource.core.set_global_blips(true);
    no_resource.core.set_features(vimp_server::features::Features::NONE);
    assert!(!no_resource.core.global_blips(), "stopping playerblips turns global blips off");
    no_resource.core.set_global_blips(true);
    let (a, b) = (no_resource.add("Ana"), no_resource.add("Beto"));
    no_resource.cl[a].send_blob(blob::KIND_HELLO_GLOBAL_BLIPS, &[]);
    no_resource.run(2000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(4000.0));
    });
    assert!(no_resource.cl[a].global_blips, "the protocol capability may be acknowledged");
    assert!(no_resource.cl[a].global_blip_packets.is_empty(), "without playerblips, positions are never sent");
}

/// How old, on average, the newest pose of A that B holds is, and how long A's events take to reach B (sender's
/// clock to B's), over an internet-like network (25 ms each way, up to 20 ms of jitter, `loss`).
fn freshness(instant: bool, loss: f64, seed: u64) -> (f64, f64) {
    let cond = Conditions { loss, duplicate: 0.0, delay_ms: 25, jitter_ms: 20 };
    let mut w = World::new(cond, seed);
    w.core.cfg.relay_instant = instant;
    let (a, b) = (w.add("Ana"), w.add("Beto"));
    w.run(3000, |w| w.walk(a, at(0.0)));
    let ida = w.id(a);
    let (mut age, mut n, mut ev, mut m, mut seen) = (0u64, 0u64, 0u64, 0u64, w.cl[b].events.len());
    w.run(20_000, |w| {
        w.walk(a, at(0.0));
        if w.now % 170 == 0 {
            let l = w.local(a);
            w.cl[a].event(ida, EVENT_SHOOT, vec![0; 12], l);
        }
        let Some(st) = w.cl[b].server_now(w.local(b)) else { return };
        if let Some(last) = w.cl[b].remotes.get(&ida).and_then(|r| r.timeline.last_t()) {
            age += st.wrapping_sub(last) as u64;
            n += 1;
        }
        for e in &w.cl[b].events[seen..] {
            ev += st.wrapping_sub(e.1) as u64;
            m += 1;
        }
        seen = w.cl[b].events.len();
    });
    (age as f64 / n.max(1) as f64, ev as f64 / m.max(1) as f64)
}

#[test]
fn instant_relay_gets_poses_and_events_there_sooner() {
    let (tick_pose, tick_ev) = freshness(false, 0.0, 11);
    let (inst_pose, inst_ev) = freshness(true, 0.0, 11);
    let (tick_pose_l, tick_ev_l) = freshness(false, 0.05, 12);
    let (inst_pose_l, inst_ev_l) = freshness(true, 0.05, 12);
    eprintln!(
        "newest pose age / event delay, ms: tick {tick_pose:.0} / {tick_ev:.0}, instant {inst_pose:.0} / {inst_ev:.0}; \
         with 5 % loss: tick {tick_pose_l:.0} / {tick_ev_l:.0}, instant {inst_pose_l:.0} / {inst_ev_l:.0}"
    );
    // The sim sends its poses on the tick's own 50 ms grid, so a pose waits less for the tick here than in a game.
    assert!(inst_pose + 8.0 < tick_pose, "poses: instant {inst_pose:.0} ms, tick {tick_pose:.0} ms");
    assert!(inst_ev + 15.0 < tick_ev, "events: instant {inst_ev:.0} ms, tick {tick_ev:.0} ms");
    assert!(inst_ev_l + 30.0 < tick_ev_l, "events with loss: instant {inst_ev_l:.0} ms, tick {tick_ev_l:.0} ms");
}

/// `n` players walking near each other, each sending at 20 Hz on its own 10 ms slot: datagrams a second each client
/// gets from the server, and how old the newest pose of player 0 is at player 1.
fn crowd(n: usize, instant: bool, batch_ms: u64) -> (f64, f64) {
    let cond = Conditions { loss: 0.0, duplicate: 0.0, delay_ms: 25, jitter_ms: 20 };
    let mut w = World::new(cond, 21);
    w.step_ms = 1;
    w.core.cfg.relay_instant = instant;
    w.core.cfg.relay_batch_ms = batch_ms;
    let ids: Vec<usize> = (0..n).map(|i| w.add(&format!("P{i}"))).collect();
    let send = |w: &mut World| {
        for &i in &ids {
            if w.now % 50 == (i as u64 * 7) % 50 && w.cl[i].id.is_some() {
                let (id, l) = (w.id(i), w.local(i));
                w.cl[i].send_move(id, at(i as f32 * 2.0), l);
            }
        }
    };
    w.run(3000, send);
    let id0 = w.id(ids[0]);
    let start = w.to_clients;
    let (mut age, mut k) = (0u64, 0u64);
    w.run(10_000, |w| {
        send(w);
        let Some(st) = w.cl[ids[1]].server_now(w.local(ids[1])) else { return };
        if let Some(last) = w.cl[ids[1]].remotes.get(&id0).and_then(|r| r.timeline.last_t()) {
            age += st.wrapping_sub(last) as u64;
            k += 1;
        }
    });
    ((w.to_clients - start) as f64 / 10.0 / n as f64, age as f64 / k.max(1) as f64)
}

#[test]
fn a_crowd_gets_its_poses_soon_in_few_datagrams() {
    let n = 32;
    let (tick_pkts, tick_age) = crowd(n, false, 10);
    let (each_pkts, each_age) = crowd(n, true, 0);
    let (batch_pkts, batch_age) = crowd(n, true, 10);
    eprintln!(
        "{n} players, datagrams a second per client / newest pose age: tick {tick_pkts:.0} / {tick_age:.0} ms, \
         instant each {each_pkts:.0} / {each_age:.0} ms, instant batched 10 ms {batch_pkts:.0} / {batch_age:.0} ms"
    );
    assert!(each_pkts > 400.0, "instant, one per pose: {each_pkts:.0} a second");
    // ~100 batches and the tick's 20 snapshots (empty when every pose already went: they keep the line alive).
    assert!(batch_pkts <= 125.0, "batched: {batch_pkts:.0} a second");
    assert!(batch_age + 5.0 < tick_age, "batched {batch_age:.0} ms vs tick {tick_age:.0} ms");
    // A few players: poses seldom come within 10 ms of each other for one client, so they hardly wait (~1 ms).
    let (few_each_pkts, few_each) = crowd(3, true, 0);
    let (few_batch_pkts, few_batch) = crowd(3, true, 10);
    eprintln!("3 players: each {few_each_pkts:.0}/s {few_each:.1} ms, batched {few_batch_pkts:.0}/s {few_batch:.1} ms");
    assert!(few_batch <= few_each + 3.0, "3 players: batched {few_batch:.1} ms vs each {few_each:.1} ms");
}

/// A real recording (Larp 1, walking, running, a car) through the server, as B would draw it
/// `delay` ms behind the shared clock: how far from where A really was.
fn replay(loss: f64, seed: u64, delay: u32) -> (f32, f32) {
    let (rows, _) = rec::parse(include_str!("../../testdata/rec-larp1.csv"));
    let mut w = World::new(Conditions::bad(loss), seed);
    let (a, b) = (w.add("Ana"), w.add("Beto"));
    w.run(2000, |w| w.walk(a, rows[0].1));
    let ida = w.id(a);
    let start = w.now;
    let len = rows.last().unwrap().0;
    let mut errs = Vec::new();
    w.run(len, |w| {
        let t = w.now - start;
        w.walk(a, rec::at(&rows, t));
        // B draws a frame every 10 ms once A's pose timeline is going.
        let Some(r) = w.cl[b].remotes.get(&ida) else { return };
        let Some(st) = w.cl[b].server_now(w.local(b)) else { return };
        let show = st.wrapping_sub(delay);
        let (Some(p), true) = (r.timeline.at(show), (show as u64) > start + 500) else { return };
        let truth = rec::at(&rows, show as u64 - start);
        errs.push(p.dist2(&truth).sqrt());
    });
    errs.sort_by(f32::total_cmp);
    let avg = errs.iter().sum::<f32>() / errs.len() as f32;
    let p95 = errs[errs.len() * 95 / 100];
    println!("replay loss {loss} seed {seed} delay {delay} ms: {} frames, avg {avg:.3} m, p95 {p95:.3} m", errs.len());
    (avg, p95)
}

#[test]
fn a_recording_replays_closely_with_10_percent_loss() {
    for seed in 1..=3 {
        let (avg, p95) = replay(0.10, seed, 150);
        assert!(avg < 0.05 && p95 < 0.20, "avg {avg}, p95 {p95}");
    }
}

#[test]
fn a_recording_replays_closely_with_30_percent_loss() {
    for seed in 1..=3 {
        let (avg, p95) = replay(0.30, seed, 150);
        assert!(avg < 0.08 && p95 < 0.30, "avg {avg}, p95 {p95}");
    }
}

/// A game does not send its pose in step with the server's tick: frames come when they come (60 or 45 fps, a
/// stall), so two MOVEs sometimes land between two ticks and none before the next. The server used to forward
/// only the newest pose it held at each tick: the one before it was lost on a perfect network, and the others drew
/// a gap of 100 ms there. Every pose that arrives must reach the others.
#[test]
fn every_pose_reaches_the_others_whatever_the_senders_rhythm() {
    let mut w = World::new(Conditions::PERFECT, 3);
    let (a, b) = (w.add("Ana"), w.add("Beto"));
    w.run(1000, |w| w.walk(a, at(0.0)));
    let ida = w.id(a);
    // 40 poses at 40 ms (a game sending a little faster than the tick), then at 30/60 ms (frames of uneven length).
    let mut sent = 0u32;
    let mut next = w.now + 10;
    let gaps = [40u64, 40, 30, 60, 40, 30, 60, 40];
    w.run(2400, |w| {
        if w.now >= next && sent < 50 {
            let l = w.local(a);
            w.cl[a].send_move(ida, at(sent as f32), l);
            next = w.now + gaps[sent as usize % gaps.len()];
            sent += 1;
        }
    });
    assert_eq!(sent, 50);
    let r = &w.cl[b].remotes[&ida];
    // The 1000 ms of standing before (at most 20 poses) are in the timeline too; it keeps 64.
    let moving = (0..r.timeline.len()).filter(|&i| r.timeline.nth(i).is_some_and(|(_, p)| p.pos[0] > 0.5)).count();
    assert_eq!(moving, 49, "poses that moved (all but the first, at x 0) seen by B");
}

/// With the instant relay a player is sent poses at most once in `relay_batch_ms`. Poses of one sender that come
/// bunched within that window (a hitch of its game, a burst on its link) must each reach the others: the batch used
/// to keep only the newest of them, and the others drew a straight line where the sender had turned.
#[test]
fn bunched_poses_all_reach_the_others_through_the_batch() {
    let mut w = World::new(Conditions::PERFECT, 5);
    w.step_ms = 1;
    w.core.cfg.relay_instant = true;
    w.core.cfg.relay_batch_ms = 10;
    let (a, b) = (w.add("Ana"), w.add("Beto"));
    w.run(1000, |w| w.walk(a, at(0.0)));
    let ida = w.id(a);
    // 10 bursts of 3 poses 2 ms apart (a stalled game sending what it owed), a burst every 150 ms.
    let mut sent = 0u32;
    let start = w.now;
    w.run(1600, |w| {
        let since = w.now - start;
        if since % 150 < 6 && since % 2 == 0 && sent < 30 {
            let l = w.local(a);
            w.cl[a].send_move(ida, at(1.0 + sent as f32), l);
            sent += 1;
        }
    });
    assert_eq!(sent, 30);
    let r = &w.cl[b].remotes[&ida];
    let moving = (0..r.timeline.len()).filter(|&i| r.timeline.nth(i).is_some_and(|(_, p)| p.pos[0] > 0.5)).count();
    assert_eq!(moving, 30, "bunched poses seen by B");
}

// ---- stage 2: vehicles, weapons, health --------------------------------------------------------

use vimp_proto::{
    health, read_health, read_shot, read_vehicle, read_weapon, shot, vehicle, weapon, ENTITY_PLAYER, EVENT_ENTER_VEHICLE,
    EVENT_LEAVE_VEHICLE, EVENT_SHOOT, NODE_HEALTH, NODE_VEHICLE, NODE_WEAPON,
};

/// A ride, with 30 % loss: A gets in its own car and drives; B, coming later, sees the car (A's),
/// A in its driver's seat and A's getting in; B gets in as a passenger of A's car, and A sees B
/// in its own car's seat 0; A gets out.
#[test]
fn a_ride_in_someone_elses_car() {
    for seed in 1..=3 {
        let mut w = World::new(Conditions::bad(0.30), seed);
        let a = w.add("Ana");
        let ida = w.id(a);
        w.run(1000, |w| w.walk(a, at(0.0)));
        w.cl[a].claim(1, ENTITY_VEHICLE);
        w.run(3000, |w| w.walk(a, at(0.0)));
        let car = w.cl[a].mine[&1];
        w.cl[a].set_node(car, NODE_APPEARANCE, appearance(0xCA4, 0));
        let l = w.local(a);
        w.cl[a].event(ida, EVENT_ENTER_VEHICLE, vehicle(car, -1), l);
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(car, -1));
        let drive = |w: &mut World| {
            if w.now % 50 == 0 {
                let x = (w.now as f32) / 1000.0;
                let l = w.local(0);
                let pose = Pose { pos: [x, 0.0, 0.0], vel: [1.0, 0.0, 0.0], rot: [3.0, -1.0], ..Pose::default() };
                w.cl[0].send_move(car, pose, l);
                w.walk(0, pose);
            }
        };
        w.run(2000, drive);
        let b = w.add("Beto");
        w.run(4000, |w| {
            drive(w);
            w.walk(b, at(5.0));
        });
        let rc = w.cl[b].remotes.get(&car).unwrap_or_else(|| panic!("seed {seed}: B does not see the car"));
        assert_eq!((rc.owner, rc.kind), (ida, ENTITY_VEHICLE));
        assert_eq!(read_appearance(&rc.nodes[&NODE_APPEARANCE].1), Some((0xCA4, 0)));
        let last = rc.timeline.at(rc.timeline.last_t().unwrap()).unwrap();
        assert!(last.rot == [3.0, -1.0], "pitch and roll travel: {:?}", last.rot);
        let ra = &w.cl[b].remotes[&ida];
        assert_eq!(ra.kind, ENTITY_PLAYER);
        assert_eq!(read_vehicle(&ra.nodes[&NODE_VEHICLE].1), Some((car, -1)), "B knows A drives the car");
        // B joined after A got in: the event is gone, the node is what tells it.
        assert!(w.cl[b].events.is_empty());

        // B gets in as a passenger of A's car.
        let (idb, lb) = (w.id(b), w.local(b));
        w.cl[b].event(idb, EVENT_ENTER_VEHICLE, vehicle(car, 0), lb);
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, 0));
        w.run(4000, |w| {
            drive(w);
            w.walk(b, at(5.0));
        });
        let rb = &w.cl[a].remotes[&idb];
        assert_eq!(read_vehicle(&rb.nodes[&NODE_VEHICLE].1), Some((car, 0)), "A sees B in its own car's seat 0");
        assert!(w.cl[a].events.iter().any(|e| e.0 == idb && e.2 == EVENT_ENTER_VEHICLE && read_vehicle(&e.3) == Some((car, 0))));

        // A gets out.
        let l = w.local(a);
        w.cl[a].event(ida, EVENT_LEAVE_VEHICLE, car.to_le_bytes().to_vec(), l);
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.run(4000, |w| {
            w.walk(0, at(2.0));
            w.walk(b, at(5.0));
        });
        assert_eq!(read_vehicle(&w.cl[b].remotes[&ida].nodes[&NODE_VEHICLE].1), Some((0, 0)));
        assert!(w.cl[b].events.iter().any(|e| e.0 == ida && e.2 == EVENT_LEAVE_VEHICLE));
        // The car stays A's and stays known while A keeps it.
        assert!(w.cl[b].remotes.contains_key(&car));
    }
}

#[test]
fn only_the_owner_moves_a_car() {
    let mut w = World::new(Conditions::PERFECT, 1);
    let (a, b) = (w.add("Ana"), w.add("Beto"));
    w.cl[a].claim(1, ENTITY_VEHICLE);
    w.run(1000, |w| w.walk(a, at(0.0)));
    let car = w.cl[a].mine[&1];
    w.run(1000, |w| {
        w.walk(a, at(0.0));
        if w.now % 50 == 0 {
            let l = w.local(0);
            w.cl[0].send_move(car, at(10.0), l);
            // B tries to move A's car, and to change its model.
            let l = w.local(1);
            w.cl[1].send_move(car, at(999.0), l);
        }
    });
    w.cl[b].set_node(car, NODE_APPEARANCE, appearance(666, 0));
    w.run(2000, |w| w.walk(a, at(0.0)));
    let r = &w.cl[b].remotes[&car];
    let p = r.timeline.at(r.timeline.last_t().unwrap()).unwrap();
    assert_eq!(p.pos[0], 10.0);
    assert!(!r.nodes.contains_key(&NODE_APPEARANCE));
}

/// Weapon in hand, aiming, shots (shown, nothing is hit) and health, with 30 % loss; a player who
/// comes later gets the weapon and health as they are.
#[test]
fn weapon_shots_and_health() {
    for seed in 1..=3 {
        let mut w = World::new(Conditions::bad(0.30), seed);
        let (a, b) = (w.add("Ana"), w.add("Beto"));
        let ida = w.id(a);
        w.run(1000, |w| w.walk(a, at(0.0)));
        const PISTOL: u64 = 0x1B06_D571_AAAA_0001;
        w.cl[a].set_node(ida, NODE_WEAPON, weapon(PISTOL, true));
        let mut fired = Vec::new();
        w.run(3000, |w| {
            w.walk(a, at(0.0));
            if w.now % 150 == 0 && fired.len() < 12 {
                let target = [fired.len() as f32, 20.0, 1.0];
                let l = w.local(a);
                w.cl[a].event(ida, EVENT_SHOOT, shot(target), l);
                fired.push(target);
            }
        });
        for hp in [200i16, 150, 90, 0] {
            w.cl[a].set_node(ida, NODE_HEALTH, health(hp, hp == 0));
            w.run(100, |w| w.walk(a, at(0.0)));
        }
        w.run(5000, |w| w.walk(a, at(0.0)));
        let shots: Vec<[f32; 3]> =
            w.cl[b].events.iter().filter(|e| e.0 == ida && e.2 == EVENT_SHOOT).filter_map(|e| read_shot(&e.3)).collect();
        assert_eq!(shots, fired, "seed {seed}: every shot, once, in order");
        let r = &w.cl[b].remotes[&ida];
        assert_eq!(read_weapon(&r.nodes[&NODE_WEAPON].1), Some((PISTOL, true)));
        assert_eq!(read_health(&r.nodes[&NODE_HEALTH].1), Some((0, true)), "seed {seed}: the newest health");
        // A late joiner gets them as they are now.
        let c = w.add("Ceci");
        w.run(4000, |w| w.walk(a, at(0.0)));
        let r = &w.cl[c].remotes[&ida];
        assert_eq!(read_weapon(&r.nodes[&NODE_WEAPON].1), Some((PISTOL, true)));
        assert_eq!(read_health(&r.nodes[&NODE_HEALTH].1), Some((0, true)));
    }
}

/// A late observer needs the current weapon, not its past shots. The continuous
/// witness proves that those shots really traversed the relay. After the join,
/// both observers must receive the new shots exactly once and in order.
#[test]
fn a_late_observer_gets_current_weapon_and_only_live_shots() {
    for (seed, cond) in [(1, Conditions::PERFECT), (7, Conditions::bad(0.30)), (23, Conditions::bad(0.30))] {
        let mut w = World::new(cond, seed);
        let actor = w.add("sync-shoot");
        let witness = w.add("continuous-observer");
        let id = w.id(actor);
        let weapon_hash = 0x1B06_D571_AAAA_0001;
        w.cl[actor].set_node(id, NODE_WEAPON, weapon(weapon_hash, true));
        w.run(4000, |w| w.walk(actor, at(0.0)));
        let fire = |w: &mut World, n: u8| {
            let local = w.local(actor);
            w.cl[actor].event(id, EVENT_SHOOT, shot([n as f32, 20.0, 1.0]), local);
            w.run(250, |w| w.walk(actor, at(0.0)));
        };
        let shots = |cl: &Client| -> Vec<_> {
            cl.events.iter().filter(|e| e.0 == id && e.2 == EVENT_SHOOT)
                .map(|e| read_shot(&e.3).expect("valid relayed shot")).collect()
        };
        let expected = |range: std::ops::RangeInclusive<u8>| -> Vec<_> {
            range.map(|n| [n as f32, 20.0, 1.0]).collect()
        };
        for n in 1..=3 { fire(&mut w, n); }
        w.run(4000, |w| w.walk(actor, at(0.0)));
        assert_eq!(shots(&w.cl[witness]), expected(1..=3), "seed {seed}: pre-join control");

        let late = w.add("late-observer");
        w.run(4000, |w| w.walk(actor, at(0.0)));
        let remote = &w.cl[late].remotes[&id];
        assert_eq!(read_weapon(&remote.nodes[&NODE_WEAPON].1), Some((weapon_hash, true)), "seed {seed}: baseline");
        assert!(shots(&w.cl[late]).is_empty(), "seed {seed}: old shots replayed on join");
        for n in 4..=6 { fire(&mut w, n); }
        w.run(5000, |w| w.walk(actor, at(0.0)));
        assert_eq!(shots(&w.cl[late]), expected(4..=6), "seed {seed}: only post-join shots");
        assert_eq!(shots(&w.cl[witness]), expected(1..=6), "seed {seed}: uninterrupted control");
    }
}

/// Animation sync, with 30 % loss: a player's MOTION node (getting into a car), its car's CONTROLS node and its
/// MELEE events reach the others as they were sent (the server passes node and event kinds it does not know as
/// they are, so a 0.2.x server does the same); a player who comes later gets the newest MOTION and CONTROLS.
#[test]
fn motion_controls_and_melee_reach_the_others() {
    use vimp_proto::{controls, melee, motion, read_controls, read_melee, read_motion, EVENT_MELEE, MB_ENTERING, MOTION_RUN,
        MOTION_VEHICLE, NODE_CONTROLS, NODE_MOTION};
    for seed in 1..=3 {
        let mut w = World::new(Conditions::bad(0.30), seed);
        let (a, b) = (w.add("Ana"), w.add("Beto"));
        let (ida, idb) = (w.id(a), w.id(b));
        w.run(1000, |w| w.walk(a, at(0.0)));
        w.cl[a].set_node(ida, NODE_MOTION, motion(MOTION_RUN, MB_ENTERING, 42, -1));
        let l = w.local(a);
        w.cl[a].event(ida, EVENT_MELEE, melee(1, idb, 7, [1.0, 2.0, 3.0], 0x6762_E804), l);
        w.run(2000, |w| w.walk(a, at(0.0)));
        let l = w.local(a);
        w.cl[a].event(ida, EVENT_MELEE, melee(0, idb, 7, [1.0, 2.0, 3.0], 0), l);
        w.cl[a].set_node(ida, NODE_MOTION, motion(MOTION_VEHICLE, 0, 0, 0));
        w.run(3000, |w| w.walk(a, at(0.0)));
        let r = &w.cl[b].remotes[&ida];
        assert_eq!(read_motion(&r.nodes[&NODE_MOTION].1), Some((MOTION_VEHICLE, 0, 0, 0)), "seed {seed}: the newest motion");
        let fights: Vec<u8> =
            w.cl[b].events.iter().filter(|e| e.0 == ida && e.2 == EVENT_MELEE).filter_map(|e| read_melee(&e.3)).map(|m| m.0).collect();
        assert_eq!(fights, vec![1, 0], "seed {seed}: both melee events, once, in order");
        let moves: Vec<u32> =
            w.cl[b].events.iter().filter(|e| e.0 == ida && e.2 == EVENT_MELEE).filter_map(|e| read_melee(&e.3)).map(|m| m.4).collect();
        assert_eq!(moves, vec![0x6762_E804, 0], "seed {seed}: the move travels at the end of MELEE");
        // A car of A's with its controls.
        w.cl[a].claim(1, ENTITY_VEHICLE);
        w.run(3000, |w| w.walk(a, at(0.0)));
        let car = w.cl[a].mine[&1];
        w.cl[a].set_node(car, NODE_CONTROLS, controls(-0.5, 1.0, 0.0, 0.0));
        w.run(3000, |w| {
            if w.now % 50 == 0 {
                let l = w.local(a);
                w.cl[a].send_move(car, at(5.0), l);
            }
            w.walk(a, at(0.0));
        });
        let got = read_controls(&w.cl[b].remotes[&car].nodes[&NODE_CONTROLS].1).unwrap();
        assert!((got[0] + 0.5).abs() < 0.01 && got[1] == 1.0, "seed {seed}: {got:?}");
        let c = w.add("Ceci");
        w.run(4000, |w| w.walk(a, at(0.0)));
        assert_eq!(read_motion(&w.cl[c].remotes[&ida].nodes[&NODE_MOTION].1), Some((MOTION_VEHICLE, 0, 0, 0)));
        assert!(w.cl[c].remotes[&car].nodes.contains_key(&NODE_CONTROLS));
    }
}

/// Resources: a client that runs scripts gets every client file and then the start, in order, over
/// a lossy network; events go both ways; a client that does not run scripts is never sent a blob.
#[test]
fn resources_and_script_events_over_a_lossy_network() {
    use vimp_proto::blob;
    use vimp_server::ScriptIn;
    let mut w = World::new(Conditions::bad(0.30), 11);
    let big: Vec<u8> = (0..30_000u32).map(|i| (i % 251) as u8).collect();
    w.core.set_client_resources(vec![vimp_server::ClientResource {
        name: "voz".into(),
        files: vec![("voz".into(), "shared.lua".into(), b"Cfg = {}".to_vec().into()), ("voz".into(), "client/main.lua".into(), big.clone().into())],
        scripts: vec!["shared.lua".into(), "client/main.lua".into()],
        ..Default::default()
    }]);
    let a = w.add("Ana");
    let old = w.add("Viejo");
    w.cl[a].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
    w.cl[a].send_blob(blob::KIND_EVENT, &blob::event("pma-voice:setTalkingMode", &[0x91, 0x02]));
    w.run(3_000, |_| {});
    let ida = w.id(a);
    let mut ins = w.core.take_script_in();
    assert!(ins.contains(&ScriptIn::ScriptsReady { id: ida }));
    w.core.send_resources(ida);
    w.run(20_000, |_| {});
    let got = std::mem::take(&mut w.cl[a].blobs);
    assert_eq!(got.len(), 3, "two files and the start");
    assert_eq!(blob::read_file(&got[0].1).unwrap().1, "shared.lua");
    let (_, path, bytes) = blob::read_file(&got[1].1).unwrap();
    assert_eq!((path.as_str(), bytes == big), ("client/main.lua", true));
    assert_eq!(blob::read_start(&got[2].1), Some(("voz".into(), vec!["shared.lua".into(), "client/main.lua".into()])));
    ins.extend(w.core.take_script_in());
    assert!(ins.contains(&ScriptIn::Event { from: ida, name: "pma-voice:setTalkingMode".into(), args: vec![0x91, 0x02] }));
    w.core.trigger_client(-1, "pma-voice:syncRadioData", &[0x90]);
    w.run(5_000, |_| {});
    assert_eq!(w.cl[a].blobs, vec![(blob::KIND_EVENT, blob::event("pma-voice:syncRadioData", &[0x90]))]);
    assert!(w.cl[old].blobs.is_empty());
}

#[test]
fn javascript_and_csharp_client_scripts_are_listed_only_to_clients_that_run_them() {
    use vimp_proto::blob;
    let mut w = World::new(Conditions::bad(0.20), 9);
    w.core.set_client_resources(vec![vimp_server::ClientResource {
        name: "hud".into(),
        files: vec![
            ("hud".into(), "a.lua".into(), b"x".to_vec().into()),
            ("hud".into(), "b.js".into(), b"y".to_vec().into()),
            ("hud".into(), "Hud.Client.net.dll".into(), b"z".to_vec().into()),
        ],
        scripts: vec!["a.lua".into(), "b.js".into(), "Hud.Client.net.dll".into()],
        ..Default::default()
    }]);
    let js = w.add("Js");
    let cs = w.add("Cs");
    let lua = w.add("Lua");
    w.cl[js].send_blob(blob::KIND_HELLO_JS, &[]);
    w.cl[cs].send_blob(blob::KIND_HELLO_CS, &[]);
    for c in [js, cs, lua] {
        w.cl[c].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
    }
    w.run(3_000, |_| {});
    w.core.take_script_in();
    for c in [js, cs, lua] {
        let id = w.id(c);
        w.core.send_resources(id);
    }
    w.run(10_000, |_| {});
    let start = |c: usize| w.cl[c].blobs.iter().find(|b| b.0 == blob::KIND_START).and_then(|b| blob::read_start(&b.1));
    assert_eq!(start(js), Some(("hud".into(), vec!["a.lua".into(), "b.js".into()])));
    assert_eq!(start(cs), Some(("hud".into(), vec!["a.lua".into(), "Hud.Client.net.dll".into()])));
    assert_eq!(start(lua), Some(("hud".into(), vec!["a.lua".into()])));
    assert_eq!(w.cl[lua].blobs.iter().filter(|b| b.0 == blob::KIND_FILE).count(), 3);
}

/// A resource restarted while players are in: those who run scripts get STOP, the new files and
/// START, in that order; a player who joins later gets only the new version; a stopped resource
/// is not sent to later players.
#[test]
fn a_restarted_resource_reaches_players_in_and_later_with_20_percent_loss() {
    use vimp_proto::blob;
    use vimp_server::ClientResource;
    let mut w = World::new(Conditions::bad(0.20), 5);
    let v = |text: &str| ClientResource {
        name: "hud".into(),
        files: vec![("hud".into(), "c.lua".into(), text.as_bytes().to_vec().into())],
        scripts: vec!["c.lua".into()],
        ..Default::default()
    };
    w.core.set_client_resources(vec![v("v1")]);
    let a = w.add("Ana");
    let old = w.add("Viejo");
    w.cl[a].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
    w.run(3_000, |_| {});
    let ida = w.id(a);
    w.core.take_script_in();
    w.core.send_resources(ida);
    w.run(5_000, |_| {});
    assert_eq!(w.cl[a].blobs.len(), 2);
    w.cl[a].blobs.clear();
    // restart hud
    assert!(w.core.stop_client_resource("hud"));
    w.core.start_client_resource(v("v2"));
    w.run(5_000, |_| {});
    let got = std::mem::take(&mut w.cl[a].blobs);
    let kinds: Vec<u8> = got.iter().map(|b| b.0).collect();
    assert_eq!(kinds, vec![blob::KIND_STOP, blob::KIND_FILE, blob::KIND_START]);
    assert_eq!(blob::read_stop(&got[0].1).as_deref(), Some("hud"));
    assert_eq!(blob::read_file(&got[1].1).unwrap().2, b"v2");
    assert!(w.cl[old].blobs.is_empty());
    // A later player gets v2 only.
    let late = w.add("Tarde");
    w.cl[late].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
    w.run(3_000, |_| {});
    let idl = w.id(late);
    w.core.take_script_in();
    w.core.send_resources(idl);
    w.run(5_000, |_| {});
    let got = std::mem::take(&mut w.cl[late].blobs);
    assert_eq!(got.len(), 2);
    assert_eq!(blob::read_file(&got[0].1).unwrap().2, b"v2");
    // Stopped: STOP to those in, nothing for the next.
    assert!(w.core.stop_client_resource("hud"));
    assert!(!w.core.stop_client_resource("hud"));
    w.run(3_000, |_| {});
    assert_eq!(w.cl[a].blobs, vec![(blob::KIND_STOP, blob::stop("hud"))]);
    assert!(w.core.client_resource_names().is_empty());
}

#[test]
fn a_devtools_question_goes_to_the_scripts() {
    use vimp_proto::blob;
    use vimp_server::ScriptIn;
    let mut w = World::new(Conditions::PERFECT, 37);
    let a = w.add("Lucía");
    w.run(1_000, |_| {});
    w.core.take_script_in();
    w.cl[a].send_blob(blob::KIND_DEVTOOLS_ASK, &[]);
    w.run(1_000, |_| {});
    let ida = w.id(a);
    assert!(w.core.take_script_in().contains(&ScriptIn::Devtools { from: ida }));
}

/// With scripts running a chat line waits for their chatMessage: it reaches the players only when the caller
/// delivers it (no handler cancelled it). /passive is a line like any other unless a resource (pvp) registers it.
#[test]
fn chat_goes_to_the_scripts_first_and_pvp_commands_are_a_resources() {
    use vimp_proto::blob;
    use vimp_server::ScriptIn;
    let mut w = World::new(Conditions::PERFECT, 31);
    let a = w.add("Lucía");
    let b = w.add("Mateo");
    w.cl[a].send_blob(blob::KIND_HELLO_CHAT, &[]);
    w.cl[b].send_blob(blob::KIND_HELLO_CHAT, &[]);
    w.run(1_000, |_| {});
    w.core.take_script_in();
    w.core.script_chat = true;
    let lines = |c: &Client| -> Vec<(u16, String, String)> {
        c.blobs.iter().filter(|(k, _)| *k == blob::KIND_CHAT).filter_map(|(_, body)| blob::read_chat(body)).collect()
    };
    let ida = w.id(a);
    w.cl[a].send_blob(blob::KIND_CHAT, b"hola");
    w.cl[a].send_blob(blob::KIND_CHAT, b"/passive");
    w.run(1_000, |_| {});
    let ins: Vec<ScriptIn> = w.core.take_script_in().into_iter().filter(|i| matches!(i, ScriptIn::Chat { .. })).collect();
    assert_eq!(
        ins,
        vec![
            ScriptIn::Chat { from: ida, name: "Lucía".into(), line: "hola".into() },
            ScriptIn::Chat { from: ida, name: "Lucía".into(), line: "/passive".into() },
        ]
    );
    // Held for the scripts: nobody has it yet, and /passive got no answer from the server.
    assert!(!lines(&w.cl[b]).iter().any(|l| l.2 == "hola"), "{:?}", lines(&w.cl[b]));
    assert!(!lines(&w.cl[a]).iter().any(|l| l.2.to_lowercase().contains("passive")), "{:?}", lines(&w.cl[a]));
    // The caller delivers the one no handler cancelled.
    w.core.deliver_chat(ida, "Lucía", "hola");
    w.run(1_000, |_| {});
    for i in [a, b] {
        assert!(lines(&w.cl[i]).contains(&(ida, "Lucía".into(), "hola".into())), "{:?}", lines(&w.cl[i]));
    }
}

#[test]
fn chat_mute_preserves_commands_and_does_not_survive_disconnect() {
    use vimp_proto::blob;
    use vimp_server::ScriptIn;
    let mut w = World::new(Conditions::PERFECT, 33);
    let a = w.add("Ana");
    let b = w.add("Bo");
    let old = w.add("Old");
    for i in [a, b] {
        w.cl[i].send_blob(blob::KIND_HELLO_CHAT, &[]);
    }
    w.run(1_000, |_| {});
    let id = w.id(a);
    w.core.set_script_commands(["players".to_string()]);
    w.core.script_chat = true;
    w.core.take_script_in();
    assert!(w.core.set_chat_muted(id, true));
    assert!(!w.core.set_chat_muted(u16::MAX, true));
    w.cl[a].send_blob(blob::KIND_CHAT, b"blocked");
    w.cl[a].send_blob(blob::KIND_CHAT, b"/players");
    w.run(1_000, |_| {});
    let inbound = w.core.take_script_in();
    assert!(inbound.iter().any(|i| matches!(i, ScriptIn::Command { from, line } if *from == id && line == "/players")));
    assert!(!inbound.iter().any(|i| matches!(i, ScriptIn::Chat { from, line, .. } if *from == id && line == "blocked")));
    assert!(!w.cl[b].blobs.iter().filter_map(|(k, body)| (*k == blob::KIND_CHAT).then(|| blob::read_chat(body)).flatten()).any(|(_, _, line)| line == "blocked"));
    assert!(w.cl[old].blobs.is_empty());
    let voice = Msg::Voice { seq: 1, flags: 0, range: 15.0, channels: vec![], players: vec![w.id(b)], data: vec![0xFC; 20] };
    w.core.on_datagram(addr(a + 1), &voice.encode(), w.now);
    assert!(w.core.take_out().iter().any(|(to, bytes)| *to == addr(b + 1) && matches!(Msg::decode(bytes), Some(Msg::VoiceFrom { from, .. }) if from == id)));
    assert!(w.core.set_chat_muted(id, false));
    w.cl[a].send_blob(blob::KIND_CHAT, b"allowed");
    w.run(1_000, |_| {});
    assert!(w.core.take_script_in().iter().any(|i| matches!(i, ScriptIn::Chat { from, line, .. } if *from == id && line == "allowed")));
    assert!(w.core.set_chat_muted(id, true));
    w.core.drop_player(id, "left");
    w.dead[a] = true;
    let again = w.add("Ana");
    assert!(!w.core.reject_muted_chat(w.id(again)));
}

#[test]
fn chat_reaches_everyone_who_shows_it_in_order_with_30_percent_loss() {
    use vimp_proto::blob;
    let mut w = World::new(Conditions::bad(0.30), 23);
    let a = w.add("Lucía");
    let b = w.add("Mateo");
    let old = w.add("Viejo");
    w.cl[a].send_blob(blob::KIND_HELLO_CHAT, &[]);
    w.cl[b].send_blob(blob::KIND_HELLO_CHAT, &[]);
    w.run(2_000, |_| {});
    w.cl[a].send_blob(blob::KIND_CHAT, "  ¿vamos al\npuerto?  ".as_bytes());
    w.cl[b].send_blob(blob::KIND_CHAT, b"voy");
    // Past the 5 s window, so the burst below starts from nothing.
    w.run(5_500, |_| {});
    let lines = |c: &Client| -> Vec<(u16, String, String)> {
        c.blobs.iter().filter(|(k, _)| *k == blob::KIND_CHAT).filter_map(|(_, body)| blob::read_chat(body)).collect()
    };
    let (ida, idb) = (w.id(a), w.id(b));
    for i in [a, b] {
        let got = lines(&w.cl[i]);
        // The welcome from the server, then the two lines, the sender's own included.
        assert_eq!(got[0].0, 0);
        assert!(got.contains(&(ida, "Lucía".into(), "¿vamos al puerto?".into())), "{got:?}");
        assert!(got.contains(&(idb, "Mateo".into(), "voy".into())), "{got:?}");
    }
    // A client that never said it shows chat is never sent any (an item it cannot read would hold its lane).
    assert!(w.cl[old].blobs.is_empty());

    // Past the burst, the sender is told to slow down and the others get nothing more.
    for i in 0..8 {
        w.cl[a].send_blob(blob::KIND_CHAT, format!("spam {i}").as_bytes());
    }
    w.run(3_000, |_| {});
    let got = lines(&w.cl[b]);
    assert_eq!(got.iter().filter(|l| l.2.starts_with("spam")).count(), 5, "{got:?}");
    assert!(lines(&w.cl[a]).iter().any(|l| l.0 == 0 && l.2.starts_with("Slow down")));

    // Leaving is no line of the server's: the chat resource says it (playerDropped).
    w.dead[a] = true;
    w.run(25_000, |_| {});
    assert!(!lines(&w.cl[b]).iter().any(|l| l.2.contains("lost connection")), "{:?}", lines(&w.cl[b]));
}

/// The speaker is told its voice arrives and how many players it went to (VOICE_ACK), at most four
/// times a second; a speaker a server script muted is told so.
#[test]
fn a_speaker_learns_who_hears_them() {
    let mut core = Core::new(Config::default());
    let hello = |name: &str| Msg::Hello { version: vimp_proto::VERSION, name: name.into() }.encode();
    core.on_datagram(addr(1), &hello("Ana"), 0);
    core.on_datagram(addr(2), &hello("Bea"), 0);
    let ids: Vec<u16> = core
        .take_out()
        .iter()
        .filter_map(|(_, b)| match Msg::decode(b) {
            Some(Msg::Welcome { id, .. }) => Some(id),
            _ => None,
        })
        .collect();
    let (ana, bea) = (ids[0], ids[1]);
    let frame = |seq: u16, players: Vec<u16>| Msg::Voice { seq, flags: 0, range: 15.0, channels: vec![], players, data: vec![0xFC; 20] }.encode();
    let acks = |core: &mut Core| -> Vec<(u16, u16, u8)> {
        core.take_out()
            .iter()
            .filter(|(a, _)| *a == addr(1))
            .filter_map(|(_, b)| match Msg::decode(b) {
                Some(Msg::VoiceAck { seq, heard_by, flags }) => Some((seq, heard_by, flags)),
                _ => None,
            })
            .collect()
    };
    // To Bea: heard by one. Frames 20 ms apart for a second: four or five acks, not fifty.
    let mut got = Vec::new();
    for i in 0..50u16 {
        core.on_datagram(addr(1), &frame(i, vec![bea]), 1000 + i as u64 * 20);
        got.extend(acks(&mut core));
    }
    assert!((4..=5).contains(&got.len()), "{got:?}");
    assert!(got.iter().all(|&(_, n, f)| n == 1 && f == 0), "{got:?}");
    assert_eq!(got[0].0, 0);
    // To nobody: heard by none.
    core.on_datagram(addr(1), &frame(60, vec![]), 3000);
    assert_eq!(acks(&mut core), vec![(60, 0, 0)]);
    // Muted by a script: told so, and Bea gets nothing.
    core.set_voice_muted(ana, true);
    core.on_datagram(addr(1), &frame(61, vec![bea]), 4000);
    let out = core.take_out();
    assert!(!out.iter().any(|(a, b)| *a == addr(2) && matches!(Msg::decode(b), Some(Msg::VoiceFrom { .. }))));
    let muted: Vec<_> = out.iter().filter_map(|(_, b)| match Msg::decode(b) {
        Some(Msg::VoiceAck { flags, .. }) => Some(flags),
        _ => None,
    }).collect();
    assert_eq!(muted, vec![vimp_proto::VA_MUTED]);
}

/// Proximity voice stays in the speaker's routing bucket: a player near them in another bucket does not see them and does
/// not hear them; a player the script names is heard across buckets.
#[test]
fn proximity_voice_stays_in_the_routing_bucket() {
    let mut w = World::new(Conditions::PERFECT, 61);
    let a = w.add("Ana");
    let b = w.add("Bea");
    w.run(1_000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    let (ida, idb) = (w.id(a), w.id(b));
    let heard = |w: &mut World, seq: u16, players: Vec<u16>| -> bool {
        let frame = Msg::Voice { seq, flags: vimp_proto::VF_PROXIMITY, range: 15.0, channels: vec![], players, data: vec![0xFC; 20] };
        let now = w.now;
        w.core.on_datagram(addr(a + 1), &frame.encode(), now);
        w.core.take_out().iter().any(|(to, bytes)| *to == addr(b + 1) && matches!(Msg::decode(bytes), Some(Msg::VoiceFrom { from, .. }) if from == ida))
    };
    assert!(heard(&mut w, 1, vec![]), "5 m away, the same bucket: heard");
    assert!(w.core.set_player_routing_bucket(idb, 3));
    assert!(!heard(&mut w, 2, vec![]), "another bucket: not heard");
    assert!(heard(&mut w, 3, vec![idb]), "named by the script: heard across buckets");
    assert!(w.core.set_player_routing_bucket(idb, 0));
    assert!(heard(&mut w, 4, vec![]), "back in the same bucket: heard");
}

// ---- vehicles handed over by the server, and seats it checks (blob::KIND_OWNER, KIND_SEAT) ---------------

mod handover {
    use super::*;
    use vimp_proto::{blob, vehicle, NODE_VEHICLE};

    /// Players (that take vehicles) at the given x, and A's car (claimed, at x 1) driven by A.
    fn setup(cond: Conditions, seed: u64, xs: &[f32]) -> (World, Vec<usize>, u16) {
        let mut w = World::new(cond, seed);
        let ids: Vec<usize> = xs.iter().enumerate().map(|(i, _)| w.add(&format!("P{i}"))).collect();
        for &i in &ids {
            w.cl[i].hello_vehicles();
        }
        w.cl[ids[0]].claim(1, ENTITY_VEHICLE);
        let xs2 = xs.to_vec();
        let ids2 = ids.clone();
        w.run(2000, |w| {
            for (k, &i) in ids2.iter().enumerate() {
                w.walk(i, at(xs2[k]));
            }
        });
        assert!(ids.iter().all(|&i| w.cl[i].vehicles), "the server said it hands vehicles over");
        let car = w.cl[ids[0]].mine[&1];
        let ida = w.id(ids[0]);
        w.cl[ids[0]].set_node(ida, NODE_VEHICLE, vehicle(car, -1));
        (w, ids, car)
    }

    /// Everyone walks at their x; whoever drives `car` (as their client knows) sends its pose at `car_x` (the
    /// first player, its maker, always at 1).
    fn tick(w: &mut World, ids: &[usize], xs: &[f32], car: u16, car_x: f32, silent: &[usize]) {
        if w.now % 50 != 0 {
            return;
        }
        for (k, &i) in ids.iter().enumerate() {
            w.walk(i, at(xs[k]));
            let drives = w.cl[i].driving.contains_key(&car) || w.cl[i].mine.values().any(|&n| n == car);
            if drives && !silent.contains(&i) {
                let l = w.local(i);
                w.cl[i].send_vehicle_move(car, at(if i == ids[0] { 1.0 } else { car_x }), l);
            }
        }
    }

    // A Thrax-sized shape. Its ten reliable items must reassemble under loss.
    fn bodywork(x: f32) -> Vec<u8> {
        let mut v = b"VDF1".to_vec();
        v.extend_from_slice(&1794606036u32.to_le_bytes());
        v.extend_from_slice(&7u64.to_le_bytes());
        v.extend_from_slice(&7u32.to_le_bytes());
        v.extend_from_slice(&156u32.to_le_bytes());
        for id in [0u16, 4, 5, 21, 22, 26, 29] {
            v.extend_from_slice(&id.to_le_bytes());
        }
        v.extend_from_slice(&x.to_le_bytes().repeat(156 * 3));
        v
    }

    fn shapes(client: &Client) -> Vec<Vec<u8>> {
        client.blobs.iter().filter(|(k, _)| *k == blob::KIND_DEFORMATION).map(|(_, b)| b.clone()).collect()
    }

    #[test]
    fn deformation_survives_loss_late_negotiation_scope_and_handover() {
        let near = [0.0, 5.0];
        let (mut w, ids, car) = setup(Conditions::bad(0.10), 195, &near);
        let (a, b) = (ids[0], ids[1]);
        w.cl[a].send_blob(blob::KIND_HELLO_DEFORMATION, &[]);
        w.cl[a].set_node(car, NODE_APPEARANCE, appearance(7, 0));
        let drive = |w: &mut World, xs: &[f32]| tick(w, &ids, xs, car, 1.0, &[]);
        w.run(1500, |w| drive(w, &near));
        let first = blob::deformation(car, 0, 1, &bodywork(0.25));
        w.cl[a].send_blob(blob::KIND_DEFORMATION, &first);
        w.run(2500, |w| drive(w, &near));
        assert_eq!(shapes(&w.cl[a]), vec![first.clone()], "owner gets the accepted revision");
        assert!(shapes(&w.cl[b]).is_empty(), "legacy viewer");
        w.cl[b].send_blob(blob::KIND_HELLO_DEFORMATION, &[]);
        w.run(2000, |w| drive(w, &near));
        assert_eq!(shapes(&w.cl[b]), vec![first.clone()], "replay on late negotiation");
        let far = [0.0, 5000.0];
        w.run(1500, |w| drive(w, &far));
        assert!(!w.cl[b].remotes.contains_key(&car));
        let second = blob::deformation(car, 0, 2, &bodywork(0.5));
        w.cl[a].send_blob(blob::KIND_DEFORMATION, &second);
        w.run(2000, |w| drive(w, &far));
        assert_eq!(shapes(&w.cl[b]), vec![first.clone()]);
        w.run(2000, |w| drive(w, &near));
        assert_eq!(shapes(&w.cl[b]), vec![first, second], "current shape on re-entry");
        w.cl[b].request_seat_jack(car, -1);
        w.run(2000, |w| drive(w, &near));
        assert_eq!(w.core.vehicle_owner(car), Some((w.id(b), 1)));
        assert_eq!(shapes(&w.cl[b]).last(), Some(&blob::deformation(car, 1, 2, &bodywork(0.5))));
        w.cl[a].send_blob(blob::KIND_DEFORMATION, &blob::deformation(car, 0, 3, &bodywork(0.2)));
        let third = blob::deformation(car, 1, 3, &bodywork(0.75));
        w.cl[b].send_blob(blob::KIND_DEFORMATION, &third);
        w.run(2500, |w| drive(w, &near));
        assert_eq!(shapes(&w.cl[a]).last(), Some(&third));
        assert_eq!(shapes(&w.cl[b]).last(), Some(&third));
    }

    #[test]
    fn deformation_survives_the_last_player_leaving_without_scripts() {
        let (mut w, ids, car) = setup(Conditions::PERFECT, 196, &[0.0]);
        let a = ids[0];
        w.cl[a].send_blob(blob::KIND_HELLO_DEFORMATION, &[]);
        w.cl[a].set_node(car, NODE_APPEARANCE, appearance(7, 0));
        w.run(500, |w| tick(w, &ids, &[0.0], car, 1.0, &[]));
        w.cl[a].send_blob(blob::KIND_DEFORMATION, &blob::deformation(car, 0, 1, &bodywork(0.5)));
        w.run(500, |w| tick(w, &ids, &[0.0], car, 1.0, &[]));
        w.net.send(w.now, a + 1, SERVER, w.cl[a].bye());
        w.dead[a] = true;
        w.run(1000, |_| {});
        assert!(w.core.player_ids().is_empty());
        assert_eq!(w.core.vehicle_owner(car), Some((0, 1)));
        let back = w.add("P0");
        assert_ne!(w.id(back), w.id(a));
        w.cl[back].hello_vehicles();
        w.cl[back].send_blob(blob::KIND_HELLO_DEFORMATION, &[]);
        w.run(1000, |w| w.walk(back, at(80.0)));
        assert_eq!(shapes(&w.cl[back]), vec![blob::deformation(car, 1, 1, &bodywork(0.5))]);
        w.run(2000, |w| tick(w, &[back], &[1.0], car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car), Some((w.id(back), 2)));
        assert_eq!(shapes(&w.cl[back]).last(), Some(&blob::deformation(car, 2, 1, &bodywork(0.5))));
    }

    #[test]
    fn a_parked_car_a_player_drives_is_no_longer_traffic() {
        // A's game shares a parked car (NODE_TRAFFIC kind 2). B takes the wheel: from then on it is B's car, handed
        // over and kept like any player's car, and A is not counted as sharing cars because of it.
        let xs = [0.0, 5.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 7, &xs);
        let (a, b) = (ids[0], ids[1]);
        let (ida, idb) = (w.id(a), w.id(b));
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.cl[a].set_node(car, vimp_proto::NODE_TRAFFIC, vimp_proto::traffic_meta(2, 0));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert!(w.core.traffic.is_parked(car), "shared as parked");
        w.cl[b].request_seat(car, -1, true);
        w.run(2000, |w| tick(w, &ids, &xs, car, 20.0, &[]));
        assert_eq!(w.core.vehicle_owner(car), Some((idb, 1)), "{:?}", w.core.log);
        assert_eq!(w.core.traffic.kind(car), vimp_server::traffic::TRAFFIC_PLAYER, "a player's car now");
        assert!(w.core.log.iter().any(|l| l.contains("a player's car now, no longer traffic")));
    }

    #[test]
    fn a_vehicle_plate_and_its_revision_survive_a_driver_change() {
        use vimp_proto::NODE_PLATE;
        let xs = [0.0, 5.0];
        let (mut w, ids, car) = setup(Conditions::bad(0.10), 2, &xs);
        let (a, b) = (ids[0], ids[1]);
        let (ida, idb) = (w.id(a), w.id(b));
        let drive = |w: &mut World| tick(w, &ids, &xs, car, 1.0, &[]);
        for i in [a, b] {
            w.cl[i].send_blob(blob::KIND_HELLO_PLATES, &[]);
        }
        w.run(1500, drive);
        w.cl[a].set_node(car, NODE_PLATE, b"\0FIRST".to_vec());
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.run(1500, drive);
        assert_eq!(w.cl[b].remotes[&car].nodes[&NODE_PLATE], (1, b"\0FIRST".to_vec()));
        w.cl[b].request_seat(car, -1, true);
        w.run(2000, drive);
        assert_eq!(w.core.vehicle_owner(car), Some((idb, 1)));
        // The simulated client drops its remote when it gets OWNER. The server sends the revision again.
        assert_eq!(w.cl[b].remotes[&car].nodes[&NODE_PLATE], (1, b"\0FIRST".to_vec()));
        w.cl[a].set_node(car, NODE_PLATE, b"\0OLD".to_vec()); // Revision 2, no longer the owner.
        w.cl[b].set_node(car, NODE_PLATE, b"\0STALE".to_vec()); // Revision 1, already in use.
        w.run(1500, drive);
        assert_eq!(w.core.entity_view(car).unwrap().plate.unwrap().text(), "FIRST");
        w.cl[b].set_node(car, NODE_PLATE, b"\0SECOND".to_vec());
        w.run(1500, drive);
        assert_eq!(w.cl[a].remotes[&car].nodes[&NODE_PLATE], (2, b"\0SECOND".to_vec()));
        assert!(w.core.set_vehicle_plate(car, "fixed"));
        w.cl[b].set_node(car, NODE_PLATE, b"\0RACE".to_vec());
        w.run(1500, drive);
        for i in [a, b] {
            assert_eq!(w.cl[i].remotes[&car].nodes[&NODE_PLATE], (3, b"\x01FIXED".to_vec()));
        }
    }

    #[test]
    fn a_new_driver_takes_the_car_and_an_old_epoch_is_dropped() {
        for (seed, loss) in [(1, 0.0), (2, 0.10), (3, 0.10)] {
            let xs = [0.0, 5.0];
            let (mut w, ids, car) = setup(Conditions::bad(loss), seed, &xs);
            let (a, b) = (ids[0], ids[1]);
            let (ida, idb) = (w.id(a), w.id(b));
            w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
            assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)));
            assert_eq!(w.core.seat_holder(car, -1), Some(ida));
            // A gets out: A is still the nearest, so it keeps it.
            w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
            w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
            assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)), "seed {seed}");
            assert_eq!(w.core.seat_holder(car, -1), None);
            // B asks for the wheel: B drives it now, epoch 1, and everyone who takes vehicles is told.
            w.cl[b].request_seat(car, -1, true);
            w.run(2000, |w| tick(w, &ids, &xs, car, 20.0, &[]));
            assert_eq!(w.core.vehicle_owner(car), Some((idb, 1)), "seed {seed}: {:?}", w.core.log);
            assert_eq!(w.cl[b].driving.get(&car), Some(&1));
            assert_eq!(w.cl[a].owners.get(&car), Some(&(idb, 1)));
            assert!(!w.cl[a].mine.values().any(|&n| n == car), "A no longer counts it as its own");
            assert_eq!(w.cl[a].seats.get(&(car, -1)), Some(&idb), "A is told who sits at the wheel");
            // A now sees B's poses of it.
            let r = &w.cl[a].remotes[&car];
            assert_eq!(r.timeline.at(r.timeline.last_t().unwrap()).unwrap().pos[0], 20.0, "seed {seed}");
            // A pose from before the hand-over (epoch 0) is dropped, even from the owner; A's are not its to send.
            let t = w.cl[b].server_now(w.local(b)).unwrap();
            let stale = Msg::move_with_epoch(car, u32::MAX / 2, t, &at(999.0), 0);
            let now = w.now;
            w.core.on_datagram(addr(b + 1), &stale, now);
            let la = w.local(a);
            w.cl[a].send_vehicle_move(car, at(777.0), la);
            w.run(1000, |w| tick(w, &ids, &xs, car, 21.0, &[]));
            let r = &w.cl[a].remotes[&car];
            assert_eq!(r.timeline.at(r.timeline.last_t().unwrap()).unwrap().pos[0], 21.0, "seed {seed}");
        }
    }

    #[test]
    fn scripts_read_seats_the_server_believes() {
        let xs = [0.0, 3.0, 400.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 1, &xs);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let (ida, idb, idc) = (w.id(a), w.id(b), w.id(c));
        w.cl[a].set_node(ida, vimp_proto::NODE_HEALTH, vimp_proto::health(160, false));
        w.cl[a].set_node(ida, vimp_proto::NODE_WEAPON, vimp_proto::weapon(0xA271_9263, false));
        w.cl[a].set_node(car, vimp_proto::NODE_APPEARANCE, vimp_proto::appearance(0xC0B1_2764_9D0E_3347, 0));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        let see = |w: &World, net: u16| w.core.entity_view(net).unwrap();
        let driver = see(&w, ida);
        assert_eq!((driver.vehicle, driver.health, driver.weapon), (Some((car, -1)), 160, Some(0)));
        assert_eq!((see(&w, car).model, see(&w, car).owner, see(&w, car).vehicle), (0xC0B1_2764_9D0E_3347, ida, None));
        w.cl[b].request_seat(car, 0, true);
        w.cl[c].set_node(idc, NODE_VEHICLE, vehicle(car, 1));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, 0), Some(idb));
        assert_eq!(see(&w, idb).vehicle, None, "given the seat, not in it yet");
        assert_eq!(see(&w, idc).vehicle, None, "400 m away");
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, 0));
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(see(&w, idb).vehicle, Some((car, 0)));
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.cl[a].set_node(ida, vimp_proto::NODE_HEALTH, vimp_proto::health(100, true));
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!((see(&w, ida).vehicle, see(&w, ida).health), (None, 0));
        assert_eq!(w.core.entity_views(), w.core.entity_views().iter().map(|v| see(&w, v.net)).collect::<Vec<_>>());
    }

    #[test]
    fn scripts_read_how_a_car_moves_and_what_state_it_is_in() {
        use vimp_proto::{VehState, NODE_MOTION, NODE_NPC_REACT, NODE_VEHSTATE};
        let xs = [0.0, 200.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 5, &xs);
        w.core.cfg.npc_sync = true;  // off as the server ships for now; this reads a shared person's reaction
        let (a, ida) = (ids[0], w.id(ids[0]));
        let see = |w: &World, net: u16| w.core.entity_view(net).unwrap();
        let drive = |w: &mut World| {
            if w.now % 50 == 0 {
                let l = w.local(a);
                w.walk(a, at(0.0));
                w.walk(ids[1], at(200.0));
                w.cl[a].send_vehicle_move(car, vimp_proto::Pose { vel: [3.0, 4.0, 0.0], rot: [0.5, -0.25], ..at(1.0) }, l);
            }
        };
        w.run(500, drive);
        let seen = see(&w, car);
        assert_eq!((seen.velocity, seen.tilt, seen.state), ([3.0, 4.0, 0.0], [0.5, -0.25], Some(VehState::UNSAID)));
        assert_eq!((see(&w, ida).state, see(&w, ida).ragdoll), (None, false));
        w.cl[a].set_node(car, NODE_VEHSTATE, vec![1, 0, 2, 0, 200, 25, 0b0100_1110, 0, 0, 0, 0, 0b0101_0000, 3, 0]);
        w.cl[a].set_node(ida, NODE_MOTION, vimp_proto::motion(vimp_proto::MOTION_RAGDOLL, 0, 0, 0));
        w.cl[a].send_blob(blob::KIND_HELLO_NPCS, &[]);
        w.run(500, drive);
        w.cl[a].claim(2, vimp_proto::ENTITY_PED);
        w.run(500, drive);
        let want = VehState {
            doors_open: 1,
            tyres_burst: 2,
            body: 200,
            engine: 25,
            lights: Some((true, true)),
            siren: true,
            locked: Some(true),
        };
        assert_eq!(see(&w, car).state, Some(want));
        assert!(see(&w, ida).ragdoll);
        let npc = w.cl[a].mine[&2];
        assert!(!see(&w, npc).ragdoll);
        w.cl[a].set_node(npc, NODE_NPC_REACT, vimp_proto::npc_react(vimp_proto::REACT_KNOCKDOWN, 0, 0));
        w.run(500, drive);
        assert!(see(&w, npc).ragdoll);
        w.run(2_500, |w| w.walk(ids[1], at(200.0)));
        assert_eq!((see(&w, car).owner, see(&w, car).velocity), (ida, [0.0; 3]), "its game went silent");
        w.run(500, drive);
        assert_eq!(see(&w, car).velocity, [3.0, 4.0, 0.0]);
        let bye = w.cl[a].bye();
        w.net.send(w.now, a + 1, SERVER, bye);
        w.dead[a] = true;
        w.run(1000, |w| w.walk(ids[1], at(200.0)));
        let kept = see(&w, car);
        assert_eq!((kept.owner, kept.velocity, kept.tilt, kept.state), (0, [0.0; 3], [0.5, -0.25], Some(want)), "kept still, as it was left");
    }

    #[test]
    fn a_player_who_says_it_sits_at_a_held_wheel_does_not_take_the_car() {
        // A derby: B's game mistook A's car (the same model, a crash away) for a parked one of its own and asks
        // for A's wheel, then says it sits there. The seat is refused as taken, and the car stays A's.
        let xs = [0.0, 3.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 1, &xs);
        let (a, b) = (ids[0], ids[1]);
        let (ida, idb) = (w.id(a), w.id(b));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)));
        assert_eq!(w.core.seat_holder(car, -1), Some(ida));
        w.cl[b].request_seat(car, -1, true);
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, -1));
        w.run(2000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)), "{:?}", w.core.log);
        assert_eq!(w.core.seat_holder(car, -1), Some(ida));
        assert!(!w.cl[b].driving.contains_key(&car), "B was never handed A's car");
        assert!(w.core.log.iter().any(|l| l.contains("refused") && l.contains("taken")));
        assert!(w.core.log.iter().any(|l| l.contains("held by") && l.contains("ignored")));
        assert!(!w.core.log.iter().any(|l| l.contains("its new driver")), "{:?}", w.core.log);
        // A gets out: the wheel is free, and B's word for it counts again.
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(0, 0));
        w.run(200, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, -1));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, -1), Some(idb));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(idb), "{:?}", w.core.log);
    }

    #[test]
    fn a_passenger_who_says_it_sits_at_the_held_wheel_keeps_its_seat_and_no_one_sees_it_move() {
        let xs = [0.0, 3.0, 6.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 1, &xs);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let (ida, idb) = (w.id(a), w.id(b));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[b].request_seat(car, 0, true);
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, 0));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, 0), Some(idb), "{:?}", w.core.log);
        assert_eq!(w.cl[c].remotes[&idb].nodes[&NODE_VEHICLE].1, vehicle(car, 0));
        assert_eq!(w.cl[c].seats.get(&(car, 0)), Some(&idb));
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, -1));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert!(w.core.log.iter().any(|l| l.contains("held by") && l.contains("ignored")), "{:?}", w.core.log);
        assert_eq!(w.core.seat_holder(car, -1), Some(ida));
        assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)));
        assert_eq!(w.core.seat_holder(car, 0), Some(idb), "B still sits in its seat: {:?}", w.core.log);
        assert_eq!(w.cl[c].seats.get(&(car, 0)), Some(&idb), "C is not told B's seat is free");
        assert_eq!(w.cl[c].remotes[&idb].nodes[&NODE_VEHICLE].1, vehicle(car, 0), "C still sees B in its seat");
        w.cl[c].request_seat(car, 0, true);
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert!(w.cl[c].refused_seats.contains(&(car, 0, idb, blob::SEAT_TAKEN)), "C's G finds B's seat taken: {:?}", w.cl[c].refused_seats);
        assert_eq!(w.core.seat_holder(car, 0), Some(idb));
        let d = w.add("P3");
        w.cl[d].hello_vehicles();
        w.run(1500, |w| {
            tick(w, &ids, &xs, car, 1.0, &[]);
            w.walk(d, at(9.0));
        });
        assert_eq!(w.cl[d].remotes[&idb].nodes[&NODE_VEHICLE].1, vehicle(car, 0), "a late joiner sees B in its seat");
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(0, 0));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, 0), None);
        assert_eq!(w.cl[c].remotes[&idb].nodes[&NODE_VEHICLE].1, vehicle(0, 0));
    }

    #[test]
    fn a_distant_player_naming_a_seat_in_its_vehicle_node_gets_neither_the_seat_nor_the_car() {
        // Like sixm's corrected_passenger_pose_and_distant_driver_cannot_transfer_vehicle: B is 500 m away and says it
        // sits at the wheel (and in a rear seat). The server believes neither; once B stands next to it, it does.
        let far = [0.0, 500.0, 501.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 1, &far);
        let (a, b) = (ids[0], ids[1]);
        let (ida, idb) = (w.id(a), w.id(b));
        w.run(500, |w| tick(w, &ids, &far, car, 1.0, &[]));
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.run(500, |w| tick(w, &ids, &far, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, -1), None);
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, -1));
        w.run(1000, |w| tick(w, &ids, &far, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)), "{:?}", w.core.log);
        assert_eq!(w.core.seat_holder(car, -1), None);
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, 1));
        w.run(500, |w| tick(w, &ids, &far, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, 1), None);
        assert!(w.core.log.iter().any(|l| l.contains("more than") && l.contains("ignored")), "{:?}", w.core.log);
        let c = ids[2];
        assert_eq!(w.cl[c].remotes[&idb].nodes[&NODE_VEHICLE].1, vehicle(0, 0), "current observer sees B on foot");
        let late = w.add("late observer");
        w.run(1500, |w| {
            tick(w, &ids, &far, car, 1.0, &[]);
            w.walk(late, at(501.0));
        });
        assert_eq!(w.cl[late].remotes[&idb].nodes[&NODE_VEHICLE].1, vehicle(0, 0), "snapshot agrees with live relay");
        // B stands beside it: the same node counts.
        let near = [0.0, 3.0, 4.0];
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(0, 0));
        w.run(300, |w| tick(w, &ids, &near, car, 1.0, &[]));
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, -1));
        w.run(1000, |w| tick(w, &ids, &near, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, -1), Some(idb));
        assert_eq!(w.cl[c].remotes[&idb].nodes[&NODE_VEHICLE].1, vehicle(car, -1), "valid re-entry still replicates");
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(idb), "{:?}", w.core.log);
    }

    #[test]
    fn owners_and_seats_respect_routing_buckets() {
        // C is nearer than B but in another world: when A leaves, B gets the car; C cannot sit in it either.
        let xs = [0.0, 10.0, 4.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 1, &xs);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let (idb, idc) = (w.id(b), w.id(c));
        assert!(w.core.set_player_routing_bucket(idc, 3));
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[c].request_seat(car, 0, true);
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, 0), None);
        assert_eq!(w.cl[c].refused_seats, vec![(car, 0, 0, blob::SEAT_NO_VEHICLE)]);
        w.cl[c].set_node(idc, NODE_VEHICLE, vehicle(car, 1));
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, 1), None, "its node does not name a seat in another world");
        let bye = w.cl[a].bye();
        w.net.send(w.now, a + 1, SERVER, bye);
        w.dead[a] = true;
        w.run(2000, |w| tick(w, &ids, &xs, car, 2.0, &[]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(idb), "{:?}", w.core.log);
    }

    fn proximity_world(xs: &[f32]) -> (World, Vec<usize>, u16) {
        let mut w = World::with(Config::default(), Conditions::PERFECT, 7);
        let ids: Vec<usize> = xs.iter().enumerate().map(|(i, _)| w.add(&format!("P{i}"))).collect();
        for &i in &ids {
            w.cl[i].hello_vehicles();
        }
        w.cl[ids[0]].claim(1, ENTITY_VEHICLE);
        w.run(1500, |w| {
            for (k, &i) in ids.iter().enumerate() {
                w.walk(i, at(xs[k]));
            }
        });
        let car = w.cl[ids[0]].mine[&1];
        (w, ids, car)
    }

    #[test]
    fn a_driverless_car_goes_to_whoever_stays_near_it_while_its_owner_is_far() {
        // A leaves the car at x 1 and is 299 m away; B stands 19 m from it: after 5 s (not before) the car is B's.
        let start = [0.0, 20.0];
        let (mut w, ids, car) = proximity_world(&start);
        let (a, b) = (ids[0], ids[1]);
        let (ida, idb) = (w.id(a), w.id(b));
        w.run(500, |w| tick(w, &ids, &start, car, 1.0, &[]));
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        let xs = [300.0, 20.0];
        w.run(3000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(ida), "not yet: {:?}", w.core.log);
        w.run(5000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(idb), "{:?}", w.core.log);
        assert!(w.core.log.iter().any(|l| l.contains("another player is near it and its owner is far")));
        assert!(w.cl[b].driving.contains_key(&car), "B was told it is its");
    }

    #[test]
    fn a_car_whose_owner_is_near_or_whose_new_neighbour_only_passes_by_stays_put() {
        // The owner 60 m away (inside AREA_LEAVE): B beside the car takes nothing. A driver is never replaced.
        let start = [0.0, 20.0];
        let (mut w, ids, car) = proximity_world(&start);
        let (a, _b) = (ids[0], ids[1]);
        let ida = w.id(a);
        w.run(500, |w| tick(w, &ids, &start, car, 1.0, &[]));
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        let xs = [60.0, 20.0];
        w.run(8000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(ida));
        // A far but at the wheel: stays.
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(car, -1));
        let xs = [250.0, 20.0];
        w.run(8000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(ida), "{:?}", w.core.log);
    }

    #[test]
    fn a_car_the_server_holds_goes_to_the_first_player_who_comes_near() {
        let start = [0.0, 200.0];
        let (mut w, ids, car) = proximity_world(&start);
        let (a, b) = (ids[0], ids[1]);
        let idb = w.id(b);
        w.run(500, |w| tick(w, &ids, &start, car, 1.0, &[]));
        let bye = w.cl[a].bye();
        w.net.send(w.now, a + 1, SERVER, bye);
        w.dead[a] = true;
        w.run(2000, |w| tick(w, &ids, &start, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(0), "the server keeps it");
        w.run(3000, |w| tick(w, &ids, &start, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(0), "B is 200 m away");
        let near = [0.0, 30.0];
        w.run(2500, |w| tick(w, &ids, &near, car, 1.0, &[a]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(idb), "{:?}", w.core.log);
    }

    #[test]
    fn a_new_owner_that_sends_nothing_for_2_s_loses_the_car() {
        let xs = [0.0, 4.0, 30.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 1, &xs);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let (ida, idb, idc) = (w.id(a), w.id(b), w.id(c));
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.cl[b].request_seat(car, -1, true);
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[b]));
        assert_eq!(w.core.vehicle_owner(car), Some((idb, 1)));
        // B never reports it: after 2 s the next nearest (C: A is at 0, nearer, so A first).
        w.run(2000, |w| tick(w, &ids, &xs, car, 1.0, &[b]));
        assert_eq!(w.core.vehicle_owner(car), Some((ida, 2)), "{:?}", w.core.log);
        // A reports it: it stays A's.
        w.run(3000, |w| tick(w, &ids, &xs, car, 1.0, &[b]));
        assert_eq!(w.core.vehicle_owner(car), Some((ida, 2)));
        // Now no one but C reports anything: B (asks for the wheel) and A go silent.
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, -1));
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[a, b]));
        assert_eq!(w.core.vehicle_owner(car), Some((idb, 3)));
        w.run(2500, |w| tick(w, &ids, &xs, car, 1.0, &[a, b]));
        assert_eq!(w.core.vehicle_owner(car), Some((ida, 4)), "B silent: the nearest but B");
        w.run(2500, |w| tick(w, &ids, &xs, car, 1.0, &[a, b, c]));
        assert_eq!(w.core.vehicle_owner(car), Some((idc, 5)), "A silent too: C");
        w.run(2500, |w| tick(w, &ids, &xs, car, 1.0, &[a, b, c]));
        assert_eq!(w.core.vehicle_owner(car), Some((0, 6)), "no one reports it: the server keeps it");
        assert!(w.core.log.iter().any(|l| l.contains("sent no pose of it")));
    }

    #[test]
    fn when_its_owner_leaves_the_nearest_takes_it_else_the_server_keeps_it() {
        // B within reach (150 m): B takes it.
        let xs = [0.0, 60.0];
        let (mut w, ids, car) = setup(Conditions::bad(0.10), 4, &xs);
        let (a, b) = (ids[0], ids[1]);
        let idb = w.id(b);
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        for _ in 0..3 {
            let bye = w.cl[a].bye();
            w.net.send(w.now, a + 1, SERVER, bye);
        }
        w.dead[a] = true;
        w.run(2000, |w| tick(w, &ids, &xs, car, 2.0, &[]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(idb));
        assert!(w.cl[b].driving.contains_key(&car));

        // B beyond reach (200 m, still in range): the server keeps it where it was, and B still sees it.
        let xs = [0.0, 200.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 5, &xs);
        let (a, b) = (ids[0], ids[1]);
        let idb = w.id(b);
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[a].bye();
        let bye = w.cl[a].bye();
        w.net.send(w.now, a + 1, SERVER, bye);
        w.dead[a] = true;
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car), Some((0, 1)));
        assert!(w.cl[b].remotes.contains_key(&car), "B still sees the kept car");
        // B walks to it and takes the wheel.
        let xs = [0.0, 3.0];
        w.run(500, |w| w.walk(b, at(3.0)));
        w.cl[b].request_seat(car, -1, true);
        w.run(1000, |w| tick(w, &ids, &xs, car, 5.0, &[a]));
        assert_eq!(w.core.vehicle_owner(car), Some((idb, 2)));
    }

    /// A leaves its car behind (KIND_PARK): with no one within reach the server keeps it where it stands and
    /// everyone still sees it; A takes the wheel again later. With someone near, they take it. Not while A drives.
    #[test]
    fn a_car_left_parked_stays_in_everyones_game() {
        let xs = [0.0, 200.0];
        let (mut w, ids, car) = setup(Conditions::bad(0.10), 21, &xs);
        let (a, b) = (ids[0], ids[1]);
        let ida = w.id(a);
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert!(
            w.cl[a].blobs.iter().any(|(k, body)| *k == blob::KIND_HELLO_VEHICLES
                && body.first().is_some_and(|f| f & blob::VEHICLES_PARK != 0)),
            "the server says it takes PARK"
        );
        // Parking while at the wheel does nothing.
        w.cl[a].send_blob(blob::KIND_PARK, &blob::park(car));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)));
        // A gets out and walks off (beyond the 60 m a stranger must stay within to take it): it parks the car, and
        // the server keeps it.
        let far = [300.0, 200.0];
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.run(500, |w| tick(w, &ids, &far, car, 1.0, &[]));
        w.cl[a].send_blob(blob::KIND_PARK, &blob::park(car));
        w.run(1500, |w| tick(w, &ids, &far, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car), Some((0, 1)), "{:?}", w.core.log);
        assert_eq!(w.cl[a].owners.get(&car), Some(&(0, 1)), "A is told");
        assert!(w.cl[b].remotes.contains_key(&car), "B still sees it");
        assert!(w.core.log.iter().any(|l| l.contains("left it parked")));
        // Much later (within vimp_vehicle_keep) it is still there; A takes the wheel again.
        w.run(60_000, |w| tick(w, &ids, &far, car, 1.0, &[a]));
        assert_eq!(w.core.vehicle_owner(car), Some((0, 1)));
        w.cl[a].request_seat(car, -1, true);
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(ida));

        // Someone within reach: they take it.
        let xs = [0.0, 60.0];
        let far = [300.0, 60.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 22, &xs);
        let (a, b) = (ids[0], ids[1]);
        let (ida, idb) = (w.id(a), w.id(b));
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.run(500, |w| tick(w, &ids, &far, car, 1.0, &[]));
        w.cl[a].send_blob(blob::KIND_PARK, &blob::park(car));
        w.run(1000, |w| tick(w, &ids, &far, car, 1.0, &[]));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(idb));
    }

    /// B pushes A's car while no one drives it (KIND_PUSH): it is B's, so B's game moves it. Not while A drives it,
    /// not from beyond PUSH_REACH, and not straight back to A within PUSH_HOLD_MS (two players pushing the same car).
    #[test]
    fn a_car_pushed_while_no_one_drives_it_goes_to_the_pusher() {
        for (seed, loss) in [(31, 0.0), (32, 0.10)] {
            let xs = [0.0, 5.0];
            let (mut w, ids, car) = setup(Conditions::bad(loss), seed, &xs);
            let (a, b) = (ids[0], ids[1]);
            let (ida, idb) = (w.id(a), w.id(b));
            w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
            assert!(
                w.cl[b].blobs.iter().any(|(k, body)| *k == blob::KIND_HELLO_VEHICLES
                    && body.first().is_some_and(|f| f & blob::VEHICLES_PUSH != 0)),
                "the server says it takes PUSH"
            );
            // A at the wheel: no.
            w.cl[b].send_blob(blob::KIND_PUSH, &blob::push(car));
            w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
            assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)));
            // A gets out and stays by it: still A's.
            w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
            w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
            assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)), "{:?}", w.core.log);
            // B 20 m away: no.
            let far = [0.0, 20.0];
            w.run(500, |w| tick(w, &ids, &far, car, 1.0, &[]));
            w.cl[b].send_blob(blob::KIND_PUSH, &blob::push(car));
            w.run(1000, |w| tick(w, &ids, &far, car, 1.0, &[]));
            assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)));
            // B beside it: B's.
            w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
            w.cl[b].send_blob(blob::KIND_PUSH, &blob::push(car));
            w.run(1000, |w| tick(w, &ids, &xs, car, 2.0, &[a]));
            assert_eq!(w.core.vehicle_owner(car), Some((idb, 1)), "{:?}", w.core.log);
            assert!(w.core.log.iter().any(|l| l.contains("a player pushes it")));
            assert_eq!(w.cl[a].owners.get(&car), Some(&(idb, 1)), "A is told");
            // A pushes it back at once: no.
            w.cl[a].send_blob(blob::KIND_PUSH, &blob::push(car));
            w.run(1000, |w| tick(w, &ids, &xs, car, 2.0, &[a]));
            assert_eq!(w.core.vehicle_owner(car), Some((idb, 1)));
            // After PUSH_HOLD_MS: A's again.
            w.run(2500, |w| tick(w, &ids, &xs, car, 2.0, &[a]));
            w.cl[a].send_blob(blob::KIND_PUSH, &blob::push(car));
            w.run(1000, |w| tick(w, &ids, &xs, car, 2.0, &[b]));
            assert_eq!(w.core.vehicle_owner(car), Some((ida, 2)), "{:?}", w.core.log);
        }
    }

    /// X2: B drives at A's parked car. Its PUSH, sent 0.6 s before the crash (farther than PUSH_REACH), makes the car
    /// B's before they touch. Standing still that far away, or driving away from it, it does not.
    #[test]
    fn a_parked_car_about_to_be_hit_is_the_drivers_before_the_crash() {
        for (seed, loss) in [(51, 0.0), (52, 0.05)] {
            let xs = [0.0, 40.0];
            let (mut w, ids, car) = setup(Conditions::bad(loss), seed, &xs);
            let (a, b) = (ids[0], ids[1]);
            let (ida, idb) = (w.id(a), w.id(b));
            w.cl[b].claim(9, ENTITY_VEHICLE);
            // B's car at x, at vx m/s; A's car stands at 1.0 with no one in it.
            let step = |w: &mut World, x: f32, vx: f32| {
                if w.now % 50 != 0 {
                    return;
                }
                tick(w, &ids, &[0.0, x], car, 1.0, &[b]);
                if let Some(&n) = w.cl[b].mine.get(&9) {
                    let l = w.local(b);
                    w.cl[b].send_vehicle_move(n, Pose { vel: [vx, 0.0, 0.0], ..at(x) }, l);
                }
            };
            w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
            w.run(1500, |w| step(w, 40.0, 0.0));
            let ram = w.cl[b].mine[&9];
            w.cl[b].request_seat(ram, -1, true);
            w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(ram, -1));
            w.run(1000, |w| step(w, 40.0, 0.0));
            assert_eq!(w.core.seat_holder(ram, -1), Some(idb));
            assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)));
            // Standing 20 m from it, then driving away from there: still A's.
            for vx in [0.0, 25.0] {
                w.run(500, |w| step(w, 21.0, vx));
                w.cl[b].send_blob(blob::KIND_PUSH, &blob::push(car));
                w.run(700, |w| step(w, 21.0, vx));
                assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)), "{:?}", w.core.log);
            }
            // At it, 25 m/s from 40 m: asked for at 0.6 s from the touch (cars 4.5 m apart), it is B's by then.
            let start = w.now;
            let x = |now: u64| (40.0 - 25.0 * (now - start) as f32 / 1000.0).max(5.5);
            let mut asked = false;
            let mut before = None;
            w.run(1400, |w| {
                let at_x = x(w.now);
                step(w, at_x, -25.0);
                if !asked && at_x - 1.0 <= 4.5 + 0.6 * 25.0 {
                    asked = true;
                    w.cl[b].send_blob(blob::KIND_PUSH, &blob::push(car));
                }
                if before.is_none() && w.cl[b].driving.contains_key(&car) {
                    before = Some(at_x - 5.5);
                }
            });
            assert_eq!(w.core.vehicle_owner(car), Some((idb, 1)), "{:?}", w.core.log);
            assert!(before.is_some_and(|m| m > 0.0), "B was told {before:?} m before the touch");
            assert!(w.core.log.iter().any(|l| l.contains("is about to hit it")), "{:?}", w.core.log);
        }
    }

    /// B breaks a window and a tyre on its copy of A's car (KIND_VEH_HIT): A, its owner, is told, so A's game breaks
    /// them and its VEHSTATE takes them to everyone. Not from beyond VEH_HIT_REACH, not more than VEH_HITS_PER_S a
    /// second, not A's own, and not to an owner that never said HELLO_VEH_HITS.
    #[test]
    fn a_window_broken_on_a_copy_reaches_the_cars_owner() {
        let hits = |w: &World, i: usize| -> Vec<Vec<u8>> {
            w.cl[i].blobs.iter().filter(|(k, _)| *k == blob::KIND_VEH_HIT).map(|(_, b)| b.clone()).collect()
        };
        for (seed, loss) in [(41, 0.0), (42, 0.10)] {
            let xs = [0.0, 20.0];
            let (mut w, ids, car) = setup(Conditions::bad(loss), seed, &xs);
            let (a, b) = (ids[0], ids[1]);
            w.cl[a].send_blob(blob::KIND_HELLO_VEH_HITS, &[]);
            w.cl[b].send_blob(blob::KIND_HELLO_VEH_HITS, &[]);
            w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
            for i in [a, b] {
                assert!(w.cl[i].blobs.iter().any(|(k, body)| *k == blob::KIND_HELLO_VEH_HITS && body.is_empty()), "answered");
            }
            w.cl[b].send_blob(blob::KIND_VEH_HIT, &blob::veh_hit(car, 0b1, 0b10));
            w.cl[a].send_blob(blob::KIND_VEH_HIT, &blob::veh_hit(car, 0b100, 0));  // its own: no one to tell
            w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
            assert_eq!(hits(&w, a), vec![blob::veh_hit(car, 0b1, 0b10)], "{:?}", w.core.log);
            assert!(hits(&w, b).is_empty());
            assert!(w.core.log.iter().any(|l| l.contains("broke windows 0x01 tyres 0x02")));
            // Twelve at once: eight are passed.
            for i in 0..12u8 {
                w.cl[b].send_blob(blob::KIND_VEH_HIT, &blob::veh_hit(car, 1 << (i % 8), 0));
            }
            w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
            assert_eq!(hits(&w, a).len(), 1 + vimp_server::VEH_HITS_PER_S as usize);
            // B 300 m off: not believed.
            let far = [0.0, 300.0];
            w.run(1500, |w| tick(w, &ids, &far, car, 1.0, &[]));
            w.cl[b].send_blob(blob::KIND_VEH_HIT, &blob::veh_hit(car, 0b1000, 0));
            w.run(1000, |w| tick(w, &ids, &far, car, 1.0, &[]));
            assert_eq!(hits(&w, a).len(), 1 + vimp_server::VEH_HITS_PER_S as usize);
        }
        // An owner that never said HELLO_VEH_HITS (an older client) is told nothing.
        let xs = [0.0, 20.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 43, &xs);
        let (a, b) = (ids[0], ids[1]);
        w.cl[b].send_blob(blob::KIND_HELLO_VEH_HITS, &[]);
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[b].send_blob(blob::KIND_VEH_HIT, &blob::veh_hit(car, 0b1, 0));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert!(hits(&w, a).is_empty());
        assert!(w.cl[a].blobs.iter().all(|(k, _)| *k != blob::KIND_HELLO_VEH_HITS));
    }

    /// A kept vehicle goes after vimp_vehicle_keep, for everyone.
    #[test]
    fn a_kept_car_goes_after_vimp_vehicle_keep() {
        let xs = [0.0, 200.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 23, &xs);
        w.core.cfg.vehicle_keep_ms = 10_000;
        let (a, b) = (ids[0], ids[1]);
        let ida = w.id(a);
        let far = [300.0, 200.0];
        w.run(500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.run(500, |w| tick(w, &ids, &far, car, 1.0, &[]));
        w.cl[a].send_blob(blob::KIND_PARK, &blob::park(car));
        w.run(5_000, |w| tick(w, &ids, &far, car, 1.0, &[a]));
        assert_eq!(w.core.vehicle_owner(car), Some((0, 1)));
        w.run(7_000, |w| tick(w, &ids, &far, car, 1.0, &[a]));
        assert_eq!(w.core.vehicle_owner(car), None, "{:?}", w.core.log);
        assert!(!w.cl[b].remotes.contains_key(&car), "gone for B too");
    }

    /// A drives its car; its game dies and comes back (same install key, same name, a new port). The old session
    /// goes at once ("reconnecting"); its seat goes free and its car goes as when a player leaves (the nearest
    /// within reach, else the server keeps it); the new session hears of vehicles, sees the car and takes the wheel
    /// (epoch up); the old session's late poses are dropped.
    #[test]
    fn coming_back_with_the_same_license_frees_the_car_and_the_new_session_takes_it() {
        let key = "0123456789abcdef0123";
        for (seed, loss, bx) in [(11, 0.0, 200.0f32), (12, 0.10, 200.0), (13, 0.0, 60.0), (14, 0.10, 60.0)] {
            let mut w = World::new(Conditions::bad(loss), seed);
            let a = w.add_keyed("Ana", key);
            let b = w.add("Bea");
            w.cl[a].hello_vehicles();
            w.cl[b].hello_vehicles();
            w.cl[a].claim(1, ENTITY_VEHICLE);
            w.run(2000, |w| {
                w.walk(a, at(0.0));
                w.walk(b, at(bx));
            });
            let car = w.cl[a].mine[&1];
            let (ida, idb) = (w.id(a), w.id(b));
            w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(car, -1));
            let ids = [a, b];
            w.run(1500, |w| tick(w, &ids, &[0.0, bx], car, 1.0, &[]));
            assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)), "seed {seed}");
            assert_eq!(w.core.seat_holder(car, -1), Some(ida));

            // A's game dies at the wheel and comes back from another port, well before TIMEOUT_MS.
            w.dead[a] = true;
            let a2 = w.add_keyed("Ana", key);
            let ida2 = w.id(a2);
            assert_ne!(ida2, ida);
            assert!(w.core.log.iter().any(|l| l.contains(&format!("(id {ida}): reconnecting"))), "{:?}", w.core.log);
            assert_eq!(w.core.seat_holder(car, -1), None, "seed {seed}: its seat goes free");
            let keeper = if bx <= vimp_server::OWNER_REACH { idb } else { 0 };
            assert_eq!(w.core.vehicle_owner(car), Some((keeper, 1)), "seed {seed}: {:?}", w.core.log);

            // The new session hears of vehicles and sees the car (whoever keeps it), then takes the wheel.
            w.cl[a2].hello_vehicles();
            let drive = |w: &mut World, x: f32, ax: f32| {
                w.walk(a2, at(ax));
                w.walk(b, at(bx));
                if w.now % 50 == 0 {
                    for i in [a2, b] {
                        if w.cl[i].driving.contains_key(&car) {
                            let l = w.local(i);
                            w.cl[i].send_vehicle_move(car, at(x), l);
                        }
                    }
                }
            };
            // The new session stands 70 m from the car, outside the 60 m within which the server hands a car it holds to
            // whoever is near it.
            w.run(1500, |w| drive(w, 1.0, 70.0));
            assert!(w.cl[a2].vehicles, "seed {seed}");
            assert!(w.cl[a2].remotes.contains_key(&car), "seed {seed}: the new session sees its old car");
            assert_eq!(w.cl[a2].owners.get(&car), Some(&(keeper, 1)), "seed {seed}");
            assert!(w.cl[a2].mine.is_empty(), "the new session claims nothing by itself");
            w.run(500, |w| drive(w, 1.0, 0.0));
            w.cl[a2].request_seat(car, -1, true);
            w.run(2000, |w| drive(w, 7.0, 0.0));
            assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(ida2), "seed {seed}: {:?}", w.core.log);
            assert!(w.cl[a2].driving.contains_key(&car));
            assert_eq!(w.core.seat_holder(car, -1), Some(ida2));

            // Late poses from the old session's port (with its epoch, or none) change nothing.
            let t = w.cl[a2].server_now(w.local(a2)).unwrap();
            let now = w.now;
            for ep in [0u16, 1, 2] {
                let stale = Msg::move_with_epoch(car, u32::MAX / 2, t, &at(999.0), ep);
                w.core.on_datagram(addr(a + 1), &stale, now);
            }
            w.run(1000, |w| drive(w, 8.0, 0.0));
            let r = &w.cl[b].remotes[&car];
            assert_eq!(r.timeline.at(r.timeline.last_t().unwrap()).unwrap().pos[0], 8.0, "seed {seed}");
            assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(ida2));
        }
    }

    /// VI:MP starts over in the same game (same address, a new session) while its car is out there. It asks for
    /// its old entity back (as the game's client does: the wheel, when the server keeps it) instead of claiming
    /// its car anew: everyone sees one car, its owner the new session, epoch up. If someone took the car
    /// meanwhile, it stays theirs: the one coming back claims nothing.
    #[test]
    fn starting_over_in_the_same_game_takes_the_old_car_back_unless_someone_took_it() {
        for (seed, loss, bx, b_takes) in [(31, 0.0, 200.0f32, false), (32, 0.10, 200.0, false), (33, 0.0, 4.0, true), (34, 0.10, 4.0, true)] {
            let mut w = World::new(Conditions::bad(loss), seed);
            let a = w.add("Ana");
            let b = w.add("Bea");
            w.cl[a].hello_vehicles();
            w.cl[b].hello_vehicles();
            w.cl[a].claim(1, ENTITY_VEHICLE);
            w.run(2000, |w| {
                w.walk(a, at(0.0));
                w.walk(b, at(bx));
            });
            let car = w.cl[a].mine[&1];
            let (ida, idb) = (w.id(a), w.id(b));
            w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(car, -1));
            w.run(1500, |w| tick(w, &[a, b], &[0.0, bx], car, 1.0, &[]));
            assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)), "seed {seed}");

            // Starts over: same address, fresh lanes, no id. The game's car is still there (at x 1).
            w.cl[a] = Client::new("Ana");
            for _ in 0..3000 {
                if w.cl[a].id.is_some() {
                    break;
                }
                w.frame();
            }
            let ida2 = w.id(a);
            assert_ne!(ida2, ida, "seed {seed}");
            w.cl[a].hello_vehicles();
            let mut asked = false;
            w.run(3000, |w| {
                w.walk(a, at(0.0));
                w.walk(b, at(bx));
                if b_takes && w.now % 50 == 0 {
                    if w.cl[b].driving.contains_key(&car) && !w.cl[b].seats.contains_key(&(car, -1)) {
                        w.cl[b].request_seat(car, -1, true);
                    }
                    if w.cl[b].driving.contains_key(&car) {
                        let l = w.local(b);
                        w.cl[b].send_vehicle_move(car, at(4.0), l);
                    }
                }
                // The game's client: its old entity, kept by the server, is asked back; someone else's is left.
                if !asked && w.cl[a].owners.get(&car).is_some_and(|o| o.0 == 0) {
                    w.cl[a].request_seat(car, -1, true);
                    asked = true;
                }
                if w.now % 50 == 0 && w.cl[a].driving.contains_key(&car) {
                    let l = w.local(a);
                    w.cl[a].send_vehicle_move(car, at(1.0), l);
                }
            });
            let ids: Vec<u16> = w.cl[b].remotes.keys().copied().collect();
            if b_takes {
                assert_eq!(w.core.vehicle_owner(car), Some((idb, 1)), "seed {seed}: B keeps it: {:?}", w.core.log);
                assert!(!asked, "seed {seed}");
                assert!(w.cl[a].remotes.contains_key(&car), "seed {seed}: A sees B's car");
                assert_eq!(ids, vec![ida2], "seed {seed}: B sees A and drives the one car");
            } else {
                assert_eq!(w.core.vehicle_owner(car), Some((ida2, 2)), "seed {seed}: {:?}", w.core.log);
                assert_eq!(w.cl[a].driving.get(&car), Some(&2));
                let mut want = vec![ida2, car];
                want.sort();
                assert_eq!(ids, want, "seed {seed}: B sees A and one car");
                let r = &w.cl[b].remotes[&car];
                assert_eq!(r.timeline.at(r.timeline.last_t().unwrap()).unwrap().pos[0], 1.0, "seed {seed}");
            }
            assert!(w.cl[a].mine.is_empty(), "seed {seed}: nothing claimed anew");
        }
    }

    #[test]
    fn seats_are_given_once_and_only_near() {
        let xs = [0.0, 4.0, 6.0, 100.0];
        let (mut w, ids, car) = setup(Conditions::bad(0.10), 6, &xs);
        let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
        let (ida, idb) = (w.id(a), w.id(b));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[b].request_seat(car, -1, true); // A drives: taken
        w.cl[b].request_seat(car, 0, true); // free: B's
        w.run(1500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[c].request_seat(car, 0, true); // B holds it: taken
        w.cl[d].request_seat(car, 1, true); // 99 m away: too far
        w.cl[c].request_seat(999, 0, true); // no such vehicle
        w.run(1500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.cl[b].refused_seats, vec![(car, -1, ida, blob::SEAT_TAKEN)]);
        assert_eq!(w.cl[c].refused_seats, vec![(car, 0, idb, blob::SEAT_TAKEN), (999, 0, 0, blob::SEAT_NO_VEHICLE)]);
        assert_eq!(w.cl[d].refused_seats, vec![(car, 1, 0, blob::SEAT_TOO_FAR)]);
        assert_eq!(w.core.seat_holder(car, 0), Some(idb));
        assert_eq!(w.cl[a].seats.get(&(car, 0)), Some(&idb), "the owner sees who sits in its car");
        assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)), "a passenger takes nothing");
        // B never sits there (no VEHICLE node): after 10 s the seat is free again.
        w.run(10_000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, 0), None);
        assert_eq!(w.cl[a].seats.get(&(car, 0)), None);
    }

    #[test]
    fn a_jack_takes_the_seat_and_tells_the_one_pulled_out() {
        let xs = [0.0, 4.0, 100.0];
        let (mut w, ids, car) = setup(Conditions::bad(0.10), 8, &xs);
        let (a, b, d) = (ids[0], ids[1], ids[2]);
        let (ida, idb) = (w.id(a), w.id(b));
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.core.seat_holder(car, -1), Some(ida), "A sits at the wheel");
        w.cl[d].request_seat_jack(car, -1); // 100 m away: too far
        w.cl[b].request_seat_jack(car, -1); // B pulls A out
        // A's game names the wheel a while longer (its ped is still getting out): it does not take it back.
        w.run(2000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.cl[d].refused_seats, vec![(car, -1, 0, blob::SEAT_TOO_FAR)]);
        assert_eq!(w.cl[a].jacked, vec![(car, -1, idb)], "A is told who took its seat");
        assert!(w.cl[b].refused_seats.is_empty());
        assert_eq!(w.core.seat_holder(car, -1), Some(idb));
        assert_eq!(w.core.vehicle_owner(car).map(|o| o.0), Some(idb), "the new driver drives it");
        assert!(w.cl[b].driving.contains_key(&car));
        // A is out (no vehicle) and B sits there: B keeps it.
        w.cl[a].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, -1));
        w.run(8000, |w| tick(w, &ids, &xs, car, 4.0, &[]));
        assert_eq!(w.core.seat_holder(car, -1), Some(idb));
        assert_eq!(w.cl[a].seats.get(&(car, -1)), Some(&idb), "A sees B at the wheel");
    }

    #[test]
    fn with_jacking_off_a_jack_is_refused_as_taken() {
        let xs = [0.0, 4.0];
        let (mut w, ids, car) = setup(Conditions::PERFECT, 9, &xs);
        w.core.cfg.jacking = false;
        let (a, b) = (ids[0], ids[1]);
        let ida = w.id(a);
        w.run(1000, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        w.cl[b].request_seat_jack(car, -1);
        w.cl[b].request_seat_jack(car, 0); // a free seat is simply given
        w.run(1500, |w| tick(w, &ids, &xs, car, 1.0, &[]));
        assert_eq!(w.cl[b].refused_seats, vec![(car, -1, ida, blob::SEAT_TAKEN)]);
        assert!(w.cl[a].jacked.is_empty());
        assert_eq!(w.core.seat_holder(car, -1), Some(ida));
        assert_eq!(w.core.seat_holder(car, 0), Some(w.id(b)));
    }

    #[test]
    fn an_older_client_keeps_its_car_and_is_sent_none_of_this() {
        let mut w = World::new(Conditions::PERFECT, 7);
        let (a, b) = (w.add("Old"), w.add("New"));
        w.cl[b].hello_vehicles();
        w.cl[a].claim(1, ENTITY_VEHICLE);
        w.run(1500, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(3.0));
        });
        let car = w.cl[a].mine[&1];
        let (ida, idb) = (w.id(a), w.id(b));
        // B sits at the wheel of the old client's car: it stays the old client's.
        w.cl[b].set_node(idb, NODE_VEHICLE, vehicle(car, -1));
        w.run(2000, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(3.0));
            if w.now % 50 == 0 {
                let l = w.local(a);
                w.cl[a].send_move(car, at(1.0), l);
            }
        });
        assert_eq!(w.core.vehicle_owner(car), Some((ida, 0)));
        assert!(w.cl[b].driving.is_empty());
        assert!(w.cl[a].blobs.iter().all(|(k, _)| *k < blob::KIND_HELLO_VEHICLES), "the old client got no vehicle blob");
    }
}

/// The WELCOMEs a core sent to `to` (id, the session number it repeats).
fn welcomes(core: &mut Core, to: SocketAddr) -> Vec<(u16, Option<u64>)> {
    core.take_out()
        .iter()
        .filter(|o| o.0 == to)
        .filter_map(|o| match Msg::decode(&o.1) {
            Some(Msg::Welcome { id, .. }) => Some((id, Msg::welcome_session(&o.1))),
            _ => None,
        })
        .collect()
}

/// (a) The WELCOME is lost; the game's client keeps sending PINGs (from its own thread, welcomed or not) and says
/// HELLO again with the same session number: the same session, the same id, nobody dropped.
/// (b) A HELLO of this start that comes late (a duplicate, or reordered after MOVEs and reliable items): the
/// session goes on.
#[test]
fn a_lost_welcome_or_a_late_hello_of_the_same_start_keeps_the_session() {
    let mut core = Core::new(Config::default());
    let hello = Msg::hello_with_session("Ana", "", "", 0xABCD);
    core.on_datagram(addr(1), &hello, 0);
    let first = welcomes(&mut core, addr(1));
    assert_eq!(first.len(), 1);
    let (id, echo) = first[0];
    assert_eq!(echo, Some(0xABCD), "the WELCOME repeats the session number");
    // (a) lost: PINGs, then HELLO again.
    core.on_datagram(addr(1), &Msg::Ping { t: 1 }.encode(), 500);
    core.on_datagram(addr(1), &hello, 1000);
    assert_eq!(welcomes(&mut core, addr(1)), vec![(id, Some(0xABCD))]);
    // (b) traffic of the session, then a late copy of the HELLO.
    core.on_datagram(addr(1), &Msg::Move { net: id, seq: 1, t: 1000, pose: at(1.0) }.encode(), 1100);
    let claim = Msg::Rel { seq: 1, item: vimp_proto::Item::Claim { local: 1, kind: ENTITY_VEHICLE } }.encode();
    core.on_datagram(addr(1), &claim, 1150);
    core.on_datagram(addr(1), &hello, 1200);
    assert_eq!(welcomes(&mut core, addr(1)), vec![(id, Some(0xABCD))]);
    assert_eq!(core.player_names().len(), 1);
    assert!(!core.log.iter().any(|l| l.contains("reconnecting")), "{:?}", core.log);
    // Its next reliable item is still heard (the lane goes on: seq 2).
    let claim2 = Msg::Rel { seq: 2, item: vimp_proto::Item::Claim { local: 2, kind: ENTITY_VEHICLE } }.encode();
    core.on_datagram(addr(1), &claim2, 1300);
    core.step(1300);
    let entities = core.take_out().iter().filter(|o| o.0 == addr(1)).count();
    assert!(entities > 0);
    assert_eq!(core.entity_count(), 3, "its player and both claims");
}

/// (d) An older client (no session number): a HELLO from its address is answered with the WELCOME again, as before,
/// and with no number in it.
#[test]
fn an_older_client_without_a_session_number_is_welcomed_again() {
    let mut core = Core::new(Config::default());
    let hello = Msg::Hello { version: vimp_proto::VERSION, name: "Old".into() }.encode();
    core.on_datagram(addr(1), &hello, 0);
    let w = welcomes(&mut core, addr(1));
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].1, None);
    core.on_datagram(addr(1), &Msg::Ping { t: 1 }.encode(), 100);
    core.on_datagram(addr(1), &hello, 200);
    assert_eq!(welcomes(&mut core, addr(1)), vec![(w[0].0, None)]);
    assert!(!core.log.iter().any(|l| l.contains("reconnecting")));
    // A HELLO with a key and the old layout still gives the key (a 0.2.x server reads the same bytes).
    let keyed = Msg::hello_with_session("Ana", "0123456789abcdef0123", "pw", 7);
    assert_eq!(Msg::hello_key(&keyed).as_deref(), Some("0123456789abcdef0123"));
    assert_eq!(Msg::hello_password(&keyed).as_deref(), Some("pw"));
    assert_eq!(Msg::hello_session(&keyed), Some(7));
    assert_eq!(Msg::hello_session(&Msg::hello_with_password("Ana", "", "pw")), None);
}

/// (a), (b) and (c) over a bad network (loss, delay, duplicates, reordering): clients that never start over are
/// never dropped as "reconnecting", whatever copies of their HELLO arrive late.
#[test]
fn repeated_hellos_over_a_bad_network_drop_no_one() {
    for (seed, loss) in [(41, 0.0), (42, 0.10), (43, 0.30)] {
        let mut w = World::new(Conditions::bad(loss), seed);
        let a = w.add("Ana");
        let b = w.add("Bea");
        let (ida, idb) = (w.id(a), w.id(b));
        w.cl[a].claim(1, ENTITY_VEHICLE);
        w.run(10_000, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(3.0));
        });
        assert!(!w.core.log.iter().any(|l| l.contains("reconnecting")), "seed {seed}: {:?}", w.core.log);
        assert_eq!((w.id(a), w.id(b)), (ida, idb));
        assert!(w.cl[a].mine.contains_key(&1), "seed {seed}");
    }
}

/// (e) A WELCOME of an earlier start that arrives late at the client that started over is not taken: the client
/// waits for its own (an id that is not its session's would leave it invisible).
#[test]
fn a_late_welcome_of_an_earlier_start_is_not_taken() {
    for (seed, loss) in [(51, 0.0), (52, 0.10)] {
        let mut w = World::new(Conditions::bad(loss), seed);
        let a = w.add("Ana");
        let b = w.add("Bea");
        let ida = w.id(a);
        let old_session = w.cl[a].session;
        w.run(1000, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(3.0));
        });
        w.cl[a] = Client::new("Ana");
        assert_ne!(w.cl[a].session, old_session);
        // The old start's WELCOME, late, before anything else.
        let late = Msg::welcome_with_session(ida, 20, 5, old_session);
        let l = w.local(a);
        w.cl[a].on_datagram(&late, l);
        assert_eq!(w.cl[a].id, None, "seed {seed}: not ours");
        for _ in 0..3000 {
            if w.cl[a].id.is_some() {
                break;
            }
            w.frame();
        }
        let ida2 = w.id(a);
        assert_ne!(ida2, ida, "seed {seed}");
        w.run(2000, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(3.0));
        });
        assert!(w.cl[b].remotes.contains_key(&ida2), "seed {seed}: Bea sees Ana's new session");
        assert!(w.cl[a].remotes.contains_key(&w.id(b)), "seed {seed}: Ana sees Bea");
    }
}

/// A HELLO of an earlier start that arrives late, after the client started over: the new session goes on (no
/// WELCOME, no drop). Core level (exact), and over the network with 0 % and 10 % loss.
#[test]
fn a_late_hello_of_an_earlier_start_is_ignored() {
    let mut core = Core::new(Config::default());
    let old = Msg::hello_with_session("Ana", "", "", 1);
    core.on_datagram(addr(1), &old, 0);
    let first = welcomes(&mut core, addr(1))[0].0;
    core.on_datagram(addr(1), &Msg::hello_with_session("Ana", "", "", 2), 1000);
    let second = welcomes(&mut core, addr(1))[0].0;
    assert_ne!(first, second);
    core.on_datagram(addr(1), &old, 1100);
    assert!(welcomes(&mut core, addr(1)).is_empty(), "no WELCOME for it");
    assert_eq!(core.player_names().len(), 1);
    assert_eq!(core.log.iter().filter(|l| l.contains("reconnecting")).count(), 1, "{:?}", core.log);
    // Two more starts: the first number is still remembered (up to REPLACED_KEPT).
    core.on_datagram(addr(1), &Msg::hello_with_session("Ana", "", "", 3), 2000);
    core.on_datagram(addr(1), &Msg::hello_with_session("Ana", "", "", 4), 3000);
    let last = welcomes(&mut core, addr(1)).last().unwrap().0;
    for n in [1u64, 2, 3] {
        core.on_datagram(addr(1), &Msg::hello_with_session("Ana", "", "", n), 3100);
    }
    assert!(welcomes(&mut core, addr(1)).is_empty());
    assert_eq!(core.log.iter().filter(|l| l.contains("reconnecting")).count(), 3);
    let _ = last;

    for (seed, loss) in [(61, 0.0), (62, 0.10)] {
        let mut w = World::new(Conditions::bad(loss), seed);
        let a = w.add("Ana");
        let b = w.add("Bea");
        let old_session = w.cl[a].session;
        let ida = w.id(a);
        w.run(1000, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(3.0));
        });
        w.cl[a] = Client::new("Ana");
        for _ in 0..3000 {
            if w.cl[a].id.is_some() {
                break;
            }
            w.frame();
        }
        let ida2 = w.id(a);
        assert_ne!(ida2, ida);
        w.cl[a].claim(1, ENTITY_VEHICLE);
        // The old start's HELLO, late, three times over the next second.
        let late = Msg::hello_with_session("Ana", "", "", old_session);
        w.run(1500, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(3.0));
            if w.now % 500 == 0 {
                let now = w.now;
                w.core.on_datagram(addr(a + 1), &late, now);
            }
        });
        assert_eq!(w.id(a), ida2, "seed {seed}");
        assert_eq!(w.core.log.iter().filter(|l| l.contains("reconnecting")).count(), 1, "seed {seed}: {:?}", w.core.log);
        assert!(w.core.log.iter().any(|l| l.contains("late HELLO of an earlier start")), "seed {seed}");
        assert!(w.cl[a].mine.contains_key(&1), "seed {seed}: the new session is heard");
        assert!(w.cl[b].remotes.contains_key(&ida2), "seed {seed}");
    }
}

/// (c)
/// VI:MP in the game starts over from the same socket (the client after 8 s with nothing from the server, while
/// the server still holds its session): its reliable lanes start again at 1. Its reliable items must get through.
#[test]
fn a_client_that_starts_over_from_the_same_address_is_heard_again() {
    for (seed, loss) in [(21, 0.0), (22, 0.10)] {
        let mut w = World::new(Conditions::bad(loss), seed);
        let a = w.add("Ana");
        let b = w.add("Bea");
        let ida = w.id(a);
        w.cl[a].claim(1, ENTITY_VEHICLE);
        w.run(1500, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(3.0));
        });
        assert!(w.cl[a].mine.contains_key(&1), "seed {seed}");
        w.cl[a] = Client::new("Ana");
        for _ in 0..3000 {
            if w.cl[a].id.is_some() {
                break;
            }
            w.frame();
        }
        let ida2 = w.id(a);
        w.cl[a].claim(2, ENTITY_VEHICLE);
        w.run(2000, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(3.0));
        });
        assert!(w.cl[a].mine.contains_key(&2), "seed {seed}: the server never heard the new claim: {:?}", w.core.log);
        assert_eq!(w.cl[a].unacked(), 0, "seed {seed}");
        assert!(w.cl[a].remotes.contains_key(&w.id(b)), "seed {seed}: it is told of the others again");
        assert_ne!(ida2, ida, "seed {seed}: a new session");
        assert!(w.cl[b].remotes.contains_key(&ida2), "seed {seed}");
        assert!(w.core.log.iter().any(|l| l.contains(&format!("(id {ida}): reconnecting"))), "seed {seed}");
    }
}

#[test]
fn coming_back_from_a_new_address_drops_the_old_session_at_once() {
    use vimp_server::{ScriptIn, RECONNECTED};
    let mut core = Core::new(Config { max: 2, ..Config::default() });
    let welcome = |core: &mut Core| match core.take_out().iter().find_map(|o| Msg::decode(&o.1)) {
        Some(Msg::Welcome { id, .. }) => id,
        m => panic!("{m:?}"),
    };
    let key = "0123456789abcdef0123";
    core.on_datagram(addr(1), &Msg::hello_with_key("Ana", key), 0);
    let first = welcome(&mut core);
    // Same install, other name (a second game on the same PC): both stay.
    core.on_datagram(addr(2), &Msg::hello_with_key("Bea", key), 10);
    welcome(&mut core);
    assert_eq!(core.player_names().len(), 2);
    // Ana's game crashed and comes back from a new port. The server is full, but her old session
    // is hers: it goes, and she is let in, well before TIMEOUT_MS.
    core.take_script_in();
    core.on_datagram(addr(3), &Msg::hello_with_key("ana", key), 1_000);
    let second = welcome(&mut core);
    assert_ne!(first, second);
    let mut names: Vec<String> = core.player_names().iter().map(|n| n.split('#').next().unwrap().to_string()).collect();
    names.sort();
    assert_eq!(names, vec!["Bea".to_string(), "ana".to_string()]);
    let ins = core.take_script_in();
    assert!(ins.contains(&ScriptIn::Dropped { id: first, reason: RECONNECTED.into() }), "{ins:?}");
    assert!(core.log.iter().any(|l| l.contains("reconnecting")));
    // No key: nothing to match, nobody is dropped (and the server is full).
    let plain = Msg::Hello { version: vimp_proto::VERSION, name: "Bea".into() }.encode();
    core.on_datagram(addr(4), &plain, 2_000);
    assert!(matches!(core.take_out().iter().find_map(|o| Msg::decode(&o.1)), Some(Msg::Refuse { .. })));
    assert_eq!(core.player_names().len(), 2);
}

/// Latent events both ways, over a lossy network: whole, at their rate, and without holding back the
/// ordinary events sent after them. A client that does not put pieces together gets them at once.
#[test]
fn latent_events_arrive_whole_at_their_rate_and_do_not_hold_back_the_others() {
    use vimp_proto::blob;
    use vimp_server::ScriptIn;
    let mut w = World::new(Conditions::bad(0.10), 31);
    let a = w.add("Ana");
    let old = w.add("Viejo");
    w.cl[a].hello_latent();
    w.cl[a].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
    w.cl[old].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
    w.run(2_000, |_| {});
    assert!(w.cl[a].latent, "the server said it puts latent events together");
    w.core.take_script_in();
    w.cl[a].blobs.clear();
    w.cl[old].blobs.clear();
    let big: Vec<u8> = (0..60_000u32).map(|i| (i % 253) as u8).collect();
    let whole = (blob::KIND_EVENT, blob::event("big", &big));
    let quick = (blob::KIND_EVENT, blob::event("quick", &[0x90]));
    let start = w.now;
    w.core.trigger_client_latent(-1, "big", &big, 20_000);
    w.core.trigger_client(-1, "quick", &[0x90]);
    w.run(1_000, |_| {});
    assert_eq!(w.cl[a].blobs, vec![quick.clone()], "the later event does not wait for the latent one");
    let mut done = 0;
    for _ in 0..2_000 {
        w.run(10, |_| {});
        if done == 0 && w.cl[a].blobs.len() == 2 {
            done = w.now - start;
        }
    }
    assert_eq!(w.cl[a].blobs, vec![quick.clone(), whole.clone()]);
    assert!((2_900..6_000).contains(&done), "60 000 bytes at 20 000/s took {done} ms");
    assert_eq!(w.cl[old].blobs, vec![whole, quick], "an older client gets both as ordinary events, in order");

    // And from the client: one ScriptIn::Event, once it is whole.
    let (ida, up) = (w.id(a), big[..40_000].to_vec());
    assert!(w.cl[a].latent_event("up", &up, 20_000));
    w.run(1_000, |_| {});
    assert!(w.core.take_script_in().is_empty(), "40 000 bytes at 20 000/s are not in after a second");
    w.run(6_000, |_| {});
    assert_eq!(w.core.take_script_in(), vec![ScriptIn::Event { from: ida, name: "up".into(), args: up }]);
}

/// A banned player does not get in and is told why and until when; one whose ban is over does. A kick
/// puts a player out with the reason on its screen, and a chat line "/ban" is a command, not chat.
#[test]
fn bans_keep_players_out_until_they_end_and_kicks_say_why() {
    use vimp_server::{admin, ScriptIn};
    let words = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
    let mut w = World::new(Conditions::bad(0.10), 41);
    // 2026-12-11 12:00 UTC.
    w.core.set_unix_time(1_796_990_400);
    let ana = w.add_keyed("Ana", "aaaaaaaaaaaaaaaa0001");
    let eva = w.add_keyed("Eva", "eeeeeeeeeeeeeeee0002");
    let ida = w.id(ana);

    // Ten minutes for Ana.
    let said = admin::run(&mut w.core, &words(&format!("ban {ida} 10 rude words")), "console");
    assert!(said[0].starts_with("banned Ana until 2026-12-11 12:10 UTC (#1)"), "{said:?}");
    w.run(2_000, |_| {});
    let why = w.cl[ana].refused.clone().expect("told");
    assert_eq!(why, "Banned (until 2026-12-11 12:10 UTC): rude words");
    assert_eq!(w.core.player_names().len(), 1, "only Eva is left");
    // The same install again: refused at HELLO. This computer's own address was not banned.
    let again = w.cl.len();
    let mut c = Client::new("Ana");
    c.key = Some("aaaaaaaaaaaaaaaa0001".into());
    w.cl.push(c);
    w.skew.push(5);
    w.dead.push(false);
    w.run(3_000, |_| {});
    assert!(w.cl[again].id.is_none());
    assert!(w.cl[again].refused.as_deref().is_some_and(|r| r.contains("rude words")), "{:?}", w.cl[again].refused);
    let l = admin::run(&mut w.core, &words("banlist"), "console");
    assert!(l[0].contains("#1 Ana [license:"), "{l:?}");

    // Eleven minutes later the ban is over.
    w.core.set_unix_time(1_796_990_400 + 11 * 60);
    let later = w.add_keyed("Ana", "aaaaaaaaaaaaaaaa0001");
    assert!(w.cl[later].id.is_some());
    assert_eq!(admin::run(&mut w.core, &words("banlist"), "console"), vec!["no bans"]);

    // A kick: out with the reason, but free to come back.
    let ide = w.id(eva);
    assert_eq!(admin::run(&mut w.core, &words(&format!("kick {ide} go away")), "console"), vec![format!("kicked Eva (id {ide})")]);
    w.run(2_000, |_| {});
    assert_eq!(w.cl[eva].refused.as_deref(), Some("Kicked: go away"));
    assert_eq!(w.core.player_names().len(), 1);
    assert!(w.add_keyed("Eva", "eeeeeeeeeeeeeeee0002") > 0);

    // By identifier, with nobody on it, then lifted.
    let said = admin::run(&mut w.core, &words("ban ip:127.0.0.9 0"), "console");
    assert!(said[0].starts_with("banned ip:127.0.0.9 permanently"), "{said:?}");
    assert_eq!(admin::run(&mut w.core, &words("unban ip:127.0.0.9"), "console"), vec!["lifted 1 ban(s)"]);
    assert_eq!(admin::run(&mut w.core, &words("kick 999"), "console"), vec!["no player 999"]);

    // "/kick 1" typed in the chat is a command for the scripts' access lists to judge; the others
    // do not see it.
    let bo = w.add("Bo");
    let cy = w.add("Cy");
    for i in [bo, cy] {
        w.cl[i].send_blob(vimp_proto::blob::KIND_HELLO_CHAT, &[]);
    }
    w.run(2_000, |_| {});
    w.core.take_script_in();
    w.cl[cy].blobs.clear();
    w.cl[bo].send_blob(vimp_proto::blob::KIND_CHAT, b"/kick 1 bye");
    w.run(2_000, |_| {});
    let from = w.id(bo);
    assert_eq!(w.core.take_script_in(), vec![ScriptIn::Command { from, line: "/kick 1 bye".into() }]);
    assert!(w.cl[cy].blobs.is_empty(), "not a chat line");
}

/// A client that sends events too fast has them thrown away, and one far past the limit is put out
/// with FiveM's message; the others are not touched.
#[test]
fn a_flood_of_events_is_thrown_away_and_then_the_client_is_put_out() {
    use vimp_proto::blob;
    use vimp_server::ScriptIn;
    let mut w = World::new(Conditions::PERFECT, 7);
    let a = w.add("Ana");
    let b = w.add("Bo");
    w.run(1_000, |_| {});
    w.core.take_script_in();
    let events = |ins: Vec<ScriptIn>| ins.into_iter().filter(|i| matches!(i, ScriptIn::Event { .. })).count();
    for _ in 0..300 {
        w.cl[a].send_blob(blob::KIND_EVENT, &blob::event("spam", &[0x90]));
    }
    w.cl[b].send_blob(blob::KIND_EVENT, &blob::event("fine", &[0x90]));
    w.run(400, |_| {});
    let got = events(w.core.take_script_in());
    assert!((200..=230).contains(&got), "a burst of 200 and what it filled meanwhile, and Bo's: {got}");
    assert!(w.cl[a].refused.is_none());
    for _ in 0..600 {
        w.cl[a].send_blob(blob::KIND_EVENT, &blob::event("spam", &[0x90]));
    }
    w.run(3_000, |_| {});
    assert_eq!(w.cl[a].refused.as_deref(), Some("Reliable network event overflow."));
    assert!(w.cl[b].refused.is_none());
    assert_eq!(w.core.player_names().len(), 1);

    // One event too big for the byte limit puts its sender out by itself.
    w.cl[b].send_blob(blob::KIND_EVENT, &blob::event("huge", &vec![0x90; 400 * 1024]));
    w.run(20_000, |_| {});
    assert_eq!(w.cl[b].refused.as_deref(), Some("Reliable network event size overflow: huge"));
}

/// What main.rs does between the core and the scripts, as far as joining goes.
fn pump(w: &mut World, rt: &mut vimp_server::script::Runtime, log: &mut Vec<String>) {
    use vimp_server::script::Out;
    use vimp_server::ScriptIn;
    rt.tick();
    for i in w.core.take_script_in() {
        match i {
            ScriptIn::Connecting { id, name, endpoint, license, .. } => rt.player_connecting(id, &name, &endpoint, license.as_deref()),
            ScriptIn::ConnectingGone { id } => rt.connecting_gone(id),
            ScriptIn::Joined { id, name, old } => rt.player_joined_from(old, id, &name, "127.0.0.1:1", None),
            ScriptIn::Dropped { id, reason } => rt.player_dropped(id, &reason),
            ScriptIn::WeaponDamage { from, target, damage, weapon } => {
                if rt.weapon_damage_event(from, target, damage, weapon) {
                    w.core.hurt_canceled();
                } else {
                    w.core.deliver_hurt(from, target, damage, weapon);
                }
            }
            _ => {}
        }
    }
    for o in rt.take_out() {
        match o {
            Out::Connect { id, verdict } => w.core.connecting(id, verdict),
            Out::Print(s) => log.push(s),
            _ => {}
        }
    }
}

#[test]
fn adaptive_card_fallback_is_plain_connecting_text_not_a_submission() {
    use vimp_server::{resources::Resource, script::Runtime};
    let dir = std::env::temp_dir().join(format!("vimp-sim-card-fallback-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fxmanifest.lua"), "fx_version 'cerulean'\nserver_script 'server.lua'").unwrap();
    std::fs::write(dir.join("server.lua"), r#"
        AddEventHandler('playerConnecting', function(name, _, deferrals)
            deferrals.defer()
            Wait(0)
            local card = {
                type = 'AdaptiveCard', version = '1.5',
                body = { { type = 'TextBlock', text = 'Interactive form' } },
                actions = { { type = 'Action.Submit', data = { accepted = true } } },
            }
            if name == 'Table' then
                card.fallbackText = '<b>Open the portal to accept the rules.</b>'
            elseif name == 'Json' then
                card.fallbackText = 'Este formulario requiere otra versión.'
                card = json.encode(card)
            elseif name == 'Blank' then
                card.fallbackText = '   '
            elseif name == 'Long' then
                card.fallbackText = ('é'):rep(300)
            end
            deferrals.presentCard(card, function()
                SetConvar('card_callback_ran', '1')
                deferrals.done()
            end)
        end)
    "#).unwrap();
    let mut rt = Runtime::new(Default::default());
    rt.start(&Resource::load("card", &dir).unwrap()).unwrap();
    let mut w = World::new(Conditions::PERFECT, 56);
    w.core.ask_before_joining(true);
    for name in ["Table", "Json", "Blank", "Long"] {
        w.cl.push(Client::new(name));
        w.skew.push(1_000_000 * w.cl.len() as u64 + 37);
        w.dead.push(false);
    }
    let mut log = Vec::new();
    w.run(500, |w| pump(w, &mut rt, &mut log));
    let text = |i: usize| w.cl[i].connecting.as_deref().unwrap_or("");
    assert_eq!(text(0), "card: <b>Open the portal to accept the rules.</b>");
    assert_eq!(text(1), "card: Este formulario requiere otra versión.");
    assert_eq!(text(2), "card: Interactive form");
    assert_eq!(text(3), format!("card: {}", "é".repeat(253)));
    assert!(w.cl.iter().all(|c| c.id.is_none() && c.refused.is_none()));
    assert_eq!(rt.convar("card_callback_ran"), None);
    let _ = std::fs::remove_dir_all(dir);
}

/// playerConnecting with deferrals: an allow list lets one in and not another, the screen shows what
/// it says meanwhile, a canceled event gives the kick reason, and one nobody decides about times out.
#[test]
fn deferrals_keep_players_waiting_until_the_scripts_decide() {
    use vimp_server::resources::Resource;
    use vimp_server::script::Runtime;
    let dir = std::env::temp_dir().join(format!("vimp-sim-defer-{}", std::process::id())).join("allow");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fxmanifest.lua"), "fx_version 'cerulean'\nserver_script 'server.lua'\n").unwrap();
    std::fs::write(
        dir.join("server.lua"),
        r#"
        AddEventHandler('playerConnecting', function(name, setKickReason, deferrals)
            local src = source
            if name == 'Rude' then setKickReason('rude name') CancelEvent() return end
            deferrals.defer()
            Wait(0)
            deferrals.update('Hello ' .. GetPlayerName(src) .. ', ' .. GetPlayerIdentifiers(src)[1] .. ', ' .. #GetPlayers() .. ' in')
            Wait(60)
            if name == 'Slow' or name == 'Held' or name == 'Banned' then return end
            if name == 'Eve' then deferrals.done('You are not on the list.') return end
            if name == 'Carla' then deferrals.presentCard({ type = 'AdaptiveCard', body = { { type = 'TextBlock', text = 'Rules' } } }) Wait(60) end
            deferrals.done()
        end)
        AddEventHandler('playerJoining', function(old)
            print(('joined %s from %s %s'):format(GetPlayerName(source), tostring(tonumber(old) >= 65000), GetPlayerName(old) == nil))
        end)
        "#,
    )
    .unwrap();
    let mut w = World::new(Conditions::PERFECT, 11);
    w.core.ask_before_joining(true);
    w.core.deferral_timeout_ms = 3_000;
    let mut rt = Runtime::new(Default::default());
    rt.start(&Resource::load("allow", &dir).unwrap()).unwrap();
    let mut log = Vec::new();
    let run = |w: &mut World, rt: &mut Runtime, log: &mut Vec<String>, ms: u64| {
        for _ in 0..ms / 10 {
            // The scripts' Wait is by the real clock.
            std::thread::sleep(std::time::Duration::from_millis(1));
            w.frame();
            pump(w, rt, log);
        }
    };
    let knock = |w: &mut World, name: &str| {
        w.cl.push(Client::new(name));
        w.skew.push(1_000_000 * w.cl.len() as u64 + 37);
        w.dead.push(false);
        w.cl.len() - 1
    };

    let (ana, eve, rude, slow) = (knock(&mut w, "Ana"), knock(&mut w, "Eve"), knock(&mut w, "Rude"), knock(&mut w, "Slow"));
    // Look as soon as Ana's screen shows the text, inside the script's Wait(60): that Wait is by the real clock, and on
    // a slow machine (a CI runner) 20 frames of `run` can take longer than it.
    for _ in 0..20 {
        run(&mut w, &mut rt, &mut log, 10);
        if w.cl[ana].connecting.as_deref().is_some_and(|t| t.contains("Hello")) && w.cl[rude].refused.is_some() {
            break;
        }
    }
    assert_eq!(w.cl[ana].connecting.as_deref(), Some("allow: Hello Ana, vimp:Ana, 0 in"));
    assert!(w.cl[ana].id.is_none() && w.cl[ana].refused.is_none());
    assert_eq!(w.cl[rude].refused.as_deref(), Some("rude name"));
    assert!(w.core.player_names().is_empty());

    run(&mut w, &mut rt, &mut log, 800);
    assert!(w.cl[ana].id.is_some(), "allowed: welcomed");
    assert_eq!(w.cl[eve].refused.as_deref(), Some("You are not on the list."));
    assert!(w.cl[slow].id.is_none() && w.cl[slow].refused.is_none());
    assert!(log.iter().any(|l| l.ends_with("joined Ana from true true")), "{log:?}");

    run(&mut w, &mut rt, &mut log, 3_000);
    assert_eq!(w.cl[slow].refused.as_deref(), Some("connection timed out"));

    // A card shows its text; a ban made meanwhile, and a resource stopped meanwhile, keep out.
    let (carla, banned, held) = (knock(&mut w, "Carla"), knock(&mut w, "Banned"), knock(&mut w, "Held"));
    run(&mut w, &mut rt, &mut log, 700);
    assert_eq!(w.cl[carla].connecting.as_deref(), Some("allow: Rules"));
    assert!(log.iter().any(|l| l.contains("presentCard")), "{log:?}");
    w.core.ban_identifier("vimp:Banned", Some(5), "griefing", "console").unwrap().1.unwrap();
    run(&mut w, &mut rt, &mut log, 600);
    assert!(w.cl[carla].id.is_some());
    assert!(w.cl[banned].refused.as_deref().is_some_and(|r| r.ends_with("griefing")), "{:?}", w.cl[banned].refused);
    assert!(rt.stop("allow"));
    run(&mut w, &mut rt, &mut log, 200);
    assert_eq!(w.cl[held].refused.as_deref(), Some("allow stopped while you were connecting: try again"));
    assert_eq!(w.core.connecting_count(), 0);

    // With no one handling playerConnecting a player joins at once.
    let dan = knock(&mut w, "Dan");
    run(&mut w, &mut rt, &mut log, 200);
    assert!(w.cl[dan].id.is_some());
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

// ---- PvP: HIT from the shooter, HURT to the victim (server/src/combat.rs, server/src/pvp.rs) --------------------

mod pvp {
    use super::*;
    use vimp_proto::blob;

    const PISTOL: u64 = 0x1B06_D571;

    /// The HURTs client `i` was sent: (attacker, damage, weapon).
    fn hurts(c: &Client) -> Vec<(u16, u16, u64)> {
        c.blobs.iter().filter(|(k, _)| *k == blob::KIND_HURT).filter_map(|(_, b)| blob::read_hurt(b)).collect()
    }

    fn rule(c: &Client) -> Option<u8> {
        c.blobs.iter().find(|(k, _)| *k == blob::KIND_HELLO_COMBAT).and_then(|(_, b)| b.first().copied())
    }

    fn chat(c: &Client) -> Vec<String> {
        c.blobs.iter().filter(|(k, _)| *k == blob::KIND_CHAT).filter_map(|(_, b)| blob::read_chat(b)).map(|l| l.2).collect()
    }

    /// Two players who take hits and show chat, near each other.
    fn two(cfg: Config, loss: f64, seed: u64) -> (World, usize, usize) {
        let mut w = World::with(cfg, Conditions::bad(loss), seed);
        let a = w.add_keyed("Ana", "ana-key");
        let b = w.add_keyed("Beto", "beto-key");
        for i in [a, b] {
            w.cl[i].send_blob(blob::KIND_HELLO_COMBAT, &[]);
            w.cl[i].send_blob(blob::KIND_HELLO_CHAT, &[]);
        }
        w.run(2_000, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(5.0));
        });
        (w, a, b)
    }

    fn near(w: &mut World, a: usize, b: usize, ms: u64) {
        w.run(ms, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(5.0));
        });
    }

    /// A's hits on B reach B once each, in order, over 30 % loss; damage above the cap is cut; hits on oneself, on
    /// a player who does not take hits, and from a client that never said it reports them go nowhere.
    #[test]
    fn a_hit_reaches_its_victim_and_only_it() {
        for seed in 1..=3 {
            let (mut w, a, b) = two(Config::default(), 0.30, seed);
            let old = w.add("Viejo");
            let (ida, idb, idold) = (w.id(a), w.id(b), w.id(old));
            assert_eq!(rule(&w.cl[a]), Some(blob::PVP_ON), "seed {seed}: the rule is told");
            w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 34, PISTOL));
            w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 900, PISTOL));
            w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(ida, 10, PISTOL));
            w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idold, 10, PISTOL));
            w.cl[old].send_blob(blob::KIND_HIT, &blob::hit(idb, 10, 0));
            near(&mut w, a, b, 4_000);
            assert_eq!(hurts(&w.cl[b]), vec![(ida, 34, PISTOL), (ida, 250, PISTOL)], "seed {seed}");
            assert!(hurts(&w.cl[a]).is_empty());
            assert!(w.cl[old].blobs.is_empty(), "an older client is sent none of this");
            assert_eq!(w.core.combat.hits_delivered, 2);
            assert_eq!(w.core.combat.damage_capped, 1);
            assert_eq!(w.core.combat.hits_dropped, 2, "self and the player who takes no hits");
        }
    }

    /// A death is told to the scripts (playerDied; the chat resource makes the chat line): by whoever hurt the
    /// victim last (within 10 s), with weapon 0 when a car did it, or by nobody; once per death.
    #[test]
    fn a_death_is_told_with_its_killer() {
        use vimp_server::ScriptIn;
        let deaths = |w: &mut World| -> Vec<(u16, Option<u16>, u64)> {
            w.core
                .take_script_in()
                .into_iter()
                .filter_map(|i| match i {
                    ScriptIn::Life { id, dead: true, killer, weapon } => Some((id, killer, weapon)),
                    _ => None,
                })
                .collect()
        };
        for seed in 1..=2 {
            let (mut w, a, b) = two(Config::default(), 0.20, seed);
            let (ida, idb) = (w.id(a), w.id(b));
            // Ana shoots Beto, then Beto dies (his HEALTH node says so twice: told once).
            w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 120, PISTOL));
            near(&mut w, a, b, 2_000);
            w.cl[b].set_node(idb, NODE_HEALTH, health(0, true));
            near(&mut w, a, b, 1_000);
            w.cl[b].set_node(idb, NODE_HEALTH, health(0, true));
            near(&mut w, a, b, 2_000);
            let death = |w: &World, id: u16| w.core.entity_view(id).unwrap().death;
            assert_eq!((death(&w, idb), death(&w, ida)), (Some((ida, PISTOL as u64)), None));
            // He comes back; then dies with no one's hit (a fall).
            w.cl[b].set_node(idb, NODE_HEALTH, health(200, false));
            near(&mut w, a, b, 1_000);
            assert_eq!(death(&w, idb), None);
            w.cl[b].set_node(idb, NODE_HEALTH, health(0, true));
            near(&mut w, a, b, 2_000);
            // Beto runs Ana over.
            w.cl[b].set_node(idb, NODE_HEALTH, health(200, false));
            w.cl[b].send_blob(blob::KIND_HIT, &blob::hit(ida, 200, 0));
            near(&mut w, a, b, 2_000);
            w.cl[a].set_node(ida, NODE_HEALTH, health(0, true));
            near(&mut w, a, b, 3_000);
            assert_eq!(death(&w, ida), Some((idb, 0)));
            let want = vec![(idb, Some(ida), PISTOL as u64), (idb, None, 0), (ida, Some(idb), 0)];
            assert_eq!(deaths(&mut w), want, "seed {seed}");
            // The line is the chat resource's: the server itself says nothing.
            assert!(!chat(&w.cl[a]).iter().any(|l| l.contains("killed") || l.contains("died")), "{:?}", chat(&w.cl[a]));
        }
        // A hit too long before the death is no kill.
        let (mut w, a, b) = two(Config::default(), 0.0, 3);
        let idb = w.id(b);
        w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 50, PISTOL));
        near(&mut w, a, b, 11_000);
        w.cl[b].set_node(idb, NODE_HEALTH, health(0, true));
        near(&mut w, a, b, 1_000);
        assert_eq!(deaths(&mut w), vec![(idb, None, 0)]);
    }

    #[test]
    fn with_vimp_pvp_off_no_hit_arrives() {
        let cfg = Config { pvp: vimp_server::pvp::Rule::Off, ..Config::default() };
        let (mut w, a, b) = two(cfg, 0.10, 4);
        let idb = w.id(b);
        assert_eq!(rule(&w.cl[a]), Some(blob::PVP_OFF));
        w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 34, PISTOL));
        { let id = w.id(b); w.core.pvp_command(id, "/pvp"); }  // what the pvp resource\'s command does
        near(&mut w, a, b, 3_000);
        assert!(hurts(&w.cl[b]).is_empty());
        assert_eq!(w.core.pvp.stats.refused_rule_off, 1);
        assert!(chat(&w.cl[b]).iter().any(|l| l == "PvP is off on this server."), "{:?}", chat(&w.cl[b]));
    }

    /// More than the burst at once: the rest is dropped; later, at the rate, they pass again.
    #[test]
    fn hits_past_the_rate_are_dropped() {
        let calm = Conditions { loss: 0.0, duplicate: 0.0, delay_ms: 20, jitter_ms: 0 };
        let mut w = World::with(Config::default(), calm, 5);
        let a = w.add("Ana");
        let b = w.add("Beto");
        for i in [a, b] {
            w.cl[i].send_blob(blob::KIND_HELLO_COMBAT, &[]);
        }
        near(&mut w, a, b, 1_000);
        let idb = w.id(b);
        for _ in 0..80 {
            w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 5, PISTOL));
        }
        near(&mut w, a, b, 300);
        let got = hurts(&w.cl[b]).len();
        assert!((30..=40).contains(&got), "the burst of 30 and a few more at 20/s: {got}");
        assert_eq!(w.core.combat.hits_dropped as usize, 80 - got);
        near(&mut w, a, b, 2_000);
        w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 5, PISTOL));
        near(&mut w, a, b, 500);
        assert_eq!(hurts(&w.cl[b]).len(), got + 1, "refilled");
    }

    /// /passive: hits on or by a passive player are refused; the others are told; /pvp takes 30 s; after hurting
    /// someone a player can't go passive. The state is kept by license: coming back keeps the lock.
    #[test]
    fn passive_mode_and_its_cooldowns() {
        let (mut w, a, b) = two(Config::default(), 0.20, 6);
        let (ida, idb) = (w.id(a), w.id(b));
        { let id = w.id(b); w.core.pvp_command(id, "/passive"); }  // what the pvp resource\'s command does
        near(&mut w, a, b, 2_000);
        assert!(chat(&w.cl[b]).iter().any(|l| l.starts_with("Passive mode on")), "{:?}", chat(&w.cl[b]));
        assert!(chat(&w.cl[a]).iter().any(|l| l == "Beto is in passive mode."), "{:?}", chat(&w.cl[a]));
        assert!(!chat(&w.cl[a]).iter().any(|l| l.contains("/passive")), "the command is not relayed as chat");
        w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 20, PISTOL));
        w.cl[b].send_blob(blob::KIND_HIT, &blob::hit(ida, 20, PISTOL));
        near(&mut w, a, b, 2_000);
        assert!(hurts(&w.cl[b]).is_empty() && hurts(&w.cl[a]).is_empty());
        assert_eq!(w.core.pvp.stats.refused_passive, 2);
        // Back to PvP: 30 s of countdown.
        { let id = w.id(b); w.core.pvp_command(id, "/pvp"); }  // what the pvp resource\'s command does
        near(&mut w, a, b, 10_000);
        w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 20, PISTOL));
        near(&mut w, a, b, 1_000);
        assert!(hurts(&w.cl[b]).is_empty(), "still counting down");
        near(&mut w, a, b, 21_000);
        w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 20, PISTOL));
        near(&mut w, a, b, 1_000);
        assert_eq!(hurts(&w.cl[b]), vec![(ida, 20, PISTOL)]);
        // Ana hurt Beto: she can't go passive now.
        { let id = w.id(a); w.core.pvp_command(id, "/passive"); }  // what the pvp resource\'s command does
        near(&mut w, a, b, 2_000);
        assert!(chat(&w.cl[a]).iter().any(|l| l.contains("passive mode unlocks in")), "{:?}", chat(&w.cl[a]));
        { let id = w.id(a); w.core.pvp_command(id, "/pvp status"); }  // what the pvp resource\'s command does
        near(&mut w, a, b, 2_000);
        assert!(chat(&w.cl[a]).iter().any(|l| l.starts_with("Server PvP rule: on. PvP is on for you. Passive mode unlocks")));
    }

    /// weaponDamageEvent: a handler that cancels keeps the hit from its victim; one that does not lets it through.
    #[test]
    fn a_canceled_weapon_damage_event_is_not_delivered() {
        use vimp_server::resources::Resource;
        use vimp_server::script::Runtime;
        let dir = std::env::temp_dir().join(format!("vimp-sim-wde-{}", std::process::id())).join("guard");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fxmanifest.lua"), "fx_version 'cerulean'\nserver_script 'server.lua'\n").unwrap();
        std::fs::write(
            dir.join("server.lua"),
            r#"
            AddEventHandler('weaponDamageEvent', function(sender, data)
                print(('damage %s -> %s %s %s'):format(source, data.hitGlobalId, data.weaponDamage, data.weaponType))
                if data.weaponDamage >= 100 then CancelEvent() end
            end)
            "#,
        )
        .unwrap();
        let res = Resource::load("guard", &dir).unwrap();
        let mut rt = Runtime::new(Default::default());
        rt.start(&res).unwrap();
        let (mut w, a, b) = two(Config::default(), 0.20, 7);
        w.core.script_damage = true;
        let (ida, idb) = (w.id(a), w.id(b));
        let mut log = Vec::new();
        w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 40, PISTOL));
        w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 120, PISTOL));
        w.cl[a].send_blob(blob::KIND_HIT, &blob::hit(idb, 60, PISTOL));
        w.run(4_000, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(5.0));
            pump(w, &mut rt, &mut log);
        });
        assert_eq!(hurts(&w.cl[b]), vec![(ida, 40, PISTOL), (ida, 60, PISTOL)], "{log:?}");
        assert_eq!(w.core.combat.hits_canceled, 1);
        assert!(log.iter().any(|l| l.contains(&format!("damage {ida} -> {idb} 120 {PISTOL}"))), "{log:?}");
    }

    /// SHOOT events past the caps (a target that is not a number, or farther than a sniper reaches) are not relayed.
    #[test]
    fn bad_shots_are_not_relayed() {
        use vimp_proto::{read_shot, shot, EVENT_SHOOT};
        let (mut w, a, b) = two(Config::default(), 0.0, 8);
        let ida = w.id(a);
        for t in [[1.0, 2.0, 3.0], [f32::NAN, 0.0, 0.0], [5000.0, 0.0, 0.0], [4.0, 5.0, 6.0]] {
            let l = w.local(a);
            w.cl[a].event(ida, EVENT_SHOOT, shot(t), l);
            near(&mut w, a, b, 100);
        }
        near(&mut w, a, b, 2_000);
        let got: Vec<[f32; 3]> =
            w.cl[b].events.iter().filter(|e| e.0 == ida && e.2 == EVENT_SHOOT).filter_map(|e| read_shot(&e.3)).collect();
        assert_eq!(got, vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
        assert_eq!(w.core.combat.shots_dropped, 2);
    }
}

/// The default hardcap resource: with sv_maxclients 1 the second player is told the server is full.
#[test]
fn hardcap_refuses_past_sv_maxclients() {
    use vimp_server::resources::Resource;
    use vimp_server::script::Runtime;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../server-data/resources/hardcap");
    let mut w = World::new(Conditions::PERFECT, 29);
    w.core.ask_before_joining(true);
    let mut rt = Runtime::new(std::collections::HashMap::from([("sv_maxclients".to_string(), ("1".to_string(), false))]));
    rt.start(&Resource::load("hardcap", &dir).unwrap()).unwrap();
    let mut log = Vec::new();
    let knock = |w: &mut World, rt: &mut Runtime, log: &mut Vec<String>, name: &str| {
        w.cl.push(Client::new(name));
        w.skew.push(1_000_000 * w.cl.len() as u64 + 37);
        w.dead.push(false);
        let i = w.cl.len() - 1;
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            w.frame();
            pump(w, rt, log);
        }
        i
    };
    let ana = knock(&mut w, &mut rt, &mut log, "Ana");
    let bo = knock(&mut w, &mut rt, &mut log, "Bo");
    assert!(w.cl[ana].id.is_some(), "{:?}", w.cl[ana].refused);
    assert!(w.cl[bo].id.is_none());
    assert_eq!(w.cl[bo].refused.as_deref(), Some("This server is full (1 players)."), "{log:?}");
}

/// The default sessionmanager resource keeps the list of who is in.
#[test]
fn sessionmanager_lists_who_is_in() {
    use vimp_server::resources::Resource;
    use vimp_server::script::{Out, Runtime};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../server-data/resources/sessionmanager");
    let mut rt = Runtime::new(Default::default());
    rt.start(&Resource::load("sessionmanager", &dir).unwrap()).unwrap();
    let said = |rt: &mut Runtime| {
        assert!(rt.command("session", 0));
        rt.tick();
        let mut lines: Vec<String> =
            rt.take_out().into_iter().filter_map(|o| if let Out::Print(s) = o { Some(s) } else { None }).collect();
        lines.sort();
        lines
    };
    rt.player_joined(1, "Ana", "127.0.0.1:1", None);
    rt.player_joined(2, "Bo", "127.0.0.1:2", None);
    assert_eq!(said(&mut rt), ["[sessionmanager] [1] Ana, 0 s", "[sessionmanager] [2] Bo, 0 s"]);
    rt.player_dropped(1, "left");
    assert_eq!(said(&mut rt), ["[sessionmanager] [2] Bo, 0 s"]);
}

/// The default chat resource says who joins, leaves and dies; the default pvp resource hands /passive to the
/// server; and the started resources decide the features the players are told (vimp_features).
#[test]
fn chat_and_pvp_resources_and_the_features_they_turn_on() {
    use vimp_server::features::Features;
    use vimp_server::manager::Manager;
    use vimp_server::resources::Resource;
    use vimp_server::script::{Out, Runtime};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../server-data/resources");
    let load = |n: &str| Resource::load(n, &root.join(n)).unwrap();
    let mut rt = Runtime::new(Default::default());
    rt.start(&load("chat")).unwrap();
    rt.start(&load("pvp")).unwrap();
    let said = |rt: &mut Runtime| -> Vec<String> {
        rt.tick();
        rt.take_out().into_iter().filter_map(|o| if let Out::Chat { target: -1, line } = o { Some(line) } else { None }).collect()
    };
    rt.player_joined(1, "Ana", "127.0.0.1:1", None);
    rt.player_joined(2, "Beto", "127.0.0.1:2", None);
    assert_eq!(said(&mut rt), ["Ana joined", "Beto joined"]);
    rt.player_life(2, true, Some(1), 0x1234);
    rt.player_life(2, true, None, 0);
    rt.player_life(1, true, Some(2), 0);
    assert_eq!(said(&mut rt), ["Ana killed Beto", "Beto died", "Beto ran over Ana"]);
    rt.player_dropped(1, "timed out");
    rt.player_dropped(2, vimp_server::RECONNECTED);
    assert_eq!(said(&mut rt), ["Ana lost connection"]);
    rt.player_joined(3, "Caro", "127.0.0.1:3", None);
    rt.take_out();
    assert!(rt.command("team 2", 3));
    rt.tick();
    assert!(rt.take_out().contains(&Out::Pvp { id: 3, line: "/team 2".into() }));

    let m = Manager::new(root.clone(), vec![load("chat"), load("pvp"), load("playerblips")]);
    assert_eq!(m.features(), Features { chat: true, playerlist: false, playernames: false, playerblips: true });
    assert_eq!(Manager::new(root.clone(), vec![load("hello")]).features(), Features::NONE);
    let all = Manager::new(root.clone(), ["chat", "playerlist", "playernames", "playerblips"].map(load).into());
    assert_eq!(all.features().convar(), "chat,playerlist,playernames,playerblips");
}

/// The default admin resource: its commands need ACE, answer in the chat, and move players by an event.
#[test]
fn admin_commands_need_the_right_and_move_players() {
    use vimp_server::resources::Resource;
    use vimp_server::script::{Out, Runtime};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../server-data/resources/admin");
    let mut rt = Runtime::new(Default::default());
    rt.start(&Resource::load("admin", &dir).unwrap()).unwrap();
    for line in ["players", "tp", "bring", "announce"] {
        assert!(rt.command(&format!("add_ace group.admin command.{line} allow"), 0));
    }
    assert!(rt.command("add_principal identifier.license:aa group.admin", 0));
    rt.player_joined(1, "Ana", "127.0.0.1:1", Some("aa"));
    rt.player_joined(2, "Bo Peep", "127.0.0.1:2", Some("bb"));
    rt.set_player_pos(1, Some([0.0, 0.0, 10.0]));
    rt.set_player_pos(2, Some([30.0, 40.0, 10.0]));
    rt.take_out();
    // What a command said to whom, and whom it moved.
    let run = |rt: &mut Runtime, line: &str, src: u16| {
        assert!(rt.command(line, src), "{line}");
        rt.tick();
        let (mut said, mut moved) = (Vec::new(), Vec::new());
        for o in rt.take_out() {
            match o {
                Out::Chat { target, line } => said.push((target, line)),
                Out::ClientEvent { target, name, .. } if name == "admin:teleport" => moved.push(target),
                _ => {}
            }
        }
        said.sort_by_key(|s| s.0);
        (said, moved)
    };
    let (said, _) = run(&mut rt, "/players", 1);
    let lines: Vec<&str> = said.iter().map(|s| s.1.as_str()).collect();
    assert_eq!(lines, ["admin: 2 player(s)", "admin: #1 Ana (you)", "admin: #2 Bo Peep, 50 m"]);
    assert_eq!(run(&mut rt, "/tp bo", 1), (vec![(1, "admin: to Bo Peep".to_string())], vec![1]));
    let (said, moved) = run(&mut rt, "/bring 2", 1);
    assert_eq!((said.len(), moved), (2, vec![2]));
    assert_eq!(run(&mut rt, "/announce hello all", 1), (vec![(-1, "ANNOUNCEMENT: hello all".to_string())], vec![]));
    assert_eq!(run(&mut rt, "/tp nobody", 1), (vec![(1, "admin: no player nobody".to_string())], vec![]));
    for line in ["/players", "/tp 1", "/bring 1", "/announce x"] {
        let name = line.split_whitespace().next().unwrap().trim_start_matches('/');
        let denied = format!("Access denied for command {name}.");
        assert_eq!(run(&mut rt, line, 2), (vec![(2, denied)], vec![]), "{line}");
    }
    // The server window sees licenses.
    assert!(rt.command("players", 0));
    rt.tick();
    let printed: Vec<Out> = rt.take_out();
    assert!(printed.contains(&Out::Print("[admin] #2 Bo Peep, license:bb".into())), "{printed:?}");
}

/// A chat line "/name ..." of a command a resource registered goes to the scripts, not to the other
/// players; any other line stays a chat line.
#[test]
fn a_resource_command_typed_in_the_chat_is_not_shown_to_the_others() {
    use vimp_proto::blob;
    use vimp_server::ScriptIn;
    let mut w = World::new(Conditions::PERFECT, 23);
    let a = w.add("Ana");
    let b = w.add("Bo");
    for i in [a, b] {
        w.cl[i].send_blob(blob::KIND_HELLO_CHAT, &[]);
    }
    w.core.set_script_commands(["players".to_string()]);
    w.run(2_000, |_| {});
    w.core.take_script_in();
    w.cl[b].blobs.clear();
    w.cl[a].send_blob(blob::KIND_CHAT, b"/Players now");
    w.run(2_000, |_| {});
    let from = w.id(a);
    assert_eq!(w.core.take_script_in(), vec![ScriptIn::Command { from, line: "/Players now".into() }]);
    assert!(w.cl[b].blobs.is_empty(), "not a chat line");

    w.cl[a].send_blob(blob::KIND_CHAT, b"/nothing");
    w.run(2_000, |_| {});
    assert!(w.core.take_script_in().is_empty());
    assert!(w.cl[b].blobs.iter().any(|(kind, _)| *kind == blob::KIND_CHAT), "an unknown word is a chat line, as before");
}

/// Weapons on the ground: one player drops, everyone who takes part sees it, the first near enough to ask gets it and
/// everyone sees it go; a player who joins late is sent what lies there; an older client is sent none of it.
#[test]
fn a_dropped_weapon_is_seen_by_all_and_taken_once_with_20_percent_loss() {
    use vimp_proto::blob;
    const PISTOL: u64 = 0x1B06_D571;
    let mut w = World::new(Conditions::bad(0.20), 31);
    let a = w.add("Ana");
    let b = w.add("Bruno");
    let c = w.add("Carla");
    let old = w.add("Viejo");
    for i in [a, b, c] {
        w.cl[i].send_blob(blob::KIND_HELLO_DROPS, &[]);
    }
    let pos = |x: f32| Pose { pos: [x, 0.0, 0.0], ..Pose::default() };
    w.run(2_000, |w| {
        w.walk(a, pos(0.0));
        w.walk(b, pos(2.0));
        w.walk(c, pos(3.0));
    });
    let dropped = |cl: &Client| -> Vec<blob::Dropped> {
        cl.blobs.iter().filter(|(k, _)| *k == blob::KIND_DROPPED).filter_map(|(_, b)| blob::read_dropped(b)).collect()
    };
    let picked = |cl: &Client| -> Vec<(u32, u16)> {
        cl.blobs.iter().filter(|(k, _)| *k == blob::KIND_PICKED).filter_map(|(_, b)| blob::read_picked(b)).collect()
    };
    for i in [a, b, c] {
        assert!(w.cl[i].blobs.iter().any(|(k, _)| *k == blob::KIND_HELLO_DROPS), "the server says it takes drops");
    }
    w.cl[a].send_blob(blob::KIND_DROP, &blob::drop(PISTOL, 60, [1.0, 0.0, 0.0]));
    // A drop far from its player is refused.
    w.cl[a].send_blob(blob::KIND_DROP, &blob::drop(PISTOL, 60, [500.0, 0.0, 0.0]));
    w.run(2_000, |w| {
        w.walk(a, pos(0.0));
        w.walk(b, pos(2.0));
        w.walk(c, pos(3.0));
    });
    let seen = dropped(&w.cl[b]);
    assert_eq!(seen.len(), 1, "{seen:?}");
    let d = seen[0];
    assert_eq!((d.by, d.weapon, d.ammo, d.pos), (w.id(a), PISTOL, 60, [1.0, 0.0, 0.0]));
    assert_eq!(dropped(&w.cl[a]), vec![d], "the dropper sees it too");
    assert_eq!(dropped(&w.cl[c]), vec![d]);
    // Both ask; whoever's PICKUP comes first gets it, and everyone is told the same taker.
    w.cl[b].send_blob(blob::KIND_PICKUP, &blob::pickup(d.id));
    w.cl[c].send_blob(blob::KIND_PICKUP, &blob::pickup(d.id));
    w.run(3_000, |w| {
        w.walk(a, pos(0.0));
        w.walk(b, pos(2.0));
        w.walk(c, pos(3.0));
    });
    let taker = picked(&w.cl[a]);
    assert_eq!(taker.len(), 1, "{taker:?}");
    assert_eq!(taker[0].0, d.id);
    assert!(taker[0].1 == w.id(b) || taker[0].1 == w.id(c));
    for i in [b, c] {
        assert!(picked(&w.cl[i]).contains(&taker[0]), "everyone hears who took it");
    }
    assert!(w.core.drops.is_empty());
    // A second drop lies there when someone joins late: they are sent it.
    w.cl[a].send_blob(blob::KIND_DROP, &blob::drop(PISTOL, 0, [0.5, 0.0, 0.0]));
    w.run(1_500, |w| w.walk(a, pos(0.0)));
    let late = w.add("Tarde");
    w.cl[late].send_blob(blob::KIND_HELLO_DROPS, &[]);
    w.run(2_000, |_| {});
    let got = dropped(&w.cl[late]);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].pos, [0.5, 0.0, 0.0]);
    // It lies 5 minutes, then everyone is told it is gone (taken by no one).
    w.run(vimp_server::drops::TTL_MS + 1_000, |_| {});
    assert!(picked(&w.cl[late]).contains(&(got[0].id, 0)));
    assert!(w.core.drops.is_empty());
    // A client that never said HELLO_DROPS gets none of these blobs.
    assert!(w.cl[old].blobs.iter().all(|(k, _)| ![blob::KIND_DROPPED, blob::KIND_PICKED, blob::KIND_HELLO_DROPS].contains(k)));
}

#[test]
fn player_scope_events_fire_when_players_enter_and_leave_range() {
    use vimp_server::ScriptIn;
    let mut core = Core::new(Config::default());
    core.on_datagram(addr(1), &Msg::Hello { version: vimp_proto::VERSION, name: "Ana".into() }.encode(), 0);
    core.on_datagram(addr(2), &Msg::Hello { version: vimp_proto::VERSION, name: "Bob".into() }.encode(), 0);
    let ids = core.player_ids();
    let ida = ids[0];
    let idb = ids[1];
    core.take_script_in();
    let here = Pose { pos: [0.0, 0.0, 0.0], ..Default::default() };
    let far = Pose { pos: [500.0, 0.0, 0.0], ..Default::default() };
    let near = Pose { pos: [5.0, 0.0, 0.0], ..Default::default() };
    core.on_datagram(addr(1), &Msg::Move { net: ida, seq: 1, t: 100, pose: here }.encode(), 100);
    core.on_datagram(addr(2), &Msg::Move { net: idb, seq: 1, t: 100, pose: far }.encode(), 100);
    for t in (0..10).map(|i| 200 + i * 50) {
        core.step(t);
    }
    core.on_datagram(addr(2), &Msg::Move { net: idb, seq: 2, t: 500, pose: far }.encode(), 500);
    for t in (0..10).map(|i| 600 + i * 50) {
        core.step(t);
    }
    core.on_datagram(addr(2), &Msg::Move { net: idb, seq: 3, t: 900, pose: near }.encode(), 900);
    for t in (0..10).map(|i| 1000 + i * 50) {
        core.step(t);
    }
    core.on_datagram(addr(2), &Msg::Move { net: idb, seq: 4, t: 1200, pose: far }.encode(), 1200);
    for t in (0..15).map(|i| 1300 + i * 50) {
        core.step(t);
    }
    let ins = core.take_script_in();
    let entered = ins
        .iter()
        .filter(|i| matches!(i, ScriptIn::PlayerScope { for_player, other, entered: true } if *for_player == ida && *other == idb))
        .count();
    let left = ins
        .iter()
        .filter(|i| matches!(i, ScriptIn::PlayerScope { for_player, other, entered: false } if *for_player == ida && *other == idb))
        .count();
    assert!(entered >= 1, "scope in: {ins:?}");
    assert!(left >= 1, "scope out: {ins:?}");
}

#[test]
fn routing_buckets_hide_players_in_other_worlds() {
    let mut core = Core::new(Config::default());
    core.on_datagram(addr(1), &Msg::Hello { version: vimp_proto::VERSION, name: "Ana".into() }.encode(), 0);
    core.on_datagram(addr(2), &Msg::Hello { version: vimp_proto::VERSION, name: "Bob".into() }.encode(), 0);
    let ids = core.player_ids();
    let (ida, idb) = (ids[0], ids[1]);
    assert!(core.set_player_routing_bucket(idb, 3));
    let pose = Pose { pos: [0.0, 0.0, 0.0], ..Default::default() };
    core.on_datagram(addr(1), &Msg::Move { net: ida, seq: 1, t: 1, pose }.encode(), 1);
    core.on_datagram(addr(2), &Msg::Move { net: idb, seq: 1, t: 1, pose }.encode(), 1);
    core.step(50);
    let mut sees = |id: u16| {
        core.take_out()
            .into_iter()
            .filter(|(a, _)| *a == if id == ida { addr(1) } else { addr(2) })
            .flat_map(|(_, m)| match Msg::decode(&m) {
                Some(Msg::Snapshot { moved, .. }) => moved.into_iter().map(|x| x.net).collect::<Vec<_>>(),
                _ => vec![],
            })
            .collect::<Vec<_>>()
    };
    assert!(sees(ida).is_empty(), "Ana must not see Bob in bucket 3");
}

/// Two nearby players, both visible in the default bucket after an ordinary scope tick.
fn nearby_bucket_switch_pair(batch_ms: u64) -> (Core, u16, u16) {
    let mut cfg = Config::default();
    cfg.relay_instant = true;
    cfg.relay_batch_ms = batch_ms;
    let mut core = Core::new(cfg);
    for (peer, name) in [(1, "Ana"), (2, "Beto")] {
        core.on_datagram(addr(peer), &Msg::Hello { version: vimp_proto::VERSION, name: name.into() }.encode(), 0);
    }
    let ids = core.player_ids();
    let (a, b) = (ids[0], ids[1]);
    bucket_switch_pose(&mut core, 1, a, 1, 1, 0.0);
    bucket_switch_pose(&mut core, 2, b, 1, 1, 1.0);
    core.step(50);
    assert!(bucket_switch_positions(&mut core, a).contains(&0.0));
    (core, a, b)
}

fn bucket_switch_pose(core: &mut Core, peer: usize, net: u16, seq: u32, ms: u64, x: f32) {
    core.on_datagram(addr(peer), &Msg::Move { net, seq, t: ms as u32, pose: at(x) }.encode(), ms);
}

fn bucket_switch_positions(core: &mut Core, net: u16) -> Vec<f32> {
    core.take_out().into_iter().filter(|(dest, _)| *dest == addr(2)).flat_map(|(_, b)| match Msg::decode(&b) {
        Some(Msg::Snapshot { moved, .. }) => moved.into_iter().filter(|m| m.net == net).map(|m| m.pose.pos[0]).collect(),
        _ => Vec::new(),
    }).collect()
}

#[test]
fn instant_pose_relay_stops_before_next_tick_when_a_player_switches_buckets() {
    let (mut core, a, b) = nearby_bucket_switch_pair(0);
    for (i, switched) in [a, b].into_iter().enumerate() {
        assert!(core.set_player_routing_bucket(switched, 8));
        let seq = 2 + i as u32 * 2;
        bucket_switch_pose(&mut core, 1, a, seq, 51 + i as u64 * 2, 2.0);
        assert!(bucket_switch_positions(&mut core, a).is_empty(), "old seer after moving player {switched}");
        assert!(core.set_player_routing_bucket(switched, 0));
        bucket_switch_pose(&mut core, 1, a, seq + 1, 52 + i as u64 * 2, 3.0);
        assert_eq!(bucket_switch_positions(&mut core, a), [3.0]);
    }
}

#[test]
fn queued_pose_batch_is_rechecked_after_a_bucket_switch() {
    let (mut core, a, b) = nearby_bucket_switch_pair(10);
    bucket_switch_pose(&mut core, 1, a, 2, 51, 2.0);
    assert_eq!(bucket_switch_positions(&mut core, a), [2.0]);
    bucket_switch_pose(&mut core, 1, a, 3, 53, 3.0);
    assert!(bucket_switch_positions(&mut core, a).is_empty(), "pose is waiting for its batch");
    assert!(core.set_player_routing_bucket(b, 8));
    core.poll(62);
    assert!(bucket_switch_positions(&mut core, a).is_empty(), "do not send the buffered position to the old bucket");
    assert!(core.set_player_routing_bucket(b, 0));
    bucket_switch_pose(&mut core, 1, a, 4, 75, 4.0);
    assert_eq!(bucket_switch_positions(&mut core, a), [4.0]);
}

#[test]
fn new_identity_is_not_sent_to_seers_in_the_previous_bucket() {
    let (mut core, a, b) = nearby_bucket_switch_pair(0);
    assert!(core.set_player_routing_bucket(b, 8));
    assert!(core.set_shown_name(a, "New display name"));
    core.step(100);
    let names = |core: &mut Core| -> Vec<String> {
        core.take_out().into_iter().filter(|(dest, _)| *dest == addr(2)).filter_map(|(_, bytes)| match Msg::decode(&bytes) {
            Some(Msg::Rel { item: vimp_proto::Item::Node { net, node: NODE_IDENTITY, data, .. }, .. }) if net == a =>
                String::from_utf8(data).ok(),
            _ => None,
        }).collect()
    };
    assert!(!names(&mut core).iter().any(|n| n == "New display name"));
    assert!(core.set_player_routing_bucket(b, 0));
    core.step(150);
    assert!(names(&mut core).iter().any(|n| n == "New display name"), "scope-in still includes the latest identity");
}

/// vimp_client_logs: a game that offers its log is asked for it, and what it sends comes out for its file in order,
/// with 20 % loss; a game that does not offer it, or a server with it off, gets no ask; over the rate is cut and said.
#[test]
fn client_logs_reach_their_file_in_order_with_20_percent_loss() {
    use vimp_proto::blob;
    let mut cfg = Config::default();
    cfg.client_logs = true;
    let mut w = World::with(cfg, Conditions::bad(0.20), 41);
    let a = w.add("Ana Ñ/..");
    let quiet = w.add("Callado");
    w.cl[a].send_blob(blob::KIND_HELLO_LOGS, &[]);
    w.run(2_000, |_| {});
    assert!(w.cl[a].blobs.iter().any(|(k, _)| *k == blob::KIND_HELLO_LOGS), "the server asks for the log");
    assert!(w.cl[quiet].blobs.iter().all(|(k, _)| *k != blob::KIND_HELLO_LOGS), "nor asks a game that did not offer it");
    let mut sent = String::new();
    for i in 0..200 {
        let chunk = format!("[12:00:{:02}.000] line {i}\x01\n", i % 60);
        sent.push_str(&chunk.replace('\x01', "?"));
        w.cl[a].send_blob(blob::KIND_LOG, chunk.as_bytes());
        w.run(20, |_| {});
    }
    w.run(3_000, |_| {});
    let out = w.core.take_client_logs();
    let file = &out[0].0;
    assert!(out.iter().all(|(f, _)| f == file), "one file for the visit");
    assert!(file.ends_with(&format!("-Ana_____-id{}.log", w.id(a))) && file.matches('/').count() == 1, "{file}");
    let head = String::from_utf8(out[0].1.clone()).unwrap();
    assert!(head.starts_with("# VI:MP client log of Ana Ñ/.."), "{head}");
    let body: String = out[1..].iter().map(|(_, t)| String::from_utf8(t.clone()).unwrap()).collect();
    assert_eq!(body, sent, "every line, in order, control characters made '?'");
    // More than CLIENT_LOG_RATE in one second: the rest is dropped, and the next piece says how much.
    let big = vec![b'x'; blob::LOG_CHUNK];
    for _ in 0..(vimp_server::CLIENT_LOG_RATE / blob::LOG_CHUNK * 4) {
        w.cl[a].send_blob(blob::KIND_LOG, &big);
    }
    w.run(1_500, |_| {});
    w.cl[a].send_blob(blob::KIND_LOG, b"after\n");
    w.run(1_500, |_| {});
    let text: String = w.core.take_client_logs().iter().map(|(_, t)| String::from_utf8_lossy(t).into_owned()).collect();
    assert!(text.contains("bytes of this log dropped") && text.ends_with("after\n"), "{}", &text[text.len().saturating_sub(200)..]);
    // Off (the default): no ask, nothing kept.
    let mut w = World::new(Conditions::bad(0.0), 42);
    let b = w.add("Bruno");
    w.cl[b].send_blob(blob::KIND_HELLO_LOGS, &[]);
    w.run(1_000, |_| {});
    w.cl[b].send_blob(blob::KIND_LOG, b"nothing\n");
    w.run(1_000, |_| {});
    assert!(w.cl[b].blobs.iter().all(|(k, _)| *k != blob::KIND_HELLO_LOGS));
    assert!(w.core.take_client_logs().is_empty());
}

/// A client's own state bag writes are cut to a size and a rate, a foreign bag is refused, and a removed entity
/// tells the scripts (its bag goes with it: ids are reused).
#[test]
fn client_state_writes_are_limited_and_a_removed_entity_is_told() {
    use vimp_proto::blob;
    use vimp_server::ScriptIn;
    let mut w = World::new(Conditions::PERFECT, 51);
    let a = w.add("Ana");
    w.cl[a].hello_vehicles();
    let ida = w.id(a);
    let own = format!("player:{ida}");
    w.cl[a].send_blob(blob::KIND_STATE, &blob::state(&own, "ok", &[0x01]));
    w.cl[a].send_blob(blob::KIND_STATE, &blob::state("player:9999", "x", &[0x01]));
    w.cl[a].send_blob(blob::KIND_STATE, &blob::state(&own, "big", &vec![0x01; vimp_server::STATE_MAX_VALUE + 1]));
    w.run(300, |_| {});
    let states = |w: &mut World| -> Vec<(String, String)> {
        w.core
            .take_script_in()
            .into_iter()
            .filter_map(|i| match i {
                ScriptIn::State { bag, key, .. } => Some((bag, key)),
                _ => None,
            })
            .collect()
    };
    assert_eq!(states(&mut w), vec![(own.clone(), "ok".to_string())]);
    assert!(w.core.log.iter().any(|l| l.contains("the most is")), "{:?}", w.core.log);
    // A flood: only about the burst gets through.
    for i in 0..200 {
        w.cl[a].send_blob(blob::KIND_STATE, &blob::state(&own, &format!("k{i}"), &[0x01]));
    }
    w.run(300, |_| {});
    let n = states(&mut w).len();
    assert!(n >= 1 && n <= vimp_server::STATE_BURST as usize + 5, "{n} writes passed");
    // A claimed vehicle that goes: the scripts hear of it.
    w.cl[a].claim(1, ENTITY_VEHICLE);
    w.run(500, |_| {});
    let car = w.cl[a].mine[&1];
    let _ = w.core.take_script_in();
    w.cl[a].release(1);
    w.run(500, |_| {});
    let gone = w.core.take_script_in().into_iter().any(|i| matches!(i, ScriptIn::EntityRemoved { net } if net == car));
    assert!(gone, "removing an entity is told to the scripts");
}

/// An entity's state bag key goes to its owner and who sees it; a deletion to everyone.
#[test]
fn entity_state_goes_only_to_who_sees_it() {
    use vimp_proto::blob;
    let mut w = World::with(Config::default(), Conditions::PERFECT, 52);
    let (a, b, c) = (w.add("Ana"), w.add("Bea"), w.add("Cai"));
    for &i in &[a, b, c] {
        w.cl[i].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
    }
    w.cl[a].claim(1, ENTITY_VEHICLE);
    let xs = [0.0, 3000.0, 10.0];
    let ids = [a, b, c];
    w.run(300, |_| {});
    let car = w.cl[a].mine[&1];
    w.run(1500, |w| {
        for (k, &i) in ids.iter().enumerate() {
            w.walk(i, at(xs[k]));
        }
        if w.now % 50 == 0 {
            let l = w.local(a);
            w.cl[a].send_vehicle_move(car, at(1.0), l);
        }
    });
    assert!(w.cl[c].remotes.contains_key(&car) && !w.cl[b].remotes.contains_key(&car));
    let states = |w: &World, i: usize| w.cl[i].blobs.iter().filter(|(k, _)| *k == blob::KIND_STATE).count();
    let before = [states(&w, a), states(&w, b), states(&w, c)];
    w.core.send_state(&format!("entity:{car}"), "fuel", &[0x28]);
    w.core.send_state("global", "g", &[0x01]);
    w.core.send_state(&format!("entity:{car}"), "fuel", &[0xc0]);
    w.run(300, |_| {});
    let got = [states(&w, a) - before[0], states(&w, b) - before[1], states(&w, c) - before[2]];
    assert_eq!(got, [3, 2, 3], "owner and viewer: all three; the far one: the global key and the deletion");
}

#[test]
fn utc_dates_and_file_safe_names() {
    assert_eq!(vimp_server::utc(0), (1970, 1, 1, 0, 0, 0));
    assert_eq!(vimp_server::utc(1_798_000_000), (2026, 12, 23, 4, 26, 40));
    assert_eq!(vimp_server::utc(951_782_400), (2000, 2, 29, 0, 0, 0));
    assert_eq!(vimp_server::file_safe("a b/c\\d..e"), "a_b_c_d__e");
    assert_eq!(vimp_server::file_safe(""), "player");
}

/// People shared (HELLO_NPCS): a client that says so is answered with the most it may share, may claim that many
/// ENTITY_PED entities (apart from its vehicles), and the others see them; one that did not say so claims none.
/// `npc_sync` is off as the server ships for now (no answer, no people); on (tests only): shared.
#[test]
fn people_are_shared_after_hello_npcs_within_their_own_limit() {
    assert!(!Config::default().npc_sync, "the game's own people are not shared for now");
    use vimp_proto::{blob, Item, ENTITY_PED};
    fn items(core: &mut Core, to: SocketAddr) -> Vec<Item> {
        core.take_out()
            .iter()
            .filter(|o| o.0 == to)
            .filter_map(|o| match Msg::decode(&o.1) {
                Some(Msg::Rel { item, .. }) => Some(item),
                _ => None,
            })
            .collect()
    }
    for on in [true, false] {
        let mut cfg = Config::default();
        cfg.npc_sync = on;
        cfg.npc_max = 3;
        let mut core = Core::new(cfg);
        core.on_datagram(addr(1), &Msg::hello_with_session("Ana", "", "", 1), 0);
        let ida = welcomes(&mut core, addr(1))[0].0;
        core.on_datagram(addr(2), &Msg::hello_with_session("Bea", "", "", 2), 0);
        let idb = welcomes(&mut core, addr(2))[0].0;
        let _ = core.take_out();
        core.on_datagram(addr(1), &Msg::Move { net: ida, seq: 1, t: 10, pose: at(0.0) }.encode(), 10);
        core.on_datagram(addr(2), &Msg::Move { net: idb, seq: 1, t: 10, pose: at(2.0) }.encode(), 10);
        let mut seq = 0u32;
        let mut send = |core: &mut Core, item: Item, now: u64| {
            seq += 1;
            core.on_datagram(addr(1), &Msg::Rel { seq, item }.encode(), now);
        };
        // Before HELLO_NPCS: a person's claim is not taken.
        send(&mut core, Item::Claim { local: 0x1000, kind: ENTITY_PED }, 20);
        core.step(50);
        assert!(!items(&mut core, addr(1)).iter().any(|i| matches!(i, Item::Entity { kind: ENTITY_PED, .. })), "no HELLO_NPCS: nothing");
        for it in blob::split(blob::KIND_HELLO_NPCS, &[]) {
            send(&mut core, it, 60);
        }
        core.step(100);
        let answer = items(&mut core, addr(1))
            .into_iter()
            .any(|i| matches!(i, Item::Blob { kind: blob::KIND_HELLO_NPCS, ref data, .. } if data == &vec![3u8, blob::NPCS_DAMAGE]));
        assert_eq!(answer, on, "answered with the limit only when npc_sync is on");
        // Five people and a vehicle: three people (the limit) and the vehicle.
        for l in 0..5u16 {
            send(&mut core, Item::Claim { local: 0x1001 + l, kind: ENTITY_PED }, 110);
        }
        send(&mut core, Item::Claim { local: 7, kind: ENTITY_VEHICLE }, 110);
        core.step(150);
        let got = items(&mut core, addr(1));
        let peds: Vec<u16> = got
            .iter()
            .filter_map(|i| match i {
                Item::Entity { net, kind: ENTITY_PED, .. } => Some(*net),
                _ => None,
            })
            .collect();
        assert_eq!(peds.len(), if on { 3 } else { 0 });
        assert!(got.iter().any(|i| matches!(i, Item::Entity { kind: ENTITY_VEHICLE, local: 7, .. })), "the vehicle as before");
        if !on {
            continue;
        }
        // A person's pose: Bea, 2 m away, is told of it and gets it.
        send(&mut core, Item::Node { net: peds[0], node: NODE_APPEARANCE, version: 1, data: appearance(0x1234, 0) }, 160);
        core.on_datagram(addr(1), &Msg::Move { net: peds[0], seq: 2, t: 170, pose: at(1.0) }.encode(), 170);
        core.step(200);
        let bea = items(&mut core, addr(2));
        assert!(
            bea.iter().any(|i| matches!(i, Item::Entity { net, kind: ENTITY_PED, .. } if *net == peds[0])),
            "Bea sees Ana's person: {bea:?}"
        );
        assert!(core.log.iter().any(|l| l.contains("npcs: Ana")), "{:?}", core.log);
        // Bea hits the copy of Ana's person: before her own HELLO_NPCS nothing; after it, Ana is told (NPC_HURT).
        let mut bseq = 0u32;
        let mut bsend = |core: &mut Core, item: Item, now: u64| {
            bseq += 1;
            core.on_datagram(addr(2), &Msg::Rel { seq: bseq, item }.encode(), now);
        };
        let hit = blob::hit(peds[0], 30, 0xABCD);
        for it in blob::split(blob::KIND_NPC_HIT, &hit) {
            bsend(&mut core, it, 210);
        }
        core.step(250);
        let hurt = |items: Vec<Item>| {
            items.into_iter().find_map(|i| match i {
                Item::Blob { kind: blob::KIND_NPC_HURT, data, .. } => blob::read_npc_hurt(&data),
                _ => None,
            })
        };
        assert_eq!(hurt(items(&mut core, addr(1))), None, "Bea never said HELLO_NPCS");
        for it in blob::split(blob::KIND_HELLO_NPCS, &[]) {
            bsend(&mut core, it, 260);
        }
        for it in blob::split(blob::KIND_NPC_HIT, &hit) {
            bsend(&mut core, it, 270);
        }
        core.step(300);
        assert_eq!(hurt(items(&mut core, addr(1))), Some((peds[0], idb, 30, 0xABCD)), "Ana's game is told who hit its person");
        // Ana hitting her own person: nothing (her game hurt it itself).
        for it in blob::split(blob::KIND_NPC_HIT, &hit) {
            send(&mut core, it, 310);
        }
        core.step(350);
        assert_eq!(hurt(items(&mut core, addr(1))), None);
    }
}

/// info.json's "vimpChat": the commands the server answers (the admin ones and the resources', such as the pvp
/// resource's /passive), each once.
#[test]
fn the_chat_commands_the_server_lists() {
    let mut w = World::new(Conditions::PERFECT, 32);
    let c = w.core.chat_commands();
    assert!(!c.contains(&"passive".to_string()));
    assert!(c.contains(&"kick".to_string()) && c.contains(&"banlist".to_string()));
    w.core.set_script_commands(["car".to_string(), "kick".to_string(), "atm".to_string(), "passive".to_string()]);
    let c = w.core.chat_commands();
    assert_eq!(c.iter().filter(|x| *x == "kick").count(), 1);
    assert_eq!(&c[c.len() - 3..], &["atm", "car", "passive"]);
}

/// The server decides: without the chat resource (features) no chat line is relayed and the server says nothing,
/// while commands still reach the scripts; the pvp resource's command is answered in the sender's chat.
#[test]
fn without_the_chat_feature_no_line_is_relayed() {
    use vimp_proto::blob;
    use vimp_server::features::Features;
    use vimp_server::ScriptIn;
    let mut w = World::new(Conditions::PERFECT, 33);
    let a = w.add("Lucía");
    let b = w.add("Mateo");
    w.cl[a].send_blob(blob::KIND_HELLO_CHAT, &[]);
    w.cl[b].send_blob(blob::KIND_HELLO_CHAT, &[]);
    w.run(1_000, |_| {});
    let lines = |c: &Client| -> Vec<String> {
        c.blobs.iter().filter(|(k, _)| *k == blob::KIND_CHAT).filter_map(|(_, body)| blob::read_chat(body)).map(|l| l.2).collect()
    };
    // Joining is no chat line of the server's any more (the chat resource says it).
    assert!(!lines(&w.cl[a]).iter().any(|l| l.contains("joined")), "{:?}", lines(&w.cl[a]));
    assert!(w.core.set_features(Features { chat: false, ..Features::ALL }));
    assert!(!w.core.set_features(Features { chat: false, ..Features::ALL }));
    w.core.set_script_commands(["passive".to_string()]);
    w.core.take_script_in();
    let before = lines(&w.cl[b]).len();
    w.cl[a].send_blob(blob::KIND_CHAT, b"hola");
    w.cl[a].send_blob(blob::KIND_CHAT, b"/passive");
    w.core.say("from the console");
    w.run(1_000, |_| {});
    assert_eq!(lines(&w.cl[b]).len(), before, "{:?}", lines(&w.cl[b]));
    let ida = w.id(a);
    let ins: Vec<ScriptIn> = w.core.take_script_in().into_iter().filter(|i| matches!(i, ScriptIn::Command { .. })).collect();
    assert_eq!(ins, vec![ScriptIn::Command { from: ida, line: "/passive".into() }]);
    // What the pvp resource does with it (VimpPvpCommand).
    w.core.set_features(Features::ALL);
    w.core.pvp_command(ida, "/passive");
    w.run(1_000, |_| {});
    assert!(lines(&w.cl[a]).iter().any(|l| l.contains("Passive mode on")), "{:?}", lines(&w.cl[a]));
    assert!(lines(&w.cl[b]).iter().any(|l| l.contains("Lucía is in passive mode")), "{:?}", lines(&w.cl[b]));
}

/// A client still advertises chat support so a resource can start later without reconnecting,
/// but leaving chat out must not send a welcome to a chat window that is unavailable.
#[test]
fn no_chat_resource_does_not_send_welcome_at_join() {
    use vimp_proto::blob;
    use vimp_server::features::Features;

    let mut w = World::new(Conditions::PERFECT, 34);
    w.core.set_features(Features { chat: false, ..Features::ALL });
    let a = w.add("Lucía");
    let b = w.add("Mateo");
    for i in [a, b] {
        w.cl[i].send_blob(blob::KIND_HELLO_CHAT, &[]);
    }
    let lines = |c: &Client| -> Vec<String> {
        c.blobs.iter().filter(|(k, _)| *k == blob::KIND_CHAT).filter_map(|(_, body)| blob::read_chat(body)).map(|l| l.2).collect()
    };
    w.run(1_000, |_| {});
    assert!(lines(&w.cl[a]).is_empty(), "{:?}", lines(&w.cl[a]));
    assert!(lines(&w.cl[b]).is_empty(), "{:?}", lines(&w.cl[b]));

    // Starting the resource keeps the negotiated sessions usable.
    w.core.set_features(Features::ALL);
    w.cl[a].send_blob(blob::KIND_CHAT, b"hola");
    let later = w.add("Ana");
    w.cl[later].send_blob(blob::KIND_HELLO_CHAT, &[]);
    w.run(1_000, |_| {});
    assert_eq!(lines(&w.cl[b]), ["hola"]);
    assert!(lines(&w.cl[later]).iter().any(|line| line.ends_with(". Enter to chat.")));
}

/// A client that keeps files on disk (HELLO_CACHE) gets each file's hash and START, asks for the one it does not
/// have and gets only that one, once; a file it was not offered is never sent.
#[test]
fn a_caching_client_gets_hashes_and_only_the_files_it_asks_for() {
    use vimp_proto::{blob, sha256::sha256};
    let mut w = World::new(Conditions::bad(0.20), 7);
    w.core.set_client_resources(vec![vimp_server::ClientResource {
        name: "hud".into(),
        files: vec![("hud".into(), "a.lua".into(), b"A = 1".to_vec().into()), ("hud".into(), "b.lua".into(), b"B = 2".to_vec().into())],
        scripts: vec!["a.lua".into(), "b.lua".into()],
        ..Default::default()
    }]);
    let a = w.add("Ana");
    w.cl[a].send_blob(blob::KIND_HELLO_CACHE, &[]);
    w.cl[a].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
    w.run(3_000, |_| {});
    let ida = w.id(a);
    w.core.take_script_in();
    w.core.send_resources(ida);
    w.run(5_000, |_| {});
    let got = std::mem::take(&mut w.cl[a].blobs);
    assert_eq!(got.iter().map(|b| b.0).collect::<Vec<_>>(), vec![blob::KIND_FILE_REF, blob::KIND_FILE_REF, blob::KIND_START]);
    assert_eq!(blob::read_file_ref(&got[1].1), Some(("hud".into(), "b.lua".into(), sha256(b"B = 2"), 5)));
    w.cl[a].send_blob(blob::KIND_FILE_WANT, &blob::file_want("hud", "b.lua", &sha256(b"B = 2")));
    w.cl[a].send_blob(blob::KIND_FILE_WANT, &blob::file_want("hud", "b.lua", &sha256(b"B = 2")));
    w.cl[a].send_blob(blob::KIND_FILE_WANT, &blob::file_want("hud", "a.lua", &sha256(b"not offered")));
    w.run(5_000, |_| {});
    assert_eq!(w.cl[a].blobs, vec![(blob::KIND_FILE, blob::file("hud", "b.lua", b"B = 2"))]);
}

/// With a key (resources.key), a caching client gets the key first, then the hashes of the sealed files; what the
/// launcher would download over HTTP is sealed and opens only with that key.
#[test]
fn sealed_files_for_the_cache() {
    use vimp_proto::{blob, seal, sha256::sha256};
    let mut w = World::new(Conditions::bad(0.10), 3);
    let key = [9u8; 32];
    w.core.set_file_key(key);
    w.core.set_client_resources(vec![vimp_server::ClientResource {
        name: "hud".into(),
        files: vec![("hud".into(), "a.lua".into(), b"secret = 1".to_vec().into())],
        scripts: vec!["a.lua".into()],
        ..Default::default()
    }]);
    let a = w.add("Ana");
    w.cl[a].send_blob(blob::KIND_HELLO_CACHE, &[]);
    w.cl[a].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
    w.run(3_000, |_| {});
    let ida = w.id(a);
    w.core.take_script_in();
    w.core.send_resources(ida);
    w.run(5_000, |_| {});
    let got = std::mem::take(&mut w.cl[a].blobs);
    assert_eq!(got.iter().map(|b| b.0).collect::<Vec<_>>(), vec![blob::KIND_FILE_KEY, blob::KIND_FILE_REF, blob::KIND_START]);
    assert_eq!(got[0].1, key.to_vec());
    let sealed = seal::seal(&key, b"secret = 1");
    let (_, _, sha, size) = blob::read_file_ref(&got[1].1).unwrap();
    assert_eq!((sha, size as usize), (sha256(&sealed), sealed.len()));
    let files = w.core.file_index();
    let served = files.by_hash.get(&sha).unwrap();
    assert!(!files.list.contains("secret = 1") && !served.windows(6).any(|x| x == b"secret"));
    assert_eq!(seal::open(&key, served).as_deref(), Some(&b"secret = 1"[..]));
    // Asked for, it comes whole (the game seals it to keep it).
    w.cl[a].send_blob(blob::KIND_FILE_WANT, &blob::file_want("hud", "a.lua", &sha));
    w.run(5_000, |_| {});
    assert_eq!(w.cl[a].blobs, vec![(blob::KIND_FILE, blob::file("hud", "a.lua", b"secret = 1"))]);
}

/// A client that says HELLO_SEAL never sees the file key or a file in the clear: the key comes wrapped under the key
/// of its session, which opens nothing in another player's session, and a file it asks for comes sealed.
#[test]
fn the_file_key_goes_under_a_key_of_each_session() {
    use vimp_proto::{blob, seal, session, sha256::sha256};
    let mut w = World::new(Conditions::bad(0.10), 4);
    let key = [9u8; 32];
    w.core.set_file_key(key);
    w.core.set_client_resources(vec![vimp_server::ClientResource {
        name: "hud".into(),
        files: vec![("hud".into(), "a.lua".into(), b"secret = 1".to_vec().into())],
        scripts: vec!["a.lua".into()],
        ..Default::default()
    }]);
    let join = |w: &mut World, name: &str, secret: [u8; 32]| {
        let i = w.add(name);
        let cp = session::public_key(&secret);
        w.cl[i].send_blob(blob::KIND_HELLO_SEAL, &cp);
        w.cl[i].send_blob(blob::KIND_HELLO_CACHE, &[]);
        w.cl[i].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
        w.run(3_000, |_| {});
        let id = w.id(i);
        w.core.take_script_in();
        w.core.send_resources(id);
        w.run(5_000, |_| {});
        let got = std::mem::take(&mut w.cl[i].blobs);
        let kinds: Vec<u8> = got.iter().map(|b| b.0).collect();
        assert_eq!(kinds, vec![blob::KIND_HELLO_SEAL, blob::KIND_FILE_KEY_SEALED, blob::KIND_FILE_REF, blob::KIND_START]);
        let sp: [u8; 32] = got[0].1[..].try_into().unwrap();
        let s = session::agree(&secret, &sp, &cp, &sp).unwrap();
        assert!(!got[1].1.windows(4).any(|x| x == [9; 4]), "the key does not show");
        (i, s, got)
    };
    let (a, sa, got) = join(&mut w, "Ana", [1u8; 32]);
    assert_eq!(session::unwrap_key(&sa, &got[1].1), Some(key));
    let (_, sb, gotb) = join(&mut w, "Bea", [2u8; 32]);
    assert_ne!(sa, sb, "every session has its own key");
    assert_ne!(got[1].1, gotb[1].1);
    assert_eq!(session::unwrap_key(&sa, &gotb[1].1), None, "Ana's session key does not open Bea's");
    // The same player's next join: a new server half, so a new session key, and the same file key (the cache holds).
    let (_, sa2, got2) = join(&mut w, "Ana", [1u8; 32]);
    assert_ne!(sa, sa2);
    assert_eq!(session::unwrap_key(&sa2, &got2[1].1), Some(key));
    // A file asked for comes sealed, the bytes of its hash.
    let sealed = seal::seal(&key, b"secret = 1");
    w.cl[a].send_blob(blob::KIND_FILE_WANT, &blob::file_want("hud", "a.lua", &sha256(&sealed)));
    w.run(5_000, |_| {});
    assert_eq!(w.cl[a].blobs, vec![(blob::KIND_FILE_SEALED, blob::file("hud", "a.lua", &sealed))]);
}

// ---- the world every game shows the same (server/src/world.rs) -------------------------------------------------

/// An explosion one game reports reaches the others once; the same one from a second game, or one far from its
/// reporter, does not.
#[test]
fn an_explosion_reaches_the_others_once() {
    use vimp_proto::{explosion, read_explosion, EVENT_EXPLOSION};
    let mut w = World::new(Conditions::bad(0.10), 31);
    let a = w.add("Ana");
    let b = w.add("Bea");
    w.run(1500, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    let (ida, idb) = (w.id(a), w.id(b));
    let boom = |w: &mut World, i: usize, net: u16, x: f32| {
        let l = w.local(i);
        w.cl[i].event(net, EVENT_EXPLOSION, explosion([x, 0.0, 0.0], 7, 1), l);
    };
    boom(&mut w, a, ida, 10.0);
    w.run(300, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    boom(&mut w, b, idb, 11.0); // Bea's game had the same one
    boom(&mut w, a, ida, 900.0); // far from Ana
    w.run(3000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    let got: Vec<_> = w.cl[b].events.iter().filter(|e| e.2 == EVENT_EXPLOSION).filter_map(|e| read_explosion(&e.3)).collect();
    assert_eq!(got, vec![([10.0, 0.0, 0.0], 7, 1)]);
    assert!(!w.cl[a].events.iter().any(|e| e.2 == EVENT_EXPLOSION), "Bea's report of the same one is not passed on");
    assert_eq!((w.core.explosions.told, w.core.explosions.same, w.core.explosions.refused), (1, 1, 1));
}

/// A game that says HELLO_WORLD is told the server's clock and weather at once, and again on each change.
#[test]
fn games_are_told_the_servers_clock_and_weather() {
    use vimp_proto::blob;
    let mut w = World::new(Conditions::PERFECT, 32);
    let a = w.add("Ana");
    w.run(500, |w| w.walk(a, at(0.0)));
    w.cl[a].send_blob(blob::KIND_HELLO_WORLD, &[]);
    w.run(500, |w| w.walk(a, at(0.0)));
    let worlds = |w: &World| -> Vec<blob::World> {
        w.cl[a].blobs.iter().filter(|(k, _)| *k == blob::KIND_WORLD).filter_map(|(_, b)| blob::read_world(b)).collect()
    };
    let first = worlds(&w);
    assert_eq!(first.len(), 1);
    assert_eq!((first[0].hour, first[0].ms_per_minute), (12, 2000));
    assert_eq!(first[0].weather, vimp_server::script::joaat("am_sunny"));
    w.core.set_world_time(21, 30);
    w.core.set_world_weather("am_rain").unwrap();
    w.run(500, |w| w.walk(a, at(0.0)));
    let last = *worlds(&w).last().unwrap();
    assert_eq!((last.hour, last.minute, last.weather), (21, 30, vimp_server::script::joaat("am_rain")));
    // SetConvar while it runs: a list that changes every minute, in order; a 5 s blend; then no clock.
    let told = worlds(&w).len();
    assert!(w.core.world_convar("vimp_weather_cycle", "1"));
    assert!(w.core.world_convar("vimp_weather_blend", "5"));
    assert!(w.core.world_convar("vimp_weather", "am_clouds, am_fog"));
    assert!(!w.core.world_convar("vimp_pvp", "off"), "not a world convar");
    w.run(61_000, |w| w.walk(a, at(0.0)));
    let seen: Vec<u32> = worlds(&w)[told..].iter().map(|x| x.weather).collect();
    assert!(seen.contains(&vimp_server::script::joaat("am_clouds")) && seen.last() == Some(&vimp_server::script::joaat("am_fog")), "{seen:?}");
    assert_eq!(worlds(&w).last().unwrap().blend_s, 5);
    assert!(w.core.world_convar("vimp_time", "off"));
    w.run(500, |w| w.walk(a, at(0.0)));
    assert!(worlds(&w).last().unwrap().no_clock);
    // vimp_world off: a game that asks is told nothing.
    let mut w2 = World::new(Conditions::PERFECT, 33);
    w2.core.cfg.world = false;
    let b = w2.add("Bea");
    w2.run(500, |w| w.walk(b, at(0.0)));
    w2.cl[b].send_blob(blob::KIND_HELLO_WORLD, &[]);
    w2.run(1000, |w| w.walk(b, at(0.0)));
    assert!(!w2.cl[b].blobs.iter().any(|(k, _)| *k == blob::KIND_WORLD));
}

#[test]
fn clock_scale_changes_reach_both_capable_clients() {
    use vimp_proto::blob;
    let mut w = World::new(Conditions::PERFECT, 34);
    let a = w.add("Ana");
    let b = w.add("Bea");
    w.run(500, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    w.cl[a].send_blob(blob::KIND_HELLO_WORLD, &[]);
    w.cl[b].send_blob(blob::KIND_HELLO_WORLD, &[]);
    w.run(500, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    for (scale, frozen) in [(4000, false), (6000, false), (0, true), (2000, false)] {
        assert!(w.core.world_convar("vimp_time_scale", &scale.to_string()));
        w.run(500, |w| {
            w.walk(a, at(0.0));
            w.walk(b, at(5.0));
        });
        let last_world = |client: usize| {
            w.cl[client].blobs.iter().rev()
                .find_map(|(kind, data)| (*kind == blob::KIND_WORLD).then(|| blob::read_world(data)).flatten())
                .unwrap()
        };
        let first = last_world(a);
        assert_eq!(first, last_world(b));
        assert_eq!((first.ms_per_minute, first.frozen), (scale, frozen));
    }
    assert!(w.core.world_convar("vimp_time", "off"));
    assert!(w.core.world_convar("vimp_time_scale", "4000"));
    let response = vimp_server::admin::run(&mut w.core, &["worldscale".into(), "6000".into()], "console");
    assert!(response[0].contains("clock is off"));
    w.run(500, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    for client in [a, b] {
        let world = w.cl[client].blobs.iter().rev()
            .find_map(|(kind, data)| (*kind == blob::KIND_WORLD).then(|| blob::read_world(data)).flatten())
            .unwrap();
        assert!(world.no_clock, "scale change must not take control of an off clock");
        assert_eq!(world.ms_per_minute, 6000);
    }
}

/// Phase 0 (N1/N2/N3/N12): HELLO_NET negotiation, REL_BATCH, SNAPSHOT_QUANT and TOKEN_WRAP spoof drop.
#[test]
fn phase0_hello_net_batch_quant_and_session_token_spoof_protection() {
    use vimp_proto::{blob, Msg};
    let mut w = World::new(Conditions::PERFECT, 40);
    let a = w.add("Ana");
    let b = w.add("Bea");
    w.cl[a].set_rto(true, true);
    w.cl[b].set_rto(true, true);
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(10.0));
    });
    let caps = blob::NET_BATCH | blob::NET_QUANT | blob::NET_TOKEN;
    w.cl[a].hello_net(caps);
    w.cl[b].hello_net(caps);
    w.run(1000, |w| {
        w.walk(a, at(2.0));
        w.walk(b, at(12.0));
    });
    assert_eq!(w.cl[a].net_caps, caps);
    assert_ne!(w.cl[a].session_token, 0);
    assert!(w.cl[b].remotes.contains_key(&w.cl[a].id.unwrap()));
    // Inject a forged unwrapped datagram from Ana's address -> must be dropped and counted.
    let before = w.core.spoof_dropped;
    let fake_addr = std::net::SocketAddr::from(([127, 0, 0, 1], 10_000 + (a + 1) as u16));
    w.core.on_datagram(fake_addr, &Msg::Ping { t: 999 }.encode(), w.now);
    assert_eq!(w.core.spoof_dropped, before + 1);
}

/// Phase 0 is always on, and a client that never says HELLO_NET (0.3.0 and older) is served as before,
/// beside one that does.
#[test]
fn phase0_defaults_keep_old_clients_working() {
    use vimp_proto::blob;
    let c = vimp_server::Config::default();
    assert_eq!(c.net_budget_kbps, 512);
    let mut w = World::new(Conditions::PERFECT, 42);
    let old = w.add("Old");
    let new = w.add("New");
    w.cl[new].set_rto(true, true);
    w.run(400, |w| {
        w.walk(old, at(0.0));
        w.walk(new, at(10.0));
    });
    w.cl[new].hello_net(blob::NET_BATCH | blob::NET_QUANT | blob::NET_TOKEN);
    w.run(1500, |w| {
        w.walk(old, at(2.0));
        w.walk(new, at(12.0));
    });
    let (oid, nid) = (w.cl[old].id.unwrap(), w.cl[new].id.unwrap());
    assert_eq!(w.cl[old].net_caps, 0);
    assert_eq!(w.cl[old].session_token, 0);
    assert_ne!(w.cl[new].session_token, 0);
    assert!(w.cl[old].remotes.contains_key(&nid), "the old client sees the new one");
    assert!(w.cl[new].remotes.contains_key(&oid), "the new client sees the old one");
    let before = w.core.spoof_dropped;
    assert_eq!(before, 0, "an old client's datagrams are not taken for spoofed ones");
}

/// Anti-flood: a player's MOVE and NODE datagrams over the limits are dropped (and logged once a window), a client at
/// its normal pace loses nothing, and one flooding does not take another's place.
#[test]
fn move_and_node_floods_are_dropped_and_normal_play_is_not() {
    let mut w = World::new(Conditions::PERFECT, 43);
    let a = w.add("Ana");
    let b = w.add("Bea");
    w.run(3000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(10.0));
    });
    assert_eq!(w.core.flood.moves_dropped, 0, "20 poses a second are well within the limits");
    assert_eq!(w.core.flood.nodes_dropped, 0);
    let (ia, aa) = (w.id(a), addr(a + 1));
    // 2000 poses in one instant, as a hacked client would.
    let base = w.now;
    for i in 0..2000u32 {
        let m = Msg::Move { net: ia, seq: 100_000 + i, t: i, pose: at(1.0) }.encode();
        w.core.on_datagram(aa, &m, base);
    }
    assert!(w.core.flood.moves_dropped > 1500, "{}", w.core.flood.moves_dropped);
    // 20 nodes changing at every frame for a second (2000 a second), as a hacked client would send them.
    let mut v = 0u8;
    w.run(1000, |w| {
        v = v.wrapping_add(1);
        for k in 0..20u8 {
            w.cl[a].set_node(ia, 100 + k, vec![v, k, 2]);
        }
        w.walk(b, at(10.0));
    });
    assert!(w.core.flood.nodes_dropped > 300, "{}", w.core.flood.nodes_dropped);
    // The log says it once, not once per datagram.
    w.run(12_000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(10.0));
    });
    let logs: Vec<String> = std::mem::take(&mut w.core.log).into_iter().filter(|l| l.starts_with("flood:")).collect();
    assert_eq!(logs.len(), 1, "{logs:?}");
    assert!(logs[0].contains("Ana"), "{logs:?}");
    // Bea was not touched by Ana's flood, and Ana, back to its pace, is let in again.
    w.run(2000, |w| {
        w.walk(a, at(3.0));
        w.walk(b, at(10.0));
    });
    let before = w.core.flood.moves_dropped;
    w.run(2000, |w| w.walk(a, at(4.0)));
    assert_eq!(w.core.flood.moves_dropped, before);
}

/// A PING or INFO from an address that is no player is answered only within a byte budget: a forged source cannot
/// have a flood of replies sent to its victim. Players in a session are not held to it.
#[test]
fn unknown_peers_get_a_bounded_number_of_replies() {
    let mut w = World::new(Conditions::PERFECT, 44);
    let a = w.add("Ana");
    let stranger = SocketAddr::from(([203, 0, 113, 9], 4000));
    w.core.take_out();
    let req = vimp_proto::info_request(7);
    let mut bytes = 0usize;
    for _ in 0..1000 {
        w.core.on_datagram(stranger, &req, w.now);
    }
    let out = w.core.take_out();
    for (to, b) in &out {
        assert_eq!(*to, stranger);
        bytes += b.len();
    }
    assert!(!out.is_empty(), "a server list still gets its answer");
    assert!(bytes <= 4096 + 128, "{bytes} bytes of replies to 1000 requests");
    assert!(out.len() < 200);
    for _ in 0..1000 {
        w.core.on_datagram(stranger, &Msg::Ping { t: 1 }.encode(), w.now);
    }
    assert!(w.core.take_out().len() < 250);
    // Another address has its own budget; a player is not limited.
    let other = SocketAddr::from(([203, 0, 113, 10], 4000));
    w.core.on_datagram(other, &req, w.now);
    assert_eq!(w.core.take_out().len(), 1);
    for _ in 0..1000 {
        w.core.on_datagram(addr(a + 1), &Msg::Ping { t: 2 }.encode(), w.now);
    }
    assert_eq!(w.core.take_out().len(), 1000);
    // The budget fills again with time.
    w.core.on_datagram(stranger, &req, w.now + 2000);
    assert_eq!(w.core.take_out().len(), 1);
}

/// Who sees whom is the same with the spatial grid and with a scan of every entity: 14 players on foot, spread over
/// ~1.5 km so some sit at the edge of each other's 300 m range (and its 350 m hysteresis), walking back and forth.
#[test]
fn the_grid_and_a_scan_give_the_same_world() {
    fn run(grid_min: usize) -> (Vec<Vec<u16>>, u64, Vec<u64>) {
        let mut w = World::new(Conditions::PERFECT, 45);
        w.core.grid_min = grid_min;
        let n = 14usize;
        let mut ids = Vec::new();
        for i in 0..n {
            ids.push(w.add(&format!("P{i}")));
        }
        let place = |i: usize, t: u64| -> Pose {
            let a = i as f32 * 0.9;
            let x = (i as f32 * 113.0) % 1500.0 - 750.0 + (t as f32 / 1000.0 * 6.0 * a.sin());
            let y = (i as f32 * 211.0) % 1100.0 - 550.0 + (t as f32 / 1000.0 * 6.0 * a.cos());
            Pose { pos: [x, y, 0.0], ..Pose::default() }
        };
        let mut seen_counts = vec![0u64; n];
        w.run(60_000, |w| {
            for i in 0..n {
                let p = place(i, w.now);
                w.walk(i, p);
            }
            if w.now % 1000 == 0 {
                for i in 0..n {
                    seen_counts[i] += w.cl[i].remotes.len() as u64;
                }
            }
        });
        let remotes = (0..n)
            .map(|i| {
                let mut v: Vec<u16> = w.cl[i].remotes.keys().copied().collect();
                v.sort_unstable();
                v
            })
            .collect();
        (remotes, w.to_clients, seen_counts)
    }
    let scan = run(usize::MAX);
    let grid = run(0);
    assert!(scan.0.iter().any(|v| !v.is_empty() && v.len() < 13), "the world is neither empty nor everyone: {:?}", scan.0);
    assert_eq!(scan.0, grid.0, "the same ones seen");
    assert_eq!(scan.2, grid.2, "the same number seen second by second");
    assert_eq!(scan.1, grid.1, "the same datagrams sent");
}

/// A resource's big file goes at the bulk pace (here 100 kB/s), after its small file and before its START, and the
/// nodes another player changes meanwhile reach the downloader without waiting for it.
#[test]
fn a_big_download_is_paced_and_does_not_hold_back_nodes() {
    use vimp_proto::blob;
    let mut cfg = Config::default();
    cfg.bulk_kbps = 800;
    let mut w = World::with(cfg, Conditions::PERFECT, 46);
    let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    w.core.set_client_resources(vec![vimp_server::ClientResource {
        name: "map".into(),
        files: vec![("map".into(), "shared.lua".into(), b"Cfg = {}".to_vec().into()), ("map".into(), "client/data.bin".into(), big.clone().into())],
        scripts: vec!["shared.lua".into()],
        ..Default::default()
    }]);
    let a = w.add("Ana");
    let b = w.add("Bea");
    w.cl[b].send_blob(blob::KIND_HELLO_SCRIPTS, &[]);
    w.run(1500, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    let (ida, idb) = (w.id(a), w.id(b));
    w.core.take_script_in();
    let t0 = w.now;
    w.core.send_resources(idb);
    let mut worst_lag = 0u16;
    let mut v = 0u8;
    let mut done_at = None;
    w.run(8_000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
        if w.now % 100 == 0 {
            v = v.wrapping_add(1).max(1);
            w.cl[a].set_node(ida, vimp_proto::NODE_HEALTH, vec![v, 0, 0]);
        }
        if done_at.is_none() && w.cl[b].blobs.iter().any(|x| x.0 == blob::KIND_START) {
            done_at = Some(w.now - t0);
        }
        if let Some((_, d)) = w.cl[b].remotes.get(&ida).and_then(|r| r.nodes.get(&vimp_proto::NODE_HEALTH)) {
            worst_lag = worst_lag.max(v.wrapping_sub(d[0]) as u16);
        }
    });
    let done = done_at.expect("the resource came");
    assert!((2500..8000).contains(&done), "300 kB at 100 kB/s took {done} ms");
    let got = &w.cl[b].blobs;
    assert_eq!(got.len(), 3);
    assert_eq!(blob::read_file(&got[0].1).unwrap().1, "shared.lua");
    assert_eq!(blob::read_file(&got[1].1).unwrap().2, big);
    assert_eq!(blob::read_start(&got[2].1).map(|s| s.0), Some("map".into()));
    assert!(worst_lag <= 3, "Ana's node was {worst_lag} versions old at worst while Bea downloaded");
}

/// S4: broken and looted world objects are relayed and persisted for late joiners. An older game (HELLO_OBJECTS with no
/// OBJECTS_TRUE_BROKEN) is shown them, but its own reports are ignored: it reported objects that do not break.
#[test]
fn broken_world_objects_persist_for_late_joiners() {
    use vimp_proto::blob;
    let mut w = World::new(Conditions::PERFECT, 41);
    let a = w.add("Ana");
    w.run(400, |w| w.walk(a, at(10.0)));
    w.cl[a].send_blob(blob::KIND_HELLO_OBJECTS, &[blob::OBJECTS_TRUE_BROKEN]);
    w.run(300, |w| w.walk(a, at(10.0)));
    w.cl[a].send_blob(blob::KIND_OBJ_STATE, &blob::obj_state(0xCAFE_0001, [12.0, 0.0, 0.0], blob::OBJ_BROKEN, 0, 0));
    w.run(300, |w| w.walk(a, at(10.0)));
    assert_eq!(w.core.world_objects.len(), 1);
    // Late joiner Bea announces HELLO_OBJECTS and receives the broken object.
    let b = w.add("Bea");
    w.run(400, |w| {
        w.walk(a, at(10.0));
        w.walk(b, at(15.0));
    });
    w.cl[b].send_blob(blob::KIND_HELLO_OBJECTS, &[]);
    w.run(400, |w| {
        w.walk(a, at(10.0));
        w.walk(b, at(15.0));
    });
    let got: Vec<_> = w.cl[b]
        .blobs
        .iter()
        .filter(|(k, _)| *k == blob::KIND_OBJ_STATE)
        .filter_map(|(_, d)| blob::read_obj_state(d))
        .collect();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, 0xCAFE_0001);
    assert_eq!(got[0].2, blob::OBJ_BROKEN);
    // Bea's game is older: what it says is broken is not kept, nor sent to Ana.
    let refused = w.core.world_objects.refused;
    w.cl[b].send_blob(blob::KIND_OBJ_STATE, &blob::obj_state(0xCAFE_0002, [16.0, 0.0, 0.0], blob::OBJ_BROKEN, 0, 0));
    w.run(400, |w| {
        w.walk(a, at(10.0));
        w.walk(b, at(15.0));
    });
    assert_eq!(w.core.world_objects.len(), 1);
    assert_eq!(w.core.world_objects.refused, refused + 1);
    assert!(!w.cl[a].blobs.iter().any(|(k, d)| *k == blob::KIND_OBJ_STATE && blob::read_obj_state(d).is_some_and(|o| o.0 == 0xCAFE_0002)));
    assert!(w.core.log.iter().any(|l| l.contains("runs an older game, which reports objects that are not broken")));
}

/// S10: shared NPCs survive owner release / disconnect via KIND_OWNER handover.
#[test]
fn npc_handover_preserves_entity_when_owner_releases() {
    use vimp_proto::{blob, ENTITY_PED};
    let mut w = World::new(Conditions::PERFECT, 42);
    w.core.cfg.npc_sync = true;
    w.core.cfg.npc_handover = true;
    let a = w.add("Ana");
    let b = w.add("Bea");
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(20.0));
    });
    w.cl[a].send_blob(blob::KIND_HELLO_NPCS, &[]);
    w.cl[b].send_blob(blob::KIND_HELLO_NPCS, &[]);
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(20.0));
    });
    w.cl[a].claim(0x1001, ENTITY_PED);
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(20.0));
    });
    let npc = *w.cl[a].mine.get(&0x1001).expect("npc claimed");
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(20.0));
        w.cl[a].send_move(npc, at(10.0), w.now + w.skew[a]);
    });
    // Ana releases the NPC -> Bea takes over via KIND_OWNER instead of deletion.
    w.cl[a].send_blob(blob::KIND_NPC_RELEASE, &blob::npc_release(npc));
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(20.0));
    });
    let bea_id = w.cl[b].id.unwrap();
    assert_eq!(w.cl[b].owners.get(&npc).map(|o| o.0), Some(bea_id));
}

/// S13-S21: shared traffic and crime/robbery state sync to late joiners.
#[test]
fn traffic_and_crime_sync_end_to_end() {
    use vimp_proto::blob;
    let mut w = World::new(Conditions::PERFECT, 43);
    w.core.cfg.traffic_sync = true;
    w.core.cfg.parked_sync = true;
    w.core.cfg.traffic_handover = true;
    let a = w.add("Ana");
    w.run(400, |w| w.walk(a, at(0.0)));
    w.cl[a].send_blob(blob::KIND_HELLO_TRAFFIC, &[]);
    w.cl[a].send_blob(blob::KIND_HELLO_CRIME, &[]);
    w.run(400, |w| w.walk(a, at(0.0)));
    assert!(w.cl[a].blobs.iter().any(|(k, _)| *k == blob::KIND_HELLO_TRAFFIC));
    assert!(w.cl[a].blobs.iter().any(|(k, _)| *k == blob::KIND_HELLO_CRIME));
    w.cl[a].send_blob(blob::KIND_CRIME_EVENT, &blob::crime_event(blob::CRIME_REGISTER_LOOTED, 0x9999, [5.0, 5.0, 0.0], 1, 0));
    w.run(300, |w| w.walk(a, at(0.0)));
    assert_eq!(w.core.crime.len(), 1);
    let b = w.add("Bea");
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    w.cl[b].send_blob(blob::KIND_HELLO_CRIME, &[]);
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(5.0));
    });
    assert!(w.cl[b].blobs.iter().any(|(k, _)| *k == blob::KIND_CRIME_EVENT));
}

/// S32: 1-hour simulated soak test verifying bounded server counters and queues with all new subsystems active.
#[test]
fn soak_one_hour_keeps_counters_bounded() {
    use vimp_proto::blob;
    let mut w = World::new(Conditions::PERFECT, 44);
    let a = w.add("Ana");
    let b = w.add("Bea");
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(15.0));
    });
    w.cl[a].hello_net(blob::NET_BATCH | blob::NET_QUANT);
    w.cl[b].hello_net(blob::NET_BATCH | blob::NET_QUANT);
    w.cl[a].send_blob(blob::KIND_HELLO_OBJECTS, &[]);
    w.cl[b].send_blob(blob::KIND_HELLO_OBJECTS, &[]);
    w.cl[a].send_blob(blob::KIND_HELLO_CRIME, &[]);
    w.cl[b].send_blob(blob::KIND_HELLO_CRIME, &[]);
    // Advance 3600 simulated seconds in 60-second chunks (periodic heartbeats, objects, crime, poses).
    for min in 0..60u64 {
        w.run(1_000, |w| {
            let x = (min as f32) * 0.5;
            w.walk(a, at(x));
            w.walk(b, at(x + 15.0));
        });
        w.cl[a].send_blob(
            blob::KIND_OBJ_STATE,
            &blob::obj_state(0x1000 + min as u32, [min as f32 * 0.5, 0.0, 0.0], blob::OBJ_BROKEN, 0, 0),
        );
        w.cl[a].send_blob(
            blob::KIND_CRIME_EVENT,
            &blob::crime_event(blob::CRIME_ALARM, 0x2000 + min as u32, [min as f32 * 0.5, 0.0, 0.0], (min % 2) as u8, 0),
        );
        // Fast-forward 59 s in 15 s hops (< TIMEOUT_MS = 20 s) with keepalive ticks so neither player times out.
        for _ in 0..4 {
            w.now += 14_750;
            for i in [a, b] {
                let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 10_000 + (i + 1) as u16));
                w.core.on_datagram(addr, &vimp_proto::Msg::Ping { t: w.now }.encode(), w.now);
            }
            w.core.step(w.now);
            let _ = w.core.take_out();
        }
    }
    assert!(w.core.world_objects.len() <= vimp_server::world_objects::MAX_OBJECTS);
    assert!(w.core.crime.len() <= vimp_server::crime::MAX_CRIME_LOCS);
    assert_eq!(w.core.player_names().len(), 2);
}

/// Regression: an NPC handed over whose new owner stays silent falls back to the next NPC-capable player or is removed (not kept as owner=0 vehicle).
#[test]
fn npc_silent_handover_removes_when_no_one_reports() {
    use vimp_proto::{blob, ENTITY_PED};
    let mut w = World::new(Conditions::PERFECT, 45);
    w.core.cfg.npc_sync = true;
    w.core.cfg.npc_handover = true;
    let a = w.add("Ana");
    let b = w.add("Bea");
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(10.0));
    });
    w.cl[a].send_blob(blob::KIND_HELLO_NPCS, &[]);
    w.cl[b].send_blob(blob::KIND_HELLO_NPCS, &[]);
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(10.0));
    });
    w.cl[a].claim(0x1002, ENTITY_PED);
    w.run(400, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(10.0));
    });
    let npc = *w.cl[a].mine.get(&0x1002).unwrap();
    w.run(300, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(10.0));
        w.cl[a].send_move(npc, at(5.0), w.now + w.skew[a]);
    });
    // Ana leaves -> Bea gets handed the NPC, but Bea never sends poses for it -> after HANDOVER_MS it is cleanly removed.
    w.core.drop_player(w.cl[a].id.unwrap(), "left");
    w.run(3_000, |w| w.walk(b, at(10.0)));
    assert!(w.core.vehicle_owner(npc).is_none());
    assert!(w.core.log.iter().any(|l| l.starts_with(&format!("npc {npc}:")) && l.contains("sent no pose")), "{:?}", w.core.log);
}

/// Regression: shared traffic + parked cars expand the per-player vehicle claim quota past MAX_CLAIMS (16).
#[test]
fn traffic_claims_expand_vehicle_quota() {
    use vimp_proto::{blob, ENTITY_VEHICLE};
    let mut w = World::new(Conditions::PERFECT, 46);
    w.core.cfg.traffic_sync = true;
    w.core.cfg.parked_sync = true;
    let a = w.add("Ana");
    w.run(400, |w| w.walk(a, at(0.0)));
    w.cl[a].send_blob(blob::KIND_HELLO_TRAFFIC, &[]);
    w.run(400, |w| w.walk(a, at(0.0)));
    // Claim 22 vehicles (past MAX_CLAIMS = 16).
    for i in 1..=22u16 {
        w.cl[a].claim(0x5000 + i, ENTITY_VEHICLE);
    }
    w.run(800, |w| w.walk(a, at(0.0)));
    assert_eq!(w.cl[a].mine.len(), 22, "all 22 traffic/vehicle claims accepted");
}

/// basic-gamemode and spawnmanager run on the client, where no test starts them: their manifest loads and every
/// Lua file of theirs compiles.
#[test]
fn spawn_resources_load_and_compile() {
    use vimp_server::resources::Resource;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../server-data/resources");
    for (name, files) in [("basic-gamemode", &["config.lua", "client.lua"][..]), ("spawnmanager", &["client.lua"][..])] {
        Resource::load(name, &root.join(name)).unwrap();
        for f in files {
            let src = std::fs::read_to_string(root.join(name).join(f)).unwrap();
            mlua::Lua::new().load(&src).set_name(*f).into_function().unwrap_or_else(|e| panic!("{name}/{f}: {e}"));
        }
    }
}

/// Distance rates: how many of A's poses reach B (30 m away) and C (`far` m away) in 10 s, with C aiming at A or not.
fn poses_by_distance(far: f32, c_aims: bool) -> (usize, usize) {
    let cfg = Config::default();
    let mut w = World::with(cfg, Conditions { loss: 0.0, duplicate: 0.0, delay_ms: 20, jitter_ms: 0 }, 31);
    let (a, b, c) = (w.add("Ana"), w.add("Beto"), w.add("Caro"));
    let ida = w.id(a);
    // C comes into range (300 m) first: past it, up to 350 m, it keeps seeing A.
    w.run(3000, |w| {
        w.walk(a, at(0.0));
        w.walk(b, at(30.0));
        w.walk(c, at(far.min(290.0)));
    });
    let place = |w: &mut World| {
        w.walk(a, at(0.0));
        w.walk(b, at(30.0));
        w.walk(c, at(far));
    };
    w.run(1000, place);
    if c_aims {
        let idc = w.id(c);
        let mut d = 0xA2719263u64.to_le_bytes().to_vec();
        d.push(1);
        for v in [1.0f32, 0.0, 0.0] {
            d.extend(v.to_le_bytes());
        }
        w.cl[c].set_node(idc, vimp_proto::NODE_WEAPON, d);
        w.run(1000, place);
    }
    let (mut nb, mut nc, mut lb, mut lc) = (0, 0, None, None);
    w.run(10_000, |w| {
        place(w);
        let tb = w.cl[b].remotes.get(&ida).and_then(|r| r.timeline.last_t());
        let tc = w.cl[c].remotes.get(&ida).and_then(|r| r.timeline.last_t());
        if tb.is_some() && tb != lb {
            nb += 1;
            lb = tb;
        }
        if tc.is_some() && tc != lc {
            nc += 1;
            lc = tc;
        }
    });
    (nb, nc)
}

#[test]
fn far_players_get_fewer_poses_and_near_ones_all() {
    let (near, far) = poses_by_distance(200.0, false);
    let (_, edge) = poses_by_distance(320.0, false);
    let (_, aimed) = poses_by_distance(200.0, true);
    eprintln!("A's poses in 10 s (20 a second sent): 30 m {near}, 200 m {far}, 320 m {edge}, 200 m aiming at A {aimed}");
    assert!(near >= 190, "near: {near}");
    assert!((90..=110).contains(&far), "200 m: {far}");
    assert!((40..=60).contains(&edge), "320 m: {edge}");
    assert!(aimed >= 190, "aiming at A: {aimed}");
}

/// Streamed files: a game that started with the server's streamed files stays; one with another revision, or none, is
/// put out with a message to join from the launcher; one that never says (an older client) stays.
#[test]
fn streamed_files_are_checked_on_hello_stream() {
    use vimp_proto::{blob, sha256};
    let dir = std::env::temp_dir().join(format!("vimp-sim-stream-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("plaza/stream")).unwrap();
    std::fs::write(dir.join("plaza/stream/plaza_bench.zdr"), b"RSC8bench").unwrap();
    let cfg = Config::default();
    let mut w = World::with(cfg, Conditions::PERFECT, 53);
    w.core.set_client_resources(vec![vimp_server::ClientResource {
        name: "plaza".into(),
        files: vec![("plaza".into(), "maps/plaza.rmp".into(), b"MAPLOADER_WORLD 1\n".to_vec().into())],
        dir: dir.join("plaza"),
        ..Default::default()
    }]);
    let index = w.core.stream_index();
    let rev = index.revision.expect("the resource streams a file");
    assert!(index.list.contains("\"path\":\"plaza_bench.zdr\""));
    assert_eq!(index.by_hash[&sha256::sha256(b"RSC8bench")].1, 9);
    let (good, stale, none, old) = (w.add("Ana"), w.add("Beto"), w.add("Cata"), w.add("Dani"));
    w.cl[good].send_blob(blob::KIND_HELLO_STREAM, &rev);
    w.cl[stale].send_blob(blob::KIND_HELLO_STREAM, &[9u8; 32]);
    w.cl[none].send_blob(blob::KIND_HELLO_STREAM, &[]);
    w.run(2_000, |_| {});
    assert!(w.cl[good].refused.is_none());
    assert!(w.cl[old].refused.is_none(), "a client that never says HELLO_STREAM is let in");
    assert!(w.cl[stale].refused.as_deref().is_some_and(|r| r.contains("changed")), "{:?}", w.cl[stale].refused);
    assert!(w.cl[none].refused.as_deref().is_some_and(|r| r.contains("launcher")), "{:?}", w.cl[none].refused);
    assert_eq!(w.core.player_names().len(), 2);

    // A server whose resources stream nothing lists nothing and checks nobody.
    std::fs::create_dir_all(dir.join("plain")).unwrap();
    let mut off = World::new(Conditions::PERFECT, 54);
    off.core.set_client_resources(vec![vimp_server::ClientResource { name: "plain".into(), dir: dir.join("plain"), ..Default::default() }]);
    assert!(off.core.stream_index().revision.is_none());
    let x = off.add("Eva");
    off.cl[x].send_blob(blob::KIND_HELLO_STREAM, &[]);
    off.run(1_000, |_| {});
    assert!(off.cl[x].refused.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Streamed files changed while playing: a game that said HELLO_STREAM_LIVE is told the new revision (STREAM_CHANGED)
/// and stays when it says HELLO_STREAM again with it, or even with another; one that did not is told nothing and stays.
#[test]
fn changed_streamed_files_reach_live_games() {
    use vimp_proto::blob;
    let dir = std::env::temp_dir().join(format!("vimp-sim-stream-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("plaza/stream")).unwrap();
    std::fs::write(dir.join("plaza/stream/plaza_bench.zdr"), b"RSC8bench").unwrap();
    let plaza = || vimp_server::ClientResource { name: "plaza".into(), dir: dir.join("plaza"), ..Default::default() };
    let mut w = World::with(Config::default(), Conditions::PERFECT, 55);
    w.core.set_client_resources(vec![plaza()]);
    let rev = w.core.stream_index().revision.unwrap();
    let (live, old) = (w.add("Ana"), w.add("Beto"));
    for c in [live, old] {
        w.cl[c].send_blob(blob::KIND_HELLO_STREAM, &rev);
    }
    w.cl[live].send_blob(blob::KIND_HELLO_STREAM_LIVE, &[]);
    w.run(1_000, |_| {});
    // Another resource with a stream/ folder starts.
    std::fs::create_dir_all(dir.join("hotel/stream")).unwrap();
    std::fs::write(dir.join("hotel/stream/hotel.zdr"), b"RSC8hotel").unwrap();
    let hotel = vimp_server::ClientResource { name: "hotel".into(), dir: dir.join("hotel"), ..Default::default() };
    w.core.set_client_resources(vec![plaza(), hotel]);
    let rev2 = w.core.stream_index().revision.unwrap();
    assert_ne!(rev, rev2);
    w.run(1_000, |_| {});
    let told = |c: &Client| c.blobs.iter().filter(|(k, _)| *k == blob::KIND_STREAM_CHANGED).map(|(_, b)| b.clone()).collect::<Vec<_>>();
    assert_eq!(told(&w.cl[live]), vec![rev2.to_vec()]);
    assert!(told(&w.cl[old]).is_empty(), "a client that never said HELLO_STREAM_LIVE is told nothing");
    // It took them, and says so; a second HELLO_STREAM of another revision does not put it out either.
    w.cl[live].send_blob(blob::KIND_HELLO_STREAM, &rev2);
    w.cl[live].send_blob(blob::KIND_HELLO_STREAM, &[7u8; 32]);
    w.run(1_000, |_| {});
    assert!(w.cl[live].refused.is_none() && w.cl[old].refused.is_none());
    // Nothing streamed any more: an empty STREAM_CHANGED.
    w.core.set_client_resources(vec![]);
    w.run(1_000, |_| {});
    assert_eq!(told(&w.cl[live]).last().map(|b| b.is_empty()), Some(true));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Game files (integrity.rs): one game from another machine against a server, by hand.
struct Remote {
    core: Core,
    cl: Client,
    at: SocketAddr,
    now: u64,
}

impl Remote {
    fn new(cfg: Config, ip: [u8; 4]) -> Remote {
        let mut cl = Client::new("Ana");
        cl.session = 7; // a game that says its version: this server's own
        let mut r = Remote { core: Core::new(cfg), cl, at: SocketAddr::from((ip, 4000)), now: 0 };
        r.run(500);
        assert!(r.cl.id.is_some());
        r
    }

    fn run(&mut self, ms: u64) {
        let end = self.now + ms;
        while self.now < end {
            for b in self.cl.tick(self.now) {
                self.core.on_datagram(self.at, &b, self.now);
            }
            self.core.step(self.now);
            for (to, b) in self.core.take_out() {
                assert_eq!(to, self.at);
                self.cl.on_datagram(&b, self.now);
            }
            self.now += 10;
        }
    }

    /// As the client of 0.3.3: a HELLO_INTEGRITY that says nothing of what its report knows.
    fn report(&mut self, files: &[vimp_proto::blob::IntegrityFile]) {
        self.report_as(&[], files);
    }

    fn report_as(&mut self, hello: &[u8], files: &[vimp_proto::blob::IntegrityFile]) {
        use vimp_proto::blob;
        self.cl.send_blob(blob::KIND_HELLO_INTEGRITY, hello);
        self.run(200);
        assert!(self.cl.blobs.iter().any(|(k, _)| *k == blob::KIND_HELLO_INTEGRITY), "the server answers HELLO_INTEGRITY");
        self.cl.send_blob(blob::KIND_INTEGRITY, &blob::integrity(files));
        self.run(200);
    }

    fn release(&mut self, hash: u8) {
        use vimp_server::integrity::{hex, parse_sums};
        let wants = self.core.take_integrity_wants();
        assert_eq!(wants, vec![env!("CARGO_PKG_VERSION").to_string()], "the release the game says it is, asked once");
        let sums = format!("{0}  vimp.asi\n{0}  ViceHook.dll\n{0}  loader/xinput1_4.dll\n", hex(&[hash; 32]));
        self.core.set_official(&wants[0], parse_sums(&sums).unwrap());
        self.run(200);
    }
}

/// What the server did about a game it does not take. For now it puts nobody out (`integrity::PUTS_OUT`): the
/// player stays and the log says what would be refused. When it puts players out again, the text they read.
fn not_taken(r: &Remote) -> Option<String> {
    if vimp_server::integrity::PUTS_OUT {
        assert!(r.cl.refused.is_none() || r.core.player_names().is_empty());
        return r.cl.refused.clone();
    }
    assert!(r.cl.refused.is_none(), "nobody is put out for now: {:?}", r.cl.refused);
    assert_eq!(r.core.player_names().len(), 1, "the player stays");
    r.core.log.iter().rev().find(|l| l.contains("integrity: Ana") && l.contains("would be refused")).cloned()
}

fn game_files(extra: &[(u8, u8, &str)]) -> Vec<vimp_proto::blob::IntegrityFile> {
    use vimp_proto::blob::{IntegrityFile, FILE_LOADED, PLACE_GAME, PLACE_MODS};
    let mut v = vec![
        IntegrityFile { place: PLACE_MODS, flags: FILE_LOADED, sha256: [1; 32], name: "vimp.asi".into() },
        IntegrityFile { place: PLACE_MODS, flags: FILE_LOADED, sha256: [1; 32], name: "vicehook.dll".into() },
        IntegrityFile { place: PLACE_GAME, flags: FILE_LOADED, sha256: [1; 32], name: "xinput1_4.dll".into() },
        IntegrityFile { place: PLACE_GAME, flags: FILE_LOADED, sha256: [5; 32], name: "game.exe".into() },
    ];
    v.extend(extra.iter().map(|&(place, flags, name)| IntegrityFile { place, flags, sha256: [6; 32], name: name.into() }));
    v
}

#[test]
fn a_clean_game_stays_and_one_with_a_trainer_is_put_out() {
    use vimp_proto::blob::{FILE_LOADED, PLACE_MODS};
    let mut r = Remote::new(Config::default(), [203, 0, 113, 5]);
    r.report(&game_files(&[]));
    assert!(r.cl.refused.is_none(), "not judged before its release is known");
    r.release(1);
    assert!(r.cl.refused.is_none(), "{:?}", r.cl.refused);
    assert!(r.core.log.iter().any(|l| l.contains("integrity: Ana") && l.contains(" ok: ")), "{:?}", r.core.log);
    // The same report again asks nothing and changes nothing; long after the deadline it is still in.
    r.cl.send_blob(vimp_proto::blob::KIND_INTEGRITY, &vimp_proto::blob::integrity(&game_files(&[])));
    r.run(vimp_server::integrity::REPORT_MS + 5_000);
    assert!(r.core.take_integrity_wants().is_empty());
    assert_eq!(r.core.player_names().len(), 1);
    // A trainer is dropped into mods and loaded while playing: the next report puts the player out.
    r.cl.send_blob(vimp_proto::blob::KIND_INTEGRITY, &vimp_proto::blob::integrity(&game_files(&[(PLACE_MODS, FILE_LOADED, "trainer.asi")])));
    r.run(300);
    let said = not_taken(&r).expect("not taken");
    assert!(said.contains("mods\\trainer.asi"), "{said}");
}

/// What 0.3.3 got wrong: larp and its forks (VODKA) load the game images they prepare as unsigned DLLs from their
/// cache, and their own DLLs from folders under their own. The client of 0.3.3 reports those as "from elsewhere"
/// and the server of 0.3.3 put every such player out.
#[test]
fn a_game_on_larp_or_vodka_stays_with_the_client_of_0_3_3_and_with_one_that_knows_the_layer() {
    use vimp_proto::blob::{FILE_LOADED, FILE_SIGNED, INTEGRITY_LAYER, PLACE_GAME, PLACE_OTHER};
    let image = "larp-image-b99f876b74d4a77f.dll";
    // The client of 0.3.3 on larp: bin\larp.exe is "the game's folder", the rest is "elsewhere".
    let old = game_files(&[(PLACE_OTHER, FILE_LOADED, image), (PLACE_OTHER, FILE_LOADED, "amd_fidelityfx_upscaler_dx12.dll"), (PLACE_OTHER, FILE_LOADED | FILE_SIGNED, "d3d12core.dll")]);
    let mut r = Remote::new(Config::default(), [203, 0, 113, 5]);
    r.report(&old);
    r.release(1);
    r.run(vimp_server::integrity::REPORT_MS + 5_000);
    assert!(r.cl.refused.is_none(), "{:?}", r.cl.refused);
    assert_eq!(r.core.player_names().len(), 1);
    assert!(r.core.log.iter().any(|l| l.contains(" ok: ") && l.contains("not judged") && l.contains(image)), "the log names them: {:?}", r.core.log);

    // A client that says INTEGRITY_LAYER places them in the layer's folders, and bytes after its caps are not read.
    let new = game_files(&[(PLACE_GAME, FILE_LOADED, image), (PLACE_GAME, FILE_LOADED, "amd_fidelityfx_upscaler_dx12.dll"), (PLACE_GAME, FILE_LOADED | FILE_SIGNED, "d3d12core.dll")]);
    let mut r = Remote::new(Config::default(), [203, 0, 113, 5]);
    r.report_as(&[INTEGRITY_LAYER, 0], &new);
    r.release(1);
    assert!(r.cl.refused.is_none(), "{:?}", r.cl.refused);
    assert!(r.core.log.iter().any(|l| l.contains(" ok: ") && !l.contains("not judged")), "{:?}", r.core.log);
    // From such a client an unsigned DLL from elsewhere is one: put out.
    let mut injected = new.clone();
    injected.extend(game_files(&[(PLACE_OTHER, FILE_LOADED, "inject.dll")]).into_iter().skip(4));
    r.cl.send_blob(vimp_proto::blob::KIND_INTEGRITY, &vimp_proto::blob::integrity(&injected));
    r.run(300);
    assert!(not_taken(&r).is_some_and(|s| s.contains("inject.dll")), "{:?}", r.core.log);
}

#[test]
fn a_changed_client_is_put_out_unless_server_cfg_allows_it() {
    let mut r = Remote::new(Config::default(), [203, 0, 113, 5]);
    r.report(&game_files(&[]));
    r.release(2); // the release's files have another hash than this game's
    assert!(not_taken(&r).is_some_and(|s| s.contains("vimp.asi")), "{:?}", r.core.log);

    let (allowed, _) = vimp_server::integrity::parse_rules("vimp.asi ViceHook.dll xinput1_4.dll");
    let mut cfg = Config::default();
    cfg.integrity.allowed = allowed;
    let mut r = Remote::new(cfg, [203, 0, 113, 5]);
    r.report(&game_files(&[]));
    r.release(2);
    assert!(r.cl.refused.is_none() && not_taken(&r).is_none(), "{:?}", r.core.log);
}

#[test]
fn a_game_that_never_reports_is_put_out_but_not_on_the_server_s_own_machine() {
    let mut r = Remote::new(Config::default(), [203, 0, 113, 5]);
    r.run(vimp_server::integrity::REPORT_MS - 5_000);
    assert!(r.cl.refused.is_none());
    r.run(10_000);
    assert!(not_taken(&r).is_some_and(|s| s.contains("no report")), "{:?}", r.core.log);

    let mut r = Remote::new(Config::default(), [127, 0, 0, 1]);
    r.run(vimp_server::integrity::REPORT_MS + 10_000);
    assert!(r.cl.refused.is_none());
    assert!(r.core.log.iter().any(|l| l.contains("would be refused")), "{:?}", r.core.log);
    // A report that cannot be read is a refusal too.
    let mut r = Remote::new(Config::default(), [203, 0, 113, 5]);
    r.cl.send_blob(vimp_proto::blob::KIND_HELLO_INTEGRITY, &[]);
    r.run(200);
    r.cl.send_blob(vimp_proto::blob::KIND_INTEGRITY, &[9, 9, 9]);
    r.run(200);
    assert!(not_taken(&r).is_some_and(|s| s.contains("cannot be read")), "{:?}", r.core.log);
}

/// As the server ships for now: the game's own people, traffic and parked cars are not shared (HELLO_NPCS and
/// HELLO_TRAFFIC get no answer); players' vehicles still are. Handing over stays off.
#[test]
fn ambient_people_and_traffic_are_not_shared_by_default() {
    use vimp_proto::{blob, Item};
    let cfg = Config::default();
    assert!(!cfg.npc_sync && !cfg.npc_handover && !cfg.traffic_sync && !cfg.parked_sync && !cfg.traffic_handover);
    let mut core = Core::new(cfg);
    core.on_datagram(addr(1), &Msg::hello_with_session("Ana", "", "", 1), 0);
    let _ = core.take_out();
    let mut seq = 0u32;
    for kind in [blob::KIND_HELLO_NPCS, blob::KIND_HELLO_TRAFFIC, blob::KIND_HELLO_VEHICLES] {
        for item in blob::split(kind, &[]) {
            seq += 1;
            core.on_datagram(addr(1), &Msg::Rel { seq, item }.encode(), 10);
        }
    }
    core.step(50);
    let answered: Vec<u8> = core
        .take_out()
        .iter()
        .filter_map(|o| match Msg::decode(&o.1) {
            Some(Msg::Rel { item: Item::Blob { kind, .. }, .. }) => Some(kind),
            _ => None,
        })
        .collect();
    assert!(answered.contains(&blob::KIND_HELLO_VEHICLES), "players' vehicles are still shared");
    assert!(!answered.contains(&blob::KIND_HELLO_NPCS), "the game's own people are not shared");
    assert!(!answered.contains(&blob::KIND_HELLO_TRAFFIC), "the game's own traffic and parked cars are not shared");
}

#[test]
fn scoped_player_baseline_survives_the_first_snapshot_being_dropped_with_legacy_fallback() {
    use vimp_proto::{blob, Item, Moved};

    let mut core = Core::new(Config::default());
    let mut join = |node, name: &str| {
        core.on_datagram(addr(node), &Msg::Hello { version: vimp_proto::VERSION, name: name.into() }.encode(), 0);
        core.player_ids().into_iter().max().unwrap()
    };
    let source = join(1, "source");
    let observer_id = join(2, "observer");
    join(3, "legacy");
    let hello = blob::split(blob::KIND_HELLO_NET, &blob::hello_net(blob::NET_PLAYER_BASELINE, 0)).pop().unwrap();
    core.on_datagram(addr(2), &Msg::Rel { seq: 1, item: hello }.encode(), 10);

    let mut observer = Client::new("observer");
    observer.net_want = blob::NET_PLAYER_BASELINE;
    observer.id = Some(observer_id);
    for (_, b) in core.take_out().into_iter().filter(|(a, _)| *a == addr(2)) {
        observer.on_datagram(&b, 10);
    }

    core.on_datagram(addr(1), &Msg::Move { net: source, seq: 1, t: 20, pose: at(10.0) }.encode(), 20);
    core.step(50);
    let mut saw_baseline = false;
    let mut saw_legacy = false;
    let mut baseline_packet = None;
    for (to, b) in core.take_out() {
        match Msg::decode(&b) {
            Some(Msg::Rel { item: Item::PlayerBaseline { net, t, pose }, .. }) if net == source => {
                assert_eq!(to, addr(2), "legacy peers never get the new item");
                assert_eq!((t, pose.pos[0]), (20, 10.0));
                saw_baseline = true;
                baseline_packet = Some(b.clone());
            }
            Some(Msg::Rel { item: Item::Entity { net, .. }, .. }) if net == source && to == addr(3) => saw_legacy = true,
            _ => {}
        }
        if to == addr(2) && !matches!(Msg::decode(&b), Some(Msg::Snapshot { .. })) {
            observer.on_datagram(&b, 50);
        }
    }
    assert!(saw_baseline && saw_legacy);
    assert_eq!(observer.remotes[&source].timeline.nth(0), Some((20, at(10.0))));
    observer.on_datagram(&baseline_packet.unwrap(), 60);
    let moved = vec![
        Moved { net: source, t: 19, pose: at(1000.0) },
        Moved { net: source, t: 40, pose: at(12.0) },
    ];
    observer.on_datagram(&Msg::Snapshot { tick: 1, moved }.encode(), 70);
    let timeline = &observer.remotes[&source].timeline;
    assert_eq!(timeline.len(), 2, "a delayed pre-baseline pose and a repeated introduction do not change history");
    assert_eq!(timeline.nth(1), Some((40, at(12.0))));
}

/// Player numbers (uids.rs): the first license seen is uid:1, the next new one uid:2; a player who comes back keeps
/// theirs, also after a restart (player-ids.txt). kick and ban take uid:<n>, and ban takes one of someone who is gone.
#[test]
fn each_license_keeps_its_number_on_the_server() {
    use vimp_server::{admin, uids::Uids};
    let dir = std::env::temp_dir().join(format!("vimp-sim-uids-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(vimp_server::uids::FILE);
    let welcome = |core: &mut Core| match core.take_out().iter().find_map(|o| Msg::decode(&o.1)) {
        Some(Msg::Welcome { id, .. }) => id,
        m => panic!("{m:?}"),
    };
    let (ana, bea) = ("0123456789abcdef0123", "fedcba9876543210fedc");
    let mut core = Core::new(Config::default());
    core.set_uids(Uids::load(&file).unwrap());
    core.on_datagram(addr(1), &Msg::hello_with_key("Ana", ana), 0);
    let a = welcome(&mut core);
    core.on_datagram(addr(2), &Msg::hello_with_key("Bea", bea), 10);
    let b = welcome(&mut core);
    // No key, no license: no number.
    core.on_datagram(addr(3), &Msg::Hello { version: vimp_proto::VERSION, name: "Eva".into() }.encode(), 20);
    let e = welcome(&mut core);
    assert_eq!((core.player_uid(a), core.player_uid(b), core.player_uid(e)), (Some(1), Some(2), None));
    assert_eq!(core.player_by_uid(2), Some(b));
    assert!(core.log.iter().any(|l| l.contains("Bea is uid:2")), "{:?}", core.log);

    // kick takes uid:<n> of someone who is on.
    let said = admin::run(&mut core, &["kick".into(), "uid:2".into()], "console");
    assert!(said[0].contains("kicked Bea"), "{said:?}");
    assert_eq!(core.player_by_uid(2), None);
    assert!(admin::run(&mut core, &["kick".into(), "uid:9".into()], "console")[0].contains("no player"));

    // After a restart, from the file: Bea comes back under another session id and the same number.
    let mut core = Core::new(Config::default());
    core.set_uids(Uids::load(&file).unwrap());
    core.on_datagram(addr(5), &Msg::hello_with_key("Bea", bea), 0);
    let b2 = welcome(&mut core);
    assert_eq!(core.player_uid(b2), Some(2));
    // Ana is not on: ban uid:1 bans her license, and she is refused when she comes.
    let said = admin::run(&mut core, &["ban".into(), "uid:1".into(), "griefing".into()], "console");
    assert!(said[0].starts_with("banned"), "{said:?}");
    core.on_datagram(addr(6), &Msg::hello_with_key("Ana", ana), 100);
    assert!(matches!(core.take_out().iter().find_map(|o| Msg::decode(&o.1)), Some(Msg::Refuse { .. })));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `record` writes what a player's game sends (on foot, getting into its car, driving it, getting out) and a client
/// playing the file back (`vimp-bot --replay`) is seen by the others doing the same: its own car of the same model,
/// in the same seat, on the same path (2 m aside), with the same controls, 40 % loss on the way both times.
#[test]
fn a_recorded_drive_is_played_back_by_another_client_in_its_own_car() {
    use vimp_proto::rec::Recording;
    use vimp_proto::replay::Replay;
    use vimp_proto::{controls, read_controls, read_vehicle, vehicle, EVENT_ENTER_VEHICLE, EVENT_LEAVE_VEHICLE, NODE_CONTROLS, NODE_VEHICLE};
    let words = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
    let dir = std::env::temp_dir().join(format!("vimp-record-sim-{}", std::process::id()));
    let mut w = World::new(Conditions::bad(0.40), 23);
    w.core.set_record_dir(dir.clone());
    let (ana, eva) = (w.add("Ana"), w.add("Eva"));
    let ida = w.id(ana);
    const MODEL: u64 = 0xAB8A_9425_D879_B1C4;
    w.run(2000, |w| w.walk(ana, at(0.0)));
    w.cl[ana].claim(7, ENTITY_VEHICLE);
    w.run(2000, |w| w.walk(ana, at(0.0)));
    let car = *w.cl[ana].mine.get(&7).expect("Ana's car");
    w.cl[ana].set_node(car, NODE_APPEARANCE, appearance(MODEL, 0));
    w.cl[ana].set_node(ida, NODE_APPEARANCE, appearance(0xFBF1_DAE4_1545_B75D, 9)); // Jason
    w.run(1000, |w| w.walk(ana, at(0.0)));

    let said = vimp_server::admin::run(&mut w.core, &words(&format!("record {ida} drive one")), "console");
    assert!(said[0].starts_with("record: Ana"), "{said:?}");
    // On foot for a second, in, 4 s of driving along x at 10 m/s with the wheel turning, out.
    let path = |ms: u64| Pose { pos: [ms as f32 / 100.0, 5.0, 1.0], heading: 1.0, vel: [10.0, 0.0, 0.0], ..Pose::default() };
    w.run(1000, |w| w.walk(ana, at(0.0)));
    let l = w.local(ana);
    w.cl[ana].event(ida, EVENT_ENTER_VEHICLE, vehicle(car, -1), l);
    w.cl[ana].set_node(ida, NODE_VEHICLE, vehicle(car, -1));
    let t_in = w.now;
    w.run(4000, |w| {
        let t = w.now - t_in;
        if w.now % 50 == 0 {
            let l = w.local(ana);
            w.cl[ana].send_vehicle_move(car, path(t), l);
            w.cl[ana].send_move(ida, Pose { flags: vimp_proto::F_VEHICLE, ..path(t) }, l);
            // The wheel a quarter further each second (a node goes only when it changes).
            w.cl[ana].set_node(car, NODE_CONTROLS, controls((t / 1000) as f32 / 4.0, 1.0, 0.0, 0.0));
        }
    });
    let l = w.local(ana);
    w.cl[ana].event(ida, EVENT_LEAVE_VEHICLE, car.to_le_bytes().to_vec(), l);
    w.cl[ana].set_node(ida, NODE_VEHICLE, vehicle(0, 0));
    w.run(1000, |w| w.walk(ana, at(41.0)));
    let said = vimp_server::admin::run(&mut w.core, &words("record stop"), "console");
    assert!(said[0].starts_with(&format!("record: stopped player {ida}")), "{said:?}");

    let text = std::fs::read_to_string(dir.join("drive_one.vrec")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let rec = Recording::parse(&text).expect("a recording");
    assert_eq!(rec.player, ida);
    // Ana leaves; a bot plays her recording 2 m aside.
    for _ in 0..8 {
        let bye = w.cl[ana].bye();
        w.net.send(w.now, ana + 1, SERVER, bye);
    }
    w.dead[ana] = true;
    let bot = w.add("Bot");
    let mut play = Replay::new(rec, [0.0, 2.0]);
    play.player_model = Some(0x32ED_CFD0_1740_03E8);
    assert_eq!(play.vehicles(), 1);
    let (mut seen_car, mut seated, mut steer, mut aside) = (None, false, Vec::new(), Vec::new());
    w.run(12_000, |w| {
        let l = w.local(bot);
        play.step(&mut w.cl[bot], l);
        let idb = w.cl[bot].id.unwrap();
        let mycar = w.cl[bot].mine.get(&0x5200).copied();
        if let Some(c) = mycar.and_then(|c| w.cl[eva].remotes.get(&c)) {
            seen_car = Some(read_appearance(&c.nodes.get(&NODE_APPEARANCE).map(|n| n.1.clone()).unwrap_or_default()).map(|a| a.0));
            if let Some(n) = c.nodes.get(&NODE_CONTROLS) {
                steer.push(read_controls(&n.1).unwrap()[0]);
            }
            if let Some(p) = c.timeline.last_t().and_then(|t| c.timeline.at(t)) {
                aside.push(p.pos[1]);
            }
        }
        if let Some(n) = w.cl[eva].remotes.get(&idb).and_then(|r| r.nodes.get(&NODE_VEHICLE)) {
            seated |= read_vehicle(&n.1).is_some_and(|v| Some(v.0) == mycar && v.1 == -1);
        }
    });
    assert_eq!(seen_car, Some(Some(MODEL)), "Eva sees the bot's car with Ana's model");
    assert!(seated, "Eva sees the bot in the driver's seat of its own car");
    let idb = w.id(bot);
    let shown = w.cl[eva].remotes[&idb].nodes.get(&NODE_APPEARANCE).and_then(|n| read_appearance(&n.1));
    assert_eq!(shown, Some((0x32ED_CFD0_1740_03E8, 0)), "the bot keeps its own model");
    assert!(steer.iter().any(|s| *s > 0.7), "the wheel turned as Ana turned it: {:?}", steer.last());
    assert!(!aside.is_empty() && aside.iter().all(|y| (y - 7.0).abs() < 1e-3), "the car drives 2 m aside of Ana's path");
    assert!(play.rounds >= 1, "it started over after the end");
}

/// `/record` in the chat records whoever typed it, `/record stop` ends it, and a recording ends when its player
/// leaves; a file name cannot leave the recordings folder.
#[test]
fn record_from_the_chat_is_of_who_typed_it_and_ends_when_they_leave() {
    use vimp_server::admin::{run, run_from};
    let words = |s: &str| s.split(' ').filter(|w| !w.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let dir = std::env::temp_dir().join(format!("vimp-record-chat-{}", std::process::id()));
    let mut w = World::new(Conditions::bad(0.0), 3);
    w.core.set_record_dir(dir.clone());
    let (ana, beto) = (w.add("Ana"), w.add("Beto"));
    let (ida, idb) = (w.id(ana), w.id(beto));
    assert!(run_from(&mut w.core, &words("record ../../x"), "Ana", ida)[0].contains("______x.vrec"));
    // Different input can resolve to the same file. Neither an active nor a completed
    // recording may be replaced, even by another player or through the console.
    let collision = "recordings/______x.vrec already exists";
    assert!(run_from(&mut w.core, &words("record ______x.vrec"), "Beto", idb)[0].contains(collision));
    assert_eq!(w.core.recording_players(), vec![ida]);
    assert!(run_from(&mut w.core, &words("record"), "Ana", ida)[0].contains("is already being recorded"));
    assert!(run_from(&mut w.core, &words("record stop"), "Ana", ida)[0].starts_with(&format!("record: stopped player {ida}")));
    let path = dir.join("______x.vrec");
    let saved = std::fs::read(&path).unwrap();
    assert!(!saved.is_empty());
    assert!(run(&mut w.core, &words(&format!("record {idb} ______x")), "console")[0].contains(collision));
    assert_eq!(std::fs::read(&path).unwrap(), saved);
    assert_eq!(run(&mut w.core, &words("record stop"), "console"), vec!["nobody is being recorded"]);
    assert_eq!(run(&mut w.core, &words("record"), "console").len(), 1, "usage");
    assert!(run(&mut w.core, &words(&format!("record {idb} beto")), "console")[0].starts_with("record: Beto"));
    assert!(run(&mut w.core, &words("record list"), "console")[0].contains("beto.vrec"));
    for _ in 0..8 {
        let bye = w.cl[beto].bye();
        w.net.send(w.now, beto + 1, SERVER, bye);
    }
    w.dead[beto] = true;
    w.run(2000, |_| {});
    assert_eq!(w.core.recording_players(), Vec::<u16>::new(), "Beto left: his recording ended");
    let list = run(&mut w.core, &words("record list"), "console");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(list, vec![format!("in {}: ______x.vrec, beto.vrec", dir.display())]);
}
