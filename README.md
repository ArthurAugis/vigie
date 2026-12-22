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

Everything else is set in the panel: Discord webhook, alert thresholds, history length, users, websites. The `[alerts]` table and `retention_days` in `hub.toml` only provide the starting values; they are no longer read once these settings have been saved in the panel.

## Add a server

```sh
curl -fsSL https://github.com/ArthurAugis/vigie/releases/latest/download/install.sh | sudo sh -s -- agent --hub https://vigie.example.com
```

The panel shows this command with the key already filled in, under **Servers**, **Add a server**. Without it, the script asks for the `agent_token` value from the hub's `/etc/vigie/hub.toml`. Docker, PM2 and Pterodactyl are detected automatically.

On a Wings node, the agent reads the panel address and token from `/etc/pterodactyl/config.yml` to ask the panel for the server names. The token is sent to that panel only, never to the hub. Containers the panel does not know, left behind by deleted servers, are hidden; a new server appears within 5 minutes. To turn Pterodactyl detection off, set `pterodactyl = false` under `[autodiscover]` in `agent.toml`.

## Add a website

In the panel, open **Services** and type its address. The agent of the chosen server checks it every 30 seconds; any response other than a 4xx or 5xx error counts as working. `tcp://host:port` only checks that the port answers.

For an exact status code or another interval, declare the website in `/etc/vigie/agent.toml` instead:

```toml
[[http_checks]]
name = "Main site"
url = "https://example.com"
expected_status = 200
interval_sec = 30
```

The agent runs as root, which it needs to read Docker and every user's PM2. The hub uses an unprivileged `vigie` account.

## Users

The account chosen during installation is the first one. Its name and password, and those of other users, are then managed under **Settings**; `admin_user` and `admin_password_hash` in `hub.toml` are no longer read once the database exists. All users have the same rights.

Each user has their own **My status** page, seen by nobody else, and chooses the services shown on it. Both this page and the public one, under **Settings**, can be split into categories, reordered, and set to show from 1 day to 1 year. Clicking a slice of the history opens its days, hours and minutes, with the exact time of each outage. A website can also be marked **Only visible to me**: the other users do not see it in the panel, it never appears on the public page, and it sends no Discord alert since the channel is shared. It is deleted along with the account. Anyone with root access to the hub can still read it in the database and the logs.

## Day to day

| Need | Command |
|---|---|
| Update | `... \| sudo sh -s -- update` |
| Remove, keeping the data | `... \| sudo sh -s -- uninstall` |
| Erase everything | `... \| sudo sh -s -- uninstall --purge` |
| Apply a configuration change | `systemctl restart vigie-hub` or `rc-service vigie-hub restart` |
| Read the logs | `journalctl -u vigie-hub` or `grep vigie /var/log/messages` |
| Lost 2FA phone | `sudo vigie disable-2fa <username>` |
| Lost password | `sudo vigie set-password <username>`, then restart the hub |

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
