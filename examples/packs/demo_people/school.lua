-- Whom the beekeepers' school won't teach (trainers/oak_school.json).

local M = {}

-- a line to refuse with, or nil to teach them
function M.refuse(texts, p)
  if p.hp * 2 < p.maxhp then return texts.swollen end
end

return M
