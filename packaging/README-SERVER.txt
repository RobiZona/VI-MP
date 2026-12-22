VI:MP @VERSION@ - dedicated server (@PLATFORM@)
================================================

This archive is only the VI:MP server: no game, no launcher, no client. The server does not need GTA VI,
so any PC or VPS can host. Players join with the VI:MP launcher of the same release channel (Stable or Beta).
The full guide is https://vimp.app/host (docs/HOSTING.md in the source).

What you need
-------------
- Windows 10 or 11, 64-bit; or Linux, x86_64 or arm64, with glibc 2.35 or newer (Ubuntu 22.04 or newer,
  Debian 12 or newer, and most current distributions).
- One port, 7788 by default, open for UDP and TCP.
- curl, for the launcher's Public tab (sv_master 1). Windows has it; on Linux: apt install curl.

What is in it
-------------
  vimp-server         the server (vimp-server.exe on Windows)
  start.sh, start.bat starts it with server/server.cfg
  server/             server.cfg and the default resources (chat, player list and names, blips, voice, pvp,
                      admin...), plus two optional ones, off in server.cfg (a speedometer, and hello, an example)
  server.cfg.example  every setting with its default, commented
  cs/                 the C# host, for resources with server C# (vimp_csharp 1, needs the .NET runtime)
  licenses/, LICENSE, THIRD_PARTY.md   licences

Start it
--------
Windows: unzip the folder anywhere and double-click start.bat. Allow vimp-server on private and public
networks when Windows asks.

Linux:
    tar xzf VI-MP-server-v@VERSION@-linux-*.tar.gz
    cd VI-MP-server-v@VERSION@-linux-*
    ./start.sh

The console prints  VI:MP server "<name>" ... on 0.0.0.0:7788  once it runs, and takes commands (say,
kick, ban, unban, start/stop/restart <resource>...). Players type your address (IP:7788) in the launcher's
Direct connect.

Set it up
---------
Edit server/server.cfg: the name (sv_hostname), max players, password, spawn, the resources to start, and
sv_master 1 to appear in the launcher's Public tab. To use another port, change the number in both
endpoint_add_udp and endpoint_add_tcp, and open that one. Every setting: server.cfg.example.

Keep it running on Linux (systemd)
----------------------------------
Put the folder in /opt/vimp-server, then save this as /etc/systemd/system/vimp-server.service:

    [Unit]
    Description=VI:MP server
    After=network-online.target
    Wants=network-online.target

    [Service]
    WorkingDirectory=/opt/vimp-server
    ExecStart=/opt/vimp-server/start.sh
    Restart=on-failure
    User=vimp

    [Install]
    WantedBy=multi-user.target

and run: useradd -r -s /usr/sbin/nologin vimp; chown -R vimp /opt/vimp-server;
systemctl enable --now vimp-server. Its console: journalctl -u vimp-server -f.

Update
------
Stop the server and unpack the new release beside this folder. Copy your server folder (server.cfg,
resources, vimp.db, bans.json, player-ids.txt...) into the new one, over its example, and start the new one. Updating only
vimp-server and cs/ in place works too. A server and its players should be on the same version: each
player's launcher updates by itself on its channel.

JavaScript and C# resources
---------------------------
Off by default. vimp_js 1 runs the resources' server JavaScript in Node.js (18 or newer): put it in a
node folder beside vimp-server (Windows: node\node.exe; Linux: Node.js's own tarball unpacked as node, so
node/bin/node), or have node on the PATH. vimp_csharp 1 runs server C# in .NET 10: a dotnet folder beside
vimp-server (dotnet\dotnet.exe, or dotnet/dotnet on Linux), or dotnet on the PATH. On Windows the release's
VI-MP-runtimes zip has both: unpack it into this folder.
