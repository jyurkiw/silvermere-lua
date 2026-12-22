-- Loot tables (sm.loot): { weight, item = n, limited = true, otherwise = n } or
-- { weight, nothing = true }.
local op, P = ...
local rawget, tostring, type, error = rawget, tostring, type, error

local tables = {}
sm.loot = {}
function sm.loot.table(name, entries)
  if type(name) ~= 'string' or type(entries) ~= 'table' or #entries == 0 then
    error('sm.loot.table("name", { { weight, item = n }, ... })', 2)
  end
  local total = 0
  for i, e in ipairs(entries) do
    local w = e[1]
    if type(w) ~= 'number' or w < 0 or math.type(w) ~= 'integer' then
      error('sm.loot.table "' .. name .. '": entry ' .. i .. ' needs a whole-number weight first', 2)
    end
    if not e.nothing and type(e.item) ~= 'number' then
      error('sm.loot.table "' .. name .. '": entry ' .. i .. ' needs item = number or nothing = true', 2)
    end
    total = total + w
  end
  if total <= 0 then error('sm.loot.table "' .. name .. '": the weights add up to 0', 2) end
  tables[name] = { entries = entries, total = total }
end
-- the entry a roll picks
function sm.loot.roll(name)
  local t = tables[name]
  if not t then error('no loot table "' .. tostring(name) .. '"', 2) end
  local r = math.random(1, t.total)
  for _, e in ipairs(t.entries) do
    r = r - e[1]
    if r <= 0 then return e end
  end
  return t.entries[#t.entries]
end
-- the item an entry gives: a limited item with no copy free falls to `otherwise`
local function pick(e)
  if e.nothing then return nil end
  local item = e.item
  if e.limited and not op('item_available', item) then item = e.otherwise end
  return item
end
-- rolls `name` for a player: the item (to their pack, or the floor when it's full), or nil
function sm.loot.give(p, name)
  local item = pick(sm.loot.roll(name))
  if item == nil then return nil end
  local where = op('give_item', rawget(p, 'id'), item)
  if where == 'none' then return nil end
  return item, where
end
-- rolls `name` and leaves the item where the monster is
function sm.loot.drop(m, name)
  local item = pick(sm.loot.roll(name))
  if item == nil then return nil end
  if op('drop_item', rawget(m, 'id'), item) then return item end
  return nil
end
