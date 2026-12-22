//! `vimp://` links: a web page (the server list on vimp.app) opens VI:MP on a server with
//! `vimp://connect/<host>:<port>`. Windows starts `vimp.exe "<link>"` (the command under
//! HKCU\Software\Classes\vimp, put there by the installer and by every start of the window); the window opens on
//! that server. A public server (masterlist) with no password, room and a version no newer than ours is joined at once; any other
//! waits for the player's Connect, as any page can open a link (launcher/app.js findLink).
//!
//! When a window is already open (it holds the mutex `ViMP-window`, which the installer also checks before it
//! replaces files), the new vimp.exe leaves the server in `%LOCALAPPDATA%\ViMP\link.txt` and quits; the open
//! window takes it from there and comes to the front.

/// The server a link names, as `host:port` (port 7788 when the link has none). Accepted:
/// `vimp://connect/1.2.3.4:7788`, `vimp://join/play.example.com`, `vimp://1.2.3.4:7788/`, `vimp:connect/...`.
/// Anything else (a path, a query, odd characters, a bad port) is refused.
pub fn server(link: &str) -> Option<String> {
    let link = link.trim().trim_matches('"');
    let rest = link.get(..5).filter(|s| s.eq_ignore_ascii_case("vimp:")).map(|_| &link[5..])?;
    let rest = rest.trim_start_matches('/');
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let first = parts.next()?;
    let addr = if first.eq_ignore_ascii_case("connect") || first.eq_ignore_ascii_case("join") { parts.next()? } else { first };
    if parts.next().is_some() {
        return None;
    }
    let (host, port) = match addr.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok().filter(|p| *p != 0)?),
        None => (addr, crate::DEFAULT_PORT),
    };
    let ok_host = !host.is_empty()
        && host.len() <= 253
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-']);
    ok_host.then(|| format!("{}:{port}", host.to_ascii_lowercase()))
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    /// The installer's AppId (packaging/installer.iss): its entry in Settings > Apps.
    const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{0767E210-0E9A-4B74-94F6-4F7BA823E0AA}_is1";
    const MUTEX: &str = "ViMP-window";

    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const KEY_READ: u32 = 0x2_0019;
    const KEY_WRITE: u32 = 0x2_0006;
    const REG_SZ: u32 = 1;
    const RRF_RT_REG_SZ: u32 = 2;
    const ERROR_ALREADY_EXISTS: u32 = 183;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegCreateKeyExW(key: isize, sub: *const u16, res: u32, class: *const u16, opts: u32, sam: u32, sa: *const c_void, out: *mut isize, disp: *mut u32) -> i32;
        fn RegOpenKeyExW(key: isize, sub: *const u16, opts: u32, sam: u32, out: *mut isize) -> i32;
        fn RegSetValueExW(key: isize, name: *const u16, res: u32, kind: u32, data: *const u8, len: u32) -> i32;
        fn RegGetValueW(key: isize, sub: *const u16, name: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, len: *mut u32) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(pid: u32) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(sa: *const c_void, owner: i32, name: *const u16) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// A REG_SZ value under HKCU, None if the key or the value is not there.
    fn get(sub: &str, name: &str) -> Option<String> {
        let (sub, name) = (wide(sub), wide(name));
        let mut buf = vec![0u16; 2048];
        let mut len = (buf.len() * 2) as u32;
        let r = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, sub.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len)
        };
        if r != 0 {
            return None;
        }
        buf.truncate((len as usize / 2).saturating_sub(1));
        Some(String::from_utf16_lossy(&buf))
    }

    /// Sets REG_SZ values of a key under HKCU (made if missing). `""` as a name is the key's default value.
    fn set(sub: &str, values: &[(&str, &str)]) -> Result<(), String> {
        let mut key = 0isize;
        let s = wide(sub);
        let r = unsafe {
            RegCreateKeyExW(HKEY_CURRENT_USER, s.as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null(), &mut key, std::ptr::null_mut())
        };
        if r != 0 {
            return Err(format!("HKCU\\{sub}: error {r}"));
        }
        let mut out = Ok(());
        for (name, value) in values {
            let (n, v) = (wide(name), wide(value));
            let r = unsafe { RegSetValueExW(key, n.as_ptr(), 0, REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32) };
            if r != 0 {
                out = Err(format!("HKCU\\{sub} {name}: error {r}"));
            }
        }
        unsafe { RegCloseKey(key) };
        out
    }

    fn key_exists(sub: &str) -> bool {
        let mut key = 0isize;
        let s = wide(sub);
        let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, s.as_ptr(), 0, KEY_READ, &mut key) };
        if r == 0 {
            unsafe { RegCloseKey(key) };
        }
        r == 0
    }

    /// Makes `vimp://` open this vimp.exe, for this Windows user (no admin). Only writes when something differs,
    /// so a copy that was moved, or a second copy started last, takes the links over. Errors are only logged:
    /// links are a nicety.
    pub fn register(exe: &Path) {
        let exe = exe.display().to_string();
        let command = format!("\"{exe}\" \"%1\"");
        if get(r"Software\Classes\vimp\shell\open\command", "").as_deref() == Some(command.as_str()) {
            return;
        }
        let r = set(r"Software\Classes\vimp", &[("", "URL:VI:MP"), ("URL Protocol", "")])
            .and_then(|()| set(r"Software\Classes\vimp\DefaultIcon", &[("", &format!("\"{exe}\",0"))]))
            .and_then(|()| set(r"Software\Classes\vimp\shell\open\command", &[("", &command)]));
        if let Err(e) = r {
            eprintln!("vimp: could not register vimp:// links: {e}");
        }
    }

    /// After an update put a new version in the installer's folder, Settings > Apps shows the new number.
    pub fn note_version(exe_dir: &Path, version: &str) {
        if !key_exists(UNINSTALL_KEY) {
            return;
        }
        let Some(loc) = get(UNINSTALL_KEY, "InstallLocation") else { return };
        let same = |a: &Path, b: &Path| a.canonicalize().ok().is_some_and(|a| b.canonicalize().ok().is_some_and(|b| a == b));
        if !same(Path::new(loc.trim_end_matches('\\')), exe_dir) {
            return;
        }
        if get(UNINSTALL_KEY, "DisplayVersion").as_deref() != Some(version) {
            let _ = set(UNINSTALL_KEY, &[("DisplayVersion", version)]);
        }
    }

    /// Takes the window's mutex for as long as this process runs. False: a window is open already.
    pub fn first_window() -> bool {
        let name = wide(MUTEX);
        let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        // The handle is left open on purpose: it is the mark that a window runs, until the process ends.
        h.is_null() || unsafe { GetLastError() } != ERROR_ALREADY_EXISTS
    }

    fn mailbox() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("ViMP").join("link.txt"))
    }

    /// Hands a server to the window that is open. True once that window took it (within 3 s).
    pub fn hand_over(server: &str) -> bool {
        let Some(p) = mailbox() else { return false };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if std::fs::write(&p, server).is_err() {
            return false;
        }
        // The browser let us come to the front; pass that on, so the open window can.
        unsafe { AllowSetForegroundWindow(u32::MAX) };
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            if !p.exists() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // That window does not answer (closing, or stuck): this one opens it instead.
        let _ = std::fs::remove_file(&p);
        false
    }

    /// For the open window: a server another vimp.exe left, once.
    pub fn take() -> Option<String> {
        let p = mailbox()?;
        if !p.exists() {
            return None;
        }
        let text = std::fs::read_to_string(&p).ok();
        let _ = std::fs::remove_file(&p);
        // Checked again: anyone can write that file.
        super::server(&format!("vimp://{}", text?.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::server;

    #[test]
    fn links_name_one_server() {
        assert_eq!(server("vimp://connect/201.188.198.177:7788").as_deref(), Some("201.188.198.177:7788"));
        assert_eq!(server("VIMP://Connect/Play.Example.com:7790/").as_deref(), Some("play.example.com:7790"));
        assert_eq!(server("vimp://join/1.2.3.4").as_deref(), Some("1.2.3.4:7788"));
        assert_eq!(server("vimp://1.2.3.4:7799").as_deref(), Some("1.2.3.4:7799"));
        assert_eq!(server("vimp:connect/1.2.3.4:7799?from=web").as_deref(), Some("1.2.3.4:7799"));
        assert_eq!(server("\"vimp://connect/1.2.3.4:7788\"").as_deref(), Some("1.2.3.4:7788"));
    }

    #[test]
    fn odd_links_are_refused() {
        for bad in [
            "vimp://",
            "vimp://connect/",
            "vimp://connect/1.2.3.4:0",
            "vimp://connect/1.2.3.4:70000",
            "vimp://connect/1.2.3.4:x",
            "vimp://connect/a b:7788",
            "vimp://connect/1.2.3.4:7788/more",
            "vimp://connect/..\\x:7788",
            "vimp://connect/-x:7788",
            "vimp://connect/\"--larp=C:\\x\":7788",
            "http://1.2.3.4:7788",
            "vimp",
            "",
        ] {
            assert_eq!(server(bad), None, "{bad}");
        }
    }
}
