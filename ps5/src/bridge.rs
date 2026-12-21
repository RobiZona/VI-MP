//! The bridge with no socket: a VI:MP client (`vimp_proto::client::Client`) on one side and the PS5's game side
//! (`sxb1`) on the other. `main.rs` moves the datagrams; the tests drive it against the server in memory.
//!
//! What crosses: the PS5 player's place, gait, jumps, crouch, health, death, weapon, aim and shots, its model, and
//! the car it drives (claimed as a vehicle of its own on the server) or the seat it takes in another player's car;
//! the other players the same way back; the chat both ways (lines as notices, the PS5 keyboard to type). The server's
//! scripts do not run for the PS5 player: no script of a resource reaches its game.

use std::collections::{BTreeMap, VecDeque};

use vimp_proto::client::Client;
use vimp_proto::{
    appearance, blob, health, motion, read_appearance, read_health, read_shot, read_vehicle, read_weapon, shot, vehicle, weapon,
    Pose, ENTITY_PLAYER, ENTITY_VEHICLE, EVENT_ENTER_VEHICLE, EVENT_JUMP, EVENT_LEAVE_VEHICLE, EVENT_SHOOT, F_CLIMB, F_DUCK,
    F_FALL, F_JUMP, F_VEHICLE, GAIT_MASK, MB_DUCK, MOTION_CLIMB, MOTION_DEAD, MOTION_FALL, MOTION_IDLE, MOTION_JUMP,
    MOTION_RAGDOLL, MOTION_RUN, MOTION_SPRINT, MOTION_VEHICLE, MOTION_WALK, NODE_APPEARANCE, NODE_HEALTH, NODE_IDENTITY,
    NODE_MOTION, NODE_VEHICLE, NODE_WEAPON,
};

use crate::sxb1::{self, flags as sf, pad, State, NO_SEAT};

/// Added to the PS5 player's name, so the server's log and the other players can tell.
pub const TAG: &str = " [PS5]";
/// How far behind the shared clock the others are played for the PS5 (as the PC client's `delay_ms`).
pub const DELAY_MS: u32 = 120;
/// The others' states to the PS5, and our own poses to the server, at most this often.
pub const SEND_MS: u64 = 33;
/// A shot shown at most this often (the PS5 says SHOOTING for as long as the trigger is held).
pub const SHOT_MS: u64 = 120;
/// A PEER is held back this long at most for the player's model (a body made without it is the wrong one).
pub const MODEL_WAIT_MS: u64 = 2000;
/// The PS5 is gone after this long without a word.
pub const PS5_QUIET_MS: u64 = 5000;
/// A passenger takes the seat of the nearest car of another player within this many metres.
pub const SEAT_RANGE_M: f32 = 6.0;
/// The PS5 keyboard is given up after this long open.
pub const TYPING_MS: u64 = 120_000;

/// The player name the server is told: `name` with " [PS5]" on the end once, all of it within the server's 32 bytes.
pub fn ps5_name(name: &str) -> String {
    let mut base: String = name.trim().chars().filter(|c| !c.is_control()).collect();
    while let Some(cut) = ["[ps5]", "(ps5)"].iter().find_map(|t| base.to_ascii_lowercase().trim_end().strip_suffix(t).map(str::len)) {
        base.truncate(cut);
        base = base.trim_end().to_string();
    }
    let mut end = base.len().min(32 - TAG.len());
    while !base.is_char_boundary(end) {
        end -= 1;
    }
    let base = base[..end].trim_end();
    format!("{}{TAG}", if base.is_empty() { "Player" } else { base })
}

/// The heading the PC game reads (radians) of the PS5's degrees, and back.
fn rad(deg: f32) -> f32 {
    deg.to_radians().rem_euclid(std::f32::consts::TAU)
}
fn deg(rad: f32) -> f32 {
    rad.to_degrees().rem_euclid(360.0)
}

/// The pose flags of a PS5 state.
pub fn pose_flags(s: &State) -> u8 {
    let gait = if s.flags & sf::SPRINTING != 0 {
        3
    } else if s.flags & sf::RUNNING != 0 {
        2
    } else if s.flags & sf::WALKING != 0 {
        1
    } else if s.seat == NO_SEAT && s.speed > 0.3 {
        // A game side that says no gait: from the speed.
        if s.speed > 5.5 { 3 } else if s.speed > 3.0 { 2 } else { 1 }
    } else {
        0
    };
    let mut f = gait;
    if s.flags & sf::JUMPING != 0 {
        f |= F_JUMP;
    } else if s.flags & (sf::IN_AIR | sf::RAGDOLL) != 0 {
        f |= F_FALL;
    }
    if s.flags & sf::CROUCHING != 0 {
        f |= F_DUCK;
    }
    if s.flags & (sf::CLIMBING | sf::VAULTING) != 0 {
        f |= F_CLIMB;
    }
    if s.seat != NO_SEAT {
        f |= F_VEHICLE;
    }
    f
}

/// The PS5's state flags of a pose's flags (and what the nodes say).
pub fn state_flags(pose_flags: u8, dead: bool, aiming: bool, shooting: bool, seat: i8) -> u16 {
    let mut f = match pose_flags & GAIT_MASK {
        1 => sf::WALKING,
        2 => sf::RUNNING,
        3 => sf::SPRINTING,
        _ => 0,
    };
    if pose_flags & F_JUMP != 0 {
        f |= sf::JUMPING | sf::IN_AIR;
    }
    if pose_flags & F_FALL != 0 {
        f |= sf::IN_AIR;
    }
    if pose_flags & F_DUCK != 0 {
        f |= sf::CROUCHING;
    }
    if pose_flags & F_CLIMB != 0 {
        f |= sf::CLIMBING;
    }
    if seat != NO_SEAT {
        f |= sf::IN_VEHICLE;
        if seat == -1 {
            f |= sf::DRIVER | sf::ENGINE;
        }
    }
    if dead {
        f |= sf::DEAD;
    }
    if aiming {
        f |= sf::AIMING;
    }
    if shooting {
        f |= sf::SHOOTING | sf::AIMING;
    }
    f
}

/// MOTION of a PS5 state.
fn motion_of(s: &State) -> u8 {
    if s.flags & sf::DEAD != 0 {
        MOTION_DEAD
    } else if s.seat != NO_SEAT {
        MOTION_VEHICLE
    } else if s.flags & sf::RAGDOLL != 0 {
        MOTION_RAGDOLL
    } else if s.flags & (sf::CLIMBING | sf::VAULTING) != 0 {
        MOTION_CLIMB
    } else if s.flags & sf::JUMPING != 0 {
        MOTION_JUMP
    } else if s.flags & sf::IN_AIR != 0 {
        MOTION_FALL
    } else {
        match pose_flags(s) & GAIT_MASK {
            1 => MOTION_WALK,
            2 => MOTION_RUN,
            3 => MOTION_SPRINT,
            _ => MOTION_IDLE,
        }
    }
}

/// The car the PS5 player drives, a vehicle of ours on the server.
#[derive(Debug)]
struct Car {
    local: u16,
    model: u64,
    net: Option<u16>,
}

/// Another player as the PS5 was told of it.
#[derive(Debug, Default)]
struct Shown {
    seq: u32,
    first_seen: u64,
    /// Until when (local ms) it shoots, and at what.
    shooting: Option<(u64, [f32; 3])>,
}

/// What `tick` gives back: datagrams for the server and for the PS5.
#[derive(Debug, Default)]
pub struct Out {
    pub server: Vec<Vec<u8>>,
    pub ps5: Vec<Vec<u8>>,
}

pub struct Bridge {
    pub cl: Client,
    /// The status line's text once joined (the server's address).
    pub label: String,
    /// No server chosen yet: the status line is `label` alone, and nothing joins.
    pub idle: bool,
    /// The program and the release it is of, said in HELLO_PLATFORM.
    pub program: String,
    said_hello: bool,
    /// The newest state from the PS5, when it came, and whether it went to the server yet.
    state: Option<State>,
    state_at: u64,
    state_new: bool,
    ps5_at: Option<u64>,
    last_move: u64,
    last_flags: u16,
    last_shot: u64,
    car: Option<Car>,
    /// The other player's car we sit in, as a passenger.
    riding: Option<u16>,
    next_local: u16,
    pad: u32,
    /// Buttons pressed since the program last took them (`take_presses`), for the server list on the TV.
    presses: u32,
    typing: Option<u64>,
    typing_said: u64,
    shown: BTreeMap<u16, Shown>,
    last_peers: u64,
    last_status: u64,
    to_ps5: VecDeque<Vec<u8>>,
    /// Lines for the log (`main.rs` prints them).
    pub log: Vec<String>,
    /// The newest chat lines, for the companion page.
    pub chat: VecDeque<String>,
}

/// Chat lines kept for the companion page.
pub const CHAT_KEPT: usize = 50;

impl Bridge {
    pub fn new(name: &str, key: Option<String>) -> Bridge {
        let mut cl = Client::new(&ps5_name(name));
        cl.key = key;
        Bridge {
            cl,
            label: "VI:MP".into(),
            idle: false,
            program: format!("vimp-ps5-bridge {}", vimp_proto::RELEASE),
            said_hello: false,
            state: None,
            state_at: 0,
            state_new: false,
            ps5_at: None,
            last_move: 0,
            last_flags: 0,
            last_shot: 0,
            car: None,
            riding: None,
            next_local: 1,
            pad: 0,
            presses: 0,
            typing: None,
            typing_said: 0,
            shown: BTreeMap::new(),
            last_peers: 0,
            last_status: 0,
            to_ps5: VecDeque::new(),
            log: Vec::new(),
            chat: VecDeque::new(),
        }
    }

    /// Whether the PS5 spoke within `PS5_QUIET_MS`.
    pub fn ps5_here(&self, now: u64) -> bool {
        self.ps5_at.is_some_and(|t| now.saturating_sub(t) < PS5_QUIET_MS)
    }

    pub fn from_server(&mut self, b: &[u8], now: u64) {
        self.cl.on_datagram(b, now);
    }

    /// A datagram from the PS5. False: not one of SXB1 (the caller drops it).
    pub fn from_ps5(&mut self, b: &[u8], now: u64) -> bool {
        let Some((t, body)) = sxb1::split(b) else { return false };
        match t {
            sxb1::T_HELLO => {}
            sxb1::T_STATE => match State::read(body) {
                Some(s) => {
                    if self.state.is_none() {
                        self.log.push(format!("first PS5 state: {:.1}, {:.1}, {:.1}, model {:#x}", s.pos[0], s.pos[1], s.pos[2], s.ped_model));
                    }
                    self.state = Some(s);
                    self.state_at = now;
                    self.state_new = true;
                }
                None => return false,
            },
            sxb1::T_PAD => {
                let Some(p) = sxb1::read_pad(body) else { return false };
                let pressed = p & !self.pad;
                self.pad = p;
                self.presses |= pressed;
                // L1 + Right: the chat box and the PS5 keyboard.
                if p & pad::L1 != 0 && pressed & pad::RIGHT != 0 && self.typing.is_none() && self.cl.id.is_some() {
                    self.typing = Some(now);
                    self.typing_said = now;
                    self.to_ps5.push_back(sxb1::capture(true, Some("Chat")));
                }
            }
            sxb1::T_TEXT => {
                let Some((sent, text)) = sxb1::read_text(body) else { return false };
                let line = text.trim();
                if sent && !line.is_empty() && self.cl.id.is_some() {
                    self.cl.send_blob(blob::KIND_CHAT, line.as_bytes());
                }
                if self.typing.take().is_some() {
                    self.to_ps5.push_back(sxb1::capture(false, None));
                }
            }
            _ => return false,
        }
        if self.ps5_at.is_none_or(|t| now.saturating_sub(t) >= PS5_QUIET_MS) {
            self.log.push("PS5 linked".into());
        }
        self.ps5_at = Some(now);
        true
    }

    /// Buttons pressed since the last call, and whether L1 is held now.
    pub fn take_presses(&mut self) -> (u32, bool) {
        (std::mem::take(&mut self.presses), self.pad & pad::L1 != 0)
    }

    pub fn tick(&mut self, now: u64) -> Out {
        let mut out = Out::default();
        if let Some(id) = self.cl.id {
            if !self.said_hello {
                self.said_hello = true;
                self.log.push(format!("joined as {} (id {id})", self.cl.name));
                self.cl.send_blob(blob::KIND_HELLO_CHAT, &[]);
                self.cl.send_blob(blob::KIND_HELLO_PLATFORM, &blob::hello_platform(blob::PLATFORM_PS5, &self.program));
            }
            self.own(id, now);
            self.inbox(now);
            if self.ps5_here(now) && now.saturating_sub(self.last_peers) >= SEND_MS {
                self.last_peers = now;
                self.peers(id, now, &mut out.ps5);
            }
        }
        if let Some(at) = self.typing {
            if now.saturating_sub(at) >= TYPING_MS {
                self.typing = None;
                self.to_ps5.push_back(sxb1::capture(false, None));
            } else if now.saturating_sub(self.typing_said) >= 1000 {
                self.typing_said = now;
                self.to_ps5.push_back(sxb1::capture(true, Some("Chat")));
            }
        }
        if now.saturating_sub(self.last_status) >= 1000 || self.last_status == 0 {
            self.last_status = now.max(1);
            let line = if self.idle { self.label.clone() } else { self.status_line() };
            let rtt = self.cl.clock.rtt_ms.unwrap_or(0).saturating_mul(1000).min(u32::MAX as u64) as u32;
            let players = 1 + self.cl.remotes.values().filter(|r| r.kind == ENTITY_PLAYER).count();
            self.to_ps5.push_back(sxb1::status(self.cl.id.is_some(), self.cl.id.unwrap_or(0) as u32, rtt, players as u16, &line));
        }
        if self.ps5_here(now) {
            out.ps5.extend(self.to_ps5.drain(..));
        } else {
            self.to_ps5.clear();
        }
        out.server = self.cl.tick(now);
        out
    }

    /// Our player (and car) to the server, from the PS5's newest state.
    fn own(&mut self, id: u16, now: u64) {
        let Some(s) = self.state else { return };
        if !self.state_new || now.saturating_sub(self.last_move) < SEND_MS {
            return;
        }
        self.state_new = false;
        self.last_move = now;
        if s.ped_model != 0 {
            self.cl.set_node(id, NODE_APPEARANCE, appearance(s.ped_model, 0));
        }
        let dead = s.flags & sf::DEAD != 0;
        self.cl.set_node(id, NODE_HEALTH, health(s.health, dead));
        let aiming = s.flags & (sf::AIMING | sf::SHOOTING) != 0;
        self.cl.set_node(id, NODE_WEAPON, weapon(s.weapon, aiming));
        if s.flags & sf::JUMPING != 0 && self.last_flags & sf::JUMPING == 0 {
            self.cl.event(id, EVENT_JUMP, vec![], now);
        }
        if s.flags & sf::SHOOTING != 0 && s.aim != [0.0; 3] && now.saturating_sub(self.last_shot) >= SHOT_MS {
            self.last_shot = now;
            self.cl.event(id, EVENT_SHOOT, shot(s.aim), now);
        }
        self.last_flags = s.flags;

        // The car: ours while the PS5 drives one; a seat in another player's while it rides.
        let drives = s.seat == -1 && s.vehicle_model != 0;
        if self.car.as_ref().is_some_and(|c| !drives || c.model != s.vehicle_model) {
            self.leave_car(id, now);
        }
        if drives && self.car.is_none() {
            let local = self.next_local;
            self.next_local = self.next_local.wrapping_add(1).max(1);
            self.cl.claim(local, ENTITY_VEHICLE);
            self.car = Some(Car { local, model: s.vehicle_model, net: None });
        }
        let pose = Pose {
            pos: s.pos,
            heading: rad(s.heading_deg),
            vel: s.vel,
            flags: pose_flags(&s),
            rot: [s.pitch_deg.to_radians(), s.roll_deg.to_radians()],
            spin: None,
        };
        if let Some(car) = &mut self.car {
            if car.net.is_none() {
                car.net = self.cl.mine.get(&car.local).copied();
                if let Some(net) = car.net {
                    self.cl.set_node(net, NODE_APPEARANCE, appearance(car.model, 0));
                    self.cl.event(id, EVENT_ENTER_VEHICLE, vehicle(net, -1), now);
                    self.cl.set_node(id, NODE_VEHICLE, vehicle(net, -1));
                    self.log.push(format!("driving car {net} (model {:#x})", car.model));
                }
            }
            if let Some(net) = car.net {
                self.cl.send_vehicle_move(net, pose, now);
            }
        }
        let rides = s.seat >= 0;
        if rides && self.riding.is_none() {
            if let Some(net) = self.nearest_car(s.pos, now) {
                self.riding = Some(net);
                self.cl.event(id, EVENT_ENTER_VEHICLE, vehicle(net, s.seat), now);
                self.cl.set_node(id, NODE_VEHICLE, vehicle(net, s.seat));
            }
        } else if !rides {
            if let Some(net) = self.riding.take() {
                self.cl.event(id, EVENT_LEAVE_VEHICLE, net.to_le_bytes().to_vec(), now);
                self.cl.set_node(id, NODE_VEHICLE, vehicle(0, 0));
            }
        }
        let (enter_net, enter_seat) = match (&self.car, self.riding) {
            (Some(Car { net: Some(n), .. }), _) => (*n, -1),
            (_, Some(n)) => (n, s.seat),
            _ => (0, 0),
        };
        let bits = if s.flags & sf::CROUCHING != 0 { MB_DUCK } else { 0 };
        self.cl.set_node(id, NODE_MOTION, motion(motion_of(&s), bits, enter_net, enter_seat));
        self.cl.send_move(id, pose, now);
    }

    fn leave_car(&mut self, id: u16, now: u64) {
        let Some(car) = self.car.take() else { return };
        if let Some(net) = car.net {
            self.cl.event(id, EVENT_LEAVE_VEHICLE, net.to_le_bytes().to_vec(), now);
            self.cl.set_node(id, NODE_VEHICLE, vehicle(0, 0));
            self.log.push(format!("left car {net}"));
        }
        self.cl.release(car.local);
    }

    /// The nearest car of another player within `SEAT_RANGE_M`.
    fn nearest_car(&self, at: [f32; 3], now: u64) -> Option<u16> {
        let t = self.cl.server_now(now)?;
        self.cl
            .remotes
            .iter()
            .filter(|(_, r)| r.kind == ENTITY_VEHICLE)
            .filter_map(|(&net, r)| {
                let p = r.timeline.at(t)?;
                let d = ((p.pos[0] - at[0]).powi(2) + (p.pos[1] - at[1]).powi(2) + (p.pos[2] - at[2]).powi(2)).sqrt();
                (d <= SEAT_RANGE_M).then_some((d, net))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, net)| net)
    }

    /// Chat lines and the others' shots.
    fn inbox(&mut self, now: u64) {
        for (kind, body) in std::mem::take(&mut self.cl.blobs) {
            if kind == blob::KIND_CHAT {
                if let Some((from, name, line)) = blob::read_chat(&body) {
                    let text = if from == 0 || name.is_empty() { line } else { format!("{name}: {line}") };
                    self.to_ps5.push_back(sxb1::notify(&text, 6000));
                    if self.chat.len() >= CHAT_KEPT {
                        self.chat.pop_front();
                    }
                    self.chat.push_back(text);
                }
            }
        }
        for (net, _, kind, data) in std::mem::take(&mut self.cl.events) {
            if kind == EVENT_SHOOT {
                if let Some(at) = read_shot(&data) {
                    self.shown.entry(net).or_insert_with(|| Shown { first_seen: now, ..Default::default() }).shooting = Some((now + 250, at));
                }
            }
        }
    }

    /// The other players, as the PS5 shows them.
    fn peers(&mut self, me: u16, now: u64, out: &mut Vec<Vec<u8>>) {
        let Some(server_now) = self.cl.server_now(now) else { return };
        let t = server_now.wrapping_sub(DELAY_MS);
        let mine: Vec<u16> = self.cl.mine.values().copied().collect();
        let players: Vec<u16> = self.cl.remotes.iter().filter(|(&n, r)| r.kind == ENTITY_PLAYER && n != me && !r.timeline.is_empty()).map(|(&n, _)| n).collect();
        for net in players {
            let r = &self.cl.remotes[&net];
            let Some(mut pose) = r.timeline.at(t) else { continue };
            let last = r.timeline.last_t().unwrap_or(t);
            let node = |k: u8| r.nodes.get(&k).map(|n| n.1.as_slice());
            let name = node(NODE_IDENTITY).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
            let model = node(NODE_APPEARANCE).and_then(read_appearance).map_or(0, |a| a.0);
            let (hp, dead) = node(NODE_HEALTH).and_then(read_health).unwrap_or((200, false));
            let (gun, aiming) = node(NODE_WEAPON).and_then(read_weapon).unwrap_or((0, false));
            let (car, seat) = node(NODE_VEHICLE).and_then(read_vehicle).filter(|v| v.0 != 0).map_or((0, NO_SEAT), |v| (v.0, v.1.max(-1)));
            let mut car_model = 0;
            if car != 0 {
                if mine.contains(&car) {
                    // Our own car (they ride with us): where the PS5 says it is.
                    if let (Some(s), Some(c)) = (self.state, &self.car) {
                        car_model = c.model;
                        pose.pos = s.pos;
                        pose.heading = rad(s.heading_deg);
                        pose.vel = s.vel;
                        pose.rot = [s.pitch_deg.to_radians(), s.roll_deg.to_radians()];
                    }
                } else if let Some(v) = self.cl.remotes.get(&car) {
                    car_model = v.nodes.get(&NODE_APPEARANCE).and_then(|n| read_appearance(&n.1)).map_or(0, |a| a.0);
                    if let Some(vp) = v.timeline.at(t) {
                        pose.pos = vp.pos;
                        pose.heading = vp.heading;
                        pose.vel = vp.vel;
                        pose.rot = vp.rot;
                    }
                }
            }
            let shown = self.shown.entry(net).or_insert_with(|| Shown { first_seen: now, ..Default::default() });
            if model == 0 && now.saturating_sub(shown.first_seen) < MODEL_WAIT_MS {
                continue;
            }
            let shooting = shown.shooting.filter(|s| s.0 > now);
            shown.seq = shown.seq.wrapping_add(1);
            let speed = (pose.vel[0].powi(2) + pose.vel[1].powi(2) + pose.vel[2].powi(2)).sqrt();
            let state = State {
                seq: shown.seq,
                time_ms: t,
                pos: pose.pos,
                heading_deg: deg(pose.heading),
                speed: speed.min(999.0),
                vel: pose.vel,
                health: hp,
                flags: state_flags(pose.flags, dead, aiming, shooting.is_some(), if car_model != 0 { seat } else { NO_SEAT }),
                weapon: gun,
                vehicle_model: car_model,
                ped_model: model,
                seat_parent: 0,
                pitch_deg: pose.rot[0].to_degrees(),
                roll_deg: pose.rot[1].to_degrees(),
                seat: if car_model != 0 { seat } else { NO_SEAT },
                doors: 0,
                aim: shooting.map_or([0.0; 3], |s| s.1),
            };
            out.push(sxb1::peer(net as u32, server_now.wrapping_sub(last).min(60_000), &name, &state));
        }
        let gone: Vec<u16> = self.shown.keys().copied().filter(|n| self.cl.remotes.get(n).is_none_or(|r| r.kind != ENTITY_PLAYER)).collect();
        for net in gone {
            self.shown.remove(&net);
            out.push(sxb1::left(net as u32));
        }
    }

    /// A chat line from the companion page. False: not joined yet.
    pub fn say(&mut self, line: &str) -> bool {
        let line = line.trim();
        if self.cl.id.is_none() || line.is_empty() {
            return false;
        }
        self.cl.send_blob(blob::KIND_CHAT, line.as_bytes());
        true
    }

    /// The names of the other players.
    pub fn players(&self) -> Vec<String> {
        self.cl
            .remotes
            .values()
            .filter(|r| r.kind == ENTITY_PLAYER)
            .filter_map(|r| r.nodes.get(&NODE_IDENTITY).map(|n| String::from_utf8_lossy(&n.1).into_owned()))
            .collect()
    }

    /// LEFT for every player the PS5 was shown (before this bridge goes to another server).
    pub fn forget_all(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.shown).into_keys().map(|n| sxb1::left(n as u32)).collect()
    }

    /// The status line as the PS5 shows it.
    pub fn status_line(&self) -> String {
        match (&self.cl.refused, &self.cl.connecting, self.cl.id) {
            (Some(r), _, _) => format!("Refused: {r}"),
            (None, _, Some(_)) => self.label.clone(),
            (None, Some(c), None) => c.replace('\n', " "),
            (None, None, None) => format!("Joining {}...", self.label),
        }
    }

    /// Our goodbye to the server, and the car with it.
    pub fn bye(&mut self, now: u64) -> Vec<Vec<u8>> {
        if let Some(id) = self.cl.id {
            self.leave_car(id, now);
        }
        let mut v = self.cl.tick(now);
        v.push(self.cl.bye());
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_says_ps5_once_and_fits() {
        assert_eq!(ps5_name("Ana"), "Ana [PS5]");
        assert_eq!(ps5_name("Ana [ps5] (PS5)"), "Ana [PS5]");
        assert_eq!(ps5_name("  "), "Player [PS5]");
        let long = ps5_name(&"ñ".repeat(40));
        assert!(long.len() <= 32 && long.ends_with(TAG), "{long}");
    }

    #[test]
    fn flags_cross_both_ways() {
        let mut s = State { flags: sf::RUNNING | sf::JUMPING | sf::CROUCHING, ..Default::default() };
        assert_eq!(pose_flags(&s), 2 | F_JUMP | F_DUCK);
        s.flags = 0;
        s.speed = 6.0;
        assert_eq!(pose_flags(&s) & GAIT_MASK, 3);
        s.seat = -1;
        assert_eq!(pose_flags(&s), F_VEHICLE);
        let f = state_flags(1 | F_FALL, true, true, false, -1);
        assert_eq!(f, sf::WALKING | sf::IN_AIR | sf::IN_VEHICLE | sf::DRIVER | sf::ENGINE | sf::DEAD | sf::AIMING);
    }

    #[test]
    fn headings_are_radians_for_the_pc_and_degrees_for_the_ps5() {
        assert!((rad(90.0) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!((rad(-90.0) - 3.0 * std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((deg(std::f32::consts::PI) - 180.0).abs() < 1e-4);
        assert!((deg(-std::f32::consts::FRAC_PI_2) - 270.0).abs() < 1e-4);
    }
}
