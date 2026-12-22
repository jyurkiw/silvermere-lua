-- A trainer's `refuse` (sm.define.trainer): TRAIN asks it first, and a string it returns is
-- told to the player and the training refused (a trainer a quest unlocks). It's filed as a
-- hook under 'trainer_refuses:<shop number>', which the engine fires
-- (lua::trainer_refusal).
local op, P = ...
local type = type
local hooks = P.hooks

if sm.define and sm.define.trainer then
  local define_trainer = sm.define.trainer
  sm.define.trainer = function(t)
    local n = define_trainer(t)
    if type(t) == 'table' and type(t.refuse) == 'function' then
      local event = 'trainer_refuses:' .. n
      local list = hooks[event]
      if not list then list = {} hooks[event] = list end
      list[#list + 1] = { fn = t.refuse, file = sm.__file or '?' }
    end
    return n
  end
end
