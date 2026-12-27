-- The old beekeeper's side of monsters/old_keeper.json: what isn't just data.

local M = {}

-- the stock sting his smoker is full of
M.BEES_IN_IT = sm.stock.spell('bee poison')

local GOLD = 5

-- his answer to HONEY, after he's said it. `texts` are the lines beside it in the JSON
function M.buy(texts, p)
  if p:take(sm.id.item('honeycomb')) == 0 then return end
  p:give{ gold = GOLD }
  p:tell(texts.paid:format(GOLD), 'yellow')
end

return M
