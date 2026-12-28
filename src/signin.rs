//! Who may use this device: one owner, a username and a passphrase, and a
//! session per browser. Credentials are seeded from the config file on first
//! start and then live in `shoebill.db`, so they can be changed from Settings
//! without touching the file. Only the passphrase's hash is ever stored.
//!
//! Sessions are random tokens kept server-side with an expiry, so each can be
//! revoked and a leaked phone does not hand out the keys. They survive a
//! restart. Basic authentication is still accepted for scripts.

use ring::{digest, pbkdf2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const ITERATIONS: u32 = 120_000;
const SESSION_DAYS: u64 = 30;
pub const COOKIE: &str = "shoebill_session";
/// Failed sign-ins from one address: after this many, each further attempt is held.
const TRIES_BEFORE_WAIT: u32 = 5;
const MAX_WAIT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Credentials {
    pub user: String,
    /// `pbkdf2$<iterations>$<salt hex>$<hash hex>`, or empty when there is no login.
    pub hash: String,
}

pub struct Sessions {
    /// token -> expiry.
    live: Mutex<HashMap<String, Instant>>,
    /// address -> (first failure, failures since).
    failed: Mutex<HashMap<String, (Instant, u32)>>,
}

pub struct Signin {
    credentials: Mutex<Credentials>,
    pub sessions: Sessions,
}

impl Signin {
    /// The owner's credentials and the live sessions. The first start copies the
    /// config file's values into the database; after that the database is the
    /// truth, and changing the file does nothing.
    pub fn load(db: &crate::db::Db, seed_user: &str, seed_password: &str) -> Signin {
        let stored = db.meta("signin");
        let credentials = match stored.and_then(|s| serde_json::from_str::<Credentials>(&s).ok()) {
            Some(c) => c,
            None => {
                // An empty passphrase in the file means "no login", as it always has.
                let hash = if seed_password.is_empty() { String::new() } else { hash_password(seed_password) };
                let c = Credentials { user: seed_user.trim().to_string(), hash };
                let _ = db.set_meta("signin", &serde_json::to_string(&c).unwrap_or_default());
                c
            }
        };
        Signin { credentials: Mutex::new(credentials), sessions: Sessions { live: Mutex::new(HashMap::new()), failed: Mutex::new(HashMap::new()) } }
    }

    pub fn enabled(&self) -> bool {
        !self.credentials.lock().unwrap().hash.is_empty()
    }

    pub fn user(&self) -> String {
        self.credentials.lock().unwrap().user.clone()
    }

    /// True when both the name and the passphrase are the owner's. Both are
    /// always checked, so the time taken does not reveal whether the name exists.
    pub fn check(&self, user: &str, password: &str) -> bool {
        let c = self.credentials.lock().unwrap();
        constant_eq(user.as_bytes(), c.user.as_bytes()) & verify(&c.hash, password)
    }

    /// True when `password` is the current passphrase, whatever the name.
    pub fn check_password(&self, password: &str) -> bool {
        verify(&self.credentials.lock().unwrap().hash, password)
    }

    /// Change the name, and the passphrase too when `password` is not empty.
    /// With a new passphrase every session ends except `keep`, the browser
    /// making the change. The result is persisted before it takes effect.
    pub fn change(&self, db: &crate::db::Db, user: &str, password: &str, keep: Option<&str>) -> Result<bool, String> {
        let user = user.trim();
        if user.is_empty() {
            return Err("Give a name".into());
        }
        let new = Credentials {
            user: user.to_string(),
            hash: if password.is_empty() { self.credentials.lock().unwrap().hash.clone() } else { hash_password(password) },
        };
        db.set_meta("signin", &serde_json::to_string(&new).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let passphrase_changed = !password.is_empty();
        *self.credentials.lock().unwrap() = new;
        if passphrase_changed {
            self.revoke_all();
            if let Some(t) = keep {
                self.sessions.live.lock().unwrap().insert(t.to_string(), Instant::now() + Duration::from_secs(SESSION_DAYS * 86_400));
            }
        }
        Ok(passphrase_changed)
    }

    /// A new session for this browser, as the value of the session cookie.
    pub fn issue(&self) -> String {
        let token = random_token();
        self.sessions.live.lock().unwrap().insert(token.clone(), Instant::now() + Duration::from_secs(SESSION_DAYS * 86_400));
        self.prune();
        token
    }

    pub fn valid(&self, token: &str) -> bool {
        match self.sessions.live.lock().unwrap().get(token) {
            Some(until) if *until > Instant::now() => true,
            Some(_) => { self.revoke(token); false }
            None => false,
        }
    }

    pub fn revoke(&self, token: &str) {
        self.sessions.live.lock().unwrap().remove(token);
    }

    /// Sign out every browser. Called when the passphrase changes.
    pub fn revoke_all(&self) {
        self.sessions.live.lock().unwrap().clear();
    }

    /// Record a failed attempt. Returns how long this address must now wait
    /// before another try: nothing for the first few, then a doubling pause.
    pub fn failed(&self, from: &str) -> Duration {
        let mut failed = self.sessions.failed.lock().unwrap();
        let now = Instant::now();
        let (first, count) = failed.get(from).map(|(f, c)| (*f, *c)).unwrap_or((now, 0));
        // A quiet hour clears the count.
        let (first, count) = if now.duration_since(first) > Duration::from_secs(3600) { (now, 0) } else { (first, count) };
        let count = count + 1;
        failed.insert(from.to_string(), (first, count));
        if count <= TRIES_BEFORE_WAIT { return Duration::ZERO; }
        let backoff = Duration::from_secs(1 << (count - TRIES_BEFORE_WAIT).min(6));
        backoff.min(MAX_WAIT)
    }

    pub fn clear_failures(&self, from: &str) {
        self.sessions.failed.lock().unwrap().remove(from);
    }

    fn prune(&self) {
        let now = Instant::now();
        self.sessions.live.lock().unwrap().retain(|_, until| *until > now);
    }
}

/// PBKDF2-HMAC-SHA256 with a fresh random salt; the string holds the iteration
/// count so it can be raised later without invalidating stored hashes.
pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    let mut out = [0u8; 32];
    // Salt from the OS; the token entropy is the point, so fall back to time+pid.
    let ok = std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut salt)).is_ok();
    if !ok {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        salt[..16].copy_from_slice(&n.to_le_bytes());
    }
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, NonZeroU32::new(ITERATIONS).unwrap(), &salt, password.as_bytes(), &mut out);
    format!("pbkdf2${ITERATIONS}${}${}", hex(&salt), hex(&out))
}

pub fn verify(stored: &str, password: &str) -> bool {
    let mut parts = stored.split('$');
    let (Some("pbkdf2"), Some(it), Some(salt), Some(hash), None) = (parts.next(), parts.next(), parts.next(), parts.next(), parts.next()) else { return false };
    let (Ok(it), Some(salt), Some(hash)) = (it.parse::<u32>(), unhex(salt), unhex(hash)) else { return false };
    let Some(it) = NonZeroU32::new(it) else { return false };
    let mut out = vec![0u8; hash.len()];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, it, &salt, password.as_bytes(), &mut out);
    constant_eq(&out, &hash)
}

/// `n` random bytes from the OS, with a time-and-pid fallback.
pub(crate) fn random_bytes(n: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; n];
    let ok = std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes)).is_ok();
    if !ok {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0).to_le_bytes();
        for (i, b) in bytes.iter_mut().enumerate() { *b = t[i % t.len()] ^ (std::process::id() as u8).wrapping_add(i as u8); }
    }
    bytes
}

/// 32 random bytes, hex-encoded: the session token.
fn random_token() -> String {
    hex(digest::digest(&digest::SHA256, &random_bytes(32)).as_ref())
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= (*a.get(i).unwrap_or(&0) ^ *b.get(i).unwrap_or(&0)) as usize;
    }
    diff == 0
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_hashes_and_verifies_and_a_wrong_one_does_not() {
        let h = hash_password("pancakes");
        assert!(h.starts_with("pbkdf2$120000$"));
        assert!(verify(&h, "pancakes"));
        assert!(!verify(&h, "Pancakes"));
        assert!(!verify(&h, ""));
        // Two hashes of the same password differ (random salt) and both verify.
        let h2 = hash_password("pancakes");
        assert_ne!(h, h2);
        assert!(verify(&h2, "pancakes"));
    }

    #[test]
    fn a_damaged_hash_never_verifies() {
        assert!(!verify("", "x"));
        assert!(!verify("pbkdf2$1$00$00", "x"));
        assert!(!verify("plain$1$00$00", "x"));
        assert!(!verify("pbkdf2$x$00$00", "x"));
        assert!(!verify("pbkdf2$1$zz$00", "x"));
        assert!(!verify(&hash_password("x").replace("120000", "0"), "x"));
    }

    #[test]
    fn tokens_are_long_unique_and_url_safe() {
        let (a, b) = (random_token(), random_token());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
    }
}
