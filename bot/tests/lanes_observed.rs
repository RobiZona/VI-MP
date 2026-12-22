//! Every `--synctest` lane, played against the real server in memory over a simulated network, and judged by an
//! observer that is a client like any player's (judge.rs). No game, no sockets: what this cannot see is what the game
//! draws from what arrives.

use std::collections::BTreeMap;
use std::net::SocketAddr;

use vimp_bot::judge::{Watch, WATCH_MS};
use vimp_bot::synctest::{available_lanes, bot_name, Field, Kind, Lane, GAP_M, LENGTH_M};
use vimp_proto::client::Client;
use vimp_proto::sim::{Conditions, SimNet};
use vimp_proto::{appearance, blob, Item, Msg, Pose, NODE_APPEARANCE};
use vimp_server::{Config, Core};

const SERVER: usize = 0;
const CAR: u64 = 0xAB8A_9425_D879_B1C4;

fn addr(node: usize) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 10_000 + node as u16))
}

/// What one bot really said, read from its own datagrams.
#[derive(Default)]
struct Said {
    /// Reliable items by their number: one sent again is the same one.
    items: BTreeMap<u32, Item>,
    /// By entity and time; two have the same time when the shared clock was set back between them.
    poses: BTreeMap<(u16, u32), Vec<Pose>>,
}

impl Said {
    fn note(&mut self, datagram: &[u8]) {
        let inner = Msg::unwrap_token(datagram).map(|t| t.1);
        match Msg::decode(inner.as_deref().unwrap_or(datagram)) {
            Some(Msg::Rel { seq, item }) => {
                self.items.insert(seq, item);
            }
            Some(Msg::RelBatch { items, .. }) => self.items.extend(items),
            Some(Msg::Move { net, t, pose, .. }) => {
                self.poses.entry((net, t)).or_default().push(pose);
            }
            _ => {}
        }
    }

    fn events(&self, of: u16, until: u32) -> Vec<(u32, u8, Vec<u8>)> {
        let events = self.items.values().filter_map(|i| match i {
            Item::Event { net, t, event, data } if *net == of && *t <= until => Some((*t, *event, data.clone())),
            _ => None,
        });
        events.collect()
    }

    /// The newest data of each node it said, by (entity, node).
    fn nodes(&self) -> BTreeMap<(u16, u8), Vec<u8>> {
        let nodes = self.items.values().filter_map(|i| match i {
            Item::Node { net, node, data, .. } => Some(((*net, *node), data.clone())),
            _ => None,
        });
        nodes.collect()
    }
}

/// A server, one bot per lane, and observers.
struct Show {
    core: Core,
    net: SimNet,
    now: u64,
    cl: Vec<Client>,
    lanes: Vec<Lane>,
    said: Vec<Said>,
    watch: Vec<Watch>,
    field: Field,
    /// Drop everything both ways.
    dark: bool,
    playing: bool,
    /// The bots say nothing new: what they said is all still to be delivered.
    silent: bool,
    as_games: bool,
}

impl Show {
    /// `as_games`: over the transport games negotiate (batches, small poses, tokens), not the plain one that
    /// older clients and vimp-bot speak.
    fn new(kinds: &[Kind], cond: Conditions, seed: u64, as_games: bool) -> Show {
        let foot = kinds.iter().filter(|k| !k.has_car()).count();
        let mut s = Show {
            core: Core::new(Config { max: 64, ..Config::default() }),
            net: SimNet::new(cond, seed),
            now: 0,
            cl: Vec::new(),
            lanes: Vec::new(),
            said: Vec::new(),
            watch: Vec::new(),
            field: Field::new([100.0, -50.0, 7.0], 0.4, LENGTH_M, GAP_M),
            dark: false,
            playing: false,
            silent: false,
            as_games,
        };
        for (i, k) in kinds.iter().enumerate() {
            let at = s.join(&bot_name(*k));
            assert_eq!(at, i);
            let mut lane = Lane::selected(*k, i, kinds.len(), foot, CAR);
            lane.quiet = true;
            let id = s.cl[i].id.unwrap();
            s.cl[i].set_node(id, NODE_APPEARANCE, appearance(1, 0));
            s.cl[i].send_blob(blob::KIND_HELLO_PLATES, &[]);
            lane.hello(&mut s.cl[i]);
            s.lanes.push(lane);
        }
        s
    }

    fn local(&self, i: usize) -> u64 {
        self.now + 1_000_000 * (i as u64 + 1) + 37
    }

    fn join(&mut self, name: &str) -> usize {
        self.cl.push(Client::new(name));
        self.said.push(Said::default());
        let i = self.cl.len() - 1;
        for _ in 0..3_000 {
            if self.cl[i].id.is_some() {
                if self.as_games {
                    self.cl[i].set_rto(true, true);
                    self.cl[i].hello_net(blob::NET_BATCH | blob::NET_QUANT | blob::NET_TOKEN | blob::NET_PLAYER_BASELINE);
                }
                return i;
            }
            self.frame();
        }
        panic!("{name} was never welcomed");
    }

    /// One more player, who only looks from where the lanes start.
    fn observer(&mut self, name: &str) -> usize {
        let i = self.join(name);
        self.cl[i].send_blob(blob::KIND_HELLO_PLATES, &[]);
        self.watch.push(Watch { clean: self.net.cond.loss == 0.0, ..Watch::default() });
        self.watch.len() - 1
    }

    fn frame(&mut self) {
        let now = self.now;
        for (from, to, b) in self.net.deliver(now) {
            if self.dark {
                continue;
            }
            if to == SERVER {
                self.core.on_datagram(addr(from), &b, now);
            } else {
                let l = self.local(to - 1);
                self.cl[to - 1].on_datagram(&b, l);
            }
        }
        self.core.poll(now);
        if now % 50 == 0 {
            self.core.step(now);
        }
        for (a, b) in self.core.take_out() {
            self.net.send(now, SERVER, (a.port() - 10_000) as usize, b);
        }
        let bots = self.lanes.len();
        for i in 0..self.cl.len() {
            let l = self.local(i);
            if let Some(id) = self.cl[i].id {
                if i >= bots {
                    let w = &mut self.watch;
                    if let Some(w) = w.get_mut(i - bots) {
                        w.look(&mut self.cl[i], l);
                    }
                    if now % 50 == 0 && self.playing {
                        let foot = self.lanes.iter().filter(|l| !l.kind.has_car()).count();
                        let pose = Pose { pos: self.field.middle(foot, bots), ..Pose::default() };
                        self.cl[i].send_move(id, pose, l);
                    }
                } else if now % 50 == 0 {
                    for (kind, body) in std::mem::take(&mut self.cl[i].blobs) {
                        if kind == blob::KIND_HELLO_PLATES {
                            self.lanes[i].plates_ready = true;
                        }
                        self.lanes[i].on_blob(kind, &body);
                    }
                    self.cl[i].events.clear();
                    self.lanes[i].find_partner(&self.cl[i], None);
                    if !self.silent {
                        self.lanes[i].step(&mut self.cl[i], id, l);
                    }
                }
            }
            for b in self.cl[i].tick(l) {
                self.said[i].note(&b);
                self.net.send(now, i + 1, SERVER, b);
            }
        }
        self.now += 10;
    }

    fn run(&mut self, ms: u64) {
        let end = self.now + ms;
        while self.now < end {
            self.frame();
        }
    }

    /// Everyone to the start, as `synctest:go` does it.
    fn go(&mut self) {
        self.playing = true;
        // Everyone has seen everyone by the time a player says /synctest.
        self.run(3_000);
        for i in 0..self.lanes.len() {
            let (l, id) = (self.local(i), self.cl[i].id.unwrap());
            self.lanes[i].go(&mut self.cl[i], id, self.field, l);
        }
    }

    fn assert_passes(&self, w: usize, kinds: &[Kind], what: &str) {
        let bad: Vec<String> = self.watch[w]
            .report(kinds)
            .into_iter()
            .filter(|v| !v.problems.is_empty())
            .map(|v| format!("  {}: {}", v.kind.name(), v.problems.join("; ")))
            .collect();
        assert!(bad.is_empty(), "{what}:\n{}", bad.join("\n"));
    }

    /// What observer `w` has against what the bots said: every event once, in order, byte for byte and at its time; the
    /// state everyone ended in; and no pose that was never sent.
    fn assert_true_to_the_bots(&self, w: usize, what: &str) {
        for (i, lane) in self.lanes.iter().enumerate() {
            let (name, id) = (lane.kind.name(), self.cl[i].id.unwrap());
            let seen = self.watch[w].seen.get(&id).unwrap_or_else(|| panic!("{what}: {name} was never seen"));
            // The last moments may still be on their way.
            let until = self.watch[w].last.saturating_sub(2_500);
            let got: Vec<_> = seen.events.iter().filter(|e| e.0 <= until).cloned().collect();
            let mut said = self.said[i].events(id, until);
            if self.net.cond.loss > 0.0 {
                // What it did before the observer was told it exists is not told later: its state says the rest.
                let known = seen.nodes.values().flatten().map(|n| n.0).min().unwrap_or(0);
                said.retain(|e| e.0 >= known || got.contains(e));
            }
            assert_eq!(got, said, "{what}: {name}: events");
            for ((net, t), sent) in &self.said[i].poses {
                let Some(p) = self.watch[w].seen.get(net).and_then(|s| s.poses.get(t)) else { continue };
                let turned = |s: &Pose| (p.heading - s.heading).sin().abs() < 0.01 && (p.heading - s.heading).cos() > 0.0;
                let same = |s: &Pose| {
                    s.flags == p.flags
                        && turned(s)
                        && (0..3).all(|k| (p.pos[k] - s.pos[k]).abs() < 0.05 && (p.vel[k] - s.vel[k]).abs() < 0.05)
                        && (0..2).all(|k| (p.rot[k] - s.rot[k]).abs() < 0.01)
                };
                assert!(sent.iter().any(same), "{what}: {name}: the pose at {t} came as {p:?}, sent as {sent:?}");
            }
            let known: usize = self.watch[w].seen.iter().filter(|(n, s)| **n == id || s.owner == id).map(|(n, s)| s.poses.keys().filter(|t| !self.said[i].poses.contains_key(&(*n, **t))).count()).sum();
            assert_eq!(known, 0, "{what}: {name}: poses it never sent");
        }
    }

    /// Every bot stands still for a while: then everyone has to agree on the state it ended in.
    fn assert_settles(&mut self, observers: &[usize], what: &str) {
        for i in 0..self.lanes.len() {
            let (l, id) = (self.local(i), self.cl[i].id.unwrap());
            self.lanes[i].stop(&mut self.cl[i], id, l);
        }
        self.run(1_000);
        self.silent = true;
        self.run(5_000);
        let bots = self.lanes.len();
        for (i, lane) in self.lanes.iter().enumerate() {
            for ((net, node), data) in self.said[i].nodes() {
                for w in observers {
                    let r = self.cl[bots + w].remotes.get(&net);
                    if r.is_none() && Some(net) != self.cl[i].id {
                        continue; // a car it let go
                    }
                    let got = r.and_then(|r| r.nodes.get(&node)).map(|n| n.1.clone());
                    assert_eq!(got.as_ref(), Some(&data), "{what}: {}: node {node} of {net} for observer {w}", lane.kind.name());
                }
            }
        }
    }
}

fn all() -> Vec<Kind> {
    available_lanes().collect()
}

/// Every lane, with nothing lost: each does what it sets out to do, as an observer sees it.
#[test]
fn every_lane_is_seen_as_it_is() {
    let kinds = all();
    for (as_games, what) in [(false, "a clean network"), (true, "a clean network, as games talk")] {
        let mut s = Show::new(&kinds, Conditions { delay_ms: 30, ..Conditions::PERFECT }, 1, as_games);
        let w = s.observer("Ana");
        s.go();
        s.run(WATCH_MS);
        s.assert_passes(w, &kinds, what);
        s.assert_true_to_the_bots(w, what);
        s.assert_settles(&[w], what);
    }
}

/// The networks to try: three, or `VIMP_SEEDS=100-160` for more of them.
fn seeds() -> std::ops::Range<u64> {
    let Ok(text) = std::env::var("VIMP_SEEDS") else { return 1..4 };
    let (from, to) = text.split_once('-').expect("VIMP_SEEDS=from-to");
    from.parse().expect("a number")..to.parse().expect("a number")
}

/// The same over a network that loses 30 %, sends some twice and in the wrong order.
#[test]
fn every_lane_survives_a_bad_network() {
    let kinds = all();
    for seed in seeds() {
        let as_games = seed % 2 == 0;
        let what = format!("30 % loss, seed {seed}{}", if as_games { ", as games talk" } else { "" });
        let mut s = Show::new(&kinds, Conditions::bad(0.30), seed, as_games);
        let w = s.observer("Ana");
        s.go();
        s.run(WATCH_MS);
        s.assert_passes(w, &kinds, &what);
        s.assert_true_to_the_bots(w, &what);
        s.assert_settles(&[w], &what);
    }
}

/// Who joins in the middle of it all gets everyone's state as it is, nothing of what happened before, and then sees
/// what everyone else sees.
#[test]
fn a_late_joiner_sees_the_same() {
    let kinds = all();
    for (cond, what) in [(Conditions { delay_ms: 30, ..Conditions::PERFECT }, "a clean network"), (Conditions::bad(0.30), "30 % loss")] {
        let mut s = Show::new(&kinds, cond, 5, true);
        let ana = s.observer("Ana");
        s.go();
        s.run(17_300);
        let joined = s.watch[ana].last;
        let beto = s.observer("Beto");
        s.run(20_000);
        for (i, lane) in s.lanes.iter().enumerate() {
            let (id, name) = (s.cl[i].id.unwrap(), lane.kind.name());
            // One said just before may still be on its way to the server when Beto comes in.
            let on_its_way = if cond.loss > 0.0 { 500 } else { 0 };
            let old = s.watch[beto].seen[&id].events.iter().find(|e| e.0 + on_its_way < joined);
            assert!(old.is_none(), "{what}: {name}: Beto is told of {old:?}, before joining at {joined}");
            // From a while after joining on, both have the same events.
            let (from, until) = (joined + 5_000, s.watch[ana].last - 2_500);
            let of = |w: usize| s.watch[w].seen[&id].events.iter().filter(|e| (from..until).contains(&e.0)).cloned().collect::<Vec<_>>();
            assert_eq!(of(ana), of(beto), "{what}: {name}");
        }
        s.assert_settles(&[ana, beto], what);
    }
}

/// Nothing gets through for two seconds, for anyone: afterwards nothing is missing and nothing came twice.
#[test]
fn an_outage_loses_nothing() {
    let kinds = all();
    let mut s = Show::new(&kinds, Conditions { delay_ms: 30, ..Conditions::PERFECT }, 9, true);
    let w = s.observer("Ana");
    s.go();
    for _ in 0..3 {
        s.run(9_000);
        s.dark = true;
        s.run(2_000);
        s.dark = false;
    }
    s.run(9_000);
    s.assert_true_to_the_bots(w, "outages");
    s.assert_settles(&[w], "outages");
}

/// What a game would draw a moment behind (`Timeline::at`) stays close to where the bots really were, for every lane.
#[test]
fn what_is_drawn_follows_the_bots() {
    let kinds = all();
    // (network, how far behind it is drawn, the farthest it may be off nearly always)
    for (cond, behind, most, what) in
        [(Conditions { delay_ms: 30, ..Conditions::PERFECT }, 150u32, 0.15f32, "a clean network"), (Conditions::bad(0.10), 300, 0.45, "10 % loss")]
    {
        let mut s = Show::new(&kinds, cond, 3, true);
        let w = s.observer("Ana");
        s.go();
        let me = kinds.len() + w;
        let mut drawn: BTreeMap<u16, Vec<(u32, [f32; 3])>> = BTreeMap::new();
        for _ in 0..3_000 {
            s.frame();
            let Some(t) = s.cl[me].server_now(s.local(me)).map(|t| t.saturating_sub(behind)) else { continue };
            for (net, r) in &s.cl[me].remotes {
                if let Some(p) = r.timeline.at(t) {
                    drawn.entry(*net).or_default().push((t, p.pos));
                }
            }
        }
        for (i, lane) in s.lanes.iter().enumerate() {
            let id = s.cl[i].id.unwrap();
            let truth: BTreeMap<u32, [f32; 3]> = s.said[i].poses.iter().filter(|p| p.0 .0 == id).map(|(k, v)| (k.1, v[0].pos)).collect();
            let jumps: Vec<u32> = s.said[i].events(id, u32::MAX).iter().filter(|e| matches!(e.1, vimp_proto::EVENT_TELEPORT | vimp_proto::EVENT_LEAVE_VEHICLE)).map(|e| e.0).collect();
            let mut off: Vec<f32> = Vec::new();
            for (t, p) in &drawn[&id] {
                let (Some(a), Some(b)) = (truth.range(..=t).next_back(), truth.range(t..).next()) else { continue };
                // Not around a jump, where two places are both true.
                if b.0 - a.0 > 80 || jumps.iter().any(|j| j + 600 > *t && t + 600 > *j) {
                    continue;
                }
                let f = if b.0 == a.0 { 0.0 } else { (t - a.0) as f32 / (b.0 - a.0) as f32 };
                off.push((0..3).map(|k| (a.1[k] + (b.1[k] - a.1[k]) * f - p[k]).powi(2)).sum::<f32>().sqrt());
            }
            assert!(off.len() > 500, "{what}: {}: only {} looks", lane.kind.name(), off.len());
            off.sort_by(f32::total_cmp);
            let p99 = off[off.len() * 99 / 100];
            assert!(p99 <= most, "{what}: {} is drawn {p99:.2} m off", lane.kind.name());
        }
    }
}

/// The judge is worth something only if it notices what is missing: each way of losing a part of what arrives has to
/// fail the lanes that need it.
#[test]
fn the_judge_notices_what_is_missing() {
    use vimp_bot::judge::Seen;
    use vimp_proto::*;
    let kinds = all();
    let mut s = Show::new(&kinds, Conditions { delay_ms: 30, ..Conditions::PERFECT }, 1, false);
    let w = s.observer("Ana");
    s.go();
    s.run(WATCH_MS);
    let failing = |spoil: &dyn Fn(&mut Seen)| -> Vec<&str> {
        let mut spoilt = s.watch[w].clone();
        spoilt.seen.values_mut().for_each(spoil);
        spoilt.report(&kinds).iter().filter(|v| !v.problems.is_empty()).map(|v| v.kind.name()).collect()
    };
    assert!(failing(&|_| {}).is_empty());
    let every: Vec<&str> = kinds.iter().map(|k| k.name()).collect();
    let without_node = |node: u8| failing(&move |s| s.nodes.entry(node).or_default().clear());
    let without_event = |event: u8| failing(&move |s| s.events.retain(|e| e.1 != event));
    let has = |got: Vec<&str>, lanes: &str, what: &str| {
        for lane in lanes.split(' ') {
            assert!(got.contains(&lane), "{what}: {lane} still passes; only these fail: {got:?}");
        }
    };
    assert_eq!(without_node(NODE_MOTION), every, "no motion");
    assert_eq!(failing(&|s| s.poses.retain(|t, _| t % 1_000 < 100)), every, "a tenth of the poses");
    assert_eq!(failing(&|s| s.poses.values_mut().skip(400).take(1).for_each(|p| p.pos[0] += 2.0)), every, "one pose 2 m off");
    has(without_node(NODE_WEAPON), "aim shoot rifle reload crouchshoot strafeshoot swap duel brawl throw cover gunner driveby", "no weapon");
    has(without_node(NODE_VEHICLE), "car carride steer hazards ambulance engine doors park gunner drift driveby jumpout", "no seat");
    has(without_node(NODE_CONTROLS), "car carride steer park drift driveby gunner", "no wheel nor pedals");
    has(without_node(NODE_VEHSTATE), "hazards ambulance engine doors lights vehhealth detach tyrewindow dirt", "no car state");
    has(without_node(NODE_HEALTH), "injured victim brawl rival held", "no health");
    has(without_event(EVENT_JUMP), "jump runjump", "no jumps");
    has(without_event(EVENT_SHOOT), "shoot rifle reload crouchshoot strafeshoot duel victim cover gunner driveby", "no shots");
    has(without_event(EVENT_MELEE), "melee brawl rival grab", "no blows");
    has(without_event(EVENT_TELEPORT), "teleport victim fall chute gunner", "no teleports");
    has(without_event(EVENT_RELOAD), "reload", "no reloads");
    has(without_event(EVENT_EXPLOSION), "throw", "no blasts");
    has(without_event(EVENT_PROJECTILE), "throw", "no grenades");
    has(without_event(EVENT_ENTER_VEHICLE), "car gunner jumpout", "nobody gets in");
    has(without_event(EVENT_LEAVE_VEHICLE), "carride park jumpout", "nobody gets out");
    let flags = failing(&|s| s.poses.values_mut().for_each(|p| p.flags = 0));
    has(flags, "jump runjump crouch car carride crouchshoot fall climb swim chute gunner drift driveby jumpout", "no flags");
    let frozen = failing(&|s| s.poses.values_mut().for_each(|p| (p.pos, p.vel) = ([0.0; 3], [0.0; 3])));
    has(frozen, "walk run sprint jump runjump crouch aim teleport stopturn car carride park strafeshoot grab fall ragdoll climb swim chute gunner drift driveby", "nobody moves");
    // One of each thing gone or doubled is noticed too.
    has(failing(&|s| s.nodes.entry(NODE_HEALTH).or_default().retain({ let mut n = 0; move |_| { n += 1; n != 3 } })), "victim", "one hit not seen");
    let doubled = failing(&|s| s.events.extend(s.events.last().cloned()));
    has(doubled, "jump shoot melee duel brawl grab throw driveby", "an event twice");
}

/// Started over while they ride: each says it is put at its own door of the new car before it gets in, and the gunner
/// does not get into the car its driver has just let go.
#[test]
fn starting_over_puts_them_at_the_right_door() {
    let kinds = [Kind::Gunner, Kind::DriveBy, Kind::Drift, Kind::Climb];
    let mut s = Show::new(&kinds, Conditions { delay_ms: 30, ..Conditions::PERFECT }, 5, true);
    let w = s.observer("Ana");
    s.go();
    s.run(12_000);
    s.go();
    s.run(10_000);
    let watch = &s.watch[w];
    for (i, side) in [(0, 1.4), (1, -1.4), (2, -1.4)] {
        let (k, me) = (kinds[i], &watch.seen[&s.cl[i].id.unwrap()]);
        let enters: Vec<_> = me.events.iter().filter(|e| e.1 == vimp_proto::EVENT_ENTER_VEHICLE).collect();
        assert_eq!(enters.len(), 2, "{} gets in {} times", k.name(), enters.len());
        let second = enters[1];
        let put = me.events.iter().position(|e| e.1 == vimp_proto::EVENT_TELEPORT && second.0 - 1_000 < e.0 && e.0 <= second.0);
        let got_in = me.events.iter().position(|e| e == second);
        assert!(put.is_some() && put < got_in, "{} is not put at its car before it gets in", k.name());
        let car = watch.seen[&u16::from_le_bytes([second.2[0], second.2[1]])].poses.values().next().unwrap();
        for (t, p) in me.poses.range(second.0 + 100..second.0 + 1_500) {
            let d = [p.pos[0] - car.pos[0], p.pos[1] - car.pos[1]];
            let right = d[0] * car.heading.cos() + d[1] * car.heading.sin();
            assert!((right - side).abs() < 0.2 && d[0].hypot(d[1]) < 1.6, "{} at {t}: {right:.1} m to the right of its car", k.name());
        }
    }
}
