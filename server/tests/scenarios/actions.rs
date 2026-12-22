//! What players do to each other and at the same time, through the server over a bad network: headshots, fights, shots
//! from a crouch and from a moving car, fast cars, who comes and goes in the middle of it.
use std::collections::BTreeSet;

use super::{at, Conditions, Config, World};
use vimp_proto::client::Client;
use vimp_proto::{
    blob, controls, explosion, health, melee, motion, projectile, read_health, read_shot, shot, vehicle, weapon, Pose,
    ENTITY_VEHICLE, EVENT_ENTER_VEHICLE, EVENT_EXPLOSION, EVENT_JUMP, EVENT_LEAVE_VEHICLE, EVENT_MELEE, EVENT_PROJECTILE,
    EVENT_SHOOT, F_DUCK, F_JUMP, F_VEHICLE, MB_DUCK, MOTION_DEAD, MOTION_IDLE, MOTION_JUMP, MOTION_RUN, MOTION_VEHICLE,
    MOTION_WALK, NODE_CONTROLS, NODE_HEALTH, NODE_MOTION, NODE_VEHICLE, NODE_WEAPON,
};
use vimp_server::ScriptIn;

const PISTOL: u64 = 0x362C_337E;

/// The events of `kind` client `c` got from `net`, as (time, data).
fn events(c: &Client, net: u16, kind: u8) -> Vec<(u32, Vec<u8>)> {
    c.events.iter().filter(|e| e.0 == net && e.2 == kind).map(|e| (e.1, e.3.clone())).collect()
}

fn node(c: &Client, net: u16, node: u8) -> Option<Vec<u8>> {
    c.remotes.get(&net)?.nodes.get(&node).map(|n| n.1.clone())
}

fn hurts(c: &Client) -> Vec<(u16, u16)> {
    c.blobs.iter().filter(|b| b.0 == blob::KIND_HURT).filter_map(|b| blob::read_hurt(&b.1)).map(|h| (h.0, h.1)).collect()
}

/// Players who take hits, `x` metres along each.
fn players(cond: Conditions, seed: u64, xs: &[f32]) -> World {
    let mut w = World::with(Config::default(), cond, seed);
    for i in 0..xs.len() {
        w.add_keyed(&format!("P{i}"), &format!("key-{i}"));
        w.cl[i].send_blob(blob::KIND_HELLO_COMBAT, &[]);
    }
    stand(&mut w, xs, 3_000);
    w
}

fn stand(w: &mut World, xs: &[f32], ms: u64) {
    w.run(ms, |w| {
        for (i, x) in xs.iter().enumerate() {
            w.walk(i, at(*x));
        }
    });
}

fn say(w: &mut World, i: usize, event: u8, data: Vec<u8>) {
    let (id, l) = (w.id(i), w.local(i));
    w.cl[i].event(id, event, data, l);
}

fn set(w: &mut World, i: usize, node: u8, data: Vec<u8>) {
    let id = w.id(i);
    w.cl[i].set_node(id, node, data);
}

fn deaths(w: &mut World) -> Vec<(u16, Option<u16>, u64)> {
    let life = |i| match i {
        ScriptIn::Life { id, dead: true, killer, weapon } => Some((id, killer, weapon)),
        _ => None,
    };
    w.core.take_script_in().into_iter().filter_map(life).collect()
}

/// Two shots in the body and one in the head: each reaches the victim once and in order, the kill is the shooter's, and
/// who comes in afterwards sees a dead player and none of the shots.
#[test]
fn a_headshot_kills_once_and_a_late_joiner_sees_the_body() {
    for seed in 1..=3 {
        let xs = [0.0, 8.0, 4.0];
        let mut w = players(Conditions::bad(0.30), seed, &xs);
        let (shooter, victim) = (w.id(0), w.id(1));
        deaths(&mut w);
        set(&mut w, 0, NODE_WEAPON, weapon(PISTOL, true));
        set(&mut w, 1, NODE_HEALTH, health(164, false));
        let mut hp = 164;
        for damage in [30u16, 30, 200] {
            say(&mut w, 0, EVENT_SHOOT, shot([8.0, 0.0, 0.6]));
            w.cl[0].send_blob(blob::KIND_HIT, &blob::hit(victim, damage, PISTOL));
            stand(&mut w, &xs, 1_500);
            // The victim's game takes the health off, as it is told.
            let taken: i16 = hurts(&w.cl[1]).iter().map(|h| h.1 as i16).sum();
            hp = (164 - taken).max(0);
            set(&mut w, 1, NODE_HEALTH, health(hp, hp == 0));
        }
        set(&mut w, 1, NODE_MOTION, motion(MOTION_DEAD, 0, 0, 0));
        stand(&mut w, &xs, 3_000);
        assert_eq!(hurts(&w.cl[1]), [(shooter, 30), (shooter, 30), (shooter, 200)], "seed {seed}");
        assert_eq!(hp, 0);
        assert_eq!(deaths(&mut w), [(victim, Some(shooter), PISTOL)], "seed {seed}");
        assert_eq!(events(&w.cl[2], shooter, EVENT_SHOOT).len(), 3, "seed {seed}: who stands by sees each shot once");
        assert!(hurts(&w.cl[2]).is_empty() && hurts(&w.cl[0]).is_empty(), "only the victim is hurt");
        let late = w.add("Late");
        let xs = [0.0, 8.0, 4.0, 5.0];
        stand(&mut w, &xs, 3_000);
        assert_eq!(node(&w.cl[late], victim, NODE_HEALTH).and_then(|d| read_health(&d)), Some((0, true)), "seed {seed}");
        assert_eq!(node(&w.cl[late], victim, NODE_MOTION).map(|d| d[0]), Some(MOTION_DEAD), "seed {seed}");
        assert!(events(&w.cl[late], shooter, EVENT_SHOOT).is_empty(), "seed {seed}: old shots are not fired again");
    }
}

/// Two shoot each other at the same moment, ten times: both get all ten, in order.
#[test]
fn two_shooting_each_other_both_get_every_hit() {
    for seed in 1..=3 {
        let xs = [0.0, 12.0];
        let mut w = players(Conditions::bad(0.30), seed, &xs);
        let ids = [w.id(0), w.id(1)];
        for n in 0..10u16 {
            for i in 0..2 {
                say(&mut w, i, EVENT_SHOOT, shot([xs[1 - i], n as f32, 0.0]));
                w.cl[i].send_blob(blob::KIND_HIT, &blob::hit(ids[1 - i], 1 + n, PISTOL));
            }
            stand(&mut w, &xs, 150);
        }
        stand(&mut w, &xs, 6_000);
        for i in 0..2 {
            let want: Vec<(u16, u16)> = (0..10).map(|n| (ids[1 - i], 1 + n)).collect();
            assert_eq!(hurts(&w.cl[i]), want, "seed {seed}: player {i}");
            let seen: Vec<f32> = events(&w.cl[i], ids[1 - i], EVENT_SHOOT).iter().filter_map(|e| read_shot(&e.1)).map(|p| p[1]).collect();
            assert_eq!(seen, (0..10).map(|n| n as f32).collect::<Vec<_>>(), "seed {seed}: player {i}");
        }
    }
}

/// Every shot fired from a crouch has a crouched pose at its own time, so a copy never shoots standing up.
#[test]
fn shots_from_a_crouch_are_seen_crouched() {
    for seed in 1..=3 {
        let mut w = players(Conditions::bad(0.30), seed, &[0.0, 5.0]);
        let id = w.id(0);
        w.cl[1].remotes.get_mut(&id).unwrap().timeline.keep(400);
        // Down for a second out of every two; three shots in the middle of each.
        let start = w.now;
        w.run(10_000, |w| {
            let t = (w.now - start) % 2_000;
            let down = (500..1_500).contains(&t);
            if t == 500 || t == 1_500 {
                set(w, 0, NODE_MOTION, motion(MOTION_IDLE, if down { MB_DUCK } else { 0 }, 0, 0));
            }
            if [800, 1_000, 1_200].contains(&t) {
                say(w, 0, EVENT_SHOOT, shot([30.0, 0.0, 0.0]));
            }
            w.walk(0, Pose { flags: if down { F_DUCK } else { 0 }, ..at(0.0) });
            w.walk(1, at(5.0));
        });
        stand(&mut w, &[0.0, 5.0], 4_000);
        let shots = events(&w.cl[1], id, EVENT_SHOOT);
        assert_eq!(shots.len(), 15, "seed {seed}");
        let line = &w.cl[1].remotes[&id].timeline;
        for (t, _) in &shots {
            assert!(line.at(*t).unwrap().flags & F_DUCK != 0, "seed {seed}: a shot at {t} standing up");
        }
        assert_eq!(node(&w.cl[1], id, NODE_MOTION).map(|d| d[1]), Some(0), "seed {seed}: stands at the end");
    }
}

/// Stance and gait changing ten times a second for six seconds: jumps arrive once each, and the end is the end.
#[test]
fn quick_changes_of_stance_end_in_the_right_one() {
    for seed in 1..=4 {
        let mut w = players(Conditions::bad(0.30), seed, &[0.0, 5.0]);
        let id = w.id(0);
        let steps = [(MOTION_WALK, 0), (MOTION_WALK, MB_DUCK), (MOTION_JUMP, 0), (MOTION_RUN, 0), (MOTION_IDLE, MB_DUCK)];
        let start = w.now;
        w.run(6_050, |w| {
            let t = w.now - start;
            let (state, bits) = steps[(t / 100) as usize % steps.len()];
            if t % 100 == 0 {
                set(w, 0, NODE_MOTION, motion(state, bits, 0, 0));
                if state == MOTION_JUMP {
                    say(w, 0, EVENT_JUMP, vec![]);
                }
            }
            let flags = if state == MOTION_JUMP { F_JUMP } else if bits != 0 { F_DUCK } else { 1 };
            w.walk(0, Pose { flags, ..at(0.0) });
            w.walk(1, at(5.0));
        });
        // Nothing more is said: what comes last is the last thing said.
        w.run(5_000, |_| {});
        assert_eq!(node(&w.cl[1], id, NODE_MOTION), Some(motion(MOTION_WALK, 0, 0, 0)), "seed {seed}");
        let jumps = events(&w.cl[1], id, EVENT_JUMP);
        assert_eq!(jumps.len(), 12, "seed {seed}");
        assert!(jumps.windows(2).all(|j| j[1].0.wrapping_sub(j[0].0).abs_diff(500) <= 60), "seed {seed}: {jumps:?}");
    }
}

/// A fist fight, three grabs in it, while one of them is hit back: each blow once, with its move and its target. Then
/// one of them leaves in the middle: the rest goes on and hits on who is gone go nowhere.
#[test]
fn a_fight_whose_other_side_leaves() {
    for seed in 1..=3 {
        let xs = [0.0, 1.1, 5.0];
        let mut w = players(Conditions::bad(0.30), seed, &xs);
        let ids = [w.id(0), w.id(1)];
        let blow = |n: u32| melee(1, 0, 0, [0.0; 3], 0x1000 + n);
        for n in 0..8 {
            for i in 0..2 {
                let mut data = blow(n);
                data[1..3].copy_from_slice(&ids[1 - i].to_le_bytes());
                say(&mut w, i, EVENT_MELEE, data);
                w.cl[i].send_blob(blob::KIND_HIT, &blob::hit(ids[1 - i], 5, 0));
            }
            stand(&mut w, &xs, 300);
        }
        stand(&mut w, &xs, 4_000);
        for i in 0..2 {
            let moves: Vec<(u16, u32)> = events(&w.cl[2], ids[i], EVENT_MELEE).iter().filter_map(|e| vimp_proto::read_melee(&e.1)).map(|m| (m.1, m.4)).collect();
            assert_eq!(moves, (0..8).map(|n| (ids[1 - i], 0x1000 + n)).collect::<Vec<_>>(), "seed {seed}: fighter {i}");
            assert_eq!(hurts(&w.cl[i]).len(), 8, "seed {seed}: fighter {i}");
        }
        let bye = w.cl[1].bye();
        let now = w.now;
        w.core.on_datagram(super::addr(2), &bye, now);
        w.dead[1] = true;
        let before = w.core.combat.hits_delivered;
        for _ in 0..5 {
            w.cl[0].send_blob(blob::KIND_HIT, &blob::hit(ids[1], 5, 0));
        }
        say(&mut w, 0, EVENT_MELEE, melee(0, 0, 0, [0.0; 3], 0));
        stand(&mut w, &[0.0], 4_000);
        assert_eq!(w.core.combat.hits_delivered, before, "seed {seed}: no one is there to be hit");
        assert!(!w.cl[2].remotes.contains_key(&ids[1]), "seed {seed}");
        assert_eq!(events(&w.cl[2], ids[0], EVENT_MELEE).len(), 9, "seed {seed}: the fight's end is seen");
    }
}

/// A fight walks out of sight and comes back changed: who comes to see it again has it as it is now, and none of what
/// was said meanwhile.
#[test]
fn a_fight_that_leaves_and_comes_back_is_seen_as_it_is_now() {
    let mut w = players(Conditions::bad(0.20), 3, &[0.0, 5.0]);
    let id = w.id(0);
    set(&mut w, 0, NODE_WEAPON, weapon(PISTOL, false));
    set(&mut w, 0, NODE_MOTION, motion(MOTION_IDLE, MB_DUCK, 0, 0));
    say(&mut w, 0, EVENT_MELEE, melee(1, 0, 0, [0.0; 3], 1));
    stand(&mut w, &[0.0, 5.0], 2_000);
    assert_eq!(events(&w.cl[1], id, EVENT_MELEE).len(), 1);
    stand(&mut w, &[5_000.0, 5.0], 4_000);
    assert!(!w.cl[1].remotes.contains_key(&id), "out of range");
    say(&mut w, 0, EVENT_SHOOT, shot([5_001.0, 0.0, 0.0]));
    set(&mut w, 0, NODE_WEAPON, weapon(0, false));
    set(&mut w, 0, NODE_MOTION, motion(MOTION_RUN, 0, 0, 0));
    set(&mut w, 0, NODE_HEALTH, health(55, false));
    stand(&mut w, &[5_000.0, 5.0], 2_000);
    stand(&mut w, &[10.0, 5.0], 4_000);
    let c = &w.cl[1];
    assert_eq!(node(c, id, NODE_WEAPON), Some(weapon(0, false)));
    assert_eq!(node(c, id, NODE_MOTION), Some(motion(MOTION_RUN, 0, 0, 0)));
    assert_eq!(node(c, id, NODE_HEALTH), Some(health(55, false)));
    assert!(events(c, id, EVENT_SHOOT).is_empty(), "a shot fired out of sight is not fired on coming back");
    assert_eq!(events(c, id, EVENT_MELEE).len(), 1);
}

/// A car at 60 m/s with a driver and a passenger, both shooting out of it.
fn drive(w: &mut World, car: u16, ms: u64, from: u64, speed: f32) {
    w.run(ms, |w| {
        let x = (w.now - from) as f32 / 1000.0 * speed;
        let pose = Pose { vel: [speed, 0.0, 0.0], flags: F_VEHICLE, ..at(x) };
        w.walk(0, pose);
        w.walk(1, pose);
        w.walk(2, Pose { vel: [speed, 0.0, 0.0], ..at(x + 40.0) });
        if w.now % 50 == 0 {
            let l = w.local(0);
            w.cl[0].send_vehicle_move(car, Pose { vel: [speed, 0.0, 0.0], ..at(x) }, l);
        }
    });
}

#[test]
fn a_drive_by_from_a_fast_car() {
    const SPEED: f32 = 60.0;
    for (loss, seed) in [(0.0, 1), (0.15, 2), (0.30, 3)] {
        let mut w = players(Conditions::bad(loss), seed, &[0.0, 0.0, 40.0]);
        let ids = [w.id(0), w.id(1)];
        w.cl[0].claim(1, ENTITY_VEHICLE);
        stand(&mut w, &[0.0, 0.0, 40.0], 3_000);
        let car = w.cl[0].mine[&1];
        let l = w.local(0);
        w.cl[0].send_vehicle_move(car, at(0.0), l);
        stand(&mut w, &[0.0, 0.0, 40.0], 1_000);
        for i in 0..2 {
            let seat = i as i8 - 1;
            say(&mut w, i, EVENT_ENTER_VEHICLE, vehicle(car, seat));
            set(&mut w, i, NODE_VEHICLE, vehicle(car, seat));
            set(&mut w, i, NODE_MOTION, motion(MOTION_VEHICLE, 0, car, seat));
            set(&mut w, i, NODE_WEAPON, weapon(PISTOL, true));
        }
        w.cl[0].set_node(car, NODE_CONTROLS, controls(0.0, 1.0, 0.0, 0.0));
        let from = w.now;
        w.cl[2].remotes.get_mut(&car).unwrap().timeline.keep(400);
        for n in 0..20 {
            for i in 0..2 {
                say(&mut w, i, EVENT_SHOOT, shot([n as f32, 10.0, 0.0]));
            }
            drive(&mut w, car, 200, from, SPEED);
        }
        // Drawn a moment behind, the car stays on its way however bad the network, and the two in it stay with it.
        let mut worst = 0.0f32;
        for _ in 0..100 {
            drive(&mut w, car, 20, from, SPEED);
            let t = w.cl[2].server_now(w.local(2)).unwrap().wrapping_sub(500);
            let seen = |net: u16| w.cl[2].remotes[&net].timeline.at(t).unwrap().pos[0];
            // The clock may be a few ms off: 60 mm each.
            let real = (w.now - from) as f32 / 1000.0 * SPEED - 0.5 * SPEED;
            worst = worst.max((seen(car) - real).abs());
            for id in ids {
                assert!((seen(id) - seen(car)).abs() < 3.0, "loss {loss}: {id} is {:.1} m from its seat", (seen(id) - seen(car)).abs());
            }
        }
        assert!(worst < 4.0, "loss {loss}: the car is {worst:.1} m off at {SPEED} m/s");
        drive(&mut w, car, 4_000, from, SPEED);
        for id in ids {
            let seen: Vec<f32> = events(&w.cl[2], id, EVENT_SHOOT).iter().filter_map(|e| read_shot(&e.1)).map(|p| p[0]).collect();
            assert_eq!(seen, (0..20).map(|n| n as f32).collect::<Vec<_>>(), "loss {loss}: the shots of {id}");
        }
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(node(&w.cl[2], *id, NODE_VEHICLE), Some(vehicle(car, i as i8 - 1)), "loss {loss}");
        }
        // The driver is shot at the wheel and falls out; the passenger stays, and the server has the wheel free.
        w.cl[1].send_blob(blob::KIND_HIT, &blob::hit(ids[0], 250, PISTOL));
        set(&mut w, 0, NODE_HEALTH, health(0, true));
        say(&mut w, 0, EVENT_LEAVE_VEHICLE, car.to_le_bytes().to_vec());
        set(&mut w, 0, NODE_VEHICLE, vehicle(0, 0));
        drive(&mut w, car, 4_000, from, SPEED);
        assert_eq!(node(&w.cl[2], ids[0], NODE_VEHICLE), Some(vehicle(0, 0)), "loss {loss}");
        assert_eq!(node(&w.cl[2], ids[1], NODE_VEHICLE), Some(vehicle(car, 0)), "loss {loss}");
        assert_eq!(w.core.entity_view(ids[1]).unwrap().vehicle, Some((car, 0)), "loss {loss}");
        assert_eq!(w.core.entity_view(ids[0]).unwrap().vehicle, None, "loss {loss}");
    }
}

/// A rifle emptied in one go reaches everyone whole; ten times that is held at the server's rate, and the next honest
/// shot still gets through.
#[test]
fn automatic_fire_passes_and_a_cheat_s_rate_does_not() {
    let calm = Conditions { delay_ms: 30, ..Conditions::PERFECT };
    let xs = [0.0, 5.0];
    let mut w = players(calm, 1, &xs);
    let id = w.id(0);
    for _ in 0..30 {
        say(&mut w, 0, EVENT_SHOOT, shot([20.0, 0.0, 0.0]));
        stand(&mut w, &xs, 70); // 14 a second
    }
    stand(&mut w, &xs, 1_000);
    assert_eq!(events(&w.cl[1], id, EVENT_SHOOT).len(), 30);
    assert_eq!(w.core.combat.shots_dropped, 0);
    for _ in 0..200 {
        say(&mut w, 0, EVENT_SHOOT, shot([20.0, 0.0, 0.0]));
        stand(&mut w, &xs, 10); // 100 a second
    }
    stand(&mut w, &xs, 3_000);
    let got = events(&w.cl[1], id, EVENT_SHOOT).len() - 30;
    assert!((60..=80).contains(&got), "the burst of 30 and 20 a second for 2 s: {got}");
    say(&mut w, 0, EVENT_SHOOT, shot([21.0, 0.0, 0.0]));
    stand(&mut w, &xs, 1_000);
    assert_eq!(read_shot(&events(&w.cl[1], id, EVENT_SHOOT).last().unwrap().1), Some([21.0, 0.0, 0.0]));
}

/// Three players throw at once; every throw and its blast reaches both others, once, the blast after the throw.
#[test]
fn grenades_from_three_sides() {
    for seed in 1..=3 {
        let xs = [0.0, 30.0, 60.0];
        let mut w = players(Conditions::bad(0.30), seed, &xs);
        for (i, x) in xs.iter().enumerate() {
            say(&mut w, i, EVENT_PROJECTILE, projectile(7, [*x, 0.0, 1.0], [0.0, 8.0, 6.0]));
        }
        stand(&mut w, &xs, 1_500);
        for (i, x) in xs.iter().enumerate() {
            say(&mut w, i, EVENT_EXPLOSION, explosion([*x, 12.0, 0.0], -1, 0));
        }
        stand(&mut w, &xs, 5_000);
        for i in 0..3 {
            for j in (0..3).filter(|j| *j != i) {
                let id = w.id(j);
                let kinds: Vec<u8> = w.cl[i].events.iter().filter(|e| e.0 == id).map(|e| e.2).collect();
                assert_eq!(kinds, [EVENT_PROJECTILE, EVENT_EXPLOSION], "seed {seed}: {i} of {j}");
            }
        }
    }
}

/// A player who is put into a car far away says the seat and the new place at once. The place goes in poses that may be
/// lost or come late; the seat must still be believed.
#[test]
fn a_seat_in_a_far_car_is_believed_whatever_comes_first() {
    let mut wrong = BTreeSet::new();
    for seed in 1..=60 {
        let mut w = players(Conditions::bad(0.30), seed, &[300.0, 0.0]);
        let id = w.id(1);
        w.cl[0].claim(1, ENTITY_VEHICLE);
        let park = |w: &mut World, ms: u64, x: f32| {
            w.run(ms, |w| {
                w.walk(0, at(300.0));
                w.walk(1, at(x));
                if let Some(car) = w.cl[0].mine.get(&1).copied().filter(|_| w.now % 50 == 0) {
                    let l = w.local(0);
                    w.cl[0].send_vehicle_move(car, at(302.0), l);
                }
            })
        };
        park(&mut w, 4_000, 0.0);
        let car = w.cl[0].mine[&1];
        set(&mut w, 1, NODE_VEHICLE, vehicle(car, 0));
        park(&mut w, 5_000, 302.0);
        if node(&w.cl[0], id, NODE_VEHICLE) != Some(vehicle(car, 0)) {
            wrong.insert(seed);
        }
    }
    assert!(wrong.is_empty(), "on foot for everyone though it sits in the car, seeds {wrong:?}");
}
