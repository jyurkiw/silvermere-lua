//! The fight fixture: stock records for a player's rounds on monsters and theirs on him.
//!
//! Class 2 Witchunter, race 11 Kang, item 100 quarterstaff and item 67 shortsword, known
//! monsters 1 giant rat, 7 kobold thief and 5 acid slime with their WCCMSG lines, in room
//! [`ARENA`]. A round is a direct call with `Mode::Auto` and a full energy pool.
use super::base::{enter, test_config, tiny_snapshot};
use silvermere_engine::combat::{Mode, attack_monster_user, attack_user_monster};
use silvermere_engine::world::{World, blank};
use silvermere_engine::{AccountRef, SessionId};
use silvermere_rules::SeededRng;
use silvermere_rules::combat::{Move, Outcome};
use silvermere_text::strip_ansi;
use silvermere_types::enums::GroupRole;
use silvermere_types::enums::{
    Ability, Alignment, ItemType, MessageLevel, MonsterAttackType, MonsterType,
};
use silvermere_types::flags::{ActiveMonsterFlags, PlayerSettings};
use silvermere_types::ids::{
    AccountId, ActiveMonsterId, ClassNo, ItemNo, MapId, MessageNo, MonsterNo, RaceNo, RoomId,
    RoomKey,
};
use silvermere_types::records::{ActiveMonster, ActiveSpell, Coins, Message};

pub const ARENA: u32 = 2150;
pub const REINC: u32 = 2189;
pub const KANG: RaceNo = RaceNo(11);
pub const WITCHUNTER: ClassNo = ClassNo(2);
pub const QUARTERSTAFF: ItemNo = ItemNo(100);
pub const SHORTSWORD: ItemNo = ItemNo(67);
pub const RAT: MonsterNo = MonsterNo(1);
pub const SLIME: MonsterNo = MonsterNo(5);
pub const KOBOLD: MonsterNo = MonsterNo(7);

pub fn msg(n: i32, a: &str, b: &str, c: &str) -> Message {
    Message {
        number: MessageNo(n),
        msgs: [a.into(), b.into(), c.into()],
    }
}

/// The stock WCCMSG records the fights read.
pub fn messages() -> Vec<Message> {
    vec![
        msg(
            27,
            "The %s bites you for %d damage!",
            "The %s bites %s for %s damage!",
            "The giant rat falls to the ground with a tortured squeak.",
        ),
        msg(
            35,
            "The %s whips you with its pseudopod for %d damage!",
            "The %s whips %s with its pseudopod for %s damage!",
            "The acid slime dissolves into a puddle of bluish goo.",
        ),
        msg(
            41,
            "The %s stabs you for %d damage!",
            "The %s stabs %s for %s damage!",
            "The kobold thief falls to the ground with a shrill cry.",
        ),
        msg(
            8237,
            "smack|whap|beat",
            "smacks|whaps|beats",
            "smacks|whaps|beats",
        ),
        msg(8289, "swipe at", "swipes at", "swipes at"),
        msg(
            8228,
            "impale|skewer|slash",
            "impales|skewers|slashes",
            "impales|skewers|slashes",
        ),
        msg(8287, "lunge at", "lunges at", "lunges at"),
        msg(
            8294,
            "The %s %slunges at %s, %sbut %s dodges out of the way!",
            "The %s %slunges at %syou!",
            "The %s %slunges at %s! %s",
        ),
        msg(
            8296,
            "The %s %slashes at %s, %sbut %s dodges out of the way!",
            "The %s %sflails at you!",
            "The %s %sflails at %s!",
        ),
        msg(
            8297,
            "The %s %s you, but your armour deflects the blow!",
            "The %s %s %s, but %s armour deflects the blow!",
            "The %s %s you with their %s, but you dodge!",
        ),
        msg(
            8307,
            "The %s %slunges at you, but your armour deflects the blow!",
            "The %s %slunges at %s, but %s armour deflects the blow!",
            "The %s %slunges at %syou, but you dodge out of the way!",
        ),
        msg(
            8309,
            "The %s %slashes at you, but your armour deflects the blow!",
            "The %s %slashes at %s, but %s armour deflects the blow!",
            "The %s %slashes at %syou, but you dodge out of the way!",
        ),
        msg(
            8310,
            "The %s %s %s with their %s, but %s dodges!",
            "The %s %s you with their %s!",
            "The %s %s %s with their %s!",
        ),
    ]
}

/// One attack slot of a known monster.
// one argument per record field the fights read
#[allow(clippy::too_many_arguments)]
pub fn attack(
    kind: MonsterAttackType,
    acc: i16,
    pct: u8,
    min: i16,
    max: i16,
    energy: i16,
    hit: i32,
    def: i32,
    miss: i32,
) -> silvermere_types::records::MonsterAttack {
    silvermere_types::records::MonsterAttack {
        kind,
        accuracy: acc,
        pct,
        min,
        max,
        hitmsg: MessageNo(hit),
        defmsg: MessageNo(def),
        missmsg: MessageNo(miss),
        energy,
        hitspell: Default::default(),
    }
}

// one argument per record field the fights read
#[allow(clippy::too_many_arguments)]
pub fn known(
    n: MonsterNo,
    name: &str,
    ac: i16,
    dr: i16,
    exp: i32,
    maxhp: i16,
    weapon: i32,
    slot0: silvermere_types::records::MonsterAttack,
    death: i32,
) -> silvermere_types::records::KnownMonster {
    let mut k = blank::clear_known_monster(n);
    k.name = name.into();
    k.level = 1;
    k.ac = ac;
    k.dr = dr;
    k.exp = exp;
    k.maxhp = maxhp;
    k.energy = 1000;
    k.alignment = Alignment::ChaoticEvil;
    k.montype = MonsterType::Lair;
    k.followpct = 20;
    k.magicres = 30;
    k.weapon = ItemNo(weapon);
    k.deathmsg = MessageNo(death);
    k.attacks[0] = slot0;
    k
}

/// The arena, the reincarnation room, the stock records.
pub fn world() -> World {
    let mut s = tiny_snapshot();
    let mut arena = blank::clear_room(RoomKey::new(1, ARENA));
    arena.name = "Newhaven Arena".into();
    s.rooms.push(arena);
    s.messages = messages();
    let mut staff = blank::clear_item(QUARTERSTAFF);
    staff.name = "quarterstaff".into();
    staff.item_type = ItemType::Weapon;
    staff.weight = 100;
    staff.mindmg = 2;
    staff.maxdmg = 12;
    staff.speed = 1200;
    staff.strreq = 30;
    staff.hitmsg = MessageNo(8237);
    staff.missmsg = MessageNo(8289);
    staff.robable = 1;
    s.items.push(staff);
    let mut sword = blank::clear_item(SHORTSWORD);
    sword.name = "shortsword".into();
    sword.item_type = ItemType::Weapon;
    sword.weight = 65;
    sword.mindmg = 2;
    sword.maxdmg = 9;
    sword.speed = 1000;
    sword.strreq = 30;
    sword.hitmsg = MessageNo(8228);
    sword.missmsg = MessageNo(8287);
    sword.robable = 1;
    s.items.push(sword);
    s.monsters.push(known(
        RAT,
        "giant rat",
        0,
        1,
        9,
        12,
        0,
        attack(
            MonsterAttackType::Normal,
            10,
            100,
            2,
            10,
            1000,
            27,
            8307,
            8294,
        ),
        27,
    ));
    s.monsters.push(known(
        KOBOLD,
        "kobold thief",
        10,
        1,
        13,
        20,
        67,
        attack(
            MonsterAttackType::Normal,
            15,
            100,
            1,
            8,
            666,
            41,
            8297,
            8310,
        ),
        41,
    ));
    s.monsters.push(known(
        SLIME,
        "acid slime",
        0,
        0,
        16,
        25,
        0,
        attack(
            MonsterAttackType::Normal,
            20,
            100,
            2,
            9,
            1000,
            35,
            8309,
            8296,
        ),
        35,
    ));
    let mut witchunter = blank::clear_class(WITCHUNTER);
    witchunter.name = "Witchunter".into();
    witchunter.exp = 30;
    witchunter.combat = 7;
    witchunter.hplevel = 4;
    witchunter.basehp = 6;
    witchunter.abilities[0] = (Ability::Bash, 0);
    witchunter.abilities[1] = (Ability::AntiMagic, 0);
    witchunter.abilities[2] = (Ability::HitMagical, 10);
    s.classes.push(witchunter);
    let mut kang = blank::clear_race(KANG);
    kang.name = "Kang".into();
    kang.exp = 35;
    kang.abilities[0] = (Ability::PoisonImmune, 100);
    kang.abilities[1] = (Ability::DamageResist, 10);
    kang.abilities[2] = (Ability::Defence, 5);
    s.races.push(kang);
    let mut config = test_config();
    config.death_hp = -10;
    let mut w = World::load(config, 8, s, 0).expect("world loads");
    w.rng = SeededRng::new(7);
    w
}

/// A level-1 Kang Witchunter in the arena with the quarterstaff wielded.
pub fn kang(w: &mut World, name: &str, msglevel: MessageLevel) -> SessionId {
    let id = enter(w, name, ARENA, msglevel);
    let s = w.session_mut(id).unwrap();
    s.account = Some(AccountRef {
        id: AccountId(i64::from(id.0) + 1),
        username: name.to_ascii_uppercase(),
        sysop: false,
        gameop: false,
        sex: b'M',
    });
    s.created = true;
    let c = s.character.as_mut().unwrap();
    c.settings = PlayerSettings::VALIDATED;
    c.race = KANG;
    c.class = WITCHUNTER;
    c.level = 1;
    (c.str, c.intel, c.wil, c.hea, c.agi, c.cha) = (55, 30, 45, 50, 30, 30);
    (c.hp, c.maxhp) = (48, 48);
    (c.energy, c.maxenergy) = (1000, 1000);
    c.lives = 9;
    c.items[0] = QUARTERSTAFF;
    c.itemuses[0] = -1;
    c.weapon = QUARTERSTAFF;
    id
}

/// An active monster of `known` in `room`, numbered `n`, full of hit points and energy.
pub fn spawn(w: &mut World, known: MonsterNo, room: u32, n: u16) -> ActiveMonsterId {
    let k = w.monsters.get(&known).unwrap().clone();
    let number = ActiveMonsterId(i32::from(n));
    let mon = ActiveMonster {
        number,
        knownnum: k.number,
        level: k.level,
        map: MapId(1),
        room: RoomId(room),
        poison: 0,
        energy: k.energy,
        hp: k.maxhp,
        following: String::new(),
        trail: std::array::from_fn(|_| RoomId::default()),
        hunters: std::array::from_fn(|_| ActiveMonsterId::default()),
        hunting: ActiveMonsterId::default(),
        name: k.name.clone(),
        wornitem: ItemNo::default(),
        weapon: k.weapon,
        items: std::array::from_fn(|_| (ItemNo::default(), 0)),
        cash: Coins::default(),
        maxhp: k.maxhp,
        alignment: k.alignment,
        followpct: k.followpct,
        dr: k.dr,
        ac: k.ac,
        exp: k.exp,
        maxenergy: k.energy as i16,
        friendly: 0,
        genroom: RoomId(room),
        inactive: 0,
        flags: ActiveMonsterFlags::empty(),
        montype: k.montype,
        target: -1,
        hpregen: k.hpregen,
        lastdir: 0,
        lastupd: 0,
        grouprole: GroupRole::Solo,
        spells: std::array::from_fn(|_| ActiveSpell {
            spell: Default::default(),
            value: 0,
            rounds: 0,
        }),
        downrounds: 0,
        created: 0,
    };
    w.active_monsters.insert(mon);
    let key = RoomKey::new(1, room);
    let rs = w.room_state.get_mut(&key).unwrap();
    let slot = rs.monsters.iter_mut().find(|m| m.0 == 0).unwrap();
    *slot = number;
    number
}

/// Everything written to `id` since the last call, ANSI kept.
pub fn raw(w: &mut World, id: SessionId) -> String {
    let prompt = silvermere_engine::tell::prompt_bytes(w, id);
    let palette = silvermere_engine::tell::palette_of(w, id);
    let s = w.session_mut(id).unwrap();
    let b = s.output.render(palette, &prompt);
    s.output.clear();
    String::from_utf8_lossy(&b).into_owned()
}

/// The screen lines written to `id` since the last call: ANSI off, split at line ends,
/// prompts and empty lines dropped.
pub fn lines(w: &mut World, id: SessionId) -> Vec<String> {
    // ANSI_CLRLINE (ESC[79D ESC[K) wipes the prompt the line was written after
    let text = raw(w, id).replace("\x1b[79D\x1b[K", "\r\n");
    let plain = String::from_utf8_lossy(&strip_ansi(text.as_bytes())).into_owned();
    plain
        .split("\r\n")
        .map(|l| l.trim_matches([' ', '\u{7}']).to_owned())
        .filter(|l| !l.is_empty() && !l.starts_with("[HP="))
        .collect()
}

pub fn hp(w: &World, id: SessionId) -> i16 {
    w.session(id).unwrap().player().unwrap().hp
}

/// One auto-combat round of the player's: a full pool first, as the energy tick gives it.
pub fn round(w: &mut World, id: SessionId, mon: ActiveMonsterId) -> Option<Outcome> {
    w.session_mut(id)
        .unwrap()
        .character
        .as_mut()
        .unwrap()
        .energy = 1000;
    attack_user_monster(w, id, mon, Move::Attack, Move::Attack, Mode::Auto)
}

/// One round of the monster's, with its pool full.
pub fn monster_round(w: &mut World, mon: ActiveMonsterId, id: SessionId) -> Option<Outcome> {
    if let Some(m) = w.active_monsters.values_mut().find(|m| m.number == mon) {
        m.energy = m.maxenergy as u16;
    }
    attack_monster_user(w, mon, id)
}

pub fn alive(w: &World, mon: ActiveMonsterId) -> bool {
    w.active_monsters.values().any(|m| m.number == mon)
}

// the whole fight.
