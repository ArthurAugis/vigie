#!/bin/sh
# Installs, updates or removes Vigie. Works with systemd and OpenRC, no dependencies.
set -eu

# Replaced by the release pipeline.
REPO="@REPO@"

BIN=/usr/local/bin/vigie
CONF=/etc/vigie
DATA=/var/lib/vigie

usage() {
    cat <<'EOF'
Usage:
  install.sh hub       [--admin NAME] [--listen ADDRESS:PORT]
  install.sh agent     --hub URL [--name NAME]
  install.sh update
  install.sh uninstall [--purge]

Common option: --version vX.Y.Z (defaults to the latest release)

Without a terminal, secrets are read from the environment:
  VIGIE_ADMIN_PASSWORD  password of the hub administrator
  VIGIE_TOKEN           agent_token of the hub, for an agent

An existing configuration is never modified.
EOF
}

say() { printf '%s\n' "$*"; }
die() {
    printf 'Error: %s\n' "$*" >&2
    exit 1
}
has() { command -v "$1" >/dev/null 2>&1; }
has_tty() { (: </dev/tty) 2>/dev/null; }

# These values are written between quotes in a TOML file.
check_value() {
    case $2 in
    '') die "$1 is empty" ;;
    *[!A-Za-z0-9._:/@%+=~-]*) die "$1 contains a forbidden character" ;;
    esac
}

detect_init() {
    if [ -d /run/systemd/system ]; then
        INIT=systemd
    elif has rc-service; then
        INIT=openrc
    else
        die "neither systemd nor OpenRC on this machine"
    fi
}

fetch() {
    if has curl; then
        case $1 in
        https://*) curl -fsSL --proto '=https' --retry 3 -o "$2" "$1" ;;
        *) curl -fsSL -o "$2" "$1" ;;
        esac
    elif has wget; then
        wget -q -O "$2" "$1"
    else
        die "curl or wget is required"
    fi || die "download failed: $1"
}

install_binary() {
    case $(uname -m) in
    x86_64 | amd64) target=x86_64-unknown-linux-musl ;;
    aarch64 | arm64) target=aarch64-unknown-linux-musl ;;
    *) die "unsupported architecture: $(uname -m)" ;;
    esac

    if [ -n "${VIGIE_BASE_URL:-}" ]; then
        base=$VIGIE_BASE_URL
    elif [ "${REPO#@}" != "$REPO" ]; then
        die "unreleased script: set VIGIE_BASE_URL"
    elif [ -n "$VERSION" ]; then
        base=https://github.com/$REPO/releases/download/$VERSION
    else
        base=https://github.com/$REPO/releases/latest/download
    fi

    say "Downloading vigie-$target"
    fetch "$base/SHA256SUMS" "$TMP/SHA256SUMS"
    fetch "$base/vigie-$target" "$TMP/vigie-$target"
    grep " [ *]\{0,1\}vigie-$target\$" "$TMP/SHA256SUMS" >"$TMP/sum" ||
        die "missing checksum for vigie-$target"
    (cd "$TMP" && sha256sum -c sum >/dev/null 2>&1) || die "checksum mismatch"

    # Copied alongside then renamed: the binary in use is never half written.
    mkdir -p "${BIN%/*}"
    cp "$TMP/vigie-$target" "$BIN.new"
    chmod 755 "$BIN.new"
    "$BIN.new" --version >/dev/null || {
        rm -f "$BIN.new"
        die "the binary does not run on this machine"
    }
    if [ -f "$BIN" ]; then cp -p "$BIN" "$BIN.old"; fi
    mv -f "$BIN.new" "$BIN"
    say "$("$BIN" --version) installed in $BIN"
}

create_user() {
    if id vigie >/dev/null 2>&1; then return; fi
    if has useradd; then
        useradd --system --user-group --no-create-home --home-dir "$DATA" --shell /sbin/nologin vigie
    else
        addgroup -S vigie
        adduser -S -D -H -h "$DATA" -s /sbin/nologin -G vigie vigie
    fi
}

configure_hub() {
    create_user
    if [ -f "$CONF/hub.toml" ]; then
        say "Configuration kept: $CONF/hub.toml"
        return
    fi
    check_value --admin "$ADMIN"
    check_value --listen "$LISTEN"
    if [ -n "${VIGIE_ADMIN_PASSWORD:-}" ]; then
        hash=$(printf '%s\n' "$VIGIE_ADMIN_PASSWORD" | "$BIN" hash-password)
    elif has_tty; then
        say "Choose the password of administrator '$ADMIN'."
        hash=$("$BIN" hash-password </dev/tty)
    else
        die "no terminal: set VIGIE_ADMIN_PASSWORD"
    fi
    token=$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')
    cat >"$TMP/hub.toml" <<EOF
[hub]
# The HTTPS proxy in front of the hub forwards requests to this address.
listen = "$LISTEN"
# To be copied to every monitored server.
agent_token = "$token"
# First account only: users are then managed in the panel, under Settings.
admin_user = "$ADMIN"
admin_password_hash = "$hash"

# Discord alerts, thresholds, history, users and websites are set in the panel.
EOF
    chown root:vigie "$TMP/hub.toml"
    chmod 640 "$TMP/hub.toml"
    mv "$TMP/hub.toml" "$CONF/hub.toml"
}

configure_agent() {
    if [ -f "$CONF/agent.toml" ]; then
        say "Configuration kept: $CONF/agent.toml"
        return
    fi
    [ -n "$HUB" ] || die "specify the hub address: --hub https://vigie.example.com"
    case $HUB in
    https://*) HUB=wss://${HUB#https://} ;;
    http://*) HUB=ws://${HUB#http://} ;;
    wss://* | ws://*) ;;
    *) HUB=wss://$HUB ;;
    esac
    HUB=${HUB%/}
    case $HUB in */ws/agent) ;; *) HUB=$HUB/ws/agent ;; esac
    if [ -z "$NAME" ]; then
        NAME=$(uname -n | tr -c 'A-Za-z0-9._\n-' '-' | cut -c1-64)
    fi
    token=${VIGIE_TOKEN:-}
    if [ -z "$token" ]; then
        has_tty || die "no terminal: set VIGIE_TOKEN"
        printf 'agent_token of the hub (from its %s/hub.toml): ' "$CONF" >/dev/tty
        read -r token </dev/tty
    fi
    check_value --hub "$HUB"
    check_value --name "$NAME"
    check_value "the token" "$token"
    cat >"$TMP/agent.toml" <<EOF
[agent]
server_name = "$NAME"
hub_url = "$HUB"
token = "$token"

# Docker, PM2 and Pterodactyl are detected automatically, websites are added in the panel.
# To expect an exact status code or change the interval, declare a website here:
# [[http_checks]]
# name = "Main site"
# url = "https://example.com"
# expected_status = 200
# interval_sec = 30
EOF
    chmod 600 "$TMP/agent.toml"
    mv "$TMP/agent.toml" "$CONF/agent.toml"
}

write_systemd_unit() {
    if [ "$1" = hub ]; then
        options="User=vigie
Group=vigie
StateDirectory=vigie
StateDirectoryMode=0700
UMask=0077
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
CapabilityBoundingSet=
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6
RestrictNamespaces=yes
MemoryDenyWriteExecute=yes
SystemCallArchitectures=native"
    else
        # Root: reads Docker and every user's PM2. No file system isolation, which
        # would distort the list of disks.
        # KillMode: never take down a PM2 daemon started from the agent.
        options="KillMode=process"
    fi
    cat >"/etc/systemd/system/vigie-$1.service" <<EOF
[Unit]
Description=Vigie ($1)
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=$BIN $1
Restart=always
RestartSec=5
NoNewPrivileges=yes
LockPersonality=yes
RestrictRealtime=yes
RestrictSUIDSGID=yes
$options

[Install]
WantedBy=multi-user.target
EOF
}

write_openrc_script() {
    if [ "$1" = hub ]; then
        options="command_user=\"vigie:vigie\"
umask=0077

start_pre() {
    checkpath -d -m 0700 -o vigie:vigie $DATA
}"
    else
        options=""
    fi
    cat >"/etc/init.d/vigie-$1" <<EOF
#!/sbin/openrc-run
name="vigie-$1"
description="Vigie ($1)"
supervisor="supervise-daemon"
command="$BIN"
command_args="$1"
respawn_delay=5
respawn_max=0
output_logger="logger -t vigie-$1"
error_logger="logger -t vigie-$1"
$options

depend() {
    need net
    after firewall docker
}
EOF
    chmod 755 "/etc/init.d/vigie-$1"
}

restart_service() {
    if [ "$INIT" = systemd ]; then
        systemctl enable "vigie-$1" >/dev/null 2>&1
        systemctl restart "vigie-$1"
    else
        rc-update -q add "vigie-$1" default >/dev/null
        rc-service -q "vigie-$1" restart
    fi
}

is_running() {
    if [ "$INIT" = systemd ]; then
        systemctl is-active -q "vigie-$1"
    else
        # supervise-daemon reports itself started even when the program keeps failing.
        pgrep -f "^$BIN $1" >/dev/null
    fi
}

show_logs() {
    if [ "$INIT" = systemd ]; then
        journalctl -u "vigie-$1" -n 10 --no-pager -o cat >&2 || true
    else
        grep "vigie-$1" /var/log/messages 2>/dev/null | tail -n 10 >&2 || true
    fi
}

# A configuration error or a busy port stops the program right away.
start() {
    restart_service "$1" || return 1
    for _ in 1 2 3 4; do
        sleep 1
        is_running "$1" || return 1
    done
}

start_services() {
    for role in $1; do
        if start "$role"; then
            say "Service vigie-$role started"
            continue
        fi
        show_logs "$role"
        if [ -f "$BIN.old" ]; then
            mv -f "$BIN.old" "$BIN"
            for previous in $1; do restart_service "$previous" || true; done
            die "vigie-$role does not start: previous version restored"
        fi
        die "vigie-$role does not start. Fix $CONF/$role.toml then run this command again"
    done
    rm -f "$BIN.old"
}

install_role() {
    install_binary
    mkdir -p "$CONF"
    chmod 755 "$CONF"
    if [ "$1" = hub ]; then configure_hub; else configure_agent; fi
    update_services
}

# Both roles share the binary: a new version restarts both of them.
update_services() {
    roles=""
    for role in hub agent; do
        if [ -f "$CONF/$role.toml" ]; then roles="$roles $role"; fi
    done
    [ -n "$roles" ] || die "no configuration in $CONF"
    for role in $roles; do
        if [ "$INIT" = systemd ]; then write_systemd_unit "$role"; else write_openrc_script "$role"; fi
    done
    if [ "$INIT" = systemd ]; then systemctl daemon-reload; fi
    start_services "$roles"
}

uninstall() {
    for role in hub agent; do
        if [ "$INIT" = systemd ]; then
            systemctl disable --now "vigie-$role" >/dev/null 2>&1 || true
            rm -f "/etc/systemd/system/vigie-$role.service"
        elif [ -f "/etc/init.d/vigie-$role" ]; then
            rc-service -q "vigie-$role" stop || true
            rc-update -q del "vigie-$role" default >/dev/null 2>&1 || true
            rm -f "/etc/init.d/vigie-$role"
        fi
    done
    if [ "$INIT" = systemd ]; then systemctl daemon-reload; fi
    rm -f "$BIN" "$BIN.old" "$BIN.new"
    if [ -z "$PURGE" ]; then
        say "Vigie removed. $CONF and $DATA are kept (--purge erases them)."
        return
    fi
    rm -rf "$CONF" "$DATA"
    if id vigie >/dev/null 2>&1; then
        if has userdel; then userdel vigie; else deluser vigie >/dev/null; fi
    fi
    say "Vigie removed, configuration and history erased."
}

main() {
    COMMAND=${1:-}
    case $COMMAND in
    hub | agent | update | uninstall) shift ;;
    -h | --help) usage && exit 0 ;;
    *) usage >&2 && exit 1 ;;
    esac

    ADMIN=admin LISTEN=127.0.0.1:8080 HUB="" NAME="" VERSION="" PURGE=""
    while [ $# -gt 0 ]; do
        case $1 in
        --purge)
            PURGE=1
            shift
            continue
            ;;
        --admin | --listen | --hub | --name | --version) [ $# -ge 2 ] || die "$1 expects a value" ;;
        *) die "unknown option: $1" ;;
        esac
        case $1 in
        --admin) ADMIN=$2 ;;
        --listen) LISTEN=$2 ;;
        --hub) HUB=$2 ;;
        --name) NAME=$2 ;;
        --version) VERSION=$2 ;;
        esac
        shift 2
    done
    if [ -n "$VERSION" ]; then check_value --version "$VERSION"; fi

    [ "$(uname -s)" = Linux ] || die "Linux only"
    [ "$(id -u)" = 0 ] || die "run as root (sudo)"
    detect_init
    umask 022
    TMP=$(mktemp -d)
    trap 'rm -rf "$TMP"' EXIT
    trap 'exit 1' HUP INT TERM

    case $COMMAND in
    hub)
        install_role hub
        say ""
        say "The hub listens locally. Put an HTTPS proxy in front of it, then open /admin."
        say "Everything else is set there, including how to add servers."
        ;;
    agent) install_role agent ;;
    update)
        install_binary
        update_services
        ;;
    uninstall) uninstall ;;
    esac
}

# Called on the last line: an interrupted download runs nothing.
main "$@"
