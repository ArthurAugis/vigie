# Vigie

Self-hosted monitoring for servers, Docker containers, Pterodactyl game servers, PM2 applications and websites. A single static Linux binary plays both roles: the **hub** (history, Discord alerts, dashboard, public status page) and the **agent**, installed on each machine, which opens no port.

## Install the hub

```sh
curl -fsSL https://github.com/ArthurAugis/vigie/releases/latest/download/install.sh | sudo sh -s -- hub
```

The hub listens on `127.0.0.1:8080` (to change it: `--listen 127.0.0.1:8090`). It needs an HTTPS proxy, for example with Caddy:

```
vigie.example.com {
    reverse_proxy 127.0.0.1:8080
}
```

The public page is at `/`, the administration panel at `/admin`. With nginx, also forward the `Upgrade` and `Connection` headers: agents use WebSockets.

To receive alerts, add your webhook to `/etc/vigie/hub.toml`, then restart the hub:

```toml
[alerts]
discord_webhook = "https://discord.com/api/webhooks/..."
```

## Add a server

```sh
curl -fsSL https://github.com/ArthurAugis/vigie/releases/latest/download/install.sh | sudo sh -s -- agent --hub https://vigie.example.com
```

The script asks for the `agent_token` value from the hub's `/etc/vigie/hub.toml`. Docker, PM2 and Pterodactyl are detected automatically; websites are declared in `/etc/vigie/agent.toml`.

The agent runs as root, which it needs to read Docker and every user's PM2. The hub uses an unprivileged `vigie` account.

## Day to day

| Need | Command |
|---|---|
| Update | `... \| sudo sh -s -- update` |
| Remove, keeping the data | `... \| sudo sh -s -- uninstall` |
| Erase everything | `... \| sudo sh -s -- uninstall --purge` |
| Apply a configuration change | `systemctl restart vigie-hub` or `rc-service vigie-hub restart` |
| Read the logs | `journalctl -u vigie-hub` or `grep vigie /var/log/messages` |
| Lost 2FA phone | `sudo vigie disable-2fa` |

An update that does not start restores the previous version. To install without a terminal, set `VIGIE_ADMIN_PASSWORD` (hub) or `VIGIE_TOKEN` (agent).

## Development

```sh
cd web && npm ci && npm run build && cd ..
cargo test --workspace
sh scripts/test-install.sh dist   # requires Docker; dist/ contains vigie-<target>
```

## Publish a release

Update `version` in `Cargo.toml`, then push the matching tag:

```sh
git tag v0.1.0 && git push origin v0.1.0
```

GitHub Actions builds and tests x86_64 and ARM64, tries the installation on Debian, Red Hat and Alpine, then publishes the binaries, their checksums and `install.sh`.
