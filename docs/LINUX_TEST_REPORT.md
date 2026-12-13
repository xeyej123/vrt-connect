# VRT Connect — Linux test report

Phase 3 (Ubuntu 26.10 primary). Date: 2026-12-13. Branch `linux/ubuntu`.

## Environments

| ID | Environment | Details |
| --- | --- | --- |
| E0 | Ubuntu 26.10 host | kernel 7.3.0-15, glibc 2.44, systemd 261, nftables 1.1.6, Wayland/GNOME, unprivileged user |
| E1 | Ubuntu 26.10 VM | kernel 7.3.0-11, glibc 2.44, systemd 261, nftables 1.1.6, systemd-resolved active, NetworkManager absent, 4 vCPU, root |
| E2 | Ubuntu 24.04.5 VM | kernel 6.8.0-147, glibc 2.39, nftables 1.0.9, systemd 255, root |
| E3 | Ubuntu 22.04.5 VM | glibc 2.35, nftables 1.0.2 — compatibility floor only |

Privileged suites run in a private network namespace (`unshare -Urnm`) so the
VM's own connectivity is never at risk; the one host-namespace DNS test is
deliberately scripted to restore the network and log to a file.

## A. Build, lint, unit tests (E0)

| Check | Expected | Actual | Status |
| --- | --- | --- | --- |
| `cargo fmt --all -- --check` | no diff | no diff | PASS |
| `cargo check --workspace --all-targets` | success | success | PASS |
| `cargo clippy --workspace --all-targets` | no errors | no errors; 2 pre-existing manifest warnings | PASS |
| `cargo test --workspace` | all pass | 224 passed, 0 failed, 1 ignored | PASS |
| Windows target check | success | success (`x86_64-pc-windows-gnu`) | PASS |
| Unit tests for Xray TUN/scoped/insecure rejection | reject before I/O | pass | PASS |

## B. Installation and service (E1)

| Check | Command | Expected | Actual | Status |
| --- | --- | --- | --- | --- |
| Fresh install | `apt-get install ./vrt-connect_0.1.0~alpha.9_amd64.deb` | enabled + active | PASS | PASS |
| Group and membership | `getent group vrtvpn`, `id -nG` (new login) | user in group | `vrtvpn:x:977:vrt` | PASS |
| Socket | `ls -l /run/vrt-tunnel/control.sock` | `0660 root:vrtvpn` | PASS | PASS |
| First session before re-login | `ls` of RuntimeDirectory | denied (0750) | denied | PASS (expected) |
| `vrt doctor` | no issues | 20 checks, 0 issues; WARN IPv6, NetworkManager | PASS |
| Restart / stop | `systemctl restart`, `stop` | active; cleanup | PASS | PASS |
| Watchdog | `systemctl show` | 20 s, `notify` | PASS | PASS |
| Crash restart | `kill -9 $MainPID` | new PID active | 4684 → 4716 | PASS |
| Capabilities | `CapabilityBoundingSet` | only `cap_net_admin` | PASS | PASS |

## C. TUN data path (E1, 26.10)

Command: `sudo test-tun.sh /usr/bin/vrt /usr/lib/vrt-connect/cores/sing-box/1.14.6/sing-box`

| Case | Expected | Actual | Status |
| --- | --- | --- | --- |
| MTU from settings | `vrtvpn0` mtu 1420 | PASS | PASS |
| IPv4 TCP/UDP through TUN | echo | PASS | PASS |
| IPv6 TCP/UDP through TUN | echo | PASS | PASS |
| Route to TUN, marked bypass | `vrtvpn0` / uplink | PASS | PASS |
| LAN/private destination | direct | "private destination stayed direct" | PASS |
| DNS hijack | DoH via SOCKS | PASS | PASS |
| Domain split | DIRECT/TUNNEL/BLOCK | PASS | PASS |
| Foreign TUN present | refuse before rules | PASS | PASS |
| Core/client/daemon crash | state restored | PASS | PASS |
| Foreign nft table | preserved | PASS | PASS |
| `ip rule` before/after | identical | PASS | PASS |

## D. Split tunneling, real sockets (E1, 26.10)

Command: `sudo test-split.sh …`

| Case | Expected | Actual | Status |
| --- | --- | --- | --- |
| TUNNEL / DIRECT / BLOCK | correct egress per rule | PASS | PASS |
| Include default | unlisted process direct | PASS | PASS |
| IPv6 destination | covered by rule | PASS | PASS |
| Two instances, restart | rule follows executable | PASS | PASS |
| Java JRE 17 vs 21 | different paths, different routes | PASS | PASS |
| Timings | measured | connect 497 ms, disconnect 64 ms, sing-box RSS 57.7 MiB | PASS |
| Disconnect | rollback, table removed | PASS | PASS |

## E. DNS (E1, 26.10)

| Case | Expected | Actual | Status |
| --- | --- | --- | --- |
| Lookup before connect | resolves | resolved | PASS |
| Stub query during tunnel | hijacked to core DoH | PASS | PASS |
| External IPv4/IPv6 query during tunnel | no uplink egress | 0 port-53 packets on `enp0s2` | PASS |
| Direct 1.1.1.1 and upstream 10.0.2.3 | blocked/redirected | timeouts, no packets | PASS |
| After disconnect | resolves, egress restored | 4 port-53 packets, table gone | PASS |
| SSH during tunnel | blocked | session dropped, recovered after disconnect | PASS |
| `doctor --json` | no secrets | no passwords, URLs, UUIDs | PASS |

Conntrack for already-open UDP flows is not separately measured.

## F. Xray (E1, 26.10)

| Case | Expected | Actual | Status |
| --- | --- | --- | --- |
| Proxy session (`local_socks`, `preferred_core=xray`) | starts, clean exit | `{"core":"xray","socks_port":2080,…}` | PASS |
| Xray TUN | explicit refusal | unit-tested `Unsupported` | NOT IMPLEMENTED |
| Scoped routes | explicit refusal | `Linux TUN requires full system routing` | NOT IMPLEMENTED |

## G. Process discovery and TUI (E0 + E1)

| Case | Expected | Actual | Status |
| --- | --- | --- | --- |
| Host scan (26.10) | list with paths | 200 processes, 148 paths | PASS |
| Scan latency (host) | fast, non-blocking | 7–12 ms for 200 processes | PASS |
| Live Java in picker (E1) | java with JRE path | `/usr/lib/jvm/java-21-openjdk-amd64/bin/java` | PASS |
| TUI first frame (host, release) | quick | ~4 ms | PASS |
| TUI RSS / idle CPU | small | 6.1 MiB / 0 ticks over 3 s | PASS |
| TUI quit | clean | 1 ms, exit 0 | PASS |
| Tray on Linux | absent, no warning | no tray message | PASS |

## H. Install/upgrade/remove (E1, 26.10)

| Case | Expected | Actual | Status |
| --- | --- | --- | --- |
| Upgrade 9 → 9.1 | data preserved | config md5 unchanged, service active | PASS |
| Remove | package files gone, data kept | binary/unit/cores removed; config kept | PASS |
| Purge | no package files | removed; data kept; group kept by design | PASS |
| Reinstall | enabled, profile intact | PASS | PASS |
| Runtime dir after stop | removed | `/run/vrt-tunnel` gone | PASS |

## I. Ubuntu 24.04 regression (E2)

Same artifact installed on a fresh 24.04.5 VM: `test-tun` and `test-split` pass
(TUN, DNS, split, rollback, DNS egress). Java was skipped because that VM had
no JDK installed; Java was verified on 26.10 and on 24.04 in Phase 2.

## J. Ubuntu 22.04 (E3)

`apt` refuses `libc6 (>= 2.39)`. The loader prints a weak-version warning. Not
supported.

## K. Not executed

| Item | Reason | Status |
| --- | --- | --- |
| Connection to a real VPN provider | no subscription/credentials | BLOCKED |
| Live DoH answers through a real proxy | fixture SOCKS cannot complete TLS | BLOCKED |
| Hot switch between two real servers | needs real servers | BLOCKED |
| Windows runtime | no Windows host | BLOCKED |
| IPv6 uplink end-to-end | VMs have no global IPv6 | PARTIAL |
| Kill switch | not implemented, not advertised | NOT IMPLEMENTED |
| Custom nftables coexist beyond a foreign table | tested with one foreign table only | PARTIAL |

## Phase 4 — final Linux Edition audit (2026-12-14, E0)

The 0.1.0-alpha.9.2 release was audited on the Ubuntu 26.10 host (kernel
7.3.0-15, GNOME/Wayland, glibc 2.44). The host has a third-party TUN active, so
all network-changing checks were run in a private network namespace; the
active VPN was not touched.

### Build and tests

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS (two pre-existing manifest warnings only) |
| `cargo test --workspace` | 252 passed, 0 failed, 1 ignored |
| Release binary | `vrt 0.1.0-alpha.9.2`, built with rustc 1.100.1 |

### Live system discovery

| Check | Result |
| --- | --- |
| Installed applications | 46 rows: 38 APT/XDG, 7 Snap, 1 Flatpak |
| Firefox Snap | `/snap/firefox/current/usr/lib/firefox/firefox`; live `/proc/6292/exe` = `/snap/firefox/9036/usr/lib/firefox/firefox` |
| Sober Flatpak | `/app/bin/sober`; live sandbox processes expose `/app/bin/sober`, helpers expose `/usr/bin/bwrap` |
| cgroup parsers | `app-flatpak-org.vinegarhq.Sober-2374727182.scope`, `snap.firefox.firefox-941a9039-….scope` |
| Processes | 191–198 readable; 142–148 with executable paths (process churn during the audit) |
| Manual `/snap/bin/firefox` | resolves to `/snap/firefox/current/usr/lib/firefox/firefox`, not snapd |
| Host Flatpak deployment path | maps to `/app/bin/sober` |

### Linux TUI (GNOME/Wayland, kitty)

| Check | Result |
| --- | --- |
| Split screen text | Linux hint, no `EXE`, no Windows paths, no tray/footer row |
| Settings | Local Network Bypass and the Windows adapter catalog are not shown |
| `A` → Firefox → save | Rule saved as `/snap/firefox/current/usr/lib/firefox/firefox`, TUNNEL, enabled |
| Restart | Rule still present |
| `I` → `/snap/bin/firefox` | Dialog shows the Snap path; saved rule is the current Snap path |
| `F` → symlink to `/snap/bin/firefox` | Resolves to the Snap application, not snapd |
| `F` → symlink to the Sober deployment | Resolves to `/app/bin/sober` |
| `P` | Live process list renders with full paths and PID/parent data |
| Country flags | ISO fallback in kitty; a PTY advertising Sixel produced 9 streams / 8 unique 22×17 rasters (decoded and visually checked); no physical Sixel display was available |

### Real routing engine (rootless, no TUN)

sing-box 1.14.6 mixed inbound with the same `process_path_regex` compilation:

| Rule | TCP | UDP |
| --- | --- | --- |
| TUNNEL | SOCKS proxy returned `T` | SOCKS UDP relay returned `T` |
| BLOCK | SOCKS request rejected | no response |
| Include default | direct peer returned `DIRECT` | direct peer returned `DIRECT` |

This proves the executable-owner match for TCP and UDP. The TUN datapath is
covered by the namespace suites below.

### Privileged suites and installation

| Check | Result |
| --- | --- |
| `scripts/linux/test-tun.sh` (private netns) | PASS — MTU 1420, IPv4/IPv6 TCP/UDP, LAN direct, DNS hijack, domain split, foreign-TUN refusal, rollback on core/client/daemon failure, foreign nftables table preserved |
| `scripts/linux/test-split.sh` (private netns) | PASS — TUNNEL/DIRECT/BLOCK, include default, IPv6, multiple instances, restart; Java skipped (one JRE) |
| DEB 9.2 install/upgrade from 9.1 | PASS — `apt` replaced 0.1.0~alpha.9.1 with 0.1.0~alpha.9.2 |
| User data preserved | PASS — `config.json` and both subscription files byte-identical (SHA-256 before/after); 640 profiles |
| Service restart with the new daemon | PASS — new MainPID at 02:24:40, active, `cap_net_admin`, socket `0660 root:vrtvpn`; no auto-connect (`vrtvpn0` absent, no `vrt_vpn` table) |
| `vrt doctor` after install | PASS — 20 checks, 0 issues; IPv6 WARN only |
| Installed TUI (GNOME/Wayland) | PASS — `vrt 0.1.0-alpha.9.2`, Linux split screen, A picker shows Firefox Snap and Sober Flatpak |

### Packages and integrity

| Artifact | Result |
| --- | --- |
| DEB | Built; version/dependencies/content inspected; binary runs from the extracted tree |
| RPM | Built; `rpm -K` digests OK; payload hashes match the sources |
| Arch `.pkg.tar.zst` | Built; `.PKGINFO`, `.INSTALL`, `.MTREE`, payload hashes inspected |
| AppImage | Built; `--appimage-extract-and-run --version` and `apps` work |
| Portable `.tar.gz` + bare binary | Extracted and run; `vrt doctor` finds the bundled cores |
| Cores | Official archives SHA-256 verified; extracted sing-box/Xray/geo files match the packaged files |
| SHA256SUMS | Generated for every release asset |

Measured: connect 452 ms, sing-box RSS 58.3 MiB, disconnect 31 ms. The host's
third-party TUN (`tun_incy`) stayed up; the VRT suites ran in a private
namespace and the installed package did not connect by itself.

The Java sub-case was skipped on this host because only one JRE is installed;
it is covered by the Phase 2/3 runs on the VM. The live VPN provider test
remains blocked: no subscription or credentials were available. Kill switch,
Xray TUN and scoped routes remain unimplemented.

## Conclusion

On Ubuntu 26.10 the installed product passes the full privileged suite: TUN,
IPv4/IPv6, DNS with zero uplink egress, per-application routing including Java,
LAN reachability, crash recovery, service restart, upgrade and removal. The
same artifact passes the suite on Ubuntu 24.04.

The Linux Edition is **not** certified against a live VPN service, because no
provider was available. Kill switch, Xray TUN and scoped routes remain
unimplemented and are not presented as available.
