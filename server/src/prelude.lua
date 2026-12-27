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
local callbackWake, expireCallbacks
function __vimp_tick()
	local now = host.now()
	local due, keep = {}, {}
	for _, t in ipairs(threads) do
		if t.wake <= now then due[#due + 1] = t else keep[#keep + 1] = t end
	end
	threads = keep
	-- Resolve expired promises before resuming waiters. Threads created by a completion wait for the next tick.
	if callbackWake and now >= callbackWake then expireCallbacks(now) end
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
local refIds = setmetatable({}, { __mode = 'k' })
function __vimp_reffunc(fn)
	nextRef = nextRef + 1
	refs[nextRef] = fn
	local ids = refIds[fn]
	if not ids then
		ids = {}
		refIds[fn] = ids
	end
	ids[#ids + 1] = nextRef
	return RES .. ':' .. nextRef
end
local function unref(fn)
	local ids = refIds[fn]
	if not ids then return end
	for _, id in ipairs(ids) do refs[id] = nil end
	refIds[fn] = nil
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
local DAMAGE_EVENT = 'weaponDamageEvent'
local GAME_EVENT = 'gameEventTriggered'

function AddEventHandler(name, fn)
	nextKey = nextKey + 1
	handlers[name] = handlers[name] or {}
	handlers[name][#handlers[name] + 1] = { key = nextKey, fn = fn }
	if IS_SERVER and name == FALLBACK_EVENT then host.command_fallback_registered(true) end
	if IS_SERVER and name == DAMAGE_EVENT then host.damage_event_registered(true) end
	if not IS_SERVER and name == GAME_EVENT and host.game_event_registered then host.game_event_registered(true) end
	return { key = nextKey, name = name }
end
function RemoveEventHandler(h)
	local list = h and handlers[h.name]
	if not list then return end
	for i, e in ipairs(list) do
		if e.key == h.key then
			table.remove(list, i)
			if IS_SERVER and h.name == FALLBACK_EVENT and #list == 0 then host.command_fallback_registered(false) end
			if IS_SERVER and h.name == DAMAGE_EVENT and #list == 0 then host.damage_event_registered(false) end
			if not IS_SERVER and h.name == GAME_EVENT and #list == 0 and host.game_event_registered then host.game_event_registered(false) end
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
	-- The text of an Adaptive Card's TextBlocks, in order: what a game older than VI:MP's cards shows.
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

	-- Connecting player -> the card it was last shown and what runs with its answer.
	local cards = {}

	-- The host calls this with a player's answer. It comes from the player's game: anything can be in it.
	function __vimp_card_answer(id, card, raw)
		local shown = cards[id]
		if not shown or shown.card ~= card or shown.cb == nil then return end
		local ok, data = pcall(json.decode, raw)
		if not ok or type(data) ~= 'table' then return end
		spawn_for(shown.cb, function() shown.cb(data, raw) end, id)
	end

	function __vimp_connecting(playerName, id)
		local list = handlers['playerConnecting']
		if not list or #list == 0 then return end
		local function say(op, text) host.deferral(id, op, text == nil and '' or tostring(text)) end
		local function setKickReason(reason) say('reason', reason) end
		local deferrals = {
			defer = function() say('defer') end,
			update = function(message) say('update', message) end,
			presentCard = function(card, cb)
				if type(card) == 'string' then
					local ok, v = pcall(json.decode, card)
					card = ok and v or nil
				end
				-- Adaptive Cards define this text for hosts that can't render the card's version: a game that draws
				-- no cards shows it on the connection screen.
				local fallback = type(card) == 'table' and card.fallbackText or nil
				if type(fallback) ~= 'string' or not fallback:find('%S') then
					fallback = table.concat(cardText(card, {}, 0), ' ')
				end
				local sent = type(card) == 'table' and json.encode(card) or ''
				cards[id] = { card = host.present_card(id, fallback, sent), cb = cb }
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

-- ---- network callbacks --------------------------------------------------------------------------
-- A pair of ordinary events per resource. The sender never chooses where a reply goes.
do
	local request, reply = '__vimp_cb:req:' .. RES, '__vimp_cb:res:' .. RES
	local methods, pending, running, cooldowns
	local count = 0

	local function send(peer, event, ...)
		if IS_SERVER then TriggerClientEvent(event, peer, ...)
		else TriggerServerEvent(event, ...) end
	end

	local function finish(id, ...)
		local call = pending[id]
		if not call then return end
		pending[id] = nil
		count = count - 1
		spawn(call.fn, nil, ...)
	end

	-- A shorter deadline may arrive after a longer one. Keep one wake-up time per resource.
	local function wakeAt(deadline)
		if not callbackWake or deadline < callbackWake then callbackWake = deadline end
	end

	expireCallbacks = function(now)
		callbackWake = nil
		local due = {}
		for id, call in pairs(pending) do
			if call.deadline <= now then due[#due + 1] = id
			else wakeAt(call.deadline) end
		end
		for peer, names in pairs(cooldowns) do
			for name, untilTime in pairs(names) do
				if untilTime <= now then names[name] = nil
				else wakeAt(untilTime) end
			end
			if not next(names) then cooldowns[peer] = nil end
		end
		-- A completion can issue another request, including one with an earlier deadline.
		for _, id in ipairs(due) do finish(id, nil, 'timeout') end
	end

	local function dropped()
		local peer = source
		-- A resource may also have made playerDropped a network event.
		if not peer or host.dropping_player() ~= peer then return end
		running[peer] = nil
		cooldowns[peer] = nil
		local lost = {}
		for id, call in pairs(pending) do
			if call.peer == peer then lost[#lost + 1] = id end
		end
		for _, id in ipairs(lost) do finish(id, nil, 'disconnected') end
	end

	local function receive(id, ok, ...)
		if math.type(id) ~= 'integer' then return end
		local call = pending[id]
		if not call or call.peer ~= source then return end
		if host.now() >= call.deadline then return finish(id, nil, 'timeout') end
		if ok == true then return finish(id, ...) end
		local why = ...
		if ok == false and (why == 'not_found' or why == 'handler_error' or why == 'busy') then
			finish(id, nil, why)
		end
	end

	local function valid(name)
		return type(name) == 'string' and #name > 0 and #name <= 128
	end

	local function serve(id, name, ...)
		local peer = source
		if not peer or math.type(id) ~= 'integer' or id <= 0 or not valid(name) then return end
		local active = running[peer] or { count = 0 }
		if active[id] then return end
		local fn = methods[name]
		if not fn then return send(peer, reply, id, false, 'not_found') end
		if active.count >= 64 then return send(peer, reply, id, false, 'busy') end
		running[peer], active[id], active.count = active, true, active.count + 1
		local result
		if IS_SERVER then result = table.pack(pcall(fn, peer, ...))
		else result = table.pack(pcall(fn, ...)) end
		-- The handler may have yielded while the original player left and the ID was reused.
		if running[peer] ~= active then return end
		active[id], active.count = nil, active.count - 1
		if active.count == 0 then running[peer] = nil end
		if result[1] then
			local ok, err = pcall(send, peer, reply, id, true, table.unpack(result, 2, result.n))
			if ok then return end
			result[2] = err
		end
		send(peer, reply, id, false, 'handler_error')
		host.error(('callback %s: %s'):format(name, tostring(result[2])))
	end

	local function init()
		if methods then return end
		methods, pending, running, cooldowns = {}, {}, {}, {}
		RegisterNetEvent(request, serve)
		RegisterNetEvent(reply, receive)
		if IS_SERVER then AddEventHandler('playerDropped', dropped) end
	end

	local function register(name, fn)
		assert(valid(name) and type(fn) == 'function', 'expected a callback name (1-128 bytes) and a function')
		init()
		assert(not methods[name], 'callback already registered: ' .. name)
		methods[name] = fn
	end

	local function duration(ms, minimum)
		return math.type(ms) == 'integer' and ms >= minimum and ms <= 2147483647
	end

	-- Options occupy the name slot so ordinary table arguments are never interpreted as settings.
	local function options(name)
		local timeout, cooldown
		if type(name) == 'table' then
			for key in pairs(name) do
				if key ~= 'name' and key ~= 'timeout' and key ~= 'cooldown' then
					error('unknown callback option: ' .. tostring(key), 3)
				end
			end
			name, timeout, cooldown = name.name, name.timeout, name.cooldown
			assert(timeout == nil or duration(timeout, 1), 'expected timeout in ms (1-2147483647)')
			assert(cooldown == nil or duration(cooldown, 0), 'expected cooldown in ms (0-2147483647)')
		end
		if not timeout then
			local configured = math.tointeger(host.get_convar('vimp_callback_timeout_ms'))
			timeout = duration(configured, 1) and configured or 5000
		end
		return name, timeout, cooldown or 0
	end

	local function trigger(method, target, fn, ...)
		local name, timeout, cooldown = options(method)
		assert(valid(name) and type(fn) == 'function', 'expected a callback name (1-128 bytes) and a function')
		local peer = 65535 -- client/scripts.cpp: kFromServer
		if IS_SERVER then
			peer = math.tointeger(target)
			assert(peer and peer > 0 and peer < 65535, 'expected a single player ID')
		end
		init()
		local now = host.now()
		local names = cooldowns[peer]
		if cooldown > 0 and names and (names[name] or 0) > now then
			return CreateThread(function() fn(nil, 'cooldown') end)
		end
		assert(count < 1024, 'too many pending callbacks')
		local id = host.next_callback_id(peer)
		if not id then
			-- A completion that retries an unavailable peer must not recurse on the caller's stack.
			return CreateThread(function() fn(nil, 'disconnected') end)
		end
		pending[id] = { peer = peer, fn = fn, deadline = now + timeout }
		count = count + 1
		local ok, err = pcall(send, peer, request, id, name, ...)
		if not ok then
			if pending[id] then pending[id], count = nil, count - 1 end
			error(err, 2)
		end
		wakeAt(now + timeout)
		-- Start the cooldown only after successful encoding and submission.
		if cooldown > 0 then
			if not names then
				names = {}
				cooldowns[peer] = names
			end
			names[name] = now + cooldown
			wakeAt(names[name])
		end
	end

	local function await(name, target, ...)
		requireWaitThread()
		local p = promise.new()
		trigger(name, target, function(...) p:resolve(table.pack(...)) end, ...)
		local result = Citizen.Await(p)
		return table.unpack(result, 1, result.n)
	end

	if IS_SERVER then
		function RegisterServerCallback(name, fn) register(name, fn) end
		function TriggerClientCallback(name, target, fn, ...) trigger(name, target, fn, ...) end
		function TriggerClientCallbackAwait(name, target, ...) return await(name, target, ...) end
	else
		function RegisterClientCallback(name, fn) register(name, fn) end
		function TriggerServerCallback(name, fn, ...) trigger(name, nil, fn, ...) end
		function TriggerServerCallbackAwait(name, ...) return await(name, nil, ...) end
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
if IS_SERVER then
	-- As ExecuteCommand('start name'), and whether it will be done; it is, once the calling handler has returned.
	function StartResource(name) return host.start_stop('start', tostring(name)) end
	function StopResource(name) return host.start_stop('stop', tostring(name)) end
end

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
	-- VI:MP: `id` is also shown what is around player `target`, however far that is; nil or 0 ends it.
	function VimpSpectate(id, target) host.spectate(tonumber(id) or 0, tonumber(target) or 0) end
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
	-- What only the player's own game can do with its player: the server tells it (client/playerorder.h). `ped` is the
	-- player's (GetPlayerPed(id)), which is the player's id here. Each answers true once told, or false and why; a client
	-- older than this does nothing. Where the player is (GetEntityCoords) changes once their game has moved them.
	local function order(ped, format, ...)
		local id = math.tointeger(tonumber(ped) or 0)
		if not id or not host.player_name(id) then return false, 'not a connected player' end
		host.trigger_client('__vimp_internal:player', tostring(id), msgpack.pack_args(string.pack(format, ...)))
		return true
	end
	local function finite(n)
		n = tonumber(n)
		return n and n == n and math.abs(n) < math.huge and n + 0.0 or nil
	end
	-- A vehicle is moved by the game that runs it: its owner's. Whoever sits in it moves with it.
	local function car_owner(ent)
		local net = math.tointeger(tonumber(ent) or 0)
		if not net or GetEntityType(net) ~= 2 then return nil end
		return net, NetworkGetEntityOwner(net)
	end
	-- x, y, z or a vector3, as SetEntityCoords takes them in a client script; its other arguments are not used. The
	-- server's own check of how fast players move lets this one pass.
	function SetEntityCoords(ped, x, y, z)
		if type(x) ~= 'number' and type(x) ~= 'string' and x ~= nil then x, y, z = x.x, x.y, x.z end
		x, y, z = finite(x), finite(y), finite(z)
		if not (x and y and z) then return false, 'not a place' end
		if math.max(math.abs(x), math.abs(y), math.abs(z)) > 20000.0 then return false, 'off the map' end
		local car, owner = car_owner(ped)
		if car then
			if owner < 1 then return false, 'no player\'s game runs this vehicle now' end
			local told, no = order(owner, '<BI2fff', 5, car, x, y, z)
			if told then
				for seat = -1, 14 do
					local id = GetPedInVehicleSeat(car, seat)
					if IsPedAPlayer(id) then host.allow_teleport(id, 5000) end
				end
			end
			return told, no
		end
		local ok, why = order(ped, '<Bfff', 1, x, y, z)
		if ok then host.allow_teleport(math.tointeger(tonumber(ped)), 5000) end
		return ok, why
	end
	function SetEntityHeading(ped, heading)
		heading = finite(heading)
		if not heading then return false, 'not a heading' end
		local car, owner = car_owner(ped)
		if car then
			if owner < 1 then return false, 'no player\'s game runs this vehicle now' end
			return order(owner, '<BI2f', 6, car, heading)
		end
		return order(ped, '<Bf', 2, heading)
	end
	function FreezeEntityPosition(ped, on) return order(ped, '<BB', 3, (on and on ~= 0) and 1 or 0) end
	-- 0 to 5 stars. The third argument of FiveM's (disableNextLaw) is not used.
	function SetPlayerWantedLevel(player, level)
		level = math.tointeger(finite(level) and math.floor(level))
		if not level or level < 0 or level > 5 then return false, 'level must be from 0 to 5' end
		return order(player, '<BB', 4, level)
	end
	function ClearPlayerWantedLevel(player) return order(player, '<BB', 4, 0) end
	-- `weapon` as in a client script: a WEAPONSPEC_* name or its hash. Given or taken as soon as the player has an
	-- inventory, so it can be asked as they join. FiveM's last two arguments (isHidden, forceInHand) are not used.
	local function weapon_hash(weapon)
		if type(weapon) == 'string' and not tonumber(weapon) then return host.joaat(weapon) & 0xffffffff end
		local n = math.tointeger(finite(weapon))
		return n and n & 0xffffffff or 0
	end
	function GiveWeaponToPed(ped, weapon, ammo)
		weapon = weapon_hash(weapon)
		if weapon == 0 then return false, 'unknown weapon' end
		return order(ped, '<BI4I2', 7, weapon, math.floor(math.max(0, math.min(9999, finite(ammo) or 120))))
	end
	function RemoveWeaponFromPed(ped, weapon)
		weapon = weapon_hash(weapon)
		if weapon == 0 then return false, 'unknown weapon' end
		return order(ped, '<BI4', 8, weapon)
	end
	function RemoveAllPedWeapons(ped) return order(ped, '<BI4', 8, 0) end
	-- 0 to 100, on each piece of armour the player wears. The game has no armour without one.
	function SetPedArmour(ped, amount)
		amount = finite(amount)
		if not amount then return false, 'not a number' end
		return order(ped, '<BB', 9, math.floor(math.max(0, math.min(100, amount))))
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
	-- 199 and 200 are FiveM's pause controls. The game's own native takes the hash of an action's name; FiveM's other
	-- numbers mean nothing to it.
	function DisableControlAction(pad, control, disable)
		if type(control) == 'string' then control = GetHashKey(control) end
		control = math.tointeger(tonumber(control)) or 0
		if control == 199 or control == 200 then
			if disable ~= false and host.block_pause then host.block_pause() end
		elseif control < 0 or control > 0xFFFF then
			local f = nat('DisableControlAction')
			if f then f(tonumber(pad) or 0, control & 0xFFFFFFFF, disable ~= false) end
		end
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
	-- VI:MP's voice channels are numbers that need no making: every one from 0 up exists.
	function MumbleDoesChannelExist(ch)
		ch = math.tointeger(tonumber(ch))
		return ch ~= nil and ch >= 0
	end
	function MumbleCreateChannel() end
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
	-- VI:MP extension: the game sees a key held for a moment (a letter, a digit, an arrow or Enter, as a Windows key
	-- code), for a game screen that waits for it, such as R leaving an ATM. False when the client cannot.
	function PressVimpGameKey(vk) return host.press_game_key and host.press_game_key(math.tointeger(vk) or 0) or false end
	-- VI:MP extension: a rectangle of the pages (fractions of the screen) shown in every texture of the game of
	-- texWidth x texHeight pixels, instead of over the screen. No arguments: over the screen again. perSecond: how
	-- many new pictures a second go into a texture the game only reads (default 30, 0 none). -> ok, error
	-- slot (1 to 4, default 1): rectangles at once, each with textures of a size of its own (a television each).
	function SetVimpPageTexture(x, y, w, h, texWidth, texHeight, perSecond, slot)
		if not host.page_texture then return false, 'not supported by this client' end
		return host.page_texture(x, y, w, h, texWidth, texHeight, perSecond, slot)
	end
	-- VI:MP extension: one slot of SetVimpPageTexture back over the screen (SetVimpPageTexture() clears them all).
	function ClearVimpPageTexture(slot) if host.page_texture_clear then host.page_texture_clear(slot) end end
	-- VI:MP extension: the game's own phone in the player's hand, held as the game shows it (state 0, 4, 9, 13...),
	-- or put away (-1). -> ok, error ('loading': ask again in a moment)
	function SetVimpPhonePose(state)
		if not host.phone_pose then return false, 'not supported by this client' end
		return host.phone_pose(state)
	end
	-- VI:MP extension: true while another page of the resource is in front of a screen that is always on: the rectangle
	-- is drawn over the screen again and the texture keeps its last picture. false: back in the texture.
	function PauseVimpPageTexture(paused, slot) if host.page_texture_pause then host.page_texture_pause(paused and true or false, slot) end end
	-- VI:MP extension: a screen texture of its own for one object (_SET_ENTITY_RENDER_TARGETS), `a` high and `b` wide,
	-- for the screen target nameHash (_GET_RENDERTARGET_HASH_OF_ENTITY). With SetVimpPageTexture slots of those sizes,
	-- each television shows its own page. -> ok
	function SetVimpEntityScreen(entity, nameHash, a, b, flagA, flagB)
		if not host.entity_screen then return false end
		return host.entity_screen(entity, nameHash & 0xFFFFFFFF, a, b, flagA, flagB)
	end
	-- DUI, as FiveM's: a page in a browser of its own, for a texture of the game. The page is a resource's
	-- (nui://<resource>/<file>, with its callbacks) or any http(s) address. 0 and why when refused (8 at once at most).
	function CreateDui(url, width, height)
		if not host.dui_create then return 0 end
		return host.dui_create(tostring(url), width, height)
	end
	function DestroyDui(dui) if host.dui_destroy then host.dui_destroy(dui) end end
	function IsDuiAvailable(dui) return host.dui_available and host.dui_available(dui) or false end
	-- FiveM's name of the picture for CreateRuntimeTextureFromDuiHandle, which GTA VI has no equivalent of.
	function GetDuiHandle(dui) return 'dui_' .. tostring(dui) end
	function SetDuiUrl(dui, url) if host.dui_url then host.dui_url(dui, tostring(url)) end end
	function SendDuiMessage(dui, msg)
		if host.dui_message then host.dui_message(dui, type(msg) == 'string' and msg or json.encode(msg)) end
	end
	function SendDuiMouseMove(dui, x, y) if host.dui_mouse then host.dui_mouse(dui, 'move', x, y) end end
	function SendDuiMouseDown(dui, button) if host.dui_mouse then host.dui_mouse(dui, 'down', button) end end
	function SendDuiMouseUp(dui, button) if host.dui_mouse then host.dui_mouse(dui, 'up', button) end end
	function SendDuiMouseWheel(dui, deltaY, deltaX) if host.dui_mouse then host.dui_mouse(dui, 'wheel', deltaY, deltaX) end end
	-- VI:MP extension, in place of FiveM's runtime textures: the DUI on the screen of an object (a television made with
	-- CreateObject). The same DUI can be on several. target: which of the object's screens (default 0). -> ok, error
	function SetVimpDuiOnEntity(dui, entity, target, perSecond)
		if not host.dui_texture or not host.entity_screen then return false, 'not supported by this client' end
		-- _GET_RENDERTARGET_HASH_OF_ENTITY
		local hash = N_0x0966bc4a9f574fc6(entity, target or 0)
		if not hash or hash == 0 then return false, 'the object has no such screen' end
		local ok, w, h = host.dui_texture(dui, nil, nil, perSecond)
		if not ok then return false, w end
		if not host.entity_screen(entity, hash & 0xFFFFFFFF, h, w) then return false, 'the game refused the object' end
		return true
	end
	-- VI:MP extension: the DUI in every texture of the game of that size, for a render target the script made itself
	-- (as SetVimpPageTexture). Without a size: in none, to be called before the texture or its object goes. -> ok, error
	function SetVimpDuiTexture(dui, texWidth, texHeight, perSecond)
		if not host.dui_texture then return false, 'not supported by this client' end
		if not texWidth then
			host.dui_texture_clear(dui)
			return true
		end
		local ok, why = host.dui_texture(dui, texWidth, texHeight, perSecond)
		if ok then return true end
		return false, why
	end
	function GetVimpPageTextureInfo() return host.page_texture_info and host.page_texture_info() or '' end
	function GetVimpPageTextureCopies(slot) return host.page_texture_copies and host.page_texture_copies(slot) or 0 end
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
	local nuiRawCallbacks = {}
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
	function RegisterRawNuiCallback(name, cb)
		assert(type(cb) == 'function', 'RegisterRawNuiCallback: function expected')
		local k = tostring(name)
		local list = nuiRawCallbacks[k]
		if not list then list = {}; nuiRawCallbacks[k] = list end
		list[#list + 1] = cb
		if host.nui_raw_route then host.nui_raw_route(k, true) end
	end
	function UnregisterRawNuiCallback(name)
		local k = tostring(name)
		nuiRawCallbacks[k] = nil
		nuiCallbacks[k] = nil
		nuiCallbackTypes[k] = nil
		if host.nui_raw_route then host.nui_raw_route(k, false) end
	end
	local base64Values = {}
	do
		local alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'
		for i = 1, #alphabet do base64Values[alphabet:byte(i)] = i - 1 end
	end
	local function decodeNuiBody(value)
		assert(type(value) == 'string' and #value % 4 == 0, 'invalid raw NUI body')
		local out, block = {}, {}
		for i = 1, #value, 4 do
			local a, b, c, d = value:byte(i, i + 3)
			local x, y, z, w = base64Values[a], base64Values[b], base64Values[c], base64Values[d]
			assert(x and y and (z or c == 61) and (w or d == 61)
				and (c ~= 61 or d == 61) and ((c ~= 61 and d ~= 61) or i + 3 == #value),
				'invalid raw NUI body')
			local n = x * 262144 + y * 4096 + (z or 0) * 64 + (w or 0)
			block[#block + 1] = string.char(math.floor(n / 65536) % 256)
			if c ~= 61 then block[#block + 1] = string.char(math.floor(n / 256) % 256) end
			if d ~= 61 then block[#block + 1] = string.char(n % 256) end
			if #block >= 4096 then out[#out + 1] = table.concat(block); block = {} end
		end
		out[#out + 1] = table.concat(block)
		return table.concat(out)
	end
	function __vimp_nui_call(name, body, id, metadata)
		local cb = nuiCallbacks[name]
		local eventList = (not cb and nuiCallbackTypes[name]) and handlers['__cfx_nui:' .. name] or nil
		local raw = nuiRawCallbacks[name]
		local rawName = name
		if not cb and not eventList and not raw then
			rawName = name:match('^[^/]+') or name
			raw = nuiRawCallbacks[rawName]
		end
		local answered = false
		local function answer(r)
			if answered then return end
			answered = true
			if r == nil then r = {} end
			host.nui_reply(id, json.encode(r))
		end
		if not cb and (not eventList or #eventList == 0) and not raw then return answer({}) end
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
		elseif eventList then
			for _, h in ipairs({ table.unpack(eventList) }) do
				invoke(h.fn)
			end
		end
		if raw then
			local ok, request = pcall(json.decode, metadata or '')
			if not ok or type(request) ~= 'table' then
				if host.error then host.error('raw NUI callback requires an updated NUI host') end
				return
			end
			local function rawFailure(err)
				if host.error then host.error(tostring(err)) end
				if answered then return end
				answered = true
				host.nui_reply(id, 'Internal Server Error',
					json.encode({ status = 500, headers = { ['content-type'] = 'text/plain' } }))
			end
			local valid, rawBody = pcall(decodeNuiBody, request.body64)
			if not valid then
				rawFailure(rawBody)
				return
			end
			request.body = rawBody
			request.body64 = nil
			request.path = name:sub(#rawName + 1) .. (request.query or '')
			request.query = nil
			request.emptyBody = nil
			local function rawAnswer(response)
				if answered then return end
				assert(type(response) == 'table', 'raw NUI response must be a table')
				local status = response.status == nil and 200 or response.status
				local headers = response.headers == nil and {} or response.headers
				local result = response.body == nil and '' or response.body
				assert(type(status) == 'number' and status % 1 == 0 and status >= 200 and status <= 599
					and type(headers) == 'table' and type(result) == 'string',
					'invalid raw NUI response')
				for key, value in pairs(headers) do
					assert(type(key) == 'string' and key:match("^[!#$%%&'*+%.%^_`|~%w-]+$"),
						'invalid raw NUI response header')
					local values = type(value) == 'table' and value or {value}
					for _, v in ipairs(values) do
						assert(type(v) == 'string' and not v:find('[\r\n%z]'), 'invalid raw NUI response header')
					end
				end
				local encoded = json.encode({ status = status, headers = headers })
				host.nui_reply(id, result, encoded)
				answered = true
			end
			for _, fn in ipairs({ table.unpack(raw) }) do
				spawn_for(fn, function()
					local called, err = xpcall(function() fn(request, rawAnswer) end, function(e)
						if debug and debug.traceback then return debug.traceback(tostring(e), 2) end
						return tostring(e)
					end)
					if not called then
						rawFailure(err)
					end
				end, nil)
			end
		end
	end
	local nuiFocus, nuiCursor, nuiKeep = false, false, false
	function SetNuiFocus(focus, cursor)
		nuiFocus, nuiCursor = focus and true or false, cursor and true or false
		if host.nui_focus then host.nui_focus(nuiFocus, nuiCursor) end
	end
	if host.nui_zindex then
		function SetNuiZindex(index) host.nui_zindex(index) end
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
	-- An animation on the player's own ped (the other players see it) or on one CreatePed made, no other, on its whole
	-- body, once RequestAnimDict has loaded the dictionary.
	-- blendIn, blendOut: FiveM's speeds (8.0: an eighth of a second). duration in ms; -1: until ClearPedTasks or
	-- StopAnimTask. flag: 1 repeats the clip, 2 keeps its last frame, 16 only the upper body (the legs walk on), added
	-- together; 0: once. None given: 1. Rate and locks are not used. True, or false and why.
	if host.play_ped_anim then
		function TaskPlayAnim(ped, dict, name, blendIn, blendOut, duration, flag)
			return host.play_ped_anim(ped, dict, name, math.floor(tonumber(duration) or -1), math.floor(tonumber(flag) or 1),
				tonumber(blendIn) or 0.0, tonumber(blendOut) or 0.0)
		end
	end
	-- FiveM's particle effects: RequestNamedPtfxAsset, UseParticleFxAsset(asset) before each start, then one of these. The
	-- turn in degrees, as FiveM's. The Networked ones are seen by the other players too. A looped one returns its handle
	-- (StopParticleFxLooped and the SetParticleFxLooped... natives take it) and ends with the resource; the others true.
	-- 0 or false, and why, when it did not start.
	if host.start_effect then
		local useAsset, asset = nat('UseParticleFxAsset'), nil
		function UseParticleFxAsset(name)
			asset = name
			if useAsset then useAsset(name) end
		end
		UseParticleFxAssetNextCall = UseParticleFxAsset
		local function xyz(a, i)
			local v = a[i]
			if type(v) == 'table' or type(v) == 'vector3' then return v.x + 0.0, v.y + 0.0, v.z + 0.0, i + 1 end
			return (tonumber(v) or 0) + 0.0, (tonumber(a[i + 1]) or 0) + 0.0, (tonumber(a[i + 2]) or 0) + 0.0, i + 3
		end
		local function yes(v) return v == true or (tonumber(v) or 0) ~= 0 end
		local function starter(looped, shared, onEntity, onBone)
			local none = looped and 0 or false
			return function(name, ...)
				local a, i, entity, bone = {...}, 1, nil, nil
				local from = asset
				asset = nil -- FiveM: for the next start only
				if not from or not name then return none, from and 'no effect named' or 'no asset named (UseParticleFxAsset)' end
				if onEntity then
					entity, i = math.tointeger(tonumber(a[1])), 2
					if not entity or entity == 0 then return none, 'the entity is gone' end
				end
				local x, y, z, rx, ry, rz
				x, y, z, i = xyz(a, i)
				rx, ry, rz, i = xyz(a, i)
				if onBone then bone, i = math.tointeger(tonumber(a[i])) or -1, i + 1 end
				local r, why = host.start_effect(from, name, entity, bone, x, y, z, rx, ry, rz, (tonumber(a[i]) or 1) + 0.0,
					yes(a[i + 1]), yes(a[i + 2]), yes(a[i + 3]), looped, shared)
				if not r then return none, why end
				return looped and r or true
			end
		end
		StartParticleFxLoopedAtCoord = starter(true, false)
		StartParticleFxLoopedOnEntity = starter(true, false, true)
		StartParticleFxLoopedOnEntityBone = starter(true, false, true, true)
		StartParticleFxNonLoopedAtCoord = starter(false, false)
		StartParticleFxNonLoopedOnEntity = starter(false, false, true)
		StartParticleFxNonLoopedOnEntityBone = starter(false, false, true, true)
		StartNetworkedParticleFxLoopedAtCoord = starter(true, true)
		StartNetworkedParticleFxLoopedOnEntity = starter(true, true, true)
		StartNetworkedParticleFxLoopedOnEntityBone = starter(true, true, true, true)
		StartNetworkedParticleFxNonLoopedAtCoord = starter(false, true)
		StartNetworkedParticleFxNonLoopedOnEntity = starter(false, true, true)
		StartNetworkedParticleFxNonLoopedOnEntityBone = starter(false, true, true, true)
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
	-- Takes every item of `weapon` (as GiveWeaponToPed takes it) out of the player's own ped: it leaves the weapon
	-- wheel and the hand, and can be given again later. RemoveAllPedWeapons(ped) does it for every weapon but the hands
	-- (FiveM's second argument is not used). Weapons a resource gave go; the game keeps the ones that came with the
	-- save: HasPedGotWeapon says which stayed. True once the game was asked, or false
	-- and why ("not carried", "refused", "not allowed").
	if host.remove_weapon then
		function RemoveWeaponFromPed(ped, weapon) return host.remove_weapon(ped, weapon) end
		function RemoveAllPedWeapons(ped) return host.remove_all_weapons(ped) end
	end
	-- Puts a weapon the player's own ped carries in its hand, by the inventory item itself. SetCurrentPedWeapon is the
	-- first choice; this is for an item that is in the inventory but on no place of the body, for which it does nothing.
	-- True once the game was asked (read GetCurrentPedWeapon a moment later; each call starts at the next item when there
	-- are several), or false and why ("not carried", "refused", "not allowed"). Missing in older clients.
	if host.draw_weapon then
		function DrawPedWeapon(ped, weapon) return host.draw_weapon(ped, weapon) end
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
	-- RebuildPlayerOutfit: what the player wears, built again as a whole, after pieces put on one by one (a hair colour
	-- on an NPC model). Returns true once the build started, or false and why.
	if host.rebuild_outfit then
		function RebuildPlayerOutfit() return host.rebuild_outfit() end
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
	-- The petrol of a shared vehicle follows its owner's (client/fuel.h). Both native outputs must be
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
	-- FiveM's readings of the engine and the gearbox, out of GetVehicleDrivetrain (client/drivetrain.h). As FiveM's:
	-- reverse is gear 0, the rpm is a fraction of the highest, and a vehicle that cannot be read gives 0.
	local function drivetrain(vehicle)
		return math.type(vehicle) == 'integer' and GetVehicleDrivetrain(vehicle) or nil
	end
	function GetVehicleCurrentGear(vehicle)
		local d = drivetrain(vehicle)
		return d and math.max(0, d.gear) or 0
	end
	function GetVehicleNextGear(vehicle)
		local d = drivetrain(vehicle)
		return d and math.max(0, d.nextGear) or 0
	end
	function GetVehicleHighGear(vehicle)
		local d = drivetrain(vehicle)
		return d and d.gears or 0
	end
	function GetVehicleCurrentRpm(vehicle)
		local d = drivetrain(vehicle)
		return d and math.min(1.0, d.rpm / d.maxRpm) or 0.0
	end
	function GetVehicleClutch(vehicle)
		local d = drivetrain(vehicle)
		return d and d.clutch or 0.0
	end
	function GetVehicleEngineTemperature(vehicle)
		local d = drivetrain(vehicle)
		return d and d.temperature or 0.0
	end
	-- Forward gears only.
	function GetVehicleGearRatio(vehicle, gear)
		local d = drivetrain(vehicle)
		return d and d.ratios[gear] or 0.0
	end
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
	GetGamepadAxes = host.pad_axes
	-- VI:MP: the game reads no mouse while true (the camera does not turn, clicks do not reach it), for a page that
	-- keeps the game's input (SetNuiFocusKeepInput) or a resource that drags or aims with the mouse itself. A page
	-- that holds the cursor without SetNuiFocusKeepInput gets this without asking.
	function SetGameMouseBlocked(on) host.block_mouse(on and true or false) end
	-- VI:MP: one option of the player's own Interface settings, held while the resource runs; nil lets go of it.
	function SetGameInterfaceOption(option, value)
		if not host.interface_option then return false, 'not available' end
		if value == true then value = 'on' elseif value == false then value = 'off' end
		return host.interface_option(tostring(option), value)
	end
	local rawKeys = {}
	function RegisterRawKeymap(name, onDown, onUp, vk)
		rawKeys[name] = { down = onDown, up = onUp }
		host.raw_keymap(name, tonumber(vk) or 0)
	end
	-- FiveM's raw keys, by Windows virtual key code (0x45 is E): down, just pressed this frame, just let go, up. Only
	-- while the game has the keyboard. DisableRawKeyThisFrame hides a key from the IsRawKey* functions until the next
	-- frame (the game still gets it) and says whether it is down; the IsDisabledRawKey* functions still see it.
	local function rawKey(vk, ask, disabled) return host.raw_key(math.tointeger(tonumber(vk)) or 0, ask, disabled) end
	function GetRawMouseWheelDelta() return host.wheel_delta() end
	function IsRawKeyDown(vk) return rawKey(vk, 0, false) end
	function IsRawKeyPressed(vk) return rawKey(vk, 1, false) end
	function IsRawKeyReleased(vk) return rawKey(vk, 2, false) end
	function IsRawKeyUp(vk) return rawKey(vk, 3, false) end
	function IsDisabledRawKeyDown(vk) return rawKey(vk, 0, true) end
	function IsDisabledRawKeyPressed(vk) return rawKey(vk, 1, true) end
	function IsDisabledRawKeyReleased(vk) return rawKey(vk, 2, true) end
	function IsDisabledRawKeyUp(vk) return rawKey(vk, 3, true) end
	function DisableRawKeyThisFrame(vk) return host.raw_key_disable(math.tointeger(tonumber(vk)) or 0) end
	GetVimpMovementInput = host.movement_input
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

	-- HTTP requests from scripts. The host answers with the token it gave when the request was made.
	local waiting = {}
	function __vimp_http(token, status, body, headers, err)
		local answer = waiting[token]
		waiting[token] = nil
		if answer then spawn(answer, nil, status, body, headers, err) end
	end
	function PerformHttpRequest(url, cb, method, data, headers, options)
		local follow = not (type(options) == 'table' and options.followLocation == false)
		if type(headers) ~= 'table' then headers = nil end
		local token = host.http_request(tostring(url), tostring(method or 'GET'), tostring(data or ''), headers, follow)
		if token == -1 then
			if cb then cb(0, nil, {}, 'Failure handling HTTP request') end
			return
		end
		waiting[token] = cb
	end
	-- The same, for a thread: it waits, and returns what the callback would get.
	function PerformHttpRequestAwait(url, ...)
		local done = promise.new()
		local function answered(...) done:resolve(table.pack(...)) end
		PerformHttpRequest(url, answered, ...)
		local got = Citizen.Await(done)
		return table.unpack(got, 1, got.n)
	end

	local httpHandler, httpOpen = nil, {}
	local function callable(f)
		if type(f) == 'function' then return true end
		local mt = type(f) == 'table' and getmetatable(f)
		return mt and mt.__call ~= nil or false
	end
	local headerCase = {
		__index = function(t, k)
			if type(k) ~= 'string' then return nil end
			local want = k:lower()
			for name, v in pairs(t) do
				if type(name) == 'string' and name:lower() == want then return v end
			end
		end,
	}
	local function httpClose(token)
		local open = httpOpen[token]
		if not open then return nil end
		httpOpen[token] = nil
		for _, fn in ipairs(open.fns) do unref(fn) end
		return open
	end
	local errorsFrom, errors = nil, 0
	local function httpRun(token, res, fn, ...)
		local ok, err = xpcall(fn, debug.traceback, ...)
		if ok then return end
		local now = host.now()
		if not errorsFrom or now - errorsFrom >= 60000 then errorsFrom, errors = now, 0 end
		errors = errors + 1
		if errors <= 10 then host.error(tostring(err)) end
		if errors == 10 then host.error('SetHttpHandler: 10 errors within a minute, the next ones are not shown until it is over') end
		if httpOpen[token] then
			res.writeHead(500)
			res.send()
		end
	end
	function SetHttpHandler(handler)
		if handler ~= nil and not callable(handler) then error('SetHttpHandler: a function is needed', 2) end
		httpHandler = handler
		host.http_handler(handler ~= nil)
	end
	function __vimp_http_in(token, method, path, headers, body, address)
		local handler = httpHandler
		if not handler then return false end
		local open = {}
		httpOpen[token] = open
		local res = {}
		local req = { address = address, method = method, path = path, headers = setmetatable(headers, headerCase) }
		function req.setDataHandler(cb)
			if not callable(cb) then return end
			CreateThread(function() httpRun(token, res, cb, body) end)
		end
		function req.setCancelHandler(cb)
			if callable(cb) then open.cancel = cb end
		end
		function res.writeHead(code, hdrs)
			if not httpOpen[token] then return end
			local n = tonumber(code)
			host.http_reply(token, 'head', n and math.tointeger(n) or 200, type(hdrs) == 'table' and hdrs or nil, nil)
		end
		function res.write(data)
			if not httpOpen[token] or data == nil then return end
			host.http_reply(token, 'write', 0, nil, tostring(data))
		end
		function res.send(data)
			if not httpClose(token) then return end
			host.http_reply(token, 'end', 0, nil, data ~= nil and tostring(data) or nil)
		end
		open.fns = { req.setDataHandler, req.setCancelHandler, res.writeHead, res.write, res.send }
		spawn(function() httpRun(token, res, handler, req, res) end, nil)
		return true
	end
	function __vimp_http_cancel(token)
		local open = httpClose(token)
		if open and open.cancel then spawn(function() httpRun(token, nil, open.cancel) end, nil) end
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
