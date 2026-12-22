//! Watches the `--synctest` bots as another player's client would, and says what is wrong with what arrived.
//!
//! [`Watch`] is fed the observer's own `Client` every frame and keeps what it saw of each `sync-*` bot: every pose, every
//! change of a node, every event. [`Watch::report`] then checks each lane against what its bot sets out to do. It judges
//! what the protocol delivers. What a game draws from it is not seen here.

use std::collections::{BTreeMap, BTreeSet};

use vimp_proto::client::Client;
use vimp_proto::{
    read_controls, read_explosion, read_health, read_melee, read_motion, read_projectile, read_shot, read_vehicle, read_weapon,
    Pose, ENTITY_VEHICLE, EVENT_ENTER_VEHICLE, EVENT_EXPLOSION, EVENT_JUMP, EVENT_LEAVE_VEHICLE, EVENT_MELEE, EVENT_PROJECTILE,
    EVENT_RELOAD, EVENT_SHOOT, EVENT_TELEPORT, F_CLIMB, F_DUCK, F_FALL, F_JUMP, F_SWIM, F_VEHICLE, MB_CHUTE_OPEN, MB_DUCK,
    MB_ENTERING, MB_INJURED, MB_LEAVING, MOTION_CLIMB, MOTION_COVER, MOTION_DEAD, MOTION_FALL, MOTION_IDLE, MOTION_JUMP,
    MOTION_PARACHUTE, MOTION_RAGDOLL, MOTION_RUN, MOTION_SPRINT, MOTION_SWIM, MOTION_VEHICLE, MOTION_WALK, NODE_CONTROLS,
    NODE_HEALTH, NODE_IDENTITY, NODE_LOADOUT, NODE_MOTION, NODE_VEHICLE, NODE_VEHSTATE, NODE_WEAPON,
};

use crate::stunts::{self, KNIFE, MOVE_A, MOVE_B, PISTOL, RIFLE};
use crate::synctest::{available_lanes, Kind, PREFIX};

/// Long enough for every lane to do all it does at least once.
pub const WATCH_MS: u64 = 55_000;

/// What was seen of one entity (a bot, or a bot's car).
#[derive(Default, Debug, Clone)]
pub struct Seen {
    pub owner: u16,
    pub vehicle: bool,
    /// Poses by the shared-clock time they were taken at.
    pub poses: BTreeMap<u32, Pose>,
    /// Node kind -> each value it took, with the shared-clock time the observer had it.
    pub nodes: BTreeMap<u8, Vec<(u32, Vec<u8>)>>,
    versions: BTreeMap<u8, u16>,
    /// (time it happened, kind, data), in the order they came.
    pub events: Vec<(u32, u8, Vec<u8>)>,
}

#[derive(Default, Debug, Clone)]
pub struct Watch {
    pub seen: BTreeMap<u16, Seen>,
    pub names: BTreeMap<u16, String>,
    /// The shared clock at the last look.
    pub last: u32,
    /// The network loses nothing: every pose has to come.
    pub clean: bool,
}

/// What a lane got wrong; none: it passed.
#[derive(Debug, Clone)]
pub struct Verdict {
    pub kind: Kind,
    pub problems: Vec<String>,
}

impl Watch {
    /// Takes in what `cl` knows now; takes its events. Call every frame.
    pub fn look(&mut self, cl: &mut Client, now: u64) {
        let events = std::mem::take(&mut cl.events);
        let Some(t) = cl.server_now(now) else { return };
        self.last = t;
        for (net, r) in &cl.remotes {
            let s = self.seen.entry(*net).or_default();
            s.owner = r.owner;
            s.vehicle = r.kind == ENTITY_VEHICLE;
            for (node, (version, data)) in &r.nodes {
                if s.versions.get(node) != Some(version) {
                    s.versions.insert(*node, *version);
                    s.nodes.entry(*node).or_default().push((t, data.clone()));
                    if *node == NODE_IDENTITY {
                        self.names.insert(*net, String::from_utf8_lossy(data).into_owned());
                    }
                }
            }
            for i in (0..r.timeline.len()).rev() {
                let Some((at, p)) = r.timeline.nth(i) else { break };
                // Newest first: from here back all are known, but for a few that came late.
                if s.poses.insert(at, p).is_some() && i + 8 < r.timeline.len() {
                    break;
                }
            }
        }
        for (net, at, event, data) in events {
            self.seen.entry(net).or_default().events.push((at, event, data));
        }
    }

    pub fn net_of(&self, k: Kind) -> Option<u16> {
        self.names.iter().find(|(_, n)| n.strip_prefix(PREFIX) == Some(k.name())).map(|n| *n.0)
    }

    /// The car of `k`'s bot (its last one: `synctest:go` takes a new one).
    fn car_of(&self, k: Kind) -> Option<(u16, &Seen)> {
        let me = self.net_of(k)?;
        self.seen.iter().filter(|(_, s)| s.vehicle && s.owner == me).max_by_key(|(_, s)| s.poses.keys().next_back()).map(|(n, s)| (*n, s))
    }

    /// Every lane that was seen, in canonical order.
    pub fn lanes(&self) -> Vec<Kind> {
        available_lanes().filter(|k| self.net_of(*k).is_some()).collect()
    }

    /// The verdict on each of `lanes`; one that was never seen fails.
    pub fn report(&self, lanes: &[Kind]) -> Vec<Verdict> {
        lanes.iter().map(|&kind| Verdict { kind, problems: self.problems(kind) }).collect()
    }

    fn problems(&self, k: Kind) -> Vec<String> {
        let mut c = Check { bad: Vec::new(), clean: self.clean };
        let Some(me) = self.net_of(k).and_then(|n| self.seen.get(&n)) else {
            return vec!["never seen".into()];
        };
        c.common(k, me);
        self.lane(k, me, &mut c);
        c.bad
    }

    fn lane(&self, k: Kind, me: &Seen, c: &mut Check) {
        let partner = k.partner().and_then(|p| self.net_of(p)).unwrap_or(0);
        let them = self.seen.get(&partner);
        let speed = me.top_speed();
        let shots = me.count(EVENT_SHOOT);
        match k {
            Kind::Walk => c.goes(me, MOTION_WALK, 1.2, 1.7),
            Kind::Run => c.goes(me, MOTION_RUN, 4.5, 5.5),
            Kind::Sprint => c.goes(me, MOTION_SPRINT, 6.0, 7.0),
            Kind::Crouch => {
                c.goes(me, MOTION_WALK, 0.8, 1.3);
                c.crouches(me);
                let upright = me.poses.values().filter(|p| p.flags & 3 != 0 && p.flags & F_DUCK == 0).count();
                c.want(upright == 0, || format!("walks upright in {upright} poses"));
            }
            Kind::Aim => {
                c.goes(me, MOTION_WALK, 1.2, 1.7);
                c.want(me.weapons().len() > 20 && me.weapons().iter().skip(1).all(|w| w.1 == PISTOL && w.2.is_some()), || "stops aiming its pistol".into());
            }
            Kind::Jump | Kind::RunJump => {
                let jumps: Vec<u32> = me.events.iter().filter(|e| e.1 == EVENT_JUMP).map(|e| e.0).collect();
                c.want(jumps.len() >= 4, || format!("only {} jumps", jumps.len()));
                c.want(me.states().contains(&MOTION_JUMP), || "the jump motion never comes".into());
                let ground = me.ground();
                for t in &jumps {
                    let air: Vec<&Pose> = me.poses.range(*t..t + 700).map(|p| p.1).collect();
                    if air.len() < 5 {
                        continue; // at the very end of the watch
                    }
                    let top = air.iter().map(|p| p.pos[2] - ground).fold(0.0, f32::max);
                    // On a bad network the poses at the top may be the ones lost.
                    let least = if self.clean { 0.35 } else { 0.1 };
                    c.want((least..0.8).contains(&top), || format!("a jump goes {top:.2} m up"));
                    c.want(air.iter().any(|p| p.flags & F_JUMP != 0), || "a jump without the jump flag".into());
                    let v = air.iter().map(|p| p.vel[0].hypot(p.vel[1])).fold(f32::MAX, f32::min);
                    let ok = if k == Kind::Jump { v < 0.1 } else { v > 3.0 };
                    c.want(ok, || format!("a jump at {v:.1} m/s"));
                }
            }
            Kind::Shoot => {
                c.shoots(me, 40, PISTOL);
                c.want(speed < 0.1, || "moves".into());
            }
            Kind::Melee => {
                let m = me.melees();
                c.want(m.len() >= 8, || format!("only {} fight events", m.len()));
                c.want(m.windows(2).all(|w| w[0].0 != w[1].0), || "a fight starts twice or ends twice".into());
                c.want(partner != 0 && m.iter().all(|m| m.1 == partner), || "fights someone else than sync-shoot".into());
            }
            Kind::Rifle => {
                c.shoots(me, 15, RIFLE);
                c.want(me.events.iter().filter(|e| e.1 == EVENT_SHOOT).all(|e| e.2.get(12) == Some(&3)), || "a burst without its count of 3".into());
                c.holds(me, &[0, RIFLE]);
                c.want(me.nodes.contains_key(&NODE_LOADOUT), || "never says what it carries".into());
            }
            Kind::Reload => {
                c.shoots(me, 25, PISTOL);
                let reloads: Vec<u32> = me.events.iter().filter(|e| e.1 == EVENT_RELOAD).map(|e| e.0).collect();
                c.want(reloads.len() >= 6, || format!("only {} reloads", reloads.len()));
                for w in reloads.windows(2) {
                    let n = me.events.iter().filter(|e| e.1 == EVENT_SHOOT && (w[0]..w[1]).contains(&e.0)).count();
                    c.want(n == 4, || format!("{n} shots between two reloads, not 4"));
                }
            }
            Kind::Teleport => {
                let n = me.count(EVENT_TELEPORT);
                c.want(n >= 8, || format!("only {n} teleports"));
                c.want(me.span() > 5.0, || "never leaves its place".into());
            }
            Kind::Turn => {
                let ways: BTreeSet<i32> = me.poses.values().map(|p| (p.heading.rem_euclid(std::f32::consts::TAU) * 10.0) as i32).collect();
                c.want(ways.len() >= 4, || format!("only faces {} ways", ways.len()));
                c.want(me.span() < 0.1, || "moves while it turns".into());
            }
            Kind::Gait => {
                for m in [MOTION_IDLE, MOTION_WALK, MOTION_RUN, MOTION_SPRINT] {
                    c.want(me.states().contains(&m), || format!("motion {m} never comes"));
                }
            }
            Kind::StopTurn => {
                c.want((2.5..5.6).contains(&speed), || format!("runs at {speed:.1} m/s"));
                c.want(me.states().contains(&MOTION_RUN) && me.states().contains(&MOTION_WALK), || "never runs or never steps aside".into());
            }
            Kind::Injured => {
                c.want(me.bits() & MB_INJURED != 0, || "never limps".into());
                let hp: BTreeSet<i16> = me.healths().iter().map(|h| h.1).collect();
                c.want(hp.contains(&40) && hp.contains(&164), || format!("health {hp:?}, not 40 and 164"));
            }
            Kind::Car => {
                c.seated(me, self.car_of(k), -1);
                c.drives(self.car_of(k), 5.0, 11.0);
            }
            Kind::CarRide | Kind::Park => {
                c.seated(me, self.car_of(k), -1);
                c.drives(self.car_of(k), 5.0, 11.0);
                c.gets_in_and_out(me);
                if k == Kind::Park {
                    let tilted = self.car_of(k).is_some_and(|(_, s)| s.poses.values().any(|p| p.rot[0].abs() > 0.05));
                    c.want(tilted, || "its parked car never tilts".into());
                }
            }
            Kind::Steer => {
                c.seated(me, self.car_of(k), -1);
                let wheel: Vec<f32> = self.car_of(k).map(|(_, s)| s.controls()).unwrap_or_default().iter().map(|v| v[0]).collect();
                let (lo, hi) = (wheel.iter().copied().fold(0.0, f32::min), wheel.iter().copied().fold(0.0, f32::max));
                c.want(lo < -0.95 && hi > 0.95, || format!("the wheel only goes from {lo:.2} to {hi:.2}"));
                c.want(self.car_of(k).is_some_and(|(_, s)| s.top_speed() < 0.1), || "its parked car moves".into());
            }
            Kind::Hazards | Kind::Ambulance | Kind::Engine | Kind::Doors | Kind::Lights | Kind::VehHealth | Kind::Detach | Kind::TyreWindow | Kind::Dirt => {
                c.seated(me, self.car_of(k), -1);
                c.car_shows(k, self.car_of(k));
            }

            Kind::CrouchShoot => {
                c.crouches(me);
                c.shoots(me, 20, PISTOL);
                let up = me.events.iter().filter(|e| e.1 == EVENT_SHOOT).filter(|e| me.pose_near(e.0).is_some_and(|p| p.flags & F_DUCK == 0)).count();
                c.want(up == 0, || format!("{up} shots fired standing up"));
                let moving = me.poses.values().any(|p| p.flags & F_DUCK != 0 && p.vel[0].hypot(p.vel[1]) > 0.8);
                c.want(moving, || "never creeps".into());
                c.want(me.poses.values().any(|p| p.flags & F_DUCK == 0), || "never stands up".into());
            }
            Kind::StrafeShoot => {
                c.shoots(me, 70, PISTOL);
                c.want((0.8..1.6).contains(&speed), || format!("steps at {speed:.1} m/s"));
                let turned = me.poses.values().map(|p| p.heading).fold((f32::MAX, f32::MIN), |a, h| (a.0.min(h), a.1.max(h)));
                c.want(turned.1 - turned.0 < 0.01, || "turns while it steps aside".into());
            }
            Kind::Swap => {
                c.holds(me, &[PISTOL, RIFLE, KNIFE, 0]);
                let order: Vec<u64> = me.held().iter().map(|h| h.1).collect();
                let next = |w: u64| match w { PISTOL => RIFLE, RIFLE => KNIFE, KNIFE => 0, _ => PISTOL };
                // Only the newest state matters: one lost until the next replaced it is never seen.
                let clean = c.clean;
                let follows = |a: u64, b: u64| next(a) == b || (!clean && next(next(a)) == b);
                c.want(order.windows(2).all(|w| follows(w[0], w[1])), || "changes weapons out of order".into());
            }
            Kind::Duel => {
                c.shoots(me, 9, PISTOL);
                // Where its bullets went: the third of every round at head height.
                let z = me.ground();
                let high = me.events.iter().filter(|e| e.1 == EVENT_SHOOT).filter_map(|e| read_shot(&e.2)).filter(|p| p[2] > z + 0.5).count();
                c.want(high * 3 + 2 >= shots && high >= 3, || format!("{high} of {shots} shots at the head"));
            }
            Kind::Victim => {
                let h = me.healths();
                let seq: Vec<i16> = h.iter().map(|h| h.1).collect();
                let deaths = h.iter().filter(|h| h.2).count();
                c.want(deaths >= 3, || format!("dies {deaths} times, health {seq:?}"));
                let life = [stunts::HEALTHY, stunts::HEALTHY - stunts::BODY_SHOT as i16, stunts::HEALTHY - 2 * stunts::BODY_SHOT as i16, 0];
                // Every value in its turn. On a bad network two hits can come together, and only the second is seen.
                let place = |hp: i16| life.iter().position(|v| *v == hp);
                let follows = |a: i16, b: i16| match (place(a), place(b)) {
                    (Some(3), Some(0)) => true,
                    (Some(a), Some(b)) => b == a + 1 || (!self.clean && b > a && a < 3),
                    _ => false,
                };
                c.want(seq.windows(2).all(|w| follows(w[0], w[1])), || format!("health {seq:?}: a hit is missing or came twice"));
                c.want(me.states().contains(&MOTION_DEAD), || "never lies dead".into());
                c.want(h.iter().all(|h| h.2 == (h.1 == 0)), || "dead with health, or alive with none".into());
                let back = me.count(EVENT_TELEPORT);
                c.want(back + 1 >= deaths, || format!("{deaths} deaths, back {back} times"));
                // Each headshot is followed by the death it caused.
                let shots: Vec<u32> = them.map(|s| s.events.iter().filter(|e| e.1 == EVENT_SHOOT).map(|e| e.0).collect()).unwrap_or_default();
                for d in h.iter().filter(|h| h.2) {
                    let after = shots.iter().filter(|s| **s <= d.0).max().map(|s| d.0 - s);
                    c.want(after.is_some_and(|a| a < 2_500), || format!("dies {after:?} ms after the last shot"));
                }
            }
            Kind::Brawl | Kind::Rival => {
                c.fights(me, partner, 3);
                let moves: BTreeSet<u32> = me.melees().iter().map(|m| m.2).filter(|m| *m != 0).collect();
                c.want(moves == BTreeSet::from([MOVE_A, MOVE_B]), || format!("moves {moves:x?}"));
                let low = me.healths().iter().map(|h| h.1).min().unwrap_or(0);
                // brawl takes two punches, rival two punches and the knife.
                let least = stunts::HEALTHY - 2 * stunts::PUNCH as i16 - if k == Kind::Rival { stunts::STAB as i16 } else { 0 };
                c.want(low == least, || format!("health goes down to {low}, not {least}"));
                if k == Kind::Brawl {
                    c.holds(me, &[0, KNIFE]);
                    let knife = me.events.iter().filter(|e| e.1 == EVENT_MELEE).filter_map(|e| read_melee(&e.2)).any(|m| m.2 == KNIFE);
                    c.want(knife, || "never strikes with the knife".into());
                }
                c.near(me, them, stunts::FIGHT_M, 0.1);
            }
            Kind::Grab => {
                c.fights(me, partner, 2);
                c.want(me.span() > 2.5, || "never drags anyone".into());
            }
            Kind::Held => {
                c.want(me.states().contains(&MOTION_RAGDOLL), || "is never thrown".into());
                let low = me.healths().iter().map(|h| h.1).min().unwrap_or(0);
                c.want(low == stunts::HEALTHY - stunts::PUNCH as i16, || format!("health goes down to {low}"));
                // Held at arm's length until it is thrown, also while dragged.
                if let Some(them) = them {
                    let far = me.poses.iter().filter(|p| me.motion_at(*p.0) == Some(MOTION_WALK) && p.1.vel[0].hypot(p.1.vel[1]) > 0.5);
                    let worst = far.filter_map(|(t, p)| Some(flat(p, them.pose_within(*t, 60)?))).fold(0.0, f32::max);
                    // On a bad network the throw is known later than the poses that show it.
                    c.want(worst < if self.clean { 2.2 } else { 4.0 }, || format!("{worst:.1} m from who holds it"));
                }
            }
            Kind::Throw => {
                let thrown: Vec<(u32, [f32; 3], [f32; 3])> =
                    me.events.iter().filter(|e| e.1 == EVENT_PROJECTILE).filter_map(|e| read_projectile(&e.2).map(|p| (e.0, p.1, p.2))).collect();
                let blasts: Vec<(u32, [f32; 3])> =
                    me.events.iter().filter(|e| e.1 == EVENT_EXPLOSION).filter_map(|e| read_explosion(&e.2).map(|x| (e.0, x.0))).collect();
                c.want(thrown.len() >= 5 && blasts.len() + 1 >= thrown.len(), || format!("{} thrown, {} blasts", thrown.len(), blasts.len()));
                for (t, from, v) in &thrown {
                    let Some((at, p)) = blasts.iter().find(|b| b.0 >= *t) else { continue };
                    let s = (at - t) as f32 / 1000.0;
                    let land = [from[0] + v[0] * s, from[1] + v[1] * s, from[2] + v[2] * s - 4.9 * s * s];
                    let off = (land[0] - p[0]).hypot(land[1] - p[1]).hypot(land[2] - p[2]);
                    c.want(off < 1.5, || format!("a blast {off:.1} m from where the grenade came down"));
                }
                c.holds(me, &[0, stunts::GRENADE]);
            }
            Kind::Fall => {
                c.airborne(me, F_FALL, MOTION_FALL, stunts::FALL_M, 11.0);
                c.want(me.count(EVENT_TELEPORT) >= 6, || "is not put up again each round".into());
            }
            Kind::Chute => {
                c.airborne(me, F_FALL, MOTION_PARACHUTE, stunts::CHUTE_M, 20.5);
                c.want(me.bits() & MB_CHUTE_OPEN != 0, || "the parachute never opens".into());
                let slow = me.poses.iter().filter(|p| p.1.pos[2] > me.ground() + 1.0 && p.1.pos[2] < me.ground() + 38.0).map(|p| -p.1.vel[2]);
                let v = slow.fold(0.0, f32::max);
                c.want((4.0..6.0).contains(&v), || format!("comes down at {v:.1} m/s under the parachute"));
            }
            Kind::Climb => {
                c.airborne(me, F_CLIMB, MOTION_CLIMB, stunts::ROOF_M, 6.0);
                c.stands_by(me, self.car_of(k), MOTION_IDLE, 0.3);
                c.want(me.states().contains(&MOTION_FALL), || "never drops off".into());
            }
            Kind::Ragdoll => {
                c.want(me.states().contains(&MOTION_RAGDOLL) && me.states().contains(&MOTION_RUN), || "never runs and falls".into());
                let slides = me.poses.iter().any(|p| me.motion_at(*p.0) == Some(MOTION_RAGDOLL) && p.1.vel[0].hypot(p.1.vel[1]) > 0.5);
                c.want(slides, || "does not slide when it falls".into());
            }
            Kind::Cover => {
                c.want(me.states().contains(&MOTION_COVER), || "never takes cover".into());
                c.stands_by(me, self.car_of(k), MOTION_COVER, 1.7);
                c.shoots(me, 12, PISTOL);
            }
            Kind::Swim => {
                c.want(me.states().contains(&MOTION_SWIM), || "never swims".into());
                c.want(me.poses.values().all(|p| p.flags & F_SWIM != 0), || "poses without the swim flag".into());
                c.want((0.8..2.5).contains(&speed), || format!("swims at {speed:.1} m/s"));
            }
            Kind::Drift => {
                c.seated(me, self.car_of(k), -1);
                c.drives(self.car_of(k), 7.0, 11.0);
                let Some((_, car)) = self.car_of(k) else { return };
                // The nose is not where it goes: that is the drift.
                let slip = car.poses.values().filter(|p| p.vel[0].hypot(p.vel[1]) > 6.0).map(|p| {
                    let way = (-p.vel[0]).atan2(p.vel[1]);
                    let d = (p.heading - way).rem_euclid(std::f32::consts::TAU);
                    d.min(std::f32::consts::TAU - d)
                });
                let slip = slip.fold(0.0, f32::max);
                c.want((0.35..0.7).contains(&slip), || format!("slides {slip:.2} rad sideways"));
                let controls = car.controls();
                c.want(controls.iter().any(|v| v[3] > 0.9 && v[1] > 0.5), || "never pulls the handbrake at speed".into());
                c.want(controls.iter().any(|v| v[0] > 0.5), || "never steers against it".into());
                c.want(car.poses.values().any(|p| p.spin.is_some_and(|s| s[2] > 0.5)), || "its car's spin never comes".into());
            }
            Kind::DriveBy | Kind::Gunner => {
                let seat = if k == Kind::Gunner { 0 } else { -1 };
                let car = self.car_of(Kind::DriveBy);
                c.seated(me, car, seat);
                c.drives(car, 7.0, 13.0);
                // The gunner's aim sweeps round with the car at 25 m a second: a resend on a bad network and it is far behind.
                c.shoots_near(me, if k == Kind::Gunner { 45 } else { 25 }, PISTOL, if k == Kind::Gunner { 60.0 } else { 3.0 });
                let on_foot = me.events.iter().filter(|e| e.1 == EVENT_SHOOT).filter(|e| me.pose_near(e.0).is_some_and(|p| p.flags & F_VEHICLE == 0)).count();
                c.want(on_foot == 0, || format!("{on_foot} shots from outside the car"));
                let Some((_, car)) = car else { return };
                let from: Vec<f32> = me.events.iter().filter(|e| e.1 == EVENT_SHOOT).filter_map(|e| car.pose_near(e.0)).map(|p| p.vel[0].hypot(p.vel[1])).collect();
                c.want(from.iter().any(|v| *v > 6.0), || "never shoots at speed".into());
                let far = me.poses.iter().filter(|p| p.1.flags & F_VEHICLE != 0).filter_map(|(t, p)| Some(flat(p, car.pose_within(*t, 30)?))).fold(0.0, f32::max);
                // A passenger is where its own copy of the car is, a moment behind the driver's.
                c.want(far < if k == Kind::Gunner { 6.0 } else { 1.0 }, || format!("sits {far:.1} m from its car"));
            }
            Kind::JumpOut => {
                c.seated(me, self.car_of(k), -1);
                c.gets_in_and_out(me);
                let Some((_, car)) = self.car_of(k) else { return };
                let out = me.events.iter().filter(|e| e.1 == EVENT_LEAVE_VEHICLE);
                let v = out.filter_map(|e| car.pose_near(e.0)).map(|p| p.vel[0].hypot(p.vel[1])).fold(0.0, f32::max);
                c.want(v > 4.0, || format!("jumps out at {v:.1} m/s"));
                c.want(me.states().contains(&MOTION_RAGDOLL), || "never rolls".into());
            }
        }
    }
}

fn flat(a: &Pose, b: &Pose) -> f32 {
    (a.pos[0] - b.pos[0]).hypot(a.pos[1] - b.pos[1])
}

impl Seen {
    pub fn count(&self, event: u8) -> usize {
        self.events.iter().filter(|e| e.1 == event).count()
    }

    fn values<T>(&self, node: u8, read: impl Fn(&[u8]) -> Option<T>) -> Vec<(u32, T)> {
        self.nodes.get(&node).into_iter().flatten().filter_map(|(t, d)| Some((*t, read(d)?))).collect()
    }

    /// The pose taken nearest to `t`, if one was within 300 ms of it.
    pub fn pose_near(&self, t: u32) -> Option<&Pose> {
        self.pose_within(t, 300)
    }

    fn pose_within(&self, t: u32, ms: u32) -> Option<&Pose> {
        let near = self.poses.range(t.saturating_sub(ms)..=t.saturating_add(ms)).min_by_key(|p| p.0.abs_diff(t))?;
        Some(near.1)
    }

    fn top_speed(&self) -> f32 {
        self.poses.values().map(|p| p.vel[0].hypot(p.vel[1])).fold(0.0, f32::max)
    }

    /// How far apart the two farthest corners of where it was are, on the ground.
    fn span(&self) -> f32 {
        let of = |i: usize| self.poses.values().map(|p| p.pos[i]).fold((f32::MAX, f32::MIN), |a, v| (a.0.min(v), a.1.max(v)));
        let (x, y) = (of(0), of(1));
        (x.1 - x.0).hypot(y.1 - y.0)
    }

    fn ground(&self) -> f32 {
        self.poses.values().map(|p| p.pos[2]).fold(f32::MAX, f32::min)
    }

    fn motions(&self) -> Vec<(u32, (u8, u8, u16, i8))> {
        self.values(NODE_MOTION, read_motion)
    }

    fn states(&self) -> BTreeSet<u8> {
        self.motions().iter().map(|m| m.1 .0).collect()
    }

    /// Every motion bit it ever had.
    fn bits(&self) -> u8 {
        self.motions().iter().fold(0, |b, m| b | m.1 .1)
    }

    fn motion_at(&self, t: u32) -> Option<u8> {
        self.motions().iter().rev().find(|m| m.0 <= t).map(|m| m.1 .0)
    }

    /// (when, item, the point aimed at).
    fn weapons(&self) -> Vec<(u32, u64, Option<[f32; 3]>)> {
        let read = |d: &[u8]| {
            let (hash, aiming) = read_weapon(d)?;
            Some((hash, if aiming { read_shot(d.get(9..)?) } else { None }))
        };
        self.values(NODE_WEAPON, read).into_iter().map(|(t, (h, a))| (t, h, a)).collect()
    }

    /// What it held, each time it changed.
    fn held(&self) -> Vec<(u32, u64)> {
        let mut v: Vec<(u32, u64)> = self.weapons().iter().map(|w| (w.0, w.1)).collect();
        v.dedup_by_key(|w| w.1);
        v
    }

    fn healths(&self) -> Vec<(u32, i16, bool)> {
        self.values(NODE_HEALTH, read_health).into_iter().map(|(t, (hp, dead))| (t, hp, dead)).collect()
    }

    /// (phase, target, move) of each fight event.
    fn melees(&self) -> Vec<(u8, u16, u32)> {
        self.events.iter().filter(|e| e.1 == EVENT_MELEE).filter_map(|e| read_melee(&e.2)).map(|m| (m.0, m.1, m.4)).collect()
    }

    fn controls(&self) -> Vec<[f32; 4]> {
        self.values(NODE_CONTROLS, read_controls).into_iter().map(|c| c.1).collect()
    }
}

struct Check {
    bad: Vec<String>,
    clean: bool,
}

impl Check {
    fn want(&mut self, ok: bool, why: impl FnOnce() -> String) {
        if !ok {
            let why = why();
            // The same thing wrong many times over is said once.
            if self.bad.len() < 8 && !self.bad.contains(&why) {
                self.bad.push(why);
            }
        }
    }

    /// What must hold for any player: poses that keep coming, that move as fast as they say, and nodes that agree.
    fn common(&mut self, k: Kind, me: &Seen) {
        let (Some(first), Some(last)) = (me.poses.keys().next(), me.poses.keys().next_back()) else {
            self.want(false, || "no poses".into());
            return;
        };
        let secs = (last - first) as f32 / 1000.0;
        let hz = me.poses.len() as f32 / secs.max(0.1);
        // Sent at 20 a second; a third lost on the way in and again on the way out still leaves 9.
        let (least, longest) = if self.clean { (18.0, 200) } else { (7.0, 2_000) };
        self.want(hz >= least, || format!("only {hz:.1} poses a second"));
        let gap = me.poses.keys().zip(me.poses.keys().skip(1)).map(|(a, b)| b - a).max().unwrap_or(0);
        self.want(gap <= longest, || format!("{gap} ms without a pose"));

        // How far it went between two poses, against how fast they say it goes. Not over a teleport, nor stepping in or
        // out of a car.
        let moved: Vec<u32> = me.events.iter().filter(|e| matches!(e.1, EVENT_TELEPORT | EVENT_LEAVE_VEHICLE)).map(|e| e.0).collect();
        let (mut off, mut n) = (0, 0);
        // A passenger's game guesses where the car is while poses are missing, and corrects itself.
        let step = if k == Kind::Gunner && !self.clean { 4.0 } else { 1.5 };
        for ((ta, a), (tb, b)) in me.poses.iter().zip(me.poses.iter().skip(1)) {
            let dt = (tb - ta) as f32 / 1000.0;
            if dt > 0.12 || (a.flags ^ b.flags) & F_VEHICLE != 0 || moved.iter().any(|t| (*ta..=*tb).contains(t)) {
                continue;
            }
            n += 1;
            let worst = (0..3).map(|i| (b.pos[i] - a.pos[i] - (a.vel[i] + b.vel[i]) * 0.5 * dt).abs()).fold(0.0, f32::max);
            // 1.5 m/s of difference: a change of speed within one send.
            if worst > 1.5 * dt + 0.05 {
                off += 1;
                self.want(worst < step, || format!("jumps {worst:.1} m with no teleport"));
            }
        }
        self.want(off * 20 <= n, || format!("{off} of {n} steps do not match their speed"));
        // As the game gives headings; a little over, for a quantized one.
        self.want(me.poses.values().all(|p| (0.0..std::f32::consts::TAU + 0.01).contains(&p.heading)), || "a heading not from 0 to 2 pi".into());
        self.want(me.poses.values().all(|p| p.pos.iter().chain(&p.vel).all(|v| v.is_finite())), || "a pose that is not a number".into());

        let known = |s: &u8| *s <= MOTION_PARACHUTE;
        self.want(!me.states().is_empty() && me.states().iter().all(known), || "no motion, or one nobody knows".into());
        // Its events in the order they happened, none twice.
        self.want(me.events.windows(2).all(|w| w[0].0 <= w[1].0), || "events out of order".into());
        let mut once = BTreeSet::new();
        self.want(me.events.iter().all(|e| once.insert(e.clone())), || "an event came twice".into());
        if !k.fights() && k != Kind::Injured {
            self.want(me.healths().is_empty(), || "its health changes".into());
        }
    }

    /// It goes down its lane and back, at its speed, with its motion.
    fn goes(&mut self, me: &Seen, motion: u8, lo: f32, hi: f32) {
        let v = me.top_speed();
        self.want((lo..=hi).contains(&v), || format!("goes at {v:.1} m/s"));
        self.want(me.states().contains(&motion), || format!("motion {motion} never comes"));
        self.want(me.states().contains(&MOTION_IDLE), || "never stands".into());
        self.want(me.span() > 9.0, || format!("only goes {:.0} m", me.span()));
    }

    fn crouches(&mut self, me: &Seen) {
        self.want(me.bits() & MB_DUCK != 0, || "the crouch bit never comes".into());
        self.want(me.poses.values().any(|p| p.flags & F_DUCK != 0), || "the crouch flag never comes".into());
    }

    /// At least `n` shots, each while it holds `gun` and aims where the shot goes.
    fn shoots(&mut self, me: &Seen, n: usize, gun: u64) {
        self.shoots_near(me, n, gun, 3.0);
    }

    /// The same, the shot within `slack` metres of the aim.
    fn shoots_near(&mut self, me: &Seen, n: usize, gun: u64, slack: f32) {
        let shots: Vec<(u32, [f32; 3])> = me.events.iter().filter(|e| e.1 == EVENT_SHOOT).filter_map(|e| Some((e.0, read_shot(&e.2)?))).collect();
        self.want(shots.len() >= n, || format!("only {} shots", shots.len()));
        let aims = me.weapons();
        let late = if self.clean { 500 } else { 5_000 };
        let mut unaimed = 0;
        for &(t, at) in &shots {
            // The aim is sent 5 times a second and comes a little after it was taken, a few resends after on a bad network.
            let near = aims.iter().filter(|w| w.0 + 400 >= t && w.0 <= t + late && w.1 == gun).filter_map(|w| w.2);
            let off = near.map(|a| (a[0] - at[0]).hypot(a[1] - at[1]).hypot(a[2] - at[2])).fold(f32::MAX, f32::min);
            unaimed += usize::from(off == f32::MAX);
            self.want(off == f32::MAX || off < slack, || format!("a shot {off:.1} m from the aim"));
        }
        // Aims that come together on a bad network are one to who sees only the last.
        let few = if self.clean { 0 } else { shots.len() / 5 };
        self.want(unaimed <= few, || format!("{unaimed} of {} shots without its gun aimed", shots.len()));
    }

    fn holds(&mut self, me: &Seen, items: &[u64]) {
        let held: BTreeSet<u64> = me.held().iter().map(|h| h.1).collect();
        let want: BTreeSet<u64> = items.iter().copied().collect();
        self.want(held == want, || format!("holds {held:x?}, not {want:x?}"));
    }

    fn fights(&mut self, me: &Seen, partner: u16, rounds: usize) {
        let m = me.melees();
        let ends = m.iter().filter(|m| m.0 == 0).count();
        self.want(ends >= rounds, || format!("only {ends} fights ended"));
        self.want(partner != 0 && m.iter().all(|m| m.1 == partner), || "fights someone else than its partner".into());
    }

    /// The two stay `apart` metres from each other.
    fn near(&mut self, me: &Seen, them: Option<&Seen>, apart: f32, slack: f32) {
        let Some(them) = them else { return self.want(false, || "its partner was never seen".into()) };
        let d: Vec<f32> = me.poses.iter().filter_map(|(t, p)| Some(flat(p, them.pose_within(*t, 60)?))).collect();
        let off = d.iter().filter(|d| (**d - apart).abs() > slack).count();
        self.want(!d.is_empty() && off == 0, || format!("{off} of {} poses not {apart} m from its partner", d.len()));
    }

    fn airborne(&mut self, me: &Seen, flag: u8, motion: u8, height: f32, fastest: f32) {
        self.want(me.states().contains(&motion), || format!("motion {motion} never comes"));
        self.want(me.poses.values().any(|p| p.flags & flag != 0), || format!("flag {flag} never comes"));
        let top = me.poses.values().map(|p| p.pos[2]).fold(f32::MIN, f32::max) - me.ground();
        self.want((height * 0.75..=height + 0.1).contains(&top), || format!("goes {top:.1} m up, not {height}"));
        let v = me.poses.values().map(|p| -p.vel[2]).fold(0.0, f32::max);
        self.want(v > fastest * 0.5 && v <= fastest, || format!("comes down at {v:.1} m/s"));
    }

    /// Its parked car is where it needs it: some time in `motion` it is within `near` metres of the car's middle.
    fn stands_by(&mut self, me: &Seen, car: Option<(u16, &Seen)>, motion: u8, near: f32) {
        let Some((_, car)) = car else { return self.want(false, || "its car was never seen".into()) };
        self.want(car.top_speed() < 0.1, || "its parked car moves".into());
        let Some(at) = car.poses.values().next_back() else { return self.want(false, || "its car has no place".into()) };
        let there = me.poses.iter().filter(|p| me.motion_at(*p.0) == Some(motion));
        let least = there.map(|p| flat(p.1, at)).fold(f32::MAX, f32::min);
        self.want(least < near, || format!("{least:.1} m from its car at the nearest"));
    }

    /// It sits in `car`, in `seat`, and its poses go with it.
    fn seated(&mut self, me: &Seen, car: Option<(u16, &Seen)>, seat: i8) {
        let Some((net, _)) = car else { return self.want(false, || "its car was never seen".into()) };
        let sits = me.values(NODE_VEHICLE, read_vehicle);
        self.want(sits.iter().any(|v| v.1 == (net, seat)), || format!("never in seat {seat} of its car"));
        self.want(sits.iter().all(|v| v.1 .0 == 0 || v.1 == (net, seat)), || "sits in another car or seat".into());
        self.want(me.states().contains(&MOTION_VEHICLE), || "the motion of sitting in a car never comes".into());
        self.want(me.bits() & MB_ENTERING != 0, || "never seen getting in".into());
        // On a bad network it may have got in just before it was first seen: MB_ENTERING, a state, still says it.
        self.want(me.count(EVENT_ENTER_VEHICLE) > 0 || !self.clean, || "gets in without the event".into());
        self.want(me.poses.values().any(|p| p.flags & F_VEHICLE != 0), || "the vehicle flag never comes".into());
    }

    fn drives(&mut self, car: Option<(u16, &Seen)>, lo: f32, hi: f32) {
        let Some((_, car)) = car else { return };
        let v = car.top_speed();
        self.want((lo..=hi).contains(&v), || format!("its car goes at {v:.1} m/s"));
        self.want(car.controls().iter().any(|c| c[1] > 0.5), || "never on the throttle".into());
    }

    fn gets_in_and_out(&mut self, me: &Seen) {
        let (inn, out) = (me.count(EVENT_ENTER_VEHICLE), me.count(EVENT_LEAVE_VEHICLE));
        self.want(inn >= 2 && out >= 1 && inn.abs_diff(out) <= 1, || format!("gets in {inn} times and out {out}"));
        self.want(me.bits() & MB_LEAVING != 0, || "never says it is getting out".into());
        self.want(me.values(NODE_VEHICLE, read_vehicle).iter().any(|v| v.1 .0 == 0), || "never on foot again".into());
    }

    /// Each thing the parked cars show, by the bytes of VEHSTATE (docs/PROTOCOL.md): doors open, doors gone, tyres,
    /// windows, body, engine, flags, 4 more, flags2, dirt.
    fn car_shows(&mut self, k: Kind, car: Option<(u16, &Seen)>) {
        let states: Vec<Vec<u8>> = car.map(|(_, s)| s.nodes.get(&NODE_VEHSTATE).into_iter().flatten().map(|n| n.1.clone()).collect()).unwrap_or_default();
        let is = |f: &dyn Fn(&[u8]) -> bool| states.iter().any(|s| s.len() >= 11 && f(s));
        let two = |s: &[u8]| s.get(11).copied().unwrap_or(0);
        let mut want = |ok: bool, what: &str| self.want(ok, || format!("never seen: {what}"));
        match k {
            Kind::Doors => {
                for slot in 0..6 {
                    want(is(&|s| s[0] == 1 << slot), &format!("door {slot} open"));
                }
                want(is(&|s| s[0] == 0), "all doors shut");
            }
            Kind::Detach => {
                want(is(&|s| s[1] == 1), "a door gone");
                want(is(&|s| s[1] == 0), "the door back");
            }
            Kind::TyreWindow => {
                want(is(&|s| s[2] == 1 && s[3] == 0), "a flat tyre");
                want(is(&|s| s[2] == 1 && s[3] == 1), "a flat tyre and a broken window");
                want(is(&|s| s[2] == 0 && s[3] == 0), "both repaired");
            }
            Kind::VehHealth => {
                want(is(&|s| s[4] == 250 && s[5] == 250), "all well");
                want(is(&|s| s[4] == 125 && s[5] == 5), "an engine nearly dead");
            }
            Kind::Lights => {
                want(is(&|s| s[6] & 6 == 0), "lights off");
                want(is(&|s| s[6] & 6 == 2), "low beams");
                want(is(&|s| s[6] & 6 == 6), "high beams");
            }
            Kind::Hazards => {
                want(is(&|s| s[6] & 48 == 16), "the left indicator");
                want(is(&|s| s[6] & 48 == 32), "the right indicator");
                want(is(&|s| s[6] & 48 == 48), "the hazard lights");
            }
            Kind::Ambulance => {
                want(is(&|s| s[6] & 8 != 0 && two(s) & 8 == 0), "the siren's lights alone");
                want(is(&|s| s[6] & 8 != 0 && two(s) & 8 != 0), "the siren with its sound");
                want(is(&|s| two(s) & 2 != 0), "the horn");
            }
            Kind::Engine => {
                want(is(&|s| two(s) & 4 != 0), "the engine on");
                want(is(&|s| two(s) & 4 == 0), "the engine off");
            }
            Kind::Dirt => {
                for dirt in [0, 7, 15] {
                    want(states.iter().any(|s| s.get(12) == Some(&dirt)), &format!("dirt {dirt} of 15"));
                }
            }
            _ => {}
        }
    }
}
