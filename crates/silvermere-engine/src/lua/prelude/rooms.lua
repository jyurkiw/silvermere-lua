-- Rooms by map and room number (sm.room; design/rooms.md), and room hooks (sm.room.on, and
-- `on` in sm.define.room). The engine fills `room_types` and reads `room_hooks` from `P`.
local op, P = ...
local rawget, tostring, type, error = rawget, tostring, type, error
local player, monster, player_mt, monster_mt = P.player, P.monster, P.player_mt, P.monster_mt

sm.room = {}
local function room_key(map, room, usage)
  if math.type(map) ~= 'integer' or math.type(room) ~= 'integer' then error(usage, 3) end
end
function sm.room.players(map, room)
  room_key(map, room, 'sm.room.players(map, room)')
  local out = {}
  for i, id in ipairs(op('room_players', map, room)) do out[i] = player(id) end
  return out
end
-- the wild monsters: pets are their owners', not the room's
function sm.room.monsters(map, room)
  room_key(map, room, 'sm.room.monsters(map, room)')
  local out = {}
  for i, n in ipairs(op('room_wild_monsters', map, room)) do out[i] = monster(n) end
  return out
end
local spawn_usage = 'sm.room.spawn(map, room, { group = n, minlevel = n, maxlevel = n, no_delay = true, crowd = true } or { monster = n })'
function sm.room.spawn(map, room, spec)
  room_key(map, room, spawn_usage)
  if type(spec) ~= 'table' then error(spawn_usage, 2) end
  for _, k in ipairs({ 'group', 'minlevel', 'maxlevel', 'monster' }) do
    if spec[k] ~= nil and math.type(spec[k]) ~= 'integer' then
      error('sm.room.spawn: ' .. k .. ' must be a whole number', 2)
    end
  end
  if (spec.monster or 0) == 0 and (spec.maxlevel or 0) <= 0 then
    error('sm.room.spawn: give monster = n, or a level band with maxlevel above 0', 2)
  end
  local n = op('room_spawn', map, room, spec.group or -1, spec.minlevel or 0, spec.maxlevel or 0,
               spec.monster or 0, spec.no_delay and true or false,
               spec.crowd and true or false)
  if n == nil then return nil end
  return monster(n)
end
function sm.room.cast(map, room, spell, target)
  local usage = 'sm.room.cast(map, room, spell number, player or monster)'
  room_key(map, room, usage)
  if math.type(spell) ~= 'integer' or type(target) ~= 'table' then error(usage, 2) end
  local mt = getmetatable(target)
  local kind = (mt == player_mt and 'player') or (mt == monster_mt and 'monster') or nil
  if kind == nil then error(usage, 2) end
  return op('room_cast', map, room, spell, kind, rawget(target, 'id'))
end

-- the room's exits as they are now, by direction name
function sm.room.exits(map, room)
  room_key(map, room, 'sm.room.exits(map, room)')
  return op('room_exits', map, room)
end
-- the room's flags by name, each true or false: protected, patrol, owned, specalive,
-- cleanup, entryspell, ganghouse (an empty table for no such room)
function sm.room.flags(map, room)
  room_key(map, room, 'sm.room.flags(map, room)')
  return op('room_flags', map, room)
end
-- what lies in the room, a list of { item, count, uses }: in view, and hidden (with `found`,
-- whether a search has turned that one up). Looking finds nothing for anybody.
function sm.room.items(map, room)
  room_key(map, room, 'sm.room.items(map, room)')
  return op('room_items', map, room, false)
end
function sm.room.hidden_items(map, room)
  room_key(map, room, 'sm.room.hidden_items(map, room)')
  return op('room_items', map, room, true)
end
-- the coins there: { copper, silver, gold, platinum, runic }, 0 for none
function sm.room.coins(map, room)
  room_key(map, room, 'sm.room.coins(map, room)')
  return op('room_coins', map, room, false)
end
function sm.room.hidden_coins(map, room)
  room_key(map, room, 'sm.room.hidden_coins(map, room)')
  return op('room_coins', map, room, true)
end
-- puts an item in the room, or takes one away, with nothing said: how many were left, or
-- taken
local function moves(usage, map, room, item, opts)
  room_key(map, room, usage)
  opts = opts == nil and {} or opts
  if math.type(item) ~= 'integer' or type(opts) ~= 'table' then error(usage, 3) end
  local count = opts.count == nil and 1 or opts.count
  if math.type(count) ~= 'integer' or count < 1 or count > 100 then
    error(usage .. ': count is a whole number from 1 to 100', 3)
  end
  if opts.uses ~= nil and (math.type(opts.uses) ~= 'integer' or opts.uses < 1) then
    error(usage .. ': uses is a whole number above 0', 3)
  end
  return opts.hidden and true or false, count, opts.uses
end
function sm.room.drop(map, room, item, opts)
  local hidden, count, uses = moves('sm.room.drop(map, room, item number, { hidden = true, count = n, uses = n })', map, room, item, opts)
  return op('room_drop', map, room, item, hidden, count, uses)
end
function sm.room.take(map, room, item, opts)
  local hidden, count = moves('sm.room.take(map, room, item number, { hidden = true, count = n })', map, room, item, opts)
  return op('room_take', map, room, item, hidden, count)
end
-- no fighting in the room (true), or fighting in a protected one (false), until it's set
-- again or the server restarts; nil: as the room's own flag says
function sm.room.set_protected(map, room, on)
  local usage = 'sm.room.set_protected(map, room, true, false or nil)'
  room_key(map, room, usage)
  if on ~= nil and type(on) ~= 'boolean' then error(usage, 2) end
  return op('room_protect', map, room, on)
end
sm.room.directions = { 'north', 'south', 'east', 'west', 'northeast', 'northwest',
                       'southeast', 'southwest', 'up', 'down' }
-- a line to everyone in a room, but those left out (`except`: a player, or a list of two)
function sm.room.tell(map, room, text, colour, opts)
  local usage = 'sm.room.tell(map, room, text, colour or nil, { except = player or { player, player } } or nil)'
  room_key(map, room, usage)
  if text == nil then error(usage, 2) end
  local except = opts and opts.except
  local a, b
  if type(except) == 'table' and getmetatable(except) == player_mt then
    a = rawget(except, 'id')
  elseif type(except) == 'table' then
    if #except > 2 then error('sm.room.tell: except leaves out at most two players', 2) end
    a = except[1] and rawget(except[1], 'id')
    b = except[2] and rawget(except[2], 'id')
  elseif except ~= nil then
    error(usage, 2)
  end
  op('room_tell', map, room, tostring(text), colour, a, b)
end

-- a player to the room, as a teleport takes him: true when he went
function sm.room.move(map, room, p)
  local usage = 'sm.room.move(map, room, player)'
  room_key(map, room, usage)
  if type(p) ~= 'table' or getmetatable(p) ~= player_mt then error(usage, 2) end
  return op('room_move', map, room, rawget(p, 'id'))
end

-- room hooks, filed by event and map: the engine looks a room's map up and checks the rest
local room_hooks = {}
local room_types = {}  -- the room type names, lower case; the engine fills it
P.room_hooks, P.room_types = room_hooks, room_types
local room_events = { before_enter = true, after_enter = true, before_exit = true,
                      after_exit = true, tick = true, before_spawn = true }
local on_usage = 'sm.room.on(event, { map = n or maps = { n, ... }, rooms = { n, ... }, room_type = name, who = "player" or "monster" }, function)'
function sm.room.on(event, filter, fn)
  if not room_events[event] then
    error('sm.room.on: the events are before_enter, after_enter, before_exit, after_exit, tick and before_spawn', 2)
  end
  if type(filter) ~= 'table' or type(fn) ~= 'function' then error(on_usage, 2) end
  local maps = {}
  if filter.map ~= nil then
    if math.type(filter.map) ~= 'integer' then error('sm.room.on: map is a map number', 2) end
    maps[1] = filter.map
  end
  if filter.maps ~= nil then
    if type(filter.maps) ~= 'table' then error('sm.room.on: maps is a list of map numbers', 2) end
    for _, m in ipairs(filter.maps) do
      if math.type(m) ~= 'integer' then error('sm.room.on: maps is a list of map numbers', 2) end
      maps[#maps + 1] = m
    end
  end
  if #maps == 0 then error('sm.room.on: name the map (map = n) or maps (maps = { n, ... })', 2) end
  local rooms = nil
  if filter.rooms ~= nil then
    if type(filter.rooms) ~= 'table' then error('sm.room.on: rooms is a list of room numbers', 2) end
    rooms = {}
    for _, r in ipairs(filter.rooms) do
      if math.type(r) ~= 'integer' then error('sm.room.on: rooms is a list of room numbers', 2) end
      rooms[r] = true
    end
  end
  local room_type = filter.room_type
  if room_type ~= nil and (type(room_type) ~= 'string' or not room_types[room_type:lower()]) then
    error('sm.room.on: no room type "' .. tostring(room_type) .. '"', 2)
  end
  local who = filter.who
  if who ~= nil and who ~= 'player' and who ~= 'monster' then
    error('sm.room.on: who is "player" or "monster"', 2)
  end
  local entry = { fn = fn, file = sm.__file or '?', rooms = rooms, room_type = room_type, who = who }
  local by_map = room_hooks[event]
  if not by_map then by_map = {} room_hooks[event] = by_map end
  for _, m in ipairs(maps) do
    local list = by_map[m]
    if not list then list = {} by_map[m] = list end
    list[#list + 1] = entry
  end
end
-- a room's own hooks (`on = { ... }` in its definition) are hooks on that room
if sm.define and sm.define.room then
  local define_room = sm.define.room
  sm.define.room = function(t)
    define_room(t)
    if type(t) == 'table' and type(t.on) == 'table' then
      -- the room changed, or the new room's number on its map
      local map, room
      if type(t.change) == 'table' then
        map, room = t.change.map, t.change.room
      elseif t.id ~= nil then
        map, room = t.map, sm.id.room(t.id, t.map)
      end
      for event, fn in pairs(t.on) do
        sm.room.on(event, { map = map, rooms = { room } }, fn)
      end
    end
    -- and an exit's own (`exits = { east = { to = ..., on = { ... } } }`) are hooks on that exit
    if type(t) == 'table' and type(t.exits) == 'table' then
      for dir, exit in pairs(t.exits) do
        if type(exit) == 'table' and type(exit.on) == 'table' then
          local map, room
          if type(t.change) == 'table' then
            map, room = t.change.map, t.change.room
          elseif t.id ~= nil then
            map, room = t.map, sm.id.room(t.id, t.map)
          end
          for event, fn in pairs(exit.on) do
            sm.exit.on(event, { map = map, room = room, dir = dir }, fn)
          end
        end
      end
    end
  end
end
