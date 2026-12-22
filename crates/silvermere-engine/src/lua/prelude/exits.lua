-- Exit hooks (sm.exit.on, and `on` beside an exit's settings in sm.define.room;
-- design/exit-scripts.md). The engine reads `exit_hooks` from `P`.
local op, P = ...
local tostring, type, error = tostring, type, error

sm.exit = {}
-- filed by event, map, room and the direction's number, as the engine looks them up
local exit_hooks = {}
P.exit_hooks = exit_hooks
local events = { before_search = true, found = true, before_pass = true, after_pass = true,
                 before_open = true, unlocked = true, opened = true, closed = true,
                 locked = true, hidden = true }
local codes = { north = 0, south = 1, east = 2, west = 3, northeast = 4, northwest = 5,
                southeast = 6, southwest = 7, up = 8, down = 9,
                n = 0, s = 1, e = 2, w = 3, ne = 4, nw = 5, se = 6, sw = 7, u = 8, d = 9 }
local usage = "sm.exit.on(event, { map = n, room = n, dir = 'north' }, function)"
function sm.exit.on(event, exit, fn)
  if not events[event] then
    error('sm.exit.on: the events are before_search, found, before_pass, after_pass, before_open, unlocked, opened, closed, locked and hidden', 2)
  end
  if type(exit) ~= 'table' or type(fn) ~= 'function' then error(usage, 2) end
  if math.type(exit.map) ~= 'integer' or math.type(exit.room) ~= 'integer' then
    error('sm.exit.on: map and room are numbers (sm.id.map, sm.id.room): ' .. usage, 2)
  end
  local code = type(exit.dir) == 'string' and codes[exit.dir:lower()] or nil
  if code == nil then
    error('sm.exit.on: dir is a direction, not ' .. tostring(exit.dir) .. ': ' .. usage, 2)
  end
  local t = exit_hooks
  for _, k in ipairs({ event, exit.map, exit.room, code }) do
    local nxt = t[k]
    if not nxt then nxt = {} t[k] = nxt end
    t = nxt
  end
  t[#t + 1] = { fn = fn, file = sm.__file or '?' }
end
