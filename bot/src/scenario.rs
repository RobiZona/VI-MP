//! `--scenario car --for <player>`: a scripted second player for tests with one game (tools/test-bot-car.ps1).
//!
//! The bot joins, waits for the player named `--for`, claims a car 8 m east of them, asks for its wheel, gets in
//! and drives it for `--drive` seconds along a line (back and forth, 20 m) or a circle (10 m), sending known
//! pitch and roll (radians, 4 s each): 0/0, -0.05/0, +0.05/0, 0/-0.05, 0/+0.05, so the game's
//! "car N: rot sent p/r/y ... vs shown ..." lines can be checked against them. Then it stops, gets out and lets
//! the wheel go (the server may hand the car over), walks off, and starts over from the same address with a new
//! session number (as a game that joins again does), stands 10 s and says bye.
//!
//! Every step prints one line starting with "scenario:", with the time since the start in seconds.

use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use vimp_proto::client::Client;
use vimp_proto::{
    appearance, vehicle, Pose, ENTITY_VEHICLE, EVENT_ENTER_VEHICLE, EVENT_LEAVE_VEHICLE, F_VEHICLE, NODE_APPEARANCE,
    NODE_IDENTITY, NODE_VEHICLE,
};

pub struct Scenario {
    pub server: SocketAddr,
    pub name: String,
    pub target: String,
    pub path: String,
    pub drive_s: u64,
    /// Metres a second along the line or the circle (5 by default); `--path park` stands still.
    pub speed: f32,
    pub ped_model: u64,
    pub car_model: u64,
    /// Give up waiting for the player after this many seconds.
    pub wait_s: u64,
}

/// The pitch and roll sent, 4 s each, in a loop.
pub const ROTS: [[f32; 2]; 5] = [[0.0, 0.0], [-0.05, 0.0], [0.05, 0.0], [0.0, -0.05], [0.0, 0.05]];

/// The car's pose `t` seconds into the drive, from `c` (the start).
pub fn drive_pose(c: [f32; 3], path: &str, t: f32) -> Pose {
    drive_pose_at(c, path, t, 5.0)
}

/// As `drive_pose`, at `speed` m/s; `park`: standing at the start, heading north, engine on (the wheel held).
pub fn drive_pose_at(c: [f32; 3], path: &str, t: f32, speed: f32) -> Pose {
    if path == "park" {
        return Pose { pos: c, heading: 0.0, vel: [0.0; 3], flags: F_VEHICLE, rot: [0.0; 2], spin: None };
    }
    let (pos, vel) = if path == "circle" {
        let r = 10.0f32;
        let w = speed / r;
        let a = w * t;
        ([c[0] + r * a.cos() - r, c[1] + r * a.sin(), c[2]], [-r * w * a.sin(), r * w * a.cos(), 0.0])
    } else {
        // 20 m east and back.
        let s = speed;
        let k = (t * s) % 40.0;
        let (x, v) = if k < 20.0 { (k, s) } else { (40.0 - k, -s) };
        ([c[0] + x, c[1], c[2]], [v, 0.0, 0.0])
    };
    let heading = vimp_bot::synctest::heading_of(vel[0], vel[1]);  // radians, as the game's: 0 north, counter-clockwise
    let rot = if speed < 4.0 { [0.0; 2] } else { ROTS[((t / 4.0) as usize) % ROTS.len()] };
    Pose { pos, heading, vel, flags: F_VEHICLE, rot, spin: None }
}

struct Net {
    sock: UdpSocket,
    server: SocketAddr,
    buf: [u8; 1500],
}

impl Net {
    fn pump(&mut self, cl: &mut Client, now: u64) {
        while let Ok((n, _)) = self.sock.recv_from(&mut self.buf) {
            cl.on_datagram(&self.buf[..n], now);
        }
        for d in cl.tick(now) {
            let _ = self.sock.send_to(&d, self.server);
        }
    }
}

fn find(cl: &Client, target: &str) -> Option<(u16, Pose)> {
    cl.remotes.iter().find_map(|(&id, r)| {
        let name = r.nodes.get(&NODE_IDENTITY).map(|(_, d)| String::from_utf8_lossy(d).to_string())?;
        if name != target {
            return None;
        }
        let t = r.timeline.last_t()?;
        Some((id, r.timeline.at(t)?))
    })
}

fn new_client(name: &str) -> Client {
    let mut cl = Client::new(name);
    cl.key = Some(format!("bot{}", name.bytes().map(|b| format!("{b:02x}")).collect::<String>()).chars().chain("0".repeat(16).chars()).take(64).collect());
    cl
}

/// Runs the scenario; the process exit code: 0 all steps done, 1 a step timed out (printed).
pub fn run(s: Scenario) -> i32 {
    let sock = UdpSocket::bind("0.0.0.0:0").expect("socket");
    sock.set_nonblocking(true).expect("nonblocking");
    let mut net = Net { sock, server: s.server, buf: [0u8; 1500] };
    let start = Instant::now();
    let ms = || start.elapsed().as_millis() as u64;
    let say = |m: String| println!("scenario: {:.1} s {m}", start.elapsed().as_secs_f32());
    let step = Duration::from_millis(50);
    let mut cl = new_client(&s.name);

    // 1. In.
    let until = |limit_s: u64, t0: u64, now: u64| now - t0 > limit_s * 1000;
    let t0 = ms();
    while cl.id.is_none() {
        let now = ms();
        net.pump(&mut cl, now);
        if let Some(r) = &cl.refused {
            say(format!("FAIL refused: {r}"));
            return 1;
        }
        if until(15, t0, now) {
            say("FAIL no welcome in 15 s".into());
            return 1;
        }
        std::thread::sleep(step);
    }
    let me = cl.id.unwrap();
    say(format!("welcome, id {me} (session {:016X})", cl.session));
    cl.set_node(me, NODE_APPEARANCE, appearance(s.ped_model, 0));
    cl.hello_vehicles();

    // 2. The player.
    let t0 = ms();
    let (pid, ppose) = loop {
        let now = ms();
        net.pump(&mut cl, now);
        if let Some(f) = find(&cl, &s.target) {
            break f;
        }
        if until(s.wait_s, t0, now) {
            let seen: Vec<String> = cl
                .remotes
                .iter()
                .map(|(id, r)| {
                    let n = r.nodes.get(&NODE_IDENTITY).map(|(_, d)| String::from_utf8_lossy(d).to_string());
                    format!("#{id} {n:?} pose {}", r.timeline.last_t().is_some())
                })
                .collect();
            say(format!("FAIL no player named {} in {} s (seen: {})", s.target, s.wait_s, seen.join(", ")));
            return 1;
        }
        std::thread::sleep(step);
    };
    let c = [ppose.pos[0] + 8.0, ppose.pos[1], ppose.pos[2]];
    say(format!("found {} (id {pid}) at {:.1},{:.1},{:.1}; the car starts at {:.1},{:.1},{:.1}", s.target,
        ppose.pos[0], ppose.pos[1], ppose.pos[2], c[0], c[1], c[2]));
    let standing = Pose { pos: [c[0], c[1] - 2.0, c[2]], ..Pose::default() };

    // 3. The car: claimed, its model said, the wheel asked for.
    cl.claim(1, ENTITY_VEHICLE);
    let t0 = ms();
    let car = loop {
        let now = ms();
        cl.send_move(me, standing, now);
        net.pump(&mut cl, now);
        if let Some(&n) = cl.mine.get(&1) {
            break n;
        }
        if until(10, t0, now) {
            say("FAIL the server gave the car no id in 10 s".into());
            return 1;
        }
        std::thread::sleep(step);
    };
    cl.set_node(car, NODE_APPEARANCE, appearance(s.car_model, 0));
    say(format!("car {car} announced, model 0x{:016X}", s.car_model));
    // Stand by it 3 s (the game makes its copy), then the wheel.
    let t0 = ms();
    while !until(3, t0, ms()) {
        let now = ms();
        cl.send_move(me, standing, now);
        cl.send_vehicle_move(car, Pose { pos: c, heading: 0.0, ..Pose::default() }, now);
        net.pump(&mut cl, now);
        std::thread::sleep(step);
    }
    cl.request_seat(car, -1, true);
    let now = ms();
    cl.event(me, EVENT_ENTER_VEHICLE, vehicle(car, -1), now);
    cl.set_node(me, NODE_VEHICLE, vehicle(car, -1));
    say(format!("in car {car}, seat -1 (asked the server for the wheel)"));

    // 4. Drive.
    let t0 = ms();
    let mut last_rot = usize::MAX;
    say(format!("driving {} s along a {}", s.drive_s, s.path));
    while !until(s.drive_s, t0, ms()) {
        let now = ms();
        let t = (now - t0) as f32 / 1000.0;
        let p = drive_pose_at(c, &s.path, t, s.speed);
        let k = ((t / 4.0) as usize) % ROTS.len();
        if k != last_rot {
            last_rot = k;
            say(format!("rot sent p/r {:.3}/{:.3} (heading {:.3})", p.rot[0], p.rot[1], p.heading));
        }
        cl.send_vehicle_move(car, p, now);
        cl.send_move(me, Pose { flags: F_VEHICLE, rot: [0.0; 2], ..p }, now);
        net.pump(&mut cl, now);
        std::thread::sleep(step);
    }
    let owner = cl.owners.get(&car).map(|o| o.0).unwrap_or(me);  // told only when it changes: ours until then
    say(format!("drove; car {car}'s owner #{owner}, its wheel held by {:?} as the server says", cl.seats.get(&(car, -1))));

    // 5. Out: the wheel let go; the car stays where it stopped.
    let stop = drive_pose_at(c, &s.path, s.drive_s as f32, s.speed);
    let now = ms();
    cl.event(me, EVENT_LEAVE_VEHICLE, vehicle(car, -1), now);
    cl.set_node(me, NODE_VEHICLE, vehicle(0, 0));
    cl.request_seat(car, -1, false);
    say(format!("out of car {car} at {:.1},{:.1},{:.1}", stop.pos[0], stop.pos[1], stop.pos[2]));
    let off = Pose { pos: [stop.pos[0], stop.pos[1] - 4.0, stop.pos[2]], ..Pose::default() };
    let t0 = ms();
    while !until(8, t0, ms()) {
        let now = ms();
        cl.send_move(me, off, now);
        if cl.driving.contains_key(&car) || cl.mine.values().any(|&n| n == car) {
            cl.send_vehicle_move(car, Pose { flags: 0, rot: [0.0; 2], vel: [0.0; 3], ..stop }, now);
        }
        net.pump(&mut cl, now);
        std::thread::sleep(step);
    }
    say(format!("after getting out: car {car}'s owner #{}, its wheel held by {:?}",
        cl.owners.get(&car).map(|o| o.0).unwrap_or(me), cl.seats.get(&(car, -1))));

    // 6. Start over from the same address, a new session number.
    let old = cl.session;
    cl = new_client(&s.name);
    let t0 = ms();
    while cl.id.is_none() {
        let now = ms();
        net.pump(&mut cl, now);
        if until(15, t0, now) {
            say("FAIL no welcome after starting over".into());
            return 1;
        }
        std::thread::sleep(step);
    }
    let me2 = cl.id.unwrap();
    say(format!("started over: id {me2} (was {me}), session {:016X} (was {old:016X})", cl.session));
    cl.set_node(me2, NODE_APPEARANCE, appearance(s.ped_model, 0));
    let t0 = ms();
    while !until(10, t0, ms()) {
        let now = ms();
        cl.send_move(me2, off, now);
        net.pump(&mut cl, now);
        std::thread::sleep(step);
    }
    let _ = net.sock.send_to(&cl.bye(), s.server);
    say("done: bye sent".into());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drive_sends_the_known_angles_in_turn() {
        let c = [0.0, 0.0, 0.0];
        for (k, want) in ROTS.iter().enumerate() {
            let p = drive_pose(c, "line", k as f32 * 4.0 + 1.0);
            assert_eq!(&p.rot, want);
        }
        assert_eq!(drive_pose(c, "line", 21.0).rot, ROTS[0]);
    }

    #[test]
    fn the_line_goes_20_m_and_back_and_the_circle_starts_at_the_start() {
        let c = [10.0, 5.0, 1.0];
        let p = drive_pose(c, "line", 2.0);
        assert!((p.pos[0] - 20.0).abs() < 1e-4 && p.vel[0] > 0.0);
        let p = drive_pose(c, "line", 6.0);
        assert!((p.pos[0] - 20.0).abs() < 1e-4 && p.vel[0] < 0.0);
        let p = drive_pose(c, "circle", 0.0);
        assert!((p.pos[0] - c[0]).abs() < 1e-4 && (p.pos[1] - c[1]).abs() < 1e-4);
        // Heading along the way: east is 3/2 pi in the game's count.
        let p = drive_pose(c, "line", 1.0);
        assert!((p.heading - 3.0 * std::f32::consts::FRAC_PI_2).abs() < 1e-4, "{}", p.heading);
    }
}
