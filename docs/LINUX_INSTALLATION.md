# VRT Connect — Linux installation

Primary target: **Ubuntu 26.10** (glibc 2.44). Install, service, TUN data path,
DNS, split tunneling, Xray proxy mode, TUI, upgrade and removal were verified
on Ubuntu 26.10, both on a host and in a clean VM.

**Ubuntu 24.04 LTS (glibc 2.39)** is supported and regression-tested with the
same artifact. The minimum is glibc 2.39; Debian 13 and other systemd
distributions with glibc ≥ 2.39 are expected to work but were not exercised.

Ubuntu 22.04 (glibc 2.35) is **not supported**: `apt` refuses the package with
`Depends: libc6 (>= 2.39)`. The network code itself was tested there and works,
but the released binary is built against 2.39 and prints a loader warning on
2.35. Supporting it would require building releases on an older glibc.

See `docs/UBUNTU_26_10_COMPATIBILITY.md` for the 26.10-specific results.

## Release formats

| Format | Target | Notes |
| --- | --- | --- |
| `.deb` | Debian, Ubuntu, Pop!_OS | Fully installed and tested on Ubuntu 26.10 (primary) and 24.04 LTS. |
| `.rpm` | Fedora, RHEL, openSUSE | Same payload and systemd unit; built and inspected, not installed on a Fedora host in this audit. |
| `.pkg.tar.zst` | Arch Linux | Same payload; built as an Arch package and inspected, not installed on an Arch host. |
| AppImage | Any glibc ≥ 2.39 system | Self-contained client and cores; TUN still needs the system service from a DEB/RPM install. Ubuntu 24.04+ may need `libfuse2t64`, or run it with `--appimage-extract-and-run`. |
| Portable `.tar.gz` | Any glibc ≥ 2.39 system | Client and cores in one directory; run from that directory. |
| Flatpak | — | Not provided. A Flatpak cannot install the privileged systemd unit and `/dev/net/tun` service this product needs; shipping a sandbox-only client would be a different product. |
| Snap | — | Not provided. The daemon needs root, nftables and `/dev/net/tun`, and building a strictly confined snap with the `tun`/`network-control` interfaces requires a store review and tooling not available for this release. |

The DEB is the supported installation path for TUN on Debian/Ubuntu. The RPM
and Arch packages use the same files and maintainer scripts.

## From a Debian package

```sh
sudo apt install ./vrt-connect_0.1.0~alpha.9.2_amd64.deb
```

The package:

- installs `/usr/bin/vrt` and the cores under `/usr/lib/vrt-connect/cores/`
  (sing-box 1.14.6, Xray 26.11.9 with `geoip.dat`/`geosite.dat`);
- creates the `vrtvpn` system group (`systemd-sysusers`);
- adds the installing user (`$SUDO_USER`, else `logname`) to `vrtvpn`;
- enables and starts `vrt-tunnel.service`;
- installs the desktop entry and icon.

**Sign out and back in.** Group membership is only applied to new sessions. The
service starts immediately, but your current shell cannot open the socket until
you log in again. `vrt doctor` reports this precisely.

Verify:

```sh
vrt doctor
systemctl status vrt-tunnel.service
```

Expected on a healthy install: `[PASS] VRT service`, `[PASS] vrtvpn group`,
`[PASS] User group membership`, `[PASS] Control socket`, `[PASS] TUN
availability`, `[PASS] nftables`, `[PASS] sing-box`, `[PASS] Xray`.

## First connection

```sh
vrt profiles                      # empty at first
vrt import ./subscription.txt     # or: vrt subscribe < url.txt
```

Start the TUI (`vrt`) and connect from the Dashboard, or use the CLI:

```sh
vrt run 1 --tun
```

Disconnect with the TUI or `Ctrl+C` in the CLI and wait for the confirmation.
Linux TUN routes the whole system and refuses to start while another TUN,
WireGuard, XFRM or VTI interface is up; disconnect other VPN clients first.

## Linux interface

The TUI is the same Ratatui client as on Windows, with Linux-specific views:

- `A` opens installed applications (APT/XDG, Flatpak, Snap), `F` the executable
  file browser, `I` a manual path and `P` the live process list. See
  [Linux split tunneling](LINUX_SPLIT_TUNNELING.md).
- The Settings screen only shows features that exist on Linux. The Windows
  notification-area settings and **Bypass Local Network** are hidden. Linux
  always keeps private/LAN destinations direct, and the kill switch is not
  implemented.
- Country flags use Sixel when the terminal answers the DA1 and `CSI 16 t`
  queries; otherwise the ISO code is shown. `VRT_SIXEL=0` disables the probe
  and `VRT_SIXEL=1` forces it.
- The client runs unprivileged. TUN requests go through the Unix socket of
  `vrt-tunnel.service`; the socket is `0660 root:vrtvpn`.

## Upgrading

```sh
sudo apt install ./vrt-connect_<new>_amd64.deb
```

The maintainer scripts distinguish a fresh install, an upgrade and a reinstall
after removal. User data lives in XDG directories and is never touched by the
package:

- `~/.config/vrtconnect` — `config.json`, profiles, subscriptions, themes
- `~/.local/state/vrtconnect` — logs
- `~/.cache/vrtconnect` — cache

The service state chosen by the administrator is preserved on upgrade. Verified
on Ubuntu 26.10: `0.1.0~alpha.9` → `0.1.0~alpha.9.1` and
`0.1.0~alpha.9.1` → `0.1.0~alpha.9.2` kept `config.json` and both subscription
files byte-identical. An active daemon is restarted by the upgrade so it runs
the new binary; a service the administrator stopped or disabled stays that
way. `systemd` restarts a crashed daemon (`Restart=on-failure`, 2 s) after
`ExecStopPost` restores the network.

## AppImage and portable archive

```sh
chmod +x VRT-Connect-0.1.0-alpha.9.2-x86_64.AppImage
./VRT-Connect-0.1.0-alpha.9.2-x86_64.AppImage

tar -xzf vrt-connect-linux-0.1.0-alpha.9.2-x86_64.tar.gz
cd vrt-connect-linux-0.1.0-alpha.9.2-x86_64
./vrt
```

Both contain the client and both cores and work without root in local proxy
mode. Run the portable client from its own directory so `./cores` is found.
Neither format installs `vrt-tunnel.service`; TUN requires the DEB, RPM or Arch
package. If the AppImage cannot mount (no FUSE), use
`--appimage-extract-and-run`.

## Removing

```sh
sudo apt remove vrt-connect     # or: sudo apt purge vrt-connect
```

This stops and disables the service and removes package files. It does not
delete user configuration; remove `~/.config/vrtconnect` yourself if you want a
clean slate. `vrt doctor` is a separate binary file, so diagnostics remain
available until the package is removed.

The `vrtvpn` system group is kept after purge. Removing it would silently drop
the membership of every account the administrator added, so it is left in
place; `groupdel vrtvpn` after purge is safe if you really want it gone.

## Building from source

Requirements: Rust 1.85+ (edition 2024), a C toolchain and linker (`gcc`), and
the two core binaries:

```sh
git clone https://github.com/xeyej123/vrt-connect
cd vrt-connect
# place cores at cores/sing-box/1.14.6/sing-box and cores/xray/26.11.9/{xray,geoip.dat,geosite.dat}
cargo build --release -p vrt-cli --bin vrt
scripts/linux/package-debian.sh --skip-build   # writes dist/vrt-connect_*.deb
```

Without the package you can run the client directly from the checkout; it
discovers `./cores/`. The system TUN service still has to be installed
separately (copy the unit, run `systemd-sysusers`, enable the unit), so the
package is the supported path for TUN.

## Requirements on the target

- glibc 2.39 or newer (Ubuntu 24.04+, Debian 13+; Ubuntu 26.10 is primary)
- systemd, nftables (`nft`), iproute2 (`ip`)
- `/dev/net/tun` (`sudo modprobe tun` if missing)
- IPv4 connectivity. IPv6 is optional; disabling it in Settings installs no
  IPv6 route and the guard drops unmarked IPv6, so nothing leaks around the
  IPv4 tunnel
- the `vrtvpn` group and membership for the desktop user
- a UTF-8 terminal; Sixel is optional and the ISO fallback needs no graphics
  support

The cores shipped in the packages are the unmodified official binaries:
sing-box 1.14.6 and Xray-core 26.11.9. The archives were checked against the
publishers' SHA-256 values and the extracted files match the packaged ones; the
active core can be re-checked with `sing-box version` and `xray version`.
