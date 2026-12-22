//! Blobs: messages larger than one item (script events, resource files), cut into BLOB items
//! of at most `MAX_DATA` bytes. The reliable lane hands items over in order, so a receiver just
//! appends pieces until one says there are no more.
//!
//! A client that has not sent a blob is never sent one: an older vimp.asi does not know the item,
//! and an item it cannot read would hold its lane. A client that runs scripts says so with HELLO_SCRIPTS.

use crate::{Item, MAX_DATA};

/// Client to server, first thing: "I run scripts" (body: nothing).
pub const KIND_HELLO_SCRIPTS: u8 = 1;
/// A script event, both ways: string name, then the arguments (msgpack, as FiveM packs them).
pub const KIND_EVENT: u8 = 2;
/// Built-in chat request carried by KIND_EVENT, not delivered as a script event. Advertised by vimpChat.
pub const CHAT_FALLBACK_REQUEST: &str = "__vimp_internal:chatFallback";
/// Server to client: a file of a resource. string resource, string path, then the bytes.
pub const KIND_FILE: u8 = 3;
/// Server to client: start a resource whose files were sent: string resource, then its client scripts
/// in the order they run (strings). KIND_STOP: the resource's name, the whole body (UTF-8, no
/// length; see `stop`). A START of a resource the client already runs replaces it.
pub const KIND_START: u8 = 4;
pub const KIND_STOP: u8 = 5;
/// Both ways: a state bag key. string bag ("player:3", "global", "entity:12"), string key, msgpack
/// value (nil: removed). A client may only set keys of its own player bag.
pub const KIND_STATE: u8 = 6;
/// Server to client: a replicated convar. string name, string value.
pub const KIND_CONVAR: u8 = 7;
/// Text chat. Client to server: the line (UTF-8). Server to client: u16 sender's player id (0: the
/// server itself), string name, string line (see `chat`).
pub const KIND_CHAT: u8 = 8;
/// Client to server, after WELCOME: "I show chat" (body: nothing). Only such clients are sent KIND_CHAT.
pub const KIND_HELLO_CHAT: u8 = 9;
/// Both ways, after WELCOME (body: nothing). Client: "I take vehicles the server hands me, and ask for seats".
/// Server, in answer: "I hand vehicles over and check seats". Only such clients are sent the three below,
/// and a client sends KIND_SEAT_REQUEST only to a server that answered (an older one ignores both).
pub const KIND_HELLO_VEHICLES: u8 = 10;
/// Server to client: who drives (simulates and reports) a vehicle now: `owner` (see `owner`).
pub const KIND_OWNER: u8 = 11;
/// Client to server: take (or leave) a seat of a vehicle (see `seat_request`).
pub const KIND_SEAT_REQUEST: u8 = 12;
/// Server to client: who sits in a seat now, or why a request of ours was refused (see `seat`).
pub const KIND_SEAT: u8 = 13;
/// Both ways, after WELCOME (body: nothing). Client: "I put latent events back together". Server, in
/// answer: the same. Only such a peer is sent KIND_LATENT; any other gets the event as KIND_EVENT at once.
pub const KIND_HELLO_LATENT: u8 = 14;
/// Both ways: a piece of a latent event (`latent`).
pub const KIND_LATENT: u8 = 15;
/// Both ways, after WELCOME. Client (body: nothing): "I report hits on the others' copies and take hurts".
/// Server, in answer: one byte, its PvP rule (`PVP_*`). Only such clients are sent KIND_HURT, and only their
/// hits are taken; a client sends KIND_HIT only to a server that answered (an older one ignores all three).
pub const KIND_HELLO_COMBAT: u8 = 16;
/// Client to server: our shot or blow took health from another player's copy here (see `hit`).
pub const KIND_HIT: u8 = 17;
/// Server to client: another player's shot or blow took health from us (see `hurt`).
pub const KIND_HURT: u8 = 18;
/// Client to server, every few seconds: what it sent and what it drew of the others since its last report (see
/// `sync_report`). The server compares it with what it relayed and logs the differences (`sync` in the server).
/// An older server ignores it.
pub const KIND_SYNC_REPORT: u8 = 19;
/// Both ways, after WELCOME (body: nothing). Client: "I drop and pick up weapons". Server, in answer: the same,
/// then a KIND_DROPPED for every weapon on the ground (a player who joins late sees them). Only such clients are
/// sent KIND_DROPPED and KIND_PICKED, and only their KIND_DROP and KIND_PICKUP are taken (see `drop`).
pub const KIND_HELLO_DROPS: u8 = 20;
/// Client to server: we dropped a weapon (died, or let it go) (see `drop`).
pub const KIND_DROP: u8 = 21;
/// Server to client: a weapon is on the ground (see `dropped`).
pub const KIND_DROPPED: u8 = 22;
/// Client to server: we pick up that weapon (see `pickup`). The first to ask gets it.
pub const KIND_PICKUP: u8 = 23;
/// Server to client: that weapon is gone from the ground, taken by a player (0: it lay too long, or the server
/// took it) (see `picked`). The taker's game gives the weapon to its own player.
pub const KIND_PICKED: u8 = 24;
/// Both ways (empty). Client to server: we can send our log (vimp.ini log_upload=1). Server to client, the answer
/// of a server that keeps its players' logs (vimp_client_logs on): send it, from its first line, as KIND_LOG.
pub const KIND_HELLO_LOGS: u8 = 25;
/// Client to server, after the server's KIND_HELLO_LOGS: the next whole lines of the client's log (UTF-8, `\n` after
/// each), at most LOG_CHUNK bytes, in order. The server appends them to that player's file.
pub const KIND_LOG: u8 = 26;
/// The most a KIND_LOG carries: small, so that a lost piece holds back little of the reliable channel behind it.
pub const LOG_CHUNK: usize = 1024;
/// Both ways. Client to server (empty): we share the game's own people near us as ENTITY_PED entities (CLAIM, MOVE,
/// APPEARANCE, HEALTH) and show the others'. Server to client, the answer of a server with vimp_npc_sync on: u8 the
/// most people one player may share at once. Without it the client keeps its people to itself, as before.
pub const KIND_HELLO_NPCS: u8 = 27;
/// HELLO_NPCS answer flag (its second byte):
/// bit 0: hits on shared people go to their owner (vimp_npc_damage on).
/// bit 1: server hands over NPCs when owner leaves or releases them (S10; always set by newer servers).
pub const NPCS_DAMAGE: u8 = 1;
pub const NPCS_HANDOVER: u8 = 1 << 1;
/// Client to server: our shot, blow or car took that much health from the copy of a shared person here. Body as
/// KIND_HIT, with the person's entity in place of a player.
pub const KIND_NPC_HIT: u8 = 28;
/// Server to the person's owner: u16 the person's entity, u16 the player who did it, u16 damage, u64 weapon.
pub const KIND_NPC_HURT: u8 = 29;

pub fn npc_hurt(npc: u16, attacker: u16, damage: u16, weapon: u64) -> Vec<u8> {
    let mut v = npc.to_le_bytes().to_vec();
    v.extend_from_slice(&hit(attacker, damage, weapon));
    v
}

pub fn read_npc_hurt(b: &[u8]) -> Option<(u16, u16, u16, u64)> {
    let (attacker, damage, weapon) = read_hit(b.get(2..)?)?;
    Some((u16::from_le_bytes(b.get(0..2)?.try_into().ok()?), attacker, damage, weapon))
}

/// Client to server (empty): we list every player in the server, near or not (the in-game player list knew only the
/// players in range before, 2026-12-12). The server answers with KIND_PLAYERS at once and again whenever someone
/// joins or leaves. An older server ignores it, and the client lists the players in range, as before.
pub const KIND_HELLO_PLAYERS: u8 = 30;
/// Server to client, after its KIND_HELLO_PLAYERS: everyone in the server now (see `players`).
pub const KIND_PLAYERS: u8 = 31;

/// Client to server, before KIND_HELLO_SCRIPTS (body: nothing): "I keep resource files on disk by their SHA-256". Such
/// a client is sent a KIND_FILE_REF in place of each KIND_FILE, and asks with KIND_FILE_WANT for the files it does not
/// have. An older server ignores it and sends the files whole, as before.
pub const KIND_HELLO_CACHE: u8 = 32;
/// Server to client: a file of a resource, by its hash (see `file_ref`). The client takes it from its cache or asks
/// for it; it starts the resource once every file of it is there.
pub const KIND_FILE_REF: u8 = 33;
/// Client to server: send me this file whole, as a KIND_FILE (see `file_want`).
pub const KIND_FILE_WANT: u8 = 34;
/// Server to client, before its first KIND_FILE_REF: the 32-byte key the cached files are sealed with (`seal`). The
/// hashes of KIND_FILE_REF are then those of the sealed files; a file sent whole is sealed by the client to be kept.
pub const KIND_FILE_KEY: u8 = 35;
/// Client to server, to a server whose KIND_HELLO_VEHICLES answer has VEHICLES_PARK: "I leave this vehicle of mine
/// behind" (see `park`). The server hands it to the nearest player who can take it, else keeps it (owner 0) where it
/// stands, so it stays in everyone's game; an older client sends GONE and it went from the others' games.
pub const KIND_PARK: u8 = 38;
/// Client to server, after WELCOME: "I take the server's clock and weather" (body: nothing). A server with
/// vimp_world on answers with a KIND_WORLD at once and again every WORLD_EVERY_MS and on each change.
pub const KIND_HELLO_WORLD: u8 = 39;
/// Server to client: the world's clock and weather (see `world`).
pub const KIND_WORLD: u8 = 40;
/// Both ways, after WELCOME: network transport capabilities (`NET_*` bitmask) and optional session token (u32,
/// server -> client when `NET_TOKEN` is set). Older peers ignore it and stay on single-item REL / plain datagrams.
pub const KIND_HELLO_NET: u8 = 41;

/// `KIND_HELLO_NET` capability bits.
pub const NET_BATCH: u8 = 1 << 0;
pub const NET_QUANT: u8 = 1 << 1;
pub const NET_DELTA: u8 = 1 << 2;
pub const NET_TOKEN: u8 = 1 << 3;
/// Atomic reliable player introduction and initial pose.
pub const NET_PLAYER_BASELINE: u8 = 1 << 4;

/// Encodes a `KIND_HELLO_NET` body: `u8 flags`, plus optional `u32 token` when `token != 0`.
pub fn hello_net(flags: u8, token: u32) -> Vec<u8> {
    let mut v = vec![flags];
    if token != 0 {
        v.extend_from_slice(&token.to_le_bytes());
    }
    v
}

/// Decodes a `KIND_HELLO_NET` body into `(flags, token)`.
pub fn read_hello_net(b: &[u8]) -> Option<(u8, u32)> {
    let flags = *b.first()?;
    let token = b.get(1..5).map_or(0, |t| u32::from_le_bytes([t[0], t[1], t[2], t[3]]));
    Some((flags, token))
}

/// S4: Broken / looted world objects persisted for late joiners.
pub const KIND_HELLO_OBJECTS: u8 = 42;
pub const KIND_OBJ_STATE: u8 = 43;
/// S10: Client -> server: release an owned NPC so the server can hand it over to a nearby player instead of deleting it.
pub const KIND_NPC_RELEASE: u8 = 44;

/// Encodes / decodes `KIND_NPC_RELEASE` (`u16 net`).
pub fn npc_release(net: u16) -> Vec<u8> {
    net.to_le_bytes().to_vec()
}

pub fn read_npc_release(b: &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(0..2)?.try_into().ok()?))
}

/// S13-S16: Shared traffic (driven traffic + ambient parked cars, quotas, handover).
pub const KIND_HELLO_TRAFFIC: u8 = 45;
pub const KIND_TRAFFIC_RELEASE: u8 = 46;

/// `KIND_HELLO_TRAFFIC` flags.
pub const TRAFFIC_HANDOVER: u8 = 1 << 0;
pub const TRAFFIC_PARKED: u8 = 1 << 1;

/// Server -> client `KIND_HELLO_TRAFFIC` body: `u8 max_traffic`, `u8 max_parked`, `u8 flags`.
pub fn hello_traffic(max_traffic: u8, max_parked: u8, flags: u8) -> Vec<u8> {
    vec![max_traffic, max_parked, flags]
}

pub fn read_hello_traffic(b: &[u8]) -> Option<(u8, u8, u8)> {
    if b.len() < 3 {
        return None;
    }
    Some((b[0], b[1], b[2]))
}

/// S17-S21: Police, wanted level, store robberies, registers, safes and alarms.
pub const KIND_HELLO_CRIME: u8 = 47;
pub const KIND_CRIME_EVENT: u8 = 48;

/// Per-server keys (docs/SERVER-KEYS.md), server to game, after WELCOME, to a game whose HELLO ended with a server
/// key: one byte, how this server knows it. 0: a license of its own here (a server new to the game); 1: its
/// license from before, linked to its server key now; 2: its license, by the server key linked before.
pub const KIND_HELLO_KEYS: u8 = 49;
pub const KIND_HELLO_JS: u8 = 50;
pub const KIND_HELLO_CS: u8 = 51;
/// Client to server, after WELCOME (empty): I can show server-wide player map blips. The server answers only when
/// `vimp_global_blips` is on; only then does it send `GLOBAL_BLIPS` datagrams.
pub const KIND_HELLO_GLOBAL_BLIPS: u8 = 52;
/// Client to server, after WELCOME: the revision of the streamed files the game started with (32 bytes, the
/// `revision` of the server's `/vimp/stream.json`), or empty when it started with none. A server streaming files
/// puts out a game with another revision; an older server ignores it.
pub const KIND_HELLO_STREAM: u8 = 55;
/// Client to server, after WELCOME: "I take changed streamed files while I play" (empty). Only then does the server
/// send it KIND_STREAM_CHANGED; a client that never says it gets the new files when it joins again, as before.
pub const KIND_HELLO_STREAM_LIVE: u8 = 56;
/// Server to client (one that said KIND_HELLO_STREAM_LIVE): the streamed files changed while it plays (a resource
/// with a stream/ folder started or stopped). The new revision (32 bytes), or empty when nothing is streamed now.
/// The client downloads the list and the new files, gives the game what it can take now, and says KIND_HELLO_STREAM
/// again with the revision it took; the server logs it and never puts it out for it.
pub const KIND_STREAM_CHANGED: u8 = 57;

/// Client to server, after WELCOME: "I can say which program files my game has loaded". The server answers the same
/// (empty); only then does the client send KIND_INTEGRITY, at once and again whenever the list changes. A server
/// that never answers is sent nothing (docs/PROTOCOL.md, "Game files"). The client's body: nothing (0.3.3), or
/// `u8 caps` (`INTEGRITY_*`), what its report knows; bytes after it are for later versions.
pub const KIND_HELLO_INTEGRITY: u8 = 53;
/// In a client's KIND_HELLO_INTEGRITY: its PLACE_GAME is every folder of the game layer (the layer's folder with
/// all under it, and its cache, where larp and its forks keep the game images they load as DLLs), so what it
/// reports as PLACE_OTHER really comes from elsewhere. A client that does not say so (0.3.3) only knew the folder
/// of the layer's program, and reports the layer's other files as PLACE_OTHER.
pub const INTEGRITY_LAYER: u8 = 1 << 0;

/// What a client's KIND_HELLO_INTEGRITY says its report knows (`INTEGRITY_*`); 0 for an empty one.
pub fn read_hello_integrity(body: &[u8]) -> u8 {
    body.first().copied().unwrap_or(0)
}
/// Client to server, after the server's KIND_HELLO_INTEGRITY: the files of the game process (see `integrity`).
pub const KIND_INTEGRITY: u8 = 54;

/// Where a file of a KIND_INTEGRITY report is.
pub const PLACE_MODS: u8 = 1; // the mods folder (where vimp.asi is), loaded or not
pub const PLACE_GAME: u8 = 2; // loaded, from the game layer's own folders (INTEGRITY_LAYER; 0.3.3: only the folder of its exe)
pub const PLACE_OTHER: u8 = 3; // loaded, from anywhere else but Windows' own folder
/// Flags of a file of a KIND_INTEGRITY report.
pub const FILE_SIGNED: u8 = 1 << 0; // Windows says its Authenticode signature is valid
pub const FILE_UNREAD: u8 = 1 << 1; // it could not be read: the hash is all zeros
pub const FILE_LOADED: u8 = 1 << 2; // it is a module of the game process now
/// The most files a report carries, and the longest name (bytes).
pub const MAX_INTEGRITY_FILES: usize = 512;
pub const MAX_INTEGRITY_NAME: usize = 64;
const INTEGRITY_FORMAT: u8 = 1;

/// One file of a KIND_INTEGRITY report: its name without the folder, lower case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityFile {
    pub place: u8,
    pub flags: u8,
    pub sha256: [u8; 32],
    pub name: String,
}

/// Encodes KIND_INTEGRITY: `u8 format (1)`, `u16 count`, count x (`u8 place`, `u8 flags`, 32 bytes SHA-256,
/// `u8 name length`, name). Files past `MAX_INTEGRITY_FILES` are left out; names are cut to `MAX_INTEGRITY_NAME`.
pub fn integrity(files: &[IntegrityFile]) -> Vec<u8> {
    let files = &files[..files.len().min(MAX_INTEGRITY_FILES)];
    let mut v = Vec::with_capacity(3 + files.len() * 48);
    v.push(INTEGRITY_FORMAT);
    v.extend_from_slice(&(files.len() as u16).to_le_bytes());
    for f in files {
        let mut n = f.name.len().min(MAX_INTEGRITY_NAME);
        while !f.name.is_char_boundary(n) {
            n -= 1;
        }
        v.push(f.place);
        v.push(f.flags);
        v.extend_from_slice(&f.sha256);
        v.push(n as u8);
        v.extend_from_slice(&f.name.as_bytes()[..n]);
    }
    v
}

/// Decodes KIND_INTEGRITY. None: not this format, cut short, too many files, or a name that is not a plain file
/// name (empty, too long, not UTF-8, a path, a control character).
pub fn read_integrity(b: &[u8]) -> Option<Vec<IntegrityFile>> {
    if b.len() < 3 || b[0] != INTEGRITY_FORMAT {
        return None;
    }
    let count = u16::from_le_bytes([b[1], b[2]]) as usize;
    if count > MAX_INTEGRITY_FILES {
        return None;
    }
    let mut at = 3;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let head = b.get(at..at + 35)?;
        let (place, flags) = (head[0], head[1]);
        if !(PLACE_MODS..=PLACE_OTHER).contains(&place) {
            return None;
        }
        let sha256: [u8; 32] = head[2..34].try_into().ok()?;
        let n = head[34] as usize;
        if n == 0 || n > MAX_INTEGRITY_NAME {
            return None;
        }
        let name = std::str::from_utf8(b.get(at + 35..at + 35 + n)?).ok()?;
        if name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':')) {
            return None;
        }
        out.push(IntegrityFile { place, flags, sha256, name: name.to_lowercase() });
        at += 35 + n;
    }
    (at == b.len()).then_some(out)
}

pub const CRIME_ROBBERY_START: u8 = 1;
pub const CRIME_ROBBERY_PROGRESS: u8 = 2;
pub const CRIME_ROBBERY_END: u8 = 3;
pub const CRIME_REGISTER_LOOTED: u8 = 4;
pub const CRIME_SAFE_CRACKED: u8 = 5;
pub const CRIME_ALARM: u8 = 6;

/// Encodes `KIND_CRIME_EVENT`: `u8 kind`, `u32 loc_hash`, `f32 x, y, z`, `u8 state`, `u16 actor_net`.
pub fn crime_event(kind: u8, loc_hash: u32, pos: [f32; 3], state: u8, actor_net: u16) -> Vec<u8> {
    let mut v = Vec::with_capacity(20);
    v.push(kind);
    v.extend_from_slice(&loc_hash.to_le_bytes());
    for c in pos {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v.push(state);
    v.extend_from_slice(&actor_net.to_le_bytes());
    v
}

pub fn read_crime_event(b: &[u8]) -> Option<(u8, u32, [f32; 3], u8, u16)> {
    if b.len() < 20 {
        return None;
    }
    let kind = b[0];
    let loc_hash = u32::from_le_bytes(b[1..5].try_into().ok()?);
    let x = f32::from_le_bytes(b[5..9].try_into().ok()?);
    let y = f32::from_le_bytes(b[9..13].try_into().ok()?);
    let z = f32::from_le_bytes(b[13..17].try_into().ok()?);
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return None;
    }
    let state = b[17];
    let actor = u16::from_le_bytes([b[18], b[19]]);
    Some((kind, loc_hash, [x, y, z], state, actor))
}

/// `OBJ_STATE` state flags.
pub const OBJ_BROKEN: u8 = 1 << 0;
pub const OBJ_LOOTED: u8 = 1 << 1;
pub const OBJ_FRAG: u8 = 1 << 2;

/// `HELLO_OBJECTS` from a client, its optional `u8 flags`: it reports an object as broken only when the game says it
/// is (HAS_OBJECT_BEEN_BROKEN). A client without it (before this) read GET_OBJECT_FRAGMENT_DAMAGE_HEALTH, which is 0
/// for every object that does not break, and reported those as broken: the server ignores its OBJ_STATE.
pub const OBJECTS_TRUE_BROKEN: u8 = 1 << 0;

/// Encodes `KIND_OBJ_STATE`: `u32 model`, `f32 x, y, z`, `u8 state`, `u8 frag_idx`, `u16 flags`.
pub fn obj_state(model: u32, pos: [f32; 3], state: u8, frag_idx: u8, flags: u16) -> Vec<u8> {
    let mut v = Vec::with_capacity(20);
    v.extend_from_slice(&model.to_le_bytes());
    for c in pos {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v.push(state);
    v.push(frag_idx);
    v.extend_from_slice(&flags.to_le_bytes());
    v
}

/// Decodes `KIND_OBJ_STATE` into `(model, pos, state, frag_idx, flags)`.
pub fn read_obj_state(b: &[u8]) -> Option<(u32, [f32; 3], u8, u8, u16)> {
    if b.len() < 20 {
        return None;
    }
    let model = u32::from_le_bytes(b[0..4].try_into().ok()?);
    let x = f32::from_le_bytes(b[4..8].try_into().ok()?);
    let y = f32::from_le_bytes(b[8..12].try_into().ok()?);
    let z = f32::from_le_bytes(b[12..16].try_into().ok()?);
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return None;
    }
    let state = b[16];
    let frag_idx = b[17];
    let flags = u16::from_le_bytes([b[18], b[19]]);
    Some((model, [x, y, z], state, frag_idx, flags))
}

/// The flags byte a server puts in its KIND_HELLO_VEHICLES answer (an older one sends it empty, an older client
/// does not read it). Bit 0: it takes KIND_PARK.
pub const VEHICLES_PARK: u8 = 1;
/// Bit 1 (after 0.3.5-beta.7): it takes KIND_PUSH.
pub const VEHICLES_PUSH: u8 = 2;
/// Bit 2 (after 0.3.6): it takes KIND_PUSH from farther off when the car the player drives closes in on the vehicle
/// (`push_reach`), so a parked car about to be hit is the driver's before the crash.
pub const VEHICLES_RAM: u8 = 4;

/// How far, in metres, a KIND_PUSH is taken from: PUSH_REACH_M, and RAM_REACH_S seconds of the way the pusher's car
/// makes towards the vehicle (`closing`, m/s), at most RAM_REACH_MAX_M.
pub const PUSH_REACH_M: f32 = 12.0;
pub const RAM_REACH_S: f32 = 0.6;
pub const RAM_REACH_MAX_M: f32 = 45.0;
pub fn push_reach(closing: f32) -> f32 {
    let closing = if closing.is_finite() { closing.max(0.0) } else { 0.0 };
    (PUSH_REACH_M + RAM_REACH_S * closing).min(RAM_REACH_MAX_M)
}

/// Client to server (body: nothing): "what do your resources use?" (the F8 console's `resmon`). The server answers with
/// one KIND_RESMON. Only a player the access lists allow `command.resmon` gets the numbers; the others get
/// RESMON_DENIED. An older server ignores it: the console says so after a moment.
pub const KIND_RESMON_ASK: u8 = 36;
/// Server to client: the answer to KIND_RESMON_ASK (see `resmon`).
pub const KIND_RESMON: u8 = 37;

/// What a KIND_RESMON says.
pub const RESMON_OK: u8 = 0;
/// The player may not see it (no `command.resmon`).
pub const RESMON_DENIED: u8 = 1;
/// The server runs no scripts.
pub const RESMON_NO_SCRIPTS: u8 = 2;

pub const KIND_DEVTOOLS_ASK: u8 = 58;
pub const KIND_DEVTOOLS: u8 = 59;
/// Client to server, only to a server whose KIND_HELLO_VEHICLES answer has VEHICLES_PUSH (body: u16 the vehicle's net
/// id): our ped or our car touches this vehicle, no one drives it, and it is someone else's (or the server's). The
/// server hands it to us (OWNER_PUSHED) when it may, so our game moves it and the others see it pushed. An older
/// server never says VEHICLES_PUSH, so it is never sent one.
pub const KIND_PUSH: u8 = 60;

/// Both ways, after WELCOME (body: a 32-byte X25519 public key, session.rs). A caching client says it before
/// KIND_HELLO_CACHE; the server answers at once with its own. Then the server sends KIND_FILE_KEY_SEALED in place of
/// KIND_FILE_KEY and KIND_FILE_SEALED in place of the KIND_FILE it asks for, so neither the key nor a file goes over
/// the network in the clear. An older server ignores it and sends KIND_FILE_KEY as before; an older client never
/// says it and is sent KIND_FILE_KEY.
pub const KIND_HELLO_SEAL: u8 = 61;
/// Server to client, in place of KIND_FILE_KEY to a client whose KIND_HELLO_SEAL it answered: the file key wrapped
/// under the session key (`session::wrap_key`, 48 bytes).
pub const KIND_FILE_KEY_SEALED: u8 = 62;
/// Server to client, in place of KIND_FILE to a client whose KIND_HELLO_SEAL it answered: a file it asked for with
/// KIND_FILE_WANT, sealed under the file key (`seal`). The layout of KIND_FILE (`file`); the bytes are those the
/// KIND_FILE_REF hash is of, so the client keeps them as they are.
pub const KIND_FILE_SEALED: u8 = 63;
/// Empty both ways after WELCOME, before exchanging vehicle NODE_PLATE items.
pub const KIND_HELLO_PLATES: u8 = 64;
/// Empty both ways after HELLO_VEHICLES. The session can exchange model-bound geometry.
pub const KIND_HELLO_DEFORMATION: u8 = 65;
/// Both ways, reliable. Vehicle net, ownership epoch, shape revision and a VDF1 record.
pub const KIND_DEFORMATION: u8 = 66;
/// Empty both ways, after HELLO_VEHICLES (67 is taken by a pending feature). Client: "I tell the owner of a car what
/// I break on my copy of it, and break on mine what others tell me". Server, in answer: "I pass KIND_VEH_HIT on".
/// A client sends KIND_VEH_HIT only to a server that answered, and the server passes one only to an owner that said
/// it; an older client or server never says it, and a window shot on a copy stays broken in the shooter's game only,
/// as before.
pub const KIND_HELLO_VEH_HITS: u8 = 68;
/// Both ways (see `veh_hit`). Client to server: on our copy of someone else's vehicle these windows and tyres broke,
/// and its owner's state did not say they were. The server passes it, as it came, to the vehicle's owner when the
/// sender is in its routing bucket within VEH_HIT_REACH of it, at most VEH_HITS_PER_S a second from one sender.
/// Server to client: break them on your vehicle (its next VEHSTATE takes them to everyone).
pub const KIND_VEH_HIT: u8 = 69;
/// Client to server, after WELCOME: this player's game is not the PC's (`PLATFORM_*`). u8 platform, then a string:
/// the program that speaks for it and its version ("vimp-ps5-bridge 0.3.6"). Such a game cannot report its files
/// (HELLO_INTEGRITY), so the server does not wait for that report; scripts read it as `Player(id).state.platform`. A PC game
/// never says it; an older server ignores it. No answer.
pub const KIND_HELLO_PLATFORM: u8 = 70;
/// A PlayStation 5 with a jailbreak, through `vimp-ps5-bridge` (docs/PS5.md).
pub const PLATFORM_PS5: u8 = 1;

pub fn hello_platform(platform: u8, program: &str) -> Vec<u8> {
    let mut end = program.len().min(64);
    while !program.is_char_boundary(end) {
        end -= 1;
    }
    let mut v = vec![platform];
    put_str(&mut v, &program[..end]);
    v
}

/// HELLO_PLATFORM: (platform, program). None: not one, or platform 0 (the PC's, never sent).
pub fn read_hello_platform(b: &[u8]) -> Option<(u8, String)> {
    let (&platform, mut rest) = b.split_first()?;
    let program = take_str(&mut rest)?;
    (platform != 0 && program.len() <= 64).then(|| (platform, program.to_string()))
}

/// The name scripts get for a platform ("pc" for a game that never said HELLO_PLATFORM).
pub fn platform_name(platform: u8) -> &'static str {
    match platform {
        0 => "pc",
        PLATFORM_PS5 => "ps5",
        _ => "other",
    }
}

/// W13, props a script made for everyone (`CreateObject` with isNetwork true). 70 and 71 are taken by pending features.
/// Client to server, after WELCOME (empty): "I share the props my scripts make for everyone, and show the others'".
/// Server, in answer: `u8` how many props one player may share. Only then does a client send KIND_PROP_SET and
/// KIND_PROP_GONE, and the server sends them only to a client that said this. Without it a prop stays in its own game.
pub const KIND_HELLO_PROPS: u8 = 72;
/// Client to server (`prop_set`): this prop of mine is there, new or moved. Server to client (`prop_shown`): this prop
/// of that player's is near you, or moved.
pub const KIND_PROP_SET: u8 = 73;
/// Client to server (`u16 id`): this prop of mine is no more, or it is held by something. Server to client (`u16 owner`,
/// `u16 id`): take it away (gone, out of your range, or its player left); with the receiver as the owner: refused, it
/// may ask again later.
pub const KIND_PROP_GONE: u8 = 74;

/// The owner made it invisible.
pub const PROP_HIDDEN: u8 = 1 << 0;
/// The owner took its collision off.
pub const PROP_NO_COLLISION: u8 = 1 << 1;

/// In the message only: a `Held` follows (`Prop::held` says it).
const PROP_HELD: u8 = 1 << 2;

/// In HELLO_PROPS (the client's first byte, the server's second): this side knows held props. An older side is never
/// sent one: to it, a prop that is held is gone.
pub const PROPS_KNOWS_HELD: u8 = 1 << 0;

/// What holds a prop (L3): the arguments its script gave to ATTACH_ENTITY_TO_ENTITY, as they were, so the other games
/// attach theirs the same way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Held {
    /// The network id of the player, person or vehicle.
    pub net: u16,
    /// Bone index on it (0: none in particular).
    pub bone: i32,
    pub off: [f32; 3],
    pub rot: [f32; 3],
    /// The four booleans, the first in bit 0.
    pub bits: u8,
    /// The order of the rotation.
    pub order: u8,
}

/// A shared prop: `id` is its owner's own number for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prop {
    pub id: u16,
    pub flags: u8,
    /// The game's 64-bit model key.
    pub model: u64,
    pub pos: [f32; 3],
    /// Radians, as GET_ENTITY_ROTATION gives them (order 2).
    pub rot: [f32; 3],
    /// Something holds it: where it is then goes with that, and `pos` and `rot` are where it was when told.
    pub held: Option<Held>,
}

/// Encodes KIND_PROP_SET from a client: `u16 id`, `u8 flags`, `u64 model`, `f32 x, y, z`, `f32` rotation x, y, z; when
/// held also `u16 net`, `i32 bone`, `f32` offset x, y, z, `f32` rotation x, y, z, `u8` booleans, `u8` order.
pub fn prop_set(p: &Prop) -> Vec<u8> {
    let mut v = Vec::with_capacity(67);
    v.extend_from_slice(&p.id.to_le_bytes());
    v.push(if p.held.is_some() { p.flags | PROP_HELD } else { p.flags & !PROP_HELD });
    v.extend_from_slice(&p.model.to_le_bytes());
    for c in p.pos.iter().chain(&p.rot) {
        v.extend_from_slice(&c.to_le_bytes());
    }
    if let Some(h) = &p.held {
        v.extend_from_slice(&h.net.to_le_bytes());
        v.extend_from_slice(&h.bone.to_le_bytes());
        for c in h.off.iter().chain(&h.rot) {
            v.extend_from_slice(&c.to_le_bytes());
        }
        v.extend([h.bits, h.order]);
    }
    v
}

/// Decodes KIND_PROP_SET from a client. None: cut short, no model, or a number that is none.
pub fn read_prop_set(b: &[u8]) -> Option<Prop> {
    if b.len() < 35 {
        return None;
    }
    let three = |at: usize| [0, 4, 8].map(|i| f32::from_le_bytes(b[at + i..at + i + 4].try_into().unwrap()));
    let held = if b[2] & PROP_HELD == 0 {
        None
    } else if b.len() < 67 {
        return None;
    } else {
        let h = Held {
            net: u16::from_le_bytes([b[35], b[36]]),
            bone: i32::from_le_bytes(b[37..41].try_into().ok()?),
            off: three(41),
            rot: three(53),
            bits: b[65],
            order: b[66],
        };
        if h.net == 0 || !h.off.iter().chain(&h.rot).all(|c| c.is_finite()) {
            return None;
        }
        Some(h)
    };
    let p = Prop {
        id: u16::from_le_bytes([b[0], b[1]]),
        flags: b[2] & !PROP_HELD,
        model: u64::from_le_bytes(b[3..11].try_into().ok()?),
        pos: three(11),
        rot: three(23),
        held,
    };
    (p.model != 0 && p.pos.iter().chain(&p.rot).all(|c| c.is_finite())).then_some(p)
}

/// KIND_PROP_SET from the server: `u16 owner`, then as `prop_set`.
pub fn prop_shown(owner: u16, p: &Prop) -> Vec<u8> {
    let mut v = owner.to_le_bytes().to_vec();
    v.extend(prop_set(p));
    v
}

pub fn read_prop_shown(b: &[u8]) -> Option<(u16, Prop)> {
    Some((u16::from_le_bytes([*b.first()?, *b.get(1)?]), read_prop_set(&b[2..])?))
}

/// KIND_PROP_GONE from a client.
pub fn prop_gone(id: u16) -> Vec<u8> {
    id.to_le_bytes().to_vec()
}

pub fn read_prop_gone(b: &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes([*b.first()?, *b.get(1)?]))
}

/// KIND_PROP_GONE from the server.
pub fn prop_hidden(owner: u16, id: u16) -> Vec<u8> {
    [owner.to_le_bytes(), id.to_le_bytes()].concat()
}

pub fn read_prop_hidden(b: &[u8]) -> Option<(u16, u16)> {
    Some((read_prop_gone(b)?, read_prop_gone(b.get(2..)?)?))
}

/// One resource in a KIND_RESMON.
#[derive(Debug, Clone, PartialEq)]
pub struct ResUsage {
    pub name: String,
    /// Milliseconds of the server's time it took in the last second (its Lua: events, threads, commands).
    pub ms_per_s: f32,
    /// The longest single call into it in that second, in milliseconds.
    pub peak_ms: f32,
    /// What its Lua state holds now, in KiB.
    pub mem_kb: u32,
}

/// KIND_RESMON: u8 status (RESMON_*), u16 count, then per resource: string name, f32 ms_per_s, f32 peak_ms, u32
/// mem_kb (little endian).
pub fn resmon(status: u8, rows: &[ResUsage]) -> Vec<u8> {
    let n = rows.len().min(u16::MAX as usize);
    let mut v = vec![status];
    v.extend_from_slice(&(n as u16).to_le_bytes());
    for r in &rows[..n] {
        put_str(&mut v, &r.name);
        v.extend_from_slice(&r.ms_per_s.to_le_bytes());
        v.extend_from_slice(&r.peak_ms.to_le_bytes());
        v.extend_from_slice(&r.mem_kb.to_le_bytes());
    }
    v
}

pub fn read_resmon(b: &[u8]) -> Option<(u8, Vec<ResUsage>)> {
    let status = *b.first()?;
    let n = u16::from_le_bytes(b.get(1..3)?.try_into().ok()?) as usize;
    let mut rest = &b[3..];
    let mut out = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        let name = take_str(&mut rest)?.to_string();
        let f = |o: usize| -> Option<[u8; 4]> { rest.get(o..o + 4)?.try_into().ok() };
        let (a, p, m) = (f(0)?, f(4)?, f(8)?);
        rest = &rest[12..];
        out.push(ResUsage { name, ms_per_s: f32::from_le_bytes(a), peak_ms: f32::from_le_bytes(p), mem_kb: u32::from_le_bytes(m) });
    }
    if !rest.is_empty() {
        return None;
    }
    Some((status, out))
}

/// KIND_FILE_REF: string resource, string path, the 32 bytes of the file's SHA-256, u32 its size.
pub fn file_ref(resource: &str, path: &str, sha: &[u8; 32], size: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity(4 + resource.len() + path.len() + 36);
    put_str(&mut v, resource);
    put_str(&mut v, path);
    v.extend_from_slice(sha);
    v.extend_from_slice(&size.to_le_bytes());
    v
}

pub fn read_file_ref(mut b: &[u8]) -> Option<(String, String, [u8; 32], u32)> {
    let res = take_str(&mut b)?.to_string();
    let path = take_str(&mut b)?.to_string();
    let sha: [u8; 32] = b.get(0..32)?.try_into().ok()?;
    let size = u32::from_le_bytes(b.get(32..36)?.try_into().ok()?);
    Some((res, path, sha, size))
}

/// KIND_FILE_WANT: string resource, string path, the 32 bytes of the SHA-256 its KIND_FILE_REF gave.
pub fn file_want(resource: &str, path: &str, sha: &[u8; 32]) -> Vec<u8> {
    let mut v = Vec::with_capacity(4 + resource.len() + path.len() + 32);
    put_str(&mut v, resource);
    put_str(&mut v, path);
    v.extend_from_slice(sha);
    v
}

pub fn read_file_want(mut b: &[u8]) -> Option<(String, String, [u8; 32])> {
    let res = take_str(&mut b)?.to_string();
    let path = take_str(&mut b)?.to_string();
    Some((res, path, b.get(0..32)?.try_into().ok()?))
}

/// KIND_PLAYERS: u16 count, then per player u16 id and its name (`put_str`): every player that joined, the receiver
/// too, lowest id first.
pub fn players<'a>(list: impl IntoIterator<Item = (u16, &'a str)>) -> Vec<u8> {
    let list: Vec<(u16, &str)> = list.into_iter().collect();
    let mut v = (list.len().min(u16::MAX as usize) as u16).to_le_bytes().to_vec();
    for (id, name) in list.into_iter().take(u16::MAX as usize) {
        v.extend_from_slice(&id.to_le_bytes());
        put_str(&mut v, name);
    }
    v
}

pub fn read_players(b: &[u8]) -> Option<Vec<(u16, String)>> {
    let n = u16::from_le_bytes(b.get(0..2)?.try_into().ok()?) as usize;
    let mut rest = &b[2..];
    let mut out = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        let id = u16::from_le_bytes(rest.get(0..2)?.try_into().ok()?);
        rest = &rest[2..];
        out.push((id, take_str(&mut rest)?.to_string()));
    }
    Some(out)
}

/// The PvP rule in the KIND_HELLO_COMBAT answer.
pub const PVP_OFF: u8 = 0;
pub const PVP_OPT_IN: u8 = 1;
pub const PVP_ON: u8 = 2;
pub const PVP_TEAMS: u8 = 3;

/// Why a vehicle changed hands (KIND_OWNER).
pub const OWNER_DRIVER: u8 = 1;
/// Its driver got out: the nearest player who can take it.
pub const OWNER_NEAREST: u8 = 2;
/// Its owner left the server.
pub const OWNER_LEFT: u8 = 3;
/// The player it was handed to sent no pose of it within `vimp_server::HANDOVER_MS`.
pub const OWNER_SILENT: u8 = 4;
/// Its owner left it behind (KIND_PARK) and no one near could take it: the server keeps it where it stands.
pub const OWNER_PARKED: u8 = 5;
/// A player stayed near it while its owner was far (or the server held it), owner proximity.
pub const OWNER_AREA: u8 = 6;
/// A player pushed it (KIND_PUSH) while no one drove it: their game moves it now.
pub const OWNER_PUSHED: u8 = 7;

/// KIND_SEAT results: the seat's state (to everyone who sees the vehicle), or a refusal (to the asker).
pub const SEAT_OK: u8 = 0;
pub const SEAT_TAKEN: u8 = 1;
pub const SEAT_TOO_FAR: u8 = 2;
pub const SEAT_NO_VEHICLE: u8 = 3;
/// To the player pulled out of a seat by a jack (`SEAT_REQUEST_JACK`): `player` is who took it. Their game gets
/// their ped out. An older client takes it as a refusal it did not ask for, and does nothing.
pub const SEAT_JACKED: u8 = 4;

/// KIND_SEAT_REQUEST's last byte: leave the seat, take it if free, or take it from the player in it (a jack: the
/// server gives it when its `vimp_jacking` is on). An older server reads any byte but 0 as a take: it refuses a
/// jack with SEAT_TAKEN, as before.
pub const SEAT_REQUEST_LEAVE: u8 = 0;
pub const SEAT_REQUEST_TAKE: u8 = 1;
pub const SEAT_REQUEST_JACK: u8 = 2;

/// The longest chat line, in characters; longer ones are cut.
pub const MAX_CHAT_CHARS: usize = 150;

/// The largest blob a receiver accepts (a resource file, a big event).
pub const MAX_BLOB: usize = 4 << 20;

/// The items that carry `body` as a blob of `kind`. An empty body is one empty item.
pub fn split(kind: u8, body: &[u8]) -> Vec<Item> {
    if body.is_empty() {
        return vec![Item::Blob { kind, more: false, data: vec![] }];
    }
    let n = body.len().div_ceil(MAX_DATA);
    body.chunks(MAX_DATA)
        .enumerate()
        .map(|(i, c)| Item::Blob { kind, more: i + 1 < n, data: c.to_vec() })
        .collect()
}

/// Puts the pieces back together (one per direction and peer).
#[derive(Debug, Default)]
pub struct Asm {
    kind: Option<u8>,
    buf: Vec<u8>,
    /// Too big: the rest of this blob is dropped.
    skip: bool,
}

impl Asm {
    /// A BLOB item's fields; the whole blob once its last piece is in.
    pub fn push(&mut self, kind: u8, more: bool, data: &[u8]) -> Option<(u8, Vec<u8>)> {
        if self.kind != Some(kind) {
            // A new blob (a piece of another kind cannot belong to the one being built).
            self.buf.clear();
            self.skip = false;
            self.kind = Some(kind);
        }
        if !self.skip {
            let limit = match kind {
                KIND_HELLO_DEFORMATION => 0,
                KIND_DEFORMATION => MAX_DEFORMATION,
                _ => MAX_BLOB,
            };
            if self.buf.len() + data.len() > limit {
                self.skip = true;
                self.buf = Vec::new();
            } else {
                self.buf.extend_from_slice(data);
            }
        }
        if more {
            return None;
        }
        self.kind = None;
        let skipped = std::mem::replace(&mut self.skip, false);
        let body = std::mem::take(&mut self.buf);
        (!skipped).then_some((kind, body))
    }
}

/// Strings inside a blob body: u16 length and UTF-8 (names can be longer than a protocol string).
pub fn put_str(out: &mut Vec<u8>, s: &str) {
    let b = &s.as_bytes()[..s.len().min(u16::MAX as usize)];
    out.extend_from_slice(&(b.len() as u16).to_le_bytes());
    out.extend_from_slice(b);
}

/// Reads a string written by `put_str` off the front of `b`.
pub fn take_str<'a>(b: &mut &'a [u8]) -> Option<&'a str> {
    if b.len() < 2 {
        return None;
    }
    let n = u16::from_le_bytes([b[0], b[1]]) as usize;
    if b.len() < 2 + n {
        return None;
    }
    let s = std::str::from_utf8(&b[2..2 + n]).ok()?;
    *b = &b[2 + n..];
    Some(s)
}

/// A script event's body: its name and its packed arguments.
pub fn event(name: &str, args: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(2 + name.len() + args.len());
    put_str(&mut v, name);
    v.extend_from_slice(args);
    v
}

pub fn read_event(mut b: &[u8]) -> Option<(String, Vec<u8>)> {
    let name = take_str(&mut b)?.to_string();
    Some((name, b.to_vec()))
}

/// A resource file's body.
pub fn file(resource: &str, path: &str, bytes: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(4 + resource.len() + path.len() + bytes.len());
    put_str(&mut v, resource);
    put_str(&mut v, path);
    v.extend_from_slice(bytes);
    v
}

pub fn state(bag: &str, key: &str, value: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    put_str(&mut v, bag);
    put_str(&mut v, key);
    v.extend_from_slice(value);
    v
}

pub fn read_state(b: &[u8]) -> Option<(String, String, Vec<u8>)> {
    read_file(b)
}

pub fn convar(name: &str, value: &str) -> Vec<u8> {
    let mut v = Vec::new();
    put_str(&mut v, name);
    put_str(&mut v, value);
    v
}

pub fn read_convar(mut b: &[u8]) -> Option<(String, String)> {
    Some((take_str(&mut b)?.to_string(), take_str(&mut b)?.to_string()))
}

pub fn start(resource: &str, scripts: &[String]) -> Vec<u8> {
    let mut v = Vec::new();
    put_str(&mut v, resource);
    for s in scripts {
        put_str(&mut v, s);
    }
    v
}

/// A STOP's body: the name as is (what clients since the first scripts build read).
pub fn stop(resource: &str) -> Vec<u8> {
    resource.as_bytes().to_vec()
}

pub fn read_stop(b: &[u8]) -> Option<String> {
    std::str::from_utf8(b).ok().map(str::to_string)
}

pub fn read_start(mut b: &[u8]) -> Option<(String, Vec<String>)> {
    let r = take_str(&mut b)?.to_string();
    let mut s = Vec::new();
    while !b.is_empty() {
        s.push(take_str(&mut b)?.to_string());
    }
    Some((r, s))
}

pub fn read_file(mut b: &[u8]) -> Option<(String, String, Vec<u8>)> {
    let r = take_str(&mut b)?.to_string();
    let p = take_str(&mut b)?.to_string();
    Some((r, p, b.to_vec()))
}

/// A chat line as the server hands it out: who said it (0 and "" for the server) and what.
pub fn chat(from: u16, name: &str, line: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(6 + name.len() + line.len());
    v.extend_from_slice(&from.to_le_bytes());
    put_str(&mut v, name);
    put_str(&mut v, line);
    v
}

pub fn read_chat(b: &[u8]) -> Option<(u16, String, String)> {
    if b.len() < 2 {
        return None;
    }
    let from = u16::from_le_bytes([b[0], b[1]]);
    let mut rest = &b[2..];
    Some((from, take_str(&mut rest)?.to_string(), take_str(&mut rest)?.to_string()))
}

/// KIND_OWNER: u16 vehicle net, u16 owner (0: the server keeps it, still), u16 epoch (one more at every
/// hand-over: a MOVE of the vehicle that carries another epoch is dropped), u8 reason (`OWNER_*`).
pub fn owner(net: u16, owner: u16, epoch: u16, reason: u8) -> Vec<u8> {
    let mut v = net.to_le_bytes().to_vec();
    v.extend_from_slice(&owner.to_le_bytes());
    v.extend_from_slice(&epoch.to_le_bytes());
    v.push(reason);
    v
}

pub fn read_owner(b: &[u8]) -> Option<(u16, u16, u16, u8)> {
    let u = |i: usize| -> Option<u16> { Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?)) };
    Some((u(0)?, u(2)?, u(4)?, *b.get(6)?))
}

const MAX_GROUPS: usize = 256;
const MAX_POINTS: usize = 2048;
const MAX_DEFORMATION: usize = 8 + 24 + MAX_GROUPS * 2 + MAX_POINTS * 12;

/// The VDF1 bytes are identical in both directions. The server supplies the current epoch on replay.
pub fn deformation(net: u16, epoch: u16, revision: u32, shape: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(8 + shape.len());
    body.extend_from_slice(&net.to_le_bytes());
    body.extend_from_slice(&epoch.to_le_bytes());
    body.extend_from_slice(&revision.to_le_bytes());
    body.extend_from_slice(shape);
    body
}

/// A checked vehicle geometry report. Group lengths and destinations are verified against the
/// actual model on each receiving client. Zero groups AND zero points explicitly clear a dent.
#[derive(Debug, PartialEq)]
pub struct Deformation<'a> {
    pub net: u16,
    pub epoch: u16,
    pub revision: u32,
    pub model: u64,
    pub shape: &'a [u8],
}

pub fn read_deformation(body: &[u8]) -> Option<Deformation<'_>> {
    if !(32..=MAX_DEFORMATION).contains(&body.len()) || &body[8..12] != b"VDF1" {
        return None;
    }
    let net = u16::from_le_bytes(body[..2].try_into().ok()?);
    let epoch = u16::from_le_bytes(body[2..4].try_into().ok()?);
    let revision = u32::from_le_bytes(body[4..8].try_into().ok()?);
    let build = u32::from_le_bytes(body[12..16].try_into().ok()?);
    let model = u64::from_le_bytes(body[16..24].try_into().ok()?);
    let groups = u32::from_le_bytes(body[24..28].try_into().ok()?) as usize;
    let points = u32::from_le_bytes(body[28..32].try_into().ok()?) as usize;
    if net == 0 || revision == 0 || build != 1794606036 || model == 0
        || groups > MAX_GROUPS || points > MAX_POINTS || (groups == 0) != (points == 0)
        || body.len() != 32 + groups * 2 + points * 12
    {
        return None;
    }
    let (indices, xyz) = body[32..].split_at(groups * 2);
    let mut previous = None;
    for pair in indices.chunks_exact(2) {
        let group = u16::from_le_bytes(pair.try_into().ok()?);
        if group >= 4096 || previous.is_some_and(|last| group <= last) {
            return None;
        }
        previous = Some(group);
    }
    for bytes in xyz.chunks_exact(4) {
        let coordinate = f32::from_le_bytes(bytes.try_into().ok()?);
        if !coordinate.is_finite() || coordinate.abs() > 64.0 {
            return None;
        }
    }
    Some(Deformation { net, epoch, revision, model, shape: &body[8..] })
}

/// KIND_PARK: u16 the vehicle's net id.
pub fn park(net: u16) -> Vec<u8> {
    net.to_le_bytes().to_vec()
}

pub fn read_park(b: &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(0..2)?.try_into().ok()?))
}

/// KIND_PUSH: u16 the vehicle's net id.
pub fn push(net: u16) -> Vec<u8> {
    net.to_le_bytes().to_vec()
}

pub fn read_push(b: &[u8]) -> Option<u16> {
    read_park(b)
}

/// KIND_VEH_HIT: u16 the vehicle's net id, u8 the windows broken (bit = window index 0..7, as VEHSTATE's), u8 the
/// tyres burst (bit = wheel index 0..7). Longer data is read as far as it is known.
pub fn veh_hit(net: u16, windows: u8, tyres: u8) -> Vec<u8> {
    let mut v = net.to_le_bytes().to_vec();
    v.push(windows);
    v.push(tyres);
    v
}

/// None: too short, or nothing broken.
pub fn read_veh_hit(b: &[u8]) -> Option<(u16, u8, u8)> {
    let h: &[u8; 4] = b.get(..4)?.try_into().ok()?;
    let (windows, tyres) = (h[2], h[3]);
    if windows == 0 && tyres == 0 {
        return None;
    }
    Some((u16::from_le_bytes([h[0], h[1]]), windows, tyres))
}

/// KIND_WORLD: u8 hour (0..23), u8 minute, u8 second, u8 flags (bit 0: the clock stands still; bit 1: no clock,
/// each game keeps its own), u16 the real milliseconds a game minute lasts (the game's own: 2000; real time: 60000),
/// u32 the weather (joaat of its id, as SET_WEATHER_TYPE takes it; 0: each game keeps its own), u16 the seconds a
/// change of weather takes (0: at once). Longer data is read as far as it is known; shorter (10 bytes) has no blend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct World {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub frozen: bool,
    pub no_clock: bool,
    pub ms_per_minute: u16,
    pub weather: u32,
    pub blend_s: u16,
}

pub fn world(w: &World) -> Vec<u8> {
    let mut v = vec![w.hour, w.minute, w.second, w.frozen as u8 | (w.no_clock as u8) << 1];
    v.extend_from_slice(&w.ms_per_minute.to_le_bytes());
    v.extend_from_slice(&w.weather.to_le_bytes());
    v.extend_from_slice(&w.blend_s.to_le_bytes());
    v
}

pub fn read_world(b: &[u8]) -> Option<World> {
    if b.len() < 10 || b[0] > 23 || b[1] > 59 || b[2] > 59 {
        return None;
    }
    Some(World {
        hour: b[0],
        minute: b[1],
        second: b[2],
        frozen: b[3] & 1 != 0,
        no_clock: b[3] & 2 != 0,
        ms_per_minute: u16::from_le_bytes([b[4], b[5]]),
        weather: u32::from_le_bytes(b[6..10].try_into().ok()?),
        blend_s: b.get(10..12).map_or(0, |x| u16::from_le_bytes([x[0], x[1]])),
    })
}

/// KIND_SEAT_REQUEST: u16 vehicle net, i8 seat (-1 the driver), u8 1 take / 0 leave.
pub fn seat_request(net: u16, seat: i8, take: bool) -> Vec<u8> {
    let mut v = net.to_le_bytes().to_vec();
    v.push(seat as u8);
    v.push(take as u8);
    v
}

pub fn read_seat_request(b: &[u8]) -> Option<(u16, i8, bool)> {
    Some((u16::from_le_bytes(b.get(0..2)?.try_into().ok()?), *b.get(2)? as i8, *b.get(3)? != 0))
}

/// KIND_SEAT_REQUEST asking to take a seat from the player in it (`SEAT_REQUEST_JACK`).
pub fn seat_request_jack(net: u16, seat: i8) -> Vec<u8> {
    let mut v = net.to_le_bytes().to_vec();
    v.push(seat as u8);
    v.push(SEAT_REQUEST_JACK);
    v
}

/// KIND_SEAT_REQUEST with its last byte as it came (`SEAT_REQUEST_*`; any other byte but 0 is a take).
pub fn read_seat_request_mode(b: &[u8]) -> Option<(u16, i8, u8)> {
    Some((u16::from_le_bytes(b.get(0..2)?.try_into().ok()?), *b.get(2)? as i8, *b.get(3)?))
}

/// KIND_SEAT: u16 vehicle net, i8 seat, u16 player in it (0: free), u8 result (`SEAT_*`; with a refusal the
/// player is whoever holds the seat, 0 if no one).
pub fn seat(net: u16, seat: i8, player: u16, result: u8) -> Vec<u8> {
    let mut v = net.to_le_bytes().to_vec();
    v.push(seat as u8);
    v.extend_from_slice(&player.to_le_bytes());
    v.push(result);
    v
}

pub fn read_seat(b: &[u8]) -> Option<(u16, i8, u16, u8)> {
    Some((
        u16::from_le_bytes(b.get(0..2)?.try_into().ok()?),
        *b.get(2)? as i8,
        u16::from_le_bytes(b.get(3..5)?.try_into().ok()?),
        *b.get(5)?,
    ))
}

/// KIND_HIT: u16 the player hit, u16 damage (the game's health points), u64 the weapon in hand (its item hash as
/// NODE_WEAPON sends it; 0 none).
pub fn hit(target: u16, damage: u16, weapon: u64) -> Vec<u8> {
    let mut v = target.to_le_bytes().to_vec();
    v.extend_from_slice(&damage.to_le_bytes());
    v.extend_from_slice(&weapon.to_le_bytes());
    v
}

pub fn read_hit(b: &[u8]) -> Option<(u16, u16, u64)> {
    Some((
        u16::from_le_bytes(b.get(0..2)?.try_into().ok()?),
        u16::from_le_bytes(b.get(2..4)?.try_into().ok()?),
        u64::from_le_bytes(b.get(4..12)?.try_into().ok()?),
    ))
}

/// KIND_HURT: u16 the player who did it, u16 damage, u64 the weapon (as in KIND_HIT).
pub fn hurt(attacker: u16, damage: u16, weapon: u64) -> Vec<u8> {
    hit(attacker, damage, weapon)
}

pub fn read_hurt(b: &[u8]) -> Option<(u16, u16, u64)> {
    read_hit(b)
}

/// KIND_DROP: u64 the weapon (its item hash, as NODE_WEAPON has it), u16 rounds (0: the game's usual), f32 x, y, z.
pub fn drop(weapon: u64, ammo: u16, pos: [f32; 3]) -> Vec<u8> {
    let mut v = weapon.to_le_bytes().to_vec();
    v.extend_from_slice(&ammo.to_le_bytes());
    for c in pos {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v
}

pub fn read_drop(b: &[u8]) -> Option<(u64, u16, [f32; 3])> {
    let weapon = u64::from_le_bytes(b.get(0..8)?.try_into().ok()?);
    let ammo = u16::from_le_bytes(b.get(8..10)?.try_into().ok()?);
    let mut pos = [0f32; 3];
    for (i, c) in pos.iter_mut().enumerate() {
        *c = f32::from_le_bytes(b.get(10 + 4 * i..14 + 4 * i)?.try_into().ok()?);
    }
    pos.iter().all(|c| c.is_finite()).then_some((weapon, ammo, pos))
}

/// One weapon on the ground, as KIND_DROPPED carries it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dropped {
    /// The server's number for it (never 0, not used again while the server runs).
    pub id: u32,
    /// The player who dropped it.
    pub by: u16,
    pub weapon: u64,
    pub ammo: u16,
    pub pos: [f32; 3],
}

/// KIND_DROPPED: u32 id, u16 the player who dropped it, then the KIND_DROP body.
pub fn dropped(d: &Dropped) -> Vec<u8> {
    let mut v = d.id.to_le_bytes().to_vec();
    v.extend_from_slice(&d.by.to_le_bytes());
    v.extend_from_slice(&drop(d.weapon, d.ammo, d.pos));
    v
}

pub fn read_dropped(b: &[u8]) -> Option<Dropped> {
    let id = u32::from_le_bytes(b.get(0..4)?.try_into().ok()?);
    let by = u16::from_le_bytes(b.get(4..6)?.try_into().ok()?);
    let (weapon, ammo, pos) = read_drop(b.get(6..)?)?;
    Some(Dropped { id, by, weapon, ammo, pos })
}

/// KIND_PICKUP: u32 the id of the weapon on the ground.
pub fn pickup(id: u32) -> Vec<u8> {
    id.to_le_bytes().to_vec()
}

pub fn read_pickup(b: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(0..4)?.try_into().ok()?))
}

/// KIND_PICKED: u32 the id, u16 the player who took it (0: none, it is just gone).
pub fn picked(id: u32, by: u16) -> Vec<u8> {
    let mut v = id.to_le_bytes().to_vec();
    v.extend_from_slice(&by.to_le_bytes());
    v
}

pub fn read_picked(b: &[u8]) -> Option<(u32, u16)> {
    Some((u32::from_le_bytes(b.get(0..4)?.try_into().ok()?), u16::from_le_bytes(b.get(4..6)?.try_into().ok()?)))
}

/// KIND_SYNC_REPORT's flags for one other player's copy.
pub const SYNC_SPAWNED: u8 = 1; // the copy exists here
pub const SYNC_COMPARABLE: u8 = 2; // on foot and read: `held` is what it has in hand
pub const SYNC_WEAPON_FAILED: u8 = 4; // its player's weapon could not be given to it
pub const SYNC_PLAYER_AIMS: u8 = 8; // its player aims, as this client knows it
pub const SYNC_AIM_ON: u8 = 16; // the copy has an aim order
pub const SYNC_GUN_TASK_MISS: u8 = 32; // since the last report the game said the copy's gun task was off
pub const SYNC_REPORT_VERSION: u8 = 1;

/// One other player in a KIND_SYNC_REPORT: counts since the last report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncEntry {
    pub id: u16,
    /// Its SHOOT events that arrived, were drawn, and were not drawn (copy dead, in a vehicle, too late).
    pub got: u16,
    pub shown: u16,
    pub skipped: u16,
    /// The weapon item its copy holds (0: nothing), when `SYNC_COMPARABLE`.
    pub held: u32,
    pub flags: u8,
    /// Aim orders the game did not take.
    pub aim_failed: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncReport {
    /// Our own SHOOT events sent since the last report.
    pub sent: u32,
    pub entries: Vec<SyncEntry>,
}

/// KIND_SYNC_REPORT: u8 version, u32 sent, u16 count, then per player u16 id, u16 got, u16 shown, u16 skipped,
/// u32 held, u8 flags, u8 aim_failed.
pub fn sync_report(r: &SyncReport) -> Vec<u8> {
    let mut v = vec![SYNC_REPORT_VERSION];
    v.extend_from_slice(&r.sent.to_le_bytes());
    v.extend_from_slice(&(r.entries.len() as u16).to_le_bytes());
    for e in &r.entries {
        v.extend_from_slice(&e.id.to_le_bytes());
        v.extend_from_slice(&e.got.to_le_bytes());
        v.extend_from_slice(&e.shown.to_le_bytes());
        v.extend_from_slice(&e.skipped.to_le_bytes());
        v.extend_from_slice(&e.held.to_le_bytes());
        v.push(e.flags);
        v.push(e.aim_failed);
    }
    v
}

pub fn read_sync_report(b: &[u8]) -> Option<SyncReport> {
    if *b.first()? != SYNC_REPORT_VERSION {
        return None;
    }
    let u16_at = |o: usize| Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?));
    let sent = u32::from_le_bytes(b.get(1..5)?.try_into().ok()?);
    let n = u16_at(5)? as usize;
    if b.len() != 7 + n * 14 {
        return None;
    }
    let mut entries = Vec::with_capacity(n);
    for i in 0..n {
        let o = 7 + i * 14;
        entries.push(SyncEntry {
            id: u16_at(o)?,
            got: u16_at(o + 2)?,
            shown: u16_at(o + 4)?,
            skipped: u16_at(o + 6)?,
            held: u32::from_le_bytes(b.get(o + 8..o + 12)?.try_into().ok()?),
            flags: *b.get(o + 12)?,
            aim_failed: *b.get(o + 13)?,
        });
    }
    Some(SyncReport { sent, entries })
}

/// What a player typed, made fit to show: invalid UTF-8 replaced, control characters (new lines,
/// colour codes' escapes) turned into spaces, runs of spaces folded, cut to `MAX_CHAT_CHARS`.
/// None when nothing is left.
pub fn clean_chat(body: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(body);
    let mut out = String::with_capacity(text.len().min(4 * MAX_CHAT_CHARS));
    let mut chars = 0;
    let mut space = false;
    for c in text.chars() {
        let c = if c.is_control() || c.is_whitespace() { ' ' } else { c };
        if c == ' ' {
            space = !out.is_empty();
            continue;
        }
        if space {
            if chars + 1 >= MAX_CHAT_CHARS {
                break;
            }
            out.push(' ');
            chars += 1;
            space = false;
        }
        if chars >= MAX_CHAT_CHARS {
            break;
        }
        out.push(c);
        chars += 1;
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {

    /// The same bytes as client/propshare_test.cpp.
    #[test]
    fn prop_set_bytes() {
        let p = Prop { id: 0x0102, flags: PROP_NO_COLLISION, model: 0x1122_3344_5566_7788, pos: [1.0, 0.0, 0.0], rot: [0.0, 0.0, -2.0], held: None };
        let b = prop_set(&p);
        assert_eq!((b.len(), &b[..4], b[10], &b[13..15], &b[33..]), (35, &[2, 1, 2, 0x88][..], 0x11, &[0x80, 0x3F][..], &[0, 0xC0][..]));
        assert_eq!(read_prop_set(&b), Some(p));
        assert_eq!(read_prop_shown(&prop_shown(5, &p)), Some((5, p)));
        assert_eq!(read_prop_set(&b[..34]), None);
        assert_eq!(read_prop_set(&prop_set(&Prop { model: 0, ..p })), None);
        assert_eq!(read_prop_set(&prop_set(&Prop { pos: [f32::NAN; 3], ..p })), None);
        // Held: the same bytes, the bit, and what holds it.
        let h = Held { net: 0x0304, bone: -2, off: [1.0, 0.0, 0.0], rot: [0.0, 0.0, -2.0], bits: 5, order: 2 };
        let q = Prop { held: Some(h), ..p };
        let hb = prop_set(&q);
        assert_eq!((hb.len(), hb[2], &hb[3..35]), (67, 2 | 4, &b[3..]));
        assert_eq!((&hb[35..41], &hb[43..45], &hb[63..]), (&[4, 3, 0xFE, 0xFF, 0xFF, 0xFF][..], &[0x80, 0x3F][..], &[0, 0xC0, 5, 2][..]));
        assert_eq!(read_prop_set(&hb), Some(q));
        assert_eq!(read_prop_shown(&prop_shown(5, &q)), Some((5, q)));
        assert_eq!(read_prop_set(&hb[..66]), None);
        assert_eq!(read_prop_set(&prop_set(&Prop { held: Some(Held { net: 0, ..h }), ..p })), None);
        assert_eq!(read_prop_gone(&prop_gone(0x0107)), Some(0x0107));
        assert_eq!(read_prop_hidden(&prop_hidden(5, 0x0107)), Some((5, 0x0107)));
        assert_eq!((read_prop_gone(&[1]), read_prop_hidden(&[1, 0, 2])), (None, None));
    }

    #[test]
    fn integrity_round_trip() {
        use super::*;
        let files = vec![
            IntegrityFile { place: PLACE_MODS, flags: FILE_LOADED, sha256: [7; 32], name: "vimp.asi".into() },
            IntegrityFile { place: PLACE_OTHER, flags: FILE_LOADED | FILE_SIGNED, sha256: [9; 32], name: "overlay64.dll".into() },
        ];
        let b = integrity(&files);
        assert_eq!(read_integrity(&b), Some(files.clone()));
        assert_eq!(read_integrity(&b[..b.len() - 1]), None, "cut short");
        let mut more = b.clone();
        more.push(0);
        assert_eq!(read_integrity(&more), None, "bytes after the last file");
        let mut path = files.clone();
        path[0].name = "..\\vimp.asi".into();
        assert_eq!(read_integrity(&integrity(&path)), None, "a path is not a file name");
        let mut place = b.clone();
        place[3] = 9;
        assert_eq!(read_integrity(&place), None, "no such place");
        assert_eq!(read_integrity(&[2, 0, 0]), None, "another format");
        assert_eq!(read_integrity(&integrity(&[])), Some(vec![]));
        assert_eq!(read_hello_integrity(&[]), 0, "0.3.3 says nothing");
        assert_eq!(read_hello_integrity(&[INTEGRITY_LAYER, 0xFF]) & INTEGRITY_LAYER, INTEGRITY_LAYER, "later bytes are not read");
        let upper = vec![IntegrityFile { place: PLACE_MODS, flags: 0, sha256: [0; 32], name: "Trainer.ASI".into() }];
        assert_eq!(read_integrity(&integrity(&upper)).unwrap()[0].name, "trainer.asi");
    }

    #[test]
    fn veh_hit_round_trip() {
        use super::*;
        assert_eq!(read_veh_hit(&veh_hit(0x1234, 0b101, 0b10)), Some((0x1234, 0b101, 0b10)));
        assert_eq!(read_veh_hit(&veh_hit(7, 0, 0)), None, "nothing broken");
        assert_eq!(read_veh_hit(&[7, 0, 1]), None, "cut short");
        let mut more = veh_hit(7, 1, 0);
        more.push(0xFF);
        assert_eq!(read_veh_hit(&more), Some((7, 1, 0)), "later bytes are not read");
        assert!(KIND_HELLO_VEH_HITS > KIND_DEFORMATION && KIND_VEH_HIT > KIND_HELLO_VEH_HITS);
    }

    #[test]
    fn drops_round_trip() {
        let d = Dropped { id: 7, by: 3, weapon: 0x1B06_D571, ammo: 60, pos: [1.5, -2.0, 30.25] };
        assert_eq!(read_dropped(&dropped(&d)), Some(d));
        assert_eq!(read_drop(&drop(5, 0, [0.0; 3])), Some((5, 0, [0.0; 3])));
        assert_eq!(read_drop(&drop(5, 0, [f32::NAN, 0.0, 0.0])), None, "not a place");
        assert_eq!(read_drop(&[0; 10]), None, "too short");
        assert_eq!(read_pickup(&pickup(9)), Some(9));
        assert_eq!(read_picked(&picked(9, 4)), Some((9, 4)));
        assert_eq!(read_picked(&[1, 0, 0]), None);
    }

    #[test]
    fn file_ref_and_want_both_ways() {
        let sha = crate::sha256::sha256(b"print(1)");
        let r = file_ref("rp_core", "client/main.lua", &sha, 8);
        assert_eq!(read_file_ref(&r), Some(("rp_core".into(), "client/main.lua".into(), sha, 8)));
        assert_eq!(read_file_ref(&r[..r.len() - 1]), None);
        let w = file_want("rp_core", "client/main.lua", &sha);
        assert_eq!(read_file_want(&w), Some(("rp_core".into(), "client/main.lua".into(), sha)));
        assert_eq!(read_file_want(&w[..w.len() - 1]), None);
    }

    #[test]
    fn sync_report_round_trip_and_layout() {
        let r = SyncReport {
            sent: 5,
            entries: vec![SyncEntry { id: 11, got: 8, shown: 7, skipped: 1, held: 0x9FCA_D864, flags: SYNC_SPAWNED | SYNC_COMPARABLE, aim_failed: 2 }],
        };
        let b = sync_report(&r);
        // As client/syncreport.h writes it: u8 version, u32 sent, u16 count, then 14 bytes a player.
        assert_eq!(b, vec![1, 5, 0, 0, 0, 1, 0, 11, 0, 8, 0, 7, 0, 1, 0, 0x64, 0xD8, 0xCA, 0x9F, 3, 2]);
        assert_eq!(read_sync_report(&b), Some(r));
        assert_eq!(read_sync_report(&sync_report(&SyncReport::default())), Some(SyncReport::default()));
        assert_eq!(read_sync_report(&b[..b.len() - 1]), None, "cut short");
        let mut other = b.clone();
        other[0] = 2;
        assert_eq!(read_sync_report(&other), None, "another version");
        assert_eq!(read_sync_report(&[]), None);
    }
    use super::*;

    #[test]
    fn hit_and_hurt_round_trip() {
        let b = hit(7, 34, 0x1B06_D571_0000_0001);
        assert_eq!(b.len(), 12);
        assert_eq!(read_hit(&b), Some((7, 34, 0x1B06_D571_0000_0001)));
        assert_eq!(read_hurt(&hurt(3, 250, 0)), Some((3, 250, 0)));
        assert_eq!(read_hit(&b[..11]), None);
    }

    fn feed(a: &mut Asm, items: Vec<Item>) -> Vec<(u8, Vec<u8>)> {
        items
            .into_iter()
            .filter_map(|it| match it {
                Item::Blob { kind, more, data } => a.push(kind, more, &data),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn deformation_round_trips_at_the_bound_and_rejects_malformed_records() {
        let model = 0x9861_6824_B640_027Au64;
        let mut shape = b"VDF1".to_vec();
        shape.extend_from_slice(&1794606036u32.to_le_bytes());
        shape.extend_from_slice(&model.to_le_bytes());
        shape.extend_from_slice(&[0; 8]);
        let clean = deformation(2, 0, 1, &shape);
        assert_eq!(read_deformation(&clean), Some(Deformation { net: 2, epoch: 0, revision: 1, model, shape: &shape }));
        shape[16..20].copy_from_slice(&(MAX_GROUPS as u32).to_le_bytes());
        shape[20..24].copy_from_slice(&(MAX_POINTS as u32).to_le_bytes());
        for id in 0..MAX_GROUPS as u16 {
            shape.extend_from_slice(&id.to_le_bytes());
        }
        shape.extend_from_slice(&(-64.0f32).to_le_bytes().repeat(MAX_POINTS * 3));
        let packet = deformation(3, 5, u32::MAX, &shape);
        let mut asm = Asm::default();
        assert_eq!(packet.len(), MAX_DEFORMATION);
        let out = feed(&mut asm, split(KIND_DEFORMATION, &packet));
        assert_eq!(out.len(), 1);
        assert_eq!(read_deformation(&out[0].1), Some(Deformation { net: 3, epoch: 5, revision: u32::MAX, model, shape: &shape }));
        for n in [0, 7, 31, 32, packet.len() - 1] {
            assert!(read_deformation(&packet[..n]).is_none());
        }
        for (start, end) in [(0, 2), (4, 8), (8, 12), (12, 16), (16, 24), (24, 28), (28, 32), (34, 36)] {
            let mut bad = packet.clone();
            bad[start..end].fill(0);
            assert!(read_deformation(&bad).is_none());
        }
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 64.001, -65.0] {
            let mut bad = packet.clone();
            bad[MAX_DEFORMATION - 4..].copy_from_slice(&value.to_le_bytes());
            assert!(read_deformation(&bad).is_none());
        }
        let mut bad = packet;
        bad[32..34].copy_from_slice(&4096u16.to_le_bytes());
        assert!(read_deformation(&bad).is_none());
        bad.push(0);
        assert!(feed(&mut asm, split(KIND_DEFORMATION, &bad)).is_empty());
        assert!(!feed(&mut asm, split(KIND_DEFORMATION, &clean)).is_empty());
    }

    #[test]
    fn blobs_of_every_size_come_back_whole() {
        let mut a = Asm::default();
        for n in [0, 1, MAX_DATA - 1, MAX_DATA, MAX_DATA + 1, 5 * MAX_DATA, 12_345] {
            let body: Vec<u8> = (0..n).map(|i| (i * 7) as u8).collect();
            let items = split(KIND_FILE, &body);
            assert_eq!(items.len(), n.div_ceil(MAX_DATA).max(1));
            assert_eq!(feed(&mut a, items), vec![(KIND_FILE, body)]);
        }
    }

    #[test]
    fn back_to_back_blobs_stay_apart() {
        let mut a = Asm::default();
        let mut items = split(KIND_EVENT, &event("pma-voice:setTalkingMode", &[0x91, 0x02]));
        items.extend(split(KIND_FILE, &file("pma-voice", "client/main.lua", &[b'x'; 500])));
        items.extend(split(KIND_START, &start("pma-voice", &["shared.lua".into(), "client/main.lua".into()])));
        let got = feed(&mut a, items);
        assert_eq!(got.len(), 3);
        assert_eq!(read_event(&got[0].1), Some(("pma-voice:setTalkingMode".into(), vec![0x91, 0x02])));
        let (r, p, b) = read_file(&got[1].1).unwrap();
        assert_eq!((r.as_str(), p.as_str(), b.len()), ("pma-voice", "client/main.lua", 500));
        assert_eq!(read_start(&got[2].1), Some(("pma-voice".into(), vec!["shared.lua".into(), "client/main.lua".into()])));
    }

    #[test]
    fn resmon_round_trip_and_layout() {
        let rows = vec![
            ResUsage { name: "chat".into(), ms_per_s: 0.5, peak_ms: 0.25, mem_kb: 312 },
            ResUsage { name: "vimp-speedometer".into(), ms_per_s: 0.0, peak_ms: 0.0, mem_kb: 90 },
        ];
        let b = resmon(RESMON_OK, &rows);
        // u8 status, u16 count, then u16 length, the name, f32, f32, u32 per resource.
        assert_eq!(&b[..9], &[RESMON_OK, 2, 0, 4, 0, b'c', b'h', b'a', b't']);
        assert_eq!(b.len(), 3 + (2 + 4 + 12) + (2 + 16 + 12));
        assert_eq!(read_resmon(&b), Some((RESMON_OK, rows)));
        assert_eq!(read_resmon(&resmon(RESMON_DENIED, &[])), Some((RESMON_DENIED, vec![])));
        assert_eq!(read_resmon(&b[..b.len() - 1]), None, "cut short");
        let mut long = b.clone();
        long.push(0);
        assert_eq!(read_resmon(&long), None, "bytes left over");
        assert_eq!(read_resmon(&[0]), None);
    }

    #[test]
    fn players_round_trip_and_layout() {
        let b = players([(1, "Ana"), (7, "Lucía")]);
        // u16 count, then u16 id, u16 length and the name's bytes, per player.
        assert_eq!(&b[..9], &[2, 0, 1, 0, 3, 0, b'A', b'n', b'a']);
        assert_eq!(read_players(&b), Some(vec![(1, "Ana".into()), (7, "Lucía".into())]));
        assert_eq!(read_players(&players([])), Some(vec![]));
        assert_eq!(read_players(&b[..b.len() - 1]), None, "cut short");
        assert_eq!(read_players(&[1]), None);
    }

    #[test]
    fn chat_round_trip_and_cleaning() {
        let body = chat(7, "Lucía", "¿vamos al puerto?");
        assert_eq!(read_chat(&body), Some((7, "Lucía".into(), "¿vamos al puerto?".into())));
        assert_eq!(read_chat(&[1]), None);
        assert_eq!(clean_chat(b"  hola \n\t mundo  "), Some("hola mundo".into()));
        assert_eq!(clean_chat(b" \r\n "), None);
        assert_eq!(clean_chat(&[0x68, 0xFF, 0x69]), Some("h\u{FFFD}i".into()));
        let long = "ñ".repeat(400);
        assert_eq!(clean_chat(long.as_bytes()).unwrap().chars().count(), MAX_CHAT_CHARS);
    }

    #[test]
    fn too_big_is_dropped_and_the_next_one_still_arrives() {
        let mut a = Asm::default();
        let mut items = split(KIND_FILE, &vec![0u8; MAX_BLOB + 1]);
        items.extend(split(KIND_FILE, b"ok"));
        assert_eq!(feed(&mut a, items), vec![(KIND_FILE, b"ok".to_vec())]);
    }
}
