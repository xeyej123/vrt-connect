# VRT Connect — Linux test report

Date: 2026-12-13. Host: Ubuntu 26.10 (kernel `7.3.0-15-generic`, x86_64,
glibc 2.41, systemd present). The account is an unprivileged user (`uid 1000`);
`sudo` requires an interactive password and unprivileged user namespaces are
blocked by AppArmor (`kernel.apparmor_restrict_unprivileged_userns=1`). This
bounds what could be executed. Nothing below is inferred from compilation.

## Executed and passing

| Check | Command | Result |
| --- | --- | --- |
| Workspace build | `cargo check --workspace --all-targets` | pass |
| Formatting | `cargo fmt --all -- --check` | pass |
| Lints | `cargo clippy --workspace --all-targets` | pass (2 pre-existing manifest warnings: `embed-resource`, `tracing` unused deps) |
| Tests | `cargo test --workspace` | **222 passed, 0 failed, 1 ignored** |
| Windows compatibility | `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` | pass (mingw-w64 GCC 16) |
| Debian package | `scripts/linux/package-debian.sh --skip-build` | built `dist/vrt-connect_0.1.0~alpha.9_amd64.deb` (32 MiB compressed, 132 MiB installed) |
| Package layout | `dpkg-deb --info/--contents` | control, maintainer scripts, unit, sysusers, cores + Xray geodata, desktop entry, icon, docs |
| TUI smoke | `script -qec 'vrt --data-dir …'` | renders Dashboard, quits cleanly with `q`, exit 0 |
| Diagnostics | `vrt doctor` | real PASS/FAIL/WARN, exit 1 when issues exist |
| Process discovery | `vrt apps --json` | 213 processes, 162 with resolved paths |
| JRE-hosted process | `rmiregistry` then `vrt apps --json` | discovered `/usr/lib/jvm/java-25-openjdk-amd64/bin/rmiregistry` (PID, PPID, canonical path); absent after exit |
| Split config validation | `vrt import` + `vrt check-split 1` | `{"config_valid": true, "rules": 1}` against sing-box 1.14.6 |
| Daemon config | `cargo test -p vrt-core daemon_config_passes_the_core_checker` | daemon's post-processed config accepted by sing-box |
| Xray proxy lifecycle | `cargo test -p vrt-core --test lifecycle` | pass with real Xray 26.11.9 |
| Firewall isolation | `firewall_rules_are_namespaced_and_never_flush_foreign_tables` | pass |
| Minecraft path model | `minecraft_launchers_are_distinguished_by_their_jre` | pass |

### Defects found and fixed during testing

1. **`vrt apps` always failed on Linux.** It called the Windows-only process
   enumerator and returned `CreateToolhelp32Snapshot failed: code 120`. Fixed by
   a real `/proc` implementation; the TUI and CLI now share one API.
2. **Linux application rules were rejected.** Path validation demanded a
   Windows drive letter, so any Linux path failed. Split compilation is now
   platform-aware (absolute POSIX paths, case-sensitive, symlinks resolved).
3. **The TUN daemon refused every per-app rule** (`Active::connect` rejected
   any enabled rule, non-IPv6, or non-default settings). The protocol now
   carries split mode/rules/IPv6, and the daemon validates and compiles them.
4. **Xray 26.11.9 refused to start** without `geoip.dat`/`geosite.dat`: the
   generated routing references `geoip:private`/`geoip:ru`. The package now
   ships both files; the lifecycle test reproduces the failure without them.
5. **No user was ever added to `vrtvpn`.** The group was created and the service
   enabled, but membership was missing — exactly the reported defect. The
   installer now adds `$SUDO_USER`/`logname` and the diagnosis explains the
   re-login requirement.
6. **`vrt doctor` reported a stopped service as "not installed"** because
   `systemctl is-active` exits non-zero for `inactive`. Fixed with a probe that
   reads stdout regardless of exit status.
7. **`vrt doctor` could not see workspace cores**, disagreeing with the client.
   It now uses the same `CoreManager::discover` order.
8. **`vrt routes` was advertised on Linux** although it is Windows-only. Hidden
   with `cfg(windows)`.
9. **The TUI advertised the Windows tray on Linux.** The hint is now
   Windows-only.
10. **Packaging could not be produced** — there was no DEB recipe. Added a
    rootless `dpkg-deb` builder.
11. **Two config-gen tests hard-coded `C:\…` paths** and failed on Linux after
    the split fix. They now use a per-platform test path.
12. **`discovery_finds_dev_cores` failed without downloaded cores.** It now
    skips with a message when `cores/` is absent and still asserts when present.

## Not executed (and why)

| Check | Reason |
| --- | --- |
| `dpkg -i` install, upgrade, removal | needs root; `sudo` requires an interactive password |
| systemd start/stop/watchdog/crash rollback | needs root to install and control the unit |
| Real TUN creation, nftables rules, policy routes | needs `CAP_NET_ADMIN`; unprivileged netns is blocked by AppArmor |
| `scripts/linux/test-tun.sh` | requires `unshare -Urnm`, unavailable on this host |
| DNS leak measurement with real lookups | depends on the privileged TUN path |
| Traffic through a real VPN server | no test servers/profiles, and no privileged net path |
| Full live Minecraft/JVM rule | the image ships a JRE whose source launcher cannot compile (`release version N not supported`); a JRE-hosted process was verified instead, and the historical paths are covered by unit tests |
| Clean-VM install/upgrade/uninstall | no root and no second VM |
| Windows runtime behaviour | only cross-compilation was possible (no Windows host) |

These are covered by CI jobs (`.github/workflows/linux.yml`: unit/lint, package,
TUN network-namespace test; `windows.yml`: native build/test) that were written
but **not run here** — GitHub Actions cannot be executed in this environment.

## Interpretation

- The shared logic, the Linux backend, the IPC protocol, config generation,
  split-rule compilation, process discovery and packaging are verified by build,
  unit tests and real core binaries.
- The privileged data path (TUN, nftables, routes, DNS redirect, systemd
  lifecycle) is implemented and unit-checked at the level of generated rules
  and configs, but it has **not** been proven end-to-end on a running tunnel in
  this environment. It must be validated on a VM with root before release.
- Windows Edition still compiles for `x86_64-pc-windows-gnu`; runtime behaviour
  was not exercised.
