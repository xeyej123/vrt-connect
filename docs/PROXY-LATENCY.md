# Proxy Latency Check

VRT measures two different things and shows them in two columns.

| Column | What it is | Source |
| --- | --- | --- |
| TCP latency | Time to establish a TCP socket to the server address | `vrt-core::latency::probe_tcp_state` |
| Proxy latency | Time of a real HTTP/HTTPS request through the profile | `vrt-core::probe` |
| UDP latency | Round trip of one DNS query relayed by the same proxy | `vrt-core::probe` |

A TCP result is never substituted for a proxy result, and no number is produced
without a measurement. A profile that does not answer is labelled `Timeout`
(silent) or `Unavailable` (refused, rejected, no core, insecure profile).

## How a check runs

`Prober::run` takes a list of profiles and starts at most one core process per
batch of 12 profiles:

1. Ephemeral loopback ports are reserved by binding and releasing listeners.
2. A batch config is generated. Every profile gets its own SOCKS inbound
   (`127.0.0.1:<port>`) and its own outbound, and a route rule pins that inbound
   to that outbound. `route.final` is `block`, so an unmapped connection cannot
   leak anywhere.
3. The config is written to the core over stdin. Profile credentials never touch
   the disk. Logging and the cache file are disabled.
4. The core binds `127.0.0.1` only. No TUN inbound, no system proxy change, no
   route and no DNS change is made, so a check is safe with a VPN session active.
5. The probe core binds its own connections to the physical uplink interface
   (`route.default_interface`, the same adapter the TUN path resolves). Without
   it an already running system-wide tunnel would capture the probe's own server
   connections and measure a tunnel inside a tunnel. Profile hostnames are
   resolved over `https://1.1.1.1/dns-query` on that interface: an active tunnel
   DNS guard blocks direct UDP port 53, which would otherwise report
   `Unavailable` for every domain-based server exactly while a VPN is connected.
6. Proxy latency is the fastest successful request of up to two attempts. The
   connection pool is disabled, so every attempt includes a fresh handshake.
   HTTP status is recorded. UDP is checked only after a successful HTTP answer.
7. The core is stopped and its exit confirmed before the next batch starts.

The core is selected with the same `select_core` rules as a real connection, so
a profile is measured through the core that would carry it. Hysteria2, TUIC and
WireGuard require sing-box; Xray reports them as unsupported and they are routed
to sing-box.

## UDP round trip

`udp_probe` opens a SOCKS5 UDP ASSOCIATE on the profile's inbound, sends one DNS
query for the checked hostname to the resolver (default `1.1.1.1:53`) through the
tunnel, and measures the time to the matching answer. Only the transaction id and
the response bit are validated. A path that does not relay UDP reports no value
rather than a TCP number.

## Settings

| Setting | Default | Bounds |
| --- | --- | --- |
| Check URL | `https://www.gstatic.com/generate_204` | absolute http(s) URL with a host |
| Check timeout (ms) | 5000 | 1000..30000 |
| Check parallelism | 8 | 1..16 |
| Proxy latency check | on | - |
| UDP latency check | on | - |
| Cache lifetime | 900 s | 30..86400 |

An invalid stored URL falls back to the built-in target and the client says so in
the log. Values outside the bounds are rejected by the editor and clamped by
`ProbeConfig::from_settings`.

## Cache

Results are stored in `%LOCALAPPDATA%\VRT\VRTConnect\data\cache\latency.json`
(schema-versioned, atomic write, no credentials and no server addresses - only
profile hash keys and numbers). Each column keeps its own timestamp, so a failed
recheck cannot make an old measurement look fresh. The file is pruned to the
newest 512 entries and dropped after 7 days.

## Auto Server Select

`auto_select::select` prefers proxy latency. Candidates whose cached proxy value
is inside the lifetime are not re-probed; the rest are measured in one batch. If
no candidate has any proxy value, the selection falls back to TCP connect time
and is labelled `TCP` in the connection line, with a warning in the log.

## CLI

```
vrt check                  # every stored profile
vrt check 3 7              # profile numbers from `vrt profiles`
vrt check --url https://example.com/probe --timeout 4000 --parallel 6
vrt check --fresh          # ignore the cache
vrt --json check 3         # redacted JSON: numbers, state, HTTP status
```

## Limits

- A check spawns a core process; the first batch costs roughly a process start
  and about 15 MB while it runs.
- Proxy latency includes TLS and HTTP handshakes, so it is higher than a TCP
  ping by design. It is the number that reflects the user-visible path.
- The UDP leg needs a DNS-capable relay. Providers that drop UDP report no value.
- On a host with an active VPN stack a refused loopback connect can take about
  two seconds to surface, so a timeout below roughly 3 s can report `Timeout`
  where the server actually refused.
- HTTPS probes verify certificates normally. There is no option to disable
  verification, and profiles that request it are skipped as `insecure`.
