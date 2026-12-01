//! `math.random` over the game's random source.
//!
//! The game's draw (`genrdn`) gives at most 15 bits and is exact only for `0 <= lo` and
//! `hi <= 32768`, so wider or negative ranges are built here from one or two draws offset
//! from zero. Lua's three forms are kept: `random()` is a float in `[0, 1)`, `random(m)`
//! is `1..=m`, `random(m, n)` is `m..=n`.

use silvermere_rules::rng::Rng;

/// The span of one draw: `range(0, DRAW)` is `0..DRAW`.
const DRAW: i64 = 32768;

/// A whole number in `lo..=hi` (`lo <= hi`).
pub(crate) fn between(rng: &mut dyn Rng, lo: i64, hi: i64) -> i64 {
    let span = hi - lo + 1;
    if span <= DRAW {
        lo + i64::from(rng.range(0, span as i32))
    } else {
        // two draws make 30 bits; the small bias of the modulo doesn't matter to scripts
        let wide =
            i64::from(rng.range(0, DRAW as i32)) * DRAW + i64::from(rng.range(0, DRAW as i32));
        lo + wide % span
    }
}

/// A float in `[0, 1)`.
pub(crate) fn unit(rng: &mut dyn Rng) -> f64 {
    f64::from(rng.range(0, DRAW as i32)) / DRAW as f64
}

/// Lua's `math.random` with its argument forms; an error for an empty range.
pub(crate) fn random(
    rng: &mut dyn Rng,
    m: Option<i64>,
    n: Option<i64>,
) -> Result<RandomValue, String> {
    match (m, n) {
        (None, _) => Ok(RandomValue::Float(unit(rng))),
        (Some(m), None) => {
            if m < 1 {
                return Err("bad argument #1 to 'random' (interval is empty)".into());
            }
            Ok(RandomValue::Int(between(rng, 1, m)))
        }
        (Some(m), Some(n)) => {
            if m > n {
                return Err("bad argument #2 to 'random' (interval is empty)".into());
            }
            Ok(RandomValue::Int(between(rng, m, n)))
        }
    }
}

/// What `math.random` returns.
pub(crate) enum RandomValue {
    Float(f64),
    Int(i64),
}
