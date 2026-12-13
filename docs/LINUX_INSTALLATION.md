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

## From a Debian package

```sh
sudo apt install ./vrt-connect_0.1.0~alpha.9_amd64.deb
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
in a VM: `0.1.0~alpha.9` → `0.1.0~alpha.9.1` kept the configuration byte for
byte and left the unit enabled and active. `systemd` restarts a crashed daemon
(`Restart=on-failure`, 2 s) after `ExecStopPost` restores the network.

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

- systemd, nftables (`nft`), iproute2 (`ip`)
- `/dev/net/tun` (`sudo modprobe tun` if missing)
- IPv4 connectivity; IPv6 is optional and can be disabled in Settings
- the `vrtvpn` group and membership for the desktop user
