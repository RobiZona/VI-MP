# Public server list (masterlist heartbeat)

A server can ask to appear in the launcher's **Public** tab. It does so by sending a small heartbeat to the
masterlist about once a minute. This is **off by default**, so a private or test server is never listed by
accident.

## Turning it on

In `server.cfg`:

```
sv_hostname "My VI:MP server"
sv_maxclients 32
endpoint_add_udp "0.0.0.0:30120"

set sv_master 1
# Optional: another masterlist (http or https)
# set sv_masterUrl "https://masterlist.vimp.app/heartbeat"
```

| Convar | Default | Meaning |
|---|---|---|
| `sv_master` | `0` | `1` sends the heartbeat; `0` (or unset) sends nothing |
| `sv_masterUrl` | `https://masterlist.vimp.app/heartbeat` | Where the heartbeat goes. Only `http://` and `https://` URLs are accepted |

The server must listen on an address other players can reach (`0.0.0.0`, with the UDP port and the TCP port of
the same number open in the firewall). If it listens on `127.0.0.1` only, the server warns in its window. A listed
server also asks the home router to forward both ports to it (UPnP) and logs what came of it, one `upnp:` line,
again only when that changes ([HOSTING.md](HOSTING.md#2-let-players-in-ports-firewall-router)).

## What is sent

A `POST` with a JSON body, every 60 seconds (sooner if the masterlist's `ttl` is under two minutes), starting
right after the server starts:

```json
{"name":"My VI:MP server","port":30120,"players":3,"max_players":32,"version":"0.2.5-beta.4","locked":false}
```

- `name` comes from `sv_hostname` (or `--name`), without FiveM colour codes (`^0`..`^9`) or control
  characters, at most 64 characters.
- `port` is the port the server listens on, `players` the players connected now, `max_players` comes from
  `sv_maxclients` (or `--max`), and `version` is the server's version.
- `locked` is `true` when players need a password to join (`sv_password` or `--password`), else `false`. The
  password itself is never sent.

Nothing else is sent: no Windows user name, no file paths, no e-mail. The masterlist sees the IP address the
request comes from, as any server you connect to does, and that is the address it lists and checks. So the
heartbeat goes out over IPv4 (`curl -4`): on a host that also has IPv6 it would otherwise leave from the IPv6
address, which a server listening on `0.0.0.0` does not answer, and the server would never be verified. Only when
the host has no IPv4 route at all is the heartbeat sent again without that restriction.

The masterlist answers `{"ok":true,"verified":true|false,"ttl":120}`. `verified` tells whether the masterlist
could reach the server back on that port; `ttl` is how many seconds the entry stays listed without another
heartbeat.

## The server's log

One line at start (`masterlist: off ...` or `masterlist: publishing to ...`), then one line only when the
outcome changes, for example:

```
masterlist: listed (verified)
masterlist: heartbeat failed: Failed to connect to masterlist.vimp.app port 443
masterlist: listed (verified)
```

The heartbeat runs `curl` (Windows' own `curl.exe`; on Linux the one in `PATH`, which must be installed) on a thread of its own, so a slow or unreachable masterlist never
delays the game's tick.
