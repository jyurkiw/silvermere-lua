-- What the nursery does to people (areas/hollow_oak.json, which has its lines).

local M = {}

-- before somebody comes in: `false` or a line would keep them out. Monsters come and go
function M.wade_in(texts, _, who)
  if who.class == nil then return end
  for _, item in ipairs(who:carries()) do
    if item == sm.id.item('demo_monster:honeycomb') then
      return texts.smelt
    end
  end
end

-- every few seconds
function M.drip(texts, ctx)
  if math.random(10) == 1 then
    sm.room.tell(ctx.room.map, ctx.room.room, texts.drips[math.random(#texts.drips)], 'yellow')
  end
end

return M
