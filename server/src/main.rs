mod auth;
mod config;
mod stats;
mod term;

use axum::{
    extract::{ws::WebSocketUpgrade, ConnectInfo, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use config::Config;
use serde::Deserialize;
use serde_json::json;
use std::io::Write;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower_http::services::ServeDir;

pub struct Inner {
    pub cfg: Config,
    pub auth: auth::Auth,
    pub cpu: stats::CpuState,
}
pub type App = Arc<Inner>;

pub fn audit(app: &App, event: &str, user: &str, detail: &str) {
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let line = json!({ "ts": ts, "event": event, "user": user, "detail": detail }).to_string();
    eprintln!("{line}");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&app.cfg.audit_log) {
        let _ = writeln!(f, "{line}");
    }
}

fn config_path() -> String {
    std::env::var("VMDASH_CONFIG").unwrap_or_else(|_| "config.toml".into())
}

fn load_config() -> Result<Config, String> {
    let path = config_path();
    let s = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let cfg: Config = toml::from_str(&s).map_err(|e| format!("bad config: {e}"))?;
    if cfg.users.is_empty() {
        return Err("config has no users".into());
    }
    Ok(cfg)
}

fn adduser(name: &str, run_as: &str) -> Result<(), String> {
    let pw = rpassword::prompt_password("Password (min 12 chars): ").map_err(|e| e.to_string())?;
    if pw.len() < 12 {
        return Err("password too short".into());
    }
    if pw != rpassword::prompt_password("Repeat: ").map_err(|e| e.to_string())? {
        return Err("passwords differ".into());
    }
    let hash = auth::hash_password(&pw)?;
    let secret = totp_rs::Secret::generate_secret().to_encoded().to_string();
    let url = auth::make_totp(&secret, name)?.get_url();
    println!("\n# Add this to config.toml\n[[users]]\nname = {name:?}\nrun_as = {run_as:?}\npassword_hash = {hash:?}\ntotp_secret = {secret:?}\n");
    println!("# Add to your authenticator app (manual entry or QR of this URL):\n# {url}");
    Ok(())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("adduser") {
        let (Some(n), Some(r)) = (args.get(2), args.get(3)) else {
            eprintln!("usage: vmdash adduser <name> <os_user>");
            std::process::exit(2);
        };
        if let Err(e) = adduser(n, r) {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let cfg = load_config().unwrap_or_else(|e| {
        eprintln!("error: {e}");
        std::process::exit(1);
    });
    if !cfg.secure_cookie {
        eprintln!("WARNING: secure_cookie=false, use only for local testing");
    }
    let addr: SocketAddr = cfg.listen.parse().expect("invalid listen address");
    let web_dir = cfg.web_dir.clone();
    let app: App = Arc::new(Inner { cfg, auth: auth::Auth::new(), cpu: stats::CpuState(Default::default()) });

    let router = Router::new()
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/stats", get(stats_h))
        .route("/api/ws", get(ws_h))
        .fallback_service(ServeDir::new(web_dir))
        .layer(middleware::map_response(security_headers))
        .with_state(app.clone());

    // Drop expired sessions once a minute (the only background work).
    let gc = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let now = Instant::now();
            let (idle, abs) = (gc.cfg.idle_timeout_secs, gc.cfg.max_session_secs);
            gc.auth.sessions.lock().unwrap().retain(|_, s| {
                now.duration_since(s.last_seen).as_secs() <= idle && now.duration_since(s.created).as_secs() <= abs
            });
        }
    });

    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind failed");
    eprintln!("vmdash listening on http://{addr} (put a TLS reverse proxy in front)");
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; })
        .await
        .unwrap();
}

async fn security_headers(mut r: Response) -> Response {
    let h = r.headers_mut();
    for (k, v) in [
        ("content-security-policy", "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"),
        ("x-frame-options", "DENY"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("cache-control", "no-store"),
        ("strict-transport-security", "max-age=31536000"),
    ] {
        h.insert(k, HeaderValue::from_static(v));
    }
    r
}

fn client_ip(app: &App, addr: SocketAddr, h: &HeaderMap) -> String {
    if app.cfg.trust_proxy {
        if let Some(ip) = h.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.split(',').next_back()) {
            return ip.trim().to_string();
        }
    }
    addr.ip().to_string()
}

#[derive(Deserialize)]
struct LoginReq {
    user: String,
    password: String,
    code: String,
}

async fn login(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<LoginReq>,
) -> Response {
    if !auth::origin_ok(&app.cfg, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req.user.len() > 64 || req.password.len() > 256 || req.code.len() > 8 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let ip = client_ip(&app, addr, &headers);
    let (ik, uk) = (format!("ip:{ip}"), format!("user:{}", req.user));
    if auth::is_locked(&app.auth, &[ik.clone(), uk.clone()]) {
        audit(&app, "login_locked", &req.user, &ip);
        return (StatusCode::TOO_MANY_REQUESTS, Json(json!({"error": "too many attempts, try again later"}))).into_response();
    }

    // Run the expensive checks off the async threads; evaluate every factor every time.
    let found = app.cfg.users.iter().find(|u| u.name == req.user).cloned();
    let hash = found.as_ref().map(|u| u.password_hash.clone()).unwrap_or_else(|| app.auth.dummy_hash.clone());
    let pw = req.password.clone();
    let pw_ok = tokio::task::spawn_blocking(move || auth::verify_password(&hash, &pw)).await.unwrap_or(false);
    let step = found.as_ref().and_then(|u| auth::check_totp(&app.auth, u, req.code.trim()));

    let user = match (found, step) {
        (Some(u), Some(s)) if pw_ok && auth::consume_totp(&app.auth, &u.name, s) => Some(u),
        _ => None,
    };
    let Some(user) = user else {
        auth::record_fail(&app.auth, &ik, &uk);
        audit(&app, "login_fail", &req.user, &ip);
        tokio::time::sleep(Duration::from_millis(500)).await;
        return (StatusCode::UNAUTHORIZED, Json(json!({"error": "invalid credentials"}))).into_response();
    };

    auth::clear_fails(&app.auth, &ik, &uk);
    let token = auth::new_token();
    let now = Instant::now();
    app.auth.sessions.lock().unwrap().insert(
        token.clone(),
        auth::Session { user: user.name.clone(), run_as: user.run_as.clone(), created: now, last_seen: now },
    );
    audit(&app, "login_ok", &user.name, &ip);
    let cookie = auth::set_cookie(&app.cfg, &token, app.cfg.max_session_secs);
    ([(header::SET_COOKIE, cookie)], Json(json!({"user": user.name, "run_as": user.run_as}))).into_response()
}

async fn logout(State(app): State<App>, headers: HeaderMap) -> Response {
    if !auth::origin_ok(&app.cfg, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(t) = auth::cookie_value(&app.cfg, &headers) {
        if let Some(s) = app.auth.sessions.lock().unwrap().remove(&t) {
            audit(&app, "logout", &s.user, "");
        }
    }
    ([(header::SET_COOKIE, auth::set_cookie(&app.cfg, "", 0))], StatusCode::NO_CONTENT).into_response()
}

async fn me(State(app): State<App>, headers: HeaderMap) -> Response {
    match auth::session_from(&app.cfg, &app.auth, &headers) {
        Some((_, user, run_as)) => Json(json!({"user": user, "run_as": run_as})).into_response(),
        None => StatusCode::UNAUTHORIZED.into_response(),
    }
}

async fn stats_h(State(app): State<App>, headers: HeaderMap) -> Response {
    if auth::session_from(&app.cfg, &app.auth, &headers).is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(stats::snapshot(&app.cpu)).into_response()
}

async fn ws_h(State(app): State<App>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !auth::origin_ok(&app.cfg, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some((token, user, run_as)) = auth::session_from(&app.cfg, &app.auth, &headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    ws.max_message_size(256 * 1024)
        .on_upgrade(move |s| term::handle(s, app, token, user, run_as))
}
