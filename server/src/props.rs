//! W13: props a script made for everyone (`CreateObject` with isNetwork true; blob::KIND_HELLO_PROPS, KIND_PROP_SET,
//! KIND_PROP_GONE). The game that made one says where it is and when it moves; the server keeps them and shows each to
//! the players near it, whoever comes later included, and takes them away when their player leaves.
//!
//! The checks: a prop no farther than [`REACH_M`] from its player (not looked at while that is not known), at most [`MAX_PER_PLAYER`] of one player's and
//! [`MAX_PROPS`] in all, and [`RATE`] messages a second (burst [`BURST`]). A game whose
//! prop is refused is told it is gone, so it can ask again later; one that says too much is not answered.
//!
//! A prop something holds (L3: a phone in a hand, a box on a car's bed) is where its holder is, in its holder's routing
//! bucket, and only games that said they know held props are shown it; to an older one it is gone while held.
//!
//! No game here: the clients make what the players see (`client/propsync.h`).

use crate::combat::{dist, Bucket};
use std::collections::{BTreeMap, BTreeSet};
use vimp_proto::blob::Prop;

/// Props one player may share: the byte of the server's HELLO_PROPS.
pub const MAX_PER_PLAYER: usize = 64;
pub const MAX_PROPS: usize = 4096;
/// A prop farther than this from its player (metres) is refused. The client asks within 250 m.
pub const REACH_M: f32 = 300.0;
/// The client sends at most 20 a second.
pub const RATE: f64 = 40.0;
/// What a player's game said through a network outage comes all at once: none of it may be lost.
pub const BURST: f64 = 400.0;
/// How often who sees which prop is looked at (milliseconds).
pub const LOOK_MS: u64 = 250;

/// Where something is, and its routing bucket.
pub type Place = ([f32; 3], i32);

/// A prop's owner and its owner's number for it.
pub type Key = (u16, u16);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shared {
    pub prop: Prop,
    /// The routing bucket its player was in when they made it: it stays there.
    pub bucket: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    New,
    Moved,
    Refused(&'static str),
    /// Too many messages: not answered.
    Flood,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub made: u64,
    pub moved: u64,
    pub gone: u64,
    pub refused: u64,
}

/// One thing to tell a player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tell {
    Show(Key, Prop),
    Hide(Key),
}

#[derive(Debug, Default)]
pub struct Props {
    all: BTreeMap<Key, Shared>,
    /// Which props each player was shown.
    shown: BTreeMap<u16, BTreeSet<Key>>,
    limits: BTreeMap<u16, Bucket>,
    pub stats: Stats,
}

impl Props {
    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn get(&self, key: Key) -> Option<&Shared> {
        self.all.get(&key)
    }

    /// Player `by` (last seen at `at`, if known; in routing bucket `bucket`) says where its prop is.
    /// `holder`: where what holds it is, when something does and that is known.
    pub fn set(&mut self, by: u16, at: Option<[f32; 3]>, bucket: i32, prop: Prop, holder: Option<Place>, now: u64) -> Verdict {
        let verdict = self.judge(by, at, &prop, holder, now);
        match verdict {
            Verdict::New => {
                self.all.insert((by, prop.id), Shared { prop, bucket });
                self.stats.made += 1;
            }
            Verdict::Moved => {
                if let Some(s) = self.all.get_mut(&(by, prop.id)) {
                    s.prop = prop;
                }
                self.stats.moved += 1;
            }
            Verdict::Refused(_) | Verdict::Flood => self.stats.refused += 1,
        }
        verdict
    }

    fn judge(&mut self, by: u16, at: Option<[f32; 3]>, prop: &Prop, holder: Option<Place>, now: u64) -> Verdict {
        if !self.limits.entry(by).or_insert_with(|| Bucket::new(BURST)).take(now, RATE, BURST) {
            return Verdict::Flood;
        }
        if at.is_some_and(|p| dist(p, holder.map_or(prop.pos, |h| h.0)) > REACH_M) {
            return Verdict::Refused("too far from its player");
        }
        if let Some(old) = self.all.get(&(by, prop.id)) {
            // A prop does not turn into another one: its game says the old one is gone first.
            return if old.prop.model == prop.model { Verdict::Moved } else { Verdict::Refused("another model") };
        }
        if self.all.range((by, 0)..=(by, u16::MAX)).count() >= MAX_PER_PLAYER {
            return Verdict::Refused("too many props of one player");
        }
        if self.all.len() >= MAX_PROPS {
            return Verdict::Refused("too many props");
        }
        Verdict::New
    }

    /// A prop is no more: who was shown it.
    pub fn gone(&mut self, key: Key) -> Vec<u16> {
        if self.all.remove(&key).is_none() {
            return Vec::new();
        }
        self.stats.gone += 1;
        self.shown.iter_mut().filter_map(|(&p, s)| s.remove(&key).then_some(p)).collect()
    }

    /// A player left: its props go. Each with who was shown it.
    pub fn forget(&mut self, player: u16) -> Vec<(Key, Vec<u16>)> {
        self.limits.remove(&player);
        self.shown.remove(&player);
        let mine: Vec<Key> = self.all.range((player, 0)..=(player, u16::MAX)).map(|(k, _)| *k).collect();
        mine.into_iter().map(|k| (k, self.gone(k))).collect()
    }

    /// Who was shown prop `key` (they are told when it moves).
    pub fn seers(&self, key: Key) -> Vec<u16> {
        self.shown.iter().filter(|(_, s)| s.contains(&key)).map(|(&p, _)| p).collect()
    }

    /// What player `id` at `at` in `bucket` must be told now: props that came within `r_in` metres, and those past
    /// `r_out` or of another bucket. `holder` says where what holds a prop is; `knows_held`: this player's game can
    /// show one that is held.
    pub fn look(&mut self, id: u16, (at, bucket): Place, r_in: f32, r_out: f32, knows_held: bool, holder: impl Fn(u16) -> Option<Place>) -> Vec<Tell> {
        let seen = self.shown.entry(id).or_default();
        let mut out = Vec::new();
        for (&key, s) in &self.all {
            if key.0 == id {
                continue;
            }
            let has = seen.contains(&key);
            let place = match &s.prop.held {
                None => Some((s.prop.pos, s.bucket)),
                Some(h) if knows_held => holder(h.net),
                Some(_) => None,
            };
            let near = place.is_some_and(|(p, b)| b == bucket && dist(at, p) <= if has { r_out } else { r_in });
            if near && !has {
                seen.insert(key);
                out.push(Tell::Show(key, s.prop));
            } else if has && !near {
                seen.remove(&key);
                out.push(Tell::Hide(key));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vimp_proto::blob::Held;

    fn prop(id: u16, x: f32) -> Prop {
        Prop { id, flags: 0, model: 0xABCD, pos: [x, 0.0, 0.0], rot: [0.0; 3], held: None }
    }
    const HERE: Option<[f32; 3]> = Some([0.0; 3]);

    fn look(p: &mut Props, id: u16, at: [f32; 3], bucket: i32) -> Vec<Tell> {
        p.look(id, (at, bucket), 200.0, 230.0, true, |_| None)
    }

    #[test]
    fn what_is_refused() {
        let mut p = Props::default();
        assert_eq!(p.set(1, HERE, 0, prop(1, REACH_M + 1.0), None, 0), Verdict::Refused("too far from its player"));
        assert_eq!(p.set(1, HERE, 0, prop(1, 0.0), None, 0), Verdict::New);
        assert_eq!(p.set(1, HERE, 0, prop(1, 2.0), None, 0), Verdict::Moved);
        assert_eq!(p.set(1, HERE, 0, Prop { model: 7, ..prop(1, 2.0) }, None, 0), Verdict::Refused("another model"));
        for i in 2..=MAX_PER_PLAYER as u16 {
            assert_eq!(p.set(1, HERE, 0, prop(i, 0.0), None, i as u64 * 100), Verdict::New);
        }
        assert_eq!(p.set(1, HERE, 0, prop(999, 0.0), None, 60_000), Verdict::Refused("too many props of one player"));
        assert_eq!(p.set(2, HERE, 0, prop(1, 0.0), None, 60_000), Verdict::New, "another player has their own numbers");
        assert_eq!(p.len(), MAX_PER_PLAYER + 1);
        // A flood: the burst, then nothing until time passes.
        let said = (0..2 * BURST as usize).filter(|_| p.set(2, HERE, 0, prop(1, 1.0), None, 60_000) == Verdict::Moved).count();
        assert!((BURST as usize - 2..=BURST as usize).contains(&said), "{said}");
        assert_eq!(p.set(2, HERE, 0, prop(1, 1.0), None, 61_000), Verdict::Moved);
    }

    #[test]
    fn who_is_told_what() {
        let mut p = Props::default();
        p.set(1, HERE, 0, prop(5, 0.0), None, 0);
        assert!(look(&mut p, 1, [0.0; 3], 0).is_empty(), "its owner has the real one");
        assert_eq!(look(&mut p, 2, [0.0; 3], 0), [Tell::Show((1, 5), prop(5, 0.0))]);
        assert!(look(&mut p, 2, [220.0, 0.0, 0.0], 0).is_empty(), "between the two ranges nothing changes");
        assert!(look(&mut p, 3, [220.0, 0.0, 0.0], 0).is_empty());
        assert_eq!(p.seers((1, 5)), [2]);
        assert_eq!(look(&mut p, 2, [240.0, 0.0, 0.0], 0), [Tell::Hide((1, 5))]);
        assert_eq!(look(&mut p, 2, [0.0; 3], 0).len(), 1);
        assert_eq!(look(&mut p, 2, [0.0; 3], 9), [Tell::Hide((1, 5))], "another routing bucket");
        assert_eq!(look(&mut p, 3, [0.0; 3], 0).len(), 1);
        assert_eq!(p.forget(1), [((1, 5), vec![3])]);
        assert!(p.is_empty() && p.gone((1, 5)).is_empty());
    }

    #[test]
    fn a_held_prop_is_where_its_holder_is() {
        let mut p = Props::default();
        let held = Prop { held: Some(Held { net: 1, bone: 3, off: [0.0; 3], rot: [0.0; 3], bits: 0, order: 2 }), ..prop(5, 0.0) };
        let there = |x: f32, b: i32| move |net: u16| (net == 1).then_some(([x, 0.0, 0.0], b));
        assert_eq!(p.set(1, HERE, 0, held, there(REACH_M + 1.0, 0)(1), 0), Verdict::Refused("too far from its player"));
        assert_eq!(p.set(1, HERE, 0, held, there(0.0, 0)(1), 0), Verdict::New);
        assert!(p.look(2, ([0.0; 3], 0), 200.0, 230.0, false, there(0.0, 0)).is_empty(), "an older game is not shown it");
        assert_eq!(p.look(2, ([500.0, 0.0, 0.0], 0), 200.0, 230.0, true, there(500.0, 0)), [Tell::Show((1, 5), held)], "it went with its holder");
        assert_eq!(p.look(2, ([500.0, 0.0, 0.0], 0), 200.0, 230.0, true, there(500.0, 7)), [Tell::Hide((1, 5))], "its holder's routing bucket");
        assert_eq!(p.look(2, ([500.0, 0.0, 0.0], 7), 200.0, 230.0, true, there(500.0, 7)).len(), 1);
        assert_eq!(p.look(2, ([500.0, 0.0, 0.0], 7), 200.0, 230.0, true, |_| None), [Tell::Hide((1, 5))], "its holder is gone");
        // Let go, an older game sees it; held again, it is gone there.
        assert_eq!(p.set(1, HERE, 0, prop(5, 9.0), None, 0), Verdict::Moved);
        assert_eq!(p.look(3, ([0.0; 3], 0), 200.0, 230.0, false, |_| None), [Tell::Show((1, 5), prop(5, 9.0))]);
        p.set(1, HERE, 0, held, there(0.0, 0)(1), 0);
        assert_eq!(p.look(3, ([0.0; 3], 0), 200.0, 230.0, false, there(0.0, 0)), [Tell::Hide((1, 5))]);
    }
}
