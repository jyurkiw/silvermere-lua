-- ============================================================================
-- Lua scripts: state a script keeps for the whole world
-- ============================================================================

-- A script's saved values for the whole world (sm.saved_world): a world event's progress,
-- a leaderboard. One row per key, the pack's name before the script's key
-- ('harvest:day'); the value is encoded as sm.saved's are (a type letter and the text).
CREATE TABLE script_world_state (
    key   TEXT NOT NULL PRIMARY KEY, -- the pack's name and the script's key
    value TEXT NOT NULL              -- the encoded value
);
