#!/bin/sh
# Build an Arch Linux package (pkg.tar.zst) without makepkg or root.
#
#   scripts/linux/package-arch.sh [--skip-build] [--binary PATH] [--out DIR]
#
# The package uses the same payload as the DEB/RPM builds and the maintainer
# script from packaging/linux/vrt-connect.install. bsdtar is used for .MTREE
# when present; it is optional for installation but enables pacman checks.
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
            sed -n '2,9p' "$0"
            exit 0
            ;;
        *)
            echo "unknown argument: $1" >&2
            exit 2
            ;;
    esac
    shift
done

for tool in tar zstd; do
    command -v "$tool" >/dev/null 2>&1 || { echo "missing build tool: $tool" >&2; exit 1; }
done

version=$(awk -F'"' '/^version = /{print $2; exit}' "$root/Cargo.toml")
[ -n "$version" ] || { echo "cannot read the workspace version" >&2; exit 1; }
pkgver=$(printf '%s' "$version" | tr -d '-')
pkgrel=1

if [ "$skip_build" -eq 0 ]; then
    ( cd "$root" && cargo build --release -p vrt-cli --bin vrt )
fi
[ -x "$binary" ] || { echo "vrt binary not found at $binary" >&2; exit 1; }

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
mkdir -p "$stage/usr/bin" "$stage/usr/lib/vrt-connect/cores/sing-box/$singbox_version" \
    "$stage/usr/lib/vrt-connect/cores/xray/$xray_version" \
    "$stage/usr/lib/systemd/system" "$stage/usr/lib/sysusers.d" \
    "$stage/usr/share/applications" "$stage/usr/share/icons/hicolor/256x256/apps" \
    "$stage/usr/share/doc/vrt-connect-linux/third-party" \
    "$stage/usr/share/licenses/vrt-connect-linux/third-party"

install -m755 "$binary" "$stage/usr/bin/vrt"
install -m755 "$root/packaging/linux/service-setup" "$stage/usr/lib/vrt-connect/service-setup"
install -m755 "$root/cores/sing-box/$singbox_version/sing-box" \
    "$stage/usr/lib/vrt-connect/cores/sing-box/$singbox_version/sing-box"
install -m755 "$root/cores/xray/$xray_version/xray" \
    "$stage/usr/lib/vrt-connect/cores/xray/$xray_version/xray"
for dat in geoip.dat geosite.dat; do
    install -m644 "$root/cores/xray/$xray_version/$dat" \
        "$stage/usr/lib/vrt-connect/cores/xray/$xray_version/$dat"
done
install -m644 "$root/packaging/linux/vrt-tunnel.service" \
    "$stage/usr/lib/systemd/system/vrt-tunnel.service"
install -m644 "$root/packaging/linux/vrt-tunnel.sysusers" \
    "$stage/usr/lib/sysusers.d/vrt-tunnel.conf"
install -m644 "$root/packaging/linux/vrt-connect.desktop" \
    "$stage/usr/share/applications/vrt-connect.desktop"
install -m644 "$root/packaging/linux/vrt-connect.png" \
    "$stage/usr/share/icons/hicolor/256x256/apps/vrt-connect.png"
install -m644 "$root/README.md" "$stage/usr/share/doc/vrt-connect-linux/README.md"
install -m644 "$root/THIRD-PARTY-NOTICES.md" \
    "$stage/usr/share/doc/vrt-connect-linux/THIRD-PARTY-NOTICES.md"
install -m644 "$root/LICENSE" "$stage/usr/share/licenses/vrt-connect-linux/LICENSE"
for license in "$root"/licenses/third-party/*LICENSE*; do
    [ -f "$license" ] || continue
    install -m644 "$license" \
        "$stage/usr/share/licenses/vrt-connect-linux/third-party/$(basename "$license")"
    install -m644 "$license" \
        "$stage/usr/share/doc/vrt-connect-linux/third-party/$(basename "$license")"
done
install -m644 "$root/packaging/linux/vrt-connect.install" "$stage/.INSTALL"
find "$stage" -type d -exec chmod 755 {} +
chmod 644 "$stage/.INSTALL"

installed_size=$(du -sk "$stage/usr" | awk '{print $1}')
builddate=$(date +%s)
cat > "$stage/.PKGINFO" <<EOF
pkgname = vrt-connect-linux
pkgbase = vrt-connect-linux
pkgver = $pkgver-$pkgrel
pkgdesc = VRT Connect Linux Edition: terminal VPN client with sing-box and Xray
url = https://github.com/xeyej123/vrt-connect
builddate = $builddate
packager = Vector Runtime Technologies <vrt@vector-runtime.tech>
size = $((installed_size * 1024))
arch = x86_64
license = GPL-3.0-or-later
license = MPL-2.0
depend = glibc
depend = gcc-libs
depend = iproute2
depend = nftables
depend = systemd
provides = vrt-connect
EOF

if command -v bsdtar >/dev/null 2>&1; then
    ( cd "$stage" && bsdtar -czf .MTREE --uid 0 --gid 0 --format=mtree \
        --options='!all,use-set,type,uid,gid,mode,time,size,md5,sha256,link' \
        .PKGINFO .INSTALL usr )
    chmod 644 "$stage/.MTREE"
fi

mkdir -p "$out"
package="$out/vrt-connect-linux-$pkgver-$pkgrel-x86_64.pkg.tar.zst"
mtree=
if [ -f "$stage/.MTREE" ]; then mtree=.MTREE; fi
( cd "$stage" && tar --owner=0 --group=0 -cf - .PKGINFO .INSTALL $mtree usr ) \
    | zstd -19 -T0 -q -o "$package" -f
printf '%s\n' "$package"
