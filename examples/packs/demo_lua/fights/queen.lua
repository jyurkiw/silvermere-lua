-- The queen bee. monsters/queen_bee.json says she's here; everything about her is in this file.

-- to the player and to the room; the game shares the lines of a dodge between the last two
sm.define.message{ id = 'queen_hits', texts = {
  '%s bears down on you for %d damage!', '%s bears down on %s for %s damage!', '' } }
sm.define.message{ id = 'queen_turned', texts = {
  '%s bears down on you, but your armor holds!', '%s bears down on %s%s, but their armor holds!',
  '%s bears down on you, but you dodge!' } }
sm.define.message{ id = 'queen_misses', texts = {
  '%s bears down on %s%s, who dodges!', '%s bears down on you and misses!',
  '%s bears down on %s%s and misses!' } }

sm.define.monster{
  id = 'queen_bee', name = 'queen bee', desc = 'She fills the end of the hall, and she\'s looking at you.',
  gender = 'she', alignment = 'chaotic evil', montype = 'Living',
  level = 6, exp = 90, maxhp = 160, energy = 1000, ac = 14, dr = 2, charmlvl = 999,
  attacks = { { pct = 100, accuracy = 55, min = 4, max = 11, energy = 500,
                hitmsg = sm.id.message('queen_hits'), missmsg = sm.id.message('queen_misses'),
                defmsg = sm.id.message('queen_turned') } },
}
local QUEEN, GUARD = sm.id.monster('queen_bee'), sm.id.monster('demo_monster:hive_guard')

local called = {}   -- the queens who have called already, by id

sm.on('struck', function(p, m)
  if m.number ~= QUEEN or called[m.id] or m.hp * 2 > m.maxhp then return end
  called[m.id] = true
  p:say_room('The queen screams, and the walls answer.', 'red')
  p:tell('The queen screams, and the walls answer.', 'red')
  for _ = 1, #sm.room.players(p.map, p.room) do
    sm.room.spawn(p.map, p.room, { monster = GUARD, no_delay = true, crowd = true })
  end
end)
