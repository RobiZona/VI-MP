// settings.h: the in-game settings menu, and settings that change while playing.
//
// menu_key (F2 by default; Esc is the game's own menu) opens the launcher's page in the game (launcherpage.h), which has
// these settings and the servers. This menu is Shift + menu_key: the resources' own settings, who may use the microphone
// and the webcam, and the debug switches are only here. It is also what menu_key opens when the page cannot run, and
// when a page of a resource asks for the microphone or the webcam.
//
// Up and down choose a row, left and right
// (or Enter) change it, Esc or menu_key close it. A pad works too: the D-pad, A and B. A change shows at
// once and is written to vimp.ini.
//
// The voice rows pick the microphone and the speakers (Windows' list, read again each time the menu opens),
// show the microphone's level live, let you hear yourself and play a test chime: no server needed.
//
// A Servers page (lobby.h) lists the saved and public servers: Enter twice on one restarts the game on it. Offline,
// the menu opens there by itself once the world is up.
//
// A second page (Tab, Page Up/Down, or the pad's shoulder buttons) holds test and debug settings of vimp.ini that take
// effect while playing. A few that only count when the game starts are there too, marked "restart": changing one only
// writes vimp.ini. What decides how the players see or hurt each other is not a setting of a player's: it is always
// on, or the server's to say.
//
// vimp.ini is also watched: when another program changes it (the launcher's Settings, or an editor), the
// rows' keys that changed are applied while playing.
//
// Included by vimp.cpp inside its anonymous namespace, after ui.h (it uses g_cfg, g_voice, voiceStart, ui::).
#pragma once

namespace settings {

struct Choice { std::string value, label; };

struct Opt {
    const char* key;
    const char* group;
    const char* label;
    const char* hint;
    std::vector<Choice> choices;
    bool toggle = false;  // choices are {"1", "0"}: drawn as a switch
    bool level = false;   // choices are numbers in order: drawn with a bar
    std::function<std::string()> get;
    std::function<void(const std::string&)> set;
    bool transient = false;                // not kept in vimp.ini (a test)
    bool button = false;                   // choices[0].label on a button; Enter or a side presses it
    bool emptyIsValue = false;             // "" is a value ("Windows default"), not "not in vimp.ini"
    std::function<float()> meter, mark;    // a live meter instead of the value, and its tick
    std::function<void(Opt&)> refresh;     // fills `choices` again when the menu opens
    int page = 0;                          // 0 settings, 1 debug and tests
    bool restart = false;                  // only read when the game starts: a change is written, not applied
    std::function<void()> apply;           // natives to call after a change, from frame() (the game's thread)
    bool due = false;                      // `apply` waits for the next frame
};

std::string num(float v) {
    char b[32];
    snprintf(b, sizeof b, "%g", v);
    return b;
}

// Numbers as choices: `label` makes each one's label ("50 m", "125%").
std::vector<Choice> numbers(std::initializer_list<float> vs, const std::function<std::string(float)>& label) {
    std::vector<Choice> out;
    for (float v : vs) out.push_back({num(v), label(v)});
    return out;
}

std::string percent(float v) { return std::to_string(static_cast<int>(std::lround(v * 100))) + "%"; }
std::string metresLabel(float v) { return std::to_string(static_cast<int>(v)) + " m"; }

Opt toggle(const char* key, const char* group, const char* label, const char* hint, bool* flag,
           std::function<void(bool)> after = nullptr) {
    Opt o{key, group, label, hint, {{"1", "On"}, {"0", "Off"}}, true, false};
    o.get = [flag] { return std::string(*flag ? "1" : "0"); };
    o.set = [flag, after](const std::string& v) {
        *flag = v != "0";
        if (after) after(*flag);
    };
    return o;
}

Opt number(const char* key, const char* group, const char* label, const char* hint, float* value, std::vector<Choice> choices,
           std::function<void(float)> after = nullptr) {
    Opt o{key, group, label, hint, std::move(choices), false, true};
    o.get = [value] { return num(*value); };
    o.set = [value, after](const std::string& v) {
        *value = static_cast<float>(std::atof(v.c_str()));
        if (after) after(*value);
    };
    return o;
}

// An int (0/1/2 modes) as choices.
Opt modes(const char* key, const char* group, const char* label, const char* hint, int* value, std::vector<Choice> choices,
          std::function<void()> apply = nullptr) {
    Opt o{key, group, label, hint, std::move(choices), false, false};
    o.get = [value] { return std::to_string(*value); };
    o.set = [value](const std::string& v) { *value = std::atoi(v.c_str()); };
    o.apply = std::move(apply);
    o.page = 1;
    return o;
}

// A debug-page switch on a bool of g_cfg.
Opt dtoggle(const char* key, const char* group, const char* label, const char* hint, bool* flag, std::function<void()> apply = nullptr) {
    Opt o = toggle(key, group, label, hint, flag);
    o.apply = std::move(apply);
    o.page = 1;
    return o;
}

// A key only read when the game starts: its value is what vimp.ini says (or `def`), and a change only writes the file.
Opt restartRow(const char* key, const char* group, const char* label, const char* hint, const char* def, std::vector<Choice> choices,
               bool toggle = false);

std::string keyName(int vk) {
    if (vk >= VK_F1 && vk <= VK_F24) return "F" + std::to_string(vk - VK_F1 + 1);
    if ((vk >= '0' && vk <= '9') || (vk >= 'A' && vk <= 'Z')) return std::string(1, static_cast<char>(vk));
    if (vk == VK_CAPITAL) return "CAPS LOCK";
    if (vk == VK_LMENU) return "LEFT ALT";
    return "key " + std::to_string(vk);
}

// A device's name, short enough for the menu.
std::string shortName(const std::string& n, size_t max = 34) {
    std::wstring w = kit::wide(n);
    if (w.size() <= max) return n;
    return kit::narrow(w.substr(0, max - 1)) + "…";
}

// Microphone or speakers: "" is Windows' default; a device no longer there stays a choice until changed.
Opt device(const char* key, const char* label, const char* hint, bool mic) {
    Opt o{key, "Microphone and speakers", label, hint, {{"", "Windows default"}}, false, false};
    o.emptyIsValue = true;
    o.get = [mic] { return mic ? g_cfg.voiceIn : g_cfg.voiceOut; };
    o.set = [mic](const std::string& v) {
        (mic ? g_cfg.voiceIn : g_cfg.voiceOut) = v;
        g_voice.setDevices(g_cfg.voiceIn, g_cfg.voiceOut);
        if (g_voiceOn) voice::restartDevices();
    };
    o.refresh = [mic](Opt& self) {
        std::vector<voice::Device> list = voice::devices(mic);
        std::string def = "Windows default";
        for (auto& d : list)
            if (d.isDefault) def = "Default: " + d.name;
        self.choices = {{"", shortName(def)}};
        bool have = false;
        std::string cur = self.get();
        for (auto& d : list) {
            self.choices.push_back({d.id, shortName(d.name)});
            have = have || d.id == cur;
        }
        if (!cur.empty() && !have) self.choices.push_back({cur, "Not connected"});
    };
    return o;
}

void voiceRows(std::vector<Opt>& o) {
    o.push_back(device("voice_input_device", "Microphone", "Where your voice comes from. Default follows Windows.", true));
    o.push_back(device("voice_output_device", "Speakers or headphones", "Where the others' voices play. Default follows Windows.", false));
    {
        Opt m{"mic_level", "Microphone and speakers", "Microphone level", "Speak: the bar moves. The tick is where the open microphone starts.", {{"", ""}}, false, false};
        m.transient = true;
        m.get = [] { return std::string(); };
        m.set = [](const std::string&) {};
        m.meter = [] { return g_voiceOn ? kit::micMeter(g_voice.micLevel.load()) : 0.0f; };
        m.mark = [] { return g_cfg.voiceMode == voice::Mode::Open ? kit::micMeter(g_cfg.vadLevel) : -1.0f; };
        o.push_back(m);
    }
    {
        Opt h{"hear_myself", "Microphone and speakers", "Hear yourself", "Your microphone in your headphones, as the others hear it. Only you; off when the menu closes.",
              {{"1", "On"}, {"0", "Off"}}, true, false};
        h.transient = true;
        h.get = [] { return std::string(g_voice.monitor.load() ? "1" : "0"); };
        h.set = [](const std::string& v) { g_voice.monitor = !g_voice.listenOnly() && v != "0"; };
        o.push_back(h);
    }
    {
        Opt t{"test_sound", "Microphone and speakers", "Test the speakers", "Plays two notes where the voices play.", {{"play", "Play"}}, false, false};
        t.transient = true;
        t.button = true;
        t.get = [] { return std::string("play"); };
        t.set = [](const std::string&) { g_voice.testSound(); };
        o.push_back(t);
    }
}

std::string secondsLabel(float v) { return v == 0 ? "Never" : std::to_string(static_cast<int>(v)) + " s"; }

// Weapon keys: the letter, or none.
Opt keyRow(const char* key, const char* group, const char* label, const char* hint, int* vk) {
    Opt o{key, group, label, hint, {{"none", "None"}, {"B", "B"}, {"E", "E"}, {"F", "F"}, {"G", "G"}, {"Q", "Q"}, {"X", "X"}, {"Z", "Z"}}, false, false};
    o.get = [vk] { return keyIniName(*vk); };
    o.set = [vk](const std::string& v) { *vk = keyByName(v); };
    o.page = 1;
    return o;
}

extern int g_menuKey;  // below

// A key's label in the menu: "Caps Lock" for CAPSLOCK and the like; letters and F keys as they are.
std::string keyLabel(const std::string& n) {
    if (n == "none") return "None";
    if (n == "CAPSLOCK") return "Caps Lock";
    if (n == "LALT") return "Left Alt";
    if (n == "UP" || n == "DOWN" || n == "LEFT" || n == "RIGHT") return std::string(1, n[0]) + chatcmd::lower(n.substr(1)) + " arrow";
    return n;
}

// A key on the settings page (group Keys), applied at once: `names` are its choices as vimp.ini writes them; one the
// player set by hand stays a choice. `none` among them lets it be turned off; else a key that is not one is ignored.
Opt keyOpt(const char* key, const char* label, const char* hint, int* vk, std::vector<std::string> names) {
    std::vector<Choice> ch;
    bool noneOk = false;
    for (const std::string& n : names) {
        ch.push_back({n, keyLabel(n)});
        noneOk = noneOk || n == "none";
    }
    Opt o{key, "Keys", label, hint, ch, false, false};
    o.get = [vk] { return keyIniName(*vk); };
    o.set = [vk, noneOk](const std::string& v) {
        int k = keyByName(v);
        if (k || noneOk) *vk = k;
    };
    o.refresh = [ch](Opt& self) {
        self.choices = ch;
        std::string cur = self.get();
        bool have = false;
        for (auto& c : ch) have = have || c.value == cur;
        if (!have) self.choices.insert(self.choices.begin(), {cur, keyLabel(cur)});
    };
    o.refresh(o);
    return o;
}

// The game's keys, on the settings page. console_key and big_map_key are read when the game starts.
void keyRows(std::vector<Opt>& o) {
    o.push_back(keyOpt("chat_key", "Open the chat", "Enter, or a letter if you prefer.", &ui::g_chatKey, {"Enter", "T", "Y", "U"}));
    o.push_back(keyOpt("players_key", "Player list", "Shows and hides the list of players.", &ui::s.listKey, {"F3", "F1", "F12", "P"}));
    o.push_back(keyOpt("voice_key", "Push to talk", "Held to talk, when Talk is push to talk.", &g_cfg.voiceKey, {"N", "CAPSLOCK", "LALT", "B", "Z"}));
    o.push_back(keyOpt("menu_key", "VI:MP in the game", "Opens the launcher here; with Shift, this menu.", &g_menuKey, {"F2", "F1", "F12"}));
    o.push_back(keyOpt("debug_key", "Debug panel", "Shows and hides the debug panel, when it is on.", &g_cfg.debugKey, {"F11", "F12", "F1"}));
    o.push_back(keyOpt("scoreboard_key", "Scoreboard", "Held to show the scoreboard.", &g_cfg.scoreboardKey, {"F4", "F1", "F12", "none"}));
    o.push_back(keyOpt("map_key", "Minimap", "Brings the game's minimap up for a few seconds.", &g_cfg.mapKey, {"DOWN", "UP", "LEFT", "RIGHT", "none"}));
    Opt c = restartRow("console_key", "Keys", "Console", "Opens the F8 console. Takes effect when the game starts again.", "F8",
                       {{"F8", "F8"}, {"F1", "F1"}, {"F12", "F12"}});
    c.page = 0;
    o.push_back(c);
    Opt m = restartRow("big_map_key", "Keys", "Big map", "Opens and closes the game's map (game 1.0.2.1). Takes effect when the game starts again.", "M",
                       {{"M", "M"}, {"J", "J"}, {"K", "K"}, {"L", "L"}});
    m.get = [get = m.get] {  // none, what a vimp.ini from before had: M (mapkey.h)
        std::string v = get();
        return keyByName(v) ? v : std::string("M");
    };
    m.page = 0;
    o.push_back(m);
}

// The rows of page 0 after the resources' own settings: what each resource's page may use (nui_media.h).
kit::MenuRow mediaRow(const nui_media::Row& m) {
    kit::MenuRow r;
    r.group = "Resource: " + m.resource;
    const bool net = m.kind == nui_media::Kind::Net;
    r.label = net ? "Local network" : m.kind == nui_media::Kind::Mic ? "Microphone" : "Webcam";
    r.value = m.waiting ? "Asks now" : m.answer == nui_media::Answer::Allow ? "Allowed" : m.answer == nui_media::Answer::Block ? "Blocked" : "Ask";
    r.hint = m.waiting ? "Right allows it, left blocks it. Kept for this server and resource."
             : m.live  ? "In use now. Left takes it back: the page stops, or is loaded again."
             : net     ? "The programs on this PC and the devices at home, for this resource on this server."
                       : "For this resource on this server. The screen can never be recorded.";
    if (net && m.waiting) r.hint = "Right allows it, left blocks it. It is the programs on this PC and the devices at home: some voice programs need it.";
    r.plain = true;
    return r;
}

// The debug and tests page. Each row's key is read by vimp.cpp once at start into g_cfg, and used where it counts:
// changing g_cfg here is enough, unless `apply` says what else to do.
void debugRows(std::vector<Opt>& o) {
    const char* W = "Weapons";
    o.push_back(keyRow("weapon_drop_key", W, "Drop key", "Lets the weapon in hand go.", &g_cfg.weaponDropKey));
    o.push_back(keyRow("weapon_pickup_key", W, "Pick up key", "Picks up a weapon on the ground near you.", &g_cfg.weaponPickupKey));
    o.push_back(keyRow("point_key", W, "Point key", "Held to point where the camera looks.", &g_cfg.pointKey));

    const char* V = "Vehicles";
    o.push_back(keyRow("passenger_key", V, "Passenger key", "Gets you into the nearest car's free passenger seat.", &g_cfg.passengerKey));
    o.push_back(modes("car_copies_max", V, "Car copies at most", "The most cars of other players made at once; the farthest wait.", &g_cfg.carCopiesMax,
                      {{"16", "16"}, {"32", "32"}, {"64", "64"}, {"96", "96"}, {"128", "128"}, {"256", "256"}}));

    const char* L = "Logs";
    o.push_back(restartRow("prompt_debug", L, "Prompt log", "In vimp.log, why each resource prompt is drawn or not.", "0",
                           {{"1", "On"}, {"0", "Off"}}, true));
}

std::vector<Opt>& opts() {
    static std::vector<Opt> o;
    if (!o.empty()) return o;
    o.push_back(toggle("debug", "Interface", "Debug panel", "The network and sync panel, top left, and the world marks.",
                       &g_cfg.debug, [](bool on) { if (on) g_debugShown = true; }));
    o.push_back(number("tag_range", "Interface", "Name tag distance", "Players further away get no tag.", &ui::s.tagRange,
                       numbers({50, 100, 150, 250, 500}, metresLabel)));
    o.push_back(toggle("disable_phone", "Interface", "Game phone off",
                       "On: the game's phone does not open (INPUT_PHONE disabled, and the T key kept from the game).",
                       &g_phoneOff));
    o.push_back(number("ui_scale", "Interface", "Interface size", "Everything VI:MP draws, bigger or smaller.", &ui::s.scale,
                       numbers({0.75f, 0.9f, 1, 1.1f, 1.25f, 1.5f}, percent)));
    {
        // The player's own switch; voiceFollowResources opens the microphone within a second, if a resource uses voice.
        Opt v = toggle("voice", "Voice", "Voice chat", "Off: you neither hear nor are heard.", &g_cfg.voice);
        v.refresh = [](Opt& self) {
            bool here = g_myId < 0 || voice::scripted().active;
            self.hint = here ? "Off: you neither hear nor are heard."
                             : "No resource on this server uses voice chat (voice, pma-voice...). Your settings stay for the next.";
        };
        o.push_back(v);
    }
    {
        Opt m{"voice_mode", "Voice", "Talk", "", {{"ptt", "Push to talk"}, {"open", "Open microphone"}, {"listen", "Listen only"}}, false, false};
        static std::string hint = "Push to talk: hold " + keyName(g_cfg.voiceKey) + ". Open: when you speak. Listen only: never open the microphone.";
        m.hint = hint.c_str();
        m.get = [] { return std::string(voice::modeName(g_cfg.voiceMode)); };
        m.set = [](const std::string& v) {
            auto next = voice::parseMode(v);
            const bool devicesChange = (g_cfg.voiceMode == voice::Mode::Listen) != (next == voice::Mode::Listen);
            g_cfg.voiceMode = next;
            if (devicesChange && g_voiceOn) { voiceStop(); voiceStart(); }
        };
        o.push_back(m);
    }
    o.push_back(number("voice_volume", "Voice", "Voice volume", "How loud the others are.", &g_cfg.voiceVolume,
                       numbers({0, 0.25f, 0.5f, 0.75f, 1, 1.25f, 1.5f, 2}, percent)));
    o.push_back(number("mic_gain", "Voice", "Microphone gain", "How loud you are to the others.", &g_cfg.micGain,
                       numbers({0.5f, 0.75f, 1, 1.5f, 2, 3}, percent)));
    {
        Opt l = modes("chat_lines", "Interface", "Chat lines", "Lines of chat shown while you are not typing.", &ui::g_chatLines,
                      {{"3", "3"}, {"5", "5"}, {"7", "7"}, {"10", "10"}, {"15", "15"}});
        l.set = [](const std::string& v) { ui::g_chatLines = std::clamp(std::atoi(v.c_str()), 1, 30); };
        l.page = 0;
        o.push_back(l);
        Opt t = modes("chat_lines_typing", "Interface", "Chat lines while typing", "Lines of chat shown while you type.",
                      &ui::g_chatLinesTyping, {{"8", "8"}, {"12", "12"}, {"16", "16"}, {"20", "20"}, {"30", "30"}});
        t.set = [](const std::string& v) { ui::g_chatLinesTyping = std::clamp(std::atoi(v.c_str()), 1, 40); };
        t.page = 0;
        o.push_back(t);
    }
    voiceRows(o);
    keyRows(o);
    debugRows(o);
    return o;
}

// The choice a value is: the same one, else the nearest number.
int indexOf(const Opt& o, const std::string& v) {
    for (size_t i = 0; i < o.choices.size(); ++i)
        if (o.choices[i].value == v) return static_cast<int>(i);
    if (!o.level) return 0;
    double x = std::atof(v.c_str()), best = 1e30;
    int at = 0;
    for (size_t i = 0; i < o.choices.size(); ++i) {
        double d = std::fabs(std::atof(o.choices[i].value.c_str()) - x);
        if (d < best) { best = d; at = static_cast<int>(i); }
    }
    return at;
}

// ---- vimp.ini ------------------------------------------------------------------------------------------
std::string iniPath() { return g_dir + "vimp.ini"; }
FILETIME g_seen{};                       // the file's time when we last read or wrote it
std::map<std::string, std::string> g_ini;  // what vimp.ini said for each row's key then
uint64_t g_lastCheck = 0;

bool fileTime(FILETIME& t) {
    WIN32_FILE_ATTRIBUTE_DATA d;
    if (!GetFileAttributesExA(iniPath().c_str(), GetFileExInfoStandard, &d)) return false;
    t = d.ftLastWriteTime;
    return true;
}

// The file's own value (no VIMP_* here: this is what someone wrote in it); "" when the key is not there.
std::string fromFile(const char* key) {
    char buf[256];
    GetPrivateProfileStringA("vimp", key, "", buf, sizeof buf, iniPath().c_str());
    return buf;
}

void readAll() {
    fileTime(g_seen);
    for (auto& o : opts())
        if (!o.transient) g_ini[o.key] = fromFile(o.key);
}

Opt restartRow(const char* key, const char* group, const char* label, const char* hint, const char* def, std::vector<Choice> choices,
               bool toggle) {
    Opt o{key, group, label, hint, std::move(choices), toggle, false};
    std::string k = key, d = def;
    o.get = [k, d] {
        auto it = g_ini.find(k);
        return it == g_ini.end() || it->second.empty() ? d : it->second;
    };
    o.set = [](const std::string&) {};  // written by change(); read when the game starts
    o.restart = true;
    o.page = 1;
    return o;
}

// Sets key=value in the [vimp] section, keeping every other line (comments, order, and UTF-8 names as they are:
// WritePrivateProfileString would rewrite the file in the ANSI code page).
bool setKey(const std::string& path, const char* key, const std::string& value) {
    std::string text;
    if (FILE* f = _fsopen(path.c_str(), "rb", _SH_DENYNO)) {
        char buf[4096];
        size_t n;
        while ((n = fread(buf, 1, sizeof buf, f)) > 0) text.append(buf, n);
        fclose(f);
    }
    std::vector<std::string> lines;
    for (size_t at = 0; at <= text.size();) {
        size_t nl = text.find('\n', at);
        std::string l = text.substr(at, nl == std::string::npos ? std::string::npos : nl - at);
        if (!l.empty() && l.back() == '\r') l.pop_back();
        lines.push_back(l);
        if (nl == std::string::npos) break;
        at = nl + 1;
    }
    while (!lines.empty() && lines.back().empty()) lines.pop_back();
    auto trim = [](std::string s) {
        size_t a = s.find_first_not_of(" \t"), b = s.find_last_not_of(" \t");
        return a == std::string::npos ? std::string() : s.substr(a, b - a + 1);
    };
    auto lower = [](std::string s) {
        for (auto& c : s) c = static_cast<char>(std::tolower(static_cast<unsigned char>(c)));
        return s;
    };
    std::string line = std::string(key) + "=" + value;
    int start = -1, end = static_cast<int>(lines.size());
    for (int i = 0; i < static_cast<int>(lines.size()); ++i) {
        std::string t = trim(lines[i]);
        if (t.size() > 1 && t.front() == '[' && t.back() == ']') {
            if (start >= 0) { end = i; break; }
            if (lower(trim(t.substr(1, t.size() - 2))) == "vimp") start = i + 1;
        }
    }
    if (start < 0) {
        if (!lines.empty()) lines.push_back("");
        lines.push_back("[vimp]");
        lines.push_back(line);
    } else {
        int found = -1;
        for (int i = start; i < end; ++i) {
            std::string t = trim(lines[i]);
            if (t.empty() || t[0] == ';' || t[0] == '#') continue;
            size_t eq = t.find('=');
            if (eq != std::string::npos && lower(trim(t.substr(0, eq))) == lower(key)) { found = i; break; }
        }
        if (found >= 0) lines[found] = line;
        else {
            int at = end;
            while (at > start && trim(lines[at - 1]).empty()) --at;
            lines.insert(lines.begin() + at, line);
        }
    }
    std::string out;
    for (auto& l : lines) out += l + "\r\n";
    FILE* f = _fsopen(path.c_str(), "wb", _SH_DENYWR);
    if (!f) return false;
    bool ok = fwrite(out.data(), 1, out.size(), f) == out.size();
    fclose(f);
    return ok;
}

void write(const Opt& o, const std::string& v) {
    if (!setKey(iniPath(), o.key, v)) logf("settings: cannot write %s", iniPath().c_str());
    g_ini[o.key] = v;
    fileTime(g_seen);
}

std::string g_status;
uint64_t g_statusAt = 0;

// Once a second: if someone else changed vimp.ini, apply the keys that changed.
void watch(uint64_t now) {
    if (now - g_lastCheck < 1000) return;
    g_lastCheck = now;
    FILETIME t;
    if (!fileTime(t) || CompareFileTime(&t, &g_seen) == 0) return;
    g_seen = t;
    std::string changed;
    for (auto& o : opts()) {
        if (o.transient) continue;
        std::string v = fromFile(o.key);
        if (v == g_ini[o.key]) continue;
        g_ini[o.key] = v;
        if (o.restart || (v.empty() && !o.emptyIsValue) || v == o.get()) continue;
        o.set(v);
        if (o.apply) o.due = true;
        changed += std::string(changed.empty() ? "" : ", ") + o.key + "=" + v;
    }
    if (changed.empty()) return;
    logf("settings: vimp.ini changed: %s", changed.c_str());
    g_status = "Updated from vimp.ini";
    g_statusAt = now;
    ui::notice("Settings", "updated from the launcher", kit::kAqua);
}

// ---- the menu -------------------------------------------------------------------------------------------
bool g_open = false;
// Pages: 0 settings, 1 debug and tests (the rows of opts()), 2 servers (lobby.h). Tab goes servers, settings, debug.
constexpr int kServers = 2;
int g_page = 0;
int g_sels[3] = {0, 0, 0};  // the chosen row of each page: an index into rows(page), or into serverRows()
const char* kPageTitle[3] = {"SETTINGS", "DEBUG · TESTS", "SERVERS"};
int nextPage(int p) { return p == kServers ? 0 : p == 0 ? 1 : kServers; }

// The Servers page: Refresh, then the servers in the order lobby.h keeps them.
std::vector<serverlist::Server> serverRows() {
    std::lock_guard<std::mutex> lk(lobby::g_mu);
    return lobby::g_list;
}

// The rows of a page, as indexes into opts().
std::vector<int> rows(int page) {
    std::vector<int> r;
    for (size_t i = 0; i < opts().size(); ++i)
        if (opts()[i].page == page) r.push_back(static_cast<int>(i));
    return r;
}
int g_menuKey = VK_F2;
uint64_t g_now = 0;

// The key that closed the menu: the game still gets no keys until it is released and a few frames more, or the
// game sees the end of an Esc and opens its own menu.
DWORD g_closingKey = 0;
int g_holdFrames = 0;

void close(DWORD key) {
    g_open = false;
    g_closingKey = key;
    g_voice.monitor = false;  // hearing yourself is a test: it ends with the menu
}

void stepOpt(Opt& o, int dir);

void change(int dir) {
    if (g_page == kServers) {
        if (dir < 0) return;
        int sel = g_sels[kServers];
        if (sel == 0) {
            lobby::refresh();
            return;
        }
        std::vector<serverlist::Server> list = serverRows();
        if (sel - 1 < static_cast<int>(list.size())) lobby::press(list[static_cast<size_t>(sel - 1)], g_now);
        return;
    }
    std::vector<int> r = rows(g_page);
    const auto resourceRows = g_page == 0 ? scripts::settingRows() : std::vector<resource_settings::Row>{};
    const auto mediaRows = g_page == 0 ? nui::media().rows() : std::vector<nui_media::Row>{};
    const int count = static_cast<int>(r.size() + resourceRows.size() + mediaRows.size());
    if (!count) return;
    const int selected = std::clamp(g_sels[g_page], 0, count - 1);
    if (const int at = selected - static_cast<int>(r.size() + resourceRows.size()); at >= 0) {
        if (nui::media().step(mediaRows[static_cast<size_t>(at)].id, dir)) {
            g_status = "Saved";
            g_statusAt = g_now;
        }
        return;
    }
    if (selected >= static_cast<int>(r.size())) {
        g_status = scripts::toggleSetting(resourceRows[selected - r.size()].id) ? "Change queued" : "Change failed";
        g_statusAt = g_now;
        return;
    }
    stepOpt(opts()[r[selected]], dir);
}

// One row stepped (dir -1 or +1), or its button pressed: here, and from the game's pause menu (pausemenu_rows.h).
void stepOpt(Opt& o, int dir) {
    if (o.button) {
        o.set(o.choices[0].value);
        logf("settings: %s", o.key);
        g_status = "Playing";
        g_statusAt = g_now;
        return;
    }
    if (o.meter) return;
    if (o.transient) {
        int n = static_cast<int>(o.choices.size());
        o.set(o.choices[(indexOf(o, o.get()) + dir + n) % n].value);
        return;
    }
    int n = static_cast<int>(o.choices.size());
    int i = (indexOf(o, o.get()) + dir + n) % n;
    o.set(o.choices[i].value);
    if (o.apply) o.due = true;
    write(o, o.choices[i].value);
    logf("settings: %s=%s%s", o.key, o.choices[i].value.c_str(), o.restart ? " (read when the game starts)" : "");
    g_status = o.restart ? "Saved: restart the game" : "Saved";
    g_statusAt = g_now;
}

bool g_forAsk = false;  // opened to answer a page: the page's keyboard waits, and the answer closes the menu
uint64_t g_askRow = 0;   // the row it asks about

// While a page asks, the menu opens on its row.
void toAsk() {
    const nui_media::Asking a = nui::media().asking(GetTickCount64());
    if (!a.id) return;
    const std::vector<nui_media::Row> list = nui::media().rows();
    for (size_t i = 0; i < list.size(); ++i) {
        if (list[i].id != a.id) continue;
        g_forAsk = true;
        g_askRow = a.id;
        g_page = 0;
        g_sels[0] = static_cast<int>(rows(0).size() + scripts::settingRows().size() + i);
    }
}

void openMenu(int page) {
    g_open = true;
    ui::g_menuOpen = true;
    g_status.clear();
    g_page = page;
    for (auto& o : opts())
        if (o.refresh) o.refresh(o);
    toAsk();
    // The server list is read again when it is a minute old.
    if (page == kServers && (!lobby::g_readAt || GetTickCount64() - lobby::g_readAt > 60000)) lobby::refresh();
}

// The launcher's page, or this menu when it cannot be shown.
void openLauncher(uint64_t now) {
    if (launcherpage::open(lobby::hostExe(), lobby::g_on ? std::string() : g_cfg.server, g_menuKey, now, [](const char* s) { logf("%s", s); })) {
        if (launcherpage::state() == launcherpage::State::Opening) ui::notice("VI:MP", "Opening...", kit::kAqua);
    } else {
        openMenu(lobby::g_on ? kServers : 0);
    }
}

// Every frame. Whether the page is open: the menu is not, and the game and the scripts get no input.
bool launcherFrame(uint64_t now) {
    const launcherpage::Step s = launcherpage::step(now);
    if (!s.failed.empty()) openMenu(lobby::g_on ? kServers : 0);
    if (s.join) lobby::joinFromPage(*s.join);
    if (s.closed) {
        // As close(): the game sees neither the end of the key that closed it nor that of a click.
        const auto down = [](int vk) { return (GetAsyncKeyState(vk) & 0x8000) != 0; };
        g_closingKey = down(VK_ESCAPE) ? VK_ESCAPE : down(g_menuKey) ? static_cast<DWORD>(g_menuKey) : 0;
        g_holdFrames = 10;
    }
    if (launcherpage::state() != launcherpage::State::Open) return false;
    ui::g_menuOpen = true;
    vimp::gamehost::input::Active::blockForFrame(vimp::gamehost::input::FrameBlock::keyboardAndPadNavigation);
    return true;
}

void onKey(const vimp::gamehost::input::KeyEvent& event) {
    const auto key = event.key;
    const bool wasDown = event.wasDown, isUp = event.isUp;
    // In-game pages: a page holding the keyboard gets the keys, not us (the page window in front
    // used to keep them from the game's window).
    if (!isUp && nui::keyboardTaken()) return;
    if (isUp) {
        if (g_closingKey && key == g_closingKey) { g_closingKey = 0; g_holdFrames = 10; }
        return;
    }
    if (g_closingKey) return;
    if (!g_open) {
        if (static_cast<int>(key) != g_menuKey || wasDown || ui::g_typing || ui::g_consoleOpen) return;
        const uint64_t now = GetTickCount64();
        if (launcherpage::state() != launcherpage::State::Closed) launcherpage::close();  // pressed again before it came
        else if ((GetKeyState(VK_SHIFT) & 0x8000) || nui::media().asking(now).id) openMenu(lobby::g_on ? kServers : 0);
        else openLauncher(now);
        return;
    }
    int n = g_page == kServers ? static_cast<int>(serverRows().size()) + 1 : static_cast<int>(rows(g_page).size());
    if (g_page == 0) n += static_cast<int>(scripts::settingRows().size() + nui::media().rows().size());
    int& sel = g_sels[g_page];
    if (n) sel = std::clamp(sel, 0, n - 1);
    if ((static_cast<int>(key) == g_menuKey && !wasDown) || key == VK_ESCAPE || key == VK_GAMEPAD_B) close(key);
    else if (key == VK_TAB || key == VK_NEXT || key == VK_PRIOR || key == VK_GAMEPAD_LEFT_SHOULDER || key == VK_GAMEPAD_RIGHT_SHOULDER) {
        g_page = nextPage(g_page);
        g_status.clear();
        if (g_page == kServers && (!lobby::g_readAt || GetTickCount64() - lobby::g_readAt > 60000)) lobby::refresh();
    } else if (n == 0) return;
    else if (key == VK_UP || key == VK_GAMEPAD_DPAD_UP) sel = (sel + n - 1) % n;
    else if (key == VK_DOWN || key == VK_GAMEPAD_DPAD_DOWN) sel = (sel + 1) % n;
    else if (key == VK_LEFT || key == VK_GAMEPAD_DPAD_LEFT) change(-1);
    else if (key == VK_RIGHT || key == VK_GAMEPAD_DPAD_RIGHT || key == VK_RETURN || key == VK_SPACE || key == VK_GAMEPAD_A) change(1);
    // The page has its answer: on to its next question, or back to it.
    if (g_open && g_forAsk && g_page == 0 && (key == VK_LEFT || key == VK_RIGHT || key == VK_RETURN || key == VK_SPACE ||
                                              key == VK_GAMEPAD_A || key == VK_GAMEPAD_DPAD_LEFT || key == VK_GAMEPAD_DPAD_RIGHT)) {
        const uint64_t next = nui::media().asking(GetTickCount64()).id;
        if (!next) close(key);
        else if (next != g_askRow) toAsk();
    }
}

std::string wanted(const nui_media::Asking& a) {
    const std::string net = "your local network";
    if (!a.mic && !a.cam) return net;
    return (a.mic && a.cam ? "your microphone and webcam" : a.mic ? "your microphone" : "your webcam") + (a.net ? ", and " + net : "");
}

// The sign of what is in use, always; the question while a page asks and the menu is closed. A page that holds the
// keyboard keeps menu_key from onKey, so it is read here then.
void mediaFrame() {
    std::vector<kit::MediaLiveView> live;
    for (const nui_media::Row& m : nui::media().rows())
        if (m.live && live.size() < 4) live.push_back({m.kind == nui_media::Kind::Mic ? "MICROPHONE" : "WEBCAM", m.resource});
    if (!live.empty()) kit::mediaLive(live);
    if (g_forAsk && !g_open && !ui::g_menuOpen) g_forAsk = false;
    nui::suspendKeyboard(g_forAsk);
    static bool wasDown = false;
    static uint64_t asked = 0;
    const nui_media::Asking a = nui::media().asking(GetTickCount64());
    if (!a.id) {
        asked = 0;
        wasDown = true;  // held when the question comes: not an answer to it
        return;
    }
    if (a.id != asked) logf("nui: [%s] asks for %s (%s answers)", a.resource.c_str(), wanted(a).c_str(), keyName(g_menuKey).c_str());
    asked = a.id;
    const bool down = (GetAsyncKeyState(g_menuKey) & 0x8000) != 0;
    if (down && !wasDown && !g_open && !g_closingKey && launcherpage::state() == launcherpage::State::Closed && ((nui::keyboardTaken() && gameInFront()) || nui::helperFocused()) && !ui::g_typing && !ui::g_consoleOpen)
        openMenu(0);
    wasDown = down;
    if (!g_open || !g_forAsk) kit::mediaAsk({a.resource, wanted(a), keyName(g_menuKey), a.left});
}

void load() {
    if (int vk = keyByName(iniString("menu_key", "F2"))) g_menuKey = vk;
    readAll();
    vimp::gamehost::input::Active::subscribe<onKey>();
    logf("settings: menu on %s, %zu rows, watching %s", keyName(g_menuKey).c_str(), opts().size(), iniPath().c_str());
}

// Every frame, after ui::draw (which starts the kit's frame).
void frame(uint64_t now) {
    static bool loaded = false;
    if (!loaded) { load(); loaded = true; }
    g_now = now;
    watch(now);
    mediaFrame();
    for (auto& o : opts())  // what a change needs done in the game, here on its thread
        if (o.due) {
            o.due = false;
            o.apply();
        }
    // A modal resource consumes the key before onKey. Leave media permission prompts to mediaFrame.
    nuisurf::setPageMenuKey(g_menuKey);
    if (nuisurf::takePageMenuKey() && !g_open && !g_closingKey && !ui::g_typing && !ui::g_consoleOpen &&
        launcherpage::state() == launcherpage::State::Closed && nui::keyboardTaken() && gameInFront() &&
        !nui::media().asking(now).id && !lobby::g_wantMenu)
        openLauncher(now);
    if (lobby::g_wantMenu) {
        lobby::g_wantMenu = false;
        if (!g_open && !ui::g_typing && !ui::g_consoleOpen) openLauncher(now);
    }
    if (launcherFrame(now)) return;
    if (!g_open) {
        if (g_closingKey || g_holdFrames > 0) {
            vimp::gamehost::input::Active::blockForFrame(vimp::gamehost::input::FrameBlock::keyboardAndPadNavigation);
            // Missed the release (the window lost focus): let go once the key is up.
            if (g_closingKey && !(GetAsyncKeyState(static_cast<int>(g_closingKey)) & 0x8000) && g_closingKey < 0xC0) { g_closingKey = 0; g_holdFrames = 10; }
            if (!g_closingKey && --g_holdFrames <= 0) ui::g_menuOpen = false;
        }
        return;
    }
    vimp::gamehost::input::Active::blockForFrame(vimp::gamehost::input::FrameBlock::keyboardAndPadNavigation);
    kit::MenuView v;
    v.keyName = keyName(g_menuKey);
    v.title = kPageTitle[g_page];
    v.pages = std::string("TAB ") + kPageTitle[nextPage(g_page)];
    if (g_page == kServers) {
        std::vector<serverlist::Server> list = serverRows();
        v.sel = g_sels[kServers] = std::clamp(g_sels[kServers], 0, static_cast<int>(list.size()));
        v.status = lobby::status(now);
        kit::MenuRow refresh;
        refresh.label = lobby::g_on ? "Offline: pick a server to play on" : "Playing on " + g_cfg.server;
        refresh.value = "Refresh";
        refresh.button = true;
        refresh.hint = "Enter twice on a server: the game restarts on it";
        v.rows.push_back(refresh);
        for (const auto& s : list) {
            kit::MenuRow r;
            r.group = s.group == "saved" ? "SAVED" : "PUBLIC";
            r.label = serverlist::title(s);
            r.value = s.official ? "official · " + serverlist::value(s) : serverlist::value(s);
            r.hint = s.addr;
            v.rows.push_back(r);
        }
        kit::menu(v);
        return;
    }
    if (!g_status.empty() && now - g_statusAt < 2500) v.status = g_status;
    for (int at : rows(g_page)) {
        Opt& o = opts()[at];
        kit::MenuRow r;
        r.group = o.group;
        r.label = o.restart ? std::string(o.label) + " (restart)" : o.label;
        r.hint = o.hint;
        std::string cur = o.get();
        int i = indexOf(o, cur);
        r.value = o.choices[i].label;
        if (o.toggle) r.toggle = cur != "0";
        if (o.level && o.choices.size() > 1) r.level = static_cast<float>(i) / static_cast<float>(o.choices.size() - 1);
        if (o.meter) r.meter = o.meter();
        if (o.mark) r.mark = o.mark();
        r.button = o.button;
        v.rows.push_back(r);
    }
    if (g_page == 0) {
        for (const auto& setting : scripts::settingRows()) {
            kit::MenuRow r;
            r.group = "Resource: " + setting.resource;
            r.label = setting.label;
            r.hint = "Saved for this resource on this device.";
            r.toggle = setting.value ? 1 : 0;
            r.plain = true;
            v.rows.push_back(std::move(r));
        }
        for (const nui_media::Row& m : nui::media().rows()) v.rows.push_back(mediaRow(m));
    }
    if (!v.rows.empty()) g_sels[g_page] = std::clamp(g_sels[g_page], 0, static_cast<int>(v.rows.size()) - 1);
    else g_sels[g_page] = 0;
    v.sel = g_sels[g_page];
    kit::menu(v);
}

}  // namespace settings
