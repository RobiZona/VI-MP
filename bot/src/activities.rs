//! `--activities`: each bot goes round what players do, one thing after another, always moving on from where
//! it is (its path never jumps): it walks a circle near its spot, jumping now and then; sprints a wider one;
//! takes out a pistol, aims and shoots; walks to its own car (parked on a ring outside the bots' spots, made
//! when it joins); gets in; drives a lap round the centre on that ring; gets out; walks back to its spot.
//! The bots start at different points of the round, so all of it happens at once: every pose, node and event
//! kind a player's game sends, for many entities (a bot and its car are two).

use vimp_proto::client::Client;
use vimp_proto::{
    controls, motion, shot, vehicle, weapon, Pose, ENTITY_VEHICLE, EVENT_ENTER_VEHICLE, EVENT_JUMP, EVENT_LEAVE_VEHICLE,
    EVENT_SHOOT, F_JUMP, F_VEHICLE, NODE_APPEARANCE, NODE_CONTROLS, NODE_MOTION, NODE_VEHICLE, NODE_WEAPON,
};

/// The bots' number for their car (CLAIM's `local`).
const CAR_LOCAL: u16 = 1;
const WALK_MS: u64 = 12_000;
const SPRINT_MS: u64 = 6_000;
const SHOOT_MS: u64 = 8_000;
/// Getting in takes the game about 2.2 s; the bot gives it 3 s, then sits a while before it drives off, so a
/// player watching sees it sit down before the car moves (it ran after its car when the car left at 1.5 s).
const GET_IN_MS: u64 = 3_000;
const SETTLE_MS: u64 = 2_000;
const GET_OUT_MS: u64 = 1_500;
const WALK_SPEED: f32 = 1.4;
const SPRINT_SPEED: f32 = 5.5;
/// A player's own walk ("me: 1.6 m/s, walk" in the client's log); 1.8 was more than a copy's walk keeps up with.
const TO_CAR_SPEED: f32 = 1.6;
const CAR_TOP: f32 = 14.0;
const CAR_ACCEL: f32 = 4.0;
const CAR_BRAKE: f32 = 6.0;
const JUMP_EVERY_MS: u64 = 3_500;
const JUMP_MS: u64 = 700;
const JUMP_HEIGHT: f32 = 0.45;
/// A ped's position is about a metre above the ground, a car's about 0.8 m.
const CAR_BELOW_PED: f32 = 0.2;
/// The circles walked and sprinted (radius, m), and how far from the centre the bots' spots and their cars'
/// ring are: all of it within about 40 m of the centre, as the bot takes the ground there to be as high as the
/// centre (farther out, where it was lower, cars stood 4 m in the air).
const WALK_R: f32 = 3.0;
const SPRINT_R: f32 = 5.0;
const SPOT_R: [f32; 4] = [6.0, 9.0, 12.0, 15.0];
const RING_R: [f32; 5] = [27.0, 30.0, 33.0, 36.0, 39.0];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Walk,
    Sprint,
    Shoot,
    ToCar,
    GetIn,
    Drive,
    GetOut,
    ToSpot,
}

struct Car {
    net: Option<u16>,
    pos: [f32; 3],
    heading: f32,
    speed: f32,
    /// How far round the lap it has turned (radians).
    turned: f32,
    model_set: bool,
}

pub struct Acts {
    pos: [f32; 3],
    heading: f32,
    stage: Stage,
    since: u64,
    last: Option<u64>,
    /// Where this bot walks and shoots; its car's ring is outside every bot's spot.
    spot: [f32; 3],
    ring: f32,
    /// The circle being walked: its centre, radius and the angle the bot is at.
    circle: ([f32; 3], f32, f32),
    jump_at: u64,
    next_jump: u64,
    next_shot: u64,
    shots: u32,
    car: Car,
    car_model: u64,
    gun: u64,
    started: bool,
    /// Headings go out in degrees (--degrees) instead of radians, which this game build uses.
    degrees: bool,
}

/// GTA heading (degrees, 0 = north (+y), counter-clockwise) of a direction, and back. The bot works in degrees
/// and sends radians (`sent`), as the game's own client does.
fn heading_of(dx: f32, dy: f32) -> f32 {
    (-dx).atan2(dy).to_degrees().rem_euclid(360.0)
}
fn forward(h: f32) -> [f32; 2] {
    let r = h.to_radians();
    [-r.sin(), r.cos()]
}
fn gait(speed: f32) -> u8 {
    if speed < 0.3 {
        0
    } else if speed < 2.2 {
        1
    } else if speed < 4.5 {
        2
    } else {
        3
    }
}

impl Acts {
    /// Bot `i` of `n` around `center`.
    pub fn new(i: usize, n: usize, center: [f32; 3], now: u64, car_model: u64, gun: u64, degrees: bool) -> Acts {
        let a = i as f32 * std::f32::consts::TAU / n.max(1) as f32;
        let (c, s) = (a.cos(), a.sin());
        let r = SPOT_R[i % SPOT_R.len()];
        let ring = RING_R[i % RING_R.len()];
        let spot = [center[0] + c * r, center[1] + s * r, center[2]];
        let car_pos = [center[0] + c * ring, center[1] + s * ring, center[2] - CAR_BELOW_PED];
        // Parked across the ring, ready to go round it counter-clockwise (the centre on its left).
        let car_heading = heading_of(-s, c);
        // Start at different points of the round: walking, sprinting, shooting or going to the car.
        let stage = [Stage::Walk, Stage::Sprint, Stage::Shoot, Stage::ToCar][i % 4];
        let mut b = Acts {
            pos: spot,
            heading: heading_of(-s, c),
            stage,
            since: now,
            last: None,
            spot,
            ring,
            circle: ([0.0; 3], WALK_R, 0.0),
            jump_at: 0,
            next_jump: now + JUMP_EVERY_MS / 2 + (i as u64 * 397) % JUMP_EVERY_MS,
            next_shot: now,
            shots: 0,
            car: Car { net: None, pos: car_pos, heading: car_heading, speed: 0.0, turned: 0.0, model_set: false },
            car_model,
            gun,
            started: false,
            degrees,
        };
        b.circle_from_here(WALK_R, a);
        b
    }

    /// A heading as it goes out: radians in [0, 2 pi), or degrees with --degrees.
    fn sent(&self, deg: f32) -> f32 {
        if self.degrees {
            deg
        } else {
            crate::wire_heading(deg.to_radians())
        }
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// A circle of radius `r` through where the bot is, the bot at angle `a` on it.
    fn circle_from_here(&mut self, r: f32, a: f32) {
        self.circle = ([self.pos[0] - r * a.cos(), self.pos[1] - r * a.sin(), self.spot[2]], r, a);
    }

    fn go(&mut self, stage: Stage, cl: &mut Client, id: u16, now: u64) {
        self.stage = stage;
        self.since = now;
        let car = self.car.net.unwrap_or(0);
        match stage {
            Stage::Walk | Stage::Sprint => {
                // Going on the way it faces: on a counter-clockwise circle, the angle is the heading.
                let (r, a) = (if stage == Stage::Sprint { SPRINT_R } else { WALK_R }, self.heading.to_radians());
                self.circle_from_here(r, a);
                cl.set_node(id, NODE_MOTION, motion(if stage == Stage::Sprint { 3 } else { 1 }, 0, 0, 0));
            }
            Stage::Shoot => {
                cl.set_node(id, NODE_WEAPON, weapon(self.gun, true));
                self.shots = 0;
                self.next_shot = now + 600;
                cl.set_node(id, NODE_MOTION, motion(0, 0, 0, 0));
            }
            Stage::ToCar | Stage::ToSpot => {
                cl.set_node(id, NODE_WEAPON, weapon(0, false));
                cl.set_node(id, NODE_MOTION, motion(1, 0, 0, 0));
            }
            Stage::GetIn => {
                cl.event(id, EVENT_ENTER_VEHICLE, vehicle(car, -1), now);
                cl.set_node(id, NODE_MOTION, motion(0, 1 << 1, car, -1));
            }
            Stage::Drive => {
                cl.set_node(id, NODE_VEHICLE, vehicle(car, -1));
                cl.set_node(id, NODE_MOTION, motion(10, 0, car, -1));
                self.car.turned = 0.0;
                // In the seat now (getting in walked the ped there in the game).
                self.pos = [self.car.pos[0], self.car.pos[1], self.car.pos[2] + CAR_BELOW_PED];
            }
            Stage::GetOut => {
                cl.event(id, EVENT_LEAVE_VEHICLE, car.to_le_bytes().to_vec(), now);
                cl.set_node(id, NODE_VEHICLE, vehicle(0, 0));
                if car != 0 {
                    cl.set_node(car, NODE_CONTROLS, controls(0.0, 0.0, 0.0, 1.0));
                }
                cl.set_node(id, NODE_MOTION, motion(0, 0, 0, 0));
                self.pos = self.door();
                self.heading = self.car.heading;
            }
        }
    }

    /// The driver's door: the car's left side.
    fn door(&self) -> [f32; 3] {
        let f = forward(self.car.heading);
        let left = [-f[1], f[0]];
        [self.car.pos[0] + left[0] * 1.4 + f[0] * 0.3, self.car.pos[1] + left[1] * 1.4 + f[1] * 0.3, self.spot[2]]
    }

    /// Walk straight toward `to` at `speed`; true once there.
    fn walk_to(&mut self, to: [f32; 3], speed: f32, dt: f32) -> ([f32; 3], bool) {
        let (dx, dy) = (to[0] - self.pos[0], to[1] - self.pos[1]);
        let d = (dx * dx + dy * dy).sqrt();
        let step = speed * dt;
        if d <= step.max(0.05) {
            self.pos = [to[0], to[1], self.spot[2]];
            return ([0.0; 3], true);
        }
        self.pos[0] += dx / d * step;
        self.pos[1] += dy / d * step;
        self.heading = heading_of(dx, dy);
        ([dx / d * speed, dy / d * speed, 0.0], false)
    }

    /// One send (20 a second): move on, then send the bot's pose and its car's.
    pub fn step(&mut self, cl: &mut Client, id: u16, now: u64) {
        if !self.started {
            self.started = true;
            cl.claim(CAR_LOCAL, ENTITY_VEHICLE);
            let s = self.stage;
            self.go(s, cl, id, now);
        }
        if self.car.net.is_none() {
            self.car.net = cl.mine.get(&CAR_LOCAL).copied();
        }
        if let (Some(net), false) = (self.car.net, self.car.model_set) {
            cl.set_node(net, NODE_APPEARANCE, vimp_proto::appearance(self.car_model, 0));
            self.car.model_set = true;
        }
        let dt = self.last.map_or(0.05, |l| (now.saturating_sub(l) as f32 / 1000.0).min(0.2));
        self.last = Some(now);
        let in_stage = now.saturating_sub(self.since);
        let mut vel = [0.0f32; 3];
        let mut flags = 0u8;

        match self.stage {
            Stage::Walk | Stage::Sprint => {
                let sprint = self.stage == Stage::Sprint;
                let speed = if sprint { SPRINT_SPEED } else { WALK_SPEED };
                let (c, r, a) = self.circle;
                let a = a + speed / r * dt;
                self.circle.2 = a;
                let p = [c[0] + r * a.cos(), c[1] + r * a.sin()];
                vel = [(p[0] - self.pos[0]) / dt, (p[1] - self.pos[1]) / dt, 0.0];
                self.pos = [p[0], p[1], self.spot[2]];
                self.heading = heading_of(vel[0], vel[1]);
                flags = gait(speed);
                if !sprint && now >= self.next_jump {
                    self.next_jump = now + JUMP_EVERY_MS;
                    self.jump_at = now;
                    cl.event(id, EVENT_JUMP, vec![], now);
                }
                if in_stage >= if sprint { SPRINT_MS } else { WALK_MS } {
                    let next = if sprint { Stage::Shoot } else { Stage::Sprint };
                    self.go(next, cl, id, now);
                }
            }
            Stage::Shoot => {
                // Bursts of three at a point 15 m ahead, a second apart.
                let f = forward(self.heading);
                let target = [self.pos[0] + f[0] * 15.0, self.pos[1] + f[1] * 15.0, self.pos[2] + 0.3];
                if now >= self.next_shot {
                    cl.event(id, EVENT_SHOOT, shot(target), now);
                    self.shots += 1;
                    self.next_shot = now + if self.shots.is_multiple_of(3) { 1_000 } else { 250 };
                }
                if in_stage >= SHOOT_MS {
                    self.go(Stage::ToCar, cl, id, now);
                }
            }
            Stage::ToCar => {
                if self.car.net.is_some() {
                    let (v, there) = self.walk_to(self.door(), TO_CAR_SPEED, dt);
                    vel = v;
                    flags = gait(TO_CAR_SPEED);
                    if there {
                        self.heading = self.car.heading;
                        self.go(Stage::GetIn, cl, id, now);
                    }
                }
            }
            Stage::GetIn => {
                if in_stage >= GET_IN_MS {
                    self.go(Stage::Drive, cl, id, now);
                }
            }
            Stage::Drive if in_stage < SETTLE_MS => {
                // Sitting, the engine running, before driving off.
                self.pos = [self.car.pos[0], self.car.pos[1], self.car.pos[2] + CAR_BELOW_PED];
                self.heading = self.car.heading;
                flags = F_VEHICLE;
                if let Some(net) = self.car.net {
                    cl.set_node(net, NODE_CONTROLS, controls(0.0, 0.0, 0.0, 1.0));
                }
            }
            Stage::Drive => {
                let car = &mut self.car;
                let lap = std::f32::consts::TAU;
                let brake_angle = car.speed * car.speed / (2.0 * CAR_BRAKE) / self.ring;
                let (throttle, brake) = if car.turned + brake_angle >= lap { (0.0, 1.0) } else { (1.0, 0.0) };
                car.speed = if brake > 0.0 {
                    (car.speed - CAR_BRAKE * dt).max(0.0)
                } else {
                    (car.speed + CAR_ACCEL * dt).min(CAR_TOP)
                };
                let turn = car.speed * dt / self.ring;
                car.turned += turn;
                car.heading = (car.heading + turn.to_degrees()).rem_euclid(360.0);
                let f = forward(car.heading);
                car.pos[0] += f[0] * car.speed * dt;
                car.pos[1] += f[1] * car.speed * dt;
                vel = [f[0] * car.speed, f[1] * car.speed, 0.0];
                self.pos = [car.pos[0], car.pos[1], car.pos[2] + CAR_BELOW_PED];
                self.heading = car.heading;
                flags = F_VEHICLE;
                // Steering left round the ring, as the game would read it.
                let steer = if car.speed > 0.5 { -0.35 } else { 0.0 };
                if let Some(net) = car.net {
                    cl.set_node(net, NODE_CONTROLS, controls(steer, throttle, brake, 0.0));
                }
                if brake > 0.0 && car.speed == 0.0 {
                    self.go(Stage::GetOut, cl, id, now);
                }
            }
            Stage::GetOut => {
                if in_stage >= GET_OUT_MS {
                    self.go(Stage::ToSpot, cl, id, now);
                }
            }
            Stage::ToSpot => {
                let (v, there) = self.walk_to(self.spot, TO_CAR_SPEED, dt);
                vel = v;
                flags = gait(TO_CAR_SPEED);
                if there {
                    self.go(Stage::Walk, cl, id, now);
                }
            }
        }

        // A jump: up and down over JUMP_MS, with the flag.
        let mut pos = self.pos;
        let j = now.saturating_sub(self.jump_at);
        if self.jump_at > 0 && j < JUMP_MS && self.stage == Stage::Walk {
            let x = j as f32 / JUMP_MS as f32;
            pos[2] += 4.0 * JUMP_HEIGHT * x * (1.0 - x);
            flags |= F_JUMP;
        }
        cl.send_move(id, Pose { pos, heading: self.sent(self.heading), vel, flags, rot: [0.0; 2], spin: None }, now);
        if let Some(net) = self.car.net {
            let f = forward(self.car.heading);
            let v = [f[0] * self.car.speed, f[1] * self.car.speed, 0.0];
            let heading = self.sent(self.car.heading);
            // Round the ring counter-clockwise: its heading turns at speed / radius (rad/s), pitch and roll stay.
            let spin = Some([0.0, 0.0, self.car.speed / self.ring]);
            let pose = Pose { pos: self.car.pos, heading, vel: v, flags: 0, rot: [0.0; 2], spin };
            cl.send_vehicle_move(net, pose, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bot goes all the way round, and its path never jumps: each step moves it at most what its speed
    /// allows, but for getting into the car (to its seat) and out (to its door), as the game does.
    #[test]
    fn the_round_is_done_and_the_path_is_continuous() {
        let mut cl = Client::new("t");
        for i in 0..8 {
            let mut a = Acts::new(i, 8, [100.0, -50.0, 7.0], 0, 1, 2, false);
            a.car.net = Some(500 + i as u16);
            let mut seen = Vec::new();
            let mut prev = a.pos;
            let mut prev_stage = a.stage;
            for k in 1..=4000u64 {
                a.step(&mut cl, 1, k * 50);
                if !seen.contains(&a.stage) {
                    seen.push(a.stage);
                }
                let d = ((a.pos[0] - prev[0]).powi(2) + (a.pos[1] - prev[1]).powi(2)).sqrt();
                let entered = prev_stage == Stage::GetIn && a.stage == Stage::Drive;
                let left = a.stage == Stage::GetOut && prev_stage == Stage::Drive;
                let most = if entered || left { 2.5 } else { CAR_TOP * 0.05 + 0.05 };
                assert!(d <= most, "bot {i} step {k} ({prev_stage:?} -> {:?}): moved {d:.2} m", a.stage);
                prev = a.pos;
                prev_stage = a.stage;
            }
            for s in [Stage::Walk, Stage::Sprint, Stage::Shoot, Stage::ToCar, Stage::GetIn, Stage::Drive, Stage::GetOut, Stage::ToSpot] {
                assert!(seen.contains(&s), "bot {i} never got to {s:?} in 200 s");
            }
        }
    }

    #[test]
    fn a_lap_ends_where_it_began() {
        let mut cl = Client::new("t");
        let mut a = Acts::new(0, 1, [0.0; 3], 0, 1, 2, false);
        a.car.net = Some(9);
        let parked = a.car.pos;
        let mut k = 0u64;
        while a.stage != Stage::Drive {
            k += 1;
            a.step(&mut cl, 1, k * 50);
        }
        while a.stage == Stage::Drive {
            k += 1;
            a.step(&mut cl, 1, k * 50);
        }
        let d = ((a.car.pos[0] - parked[0]).powi(2) + (a.car.pos[1] - parked[1]).powi(2)).sqrt();
        assert!(d < 3.0, "the car stopped {d:.1} m from where it was parked");
    }

    /// Headings go out in radians (this game build's unit), in [0, 2 pi); --degrees keeps degrees.
    #[test]
    fn headings_go_out_in_radians() {
        let a = Acts::new(0, 1, [0.0; 3], 0, 1, 2, false);
        assert!((a.sent(90.0) - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((a.sent(270.0) - 1.5 * std::f32::consts::PI).abs() < 1e-5);
        assert!((a.sent(359.0) - 359f32.to_radians()).abs() < 1e-5);
        let d = Acts::new(0, 1, [0.0; 3], 0, 1, 2, true);
        assert_eq!(d.sent(270.0), 270.0);
    }

    /// Everything stays within about 40 m of the centre (the bot cannot see the ground farther out).
    #[test]
    fn it_all_stays_near_the_centre() {
        let mut cl = Client::new("t");
        for i in 0..29 {
            let mut a = Acts::new(i, 29, [0.0; 3], 0, 1, 2, false);
            a.car.net = Some(500 + i as u16);
            for k in 1..=4000u64 {
                a.step(&mut cl, 1, k * 50);
                for p in [a.pos, a.car.pos] {
                    let d = (p[0] * p[0] + p[1] * p[1]).sqrt();
                    assert!(d < 42.0, "bot {i} step {k} {:?}: {d:.1} m out", a.stage);
                }
            }
        }
    }
}
