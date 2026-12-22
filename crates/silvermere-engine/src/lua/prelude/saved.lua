-- Saved values (sm.saved, sm.saved_world; design/script-store.md) and a pack's stores
-- (sm.store; docs/pack-tables.md#stores).
local op, P = ...
local rawget, setmetatable, tostring, type, error = rawget, setmetatable, tostring, type, error

-- saved values, kept with the character across logoffs: strings, numbers, booleans and
-- tables of them (design/script-store.md). Reading gives a copy; assigning saves.
local SAVED_ID, SAVED_PACK = {}, {}
local saved_methods = {}
function saved_methods.update(t, k, fn)
  local v = fn(t[k])
  t[k] = v
  return v
end
function saved_methods.keys(t)
  return op('saved_keys', rawget(t, SAVED_ID), rawget(t, SAVED_PACK))
end
local saved_mt = {
  __index = function(t, k)
    local m = saved_methods[k]
    if m ~= nil then return m end
    return op('saved_get', rawget(t, SAVED_ID), tostring(k), nil, rawget(t, SAVED_PACK))
  end,
  __newindex = function(t, k, v)
    if saved_methods[k] ~= nil then
      error("sm.saved: '" .. k .. "' is a method, so it can't be a key", 2)
    end
    op('saved_set', rawget(t, SAVED_ID), tostring(k), v, rawget(t, SAVED_PACK))
  end,
}
function sm.saved(p, pack)
  local id = type(p) == 'table' and rawget(p, 'id') or p
  return setmetatable({ [SAVED_ID] = id, [SAVED_PACK] = pack }, saved_mt)
end

-- values for the whole world: the same, with no character
local world_methods = {}
function world_methods.update(t, k, fn)
  local v = fn(t[k])
  t[k] = v
  return v
end
function world_methods.keys(t)
  return op('saved_world_keys', rawget(t, SAVED_PACK))
end
local world_mt = {
  __index = function(t, k)
    local m = world_methods[k]
    if m ~= nil then return m end
    return op('saved_world_get', tostring(k), nil, rawget(t, SAVED_PACK))
  end,
  __newindex = function(t, k, v)
    if world_methods[k] ~= nil then
      error("sm.saved_world: '" .. k .. "' is a method, so it can't be a key", 2)
    end
    op('saved_world_set', tostring(k), v, rawget(t, SAVED_PACK))
  end,
}
function sm.saved_world(pack)
  return setmetatable({ [SAVED_PACK] = pack }, world_mt)
end

-- a pack's stores: its pack tables, held in memory (docs/pack-tables.md#stores). Rows are
-- copies; put saves. A character-level store takes the player first.
local STORE = {}
local store_methods = {}
function store_methods.get(s, ...) return op('store_get', rawget(s, STORE), ...) end
function store_methods.put(s, ...) return op('store_put', rawget(s, STORE), ...) end
function store_methods.delete(s, ...) return op('store_delete', rawget(s, STORE), ...) end
-- the rows as they were when the server started, for a pack that builds its definitions from
-- them; the same list all run long
function store_methods.at_start(s) return sm.__rows_at_start(rawget(s, STORE)) end
function store_methods.rows(s, ...)
  local list = op('store_rows', rawget(s, STORE), ...)
  local i = 0
  return function()
    i = i + 1
    local e = list[i]
    if e ~= nil then return e[1], e[2] end
  end
end
local store_mt = {
  __index = store_methods,
  __newindex = function() error('sm.store: change rows with put', 2) end,
}
function sm.store(name)
  if type(name) ~= 'string' or not name:match('^[%l][%l%d_]*$') then
    error('sm.store("name"): a store named in [data.stores]', 2)
  end
  return setmetatable({ [STORE] = name }, store_mt)
end
