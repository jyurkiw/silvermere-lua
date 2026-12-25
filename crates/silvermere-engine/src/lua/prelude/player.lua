-- A player handle's methods (p:tell, p:damage, p:walk, ...). Pets are in pets.lua.
local op, P = ...
local rawget, tostring, type, error = rawget, tostring, type, error
local Player, monster, player, not_in_a_blow = P.Player, P.monster, P.player, P.not_in_a_blow

-- p:tell(text, colour) or p:tell(text, { tag = 'dbg', colour = 'cyan' }): a tagged line
-- starts `[tag] ` exactly, for a client to match (design/debug-plan.md, E4)
function Player.tell(p, text, colour)
  text = tostring(text)
  if type(colour) == 'table' then
    local tag = colour.tag
    if tag ~= nil then
      if type(tag) ~= 'string' or not tag:match('^[a-z][a-z0-9_]*$') or #tag > 16 then
        error('tell: a tag is 1-16 lower-case letters, digits and _', 2)
      end
      text = '[' .. tag .. '] ' .. text
    end
    colour = colour.colour
  end
  op('tell', rawget(p, 'id'), text, colour)
end
function Player.wearing(p, location) return op('wearing', rawget(p, 'id'), location) end
function Player.carries(p) return op('carried', rawget(p, 'id')) end
-- whether the player's class, race, level and alignment let them use an item, as a shop's list says
function Player.can_use(p, item) return op('can_use_item', rawget(p, 'id'), item) end
-- an item's description, as LOOK shows it, wherever the item is
function Player.look_at(p, item) return op('look_at_item', rawget(p, 'id'), item) end
function Player.say_room(p, text, colour)
  op('say_room', rawget(p, 'id'), tostring(text), colour)
end

function Player.has_spell(p, n)
  if math.type(n) ~= 'integer' then error('p:has_spell(spell number)', 2) end
  return op('spell_rounds', rawget(p, 'id'), n)
end
-- the spellbook as SPELLS and POWERS list it: { spell, level, cost, short, name } each,
-- and whether the class is Kai
function Player.book(p)
  local rows, kai = op('book', rawget(p, 'id'))
  return rows, kai
end
-- damage from a script: { amount, element }; returns the damage dealt and whether they died
function Player.damage(p, spec)
  if type(spec) == 'number' then spec = { amount = spec } end
  if math.type(spec.amount) ~= 'integer' or spec.amount < 0 then
    error('p:damage{ amount = whole number, 0 or more, element = ... }', 2)
  end
  return op('player_damage', rawget(p, 'id'), spec.amount, spec.element)
end
function Player.resist(p, element) return op('player_resist', rawget(p, 'id'), element) end
function Player.end_spell(p, n)
  if math.type(n) ~= 'integer' then error('p:end_spell(spell number)', 2) end
  return op('end_player_spell', rawget(p, 'id'), n)
end
function Player.heal(p, amount)
  if math.type(amount) ~= 'integer' or amount < 0 then error('p:heal(whole number, 0 or more)', 2) end
  return op('player_heal', rawget(p, 'id'), amount)
end
-- a walk through an exit, as a typed move but made at once: ok and the way, or false and why
function Player.walk(p, dir)
  if type(dir) ~= 'string' then error('p:walk(direction)', 2) end
  not_in_a_blow('p:walk')
  return op('player_walk', rawget(p, 'id'), dir)
end
function Player.add_mana(p, amount)
  if math.type(amount) ~= 'integer' or amount < 0 then error('p:add_mana(whole number, 0 or more)', 2) end
  return op('add_mana', rawget(p, 'id'), amount)
end
-- takes mana (Kai) as a power's cost would: true if the player had that much, else false and
-- nothing is taken
function Player.spend_mana(p, amount)
  if math.type(amount) ~= 'integer' or amount < 0 then error('p:spend_mana(whole number, 0 or more)', 2) end
  return op('spend_mana', rawget(p, 'id'), amount)
end

-- an extra blow's or a counter's options, as the op takes them; errors point at the script
-- (level 3: through extra_blow or counter)
local function blow_opts(spec)
  spec = spec or {}
  local t = spec.target
  if type(t) == 'table' then t = rawget(t, 'id') end
  if spec.hit_chance ~= nil then
    error('hit_chance: a sure blow is commons.combat.extra_blow (the commons pack)', 3)
  end
  local v = spec.dealt_pct
  if v ~= nil and (math.type(v) ~= 'integer' or v < 0 or v > 100) then
    error('dealt_pct: a whole number from 0 to 100', 3)
  end
  return t, spec.weapon, spec.hit_pct or 0, spec.damage_pct or 0, spec.crit_add or 0,
    spec.dealt_pct or 0
end
function Player.extra_blow(p, spec)
  local outcome, damage, killed, critical = op('extra_blow', rawget(p, 'id'), blow_opts(spec))
  return { outcome = outcome, damage = damage, killed = killed, critical = critical }
end
-- the player attacks a monster in their room, as a typed ATTACK; whether they now fight one
function Player.attack(p, m)
  if type(m) ~= 'table' or getmetatable(m) ~= P.monster_mt then error('p:attack(monster)', 2) end
  return op('player_attack', rawget(p, 'id'), rawget(m, 'id'))
end
function Player.counter(p, spec) op('queue_counter', rawget(p, 'id'), blow_opts(spec)) end

function Player.monsters_here(p)
  local out = {}
  for i, n in ipairs(op('room_monsters', rawget(p, 'id'))) do out[i] = monster(n) end
  return out
end

-- standing changes a script makes to a character (Duck and Cover's resistance)
function Player.set_mod(p, name, value) op('set_mod', rawget(p, 'id'), name, value) end
function Player.mod(p, name) return op('get_mod', rawget(p, 'id'), name) end

-- the player's group as PARTY counts it, leader first; the player alone when not grouped
function Player.group(p)
  local out = {}
  for i, id in ipairs(op('player_group', rawget(p, 'id'))) do out[i] = player(id) end
  return out
end
-- an item number, or coins: p:give{ gold = 5, silver = 2 }
function Player.give(p, what)
  if type(what) ~= 'table' then return op('give_item', rawget(p, 'id'), what) end
  return op('give_coins', rawget(p, 'id'),
    P.coins(what, 'p:give{ copper/silver/gold/platinum/runic = whole number, 0 or more }'))
end
-- takes up to `count` copies (1 if left out) of an item the player carries: how many it took.
-- Or a price, as a shop takes it: p:take{ gold = 5 } is true and the coins handed over, or
-- false with nothing taken
function Player.take(p, item, count)
  if type(item) == 'table' then
    return op('take_coins', rawget(p, 'id'),
      P.coins(item, 'p:take{ copper/silver/gold/platinum/runic = whole number, 0 or more }'))
  end
  count = count or 1
  if math.type(item) ~= 'integer' or math.type(count) ~= 'integer' or count < 0 then
    error('p:take(item number, count: whole number, 0 or more)', 2)
  end
  return op('take_item', rawget(p, 'id'), item, count)
end
-- experience, as a kill gives it: the gain line, the gang's share and the training cap
function Player.add_exp(p, amount)
  if math.type(amount) ~= 'integer' or amount < 0 then error('p:add_exp(whole number, 0 or more)', 2) end
  return op('add_exp', rawget(p, 'id'), amount)
end
-- evil points, as an attack on somebody good costs, for something already done
function Player.add_evil(p, points)
  if math.type(points) ~= 'integer' or points < 0 or points > 300 then
    error('p:add_evil(whole number, 0 to 300)', 2)
  end
  return op('add_evil', rawget(p, 'id'), points)
end
