# VRT Connect — Linux test report

Phase 2 (runtime validation). Date: 2026-12-13.

## Environments

| ID | Environment | Details |
| --- | --- | --- |
| E1 | Ubuntu 24.04.5 LTS VM | kernel 6.8.0-147, glibc 2.39, nftables 1.0.9, systemd 255, KVM, root via `sudo`, 4 vCPU / 4 GiB |
| E2 | Ubuntu 22.04.5 LTS VM | kernel 5.15.0-208, glibc 2.35, nftables 1.0.2, KVM |
| E3 | Ubuntu 26.10 host | glibc 2.41, unprivileged user, no usable root, AppArmor blocks user namespaces |

E1 is the primary target. E2 exists only to measure the compatibility floor.
The VMs were booted from official cloud images with a cloud-init seed; each
network test ran inside a private network namespace (`unshare -Urnm`) so the
VM's own connectivity was never at risk, except the deliberate host-namespace
DNS test described below.

Cores: sing-box 1.14.6 and Xray 26.11.9, exactly the packaged versions.

## A. Build, lint, unit tests (E3)

| Check | Command | Expected | Actual | Status |
| --- | --- | --- | --- | --- |
| Format | `cargo fmt --all -- --check` | no diff | no diff | PASS |
| Build | `cargo check --workspace --all-targets` | success | success | PASS |
| Lints | `cargo clippy --workspace --all-targets` | no errors | no errors (2 pre-existing unused-dependency manifest warnings) | PASS |
| Tests | `cargo test --workspace` | all pass | 223 passed, 0 failed, 1 ignored | PASS |
| Windows build | `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` | success | success (mingw-w64 GCC 16) | PASS |
| Config validity | `sing-box check` on generated daemon config | accepted | accepted | PASS |
| Xray validity | generated config + `xray run -test` | accepted | accepted (geodata required) | PASS |

## B. Installation and service (E1)

| Check | Command | Expected | Actual | Status |
| --- | --- | --- | --- | --- |
| Fresh install | `apt-get install ./vrt-connect_0.1.0~alpha.9_amd64.deb` | installs, service enabled+active | installed; `enabled`, `active` | PASS |
| Group creation | `getent group vrtvpn` | group exists with the installing user | `vrtvpn:x:988:vrt` | PASS |
| Group membership | `id -nG vrt` (new login) | contains `vrtvpn` | `vrt vrtvpn` | PASS |
| Socket | `ls -l /run/vrt-tunnel/control.sock` | `0660 root:vrtvpn` | `srw-rw---- root vrtvpn` | PASS |
| Diagnostics | `vrt doctor` | all PASS except optional IPv6 | 16 PASS, 1 WARN (no global IPv6) | PASS |
| Restart | `systemctl restart vrt-tunnel` | active | active | PASS |
| Watchdog config | `systemctl show -p WatchdogUSec -p Type` | `20s`, `notify` | `20s`, `notify` | PASS |
| Crash restart | `kill -9 $MainPID` | new PID, active | 3142 → 3236, active after ~2 s | PASS |
| Stop cleanup | `systemctl stop` | inactive, no `vrt_vpn` table | inactive, no table | PASS |
| Capabilities | `systemctl show -p CapabilityBoundingSet` | only `cap_net_admin` | `cap_net_admin` | PASS |

## C. Real TUN data path (E1)

Command: `sudo test-tun.sh /usr/bin/vrt /usr/lib/vrt-connect/cores/sing-box/1.14.6/sing-box`

| Case | Expected | Actual | Status |
| --- | --- | --- | --- |
| IPv4 TCP through TUN | echo round-trip | 9 bytes returned | PASS |
| IPv4 UDP through TUN | echo round-trip | payload returned | PASS |
| IPv6 TCP through TUN | echo round-trip | 9 bytes returned | PASS |
| IPv6 UDP through TUN | echo round-trip | payload returned | PASS |
| Routing to TUN | `ip route get` names `vrtvpn0` | yes, v4 and v6 | PASS |
| Core bypass route | marked lookup uses `dummy0` | yes | PASS |
| Private-range direct | private destination reaches peer | "private destination stayed direct (LAN reachable)" | PASS |
| DNS hijack | stub query yields DoH through SOCKS | assertion passed | PASS |
| Domain split | DIRECT peer, TUNNEL proxy, BLOCK rejected | passed for `.ru`, `.su`, `.xn--p1ai` and exceptions | PASS |
| Foreign VPN present | refuse before creating rules | `an existing tunnel interface prevents safe VRT startup` | PASS |
| Core crash | client exits non-zero, state restored | PASS | PASS |
| Client crash | state restored | PASS | PASS |
| Daemon crash | state restored by `tun-recover` | PASS | PASS |
| Foreign nft table | preserved | `inet test_foreign` survives | PASS |
| Route/rule restore | identical to pre-connect | `ip rule` diff empty | PASS |

## D. Per-application split tunneling, real sockets (E1)

Command: `sudo test-split.sh /usr/bin/vrt /usr/lib/vrt-connect/cores/sing-box/1.14.6/sing-box`

Client processes are copies of the interpreter with distinct executable paths;
the Java case uses two installed JREs (17 and 21), which is the same shape as a
launcher-bundled Minecraft runtime.

| Case | Expected | Actual | Status |
| --- | --- | --- | --- |
| TUNNEL rule | traffic exits via SOCKS | "T" from the proxy | PASS |
| DIRECT rule | traffic reaches peer | directory listing | PASS |
| BLOCK rule | traffic rejected | no proxy/peer data | PASS |
| Include default | unlisted process direct | directory listing | PASS |
| IPv6 destination | rule covers IPv6 | "T" | PASS |
| Two instances | both follow the rule | both "T" | PASS |
| Restart (new PID) | rule still applies | "T" | PASS |
| Java, JRE A (TUNNEL) | through proxy | "T" | PASS |
| Java, JRE B (DIRECT) | peer | directory listing | PASS |
| Disconnect | rollback, table removed | restored, 0 tables | PASS |

PID reuse is structurally covered: rules match the executable path, never a
PID, and the restart case proves a new PID keeps the rule.

## E. DNS (E1)

Inside the namespace (`test-tun.py`, `test-split.py`):

| Case | Expected | Actual | Status |
| --- | --- | --- | --- |
| Stub resolver during tunnel | query redirected to core DoH | assertion passed | PASS |
| IPv4 query to external resolver | never leaves the uplink | tcpdump on uplink: 0 port-53 packets | PASS |
| IPv6 query to external resolver | never leaves the uplink | tcpdump on uplink: 0 packets | PASS |
| After disconnect | DNS flows again, no leftover block | 6 port-53 packets captured | PASS |

On the installed service in the VM's main network namespace
(`systemd-resolved` active, uplink `enp0s2`), with a local SOCKS fixture:

| Case | Expected | Actual | Status |
| --- | --- | --- | --- |
| Lookup before connect | resolves | `example.com` resolved | PASS |
| Direct query before connect | answer | 61 bytes from 1.1.1.1 | PASS |
| Lookup during tunnel | carried by the core only | `getent` failed (fixture cannot answer DoH) and **0 port-53 packets left the uplink** | PASS |
| Direct 1.1.1.1 during tunnel | blocked/redirected | timeout, no uplink packets | PASS |
| Upstream 10.0.2.3 during tunnel | blocked/redirected | timeout, no uplink packets | PASS |
| After disconnect | resolves, egress restored | resolved; 6 port-53 packets left; no `vrt_vpn` table | PASS |
| SSH during tunnel | blocked (strict egress) | SSH session dropped and recovered after disconnect | PASS |

Conntrack: existing UDP flows can outlive the redirect until their entry
expires; new lookups are correct immediately. Not separately measured.

Profile switching: reconnect cycles were exercised repeatedly (each test
scenario is a fresh session), but switching between two real remote profiles
was not, because no VPN server is available (see G).

## F. Kill switch

| Check | Expected | Actual | Status |
| --- | --- | --- | --- |
| UI exposure | must not be offered if unimplemented | no Settings toggle; config flag only | PASS |
| Behaviour with flag set | explicit refusal | `KillSwitchRequiresService` on connect | PASS |
| In-session leak protection | unmarked egress dropped | SSH and DNS blocked while tunnelled | PASS |
| Fail-closed after crash | — | **not implemented**: network is restored (fail-open) | NOT IMPLEMENTED |

A user-selectable fail-closed kill switch is not implemented on Linux and is not
advertised. The nft guard already drops every unmarked packet during a session;
on failure the daemon restores the network deliberately. A fail-closed mode
needs its own design (see `LINUX_ARCHITECTURE.md`).

## G. Ubuntu compatibility

| Case | Command | Expected | Actual | Status |
| --- | --- | --- | --- | --- |
| 24.04 install and run | full suite above | works | works | PASS |
| glibc floor | `objdump -T vrt \| grep GLIBC` | documented | max `GLIBC_2.39` (`pidfd_spawnp`, `pidfd_getpid`, weak) | PASS |
| 22.04 package install | `apt-get install ./…deb` | refused cleanly | `Depends: libc6 (>= 2.39) but 2.35` | PASS (refused) |
| 22.04 forced binary | `test-tun.sh` with the extracted binary | — | full TUN suite passed, but every run prints a loader warning | PARTIAL |
| 22.04 support claim | — | must not be claimed | not claimed; requires ≥ 24.04 | PASS |

The 22.04 run shows the network code itself works on nftables 1.0.2 after the
ownership fallback, but the released binary is built against glibc 2.39 and
prints `weak version 'GLIBC_2.39' not found` on 2.35. Supporting 22.04 would
require building releases on an older glibc; that is not done here.

## H. Upgrade and removal (E1)

| Case | Command | Expected | Actual | Status |
| --- | --- | --- | --- | --- |
| Upgrade 0.1.0~alpha.9 → 0.1.0~alpha.9.1 | `apt-get install ./new.deb` | upgrade, data kept | upgraded, config md5 unchanged, service active | PASS |
| Reinstall same version | `apt-get install --reinstall` | files replaced, data kept | PASS | PASS |
| Remove | `apt-get remove` | package files gone, data kept | unit/binary/cores removed; config kept | PASS |
| Purge | `apt-get purge` | no package files | removed; user data kept | PASS |
| System group after purge | — | — | `vrtvpn` remains by design | NOTE |
| Reinstall after purge | `apt-get install ./…deb` | enabled, active, profile intact | PASS | PASS |
| Service state on upgrade | preserved | stays `enabled`/`active` | PASS | PASS |

## I. Not executed

| Item | Reason | Status |
| --- | --- | --- |
| Connection to a real VPN provider | no test server, credentials or subscription were available | BLOCKED |
| Real DoH answers through a real proxy | fixture SOCKS cannot complete TLS to 1.1.1.1 | BLOCKED |
| Hot profile switch between two remote servers | depends on real servers | BLOCKED |
| Windows runtime behaviour | no Windows host; only cross-compilation | BLOCKED |
| Long-running stability (> minutes), reconnect storms | out of scope for this pass | NOT RUN |
| IPv6 uplink end-to-end | the VMs have no global IPv6 | PARTIAL |
| Other distributions (Debian, Fedora) | not tested | NOT RUN |

## Conclusion

The privileged Linux path is now verified on a real Ubuntu 24.04 installation:
TUN creation, IPv4/IPv6 TCP and UDP, MTU from the profile, policy routing,
nftables isolation, DNS redirection with zero port-53 egress, per-application
DIRECT/TUNNEL/BLOCK with real processes (including Java), LAN reachability,
rollback after client, core and daemon failures, systemd restart, upgrade and
removal.

Remaining gaps are explicit: no real VPN provider was contacted, the kill
switch is not offered, and 22.04 is not supported despite working when forced.
The Linux Edition is **not** certified end-to-end against a live VPN service.
