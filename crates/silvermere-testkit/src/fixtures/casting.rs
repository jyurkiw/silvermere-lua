//! The casting fixture: stock spells, a druid and monsters to cast at.
//!
//! Class 13 Druid, class 12 Mage, race 1 Human; spells 25 vine strike, 27 mend, 26
//! starlight, 14 bless and 120 fireball; known monsters 7 kobold thief, 1 giant rat and
//! 5 acid slime (their hit points raised so a round never kills them), in room 2140.
use super::base::{enter, test_config, tiny_snapshot};
use silvermere_engine::SessionId;
use silvermere_engine::commands::input::execute_input;
use silvermere_engine::world::{World, blank};
use silvermere_rules::SeededRng;
use silvermere_text::strip_ansi;
use silvermere_types::enums::{
    Ability, Alignment, Element, GroupRole, Magery, MessageLevel, MonsterType, ResistMode,
    ResistStat, SpellTarget, SpellType,
};
use silvermere_types::flags::{ActiveMonsterFlags, PlayerSettings, SpellFlags};
use silvermere_types::ids::{
    ActiveMonsterId, ClassNo, ItemNo, MapId, MessageNo, MonsterNo, RaceNo, RoomId, RoomKey, SpellNo,
};
use silvermere_types::records::{ActiveMonster, ActiveSpell, Coins, Message, Spell};

pub const ROOM: u32 = 2140;
pub const DRUID: ClassNo = ClassNo(13);
pub const MAGE: ClassNo = ClassNo(12);
pub const HUMAN: RaceNo = RaceNo(1);
pub const VINE: SpellNo = SpellNo(25);
pub const MEND: SpellNo = SpellNo(27);
pub const STAR: SpellNo = SpellNo(26);
pub const BLESS: SpellNo = SpellNo(14);
pub const FBAL: SpellNo = SpellNo(120);
pub const KOBOLD: MonsterNo = MonsterNo(7);
pub const RAT: MonsterNo = MonsterNo(1);
pub const SLIME: MonsterNo = MonsterNo(5);

pub fn msg(n: i32, a: &str, b: &str, c: &str) -> Message {
    Message {
        number: MessageNo(n),
        msgs: [a.into(), b.into(), c.into()],
    }
}

/// A spell record from the fields that differ from a blank one.
#[allow(clippy::too_many_arguments)]
pub fn spell(
    n: i16,
    name: &str,
    short: &str,
    kind: SpellType,
    target: SpellTarget,
    magery: Magery,
    level: u16,
    energy: u16,
    mana: i16,
    (minval, maxval): (i16, i16),
    (mininc, minlvls, maxinc, maxlvls): (u8, u8, u8, u8),
    diff: i16,
    duration: i16,
    msgnum: i32,
    abilities: &[(Ability, i16)],
) -> Spell {
    let mut a: [(Ability, i16); 10] = std::array::from_fn(|_| (Ability::None, 0));
    for (i, x) in abilities.iter().enumerate() {
        a[i] = *x;
    }
    Spell {
        number: SpellNo(n),
        name: name.into(),
        descs: [String::new(), String::new()],
        resist: 0,
        levelcap: 0,
        flags: SpellFlags::empty(),
        abilities: a,
        energy,
        level,
        minval,
        maxval,
        spell_type: kind,
        resmode: ResistMode::from_code(0),
        diff,
        durlvl: 0,
        target,
        duration,
        element: Element::from_code(4),
        resstat: ResistStat::from_code(0),
        magery,
        msgnum: MessageNo(msgnum),
        mana,
        maxinc,
        maxlvls,
        magelvl: 0,
        mininc,
        minlvls,
        durinc: 0,
        durlvls: 0,
        shortnm: short.into(),
    }
}

pub fn spells() -> Vec<Spell> {
    let mut vine = spell(
        25,
        "vine strike",
        "vine",
        SpellType::Autocombat,
        SpellTarget::MonsterOrSingle,
        Magery::Druid,
        1,
        1000,
        1,
        (4, 9),
        (0, 0, 1, 2),
        15,
        0,
        14,
        &[(Ability::DamageArmour, 0)],
    );
    vine.levelcap = 6;
    let mut mend = spell(
        27,
        "mend",
        "mend",
        SpellType::General,
        SpellTarget::SelfOrSingle,
        Magery::Druid,
        2,
        0,
        4,
        (3, 12),
        (1, 3, 1, 2),
        8,
        0,
        8250,
        &[(Ability::Heal, 0), (Ability::AffectsLiving, 0)],
    );
    mend.levelcap = 30;
    let star = spell(
        26,
        "starlight",
        "star",
        SpellType::General,
        SpellTarget::OnSelf,
        Magery::Druid,
        1,
        0,
        4,
        (175, 175),
        (0, 0, 0, 0),
        0,
        80,
        8249,
        &[(Ability::RoomLight, 0), (Ability::DescMsg, 2092)],
    );
    let bless = spell(
        14,
        "bless",
        "bles",
        SpellType::General,
        SpellTarget::SelfOrSingle,
        Magery::Priest,
        2,
        0,
        4,
        (3, 3),
        (0, 0, 0, 0),
        5,
        40,
        16,
        &[(Ability::AvBless, 0), (Ability::DescMsg, 8539)],
    );
    let mut fbal = spell(
        120,
        "fireball",
        "fbal",
        SpellType::Autocombat,
        SpellTarget::FullAttack,
        Magery::Mage,
        15,
        1000,
        34,
        (33, 45),
        (0, 0, 3, 1),
        -20,
        0,
        99,
        &[(Ability::DamageArmour, 0), (Ability::StartMsg, 100)],
    );
    fbal.flags = SpellFlags::ALTMSG;
    fbal.levelcap = 23;
    fbal.magelvl = 1;
    fbal.element = Element::from_code(1);
    vec![vine, mend, star, bless, fbal]
}

pub fn messages() -> Vec<Message> {
    vec![
        msg(
            14,
            "You cast %s at %s for %d damage!",
            "%s casts %s on you for %d damage!",
            "%s casts %s on %s for %s damage!",
        ),
        msg(
            16,
            "You cast %s on %s!",
            "%s casts a spell on you!",
            "%s casts %s on %s!",
        ),
        msg(
            99,
            "The fireball explodes, %scausing %d damage!",
            "You take %d damage from the explosion!",
            "An explosion rocks %sthe room for %s damage!",
        ),
        msg(
            100,
            "You throw a fireball!",
            "%s throws a fireball!",
            "%s throws a fireball!",
        ),
        msg(
            2092,
            "Your starlight spell fades away.",
            "",
            "You are surrounded by a shimmering light!",
        ),
        msg(8249, "You cast %s!", "%s casts %s!", "%s casts %s!"),
        msg(
            8250,
            "You cast %s on %s, regenerating %d damage!",
            "%s casts %s on you, regenerating some of your wounds!",
            "%s casts %s on %s!",
        ),
        msg(
            8539,
            "The effects of bless wear off!",
            "",
            "You feel lucky!",
        ),
    ]
}

pub fn known(n: MonsterNo, name: &str, magicres: i16) -> silvermere_types::records::KnownMonster {
    let mut k = blank::clear_known_monster(n);
    k.name = name.into();
    k.level = 1;
    k.exp = 10;
    k.maxhp = 500;
    k.energy = 1000;
    k.alignment = Alignment::ChaoticEvil;
    k.montype = MonsterType::Lair;
    k.followpct = 20;
    k.magicres = magicres;
    k
}

pub fn world() -> World {
    let mut s = tiny_snapshot();
    s.messages = messages();
    s.spells = spells();
    s.monsters.push(known(KOBOLD, "kobold thief", 32));
    s.monsters.push(known(RAT, "giant rat", 30));
    s.monsters.push(known(SLIME, "acid slime", 32));
    // two daggers for the ambiguous target name
    for (n, name) in [(1, "long dagger"), (2, "short dagger")] {
        let itm = s.items.iter_mut().find(|i| i.number == ItemNo(n)).unwrap();
        itm.name = name.into();
        itm.weight = 1;
    }
    let mut druid = blank::clear_class(DRUID);
    druid.name = "Druid".into();
    druid.magery = Magery::Druid;
    druid.magelvl = 3;
    druid.combat = 4;
    s.classes.push(druid);
    let mut mage = blank::clear_class(MAGE);
    mage.name = "Mage".into();
    mage.magery = Magery::Mage;
    mage.magelvl = 3;
    s.classes.push(mage);
    let mut human = blank::clear_race(HUMAN);
    human.name = "Human".into();
    s.races.retain(|r| r.number != HUMAN);
    s.races.push(human);
    let mut w = World::load(test_config(), 8, s, 0).expect("world loads");
    w.rng = SeededRng::new(11);
    w
}

/// A druid of `level` in the start room with vine strike, mend and starlight learned.
pub fn druid(w: &mut World, name: &str, level: u16) -> SessionId {
    let id = enter(w, name, ROOM, MessageLevel::Low);
    let c = w.session_mut(id).unwrap().character.as_mut().unwrap();
    c.settings = PlayerSettings::VALIDATED | PlayerSettings::CANCAST;
    c.class = DRUID;
    c.race = HUMAN;
    c.level = level;
    (c.hp, c.maxhp) = (30, 40);
    (c.mana, c.maxmana) = (20, 20);
    (c.energy, c.maxenergy) = (1000, 1000);
    c.spellcast = 60;
    c.nspellslots = 100;
    c.spellbook = vec![SpellNo(0); 100];
    c.spellbook[0] = VINE;
    c.spellbook[1] = MEND;
    c.spellbook[2] = STAR;
    id
}

pub fn spawn(w: &mut World, known: MonsterNo, n: i32) -> ActiveMonsterId {
    let k = w.monsters.get(&known).unwrap().clone();
    let number = ActiveMonsterId(n);
    w.active_monsters.insert(ActiveMonster {
        number,
        knownnum: k.number,
        level: k.level,
        map: MapId(1),
        room: RoomId(ROOM),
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
        genroom: RoomId(ROOM),
        inactive: 0,
        flags: ActiveMonsterFlags::empty(),
        montype: k.montype,
        target: -1,
        hpregen: 0,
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
    });
    let rs = w.room_state.get_mut(&RoomKey::new(1, ROOM)).unwrap();
    *rs.monsters.iter_mut().find(|m| m.0 == 0).unwrap() = number;
    number
}

pub fn plr(w: &mut World, id: SessionId) -> &mut silvermere_types::records::Character {
    w.session_mut(id).unwrap().character.as_mut().unwrap()
}

pub fn mon_hp(w: &World, n: ActiveMonsterId) -> i16 {
    w.active_monsters
        .values()
        .find(|m| m.number == n)
        .map_or(0, |m| m.hp)
}

/// The screen lines written to `id` since the last call: ANSI off, prompts and blank lines
/// dropped.
pub fn lines(w: &mut World, id: SessionId) -> Vec<String> {
    let prompt = silvermere_engine::tell::prompt_bytes(w, id);
    let palette = silvermere_engine::tell::palette_of(w, id);
    let s = w.session_mut(id).unwrap();
    let b = s.output.render(palette, &prompt);
    s.output.clear();
    let text = String::from_utf8_lossy(&b).replace("\x1b[79D\x1b[K", "\r\n");
    String::from_utf8_lossy(&strip_ansi(text.as_bytes()))
        .split("\r\n")
        .map(|l| l.trim_matches([' ', '\u{7}']).to_owned())
        .filter(|l| !l.is_empty() && !l.starts_with("[HP="))
        .collect()
}

pub fn run(w: &mut World, id: SessionId, line: &str) -> Vec<String> {
    lines(w, id);
    execute_input(w, id, line, false);
    lines(w, id)
}

/// What the energy round leaves a player with (`energy_update_character` and
/// `background_energy`): a full pool and one General cast.
pub fn energy_round(w: &mut World, id: SessionId) {
    let c = plr(w, id);
    c.energy = c.maxenergy;
    c.settings.insert(PlayerSettings::CANCAST);
}

// `vine kobold` names the spell by its short name;
// an instant attack spell by hand starts the fight without casting, and auto-combat then
// casts it every round (one cast a round with 1000 energy), mana down 1 a cast.
