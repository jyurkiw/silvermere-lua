//! Reading a file, with errors for somebody who wrote it by hand.

use serde::de::DeserializeOwned;
use serde_json::Value;

pub(crate) fn read<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    let text = text.trim_start_matches('\u{feff}');
    // null would otherwise read as a field left out
    if let Ok(v) = serde_json::from_str::<Value>(text)
        && let Some(at) = null(&v, "")
    {
        return Err(format!("`{at}` is null: leave the field out instead"));
    }
    serde_json::from_str(text).map_err(|e| say(&e))
}

/// Where the first null is: `attacks[1].min`.
fn null(v: &Value, at: &str) -> Option<String> {
    match v {
        Value::Null => Some(at.to_string()),
        Value::Array(l) => l
            .iter()
            .enumerate()
            .find_map(|(i, v)| null(v, &format!("{at}[{}]", i + 1))),
        Value::Object(m) => m.iter().find_map(|(k, v)| {
            let dot = if at.is_empty() { "" } else { "." };
            null(v, &format!("{at}{dot}{k}"))
        }),
        _ => None,
    }
}

/// serde's error with the place first, and the likeliest field in place of all of them.
fn say(e: &serde_json::Error) -> String {
    let all = e.to_string();
    let what = all.split(" at line ").next().unwrap_or(&all);
    let what = match what.split_once(", expected ") {
        Some((wrong, right)) if wrong.starts_with("unknown field") => {
            let quoted = |s: &str| -> Vec<String> {
                s.split('`')
                    .skip(1)
                    .step_by(2)
                    .map(str::to_string)
                    .collect()
            };
            let typed = quoted(wrong).concat();
            match quoted(right)
                .into_iter()
                .map(|f| (steps(&typed, &f), f))
                .min()
            {
                Some((n, f)) if n <= 2 => format!("{wrong}: did you mean `{f}`?"),
                _ => what.to_string(),
            }
        }
        _ => what.to_string(),
    };
    format!("line {}, column {}: {what}", e.line(), e.column())
}

/// How many letters to add, drop or change to get from `a` to `b`.
fn steps(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let change = corner + usize::from(x != *y);
            corner = row[j + 1];
            row[j + 1] = change.min(row[j] + 1).min(corner + 1);
        }
    }
    row[b.len()]
}

/// Whether a file is a stub: a record with `lua` at its top.
pub(crate) fn is_stub(text: &str) -> bool {
    serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
        .is_ok_and(|v| v.get("lua").is_some())
}
