-- A player's session table (sm.session): what a script keeps for one login, dropped when
-- the player leaves (the engine calls `P.forget`).
local op, P = ...
local rawget, type = rawget, type

local sessions = {}
function sm.session(p)
  local id = type(p) == 'table' and rawget(p, 'id') or p
  local s = sessions[id]
  if not s then s = {} sessions[id] = s end
  return s
end
function P.forget(id) sessions[id] = nil end
