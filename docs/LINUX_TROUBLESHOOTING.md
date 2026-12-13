# VRT Connect — Linux troubleshooting

Start every investigation with:

```sh
vrt doctor
journalctl -u vrt-tunnel -b --no-pager
```

## `[FAIL] User group membership`

The service is running, the `vrtvpn` group exists, but the current user is not a
member. This was a real defect: the installer created the group but never added
the user.

```sh
id -nG "$USER" | tr ' ' '\n' | grep vrtvpn   # should print vrtvpn
sudo usermod -aG vrtvpn "$USER"
```

Sign out and back in (or reboot). A new terminal is not enough. The package
does this automatically for the installing user; run the command above for any
other account.

## `[FAIL] Control socket` / `Permission denied`

- `/run/vrt-tunnel/control.sock` missing → service is stopped:
  `sudo systemctl start vrt-tunnel.service`.
- Present but mode is not `0660 root:vrtvpn` → reinstall the package; the daemon
  sets the mode at bind time.
- Never `chmod 777` the socket. Fix group membership instead.

## `[FAIL] VRT service: inactive`

```sh
sudo systemctl status vrt-tunnel.service
sudo journalctl -u vrt-tunnel -n 50
```

Common causes and the daemon's own error lines:

| Journal line | Cause | Fix |
| --- | --- | --- |
| `missing Linux dependency: ip` / `nft` | iproute2 or nftables absent | `sudo apt install iproute2 nftables` |
| `Linux TUN device is unavailable` | `/dev/net/tun` missing | `sudo modprobe tun` |
| `an existing tunnel interface prevents safe VRT startup` | another VPN (WireGuard, tun, xfrm) is up | disconnect it or stop its interface |
| `VRT policy routing identifiers are already in use` | stale VRT state | `sudo vrt tun-recover`, then restart |
| `refusing to alter an nftables table not owned by VRT` | a foreign `vrt_vpn` table exists | inspect with `nft list table inet vrt_vpn`; remove only if you created it |

## `[WARN] IPv6`

No global IPv6 address on the uplink. IPv6 inside the tunnel is inert; either
enable IPv6 on the network or turn it off in Settings. This does not break IPv4.

## Connection fails immediately in TUN mode

`vrt doctor` first. If everything passes:

- Check the core profile with `vrt run <n> --tun` — the CLI prints the failure
  category, and the journal has the daemon's reason.
- `Linux TUN routes the whole system; scoped destinations are Windows-only` —
  remove `--route`; Linux does not support scoped TUN.
- `Xray TUN is not implemented on Linux` — select Auto or sing-box in Settings.
- `Linux TUN service rejected the connection` — the daemon refused the request;
  see the journal. Typical reasons: insecure TLS profile, invalid application
  rule, interface/route conflict.

## Application picker is empty or says `Could not enumerate processes`

Fixed in this port: the picker reads `/proc` directly. If it still fails,
`vrt apps --json` shows the raw table. A single unreadable process is skipped,
not fatal. Other users' processes appear with `"path": null` because the kernel
hides their executable; run the client as that user, or type the path manually.

## Minecraft / TLauncher does not follow its rule

Both launchers run a `java` binary, so the rule must name the exact JRE:

1. Open Split tunneling → `P` (processes), type `java`.
2. Pick the entry whose path points at the launcher's JRE, not `/usr/bin/java`.
3. Choose TUNNEL or BLOCK.

Rules are matched against the resolved `/proc/<pid>/exe`, and `/usr/bin/java`
is canonicalised, so either the symlink or the target works. Historical
example paths (they change with every reinstall — do not hard-code them):

```
/usr/lib/jvm/java-21-openjdk-amd64/bin/java
/home/user/.tlauncher/mojang_jre/java-runtime-delta/linux/java-runtime-delta/bin/java
```

## DNS still resolves after Disconnect

Existing UDP DNS flows can survive until conntrack expires. Test with a fresh
lookup (`dig @1.1.1.1 example.com`) rather than a long-lived browser session.
If new lookups still succeed outside the tunnel after Disconnect, run
`sudo vrt tun-recover` and check `nft list table inet vrt_vpn` (it should be
gone).

## The TUI says the notification area is unavailable

The tray is a Windows feature. On Linux the hint is not shown; pressing `H`
reports that it is unavailable.

## Kill switch

There is no kill switch setting on Linux. While a session is active all
unmarked traffic is dropped, so nothing leaks; after a failure the daemon
restores the network on purpose. Setting `kill_switch` in `config.json` makes
the connection fail with a clear error rather than being ignored. Do not expect
a blocked network after a crash — that mode is not implemented.

## Local network became unreachable

Private ranges (`10/8`, `172.16/12`, `192.168/16`, link-local) keep a DIRECT
exception and are reachable by default. If a LAN host is unreachable while
connected, check the Split page for a BLOCK rule covering that application, and
verify the route the kernel picked:

```sh
ip route get 192.168.1.1
```

## Service keeps restarting

`Restart=on-failure` with `StartLimitIntervalSec=60` / `StartLimitBurst=5`
stops after five failures in a minute. `systemctl status` then shows `failed`:

```sh
sudo journalctl -u vrt-tunnel -n 40
sudo systemctl reset-failed vrt-tunnel && sudo systemctl start vrt-tunnel
```

Typical causes are listed in the table above (missing `ip`/`nft`, no
`/dev/net/tun`, another VPN). After the start limit is hit the service stays
down until you act; the network is restored, so this is safe.

## `weak version 'GLIBC_2.39' not found`

You are running the binary on Ubuntu 22.04 or another system with glibc < 2.39.
`apt` refuses the package for this reason. The message comes from the dynamic
loader and the command may still run, but the configuration is unsupported and
unverified. Use Ubuntu 24.04 or newer.

## Ubuntu 26.10 notes

- `[WARN] NetworkManager: inactive` is informational. A minimal or cloud
  install may only run `systemd-resolved`; VRT redirects port 53 itself, so
  either resolver arrangement works.
- `[WARN] IPv6` without a global address is normal on many networks and does
  not affect IPv4.
- The notification-area tray is a Windows feature and is not started on Linux;
  there is no warning about it.
- `vrt doctor` prints the requirements next to each fix (`(requires: root,
  re-login)`), so you know whether a new login or a service restart is needed.

## Removing and reinstalling

```sh
sudo apt remove vrt-connect
sudo apt install ./vrt-connect_<version>_amd64.deb
```

User configuration survives. If the group is missing after manual file copying,
run `sudo systemd-sysusers /usr/lib/sysusers.d/vrt-tunnel.conf`.

## Collecting a report

```sh
vrt doctor --json > /tmp/vrt-doctor.json
vrt apps --json > /tmp/vrt-apps.json
journalctl -u vrt-tunnel -b --no-pager > /tmp/vrt-service.log
```

None of these include profile passwords, UUIDs or subscription URLs.
