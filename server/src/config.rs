use serde::Deserialize;

#[derive(Deserialize, Clone)]
pub struct User {
    pub name: String,
    /// argon2id PHC string, created by `vmdash adduser`.
    pub password_hash: String,
    /// base32 TOTP secret, created by `vmdash adduser`.
    pub totp_secret: String,
    /// OS account the terminal runs as ("root" or a normal user).
    pub run_as: String,
}

#[derive(Deserialize, Clone)]
pub struct Config {
    #[serde(default = "d_listen")]
    pub listen: String,
    #[serde(default = "d_web")]
    pub web_dir: String,
    /// Set false only for local testing over plain http.
    #[serde(default = "d_true")]
    pub secure_cookie: bool,
    /// Trust X-Forwarded-For (only when behind your own reverse proxy).
    #[serde(default)]
    pub trust_proxy: bool,
    #[serde(default)]
    pub allowed_origins: Vec<String>,
    #[serde(default = "d_audit")]
    pub audit_log: String,
    #[serde(default = "d_maxterm")]
    pub max_terminals: usize,
    #[serde(default = "d_idle")]
    pub idle_timeout_secs: u64,
    #[serde(default = "d_abs")]
    pub max_session_secs: u64,
    pub users: Vec<User>,
}

fn d_listen() -> String { "127.0.0.1:8080".into() }
fn d_web() -> String { "web".into() }
fn d_true() -> bool { true }
fn d_audit() -> String { "/var/log/vmdash/audit.log".into() }
fn d_maxterm() -> usize { 8 }
fn d_idle() -> u64 { 1800 }
fn d_abs() -> u64 { 43200 }
