Name: vrt-connect-linux
Version: 0.1.0~alpha.9.2
Release: 1
Summary: VRT Connect Linux Edition
License: GPL-3.0-or-later AND MPL-2.0 AND MIT AND Unicode-3.0
URL: https://github.com/xeyej123/vrt-connect
Source0: vrt-linux-payload.tar
ExclusiveArch: x86_64
Requires: (iproute or iproute2)
Requires: nftables
Requires: systemd
Requires(post): systemd
Conflicts: vrt-connect-proxy, vrt-connect-tun-preview
%global debug_package %{nil}
%global __brp_strip /bin/true
%global __brp_strip_comment_note /bin/true

%description
Linux TUN and local proxy client with sing-box and Xray-core.

%install
mkdir -p %{buildroot}
tar --no-same-owner -xf %{SOURCE0} -C %{buildroot}

%post
if [ "$1" -eq 1 ]; then
    /usr/lib/vrt-connect/service-setup install
else
    /usr/lib/vrt-connect/service-setup upgrade
fi

%preun
if [ "$1" -eq 0 ]; then
    /usr/lib/vrt-connect/service-setup remove
fi

%postun
if [ "$1" -eq 0 ] && [ -d /run/systemd/system ]; then
    systemctl daemon-reload
fi

%files
/usr/bin/vrt
/usr/lib/vrt-connect
/usr/lib/systemd/system/vrt-tunnel.service
/usr/lib/sysusers.d/vrt-tunnel.conf
/usr/share/applications/vrt-connect.desktop
/usr/share/icons/hicolor/256x256/apps/vrt-connect.png
/usr/share/doc/vrt-connect-linux
%license /usr/share/licenses/vrt-connect-linux

%changelog
* Mon Dec 14 2026 Vector Runtime Technologies - 0.1.0~alpha.9.2-1
- Publish the verified Linux Edition: native APT/Flatpak/Snap application
  catalog, corrected Snap and Flatpak path resolution, Linux-only settings,
  IPv6-aware route installation, packaged-core discovery and Sixel flags.
* Mon Dec 14 2026 Vector Runtime Technologies - 0.1.0~alpha.9.1-1
- Ship the alpha.9.1 Linux build of the restored port: per-app split tunneling,
  vrt doctor, Xray geodata, group membership and Debian packaging.
* Sun Dec 13 2026 Vector Runtime Technologies - 0.1.0~alpha.9-1
- Restore Linux Edition on the alpha.9 codebase: per-app split tunneling,
  vrt doctor, Xray geodata, group membership and Debian packaging.
