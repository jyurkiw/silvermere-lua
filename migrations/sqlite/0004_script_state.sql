-- ============================================================================
-- Lua scripts: state a script keeps for a character
-- ============================================================================

-- A script's saved values for one account's character (sm.saved): a class's chosen
-- tactic, a quest step. One row per account and key; the value is the script's own
-- encoding (a type letter and the text).
CREATE TABLE script_state (
    account_id INTEGER NOT NULL REFERENCES accounts (id) ON DELETE CASCADE, -- the account
    key        TEXT NOT NULL,                                               -- the script's name for the value
    value      TEXT NOT NULL,                                               -- the encoded value
    PRIMARY KEY (account_id, key)
);
