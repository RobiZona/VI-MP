# Installer and vimp:// links

## The installer

Every release carries `VI-MP-Setup-v<version>-windows-x64.exe` beside the zip. `.github/workflows/release.yml`
builds it with Inno Setup from the same folder as the zip (`packaging/installer.iss`), and
`vimp.app/download` hands it out when a release has one (the zip otherwise).

- Asks first: only for me (no admin rights, `%LOCALAPPDATA%\Programs\VI-MP`, the default) or for everyone on the PC
  (admin, `Program Files\VI-MP`; that folder is made writable for the PC's users so updates need no admin).
- Start menu shortcut, a desktop shortcut (a checkbox, on by default), VI:MP opens at the end.
- Registers `vimp://` links (below).
- Settings > Apps > VI:MP uninstalls it. `server\` (the example server, perhaps edited) is kept; config.ini
  lives in `%APPDATA%\VI:MP` and is kept too.
- Updates keep coming from the updater (docs/UPDATES.md), into the same folder: the installer is only for the
  first time. Running a newer Setup over an install also works (it asks to close VI:MP first). After an
  update, vimp.exe writes its version into the installer's entry in Settings > Apps (`cli/src/link.rs`).
- Not signed yet: SmartScreen says "Windows protected your PC" (More info > Run anyway), as for the zip.
  Turning signing on (release.yml) must sign the Setup as well.

Built by hand: `tools\package-release.ps1 ...` as in docs/UPDATES.md, then
`iscc /DVersion=0.3.0 /DNumVersion=0.3.0.0 /DSrc=<dist\VI-MP-v0.3.0-windows-x64, full path> /DOutDir=dist packaging\installer.iss`.

## vimp:// links

`vimp://connect/<host>:<port>` opens VI:MP on that server (the port may be left out: 7788). vimp.app's server
list has a Join button with one for each server.

- Windows runs `vimp.exe "<link>"` (`HKCU\Software\Classes\vimp`). The installer registers it, and so does every
  start of the window (any copy, a zip folder too; the last one started gets the links). Dev builds do not.
- A public server (on the masterlist, as vimp.app's Join buttons are) with no password, room and a version no newer than yours
  is joined at once, as its Connect button would. Any other server opens selected, with its Connect button: any
  web page can open a link, so only servers anyone could pick in the Public tab join by themselves. A server not
  in the lists lands in Direct connect after 10 s.
- When a window is already open, the new vimp.exe leaves the server in `%LOCALAPPDATA%\ViMP\link.txt` and quits;
  the open window takes it (it holds the mutex `ViMP-window`, which the installer also checks) and comes to
  the front.
- Only `host:port` with letters, digits, dots and dashes passes (`link::server`); anything else opens the
  window without a server.
