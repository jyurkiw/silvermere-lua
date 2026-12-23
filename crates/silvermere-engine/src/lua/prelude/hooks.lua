-- Engine hooks (sm.on), pack events (sm.event), the clock, the debug file and the blow
-- tiers. Every prelude file runs once, in the order api.rs lists them, with the op entry
-- and `P`, the table the prelude files share; scripts never see `P`.
local op, P = ...
local tostring, type, error = tostring, type, error

local hooks = {}
P.hooks = hooks
function sm.on(event, fn)
  if type(event) ~= 'string' or type(fn) ~= 'function' then
    error('sm.on(event, function)', 2)
  end
  local list = hooks[event]
  if not list then list = {} hooks[event] = list end
  list[#list + 1] = { fn = fn, file = sm.__file or '?' }
end

-- pack events (design/module-hooks.md): a pack declares an event at load and gets back the
-- function that fires it; other packs subscribe with sm.on('pack:name', fn)
local events, emitting = {}, 0
local MAX_EMIT_DEPTH = 8
local RETURNS = { none = true, first = true, edit = true }
function sm.event(spec)
  if sm.__file == nil then error('sm.event: declare events while the script loads', 2) end
  if type(spec) ~= 'table' or type(spec.name) ~= 'string' then
    error('sm.event{ name = ..., returns = ... }', 2)
  end
  local name = spec.name
  if not name:match('^[a-z][a-z0-9_]*$') or #name > 48 then
    error('sm.event: `' .. name .. '`: a name is lower-case letters, digits and _', 2)
  end
  local returns = spec.returns or 'none'
  if not RETURNS[returns] then
    error('sm.event: returns is none, first or edit, not `' .. tostring(returns) .. '`', 2)
  end
  local pack = sm.__file:match('^packs/([^/]+)/.') or 'scripts'
  local full = pack .. ':' .. name
  if events[full] then error('sm.event: `' .. full .. '` is declared twice', 2) end
  events[full] = { pack = pack, name = name, returns = returns, file = sm.__file }
  return function(...)
    local list = hooks[full]
    if not list or #list == 0 then return nil end
    if emitting >= MAX_EMIT_DEPTH then
      op('script_warn', sm.__file or '?', full .. ': events nested too deep; not fired')
      return nil
    end
    emitting = emitting + 1
    local answer
    for i = 1, #list do
      local entry = list[i]
      local ok, r = pcall(entry.fn, ...)
      if not ok then
        op('script_warn', entry.file, full .. ': ' .. tostring(r))
      elseif returns == 'first' and r ~= nil then
        answer = r
        break
      end
    end
    emitting = emitting - 1
    return answer
  end
end

-- the server's clock: Unix seconds, UTC
function sm.now() return op('now') end

-- the monsters that act (docs/scripting.md, Staying active): how many the list holds, and how
-- many of its places pinned ones have
function sm.monster_list()
  local size, pinned = op('monster_list')
  return { size = size, pinned = pinned }
end

-- a line in the server's own log, for the sysop
function sm.log(level, text)
  if type(level) ~= 'string' or text == nil then error("sm.log('info', 'warn' or 'error', text)", 2) end
  op('log', level, tostring(text))
end

-- a line for the server-side debug file `<pack>--<name>.log` ([scripts.debug]); false
-- when the sysop has it off
function sm.debug_write(name, line)
  return op('debug_write', name, tostring(line))
end

-- the declared pack events, sorted by name: every pack's, or only `pack`'s
function sm.events(pack)
  if pack ~= nil and type(pack) ~= 'string' then error('sm.events(pack or nil)', 2) end
  local out = {}
  for full, e in pairs(events) do
    if pack == nil or e.pack == pack then
      out[#out + 1] = { name = full, pack = e.pack, event = e.name, returns = e.returns }
    end
  end
  table.sort(out, function(a, b) return a.name < b.name end)
  return out
end

-- whether anything subscribes to `event` (a pack event or an engine one): cheap, for
-- skipping work nobody will see
function sm.listening(event)
  local list = hooks[event]
  return list ~= nil and #list > 0
end

-- the tier the script runs at: 'blow', 'action', 'event' or 'load'
function sm.tier() return op('script_tier') end
-- functions a blow's hooks hand over, run at the Action tier once the blow is over
-- (sm.__after_blow)
local after_blow = {}
function sm.after_blow(fn)
  if type(fn) ~= 'function' then error('sm.after_blow(function)', 2) end
  if op('script_tier') ~= 'blow' then
    error("sm.after_blow: only in a blow's hooks (sm.tier() == 'blow'); elsewhere, do it now", 2)
  end
  after_blow[#after_blow + 1] = fn
  op('after_blow')
end
function P.run_after_blow()
  local q = after_blow
  after_blow = {}
  local first
  for _, fn in ipairs(q) do
    local fine, err = pcall(fn)
    if not fine and first == nil then first = err end
  end
  if first ~= nil then error(first, 0) end
end
-- refuses what moves someone in a blow's hooks; `what` names the caller for the error,
-- which points at the script that called it (level 3)
function P.not_in_a_blow(what)
  if op('script_tier') == 'blow' then
    error(what .. ": not in a blow's hooks: hand it to sm.after_blow (commons.walk does)", 3)
  end
end
