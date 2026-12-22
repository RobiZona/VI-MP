//! Plays a server recording (`rec::Recording`, `vimp-rec 2`) as a client: its player's poses as its own, and each
//! vehicle the recorded player drove as a vehicle of its own (claimed, with the recorded model and state), so a bot
//! drives the way the recorded player drove. `vimp-bot --replay` uses it (docs/RECORDING.md).

use std::collections::BTreeMap;

use crate::client::Client;
use crate::rec::{event_net_at, node_net_at, Line, Recording};
use crate::{
    appearance, read_motion_time, ENTITY_VEHICLE, NODE_APPEARANCE, NODE_IDENTITY, NODE_MOTION, NODE_OUTFIT, NODE_OUTFIT_REF,
    NODE_PED_PROPS, NODE_PLATE,
};

/// The first local number of the vehicles a replay claims (well clear of the other bot modes' numbers).
const FIRST_LOCAL: u16 = 0x5200;
/// The pause on the last pose before it starts again.
pub const LOOP_PAUSE_MS: u64 = 1_000;

pub struct Replay {
    rec: Recording,
    /// Added to every position (x, y), so the bot drives beside the place it was recorded in.
    pub offset: [f32; 2],
    /// The player's model instead of the recorded one, without the recorded outfit (Jason and Lucia, the models
    /// players have, cannot have a second copy in a game). None: as recorded.
    pub player_model: Option<u64>,
    /// A recorded vehicle's net id -> the local number this client claimed it as.
    locals: BTreeMap<u16, u16>,
    claimed: bool,
    /// This round: when it began (the caller's clock) and the shared-clock time then.
    start: Option<(u64, u32)>,
    next: usize,
    pub rounds: u32,
}

impl Replay {
    pub fn new(rec: Recording, offset: [f32; 2]) -> Replay {
        let mut locals = BTreeMap::new();
        for (_, l) in &rec.lines {
            if let Line::Ent { net, kind: ENTITY_VEHICLE } = *l {
                if net != rec.player && !locals.contains_key(&net) {
                    locals.insert(net, FIRST_LOCAL + locals.len() as u16);
                }
            }
        }
        Replay { rec, offset, player_model: None, locals, claimed: false, start: None, next: 0, rounds: 0 }
    }

    pub fn recording(&self) -> &Recording {
        &self.rec
    }

    /// How many vehicles it drives.
    pub fn vehicles(&self) -> usize {
        self.locals.len()
    }

    /// This client's net id for a recorded one: its player for the recorded player, its own claimed vehicle for one
    /// of the recorded vehicles, 0 for "none"; None while that vehicle has no id yet, or for one not in the recording.
    fn map(&self, cl: &Client, net: u16) -> Option<u16> {
        if net == 0 {
            return Some(0);
        }
        if net == self.rec.player {
            return cl.id;
        }
        cl.mine.get(self.locals.get(&net)?).copied()
    }

    /// Puts this client's net id in place of the recorded one at `at` (VEHICLE, MOTION, ENTER/LEAVE_VEHICLE); false
    /// when it has none.
    fn remap(&self, cl: &Client, data: &mut [u8], at: Option<usize>) -> bool {
        let Some(at) = at else { return true };
        let Some(b) = data.get(at..at + 2) else { return true };
        let Some(n) = self.map(cl, u16::from_le_bytes([b[0], b[1]])) else { return false };
        data[at..at + 2].copy_from_slice(&n.to_le_bytes());
        true
    }

    /// Plays what is due by `now` (the caller's clock, ms). Call it often (every 10 to 50 ms): each pose goes with
    /// its own recorded time, so poses that fall between two calls keep their spacing.
    pub fn step(&mut self, cl: &mut Client, now: u64) {
        if cl.id.is_none() {
            return;
        }
        if !self.claimed {
            self.claimed = true;
            for &local in self.locals.values() {
                cl.claim(local, ENTITY_VEHICLE);
            }
        }
        // Every vehicle has its id (the server answers the claims), and the shared clock is known.
        if self.locals.values().any(|l| !cl.mine.contains_key(l)) {
            return;
        }
        let (begun, srv0) = match self.start {
            Some(s) => s,
            None => {
                let Some(t) = cl.server_now(now) else { return };
                self.start = Some((now, t));
                self.next = 0;
                (now, t)
            }
        };
        let at = now.saturating_sub(begun);
        while let Some((ms, line)) = self.rec.lines.get(self.next).cloned() {
            if ms > at {
                break;
            }
            self.next += 1;
            self.play(cl, begun + ms, srv0, line);
        }
        if self.next >= self.rec.lines.len() && at >= self.rec.len_ms() + LOOP_PAUSE_MS {
            self.start = None;
            self.rounds += 1;
        }
    }

    fn play(&self, cl: &mut Client, when: u64, srv0: u32, line: Line) {
        match line {
            Line::Ent { .. } => {}
            Line::Move { net, mut pose } => {
                let Some(n) = self.map(cl, net).filter(|&n| n != 0) else { return };
                pose.pos[0] += self.offset[0];
                pose.pos[1] += self.offset[1];
                if net == self.rec.player {
                    cl.send_move(n, pose, when);
                } else {
                    cl.send_vehicle_move(n, pose, when);
                }
            }
            Line::Node { net, node, mut data } => {
                // The name is this client's; a plate needs HELLO_PLATES (the server gives the car one of its own).
                if node == NODE_IDENTITY || node == NODE_PLATE {
                    return;
                }
                let Some(n) = self.map(cl, net).filter(|&n| n != 0) else { return };
                if let (Some(m), true) = (self.player_model, net == self.rec.player) {
                    match node {
                        NODE_APPEARANCE => data = appearance(m, 0),
                        NODE_OUTFIT | NODE_OUTFIT_REF | NODE_PED_PROPS => return,
                        _ => {}
                    }
                }
                if !self.remap(cl, &mut data, node_net_at(node)) {
                    return;
                }
                // MOTION's time is of the pose it goes with: the same place in this round.
                if node == NODE_MOTION {
                    if let Some(t) = read_motion_time(&data) {
                        let shifted = srv0.wrapping_add(t.wrapping_sub(self.rec.t0));
                        data[5..9].copy_from_slice(&shifted.to_le_bytes());
                    }
                }
                cl.set_node(n, node, data);
            }
            Line::Event { net, event, mut data } => {
                let Some(n) = self.map(cl, net).filter(|&n| n != 0) else { return };
                if !self.remap(cl, &mut data, event_net_at(event)) {
                    return;
                }
                cl.event(n, event, data, when);
            }
        }
    }
}
