# Bypass Local Network

Settings → **Bypass Local Network** (On/Off, saved with the other settings). The Settings page lists the detected local networks above the table: interface type (Ethernet or Wi-Fi), the interface name, the host address and the connected subnet in CIDR form.

## What it does

When On, traffic to devices on the networks that are actually connected to an active Ethernet or Wi-Fi adapter bypasses the VPN. Everything else keeps using the VPN, including private ranges that are not connected to this machine.

Detection reads the live Windows adapter table (`GetAdaptersAddresses`) at connection time and again while the tunnel runs. The prefix length comes from Windows, so nothing is hard-coded to `192.168.1.0/24`. Detection is read-only and changes no routes, DNS, adapters or services.

Only adapters that are up and typed Ethernet or Wi-Fi are used. Tunnel adapters, including Wintun and other VPN clients such as AmneziaWG or Quattro VPN, are excluded. Loopback and Bluetooth are excluded.

## Routing rules

sing-box TUN, generated in `vrt-core::config_gen`:

| Order | Rule | Action |
|---|---|---|
| 1 | Sniff, DNS hijack, loop guard for the VPN server | unchanged |
| 2 | Per-application rules (sing-box TUN) | unchanged |
| 3 | Bypass Russian Domains exceptions and RU suffixes | unchanged |
| 4 | Connected subnets of each interface, `ip_cidr` | `lan-N` (DIRECT bound to that interface) |
| 5 | `127.0.0.0/8`, `169.254.0.0/16`, `224.0.0.0/24`, `239.255.255.250/32`, `255.255.255.255/32`, `::1/128`, `fe80::/10`, `ff02::/16` | `direct` |
| 6 | Remaining traffic | `proxy` (VPN) |

When On, the blanket `ip_is_private` rule is removed. A private address that is not connected to this machine goes through the VPN. Each interface gets its own `direct` outbound with `bind_interface`. Without this, a LAN on a second adapter would be reached through the default interface.

Xray (proxy-only, no TUN): the `geoip:private` rule is replaced by the same fixed ranges plus the detected subnets. Xray relies on normal Windows routing for the outbound interface.

When On and a physical adapter has a DNS server inside its subnet, sing-box adds `dns-lan` (UDP to that resolver, detour to the interface's `lan-N`) and sends `local`, `lan` and `home.arpa` queries there. Other queries keep the VPN resolver.

When Off, generated configurations are unchanged. The legacy `ip_is_private → direct` rule stays, so all RFC1918 traffic is still direct.

Application and domain rules always come before the LAN rules, so an explicit TUNNEL or BLOCK still wins over the local bypass.

## IPv4, IPv6 and interface changes

- IPv4: the connected subnet, such as `192.168.1.0/24` or `10.20.0.0/16`. Prefixes shorter than `/8` are ignored.
- IPv6: connected prefixes, ULA (`fd00::/8`) included when it is actually connected. The ULA range is not bypassed blanket-style. Link-local (`fe80::/10`) and multicast are bypassed by the fixed rule.
- Privacy addresses that rotate inside one prefix do not restart the tunnel.
- Any change of the connected subnets, or of the LAN resolver of a subnet, ends the tunnel session. The session is not rebuilt in place. A stale rule would send a non-local address outside the VPN, or send `.local` queries to the wrong resolver. Reconnect to apply the new state. Automatic reconnect is not implemented.

## Audit of local-device discovery (second pass)

Found and fixed in this pass:

1. **Virtual adapters counted as LANs.** Hyper-V, VirtualBox and WSL switches report as Ethernet, so their subnets were treated as local. Detection now requires Windows `HardwareInterface` (read with `GetIfEntry2`, fail-closed). Verified on this machine: `Ethernet` (Realtek) is hardware; `quattro-tun` (sing-tun) and the Bluetooth PAN are not.
2. **`.local` and router names went to the VPN resolver.** Application DNS goes to the TUN DNS address, and sing-box hijacks it. Local suffixes (`local`, `lan`, `home.arpa`) now resolve through the LAN resolver. That resolver is a DNS server of a physical adapter that lies inside a connected subnet, and it is reached by the `lan-N` outbound of its own interface. Verified: the live Ethernet adapter reports resolver `192.168.1.1`.
3. **IPv6 site-local multicast was not bypassed.** `ff05::/16` (IPv6 SSDP and WS-Discovery) now goes DIRECT.
4. **Subnet change could leave a stale LAN resolver.** The scope comparison now includes resolvers. Any change restarts the session.

Found, not fixed:

5. **Direct app queries to the LAN resolver were blocked by DnsGuard.** Now fixed with WFP permit filters; see the next section.

6. **Multicast egress is ambiguous on machines with other VPN clients.** `224.0.0.0/4` and `ff00::/8` exist on every interface with the same metric, including another VPN's TUN. Windows picks the egress for mDNS and SSDP from that set. VRT does not touch those routes. The result is a manual check, not a claim.
7. **Restart drops the VPN.** The session is restarted instead of being rebuilt in place. Sing-box owns the Wintun adapter, so a core restart destroys the adapter and its routes. An in-place reload would require the service to keep the adapter across core restarts. Not implemented.

## WFP permit for local DNS (third pass)

While the full TUN is active, `DnsGuard` installs four block filters (TCP and UDP port 53, both ALE connect layers, on any next hop that is not the VRT TUN). The core itself is exempt, so sing-box can reach `dns-lan`. Before this pass, an application querying the router directly was dropped.

With Bypass Local Network on, the guard additionally installs permit filters, computed inside the same dynamic session and the same sublayer:

- one TCP and one UDP filter per detected LAN resolver (a resolver only qualifies if it is a DNS server of a physical adapter and lies inside one of its connected subnets);
- conditions: exact remote address (`FWP_BYTE_ARRAY16_TYPE`, v4 as v4-mapped), remote port 53, protocol 6 or 17, correct ALE connect layer per family;
- action `FWP_ACTION_PERMIT`, filter weight `2^61` set as `FWP_UINT64`. The block filters use `FWP_EMPTY`, which BFE auto-assigns from `[0, 2^60)` (Filter Weight Assignment, Microsoft Learn), so a permit is evaluated before any block inside the VRT sublayer. Ordering among equal weights is unspecified, so no other VRT filter uses this weight. An earlier draft used weight 1 above "block weight 0" — wrong, because the blocks are auto-weighted, not zero; corrected in the alpha.8 audit.
- IPv4 conditions use `FWP_UINT32` in host order and the v4 layer; IPv6 uses `FWP_BYTE_ARRAY16_TYPE` (network-order octets) and the v6 layer, as documented for `FWPM_CONDITION_IP_REMOTE_ADDRESS`. A `FWP_BYTE_ARRAY16` v4-mapped value is not valid for a pure IPv4 condition, so the v4-mapped form was dropped in the alpha.8 audit.
- Cross-sublayer arbitration (Filter Arbitration): a normal PERMIT is soft and "Block overrides Permit". VRT permits can therefore never bypass a third-party filter, including Quattro's; a third-party block to a LAN resolver keeps winning and the fail-closed guard behavior is preserved.
- capped at 16 resolvers; exceeding the cap fails the session closed rather than permitting a truncated list;
- loopback, link-local, multicast, unspecified and broadcast addresses can never enter the permit plan (re-validated in the planner, independently of detection).

Lifecycle:

- Install: in one WFP transaction with the block filters, during session start. A failure there aborts the session, and the dynamic session removes any partially created objects.
- Removal: the session uses `FWPM_SESSION_FLAG_DYNAMIC`, so closing the handle (normal stop, session restart, crash, service exit) deletes both the blocks and the permits. Nothing persistent is written.
- LAN change: a scope change ends the session (routes, guard and permits roll back together), and the reconnect installs the new set. Permits and the sing-box `dns-lan` server can therefore never disagree.
- Quattro VPN: VRT filters live only in the VRT dynamic session and one VRT sublayer. No other provider's sublayer, filter, callout or classification is enumerated or modified.

`vrt-cli/tests/wintun.rs` counts four guard filters with the bypass off (unchanged). With the bypass on and resolvers detected, expect 4 + 2 × resolvers.

## Multicast and mDNS

- Bypassed by the fixed rules when they reach the TUN: `224.0.0.0/24` (mDNS `224.0.0.251`, LLMNR), `239.255.255.250` (SSDP), `ff02::/16`, `ff05::/16`.
- Windows normally keeps multicast on the physical interface, because its `224.0.0.0/4` route is more specific than the TUN's `/1` routes. So these packets usually never reach sing-box. Whether that holds for every application is a manual check.
- Name resolution for `.local` depends on whether Windows uses unicast DNS or its own mDNS client. The LAN resolver rule covers unicast DNS only. Whether a `.local` name resolves through mDNS when the VPN is active is not verified.

## Network change proposal (not implemented)

A safe in-place update would need the service to keep the Wintun adapter and its routes while sing-box restarts, and the DNS guard to stay active across the restart. Until then, the safe path is a controlled reconnect: the service reports a dedicated reason, the client reconnects after a short delay, and the tunnel is not left half-configured. This needs an explicit reason in the service protocol before it can be built.

## Compatibility

- The TUN request carries `bypass_local_network`. The service returns `local_bypass: true` in `TunnelReady` only after it applied the bypass. The client checks that flag. If an older installed service ignores the field, the client stops the session with an explicit error: "update the service". It never runs silently without the bypass.
- Settings written by older versions load with the bypass Off.

## DNS and limits

- A LAN hostname such as `nas.local` is resolved by `dns-lan` (the LAN resolver of a physical adapter) when the suffix is `local`, `lan` or `home.arpa`. Names outside those suffixes still resolve through the VPN. Direct port-53 queries from applications to a detected LAN resolver are permitted by WFP; every other port-53 destination outside the TUN stays blocked.
- Multicast and broadcast discovery (mDNS, SSDP) uses the default interface. On a multi-adapter machine, discovery on a non-default NIC is best effort.
- Hyper-V virtual switches show as Ethernet adapters. Their subnets are treated as local networks.
- Routes are not modified. The bypass depends on the connected routes Windows already installs and on sing-box rules, so no route cleanup is needed on disconnect.

## Verification

Automated (`cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`):

- Subnet derivation: IPv4 and IPv6 prefixes, ULA versus global IPv6, privacy-address rotation, link-local, loopback, multicast and unspecified addresses ignored, two simultaneous interfaces, invalid prefixes.
- Physical adapter filter: software switches, tunnels and Bluetooth are excluded; an adapter record without the new flag is not a LAN. A live test requires a hardware NIC to be detected with a subnet.
- LAN resolver: only DNS servers inside a connected subnet are used; the IPv4 resolver is preferred; a change of resolver or subnet invalidates the baked scope.
- DNS and multicast config: `dns-lan` detour and suffix rule are emitted only with a LAN resolver; `ff05::/16` and `224.0.0.0/24` are DIRECT.
- Config generation: Off is byte-identical to the legacy config. On removes `ip_is_private`, binds each subnet to its interface, keeps application and domain priority, and Xray gets the explicit list.
- `sing-box check` accepts a generated On configuration with IPv4 and IPv6 subnets.
- Live detection on the development machine: `Ethernet 192.168.1.104/24 → 192.168.1.0/24`. `quattro-tun`, Bluetooth, loopback and link-local addresses were excluded.
- Service protocol: an old `TunnelReady` without `local_bypass` decodes as Off. The new request field round-trips.
- WFP permit planner (pure, mock layer): empty and invalid resolvers produce no permit; one UDP and one TCP spec per resolver on the correct family layer; deduplication and deterministic order; the 16-resolver cap fails closed; canonical v4-mapped encoding. A cross-family regression test covers the mask underflow found by the plan test.
- Full-chain test: live-shape LAN detection with IPv4 and IPv6 resolvers produces exactly the four permit specs the guard installs.
- TUI: the toggle persists across reload, and the Settings page shows the detected interfaces, host address and CIDR.

Manual, in a maintenance window or a VM. Not run during development: the VPN was active and routes, DNS and services must not change during development.

1. Router web UI (`192.168.1.1`) reachable with the VPN connected, On.
2. NAS and local servers reachable, On.
3. SSH and RDP to a LAN host, On.
4. Regular internet through the VPN, On (`ipconfig /all`, the VPN exit IP).
5. IPv4 and IPv6 reachability, On.
6. Wi-Fi to Ethernet switch: the tunnel reports the change and reconnects with the new subnets.
7. DHCP address change: same as 6.
8. Disconnect and reconnect the VPN: the routing table returns to the pre-connect state (`route print`).
9. Bypass Russian Domains together with the bypass: no conflicts, domain rules still win.
10. DNS leak check (for example, a DNS leak test site) and routing leak check (`Find-NetRoute` for public and LAN destinations).
11. WFP permit lifecycle in the isolated VM: with the bypass on, `active_objects()` (see `vrt-cli/tests/wintun.rs`) reports 4 + 2 × resolvers named filters while connected and 0 after stop and after a forced service kill. Query a LAN resolver directly from a test process (port 53 permitted) and a public resolver (blocked).
