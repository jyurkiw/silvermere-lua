-- What happens in each stage of the swarm (events/oak_swarm.json has the stages, the clock
-- and the lines).

local events = sm.require('packs.events.events')

local M = {}

local MAP, BEE = sm.id.map('demo_zone:hollow_oak'), sm.id.monster('demo_monster:hive_guard')
local ROOTS = { map = MAP, room = sm.id.room('demo_zone:roots', MAP) }
local NEEDED, GOLD = 6, 2

function M.hum(texts, ev)
  ev.data.killed = 0
  ev:say(ROOTS, texts.warning, 'yellow')
end

local function bee()
  return sm.room.spawn(ROOTS.map, ROOTS.room, { monster = BEE, no_delay = true, crowd = true })
end

function M.rise(texts, ev)
  ev:say(ROOTS, texts.begins, 'red')
  bee()
end

function M.more()
  if #sm.room.monsters(ROOTS.map, ROOTS.room) < 3 then bee() end
end

function M.over(texts, ev, how)
  ev:say(ROOTS, how == 'won' and texts.won or texts.over, 'green')
  if how ~= 'won' then return end
  for _, r in ipairs(ev:ranks()) do
    if r.player then r.player:give{ gold = GOLD * r.points } end
  end
end

-- a hook of its own: it isn't a stage's block, so it's only here
sm.on('monster_loot', function(m, killer)
  local ev = events.running('oak_swarm')
  if not ev or ev.stage ~= 'swarming' or m.map ~= MAP or not killer then return end
  ev:credit(killer, 1)
  ev.data.killed = ev.data.killed + 1
  if ev.data.killed >= NEEDED then ev:finish('won') end
end)

return M
