//! Scripts in the fight: shaping a blow's two sides before it's rolled (`fighter`), changing
//! its result after (`blow`), and weighing a monster's choice of target (`monster_choice`).
//!
//! Each runs at the blow tier: it fires for every blow, so its budget is the smallest and it
//! may only read, change the blow and send combat lines. With no scripts, or none for the
//! event, nothing is built and the blow is exactly the game's.

use silvermere_rules::combat::{AttackResult, Fighter, Move, Outcome};
use silvermere_script::Tier;
use silvermere_script::mlua::{IntoLuaMulti, Lua, Table, Value};

use super::{Host, fire, has_hooks};
use crate::World;
use silvermere_types::ids::{ActiveMonsterId, SessionId};
use silvermere_types::records::ActiveMonster;

/// One side of a blow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Player(SessionId),
    Monster(ActiveMonsterId),
}

impl Side {
    fn handle(self, h: &Host) -> silvermere_script::mlua::Result<Value> {
        match self {
            Side::Player(id) => h.player(id),
            Side::Monster(n) => h.monster(n),
        }
    }
}

fn move_name(mv: Move) -> String {
    format!("{mv:?}").to_ascii_lowercase()
}

fn to_table(lua: &Lua, f: &Fighter) -> silvermere_script::mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("av", f.av)?;
    t.set("dv", f.dv)?;
    t.set("defalign", f.defalign)?;
    t.set("dr", f.dr)?;
    t.set("energy", f.energy)?;
    t.set("mindmg", f.mindmg)?;
    t.set("maxdmg", f.maxdmg)?;
    t.set("dodge", f.dodge)?;
    t.set("crit", f.crit)?;
    t.set("defmod", f.defmod)?;
    t.set("hit_pct", f.hit_pct)?;
    // how much of `crit` a fast blow added (read only: changing it changes nothing)
    t.set("fast_bonus", f.fast_bonus)?;
    Ok(t)
}

fn from_table(t: &Table, f: &mut Fighter) {
    let get = |k: &str, cur: i32| {
        t.get::<Option<i64>>(k).ok().flatten().map_or(cur, |v| {
            v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        })
    };
    f.av = get("av", f.av);
    f.dv = get("dv", f.dv);
    f.defalign = get("defalign", f.defalign);
    f.dr = get("dr", f.dr);
    // a blow costs at least one point of energy
    f.energy = get("energy", f.energy as i32).max(1) as u32;
    f.mindmg = get("mindmg", f.mindmg).max(0);
    f.maxdmg = get("maxdmg", f.maxdmg).max(f.mindmg);
    f.dodge = get("dodge", f.dodge);
    f.crit = get("crit", f.crit).max(0);
    f.defmod = get("defmod", f.defmod);
    f.hit_pct = get("hit_pct", f.hit_pct).max(-100);
}

/// `fighter(attacker, defender, a, d, move)`: scripts change the two sides of a blow before
/// it's rolled; `a` and `d` are tables of the sides' numbers, read back after.
pub fn shape(
    world: &mut World,
    attacker: Side,
    defender: Side,
    mv: Move,
    atk: &mut Fighter,
    def: &mut Fighter,
) {
    if !has_hooks("fighter") {
        return;
    }
    let tables: std::cell::RefCell<Option<(Table, Table)>> = std::cell::RefCell::new(None);
    let (a0, d0) = (atk.clone(), def.clone());
    fire(world, "fighter", Tier::Blow, |h, lua| {
        // one pair of tables for every hook, so each sees the last one's changes
        let mut cell = tables.borrow_mut();
        if cell.is_none() {
            *cell = Some((to_table(lua, &a0)?, to_table(lua, &d0)?));
        }
        let (a, d) = cell.clone().expect("just set");
        (
            attacker.handle(h)?,
            defender.handle(h)?,
            a,
            d,
            move_name(mv),
        )
            .into_lua_multi(lua)
    });
    if let Some((a, d)) = tables.into_inner() {
        from_table(&a, atk);
        from_table(&d, def);
    }
}

fn outcome_name(o: &Outcome) -> &'static str {
    match o {
        Outcome::Hit { .. } => "hit",
        Outcome::Miss => "miss",
        Outcome::Dodged => "dodged",
        Outcome::NoDamage => "nodamage",
    }
}

/// `blow(attacker, defender, b, move)`: scripts see a rolled blow (`b.outcome`, `b.damage`,
/// `b.critical`) and may change a hit's damage; a hit brought to 0 damage becomes one the
/// armour stopped.
pub fn after_blow(
    world: &mut World,
    attacker: Side,
    defender: Side,
    mv: Move,
    res: AttackResult,
) -> AttackResult {
    if !has_hooks("blow") {
        return res;
    }
    let table: std::cell::RefCell<Option<Table>> = std::cell::RefCell::new(None);
    let (damage, critical) = match res.outcome {
        Outcome::Hit { damage, critical } => (damage, critical),
        _ => (0, false),
    };
    let name = outcome_name(&res.outcome);
    fire(world, "blow", Tier::Blow, |h, lua| {
        let mut cell = table.borrow_mut();
        if cell.is_none() {
            let t = lua.create_table()?;
            t.set("outcome", name)?;
            t.set("damage", damage)?;
            t.set("critical", critical)?;
            *cell = Some(t);
        }
        let t = cell.clone().expect("just set");
        (attacker.handle(h)?, defender.handle(h)?, t, move_name(mv)).into_lua_multi(lua)
    });
    let Some(t) = table.into_inner() else {
        return res;
    };
    let Outcome::Hit { critical, .. } = res.outcome else {
        return res;
    };
    let new: i64 = t
        .get::<Option<i64>>("damage")
        .ok()
        .flatten()
        .unwrap_or(i64::from(damage));
    let new = new.clamp(0, i64::from(i32::MAX)) as i32;
    if new == damage {
        return res;
    }
    let mut out = res;
    if new == 0 {
        out.outcome = Outcome::NoDamage;
        out.rolled = 0;
        out.exp = 0;
    } else {
        out.outcome = Outcome::Hit {
            damage: new,
            critical,
        };
        out.rolled = new;
    }
    out
}

/// `monster_choice(monster, player)`: what scripts add to the odds of `mon` attacking the
/// player on `target` this round (the sum of every hook's number).
pub fn monster_draw(world: &mut World, mon: ActiveMonsterId, target: SessionId) -> i32 {
    let answers = fire(world, "monster_choice", Tier::Blow, |h, lua| {
        (h.monster(mon)?, h.player(target)?).into_lua_multi(lua)
    });
    answers
        .into_iter()
        .filter_map(|v| match v {
            Value::Integer(n) => Some(n),
            Value::Number(x) => Some(x as i64),
            _ => None,
        })
        .sum::<i64>()
        .clamp(-1000, 1000) as i32
}

// ---------------------------------------------------------------------------------------
// The combat API scripts call: knock-downs, stuns, extra blows, counters, elemental damage.

/// Options for an extra blow (`p:extra_blow`, a counter).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BlowOpts {
    /// The item the blow is made with instead of the wielded weapon (a thrown weapon).
    pub weapon: Option<silvermere_types::ids::ItemNo>,
    /// A change to the hit chance, in percent of it.
    pub hit_pct: i32,
    /// A change to the damage, in percent of it.
    pub damage_pct: i32,
    /// Points added to the critical chance.
    pub crit_add: i32,
}

/// What an extra blow did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlowDone {
    pub outcome: &'static str,
    pub damage: i32,
    pub killed: bool,
}

/// Knocks `mon` down for at least `rounds` of its own rounds (the game's knock-down: it
/// fights badly while down and says so as it rises).
pub fn knock_down(world: &mut World, mon: ActiveMonsterId, rounds: i16) {
    if let Some(m) = world.active_monsters.peek_mut(mon) {
        m.flags
            .insert(silvermere_types::flags::ActiveMonsterFlags::DOWN);
        m.downrounds = m.downrounds.max(rounds.max(1));
    }
    world.active_monsters.mark_dirty(mon);
}

/// Stuns `mon`: it loses its next `rounds` attacks.
pub fn stun(world: &mut World, mon: ActiveMonsterId, rounds: i16) {
    let e = world.script_stuns.entry(mon).or_insert(0);
    *e = (*e).max(rounds.max(1));
}

/// Whether `mon` is stunned this round; counts the round off and spends its energy, so it
/// makes no attack until its pool fills again.
pub fn take_stun(world: &mut World, mon: ActiveMonsterId) -> bool {
    let Some(left) = world.script_stuns.get_mut(&mon) else {
        return false;
    };
    *left -= 1;
    if *left <= 0 {
        world.script_stuns.remove(&mon);
    }
    if let Some(m) = world.active_monsters.peek_mut(mon) {
        m.energy = 0;
    }
    true
}

/// The resistance ability for an element by its name, as scripts give it.
fn element_ability(element: &str) -> Option<silvermere_types::enums::Ability> {
    use silvermere_types::enums::Ability;
    Some(match element.to_ascii_lowercase().as_str() {
        "cold" => Ability::ColdDefence,
        "fire" | "hot" => Ability::HotDefence,
        "stone" => Ability::ResistStone,
        "poison" => Ability::PoisonImmune,
        "water" => Ability::ResistWater,
        "lightning" => Ability::ResistLightning,
        _ => return None,
    })
}

/// Deals `amount` damage to `mon`, cut by its resistance to `element` when one is given; a
/// kill by `by` gives the experience and ends the fights against it as a blow's kill would.
/// Returns the damage dealt and whether it died.
pub fn damage_monster(
    world: &mut World,
    mon: ActiveMonsterId,
    amount: i32,
    element: Option<&str>,
    by: Option<SessionId>,
) -> Result<(i32, bool), String> {
    let Some(m) = world.active_monsters.peek(mon).cloned() else {
        return Ok((0, false));
    };
    let mut dealt = amount.max(0);
    if let Some(e) = element {
        let ability = element_ability(e).ok_or_else(|| format!("no element `{e}`"))?;
        let resist = crate::combat::monster_ability(world, &m, ability);
        dealt = silvermere_rules::spells::resist::apply_element_resistance(dealt, resist).max(0);
    }
    dealt = dealt.min(i32::from(m.hp).max(0));
    if let Some(mm) = world.active_monsters.peek_mut(mon) {
        mm.hp -= dealt as i16;
    }
    world.active_monsters.mark_dirty(mon);
    let killed = finish_kill(world, mon, &m, by);
    Ok((dealt, killed))
}

/// The game's end of a monster brought to 0 hit points: experience to the killer and the
/// fights against it over.
fn finish_kill(
    world: &mut World,
    mon: ActiveMonsterId,
    before: &ActiveMonster,
    by: Option<SessionId>,
) -> bool {
    let alive = world.active_monsters.peek(mon).is_some_and(|m| m.hp > 0);
    if alive {
        return false;
    }
    let exp = world
        .monsters
        .get(&before.knownnum)
        .and_then(|k| {
            crate::combat::monster_side(
                world,
                before,
                0,
                Move::Attack,
                crate::combat::monster_group(k),
            )
        })
        .map_or(0, |(f, _)| f.expval);
    let key = silvermere_types::ids::RoomKey {
        map: before.map,
        room: before.room,
    };
    if crate::combat::kill_monster::check_kill_monster(world, mon, by) {
        crate::combat::kill_monster::distribute_experience(world, by, exp, None, Some(mon), key);
        crate::combat::autocombat::kill_autocombat_against_monster(world, mon);
        return true;
    }
    false
}

/// One blow by the player on `id` at `mon`, outside the round and its energy (a throw, a
/// counter, a sweep): the player's blow built as usual (with `opts.weapon` in hand when
/// given), changed by `opts`, then rolled. The damage is dealt and a kill finished; the
/// lines are the script's to send.
pub fn extra_blow(
    world: &mut World,
    id: SessionId,
    mon: ActiveMonsterId,
    opts: BlowOpts,
) -> Option<BlowDone> {
    let mut plr = crate::combat::player(world, id)?.clone();
    let m = world.active_monsters.peek(mon)?.clone();
    if m.room != plr.room || m.map != plr.map {
        return None;
    }
    if let Some(w) = opts.weapon {
        plr.weapon = w;
    }
    let (mut atk, _) = crate::combat::player_side(
        world,
        id,
        &plr,
        Move::Attack,
        Move::Attack,
        silvermere_rules::combat::AlignGroup::Neutral,
    )?;
    let (def, _) =
        crate::combat::monster_side(world, &m, 0, Move::Attack, crate::combat::user_group(&plr))?;
    atk.hit_pct += opts.hit_pct;
    atk.crit += opts.crit_add;
    if opts.damage_pct != 0 {
        let scale =
            |v: i32| (i64::from(v) * (100 + i64::from(opts.damage_pct)) / 100).max(0) as i32;
        atk.mindmg = scale(atk.mindmg);
        atk.maxdmg = scale(atk.maxdmg).max(atk.mindmg);
    }
    let res = silvermere_rules::combat::resolve(&mut atk, &def, Move::Attack, &mut world.rng);
    let (outcome, damage) = match res.outcome {
        Outcome::Hit { damage, .. } => ("hit", damage),
        Outcome::Miss => ("miss", 0),
        Outcome::Dodged => ("dodged", 0),
        Outcome::NoDamage => ("nodamage", 0),
    };
    let mut killed = false;
    let mut dealt = 0;
    if damage > 0 {
        dealt = damage.min(i32::from(m.hp).max(0));
        if let Some(mm) = world.active_monsters.peek_mut(mon) {
            mm.hp -= dealt as i16;
        }
        world.active_monsters.mark_dirty(mon);
        killed = finish_kill(world, mon, &m, Some(id));
    }
    Some(BlowDone {
        outcome,
        damage: dealt,
        killed,
    })
}

/// Queues a counter by the player on `id` at `mon`, made after the monster's attack ends.
pub fn queue_counter(world: &mut World, id: SessionId, mon: ActiveMonsterId, opts: BlowOpts) {
    world.script_counters.push((id, mon, opts));
}

/// Makes the counters queued during a monster's attack, then fires `counter` hooks with
/// what each did so scripts can tell the room.
pub fn run_counters(world: &mut World) {
    let queued = std::mem::take(&mut world.script_counters);
    for (id, mon, opts) in queued {
        if let Some(done) = extra_blow(world, id, mon, opts) {
            fire(world, "counter", Tier::Action, |h, lua| {
                (
                    h.player(id)?,
                    h.monster(mon)?,
                    done.outcome,
                    done.damage,
                    done.killed,
                )
                    .into_lua_multi(lua)
            });
        }
    }
}

// ---------------------------------------------------------------------------------------
// Rounds scripts run: a class whose rounds work differently (the War Mage casting through
// a weapon) takes the player's auto-combat round and builds it from these pieces.

/// `autocombat_round(player, monster, spell)`: before the player's auto-combat round against
/// a monster, a script may take it (returning `true`) and make it itself with
/// [`cast_now`], [`attack_round`] and friends. A taken round keeps the player's one place in
/// the ring and the auto-combat entry as it was (casting stays casting). `spell` is nil for a
/// melee round.
pub fn take_round(world: &mut World, id: SessionId, mon: ActiveMonsterId) -> bool {
    if !has_hooks("autocombat_round") {
        return false;
    }
    let entry = world.autocombat.entry(id);
    let spell = entry.casting.then_some(entry.spell);
    let answers = fire(world, "autocombat_round", Tier::Action, |h, lua| {
        (
            h.player(id)?,
            h.monster(mon)?,
            spell.map(|s| i64::from(s.0)),
        )
            .into_lua_multi(lua)
    });
    let taken = answers.iter().any(|v| matches!(v, Value::Boolean(true)));
    if taken {
        crate::combat::autocombat::keep_one_queued(world, id);
        if world.autocombat.queued(id) {
            crate::combat::autocombat::restore_entry(
                world,
                id,
                entry.casting,
                entry.spell,
                entry.mv,
            );
        }
    }
    taken
}

/// What a cast made from a script did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CastDone {
    /// "refused" (nothing spent), "cast" (cast, failed or resisted and charged), "killed".
    pub outcome: &'static str,
    /// The mana it cost.
    pub mana_spent: i32,
}

/// Casts `spell` at `mon` now, as an auto-combat cast, with `chance_add` points on the cast
/// chance for this cast alone. The player's energy is left as it was: a script that wants
/// the cast to cost energy spends it ([`spend_energy`]).
pub fn cast_now(
    world: &mut World,
    id: SessionId,
    spell: silvermere_types::ids::SpellNo,
    mon: ActiveMonsterId,
    chance_add: i32,
) -> Option<CastDone> {
    let plr = crate::combat::player(world, id)?.clone();
    let spl = world.spells.get(&spell)?.clone();
    if let Some(p) = crate::combat::player_mut(world, id) {
        // enough energy for the cast itself; the round's energy comes back after
        p.energy = p.energy.max(spl.energy);
        p.spellcast = p
            .spellcast
            .saturating_add(chance_add.clamp(-100, 100) as i16);
    }
    let r = crate::spells::autocombat_cast(
        world,
        id,
        spell,
        Some(crate::combat::AutoTarget::Monster(mon)),
    );
    let mana_after = crate::combat::player(world, id).map_or(plr.mana, |p| p.mana);
    if let Some(p) = crate::combat::player_mut(world, id) {
        p.spellcast = plr.spellcast;
        p.energy = plr.energy;
    }
    let outcome = match r.outcome {
        crate::spells::cast::CastOutcome::Refused => "refused",
        crate::spells::cast::CastOutcome::KilledTarget => "killed",
        _ => "cast",
    };
    Some(CastDone {
        outcome,
        mana_spent: i32::from(plr.mana) - i32::from(mana_after),
    })
}

/// Takes `n` energy from the player (not below 0).
pub fn spend_energy(world: &mut World, id: SessionId, n: i32) {
    if let Some(p) = crate::combat::player_mut(world, id) {
        p.energy = p
            .energy
            .saturating_sub(n.clamp(0, i32::from(u16::MAX)) as u16);
    }
}

/// The player's blows at `mon` with the energy they have, as an auto-combat round makes
/// them; with `no_cast_extra` the blows don't cost the after-casting extra.
pub fn attack_round(world: &mut World, id: SessionId, mon: ActiveMonsterId, no_cast_extra: bool) {
    let settings = crate::combat::player(world, id).map(|p| p.settings);
    if no_cast_extra && let Some(p) = crate::combat::player_mut(world, id) {
        p.settings
            .insert(silvermere_types::flags::PlayerSettings::CANCAST);
    }
    let was = std::mem::replace(&mut world.script_round, true);
    crate::combat::attack_user_monster(
        world,
        id,
        mon,
        Move::Attack,
        Move::Attack,
        crate::combat::Mode::Auto,
    );
    world.script_round = was;
    if let (Some(p), Some(s)) = (crate::combat::player_mut(world, id), settings) {
        p.settings = s;
    }
}

/// The player's first blow of a round as the game works it out (no after-casting extra):
/// its energy, the critical chance and how much of that a fast blow added.
pub fn blow_preview(world: &mut World, id: SessionId) -> Option<(u32, i32, i32)> {
    let mut fresh = crate::combat::player(world, id)?.clone();
    fresh
        .settings
        .insert(silvermere_types::flags::PlayerSettings::CANCAST);
    let (f, _) = crate::combat::player_side(
        world,
        id,
        &fresh,
        Move::Attack,
        Move::Attack,
        silvermere_rules::combat::AlignGroup::Neutral,
    )?;
    Some((f.energy, f.crit, f.fast_bonus))
}
