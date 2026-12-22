//! `--synctest`: a row of bots side by side, each doing one thing over and over on its own lane, for a player to
//! watch how other players look in their game (the `synctest` resource, server-data/resources/synctest, takes the
//! player to an open place and sends `synctest:go`).
//!
//! The lanes run straight ahead of the player, from `START_M` in front of them to `length` metres farther, `gap`
//! metres apart, left to right in canonical order. Each bot is named after its lane (`sync-walk`...), so the
//! name tags say which is which. The people's lanes come first, the car lanes last, a little farther apart:
//!
//!   walk      walks to the far end, stops, turns and walks back
//!   run       the same, running
//!   sprint    the same, sprinting
//!   jump      stands at the near end facing the player and jumps every few seconds
//!   runjump   runs to the far end and back, jumping on the way
//!   crouch    walks crouched (the duck flag and bit)
//!   aim       walks to the far end and back holding a pistol up at the player
//!   shoot     stands at the near end and shoots bursts down its lane (0-damage shots at a point at the far end)
//!   melee     stands at the near end and fights sync-shoot, its neighbour, for a few seconds, then stops, again and
//!             again (a fight with no one is not played on the copies: the game's fighting needs someone to fight)
//!   rifle     stands at the near end with its back to the player and an assault rifle on its back: draws it, aims
//!             down its lane, fires a burst, lowers it and puts it on its back again
//!   car       sits in its car and drives it to the far end, stops, and backs it up to the near end
//!   carride   walks to its car, gets in, drives to the far end, backs up, gets out and walks off, again and again;
//!             it says it is getting out (MB_LEAVING) LEAVING_MS before it is out, as a player's game does
//!   steer     sits in its parked car (handbrake on) and steers as a player does with A and D: a tap left, held
//!             left, a tap right, held right, then quick left-right, the wheel easing in and out
//!   hazards   sits in its parked car, engine on: the left indicator, then the right one, then both (hazard lights)
//!   ambulance sits in a parked ambulance with its lights on: the siren lights alone, then with the siren sound, the
//!             horn, the hazard lights and a flash of the high beams, again and again
//!
//! Optional lanes (require explicit `--lanes`):
//!   reload   aims a pistol down its lane, fires a few rounds, lowers it and reloads, again and again
//!   teleport alternates between the endpoints with the existing teleport event
//!   turn     rotates in place, holding each direction for one second
//!   gait     transitions between walk, run, sprint and idle
//!   stopturn runs, stops in place, turns around, and strafes
//!   injured  alternates normal and injured walking motion
//!   engine   toggles the parked car's engine state
//!   doors    opens and closes each of the six door/hood/trunk slots separately
//!   lights   cycles lights off, low beams and high beams
//!   vehhealth stages body/engine health, then repairs
//!   detach   detaches one door, then repairs it (not deformation or bumpers)
//!   tyrewindow bursts one tyre, removes one window, then repairs both
//!   dirt     goes from clean to very dirty and then clean again
//!   park     drives to the far end and parks there, nose up a little as on a slight slope (PARK_TILT), gets out
//!            and walks off for PARK_AWAY_MS while its car stands with no one in it, then gets back in and parks
//!            at the near end the same way: how a parked car of someone else rests in your game
//!
//! Optional lanes that follow a script (stunts.rs). Lanes in a pair need each other, both have to be selected:
//!   crouchshoot stands with a pistol, crouches, shoots from there, creeps on aiming and shooting, creeps back
//!   strafeshoot steps from side to side while it aims and shoots down its lane
//!   swap     changes what it holds every 1.5 s: pistol, rifle, knife, nothing
//!   duel, victim  duel shoots victim twice in the body and once in the head, with real hits: victim's health goes
//!            down with each one it is told of, it dies, and stands up again after 4 s
//!   brawl, rival  a fist fight at arm's length with moves and hits both ways, then brawl draws a knife
//!   grab, held    grab takes hold of held, drags them back 3 m and throws them to the ground
//!   throw    throws a grenade down its lane; it goes off where it landed 1.5 s later
//!   fall     is put 6 m up and falls (a teleport, then the falling motion)
//!   ragdoll  runs, is knocked down and slides, gets up and walks back
//!   climb    climbs on the roof of its own car, parked across the lane, stands there and drops off
//!   cover    runs to its own car, parked across the lane, takes cover behind it, shoots over it and runs back
//!   swim     swims to and fro (the resource places it in the water, `Config.water`; on dry ground only its messages count)
//!   chute    is put 60 m up, falls free, opens its parachute and lands
//!   drift    laps past the far end with the tail out, the wheel turned against it and the handbrake pulled for a while
//!   driveby, gunner  laps in one car: driveby drives and shoots out of its window, gunner sits beside and shoots too
//!            (driveby can be alone; gunner needs it)
//!   jumpout  gets in, drives off, jumps out at speed and rolls, then walks to its car and brings it back
//!
//! `synctest:go` [player, x, y, z, heading (degrees), length, gap, alone] places the lanes in front of a player
//! standing at x, y, z facing that way and starts them over (`alone` 1: a place for this lane only, straight ahead); `synctest:stop` stops every bot where it is. All of it is what a
//! player's game sends: poses at 20 a second with the gait flags, the MOTION node, EVENT_JUMP, the WEAPON node with
//! the point aimed at, the LOADOUT node (what it carries), EVENT_SHOOT, EVENT_MELEE, a car of its own (CLAIM),
//! EVENT_ENTER_VEHICLE / EVENT_LEAVE_VEHICLE, the VEHICLE node, the car's CONTROLS and its VEHSTATE (lights, siren,
//! horn, indicators, engine).

use vimp_proto::client::Client;
use vimp_proto::{
    explosion, projectile, EVENT_EXPLOSION, EVENT_PROJECTILE, MOTION_DEAD,
    appearance, controls, health, melee, motion, shot, shot_group, vehicle, weapon, Pose, ENTITY_VEHICLE, EVENT_ENTER_VEHICLE,
    EVENT_JUMP, EVENT_LEAVE_VEHICLE, EVENT_MELEE, EVENT_RELOAD, EVENT_SHOOT, EVENT_TELEPORT, F_DUCK, F_JUMP, F_VEHICLE,
    MB_DUCK, MB_ENTERING, MB_INJURED, MB_LEAVING, MOTION_IDLE, MOTION_JUMP, MOTION_RUN, MOTION_SPRINT, MOTION_VEHICLE, MOTION_WALK,
    blob, NODE_APPEARANCE, NODE_CONTROLS, NODE_HEALTH, NODE_PLATE,
    NODE_IDENTITY, NODE_LOADOUT, NODE_MOTION, NODE_VEHICLE, NODE_VEHSTATE, NODE_WEAPON,
};

use crate::stunts::{self, Act, Cue};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Walk,
    Run,
    Sprint,
    Jump,
    RunJump,
    Crouch,
    Aim,
    Shoot,
    Melee,
    Rifle,
    Car,
    CarRide,
    Steer,
    Hazards,
    Ambulance,
    Reload,
    Teleport,
    Turn,
    Gait,
    StopTurn,
    Injured,
    Engine,
    Doors,
    Lights,
    VehHealth,
    Detach,
    TyreWindow,
    Dirt,
    Park,
    CrouchShoot,
    StrafeShoot,
    Swap,
    Duel,
    Victim,
    Brawl,
    Rival,
    Grab,
    Held,
    Throw,
    Fall,
    Ragdoll,
    Climb,
    Cover,
    Swim,
    Chute,
    Gunner,
    Drift,
    DriveBy,
    JumpOut,
}

/// Left to right, as the player sees them.
pub const LANES: [Kind; 15] = [
    Kind::Walk,
    Kind::Run,
    Kind::Sprint,
    Kind::Jump,
    Kind::RunJump,
    Kind::Crouch,
    Kind::Aim,
    Kind::Shoot,
    Kind::Melee,
    Kind::Rifle,
    Kind::Car,
    Kind::CarRide,
    Kind::Steer,
    Kind::Hazards,
    Kind::Ambulance,
];

const OPTIONAL_LANES: [Kind; 14] = [
    Kind::Reload, Kind::Teleport, Kind::Turn, Kind::Gait, Kind::StopTurn, Kind::Injured, Kind::Engine,
    Kind::Doors, Kind::Lights, Kind::VehHealth, Kind::Detach, Kind::TyreWindow, Kind::Dirt, Kind::Park,
];

/// The lanes that follow a script (stunts.rs), optional too. Pairs stand side by side.
pub const STUNTS: [Kind; 20] = [
    Kind::CrouchShoot, Kind::StrafeShoot, Kind::Swap, Kind::Duel, Kind::Victim, Kind::Brawl, Kind::Rival, Kind::Grab,
    Kind::Held, Kind::Throw, Kind::Fall, Kind::Ragdoll, Kind::Climb, Kind::Cover, Kind::Swim, Kind::Chute, Kind::Gunner,
    Kind::Drift, Kind::DriveBy, Kind::JumpOut,
];

/// Canonical left-to-right order; optional foot lanes go before all vehicle lanes.
pub fn available_lanes() -> impl Iterator<Item = Kind> {
    LANES.iter().copied().filter(|lane| !lane.has_car())
        .chain(OPTIONAL_LANES.into_iter().chain(STUNTS).filter(|lane| !lane.has_car()))
        .chain(LANES.iter().copied().filter(|lane| lane.has_car()))
        .chain(OPTIONAL_LANES.into_iter().chain(STUNTS).filter(|lane| lane.has_car()))
}

/// The lanes `--suite mixed` repeats: the scripted ones are left out, so netbench's numbers stay comparable.
pub fn suite_lanes() -> impl Iterator<Item = Kind> {
    available_lanes().filter(|lane| !lane.is_stunt())
}

pub fn select_lanes(text: &str) -> Result<Vec<Kind>, String> {
    let mut requested = Vec::new();
    for name in text.split(',').map(str::trim) {
        let lane = available_lanes().find(|lane| lane.name() == name)
            .ok_or_else(|| format!("unknown sync lane {name:?}"))?;
        if requested.contains(&lane) {
            return Err(format!("repeated sync lane {name:?}"));
        }
        requested.push(lane);
    }
    for (lane, partner) in requested.iter().filter_map(|lane| Some((*lane, lane.partner()?))) {
        if !requested.contains(&partner) {
            let (a, b) = (lane.name(), partner.name());
            return Err(format!("the {a} lane needs its {b} partner; select both {a} and {b}"));
        }
    }
    Ok(available_lanes().filter(|lane| requested.contains(lane)).collect())
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Walk => "walk",
            Kind::Run => "run",
            Kind::Sprint => "sprint",
            Kind::Jump => "jump",
            Kind::RunJump => "runjump",
            Kind::Crouch => "crouch",
            Kind::Aim => "aim",
            Kind::Shoot => "shoot",
            Kind::Melee => "melee",
            Kind::Rifle => "rifle",
            Kind::Car => "car",
            Kind::CarRide => "carride",
            Kind::Steer => "steer",
            Kind::Hazards => "hazards",
            Kind::Ambulance => "ambulance",
            Kind::Reload => "reload",
            Kind::Teleport => "teleport",
            Kind::Turn => "turn",
            Kind::Gait => "gait",
            Kind::StopTurn => "stopturn",
            Kind::Injured => "injured",
            Kind::Engine => "engine",
            Kind::Doors => "doors",
            Kind::Lights => "lights",
            Kind::VehHealth => "vehhealth",
            Kind::Detach => "detach",
            Kind::TyreWindow => "tyrewindow",
            Kind::Dirt => "dirt",
            Kind::Park => "park",
            Kind::CrouchShoot => "crouchshoot",
            Kind::StrafeShoot => "strafeshoot",
            Kind::Swap => "swap",
            Kind::Duel => "duel",
            Kind::Victim => "victim",
            Kind::Brawl => "brawl",
            Kind::Rival => "rival",
            Kind::Grab => "grab",
            Kind::Held => "held",
            Kind::Throw => "throw",
            Kind::Fall => "fall",
            Kind::Ragdoll => "ragdoll",
            Kind::Climb => "climb",
            Kind::Cover => "cover",
            Kind::Swim => "swim",
            Kind::Chute => "chute",
            Kind::Gunner => "gunner",
            Kind::Drift => "drift",
            Kind::DriveBy => "driveby",
            Kind::JumpOut => "jumpout",
        }
    }
    pub fn has_car(self) -> bool {
        matches!(self, Kind::Car | Kind::CarRide | Kind::Park | Kind::Drift | Kind::DriveBy | Kind::JumpOut | Kind::Climb | Kind::Cover)
            || self.parked()
    }
    /// It follows a script (stunts.rs).
    pub fn is_stunt(self) -> bool {
        STUNTS.contains(&self)
    }
    /// The lane it cannot do its thing without: who it fights, holds or rides with.
    pub fn partner(self) -> Option<Kind> {
        match self {
            Kind::Melee => Some(Kind::Shoot),
            Kind::Duel => Some(Kind::Victim),
            Kind::Victim => Some(Kind::Duel),
            Kind::Brawl => Some(Kind::Rival),
            Kind::Rival => Some(Kind::Brawl),
            Kind::Grab => Some(Kind::Held),
            Kind::Held => Some(Kind::Grab),
            Kind::Gunner => Some(Kind::DriveBy),
            _ => None,
        }
    }
    /// It deals or takes real damage (KIND_HIT, KIND_HURT).
    pub fn fights(self) -> bool {
        matches!(self, Kind::Duel | Kind::Victim | Kind::Brawl | Kind::Rival | Kind::Grab | Kind::Held)
    }
    /// Its car stays where it is (the wheel and the lights are what to watch).
    fn parked(self) -> bool {
        self.vehicle_stimulus() || self == Kind::Steer
    }
    fn vehicle_stimulus(self) -> bool {
        matches!(self,
            Kind::Hazards | Kind::Ambulance | Kind::Engine | Kind::Doors | Kind::Lights | Kind::VehHealth |
            Kind::Detach | Kind::TyreWindow | Kind::Dirt)
    }
    /// It stays on its spot at the near end.
    fn stands(self) -> bool {
        matches!(self, Kind::Jump | Kind::Shoot | Kind::Melee | Kind::Rifle | Kind::Reload | Kind::Teleport | Kind::Turn | Kind::Gait | Kind::StopTurn | Kind::Injured)
    }
    /// Its speed on foot along the lane (0: it stands).
    fn speed(self) -> f32 {
        match self {
            Kind::Walk | Kind::Aim => WALK_SPEED,
            Kind::Crouch => CROUCH_SPEED,
            Kind::Run | Kind::RunJump => RUN_SPEED,
            Kind::Sprint => SPRINT_SPEED,
            _ => 0.0,
        }
    }
    /// The gait bits of the pose flags and the MOTION state while it moves on foot.
    fn gait(self) -> (u8, u8) {
        match self {
            // The client sends anything over 4.8 m/s as a sprint (gait.h), this run too.
            Kind::Run | Kind::RunJump => (3, MOTION_RUN),
            Kind::Sprint => (3, MOTION_SPRINT),
            _ => (1, MOTION_WALK),
        }
    }
}

/// The bot's name for lane `k` (with the prefix the resource looks for).
pub fn bot_name(k: Kind) -> String {
    format!("{PREFIX}{}", k.name())
}
pub const PREFIX: &str = "sync-";

/// How far in front of the player the lanes start, and their length and spacing unless `synctest:go` says.
pub const START_M: f32 = 8.0;
pub const LENGTH_M: f32 = 25.0;
pub const GAP_M: f32 = 3.0;
/// The car lanes are this much farther apart than the people's (a car is about 2 m wide).
const CAR_GAP_EXTRA: f32 = 3.0;

const WALK_SPEED: f32 = 1.4;
const CROUCH_SPEED: f32 = 1.0;
/// A player in the game runs at 5.0 m/s and goes 5.5 with the sprint button held (20-12, 1.0.2.1).
const RUN_SPEED: f32 = 5.0;
const SPRINT_SPEED: f32 = 6.5;
/// On foot, m/s per second: a player in the game takes about a second and a half to reach a sprint from standing,
/// and stops in about a second. Not at once: a copy cannot start or stop at once either, and fell 8 m behind.
const FOOT_ACCEL: f32 = 4.5;
const FOOT_BRAKE: f32 = 6.5;
/// Never slower than this while going (so it always gets there).
const MIN_FOOT_SPEED: f32 = 0.4;
/// Standing at each end before going back.
const PAUSE_MS: u64 = 2_000;
/// The end of a pause in which it already faces its way (a player turns before setting off).
const TURN_MS: u64 = 700;
const JUMP_MS: u64 = 700;
const JUMP_HEIGHT: f32 = 0.55;
const JUMP_EVERY_MS: u64 = 3_000;
const RUNJUMP_EVERY_MS: u64 = 2_500;
/// runjump: its first jump this long after it sets off (it is at its running speed by then).
const RUNJUMP_FIRST_MS: u64 = 1_200;
const PISTOL: u64 = 0x362C_337E;
/// While aiming, the WEAPON node goes 5 times a second, as a player's client sends it.
const AIM_RESEND_MS: u64 = 200;
const BURST_GAP_MS: u64 = 250;
// Original cadence: three shots 250 ms apart, then a two-second pause.
const BURST_PERIOD_MS: u64 = 2_500;

fn shot_slot(elapsed: u64) -> Option<u64> {
    let within = elapsed % BURST_PERIOD_MS;
    let index = within / BURST_GAP_MS;
    // A stalled bot skips old slots instead of dumping a catch-up burst.
    (index < 3 && within % BURST_GAP_MS < 100)
        .then_some(elapsed / BURST_PERIOD_MS * 3 + index)
}
/// reload: one round (ms from its start): aims, fires RELOAD_SHOTS rounds RELOAD_SHOT_GAP_MS apart from
/// RELOAD_FIRST_SHOT, lowers the pistol at RELOAD_LOWER_AT and reloads at RELOAD_AT.
const RELOAD_ROUND_MS: u64 = 5_000;
const RELOAD_FIRST_SHOT: u64 = 600;
const RELOAD_SHOTS: u64 = 4;
const RELOAD_SHOT_GAP_MS: u64 = 300;
const RELOAD_LOWER_AT: u64 = 2_000;
const RELOAD_AT: u64 = 2_300;
const MELEE_ON_MS: u64 = 4_000;
const MELEE_OFF_MS: u64 = 3_000;
/// Cars: forward top speed, backing up, and how hard they speed up and brake (m/s, m/s2).
const CAR_TOP: f32 = 10.0;
const CAR_BACK_TOP: f32 = 4.0;
const CAR_ACCEL: f32 = 3.5;
const CAR_BRAKE: f32 = 6.0;
/// A ped's position is about a metre above the ground, a car's about 0.8 m.
const CAR_BELOW_PED: f32 = 0.2;
const GET_IN_MS: u64 = 3_000;
const SETTLE_MS: u64 = 1_500;
const GET_OUT_MS: u64 = 1_500;
/// carride, park: still seated this long with MB_LEAVING on before it is out (a player's game sends the bit when the
/// leave key goes down: out 1.3-1.4 s later in the game on 2026-12-18).
const LEAVING_MS: u64 = 1_300;
/// park: how long its car stands with no one in it, and the car's pitch and roll while it stands (radians: the
/// Montagne parked on a sandy slope sent 0.064 and -0.011 in the game on 2026-12-18), so a copy on flat ground has a
/// pose that does not match its ground, as on a slope.
const PARK_AWAY_MS: u64 = 20_000;
const PARK_TILT: [f32; 2] = [0.064, -0.011];
/// carride: where it waits between rides, this far to the left of its car's door.
const RIDE_AWAY_M: f32 = 4.0;
/// The bots' number for their car (CLAIM's `local`).
const CAR_LOCAL: u16 = 1;

/// rifle: the item hash of WEAPONSPEC_AUTORIFLE_ASSAULT_DEFAULT (joaat of its name; client/speclists.h, and kRifle in
/// client/arm_test.cpp).
const ASSAULT_RIFLE: u64 = 0x5DD5_E66D;
/// rifle: one round of on its back, drawn, aimed and fired, lowered, on its back again (ms from the round's start).
const RIFLE_ROUND_MS: u64 = 10_000;
const RIFLE_DRAW_AT: u64 = 3_000;
const RIFLE_AIM_AT: u64 = 4_500;
const RIFLE_FIRE_AT: u64 = 5_200;
const RIFLE_GROUPS: u64 = 6;
const RIFLE_GROUP_COUNT: u8 = 3;
const RIFLE_GROUP_GAP_MS: u64 = 130;
const RIFLE_LOWER_AT: u64 = 7_000;
const RIFLE_HOLSTER_AT: u64 = 8_000;

/// What the rifle bot holds `t` ms into a round: the weapon in hand (0: on its back) and whether it aims, and how
/// many groups of the round are due by then.
fn rifle_at(t: u64) -> (u64, bool, u64) {
    let t = t % RIFLE_ROUND_MS;
    let held = if (RIFLE_DRAW_AT..RIFLE_HOLSTER_AT).contains(&t) { ASSAULT_RIFLE } else { 0 };
    let aiming = (RIFLE_AIM_AT..RIFLE_LOWER_AT).contains(&t);
    let groups = if t < RIFLE_FIRE_AT { 0 } else { ((t - RIFLE_FIRE_AT) / RIFLE_GROUP_GAP_MS + 1).min(RIFLE_GROUPS) };
    (held, aiming, groups)
}

/// LOADOUT node: every weapon it carries (u8 format 1, u8 n, u16 0, n x u32 item hash, sorted).
fn loadout(items: &[u32]) -> Vec<u8> {
    let mut items = items.to_vec();
    items.sort_unstable();
    items.dedup();
    let mut v = vec![1, items.len() as u8, 0, 0];
    for i in items {
        v.extend_from_slice(&i.to_le_bytes());
    }
    v
}

/// steer: one round of the wheel (ms), as a player steers with the keys: a short tap of A, A held, a short tap of D,
/// D held, then A and D in quick turns. A key held turns the wheel toward its end at STEER_IN a second, let go it comes
/// back to straight at STEER_OUT a second (a wheel that jumped between left, straight and right was seen moving in
/// steps: synctest 19-12, "it should be smoother, as with A and D").
const STEER_ROUND_MS: u64 = 11_000;
const STEER_KEYS: [(u64, u64, f32); 7] = [
    (1_000, 1_250, -1.0),
    (2_000, 3_500, -1.0),
    (4_500, 4_750, 1.0),
    (5_500, 7_000, 1.0),
    (8_000, 8_500, -1.0),
    (8_500, 9_000, 1.0),
    (9_000, 9_500, -1.0),
];
const STEER_IN: f32 = 2.5;
const STEER_OUT: f32 = 3.0;

/// The key held `t` ms into a round (-1 A, 1 D, 0 none).
fn steer_key(t: u64) -> f32 {
    STEER_KEYS.iter().find(|k| (k.0..k.1).contains(&t)).map_or(0.0, |k| k.2)
}

/// The steering `t` ms into a round (-1 full left .. 1 full right), in steps of 100 ms (a player's game sends the
/// controls at most 10 times a second).
fn steer_at(t: u64) -> f32 {
    let t = (t % STEER_ROUND_MS) / 100 * 100;
    let mut wheel = 0.0f32;
    let mut at = 0;
    while at < t {
        let key = steer_key(at);
        let dt = 0.01;
        wheel = if key != 0.0 {
            let rate = if wheel * key < 0.0 { STEER_OUT.max(STEER_IN) } else { STEER_IN };
            (wheel + key * rate * dt).clamp(-1.0, 1.0)
        } else if wheel > 0.0 {
            (wheel - STEER_OUT * dt).max(0.0)
        } else {
            (wheel + STEER_OUT * dt).min(0.0)
        };
        at += 10;
    }
    wheel
}

/// ambulance: the model key of `ambulance` (the low 64 bits of MurmurHash3 x64_128 of the name, as every model key;
/// ViceHook's spawn list has the same).
const AMBULANCE: u64 = 0x3B06_70BE_A710_2573;
/// ambulance: one round (ms).
const SIREN_ROUND_MS: u64 = 18_000;
// VEHSTATE (docs/PROTOCOL.md, client/vehstate.h): flags, and flags2 after the 11 bytes.
const VS_LIGHTS: u8 = 2;
const VS_HIGH_BEAMS: u8 = 4;
const VS_SIREN: u8 = 8;
const VS_INDICATOR_LEFT: u8 = 16;
const VS_INDICATOR_RIGHT: u8 = 32;
const VS_LIGHTS_KNOWN: u8 = 64;
const VS2_HORN: u8 = 2;
const VS2_ENGINE_ON: u8 = 4;
const VS2_SIREN_AUDIO: u8 = 8;
const VS2_BODY_KNOWN: u8 = 64;
const VEHSTAGE_MS: u64 = 4_000;
const PARTS_INTACT: [u8; 6] = [0, 0, 0, 0, 250, 250];

/// The fields used by these test lanes. VEHSTATE is documented in docs/PROTOCOL.md and decoded in
/// client/vehstate.h. No game native is called by the bot. No preset/paint or radio is sent here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VehicleStimulus {
    parts: [u8; 6],
    flags: u8,
    flags2: u8,
    dirt: Option<u8>,
    label: Option<&'static str>,
}

impl VehicleStimulus {
    fn encode(self) -> Vec<u8> {
        let mut node = self.parts.to_vec();
        node.extend_from_slice(&[self.flags, 0, 0, 0, 0]);
        let flags2 = self.flags2 | if self.dirt.is_some() { VS2_BODY_KNOWN } else { 0 };
        if flags2 != 0 {
            node.push(flags2);
        }
        if let Some(dirt) = self.dirt {
            // The body extension follows flags2 when no radio or paint payload is present; flags3=0
            // leaves the roof up and does not light the car on fire.
            node.extend_from_slice(&[dirt, 0]);
        }
        node
    }
}

fn vehicle_stimulus_at(kind: Kind, elapsed: u64, running: bool) -> VehicleStimulus {
    let mut v = VehicleStimulus { parts: PARTS_INTACT, flags: 0, flags2: VS2_ENGINE_ON, dirt: None, label: None };
    let phase = if running { elapsed / VEHSTAGE_MS } else { 0 };
    v.label = Some(match kind {
        Kind::Doors => {
            // Each slot opens on odd stages and shuts on even stages. Stage 0 holds all shut for
            // four seconds because the observer deliberately holds doors during seat transitions.
            let phase = phase % 12;
            if phase % 2 == 0 {
                "all doors shut"
            } else {
                let slot = phase / 2;
                v.parts[0] = 1 << slot;
                ["door slot 0 open", "door slot 1 open", "door slot 2 open", "door slot 3 open",
                 "door slot 4 open", "door slot 5 open"][slot as usize]
            }
        }
        Kind::Lights => {
            v.flags = VS_LIGHTS_KNOWN;
            match phase % 3 {
                0 => "headlights off",
                1 => { v.flags |= VS_LIGHTS; "low beams" }
                _ => { v.flags |= VS_LIGHTS | VS_HIGH_BEAMS; "high beams" }
            }
        }
        Kind::VehHealth => match phase % 4 {
            0 => "body and engine full",
            1 => { v.parts[4] = 125; "body 125/250" }
            2 => { v.parts[4] = 125; v.parts[5] = 50; "body 125/250, engine 50/250" }
            // Nearly dead: a copy at 20 of 250 showed nothing (synctest 19-12); this low its engine smokes.
            _ => { v.parts[4] = 125; v.parts[5] = 5; "body 125/250, engine 5/250" }
        },
        Kind::Detach => match phase % 3 {
            0 => "door restored",
            1 => { v.parts[1] = 1; "door slot 0 detached" }
            _ => { v.parts[1] = 1; "door slot 0 detached" }
        },
        Kind::TyreWindow => match phase % 4 {
            0 => "tyre and window repaired",
            1 => { v.parts[2] = 1; "tyre slot 0 burst" }
            2 => { v.parts[2] = 1; v.parts[3] = 1; "tyre slot 0 burst and window slot 0 gone" }
            _ => { v.parts[2] = 1; v.parts[3] = 1; "tyre slot 0 burst and window slot 0 gone" }
        },
        Kind::Dirt => match phase % 4 {
            0 | 3 => { v.dirt = Some(0); "dirt 0/15" }
            1 => { v.dirt = Some(7); "dirt 7/15" }
            _ => { v.dirt = Some(15); "dirt 15/15" }
        },
        Kind::Engine => {
            (v.flags, v.flags2) = engine_at(if running { elapsed } else { 0 });
            if v.flags2 & VS2_ENGINE_ON != 0 { "engine on" } else { "engine off" }
        }
        Kind::Ambulance => {
            (v.flags, v.flags2) = siren_at(if running { elapsed } else { 0 });
            return v;
        }
        Kind::Hazards => {
            if running {
                (v.flags, v.flags2) = hazards_at(elapsed);
            }
            return v;
        }
        _ => unreachable!("not a parked vehicle stimulus"),
    });
    v
}

/// The ambulance's VEHSTATE flags and flags2 `t` ms into a round: headlights and engine on all along; the siren lights
/// alone 4 s, then with the sound 5 s; three presses of the horn; the hazard lights 2.5 s; the high beams 1.5 s (a
/// copy sets its lights at most once a second, its siren every 1.5 s).
fn siren_at(t: u64) -> (u8, u8) {
    let t = t % SIREN_ROUND_MS;
    let mut flags = VS_LIGHTS | VS_LIGHTS_KNOWN;
    let mut flags2 = VS2_ENGINE_ON;
    if (1_000..10_000).contains(&t) {
        flags |= VS_SIREN;
    }
    if (5_000..10_000).contains(&t) {
        flags2 |= VS2_SIREN_AUDIO;
    }
    if [10_500..11_000, 11_300..11_800, 12_100..12_900].iter().any(|r| r.contains(&t)) {
        flags2 |= VS2_HORN;
    }
    if (13_500..16_000).contains(&t) {
        flags |= VS_INDICATOR_LEFT | VS_INDICATOR_RIGHT;
    }
    if (16_300..17_800).contains(&t) {
        flags |= VS_HIGH_BEAMS;
    }
    (flags, flags2)
}

/// What the ambulance shows, for the log.
fn describe_siren(flags: u8, flags2: u8) -> String {
    let mut on = if flags & VS_LIGHTS != 0 { vec!["headlights"] } else { vec!["engine"] };
    let ind = match flags & (VS_INDICATOR_LEFT | VS_INDICATOR_RIGHT) {
        VS_INDICATOR_LEFT => "left indicator",
        VS_INDICATOR_RIGHT => "right indicator",
        0 => "",
        _ => "hazards",
    };
    if !ind.is_empty() {
        on.push(ind);
    }
    for (bit, what) in [(VS_SIREN, "siren lights"), (VS_HIGH_BEAMS, "high beams")] {
        if flags & bit != 0 {
            on.push(what);
        }
    }
    for (bit, what) in [(VS2_SIREN_AUDIO, "siren sound"), (VS2_HORN, "horn")] {
        if flags2 & bit != 0 {
            on.push(what);
        }
    }
    format!("on: {}", on.join(", "))
}

/// hazards: one round (ms): the left indicator 3 s, the right one 3 s, both 3 s, each followed by 1.5 s off.
const HAZARDS_ROUND_MS: u64 = 13_500;

/// The hazards car's VEHSTATE flags and flags2 `t` ms into a round (engine on all along).
fn hazards_at(t: u64) -> (u8, u8) {
    let ind = match t % HAZARDS_ROUND_MS {
        0..3_000 => VS_INDICATOR_LEFT,
        4_500..7_500 => VS_INDICATOR_RIGHT,
        9_000..12_000 => VS_INDICATOR_LEFT | VS_INDICATOR_RIGHT,
        _ => 0,
    };
    (ind, VS2_ENGINE_ON)
}

fn engine_at(t: u64) -> (u8, u8) {
    (0, if (t / 3_000) % 2 == 0 { VS2_ENGINE_ON } else { 0 })
}

#[derive(Debug, PartialEq)]
struct FootSample {
    along: f32,
    side: f32,
    forward_speed: f32,
    side_speed: f32,
    yaw_back: bool,
    flags: u8,
    motion: u8,
    injured: bool,
}

/// One stretch of a scripted leg: how long, the speed it heads for, and the gait it says while it goes.
type Stretch = (u64, f32, (u8, u8));

/// How far a scripted leg has gone `t` ms in, how fast it goes and what gait it says: its speed heads for each
/// stretch's at FOOT_ACCEL and FOOT_BRAKE, as a player's does (a player cannot go from a sprint to a standstill at once;
/// the scripted lanes did, and their copies ran on 3-4 m past the stop and were placed back: synctest 19-12, gait and
/// stopturn lanes). While it slows down to a stop it keeps the gait it had; under 0.5 m/s it stands.
fn leg_at(stretches: &[Stretch], t: u64) -> (f32, f32, (u8, u8)) {
    let (mut dist, mut v, mut gait, mut at) = (0.0f32, 0.0f32, (0u8, MOTION_IDLE), 0u64);
    const DT: u64 = 10;
    for &(len, target, g) in stretches {
        let end = at + len;
        while at < end && at < t {
            let dt = (DT.min(end - at).min(t - at)) as f32 / 1000.0;
            let was = v;
            v = if target > v { (v + FOOT_ACCEL * dt).min(target) } else { (v - FOOT_BRAKE * dt).max(target) };
            dist += (was + v) * 0.5 * dt;
            at += DT.min(end - at).min(t - at);
        }
        if target > 0.0 {
            gait = g;
        } else if v < 0.5 {
            gait = (0, MOTION_IDLE);
        }
        if at >= t {
            break;
        }
    }
    (dist, v, gait)
}

fn leg_length(stretches: &[Stretch]) -> f32 {
    leg_at(stretches, stretches.iter().map(|s| s.0).sum()).0
}

fn foot_script(kind: Kind, elapsed: u64, length: f32, gap: f32) -> FootSample {
    let mut s = FootSample {
        along: 0.0, side: 0.0, forward_speed: 0.0, side_speed: 0.0,
        yaw_back: false, flags: 0, motion: MOTION_IDLE, injured: false,
    };
    let walk = (1, MOTION_WALK);
    let run = (2, MOTION_RUN);
    let leg = |sample: &mut FootSample, t: u64, start: f32, speed: f32, gait: (u8, u8)| {
        sample.along = start + t as f32 / 1_000.0 * speed;
        sample.forward_speed = speed;
        (sample.flags, sample.motion) = gait;
    };
    match kind {
        Kind::Gait => {
            // Walk, run and sprint on every leg, then a stop and a rest, as a player does it; then back. Scaled down
            // for a short field.
            const GAIT_LEG: [Stretch; 5] = [
                (1_500, WALK_SPEED, (1, MOTION_WALK)),
                (1_500, RUN_SPEED, (2, MOTION_RUN)),
                (1_500, SPRINT_SPEED, (3, MOTION_SPRINT)),
                (1_500, 0.0, (0, MOTION_IDLE)),
                (1_000, 0.0, (0, MOTION_IDLE)),
            ];
            const LEG_MS: u64 = 7_000;
            let full = leg_length(&GAIT_LEG);
            let scale = (length / full).min(1.0);
            let t = elapsed % (2 * LEG_MS);
            let (d, v, g) = leg_at(&GAIT_LEG, t % LEG_MS);
            (s.flags, s.motion) = g;
            if t < LEG_MS {
                s.along = d * scale;
                s.forward_speed = v * scale;
            } else {
                s.along = (full - d) * scale;
                s.forward_speed = -v * scale;
                s.yaw_back = true;
            }
        }
        Kind::StopTurn => {
            // Runs, stops (braking as a player does), turns round on the spot, runs back and stops, then steps to the
            // side and back (a strafe), and rests.
            let t = elapsed % 10_000;
            let v = RUN_SPEED.min(length / 2.0);
            let run_leg: [Stretch; 2] = [(1_500, v, run), (1_000, 0.0, run)];
            let dist = leg_length(&run_leg);
            let side = (gap * 0.3).min(WALK_SPEED);
            let strafe: [Stretch; 2] = [(800, side, walk), (700, 0.0, walk)];
            let side_len = leg_length(&strafe);
            match t {
                0..2_500 => {
                    let (d, sp, g) = leg_at(&run_leg, t);
                    (s.along, s.forward_speed) = (d, sp);
                    (s.flags, s.motion) = g;
                }
                2_500..3_500 => { s.along = dist; s.yaw_back = t >= 3_000; }
                3_500..6_000 => {
                    let (d, sp, g) = leg_at(&run_leg, t - 3_500);
                    (s.along, s.forward_speed) = (dist - d, -sp);
                    (s.flags, s.motion) = g;
                    s.yaw_back = true;
                }
                6_000..7_500 => {
                    let (d, sp, g) = leg_at(&strafe, t - 6_000);
                    (s.side, s.side_speed) = (d, sp);
                    (s.flags, s.motion) = g;
                }
                7_500..9_000 => {
                    let (d, sp, g) = leg_at(&strafe, t - 7_500);
                    (s.side, s.side_speed) = (side_len - d, -sp);
                    (s.flags, s.motion) = g;
                }
                _ => (),
            }
        }
        Kind::Injured => {
            let t = elapsed % 6_000;
            let v = WALK_SPEED.min(length / 3.0);
            s.injured = t >= 3_000;
            if s.injured {
                leg(&mut s, t - 3_000, v * 3.0, -v, walk);
                s.yaw_back = true;
            } else {
                leg(&mut s, t, 0.0, v, walk);
            }
        }
        _ => unreachable!("not a scripted foot lane"),
    }
    s
}

/// GTA heading (radians, 0 = north (+y), counter-clockwise) of a direction.
pub fn heading_of(dx: f32, dy: f32) -> f32 {
    as_the_game((-dx).atan2(dy))
}

/// The same angle from 0 to 2 pi, as the game gives headings: a negative one may be read as another way.
pub fn as_the_game(heading: f32) -> f32 {
    let h = heading.rem_euclid(std::f32::consts::TAU);
    // Just under 0 it rounds up to the whole turn.
    if h < std::f32::consts::TAU { h } else { 0.0 }
}

/// Where the lanes are: the player's spot, the way they face and the lanes' size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub origin: [f32; 3],
    /// Ahead of the player and to their right (unit vectors on the ground).
    pub fwd: [f32; 2],
    pub right: [f32; 2],
    pub length: f32,
    pub gap: f32,
    /// The place is this lane's own (`swim`, in the water): straight ahead, wherever the others' lanes are.
    pub alone: bool,
}

impl Field {
    /// A player at `origin` facing `heading` (radians; more than a turn is taken as degrees).
    pub fn new(origin: [f32; 3], heading: f32, length: f32, gap: f32) -> Field {
        let h = if heading.abs() > std::f32::consts::TAU + 0.1 { heading.to_radians() } else { heading };
        let fwd = [-h.sin(), h.cos()];
        Field {
            origin,
            fwd,
            right: [fwd[1], -fwd[0]],
            length: if length >= 5.0 { length } else { LENGTH_M },
            gap: if gap >= 1.5 { gap } else { GAP_M },
            alone: false,
        }
    }

    /// How far to the player's right lane `i` runs (negative: to the left). The people's lanes are centred on the
    /// player; the car lanes come after them on the right.
    fn lane_x(&self, i: usize, people: usize, total: usize) -> f32 {
        if self.alone {
            return 0.0;
        }
        if people == 0 {
            return (i as f32 - (total as f32 - 1.0) / 2.0) * (self.gap + CAR_GAP_EXTRA);
        }
        let mid = (people as f32 - 1.0) / 2.0;
        if i < people {
            (i as f32 - mid) * self.gap
        } else {
            let last = (people as f32 - 1.0 - mid) * self.gap;
            last + (i - people + 1) as f32 * (self.gap + CAR_GAP_EXTRA)
        }
    }

    /// In front of the middle of the row, the circles beside it too: from there every lane of a long row is near enough for all its poses (the
    /// server sends fewer of who is far). The player who starts the lanes stands before the people's lanes instead.
    pub fn middle(&self, people: usize, total: usize) -> [f32; 3] {
        let x = (self.lane_x(0, people, total) - stunts::BESIDE_M + self.lane_x(total.saturating_sub(1), people, total)) / 2.0;
        self.at(x, -START_M)
    }

    /// The point `along` metres down lane `i` (0: its near end), at the player's height.
    fn at(&self, x: f32, along: f32) -> [f32; 3] {
        let d = START_M + along;
        [
            self.origin[0] + self.fwd[0] * d + self.right[0] * x,
            self.origin[1] + self.fwd[1] * d + self.right[1] * x,
            self.origin[2],
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    /// Not placed yet, or stopped by `synctest:stop`.
    Idle,
    /// On foot: standing until `until`, then off to the far end (`to_far`) or back.
    Pause { until: u64, to_far: bool },
    /// On foot: going down the lane to `to` (metres along).
    Go { to: f32 },
    /// Standing in place doing its thing (jump, shoot, melee).
    Stand,
    /// carride: walking to the car's door, or away from it to wait.
    ToDoor,
    Away { until: u64 },
    GetIn { until: u64 },
    /// In the seat, engine on, until `until`; then it drives to `to` (metres along).
    Sit { until: u64, to: f32 },
    Drive { to: f32 },
    /// carride, park: still seated with MB_LEAVING on until `until`, then out.
    Leaving { until: u64 },
    GetOut { until: u64 },
    /// steer, ambulance: in the seat of its parked car, turning the wheel or sounding the siren.
    Parked,
}

struct Car {
    net: Option<u16>,
    model_set: bool,
    /// Metres along its lane, and its speed (negative: backing up).
    along: f32,
    speed: f32,
    seated: bool,
}

pub struct Lane {
    pub kind: Kind,
    /// Prints nothing.
    pub quiet: bool,
    plate_number: usize,
    index: usize,
    lane_count: usize,
    foot_lanes: usize,
    field: Option<Field>,
    step: Step,
    /// On foot: metres along the lane, and sideways from it (carride's walk to its door and away).
    along: f32,
    side: f32,
    heading: f32,
    /// On foot: how fast it goes now (it speeds up and slows down as a player does, not from 0 to a sprint at once).
    foot_speed: f32,
    last: Option<u64>,
    // Last position before a new lineup, kept until the first pose on the new lane.
    before_lineup: Option<[f32; 3]>,
    jump_at: u64,
    next_jump: u64,
    last_round: Option<u64>,
    shots: u32,
    melee_on: bool,
    melee_at: u64,
    /// rifle, steer, ambulance: when its rounds started.
    since: u64,
    /// The net id of its partner's bot (`Kind::partner`), set by `find_partner` once it sees it; 0 until then.
    pub partner: u16,
    weapon_sent: (u64, bool),
    /// reload: the last shot fired before a reload (round x RELOAD_SHOTS + its number).
    reload_shot: Option<u64>,
    /// The last parked vehicle test phase sent, for the stimulus log.
    vehstate_sent: Option<VehicleStimulus>,
    weapon_at: u64,
    motion_sent: (u8, u8, u16),
    car: Car,
    car_model: u64,
    claimed: bool,
    /// The server answered HELLO_PLATES: its car's plate (plate_text) goes out once per car.
    pub plates_ready: bool,
    plate_sent: bool,
    /// The server answered HELLO_DEFORMATION (only the `car` lane asks: it needs HELLO_VEHICLES first).
    pub dents_ready: bool,
    /// `synctest:dent`: a VDF1 shape captured in a player's game; the `car` lane takes that model and those dents.
    dent: Option<Vec<u8>>,
    dent_sent: bool,
    /// The server answered HELLO_VEH_HITS (only the `car` lane asks, after HELLO_VEHICLES): it is told what players break
    /// on their copies of its car, and with --hit-cars it breaks windows and tyres on players' cars near it.
    pub veh_hits_ready: bool,
    /// Windows and tyres players broke on its car (KIND_VEH_HIT): its VEHSTATE says them until the car goes.
    hits: (u8, u8),
    hit_cars_at: u64,
    hit_count: u32,
    dent_revision: u32,
    /// When it last sent its dents, and whether the server sent them back (accepted).
    dent_at: u64,
    dent_ok: bool,
    script: Script,
}

/// What a scripted lane (stunts.rs) keeps between two sends.
#[derive(Default)]
struct Script {
    /// How far its script was at the last send (ms since its start).
    elapsed: Option<u64>,
    stopped: bool,
    /// The server answered HELLO_COMBAT: it takes hits.
    combat_ready: bool,
    /// HURTs told and not yet felt: damage.
    hurts: Vec<u16>,
    hp: i16,
    /// Dead until then.
    dead_until: Option<u64>,
    entering: bool,
    seated: bool,
    /// The vehicle it is getting into or sits in.
    ride: u16,
    /// gunner: the car it rode before it started over, which its driver lets go: not the one to get into now.
    old_ride: u16,
    /// Where its last pose was.
    at: Option<[f32; 3]>,
}

/// The model key in a VDF1 shape ("VDF1", u32 build, u64 model, ...), if it looks like one.
pub fn dent_model(shape: &[u8]) -> Option<u64> {
    if shape.len() < 24 || &shape[..4] != b"VDF1" {
        return None;
    }
    let model = u64::from_le_bytes(shape[8..16].try_into().ok()?);
    (model != 0).then_some(model)
}

/// The first string of a msgpack array (`synctest:dent`: the shape as hex), decoded from hex.
pub fn first_hex(a: &[u8]) -> Option<Vec<u8>> {
    let b = match *a.first()? {
        0x90..=0x9f => &a[1..],
        0xdc => a.get(3..)?,
        _ => return None,
    };
    let (len, at) = match *b.first()? {
        t @ 0xa0..=0xbf => ((t & 0x1f) as usize, 1),
        0xd9 => (*b.get(1)? as usize, 2),
        0xda => (u16::from_be_bytes([*b.get(1)?, *b.get(2)?]) as usize, 3),
        0xdb => (u32::from_be_bytes(b.get(1..5)?.try_into().ok()?) as usize, 5),
        _ => return None,
    };
    let text = b.get(at..at + len)?;
    if text.len() % 2 != 0 {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    text.chunks(2).map(|p| Some(digit(p[0])? << 4 | digit(p[1])?)).collect()
}

impl Lane {
    pub fn new(index: usize, car_model: u64) -> Lane {
        let index = index % LANES.len();
        Self::selected(LANES[index], index, LANES.len(), LANES.iter().filter(|lane| !lane.has_car()).count(), car_model)
    }

    /// A suite positions each bot with its own field, but plate numbers refer
    /// to the whole group, not the index within a one-lane field.
    pub fn solo(kind: Kind, index: usize, model: u64, quiet: bool) -> Lane {
        let mut lane = Self::selected(kind, 0, 1, usize::from(!kind.has_car()), model);
        lane.plate_number = index + 1;
        lane.quiet = quiet;
        lane
    }

    pub fn selected(kind: Kind, index: usize, lane_count: usize, foot_lanes: usize, car_model: u64) -> Lane {
        Lane {
            kind,
            quiet: false,
            plate_number: index + 1,
            index,
            lane_count,
            foot_lanes,
            field: None,
            step: Step::Idle,
            along: 0.0,
            side: 0.0,
            heading: 0.0,
            foot_speed: 0.0,
            last: None,
            before_lineup: None,
            jump_at: 0,
            next_jump: 0,
            last_round: None,
            shots: 0,
            melee_on: false,
            melee_at: 0,
            since: 0,
            partner: 0,
            weapon_sent: (u64::MAX, false),
            reload_shot: None,
            vehstate_sent: None,
            weapon_at: 0,
            motion_sent: (255, 0, 0),
            car: Car { net: None, model_set: false, along: 0.0, speed: 0.0, seated: false },
            car_model: if kind == Kind::Ambulance { AMBULANCE } else { car_model },
            claimed: false,
            plates_ready: false,
            plate_sent: false,
            dents_ready: false,
            dent: None,
            dent_sent: false,
            veh_hits_ready: false,
            hits: (0, 0),
            hit_cars_at: 0,
            hit_count: 0,
            dent_revision: 0,
            dent_at: 0,
            dent_ok: false,
            script: Script::default(),
        }
    }

    /// Once in: says what its lane needs of the server besides poses and nodes.
    pub fn hello(&self, cl: &mut Client) {
        if self.kind.fights() {
            cl.send_blob(blob::KIND_HELLO_COMBAT, &[]);
        }
    }

    /// Looks for its partner's bot by name. The name once it is found, to say so.
    pub fn find_partner(&mut self, cl: &Client, name: Option<&str>) -> Option<String> {
        if self.partner != 0 {
            return None;
        }
        let want = name.map_or_else(|| self.kind.partner().map(bot_name), |n| Some(n.to_owned()))?;
        let is = |r: &vimp_proto::client::Remote| r.nodes.get(&NODE_IDENTITY).is_some_and(|n| n.1 == want.as_bytes());
        self.partner = *cl.remotes.iter().find(|(_, r)| is(r))?.0;
        Some(want)
    }

    /// A blob from the server; true when it was for this lane.
    pub fn on_blob(&mut self, kind: u8, body: &[u8]) -> bool {
        match kind {
            blob::KIND_HELLO_COMBAT if self.kind.fights() => self.script.combat_ready = true,
            blob::KIND_HURT if self.kind.fights() => {
                if let Some((from, damage, _)) = blob::read_hurt(body) {
                    self.say(&format!("hurt: {damage} by #{from}"));
                    self.script.hurts.push(damage);
                }
            }
            _ => return false,
        }
        true
    }

    /// Its car's plate: SYNC and the lane's number, so a copy shows which bot it belongs to.
    pub fn plate_text(&self) -> String {
        format!("SYNC {:02}", self.plate_number)
    }

    /// Only the `car` lane copies a player's dents (one car is enough to look at, and it drives).
    pub fn takes_dents(&self) -> bool {
        self.kind == Kind::Car
    }

    /// `synctest:dent`: this shape on its car from now on (a new car of that model at the next `synctest:go`,
    /// or at once when it has none yet).
    pub fn set_dent(&mut self, cl: &mut Client, shape: Vec<u8>) {
        let Some(model) = dent_model(&shape) else {
            self.say("dent: not a VDF1 shape");
            return;
        };
        if !self.takes_dents() {
            return;
        }
        self.say(&format!("dent: {} bytes for model {model:#018x}", shape.len()));
        if model != self.car_model {
            // Another model: a new car of that one (dents only fit the model they were taken on).
            self.car_model = model;
            self.release_car(cl);
        }
        self.dent = Some(shape);
        self.dent_sent = false;
        self.dent_ok = false;
    }

    /// A DEFORMATION from the server: its own car's dents coming back means the server took them.
    pub fn dent_echo(&mut self, body: &[u8]) {
        let Some(d) = blob::read_deformation(body) else { return };
        if Some(d.net) == self.car.net && d.revision == self.dent_revision && !self.dent_ok && self.dent_sent {
            self.dent_ok = true;
            self.say(&format!("dent: the server took it (car {}, revision {})", d.net, d.revision));
        }
    }

    /// C12: a KIND_VEH_HIT for its car (a player broke these on their copy): broken on its own, as a player's game does
    /// (SMASH_VEHICLE_WINDOW, SET_VEHICLE_TYRE_BURST), so its VEHSTATE takes them to everyone.
    pub fn on_veh_hit(&mut self, cl: &mut Client, body: &[u8]) {
        let Some((net, windows, tyres)) = blob::read_veh_hit(body) else { return };
        if Some(net) != self.car.net {
            self.say(&format!("hit: vehicle {net} is not its car"));
            return;
        }
        self.hits = (self.hits.0 | windows, self.hits.1 | tyres);
        let mut parts = PARTS_INTACT;
        parts[3] = self.hits.0;
        parts[2] = self.hits.1;
        let state = VehicleStimulus { parts, flags: 0, flags2: VS2_ENGINE_ON, dirt: None, label: None };
        cl.set_node(net, NODE_VEHSTATE, state.encode());
        self.say(&format!("hit: a player broke windows 0x{windows:02X} tyres 0x{tyres:02X} on its car: its VEHSTATE says windows 0x{:02X} tyres 0x{:02X}", self.hits.0, self.hits.1));
    }

    /// C12, with --hit-cars: every 6 s, a window (and every other time a tyre) of each player's car within 60 m of its
    /// car, told to the server as a player's game tells what it shot (KIND_VEH_HIT): the owner's game breaks it.
    pub fn hit_cars(&mut self, cl: &mut Client, now: u64) {
        if !self.veh_hits_ready || !self.takes_dents() || self.field.is_none() || now.saturating_sub(self.hit_cars_at) < 6000 {
            return;
        }
        self.hit_cars_at = now;
        let at = self.car_pos();
        let near: Vec<(u16, u16)> = cl
            .remotes
            .iter()
            .filter(|(net, r)| r.kind == ENTITY_VEHICLE && r.owner != 0 && Some(**net) != self.car.net)
            .filter_map(|(net, r)| {
                let (_, p) = r.timeline.nth(r.timeline.len().checked_sub(1)?)?;
                let d2 = (p.pos[0] - at[0]).powi(2) + (p.pos[1] - at[1]).powi(2) + (p.pos[2] - at[2]).powi(2);
                (d2 <= 60.0 * 60.0).then_some((*net, r.owner))
            })
            .collect();
        for (net, owner) in near {
            let n = self.hit_count;
            self.hit_count += 1;
            let windows = 1u8 << (n % 4);
            let tyres = if n % 2 == 1 { 1u8 << ((n / 2) % 4) } else { 0 };
            cl.send_blob(blob::KIND_VEH_HIT, &blob::veh_hit(net, windows, tyres));
            self.say(&format!("hit-cars: vehicle {net} (owner {owner}): windows 0x{windows:02X} tyres 0x{tyres:02X}"));
        }
    }

    pub fn placed(&self) -> bool {
        self.field.is_some()
    }


    fn say(&self, what: &str) {
        if !self.quiet { println!("synctest: {} {what}", self.kind.name()); }
    }

    /// Lets its car go (GONE): the server removes it for everyone. A new one is claimed at the next step.
    pub fn release_car(&mut self, cl: &mut Client) {
        if self.claimed {
            cl.release(CAR_LOCAL);
            self.claimed = false;
            self.car.net = None;
            self.hits = (0, 0);
            self.car.model_set = false;
            self.plate_sent = false;
            self.dent_sent = false;
            self.dent_revision = 0;
            self.dent_ok = false;
        }
    }

    /// `synctest:go`: the lanes in front of a player at `origin` facing `heading`; this lane starts over. A car lane
    /// lets its old car go and takes a new one (the resource hides every car on the lanes first, its own too).
    pub fn go(&mut self, cl: &mut Client, id: u16, field: Field, now: u64) {
        if self.kind.is_stunt() {
            self.before_lineup = self.script.at;
        } else if self.last.is_some() && !self.kind.has_car() {
            self.before_lineup = Some(self.pos());
        }
        if self.car.seated {
            self.leave_car(cl, id, now);
        } else if self.script.seated {
            // gunner: out of its driver's car.
            cl.event(id, EVENT_LEAVE_VEHICLE, self.script.ride.to_le_bytes().to_vec(), now);
            cl.set_node(id, NODE_VEHICLE, vehicle(0, 0));
        }
        self.release_car(cl);
        self.field = Some(field);
        self.along = 0.0;
        self.side = 0.0;
        self.car.along = 0.0;
        self.car.speed = 0.0;
        self.heading = heading_of(field.fwd[0], field.fwd[1]);
        self.foot_speed = 0.0;
        self.last = None;
        self.jump_at = 0;
        self.shots = 0;
        self.last_round = None;
        self.reload_shot = None;
        self.vehstate_sent = None;
        self.melee_on = false;
        self.since = now + 1_000;
        let k = self.kind;
        self.script = Script {
            combat_ready: self.script.combat_ready,
            hp: stunts::HEALTHY,
            old_ride: if self.script.ride != 0 { self.script.ride } else { self.script.old_ride },
            at: self.script.at,
            ..Script::default()
        };
        if k.fights() {
            cl.set_node(id, NODE_HEALTH, health(stunts::HEALTHY, false));
        }
        self.step = match k {
            _ if k.is_stunt() => Step::Stand,
            _ if k.stands() => {
                if k == Kind::Jump || k == Kind::Melee {
                    // Facing the player.
                    self.heading = heading_of(-field.fwd[0], -field.fwd[1]);
                }
                self.next_jump = now + 1_000;
                self.melee_at = now + 1_000;
                Step::Stand
            }
            _ if k.has_car() && k != Kind::CarRide => Step::ToDoor,
            Kind::CarRide => {
                self.side = -RIDE_AWAY_M;
                Step::Away { until: now + PAUSE_MS }
            }
            _ => {
                self.next_jump = now + RUNJUMP_EVERY_MS;
                Step::Pause { until: now + PAUSE_MS, to_far: true }
            }
        };
        if k.has_car() && k != Kind::CarRide && !k.is_stunt() {
            // It starts at its door, so it gets in at once.
            self.side = -1.4;
        }
        self.say(&format!("go: lane {} of {}, {:.1} m to the right", self.index + 1, self.lane_count, self.lane_x(field)));
    }

    /// `synctest:stop`: stands (or sits) where it is.
    pub fn stop(&mut self, cl: &mut Client, id: u16, now: u64) {
        if self.melee_on {
            self.melee_on = false;
            cl.event(id, EVENT_MELEE, melee(0, 0, 0, self.pos(), 0), now);
        }
        self.car.speed = 0.0;
        if self.kind.is_stunt() {
            self.script.stopped = true;
            self.say("stopped");
            return;
        }
        if self.kind == Kind::Injured {
            cl.set_node(id, NODE_HEALTH, health(164, false));
        }
        self.step = Step::Idle;
        self.say("stopped");
    }

    fn lane_x(&self, f: Field) -> f32 {
        match stunts::beside_the_lanes(self.kind) {
            Some(x) if !f.alone => f.lane_x(0, self.foot_lanes, self.lane_count) + x,
            _ => f.lane_x(self.index, self.foot_lanes, self.lane_count),
        }
    }

    fn at(&self, f: Field, along: f32) -> [f32; 3] {
        f.at(self.lane_x(f), along)
    }

    fn pos(&self) -> [f32; 3] {
        let Some(f) = self.field else { return [0.0; 3] };
        let mut p = self.at(f, self.along);
        p[0] += f.right[0] * self.side;
        p[1] += f.right[1] * self.side;
        p
    }

    fn car_pos(&self) -> [f32; 3] {
        let Some(f) = self.field else { return [0.0; 3] };
        let mut p = self.at(f, self.car.along);
        p[2] -= CAR_BELOW_PED;
        p
    }

    /// Its car's pitch and roll: park's, standing, tilted as on a slight slope; otherwise flat.
    fn car_rot(&self) -> [f32; 2] {
        if self.kind == Kind::Park && self.car.speed == 0.0 { PARK_TILT } else { [0.0; 2] }
    }

    fn set_motion(&mut self, cl: &mut Client, id: u16, state: u8, bits: u8, car: u16) {
        if self.motion_sent != (state, bits, car) {
            let seat = if car != 0 { -1 } else { 0 };
            cl.set_node(id, NODE_MOTION, motion(state, bits, car, seat));
            self.motion_sent = (state, bits, car);
        }
    }

    fn leave_car(&mut self, cl: &mut Client, id: u16, now: u64) {
        let car = self.car.net.unwrap_or(0);
        cl.event(id, EVENT_LEAVE_VEHICLE, car.to_le_bytes().to_vec(), now);
        cl.set_node(id, NODE_VEHICLE, vehicle(0, 0));
        if car != 0 {
            cl.set_node(car, NODE_CONTROLS, controls(0.0, 0.0, 0.0, 1.0));
        }
        self.car.seated = false;
        self.car.speed = 0.0;
        // At the driver's door: the car's left.
        self.along = self.car.along;
        self.side = -1.4;
    }

    /// The car moves toward `to` (metres along), speeding up and braking in time; true once it stands there.
    fn drive(&mut self, to: f32, dt: f32) -> (f32, f32, bool) {
        let c = &mut self.car;
        let left = to - c.along;
        let dir = left.signum();
        let top = if dir > 0.0 { CAR_TOP } else { CAR_BACK_TOP };
        let v = c.speed.abs();
        let stop_in = v * v / (2.0 * CAR_BRAKE);
        let (throttle, brake);
        let nv = if left.abs() <= stop_in + v * dt {
            // Stopping: the brake going forward, the throttle backing up (the brake there would back it up more).
            (throttle, brake) = if dir > 0.0 { (0.0, 1.0) } else { (1.0, 0.0) };
            (v - CAR_BRAKE * dt).max(0.0)
        } else {
            // Backing up is the brake held, as in the game.
            (throttle, brake) = if dir > 0.0 { (1.0, 0.0) } else { (0.0, 1.0) };
            (v + CAR_ACCEL * dt).min(top)
        };
        c.speed = nv * dir;
        let mv = c.speed * dt;
        if mv.abs() >= left.abs() || (nv == 0.0 && left.abs() < 0.5) {
            c.along = to;
            c.speed = 0.0;
            return (0.0, 0.0, true);
        }
        c.along += mv;
        (throttle, brake, false)
    }

    /// One send (20 a second).
    pub fn step(&mut self, cl: &mut Client, id: u16, now: u64) {
        let Some(f) = self.field else { return };
        let dt = self.last.map_or(0.05, |l| (now.saturating_sub(l) as f32 / 1000.0).min(0.2));
        self.last = Some(now);
        let k = self.kind;

        if k.has_car() {
            if !self.claimed {
                self.claimed = true;
                cl.claim(CAR_LOCAL, ENTITY_VEHICLE);
            }
            if self.car.net.is_none() {
                self.car.net = cl.mine.get(&CAR_LOCAL).copied();
            }
            if let (Some(net), false) = (self.car.net, self.car.model_set) {
                cl.set_node(net, NODE_APPEARANCE, appearance(self.car_model, 0));
                self.car.model_set = true;
            }
            if let (Some(net), true, false) = (self.car.net, self.plates_ready, self.plate_sent) {
                // NODE_PLATE: 0 (the owner says it), then the text. A copy in a game shows it on the plate.
                let mut data = vec![0];
                data.extend_from_slice(self.plate_text().as_bytes());
                cl.set_node(net, NODE_PLATE, data);
                self.plate_sent = true;
            }
            // The dents once it is in its seat (the server checks that the owner is near its car).
            // Sent again every 3 s until the server sends them back (it drops a report from too far, or too early).
            let again = self.dent_sent && !self.dent_ok && now.saturating_sub(self.dent_at) >= 3_000;
            if let (Some(net), true, true) = (self.car.net, self.dents_ready, self.car.seated) {
                if let (Some(shape), true) = (&self.dent, !self.dent_sent || again) {
                    let epoch = cl.owners.get(&net).map_or(0, |o| o.1);
                    if !self.dent_sent {
                        self.dent_revision += 1;
                    }
                    cl.send_blob(blob::KIND_DEFORMATION, &blob::deformation(net, epoch, self.dent_revision, shape));
                    self.dent_sent = true;
                    self.dent_at = now;
                    self.say(&format!("dent: sent on car {net} (revision {})", self.dent_revision));
                }
            }
        }
        if k.is_stunt() {
            self.stunt(cl, id, now, f);
            return;
        }
        let car = self.car.net.unwrap_or(0);
        let lane_h = heading_of(f.fwd[0], f.fwd[1]);
        let mut vel = [0.0f32; 3];
        let mut flags = 0u8;
        let (mut mstate, mut mbits, mut mcar) = (MOTION_IDLE, 0u8, 0u16);
        let mut controls_now: Option<(f32, f32, f32, f32)> = None;
        let mut aim_at: Option<[f32; 3]> = None;
        let mut armed = false;
        // rifle: the weapon in its hand (0: on its back).
        let mut armed_with = 0u64;

        match self.step {
            Step::Idle => {
                if self.car.seated {
                    flags = F_VEHICLE;
                    (mstate, mcar) = (MOTION_VEHICLE, car);
                    controls_now = Some((0.0, 0.0, 0.0, 1.0));
                }
            }
            Step::Pause { until, to_far } => {
                if now + TURN_MS >= until {
                    self.heading = if to_far { lane_h } else { heading_of(-f.fwd[0], -f.fwd[1]) };
                }
                if now >= until {
                    // runjump: its first jump once it runs (the clock ran on through the pause: it jumped from a
                    // standstill on the first step of every leg, a standing jump the copy played as a running one).
                    self.next_jump = now + RUNJUMP_FIRST_MS;
                    self.step = Step::Go { to: if to_far { f.length } else { 0.0 } };
                    self.say(if to_far { "off to the far end" } else { "back to the near end" });
                }
            }
            Step::Go { to } => {
                let dir = (to - self.along).signum();
                let left = (to - self.along).abs();
                // Up to its speed at FOOT_ACCEL, and down to a stop at FOOT_BRAKE by the end of the lane.
                let stop_in = self.foot_speed * self.foot_speed / (2.0 * FOOT_BRAKE);
                self.foot_speed = if left <= stop_in + self.foot_speed * dt {
                    (self.foot_speed - FOOT_BRAKE * dt).max(MIN_FOOT_SPEED)
                } else {
                    (self.foot_speed + FOOT_ACCEL * dt).min(k.speed())
                };
                let speed = self.foot_speed.max(MIN_FOOT_SPEED);
                self.along += dir * speed * dt;
                let (g, m) = k.gait();
                flags = g;
                mstate = m;
                vel = [f.fwd[0] * dir * speed, f.fwd[1] * dir * speed, 0.0];
                self.heading = heading_of(vel[0], vel[1]);
                if (to - self.along) * dir <= 0.0 {
                    self.along = to;
                    self.foot_speed = 0.0;
                    vel = [0.0; 3];
                    (flags, mstate) = (0, MOTION_IDLE);
                    self.step = Step::Pause { until: now + PAUSE_MS, to_far: to <= 0.0 };
                }
                // runjump: only at its running speed, and early enough to land before it starts to brake (a jump 3 m
                // from the end came down after it had stopped: the copy's running jump carried it past the end).
                let land_in = self.foot_speed * JUMP_MS as f32 / 1000.0 + self.foot_speed * self.foot_speed / (2.0 * FOOT_BRAKE);
                if k == Kind::RunJump
                    && now >= self.next_jump
                    && self.jump_at == 0
                    && self.foot_speed >= 0.9 * k.speed()
                    && (to - self.along).abs() > land_in + 1.0
                {
                    self.next_jump = now + RUNJUMP_EVERY_MS;
                    self.jump_at = now;
                    cl.event(id, EVENT_JUMP, vec![], now);
                }
            }
            Step::Stand => match k {
                Kind::Jump => {
                    if now >= self.next_jump {
                        self.next_jump = now + JUMP_EVERY_MS;
                        self.jump_at = now;
                        cl.event(id, EVENT_JUMP, vec![], now);
                    }
                }
                Kind::Shoot => {
                    armed = true;
                    let target = self.at(f, f.length);
                    let target = [target[0], target[1], target[2] + 0.3];
                    aim_at = Some(target);
                    if now >= self.since {
                        if let Some(slot) = shot_slot(now - self.since).filter(|slot| Some(*slot) != self.last_round) {
                            self.last_round = Some(slot);
                            // server_now is the exact timestamp Client::event stamps on this C2 shot.
                            if let Some(t) = cl.server_now(now).filter(|_| cl.id.is_some()) {
                                cl.event(id, EVENT_SHOOT, shot(target), now);
                                if let Some(line) = vimp_proto::action_trace::record("emit", id, t, 0) {
                                    if !self.quiet { println!("{line}"); }
                                }
                                self.say(&format!("stimulus: shot {slot}"));
                            }
                        }
                    }
                }
                Kind::Rifle => {
                    // Its back to the player (facing down its lane), so the rifle on it shows.
                    let (held, aiming, due) = rifle_at(now.saturating_sub(self.since));
                    armed_with = held;
                    if aiming {
                        let target = self.at(f, f.length);
                        aim_at = Some([target[0], target[1], target[2] + 0.3]);
                    }
                    // Exercise the grouped wire path. Skip a missed slot rather than replaying it as a burst.
                    let elapsed = now.saturating_sub(self.since);
                    let phase = elapsed % RIFLE_ROUND_MS;
                    let round = elapsed / RIFLE_ROUND_MS;
                    if let Some(at) = aim_at.filter(|_| due > 0 && phase < RIFLE_FIRE_AT + RIFLE_GROUPS * RIFLE_GROUP_GAP_MS) {
                        let slot = round * RIFLE_GROUPS + (due - 1);
                        if self.last_round != Some(slot) {
                            self.last_round = Some(slot);
                            cl.event(id, EVENT_SHOOT, shot_group(at, RIFLE_GROUP_COUNT), now);
                            self.shots += u32::from(RIFLE_GROUP_COUNT);
                            self.say(&format!("stimulus: rifle group {slot} count {RIFLE_GROUP_COUNT}"));
                        }
                    }
                }
                Kind::Reload => {
                    armed = true;
                    // A round: aims down its lane and fires RELOAD_SHOTS rounds, lowers the pistol, then reloads. A copy
                    // fires a round of its own for each shot, so its clip is no longer full and the game has a reload to
                    // play (with a full clip TASK_RELOAD_WEAPON played nothing: synctest 19-12, "it does nothing").
                    // Missed slots are skipped, not replayed in a burst.
                    let elapsed = now.saturating_sub(self.since);
                    let round = elapsed / RELOAD_ROUND_MS;
                    let t = elapsed % RELOAD_ROUND_MS;
                    if t < RELOAD_LOWER_AT {
                        let target = self.at(f, f.length);
                        aim_at = Some([target[0], target[1], target[2] + 0.3]);
                    }
                    if t >= RELOAD_FIRST_SHOT && t < RELOAD_LOWER_AT {
                        let slot = (t - RELOAD_FIRST_SHOT) / RELOAD_SHOT_GAP_MS;
                        let slot = round * RELOAD_SHOTS + slot;
                        if (t - RELOAD_FIRST_SHOT) / RELOAD_SHOT_GAP_MS < RELOAD_SHOTS && self.reload_shot != Some(slot) {
                            self.reload_shot = Some(slot);
                            if let Some(at) = aim_at {
                                cl.event(id, EVENT_SHOOT, shot(at), now);
                                self.say(&format!("stimulus: shot {slot} before the reload"));
                            }
                        }
                    }
                    if t >= RELOAD_AT && self.last_round != Some(round) {
                        self.last_round = Some(round);
                        cl.event(id, EVENT_RELOAD, PISTOL.to_le_bytes().to_vec(), now);
                        self.say("stimulus: reload");
                    }
                }
                Kind::Teleport => {
                    let round = now.saturating_sub(self.since) / 4_000;
                    if round > 0 && self.last_round != Some(round) {
                        self.last_round = Some(round);
                        self.along = if round % 2 == 0 { 0.0 } else { f.length };
                        let pos = self.pos();
                        let bytes = pos.iter().flat_map(|v| v.to_le_bytes()).collect();
                        cl.event(id, EVENT_TELEPORT, bytes, now);
                        self.say("stimulus: teleport");
                    }
                }
                Kind::Gait | Kind::StopTurn | Kind::Injured => {
                    if now >= self.since {
                        let s = foot_script(k, now - self.since, f.length, f.gap);
                        self.along = s.along;
                        self.side = s.side;
                        let sign = if s.yaw_back { -1.0 } else { 1.0 };
                        self.heading = heading_of(f.fwd[0] * sign, f.fwd[1] * sign);
                        vel = [
                            f.fwd[0] * s.forward_speed + f.right[0] * s.side_speed,
                            f.fwd[1] * s.forward_speed + f.right[1] * s.side_speed,
                            0.0,
                        ];
                        (flags, mstate) = (s.flags, s.motion);
                        if k == Kind::Injured {
                            mbits |= if s.injured { MB_INJURED } else { 0 };
                            cl.set_node(id, NODE_HEALTH, health(if s.injured { 40 } else { 164 }, false));
                        }
                    }
                }
                Kind::Turn => {
                    // Hold each direction for a second while the pose stays at the same position.
                    let quarter = (now.saturating_sub(self.since) / 1_000) % 4;
                    self.heading = as_the_game(lane_h + quarter as f32 * std::f32::consts::FRAC_PI_2);
                }
                Kind::Melee => {
                    if now >= self.melee_at && self.partner != 0 {
                        self.melee_on = !self.melee_on;
                        self.melee_at = now + if self.melee_on { MELEE_ON_MS } else { MELEE_OFF_MS };
                        let p = self.pos();
                        let ahead = [p[0] - f.fwd[0], p[1] - f.fwd[1], p[2]];
                        cl.event(id, EVENT_MELEE, melee(self.melee_on as u8, self.partner, 0, ahead, 0), now);
                    }
                }
                _ => {}
            },
            Step::ToDoor => {
                // To the driver's door (the car's left), then in.
                let want = (self.car.along, -1.4);
                let (dx, ds) = (want.0 - self.along, want.1 - self.side);
                let d = (dx * dx + ds * ds).sqrt();
                let step = WALK_SPEED * dt;
                if d <= step.max(0.05) {
                    (self.along, self.side) = want;
                    self.heading = lane_h;
                    if car != 0 {
                        cl.event(id, EVENT_ENTER_VEHICLE, vehicle(car, -1), now);
                        self.step = Step::GetIn { until: now + GET_IN_MS };
                        self.say("getting in");
                    }
                } else {
                    self.along += dx / d * step;
                    self.side += ds / d * step;
                    let v = [f.fwd[0] * dx / d + f.right[0] * ds / d, f.fwd[1] * dx / d + f.right[1] * ds / d];
                    vel = [v[0] * WALK_SPEED, v[1] * WALK_SPEED, 0.0];
                    self.heading = heading_of(v[0], v[1]);
                    flags = 1;
                    mstate = MOTION_WALK;
                }
            }
            Step::Away { until } => {
                // carride: walking off to the side after getting out, then waiting there.
                if self.side > -RIDE_AWAY_M {
                    self.side = (self.side - WALK_SPEED * dt).max(-RIDE_AWAY_M);
                    vel = [-f.right[0] * WALK_SPEED, -f.right[1] * WALK_SPEED, 0.0];
                    self.heading = heading_of(vel[0], vel[1]);
                    flags = 1;
                    mstate = MOTION_WALK;
                } else {
                    self.heading = heading_of(f.right[0], f.right[1]); // facing its car
                    if now >= until {
                        self.step = Step::ToDoor;
                        self.say("to the car");
                    }
                }
            }
            Step::GetIn { until } => {
                (mstate, mbits, mcar) = (MOTION_IDLE, MB_ENTERING, car);
                if now >= until {
                    cl.set_node(id, NODE_VEHICLE, vehicle(car, -1));
                    self.car.seated = true;
                    if k.parked() {
                        self.since = now + SETTLE_MS;
                        self.step = Step::Parked;
                    } else {
                        // park drives to the other end from where it stands; the others always to the far end.
                        let to = if k == Kind::Park && self.car.along > 0.0 { 0.0 } else { f.length };
                        self.step = Step::Sit { until: now + SETTLE_MS, to };
                    }
                    self.say("in the car");
                }
            }
            Step::Sit { until, to } => {
                flags = F_VEHICLE;
                (mstate, mcar) = (MOTION_VEHICLE, car);
                controls_now = Some((0.0, 0.0, 0.0, 1.0));
                if now >= until {
                    self.step = Step::Drive { to };
                    self.say(if to > 0.0 { "driving to the far end" } else { "backing up" });
                }
            }
            Step::Drive { to } => {
                flags = F_VEHICLE;
                (mstate, mcar) = (MOTION_VEHICLE, car);
                let (t, b, there) = self.drive(to, dt);
                controls_now = Some((0.0, t, b, 0.0));
                if there {
                    if k == Kind::Park || (k == Kind::CarRide && to <= 0.0) {
                        self.step = Step::Leaving { until: now + LEAVING_MS };
                        self.say("leave key (MB_LEAVING)");
                    } else if to > 0.0 {
                        self.step = Step::Sit { until: now + PAUSE_MS, to: 0.0 };
                    } else {
                        self.step = Step::Sit { until: now + PAUSE_MS, to: f.length };
                    }
                }
            }
            Step::Leaving { until } => {
                flags = F_VEHICLE;
                (mstate, mbits, mcar) = (MOTION_VEHICLE, MB_LEAVING, car);
                controls_now = Some((0.0, 0.0, 0.0, 1.0));
                if now >= until {
                    self.leave_car(cl, id, now);
                    // Out: this send is on foot already.
                    (flags, mstate, mbits, mcar, controls_now) = (0, MOTION_IDLE, 0, 0, None);
                    self.step = Step::GetOut { until: now + GET_OUT_MS };
                    self.say("getting out");
                }
            }
            Step::GetOut { until } => {
                self.heading = lane_h;
                if now >= until {
                    let away = if k == Kind::Park { PARK_AWAY_MS } else { 2 * PAUSE_MS };
                    self.step = Step::Away { until: now + away };
                    if k == Kind::Park {
                        self.say("parked: its car stands with no one in it");
                    }
                }
            }
            Step::Parked => {
                flags = F_VEHICLE;
                (mstate, mcar) = (MOTION_VEHICLE, car);
                // The handbrake held, so the copy stays put whatever the wheel does.
                let steer = if k == Kind::Steer { steer_at(now.saturating_sub(self.since)) } else { 0.0 };
                controls_now = Some((steer, 0.0, 0.0, 1.0));
            }
        }

        // The weapon: a pistol for aim (up at the player's chest the whole time) and shoot (up at its target).
        if k == Kind::Aim && self.step != Step::Idle {
            armed = true;
            aim_at = Some([f.origin[0], f.origin[1], f.origin[2] + 0.5]);
        }
        if k == Kind::Rifle {
            // What it carries, its rifle on its back when not in hand (a copy shows a carried weapon there).
            cl.set_node(id, NODE_LOADOUT, loadout(&[ASSAULT_RIFLE as u32]));
        }
        let want = (if armed { PISTOL } else { armed_with }, aim_at.is_some());
        if want != self.weapon_sent || (aim_at.is_some() && now.saturating_sub(self.weapon_at) >= AIM_RESEND_MS) {
            let mut w = weapon(want.0, want.1);
            if let Some(a) = aim_at {
                // A millimetre up and down each time: a node goes only when its bytes change.
                let wiggle = if (now / AIM_RESEND_MS).is_multiple_of(2) { 0.0 } else { 0.001 };
                for v in [a[0], a[1], a[2] + wiggle] {
                    w.extend_from_slice(&v.to_le_bytes());
                }
            }
            cl.set_node(id, NODE_WEAPON, w);
            if k == Kind::Rifle && want.0 != self.weapon_sent.0 && self.weapon_sent.0 != u64::MAX {
                self.say(if want.0 != 0 { "rifle in hand" } else { "rifle on its back" });
            }
            self.weapon_sent = want;
            self.weapon_at = now;
        }

        if k == Kind::Crouch && flags & 3 != 0 {
            flags |= F_DUCK;
            mbits |= MB_DUCK;
        }
        let mut pos = if self.car.seated { let mut p = self.car_pos(); p[2] += CAR_BELOW_PED; p } else { self.pos() };
        if self.car.seated {
            self.heading = lane_h;
            vel = [f.fwd[0] * self.car.speed, f.fwd[1] * self.car.speed, 0.0];
        }
        if self.jump_at > 0 {
            let x = now.saturating_sub(self.jump_at) as f32 / JUMP_MS as f32;
            if x < 1.0 {
                pos[2] += 4.0 * JUMP_HEIGHT * x * (1.0 - x);
                vel[2] = 4.0 * JUMP_HEIGHT * (1.0 - 2.0 * x) / (JUMP_MS as f32 / 1000.0);
                flags |= F_JUMP;
                mstate = MOTION_JUMP;
            } else {
                self.jump_at = 0;
            }
        }
        self.set_motion(cl, id, mstate, mbits, mcar);
        // /synctest moves an already visible bot back to the start in one tick.
        // Mark that discontinuity at the new pose's time, never during a normal leg.
        if let Some(prev) = self.before_lineup.take() {
            if lineup_teleport(prev, pos) {
                cl.event(id, EVENT_TELEPORT, pos.iter().flat_map(|v| v.to_le_bytes()).collect(), now);
            }
        }
        cl.send_move(id, Pose { pos, heading: self.heading, vel, flags, rot: [0.0; 2], spin: None }, now);

        if let Some(net) = self.car.net {
            if let Some((steer, t, b, hb)) = controls_now {
                // Said again every second, as a player's game does (a copy uses them for 2 s after the last): a node
                // goes only when its bytes change, so every other second the handbrake is one step (1/255) off.
                let nudge = if (now / 1000) % 2 == 1 { if hb >= 0.5 { -1.0 / 255.0 } else { 1.0 / 255.0 } } else { 0.0 };
                cl.set_node(net, NODE_CONTROLS, controls(steer, t, b, hb + nudge));
            }
            if k.vehicle_stimulus() && self.car.seated {
                let state = vehicle_stimulus_at(k, now.saturating_sub(self.since), self.step == Step::Parked);
                if self.vehstate_sent != Some(state) {
                    self.vehstate_sent = Some(state);
                    if let Some(label) = state.label {
                        self.say(&format!("stimulus: {label}"));
                    } else {
                        self.say(&describe_siren(state.flags, state.flags2));
                    }
                    cl.set_node(net, NODE_VEHSTATE, state.encode());
                }
            }
            let v = [f.fwd[0] * self.car.speed, f.fwd[1] * self.car.speed, 0.0];
            let pose = Pose { pos: self.car_pos(), heading: lane_h, vel: v, flags: 0, rot: self.car_rot(), spin: None };
            cl.send_vehicle_move(net, pose, now);
        }
    }
}

/// Scripted lanes: a send later than this after the last skips what it should have said in between, no catch-up burst.
const LATE_MS: u64 = 500;
/// gunner: how far behind its driver it sees the car it sits in.
const RIDE_BEHIND_MS: u32 = 250;
/// A scripted lane that starts over further than this from where it was says so (EVENT_TELEPORT): at a car's door even
/// a few metres on foot are the wrong side of it.
const STUNT_LINEUP_M: f32 = 1.0;

impl Lane {
    /// One send of a scripted lane (stunts.rs): where its script has it now, what it holds and does, and what it says at
    /// this moment.
    fn stunt(&mut self, cl: &mut Client, id: u16, now: u64, f: Field) {
        let k = self.kind;
        let was = self.script.elapsed;
        let mut elapsed = now.saturating_sub(self.since);
        if self.script.stopped {
            elapsed = was.unwrap_or(0);
        } else if now >= self.since {
            self.script.elapsed = Some(elapsed);
        }
        let act = stunts::act(k, elapsed, f.length, f.gap);
        let lane_h = heading_of(f.fwd[0], f.fwd[1]);
        // A point of the lane's frame in the world, a direction of it, and a heading.
        let lane = |lane: &Lane, p: [f32; 3]| {
            let mut w = lane.at(f, p[0]);
            for (i, v) in w.iter_mut().take(2).enumerate() {
                *v += f.right[i] * p[1];
            }
            w[2] += p[2];
            w
        };
        let turn = |yaw: f32| as_the_game(lane_h + yaw);
        // How fast, from where the script was one send before; a jump of the script (a teleport) has no speed.
        let before = stunts::act(k, elapsed.saturating_sub(50), f.length, f.gap);
        let speed = |a: [f32; 3], b: [f32; 3]| {
            let v = [(a[0] - b[0]) * 20.0, (a[1] - b[1]) * 20.0, (a[2] - b[2]) * 20.0];
            if self.script.stopped || v.iter().any(|v| v.abs() > 40.0) {
                return [0.0; 3];
            }
            [f.fwd[0] * v[0] + f.right[0] * v[1], f.fwd[1] * v[0] + f.right[1] * v[1], v[2]]
        };
        let mut vel = speed([act.along, act.side, act.up], [before.along, before.side, before.up]);
        let car_vel = match (act.car, before.car) {
            (Some(a), Some(b)) => speed([a.along, a.side, 0.0], [b.along, b.side, 0.0]),
            _ => [0.0; 3],
        };
        if act.seated {
            vel = car_vel;
        } else if before.seated {
            vel = [0.0; 3];
        }
        (self.along, self.side) = (act.along, act.side);
        self.heading = turn(act.yaw);
        let mut pos = lane(self, [act.along, act.side, act.up]);

        // Who rides with its partner is where it sees that car; until it sees one it waits.
        let mut ride = self.car.net.unwrap_or(0);
        if k == Kind::Gunner {
            let driven = |r: &vimp_proto::client::Remote| r.kind == ENTITY_VEHICLE && r.owner == self.partner && !r.timeline.is_empty();
            if !cl.remotes.contains_key(&self.script.old_ride) {
                self.script.old_ride = 0;
            }
            let car = cl.remotes.iter().find(|(net, r)| self.partner != 0 && driven(r) && **net != self.script.old_ride);
            ride = car.map_or(0, |c| *c.0);
            // As a game does: its copy of the car is drawn a moment behind, between the poses it has.
            let shown = cl.server_now(now).map(|t| t.wrapping_sub(RIDE_BEHIND_MS));
            if let Some(p) = car.zip(shown).and_then(|((_, r), t)| r.timeline.at(t)) {
                // At its door (its right), then in the seat: the car's lane is not this one's.
                let out = if act.seated { 0.0 } else { 1.4 };
                pos = [p.pos[0] + p.heading.cos() * out, p.pos[1] + p.heading.sin() * out, p.pos[2] + CAR_BELOW_PED];
                (vel, self.heading) = (p.vel, p.heading);
            } else if let Some(at) = self.script.at.filter(|_| self.partner != 0) {
                // Until then where it is, not for a moment in its own lane.
                pos = at;
            }
        }
        if k == Kind::Gunner && ride != 0 && self.script.ride == 0 {
            // From its own lane to the car's.
            cl.event(id, EVENT_TELEPORT, pos.iter().flat_map(|v| v.to_le_bytes()).collect(), now);
            self.before_lineup = None;
        }
        // Started over somewhere else: said before it gets in, or its copy walks there, round the car.
        if self.before_lineup.take().is_some_and(|prev| moved(prev, pos) > STUNT_LINEUP_M) {
            cl.event(id, EVENT_TELEPORT, pos.iter().flat_map(|v| v.to_le_bytes()).collect(), now);
        }
        self.script.at = Some(pos);
        self.script.ride = if ride != 0 { ride } else { self.script.ride };
        let carless = (k.has_car() || k == Kind::Gunner) && self.script.ride == 0;
        if carless || (k.partner().is_some() && self.partner == 0) {
            // No car to get into yet, or no one to fight: its script waits for them.
            self.since = now;
        }
        let seat: i8 = if k == Kind::Gunner { 0 } else { -1 };

        // In and out of the car: said when its game would say it.
        let entering = act.entering && ride != 0 && !self.script.stopped;
        if entering && !self.script.entering {
            cl.event(id, EVENT_ENTER_VEHICLE, vehicle(ride, seat), now);
            self.say("getting in");
        }
        self.script.entering = entering;
        let seated = act.seated && ride != 0;
        if seated != self.script.seated {
            self.script.seated = seated;
            self.car.seated = seated && k != Kind::Gunner;
            if seated {
                cl.set_node(id, NODE_VEHICLE, vehicle(ride, seat));
                self.say("in the car");
            } else {
                cl.event(id, EVENT_LEAVE_VEHICLE, self.script.ride.to_le_bytes().to_vec(), now);
                cl.set_node(id, NODE_VEHICLE, vehicle(0, 0));
                self.say("out of the car");
            }
        }

        let (mut flags, mut state, mut bits, mut motion_car) = (act.flags, act.motion, act.bits, 0);
        if self.script.stopped && !seated {
            (flags, state, bits) = (0, MOTION_IDLE, 0);
        }
        if entering {
            (bits, motion_car) = (bits | MB_ENTERING, ride);
        } else if seated {
            (flags, state, motion_car) = (F_VEHICLE, MOTION_VEHICLE, ride);
        }
        let mut held = act.held;
        let mut aim = act.aim.map(|p| lane(self, p)).filter(|_| !self.script.stopped);
        if k == Kind::Gunner && aim.is_some() {
            // Out of its window, wherever the car is by now.
            aim = Some([pos[0] + self.heading.cos() * stunts::OUT_M, pos[1] + self.heading.sin() * stunts::OUT_M, pos[2]]);
        }

        // What it was told hurt it: less health, and at none it is dead until DEAD_MS later, then back where it stood.
        for damage in std::mem::take(&mut self.script.hurts) {
            if self.script.dead_until.is_some() {
                continue;
            }
            self.script.hp = (self.script.hp - damage as i16).max(0);
            let dead = self.script.hp == 0;
            if dead {
                self.script.dead_until = Some(now + stunts::DEAD_MS);
                self.say("dead");
            }
            cl.set_node(id, NODE_HEALTH, health(self.script.hp, dead));
        }
        if self.script.dead_until.is_some_and(|t| now >= t) {
            self.script.dead_until = None;
            self.script.hp = stunts::HEALTHY;
            cl.event(id, EVENT_TELEPORT, pos.iter().flat_map(|v| v.to_le_bytes()).collect(), now);
            cl.set_node(id, NODE_HEALTH, health(stunts::HEALTHY, false));
            self.say("alive again");
        }
        if self.script.dead_until.is_some() {
            (flags, state, bits, held, aim) = (0, MOTION_DEAD, 0, 0, None);
        }

        // What it says now: the moments of its script since the last send.
        let round = stunts::round_ms(k);
        let intro = stunts::intro_ms(k);
        let from = was.map_or(elapsed, |w| w + 1).max(elapsed.saturating_sub(LATE_MS));
        if !self.script.stopped && now >= self.since && elapsed >= intro && self.script.dead_until.is_none() {
            // A new round of a fight starts unhurt.
            if k.fights() && k != Kind::Victim && (elapsed - intro) / round != (from.max(intro) - intro) / round {
                self.script.hp = stunts::HEALTHY;
                cl.set_node(id, NODE_HEALTH, health(stunts::HEALTHY, false));
            }
            for (at, cue) in stunts::cues(k) {
                let due = intro + (elapsed - intro) / round * round + at;
                if (from..=elapsed).contains(&due) {
                    self.cue(cl, id, now, cue, pos, aim, &act);
                }
            }
        }

        let want = (held, aim.is_some());
        if want != self.weapon_sent || (aim.is_some() && now.saturating_sub(self.weapon_at) >= AIM_RESEND_MS) {
            let mut w = weapon(want.0, want.1);
            if let Some(a) = aim {
                let wiggle = if (now / AIM_RESEND_MS).is_multiple_of(2) { 0.0 } else { 0.001 };
                for v in [a[0], a[1], a[2] + wiggle] {
                    w.extend_from_slice(&v.to_le_bytes());
                }
            }
            cl.set_node(id, NODE_WEAPON, w);
            (self.weapon_sent, self.weapon_at) = (want, now);
        }
        if self.motion_sent != (state, bits, motion_car) {
            cl.set_node(id, NODE_MOTION, motion(state, bits, motion_car, if motion_car != 0 { seat } else { 0 }));
            self.motion_sent = (state, bits, motion_car);
        }
        cl.send_move(id, Pose { pos, heading: self.heading, vel, flags, rot: [0.0; 2], spin: None }, now);

        if let (Some(net), Some(c), Some(b)) = (self.car.net, act.car, before.car) {
            let nudge = if (now / 1000) % 2 == 1 { if c.handbrake >= 0.5 { -1.0 / 255.0 } else { 1.0 / 255.0 } } else { 0.0 };
            cl.set_node(net, NODE_CONTROLS, controls(c.steer, c.throttle, c.brake, c.handbrake + nudge));
            let mut at = lane(self, [c.along, c.side, 0.0]);
            at[2] -= CAR_BELOW_PED;
            let d = c.yaw - b.yaw;
            let spin = if self.script.stopped || d.abs() > 1.0 { 0.0 } else { d * 20.0 };
            (self.car.along, self.car.speed) = (c.along, car_vel[0].hypot(car_vel[1]));
            let pose = Pose { pos: at, heading: turn(c.yaw), vel: car_vel, flags: 0, rot: [0.0; 2], spin: Some([0.0, 0.0, spin]) };
            cl.send_vehicle_move(net, pose, now);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn cue(&mut self, cl: &mut Client, id: u16, now: u64, cue: Cue, pos: [f32; 3], aim: Option<[f32; 3]>, act: &Act) {
        let Some(f) = self.field else { return };
        // The grenade: thrown from the shoulder, on the ground THROW_S later as far as the lane goes, 12 m at most.
        const THROW_S: f32 = 1.5;
        let far = f.length.min(12.0);
        match cue {
            Cue::Shoot => {
                if let Some(at) = aim {
                    cl.event(id, EVENT_SHOOT, shot(at), now);
                    self.shots += 1;
                }
            }
            Cue::Melee { on, action } => {
                let ahead = [pos[0] - self.heading.sin(), pos[1] + self.heading.cos(), pos[2]];
                cl.event(id, EVENT_MELEE, melee(on as u8, self.partner, act.held, ahead, action), now);
            }
            Cue::Hit { damage, weapon } => {
                if self.script.combat_ready && self.partner != 0 {
                    cl.send_blob(blob::KIND_HIT, &blob::hit(self.partner, damage, weapon));
                    self.say(&format!("hit: {damage} on #{}", self.partner));
                }
            }
            Cue::Throw => {
                let from = [pos[0], pos[1], pos[2] + 0.6];
                let up = (4.9 * THROW_S * THROW_S - 1.6) / THROW_S;
                let v = [f.fwd[0] * far / THROW_S, f.fwd[1] * far / THROW_S, up];
                // The grenade's model in the air (read from the game, 1.0.2.1) and its fall: the flight is seen too.
                let mut d = projectile(stunts::GRENADE as u32, from, v);
                d.extend_from_slice(&0x9E37_9010_EEA1_E48Cu64.to_le_bytes());
                d.extend_from_slice(&(-9.8f32).to_le_bytes());
                cl.event(id, EVENT_PROJECTILE, d, now);
            }
            Cue::Boom => {
                let mut at = self.at(f, far);
                at[2] -= 1.0;
                // Above the ground, not at its level; the game's type 0 is a grenade's blast (client/boom.h).
                at[2] += 0.2;
                cl.event(id, EVENT_EXPLOSION, explosion(at, 0, 0), now);
            }
            Cue::Teleport => {
                cl.event(id, EVENT_TELEPORT, pos.iter().flat_map(|v| v.to_le_bytes()).collect(), now);
            }
        }
        self.say(&format!("stimulus: {cue:?}"));
    }
}

/// `synctest:go`'s numbers: [player, x, y, z, heading (degrees), length, gap] -> the field (None without a place).
pub fn field_from(nums: &[f64]) -> Option<Field> {
    if nums.len() < 4 {
        return None;
    }
    let heading = nums.get(4).copied().unwrap_or(0.0) as f32;
    let length = nums.get(5).copied().unwrap_or(0.0) as f32;
    let gap = nums.get(6).copied().unwrap_or(0.0) as f32;
    let field = Field::new([nums[1] as f32, nums[2] as f32, nums[3] as f32], heading.to_radians(), length, gap);
    Some(Field { alone: nums.get(7).is_some_and(|&v| v != 0.0), ..field })
}

fn moved(prev: [f32; 3], pos: [f32; 3]) -> f32 {
    (pos[0] - prev[0]).hypot(pos[1] - prev[1])
}

fn lineup_teleport(prev: [f32; 3], pos: [f32; 3]) -> bool {
    moved(prev, pos) > 8.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field() -> Field {
        Field::new([100.0, -50.0, 7.0], 0.0, LENGTH_M, GAP_M)
    }

    /// From 0 to 2 pi, whichever way the lanes go.
    #[test]
    fn headings_are_the_games() {
        assert_eq!((as_the_game(-1.0e-9), as_the_game(-0.0)), (0.0, 0.0));
        for i in -8..=8 {
            let a = i as f32 * 0.7;
            let h = heading_of(-a.sin(), a.cos());
            assert!((0.0..std::f32::consts::TAU).contains(&h) && (h.sin() - a.sin()).abs() < 1e-5 && (h.cos() - a.cos()).abs() < 1e-5);
        }
    }

    #[test]
    fn lineup_only_marks_a_discontinuous_restart_once() {
        let mut cl = Client::new("t");
        for kind in [Kind::Run, Kind::Sprint] {
            let mut lane = Lane::selected(kind, 0, 1, 1, 1);
            lane.go(&mut cl, 1, field(), 0);
            assert!(lane.before_lineup.is_none());
            lane.step(&mut cl, 1, 50);
            lane.along = 15.0;
            let old = lane.pos();
            lane.go(&mut cl, 1, field(), 100);
            lane.go(&mut cl, 1, field(), 101);
            assert_eq!(lane.before_lineup, Some(old));
            assert!(lineup_teleport(old, lane.pos()));
            lane.step(&mut cl, 1, 150);
            assert!(lane.before_lineup.is_none());
        }
        assert!(!lineup_teleport([0.0; 3], [8.0, 0.0, 0.0]));
    }

    /// Every lane runs ahead of the player (north for heading 0), side by side, none on another.
    #[test]
    fn lanes_are_side_by_side_in_front() {
        let f = field();
        let x = |i| Lane::new(i, 1).lane_x(f);
        let mut xs: Vec<f32> = (0..LANES.len()).map(x).collect();
        for w in xs.windows(2) {
            assert!(w[1] - w[0] >= GAP_M - 1e-4, "lanes {:?} too close", w);
        }
        xs.sort_by(f32::total_cmp);
        let near = f.at(x(0), 0.0);
        assert!((near[1] - (-50.0 + START_M)).abs() < 1e-3, "the near end is {START_M} m ahead");
        // Heading 0 faces north: the right is east (+x).
        assert!(f.at(x(LANES.len() - 1), 0.0)[0] > 100.0);
        assert!(f.at(x(0), 0.0)[0] < 100.0);
    }

    #[test]
    fn single_lanes_center_and_multi_lanes_use_canonical_order() {
        assert_eq!(select_lanes("shoot").unwrap(), vec![Kind::Shoot]);
        assert_eq!(select_lanes("car, turn, shoot").unwrap(), vec![Kind::Shoot, Kind::Turn, Kind::Car]);
        for name in ["", "shoot,shoot", "shoot,", "Shooting", "melee"] {
            assert!(select_lanes(name).is_err(), "{name:?}");
        }
        assert!(select_lanes("melee,shoot").is_ok());
        for kind in [Kind::Shoot, Kind::Car] {
            let lane = Lane::selected(kind, 0, 1, usize::from(!kind.has_car()), 1);
            assert_eq!(lane.lane_x(field()), 0.0);
        }
    }

    #[test]
    fn repeated_shoot_runs_start_with_the_same_sequence() {
        let f = field();
        let mut cl = Client::new("t");
        let mut lane = Lane::selected(Kind::Shoot, 0, 1, 1, 1);
        for start in [0, 9_350] {
            lane.go(&mut cl, 1, f, start);
            let (mut before, mut emitted) = (None, Vec::new());
            for elapsed in (0..=4_050).step_by(50) {
                lane.step(&mut cl, 1, start + elapsed);
                if lane.last_round != before {
                    emitted.push(elapsed);
                    before = lane.last_round;
                }
            }
            assert_eq!(emitted, [1_000, 1_250, 1_500, 3_500, 3_750, 4_000]);
        }
        assert_eq!(shot_slot(2_000), None);
        assert_eq!(shot_slot(2_550), Some(3));
    }

    #[test]
    fn optional_lanes_have_distinct_repeatable_stimuli() {
        let f = field();
        let mut cl = Client::new("t");
        let mut reload = Lane::selected(Kind::Reload, 0, 1, 1, 1);
        let mut teleport = Lane::selected(Kind::Teleport, 0, 1, 1, 1);
        let mut turn = Lane::selected(Kind::Turn, 0, 1, 1, 1);
        for l in [&mut reload, &mut teleport, &mut turn] {
            l.go(&mut cl, 1, f, 100);
            l.step(&mut cl, 1, 1_100);
        }
        assert_eq!(reload.last_round, None);
        // Aims and fires before it reloads, then lowers the pistol and reloads.
        reload.step(&mut cl, 1, 1_100 + RELOAD_FIRST_SHOT);
        assert_eq!(reload.reload_shot, Some(0));
        assert_eq!(reload.weapon_sent, (PISTOL, true));
        reload.step(&mut cl, 1, 1_100 + RELOAD_FIRST_SHOT + (RELOAD_SHOTS - 1) * RELOAD_SHOT_GAP_MS);
        assert_eq!(reload.reload_shot, Some(RELOAD_SHOTS - 1));
        assert_eq!(reload.last_round, None);
        reload.step(&mut cl, 1, 1_100 + RELOAD_AT);
        assert_eq!(reload.last_round, Some(0));
        assert_eq!(reload.weapon_sent, (PISTOL, false));
        let origin = teleport.pos();
        teleport.step(&mut cl, 1, 5_100);
        assert_eq!(teleport.pos()[1] - origin[1], LENGTH_M);
        teleport.step(&mut cl, 1, 9_100);
        assert_eq!(teleport.pos(), origin);
        let origin = turn.pos();
        turn.step(&mut cl, 1, 2_100);
        assert!((turn.heading - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        assert_eq!(turn.pos(), origin);
    }

    #[test]
    fn gait_steps_and_stops_brake_as_a_player_does() {
        let sample = |kind, t| foot_script(kind, t, LENGTH_M, GAP_M);
        assert_eq!(sample(Kind::Gait, 500).motion, MOTION_WALK);
        assert_eq!(sample(Kind::Gait, 2_000).motion, MOTION_RUN);
        assert_eq!(sample(Kind::Gait, 3_500).motion, MOTION_SPRINT);
        // Braking from the sprint: still a sprint, slowing down, then standing.
        let braking = sample(Kind::Gait, 4_700);
        assert_eq!(braking.motion, MOTION_SPRINT);
        assert!(braking.forward_speed > 0.5 && braking.forward_speed < SPRINT_SPEED);
        assert_eq!(sample(Kind::Gait, 6_500).motion, MOTION_IDLE);
        assert_eq!(sample(Kind::Gait, 6_500).forward_speed, 0.0);
        // Back the same way, from where it stopped, to where it started.
        assert!(sample(Kind::Gait, 7_500).yaw_back && sample(Kind::Gait, 7_500).forward_speed < 0.0);
        assert!(sample(Kind::Gait, 13_900).along.abs() < 0.01);
        assert!(sample(Kind::Gait, 6_900).along <= LENGTH_M);
        // stopturn: no stop at once.
        assert!(sample(Kind::StopTurn, 1_600).forward_speed > 1.0);
        assert_eq!(sample(Kind::StopTurn, 2_499).forward_speed, 0.0);
        assert!(!sample(Kind::StopTurn, 2_600).yaw_back && sample(Kind::StopTurn, 3_000).yaw_back);
        assert!(sample(Kind::StopTurn, 6_500).side_speed > 0.0);
        assert!(sample(Kind::StopTurn, 8_000).side_speed < 0.0);
        assert!(sample(Kind::StopTurn, 9_500).side.abs() < 0.01 && sample(Kind::StopTurn, 9_500).along.abs() < 0.01);
        for kind in [Kind::Gait, Kind::StopTurn, Kind::Injured] {
            let mut previous = sample(kind, 0);
            for t in (50..=28_000).step_by(50) {
                let next = sample(kind, t);
                assert!((next.along - previous.along).abs() <= SPRINT_SPEED * 0.05 + 0.01, "{kind:?} at {t}");
                assert!((next.side - previous.side).abs() <= WALK_SPEED * 0.05 + 0.01, "{kind:?} at {t}");
                if kind != Kind::Injured {
                    // Its speed changes no faster than a player's.
                    let dv = (next.forward_speed - previous.forward_speed).abs() + (next.side_speed - previous.side_speed).abs();
                    assert!(dv <= FOOT_BRAKE * 0.05 + 0.01, "{kind:?} at {t}: {dv}");
                }
                previous = next;
            }
        }
    }

    #[test]
    fn injury_and_engine_toggle_and_reset() {
        let f = field();
        let mut cl = Client::new("t");
        let mut injured = Lane::selected(Kind::Injured, 0, 1, 1, 1);
        injured.go(&mut cl, 1, f, 0);
        injured.step(&mut cl, 1, 1_000);
        assert_eq!(injured.motion_sent, (MOTION_WALK, 0, 0));
        injured.step(&mut cl, 1, 4_000);
        assert_eq!(injured.motion_sent, (MOTION_WALK, MB_INJURED, 0));
        injured.stop(&mut cl, 1, 4_050);
        injured.step(&mut cl, 1, 4_050);
        assert_eq!(injured.motion_sent, (MOTION_IDLE, 0, 0));
        assert_eq!(engine_at(0), (0, VS2_ENGINE_ON));
        assert_eq!(engine_at(3_000), (0, 0));
        assert_eq!(engine_at(6_000), (0, VS2_ENGINE_ON));
    }

    #[test]
    fn vehicle_phase_payloads_are_exact_and_return_to_baseline() {
        let at = |kind, phase| vehicle_stimulus_at(kind, phase * VEHSTAGE_MS, true).encode();
        let where_byte = |kind, phase, i: usize| at(kind, phase)[i];

        for slot in 0..6 {
            assert_eq!(where_byte(Kind::Doors, 2 * slot, 0), 0);
            assert_eq!(where_byte(Kind::Doors, 2 * slot + 1, 0), 1 << slot);
        }
        assert_eq!(at(Kind::Doors, 12), at(Kind::Doors, 0));
        assert_eq!(where_byte(Kind::Lights, 0, 6), VS_LIGHTS_KNOWN);
        assert_eq!(where_byte(Kind::Lights, 1, 6), VS_LIGHTS_KNOWN | VS_LIGHTS);
        assert_eq!(where_byte(Kind::Lights, 2, 6), VS_LIGHTS_KNOWN | VS_LIGHTS | VS_HIGH_BEAMS);
        assert_eq!(&at(Kind::VehHealth, 3)[4..6], &[125, 5]);
        assert_eq!(&at(Kind::VehHealth, 4)[4..6], &[250, 250]);
        assert_eq!(where_byte(Kind::Detach, 1, 1), 1);
        assert_eq!(where_byte(Kind::Detach, 3, 1), 0);
        assert_eq!(&at(Kind::TyreWindow, 1)[2..4], &[1, 0]);
        assert_eq!(&at(Kind::TyreWindow, 2)[2..4], &[1, 1]);
        assert_eq!(&at(Kind::TyreWindow, 4)[2..4], &[0, 0]);
        assert_eq!(&at(Kind::Dirt, 0)[11..], &[VS2_ENGINE_ON | VS2_BODY_KNOWN, 0, 0]);
        assert_eq!(&at(Kind::Dirt, 2)[11..], &[VS2_ENGINE_ON | VS2_BODY_KNOWN, 15, 0]);
        assert_eq!(at(Kind::Dirt, 3), at(Kind::Dirt, 0));
        for kind in [Kind::Doors, Kind::Lights, Kind::VehHealth, Kind::Detach, Kind::TyreWindow, Kind::Dirt] {
            assert_eq!(vehicle_stimulus_at(kind, 99_000, false).encode(), at(kind, 0));
        }
    }

    #[test]
    fn parked_dirt_lane_emits_vehstate_over_existing_transport() {
        use vimp_proto::{Item, Msg};

        let f = field();
        let mut cl = Client::new("t");
        cl.on_datagram(&Msg::Welcome { id: 1, tick_hz: 20, server_ms: 500 }.encode(), 0);
        let mut lane = Lane::selected(Kind::Dirt, 0, 1, 0, 1);
        lane.go(&mut cl, 1, f, 0);
        // The existing claim path supplies an ID; set it directly in this isolated client test.
        cl.mine.insert(CAR_LOCAL, 19);
        lane.step(&mut cl, 1, 50);
        lane.step(&mut cl, 1, 3_050);
        let mut states = Vec::new();
        for now in (3_100..=16_600).step_by(50) {
            lane.step(&mut cl, 1, now);
            for dgram in cl.tick(now) {
                if let Some(Msg::Rel { seq, item }) = Msg::decode(&dgram) {
                    if let Item::Node { net: 19, node: NODE_VEHSTATE, data, .. } = item {
                        states.push(data[12]);
                    }
                    cl.on_datagram(&Msg::Ack { upto: seq, mask: u32::MAX }.encode(), now);
                }
            }
        }
        assert_eq!(states, [0, 7, 15, 0]);
    }

    /// runjump jumps only while it runs at its speed, never on the first step of a leg, and is down again before it
    /// brakes for the end of its lane.
    #[test]
    fn runjump_jumps_only_while_running() {
        let f = field();
        let mut cl = Client::new("t");
        let i = LANES.iter().position(|k| *k == Kind::RunJump).unwrap();
        let mut l = Lane::new(i, 1);
        l.go(&mut cl, 1, f, 0);
        let mut jumps = 0;
        let mut was = 0;
        for s in 1..=3_000u64 {
            l.step(&mut cl, 1, s * 50);
            if l.jump_at > 0 {
                if l.jump_at != was {
                    jumps += 1;
                    was = l.jump_at;
                }
                assert!(matches!(l.step, Step::Go { .. }), "step {s}: in the air while it stands");
                assert!(l.foot_speed >= 0.9 * RUN_SPEED, "step {s}: in the air at {:.2} m/s", l.foot_speed);
            }
        }
        assert!(jumps >= 10, "only {jumps} jumps");
    }

    /// Each lane runs a while, its bot never jumps along the ground faster than it can move (getting in and out of a
    /// car aside), and every lane but the standing ones gets to its far end.
    #[test]
    fn every_lane_runs_and_moves_smoothly() {
        let f = field();
        let mut cl = Client::new("t");
        for i in 0..LANES.len() {
            let mut l = Lane::new(i, 1);
            l.car.net = Some(500);
            l.go(&mut cl, 1, f, 0);
            let mut prev = l.pos();
            let mut far = 0.0f32;
            let mut seated = l.car.seated;
            for s in 1..=3_000u64 {
                l.step(&mut cl, 1, s * 50);
                let p = if l.car.seated { l.car_pos() } else { l.pos() };
                let d = ((p[0] - prev[0]).powi(2) + (p[1] - prev[1]).powi(2)).sqrt();
                let swap = seated != l.car.seated;
                assert!(swap || d <= CAR_TOP * 0.05 + 0.05, "{:?} step {s}: moved {d:.2} m", l.kind);
                seated = l.car.seated;
                prev = p;
                far = far.max(l.along).max(l.car.along);
            }
            let standing = l.kind.stands() || l.kind.parked();
            assert!(standing || far >= f.length - 0.01, "{:?} only got {far:.1} m along", l.kind);
            assert!(!standing || far == 0.0, "{:?} moved off its spot", l.kind);
            assert!(!l.kind.parked() || (l.car.seated && l.step == Step::Parked), "{:?} is not in its seat", l.kind);
        }
    }

    /// On foot it speeds up and slows down as a player does: no step changes its speed by more than a braking step,
    /// and the sprinter still reaches its sprint.
    #[test]
    fn people_speed_up_and_slow_down() {
        let f = field();
        let mut cl = Client::new("t");
        for k in [Kind::Walk, Kind::Run, Kind::Sprint, Kind::Crouch] {
            let mut l = Lane::new(LANES.iter().position(|x| *x == k).unwrap(), 1);
            l.go(&mut cl, 1, f, 0);
            let (mut prev, mut v0, mut top) = (l.along, 0.0f32, 0.0f32);
            for s in 1..=1_200u64 {
                l.step(&mut cl, 1, s * 50);
                let v = (l.along - prev).abs() / 0.05;
                assert!((v - v0).abs() <= 1.0, "{k:?} step {s}: {v0:.2} -> {v:.2} m/s");
                top = top.max(v);
                (prev, v0) = (l.along, v);
            }
            assert!(top >= k.speed() - 0.01, "{k:?} only reached {top:.2} m/s");
        }
    }

    /// carride says it is getting out (MB_LEAVING, still seated) LEAVING_MS before it is out, and only then.
    #[test]
    fn carride_says_it_is_leaving_before_it_is_out() {
        let f = field();
        let mut cl = Client::new("t");
        let mut l = Lane::new(LANES.iter().position(|k| *k == Kind::CarRide).unwrap(), 1);
        l.car.net = Some(7);
        l.go(&mut cl, 1, f, 0);
        let (mut leaving_since, mut outs) = (None, 0);
        let mut seated = false;
        for s in 1..=4_000u64 {
            let now = s * 50;
            l.step(&mut cl, 1, now);
            let leaving = l.motion_sent.1 & MB_LEAVING != 0;
            if leaving {
                assert!(l.car.seated, "step {s}: MB_LEAVING while not seated");
                assert_eq!(l.motion_sent.0, MOTION_VEHICLE);
                leaving_since.get_or_insert(now);
            }
            if seated && !l.car.seated {
                let since = leaving_since.take().expect("out without MB_LEAVING first");
                let held = now - since;
                // Within a send (50 ms) of LEAVING_MS: the step starts on one send and the bit goes on the next.
                assert!((LEAVING_MS - 50..=LEAVING_MS + 50).contains(&held), "MB_LEAVING {held} ms before out");
                assert!(l.car.along < 0.01, "got out at {:.1} m, not the near end", l.car.along);
                outs += 1;
            }
            seated = l.car.seated;
        }
        assert!(outs >= 2, "only {outs} times out");
    }

    /// park: parks at one end, gets out and leaves its car standing (tilted) PARK_AWAY_MS, then drives it to the other
    /// end and parks there; moving, the car is flat.
    #[test]
    fn park_leaves_its_car_standing_tilted_then_takes_it_back() {
        let f = field();
        let mut cl = Client::new("t");
        let mut l = Lane::selected(Kind::Park, 0, 1, 0, 1);
        l.car.net = Some(7);
        l.go(&mut cl, 1, f, 0);
        let (mut parks, mut empty_from, mut longest_empty) = (Vec::new(), None, 0u64);
        let mut seated = false;
        for s in 1..=8_000u64 {
            let now = s * 50;
            l.step(&mut cl, 1, now);
            if l.car.speed != 0.0 {
                assert_eq!(l.car_rot(), [0.0; 2], "step {s}: tilted while moving");
            } else {
                assert_eq!(l.car_rot(), PARK_TILT);
            }
            if seated && !l.car.seated {
                parks.push(l.car.along);
                empty_from = Some(now);
            }
            if !seated && l.car.seated {
                if let Some(t) = empty_from.take() {
                    longest_empty = longest_empty.max(now - t);
                }
            }
            if !l.car.seated && empty_from.is_some() {
                assert_eq!(l.car.speed, 0.0, "step {s}: its empty car moves");
            }
            seated = l.car.seated;
        }
        assert!(parks.len() >= 3, "parked only {} times", parks.len());
        assert!((parks[0] - f.length).abs() < 0.01 && parks[1].abs() < 0.01, "parked at {parks:?}");
        assert!(longest_empty >= PARK_AWAY_MS, "its car stood empty only {longest_empty} ms");
    }

    /// The cars go to the far end and come back backing up (facing the same way all along).
    #[test]
    fn the_car_backs_up() {
        let f = field();
        let mut cl = Client::new("t");
        let mut l = Lane::new(LANES.iter().position(|k| *k == Kind::Car).unwrap(), 1);
        l.car.net = Some(7);
        l.go(&mut cl, 1, f, 0);
        let (mut saw_back, mut top) = (false, 0.0f32);
        for s in 1..=2_000u64 {
            l.step(&mut cl, 1, s * 50);
            saw_back |= l.car.speed < -1.0;
            top = top.max(l.car.speed);
            assert!(l.car.speed >= -CAR_BACK_TOP - 1e-3 && l.car.speed <= CAR_TOP + 1e-3);
            assert!(l.car.along >= -0.01 && l.car.along <= f.length + 0.01, "car at {:.2}", l.car.along);
        }
        assert!(saw_back && top > 5.0, "backing up {saw_back}, top {top:.1} m/s");
    }

    #[test]
    fn go_arguments() {
        let f = field_from(&[3.0, 1.0, 2.0, 3.0, 90.0, 30.0, 4.0]).unwrap();
        assert_eq!(f.length, 30.0);
        assert_eq!(f.gap, 4.0);
        // 90 degrees: facing west.
        assert!((f.fwd[0] + 1.0).abs() < 1e-4 && f.fwd[1].abs() < 1e-4);
        assert!(!f.alone && f.lane_x(3, 10, 12) != 0.0);
        let sea = field_from(&[3.0, 1.0, 2.0, 3.0, 90.0, 30.0, 4.0, 1.0]).unwrap();
        assert_eq!((sea.lane_x(3, 10, 12), sea.lane_x(11, 10, 12), sea.lane_x(1, 0, 4)), (0.0, 0.0, 0.0));
        let d = field_from(&[3.0, 1.0, 2.0, 3.0]).unwrap();
        assert_eq!((d.length, d.gap), (LENGTH_M, GAP_M));
        assert!(field_from(&[3.0]).is_none());
    }

    #[test]
    fn names() {
        assert_eq!(bot_name(Kind::RunJump), "sync-runjump");
        assert_eq!(bot_name(Kind::Ambulance), "sync-ambulance");
        assert_eq!(LANES.len(), 15);
    }

    /// The rifle goes from its back to its hand, is aimed and fired, lowered and put back, every round.
    #[test]
    fn rifle_round() {
        assert_eq!(rifle_at(0), (0, false, 0));
        assert_eq!(rifle_at(RIFLE_DRAW_AT), (ASSAULT_RIFLE, false, 0));
        assert_eq!(rifle_at(RIFLE_AIM_AT), (ASSAULT_RIFLE, true, 0));
        assert_eq!(rifle_at(RIFLE_FIRE_AT), (ASSAULT_RIFLE, true, 1));
        assert_eq!(rifle_at(RIFLE_LOWER_AT - 1), (ASSAULT_RIFLE, true, RIFLE_GROUPS));
        assert_eq!(rifle_at(RIFLE_LOWER_AT), (ASSAULT_RIFLE, false, RIFLE_GROUPS));
        assert_eq!(rifle_at(RIFLE_HOLSTER_AT), (0, false, RIFLE_GROUPS));
        assert_eq!(rifle_at(RIFLE_ROUND_MS + RIFLE_DRAW_AT), (ASSAULT_RIFLE, false, 0));
        // The item hash is joaat("WEAPONSPEC_AUTORIFLE_ASSAULT_DEFAULT").
        assert_eq!(loadout(&[ASSAULT_RIFLE as u32]), vec![1, 1, 0, 0, 0x6D, 0xE6, 0xD5, 0x5D]);

        // In a run: every round's shots go, all while it aims.
        let f = field();
        let mut cl = Client::new("t");
        let mut l = Lane::new(LANES.iter().position(|k| *k == Kind::Rifle).unwrap(), 1);
        l.go(&mut cl, 1, f, 0);
        for s in 1..=(3 * RIFLE_ROUND_MS + 1_000) / 50 {
            l.step(&mut cl, 1, s * 50);
        }
        assert_eq!(l.shots as u64, 3 * RIFLE_GROUPS * u64::from(RIFLE_GROUP_COUNT));
        let target = [1.0, 2.0, 3.0];
        let payload = shot_group(target, RIFLE_GROUP_COUNT);
        assert_eq!(payload.len(), 13);
        assert_eq!(vimp_proto::read_shot(&payload), Some(target));
        assert_eq!(payload[12], 3);
    }

    #[test]
    fn rifle_transmits_counted_groups_and_does_not_replay_missed_slots() {
        use vimp_proto::{Item, Msg};

        let mut cl = Client::new("rifle-test");
        cl.on_datagram(&Msg::Welcome { id: 1, tick_hz: 20, server_ms: 500 }.encode(), 0);
        let mut lane = Lane::selected(Kind::Rifle, 0, 1, 0, 1);
        lane.go(&mut cl, 1, field(), 0);
        let mut counts = Vec::new();
        for elapsed in [0, 3_000, 4_500, 5_200, 5_250, 5_350, 5_400, 7_000, 10_000, 15_350, 15_700] {
            // go() schedules its own lead-in; use relative test phases.
            let now = lane.since + elapsed;
            lane.step(&mut cl, 1, now);
            for dgram in cl.tick(now) {
                if let Some(Msg::Rel { seq, item }) = Msg::decode(&dgram) {
                    if let Item::Event { net: 1, event: EVENT_SHOOT, data, .. } = item {
                        assert_eq!(data.len(), 13);
                        assert!(vimp_proto::read_shot(&data).unwrap().iter().all(|p| p.is_finite()));
                        counts.push(data[12]);
                    }
                    cl.on_datagram(&Msg::Ack { upto: seq, mask: u32::MAX }.encode(), now);
                }
            }
        }
        assert_eq!(counts, [3, 3, 3, 3]);  // two groups sent in each round; missed groups are not replayed
    }

    /// The wheel goes all the way left, then all the way right, and back to straight, a step at a time.
    #[test]
    fn steer_round() {
        let v: Vec<f32> = (0..STEER_ROUND_MS / 50).map(|i| steer_at(i * 50)).collect();
        assert_eq!(v[0], 0.0);
        assert!(v.iter().any(|s| *s == -1.0) && v.iter().any(|s| *s == 1.0));
        let first_left = v.iter().position(|s| *s == -1.0).unwrap();
        let first_right = v.iter().position(|s| *s == 1.0).unwrap();
        assert!(first_left < first_right, "left first");
        assert_eq!(*v.last().unwrap(), 0.0);
        for w in v.windows(2) {
            assert!((w[1] - w[0]).abs() <= STEER_OUT * 0.1 + 1e-4, "the wheel jumped {} -> {}", w[0], w[1]);
        }
        // A tap turns the wheel part of the way only.
        let tap = steer_at(1_300);
        assert!(tap < -0.3 && tap > -0.9, "{tap}");
    }

    /// The hazards car shows the left indicator, the right one and both, with a pause between.
    #[test]
    fn hazards_round() {
        let all: Vec<u8> = (0..HAZARDS_ROUND_MS / 50).map(|i| hazards_at(i * 50).0).collect();
        let both = VS_INDICATOR_LEFT | VS_INDICATOR_RIGHT;
        let mut seen = vec![];
        for f in &all {
            if seen.last() != Some(f) {
                seen.push(*f);
            }
        }
        assert_eq!(seen, vec![VS_INDICATOR_LEFT, 0, VS_INDICATOR_RIGHT, 0, both, 0]);
        assert!((0..HAZARDS_ROUND_MS).step_by(50).all(|t| hazards_at(t).1 == VS2_ENGINE_ON));
        assert_eq!(describe_siren(both, VS2_ENGINE_ON), "on: engine, hazards");
    }

    /// The ambulance's round has the siren lights alone, then with sound, the horn, the hazards and the high beams,
    /// with its headlights and engine on all along.
    #[test]
    fn ambulance_round() {
        let all: Vec<(u8, u8)> = (0..SIREN_ROUND_MS / 50).map(|i| siren_at(i * 50)).collect();
        assert!(all.iter().all(|(f, f2)| f & VS_LIGHTS_KNOWN != 0 && f & VS_LIGHTS != 0 && f2 & VS2_ENGINE_ON != 0));
        assert!(all.iter().any(|(f, f2)| f & VS_SIREN != 0 && f2 & VS2_SIREN_AUDIO == 0));
        assert!(all.iter().any(|(f, f2)| f & VS_SIREN != 0 && f2 & VS2_SIREN_AUDIO != 0));
        assert!(all.iter().all(|(f, f2)| f2 & VS2_SIREN_AUDIO == 0 || f & VS_SIREN != 0), "sound only with the lights");
        let honks = all.windows(2).filter(|w| w[0].1 & VS2_HORN == 0 && w[1].1 & VS2_HORN != 0).count();
        assert_eq!(honks, 3);
        assert!(all.iter().any(|(f, _)| f & (VS_INDICATOR_LEFT | VS_INDICATOR_RIGHT) == VS_INDICATOR_LEFT | VS_INDICATOR_RIGHT));
        assert!(all.iter().any(|(f, _)| f & VS_HIGH_BEAMS != 0));
        // 11 bytes and flags2 (the client reads flags2 after the 11).
        let d = vehicle_stimulus_at(Kind::Ambulance, 5_000, true).encode();
        assert_eq!(d.len(), 12);
        assert_eq!((d[4], d[5], d[6], d[11]), (250, 250, 74, 12));
        // Its car is an ambulance, the others' the one given.
        let i = LANES.iter().position(|k| *k == Kind::Ambulance).unwrap();
        assert_eq!(Lane::new(i, 1).car_model, AMBULANCE);
        assert_eq!(Lane::new(i - 1, 1).car_model, 1);
    }

    #[test]
    fn a_dent_comes_as_hex_and_names_its_model() {
        let mut shape = b"VDF1".to_vec();
        shape.extend_from_slice(&1794606036u32.to_le_bytes());
        shape.extend_from_slice(&0xAB8A_9425_D879_B1C4u64.to_le_bytes());
        shape.extend_from_slice(&[0; 8]);
        let hex: String = shape.iter().map(|b| format!("{b:02X}")).collect();
        // msgpack: an array of one str8.
        let mut args = vec![0x91, 0xd9, hex.len() as u8];
        args.extend_from_slice(hex.as_bytes());
        let back = first_hex(&args).unwrap();
        assert_eq!(back, shape);
        assert_eq!(dent_model(&back), Some(0xAB8A_9425_D879_B1C4));
        assert_eq!(first_hex(&[0x91, 0xa3, b'A', b'B', b'C']), None, "odd length");
        assert_eq!(first_hex(&[0x91, 0xa2, b'G', b'0']), None, "not hex");
        assert_eq!(dent_model(b"VDF2...................."), None);
    }

    #[test]
    fn plates_name_the_lane_and_only_the_car_lane_takes_dents() {
        let car = LANES.iter().position(|k| *k == Kind::Car).unwrap();
        let lane = Lane::new(car, 1);
        assert_eq!(lane.plate_text(), format!("SYNC {:02}", car + 1));
        assert!(lane.plate_text().len() <= 8 && vimp_proto::Plate::pinned(&lane.plate_text()).is_some());
        assert!(lane.takes_dents());
        assert!(!Lane::new(car + 1, 1).takes_dents());
    }
}
