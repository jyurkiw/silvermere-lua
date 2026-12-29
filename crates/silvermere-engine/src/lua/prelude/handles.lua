-- The handles scripts hold: players, monsters, spells and items. A handle keeps only its id
-- (or number); its fields are read from the world at each access. Their methods are in
-- player.lua, monster.lua and pets.lua.
local op, P = ...
local rawget, setmetatable, tostring, type, error = rawget, setmetatable, tostring, type, error

local Player = {}
local player_mt = {
  __index = function(t, k)
    local m = Player[k]
    if m ~= nil then return m end
    return op('player_get', rawget(t, 'id'), k)
  end,
  __newindex = function() error('player fields are read-only; use the methods', 2) end,
  __eq = function(a, b) return rawget(a, 'id') == rawget(b, 'id') end,
  __tostring = function(t) return 'player ' .. tostring(rawget(t, 'id')) end,
}
local function player(id) return setmetatable({ id = id }, player_mt) end
sm.player = player
P.Player, P.player_mt, P.player = Player, player_mt, player

local Monster = {}
local monster_mt = {
  __index = function(t, k)
    local m = Monster[k]
    if m ~= nil then return m end
    return op('monster_get', rawget(t, 'id'), k)
  end,
  __newindex = function() error('monster fields are read-only; use the methods', 2) end,
  __eq = function(a, b) return rawget(a, 'id') == rawget(b, 'id') end,
  __tostring = function(t) return 'monster ' .. tostring(rawget(t, 'id')) end,
}
local function monster(id) return setmetatable({ id = id }, monster_mt) end
sm.monster = monster
P.Monster, P.monster_mt, P.monster = Monster, monster_mt, monster

local Spell = {}
local spell_mt = {
  __index = function(t, k)
    local m = Spell[k]
    if m ~= nil then return m end
    return op('spell_get', rawget(t, 'number'), k)
  end,
  __newindex = function() error('spell fields are read-only', 2) end,
}
function sm.spell(n)
  if type(n) ~= 'number' then error('sm.spell(number)', 2) end
  return setmetatable({ number = n }, spell_mt)
end

local Item = {}
local item_mt = {
  __index = function(t, k)
    local m = Item[k]
    if m ~= nil then return m end
    return op('item_get', rawget(t, 'number'), k)
  end,
  __newindex = function() error('item fields are read-only', 2) end,
  __eq = function(a, b) return rawget(a, 'number') == rawget(b, 'number') end,
  __tostring = function(t) return 'item ' .. tostring(rawget(t, 'number')) end,
}
function sm.item(n)
  if type(n) ~= 'number' then error('sm.item(number)', 2) end
  return setmetatable({ number = n }, item_mt)
end
function Item.has_tag(it, tag) return op('item_has_tag', rawget(it, 'number'), tag) end

-- a kind of monster, whether or not one is alive
local kind_mt = {
  __index = function(t, k) return op('kind_get', rawget(t, 'number'), k) end,
  __newindex = function() error('monster kind fields are read-only', 2) end,
  __eq = function(a, b) return rawget(a, 'number') == rawget(b, 'number') end,
  __tostring = function(t) return 'monster kind ' .. tostring(rawget(t, 'number')) end,
}
-- nil when the world has no such kind
function sm.monster_kind(n)
  if math.type(n) ~= 'integer' then error('sm.monster_kind(number)', 2) end
  if op('kind_get', n, 'number') == nil then return nil end
  return setmetatable({ number = n }, kind_mt)
end
-- the kinds a room with this `mongroup`, `minlevel` and `maxlevel` draws from, by number: -1 is
-- any group, and 0 no limit at that end
function sm.monster_pool(group, minlevel, maxlevel)
  for _, v in ipairs({ group or false, minlevel or false, maxlevel or false }) do
    if math.type(v) ~= 'integer' or v < -1 or v > 32767 then
      error('sm.monster_pool(group, minlevel, maxlevel): whole numbers', 2)
    end
  end
  return op('kind_pool', group, minlevel, maxlevel)
end

-- coins as scripts write them, { gold = 5, silver = 2 }: copper, silver, gold, platinum and
-- runic, as the ops take them. `usage` is the error, at the caller of the method.
local COINS = { copper = 1, silver = 2, gold = 3, platinum = 4, runic = 5 }
function P.coins(what, usage)
  local n = { 0, 0, 0, 0, 0 }
  for k, v in pairs(what) do
    local i = COINS[k]
    if i == nil or math.type(v) ~= 'integer' or v < 0 then error(usage, 3) end
    n[i] = v
  end
  return n[1], n[2], n[3], n[4], n[5]
end

function sm.players()
  local out = {}
  for i, id in ipairs(op('players')) do out[i] = player(id) end
  return out
end
