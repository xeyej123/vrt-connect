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
root capability set and cannot write to user homes.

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
   foreign table is read, flushed or replaced.
3. sing-box is started with the generated config on stdin
   (`sing-box run -c stdin`), `auto_route: false`, `strict_route: false`,
   `stack: gvisor`, interface `vrtvpn0`, and `default_mark 0x565254`.
4. Default routes for IPv4/IPv6 are added to table `42199`; policy rules with
   preference 109 send unmarked traffic there. `check_routes` proves the kernel
   selects the TUN for a probe address before `Ready` is sent.
5. A `select!` loop waits for the client to send `1` (disconnect), checks the
   core every 2 s, and re-checks the routes. Any failure tears down the core and
   restores the network.

## Rollback

`recover()` (also `vrt tun-recover`, called from `ExecStopPost`) only removes
resources that carry VRT's identity:

- the `inet vrt_vpn` table, and only if its comment is the VRT owner string;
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

`include_children` (ancestry matching) is rejected on both platforms because
sing-box exposes no ancestry predicate. `vrt apps` and the TUI picker now read
the Linux process table directly and never block the UI (enumeration runs on a
blocking thread).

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
| Kill switch | Windows service | Rejected (not implemented) |
