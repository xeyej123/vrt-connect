# VRT Connect

![VRT Connect — BEYOND THE INTERFACE](assets/banner.svg)

**English** | [Русский](README.ru.md)

[![Release](assets/badges/release.svg?v=3)](https://github.com/xeyej123/vrt-connect/releases)
[![Platform](assets/badges/platform.svg?v=3)](#requirements)
[![License](assets/badges/license.svg?v=3)](LICENSE)
[![Donate · RUB](assets/badges/donate.svg?v=3)](https://yoomoney.ru/quickpay/fundraise/widget?billNumber=1M1G8OHT44A.261208)

> Native VPN and proxy client for Windows 11 and Linux, built in Rust, driven through a terminal UI and CLI.

**[Features](#features)** · **[Download](#download)** · **[Get started](#get-started)** · **[Split tunneling](#split-tunneling)** · **[Requirements](#requirements)** · **[Limitations](#known-limitations)** · **[In development](#in-development)** · **[Build](#build-from-source)** · **[Support](#support-development)**

## Download

Pre-release software: Windows `v0.1.0-alpha.8`, Linux Edition `v0.1.0-alpha.9.2`. Verify checksums before running anything.

### Windows 11 x64

[Installer](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/VRT-Connect-Setup-x64.exe) · [Portable ZIP](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/vrt-0.1.0-alpha.8-windows-x64.zip) · [SHA256SUMS.txt](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/SHA256SUMS.txt) · [Release page](https://github.com/xeyej123/vrt-connect/releases/tag/v0.1.0-alpha.8)

### Linux Edition x86_64

[DEB](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.9.2-linux/vrt-connect_0.1.0.alpha.9.2_amd64.deb) · [RPM](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.9.2-linux/vrt-connect-linux-0.1.0.alpha.9.2-1.x86_64.rpm) · [Arch](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.9.2-linux/vrt-connect-linux-0.1.0alpha.9.2-1-x86_64.pkg.tar.zst) · [AppImage](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.9.2-linux/VRT-Connect-0.1.0-alpha.9.2-x86_64.AppImage) · [Portable](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.9.2-linux/vrt-connect-linux-0.1.0-alpha.9.2-x86_64.tar.gz) · [SHA256SUMS](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.9.2-linux/SHA256SUMS) · [Release page](https://github.com/xeyej123/vrt-connect/releases/tag/v0.1.0-alpha.9.2-linux)

Linux Edition documents: [Installation](docs/LINUX_INSTALLATION.md) · [Architecture](docs/LINUX_ARCHITECTURE.md) · [Split tunneling](docs/LINUX_SPLIT_TUNNELING.md) · [Troubleshooting](docs/LINUX_TROUBLESHOOTING.md) · [Test report](docs/LINUX_TEST_REPORT.md)

The alpha.9.2 Linux Edition targets Ubuntu 26.10 (primary) and Ubuntu 24.04 LTS, with glibc 2.39 or newer. DEB, RPM and Arch packages install the `vrt-tunnel.service` systemd unit; the unit waits for a CONNECT command and never connects by itself. Client access is gated by the `vrtvpn` group. The AppImage and portable archive contain the client and both cores; TUN still needs the system service from a package. Flatpak and Snap packages are not provided because the privileged service and `/dev/net/tun` cannot be supplied by those sandboxes. Read the release notes before connecting.

## Features

VRT Connect is a Rust application from Vector Runtime Technologies. The Ratatui terminal interface and CLI share the same profile, subscription and core-management code. Network cores are external, unmodified executables: sing-box and Xray-core.

- **Windows TUN:** sing-box through Wintun and the minimal `VRTConnectTunnel` service. Route and DNS changes are journaled for rollback.
- **Linux TUN:** the unprivileged client sends the profile and split policy to `vrt-tunnel.service` over a group-gated Unix socket. The daemon owns a private nftables table, policy routes, DNS redirection and transactional rollback after a crash.
- **Local proxy:** loopback SOCKS and HTTP listeners; no administrator rights are needed for this mode on either platform.
- **Split Tunneling:** per-application `DIRECT`, `TUNNEL`, and `BLOCK` rules by the kernel-reported executable path; include and exclude modes. Requires sing-box TUN. Linux adds a native application catalog for APT/XDG, Flatpak and Snap, plus a file browser and live process picker.
- **Bypass Russian Domains:** optional `ru`, `.рф`, and `su` routing, GeoIP/GeoSite categories, and domain-suffix exceptions with `DIRECT`, `TUNNEL`, or `BLOCK` actions.
- **Bypass Local Network (Windows):** discovers physical Ethernet/Wi-Fi interfaces and their connected IPv4/IPv6 subnets. With the option on, those subnets go directly through their matching interface; unrelated private ranges remain in the VPN. Linux always keeps private ranges direct and does not show the setting.
- **LAN DNS:** sing-box can send `.local`, `.lan`, and `home.arpa` lookups to an on-subnet DNS resolver. Session-scoped WFP permits are limited to detected resolver addresses, port 53, TCP/UDP on Windows.
- **TUI:** seven screens, keyboard and mouse controls, English and Russian; built-in themes, provider groups, sorting, search, and country flags with Sixel/ISO fallback (Sixel is probed natively on Linux and other POSIX terminals).
- **CLI:** import and refresh subscriptions, list profiles, run a profile, validate split configuration, and inspect route/process diagnostics. `--json` output is redacted.

### Protocols and transports

The profile model supports VLESS, VMess, Trojan, Shadowsocks, Hysteria2, TUIC, SOCKS5, HTTP, and WireGuard. Security and transports include TLS, REALITY, TCP, UDP-based protocols, WebSocket, gRPC, XHTTP, HTTPUpgrade, and QUIC where supported by the selected core.

| Core | Use |
| --- | --- |
| sing-box 1.14.6 | TUN on Windows and Linux; split tunneling; supported profile protocols |
| Xray-core 26.11.9 | VLESS, VMess, Trojan, Shadowsocks, SOCKS5, and HTTP in local proxy mode; no VRT TUN mode on either platform |

Protocol support depends on core and profile parameters. Validate provider configurations before use.

### Subscription formats

VRT imports supported URI links, plain URI lists, standard or URL-safe Base64 lists, Xray JSON, sing-box JSON, and Clash/Mihomo YAML. Clash/Mihomo YAML import reads proxy entries and does **not** preserve `proxy-groups` or their automatic selectors. Subscription usage headers are supported. Subscription content is untrusted input and is parsed as data, not executed.

## Get started

1. Download the [Windows installer](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/VRT-Connect-Setup-x64.exe) or [portable ZIP](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/vrt-0.1.0-alpha.8-windows-x64.zip), then verify the file against [`SHA256SUMS.txt`](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/SHA256SUMS.txt) with `Get-FileHash .\VRT-Connect-Setup-x64.exe -Algorithm SHA256` (or use the ZIP filename). Compare the result with the matching checksum before running it. The binaries are not Authenticode-signed; Windows may show a SmartScreen warning.
2. Run `vrt.exe`. In the TUI, open **Subscriptions**, press `A` to add an HTTPS subscription, then choose a profile under **Profiles**.
3. On Windows, the TUI uses TUN by default. Press `C` to connect and `D` to disconnect. Press `M` to switch to local proxy mode. TUN requires the installed VRT service and administrator approval when Windows requests it.
4. In local proxy mode, configure the application to use `127.0.0.1:2080` (SOCKS) or `127.0.0.1:2081` (HTTP). VRT does not automatically change Windows system proxy settings.

The installer updates the existing Windows installation. The portable ZIP contains the same client/core payload. User data is stored under `%LOCALAPPDATA%\VRT\VRTConnect\data` and is retained on upgrade. On Linux, install the DEB/RPM/Arch package for your distribution or use the AppImage/portable archive, then follow the [Linux installation guide](docs/LINUX_INSTALLATION.md). The service never connects by itself.

### Linux Edition

```sh
sudo apt install ./vrt-connect_0.1.0.alpha.9.2_amd64.deb
vrt doctor
vrt                    # TUI
```

The package creates the `vrtvpn` group, adds the installing user, enables `vrt-tunnel.service`, installs both cores and the desktop entry. Sign out and back in after the first install so the group membership applies. See [Linux installation](docs/LINUX_INSTALLATION.md) and [Linux split tunneling](docs/LINUX_SPLIT_TUNNELING.md).

## Split Tunneling

Application rules are evaluated in order and match the full executable path that owns a connection:

- `DIRECT` sends matching traffic outside the VPN.
- `TUNNEL` sends it through the selected VPN profile.
- `BLOCK` rejects it.

In **exclude** mode, unmatched traffic uses the VPN. In **include** mode, unmatched traffic is direct. Rules need sing-box TUN. On Windows the path is a full drive-qualified `.exe`; on Linux it is an absolute, case-sensitive executable path. Parent-process matching is not implemented on either platform; rules requesting child-process matching are rejected.

On Linux, `A` opens installed applications (APT/XDG desktop entries, Flatpak, Snap), `F` browses executables, `I` accepts a path and `P` lists live processes. Launchers that cannot be reduced to one application-specific executable are reported as **Start app → P** and fall back to the live process picker; they are never silently turned into a broad interpreter rule. Snap releases are stored as `/snap/<name>/current/...` and match future revisions.

The Russian-domain preset and local-network rules are separate options. Explicit app/domain rules keep their priority over the local-network exceptions. See [Split Domains](docs/SPLIT-DOMAINS.md), [Linux split tunneling](docs/LINUX_SPLIT_TUNNELING.md) and [Bypass Local Network](docs/LOCAL-NETWORK-BYPASS.md) for rule order and DNS scope.

## Requirements

- Windows 11 x64 (22H2 or newer).
- Linux x86_64 with glibc 2.39 or newer: Ubuntu 24.04 LTS and 26.10 are supported; 26.10 is the primary target. Debian 13 is expected to work. Ubuntu 22.04 is not supported.
- Official core binaries included in the releases: sing-box 1.14.6 and Xray 26.11.9.
- Windows TUN requires the VRT service and signed Wintun driver. Linux TUN requires the `vrt-tunnel.service` systemd unit, `/dev/net/tun`, nftables and iproute2. Local proxy mode does not require elevation.
- Linux packages: DEB, RPM and Arch. AppImage and portable archives carry the client and both cores; TUN still needs the system service from a package. Flatpak and Snap packages are not provided.

## Known limitations

- This is an alpha pre-release, not a stable version. Profile formats, settings, and CLI behavior may change.
- Live WFP validation in an isolated Windows VM is still pending. Unit/configuration checks and user-level checks are not a substitute for that test.
- Real-world mDNS and SSDP discovery has not been fully validated. Windows interface selection and multicast routing can affect discovery.
- A change to the detected LAN subnet or resolver ends the TUN session. Reconnect to apply the new network scope; automatic reconnect is not implemented.
- Direct DNS to a LAN resolver is permitted only for detected resolver addresses. Other DNS outside the TUN remains blocked by the VRT guard, and third-party WFP block policy can still deny a request.
- LAN suffix DNS routing is implemented in sing-box. Xray local-proxy mode does not provide equivalent TUN DNS interception.
- `include_children` per-app rules, a general kill switch, and automatic Windows system-proxy configuration are not implemented.
- Linux TUN routes the whole system; scoped destinations are Windows-only. Xray is used only for local proxy mode on Linux; Xray TUN is rejected explicitly.
- Linux keeps private/LAN ranges direct unconditionally and does not show the Windows **Bypass Local Network** setting. With IPv6 disabled no IPv6 route is installed; unmarked IPv6 is dropped by the guard for the session.
- Linux Flatpak and Snap packages are not provided. The privileged service and `/dev/net/tun` cannot be supplied by those sandboxes.
- Metrics depend on the selected core; unavailable data is shown as `N/A`.
- The project has not undergone an independent security audit.

## In development

**Auto Server Select** is included: selector nodes such as “Авто”, “Auto”, or “Самый быстрый” resolve at connect time to the fastest reachable server of their subscription (country-scoped when the selector name says a country), using the isolated proxy latency check, with TCP only as a labelled fallback. The original selector remains the fallback if no candidate responds. Clash/Mihomo `proxy-groups` are still not imported.

## Build from source

Windows 11 x64, Rust 1.85+ with the MSVC toolchain, Visual Studio Build Tools 2022, and the Windows 11 SDK are required.

```powershell
git clone https://github.com/xeyej123/vrt-connect.git
cd vrt-connect
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release
```

See [AGENTS.md](AGENTS.md) for build and testing details. Core executables must come from the official [sing-box](https://github.com/SagerNet/sing-box/releases) and [Xray-core](https://github.com/XTLS/Xray-core/releases) projects and be verified against their published hashes. Repository artwork is regenerated with `python scripts/Generate-RepoArt.py`.

## Support Development

VRT Connect is and stays free and open source. Every feature, current and future, remains available to everyone at no cost.

Voluntary donations in Russian rubles via [YooMoney](https://yoomoney.ru/quickpay/fundraise/widget?billNumber=1M1G8OHT44A.261208) help pay for development tools, testing, and the continued development of VRT Connect. Support is entirely optional and does not unlock or change anything in the application.

[Donate · RUB](https://yoomoney.ru/quickpay/fundraise/widget?billNumber=1M1G8OHT44A.261208)

## Project information

- [Changelog](CHANGELOG.md)
- [Security policy](SECURITY.md)
- [Third-party notices and licenses](THIRD-PARTY-NOTICES.md)
- [Roadmap](docs/ROADMAP.md)
- [Report an issue](https://github.com/xeyej123/vrt-connect/issues)

VRT Connect is licensed under [GPL-3.0-or-later](LICENSE). It is an independent project and is not affiliated with or endorsed by sing-box, Xray-core, or Wintun.
