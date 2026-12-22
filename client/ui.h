// ui.h: what VI:MP shows on screen while playing (not the F11 debug panel).
//
// - Name tags over each remote player: a dark plate with a slanted edge, the name, a health bar, and under it
//   the state and the distance; it shrinks and fades with distance, the edge turns orange for an armed
//   player and red for one that is down.
// - The connection badge, bottom left: the VI:MP wordmark, a dot (green connected, amber joining, red no
//   answer), the server, our name and the ping.
// - The player list, top right (players_key, F3 by default, shows and hides it), with ourselves first, then every
//   player in the server (roster.h): the ones in our range nearest first, with their distance, then the far ones.
// - Notices, top left, when the link drops or comes back (and for /car, drops, settings). Until 2026-12-12 also when
//   a player came into our range ("is near") or went out of it ("left"): a player 300 m away "left" while still in
//   the server. The server's own chat lines already say who joins and who leaves.
//
// This file turns the game's players into plain views; ui_kit.h draws them (the look, the typeface, the
// colours), and ui_preview.cpp draws the same views without the game.
//
// Included by vimp.cpp inside its anonymous namespace, after the remotes, the settings and worldToScreen;
// ui_kit.h and gamewindow.h are included at the top of vimp.cpp.
#pragma once

namespace ui {

// ---- settings (read once, from vimp.ini or VIMP_*) --------------------------------------------------
struct UiSettings {
    int listKey = VK_F3;         // players_key=F3
    float tagRange = 150.0f;     // tag_range: no tag past this many metres
    float scale = 1.0f;          // ui_scale: everything bigger or smaller
} s;

void load() {
    s.tagRange = static_cast<float>(std::atof(iniString("tag_range", "150").c_str()));
    s.scale = static_cast<float>(std::atof(iniString("ui_scale", "1").c_str()));
    if (s.scale < 0.5f || s.scale > 3.0f) s.scale = 1.0f;
    if (int vk = keyByName(iniString("players_key", "F3"))) s.listKey = vk;
    logf("ui: list key %s, tag range %.0f m, scale %.2f", keyIniName(s.listKey).c_str(), s.tagRange, s.scale);
}

// ---- the game window and text width ---------------------------------------------------------------
HWND g_game = nullptr;
int g_w = 1920, g_h = 1080;
uint64_t g_lastLook = 0;

void lookAtWindow(uint64_t now) {
    if (now - g_lastLook < 2000 && g_game) return;
    g_lastLook = now;
    HWND found = gamewindow::find();
    if (!found) return;
    g_game = found;
    RECT r;
    GetClientRect(g_game, &r);
    if (r.right > 100 && r.bottom > 100) { g_w = r.right; g_h = r.bottom; }
}

// ---- state ------------------------------------------------------------------------------------------
bool g_listShown = true;
int g_maxHealth = 100;  // the largest health seen (ours or anyone's): the full bar
// Every player in the server, us too (KIND_PLAYERS, roster.h). g_rosterOn false: no list from this server yet (an
// older one never sends it), so the player list has the players in range only, as before.
std::map<uint16_t, std::string> g_roster;
bool g_rosterOn = false;

void onRoster(const std::vector<uint8_t>& body) {
    if (!roster::parse(body, g_roster)) {
        logf("ui: a player list we could not read (%zu bytes)", body.size());
        return;
    }
    if (!g_rosterOn) logf("ui: the server lists every player (%zu now)", g_roster.size());
    g_voice.updateRoster(g_roster);
    g_rosterOn = true;
}

// A new session or none: the list of the server before is no longer true.
void rosterReset() {
    g_voice.resetSession();
    g_roster.clear();
    g_rosterOn = false;
}
int g_link = 0;  // 0 joining, 1 connected, 2 no answer, 3 refused (for the notices)
uint64_t g_linkSince = 0;

// A notice: `strong` (a name) then the rest, with the colour of its slanted edge. Also in vimp.log.
void notice(const std::string& strong, const std::string& rest, uint32_t colour) {
    if (!g_srvUi.part[serverui::kNotices]) kit::notify(strong, rest, colour);
    logf("ui: %s%s%s", strong.c_str(), strong.empty() ? "" : " ", rest.c_str());
}

uint64_t g_now = 0;

// What a player is doing, for the tag and the list (gender-neutral words), and its colour (0: none).
std::string stateText(const Remote& rm, uint64_t now, uint32_t& colour) {
    colour = 0;
    if (rm.haveHealth && rm.dead) { colour = kit::kDanger; return "down"; }
    if (now - rm.lastShot < 400) { colour = kit::kSunset; return "shooting"; }
    if (rm.aiming) { colour = kit::kSunset; return "aiming"; }
    if (rm.vehNet) return rm.seat < 0 ? "driving" : "passenger";
    if (rm.weapon) { colour = kit::kSunset; return "armed"; }
    return "";
}

float healthOf(const Remote& rm) {
    if (!rm.haveHealth) return -1;
    if (rm.dead) return 0;
    return std::clamp(static_cast<float>(rm.health) / static_cast<float>(g_maxHealth), 0.0f, 1.0f);
}

struct Cam {
    Vector3 pos, rot;
    float fov = 50.f;
};
// More tags at places in the world (drops.h: weapons on the ground), drawn with this frame's camera.
void (*g_extraTags)(Vector3 mePos, const Cam& cam, uint64_t now) = nullptr;

// The reading of the camera's angles the tags use (calibrated, else the one found in Larp 1; as worldToScreen).
const ProjCand& reading() {
    static const ProjCand found{2, 0, true, 1.f};
    return g_proj >= 0 && g_proj < static_cast<int>(g_cands.size()) ? g_cands[g_proj] : found;
}

// This frame's camera, as the game reports it (the tags' own projection, when the game's does not answer).
Cam frameCamera() {
    Cam c;
    camNow(c.pos, c.rot, c.fov);
    return c;
}

// ---- name tags --------------------------------------------------------------------------------------
void tag(uint16_t id, const Remote& rm, Vector3 mePos, const Cam& cam, uint64_t now) {
    Vector3 pp = ENTITY::GET_ENTITY_COORDS(rm.ped, FALSE);
    float dx = pp.x - mePos.x, dy = pp.y - mePos.y, dz = pp.z - mePos.z;
    float dist = std::sqrt(dx * dx + dy * dy + dz * dz);
    if (dist > s.tagRange) return;
    Vector3 head = pp;
    head.z += g_cfg.tagHeight;
    float sx, sy;
    // The game's own projection places it; ours (from the camera) only when the game's does not answer.
    bool on = nativeScreen(head, projectWith(reading(), head, cam.pos, cam.rot, cam.fov, sx, sy), sx, sy);
    if (!on || sx < -0.1f || sx > 1.1f || sy < -0.1f || sy > 1.1f) return;

    kit::TagView v;
    v.name = rm.name.empty() ? "#" + std::to_string(id) : rm.name;
    uint32_t c = 0;
    v.state = stateText(rm, now, c);
    v.accent = c ? c : kit::kSand;
    v.down = rm.haveHealth && rm.dead;
    v.health = healthOf(rm);
    v.dist = dist;
    v.sx = sx * kit::W;
    v.sy = sy * kit::H;
    // Closer is bigger; past 60% of the range it fades out.
    v.k = 0.75f + 0.25f * std::clamp(1.0f - (dist - 5.0f) / 60.0f, 0.0f, 1.0f);
    v.fade = std::clamp((s.tagRange - dist) / (s.tagRange * 0.4f), 0.0f, 1.0f);
    v.talking = g_voiceOn && g_voice.talking(id, now);
    v.typing = typingsync::typingNow(id, now);
    kit::tag(v);
}

// ---- versions ---------------------------------------------------------------------------------------------
// The server's VI:MP version, from its info.json (TCP, the same port number) once we are in: asked once, off
// the game's thread. "" until it answers, or when it does not say (an older server).
#ifndef VIMP_VERSION_STR
#define VIMP_VERSION_STR "?"
#endif
std::mutex g_serverVerMu;
std::string g_serverVer;
bool g_serverVerAsked = false;

// What the server says of its chat commands (info.json, chatcmd::serverChat), asked as we join, again for /help and
// every minute, so a resource's new command is known.
std::mutex g_srvChatMu;
chatcmd::ServerChat g_srvChat;
uint64_t g_srvChatAt = 0;
// The same info.json also says which chat commands the server has ("vimpChat", chatcmd.h). Set by the thread below.
void setServerChat(const chatcmd::ServerChat& c);
std::atomic<bool> g_infoAsking{false};

// `version`: also the version (once, as we join); without it only the chat's commands (again for /help, each minute).
void askServerVersion(bool version = true) {
    if (g_infoAsking.exchange(true)) return;  // one question at a time
    std::string host = g_cfg.server, port = "7788";
    size_t colon = host.rfind(':');
    if (colon != std::string::npos && host.find(':') == colon) { port = host.substr(colon + 1); host = host.substr(0, colon); }
    std::thread([host, port, version] {
        std::string ver;
        bool answered = false;
        chatcmd::ServerChat chat;
        addrinfo hints{}, *res = nullptr;
        hints.ai_family = AF_UNSPEC;
        hints.ai_socktype = SOCK_STREAM;
        if (getaddrinfo(host.c_str(), port.c_str(), &hints, &res) == 0 && res) {
            SOCKET sk = socket(res->ai_family, SOCK_STREAM, IPPROTO_TCP);
            if (sk != INVALID_SOCKET) {
                DWORD to = 1500;
                setsockopt(sk, SOL_SOCKET, SO_RCVTIMEO, reinterpret_cast<const char*>(&to), sizeof to);
                setsockopt(sk, SOL_SOCKET, SO_SNDTIMEO, reinterpret_cast<const char*>(&to), sizeof to);
                if (connect(sk, res->ai_addr, static_cast<int>(res->ai_addrlen)) == 0) {
                    const char req[] = "GET /info.json HTTP/1.0\r\nHost: vimp\r\nConnection: close\r\n\r\n";
                    send(sk, req, sizeof req - 1, 0);
                    std::string body;
                    char buf[2048];
                    int n;
                    while (body.size() < 32768 && (n = recv(sk, buf, sizeof buf, 0)) > 0) body.append(buf, n);
                    const std::string key = "\"server\":\"VI:MP ";
                    size_t at = body.find(key);
                    if (at != std::string::npos) {
                        at += key.size();
                        for (; at < body.size() && body[at] != '"' && ver.size() < 24; ++at)
                            if (static_cast<unsigned char>(body[at]) >= 0x20) ver += body[at];
                    }
                    answered = body.find("\r\n\r\n") != std::string::npos;
                    chat = chatcmd::serverChat(body);
                }
                closesocket(sk);
            }
            freeaddrinfo(res);
        }
        if (answered) setServerChat(chat);
        g_infoAsking = false;
        if (!version) return;
        logf("versions: this client %s, server %s", VIMP_VERSION_STR, ver.empty() ? "(did not say)" : ver.c_str());
        logf("chat: the server %s", !chat.listed ? "does not list its commands (an older one): every other /command goes to it"
                                                  : ("lists " + std::to_string(chat.commands.size()) + " commands").c_str());
        std::lock_guard<std::mutex> lk(g_serverVerMu);
        g_serverVer = ver;
    }).detach();
}

void setServerChat(const chatcmd::ServerChat& c) {
    std::lock_guard<std::mutex> lk(g_srvChatMu);
    g_srvChat = c;
}

chatcmd::ServerChat serverChat() {
    std::lock_guard<std::mutex> lk(g_srvChatMu);
    return g_srvChat;
}

// ---- join / load screen (FiveM-style, full screen) ---------------------------------------------------
uint64_t g_joinHideAfter = 0;
// Set once the join screen has closed with the player in the world. From then on it does not come back for this
// game: resources a server starts or restarts while one plays download behind the game and start when they are
// whole (scripts.cpp), and a fade (death, a cutscene) is not a join. Only a refusal shows it again.
bool g_joinScreenDone = false;
// The server's loading screen shows (scripts::loadscreenUp, loadscreen.h): nothing of ours is drawn over it but the
// connection-lost box, and the chat does not open. Set by tick before draw.
bool g_loadscreen = false;

bool worldReady(Ped me, bool meValid) {
    return meValid && !DLC::GET_IS_LOADING_SCREEN_ACTIVE() && CAM::IS_SCREEN_FADED_IN();
}

bool joinScreenOpen(Ped me, bool meValid, uint64_t now) {
    if (g_lost.lostSince && !g_lost.dropped) return false;  // connection-lost box instead
    if (!g_refused.empty()) return true;
    if (g_myId < 0 && !g_lost.dropped) {
        g_joinHideAfter = 0;
        return true;
    }
    if (g_myId >= 0) {
        if (g_joinScreenDone) return false;
        if (g_cfg.scripts && scripts::joinBusy()) {
            g_joinHideAfter = 0;
            return true;
        }
        if (!worldReady(me, meValid)) {
            g_joinHideAfter = 0;
            return true;
        }
        if (!g_joinHideAfter) g_joinHideAfter = now + 800;
        if (now < g_joinHideAfter) return true;
        g_joinScreenDone = true;
        return false;
    }
    return false;
}

void drawJoinScreen(Ped me, bool meValid, uint64_t now) {
    kit::JoinScreenView j;
    j.server = g_cfg.server;
    j.player = g_cfg.name;
    scripts::JoinProgress jp;
    if (g_cfg.scripts) jp = scripts::joinProgress();
    j.log = jp.log;
    j.resourceCount = jp.resourceCount;

    if (!g_refused.empty()) {
        j.phase = 5;
        j.headline = "CONNECTION REFUSED";
        j.detail = g_refused;
    } else if (g_myId < 0) {
        if (j.log.empty()) {
            j.log.push_back("Connecting to " + g_cfg.server);
            j.log.push_back("Sending handshake...");
        }
        if (!g_connecting.empty()) {
            j.phase = 1;
            j.headline = "CONNECTING";
            j.detail = g_connecting;
            j.progress = 0.18f + 0.07f * (0.5f + 0.5f * std::sin(static_cast<float>(now % 2400) / 2400.f * 3.14159f));
            j.log.push_back(g_connecting);
        } else {
            j.phase = 0;
            j.headline = "FETCHING SERVER";
            j.detail = "Contacting the server and waiting for a slot...";
            j.progress = 0.1f + 0.06f * (0.5f + 0.5f * std::sin(static_cast<float>(now % 1800) / 1800.f * 3.14159f));
        }
    } else if (g_cfg.scripts && scripts::joinBusy()) {
        const size_t resN = std::max<size_t>(jp.resourceCount, 1);
        const float dl = std::min(1.0f, static_cast<float>(jp.fileCount) / static_cast<float>(resN * 3 + 1));
        const float st = static_cast<float>(jp.startedCount) / static_cast<float>(resN);
        j.progress = 0.22f + 0.48f * dl + 0.28f * st;
        if (jp.startedCount < jp.resourceCount) {
            j.phase = jp.fileCount > 0 ? 2 : 2;
            j.headline = jp.startedCount == 0 ? "DOWNLOADING RESOURCES" : "LOADING RESOURCES";
            if (!jp.current.empty()) j.detail = jp.current;
            else j.detail = std::to_string(jp.fileCount) + " files from " + std::to_string(jp.resourceCount) + " resources";
        } else {
            j.phase = 3;
            j.headline = "STARTING RESOURCES";
            j.detail = std::to_string(jp.startedCount) + " / " + std::to_string(jp.resourceCount) + " resources";
        }
        if (j.log.empty()) j.log.push_back("Requesting resources...");
    } else {
        j.phase = 4;
        j.headline = "ENTERING WORLD";
        j.detail = worldReady(me, meValid) ? "Almost there..." : "Loading map and assets...";
        j.progress = worldReady(me, meValid) ? 0.97f : 0.88f;
        if (j.log.empty()) j.log.push_back("Handshake complete");
    }
    kit::joinScreen(j);
}

// ---- connection badge (bottom left) -------------------------------------------------------------------
// The game's minimap comes up bottom left for a few seconds with the down arrow, under the badge and the chat
// (12-13 screenshot). Nothing a script calls tells it is shown (two trace counts, with and without it, differ only
// in stats and traffic), so the key does: while it is held and map_show_s after, both go up by map_lift, gliding.
extern bool g_typing, g_menuOpen;  // further down
uint64_t g_mapUntil = 0;
bool g_mapKeyDown = false;
void liftOverMap(uint64_t now) {
    if (g_cfg.mapKey && g_cfg.mapLift > 0) {
        bool down = gameInFront() && !g_typing && !g_menuOpen && (GetAsyncKeyState(g_cfg.mapKey) & 0x8000);
        if (down) g_mapUntil = now + static_cast<uint64_t>(g_cfg.mapShowMs);
        if (down && !g_mapKeyDown) logf("hud: the minimap key, the badge and the chat go up for %d ms", g_cfg.mapShowMs);
        g_mapKeyDown = down;
    }
    // map_lift_vehicle: in a vehicle the game shows its minimap the whole time (12-13 screenshot), so they stay up
    // while we sit in one, and come down when we get out (the minimap goes with us).
    // Higher than the key's lift (map_lift_vehicle, 250): the car's minimap has the status icons over its top edge
    // (12-13 screenshot of beta.5: the badge covered them at 200).
    bool inCar = false;
    if (g_cfg.mapLiftVehicle && g_cfg.mapLiftCar > 0) {
        static bool was = false;
        Ped me = PLAYER::PLAYER_PED_ID();
        bool in = me.valid() && PED::IS_PED_IN_ANY_VEHICLE(me, FALSE, FALSE, FALSE);
        inCar = in;
        if (in != was) logf("hud: %s a vehicle: the badge and the chat %s", in ? "in" : "out of", in ? "go up over its minimap" : "come back down");
        was = in;
    }
    static uint64_t last = 0;
    float dt = last && now > last ? std::fmin((now - last) / 1000.0f, 0.1f) : 0.0f;
    last = now;
    float goal = inCar ? kit::u(static_cast<float>(std::max(g_cfg.mapLiftCar, now < g_mapUntil ? g_cfg.mapLift : 0)))
                 : now < g_mapUntil ? kit::u(static_cast<float>(g_cfg.mapLift)) : 0.0f;
    float step = kit::u(1400.0f) * dt;  // ~0.15 s for the whole way
    float& y = kit::g_bottomLift;
    y = std::fabs(goal - y) <= step ? goal : y + (goal > y ? step : -step);
}

void badge(uint64_t now) {
    liftOverMap(now);
    int link = g_lost.dropped ? 4 : !g_refused.empty() ? 3 : (g_myId < 0 ? 0 : (g_lastPong && now - g_lastPong > 6000 ? 2 : 1));
    if (link != g_link) {
        if (link == 1 && g_link != 1) notice("", "Connected to " + g_cfg.server, kit::kOk);
        if (link == 2) notice("", "Lost the connection to the server", kit::kDanger);
        if (link == 3) notice("", "The server refused the connection", kit::kDanger);
        if (link == 4) notice("", "Disconnected: the server stopped answering", kit::kDanger);
        g_link = link;
        g_linkSince = now;
    }
    if (link == 1 && !g_serverVerAsked) { g_serverVerAsked = true; askServerVersion(); }
    kit::BadgeView v;
    v.link = link;
    std::string sv;
    { std::lock_guard<std::mutex> lk(g_serverVerMu); sv = g_serverVer; }
    v.ver = std::string("v") + VIMP_VERSION_STR;
    if (link == 1 && !sv.empty() && sv != VIMP_VERSION_STR) { v.ver += " · server v" + sv; v.verWarn = true; }
    v.server = g_cfg.server;
    v.name = g_cfg.name;
    v.reason = link == 3 ? g_refused : (link == 0 ? g_connecting : std::string());
    v.ping = g_clock.rttMs;
    if (!g_srvUi.part[serverui::kBadge]) kit::badge(v);  // the notices above and the version question stay
}

// ---- player list (top right) ----------------------------------------------------------------------------
// rm null: a player in the server but out of our range (roster.h).
struct Row { uint16_t id; std::string name; float dist; const Remote* rm; };

void playerList(const std::vector<Row>& rows, bool meValid) {
    if (!g_listShown || g_srvUi.part[serverui::kPlayers]) return;  // the server's playerlist resource (serverui.h)
    std::vector<kit::RowView> out;
    if (meValid && g_myId >= 0) {
        kit::RowView me;
        me.name = g_cfg.name;
        me.state = "you";
        me.colour = kit::kSun;
        me.me = true;
        me.talking = g_voiceOn && g_voice.selfTalking(g_now);
        if (g_sentHealth != INT32_MIN) {
            bool dead = (g_sentHealth >> 16) & 1;
            me.health = dead ? 0 : std::clamp(static_cast<float>(static_cast<int16_t>(g_sentHealth & 0xFFFF)) / static_cast<float>(g_maxHealth), 0.0f, 1.0f);
        }
        out.push_back(me);
    }
    size_t n = std::min<size_t>(rows.size(), 12), inRange = 0;
    for (const Row& row : rows) inRange += row.rm != nullptr;
    for (size_t i = 0; i < n; ++i) {
        kit::RowView r;
        r.name = rows[i].name;
        r.talking = g_voiceOn && g_voice.talking(rows[i].id, g_now);
        if (!rows[i].rm) {  // in the server, out of our range: no copy, so no distance, health or state
            r.state = "far";
            r.colour = kit::kMist2;
            r.away = true;
            out.push_back(r);
            continue;
        }
        const Remote& rm = *rows[i].rm;
        uint32_t c = 0;
        r.state = stateText(rm, g_now, c);
        r.colour = c ? c : kit::kOk;
        r.down = rm.haveHealth && rm.dead;
        r.health = healthOf(rm);
        r.dist = rows[i].dist;
        out.push_back(r);
    }
    char sum[48], key[16];
    if (g_rosterOn) snprintf(sum, sizeof sum, "%zu online · %zu near", g_roster.size(), inRange);
    else snprintf(sum, sizeof sum, "%zu near", inRange);
    snprintf(key, sizeof key, "%s", keyIniName(s.listKey).c_str());
    kit::playerList(out, rows.size() - n, "PLAYERS", sum, key);
}

// ---- text chat ------------------------------------------------------------------------------------------
// Enter opens the entry line (T was next to the game's phone key; chat_key= picks another), Enter sends, Esc
// closes. While it is open, and until the key that closed it is let go, the game gets no keyboard. Lines go to
// the server as a KIND_CHAT blob; what comes back (ours too) is shown by onChat. See docs/PROTOCOL.md.
// The entry line is a text field (chatedit.h): Left/Right, Home/End, Ctrl for words, Shift to select, Ctrl+A,
// Ctrl+C/X/V with Windows' clipboard (and Ctrl/Shift+Insert), Up/Down for the lines sent before, Tab completes a
// command. PgUp/PgDn scroll the lines back, Ctrl+Up/Down pick one, and Ctrl+C copies it.
constexpr size_t kMaxChatChars = 150;  // the server cuts longer lines (proto blob::MAX_CHAT_CHARS)
bool g_typing = false;
std::mutex g_editMu;                   // the key handler's thread edits, the frame draws
chatedit::Line g_line;
chatedit::History g_hist;
int g_chatLines = 7, g_chatLinesTyping = 12;  // chat_lines, chat_lines_typing
int g_chatScroll = 0, g_chatPick = -1; // lines back from the newest; the picked one (-1: none)
uint64_t g_lastEdit = 0;
std::string g_flash;                   // "COPIED" a moment in the bar
uint64_t g_flashAt = 0;
std::string g_tabBase;                 // Tab pressed again: the next command that fits this
int g_tabNext = -1;
std::atomic<bool> g_copyPickAsk{false};  // Ctrl+C on a picked line: copied by the frame (it owns the lines)
wchar_t g_dead = 0;                    // a dead key (´ ¨ ` ^ ~) waiting for its letter
int g_chatKey = VK_RETURN;             // chat_key=Enter (any name keyByName reads; F2 and the launcher set it)
DWORD g_chatClosingKey = 0;            // the key that sent or closed it, still held: the game must not get it
DWORD g_chatOpenKey = 0;               // the key that opened it, until let go: its repeats type nothing (chat_key=T)
int g_chatHoldFrames = 0;              // and a few frames after it is let go
bool g_menuOpen = false;               // the settings menu (settings.h) has the keyboard
bool g_consoleOpen = false;            // the F8 console (console.h) has it
// The chat as it is now: the server's to decide (serverui.h: its chat resource, vimp_ui_chat). No switch of the player's.
bool chatOn() { return !g_srvUi.part[serverui::kChat]; }

size_t utf8Count(const std::string& s) {
    size_t n = 0;
    for (unsigned char c : s) n += (c & 0xC0) != 0x80;
    return n;
}

void popChar(std::string& s) {
    while (!s.empty() && (static_cast<unsigned char>(s.back()) & 0xC0) == 0x80) s.pop_back();
    if (!s.empty()) s.pop_back();
}

// A dead key and a letter as one character (´ + a = á), as Windows would compose them.
std::wstring compose(wchar_t dead, wchar_t c) {
    wchar_t mark = dead == 0x00B4 || dead == L'\'' ? 0x0301 : dead == 0x00A8 || dead == L'"' ? 0x0308
                 : dead == L'`' ? 0x0300 : dead == L'^' ? 0x0302 : dead == L'~' ? 0x0303 : 0;
    if (!mark) return std::wstring(1, dead) + c;
    wchar_t pair[3] = {c, mark, 0}, out[8] = {};
    int n = NormalizeString(NormalizationC, pair, 2, out, 8);
    if (n == 1) return std::wstring(1, out[0]);
    return c == L' ' ? std::wstring(1, dead) : std::wstring(1, dead) + c;
}

// The characters a key makes with the keyboard layout of the game's window and the modifiers held now.
// The modifiers as the key handler saw them go down and up: under larp GetAsyncKeyState may not see a Shift the
// game got (the chat then made no / or ? on a Spanish keyboard, 2026-12-10), so both are asked.
bool g_modDown[256] = {};

bool g_capsOn = false;  // Caps Lock as the key events toggled it (GetKeyState's toggle may be stale too)
bool g_capsSeen = false;

bool modHeld(int vk) { return g_modDown[vk] || (GetAsyncKeyState(vk) & 0x8000) || (GetKeyState(vk) & 0x8000); }

// The keyboard layout to read keys with: the foreground window's (what the player types with), else the
// game window's, else ours.
HKL typingLayout() {
    HWND fg = GetForegroundWindow();
    if (fg) return GetKeyboardLayout(GetWindowThreadProcessId(fg, nullptr));
    return GetKeyboardLayout(g_game ? GetWindowThreadProcessId(g_game, nullptr) : 0);
}

std::wstring keyChars(DWORD vk, BYTE scan, bool& dead) {
    BYTE st[256] = {};
    bool shift = modHeld(VK_SHIFT) || modHeld(VK_LSHIFT) || modHeld(VK_RSHIFT);
    bool ctrl = modHeld(VK_CONTROL) || modHeld(VK_LCONTROL) || modHeld(VK_RCONTROL);
    bool alt = modHeld(VK_MENU) || modHeld(VK_LMENU) || modHeld(VK_RMENU);
    if (shift) st[VK_SHIFT] = st[VK_LSHIFT] = 0x80;
    if (ctrl) st[VK_CONTROL] = st[VK_LCONTROL] = 0x80;
    if (alt) st[VK_MENU] = st[VK_RMENU] = 0x80;
    if (g_capsSeen ? g_capsOn : (GetKeyState(VK_CAPITAL) & 1)) st[VK_CAPITAL] = 1;
    // Ctrl alone makes control characters; AltGr (Ctrl+Alt) makes @, # and the like.
    if (ctrl && !alt) return L"";
    if (vk == VK_DIVIDE) return L"/";  // the keypad's /, whatever the layout
    HKL layout = typingLayout();
    if (!scan) scan = static_cast<BYTE>(MapVirtualKeyExW(vk, MAPVK_VK_TO_VSC, layout));
    wchar_t buf[8] = {};
    // Flag 4: leave the system's own dead-key state alone (the game's window keeps its own).
    int n = ToUnicodeEx(vk, scan, st, buf, 8, 4, layout);
    dead = n < 0;
    static int quiet = 0;
    if (n == 0 && quiet < 8 && vk >= 0x30) {
        ++quiet;
        logf("chat: key 0x%02X (scan 0x%02X) made nothing; shift %d ctrl %d alt %d, layout %p", (unsigned)vk, (unsigned)scan,
             (int)shift, (int)ctrl, (int)alt, (void*)layout);
    }
    if (n < 0) return std::wstring(1, buf[0]);
    return n > 0 ? std::wstring(buf, n) : L"";
}

void sendChat(const std::string& line);  // vimp.cpp

// Windows' clipboard, as text. The game's window owns what we put there (a null owner may make SetClipboardData fail).
bool openClipboard() {
    for (int i = 0; i < 3; ++i) {
        if (OpenClipboard(g_game)) return true;
        Sleep(2);  // another program has it for a moment
    }
    return false;
}

std::string clipboardText() {
    std::string out;
    if (!openClipboard()) return out;
    if (HANDLE h = GetClipboardData(CF_UNICODETEXT)) {
        if (auto* w = static_cast<const wchar_t*>(GlobalLock(h))) {
            out = kit::narrow(std::wstring(w, wcsnlen(w, 4096)));  // a chat line is 150 at most: no need for a book
            GlobalUnlock(h);
        }
    }
    CloseClipboard();
    return out;
}

bool setClipboard(const std::string& text) {
    if (text.empty() || !openClipboard()) return false;
    std::wstring w = kit::wide(text);
    bool ok = false;
    EmptyClipboard();
    if (HGLOBAL m = GlobalAlloc(GMEM_MOVEABLE, (w.size() + 1) * sizeof(wchar_t))) {
        if (void* p = GlobalLock(m)) {
            memcpy(p, w.c_str(), (w.size() + 1) * sizeof(wchar_t));
            GlobalUnlock(m);
            ok = SetClipboardData(CF_UNICODETEXT, m) != nullptr;
        }
        if (!ok) GlobalFree(m);
    }
    CloseClipboard();
    if (!ok) logf("chat: could not put %zu characters on the clipboard (error %lu)", w.size(), GetLastError());
    return ok;
}

// A chat line as text, to copy: "Name: line", "* Name waves", or the line.
std::string lineText(const kit::ChatLine& l) {
    if (l.kind == kit::CHAT_PLAYER) return l.name + ": " + l.body;
    if (l.kind == kit::CHAT_ME) return "* " + l.name + " " + chatcmd::meAction(l.body);
    return l.body;
}

void onKey(DWORD key, WORD, BYTE scan, BOOL, BOOL, BOOL wasDown, BOOL isUp) {
    // In-game pages: a page holding the keyboard gets the keys, not us (the page window in front
    // used to keep them from the game's window).
    if (!isUp && nui::keyboardTaken()) return;
    switch (key) {
    case VK_SHIFT: case VK_LSHIFT: case VK_RSHIFT: case VK_CONTROL: case VK_LCONTROL: case VK_RCONTROL:
    case VK_MENU: case VK_LMENU: case VK_RMENU:
        if (!isUp && !g_modDown[key]) {
            static int seen = 0;
            if (seen++ < 2) logf("chat: modifier 0x%02X seen by the key handler", (unsigned)key);
        }
        g_modDown[key] = !isUp;
        // Shift alone: the plain and the sided codes go up together (a release may come as either one).
        if (isUp && (key == VK_SHIFT || key == VK_LSHIFT || key == VK_RSHIFT)) g_modDown[VK_SHIFT] = g_modDown[VK_LSHIFT] = g_modDown[VK_RSHIFT] = false;
        return;
    case VK_CAPITAL:
        if (!isUp && !wasDown) {
            g_capsOn = g_capsSeen ? !g_capsOn : !(GetKeyState(VK_CAPITAL) & 1);
            g_capsSeen = true;
        }
        return;
    }
    if (isUp) {
        if (g_chatClosingKey && key == g_chatClosingKey) { g_chatClosingKey = 0; g_chatHoldFrames = 6; }
        if (key == g_chatOpenKey) g_chatOpenKey = 0;
        return;
    }
    if (!chatOn() || g_menuOpen || g_consoleOpen || g_loadscreen) return;
    if (!g_typing) {
        // Only once in the world and joined, and only on a fresh press (not the key repeating), and not the
        // Enter that just sent a line (still held).
        if (static_cast<int>(key) == g_chatKey && !wasDown && g_myId >= 0 && !g_chatClosingKey) {
            std::lock_guard<std::mutex> lk(g_editMu);
            g_typing = true;
            g_line.clear();
            g_hist.reset();
            g_chatScroll = 0;
            g_chatPick = -1;
            g_lastEdit = nowMs();
            g_dead = 0;
            g_chatOpenKey = key;
            blockGameInput(VH_BLOCK_KEYBOARD);  // from this frame on, not the next draw
        }
        return;
    }
    std::lock_guard<std::mutex> lk(g_editMu);
    // A letter that opened the chat, held: Windows repeats it, and each repeat would type it into the line.
    if (wasDown && key == g_chatOpenKey) return;
    if (key == VK_RETURN) {
        if (!wasDown) {  // a held Enter repeating would send the line and open the chat again
            if (!g_line.text.empty()) {
                sendChat(g_line.text);
                g_hist.push(g_line.text);
            }
            g_hist.reset();
            g_line.clear();
            g_typing = false;
            g_chatClosingKey = VK_RETURN;
        }
        return;
    }
    if (key == VK_ESCAPE) {
        g_hist.reset();
        g_typing = false;
        g_chatClosingKey = VK_ESCAPE;
        return;
    }
    const bool shift = modHeld(VK_SHIFT) || modHeld(VK_LSHIFT) || modHeld(VK_RSHIFT);
    const bool ctrl = modHeld(VK_CONTROL) || modHeld(VK_LCONTROL) || modHeld(VK_RCONTROL);
    const bool alt = modHeld(VK_MENU) || modHeld(VK_LMENU) || modHeld(VK_RMENU);
    g_lastEdit = nowMs();
    if (key != VK_TAB) g_tabNext = -1;
    auto flash = [](const std::string& what) { g_flash = what; g_flashAt = nowMs(); };
    auto copy = [&]() {
        if (g_line.hasSel()) {
            if (setClipboard(g_line.selected())) flash("COPIED");
        } else if (g_chatPick >= 0) {
            g_copyPickAsk = true;  // the frame copies it
        }
    };
    auto paste = [&]() {
        std::string clip = clipboardText();
        if (clip.empty()) return;
        size_t n = g_line.insert(clip, kMaxChatChars);
        size_t all = chatedit::count(chatedit::clean(clip));
        flash(n < all ? "PASTED " + std::to_string(n) + " OF " + std::to_string(all) : "PASTED");
    };
    switch (key) {
    case VK_LEFT: g_line.left(shift, ctrl); g_dead = 0; return;
    case VK_RIGHT: g_line.right(shift, ctrl); g_dead = 0; return;
    case VK_HOME: g_line.home(shift); return;
    case VK_END: g_line.end(shift); return;
    case VK_BACK: g_line.backspace(ctrl); g_dead = 0; return;
    case VK_DELETE:
        if (shift && g_line.hasSel()) {  // Shift+Delete: cut
            if (setClipboard(g_line.selected())) { g_line.eraseSel(); flash("CUT"); }
            return;
        }
        g_line.del(ctrl);
        return;
    case VK_INSERT:
        if (ctrl) copy();
        else if (shift) paste();
        return;
    case VK_UP:
        if (ctrl) {  // pick an older line, to copy it
            g_chatPick = g_chatPick < 0 ? g_chatScroll : g_chatPick + 1;
            if (g_chatPick > g_chatScroll + g_chatLinesTyping - 1) g_chatScroll = g_chatPick - g_chatLinesTyping + 1;
        } else {
            g_hist.up(g_line);
        }
        return;
    case VK_DOWN:
        if (ctrl) {
            if (g_chatPick >= 0) --g_chatPick;
            if (g_chatPick >= 0 && g_chatPick < g_chatScroll) g_chatScroll = g_chatPick;
        } else {
            g_hist.down(g_line);
        }
        return;
    case VK_PRIOR: g_chatScroll += 5; return;  // clamped by the frame, which knows how many lines there are
    case VK_NEXT: g_chatScroll = std::max(0, g_chatScroll - 5); return;
    case VK_TAB: {
        // Complete the command: the one that fits, else what all that fit share; again: each that fits in turn.
        if (g_line.text.empty() || g_line.text[0] != '/' || g_line.text.find(' ') != std::string::npos) return;
        if (g_tabNext < 0) g_tabBase = g_line.text.substr(1);
        auto fit = chatcmd::matches(g_tabBase, serverChat(), false);
        if (fit.empty()) return;
        std::string done = chatcmd::complete(g_line.text, fit);
        if (g_tabNext < 0 && done != g_line.text) { g_line.set(done); return; }
        g_tabNext = (g_tabNext + 1) % static_cast<int>(fit.size());
        g_line.set("/" + fit[g_tabNext].name);
        return;
    }
    }
    if (ctrl && !alt) {  // Ctrl+letter: the field's shortcuts (AltGr, Ctrl+Alt, still types @ # and the like)
        switch (key) {
        case 'A': g_line.selectAll(); break;
        case 'C': copy(); break;
        case 'X':
            if (g_line.hasSel() && setClipboard(g_line.selected())) { g_line.eraseSel(); flash("CUT"); }
            break;
        case 'V': paste(); break;
        }
        return;
    }
    bool dead = false;
    std::wstring w = keyChars(key, scan, dead);
    if (w.empty()) return;
    if (dead) { g_dead = w[0]; return; }
    if (g_dead) { w = compose(g_dead, w[0]) + w.substr(1); g_dead = 0; }
    std::wstring keep;
    for (wchar_t c : w)
        if (c >= 0x20 && c != 0x7F) keep += c;
    if (!keep.empty()) g_line.insert(kit::narrow(keep), kMaxChatChars);
}

void chatLoad() {
    std::string k = iniString("chat_key", "Enter");
    if (int vk = keyByName(k)) g_chatKey = vk;
    keyboardHandlerRegister(onKey);  // always: the server may start its chat resource later
    g_chatLines = std::clamp(std::atoi(iniString("chat_lines", "7").c_str()), 1, 30);
    g_chatLinesTyping = std::clamp(std::atoi(iniString("chat_lines_typing", "12").c_str()), 1, 40);
    logf("ui: chat key %s, %d lines (%d typing)", k.c_str(), g_chatLines, g_chatLinesTyping);
}

// /fps: frames a second over the last second, and its counter on screen (fpsShown).
int g_fps = 0;
bool g_fpsShown = false;
void countFrame(uint64_t now) {
    static uint64_t since = 0;
    static int frames = 0;
    ++frames;
    if (!since) since = now;
    if (now - since >= 1000) {
        g_fps = static_cast<int>(frames * 1000 / (now - since));
        frames = 0;
        since = now;
    }
}

// The chat, every frame (kit::chatBox).
void drawChat(uint64_t now) {
    // The server's commands again each minute while we are in it (a resource may register one).
    if (g_myId >= 0 && g_serverVerAsked && now - g_srvChatAt > 60000) {
        g_srvChatAt = now;
        askServerVersion(false);
    }
    if (g_srvUi.part[serverui::kChat]) return;  // the server has a chat of its own: the lines we had are not drawn either
    std::lock_guard<std::mutex> lk(g_editMu);
    // Keep the scroll and the picked line among the lines there are.
    const int lines = static_cast<int>(kit::g_chat.size());
    g_chatScroll = std::clamp(g_chatScroll, 0, std::max(0, lines - 1));
    if (g_chatPick >= lines) g_chatPick = lines - 1;
    if (!g_typing) g_chatPick = -1;
    if (g_copyPickAsk.exchange(false) && g_chatPick >= 0 && g_chatPick < lines) {
        const kit::ChatLine& l = kit::g_chat[kit::g_chat.size() - 1 - g_chatPick];
        if (setClipboard(lineText(l))) { g_flash = "LINE COPIED"; g_flashAt = nowMs(); }
    }
    kit::ChatView v;
    v.typing = g_typing;
    v.entry = g_line.text;
    v.cur = g_line.cur;
    v.selLo = g_line.selLo();
    v.selHi = g_line.selHi();
    v.maxChars = kMaxChatChars;
    v.lastEdit = g_lastEdit;
    v.lines = g_chatLines;
    v.linesTyping = g_chatLinesTyping;
    v.scroll = g_chatScroll;
    v.pick = g_chatPick;
    v.flash = g_flash;
    v.flashAt = g_flashAt;
    // The commands that fit what is typed, or the usage of the one being given its arguments.
    const std::string& t = g_line.text;
    if (g_typing && t.size() >= 1 && t[0] == '/') {
        const bool args = t.find(' ') != std::string::npos;
        const std::string w = args ? chatcmd::word(t) : chatcmd::lower(g_tabNext >= 0 ? g_tabBase : t.substr(1));
        for (const chatcmd::Match& m : chatcmd::matches(w, serverChat(), false))
            if (!args || m.name == w) v.hints.push_back({m.name, m.args, m.what, m.server});
        v.hintUsage = args;
        v.hintSel = std::max(0, g_tabNext);
    }
    kit::chatBox(v);
}

// A KIND_CHAT blob from the server: u16 sender (0: the server), string name, string line (u16 lengths).
void onChat(const std::vector<uint8_t>& b) {
    auto str = [&](size_t& at, std::string& out) {
        if (at + 2 > b.size()) return false;
        size_t n = b[at] | (b[at + 1] << 8);
        if (at + 2 + n > b.size()) return false;
        out.assign(reinterpret_cast<const char*>(b.data() + at + 2), n);
        at += 2 + n;
        return true;
    };
    if (b.size() < 2) return;
    uint16_t from = static_cast<uint16_t>(b[0] | (b[1] << 8));
    size_t at = 2;
    std::string name, line;
    if (!str(at, name) || !str(at, line)) return;
    logf("chat: %s%s%s", name.empty() ? "(server)" : name.c_str(), ": ", line.c_str());
    if (!chatOn()) return;
    kit::chatLine(from ? name : "", line, from == static_cast<uint16_t>(g_myId) ? kit::kSun : kit::nameColour(from));
}

// ---- every frame ---------------------------------------------------------------------------------------
// Draws the tags, the list and the badge; returns how many players are near (shown as peds).
// pause_hide_hud: the game's pause menu (Escape) is up (pausekeep.h): our interface goes with the game's, as in GTA
// Online, but for the connection-lost box and the join screen (12-13: the chat, the list and the badge stayed over
// the menu). Set by tick before draw.
bool g_pauseHud = false;

void prepareFrame(uint64_t now) {
    static bool loaded = false;
    if (!loaded) { load(); chatLoad(); loaded = true; }
    g_now = now;
    lookAtWindow(now);
    if (!kit::g_log) kit::g_log = [](const char* m) { logf("%s", m); };
    kit::begin(g_w, g_h, s.scale, now);
}

int draw(Ped me, bool meValid, uint64_t now) {
    if ((GetAsyncKeyState(s.listKey) & 1) && !g_menuOpen) g_listShown = !g_listShown;
    if (g_sentHealth != INT32_MIN) g_maxHealth = std::max<int>(g_maxHealth, static_cast<int16_t>(g_sentHealth & 0xFFFF));

    Vector3 mePos = meValid ? ENTITY::GET_ENTITY_COORDS(me, FALSE) : vec(0, 0, 0);
    // The players in our range (the game knows them), then the rest of the server's list as far ones.
    std::vector<roster::Entry> inRange;
    std::map<uint16_t, const Remote*> byId;
    for (auto& [id, rm] : g_remotes) {
        if (rm.kind != ENTITY_PLAYER || id == kMirrorId) continue;
        if (rm.haveHealth) g_maxHealth = std::max<int>(g_maxHealth, rm.health);
        float dist = -1;
        if (rm.spawned && meValid) {
            Vector3 pp = ENTITY::GET_ENTITY_COORDS(rm.ped, FALSE);
            float dx = pp.x - mePos.x, dy = pp.y - mePos.y, dz = pp.z - mePos.z;
            dist = std::sqrt(dx * dx + dy * dy + dz * dz);
        }
        inRange.push_back({id, rm.name, dist, true});
        byId[id] = &rm;
    }
    // The mirror (mirror=1) is a remote too: it gets a tag, but no list row.
    std::vector<Row> rows;
    for (roster::Entry& e : roster::merge(std::move(inRange), g_roster, g_myId)) {
        auto f = byId.find(e.id);
        rows.push_back({e.id, std::move(e.name), e.dist, f == byId.end() ? nullptr : f->second});
    }

    int shown = 0;
    // Far ones first, so the near tags are on top.
    std::vector<std::pair<float, uint16_t>> order;
    for (auto& [id, rm] : g_remotes) {
        if (!rm.spawned || rm.kind != ENTITY_PLAYER) continue;
        if (id != kMirrorId) ++shown;
        Vector3 pp = ENTITY::GET_ENTITY_COORDS(rm.ped, FALSE);
        float dx = pp.x - mePos.x, dy = pp.y - mePos.y;
        order.push_back({dx * dx + dy * dy, id});
    }
    std::sort(order.rbegin(), order.rend());
    const bool tagsOn = !g_srvUi.part[serverui::kTags] && !g_pauseHud;  // the server's playernames resource (serverui.h)
    if ((tagsOn || (g_extraTags && !g_pauseHud)) && meValid) {
        Cam cam = frameCamera();
        if (g_extraTags && !g_pauseHud) g_extraTags(mePos, cam, now);  // under the player tags
        if (tagsOn)
            for (auto& [d2, id] : order) tag(id, g_remotes[id], mePos, cam, now);
    }

    if (!g_pauseHud) {
        playerList(rows, meValid);
        kit::notices();
    }
    if (g_typing) {
        if (!chatOn()) g_typing = false;
        // Closed when we leave the server or the world; the game gets no keys while it is open.
        if (g_myId < 0 || !meValid) g_typing = false;
        else blockGameInput(VH_BLOCK_KEYBOARD);
    } else if (g_chatClosingKey || g_chatHoldFrames > 0) {
        // The Enter that sent (or the Esc that closed) is still down, or just went up: the game must not see it.
        blockGameInput(VH_BLOCK_KEYBOARD);
        // Missed the release (the window lost focus): let go once the key is up.
        if (g_chatClosingKey && !(GetAsyncKeyState(static_cast<int>(g_chatClosingKey)) & 0x8000) && !(GetKeyState(static_cast<int>(g_chatClosingKey)) & 0x8000)) {
            g_chatClosingKey = 0;
            g_chatHoldFrames = 6;
        }
        if (!g_chatClosingKey && g_chatHoldFrames > 0) --g_chatHoldFrames;
    }
    static bool fontWarm = false;  // the chat's face loaded as we join (kit::plainWarm), not in the frame of its first line
    if (!fontWarm && chatOn() && g_myId >= 0) {
        fontWarm = true;
        logf("ui: chat font loaded ahead in %llu ms", (unsigned long long)kit::plainWarm());
    }
    if (!g_pauseHud) drawChat(now);
    countFrame(now);
    if (g_fpsShown) kit::fpsBadge(g_fps);
    // The server went quiet (netlost.h): the countdown, then "disconnected" for 10 s.
    if (g_lost.lostSince || (g_lost.dropped && now - g_lostAt < 10000)) {
        const uint64_t count = static_cast<uint64_t>(g_cfg.connLostSeconds) * 1000;
        kit::LostView lv;
        lv.server = g_cfg.server;
        lv.dropped = g_lost.dropped;
        lv.left = g_lost.left(now, count);
        lv.frac = g_lost.frac(now, count);
        kit::lostBox(lv);
    }
    if (joinScreenOpen(me, meValid, now)) {
        if (!g_loadscreen) drawJoinScreen(me, meValid, now);
    } else if (!g_loadscreen && (!g_pauseHud || g_link != 1)) badge(now);  // a link that is not well shows under the menu too
    else liftOverMap(now);  // keeps its glide where it was
    return shown;
}

}  // namespace ui
