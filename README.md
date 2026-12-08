# VRT Connect

![VRT Connect — BEYOND THE INTERFACE](assets/banner.svg)

**English** | [Русский](README.ru.md)

[![Release](assets/badges/release.svg?v=3)](https://github.com/xeyej123/vrt-connect/releases/tag/v0.1.0-alpha.8)
[![Platform](assets/badges/platform.svg?v=3)](#requirements)
[![License](assets/badges/license.svg?v=3)](LICENSE)
[![Donate · RUB](assets/badges/donate.svg?v=3)](https://yoomoney.ru/quickpay/fundraise/widget?billNumber=1M1G8OHT44A.261208)

> Native VPN and proxy client for Windows 11 and Linux, built in Rust, driven through a terminal UI and CLI.

**[Features](#alpha8-features)** · **[Download](#download)** · **[Get started](#get-started)** · **[Split tunneling](#split-tunneling)** · **[Requirements](#requirements)** · **[Limitations](#known-limitations)** · **[In development](#in-development)** · **[Build](#build-from-source)** · **[Support](#support-development)**

## Download

Pre-release software: Windows `v0.1.0-alpha.8`, Linux Edition `v0.1.0-alpha.7-linux.4`. Verify checksums before running anything.

### Windows 11 x64

[Installer](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/VRT-Connect-Setup-x64.exe) · [Portable ZIP](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/vrt-0.1.0-alpha.8-windows-x64.zip) · [SHA256SUMS.txt](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/SHA256SUMS.txt) · [Release page](https://github.com/xeyej123/vrt-connect/releases/tag/v0.1.0-alpha.8)

### Linux Edition x86_64

[DEB](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/vrt-connect-linux_0.1.0-alpha.7-4_amd64.deb) · [RPM](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/vrt-connect-linux-0.1.0-alpha.7-4.x86_64.rpm) · [Arch](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/vrt-connect-linux-0.1.0alpha7-4-x86_64.pkg.tar.zst) · [Portable tar.xz](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/vrt-connect-linux-0.1.0alpha7-4-x86_64.tar.xz) · [Source](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/vrt-connect-linux-source.tar.gz) · [SHA256SUMS](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/SHA256SUMS)

Linux Edition documents: [RELEASE-NOTES.md](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/RELEASE-NOTES.md) · [LINUX-TUN.md](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/LINUX-TUN.md) · [TEST-REPORT.md](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/TEST-REPORT.md) · [Release page](https://github.com/xeyej123/vrt-connect/releases/tag/v0.1.0-alpha.7-linux.4)

The Linux Edition is an alpha.7-series build. DEB, RPM and Arch packages enable the `vrt-tunnel.service` systemd unit on first install; the unit waits for a CONNECT command and never connects by itself. Client access to the service is gated by the `vrtvpn` group. Xray TUN and per-app routing remain open tasks. Read the release notes before connecting.

## Alpha.8 features

VRT Connect is a Rust application from Vector Runtime Technologies. The Ratatui terminal interface and CLI share the same profile, subscription and core-management code. Network cores are external, unmodified executables: sing-box and Xray-core.

- **Windows TUN:** sing-box through Wintun and the minimal `VRTConnectTunnel` service. Route and DNS changes are journaled for rollback.
- **Local proxy:** loopback SOCKS and HTTP listeners; no administrator rights are needed for this mode.
- **Split Tunneling:** per-application `DIRECT`, `TUNNEL`, and `BLOCK` rules by full executable path; include and exclude modes. Requires sing-box TUN.
- **Bypass Russian Domains:** optional `ru`, `.рф`, and `su` routing, GeoIP/GeoSite categories, and domain-suffix exceptions with `DIRECT`, `TUNNEL`, or `BLOCK` actions.
- **Bypass Local Network:** discovers physical Ethernet/Wi-Fi interfaces and their connected IPv4/IPv6 subnets. With the option on, those subnets go directly through their matching interface; unrelated private ranges remain in the VPN. The off state preserves alpha.8's legacy `ip_is_private → direct` behavior.
- **LAN DNS:** sing-box can send `.local`, `.lan`, and `home.arpa` lookups to an on-subnet DNS resolver. Session-scoped WFP permits are limited to detected resolver addresses, port 53, TCP/UDP.
- **TUI:** seven screens, keyboard and mouse controls, English and Russian; seven built-in themes, provider groups, sorting, search, and country flags with Sixel/ISO fallback.
- **CLI:** import and refresh subscriptions, list profiles, run a profile, validate split configuration, and inspect route/process diagnostics. `--json` output is redacted.

### Protocols and transports

The profile model supports VLESS, VMess, Trojan, Shadowsocks, Hysteria2, TUIC, SOCKS5, HTTP, and WireGuard. Security and transports include TLS, REALITY, TCP, UDP-based protocols, WebSocket, gRPC, XHTTP, HTTPUpgrade, and QUIC where supported by the selected core.

| Core | Alpha.8 use |
| --- | --- |
| sing-box 1.14.5 | TUN; split tunneling; supported profile protocols |
| Xray-core 26.11.9 | VLESS, VMess, Trojan, Shadowsocks, SOCKS5, and HTTP in local proxy mode; no VRT Windows TUN mode |

Protocol support depends on core and profile parameters. Validate provider configurations before use.

### Subscription formats

VRT imports supported URI links, plain URI lists, standard or URL-safe Base64 lists, Xray JSON, sing-box JSON, and Clash/Mihomo YAML. Clash/Mihomo YAML import reads proxy entries; alpha.8 does **not** preserve `proxy-groups` or their automatic selectors. Subscription usage headers are supported. Subscription content is untrusted input and is parsed as data, not executed.

## Get started

1. Download the [Windows installer](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/VRT-Connect-Setup-x64.exe) or [portable ZIP](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/vrt-0.1.0-alpha.8-windows-x64.zip), then verify the file against [`SHA256SUMS.txt`](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/SHA256SUMS.txt) with `Get-FileHash .\VRT-Connect-Setup-x64.exe -Algorithm SHA256` (or use the ZIP filename). Compare the result with the matching checksum before running it. The binaries are not Authenticode-signed; Windows may show a SmartScreen warning.
2. Run `vrt.exe`. In the TUI, open **Subscriptions**, press `A` to add an HTTPS subscription, then choose a profile under **Profiles**.
3. On Windows, the TUI uses TUN by default. Press `C` to connect and `D` to disconnect. Press `M` to switch to local proxy mode. TUN requires the installed VRT service and administrator approval when Windows requests it.
4. In local proxy mode, configure the application to use `127.0.0.1:2080` (SOCKS) or `127.0.0.1:2081` (HTTP). VRT does not automatically change Windows system proxy settings.

The installer updates the existing Windows installation. The portable ZIP contains the same client/core payload. User data is stored under `%LOCALAPPDATA%\VRT\VRTConnect\data` and is retained on upgrade. On Linux, install the Edition package for your distribution and follow `RELEASE-NOTES.md` and `LINUX-TUN.md` from the same release.

## Split Tunneling

Application rules are evaluated in order and match the full executable path that owns a connection:

- `DIRECT` sends matching traffic outside the VPN.
- `TUNNEL` sends it through the selected VPN profile.
- `BLOCK` rejects it.

In **exclude** mode, unmatched traffic uses the VPN. In **include** mode, unmatched traffic is direct. Rules need sing-box TUN and a full drive-qualified `.exe` path. Parent-process matching is not implemented; rules requesting child-process matching are rejected.

The Russian-domain preset and local-network rules are separate options. Explicit app/domain rules keep their priority over the local-network exceptions. See [Split Domains](docs/SPLIT-DOMAINS.md) and [Bypass Local Network](docs/LOCAL-NETWORK-BYPASS.md) for rule order and DNS scope.

## Requirements

- Windows 11 x64 (22H2 or newer).
- Official core binaries included in the release: sing-box 1.14.5 and Xray 26.11.9.
- TUN requires the VRT Windows service and signed Wintun driver. Local proxy mode does not require elevation.
- A separate Linux Edition (alpha.7 series, x86_64) ships in [releases](https://github.com/xeyej123/vrt-connect/releases) as DEB, RPM, Arch and portable archives; its TUN uses the `vrt-tunnel.service` systemd unit. See the release notes for its limitations.

## Known limitations

- This is an alpha pre-release, not a stable version. Profile formats, settings, and CLI behavior may change.
- Live WFP validation in an isolated Windows VM is still pending. Unit/configuration checks and user-level checks are not a substitute for that test.
- Real-world mDNS and SSDP discovery has not been fully validated. Windows interface selection and multicast routing can affect discovery.
- A change to the detected LAN subnet or resolver ends the TUN session. Reconnect to apply the new network scope; automatic reconnect is not implemented.
- Direct DNS to a LAN resolver is permitted only for detected resolver addresses. Other DNS outside the TUN remains blocked by the VRT guard, and third-party WFP block policy can still deny a request.
- LAN suffix DNS routing is implemented in sing-box. Xray local-proxy mode does not provide equivalent TUN DNS interception.
- `include_children` per-app rules, a general kill switch, and automatic Windows system-proxy configuration are not implemented.
- Metrics depend on the selected core; unavailable data is shown as `N/A`.
- Alpha.8 is Windows-only. It has not undergone an independent security audit.

## In development

**Auto Server Select** is being developed separately and is **not included in alpha.8**. The prototype recognizes explicitly named selector nodes such as “Авто”, “Auto”, or “Самый быстрый”, measures TCP connection time to candidate servers from the same subscription, and can limit candidates by a country in the selector name. The original selector remains the fallback if no candidate responds. Clash/Mihomo `proxy-groups` are not currently imported by alpha.8. This work is not a released or supported alpha.8 feature.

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
