//! The bridge against the real server, in memory: a fake PS5 on one side (SXB1 datagrams made and read here), a
//! PC client on the other. What a PS5 player and a PC player see of each other, checked.

use std::net::SocketAddr;

use vimp_proto::client::Client;
use vimp_proto::{
    blob, read_appearance, read_vehicle, Pose, ENTITY_PLAYER, ENTITY_VEHICLE, NODE_APPEARANCE, NODE_IDENTITY, NODE_VEHICLE,
};
use vimp_ps5_bridge::bridge::Bridge;
use vimp_ps5_bridge::sxb1::{self, flags, pad, State, NO_SEAT};
use vimp_server::{Config, Core, ScriptIn};

const PED: u64 = 0x32ED_CFD0_1740_03E8;
const CAR: u64 = 0x0000_0001_B2E6_A1C4;

fn addr(n: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 20_000 + n))
}

struct World {
    core: Core,
    bridge: Bridge,
    pc: Client,
    now: u64,
    /// What the bridge sent the fake PS5.
    to_ps5: Vec<Vec<u8>>,
    script_in: Vec<ScriptIn>,
}

impl World {
    fn new() -> World {
        let mut bridge = Bridge::new("Tester", Some("ps5test0123456789abcdef".into()));
        bridge.label = "test server".into();
        World { core: Core::new(Config::default()), bridge, pc: Client::new("Pc"), now: 1000, to_ps5: Vec::new(), script_in: Vec::new() }
    }

    /// 10 ms: the server, the bridge and the PC client, datagrams delivered at once.
    fn frame(&mut self) {
        let now = self.now;
        self.core.poll(now);
        if now % 50 == 0 {
            self.core.step(now);
        }
        for (to, b) in self.core.take_out() {
            if to == addr(1) {
                self.bridge.from_server(&b, now);
            } else if to == addr(2) {
                self.pc.on_datagram(&b, now);
            }
        }
        self.script_in.extend(self.core.take_script_in());
        let out = self.bridge.tick(now);
        for b in out.server {
            self.core.on_datagram(addr(1), &b, now);
        }
        self.to_ps5.extend(out.ps5);
        for b in self.pc.tick(now) {
            self.core.on_datagram(addr(2), &b, now);
        }
        self.now += 10;
    }

    fn run(&mut self, ms: u64, mut f: impl FnMut(&mut World)) {
        let end = self.now + ms;
        while self.now < end {
            f(self);
            self.frame();
        }
    }

    fn ps5_says(&mut self, s: &State) {
        let mut b = sxb1::header(sxb1::T_STATE);
        s.put(&mut b);
        assert!(self.bridge.from_ps5(&b, self.now));
    }

    fn ps5_pad(&mut self, buttons: u32) {
        let mut b = sxb1::header(sxb1::T_PAD);
        b.extend_from_slice(&buttons.to_le_bytes());
        assert!(self.bridge.from_ps5(&b, self.now));
    }

    /// The PEERs the PS5 was sent: (id, name, state).
    fn peers(&self) -> Vec<(u32, String, State)> {
        self.to_ps5
            .iter()
            .filter_map(|d| sxb1::split(d).filter(|x| x.0 == sxb1::T_PEER).map(|x| x.1))
            .map(|b| {
                let n = b[8] as usize;
                (u32::from_le_bytes(b[..4].try_into().unwrap()), String::from_utf8_lossy(&b[9..9 + n]).into_owned(), State::read(&b[9 + n..]).unwrap())
            })
            .collect()
    }

    fn of_type(&self, t: u8) -> Vec<&[u8]> {
        self.to_ps5.iter().filter_map(|d| sxb1::split(d).filter(|x| x.0 == t).map(|x| x.1)).collect()
    }

    /// The PS5 player as the PC client knows it: (net, its remote).
    fn ps5_on_pc(&self) -> Option<(u16, &vimp_proto::client::Remote)> {
        self.pc
            .remotes
            .iter()
            .find(|(_, r)| r.kind == ENTITY_PLAYER && r.nodes.get(&NODE_IDENTITY).is_some_and(|n| n.1 == b"Tester [PS5]"))
            .map(|(&n, r)| (n, r))
    }
}

fn joined() -> World {
    let mut w = World::new();
    w.run(1500, |_| {});
    assert!(w.bridge.cl.id.is_some(), "the bridge was not welcomed");
    assert!(w.pc.id.is_some(), "the PC client was not welcomed");
    w.pc.send_blob(blob::KIND_HELLO_CHAT, &[]);
    w
}

fn on_foot(x: f32, heading_deg: f32) -> State {
    State {
        pos: [x, 50.0, 10.0],
        heading_deg,
        speed: 1.5,
        vel: [1.5, 0.0, 0.0],
        health: 180,
        flags: flags::WALKING,
        ped_model: PED,
        ..Default::default()
    }
}

#[test]
fn the_server_knows_a_ps5_player_and_owes_it_no_file_report() {
    let w = joined();
    let me = w.bridge.cl.id.unwrap();
    assert!(w.core.log.iter().any(|l| l.contains("platform:") && l.contains("plays on ps5") && l.contains("vimp-ps5-bridge")), "{:#?}", w.core.log);
    let state = w.script_in.iter().find_map(|e| match e {
        ScriptIn::State { from, bag, key, value } if *from == me && key == "platform" => Some((bag.clone(), value.clone())),
        _ => None,
    });
    assert_eq!(state, Some((format!("player:{me}"), b"\xa3ps5".to_vec())));
    // Past the time a PC game has to report its files: the PC client is in the log (it sent none), the PS5 is not.
    let mut w = w;
    w.run(vimp_server::integrity::REPORT_MS + 5000, |_| {});
    let late: Vec<&String> = w.core.log.iter().filter(|l| l.contains("sent no report of its files")).collect();
    assert!(late.iter().any(|l| l.contains("Pc")), "{late:?}");
    assert!(!late.iter().any(|l| l.contains("Tester")), "{late:?}");
}

#[test]
fn the_pc_sees_the_ps5_player_walk_and_the_ps5_sees_the_pc_player() {
    let mut w = joined();
    let pc_id = w.pc.id.unwrap();
    let mut x = 0.0;
    w.run(2000, |w| {
        if w.now % 30 == 0 {
            x += 0.05;
            let s = on_foot(x, 90.0);
            w.ps5_says(&s);
        }
        if w.now % 50 == 0 {
            let (id, now) = (pc_id, w.now);
            w.pc.send_move(id, Pose { pos: [5.0, 60.0, 10.0], heading: std::f32::consts::PI, vel: [0.0; 3], flags: 2, rot: [0.0; 2], spin: None }, now);
            w.pc.set_node(id, NODE_APPEARANCE, vimp_proto::appearance(PED, 0));
        }
    });
    // PS5 -> PC: its name with the tag, its model, its place, its heading in radians and its gait.
    let (_, r) = w.ps5_on_pc().expect("the PC client knows the PS5 player");
    assert_eq!(r.nodes.get(&NODE_APPEARANCE).and_then(|n| read_appearance(&n.1)).map(|a| a.0), Some(PED));
    let t = r.timeline.last_t().unwrap();
    let p = r.timeline.at(t).unwrap();
    assert!((p.pos[0] - x).abs() < 0.5 && (p.pos[1] - 50.0).abs() < 0.01, "{p:?}");
    assert!((p.heading - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "heading {}", p.heading);
    assert_eq!(p.flags & vimp_proto::GAIT_MASK, 1);
    // PC -> PS5: a PEER of the PC player, its heading in degrees, running.
    let peers = w.peers();
    let (id, name, s) = peers.iter().rev().find(|p| p.1 == "Pc").expect("a PEER of the PC player");
    assert_eq!(*id, pc_id as u32);
    assert_eq!(name, "Pc");
    assert_eq!(s.ped_model, PED);
    assert!((s.pos[0] - 5.0).abs() < 0.01 && (s.heading_deg - 180.0).abs() < 0.01, "{s:?}");
    assert_ne!(s.flags & flags::RUNNING, 0);
    assert_eq!(s.seat, NO_SEAT);
    // The status line: joined, our id, two players.
    let st = w.of_type(sxb1::T_STATUS);
    let last = st.last().unwrap();
    assert_eq!(last[0], 1);
    assert_eq!(u32::from_le_bytes(last[1..5].try_into().unwrap()), w.bridge.cl.id.unwrap() as u32);
    assert_eq!(u16::from_le_bytes([last[9], last[10]]), 2);
}

#[test]
fn chat_goes_both_ways_through_the_ps5_keyboard() {
    let mut w = joined();
    w.ps5_says(&on_foot(0.0, 0.0));
    w.run(300, |_| {});
    w.pc.send_blob(blob::KIND_CHAT, b"hola desde el PC");
    w.run(500, |w| {
        if w.now % 100 == 0 {
            let s = on_foot(0.0, 0.0);
            w.ps5_says(&s);
        }
    });
    let notes: Vec<String> = w.of_type(sxb1::T_NOTIFY).iter().map(|b| String::from_utf8_lossy(&b[3..3 + b[2] as usize]).into_owned()).collect();
    assert!(notes.iter().any(|n| n == "Pc: hola desde el PC"), "{notes:?}");
    assert!(w.bridge.chat.iter().any(|n| n == "Pc: hola desde el PC"), "the companion page's chat: {:?}", w.bridge.chat);
    // A line from the companion page reaches the PC too.
    assert!(w.bridge.say("desde el celular"));

    // L1 + Right opens the keyboard (CMD CAPTURE with a title); what is typed is said in the chat.
    w.ps5_pad(pad::L1);
    w.ps5_pad(pad::L1 | pad::RIGHT);
    let cmds = w.bridge.tick(w.now).ps5;
    assert!(cmds.iter().any(|d| sxb1::split(d).is_some_and(|(t, b)| t == sxb1::T_CMD && b[..3] == [sxb1::CMD_CAPTURE, 1, 1])), "no keyboard asked");
    let mut text = sxb1::header(sxb1::T_TEXT);
    text.extend_from_slice(&[1, 9]);
    text.extend_from_slice(b"hola [PC]");
    assert!(w.bridge.from_ps5(&text, w.now));
    w.run(500, |_| {});
    let lines: Vec<(u16, String, String)> = w.pc.blobs.iter().filter(|b| b.0 == blob::KIND_CHAT).filter_map(|b| blob::read_chat(&b.1)).collect();
    assert!(lines.iter().any(|l| l.1 == "Tester [PS5]" && l.2 == "hola [PC]"), "{lines:?}");
    assert!(lines.iter().any(|l| l.1 == "Tester [PS5]" && l.2 == "desde el celular"), "{lines:?}");
}

#[test]
fn a_car_the_ps5_drives_is_a_car_on_the_pc_and_goes_with_it() {
    let mut w = joined();
    let mut x = 0.0;
    let drive = |x: f32| State {
        pos: [x, 50.0, 10.0],
        heading_deg: 90.0,
        speed: 10.0,
        vel: [10.0, 0.0, 0.0],
        health: 200,
        flags: flags::IN_VEHICLE | flags::DRIVER,
        ped_model: PED,
        vehicle_model: CAR,
        seat: -1,
        pitch_deg: 2.0,
        ..Default::default()
    };
    w.run(1500, |w| {
        if w.now % 30 == 0 {
            x += 0.3;
            w.ps5_says(&drive(x));
        }
    });
    let (_, me) = w.ps5_on_pc().expect("the PC client knows the PS5 player");
    let (car, seat) = me.nodes.get(&NODE_VEHICLE).and_then(|n| read_vehicle(&n.1)).expect("a VEHICLE node");
    assert_ne!(car, 0);
    assert_eq!(seat, -1);
    let v = w.pc.remotes.get(&car).expect("the PC client knows the car");
    assert_eq!(v.kind, ENTITY_VEHICLE);
    assert_eq!(v.nodes.get(&NODE_APPEARANCE).and_then(|n| read_appearance(&n.1)).map(|a| a.0), Some(CAR));
    let p = v.timeline.at(v.timeline.last_t().unwrap()).unwrap();
    assert!((p.pos[0] - x).abs() < 1.5 && (p.rot[0] - 2f32.to_radians()).abs() < 1e-3, "{p:?}");

    // Out of the car: the PC is told, and the car goes.
    w.run(1000, |w| {
        if w.now % 30 == 0 {
            let s = on_foot(x, 90.0);
            w.ps5_says(&s);
        }
    });
    let (_, me) = w.ps5_on_pc().unwrap();
    assert_eq!(me.nodes.get(&NODE_VEHICLE).and_then(|n| read_vehicle(&n.1)).map(|v| v.0), Some(0));
    assert!(!w.pc.remotes.contains_key(&car), "the car stayed on the PC");
}

#[test]
fn the_ps5_is_told_when_a_pc_player_leaves() {
    let mut w = joined();
    let pc_id = w.pc.id.unwrap();
    w.run(1000, |w| {
        if w.now % 50 == 0 {
            let s = on_foot(0.0, 0.0);
            w.ps5_says(&s);
            let (id, now) = (pc_id, w.now);
            w.pc.send_move(id, Pose { pos: [5.0, 60.0, 10.0], ..Default::default() }, now);
            w.pc.set_node(id, NODE_APPEARANCE, vimp_proto::appearance(PED, 0));
        }
    });
    assert!(w.peers().iter().any(|p| p.0 == pc_id as u32));
    let bye = w.pc.bye();
    w.core.on_datagram(addr(2), &bye, w.now);
    w.run(1000, |w| {
        if w.now % 50 == 0 {
            let s = on_foot(0.0, 0.0);
            w.ps5_says(&s);
        }
    });
    assert!(w.of_type(sxb1::T_LEFT).iter().any(|b| u32::from_le_bytes(b[..4].try_into().unwrap()) == pc_id as u32), "no LEFT");
}
