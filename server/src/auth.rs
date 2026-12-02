use crate::config::{Config, User};
use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::http::{header, HeaderMap};
use rand::RngCore;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use totp_rs::{Algorithm, Secret, TOTP};

pub struct Session {
    pub user: String,
    pub run_as: String,
    pub created: Instant,
    pub last_seen: Instant,
}

#[derive(Default)]
pub struct Fail {
    pub count: u32,
    pub locked_until: Option<Instant>,
}

pub struct Auth {
    pub sessions: Mutex<HashMap<String, Session>>,
    pub fails: Mutex<HashMap<String, Fail>>,
    pub last_step: Mutex<HashMap<String, u64>>,
    pub dummy_hash: String,
}

impl Auth {
    pub fn new() -> Self {
        Auth {
            sessions: Default::default(),
            fails: Default::default(),
            last_step: Default::default(),
            // Verified against when the user doesn't exist, so timing doesn't reveal valid names.
            dummy_hash: hash_password("dummy-password-for-timing").unwrap(),
        }
    }
}

pub fn hash_password(pw: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(pw.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

pub fn verify_password(hash: &str, pw: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(h) => Argon2::default().verify_password(pw.as_bytes(), &h).is_ok(),
        Err(_) => false,
    }
}

pub fn make_totp(secret_b32: &str, account: &str) -> Result<TOTP, String> {
    let bytes = Secret::Encoded(secret_b32.to_string()).to_bytes().map_err(|e| format!("{e:?}"))?;
    TOTP::new(Algorithm::SHA1, 6, 1, 30, bytes, Some("vmdash".into()), account.to_string())
        .map_err(|e| e.to_string())
}

/// Returns the matching 30s step for the current code (+-1 step), without consuming it.
pub fn check_totp(auth: &Auth, user: &User, code: &str) -> Option<u64> {
    let t = make_totp(&user.totp_secret, &user.name).ok()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let cur = now / 30;
    let min = auth.last_step.lock().unwrap().get(&user.name).copied().unwrap_or(0);
    [cur.saturating_sub(1), cur, cur + 1]
        .into_iter()
        .find(|&step| step > min && t.generate(step * 30) == code)
}

/// Marks a step as used (call only after the whole login succeeded). False if already used.
pub fn consume_totp(auth: &Auth, user: &str, step: u64) -> bool {
    let mut last = auth.last_step.lock().unwrap();
    if step <= last.get(user).copied().unwrap_or(0) {
        return false;
    }
    last.insert(user.to_string(), step);
    true
}

pub fn new_token() -> String {
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn cookie_name(cfg: &Config) -> &'static str {
    if cfg.secure_cookie { "__Host-sid" } else { "sid" }
}

pub fn cookie_value(cfg: &Config, headers: &HeaderMap) -> Option<String> {
    let name = cookie_name(cfg);
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';').find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

pub fn set_cookie(cfg: &Config, token: &str, max_age: u64) -> String {
    let secure = if cfg.secure_cookie { "; Secure" } else { "" };
    format!("{}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}{secure}", cookie_name(cfg))
}

/// Returns (token, user, run_as) for a valid, unexpired session and refreshes its idle timer.
pub fn session_from(cfg: &Config, auth: &Auth, headers: &HeaderMap) -> Option<(String, String, String)> {
    let token = cookie_value(cfg, headers)?;
    session_check(cfg, auth, &token).map(|(u, r)| (token, u, r))
}

pub fn session_check(cfg: &Config, auth: &Auth, token: &str) -> Option<(String, String)> {
    let mut s = auth.sessions.lock().unwrap();
    let now = Instant::now();
    let sess = s.get_mut(token)?;
    let idle = now.duration_since(sess.last_seen).as_secs();
    let age = now.duration_since(sess.created).as_secs();
    if idle > cfg.idle_timeout_secs || age > cfg.max_session_secs {
        s.remove(token);
        return None;
    }
    sess.last_seen = now;
    Some((sess.user.clone(), sess.run_as.clone()))
}

/// Cross-site request / websocket hijack protection: Origin must match this host.
pub fn origin_ok(cfg: &Config, h: &HeaderMap) -> bool {
    let Some(origin) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else { return false };
    if cfg.allowed_origins.iter().any(|a| a == origin) {
        return true;
    }
    let Some(host) = h.get(header::HOST).and_then(|v| v.to_str().ok()) else { return false };
    let rest = if cfg.secure_cookie {
        origin.strip_prefix("https://")
    } else {
        origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://"))
    };
    rest == Some(host)
}

const IP_LIMIT: u32 = 5;
const USER_LIMIT: u32 = 10;
const LOCK_SECS: u64 = 300;

pub fn is_locked(auth: &Auth, keys: &[String]) -> bool {
    let f = auth.fails.lock().unwrap();
    let now = Instant::now();
    keys.iter().any(|k| f.get(k).and_then(|x| x.locked_until).map_or(false, |t| t > now))
}

pub fn record_fail(auth: &Auth, ip_key: &str, user_key: &str) {
    let mut f = auth.fails.lock().unwrap();
    for (k, limit) in [(ip_key, IP_LIMIT), (user_key, USER_LIMIT)] {
        let e = f.entry(k.to_string()).or_default();
        if e.locked_until.map_or(false, |t| t <= Instant::now()) {
            *e = Fail::default();
        }
        e.count += 1;
        if e.count >= limit {
            e.locked_until = Some(Instant::now() + std::time::Duration::from_secs(LOCK_SECS));
        }
    }
    if f.len() > 10_000 {
        f.retain(|_, v| v.locked_until.map_or(false, |t| t > Instant::now()));
    }
}

pub fn clear_fails(auth: &Auth, ip_key: &str, user_key: &str) {
    let mut f = auth.fails.lock().unwrap();
    f.remove(ip_key);
    f.remove(user_key);
}
