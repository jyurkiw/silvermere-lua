-- Giving out quests/stings.json and paying for it. The counter's lines are beside her answer in
-- monsters/bee_counter.json.

local quests = sm.require('packs.quest_tracker.tracker').for_pack('demo_quest')

local M = {}

local EXP = 200

function M.ask(texts, p)
  local state = quests.state(p, 'stings')
  if state == nil then
    quests.start(p, 'stings')
    p:tell(texts.given)
  elseif state == 'complete' then
    p:tell(texts.again)
  elseif quests.done(p, 'stings') then
    quests.finish(p, 'stings')
    p:add_exp(EXP)
    p:tell(texts.paid)
  else
    p:tell(texts.not_yet)
  end
end

return M
