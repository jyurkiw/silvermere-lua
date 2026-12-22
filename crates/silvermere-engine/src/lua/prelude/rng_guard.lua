-- RNG_guard: a pack asks, at load, for scripts' own random stream
-- (design/script-library.md). The engine says whether it's built in (`P.guard_built`)
-- before the scripts load, and reads what was asked for (`P.guard_asked`) after.
local op, P = ...
local type, error = type, error

local guard = { loading = true, built = false, asked = nil }
function sm.rng_guard(opts)
  local usage = 'sm.rng_guard({ seed = n } or nil), at load'
  if not guard.loading then error('sm.rng_guard: only while the scripts load', 2) end
  if opts ~= nil and type(opts) ~= 'table' then error(usage, 2) end
  local seed = opts and opts.seed
  if seed ~= nil and math.type(seed) ~= 'integer' then error(usage, 2) end
  if not guard.built then return false end
  guard.asked = { seed = seed }
  return true
end
-- the engine's side: before loading, whether the server has RNG_guard built in; after,
-- what was asked for (nil, or { seed = n or nil })
function P.guard_built(b) guard.built = b end
function P.guard_asked()
  guard.loading = false
  return guard.asked
end
