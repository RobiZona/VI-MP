//! `record`: everything one player's game sends (its poses, its vehicles' poses, state nodes, events) into a
//! `vimp-rec 2` file in `recordings/`, for `vimp-bot --replay` to play back (docs/RECORDING.md).

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use vimp_proto::rec::{self, Line};
use vimp_proto::Pose;

/// The longest a recording runs before it stops by itself (an hour; about 10 MB of a car at 60 poses a second).
pub const MAX_MS: u64 = 60 * 60 * 1000;

pub struct Recorder {
    pub path: PathBuf,
    out: BufWriter<File>,
    /// The server's clock at the start; a MOVE's and an EVENT's shared-clock time count from it.
    start: u64,
    /// The entities that have had their `ent` line (and their nodes as they stood).
    seen: BTreeSet<u16>,
    pub moves: u64,
    last_flush: u64,
}

/// A file name that stays in `dir`: letters, digits, `-` and `_` (the rest become `_`), and `.vrec`.
pub fn file_name(want: &str) -> Option<String> {
    let base = want.trim().trim_end_matches(".vrec");
    let s: String = base.chars().take(64).map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    (!s.is_empty() && s.chars().any(|c| c != '_')).then(|| format!("{s}.vrec"))
}

impl Recorder {
    pub fn start(dir: &Path, file: &str, player: u16, name: &str, now: u64) -> Result<Recorder, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        let path = dir.join(file);
        // Reserve the normalized name atomically, including across server processes.
        let f = File::options().write(true).create_new(true).open(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!("recordings/{file} already exists. Choose another recording name.")
            } else {
                format!("cannot write recordings/{file}: {e}")
            }
        })?;
        let mut out = BufWriter::new(f);
        writeln!(out, "{}", rec::header(player, name, now as u32)).map_err(|e| e.to_string())?;
        Ok(Recorder { path, out, start: now, seen: BTreeSet::new(), moves: 0, last_flush: now })
    }

    /// The server's clock now, from the start.
    pub fn since(&self, now: u64) -> u64 {
        now.saturating_sub(self.start)
    }

    /// A shared-clock time (u32, as the wire has it) from the start; one from before the start is at 0.
    fn at(&self, t: u32) -> u64 {
        (t.wrapping_sub(self.start as u32) as i32).max(0) as u64
    }

    /// Whether `net` still needs its `ent` line.
    pub fn new_entity(&self, net: u16) -> bool {
        !self.seen.contains(&net)
    }

    /// `net`'s `ent` line and its nodes as they stand.
    pub fn entity(&mut self, now: u64, net: u16, kind: u8, nodes: impl Iterator<Item = (u8, Vec<u8>)>) {
        self.seen.insert(net);
        let ms = self.since(now);
        self.put(ms, &Line::Ent { net, kind });
        for (node, data) in nodes {
            self.put(ms, &Line::Node { net, node, data });
        }
    }

    pub fn pose(&mut self, net: u16, t: u32, pose: Pose) {
        self.moves += 1;
        let ms = self.at(t);
        self.put(ms, &Line::Move { net, pose });
    }

    pub fn node(&mut self, now: u64, net: u16, node: u8, data: Vec<u8>) {
        let ms = self.since(now);
        self.put(ms, &Line::Node { net, node, data });
    }

    pub fn event(&mut self, net: u16, t: u32, event: u8, data: Vec<u8>) {
        let ms = self.at(t);
        self.put(ms, &Line::Event { net, event, data });
    }

    /// Written out at most every second (a crash loses at most that).
    pub fn flush_due(&mut self, now: u64) {
        if now.saturating_sub(self.last_flush) >= 1000 {
            self.last_flush = now;
            let _ = self.out.flush();
        }
    }

    pub fn finish(mut self) -> PathBuf {
        let _ = self.out.flush();
        self.path
    }

    fn put(&mut self, ms: u64, l: &Line) {
        let _ = writeln!(self.out, "{}", rec::line(ms, l));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_stay_in_the_folder() {
        assert_eq!(file_name("drive 1").as_deref(), Some("drive_1.vrec"));
        assert_eq!(file_name("../../etc/passwd").as_deref(), Some("______etc_passwd.vrec"));
        assert_eq!(file_name("a.vrec").as_deref(), Some("a.vrec"));
        assert_eq!(file_name("..."), None);
        assert_eq!(file_name(""), None);
    }

    #[test]
    fn a_recording_reads_back_with_its_times_from_the_start() {
        let dir = std::env::temp_dir().join(format!("vimp-rec-test-{}", std::process::id()));
        let mut r = Recorder::start(&dir, "t.vrec", 3, "Ana", 10_000).unwrap();
        r.entity(10_000, 3, vimp_proto::ENTITY_PLAYER, vec![(vimp_proto::NODE_VEHICLE, vimp_proto::vehicle(0, 0))].into_iter());
        let p = Pose { pos: [1.0, 2.0, 3.0], heading: 0.5, vel: [0.0; 3], flags: 0, rot: [0.0; 2], spin: None };
        r.pose(3, 10_050, p);
        r.pose(3, 9_990, p); // a pose stamped just before the start
        r.event(3, 10_100, vimp_proto::EVENT_JUMP, vec![]);
        r.node(10_120, 3, vimp_proto::NODE_WEAPON, vec![1, 2]);
        let path = r.finish();
        let got = rec::Recording::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((got.player, got.name.as_str()), (3, "Ana"));
        let times: Vec<u64> = got.lines.iter().map(|l| l.0).collect();
        assert_eq!(times, vec![0, 0, 0, 50, 100, 120]);
    }
}
