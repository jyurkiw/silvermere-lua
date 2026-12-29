//! An area drawn as text: the rooms its `rows` show, the ways between them, and which of its letter's
//! texts each room gets.

use std::collections::{BTreeMap, HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::kinds::{Area, Direction, Place};
use crate::refs::Text;
use crate::rooms::{Door, look, special};

/// A letter for a way: a door, or one that's hidden. It takes the place of a `-` or a `|`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawnWay {
    /// A door, seen from both sides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door: Option<Door>,
    /// Nobody sees it from the west of it, or from the north, until they find it with SEARCH. The way back is
    /// plain.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Added to the chance that a search finds it, -100 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_bonus: Option<i64>,
}

/// A description longer than this may not fit the lines the game has for it, so its detail is left out.
const LONGEST: usize = 415;
/// How many rooms have a detail, in percent, when the letter doesn't say.
const DETAIL_PCT: i64 = 67;

/// A room of a drawing: its name, and the ways out of it.
pub(crate) struct Drawn {
    pub id: String,
    pub place: Place,
    /// Its column and row among the rooms.
    cell: (usize, usize),
    pub exits: BTreeMap<String, Value>,
    /// The ways the drawing itself shows.
    pub ways: Vec<(Direction, String)>,
}

impl Area {
    /// Every room of the drawing, by row and column.
    pub(crate) fn drawn(&self) -> Result<BTreeMap<(usize, usize), Drawn>, String> {
        let grid: Vec<Vec<char>> = self.rows.iter().map(|r| r.chars().collect()).collect();
        if let Some(c) = self.ways.keys().find(|c| "-|/\\X ".contains(**c)) {
            return Err(format!("`ways` has `{c}`, which is a plain way already"));
        }
        let mut rooms: BTreeMap<(usize, usize), Drawn> = BTreeMap::new();
        let (mut places, mut ids) = (HashMap::new(), HashSet::new());
        for (row, line) in grid.iter().enumerate().step_by(2) {
            for (col, letter) in line
                .iter()
                .enumerate()
                .step_by(2)
                .filter(|(_, l)| **l != ' ')
            {
                let at = |e: String| format!("row {}, column {}: {e}", row + 1, col + 1);
                if !places.contains_key(letter) {
                    let place =
                        look(&self.legend, &letter.to_string(), "the legend has").map_err(at)?;
                    if place.name.is_empty() {
                        return Err(at(format!("the legend's `{letter}` has no `name`")));
                    }
                    places.insert(*letter, place);
                }
                let place = places[letter].clone();
                let id = place
                    .id
                    .clone()
                    .unwrap_or_else(|| format!("{}_{}_{}", self.id, col / 2, row / 2));
                if !ids.insert(id.clone()) {
                    return Err(format!(
                        "`{letter}` is the room `{id}`, and it's drawn twice"
                    ));
                }
                let drawn = Drawn {
                    id,
                    place,
                    cell: (col / 2, row / 2),
                    exits: BTreeMap::new(),
                    ways: Vec::new(),
                };
                rooms.insert((row, col), drawn);
            }
        }
        // a letter that's only there for others to be like is fine
        let used = |l: &String| {
            l.chars()
                .next()
                .is_some_and(|c| places.contains_key(&c) && l.chars().count() == 1)
                || self.legend.values().any(|p| p.like.as_ref() == Some(l))
        };
        if let Some(letter) = self.legend.keys().find(|l| !used(l)) {
            return Err(format!("the legend's `{letter}` isn't in the drawing"));
        }
        for (row, line) in grid.iter().enumerate() {
            for (col, way) in line.iter().enumerate().filter(|(_, l)| **l != ' ') {
                use Direction::{East, South, Southeast, Southwest};
                let more = self.ways.get(way);
                // (row, column) of the end nearest the top left, or top right, and the way from it
                let ends: &[((isize, isize), Direction)] = match (row % 2, col % 2, way) {
                    (0, 0, _) => continue,
                    (0, 1, _) if *way == '-' || more.is_some() => &[((0, -1), East)],
                    (1, 0, _) if *way == '|' || more.is_some() => &[((-1, 0), South)],
                    (1, 1, '\\') => &[((-1, -1), Southeast)],
                    (1, 1, '/') => &[((-1, 1), Southwest)],
                    (1, 1, 'X') => &[((-1, -1), Southeast), ((-1, 1), Southwest)],
                    _ => {
                        return Err(format!(
                            "row {}, column {}: `{way}` isn't a way that fits there (rooms are at every other letter of every other row)",
                            row + 1,
                            col + 1
                        ));
                    }
                };
                for &((dr, dc), dir) in ends {
                    let at = |r: isize, c: isize| {
                        Some((row.checked_add_signed(r)?, col.checked_add_signed(c)?))
                            .filter(|k| rooms.contains_key(k))
                    };
                    let (Some(a), Some(b)) = (at(dr, dc), at(-dr, -dc)) else {
                        return Err(format!(
                            "row {}, column {}: `{way}` leads nowhere",
                            row + 1,
                            col + 1
                        ));
                    };
                    let (a_id, b_id) = (rooms[&a].id.clone(), rooms[&b].id.clone());
                    for (k, d, to, there) in [(a, dir, b_id, true), (b, dir.back(), a_id, false)] {
                        let mut exit = json!(to);
                        if let Some(w) = more {
                            let bonus = w.search_bonus.filter(|_| there);
                            let e = special(w.door.as_ref(), w.hidden && there, bonus);
                            if let Some(mut e) = e.map_err(|e| format!("the way `{way}`: {e}"))? {
                                e["to"] = exit;
                                exit = e;
                            }
                        }
                        if let Some(r) = rooms.get_mut(&k) {
                            r.exits.insert(d.word(), exit);
                            r.ways.push((d, to));
                        }
                    }
                }
            }
        }
        Ok(rooms)
    }
}

/// Texts to share out among rooms.
struct Pool<'a> {
    list: &'a [Text],
    /// How often each has been used.
    used: Vec<usize>,
    /// The rooms that have one, and which.
    got: HashMap<(usize, usize), usize>,
}

impl<'a> Pool<'a> {
    /// The pool of these texts among `pools`: letters with the same texts share one.
    fn of<'p>(pools: &'p mut Vec<Pool<'a>>, list: &'a [Text]) -> &'p mut Pool<'a> {
        let n = pools
            .iter()
            .position(|p| p.list == list)
            .unwrap_or_else(|| {
                pools.push(Pool {
                    list,
                    used: vec![0; list.len()],
                    got: HashMap::new(),
                });
                pools.len() - 1
            });
        &mut pools[n]
    }

    /// The one used least that no neighbour has. Which comes first is by where the room is, so the same
    /// drawing always reads the same.
    fn pick(&mut self, cell: (usize, usize)) -> usize {
        let (x, y) = cell;
        let near: HashSet<usize> = (x.saturating_sub(1)..=x + 1)
            .flat_map(|x| (y.saturating_sub(1)..=y + 1).map(move |y| (x, y)))
            .filter_map(|c| self.got.get(&c).copied())
            .collect();
        let (len, seed) = (self.list.len(), x * 7 + y * 13);
        let best = (1..=len)
            .map(|i| (i + seed) % len)
            .filter(|n| !near.contains(n))
            .min_by_key(|n| self.used[*n])
            .unwrap_or(seed % len);
        self.used[best] += 1;
        self.got.insert(cell, best);
        best
    }
}

/// What each room of a drawing says, or `None` for one with no `desc` and no `texts`.
pub(crate) fn describe(rooms: &[Drawn]) -> Vec<Option<Value>> {
    let (mut texts, mut details): (Vec<Pool<'_>>, Vec<Pool<'_>>) = (Vec::new(), Vec::new());
    // how many rooms each pool of details has come to
    let mut turns: Vec<(&[Text], i64)> = Vec::new();
    rooms
        .iter()
        .map(|r| {
            let p = &r.place;
            let own = p.detail.as_ref().map(|d| format!(" {}", d.joined()));
            if let Some(d) = &p.desc {
                return Some(match own {
                    Some(own) => json!(d.joined() + &own),
                    None => json!(d),
                });
            }
            if p.texts.is_empty() {
                return None;
            }
            let mut said = p.texts[Pool::of(&mut texts, &p.texts).pick(r.cell)].joined();
            if !p.details.is_empty() {
                let list = p.details.as_slice();
                let turn = turns.iter().position(|t| t.0 == list).unwrap_or_else(|| {
                    turns.push((list, 0));
                    turns.len() - 1
                });
                let pct = p.detail_pct.unwrap_or(DETAIL_PCT);
                turns[turn].1 += 1;
                let n = turns[turn].1;
                if n * pct / 100 > (n - 1) * pct / 100 {
                    let pool = Pool::of(&mut details, list);
                    let more = list[pool.pick(r.cell)].joined();
                    if said.len() + 1 + more.len() <= LONGEST {
                        said = format!("{said} {more}");
                    } else {
                        pool.got.remove(&r.cell);
                    }
                }
            }
            Some(json!(said + &own.unwrap_or_default()))
        })
        .collect()
}
