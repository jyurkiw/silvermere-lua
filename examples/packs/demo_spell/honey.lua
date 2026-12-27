-- What honeyed edge does (spells/honeyed_edge.json). The spell's numbers are there, and every
-- line anybody sees: a block with `texts` is called with them first.

local M = {}

local BEE_PCT, STING = 25, { 1, 4 }

-- after a cast of it. `r.outcome` is 'success' or 'failed'
function M.poured(texts, p, _, _, r)
  if r.outcome == 'success' then p:tell(texts.coated, 'yellow') end
end

-- after a blow lands, while the spell is on the player
function M.stuck(texts, p, m)
  if math.random(100) > BEE_PCT then return end
  local name = m.name
  local dealt = m:damage{ amount = math.random(STING[1], STING[2]), by = p }
  p:tell(texts.stung:format(name, dealt), 'yellow')
end

return M
