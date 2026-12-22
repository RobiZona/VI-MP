//! VI:MP wire protocol, version 2 (docs/PROTOCOL.md, design in docs/SYNC-V2.md).
//!
//! One UDP datagram is one message. Every message starts with the magic
//! `b"VM"` and a type byte; numbers are little-endian, floats are IEEE f32.
//! The C++ client (client/vimp.cpp) speaks the same layout by hand.
//!
//! What travels:
//! - **Entities**: anything the network knows (a player, later a vehicle or a ped). Each has a
//!   network id (`net`) and an owner, the player whose game drives it. A player's own entity has
//!   the player's id as its `net`.
//! - **Movement**: unreliable, 20 Hz (MOVE up, SNAPSHOT down), stamped with the shared clock.
//! - **Reliable items** (REL/ACK, see [`RelSend`] and [`RelRecv`]): entity info, state nodes
//!   (name, model, weapon, vehicle, health: sent when they change, kept by the server for late
//!   joiners) and events (a jump, getting into a car), delivered once and in order.
//! - **The shared clock**: the server's milliseconds. PING/PONG let each client estimate it
//!   ([`ClockSync`]), so every pose and event carries the moment it happened on one timeline.

pub mod action_trace;
pub mod blob;
pub mod client;
pub mod latent;
pub mod rec;
pub mod replay;
pub mod seal;
pub mod session;
pub mod sha256;
pub mod sim;
pub mod streamfile;
mod timeline;
pub use timeline::Timeline;

use std::collections::{BTreeMap, HashMap, VecDeque};

pub const MAGIC: [u8; 2] = *b"VM";
pub const VERSION: u16 = 2;
/// The release this protocol crate is of ("0.3.6"), as a client says it in HELLO.
pub const RELEASE: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_PORT: u16 = 7788;
/// The server's tick rate: snapshots of poses per second. WELCOME tells the client; the client sends its
/// own pose 30 times a second (fixed since 0.3.3; older clients: vimp_pose_hz, 20 by default) whatever this is, so above that a snapshot often repeats the
/// last one.
pub const DEFAULT_TICK_HZ: u16 = 20;
/// Below 10 Hz the gap between snapshots (100 ms) nears the client's interpolation delay (delay_ms, 120).
pub const MIN_TICK_HZ: u16 = 10;
/// 128: for servers that want to try high rates (vimp_tick_hz with vimp_pose_hz); 30 until 0.2.8, 60 until 0.3.1.
pub const MAX_TICK_HZ: u16 = 128;
/// The most poses a second a client sends (`setr vimp_pose_hz`, client/vimp.cpp reads it, 10 to this). Never more
/// than one a frame: a game at 60 fps sends 60 even when the server asks 128. Clients before 0.3.1 stop at 60.
pub const MAX_POSE_HZ: u16 = 128;

/// Orders two VI:MP versions such as "0.2.8", "0.2.9-beta.1", "0.2.9-beta.10": by major, minor and patch, then a
/// release above its betas, then the betas by number. None: one of them is not such a version.
pub fn version_cmp(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    fn parse(v: &str) -> Option<(u32, u32, u32, Option<u32>)> {
        let v = v.trim().trim_start_matches('v');
        let (core, pre) = match v.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (v, None),
        };
        let mut it = core.split('.');
        let (ma, mi, pa) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
        if it.next().is_some() {
            return None;
        }
        // "beta.3", "rc.1": the number after the last dot; a tag with none counts as 0.
        let pre = pre.map(|p| p.rsplit('.').next().and_then(|n| n.parse().ok()).unwrap_or(0));
        Some((ma, mi, pa, pre))
    }
    let (x, y) = (parse(a)?, parse(b)?);
    let core = (x.0, x.1, x.2).cmp(&(y.0, y.1, y.2));
    Some(core.then(match (x.3, y.3) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(p), Some(q)) => p.cmp(&q),
    }))
}
/// How far (metres) a player sees others: entities come into range within it and leave beyond it plus
/// RANGE_HYSTERESIS, so one on the edge does not blink in and out.
pub const DEFAULT_RANGE: f32 = 300.0;
pub const MIN_RANGE: f32 = 50.0;
pub const MAX_RANGE: f32 = 1000.0;
pub const RANGE_HYSTERESIS: f32 = 50.0;
pub const MAX_NAME: usize = 32;
/// The most bytes of a server's whole name in an INFO_REPLY (`ServerInfo`): room for the 64 characters the
/// masterlist keeps. Every other string, a player's name among them, stays at `MAX_NAME`.
pub const MAX_SERVER_NAME: usize = 128;
/// The most bytes of the whole reason of a REFUSE (`Msg::refuse_with_text`).
pub const MAX_REFUSE_TEXT: usize = 512;
/// The most bytes of data in one node or event.
pub const MAX_DATA: usize = 200;

// Message types. Client to server: HELLO, MOVE, BYE, PING; server to client: PONG, WELCOME,
// REFUSE, SNAPSHOT; both ways: REL, ACK.
pub const HELLO: u8 = 1;
pub const MOVE: u8 = 2;
pub const BYE: u8 = 3;
pub const PING: u8 = 4;
pub const PONG: u8 = 5;
pub const WELCOME: u8 = 10;
pub const REFUSE: u8 = 11;
pub const SNAPSHOT: u8 = 12;
pub const REL: u8 = 20;
pub const ACK: u8 = 21;
/// Multiple reliable items in one datagram plus a piggybacked ACK (negotiated via `KIND_HELLO_NET` `NET_BATCH`).
pub const REL_BATCH: u8 = 22;
/// Session-token wrapper against IP spoofing: `VM`, `TOKEN_WRAP`, `u32 token`, then inner type + body (`NET_TOKEN`).
pub const TOKEN_WRAP: u8 = 23;
/// Compact quantized snapshot (`NET_QUANT`, N3). The delta form (`NET_DELTA`, N4) is no longer sent.
pub const SNAPSHOT_QUANT: u8 = 24;
/// Unreliable, server-controlled global player positions for the optional map blips feature.
pub const GLOBAL_BLIPS: u8 = 25;
pub const GLOBAL_BLIPS_PER_PACKET: usize = 32;
pub const GLOBAL_BLIPS_MAX_PLAYERS: usize = 255;

// Field presence bits for `SNAPSHOT_QUANT` entries.
pub const Q_POS: u8 = 1 << 0;
pub const Q_POS_DELTA: u8 = 1 << 1;
pub const Q_HEADING: u8 = 1 << 2;
pub const Q_VEL: u8 = 1 << 3;
pub const Q_FLAGS: u8 = 1 << 4;
pub const Q_ROT: u8 = 1 << 5;
pub const Q_SPIN: u8 = 1 << 6;
/// Anyone to server, no HELLO needed: what are you? (u64 asker's time). Answered with INFO_REPLY.
pub const INFO: u8 = 6;
pub const INFO_REPLY: u8 = 13;
/// Voice (docs/VOICE.md): unreliable, one Opus frame (20 ms) per datagram.
pub const VOICE: u8 = 7;
pub const VOICE_STATE: u8 = 8;
pub const VOICE_FROM: u8 = 14;
/// Server to client: what became of the voice frames we sent (at most four a second while talking).
pub const VOICE_ACK: u8 = 15;
/// Server to client: not let in yet, and the text for its screen (playerConnecting deferrals).
pub const CONNECTING: u8 = 16;
/// VOICE_ACK flag: a server script muted us, our frames go to no one.
pub const VA_MUTED: u8 = 1;
/// VOICE flag: also to every player within `range` metres of the speaker (the server's positions).
pub const VF_PROXIMITY: u8 = 1;
/// At most this many channels and players in one VOICE (and listened channels in a VOICE_STATE).
pub const MAX_VOICE_TARGETS: usize = 64;

// Reliable item kinds.
pub const ITEM_ENTITY: u8 = 1;
pub const ITEM_GONE: u8 = 2;
pub const ITEM_NODE: u8 = 3;
pub const ITEM_EVENT: u8 = 4;
pub const ITEM_CLAIM: u8 = 5;
/// A piece of a blob (resources and script events): see `blob`.
pub const ITEM_BLOB: u8 = 6;
/// Server-to-client only, negotiated via `NET_PLAYER_BASELINE`.
pub const ITEM_PLAYER_BASELINE: u8 = 7;

// Entity kinds.
pub const ENTITY_PLAYER: u8 = 1;
pub const ENTITY_VEHICLE: u8 = 2;
pub const ENTITY_PED: u8 = 3;

// Node kinds (the state of an entity that changes now and then).
/// The player's name (UTF-8, at most 32 bytes).
pub const NODE_IDENTITY: u8 = 1;
/// u64 model key, u64 outfit (0: unknown).
pub const NODE_APPEARANCE: u8 = 2;
/// u64 weapon (0: unarmed), u8 flags (bit 0 aiming).
pub const NODE_WEAPON: u8 = 3;
/// u16 vehicle net id (0: on foot), i8 seat (-1 driver, as the game counts).
pub const NODE_VEHICLE: u8 = 4;
/// i16 health, u8 dead.
pub const NODE_HEALTH: u8 = 5;
/// u8 motion (MOTION_*), u8 bits (MB_*), u16 the vehicle being got into, i8 its seat (client/anim.h).
pub const NODE_MOTION: u8 = 6;
/// On a vehicle: i8 steering, u8 throttle, u8 brake, u8 handbrake (its driver's controls).
pub const NODE_CONTROLS: u8 = 7;
/// On a vehicle, from its owner: 6 bytes of parts (doors open, doors broken, tyres burst, windows gone, body and
/// engine health x 250), u8 flags (bit 0 burnout), u32 preset (client/vehstate.h).
pub const NODE_VEHSTATE: u8 = 8;
/// On a player, from its owner: what it wears, in up to three parts (nodes 9, 10 and 11; client/outfit.h): u8 format
/// (1), u8 parts, u8 items in all, u8 0, u32 fold of the whole list, then up to 24 items of u32 hash, u32 variant.
pub const NODE_OUTFIT: u8 = 9;
/// On a player, from its owner: the person it carries (client/carry.h): u16 its net id (0: nothing), f32 x y z
/// where it is seen from the carrier, f32 x y z its rotation less the carrier's. The server passes it on as any node.
pub const NODE_CARRY: u8 = 12;
/// On a shared person, from its owner: the outfit assets the game dressed it from (client/outfit.h `Refs`): u8 format
/// (1), u8 n (1..6), u16 0, f32 the capture's float, then n x 12-byte references. The server passes it on as any node.
pub const NODE_OUTFIT_REF: u8 = 13;
/// S5: Pedestrian activity (scenario, phone, conversation): u8 kind, u32 scenario_hash, u16 target_net, u8 flags.
pub const NODE_ACTIVITY: u8 = 14;
/// S9: NPC reaction (flinch, knockdown, hands up, flee, cower): u8 reaction, u16 actor_net, u32 t.
pub const NODE_NPC_REACT: u8 = 15;
/// S13/S14: Traffic metadata on a vehicle: u8 traffic_kind (0 player, 1 driven traffic, 2 parked), u16 driver_npc_net.
pub const NODE_TRAFFIC: u8 = 16;
/// S17: Player wanted level: u8 stars, u32 score, f32 x, y, z, u8 flags.
pub const NODE_WANTED: u8 = 17;
/// S26: Aircraft state: u8 rotor_pct (0..255), u8 gear_state, u8 flags.
pub const NODE_AIRCRAFT: u8 = 18;
/// S27: Vehicle deformation / detached panels: u32 detached_mask, u8 deform_count, deform_count × (i8 x, i8 y, i8 z, u8 mag).
pub const NODE_VEH_DAMAGE: u8 = 19;
/// S28: Ped held prop & hair/overlay: u32 prop_model, u16 bone, u8 flags, u32 hair_hash.
pub const NODE_PED_PROPS: u8 = 20;
/// On a player, from its owner: every weapon it carries (client/gear.h): u8 format (1), u8 n (0..48), u16 0, then n x
/// u32 item hash. The server passes it on as any node.
pub const NODE_LOADOUT: u8 = 21;
/// On a player, from its owner: what it does with a gadget in hand (client/gear.h): u32 the item, u8 flags (bit 0
/// flashlight lit), u32 item interaction state. The server passes it on as any node.
pub const NODE_GADGET: u8 = 22;
/// On a player, from its owner: pointing (client/gear.h): u8 1 / 0, then while pointing f32 x, y, z. The server passes
/// it on as any node.
pub const NODE_POINT: u8 = 23;
/// On a player, from its owner: where it looks (client/look.h): u8 1 / 0, then while 1 f32 x, y, z. The server passes it
/// on as any node; an older client ignores it.
pub const NODE_LOOK: u8 = 24;
/// On a player, from its owner: wet and bloody clothes (client/grime.h): u8 wet 0..15, u8 flags (bit 0 bloody). The
/// server passes it on as any node; an older client ignores it.
pub const NODE_GRIME: u8 = 25;
/// On a vehicle after HELLO_PLATES: u8 source (0 owner, 1 pinned by a server script), then 1..8 ASCII bytes.
pub const NODE_PLATE: u8 = 26;
/// On a player, from its owner: the chat is open to type (client/typing.h): u8 1 / 0, on each change and every 5 s
/// while 1. The server passes it on as any node; an older client ignores it.
pub const NODE_TYPING: u8 = 27;

// Event kinds (things that happen at a moment).
pub const EVENT_JUMP: u8 = 1;
pub const EVENT_ENTER_VEHICLE: u8 = 2;
pub const EVENT_LEAVE_VEHICLE: u8 = 3;
pub const EVENT_SHOOT: u8 = 4;
/// u8 phase (1 fights, 0 stops), u16 target net id (0: no one), u64 weapon, f32 x y z.
pub const EVENT_MELEE: u8 = 5;
/// Reserved: scenario / emote hash replay on copies (design: docs/notes/EMOTES-SYNC.md). Not sent by clients yet.
pub const EVENT_SCENARIO: u8 = 6;
/// On a player, from its owner: an explosion its game had near it (see `explosion`). The others' games show it (fire,
/// sound, shake) where it was. An older client ignores the kind; an older server passes it on as any event.
pub const EVENT_EXPLOSION: u8 = 7;
/// S22: Weapon reload event: u64 weapon_hash.
pub const EVENT_RELOAD: u8 = 8;
/// S30: Thrown grenade / projectile event: u32 weapon_hash, f32 x, y, z, f32 vx, vy, vz.
pub const EVENT_PROJECTILE: u8 = 9;
/// A player was put somewhere else (a script, a respawn, a loading screen): f32 x, y, z, where (client/blend.h).
pub const EVENT_TELEPORT: u8 = 10;

// MOTION node: one exclusive state (the pose flags stay as they were).
pub const MOTION_IDLE: u8 = 0;
pub const MOTION_WALK: u8 = 1;
pub const MOTION_RUN: u8 = 2;
pub const MOTION_SPRINT: u8 = 3;
pub const MOTION_JUMP: u8 = 4;
pub const MOTION_FALL: u8 = 5;
pub const MOTION_SWIM: u8 = 6;
pub const MOTION_CLIMB: u8 = 7;
pub const MOTION_RAGDOLL: u8 = 8;
pub const MOTION_COVER: u8 = 9;
pub const MOTION_VEHICLE: u8 = 10;
pub const MOTION_DEAD: u8 = 11;
/// S31: Parachuting / skydiving motion state.
pub const MOTION_PARACHUTE: u8 = 12;
/// MOTION bits: ducking; getting into the vehicle the node names; S29 injured walk.
pub const MB_DUCK: u8 = 1;
pub const MB_ENTERING: u8 = 2;
pub const MB_INJURED: u8 = 4;
/// MOTION bit, with MOTION_PARACHUTE: the chute is open (without it, free fall).
pub const MB_CHUTE_OPEN: u8 = 8;
/// MOTION bit (after 0.3.5-beta.7), with MOTION_VEHICLE: the player pressed the leave key while seated, so the
/// copies start getting out with it (client/anim.h LeaveSignal); off once it is out, or 5 s later if it stayed.
pub const MB_LEAVING: u8 = 64;

// Pose flags: bits 0-1 the gait (0 still, 1 walk, 2 run, 3 sprint), then states.
pub const GAIT_MASK: u8 = 3;
pub const F_JUMP: u8 = 1 << 2;
pub const F_FALL: u8 = 1 << 3;
pub const F_DUCK: u8 = 1 << 4;
pub const F_VEHICLE: u8 = 1 << 5;
pub const F_SWIM: u8 = 1 << 6;
pub const F_CLIMB: u8 = 1 << 7;

/// Where an entity is and how it moves.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pose {
    pub pos: [f32; 3],
    pub heading: f32,
    pub vel: [f32; 3],
    pub flags: u8,
    /// Pitch and roll, radians, as the game gives them (a vehicle on a slope; 0 for a ped).
    pub rot: [f32; 2],
    /// How fast pitch, roll and heading turn, radians a second, as its owner measured them (a vehicle; `None` for a
    /// ped and from an older client). Not in the `SIZE` bytes: it rides after a vehicle's MOVE epoch
    /// (`move_with_epoch`) and in a snapshot's tail (`SNAP_SPIN`), `SPIN_SIZE` bytes. A copy turns with it between
    /// two poses and past the newest instead of holding its heading while it slides on.
    pub spin: Option<[f32; 3]>,
}

/// A snapshot's tail, after its entries: `SNAP_SPIN`, u8 n, then n times (u8 entry index, spin). An older receiver
/// reads its entries and stops there.
pub const SNAP_SPIN: u8 = 1;
/// Optional snapshot tail after entries (and after `SNAP_SPIN` if present): `SNAP_ACK`, u32 upto, u32 mask.
pub const SNAP_ACK: u8 = 2;
/// A spin on the wire: pitch, roll and heading rates as i16 thousandths of a radian a second.
pub const SPIN_SIZE: usize = 6;
/// The fastest spin the wire carries (rad/s, about 5 turns a second); faster is sent as this.
pub const SPIN_MAX: f32 = 32.767;
/// The largest snapshot datagram the server sends (under a common path MTU with room to spare).
pub const SNAPSHOT_MAX_BYTES: usize = 1200;

fn spin_q(v: f32) -> i16 {
    if v.is_finite() {
        (v.clamp(-SPIN_MAX, SPIN_MAX) * 1000.0).round() as i16
    } else {
        0
    }
}

/// A spin as the wire gives it back (to the thousandth of a rad/s, within `SPIN_MAX`).
pub fn spin_wire(s: [f32; 3]) -> [f32; 3] {
    s.map(|v| f32::from(spin_q(v)) / 1000.0)
}

/// The bytes one entry takes in a snapshot: 43, and 7 more in the tail when it carries a spin.
pub fn snapshot_entry_size(m: &Moved) -> usize {
    2 + 4 + Pose::SIZE + if m.pose.spin.is_some() { 1 + SPIN_SIZE } else { 0 }
}

/// `moved` cut into snapshots of at most `max_entries` entries that each encode to at most `max_bytes`.
pub fn snapshot_chunks(moved: &[Moved], max_entries: usize, max_bytes: usize) -> Vec<&[Moved]> {
    let max_entries = max_entries.clamp(1, 255);
    let mut out = Vec::new();
    let mut start = 0;
    while start < moved.len() {
        // magic 2 + type 1 + tick 4 + count 1, and the tail's tag and count once a spin is in.
        let (mut size, mut tail, mut end) = (8, false, start);
        while end < moved.len() && end - start < max_entries {
            let m = &moved[end];
            let more = snapshot_entry_size(m) + if m.pose.spin.is_some() && !tail { 2 } else { 0 };
            if end > start && size + more > max_bytes {
                break;
            }
            size += more;
            tail |= m.pose.spin.is_some();
            end += 1;
        }
        out.push(&moved[start..end]);
        start = end;
    }
    out
}

impl Pose {
    pub const SIZE: usize = 4 * 7 + 1 + 4 * 2;

    pub fn dist2(&self, o: &Pose) -> f32 {
        let d = [self.pos[0] - o.pos[0], self.pos[1] - o.pos[1], self.pos[2] - o.pos[2]];
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
    }
}

/// One entry of a snapshot: an entity's pose at shared-clock time `t`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moved {
    pub net: u16,
    pub t: u32,
    pub pose: Pose,
}

/// What a reliable message carries.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// An entity exists (server to client). `local` is the owner's own number for it (from its
    /// CLAIM), sent only to the owner; 0 otherwise.
    Entity { net: u16, owner: u16, kind: u8, local: u16 },
    /// Atomic player introduction and first usable pose. The player owns its own net id.
    PlayerBaseline { net: u16, t: u32, pose: Pose },
    /// An entity is gone, or out of your range.
    Gone { net: u16 },
    /// A state node. The server keeps the newest `version` of each (net, node).
    Node { net: u16, node: u8, version: u16, data: Vec<u8> },
    /// Something that happened at shared-clock time `t`.
    Event { net: u16, t: u32, event: u8, data: Vec<u8> },
    /// Client to server: give me a network id for an entity of mine (`local`: my number for it).
    Claim { local: u16, kind: u8 },
    /// A piece of a blob of `kind` (`blob::KIND_*`); `more`: further pieces follow. The lane is in
    /// order, so the pieces of one blob arrive one after another.
    Blob { kind: u8, more: bool, data: Vec<u8> },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    Hello { version: u16, name: String },
    Move { net: u16, seq: u32, t: u32, pose: Pose },
    Bye,
    Ping { t: u64 },
    Pong { t: u64, server_ms: u64 },
    Welcome { id: u16, tick_hz: u16, server_ms: u64 },
    Refuse { reason: String },
    Snapshot { tick: u32, moved: Vec<Moved> },
    Rel { seq: u32, item: Item },
    /// Multiple reliable items in one datagram with a piggybacked ACK (`NET_BATCH`).
    RelBatch { ack_upto: u32, ack_mask: u32, items: Vec<(u32, Item)> },
    /// Every reliable item up to `upto` arrived; bit i of `mask`: item `upto + 2 + i` arrived too.
    Ack { upto: u32, mask: u32 },
    /// Client to server: one Opus frame for the members of `channels` (and those listening to
    /// them), for `players`, and with `VF_PROXIMITY` for everyone within `range` metres.
    Voice { seq: u16, flags: u8, range: f32, channels: Vec<i32>, players: Vec<u16>, data: Vec<u8> },
    /// Client to server: the voice channel I am in (0: none) and the channels I listen to.
    VoiceState { channel: i32, listens: Vec<i32> },
    /// Server to client: a frame of `from`'s voice, who talks at `range` metres.
    VoiceFrom { from: u16, seq: u16, range: f32, data: Vec<u8> },
    /// Server to client: our frame `seq` arrived and went to `heard_by` players (`VA_*` flags).
    VoiceAck { seq: u16, heard_by: u16, flags: u8 },
    /// Server to a client that negotiated global blips: a bounded chunk of the current player-position set.
    GlobalBlips { seq: u32, part: u8, parts: u8, players: Vec<(u16, [f32; 3])> },
}

/// Is version `a` newer than `b` (16-bit, wrapping)?
pub fn newer16(a: u16, b: u16) -> bool {
    (a.wrapping_sub(b) as i16) > 0
}

/// `a - b` for shared-clock times (wrapping u32 milliseconds).
pub fn tdiff(a: u32, b: u32) -> i32 {
    a.wrapping_sub(b) as i32
}

struct W(Vec<u8>);
impl W {
    fn new(t: u8) -> W {
        W(vec![MAGIC[0], MAGIC[1], t])
    }
    fn u8(&mut self, v: u8) {
        self.0.push(v)
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    fn str(&mut self, s: &str) {
        let b = clip(s).as_bytes();
        self.u8(b.len() as u8);
        self.0.extend_from_slice(b);
    }
    fn bytes(&mut self, b: &[u8]) {
        let b = &b[..b.len().min(MAX_DATA)];
        self.u8(b.len() as u8);
        self.0.extend_from_slice(b);
    }
    fn pose(&mut self, p: &Pose) {
        for v in p.pos {
            self.f32(v)
        }
        self.f32(p.heading);
        for v in p.vel {
            self.f32(v)
        }
        self.u8(p.flags);
        self.f32(p.rot[0]);
        self.f32(p.rot[1]);
    }
    fn spin(&mut self, s: &[f32; 3]) {
        for &v in s {
            self.0.extend_from_slice(&spin_q(v).to_le_bytes());
        }
    }
    fn item(&mut self, it: &Item) {
        match it {
            Item::Entity { net, owner, kind, local } => {
                self.u8(ITEM_ENTITY);
                self.u16(*net);
                self.u16(*owner);
                self.u8(*kind);
                self.u16(*local);
            }
            Item::PlayerBaseline { net, t, pose } => {
                self.u8(ITEM_PLAYER_BASELINE);
                self.u16(*net);
                self.u32(*t);
                self.pose(pose);
            }
            Item::Gone { net } => {
                self.u8(ITEM_GONE);
                self.u16(*net);
            }
            Item::Node { net, node, version, data } => {
                self.u8(ITEM_NODE);
                self.u16(*net);
                self.u8(*node);
                self.u16(*version);
                self.bytes(data);
            }
            Item::Event { net, t, event, data } => {
                self.u8(ITEM_EVENT);
                self.u16(*net);
                self.u32(*t);
                self.u8(*event);
                self.bytes(data);
            }
            Item::Claim { local, kind } => {
                self.u8(ITEM_CLAIM);
                self.u16(*local);
                self.u8(*kind);
            }
            Item::Blob { kind, more, data } => {
                self.u8(ITEM_BLOB);
                self.u8(*kind);
                self.u8(*more as u8);
                self.bytes(data);
            }
        }
    }
}

/// A name cut to `MAX_NAME` bytes on a character boundary.
pub fn clip(s: &str) -> &str {
    clip_to(s, MAX_NAME)
}

/// `s` cut to `max` bytes on a character boundary.
pub fn clip_to(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Text a client sent: UTF-8, or else Windows-1252. Clients up to 0.3.5-beta.1 read the player's name and the server's
/// password from the launcher with the ANSI Windows call, so "Dómasosoy" arrived as Windows-1252 bytes, which are
/// not UTF-8: the server dropped that HELLO without an answer and the player waited on "FETCHING SERVER" for ever.
pub fn utf8_or_ansi(b: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    // 0x80..=0x9F are Windows-1252's own; the rest is Latin-1, the same code points as Unicode.
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’',
        '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];
    b.iter().map(|&c| if (0x80..0xA0).contains(&c) { HIGH[(c - 0x80) as usize] } else { c as char }).collect()
}

struct R<'a>(&'a [u8]);
impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        let v = f32::from_le_bytes(self.take(4)?.try_into().ok()?);
        v.is_finite().then_some(v)
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u8()? as usize;
        if n > MAX_NAME {
            return None;
        }
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    /// A string a client typed (its name): UTF-8, or Windows-1252 from an older client (`utf8_or_ansi`).
    fn typed(&mut self) -> Option<String> {
        let n = self.u8()? as usize;
        if n > MAX_NAME {
            return None;
        }
        Some(clip(&utf8_or_ansi(self.take(n)?)).to_string())
    }
    fn bytes(&mut self) -> Option<Vec<u8>> {
        let n = self.u8()? as usize;
        if n > MAX_DATA {
            return None;
        }
        Some(self.take(n)?.to_vec())
    }
    fn list<T>(&mut self, f: impl Fn(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let n = self.u8()? as usize;
        if n > MAX_VOICE_TARGETS {
            return None;
        }
        (0..n).map(|_| f(self)).collect()
    }
    fn pose(&mut self) -> Option<Pose> {
        Some(Pose {
            pos: [self.f32()?, self.f32()?, self.f32()?],
            heading: self.f32()?,
            vel: [self.f32()?, self.f32()?, self.f32()?],
            flags: self.u8()?,
            rot: [self.f32()?, self.f32()?],
            spin: None,
        })
    }
    fn spin(&mut self) -> Option<[f32; 3]> {
        let mut s = [0.0; 3];
        for v in &mut s {
            *v = f32::from(self.u16()? as i16) / 1000.0;
        }
        Some(s)
    }
    fn item(&mut self) -> Option<Item> {
        Some(match self.u8()? {
            ITEM_ENTITY => Item::Entity { net: self.u16()?, owner: self.u16()?, kind: self.u8()?, local: self.u16()? },
            ITEM_PLAYER_BASELINE => Item::PlayerBaseline { net: self.u16()?, t: self.u32()?, pose: self.pose()? },
            ITEM_GONE => Item::Gone { net: self.u16()? },
            ITEM_NODE => Item::Node { net: self.u16()?, node: self.u8()?, version: self.u16()?, data: self.bytes()? },
            ITEM_EVENT => Item::Event { net: self.u16()?, t: self.u32()?, event: self.u8()?, data: self.bytes()? },
            ITEM_CLAIM => Item::Claim { local: self.u16()?, kind: self.u8()? },
            ITEM_BLOB => Item::Blob { kind: self.u8()?, more: self.u8()? != 0, data: self.bytes()? },
            _ => return None,
        })
    }
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Msg::Hello { version, name } => {
                let mut w = W::new(HELLO);
                w.u16(*version);
                w.str(name);
                w.0
            }
            Msg::Move { net, seq, t, pose } => {
                let mut w = W::new(MOVE);
                w.u16(*net);
                w.u32(*seq);
                w.u32(*t);
                w.pose(pose);
                w.0
            }
            Msg::Bye => W::new(BYE).0,
            Msg::Ping { t } => {
                let mut w = W::new(PING);
                w.u64(*t);
                w.0
            }
            Msg::Pong { t, server_ms } => {
                let mut w = W::new(PONG);
                w.u64(*t);
                w.u64(*server_ms);
                w.0
            }
            Msg::Welcome { id, tick_hz, server_ms } => {
                let mut w = W::new(WELCOME);
                w.u16(*id);
                w.u16(*tick_hz);
                w.u64(*server_ms);
                w.0
            }
            Msg::Refuse { reason } => {
                let mut w = W::new(REFUSE);
                w.str(reason);
                w.0
            }
            Msg::Snapshot { tick, moved } => {
                let mut w = W::new(SNAPSHOT);
                w.u32(*tick);
                w.u8(moved.len().min(255) as u8);
                for m in moved.iter().take(255) {
                    w.u16(m.net);
                    w.u32(m.t);
                    w.pose(&m.pose);
                }
                let spins: Vec<(u8, [f32; 3])> =
                    moved.iter().take(255).enumerate().filter_map(|(i, m)| m.pose.spin.map(|s| (i as u8, s))).collect();
                if !spins.is_empty() {
                    w.u8(SNAP_SPIN);
                    w.u8(spins.len() as u8);
                    for (i, s) in &spins {
                        w.u8(*i);
                        w.spin(s);
                    }
                }
                w.0
            }
            Msg::Rel { seq, item } => {
                let mut w = W::new(REL);
                w.u32(*seq);
                w.item(item);
                w.0
            }
            Msg::RelBatch { ack_upto, ack_mask, items } => {
                let mut w = W::new(REL_BATCH);
                w.u32(*ack_upto);
                w.u32(*ack_mask);
                w.u8(items.len().min(255) as u8);
                for (seq, item) in items.iter().take(255) {
                    w.u32(*seq);
                    w.item(item);
                }
                w.0
            }
            Msg::Ack { upto, mask } => {
                let mut w = W::new(ACK);
                w.u32(*upto);
                w.u32(*mask);
                w.0
            }
            Msg::Voice { seq, flags, range, channels, players, data } => {
                let mut w = W::new(VOICE);
                w.u16(*seq);
                w.u8(*flags);
                w.f32(*range);
                let ch = &channels[..channels.len().min(MAX_VOICE_TARGETS)];
                w.u8(ch.len() as u8);
                for c in ch {
                    w.u32(*c as u32);
                }
                let pl = &players[..players.len().min(MAX_VOICE_TARGETS)];
                w.u8(pl.len() as u8);
                for p in pl {
                    w.u16(*p);
                }
                w.bytes(data);
                w.0
            }
            Msg::VoiceState { channel, listens } => {
                let mut w = W::new(VOICE_STATE);
                w.u32(*channel as u32);
                let l = &listens[..listens.len().min(MAX_VOICE_TARGETS)];
                w.u8(l.len() as u8);
                for c in l {
                    w.u32(*c as u32);
                }
                w.0
            }
            Msg::VoiceFrom { from, seq, range, data } => {
                let mut w = W::new(VOICE_FROM);
                w.u16(*from);
                w.u16(*seq);
                w.f32(*range);
                w.bytes(data);
                w.0
            }
            Msg::VoiceAck { seq, heard_by, flags } => {
                let mut w = W::new(VOICE_ACK);
                w.u16(*seq);
                w.u16(*heard_by);
                w.u8(*flags);
                w.0
            }
            Msg::GlobalBlips { seq, part, parts, players } => {
                let mut w = W::new(GLOBAL_BLIPS);
                w.u32(*seq);
                w.u8(*part);
                w.u8(*parts);
                let entries = &players[..players.len().min(GLOBAL_BLIPS_PER_PACKET)];
                w.u8(entries.len() as u8);
                for (id, pos) in entries {
                    w.u16(*id);
                    for c in pos {
                        w.f32(*c);
                    }
                }
                w.0
            }
        }
    }

    pub fn decode(b: &[u8]) -> Option<Msg> {
        if b.len() < 3 || b[..2] != MAGIC {
            return None;
        }
        let mut r = R(&b[3..]);
        let m = match b[2] {
            HELLO => Msg::Hello { version: r.u16()?, name: r.typed()? },
            MOVE => {
                let (net, seq, t, mut pose) = (r.u16()?, r.u32()?, r.u32()?, r.pose()?);
                // A vehicle's: its epoch, then its spin (move_with_epoch).
                if r.0.len() >= 2 + SPIN_SIZE {
                    r.u16()?;
                    pose.spin = Some(r.spin()?);
                }
                Msg::Move { net, seq, t, pose }
            }
            BYE => Msg::Bye,
            PING => Msg::Ping { t: r.u64()? },
            PONG => Msg::Pong { t: r.u64()?, server_ms: r.u64()? },
            WELCOME => Msg::Welcome { id: r.u16()?, tick_hz: r.u16()?, server_ms: r.u64()? },
            REFUSE => Msg::Refuse { reason: r.str()? },
            SNAPSHOT => {
                let tick = r.u32()?;
                let n = r.u8()? as usize;
                let mut moved = Vec::with_capacity(n);
                for _ in 0..n {
                    moved.push(Moved { net: r.u16()?, t: r.u32()?, pose: r.pose()? });
                }
                if r.0.first() == Some(&SNAP_SPIN) {
                    r.u8()?;
                    for _ in 0..r.u8()? {
                        let i = r.u8()? as usize;
                        let s = r.spin()?;
                        moved.get_mut(i)?.pose.spin = Some(s);
                    }
                }
                Msg::Snapshot { tick, moved }
            }
            REL => Msg::Rel { seq: r.u32()?, item: r.item()? },
            REL_BATCH => {
                let ack_upto = r.u32()?;
                let ack_mask = r.u32()?;
                let n = r.u8()? as usize;
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    items.push((r.u32()?, r.item()?));
                }
                Msg::RelBatch { ack_upto, ack_mask, items }
            }
            ACK => Msg::Ack { upto: r.u32()?, mask: r.u32()? },
            VOICE => {
                let (seq, flags, range) = (r.u16()?, r.u8()?, r.f32()?);
                let channels = r.list(|r| Some(r.u32()? as i32))?;
                let players = r.list(|r| r.u16())?;
                Msg::Voice { seq, flags, range, channels, players, data: r.bytes()? }
            }
            VOICE_STATE => Msg::VoiceState { channel: r.u32()? as i32, listens: r.list(|r| Some(r.u32()? as i32))? },
            VOICE_FROM => Msg::VoiceFrom { from: r.u16()?, seq: r.u16()?, range: r.f32()?, data: r.bytes()? },
            VOICE_ACK => Msg::VoiceAck { seq: r.u16()?, heard_by: r.u16()?, flags: r.u8()? },
            GLOBAL_BLIPS => {
                let seq = r.u32()?;
                let part = r.u8()?;
                let parts = r.u8()?;
                let count = r.u8()? as usize;
                if parts == 0 || part >= parts || count > GLOBAL_BLIPS_PER_PACKET {
                    return None;
                }
                let mut players = Vec::with_capacity(count);
                for _ in 0..count {
                    let id = r.u16()?;
                    let pos = [r.f32()?, r.f32()?, r.f32()?];
                    players.push((id, pos));
                }
                Msg::GlobalBlips { seq, part, parts, players }
            }
            _ => return None,
        };
        Some(m)
    }

    /// A MOVE of a vehicle with its owner's epoch after the pose (KIND_OWNER), then its spin when the pose has one:
    /// an older server does not read past the pose, a newer one drops a MOVE whose epoch is not the vehicle's.
    /// (`Msg::Move` alone leaves the spin out: it has nowhere to go without the epoch before it.)
    pub fn move_with_epoch(net: u16, seq: u32, t: u32, pose: &Pose, epoch: u16) -> Vec<u8> {
        let mut w = W(Msg::Move { net, seq, t, pose: *pose }.encode());
        w.u16(epoch);
        if let Some(s) = &pose.spin {
            w.spin(s);
        }
        w.0
    }

    /// The epoch a MOVE carries after its pose, if any (older clients send none).
    pub fn move_epoch(b: &[u8]) -> Option<u16> {
        const AT: usize = 3 + 2 + 4 + 4 + Pose::SIZE;
        if b.len() < AT + 2 || b[..2] != MAGIC || b[2] != MOVE {
            return None;
        }
        Some(u16::from_le_bytes([b[AT], b[AT + 1]]))
    }

    /// Encodes a SNAPSHOT with an optional piggybacked ACK tail (`SNAP_ACK`) for `NET_BATCH` peers.
    pub fn snapshot_with_ack(tick: u32, moved: &[Moved], ack: Option<(u32, u32)>) -> Vec<u8> {
        let mut b = Msg::Snapshot { tick, moved: moved.to_vec() }.encode();
        if let Some((upto, mask)) = ack {
            b.push(SNAP_ACK);
            b.extend_from_slice(&upto.to_le_bytes());
            b.extend_from_slice(&mask.to_le_bytes());
        }
        b
    }

    /// Reads a piggybacked ACK tail (`SNAP_ACK`) from a SNAPSHOT datagram, if present.
    pub fn snapshot_ack(b: &[u8]) -> Option<(u32, u32)> {
        if b.len() < 8 || b[..2] != MAGIC || b[2] != SNAPSHOT {
            return None;
        }
        let n = b[7] as usize;
        let mut at = 8 + n * (2 + 4 + Pose::SIZE);
        if at > b.len() {
            return None;
        }
        if b.get(at) == Some(&SNAP_SPIN) {
            let spins = *b.get(at + 1)? as usize;
            at += 2 + spins * (1 + SPIN_SIZE);
        }
        if b.get(at) == Some(&SNAP_ACK) && b.len() >= at + 9 {
            let upto = u32::from_le_bytes(b[at + 1..at + 5].try_into().ok()?);
            let mask = u32::from_le_bytes(b[at + 5..at + 9].try_into().ok()?);
            return Some((upto, mask));
        }
        None
    }

    /// Wraps an encoded VI:MP datagram with a 4-byte per-session token (`TOKEN_WRAP`, N12).
    pub fn wrap_token(token: u32, dgram: &[u8]) -> Vec<u8> {
        if dgram.len() < 3 || dgram[..2] != MAGIC {
            return dgram.to_vec();
        }
        let mut out = Vec::with_capacity(dgram.len() + 5);
        out.extend_from_slice(&MAGIC);
        out.push(TOKEN_WRAP);
        out.extend_from_slice(&token.to_le_bytes());
        out.extend_from_slice(&dgram[2..]);
        out
    }

    /// Unwraps a `TOKEN_WRAP` datagram into `(token, inner_dgram)`.
    pub fn unwrap_token(dgram: &[u8]) -> Option<(u32, Vec<u8>)> {
        if dgram.len() < 8 || dgram[..2] != MAGIC || dgram[2] != TOKEN_WRAP {
            return None;
        }
        let token = u32::from_le_bytes(dgram[3..7].try_into().ok()?);
        let mut inner = Vec::with_capacity(dgram.len() - 5);
        inner.extend_from_slice(&MAGIC);
        inner.extend_from_slice(&dgram[7..]);
        Some((token, inner))
    }

    /// Encodes a `SNAPSHOT_QUANT` datagram (N3 quantized poses, ~18 bytes each; the server never sends the delta form,
    /// see docs/PROTOCOL.md), with optional piggybacked ACK (`upto`, `mask`). Returns encoded datagrams.
    pub fn encode_snapshot_quant(
        tick: u32,
        moved: &[Moved],
        ack: Option<(u32, u32)>,
        max_bytes: usize,
    ) -> Vec<Vec<u8>> {
        fn put_i24(w: &mut Vec<u8>, v: i32) {
            let c = v.clamp(-8_388_607, 8_388_607);
            let b = c.to_le_bytes();
            w.extend_from_slice(&b[..3]);
        }
        // The step is 360/65536 of whatever the sender counts in. Games send radians, 0 to 2 pi; a negative heading is
        // radians too (nobody sends negative degrees), so it goes round by 2 pi: by 360 it came out facing elsewhere.
        fn q_ang(h: f32) -> u16 {
            let h = if h < 0.0 { h.rem_euclid(std::f32::consts::TAU) } else { h };
            let d = if h.is_finite() { h.rem_euclid(360.0) } else { 0.0 };
            ((d / 360.0) * 65536.0).round() as u32 as u16
        }
        // Hundredths of a radian, as games send them.
        fn q_rot(v: f32) -> i16 {
            if v.is_finite() {
                (v.clamp(-180.0, 180.0) * 100.0).round() as i16
            } else {
                0
            }
        }
        fn q_vel(v: f32) -> i16 {
            if v.is_finite() {
                (v.clamp(-327.67, 327.67) * 100.0).round() as i16
            } else {
                0
            }
        }
        fn encode_entry(m: &Moved) -> Vec<u8> {
            let p = &m.pose;
            let mut mask = 0u8;
            let mut body = Vec::with_capacity(28);
            mask |= Q_POS | Q_HEADING | Q_VEL | Q_FLAGS;
            for v in p.pos {
                put_i24(&mut body, (v * 1000.0).round() as i32);
            }
            body.extend_from_slice(&q_ang(p.heading).to_le_bytes());
            for v in p.vel {
                body.extend_from_slice(&q_vel(v).to_le_bytes());
            }
            body.push(p.flags);
            // Left out only when it would be sent as 0. (Up to 0.05, 3 degrees, was left out: a slope came as flat, and
            // jumped on and off at that angle.)
            if p.rot.iter().any(|v| q_rot(*v) != 0) {
                mask |= Q_ROT;
                body.extend_from_slice(&q_rot(p.rot[0]).to_le_bytes());
                body.extend_from_slice(&q_rot(p.rot[1]).to_le_bytes());
            }
            if let Some(s) = &p.spin {
                mask |= Q_SPIN;
                for &v in s {
                    body.extend_from_slice(&spin_q(v).to_le_bytes());
                }
            }
            let mut out = Vec::with_capacity(7 + body.len());
            out.extend_from_slice(&m.net.to_le_bytes());
            out.extend_from_slice(&m.t.to_le_bytes());
            out.push(mask);
            out.extend_from_slice(&body);
            out
        }

        let max_bytes = max_bytes.max(128);
        let mut out = Vec::new();
        let mut ack_rem = ack;
        if moved.is_empty() {
            let mut d = vec![MAGIC[0], MAGIC[1], SNAPSHOT_QUANT];
            d.extend_from_slice(&tick.to_le_bytes());
            d.push(0); // count
            let mut flags = 0u8;
            if ack_rem.is_some() {
                flags |= 1;
            }
            d.push(flags);
            if let Some((u, m)) = ack_rem.take() {
                d.extend_from_slice(&u.to_le_bytes());
                d.extend_from_slice(&m.to_le_bytes());
            }
            out.push(d);
            return out;
        }
        let mut idx = 0;
        while idx < moved.len() {
            let a = ack_rem.take();
            let mut d = vec![MAGIC[0], MAGIC[1], SNAPSHOT_QUANT];
            d.extend_from_slice(&tick.to_le_bytes());
            let count_at = d.len();
            d.push(0); // count placeholder
            let mut flags = 0u8;
            if a.is_some() {
                flags |= 1;
            }
            d.push(flags);
            if let Some((u, m)) = a {
                d.extend_from_slice(&u.to_le_bytes());
                d.extend_from_slice(&m.to_le_bytes());
            }
            let mut count = 0u8;
            while idx < moved.len() && count < 255 {
                let m = &moved[idx];
                let entry = encode_entry(m);
                if count > 0 && d.len() + entry.len() > max_bytes {
                    break;
                }
                d.extend_from_slice(&entry);
                count += 1;
                idx += 1;
            }
            d[count_at] = count;
            out.push(d);
        }
        out
    }

    /// Decodes a `SNAPSHOT_QUANT` datagram using `base_lookup` for the packet's `base_tick`.
    /// Returns `(tick, ack, moved)`.
    pub fn decode_snapshot_quant(
        b: &[u8],
        base_lookup: impl Fn(u32, u16) -> Option<Pose>,
    ) -> Option<(u32, Option<(u32, u32)>, Vec<Moved>)> {
        if b.len() < 9 || b[..2] != MAGIC || b[2] != SNAPSHOT_QUANT {
            return None;
        }
        let mut r = R(&b[3..]);
        let tick = r.u32()?;
        let count = r.u8()? as usize;
        let flags = r.u8()?;
        let ack = if (flags & 1) != 0 { Some((r.u32()?, r.u32()?)) } else { None };
        let base_tick = if (flags & 2) != 0 { r.u32()? } else { 0 };
        let read_i24 = |r: &mut R| -> Option<i32> {
            let b = r.take(3)?;
            let mut v = (b[0] as i32) | ((b[1] as i32) << 8) | ((b[2] as i32) << 16);
            if (v & 0x80_0000) != 0 {
                v |= !0xFF_FFFF;
            }
            Some(v)
        };
        let mut moved = Vec::with_capacity(count);
        for _ in 0..count {
            let net = r.u16()?;
            let t = r.u32()?;
            let mask = r.u8()?;
            let mut p = if base_tick != 0 { base_lookup(base_tick, net).unwrap_or_default() } else { Pose::default() };
            if (mask & Q_POS) != 0 {
                p.pos = [
                    read_i24(&mut r)? as f32 / 1000.0,
                    read_i24(&mut r)? as f32 / 1000.0,
                    read_i24(&mut r)? as f32 / 1000.0,
                ];
            } else if (mask & Q_POS_DELTA) != 0 {
                p.pos[0] += (r.u16()? as i16) as f32 / 1000.0;
                p.pos[1] += (r.u16()? as i16) as f32 / 1000.0;
                p.pos[2] += (r.u16()? as i16) as f32 / 1000.0;
            }
            if (mask & Q_HEADING) != 0 {
                p.heading = (r.u16()? as f32) * (360.0 / 65536.0);
            }
            if (mask & Q_VEL) != 0 {
                p.vel = [
                    (r.u16()? as i16) as f32 / 100.0,
                    (r.u16()? as i16) as f32 / 100.0,
                    (r.u16()? as i16) as f32 / 100.0,
                ];
            }
            if (mask & Q_FLAGS) != 0 {
                p.flags = r.u8()?;
            }
            if (mask & Q_ROT) != 0 {
                p.rot = [(r.u16()? as i16) as f32 / 100.0, (r.u16()? as i16) as f32 / 100.0];
            }
            if (mask & Q_SPIN) != 0 {
                p.spin = Some(r.spin()?);
            }
            moved.push(Moved { net, t, pose: p });
        }
        Some((tick, ack, moved))
    }

    /// Encodes an ACK with an optional confirmed `snap_tick` (for N4 delta pose baseline confirmation).
    pub fn ack_with_snap(upto: u32, mask: u32, snap_tick: Option<u32>) -> Vec<u8> {
        let mut b = Msg::Ack { upto, mask }.encode();
        if let Some(st) = snap_tick {
            b.extend_from_slice(&st.to_le_bytes());
        }
        b
    }

    /// Reads the optional `snap_tick` appended to an `ACK` datagram.
    pub fn ack_snap_tick(b: &[u8]) -> Option<u32> {
        if b.len() >= 15 && b[..2] == MAGIC && b[2] == ACK {
            Some(u32::from_le_bytes(b[11..15].try_into().ok()?))
        } else {
            None
        }
    }

    /// The protocol version a HELLO asks for, even from a client too old to decode (v1 HELLO
    /// is u16 version, name, u64 model: the version is in the same place).
    pub fn hello_version(b: &[u8]) -> Option<u16> {
        if b.len() < 5 || b[..2] != MAGIC || b[2] != HELLO {
            return None;
        }
        Some(u16::from_le_bytes([b[3], b[4]]))
    }

    /// The install's key a HELLO may carry after the name (the server makes the player's
    /// `license:` identifier of it): 16 to 64 letters and digits. Older clients send none, and
    /// older servers do not read past the name.
    pub fn hello_key(b: &[u8]) -> Option<String> {
        Self::hello_version(b)?;
        let name = *b.get(5)? as usize;
        let at = 6 + name;
        let n = *b.get(at)? as usize;
        let key = b.get(at + 1..at + 1 + n)?;
        if !(16..=64).contains(&n) || !key.iter().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        Some(String::from_utf8_lossy(key).into_owned())
    }

    /// A HELLO with the install's key after the name.
    pub fn hello_with_key(name: &str, key: &str) -> Vec<u8> {
        let mut b = Msg::Hello { version: VERSION, name: name.to_string() }.encode();
        b.push(key.len().min(64) as u8);
        b.extend_from_slice(&key.as_bytes()[..key.len().min(64)]);
        b
    }

    /// The server's password a HELLO may carry after the key (a key of length 0 when the client
    /// has none): u8 length, then the bytes. None: no password was sent.
    pub fn hello_password(b: &[u8]) -> Option<String> {
        Self::hello_version(b)?;
        let at = 6 + *b.get(5)? as usize;
        let at = at + 1 + *b.get(at)? as usize;
        let n = *b.get(at)? as usize;
        let pw = b.get(at + 1..at + 1 + n)?;
        Some(utf8_or_ansi(pw))
    }

    /// A HELLO with the install's key (may be empty) and the server's password.
    pub fn hello_with_password(name: &str, key: &str, password: &str) -> Vec<u8> {
        let mut b = Self::hello_with_key(name, key);
        let pw = &password.as_bytes()[..password.len().min(MAX_PASSWORD)];
        b.push(pw.len() as u8);
        b.extend_from_slice(pw);
        b
    }
}


impl Msg {
    /// A HELLO with everything after the name: the install's key (may be empty), the password (may be empty) and
    /// the client's session number (`session`, random per start: a client that starts over picks a new one).
    /// An older server reads the key and the password where they always were and nothing after them.
    pub fn hello_with_session(name: &str, key: &str, password: &str, session: u64) -> Vec<u8> {
        let mut b = Self::hello_with_password(name, key, password);
        b.extend_from_slice(&session.to_le_bytes());
        b
    }

    /// The session number a HELLO carries after the password, if any (older clients send none).
    pub fn hello_session(b: &[u8]) -> Option<u64> {
        Self::hello_version(b)?;
        let at = 6 + *b.get(5)? as usize;
        let at = at + 1 + *b.get(at)? as usize;
        let at = at + 1 + *b.get(at)? as usize;
        let s = b.get(at..at + 8)?;
        Some(u64::from_le_bytes(s.try_into().ok()?))
    }

    /// A HELLO with everything `hello_with_session` sends and then the client's own version ("0.2.9-beta.2"): u8
    /// length, then the bytes. A server that wants a least version (vimp_min_client_version) reads it; an older
    /// server reads nothing past the session number.
    pub fn hello_with_version(name: &str, key: &str, password: &str, session: u64, version: &str) -> Vec<u8> {
        let mut b = Self::hello_with_session(name, key, password, session);
        let v = &version.as_bytes()[..version.len().min(32)];
        b.push(v.len() as u8);
        b.extend_from_slice(v);
        b
    }

    /// A HELLO with a per-server key after the client's version (docs/SERVER-KEYS.md).
    pub fn hello_with_server_key(name: &str, key: &str, password: &str, session: u64, version: &str, server_key: &str) -> Vec<u8> {
        let mut b = Self::hello_with_version(name, key, password, session, version);
        b.push(server_key.len().min(64) as u8);
        b.extend_from_slice(&server_key.as_bytes()[..server_key.len().min(64)]);
        b
    }

    /// The per-server key a HELLO may carry after the client's version (server_keys=1, docs/SERVER-KEYS.md): 16 to
    /// 64 letters and digits, as the install's key. Older clients send none; older servers do not read so far.
    pub fn hello_server_key(b: &[u8]) -> Option<String> {
        Self::hello_session(b)?;
        let at = 6 + *b.get(5)? as usize;
        let at = at + 1 + *b.get(at)? as usize;
        let at = at + 1 + *b.get(at)? as usize + 8;
        let at = at + 1 + *b.get(at)? as usize;
        let n = *b.get(at)? as usize;
        let key = b.get(at + 1..at + 1 + n)?;
        if !(16..=64).contains(&n) || !key.iter().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        Some(String::from_utf8_lossy(key).into_owned())
    }

    /// A HELLO with a Discord pass after the per-server key (docs/DISCORD.md): the launcher got it from
    /// resources.vimp.app for this server's address. `server_key` may be empty (a length of 0 is written, so the pass is
    /// where a server looks for it). Older servers do not read so far.
    pub fn hello_with_discord(name: &str, key: &str, password: &str, session: u64, version: &str, server_key: &str, pass: &str) -> Vec<u8> {
        let mut b = Self::hello_with_server_key(name, key, password, session, version, server_key);
        b.push(pass.len().min(64) as u8);
        b.extend_from_slice(&pass.as_bytes()[..pass.len().min(64)]);
        b
    }

    /// The Discord pass a HELLO may carry after the per-server key: 64 hex digits. Older clients send none.
    pub fn hello_discord_pass(b: &[u8]) -> Option<String> {
        Self::hello_session(b)?;
        let at = 6 + *b.get(5)? as usize;
        let at = at + 1 + *b.get(at)? as usize;
        let at = at + 1 + *b.get(at)? as usize + 8;
        let at = at + 1 + *b.get(at)? as usize;
        let at = at + 1 + *b.get(at)? as usize;
        let n = *b.get(at)? as usize;
        let pass = b.get(at + 1..at + 1 + n)?;
        if n != 64 || !pass.iter().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) {
            return None;
        }
        Some(String::from_utf8_lossy(pass).into_owned())
    }

    /// The client's version a HELLO carries after the session number, if any (clients before 0.2.9-beta.2 send none).
    pub fn hello_client_version(b: &[u8]) -> Option<String> {
        Self::hello_session(b)?;
        let at = 6 + *b.get(5)? as usize;
        let at = at + 1 + *b.get(at)? as usize;
        let at = at + 1 + *b.get(at)? as usize + 8;
        let n = *b.get(at)? as usize;
        let v = b.get(at + 1..at + 1 + n)?;
        let v = String::from_utf8_lossy(v).into_owned();
        (!v.is_empty()).then_some(v)
    }

    /// A WELCOME that repeats the session number of the HELLO it answers (an older client reads no further than
    /// the server's clock).
    pub fn welcome_with_session(id: u16, tick_hz: u16, server_ms: u64, session: u64) -> Vec<u8> {
        let mut b = Msg::Welcome { id, tick_hz, server_ms }.encode();
        b.extend_from_slice(&session.to_le_bytes());
        b
    }

    /// The session number a WELCOME repeats, if any (an older server sends none).
    pub fn welcome_session(b: &[u8]) -> Option<u64> {
        const AT: usize = 3 + 2 + 2 + 8;
        if b.len() < AT + 8 || b[..2] != MAGIC || b[2] != WELCOME {
            return None;
        }
        Some(u64::from_le_bytes(b[AT..AT + 8].try_into().ok()?))
    }

    /// A REFUSE with, after the short reason every client reads, the whole one: u16 length and UTF-8, at
    /// most [`MAX_REFUSE_TEXT`] bytes (an older client reads no further than the short one).
    pub fn refuse_with_text(reason: &str, text: &str) -> Vec<u8> {
        let mut b = Msg::Refuse { reason: reason.into() }.encode();
        let mut end = text.len().min(MAX_REFUSE_TEXT);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        b.extend_from_slice(&(end as u16).to_le_bytes());
        b.extend_from_slice(&text.as_bytes()[..end]);
        b
    }

    /// CONNECTING: the server has not let this client in yet; `text` is for its screen. `session`:
    /// the one of the HELLO it answers.
    pub fn connecting(session: u64, text: &str) -> Vec<u8> {
        let mut end = text.len().min(MAX_REFUSE_TEXT);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let mut w = W::new(CONNECTING);
        w.u64(session);
        w.0.extend_from_slice(&(end as u16).to_le_bytes());
        w.0.extend_from_slice(&text.as_bytes()[..end]);
        w.0
    }

    /// A CONNECTING's session and text.
    pub fn read_connecting(b: &[u8]) -> Option<(u64, String)> {
        if b.len() < 13 || b[..2] != MAGIC || b[2] != CONNECTING {
            return None;
        }
        let session = u64::from_le_bytes(b[3..11].try_into().ok()?);
        let len = u16::from_le_bytes(b[11..13].try_into().ok()?) as usize;
        let s = b.get(13..13 + len.min(MAX_REFUSE_TEXT))?;
        Some((session, String::from_utf8(s.to_vec()).ok()?))
    }

    /// The whole reason of a REFUSE, if it carries one.
    pub fn refuse_text(b: &[u8]) -> Option<String> {
        if b.len() < 4 || b[..2] != MAGIC || b[2] != REFUSE {
            return None;
        }
        let at = 4 + b[3] as usize;
        let len = u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize;
        let s = b.get(at + 2..at + 2 + len.min(MAX_REFUSE_TEXT))?;
        String::from_utf8(s.to_vec()).ok()
    }
}

// ---- server info (the server list and freeroam spawn) ------------------------------------------

/// What a server says about itself to anyone who asks with INFO (the `vimp servers` list, and the
/// game client in freeroam, which asks where to put the player). Not part of a session: no HELLO needed.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerInfo {
    /// The asker's INFO time, echoed (round trip).
    pub t: u64,
    pub version: u16,
    pub name: String,
    pub players: u8,
    pub max: u8,
    /// Where a freeroam player starts (x, y, z, heading), if the server says.
    pub spawn: Option<[f32; 4]>,
    /// It asks for a password (sv_password). Older servers do not say: false.
    pub locked: bool,
}

/// The longest password a HELLO carries (bytes).
pub const MAX_PASSWORD: usize = 64;

/// INFO: u64 the asker's time.
pub fn info_request(t: u64) -> Vec<u8> {
    let mut w = W::new(INFO);
    w.u64(t);
    w.0
}

/// The time of an INFO, or None if `b` is not one.
pub fn read_info_request(b: &[u8]) -> Option<u64> {
    if b.len() < 3 || b[..2] != MAGIC || b[2] != INFO {
        return None;
    }
    R(&b[3..]).u64()
}

impl ServerInfo {
    /// INFO_REPLY: u64 t, u16 version, string name, u8 players, u8 max, u8 has spawn, then if so 4 × f32,
    /// then u8 locked (older clients stop before it), then, only when the name is longer than `MAX_NAME`
    /// bytes, u8 length and the whole name (at most `MAX_SERVER_NAME` bytes). The first name is still the
    /// one cut to `MAX_NAME`: a client from before the whole name reads that and stops before the rest.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::new(INFO_REPLY);
        w.u64(self.t);
        w.u16(self.version);
        w.str(&self.name);
        w.u8(self.players);
        w.u8(self.max);
        match self.spawn {
            Some(s) => {
                w.u8(1);
                for v in s {
                    w.f32(v)
                }
            }
            None => w.u8(0),
        }
        w.u8(self.locked as u8);
        if self.name.len() > MAX_NAME {
            let b = clip_to(&self.name, MAX_SERVER_NAME).as_bytes();
            w.u8(b.len() as u8);
            w.0.extend_from_slice(b);
        }
        w.0
    }

    pub fn decode(b: &[u8]) -> Option<ServerInfo> {
        if b.len() < 3 || b[..2] != MAGIC || b[2] != INFO_REPLY {
            return None;
        }
        let mut r = R(&b[3..]);
        let (t, version, name, players, max) = (r.u64()?, r.u16()?, r.str()?, r.u8()?, r.u8()?);
        let spawn = if r.u8()? != 0 { Some([r.f32()?, r.f32()?, r.f32()?, r.f32()?]) } else { None };
        let locked = r.u8().unwrap_or(0) != 0;
        // The whole name, if the server sent one: taken only if it is sound (longer than the short one, within
        // the limit, UTF-8, and beginning as the short one does); else the short name stands.
        let whole = r.u8().map(|n| n as usize).filter(|n| *n > name.len() && *n <= MAX_SERVER_NAME).and_then(|n| {
            String::from_utf8(r.take(n)?.to_vec()).ok().filter(|w| w.starts_with(name.as_str()) && !w.chars().any(|c| c.is_control()))
        });
        let name = whole.unwrap_or(name);
        Some(ServerInfo { t, version, name, players, max, spawn, locked })
    }
}

// ---- typed node data ------------------------------------------------------------------------------

pub fn appearance(model: u64, outfit: u64) -> Vec<u8> {
    let mut v = model.to_le_bytes().to_vec();
    v.extend_from_slice(&outfit.to_le_bytes());
    v
}

pub fn read_appearance(d: &[u8]) -> Option<(u64, u64)> {
    let model = u64::from_le_bytes(d.get(0..8)?.try_into().ok()?);
    let outfit = d.get(8..16).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()));
    Some((model, outfit))
}

/// WEAPON: the weapon in hand (0: unarmed) and whether it is aimed.
pub fn weapon(hash: u64, aiming: bool) -> Vec<u8> {
    let mut v = hash.to_le_bytes().to_vec();
    v.push(aiming as u8);
    v
}

pub fn read_weapon(d: &[u8]) -> Option<(u64, bool)> {
    Some((u64::from_le_bytes(d.get(0..8)?.try_into().ok()?), d.get(8).is_some_and(|b| b & 1 != 0)))
}

/// HEALTH: health points and dead.
pub fn health(hp: i16, dead: bool) -> Vec<u8> {
    let mut v = hp.to_le_bytes().to_vec();
    v.push(dead as u8);
    v
}

pub fn read_health(d: &[u8]) -> Option<(i16, bool)> {
    Some((i16::from_le_bytes(d.get(0..2)?.try_into().ok()?), *d.get(2)? != 0))
}

/// SHOOT event data: where the shot went (x, y, z). Nothing is hit: it is shown, not simulated.
pub fn shot(target: [f32; 3]) -> Vec<u8> {
    target.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The existing grouped form of SHOOT; legacy receivers use the first 12 bytes as one shot.
pub fn shot_group(target: [f32; 3], count: u8) -> Vec<u8> {
    let mut data = shot(target);
    data.push(count.clamp(1, 30));
    data
}

pub fn read_shot(d: &[u8]) -> Option<[f32; 3]> {
    let f = |i: usize| -> Option<f32> { Some(f32::from_le_bytes(d.get(i * 4..i * 4 + 4)?.try_into().ok()?)) };
    Some([f(0)?, f(1)?, f(2)?])
}

/// EXPLOSION event data: f32 x, y, z where it was, i32 the game's explosion type (-1: not known), u8 flags (bit 0:
/// a vehicle blew up there).
pub fn explosion(at: [f32; 3], kind: i32, flags: u8) -> Vec<u8> {
    let mut v: Vec<u8> = at.iter().flat_map(|v| v.to_le_bytes()).collect();
    v.extend_from_slice(&kind.to_le_bytes());
    v.push(flags);
    v
}

pub fn read_explosion(d: &[u8]) -> Option<([f32; 3], i32, u8)> {
    let at = read_shot(d)?;
    let kind = i32::from_le_bytes(d.get(12..16)?.try_into().ok()?);
    Some((at, kind, *d.get(16)?))
}

/// VEHICLE node and ENTER_VEHICLE event data: the vehicle's net id (0: on foot) and the seat
/// (-1 the driver, as the game counts). LEAVE_VEHICLE carries the vehicle's net id alone.
pub fn vehicle(net: u16, seat: i8) -> Vec<u8> {
    let mut v = net.to_le_bytes().to_vec();
    v.push(seat as u8);
    v
}

pub fn read_vehicle(d: &[u8]) -> Option<(u16, i8)> {
    Some((u16::from_le_bytes(d.get(0..2)?.try_into().ok()?), *d.get(2)? as i8))
}

/// MOTION node: the state, its bits, and the vehicle (net, seat) being got into (0: none).
pub fn motion(state: u8, bits: u8, enter_net: u16, enter_seat: i8) -> Vec<u8> {
    let mut v = vec![state, bits];
    v.extend_from_slice(&enter_net.to_le_bytes());
    v.push(enter_seat as u8);
    v
}

/// A vehicle's plate, small enough to copy into a script's entity view without allocating a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plate {
    pub pinned: bool,
    bytes: [u8; 8],
    len: u8,
}

impl Plate {
    fn new(text: &[u8], pinned: bool) -> Option<Self> {
        if !(1..=8).contains(&text.len()) || text.first() == Some(&b' ') || text.last() == Some(&b' ')
            || !text.iter().all(|c| c.is_ascii_alphanumeric() || *c == b' ')
        {
            return None;
        }
        let mut bytes = [0; 8];
        bytes[..text.len()].copy_from_slice(text);
        bytes.make_ascii_uppercase();
        Some(Self { pinned, bytes, len: text.len() as u8 })
    }

    /// Only server scripts may pin a plate. Accept their lowercase ASCII letters as uppercase.
    pub fn pinned(text: &str) -> Option<Self> {
        Self::new(text.as_bytes(), true)
    }

    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len as usize]).expect("validated ASCII plate")
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut data = Vec::with_capacity(1 + self.len as usize);
        data.push(u8::from(self.pinned));
        data.extend_from_slice(self.text().as_bytes());
        data
    }
}

/// Wire text must already be uppercase. Reject padding, control bytes and unknown source flags.
pub fn read_plate(data: &[u8]) -> Option<Plate> {
    let (&source, text) = data.split_first()?;
    if source > 1 || text.iter().any(u8::is_ascii_lowercase) {
        return None;
    }
    Plate::new(text, source == 1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VehState {
    pub doors_open: u8,
    pub tyres_burst: u8,
    pub body: u8,
    pub engine: u8,
    pub lights: Option<(bool, bool)>,
    pub siren: bool,
    pub locked: Option<bool>,
}

impl VehState {
    pub const WHOLE: u8 = 250;
    pub const UNSAID: VehState = VehState {
        doors_open: 0,
        tyres_burst: 0,
        body: VehState::WHOLE,
        engine: VehState::WHOLE,
        lights: None,
        siren: false,
        locked: None,
    };
}

pub fn read_vehstate(d: &[u8]) -> Option<VehState> {
    const LIGHTS: u8 = 1 << 1;
    const HIGH_BEAMS: u8 = 1 << 2;
    const SIREN: u8 = 1 << 3;
    const LIGHTS_KNOWN: u8 = 1 << 6;
    const PAINT_KNOWN: u8 = 1 << 7;
    const DOORS_LOCKED: u8 = 1 << 4;
    const BODY_KNOWN: u8 = 1 << 6;
    let h: &[u8; 11] = d.get(..11)?.try_into().ok()?;
    let flags = h[6];
    let flags2 = d.get(if flags & PAINT_KNOWN != 0 { 19 } else { 11 }).copied().unwrap_or(0);
    let locked = flags2 & DOORS_LOCKED != 0;
    Some(VehState {
        doors_open: h[0],
        tyres_burst: h[2],
        body: h[4].min(VehState::WHOLE),
        engine: h[5].min(VehState::WHOLE),
        lights: (flags & LIGHTS_KNOWN != 0).then_some((flags & LIGHTS != 0, flags & HIGH_BEAMS != 0)),
        siren: flags & SIREN != 0,
        locked: (locked || flags2 & BODY_KNOWN != 0).then_some(locked),
    })
}

pub fn read_motion(d: &[u8]) -> Option<(u8, u8, u16, i8)> {
    let (state, bits) = (*d.first()?, *d.get(1)?);
    let net = d.get(2..4).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    Some((state, bits, net, d.get(4).map_or(0, |b| *b as i8)))
}

/// MOTION node with the shared-clock time of the pose it goes with (0.2.8): the receiver plays the state when its
/// timeline reaches that pose (`motion_timeline`). An older client reads the first 5 bytes.
pub fn motion_at(state: u8, bits: u8, enter_net: u16, enter_seat: i8, t: u32) -> Vec<u8> {
    let mut v = motion(state, bits, enter_net, enter_seat);
    v.extend_from_slice(&t.to_le_bytes());
    v
}

/// The time a MOTION node carries; None from an older sender.
pub fn read_motion_time(d: &[u8]) -> Option<u32> {
    d.get(5..9).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// CONTROLS node: steering -1..1 (left negative, as the game reads it), throttle, brake, handbrake 0..1.
pub fn controls(steer: f32, throttle: f32, brake: f32, handbrake: f32) -> Vec<u8> {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    vec![(steer.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8, u(throttle), u(brake), u(handbrake)]
}

pub fn read_controls(d: &[u8]) -> Option<[f32; 4]> {
    let b = d.get(0..4)?;
    Some([b[0] as i8 as f32 / 127.0, b[1] as f32 / 255.0, b[2] as f32 / 255.0, b[3] as f32 / 255.0])
}

/// MELEE event data: phase (1 fights, 0 stops), the target's net id (0: no one), weapon, where the fighter is, and
/// the move it starts (the game's 32-bit melee action hash; 0: none, and then it is not written, for older readers'
/// sake nothing changes: they read the first 23 bytes).
pub fn melee(phase: u8, target: u16, weapon: u64, at: [f32; 3], action: u32) -> Vec<u8> {
    let mut v = vec![phase];
    v.extend_from_slice(&target.to_le_bytes());
    v.extend_from_slice(&weapon.to_le_bytes());
    v.extend(at.iter().flat_map(|f| f.to_le_bytes()));
    if action != 0 {
        v.extend_from_slice(&action.to_le_bytes());
    }
    v
}

/// (phase, target, weapon, where, action); action 0 when the sender did not say one.
pub fn read_melee(d: &[u8]) -> Option<(u8, u16, u64, [f32; 3], u32)> {
    let phase = *d.first()?;
    let target = u16::from_le_bytes(d.get(1..3)?.try_into().ok()?);
    let weapon = d.get(3..11).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()));
    let f = |i: usize| d.get(11 + i * 4..15 + i * 4).map_or(0.0, |b| f32::from_le_bytes(b.try_into().unwrap()));
    let action = d.get(23..27).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    Some((phase, target, weapon, [f(0), f(1), f(2)], action))
}

/// S5: NODE_ACTIVITY data: `u8 kind` (0 none, 1 scenario, 2 phone, 3 converse), `u32 scenario_hash`, `u16 target_net`, `u8 flags`.
/// For an on-foot player phone, flags encodes its observed state + 1; zero is unspecified.
pub fn activity(kind: u8, scenario_hash: u32, target_net: u16, flags: u8) -> Vec<u8> {
    let mut v = Vec::with_capacity(8);
    v.push(kind);
    v.extend_from_slice(&scenario_hash.to_le_bytes());
    v.extend_from_slice(&target_net.to_le_bytes());
    v.push(flags);
    v
}

pub fn read_activity(d: &[u8]) -> Option<(u8, u32, u16, u8)> {
    if d.len() < 8 {
        return None;
    }
    Some((
        d[0],
        u32::from_le_bytes(d[1..5].try_into().ok()?),
        u16::from_le_bytes([d[5], d[6]]),
        d[7],
    ))
}

/// S9: NODE_NPC_REACT data: `u8 reaction` (0 none, 1 flinch, 2 knockdown, 3 hands_up, 4 flee, 5 cower), `u16 actor_net`, `u32 t`.
pub fn npc_react(reaction: u8, actor_net: u16, t: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity(7);
    v.push(reaction);
    v.extend_from_slice(&actor_net.to_le_bytes());
    v.extend_from_slice(&t.to_le_bytes());
    v
}

pub const REACT_KNOCKDOWN: u8 = 2;

pub fn read_npc_react(d: &[u8]) -> Option<(u8, u16, u32)> {
    if d.len() < 7 {
        return None;
    }
    Some((d[0], u16::from_le_bytes([d[1], d[2]]), u32::from_le_bytes(d[3..7].try_into().ok()?)))
}

/// S13/S14: NODE_TRAFFIC data: `u8 kind` (0 player, 1 driven traffic, 2 parked), `u16 driver_npc_net`.
pub fn traffic_meta(kind: u8, driver_npc: u16) -> Vec<u8> {
    let mut v = Vec::with_capacity(3);
    v.push(kind);
    v.extend_from_slice(&driver_npc.to_le_bytes());
    v
}

pub fn read_traffic_meta(d: &[u8]) -> Option<(u8, u16)> {
    if d.len() < 3 {
        return None;
    }
    Some((d[0], u16::from_le_bytes([d[1], d[2]])))
}

/// S17: NODE_WANTED data: `u8 stars`, `u32 score`, `f32 x, y, z`, `u8 flags`.
pub fn wanted(stars: u8, score: u32, last_seen: [f32; 3], flags: u8) -> Vec<u8> {
    let mut v = Vec::with_capacity(18);
    v.push(stars);
    v.extend_from_slice(&score.to_le_bytes());
    for c in last_seen {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v.push(flags);
    v
}

pub fn read_wanted(d: &[u8]) -> Option<(u8, u32, [f32; 3], u8)> {
    if d.len() < 18 {
        return None;
    }
    let stars = d[0];
    let score = u32::from_le_bytes(d[1..5].try_into().ok()?);
    let x = f32::from_le_bytes(d[5..9].try_into().ok()?);
    let y = f32::from_le_bytes(d[9..13].try_into().ok()?);
    let z = f32::from_le_bytes(d[13..17].try_into().ok()?);
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return None;
    }
    Some((stars, score, [x, y, z], d[17]))
}

/// S30: EVENT_PROJECTILE data: `u32 weapon_hash`, `f32 x, y, z`, `f32 vx, vy, vz`. Newer clients add `u64 model` and
/// `f32 fall` after them (docs/PROTOCOL.md); the server reads and checks the first 28 bytes and passes all of it on.
pub fn projectile(weapon_hash: u32, pos: [f32; 3], vel: [f32; 3]) -> Vec<u8> {
    let mut v = Vec::with_capacity(28);
    v.extend_from_slice(&weapon_hash.to_le_bytes());
    for c in pos {
        v.extend_from_slice(&c.to_le_bytes());
    }
    for c in vel {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v
}

pub fn read_projectile(d: &[u8]) -> Option<(u32, [f32; 3], [f32; 3])> {
    if d.len() < 28 {
        return None;
    }
    let w = u32::from_le_bytes(d[0..4].try_into().ok()?);
    let f = |i: usize| -> Option<f32> {
        let v = f32::from_le_bytes(d[4 + i * 4..8 + i * 4].try_into().ok()?);
        v.is_finite().then_some(v)
    };
    Some((w, [f(0)?, f(1)?, f(2)?], [f(3)?, f(4)?, f(5)?]))
}

// ---- the reliable channel -------------------------------------------------------------------------

impl Item {
    /// Encoded byte length of this item on the wire.
    pub fn wire_size(&self) -> usize {
        match self {
            Item::Entity { .. } => 1 + 2 + 2 + 1 + 2,
            Item::Gone { .. } => 1 + 2,
            Item::PlayerBaseline { .. } => 1 + 2 + 4 + Pose::SIZE,
            Item::Node { data, .. } => 1 + 2 + 1 + 2 + 1 + data.len().min(MAX_DATA),
            Item::Event { data, .. } => 1 + 2 + 4 + 1 + 1 + data.len().min(MAX_DATA),
            Item::Claim { .. } => 1 + 2 + 1,
            Item::Blob { data, .. } => 1 + 1 + 1 + 1 + data.len().min(MAX_DATA),
        }
    }
}

/// The sending half of a reliable channel: items numbered from 1, sent again until an ACK covers them:
/// after `resend_ms`, or with `adaptive` (the default) after twice the measured round trip plus 30 ms, between
/// `min_resend_ms` and `resend_ms`. With `rto_mode` (N2), uses Jacobson/Karels SRTT + 4*RTTVAR (RFC 6298),
/// and with `fast_retransmit` (N2) resends immediately when an ACK mask reports a hole.
///
/// Items wait in two places: `unsent` (queued, never on the wire) and `flight` (sent, not acked). Only what is in
/// flight is looked at for a resend, and only when something there is due (`next_check`), so a flush of a channel
/// with nothing to do costs a comparison. A NODE still unsent is replaced in place by a newer version of the same
/// (entity, node): the receiver would drop the older one anyway, and a lost old version is no longer resent
/// when a newer one exists (newest wins). Ported from the idea of `Waiting::put` in sixm's
/// `crates/larp-net/src/outbox.rs` (commit 5f40c54, (c) the sixm contributors, GPL-3.0-or-later; see THIRD_PARTY.md).
#[derive(Debug)]
pub struct RelSend {
    /// The sequence number the next item sent gets: given when an item first goes out, not when it is queued, so
    /// what is urgent can go ahead of a bulk blob that is waiting its turn.
    next: u32,
    /// Queued and never sent, in the order of their tickets (contiguous: the first is `unsent_first`).
    unsent: VecDeque<Item>,
    unsent_first: u32,
    /// The ticket of the next item queued: what `push` returns (the sequence number it goes by, when no bulk blob
    /// is sent ahead of it).
    next_ticket: u32,
    /// The ticket of the newest unsent NODE of each (entity, node).
    unsent_node: HashMap<(u16, u8), u32>,
    /// The ticket of the newest unsent ENTITY or GONE of each entity: a NODE is not moved across one.
    unsent_barrier: HashMap<u16, u32>,
    /// Pieces of big blobs (a resource's files, a long event) waiting for their pace, and every blob queued behind
    /// them: they go after everything in `unsent`, at `bulk_bps` and with at most `bulk_window` in flight.
    bulk: VecDeque<Item>,
    /// The last bulk piece sent said more follow: no other blob may start until the last does (they would be
    /// taken for the pieces of one).
    bulk_open: bool,
    bulk_in_flight: usize,
    bulk_credit: f64,
    bulk_at: u64,
    /// Bytes a second the bulk pieces may take (0: no pacing: `push_bulk` queues them like any other item).
    pub bulk_bps: u64,
    /// How many bulk pieces may be on the wire unacked.
    pub bulk_window: usize,
    /// Sent and not acked.
    flight: BTreeMap<u32, Flight>,
    /// Nothing in flight is due before this (0: look now).
    next_check: u64,
    pub resend_ms: u64,
    pub min_resend_ms: u64,
    pub adaptive: bool,
    /// N2: RFC 6298 Jacobson/Karels RTO (`srtt + 4 * rttvar`, clamped 40..500 ms).
    pub rto_mode: bool,
    /// N2: immediately retransmit an unacked item when a higher sequence number is acked in the mask.
    pub fast_retransmit: bool,
    /// How many items went out more than once (for the stats and the tests).
    pub resent: u64,
    /// How many resends were triggered by ACK-gap fast retransmit.
    pub fast_resents: u64,
    /// Total reliable transmissions (initial + resends), used with `loss_ema`.
    pub sent_total: u64,
    /// Smoothed loss ratio (0.0..1.0) estimated from retransmissions vs sends.
    pub loss_ema: f64,
    /// How many NODE versions replaced an older one still waiting (newest wins).
    pub coalesced: u64,
    /// The smoothed round trip (ms) measured from acks, once there is one.
    pub srtt: Option<f64>,
    /// Round-trip variance (ms) for RFC 6298 RTO.
    pub rttvar: Option<f64>,
    last_now: u64,
}

#[derive(Debug)]
struct Flight {
    item: Item,
    /// A piece of a bulk blob (counted against the window).
    bulk: bool,
    /// When it last went out.
    sent: u64,
    /// When it first went out, while it went out only once (an ack of a resent item says nothing of the round trip).
    first: Option<u64>,
    /// Flagged for fast retransmit (a higher sequence was acked while this one was not): since when.
    fast: Option<u64>,
}

impl Default for RelSend {
    fn default() -> Self {
        RelSend {
            next: 1,
            unsent: VecDeque::new(),
            unsent_first: 1,
            next_ticket: 1,
            bulk: VecDeque::new(),
            bulk_open: false,
            bulk_in_flight: 0,
            bulk_credit: 0.0,
            bulk_at: 0,
            bulk_bps: 0,
            bulk_window: 256,
            unsent_node: HashMap::new(),
            unsent_barrier: HashMap::new(),
            flight: BTreeMap::new(),
            next_check: u64::MAX,
            resend_ms: 200,
            min_resend_ms: 60,
            adaptive: true,
            rto_mode: false,
            fast_retransmit: false,
            resent: 0,
            fast_resents: 0,
            sent_total: 0,
            loss_ema: 0.0,
            coalesced: 0,
            srtt: None,
            rttvar: None,
            last_now: 0,
        }
    }
}

impl RelSend {
    /// Queues an item; returns the sequence number it goes by. A NODE newer than one of the same (entity, node)
    /// still waiting takes that one's place (and number).
    pub fn push(&mut self, item: Item) -> u32 {
        // Blobs keep their order (and their pieces stay together): one queued while a bulk blob waits or is half sent
        // goes behind it, at the bulk pace. Everything else goes past it.
        if matches!(item, Item::Blob { .. }) && (self.bulk_open || !self.bulk.is_empty()) {
            self.bulk.push_back(item);
            return 0;
        }
        match &item {
            Item::Node { net, node, version, .. } => {
                let key = (*net, *node);
                if let Some(&seq) = self.unsent_node.get(&key) {
                    let across = self.unsent_barrier.get(net).is_some_and(|&b| b.wrapping_sub(seq) as i32 > 0);
                    let at = seq.wrapping_sub(self.unsent_first) as usize;
                    if !across {
                        if let Some(Item::Node { version: old, .. }) = self.unsent.get(at) {
                            if newer16(*version, *old) {
                                self.unsent[at] = item;
                                self.coalesced += 1;
                                return seq;
                            }
                        }
                    }
                }
                let ticket = self.next_ticket;
                self.unsent_node.insert(key, ticket);
                self.queue(item)
            }
            Item::Entity { net, .. } | Item::PlayerBaseline { net, .. } | Item::Gone { net } => {
                self.unsent_barrier.insert(*net, self.next_ticket);
                self.queue(item)
            }
            _ => self.queue(item),
        }
    }

    fn queue(&mut self, item: Item) -> u32 {
        let ticket = self.next_ticket;
        self.next_ticket = ticket.wrapping_add(1);
        if self.unsent.is_empty() {
            self.unsent_first = ticket;
        }
        self.unsent.push_back(item);
        ticket
    }

    /// Queues the pieces of one big blob (all of its items, in order) to go at `bulk_bps` after everything else
    /// queued, a window at a time: the entities and nodes pushed meanwhile are not stuck behind it. With no pace set,
    /// or a blob that is not in pieces, they are queued as any other.
    pub fn push_bulk(&mut self, items: Vec<Item>) {
        if self.bulk_bps == 0 || items.len() < 2 || !items.iter().all(|i| matches!(i, Item::Blob { .. })) {
            for it in items {
                self.push(it);
            }
            return;
        }
        self.bulk.extend(items);
    }

    /// How many bulk pieces wait to go (not counting those on the wire).
    pub fn bulk_waiting(&self) -> usize {
        self.bulk.len()
    }

    /// How long an item waits for its ack before it goes again.
    pub fn resend_after(&self) -> u64 {
        if self.rto_mode {
            return match (self.srtt, self.rttvar) {
                (Some(s), Some(v)) => ((s + 4.0 * v).round() as u64).clamp(40, 500),
                (Some(s), None) => ((s * 2.0).round() as u64).clamp(40, 500),
                _ => self.resend_ms,
            };
        }
        match self.srtt {
            Some(r) if self.adaptive => ((r * 2.0) as u64 + 30).clamp(self.min_resend_ms, self.resend_ms.max(self.min_resend_ms)),
            _ => self.resend_ms,
        }
    }

    /// Whether a flush at `now` could send anything: something never sent, or something in flight that may be due.
    /// A comparison, so a server may ask it of every player after every datagram.
    pub fn has_work(&self, now_ms: u64) -> bool {
        !self.unsent.is_empty() || !self.bulk.is_empty() || now_ms >= self.next_check
    }

    fn fast_cool(&self) -> u64 {
        self.srtt.map_or(40, |s| (s * 0.6).round().clamp(25.0, 150.0) as u64)
    }

    /// Collects due `(seq, Item)` pairs (resends first, then items never sent), up to `max`.
    fn collect_due(&mut self, now_ms: u64, max: usize) -> Vec<(u32, Item)> {
        self.last_now = self.last_now.max(now_ms);
        let mut out = Vec::new();
        if now_ms >= self.next_check {
            let wait = self.resend_after();
            let fast_cool = self.fast_cool();
            let mut next = u64::MAX;
            let mut full = false;
            for (&seq, f) in self.flight.iter_mut() {
                if out.len() >= max {
                    full = true;
                    break;
                }
                let is_fast = self.fast_retransmit && f.fast.is_some_and(|m| now_ms >= m) && now_ms.saturating_sub(f.sent) >= fast_cool;
                if !is_fast && now_ms.saturating_sub(f.sent) < wait {
                    // Not due: when it will be (sooner if flagged for a fast resend).
                    let mut at = f.sent + wait;
                    if self.fast_retransmit {
                        if let Some(m) = f.fast {
                            at = at.min(m.max(f.sent + fast_cool));
                        }
                    }
                    next = next.min(at);
                    continue;
                }
                self.resent += 1;
                if is_fast {
                    self.fast_resents += 1;
                    f.fast = None;
                }
                f.first = None;
                self.loss_ema = self.loss_ema * 0.9 + 0.1;
                self.sent_total += 1;
                f.sent = now_ms;
                // A NODE that has a newer version waiting goes as that one (the newest is in the queue as well,
                // so it is delivered either way, and what the receiver holds is never older than it was).
                if let Item::Node { net, node, .. } = &f.item {
                    if let Some(&q) = self.unsent_node.get(&(*net, *node)) {
                        if let Some(newer @ Item::Node { .. }) = self.unsent.get(q.wrapping_sub(self.unsent_first) as usize) {
                            f.item = newer.clone();
                        }
                    }
                }
                next = next.min(now_ms + wait);
                out.push((seq, f.item.clone()));
            }
            self.next_check = if full { now_ms } else { next };
        }
        while out.len() < max {
            let Some(item) = self.unsent.pop_front() else { break };
            let ticket = self.unsent_first;
            self.unsent_first = ticket.wrapping_add(1);
            if let Item::Node { net, node, .. } = &item {
                if self.unsent_node.get(&(*net, *node)) == Some(&ticket) {
                    self.unsent_node.remove(&(*net, *node));
                }
            }
            if self.unsent.is_empty() {
                self.unsent_barrier.clear();
                self.unsent_node.clear();
            }
            self.send_new(item, false, now_ms, &mut out);
        }
        if !self.bulk.is_empty() {
            let credit_cap = (self.bulk_bps as f64 / 10.0).max(2400.0);
            self.bulk_credit = (self.bulk_credit + now_ms.saturating_sub(self.bulk_at) as f64 / 1000.0 * self.bulk_bps as f64).min(credit_cap);
            self.bulk_at = now_ms;
            // Only when nothing else is waiting to go ahead of it (what is queued is sent first), or to go on with a
            // blob already begun.
            while out.len() < max && (self.unsent.is_empty() || self.bulk_open) && self.bulk_in_flight < self.bulk_window && self.bulk_credit > 0.0 {
                let Some(item) = self.bulk.pop_front() else { break };
                self.bulk_credit -= (item.wire_size() + 4) as f64;
                self.bulk_open = matches!(item, Item::Blob { more: true, .. });
                self.bulk_in_flight += 1;
                self.send_new(item, true, now_ms, &mut out);
            }
        } else {
            self.bulk_at = now_ms;
        }
        out
    }

    /// An item going out for the first time: numbered, and in flight.
    fn send_new(&mut self, item: Item, bulk: bool, now_ms: u64, out: &mut Vec<(u32, Item)>) {
        let seq = self.next;
        self.next = seq.wrapping_add(1);
        self.loss_ema *= 0.95;
        self.sent_total += 1;
        self.next_check = self.next_check.min(now_ms + self.resend_after());
        self.flight.insert(seq, Flight { item: item.clone(), bulk, sent: now_ms, first: Some(now_ms), fast: None });
        out.push((seq, item));
    }

    /// The messages to send now: new items, and old ones not acked within `resend_after`.
    /// At most `max` (a burst limit), oldest first.
    pub fn due(&mut self, now_ms: u64, max: usize) -> Vec<Msg> {
        if !self.has_work(now_ms) {
            return Vec::new();
        }
        self.collect_due(now_ms, max).into_iter().map(|(seq, item)| Msg::Rel { seq, item }).collect()
    }

    /// N1: Packs due reliable items into `Msg::RelBatch` datagrams up to `max_bytes` each, piggybacking
    /// `(ack_upto, ack_mask)` on every batch.
    pub fn due_batches(&mut self, now_ms: u64, max_items: usize, max_bytes: usize, ack_upto: u32, ack_mask: u32) -> Vec<Msg> {
        if !self.has_work(now_ms) {
            return Vec::new();
        }
        let items = self.collect_due(now_ms, max_items);
        if items.is_empty() {
            return Vec::new();
        }
        let max_bytes = max_bytes.max(256);
        let mut out = Vec::new();
        let mut cur: Vec<(u32, Item)> = Vec::new();
        // header: VM (2) + type (1) + ack_upto (4) + ack_mask (4) + count (1) = 12 bytes
        let mut size = 12usize;
        for (seq, item) in items {
            let need = 4 + item.wire_size();
            if !cur.is_empty() && (size + need > max_bytes || cur.len() >= 255) {
                out.push(Msg::RelBatch { ack_upto, ack_mask, items: std::mem::take(&mut cur) });
                size = 12;
            }
            size += need;
            cur.push((seq, item));
        }
        if !cur.is_empty() {
            out.push(Msg::RelBatch { ack_upto, ack_mask, items: cur });
        }
        out
    }

    /// An ACK, at the time of the last `due` call (see `on_ack_at`).
    pub fn on_ack(&mut self, upto: u32, mask: u32) {
        let now = self.last_now;
        self.on_ack_at(upto, mask, now);
    }

    fn acked(&mut self, s: u32, now: u64) {
        if let Some(f) = self.flight.remove(&s) {
            if f.bulk {
                self.bulk_in_flight = self.bulk_in_flight.saturating_sub(1);
            }
            if let Some(t) = f.first {
                let rtt = now.saturating_sub(t) as f64;
                match (self.srtt, self.rttvar) {
                    (Some(sr), Some(rv)) => {
                        let err = (sr - rtt).abs();
                        self.rttvar = Some(rv * 0.75 + err * 0.25);
                        self.srtt = Some(sr * 0.875 + rtt * 0.125);
                    }
                    (Some(sr), None) => {
                        self.rttvar = Some((sr - rtt).abs());
                        self.srtt = Some(sr * 0.875 + rtt * 0.125);
                    }
                    _ => {
                        self.srtt = Some(rtt);
                        self.rttvar = Some(rtt * 0.5);
                    }
                }
                // The wait changed with the round trip: look at what is in flight again.
                self.next_check = 0;
            }
        }
    }

    /// An ACK that came at `now`: the items it covers are done, and those sent only once measure the round trip.
    pub fn on_ack_at(&mut self, upto: u32, mask: u32, now: u64) {
        self.last_now = self.last_now.max(now);
        let covered: Vec<u32> = self.flight.range(..=upto).map(|(&s, _)| s).collect();
        let mut highest_acked = upto;
        for s in covered {
            self.acked(s, now);
        }
        for i in 0..32 {
            if mask & (1 << i) != 0 {
                let s = upto.wrapping_add(2 + i);
                self.acked(s, now);
                highest_acked = s;
            }
        }
        // Wrapped sequence numbers below `upto` (the range above misses them): as before, everything up to it.
        if let Some((&last, _)) = self.flight.iter().next_back() {
            if last.wrapping_sub(upto) as i32 <= 0 || self.flight.keys().next().is_some_and(|&f| f.wrapping_sub(upto) as i32 <= 0) {
                self.flight.retain(|&s, _| s.wrapping_sub(upto) as i32 > 0);
                self.bulk_in_flight = self.flight.values().filter(|f| f.bulk).count();
            }
        }
        // N2: if a higher sequence number was acked while earlier items remain pending, mark the holes for fast resend.
        if self.fast_retransmit && mask != 0 {
            let mut marked = false;
            for (&s, f) in self.flight.iter_mut() {
                if highest_acked.wrapping_sub(s) as i32 > 0 && f.fast.is_none() {
                    f.fast = Some(now);
                    marked = true;
                }
            }
            if marked {
                self.next_check = 0;
            }
        }
        if self.flight.is_empty() {
            self.next_check = if self.unsent.is_empty() && self.bulk.is_empty() { u64::MAX } else { 0 };
        }
    }

    /// Items queued or on the wire (not the bulk pieces waiting for their pace: see `pending`).
    pub fn unacked(&self) -> usize {
        self.unsent.len() + self.flight.len()
    }

    /// Everything not yet acked, the bulk pieces waiting included.
    pub fn pending(&self) -> usize {
        self.unacked() + self.bulk.len()
    }
}

/// The receiving half: hands items over once each, in order, and says what to ack.
#[derive(Debug)]
pub struct RelRecv {
    next: u32,
    early: BTreeMap<u32, Item>,
    ack_due: bool,
}

impl Default for RelRecv {
    fn default() -> Self {
        RelRecv { next: 1, early: BTreeMap::new(), ack_due: false }
    }
}

impl RelRecv {
    /// The items now ready, in order (none for a repeat, or one that comes before a gap).
    pub fn on_rel(&mut self, seq: u32, item: Item) -> Vec<Item> {
        self.ack_due = true;
        let ahead = seq.wrapping_sub(self.next);
        if ahead >= 4096 {
            return Vec::new(); // already delivered, or absurdly far ahead
        }
        if ahead > 0 {
            self.early.insert(seq, item);
            return Vec::new();
        }
        let mut out = vec![item];
        self.next = self.next.wrapping_add(1);
        while let Some(it) = self.early.remove(&self.next) {
            out.push(it);
            self.next = self.next.wrapping_add(1);
        }
        out
    }

    pub fn ack_pair(&self) -> (u32, u32) {
        let upto = self.next.wrapping_sub(1);
        if self.early.is_empty() {
            return (upto, 0);
        }
        let mut mask = 0u32;
        for i in 0..32 {
            if self.early.contains_key(&upto.wrapping_add(2 + i)) {
                mask |= 1 << i;
            }
        }
        (upto, mask)
    }

    pub fn ack(&self) -> Msg {
        let (upto, mask) = self.ack_pair();
        Msg::Ack { upto, mask }
    }

    /// Clears the pending ACK flag when an ACK was piggybacked on another datagram (N1).
    pub fn clear_ack_due(&mut self) {
        self.ack_due = false;
    }

    pub fn is_ack_due(&self) -> bool {
        self.ack_due
    }

    /// An ACK, if anything arrived since the last one.
    pub fn take_ack(&mut self) -> Option<Msg> {
        std::mem::take(&mut self.ack_due).then(|| self.ack())
    }
}

// ---- the shared clock -----------------------------------------------------------------------------

/// The client's estimate of the server's clock, from PING/PONG: of the last 8 answers, the one
/// with the shortest round trip (the least queueing), assuming the way there took half of it.
#[derive(Debug, Default)]
pub struct ClockSync {
    samples: Vec<(u64, i64)>,
    pub offset: Option<i64>,
    pub rtt_ms: Option<u64>,
}

impl ClockSync {
    pub fn on_pong(&mut self, sent_local: u64, server_ms: u64, now_local: u64) {
        let rtt = now_local.saturating_sub(sent_local);
        let off = server_ms as i64 + (rtt / 2) as i64 - now_local as i64;
        self.samples.push((rtt, off));
        if self.samples.len() > 8 {
            self.samples.remove(0);
        }
        let best = self.samples.iter().min_by_key(|s| s.0).unwrap();
        self.rtt_ms = Some(best.0);
        self.offset = Some(best.1);
    }

    /// The shared clock now (u32 milliseconds, as the messages carry it).
    pub fn server_now(&self, now_local: u64) -> Option<u32> {
        Some((now_local as i64 + self.offset?) as u32)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions_order_releases_above_their_betas() {
        use std::cmp::Ordering::*;
        assert_eq!(crate::version_cmp("0.2.8", "0.2.9-beta.1"), Some(Less));
        assert_eq!(crate::version_cmp("0.2.9-beta.1", "0.2.9-beta.2"), Some(Less));
        assert_eq!(crate::version_cmp("0.2.9-beta.10", "0.2.9-beta.2"), Some(Greater));
        assert_eq!(crate::version_cmp("0.2.9", "0.2.9-beta.9"), Some(Greater));
        assert_eq!(crate::version_cmp("v0.2.9", "0.2.9"), Some(Equal));
        assert_eq!(crate::version_cmp("0.3.0", "0.2.12"), Some(Greater));
        assert_eq!(crate::version_cmp("x", "0.2.9"), None);
        let h = crate::Msg::hello_with_version("Ana", "", "pw", 9, "0.2.9-beta.2");
        assert_eq!(crate::Msg::hello_session(&h), Some(9));
        assert_eq!(crate::Msg::hello_password(&h).as_deref(), Some("pw"));
        assert_eq!(crate::Msg::hello_client_version(&h).as_deref(), Some("0.2.9-beta.2"));
        assert_eq!(crate::Msg::hello_client_version(&crate::Msg::hello_with_session("Ana", "", "", 9)), None);
        // A per-server key after the version: what came before reads as it did.
        let k = "0123456789abcdef0123456789abcdef01234567";
        let h = crate::Msg::hello_with_server_key("Ana", "install0123456789", "pw", 9, "0.3.2", k);
        assert_eq!(crate::Msg::hello_key(&h).as_deref(), Some("install0123456789"));
        assert_eq!(crate::Msg::hello_client_version(&h).as_deref(), Some("0.3.2"));
        assert_eq!(crate::Msg::hello_server_key(&h).as_deref(), Some(k));
        assert_eq!(crate::Msg::hello_server_key(&crate::Msg::hello_with_version("Ana", "", "", 9, "0.3.1")), None);
        assert_eq!(crate::Msg::hello_server_key(&crate::Msg::hello_with_server_key("Ana", "", "", 9, "0.3.2", "short")), None);
        // A Discord pass after the per-server key, with one or without.
        let pass = "0123456789abcdef".repeat(4);
        let h = crate::Msg::hello_with_discord("Ana", "install0123456789", "pw", 9, "0.3.2", k, &pass);
        assert_eq!(crate::Msg::hello_server_key(&h).as_deref(), Some(k));
        assert_eq!(crate::Msg::hello_discord_pass(&h).as_deref(), Some(pass.as_str()));
        let h = crate::Msg::hello_with_discord("Ana", "install0123456789", "", 9, "0.3.2", "", &pass);
        assert_eq!((crate::Msg::hello_server_key(&h), crate::Msg::hello_discord_pass(&h).as_deref()), (None, Some(pass.as_str())));
        assert_eq!(crate::Msg::hello_discord_pass(&crate::Msg::hello_with_server_key("Ana", "", "", 9, "0.3.2", k)), None);
        assert_eq!(crate::Msg::hello_discord_pass(&crate::Msg::hello_with_discord("Ana", "", "", 9, "0.3.2", k, &pass.to_uppercase())), None);
    }

    use super::*;

    fn pose(x: f32) -> Pose {
        Pose { pos: [x, -5531.26, 7.01], heading: 90.0, vel: [1.0, 0.0, 0.0], flags: 1, rot: [2.0, -1.5], spin: None }
    }

    #[test]
    fn vehicle_plates_use_exact_wire_text_and_only_two_sources() {
        let owner = read_plate(b"\0A  0123Z").unwrap();
        assert_eq!(owner.text(), "A  0123Z");
        assert!(!owner.pinned);
        assert_eq!(owner.encode(), b"\0A  0123Z");
        let pin = Plate::pinned("s  1").unwrap();
        assert_eq!(pin.encode(), b"\x01S  1");
        assert_eq!(read_plate(&pin.encode()), Some(pin));
        assert_eq!(read_plate(b"\x019").unwrap().text(), "9");
        for invalid in ["", " ", " A", "A ", "A\tB", "A\n", "A\0B", "AB-1", "Ä", "123456789"] {
            assert!(Plate::pinned(invalid).is_none());
            assert!(read_plate(format!("\0{invalid}").as_bytes()).is_none());
        }
        for invalid in [&[][..], b"\0ab", b"\x01ab", b"\x02ABC", b"\0\xff"] {
            assert!(read_plate(invalid).is_none());
        }
    }

    #[test]
    fn every_message_round_trips() {
        let all = vec![
            Msg::Hello { version: VERSION, name: "Zoë".into() },
            Msg::Move { net: 3, seq: 7, t: 123_456, pose: pose(-2349.14) },
            Msg::Bye,
            Msg::Ping { t: 123 },
            Msg::Pong { t: 456, server_ms: 789 },
            Msg::Welcome { id: 3, tick_hz: 20, server_ms: 1000 },
            Msg::Refuse { reason: "server full".into() },
            Msg::Snapshot { tick: 99, moved: vec![Moved { net: 1, t: 5, pose: pose(1.0) }, Moved { net: 2, t: 6, pose: pose(2.0) }] },
            Msg::Rel { seq: 1, item: Item::Entity { net: 4, owner: 3, kind: ENTITY_VEHICLE, local: 9 } },
            Msg::Rel { seq: 2, item: Item::Gone { net: 4 } },
            Msg::Rel { seq: 3, item: Item::Node { net: 3, node: NODE_APPEARANCE, version: 2, data: appearance(0xFBF1_DAE4_1545_B75D, 7) } },
            Msg::Rel { seq: 4, item: Item::Event { net: 3, t: 99, event: EVENT_JUMP, data: vec![] } },
            Msg::Rel { seq: 5, item: Item::Claim { local: 1, kind: ENTITY_VEHICLE } },
            Msg::Rel { seq: 6, item: Item::Blob { kind: blob::KIND_EVENT, more: true, data: vec![1, 2, 3] } },
            Msg::Rel { seq: 7, item: Item::Blob { kind: blob::KIND_HELLO_PLATES, more: false, data: vec![] } },
            Msg::Rel { seq: 8, item: Item::Node { net: 4, node: NODE_PLATE, version: 1, data: b"\0VIMP 01".to_vec() } },
            Msg::Ack { upto: 10, mask: 0b101 },
            Msg::Voice { seq: 65535, flags: VF_PROXIMITY, range: 3.0, channels: vec![1, -1, 70000], players: vec![2, 9], data: vec![0xFC; 80] },
            Msg::VoiceState { channel: 5, listens: vec![5, 6] },
            Msg::VoiceFrom { from: 2, seq: 3, range: 6.0, data: vec![1, 2, 3] },
            Msg::VoiceAck { seq: 7, heard_by: 3, flags: VA_MUTED },
            Msg::GlobalBlips { seq: 12, part: 0, parts: 1, players: vec![(3, [1.0, 2.0, 3.0]), (7, [-4.0, 0.5, 6.0])] },
        ];
        for m in all {
            assert_eq!(Msg::decode(&m.encode()), Some(m));
        }
    }

    #[test]
    fn the_move_message_has_the_size_the_client_expects() {
        // magic 2 + type 1 + net 2 + seq 4 + t 4 + pose 37
        assert_eq!(Msg::Move { net: 0, seq: 0, t: 0, pose: Pose::default() }.encode().len(), 50);
        assert_eq!(Pose::SIZE, 37);
    }

    #[test]
    fn a_vehicles_spin_rides_after_its_epoch_and_in_the_snapshot_tail() {
        let spun = Pose { spin: Some([0.25, -1.5, 2.125]), ..pose(1.0) };
        // MOVE: epoch, then spin; the epoch is where it was, and a MOVE without the epoch has no spin.
        let b = Msg::move_with_epoch(4, 9, 77, &spun, 513);
        assert_eq!(b.len(), 50 + 2 + SPIN_SIZE);
        // The same bytes client/wire_test.cpp checks the C++ writer against.
        assert_eq!(&b[50..], &[0x01, 0x02, 0xFA, 0x00, 0x24, 0xFA, 0x4D, 0x08]);
        assert_eq!(Msg::move_epoch(&b), Some(513));
        assert_eq!(Msg::decode(&b), Some(Msg::Move { net: 4, seq: 9, t: 77, pose: spun }));
        let plain = Msg::Move { net: 4, seq: 9, t: 77, pose: spun }.encode();
        assert_eq!(plain.len(), 50);
        assert_eq!(Msg::decode(&plain), Some(Msg::Move { net: 4, seq: 9, t: 77, pose: pose(1.0) }));
        let epoch_only = Msg::move_with_epoch(4, 9, 77, &pose(1.0), 3);
        assert_eq!(Msg::decode(&epoch_only), Some(Msg::Move { net: 4, seq: 9, t: 77, pose: pose(1.0) }));
        // SNAPSHOT: the spins of the entries that have one, after all the entries.
        let moved = vec![
            Moved { net: 1, t: 5, pose: pose(1.0) },
            Moved { net: 2, t: 6, pose: spun },
            Moved { net: 3, t: 7, pose: Pose { spin: Some([0.0, 0.0, -0.5]), ..pose(3.0) } },
        ];
        let snap = Msg::Snapshot { tick: 9, moved: moved.clone() };
        let b = snap.encode();
        assert_eq!(b.len(), 8 + 3 * 43 + 2 + 2 * (1 + SPIN_SIZE));
        assert_eq!(Msg::decode(&b), Some(snap));
        // An older receiver reads the same entries and stops at the tail: the bytes before it are the old snapshot.
        let old = Msg::Snapshot { tick: 9, moved: moved.iter().map(|m| Moved { pose: Pose { spin: None, ..m.pose }, ..*m }).collect() };
        assert_eq!(&b[..8 + 3 * 43], &old.encode()[..]);
        // A tail naming an entry that is not there, or cut short, is a bad snapshot.
        let mut bad = b.clone();
        let at = 8 + 3 * 43 + 2;
        bad[at] = 3;
        assert_eq!(Msg::decode(&bad), None);
        assert_eq!(Msg::decode(&b[..b.len() - 1]), None);
        // Rounded to the thousandth, and held within what an i16 carries.
        assert_eq!(spin_wire([0.00049, -100.0, f32::NAN]), [0.0, -SPIN_MAX, 0.0]);
        let fast = Msg::move_with_epoch(4, 9, 77, &Pose { spin: Some([40.0, 0.0, 0.0]), ..pose(1.0) }, 0);
        let Some(Msg::Move { pose: p, .. }) = Msg::decode(&fast) else { panic!() };
        assert_eq!(p.spin, Some([SPIN_MAX, 0.0, 0.0]));
    }

    #[test]
    fn snapshots_with_spins_still_fit_a_datagram() {
        let car = Moved { net: 1, t: 5, pose: Pose { spin: Some([1.0, 2.0, 3.0]), ..pose(1.0) } };
        let ped = Moved { net: 2, t: 5, pose: pose(2.0) };
        for mix in [vec![ped; 60], vec![car; 60], (0..60).map(|i| if i % 3 == 0 { car } else { ped }).collect()] {
            let chunks = snapshot_chunks(&mix, 27, SNAPSHOT_MAX_BYTES);
            assert_eq!(chunks.iter().map(|c| c.len()).sum::<usize>(), mix.len());
            for c in &chunks {
                assert!(!c.is_empty() && c.len() <= 27);
                let n = Msg::Snapshot { tick: 1, moved: c.to_vec() }.encode().len();
                assert!(n <= SNAPSHOT_MAX_BYTES, "{n} bytes");
            }
        }
        // Without spins it is the 27 a datagram it always was.
        assert_eq!(snapshot_chunks(&[ped; 54], 27, SNAPSHOT_MAX_BYTES).len(), 2);
        assert!(snapshot_chunks(&[], 27, SNAPSHOT_MAX_BYTES).is_empty());
    }

    #[test]
    fn garbage_and_truncated_messages_are_refused() {
        assert_eq!(Msg::decode(b"XX\x01"), None);
        let mut b = Msg::Move { net: 1, seq: 1, t: 0, pose: pose(0.0) }.encode();
        b.pop();
        assert_eq!(Msg::decode(&b), None);
        let mut nan = Msg::Move { net: 1, seq: 1, t: 0, pose: pose(0.0) }.encode();
        nan[13..17].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(Msg::decode(&nan), None);
        assert_eq!(Msg::decode(&[b'V', b'M', REL, 1, 0, 0, 0, 99]), None);
    }

    #[test]
    fn an_old_hello_shows_its_version() {
        // v1: version 1, name "a", u64 model.
        let v1 = [b'V', b'M', HELLO, 1, 0, 1, b'a', 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(Msg::hello_version(&v1), Some(1));
        assert_eq!(Msg::hello_version(&Msg::Hello { version: VERSION, name: "x".into() }.encode()), Some(2));
        // The install's key rides after the name, and a HELLO with it still decodes as a HELLO.
        let plain = Msg::Hello { version: VERSION, name: "Ana".into() }.encode();
        assert_eq!(Msg::hello_key(&plain), None);
        let keyed = Msg::hello_with_key("Ana", "0123456789abcdef0123");
        assert_eq!(Msg::hello_key(&keyed).as_deref(), Some("0123456789abcdef0123"));
        assert_eq!(Msg::decode(&keyed), Some(Msg::Hello { version: VERSION, name: "Ana".into() }));
        assert_eq!(Msg::hello_key(&Msg::hello_with_key("Ana", "short")), None);
        assert_eq!(Msg::hello_key(&Msg::hello_with_key("Ana", "has spaces and such!")), None);
        // The password rides after the key, with or without one.
        assert_eq!(Msg::hello_password(&keyed), None);
        let pw = Msg::hello_with_password("Ana", "0123456789abcdef0123", "s3cret pass");
        assert_eq!(Msg::hello_key(&pw).as_deref(), Some("0123456789abcdef0123"));
        assert_eq!(Msg::hello_password(&pw).as_deref(), Some("s3cret pass"));
        let pw = Msg::hello_with_password("Ana", "", "x");
        assert_eq!(Msg::hello_key(&pw), None);
        assert_eq!(Msg::hello_password(&pw).as_deref(), Some("x"));
        assert_eq!(Msg::decode(&pw), Some(Msg::Hello { version: VERSION, name: "Ana".into() }));
    }

    #[test]
    fn a_hello_in_windows_1252_still_decodes() {
        // What a client up to 0.3.5-beta.1 sent for "Dómasosoy" and the password "contraseña": Windows-1252 bytes.
        let mut b = Msg::hello_with_password("Dxmasosoy", "", "contrasexa");
        let at = b.iter().position(|&c| c == b'x').unwrap();
        b[at] = 0xF3;
        let at = b.iter().rposition(|&c| c == b'x').unwrap();
        b[at] = 0xF1;
        assert_eq!(Msg::decode(&b), Some(Msg::Hello { version: VERSION, name: "Dómasosoy".into() }));
        assert_eq!(Msg::hello_password(&b).as_deref(), Some("contraseña"));
        // UTF-8, from a newer client, as it is.
        let utf8 = Msg::hello_with_password("Dómasosoy", "", "contraseña");
        assert_eq!(Msg::decode(&utf8), Some(Msg::Hello { version: VERSION, name: "Dómasosoy".into() }));
        assert_eq!(Msg::hello_password(&utf8).as_deref(), Some("contraseña"));
        // Windows-1252's own row, and a name that grows past MAX_NAME once decoded is cut to it.
        assert_eq!(utf8_or_ansi(&[0x80, b' ', 0x99, b' ', 0xE9]), "€ ™ é");
        let mut long = Msg::Hello { version: VERSION, name: "a".repeat(MAX_NAME) }.encode();
        let n = long.len();
        long[n - MAX_NAME..].fill(0x80);
        let Some(Msg::Hello { name, .. }) = Msg::decode(&long) else { panic!("not decoded") };
        assert!(name.len() <= MAX_NAME && name.chars().all(|c| c == '€'));
    }

    #[test]
    fn server_info_round_trips() {
        assert_eq!(read_info_request(&info_request(77)), Some(77));
        assert_eq!(read_info_request(&Msg::Ping { t: 77 }.encode()), None);
        for (spawn, locked) in [(None, false), (Some([1.0, -2.5, 30.0, 90.0]), true)] {
            let i = ServerInfo { t: 5, version: VERSION, name: "Home".into(), players: 3, max: 32, spawn, locked };
            assert_eq!(ServerInfo::decode(&i.encode()), Some(i.clone()));
            // An older server's reply has no locked byte.
            let mut old = i.encode();
            old.pop();
            assert_eq!(ServerInfo::decode(&old).map(|x| x.locked), Some(false));
        }
        assert_eq!(Msg::decode(&info_request(1)), None);
    }

    #[test]
    fn server_info_carries_a_whole_name() {
        let long = "Ultimate Roleplay | Serious RP, Voice+Text | UL-RP.COM";
        assert!(long.len() > MAX_NAME);
        let i = ServerInfo { t: 9, version: VERSION, name: long.into(), players: 1, max: 64, spawn: Some([1.0, 2.0, 3.0, 4.0]), locked: true };
        let b = i.encode();
        // A newer client reads the whole name, and the rest as before.
        assert_eq!(ServerInfo::decode(&b), Some(i.clone()));
        // The first name in the reply is the short one: what a client from before reads (it stops after locked).
        let short = clip(long);
        assert_eq!(b[3 + 8 + 2] as usize, short.len());
        assert_eq!(&b[3 + 8 + 2 + 1..3 + 8 + 2 + 1 + short.len()], short.as_bytes());
        let old = &b[..b.len() - 1 - long.len()];
        assert_eq!(ServerInfo::decode(old).map(|x| (x.name, x.locked)), Some((short.to_string(), true)));
        // A name that fits is sent once, as before.
        let fits = ServerInfo { name: "Home".into(), ..i.clone() };
        assert_eq!(fits.encode().len(), 3 + 8 + 2 + 1 + 4 + 2 + 1 + 16 + 1);
        // Longer than the limit: cut on a character boundary, never in the middle of one.
        let huge = ServerInfo { name: "é".repeat(100), ..i.clone() };
        let got = ServerInfo::decode(&huge.encode()).unwrap().name;
        assert_eq!(got, "é".repeat(MAX_SERVER_NAME / 2));
        // A whole name cut short in transit, or one that is not the short name's continuation: the short one stands.
        let cut = &b[..b.len() - 3];
        assert_eq!(ServerInfo::decode(cut).map(|x| x.name), Some(short.to_string()));
        let mut other = b.clone();
        let at = other.len() - long.len();
        other[at] = b'X';
        assert_eq!(ServerInfo::decode(&other).map(|x| x.name), Some(short.to_string()));
    }

    #[test]
    fn long_names_are_cut_on_a_character_boundary() {
        let s = "ñ".repeat(40);
        assert!(clip(&s).len() <= MAX_NAME);
        assert!(clip(&s).chars().all(|c| c == 'ñ'));
    }

    #[test]
    fn node_data_round_trips() {
        assert_eq!(read_appearance(&appearance(5, 6)), Some((5, 6)));
        assert_eq!(read_vehicle(&vehicle(300, -1)), Some((300, -1)));
        assert_eq!(read_weapon(&weapon(0xDEAD_BEEF_0000_0001, true)), Some((0xDEAD_BEEF_0000_0001, true)));
        assert_eq!(read_health(&health(-5, true)), Some((-5, true)));
        assert_eq!(read_shot(&shot([1.5, -2.0, 3.25])), Some([1.5, -2.0, 3.25]));
        assert_eq!(read_shot(&[0, 1]), None);
        // C3: a newer client adds u8 count after the 12 bytes; the server still reads the target.
        let mut counted = shot([1.5, -2.0, 3.25]);
        counted.push(3);
        assert_eq!(read_shot(&counted), Some([1.5, -2.0, 3.25]));
    }

    #[test]
    fn a_move_may_carry_an_epoch_and_still_decodes() {
        let p = pose(1.0);
        let b = Msg::move_with_epoch(4, 9, 77, &p, 513);
        assert_eq!(Msg::decode(&b), Some(Msg::Move { net: 4, seq: 9, t: 77, pose: p }));
        assert_eq!(Msg::move_epoch(&b), Some(513));
        assert_eq!(Msg::move_epoch(&Msg::Move { net: 4, seq: 9, t: 77, pose: p }.encode()), None);
        assert_eq!(blob::read_owner(&blob::owner(5, 6, 7, blob::OWNER_SILENT)), Some((5, 6, 7, blob::OWNER_SILENT)));
        assert_eq!(blob::read_seat_request(&blob::seat_request(5, -1, true)), Some((5, -1, true)));
        assert_eq!(blob::read_seat_request_mode(&blob::seat_request_jack(5, -1)), Some((5, -1, blob::SEAT_REQUEST_JACK)));
        assert_eq!(blob::read_seat_request(&blob::seat_request_jack(5, -1)), Some((5, -1, true)), "an older server: a take");
        assert_eq!(blob::read_seat_request_mode(&blob::seat_request(5, 0, false)), Some((5, 0, blob::SEAT_REQUEST_LEAVE)));
        assert_eq!(blob::read_seat(&blob::seat(5, 2, 9, blob::SEAT_TAKEN)), Some((5, 2, 9, blob::SEAT_TAKEN)));
    }

    #[test]
    fn versions_and_times_wrap() {
        assert!(newer16(1, 0));
        assert!(newer16(0, 65535));
        assert!(!newer16(5, 5));
        assert!(!newer16(4, 5));
        assert_eq!(tdiff(5, u32::MAX), 6);
    }

    #[test]
    fn the_receiver_orders_and_drops_repeats() {
        let mut r = RelRecv::default();
        let it = |n: u16| Item::Gone { net: n };
        assert!(r.on_rel(2, it(2)).is_empty());
        assert_eq!(r.ack(), Msg::Ack { upto: 0, mask: 1 });
        assert_eq!(r.on_rel(1, it(1)), vec![it(1), it(2)]);
        assert!(r.on_rel(1, it(1)).is_empty());
        assert_eq!(r.ack(), Msg::Ack { upto: 2, mask: 0 });
    }

    #[test]
    fn the_resend_wait_follows_the_round_trip() {
        let mut s = RelSend::default();
        assert_eq!(s.resend_after(), 200, "no round trip measured yet");
        for k in 0..20u64 {
            s.push(Item::Gone { net: 1 });
            assert_eq!(s.due(k * 100, 8).len(), 1);
            s.on_ack_at((k + 1) as u32, 0, k * 100 + 40); // 40 ms round trip
        }
        assert_eq!(s.resend_after(), 110);
        s.push(Item::Gone { net: 1 });
        assert_eq!(s.due(5000, 8).len(), 1);
        assert!(s.due(5100, 8).is_empty(), "not yet");
        assert_eq!(s.due(5110, 8).len(), 1, "sent again after 110 ms, not 200");
        let mut old = RelSend { adaptive: false, ..RelSend::default() };
        old.srtt = Some(40.0);
        assert_eq!(old.resend_after(), 200, "adaptive off: the fixed wait");
        let mut slow = RelSend::default();
        slow.srtt = Some(500.0);
        assert_eq!(slow.resend_after(), 200, "never above resend_ms");
    }

    #[test]
    fn the_sender_resends_until_acked() {
        let mut s = RelSend::default();
        s.push(Item::Gone { net: 1 });
        s.push(Item::Gone { net: 2 });
        assert_eq!(s.due(0, 64).len(), 2);
        assert_eq!(s.due(100, 64).len(), 0);
        s.on_ack(0, 1); // the 2nd arrived
        let again = s.due(250, 64);
        assert_eq!(again, vec![Msg::Rel { seq: 1, item: Item::Gone { net: 1 } }]);
        s.on_ack(2, 0);
        assert_eq!(s.unacked(), 0);
    }

    fn node(net: u16, n: u8, version: u16) -> Item {
        Item::Node { net, node: n, version, data: vec![version as u8; 4] }
    }

    #[test]
    fn a_waiting_node_is_replaced_by_a_newer_version_in_its_place() {
        let mut s = RelSend::default();
        assert_eq!(s.push(node(1, 3, 1)), 1);
        assert_eq!(s.push(Item::Event { net: 1, t: 5, event: 1, data: vec![] }), 2);
        assert_eq!(s.push(node(2, 3, 1)), 3);
        assert_eq!(s.push(node(1, 3, 2)), 1, "same entity and node: the waiting one is replaced");
        assert_eq!(s.push(node(1, 4, 1)), 4, "another node is another item");
        assert_eq!(s.push(node(1, 3, 2)), 5, "not newer than the one waiting: queued as it was");
        assert_eq!(s.unacked(), 5);
        assert_eq!(s.coalesced, 1);
        let due = s.due(0, 64);
        assert_eq!(due.len(), 5);
        assert_eq!(due[0], Msg::Rel { seq: 1, item: node(1, 3, 2) });
    }

    #[test]
    fn a_node_is_not_moved_across_the_entity_it_belongs_to_coming_or_going() {
        let mut s = RelSend::default();
        s.push(node(7, 1, 1));
        s.push(Item::Gone { net: 7 });
        s.push(Item::Entity { net: 7, owner: 1, kind: 1, local: 0 });
        assert_eq!(s.push(node(7, 1, 2)), 4, "queued after the new entity, not into the old one's place");
        assert_eq!(s.push(node(7, 1, 3)), 4, "and replaced there");
        assert_eq!(s.unacked(), 4);
    }

    #[test]
    fn a_node_in_flight_keeps_its_number_and_resends_as_the_newest_version() {
        let mut s = RelSend::default();
        s.push(node(1, 3, 5));
        assert_eq!(s.due(0, 64).len(), 1);
        assert_eq!(s.push(node(1, 3, 6)), 2, "5 is on the wire: 6 is a new item, not 5 rewritten");
        s.on_ack_at(0, 0b0, 10); // nothing arrived
        let again = s.due(300, 64);
        assert_eq!(again[0], Msg::Rel { seq: 1, item: node(1, 3, 6) }, "the resend is the newest version");
        assert_eq!(again[1], Msg::Rel { seq: 2, item: node(1, 3, 6) });
        s.on_ack(2, 0);
        assert_eq!(s.unacked(), 0);
    }

    #[test]
    fn newest_wins_over_a_lossy_link_and_every_event_arrives_once_in_order() {
        for loss in [0u64, 20, 50] {
            let (mut tx, mut rx) = (RelSend { rto_mode: true, fast_retransmit: true, ..RelSend::default() }, RelRecv::default());
            let mut rng = 0x9E37_79B9_7F4A_7C15u64 ^ loss;
            let mut lose = move || {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                rng % 100 < loss
            };
            let mut held: HashMap<(u16, u8), u16> = HashMap::new();
            let mut events = Vec::new();
            let mut sent_events = 0u32;
            let mut version = [0u16; 3];
            let mut applied = 0u64;
            let mut now = 0u64;
            let mut flight: Vec<(u64, Msg)> = Vec::new();
            let mut acks: Vec<(u64, Msg)> = Vec::new();
            while now < 20_000 {
                if now < 5_000 && now % 20 == 0 {
                    for k in 0..3 {
                        version[k] += 1;
                        tx.push(node(1, k as u8, version[k]));
                    }
                    if now % 100 == 0 {
                        tx.push(Item::Event { net: 1, t: sent_events, event: 1, data: vec![] });
                        sent_events += 1;
                    }
                }
                for m in tx.due(now, 64) {
                    if !lose() {
                        flight.push((now + 40, m));
                    }
                }
                let (arrived, rest): (Vec<_>, Vec<_>) = flight.drain(..).partition(|(t, _)| *t <= now);
                flight = rest;
                for (_, m) in arrived {
                    if let Msg::Rel { seq, item } = m {
                        for it in rx.on_rel(seq, item) {
                            match it {
                                Item::Node { net, node, version, .. } => {
                                    let h = held.entry((net, node)).or_insert(0);
                                    if *h == 0 || newer16(version, *h) {
                                        *h = version;
                                        applied += 1;
                                    }
                                }
                                Item::Event { t, .. } => events.push(t),
                                _ => {}
                            }
                        }
                    }
                }
                if let Some(a) = rx.take_ack() {
                    if !lose() {
                        acks.push((now + 40, a));
                    }
                }
                let (arrived, rest): (Vec<_>, Vec<_>) = acks.drain(..).partition(|(t, _)| *t <= now);
                acks = rest;
                for (_, a) in arrived {
                    if let Msg::Ack { upto, mask } = a {
                        tx.on_ack_at(upto, mask, now);
                    }
                }
                now += 10;
            }
            assert_eq!(tx.unacked(), 0, "loss {loss}%");
            for k in 0..3u8 {
                assert_eq!(held[&(1, k)], version[k as usize], "loss {loss}%: the newest version is held");
            }
            assert_eq!(events, (0..sent_events).collect::<Vec<_>>(), "loss {loss}%: events once, in order");
            assert!(applied <= 750, "loss {loss}%: {applied} node versions applied of 750 made");
        }
    }

    /// A 100 kB file goes at 50 kB/s behind, and not in front of, what is queued after it; another blob queued while
    /// it is half sent waits for its last piece (the pieces of two kinds must not meet); all of it arrives, on a link
    /// that loses a fifth.
    #[test]
    fn a_bulk_blob_is_paced_and_does_not_hold_back_nodes_or_mix_with_another_blob() {
        use crate::blob::{self, Asm};
        let file: Vec<u8> = (0..100_000u32).map(|i| (i * 7) as u8).collect();
        let small: Vec<u8> = (0..900u32).map(|i| (i * 3) as u8).collect();
        let (mut tx, mut rx) = (RelSend { bulk_bps: 50_000, bulk_window: 64, rto_mode: true, fast_retransmit: true, ..RelSend::default() }, RelRecv::default());
        let mut asm = Asm::default();
        let mut rng = 0x1234_5678_9ABC_DEF1u64;
        let mut lose = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng % 100 < 20
        };
        let mut link: Vec<(u64, Msg)> = Vec::new();
        let mut acks: Vec<(u64, Msg)> = Vec::new();
        let mut blobs: Vec<(u64, u8, Vec<u8>)> = Vec::new();
        let mut node_at: Vec<(u16, u64)> = Vec::new();
        let mut now = 0u64;
        tx.push_bulk(blob::split(blob::KIND_FILE, &file));
        assert!(tx.bulk_waiting() > 490);
        let mut v = 0u16;
        while now < 30_000 && (tx.pending() > 0 || blobs.len() < 2 || now < 3_200) {
            if now % 100 == 0 && now < 3_000 {
                v += 1;
                tx.push(Item::Entity { net: v, owner: 1, kind: 1, local: 0 });
                tx.push(node(v, 1, 1));
            }
            if now == 1000 {
                for it in blob::split(blob::KIND_START, &small) {
                    tx.push(it);
                }
            }
            for m in tx.due(now, 64) {
                if !lose() {
                    link.push((now + 30, m));
                }
            }
            let (arrived, rest): (Vec<_>, Vec<_>) = link.drain(..).partition(|(t, _)| *t <= now);
            link = rest;
            for (_, m) in arrived {
                if let Msg::Rel { seq, item } = m {
                    for it in rx.on_rel(seq, item) {
                        match it {
                            Item::Blob { kind, more, data } => {
                                if let Some((k, body)) = asm.push(kind, more, &data) {
                                    blobs.push((now, k, body));
                                }
                            }
                            Item::Node { net, .. } => node_at.push((net, now)),
                            _ => {}
                        }
                    }
                }
            }
            if let Some(a) = rx.take_ack() {
                if !lose() {
                    acks.push((now + 30, a));
                }
            }
            let (arrived, rest): (Vec<_>, Vec<_>) = acks.drain(..).partition(|(t, _)| *t <= now);
            acks = rest;
            for (_, a) in arrived {
                if let Msg::Ack { upto, mask } = a {
                    tx.on_ack_at(upto, mask, now);
                }
            }
            now += 5;
        }
        assert_eq!(tx.pending(), 0);
        assert_eq!(blobs.len(), 2, "both blobs arrived");
        assert_eq!((blobs[0].1, &blobs[0].2), (blob::KIND_FILE, &file), "the file first, whole");
        assert_eq!((blobs[1].1, &blobs[1].2), (blob::KIND_START, &small), "the one queued mid-way after it, whole");
        // 100 kB at 50 kB/s: 2 s and more, but not several times that.
        assert!(blobs[0].0 >= 1900 && blobs[0].0 < 6000, "the file took {} ms", blobs[0].0);
        // The 30 nodes queued during it were delivered while it was still going, not after.
        assert_eq!(node_at.len(), 30);
        assert!(node_at.iter().filter(|(_, t)| *t < blobs[0].0).count() >= 18, "{:?}", node_at);
        // And promptly: a node made at k * 100 ms came within a second (loss and the resends of a fifth of it).
        for (net, t) in &node_at {
            assert!(*t < (*net as u64 - 1) * 100 + 1500, "node {net} came at {t}");
        }
    }

    #[test]
    fn with_no_pace_set_a_bulk_blob_is_queued_like_any_other() {
        let mut s = RelSend::default();
        s.push_bulk(crate::blob::split(crate::blob::KIND_FILE, &[7u8; 1000]));
        assert_eq!(s.bulk_waiting(), 0);
        assert_eq!(s.unacked(), 5);
    }

    #[test]
    fn the_clock_uses_the_quickest_answer() {
        let mut c = ClockSync::default();
        c.on_pong(1000, 50_000, 1100); // rtt 100
        c.on_pong(2000, 51_005, 2010); // rtt 10: server is 49_000 ahead
        assert_eq!(c.rtt_ms, Some(10));
        assert_eq!(c.offset, Some(49_000));
        assert_eq!(c.server_now(3000), Some(52_000));
    }

    /// The animation sync's data, byte for byte as client/anim.h writes it (anim_test checks the same bytes).
    #[test]
    fn motion_controls_and_melee_data() {
        let m = motion(MOTION_SPRINT, MB_DUCK | MB_ENTERING, 0x1234, -1);
        assert_eq!(m, vec![3, 3, 0x34, 0x12, 0xFF]);
        assert_eq!(read_motion(&m), Some((MOTION_SPRINT, 3, 0x1234, -1)));
        assert_eq!(read_motion(&[MOTION_JUMP, 0]), Some((MOTION_JUMP, 0, 0, 0)));
        assert_eq!(read_motion(&[1]), None);
        assert_eq!(read_motion_time(&m), None);
        let mt = motion_at(MOTION_SPRINT, MB_DUCK | MB_ENTERING, 0x1234, -1, 0xDEAD_BEEF);
        assert_eq!(mt, vec![3, 3, 0x34, 0x12, 0xFF, 0xEF, 0xBE, 0xAD, 0xDE]);
        assert_eq!(read_motion(&mt), Some((MOTION_SPRINT, 3, 0x1234, -1)));
        assert_eq!(read_motion_time(&mt), Some(0xDEAD_BEEF));
        let c = controls(-1.0, 0.5, 1.0, 0.0);
        assert_eq!(c, vec![0x81, 128, 255, 0]);
        let r = read_controls(&c).unwrap();
        assert!((r[0] + 1.0).abs() < 0.01 && (r[1] - 0.5).abs() < 0.01 && r[2] == 1.0 && r[3] == 0.0);
        assert_eq!(controls(3.0, 2.0, -1.0, 0.0)[0], 127);
        let e = melee(1, 3, 0xA271_9263, [1.5, 0.0, -2.0], 0);
        assert_eq!(e.len(), 23);
        assert_eq!(e.len(), 23, "no move: the old 23 bytes");
        assert_eq!(read_melee(&e), Some((1, 3, 0xA271_9263, [1.5, 0.0, -2.0], 0)));
        let e = melee(1, 3, 0xA271_9263, [1.5, 0.0, -2.0], 0x6762_E804);
        assert_eq!(e.len(), 27);
        assert_eq!(read_melee(&e), Some((1, 3, 0xA271_9263, [1.5, 0.0, -2.0], 0x6762_E804)));
        assert_eq!(read_melee(&e[..23]), Some((1, 3, 0xA271_9263, [1.5, 0.0, -2.0], 0)));
        assert_eq!(read_melee(&[0, 0, 0]), Some((0, 0, 0, [0.0; 3], 0)));
        assert_eq!(read_melee(&[1]), None);
    }

    #[test]
    fn n1_rel_batch_and_piggyback_ack_round_trip() {
        let mut s = RelSend::default();
        for i in 1..=12u16 {
            s.push(Item::Node { net: i, node: NODE_OUTFIT, version: 1, data: vec![0xAB; 180] });
        }
        let batches = s.due_batches(100, 32, SNAPSHOT_MAX_BYTES, 7, 0b101);
        assert!(batches.len() >= 2 && batches.len() <= 4, "packed into {} batches", batches.len());
        let mut total = 0;
        for m in &batches {
            let b = m.encode();
            assert!(b.len() <= SNAPSHOT_MAX_BYTES, "{} bytes", b.len());
            assert_eq!(Msg::decode(&b), Some(m.clone()));
            if let Msg::RelBatch { ack_upto, ack_mask, items } = m {
                assert_eq!((*ack_upto, *ack_mask), (7, 0b101));
                total += items.len();
            }
        }
        assert_eq!(total, 12);
        // SNAPSHOT with piggybacked ACK tail (with and without spin tail).
        let snap_plain = Msg::snapshot_with_ack(5, &[Moved { net: 1, t: 10, pose: pose(1.0) }], Some((11, 0b11)));
        assert_eq!(Msg::snapshot_ack(&snap_plain), Some((11, 0b11)));
        assert!(matches!(Msg::decode(&snap_plain), Some(Msg::Snapshot { tick: 5, .. })));
        let spun = Pose { spin: Some([0.1, 0.2, 0.3]), ..pose(2.0) };
        let snap_spin = Msg::snapshot_with_ack(6, &[Moved { net: 2, t: 20, pose: spun }], Some((42, 0xF)));
        assert_eq!(Msg::snapshot_ack(&snap_spin), Some((42, 0xF)));
        assert!(matches!(Msg::decode(&snap_spin), Some(Msg::Snapshot { tick: 6, .. })));
    }

    #[test]
    fn n2_rto_and_fast_retransmit_on_ack_gap() {
        let mut s = RelSend { rto_mode: true, fast_retransmit: true, ..RelSend::default() };
        s.push(Item::Gone { net: 1 });
        s.push(Item::Gone { net: 2 });
        assert_eq!(s.due(100, 16).len(), 2);
        // Seq 2 arrives at t=140 while seq 1 is missing (hole in mask).
        s.on_ack_at(0, 1, 140);
        // Fast retransmit triggers immediately (40 ms since initial send >= fast_cool 25 ms), well before RTO.
        let fast = s.due(140, 16);
        assert_eq!(fast, vec![Msg::Rel { seq: 1, item: Item::Gone { net: 1 } }]);
        assert_eq!(s.fast_resents, 1);
        // Cooldown prevents spamming another fast retransmit right away.
        assert!(s.due(150, 16).is_empty());
        // Measure RTT with variance: RTO follows SRTT + 4*RTTVAR.
        for k in 0..10u64 {
            let seq = s.push(Item::Gone { net: 3 });
            let t0 = 500 + k * 200;
            assert!(!s.due(t0, 16).is_empty());
            let rtt = if k % 2 == 0 { 40 } else { 80 };
            s.on_ack_at(seq, 0, t0 + rtt);
        }
        let rto = s.resend_after();
        assert!((80..=250).contains(&rto), "rto={rto}");
    }

    /// An absolute quantized position is exact to 2 mm out to 8,388 m and clamped beyond (docs/PROTOCOL.md).
    #[test]
    fn quantized_positions_are_exact_to_the_edge_of_their_range_and_clamped_past_it() {
        let at = |x: f32, y: f32| Moved { net: 1, t: 1, pose: Pose { pos: [x, y, 20.0], ..Pose::default() } };
        for (x, y, ex, ey) in [(-2160.0, -5700.0, -2160.0, -5700.0), (8388.0, -8388.0, 8388.0, -8388.0), (9000.0, -12_000.0, 8388.607, -8388.607)] {
            let chunks = Msg::encode_snapshot_quant(1, &[at(x, y)], None, SNAPSHOT_MAX_BYTES);
            let (_, _, dec) = Msg::decode_snapshot_quant(&chunks[0], |_, _| None).unwrap();
            assert!((dec[0].pose.pos[0] - ex).abs() <= 0.002 && (dec[0].pose.pos[1] - ey).abs() <= 0.002, "{x},{y} -> {:?}", dec[0].pose.pos);
        }
    }

    #[test]
    fn n12_session_token_wrap_round_trip() {
        let raw = Msg::Ping { t: 999 }.encode();
        let wrapped = Msg::wrap_token(0xDEAD_BEEF, &raw);
        assert_eq!(wrapped.len(), raw.len() + 5);
        assert_eq!(Msg::unwrap_token(&wrapped), Some((0xDEAD_BEEF, raw)));
        assert_eq!(Msg::unwrap_token(b"VM\x04"), None);
    }

    /// Headings and tilts as games and bots send them, in radians: whatever comes out faces and leans the same way.
    #[test]
    fn quantized_headings_and_tilts_keep_their_direction() {
        use std::f32::consts::{PI, TAU};
        let round = |pose: Pose| {
            let chunks = Msg::encode_snapshot_quant(1, &[Moved { net: 1, t: 1, pose }], None, SNAPSHOT_MAX_BYTES);
            Msg::decode_snapshot_quant(&chunks[0], |_, _| None).unwrap().2[0].pose
        };
        for i in -314..=628 {
            let heading = i as f32 / 100.0;
            let off = (round(Pose { heading, ..Pose::default() }).heading - heading).rem_euclid(TAU);
            assert!(off.min(TAU - off) < 0.004, "heading {heading} comes out {off} rad off");
        }
        for i in -100..=100 {
            let v = i as f32 * PI / 200.0;
            for rot in [[v, 0.0], [0.0, v], [v, -v], [v / 40.0, v / 60.0]] {
                let got = round(Pose { rot, ..Pose::default() }).rot;
                assert!((got[0] - rot[0]).abs() <= 0.0051 && (got[1] - rot[1]).abs() <= 0.0051, "tilt {rot:?} comes out {got:?}");
            }
        }
    }

    #[test]
    fn n3_quantized_snapshot_round_trip() {
        let p0 = Pose { pos: [1234.567, -4321.123, 18.25], heading: 123.45, vel: [12.34, -5.67, 0.25], flags: 5, rot: [0.0, 0.0], spin: None };
        let m0 = Moved { net: 7, t: 1000, pose: p0 };
        // N3: full quantized pose (~25 bytes entry = 18-byte pose + 7-byte header, vs 43 bytes full).
        let chunks = Msg::encode_snapshot_quant(1, &[m0], Some((9, 0b10)), SNAPSHOT_MAX_BYTES);
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].len() < 45, "quantized snapshot should be compact, got {}", chunks[0].len());
        let (tick, ack, dec) = Msg::decode_snapshot_quant(&chunks[0], |_, _| None).unwrap();
        assert_eq!(tick, 1);
        assert_eq!(ack, Some((9, 0b10)));
        assert_eq!(dec.len(), 1);
        for k in 0..3 {
            assert!((dec[0].pose.pos[k] - p0.pos[k]).abs() <= 0.002);
            assert!((dec[0].pose.vel[k] - p0.vel[k]).abs() <= 0.02);
        }
        assert!((dec[0].pose.heading - p0.heading).abs() <= 0.02);
        assert_eq!(dec[0].pose.flags, p0.flags);
    }

    #[test]
    fn vehstate_reads_what_the_game_said_of_a_vehicle() {
        let mut d = vec![0b100, 0, 0b10, 0, 200, 25, 0b0100_1010, 0, 0, 0, 0];
        let v = read_vehstate(&d).unwrap();
        assert_eq!((v.doors_open, v.tyres_burst, v.body, v.engine), (0b100, 0b10, 200, 25));
        assert_eq!((v.lights, v.siren, v.locked), (Some((true, false)), true, None));
        assert_eq!(read_vehstate(&d[..10]), None);
        d.extend_from_slice(&[1 << 6, 0, 0]);
        assert_eq!(read_vehstate(&d).unwrap().locked, Some(false));
        d[11] |= 1 << 4;
        assert_eq!(read_vehstate(&d).unwrap().locked, Some(true));
        d.truncate(11);
        d.push(1 << 4);
        assert_eq!(read_vehstate(&d).unwrap().locked, Some(true));
        let mut painted = vec![0, 0, 0, 0, 255, 250, 1 << 7];
        painted.extend_from_slice(&[0xFF; 12]);
        assert_eq!(read_vehstate(&painted), Some(VehState::UNSAID));
        painted.push(1 << 4);
        assert_eq!(read_vehstate(&painted).unwrap().locked, Some(true));
    }

    #[test]
    fn projectile_with_model_and_fall_is_read() {
        // C9, C10: a newer client adds u64 model and f32 fall after the 28 bytes; the server still reads it.
        let mut d = projectile(0x1234_5678, [1.0, 2.0, 3.0], [4.0, 5.0, 6.0]);
        assert_eq!(d.len(), 28);
        d.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        d.extend_from_slice(&(-9.8f32).to_le_bytes());
        assert_eq!(read_projectile(&d), Some((0x1234_5678, [1.0, 2.0, 3.0], [4.0, 5.0, 6.0])));
        assert_eq!(read_projectile(&d[..27]), None);
    }
}
