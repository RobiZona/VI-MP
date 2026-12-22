# Resource pages (NUI)

VI:MP shows a resource's `ui_page` with FiveM's NUI functions, so a resource can bring its own HTML menu or HUD.

The trainer (`vimp-trainer`, an F1 menu for vehicles, teleports, weapons and the server's time and weather) is a
resource of its own, kept and shipped apart from VI:MP: it is not in this repository, the example `server.cfg` or the
release. A server adds it like any resource (copy it into `resources` and `ensure vimp-trainer`).

The player's own pages from resources.vimp.app (kind `page`, no Lua) are shown by the same window, sandboxed apart
from the resources' pages: see RESOURCES.md, "Your own pages and theme".

## Preview a resource page without GTA VI

Use the local NUI preview (Python 3.9+) for UI assets you own or trust. It opens no game, loads no Lua, and does not connect
to a VI:MP server:

```sh
python3 tools/nui-preview/preview.py \
  --assets tools/nui-preview/example/html \
  --resource example \
  --fixture tools/nui-preview/example/fixture.json
```

Paste the printed `127.0.0.1` URL directly into your browser. Choose a fixture message and press **Send** to dispatch it to the resource's
`message` listener. Clicking **Close preview** in the sample calls the mock and adds a row to **Mock callback activity**.
For your resource, point `--assets` at its UI assets directory (not the server or resource root) and give an optional
`--page` relative to that directory. Relative paths and `/assets/...` both resolve inside that assets directory.

Keep the optional fixture JSON outside the assets directory. It supplies a list of labelled `messages` (each with a `payload`) and a `callbacks` object.
`GetParentResourceName()` returns the supplied resource name. A `fetch` POST to
`https://RESOURCE/callback` receives the named fixture response. Missing callbacks return 404. The preview never
uses the callback body, and the activity list shows names and success only. It serves trusted local UI files on
an ephemeral loopback port, with external network requests blocked by the preview page's CSP; vendor CDN assets
for the preview if needed. Press Ctrl+C to close the listener.

This is a browser mock. It does not emulate XHR/jQuery callbacks, in-game focus/input, cross-resource origins,
native rendering/CEF/WebView2 parity, or the real Lua callback implementation. Use the server preflight separately
to check manifest packaging.

## How resource pages work

FiveM draws every resource's `ui_page` with a Chromium inside the game. VI:MP uses the WebView2 that Windows already
has, in a window of its own over the game (decision of 2026-12-10, see FIVEM-COMPAT.md section 7):

1. The server sends a resource's client files, and its `ui_page` path as one more file (`__vimp_ui_page`). An older
   client keeps that as a file nobody reads.
2. When such a resource starts, vimp.asi (`client/nui.cpp`) starts `vimp.exe nui` once: the `vimp.exe` that started
   the game says where it is (`VIMP_NUI_HOST`; `nui_host` in `vimp.ini` also works). It listens on a free local
   port and hands it over with the game's window.
3. `vimp nui` (`cli/src/nui.rs`) opens a borderless, transparent, topmost window over the game's client area,
   which it follows at ~30 Hz. The window has no owner (issue #83): owned by the game's window from another
   process, it tied the two programs' input together and the game could hang as "not responding". It is shown only
   while the game is the program in use (not minimized, and the game or a focused page is the foreground window),
   hidden on alt-tab to anything else, and raised back to the top only when another program's topmost window
   covers it. Each change is logged (`window shown: ...` / `window hidden: ...`). Each resource's page runs as a
   cross-origin iframe of one root page (`http://nui.localhost/`), served from memory at its own FiveM-compatible origin
   `https://cfx-nui-<resource>/<file>` via WebView2's `WebResourceRequested` interceptor (with `http://nui.localhost/<resource>/<file>`
   kept as a fallback). This gives each resource isolated `localStorage`/`sessionStorage`/`IndexedDB`,
   root-relative paths (`/assets/...`), HTTP Range requests (`206 Partial Content`) for `<audio>`/`<video>`,
   and prevents one resource from touching the root page or another resource's DOM. `nui://<resource>/<file>`
   URLs are rewritten to `https://cfx-nui-<resource>/<file>` in HTML, CSS, and at runtime by the shim.
4. Into every HTML file goes a small script right after `<head ...>` (never before `<!DOCTYPE html>`):
   `GetParentResourceName()`, `invokeNative('openUrl', url)`, `nui://` URL rewriting, rate-limited JS error
   forwarding to the client log, and `fetch`/`XMLHttpRequest` (also jQuery's `$.post`) callback interception for
   `https://<resource>/<name>` (any method) and `https://cfx-nui-<resource>/<name>` (non-`GET`/`HEAD`/`OPTIONS`).
   `XMLHttpRequest` honors `responseType` (`json`, `text`, `arraybuffer`, `blob`). Calls go over verified
   `postMessage` to the root page, which assigns collision-free IDs and forwards JSON IPC to `vimp nui` and the
   game. The answer comes back as the response body (JSON, HTTP 200; an empty reply is `{}`).
   Callbacks are asynchronous and stop waiting after 30 seconds. `fetch` rejects with `TimeoutError` when there
   is no answer, and honors an `AbortSignal` before and during the request. `XMLHttpRequest` fires `timeout` with
   status 0 and honors a shorter nonzero `timeout` set before `send()` or an explicit `abort()`. Reopening an XHR, leaving its page,
   or dropping it retires the previous request; a late reply cannot resolve a newer one. Cancellation only
   stops waiting for a reply: it cannot undo or stop a Lua, JavaScript or C# handler that already started.
5. `SendNUIMessage(table)` encodes a Lua table as JSON and `SendNuiMessage(jsonString)` sends a raw JSON string
   directly (or encodes a table). Messages reach the page as a `message` event (`window.addEventListener('message')`).
   Messages sent before the page loads wait for it.
6. While no page has the focus the window lets the mouse through and never takes the keyboard. `SetNuiFocus(true,
   true)` brings it to the front (vimp.asi allows it to take the foreground) and gives the page both; the game does
   not get keys meanwhile, and key mappings (`RegisterKeyMapping`) wait. `SetNuiFocus(false, false)` gives the game
   the foreground back.
7. `SetNuiFocusKeepInput(true)`: with cursor-only focus (`SetNuiFocus(false, true)`), the NUI window takes mouse
   clicks using `WS_EX_NOACTIVATE` without stealing foreground keyboard focus from the game. With keyboard focus
   (`SetNuiFocus(true, ...)`), `vimp nui` takes foreground for typing while `RegisterKeyMapping` and voice PTT
   remain active. `GetNuiCursorPosition()` returns client-area pixel coordinates and `SetCursorLocation(x, y)`
   moves the cursor within normalized `[0..1]` bounds while the game or NUI window is in front.
8. `RegisterNuiCallback` is aliased to `RegisterNUICallback`, and `RegisterNuiCallbackType(name)` dispatches
   `__cfx_nui:<name>` local events. Callback errors are caught with `xpcall`, logged, and answered with `{}` so
   pending page promises never hang.

The frames on the socket are `u32 length`, then `u8 kind` and its fields (each `u32 length` and bytes):

| Kind | Way | Fields |
|---|---|---|
| 1 file | to the window | resource, path, bytes |
| 2 page | to the window | resource, ui_page path |
| 3 drop | to the window | resource |
| 4 message | to the window | resource, JSON |
| 5 focus | to the window | resource, keyboard `1`/`0`, cursor `1`/`0`, optional keepInput `1`/`0` |
| 6 reply | to the window | call id, text |
| 10 call | to the game | resource, callback name, body, call id |
| 11 hello | to the game | (none) |
| 13 log | to the game | resource, message (JS errors, rate-limited, max 512 chars), and for an uncaught error its stack (max 2,048 chars, may be empty), which makes it an `onClientScriptError` ([CLIENT-API.md](CLIENT-API.md#script-errors)) |
| 14 devtools | to the window | (none; opens WebView2 DevTools from the F8 console command `nui_devtools`) |
| 15 surface | to the game | in-game mode only: picture section, width, height, frame event, input section, input event |
| 16 surface off | to the window | in-game mode only: vimp.asi cannot show the pictures; back to the window over the game (none) |
| 17 console | to the game | resource, level (0 plain, 1 warning, 2 error), text: a line of the page's `console` (max 16,384 chars; 20 lines and 20 errors every 2 s per page) |
| 18 game view | to the game | first [live preview](#live-game-view-in-a-resource-page) request, open the shared section for this helper's process ID (none) |

### Links out of a page

A page cannot open a browser window of its own. `window.open(url)`, a link with `target="_blank"`, or
`window.invokeNative('openUrl', url)` hands the address to Windows instead (as the launcher's links do), so a
Discord invite opens the Discord app, or the default browser if Discord is not installed:

```js
window.open('https://discord.gg/your-invite'); // the Discord app, or the browser
```

- Only `https:`, `http:` and `discord:` addresses go out (no spaces or quotes, at most 2048 characters); `file:`,
  `ms-settings:` and every other scheme are dropped. At most one address a second.
- A page that tries to navigate the whole window away (`target="_top"`, `top.location = ...`) is stopped, and an
  allowed address goes to Windows the same way. A plain link inside a page's own iframe is not caught: use
  `window.open` or `target="_blank"`.
- The player's own pages are sandboxed without popups, so they cannot open links.

Limits, for now:

- The window mode does not work with the game in exclusive fullscreen (a window cannot be drawn over it). Larp's
  windowed and borderless modes are fine. The in-game mode below draws the pages into the game's own frame, which
  exclusive fullscreen shows.
- No DUI (pages drawn on textures in the world). Loading screens are below.
- With `SetNuiFocus(true, ...)` + `SetNuiFocusKeepInput(true)`, Windows delivers raw keyboard events to only one
  foreground window at a time; `RegisterKeyMapping` and voice PTT keep working, while full raw movement requires
  cursor-only focus (`SetNuiFocus(false, true)`).
- A page that holds the focus also covers the game's own cursor; the mouse is the page's until it lets go.

## The server's loading screen

A resource with FiveM's `loadscreen` in its `fxmanifest.lua` is the server's loading screen: its page covers the
game from the first moment of the join, through the server's checks (`playerConnecting`: a whitelist, a queue) and
while the resources start, until the player is in. The default one is `vimp-loadscreen` in
[server-data](https://github.com/VI-MP/server-data), in VI:MP's design.

```lua
loadscreen 'html/index.html'
loadscreen_manual_shutdown 'yes'   -- optional: only its script closes it
files { 'html/style.css', 'html/app.js', 'html/fonts/*.ttf' }
```

How it gets there before the player is in:

1. The server lists it at `/vimp/loadscreen.json` on its TCP port (the first started resource with `loadscreen`): the
   resource, the page, `manual`, what the page is told of the server (`sv_hostname`, `sv_projectDesc`, `tags`, the
   players and `sv_maxclients`) and its files with their SHA-256. It sends each at `/vimp/loadscreen/<sha256>`.
   These go as they are, not sealed with `resources.key`: they are what every player is shown anyway. The
   resource's scripts are not among them. Both need the server's password, as `/vimp/files.json` does.
2. When the player presses Connect, `vimp play` downloads them into
   `%LOCALAPPDATA%\ViMP\cache\loadscreen\<server key>\` (`files\`, `loadscreen.txt`, `server.json`;
   `cli/src/loadscreen.rs`) and hands the folder to the game (`VIMP_LOADSCREEN_DIR`). A server with none answers 404:
   its folder is removed.
3. The game shows the page as soon as it starts (`client/loadscreen.h`), and sends it `server.json` as its first
   message: `{ "type": "vimpServer", "hostname", "desc", "tags", "players", "max", "address" }`. Each step the server
   sends before it lets the player in comes as `{ "type": "vimpConnecting", "message": "..." }` (both also carry
   `eventName`, as FiveM's loading screen messages do).
4. The server sends the resource's files as any other, with one more: `__vimp_loadscreen` (its page, and `manual` on
   a second line). When it starts, the page that shows stays. A player who came without the folder (an older
   launcher, a server picked in the game) gets the page then. An older client keeps the file unread and shows no
   page, so it never shows a loading screen nothing would close.

While it shows, VI:MP draws none of its own interface over it (the join screen, the player list, the chat, the badge,
what resources draw), the chat does not open and the game gets no keys. It closes:

- once the player is in (every resource started and the world faded in, as VI:MP's join screen would close), unless
  the resource says `loadscreen_manual_shutdown 'yes'`; then its script closes it with `ShutdownLoadingScreenNui()`,
  or VI:MP does three minutes after the player is in;
- at once when the server refuses the player or the connection drops, so VI:MP's join screen says why;
- when its resource stops.

| Function (client) | Notes |
|---|---|
| `SendLoadingScreenMessage(msgOrJson)` | A message to the loading screen's page (a table is sent as JSON), as in FiveM. Returns false on a client without loading screens |
| `ShutdownLoadingScreenNui()` | Closes it, as in FiveM. FiveM's `ShutdownLoadingScreen()` is the game's own native and does not touch the page |
| `VimpIsLoadingScreenShown()` | VI:MP's own: whether it still shows. FiveM's `GetIsLoadingScreenActive()` is the game's native |

Not there: FiveM's `loadProgress` messages and `window.nuiHandoverData`. A page in the game's frame starts about a
second after the game: until then the game's world can show.

## Live game view in a resource page

The [game-view example](../examples/game-view/) shows a live phone preview. Copy that folder into the server's
`resources`, add `ensure game-view` to `server.cfg` and start the server. Join with `vimp.asi` and `vimp.exe` from
the same build. Type `/gameview` in chat or `gameview` in F8 to open the preview. Turn the camera and check that
the picture moves, the frame rate updates and the phone never appears inside itself. Run the command again to close
it. The demo leaves the game controls alone. Preview and loopback stay on the local PC.

| Chat command | Expected result |
|---|---|
| `/viewzoom 2` | Centre the preview at 2× digital zoom. Use `/viewzoom 1` to reset. |
| `/viewrtc` | Show the decoded video from two local WebRTC peers. Pan the camera and check the decoded frame rate. |
| `/viewshare` | Make your stream available to any player on this server until you stop it. |
| `/viewshare 7` | Restrict this stream to player 7. The invitation expires after 30 seconds by default. |
| `/viewwatch 3` | Watch player 3's stream. The previous `/viewaccept 3` command also works. |
| `/viewstop` | Stop publishing, leave a stream or close the local preview. |

Use the players' server IDs. The example supports one viewer at a time. A viewer chooses a stream without
another approval from the publisher. When the viewer leaves a public stream, the next viewer can join.
Leaving a restricted stream ends it. The publisher sees a waiting screen between viewers. Only the publisher
captures frames. The digital zoom survives a change from preview to sharing. CSS cropping stays local.

**Relay setup for two players.** The example uses existing server events for signalling and requires a TURN
relay for media. For a private test, set `GAME_VIEW_TURN_URL` (such as `turn:relay.example.org:3478`),
`GAME_VIEW_TURN_USERNAME` and `GAME_VIEW_TURN_CREDENTIAL` in the server process environment before startup.
Use temporary test credentials. For public use, have a server-side provider cache short-lived credentials for
each player. Read the cache synchronously in `Config.GetTurn(player)` in `config.lua` so the handler never
yields during a viewer change. Return a table with a list of TURN `urls`, a `username` and a
`credential`. Never embed secrets in the shared script. The server sends these fields to the corresponding
client. The example refuses remote streaming when the relay is missing or fails. See [Security](SECURITY.md).

The invitation cooldown and lifetime default to 10 and 30 seconds in `config.lua`. A disconnected peer
has five seconds to recover. A failed connection closes immediately.

In the resource's HTML, give the canvas a box with a definite size. CSS can fill a portrait display with the
centre of the landscape picture while preserving its proportions.

```html
<canvas id="camera" style="width: 270px; height: 480px; object-fit: cover"></canvas>
<script>
const preview = Vimp.createGameView(document.querySelector('#camera'), {
    fps: 30,
    onError(error) { console.error(error.message); }
});
// Also call preview.destroy() when hiding the phone.
window.addEventListener('pagehide', () => preview.destroy());
</script>
```

- `Vimp.createGameView(canvas, options)` owns the canvas's WebGL 2 context and draws each new picture. Use a
  dedicated canvas. Its drawing buffer follows the picture size.
- `preview.setZoom(factor)` returns the applied factor (1–5). The shader zooms around the centre on the next
  draw. This changes the canvas pixels without moving the game camera.
- Call `preview.captureStream(fps)` after the first frame to get a video-only `MediaStream` for WebRTC. The
  optional rate defaults to the view's target and cannot exceed it. The stream includes shader zoom and the
  **whole canvas**, including edges hidden by CSS. A receiver may decode a smaller frame. Stop the tracks
  and close your peer connection when finished. Destroying the view stops its original video tracks.
- `Vimp.createGameTexture(gl, options)` supplies a `WebGLTexture` in an existing WebGL 1 or 2 context for custom
  drawing. Sample `view.texture` in your shader. The top left is `(0, 0)`, the format is RGBA8 and the texture
  uses linear filtering and clamp-to-edge wrapping without mipmaps.
- Both return a handle immediately. Its `width` and `height` start at zero. Optional `onFrame(view)` runs after
  each upload or draw. The `fps` target defaults to 30 and is limited to 1–30. Actual delivery depends on the
  game, the GPU and WebView2. Starting a view can throw. Later failures, including five seconds without a frame,
  stop the view and call `onError(error)` if supplied. A synchronous exception in `onFrame` does the same.
- Keep one view or texture active per resource iframe. Call `view.destroy()` to stop requests and delete the
  texture. It is safe to call again. Hiding a canvas with CSS alone leaves the view running.

The source is the player's current game frame, including any game HUD already drawn. VI:MP reads the Direct3D 12
back buffer asynchronously before drawing resource pages. The view fits within 1280 × 720 and preserves aspect
ratio. For larger supported SDR buffers, a Direct3D pass filters the image before readback. A worker can also
filter on the CPU when GPU scaling is unavailable. The helper copies the latest frame from local shared memory
to a read-only WebView2 buffer for the requesting iframe to upload to WebGL. A slow page skips missed pictures.
The helper tags each new session so a late capture from a previous view cannot supply its first frame.
When a second capture is due while the worker is reading, the GPU can use a spare readback buffer of up to
3.52 MiB. The client releases idle readback buffers and scaling textures after three seconds of inactivity
while the game keeps presenting. There is still a GPU readback and upload. The game view requires the normal
`https://cfx-nui-<resource>` page and in-frame rendering. HDR10, overlay and window fallback modes, and personal
pages do not support it.
## Measuring the in-frame compositor

Open the page to test, then use **F8 → `profiler nui 10`**. After the capture finishes, use `profiler view` for
a local summary, or `profiler save nui-test` for a Chrome/Perfetto trace. `profiler record stop` ends it early.
The recording contains no page pixels, URLs, messages, resource names or user data. It keeps the last 4096
sampled game Presents. A reused image is not evidence of a newly painted page. An unchanged WebView picture is
not republished by the helper; this trace does not measure the browser's animation loop directly.

The trace distinguishes a new picture from redrawing the previous one, coalesced publications, pictures taken
but not drawn, surface/texture readiness, fence skips, copied pixel bytes, and failed or non-OK Presents.
Its timings measure CPU work and helper publication to compositor submit, **not** GPU execution, actual
display time, or game FPS for unobserved paths. Timestamp and sequence metadata are optional; mixed older
helpers still draw normally. The helper stamps only changed pictures in shared memory; no trace is retained without
the F8 command. The layered-window fallback and the macOS launcher are not measured.

## In-game mode (always on)

The pages are drawn into the game's own frame, FiveM-style, instead of in a
window over it, and the game keeps the foreground the whole time: no hitch when a page takes or gives back the keyboard, and every
key reaches the page from the game's own message queue (nothing is polled). There is no switch: the window mode above
is what it falls back to. Resources change nothing: `SetNuiFocus`, `SetNuiFocusKeepInput`, `GetNuiCursorPosition` and
`SetCursorLocation` keep their meaning.

WebView2 cannot render off-screen the way CEF's OSR does, so:

1. vimp.asi starts `vimp nui ... --surface`. The helper keeps its WebView2 window off every monitor, never active,
   with Chromium's occlusion throttling off (an off-screen window would otherwise stop drawing), at the scale of the
   game's monitor (`cli/src/nui_surface.rs`).
2. It captures that window with Windows.Graphics.Capture (a D3D11 texture per new picture; nothing when the page
   does not change; at most one each 4 ms, so a page's animation keeps up with the game instead of Windows' default
   of about 60 a second), copies it into a shared section of three slots (`Local\vimp-nui-surface-<pid>-<n>`, a new
   one per size) and announces it with frame 15. The slots are a lock-free triple buffer: the game always takes a
   whole, newest picture, with the rectangle that changed since the one it holds.
3. vimp.asi draws it into the game's frame (`client/nui_frame.cpp`). Neither
   ViceHook (its `drawImage` is a layered Direct2D window of its own) nor GTA VI's natives (no `DRAW_SPRITE`, no
   runtime texture dictionary) can put a picture inside the game's frame, so vimp.asi hooks the game's Direct3D 12
   swap chain the way FiveM's and ReShade's overlays do: the vtable slots of `IDXGISwapChain::Present` / `Present1`,
   `ResizeBuffers` / `ResizeBuffers1` and `SetColorSpace1`, and `ID3D12CommandQueue::ExecuteCommandLists` (to learn
   the game's queue), read from a swap chain and a queue of its own made on a hidden window and released at once. At
   each Present of the swap chain on the game's window it records one command list on the game's queue: the
   rectangle of the picture that changed goes into a texture of its own through an upload buffer (only that
   rectangle, copied straight from the slot), then a quad draws the texture over the back buffer with premultiplied
   alpha (`ONE` / `INV_SRC_ALPHA`), and the page's cursor when VI:MP draws it. Shaders are compiled into vimp.asi
   (`client/nui_frame.hlsl`, `nui_frame_shaders.h`). The render thread never waits for the helper and waits at most
   100 ms for the GPU (then that frame goes without the page); back buffer sizes, a new swap chain and a resize are
   followed. 8-bit and 10-bit SDR back buffers are drawn as they are, FP16 (scRGB) gets the page linearised; an HDR10
   output is not drawn on (the overlay is used).
   When the frame drawing falls back, `client/nui_surface.cpp` shows the picture with
   `UpdateLayeredWindowIndirect` in a layered, click-through, never-activated window on the game's client area, kept
   right above the game in the window order (as ViceHook's overlay keeps itself), straight from the slot (a DIB
   section on the shared section: no copy) and only the changed rectangle, from a thread of its own woken by the
   helper's frame event.
4. Input: a `WH_GETMESSAGE` hook on the game window's thread takes the messages a page with the focus should get
   out of the game's queue: keys and characters while it has the keyboard (the hook runs `TranslateMessage`, so dead
   keys and the keyboard layout work), mouse messages while it has the cursor. They go into a second shared section
   (`Local\vimp-nui-input-<pid>`, a ring) and the helper gives them to the page with the DevTools protocol
   (`Input.dispatchKeyEvent` / `Input.dispatchMouseEvent`, with `Emulation.setFocusEmulationEnabled` so the page
   acts focused). While a page has the keyboard without `SetNuiFocusKeepInput`, the game's own keys are blocked
   every frame (as `SetGameKeyboardBlocked`), key mappings and voice PTT wait, and the chat, console and settings
   menu ignore keys. When the raw mouse reader is filtered, the game window still receives `WM_INPUT`
   for normal message cleanup. The filter blocks mouse motion and clicks at the reader. Without that
   filter, the window hook continues to consume mouse input when the page owns it exclusively.
   A layer can read the raw mouse on a window and a thread of its own, which the game window's hook never sees:
   VODKA's mouse look registers the mouse with `RIDEV_INPUTSINK` on a message-only window and reads it with
   `GetRawInputData`, and polls the buttons with `GetAsyncKeyState`. So while a page holds the cursor without
   `SetNuiFocusKeepInput` (in either mode), or a resource has `SetGameMouseBlocked(true)`, vimp.asi empties what the
   game reads instead (`client/mouseblock.h`): every import of user32's `GetRawInputData` and `GetRawInputBuffer` in
   the game's and the layer's modules (not Windows', ViceHook's or ours) points at a filter that takes a mouse
   report's motion, buttons and wheel out, and the mouse buttons' `GetAsyncKeyState` reads "up" through the same
   filter as `phone_key` (`client/phone.h`). The imports are found by name: when another mod loaded first has pointed
   one at a hook of its own (Kerosene's `menu_keys_only`), the filter calls that hook and puts it back on unload, and
   `vimp.log` says so (`mouse: vodka.exe's GetRawInputData already went to Kerosene.asi, ...`). VI:MP never registers
   raw input itself (VODKA's thread gives the mouse back to the game window when another component does). `vimp.log`
   says which modules were pointed at the filter
   (`mouse: a page with the cursor keeps the raw mouse from vodka.exe ...`), which route the game first read the mouse
   through (`mouse: the game reads the mouse through GetRawInputData (vodka.exe)`), and, each time the mouse goes back
   to the game, how long it was kept and what was held back (`mouse: back to the game after 4.2 s (a page holds the
   cursor); held back: 312 raw report(s) through GetRawInputData, ...`).
5. The cursor is Windows' own: the player's arrow, at its size, moved by Windows whatever the game's frame rate. A game
   that steers the camera hides it and clips it to the middle of the window; while a page holds the cursor (with or
   without `SetNuiFocusKeepInput`) vimp.asi lifts that and shows the arrow (`client/syscursor.h`), and keeps what the
   game asks of it meanwhile through `SetCursor`, `ShowCursor`, `SetCursorPos` and `ClipCursor` (the imports of the
   game's and the layer's modules, as for the raw mouse above) until the page lets go. The camera reads raw input, so it
   is not affected. In a window the cursor can leave the game; in a game that fills its monitor it stays on it.
   vimp.log says which module it was taken from (`cursor: a page with the cursor gets Windows' own from vodka.exe ...`).
   Where Windows' cursor stays hidden all the same (a game that hides it another way),
   VI:MP draws an arrow of its own that the raw mouse moves: in the game's frame with the pages, or in a small layered
   window in the overlay. A game that reads the mouse on a thread of its own (a raw-input window, as VODKA's mouse
   look does; its SDL 3 only reads pads) leaves its window without `WM_INPUT`: the steps then come from a low-level
   mouse hook, set only while VI:MP's own cursor is the page's. If the hook fails, the client logs the
   Windows error and process USER object count, retries after two seconds and uses window motion where
   available. Error 1158 means the process exhausted its Window Manager handle allowance.
   In automatic mode a moving Windows pointer takes over again after Alt+Tab. If the game holds it
   at the centre during sustained raw movement, the page uses relative motion instead. Reopening
   the same resource restores its last cursor position within the current window bounds.
6. Display scaling (Windows at 125%, 150%, 200%...): the page and its picture are sized in real pixels of the
   game's client area. A game that is not per-monitor DPI aware gets its mouse messages and its client area in
   logical pixels (the real ones over the scale), so vimp.asi carries each mouse point from the game window's own
   pixels to real ones before it goes to the page, works in real pixels on its own thread (the overlay's windows,
   `SetCursorLocation`), and gives `GetNuiCursorPosition` back in the game window's pixels, as the window mode did.
   VI:MP's own cursor is drawn at the monitor's scale.

Falling back, frame -> overlay -> window, never back up within a session, each step with one line in vimp.log
saying why. The frame drawing gives way to the overlay window when:

- the game has not loaded Direct3D 12 (`d3d12.dll`, `dxgi.dll`), or the probe swap chain / queue cannot be made or
  their vtables cannot be written;
- the game's swap chain is not Direct3D 12 or not flip-model, its queue is not found in 600 frames, a Direct3D call
  of ours fails, the back buffer has a format we do not draw on or the output is HDR10;
- a page wants showing and no Present of the game was ready for us for 5 s (a swap chain of a kind the hook does not
  see);
- the device is removed, or anything of ours throws (an access violation included) while drawing: caught on the
  render thread, the hooks then pass everything through;
- the last session that tried it never confirmed it: before hooking, vimp.asi leaves `vimp-nui-frame-trial.txt`
  beside itself and deletes it after 600 frames drawn with a page (or when it gives up cleanly). If the game crashed,
  froze or was killed before that, the file is still there at the next start and the pages go to the overlay
  window until it is deleted (vimp.log says so).

A capture resize can retire a shared section before the game opens its announcement. Both readers skip obsolete
pictures and wait up to 750 ms for a usable section if the name is missing. A persistent miss or any other mapping
failure still falls back.

The vtables are put back when it gives way and when vimp.asi unloads. The in-game mode gives way to the window mode
for the rest of the session whenever a step of its own fails:

- the capture cannot start, or gives no picture within 10 s of a page being shown: the helper goes back to the
  window over the game; vimp.asi has not heard frame 15, so it is still in the window mode too;
- vimp.asi cannot open a section or the frame event's picture, make its window or bitmaps, start its thread or hook
  the game window's thread: its thread removes the hook and ends, vimp.asi sends frame 16 and the focus held again,
  and the helper shows its window over the game as in the window mode;
- an older vimp.exe never sends frame 15, and an older vimp.asi never asks for `--surface`.

If the helper ends, the pages end with it, as in the window mode (the hook stays but routes nothing).

Where it shows:

- Windowed and borderless windowed (the usual "fullscreen" of a modern game): yes, on whichever monitor the game
  is, following it when it moves or changes size, at that monitor's scale.
- **Exclusive fullscreen: yes in the frame drawing**: the pages are part of the game's own picture. Larp and
  VIctory present borderless anyway, so this matters for a layer or a setting that does not.
- **Recordings, OBS Game Capture, Discord / NVIDIA capture: they see the pages in the frame drawing** (the overlay
  window is only seen by a display or window capture).
- In the overlay (the fallback): exclusive fullscreen shows nothing (a layered window over a
  game in exclusive fullscreen is not drawn), while a page with the focus still takes its input; the window mode
  has the same limit. Play borderless then.
- Alt+Tab: in the frame the pages simply stay in the game's picture. In the overlay they stay right above the game
  in the window order, under the program in front, and VI:MP's own cursor is hidden while another program is in
  front.

Not tried in a game yet: whether filtering `GetRawInputData` and the buttons' `GetAsyncKeyState` (point 4) keeps the
camera still and the clicks out under a page in VODKA and larp (built from VODKA's source, `larp-hle` `mouselook.rs`
and `gameinput/mnk.rs`; if `vimp.log` says the game read nothing through them while the camera still turned, it reads
the mouse another way), whether Windows.Graphics.Capture gives pictures of a window kept off every monitor on every
driver (the 10 s fallback covers it if not), and how the capture's cost (one GPU-to-CPU copy and compare per change,
in the helper, and one `UpdateLayeredWindow` of the changed rectangle in the game) feels on a busy HUD, and display
scaling above 100% (point 6 above, built from Windows' rules and not yet seen on such a monitor).

Not checked anywhere, as nobody can run the game here (vimp.asi is not even built without the ViceHook SDK): that
larp's and VIctory's output is a DXGI flip-model swap chain on Direct3D 12 at all (nothing in ViceHook or VI:MP
touched the renderer before); that making a probe device and swap chain in the game's process does not upset the
layer (one that hooks DXGI's factory for its own swap chain sees ours too); that the game's queue is found (the
three ways are in `nui_frame.h`); how it behaves with frame generation (DLSS FG presents frames of its own, from
its own thread; such frames may go without the page); HDR (a 10-bit swap chain whose `SetColorSpace1` happened
before the hook is taken for SDR; the pages would look washed out); and how it lives next
to other Present hooks (RTSS, Steam, Discord, NVIDIA overlays: hooks by inline patch keep working with a vtable hook
and the other way round). Every one of these ends, at worst, in the overlay window with a line in vimp.log, except
a crash or a hang inside the driver, which the trial file turns into the overlay at the next start.

## Diagnosing a lost GPU device (Windows)

In F8, use `nui_gpu_diagnostics arm` **before** reproducing a device loss, then `nui_gpu_diagnostics status`
to read the one-shot result (`off` disarms). This is local only: no automatic log, GPU settings change, page
content, filenames, addresses, dumps or upload. It distinguishes a device removal from a slow/missing NUI
frame and reports which stage observed the removal plus a bounded summary of D3D12 DRED breadcrumbs
if the runtime already collected them. The explicit F8 status command reads it only after the renderer is inactive, not during Present,
fallback, or shutdown. DRED can be unavailable or empty; an incomplete command list is
evidence for triage, not a diagnosis of what caused the loss. Normal overlay fallback is unchanged.

## Functions added with it

Added for the first menu built on NUI (a trainer), and open to any resource:

| Function | Notes |
|---|---|
| `SendNUIMessage`, `SendNuiMessage`, `RegisterNUICallback`, `RegisterNuiCallback`, `RegisterNuiCallbackType`, `SetNuiFocus`, `SetNuiFocusKeepInput`, `IsNuiFocused`, `IsNuiFocusKeepingInput`, `GetNuiCursorPosition`, `SetCursorLocation`, `GetParentResourceName`, `invokeNative('openUrl', url)` | See NUI above |
| `CreateVehicle(model, x, y, z, heading)` | GTA VI makes vehicles over a few frames: the script's thread waits (call it from a thread or a callback). Returns 0 if the game would not make it |
| `DeleteEntity`, `DeleteVehicle` | The native takes a pointer; this hides it, as FiveM does |
| `GetGroundZFor_3dCoord(x, y, z)` | Returns `found, z`, as in FiveM |
| `GetVehiclePedIsIn(ped, last)` | On top of `GET_VEHICLE_PED_IS_USING` |
| `GetEntityModel(e)` | The whole 64-bit key (also available through the raw native) |
| `SetPlayerModel(player, model)` | GTA VI's own `SET_PLAYER_MODEL` does nothing in free roam. The client makes a ped of `model` (64-bit key: `"0x"` + 16 hex digits) where the player stands and moves the player's control into it; the body the game gave is kept hidden and comes back when its own model is asked for. Takes a few frames; on foot only. Returns true once asked. `GetPlayerModelChangeState()`: 0 none asked yet, 1 being made, 2 done, -1 the last one failed (the client log says why) |
| `GiveWeaponToPed(ped, weapon, ammo)` | GTA VI keeps weapons as inventory items: `weapon` is the item's hash (joaat of its `WEAPONSPEC_*` name, or that name), not a GTA V weapon hash. Only the player's own ped. Returns `true`, or `false` and why |
| `GetPlayerOutfitRefs()` | Read-only snapshot of the local player's base outfit asset references, not the current item/variant list. Returns an opaque ASCII string, or `nil, reason` (e.g. `busy`, `no outfit refs`, `unsupported build`). Requires `outfit_sync`; capture attempts are limited to once per 100 ms across resources. Call after the model finishes changing. Snapshots are tied to the build and model; store the string unchanged. |
| `SetPlayerOutfitRefs(snapshot)` | Dresses the local player from a `GetPlayerOutfitRefs()` snapshot: the model's look (its face, skin and base clothes) it was taken in, instead of the random one `SetPlayerModel` gives. For the same game build and model only. A load that did not finish in 15 s fails (-1); older clients could fail it at once, about every second call, so call it again on -1. Returns `true` while it loads, or `false, reason` (e.g. `busy`, `another model's snapshot`, `another build's snapshot`). `GetPlayerOutfitRefsState()`: 0 none asked yet, 1 loading, 2 done, -1 the last one failed (the client log says why). It replaces what the player wears: call it once `GetPlayerModelChangeState()` is 2, and `SetPlayerOutfit` after it for other clothes. Not defined in older clients. Not yet tried in a game. |
| `SetPlayerOutfit(items)`, `GetPlayerOutfit()` | What the player's own ped wears, as items of the game's item database (clothes, hair, beards). `SetPlayerOutfit({0x..., ...})` puts the whole list on (at most 64 item hashes; the rest comes off) and returns true, or false and why. `GetPlayerOutfit()` returns `{ { hash, variant, category }, ... }` as last read. The others see the change as any change of clothes. Compile-checked, not yet tried in a game. |
| `GetPlayerOutfitNow()` | Capture local outfit rows with hash, variant and category immediately. The category is zero if slot lookup is disabled or unavailable. The periodic cache and network schedule stay unchanged. A queued edit can take several frames to appear. |
| `GetPlayerOutfitComponents()` | Read the local MetaPed on supported builds. Each row has a hash and category. Repeated categories and components absent from outfit captures are possible. These rows lack variants and cannot be replayed as a complete saved outfit. |
| Live read limits | Both readers require outfit sync and a stable local ped. Each live reader allows one call per 100 ms per client across resources. Success returns a table, possibly empty. Failure returns nil and a reason such as busy or unavailable. Retry later on busy. Check for both functions on older clients and fall back to the cached reader. |

Natives GTA VI does not have, so resources must do without: `SetPedArmour` (no armour), ammo by weapon, `NetworkOverrideClockTime` (keep the clock on the server and set it in each game).
