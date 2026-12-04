//! Stat bonuses (design/pets.md): a script's bonus to one active monster's stats, without
//! changing its kind's record. Each stat takes a percentage and a flat amount, the
//! percentage first: `base * (100 + pct) / 100 + flat`.
//!
//! - **Hit points** are changed when the bonus is set: the maximum, and the current value
//!   kept in proportion to it.
//! - **Damage, accuracy and armour** are applied to each blow the monster strikes or takes
//!   ([`apply`], from [`crate::combat::monster_side`]): damage moves both ends of the
//!   range, accuracy the attack value, armour the defence value.
//!
//! Setting a bonus replaces the last one. Bonuses are lost at a restart, and go with the
//! monster: a pack keeps a pet's bonus in its own store and sets it again.

use std::collections::BTreeMap;

use silvermere_rules::combat::Fighter;
use silvermere_types::ids::{ActiveMonsterId, MonsterNo};
use silvermere_types::records::KnownMonster;

use crate::world::World;

/// One monster's bonus: each stat as a percentage and a flat amount.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MonsterBonus {
    pub hp_pct: i32,
    pub hp: i32,
    pub damage_pct: i32,
    pub damage: i32,
    pub accuracy_pct: i32,
    pub accuracy: i32,
    pub ac_pct: i32,
    pub ac: i32,
}

impl MonsterBonus {
    /// Whether it changes nothing.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A set bonus, with the maximum hit points the monster had without it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bonused {
    pub bonus: MonsterBonus,
    pub base_maxhp: i16,
}

/// `base` with a percentage and a flat amount: `base * (100 + pct) / 100 + flat`, a
/// percentage at least -100.
fn boost(base: i32, pct: i32, flat: i32) -> i32 {
    let v = i64::from(base) * (100 + i64::from(pct.max(-100))) / 100 + i64::from(flat);
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// The maximum hit points `base` comes to with `bonus`: at least 1.
fn boosted_maxhp(base: i16, bonus: &MonsterBonus) -> i16 {
    boost(i32::from(base), bonus.hp_pct, bonus.hp).clamp(1, i32::from(i16::MAX)) as i16
}

/// Moves the monster `n` to the maximum `max`, its current hit points kept in proportion
/// (one that had any keeps at least 1).
fn rescale_hp(world: &mut World, n: ActiveMonsterId, max: i16) {
    let Some(m) = world.active_monsters.peek_mut(n) else {
        return;
    };
    let old = i32::from(m.maxhp).max(1);
    let hp = i32::from(m.hp);
    let new = (i64::from(hp) * i64::from(max) / i64::from(old)) as i32;
    m.hp = if hp > 0 {
        new.clamp(1, i32::from(max))
    } else {
        hp
    } as i16;
    m.maxhp = max;
    world.active_monsters.mark_dirty(n);
}

/// Gives the monster `n` the bonus `bonus`, in place of any it had; an empty bonus takes it
/// away. False for a monster not in the world.
pub fn set_bonus(world: &mut World, n: ActiveMonsterId, bonus: MonsterBonus) -> bool {
    let Some(m) = world.active_monsters.peek(n) else {
        return false;
    };
    let base_maxhp = world
        .monster_bonuses
        .get(&n)
        .map_or(m.maxhp, |b| b.base_maxhp);
    rescale_hp(world, n, boosted_maxhp(base_maxhp, &bonus));
    if bonus.is_empty() {
        world.monster_bonuses.remove(&n);
    } else {
        world
            .monster_bonuses
            .insert(n, Bonused { bonus, base_maxhp });
    }
    true
}

/// The monster `n`'s bonus; empty when it has none.
pub fn bonus_of(world: &World, n: ActiveMonsterId) -> MonsterBonus {
    world
        .monster_bonuses
        .get(&n)
        .map(|b| b.bonus)
        .unwrap_or_default()
}

/// The monster `n`'s bonus on its side of a blow: damage, accuracy and armour.
pub fn apply(world: &World, n: ActiveMonsterId, f: &mut Fighter) {
    let Some(b) = world.monster_bonuses.get(&n).map(|b| b.bonus) else {
        return;
    };
    f.av = boost(f.av, b.accuracy_pct, b.accuracy);
    f.dv = boost(f.dv, b.ac_pct, b.ac);
    f.mindmg = boost(f.mindmg, b.damage_pct, b.damage).max(0);
    f.maxdmg = boost(f.maxdmg, b.damage_pct, b.damage).max(f.mindmg);
}

/// After a content reload changed a kind's maximum hit points: each monster of that kind
/// with a bonus takes the new maximum as its base, the bonus on top.
pub fn after_reload(world: &mut World, old: &BTreeMap<MonsterNo, KnownMonster>) {
    let changed: Vec<(ActiveMonsterId, i16)> = world
        .monster_bonuses
        .iter()
        .filter_map(|(&n, b)| {
            let m = world.active_monsters.peek(n)?;
            let now = world.monsters.get(&m.knownnum)?;
            let was = old.get(&m.knownnum)?;
            (was.maxhp != now.maxhp).then(|| (n, boosted_maxhp(now.maxhp, &b.bonus)))
        })
        .collect();
    for (n, max) in changed {
        let base = world
            .active_monsters
            .peek(n)
            .and_then(|m| world.monsters.get(&m.knownnum))
            .map(|k| k.maxhp);
        if let (Some(base), Some(b)) = (base, world.monster_bonuses.get_mut(&n)) {
            b.base_maxhp = base;
        }
        rescale_hp(world, n, max);
    }
}
