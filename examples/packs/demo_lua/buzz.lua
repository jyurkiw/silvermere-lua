-- BUZZ, for people who want to. scripts/buzz.json says it's here.

sm.command{ word = 'buzz', run = function(p)
  p:tell('You buzz.')
  p:say_room(p.name .. ' buzzes.')
end }
