//! `--scenario ram`: a player drives into another player's parked car (X2), measured with bots over the network, no game.
//!
//! Each round is a pair of bots of its own: one parks its car and stands by it, the other drives at it from 60 m and asks
//! the server for it (KIND_PUSH). `before` asks as the client does, RAM_REACH_S before the touch (client/pushask.h);
//! `touch` asks when the cars touch, as before that. The rounds (both ways, three speeds, two pings) run at once, 300 m
//! apart, and each prints when the car was the driver's: with time to spare, the crash is between two cars its game moves.
//! After it the driver's bot rolls the parked car 6 m and the other must see it move.

use std::collections::VecDeque;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use vimp_proto::client::Client;
use vimp_proto::{appearance, blob, vehicle, Pose, ENTITY_VEHICLE, F_VEHICLE, NODE_APPEARANCE, NODE_VEHICLE};

/// From middle to middle when two cars touch, end to end (client/pushask.h: ramGapM).
const TOUCH_M: f32 = 4.5;
const START_M: f32 = 60.0;
const ROLL_M: f32 = 6.0;

/// A bot whose datagrams take `delay` ms each way.
pub(crate) struct Bot {
    pub cl: Client,
    pub sock: UdpSocket,
    pub server: SocketAddr,
    delay: u64,
    out: VecDeque<(u64, Vec<u8>)>,
    back: VecDeque<(u64, Vec<u8>)>,
}

impl Bot {
    pub fn new(name: &str, server: SocketAddr, delay: u64) -> Bot {
        let sock = UdpSocket::bind("0.0.0.0:0").expect("socket");
        sock.set_nonblocking(true).expect("nonblocking");
        let mut cl = Client::new(name);
        cl.key = Some(name.bytes().map(|b| format!("{b:02x}")).collect::<String>().chars().chain("0".repeat(64).chars()).take(64).collect());
        Bot { cl, sock, server, delay, out: VecDeque::new(), back: VecDeque::new() }
    }

    pub fn pump(&mut self, now: u64) {
        let mut buf = [0u8; 1500];
        while let Ok((n, _)) = self.sock.recv_from(&mut buf) {
            self.back.push_back((now + self.delay, buf[..n].to_vec()));
        }
        while self.back.front().is_some_and(|d| d.0 <= now) {
            let (_, d) = self.back.pop_front().unwrap();
            self.cl.on_datagram(&d, now);
        }
        for d in self.cl.tick(now) {
            self.out.push_back((now + self.delay, d));
        }
        while self.out.front().is_some_and(|d| d.0 <= now) {
            let (_, d) = self.out.pop_front().unwrap();
            let _ = self.sock.send_to(&d, self.server);
        }
    }

    fn owns(&self, car: u16) -> bool {
        self.cl.driving.contains_key(&car)
    }
}

#[derive(Clone, Copy)]
struct Round {
    before: bool,
    speed: f32,
    ping: u64,
}

/// What a round gave: ms the car was the driver's before the touch (negative: after it; None: never), and how far the
/// other player saw it roll.
type Outcome = Result<(Option<i64>, f32), String>;

fn round(i: usize, r: Round, server: SocketAddr, model: u64, ped: u64) -> Outcome {
    let start = Instant::now();
    let ms = || start.elapsed().as_millis() as u64;
    let mut a = Bot::new(&format!("ram{i}parked"), server, r.ping / 2);
    let mut b = Bot::new(&format!("ram{i}driver"), server, r.ping / 2);
    let y = 300.0 * i as f32;
    let pose = |x: f32, vx: f32| Pose { pos: [x, y, 20.0], heading: 0.0, vel: [vx, 0.0, 0.0], ..Pose::default() };
    let wait = Duration::from_millis(5);

    // Both in, each with a car: A's stands at 0, B's at START_M.
    let limit = ms() + 15_000;
    let (ida, idb) = loop {
        let now = ms();
        a.pump(now);
        b.pump(now);
        if let (Some(x), Some(y)) = (a.cl.id, b.cl.id) {
            break (x, y);
        }
        if let Some(why) = a.cl.refused.as_ref().or(b.cl.refused.as_ref()) {
            return Err(format!("refused: {why}"));
        }
        if now > limit {
            return Err("no welcome in 15 s".into());
        }
        std::thread::sleep(wait);
    };
    for (bot, id) in [(&mut a, ida), (&mut b, idb)] {
        bot.cl.set_node(id, NODE_APPEARANCE, appearance(ped, 0));
        bot.cl.hello_vehicles();
        bot.cl.claim(1, ENTITY_VEHICLE);
    }
    let mut cars: Option<(u16, u16)> = None;
    let (mut run_at, mut next_pose) = (None, 0);
    let (mut asked, mut touched, mut told) = (false, None, None);
    let mut rolled = 0.0f32;
    loop {
        let now = ms();
        a.pump(now);
        b.pump(now);
        if cars.is_none() {
            if let (Some(&x), Some(&z)) = (a.cl.mine.get(&1), b.cl.mine.get(&1)) {
                a.cl.set_node(x, NODE_APPEARANCE, appearance(model, 0));
                b.cl.set_node(z, NODE_APPEARANCE, appearance(model, 0));
                b.cl.request_seat(z, -1, true);
                b.cl.set_node(idb, NODE_VEHICLE, vehicle(z, -1));
                cars = Some((x, z));
                run_at = Some(now + 2500);
            }
        }
        if now > 25_000 {
            return Err("took more than 25 s".into());
        }
        let gone = run_at.filter(|&t| now >= t).map_or(0.0, |t| r.speed * (now - t) as f32 / 1000.0);
        let x = (START_M - gone).max(TOUCH_M);
        if let Some((parked, ram)) = cars {
            let moving = x > TOUCH_M && gone > 0.0;
            if touched.is_none() && gone > 0.0 && x <= TOUCH_M {
                touched = Some(now);
            }
            let ask = if r.before { x <= TOUCH_M + r.speed * blob::RAM_REACH_S } else { touched.is_some() };
            if ask && !asked {
                asked = true;
                b.cl.send_blob(blob::KIND_PUSH, &blob::push(parked));
            }
            if asked && told.is_none() && b.owns(parked) {
                told = Some(now);
            }
            if now >= next_pose {
                next_pose = now + 33;
                a.cl.send_move(ida, pose(0.0, 0.0), now);
                if !b.owns(parked) && !b.cl.owners.contains_key(&parked) && !a.cl.owners.contains_key(&parked) {
                    a.cl.send_vehicle_move(parked, pose(0.0, 0.0), now);
                }
                let v = if moving { -r.speed } else { 0.0 };
                b.cl.send_vehicle_move(ram, Pose { flags: F_VEHICLE, ..pose(x, v) }, now);
                b.cl.send_move(idb, Pose { flags: F_VEHICLE, ..pose(x, v) }, now);
                // Its car now: it stands until the touch, then rolls ROLL_M away in a second.
                if b.owns(parked) {
                    let t = touched.map_or(0.0, |t: u64| ((now - t) as f32 / 1000.0).min(1.0));
                    b.cl.send_vehicle_move(parked, pose(-ROLL_M * t, if t > 0.0 && t < 1.0 { -ROLL_M } else { 0.0 }), now);
                }
            }
            if let Some(p) = a.cl.remotes.get(&parked).and_then(|e| e.timeline.at(e.timeline.last_t()?)) {
                rolled = rolled.max(-p.pos[0]);
            }
            if touched.is_some_and(|t| now > t + 2500) {
                break;
            }
        }
        std::thread::sleep(wait);
    }
    for bot in [&mut a, &mut b] {
        let bye = bot.cl.bye();
        let _ = bot.sock.send_to(&bye, bot.server);
    }
    Ok((told.map(|t| touched.unwrap() as i64 - t as i64), rolled))
}

/// Runs every round at once; the exit code: 0 when each `before` round had the car before the touch and it rolled in the
/// other player's game, 1 otherwise. The `touch` rounds are there to compare.
pub fn run(server: SocketAddr, model: u64, ped: u64) -> i32 {
    let mut rounds = Vec::new();
    for before in [false, true] {
        for speed in [10.0, 20.0, 35.0] {
            for ping in [40, 200] {
                rounds.push(Round { before, speed, ping });
            }
        }
    }
    let threads: Vec<_> = rounds
        .iter()
        .enumerate()
        .map(|(i, &r)| std::thread::spawn(move || round(i, r, server, model, ped)))
        .collect();
    let mut bad = 0;
    for (r, t) in rounds.iter().zip(threads) {
        let what = format!("{} at {:>2.0} m/s, ping {:>3} ms", if r.before { "before" } else { "touch " }, r.speed, r.ping);
        let ok = match t.join().unwrap_or_else(|_| Err("the round stopped".into())) {
            Ok((Some(lead), rolled)) => {
                let when = if lead > 0 { format!("{lead} ms before the touch") } else { format!("{} ms after the touch", -lead) };
                println!("ram: {what}: the car was the driver's {when}; the other player saw it roll {rolled:.1} m");
                lead > 0 && rolled > ROLL_M - 1.0
            }
            Ok((None, rolled)) => {
                println!("ram: {what}: the car never was the driver's; the other player saw it roll {rolled:.1} m");
                false
            }
            Err(e) => {
                println!("ram: {what}: {e}");
                bad += 1;
                continue;
            }
        };
        bad += usize::from(r.before && !ok);
    }
    println!("ram: {}", if bad == 0 { "ok".into() } else { format!("{bad} rounds FAILED") });
    i32::from(bad != 0)
}
