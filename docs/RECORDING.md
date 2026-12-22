# Recording a player for the bots

The server can record what one player's game sends while they play (walking, getting into a car, driving it,
getting out) and `vimp-bot --replay` plays that file back as another player, in a loop. A drive you did once
becomes a bot that drives the same way, as often as a test needs it: in its own car of the same model, with the
same path, speed, wheel, throttle, brake, lights and seat.

## Record

On a server you run (your own PC is fine), in the server's console:

```
record <id> [file]      start recording player <id> (the id is in the console's join line)
record stop [id]        end it (with one recording running, the id is not needed)
record list             what is being recorded, and the files there are
```

An admin can do the same in the game's chat: `/record` records yourself (`/record drive-port` names the file),
`/record stop` ends it. It needs the ACE `command.record`, like `kick` and `ban`.

The file goes in `recordings/` beside `server.cfg` (the working folder for a server started without one), named
`<file>.vrec`, or `<name>-<unix time>.vrec` without a name. A recording ends by itself when the player leaves, and
after an hour. If the resulting file name already exists, the server refuses to start and asks for another
name. This protects both active and completed recordings, including names that become identical after
unsupported characters are replaced with underscores.

What it keeps: the player's poses, state nodes and events, and the same of each vehicle the player gets into (from
the moment they are in it; a car they are in when the recording starts counts too). Other entities that player's
game hosts (traffic, NPCs) are left out. It is what the server received, before any culling: the bot replays the
exact poses the game sent, not what another player happened to see.

## Play it back

```
vimp-bot --server 127.0.0.1:7788 --replay recordings/drive-port.vrec --offset 0,4
```

The bot joins, claims one car of its own for each car in the recording (with the recorded model), and once the
server has given them ids it plays the file: its poses at their recorded times, the car's poses, the car's nodes
(wheel and pedals, lights and siren, damage...), getting in and out. After the last line it waits 1 s and starts
again.

- `--offset x,y` moves the whole recording that many metres, so the bot drives beside the route instead of on top
  of you.
- `--model 0x...` is the bot's ped. The recorded model and outfit are not used: a game cannot show a second
  Jason or Lucia. Without `--model`, the bot's usual model.
- `--names Rep` names the bot; `--seconds N` stops it (and takes its car with it).

For several bots, start one `vimp-bot --replay` per file, each with its own `--offset` and name.

The old client recording (`record=1` in a development build's `vimp.ini`, `vimp-rec-<name>.csv`, poses on foot
only) still plays with `--replay`.

## What it does not do

- The car's plate and dents are the bot's own (the server gives its car a plate; deformation blobs are not
  recorded).
- Shots and punches are replayed as events, but their targets are the recorded ones: they hit no one.
- On the jump back to the start of the loop the car is moved there at once; if the recording ends on foot and
  starts in the car, the bot is put in its seat without the getting-in animation.

## File format

Text, one line each, times in ms from the start (`proto/src/rec.rs` reads and writes it):

```
vimp-rec 2 player <net> name <name> t0 <shared clock at the start>
<ms> ent <net> <kind>                          an entity first seen (1 player, 2 vehicle); its nodes follow
<ms> move <net> x y z heading vx vy vz flags pitch roll [spin_pitch spin_roll spin_heading]
<ms> node <net> <node> <hex data>              a state node (docs/PROTOCOL.md), "-" when empty
<ms> event <net> <event> <hex data>
```

Net ids are the recording server's. The replay puts its own in where a node or an event names a vehicle (VEHICLE,
MOTION, ENTER_VEHICLE, LEAVE_VEHICLE) and moves MOTION's time to its round.
