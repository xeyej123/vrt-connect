# VRT Connect — Linux source map

Verified on Ubuntu 26.10 (kernel 7.3, glibc 2.44) at branch `linux/ubuntu`,
based on `main` @ `97b9368` (`v0.1.0-alpha.9`) and released as
`v0.1.0-alpha.9.2-linux`. Ubuntu 24.04 LTS is the
regression target; see `UBUNTU_26_10_COMPATIBILITY.md`.

The Linux Edition was never merged into `main`. It lives on the
`linux/full-port` branch (tip `0483ee3`, tag `v0.1.0-alpha.7-linux.4`), which
forked from `b3fa056` and is 19 commits behind `main`. That branch mixed two
things: a transferred snapshot of the Windows alpha.7 working tree, and nine
real Linux commits. This port keeps `main` as the authority for all shared and
Windows code and re-applies only the Linux delta, so the two Editions stay one
product.

## Components

| Component | Real source path | Purpose | State |
| --- | --- | --- | --- |
| TUI | `crates/vrt-tui/src/{app,view,input,lib}.rs` | Ratatui interface, screens, key handling | Shared, active |
| TUI themes | `crates/vrt-themes/src/lib.rs` | 24 built-in palettes, user themes | Shared, active |
| Core logic | `crates/vrt-core/src/{backend,config_gen,split,metrics,process}.rs` | Core supervision, config generation, split rules | Shared, active |
| Protocols / import | `crates/vrt-protocols`, `crates/vrt-subscriptions` | URI, Clash, Xray/sing-box JSON, subscriptions | Shared, active |
| Linux backend | `crates/vrt-core/src/linux.rs` | Resolver access, `vrt doctor` (versions, glibc, resolvers, remediation requirements), public IP | Restored, rewritten |
| TUN daemon + client | `crates/vrt-core/src/linux/tunnel.rs` | systemd service, IPC, nftables, routes, sing-box launch | Restored, verified on 26.10 and 24.04 |
| IPC | `crates/vrt-core/src/linux/tunnel.rs` (`Request`/`Reply`, `send`/`receive`) | Length-prefixed JSON over a Unix socket | Restored, extended to v3 |
| Firewall | `crates/vrt-core/src/linux/tunnel.rs` (`guard_script`, `recover`) | nftables table `inet vrt_vpn`, DNS redirect | Restored |
| DNS | `crates/vrt-core/src/linux/tunnel.rs` (`config`), `linux.rs` | DoH through the tunnel, port-53 redirect | Restored (partial DoH verification) |
| Process discovery | `crates/vrt-core/src/linux/process.rs` | `/proc` scan for the application picker | **New**, verified on a live JRE |
| Application catalog | `crates/vrt-core/src/linux/apps.rs` | APT/XDG, Flatpak and Snap entries; symlink and wrapper resolution; Flatpak host-path mapping | **New**, unit fixtures and live Firefox/Sober |
| Split tunneling | `crates/vrt-core/src/split.rs`, `config_gen.rs` | DIRECT / TUNNEL / BLOCK compilation, Snap revision folding | Extended, verified with real sockets |
| Country flags | `crates/vrt-tui/src/{flags,sixel}.rs`, `assets/country-flags.bin` | Sixel atlas and Linux capability probe | Shared renderer, POSIX probe **new**, PTY-verified |
| Service unit | `packaging/linux/vrt-tunnel.service` | systemd `Type=notify` unit with watchdog and restart | Restored, hardened, verified |
| Service account | `packaging/linux/vrt-tunnel.sysusers` | `vrtvpn` system group | Restored |
| Installer logic | `packaging/linux/service-setup` | Group setup, enable/start/upgrade/remove | Restored, fixed |
| Debian maintainer scripts | `packaging/linux/debian/{preinst,postinst,prerm,postrm}` | Fresh install vs upgrade vs reinstall | Restored |
| Debian package builder | `scripts/linux/package-debian.sh` | Builds a `.deb` without root/debhelper | **New** |
| Desktop entry | `packaging/linux/vrt-connect.desktop` | Application menu launcher | Restored, fixed |
| Icon | `packaging/linux/vrt-connect.png` | 256×256 launcher icon | Restored |
| RPM spec | `packaging/linux/vrt-connect-linux.spec` | Fedora/RHEL/openSUSE packaging | Updated, built 2026-12-14 |
| RPM builder | `scripts/linux/package-rpm.sh` | Rootless `.rpm` build from the DEB payload | **New** |
| Arch builder | `scripts/linux/package-arch.sh` | Rootless `.pkg.tar.zst` build with `.PKGINFO`/`.MTREE` | **New** |
| AppImage builder | `scripts/linux/package-appimage.sh` | Type-2 AppImage with client and cores | **New** |
| Portable builder | `scripts/linux/package-portable.sh` | `tar.gz` with client and cores plus a bare binary | **New** |
| Arch hooks | `packaging/linux/vrt-connect.install` | pacman install hooks | Restored |
| TUN tests | `scripts/linux/test-tun.sh`, `scripts/linux/test-tun.py` | Namespace integration test | Restored, extended (MTU, LAN) |
| Split tests | `scripts/linux/test-split.sh`, `scripts/linux/test-split.py` | Real per-process traffic, Java, DNS egress, timings | **New** |
| Direct peer fixture | `scripts/linux/peer.py` | Deterministic `DIRECT` HTTP fixture for both suites | **New** |
| Unit/integration tests | `crates/**/src/**/tests`, `crates/vrt-core/tests` | Rust test suites | Extended (250 passed) |
| Split guide | `docs/LINUX_SPLIT_TUNNELING.md` | Picker behaviour, app sources, real-socket results | **New** |
| Release notes | `docs/RELEASE-NOTES-0.1.0-alpha.9.2.md` | Linux Edition release description | **New** |
| CI | `.github/workflows/linux.yml`, `.github/workflows/windows.yml` | Build, lint, test, package | **New** |

## Git history findings

- Branches: `main` (alpha.9), `linux/full-port` (Linux alpha.7.4),
  `windows/alpha.7`, `feature/tray-proxy-latency`, `docs/repository-redesign`.
- Tags: alpha.1, alpha.4, alpha.7-linux.3, alpha.7-linux.4, alpha.7-windows,
  alpha.8, alpha.9.
- Merge base of `main` and `linux/full-port`: `b3fa056`.
- The nine Linux commits: `d578f7b` (transferred baseline), `0c5cc5f`
  (TUN + domain routing), `07e54a4`, `e07eec8`, `34d1492` (terminal/flags),
  `c90d282`, `ed365e5`, `0483ee3` (packaging/service).
- **No Linux source file was ever deleted.** `git log --all --diff-filter=D`
  only shows `docs/RELEASE-NOTES-ALPHA4.md`, `docs/RELEASE-NOTES-ALPHA5.md`
  and `README.ru.md`. The Linux code simply never reached `main`.

## Delta applied to `main`

Linux-only files were taken verbatim from `linux/full-port` and then fixed:

- `crates/vrt-core/src/linux.rs`, `crates/vrt-core/src/linux/tunnel.rs`
- `packaging/linux/*`, `scripts/linux/*`

Shared files were edited with `cfg` guards only; Windows behaviour is
unchanged:

- `crates/vrt-config/src/storage.rs` — XDG layout on Linux, legacy root on
  Windows.
- `crates/vrt-core/src/{lib,backend,split,metrics}.rs`
- `crates/vrt-cli/src/main.rs`
- `crates/vrt-tui/src/{lib,app,view,input,preview,i18n}.rs`

## Components that do not exist

| Component | Status | Integration point |
| --- | --- | --- |
| Xray TUN | **NOT FOUND** | `Active::connect` rejects it with a clear error; sing-box is the TUN core. Add a second daemon path in `linux/tunnel.rs` if required. |
| Scoped (per-destination) TUN routing | **NOT FOUND** | Linux routes the whole system. `vrt run --route` and the CLI reject scoped targets. |
| Kill switch (fail-closed) | **NOT IMPLEMENTED** | No UI entry; the config flag is rejected. During a session the nft guard drops unmarked traffic; on failure the network is restored. |
| Polkit policy | **NOT FOUND / not needed** | Access is granted by the `vrtvpn` group over a 0660 socket; no privileged GUI action exists. |
| Polkit-based on-demand start | **NOT FOUND** | systemd enables the unit at install; a socket-activation unit is a possible future addition. |
