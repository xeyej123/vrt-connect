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

## Conclusion

On Ubuntu 26.10 the installed product passes the full privileged suite: TUN,
IPv4/IPv6, DNS with zero uplink egress, per-application routing including Java,
LAN reachability, crash recovery, service restart, upgrade and removal. The
same artifact passes the suite on Ubuntu 24.04.

The Linux Edition is **not** certified against a live VPN service, because no
provider was available. Kill switch, Xray TUN and scoped routes remain
unimplemented and are not presented as available.
