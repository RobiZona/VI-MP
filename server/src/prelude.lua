-- VI:MP's FiveM-compatible scripting layer, run in every resource's Lua state before its scripts.
-- The host (Rust) gives `__host` (primitives) and `msgpack`; this builds the FiveM API on them:
-- the scheduler (CreateThread, Wait, SetTimeout, promises), events, exports, commands, convars,
-- state bags, vectors and function references. Shared by the server and, later, vimp.asi.

local host = __host
__host = nil
local RES = host.resource_name()
local IS_SERVER = host.is_server()

-- ---- vectors ---------------------------------------------------------------------------------
local vec_mt = {}
local names = { x = 1, y = 2, z = 3, w = 4 }
local function mkvec(n, ...)
	local v = { ... }
	for i = 1, n do v[i] = tonumber(v[i]) or 0.0 end
	return setmetatable(v, vec_mt[n])
end
local function vop(op)
	return function(a, b)
		local n = type(a) == 'table' and rawlen(a) or rawlen(b)
		local r = {}
		for i = 1, n do
			local x, y = a, b
			if type(a) == 'table' then x = rawget(a, i) or 0.0 end
			if type(b) == 'table' then y = rawget(b, i) or 0.0 end
			r[i] = op(x, y)
		end
		return mkvec(n, table.unpack(r, 1, n))
	end
end
for n = 2, 4 do
	vec_mt[n] = {
		__vimp_vec = n,
		__index = function(v, k)
			local i = names[k]
			if i and i <= n then return rawget(v, i) end
			if k == 'xy' then return mkvec(2, v[1], v[2]) end
			if k == 'xyz' and n >= 3 then return mkvec(3, v[1], v[2], v[3]) end
			return nil
		end,
		__newindex = function(v, k, val)
			local i = names[k]
			if i and i <= n then rawset(v, i, val) end
		end,
		__add = vop(function(a, b) return a + b end),
		__sub = vop(function(a, b) return a - b end),
		__mul = vop(function(a, b) return a * b end),
		__div = vop(function(a, b) return a / b end),
		__unm = function(v)
			local r = {}
			for i = 1, n do r[i] = -rawget(v, i) end
			return mkvec(n, table.unpack(r, 1, n))
		end,
		__len = function(v)
			local s = 0
			for i = 1, n do s = s + rawget(v, i) ^ 2 end
			return math.sqrt(s)
		end,
		__eq = function(a, b)
			for i = 1, n do if rawget(a, i) ~= rawget(b, i) then return false end end
			return true
		end,
		__tostring = function(v)
			local p = {}
			for i = 1, n do p[i] = tostring(rawget(v, i)) end
			return ('vector%d(%s)'):format(n, table.concat(p, ', '))
		end,
	}
end
-- CfxLua (third_party/cfxlua) has vectors as a type of its own, FiveM's: these are for a plain Lua.
if not _VERSION:find('LuaGLM', 1, true) then
	function vector2(x, y) return mkvec(2, x, y) end
	function vector3(x, y, z)
		if type(x) == 'table' then return mkvec(3, x[1], x[2], x[3]) end
		return mkvec(3, x, y or x, z or x)
	end
	function vector4(x, y, z, w) return mkvec(4, x, y, z, w) end
	vec = vector3
end

-- ---- the scheduler -----------------------------------------------------------------------------
-- A thread: a coroutine, when it wakes, and the `source` it ran with.
local threads = {}
local current = nil

-- The profiler (docs/CONSOLE.md): while it records, each run of a thread or a handler is a scope named after where its
-- function was written ("chat/client.lua:12"). Our own wrappers have no name: what they run is told apart by `of`.
local labels = setmetatable({}, { __mode = 'k' })
local function label(fn)
	local l = labels[fn]
	if l == nil then
		-- The game's scripts have no debug.getinfo (client/script_sandbox.cpp): its host says it.
		local from, line
		if type(fn) ~= 'function' then from = nil
		elseif host.fn_where then from, line = host.fn_where(fn)
		else
			local i = debug.getinfo(fn, 'S')
			from, line = i.source, i.linedefined
		end
		from = from and from:match('^@(.+)$')
		l = from and from:sub(1, 5) ~= 'vimp/' and (line > 0 and ('%s:%d'):format(from, line) or from)
		labels[fn] = l
	end
	return l
end
local function prof_begin(fn)
	if fn == nil or not (host.prof_on and host.prof_on()) then return nil end
	local l = label(fn)
	return l and host.prof_enter(l, false)
end

local function step(t, ...)
	local prev = current
	current = t
	source = t.src
	local scope = prof_begin(t.of)
	local ok, res = coroutine.resume(t.co, ...)
	if scope then host.prof_leave(scope) end
	current = prev
	source = prev and prev.src or nil
	if not ok then
		host.error(debug.traceback(t.co, tostring(res)))
		return
	end
	if coroutine.status(t.co) ~= 'dead' then
		t.wake = host.now() + (tonumber(res) or 0)
		threads[#threads + 1] = t
	end
end

-- `of`: the script's function that fn runs, when fn is a wrapper of ours.
local function spawn_for(of, fn, src, ...)
	step({ co = coroutine.create(fn), of = of, src = src, wake = 0 }, ...)
end
local function spawn(fn, src, ...) spawn_for(fn, fn, src, ...) end
__vimp_spawn_for = spawn_for -- for the second layer (prelude_compat.lua)

Citizen = {}
function Citizen.CreateThread(fn) threads[#threads + 1] = { co = coroutine.create(fn), of = fn, src = nil, wake = 0 } end
function Citizen.CreateThreadNow(fn) spawn(fn, nil) end
local function requireWaitThread()
	if not current or coroutine.running() ~= current.co or not coroutine.isyieldable() then
		error('Wait() outside a thread: use CreateThread', 3)
	end
end
function Citizen.Wait(ms)
	requireWaitThread()
	coroutine.yield(ms or 0)
end
function Citizen.SetTimeout(ms, fn)
	spawn_for(fn, function()
		Citizen.Wait(ms)
		fn()
	end, nil)
end
function Citizen.Trace(s) host.print(tostring(s)) end
CreateThread = Citizen.CreateThread
CreateThreadNow = Citizen.CreateThreadNow
Wait = Citizen.Wait
SetTimeout = Citizen.SetTimeout

-- The host calls this every tick: wake the threads that are due.
function __vimp_tick()
	local now = host.now()
	local due, keep = {}, {}
	for _, t in ipairs(threads) do
		if t.wake <= now then due[#due + 1] = t else keep[#keep + 1] = t end
	end
	threads = keep
	for _, t in ipairs(due) do step(t) end
end

-- promises (the subset resources use)
promise = {}
promise.__index = promise
function promise.new() return setmetatable({ state = 0 }, promise) end
function promise:resolve(v)
	if self.state == 0 then self.state, self.value = 1, v end
end
function promise:reject(e)
	if self.state == 0 then self.state, self.value = 2, e end
end
function promise:next(f)
	CreateThread(function()
		local v = Citizen.Await(self)
		f(v)
	end)
end
function Citizen.Await(p)
	while p.state == 0 do Citizen.Wait(0) end
	if p.state == 2 then error(p.value, 2) end
	return p.value
end

-- Functions that are called only once: their reference is let go with that call.
local once = setmetatable({}, { __mode = 'k' })

local function settle(...)
	local first = ...
	if select('#', ...) ~= 1 or type(first) ~= 'table' or rawget(first, '__cfx_async_retval') == nil then return ... end
	if not current or coroutine.running() ~= current.co or not coroutine.isyieldable() then return ... end
	local p = promise.new()
	local function deliver(r, e)
		if r then p:resolve(r) elseif e then p:reject(e) end
	end
	once[deliver] = true
	first.__cfx_async_retval(deliver)
	return table.unpack(Citizen.Await(p))
end
__vimp_settle = settle -- for the second layer (prelude_runtimes.lua)

-- An export or a function called from outside this runtime runs in a coroutine of ours: it may Wait, as in
-- FiveM. If it does, it carries on as a thread here and the caller gets what FiveM gives it, a table whose
-- `__cfx_async_retval(cb)` delivers the results later (`settle` waits for them, as do JavaScript and C#).
local function run_remote(fn, args)
	local result, callback, waited
	local function deliver()
		if result[1] then callback({ table.unpack(result, 2, result.n) }) else callback(nil, result[2]) end
	end
	local t = { src = source, wake = 0, of = fn, co = coroutine.create(function()
		local function trace(e) return debug.traceback(tostring(e), 2) end
		result = table.pack(xpcall(fn, trace, table.unpack(args, 1, args.n)))
		if waited then
			-- The caller has gone on, so nothing else would report an error from here.
			if not result[1] then host.error(result[2]) end
			if callback then deliver() end
		end
	end) }
	local prev = current
	current = t
	local scope = prof_begin(fn)
	local ok, ms = coroutine.resume(t.co)
	if scope then host.prof_leave(scope) end
	current = prev
	if not ok then error(debug.traceback(t.co, tostring(ms)), 0) end
	if result then
		if not result[1] then error(result[2], 0) end
		return msgpack.pack_args(table.unpack(result, 2, result.n))
	end
	waited = true
	t.wake = host.now() + (tonumber(ms) or 0)
	threads[#threads + 1] = t
	local function retval(cb)
		callback = cb
		if result then deliver() end
	end
	once[retval] = true
	return msgpack.pack_args({ __cfx_async_retval = retval })
end

-- ---- function references -------------------------------------------------------------------------
-- A function passed to another resource (or over the network) travels as "resource:id".
local refs, nextRef = {}, 0
function __vimp_reffunc(fn)
	nextRef = nextRef + 1
	refs[nextRef] = fn
	return RES .. ':' .. nextRef
end
function __vimp_callref(id, payload)
	local fn = refs[tonumber(id)]
	if not fn then error('no such function reference ' .. tostring(id)) end
	if once[fn] then refs[tonumber(id)] = nil end
	return run_remote(fn, table.pack(msgpack.unpack_args(payload)))
end
local ref_mt = {
	__call = function(self, ...)
		return settle(msgpack.unpack_args(host.call_ref(self.__cfx_functionReference, msgpack.pack_args(...))))
	end,
}
function __vimp_makeref(r)
	local res, id = r:match('^(.*):(%d+)$')
	if res == RES then return refs[tonumber(id)] end
	return setmetatable({ __cfx_functionReference = r }, ref_mt)
end

-- ---- events --------------------------------------------------------------------------------------
local handlers, netSafe, nextKey = {}, {}, 0
local invoking = nil
local FALLBACK_EVENT = '__cfx_internal:commandFallback'

function AddEventHandler(name, fn)
	nextKey = nextKey + 1
	handlers[name] = handlers[name] or {}
	handlers[name][#handlers[name] + 1] = { key = nextKey, fn = fn }
	if IS_SERVER and name == FALLBACK_EVENT then host.command_fallback_registered(true) end
	return { key = nextKey, name = name }
end
function RemoveEventHandler(h)
	local list = h and handlers[h.name]
	if not list then return end
	for i, e in ipairs(list) do
		if e.key == h.key then
			table.remove(list, i)
			if IS_SERVER and h.name == FALLBACK_EVENT and #list == 0 then host.command_fallback_registered(false) end
			return
		end
	end
end
function RegisterNetEvent(name, fn)
	netSafe[name] = true
	if fn then return AddEventHandler(name, fn) end
end
RegisterServerEvent = RegisterNetEvent
AddNetEventHandler = RegisterNetEvent

-- The host: event `name` with packed arguments. `src`: the player it came from (net events) or nil.
function __vimp_dispatch(name, payload, src, fromNet, invoker)
	if fromNet and not netSafe[name] then return end
	local list = handlers[name]
	if not list or #list == 0 then return end
	local args = table.pack(msgpack.unpack_args(payload))
	local prevInv = invoking
	invoking = invoker
	for _, h in ipairs({ table.unpack(list) }) do
		spawn_for(h.fn, function() h.fn(table.unpack(args, 1, args.n)) end, src)
	end
	invoking = prevInv
end

function TriggerEvent(name, ...)
	host.trigger_local(name, msgpack.pack_args(...))
end

-- ---- playerConnecting (server) -------------------------------------------------------------------
-- FiveM's deferrals. The host keeps them (one per resource and connection) and decides; here they are
-- only said. `id` is the temporary source of the player who is connecting.
if IS_SERVER then
	-- The text of an Adaptive Card's TextBlocks, in order: all of a card VI:MP shows.
	local function cardText(node, out, depth)
		if type(node) ~= 'table' or depth > 16 then return out end
		if node.type == 'TextBlock' and type(node.text) == 'string' then out[#out + 1] = node.text end
		for _, key in ipairs({ 'body', 'items', 'columns' }) do
			if type(node[key]) == 'table' then
				for _, child in ipairs(node[key]) do cardText(child, out, depth + 1) end
			end
		end
		return out
	end

	function __vimp_connecting(playerName, id)
		local list = handlers['playerConnecting']
		if not list or #list == 0 then return end
		local function say(op, text) host.deferral(id, op, text == nil and '' or tostring(text)) end
		local function setKickReason(reason) say('reason', reason) end
		local deferrals = {
			defer = function() say('defer') end,
			update = function(message) say('update', message) end,
			presentCard = function(card)
				if type(card) == 'string' then
					local ok, v = pcall(json.decode, card)
					card = ok and v or nil
				end
				-- Adaptive Cards define this text for hosts that can't render the card's version.
				-- Use it literally on the legacy connection screen. No card action is processed.
				local fallback = type(card) == 'table' and card.fallbackText or nil
				if type(fallback) ~= 'string' or not fallback:find('%S') then
					fallback = table.concat(cardText(card, {}, 0), ' ')
				end
				say('card', fallback)
			end,
			done = function(reason)
				if reason == nil then
					say('done')
				else
					say('reject', type(reason) == 'string' and reason or 'Unknown error')
				end
			end,
			-- Data for the client's loading screen: VI:MP has none.
			handover = function() end,
		}
		for _, h in ipairs({ table.unpack(list) }) do
			spawn_for(h.fn, function() h.fn(playerName, setKickReason, deferrals) end, id)
		end
	end
end

function GetInvokingResource()
	if invoking == RES then return nil end
	return invoking
end

if IS_SERVER then
	function TriggerClientEvent(name, target, ...)
		host.trigger_client(name, tostring(target), msgpack.pack_args(...))
	end
	function TriggerClientEventInternal(name, target, payload, len)
		host.trigger_client(name, tostring(target), payload)
	end
	-- In pieces, at so many bytes a second (0: 25 000), so a large event does not hold back the others.
	TriggerLatentClientEvent = function(name, target, bps, ...)
		host.trigger_client_latent(name, tostring(target), msgpack.pack_args(...), tonumber(bps) or 0)
	end
	function TriggerLatentClientEventInternal(name, target, payload, len, bps)
		host.trigger_client_latent(name, tostring(target), payload, tonumber(bps) or 0)
	end
else
	function TriggerServerEvent(name, ...)
		host.trigger_server(name, msgpack.pack_args(...))
	end
	TriggerLatentServerEvent = function(name, bps, ...)
		host.trigger_server_latent(name, msgpack.pack_args(...), tonumber(bps) or 0)
	end
	function TriggerServerEventInternal(name, payload, len)
		host.trigger_server(name, payload)
	end
	function TriggerLatentServerEventInternal(name, payload, len, bps)
		host.trigger_server_latent(name, payload, tonumber(bps) or 0)
	end
end

-- ---- exports -------------------------------------------------------------------------------------
local myExports = {}
function __vimp_export(name, payload, invoker)
	local fn = myExports[name]
	if not fn then error(('no such export %s in resource %s'):format(name, RES)) end
	local prev = invoking
	invoking = invoker
	local ok, packed = pcall(run_remote, fn, table.pack(msgpack.unpack_args(payload)))
	invoking = prev
	if not ok then error(packed, 0) end
	return packed
end
local proxies = {}
exports = setmetatable({}, {
	__call = function(_, name, fn) myExports[name] = fn end,
	__index = function(_, res)
		if proxies[res] then return proxies[res] end
		local proxy
		proxy = setmetatable({}, {
			__index = function(_, fname)
				return function(first, ...)
					local args = table.pack(...)
					if first ~= proxy then args = table.pack(first, ...) end
					if res == RES then
						local fn = myExports[fname]
						if not fn then error(('no such export %s in resource %s'):format(fname, res), 2) end
						-- As in FiveM, a function passed to an export arrives as a callable table, on a self call too.
						for i = 1, args.n do
							local a = args[i]
							if type(a) == 'function' then
								args[i] = setmetatable({ __cfx_functionReference = __vimp_reffunc(a) }, { __call = function(_, ...) return a(...) end })
							end
						end
						return settle(fn(table.unpack(args, 1, args.n)))
					end
					return settle(msgpack.unpack_args(host.call_export(res, fname, msgpack.pack_args(table.unpack(args, 1, args.n)))))
				end
			end,
		})
		proxies[res] = proxy
		return proxy
	end,
})

-- ---- commands --------------------------------------------------------------------------------------
local commands = {}
function RegisterCommand(name, fn, restricted)
	commands[name:lower()] = fn
	host.register_command(name:lower(), restricted and true or false)
end
function __vimp_command(name, src, raw)
	local fn = commands[name]
	if not fn then return end
	local args = {}
	for w in raw:gmatch('%S+') do args[#args + 1] = w end
	table.remove(args, 1)
	spawn_for(fn, function() fn(src, args, raw) end, src)
end
function ExecuteCommand(line) host.execute(line) end

-- ---- convars ---------------------------------------------------------------------------------------
function GetConvar(name, def) return host.get_convar(name) or def end
function GetConvarInt(name, def)
	local v = tonumber(host.get_convar(name))
	if v then return math.floor(v) end
	return def
end
function GetConvarFloat(name, def) return tonumber(host.get_convar(name)) or def end
function GetConvarBool(name, def)
	local v = host.get_convar(name)
	if v == nil then return def end
	return v == 'true' or v == '1'
end
if IS_SERVER then
	-- VI:MP's own: a command on behalf of a player in the game, as if they had typed it in the chat (with their
	-- access rights). For a resource that carries the chat itself. True if a command of that name ran.
	function ExecutePlayerCommand(id, line) return host.execute_as(tonumber(id) or 0, tostring(line or '')) end
	function SetGameType(name) host.set_game_type(name) end
	function SetMapName(name) host.set_map_name(name) end
	function SetConvar(name, v) host.set_convar(name, tostring(v), false) end
	function SetConvarReplicated(name, v) host.set_convar(name, tostring(v), true) end
	SetConvarServerInfo = SetConvarReplicated
end

-- ---- state bags ------------------------------------------------------------------------------------
local bags = {}
local function bag(name)
	if bags[name] then return bags[name] end
	local b = {}
	local methods = {
		set = function(self, k, v, replicated)
			host.state_set(name, k, msgpack.pack(v), replicated ~= false)
		end,
	}
	setmetatable(b, {
		__index = function(_, k)
			if methods[k] then return methods[k] end
			local p = host.state_get(name, k)
			if p == nil then return nil end
			return msgpack.unpack(p)
		end,
		__newindex = function(_, k, v) host.state_set(name, k, msgpack.pack(v), true) end,
	})
	bags[name] = b
	return b
end
GlobalState = bag('global')
function Player(id) return { state = bag('player:' .. tostring(id)) } end
function Entity(id) return { state = bag('entity:' .. tostring(id)) } end
if not IS_SERVER then
	LocalPlayer = Player(host.my_server_id())
end

local stateHandlers, nextState = {}, 0
function AddStateBagChangeHandler(key, filter, fn)
	nextState = nextState + 1
	stateHandlers[nextState] = { key = key, filter = filter, fn = fn }
	return nextState
end
function RemoveStateBagChangeHandler(id) stateHandlers[id] = nil end
function __vimp_statechange(bagName, key, payload, replicated)
	local value = msgpack.unpack(payload)
	for _, h in pairs(stateHandlers) do
		if (h.key == nil or h.key == '' or h.key == key) and (h.filter == nil or h.filter == '' or h.filter == bagName) then
			spawn_for(h.fn, function() h.fn(bagName, key, value, 0, replicated) end, nil)
		end
	end
end
function GetPlayerFromStateBagName(name)
	local id = name:match('^player:(%d+)$')
	return id and tonumber(id) or 0
end
function GetEntityFromStateBagName(name)
	local id = name:match('^entity:(%d+)$')
	return id and tonumber(id) or 0
end

-- The legacy resolver above extracts a network id on both sides, even if it is not in scope.
-- These explicit conversions use the current entity registry and never infer the meaning of a number.
function GetEntityHandleFromStateBagName(name)
	if type(name) ~= 'string' or #name > 12 then return 0 end
	local id = tonumber(name:match('^entity:([1-9][0-9]*)$'))
	if not id or id > 0xffff then return 0 end
	if IS_SERVER then return host.entity_exists(id) and id or 0 end
	return host.net_entity(id)
end

function GetEntityStateBagNameFromHandle(entity)
	if type(entity) ~= 'number' then return nil end
	local handle = math.tointeger(entity)
	if not handle or handle < 1 or handle > 0x7fffffff then return nil end
	local net
	if IS_SERVER then
		if handle <= 0xffff and host.entity_exists(handle) then net = handle end
	else
		net = host.net_of(handle)
	end
	if not net or net == 0 then return nil end
	return 'entity:' .. net
end

-- ---- players (server) -------------------------------------------------------------------------
-- On the server a player's ped is its id (the network id of its entity).
if IS_SERVER then
	function GetPlayers()
		local r = {}
		for i, id in ipairs(host.players()) do r[i] = tostring(id) end
		return r
	end
	function GetNumPlayerIndices() return #host.players() end
	function GetPlayerFromIndex(i)
		local id = host.players()[i + 1]
		return id and tostring(id) or nil
	end
	function GetPlayerName(id) return host.player_name(tonumber(id) or 0) end
	function GetPlayerPed(id) return tonumber(id) or 0 end
	function DoesEntityExist(ent)
		local id = tonumber(ent) or 0
		return host.entity_exists(id) or host.player_pos(id) ~= nil
	end
	function GetEntityCoords(ent)
		local id = tonumber(ent) or 0
		local p = host.entity_pos(id) or host.player_pos(id)
		if not p then return vector3(0.0, 0.0, 0.0) end
		return vector3(p[1], p[2], p[3])
	end
	function GetPlayerIdentifiers(id)
		local n = GetPlayerName(id)
		if not n then return {} end
		return { 'vimp:' .. n }
	end
	function GetPlayerIdentifier(id, i) return GetPlayerIdentifiers(id)[(i or 0) + 1] end
	function GetNumPlayerIdentifiers(id) return #GetPlayerIdentifiers(id) end
	function GetPlayerEndpoint(id) return host.player_endpoint(tonumber(id) or 0) end
	-- Measured round-trip time in whole milliseconds; 0 while unmeasured or not connected.
	function GetPlayerPing(id) return host.player_ping(tonumber(id) or 0) end
	function DropPlayer(id, reason) host.drop_player(tonumber(id) or 0, tostring(reason or '')) end
	-- The name the others see on a player: its name tag, the player list, players.json (a roleplay character's name,
	-- say). At most 32 bytes; '' or nil gives the player's own name back. GetPlayerName, the identifiers, the log and
	-- bans keep going by the name the player connected with.
	function SetPlayerDisplayName(id, name) host.set_player_shown_name(tonumber(id) or 0, tostring(name or '')) end
	-- Voice: a muted player's voice reaches no one (docs/VOICE.md).
	function MumbleSetPlayerMuted(id, m)
		id = tonumber(id) or 0
		host.voice_mute(id, m and true or false)
	end
	-- VI:MP: the PvP commands of a player (the pvp resource): '/passive', '/pvp', '/team 2', '/pvp status'.
	function VimpPvpCommand(id, line) host.pvp_command(tonumber(id) or 0, tostring(line or '')) end
	-- VI:MP: every player on everyone's map, not only those in range (the playerblips resource's Config.Global).
	function VimpSetGlobalBlips(on) host.global_blips(on and true or false) end
	function MumbleIsPlayerMuted(id)
		local n = math.tointeger(tonumber(id) or 0)
		return n ~= nil and n > 0 and n <= 65535 and host.voice_is_muted(n)
	end
	local function chat_mute(id, m, actor)
		local n = (type(id) == 'number' or type(id) == 'string') and tonumber(id)
		id = n and math.tointeger(n)
		if not id or id < 1 or id > 65535 then return false, 'invalid player id' end
		if type(m) ~= 'boolean' then return false, 'muted must be a boolean' end
		if not host.chat_mute(id, m, actor) then return false, 'player is not connected' end
		return true
	end
	function SetPlayerChatMuted(id, m) return chat_mute(id, m, nil) end
	-- The bundled admin resource asks the server to report the result after it applies the request.
	function VimpModeratePlayerChat(actor, id, m)
		local n = (type(actor) == 'number' or type(actor) == 'string') and tonumber(actor)
		actor = n and math.tointeger(n)
		if not actor or actor < 0 or actor > 65535 then return false, 'invalid actor id' end
		return chat_mute(id, m, actor)
	end
	function VimpAllowTeleport(id, ms)
		local n = (type(id) == 'number' or type(id) == 'string') and tonumber(id)
		id = n and math.tointeger(n)
		if not id or id < 1 or id > 65535 then return false, 'invalid player id' end
		local duration = (type(ms) == 'number' or type(ms) == 'string') and tonumber(ms)
		duration = duration and math.tointeger(duration)
		if not duration or duration < 1 or duration > 60000 then return false, 'ms must be from 1 to 60000' end
		return host.allow_teleport(id, duration)
	end
end

-- ---- players, voice, keys, NUI (client) ----------------------------------------------------------
-- Player indices: ours is the game's own (GetPlayerIndex); another player's is 1000 + its server id
-- (the game has no index for them). Their peds are the ones VI:MP made.
if not IS_SERVER then
	local REMOTE = 1000
	local function nat(n) return host.native(n) end
	local function me() return host.my_server_id() end
	function PlayerId()
		local f = nat('GetPlayerIndex')
		return f and f() or 0
	end
	local function isMe(p) return p == -1 or p == PlayerId() end
	function GetPlayerServerId(p)
		if isMe(p) then return me() end
		if p >= REMOTE then return p - REMOTE end
		return 0
	end
	function GetPlayerFromServerId(id)
		if id == me() then return PlayerId() end
		if host.player_name(id) then return REMOTE + id end
		return -1
	end
	function GetActivePlayers()
		local r = { PlayerId() }
		for _, id in ipairs(host.players()) do r[#r + 1] = REMOTE + id end
		return r
	end
	function GetPlayerPed(p)
		if isMe(p) then return PlayerPedId() end
		if p >= REMOTE then return host.player_ped(p - REMOTE) or 0 end
		return 0
	end
	function GetPlayerLanguage() return host.launcher_language() or nil end
	function GetPlayerName(p)
		if isMe(p) then return host.player_name(me()) end
		if p >= REMOTE then return host.player_name(p - REMOTE) end
		return nil
	end
	function NetworkIsPlayerActive(p)
		-- A failed server-id lookup returns -1; do not interpret it as the legacy self alias.
		if type(p) ~= 'number' or math.tointeger(p) == nil or p < 0 then return false end
		return p == PlayerId() or (p >= REMOTE and p - REMOTE ~= me() and host.player_name(p - REMOTE) ~= nil)
	end
	NetworkIsPlayerConnected = NetworkIsPlayerActive
	function NetworkIsSessionStarted() return true end
	function NetworkIsInSpectatorMode() return false end
	function GetRenderingCam() return -1 end
	-- Holding INPUT_PUSH_TO_TALK (249) from a script talks (pma-voice's radio does it every frame).
	function SetControlNormal(_, control, value)
		if control == 249 and (value or 0) > 0 and host.voice_ptt then host.voice_ptt() end
	end
	function DisableControlAction(_, control, disable)
		if (control == 199 or control == 200) and disable ~= false and host.block_pause then host.block_pause() end
	end
	function ActivateFrontendMenu(menu)
		if not host.open_frontend then return end
		host.open_frontend(menu == GetHashKey('FE_MENU_VERSION_LANDING_KEYMAPPING_MENU') or menu == GetHashKey('FE_MENU_VERSION_LANDING_MENU'))
	end
	function IsPlayerDead(p)
		if isMe(p) then
			local f = nat('IsPlayerDead')
			return f and f(PlayerId()) or false
		end
		return false
	end

	-- Voice (docs/VOICE.md). Scripts drive it as they drive FiveM's Mumble: the channel we are in,
	-- the channels we listen to, the voice target we talk to (channels and players), the distance
	-- we are heard at, and per-speaker volume and effects. What they set is kept here and handed
	-- to vimp.asi's voice once a frame (host.voice), when it changed. Until a script sets a voice
	-- target, vimp.asi talks to everyone near (its own proximity chat).
	local voice = { proximity = 3.0, channel = 0, target = 0, targets = {}, listens = {}, overrides = {},
		submixes = {}, muted = false }
	__vimp_voice = voice
	local voiceDirty = false  -- only a resource that uses voice hands it over
	local function changed() voiceDirty = true end
	CreateThread(function()
		while true do
			if voiceDirty and host.voice then
				voiceDirty = false
				host.voice(voice)
			end
			Wait(0)
		end
	end)
	function MumbleIsConnected() return true end
	function MumbleIsActive() return host.voice_active() end
	function MumbleSetServerAddress() end
	function MumbleSetVoiceTarget(t) voice.target = t; changed() end
	function MumbleClearVoiceTarget(t) voice.targets[t] = nil; changed() end
	local function tgt(t)
		voice.targets[t] = voice.targets[t] or { channels = {}, players = {} }
		changed()
		return voice.targets[t]
	end
	function MumbleClearVoiceTargetChannels(t) tgt(t).channels = {} end
	function MumbleClearVoiceTargetPlayers(t) tgt(t).players = {} end
	function MumbleAddVoiceTargetChannel(t, ch) tgt(t).channels[ch] = true end
	function MumbleRemoveVoiceTargetChannel(t, ch) tgt(t).channels[ch] = nil end
	function MumbleAddVoiceTargetPlayerByServerId(t, id) tgt(t).players[id] = true end
	function MumbleRemoveVoiceTargetPlayerByServerId(t, id) tgt(t).players[id] = nil end
	MumbleAddVoiceTargetPlayer = function(t, p) MumbleAddVoiceTargetPlayerByServerId(t, GetPlayerServerId(p)) end
	MumbleRemoveVoiceTargetPlayer = function(t, p) MumbleRemoveVoiceTargetPlayerByServerId(t, GetPlayerServerId(p)) end
	function MumbleSetVoiceChannel(ch) voice.channel = ch; changed() end
	function MumbleClearVoiceChannel() MumbleSetVoiceChannel(0) end
	function MumbleGetVoiceChannelFromServerId(id)
		if id == me() then return voice.channel end
		return Player(id).state.assignedChannel or 0
	end
	function MumbleAddVoiceChannelListen(ch) voice.listens[ch] = true; changed() end
	function MumbleRemoveVoiceChannelListen(ch) voice.listens[ch] = nil; changed() end
	function MumbleSetTalkerProximity(d) voice.proximity = d; changed() end
	function MumbleGetTalkerProximity() return voice.proximity end
	NetworkSetTalkerProximity = MumbleSetTalkerProximity
	NetworkGetTalkerProximity = MumbleGetTalkerProximity
	function MumbleSetAudioInputDistance() end
	function MumbleSetAudioOutputDistance() end
	function MumbleSetAudioInputIntent() end
	-- Talking: our own voice going out, or a frame from that player in the last quarter second.
	function MumbleIsPlayerTalking(p)
		return host.voice_talking and host.voice_talking(GetPlayerServerId(p)) or false
	end
	NetworkIsPlayerTalking = MumbleIsPlayerTalking
	-- VI:MP extension: our own voice for a voice HUD (talking, mode, key, micLevel, heardBy, ackAgo, muted,
	-- serverMuted, monitor), or nil while voice does not run (no resource uses it, or the player turned it off).
	function GetVimpVoiceState() return host.voice_state and host.voice_state() or nil end

	-- VI:MP extension: a picture of the game's frame, without the resource pages on it (a phone's camera). `options`:
	-- `width` (most pixels wide, 1280 by default, never wider than the game) and `quality` (JPEG, 0 < quality <= 1, 0.92).
	-- `cb(data, err)`: data is "data:image/jpeg;base64,...", or nil and err says why (no access to the
	-- game's frame, HDR10, no frame in 5 s...). Returns the request's number, or 0 when rejected.
	local shots = {}
	function TakeVimpScreenshot(options, cb)
		if type(options) == 'function' then options, cb = nil, options end
		options = type(options) == 'table' and options or {}
		if not host.screenshot then
			if cb then spawn(cb, nil, nil, 'this VI:MP cannot take pictures') end
			return 0
		end
		local id = host.screenshot(tonumber(options.width) or 1280, tonumber(options.quality) or 0.92)
		if id == 0 then
			if cb then Citizen.CreateThread(function() cb(nil, 'too many pictures asked at once') end) end
			return 0
		end
		shots[id] = cb or false
		return id
	end
	function __vimp_shot(id, data, err)
		local cb = shots[id]
		shots[id] = nil
		if cb then spawn(cb, nil, data, err) end
	end

	-- GTA VI has no IS_PAUSE_MENU_ACTIVE: the client tells it from the game asking to pause (Escape's menu).
	function IsPauseMenuActive() return host.pause_menu and host.pause_menu() or false end
	-- VI:MP extension: the game sees its phone button (the arrow up) pressed for a moment, so the player takes out
	-- the game's own phone as if they had pressed it. It toggles, as the button does. False when it cannot.
	function PressVimpPhoneButton() return host.press_phone and host.press_phone() or false end
	function MumbleSetVolumeOverrideByServerId(id, v) voice.overrides[id] = v; changed() end
	MumbleSetVolumeOverride = function(p, v) MumbleSetVolumeOverrideByServerId(GetPlayerServerId(p), v) end
	-- Any effect a script puts on a speaker plays as a radio (band-limited) voice.
	function MumbleSetSubmixForServerId(id, submix)
		voice.submixes[id] = (submix and submix ~= -1) and submix or nil
		changed()
	end
	function MumbleSetActive(b) voice.muted = not b; changed() end
	function NetworkSetVoiceActive(b) voice.muted = not b; changed() end
	function NetworkSetVoiceChannel(ch) voice.channel = ch; changed() end
	function NetworkClearVoiceChannel() voice.channel = 0; changed() end

	-- FiveM's audio submixes (radio and phone effects): ids, no effect yet.
	local nextSubmix = 0
	function CreateAudioSubmix()
		nextSubmix = nextSubmix + 1
		return nextSubmix
	end
	function AddAudioSubmixOutput() end
	function SetAudioSubmixEffectRadioFx() end
	function SetAudioSubmixEffectParamInt() end
	function SetAudioSubmixEffectParamFloat() end
	function SetAudioSubmixOutputVolumes() end

	-- NUI: the resource's `ui_page` in a browser over the game (vimp.exe's WebView2, client/nui.cpp).
	-- SendNUIMessage encodes a table to JSON; SendNuiMessage takes a JSON string (or a table) directly.
	-- The page's fetch('https://<resource>/<name>', body) or fetch('https://cfx-nui-<resource>/<name>', { method='POST', body=... })
	-- calls RegisterNUICallback (or __cfx_nui:<name> registered via RegisterNuiCallbackType).
	local nuiCallbacks = {}
	local nuiCallbackTypes = {}
	local readyFallbackScheduled = {}
	local hasPage = host.nui_has_page and host.nui_has_page() or false
	local function maybeReadyFallback(name)
		local n = tostring(name):lower()
		if not hasPage and not readyFallbackScheduled[name] and (n:find('ready') or n:find('loaded')) then
			readyFallbackScheduled[name] = true
			SetTimeout(1000, function()
				local cb = nuiCallbacks[tostring(name)]
				if cb then
					cb({}, function() end)
				else
					local list = handlers['__cfx_nui:' .. tostring(name)]
					if list then
						for _, h in ipairs({ table.unpack(list) }) do
							spawn(function() h.fn({}, function() end) end, nil)
						end
					end
				end
			end)
		end
	end
	function SendNUIMessage(msg)
		if not host.nui_message then return end
		host.nui_message(json.encode(msg))
	end
	function SendNuiMessage(msg)
		if not host.nui_message then return end
		if type(msg) == 'string' then
			host.nui_message(msg)
		else
			host.nui_message(json.encode(msg))
		end
	end
	-- The server's loading screen (a resource with `loadscreen`, client/loadscreen.h), as in FiveM: a message to its
	-- page, and closing it (with `loadscreen_manual_shutdown 'yes'` only this closes it, or a time limit).
	function SendLoadingScreenMessage(msg)
		if not host.loadscreen_message then return false end
		host.loadscreen_message(type(msg) == 'string' and msg or json.encode(msg))
		return true
	end
	function ShutdownLoadingScreenNui()
		if host.loadscreen_close then host.loadscreen_close() end
	end
	-- Whether it still shows (VI:MP's own; FiveM's GetIsLoadingScreenActive is the game's).
	function VimpIsLoadingScreenShown()
		return host.loadscreen_up and host.loadscreen_up() or false
	end
	function RegisterNUICallback(name, cb)
		local k = tostring(name)
		nuiCallbacks[k] = cb
		nuiCallbackTypes[k] = true
		-- With no page, a callback whose name says "ready" or "loaded" is called once, a second after it is set
		-- (pma-voice waits for 'uiReady' from a page it would have had).
		maybeReadyFallback(k)
	end
	RegisterNuiCallback = RegisterNUICallback
	function RegisterNuiCallbackType(name)
		local k = tostring(name)
		if not nuiCallbackTypes[k] then
			nuiCallbackTypes[k] = true
			if not nuiCallbacks[k] then maybeReadyFallback(k) end
		end
	end
	function __vimp_nui_call(name, body, id)
		local cb = nuiCallbacks[name]
		local eventList = (not cb and nuiCallbackTypes[name]) and handlers['__cfx_nui:' .. name] or nil
		local answered = false
		local function answer(r)
			if answered then return end
			answered = true
			if r == nil then r = {} end
			host.nui_reply(id, json.encode(r))
		end
		if not cb and (not eventList or #eventList == 0) then return answer({}) end
		local data = {}
		if body and body ~= '' then
			local ok, v = pcall(json.decode, body)
			data = ok and v or body
		end
		local function invoke(fn)
			spawn_for(fn, function()
				local ok, err = xpcall(function() fn(data, answer) end, function(e)
					if debug and debug.traceback then return debug.traceback(tostring(e), 2) end
					return tostring(e)
				end)
				if not ok then
					if host.error then host.error(err) end
					answer({})
				end
			end, nil)
		end
		if cb then
			invoke(cb)
		else
			for _, h in ipairs({ table.unpack(eventList) }) do
				invoke(h.fn)
			end
		end
	end
	local nuiFocus, nuiCursor, nuiKeep = false, false, false
	function SetNuiFocus(focus, cursor)
		nuiFocus, nuiCursor = focus and true or false, cursor and true or false
		if host.nui_focus then host.nui_focus(nuiFocus, nuiCursor) end
	end
	function SetNuiFocusKeepInput(keep)
		nuiKeep = keep and true or false
		if host.nui_keep_input then host.nui_keep_input(nuiKeep) end
	end
	function IsNuiFocused()
		if host.nui_is_focused then return host.nui_is_focused() end
		return nuiFocus or nuiCursor
	end
	function IsNuiFocusKeepingInput()
		if host.nui_is_keeping_input then return host.nui_is_keeping_input() end
		return nuiKeep
	end
	function GetNuiCursorPosition()
		if host.nui_cursor_pos then return host.nui_cursor_pos() end
		return 0, 0
	end
	function SetCursorLocation(x, y)
		if host.nui_set_cursor then return host.nui_set_cursor(tonumber(x) or 0.0, tonumber(y) or 0.0) end
		return false
	end

	-- Entities FiveM makes in one call; GTA VI makes them over a few frames, so these wait (call them from a thread).
	-- The model is the game's 64-bit key (GET_ENTITY_MODEL of a car shows one), not a GTA V name hash.
	function CreateVehicle(model, x, y, z, heading, plate)
		requireWaitThread() -- fail before allocating a ticket the caller cannot consume
		if type(x) == 'table' or type(x) == 'vector3' then x, y, z, heading, plate = x.x, x.y, x.z, y, z end
		-- FiveM's isNetwork boolean in the same position is still ignored.
		if type(plate) == 'boolean' then plate = nil end
		local ticket = host.spawn_vehicle(tonumber(model) or 0, x + 0.0, y + 0.0, z + 0.0, (heading or 0.0) + 0.0, plate)
		if not ticket then return 0 end
		-- While the plate is loading, keep the ticket so a resource stop can reclaim the car.
		local consume = plate == nil
		local vehicle = host.spawn_result(ticket, consume)
		while vehicle == nil do
			Wait(0)
			vehicle = host.spawn_result(ticket, consume)
		end
		-- The visual can arrive after the vehicle. Return the handle even if this model has no plate.
		if vehicle and plate then
			for i = 1, 60 do
				local ok, pending = host.set_vehicle_plate(vehicle, plate)
				if ok or not pending then break end
				Wait(50)
			end
			vehicle = host.spawn_result(ticket)
		end
		return vehicle or 0
	end
	function GetVehicleNumberPlateText(vehicle)
		return host.vehicle_plate(vehicle)
	end
	function SetVehicleNumberPlateText(vehicle, text)
		local ok = host.set_vehicle_plate(vehicle, text)
		return ok
	end
	-- The number on a police car, on this game only.
	function GetVehicleSignText(vehicle) return host.vehicle_sign(tonumber(vehicle) or 0) end
	function SetVehicleSignText(vehicle, text)
		return host.vehicle_sign(tonumber(vehicle) or 0, type(text) == 'number' and tostring(text) or text or '')
	end
	-- A prop, frozen where it is asked unless `dynamic` (FiveM's 7th argument of CreateObject is doorFlag and is
	-- ignored). The model is the game's 64-bit key, or the model's name ('prop_bench_01a'), turned into its key here.
	-- Waits as CreateVehicle does; 0 if the game would not make it. With isNetwork
	-- true the other players see it too, where it is and as it moves, until it is deleted or this player leaves (not
	-- while it is attached to something); otherwise it is in this game only.
	function GetModelKey(name) return host.model_key(tostring(name)) end
	local function propKey(model)
		if type(model) == 'string' and not model:match('^%-?%d+$') and not model:match('^0[xX]%x+$') then
			return host.model_key(model)
		end
		if type(model) == 'string' and model:match('^%d+$') then
			-- A key as map tools write it: unsigned decimal, past what a Lua integer literal holds. Wraps to the same 64 bits.
			local n = 0
			for d in model:gmatch('%d') do n = n * 10 + math.tointeger(d) end
			return n
		end
		return math.tointeger(tonumber(model)) or 0
	end
	function CreateObjectNoOffset(model, x, y, z, isNetwork, netMissionEntity, dynamic)
		if type(x) == 'table' or type(x) == 'vector3' then
			x, y, z, isNetwork, netMissionEntity, dynamic = x.x, x.y, x.z, y, z, isNetwork
		end
		if not host.spawn_object then return 0 end
		local ticket = host.spawn_object(propKey(model), x + 0.0, y + 0.0, z + 0.0, dynamic and true or false,
			isNetwork == true or (tonumber(isNetwork) or 0) ~= 0)
		if not ticket then return 0 end
		while true do
			local r = host.object_result(ticket)
			if r ~= nil then return r or 0 end
			Wait(0)
		end
	end
	CreateObject = CreateObjectNoOffset
	-- A person who stands where they are made until given a task (a shop's clerk), on this client only: isNetwork and
	-- scriptHost are ignored, and so is pedType (the model decides). The model is a 64-bit key or a name, as a prop's.
	-- Heading in radians, as GetEntityHeading gives it. Waits as CreateVehicle does; 0 if the game would not make it or
	-- the resource has 32 already. The ped is this resource's: deleted when it stops or the player leaves the server.
	function CreatePed(pedType, model, x, y, z, heading, isNetwork, scriptHost)
		if type(x) == 'table' or type(x) == 'vector3' then x, y, z, heading = x.x, x.y, x.z, y end
		if not host.spawn_ped then return 0 end
		Wait(0) -- outside a thread this is the error, before a ped is asked for that nobody would get
		local ticket = host.spawn_ped(propKey(model), x + 0.0, y + 0.0, z + 0.0, (heading or 0.0) + 0.0)
		if not ticket then return 0 end
		while true do
			local r = host.spawn_result(ticket)
			if r ~= nil then return r or 0 end
			Wait(0)
		end
	end
	-- An animation on a ped CreatePed made (no other), on its whole body, once RequestAnimDict has loaded the dictionary.
	-- duration in ms; -1: until ClearPedTasks or StopAnimTask, a clip that does not loop then holding its last frame.
	-- Blends, flag, rate and locks are not used. True, or false and why.
	if host.play_ped_anim then
		function TaskPlayAnim(ped, dict, name, blendIn, blendOut, duration)
			return host.play_ped_anim(ped, dict, name, math.floor(tonumber(duration) or -1))
		end
	end
	-- FiveM gives the entity as a second result; the game writes it through a pointer, which a script may still pass
	-- itself (Citizen.PointerValueEntity()).
	local freeAimingAt
	function GetEntityPlayerIsFreeAimingAt(player, out)
		freeAimingAt = freeAimingAt or nat('GetEntityPlayerIsFreeAimingAt')
		if not freeAimingAt then return false, 0 end
		return freeAimingAt(player, type(out) == 'userdata' and out or Citizen.PointerValueEntity())
	end
	-- GTA VI keeps weapons as inventory items: `weapon` is the item's hash (joaat of its WEAPONSPEC_* name, or
	-- that name), not a GTA V weapon hash. Only the player's own ped can be given one; the others see it once
	-- it is in the hand, as any weapon. Returns true, or false and why ("unknown weapon", "refused", "not allowed").
	function GiveWeaponToPed(ped, weapon, ammo)
		return host.give_weapon(ped, weapon, math.floor(tonumber(ammo) or 120))
	end
	-- World markers: the game's own marker drawn in the world (VI:MP extension, 64 at most, shared with the game's
	-- races). CreateWorldMarker(type, x, y, z, rotx, roty, rotz, scalex, scaley, scalez, colour, alpha) returns a
	-- handle, or false and a reason ("unsupported", "not ready", "bad argument", "too many", "refused"). `type` is a
	-- marker type hash or name (0x0C5B4035 is the race chevron), `colour` the name of a game colour ("COLOR_RED")
	-- or its hash, rotations in degrees, `alpha` 0..255 (default 255). A marker cannot be moved: delete it and make
	-- a new one. DeleteWorldMarker(handle) removes one; a resource's markers go when it stops.
	if host.create_world_marker then
		function CreateWorldMarker(...) return host.create_world_marker(...) end
		function DeleteWorldMarker(handle) return host.delete_world_marker(handle) end
	end
	-- The player's own body becomes `model` (a 64-bit key: "0x" + 16 hex digits, or an integer). GTA VI's own
	-- SET_PLAYER_MODEL does nothing in free roam, so the client makes a ped of the model and moves the player
	-- into it; that takes a few frames. True once asked (false: one is still being made). `player` is always
	-- the local player. GetPlayerModelChangeState(): 0 none asked yet, 1 being made, 2 done, -1 the last failed.
	function SetPlayerModel(player, model)
		return host.set_player_model(model)
	end
	function GetPlayerModelChangeState() return host.player_model_state() end
	-- What the player wears. GTA VI dresses a ped from items of its item database (clothes, hair, beards...), not
	-- from GTA V's numbered components. SetPlayerOutfit puts a whole list on the player's own ped: item hashes, as
	-- numbers or "0x..." text, at most 64; what is not in the list comes off. variants (optional): the style of each item,
	-- at the same place, as GetPlayerOutfit gives it; without it every item goes on in its plain style. Returns true, or false and why
	-- ("refused", "not available": a client older than this, or a game build it has no dressing path for). The others
	-- see the change within a second or two, as any change of clothes. GetPlayerOutfit gives what the ped wears now,
	-- as the client last read it (once a second): { { hash = , variant = , category = }, ... }.
	if host.set_outfit_piece then
		function SetPlayerOutfitPiece(hash, variant, remove)
			if remove == nil then remove = false end
			return host.set_outfit_piece(hash, variant, remove)
		end
	end
	function SetPlayerOutfitItem(hash, variant)
		if not host.replace_outfit_item then return false, 'not available' end
		return host.replace_outfit_item(hash, variant)
	end
	function SetPlayerOutfit(items, variants)
		if not host.set_player_outfit then return false, 'not available' end
		if type(items) ~= 'table' then return false, 'refused' end
		return host.set_player_outfit(items, type(variants) == 'table' and variants or nil)
	end
	-- A failed live read returns nil and a reason. An empty table is a successful empty read.
	function GetPlayerOutfitNow()
		if not host.get_player_outfit_now then return nil, 'unavailable' end
		return host.get_player_outfit_now()
	end
	function GetPlayerOutfitComponents()
		if not host.get_player_outfit_components then return nil, 'unavailable' end
		return host.get_player_outfit_components()
	end
	function GetPlayerOutfit()
		return host.get_player_outfit and host.get_player_outfit() or {}
	end
	function GetPlayerOutfitRefs()
		if not host.get_player_outfit_refs then return nil, 'not available' end
		return host.get_player_outfit_refs()
	end
	-- Not defined in a client older than this.
	if host.set_player_outfit_refs then
		function SetPlayerOutfitRefs(snapshot) return host.set_player_outfit_refs(snapshot) end
		function GetPlayerOutfitRefsState() return host.player_outfit_refs_state() end
	end
	-- The body of any ped here, ours or another player's copy, only on this client. SetPedBodyShape holds offsets on the
	-- ped's own values of its body controls, { ['334633c1'] = 0.4, ... } (a control's id as hex text, a number or a name such as neck_fat), and
	-- replaces what was held on the ped; {} gives it its own body back. SetPedBodyScale: 1.0 = its own size. Both return
	-- true, or false and why. Held until the ped is gone or the resource stops: a new ped needs them again.
	-- GetPedBodyShape: the offsets on the ped now, or nil. GetPedBodyControls: { { id = , value = }, ... }, the controls
	-- the ped has with its own values, or nil and why. Not defined in a client older than this.
	if host.scan_player_bones then
		function GetPlayerBoneRig(tags) return host.scan_player_bones(tags or {}) end
		function PreviewPlayerBones(token, edits) return host.preview_player_bones(token, edits) end
		function ClearPlayerBonePreview() host.clear_player_bones() end
	end
	if host.set_ped_body_shape then
		function SetPedBodyShape(ped, controls) return host.set_ped_body_shape(ped, controls) end
		function GetPedBodyShape(ped) return host.get_ped_body_shape(ped) end
		function GetPedBodyControls(ped) return host.get_ped_body_controls(ped) end
		function SetPedBodyScale(ped, scale) return host.set_ped_body_scale(ped, scale) end
		function ResetPedBody(ped) return host.reset_ped_body(ped) end
	end
	function DeleteEntity(e) host.delete_entity(e) end
	DeleteVehicle = DeleteEntity
	DeletePed = DeleteEntity
	DeleteObject = DeleteEntity
	-- FiveM gives the ground's height as a second result.
	function GetGroundZFor_3dCoord(x, y, z)
		if type(x) == 'table' or type(x) == 'vector3' then x, y, z = x.x, x.y, x.z end
		local g = host.ground_z(x + 0.0, y + 0.0, (z or 1000.0) + 0.0)
		return g ~= nil, g or 0.0
	end
	GetGroundZFor3dCoord = GetGroundZFor_3dCoord
	-- A model is a 64-bit key in GTA VI, not the joaat of its name.
	function GetEntityModel(e) return host.entity_model(e) end
	-- The joaat of the model's name (the game keeps it beside the 64-bit key), or nil: matches name lists such as
	-- GetHashKey('dinghy'). Read-only.
	function GetEntityModelNameHash(e) return host.entity_model_name_hash(e) end
	-- The vehicle models loaded now, each once: { { key = <64-bit key>, nameHash = <joaat>, count = n }, ... }.
	function GetLoadedVehicleModels() return host.loaded_vehicle_models() end
	-- Petrol is local game state, not a VI:MP network field. Both native outputs must be
	-- written: a missing powertrain must not look like a successfully read empty tank.
	local function fuelState(vehicle)
		if type(vehicle) ~= 'number' or not math.tointeger(vehicle) or vehicle <= 0
			or vehicle > 0x7fffffff or not DoesEntityExist(vehicle) or not IsEntityAVehicle(vehicle) then return nil end
		local cap, level = GetVehiclePetrolCapacityAndLevel(vehicle,
			Citizen.PointerValueFloatInitialized(-1), Citizen.PointerValueFloatInitialized(-1))
		if not (cap and cap > 0 and cap < math.huge and level and level >= 0 and level <= cap) then return nil end
		return { capacity = cap, level = level, fraction = level / cap }
	end
	function GetVehicleFuelState(vehicle) return fuelState(vehicle) end
	function GetVehicleFuelLevel(vehicle)
		local fuel = fuelState(vehicle)
		return fuel and fuel.level
	end
	local function setFuel(vehicle, amount, inLitres)
		if type(amount) ~= 'number' or not (amount >= 0 and amount < math.huge) then return false end
		local fuel = fuelState(vehicle)
		if not fuel or not host.net_owner then return false end
		local owner = host.net_owner(vehicle)
		-- A purely local vehicle has no owner entry. Zero is an explicitly unowned network vehicle.
		if owner ~= nil and (owner <= 0 or owner ~= me()) then return false end
		local fraction = inLitres and amount / fuel.capacity or amount
		if fraction > 1 then return false end
		SetPetrolLevelFraction(vehicle, fraction)
		local after = fuelState(vehicle)
		return after ~= nil and math.abs(after.fraction - fraction) <= 0.00001
	end
	function SetVehicleFuelLevel(vehicle, litres) return setFuel(vehicle, litres, true) end
	function SetVehicleFuelFraction(vehicle, fraction) return setFuel(vehicle, fraction, false) end
	function GetVehiclePedIsIn(ped, last)
		if last then
			local f = nat('GetPlayersLastVehicle')
			return f and f() or 0
		end
		if not IsPedInAnyVehicle(ped, false, false, false) then return 0 end
		return GetVehiclePedIsUsing(ped, false)
	end

	-- Keys: RegisterKeyMapping('+cmd', desc, 'keyboard', 'LMENU') runs +cmd on press and -cmd on release.
	function RegisterKeyMapping(cmd, desc, mapper, key) host.key_mapping(cmd, tostring(mapper or 'keyboard'), tostring(key or '')) end
	-- VI:MP: the game reads no keyboard while true (a page that takes only the mouse, so the game window stays in
	-- front: an inventory, a phone, a chat whose keys come through RegisterRawKeymap). Keys bound by scripts still work.
	function SetGameKeyboardBlocked(on) host.block_keys(on and true or false) end
	-- VI:MP: the pad's buttons (XINPUT_GAMEPAD_* bits, A = 0x1000), or nil (no pad, game not in front).
	-- Works while a page holds the keyboard, when the game's own pad controls are blocked.
	function GetGamepadButtons() return host.pad_buttons() end
	-- VI:MP: the game reads no mouse while true (the camera does not turn, clicks do not reach it), for a page that
	-- keeps the game's input (SetNuiFocusKeepInput) or a resource that drags or aims with the mouse itself. A page
	-- that holds the cursor without SetNuiFocusKeepInput gets this without asking.
	function SetGameMouseBlocked(on) host.block_mouse(on and true or false) end
	local rawKeys = {}
	function RegisterRawKeymap(name, onDown, onUp, vk)
		rawKeys[name] = { down = onDown, up = onUp }
		host.raw_keymap(name, tonumber(vk) or 0)
	end
	function __vimp_rawkey(name, down)
		local k = rawKeys[name]
		local f = k and (down and k.down or k.up)
		if f then spawn(f, nil) end
	end

	-- Key-value storage per resource, kept on disk.
	function SetResourceKvp(k, v) host.kvp_set(k, tostring(v)) end
	SetResourceKvpNoSync = SetResourceKvp
	function SetResourceKvpInt(k, v) host.kvp_set(k, tostring(math.floor(tonumber(v) or 0))) end
	function SetResourceKvpFloat(k, v) host.kvp_set(k, tostring(tonumber(v) or 0.0)) end
	function GetResourceKvpString(k) return host.kvp_get(k) end
	function GetResourceKvpInt(k) return math.floor(tonumber(host.kvp_get(k)) or 0) end
	function GetResourceKvpFloat(k) return tonumber(host.kvp_get(k)) or 0.0 end
	function DeleteResourceKvp(k) host.kvp_set(k, nil) end

	-- FiveM says the voice server is reached; VI:MP's is always "reached".
	-- Each resource hears it once, from its own state (not TriggerEvent: that would reach the others again).
	SetTimeout(500, function() __vimp_dispatch('mumbleConnected', msgpack.pack_args('vimp', false), nil, false, RES) end)

	-- Everything else by its FiveM name: the game's natives (natives_fivem.inc), looked up once.
	local missing = {}
	setmetatable(_G, {
		__index = function(_, k)
			if type(k) ~= 'string' or missing[k] or not k:match('^%u') then return nil end
			local f = host.native(k)
			if f then
				rawset(_G, k, f)
			else
				missing[k] = true
			end
			return f
		end,
	})
end

-- ---- loading scripts -------------------------------------------------------------------------------
-- FiveM's Lua takes `name` as the hash of "name" (a number at compile time); plain Lua does not.
-- The host loads every script through here: backtick literals outside strings and comments become
-- their hash, then the chunk is compiled as text.
local function backticks(src)
	if not src:find('`', 1, true) then return src end
	local out, i, n = {}, 1, #src
	local function long_level(at)
		local j = at + 1
		while src:sub(j, j) == '=' do j = j + 1 end
		if src:sub(j, j) == '[' then return j - at - 1, j + 1 end
		return nil
	end
	local function skip_long(from, level)
		local close = ']' .. string.rep('=', level) .. ']'
		local e = src:find(close, from, true)
		return e and e + #close or n + 1
	end
	local start = 1
	while i <= n do
		local c = src:sub(i, i)
		if c == '-' and src:sub(i + 1, i + 1) == '-' then
			local level, after = nil, nil
			if src:sub(i + 2, i + 2) == '[' then level, after = long_level(i + 2) end
			if level then
				i = skip_long(after, level)
			else
				local e = src:find('\n', i, true)
				i = e and e + 1 or n + 1
			end
		elseif c == '"' or c == "'" then
			i = i + 1
			while i <= n do
				local d = src:sub(i, i)
				if d == '\\' then
					i = i + 2
				elseif d == c or d == '\n' then
					i = i + 1
					break
				else
					i = i + 1
				end
			end
		elseif c == '[' then
			local level, after = long_level(i)
			if level then i = skip_long(after, level) else i = i + 1 end
		elseif c == '`' then
			local e = src:find('`', i + 1, true)
			if not e then break end
			out[#out + 1] = src:sub(start, i - 1)
			out[#out + 1] = tostring(host.joaat(src:sub(i + 1, e - 1)))
			i = e + 1
			start = i
		else
			i = i + 1
		end
	end
	out[#out + 1] = src:sub(start)
	return table.concat(out)
end
local loadText = load
function __vimp_load(src, name)
	return loadText(backticks(src), name, 't')
end

-- ---- the rest -------------------------------------------------------------------------------------
function GetCurrentResourceName() return RES end
function IsDuplicityVersion() return IS_SERVER end
function GetGameName() return host.get_convar('gamename') or 'fivem' end
function GetGameTimer() return host.now() end
-- VI:MP extension: the server's clock in ms, the same on the server and in every game connected to it (the clock the
-- poses are stamped with). On the server it is exact; in a game it is the estimate from the pings (see
-- docs/CLIENT-API.md), nil until the first answer. Not GetGameTimer: that one is each side's own uptime.
function GetVimpServerTime() return host.server_time and host.server_time() or nil end
function LoadResourceFile(res, path) return host.load_file(res, path) end

-- ---- what a resource keeps on the server (vimp.db beside server.cfg; server/src/db.rs) --------------------------
if IS_SERVER then
	-- FiveM's server KVP: this resource's keys, kept in the database (before 0.2.9-beta.2 only the game had KVP).
	function SetResourceKvp(k, v) host.kvp_set(tostring(k), tostring(v)) end
	function SetResourceKvpInt(k, v) host.kvp_set(tostring(k), tostring(math.floor(tonumber(v) or 0))) end
	function SetResourceKvpFloat(k, v) host.kvp_set(tostring(k), tostring((tonumber(v) or 0) + 0.0)) end
	SetResourceKvpNoSync, SetResourceKvpIntNoSync, SetResourceKvpFloatNoSync = SetResourceKvp, SetResourceKvpInt, SetResourceKvpFloat
	function GetResourceKvpString(k) return host.kvp_get(tostring(k)) end
	function GetResourceKvpInt(k) return math.floor(tonumber(host.kvp_get(tostring(k))) or 0) end
	function GetResourceKvpFloat(k) return (tonumber(host.kvp_get(tostring(k))) or 0) + 0.0 end
	function DeleteResourceKvp(k) host.kvp_set(tostring(k), nil) end
	DeleteResourceKvpNoSync = DeleteResourceKvp
	function FlushResourceKvp() end  -- every write is kept as it is made
	local finds, nextFind = {}, 0
	function StartFindKvp(prefix)
		nextFind = nextFind + 1
		finds[nextFind] = { keys = host.kvp_keys(tostring(prefix or '')), at = 0 }
		return nextFind
	end
	function FindKvp(handle)
		local f = finds[handle]
		if not f then return nil end
		f.at = f.at + 1
		return f.keys[f.at]
	end
	function EndFindKvp(handle) finds[handle] = nil end

	-- FiveM's SaveResourceFile: a file inside a started resource's folder ("data/x.json"; no "..").
	function SaveResourceFile(res, path, data, len)
		data = tostring(data or '')
		len = tonumber(len)
		if len and len >= 0 and len < #data then data = data:sub(1, len) end
		return host.save_file(tostring(res), tostring(path), data)
	end

	-- VI:MP's own SQL (SQLite; MySQL's common forms are understood). The `oxmysql` resource that comes with the
	-- server builds FiveM's MySQL.* on these.
	-- VimpDbQuery(sql, params): rows (a list of tables) for a SELECT, else { affectedRows, insertId }; an error
	-- raises. A SELECT also gives its column names in order, second. params: a list for `?`, or names for `@name` / `:name` (with the sign or without).
	function VimpDbQuery(sql, params)
		local ok, r = host.db_query(tostring(sql), params)
		if not ok then error(('SQL: %s'):format(r), 2) end
		local cols = r.__cols
		r.__rows, r.__cols = nil, nil
		return r, cols
	end
	-- VimpDbTransaction({ { sql, params }, ... }) or ({ sql, ... }, sharedParams): all of them or none.
	-- true, or false and why.
	function VimpDbTransaction(queries, shared)
		local list = {}
		for i, q in ipairs(queries or {}) do
			if type(q) == 'string' then
				list[i] = { q, shared }
			else
				list[i] = { q.query or q[1], q.values or q.parameters or q[2] or shared }
			end
		end
		local ok, why = host.db_transaction(list)
		return ok, why
	end

	local httpDispatch = {}
	function __vimp_http(token, status, body, headers, errorData)
		local cb = httpDispatch[token]
		if not cb then return end
		httpDispatch[token] = nil
		spawn(cb, nil, status, body, headers, errorData)
	end
	function PerformHttpRequest(url, cb, method, data, headers, options)
		local followLocation = true
		if type(options) == 'table' and options.followLocation ~= nil then followLocation = options.followLocation and true or false end
		local id = host.http_request(tostring(url), tostring(method or 'GET'), tostring(data or ''), type(headers) == 'table' and headers or nil, followLocation)
		if id ~= -1 then
			httpDispatch[id] = cb
		elseif cb then
			cb(0, nil, {}, 'Failure handling HTTP request')
		end
	end
	function PerformHttpRequestAwait(url, method, data, headers, options)
		local p = promise.new()
		PerformHttpRequest(url, function(...) p:resolve(table.pack(...)) end, method, data, headers, options)
		local r = Citizen.Await(p)
		return table.unpack(r, 1, r.n)
	end
end
function GetResourceState(res) return host.resource_state(res) end
function GetResourcePath(res) return host.resource_path(res) end
function GetNumResources() return #host.resources() end
function GetResourceByFindIndex(i) return host.resources()[i + 1] end
function GetHashKey(s) return host.joaat(tostring(s)) end
joaat = GetHashKey

print = function(...)
	local p = table.pack(...)
	for i = 1, p.n do p[i] = tostring(p[i]) end
	host.print(table.concat(p, ' ', 1, p.n))
end
