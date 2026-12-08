# Setup guide: Ubuntu VM (Oracle Cloud example)

A step-by-step walkthrough for a fresh Ubuntu VM, including a free domain and the cloud firewall. It expands the short [Install](../README.md#install) section.

## 1. Build

`build.sh` installs the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` itself. It needs Rust and a C toolchain first.

```bash
sudo apt update && sudo apt install -y curl build-essential pkg-config libssl-dev git
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
git clone https://github.com/vinay-ghate/vmdash && cd vmdash
./build.sh
```

`cargo: command not found` means Rust is missing or `~/.cargo/env` has not been sourced in this shell. If you build as one user and run `sudo`, rustup must be installed for the user that runs `build.sh`.

The `target_features custom section is missing ... strip = true` warning from wasm-bindgen is harmless. The build still produces `web/pkg/`.

## 2. Install files

```bash
sudo mkdir -p /opt/vmdash /etc/vmdash /var/log/vmdash
sudo cp target/release/vmdash /opt/vmdash/
sudo cp -r web /opt/vmdash/
sudo chmod 700 /etc/vmdash
```

## 3. Create users and config

```bash
sudo /opt/vmdash/vmdash adduser admin ubuntu
```

The command prompts for a password and prints two things:

- A TOML block (`[[users]]` with name, `run_as`, password hash, TOTP secret). Paste it into `/etc/vmdash/config.toml`.
- An `otpauth://` URL. It does not go in the config. Add it to your authenticator app (as a QR code or by entering the secret).

Start from the example config:

```bash
sudo cp deploy/config.example.toml /etc/vmdash/config.toml
sudo nano /etc/vmdash/config.toml
sudo chmod 600 /etc/vmdash/config.toml
```

Set `allowed_origins` to exactly `https://<your-domain>` (see step 4). A mismatch makes login fail the origin check. Keep `trust_proxy = true` when Caddy runs on the same host.

`run_as` is the OS user whose shell you get. Prefer a normal user such as `ubuntu` and use `sudo -i` inside the terminal when needed. `run_as = "root"` on a public site is equivalent to exposing root SSH.

## 4. Get a domain (free option)

The `__Host-` `Secure` cookie requires HTTPS, so you need a hostname that Caddy can get a certificate for.

1. Create a free subdomain at <https://www.duckdns.org>, for example `myvm.duckdns.org`.
2. Set its IP to the VM's **public IP as shown on the cloud console's instance page**, which is the address you SSH to.
   Do not use the output of `curl ifconfig.me` on the VM. That is the outbound address and can differ (for example behind NAT).
3. Verify: `nslookup myvm.duckdns.org` returns that IP.

Treat the DuckDNS token as a secret. It is not needed for this setup.

### No domain at all

Skip Caddy. Set `allowed_origins = ["http://localhost:8080"]` and `trust_proxy = false`, then tunnel from your computer:

```bash
ssh -L 8080:127.0.0.1:8080 user@<vm-ip>
```

Open `http://localhost:8080`. Browsers treat localhost as a secure context for `Secure` cookies. If login succeeds but you are returned to the login page, use a real HTTPS hostname instead.

## 5. Open the firewall

Caddy needs ports 80 and 443 reachable from the internet (80 for the certificate challenge). On Oracle Cloud there are two layers, and both must allow them.

**Cloud network.** In the console open the instance, then its subnet, then its Security List (and the instance's Network Security Group, if any). Add two ingress rules:

| Setting | Value |
|---|---|
| Stateless | unchecked |
| Source CIDR | `0.0.0.0/0` |
| IP protocol | TCP |
| Source port range | empty |
| Destination port range | `80`, then a second rule with `443` |

Common mistakes: putting the port in *Source* port range, using a source CIDR such as `10.0.0.0/24` (internal only), and editing a security list that is not attached to the instance's subnet.

**VM firewall.** Oracle's Ubuntu images ship an iptables `REJECT` rule, so insert the rules above it:

```bash
sudo iptables -I INPUT 1 -p tcp --dport 80 -j ACCEPT
sudo iptables -I INPUT 1 -p tcp --dport 443 -j ACCEPT
sudo apt install -y iptables-persistent
sudo netfilter-persistent save
```

Test from another machine (PowerShell: `Test-NetConnection <ip> -Port 80`, Linux/macOS: `nc -vz <ip> 80`). Ping is blocked by default and does not matter.

## 6. Caddy and the service

Install Caddy from the official apt repository. The snap package does not use `/etc/caddy/Caddyfile` and does not provide the `caddy` systemd service the steps below assume.

```bash
sudo apt install -y debian-keyring debian-archive-keyring apt-transport-https curl
curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/gpg.key' | sudo gpg --dearmor -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt' | sudo tee /etc/apt/sources.list.d/caddy-stable.list
sudo apt update && sudo apt install -y caddy
```

Write `/etc/caddy/Caddyfile` with your domain (see `deploy/Caddyfile`):

```
myvm.duckdns.org {
	reverse_proxy 127.0.0.1:8080
}
```

Start both services and enable them at boot:

```bash
sudo cp deploy/vmdash.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now vmdash
sudo systemctl enable caddy
sudo systemctl restart caddy
journalctl -u caddy --no-pager | grep -E "certificate obtained|error" | cut -c1-250 | tail
```

`certificate obtained successfully` means HTTPS is ready. Open `https://myvm.duckdns.org`.

Optional: restrict access to your own IP in the Caddyfile (uncomment the `@blocked` lines in `deploy/Caddyfile`). Do this if any user has `run_as = "root"`.

## Troubleshooting

| Symptom | Likely cause and fix |
|---|---|
| `cargo: command not found` | Install rustup and run `source "$HOME/.cargo/env"`. |
| `/etc/caddy/Caddyfile: No such file` | Caddy was installed with snap. Remove it and use the apt package (step 6). |
| Caddy log: `Timeout during connect` | Ports 80/443 are blocked. Check both firewall layers (step 5) and that DNS points to the right IP. |
| Caddy log: `rateLimited` | Too many failed attempts. Wait about an hour. |
| Browser `ERR_SSL_PROTOCOL_ERROR` | The certificate is not issued yet. Check the Caddy log, then reload. |
| `502 Bad Gateway` | vmdash is not running. `systemctl status vmdash`, `journalctl -u vmdash -e`. |
| Login rejected or redirected back | `allowed_origins` does not match the exact URL, `trust_proxy` is wrong, or the TOTP code was already used (codes work once, wait for the next). |
| No users configured | Run `vmdash adduser` and paste the printed block into `config.toml`, then `systemctl restart vmdash`. |
| Service not running after reboot | `systemctl enable vmdash caddy`. |
