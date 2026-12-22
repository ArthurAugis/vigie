#!/bin/sh
# Tries install.sh on real systemd and OpenRC systems, in disposable containers.
# Usage: scripts/test-install.sh DIRECTORY (containing vigie-<target>), requires Docker.
set -eu

dist=$(cd "$1" && pwd)
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
net=vigie-test-$$

cleanup() {
    docker rm -f "$net-web" "$net-debian" "$net-redhat" "$net-alpine" >/dev/null 2>&1 || true
    docker network rm "$net" >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

# Scenario run in each container.
cat >"$work/scenario.sh" <<'EOF'
set -eu
export VIGIE_BASE_URL=http://web/good
fail() { echo "FAILED: $*"; exit 1; }
run() { sh /install.sh "$@"; }
get() { if command -v curl >/dev/null; then curl -fsS "$1"; else wget -qO- "$1"; fi; }
alive() { pgrep -f "^/usr/local/bin/vigie $1" >/dev/null 2>&1 || systemctl is-active -q "vigie-$1"; }
status() { get http://127.0.0.1:8099/api/public/status; }

run agent --hub https://hub.example.com </dev/null 2>/dev/null && fail "agent without a token accepted"
VIGIE_BASE_URL=http://web/bad run hub 2>/dev/null && fail "wrong checksum accepted"
[ ! -e /etc/vigie/hub.toml ] || fail "configuration written despite the failure"

VIGIE_ADMIN_PASSWORD=installation-test run hub --listen 127.0.0.1:8099
status | grep -q '"status"' || fail "the hub does not respond"
[ "$(stat -c '%a %U %G' /etc/vigie/hub.toml)" = "640 root vigie" ] || fail "permissions of hub.toml"
[ "$(stat -c '%a %U' /var/lib/vigie)" = "700 vigie" ] || fail "permissions of /var/lib/vigie"
[ "$(stat -c '%a %U' /var/lib/vigie/vigie.db)" = "600 vigie" ] || fail "permissions of the database"

token=$(sed -n 's/^agent_token = "\(.*\)"/\1/p' /etc/vigie/hub.toml)
[ "${#token}" = 64 ] || fail "token"
VIGIE_TOKEN=$token run agent --hub http://127.0.0.1:8099 --name trial
[ "$(stat -c '%a %U' /etc/vigie/agent.toml)" = "600 root" ] || fail "permissions of agent.toml"
sleep 2
grep -aq trial /var/lib/vigie/vigie.db /var/lib/vigie/vigie.db-wal || fail "agent missing from the hub"

before=$(cksum /etc/vigie/*.toml)
run update
[ "$before" = "$(cksum /etc/vigie/*.toml)" ] || fail "configuration modified by the update"
status >/dev/null || fail "hub stopped after the update"

VIGIE_BASE_URL=http://web/broken run update && fail "broken version accepted"
sleep 7
/usr/local/bin/vigie --version | grep -q '^vigie [0-9]' || fail "previous version not restored"
status >/dev/null || fail "hub stopped after the rollback"
alive agent || fail "agent stopped after the rollback"

run uninstall
[ ! -e /usr/local/bin/vigie ] && [ -f /etc/vigie/hub.toml ] || fail "uninstall"
status 2>/dev/null && fail "hub still running"
run uninstall --purge
[ ! -e /etc/vigie ] && [ ! -e /var/lib/vigie ] || fail "purge"
id vigie 2>/dev/null && fail "user left behind"
echo "PASSED"
EOF

# good: working version; bad: altered binary; broken: runs --version but not the service.
mkdir "$work/good" "$work/bad" "$work/broken"
cp "$dist"/vigie-* "$work/good/"
(cd "$work/good" && sha256sum vigie-* >SHA256SUMS)
cp "$work/good/SHA256SUMS" "$work/bad/"
for file in "$work"/good/vigie-*; do
    name=${file##*/}
    echo altered >"$work/bad/$name"
    # shellcheck disable=SC2016
    printf '#!/bin/sh\n[ "$1" = --version ] && echo "vigie broken" && exit 0\nexit 1\n' >"$work/broken/$name"
done
(cd "$work/broken" && sha256sum vigie-* >SHA256SUMS)

docker network create "$net" >/dev/null
docker create --name "$net-web" --network "$net" --network-alias web busybox httpd -f -p 80 -h /www >/dev/null
docker cp -q "$work/." "$net-web:/www"
docker start "$net-web" >/dev/null

run_on() {
    box=$net-$1
    docker build -q -t "vigie-test-$1" - >/dev/null
    docker run -d --name "$box" --network "$net" --privileged --cgroupns=private \
        --tmpfs /run "vigie-test-$1" >/dev/null
    docker cp -q "$root/scripts/install.sh" "$box:/install.sh"
    docker cp -q "$work/scenario.sh" "$box:/scenario.sh"
    # Let init finish booting.
    sleep 6
    docker exec "$box" sh /scenario.sh
}

run_on debian >"$work/debian.log" 2>&1 <<'EOF' &
FROM debian:12-slim
RUN apt-get update -qq && apt-get install -y -qq systemd curl >/dev/null
CMD ["/lib/systemd/systemd"]
EOF
run_on redhat >"$work/redhat.log" 2>&1 <<'EOF' &
FROM redhat/ubi9-init
EOF
run_on alpine >"$work/alpine.log" 2>&1 <<'EOF' &
FROM alpine:3.22
RUN apk add -q openrc busybox-openrc && sed -i '/getty/d' /etc/inittab \
    && printf 'auto lo\niface lo inet loopback\n' >/etc/network/interfaces \
    && rc-update -q add syslog boot && rc-update -q add networking boot
CMD ["/sbin/init"]
EOF
wait

failed=0
for system in debian redhat alpine; do
    echo "== $system"
    cat "$work/$system.log"
    [ "$(tail -n 1 "$work/$system.log")" = PASSED ] || failed=1
done
exit $failed
