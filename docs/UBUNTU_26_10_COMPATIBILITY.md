# VRT Connect — Ubuntu 26.10 compatibility

Ubuntu 26.10 (Stonking Stingray) is the primary target. Verified on 2026-12-13
on both the developer's host and a clean 26.10 VM, and re-audited on the host
on 2026-12-14 for the 0.1.0-alpha.9.2 Linux Edition.

## Environments

| | Host | VM |
| --- | --- | --- |
| Release | Ubuntu 26.10 (Stonking Stingray) | Ubuntu 26.10 |
| Kernel | 7.3.0-15-generic | 7.3.0-11-generic |
| glibc | 2.44-1ubuntu2.2 | 2.44-1ubuntu2.1 |
| systemd | 261.3-0ubuntu3 | 261.3-0ubuntu3 |
| nftables | 1.1.6 | 1.1.6 |
| DNS | systemd-resolved + NetworkManager | systemd-resolved (NetworkManager absent in the cloud image) |
| Desktop | Wayland / GNOME | headless (SSH + pty) |
| /dev/net/tun | present | present |
| CPU / RAM | 8 vCPU / 15 GiB | 4 vCPU / 4 GiB (KVM) |

Rust 1.100 (edition 2024). sing-box 1.14.6, Xray 26.11.9.

## Build and unit tests

| Check | Result |
| --- | --- |
| `cargo check --workspace --all-targets` | PASS |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS (two pre-existing unused-dependency manifest warnings) |
| `cargo test --workspace` | PASS — 224 passed, 0 failed, 1 ignored |
| Windows `x86_64-pc-windows-gnu` check | PASS |

## Runtime on 26.10

| Area | Result |
| --- | --- |
| DEB install, group, socket (`0660 root:vrtvpn`) | PASS |
| `vrt doctor` | 20 checks, 0 issues (IPv6 and NetworkManager reported as WARN, not failures) |
| systemd start/stop/restart, watchdog 20 s, `CAP_NET_ADMIN` only | PASS |
| Crash restart (`kill -9` of MainPID) | PASS — new PID, active after ~2 s |
| Real TUN: IPv4/IPv6 TCP/UDP, MTU 1420, routing, marked bypass | PASS |
| Private/LAN destination direct while tunnelled | PASS |
| DNS intercept, 0 port-53 packets on the uplink, restore after disconnect | PASS |
| Split tunneling: DIRECT/TUNNEL/BLOCK, Include default, IPv6, two instances, restart | PASS |
| Java: JRE 17 vs JRE 21 routed differently | PASS |
| Xray proxy session (LocalSocks) | PASS — core `xray`, ports 2080/2081, clean exit |
| Xray TUN / scoped routes | NOT IMPLEMENTED, rejected before any socket work (unit-tested) |
| Upgrade `0.1.0~alpha.9` → `0.1.0~alpha.9.1`, config preserved | PASS |
| Upgrade `0.1.0~alpha.9.1` → `0.1.0~alpha.9.2`, config preserved | PASS — config and subscriptions byte-identical |
| Remove / purge / reinstall, user data preserved | PASS |
| TUI (Wayland host, pty): first frame, navigation, process picker | PASS |
| TUN/split namespace suites re-run on the host, 2026-12-14 (alpha.9.2) | PASS — Phase 4 in `LINUX_TEST_REPORT.md` |

Measured on the 26.10 VM unless noted:

| Metric | Value |
| --- | --- |
| TUI first frame (host, release build) | ~4 ms |
| TUI RSS / idle CPU | 6.1 MiB / 0 ticks over 3 s |
| Tunnel daemon RSS / idle CPU | 0.83 MiB / 0 ticks over 5 s |
| sing-box RSS after connect | 57.7 MiB |
| Connect (client request → READY) | ~497 ms |
| Disconnect (SIGINT → exit) | ~64 ms |
| `vrt apps` full scan (host, 200 processes) | 7–12 ms |

## Changes driven by 26.10

- `vrt doctor` now reports the VRT and glibc versions and checks
  `systemd-resolved` and `NetworkManager` explicitly; every fix lists whether it
  needs root, a new login or a service restart.
- The notification-area icon is no longer started outside Windows, so Linux no
  longer shows "The notification area is unavailable" at startup.
- Test fixtures use an explicit `DIRECT` peer instead of Python's
  `http.server` page, whose wording changed in Python 3.14.
- No 26.10-specific incompatibility was found in TUN, nftables, systemd, IPC or
  the packaging; nftables 1.1.6 and systemd 261 accept the unit and rules as-is.

## Compatibility matrix

| Ubuntu | glibc | Status |
| --- | --- | --- |
| 22.04 LTS | 2.35 | **Not supported.** `apt` refuses `libc6 (>= 2.39)`; the loader warns. The network code works when forced, but the release binary is built against 2.39. |
| 24.04 LTS | 2.39 | **Supported**, regression-tested with the same artifact. |
| 26.10 | 2.44 | **Supported and primary**, verified as described above. |

The minimum is a real `GLIBC_2.39` requirement (`pidfd_spawnp`,
`pidfd_getpid`), so no claim is made below 24.04. Debian 13 has the same glibc
but was not exercised.

## Remaining limitations

Unchanged by 26.10: no kill switch, no Xray TUN, no scoped routes, and no
verification against a real VPN provider (no subscription was available).
See `LINUX_TEST_REPORT.md` for the command-by-command results and
`LINUX_TROUBLESHOOTING.md` for remediation.
