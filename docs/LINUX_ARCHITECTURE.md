# VRT Connect — Linux architecture

Linux and Windows are one product. Everything that is not an operating-system
call is shared: profiles, subscriptions, routing model, split rules, themes,
localisation, configuration storage and the TUI. Only the privileged network
path differs.

```
┌──────────────────────────── unprivileged user ────────────────────────────┐
│  vrt (TUI)                                                                 │
│    ├── crates/vrt-tui          Ratatui screens, input, themes              │
│    ├── crates/vrt-subscriptions profiles and subscriptions                 │
│    └── crates/vrt-core         config_gen, split compiler, metrics         │
│                  │                                                         │
│                  │  Unix socket  /run/vrt-tunnel/control.sock (0660)       │
│                  │  root:vrtvpn, caller must belong to vrtvpn              │
└──────────────────┼─────────────────────────────────────────────────────────┘
                   │  length-prefixed JSON, version 3
┌──────────────────▼───────────────── root ─────────────────────────────────┐
│  vrt-tunnel.service (Type=notify, CAP_NET_ADMIN only)                      │
│    linux/tunnel.rs                                                         │
│      preflight → guard (nftables) → sing-box (stdin config)                │
│      → routes/rules → READY → watchdog loop → rollback                     │
│                                                                            │
│  nftables: table inet vrt_vpn (owned, comment-tagged)                      │
│  routes:   table 42199, rule pref 109, fwmark 0x565254                     │
│  DNS:      output dport 53 → 19053 → sing-box DoH via proxy                │
└────────────────────────────────────────────────────────────────────────────┘
```

## Privilege split

The TUI never runs as root. It opens the Unix socket, sends the profile and
settings, and receives a `Ready { index, pid, secret }`. The daemon verifies
`SO_PEERCRED` on connect (`Active::connect`) and the client verifies that the
peer is uid 0. The socket lives in `/run/vrt-tunnel` (`RuntimeDirectory`,
mode 0750) and is `0660 root:vrtvpn`; group membership is the authorisation.

The unit restricts the daemon to `CAP_NET_ADMIN`, `NoNewPrivileges`,
`ProtectSystem=strict`, `ProtectHome`, `DevicePolicy=closed` with
`/dev/net/tun` (plus `/dev/null`, `/dev/urandom`). It never receives a full
root capability set and cannot write to user homes. `Restart=on-failure`
brings the daemon back after a crash (with a 60 s / 5 start limit), while
`ExecStopPost=vrt tun-recover` restores the network before every restart. A
package upgrade reloads systemd and restarts an active daemon so the new
binary is used; a service the administrator stopped or disabled stays that
way.

## IPC protocol

```
Request  { version: 3, profile, mtu, ipv6, split_mode, split_rules, domain_routing }
Reply    = Ready { index, pid, secret } | Rejected | Stopped
```

Frames are a `u32` big-endian length followed by JSON, capped at 128 KiB. The
Clash API secret is generated per connection from
`/proc/sys/kernel/random/uuid` and never written to disk. The daemon handles one
tunnel at a time; a second connect is rejected rather than racing.

## Network path

1. `preflight` refuses to start if an existing `tun`, `wireguard`, `xfrm`,
   `vti`/`vti6` interface is up, or if the VRT policy-routing identifiers are
   already in use. It does not delete anything.
2. `guard` creates **one** private nftables table `inet vrt_vpn` with an owner
   comment. Output is dropped except: loopback, the TUN interface, marked
   sockets (the core's own uplink), and neighbour/router ICMPv6. TCP/UDP
   destination port 53 is redirected to the core's local DNS listener. No
   foreign table is read, flushed or replaced. Private ranges keep the
   generator's DIRECT exception, so LAN and other local networks stay reachable
   by default. The Windows-only **Bypass Local Network** setting is not shown
   on Linux: the behavior it controls is always on, and Linux has no adapter
   catalog to disable it.
3. sing-box is started with the generated config on stdin
   (`sing-box run -c stdin`), `auto_route: false`, `strict_route: false`,
   `stack: gvisor`, interface `vrtvpn0`, and `default_mark 0x565254`. The
   daemon uses the configured engine path when it exists and otherwise picks
   the highest packaged version under
   `/usr/lib/vrt-connect/cores/sing-box/`, so a core upgrade does not require
   editing the unit.
4. Default routes for IPv4 and, when IPv6 is enabled, IPv6 are added to table
   `42199`; policy rules with preference 109 send unmarked traffic there.
   `check_routes` proves the kernel selects the TUN for a probe address before
   `Ready` is sent. With IPv6 disabled the daemon installs no IPv6 route or
   policy rule; the guard still drops unmarked IPv6 output, so it cannot leak
   around an IPv4-only tunnel.
5. A `select!` loop waits for the client to send `1` (disconnect), checks the
   core every 2 s, and re-checks the routes. Any failure tears down the core and
   restores the network.

## Rollback

`recover()` (also `vrt tun-recover`, called from `ExecStopPost`) only removes
resources that carry VRT's identity:

- the `inet vrt_vpn` table, and only if its comment is the VRT owner string
  (read from JSON, or from the text listing when nftables omits table comments
  from JSON, as it does before 1.0.9);
- policy rules with pref 109, table 42199, mark 0 and a VRT source;
- detached IPv6 rules that point at `vrtvpn0` and table 42200;
- it refuses to roll back while `vrtvpn0` is still open.

It never touches unrelated routes or tables. This is the same function used by
systemd after a crash, so a killed daemon still restores the network.

## DNS

All port-53 traffic is redirected to `127.0.0.1:19053` / `[::1]:19053`, which
are direct inbounds in the core that hijack DNS. Normal lookups are answered by
DoH (`1.1.1.1`) through the proxy outbound; the VPN endpoint itself is resolved
directly. When domain routing is enabled, the direct resolver is used only for
bootstrap and the policy resolver answers application queries.

Measured on a real 24.04 install with `systemd-resolved`: during a session the
uplink saw **zero** port-53 packets while queries to `1.1.1.1` and to the
resolver's own upstream timed out; after disconnect lookups resolved again and
packets flowed. DNS settings are never rewritten, so there is nothing to
restore.

Known limitation: conntrack entries for DNS sockets that were already open can
outlive the redirect for their timeout. New lookups are correct immediately;
existing UDP flows may persist briefly after Disconnect.

## Per-application split tunneling

The rule model is the shared one (`SplitRule { path, action, enabled,
include_children, label }`), compiled by `crates/vrt-core/src/split.rs` into
sing-box `route.rules` with `process_path_regex` on `tun-in`.

- Linux paths are absolute POSIX paths and are **case-sensitive**; Windows
  keeps case-insensitive matching and its `C:\...\.exe` validation.
- On Linux the rule path is canonicalised, so a rule added for `/usr/bin/java`
  matches `/proc/<pid>/exe` even when the binary is a symlink.
- The kernel's ` (deleted)` suffix is stripped so rules survive a package
  upgrade of the matched binary.
- sing-box resolves the owning process with netlink `SOCK_DIAG` plus a
  `/proc/<pid>/fd` scan, so this works for TCP and UDP through the TUN without
  any VRT-side packet inspection.

### Native application picker

`A` on the Split page opens the installed-application catalog
(`crates/vrt-core/src/linux/apps.rs`) instead of the Windows file browser.
It reads desktop entries from `XDG_DATA_DIRS`, the user data directory, the
Flatpak export directories and `/var/lib/snapd/desktop/applications`. `F`
still opens the filesystem picker (mode-bit executables only) and `P` lists
live `/proc` processes.

The catalog resolves the actual `Exec=` target rather than treating the
desktop entry as the executable:

- symlinks are canonicalised to the target the kernel reports;
- `/usr/bin/env`, argument prefixes and simple `#!/bin/sh` wrappers that
  `exec` an application binary are followed;
- APT-provided desktop entries are the ordinary system entries; CLI-only
  programs remain selectable through Files or Processes;
- Flatpak entries use the deployment metadata (`command=`) and report the
  sandbox path (`/app/bin/<command>`) that the host sees in
  `/proc/<pid>/exe`. A file selected inside `/var/lib/flatpak/app/<id>/…/files`
  is mapped back to the same `/app/...` path instead of a deployment-hash path
  that would never match;
- Snap entries use `meta/snap.yaml`, expand `$SNAP`, and follow launcher
  scripts. Revisions are stored as `/snap/<name>/current/...`; the compiler
  emits `[0-9]+` in place of the revision so a snap refresh keeps the rule
  valid. The `/snap/bin/<app>` launcher (including a symlink to it picked in
  Files) is recognised before `canonicalize()` would follow it to
  `/usr/lib/snapd/snapd`; `<snap>.<app>` names select the declared app rather
  than silently falling back to the snap's default app.

A running Flatpak or Snap process is identified by its cgroup
(`app-flatpak-<id>-*.scope`, `snap.<instance>.*.scope`). The cgroup scope can
also contain `bwrap`, `xdg-dbus-proxy` and other helpers, so a live process is
used as evidence only when it matches the declared command exactly, or when the
launcher itself cannot be reduced to one executable. A helper never replaces
the application's declared binary.

Launchers that cannot be reduced to one application-specific executable are
shown as `NeedsRunning`; the picker refuses to add a rule and asks the user to
start the application and pick its live process. This covers shell wrappers
that start a shared interpreter (`python3 main.py`, `sh -c ...`,
`java -jar ...`), command-substitution launchers and Flatpak/Snap applications
that are not installed or whose command is generated at runtime. If two
Flatpak applications expose the same sandbox path, both rows are marked
`Ambiguous` because one rule cannot distinguish them.

`include_children` (ancestry matching) is rejected on both platforms because
sing-box exposes no ancestry predicate. The process list and application
catalog run on blocking threads and never stall the UI.

The behaviour is covered by `scripts/linux/test-split.sh`: real DIRECT, TUNNEL
and BLOCK sockets, the Include default, IPv6 destinations, two instances of one
application, restart with a new PID, and two separate JREs (the Minecraft
launcher shape).

## Diagnostics

`vrt doctor` is read-only. It reports the VRT and glibc versions, the
distribution and kernel, systemd, the service, the `vrtvpn` group and
membership, the socket and its permissions, TUN, nftables, both cores, the DNS
backend plus `systemd-resolved` and `NetworkManager`, IPv4/IPv6, routes,
process discovery and the split backend. Every failing check carries a safe fix
and the requirements that fix needs (`root`, `re-login`, `service restart`).
It never prints profile secrets, and exits non-zero when a check fails.

## Kill switch

There is no user-selectable kill switch on Linux, and the setting is not shown
in the interface. If `kill_switch` is set in `config.json`, connection is
refused with an explicit error instead of silently ignoring it.

What exists today:

- **During a session** the nftables guard is fail-closed: every unmarked packet
  that is not loopback, the TUN, or the core's own uplink is dropped. Verified
  on 24.04: SSH and all port-53 traffic were blocked while the tunnel was up.
- **On failure** the daemon and `ExecStopPost` restore the network, so the
  result is fail-open. This is deliberate: a crashed daemon must not leave a
  user without network.

A real fail-closed mode needs a design that cannot lock the machine out: a
persisted "engaged" marker, DHCP/DNS and loopback exceptions, a documented
recovery command (`vrt tun-recover`), and a client-visible state. It is not
implemented and must not be advertised until it is.

## Where the editions differ

| Concern | Windows | Linux |
| --- | --- | --- |
| Datapath | Wintun + WFP service | TUN + nftables + policy routing |
| Service | Windows Service (`vrt tun-service`) | systemd `vrt-tunnel.service` |
| Transport to service | Authenticated named pipe | Unix socket + `SO_PEERCRED` |
| DNS guard | WFP-based | nftables redirect to core DoH |
| Split matching | WFP + process path | sing-box `process_path` |
| Scoped routes | Supported (`--route`) | Not supported (whole system) |
| Xray TUN | Not used | Not supported; sing-box only |
| Kill switch | Windows service | Not implemented; not exposed (in-session drop only) |
| Notification area | Native tray icon | Not present; not started outside Windows |
