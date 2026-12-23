-- VI:MP's second layer of the FiveM API, run after prelude.lua in every resource's Lua state.
-- Written from FiveM's documented behaviour (docs/FIVEM-COMPAT.md), not from its code.
-- It only uses what the host gives; a host function that is missing (vimp.asi has fewer than the
-- server) turns its part off, so the same file loads on both sides.

local host = __host
__host = nil
local RES = GetCurrentResourceName()
local IS_SERVER = IsDuplicityVersion()

-- ---- timers ----------------------------------------------------------------------------------------
-- SetTimeout gives an id that ClearTimeout takes.
local timers, nextTimer = {}, 0
function Citizen.SetTimeout(ms, fn)
	nextTimer = nextTimer + 1
	local id = nextTimer
	timers[id] = true
	__vimp_spawn_for(fn, function()
		Wait(ms)
		if timers[id] then
			timers[id] = nil
			fn()
		end
	end, nil)
	return id
end
function Citizen.ClearTimeout(id) timers[id] = nil end
SetTimeout = Citizen.SetTimeout
ClearTimeout = Citizen.ClearTimeout

-- ---- events ----------------------------------------------------------------------------------------
-- CancelEvent() inside a handler; WasEventCanceled() after the TriggerEvent that ran it.
if host.cancel_event then
	function CancelEvent() host.cancel_event() end
	function WasEventCanceled() return host.was_canceled() end
end
function RegisterResourceAsEventHandler() end
function TriggerEventInternal(name, payload) host.trigger_local(name, payload) end

-- ---- exports ---------------------------------------------------------------------------------------
-- FiveM's exports are events: asking for exports.a:b triggers `__cfx_export_a_b` with a function
-- that takes the export. Resources that stand in for another one ("bridges") handle that event
-- themselves, so both directions are kept: exports() also answers the event, and an export the
-- host does not find is asked for through it.
local function exportEvent(res, name)
	if res == 'txAdmin' then res = 'monitor' end
	return ('__cfx_export_%s_%s'):format(res, name)
end

local emt = getmetatable(exports)
local declare, lookup = emt.__call, emt.__index
emt.__call = function(t, name, fn)
	declare(t, name, fn)
	AddEventHandler(exportEvent(RES, name), function(setCB) setCB(fn) end)
end

local viaEvent = {}
local function fromEvent(res, name)
	local key = res .. '\0' .. name
	if viaEvent[key] == nil then
		TriggerEvent(exportEvent(res, name), function(fn) viaEvent[key] = fn end)
	end
	return viaEvent[key]
end
AddEventHandler(IS_SERVER and 'onServerResourceStop' or 'onClientResourceStop', function(res)
	for key in pairs(viaEvent) do
		if key:sub(1, #res + 1) == res .. '\0' then viaEvent[key] = nil end
	end
end)

local proxies = {}
emt.__index = function(t, res)
	if proxies[res] then return proxies[res] end
	local inner = lookup(t, res)
	local proxy
	proxy = setmetatable({}, {
		__index = function(_, name)
			if type(name) ~= 'string' then error('Invalid export name: ' .. tostring(name), 2) end
			return function(first, ...)
				-- The first argument is the `self` of `exports.res:fn()`. FiveM drops whatever is there, so a nil
				-- in its place (oxmysql's `exports.oxmysql[method](nil, query)`) is not an argument either.
				local args = table.pack(first, ...)
				if first == proxy or first == nil then args = table.pack(...) end
				local r = table.pack(pcall(inner[name], table.unpack(args, 1, args.n)))
				if r[1] then return table.unpack(r, 2, r.n) end
				local err = tostring(r[2])
				if err:find('no such export', 1, true) or err:find('no such resource', 1, true) then
					local fn = fromEvent(res, name)
					if fn then return fn(table.unpack(args, 1, args.n)) end
					error(('No such export %s in resource %s'):format(name, res), 2)
				end
				error(('An error occurred while calling export `%s` in resource `%s`:\n%s'):format(name, res, err), 2)
			end
		end,
		__newindex = function() error('cannot set values on an export resource', 2) end,
	})
	proxies[res] = proxy
	return proxy
end

-- ---- resource metadata ------------------------------------------------------------------------------
if host.manifest then
	function GetNumResourceMetadata(res, key)
		local m = host.manifest(tostring(res), tostring(key))
		return m and #m or 0
	end
	function GetResourceMetadata(res, key, index)
		local m = host.manifest(tostring(res), tostring(key))
		return m and m[(tonumber(index) or 0) + 1] or nil
	end
	-- Exports named in the manifest (`export 'fn'`, `server_export 'fn'`): the global of that name,
	-- looked up when it is called (the scripts have not run yet).
	for _, name in ipairs(host.manifest(RES, IS_SERVER and 'server_export' or 'export') or {}) do
		exports(name, function(...)
			local fn = _G[name]
			if type(fn) ~= 'function' then error(('export %s is not a function in resource %s'):format(name, RES)) end
			return fn(...)
		end)
	end
end

-- ---- state bags -------------------------------------------------------------------------------------
-- FiveM's rules: `bag.key = v` replicates when the server writes it and stays local when a client
-- does; `bag:set(key, v, replicated)` replicates only when asked to.
function GetStateBagValue(bagName, key)
	local p = host.state_get(tostring(bagName), tostring(key))
	if p == nil then return nil end
	return msgpack.unpack(p)
end
function SetStateBagValue(bagName, key, payload, len, replicated)
	host.state_set(tostring(bagName), tostring(key), payload, replicated and true or false)
end
function StateBagHasKey(bagName, key) return host.state_get(tostring(bagName), tostring(key)) ~= nil end
if host.state_keys then
	function GetStateBagKeys(bagName) return host.state_keys(tostring(bagName)) end
end
function EnsureEntityStateBag() end

local bags = {}
local function bag(name)
	if bags[name] then return bags[name] end
	local function set(_, key, value, replicated)
		host.state_set(name, tostring(key), msgpack.pack(value), replicated and true or false)
	end
	local b = setmetatable({}, {
		__index = function(_, key)
			if key == 'set' then return set end
			return GetStateBagValue(name, key)
		end,
		__newindex = function(_, key, value)
			host.state_set(name, tostring(key), msgpack.pack(value), IS_SERVER)
		end,
	})
	bags[name] = b
	return b
end

GlobalState = bag('global')
local function wrapper(prefix, own)
	local mt = {}
	mt.__index = function(t, k)
		if k ~= 'state' then return nil end
		local id = rawget(t, '__data')
		if id == -1 and own then id = own() end
		return bag(prefix .. tostring(id))
	end
	mt.__newindex = function() error('Setting values on Player or Entity is not supported.', 2) end
	return function(id)
		if type(id) == 'number' or type(id) == 'string' then
			return setmetatable({ __data = tonumber(id) }, mt)
		end
		return id
	end
end
Player = wrapper('player:', not IS_SERVER and host.my_server_id or nil)
Entity = wrapper('entity:')
if not IS_SERVER then LocalPlayer = Player(-1) end

-- ---- convars ----------------------------------------------------------------------------------------
-- AddConvarChangeListener(filter, fn(name, reserved)): filter is a name, with * as a wildcard, or nil.
local listeners, nextListener = {}, 0
local function pattern(filter)
	if filter == nil or filter == '' then return '^.*$' end
	return '^' .. tostring(filter):gsub('[%^%$%(%)%%%.%[%]%+%-%?]', '%%%0'):gsub('%*', '.*') .. '$'
end
function AddConvarChangeListener(filter, fn)
	nextListener = nextListener + 1
	listeners[nextListener] = { pat = pattern(filter), fn = fn }
	return nextListener
end
function RemoveConvarChangeListener(id) listeners[id] = nil end
function __vimp_convar(name)
	for _, l in pairs(listeners) do
		if name:match(l.pat) then
			CreateThread(function() l.fn(name, nil) end)
		end
	end
end

-- ---- the server's console ---------------------------------------------------------------------------
-- RegisterConsoleListener(fn(channel, message)): every line the console prints, from the next server tick on.
-- Values of secret convars (passwords, keys, tokens) are replaced by ***. A listener's own prints are not given back.
if IS_SERVER then
	local consoleListeners = {}
	function RegisterConsoleListener(fn)
		consoleListeners[#consoleListeners + 1] = fn
		host.console_listening()
	end
	function GetConsoleBuffer() return host.console_buffer() end
	function __vimp_console(channel, message)
		for _, fn in ipairs(consoleListeners) do
			local ok, e = pcall(fn, channel, message)
			if not ok then print('console listener: ' .. tostring(e)) end
		end
	end
end

-- ---- commands and access control (ACE) --------------------------------------------------------------
if host.commands then
	function GetRegisteredCommands()
		local out = {}
		for i, c in ipairs(host.commands()) do out[i] = { name = c[1], resource = c[2], arity = -1 } end
		return out
	end
	function GetResourceCommands(res)
		local out = {}
		for _, c in ipairs(host.commands()) do
			if c[2] == res then out[#out + 1] = { name = c[1], resource = c[2], arity = -1 } end
		end
		return out
	end
end
if host.ace_check then
	function IsPrincipalAceAllowed(principal, object) return host.ace_check(tostring(principal), tostring(object)) end
	function IsPlayerAceAllowed(player, object) return host.ace_player(tonumber(player) or 0, tostring(object)) end
	-- Whoever is running now: the player whose event or command this is, else this resource.
	function IsAceAllowed(object)
		local src = tonumber(source)
		if src and src > 0 then return host.ace_player(src, tostring(object)) end
		return host.ace_check('resource.' .. RES, tostring(object))
	end
end

-- ---- network ids and entity lists (client) -----------------------------------------------------------
if not IS_SERVER and host.net_of then
	local POOLS = { CVehicle = 2, CPed = 3, CObject = 4 }
	local REMOTE_PLAYER = 1000
	local OPEN_FINDS = 32
	local finds, lastFind = {}, 0

	local function int(v)
		v = tonumber(v)
		return v and math.tointeger(v) or 0
	end

	function NetworkGetNetworkIdFromEntity(entity) return host.net_of(int(entity)) end
	function NetworkGetEntityFromNetworkId(net) return host.net_entity(int(net)) end
	function NetworkDoesNetworkIdExist(net) return host.net_entity(int(net)) ~= 0 end
	function NetworkGetEntityIsNetworked(entity) return host.net_of(int(entity)) ~= 0 end
	NetworkDoesEntityExistWithNetworkId = NetworkDoesNetworkIdExist
	VehToNet, PedToNet, ObjToNet = NetworkGetNetworkIdFromEntity, NetworkGetNetworkIdFromEntity, NetworkGetNetworkIdFromEntity
	NetToVeh, NetToPed = NetworkGetEntityFromNetworkId, NetworkGetEntityFromNetworkId
	NetToObj, NetToEnt = NetworkGetEntityFromNetworkId, NetworkGetEntityFromNetworkId

	function NetworkGetEntityOwner(entity)
		entity = int(entity)
		local owner = host.net_owner(entity)
		if owner == 0 or not owner and not (entity > 0 and DoesEntityExist(entity)) then return -1 end
		if not owner or owner == host.my_server_id() then return PlayerId() end
		return REMOTE_PLAYER + owner
	end
	function NetworkHasControlOfEntity(entity)
		entity = int(entity)
		local owner = host.net_owner(entity)
		if owner then return owner == host.my_server_id() end
		return entity > 0 and DoesEntityExist(entity) and true or false
	end
	function NetworkRequestControlOfEntity(entity)
		if NetworkHasControlOfEntity(entity) then return true end
		host.net_ask(int(entity))
		return false
	end
	function NetworkHasControlOfNetworkId(net) return NetworkHasControlOfEntity(host.net_entity(int(net))) end
	function NetworkRequestControlOfNetworkId(net) return NetworkRequestControlOfEntity(host.net_entity(int(net))) end

	function GetGamePool(name)
		local pool = POOLS[name]
		return pool and host.entity_pool(pool) or {}
	end

	local function find_first(pool)
		return function()
			lastFind = lastFind + 1
			local list = GetGamePool(pool)
			finds[lastFind % OPEN_FINDS] = { id = lastFind, list = list, at = 1 }
			return lastFind, list[1] or 0
		end
	end
	local function find_next(id)
		id = int(id)
		local find = finds[id % OPEN_FINDS]
		if not find or find.id ~= id then return false, 0 end
		find.at = find.at + 1
		local entity = find.list[find.at]
		return entity ~= nil, entity or 0
	end
	local function find_end(id)
		id = int(id)
		local find = finds[id % OPEN_FINDS]
		if find and find.id == id then finds[id % OPEN_FINDS] = nil end
	end
	FindFirstPed, FindNextPed, EndFindPed = find_first('CPed'), find_next, find_end
	FindFirstVehicle, FindNextVehicle, EndFindVehicle = find_first('CVehicle'), find_next, find_end
	FindFirstObject, FindNextObject, EndFindObject = find_first('CObject'), find_next, find_end
	FindFirstPickup, FindNextPickup, EndFindPickup = find_first('CPickup'), find_next, find_end
end

-- ---- players (server) --------------------------------------------------------------------------------
if IS_SERVER then
	function DoesPlayerExist(id) return GetPlayerName(id) ~= nil end
	-- FiveM's order: license first. Ours is of the install's key (server/src/ident.rs), and
	-- license2 is the same, since scripts ask for either.
	if host.player_license then
		local base = GetPlayerIdentifiers
		function GetPlayerIdentifiers(id)
			local ids = base(id)
			local lic = host.player_license(tonumber(id) or 0)
			if lic then
				table.insert(ids, 1, 'license2:' .. lic)
				table.insert(ids, 1, 'license:' .. lic)
			end
			-- The Discord account a pass from resources.vimp.app proved (docs/DISCORD.md).
			local discord = host.player_discord and host.player_discord(tonumber(id) or 0)
			if discord then table.insert(ids, 'discord:' .. discord) end
			-- "1.2.3.4:5000" or "[::1]:5000": the address, as FiveM's ip: identifier.
			local ip = (GetPlayerEndpoint(id) or ''):match('^%[?(.-)%]?:%d+$')
			if ip then table.insert(ids, 'ip:' .. ip) end
			-- The number the player keeps on this server (player-ids.txt), last so the others keep their places.
			local uid = host.player_uid and host.player_uid(tonumber(id) or 0)
			if uid then table.insert(ids, 'uid:' .. uid) end
			return ids
		end
		function GetPlayerIdentifier(id, i) return GetPlayerIdentifiers(id)[(tonumber(i) or 0) + 1] end
		function GetNumPlayerIdentifiers(id) return #GetPlayerIdentifiers(id) end
	end
	function GetPlayerIdentifierByType(id, kind)
		local prefix = tostring(kind) .. ':'
		for _, ident in ipairs(GetPlayerIdentifiers(id)) do
			if ident:sub(1, #prefix) == prefix then return ident end
		end
		return nil
	end
	-- Hardware tokens: VI:MP has none.
	function GetNumPlayerTokens() return 0 end
	function GetPlayerToken() return nil end
	function GetPlayerTokens() return {} end
	function GetPlayerGuid() return nil end
	function GetPlayerLastMsg(id) return host.player_last_msg(tonumber(id) or 0) end
	function GetHostId() return nil end
	GetPlayerEP = GetPlayerEndpoint
	RconPrint = Citizen.Trace
	function RconLog() end
	-- Banned for 10 minutes: FiveM does not say how long its temporary ban lasts.
	function TempBanPlayer(id, reason) host.temp_ban(tonumber(id) or 0, tostring(reason or '')) end
	-- Cfx.re's shop (Tebex): not in VI:MP. Nobody owns anything.
	function CanPlayerStartCommerceSession() return false end
	function DoesPlayerOwnSku() return false end
	function DoesPlayerOwnSkuExt() return false end
	function IsPlayerCommerceInfoLoaded() return true end
	function IsPlayerCommerceInfoLoadedExt() return true end
	function LoadPlayerCommerceData() end
	function LoadPlayerCommerceDataExt() end
	function RequestPlayerCommerceSession() end
	function FlagServerAsPrivate() end
	function EnableEnhancedHostSupport() end
	function ScheduleResourceTick() end
	function SetPlayerCullingRadius(player, radius)
		host.set_player_culling_radius(tonumber(player), tonumber(radius))
	end
	function SetEntityDistanceCullingRadius(net, radius)
		host.set_entity_distance_culling_radius(tonumber(net), tonumber(radius))
	end
	function SetPlayerRoutingBucket(player, bucket)
		host.set_player_bucket(tonumber(player) or 0, tonumber(bucket) or 0)
	end
	function GetPlayerRoutingBucket(player)
		return host.player_routing_bucket(tonumber(player) or 0)
	end
	function SetEntityRoutingBucket(net, bucket)
		host.set_entity_bucket(tonumber(net) or 0, tonumber(bucket) or 0)
	end
	function GetEntityRoutingBucket(net)
		return host.entity_bucket(tonumber(net) or 0)
	end
	function NetworkDoesNetworkIdExist(net)
		return host.entity_exists(tonumber(net) or 0)
	end
	function NetworkGetEntityFromNetworkId(net) return tonumber(net) or 0 end
	function NetworkGetNetworkIdFromEntity(ent) return tonumber(ent) or 0 end
	function GetGamePool(poolName) return host.game_pool(poolName) end
	function GetAllVehicles() return GetGamePool('CVehicle') end
	function GetAllPeds() return GetGamePool('CPed') end
	local ENTITY_TYPES = { 1, 2, 1 }
	local UNARMED = GetHashKey('WEAPON_UNARMED')
	function GetEntityType(ent) return ENTITY_TYPES[host.entity_kind(tonumber(ent) or 0)] or 0 end
	function IsPedAPlayer(ped) return host.entity_kind(tonumber(ped) or 0) == 1 end
	function GetEntityHeading(ent) return host.entity_heading(tonumber(ent) or 0) or 0.0 end
	function GetEntityModel(ent) return host.entity_model(tonumber(ent) or 0) or 0 end
	function GetEntityHealth(ent) return host.entity_health(tonumber(ent) or 0) or 0 end
	function GetSelectedPedWeapon(ped)
		local weapon = host.entity_weapon(tonumber(ped) or 0)
		return weapon == 0 and UNARMED or weapon or 0
	end
	function NetworkGetEntityOwner(ent)
		local owner = host.entity_owner(tonumber(ent) or 0)
		return owner == 0 and -1 or owner or 0
	end
	function GetVehiclePedIsIn(ped, last)
		return host.entity_vehicle(tonumber(ped) or 0, last == true or last == 1) or 0
	end
	function GetPedInVehicleSeat(vehicle, seat)
		seat = math.tointeger(tonumber(seat) or -1)
		if not seat or seat < -1 or seat > 126 then return 0 end
		return host.ped_in_seat(tonumber(vehicle) or 0, seat) or 0
	end
	function IsPedInAnyVehicle(ped) return host.entity_vehicle(tonumber(ped) or 0, false) ~= nil end
	function IsPedRagdoll(ped) return host.ped_ragdoll(tonumber(ped) or 0) end
	function GetPedSourceOfDeath(ped) return (host.ped_death(tonumber(ped) or 0)) end
	function GetPedCauseOfDeath(ped) return (select(2, host.ped_death(tonumber(ped) or 0))) end
	function GetEntityRotation(ent) return vector3(host.entity_rotation(tonumber(ent) or 0)) end
	function GetEntityVelocity(ent) return vector3(host.entity_velocity(tonumber(ent) or 0)) end
	function GetEntitySpeed(ent) return host.entity_speed(tonumber(ent) or 0) end
	local function part(bits, index)
		index = math.tointeger(tonumber(index) or -1)
		return index ~= nil and index >= 0 and index < 6 and bits >> index & 1 == 1
	end
	function GetVehicleNumberPlateText(vehicle) return host.vehicle_plate(tonumber(vehicle) or 0) end
	function SetVehicleNumberPlateText(vehicle, text) return host.set_vehicle_plate(tonumber(vehicle) or 0, text) end
	-- Every part fitted on a vehicle, by item hash, as its owner's game reported it (nil: no report yet).
	-- SetVehicleTuningParts asks that game to fit `items` and to empty the slots in `emptied`; the rest stays. A hash
	-- comes as GetHashKey gives it or unsigned; a name is turned into one.
	local function hashes(list)
		if list == nil then return {} end
		if type(list) ~= 'table' then return nil end
		local out = {}
		for i, x in ipairs(list) do
			if type(x) == 'string' then x = host.joaat(x) end
			x = math.tointeger(x)
			if not x then return nil end
			out[i] = x
		end
		return out
	end
	function GetVehicleTuningParts(vehicle) return host.vehicle_parts(tonumber(vehicle) or 0) end
	function SetVehicleTuningParts(vehicle, items, emptied)
		items, emptied = hashes(items), hashes(emptied)
		return items ~= nil and emptied ~= nil and host.set_vehicle_parts(tonumber(vehicle) or 0, items, emptied)
	end
	-- A vehicle away for everyone, its owner's game too. A player's ped is not deleted: false.
	function DeleteEntity(ent) return host.delete_entity(tonumber(ent) or 0) end
	function DeleteVehicle(vehicle) return GetEntityType(vehicle) == 2 and DeleteEntity(vehicle) end
	function GetVehicleEngineHealth(vehicle) return (host.vehicle_damage(tonumber(vehicle) or 0)) end
	function GetVehicleBodyHealth(vehicle) return (select(2, host.vehicle_damage(tonumber(vehicle) or 0))) end
	function GetVehicleDoorStatus(vehicle, door)
		local _, _, doors = host.vehicle_damage(tonumber(vehicle) or 0)
		return part(doors, door) and 7 or 0
	end
	function IsVehicleTyreBurst(vehicle, wheel)
		local _, _, _, tyres = host.vehicle_damage(tonumber(vehicle) or 0)
		return part(tyres, wheel)
	end
	function IsVehicleSirenOn(vehicle) return (host.vehicle_switches(tonumber(vehicle) or 0)) end
	function GetVehicleDoorLockStatus(vehicle)
		local _, locked = host.vehicle_switches(tonumber(vehicle) or 0)
		return locked == nil and 0 or locked and 2 or 1
	end
	function GetVehicleLightsState(vehicle)
		local _, _, on, high = host.vehicle_switches(tonumber(vehicle) or 0)
		return on ~= nil, on and 1 or 0, high and 1 or 0
	end
end

-- ---- zones (colshapes) -------------------------------------------------------------------------------
if host.colshape_create then
	local NAN = 0.0 / 0.0
	local function int(v) return math.tointeger(tonumber(v) or 0) or 0 end
	local function ref(v)
		local id = int(v)
		return id > 0 and id <= 0x7fffffff and id or 0
	end
	local function flat(count, ...)
		local args, out = table.pack(...), {}
		for i = 1, args.n do
			local parts = { __vimp_vecparts(args[i]) }
			if parts[1] == 0 then parts = { 1, tonumber(args[i]) or NAN } end
			for j = 2, #parts do out[#out + 1] = parts[j] + 0.0 end
		end
		return table.move(out, 1, count, 1, {})
	end
	local KINDS = { Circle = { 1, 3 }, Cuboid = { 2, 6 }, Cylinder = { 3, 5 }, Polygon = { 4, 2 }, Rectangle = { 5, 6 }, Sphere = { 6, 4 } }
	for name, about in pairs(KINDS) do
		local kind, count = about[1], about[2]
		_G['CreateColshape' .. name] = function(...) return host.colshape_create(kind, flat(count, ...)) end
		_G['IsColshape' .. name] = function(id) return host.colshape_kind(ref(id)) == kind end
		_G['GetColshape' .. name .. 'Data'] = function(id)
			local data = host.colshape_data(ref(id), kind)
			if not data then return false end
			return true, table.unpack(data, 1, count)
		end
	end
	function CreateColshapePolygon(minZ, maxZ, points)
		local data = flat(2, minZ, maxZ)
		if type(points) == 'table' then
			for i = 1, #points do data[i + 2] = (tonumber(points[i]) or NAN) + 0.0 end
		end
		return host.colshape_create(KINDS.Polygon[1], data)
	end
	function DeleteColshape(id) host.colshape_delete(ref(id)) end
	function DoesColshapeExist(id) return host.colshape_kind(ref(id)) ~= 0 end
	function IsPointInsideColshape(id, x, y, z)
		if type(x) == 'vector3' then x, y, z = x.x, x.y, x.z end
		return host.colshape_contains(ref(id), tonumber(x) or NAN, tonumber(y) or NAN, tonumber(z) or 0.0)
	end
	function SetColshapeEntityType(id, entityType, on)
		entityType = math.tointeger(tonumber(entityType) or -1)
		if not entityType or entityType < 0 or entityType > 13 then return end
		host.colshape_detect(ref(id), entityType, on ~= nil and on ~= false and on ~= 0)
	end
	function IsColshapeEntityTypeSet(id, entityType)
		entityType = math.tointeger(tonumber(entityType) or -1)
		if not entityType or entityType < 0 or entityType > 13 then return false end
		return host.colshape_detects(ref(id), entityType)
	end
	function GetEntitiesInRadius(x, y, z, radius, entityType, _, models)
		entityType = int(entityType)
		if entityType ~= 1 and entityType ~= 2 then return {} end
		local found = host.entities_near(tonumber(x) or NAN, tonumber(y) or NAN, tonumber(z) or NAN, tonumber(radius) or NAN, entityType == 2)
		if type(models) ~= 'table' or next(models) == nil then return found end
		local wanted, out = {}, {}
		for _, model in pairs(models) do wanted[model] = true end
		for _, entity in ipairs(found) do
			local name = GetEntityModelNameHash and GetEntityModelNameHash(entity)
			if wanted[GetEntityModel(entity)] or name and wanted[name] then out[#out + 1] = entity end
		end
		return out
	end
end

-- ---- the rest ----------------------------------------------------------------------------------------
function FormatStackTrace() return debug.traceback('', 2) end
function DuplicateFunctionReference(ref) return ref end
function DeleteFunctionReference() end
function GetInstanceId() return 1 end
function GetGameBuildNumber() return host.game_build and host.game_build() or 0 end
if not IS_SERVER then
	function GetCurrentServerEndpoint() return host.server_endpoint and host.server_endpoint() end
	function SetDiscordAppId(id) host.discord_presence(0, id) end
	function SetRichPresence(text, state) host.discord_presence(1, text, state) end
	function SetDiscordRichPresenceAsset(key) host.discord_presence(2, key) end
	function SetDiscordRichPresenceAssetText(text) host.discord_presence(3, text) end
	function SetDiscordRichPresenceAssetSmall(key) host.discord_presence(4, key) end
	function SetDiscordRichPresenceAssetSmallText(text) host.discord_presence(5, text) end
	function SetDiscordRichPresenceAction(index, label, url)
		if index == 0 or index == 1 then host.discord_presence(6 + 2 * index, label, url) end
	end
end
-- The profiler (docs/CONSOLE.md): a scope of the script's own in the recording. One left open ends with its thread's turn.
function ProfilerIsRecording() return host.prof_on ~= nil and host.prof_on() end
function ProfilerEnterScope(name)
	if host.prof_on and host.prof_on() then host.prof_enter(tostring(name), true) end
end
function ProfilerExitScope()
	if host.prof_exit then host.prof_exit() end
end

-- GetGameName() says 'fivem' so that scripts that check it run as they are; this tells VI:MP apart.
function IsVimp() return true end

-- ---- CfxLua ------------------------------------------------------------------------------------------
-- The Lua is FiveM's (third_party/cfxlua): its syntax (+=, ?., `hash`, /* */, in-unpacking) and its
-- vectors, a type of their own (type(v) == 'vector3', #v, v.xy). The server's host (mlua) does not
-- know that type: it asks here for a vector's numbers. Count first; 5 is a quaternion (x, y, z, w).
local vec_count = { vector2 = 2, vector3 = 3, vector4 = 4, quat = 5 }
function __vimp_vecparts(v)
	local n = vec_count[type(v)]
	if not n then return 0 end
	if n == 2 then return 2, v.x, v.y end
	if n == 3 then return 3, v.x, v.y, v.z end
	return n, v.x, v.y, v.z, v.w
end
