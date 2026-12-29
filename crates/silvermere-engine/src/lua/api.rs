//! The world API scripts call: the Lua prelude that defines `sm.*`, and the operations it
//! reaches through the VM's op entry, carried out here against `World`.

use silvermere_rules::rng::Rng;
use silvermere_script::mlua::{FromLua, IntoLua, IntoLuaMulti, Lua, MultiValue, Value};
use silvermere_script::{Host, Tier};
use silvermere_text::Msg;

use crate::tell::{Noise, TellBlind, tell_room, tell_user};
use crate::{SessionId, World};

/// The Lua prelude that defines `sm.on`, the player and monster handles, `sm.players`,
/// `sm.session`, the tell functions and the rest of the run-time `sm.*`, over the op entry.
/// Each file under `prelude/` is a chunk of its own, run once in this order with the op
/// entry and `P`, a table the prelude files share (and scripts never see): a file takes
/// what earlier files put in `P` (`P.Player`, `P.not_in_a_blow`, ...), so each reads on its
/// own in an editor. After the last, `P` holds the pieces the engine keeps (see `start`).
pub(super) const PRELUDE: [(&str, &str); 13] = [
    ("hooks", include_str!("prelude/hooks.lua")),
    ("handles", include_str!("prelude/handles.lua")),
    ("player", include_str!("prelude/player.lua")),
    ("monster", include_str!("prelude/monster.lua")),
    ("pets", include_str!("prelude/pets.lua")),
    ("commands", include_str!("prelude/commands.lua")),
    ("saved", include_str!("prelude/saved.lua")),
    ("loot", include_str!("prelude/loot.lua")),
    // before rooms: a room definition registers its exits' hooks
    ("exits", include_str!("prelude/exits.lua")),
    ("rooms", include_str!("prelude/rooms.lua")),
    ("trainers", include_str!("prelude/trainers.lua")),
    ("session", include_str!("prelude/session.lua")),
    ("rng_guard", include_str!("prelude/rng_guard.lua")),
];

/// The world lent to one hook call, and the tier the hook runs at.
pub(super) struct EngineHost<'w> {
    pub world: &'w mut World,
    pub tier: Tier,
}

fn arg<T: FromLua>(
    lua: &Lua,
    args: &MultiValue,
    i: usize,
    op: &str,
) -> silvermere_script::mlua::Result<T> {
    let v = args.get(i).cloned().unwrap_or(Value::Nil);
    T::from_lua(v, lua).map_err(|e| {
        silvermere_script::mlua::Error::runtime(format!("{op}: argument {}: {e}", i + 1))
    })
}

fn session_arg(
    lua: &Lua,
    args: &MultiValue,
    op: &str,
) -> silvermere_script::mlua::Result<SessionId> {
    let n: i64 = arg(lua, args, 0, op)?;
    u16::try_from(n)
        .map(SessionId)
        .map_err(|_| silvermere_script::mlua::Error::runtime(format!("{op}: no player {n}")))
}

fn monster_arg(
    lua: &Lua,
    args: &MultiValue,
    op: &str,
) -> silvermere_script::mlua::Result<silvermere_types::ids::ActiveMonsterId> {
    let n: i64 = arg(lua, args, 0, op)?;
    i32::try_from(n)
        .map(silvermere_types::ids::ActiveMonsterId)
        .map_err(|_| silvermere_script::mlua::Error::runtime(format!("{op}: no monster {n}")))
}

/// The room a `sm.room` call names (its first two arguments); `None` when the numbers can't
/// be a room.
fn room_arg(
    lua: &Lua,
    args: &MultiValue,
    op: &str,
) -> silvermere_script::mlua::Result<Option<silvermere_types::ids::RoomKey>> {
    let map: i64 = arg(lua, args, 0, op)?;
    let room: i64 = arg(lua, args, 1, op)?;
    Ok(match (u32::try_from(map), u32::try_from(room)) {
        (Ok(m), Ok(r)) => Some(silvermere_types::ids::RoomKey::new(m, r)),
        _ => None,
    })
}

/// The `sm.room` operations on the room `key` (`None`: numbers that can't be a room). A room
/// the world doesn't have has nobody in it, and nothing spawns or casts there.
fn room_op(
    w: &mut World,
    lua: &Lua,
    op: &str,
    key: Option<silvermere_types::ids::RoomKey>,
    args: &MultiValue,
) -> silvermere_script::mlua::Result<MultiValue> {
    use silvermere_types::ids::{ActiveMonsterId, MonsterNo, SpellNo};
    let none = || -> silvermere_script::mlua::Result<MultiValue> {
        match op {
            "room_players" | "room_wild_monsters" => Vec::<i64>::new().into_lua_multi(lua),
            "room_drop" | "room_take" => 0.into_lua_multi(lua),
            "room_cast" | "room_move" | "room_protect" => false.into_lua_multi(lua),
            "room_exits" | "room_flags" | "room_items" => lua.create_table()?.into_lua_multi(lua),
            "room_coins" => coin_table(lua, Default::default())?.into_lua_multi(lua),
            _ => ().into_lua_multi(lua),
        }
    };
    let Some(key) = key else {
        return none();
    };
    match op {
        "room_players" => {
            let ids: Vec<i64> = w
                .session_ids()
                .into_iter()
                .filter(|&id| w.is_in_game(id))
                .filter(|&id| {
                    w.session(id)
                        .and_then(|s| s.player())
                        .is_some_and(|p| p.map == key.map && p.room == key.room)
                })
                .map(|id| i64::from(id.0))
                .collect();
            ids.into_lua_multi(lua)
        }
        "room_wild_monsters" => {
            let ids: Vec<i64> = w
                .room_state
                .get(&key)
                .map(|st| {
                    st.monsters
                        .iter()
                        .filter(|n| n.0 != 0 && !crate::monsters::owned::is_owned(w, **n))
                        .map(|n| i64::from(n.0))
                        .collect()
                })
                .unwrap_or_default();
            ids.into_lua_multi(lua)
        }
        "room_spawn" => {
            let group: i64 = arg(lua, args, 2, op)?;
            let minlevel: i64 = arg(lua, args, 3, op)?;
            let maxlevel: i64 = arg(lua, args, 4, op)?;
            let monster: i64 = arg(lua, args, 5, op)?;
            let no_delay: bool = arg(lua, args, 6, op)?;
            let crowd: bool = arg(lua, args, 7, op)?;
            let small = |v: i64| i16::try_from(v).ok();
            let (Some(areatype), Some(minlevel), Some(maxlevel), Ok(monnum)) = (
                small(group),
                small(minlevel),
                small(maxlevel),
                i32::try_from(monster),
            ) else {
                return none();
            };
            let req = crate::monsters::generate::Request {
                areatype,
                monnum: MonsterNo(monnum),
                minlevel,
                maxlevel,
                owner: None,
                ally: false,
                force: false,
                reason: crate::monsters::generate::Reason::Script,
            };
            let made = crate::monsters::generate::generate_monster_for_script(
                w, key, req, no_delay, crowd,
            );
            made.map(|n| i64::from(n.0)).into_lua_multi(lua)
        }
        "room_cast" => {
            let spell: i64 = arg(lua, args, 2, op)?;
            let kind: String = arg(lua, args, 3, op)?;
            let id: i64 = arg(lua, args, 4, op)?;
            let Some(spell) = i16::try_from(spell)
                .ok()
                .map(SpellNo)
                .filter(|s| w.spells.contains_key(s))
            else {
                return none();
            };
            match kind.as_str() {
                "player" => {
                    let Some(sid) = u16::try_from(id).ok().map(SessionId) else {
                        return none();
                    };
                    let here = w.is_in_game(sid)
                        && w.session(sid)
                            .and_then(|s| s.player())
                            .is_some_and(|p| p.map == key.map && p.room == key.room);
                    if !here {
                        return none();
                    }
                    crate::spells::room::room_cast_on_user(w, sid, spell);
                }
                _ => {
                    let Some(mon) = i32::try_from(id).ok().map(ActiveMonsterId) else {
                        return none();
                    };
                    let here = w
                        .room_state
                        .get(&key)
                        .is_some_and(|st| st.monsters.contains(&mon));
                    if !here {
                        return none();
                    }
                    crate::spells::room::room_cast_on_monster(w, mon, spell);
                }
            }
            true.into_lua_multi(lua)
        }
        "room_exits" => room_exits(w, lua, key)?.into_lua_multi(lua),
        "room_flags" => {
            use silvermere_types::flags::RoomFlags;
            let Some(mut flags) = w.room(key).map(|r| r.flags) else {
                return none();
            };
            flags.set(RoomFlags::PROTECTED, w.is_protected(key));
            let t = lua.create_table()?;
            for (name, f) in [
                ("protected", RoomFlags::PROTECTED),
                ("patrol", RoomFlags::PATROL),
                ("owned", RoomFlags::OWNED),
                ("specalive", RoomFlags::SPECALIVE),
                ("cleanup", RoomFlags::CLEANUP),
                ("entryspell", RoomFlags::ENTRYSPELL),
                ("ganghouse", RoomFlags::GANGHOUSE),
            ] {
                t.set(name, flags.contains(f))?;
            }
            t.into_lua_multi(lua)
        }
        "room_items" => {
            let hidden: bool = arg(lua, args, 2, op)?;
            let Some(st) = w.room_state.get(&key) else {
                return none();
            };
            let slots: &[_] = if hidden { &st.hiditems } else { &st.items };
            let out = lua.create_table()?;
            for (i, s) in slots.iter().enumerate().filter(|(_, s)| s.item.0 != 0) {
                let t = lua.create_table()?;
                t.set("item", i64::from(s.item.0))?;
                t.set("count", i64::from(s.count.max(0)) + 1)?;
                if s.uses >= 0 {
                    t.set("uses", i64::from(s.uses))?;
                }
                if hidden {
                    t.set("found", st.foundmask & (1u32 << i) != 0)?;
                }
                out.push(t)?;
            }
            out.into_lua_multi(lua)
        }
        "room_coins" => {
            let hidden: bool = arg(lua, args, 2, op)?;
            let Some(st) = w.room_state.get(&key) else {
                return none();
            };
            let coins = if hidden { st.hidcoins } else { st.coins };
            coin_table(lua, coins)?.into_lua_multi(lua)
        }
        "room_drop" => {
            use crate::items::room_items::add_item_to_room;
            let item: i64 = arg(lua, args, 2, op)?;
            let hidden: bool = arg(lua, args, 3, op)?;
            let count: i64 = arg(lua, args, 4, op)?;
            let uses: Option<i64> = arg(lua, args, 5, op)?;
            let Ok(item) = i32::try_from(item).map(silvermere_types::ids::ItemNo) else {
                return none();
            };
            let Some(own) = w.items.get(&item).map(|i| i.charges) else {
                return none();
            };
            // an item with no uses to count has none, whatever was asked
            let uses = match uses {
                Some(n) if own >= 0 => i16::try_from(n).unwrap_or(i16::MAX),
                _ => own,
            };
            let left = (0..count)
                .take_while(|_| add_item_to_room(w, key, item, hidden, uses).is_some())
                .count();
            (left as i64).into_lua_multi(lua)
        }
        "room_take" => {
            use crate::items::room_items::take_item_by_number;
            let item: i64 = arg(lua, args, 2, op)?;
            let hidden: bool = arg(lua, args, 3, op)?;
            let count: i64 = arg(lua, args, 4, op)?;
            let Ok(item) = i32::try_from(item).map(silvermere_types::ids::ItemNo) else {
                return none();
            };
            let taken = (0..count)
                .take_while(|_| take_item_by_number(w, key, item, hidden).is_some())
                .count();
            (taken as i64).into_lua_multi(lua)
        }
        "room_protect" => {
            let on: Option<bool> = arg(lua, args, 2, op)?;
            let there = w.rooms.contains_key(&key);
            if let Some(s) = w.room_state.get_mut(&key).filter(|_| there) {
                s.protection = on;
                return true.into_lua_multi(lua);
            }
            false.into_lua_multi(lua)
        }
        "room_tell" => {
            let text: String = arg(lua, args, 2, op)?;
            let colour: Option<String> = arg(lua, args, 3, op)?;
            let msg = coloured_text(colour.as_deref(), text)
                .map_err(silvermere_script::mlua::Error::runtime)?;
            let except = |i: usize| -> silvermere_script::mlua::Result<Option<SessionId>> {
                let id: Option<i64> = arg(lua, args, i, op)?;
                Ok(id.and_then(|n| u16::try_from(n).ok()).map(SessionId))
            };
            let leave_out = [except(4)?, except(5)?];
            tell_room(
                w,
                key,
                leave_out,
                Noise::Always,
                TellBlind::All,
                false,
                None,
                &msg,
            );
            ().into_lua_multi(lua)
        }
        "room_move" => {
            if w.room_hooks.before > 0 {
                return Err(silvermere_script::mlua::Error::runtime(
                    "sm.room.move: not in a before_enter or before_exit hook: refuse the move there, or move the player from after_enter",
                ));
            }
            let id: i64 = arg(lua, args, 2, op)?;
            let Some(sid) = u16::try_from(id).ok().map(SessionId) else {
                return none();
            };
            if !w.is_in_game(sid) || w.room(key).is_none() {
                return none();
            }
            let before = w.session(sid).and_then(|s| s.room_key());
            // as a teleport moves him: the one he drags let go, his followers stopped
            crate::movement::move_user::stop_dragging(w, sid);
            crate::party::stop_following_all(w, sid);
            crate::movement::move_user::set_user_location(w, sid, key, false);
            let after = w.session(sid).and_then(|s| s.room_key());
            if after == before || after != Some(key) {
                return false.into_lua_multi(lua);
            }
            crate::movement::exits::show_room(w, sid);
            true.into_lua_multi(lua)
        }
        _ => none(),
    }
}

/// A purse as scripts name its coins.
fn coin_table(
    lua: &Lua,
    c: silvermere_types::records::Coins,
) -> silvermere_script::mlua::Result<silvermere_script::mlua::Table> {
    let t = lua.create_table()?;
    for (name, n) in [
        ("copper", c.copper),
        ("silver", c.silver),
        ("gold", c.gold),
        ("platinum", c.platinum),
        ("runic", c.runic),
    ] {
        t.set(name, i64::from(n))?;
    }
    Ok(t)
}

/// The exits of the room `key` as they are now, for `sm.room.exits`: a table by direction
/// name of `{ map, room, kind, open, locked }`. A direction with no exit is left out. `kind`
/// is the exit type's name in lower case, words joined by `_` (`door`, `map_change`); `open`
/// is false for a shut or locked door, gate or keyed exit, `locked` true for a locked one.
fn room_exits(
    w: &World,
    lua: &Lua,
    key: silvermere_types::ids::RoomKey,
) -> silvermere_script::mlua::Result<silvermere_script::mlua::Table> {
    use silvermere_types::enums::Direction;
    use silvermere_types::records::{ExitParams, Lock};
    let t = lua.create_table()?;
    let Some(exits) = crate::movement::exits::live_exits(w, key) else {
        return Ok(t);
    };
    for dir in Direction::COMPASS {
        let exit = exits[usize::from(dir.code())];
        if exit.target.0 == 0 {
            continue;
        }
        let params = exit.params();
        let map = match params {
            ExitParams::MapChange { map } => map,
            _ => key.map,
        };
        let lock = match params {
            ExitParams::Door(d) | ExitParams::Gate(d) => Some(d.lock),
            ExitParams::Key(k) => Some(k.lock),
            _ => None,
        };
        let kind = super::exits::kind_name(&exit);
        let e = lua.create_table()?;
        e.set("map", i64::from(map.0))?;
        e.set("room", i64::from(exit.target.0))?;
        e.set("kind", kind)?;
        e.set("open", lock.is_none_or(|l| l == Lock::Open))?;
        e.set("locked", lock == Some(Lock::Locked))?;
        t.set(direction_name(dir), e)?;
    }
    Ok(t)
}

/// The direction a walk names: `north`, `n`, ..., `up`, `down`. `None`: no such direction.
fn direction(name: &str) -> Option<silvermere_types::enums::Direction> {
    use silvermere_types::enums::Direction;
    Some(match name.to_ascii_lowercase().as_str() {
        "north" | "n" => Direction::North,
        "south" | "s" => Direction::South,
        "east" | "e" => Direction::East,
        "west" | "w" => Direction::West,
        "northeast" | "ne" => Direction::NorthEast,
        "northwest" | "nw" => Direction::NorthWest,
        "southeast" | "se" => Direction::SouthEast,
        "southwest" | "sw" => Direction::SouthWest,
        "up" | "u" => Direction::Up,
        "down" | "d" => Direction::Down,
        _ => return None,
    })
}

/// A direction's name as scripts spell it: `north` ... `southwest`, `up`, `down`.
pub(crate) fn direction_name(dir: silvermere_types::enums::Direction) -> &'static str {
    use silvermere_types::enums::Direction;
    match dir {
        Direction::North => "north",
        Direction::South => "south",
        Direction::East => "east",
        Direction::West => "west",
        Direction::NorthEast => "northeast",
        Direction::NorthWest => "northwest",
        Direction::SouthEast => "southeast",
        Direction::SouthWest => "southwest",
        Direction::Up => "up",
        Direction::Down => "down",
        _ => "none",
    }
}

/// The lowest tier an operation may run at: reading and telling are allowed in any hook.
/// A script's line in `colour` (`p:tell(text, colour)`, `p:say_room(text, colour)`): none, or red, yellow, green, cyan
/// or white. Any other name is an error, so a misspelt colour is found at once.
fn coloured_text(colour: Option<&str>, text: String) -> Result<Msg, String> {
    Ok(match colour {
        None => Msg::ScriptText { text },
        Some("red") => Msg::ScriptTextRed { text },
        Some("yellow") => Msg::ScriptTextYellow { text },
        Some("green") => Msg::ScriptTextGreen { text },
        Some("cyan") => Msg::ScriptTextCyan { text },
        Some("white") => Msg::ScriptTextWhite { text },
        Some(other) => {
            return Err(format!(
                "tell: no colour '{other}' (red, yellow, green, cyan or white)"
            ));
        }
    })
}

/// `p:give{ gold = 5, ... }`: `amounts` is copper, silver, gold, platinum, runic. The purse
/// takes what the player can carry, the dearest coins first, as GET would let them pick up;
/// the rest is left on the floor of their room. `'pack'` when all of it went in the purse,
/// `'floor'` when some lies on the floor, `'none'` for a player who left.
fn give_coins(w: &mut World, id: SessionId, amounts: [u32; 5]) -> &'static str {
    use silvermere_types::enums::Currency;
    let order = [
        (Currency::Runic, amounts[4]),
        (Currency::Platinum, amounts[3]),
        (Currency::Gold, amounts[2]),
        (Currency::Silver, amounts[1]),
        (Currency::Copper, amounts[0]),
    ];
    let Some(plr) = w.session(id).and_then(|s| s.player()) else {
        return "none";
    };
    let maxwgt = i64::from(crate::items::inventory::max_weight(w, plr));
    let room = silvermere_types::ids::RoomKey {
        map: plr.map,
        room: plr.room,
    };
    // with no floor to leave them on, the purse takes them all rather than lose them
    let has_floor = w.room_state.contains_key(&room);
    let mut floor = silvermere_types::records::Coins::default();
    let Some(plr) = w.session_mut(id).and_then(|s| s.character.as_mut()) else {
        return "none";
    };
    for (cur, amount) in order {
        if amount == 0 {
            continue;
        }
        // three coins of a type weigh a unit: the most that fit in the units left
        let spare = maxwgt
            - i64::from(plr.wgt)
            - i64::from(silvermere_rules::economy::coin_weight(plr.coins));
        let have = i64::from(*crate::commands::inventory::coin_mut(&mut plr.coins, cur));
        let fits = if has_floor {
            (3 * (have / 3 + spare) + 2 - have).clamp(0, i64::from(amount)) as u32
        } else {
            amount
        };
        let purse = crate::commands::inventory::coin_mut(&mut plr.coins, cur);
        *purse = purse.saturating_add(fits);
        *crate::commands::inventory::coin_mut(&mut floor, cur) = amount - fits;
    }
    crate::items::inventory::update_encumbrance(w, id);
    crate::items::equip::recalc(w, id);
    if floor == silvermere_types::records::Coins::default() {
        return "pack";
    }
    leave_coins(w, room, floor);
    "floor"
}

/// Coins onto a room's floor, with those lying there. Whether there is such a room.
fn leave_coins(
    w: &mut World,
    room: silvermere_types::ids::RoomKey,
    coins: silvermere_types::records::Coins,
) -> bool {
    let Some(rs) = w.room_state.get_mut(&room) else {
        return false;
    };
    let pile = &mut rs.coins;
    pile.copper = pile.copper.saturating_add(coins.copper);
    pile.silver = pile.silver.saturating_add(coins.silver);
    pile.gold = pile.gold.saturating_add(coins.gold);
    pile.platinum = pile.platinum.saturating_add(coins.platinum);
    pile.runic = pile.runic.saturating_add(coins.runic);
    crate::items::room_items::mark_changed(w, room);
    true
}

/// `p:take{ gold = 5, ... }`: a price taken from the purse as a shop takes it, by value and
/// making change. The coins handed over, as a shop's line lists them; `None`, with nothing
/// taken, when the purse isn't worth that much or the player has left.
fn take_coins(w: &mut World, id: SessionId, price: u32) -> Option<String> {
    let plr = w.session_mut(id).and_then(|s| s.character.as_mut())?;
    let paid = silvermere_rules::economy::pay(plr.coins, price)?;
    plr.coins = paid.left;
    crate::items::inventory::update_encumbrance(w, id);
    crate::items::equip::recalc(w, id);
    let listed = crate::commands::settings::coins_handed_over(paid.paid, &w.config.usr_cur_name);
    Some(listed.trim_start().to_owned())
}

/// Five coin arguments from `at` on: copper, silver, gold, platinum, runic. Below 0 is none,
/// and past the most a pile can hold is the most.
fn coins_arg(
    lua: &Lua,
    args: &MultiValue,
    at: usize,
    op: &str,
) -> silvermere_script::mlua::Result<[u32; 5]> {
    let mut amounts = [0u32; 5];
    for (i, a) in amounts.iter_mut().enumerate() {
        let n: i64 = arg(lua, args, at + i, op)?;
        *a = u32::try_from(n.max(0)).unwrap_or(u32::MAX);
    }
    Ok(amounts)
}

/// Five amounts, copper first, as a purse.
fn as_coins([copper, silver, gold, platinum, runic]: [u32; 5]) -> silvermere_types::records::Coins {
    silvermere_types::records::Coins {
        copper,
        silver,
        gold,
        platinum,
        runic,
    }
}

/// The players in `id`'s group, as PARTY counts them, leader first: the leader, then each
/// player on the leader's list who follows them (an invitation not taken up isn't a member),
/// in slot order. Only players in the game. `id` alone when not grouped; empty when `id`
/// isn't in the game.
fn player_group(w: &World, id: SessionId) -> Vec<SessionId> {
    let in_game = |s: SessionId| w.session(s).and_then(|x| x.player()).is_some() && w.is_in_game(s);
    if !in_game(id) {
        return Vec::new();
    }
    let leader = w
        .session(id)
        .and_then(|s| s.party.leader)
        .filter(|&l| in_game(l))
        .unwrap_or(id);
    let mut out = vec![leader];
    if let Some(s) = w.session(leader) {
        for m in s.party.members() {
            if m != leader
                && in_game(m)
                && crate::party::same_party(w, leader, m)
                && !out.contains(&m)
            {
                out.push(m);
            }
        }
    }
    // a follower whose leader's list has lost them still travels with the group
    if !out.contains(&id) {
        out.push(id);
    }
    out
}

fn tier_needed(op: &str) -> Tier {
    match op {
        "player_get" | "players" | "player_group" | "tell" | "say_room" | "saved_get" | "saved_keys"
        | "saved_world_get" | "saved_world_keys" | "wearing" | "carried"
        | "item_get" | "item_has_tag" | "monster_get" | "get_mod" | "room_monsters"
        | "kind_get" | "kind_pool"
        | "monster_owner" | "player_pets" | "monster_target" | "monster_bonus"
        | "room_players" | "room_wild_monsters" | "room_exits" | "room_flags" | "room_tell"
        | "room_items" | "room_coins"
        // short effects a blow may leave
        | "knock_down" | "stun" | "queue_counter" | "script_tier" | "after_blow"
        | "can_use_item" | "look_at_item" | "script_warn" | "debug_write" | "now" | "monster_list" | "store_get" | "store_rows" => Tier::Blow,
        "spell_get" | "item_available" | "spell_rounds" | "monster_resist" | "book" => Tier::Blow,
        "player_resist" | "monster_ability" => Tier::Blow,
        "player_damage" | "end_player_spell" => Tier::Action,
        "give_item" | "give_coins" | "take_item" | "take_coins" | "drop_item" | "drop_coins"
        | "add_exp" | "add_evil" => Tier::Action,
        "monster_heal" | "monster_walk" | "player_walk" | "player_heal" | "add_mana" | "spend_mana"
        | "monster_add_spell" | "monster_cast" => Tier::Action,
        "damage" | "extra_blow" | "player_attack" => Tier::Action,
        "set_mod" => Tier::Action,
        // owned monsters come and go
        "set_owner" | "despawn" | "spawn" | "pin" | "monster_attack" | "anger" | "set_display_name"
        | "set_bonus" | "room_spawn" | "room_cast" | "room_move" | "room_protect"
        | "room_drop" | "room_take" => {
            Tier::Action
        }
        // a saved value is a database write: not on every blow
        "saved_set" | "saved_world_set" | "store_put" | "store_delete" => Tier::Action,
        // nor a line of the server's log
        "log" => Tier::Action,
        _ => Tier::Event,
    }
}

/// The most characters of a script's line in the server's log.
const LOG_LINE: usize = 1000;

const fn rank(t: Tier) -> u8 {
    match t {
        Tier::Blow => 0,
        Tier::Action => 1,
        Tier::Event => 2,
        Tier::Long => 3,
        Tier::Load => 4,
    }
}

impl Host for EngineHost<'_> {
    fn rng(&mut self) -> &mut dyn Rng {
        &mut self.world.rng
    }

    fn op(
        &mut self,
        lua: &Lua,
        op: &str,
        args: MultiValue,
    ) -> silvermere_script::mlua::Result<MultiValue> {
        if rank(tier_needed(op)) > rank(self.tier) {
            return Err(silvermere_script::mlua::Error::runtime(format!(
                "`{op}` isn't allowed in a {:?} hook",
                self.tier
            )));
        }
        let w = &mut *self.world;
        match op {
            "debug_write" => {
                let name: String = arg(lua, &args, 0, op)?;
                let line: String = arg(lua, &args, 1, op)?;
                if !super::valid_debug_name(&name) {
                    return Err(silvermere_script::mlua::Error::runtime(format!(
                        "sm.debug_write: `{name}` isn't a file name: 1-48 lower-case letters, digits, _ and -"
                    )));
                }
                let Some(sink) = &w.script_debug else {
                    return false.into_lua_multi(lua);
                };
                let scope = silvermere_script::define::script_pack(lua)
                    .unwrap_or_else(|| "scripts".to_string());
                // each line starts with the time it was written, UTC
                let stamp = jiff::Timestamp::from_second(w.wall)
                    .map(|t| t.to_string())
                    .unwrap_or_default();
                let ok = match sink.append(&scope, &name, &format!("{stamp} {line}")) {
                    Ok(()) => true,
                    Err(e) => {
                        tracing::warn!(target: "silvermere::script", scope, name, "debug file not written: {e}");
                        false
                    }
                };
                ok.into_lua_multi(lua)
            }
            "now" => w.wall.into_lua_multi(lua),
            "monster_list" => {
                let cache = w.active_monsters.cache();
                (cache.monsbuf(), cache.pinned_count()).into_lua_multi(lua)
            }
            "log" => {
                let level: String = arg(lua, &args, 0, op)?;
                let text: String = arg(lua, &args, 1, op)?;
                let pack = silvermere_script::define::script_pack(lua)
                    .unwrap_or_else(|| "scripts".to_string());
                // one line of the log, whatever is in it
                let text: String = text
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .take(LOG_LINE)
                    .collect();
                match level.as_str() {
                    "info" => tracing::info!(target: "silvermere::script", pack, "{text}"),
                    "warn" => tracing::warn!(target: "silvermere::script", pack, "{text}"),
                    "error" => tracing::error!(target: "silvermere::script", pack, "{text}"),
                    _ => {
                        return Err(silvermere_script::mlua::Error::runtime(format!(
                            "sm.log: no level `{level}` (info, warn, error)"
                        )));
                    }
                }
                ().into_lua_multi(lua)
            }
            "script_warn" => {
                let file: String = arg(lua, &args, 0, op)?;
                let text: String = arg(lua, &args, 1, op)?;
                tracing::warn!(target: "silvermere::script", file, "pack event subscriber failed: {text}");
                ().into_lua_multi(lua)
            }
            "player_get" => {
                let id = session_arg(lua, &args, op)?;
                let key: String = arg(lua, &args, 1, op)?;
                player_field(w, lua, id, &key)?.into_lua_multi(lua)
            }
            "players" => {
                let ids: Vec<i64> = w
                    .session_ids()
                    .into_iter()
                    .filter(|&id| w.is_in_game(id))
                    .map(|id| i64::from(id.0))
                    .collect();
                ids.into_lua_multi(lua)
            }
            "player_group" => {
                let id = session_arg(lua, &args, op)?;
                player_group(w, id)
                    .into_iter()
                    .map(|m| i64::from(m.0))
                    .collect::<Vec<_>>()
                    .into_lua_multi(lua)
            }
            "tell" => {
                let id = session_arg(lua, &args, op)?;
                let text: String = arg(lua, &args, 1, op)?;
                let colour: Option<String> = arg(lua, &args, 2, op)?;
                let msg = coloured_text(colour.as_deref(), text)
                    .map_err(silvermere_script::mlua::Error::runtime)?;
                // a line between commands (a hook in a fight) starts on its own line, as
                // the game's own do: the prompt waiting before it is cleared first
                if let Some(s) = w.session_mut(id)
                    && s.output.ends_with_prompt()
                {
                    s.output.push(Msg::Clrline);
                }
                tell_user(w, id, msg);
                ().into_lua_multi(lua)
            }
            "say_room" => {
                let id = session_arg(lua, &args, op)?;
                let text: String = arg(lua, &args, 1, op)?;
                // a colour as `p:tell`'s
                let colour: Option<String> = arg(lua, &args, 2, op)?;
                let msg = coloured_text(colour.as_deref(), text)
                    .map_err(silvermere_script::mlua::Error::runtime)?;
                if let Some(p) = w.session(id).and_then(|s| s.player()) {
                    let room = silvermere_types::ids::RoomKey {
                        map: p.map,
                        room: p.room,
                    };
                    tell_room(
                        w,
                        room,
                        [Some(id), None],
                        Noise::Always,
                        TellBlind::All,
                        false,
                        None,
                        &msg,
                    );
                }
                ().into_lua_multi(lua)
            }
            "wearing" => {
                let id = session_arg(lua, &args, op)?;
                let loc: String = arg(lua, &args, 1, op)?;
                let Some(want) = worn_location(&loc) else {
                    return Err(silvermere_script::mlua::Error::runtime(format!(
                        "wearing: no worn location `{loc}`"
                    )));
                };
                let found = w.session(id).and_then(|s| s.player()).and_then(|p| {
                    p.worn
                        .iter()
                        .copied()
                        .filter(|n| n.0 != 0)
                        .find(|n| w.items.get(n).is_some_and(|i| i.worn == want))
                });
                found.map(|n| i64::from(n.0)).into_lua_multi(lua)
            }
            "carried" => {
                let id = session_arg(lua, &args, op)?;
                let items: Vec<i64> = w
                    .session(id)
                    .and_then(|s| s.player())
                    .map(|p| p.items.iter().map(|n| i64::from(n.0)).collect())
                    .unwrap_or_default();
                items.into_lua_multi(lua)
            }
            "item_get" => {
                let n: i64 = arg(lua, &args, 0, op)?;
                let key: String = arg(lua, &args, 1, op)?;
                item_field(w, lua, n, &key)?.into_lua_multi(lua)
            }
            "kind_get" => {
                let n: i64 = arg(lua, &args, 0, op)?;
                let key: String = arg(lua, &args, 1, op)?;
                kind_field(w, lua, n, &key)?.into_lua_multi(lua)
            }
            "kind_pool" => {
                let mut n = [0i16; 3];
                for (i, n) in n.iter_mut().enumerate() {
                    *n = arg(lua, &args, i, op)?;
                }
                silvermere_rules::spawn::pool(&w.monqref, n[0], n[1], n[2])
                    .iter()
                    .map(|k| i64::from(k.0))
                    .collect::<Vec<i64>>()
                    .into_lua_multi(lua)
            }
            "item_has_tag" => {
                let n: i64 = arg(lua, &args, 0, op)?;
                let tag: String = arg(lua, &args, 1, op)?;
                let has = super::host().is_some_and(|h| {
                    h.tags
                        .get(&(silvermere_script::Kind::Item, n))
                        .is_some_and(|t| t.contains(&tag))
                });
                has.into_lua_multi(lua)
            }
            "knock_down" | "stun" => {
                let n = monster_arg(lua, &args, op)?;
                let rounds: i64 = arg(lua, &args, 1, op)?;
                let rounds = rounds.clamp(1, 100) as i16;
                if op == "stun" {
                    super::combat::stun(w, n, rounds);
                } else {
                    super::combat::knock_down(w, n, rounds);
                }
                ().into_lua_multi(lua)
            }
            "spell_rounds" => {
                let id = session_arg(lua, &args, op)?;
                let n: i64 = arg(lua, &args, 1, op)?;
                let rounds = i16::try_from(n).ok().and_then(|n| {
                    let p = crate::combat::player(w, id)?;
                    let i = p.spells.iter().position(|s| s.0 == n && n != 0)?;
                    Some(i64::from(p.spellrnds[i]))
                });
                rounds.into_lua_multi(lua)
            }
            "book" => {
                let id = session_arg(lua, &args, op)?;
                let rows = lua.create_table()?;
                let Some(book) = crate::display::spells::sorted_book(w, id) else {
                    return (rows, false).into_lua_multi(lua);
                };
                for n in book {
                    let Some(spl) = w.spells.get(&n) else {
                        continue;
                    };
                    let row = lua.create_table()?;
                    row.set("spell", i64::from(n.0))?;
                    row.set("level", i64::from(spl.level))?;
                    row.set("cost", i64::from(spl.mana))?;
                    row.set("short", spl.shortnm.as_str())?;
                    row.set("name", spl.name.as_str())?;
                    rows.push(row)?;
                }
                let kai = crate::combat::player(w, id)
                    .and_then(|p| w.classes.get(&p.class))
                    .is_some_and(|c| c.magery == silvermere_types::enums::Magery::Kai);
                (rows, kai).into_lua_multi(lua)
            }
            "player_damage" => {
                let id = session_arg(lua, &args, op)?;
                let amount: i64 = arg(lua, &args, 1, op)?;
                let element: Option<String> = arg(lua, &args, 2, op)?;
                let amount = amount.clamp(0, i64::from(i16::MAX)) as i32;
                let (dealt, died) = super::combat::damage_player(w, id, amount, element.as_deref())
                    .map_err(silvermere_script::mlua::Error::runtime)?;
                (dealt, died).into_lua_multi(lua)
            }
            "monster_ability" => {
                let n = monster_arg(lua, &args, op)?;
                let name: String = arg(lua, &args, 1, op)?;
                let (value, has) = super::combat::monster_ability_named(w, n, &name)
                    .map_err(silvermere_script::mlua::Error::runtime)?;
                (value, has).into_lua_multi(lua)
            }
            "can_use_item" => {
                let id = session_arg(lua, &args, op)?;
                let n: i64 = arg(lua, &args, 1, op)?;
                let item = i32::try_from(n)
                    .ok()
                    .and_then(|n| w.items.get(&silvermere_types::ids::ItemNo(n)));
                let plr = w.session(id).and_then(|s| s.player());
                item.zip(plr)
                    .is_some_and(|(i, p)| crate::items::equip::user_can_use(w, p, i))
                    .into_lua_multi(lua)
            }
            "look_at_item" => {
                let id = session_arg(lua, &args, op)?;
                let n: i64 = arg(lua, &args, 1, op)?;
                let item = i32::try_from(n)
                    .map(silvermere_types::ids::ItemNo)
                    .ok()
                    .filter(|n| w.items.contains_key(n));
                let there = w.session(id).and_then(|s| s.player()).is_some();
                let Some(item) = item.filter(|_| there) else {
                    return false.into_lua_multi(lua);
                };
                crate::display::describe::display_item_desc(w, id, item);
                true.into_lua_multi(lua)
            }
            "player_resist" => {
                let id = session_arg(lua, &args, op)?;
                let element: String = arg(lua, &args, 1, op)?;
                super::combat::player_resist(w, id, &element)
                    .map_err(silvermere_script::mlua::Error::runtime)?
                    .into_lua_multi(lua)
            }
            "end_player_spell" => {
                let id = session_arg(lua, &args, op)?;
                let n: i64 = arg(lua, &args, 1, op)?;
                let ended = i16::try_from(n).is_ok_and(|n| {
                    super::combat::end_player_spell(w, id, silvermere_types::ids::SpellNo(n))
                });
                ended.into_lua_multi(lua)
            }
            "player_heal" => {
                let id = session_arg(lua, &args, op)?;
                let amount: i64 = arg(lua, &args, 1, op)?;
                let amount = amount.clamp(0, i64::from(i16::MAX)) as i16;
                let Some(p) = crate::combat::player_mut(w, id) else {
                    return 0.into_lua_multi(lua);
                };
                // a player at 0 hit points or below is dying or dead: no script brings
                // them back
                if p.hp <= 0 {
                    return 0.into_lua_multi(lua);
                }
                let before = p.hp;
                if p.hp < p.maxhp {
                    p.hp = p.hp.saturating_add(amount).min(p.maxhp);
                }
                i64::from(p.hp - before).into_lua_multi(lua)
            }
            "add_mana" => {
                let id = session_arg(lua, &args, op)?;
                let amount: i64 = arg(lua, &args, 1, op)?;
                let amount = amount.clamp(0, i64::from(i16::MAX)) as i16;
                let Some(p) = crate::combat::player_mut(w, id) else {
                    return 0.into_lua_multi(lua);
                };
                let before = p.mana;
                let max = i16::try_from(p.maxmana).unwrap_or(i16::MAX);
                if p.mana < max {
                    p.mana = p.mana.saturating_add(amount).min(max);
                }
                i64::from(p.mana - before).into_lua_multi(lua)
            }
            "spend_mana" => {
                let id = session_arg(lua, &args, op)?;
                let amount: i64 = arg(lua, &args, 1, op)?;
                let Some(p) = crate::combat::player_mut(w, id) else {
                    return false.into_lua_multi(lua);
                };
                let Ok(amount) = i16::try_from(amount) else {
                    return false.into_lua_multi(lua);
                };
                if p.mana < amount {
                    return false.into_lua_multi(lua);
                }
                p.mana -= amount;
                true.into_lua_multi(lua)
            }
            "monster_add_spell" => {
                let n = monster_arg(lua, &args, op)?;
                let spell: i64 = arg(lua, &args, 1, op)?;
                let rounds: i64 = arg(lua, &args, 2, op)?;
                let value: Option<i64> = arg(lua, &args, 3, op)?;
                let Some(spl) = i16::try_from(spell)
                    .ok()
                    .and_then(|s| w.spells.get(&silvermere_types::ids::SpellNo(s)))
                else {
                    return Err(silvermere_script::mlua::Error::runtime(format!(
                        "add_spell: no spell {spell}"
                    )));
                };
                let (number, maxval) = (spl.number, spl.maxval);
                let value = value.map_or(i32::from(maxval), |v| {
                    v.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i32
                });
                let rounds = rounds.clamp(1, i64::from(i16::MAX)) as i32;
                w.active_monsters.touch(n);
                let Some(m) = w.active_monsters.peek_mut(n) else {
                    return false.into_lua_multi(lua);
                };
                let out = silvermere_rules::spells::add_spell_to_monster(
                    &mut m.spells,
                    number,
                    rounds,
                    value,
                );
                w.active_monsters.mark_dirty(n);
                out.is_success().into_lua_multi(lua)
            }
            "monster_resist" => {
                let n = monster_arg(lua, &args, op)?;
                let element: String = arg(lua, &args, 1, op)?;
                super::combat::monster_resist(w, n, &element)
                    .map_err(silvermere_script::mlua::Error::runtime)?
                    .into_lua_multi(lua)
            }
            "script_tier" => match self.tier {
                Tier::Blow => "blow",
                Tier::Action => "action",
                Tier::Event => "event",
                Tier::Long => "long",
                Tier::Load => "load",
            }
            .into_lua_multi(lua),
            "after_blow" => {
                w.script_after_blow += 1;
                ().into_lua_multi(lua)
            }
            "player_walk" => {
                let id = session_arg(lua, &args, op)?;
                let dir: String = arg(lua, &args, 1, op)?;
                if w.room_hooks.before > 0 {
                    return Err(silvermere_script::mlua::Error::runtime(
                        "p:walk: not in a before_enter or before_exit hook: refuse the move there, or walk the player from after_enter",
                    ));
                }
                let Some(one) = direction(&dir) else {
                    return Err(silvermere_script::mlua::Error::runtime(format!(
                        "p:walk: no direction `{dir}`"
                    )));
                };
                match crate::commands::movement::script_walk(w, id, one) {
                    Ok(d) => (true, direction_name(d)).into_lua_multi(lua),
                    Err(why) => (false, why).into_lua_multi(lua),
                }
            }
            "monster_walk" => {
                let n = monster_arg(lua, &args, op)?;
                let dir: String = arg(lua, &args, 1, op)?;
                let opts = crate::monsters::move_monster::WalkOpts {
                    forced: arg(lua, &args, 2, op)?,
                    quiet: arg(lua, &args, 3, op)?,
                    followers: arg(lua, &args, 4, op)?,
                    any_area: arg::<Option<bool>>(lua, &args, 5, op)?.unwrap_or(false),
                    any_map: arg::<Option<bool>>(lua, &args, 6, op)?.unwrap_or(false),
                };
                // the directions, space-separated, tried in order
                let mut dirs = vec![];
                for name in dir.split_whitespace() {
                    let Some(d) = direction(name) else {
                        return Err(silvermere_script::mlua::Error::runtime(format!(
                            "m:walk: no direction `{name}`"
                        )));
                    };
                    dirs.push(d);
                }
                match crate::monsters::move_monster::walk_monster(w, n, &dirs, opts) {
                    Ok(d) => (true, direction_name(d)).into_lua_multi(lua),
                    Err(why) => (false, why.word()).into_lua_multi(lua),
                }
            }
            // m:cast: as a cast from the monster's spell list (`cast_by_number`), with the
            // `monster_cast` hooks seeing c.kind == 'script'
            "monster_cast" => {
                let n = monster_arg(lua, &args, op)?;
                let spell: i64 = arg(lua, &args, 1, op)?;
                let level: Option<i64> = arg(lua, &args, 2, op)?;
                let target: Option<i64> = arg(lua, &args, 3, op)?;
                let Some(spell) = i16::try_from(spell)
                    .ok()
                    .map(silvermere_types::ids::SpellNo)
                    .filter(|s| w.spells.contains_key(s))
                else {
                    return Err(silvermere_script::mlua::Error::runtime(format!(
                        "m:cast: no spell {spell}"
                    )));
                };
                let Some(m) = w.active_monsters.peek(n) else {
                    return (false, "gone").into_lua_multi(lua);
                };
                let here = (m.map, m.room);
                let level = match level {
                    // a spell slot's level: 0 to 127
                    Some(l) if (0..=127).contains(&l) => l as u8,
                    Some(l) => {
                        return Err(silvermere_script::mlua::Error::runtime(format!(
                            "m:cast: the level is 0 to 127, not {l}"
                        )));
                    }
                    None => w
                        .monsters
                        .get(&m.knownnum)
                        .map_or(0, |k| k.level.min(127) as u8),
                };
                use crate::monsters::cast::CastAt;
                let at_monster: Option<bool> = arg(lua, &args, 4, op)?;
                let (at, there) = match target {
                    None => (CastAt::Nobody, Some(here)),
                    Some(t) if at_monster == Some(true) => {
                        let t =
                            silvermere_types::ids::ActiveMonsterId(i32::try_from(t).unwrap_or(0));
                        let there = w
                            .active_monsters
                            .peek(t)
                            .filter(|_| t != n)
                            .map(|o| (o.map, o.room));
                        (CastAt::Monster(t), there)
                    }
                    Some(id) => {
                        let id = SessionId(u16::try_from(id).unwrap_or(0));
                        let there = w
                            .session(id)
                            .filter(|_| w.is_in_game(id))
                            .and_then(|s| s.player())
                            .map(|p| (p.map, p.room));
                        (CastAt::Player(id), there)
                    }
                };
                if there != Some(here) {
                    return (false, "not here").into_lua_multi(lua);
                }
                let r = crate::monsters::cast::cast_by_number_at(
                    w,
                    n,
                    spell,
                    level,
                    at,
                    super::combat::MonsterCastKind::Script,
                );
                use crate::monsters::cast::MonsterCastResult as R;
                let off = matches!(r, R::Applied | R::KilledTarget);
                let word = if r == R::KilledTarget {
                    "killed"
                } else {
                    r.word()
                };
                (off, word).into_lua_multi(lua)
            }
            "monster_heal" => {
                let n = monster_arg(lua, &args, op)?;
                let amount: i64 = arg(lua, &args, 1, op)?;
                let amount = amount.clamp(0, i64::from(i16::MAX)) as i16;
                let Some(m) = w.active_monsters.peek_mut(n) else {
                    return 0.into_lua_multi(lua);
                };
                let before = m.hp;
                if m.hp < m.maxhp {
                    m.hp = m.hp.saturating_add(amount).min(m.maxhp);
                }
                let healed = i64::from(m.hp - before);
                if healed > 0 {
                    w.active_monsters.mark_dirty(n);
                }
                healed.into_lua_multi(lua)
            }
            "damage" => {
                let n = monster_arg(lua, &args, op)?;
                let amount: i64 = arg(lua, &args, 1, op)?;
                let element: Option<String> = arg(lua, &args, 2, op)?;
                let by: Option<i64> = arg(lua, &args, 3, op)?;
                let by = by.and_then(|b| u16::try_from(b).ok()).map(SessionId);
                let armour: Option<bool> = arg(lua, &args, 4, op)?;
                let amount = amount.clamp(0, i64::from(i16::MAX)) as i32;
                let (dealt, killed) = super::combat::damage_monster(
                    w,
                    n,
                    amount,
                    element.as_deref(),
                    by,
                    armour.unwrap_or(false),
                )
                .map_err(silvermere_script::mlua::Error::runtime)?;
                (dealt, killed).into_lua_multi(lua)
            }
            "player_attack" => {
                let id = session_arg(lua, &args, op)?;
                let target: i64 = arg(lua, &args, 1, op)?;
                if w.asking_attack {
                    return Err(silvermere_script::mlua::Error::runtime(
                        "p:attack: not in a before_attack hook: return the monster that takes the attack",
                    ));
                }
                i32::try_from(target)
                    .is_ok_and(|n| {
                        let m = silvermere_types::ids::ActiveMonsterId(n);
                        crate::commands::combat::script_attack(w, id, m)
                    })
                    .into_lua_multi(lua)
            }
            "extra_blow" | "queue_counter" => {
                let id = session_arg(lua, &args, op)?;
                let target: i64 = arg(lua, &args, 1, op)?;
                let mon = i32::try_from(target)
                    .map(silvermere_types::ids::ActiveMonsterId)
                    .map_err(|_| {
                        silvermere_script::mlua::Error::runtime(format!(
                            "{op}: no monster {target}"
                        ))
                    })?;
                let weapon: Option<i64> = arg(lua, &args, 2, op)?;
                let num = |i: usize| -> silvermere_script::mlua::Result<i32> {
                    let v: i64 = arg(lua, &args, i, op)?;
                    Ok(v.clamp(-1000, 1000) as i32)
                };
                let opts = super::combat::BlowOpts {
                    weapon: weapon
                        .and_then(|n| i32::try_from(n).ok())
                        .map(silvermere_types::ids::ItemNo),
                    hit_pct: num(3)?,
                    damage_pct: num(4)?,
                    crit_add: num(5)?,
                    dealt_pct: num(6)?.clamp(0, 100),
                };
                if op == "queue_counter" {
                    super::combat::queue_counter(w, id, mon, opts);
                    return ().into_lua_multi(lua);
                }
                let done = super::combat::extra_blow(w, id, mon, opts);
                // what the blow's hooks handed to sm.after_blow runs before the script goes on
                super::run_after_blow(w);
                match done {
                    Some(d) => (d.outcome, d.damage, d.killed, d.critical).into_lua_multi(lua),
                    None => ("none", 0, false, false).into_lua_multi(lua),
                }
            }
            "item_available" => {
                let n: i64 = arg(lua, &args, 0, op)?;
                let free = i32::try_from(n)
                    .ok()
                    .and_then(|n| w.items.get(&silvermere_types::ids::ItemNo(n)))
                    .is_some_and(|i| i.limit == 0 || i.active < i.limit);
                free.into_lua_multi(lua)
            }
            "give_item" => {
                let id = session_arg(lua, &args, op)?;
                let n: i64 = arg(lua, &args, 1, op)?;
                let Ok(item) = i32::try_from(n).map(silvermere_types::ids::ItemNo) else {
                    return "none".into_lua_multi(lua);
                };
                let Some(charges) = w.items.get(&item).map(|i| i.charges) else {
                    return "none".into_lua_multi(lua);
                };
                // as `giveitem` does: the pack, else the floor; a limited item with no copy
                // free goes nowhere
                if crate::items::inventory::add_item_to_inventory(w, id, item, -2) {
                    return "pack".into_lua_multi(lua);
                }
                let room = w.session(id).and_then(|s| s.player()).map(|p| {
                    silvermere_types::ids::RoomKey {
                        map: p.map,
                        room: p.room,
                    }
                });
                let placed = room.is_some_and(|r| {
                    crate::items::room_items::add_item_to_room(w, r, item, false, charges).is_some()
                });
                if placed { "floor" } else { "none" }.into_lua_multi(lua)
            }
            "take_item" => {
                let id = session_arg(lua, &args, op)?;
                let n: i64 = arg(lua, &args, 1, op)?;
                let count: i64 = arg(lua, &args, 2, op)?;
                let Ok(item) = i32::try_from(n).map(silvermere_types::ids::ItemNo) else {
                    return 0.into_lua_multi(lua);
                };
                let mut taken = 0i64;
                while taken < count
                    && crate::items::inventory::remove_item_from_inventory(w, id, item).is_some()
                {
                    taken += 1;
                }
                if taken > 0 {
                    crate::items::inventory::update_encumbrance(w, id);
                    crate::items::equip::recalc(w, id);
                }
                taken.into_lua_multi(lua)
            }
            "give_coins" => {
                let id = session_arg(lua, &args, op)?;
                let amounts = coins_arg(lua, &args, 1, op)?;
                give_coins(w, id, amounts).into_lua_multi(lua)
            }
            "take_coins" => {
                let id = session_arg(lua, &args, op)?;
                let price = as_coins(coins_arg(lua, &args, 1, op)?);
                // a purse is worth 32 bits of copper at most, so nobody could pay more
                let Some(price) = silvermere_rules::economy::checked_to_copper(price) else {
                    return Err(silvermere_script::mlua::Error::runtime(format!(
                        "p:take: a price is worth at most {} copper",
                        u32::MAX
                    )));
                };
                match take_coins(w, id, price) {
                    Some(coins) => (true, coins).into_lua_multi(lua),
                    None => false.into_lua_multi(lua),
                }
            }
            "drop_coins" => {
                let mon = monster_arg(lua, &args, op)?;
                let coins = as_coins(coins_arg(lua, &args, 1, op)?);
                let room = w
                    .active_monsters
                    .peek(mon)
                    .map(|m| silvermere_types::ids::RoomKey {
                        map: m.map,
                        room: m.room,
                    });
                room.is_some_and(|r| leave_coins(w, r, coins))
                    .into_lua_multi(lua)
            }
            "add_exp" => {
                let id = session_arg(lua, &args, op)?;
                let amount: i64 = arg(lua, &args, 1, op)?;
                let amount = i32::try_from(amount.max(0)).unwrap_or(i32::MAX);
                if w.session(id).and_then(|s| s.player()).is_none() {
                    return false.into_lua_multi(lua);
                }
                crate::progression::add_experience(w, id, amount, true)
                    .added
                    .into_lua_multi(lua)
            }
            "add_evil" => {
                let id = session_arg(lua, &args, op)?;
                let points: i64 = arg(lua, &args, 1, op)?;
                crate::evil::charge_evil(w, id, i16::try_from(points).unwrap_or(0))
                    .into_lua_multi(lua)
            }
            "drop_item" => {
                let mon = monster_arg(lua, &args, op)?;
                let n: i64 = arg(lua, &args, 1, op)?;
                let Ok(item) = i32::try_from(n).map(silvermere_types::ids::ItemNo) else {
                    return false.into_lua_multi(lua);
                };
                let Some(m) = w.active_monsters.peek(mon) else {
                    return false.into_lua_multi(lua);
                };
                let room = silvermere_types::ids::RoomKey {
                    map: m.map,
                    room: m.room,
                };
                let Some(charges) = w.items.get(&item).map(|i| i.charges) else {
                    return false.into_lua_multi(lua);
                };
                crate::items::room_items::add_item_to_room(w, room, item, false, charges)
                    .is_some()
                    .into_lua_multi(lua)
            }
            "spell_get" => {
                let n: i64 = arg(lua, &args, 0, op)?;
                let key: String = arg(lua, &args, 1, op)?;
                spell_field(w, lua, n, &key)?.into_lua_multi(lua)
            }
            "room_monsters" => {
                let id = session_arg(lua, &args, op)?;
                let ids: Vec<i64> = w
                    .session(id)
                    .and_then(|s| s.player())
                    .map(|p| silvermere_types::ids::RoomKey {
                        map: p.map,
                        room: p.room,
                    })
                    .and_then(|k| w.room_state.get(&k))
                    .map(|st| {
                        st.monsters
                            .iter()
                            .filter(|n| n.0 != 0)
                            .map(|n| i64::from(n.0))
                            .collect()
                    })
                    .unwrap_or_default();
                ids.into_lua_multi(lua)
            }
            "room_players" | "room_wild_monsters" | "room_spawn" | "room_cast" | "room_move"
            | "room_exits" | "room_flags" | "room_protect" | "room_tell" | "room_items"
            | "room_coins" | "room_drop" | "room_take" => {
                let key = room_arg(lua, &args, op)?;
                room_op(w, lua, op, key, &args)
            }
            "monster_get" => {
                let n: i64 = arg(lua, &args, 0, op)?;
                let key: String = arg(lua, &args, 1, op)?;
                monster_field(w, lua, n, &key)?.into_lua_multi(lua)
            }
            "monster_owner" => {
                let mon = monster_arg(lua, &args, op)?;
                crate::monsters::owned::owner_session(w, mon)
                    .map(|s| i64::from(s.0))
                    .into_lua_multi(lua)
            }
            "player_pets" => {
                let id = session_arg(lua, &args, op)?;
                let ids: Vec<i64> = crate::monsters::owned::owned_by(w, id)
                    .into_iter()
                    .map(|n| i64::from(n.0))
                    .collect();
                ids.into_lua_multi(lua)
            }
            "set_owner" => {
                let mon = monster_arg(lua, &args, op)?;
                let owner: Option<i64> = arg(lua, &args, 1, op)?;
                let owner = match owner {
                    None => None,
                    Some(n) => match u16::try_from(n) {
                        Ok(n) => Some(SessionId(n)),
                        Err(_) => return false.into_lua_multi(lua),
                    },
                };
                crate::monsters::owned::set_owner(w, mon, owner).into_lua_multi(lua)
            }
            "monster_attack" => {
                let mon = monster_arg(lua, &args, op)?;
                let target: Option<i64> = arg(lua, &args, 1, op)?;
                // two wild monsters fight only when the script says so
                let wild = arg::<Option<bool>>(lua, &args, 2, op)?.unwrap_or(false);
                let set = if wild {
                    crate::monsters::owned::set_wild_target
                } else {
                    crate::monsters::owned::set_target
                };
                match target {
                    None => {
                        crate::monsters::owned::stop(w, mon);
                        true.into_lua_multi(lua)
                    }
                    Some(t) => match i32::try_from(t) {
                        Ok(t) => {
                            let t = silvermere_types::ids::ActiveMonsterId(t);
                            let ok = set(w, mon, t);
                            // the kill pays nobody, whichever of the two it is
                            if ok && arg::<Option<bool>>(lua, &args, 3, op)?.unwrap_or(false) {
                                crate::monsters::owned::set_unpaid(w, mon, t);
                            }
                            // and it goes on with nobody there
                            if ok && arg::<Option<bool>>(lua, &args, 4, op)?.unwrap_or(false) {
                                crate::monsters::owned::set_unseen(w, mon);
                            }
                            ok.into_lua_multi(lua)
                        }
                        Err(_) => false.into_lua_multi(lua),
                    },
                }
            }
            "monster_target" => {
                let mon = monster_arg(lua, &args, op)?;
                crate::monsters::owned::target_of(w, mon)
                    .map(|n| i64::from(n.0))
                    .into_lua_multi(lua)
            }
            "set_bonus" => {
                let mon = monster_arg(lua, &args, op)?;
                let mut v = [0i32; 8];
                for (i, slot) in v.iter_mut().enumerate() {
                    let n: i64 = arg(lua, &args, i + 1, op)?;
                    *slot = n.clamp(-1_000_000, 1_000_000) as i32;
                }
                let [
                    hp_pct,
                    hp,
                    damage_pct,
                    damage,
                    accuracy_pct,
                    accuracy,
                    ac_pct,
                    ac,
                ] = v;
                let bonus = crate::monsters::bonus::MonsterBonus {
                    hp_pct,
                    hp,
                    damage_pct,
                    damage,
                    accuracy_pct,
                    accuracy,
                    ac_pct,
                    ac,
                };
                crate::monsters::bonus::set_bonus(w, mon, bonus).into_lua_multi(lua)
            }
            "monster_bonus" => {
                let mon = monster_arg(lua, &args, op)?;
                if w.active_monsters.peek(mon).is_none() {
                    return Value::Nil.into_lua_multi(lua);
                }
                let b = crate::monsters::bonus::bonus_of(w, mon);
                vec![
                    b.hp_pct,
                    b.hp,
                    b.damage_pct,
                    b.damage,
                    b.accuracy_pct,
                    b.accuracy,
                    b.ac_pct,
                    b.ac,
                ]
                .into_lua_multi(lua)
            }
            "anger" => {
                let mon = monster_arg(lua, &args, op)?;
                let n: i64 = arg(lua, &args, 1, op)?;
                match u16::try_from(n) {
                    Ok(n) => crate::combat::attack::anger(w, mon, SessionId(n)).into_lua_multi(lua),
                    Err(_) => false.into_lua_multi(lua),
                }
            }
            "set_display_name" => {
                let mon = monster_arg(lua, &args, op)?;
                let name: Option<String> = arg(lua, &args, 1, op)?;
                crate::monsters::owned::set_display_name(w, mon, name.as_deref())
                    .into_lua_multi(lua)
            }
            "pin" => {
                let mon = monster_arg(lua, &args, op)?;
                let on: bool = arg(lua, &args, 1, op)?;
                if w.active_monsters.peek(mon).is_none() {
                    return false.into_lua_multi(lua);
                }
                if on {
                    w.active_monsters.pin(mon);
                } else {
                    w.active_monsters.unpin(mon);
                }
                true.into_lua_multi(lua)
            }
            "despawn" => {
                let mon = monster_arg(lua, &args, op)?;
                let reason: Option<String> = arg(lua, &args, 1, op)?;
                let gone = crate::monsters::owned::despawn(w, mon);
                if gone {
                    tracing::debug!(
                        target: "silvermere::script",
                        monster = mon.0,
                        reason = reason.as_deref().unwrap_or(""),
                        "monster despawned"
                    );
                }
                gone.into_lua_multi(lua)
            }
            "spawn" => {
                let kind: i64 = arg(lua, &args, 0, op)?;
                let owner = {
                    let n: i64 = arg(lua, &args, 1, op)?;
                    u16::try_from(n).map(SessionId).map_err(|_| {
                        silvermere_script::mlua::Error::runtime(format!("{op}: no player {n}"))
                    })?
                };
                let map: Option<i64> = arg(lua, &args, 2, op)?;
                let room: Option<i64> = arg(lua, &args, 3, op)?;
                let hp: Option<i64> = arg(lua, &args, 4, op)?;
                // the owner's room unless told otherwise
                let Some(here) = w.session(owner).and_then(|s| s.player()).map(|p| {
                    silvermere_types::ids::RoomKey {
                        map: p.map,
                        room: p.room,
                    }
                }) else {
                    return ().into_lua_multi(lua);
                };
                let key = match (
                    map.map(u32::try_from).transpose(),
                    room.map(u32::try_from).transpose(),
                ) {
                    (Ok(m), Ok(r)) => silvermere_types::ids::RoomKey {
                        map: m.map_or(here.map, silvermere_types::ids::MapId),
                        room: r.map_or(here.room, silvermere_types::ids::RoomId),
                    },
                    _ => return ().into_lua_multi(lua),
                };
                let Ok(kind) = i32::try_from(kind).map(silvermere_types::ids::MonsterNo) else {
                    return ().into_lua_multi(lua);
                };
                let hp = hp.map(|h| h.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32);
                crate::monsters::owned::spawn_owned(w, kind, key, owner, hp)
                    .map(|n| i64::from(n.0))
                    .into_lua_multi(lua)
            }
            "get_mod" | "set_mod" => {
                let id = session_arg(lua, &args, op)?;
                let name: String = arg(lua, &args, 1, op)?;
                let Some(userid) = w
                    .session(id)
                    .and_then(|s| s.player())
                    .map(|p| p.userid.clone())
                else {
                    return ().into_lua_multi(lua);
                };
                if op == "get_mod" {
                    let m = w.script_mods.get(&userid).copied().unwrap_or_default();
                    return match name.as_str() {
                        "resist" => m.resist.into_lua_multi(lua),
                        _ => Err(silvermere_script::mlua::Error::runtime(format!(
                            "no character modifier `{name}`"
                        ))),
                    };
                }
                let value: i64 = arg(lua, &args, 2, op)?;
                let value = value.clamp(-100, 100) as i32;
                let m = w.script_mods.entry(userid.clone()).or_default();
                match name.as_str() {
                    "resist" => m.resist = value,
                    _ => {
                        return Err(silvermere_script::mlua::Error::runtime(format!(
                            "no character modifier `{name}`"
                        )));
                    }
                }
                if *m == crate::world::ScriptMods::default() {
                    w.script_mods.remove(&userid);
                }
                ().into_lua_multi(lua)
            }
            "saved_get" => {
                let id = session_arg(lua, &args, op)?;
                let key = SavedKey::new(lua, &args, op)?;
                let Some(account) = account_of(w, id) else {
                    return ().into_lua_multi(lua);
                };
                let mut value = w
                    .script_state
                    .get(&account)
                    .and_then(|m| m.get(&key.stored))
                    .cloned();
                if value.is_none() && key.takes_over(w, account) {
                    value = take_over_saved(w, account, &key);
                }
                match value {
                    Some(text) => silvermere_script::saved::decode(lua, &text)?.into_lua_multi(lua),
                    None => ().into_lua_multi(lua),
                }
            }
            "saved_keys" => {
                let id = session_arg(lua, &args, op)?;
                let scope = saved_scope(lua, &args, 1, op)?;
                let keys: Vec<String> = account_of(w, id)
                    .and_then(|a| w.script_state.get(&a))
                    .map(|m| m.keys().filter_map(|k| scoped_key(&scope, k)).collect())
                    .unwrap_or_default();
                keys.into_lua_multi(lua)
            }
            "saved_set" => {
                let id = session_arg(lua, &args, op)?;
                let key = SavedKey::new(lua, &args, op)?;
                if !key.own {
                    return Err(silvermere_script::mlua::Error::runtime(format!(
                        "sm.saved: pack `{}`'s values can only be read by other scripts",
                        key.pack.as_deref().unwrap_or("")
                    )));
                }
                let raw = args.get(2).cloned().unwrap_or(Value::Nil);
                let limits = w.script_store_limits;
                let value = silvermere_script::saved::encode(&raw, limits.value).map_err(|e| {
                    silvermere_script::mlua::Error::runtime(format!("sm.saved: {}: {e}", key.bare))
                })?;
                let Some(account) = account_of(w, id) else {
                    return ().into_lua_multi(lua);
                };
                if let Some(v) = &value {
                    let empty = std::collections::BTreeMap::new();
                    let map = w.script_state.get(&account).unwrap_or(&empty);
                    check_total(
                        map,
                        &key,
                        v,
                        limits.per_character,
                        "sm.saved",
                        "this character",
                        "character_kb",
                    )?;
                }
                // a pack writing a key it never read still takes the bare one's place
                let take = key.takes_over(w, account);
                if key.pack.is_none() {
                    w.script_saved_loose.insert((account, key.bare.clone()));
                }
                put_saved(w, account, &key.stored, value);
                if take {
                    put_saved(w, account, &key.bare, None);
                }
                ().into_lua_multi(lua)
            }
            "store_get" | "store_put" | "store_delete" | "store_rows" => {
                store_op(w, lua, op, &args)
            }
            "saved_world_get" => {
                let key = SavedKey::from(lua, &args, 0, 2, op, "sm.saved_world")?;
                match w.script_world_state.get(&key.stored) {
                    Some(text) => silvermere_script::saved::decode(lua, text)?.into_lua_multi(lua),
                    None => ().into_lua_multi(lua),
                }
            }
            "saved_world_keys" => {
                let scope = saved_scope(lua, &args, 0, op)?;
                let keys: Vec<String> = w
                    .script_world_state
                    .keys()
                    .filter_map(|k| scoped_key(&scope, k))
                    .collect();
                keys.into_lua_multi(lua)
            }
            "saved_world_set" => {
                let key = SavedKey::from(lua, &args, 0, 2, op, "sm.saved_world")?;
                if !key.own {
                    return Err(silvermere_script::mlua::Error::runtime(format!(
                        "sm.saved_world: pack `{}`'s values can only be read by other scripts",
                        key.pack.as_deref().unwrap_or("")
                    )));
                }
                let raw = args.get(1).cloned().unwrap_or(Value::Nil);
                let limits = w.script_store_limits;
                let value = silvermere_script::saved::encode(&raw, limits.value).map_err(|e| {
                    silvermere_script::mlua::Error::runtime(format!(
                        "sm.saved_world: {}: {e}",
                        key.bare
                    ))
                })?;
                if let Some(v) = &value {
                    check_total(
                        &w.script_world_state,
                        &key,
                        v,
                        limits.per_world,
                        "sm.saved_world",
                        "the world",
                        "world_kb",
                    )?;
                }
                let changed = match &value {
                    Some(v) => {
                        w.script_world_state
                            .insert(key.stored.clone(), v.clone())
                            .as_ref()
                            != Some(v)
                    }
                    None => w.script_world_state.remove(&key.stored).is_some(),
                };
                if changed {
                    w.outbox.push(crate::event_loop::EngineOutput::Persist(
                        crate::event_loop::PersistRequest::ScriptWorldState {
                            key: key.stored,
                            value,
                        },
                    ));
                }
                ().into_lua_multi(lua)
            }
            _ => Err(silvermere_script::mlua::Error::runtime(format!(
                "no world operation `{op}`"
            ))),
        }
    }
}

/// `sm.store(name):get / put / delete / rows`: the calling pack's store `name`. A
/// character-level store's first argument is the player.
fn store_op(
    w: &mut World,
    lua: &Lua,
    op: &str,
    args: &MultiValue,
) -> silvermere_script::mlua::Result<MultiValue> {
    use crate::pack_store as ps;
    let rt = silvermere_script::mlua::Error::runtime;
    let name: String = arg(lua, args, 0, op)?;
    let Some(pack) = silvermere_script::define::script_pack(lua) else {
        return Err(rt(format!(
            "sm.store('{name}'): stores belong to packs, and this script isn't in one"
        )));
    };
    let Some(store) = w.pack_stores.get(&pack, &name) else {
        return Err(rt(format!(
            "sm.store('{name}'): pack `{pack}` has no store `{name}` ([data.stores] in its pack.toml, with scripts.tables.enabled on)"
        )));
    };
    let def = store.def.clone();
    let rest: Vec<Value> = args.iter().skip(1).cloned().collect();
    // a character-level store: the player first, for their character's rows
    let (account, rest) = if def.character.is_some() {
        let who = rest.first().cloned().unwrap_or(Value::Nil);
        let id = match &who {
            Value::Table(t) => t.raw_get::<Option<i64>>("id")?,
            Value::Integer(n) => Some(*n),
            _ => None,
        }
        .and_then(|n| u16::try_from(n).ok())
        .map(SessionId);
        let Some(account) = id.and_then(|id| account_of(w, id)) else {
            return Err(rt(format!(
                "sm.store('{name}'): it's kept by character, so a player comes first (:{}(p, ...))",
                op.trim_start_matches("store_")
            )));
        };
        if !w.pack_stores.is_loaded(account) {
            return Err(rt(format!(
                "sm.store('{name}'): this character's rows aren't loaded (they load at login)"
            )));
        }
        (Some(account), rest[1..].to_vec())
    } else {
        (None, rest)
    };
    let store = w.pack_stores.get_mut(&pack, &name).expect("found above");
    match op {
        "store_get" => {
            let key = ps::key_from_lua(&def, &rest).map_err(rt)?;
            match store.get(account, &key) {
                Some(row) => ps::row_to_lua(lua, &def, row)?.into_lua_multi(lua),
                None => Value::Nil.into_lua_multi(lua),
            }
        }
        "store_rows" => {
            let list = lua.create_table()?;
            for (i, (key, row)) in store.rows(account).enumerate() {
                let e = lua.create_table()?;
                e.raw_set(1, ps::key_to_lua(lua, key)?)?;
                e.raw_set(2, ps::row_to_lua(lua, &def, row)?)?;
                list.raw_set(i + 1, e)?;
            }
            list.into_lua_multi(lua)
        }
        "store_put" => {
            let Some(Value::Table(t)) = rest.first() else {
                return Err(rt(format!(
                    "sm.store('{name}'):put takes a row, a table by column name"
                )));
            };
            let row = ps::row_from_lua(&def, t).map_err(rt)?;
            let change = store.put(account, row).map_err(rt)?;
            w.outbox.push(crate::event_loop::EngineOutput::Persist(
                crate::event_loop::PersistRequest::PackRow {
                    store: def,
                    account,
                    op: change,
                },
            ));
            ().into_lua_multi(lua)
        }
        _ => {
            let key = ps::key_from_lua(&def, &rest).map_err(rt)?;
            let Some(change) = store.delete(account, &key) else {
                return false.into_lua_multi(lua);
            };
            w.outbox.push(crate::event_loop::EngineOutput::Persist(
                crate::event_loop::PersistRequest::PackRow {
                    store: def,
                    account,
                    op: change,
                },
            ));
            true.into_lua_multi(lua)
        }
    }
}

/// An `sm.saved` key as the store keeps it: the pack's name before it (`armsman:tactic`), or
/// bare for a loose script (design/script-store.md).
struct SavedKey {
    /// The key as stored.
    stored: String,
    /// The key the script gave.
    bare: String,
    /// The pack whose value it is, if any.
    pack: Option<String>,
    /// Whether it's the calling script's own value (not another pack's, read by name).
    own: bool,
}

impl SavedKey {
    /// From an operation's arguments: the session, the key, the value (for a write), then
    /// the pack a script named with `sm.saved(p, pack)`, if any.
    fn new(lua: &Lua, args: &MultiValue, op: &str) -> silvermere_script::mlua::Result<SavedKey> {
        SavedKey::from(lua, args, 1, 3, op, "sm.saved")
    }

    /// The key from argument `key_at` and the named pack from argument `pack_at`; `what`
    /// names the call in errors.
    fn from(
        lua: &Lua,
        args: &MultiValue,
        key_at: usize,
        pack_at: usize,
        op: &str,
        what: &str,
    ) -> silvermere_script::mlua::Result<SavedKey> {
        let bare: String = arg(lua, args, key_at, op)?;
        if bare.is_empty() || bare.len() > 64 || bare.contains(':') {
            return Err(silvermere_script::mlua::Error::runtime(format!(
                "{what}: `{bare}`: a key is 1-64 characters, with no `:`"
            )));
        }
        let caller = silvermere_script::define::script_pack(lua);
        let named: Option<String> = arg(lua, args, pack_at, op)?;
        if let Some(p) = &named
            && !silvermere_script::pack::valid_pack_name(p)
        {
            return Err(silvermere_script::mlua::Error::runtime(format!(
                "{what}: `{p}` isn't a pack name"
            )));
        }
        let own = named.is_none() || named == caller;
        let pack = named.or(caller);
        Ok(SavedKey {
            stored: silvermere_script::ids::scoped(pack.as_deref(), &bare),
            bare,
            pack,
            own,
        })
    }

    /// Whether the calling pack takes over the bare key's value: it's the pack's own key,
    /// the bare key has a value, and no loose script has written it since the start.
    fn takes_over(&self, w: &World, account: silvermere_types::ids::AccountId) -> bool {
        self.own
            && self.pack.is_some()
            && w.script_state
                .get(&account)
                .is_some_and(|m| m.contains_key(&self.bare))
            && !w.script_saved_loose.contains(&(account, self.bare.clone()))
    }
}

/// Whose keys `s:keys()` lists: the pack named by `sm.saved(p, pack)` (argument `i`), else
/// the calling script's pack; `None` for a loose script's bare keys.
fn saved_scope(
    lua: &Lua,
    args: &MultiValue,
    i: usize,
    op: &str,
) -> silvermere_script::mlua::Result<Option<String>> {
    let named: Option<String> = arg(lua, args, i, op)?;
    match named {
        Some(p) if !silvermere_script::pack::valid_pack_name(&p) => Err(
            silvermere_script::mlua::Error::runtime(format!("sm.saved: `{p}` isn't a pack name")),
        ),
        Some(p) => Ok(Some(p)),
        None => Ok(silvermere_script::define::script_pack(lua)),
    }
}

/// The script's key for stored key `k` if it belongs to `scope` (a pack, or `None` for
/// loose scripts' bare keys).
fn scoped_key(scope: &Option<String>, k: &str) -> Option<String> {
    match (scope, k.split_once(':')) {
        (Some(p), Some((kp, rest))) if kp == p => Some(rest.to_string()),
        (None, None) => Some(k.to_string()),
        _ => None,
    }
}

/// Refuses setting `key` to `value` when the pack's values in `map` (a loose script's: the
/// bare keys) would then be more than `max` bytes, keys and values together. A write that
/// doesn't grow the total is let through, so values saved under a higher limit can still
/// shrink.
fn check_total(
    map: &std::collections::BTreeMap<String, String>,
    key: &SavedKey,
    value: &str,
    max: usize,
    what: &str,
    whose: &str,
    setting: &str,
) -> silvermere_script::mlua::Result<()> {
    let mut before = 0;
    let mut old = 0;
    for (k, v) in map {
        if scoped_key(&key.pack, k).is_none() {
            continue;
        }
        before += k.len() + v.len();
        if *k == key.stored {
            old = k.len() + v.len();
        }
    }
    let after = before - old + key.stored.len() + value.len();
    if after > max && after > before {
        let owner = match &key.pack {
            Some(p) => format!("pack `{p}`'s"),
            None => "loose scripts'".to_string(),
        };
        return Err(silvermere_script::mlua::Error::runtime(format!(
            "{what}: {}: {owner} values for {whose} would be {after} bytes, and the most is {} ([scripts.store] {setting})",
            key.bare,
            silvermere_script::saved::size_text(max)
        )));
    }
    Ok(())
}

/// Moves the bare key's value to the pack's key, and returns it.
fn take_over_saved(
    w: &mut World,
    account: silvermere_types::ids::AccountId,
    key: &SavedKey,
) -> Option<String> {
    let value = w.script_state.get(&account)?.get(&key.bare).cloned()?;
    put_saved(w, account, &key.stored, Some(value.clone()));
    put_saved(w, account, &key.bare, None);
    Some(value)
}

/// Sets (or with `None` removes) one saved value, and queues the database write if it
/// changed.
fn put_saved(
    w: &mut World,
    account: silvermere_types::ids::AccountId,
    key: &str,
    value: Option<String>,
) {
    let map = w.script_state.entry(account).or_default();
    let changed = match &value {
        Some(v) => map.insert(key.to_string(), v.clone()).as_ref() != Some(v),
        None => map.remove(key).is_some(),
    };
    if map.is_empty() {
        w.script_state.remove(&account);
    }
    if changed {
        w.outbox.push(crate::event_loop::EngineOutput::Persist(
            crate::event_loop::PersistRequest::ScriptState {
                account,
                key: key.to_string(),
                value,
            },
        ));
    }
}

/// A worn location by its name (`"OffHand"`, `"Torso"`, any case).
fn worn_location(name: &str) -> Option<silvermere_types::enums::WornLocation> {
    silvermere_types::enums::WornLocation::ALL
        .iter()
        .copied()
        .find(|l| format!("{l:?}").eq_ignore_ascii_case(name))
}

fn enum_name(v: impl std::fmt::Debug) -> String {
    format!("{v:?}")
}

/// One field of an item handle; nil for an item the world lacks or an unknown field.
fn item_field(w: &World, lua: &Lua, n: i64, key: &str) -> silvermere_script::mlua::Result<Value> {
    let Some(it) = i32::try_from(n)
        .ok()
        .and_then(|n| w.items.get(&silvermere_types::ids::ItemNo(n)))
    else {
        return Ok(Value::Nil);
    };
    let int = |v: i64| Ok(Value::Integer(v));
    match key {
        "name" => it.name.as_str().into_lua(lua),
        "type" => enum_name(it.item_type).into_lua(lua),
        "worn" => enum_name(it.worn).into_lua(lua),
        "weapon_type" => enum_name(it.wpntype).into_lua(lua),
        "armour_type" => enum_name(it.armtype).into_lua(lua),
        "mindmg" => int(i64::from(it.mindmg)),
        "maxdmg" => int(i64::from(it.maxdmg)),
        "speed" => int(i64::from(it.speed)),
        "accuracy" => int(i64::from(it.accuracy)),
        "ac" => int(i64::from(it.ac)),
        "dr" => int(i64::from(it.dr)),
        "strreq" => int(i64::from(it.strreq)),
        "weight" => int(i64::from(it.weight)),
        "limit" => int(i64::from(it.limit)),
        "cost" => int(i64::from(it.cost)),
        _ => Ok(Value::Nil),
    }
}

/// What a monster's spell does to whoever it hits at a cast level, least and most: its range,
/// or the amount its damage has of its own. `(0, 0)` for one that does no damage.
fn spell_harm(w: &World, n: silvermere_types::ids::SpellNo, level: i32) -> (i32, i32) {
    use silvermere_types::enums::Ability;
    let Some(s) = w.spells.get(&n) else {
        return (0, 0);
    };
    let harm = s.abilities.iter().find(|(a, _)| {
        matches!(
            a,
            Ability::DamageNoArmour | Ability::DamageArmour | Ability::StealHp
        )
    });
    match harm {
        None => (0, 0),
        Some((_, 0)) => {
            let r = silvermere_rules::spells::apply_monster::monster_amount_range(s, level);
            (r.min, r.max)
        }
        Some((_, v)) => (i32::from(*v), i32::from(*v)),
    }
}

/// One field of a monster kind's handle (`sm.monster_kind`), as `sm.define.monster` spells it.
/// `number` is nil for a kind the world lacks; an unknown field is an error.
fn kind_field(w: &World, lua: &Lua, n: i64, key: &str) -> silvermere_script::mlua::Result<Value> {
    use silvermere_types::enums::MonsterAttackType;
    let Some(k) = i32::try_from(n)
        .ok()
        .and_then(|n| w.monsters.get(&silvermere_types::ids::MonsterNo(n)))
    else {
        return Ok(Value::Nil);
    };
    let int = |v: i64| Ok(Value::Integer(v));
    // the record's percents add up; a script gets each one's own
    let share = |pct: u8, before: &mut u8| {
        let own = pct.saturating_sub(*before);
        *before = pct.max(*before);
        i64::from(own)
    };
    match key {
        "number" => int(i64::from(k.number.0)),
        "name" => k.name.as_str().into_lua(lua),
        "level" => int(i64::from(k.level)),
        "exp" => int(i64::from(k.exp)),
        "maxhp" => int(i64::from(k.maxhp)),
        "hpregen" => int(i64::from(k.hpregen)),
        "energy" => int(i64::from(k.energy)),
        "ac" => int(i64::from(k.ac)),
        "dr" => int(i64::from(k.dr)),
        "magicres" => int(i64::from(k.magicres)),
        "bsdefense" => int(i64::from(k.bsdefense)),
        "alignment" => enum_name(k.alignment).into_lua(lua),
        "montype" => enum_name(k.montype).into_lua(lua),
        "group" => int(i64::from(k.group)),
        "grouprole" => enum_name(k.grouprole).into_lua(lua),
        "maxfollow" => int(i64::from(k.maxfollow)),
        "followpct" => int(i64::from(k.followpct)),
        "charmlvl" => int(i64::from(k.charmlvl)),
        "charmres" => int(i64::from(k.charmres)),
        "undead" => (k.undead != 0).into_lua(lua),
        "maxalive" => int(i64::from(k.maxalive)),
        "alive" => int(i64::from(k.curalive)),
        "regenhrs" => int(i64::from(k.regenhrs)),
        "genindex" => int(i64::from(k.genindex)),
        "attacks" => {
            let list = lua.create_table()?;
            let mut before = 0;
            for a in &k.attacks {
                let pct = share(a.pct, &mut before);
                if a.kind == MonsterAttackType::None || pct == 0 {
                    continue;
                }
                let t = lua.create_table()?;
                t.raw_set("type", enum_name(a.kind).to_ascii_lowercase())?;
                t.raw_set("pct", pct)?;
                t.raw_set("energy", a.energy)?;
                if a.kind == MonsterAttackType::Spell {
                    let spell = silvermere_types::ids::SpellNo(a.accuracy);
                    let (min, max) = spell_harm(w, spell, i32::from(a.max));
                    t.raw_set("spell", spell.0)?;
                    t.raw_set("chance", a.min)?;
                    t.raw_set("level", a.max)?;
                    t.raw_set("min", min)?;
                    t.raw_set("max", max)?;
                } else {
                    t.raw_set("accuracy", a.accuracy)?;
                    t.raw_set("min", a.min)?;
                    t.raw_set("max", a.max)?;
                    if a.hitspell.0 != 0 {
                        t.raw_set("hitspell", a.hitspell.0)?;
                    }
                }
                list.raw_push(t)?;
            }
            list.into_lua(lua)
        }
        "spells" => {
            let list = lua.create_table()?;
            let mut before = 0;
            for s in &k.spells {
                let pct = share(s.pct, &mut before);
                if s.spell.0 == 0 || pct == 0 {
                    continue;
                }
                let (min, max) = spell_harm(w, s.spell, i32::from(s.level));
                let t = lua.create_table()?;
                t.raw_set("spell", s.spell.0)?;
                t.raw_set("pct", pct)?;
                t.raw_set("level", s.level)?;
                t.raw_set("min", min)?;
                t.raw_set("max", max)?;
                list.raw_push(t)?;
            }
            list.into_lua(lua)
        }
        _ => Err(silvermere_script::mlua::Error::runtime(format!(
            "a monster kind has no `{key}`"
        ))),
    }
}

/// One field of a monster handle; nil for a monster no longer in the world.
fn monster_field(
    w: &World,
    lua: &Lua,
    n: i64,
    key: &str,
) -> silvermere_script::mlua::Result<Value> {
    let Some(m) = i32::try_from(n).ok().and_then(|n| {
        w.active_monsters
            .peek(silvermere_types::ids::ActiveMonsterId(n))
    }) else {
        return Ok(Value::Nil);
    };
    let int = |v: i64| Ok(Value::Integer(v));
    match key {
        "name" => m.name.as_str().into_lua(lua),
        // its kind's name, whatever name it's shown by
        "kind_name" => w
            .monsters
            .get(&m.knownnum)
            .map_or(m.name.as_str(), |k| k.name.as_str())
            .into_lua(lua),
        "number" => int(i64::from(m.knownnum.0)),
        "level" => int(i64::from(m.level)),
        "hp" => int(i64::from(m.hp)),
        "maxhp" => int(i64::from(m.maxhp)),
        // hit points it heals each slow tick (every 30 seconds)
        "hpregen" => int(i64::from(m.hpregen)),
        "ac" => int(i64::from(m.ac)),
        "dr" => int(i64::from(m.dr)),
        "map" => int(i64::from(m.map.0)),
        "room" => int(i64::from(m.room.0)),
        "spawn_room" => int(i64::from(m.genroom.0)),
        // the coins it carries, which it drops when it dies
        "cash" => {
            let t = lua.create_table()?;
            t.raw_set("copper", m.cash.copper)?;
            t.raw_set("silver", m.cash.silver)?;
            t.raw_set("gold", m.cash.gold)?;
            t.raw_set("platinum", m.cash.platinum)?;
            t.raw_set("runic", m.cash.runic)?;
            t.into_lua(lua)
        }
        "pinned" => w.active_monsters.is_pinned(m.number).into_lua(lua),
        // the hours its kind waits to come back after a kill (0: no wait), for packs that
        // treat a boss apart
        "regenhrs" => int(w
            .monsters
            .get(&m.knownnum)
            .map_or(0, |k| i64::from(k.regenhrs))),
        // the kind's stock experience value, for packs that rank monsters
        "level_value" => int(w.monsters.get(&m.knownnum).map_or(0, |k| i64::from(k.exp))),
        // the level a player needs to charm its kind; 999 and above: never
        "charm_level" => int(w
            .monsters
            .get(&m.knownnum)
            .map_or(0, |k| i64::from(k.charmlvl))),
        // whether its kind is undead, as its record says
        "undead" => w
            .monsters
            .get(&m.knownnum)
            .is_some_and(|k| k.undead != 0)
            .into_lua(lua),
        "down" => m
            .flags
            .contains(silvermere_types::flags::ActiveMonsterFlags::DOWN)
            .into_lua(lua),
        _ => Ok(Value::Nil),
    }
}

/// One field of a spell handle; nil for a spell the world lacks.
fn spell_field(w: &World, lua: &Lua, n: i64, key: &str) -> silvermere_script::mlua::Result<Value> {
    let Some(s) = i16::try_from(n)
        .ok()
        .and_then(|n| w.spells.get(&silvermere_types::ids::SpellNo(n)))
    else {
        return Ok(Value::Nil);
    };
    let int = |v: i64| Ok(Value::Integer(v));
    match key {
        "name" => s.name.as_str().into_lua(lua),
        "short" => s.shortnm.as_str().into_lua(lua),
        "energy" => int(i64::from(s.energy)),
        "mana" => int(i64::from(s.mana)),
        "diff" => int(i64::from(s.diff)),
        "level" => int(i64::from(s.level)),
        "type" => enum_name(s.spell_type).into_lua(lua),
        "target" => enum_name(s.target).into_lua(lua),
        "element" => enum_name(s.element).into_lua(lua),
        // whether it does damage: what a blow-replacing cast must do
        "damages" => s
            .abilities
            .iter()
            .any(|&(a, _)| {
                matches!(
                    a,
                    silvermere_types::enums::Ability::DamageNoArmour
                        | silvermere_types::enums::Ability::DamageArmour
                        | silvermere_types::enums::Ability::StealHp
                )
            })
            .into_lua(lua),
        _ => Ok(Value::Nil),
    }
}

/// The account of the character on `id`.
fn account_of(w: &World, id: SessionId) -> Option<silvermere_types::ids::AccountId> {
    w.session(id).and_then(|s| s.account.as_ref()).map(|a| a.id)
}

/// One field of a player handle; nil for a player not in the game or an unknown field.
fn player_field(
    w: &World,
    lua: &Lua,
    id: SessionId,
    key: &str,
) -> silvermere_script::mlua::Result<Value> {
    let Some(p) = w.session(id).and_then(|s| s.player()) else {
        return Ok(Value::Nil);
    };
    let int = |n: i64| Ok(Value::Integer(n));
    match key {
        "name" => p.firstname.as_str().into_lua(lua),
        "full_name" => format!("{} {}", p.firstname, p.lastname)
            .trim()
            .into_lua(lua),
        "level" => int(i64::from(p.level)),
        "class" => int(i64::from(p.class.0)),
        "class_name" => w
            .classes
            .get(&p.class)
            .map(|c| c.name.clone())
            .into_lua(lua),
        "race" => int(i64::from(p.race.0)),
        "hp" => int(i64::from(p.hp)),
        "maxhp" => int(i64::from(p.maxhp)),
        "mana" => int(i64::from(p.mana)),
        "maxmana" => int(i64::from(p.maxmana)),
        "energy" => int(i64::from(p.energy)),
        "maxenergy" => int(i64::from(p.maxenergy)),
        "map" => int(i64::from(p.map.0)),
        "room" => int(i64::from(p.room.0)),
        "str" => int(i64::from(p.str)),
        "int" => int(i64::from(p.intel)),
        "wil" => int(i64::from(p.wil)),
        "agi" => int(i64::from(p.agi)),
        "hea" => int(i64::from(p.hea)),
        "cha" => int(i64::from(p.cha)),
        "evil" => int(i64::from(p.evil)),
        "spellcast" => int(i64::from(p.spellcast)),
        // the possessive pronoun combat lines use: his, her or its
        "his" => crate::combat::possessive_pronoun(Some(p)).into_lua(lua),
        // an operator: the sysop or a game operator, as the SYSOP command allows
        "sysop" => w
            .session(id)
            .is_some_and(|s| s.flags.sysop || s.flags.gameop)
            .into_lua(lua),
        // the monster the player's auto-combat is against, while it goes on: an ended fight
        // keeps its entry's target, a number a later monster may be given
        "target" => match w.autocombat.entry(id).target {
            Some(crate::combat::AutoTarget::Monster(m))
                if w.is_in_game(id) && crate::combat::is_inside_autocombat(w, id) =>
            {
                int(i64::from(m.0))
            }
            _ => Ok(Value::Nil),
        },
        "exp" => int(i64::from(p.exp)),
        "weapon" => int(i64::from(p.weapon.0)),
        _ => Ok(Value::Nil),
    }
}
