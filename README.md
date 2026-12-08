# vmdash

Browser terminal + light observability for your own VM. Rust gateway (axum, PTY), xterm.js UI, frame codec in Rust compiled to WebAssembly.

```
Browser (xterm.js + WASM codec) --WSS--> Caddy (TLS) --> vmdash (127.0.0.1:8080) --> PTY (bash / su -l user)
```

## Install
1. `./build.sh` (needs Rust, `wasm32-unknown-unknown` target, wasm-bindgen-cli). The page falls back to an identical JS codec if `web/pkg/` is missing.
2. Copy `target/release/vmdash` and `web/` to `/opt/vmdash/`.
3. `sudo mkdir -p /etc/vmdash /var/log/vmdash && sudo chmod 700 /etc/vmdash`
4. Create users (prompts for password, prints a config block and an `otpauth://` URL for your authenticator app):
   `sudo /opt/vmdash/vmdash adduser admin root` and `sudo /opt/vmdash/vmdash adduser dev <normal_os_user>`
5. Put the blocks in `/etc/vmdash/config.toml` (see `deploy/config.example.toml`), `chmod 600` it.
6. Install `deploy/vmdash.service` and `deploy/Caddyfile`, then `systemctl enable --now vmdash`.

A longer walkthrough (domain, firewall, Caddy, troubleshooting) is in [docs/SETUP-UBUNTU.md](docs/SETUP-UBUNTU.md).

## Security model
- Login needs password (argon2id) and a TOTP code; each code works once. Unknown users cost the same time as wrong passwords.
- Lockout: 5 failures per IP or 10 per user = 5 minutes. Sessions: random 256-bit token in an `HttpOnly; Secure; SameSite=Strict; __Host-` cookie, 30 min idle / 12 h max. Logout or expiry also closes open terminals.
- Origin check on login and WebSocket (blocks cross-site hijacking). CSP, no inline scripts, no CDN.
- Audit log (JSON lines): logins, failures, terminal open/close. Keystrokes are not recorded.
- `run_as = "root"` gives a root shell to whoever passes login, so this is the same as exposing root SSH. Keep it behind a VPN (Tailscale/WireGuard) or an IP allowlist, and keep `listen` on 127.0.0.1.

## Observability cost
Nothing runs in the background except a once-a-minute session cleanup. Metrics are read from `/proc` only when the Overview tab is open and the browser tab is visible (every 5 s).

## Limits
Terminals end when the browser disconnects (run `tmux` inside for persistence). Max 8 terminals per connection.
