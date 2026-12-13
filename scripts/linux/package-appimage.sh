#!/bin/sh
# Build a type-2 AppImage with the client and both cores.
#
#   scripts/linux/package-appimage.sh --appimagetool PATH [--runtime PATH]
#       [--skip-build] [--binary PATH] [--out DIR]
#
# The AppImage runs without root and can use local proxy mode on its own. TUN
# still needs the vrt-tunnel.service unit from a DEB/RPM/Arch install.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
out=$root/dist
binary=$root/target/release/vrt
skip_build=0
appimagetool=${APPIMAGETOOL:-}
runtime=${APPIMAGE_RUNTIME:-}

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
        --appimagetool)
            [ "$#" -ge 2 ] || { echo "--appimagetool needs a path" >&2; exit 2; }
            appimagetool=$2
            shift
            ;;
        --runtime)
            [ "$#" -ge 2 ] || { echo "--runtime needs a path" >&2; exit 2; }
            runtime=$2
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

[ -n "$appimagetool" ] && [ -x "$appimagetool" ] || {
    echo "appimagetool is required; pass --appimagetool PATH or set APPIMAGETOOL" >&2
    exit 1
}
if [ -n "$runtime" ] && [ ! -f "$runtime" ]; then
    echo "runtime file not found: $runtime" >&2
    exit 1
fi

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

appdir=$(mktemp -d)
trap 'rm -rf "$appdir"' EXIT
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/applications" \
    "$appdir/usr/share/icons/hicolor/256x256/apps" \
    "$appdir/usr/share/doc/vrt-connect-linux/third-party" \
    "$appdir/usr/share/licenses/vrt-connect-linux/third-party" \
    "$appdir/cores/sing-box/$singbox_version" "$appdir/cores/xray/$xray_version"

install -m755 "$binary" "$appdir/usr/bin/vrt"
install -m755 "$root/cores/sing-box/$singbox_version/sing-box" \
    "$appdir/cores/sing-box/$singbox_version/sing-box"
install -m755 "$root/cores/xray/$xray_version/xray" \
    "$appdir/cores/xray/$xray_version/xray"
for dat in geoip.dat geosite.dat; do
    install -m644 "$root/cores/xray/$xray_version/$dat" \
        "$appdir/cores/xray/$xray_version/$dat"
done
install -m644 "$root/packaging/linux/vrt-connect.png" "$appdir/vrt-connect.png"
install -m644 "$root/packaging/linux/vrt-connect.png" \
    "$appdir/usr/share/icons/hicolor/256x256/apps/vrt-connect.png"
install -m644 "$root/README.md" "$appdir/usr/share/doc/vrt-connect-linux/README.md"
install -m644 "$root/THIRD-PARTY-NOTICES.md" \
    "$appdir/usr/share/doc/vrt-connect-linux/THIRD-PARTY-NOTICES.md"
install -m644 "$root/LICENSE" "$appdir/usr/share/licenses/vrt-connect-linux/LICENSE"
for license in "$root"/licenses/third-party/*LICENSE*; do
    [ -f "$license" ] || continue
    install -m644 "$license" \
        "$appdir/usr/share/licenses/vrt-connect-linux/third-party/$(basename "$license")"
    install -m644 "$license" \
        "$appdir/usr/share/doc/vrt-connect-linux/third-party/$(basename "$license")"
done

cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
cd "$(dirname "$0")" || exit 1
exec ./usr/bin/vrt "$@"
EOF
chmod 755 "$appdir/AppRun"

cat > "$appdir/vrt-connect.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=VRT Connect
Comment=Manage VPN connections and subscriptions
Comment[ru]=VPN-подключения и подписки
Exec=vrt
TryExec=vrt
Icon=vrt-connect
Terminal=true
Categories=Network;Security;
Keywords=vpn;proxy;tunnel;
StartupNotify=false
EOF
install -m644 "$appdir/vrt-connect.desktop" \
    "$appdir/usr/share/applications/vrt-connect.desktop"

mkdir -p "$out"
name="VRT-Connect-$version-x86_64.AppImage"
package="$out/$name"
if [ -n "$runtime" ]; then
    ARCH=x86_64 "$appimagetool" --no-appstream --runtime-file "$runtime" \
        "$appdir" "$package"
else
    ARCH=x86_64 "$appimagetool" --no-appstream "$appdir" "$package"
fi
chmod 755 "$package"
printf '%s\n' "$package"
