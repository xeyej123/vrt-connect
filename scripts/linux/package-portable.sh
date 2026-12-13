#!/bin/sh
# Build the portable Linux archive and a standalone client binary.
#
#   scripts/linux/package-portable.sh [--skip-build] [--binary PATH] [--out DIR]
#
# Extract the archive and run ./vrt from that directory: the client discovers
# ./cores, so local proxy mode needs no installation. TUN still needs the
# vrt-tunnel.service unit from a DEB/RPM/Arch package.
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
            sed -n '2,8p' "$0"
            exit 0
            ;;
        *)
            echo "unknown argument: $1" >&2
            exit 2
            ;;
    esac
    shift
done

command -v tar >/dev/null 2>&1 || { echo "missing build tool: tar" >&2; exit 1; }

version=$(awk -F'"' '/^version = /{print $2; exit}' "$root/Cargo.toml")
[ -n "$version" ] || { echo "cannot read the workspace version" >&2; exit 1; }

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
dir="$stage/vrt-connect-linux-$version-x86_64"
mkdir -p "$dir/cores/sing-box/$singbox_version" "$dir/cores/xray/$xray_version" \
    "$dir/docs" "$dir/licenses/third-party"

install -m755 "$binary" "$dir/vrt"
install -m755 "$root/cores/sing-box/$singbox_version/sing-box" \
    "$dir/cores/sing-box/$singbox_version/sing-box"
install -m755 "$root/cores/xray/$xray_version/xray" \
    "$dir/cores/xray/$xray_version/xray"
for dat in geoip.dat geosite.dat; do
    install -m644 "$root/cores/xray/$xray_version/$dat" \
        "$dir/cores/xray/$xray_version/$dat"
done
install -m644 "$root/README.md" "$dir/README.md"
install -m644 "$root/THIRD-PARTY-NOTICES.md" "$dir/THIRD-PARTY-NOTICES.md"
install -m644 "$root/LICENSE" "$dir/LICENSE"
install -m644 "$root/docs/LINUX_INSTALLATION.md" "$dir/docs/LINUX_INSTALLATION.md"
install -m644 "$root/docs/LINUX_SPLIT_TUNNELING.md" "$dir/docs/LINUX_SPLIT_TUNNELING.md"
install -m644 "$root/docs/LINUX_TROUBLESHOOTING.md" "$dir/docs/LINUX_TROUBLESHOOTING.md"
for license in "$root"/licenses/third-party/*LICENSE*; do
    [ -f "$license" ] || continue
    install -m644 "$license" "$dir/licenses/third-party/$(basename "$license")"
done
cat > "$dir/README-PORTABLE.txt" <<EOF
VRT Connect $version — portable Linux build

Run the client from this directory:

    ./vrt

The client finds cores/ next to the binary. Local proxy mode works without
root. TUN mode needs the vrt-tunnel.service unit, /dev/net/tun, nftables and
iproute2; install the DEB, RPM or Arch package for that. See docs/ and
https://github.com/xeyej123/vrt-connect.
EOF

mkdir -p "$out"
package="$out/vrt-connect-linux-$version-x86_64.tar.gz"
tar -C "$stage" --owner=0 --group=0 -czf "$package" "vrt-connect-linux-$version-x86_64"
install -m755 "$binary" "$out/vrt-$version-x86_64-linux"
printf '%s\n' "$package"
printf '%s\n' "$out/vrt-$version-x86_64-linux"
