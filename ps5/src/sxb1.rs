//! SXB1: the link between the bridge and the game side on the PS5 (UDP, little-endian), the protocol the
//! community's PS5 game side (Leonida Duo M15b and newer) speaks. Only the part VI:MP uses is here: the player's
//! state both ways, the status line, chat notices and the PS5 keyboard. docs/PS5.md has the layout.
//!
//! Every datagram: the magic `SXB1`, a type byte, then its body. The bridge listens on UDP 30180; the PS5 sends from
//! any port and the bridge answers to the address of its last datagram. With the console's address known, the bridge
//! also knocks on its port 30181 once a second, and the PS5 answers to where the knock came from.

pub const MAGIC: &[u8; 4] = b"SXB1";
/// Where the bridge listens for the PS5.
pub const BRIDGE_PORT: u16 = 30180;
/// Where the PS5 listens for a knock.
pub const KNOCK_PORT: u16 = 30181;

// PS5 -> bridge
/// u32 the PS5's milliseconds; once a second, keeps the link alive.
pub const T_HELLO: u8 = 1;
/// The PS5 player's state (`State`).
pub const T_STATE: u8 = 2;
/// u32 buttons held (`pad`).
pub const T_PAD: u8 = 10;
/// u8 flags (1 typed and sent, 2 cancelled), u8 length, UTF-8: the PS5 keyboard closed.
pub const T_TEXT: u8 = 12;

// bridge -> PS5
/// u8 joined, u32 my id, u32 server round trip (us), u16 players, u8 length, the status line.
pub const T_STATUS: u8 = 3;
/// u32 id, u32 age (ms), u8 length, name, `State`: another player.
pub const T_PEER: u8 = 4;
/// u32 id: that player left.
pub const T_LEFT: u8 = 5;
/// No body: the bridge is here (to the PS5's port 30181).
pub const T_KNOCK: u8 = 6;
/// u16 ms shown, u8 length, text: a notice in the game's feed.
pub const T_NOTIFY: u8 = 8;
/// A text panel drawn on the TV (`panel`): u8 surface, u16 serial, u8 part, u8 parts (0 hides it), u8 columns,
/// u8 first row, u8 rows here, then each row: u8 band, u8 spans, each span u8 column, u8 tone, u8 length, text.
pub const T_PANEL: u8 = 7;
/// u8 kind, then the command's body.
pub const T_CMD: u8 = 9;
/// CMD: u8 on, u8 typing, then with typing u8 length and the keyboard's title (ASCII, at most 39). While on, the
/// controller is kept from the game; sent again each second while on.
pub const CMD_CAPTURE: u8 = 4;

/// The STATE body's length.
pub const STATE_LEN: usize = 96;
/// The seat on foot.
pub const NO_SEAT: i8 = -128;

/// STATE flags.
pub mod flags {
    pub const WALKING: u16 = 1;
    pub const RUNNING: u16 = 2;
    pub const SPRINTING: u16 = 4;
    pub const IN_VEHICLE: u16 = 8;
    pub const DRIVER: u16 = 16;
    pub const JUMPING: u16 = 32;
    pub const CROUCHING: u16 = 64;
    pub const DEAD: u16 = 128;
    pub const RAGDOLL: u16 = 256;
    pub const AIMING: u16 = 512;
    pub const SHOOTING: u16 = 1024;
    pub const RELOADING: u16 = 2048;
    pub const ENGINE: u16 = 4096;
    pub const CLIMBING: u16 = 8192;
    pub const VAULTING: u16 = 16384;
    pub const IN_AIR: u16 = 32768;
}

/// PAD buttons (the PlayStation layout).
pub mod pad {
    pub const UP: u32 = 0x10;
    pub const RIGHT: u32 = 0x20;
    pub const DOWN: u32 = 0x40;
    pub const LEFT: u32 = 0x80;
    pub const L1: u32 = 0x400;
    pub const R1: u32 = 0x800;
    pub const TRIANGLE: u32 = 0x1000;
    pub const CIRCLE: u32 = 0x2000;
    pub const CROSS: u32 = 0x4000;
    pub const SQUARE: u32 = 0x8000;
}

/// A player's state as the PS5 sends its own and is sent the others'. Angles are degrees; the position, the heading
/// and the velocity are the vehicle's while in one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    pub seq: u32,
    pub time_ms: u32,
    pub pos: [f32; 3],
    pub heading_deg: f32,
    pub speed: f32,
    pub vel: [f32; 3],
    pub health: i16,
    pub flags: u16,
    pub weapon: u64,
    pub vehicle_model: u64,
    pub ped_model: u64,
    pub seat_parent: u32,
    pub pitch_deg: f32,
    pub roll_deg: f32,
    /// -1 the driver, 0 and up a passenger, `NO_SEAT` on foot.
    pub seat: i8,
    pub doors: u8,
    pub aim: [f32; 3],
}

impl Default for State {
    fn default() -> State {
        State {
            seq: 0,
            time_ms: 0,
            pos: [0.0; 3],
            heading_deg: 0.0,
            speed: 0.0,
            vel: [0.0; 3],
            health: 0,
            flags: 0,
            weapon: 0,
            vehicle_model: 0,
            ped_model: 0,
            seat_parent: 0,
            pitch_deg: 0.0,
            roll_deg: 0.0,
            seat: NO_SEAT,
            doors: 0,
            aim: [0.0; 3],
        }
    }
}

impl State {
    pub fn put(&self, b: &mut Vec<u8>) {
        let f = |b: &mut Vec<u8>, v: f32| b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&self.seq.to_le_bytes());
        b.extend_from_slice(&self.time_ms.to_le_bytes());
        for v in self.pos {
            f(b, v);
        }
        f(b, self.heading_deg);
        f(b, self.speed);
        for v in self.vel {
            f(b, v);
        }
        b.extend_from_slice(&self.health.to_le_bytes());
        b.extend_from_slice(&self.flags.to_le_bytes());
        b.extend_from_slice(&self.weapon.to_le_bytes());
        b.extend_from_slice(&self.vehicle_model.to_le_bytes());
        b.extend_from_slice(&self.ped_model.to_le_bytes());
        b.extend_from_slice(&self.seat_parent.to_le_bytes());
        f(b, self.pitch_deg);
        f(b, self.roll_deg);
        b.push(self.seat as u8);
        b.push(self.doors);
        b.extend_from_slice(&[0, 0]);
        for v in self.aim {
            f(b, v);
        }
    }

    /// A state as the PS5 sent it, or None when it is short or holds numbers no game would send.
    pub fn read(b: &[u8]) -> Option<State> {
        if b.len() < STATE_LEN {
            return None;
        }
        let u32_ = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let f32_ = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let u64_ = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        let mut s = State {
            seq: u32_(0),
            time_ms: u32_(4),
            pos: [f32_(8), f32_(12), f32_(16)],
            heading_deg: f32_(20),
            speed: f32_(24),
            vel: [f32_(28), f32_(32), f32_(36)],
            health: i16::from_le_bytes([b[40], b[41]]),
            flags: u16::from_le_bytes([b[42], b[43]]),
            weapon: u64_(44),
            vehicle_model: u64_(52),
            ped_model: u64_(60),
            seat_parent: u32_(68),
            pitch_deg: f32_(72),
            roll_deg: f32_(76),
            seat: b[80] as i8,
            doors: b[81],
            aim: [f32_(84), f32_(88), f32_(92)],
        };
        let place = s.pos.iter().chain(s.aim.iter()).all(|v| v.is_finite() && v.abs() < 100_000.0);
        let angles = [s.heading_deg, s.pitch_deg, s.roll_deg].iter().all(|v| v.is_finite() && v.abs() <= 720.0);
        let motion = s.speed.is_finite() && (0.0..1000.0).contains(&s.speed) && s.vel.iter().all(|v| v.is_finite() && v.abs() < 1000.0);
        if !(place && angles && motion) {
            return None;
        }
        if s.seat != NO_SEAT && s.seat < -1 {
            s.seat = NO_SEAT;
        }
        Some(s)
    }
}

/// A datagram's type and body, or None when it is not SXB1.
pub fn split(b: &[u8]) -> Option<(u8, &[u8])> {
    (b.len() >= 5 && &b[..4] == MAGIC).then(|| (b[4], &b[5..]))
}

pub fn header(t: u8) -> Vec<u8> {
    let mut b = Vec::with_capacity(160);
    b.extend_from_slice(MAGIC);
    b.push(t);
    b
}

/// u8 length and the text, cut to `max` bytes on a character.
fn put_text(b: &mut Vec<u8>, text: &str, max: usize) {
    let mut end = text.len().min(max).min(255);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    b.push(end as u8);
    b.extend_from_slice(&text.as_bytes()[..end]);
}

/// HELLO, as the PS5 sends it.
pub fn hello(ms: u32) -> Vec<u8> {
    let mut b = header(T_HELLO);
    b.extend_from_slice(&ms.to_le_bytes());
    b
}

pub fn knock() -> Vec<u8> {
    header(T_KNOCK)
}

pub fn status(joined: bool, my_id: u32, rtt_us: u32, players: u16, line: &str) -> Vec<u8> {
    let mut b = header(T_STATUS);
    b.push(joined as u8);
    b.extend_from_slice(&my_id.to_le_bytes());
    b.extend_from_slice(&rtt_us.to_le_bytes());
    b.extend_from_slice(&players.to_le_bytes());
    put_text(&mut b, line, 120);
    b
}

pub fn peer(id: u32, age_ms: u32, name: &str, s: &State) -> Vec<u8> {
    let mut b = header(T_PEER);
    b.extend_from_slice(&id.to_le_bytes());
    b.extend_from_slice(&age_ms.to_le_bytes());
    put_text(&mut b, name, 32);
    s.put(&mut b);
    b
}

pub fn left(id: u32) -> Vec<u8> {
    let mut b = header(T_LEFT);
    b.extend_from_slice(&id.to_le_bytes());
    b
}

/// Where a panel is drawn.
pub const SURFACE_BOX: u8 = 0;

/// How a row of a panel is drawn.
pub mod band {
    pub const PLAIN: u8 = 0;
    pub const TITLE: u8 = 1;
    pub const SELECTED: u8 = 2;
    pub const RULE: u8 = 3;
    pub const HEAD: u8 = 4;
}

/// The colour of a span.
pub mod tone {
    pub const TEXT: u8 = 0;
    pub const HEADING: u8 = 1;
    pub const DIM: u8 = 2;
    pub const VALUE: u8 = 3;
    pub const GOOD: u8 = 4;
    pub const WARN: u8 = 5;
    pub const ACCENT: u8 = 6;
}

/// One piece of text in one column of a row.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub column: u8,
    pub tone: u8,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub band: u8,
    pub spans: Vec<Span>,
}

/// A panel's rows as datagrams of at most about 1100 bytes, all with the same serial. No rows: one datagram that
/// hides the panel.
pub fn panel(surface: u8, serial: u16, columns: u8, rows: &[Row]) -> Vec<Vec<u8>> {
    const ROOM: usize = 1100;
    let head = |part: u8, parts: u8, first: u8, n: u8| {
        let mut b = header(T_PANEL);
        b.push(surface);
        b.extend_from_slice(&serial.to_le_bytes());
        b.extend_from_slice(&[part, parts, columns, first, n]);
        b
    };
    if rows.is_empty() {
        return vec![head(0, 0, 0, 0)];
    }
    // Each row encoded once, then packed into parts.
    let enc: Vec<Vec<u8>> = rows
        .iter()
        .take(255)
        .map(|r| {
            let mut b = vec![r.band, r.spans.len().min(255) as u8];
            for sp in r.spans.iter().take(255) {
                b.push(sp.column);
                b.push(sp.tone);
                put_text(&mut b, &sp.text, 120);
            }
            b
        })
        .collect();
    let mut groups: Vec<(usize, usize)> = Vec::new(); // (first, count)
    let (mut first, mut size) = (0usize, 0usize);
    for (i, e) in enc.iter().enumerate() {
        if i > first && size + e.len() > ROOM {
            groups.push((first, i - first));
            first = i;
            size = 0;
        }
        size += e.len();
    }
    groups.push((first, enc.len() - first));
    let parts = groups.len().min(255) as u8;
    groups
        .iter()
        .take(255)
        .enumerate()
        .map(|(part, &(first, n))| {
            let mut b = head(part as u8, parts, first as u8, n as u8);
            for e in &enc[first..first + n] {
                b.extend_from_slice(e);
            }
            b
        })
        .collect()
}

pub fn notify(text: &str, ms: u16) -> Vec<u8> {
    let mut b = header(T_NOTIFY);
    b.extend_from_slice(&ms.to_le_bytes());
    put_text(&mut b, text, 120);
    b
}

/// Keep the controller from the game (`on`), with the PS5 keyboard open under `title` when given.
pub fn capture(on: bool, title: Option<&str>) -> Vec<u8> {
    let mut b = header(T_CMD);
    b.extend_from_slice(&[CMD_CAPTURE, on as u8, title.is_some() as u8]);
    if let Some(t) = title {
        let t: String = t.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).collect();
        put_text(&mut b, &t, 39);
    }
    b
}

/// PAD's buttons.
pub fn read_pad(b: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))
}

/// TEXT: (sent, the text). `sent` false: the keyboard was cancelled.
pub fn read_text(b: &[u8]) -> Option<(bool, String)> {
    let (&fl, &n) = (b.first()?, b.get(1)?);
    let text = b.get(2..2 + n as usize)?;
    Some((fl & 1 != 0 && fl & 2 == 0, String::from_utf8_lossy(text).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_panel_is_split_into_parts() {
        let rows: Vec<Row> = (0..40)
            .map(|i| Row { band: band::PLAIN, spans: vec![Span { column: 0, tone: tone::TEXT, text: format!("{i:02} {}", "x".repeat(60)) }] })
            .collect();
        let parts = panel(SURFACE_BOX, 7, 1, &rows);
        assert!(parts.len() >= 2);
        let mut next = 0u8;
        for (i, d) in parts.iter().enumerate() {
            assert!(d.len() <= 1200);
            let (t, b) = split(d).unwrap();
            assert_eq!(t, T_PANEL);
            assert_eq!((b[0], u16::from_le_bytes([b[1], b[2]]), b[3] as usize, b[4] as usize, b[5]), (0, 7, i, parts.len(), 1));
            assert_eq!(b[6], next);
            next += b[7];
            // The first row of this part.
            assert_eq!((b[8], b[9], b[10], b[11]), (band::PLAIN, 1, 0, tone::TEXT));
            assert_eq!(&b[13..15], format!("{:02}", b[6]).as_bytes());
        }
        assert_eq!(next, 40);
        assert_eq!(panel(SURFACE_BOX, 8, 1, &[])[0][9], 0);
    }

    fn sample() -> State {
        State {
            seq: 7,
            time_ms: 1234,
            pos: [10.5, -20.25, 30.0],
            heading_deg: 270.0,
            speed: 5.5,
            vel: [1.0, 2.0, -0.5],
            health: 175,
            flags: flags::RUNNING | flags::AIMING,
            weapon: 0x1B06_D571,
            vehicle_model: 0,
            ped_model: 0x32ED_CFD0_1740_03E8,
            seat_parent: 0,
            pitch_deg: 1.5,
            roll_deg: -2.0,
            seat: NO_SEAT,
            doors: 3,
            aim: [11.0, -19.0, 30.5],
        }
    }

    #[test]
    fn a_state_is_96_bytes_and_reads_back_as_it_was() {
        let mut b = Vec::new();
        sample().put(&mut b);
        assert_eq!(b.len(), STATE_LEN);
        assert_eq!(State::read(&b), Some(sample()));
        assert_eq!(State::read(&b[..95]), None);
    }

    #[test]
    fn a_state_with_numbers_no_game_sends_is_dropped() {
        for bad in [f32::NAN, f32::INFINITY, 200_000.0] {
            let mut s = sample();
            s.pos[1] = bad;
            let mut b = Vec::new();
            s.put(&mut b);
            assert_eq!(State::read(&b), None, "{bad}");
        }
        let mut s = sample();
        s.seat = -5;
        let mut b = Vec::new();
        s.put(&mut b);
        assert_eq!(State::read(&b).unwrap().seat, NO_SEAT);
    }

    #[test]
    fn peer_and_status_lay_out_their_fields() {
        let p = peer(9, 40, "Ana", &sample());
        assert_eq!(split(&p).unwrap().0, T_PEER);
        assert_eq!(&p[5..9], &9u32.to_le_bytes());
        assert_eq!(p[13], 3);
        assert_eq!(&p[14..17], b"Ana");
        assert_eq!(p.len(), 5 + 4 + 4 + 1 + 3 + STATE_LEN);
        let s = status(true, 4, 25_000, 3, "VI:MP");
        assert_eq!(&s[5..], &[1, 4, 0, 0, 0, 0xA8, 0x61, 0, 0, 3, 0, 5, b'V', b'I', b':', b'M', b'P']);
    }

    #[test]
    fn text_is_cut_on_a_character() {
        let long = "ñ".repeat(100);
        let n = notify(&long, 5000);
        assert_eq!(n[7], 120);
        assert!(std::str::from_utf8(&n[8..]).is_ok());
        let c = capture(true, Some("Chat ñ"));
        assert_eq!(&c[5..], &[CMD_CAPTURE, 1, 1, 5, b'C', b'h', b'a', b't', b' ']);
        assert_eq!(read_text(&[1, 2, b'h', b'i']), Some((true, "hi".into())));
        assert_eq!(read_text(&[2, 0]), Some((false, String::new())));
        assert_eq!(read_text(&[1, 5, b'h']), None);
    }
}
