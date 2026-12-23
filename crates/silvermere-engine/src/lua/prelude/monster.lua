-- A monster handle's methods (m:damage, m:walk, ...). Owning monsters is in pets.lua.
local op, P = ...
local rawget, type, error = rawget, type, error
local Monster, not_in_a_blow = P.Monster, P.not_in_a_blow

function Monster.knock_down(m, rounds) op('knock_down', rawget(m, 'id'), rounds or 1) end
function Monster.stun(m, rounds) op('stun', rawget(m, 'id'), rounds or 1) end
function Monster.damage(m, spec)
  if type(spec) == 'number' then spec = { amount = spec } end
  local by = spec.by
  if type(by) == 'table' then by = rawget(by, 'id') end
  return op('damage', rawget(m, 'id'), spec.amount or 0, spec.element, by, spec.armour and true or false)
end

function Monster.add_spell(m, spell, rounds, value)
  if math.type(spell) ~= 'integer' or math.type(rounds) ~= 'integer' or rounds < 1
    or (value ~= nil and math.type(value) ~= 'integer') then
    error('m:add_spell(spell number, rounds 1 or more, value or nil)', 2)
  end
  return op('monster_add_spell', rawget(m, 'id'), spell, rounds, value)
end
-- an ability's total on the monster (its record, items and the spells on it), and whether
-- it has it: m:ability('Spellcasting')
function Monster.ability(m, name)
  if type(name) ~= 'string' then error('m:ability(ability name)', 2) end
  return op('monster_ability', rawget(m, 'id'), name)
end
function Monster.resist(m, element) return op('monster_resist', rawget(m, 'id'), element) end

-- a walk through an exit, or the first of a list that works: ok and the way it went, or
-- false and why not (the last exit's refusal)
local walk_usage = "m:walk(direction or { direction, ... }, { forced = true, quiet = true, followers = false, any_area = true, any_map = true } or nil)"
function Monster.walk(m, dir, opts)
  local dirs = dir
  if type(dir) == 'string' then dirs = { dir } end
  if type(dirs) ~= 'table' then error(walk_usage, 2) end
  local list = {}
  for i, d in ipairs(dirs) do
    if type(d) ~= 'string' then error(walk_usage, 2) end
    list[i] = d
  end
  if opts ~= nil and type(opts) ~= 'table' then error(walk_usage, 2) end
  opts = opts or {}
  local followers = opts.followers
  if followers ~= nil and type(followers) ~= 'boolean' then error(walk_usage, 2) end
  not_in_a_blow('m:walk')
  return op('monster_walk', rawget(m, 'id'), table.concat(list, ' '),
    opts.forced and true or false, opts.quiet and true or false, followers, opts.any_area == true,
    opts.any_map == true)
end
-- a cast on purpose, as one from the monster's spell list: the spell's target kind decides
-- (itself, the player or monster given, or the room); `level` left out is the monster's, up
-- to 127. Returns whether it went off, and how it ended: 'applied', 'killed', 'resisted',
-- 'failed', 'nothing', 'not here' or 'gone'
local cast_usage = 'm:cast(spell number, player, monster or nil, level 0-127 or nil)'
function Monster.cast(m, spell, target, level)
  if math.type(spell) ~= 'integer' then error(cast_usage, 2) end
  if level ~= nil and math.type(level) ~= 'integer' then error(cast_usage, 2) end
  local who, at_monster
  if target ~= nil then
    local mt = getmetatable(target)
    if mt == P.monster_mt then
      at_monster = true
    elseif mt ~= P.player_mt then
      error(cast_usage, 2)
    end
    who = rawget(target, 'id')
  end
  not_in_a_blow('m:cast')
  return op('monster_cast', rawget(m, 'id'), spell, level, who, at_monster)
end
function Monster.heal(m, amount)
  if math.type(amount) ~= 'integer' or amount < 0 then error('m:heal(whole number, 0 or more)', 2) end
  return op('monster_heal', rawget(m, 'id'), amount)
end
-- an item number, or coins: m:drop{ gold = 5, silver = 2 }
function Monster.drop(m, what)
  if type(what) ~= 'table' then return op('drop_item', rawget(m, 'id'), what) end
  return op('drop_coins', rawget(m, 'id'),
    P.coins(what, 'm:drop{ copper/silver/gold/platinum/runic = whole number, 0 or more }'))
end
