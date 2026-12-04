//! Names for numbered records: `scripts/ids.lock`.
//!
//! The world's records point at each other by number, and a character keeps the numbers of
//! its class and items. Scripts name their new records instead (`id = "incineration_gavel"`)
//! and the number is chosen the first time, from the fork's range for the kind, then kept
//! in the lock file, committed with the scripts, so it never changes. A name that leaves
//! the scripts keeps its number in the lock: it is never given to another record, so an
//! old character's item can't turn into a different new one.
//!
//! The file is one line per name, `kind name = number`, with `#` comments:
//!
//! ```text
//! # numbers chosen for the scripts' names; keep this file with the scripts
//! class war_mage = 16
//! item incineration_gavel = 9300
//! item armsman-weapons:throwing_axe = 9301
//! ```
//!
//! A pack's names are written `pack:name` ([`scoped`]), so two packs can each name a
//! record the same. A pack asking for a name it doesn't have yet takes over the same bare
//! name, if the lock has one and no loose script uses it: a loose script moved into a pack
//! keeps its numbers ([`IdLock::take_over`]).

use std::collections::BTreeMap;
use std::fmt;

/// The kinds of record scripts name, each with the numbers its new records take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Class,
    Item,
    Shop,
    Text,
    Message,
    Spell,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::Class,
        Kind::Item,
        Kind::Shop,
        Kind::Text,
        Kind::Message,
        Kind::Spell,
    ];

    /// The kind's word in the lock file and in errors.
    pub const fn word(self) -> &'static str {
        match self {
            Kind::Class => "class",
            Kind::Item => "item",
            Kind::Shop => "shop",
            Kind::Text => "text",
            Kind::Message => "message",
            Kind::Spell => "spell",
        }
    }

    /// The numbers new records of this kind take: above every stock record, below the
    /// field's limit.
    pub const fn range(self) -> (i64, i64) {
        match self {
            Kind::Class => (16, 99),
            Kind::Item => (9000, 29_999),
            Kind::Shop => (900, 9_999),
            Kind::Text => (20_000, 29_999),
            Kind::Message => (20_000, 29_999),
            // a spell number is 16 bits; the stock ones end below 1400
            Kind::Spell => (2000, 9_999),
        }
    }

    pub fn from_word(w: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.word() == w)
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

/// The lock: every name ever given a number.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdLock {
    names: BTreeMap<(Kind, String), i64>,
    changed: bool,
}

/// A problem with the lock file or a name.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    #[error("ids.lock line {line}: {problem}")]
    Line { line: usize, problem: String },
    #[error("{kind} name `{name}`: {problem}")]
    Name {
        kind: Kind,
        name: String,
        problem: String,
    },
    #[error("no free {kind} number left in {lo}..={hi}")]
    Full { kind: Kind, lo: i64, hi: i64 },
}

/// Whether `name` is a good record name: lower-case letters, digits and `_`, starting with a
/// letter, at most 48 characters.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && name.len() <= 48
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Whether `name` is a good name in the lock: a record name ([`valid_name`]), or a pack's
/// one, `pack:name` ([`crate::pack::valid_pack_name`]).
pub fn valid_lock_name(name: &str) -> bool {
    match name.split_once(':') {
        Some((pack, local)) => crate::pack::valid_pack_name(pack) && valid_name(local),
        None => valid_name(name),
    }
}

/// The name `name` has in the lock when a script of `pack` gives it: `pack:name`, unless
/// it's a loose script's (no pack) or already names a pack (`weapons:mjolnir`, another
/// pack's record).
pub fn scoped(pack: Option<&str>, name: &str) -> String {
    match pack {
        Some(p) if !name.contains(':') => format!("{p}:{name}"),
        _ => name.to_string(),
    }
}

impl IdLock {
    /// Reads a lock file's text.
    pub fn parse(text: &str) -> Result<IdLock, IdError> {
        let mut lock = IdLock::default();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let bad = |problem: &str| IdError::Line {
                line: i + 1,
                problem: problem.to_string(),
            };
            let (left, number) = line
                .split_once('=')
                .ok_or_else(|| bad("expected `kind name = number`"))?;
            let mut words = left.split_whitespace();
            let (Some(kind), Some(name), None) = (words.next(), words.next(), words.next()) else {
                return Err(bad("expected `kind name = number`"));
            };
            let kind = Kind::from_word(kind).ok_or_else(|| bad("unknown kind"))?;
            if !valid_lock_name(name) {
                return Err(bad(
                    "a name is lower-case letters, digits and _, after `pack:` for a pack's",
                ));
            }
            let number: i64 = number
                .trim()
                .parse()
                .map_err(|_| bad("the number is not a number"))?;
            if let Some((other, _)) = lock
                .names
                .iter()
                .find(|((k, _), n)| *k == kind && **n == number)
            {
                return Err(bad(&format!("{number} is already `{}`", other.1)));
            }
            if lock
                .names
                .insert((kind, name.to_string()), number)
                .is_some()
            {
                return Err(bad("the name appears twice"));
            }
        }
        Ok(lock)
    }

    /// The number a name has, if any.
    pub fn get(&self, kind: Kind, name: &str) -> Option<i64> {
        self.names.get(&(kind, name.to_string())).copied()
    }

    /// The number of `name`: the one it has, else `wanted` when given and free, else the
    /// lowest free one in the kind's range. `taken` says whether a number is used by the
    /// world (a stock record).
    pub fn assign(
        &mut self,
        kind: Kind,
        name: &str,
        wanted: Option<i64>,
        taken: &dyn Fn(Kind, i64) -> bool,
    ) -> Result<i64, IdError> {
        if !valid_lock_name(name) {
            return Err(IdError::Name {
                kind,
                name: name.into(),
                problem: "a name is lower-case letters, digits and _, starting with a letter"
                    .into(),
            });
        }

        let used =
            |lock: &IdLock, n: i64| lock.names.iter().any(|((k, _), v)| *k == kind && *v == n);
        if let Some(n) = self.get(kind, name) {
            if let Some(w) = wanted
                && w != n
            {
                return Err(IdError::Name {
                    kind,
                    name: name.into(),
                    problem: format!("asks for {w} but ids.lock gives it {n}"),
                });
            }
            return Ok(n);
        }
        let (lo, hi) = kind.range();
        let n = match wanted {
            Some(w) => {
                if used(self, w) || taken(kind, w) {
                    return Err(IdError::Name {
                        kind,
                        name: name.into(),
                        problem: format!("asks for {w}, which is already used"),
                    });
                }
                w
            }
            None => (lo..=hi)
                .find(|&n| !used(self, n) && !taken(kind, n))
                .ok_or(IdError::Full { kind, lo, hi })?,
        };
        self.names.insert((kind, name.to_string()), n);
        self.changed = true;
        Ok(n)
    }

    /// Moves the bare name's number to the pack's name `pack:local`, when the lock has the
    /// bare name and not yet the pack's: a loose script moved into a pack keeps its numbers.
    /// Returns whether it moved.
    pub fn take_over(&mut self, kind: Kind, name: &str) -> bool {
        let Some((_, local)) = name.split_once(':') else {
            return false;
        };
        if self.get(kind, name).is_some() {
            return false;
        }
        let Some(n) = self.names.remove(&(kind, local.to_string())) else {
            return false;
        };
        self.names.insert((kind, name.to_string()), n);
        self.changed = true;
        true
    }

    /// Whether [`assign`](Self::assign) gave out a new number since the lock was read.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// Every (kind, name, number), in order.
    pub fn entries(&self) -> impl Iterator<Item = (Kind, &str, i64)> {
        self.names.iter().map(|((k, n), v)| (*k, n.as_str(), *v))
    }

    /// The lock file's text.
    pub fn to_text(&self) -> String {
        let mut out = String::from(
            "# Numbers chosen for the scripts' record names. Keep this file with the scripts:\n\
             # a character's class and items are stored by number. A removed name keeps its\n\
             # number here so it is never given to another record.\n",
        );
        for (k, n, v) in self.entries() {
            out.push_str(&format!("{k} {n} = {v}\n"));
        }
        out
    }
}
