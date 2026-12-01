//! Why a script call failed.

/// A script call that didn't finish.
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    /// The call used up its instruction budget and was stopped.
    #[error("script ran past its budget of {budget} instructions")]
    Budget {
        /// The budget it was given.
        budget: u64,
    },
    /// The Lua state hit its memory cap.
    #[error("script ran out of memory: {0}")]
    Memory(String),
    /// Any other Lua error: a syntax error, a runtime error, an error a script raised.
    #[error("{0}")]
    Lua(String),
}

impl ScriptError {
    /// Sorts an `mlua` error into budget, memory or plain Lua errors. A budget stop is
    /// raised by the instruction hook with a marker message, which survives being wrapped
    /// in callback and traceback errors.
    pub(crate) fn from_lua(e: &mlua::Error, budget: u64) -> Self {
        match e {
            mlua::Error::MemoryError(m) => ScriptError::Memory(m.clone()),
            other => {
                let text = other.to_string();
                if text.contains(crate::vm::BUDGET_MARK) {
                    ScriptError::Budget { budget }
                } else {
                    ScriptError::Lua(text)
                }
            }
        }
    }
}
