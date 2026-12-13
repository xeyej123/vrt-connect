#!/bin/sh
# Build an installable RPM without root, using the same payload as the DEB.
#
#   scripts/linux/package-rpm.sh [--skip-build] [--binary PATH] [--out DIR]
#
# rpmbuild must be available in PATH, or in RPMBUILD. Cores are read from
# ./cores/sing-box/<version>/ and ./cores/xray/<version>/.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
out=$root/dist
binary=$root/target/release/vrt
skip_build=0
rpmbuild_bin=${RPMBUILD:-rpmbuild}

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

for tool in tar gzip rpmbuild; do
    if [ "$tool" = rpmbuild ]; then
        command -v "$rpmbuild_bin" >/dev/null 2>&1 || {
            echo "missing build tool: $rpmbuild_bin (install rpm-build or set RPMBUILD)" >&2
            exit 1
        }
    else
        command -v "$tool" >/dev/null 2>&1 || { echo "missing build tool: $tool" >&2; exit 1; }
    fi
done

version=$(awk -F'"' '/^version = /{print $2; exit}' "$root/Cargo.toml")
[ -n "$version" ] || { echo "cannot read the workspace version" >&2; exit 1; }
rpm_version=$(printf '%s' "$version" | sed 's/-/~/g')
spec="$root/packaging/linux/vrt-connect-linux.spec"
spec_version=$(awk '/^Version:/{print $2; exit}' "$spec")
[ "$spec_version" = "$rpm_version" ] || {
    echo "spec version $spec_version does not match workspace $rpm_version" >&2
    exit 1
}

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
top=$(mktemp -d)
trap 'rm -rf "$stage" "$top"' EXIT
chmod 755 "$stage" "$top"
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

mkdir -p "$top/SOURCES" "$top/SPECS" "$top/BUILD" "$top/BUILDROOT" "$top/RPMS" "$top/SRPMS" "$top/rpmdb"
tar -C "$stage" --owner=0 --group=0 -cf "$top/SOURCES/vrt-linux-payload.tar" usr
cp "$spec" "$top/SPECS/"

"$rpmbuild_bin" -bb --define "_topdir $top" --define "_dbpath $top/rpmdb" \
    "$top/SPECS/vrt-connect-linux.spec" >/dev/null

mkdir -p "$out"
package=$(find "$top/RPMS" -name '*.rpm' -type f | head -n 1)
[ -n "$package" ] || { echo "rpmbuild produced no package" >&2; exit 1; }
file_name=$(basename "$package" | tr '~' '.')
final="$out/$file_name"
cp "$package" "$final"
printf '%s\n' "$final"
