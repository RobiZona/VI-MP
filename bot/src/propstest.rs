//! `--scenario props`: props a script made for everyone (W13), measured with bots over the network, no game.
//!
//! Each round is a group of its own, 1 km from the next, with its own ping: a bot that makes three props, one that stands
//! near, an older game that knows nothing of them, and one that joins later. A prop slides 10 m in 2 s, one is deleted,
//! one is taken in the maker's hand (L3) and put down again, and the maker leaves. Each step says how long the others took to have it right.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::ramtest::Bot;
use vimp_proto::blob::{self, Held, Prop};
use vimp_proto::{appearance, Pose, NODE_APPEARANCE};

const MODEL: u64 = 0x1234_5678_9ABC;
const PROPS: u16 = 3;

struct Group {
    bots: Vec<Bot>,
    y: f32,
    start: Instant,
    next_pose: u64,
    ped: u64,
}

fn shown(b: &Bot) -> BTreeMap<u16, Prop> {
    let mut m = BTreeMap::new();
    for (kind, body) in &b.cl.blobs {
        if *kind == blob::KIND_PROP_SET {
            if let Some((_, p)) = blob::read_prop_shown(body) {
                m.insert(p.id, p);
            }
        } else if *kind == blob::KIND_PROP_GONE {
            if let Some((_, id)) = blob::read_prop_hidden(body) {
                m.remove(&id);
            }
        }
    }
    m
}

impl Group {
    fn ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn pump(&mut self) {
        let now = self.ms();
        for b in &mut self.bots {
            b.pump(now);
        }
        if now >= self.next_pose {
            self.next_pose = now + 50;
            for (i, b) in self.bots.iter_mut().enumerate() {
                if let Some(id) = b.cl.id {
                    b.cl.send_move(id, Pose { pos: [5.0 * i as f32, self.y, 20.0], ..Pose::default() }, now);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(4));
    }

    /// Runs until `ok`; how long it took.
    fn until(&mut self, what: &str, ok: impl Fn(&Group) -> bool) -> Result<u64, String> {
        let from = self.ms();
        while !ok(self) {
            if let Some(why) = self.bots.iter().find_map(|b| b.cl.refused.as_ref()) {
                return Err(format!("refused: {why}"));
            }
            if self.ms() > from + 10_000 {
                return Err(format!("{what}: not in 10 s"));
            }
            self.pump();
        }
        Ok(self.ms() - from)
    }

    fn add(&mut self, name: &str, server: SocketAddr, ping: u64, props: bool) -> Result<(), String> {
        self.bots.push(Bot::new(name, server, ping / 2));
        self.until("welcome", |g| g.bots.last().is_some_and(|b| b.cl.id.is_some()))?;
        let ped = self.ped;
        let cl = &mut self.bots.last_mut().unwrap().cl;
        cl.set_node(cl.id.unwrap(), NODE_APPEARANCE, appearance(ped, 0));
        if props {
            cl.send_blob(blob::KIND_HELLO_PROPS, &[blob::PROPS_KNOWS_HELD]);
            self.until("the server's HELLO_PROPS (an older server never answers)", |g| {
                g.bots.last().unwrap().cl.blobs.iter().any(|b| b.0 == blob::KIND_HELLO_PROPS)
            })?;
        }
        Ok(())
    }

    fn prop(&self, id: u16, dx: f32) -> Prop {
        Prop { id, flags: 0, model: MODEL, pos: [3.0 * id as f32 + dx, self.y + 3.0, 20.0], rot: [0.0, 0.0, 0.1 * id as f32], held: None }
    }

    fn say(&mut self, p: Prop) {
        self.bots[0].cl.send_blob(blob::KIND_PROP_SET, &blob::prop_set(&p));
    }
}

fn round(i: usize, ping: u64, server: SocketAddr, ped: u64) -> Result<String, String> {
    let mut g = Group { bots: Vec::new(), y: 20_000.0 + 1000.0 * i as f32, start: Instant::now(), next_pose: 0, ped };
    g.add(&format!("prop{i}maker"), server, ping, true)?;
    g.add(&format!("prop{i}near"), server, ping, true)?;
    g.add(&format!("prop{i}old"), server, ping, false)?;
    let settle = g.ms() + 500;
    g.until("poses", |g| g.ms() > settle)?;

    let want: Vec<Prop> = (1..=PROPS).map(|id| g.prop(id, 0.0)).collect();
    for p in &want {
        g.say(*p);
    }
    let seen = g.until("the props at the one near", |g| shown(&g.bots[1]).values().eq(&want))?;

    // Prop 1 slides 10 m in 2 s, told ten times a second, as a game tells it.
    let (from, mut next, mut worst) = (g.ms(), 0, 0.0f32);
    loop {
        let t = g.ms() - from;
        let dx = (t as f32 / 200.0).min(10.0);
        if t >= next {
            next += 100;
            g.say(g.prop(1, dx));
        }
        if let Some(p) = shown(&g.bots[1]).get(&1) {
            worst = worst.max(g.prop(1, dx).pos[0] - p.pos[0]);
        }
        if t > 2_100 {
            break;
        }
        g.pump();
    }
    let end = g.prop(1, 10.0);
    g.until("the end of its way", |g| shown(&g.bots[1]).get(&1) == Some(&end))?;

    g.add(&format!("prop{i}late"), server, ping, true)?;
    let late = g.until("the props at the one who came later", |g| shown(&g.bots[3]) == shown(&g.bots[1]) && shown(&g.bots[3]).len() == PROPS as usize)?;

    // Prop 3 in the maker's hand, then on the ground again.
    if !g.bots[1].cl.blobs.iter().any(|b| b.0 == blob::KIND_HELLO_PROPS && b.1.get(1).is_some_and(|f| f & blob::PROPS_KNOWS_HELD != 0)) {
        return Err("the server does not pass on held props".into());
    }
    let hand = Held { net: g.bots[0].cl.id.unwrap(), bone: 57, off: [0.1, 0.0, 0.02], rot: [0.0, 90.0, 0.0], bits: 5, order: 2 };
    let taken = Prop { held: Some(hand), ..g.prop(3, 0.0) };
    g.say(taken);
    let held = g.until("the one in the hand", |g| [1, 3].iter().all(|&b| shown(&g.bots[b]).get(&3) == Some(&taken)))?;
    let put = g.prop(3, 2.0);
    g.say(put);
    let down = g.until("the one put down", |g| [1, 3].iter().all(|&b| shown(&g.bots[b]).get(&3) == Some(&put)))?;

    g.bots[0].cl.send_blob(blob::KIND_PROP_GONE, &blob::prop_gone(2));
    let gone = g.until("the deleted one", |g| [1, 3].iter().all(|&b| !shown(&g.bots[b]).contains_key(&2)))?;

    let bye = g.bots[0].cl.bye();
    let _ = g.bots[0].sock.send_to(&bye, server);
    let left = g.until("the props of the one who left", |g| [1, 3].iter().all(|&b| shown(&g.bots[b]).is_empty()))?;
    if g.bots[2].cl.blobs.iter().any(|b| (blob::KIND_HELLO_PROPS..=blob::KIND_PROP_GONE).contains(&b.0)) {
        return Err("the older game was sent a message it does not know".into());
    }
    for b in &mut g.bots[1..] {
        let bye = b.cl.bye();
        let _ = b.sock.send_to(&bye, server);
    }
    Ok(format!("{PROPS} props seen after {seen} ms; one sliding at 5 m/s was {worst:.1} m behind at most and stopped in place; who came later had them {late} ms after the server's answer; one taken in the hand seen there after {held} ms, put down after {down} ms; a deleted one gone in {gone} ms; the rest {left} ms after their player left"))
}

/// Runs the rounds at once; the exit code.
pub fn run(server: SocketAddr, ped: u64) -> i32 {
    let rounds: Vec<_> =
        [0u64, 40, 100, 200].into_iter().enumerate().map(|(i, ping)| (ping, std::thread::spawn(move || round(i, ping, server, ped)))).collect();
    let mut bad = 0;
    for (ping, t) in rounds {
        match t.join().unwrap_or_else(|_| Err("the round stopped".into())) {
            Ok(said) => println!("props: ping {ping:>3} ms: {said}"),
            Err(e) => {
                println!("props: ping {ping:>3} ms: FAILED: {e}");
                bad += 1;
            }
        }
    }
    println!("props: {}", if bad == 0 { "ok".into() } else { format!("{bad} rounds FAILED") });
    i32::from(bad != 0)
}
