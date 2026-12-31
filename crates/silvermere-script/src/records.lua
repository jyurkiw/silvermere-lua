-- Defines the records of one JSON file (load.rs). It runs under that file's name, so what it
-- defines is the file's pack's. `list` is { { what, fields }, ... }.
local list, pack = ...

local function from_lua(v)
  local from = v['$lua']
  local got = sm.require(from.file)
  for _, name in ipairs(from.fields) do
    got = type(got) == 'table' and got[name] or nil
  end
  if got == nil or (v['$function'] and type(got) ~= 'function') then
    error(('"lua": "%s": %s.lua %s'):format(from.text, (from.file:gsub('^packs%.[^.]+%.', ''):gsub('%.', '/')),
      got == nil and 'returns nothing by that name' or 'has a ' .. type(got) .. ' there, not a function'), 0)
  end
  -- a block's lines come first, before what the game calls it with
  local texts = v['$texts']
  if texts and next(texts) then
    return function(...) return got(texts, ...) end
  end
  return got
end

-- clauses' names are shared by every pack
local function clause(name) return pack:gsub('-', '_') .. '_' .. name end

local function value(v)
  if type(v) ~= 'table' then return v end
  local id, room, join = v['$id'], v['$room'], v['$join']
  if v['$lua'] then return from_lua(v) end
  if v['$clause'] then return clause(v['$clause']) end
  if id then return sm.id[id[1]](id[2]) end
  if room then return sm.id.room(room[2], sm.id.map(room[1])) end
  if join then
    local parts = {}
    for i, p in ipairs(join) do parts[i] = value(p) end
    return table.concat(parts)
  end
  local out = {}
  for k, x in pairs(v) do out[k] = value(x) end
  return out
end

-- when a spell's block is this spell's to run
local OWN = {
  cast_done = function(n, _, _, spell) return spell == n end,
  struck = function(n, p) return p:has_spell(n) ~= nil end,
}

local other = {}

function other.event(def) sm.require('packs.events.events').define(def) end

function other.quest(def) sm.require('packs.quest_tracker.tracker').for_pack(pack).define(def) end

-- a race's or a class's help page: the library lays it out
function other.help_page(def)
  local page = sm.require('packs.help_format.help_format').page
  if not page then error('this `help_format` is too old for `page`: update it', 0) end
  sm.define.help{ words = def.words, text = page(def) }
end

-- what lives in a room, and its own commands: a library's to run, once the room is made
for _, what in ipairs{ 'arena', 'den', 'lair', 'room_commands' } do
  other[what] = function(def)
    local make = sm.require('packs.commons.areas')[what]
    if not make then error(('this `commons` is too old for `%s`: update it'):format(what), 0) end
    make(def)
  end
end

function other.hook(h)
  local own = OWN[h.event]
  sm.on(h.event, function(...)
    if own(h.spell, ...) then return h.run(...) end
  end)
end

function other.clause(c) sm.clause(c.name, c.run) end

-- A record its Lua file defines. Naming it is enough for those the server numbers: the load
-- stops if nothing by the end has defined it.
function other.stub(s)
  if s.what == 'event' then
    for _, e in ipairs(sm.require('packs.events.events').list()) do
      if e.id == s.id then return end
    end
    error(('its Lua file defines no event `%s`'):format(s.id), 0)
  elseif s.what then
    -- a call of its own, not the last thing done: the pack is told from the function calling
    local _ = sm.id[s.what](s.id)
  end
end

return function()
  for _, d in ipairs(list) do
    local fields = value(d.fields)
    local define = other[d.what] or sm.define[d.what]
    define(fields)
  end
end
