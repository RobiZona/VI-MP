//! `--synctest --check`: one more client joins as a player who only watches, and once every lane has done its thing it
//! says which of them arrived as they should (judge.rs). No game: it checks the protocol and the server, over real
//! sockets, not what a game draws.

use std::net::{SocketAddr, UdpSocket};

use vimp_bot::judge::{Watch, WATCH_MS};
use vimp_bot::synctest::Kind;
use vimp_proto::client::Client;
use vimp_proto::{blob, Pose};

/// Bots that are not in by then are not coming (a full server, for one).
const JOIN_MS: u64 = 30_000;

pub struct Checker {
    sock: UdpSocket,
    cl: Client,
    watch: Watch,
    at: [f32; 3],
    greeted: bool,
    /// When the last bot started its lane.
    started: Option<u64>,
}

impl Checker {
    /// It stands at `at`: before the middle of the row (`Field::middle`).
    pub fn new(at: [f32; 3]) -> std::io::Result<Checker> {
        let sock = UdpSocket::bind("0.0.0.0:0")?;
        sock.set_nonblocking(true)?;
        Ok(Checker { sock, cl: Client::new("synctest-judge"), watch: Watch::default(), at, greeted: false, started: None })
    }

    /// One send; `playing`: every bot is on its lane. The exit code once it is done.
    pub fn step(&mut self, server: SocketAddr, clock: &dyn Fn() -> u64, playing: bool, lanes: &[Kind]) -> Option<i32> {
        let mut buf = [0u8; 1500];
        while let Ok((n, _)) = self.sock.recv_from(&mut buf) {
            let now = clock();
            self.cl.on_datagram(&buf[..n], now);
            self.watch.look(&mut self.cl, now);
        }
        self.cl.blobs.clear();
        let now = clock();
        if let Some(why) = &self.cl.refused {
            eprintln!("check: the judge was refused: {why}");
            return Some(1);
        }
        if let Some(id) = self.cl.id {
            if !self.greeted {
                self.greeted = true;
                self.cl.send_blob(blob::KIND_HELLO_PLATES, &[]);
            }
            self.cl.send_move(id, Pose { pos: self.at, ..Pose::default() }, now);
            if playing && self.started.is_none() {
                self.started = Some(now);
                println!("check: watching {} lanes for {} s", lanes.len(), WATCH_MS / 1000);
            }
        }
        for d in self.cl.tick(now) {
            let _ = self.sock.send_to(&d, server);
        }
        match self.started {
            Some(t) if now >= t + WATCH_MS => {
                let _ = self.sock.send_to(&self.cl.bye(), server);
                Some(self.report(lanes))
            }
            None if now >= JOIN_MS => {
                eprintln!("check: not everyone got in within {} s: is the server full? (sv_maxclients, at least {})", JOIN_MS / 1000, lanes.len() + 1);
                Some(1)
            }
            _ => None,
        }
    }

    fn report(&self, lanes: &[Kind]) -> i32 {
        let verdicts = self.watch.report(lanes);
        let bad = verdicts.iter().filter(|v| !v.problems.is_empty()).count();
        for v in &verdicts {
            match v.problems.as_slice() {
                [] => println!("check: PASS {}", v.kind.name()),
                p => println!("check: FAIL {}: {}", v.kind.name(), p.join("; ")),
            }
        }
        println!("check: {} of {} lanes pass", verdicts.len() - bad, verdicts.len());
        i32::from(bad > 0)
    }
}
