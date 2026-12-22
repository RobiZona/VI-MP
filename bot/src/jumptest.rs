//! `--jumptest`: one bot that moves and jumps in front of a player, for the `jumptest` resource
//! (server-data/resources/jumptest). It stands 5 m in front of the first player who is not a bot, facing them, and
//! waits. Each time the server sends it the script event `jumptest:go` it does one round of a plan (the 6th number of
//! `jumptest:go`, `jumptest_plan` on the server): the jumps (standing, walking, running), only walking or running
//! across, only standing jumps, running jumps, or aiming at the player standing, walking and running. Before each part
//! it tells the server `jumptest:seg` (kind, number, jump height, speed, the line it follows and how long it takes) so
//! the player's game can measure what its copy of the bot does. `jumptest:roundend` when the round is over.
//!
//! The jump is what a player's game sends: the EVENT_JUMP, the pose's jump flag and an arc of JUMP_HEIGHT over
//! JUMP_MS, and the MOTION node (jump, then back to the gait). Aiming is the WEAPON node: a pistol, the aim flag and
//! the point aimed at (the player's chest).

use vimp_proto::blob;
use vimp_proto::client::Client;
use vimp_proto::{motion, weapon, Pose, EVENT_JUMP, F_JUMP, NODE_MOTION, NODE_WEAPON};

pub const JUMPS_EACH: u32 = 3;
const JUMP_MS: u64 = 700;
const JUMP_HEIGHT: f32 = 0.55;
const WALK_SPEED: f32 = 1.5;
const RUN_SPEED: f32 = 5.0;
/// How far in front of the player the bot stands, and how far to each side it walks and runs.
const AHEAD_M: f32 = 5.0;
const SIDE_WALK_M: f32 = 3.0;
const SIDE_RUN_M: f32 = 6.0;
/// Standing still before and after each part.
const PAUSE_MS: u64 = 1_500;
/// The end of a pause in which the bot already faces the way it sets off.
const TURN_MS: u64 = 800;
/// Aiming standing still.
const AIM_STAND_MS: u64 = 4_000;
/// The pistol (as the showcase bots hold it).
const PISTOL: u64 = 0x362C_337E;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A jump standing still.
    Standing,
    /// Walking or running across, jumping halfway.
    Walking,
    Running,
    /// Walking or running across, no jump.
    Walk,
    Run,
    /// Aiming at the player: standing still, walking or running across.
    AimStand,
    AimWalk,
    AimRun,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Standing => "standing",
            Kind::Walking => "walking",
            Kind::Running => "running",
            Kind::Walk => "walk",
            Kind::Run => "run",
            Kind::AimStand => "aim-stand",
            Kind::AimWalk => "aim-walk",
            Kind::AimRun => "aim-run",
        }
    }
    fn jumps(self) -> bool {
        matches!(self, Kind::Standing | Kind::Walking | Kind::Running)
    }
    fn aims(self) -> bool {
        matches!(self, Kind::AimStand | Kind::AimWalk | Kind::AimRun)
    }
    fn speed(self) -> f32 {
        match self {
            Kind::Walking | Kind::Walk | Kind::AimWalk => WALK_SPEED,
            Kind::Running | Kind::Run | Kind::AimRun => RUN_SPEED,
            _ => 0.0,
        }
    }
}

/// The parts of a round, by plan (`jumptest_plan`: jumps 0, walk 1, stand 2, run 3, runjump 4, aim 5, aimrun 6,
/// walkjump 7).
pub fn plan(n: u32) -> Vec<Kind> {
    let rep = |k: Kind, n: u32| std::iter::repeat(k).take(n as usize);
    match n {
        1 => rep(Kind::Walk, 4).collect(),
        2 => rep(Kind::Standing, 5).collect(),
        3 => rep(Kind::Run, 4).collect(),
        4 => rep(Kind::Running, 4).collect(),
        5 => rep(Kind::AimStand, 2).chain(rep(Kind::AimWalk, 3)).collect(),
        6 => rep(Kind::AimRun, 3).collect(),
        7 => rep(Kind::Walking, 4).collect(),
        _ => rep(Kind::Standing, JUMPS_EACH).chain(rep(Kind::Walking, JUMPS_EACH)).chain(rep(Kind::Running, JUMPS_EACH)).collect(),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    /// Waiting for `jumptest:go`.
    Idle,
    /// Standing still until `until`, then the next part.
    Pause { until: u64 },
    /// Standing (a jump started at `at`, or aiming), until `until`.
    Stand { kind: Kind, at: u64, until: u64 },
    /// Going across from `from` to `to` (metres to the side), jumping halfway for a jump kind (`jumped`: when, 0 not yet).
    Cross { kind: Kind, from: f32, to: f32, jumped: u64 },
}

pub struct JumpTest {
    /// The spot in front of the player, the direction to the side, and the heading that faces the player.
    spot: Option<[f32; 3]>,
    /// The player's position (what the bot aims at).
    player: [f32; 3],
    side: [f32; 2],
    face: f32,
    side_m: f32,
    step: Step,
    /// The parts of this round still to do, in order (last first).
    todo: Vec<Kind>,
    /// Which plan the next `go` runs.
    pub plan: u32,
    done: u32,
    /// Parts done of each kind this round (their numbers in `jumptest:seg`).
    counts: Vec<(Kind, u32)>,
    sent_motion: u8,
    sent_weapon: (u64, bool),
    /// When the weapon node went last.
    weapon_at: u64,
    last: Option<u64>,
    /// The player to jump in front of (the server's id), from `jumptest:go`.
    pub tester: Option<u16>,
}

/// GTA heading (0 = north, +y; counter-clockwise), radians.
fn heading_of(dx: f32, dy: f32) -> f32 {
    (-dx).atan2(dy)
}

impl Default for JumpTest {
    fn default() -> Self {
        Self::new()
    }
}

impl JumpTest {
    pub fn new() -> Self {
        JumpTest {
            spot: None,
            player: [0.0; 3],
            side: [1.0, 0.0],
            face: 0.0,
            side_m: 0.0,
            step: Step::Idle,
            todo: Vec::new(),
            plan: 0,
            done: 0,
            counts: Vec::new(),
            sent_motion: 255,
            sent_weapon: (u64::MAX, false),
            weapon_at: 0,
            last: None,
            tester: None,
        }
    }

    pub fn placed(&self) -> bool {
        self.spot.is_some()
    }

    pub fn busy(&self) -> bool {
        self.step != Step::Idle
    }

    /// Stand AHEAD_M in front of a player at `pos` with `heading` (radians; degrees are seen as such).
    pub fn place_before(&mut self, pos: [f32; 3], heading: f32) {
        let h = if heading.abs() > std::f32::consts::TAU + 0.1 { heading.to_radians() } else { heading };
        let f = [-h.sin(), h.cos()];
        let spot = [pos[0] + f[0] * AHEAD_M, pos[1] + f[1] * AHEAD_M, pos[2]];
        let side = [f[1], -f[0]];
        // The same player standing where they stood: the bot stays where the last round left it (no 3-6 m jump back
        // to the middle between rounds, which its copy then had to walk).
        let same = self.spot.is_some_and(|s| (s[0] - spot[0]).hypot(s[1] - spot[1]) < 0.5)
            && (self.side[0] * side[0] + self.side[1] * side[1]) > 0.98;
        self.player = pos;
        if !same {
            self.spot = Some(spot);
            self.side = side;
            self.face = heading_of(-f[0], -f[1]);
            self.side_m = 0.0;
        }
    }

    /// `jumptest:go`: a round starts now.
    pub fn go(&mut self, now: u64) {
        self.todo = plan(self.plan);
        self.todo.reverse();
        self.done = 0;
        self.counts.clear();
        self.step = Step::Pause { until: now + PAUSE_MS };
    }

    fn at_side(&self, m: f32) -> [f32; 3] {
        let s = self.spot.unwrap_or([0.0; 3]);
        [s[0] + self.side[0] * m, s[1] + self.side[1] * m, s[2]]
    }

    /// `jumptest:seg`: what this part is, for the player's game to measure.
    fn tell_seg(&mut self, cl: &mut Client, kind: Kind, from: f32, to: f32, dur_ms: u64) {
        self.done += 1;
        let n = match self.counts.iter_mut().find(|c| c.0 == kind) {
            Some(c) => {
                c.1 += 1;
                c.1
            }
            None => {
                self.counts.push((kind, 1));
                1
            }
        };
        let (a, b) = (self.at_side(from), self.at_side(to));
        let h = if kind.jumps() { JUMP_HEIGHT } else { 0.0 };
        let args = seg_args(kind.name(), n, h, kind.speed(), [a[0], a[1], b[0], b[1]], dur_ms);
        cl.send_blob(blob::KIND_EVENT, &blob::event("jumptest:seg", &args));
        println!("jumptest: {} {n} ({:.1} m/s, {dur_ms} ms)", kind.name(), kind.speed());
    }

    /// The next part of the round, or its end.
    fn next(&mut self, cl: &mut Client, id: u16, now: u64) {
        match self.todo.pop() {
            None => {
                self.step = Step::Idle;
                cl.send_blob(blob::KIND_EVENT, &blob::event("jumptest:roundend", &[0x90]));
                println!("jumptest: round over");
            }
            Some(k) if k.speed() == 0.0 => {
                let len = if k.aims() { AIM_STAND_MS } else { JUMP_MS };
                self.tell_seg(cl, k, self.side_m, self.side_m, len);
                if k.jumps() {
                    cl.event(id, EVENT_JUMP, vec![], now);
                }
                self.step = Step::Stand { kind: k, at: now, until: now + len };
            }
            Some(k) => {
                let far = if k.speed() < 2.0 { SIDE_WALK_M } else { SIDE_RUN_M };
                // From where it stands to the other side (its path never jumps), jumping halfway for a jump kind.
                let from = self.side_m;
                let to = if from > 0.0 { -far } else { far };
                let dur = ((to - from).abs() / k.speed() * 1000.0) as u64;
                self.tell_seg(cl, k, from, to, dur);
                self.step = Step::Cross { kind: k, from, to, jumped: 0 };
            }
        }
    }

    /// One send (20 a second).
    pub fn step(&mut self, cl: &mut Client, id: u16, now: u64) {
        let Some(_) = self.spot else { return };
        let dt = self.last.map_or(0.05, |l| (now.saturating_sub(l) as f32 / 1000.0).min(0.2));
        self.last = Some(now);
        let mut vel = [0.0f32; 3];
        let mut heading = self.face;
        let mut gait = 0u8;
        let mut jump_at = 0u64;
        let mut aiming = false;
        match self.step {
            Step::Idle => {}
            Step::Pause { until } => {
                // The last TURN_MS of a pause before a crossing it faces its way, as a player turns before setting off
                // (sent at once, the copy had to turn on the spot after the start: a stall and a jerk 1 s into a run).
                if let Some(k) = self.todo.last() {
                    if k.speed() > 0.0 && now + TURN_MS >= until {
                        let dir = if self.side_m > 0.0 { -1.0 } else { 1.0 };
                        heading = heading_of(self.side[0] * dir, self.side[1] * dir);
                    }
                }
                if now >= until {
                    self.next(cl, id, now);
                }
            }
            Step::Stand { kind, at, until } => {
                if kind.jumps() {
                    jump_at = at;
                }
                aiming = kind.aims();
                if now >= until {
                    jump_at = 0;
                    self.step = Step::Pause { until: now + PAUSE_MS };
                }
            }
            Step::Cross { kind, from, to, jumped } => {
                let speed = kind.speed();
                let dir = (to - from).signum();
                self.side_m += dir * speed * dt;
                gait = if speed < 2.0 { 1 } else { 2 };
                aiming = kind.aims();
                vel = [self.side[0] * dir * speed, self.side[1] * dir * speed, 0.0];
                heading = heading_of(vel[0], vel[1]);
                let mut j = jumped;
                if kind.jumps() && j == 0 && (self.side_m - from).abs() >= (to - from).abs() / 2.0 - speed * JUMP_MS as f32 / 2000.0 {
                    j = now;
                    cl.event(id, EVENT_JUMP, vec![], now);
                    println!("jumptest: {} jump", kind.name());
                }
                if j > 0 && now.saturating_sub(j) < JUMP_MS {
                    jump_at = j;
                }
                if (self.side_m - from).abs() >= (to - from).abs() {
                    self.side_m = to;
                    vel = [0.0; 3];
                    gait = 0;
                    heading = self.face;
                    self.step = Step::Pause { until: now + PAUSE_MS };
                } else {
                    self.step = Step::Cross { kind, from, to, jumped: j };
                }
            }
        }
        let mut pos = self.at_side(self.side_m);
        // An aim plan holds the pistol the whole round (out between parts, up while a part aims).
        let armed = self.busy() && plan(self.plan).iter().any(|k| k.aims());
        let want = (if armed { PISTOL } else { 0 }, aiming);
        // While aiming, 5 times a second as a player's client sends it (the copy drops an aim point older than 1 s).
        if want != self.sent_weapon || (aiming && now.saturating_sub(self.weapon_at) >= 200) {
            let mut w = weapon(want.0, want.1);
            if aiming {
                // A millimetre up and down each time: the client library sends a node only when its bytes change, and
                // a player's client sends it 5 times a second whether the point moved or not.
                let wiggle = if (now / 200) % 2 == 0 { 0.0 } else { 0.001 };
                for v in [self.player[0], self.player[1], self.player[2] + 0.5 + wiggle] {
                    w.extend_from_slice(&v.to_le_bytes());
                }
            }
            cl.set_node(id, NODE_WEAPON, w);
            self.sent_weapon = want;
            self.weapon_at = now;
        }
        let mut flags = gait;
        let mut state = gait;
        if jump_at > 0 {
            let x = now.saturating_sub(jump_at) as f32 / JUMP_MS as f32;
            if x < 1.0 {
                pos[2] += 4.0 * JUMP_HEIGHT * x * (1.0 - x);
                vel[2] = 4.0 * JUMP_HEIGHT * (1.0 - 2.0 * x) / (JUMP_MS as f32 / 1000.0);
                flags |= F_JUMP;
                state = 4; // M_JUMP
            }
        }
        if state != self.sent_motion {
            cl.set_node(id, NODE_MOTION, motion(state, 0, 0, 0));
            self.sent_motion = state;
        }
        cl.send_move(id, Pose { pos, heading: crate::wire_heading(heading), vel, flags, rot: [0.0; 2], spin: None }, now);
    }
}

/// msgpack [kind, n, height, speed, [fx, fy, tx, ty], dur_ms] (FiveM's event arguments).
pub fn seg_args(kind: &str, n: u32, height: f32, speed: f32, line: [f32; 4], dur_ms: u64) -> Vec<u8> {
    let mut v = vec![0x96, 0xa0 | kind.len() as u8];
    v.extend_from_slice(kind.as_bytes());
    v.push(n.min(127) as u8);
    for f in [height, speed] {
        v.push(0xca);
        v.extend_from_slice(&f.to_be_bytes());
    }
    v.push(0x94);
    for f in line {
        v.push(0xca);
        v.extend_from_slice(&f.to_be_bytes());
    }
    v.push(0xce);
    v.extend_from_slice(&(dur_ms.min(u32::MAX as u64) as u32).to_be_bytes());
    v
}

/// The first integer of a msgpack array (`jumptest:go`'s player id), if there is one.
pub fn first_int(a: &[u8]) -> Option<i64> {
    let mut b = a;
    let t = *b.first()?;
    if (0x90..=0x9f).contains(&t) {
        b = &b[1..];
    } else if t == 0xdc {
        b = b.get(3..)?;
    } else {
        return None;
    }
    let t = *b.first()?;
    Some(match t {
        0x00..=0x7f => t as i64,
        0xcc => *b.get(1)? as i64,
        0xcd => u16::from_be_bytes([*b.get(1)?, *b.get(2)?]) as i64,
        0xce => u32::from_be_bytes(b.get(1..5)?.try_into().ok()?) as i64,
        0xd0 => *b.get(1)? as i8 as i64,
        0xd1 => i16::from_be_bytes([*b.get(1)?, *b.get(2)?]) as i64,
        0xd2 => i32::from_be_bytes(b.get(1..5)?.try_into().ok()?) as i64,
        0xcb => f64::from_be_bytes(b.get(1..9)?.try_into().ok()?) as i64,
        0xca => f32::from_be_bytes(b.get(1..5)?.try_into().ok()?) as i64,
        _ => return None,
    })
}

/// The numbers of a msgpack array (`jumptest:go`: player id, then x, y, z and heading in degrees when the
/// server knows them, then the plan), up to the first value that is not a number.
pub fn numbers(a: &[u8]) -> Vec<f64> {
    let mut out = Vec::new();
    let (mut b, n) = match a.first() {
        Some(&t) if (0x90..=0x9f).contains(&t) => (&a[1..], (t & 0x0f) as usize),
        Some(&0xdc) if a.len() >= 3 => (&a[3..], u16::from_be_bytes([a[1], a[2]]) as usize),
        _ => return out,
    };
    for _ in 0..n {
        let Some(&t) = b.first() else { break };
        let (v, len) = match t {
            0x00..=0x7f => (t as f64, 1),
            0xe0..=0xff => (t as i8 as f64, 1),
            0xcc if b.len() >= 2 => (b[1] as f64, 2),
            0xcd if b.len() >= 3 => (u16::from_be_bytes([b[1], b[2]]) as f64, 3),
            0xce if b.len() >= 5 => (u32::from_be_bytes([b[1], b[2], b[3], b[4]]) as f64, 5),
            0xd0 if b.len() >= 2 => (b[1] as i8 as f64, 2),
            0xd1 if b.len() >= 3 => (i16::from_be_bytes([b[1], b[2]]) as f64, 3),
            0xd2 if b.len() >= 5 => (i32::from_be_bytes([b[1], b[2], b[3], b[4]]) as f64, 5),
            0xca if b.len() >= 5 => (f32::from_be_bytes([b[1], b[2], b[3], b[4]]) as f64, 5),
            0xcb if b.len() >= 9 => (f64::from_be_bytes(b[1..9].try_into().unwrap()), 9),
            _ => break,
        };
        out.push(v);
        b = &b[len..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_round(plan_n: u32) -> (JumpTest, u64, f32) {
        let mut cl = Client::new("t");
        let mut j = JumpTest::new();
        j.plan = plan_n;
        j.place_before([10.0, 20.0, 5.0], 0.0);
        j.go(0);
        let mut prev = j.at_side(0.0);
        let mut top: f32 = 0.0;
        let mut k = 0u64;
        while j.busy() && k < 4000 {
            k += 1;
            j.step(&mut cl, 1, k * 50);
            let p = j.at_side(j.side_m);
            let d = ((p[0] - prev[0]).powi(2) + (p[1] - prev[1]).powi(2)).sqrt();
            assert!(d <= RUN_SPEED * 0.05 + 0.01, "step {k}: moved {d:.2} m");
            prev = p;
            top = top.max(p[2]);
        }
        assert!(!j.busy(), "the round never ended");
        (j, k, top)
    }

    /// A round: 3 standing, 3 walking and 3 running jumps, and the bot's path never jumps sideways (at most its
    /// speed allows).
    #[test]
    fn a_round_jumps_nine_times_and_ends() {
        let (j, k, _) = run_round(0);
        assert_eq!(j.done, 3 * JUMPS_EACH);
        assert!(k * 50 < 60_000, "a round lasts {} s", k * 50 / 1000);
    }

    #[test]
    fn every_plan_ends() {
        for p in 0..8 {
            let (j, _, _) = run_round(p);
            assert_eq!(j.done as usize, plan(p).len(), "plan {p}");
        }
    }

    #[test]
    fn it_stands_in_front_of_the_player_facing_them() {
        let mut j = JumpTest::new();
        // Heading 0 looks north (+y): the bot stands 5 m north, facing south.
        j.place_before([0.0, 0.0, 1.0], 0.0);
        let s = j.spot.unwrap();
        assert!(s[0].abs() < 1e-4 && (s[1] - AHEAD_M).abs() < 1e-4);
        assert!((j.face.abs() - std::f32::consts::PI).abs() < 1e-4);
    }

    #[test]
    fn event_arguments_go_and_come() {
        assert_eq!(first_int(&[0x91, 0x05]), Some(5));
        assert_eq!(first_int(&[0x92, 0xcd, 0x01, 0x00, 0xa1, b'x']), Some(256));
        assert_eq!(first_int(&[0x90]), None);
        let mut go = vec![0x95, 0x02];
        for v in [-2283.9f64, -5936.5, 2.9, 90.0] {
            go.push(0xcb);
            go.extend_from_slice(&v.to_be_bytes());
        }
        assert_eq!(numbers(&go), vec![2.0, -2283.9, -5936.5, 2.9, 90.0]);
        assert_eq!(numbers(&[0x91, 0x05]), vec![5.0]);
        let a = seg_args("walking", 2, 0.5, 1.5, [1.0, 2.0, 3.0, 4.0], 4000);
        assert_eq!(a[0], 0x96);
        assert_eq!(&a[2..9], b"walking");
        assert_eq!(a.len(), 1 + 8 + 1 + 5 + 5 + 1 + 20 + 5);
    }
}
