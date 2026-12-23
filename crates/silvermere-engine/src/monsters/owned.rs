//! Owned monsters (design/pets.md): an active monster a script gave an owner, a character.
//! The engine has no pet rules; it keeps owned monsters apart from the wild ones in a few
//! ways, and the packs build pets on that.
//!
//! - **Spawn counts.** An owned monster counts toward neither its kind's `maxalive` nor
//!   its generating room's `maxmonsters` (nor an area's count), so the room spawns another
//!   wild one. A monster that becomes owned is taken off those counts; one that becomes
//!   wild again is counted in the room it's in, which becomes its generating room.
//! - **Nothing to win.** It carries no items, no coins and no experience: a monster that
//!   becomes owned loses them (its limited items go back to the world), so killing it gives
//!   nothing, and no `monster_loot` hook runs for it.
//! - **It keeps still.** It doesn't wander, hunt or pick fights by the stock rules.
//! - **Never stored.** Its active-monster row is deleted when it becomes owned, and it's
//!   left out of every row written while it's owned, rooms included, so a restart never
//!   brings it back as a wild monster. Packs keep what they need in their own store.
//! - **It goes where its owner goes.** Through the exit its owner took, whatever the exit
//!   ([`follow_through`]), and after any other move (a teleport, a room spell, a map
//!   change) at the end of the event ([`catch_up`]). None of the gates a wild monster has
//!   apply. One that can't follow (the room has no free monster place) is left behind:
//!   `pet_left_behind` hooks hear it, and it's despawned unless one keeps it.
//! - **It stays active.** It's pinned in the active-monster cache
//!   ([`super::cache::MonsterCache`]) from the moment it's owned until it's wild again or
//!   gone, so it keeps acting with nobody else near.
//! - **It fights on its owner's side.** It attacks only the wild monster a script set it
//!   on ([`set_target`]), a full round of blows each combat round
//!   ([`crate::combat::attack::monster_round_on_monster`]); a wild monster it attacks may
//!   fight back. Its kills are its owner's.
//! - **Players leave it alone.** Attacks, harmful spells, ROB and USE pass over it, and
//!   refuse when it's the only match; GIVE to it is refused; area spells don't reach it
//!   ([`refuse`]). A helpful spell (a heal, a blessing) may be cast on it
//!   ([`spell_harms`]).
//! - **It leaves with its owner.** When the owner leaves the game, after the `logout`
//!   hooks, any monster they still own is despawned.
//!
//! The owner is kept by user-id in [`World::owners`].

use silvermere_text::Msg;
use silvermere_types::enums::Direction;
use silvermere_types::flags::ActiveMonsterFlags;
use silvermere_types::ids::{ActiveMonsterId, MonsterNo, RoomKey, SessionId};

use super::active::{
    add_monster_to_room, delete_active_record, save_active_monster, save_known_monster, save_room,
    take_monster_from_room,
};
use crate::event_loop::{EngineOutput, PersistRequest};
use crate::items::limited::{self, Holder};
use crate::world::World;

/// Whether monster `n` has an owner.
pub fn is_owned(world: &World, n: ActiveMonsterId) -> bool {
    world.owners.contains_key(&n)
}

/// Whether a player may cast a helpful spell on monster `n`: any pet, and a wild monster of a
/// kind that says so (`friendly_spells`).
pub fn takes_friendly_spells(world: &World, n: ActiveMonsterId) -> bool {
    is_owned(world, n)
        || world
            .active_monsters
            .peek(n)
            .is_some_and(|m| world.friendly_kinds.contains(&m.knownnum))
}

/// The session of monster `n`'s owner, when the owner is in the game.
pub fn owner_session(world: &World, n: ActiveMonsterId) -> Option<SessionId> {
    let userid = world.owners.get(&n)?;
    session_of(world, userid)
}

fn session_of(world: &World, userid: &str) -> Option<SessionId> {
    world.session_ids().into_iter().find(|&id| {
        world.is_in_game(id)
            && world
                .session(id)
                .and_then(|s| s.player())
                .is_some_and(|p| p.userid == userid)
    })
}

fn userid_of(world: &World, id: SessionId) -> Option<String> {
    world
        .session(id)
        .and_then(|s| s.player())
        .map(|p| p.userid.clone())
}

/// The monsters the player on `id` owns, lowest number first.
pub fn owned_by(world: &World, id: SessionId) -> Vec<ActiveMonsterId> {
    let Some(userid) = userid_of(world, id) else {
        return Vec::new();
    };
    owned_by_user(world, &userid)
}

fn owned_by_user(world: &World, userid: &str) -> Vec<ActiveMonsterId> {
    world
        .owners
        .iter()
        .filter(|(_, u)| u.as_str() == userid)
        .map(|(n, _)| *n)
        .collect()
}

/// Gives monster `n` to the player on `owner`, or with `None` makes it wild again. Returns
/// whether it changed: false for a monster or player that isn't there, or a wild monster
/// made wild.
pub fn set_owner(world: &mut World, n: ActiveMonsterId, owner: Option<SessionId>) -> bool {
    if world.active_monsters.peek(n).is_none() {
        return false;
    }
    let was_owned = is_owned(world, n);
    match owner {
        Some(id) => {
            let Some(userid) = userid_of(world, id) else {
                return false;
            };
            if !was_owned {
                uncount(world, n);
                strip(world, n);
                // players can't attack pets: whoever was fighting it stops
                crate::combat::kill_autocombat_against_monster(world, n);
                // owned, it's on its owner's side, and two owners' pets don't fight: its
                // fights with monsters end, both ways
                world.monster_targets.remove(&n);
                world.monster_targets.retain(|_, t| *t != n);
                world.unpaid_fights.retain(|&(a, t)| a != n && t != n);
                // the row goes; nothing of it is written while it's owned
                world
                    .outbox
                    .push(EngineOutput::Persist(PersistRequest::ActiveMonsterDelete(
                        n,
                    )));
            }
            world.owners.insert(n, userid);
            world.active_monsters.pin(n);
            true
        }
        None => {
            if !was_owned {
                return false;
            }
            world.owners.remove(&n);
            world.owned_left_behind.remove(&n);
            world.active_monsters.unpin(n);
            // wild, it's on nobody's side: the fights it had as a pet with wild monsters end
            world.monster_targets.remove(&n);
            world
                .monster_targets
                .retain(|a, t| !(*t == n && !is_owned_ref(&world.owners, *a)));
            count_here(world, n);
            save_active_monster(world, n);
            if let Some(room) = room_of(world, n) {
                save_room(world, room);
            }
            true
        }
    }
}

pub fn room_of(world: &World, n: ActiveMonsterId) -> Option<RoomKey> {
    world.active_monsters.peek(n).map(|m| RoomKey {
        map: m.map,
        room: m.room,
    })
}

/// Takes a wild monster off its generating room's, its area's and its kind's counts, as a
/// kill would, without restarting any regeneration clock.
fn uncount(world: &mut World, n: ActiveMonsterId) {
    if is_owned(world, n) {
        return;
    }
    let Some(kind) = world.active_monsters.peek(n).map(|m| m.knownnum) else {
        return;
    };
    leave_home(world, n);
    if let Some(k) = world.monsters.get_mut(&kind)
        && k.curalive > 0
    {
        k.curalive -= 1;
        save_known_monster(world, kind);
    }
}

/// Takes a wild monster off its generating room's and its area's counts, as a kill would,
/// without restarting any regeneration clock. An owned one is off them already.
pub(crate) fn leave_home(world: &mut World, n: ActiveMonsterId) {
    if is_owned(world, n) {
        return;
    }
    let Some(mon) = world.active_monsters.peek(n).cloned() else {
        return;
    };
    let genkey = RoomKey {
        map: mon.map,
        room: mon.genroom,
    };
    if let Some(rm) = world.room(genkey).cloned() {
        if rm.specmon == mon.knownnum {
            if let Some(s) = world.room_state.get_mut(&genkey) {
                s.specalive = false;
            }
        } else {
            if let Some(s) = world.room_state.get_mut(&genkey) {
                s.nummonsters = s.nummonsters.saturating_sub(1);
            }
            if rm.ctlroom.0 != 0 {
                let ctl = RoomKey {
                    map: mon.map,
                    room: rm.ctlroom,
                };
                if let Some(s) = world.room_state.get_mut(&ctl)
                    && s.areacount > 0
                {
                    s.areacount -= 1;
                    if ctl != genkey {
                        save_room(world, ctl);
                    }
                }
            }
        }
        save_room(world, genkey);
    }
}

/// Counts a monster that became wild again in the room it's in, now its generating room.
fn count_here(world: &mut World, n: ActiveMonsterId) {
    let Some(mon) = world.active_monsters.peek(n).cloned() else {
        return;
    };
    let here = RoomKey {
        map: mon.map,
        room: mon.room,
    };
    let exp = world.monsters.get(&mon.knownnum).map(|k| k.exp);
    if let Some(m) = world.active_monsters.peek_mut(n) {
        m.genroom = mon.room;
        if let Some(exp) = exp {
            m.exp = exp;
        }
    }
    if let Some(rm) = world.room(here).cloned() {
        if let Some(s) = world.room_state.get_mut(&here) {
            s.nummonsters = s.nummonsters.saturating_add(1);
        }
        if rm.ctlroom.0 != 0 {
            let ctl = RoomKey {
                map: mon.map,
                room: rm.ctlroom,
            };
            if let Some(s) = world.room_state.get_mut(&ctl) {
                s.areacount = s.areacount.saturating_add(1);
                if ctl != here {
                    save_room(world, ctl);
                }
            }
        }
    }
    if let Some(k) = world.monsters.get_mut(&mon.knownnum) {
        k.curalive = k.curalive.saturating_add(1);
        save_known_monster(world, mon.knownnum);
    }
}

/// Empties a monster that became owned: its items (limited ones go back to the world), its
/// coins and its experience; and it stops following anyone by the stock charm rules.
fn strip(world: &mut World, n: ActiveMonsterId) {
    let Some(mon) = world.active_monsters.peek(n).cloned() else {
        return;
    };
    for &(item, _) in &mon.items {
        if item.0 != 0 && world.items.contains_key(&item) {
            limited::release(world, item, Holder::Monster(n));
        }
    }
    if let Some(m) = world.active_monsters.peek_mut(n) {
        for slot in &mut m.items {
            *slot = Default::default();
        }
        m.cash = Default::default();
        m.exp = 0;
        m.following.clear();
        m.friendly = 0;
        m.hunting = ActiveMonsterId(0);
        m.flags.remove(ActiveMonsterFlags::CHARMED);
    }
}

/// Takes monster `n` out of the world with no death: no drops, no experience, no hooks.
/// Players fighting it stop. A wild monster leaves its counts as if it had wandered off.
/// Returns whether it was there.
pub fn despawn(world: &mut World, n: ActiveMonsterId) -> bool {
    let Some(room) = room_of(world, n) else {
        return false;
    };
    crate::combat::kill_autocombat_against_monster(world, n);
    // a wild one comes off the counts first; a room's own monster may then be made again
    uncount(world, n);
    world.owners.remove(&n);
    take_monster_from_room(world, room, n);
    save_room(world, room);
    delete_active_record(world, n);
    true
}

/// Despawns every monster the player with `userid` still owns: their owner is leaving.
pub fn despawn_all_of(world: &mut World, userid: &str) {
    for n in owned_by_user(world, userid) {
        despawn(world, n);
    }
}

/// A new monster of kind `kind` in `room`, owned by the player on `owner`, with `hp` hit
/// points (at most its maximum; `None` for its maximum). It carries nothing, counts toward
/// no limit and arrives silently: the script says what it wants. `None` when the kind,
/// room or player isn't there, or the room has no free monster place.
pub fn spawn_owned(
    world: &mut World,
    kind: MonsterNo,
    room: RoomKey,
    owner: SessionId,
    hp: Option<i32>,
) -> Option<ActiveMonsterId> {
    let userid = userid_of(world, owner)?;
    let kmon = world.monsters.get(&kind)?.clone();
    let state = world.room_state.get(&room)?;
    if !state.monsters.iter().any(|m| m.0 == 0) {
        return None;
    }
    let number = world.active_monsters.numbers.take();
    let mut m = super::generate::new_record(world, &kmon, number, room);
    m.name = kmon.name.clone();
    m.cash = Default::default();
    m.exp = 0;
    if let Some(hp) = hp {
        m.hp = hp.min(i32::from(m.maxhp)).max(1) as _;
    }
    world.active_monsters.insert(m);
    world.owners.insert(number, userid);
    add_monster_to_room(world, room, number)?;
    world.active_monsters.pin(number);
    save_room(world, room);
    Some(number)
}

/// An output with owned monsters left out: an owned monster's row is dropped, and a room's
/// row lists an empty place where an owned monster stands. Everything else passes.
pub fn strip_owned(world: &World, out: EngineOutput) -> Option<EngineOutput> {
    if world.owners.is_empty() {
        return Some(out);
    }
    match out {
        EngineOutput::Persist(PersistRequest::ActiveMonster(m)) if is_owned(world, m.number) => {
            None
        }
        EngineOutput::Persist(PersistRequest::RoomState(mut s))
            if s.monsters.iter().any(|n| is_owned(world, *n)) =>
        {
            for n in &mut s.monsters {
                if is_owned(world, *n) {
                    *n = ActiveMonsterId(0);
                }
            }
            Some(EngineOutput::Persist(PersistRequest::RoomState(s)))
        }
        other => Some(other),
    }
}

/// The room the player on `id` stands in.
fn player_room(world: &World, id: SessionId) -> Option<RoomKey> {
    world.session(id).and_then(|s| s.player()).map(|p| RoomKey {
        map: p.map,
        room: p.room,
    })
}

/// Moves monster `n` into `to`, which needs a free monster place; false when it has none.
/// Nothing is said.
fn move_to(world: &mut World, n: ActiveMonsterId, to: RoomKey) -> bool {
    let Some(from) = room_of(world, n) else {
        return false;
    };
    let free = world
        .room_state
        .get(&to)
        .is_some_and(|s| s.monsters.iter().any(|m| m.0 == 0));
    if !free {
        return false;
    }
    take_monster_from_room(world, from, n);
    add_monster_to_room(world, to, n);
    if let Some(m) = world.active_monsters.peek_mut(n) {
        m.map = to.map;
        m.room = to.room;
    }
    world.active_monsters.mark_dirty(n);
    world.owned_left_behind.remove(&n);
    true
}

/// The player on `id` walked from `from` through `dir`: the monsters they own there come
/// along through the same exit, straight after them, with the stock lines of a monster
/// leaving and arriving.
pub fn follow_through(world: &mut World, id: SessionId, from: RoomKey, dir: Direction) {
    let Some(to) = player_room(world, id) else {
        return;
    };
    if to == from {
        return;
    }
    for n in owned_by(world, id) {
        if room_of(world, n) != Some(from) {
            continue;
        }
        if !move_to(world, n, to) {
            left_behind(world, n, Some(id));
            continue;
        }
        let name = world
            .active_monsters
            .peek(n)
            .map(|m| m.name.clone())
            .unwrap_or_default();
        super::move_monster::announce(world, &name, from, to, dir, None);
    }
}

/// The session holding the character with `userid`, in the realm or not (in an editor,
/// say); none when the character isn't loaded anywhere.
fn holder_of(world: &World, userid: &str) -> Option<SessionId> {
    world.session_ids().into_iter().find(|&id| {
        world
            .session(id)
            .and_then(|s| s.player())
            .is_some_and(|p| p.userid == userid)
    })
}

/// Every owned monster not in its owner's room goes there: its owner was moved by something
/// other than an exit (a teleport, a room spell, a map change, a summons). Run at the end of
/// each event, before its output goes out. A monster whose owner isn't in the game is left
/// behind.
pub fn catch_up(world: &mut World) {
    if world.owners.is_empty() {
        return;
    }
    let pets: Vec<(ActiveMonsterId, String)> =
        world.owners.iter().map(|(n, u)| (*n, u.clone())).collect();
    for (n, userid) in pets {
        // an earlier one's hook may have taken this one away
        let Some(here) = room_of(world, n).filter(|_| is_owned(world, n)) else {
            continue;
        };
        let Some(id) = holder_of(world, &userid) else {
            left_behind(world, n, None);
            continue;
        };
        // not in the realm for now (an editor): it waits
        if !world.is_in_game(id) {
            continue;
        }
        let Some(to) = player_room(world, id) else {
            continue;
        };
        if to == here {
            world.owned_left_behind.remove(&n);
            continue;
        }
        if world.owned_left_behind.get(&n) == Some(&to) {
            continue;
        }
        if !move_to(world, n, to) {
            left_behind(world, n, Some(id));
            continue;
        }
        let mon = world
            .active_monsters
            .peek(n)
            .map(|m| m.name.clone())
            .unwrap_or_default();
        let who = world
            .session(id)
            .and_then(|s| s.player())
            .map(|p| p.firstname.clone())
            .unwrap_or_default();
        crate::movement::exits::tell_room_all(
            world,
            here,
            [None, None],
            Msg::PetHurriesAfter {
                mon: mon.clone(),
                who: who.clone(),
            },
        );
        crate::movement::exits::tell_room_all(
            world,
            to,
            [None, None],
            Msg::PetFollowsIn { mon, who },
        );
    }
}

/// Monster `n` couldn't follow its owner (on `owner`, or `None` when the owner isn't in the
/// game): `pet_left_behind` hooks hear it. It's despawned unless a hook returned true and
/// its owner is in the game, when it stays where it is until its owner moves on.
fn left_behind(world: &mut World, n: ActiveMonsterId, owner: Option<SessionId>) {
    let keep = crate::lua::on_pet_left_behind(world, n, owner);
    // a hook may have despawned it or let it go
    if !is_owned(world, n) {
        return;
    }
    match owner.and_then(|id| player_room(world, id)) {
        Some(room) if keep => {
            world.owned_left_behind.insert(n, room);
        }
        _ => {
            despawn(world, n);
        }
    }
}

fn is_owned_ref(
    owners: &std::collections::BTreeMap<ActiveMonsterId, String>,
    n: ActiveMonsterId,
) -> bool {
    owners.contains_key(&n)
}

/// Sets monster `n` on monster `target`: it attacks `target` each combat round while
/// they share a room. Exactly one of the two must be owned: a pet attacks wild monsters,
/// and a wild monster may be set on a pet; no fights within a side, or between two
/// owners' pets, for now. False when either isn't there, they aren't in the same room, or
/// the sides don't allow it. Two wild monsters need [`set_wild_target`].
pub fn set_target(world: &mut World, n: ActiveMonsterId, target: ActiveMonsterId) -> bool {
    is_owned(world, n) != is_owned(world, target) && set_on(world, n, target)
}

/// Sets one wild monster on another, for a script that asks for just that
/// (`m:attack(target, { wild = true })`): two kinds at war. Nothing in the stock game calls
/// it, and a plain `m:attack` never does, so wild monsters leave each other alone unless a
/// pack names the two. False when either is owned, or as [`set_target`].
pub fn set_wild_target(world: &mut World, n: ActiveMonsterId, target: ActiveMonsterId) -> bool {
    !is_owned(world, n) && !is_owned(world, target) && set_on(world, n, target)
}

/// The part both share: two different monsters in one room.
fn set_on(world: &mut World, n: ActiveMonsterId, target: ActiveMonsterId) -> bool {
    let (Some(a), Some(t)) = (room_of(world, n), room_of(world, target)) else {
        return false;
    };
    if n == target || a != t {
        return false;
    }
    // a fight set again starts over: paid, until the script says otherwise
    world.unpaid_fights.retain(|&(a, _)| a != n);
    world.unseen_fights.remove(&n);
    world.monster_targets.insert(n, target);
    true
}

/// Monster `n` stops attacking the monster a script set it on.
pub fn stop(world: &mut World, n: ActiveMonsterId) {
    world.monster_targets.remove(&n);
    world.unpaid_fights.retain(|&(a, _)| a != n);
}

/// The fight `n` was just set on `target` for pays no player when either kills the other
/// (`m:attack(target, { wild = true, exp = false })`).
pub fn set_unpaid(world: &mut World, n: ActiveMonsterId, target: ActiveMonsterId) {
    world.unpaid_fights.insert((n, target));
}

/// `n` goes on attacking the monster it was just set on with no player there to see it
/// (`m:attack(target, { wild = true, unseen = true })`).
pub fn set_unseen(world: &mut World, n: ActiveMonsterId) {
    world.unseen_fights.insert(n);
}

/// Whether a kill between these two pays nobody: one was set on the other so. It holds for
/// the one fighting back as well.
pub fn is_unpaid(world: &World, a: ActiveMonsterId, b: ActiveMonsterId) -> bool {
    world.unpaid_fights.contains(&(a, b)) || world.unpaid_fights.contains(&(b, a))
}

/// The monster `n` was set on, while it's still there and in `n`'s room.
pub fn target_of(world: &World, n: ActiveMonsterId) -> Option<ActiveMonsterId> {
    let t = *world.monster_targets.get(&n)?;
    (room_of(world, t).is_some() && room_of(world, t) == room_of(world, n)).then_some(t)
}

/// The monsters set on `target` that are in its room, lowest number first.
pub fn attackers_of(world: &World, target: ActiveMonsterId) -> Vec<ActiveMonsterId> {
    world
        .monster_targets
        .iter()
        .filter(|(a, t)| **t == target && target_of(world, **a) == Some(target))
        .map(|(a, _)| *a)
        .collect()
}

/// Tells the player on `id` they can't do `action` (`"attack"`, `"cast"`, `"rob"`, `"use"`
/// or `"give"`) to the owned monster `pet`: the line a `pet_refuses` hook returned, else
/// "Giant rat is Devin's pet." ("... is your pet." to its owner), or for GIVE "Giant rat has
/// no use for that."
pub fn refuse(world: &mut World, id: SessionId, pet: ActiveMonsterId, action: &str) {
    let msg = match crate::lua::pet_refusal(world, id, pet, action) {
        Some(text) => Msg::ScriptText { text },
        None => {
            let mon = crate::combat::messages::upper_first(
                &world
                    .active_monsters
                    .peek(pet)
                    .map(|m| m.name.clone())
                    .unwrap_or_default(),
            );
            if action == "give" {
                Msg::PetNoUse { mon }
            } else if owner_session(world, pet) == Some(id) {
                Msg::PetOfYours { mon }
            } else {
                let owner = owner_session(world, pet)
                    .and_then(|o| world.session(o))
                    .and_then(|s| s.player())
                    .map(|p| p.firstname.clone())
                    .unwrap_or_default();
                Msg::PetOfPlayer { mon, owner }
            }
        }
    };
    crate::tell::tell_user(world, id, msg);
}

/// Whether the spell `spl` means its target harm, so it passes over owned monsters: an
/// attack spell type (Auto-Combat, Poison), an attack area, an ability that hurts or
/// hinders (damage, stolen hp, poison, enslaving, confusion, slowness, blinding, holding,
/// paralysis, curses, dispelling, removing spells, a killblow), or any ability lowered by a
/// negative value. Everything else (a heal, a blessing) is helpful and may be cast on a pet.
pub fn spell_harms(spl: &silvermere_types::records::Spell) -> bool {
    use silvermere_types::enums::{Ability as A, SpellTarget as T};
    if silvermere_rules::spells::is_attack_type(spl.spell_type)
        || matches!(spl.target, T::DivAttack | T::FullAttack)
    {
        return true;
    }
    spl.abilities.iter().any(|&(a, v)| {
        a != A::None
            && (v < 0
                || matches!(
                    a,
                    A::DamageNoArmour
                        | A::DamageArmour
                        | A::StealHp
                        | A::Poison
                        | A::Enslave
                        | A::Confusion
                        | A::Slowness
                        | A::BlindingLight
                        | A::EvilInCombat
                        | A::KillDead
                        | A::Killblow
                        | A::DispelMagic
                        | A::HoldPerson
                        | A::Paralyze
                        | A::Cursed
                        | A::MajorCurse
                        | A::AvCurse
                        | A::BlindUser
                        | A::RemoveSpell
                ))
    })
}

/// Gives the active monster `n` the name `name`, shown wherever its name is (the room line,
/// arrivals and departures, combat lines) and matched by targeting commands; `None` gives
/// it back its kind's name. Control characters are dropped and the name is cut to a random
/// name's length ([`super::generate::RNDNAMSIZ`]). False for a monster not in the world or
/// a name left empty. Any monster may be named, owned or not; its kind's record is unchanged.
pub fn set_display_name(world: &mut World, n: ActiveMonsterId, name: Option<&str>) -> bool {
    let Some(m) = world.active_monsters.peek(n) else {
        return false;
    };
    let name: String = match name {
        Some(s) => s
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .trim()
            .chars()
            .take(super::generate::RNDNAMSIZ - 1)
            .collect(),
        None => match world.monsters.get(&m.knownnum) {
            Some(k) => k.name.clone(),
            None => return false,
        },
    };
    if name.is_empty() {
        return false;
    }
    if let Some(m) = world.active_monsters.peek_mut(n) {
        m.name = name;
    }
    world.active_monsters.mark_dirty(n);
    true
}
