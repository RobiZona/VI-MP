//! A number each player keeps on this server: the first license seen here is 1, the next new one 2, and so on. A
//! player's id in the session (the one `kick` takes, and their entity's net id) changes with every join; this one does
//! not, so a roleplay server's staff, logs and scripts can name a player by it. Scripts read it as the `uid:<n>`
//! identifier (last in GetPlayerIdentifiers), `/id` tells the player theirs, and `kick`, `ban` and `uid` take
//! `uid:<n>` for someone who is on now. A game that sends no install key has no license, and so no number.
//!
//! The numbers live in player-ids.txt beside server.cfg, one per line (`<n> <license> <unix seconds first seen>`),
//! written again whole when a new one is given (a temporary file, then renamed over the old one). A number is never
//! given twice. A file that cannot be read stops the server, as bans.json does: numbers given again from 1 would
//! name other players. Without server.cfg they last until the server stops.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The file beside server.cfg.
pub const FILE: &str = "player-ids.txt";

#[derive(Default)]
pub struct Uids {
    /// By license (40 hex digits): the number and the unix seconds it was given.
    by_license: HashMap<String, (u32, u64)>,
    /// The next number to give.
    next: u32,
    path: Option<PathBuf>,
}

impl Uids {
    /// The numbers in `path` (none if it is not there yet).
    pub fn load(path: &Path) -> Result<Uids, String> {
        let mut u = Uids { path: Some(path.to_path_buf()), ..Uids::default() };
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(u),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let w: Vec<&str> = line.split_whitespace().collect();
            let num = w.first().and_then(|x| x.parse::<u32>().ok()).filter(|&x| x > 0);
            let license = w.get(1).and_then(|l| crate::keys::clean(l));
            match (num, license) {
                (Some(num), Some(license)) => {
                    let since = w.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
                    if u.by_license.values().any(|(x, _)| *x == num) {
                        return Err(format!("{} line {}: number {num} is given twice", path.display(), n + 1));
                    }
                    u.by_license.insert(license, (num, since));
                    u.next = u.next.max(num);
                }
                _ => return Err(format!("{} line {}: not `<number> <license> [unix seconds]`", path.display(), n + 1)),
            }
        }
        Ok(u)
    }

    /// Whether the numbers outlive a restart (a file was given).
    pub fn kept(&self) -> bool {
        self.path.is_some()
    }

    pub fn len(&self) -> usize {
        self.by_license.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_license.is_empty()
    }

    /// The number of a license, if it has one.
    pub fn get(&self, license: &str) -> Option<u32> {
        crate::keys::clean(license).and_then(|l| self.by_license.get(&l)).map(|(n, _)| *n)
    }

    /// The license that has number `n` (40 hex digits).
    pub fn license_of(&self, n: u32) -> Option<&str> {
        self.by_license.iter().find(|(_, (x, _))| *x == n).map(|(l, _)| l.as_str())
    }

    /// The number of a license, given now if it is new (`now`: unix seconds). None: not a license. The bool: new, and
    /// the Result whether the file could be written (always Ok when it was not new).
    pub fn assign(&mut self, license: &str, now: u64) -> Option<(u32, bool, Result<(), String>)> {
        let license = crate::keys::clean(license)?;
        if let Some((n, _)) = self.by_license.get(&license) {
            return Some((*n, false, Ok(())));
        }
        self.next = self.next.checked_add(1)?;
        let n = self.next;
        self.by_license.insert(license, (n, now));
        Some((n, true, self.save()))
    }

    /// Writes the file again (nothing without one).
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        let mut rows: Vec<(&String, &(u32, u64))> = self.by_license.iter().collect();
        rows.sort_by_key(|(_, (n, _))| *n);
        let mut text = String::from(
            "# VI:MP player numbers (server/src/uids.rs): <number> <license> <unix seconds first seen>.\n\
             # A number is never given twice. Scripts see it as the uid:<number> identifier.\n",
        );
        for (l, (n, since)) in rows {
            text.push_str(&format!("{n} {l} {since}\n"));
        }
        let tmp = path.with_extension("txt.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
}

/// `uid:12` -> 12.
pub fn parse(s: &str) -> Option<u32> {
    s.trim().strip_prefix("uid:").and_then(|n| n.parse::<u32>().ok()).filter(|&n| n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lic(c: char) -> String {
        std::iter::repeat_n(c, 40).collect()
    }

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("vimp-uids-{}-{}", std::process::id(), std::thread::current().name().unwrap_or("t").replace("::", "-")));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn numbers_are_given_once_and_kept() {
        let path = dir().join(FILE);
        let mut u = Uids::load(&path).unwrap();
        assert!(u.is_empty() && u.kept());
        let (a, new, saved) = u.assign(&lic('a'), 100).unwrap();
        assert_eq!((a, new), (1, true));
        assert!(saved.is_ok());
        assert_eq!(u.assign(&format!("license:{}", lic('b').to_uppercase()), 200).unwrap().0, 2);
        // The same license again, in either form: the same number, nothing new.
        let (again, new, _) = u.assign(&format!("license:{}", lic('a')), 300).unwrap();
        assert_eq!((again, new), (1, false));
        assert_eq!(u.get(&lic('b')), Some(2));
        assert_eq!(u.license_of(2), Some(lic('b').as_str()));
        assert_eq!(u.license_of(9), None);
        assert_eq!(u.assign("not a license", 1), None);

        // After a restart: the same numbers, and the next one goes on from the highest.
        let mut u = Uids::load(&path).unwrap();
        assert_eq!(u.len(), 2);
        assert_eq!(u.get(&lic('a')), Some(1));
        assert_eq!(u.assign(&lic('c'), 400).unwrap().0, 3);
    }

    #[test]
    fn a_removed_line_does_not_give_its_number_again() {
        let path = dir().join(FILE);
        std::fs::write(&path, format!("# hand-edited\n7 {} 1\n2 {} 2\n", lic('a'), lic('b'))).unwrap();
        let mut u = Uids::load(&path).unwrap();
        assert_eq!(u.assign(&lic('c'), 3).unwrap().0, 8);
    }

    #[test]
    fn a_bad_file_is_refused() {
        let d = dir();
        let path = d.join(FILE);
        std::fs::write(&path, "1 nothex\n").unwrap();
        assert!(Uids::load(&path).is_err());
        std::fs::write(&path, format!("1 {}\n1 {}\n", lic('a'), lic('b'))).unwrap();
        assert!(Uids::load(&path).err().unwrap().contains("twice"));
        std::fs::write(&path, format!("0 {}\n", lic('a'))).unwrap();
        assert!(Uids::load(&path).is_err());
    }

    #[test]
    fn without_a_file_they_last_until_the_server_stops() {
        let mut u = Uids::default();
        assert!(!u.kept());
        assert_eq!(u.assign(&lic('a'), 1).unwrap(), (1, true, Ok(())));
    }

    #[test]
    fn uid_words() {
        assert_eq!(parse("uid:12"), Some(12));
        assert_eq!(parse(" uid:3 "), Some(3));
        assert_eq!(parse("uid:0"), None);
        assert_eq!(parse("12"), None);
        assert_eq!(parse("uid:x"), None);
    }
}
