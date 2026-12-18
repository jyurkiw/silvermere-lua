//! A pack's login on PostgreSQL: the pack's SQL (its migrations) runs on a connection that
//! logs in as the pack's role, never as silvermere's user with `SET ROLE`, which the SQL
//! could undo with `RESET ROLE` (docs/pack-tables.md#the-packs-login). The password is
//! made here, kept in `data/pack-tables/<role>.secret`, and given to the database only as
//! a SCRAM-SHA-256 hash, so it's never in SQL, a log or `--print-sql`.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use sqlx::Connection as _;

/// The folder under the data directory the passwords are kept in.
pub const DIR: &str = "pack-tables";

/// Where the password of `role` is kept.
pub fn secret_path(data_dir: &Path, role: &str) -> PathBuf {
    data_dir.join(DIR).join(format!("{role}.secret"))
}

/// The kept password of `role`, if there is one.
pub fn existing(data_dir: &Path, role: &str) -> Option<String> {
    let s = std::fs::read_to_string(secret_path(data_dir, role)).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// The kept password of `role`, made and kept first when there's none: 32 random bytes in
/// hex, in a file only its owner can read.
pub fn password(data_dir: &Path, role: &str) -> anyhow::Result<String> {
    if let Some(p) = existing(data_dir, role) {
        return Ok(p);
    }
    let mut bytes = [0u8; 32];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut bytes);
    let p = hex(&bytes);
    let path = secret_path(data_dir, role);
    std::fs::create_dir_all(path.parent().expect("has a folder"))?;
    write_private(&path, &p)
        .map_err(|e| anyhow::anyhow!("keeping the password in {}: {e}", path.display()))?;
    Ok(p)
}

#[cfg(unix)]
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

#[cfg(not(unix))]
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    std::fs::write(path, text)
}

/// `database_url` logging in as `role` with `password` instead of silvermere's user, to
/// silvermere's database `database` (named, since a URL without one means the database
/// named after whoever logs in): the same host, port and options.
pub fn url(database_url: &str, database: &str, role: &str, password: &str) -> String {
    let (scheme, rest) = database_url
        .split_once("://")
        .unwrap_or(("postgres", database_url));
    // the authority ends at the first '/' or '?'; its user part, at its last '@'
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let query = tail.find('?').map_or("", |i| &tail[i..]);
    // role names are lower-case letters, digits and '_', the password hex: nothing to escape
    format!(
        "{scheme}://{role}:{password}@{host}/{}{query}",
        escape(database)
    )
}

/// `s` with what a URL path can't hold %-escaped.
fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
/// Whether `url` logs in; the database's reason when it doesn't.
pub async fn check(url: &str) -> Result<(), String> {
    sqlx::any::install_default_drivers();
    match sqlx::AnyConnection::connect(url).await {
        Ok(c) => {
            let _ = c.close().await;
            Ok(())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// The SCRAM-SHA-256 verifier PostgreSQL keeps for `password` (RFC 5802, 7677), as
/// `CREATE ROLE ... PASSWORD` takes it: the server stores it as given, never seeing the
/// password.
pub fn verifier(password: &str) -> String {
    let mut salt = [0u8; 16];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut salt);
    verifier_with(password, &salt, 4096)
}

fn verifier_with(password: &str, salt: &[u8], iterations: u32) -> String {
    let salted = pbkdf2_sha256(password.as_bytes(), salt, iterations);
    let client_key = hmac_sha256(&salted, b"Client Key");
    let stored_key = Sha256::digest(client_key);
    let server_key = hmac_sha256(&salted, b"Server Key");
    format!(
        "SCRAM-SHA-256${iterations}:{}${}:{}",
        base64(salt),
        base64(&stored_key),
        base64(&server_key)
    )
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let (mut inner, mut outer) = (Sha256::new(), Sha256::new());
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// PBKDF2-HMAC-SHA256 for one 32-byte block, all SCRAM needs.
fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut first = salt.to_vec();
    first.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &first);
    let mut out = u;
    for _ in 1..iterations {
        u = hmac_sha256(password, &u);
        for (o, b) in out.iter_mut().zip(u) {
            *o ^= b;
        }
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_and_pbkdf2_match_the_published_vectors() {
        // RFC 4231, test case 2
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // RFC 7914, section 11: PBKDF2-HMAC-SHA256, P = "passwd", S = "salt", c = 1
        assert_eq!(
            hex(&pbkdf2_sha256(b"passwd", b"salt", 1)),
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc"
        );
    }

    #[test]
    fn the_verifier_is_scram_sha_256_as_postgres_stores_it() {
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"M"), "TQ==");
        let v = verifier_with("pencil", b"0123456789abcdef", 4096);
        assert!(
            v.starts_with("SCRAM-SHA-256$4096:MDEyMzQ1Njc4OWFiY2RlZg==$"),
            "{v}"
        );
        let keys = v.split_once('$').unwrap().1.split_once('$').unwrap().1;
        let (stored, server) = keys.split_once(':').unwrap();
        assert_eq!((stored.len(), server.len()), (44, 44));
        // a new salt each time
        assert_ne!(verifier("pencil"), verifier("pencil"));
    }

    #[test]
    fn the_url_keeps_everything_but_the_login() {
        assert_eq!(
            url(
                "postgres://silvermere:pw@127.0.0.1:5432/mud?sslmode=require",
                "mud",
                "caravans_db_user",
                "ab12"
            ),
            "postgres://caravans_db_user:ab12@127.0.0.1:5432/mud?sslmode=require"
        );
        // no database in the URL: silvermere's is named
        assert_eq!(
            url(
                "postgres://silvermere:pw@127.0.0.1:5432?options=-c%20search_path%3Dx",
                "silvermere",
                "r",
                "p"
            ),
            "postgres://r:p@127.0.0.1:5432/silvermere?options=-c%20search_path%3Dx"
        );
        assert_eq!(
            url("postgresql://db.example", "My DB", "r", "p"),
            "postgresql://r:p@db.example/My%20DB"
        );
    }
    #[test]
    fn a_password_is_made_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("sm-login-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(existing(&dir, "r"), None);
        let p = password(&dir, "r").unwrap();
        assert_eq!(p.len(), 64);
        assert_eq!(password(&dir, "r").unwrap(), p);
        assert_eq!(existing(&dir, "r"), Some(p));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
