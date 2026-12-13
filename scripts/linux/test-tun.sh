#!/bin/sh
# TUN/DNS/rollback test in a private network namespace.
# Usage: test-tun.sh /path/to/vrt /path/to/sing-box
set -eu
if [ "$#" -ne 2 ]; then
    echo "Usage: $0 /path/to/vrt /path/to/sing-box" >&2
    exit 2
fi
test_script=$(dirname "$(realpath "$0")")/test-tun.py
peer_script=$(dirname "$(realpath "$0")")/peer.py
# The namespace may not be able to traverse a private home directory. Stage the
# scripts and cores in /tmp (world-traversable) before entering it.
stage=$(mktemp -d "${TMPDIR:-/tmp}/vrt-tun-test.XXXXXX")
trap 'rm -rf "$stage"' EXIT
chmod 755 "$stage"
install -m644 "$test_script" "$stage/test-tun.py"
install -m644 "$peer_script" "$stage/peer.py"
install -m755 "$1" "$stage/vrt"
install -m755 "$2" "$stage/sing-box"
export peer_script="$stage/peer.py"
unshare -Urnm sh -eu -c '
    mount -t tmpfs tmpfs /run
    mkdir /run/vrt-tunnel
    ip link set lo up
    ip link add dummy0 type dummy
    ip link set dummy0 up
    ip -4 addr add 192.0.2.2/24 dev dummy0
    ip -6 addr add 2001:db8:2::2/64 dev dummy0 nodad
    ip -4 route add default dev dummy0
    ip -6 route add default dev dummy0
    ip link add vrt-fixture type veth peer name vrt-peer
    unshare -n sh -eu -c "
        tries=0
        until ip link show vrt-peer >/dev/null 2>&1; do
            tries=\$((tries + 1))
            test "\$tries" -lt 100
            sleep .05
        done
        ip addr add 192.0.2.21/30 dev vrt-peer
        ip addr add 10.20.30.21/24 dev vrt-peer
        ip link set vrt-peer up
        exec python3 "$peer_script" 18500
    " >/dev/null 2>&1 &
    peer=$!
    trap "kill $peer 2>/dev/null || true; wait $peer 2>/dev/null || true" EXIT
    tries=0
    until [ "$(readlink "/proc/$peer/ns/net")" != "$(readlink /proc/self/ns/net)" ]; do
        tries=$((tries + 1))
        test "$tries" -lt 100
        sleep .05
    done
    ip link set vrt-peer netns "$peer"
    ip addr add 192.0.2.22/30 dev vrt-fixture
    ip addr add 10.20.30.22/24 dev vrt-fixture
    ip link set vrt-fixture up
    python3 "$@"
' vrt-tun-test "$stage/test-tun.py" "$stage/vrt" "$stage/sing-box"
