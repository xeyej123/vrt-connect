#!/bin/sh
# Build an installable Debian package without debhelper or root privileges.
#
#   scripts/linux/package-debian.sh [--skip-build] [--binary PATH] [--out DIR]
#
# Cores are read from ./cores/sing-box/<version>/ and ./cores/xray/<version>/.
# Xray's geoip.dat/geosite.dat are mandatory: the generator emits geoip/geosite
# rules and Xray refuses to start without its data files.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
out=$root/dist
binary=$root/target/release/vrt
skip_build=0

while [ "$#" -gt 0 ]; do
    case "$1" in
        --skip-build) skip_build=1 ;;
        --binary)
            [ "$#" -ge 2 ] || { echo "--binary needs a path" >&2; exit 2; }
            binary=$2
            shift
            ;;
        --out)
            [ "$#" -ge 2 ] || { echo "--out needs a directory" >&2; exit 2; }
            out=$2
            shift
            ;;
        -h|--help)
            sed -n '2,10p' "$0"
            exit 0
            ;;
        *)
            echo "unknown argument: $1" >&2
            exit 2
            ;;
    esac
    shift
done

for tool in dpkg-deb md5sum install awk; do
    command -v "$tool" >/dev/null 2>&1 || { echo "missing build tool: $tool" >&2; exit 1; }
done

version=$(awk -F'"' '/^version = /{print $2; exit}' "$root/Cargo.toml")
[ -n "$version" ] || { echo "cannot read the workspace version" >&2; exit 1; }
deb_version=$(printf '%s' "$version" | sed 's/-/~/g')
arch=$(dpkg --print-architecture)

if [ "$skip_build" -eq 0 ]; then
    ( cd "$root" && cargo build --release -p vrt-cli --bin vrt )
fi
[ -x "$binary" ] || { echo "vrt binary not found at $binary" >&2; exit 1; }

# Highest sing-box/xray version directory that actually holds a binary.
latest_core() {
    name=$1
    exe=$2
    ls -1 "$root/cores/$name" 2>/dev/null | sort -V | while read -r candidate; do
        if [ -x "$root/cores/$name/$candidate/$exe" ]; then printf '%s\n' "$candidate"; fi
    done | tail -n 1
}

singbox_version=$(latest_core sing-box sing-box)
xray_version=$(latest_core xray xray)
[ -n "$singbox_version" ] || { echo "cores/sing-box/<version>/sing-box is missing" >&2; exit 1; }
[ -n "$xray_version" ] || { echo "cores/xray/<version>/xray is missing" >&2; exit 1; }
for dat in geoip.dat geosite.dat; do
    [ -f "$root/cores/xray/$xray_version/$dat" ] || {
        echo "cores/xray/$xray_version/$dat is required by Xray routing" >&2
        exit 1
    }
done

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
chmod 755 "$stage"

install -Dm755 "$binary" "$stage/usr/bin/vrt"
install -Dm755 "$root/packaging/linux/service-setup" "$stage/usr/lib/vrt-connect/service-setup"
install -Dm755 "$root/cores/sing-box/$singbox_version/sing-box" \
    "$stage/usr/lib/vrt-connect/cores/sing-box/$singbox_version/sing-box"
install -Dm755 "$root/cores/xray/$xray_version/xray" \
    "$stage/usr/lib/vrt-connect/cores/xray/$xray_version/xray"
for dat in geoip.dat geosite.dat; do
    install -Dm644 "$root/cores/xray/$xray_version/$dat" \
        "$stage/usr/lib/vrt-connect/cores/xray/$xray_version/$dat"
done
install -Dm644 "$root/packaging/linux/vrt-tunnel.service" \
    "$stage/usr/lib/systemd/system/vrt-tunnel.service"
install -Dm644 "$root/packaging/linux/vrt-tunnel.sysusers" \
    "$stage/usr/lib/sysusers.d/vrt-tunnel.conf"
install -Dm644 "$root/packaging/linux/vrt-connect.desktop" \
    "$stage/usr/share/applications/vrt-connect.desktop"
install -Dm644 "$root/packaging/linux/vrt-connect.png" \
    "$stage/usr/share/icons/hicolor/256x256/apps/vrt-connect.png"
install -Dm644 "$root/README.md" "$stage/usr/share/doc/vrt-connect/README.md"
install -Dm644 "$root/LICENSE" "$stage/usr/share/doc/vrt-connect/LICENSE"
install -Dm644 "$root/THIRD-PARTY-NOTICES.md" \
    "$stage/usr/share/doc/vrt-connect/THIRD-PARTY-NOTICES.md"
for doc in LINUX_INSTALLATION.md LINUX_SPLIT_TUNNELING.md LINUX_ARCHITECTURE.md \
    LINUX_TROUBLESHOOTING.md LINUX_TEST_REPORT.md UBUNTU_26_10_COMPATIBILITY.md; do
    install -Dm644 "$root/docs/$doc" "$stage/usr/share/doc/vrt-connect/$doc"
done
mkdir -p "$stage/usr/share/doc/vrt-connect/third-party"
for license in "$root"/licenses/third-party/*LICENSE*; do
    [ -f "$license" ] && install -Dm644 "$license" \
        "$stage/usr/share/doc/vrt-connect/third-party/$(basename "$license")"
done

install -Dm644 "$root/packaging/linux/debian/postinst" "$stage/DEBIAN/postinst"
install -Dm644 "$root/packaging/linux/debian/preinst" "$stage/DEBIAN/preinst"
install -Dm644 "$root/packaging/linux/debian/prerm" "$stage/DEBIAN/prerm"
install -Dm644 "$root/packaging/linux/debian/postrm" "$stage/DEBIAN/postrm"
chmod 755 "$stage/DEBIAN/postinst" "$stage/DEBIAN/preinst" \
    "$stage/DEBIAN/prerm" "$stage/DEBIAN/postrm"

installed_size=$(du -sk "$stage/usr" | awk '{print $1}')
cat > "$stage/DEBIAN/control" <<EOF
Package: vrt-connect
Version: $deb_version
Section: net
Priority: optional
Architecture: $arch
Maintainer: Vector Runtime Technologies <vrt@vector-runtime.tech>
Installed-Size: $installed_size
Depends: libc6 (>= 2.39), iproute2, nftables, systemd
Recommends: ca-certificates
Description: Native terminal VPN client for Linux and Windows
 VRT Connect is a native Rust VPN client with a Ratatui interface. It runs
 user-supplied sing-box and Xray profiles and subscriptions, and provides a
 systemd-managed TUN service with nftables isolation, DNS redirection and
 per-application split tunneling.
EOF

( cd "$stage" && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums )

mkdir -p "$out"
file_version=$(printf '%s' "$deb_version" | tr '~' '.')
package="$out/vrt-connect_${file_version}_${arch}.deb"
dpkg-deb --root-owner-group -Zxz --build "$stage" "$package" >/dev/null
printf '%s\n' "$package"
