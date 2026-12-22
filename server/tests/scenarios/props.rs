//! W13: props a script made for everyone, through the server over a bad network.
use std::collections::BTreeMap;

use super::{at, Conditions, World};
use vimp_proto::blob::{self, Held, Prop};
use vimp_proto::client::Client;

fn prop(id: u16, x: f32) -> Prop {
    Prop { id, flags: 0, model: 0x1234_5678_9ABC, pos: [x, 2.0, 1.0], rot: [0.0, 0.0, 0.5], held: None }
}

/// What client `c` shows now: what it was told, in order.
fn shown(c: &Client) -> BTreeMap<(u16, u16), Prop> {
    let mut m = BTreeMap::new();
    for (kind, body) in &c.blobs {
        match *kind {
            blob::KIND_PROP_SET => {
                let (owner, p) = blob::read_prop_shown(body).expect("a prop");
                m.insert((owner, p.id), p);
            }
            blob::KIND_PROP_GONE => {
                m.remove(&blob::read_prop_hidden(body).expect("a prop gone"));
            }
            _ => {}
        }
    }
    m
}

fn stand(w: &mut World, xs: &[f32], ms: u64) {
    w.run(ms, |w| {
        for (i, x) in xs.iter().enumerate() {
            w.walk(i, at(*x));
        }
    });
}

fn join(w: &mut World, name: &str) -> usize {
    let i = w.add_keyed(name, name);
    w.cl[i].send_blob(blob::KIND_HELLO_PROPS, &[]);
    i
}

#[test]
fn the_others_see_a_prop_where_it_is_until_it_goes() {
    for seed in 1..=6 {
        let mut w = World::new(Conditions::bad(0.30), seed);
        let a = join(&mut w, "Maker");
        let b = join(&mut w, "Near");
        let far = join(&mut w, "Far");
        let old = w.add_keyed("Old", "old"); // an older game: it never says HELLO_PROPS
        let mut xs = vec![0.0, 10.0, 5_000.0, 10.0];
        stand(&mut w, &xs, 3_000);
        let ida = w.id(a);
        assert!(w.cl[b].blobs.iter().any(|x| x.0 == blob::KIND_HELLO_PROPS && x.1 == [64, 1]), "seed {seed}: the server answers");
        w.cl[a].send_blob(blob::KIND_PROP_SET, &blob::prop_set(&prop(1, 5.0)));
        w.cl[a].send_blob(blob::KIND_PROP_SET, &blob::prop_set(&prop(2, 8.0)));
        stand(&mut w, &xs, 3_000);
        assert_eq!(shown(&w.cl[b]), BTreeMap::from([((ida, 1), prop(1, 5.0)), ((ida, 2), prop(2, 8.0))]), "seed {seed}");
        assert!(shown(&w.cl[a]).is_empty() && shown(&w.cl[far]).is_empty(), "seed {seed}");
        assert!(w.cl[old].blobs.iter().all(|x| !(72..=74).contains(&x.0)), "seed {seed}: an older game is told nothing");

        // It moves: every place comes in order, so the last one is where it stays.
        for i in 1..=20 {
            w.cl[a].send_blob(blob::KIND_PROP_SET, &blob::prop_set(&prop(1, 5.0 + i as f32)));
            stand(&mut w, &xs, 100);
        }
        stand(&mut w, &xs, 3_000);
        assert_eq!(shown(&w.cl[b])[&(ida, 1)], prop(1, 25.0), "seed {seed}");

        // Who comes later sees it there; who walks up to it too, and no more once away.
        let late = join(&mut w, "Late");
        xs.push(20.0);
        xs[2] = 30.0;
        stand(&mut w, &xs, 3_000);
        assert_eq!(shown(&w.cl[late]), shown(&w.cl[b]), "seed {seed}");
        assert_eq!(shown(&w.cl[far]), shown(&w.cl[b]), "seed {seed}");
        xs[2] = 5_000.0;
        stand(&mut w, &xs, 3_000);
        assert!(shown(&w.cl[far]).is_empty(), "seed {seed}");

        // One is deleted; the other goes with its player.
        w.cl[a].send_blob(blob::KIND_PROP_GONE, &blob::prop_gone(2));
        stand(&mut w, &xs, 3_000);
        assert_eq!(shown(&w.cl[b]).keys().copied().collect::<Vec<_>>(), [(ida, 1)], "seed {seed}");
        w.core.drop_player(ida, "left");
        w.dead[a] = true;
        stand(&mut w, &xs, 3_000);
        assert!(shown(&w.cl[b]).is_empty() && shown(&w.cl[late]).is_empty(), "seed {seed}");
        assert!(w.core.props.is_empty());
    }
}

/// L3: a prop in a player's hand goes where that player goes, also for who meets them later; a game of 0.3.7-beta.2,
/// which does not know held props, has it only while it is not held.
#[test]
fn a_held_prop_goes_with_its_holder() {
    for seed in 1..=6 {
        let mut w = World::new(Conditions::bad(0.30), seed);
        let hello = |w: &mut World, name: &str, b: &[u8]| {
            let i = w.add_keyed(name, name);
            w.cl[i].send_blob(blob::KIND_HELLO_PROPS, b);
            i
        };
        let a = hello(&mut w, "Holder", &[blob::PROPS_KNOWS_HELD]);
        let near = hello(&mut w, "Near", &[blob::PROPS_KNOWS_HELD]);
        let old = hello(&mut w, "Before", &[]);
        let there = hello(&mut w, "There", &[blob::PROPS_KNOWS_HELD]);
        let mut xs = vec![0.0, 10.0, 10.0, 600.0];
        stand(&mut w, &xs, 3_000);
        let ida = w.id(a);
        let free = prop(1, 1.0);
        let held = Prop { held: Some(Held { net: ida, bone: 57, off: [0.1, 0.0, 0.0], rot: [0.0, 90.0, 0.0], bits: 5, order: 2 }), ..free };
        let has = |w: &World, i: usize| shown(&w.cl[i]).get(&(ida, 1)).copied();
        w.cl[a].send_blob(blob::KIND_PROP_SET, &blob::prop_set(&free));
        stand(&mut w, &xs, 3_000);
        assert_eq!((has(&w, near), has(&w, old), has(&w, there)), (Some(free), Some(free), None), "seed {seed}");
        w.cl[a].send_blob(blob::KIND_PROP_SET, &blob::prop_set(&held));
        stand(&mut w, &xs, 3_000);
        assert_eq!((has(&w, near), has(&w, old), has(&w, there)), (Some(held), None, None), "seed {seed}: in the hand");
        // The holder drives off to the other one: nothing more is told of the prop, and it is there.
        while xs[0] < 590.0 {
            xs[0] += 10.0;
            stand(&mut w, &xs, 200);
        }
        stand(&mut w, &xs, 3_000);
        assert_eq!((has(&w, near), has(&w, old), has(&w, there)), (None, None, Some(held)), "seed {seed}: gone with its holder");
        // Put down there.
        xs[2] = 600.0;
        let down = prop(1, 595.0);
        w.cl[a].send_blob(blob::KIND_PROP_SET, &blob::prop_set(&down));
        stand(&mut w, &xs, 3_000);
        assert_eq!((has(&w, near), has(&w, old), has(&w, there)), (None, Some(down), Some(down)), "seed {seed}: put down");
    }
}

#[test]
fn another_routing_bucket_and_a_refused_prop() {
    let mut w = World::new(Conditions::PERFECT, 1);
    let (a, b) = (join(&mut w, "Maker"), join(&mut w, "Near"));
    let xs = [0.0, 10.0];
    stand(&mut w, &xs, 1_000);
    let (ida, idb) = (w.id(a), w.id(b));
    w.cl[a].send_blob(blob::KIND_PROP_SET, &blob::prop_set(&prop(1, 5.0)));
    w.cl[a].send_blob(blob::KIND_PROP_SET, &blob::prop_set(&prop(9, 900.0))); // 900 m away: its game is told
    stand(&mut w, &xs, 1_000);
    assert_eq!(shown(&w.cl[b]).len(), 1);
    assert!(w.cl[a].blobs.contains(&(blob::KIND_PROP_GONE, blob::prop_hidden(ida, 9))));
    w.core.set_player_routing_bucket(idb, 4);
    stand(&mut w, &xs, 1_000);
    assert!(shown(&w.cl[b]).is_empty());
    w.core.set_player_routing_bucket(idb, 0);
    stand(&mut w, &xs, 1_000);
    assert_eq!(shown(&w.cl[b]).len(), 1);
}
