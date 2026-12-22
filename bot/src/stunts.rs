//! The `--synctest` lanes that follow a script: fights with damage, grabs, shots from a crouch, from the side and from a
//! car, falls, swims, a drift... What a lane does is a function of the time since it started ([`act`]) plus what it says
//! at set moments ([`cues`]), so a test can ask the same function what an observer should have seen.
//!
//! `synctest.rs` sends it (`Lane::step`), `judge.rs` checks what arrives.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use vimp_proto::{
    F_CLIMB, F_DUCK, F_FALL, F_SWIM, MB_CHUTE_OPEN, MB_DUCK, MB_LEAVING, MOTION_CLIMB, MOTION_COVER, MOTION_FALL, MOTION_IDLE,
    MOTION_PARACHUTE, MOTION_RAGDOLL, MOTION_RUN, MOTION_SWIM, MOTION_WALK,
};

use crate::synctest::Kind;

pub const PISTOL: u64 = 0x362C_337E;
/// WEAPONSPEC_AUTORIFLE_ASSAULT_DEFAULT, as synctest.rs has it.
pub const RIFLE: u64 = 0x5DD5_E66D;
/// Item hashes are joaat of the spec's name (client/speclists.h lists the names).
pub const KNIFE: u64 = joaat("weaponspec_melee_knife_default") as u64;
pub const GRENADE: u64 = joaat("weaponspec_thrown_grenade_default") as u64;
/// Two melee moves a copy was seen to play when told to (in the game, 2026-12-17). Others it refused, so no others here.
pub const MOVE_A: u32 = 0x6762_E804;
pub const MOVE_B: u32 = 0x3CFE_F157;

pub const fn joaat(name: &str) -> u32 {
    let b = name.as_bytes();
    let (mut h, mut i) = (0u32, 0);
    while i < b.len() {
        h = h.wrapping_add(b[i] as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// A healthy player's health, and what the scripted blows and shots take. The third shot of `duel` is the headshot: the
/// wire has no mark for one, it is a hit with more damage than anyone has health.
pub const HEALTHY: i16 = 164;
pub const BODY_SHOT: u16 = 30;
pub const HEAD_SHOT: u16 = 200;
pub const PUNCH: u16 = 8;
pub const STAB: u16 = 25;
/// How long the victim lies dead before it is back.
pub const DEAD_MS: u64 = 4_000;

/// Lanes with a car get in first: this long at the door with MB_ENTERING, then seated and still until `INTRO_MS`.
pub const ENTER_MS: u64 = 3_000;
pub const INTRO_MS: u64 = 4_500;

/// What a lane's bot is doing at one moment, in its lane's frame: metres down the lane, to its right, and up; `yaw` 0
/// faces the far end and grows to the left, as headings do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Act {
    pub along: f32,
    pub side: f32,
    pub up: f32,
    pub yaw: f32,
    pub flags: u8,
    pub motion: u8,
    pub bits: u8,
    /// The item in its hand (0: none), and the point it aims at (along, side, up).
    pub held: u64,
    pub aim: Option<[f32; 3]>,
    pub entering: bool,
    pub seated: bool,
    /// Where its car is, for the lanes that have one.
    pub car: Option<Ride>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ride {
    pub along: f32,
    pub side: f32,
    pub yaw: f32,
    pub steer: f32,
    pub throttle: f32,
    pub brake: f32,
    pub handbrake: f32,
}

/// Something said once, at its moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cue {
    /// One shot at the point aimed at.
    Shoot,
    /// EVENT_MELEE: the fight starts or goes on (a move) or ends.
    Melee { on: bool, action: u32 },
    /// A HIT on its partner.
    Hit { damage: u16, weapon: u64 },
    Throw,
    /// The grenade thrown before goes off where it landed.
    Boom,
    /// It is somewhere else at once.
    Teleport,
}

/// How long one round takes; after it the script starts over from the same place.
pub fn round_ms(k: Kind) -> u64 {
    match k {
        Kind::CrouchShoot => 13_000,
        Kind::StrafeShoot => 8_000,
        Kind::Swap => 6_000,
        Kind::Duel | Kind::Victim => 12_000,
        Kind::Brawl | Kind::Rival => 10_000,
        Kind::Grab | Kind::Held => 12_000,
        Kind::Throw => 5_000,
        Kind::Fall => 6_000,
        Kind::Ragdoll => 10_000,
        Kind::Climb => 9_000,
        Kind::Cover => 10_000,
        Kind::Swim => 24_000,
        Kind::Chute => 14_000,
        Kind::Drift => 16_000,
        Kind::DriveBy | Kind::Gunner => 20_000,
        Kind::JumpOut => 24_000,
        _ => 1_000,
    }
}

/// The time before the first round: getting into the car.
pub fn intro_ms(k: Kind) -> u64 {
    if matches!(k, Kind::Drift | Kind::DriveBy | Kind::Gunner) { INTRO_MS } else { 0 }
}

/// Smooth from 0 to 1 while `t` goes from `a` to `b`, still at both ends.
fn ease(t: u64, a: u64, b: u64) -> f32 {
    let x = (t.saturating_sub(a) as f32 / (b - a) as f32).min(1.0);
    x * x * (3.0 - 2.0 * x)
}

/// There and back: 0 until `a`, 1 from `b` to `c`, 0 again from `d`.
fn there_and_back(t: u64, [a, b, c, d]: [u64; 4]) -> f32 {
    ease(t, a, b) - ease(t, c, d)
}

const DRIFT_RADIUS: f32 = 8.0;
const DRIFT_LAPS: f32 = 2.0;
const DRIFT_SLIP: f32 = 0.5;
pub const DRIVEBY_RADIUS: f32 = 12.0;
const DRIVEBY_LAPS: f32 = 2.0;
/// How far down the lanes the middle of each circle is.
const CIRCLE_M: f32 = 15.0;
/// How far apart the circles, and the nearest one and the first lane, stay.
const CLEAR_M: f32 = 6.0;

/// A car going round to the left of a point `middle` metres down its lane, `turned` radians from its start, its nose
/// `slip` further in than its path.
fn circle(middle: f32, radius: f32, turned: f32, slip: f32) -> Ride {
    Ride {
        along: middle + radius * turned.sin(),
        side: -radius * (1.0 - turned.cos()),
        yaw: turned + slip,
        ..Ride::default()
    }
}

/// Where the lanes that go round run: this far to the right of the first lane (so, to its left). Past the lanes' far end
/// there is grass and signs at the airport; on this side the runway is free.
pub fn beside_the_lanes(k: Kind) -> Option<f32> {
    match k {
        Kind::DriveBy => Some(-CLEAR_M),
        Kind::Drift => Some(-CLEAR_M - 2.0 * DRIVEBY_RADIUS - CLEAR_M),
        _ => None,
    }
}

/// How far to the left of the first lane the circles reach.
pub const BESIDE_M: f32 = 2.0 * (CLEAR_M + DRIVEBY_RADIUS + DRIFT_RADIUS);

/// The driver's door, or the passenger's, of a car: where who gets in or out stands.
pub fn door(c: &Ride, right: bool) -> (f32, f32) {
    let d = if right { 1.4 } else { -1.4 };
    (c.along + d * c.yaw.sin(), c.side + d * c.yaw.cos())
}

/// What `k` does `elapsed` ms after its start on a lane `length` long, `gap` from the next.
pub fn act(k: Kind, elapsed: u64, length: f32, gap: f32) -> Act {
    let intro = intro_ms(k);
    let t = if elapsed < intro { 0 } else { (elapsed - intro) % round_ms(k) };
    let mut a = Act { motion: MOTION_IDLE, ..Act::default() };
    let walk = |a: &mut Act| (a.flags, a.motion) = (1, MOTION_WALK);
    match k {
        Kind::CrouchShoot => {
            // Stands with a pistol, crouches, shoots from there, creeps 3 m on aiming and shooting, creeps back, stands up.
            a.held = PISTOL;
            a.along = 3.0f32.min(length) * there_and_back(t, [5_000, 8_000, 8_500, 11_500]);
            if (1_000..12_000).contains(&t) {
                a.bits = MB_DUCK;
                if (5_000..8_000).contains(&t) || (8_500..11_500).contains(&t) {
                    walk(&mut a);
                }
                a.flags |= F_DUCK;
            }
            if (2_000..8_000).contains(&t) {
                a.aim = Some([length, 0.0, 0.0]);
            } else if t >= 8_500 && t < 11_500 {
                a.yaw = PI;
            }
        }
        Kind::StrafeShoot => {
            // Side to side, facing and shooting down the lane.
            a.held = PISTOL;
            a.aim = Some([length, 0.0, 0.3]);
            a.side = (gap * 0.3).min(0.9) * (TAU * t as f32 / 4_000.0).sin();
            walk(&mut a);
        }
        Kind::Swap => {
            // Pistol, rifle, knife, nothing: the hands change every 1.5 s, the guns aimed the second half of each turn.
            a.held = [PISTOL, RIFLE, KNIFE, 0][(t / 1_500) as usize % 4];
            if t < 3_000 && t % 1_500 >= 700 {
                a.aim = Some([length, 0.0, 0.3]);
            }
        }
        Kind::Duel => {
            // `victim` stands down the lane on its right.
            a.held = PISTOL;
            let to = [victim_along(length), gap, if t >= 3_000 { 0.65 } else { 0.2 }];
            a.yaw = -to[1].atan2(to[0]);
            if (1_000..4_500).contains(&t) {
                a.aim = Some(to);
            }
        }
        Kind::Victim => {
            // What happens to it comes from the hits it is really told (synctest.rs).
            a.along = victim_along(length);
            a.yaw = PI - gap.atan2(a.along);
        }
        Kind::Brawl => {
            a.side = (gap - FIGHT_M) / 2.0;
            a.yaw = -FRAC_PI_2;
            a.held = if (5_000..8_500).contains(&t) { KNIFE } else { 0 };
        }
        Kind::Rival => {
            a.side = -(gap - FIGHT_M) / 2.0;
            a.yaw = FRAC_PI_2;
        }
        Kind::Grab => {
            // Takes hold of `held`, drags them back 3 m, throws them and walks back to its place.
            a.side = (gap - GRAB_M) / 2.0;
            a.yaw = -FRAC_PI_2;
            a.along = 3.0 * there_and_back(t, [2_000, 6_000, 8_500, 11_500]);
            if (2_000..6_000).contains(&t) || (8_500..11_500).contains(&t) {
                walk(&mut a);
            }
        }
        Kind::Held => {
            a.yaw = FRAC_PI_2;
            a.side = -(gap - GRAB_M) / 2.0 + 1.5 * there_and_back(t, [6_000, 7_000, 9_000, 11_000]);
            a.along = 3.0 * there_and_back(t, [2_000, 6_000, 8_500, 11_500]);
            if (6_000..8_000).contains(&t) {
                a.motion = MOTION_RAGDOLL;
            } else if (2_000..6_000).contains(&t) || (8_500..11_500).contains(&t) {
                walk(&mut a);
            }
        }
        Kind::Throw => {
            if (500..4_000).contains(&t) {
                a.held = GRENADE;
            }
            if (1_000..2_000).contains(&t) {
                a.aim = Some([length, 0.0, 0.0]);
            }
        }
        Kind::Fall => {
            // Put 6 m up, falls, lands, stands.
            let s = t.saturating_sub(1_000) as f32 / 1_000.0;
            let up = FALL_M - 0.5 * GRAVITY * s * s;
            if t >= 1_000 && up > 0.0 {
                a.up = up;
                (a.flags, a.motion) = (F_FALL, MOTION_FALL);
            }
        }
        Kind::Ragdoll => {
            // Runs, is knocked down and slides, lies there, gets up and walks back.
            let run = (length * 0.6).min(8.0);
            a.along = run * ease(t, 500, 3_000) * 0.8 + run * 0.2 * ease(t, 2_600, 3_800) - run * ease(t, 6_000, 9_500);
            match t {
                500..2_600 => (a.flags, a.motion) = (2, MOTION_RUN),
                2_600..5_000 => a.motion = MOTION_RAGDOLL,
                6_000..9_500 => {
                    walk(&mut a);
                    a.yaw = PI;
                }
                _ => {}
            }
        }
        Kind::Climb => {
            // Up on the roof of its own car, parked across the lane, stands there, walks to the edge and drops off.
            a.car = Some(parked_across(CLIMB_CAR_M));
            let s = t.saturating_sub(6_000) as f32 / 1_000.0;
            let down = ROOF_M - 0.5 * GRAVITY * s * s;
            // Past the side of the car: falling any nearer, its copy falls onto the roof.
            let edge = CLIMB_CAR_M - CAR_SIDE_M;
            match t {
                // As long as the game's own climb takes.
                1_000..3_500 => {
                    a.up = ROOF_M * ease(t, 1_000, 3_500);
                    a.along = CLIMB_CAR_M * ease(t, 1_000, 3_500);
                    (a.flags, a.motion) = (F_CLIMB, MOTION_CLIMB);
                }
                3_500..6_000 => {
                    (a.up, a.along) = (ROOF_M, CLIMB_CAR_M + (edge - CLIMB_CAR_M) * ease(t, 4_800, 6_000));
                    if t >= 4_300 {
                        a.yaw = PI;
                    }
                    if t >= 4_800 {
                        walk(&mut a);
                    }
                }
                6_000.. => {
                    a.along = edge - 0.5 * ease(t, 6_000, 6_500) - (edge - 0.5) * ease(t, 7_300, 7_900);
                    a.yaw = if t < 8_200 { PI } else { 0.0 };
                    if down > 0.0 {
                        a.up = down;
                        (a.flags, a.motion) = (F_FALL, MOTION_FALL);
                    } else if (7_300..7_900).contains(&t) {
                        walk(&mut a);
                    }
                }
                _ => {}
            }
        }
        Kind::Cover => {
            // Runs to its own car, parked across the lane, takes cover behind it, shoots over it, runs back.
            let far = length.min(10.0);
            a.car = Some(parked_across(far + 1.5));
            a.held = PISTOL;
            a.along = far * there_and_back(t, [500, 3_500, 6_500, 9_500]);
            match t {
                500..3_500 => (a.flags, a.motion) = (2, MOTION_RUN),
                3_500..6_500 => {
                    a.motion = MOTION_COVER;
                    if (4_500..6_000).contains(&t) {
                        a.aim = Some([length + 5.0, 0.0, 0.3]);
                    }
                }
                6_500..9_500 => {
                    (a.flags, a.motion) = (2, MOTION_RUN);
                    a.yaw = PI;
                }
                _ => {}
            }
        }
        Kind::Swim => {
            a.along = length.min(12.0) * there_and_back(t, [1_000, 11_000, 13_000, 23_000]);
            a.yaw = if t >= 12_000 { PI } else { 0.0 };
            (a.flags, a.motion) = (F_SWIM, MOTION_SWIM);
        }
        Kind::Chute => {
            // Put 60 m up: free fall for 2 s, the chute open to the ground, then on foot.
            let s = t.saturating_sub(1_000) as f32 / 1_000.0;
            let up = if s < 2.0 { CHUTE_M - 0.5 * GRAVITY * s * s } else { CHUTE_M - 2.0 * GRAVITY - 5.0 * (s - 2.0) };
            if t >= 1_000 && up > 0.0 {
                a.up = up;
                (a.flags, a.motion) = (F_FALL, MOTION_PARACHUTE);
                a.bits = if s >= 2.0 { MB_CHUTE_OPEN } else { 0 };
            }
        }
        Kind::Drift => {
            // Laps with the tail out: the nose further in than the path, the wheel turned against it.
            let u = if elapsed < intro { 0.0 } else { ease(t, 0, round_ms(k)) };
            let on = (u * (1.0 - u) * 4.0).min(1.0);
            let mut c = circle(CIRCLE_M, DRIFT_RADIUS, u * DRIFT_LAPS * TAU, DRIFT_SLIP * on);
            (c.steer, c.throttle, c.handbrake) = (0.6 * on, on, if (6_000..10_000).contains(&t) { 1.0 } else { 0.0 });
            seat(&mut a, c, elapsed, false);
        }
        Kind::DriveBy => {
            // Laps shooting out of the window at the middle of the circle.
            let u = if elapsed < intro { 0.0 } else { ease(t, 0, round_ms(k)) };
            let on = (u * (1.0 - u) * 4.0).min(1.0);
            let mut c = circle(CIRCLE_M, DRIVEBY_RADIUS, u * DRIVEBY_LAPS * TAU, 0.0);
            (c.steer, c.throttle) = (-0.4 * on, on);
            seat(&mut a, c, elapsed, false);
            if a.seated {
                a.held = PISTOL;
                if elapsed >= intro && (3_000..17_000).contains(&t) {
                    a.aim = Some([CIRCLE_M, -DRIVEBY_RADIUS, 0.0]);
                }
            }
        }
        Kind::Gunner => {
            // In the seat beside `driveby`'s driver, shooting outwards. In the game a passenger is where their copy of the
            // car is: synctest.rs puts it where it sees the car.
            let d = act(Kind::DriveBy, elapsed, length, gap);
            if let Some(c) = d.car {
                seat(&mut a, c, elapsed, true);
                a.car = None;
                if a.seated {
                    a.held = PISTOL;
                    if elapsed >= intro && (4_000..16_000).contains(&t) {
                        a.aim = Some([c.along + OUT_M * c.yaw.sin(), c.side + OUT_M * c.yaw.cos(), 0.0]);
                    }
                }
            }
        }
        Kind::JumpOut => {
            // Gets in, drives off, jumps out while it goes, rolls; the car stops by itself; walks to it and brings it back.
            let far = length.max(12.0);
            // The car is a third of the way at the jump, still going at its fastest.
            let mut c = Ride { along: far * there_and_back(t, [4_500, 8_500, 18_500, 23_500]), side: 0.0, ..Ride::default() };
            let door_at = |t| far * ease(t, 4_500, 8_500);
            match t {
                0..3_000 => {
                    (a.along, a.side) = door(&c, false);
                    a.entering = true;
                }
                3_000..OUT_AT => {
                    (a.along, a.side, a.seated) = (c.along, c.side, true);
                    c.throttle = if t >= 4_500 { 1.0 } else { 0.0 };
                    if t >= OUT_AT - 300 {
                        a.bits = MB_LEAVING;
                    }
                }
                OUT_AT..8_500 => {
                    // It goes on the way the car went, slowing down.
                    a.side = -1.4;
                    a.along = door_at(OUT_AT) + 2.5 * ease(t, OUT_AT - 1_000, 8_000) - 2.5 * ease(OUT_AT, OUT_AT - 1_000, 8_000);
                    a.motion = MOTION_RAGDOLL;
                }
                8_500..13_500 => {
                    let from = door_at(OUT_AT) + 2.5 - 2.5 * ease(OUT_AT, OUT_AT - 1_000, 8_000);
                    a.side = -1.4;
                    a.along = from + (far - from) * ease(t, 9_500, 13_500);
                    if t >= 9_500 {
                        walk(&mut a);
                    }
                }
                13_500..16_500 => {
                    (a.along, a.side) = door(&c, false);
                    a.entering = true;
                }
                16_500..23_700 => {
                    (a.along, a.side, a.seated) = (c.along, c.side, true);
                    c.brake = if t >= 18_500 { 1.0 } else { 0.0 };
                    if t >= 23_600 {
                        a.bits = MB_LEAVING;
                    }
                }
                _ => (a.along, a.side) = door(&c, false),
            }
            a.car = Some(c);
        }
        _ => {}
    }
    a
}

/// jumpout: when it jumps.
pub const OUT_AT: u64 = 6_000;
/// gunner: how far out of its window it aims.
pub const OUT_M: f32 = 15.0;
const GRAVITY: f32 = 9.8;
pub const FALL_M: f32 = 6.0;
pub const CHUTE_M: f32 = 60.0;
/// climb: the middle of the car it climbs, down the lane, and how high it stands on it: the roof of
/// the default car as measured in the game (2026-12-22). Another `--car-model` may have it higher or lower.
pub const CLIMB_CAR_M: f32 = 2.0;
pub const ROOF_M: f32 = 1.7;
/// climb: how far from the middle of the car it steps off: the default car is 1.21 m wide on each side.
const CAR_SIDE_M: f32 = 1.3;
/// How close the two of a fight and of a grab stand.
pub const FIGHT_M: f32 = 1.1;
pub const GRAB_M: f32 = 0.6;

fn victim_along(length: f32) -> f32 {
    length.min(12.0)
}

/// A car standing across the lane, its middle `along` metres down it, the handbrake on.
fn parked_across(along: f32) -> Ride {
    Ride { along, yaw: FRAC_PI_2, handbrake: 1.0, ..Ride::default() }
}

/// At its car's door while it gets in, then in its seat.
fn seat(a: &mut Act, c: Ride, elapsed: u64, right: bool) {
    a.yaw = c.yaw;
    a.car = Some(c);
    if elapsed < ENTER_MS {
        (a.along, a.side) = door(&c, right);
        a.entering = true;
    } else {
        (a.along, a.side) = (c.along, c.side);
        a.seated = true;
    }
}

/// What `k` says in a round, in order: (ms into the round, what).
pub fn cues(k: Kind) -> Vec<(u64, Cue)> {
    let shots = |from: u64, n: u64, every: u64| (0..n).map(move |i| (from + i * every, Cue::Shoot));
    let blow = |at: u64, action, damage, weapon| [(at, Cue::Melee { on: true, action }), (at + 200, Cue::Hit { damage, weapon })];
    let end = Cue::Melee { on: false, action: 0 };
    match k {
        Kind::CrouchShoot => shots(2_600, 4, 300).chain(shots(6_000, 3, 600)).collect(),
        Kind::StrafeShoot => shots(500, 15, 500).collect(),
        Kind::Duel => [(1_600, BODY_SHOT), (2_300, BODY_SHOT), (3_600, HEAD_SHOT)]
            .into_iter()
            .flat_map(|(at, damage)| [(at, Cue::Shoot), (at + 50, Cue::Hit { damage, weapon: PISTOL })])
            .collect(),
        Kind::Brawl => {
            let mut v = vec![(1_000, Cue::Melee { on: true, action: 0 })];
            v.extend(blow(1_600, MOVE_A, PUNCH, 0));
            v.extend(blow(3_200, MOVE_B, PUNCH, 0));
            v.extend(blow(5_800, MOVE_A, STAB, KNIFE));
            v.push((8_400, end));
            v
        }
        Kind::Rival => {
            let mut v = vec![(1_000, Cue::Melee { on: true, action: 0 })];
            v.extend(blow(2_400, MOVE_B, PUNCH, 0));
            v.extend(blow(4_000, MOVE_A, PUNCH, 0));
            v.push((8_400, end));
            v
        }
        Kind::Grab => {
            let mut v = vec![(1_000, Cue::Melee { on: true, action: MOVE_A })];
            v.extend(blow(5_800, MOVE_B, PUNCH, 0));
            v.push((7_000, end));
            v
        }
        Kind::Throw => vec![(2_000, Cue::Throw), (3_500, Cue::Boom)],
        Kind::Fall | Kind::Chute => vec![(1_000, Cue::Teleport)],
        Kind::Cover => shots(4_700, 3, 400).collect(),
        Kind::DriveBy => shots(3_200, 23, 600).collect(),
        Kind::Gunner => shots(4_100, 24, 500).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synctest::STUNTS;

    #[test]
    fn hashes_are_the_ones_the_client_has() {
        assert_eq!(joaat("weaponspec_autorifle_assault_default") as u64, RIFLE);
        assert_eq!(joaat("weaponspec_melee_knife_default") as u64, KNIFE);
        assert_ne!(KNIFE, GRENADE);
    }

    /// No script jumps: between two sends it moves no faster than what it does allows, except where it says it teleports,
    /// also over the end of a round.
    /// The circles keep clear of the lanes and of each other: a car (5 m long, drawn up to a few metres off) on one never
    /// meets one on another.
    #[test]
    fn circles_are_clear_of_the_other_cars() {
        let sides = |k: Kind| {
            let at = beside_the_lanes(k).unwrap();
            let cars = (0..intro_ms(k) + round_ms(k)).step_by(50).filter_map(move |t| act(k, t, 25.0, 3.0).car);
            cars.fold((f32::MAX, f32::MIN), |(lo, hi), c| (lo.min(at + c.side), hi.max(at + c.side)))
        };
        let (drift, driveby) = (sides(Kind::Drift), sides(Kind::DriveBy));
        assert!(driveby.1 <= -5.9, "driveby reaches {:.1} m", driveby.1);
        assert!(drift.1 <= driveby.0 - 5.9, "drift reaches {:.1} m, driveby {:.1} m", drift.1, driveby.0);
        assert!(drift.0 >= -BESIDE_M - 0.1, "drift goes out to {:.1} m", drift.0);
    }

    #[test]
    fn scripts_have_no_jumps() {
        for k in STUNTS {
            for (length, gap) in [(25.0, 3.0), (10.0, 1.8)] {
                let start = intro_ms(k);
                let mut last = act(k, 0, length, gap);
                for step in 1..=(start + 2 * round_ms(k)) / 50 {
                    let t = step * 50;
                    let a = act(k, t, length, gap);
                    let jumped = cues(k).iter().any(|c| c.1 == Cue::Teleport && t >= start && (t - start) % round_ms(k) == c.0);
                    // Getting in and out of a car is a step to or from its seat.
                    let door = last.seated != a.seated;
                    let d = ((a.along - last.along).powi(2) + (a.side - last.side).powi(2) + (a.up - last.up).powi(2)).sqrt();
                    let limit = if door { 1.7 } else { 25.0 * 0.05 };
                    assert!(jumped || d <= limit, "{} at {t}: {d:.2} m", k.name());
                    if let (Some(c), Some(l)) = (a.car, last.car) {
                        let d = (c.along - l.along).hypot(c.side - l.side);
                        assert!(d <= 16.0 * 0.05, "{} car at {t}: {d:.2} m", k.name());
                        assert_eq!(a.seated, a.seated && (a.along - c.along).hypot(a.side - c.side) < 0.01);
                    }
                    assert!([a.along, a.side, a.up, a.yaw].iter().all(|v| v.is_finite()));
                    last = a;
                }
            }
        }
    }

    /// Cues are in order, inside their round, and a shot is only fired aiming with a gun in hand.
    #[test]
    fn cues_fit_what_it_does() {
        for k in STUNTS {
            let cues = cues(k);
            assert!(cues.windows(2).all(|w| w[0].0 <= w[1].0), "{}", k.name());
            for (at, cue) in cues {
                assert!(at + 50 < round_ms(k), "{}", k.name());
                let a = act(k, intro_ms(k) + at, 25.0, 3.0);
                if cue == Cue::Shoot {
                    assert!(a.aim.is_some() && a.held != 0, "{} at {at}", k.name());
                }
            }
        }
    }

    #[test]
    fn who_drives_faces_the_way_it_goes() {
        for t in (INTRO_MS + 6_000..INTRO_MS + 14_000).step_by(500) {
            let (a, b) = (act(Kind::DriveBy, t, 25.0, 3.0).car.unwrap(), act(Kind::DriveBy, t + 50, 25.0, 3.0).car.unwrap());
            let (da, ds) = (b.along - a.along, b.side - a.side);
            let way = (-ds).atan2(da);
            let off = (way - a.yaw).sin().abs();
            assert!(off < 0.1 && (way - a.yaw).cos() > 0.0, "at {t}: path {way:.2}, nose {:.2}", a.yaw);
        }
    }
}
