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
