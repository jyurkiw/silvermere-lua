//! Commands scripts add (`sm.command{...}`), and the sysop's `/scripts`.
//!
//! A typed line's first word is tried against the scripts' commands before the stock
//! parser: a command whose `allow` says yes for this player takes the word, so a script can
//! give one class its own meaning of a stock word (an Armsman's KICK) while everyone else
//! keeps the stock command. A word no script command takes goes on to the stock parser
//! unchanged. Matching is by abbreviation: at least `min` letters of the word.

use silvermere_script::Tier;
use silvermere_script::mlua::{Function, IntoLuaMulti, Table, Value};
use silvermere_text::Msg;

use super::{call_one, host};
use crate::commands::CommandLine;
use crate::tell::tell_user;
use crate::{SessionId, World};

/// One script command, as registered.
#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub word: String,
    pub min: usize,
    pub file: String,
    /// Its place in `sm.__commands` (1-based, as Lua counts).
    pub index: i64,
}

/// The commands the scripts registered, read once after they load.
pub(super) fn read_specs(commands: &Table) -> Vec<CommandSpec> {
    let mut out = Vec::new();
    for (i, c) in commands.sequence_values::<Table>().enumerate() {
        let Ok(c) = c else { continue };
        let (Ok(word), Ok(min), Ok(file)) = (
            c.raw_get::<String>("word"),
            c.raw_get::<i64>("min"),
            c.raw_get::<String>("file"),
        ) else {
            continue;
        };
        out.push(CommandSpec {
            word,
            min: usize::try_from(min).unwrap_or(1).max(1),
            file,
            index: i as i64 + 1,
        });
    }
    out
}

/// Tries `cl` against the scripts' commands, then `/scripts`; true when one took the line.
pub fn try_command(world: &mut World, id: SessionId, cl: &CommandLine) -> bool {
    if cl.argc() == 0 {
        return false;
    }
    if scripts_command(world, id, cl) {
        return true;
    }
    let Some(h) = host() else {
        return false;
    };
    let typed = cl.first().to_ascii_lowercase();
    let candidates: Vec<CommandSpec> = h
        .commands
        .iter()
        .filter(|c| typed.len() >= c.min && c.word.starts_with(&typed))
        .cloned()
        .collect();
    if candidates.is_empty() {
        return false;
    }
    let run: Function = h.run_command.clone();
    let words: Vec<String> = (1..cl.argc()).map(|i| cl.arg(i).to_string()).collect();
    let rest = cl.rest_from(1).to_string();
    for c in candidates {
        let event = format!("command:{}", c.word);
        let taken = call_one(world, &c.file, &event, Tier::Action, &run, |h, lua| {
            (c.index, h.player(id)?, words.clone(), rest.clone()).into_lua_multi(lua)
        });
        if matches!(taken, Some(Value::Boolean(true))) {
            return true;
        }
    }
    false
}

fn say(world: &mut World, id: SessionId, text: impl Into<String>) {
    tell_user(world, id, Msg::ScriptText { text: text.into() });
}

/// `/scripts` (sysops): each script's hook counts and whether it's switched off;
/// `/scripts on FILE` switches a script back on.
fn scripts_command(world: &mut World, id: SessionId, cl: &CommandLine) -> bool {
    if !cl.first().eq_ignore_ascii_case("/scripts") {
        return false;
    }
    let sysop = world.session(id).is_some_and(|s| s.flags.sysop);
    if !sysop {
        return false;
    }
    let Some(h) = host() else {
        say(world, id, "No scripts are running.");
        return true;
    };
    if cl.arg(1).eq_ignore_ascii_case("on") && cl.argc() >= 3 {
        let file = cl.rest_from(2).to_string();
        let done = h.stats.borrow_mut().switch_on(&file);
        say(
            world,
            id,
            if done {
                format!("{file} is switched back on.")
            } else {
                format!("{file} was not switched off.")
            },
        );
        return true;
    }
    let lines: Vec<String> = {
        let stats = h.stats.borrow();
        let mut lines = vec![
            "Script hook                              calls   instr/call   worst  errors stops"
                .to_string(),
        ];
        for ((file, event), s) in &stats.hooks {
            let avg = s.instructions.checked_div(s.calls).unwrap_or(0);
            lines.push(format!(
                "{:<40} {:>6} {:>12} {:>7} {:>7} {:>5}",
                format!("{file} {event}"),
                s.calls,
                avg,
                s.worst,
                s.errors,
                s.budget_stops
            ));
        }
        let off: Vec<&str> = stats.off().collect();
        if off.is_empty() {
            lines.push("No script is switched off.".into());
        } else {
            lines.push(format!(
                "Switched off: {} (/scripts on FILE)",
                off.join(", ")
            ));
        }
        lines
    };
    for l in lines {
        say(world, id, l);
    }
    true
}
