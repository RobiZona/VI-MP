//! Recordings. Two kinds:
//!
//! - the client's `record=1` CSV (t_ms,x,y,z,heading,vx,vy,vz,flags,model), its player's poses only (`parse`);
//! - the server's `record` command (`vimp-rec 2`, docs/RECORDING.md): everything one player's game sent, its
//!   player and the vehicles it drove (poses, state nodes, events), which `vimp-bot --replay` plays back
//!   (`Recording`).

use crate::{Pose, ENTITY_PLAYER, EVENT_ENTER_VEHICLE, EVENT_JUMP, EVENT_LEAVE_VEHICLE, F_JUMP, NODE_MOTION, NODE_VEHICLE};

/// The first word of a server recording's first line.
pub const MAGIC: &str = "vimp-rec 2";

/// What a server recording holds, at `ms` from its start.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// An entity of the player's first seen, and its kind (`ENTITY_*`). Its nodes as they stood then follow at once.
    Ent { net: u16, kind: u8 },
    Move { net: u16, pose: Pose },
    Node { net: u16, node: u8, data: Vec<u8> },
    Event { net: u16, event: u8, data: Vec<u8> },
}

fn hex(d: &[u8]) -> String {
    if d.is_empty() {
        return "-".into();
    }
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s == "-" {
        return Some(Vec::new());
    }
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// The header of a server recording of player `net` named `name` (spaces in the name become `_`), started at
/// shared-clock time `t0` (a MOTION node's time counts from it).
pub fn header(net: u16, name: &str, t0: u32) -> String {
    let name: String = name.chars().map(|c| if c.is_whitespace() { '_' } else { c }).collect();
    format!("{MAGIC} player {net} name {} t0 {t0}", if name.is_empty() { "-" } else { &name })
}

/// One line of a server recording (no newline).
pub fn line(ms: u64, l: &Line) -> String {
    match l {
        Line::Ent { net, kind } => format!("{ms} ent {net} {kind}"),
        Line::Move { net, pose: p } => {
            let mut s = format!(
                "{ms} move {net} {:.3} {:.3} {:.3} {:.4} {:.3} {:.3} {:.3} {} {:.2} {:.2}",
                p.pos[0], p.pos[1], p.pos[2], p.heading, p.vel[0], p.vel[1], p.vel[2], p.flags, p.rot[0], p.rot[1]
            );
            if let Some(w) = p.spin {
                s += &format!(" {:.3} {:.3} {:.3}", w[0], w[1], w[2]);
            }
            s
        }
        Line::Node { net, node, data } => format!("{ms} node {net} {node} {}", hex(data)),
        Line::Event { net, event, data } => format!("{ms} event {net} {event} {}", hex(data)),
    }
}

/// A server recording, read back: whose it is and what it holds, in time order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recording {
    /// The recorded player's net id (its other entities are its vehicles).
    pub player: u16,
    pub name: String,
    /// The shared-clock time of its start.
    pub t0: u32,
    pub lines: Vec<(u64, Line)>,
}

impl Recording {
    /// A server recording (`vimp-rec 2`), or the client's CSV made into one (its poses, and a jump where F_JUMP
    /// comes on). None: neither, or nothing in it.
    pub fn parse(text: &str) -> Option<Recording> {
        let first = text.lines().next()?.trim();
        if !first.starts_with(MAGIC) {
            let (rows, model) = parse(text);
            if rows.is_empty() {
                return None;
            }
            let mut r = Recording { player: 1, name: String::new(), t0: 0, lines: vec![(0, Line::Ent { net: 1, kind: ENTITY_PLAYER })] };
            if let Some(m) = model {
                r.lines.push((0, Line::Node { net: 1, node: crate::NODE_APPEARANCE, data: crate::appearance(m, 0) }));
            }
            let mut was = 0u8;
            for (t, p) in rows {
                if p.flags & F_JUMP != 0 && was & F_JUMP == 0 {
                    r.lines.push((t, Line::Event { net: 1, event: EVENT_JUMP, data: Vec::new() }));
                }
                was = p.flags;
                r.lines.push((t, Line::Move { net: 1, pose: p }));
            }
            return Some(r);
        }
        let w: Vec<&str> = first.split_whitespace().collect();
        let mut r = Recording { player: 0, name: String::new(), t0: 0, lines: Vec::new() };
        for i in 0..w.len() {
            match w[i] {
                "player" => r.player = w.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(0),
                "name" => r.name = w.get(i + 1).map(|v| v.to_string()).filter(|v| v != "-").unwrap_or_default(),
                "t0" => r.t0 = w.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(0),
                _ => {}
            }
        }
        for l in text.lines().skip(1) {
            if let Some(x) = Self::read_line(l) {
                r.lines.push(x);
            }
        }
        // Stable: lines of the same ms keep their order (an entity before its nodes).
        r.lines.sort_by_key(|(t, _)| *t);
        (r.player != 0 && !r.lines.is_empty()).then_some(r)
    }

    fn read_line(l: &str) -> Option<(u64, Line)> {
        let f: Vec<&str> = l.split_whitespace().collect();
        let ms = f.first()?.parse::<u64>().ok()?;
        let net = f.get(2)?.parse::<u16>().ok()?;
        let line = match *f.get(1)? {
            "ent" => Line::Ent { net, kind: f.get(3)?.parse().ok()? },
            "node" => Line::Node { net, node: f.get(3)?.parse().ok()?, data: unhex(f.get(4)?)? },
            "event" => Line::Event { net, event: f.get(3)?.parse().ok()?, data: unhex(f.get(4)?)? },
            "move" => {
                let n: Vec<f32> = f[3..].iter().map(|v| v.parse::<f32>().ok()).collect::<Option<_>>()?;
                if n.len() != 10 && n.len() != 13 {
                    return None;
                }
                let flags = f[10].parse::<u8>().ok()?;
                let spin = (n.len() == 13).then(|| [n[10], n[11], n[12]]);
                Line::Move { net, pose: Pose { pos: [n[0], n[1], n[2]], heading: n[3], vel: [n[4], n[5], n[6]], flags, rot: [n[8], n[9]], spin } }
            }
            _ => return None,
        };
        Some((ms, line))
    }

    /// How long it lasts, ms.
    pub fn len_ms(&self) -> u64 {
        self.lines.last().map_or(0, |l| l.0)
    }
}

/// Where in a node's data the net id of a vehicle it names is (VEHICLE, MOTION), so a replay can put its own in.
pub fn node_net_at(node: u8) -> Option<usize> {
    match node {
        NODE_VEHICLE => Some(0),
        NODE_MOTION => Some(2),
        _ => None,
    }
}

/// Where in an event's data the net id of a vehicle it names is (ENTER_VEHICLE, LEAVE_VEHICLE).
pub fn event_net_at(event: u8) -> Option<usize> {
    match event {
        EVENT_ENTER_VEHICLE | EVENT_LEAVE_VEHICLE => Some(0),
        _ => None,
    }
}

/// A recording's rows as (ms from its first row, pose with flags), and the model of its first row.
pub fn parse(text: &str) -> (Vec<(u64, Pose)>, Option<u64>) {
    let mut rows = Vec::new();
    let mut model = None;
    let mut t0 = None;
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        if f.len() < 9 {
            continue;
        }
        let n: Vec<Option<f32>> = f[1..8].iter().map(|v| v.parse::<f32>().ok()).collect();
        let (Some(t), true) = (f[0].parse::<u64>().ok(), n.iter().all(Option::is_some)) else {
            continue;
        };
        let n: Vec<f32> = n.into_iter().flatten().collect();
        let flags = f[8].parse::<u8>().unwrap_or(0);
        if model.is_none() {
            model = f.get(9).and_then(|m| u64::from_str_radix(m.trim_start_matches("0x"), 16).ok());
        }
        let t0 = *t0.get_or_insert(t);
        if t < t0 {
            continue;
        }
        rows.push((t - t0, Pose { pos: [n[0], n[1], n[2]], heading: n[3], vel: [n[4], n[5], n[6]], flags, rot: [0.0; 2], spin: None }));
    }
    (rows, model)
}

/// The recorded pose at `t` ms from the start, between the rows around it.
pub fn at(rows: &[(u64, Pose)], t: u64) -> Pose {
    let i = rows.partition_point(|(rt, _)| *rt <= t);
    if i == 0 {
        return rows[0].1;
    }
    if i >= rows.len() {
        return rows[rows.len() - 1].1;
    }
    let (ta, a) = rows[i - 1];
    let (tb, b) = rows[i];
    let f = (t - ta) as f32 / (tb - ta).max(1) as f32;
    let mut out = a;
    for k in 0..3 {
        out.pos[k] = a.pos[k] + (b.pos[k] - a.pos[k]) * f;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_is_read_with_its_flags_and_model() {
        let (rows, model) = parse(
            "t_ms,x,y,z,heading,vx,vy,vz,flags,model\n\
             1000,1.0,2.0,3.0,90.0,0.5,0.0,0.0,2,0x6B13B6B43F959856\n\
             1050,1.1,2.0,3.0,91.0,0.5,0.0,0.0,6,0x6B13B6B43F959856\n\
             garbage line\n",
        );
        assert_eq!(model, Some(0x6B13_B6B4_3F95_9856));
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].0, rows[1].0), (0, 50));
        assert_eq!(rows[1].1.flags, 6);
        assert!((at(&rows, 25).pos[0] - 1.05).abs() < 1e-5);
    }

    #[test]
    fn a_server_recording_reads_back_what_was_written() {
        let car = Pose { pos: [1.0, -2.5, 3.25], heading: 1.5, vel: [10.0, 0.0, 0.0], flags: 4, rot: [2.5, -1.0], spin: Some([0.0, 0.1, -0.2]) };
        let foot = Pose { spin: None, rot: [0.0; 2], flags: 1, ..car };
        let lines = vec![
            (0, Line::Ent { net: 7, kind: ENTITY_PLAYER }),
            (0, Line::Node { net: 7, node: NODE_VEHICLE, data: crate::vehicle(40, -1) }),
            (0, Line::Ent { net: 40, kind: crate::ENTITY_VEHICLE }),
            (10, Line::Move { net: 40, pose: car }),
            (20, Line::Move { net: 7, pose: foot }),
            (30, Line::Event { net: 7, event: EVENT_LEAVE_VEHICLE, data: 40u16.to_le_bytes().to_vec() }),
            (30, Line::Event { net: 7, event: EVENT_JUMP, data: vec![] }),
        ];
        let mut text = header(7, "Benja Min", 123_456) + "\n";
        for (t, l) in &lines {
            text += &(line(*t, l) + "\n");
        }
        text += "garbage\n";
        let r = Recording::parse(&text).unwrap();
        assert_eq!((r.player, r.name.as_str(), r.t0, r.len_ms()), (7, "Benja_Min", 123_456, 30));
        assert_eq!(r.lines, lines);
    }

    #[test]
    fn a_client_csv_becomes_a_recording_with_its_jumps() {
        let r = Recording::parse(
            "t_ms,x,y,z,heading,vx,vy,vz,flags,model\n\
             1000,1.0,2.0,3.0,90.0,0.5,0.0,0.0,0,0x6B13B6B43F959856\n\
             1050,1.1,2.0,3.0,91.0,0.5,0.0,0.0,4,0x6B13B6B43F959856\n",
        )
        .unwrap();
        assert_eq!(r.player, 1);
        assert!(matches!(r.lines[1].1, Line::Node { node: crate::NODE_APPEARANCE, .. }));
        assert!(r.lines.iter().any(|l| *l == (50, Line::Event { net: 1, event: EVENT_JUMP, data: vec![] })));
        assert_eq!(r.lines.iter().filter(|l| matches!(l.1, Line::Move { .. })).count(), 2);
    }
}
