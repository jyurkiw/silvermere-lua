-- Script commands (sm.command) and the clauses a text script's `lua <name>` runs
-- (sm.clause). The engine reads both lists from `P`.
local op, P = ...
local type, error = type, error

local commands = {}
P.commands = commands
function sm.command(spec)
  if type(spec) ~= 'table' or type(spec.word) ~= 'string' or type(spec.run) ~= 'function' then
    error('sm.command{ word = "name", run = function(player, words, rest) ... end }', 2)
  end
  if spec.allow ~= nil and type(spec.allow) ~= 'function' then
    error('sm.command: allow is a function(player) returning true or false', 2)
  end
  local word = spec.word:lower()
  if not word:match('^[%a/#][%w_]*$') then
    error('sm.command: a word is letters and digits, after a letter, / or #', 2)
  end
  local min = spec.min or #word
  if type(min) ~= 'number' or min < 1 or min > #word then
    error('sm.command: min is 1 to the length of the word', 2)
  end
  commands[#commands + 1] = { word = word, min = min, run = spec.run, allow = spec.allow,
                              file = sm.__file or '?' }
end
function P.run_command(i, p, words, rest)
  local c = commands[i]
  if c == nil then return false end
  if c.allow ~= nil and not c.allow(p) then return false end
  return c.run(p, words, rest) ~= false
end

-- clauses a text script's `lua <name>` runs
local clauses = {}
P.clauses = clauses
function sm.clause(name, fn)
  if type(name) ~= 'string' or not name:match('^[%w_%.]+$') or type(fn) ~= 'function' then
    error('sm.clause("name", function(player) ... end)', 2)
  end
  if clauses[name] then error('sm.clause: "' .. name .. '" is registered twice', 2) end
  clauses[name] = { fn = fn, file = sm.__file or '?' }
end
