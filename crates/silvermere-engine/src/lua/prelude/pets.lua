-- Owned monsters (design/pets.md): the engine's part of pets. Who owns a monster, what it
-- fights, its display name and bonuses, cache pinning, and spawning one for a player.
local op, P = ...
local rawget, tostring, type, error = rawget, tostring, type, error
local Monster, Player, monster, player = P.Monster, P.Player, P.monster, P.player

function Monster.owner(m)
  local id = op('monster_owner', rawget(m, 'id'))
  if id == nil then return nil end
  return player(id)
end
function Monster.set_owner(m, p)
  if p ~= nil and type(p) ~= 'table' then error('m:set_owner(player or nil)', 2) end
  return op('set_owner', rawget(m, 'id'), p and rawget(p, 'id'))
end
function Monster.despawn(m, reason)
  return op('despawn', rawget(m, 'id'), reason ~= nil and tostring(reason) or nil)
end
-- { wild = true }: both are wild, and the script means them to fight. With exp = false too, a
-- kill between the two pays no player; with unseen = true it goes on with no player in the room
function Monster.attack(m, target, opts)
  if type(target) ~= 'table' or (opts ~= nil and type(opts) ~= 'table') then
    error('m:attack(monster, { wild = true, exp = false, unseen = true } or nil)', 2)
  end
  local wild = opts ~= nil and opts.wild == true
  if opts ~= nil and opts.exp == false and not wild then
    error("m:attack: exp = false goes with wild = true: a pet's kill is its owner's", 2)
  end
  if opts ~= nil and opts.unseen and not wild then
    error('m:attack: unseen = true goes with wild = true: a pet fights beside its owner', 2)
  end
  return op('monster_attack', rawget(m, 'id'), rawget(target, 'id'), wild, wild and opts.exp == false,
    wild and opts.unseen == true)
end
function Monster.stop(m) op('monster_attack', rawget(m, 'id'), nil) end
function Monster.anger(m, p)
  if type(p) ~= 'table' then error('m:anger(player)', 2) end
  return op('anger', rawget(m, 'id'), rawget(p, 'id'))
end
function Monster.target(m)
  local n = op('monster_target', rawget(m, 'id'))
  if n == nil then return nil end
  return monster(n)
end
function Monster.set_display_name(m, name)
  if name ~= nil and type(name) ~= 'string' then error('m:set_display_name(string or nil)', 2) end
  return op('set_display_name', rawget(m, 'id'), name)
end
local bonus_keys = { 'hp_pct', 'hp', 'damage_pct', 'damage', 'accuracy_pct', 'accuracy', 'ac_pct', 'ac' }
function Monster.set_bonus(m, b)
  if b ~= nil and type(b) ~= 'table' then error('m:set_bonus{ hp_pct, hp, damage_pct, damage, accuracy_pct, accuracy, ac_pct, ac }', 2) end
  local v = {}
  for i, k in ipairs(bonus_keys) do
    local n = b and b[k] or 0
    if math.type(n) ~= 'integer' then error('m:set_bonus: ' .. k .. ' must be a whole number', 2) end
    v[i] = n
  end
  return op('set_bonus', rawget(m, 'id'), table.unpack(v))
end
function Monster.bonus(m)
  local v = op('monster_bonus', rawget(m, 'id'))
  if v == nil then return nil end
  local out = {}
  for i, k in ipairs(bonus_keys) do out[k] = v[i] end
  return out
end
function Monster.pin(m) return op('pin', rawget(m, 'id'), true) end
function Monster.unpin(m) return op('pin', rawget(m, 'id'), false) end
function Monster.level_value(m) return op('monster_get', rawget(m, 'id'), 'level_value') end
function Player.pets(p)
  local out = {}
  for i, n in ipairs(op('player_pets', rawget(p, 'id'))) do out[i] = monster(n) end
  return out
end
function sm.spawn(spec)
  if type(spec) ~= 'table' or type(spec.monster) ~= 'number' or type(spec.owner) ~= 'table' then
    error('sm.spawn{ monster = number, owner = player, map = n, room = n, hp = n }', 2)
  end
  local n = op('spawn', spec.monster, rawget(spec.owner, 'id'), spec.map, spec.room, spec.hp)
  if n == nil then return nil end
  return monster(n)
end
