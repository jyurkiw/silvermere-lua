# Scripts on exits and doors

A pack can put a script on a room: `on = { after_enter = ... }` in its definition, or
`sm.room.on`. This adds the same for an exit, of any type: a plain way, a door, a gate, a key
exit, a hidden one.

**Status: built** (`lua/exits.rs`; documented in [docs/scripting.md](../docs/scripting.md#exit-hooks)). The corn maze in silvermere-modules
(`zones/old_trade_road/design/corn_maze.md`) is the first user.

## What a pack writes

In a room's definition, beside the exit's other settings:

```lua
sm.define.room{ id = 'maze_9_12', map = MAP, name = 'Corn Maze', desc = '...',
  exits = {
    east = { to = 'maze_10_12', type = 'hidden', search = true, on = {
      before_search = function(ctx, p) if not used(ctx) then return false end end,
      before_pass = function(ctx, who) if is_bull(who) then return true end end,
    } },
  } }
```

Or for an exit defined elsewhere, a stock one included:

```lua
sm.exit.on('unlocked', { map = 18, room = HEART_DOOR, dir = 'north' }, function(ctx, p) ... end)
```

## The events

`ctx` has `event`, `room` and `to` (each `{ map, room }`), `dir`, `kind` (the exit's type) and
`how`. `who` is a player's or a monster's handle, or nil.

| Event | When | What it may return |
|---|---|---|
| `before_search` | a player searches that way, before the roll | `false`: nothing is found, with the usual line. `true`: found, with no roll. nil: the usual roll |
| `found` | the exit was found | - |
| `before_pass` | a player or a monster is about to go through | `false`: refused; for a player, a string refuses with that line. `true`: a monster may use an exit of a type monsters otherwise can't. nil: the usual rules |
| `after_pass` | they went through | - |
| `before_open` | someone tries to open, pick, bash or unlock it; `ctx.how` says which | `false` or a string refuses |
| `unlocked`, `opened` | it was; `ctx.how` is `'key'`, `'pick'`, `'bash'`, `'open'` or `'action'` (a stock room script) | - |
| `closed`, `locked` | by a player or by its timer (`ctx.how == 'timer'`) | - |
| `hidden` | a found exit hid itself again | - |

## Rules

- **Nothing changes without a script.** An exit with no hooks takes the path it takes today.
- **`true` from `before_pass` is only for monsters,** and only passes over the exit's type. A
  locked door stays locked, a held monster stays held, and the room beyond must still have space.
  A player can't be let through a locked door this way.
- **One side each.** An exit is the way out of one room. A door seen from both rooms has two
  exits, and a script on one side hears only that side. When unlocking one side unlocks the other,
  each side's hooks run.
- **Several hooks:** any refusal wins, as with a room's `before_enter`.
- **Order:** the room's `before_exit`, the exit's `before_pass`, the exit's own checks, the next
  room's `before_enter`.
- **Tier:** Action, as the room's hooks. The after-events run at the end of the event, as
  `after_enter` does.
- **State is the script's own.** The hooks are functions from the pack's files, so they're there
  again after a restart. What they remember isn't, unless the pack stores it.

## Where it goes in the engine

| Event | Where |
|---|---|
| searching | `movement/search.rs`, before the roll in `search_for_hidden_exits` |
| players passing | `movement/move_user.rs`, beside `before_walk_out` |
| monsters passing | `monsters/move_monster.rs`, `through_exit` |
| doors and keys | `movement/doors.rs`, `items/use_item.rs` (`use_key`), `scripts/actions.rs` |
| timers | `movement/timed_exits.rs`, `revert_exit` |

`commons.rooms` passes `on` through for `link`, `door`, `path` and `grid`.

## Tests

- Each event, on each exit type it can happen to, with a refusal where one is allowed.
- Every way to open a door reports the right `how`.
- A monster lets itself through a hidden exit only with `true`; the others still can't.
- With no hooks, the existing movement, door and search tests pass unchanged.
